//! Labeled robotics training data-engine for BADAS-style video world models (`frob.wm.robotics-dataset/2`).
//!
//! Safety labels: every window names the shared label specification it follows (`label_spec_id`, `label_spec_b3`,
//! see [`crate::kitchen_safety_labels`]). This clearance-only engine reads no contact forces, so it keeps its own
//! geometric labels under the spec's `rust_geometric_labels` names (`geometric_collision`: clearance <= 0;
//! `geometric_near_miss`: 0 < clearance < 0.30 m or 0 < TTC < 1.5 s) and adds the spec's near miss
//! (`spec_near_miss`: TTC under 0.5 s while closing at 0.15 m/s or faster). Its maneuver taxonomy uses the spec's
//! unicycle-representability bounds, and `v0_mps` is BADAS's speed input from the last two 10 Hz poses.
//!
//! Produces deterministic (D0), zero-`unsafe` training windows directly compatible with BADAS 3.0's
//! 16-frame 8 Hz RGB input + `(20, 7)` anchor ego-frame `past_pose` contract, extended for
//! non-vehicle mobile robotics:
//! - **Omnidirectional SE(2) trajectory head labels** (`[64, 7]` = `[x_ego, y_ego, sin_dyaw,
//!   cos_dyaw, vx_body, vy_body, omega_z]` at `dt = 0.1 s`), representing turn-in-place, lateral
//!   strafing, diagonal crabbing, and reverse backing without unicycle singularities.
//! - **Vehicle `(a, kappa)` projection & mismatch quantifier**, measuring exact position and
//!   heading error when projecting a robotics trajectory onto BADAS's stopping unicycle integrator.
//! - **Exact analytical swept-circle Time-to-Collision (TTC)** against static/dynamic AABBs
//!   (Minkowski slabs + 4 corner discs) and moving peer robot discs, plus surface clearance,
//!   collision, and near-miss labels across the full 6.4 s horizon.
//! - **Multi-robot archetype & multi-camera mount extrinsics** (`CameraRigExtrinsics`).
//! - **Counterfactual clean-vs-hazard twin-rollout pairs** (`CounterfactualHazardPair`) under
//!   `kitchen-demo`, running identical initial states with and without an injected hazard.

use frob_core::canon::CanonWriter;
use frob_weights::domain_hash_hex;

use crate::WorldModelError;
use crate::kitchen_safety_labels::{
    self as spec, LATERAL_VY_ABOVE_MPS, LATERAL_VY_OVER_VX_ABOVE, PROJECTION_MAX_HEADING_ERROR_RAD,
    PROJECTION_MAX_POSITION_ERROR_M, REVERSE_VX_BELOW_MPS, TURN_IN_PLACE_RATE_ABOVE_RPS,
    TURN_IN_PLACE_SPEED_BELOW_MPS,
};
use crate::npy::{NpyArray, NpyDtype};

#[cfg(feature = "kitchen-demo")]
use crate::lie_control::{CommissaryFleetController, CommissaryMap, RobotKind, WmStepInput};

pub const ROBOTICS_DATASET_SCHEMA: &str = "frob.wm.robotics-dataset/2";
pub const COUNTERFACTUAL_PAIR_SCHEMA: &str = "frob.wm.counterfactual-pair/1";
pub const BADAS_CLIP_FRAMES: usize = 16;
pub const BADAS_PAST_POSE_STEPS: usize = 20;
pub const BADAS_FUTURE_HORIZON_STEPS: usize = 64;
pub const BADAS_TRAJECTORY_DT_S: f64 = 0.1;
/// Geometric near miss of this clearance-only engine (exported as `geometric_near_miss`), not the shared spec's.
pub const NEAR_MISS_CLEARANCE_M: f64 = 0.30;
/// Geometric near miss of this clearance-only engine (exported as `geometric_near_miss`), not the shared spec's.
pub const NEAR_MISS_TTC_S: f64 = 1.50;

/// The geometric near miss: a separated body can be close in space or approaching contact in time.
pub(crate) fn sample_is_near_miss(clearance_m: f64, ttc_s: Option<f64>) -> bool {
    clearance_m > 0.0
        && (clearance_m < NEAR_MISS_CLEARANCE_M
            || ttc_s.is_some_and(|t| t > 0.0 && t < NEAR_MISS_TTC_S))
}

/// Robot kinematic morphology class for multi-platform BADAS robotics training.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RobotArchetype {
    AckermannTug,
    MecanumCourier,
    QuadrupedScout,
    MobileManipulator,
    HumanoidBiped,
    DiffDriveCart,
}

impl RobotArchetype {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AckermannTug => "ackermann_tug",
            Self::MecanumCourier => "mecanum_courier",
            Self::QuadrupedScout => "quadruped_scout",
            Self::MobileManipulator => "mobile_manipulator",
            Self::HumanoidBiped => "humanoid_biped",
            Self::DiffDriveCart => "diff_drive_cart",
        }
    }

    /// True if platform can rotate in place (`vx == 0, vy == 0, omega_z != 0`).
    #[must_use]
    pub const fn supports_turn_in_place(self) -> bool {
        !matches!(self, Self::AckermannTug)
    }

    /// True if platform can translate laterally (`vy != 0` with `vx == 0`).
    #[must_use]
    pub const fn supports_lateral_strafe(self) -> bool {
        matches!(
            self,
            Self::MecanumCourier
                | Self::QuadrupedScout
                | Self::MobileManipulator
                | Self::HumanoidBiped
        )
    }

    #[cfg(feature = "kitchen-demo")]
    #[must_use]
    pub const fn from_kitchen_kind(kind: RobotKind) -> Self {
        match kind {
            RobotKind::AckermannTug => Self::AckermannTug,
            RobotKind::MecanumCourier => Self::MecanumCourier,
            RobotKind::QuadrupedScout => Self::QuadrupedScout,
            RobotKind::MobileManipulator => Self::MobileManipulator,
        }
    }
}

/// Camera mount geometry & intrinsics in robot base frame (Z-up meters, right-handed RPY).
#[derive(Debug, Clone, PartialEq)]
pub struct CameraRigExtrinsics {
    pub rig_id: String,
    pub robot_id: String,
    pub archetype: RobotArchetype,
    pub mount_name: String,
    pub mount_xyz_m: [f64; 3],
    pub mount_rpy_rad: [f64; 3],
    pub hfov_deg: f64,
    pub width_px: u32,
    pub height_px: u32,
    pub fps_hz: f64,
}

impl CameraRigExtrinsics {
    /// Standard camera rig variations (egocentric mast/head, mid-chassis wide, low bumper)
    /// for multi-viewpoint synthetic robotics dataset generation in BADAS 256x256 @ 8 Hz format.
    #[must_use]
    pub fn default_rigs_for_archetype(robot_id: &str, archetype: RobotArchetype) -> Vec<Self> {
        let base_mounts: &[(&str, [f64; 3], [f64; 3], f64)] = match archetype {
            RobotArchetype::AckermannTug => &[
                ("hood_egocentric", [0.42, 0.0, 0.78], [0.0, 0.08, 0.0], 90.0),
                ("bumper_low", [0.50, 0.0, 0.34], [0.0, 0.02, 0.0], 110.0),
                ("mast_high", [0.15, 0.0, 1.35], [0.0, 0.22, 0.0], 85.0),
            ],
            RobotArchetype::MecanumCourier => &[
                ("mast_gaze", [0.18, 0.0, 1.18], [0.0, 0.14, 0.0], 95.0),
                ("chassis_front", [0.30, 0.0, 0.55], [0.0, 0.05, 0.0], 105.0),
            ],
            RobotArchetype::QuadrupedScout => &[
                ("head_front", [0.36, 0.0, 0.52], [0.0, 0.06, 0.0], 100.0),
                ("back_elevated", [0.08, 0.0, 0.74], [0.0, 0.16, 0.0], 90.0),
            ],
            RobotArchetype::MobileManipulator => &[
                ("torso_wide", [0.24, 0.0, 1.12], [0.0, 0.18, 0.0], 95.0),
                ("base_lidar_cam", [0.32, 0.0, 0.42], [0.0, 0.04, 0.0], 110.0),
            ],
            RobotArchetype::HumanoidBiped => &[
                ("head_egocentric", [0.12, 0.0, 1.62], [0.0, 0.24, 0.0], 90.0),
                ("chest_wide", [0.16, 0.0, 1.28], [0.0, 0.15, 0.0], 105.0),
            ],
            RobotArchetype::DiffDriveCart => &[
                ("deck_front", [0.34, 0.0, 0.68], [0.0, 0.10, 0.0], 95.0),
                ("handle_high", [-0.10, 0.0, 1.15], [0.0, 0.20, 0.0], 90.0),
            ],
        };
        base_mounts
            .iter()
            .map(|(mount, xyz, rpy, fov)| Self {
                rig_id: format!("{robot_id}:{mount}"),
                robot_id: robot_id.to_owned(),
                archetype,
                mount_name: (*mount).to_owned(),
                mount_xyz_m: *xyz,
                mount_rpy_rad: *rpy,
                hfov_deg: *fov,
                width_px: 256,
                height_px: 256,
                fps_hz: 8.0,
            })
            .collect()
    }

