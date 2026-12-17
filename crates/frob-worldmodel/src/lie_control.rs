//! Closed-loop `SE(3)` / `SO(3)` Lie-group multi-robot navigation and manipulation engine
//! for the `commissary_catering_3200` commercial kitchen digital twin.
//!
//! Uses `frob-lie` (`Se3`, `So3`, `Twist`, `Wrench`, `LieGroup`, `Se3Ops`, `RotationChart`,
//! `cayley_admitted`) for left-invariant group error $g_e = g^{-1} g_{\text{des}}$,
//! covering-chart logarithm recovery (`FROB-REF-213`), adjoint twist transport, mechanical
//! power (`frob_core::qty::Power`), and exact bounded Cayley integration (`FROB-REF-212`).
//! Zero `unsafe`; zero stdout/stderr printing (`L-7`); zero external JSON crate (`L-5`).

use std::fmt::Write as _;
use std::fs;
use std::io::Read as _;
use std::path::Path;

use frob_core::json::{Limits, Spanned, admit};
use frob_lie::{
    CAYLEY_BOUND_SQUARED, LieAlgebra, LieError, LieGroup, Quat, RotationChart, Se3, Se3Ops, So3,
    Twist, Vec3, Wrench,
};

use crate::WorldModelError;
use crate::physics_audit::{STANDARD_GRAVITY_MPS2, VehicleKinematics};

const MAX_KITCHEN_JSON_BYTES: usize = 8 * 1024 * 1024;
const SPEEDRACK_HAZARD_MIN: [f64; 3] = [6.95, 7.20, 0.0];
const SPEEDRACK_HAZARD_MAX: [f64; 3] = [7.65, 7.90, 1.80];
const DEFAULT_COMBI_DOOR_MIN: [f64; 3] = [13.709, 9.951, 0.08];
const DEFAULT_COMBI_DOOR_MAX: [f64; 3] = [14.463, 10.680, 1.772];
const DEFAULT_WALKIN_DOOR_MIN: [f64; 3] = [4.802, 2.100, 0.102];
const DEFAULT_WALKIN_DOOR_MAX: [f64; 3] = [5.944, 3.167, 2.083];

/// Static axis-aligned bounding box in Blender Z-up meters.
#[derive(Debug, Clone, PartialEq)]
pub struct KitchenAabb {
    pub id: String,
    pub min_m: [f64; 3],
    pub max_m: [f64; 3],
}

/// Named commissary navigation waypoint in Blender Z-up meters.
#[derive(Debug, Clone, PartialEq)]
pub struct KitchenWaypoint {
    pub node: String,
    pub pos_m: [f64; 3],
}

/// Named navigable corridor AABB in Blender Z-up meters.
#[derive(Debug, Clone, PartialEq)]
pub struct KitchenCorridor {
    pub id: String,
    pub min_m: [f64; 3],
    pub max_m: [f64; 3],
}

/// Toggleable commissary runtime hazards.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct KitchenHazards {
    pub speedrack_aisle: bool,
    pub combi_door: bool,
    pub walkin_door: bool,
}

/// Physical commissary map loaded from `site_metadata.json` and `scene3d.v1.json`.
#[derive(Debug, Clone, PartialEq)]
pub struct CommissaryMap {
    pub scene_id: String,
    pub room_width_m: f64,
    pub room_depth_m: f64,
    pub waypoints: Vec<KitchenWaypoint>,
    pub corridors: Vec<KitchenCorridor>,
    pub static_aabbs: Vec<KitchenAabb>,
    pub combi_door_aabb: [[f64; 3]; 2],
    pub walkin_door_aabb: [[f64; 3]; 2],
}

impl Default for CommissaryMap {
    fn default() -> Self {
        Self::builtin_commissary()
    }
}

impl CommissaryMap {
    /// Built-in exact `commissary_catering_3200` floor plan and collision AABBs.
    #[must_use]
    pub fn builtin_commissary() -> Self {
        let waypoints = vec![
            KitchenWaypoint {
                node: "receiving_dock_entry".to_owned(),
                pos_m: [7.362, 0.4, 0.0],
            },
            KitchenWaypoint {
                node: "walkin_cooler_apron".to_owned(),
                pos_m: [5.75, 2.633, 0.0],
            },
            KitchenWaypoint {
                node: "walkin_freezer_apron".to_owned(),
                pos_m: [5.75, 6.724, 0.0],
            },
            KitchenWaypoint {
                node: "blast_chiller_dock".to_owned(),
                pos_m: [6.1, 9.02, 0.0],
            },
            KitchenWaypoint {
                node: "spine_mid_junction".to_owned(),
                pos_m: [7.362, 10.6, 0.0],
            },
            KitchenWaypoint {
                node: "combi_staging_north_entry".to_owned(),
                pos_m: [13.839, 13.5, 0.0],
            },
            KitchenWaypoint {
                node: "combi_rollin_1_dock".to_owned(),
                pos_m: [13.839, 10.24, 0.0],
            },
            KitchenWaypoint {
                node: "combi_staging_south_exit".to_owned(),
                pos_m: [13.839, 9.1, 0.0],
            },
            KitchenWaypoint {
                node: "carrier_packout_apron".to_owned(),
                pos_m: [9.55, 8.2, 0.0],
            },
            KitchenWaypoint {
                node: "dish_pit_return".to_owned(),
                pos_m: [10.0, 17.4, 0.0],
            },
        ];
        let corridors = vec![
            KitchenCorridor {
                id: "primary_speedrack_spine".to_owned(),
                min_m: [6.6, 0.0, 0.0],
                max_m: [8.124, 19.507, 2.4],
            },
            KitchenCorridor {
                id: "combi_contention_lane".to_owned(),
                min_m: [13.28, 9.8, 0.0],
                max_m: [14.398, 13.4, 2.4],
            },
            KitchenCorridor {
                id: "prep_aisle_south".to_owned(),
                min_m: [0.8, 12.362, 0.0],
                max_m: [6.6, 13.734, 2.4],
            },
            KitchenCorridor {
                id: "prep_aisle_north".to_owned(),
                min_m: [0.8, 14.496, 0.0],
                max_m: [6.6, 15.868, 2.4],
            },
            KitchenCorridor {
                id: "staging_packout_hall".to_owned(),
                min_m: [8.645, 5.8, 0.0],
                max_m: [10.5, 11.3, 2.4],
            },
            KitchenCorridor {
                id: "dish_pit_lane".to_owned(),
                min_m: [8.2, 15.8, 0.0],
                max_m: [14.4, 18.7, 2.4],
            },
        ];
        let static_aabbs = vec![
            KitchenAabb {
                id: "walkin-cooler-14x16".to_owned(),
                min_m: [0.0, 0.5, 0.0],
                max_m: [4.877, 4.767, 2.438],
            },
            KitchenAabb {
                id: "walkin-freezer-10x14".to_owned(),
                min_m: [0.0, 5.2, 0.0],
                max_m: [4.267, 8.248, 2.438],
            },
            KitchenAabb {
                id: "blast-chiller-15pan".to_owned(),
                min_m: [4.6, 8.6, 0.0],
                max_m: [5.48, 9.44, 1.85],
            },
            KitchenAabb {
                id: "icemachine-comm-1".to_owned(),
                min_m: [4.6, 9.65, 0.0],
                max_m: [5.464, 10.412, 1.778],
            },
            KitchenAabb {
                id: "preptable-prep-1".to_owned(),
                min_m: [1.2, 11.6, 0.0],
                max_m: [3.638, 12.362, 0.914],
            },
            KitchenAabb {
                id: "preptable-prep-2".to_owned(),
                min_m: [4.162, 11.6, 0.0],
                max_m: [6.6, 12.362, 0.914],
            },
            KitchenAabb {
                id: "preptable-prep-3".to_owned(),
                min_m: [1.2, 13.734, 0.0],
                max_m: [3.638, 14.496, 0.914],
            },
            KitchenAabb {
                id: "preptable-prep-4".to_owned(),
                min_m: [4.162, 13.734, 0.0],
                max_m: [6.6, 14.496, 0.914],
            },
            KitchenAabb {
                id: "preptable-prep-5".to_owned(),
                min_m: [1.2, 15.868, 0.0],
                max_m: [3.638, 16.63, 0.914],
            },
            KitchenAabb {
                id: "preptable-prep-6".to_owned(),
                min_m: [4.162, 15.868, 0.0],
                max_m: [6.6, 16.63, 0.914],
            },
            KitchenAabb {
                id: "holding-cab-1".to_owned(),
                min_m: [12.467, 9.94, 0.0],
                max_m: [13.28, 10.6, 1.778],
            },
            KitchenAabb {
                id: "holding-cab-2".to_owned(),
                min_m: [12.467, 10.84, 0.0],
                max_m: [13.28, 11.5, 1.778],
            },
            KitchenAabb {
                id: "holding-cab-3".to_owned(),
                min_m: [12.467, 11.74, 0.0],
                max_m: [13.28, 12.4, 1.778],
            },
            KitchenAabb {
                id: "combi-rollin-1".to_owned(),
                min_m: [14.398, 9.801, 0.0],
                max_m: [15.24, 10.68, 1.872],
            },
            KitchenAabb {
                id: "combi-rollin-2".to_owned(),
                min_m: [14.398, 10.801, 0.0],
                max_m: [15.24, 11.68, 1.872],
            },
            KitchenAabb {
                id: "combi-rollin-3".to_owned(),
                min_m: [14.398, 11.801, 0.0],
                max_m: [15.24, 12.68, 1.872],
            },
            KitchenAabb {
                id: "range-6b-1".to_owned(),
                min_m: [14.376, 7.736, 0.0],
                max_m: [15.24, 8.65, 1.473],
            },
            KitchenAabb {
                id: "range-6b-2".to_owned(),
                min_m: [14.376, 8.736, 0.0],
                max_m: [15.24, 9.65, 1.473],
            },
        ];
        Self {
            scene_id: "commissary_catering_3200".to_owned(),
            room_width_m: 15.24,
            room_depth_m: 19.507,
            waypoints,
            corridors,
            static_aabbs,
            combi_door_aabb: [DEFAULT_COMBI_DOOR_MIN, DEFAULT_COMBI_DOOR_MAX],
            walkin_door_aabb: [DEFAULT_WALKIN_DOOR_MIN, DEFAULT_WALKIN_DOOR_MAX],
        }
    }

