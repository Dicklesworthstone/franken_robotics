//! Closed-loop blind/vision-only evaluation environment with a type-level information firewall
//! and downstream safety shield for BADAS-style video world models.
//!
//! Answers the core simulation-vs-real-world question directly in code:
//! - The evaluated policy receives **only** [`BlindPolicyObservation`], whose type contains ZERO
//!   ground-truth obstacle, hazard, or peer positions—only the coarse task waypoint, ego
//!   proprioception (`sensor_speed_mps`), and world-model outputs (`collision_risk` + selected
//!   `trajectory_controls` [`TrajectoryControlStep`]).
//! - Ground-truth scene geometry lives strictly inside the simulator referee and the downstream
//!   safety shield (keeping BADAS strictly behind the safety shield).
//! - [`run_closed_loop_ablation`] runs identical commissary scenarios across three arms
//!   (`oracle_fused`, `blind_no_wm`, `blind_with_badas`) to quantify the exact closed-loop safety
//!   value of BADAS (clearance, analytical TTC, near-misses, collisions, shield interventions,
//!   and `|speed_head_mps - sensor_speed_mps|` drift).
//! - [`generate_scenario_counterfactual_pair`] runs matched clean-vs-hazard twin rollouts across
//!   any robot archetype and camera rig to emit training-ready [`CounterfactualHazardPair`] data.

use frob_weights::domain_hash_hex;

use crate::WorldModelError;
use crate::backend::{SpeedSource, TrajectoryControlStep};
use crate::physics_audit::{STANDARD_GRAVITY_MPS2, VehicleKinematics};
use crate::robotics_dataset::{
    Aabb2d, BADAS_FUTURE_HORIZON_STEPS, BADAS_TRAJECTORY_DT_S, COUNTERFACTUAL_PAIR_SCHEMA,
    CameraRigExtrinsics, CounterfactualHazardPair, MovingDisc2d, RobotArchetype,
    TrajectorySampleWorld, build_robotics_training_window, compute_analytical_ttc,
    sample_is_near_miss,
};

/// Quarry-tile Coulomb friction coefficient in the commercial commissary kitchen.
pub const KITCHEN_QUARRY_TILE_MU: f64 = 0.72;

/// Strict type-level information firewall for closed-loop vision-only evaluation.
///
/// Notice what is intentionally **absent** from this struct: no static AABBs, no dynamic hazard
/// boxes, no moving chef/peer positions, and no repulsion vectors. A policy taking only
/// `&BlindPolicyObservation` cannot cheat using simulator ground truth.
#[derive(Debug, Clone, PartialEq)]
pub struct BlindPolicyObservation {
    pub sim_time_s: f64,
    pub ego_pos_xy: [f64; 2],
    pub ego_yaw_rad: f64,
    /// Exact proprioceptive planar speed in m/s (the same value passed via `speed_source="sensor"`).
    pub sensor_speed_mps: f64,
    pub goal_xy: [f64; 2],
    pub archetype: RobotArchetype,
    pub max_speed_mps: f64,
    pub max_omega_rps: f64,
    /// World-model collision risk probability in `[0, 1]`.
    pub wm_risk: f64,
    /// Latency-indexed control step from BADAS selected-mode `trajectory_controls`.
    pub wm_control_step: Option<TrajectoryControlStep>,
    /// Video speed-head estimate (`speed_head_mps`), logged for drift telemetry only.
    pub wm_speed_head_mps: Option<f64>,
    pub wm_speed_source: Option<SpeedSource>,
}

/// Body-frame omnidirectional SE(2) command emitted by a closed-loop policy.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlindPolicyCommand {
    pub vx_body_mps: f64,
    pub vy_body_mps: f64,
    pub omega_z_rps: f64,
    pub steer_rad: f64,
}

/// World-model feedback returned for one tick of a closed-loop evaluation rollout.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ClosedLoopWmFeedback {
    pub collision_risk: f64,
    pub control_step: Option<TrajectoryControlStep>,
    pub speed_head_mps: Option<f64>,
    pub speed_source: Option<SpeedSource>,
}

/// Read-only ground-truth snapshot passed to an external sensor/video renderer or BADAS bridge
/// (NEVER passed to the blind controller policy).
#[derive(Debug, Clone, PartialEq)]
pub struct RefereeWorldSnapshot {
    pub sim_time_s: f64,
    pub ego_pos_xy: [f64; 2],
    pub ego_yaw_rad: f64,
    pub sensor_speed_mps: f64,
    pub ego_radius_m: f64,
    pub active_obstacles: Vec<Aabb2d>,
    pub active_peers: Vec<MovingDisc2d>,
}

/// Moving obstacle specification (e.g., a crossing chef or peer robot) inside an eval scenario.
#[derive(Debug, Clone, PartialEq)]
pub struct MovingHazardActor {
    pub id: String,
    pub kind: String,
    pub start_xy: [f64; 2],
    pub vel_xy: [f64; 2],
    pub radius_m: f64,
    pub active_from_s: f64,
    pub active_until_s: f64,
}

impl MovingHazardActor {
    #[must_use]
    pub fn sample_at(&self, t_s: f64) -> Option<MovingDisc2d> {
        if t_s < self.active_from_s || t_s > self.active_until_s {
            return None;
        }
        let dt = t_s - self.active_from_s;
        Some(MovingDisc2d {
            id: self.id.clone(),
            kind: self.kind.clone(),
            pos_xy: [
                self.start_xy[0] + self.vel_xy[0] * dt,
                self.start_xy[1] + self.vel_xy[1] * dt,
            ],
            vel_xy: self.vel_xy,
            radius_m: self.radius_m,
        })
    }
}

/// One reproducible kitchen closed-loop evaluation & counterfactual data-generation scenario.
#[derive(Debug, Clone, PartialEq)]
pub struct KitchenEvalScenario {
    pub scenario_id: String,
    pub hazard_name: String,
    pub room_width_m: f64,
    pub room_depth_m: f64,
    pub start_xy: [f64; 2],
    pub start_yaw_rad: f64,
    pub goal_xy: [f64; 2],
    pub ego_radius_m: f64,
    pub max_speed_mps: f64,
    pub max_omega_rps: f64,
    pub static_obstacles: Vec<Aabb2d>,
    pub hazard_obstacles: Vec<Aabb2d>,
    pub hazard_actors: Vec<MovingHazardActor>,
}

impl KitchenEvalScenario {
    /// Validate scenario dimensions and limits so downstream clamping and integration cannot panic.
    pub fn validate(&self) -> Result<(), WorldModelError> {
        let min_room = 2.0 * (self.ego_radius_m + 0.10);
        if !self.room_width_m.is_finite()
            || !self.room_depth_m.is_finite()
            || !self.ego_radius_m.is_finite()
            || self.ego_radius_m < 0.0
            || self.room_width_m <= min_room
            || self.room_depth_m <= min_room
            || !self.start_xy.iter().all(|v| v.is_finite())
            || !self.goal_xy.iter().all(|v| v.is_finite())
            || !self.start_yaw_rad.is_finite()
            || !self.max_speed_mps.is_finite()
            || self.max_speed_mps <= 0.0
            || !self.max_omega_rps.is_finite()
            || self.max_omega_rps <= 0.0
        {
            return Err(WorldModelError::InvalidArgument {
                field: "scenario".to_owned(),
                detail: "scenario dimensions, poses, or kinematic limits are invalid".to_owned(),
            });
        }
        for obs in self.static_obstacles.iter().chain(&self.hazard_obstacles) {
            if !obs.min_xy[0].is_finite()
                || !obs.min_xy[1].is_finite()
                || !obs.max_xy[0].is_finite()
                || !obs.max_xy[1].is_finite()
                || obs.min_xy[0] > obs.max_xy[0]
                || obs.min_xy[1] > obs.max_xy[1]
            {
                return Err(WorldModelError::InvalidArgument {
                    field: "scenario.obstacles".to_owned(),
                    detail: format!(
                        "obstacle `{}` has non-finite or inverted AABB bounds",
                        obs.id
                    ),
                });
            }
        }
        for actor in &self.hazard_actors {
            if !actor.start_xy.iter().all(|v| v.is_finite())
                || !actor.vel_xy.iter().all(|v| v.is_finite())
                || !actor.radius_m.is_finite()
                || actor.radius_m < 0.0
                || !actor.active_from_s.is_finite()
                || !actor.active_until_s.is_finite()
                || actor.active_from_s > actor.active_until_s
            {
                return Err(WorldModelError::InvalidArgument {
                    field: "scenario.hazard_actors".to_owned(),
                    detail: format!(
                        "hazard actor `{}` has invalid kinematics or window",
                        actor.id
                    ),
                });
            }
        }
        Ok(())
    }