    pub fn validate(&self) -> Result<(), WorldModelError> {
        if self.rig_id.is_empty() || self.robot_id.is_empty() || self.mount_name.is_empty() {
            return Err(WorldModelError::InvalidArgument {
                field: "rig".to_owned(),
                detail: "rig_id, robot_id, and mount_name must be non-empty".to_owned(),
            });
        }
        if !self.mount_xyz_m.iter().all(|v| v.is_finite())
            || !self.mount_rpy_rad.iter().all(|v| v.is_finite())
            || !self.hfov_deg.is_finite()
            || !(10.0..=175.0).contains(&self.hfov_deg)
            || !self.fps_hz.is_finite()
            || self.fps_hz <= 0.0
            || self.width_px == 0
            || self.height_px == 0
        {
            return Err(WorldModelError::InvalidArgument {
                field: "rig".to_owned(),
                detail: "camera rig extrinsics/intrinsics must be finite and in valid ranges"
                    .to_owned(),
            });
        }
        Ok(())
    }
}

/// 2D axis-aligned obstacle footprint in world XY meters.
#[derive(Debug, Clone, PartialEq)]
pub struct Aabb2d {
    pub id: String,
    pub kind: String,
    pub min_xy: [f64; 2],
    pub max_xy: [f64; 2],
}

/// 2D moving circular peer/human obstacle in world XY meters.
#[derive(Debug, Clone, PartialEq)]
pub struct MovingDisc2d {
    pub id: String,
    pub kind: String,
    pub pos_xy: [f64; 2],
    pub vel_xy: [f64; 2],
    pub radius_m: f64,
}

/// Exact instantaneous closest-clearance and analytical swept-circle TTC result.
#[derive(Debug, Clone, PartialEq)]
pub struct ClosestHazardHit {
    pub clearance_m: f64,
    pub ttc_s: Option<f64>,
    pub nearest_id: Option<String>,
    pub nearest_kind: String,
    pub ttc_hazard_id: Option<String>,
    pub ttc_hazard_kind: String,
    /// Closing speed on the TTC hazard [m/s]: the ego speed for a fixture, the relative speed for a peer.
    pub ttc_closing_mps: Option<f64>,
}

fn ray_vs_aabb_t_entry(
    p: [f64; 2],
    v: [f64; 2],
    x_min: f64,
    x_max: f64,
    y_min: f64,
    y_max: f64,
) -> Option<f64> {
    let mut t_enter = 0.0_f64;
    let mut t_exit = f64::INFINITY;
    for (pi, vi, lo, hi) in [(p[0], v[0], x_min, x_max), (p[1], v[1], y_min, y_max)] {
        if vi.abs() <= 1e-15 {
            if pi < lo || pi > hi {
                return None;
            }
        } else {
            let t1 = (lo - pi) / vi;
            let t2 = (hi - pi) / vi;
            let (tmin, tmax) = if t1 <= t2 { (t1, t2) } else { (t2, t1) };
            t_enter = t_enter.max(tmin);
            t_exit = t_exit.min(tmax);
            if t_exit < t_enter {
                return None;
            }
        }
    }
    if t_exit >= t_enter && t_enter.is_finite() && t_enter >= 0.0 {
        Some(t_enter)
    } else {
        None
    }
}

fn ray_vs_disc_t_entry(dp: [f64; 2], dv: [f64; 2], combined_radius: f64) -> Option<f64> {
    let r2 = combined_radius * combined_radius;
    let c = dp[0] * dp[0] + dp[1] * dp[1] - r2;
    if c <= 0.0 {
        return Some(0.0);
    }
    let a = dv[0] * dv[0] + dv[1] * dv[1];
    if a <= 1e-18 {
        return None;
    }
    let b = dp[0] * dv[0] + dp[1] * dv[1];
    if b >= 0.0 {
        return None;
    }
    let disc = b * b - a * c;
    if disc < 0.0 {
        return None;
    }
    let t = (-b - disc.sqrt()) / a;
    if t.is_finite() && t >= 0.0 {
        Some(t)
    } else {
        None
    }
}

/// Exact analytical swept-circle clearance and Time-to-Collision (TTC) against static/dynamic
/// AABBs (via exact Minkowski decomposition into 2 slabs + 4 corner discs) and moving peer discs.
#[must_use]
pub fn compute_analytical_ttc(
    ego_pos_xy: [f64; 2],
    ego_vel_xy: [f64; 2],
    ego_radius_m: f64,
    obstacles: &[Aabb2d],
    peers: &[MovingDisc2d],
) -> ClosestHazardHit {
    if !ego_pos_xy[0].is_finite()
        || !ego_pos_xy[1].is_finite()
        || !ego_vel_xy[0].is_finite()
        || !ego_vel_xy[1].is_finite()
        || !ego_radius_m.is_finite()
    {
        return ClosestHazardHit {
            clearance_m: f64::INFINITY,
            ttc_s: None,
            nearest_id: None,
            nearest_kind: "none".to_owned(),
            ttc_hazard_id: None,
            ttc_hazard_kind: "none".to_owned(),
            ttc_closing_mps: None,
        };
    }
    let r = ego_radius_m.max(0.0);
    let ego_speed_sq = ego_vel_xy[0] * ego_vel_xy[0] + ego_vel_xy[1] * ego_vel_xy[1];
    let mut min_clearance = f64::INFINITY;
    let mut nearest_id: Option<String> = None;
    let mut nearest_kind = "none".to_owned();

    let mut min_ttc: Option<f64> = None;
    let mut ttc_id: Option<String> = None;
    let mut ttc_kind = "none".to_owned();
    let mut ttc_closing: Option<f64> = None;
    let ego_speed = ego_speed_sq.sqrt();

    let mut consider_ttc = |cand: Option<f64>, id: &str, kind: &str, closing: f64| {
        if let Some(t) = cand
            && min_ttc.is_none_or(|cur| t < cur)
        {
            min_ttc = Some(t);
            ttc_id = Some(id.to_owned());
            ttc_kind = kind.to_owned();
            ttc_closing = Some(closing);
        }
    };

    for obs in obstacles {
        if !obs.min_xy[0].is_finite()
            || !obs.min_xy[1].is_finite()
            || !obs.max_xy[0].is_finite()
            || !obs.max_xy[1].is_finite()
        {
            continue;
        }
        let (lo_x, hi_x) = if obs.min_xy[0] <= obs.max_xy[0] {
            (obs.min_xy[0], obs.max_xy[0])
        } else {
            (obs.max_xy[0], obs.min_xy[0])
        };
        let (lo_y, hi_y) = if obs.min_xy[1] <= obs.max_xy[1] {
            (obs.min_xy[1], obs.max_xy[1])
        } else {
            (obs.max_xy[1], obs.min_xy[1])
        };
        let cx = ego_pos_xy[0].clamp(lo_x, hi_x);
        let cy = ego_pos_xy[1].clamp(lo_y, hi_y);
        let dist = (ego_pos_xy[0] - cx).hypot(ego_pos_xy[1] - cy);
        let clear = dist - r;
        if clear < min_clearance {
            min_clearance = clear;
            nearest_id = Some(obs.id.clone());
            nearest_kind = obs.kind.clone();
        }
        if clear <= 0.0 {
            consider_ttc(Some(0.0), &obs.id, &obs.kind, ego_speed);
            continue;
        }
        if ego_speed_sq <= 1e-18 {
            continue;
        }
        let mut obs_ttc: Option<f64> = None;
        let mut take_min = |cand: Option<f64>| {
            if let Some(t) = cand
                && obs_ttc.is_none_or(|cur| t < cur)
            {
                obs_ttc = Some(t);
            }
        };
        // Exact Minkowski sum of AABB with disc of radius `r`: 2 expanded slabs + 4 corner discs.
        take_min(ray_vs_aabb_t_entry(
            ego_pos_xy,
            ego_vel_xy,
            lo_x - r,
            hi_x + r,
            lo_y,
            hi_y,
        ));
        take_min(ray_vs_aabb_t_entry(
            ego_pos_xy,
            ego_vel_xy,
            lo_x,
            hi_x,
            lo_y - r,
            hi_y + r,
        ));
        for corner in [[lo_x, lo_y], [hi_x, lo_y], [lo_x, hi_y], [hi_x, hi_y]] {
            let dp = [ego_pos_xy[0] - corner[0], ego_pos_xy[1] - corner[1]];
            take_min(ray_vs_disc_t_entry(dp, ego_vel_xy, r));
        }
        consider_ttc(obs_ttc, &obs.id, &obs.kind, ego_speed);
    }

    for peer in peers {
        if !peer.pos_xy[0].is_finite()
            || !peer.pos_xy[1].is_finite()
            || !peer.vel_xy[0].is_finite()
            || !peer.vel_xy[1].is_finite()
            || !peer.radius_m.is_finite()
        {
            continue;
        }
        let dp = [
            ego_pos_xy[0] - peer.pos_xy[0],
            ego_pos_xy[1] - peer.pos_xy[1],
        ];
        let dv = [
            ego_vel_xy[0] - peer.vel_xy[0],
            ego_vel_xy[1] - peer.vel_xy[1],
        ];
        let combined = r + peer.radius_m.max(0.0);
        let clear = dp[0].hypot(dp[1]) - combined;
        if clear < min_clearance {
            min_clearance = clear;
            nearest_id = Some(peer.id.clone());
            nearest_kind = peer.kind.clone();
        }
        let ttc = ray_vs_disc_t_entry(dp, dv, combined);
        consider_ttc(ttc, &peer.id, &peer.kind, dv[0].hypot(dv[1]));
    }

    ClosestHazardHit {
        clearance_m: min_clearance,
        ttc_s: min_ttc,
        nearest_id,
        nearest_kind,
        ttc_hazard_id: ttc_id,
        ttc_hazard_kind: ttc_kind,
        ttc_closing_mps: ttc_closing,
    }
}