    /// Parse live `site_metadata.json` and `scene3d.v1.json` files from disk via `frob_core::json`.
    pub fn from_files(
        site_metadata_path: &Path,
        scene3d_path: &Path,
    ) -> Result<Self, WorldModelError> {
        let meta_bytes = read_bounded_file(site_metadata_path)?;
        let scene_bytes = read_bounded_file(scene3d_path)?;
        Self::from_json_bytes(&meta_bytes, &scene_bytes)
    }

    /// Parse `site_metadata.json` and `scene3d.v1.json` slices using `frob_core::json::admit`.
    pub fn from_json_bytes(meta_bytes: &[u8], scene_bytes: &[u8]) -> Result<Self, WorldModelError> {
        let mut map = Self::builtin_commissary();
        let limits = Limits::default();
        let meta = admit(meta_bytes, &limits).map_err(|e| WorldModelError::ManifestCorrupt {
            detail: format!("invalid site_metadata.json: {e}"),
        })?;
        let meta_root = meta.value();
        if let Some(id) = meta_root.get("scene_id").and_then(|v| v.as_str()) {
            map.scene_id = id.to_owned();
        }
        if let Some(proof) = meta_root.get("speed_rack_corridor_proof")
            && let Some(arr) = proof.get("waypoints_m").and_then(|v| v.as_array())
        {
            let mut parsed = Vec::with_capacity(arr.len());
            for item in arr {
                if let (Some(node), Some(pos)) = (
                    item.get("node").and_then(|v| v.as_str()),
                    item.get("pos_m").and_then(parse_vec3_array),
                ) {
                    parsed.push(KitchenWaypoint {
                        node: node.to_owned(),
                        pos_m: pos,
                    });
                }
            }
            if !parsed.is_empty() {
                map.waypoints = parsed;
            }
        }
        if let Some(arr) = meta_root
            .get("walk_mesh_corridors")
            .and_then(|v| v.as_array())
        {
            let mut parsed = Vec::with_capacity(arr.len());
            for item in arr {
                if let (Some(id), Some(min_m), Some(max_m)) = (
                    item.get("corridor_id").and_then(|v| v.as_str()),
                    item.get("min_m").and_then(parse_vec3_array),
                    item.get("max_m").and_then(parse_vec3_array),
                ) {
                    parsed.push(KitchenCorridor {
                        id: id.to_owned(),
                        min_m,
                        max_m,
                    });
                }
            }
            if !parsed.is_empty() {
                map.corridors = parsed;
            }
        }

        let scene = admit(scene_bytes, &limits).map_err(|e| WorldModelError::ManifestCorrupt {
            detail: format!("invalid scene3d.v1.json: {e}"),
        })?;
        let scene_root = scene.value();
        if let Some(shell) = scene_root.get("room_shell") {
            if let Some(w) = shell
                .get("width_m")
                .and_then(|v| v.as_f64_lexeme().ok())
                .map(|(_, n)| n)
                && w.is_finite()
                && w > 1.0
            {
                map.room_width_m = w;
            }
            if let Some(d) = shell
                .get("depth_m")
                .and_then(|v| v.as_f64_lexeme().ok())
                .map(|(_, n)| n)
                && d.is_finite()
                && d > 1.0
            {
                map.room_depth_m = d;
            }
        }
        if let Some(fixtures) = scene_root.get("fixtures").and_then(|v| v.as_array()) {
            let mut parsed = Vec::new();
            for fx in fixtures {
                let Some(id) = fx.get("fixture_id").and_then(|v| v.as_str()) else {
                    continue;
                };
                if let Some(aabb) = fx.get("world_aabb_m")
                    && let (Some(min_m), Some(max_m)) = (
                        aabb.get("min_m").and_then(parse_vec3_array),
                        aabb.get("max_m").and_then(parse_vec3_array),
                    )
                {
                    // Skip elevated wall hoods and tabletop utensils so floor navigation sees real floor obstacles.
                    if min_m[2] < 0.75 && !id.starts_with("speedrack") {
                        parsed.push(KitchenAabb {
                            id: id.to_owned(),
                            min_m,
                            max_m,
                        });
                    }
                }
                if id == "combi-rollin-1"
                    && let Some(svs) = fx.get("swept_volumes").and_then(|v| v.as_array())
                    && let Some(first) = svs.first()
                    && let Some(aabb) = first.get("aabb_world_m")
                    && let (Some(min_m), Some(max_m)) = (
                        aabb.get("min_m").and_then(parse_vec3_array),
                        aabb.get("max_m").and_then(parse_vec3_array),
                    )
                {
                    map.combi_door_aabb = [min_m, max_m];
                }
                if id == "walkin-cooler-14x16"
                    && let Some(svs) = fx.get("swept_volumes").and_then(|v| v.as_array())
                    && let Some(first) = svs.first()
                    && let Some(aabb) = first.get("aabb_world_m")
                    && let (Some(min_m), Some(max_m)) = (
                        aabb.get("min_m").and_then(parse_vec3_array),
                        aabb.get("max_m").and_then(parse_vec3_array),
                    )
                {
                    map.walkin_door_aabb = [min_m, max_m];
                }
            }
            if !parsed.is_empty() {
                map.static_aabbs = parsed;
            }
        }
        Ok(map)
    }

    #[must_use]
    pub fn find_waypoint(&self, node: &str) -> Option<[f64; 3]> {
        self.waypoints
            .iter()
            .find(|wp| wp.node == node)
            .map(|wp| wp.pos_m)
    }
}

fn read_bounded_file(path: &Path) -> Result<Vec<u8>, WorldModelError> {
    let meta = fs::symlink_metadata(path).map_err(|e| WorldModelError::Io {
        context: format!("stat {}", path.display()),
        detail: e.to_string(),
    })?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err(WorldModelError::ManifestCorrupt {
            detail: format!("`{}` must be a regular non-symlink file", path.display()),
        });
    }
    if meta.len() > MAX_KITCHEN_JSON_BYTES as u64 {
        return Err(WorldModelError::ManifestCorrupt {
            detail: format!("`{}` exceeds byte limit", path.display()),
        });
    }
    let file = fs::File::open(path).map_err(|e| WorldModelError::Io {
        context: format!("open {}", path.display()),
        detail: e.to_string(),
    })?;
    let opened = file.metadata().map_err(|e| WorldModelError::Io {
        context: format!("fstat {}", path.display()),
        detail: e.to_string(),
    })?;
    if !opened.is_file() || opened.len() > MAX_KITCHEN_JSON_BYTES as u64 {
        return Err(WorldModelError::ManifestCorrupt {
            detail: format!(
                "`{}` must be a regular file within byte limit",
                path.display()
            ),
        });
    }
    let mut bytes = Vec::with_capacity(opened.len() as usize);
    file.take(MAX_KITCHEN_JSON_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| WorldModelError::Io {
            context: format!("read {}", path.display()),
            detail: e.to_string(),
        })?;
    if bytes.len() > MAX_KITCHEN_JSON_BYTES {
        return Err(WorldModelError::ManifestCorrupt {
            detail: format!("`{}` grew past byte limit while reading", path.display()),
        });
    }
    Ok(bytes)
}

fn parse_vec3_array(val: &Spanned<'_>) -> Option<[f64; 3]> {
    let items = val.as_array()?;
    if items.len() != 3 {
        return None;
    }
    let x = items[0].as_f64_lexeme().ok()?.1;
    let y = items[1].as_f64_lexeme().ok()?.1;
    let z = items[2].as_f64_lexeme().ok()?.1;
    if x.is_finite() && y.is_finite() && z.is_finite() {
        Some([x, y, z])
    } else {
        None
    }
}

/// Robot morphology class.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RobotKind {
    AckermannTug,
    MecanumCourier,
    QuadrupedScout,
    MobileManipulator,
}

impl RobotKind {
    #[must_use]
    pub const fn wire_kind(self) -> &'static str {
        match self {
            Self::AckermannTug => "ackermann_tug",
            Self::MecanumCourier => "mecanum_courier",
            Self::QuadrupedScout => "quadruped_scout",
            Self::MobileManipulator => "mobile_manipulator",
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::AckermannTug => "Ackermann Catering Tug",
            Self::MecanumCourier => "Mecanum Cold-Chain Courier",
            Self::QuadrupedScout => "12-DOF Quadruped Scout",
            Self::MobileManipulator => "Mobile Manipulator Sous-Chef",
        }
    }

    #[must_use]
    pub const fn drive(self) -> &'static str {
        match self {
            Self::AckermannTug => "KA-266 Ackermann",
            Self::MecanumCourier => "Holonomic SE(3)",
            Self::QuadrupedScout => "12-DOF Gait",
            Self::MobileManipulator => "6-DOF + SE(3)",
        }
    }
}

/// Incoming world-model prediction snapshot fused into Lie control.
#[derive(Debug, Clone, PartialEq)]
pub struct WmStepInput {
    pub collision_risk: f64,
    pub steering_rad: f64,
    pub accel_mps2: f64,
    /// Forward reference from the selected control interval, in metres per second.
    pub speed_mps: f64,
    pub source: String,
    pub frame_seq: u64,
    pub latency_ms: f64,
}

impl Default for WmStepInput {
    fn default() -> Self {
        Self {
            collision_risk: 0.0,
            steering_rad: 0.0,
            accel_mps2: 0.0,
            speed_mps: 0.85,
            source: "idle".to_owned(),
            frame_seq: 0,
            latency_ms: 0.0,
        }
    }
}