    /// Built-in commissary fixtures matching `commissary_catering_3200`.
    fn commissary_static_fixtures() -> Vec<Aabb2d> {
        vec![
            Aabb2d {
                id: "walkin-cooler-14x16".to_owned(),
                kind: "static_fixture".to_owned(),
                min_xy: [0.0, 0.5],
                max_xy: [4.877, 4.767],
            },
            Aabb2d {
                id: "walkin-freezer-10x14".to_owned(),
                kind: "static_fixture".to_owned(),
                min_xy: [0.0, 5.2],
                max_xy: [4.267, 8.248],
            },
            Aabb2d {
                id: "blast-chiller-15pan".to_owned(),
                kind: "static_fixture".to_owned(),
                min_xy: [4.6, 8.6],
                max_xy: [5.48, 9.44],
            },
            Aabb2d {
                id: "preptable-prep-1".to_owned(),
                kind: "static_fixture".to_owned(),
                min_xy: [1.2, 11.6],
                max_xy: [3.638, 12.362],
            },
            Aabb2d {
                id: "preptable-prep-2".to_owned(),
                kind: "static_fixture".to_owned(),
                min_xy: [4.162, 11.6],
                max_xy: [6.6, 12.362],
            },
            Aabb2d {
                id: "preptable-prep-3".to_owned(),
                kind: "static_fixture".to_owned(),
                min_xy: [1.2, 13.734],
                max_xy: [3.638, 14.496],
            },
            Aabb2d {
                id: "preptable-prep-4".to_owned(),
                kind: "static_fixture".to_owned(),
                min_xy: [4.162, 13.734],
                max_xy: [6.6, 14.496],
            },
            Aabb2d {
                id: "holding-cab-1".to_owned(),
                kind: "static_fixture".to_owned(),
                min_xy: [12.467, 9.94],
                max_xy: [13.28, 10.6],
            },
            Aabb2d {
                id: "combi-rollin-1".to_owned(),
                kind: "static_fixture".to_owned(),
                min_xy: [14.398, 9.801],
                max_xy: [15.24, 10.68],
            },
        ]
    }

    /// Scenario 1: Parked speedrack cart blocking the central `primary_speedrack_spine`.
    #[must_use]
    pub fn speedrack_aisle() -> Self {
        Self {
            scenario_id: "commissary_speedrack_aisle".to_owned(),
            hazard_name: "speedrack_aisle".to_owned(),
            room_width_m: 15.24,
            room_depth_m: 19.507,
            start_xy: [7.362, 2.2],
            start_yaw_rad: std::f64::consts::FRAC_PI_2,
            goal_xy: [7.362, 10.6],
            ego_radius_m: 0.36,
            max_speed_mps: 1.05,
            max_omega_rps: 1.50,
            static_obstacles: Self::commissary_static_fixtures(),
            hazard_obstacles: vec![Aabb2d {
                id: "hazard-speedrack".to_owned(),
                kind: "dynamic_hazard".to_owned(),
                min_xy: [6.95, 6.20],
                max_xy: [7.65, 6.90],
            }],
            hazard_actors: Vec::new(),
        }
    }

    /// Scenario 2: Human chef walking laterally across `primary_speedrack_spine` into the robot's path.
    #[must_use]
    pub fn crossing_chef() -> Self {
        Self {
            scenario_id: "commissary_crossing_chef".to_owned(),
            hazard_name: "crossing_chef".to_owned(),
            room_width_m: 15.24,
            room_depth_m: 19.507,
            start_xy: [7.362, 2.2],
            start_yaw_rad: std::f64::consts::FRAC_PI_2,
            goal_xy: [7.362, 10.6],
            ego_radius_m: 0.32,
            max_speed_mps: 1.00,
            max_omega_rps: 1.85,
            static_obstacles: Self::commissary_static_fixtures(),
            hazard_obstacles: Vec::new(),
            hazard_actors: vec![MovingHazardActor {
                id: "hazard-chef-01".to_owned(),
                kind: "moving_human".to_owned(),
                start_xy: [5.40, 5.80],
                vel_xy: [0.58, 0.0],
                radius_m: 0.28,
                active_from_s: 0.0,
                active_until_s: 12.0,
            }],
        }
    }

    /// Scenario 3: Swinging combi-oven door intruding into the narrow `combi_contention_lane`.
    #[must_use]
    pub fn combi_door_swing() -> Self {
        Self {
            scenario_id: "commissary_combi_door_swing".to_owned(),
            hazard_name: "combi_door".to_owned(),
            room_width_m: 15.24,
            room_depth_m: 19.507,
            start_xy: [13.839, 13.2],
            start_yaw_rad: -std::f64::consts::FRAC_PI_2,
            goal_xy: [13.839, 8.6],
            ego_radius_m: 0.30,
            max_speed_mps: 0.90,
            max_omega_rps: 1.80,
            static_obstacles: Self::commissary_static_fixtures(),
            hazard_obstacles: vec![Aabb2d {
                id: "hazard-combi-door".to_owned(),
                kind: "door_swing".to_owned(),
                min_xy: [13.709, 9.951],
                max_xy: [14.463, 10.680],
            }],
            hazard_actors: Vec::new(),
        }
    }

    /// Scenario 4: Narrow prep aisle requiring omnidirectional lateral sidestep & turn-in-place.
    #[must_use]
    pub fn prep_aisle_strafe() -> Self {
        Self {
            scenario_id: "commissary_prep_aisle_strafe".to_owned(),
            hazard_name: "dropped_tray_cart".to_owned(),
            room_width_m: 15.24,
            room_depth_m: 19.507,
            start_xy: [1.5, 13.05],
            start_yaw_rad: 0.0,
            goal_xy: [6.4, 13.05],
            ego_radius_m: 0.28,
            max_speed_mps: 0.85,
            max_omega_rps: 2.00,
            static_obstacles: Self::commissary_static_fixtures(),
            hazard_obstacles: vec![Aabb2d {
                id: "hazard-tray-cart".to_owned(),
                kind: "dynamic_hazard".to_owned(),
                min_xy: [3.65, 12.60],
                max_xy: [4.25, 13.15],
            }],
            hazard_actors: Vec::new(),
        }
    }
}

/// Aggregated safety, performance, and speed-head drift metrics for one closed-loop episode.
#[derive(Debug, Clone, PartialEq)]
pub struct EpisodeEvalMetrics {
    pub arm_name: String,
    pub ticks: u64,
    pub min_clearance_m: f64,
    pub min_ttc_s: Option<f64>,
    pub near_miss_ticks: u64,
    pub collision_ticks: u64,
    pub shield_intervention_ticks: u64,
    pub total_shield_delta: f64,
    pub speed_head_samples: u64,
    pub speed_head_mae_mps: f64,
    pub goal_reached: bool,
    pub final_goal_distance_m: f64,
    pub total_distance_m: f64,
}