/// One ground-truth robot kinematics sample in world frame (Z-up meters, right-handed RPY).
#[derive(Debug, Clone, PartialEq)]
pub struct TrajectorySampleWorld {
    pub t_s: f64,
    pub pos_m: [f64; 3],
    pub rpy_rad: [f64; 3],
    pub vel_body_mps: [f64; 3],
    pub omega_body_rps: [f64; 3],
    pub clearance_m: f64,
    pub ttc_s: Option<f64>,
    /// Closing speed on the TTC hazard [m/s], for the spec's near miss; `None` when unknown.
    pub ttc_closing_mps: Option<f64>,
    pub nearest_hazard_id: Option<String>,
    pub nearest_hazard_kind: String,
}

/// One future training label step (`k = 0..64` at `dt = 0.1 s`) carrying BOTH:
/// 1. Robotics-native omnidirectional SE(2) ego-frame pose + body-frame twist targets
///    (representing turn-in-place, lateral strafe, and reverse without singularities), AND
/// 2. Legacy vehicle `(a, kappa)` projection + per-step clearance/TTC/collision/near-miss labels.
#[derive(Debug, Clone, PartialEq)]
pub struct FutureSe2StepLabel {
    pub t_rel_s: f64,
    pub x_ego_m: f64,
    pub y_ego_m: f64,
    pub sin_dyaw: f64,
    pub cos_dyaw: f64,
    pub vx_body_mps: f64,
    pub vy_body_mps: f64,
    pub omega_z_rps: f64,
    pub vehicle_accel_mps2: f64,
    pub vehicle_kappa_inv_m: f64,
    pub unicycle_valid: bool,
    pub clearance_m: f64,
    pub ttc_s: Option<f64>,
    pub ttc_closing_mps: Option<f64>,
    /// Geometric collision (clearance <= 0), exported as `geometric_collision`.
    pub collision: bool,
    /// Geometric near miss, exported as `geometric_near_miss`.
    pub near_miss: bool,
    /// The shared spec's near miss (TTC under 0.5 s, closing at 0.15 m/s or faster).
    pub spec_near_miss: bool,
}

/// Maneuver classification & exact unicycle-head representation mismatch over the 6.4 s horizon.
#[derive(Debug, Clone, PartialEq)]
pub struct ManeuverTaxonomy {
    pub has_turn_in_place: bool,
    pub has_lateral_strafe: bool,
    pub has_reverse: bool,
    /// True iff the vehicle `(a, kappa)` head can faithfully reproduce this horizon in position & yaw.
    pub unicycle_representable: bool,
    pub max_abs_vy_mps: f64,
    pub max_abs_omega_rps: f64,
    /// Max Euclidean error (m) between BADAS stopping-unicycle rollout of `(a, kappa)` and true `(x_ego, y_ego)`.
    pub max_unicycle_pos_error_m: f64,
    /// Max heading error (rad) between BADAS stopping-unicycle rollout and true `dyaw` (exposes turn-in-place!).
    pub max_unicycle_heading_error_rad: f64,
}

/// Aggregated safety & hazard ground-truth labels over the future horizon.
#[derive(Debug, Clone, PartialEq)]
pub struct SafetyHorizonLabels {
    pub min_clearance_m: f64,
    pub min_ttc_s: Option<f64>,
    /// Geometric (exported with the `geometric_` prefix, like the two fields after it).
    pub collision_occurred: bool,
    pub time_to_first_collision_s: Option<f64>,
    pub near_miss_occurred: bool,
    /// A spec near miss within the horizon and no geometric collision.
    pub spec_near_miss_occurred: bool,
    pub nearest_hazard_id: Option<String>,
    pub nearest_hazard_kind: String,
}

/// One labeled robotics training window aligned with BADAS 3.0 video + `past_pose` inputs.
#[derive(Debug, Clone, PartialEq)]
pub struct RoboticsTrainingWindow {
    pub schema: String,
    pub clip_id: String,
    pub pair_id: String,
    pub counterfactual_arm: String,
    pub rig: CameraRigExtrinsics,
    pub anchor_time_s: f64,
    /// Ground-truth proprioceptive speed at `anchor_time_s` (for `speed_source="sensor"`).
    pub sensor_speed_mps: f64,
    /// BADAS's speed input: |dxy| / dt over the last sample before the anchor (`None` at the first sample).
    pub v0_mps: Option<f64>,
    /// The shared label specification these labels follow, and its digest.
    pub label_spec_id: String,
    pub label_spec_b3: String,
    /// `(20, 7)` anchor ego-frame history `[x, y, z, roll, pitch, sin_dyaw, cos_dyaw]` for `BADAS3Model.forward(past_pose=...)`.
    pub past_pose_20x7: Vec<[f64; 7]>,
    /// `(64,)` future robotics-native SE(2) + safety labels at `dt = 0.1 s`.
    pub future_se2: Vec<FutureSe2StepLabel>,
    pub maneuver_taxonomy: ManeuverTaxonomy,
    pub safety_horizon: SafetyHorizonLabels,
    pub active_hazards: Vec<String>,
    pub digest_b3: String,
}

/// Matched twin rollout of the identical robot/start/goal/camera rig with and without an injected hazard.
#[derive(Debug, Clone, PartialEq)]
pub struct CounterfactualHazardPair {
    pub schema: String,
    pub pair_id: String,
    pub hazard_name: String,
    pub clean: RoboticsTrainingWindow,
    pub hazard: RoboticsTrainingWindow,
    /// `hazard.min_clearance_m - clean.min_clearance_m` (negative means hazard tightened clearance).
    pub clearance_delta_m: f64,
    pub near_miss_flipped: bool,
    pub collision_flipped: bool,
    pub pair_digest_b3: String,
}