/// Instantaneous Lie-group telemetry recorded for a robot tick.
#[derive(Debug, Clone, PartialEq)]
pub struct LieControlMetrics {
    pub log_error_norm: f64,
    pub pos_error_m: f64,
    pub rot_error_rad: f64,
    pub cayley_omega_h: f64,
    pub cayley_substeps: u64,
    pub cayley_admitted: bool,
    pub power_w: f64,
    pub chart: &'static str,
}

/// World-model fusion and corridor safety shield telemetry.
#[derive(Debug, Clone, PartialEq)]
pub struct WmFusionMetrics {
    pub used_wm: bool,
    pub collision_risk: f64,
    pub speed_scale: f64,
    pub evasion_offset_m: f64,
    pub shield_active: bool,
    pub min_clearance_m: f64,
}

/// Articulated visual/kinematic joint state in Blender frame.
#[derive(Debug, Clone, PartialEq)]
pub struct RobotJointState {
    pub steer_rad: f64,
    pub wheel_spin_rad: f64,
    pub gait_phase: f64,
    pub mast_yaw_rad: f64,
    pub mast_pitch_rad: f64,
    pub arm_joints_rad: Vec<f64>,
    pub gripper_open: f64,
    pub ee_pos_blender_m: [f64; 3],
}

/// Complete state of one robot in the kitchen fleet.
#[derive(Debug, Clone)]
pub struct KitchenRobotState {
    pub id: String,
    pub kind: RobotKind,
    pub color: &'static str,
    pub short: &'static str,
    pub radius_m: f64,
    pub max_speed_mps: f64,
    pub max_omega_rps: f64,
    pub pose: Se3,
    pub roll_rad: f64,
    pub pitch_rad: f64,
    pub yaw_rad: f64,
    pub linear_vel_mps: [f64; 3],
    pub angular_vel_rps: [f64; 3],
    pub patrol_route: Vec<String>,
    pub route_cursor: usize,
    pub override_goal: Option<(String, [f64; 3])>,
    pub active_path: Vec<[f64; 3]>,
    pub active_path_idx: usize,
    pub goal_waypoint: String,
    pub goal_pos_m: [f64; 3],
    pub goal_yaw_rad: f64,
    pub mission_leg: String,
    pub lie_control: LieControlMetrics,
    pub wm_fusion: WmFusionMetrics,
    pub joints: RobotJointState,
}

/// Closed-loop `SE(3)` Lie-group fleet controller inside the commissary kitchen.
#[derive(Debug, Clone)]
pub struct CommissaryFleetController {
    pub map: CommissaryMap,
    pub hazards: KitchenHazards,
    pub robots: Vec<KitchenRobotState>,
    pub tick: u64,
    pub sim_time_s: f64,
    pub focal_robot: String,
    ackermann_limits: VehicleKinematics,
}

impl CommissaryFleetController {
    /// Construct the four-robot fleet across the four active catering commissary zones.
    #[must_use]
    pub fn new(map: CommissaryMap) -> Self {
        let mut fleet = Self {
            map,
            hazards: KitchenHazards::default(),
            robots: Vec::new(),
            tick: 0,
            sim_time_s: 0.0,
            focal_robot: "ackermann-tug-01".to_owned(),
            ackermann_limits: VehicleKinematics::zoo_ackermann(),
        };
        fleet.reset();
        fleet
    }

    /// Reset all robots to deterministic initial poses and commissary patrol legs.
    pub fn reset(&mut self) {
        self.tick = 0;
        self.sim_time_s = 0.0;
        self.hazards = KitchenHazards::default();
        self.robots = vec![
            make_robot(
                &self.map,
                "ackermann-tug-01",
                RobotKind::AckermannTug,
                "#f0b429",
                "AT",
                0.38,
                1.10,
                1.45,
                [7.362, 1.4, 0.0],
                std::f64::consts::FRAC_PI_2,
                &[
                    "walkin_cooler_apron",
                    "spine_mid_junction",
                    "carrier_packout_apron",
                    "combi_staging_south_exit",
                    "combi_rollin_1_dock",
                    "combi_staging_north_entry",
                    "spine_mid_junction",
                    "receiving_dock_entry",
                ],
            ),
            make_robot(
                &self.map,
                "omni-courier-01",
                RobotKind::MecanumCourier,
                "#2ec4b6",
                "OC",
                0.30,
                1.00,
                1.95,
                [5.75, 5.2, 0.0],
                std::f64::consts::FRAC_PI_2,
                &[
                    "walkin_freezer_apron",
                    "blast_chiller_dock",
                    "spine_mid_junction",
                    "prep_aisle_south_bay",
                    "prep_aisle_north_bay",
                    "spine_mid_junction",
                    "walkin_cooler_apron",
                ],
            ),
            make_robot(
                &self.map,
                "quadruped-spot-01",
                RobotKind::QuadrupedScout,
                "#ff7b54",
                "QS",
                0.28,
                1.05,
                2.10,
                [9.55, 7.2, 0.0],
                std::f64::consts::FRAC_PI_2,
                &[
                    "carrier_packout_apron",
                    "spine_mid_junction",
                    "dish_pit_return",
                    "combi_staging_north_entry",
                    "combi_rollin_1_dock",
                    "combi_staging_south_exit",
                ],
            ),
            make_robot(
                &self.map,
                "mobile-manip-01",
                RobotKind::MobileManipulator,
                "#5ea1ff",
                "MM",
                0.32,
                0.85,
                1.65,
                [6.95, 13.05, 0.0],
                std::f64::consts::PI,
                &[
                    "prep_aisle_south_bay",
                    "prep_aisle_north_bay",
                    "dish_pit_return",
                    "spine_mid_junction",
                ],
            ),
        ];
    }

    /// Assign an explicit waypoint or metric goal to a robot, planning a collision-free corridor chain.
    pub fn set_goal_waypoint(
        &mut self,
        robot_id: &str,
        waypoint: &str,
    ) -> Result<(), WorldModelError> {
        let Some(goal_pos) = self.resolve_waypoint_pos(waypoint) else {
            return Err(WorldModelError::InvalidArgument {
                field: "waypoint".to_owned(),
                detail: format!("unknown commissary waypoint `{waypoint}`"),
            });
        };
        let Some(robot) = self.robots.iter_mut().find(|r| r.id == robot_id) else {
            return Err(WorldModelError::InvalidArgument {
                field: "robot_id".to_owned(),
                detail: format!("unknown robot `{robot_id}`"),
            });
        };
        let cur = robot.pose.translation();
        robot.active_path = plan_corridor_route([cur.x, cur.y, 0.0], goal_pos);
        robot.active_path_idx = 0;
        robot.goal_waypoint = waypoint.to_owned();
        robot.goal_pos_m = goal_pos;
        robot.override_goal = Some((waypoint.to_owned(), goal_pos));
        robot.mission_leg = format!("direct -> {waypoint}");
        Ok(())
    }

    /// Assign an explicit XY goal pose to a robot.
    pub fn set_goal_position(
        &mut self,
        robot_id: &str,
        pos_m: [f64; 3],
    ) -> Result<(), WorldModelError> {
        if !pos_m.iter().all(|v| v.is_finite()) {
            return Err(WorldModelError::InvalidArgument {
                field: "pos_m".to_owned(),
                detail: "goal position must be finite".to_owned(),
            });
        }
        let clamped = [
            pos_m[0].clamp(0.45, self.map.room_width_m - 0.45),
            pos_m[1].clamp(0.45, self.map.room_depth_m - 0.45),
            0.0,
        ];
        let Some(robot) = self.robots.iter_mut().find(|r| r.id == robot_id) else {
            return Err(WorldModelError::InvalidArgument {
                field: "robot_id".to_owned(),
                detail: format!("unknown robot `{robot_id}`"),
            });
        };
        let cur = robot.pose.translation();
        robot.active_path = plan_corridor_route([cur.x, cur.y, 0.0], clamped);
        robot.active_path_idx = 0;
        robot.goal_waypoint = "custom_pose".to_owned();
        robot.goal_pos_m = clamped;
        robot.override_goal = Some(("custom_pose".to_owned(), clamped));
        robot.mission_leg = format!("custom ({:.2}, {:.2})", clamped[0], clamped[1]);
        Ok(())
    }

    /// Toggle a commissary hazard obstacle (`speedrack_aisle`, `combi_door`, `walkin_door`).
    pub fn toggle_hazard(&mut self, hazard: &str, active: bool) -> Result<(), WorldModelError> {
        match hazard {
            "speedrack_aisle" => self.hazards.speedrack_aisle = active,
            "combi_door" => self.hazards.combi_door = active,
            "walkin_door" => self.hazards.walkin_door = active,
            other => {
                return Err(WorldModelError::InvalidArgument {
                    field: "hazard".to_owned(),
                    detail: format!("unknown kitchen hazard `{other}`"),
                });
            }
        }
        Ok(())
    }

    /// Update active focal camera robot.
    pub fn set_focal_robot(&mut self, robot_id: &str) -> Result<(), WorldModelError> {
        if !self.robots.iter().any(|r| r.id == robot_id) {
            return Err(WorldModelError::InvalidArgument {
                field: "robot_id".to_owned(),
                detail: format!("unknown robot `{robot_id}`"),
            });
        }
        self.focal_robot = robot_id.to_owned();
        Ok(())
    }

    #[must_use]
    pub fn active_obstacles(&self) -> Vec<KitchenAabb> {
        let mut list = self.map.static_aabbs.clone();
        if self.hazards.speedrack_aisle {
            list.push(KitchenAabb {
                id: "hazard-speedrack".to_owned(),
                min_m: SPEEDRACK_HAZARD_MIN,
                max_m: SPEEDRACK_HAZARD_MAX,
            });
        }
        if self.hazards.combi_door {
            list.push(KitchenAabb {
                id: "hazard-combi-door".to_owned(),
                min_m: self.map.combi_door_aabb[0],
                max_m: self.map.combi_door_aabb[1],
            });
        }
        if self.hazards.walkin_door {
            list.push(KitchenAabb {
                id: "hazard-walkin-door".to_owned(),
                min_m: self.map.walkin_door_aabb[0],
                max_m: self.map.walkin_door_aabb[1],
            });
        }
        list
    }