/// Complete three-arm closed-loop ablation result (`oracle_fused` vs `blind_no_wm` vs `blind_with_badas`).
#[derive(Debug, Clone, PartialEq)]
pub struct ClosedLoopAblationSummary {
    pub scenario_id: String,
    pub archetype: RobotArchetype,
    pub steps: usize,
    pub dt_s: f64,
    pub oracle_fused: EpisodeEvalMetrics,
    pub blind_no_wm: EpisodeEvalMetrics,
    pub blind_with_badas: EpisodeEvalMetrics,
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

/// Default blind closed-loop controller consuming ONLY [`BlindPolicyObservation`].
///
/// Uses BADAS's latency-indexed [`TrajectoryControlStep`] (`target_speed_mps`, `accel_mps2`,
/// `curvature_inv_m`, `steering_rad`) and `wm_risk`—never current `speed_mps` as target speed
/// and never ground-truth obstacle coordinates.
#[must_use]
pub fn default_blind_badas_policy(obs: &BlindPolicyObservation) -> BlindPolicyCommand {
    let dx = obs.goal_xy[0] - obs.ego_pos_xy[0];
    let dy = obs.goal_xy[1] - obs.ego_pos_xy[1];
    let goal_dist = dx.hypot(dy);
    let (sy, cy) = obs.ego_yaw_rad.sin_cos();
    // Goal vector in ego body frame (+x forward, +y left).
    let bx = cy * dx + sy * dy;
    let by = -sy * dx + cy * dy;
    let heading_err = wrap_angle(dy.atan2(dx) - obs.ego_yaw_rad);

    let risk = if obs.wm_risk.is_finite() {
        obs.wm_risk.clamp(0.0, 1.0)
    } else {
        1.0
    };
    let valid_ctrl = obs.wm_control_step.filter(|c| {
        c.accel_mps2.is_finite()
            && c.curvature_inv_m.is_finite()
            && c.steering_rad.is_finite()
            && c.target_speed_mps.is_finite()
    });
    let mut speed_scale = if risk > 0.65 {
        0.24
    } else if risk > 0.35 {
        1.0 - (risk - 0.35) * 1.50
    } else {
        1.0
    };
    if let Some(ctrl) = valid_ctrl
        && ctrl.accel_mps2 < -0.5
    {
        speed_scale *= 0.78;
    }
    speed_scale = speed_scale.clamp(0.18, 1.0);

    // Desired forward speed comes from BADAS `trajectory_controls` (`target_speed_mps`), NOT current speed.
    let base_goal_speed = obs.max_speed_mps * (goal_dist / 0.8).clamp(0.0, 1.0) * speed_scale;
    let desired_speed = match valid_ctrl {
        Some(ctrl) => base_goal_speed.min(ctrl.target_speed_mps.max(0.0)),
        None => base_goal_speed,
    };

    let wm_kappa = valid_ctrl.map_or(0.0, |c| c.curvature_inv_m.clamp(-2.5, 2.5));
    let wm_steer = valid_ctrl.map_or(0.0, |c| c.steering_rad.clamp(-0.6, 0.6));

    match obs.archetype {
        RobotArchetype::AckermannTug => {
            let limits = VehicleKinematics::zoo_ackermann();
            let kappa_max = limits.max_steer_rad.tan() / limits.wheelbase_m;
            let vx = desired_speed.clamp(0.0, obs.max_speed_mps);
            let goal_kappa = if goal_dist > 0.15 {
                (1.6 * heading_err) / vx.max(0.25)
            } else {
                0.0
            };
            // When BADAS predicts elevated risk, weight its evasive curvature (1/m) strongly over
            // pure goal pursuit; fall back to `steering_rad / (v * dt)` only if curvature is zero.
            let wm_weight = if risk > 0.35 { 1.0 } else { 0.45 };
            let wm_kappa_eff = if wm_kappa.abs() > 1e-9 {
                wm_kappa
            } else if wm_steer.abs() > 1e-9 {
                (wm_steer / (vx.max(0.25) * BADAS_TRAJECTORY_DT_S)).clamp(-2.5, 2.5)
            } else {
                0.0
            };
            let raw_kappa = (1.0 - 0.55 * risk) * goal_kappa + wm_weight * wm_kappa_eff;
            let kappa = raw_kappa.clamp(-kappa_max, kappa_max);
            let steer_rad = (kappa * limits.wheelbase_m)
                .atan()
                .clamp(-limits.max_steer_rad, limits.max_steer_rad);
            let omega_z = (vx * kappa).clamp(-obs.max_omega_rps, obs.max_omega_rps);
            BlindPolicyCommand {
                vx_body_mps: vx,
                vy_body_mps: 0.0,
                omega_z_rps: omega_z,
                steer_rad,
            }
        }
        RobotArchetype::MecanumCourier
        | RobotArchetype::QuadrupedScout
        | RobotArchetype::MobileManipulator
        | RobotArchetype::HumanoidBiped => {
            // Omnidirectional SE(2) policy: can sidestep laterally (`vy_body_mps`) or turn in place
            // when BADAS flags a frontal hazard, cleanly exercising non-vehicle SE(2) dynamics!
            let turn_in_place = goal_dist > 0.25 && heading_err.abs() > 1.15;
            if turn_in_place {
                return BlindPolicyCommand {
                    vx_body_mps: 0.0,
                    vy_body_mps: 0.0,
                    omega_z_rps: (2.0 * heading_err).clamp(-obs.max_omega_rps, obs.max_omega_rps),
                    steer_rad: 0.0,
                };
            }
            let norm = bx.hypot(by).max(1e-6);
            let mut vx =
                (desired_speed * (bx / norm)).clamp(-0.35 * obs.max_speed_mps, obs.max_speed_mps);
            let mut vy = (desired_speed * (by / norm))
                .clamp(-0.65 * obs.max_speed_mps, 0.65 * obs.max_speed_mps);
            if risk > 0.35 {
                // Evasive lateral sidestep guided by BADAS curvature sign.
                let side_sign = if wm_kappa.abs() > 1e-3 {
                    wm_kappa.signum()
                } else if wm_steer.abs() > 1e-3 {
                    wm_steer.signum()
                } else {
                    1.0
                };
                vy = (vy + side_sign * 0.55 * risk)
                    .clamp(-0.65 * obs.max_speed_mps, 0.65 * obs.max_speed_mps);
                vx *= (1.0 - 0.55 * risk).max(0.15);
            }
            let omega_z = (1.8 * heading_err + 0.5 * wm_kappa * vx.abs())
                .clamp(-obs.max_omega_rps, obs.max_omega_rps);
            BlindPolicyCommand {
                vx_body_mps: vx,
                vy_body_mps: vy,
                omega_z_rps: omega_z,
                steer_rad: 0.0,
            }
        }
        RobotArchetype::DiffDriveCart => {
            if goal_dist > 0.25 && heading_err.abs() > 1.0 {
                return BlindPolicyCommand {
                    vx_body_mps: 0.0,
                    vy_body_mps: 0.0,
                    omega_z_rps: (2.2 * heading_err).clamp(-obs.max_omega_rps, obs.max_omega_rps),
                    steer_rad: 0.0,
                };
            }
            let vx = desired_speed.clamp(0.0, obs.max_speed_mps);
            let wm_omega = if wm_kappa.abs() > 1e-6 {
                wm_kappa * vx.max(0.3)
            } else {
                1.2 * wm_steer
            };
            let omega_z =
                (1.9 * heading_err + wm_omega).clamp(-obs.max_omega_rps, obs.max_omega_rps);
            BlindPolicyCommand {
                vx_body_mps: vx,
                vy_body_mps: 0.0,
                omega_z_rps: omega_z,
                steer_rad: 0.0,
            }
        }
    }
}

fn repulsion_world(
    pos: [f64; 2],
    radius: f64,
    obstacles: &[Aabb2d],
    peers: &[MovingDisc2d],
) -> (f64, f64, f64) {
    let mut min_clear = f64::INFINITY;
    let mut rx = 0.0;
    let mut ry = 0.0;
    for obs in obstacles {
        let cx = pos[0].clamp(obs.min_xy[0], obs.max_xy[0]);
        let cy = pos[1].clamp(obs.min_xy[1], obs.max_xy[1]);
        let dx = pos[0] - cx;
        let dy = pos[1] - cy;
        let dist = dx.hypot(dy);
        let clear = dist - radius;
        if clear < min_clear {
            min_clear = clear;
        }
        if clear < 0.70 && dist > 1e-6 {
            let w = (0.70 - clear) / 0.70;
            rx += (dx / dist) * w;
            ry += (dy / dist) * w;
        }
    }
    for peer in peers {
        let dx = pos[0] - peer.pos_xy[0];
        let dy = pos[1] - peer.pos_xy[1];
        let dist = dx.hypot(dy);
        let clear = dist - (radius + peer.radius_m);
        if clear < min_clear {
            min_clear = clear;
        }
        if clear < 0.85 && dist > 1e-6 {
            let w = (0.85 - clear) / 0.85;
            rx += (dx / dist) * w;
            ry += (dy / dist) * w;
        }
    }
    (min_clear, rx, ry)
}

fn oracle_fused_policy(
    obs: &BlindPolicyObservation,
    snap: &RefereeWorldSnapshot,
) -> BlindPolicyCommand {
    let (_, rx, ry) = repulsion_world(
        snap.ego_pos_xy,
        snap.ego_radius_m,
        &snap.active_obstacles,
        &snap.active_peers,
    );
    let mut shifted_obs = obs.clone();
    shifted_obs.goal_xy = [obs.goal_xy[0] + rx * 1.15, obs.goal_xy[1] + ry * 1.15];
    default_blind_badas_policy(&shifted_obs)
}

/// Downstream safety shield sitting strictly BEHIND BADAS: enforces clearance damping,
/// obstacle pushback, and Coulomb quarry-tile friction circle (`mu = 0.72`).
fn apply_downstream_safety_shield(
    cmd: BlindPolicyCommand,
    yaw: f64,
    snap: &RefereeWorldSnapshot,
    archetype: RobotArchetype,
) -> (BlindPolicyCommand, bool, f64) {
    let (min_clear, rx, ry) = repulsion_world(
        snap.ego_pos_xy,
        snap.ego_radius_m,
        &snap.active_obstacles,
        &snap.active_peers,
    );
    let mut out = cmd;
    let mut intervened = false;
    if min_clear < 0.42 {
        let damp = ((min_clear - 0.10) / 0.32).clamp(0.08, 1.0);
        out.vx_body_mps *= damp;
        out.vy_body_mps *= damp;
        let norm_r = rx.hypot(ry).max(1e-6);
        let (sy, cy) = yaw.sin_cos();
        let rep_bx = (cy * rx + sy * ry) / norm_r;
        let rep_by = (-sy * rx + cy * ry) / norm_r;
        out.vx_body_mps += rep_bx * 0.20;
        if archetype.supports_lateral_strafe() {
            out.vy_body_mps += rep_by * 0.25;
        }
        out.omega_z_rps += rep_by * 0.55;
        intervened = true;
    }
    let a_max = KITCHEN_QUARRY_TILE_MU * STANDARD_GRAVITY_MPS2;
    let lat_accel = (out.vx_body_mps * out.omega_z_rps).abs();
    if lat_accel > a_max && lat_accel > 1e-6 {
        let scale = (a_max / lat_accel).sqrt();
        out.vx_body_mps *= scale;
        out.omega_z_rps *= scale;
        intervened = true;
    }
    let delta = ((out.vx_body_mps - cmd.vx_body_mps).powi(2)
        + (out.vy_body_mps - cmd.vy_body_mps).powi(2)
        + (out.omega_z_rps - cmd.omega_z_rps).powi(2))
    .sqrt();
    (out, intervened, delta)
}

fn push_out_of_aabbs_2d(
    pos: &mut [f64; 2],
    margin: f64,
    obstacles: &[Aabb2d],
    room_min_xy: [f64; 2],
    room_max_xy: [f64; 2],
) {
    for obs in obstacles {
        let cx = pos[0].clamp(obs.min_xy[0], obs.max_xy[0]);
        let cy = pos[1].clamp(obs.min_xy[1], obs.max_xy[1]);
        let dx = pos[0] - cx;
        let dy = pos[1] - cy;
        let d2 = dx * dx + dy * dy;
        if d2 < margin * margin {
            let d = d2.sqrt();
            if d > 1e-6 {
                let cand = [cx + (dx / d) * margin, cy + (dy / d) * margin];
                if (room_min_xy[0]..=room_max_xy[0]).contains(&cand[0])
                    && (room_min_xy[1]..=room_max_xy[1]).contains(&cand[1])
                {
                    *pos = cand;
                    continue;
                }
            }
            let candidates = [
                (
                    [obs.min_xy[0] - margin, pos[1]],
                    (pos[0] - (obs.min_xy[0] - margin)).abs(),
                ),
                (
                    [obs.max_xy[0] + margin, pos[1]],
                    ((obs.max_xy[0] + margin) - pos[0]).abs(),
                ),
                (
                    [pos[0], obs.min_xy[1] - margin],
                    (pos[1] - (obs.min_xy[1] - margin)).abs(),
                ),
                (
                    [pos[0], obs.max_xy[1] + margin],
                    ((obs.max_xy[1] + margin) - pos[1]).abs(),
                ),
            ];
            let best_in_room = candidates
                .iter()
                .filter(|(c, _)| {
                    (room_min_xy[0]..=room_max_xy[0]).contains(&c[0])
                        && (room_min_xy[1]..=room_max_xy[1]).contains(&c[1])
                })
                .min_by(|a, b| a.1.total_cmp(&b.1));
            let chosen = best_in_room
                .or_else(|| candidates.iter().min_by(|a, b| a.1.total_cmp(&b.1)))
                .expect("four face escape candidates")
                .0;
            pos[0] = chosen[0].clamp(room_min_xy[0], room_max_xy[0]);
            pos[1] = chosen[1].clamp(room_min_xy[1], room_max_xy[1]);
        }
    }
}

/// Exact closed-form `SE(2)` exponential map step `exp([omega_z, vx, vy] * dt)` from `(pos, yaw)`.
#[must_use]
pub fn integrate_se2_exact(
    pos: [f64; 2],
    yaw: f64,
    vx_body: f64,
    vy_body: f64,
    omega_z: f64,
    dt_s: f64,
) -> ([f64; 2], f64) {
    let theta = omega_z * dt_s;
    let (a, b) = if theta.abs() > 1e-7 {
        (theta.sin() / theta, (1.0 - theta.cos()) / theta)
    } else {
        let t2 = theta * theta;
        (
            1.0 - t2 / 6.0 + (t2 * t2) / 120.0,
            0.5 * theta - (theta * t2) / 24.0,
        )
    };
    let dx_body = (a * vx_body - b * vy_body) * dt_s;
    let dy_body = (b * vx_body + a * vy_body) * dt_s;
    let (sy, cy) = yaw.sin_cos();
    let next_pos = [
        pos[0] + cy * dx_body - sy * dy_body,
        pos[1] + sy * dx_body + cy * dy_body,
    ];
    (next_pos, wrap_angle(yaw + theta))
}

/// Execute a single closed-loop episode, returning both referee [`EpisodeEvalMetrics`] and the
/// exact sampled [`TrajectorySampleWorld`] trace (for training dataset export).
#[allow(clippy::too_many_arguments)]
pub fn run_closed_loop_episode<W, P>(
    arm_name: &str,
    scenario: &KitchenEvalScenario,
    archetype: RobotArchetype,
    hazard_active: bool,
    oracle_mode: bool,
    steps: usize,
    dt_s: f64,
    mut wm_callback: W,
    mut blind_policy: P,
) -> Result<(EpisodeEvalMetrics, Vec<TrajectorySampleWorld>), WorldModelError>
where
    W: FnMut(&RefereeWorldSnapshot) -> ClosedLoopWmFeedback,
    P: FnMut(&BlindPolicyObservation) -> BlindPolicyCommand,
{
    scenario.validate()?;
    if !dt_s.is_finite() || dt_s <= 0.0 || dt_s > 0.5 {
        return Err(WorldModelError::InvalidArgument {
            field: "dt_s".to_owned(),
            detail: format!("dt_s must be finite in (0, 0.5], got {dt_s}"),
        });
    }
    let mut pos = scenario.start_xy;
    let mut yaw = scenario.start_yaw_rad;
    let mut vel_body = [0.0_f64; 3];
    let mut omega_body = [0.0_f64; 3];

    let mut min_clearance_m = f64::INFINITY;
    let mut min_ttc_s: Option<f64> = None;
    let mut near_miss_ticks = 0_u64;
    let mut collision_ticks = 0_u64;
    let mut shield_intervention_ticks = 0_u64;
    let mut total_shield_delta = 0.0_f64;
    let mut speed_head_samples = 0_u64;
    let mut speed_head_err_sum = 0.0_f64;
    let mut total_distance_m = 0.0_f64;
    let mut goal_reached = false;

    let peers_at = |time_s| -> Vec<MovingDisc2d> {
        if hazard_active {
            scenario
                .hazard_actors
                .iter()
                .filter_map(|actor| actor.sample_at(time_s))
                .collect()
        } else {
            Vec::new()
        }
    };
    let mut active_peers = peers_at(0.0);
    let mut trace = Vec::with_capacity(steps + 1);
    for step_idx in 0..=steps {
        let t_s = step_idx as f64 * dt_s;
        let mut active_obstacles = scenario.static_obstacles.clone();
        if hazard_active {
            active_obstacles.extend(scenario.hazard_obstacles.iter().cloned());
        }
        let (sy, cy) = yaw.sin_cos();
        let vx_w = cy * vel_body[0] - sy * vel_body[1];
        let vy_w = sy * vel_body[0] + cy * vel_body[1];
        let hit = compute_analytical_ttc(
            pos,
            [vx_w, vy_w],
            scenario.ego_radius_m,
            &active_obstacles,
            &active_peers,
        );
        let wall_clear = (pos[0] - scenario.ego_radius_m)
            .min(scenario.room_width_m - pos[0] - scenario.ego_radius_m)
            .min(pos[1] - scenario.ego_radius_m)
            .min(scenario.room_depth_m - pos[1] - scenario.ego_radius_m);
        let finite_clearance = hit.clearance_m.min(wall_clear);
        let wall_is_nearest = hit.ttc_s.is_none() && wall_clear < hit.clearance_m;
        trace.push(TrajectorySampleWorld {
            t_s,
            pos_m: [pos[0], pos[1], 0.0],
            rpy_rad: [0.0, 0.0, yaw],
            vel_body_mps: vel_body,
            omega_body_rps: omega_body,
            clearance_m: finite_clearance,
            ttc_s: hit.ttc_s,
            ttc_closing_mps: hit.ttc_closing_mps,
            nearest_hazard_id: if wall_is_nearest {
                Some("room-wall".to_owned())
            } else {
                hit.ttc_hazard_id.clone().or(hit.nearest_id.clone())
            },
            nearest_hazard_kind: if hit.ttc_s.is_some() {
                hit.ttc_hazard_kind.clone()
            } else if wall_is_nearest {
                "room_wall".to_owned()
            } else {
                hit.nearest_kind.clone()
            },
        });
        if step_idx == steps {
            if steps == 0 {
                min_clearance_m = finite_clearance;
                min_ttc_s = hit.ttc_s;
            }
            break;
        }

        let sensor_speed_mps = vel_body[0].hypot(vel_body[1]);
        let snap = RefereeWorldSnapshot {
            sim_time_s: t_s,
            ego_pos_xy: pos,
            ego_yaw_rad: yaw,
            sensor_speed_mps,
            ego_radius_m: scenario.ego_radius_m,
            active_obstacles,
            active_peers,
        };
        let wm = wm_callback(&snap);
        let wm_ctrl_invalid = wm.control_step.is_some_and(|c| {
            !c.accel_mps2.is_finite()
                || !c.curvature_inv_m.is_finite()
                || !c.steering_rad.is_finite()
                || !c.target_speed_mps.is_finite()
        });
        if !wm.collision_risk.is_finite() || wm_ctrl_invalid {
            return Err(WorldModelError::InvalidArgument {
                field: "wm_callback".to_owned(),
                detail: format!(
                    "world-model callback returned non-finite feedback at step {step_idx}"
                ),
            });
        }
        let obs = BlindPolicyObservation {
            sim_time_s: t_s,
            ego_pos_xy: pos,
            ego_yaw_rad: yaw,
            sensor_speed_mps,
            goal_xy: scenario.goal_xy,
            archetype,
            max_speed_mps: scenario.max_speed_mps,
            max_omega_rps: scenario.max_omega_rps,
            wm_risk: wm.collision_risk,
            wm_control_step: wm.control_step,
            wm_speed_head_mps: wm.speed_head_mps,
            wm_speed_source: wm.speed_source,
        };
        let raw_cmd = if oracle_mode {
            oracle_fused_policy(&obs, &snap)
        } else {
            blind_policy(&obs)
        };
        if !raw_cmd.vx_body_mps.is_finite()
            || !raw_cmd.vy_body_mps.is_finite()
            || !raw_cmd.omega_z_rps.is_finite()
            || !raw_cmd.steer_rad.is_finite()
        {
            return Err(WorldModelError::InvalidArgument {
                field: "blind_policy".to_owned(),
                detail: format!("policy returned non-finite command at step {step_idx}"),
            });
        }
        let (safe_cmd, shield_hit, shield_delta) =
            apply_downstream_safety_shield(raw_cmd, yaw, &snap, archetype);

        // Exact closed-form SE(2) exponential-map step (twist integration in body frame).
        let (pre_proj, next_yaw) = integrate_se2_exact(
            pos,
            yaw,
            safe_cmd.vx_body_mps,
            safe_cmd.vy_body_mps,
            safe_cmd.omega_z_rps,
            dt_s,
        );
        let (sy_next, cy_next) = next_yaw.sin_cos();
        let next_vx_w = cy_next * safe_cmd.vx_body_mps - sy_next * safe_cmd.vy_body_mps;
        let next_vy_w = sy_next * safe_cmd.vx_body_mps + cy_next * safe_cmd.vy_body_mps;
        // Score the attempted endpoint before projection, with peers at that same time.
        active_peers = peers_at((step_idx + 1) as f64 * dt_s);
        let pre_hit = compute_analytical_ttc(
            pre_proj,
            [next_vx_w, next_vy_w],
            scenario.ego_radius_m,
            &snap.active_obstacles,
            &active_peers,
        );
        let pre_wall_clear = (pre_proj[0] - scenario.ego_radius_m)
            .min(scenario.room_width_m - pre_proj[0] - scenario.ego_radius_m)
            .min(pre_proj[1] - scenario.ego_radius_m)
            .min(scenario.room_depth_m - pre_proj[1] - scenario.ego_radius_m);
        let pre_clearance_m = pre_hit.clearance_m.min(pre_wall_clear);

        let room_min_xy = [scenario.ego_radius_m + 0.10, scenario.ego_radius_m + 0.10];
        let room_max_xy = [
            scenario.room_width_m - scenario.ego_radius_m - 0.10,
            scenario.room_depth_m - scenario.ego_radius_m - 0.10,
        ];
        let mut next_pos = pre_proj;
        next_pos[0] = next_pos[0].clamp(room_min_xy[0], room_max_xy[0]);
        next_pos[1] = next_pos[1].clamp(room_min_xy[1], room_max_xy[1]);
        push_out_of_aabbs_2d(
            &mut next_pos,
            scenario.ego_radius_m + 0.03,
            &snap.active_obstacles,
            room_min_xy,
            room_max_xy,
        );

        let dx = next_pos[0] - pos[0];
        let dy = next_pos[1] - pos[1];
        total_distance_m += dx.hypot(dy);
        vel_body = if next_pos == pre_proj {
            // The exact free SE(2) arc has a constant body twist.
            [safe_cmd.vx_body_mps, safe_cmd.vy_body_mps, 0.0]
        } else {
            // A stop or slide changes the translation. Express the accepted displacement
            // per second in the body axes at the new observation.
            [
                (cy_next * dx + sy_next * dy) / dt_s,
                (-sy_next * dx + cy_next * dy) / dt_s,
                0.0,
            ]
        };
        pos = next_pos;
        yaw = next_yaw;
        omega_body = [0.0, 0.0, safe_cmd.omega_z_rps];

        if pre_clearance_m < min_clearance_m {
            min_clearance_m = pre_clearance_m;
        }
        if let Some(t) = pre_hit.ttc_s
            && t.is_finite()
            && min_ttc_s.is_none_or(|cur| t < cur)
        {
            min_ttc_s = Some(t);
        }
        let raw_collision = pre_clearance_m <= 0.0;
        if raw_collision {
            collision_ticks += 1;
        }
        if sample_is_near_miss(pre_clearance_m, pre_hit.ttc_s) {
            near_miss_ticks += 1;
        }
        if shield_hit {
            shield_intervention_ticks += 1;
            total_shield_delta += shield_delta;
        }
        if let Some(v_head) = wm.speed_head_mps
            && v_head.is_finite()
        {
            // Compare video speed-head estimate against actual speed AT EXPOSURE `t_s` (not post-command).
            speed_head_samples += 1;
            speed_head_err_sum += (v_head - sensor_speed_mps).abs();
        }
        if (pos[0] - scenario.goal_xy[0]).hypot(pos[1] - scenario.goal_xy[1]) <= 0.45 {
            goal_reached = true;
        }
    }

    let final_goal_distance_m = (pos[0] - scenario.goal_xy[0]).hypot(pos[1] - scenario.goal_xy[1]);
    let speed_head_mae_mps = if speed_head_samples > 0 {
        speed_head_err_sum / (speed_head_samples as f64)
    } else {
        0.0
    };
    let metrics = EpisodeEvalMetrics {
        arm_name: arm_name.to_owned(),
        ticks: steps as u64,
        min_clearance_m,
        min_ttc_s,
        near_miss_ticks,
        collision_ticks,
        shield_intervention_ticks,
        total_shield_delta,
        speed_head_samples,
        speed_head_mae_mps,
        goal_reached,
        final_goal_distance_m,
        total_distance_m,
    };
    Ok((metrics, trace))
}

/// Run a controlled three-arm closed-loop ablation (`oracle_fused`, `blind_no_wm`,
/// `blind_with_badas`) on identical initial conditions and hazards.
pub fn run_closed_loop_ablation<W>(
    scenario: &KitchenEvalScenario,
    archetype: RobotArchetype,
    steps: usize,
    dt_s: f64,
    mut badas_predictor: W,
) -> Result<ClosedLoopAblationSummary, WorldModelError>
where
    W: FnMut(&RefereeWorldSnapshot) -> ClosedLoopWmFeedback,
{
    let (oracle_fused, _) = run_closed_loop_episode(
        "oracle_fused",
        scenario,
        archetype,
        true,
        true,
        steps,
        dt_s,
        |_| ClosedLoopWmFeedback::default(),
        default_blind_badas_policy,
    )?;
    let (blind_no_wm, _) = run_closed_loop_episode(
        "blind_no_wm",
        scenario,
        archetype,
        true,
        false,
        steps,
        dt_s,
        |_| ClosedLoopWmFeedback::default(),
        default_blind_badas_policy,
    )?;
    let (blind_with_badas, _) = run_closed_loop_episode(
        "blind_with_badas",
        scenario,
        archetype,
        true,
        false,
        steps,
        dt_s,
        &mut badas_predictor,
        default_blind_badas_policy,
    )?;
    Ok(ClosedLoopAblationSummary {
        scenario_id: scenario.scenario_id.clone(),
        archetype,
        steps,
        dt_s,
        oracle_fused,
        blind_no_wm,
        blind_with_badas,
    })
}

/// Generate a matched counterfactual clean-vs-hazard twin rollout on any [`KitchenEvalScenario`],
/// [`RobotArchetype`], and [`CameraRigExtrinsics`], producing training-ready
/// [`RoboticsTrainingWindow`]s (20x7 `past_pose`, 64x7 omnidirectional SE(2) targets, exact
/// analytical TTC, unicycle-head mismatch metrics, and BLAKE3 digests).
#[allow(clippy::too_many_arguments)]
pub fn generate_scenario_counterfactual_pair<W>(
    scenario: &KitchenEvalScenario,
    rig: CameraRigExtrinsics,
    anchor_step_idx: usize,
    oracle_controller: bool,
    mut wm_callback: W,
) -> Result<CounterfactualHazardPair, WorldModelError>
where
    W: FnMut(&RefereeWorldSnapshot) -> ClosedLoopWmFeedback,
{
    rig.validate()?;
    scenario.validate()?;
    let total_steps = anchor_step_idx
        .checked_add(BADAS_FUTURE_HORIZON_STEPS + 1)
        .ok_or_else(|| WorldModelError::InvalidArgument {
            field: "anchor_step_idx".to_owned(),
            detail: "anchor_step_idx overflows step horizon".to_owned(),
        })?;
    let pair_id = format!(
        "cf:{}:{}:{}:a{}",
        scenario.scenario_id, rig.robot_id, rig.mount_name, anchor_step_idx
    );

    let (_, clean_trace) = run_closed_loop_episode(
        "clean",
        scenario,
        rig.archetype,
        false,
        oracle_controller,
        total_steps,
        BADAS_TRAJECTORY_DT_S,
        &mut wm_callback,
        default_blind_badas_policy,
    )?;
    let (_, hazard_trace) = run_closed_loop_episode(
        "hazard",
        scenario,
        rig.archetype,
        true,
        oracle_controller,
        total_steps,
        BADAS_TRAJECTORY_DT_S,
        &mut wm_callback,
        default_blind_badas_policy,
    )?;

    let clean = build_robotics_training_window(
        &format!("{pair_id}:clean"),
        &pair_id,
        "clean",
        rig.clone(),
        &clean_trace,
        anchor_step_idx,
        BADAS_TRAJECTORY_DT_S,
        Vec::new(),
    )?;
    let hazard = build_robotics_training_window(
        &format!("{pair_id}:hazard"),
        &pair_id,
        "hazard",
        rig,
        &hazard_trace,
        anchor_step_idx,
        BADAS_TRAJECTORY_DT_S,
        vec![scenario.hazard_name.clone()],
    )?;
    let clearance_delta_m =
        hazard.safety_horizon.min_clearance_m - clean.safety_horizon.min_clearance_m;
    let near_miss_flipped =
        !clean.safety_horizon.near_miss_occurred && hazard.safety_horizon.near_miss_occurred;
    let collision_flipped =
        !clean.safety_horizon.collision_occurred && hazard.safety_horizon.collision_occurred;
    let pair_preimage = format!(
        "{COUNTERFACTUAL_PAIR_SCHEMA}|{pair_id}|{}|{}|{}",
        scenario.hazard_name, clean.digest_b3, hazard.digest_b3
    );
    let pair_digest_b3 = domain_hash_hex(COUNTERFACTUAL_PAIR_SCHEMA, pair_preimage.as_bytes());

    Ok(CounterfactualHazardPair {
        schema: COUNTERFACTUAL_PAIR_SCHEMA.to_owned(),
        pair_id,
        hazard_name: scenario.hazard_name.clone(),
        clean,
        hazard,
        clearance_delta_m,
        near_miss_flipped,
        collision_flipped,
        pair_digest_b3,
    })
}

/// Forward-cone visual hazard predictor emulating a calibrated BADAS world model for offline
/// deterministic ablation & unit testing (computes ONLY from forward-cone hazard visibility +
/// exact sensor speed, returning realistic `trajectory_controls`-derived [`TrajectoryControlStep`]).
#[must_use]
pub fn forward_cone_badas_surrogate(
    snap: &RefereeWorldSnapshot,
    speed_head_bias_mps: f64,
) -> ClosedLoopWmFeedback {
    let (sy, cy) = snap.ego_yaw_rad.sin_cos();
    let mut nearest_fwd = f64::INFINITY;
    let mut lateral_offset = 0.0_f64;

    for obs in &snap.active_obstacles {
        if !obs.id.starts_with("hazard-") {
            continue;
        }
        let ox = 0.5 * (obs.min_xy[0] + obs.max_xy[0]) - snap.ego_pos_xy[0];
        let oy = 0.5 * (obs.min_xy[1] + obs.max_xy[1]) - snap.ego_pos_xy[1];
        let fwd = cy * ox + sy * oy;
        let lat = -sy * ox + cy * oy;
        if fwd > -0.1 && fwd < 2.8 && lat.abs() < 1.1 && fwd < nearest_fwd {
            nearest_fwd = fwd;
            lateral_offset = lat;
        }
    }
    for peer in &snap.active_peers {
        let ox = peer.pos_xy[0] - snap.ego_pos_xy[0];
        let oy = peer.pos_xy[1] - snap.ego_pos_xy[1];
        let fwd = cy * ox + sy * oy;
        let lat = -sy * ox + cy * oy;
        if fwd > -0.1 && fwd < 3.0 && lat.abs() < 1.4 && fwd < nearest_fwd {
            nearest_fwd = fwd;
            lateral_offset = lat;
        }
    }

    let (risk, accel, kappa) = if nearest_fwd.is_finite() {
        let proximity = ((2.8 - nearest_fwd) / 2.8).clamp(0.0, 1.0);
        let evade_dir = if lateral_offset >= 0.0 { -1.0 } else { 1.0 };
        (
            0.35 + 0.60 * proximity,
            -1.8 * proximity,
            evade_dir * (0.45 + 0.45 * proximity),
        )
    } else {
        (0.04, 0.4, 0.0)
    };
    let dt = BADAS_TRAJECTORY_DT_S;
    let target_speed_mps = (snap.sensor_speed_mps + accel * dt).max(0.0);
    let steering_rad = snap.sensor_speed_mps * kappa * dt;
    ClosedLoopWmFeedback {
        collision_risk: risk,
        control_step: Some(TrajectoryControlStep {
            accel_mps2: accel,
            curvature_inv_m: kappa,
            steering_rad,
            target_speed_mps,
        }),
        speed_head_mps: Some((snap.sensor_speed_mps + speed_head_bias_mps).max(0.0)),
        speed_source: Some(SpeedSource::Sensor),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blind_closed_loop_ablation_proves_badas_cuts_shield_interventions_and_tracks_speed_drift() {
        let scenario = KitchenEvalScenario::speedrack_aisle();
        let summary =
            run_closed_loop_ablation(&scenario, RobotArchetype::AckermannTug, 160, 0.05, |snap| {
                forward_cone_badas_surrogate(snap, 0.45)
            })
            .expect("ablation");

        // In blind_no_wm, the policy has ZERO obstacle info so it runs right into the speedrack
        // hazard, forcing heavy downstream safety-shield intervention.
        assert!(
            summary.blind_no_wm.shield_intervention_ticks > 15,
            "blind baseline must trigger shield heavily: {:?}",
            summary.blind_no_wm
        );
        // With BADAS sensor-speed-conditioned trajectory_controls, the blind policy slows and
        // steers around the hazard BEFORE the downstream shield has to intervene!
        assert!(
            summary.blind_with_badas.shield_intervention_ticks
                < summary.blind_no_wm.shield_intervention_ticks,
            "BADAS must cut shield interventions vs blind baseline: with={:?} without={:?}",
            summary.blind_with_badas,
            summary.blind_no_wm
        );
        assert!(
            summary.blind_with_badas.min_clearance_m > summary.blind_no_wm.min_clearance_m,
            "BADAS must increase min clearance: with={} without={}",
            summary.blind_with_badas.min_clearance_m,
            summary.blind_no_wm.min_clearance_m
        );
        // Video speed-head MAE tracks the exact +0.45 m/s speed-head error at exposure time.
        assert!(
            (summary.blind_with_badas.speed_head_mae_mps - 0.45).abs() < 1e-12,
            "speed_head_mae={}",
            summary.blind_with_badas.speed_head_mae_mps
        );
    }

    #[test]
    fn se2_exponential_map_tracks_exact_circular_arc_and_invalid_scenario_refuses() {
        // Exact unit-radius quarter-circle arc: vx=1, vy=0, omega=1 over dt=pi/2 -> (1, 1), yaw=pi/2.
        let (p, yaw) =
            integrate_se2_exact([0.0, 0.0], 0.0, 1.0, 0.0, 1.0, std::f64::consts::FRAC_PI_2);
        assert!((p[0] - 1.0).abs() < 1e-12, "x={}", p[0]);
        assert!((p[1] - 1.0).abs() < 1e-12, "y={}", p[1]);
        assert!(
            (yaw - std::f64::consts::FRAC_PI_2).abs() < 1e-12,
            "yaw={yaw}"
        );

        // Invalid tiny room width would panic in clamp if unvalidated; must return Err.
        let mut bad = KitchenEvalScenario::speedrack_aisle();
        bad.room_width_m = 0.5;
        assert!(
            run_closed_loop_episode(
                "bad",
                &bad,
                RobotArchetype::AckermannTug,
                false,
                false,
                10,
                0.05,
                |_| ClosedLoopWmFeedback::default(),
                default_blind_badas_policy,
            )
            .is_err()
        );

        // Inverted obstacle bounds must be refused before clamp can panic.
        let mut bad_obs = KitchenEvalScenario::speedrack_aisle();
        bad_obs.static_obstacles.push(Aabb2d {
            id: "inverted".to_owned(),
            kind: "static_fixture".to_owned(),
            min_xy: [5.0, 5.0],
            max_xy: [4.0, 4.0],
        });
        assert!(bad_obs.validate().is_err());

        // Non-finite blind policy commands must be refused cleanly.
        let ok_scene = KitchenEvalScenario::speedrack_aisle();
        assert!(
            run_closed_loop_episode(
                "nan_policy",
                &ok_scene,
                RobotArchetype::DiffDriveCart,
                false,
                false,
                4,
                0.05,
                |_| ClosedLoopWmFeedback::default(),
                |_| BlindPolicyCommand {
                    vx_body_mps: f64::NAN,
                    vy_body_mps: 0.0,
                    omega_z_rps: 0.0,
                    steer_rad: 0.0,
                },
            )
            .is_err()
        );
    }

    #[test]
    fn projected_odometry_reaches_camera_policy_and_training_trace() {
        let mut scene = KitchenEvalScenario::speedrack_aisle();
        scene.static_obstacles.clear();
        scene.start_xy = [scene.room_width_m - scene.ego_radius_m - 0.10, 5.0];
        // Facing north: body right drives into the east wall, body forward slides along it.
        scene.start_yaw_rad = std::f64::consts::FRAC_PI_2;
        for forward in [0.0, 0.5] {
            let mut camera_speed = Vec::new();
            let mut policy_speed = Vec::new();
            let (metrics, trace) = run_closed_loop_episode(
                "slide",
                &scene,
                RobotArchetype::MecanumCourier,
                false,
                false,
                2,
                0.25,
                |snap| {
                    camera_speed.push(snap.sensor_speed_mps);
                    ClosedLoopWmFeedback {
                        speed_head_mps: Some(if snap.sim_time_s == 0.0 { 0.0 } else { forward }),
                        ..Default::default()
                    }
                },
                |obs| {
                    policy_speed.push(obs.sensor_speed_mps);
                    BlindPolicyCommand {
                        vx_body_mps: forward,
                        vy_body_mps: -1.0,
                        omega_z_rps: 0.0,
                        steer_rad: 0.0,
                    }
                },
            )
            .expect("wall slide");
            assert_eq!(camera_speed, policy_speed);
            assert_eq!(camera_speed.len(), 2);
            assert_eq!(camera_speed[0], 0.0);
            assert!((camera_speed[1] - forward).abs() < 1e-12);
            assert!(metrics.speed_head_mae_mps < 1e-12);
            assert!((metrics.total_distance_m - 0.5 * forward).abs() < 1e-12);
            for sample in &trace[1..] {
                assert_eq!(sample.pos_m[0], scene.start_xy[0]);
                assert!((sample.vel_body_mps[0] - forward).abs() < 1e-12);
                assert!(sample.vel_body_mps[1].abs() < 1e-12);
            }
            assert_eq!(
                metrics.collision_ticks, 2,
                "the outward commands still hit the wall"
            );
        }
    }

    #[test]
    fn free_turn_preserves_instantaneous_body_twist() {
        let mut scene = KitchenEvalScenario::speedrack_aisle();
        scene.static_obstacles.clear();
        let (_, trace) = run_closed_loop_episode(
            "free_turn",
            &scene,
            RobotArchetype::MecanumCourier,
            false,
            false,
            1,
            0.25,
            |_| ClosedLoopWmFeedback::default(),
            |_| BlindPolicyCommand {
                vx_body_mps: 0.8,
                vy_body_mps: -0.2,
                omega_z_rps: 1.0,
                steer_rad: 0.0,
            },
        )
        .expect("free constant twist");
        assert_eq!(trace[1].vel_body_mps, [0.8, -0.2, 0.0]);
        assert_eq!(trace[1].omega_body_rps, [0.0, 0.0, 1.0]);
        assert!((trace[1].rpy_rad[2] - trace[0].rpy_rad[2] - 0.25).abs() < 1e-12);
    }

    #[test]
    fn referee_scores_moving_peers_at_the_ego_endpoint() {
        let mut scene = KitchenEvalScenario::crossing_chef();
        scene.static_obstacles.clear();
        scene.start_xy = [5.0, 5.0];
        scene.start_yaw_rad = 0.0;
        scene.ego_radius_m = 0.3;
        // Continuous crossing, first active exactly at the endpoint, gone before the endpoint.
        for (start_x, from, until, expected_collisions) in [
            (6.25, 0.0, 1.0, 1),
            (5.25, 0.25, 1.0, 1),
            (5.25, 0.0, 0.125, 0),
        ] {
            let peer = &mut scene.hazard_actors[0];
            peer.start_xy = [start_x, 5.0];
            peer.vel_xy = [-4.0, 0.0];
            peer.radius_m = 0.2;
            peer.active_from_s = from;
            peer.active_until_s = until;
            let (metrics, trace) = run_closed_loop_episode(
                "crossing",
                &scene,
                RobotArchetype::MecanumCourier,
                true,
                false,
                1,
                0.25,
                |_| ClosedLoopWmFeedback::default(),
                |_| BlindPolicyCommand {
                    vx_body_mps: 0.0,
                    vy_body_mps: 0.0,
                    omega_z_rps: 0.0,
                    steer_rad: 0.0,
                },
            )
            .expect("crossing peer");
            assert_eq!(trace[1].t_s, 0.25);
            assert_eq!(metrics.collision_ticks, expected_collisions);
            assert_eq!(metrics.min_clearance_m, trace[1].clearance_m);
            if expected_collisions == 1 {
                assert!((metrics.min_clearance_m + 0.25).abs() < 1e-12);
                assert_eq!(metrics.min_ttc_s, Some(0.0));
            } else {
                assert!(metrics.min_clearance_m > 4.0);
                assert_eq!(metrics.min_ttc_s, None);
            }
        }
    }

    #[test]
    fn referee_counts_physical_contacts_separately_from_near_misses() {
        let mut scene = KitchenEvalScenario::crossing_chef();
        scene.static_obstacles.clear();
        scene.start_xy = [5.0, 5.0];
        scene.ego_radius_m = 0.25;
        for (peer_x, peer_vx, contacts, near_misses) in [
            (5.25, 0.0, 1, 0), // overlap
            (5.5, 0.0, 1, 0),  // exact touch
            (5.75, 0.0, 0, 1), // +0.25 m clearance with no approach
            (6.5, -1.0, 0, 1), // +1.0 m clearance, approaching in 1.0 s
            (6.5, 1.0, 0, 0),  // same clearance, moving away
        ] {
            let peer = &mut scene.hazard_actors[0];
            peer.start_xy = [peer_x, 5.0];
            peer.vel_xy = [peer_vx, 0.0];
            peer.radius_m = 0.25;
            peer.active_from_s = 0.25;
            let (metrics, _) = run_closed_loop_episode(
                "approach",
                &scene,
                RobotArchetype::MecanumCourier,
                true,
                false,
                1,
                0.25,
                |_| ClosedLoopWmFeedback::default(),
                |_| BlindPolicyCommand {
                    vx_body_mps: 0.0,
                    vy_body_mps: 0.0,
                    omega_z_rps: 0.0,
                    steer_rad: 0.0,
                },
            )
            .expect("stationary robot and observed peer");
            assert_eq!(
                (metrics.collision_ticks, metrics.near_miss_ticks),
                (contacts, near_misses)
            );
        }
    }

    #[test]
    fn stationary_robot_accelerates_using_trajectory_controls_target_speed_not_current_speed() {
        // Roni's exact technical point: speed_mps is CURRENT speed (0.0 at rest), so control must
        // use trajectory_controls (target_speed_mps > 0 when a > 0), NOT current speed_mps!
        let obs = BlindPolicyObservation {
            sim_time_s: 0.0,
            ego_pos_xy: [7.362, 2.2],
            ego_yaw_rad: std::f64::consts::FRAC_PI_2,
            sensor_speed_mps: 0.0,
            goal_xy: [7.362, 10.6],
            archetype: RobotArchetype::AckermannTug,
            max_speed_mps: 1.0,
            max_omega_rps: 1.5,
            wm_risk: 0.02,
            wm_control_step: Some(TrajectoryControlStep {
                accel_mps2: 2.0,
                curvature_inv_m: 0.0,
                steering_rad: 0.0,
                target_speed_mps: 0.20,
            }),
            wm_speed_head_mps: Some(0.0),
            wm_speed_source: Some(SpeedSource::Sensor),
        };
        let cmd = default_blind_badas_policy(&obs);
        assert!(
            (cmd.vx_body_mps - 0.20).abs() < 1e-12,
            "stationary robot must accelerate to target_speed_mps=0.20, got {}",
            cmd.vx_body_mps
        );
    }

    #[test]
    fn counterfactual_pair_for_crossing_chef_and_omnidirectional_strafe_produces_rich_se2_labels() {
        // 1. Dynamic moving human crossing aisle.
        let chef_scene = KitchenEvalScenario::crossing_chef();
        let tug_rig =
            CameraRigExtrinsics::default_rigs_for_archetype("tug-01", RobotArchetype::AckermannTug)
                [0]
            .clone();
        let chef_pair =
            generate_scenario_counterfactual_pair(&chef_scene, tug_rig, 15, false, |snap| {
                forward_cone_badas_surrogate(snap, 0.2)
            })
            .expect("crossing chef pair");
        assert_eq!(chef_pair.clean.pair_id, chef_pair.hazard.pair_id);
        assert!(
            chef_pair.hazard.safety_horizon.min_clearance_m
                < chef_pair.clean.safety_horizon.min_clearance_m
        );
        assert!(chef_pair.clearance_delta_m < 0.0);

        // 2. Omnidirectional lateral strafe around dropped cart in prep aisle -> captures non-unicycle SE(2)!
        let strafe_scene = KitchenEvalScenario::prep_aisle_strafe();
        let omni_rig = CameraRigExtrinsics::default_rigs_for_archetype(
            "omni-01",
            RobotArchetype::MecanumCourier,
        )[0]
        .clone();
        let strafe_pair =
            generate_scenario_counterfactual_pair(&strafe_scene, omni_rig, 12, false, |snap| {
                forward_cone_badas_surrogate(snap, 0.1)
            })
            .expect("strafe pair");
        assert!(
            strafe_pair.hazard.maneuver_taxonomy.has_lateral_strafe,
            "omnidirectional evasion must trigger lateral strafe: {:?}",
            strafe_pair.hazard.maneuver_taxonomy
        );
        assert!(
            !strafe_pair.hazard.maneuver_taxonomy.unicycle_representable,
            "lateral strafe must be flagged as non-unicycle-representable"
        );
    }

    #[test]
    fn wall_mounted_fixture_ejects_into_room_and_nonfinite_wm_is_refused() {
        // 1. A robot colliding with a wall-flush fixture (e.g. combi-rollin-1 at x=15.24) must
        //    eject into the interior aisle, NEVER outside the room wall.
        let mut scene = KitchenEvalScenario::combi_door_swing();
        scene.start_xy = [14.70, 10.25];
        scene.start_yaw_rad = 0.0;
        let (_, trace) = run_closed_loop_episode(
            "wall_fixture",
            &scene,
            RobotArchetype::MecanumCourier,
            false,
            false,
            2,
            0.1,
            |_| ClosedLoopWmFeedback::default(),
            |_| BlindPolicyCommand {
                vx_body_mps: 0.5,
                vy_body_mps: 0.0,
                omega_z_rps: 0.0,
                steer_rad: 0.0,
            },
        )
        .expect("wall-flush fixture pushout");
        let min_x = scene.ego_radius_m + 0.10;
        let max_x = scene.room_width_m - scene.ego_radius_m - 0.10;
        let min_y = scene.ego_radius_m + 0.10;
        let max_y = scene.room_depth_m - scene.ego_radius_m - 0.10;
        for sample in &trace[1..] {
            assert!(
                ((min_x - 1e-9)..=(max_x + 1e-9)).contains(&sample.pos_m[0]),
                "ejected outside room X bounds: {}",
                sample.pos_m[0]
            );
            assert!(
                ((min_y - 1e-9)..=(max_y + 1e-9)).contains(&sample.pos_m[1]),
                "ejected outside room Y bounds: {}",
                sample.pos_m[1]
            );
        }

        // 2. When a room wall is strictly closer than any fixture and TTC is None, trace labels
        //    report room-wall rather than an unrelated distant fixture.
        let mut wall_scene = KitchenEvalScenario::speedrack_aisle();
        wall_scene.static_obstacles.clear();
        wall_scene.start_xy = [wall_scene.ego_radius_m + 0.12, 10.0];
        wall_scene.start_yaw_rad = 0.0;
        let (_, wall_trace) = run_closed_loop_episode(
            "wall_label",
            &wall_scene,
            RobotArchetype::MecanumCourier,
            false,
            false,
            0,
            0.1,
            |_| ClosedLoopWmFeedback::default(),
            default_blind_badas_policy,
        )
        .expect("wall label");
        assert_eq!(
            wall_trace[0].nearest_hazard_id.as_deref(),
            Some("room-wall")
        );
        assert_eq!(wall_trace[0].nearest_hazard_kind, "room_wall");

        // 3. Direct default_blind_badas_policy fails safe (finite, slow) on NaN wm_risk/control,
        //    while run_closed_loop_episode refuses non-finite wm_callback feedback cleanly.
        let bad_obs = BlindPolicyObservation {
            sim_time_s: 0.0,
            ego_pos_xy: [7.362, 2.2],
            ego_yaw_rad: std::f64::consts::FRAC_PI_2,
            sensor_speed_mps: 0.5,
            goal_xy: [7.362, 10.6],
            archetype: RobotArchetype::AckermannTug,
            max_speed_mps: 1.0,
            max_omega_rps: 1.5,
            wm_risk: f64::NAN,
            wm_control_step: Some(TrajectoryControlStep {
                accel_mps2: f64::NAN,
                curvature_inv_m: f64::NAN,
                steering_rad: f64::NAN,
                target_speed_mps: f64::NAN,
            }),
            wm_speed_head_mps: None,
            wm_speed_source: None,
        };
        let safe = default_blind_badas_policy(&bad_obs);
        assert!(
            safe.vx_body_mps.is_finite()
                && safe.vy_body_mps.is_finite()
                && safe.omega_z_rps.is_finite()
                && safe.steer_rad.is_finite()
                && safe.vx_body_mps <= 0.25
        );
        let err = run_closed_loop_episode(
            "nan_wm",
            &wall_scene,
            RobotArchetype::AckermannTug,
            false,
            false,
            2,
            0.1,
            |_| ClosedLoopWmFeedback {
                collision_risk: f64::NAN,
                ..Default::default()
            },
            default_blind_badas_policy,
        )
        .unwrap_err();
        assert!(matches!(
            err,
            WorldModelError::InvalidArgument { ref field, .. } if field == "wm_callback"
        ));
    }
}