#[inline]
fn wrap_angle(a: f64) -> f64 {
    let wrapped =
        (a + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI;
    if wrapped <= -std::f64::consts::PI {
        std::f64::consts::PI
    } else {
        wrapped
    }
}

#[inline]
fn clean_zero(v: f64) -> f64 {
    if v == 0.0 { 0.0 } else { v }
}

/// Build BADAS 3.0's `(20, 7)` `past_pose` tensor in the anchor ego frame at `history[anchor_idx]`.
///
/// Each row is `[x_ego_m, y_ego_m, z_ego_m, roll_rad, pitch_rad, sin_dyaw, cos_dyaw]`.
/// If fewer than 20 history samples precede `anchor_idx`, the earliest sample is left-padded.
pub fn build_past_pose_20x7(
    history: &[TrajectorySampleWorld],
    anchor_idx: usize,
) -> Result<Vec<[f64; 7]>, WorldModelError> {
    if history.is_empty() || anchor_idx >= history.len() {
        return Err(WorldModelError::InvalidArgument {
            field: "anchor_idx".to_owned(),
            detail: "anchor_idx out of bounds for trajectory history".to_owned(),
        });
    }
    let anchor = &history[anchor_idx];
    let (sy0, cy0) = anchor.rpy_rad[2].sin_cos();
    let mut rows = Vec::with_capacity(BADAS_PAST_POSE_STEPS);
    for slot in 0..BADAS_PAST_POSE_STEPS {
        let back = BADAS_PAST_POSE_STEPS - 1 - slot;
        let idx = anchor_idx.saturating_sub(back);
        let s = &history[idx];
        let dx = s.pos_m[0] - anchor.pos_m[0];
        let dy = s.pos_m[1] - anchor.pos_m[1];
        let dz = s.pos_m[2] - anchor.pos_m[2];
        let x_ego = cy0 * dx + sy0 * dy;
        let y_ego = -sy0 * dx + cy0 * dy;
        let dyaw = wrap_angle(s.rpy_rad[2] - anchor.rpy_rad[2]);
        let (sdy, cdy) = dyaw.sin_cos();
        let row = [x_ego, y_ego, dz, s.rpy_rad[0], s.rpy_rad[1], sdy, cdy];
        if row.iter().any(|v| !v.is_finite()) {
            return Err(WorldModelError::InvalidArgument {
                field: "history".to_owned(),
                detail: "trajectory sample contained non-finite pose value".to_owned(),
            });
        }
        rows.push(row);
    }
    Ok(rows)
}

/// Construct a complete, verified `RoboticsTrainingWindow` from a sampled world-frame trajectory.
///
/// Requires at least `BADAS_FUTURE_HORIZON_STEPS` (64) future samples strictly after `anchor_idx`
/// spaced at nominal `dt_s` (`0.1 s`).
#[allow(clippy::too_many_arguments)]
pub fn build_robotics_training_window(
    clip_id: &str,
    pair_id: &str,
    counterfactual_arm: &str,
    rig: CameraRigExtrinsics,
    trajectory: &[TrajectorySampleWorld],
    anchor_idx: usize,
    dt_s: f64,
    active_hazards: Vec<String>,
) -> Result<RoboticsTrainingWindow, WorldModelError> {
    rig.validate()?;
    if clip_id.is_empty() || pair_id.is_empty() {
        return Err(WorldModelError::InvalidArgument {
            field: "clip_id".to_owned(),
            detail: "clip_id and pair_id must be non-empty".to_owned(),
        });
    }
    if !matches!(counterfactual_arm, "clean" | "hazard" | "standalone") {
        return Err(WorldModelError::InvalidArgument {
            field: "counterfactual_arm".to_owned(),
            detail: format!(
                "counterfactual_arm must be clean|hazard|standalone, got `{counterfactual_arm}`"
            ),
        });
    }
    if dt_s <= 0.0 || !(dt_s * BADAS_FUTURE_HORIZON_STEPS as f64).is_finite() {
        return Err(WorldModelError::InvalidArgument {
            field: "dt_s".to_owned(),
            detail: format!("dt_s must give a finite positive future horizon, got {dt_s}"),
        });
    }
    let required_end = anchor_idx
        .checked_add(BADAS_FUTURE_HORIZON_STEPS)
        .ok_or_else(|| WorldModelError::InvalidArgument {
            field: "anchor_idx".to_owned(),
            detail: "anchor_idx + future horizon overflows usize".to_owned(),
        })?;
    if required_end >= trajectory.len() {
        return Err(WorldModelError::InvalidArgument {
            field: "trajectory".to_owned(),
            detail: format!(
                "trajectory length {} too short for anchor_idx={anchor_idx} + {BADAS_FUTURE_HORIZON_STEPS} future steps",
                trajectory.len()
            ),
        });
    }

    // Early windows repeat the first pose for padding. Only actual samples consume clock ticks.
    let first = anchor_idx.saturating_sub(BADAS_PAST_POSE_STEPS - 1);
    for pair in trajectory[first..=required_end].windows(2) {
        let (before, after) = (pair[0].t_s, pair[1].t_s);
        let elapsed = after - before;
        // Allow timestamp rounding at a large clock origin, while still resolving this cadence.
        let roundoff = 4.0 * f64::EPSILON * before.abs().max(after.abs()).max(dt_s);
        let tolerance = roundoff.min(dt_s * 0.001);
        if !elapsed.is_finite() || elapsed <= 0.0 || (elapsed - dt_s).abs() > tolerance {
            return Err(WorldModelError::InvalidArgument {
                field: "trajectory".to_owned(),
                detail: format!(
                    "expected samples {dt_s} s apart, got timestamps {before} and {after}"
                ),
            });
        }
    }
    let past_pose_20x7 = build_past_pose_20x7(trajectory, anchor_idx)?;
    let anchor = &trajectory[anchor_idx];
    let (sy0, cy0) = anchor.rpy_rad[2].sin_cos();
    let sensor_speed_mps = anchor.vel_body_mps[0].hypot(anchor.vel_body_mps[1]);
    if !sensor_speed_mps.is_finite() {
        return Err(WorldModelError::InvalidArgument {
            field: "trajectory".to_owned(),
            detail: "non-finite anchor velocity".to_owned(),
        });
    }

    let mut future_se2 = Vec::with_capacity(BADAS_FUTURE_HORIZON_STEPS);
    let mut has_turn_in_place = false;
    let mut has_lateral_strafe = false;
    let mut has_reverse = false;
    let mut max_abs_vy = 0.0_f64;
    let mut max_abs_omega = 0.0_f64;

    let mut min_clearance = f64::INFINITY;
    let mut min_ttc: Option<f64> = None;
    let mut collision_occurred = false;
    let mut first_collision_t: Option<f64> = None;
    let mut near_miss_occurred = false;
    let mut spec_near_miss_seen = false;
    let mut nearest_id: Option<String> = None;
    let mut nearest_kind = "none".to_owned();

    // Unicycle forward rollout state matching BADAS `integrate_forward_stopping`.
    let mut uni_x = 0.0_f64;
    let mut uni_y = 0.0_f64;
    let mut uni_psi = 0.0_f64;
    let mut uni_v = anchor.vel_body_mps[0].max(0.0);
    let mut prev_fwd_v = anchor.vel_body_mps[0].max(0.0);
    let mut max_uni_pos_err = 0.0_f64;
    let mut max_uni_yaw_err = 0.0_f64;

    for k in 0..BADAS_FUTURE_HORIZON_STEPS {
        let s = &trajectory[anchor_idx + 1 + k];
        let t_rel_s = ((k + 1) as f64) * dt_s;
        let dx = s.pos_m[0] - anchor.pos_m[0];
        let dy = s.pos_m[1] - anchor.pos_m[1];
        let x_ego_m = cy0 * dx + sy0 * dy;
        let y_ego_m = -sy0 * dx + cy0 * dy;
        let dyaw = wrap_angle(s.rpy_rad[2] - anchor.rpy_rad[2]);
        let (sin_dyaw, cos_dyaw) = dyaw.sin_cos();

        let vx = s.vel_body_mps[0];
        let vy = s.vel_body_mps[1];
        let omega = s.omega_body_rps[2];
        if ![x_ego_m, y_ego_m, vx, vy, omega, s.clearance_m]
            .iter()
            .all(|v| v.is_finite())
            || s.ttc_s.is_some_and(|t| !t.is_finite() || t < 0.0)
        {
            return Err(WorldModelError::InvalidArgument {
                field: "trajectory".to_owned(),
                detail: "non-finite future trajectory sample or invalid ttc_s".to_owned(),
            });
        }

        let v_planar = vx.hypot(vy);
        let turn_in_place =
            v_planar < TURN_IN_PLACE_SPEED_BELOW_MPS && omega.abs() > TURN_IN_PLACE_RATE_ABOVE_RPS;
        let lateral_strafe =
            vy.abs() > LATERAL_VY_ABOVE_MPS && vy.abs() > LATERAL_VY_OVER_VX_ABOVE * vx.abs();
        let reverse = vx < REVERSE_VX_BELOW_MPS;
        has_turn_in_place |= turn_in_place;
        has_lateral_strafe |= lateral_strafe;
        has_reverse |= reverse;
        max_abs_vy = max_abs_vy.max(vy.abs());
        max_abs_omega = max_abs_omega.max(omega.abs());

        let fwd_v = vx.max(0.0);
        let vehicle_accel_mps2 = (fwd_v - prev_fwd_v) / dt_s;
        let vehicle_kappa_inv_m = if prev_fwd_v > 0.08 {
            (omega / prev_fwd_v).clamp(-5.0, 5.0)
        } else {
            0.0
        };
        let unicycle_valid = !turn_in_place && !lateral_strafe && !reverse;
        prev_fwd_v = fwd_v;

        // Roll projected (a, kappa) through BADAS stopping unicycle integrator.
        let (sp, cp) = uni_psi.sin_cos();
        uni_x += uni_v * cp * dt_s;
        uni_y += uni_v * sp * dt_s;
        uni_psi = wrap_angle(uni_psi + uni_v * vehicle_kappa_inv_m * dt_s);
        uni_v = (uni_v + vehicle_accel_mps2 * dt_s).max(0.0);

        let pos_err = (uni_x - x_ego_m).hypot(uni_y - y_ego_m);
        let yaw_err = wrap_angle(uni_psi - dyaw).abs();
        max_uni_pos_err = max_uni_pos_err.max(pos_err);
        max_uni_yaw_err = max_uni_yaw_err.max(yaw_err);

        let collision = s.clearance_m <= 0.0;
        let near_miss = sample_is_near_miss(s.clearance_m, s.ttc_s);
        let spec_near_miss = spec::is_near_miss(s.ttc_s, s.ttc_closing_mps);
        spec_near_miss_seen |= spec_near_miss;

        if s.clearance_m < min_clearance {
            min_clearance = s.clearance_m;
            nearest_id = s.nearest_hazard_id.clone();
            nearest_kind = s.nearest_hazard_kind.clone();
        }
        if let Some(t) = s.ttc_s
            && t.is_finite()
            && min_ttc.is_none_or(|cur| t < cur)
        {
            min_ttc = Some(t);
        }
        if collision {
            collision_occurred = true;
            if first_collision_t.is_none() {
                first_collision_t = Some(t_rel_s);
            }
        }
        near_miss_occurred |= near_miss;

        future_se2.push(FutureSe2StepLabel {
            t_rel_s,
            x_ego_m,
            y_ego_m,
            sin_dyaw,
            cos_dyaw,
            vx_body_mps: vx,
            vy_body_mps: vy,
            omega_z_rps: omega,
            vehicle_accel_mps2,
            vehicle_kappa_inv_m,
            unicycle_valid,
            clearance_m: s.clearance_m,
            ttc_s: s.ttc_s,
            ttc_closing_mps: s.ttc_closing_mps,
            collision,
            near_miss,
            spec_near_miss,
        });
    }

    let unicycle_representable = !has_turn_in_place
        && !has_lateral_strafe
        && !has_reverse
        && max_uni_pos_err <= PROJECTION_MAX_POSITION_ERROR_M
        && max_uni_yaw_err <= PROJECTION_MAX_HEADING_ERROR_RAD;
    let v0_mps = anchor_idx.checked_sub(1).map(|i| {
        let before = &trajectory[i];
        (anchor.pos_m[0] - before.pos_m[0]).hypot(anchor.pos_m[1] - before.pos_m[1]) / dt_s
    });

    let mut sorted_hazards = active_hazards;
    sorted_hazards.sort();
    sorted_hazards.dedup();

    let mut window = RoboticsTrainingWindow {
        schema: ROBOTICS_DATASET_SCHEMA.to_owned(),
        clip_id: clip_id.to_owned(),
        pair_id: pair_id.to_owned(),
        counterfactual_arm: counterfactual_arm.to_owned(),
        rig,
        anchor_time_s: anchor.t_s,
        sensor_speed_mps,
        v0_mps,
        label_spec_id: spec::LABEL_SPEC_ID.to_owned(),
        label_spec_b3: spec::LABEL_SPEC_B3.to_owned(),
        past_pose_20x7,
        future_se2,
        maneuver_taxonomy: ManeuverTaxonomy {
            has_turn_in_place,
            has_lateral_strafe,
            has_reverse,
            unicycle_representable,
            max_abs_vy_mps: max_abs_vy,
            max_abs_omega_rps: max_abs_omega,
            max_unicycle_pos_error_m: max_uni_pos_err,
            max_unicycle_heading_error_rad: max_uni_yaw_err,
        },
        safety_horizon: SafetyHorizonLabels {
            min_clearance_m: min_clearance,
            min_ttc_s: min_ttc,
            collision_occurred,
            time_to_first_collision_s: first_collision_t,
            near_miss_occurred,
            spec_near_miss_occurred: spec_near_miss_seen && !collision_occurred,
            nearest_hazard_id: nearest_id,
            nearest_hazard_kind: nearest_kind,
        },
        active_hazards: sorted_hazards,
        digest_b3: String::new(),
    };
    let canon = window.canonical_json()?;
    window.digest_b3 = domain_hash_hex(ROBOTICS_DATASET_SCHEMA, canon.as_bytes());
    Ok(window)
}

impl RoboticsTrainingWindow {
    /// Encode `(20, 7)` anchor ego-frame `past_pose` directly as a NumPy `.npy` float64 buffer
    /// matching `BADAS3Model.forward(past_pose=...)`.
    pub fn encode_past_pose_npy(&self) -> Result<Vec<u8>, WorldModelError> {
        let mut flat = Vec::with_capacity(self.past_pose_20x7.len() * 7);
        for row in &self.past_pose_20x7 {
            flat.extend_from_slice(row);
        }
        NpyArray::new(vec![self.past_pose_20x7.len(), 7], NpyDtype::F64, flat)?.encode_npy()
    }

    /// Encode `(64, 7)` robotics-native omnidirectional SE(2) trajectory target tensor
    /// `[x_ego_m, y_ego_m, sin_dyaw, cos_dyaw, vx_body_mps, vy_body_mps, omega_z_rps]` as `.npy`.
    pub fn encode_se2_target_npy(&self) -> Result<Vec<u8>, WorldModelError> {
        let mut flat = Vec::with_capacity(self.future_se2.len() * 7);
        for step in &self.future_se2 {
            flat.extend_from_slice(&[
                step.x_ego_m,
                step.y_ego_m,
                step.sin_dyaw,
                step.cos_dyaw,
                step.vx_body_mps,
                step.vy_body_mps,
                step.omega_z_rps,
            ]);
        }
        NpyArray::new(vec![self.future_se2.len(), 7], NpyDtype::F64, flat)?.encode_npy()
    }

    /// Deterministic D0 canonical JSON representation (strict alphabetical key order).
    pub fn canonical_json(&self) -> Result<String, WorldModelError> {
        let mut writer = CanonWriter::new();
        writer
            .value()
            .and_then(|v| {
                v.object(|o| {
                    o.array("active_hazards", |a| {
                        for h in &self.active_hazards {
                            a.push_str(h);
                        }
                        Ok(())
                    })?;
                    o.f64_shortest("anchor_time_s", clean_zero(self.anchor_time_s))?;
                    o.str("clip_id", &self.clip_id)?;
                    o.str("counterfactual_arm", &self.counterfactual_arm)?;
                    o.array("future_se2", |a| {
                        for step in &self.future_se2 {
                            a.push_object(|so| {
                                so.f64_shortest("clearance_m", clean_zero(step.clearance_m))?;
                                so.f64_shortest("cos_dyaw", clean_zero(step.cos_dyaw))?;
                                so.bool("geometric_collision", step.collision)?;
                                so.bool("geometric_near_miss", step.near_miss)?;
                                so.f64_shortest("omega_z_rps", clean_zero(step.omega_z_rps))?;
                                so.f64_shortest("sin_dyaw", clean_zero(step.sin_dyaw))?;
                                so.bool("spec_near_miss", step.spec_near_miss)?;
                                so.f64_shortest("t_rel_s", clean_zero(step.t_rel_s))?;
                                match step.ttc_closing_mps {
                                    Some(v) if v.is_finite() => {
                                        so.f64_shortest("ttc_closing_mps", clean_zero(v))?
                                    }
                                    _ => so.null("ttc_closing_mps")?,
                                }
                                match step.ttc_s {
                                    Some(t) if t.is_finite() => {
                                        so.f64_shortest("ttc_s", clean_zero(t))?;
                                    }
                                    _ => so.null("ttc_s")?,
                                }
                                so.bool("unicycle_valid", step.unicycle_valid)?;
                                so.f64_shortest(
                                    "vehicle_accel_mps2",
                                    clean_zero(step.vehicle_accel_mps2),
                                )?;
                                so.f64_shortest(
                                    "vehicle_kappa_inv_m",
                                    clean_zero(step.vehicle_kappa_inv_m),
                                )?;
                                so.f64_shortest("vx_body_mps", clean_zero(step.vx_body_mps))?;
                                so.f64_shortest("vy_body_mps", clean_zero(step.vy_body_mps))?;
                                so.f64_shortest("x_ego_m", clean_zero(step.x_ego_m))?;
                                so.f64_shortest("y_ego_m", clean_zero(step.y_ego_m))?;
                                Ok(())
                            })?;
                        }
                        Ok(())
                    })?;
                    o.str("label_spec_b3", &self.label_spec_b3)?;
                    o.str("label_spec_id", &self.label_spec_id)?;
                    o.object("maneuver_taxonomy", |mo| {
                        mo.bool(
                            "has_lateral_strafe",
                            self.maneuver_taxonomy.has_lateral_strafe,
                        )?;
                        mo.bool("has_reverse", self.maneuver_taxonomy.has_reverse)?;
                        mo.bool(
                            "has_turn_in_place",
                            self.maneuver_taxonomy.has_turn_in_place,
                        )?;
                        mo.f64_shortest(
                            "max_abs_omega_rps",
                            clean_zero(self.maneuver_taxonomy.max_abs_omega_rps),
                        )?;
                        mo.f64_shortest(
                            "max_abs_vy_mps",
                            clean_zero(self.maneuver_taxonomy.max_abs_vy_mps),
                        )?;
                        mo.f64_shortest(
                            "max_unicycle_heading_error_rad",
                            clean_zero(self.maneuver_taxonomy.max_unicycle_heading_error_rad),
                        )?;
                        mo.f64_shortest(
                            "max_unicycle_pos_error_m",
                            clean_zero(self.maneuver_taxonomy.max_unicycle_pos_error_m),
                        )?;
                        mo.bool(
                            "unicycle_representable",
                            self.maneuver_taxonomy.unicycle_representable,
                        )?;
                        Ok(())
                    })?;
                    o.str("pair_id", &self.pair_id)?;
                    o.array("past_pose_20x7", |a| {
                        for row in &self.past_pose_20x7 {
                            a.push_array(|ra| {
                                for &val in row {
                                    ra.push_f64_shortest(clean_zero(val))?;
                                }
                                Ok(())
                            })?;
                        }
                        Ok(())
                    })?;
                    o.object("rig", |ro| {
                        ro.str("archetype", self.rig.archetype.as_str())?;
                        ro.f64_shortest("fps_hz", clean_zero(self.rig.fps_hz))?;
                        ro.int53("height_px", i64::from(self.rig.height_px))?;
                        ro.f64_shortest("hfov_deg", clean_zero(self.rig.hfov_deg))?;
                        ro.str("mount_name", &self.rig.mount_name)?;
                        ro.array("mount_rpy_rad", |a| {
                            for &v in &self.rig.mount_rpy_rad {
                                a.push_f64_shortest(clean_zero(v))?;
                            }
                            Ok(())
                        })?;
                        ro.array("mount_xyz_m", |a| {
                            for &v in &self.rig.mount_xyz_m {
                                a.push_f64_shortest(clean_zero(v))?;
                            }
                            Ok(())
                        })?;
                        ro.str("rig_id", &self.rig.rig_id)?;
                        ro.str("robot_id", &self.rig.robot_id)?;
                        ro.int53("width_px", i64::from(self.rig.width_px))?;
                        Ok(())
                    })?;
                    o.object("safety_horizon", |so| {
                        so.bool(
                            "geometric_collision_occurred",
                            self.safety_horizon.collision_occurred,
                        )?;
                        so.bool(
                            "geometric_near_miss_occurred",
                            self.safety_horizon.near_miss_occurred,
                        )?;
                        match self.safety_horizon.time_to_first_collision_s {
                            Some(t) if t.is_finite() => {
                                so.f64_shortest(
                                    "geometric_time_to_first_collision_s",
                                    clean_zero(t),
                                )?;
                            }
                            _ => so.null("geometric_time_to_first_collision_s")?,
                        }
                        so.f64_shortest(
                            "min_clearance_m",
                            clean_zero(self.safety_horizon.min_clearance_m),
                        )?;
                        match self.safety_horizon.min_ttc_s {
                            Some(t) if t.is_finite() => {
                                so.f64_shortest("min_ttc_s", clean_zero(t))?;
                            }
                            _ => so.null("min_ttc_s")?,
                        }
                        match &self.safety_horizon.nearest_hazard_id {
                            Some(id) => so.str("nearest_hazard_id", id)?,
                            None => so.null("nearest_hazard_id")?,
                        }
                        so.str(
                            "nearest_hazard_kind",
                            &self.safety_horizon.nearest_hazard_kind,
                        )?;
                        so.bool(
                            "spec_near_miss_occurred",
                            self.safety_horizon.spec_near_miss_occurred,
                        )?;
                        Ok(())
                    })?;
                    o.str("schema", &self.schema)?;
                    o.f64_shortest("sensor_speed_mps", clean_zero(self.sensor_speed_mps))?;
                    match self.v0_mps {
                        Some(v) if v.is_finite() => o.f64_shortest("v0_mps", clean_zero(v))?,
                        _ => o.null("v0_mps")?,
                    }
                    Ok(())
                })
            })
            .map_err(|e| WorldModelError::WorkerFault {
                detail: format!("failed encoding robotics training window JSON: {e}"),
            })?;
        let bytes = writer
            .finish()
            .map_err(|e| WorldModelError::WorkerFault {
                detail: format!("failed finalizing robotics training window JSON: {e}"),
            })?
            .into_bytes();
        String::from_utf8(bytes).map_err(|e| WorldModelError::WorkerFault {
            detail: format!("non-UTF8 canonical robotics window JSON: {e}"),
        })
    }
}

/// Generate a matched counterfactual clean-vs-hazard twin rollout on `CommissaryFleetController`.
///
/// Both arms start from the exact same initial robot poses, goal, camera rig, and deterministic
/// Lie-group integrator. Only the named `hazard_name` (`"speedrack_aisle"`, `"combi_door"`, or
/// `"walkin_door"`) differs between `"clean"` and `"hazard"`.
#[cfg(feature = "kitchen-demo")]
#[allow(clippy::too_many_arguments)]
pub fn generate_counterfactual_hazard_pair(
    map: &CommissaryMap,
    robot_id: &str,
    rig: CameraRigExtrinsics,
    hazard_name: &str,
    goal_waypoint: Option<&str>,
    anchor_step_idx: usize,
) -> Result<CounterfactualHazardPair, WorldModelError> {
    rig.validate()?;
    let total_steps = anchor_step_idx
        .checked_add(BADAS_FUTURE_HORIZON_STEPS + 1)
        .ok_or_else(|| WorldModelError::InvalidArgument {
            field: "anchor_step_idx".to_owned(),
            detail: "anchor_step_idx overflows step horizon".to_owned(),
        })?;
    let pair_id = format!(
        "cf:{}:{}:{}:a{}",
        robot_id, rig.mount_name, hazard_name, anchor_step_idx
    );

    let run_arm = |hazard_active: bool,
                   arm: &str|
     -> Result<RoboticsTrainingWindow, WorldModelError> {
        let mut fleet = CommissaryFleetController::new(map.clone());
        fleet.set_focal_robot(robot_id)?;
        if let Some(wp) = goal_waypoint {
            fleet.set_goal_waypoint(robot_id, wp)?;
        }
        fleet.toggle_hazard(hazard_name, hazard_active)?;

        let wm = WmStepInput::default();
        let mut samples = Vec::with_capacity(total_steps);
        for step in 0..total_steps {
            if step > 0 {
                // Step at 30 Hz (3 substeps per 0.1 s label interval) for faithful Lie dynamics.
                for _ in 0..3 {
                    fleet.step(BADAS_TRAJECTORY_DT_S / 3.0, &wm)?;
                }
            }
            let obstacles: Vec<Aabb2d> = fleet
                .active_obstacles()
                .into_iter()
                .map(|o| {
                    let kind = if o.id.starts_with("hazard-") {
                        "dynamic_hazard"
                    } else {
                        "static_fixture"
                    };
                    Aabb2d {
                        id: o.id,
                        kind: kind.to_owned(),
                        min_xy: [o.min_m[0], o.min_m[1]],
                        max_xy: [o.max_m[0], o.max_m[1]],
                    }
                })
                .collect();
            let ego = fleet
                .robots
                .iter()
                .find(|r| r.id == robot_id)
                .ok_or_else(|| WorldModelError::InvalidArgument {
                    field: "robot_id".to_owned(),
                    detail: format!("unknown robot `{robot_id}`"),
                })?;
            let peers: Vec<MovingDisc2d> = fleet
                .robots
                .iter()
                .filter(|r| r.id != robot_id)
                .map(|r| {
                    let t = r.pose.translation();
                    let (sy, cy) = r.yaw_rad.sin_cos();
                    let vx_w = cy * r.linear_vel_mps[0] - sy * r.linear_vel_mps[1];
                    let vy_w = sy * r.linear_vel_mps[0] + cy * r.linear_vel_mps[1];
                    MovingDisc2d {
                        id: r.id.clone(),
                        kind: "peer_robot".to_owned(),
                        pos_xy: [t.x, t.y],
                        vel_xy: [vx_w, vy_w],
                        radius_m: r.radius_m,
                    }
                })
                .collect();
            let t = ego.pose.translation();
            let (sy, cy) = ego.yaw_rad.sin_cos();
            let vx_w = cy * ego.linear_vel_mps[0] - sy * ego.linear_vel_mps[1];
            let vy_w = sy * ego.linear_vel_mps[0] + cy * ego.linear_vel_mps[1];
            let hit =
                compute_analytical_ttc([t.x, t.y], [vx_w, vy_w], ego.radius_m, &obstacles, &peers);
            samples.push(TrajectorySampleWorld {
                t_s: fleet.sim_time_s,
                pos_m: [t.x, t.y, t.z],
                rpy_rad: [ego.roll_rad, ego.pitch_rad, ego.yaw_rad],
                vel_body_mps: ego.linear_vel_mps,
                omega_body_rps: ego.angular_vel_rps,
                clearance_m: hit.clearance_m,
                ttc_s: hit.ttc_s,
                ttc_closing_mps: hit.ttc_closing_mps,
                nearest_hazard_id: hit.ttc_hazard_id.or(hit.nearest_id),
                nearest_hazard_kind: if hit.ttc_s.is_some() {
                    hit.ttc_hazard_kind
                } else {
                    hit.nearest_kind
                },
            });
        }

        let active_hazards = if hazard_active {
            vec![hazard_name.to_owned()]
        } else {
            Vec::new()
        };
        let clip_id = format!("{pair_id}:{arm}");
        build_robotics_training_window(
            &clip_id,
            &pair_id,
            arm,
            rig.clone(),
            &samples,
            anchor_step_idx,
            BADAS_TRAJECTORY_DT_S,
            active_hazards,
        )
    };

    let clean = run_arm(false, "clean")?;
    let hazard = run_arm(true, "hazard")?;
    let clearance_delta_m =
        hazard.safety_horizon.min_clearance_m - clean.safety_horizon.min_clearance_m;
    let near_miss_flipped =
        !clean.safety_horizon.near_miss_occurred && hazard.safety_horizon.near_miss_occurred;
    let collision_flipped =
        !clean.safety_horizon.collision_occurred && hazard.safety_horizon.collision_occurred;
    let pair_preimage = format!(
        "{COUNTERFACTUAL_PAIR_SCHEMA}|{pair_id}|{hazard_name}|{}|{}",
        clean.digest_b3, hazard.digest_b3
    );
    let pair_digest_b3 = domain_hash_hex(COUNTERFACTUAL_PAIR_SCHEMA, pair_preimage.as_bytes());

    Ok(CounterfactualHazardPair {
        schema: COUNTERFACTUAL_PAIR_SCHEMA.to_owned(),
        pair_id,
        hazard_name: hazard_name.to_owned(),
        clean,
        hazard,
        clearance_delta_m,
        near_miss_flipped,
        collision_flipped,
        pair_digest_b3,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn training_window_uses_only_contiguous_measured_history_and_future() {
        let dt = 0.1;
        let rig =
            CameraRigExtrinsics::default_rigs_for_archetype("tug", RobotArchetype::AckermannTug)[0]
                .clone();
        let original: Vec<_> = (0..90)
            .map(|i| TrajectorySampleWorld {
                t_s: 1_700_000_000.0 + f64::from(i) * dt,
                pos_m: [f64::from(i) * dt, 0.0, 0.0],
                rpy_rad: [0.0; 3],
                vel_body_mps: [1.0, 0.0, 0.0],
                omega_body_rps: [0.0; 3],
                clearance_m: if i == 29 { -0.01 } else { 1.0 },
                ttc_s: None,
                ttc_closing_mps: None,
                nearest_hazard_id: None,
                nearest_hazard_kind: "none".to_owned(),
            })
            .collect();
        let build = |trace: &[TrajectorySampleWorld], anchor| {
            build_robotics_training_window(
                "clip",
                "pair",
                "standalone",
                rig.clone(),
                trace,
                anchor,
                dt,
                vec![],
            )
        };
        let mut valid = original.clone();
        valid[0].t_s = f64::NAN; // Outside the 20 poses leading to anchor 24.
        valid[89].t_s = f64::INFINITY; // After the last future sample (88).
        let result = build(&valid, 24).expect("regular epoch-based clock");
        assert_eq!(result.safety_horizon.time_to_first_collision_s, Some(0.5));
        assert!(build(&original, 0).is_ok(), "early history uses padding");
        for (index, wrong) in [
            (5, f64::NAN),
            (23, original[22].t_s),
            (29, original[28].t_s),
            (29, original[30].t_s),
            (88, f64::INFINITY),
            (80, original[80].t_s + 0.001),
        ] {
            let mut bad = original.clone();
            bad[index].t_s = wrong;
            assert!(
                matches!(build(&bad, 24), Err(WorldModelError::InvalidArgument { field, .. }) if field == "trajectory")
            );
        }
    }

    fn sample_world(
        t_s: f64,
        pos_m: [f64; 3],
        yaw: f64,
        vel_omega: [f64; 3],
        clearance_m: f64,
        ttc_s: Option<f64>,
    ) -> TrajectorySampleWorld {
        TrajectorySampleWorld {
            t_s,
            pos_m,
            rpy_rad: [0.0, 0.0, yaw],
            vel_body_mps: [vel_omega[0], vel_omega[1], 0.0],
            omega_body_rps: [0.0, 0.0, vel_omega[2]],
            clearance_m,
            ttc_s,
            ttc_closing_mps: ttc_s.map(|_| vel_omega[0].hypot(vel_omega[1])),
            nearest_hazard_id: Some("obs-1".to_owned()),
            nearest_hazard_kind: "static_fixture".to_owned(),
        }
    }

    #[test]
    fn exported_hazards_distinguish_contact_and_near_miss_per_step() {
        let rig =
            CameraRigExtrinsics::default_rigs_for_archetype("cart", RobotArchetype::DiffDriveCart)
                [0]
            .clone();
        // At both strict upper bounds the sample is clean. A touch counts as contact.
        let clean = (NEAR_MISS_CLEARANCE_M, Some(NEAR_MISS_TTC_S), false, false);
        let overlap = (-0.02, Some(0.0), true, false);
        let touch = (0.0, Some(0.0), true, false);
        let close = (0.29, None, false, true);
        let approaching = (1.0, Some(1.49), false, true);
        for pair in [
            [clean, clean],
            [overlap, touch],
            [close, approaching],
            [overlap, approaching],
        ] {
            let trajectory = (0..=BADAS_FUTURE_HORIZON_STEPS)
                .map(|i| {
                    let (clearance, ttc, _, _) = if i == 0 { clean } else { pair[(i - 1) % 2] };
                    sample_world(
                        i as f64 * BADAS_TRAJECTORY_DT_S,
                        [0.0; 3],
                        0.0,
                        [0.0; 3],
                        clearance,
                        ttc,
                    )
                })
                .collect::<Vec<_>>();
            let window = build_robotics_training_window(
                "observations",
                "pair",
                "standalone",
                rig.clone(),
                &trajectory,
                0,
                BADAS_TRAJECTORY_DT_S,
                vec![],
            )
            .expect("export sampled safety labels");
            let mut collisions = 0;
            let mut near_misses = 0;
            for (i, step) in window.future_se2.iter().enumerate() {
                let (_, _, contact, near) = pair[i % 2];
                assert_eq!(
                    (step.collision, step.near_miss),
                    (contact, near),
                    "step {i}"
                );
                collisions += usize::from(contact);
                near_misses += usize::from(near);
            }
            assert_eq!(window.safety_horizon.collision_occurred, collisions > 0);
            assert_eq!(window.safety_horizon.near_miss_occurred, near_misses > 0);
            let export = window.canonical_json().expect("canonical training window");
            assert_eq!(
                export.matches("\"geometric_collision\":true").count(),
                collisions
            );
            assert_eq!(
                export.matches("\"geometric_near_miss\":true").count(),
                near_misses
            );
            assert!(export.contains(&format!(
                "\"geometric_collision_occurred\":{}",
                collisions > 0
            )));
            assert!(export.contains(&format!(
                "\"geometric_near_miss_occurred\":{}",
                near_misses > 0
            )));
            assert!(!export.contains("\"collision\":") && !export.contains("\"near_miss\":"));
        }
    }

    #[test]
    fn analytical_ttc_matches_exact_face_corner_and_moving_peer_known_answers() {
        let obs = vec![Aabb2d {
            id: "table".to_owned(),
            kind: "static_fixture".to_owned(),
            min_xy: [2.0, 2.0],
            max_xy: [4.0, 4.0],
        }];
        // 1. Flat left face hit: ego at (0, 3), r=0.5, v=(2, 0) -> clearance=1.5 m, TTC=0.75 s.
        let hit_face = compute_analytical_ttc([0.0, 3.0], [2.0, 0.0], 0.5, &obs, &[]);
        assert!((hit_face.clearance_m - 1.5).abs() < 1e-12);
        assert!((hit_face.ttc_s.unwrap() - 0.75).abs() < 1e-12);

        // 2. Diagonal corner hit: ego at (0, 0), r=0.5, v=(1, 1) toward corner (2, 2).
        // Exact TTC = (2*sqrt(2) - 0.5) / sqrt(2) = 2 - 0.5/sqrt(2).
        let hit_corner = compute_analytical_ttc([0.0, 0.0], [1.0, 1.0], 0.5, &obs, &[]);
        let expected_corner_ttc = 2.0 - 0.5 / std::f64::consts::SQRT_2;
        assert!(
            (hit_corner.ttc_s.unwrap() - expected_corner_ttc).abs() < 1e-12,
            "got={:?} expected={expected_corner_ttc}",
            hit_corner.ttc_s
        );

        // 3. Diverging velocity -> TTC is None.
        let hit_away = compute_analytical_ttc([0.0, 3.0], [-2.0, 0.0], 0.5, &obs, &[]);
        assert!(hit_away.ttc_s.is_none());

        // 4. Moving peer head-on closure: ego at (0,0) v=(1,0) r=0.3; peer at (5,0) v=(-1.5,0) r=0.2.
        // Surface gap = 5 - 0.5 = 4.5 m, closing speed = 2.5 m/s -> exact TTC = 1.8 s.
        let peers = vec![MovingDisc2d {
            id: "peer-1".to_owned(),
            kind: "peer_robot".to_owned(),
            pos_xy: [5.0, 0.0],
            vel_xy: [-1.5, 0.0],
            radius_m: 0.2,
        }];
        let hit_peer = compute_analytical_ttc([0.0, 0.0], [1.0, 0.0], 0.3, &[], &peers);
        assert!((hit_peer.clearance_m - 4.5).abs() < 1e-12);
        assert!((hit_peer.ttc_s.unwrap() - 1.8).abs() < 1e-12);

        // 5. Already touching -> TTC = 0.0.
        let hit_touch = compute_analytical_ttc([1.6, 3.0], [0.0, 0.0], 0.5, &obs, &[]);
        assert!(hit_touch.clearance_m < 0.0);
        assert_eq!(hit_touch.ttc_s, Some(0.0));
    }

    #[test]
    fn se2_labels_represent_turn_in_place_and_lateral_strafe_where_vehicle_head_fails() {
        let rig = CameraRigExtrinsics::default_rigs_for_archetype(
            "omni-courier-01",
            RobotArchetype::MecanumCourier,
        )[0]
        .clone();

        // A. Pure turn-in-place: robot stands at (3, 4) and rotates at omega = 0.4 rad/s.
        let mut turn_traj = Vec::new();
        for i in 0..85 {
            let t = i as f64 * BADAS_TRAJECTORY_DT_S;
            let yaw = if i <= 20 {
                0.0
            } else {
                0.4 * ((i - 20) as f64 * BADAS_TRAJECTORY_DT_S)
            };
            let omega = if i <= 20 { 0.0 } else { 0.4 };
            turn_traj.push(sample_world(
                t,
                [3.0, 4.0, 0.0],
                yaw,
                [0.0, 0.0, omega],
                1.2,
                None,
            ));
        }
        let turn_win = build_robotics_training_window(
            "clip-turn",
            "pair-turn",
            "standalone",
            rig.clone(),
            &turn_traj,
            20,
            BADAS_TRAJECTORY_DT_S,
            vec![],
        )
        .expect("turn window");
        assert!(turn_win.maneuver_taxonomy.has_turn_in_place);
        assert!(!turn_win.maneuver_taxonomy.unicycle_representable);
        assert!(
            turn_win.maneuver_taxonomy.max_unicycle_heading_error_rad > 1.0,
            "vehicle head fails to rotate at v=0, heading error={}",
            turn_win.maneuver_taxonomy.max_unicycle_heading_error_rad
        );
        assert_eq!(turn_win.past_pose_20x7.len(), BADAS_PAST_POSE_STEPS);
        assert_eq!(turn_win.future_se2.len(), BADAS_FUTURE_HORIZON_STEPS);
        assert!((turn_win.future_se2[0].omega_z_rps - 0.4).abs() < 1e-12);

        // B. Pure lateral strafe: vy = 0.5 m/s sideways while facing +X.
        let mut strafe_traj = Vec::new();
        for i in 0..85 {
            let t = i as f64 * BADAS_TRAJECTORY_DT_S;
            let y = if i <= 20 {
                0.0
            } else {
                0.5 * ((i - 20) as f64 * BADAS_TRAJECTORY_DT_S)
            };
            let vy = if i <= 20 { 0.0 } else { 0.5 };
            strafe_traj.push(sample_world(
                t,
                [1.0, y, 0.0],
                0.0,
                [0.0, vy, 0.0],
                0.8,
                None,
            ));
        }
        let strafe_win = build_robotics_training_window(
            "clip-strafe",
            "pair-strafe",
            "standalone",
            rig.clone(),
            &strafe_traj,
            20,
            BADAS_TRAJECTORY_DT_S,
            vec![],
        )
        .expect("strafe window");
        assert!(strafe_win.maneuver_taxonomy.has_lateral_strafe);
        assert!(!strafe_win.maneuver_taxonomy.unicycle_representable);
        assert!(
            strafe_win.maneuver_taxonomy.max_unicycle_pos_error_m > 2.5,
            "vehicle head cannot move sideways: pos err={}",
            strafe_win.maneuver_taxonomy.max_unicycle_pos_error_m
        );
        assert!((strafe_win.future_se2[9].y_ego_m - 0.5).abs() < 1e-12);
        assert!((strafe_win.future_se2[9].vy_body_mps - 0.5).abs() < 1e-12);

        // Verify .npy encoders & D0 deterministic digest.
        let past_npy = strafe_win.encode_past_pose_npy().expect("past npy");
        let se2_npy = strafe_win.encode_se2_target_npy().expect("se2 npy");
        assert_eq!(NpyArray::decode_npy(&past_npy).unwrap().shape, vec![20, 7]);
        assert_eq!(NpyArray::decode_npy(&se2_npy).unwrap().shape, vec![64, 7]);
        let canon = strafe_win.canonical_json().expect("canon json");
        assert_eq!(
            domain_hash_hex(ROBOTICS_DATASET_SCHEMA, canon.as_bytes()),
            strafe_win.digest_b3
        );

        // C. Smooth forward drive IS unicycle representable.
        let mut fwd_traj = Vec::new();
        for i in 0..85 {
            let t = i as f64 * BADAS_TRAJECTORY_DT_S;
            let x = 1.0 * t;
            fwd_traj.push(sample_world(
                t,
                [x, 0.0, 0.0],
                0.0,
                [1.0, 0.0, 0.0],
                1.5,
                None,
            ));
        }
        let fwd_win = build_robotics_training_window(
            "clip-fwd",
            "pair-fwd",
            "standalone",
            rig,
            &fwd_traj,
            20,
            BADAS_TRAJECTORY_DT_S,
            vec![],
        )
        .expect("fwd window");
        assert!(fwd_win.maneuver_taxonomy.unicycle_representable);
        assert!(fwd_win.maneuver_taxonomy.max_unicycle_pos_error_m < 1e-9);
    }

    #[test]
    fn ttc_and_window_builder_reject_malformed_bounds_overflow_and_nan_without_panicking() {
        // Inverted AABB bounds and NaN obstacles/peers must NEVER panic in clamp.
        let weird_obs = vec![
            Aabb2d {
                id: "inverted".to_owned(),
                kind: "static_fixture".to_owned(),
                min_xy: [4.0, 4.0],
                max_xy: [2.0, 2.0],
            },
            Aabb2d {
                id: "nan-box".to_owned(),
                kind: "static_fixture".to_owned(),
                min_xy: [f64::NAN, 0.0],
                max_xy: [1.0, 1.0],
            },
        ];
        let hit = compute_analytical_ttc([0.0, 3.0], [2.0, 0.0], 0.5, &weird_obs, &[]);
        assert!((hit.clearance_m - 1.5).abs() < 1e-12);
        assert!((hit.ttc_s.unwrap() - 0.75).abs() < 1e-12);

        // Stationary ego outside box must return None TTC cleanly.
        let still = compute_analytical_ttc([0.0, 3.0], [0.0, 0.0], 0.5, &weird_obs, &[]);
        assert!(still.ttc_s.is_none());

        // Overflowing anchor_idx and non-finite anchor timestamp must return InvalidArgument.
        let rig =
            CameraRigExtrinsics::default_rigs_for_archetype("tug-01", RobotArchetype::AckermannTug)
                [0]
            .clone();
        let mut traj: Vec<TrajectorySampleWorld> = (0..70)
            .map(|i| {
                sample_world(
                    i as f64 * 0.1,
                    [i as f64 * 0.1, 0.0, 0.0],
                    0.0,
                    [1.0, 0.0, 0.0],
                    1.0,
                    None,
                )
            })
            .collect();
        assert!(
            build_robotics_training_window(
                "clip-ovf",
                "pair-ovf",
                "standalone",
                rig.clone(),
                &traj,
                usize::MAX,
                0.1,
                vec![],
            )
            .is_err()
        );
        traj[2].t_s = f64::NAN;
        assert!(
            build_robotics_training_window(
                "clip-nan",
                "pair-nan",
                "standalone",
                rig.clone(),
                &traj,
                2,
                0.1,
                vec![],
            )
            .is_err()
        );
        // Non-finite or negative future ttc_s must be rejected instead of leaking into labels/JSON.
        traj[2].t_s = 0.2;
        for bad_ttc in [f64::NAN, f64::INFINITY, -0.1] {
            let mut bad = traj.clone();
            bad[5].ttc_s = Some(bad_ttc);
            assert!(
                matches!(
                    build_robotics_training_window(
                        "clip-bad-ttc",
                        "pair-bad-ttc",
                        "standalone",
                        rig.clone(),
                        &bad,
                        2,
                        0.1,
                        vec![],
                    ),
                    Err(WorldModelError::InvalidArgument { ref field, .. }) if field == "trajectory"
                ),
                "expected InvalidArgument for bad future ttc_s={bad_ttc:?}"
            );
        }
    }

    #[cfg(feature = "kitchen-demo")]
    #[test]
    fn counterfactual_hazard_pair_runs_matched_clean_and_hazard_rollouts() {
        let map = CommissaryMap::builtin_commissary();
        let rig = CameraRigExtrinsics::default_rigs_for_archetype(
            "ackermann-tug-01",
            RobotArchetype::AckermannTug,
        )[0]
        .clone();
        let pair = generate_counterfactual_hazard_pair(
            &map,
            "ackermann-tug-01",
            rig,
            "speedrack_aisle",
            Some("spine_mid_junction"),
            20,
        )
        .expect("counterfactual pair");
        assert_eq!(pair.clean.pair_id, pair.hazard.pair_id);
        assert_eq!(pair.clean.counterfactual_arm, "clean");
        assert_eq!(pair.hazard.counterfactual_arm, "hazard");
        assert_eq!(pair.clean.past_pose_20x7.len(), 20);
        assert_eq!(pair.hazard.future_se2.len(), 64);
        assert!(pair.clean.active_hazards.is_empty());
        assert_eq!(
            pair.hazard.active_hazards,
            vec!["speedrack_aisle".to_owned()]
        );
        // Injected speedrack along the spine must noticeably tighten clearance vs clean aisle.
        assert!(
            pair.hazard.safety_horizon.min_clearance_m < pair.clean.safety_horizon.min_clearance_m,
            "hazard clearance {} should be tighter than clean clearance {}",
            pair.hazard.safety_horizon.min_clearance_m,
            pair.clean.safety_horizon.min_clearance_m
        );
        assert!(pair.clearance_delta_m < 0.0);
        assert_ne!(pair.clean.digest_b3, pair.hazard.digest_b3);
    }

    #[test]
    fn windows_carry_the_label_spec_and_both_near_miss_labels() {
        let rig =
            CameraRigExtrinsics::default_rigs_for_archetype("cart", RobotArchetype::DiffDriveCart)
                [0]
            .clone();
        // Moving ahead at 0.4 m/s. Steps alternate: TTC 0.4 s closing 0.4 m/s (both near misses), TTC 1.2 s (geometric
        // only), and TTC 0.4 s at 0.1 m/s closing (geometric only: docking for the spec).
        let trajectory = (0..=BADAS_FUTURE_HORIZON_STEPS + 1)
            .map(|i| {
                let t = i as f64 * BADAS_TRAJECTORY_DT_S;
                let (ttc, closing) = match i % 3 {
                    0 => (Some(0.4), Some(0.4)),
                    1 => (Some(1.2), Some(0.4)),
                    _ => (Some(0.4), Some(0.1)),
                };
                TrajectorySampleWorld {
                    ttc_closing_mps: closing,
                    ..sample_world(t, [0.4 * t, 0.0, 0.0], 0.0, [0.4, 0.0, 0.0], 0.5, ttc)
                }
            })
            .collect::<Vec<_>>();
        let window = build_robotics_training_window(
            "spec",
            "pair",
            "standalone",
            rig,
            &trajectory,
            1,
            BADAS_TRAJECTORY_DT_S,
            vec![],
        )
        .expect("window");
        for (k, step) in window.future_se2.iter().enumerate() {
            let i = k + 2;
            assert!(
                step.near_miss,
                "every step is a geometric near miss (TTC < 1.5 s)"
            );
            assert_eq!(step.spec_near_miss, i % 3 == 0, "step {k}");
        }
        assert!(
            window.safety_horizon.spec_near_miss_occurred
                && window.safety_horizon.near_miss_occurred
        );
        assert!((window.v0_mps.expect("a sample before the anchor") - 0.4).abs() < 1e-12);
        assert_eq!(window.schema, "frob.wm.robotics-dataset/2");
        let export = window.canonical_json().expect("canonical");
        assert!(export.contains(&format!("\"label_spec_id\":\"{}\"", spec::LABEL_SPEC_ID)));
        assert!(export.contains(&format!("\"label_spec_b3\":\"{}\"", spec::LABEL_SPEC_B3)));
        assert_eq!(export.matches("\"spec_near_miss\":true").count(), 21); // samples 3, 6, ..., 63
        assert!(
            export.contains("\"spec_near_miss_occurred\":true")
                && export.contains("\"v0_mps\":0.4")
        );
        let first = build_robotics_training_window(
            "spec",
            "pair",
            "standalone",
            window.rig.clone(),
            &trajectory,
            0,
            BADAS_TRAJECTORY_DT_S,
            vec![],
        )
        .expect("window at the first sample");
        assert_eq!(first.v0_mps, None);
        assert!(
            first
                .canonical_json()
                .expect("canonical")
                .contains("\"v0_mps\":null")
        );
    }

    #[test]
    fn ttc_hits_carry_the_closing_speed() {
        let wall = Aabb2d {
            id: "wall".to_owned(),
            kind: "static_fixture".to_owned(),
            min_xy: [2.0, -1.0],
            max_xy: [3.0, 1.0],
        };
        let hit = compute_analytical_ttc(
            [0.0, 0.0],
            [0.5, 0.0],
            0.25,
            std::slice::from_ref(&wall),
            &[],
        );
        assert!((hit.ttc_s.expect("ahead") - 3.5).abs() < 1e-12);
        assert_eq!(hit.ttc_hazard_id.as_deref(), Some("wall"));
        assert!(
            (hit.ttc_closing_mps.expect("closing") - 0.5).abs() < 1e-12,
            "a fixture closes at the ego speed"
        );
        let peer = MovingDisc2d {
            id: "peer".to_owned(),
            kind: "peer_robot".to_owned(),
            pos_xy: [1.0, 0.0],
            vel_xy: [-0.2, 0.0],
            radius_m: 0.2,
        };
        let hit = compute_analytical_ttc(
            [0.0, 0.0],
            [0.3, 0.0],
            0.25,
            &[],
            std::slice::from_ref(&peer),
        );
        assert_eq!(hit.ttc_hazard_id.as_deref(), Some("peer"));
        assert!(
            (hit.ttc_closing_mps.expect("closing") - 0.5).abs() < 1e-12,
            "a peer closes at the relative speed"
        );
        assert_eq!(
            compute_analytical_ttc([0.0, 0.0], [0.0, 0.3], 0.25, &[wall], &[]).ttc_closing_mps,
            None
        );
    }
}