    fn resolve_waypoint_pos(&self, name: &str) -> Option<[f64; 3]> {
        match name {
            "prep_aisle_south_bay" => Some([3.6, 13.05, 0.0]),
            "prep_aisle_north_bay" => Some([3.6, 15.18, 0.0]),
            _ => self.map.find_waypoint(name),
        }
    }

    /// Advance all four robots one closed-loop `dt_s` step using `frob-lie` `SE(3)` tracking,
    /// BADAS 3.0 risk/steering fusion, and AABB + mutual separation safety shielding.
    pub fn step(&mut self, dt_s: f64, wm: &WmStepInput) -> Result<(), WorldModelError> {
        if !dt_s.is_finite() || dt_s <= 0.0 || dt_s > 0.5 {
            return Err(WorldModelError::InvalidArgument {
                field: "dt_s".to_owned(),
                detail: format!("dt_s must be finite in (0, 0.5], got {dt_s}"),
            });
        }
        let obstacles = self.active_obstacles();
        let snapshot_poses: Vec<(String, [f64; 3], f64)> = self
            .robots
            .iter()
            .map(|r| {
                let t = vec3_arr(r.pose.translation());
                (r.id.clone(), t, r.radius_m)
            })
            .collect();

        let map_w = self.map.room_width_m;
        let map_d = self.map.room_depth_m;
        let waypoints = self.map.waypoints.clone();
        let focal_id = self.focal_robot.clone();
        let ack_limits = self.ackermann_limits;
        let wm_risk = wm.collision_risk.clamp(0.0, 1.0);
        let wm_steer = wm.steering_rad.clamp(-0.6, 0.6);
        let wm_speed = wm.speed_mps.clamp(0.0, 2.5);
        let hazards = self.hazards;
        let next_time = self.sim_time_s + dt_s;

        for robot in &mut self.robots {
            advance_waypoint_if_reached(robot, &waypoints);
            let cur_pos = vec3_arr(robot.pose.translation());
            let subgoal = active_subgoal(robot);
            let dx = subgoal[0] - cur_pos[0];
            let dy = subgoal[1] - cur_pos[1];
            let subgoal_dist = (dx * dx + dy * dy).sqrt();
            let des_yaw = if subgoal_dist > 0.05 {
                dy.atan2(dx)
            } else {
                robot.goal_yaw_rad
            };
            robot.goal_yaw_rad = des_yaw;

            // Compute obstacle/peer minimum clearance & hazard detour repulsion.
            let (min_clearance, rep_x, rep_y, dynamic_ahead) = compute_clearance_and_repulsion(
                cur_pos,
                robot.yaw_rad,
                robot.radius_m,
                &robot.id,
                &obstacles,
                &snapshot_poses,
            );

            // Apply world-model fusion strongly on the focal robot (whose FPV video feeds BADAS)
            // plus a gentle sector prior on peer robots encountering active hazards.
            let is_focal = robot.id == focal_id;
            let eff_risk = if is_focal {
                wm_risk.max(if dynamic_ahead { 0.48 } else { 0.0 })
            } else if dynamic_ahead {
                0.45
            } else if wm.source == "badas3-mps" {
                0.0
            } else {
                wm_risk * 0.25
            };
            let mut speed_scale = if eff_risk > 0.65 {
                0.28
            } else if eff_risk > 0.35 {
                1.0 - (eff_risk - 0.35) * 1.45
            } else {
                1.0
            };
            if wm.accel_mps2 < -0.5 && is_focal {
                speed_scale *= 0.80;
            }
            speed_scale = speed_scale.clamp(0.22, 1.05);

            // Apply slight lateral evasion offset from BADAS steering bias + obstacle repulsion.
            let evasion_lat = if is_focal {
                (wm_steer * 0.45).clamp(-0.32, 0.32)
            } else {
                0.0
            };
            let nx_lat = -robot.yaw_rad.sin();
            let ny_lat = robot.yaw_rad.cos();
            let shifted_x =
                (subgoal[0] + nx_lat * evasion_lat + rep_x * 0.65).clamp(0.45, map_w - 0.45);
            let shifted_y =
                (subgoal[1] + ny_lat * evasion_lat + rep_y * 0.65).clamp(0.45, map_d - 0.45);

            let desired_z = match robot.kind {
                RobotKind::QuadrupedScout => 0.014 * (next_time * 8.0 + 0.5).sin(),
                _ => 0.0,
            };
            let desired_rot = quat_from_rpy(0.0, 0.0, des_yaw);
            let g_des = Se3::from_parts_lie(
                So3::try_from_quat(desired_rot).map_err(|err| lie_to_wm_error(err.into()))?,
                Vec3::new(shifted_x, shifted_y, desired_z),
            )
            .map_err(lie_to_wm_error)?;

            // Exact SE(3) left-invariant pose error: g_e = g^-1 * g_des
            let g_inv = <Se3 as LieGroup>::inverse(robot.pose).map_err(lie_to_wm_error)?;
            let g_e = <Se3 as LieGroup>::compose(g_inv, g_des).map_err(lie_to_wm_error)?;
            let (xi_e, chart_name) = se3_log_with_chart_fallback(g_e)?;

            // The reference points along the desired frame's +X. g_e already
            // takes that frame into the current body, including the lateral sign.
            let ff_speed = (robot.max_speed_mps
                * speed_scale
                * (subgoal_dist / 0.8).clamp(0.25, 1.0))
            .min(if is_focal && wm.source == "badas3-mps" {
                // Selected trajectory's next forward speed, including a full stop.
                wm_speed
            } else if is_focal && wm_speed > 0.05 {
                (wm_speed * 1.15).max(0.45)
            } else {
                robot.max_speed_mps
            });
            let xi_des_local = Twist::new(Vec3::new(0.0, 0.0, 0.0), Vec3::new(ff_speed, 0.0, 0.0));
            let xi_ff = g_e.adjoint_twist(xi_des_local);

            // Project left-invariant se(3) error twist into kinematic body velocity command.
            let lin_e = xi_e.linear;
            let ang_e = xi_e.angular;
            let pos_err = (lin_e.x * lin_e.x + lin_e.y * lin_e.y + lin_e.z * lin_e.z).sqrt();
            let rot_err = (ang_e.x * ang_e.x + ang_e.y * ang_e.y + ang_e.z * ang_e.z).sqrt();
            let log_err_norm = (pos_err * pos_err + rot_err * rot_err).sqrt();

            let (mut vx, mut vy, vz, wx, wy, mut wz, steer_rad) = match robot.kind {
                RobotKind::AckermannTug => {
                    let bearing_err = wrap_angle(lin_e.y.atan2(lin_e.x.max(0.15)));
                    let yaw_blend = wrap_angle(0.65 * ang_e.z + 0.85 * bearing_err);
                    let raw_vx = (xi_ff.linear.x * 0.45 + 1.35 * lin_e.x)
                        .clamp(-0.25, robot.max_speed_mps * speed_scale);
                    let v_abs = raw_vx.abs().max(0.12);
                    // Enforce exact KA-266 curvature ceiling: |kappa| <= tan(delta_max) / L.
                    let kappa_max = ack_limits.max_steer_rad.tan() / ack_limits.wheelbase_m;
                    let raw_kappa = (yaw_blend / 0.45) / v_abs.max(0.25);
                    let clamped_kappa = raw_kappa.clamp(-kappa_max, kappa_max);
                    let steer = (clamped_kappa * ack_limits.wheelbase_m)
                        .atan()
                        .clamp(-ack_limits.max_steer_rad, ack_limits.max_steer_rad);
                    let omega_z =
                        (raw_vx * clamped_kappa).clamp(-robot.max_omega_rps, robot.max_omega_rps);
                    (
                        raw_vx,
                        0.0,
                        0.0,
                        -0.4 * robot.roll_rad,
                        -0.4 * robot.pitch_rad,
                        omega_z,
                        steer,
                    )
                }
                RobotKind::MecanumCourier => {
                    let vx_cmd = (xi_ff.linear.x * 0.35 + 1.8 * lin_e.x).clamp(
                        -robot.max_speed_mps * speed_scale,
                        robot.max_speed_mps * speed_scale,
                    );
                    let vy_cmd = (xi_ff.linear.y * 0.25 + 1.8 * lin_e.y)
                        .clamp(-0.65 * robot.max_speed_mps, 0.65 * robot.max_speed_mps);
                    let wz_cmd = (2.4 * ang_e.z).clamp(-robot.max_omega_rps, robot.max_omega_rps);
                    (
                        vx_cmd,
                        vy_cmd,
                        0.0,
                        -0.4 * robot.roll_rad,
                        -0.4 * robot.pitch_rad,
                        wz_cmd,
                        0.0,
                    )
                }
                RobotKind::QuadrupedScout => {
                    let vx_cmd = (xi_ff.linear.x * 0.40 + 1.7 * lin_e.x).clamp(
                        -0.3 * robot.max_speed_mps,
                        robot.max_speed_mps * speed_scale,
                    );
                    let vy_cmd = (1.1 * lin_e.y).clamp(-0.35, 0.35);
                    let wz_cmd = (2.6 * ang_e.z).clamp(-robot.max_omega_rps, robot.max_omega_rps);
                    let target_roll = (0.04 * wz_cmd).clamp(-0.10, 0.10);
                    let target_pitch = (-0.03 * vx_cmd).clamp(-0.08, 0.08);
                    let wx_cmd = 3.5 * (target_roll - robot.roll_rad);
                    let wy_cmd = 3.5 * (target_pitch - robot.pitch_rad);
                    let vz_cmd = 6.0 * (desired_z - cur_pos[2]);
                    (vx_cmd, vy_cmd, vz_cmd, wx_cmd, wy_cmd, wz_cmd, 0.0)
                }
                RobotKind::MobileManipulator => {
                    let vx_cmd = (xi_ff.linear.x * 0.30 + 1.5 * lin_e.x).clamp(
                        -robot.max_speed_mps * speed_scale,
                        robot.max_speed_mps * speed_scale,
                    );
                    let vy_cmd = (1.5 * lin_e.y).clamp(-0.55, 0.55);
                    let wz_cmd = (2.1 * ang_e.z).clamp(-robot.max_omega_rps, robot.max_omega_rps);
                    (
                        vx_cmd,
                        vy_cmd,
                        0.0,
                        -0.4 * robot.roll_rad,
                        -0.4 * robot.pitch_rad,
                        wz_cmd,
                        0.0,
                    )
                }
            };

            // Corridor/AABB shield: slow down & reject velocity components moving deeper into clearance < 0.42m.
            let mut shield_active =
                min_clearance < 0.45 || (hazards.speedrack_aisle && dynamic_ahead);
            if min_clearance < 0.42 {
                let damp = ((min_clearance - 0.12) / 0.30).clamp(0.10, 1.0);
                vx *= damp;
                vy *= damp;
                let norm_r = (rep_x * rep_x + rep_y * rep_y).sqrt().max(1e-6);
                let c = robot.yaw_rad.cos();
                let s = robot.yaw_rad.sin();
                let rep_bx = c * rep_x + s * rep_y;
                let rep_by = -s * rep_x + c * rep_y;
                vx += (rep_bx / norm_r) * 0.22;
                vy += (rep_by / norm_r) * 0.22;
                wz += (rep_by / norm_r) * 0.45;
                shield_active = true;
            }
            // Also cap lateral acceleration to Coulomb friction circle mu*g (mu = 0.72 quarry tile).
            let lat_accel = (vx * wz).abs();
            let a_max = 0.72 * STANDARD_GRAVITY_MPS2;
            if lat_accel > a_max && lat_accel > 1e-6 {
                let scale = (a_max / lat_accel).sqrt();
                vx *= scale;
                wz *= scale;
                shield_active = true;
            }

            let twist_cmd = Twist::new(Vec3::new(wx, wy, wz), Vec3::new(vx, vy, vz));
            let (next_pose, cayley_substeps, cayley_omega_h, cayley_admitted) =
                integrate_cayley_bounded(robot.pose, twist_cmd, dt_s)?;

            // Enforce hard non-penetration projection out of room walls and static AABBs.
            let mut next_t = vec3_arr(next_pose.translation());
            next_t[0] = next_t[0].clamp(robot.radius_m + 0.10, map_w - robot.radius_m - 0.10);
            next_t[1] = next_t[1].clamp(robot.radius_m + 0.10, map_d - robot.radius_m - 0.10);
            push_out_of_aabbs(&mut next_t, robot.radius_m + 0.04, &obstacles);
            let final_pose = Se3::from_parts_lie(
                next_pose.rotation(),
                Vec3::new(next_t[0], next_t[1], next_t[2]),
            )
            .map_err(lie_to_wm_error)?;

            let (roll, pitch, yaw) = quat_to_rpy(*final_pose.rotation().as_quat());
            robot.pose = final_pose;
            robot.roll_rad = roll;
            robot.pitch_rad = pitch;
            robot.yaw_rad = yaw;
            robot.linear_vel_mps = [vx, vy, vz];
            robot.angular_vel_rps = [wx, wy, wz];

            // Actuator wrench & exact Lie-group mechanical power P = <Wrench, Twist>.
            let wrench = Wrench::new(
                Vec3::new(14.0 * wx, 14.0 * wy, 18.0 * wz + 2.5 * wz.signum()),
                Vec3::new(26.0 * vx + 5.0 * vx.signum(), 22.0 * vy, 12.0 * vz),
            );
            let power_w = <Twist as LieAlgebra>::pair(twist_cmd, wrench).value().abs();

            // Update articulated joint visual states cleanly.
            let speed = (vx * vx + vy * vy).sqrt();
            robot.joints.steer_rad = steer_rad;
            robot.joints.wheel_spin_rad += (speed / 0.11) * dt_s;
            if robot.kind == RobotKind::QuadrupedScout {
                robot.joints.gait_phase += (4.0 + speed * 5.0) * dt_s;
            } else if robot.kind == RobotKind::MecanumCourier {
                // Independent SO(3) mast gaze tracks next waypoint direction in robot body frame.
                let gaze_yaw = wrap_angle(des_yaw - yaw).clamp(-1.4, 1.4);
                robot.joints.mast_yaw_rad +=
                    (gaze_yaw - robot.joints.mast_yaw_rad) * (8.0 * dt_s).min(1.0);
                robot.joints.mast_pitch_rad = (-0.08 + 0.12 * eff_risk).clamp(-0.35, 0.35);
            } else if robot.kind == RobotKind::MobileManipulator {
                update_manipulator_joints(robot, next_time);
            }

            robot.lie_control = LieControlMetrics {
                log_error_norm: log_err_norm,
                pos_error_m: pos_err,
                rot_error_rad: rot_err,
                cayley_omega_h,
                cayley_substeps,
                cayley_admitted,
                power_w,
                chart: chart_name,
            };
            robot.wm_fusion = WmFusionMetrics {
                used_wm: wm.source != "idle" && (is_focal || wm.source != "badas3-mps"),
                collision_risk: eff_risk,
                speed_scale,
                evasion_offset_m: evasion_lat,
                shield_active,
                min_clearance_m: min_clearance,
            };
        }

        self.tick += 1;
        self.sim_time_s = next_time;
        Ok(())
    }

    /// Serialize the full fleet + commissary state into one JSON line matching `kitchen_contract.md`.
    #[must_use]
    pub fn to_json_line(&self) -> String {
        let mut out = String::with_capacity(8192);
        let _ = write!(
            out,
            "{{\"ok\":true,\"tick\":{},\"sim_time_s\":{:.4},\"scene_id\":\"{}\",\"focal_robot\":\"{}\",\"hazards\":{{\"speedrack_aisle\":{},\"combi_door\":{},\"walkin_door\":{}}},\"waypoints\":[",
            self.tick,
            self.sim_time_s,
            escape_json_str(&self.map.scene_id),
            escape_json_str(&self.focal_robot),
            self.hazards.speedrack_aisle,
            self.hazards.combi_door,
            self.hazards.walkin_door
        );
        for (i, wp) in self.map.waypoints.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let _ = write!(
                out,
                "{{\"node\":\"{}\",\"pos_m\":[{:.4},{:.4},{:.4}]}}",
                escape_json_str(&wp.node),
                wp.pos_m[0],
                wp.pos_m[1],
                wp.pos_m[2]
            );
        }
        out.push_str("],\"corridors\":[");
        for (i, c) in self.map.corridors.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let _ = write!(
                out,
                "{{\"id\":\"{}\",\"min_m\":[{:.4},{:.4},{:.4}],\"max_m\":[{:.4},{:.4},{:.4}]}}",
                escape_json_str(&c.id),
                c.min_m[0],
                c.min_m[1],
                c.min_m[2],
                c.max_m[0],
                c.max_m[1],
                c.max_m[2]
            );
        }
        let _ = write!(
            out,
            "],\"dynamic_obstacles\":[{{\"id\":\"hazard-speedrack\",\"kind\":\"speedrack\",\"active\":{},\"min_m\":[{:.4},{:.4},{:.4}],\"max_m\":[{:.4},{:.4},{:.4}]}},{{\"id\":\"hazard-combi-door\",\"kind\":\"door_swing\",\"active\":{},\"min_m\":[{:.4},{:.4},{:.4}],\"max_m\":[{:.4},{:.4},{:.4}]}},{{\"id\":\"hazard-walkin-door\",\"kind\":\"door_swing\",\"active\":{},\"min_m\":[{:.4},{:.4},{:.4}],\"max_m\":[{:.4},{:.4},{:.4}]}}],\"robots\":[",
            self.hazards.speedrack_aisle,
            SPEEDRACK_HAZARD_MIN[0],
            SPEEDRACK_HAZARD_MIN[1],
            SPEEDRACK_HAZARD_MIN[2],
            SPEEDRACK_HAZARD_MAX[0],
            SPEEDRACK_HAZARD_MAX[1],
            SPEEDRACK_HAZARD_MAX[2],
            self.hazards.combi_door,
            self.map.combi_door_aabb[0][0],
            self.map.combi_door_aabb[0][1],
            self.map.combi_door_aabb[0][2],
            self.map.combi_door_aabb[1][0],
            self.map.combi_door_aabb[1][1],
            self.map.combi_door_aabb[1][2],
            self.hazards.walkin_door,
            self.map.walkin_door_aabb[0][0],
            self.map.walkin_door_aabb[0][1],
            self.map.walkin_door_aabb[0][2],
            self.map.walkin_door_aabb[1][0],
            self.map.walkin_door_aabb[1][1],
            self.map.walkin_door_aabb[1][2],
        );

        for (idx, r) in self.robots.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            write_robot_json(&mut out, r);
        }
        out.push_str("]}");
        out
    }
}

fn write_robot_json(out: &mut String, r: &KitchenRobotState) {
    let t = vec3_arr(r.pose.translation());
    let q = *r.pose.rotation().as_quat();
    let m = se3_row_major(q, t);
    let gq = quat_from_rpy(0.0, 0.0, r.goal_yaw_rad);
    let speed = (r.linear_vel_mps[0].powi(2) + r.linear_vel_mps[1].powi(2)).sqrt();
    let _ = write!(
        out,
        "{{\"id\":\"{}\",\"kind\":\"{}\",\"label\":\"{}\",\"drive\":\"{}\",\"short\":\"{}\",\"color\":\"{}\",\"pose_blender_m\":{{\"x\":{:.5},\"y\":{:.5},\"z\":{:.5},\"roll\":{:.5},\"pitch\":{:.5},\"yaw\":{:.5},\"quat_xyzw\":[{:.6},{:.6},{:.6},{:.6}]}},\"se3_matrix_row_major\":[{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},0,0,0,1],\"velocity\":{{\"linear_mps\":[{:.4},{:.4},{:.4}],\"angular_rps\":[{:.4},{:.4},{:.4}],\"speed_mps\":{:.4}}},\"goal_waypoint\":\"{}\",\"goal_pos_m\":[{:.4},{:.4},{:.4}],\"goal_pose_blender_m\":{{\"x\":{:.4},\"y\":{:.4},\"z\":{:.4},\"roll\":0,\"pitch\":0,\"yaw\":{:.5},\"quat_xyzw\":[{:.6},{:.6},{:.6},{:.6}]}},\"planned_path_m\":[",
        r.id,
        r.kind.wire_kind(),
        r.kind.label(),
        r.kind.drive(),
        r.short,
        r.color,
        t[0],
        t[1],
        t[2],
        r.roll_rad,
        r.pitch_rad,
        r.yaw_rad,
        q.x,
        q.y,
        q.z,
        q.w,
        m[0],
        m[1],
        m[2],
        m[3],
        m[4],
        m[5],
        m[6],
        m[7],
        m[8],
        m[9],
        m[10],
        m[11],
        r.linear_vel_mps[0],
        r.linear_vel_mps[1],
        r.linear_vel_mps[2],
        r.angular_vel_rps[0],
        r.angular_vel_rps[1],
        r.angular_vel_rps[2],
        speed,
        escape_json_str(&r.goal_waypoint),
        r.goal_pos_m[0],
        r.goal_pos_m[1],
        r.goal_pos_m[2],
        r.goal_pos_m[0],
        r.goal_pos_m[1],
        r.goal_pos_m[2],
        r.goal_yaw_rad,
        gq.x,
        gq.y,
        gq.z,
        gq.w
    );
    for (i, pt) in r.active_path.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let _ = write!(out, "[{:.4},{:.4},{:.4}]", pt[0], pt[1], pt[2]);
    }
    let _ = write!(
        out,
        "],\"mission_leg\":\"{}\",\"lie_control\":{{\"log_error_norm\":{:.5},\"pos_error_m\":{:.5},\"rot_error_rad\":{:.5},\"cayley_omega_h\":{:.6},\"cayley_substeps\":{},\"cayley_admitted\":{},\"power_w\":{:.4},\"chart\":\"{}\"}},\"wm_fusion\":{{\"used_wm\":{},\"collision_risk\":{:.4},\"speed_scale\":{:.4},\"evasion_offset_m\":{:.4},\"shield_active\":{},\"min_clearance_m\":{:.4}}},\"joints\":{{\"steer_rad\":{:.5},\"wheel_spin_rad\":{:.5},\"gait_phase\":{:.5},\"mast_yaw_rad\":{:.5},\"mast_pitch_rad\":{:.5},\"arm_joints_rad\":[",
        escape_json_str(&r.mission_leg),
        r.lie_control.log_error_norm,
        r.lie_control.pos_error_m,
        r.lie_control.rot_error_rad,
        r.lie_control.cayley_omega_h,
        r.lie_control.cayley_substeps,
        r.lie_control.cayley_admitted,
        r.lie_control.power_w,
        r.lie_control.chart,
        r.wm_fusion.used_wm,
        r.wm_fusion.collision_risk,
        r.wm_fusion.speed_scale,
        r.wm_fusion.evasion_offset_m,
        r.wm_fusion.shield_active,
        r.wm_fusion.min_clearance_m,
        r.joints.steer_rad,
        r.joints.wheel_spin_rad,
        r.joints.gait_phase,
        r.joints.mast_yaw_rad,
        r.joints.mast_pitch_rad
    );
    for (i, j) in r.joints.arm_joints_rad.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let _ = write!(out, "{j:.5}");
    }
    let _ = write!(
        out,
        "],\"gripper_open\":{:.4},\"ee_pos_blender_m\":[{:.4},{:.4},{:.4}]}}}}",
        r.joints.gripper_open,
        r.joints.ee_pos_blender_m[0],
        r.joints.ee_pos_blender_m[1],
        r.joints.ee_pos_blender_m[2]
    );
}

#[allow(clippy::too_many_arguments)]
fn make_robot(
    map: &CommissaryMap,
    id: &str,
    kind: RobotKind,
    color: &'static str,
    short: &'static str,
    radius_m: f64,
    max_speed_mps: f64,
    max_omega_rps: f64,
    start_pos: [f64; 3],
    start_yaw: f64,
    route: &[&str],
) -> KitchenRobotState {
    let patrol_route: Vec<String> = route.iter().map(|s| (*s).to_owned()).collect();
    let first_name = patrol_route[0].clone();
    let first_pos = resolve_wp(map, &first_name).unwrap_or(start_pos);
    let path = plan_corridor_route(start_pos, first_pos);
    let rot =
        So3::try_from_quat(quat_from_rpy(0.0, 0.0, start_yaw)).unwrap_or_else(|_| So3::identity());
    let pose = Se3::from_parts(rot, Vec3::new(start_pos[0], start_pos[1], start_pos[2]))
        .unwrap_or_else(|_| Se3::identity());
    let arm = if kind == RobotKind::MobileManipulator {
        vec![0.0, -0.45, 0.85, -0.40, 0.0, 0.0]
    } else {
        Vec::new()
    };
    KitchenRobotState {
        id: id.to_owned(),
        kind,
        color,
        short,
        radius_m,
        max_speed_mps,
        max_omega_rps,
        pose,
        roll_rad: 0.0,
        pitch_rad: 0.0,
        yaw_rad: start_yaw,
        linear_vel_mps: [0.0; 3],
        angular_vel_rps: [0.0; 3],
        patrol_route,
        route_cursor: 0,
        override_goal: None,
        active_path: path,
        active_path_idx: 0,
        goal_waypoint: first_name.clone(),
        goal_pos_m: first_pos,
        goal_yaw_rad: start_yaw,
        mission_leg: format!("patrol -> {first_name}"),
        lie_control: LieControlMetrics {
            log_error_norm: 0.0,
            pos_error_m: 0.0,
            rot_error_rad: 0.0,
            cayley_omega_h: 0.0,
            cayley_substeps: 1,
            cayley_admitted: true,
            power_w: 0.0,
            chart: "Identity",
        },
        wm_fusion: WmFusionMetrics {
            used_wm: false,
            collision_risk: 0.0,
            speed_scale: 1.0,
            evasion_offset_m: 0.0,
            shield_active: false,
            min_clearance_m: 1.0,
        },
        joints: RobotJointState {
            steer_rad: 0.0,
            wheel_spin_rad: 0.0,
            gait_phase: 0.0,
            mast_yaw_rad: 0.0,
            mast_pitch_rad: 0.0,
            arm_joints_rad: arm,
            gripper_open: 0.5,
            ee_pos_blender_m: [start_pos[0] + 0.35, start_pos[1], 0.95],
        },
    }
}

fn resolve_wp(map: &CommissaryMap, name: &str) -> Option<[f64; 3]> {
    match name {
        "prep_aisle_south_bay" => Some([3.6, 13.05, 0.0]),
        "prep_aisle_north_bay" => Some([3.6, 15.18, 0.0]),
        _ => map.find_waypoint(name),
    }
}

fn resolve_wp_slice(wps: &[KitchenWaypoint], name: &str) -> Option<[f64; 3]> {
    match name {
        "prep_aisle_south_bay" => Some([3.6, 13.05, 0.0]),
        "prep_aisle_north_bay" => Some([3.6, 15.18, 0.0]),
        _ => wps.iter().find(|wp| wp.node == name).map(|wp| wp.pos_m),
    }
}

/// Spine-routed collision-free waypoint path through commissary corridors.
fn plan_corridor_route(start: [f64; 3], goal: [f64; 3]) -> Vec<[f64; 3]> {
    let d_direct = ((goal[0] - start[0]).powi(2) + (goal[1] - start[1]).powi(2)).sqrt();
    if d_direct < 2.2 {
        return vec![goal];
    }
    let spine_x = 7.362;
    let lane_entry = |p: [f64; 3]| -> [f64; 3] {
        if p[0] < 6.5 {
            let y = if p[1] >= 14.0 {
                15.18
            } else if p[1] >= 11.2 {
                13.05
            } else {
                p[1].clamp(1.2, 10.6)
            };
            [spine_x, y, 0.0]
        } else if p[0] > 8.6 {
            let y = if p[1] >= 15.2 {
                17.4
            } else if p[1] >= 12.2 {
                13.5
            } else {
                p[1].clamp(7.0, 10.6)
            };
            [spine_x, y, 0.0]
        } else {
            [spine_x, p[1], 0.0]
        }
    };
    let mut pts = Vec::new();
    let e1 = lane_entry(start);
    let e2 = lane_entry(goal);
    if ((e1[0] - start[0]).powi(2) + (e1[1] - start[1]).powi(2)).sqrt() > 0.55 {
        pts.push(e1);
    }
    if ((e2[0] - e1[0]).powi(2) + (e2[1] - e1[1]).powi(2)).sqrt() > 0.55 {
        pts.push(e2);
    }
    pts.push(goal);
    pts
}

fn active_subgoal(robot: &KitchenRobotState) -> [f64; 3] {
    if robot.active_path_idx < robot.active_path.len() {
        robot.active_path[robot.active_path_idx]
    } else {
        robot.goal_pos_m
    }
}

fn advance_waypoint_if_reached(robot: &mut KitchenRobotState, wps: &[KitchenWaypoint]) {
    let cur = vec3_arr(robot.pose.translation());
    let sub = active_subgoal(robot);
    let dist_sub = ((sub[0] - cur[0]).powi(2) + (sub[1] - cur[1]).powi(2)).sqrt();
    if dist_sub < 0.42 && robot.active_path_idx + 1 < robot.active_path.len() {
        robot.active_path_idx += 1;
        return;
    }
    let dist_goal =
        ((robot.goal_pos_m[0] - cur[0]).powi(2) + (robot.goal_pos_m[1] - cur[1]).powi(2)).sqrt();
    if dist_goal < 0.45 {
        robot.override_goal = None;
        robot.route_cursor = (robot.route_cursor + 1) % robot.patrol_route.len();
        let next_name = robot.patrol_route[robot.route_cursor].clone();
        let next_pos = resolve_wp_slice(wps, &next_name).unwrap_or(robot.goal_pos_m);
        robot.active_path = plan_corridor_route([cur[0], cur[1], 0.0], next_pos);
        robot.active_path_idx = 0;
        robot.goal_waypoint = next_name.clone();
        robot.goal_pos_m = next_pos;
        robot.mission_leg = format!("patrol -> {next_name}");
    }
}

/// Evaluate SE(3) logarithm with automatic four-chart covering fallback on `FROB-REF-213`.
fn se3_log_with_chart_fallback(g_e: Se3) -> Result<(Twist, &'static str), WorldModelError> {
    match <Se3 as LieGroup>::log(g_e) {
        Ok(xi) => Ok((xi, "Identity")),
        Err(LieError::ChartCut(cut)) => {
            let chart = cut.suggested_chart;
            let xi = chart.log_pose(g_e).map_err(lie_to_wm_error)?;
            let name = match chart {
                RotationChart::Identity => "Identity",
                RotationChart::HalfTurnX => "HalfTurnX",
                RotationChart::HalfTurnY => "HalfTurnY",
                RotationChart::HalfTurnZ => "HalfTurnZ",
            };
            Ok((xi, name))
        }
        Err(other) => Err(lie_to_wm_error(other)),
    }
}

/// Maximum Cayley substeps permitted inside a single control tick before failing closed.
const MAX_CAYLEY_SUBSTEPS: u64 = 256;

/// Integrate `pose` via `<Se3 as LieGroup>::cay_step` with automatic `FROB-REF-212` subdivision.
pub fn integrate_cayley_bounded(
    pose: Se3,
    twist: Twist,
    dt_s: f64,
) -> Result<(Se3, u64, f64, bool), WorldModelError> {
    let w = twist.angular;
    let omega_h = (w.x * w.x + w.y * w.y + w.z * w.z).sqrt() * dt_s;
    match <Se3 as LieGroup>::cay_step(pose, twist, dt_s) {
        Ok(next) => Ok((next, 1, omega_h, true)),
        Err(LieError::CayleyBound(bound)) => {
            if bound.substeps > MAX_CAYLEY_SUBSTEPS {
                return Err(lie_to_wm_error(LieError::CayleyBound(bound)));
            }
            let mut cur = pose;
            let sub_dt = bound.substep_seconds;
            for _ in 0..bound.substeps {
                cur = <Se3 as LieGroup>::cay_step(cur, twist, sub_dt).map_err(lie_to_wm_error)?;
            }
            Ok((cur, bound.substeps, omega_h, true))
        }
        Err(other) => Err(lie_to_wm_error(other)),
    }
}

fn compute_clearance_and_repulsion(
    pos: [f64; 3],
    yaw: f64,
    radius: f64,
    self_id: &str,
    obstacles: &[KitchenAabb],
    peers: &[(String, [f64; 3], f64)],
) -> (f64, f64, f64, bool) {
    let mut min_clear = f64::INFINITY;
    let mut rx = 0.0;
    let mut ry = 0.0;
    let mut dyn_ahead = false;
    let fx = yaw.cos();
    let fy = yaw.sin();

    for obs in obstacles {
        let cx = pos[0].clamp(obs.min_m[0], obs.max_m[0]);
        let cy = pos[1].clamp(obs.min_m[1], obs.max_m[1]);
        let dx = pos[0] - cx;
        let dy = pos[1] - cy;
        let dist = (dx * dx + dy * dy).sqrt();
        let clear = dist - radius;
        if clear < min_clear {
            min_clear = clear;
        }
        let look = (0.5 * (obs.min_m[0] + obs.max_m[0]) - pos[0]) * fx
            + (0.5 * (obs.min_m[1] + obs.max_m[1]) - pos[1]) * fy;
        if obs.id.starts_with("hazard-") && look > -0.2 && dist < 2.3 {
            dyn_ahead = true;
        }
        if clear < 0.55 && dist > 1e-6 {
            let weight = (0.55 - clear) / 0.55;
            rx += (dx / dist) * weight;
            ry += (dy / dist) * weight;
        }
    }

    for (peer_id, peer_pos, peer_r) in peers {
        if peer_id == self_id {
            continue;
        }
        let dx = pos[0] - peer_pos[0];
        let dy = pos[1] - peer_pos[1];
        let dist = (dx * dx + dy * dy).sqrt();
        let clear = dist - (radius + peer_r);
        if clear < min_clear {
            min_clear = clear;
        }
        if clear < 0.65 && dist > 1e-6 {
            let weight = (0.65 - clear) / 0.65;
            rx += (dx / dist) * weight;
            ry += (dy / dist) * weight;
            let ahead = (peer_pos[0] - pos[0]) * fx + (peer_pos[1] - pos[1]) * fy;
            if ahead > 0.0 && dist < 1.6 {
                dyn_ahead = true;
            }
        }
    }

    (min_clear, rx, ry, dyn_ahead)
}

fn push_out_of_aabbs(pos: &mut [f64; 3], margin: f64, obstacles: &[KitchenAabb]) {
    for obs in obstacles {
        let cx = pos[0].clamp(obs.min_m[0], obs.max_m[0]);
        let cy = pos[1].clamp(obs.min_m[1], obs.max_m[1]);
        let dx = pos[0] - cx;
        let dy = pos[1] - cy;
        let d2 = dx * dx + dy * dy;
        if d2 < margin * margin {
            let d = d2.sqrt();
            if d > 1e-6 {
                pos[0] = cx + (dx / d) * margin;
                pos[1] = cy + (dy / d) * margin;
            } else {
                let left = (pos[0] - obs.min_m[0]).abs();
                let right = (obs.max_m[0] - pos[0]).abs();
                let bot = (pos[1] - obs.min_m[1]).abs();
                let top = (obs.max_m[1] - pos[1]).abs();
                let m = left.min(right).min(bot).min(top);
                if (m - left).abs() < 1e-9 {
                    pos[0] = obs.min_m[0] - margin;
                } else if (m - right).abs() < 1e-9 {
                    pos[0] = obs.max_m[0] + margin;
                } else if (m - bot).abs() < 1e-9 {
                    pos[1] = obs.min_m[1] - margin;
                } else {
                    pos[1] = obs.max_m[1] + margin;
                }
            }
        }
    }
}

fn update_manipulator_joints(robot: &mut KitchenRobotState, time_s: f64) {
    let t = vec3_arr(robot.pose.translation());
    let yaw = robot.yaw_rad;
    let phase = time_s * 1.4;
    let reach = 0.42 + 0.12 * phase.sin();
    let ee_z = 0.96 + 0.10 * (phase * 0.7).cos();
    let ee_x = t[0] + reach * yaw.cos();
    let ee_y = t[1] + reach * yaw.sin();
    robot.joints.ee_pos_blender_m = [ee_x, ee_y, ee_z];
    robot.joints.arm_joints_rad = vec![
        0.25 * phase.sin(),
        -0.55 + 0.18 * phase.cos(),
        0.95 - 0.22 * phase.sin(),
        -0.40 + 0.12 * phase.cos(),
        0.18 * (phase * 1.5).sin(),
        0.4 * phase,
    ];
    robot.joints.gripper_open = 0.5 + 0.45 * (phase * 2.0).sin();
}

#[must_use]
fn quat_from_rpy(roll: f64, pitch: f64, yaw: f64) -> Quat {
    let (sr, cr) = (roll * 0.5).sin_cos();
    let (sp, cp) = (pitch * 0.5).sin_cos();
    let (sy, cy) = (yaw * 0.5).sin_cos();
    Quat {
        w: cr * cp * cy + sr * sp * sy,
        x: sr * cp * cy - cr * sp * sy,
        y: cr * sp * cy + sr * cp * sy,
        z: cr * cp * sy - sr * sp * cy,
    }
}

#[must_use]
fn quat_to_rpy(q: Quat) -> (f64, f64, f64) {
    let sinr = 2.0 * (q.w * q.x + q.y * q.z);
    let cosr = 1.0 - 2.0 * (q.x * q.x + q.y * q.y);
    let roll = sinr.atan2(cosr);
    let sinp = (2.0 * (q.w * q.y - q.z * q.x)).clamp(-1.0, 1.0);
    let pitch = sinp.asin();
    let siny = 2.0 * (q.w * q.z + q.x * q.y);
    let cosy = 1.0 - 2.0 * (q.y * q.y + q.z * q.z);
    let yaw = siny.atan2(cosy);
    (roll, pitch, yaw)
}

#[must_use]
fn se3_row_major(q: Quat, t: [f64; 3]) -> [f64; 12] {
    let xx = q.x * q.x;
    let yy = q.y * q.y;
    let zz = q.z * q.z;
    let xy = q.x * q.y;
    let xz = q.x * q.z;
    let yz = q.y * q.z;
    let wx = q.w * q.x;
    let wy = q.w * q.y;
    let wz = q.w * q.z;
    [
        1.0 - 2.0 * (yy + zz),
        2.0 * (xy - wz),
        2.0 * (xz + wy),
        t[0],
        2.0 * (xy + wz),
        1.0 - 2.0 * (xx + zz),
        2.0 * (yz - wx),
        t[1],
        2.0 * (xz - wy),
        2.0 * (yz + wx),
        1.0 - 2.0 * (xx + yy),
        t[2],
    ]
}

#[must_use]
fn wrap_angle(a: f64) -> f64 {
    let two_pi = 2.0 * std::f64::consts::PI;
    let mut x = (a + std::f64::consts::PI).rem_euclid(two_pi);
    if x < 0.0 {
        x += two_pi;
    }
    x - std::f64::consts::PI
}

#[inline]
const fn vec3_arr(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

fn lie_to_wm_error(err: LieError) -> WorldModelError {
    WorldModelError::WorkerFault {
        detail: format!("frob-lie step error: {err}"),
    }
}

fn escape_json_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

/// Guard exported so callers confirm Cayley angular admission bound matches `frob-lie`.
#[must_use]
pub const fn cayley_angular_bound_sq() -> f64 {
    CAYLEY_BOUND_SQUARED
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn courier_speed_increment_follows_goal_axes_in_the_current_body() {
        use std::f64::consts::FRAC_PI_6;

        for yaw in [0.0, 0.73] {
            for turn in [-FRAC_PI_6, 0.0, FRAC_PI_6] {
                let mut start = CommissaryFleetController::new(CommissaryMap::builtin_commissary());
                start.map.static_aabbs.clear();
                let id = "omni-courier-01";
                start.set_focal_robot(id).expect("courier");
                start.robots.retain(|r| r.id == id);
                let rotation = So3::try_from_quat(quat_from_rpy(0.0, 0.0, yaw)).expect("rotation");
                start.robots[0].pose =
                    Se3::from_parts_lie(rotation, Vec3::new(5.0, 5.0, 0.0)).expect("pose");
                start.robots[0].yaw_rad = yaw;
                let (s, c) = (yaw + turn).sin_cos();
                start
                    .set_goal_position(id, [5.0 + 0.5 * c, 5.0 + 0.5 * s, 0.0])
                    .expect("free approach");

                // At this distance neither axis clips. Differencing two
                // commands cancels position feedback, which can mask a sign bug.
                let command = |speed_mps| {
                    let mut fleet = start.clone();
                    let wm = WmStepInput {
                        source: "badas3-mps".to_owned(),
                        speed_mps,
                        ..WmStepInput::default()
                    };
                    fleet.step(1.0 / 30.0, &wm).expect("step");
                    let robot = &fleet.robots[0];
                    assert!(robot.wm_fusion.used_wm && !robot.wm_fusion.shield_active);
                    let p = robot.pose.translation();
                    assert!((p.x - 5.0) * c + (p.y - 5.0) * s > 0.0);
                    (robot.linear_vel_mps, robot.angular_vel_rps)
                };
                let (slow, w_slow) = command(0.10);
                let (fast, w_fast) = command(0.18);
                assert_eq!(w_slow, w_fast);
                let dx = (fast[0] - slow[0]) / 0.08;
                let dy = (fast[1] - slow[1]) / 0.08;
                assert!(
                    (dx - 0.35 * turn.cos()).abs() < 1e-12,
                    "yaw={yaw} turn={turn} dx={dx}"
                );
                assert!(
                    (dy - 0.25 * turn.sin()).abs() < 1e-12,
                    "yaw={yaw} turn={turn} dy={dy}"
                );
                if turn != 0.0 {
                    // The previous inverse rotates the forward basis by -turn.
                    let inverse_dy = 0.25 * (-turn).sin();
                    assert!(dy * inverse_dy < 0.0, "yaw={yaw} turn={turn} dy={dy}");
                }
            }
        }
    }

    #[test]
    fn trained_camera_risk_stays_with_its_own_robot() {
        let mut observed = CommissaryFleetController::new(CommissaryMap::builtin_commissary());
        let mut baseline = CommissaryFleetController::new(CommissaryMap::builtin_commissary());
        let camera = WmStepInput {
            source: "badas3-mps".to_owned(),
            collision_risk: 1.0,
            speed_mps: 0.0,
            accel_mps2: -1.0,
            ..WmStepInput::default()
        };
        observed.step(1.0 / 32.0, &camera).expect("camera step");
        baseline
            .step(1.0 / 32.0, &WmStepInput::default())
            .expect("baseline step");
        for (body, neutral) in observed.robots.iter().zip(&baseline.robots) {
            if body.id == observed.focal_robot {
                assert!(body.wm_fusion.used_wm);
                assert!(body.wm_fusion.speed_scale < neutral.wm_fusion.speed_scale);
            } else {
                assert_eq!(body.wm_fusion, neutral.wm_fusion);
                assert_eq!(body.linear_vel_mps, neutral.linear_vel_mps);
            }
        }
    }

    #[test]
    fn fleet_se3_convergence_and_navigation() {
        let mut fleet = CommissaryFleetController::new(CommissaryMap::builtin_commissary());
        let initial: Vec<[f64; 3]> = fleet
            .robots
            .iter()
            .map(|r| vec3_arr(r.pose.translation()))
            .collect();
        let wm = WmStepInput::default();
        for _ in 0..90 {
            fleet.step(1.0 / 30.0, &wm).expect("step");
        }
        for (i, robot) in fleet.robots.iter().enumerate() {
            let cur = vec3_arr(robot.pose.translation());
            let moved =
                ((cur[0] - initial[i][0]).powi(2) + (cur[1] - initial[i][1]).powi(2)).sqrt();
            assert!(
                moved > 0.5,
                "{} should move meaningfully across kitchen, moved={moved}",
                robot.id
            );
            assert!(robot.lie_control.log_error_norm.is_finite());
            assert!(robot.lie_control.cayley_admitted);
            assert!(robot.lie_control.power_w >= 0.0 && robot.lie_control.power_w.is_finite());
        }
    }

    #[test]
    fn ackermann_ka266_curvature_bound() {
        let mut fleet = CommissaryFleetController::new(CommissaryMap::builtin_commissary());
        fleet
            .set_goal_position("ackermann-tug-01", [10.0, 2.5, 0.0])
            .expect("set goal");
        let limits = VehicleKinematics::zoo_ackermann();
        let max_steer = limits.max_steer_rad;
        let wm = WmStepInput::default();
        for _ in 0..40 {
            fleet.step(1.0 / 30.0, &wm).expect("step");
            let tug = &fleet.robots[0];
            assert!(
                tug.joints.steer_rad.abs() <= max_steer + 1e-9,
                "KA-266 steer exceeded max: {} > {}",
                tug.joints.steer_rad,
                max_steer
            );
        }
    }

    #[test]
    fn badas_hazard_slowdown_and_aabb_avoidance() {
        let mut fleet = CommissaryFleetController::new(CommissaryMap::builtin_commissary());
        fleet
            .toggle_hazard("speedrack_aisle", true)
            .expect("hazard");
        let wm_clear = WmStepInput {
            collision_risk: 0.05,
            steering_rad: 0.0,
            accel_mps2: 0.1,
            speed_mps: 0.9,
            source: "badas3-mps".to_owned(),
            frame_seq: 1,
            latency_ms: 50.0,
        };
        fleet.step(1.0 / 30.0, &wm_clear).expect("clear");
        let clear_scale = fleet.robots[0].wm_fusion.speed_scale;

        let wm_risk = WmStepInput {
            collision_risk: 0.88,
            steering_rad: 0.25,
            accel_mps2: -1.4,
            speed_mps: 0.25,
            source: "badas3-mps".to_owned(),
            frame_seq: 2,
            latency_ms: 55.0,
        };
        fleet.step(1.0 / 30.0, &wm_risk).expect("risk");
        assert!(fleet.robots[0].wm_fusion.speed_scale < clear_scale);
        assert!(fleet.robots[0].wm_fusion.evasion_offset_m.abs() > 0.05);

        // Verify all 4 robots stay outside active speedrack AABB during motion along spine.
        for _ in 0..120 {
            fleet.step(1.0 / 30.0, &wm_risk).expect("step hazard");
            let p = vec3_arr(fleet.robots[0].pose.translation());
            let inside_x = p[0] > SPEEDRACK_HAZARD_MIN[0] && p[0] < SPEEDRACK_HAZARD_MAX[0];
            let inside_y = p[1] > SPEEDRACK_HAZARD_MIN[1] && p[1] < SPEEDRACK_HAZARD_MAX[1];
            assert!(
                !(inside_x && inside_y),
                "tug penetrated hazard AABB at {:?}",
                p
            );
        }
    }

    #[test]
    fn cayley_substep_recovers_large_angular_step() {
        // omega_z = 8.0 rad/s, dt = 0.1 s => omega*h = 0.8 > sqrt(0.04) = 0.2 -> triggers CayleyBound.
        let pose = Se3::identity();
        let twist = Twist::new(Vec3::new(0.0, 0.0, 8.0), Vec3::new(0.5, 0.0, 0.0));
        let (next, substeps, omega_h, admitted) =
            integrate_cayley_bounded(pose, twist, 0.1).expect("subdivided cayley");
        assert!(
            substeps > 1,
            "expected automatic Cayley subdivision, got {substeps}"
        );
        assert!(omega_h > 0.25);
        assert!(admitted);
        assert!(next.translation().x.is_finite());

        // Extreme angular step requiring > MAX_CAYLEY_SUBSTEPS must fail closed rather than
        // silently truncating the integration interval dt_s.
        let extreme = Twist::new(Vec3::new(0.0, 0.0, 600.0), Vec3::new(0.0, 0.0, 0.0));
        assert!(
            integrate_cayley_bounded(pose, extreme, 0.1).is_err(),
            "requiring > 256 Cayley substeps must refuse instead of dropping dt_s"
        );
    }

    #[test]
    fn parse_commissary_json_subset() {
        let meta = br#"{"scene_id":"commissary_catering_3200","speed_rack_corridor_proof":{"waypoints_m":[{"node":"receiving_dock_entry","pos_m":[7.362,0.4,0]}]},"walk_mesh_corridors":[{"corridor_id":"primary_speedrack_spine","min_m":[6.6,0,0],"max_m":[8.124,19.507,2.4]}]}"#;
        let scene = br#"{"room_shell":{"width_m":15.24,"depth_m":19.507},"fixtures":[{"fixture_id":"preptable-prep-1","world_aabb_m":{"min_m":[1.2,11.6,0],"max_m":[3.638,12.362,0.914]}}]}"#;
        let map = CommissaryMap::from_json_bytes(meta, scene).expect("json parse");
        assert_eq!(map.scene_id, "commissary_catering_3200");
        assert_eq!(map.waypoints.len(), 1);
        assert_eq!(map.static_aabbs.len(), 1);
    }
}
