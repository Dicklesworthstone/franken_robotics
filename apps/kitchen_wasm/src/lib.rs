#![forbid(unsafe_code)]

pub mod appliances;
pub mod badas_kernel;
pub mod mujoco_contact;
pub mod vehicle_dyn;

use std::collections::BTreeMap;

#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::*;

use frob_lie::Vec3;
use frob_lie::twist;

use badas_kernel::{BadasEdgeHyperKernel, CameraFrame, GRID_CELLS, HORIZON_STEPS, K_MODES};
use mujoco_contact::{DelassusContactSolver, ObbBody, StaticAabb};
use vehicle_dyn::{
    DRY_QUARRY_MU, SuspensionState, compute_lie_power_w, integrate_cayley_bounded, quat_to_rpy,
    se3_error_and_log, se3_from_xyz_rpy, step_4corner_split_mu, step_suspension,
};

pub const BODY_INPUT_STRIDE: usize = 21;
pub const BODY_OUTPUT_STRIDE: usize = 30;
pub const OBSTACLE_STRIDE: usize = 6;
pub const DRIVE_OUTPUT_STRIDE: usize = 5;

/// Persistent physics engine combining MuJoCo coupled Delassus multi-contact PGS,
/// `frob-lie` 4-chart Log + bounded Cayley SE(3) integration, and 4-corner Split-Mu
/// mechanics + Kelvin-Voigt suspension ODE.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen)]
pub struct WasmKitchenPhysics {
    solver: DelassusContactSolver,
    obstacles: Vec<StaticAabb>,
    suspensions: BTreeMap<u32, SuspensionState>,
    bodies_scratch: Vec<ObbBody>,
    out_scratch: Vec<f64>,
    drive_scratch: Vec<f64>,
}

impl Default for WasmKitchenPhysics {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen)]
impl WasmKitchenPhysics {
    #[cfg_attr(target_arch = "wasm32", wasm_bindgen(constructor))]
    #[must_use]
    pub fn new() -> Self {
        Self {
            solver: DelassusContactSolver::new(),
            obstacles: Vec::with_capacity(48),
            suspensions: BTreeMap::new(),
            bodies_scratch: Vec::with_capacity(16),
            out_scratch: Vec::with_capacity(16 * BODY_OUTPUT_STRIDE),
            drive_scratch: Vec::with_capacity(16 * DRIVE_OUTPUT_STRIDE),
        }
    }

    /// Upload active static/dynamic obstacle AABBs (`[id, min_x, min_y, max_x, max_y, mu] * N`).
    pub fn set_obstacles(&mut self, data: &[f64]) {
        self.solver.set_contact_heights(&[], &[]);
        self.obstacles.clear();
        for chunk in data.as_chunks::<OBSTACLE_STRIDE>().0 {
            self.obstacles.push(StaticAabb {
                id: chunk[0].max(0.0) as u32,
                min_x: chunk[1],
                min_y: chunk[2],
                max_x: chunk[3],
                max_y: chunk[4],
                mu: if chunk[5].is_finite() && chunk[5] > 0.01 {
                    chunk[5]
                } else {
                    DRY_QUARRY_MU
                },
            });
        }
    }

    /// Set grounded body heights and fixture underside elevations in packed row
    /// order. Re-upload after replacing the obstacles or changing the fleet.
    pub fn set_contact_heights(&mut self, body_heights_m: &[f64], obstacle_min_z_m: &[f64]) {
        self.solver
            .set_contact_heights(body_heights_m, obstacle_min_z_m);
    }

    /// Replace dynamic peer outlines: each row is body id, vertex count, then x/y pairs.
    pub fn set_peer_footprints(&mut self, packed: &[f64]) {
        self.solver.set_peer_footprints(packed);
    }

    pub fn clear_state(&mut self) {
        self.solver.clear_warmstart();
        self.suspensions.clear();
        self.drive_scratch.clear();
    }

    /// Applied body-frame drive Fx/Fy (N), yaw moment (N m), and the force
    /// (N) and yaw moment (N m) limits, in the last step's body order.
    pub fn last_drive_effort(&self) -> Vec<f64> {
        self.drive_scratch.clone()
    }

    /// Step all robots simultaneously over `dt_s` with coupled Delassus contact resolution.
    ///
    /// Input per robot (`BODY_INPUT_STRIDE = 21`):
    /// `[0]=id, [1]=x, [2]=y, [3]=yaw, [4]=vx_prev, [5]=vy_prev, [6]=omega_prev,`
    /// `[7]=half_len, [8]=half_wid, [9]=mass_kg, [10]=inertia_zz, [11]=wheelbase,`
    /// `[12]=track_w, [13]=cg_h, [14]=goal_x, [15]=goal_y, [16]=goal_yaw,`
    /// `[17]=cmd_vx_body, [18]=cmd_vy_body, [19]=cmd_omega, [20]=max_accel`
    ///
    /// Output per robot (`BODY_OUTPUT_STRIDE = 30`):
    /// `[0]=x, [1]=y, [2]=yaw, [3]=vx_body, [4]=vy_body, [5]=omega,`
    /// `[6]=heave_m, [7]=pitch_rad, [8]=roll_rad, [9]=slip_ratio, [10]=mu_eff,`
    /// `[11..15]=fz_fl..fz_rr, [15..19]=mu_fl..mu_rr, [19]=split_mu_yaw_nm,`
    /// `[20]=contact_count, [21]=max_force_n, [22]=has_cp, [23]=cp_x, [24]=cp_y,`
    /// `[25]=slip_impulse_ns, [26]=lie_log_norm, [27]=lie_power_w, [28]=lie_substeps, [29]=chart_code`
    pub fn step_fleet(
        &mut self,
        room_w: f64,
        room_d: f64,
        dt_s: f64,
        wet_floor: bool,
        body_inputs: &[f64],
    ) -> Vec<f64> {
        let dt = dt_s.clamp(1e-4, 0.05);
        let n = body_inputs.len() / BODY_INPUT_STRIDE;
        self.bodies_scratch.clear();
        self.out_scratch.clear();
        self.drive_scratch.clear();
        if n == 0 {
            return Vec::new();
        }

        // Per-body transient caches kept stack-light via small vectors
        let mut corners = Vec::with_capacity(n);

        // Phase 1: 4-corner Split-Mu traction & load transfer -> free world velocities
        for i in 0..n {
            let b = &body_inputs[i * BODY_INPUT_STRIDE..(i + 1) * BODY_INPUT_STRIDE];
            let id = b[0].max(0.0) as u32;
            let x = b[1];
            let y = b[2];
            let yaw = b[3];
            let vx_prev = b[4];
            let vy_prev = b[5];
            let omega_prev = b[6];
            let half_len = b[7].max(0.16);
            let half_wid = b[8].max(0.14);
            let mass_kg = b[9].max(1e-6);
            let inertia_zz = b[10].max(1e-6);
            let wheelbase = b[11].max(0.24);
            let track_w = b[12].max(0.22);
            let cg_h = b[13].clamp(0.12, 1.1);
            let gx = b[14];
            let gy = b[15];
            let gyaw = b[16];
            let cmd_vx = b[17];
            let cmd_vy = b[18];
            let cmd_omega = b[19];
            let max_accel = b[20].max(0.0);

            let (vx_free, vy_free, omega_free, c_state) = step_4corner_split_mu(
                x, y, yaw, vx_prev, vy_prev, omega_prev, cmd_vx, cmd_vy, cmd_omega, mass_kg,
                inertia_zz, wheelbase, track_w, cg_h, max_accel, wet_floor, dt,
            );

            let (sy, cy) = yaw.sin_cos();
            let wx = cy * vx_free - sy * vy_free;
            let wy = sy * vx_free + cy * vy_free;

            self.bodies_scratch.push(ObbBody {
                id,
                x,
                y,
                yaw,
                vx: wx,
                vy: wy,
                omega: omega_free,
                inv_mass: 1.0 / mass_kg,
                inv_inertia: 1.0 / inertia_zz,
                half_len,
                half_wid,
            });
            corners.push((c_state, vx_prev, vy_prev, gx, gy, gyaw));
        }

        // Phase 2: MuJoCo-grade coupled Delassus OBB-OBB / OBB-AABB / OBB-Wall PGS solve
        let reports = self.solver.solve(
            &mut self.bodies_scratch,
            &self.obstacles,
            room_w,
            room_d,
            dt,
        );

        // Phase 3: Advance each robot with genuine frob-lie SE(3) Cayley integration & suspension
        for i in 0..n {
            let obb = &self.bodies_scratch[i];
            let rep = &reports[i];
            let (c_state, vx_prev, vy_prev, gx, gy, gyaw) = corners[i];

            let (sy, cy) = obb.yaw.sin_cos();
            let vx_post = cy * obb.vx + sy * obb.vy;
            let vy_post = -sy * obb.vx + cy * obb.vy;
            let omega_post = obb.omega;

            // Current pose after any Baumgarte / contact constraint offset and goal pose on SE(3)
            let pose = se3_from_xyz_rpy(obb.x, obb.y, 0.0, 0.0, 0.0, obb.yaw);
            let goal_pose = se3_from_xyz_rpy(gx, gy, 0.0, 0.0, 0.0, gyaw);
            let (xi_err, pos_err, rot_err, chart_code) = se3_error_and_log(pose, goal_pose);
            let log_norm = (xi_err.linear.x * xi_err.linear.x
                + xi_err.linear.y * xi_err.linear.y
                + xi_err.linear.z * xi_err.linear.z
                + xi_err.angular.x * xi_err.angular.x
                + xi_err.angular.y * xi_err.angular.y
                + xi_err.angular.z * xi_err.angular.z)
                .sqrt();
            let _ = (pos_err, rot_err);

            let twist_cmd = twist(
                Vec3::new(0.0, 0.0, omega_post),
                Vec3::new(vx_post, vy_post, 0.0),
            );
            let (next_pose, substeps, _omega_h, _admitted) =
                integrate_cayley_bounded(pose, twist_cmd, dt);
            let t_out = next_pose.translation();
            let (_r, _p, next_yaw) = quat_to_rpy(*next_pose.rotation().as_quat());

            // Exact SE(3) co-algebraic wrench power P = <Wrench, Twist>
            let ax_act = (vx_post - vx_prev) / dt;
            let ay_act = ((vy_post - vy_prev) / dt) + vx_post * omega_post;
            let power_w = compute_lie_power_w(
                twist_cmd,
                [0.0, 0.0, c_state.drive_yaw_nm],
                [c_state.traction_fx_n, c_state.traction_fy_n, 0.0],
            );
            self.drive_scratch.extend_from_slice(&[
                c_state.traction_fx_n,
                c_state.traction_fy_n,
                c_state.drive_yaw_nm,
                c_state.motor_force_limit_n,
                c_state.motor_yaw_limit_nm,
            ]);

            // Step 3D suspension heave/pitch/roll ODE
            let susp = self.suspensions.entry(obb.id).or_default();
            let speed = (vx_post * vx_post + vy_post * vy_post).sqrt();
            step_suspension(
                susp,
                ax_act,
                ay_act,
                rep.max_force_n,
                speed,
                c_state.slip_ratio,
                dt,
            );

            // Slight safety margin inside perimeter walls
            let safe_x = t_out
                .x
                .clamp(obb.half_wid + 0.08, room_w - obb.half_wid - 0.08);
            let safe_y = t_out
                .y
                .clamp(obb.half_wid + 0.08, room_d - obb.half_wid - 0.08);

            self.out_scratch.extend_from_slice(&[
                safe_x,
                safe_y,
                next_yaw,
                vx_post,
                vy_post,
                omega_post,
                susp.heave_m,
                susp.pitch_rad,
                susp.roll_rad,
                c_state.slip_ratio,
                c_state.mu_eff,
                c_state.fl_n,
                c_state.fr_n,
                c_state.rl_n,
                c_state.rr_n,
                c_state.fl_mu,
                c_state.fr_mu,
                c_state.rl_mu,
                c_state.rr_mu,
                c_state.split_mu_yaw_nm,
                f64::from(rep.contact_count),
                rep.max_force_n,
                if rep.has_contact_point { 1.0 } else { 0.0 },
                rep.contact_x_m,
                rep.contact_y_m,
                rep.slip_impulse_ns,
                log_norm,
                power_w,
                f64::from(substeps),
                f64::from(chart_code),
            ]);
        }

        self.out_scratch.clone()
    }
}

/// Zero-alloc WASM wrapper around `BadasEdgeHyperKernel` (single-pass RGBA -> T=16 arena -> K=6 rollouts).
#[cfg_attr(target_arch = "wasm32", wasm_bindgen)]
pub struct WasmBadasKernel {
    inner: BadasEdgeHyperKernel,
    out_scratch: Vec<f64>,
}

impl Default for WasmBadasKernel {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen)]
impl WasmBadasKernel {
    #[cfg_attr(target_arch = "wasm32", wasm_bindgen(constructor))]
    #[must_use]
    pub fn new() -> Self {
        Self {
            inner: BadasEdgeHyperKernel::new(),
            out_scratch: Vec::with_capacity(8 + GRID_CELLS + K_MODES * (8 + HORIZON_STEPS * 2)),
        }
    }

    pub fn reset(&mut self) {
        self.inner.reset();
    }

    /// Infer BADAS-3.0 risk, `(a, kappa)` stopping trajectory fan, `KA-266` lawfulness,
    /// and 16x16 patch heatmap directly from raw camera pixels (`RGBA` or `RGB`).
    #[allow(clippy::too_many_arguments)]
    pub fn infer_rgba(
        &mut self,
        pixels: &[u8],
        channels: usize,
        width: usize,
        height: usize,
        frame_seq: u32,
        ego_speed_mps: f64,
        mu_est: f64,
        wheelbase_m: f64,
        max_steer_rad: f64,
    ) -> Vec<f64> {
        let out = self.inner.infer(
            CameraFrame {
                pixels,
                channels,
                width,
                height,
                frame_seq: u64::from(frame_seq),
            },
            ego_speed_mps,
            mu_est,
            wheelbase_m,
            max_steer_rad,
        );
        self.out_scratch.clear();
        self.out_scratch.extend_from_slice(&[
            out.collision_risk,
            out.risk_logit,
            out.steering_rad,
            out.accel_mps2,
            out.speed_mps,
            out.window_fill as f64,
            out.latent_norm,
            out.latent_delta,
        ]);
        self.out_scratch.extend_from_slice(&out.patch_risk_16x16);
        for mode in &out.modes {
            self.out_scratch.extend_from_slice(&[
                mode.id as f64,
                mode.accel_mps2,
                mode.kappa_inv_m,
                mode.steer_rad,
                mode.risk,
                mode.prob,
                if mode.chosen { 1.0 } else { 0.0 },
                if mode.ka266_lawful { 1.0 } else { 0.0 },
            ]);
            for pt in &mode.points {
                self.out_scratch.push(pt[0]);
                self.out_scratch.push(pt[1]);
            }
        }
        self.out_scratch.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vehicle_dyn::surface_friction_at;

    #[test]
    fn drive_effort_respects_motor_limit_and_reports_applied_wrench() {
        let mut physics = WasmKitchenPhysics::new();
        let dt = 1.0 / 120.0;
        let mass = 36.0;
        let mut body = [
            1.0, 7.2, 8.65, 0.0, 0.0, 0.0, 0.0, 0.45, 0.25, mass, 5.0, 0.6, 0.45, 0.24, 8.0, 8.65,
            0.0, 0.72, 0.0, 0.0, 0.0,
        ];
        for (limit, wet) in [
            (0.0, false),
            (0.5, false),
            (1.4, false),
            (8.0, false),
            (8.0, true),
        ] {
            body[20] = limit;
            let state = physics.step_fleet(18.0, 20.0, dt, wet, &body);
            let drive = physics.last_drive_effort();
            let available_accel = state[10] * 9.80665;
            let applied = limit.min(available_accel);
            assert_eq!(state.len(), BODY_OUTPUT_STRIDE);
            assert_eq!(drive.len(), DRIVE_OUTPUT_STRIDE);
            assert!((state[3] / dt - applied).abs() < 1e-9);
            assert!((drive[0] - mass * applied).abs() < 1e-8);
            assert_eq!(drive[1], 0.0);
            assert_eq!(drive[2], 0.0);
            assert!((drive[3] - mass * limit).abs() < 1e-9);
            assert!((state[27] - drive[0] * state[3]).abs() < 1e-8);
            assert_eq!(state[9] > 1e-6, limit > available_accel);
        }
        body[20] = 0.5;
        body[4] = 0.035;
        body[17] = 0.0;
        let braking = physics.step_fleet(18.0, 20.0, dt, false, &body);
        assert!((braking[3] - (0.035 - 0.5 * dt)).abs() < 1e-10);
        assert!(braking[27] < 0.0);
        body[4] = 0.0;
        body[19] = 4.0;
        let turning = physics.step_fleet(18.0, 20.0, dt, false, &body);
        let drive = physics.last_drive_effort();
        assert!((drive[2] - 0.5 * mass * 0.3).abs() < 1e-9);
        assert!((turning[5] * 5.0 / dt - drive[2]).abs() < 1e-9);
        physics.clear_state();
        assert!(physics.last_drive_effort().is_empty());
    }

    #[test]
    fn catalog_mass_and_inertia_determine_load_and_yaw_response() {
        let mut physics = WasmKitchenPhysics::new();
        let dt = 1.0 / 120.0;
        let accel = 1.4;
        for (mass, inertia) in [(12.5, 2.455), (14.0, 0.951), (33.341, 0.473), (63.0, 1.175)] {
            let body = [
                1.0, 7.2, 8.65, 0.0, 0.0, 0.0, 0.0, 0.45, 0.25, mass, inertia, 0.6, 0.45, 0.24,
                8.0, 8.65, 0.0, 0.72, 0.0, 4.0, accel,
            ];
            let state = physics.step_fleet(18.0, 20.0, dt, false, &body);
            let drive = physics.last_drive_effort();
            let weight = state[11..15].iter().sum::<f64>();
            assert!((weight - mass * 9.80665).abs() < 1e-8);
            assert!((drive[0] - mass * accel).abs() < 1e-8);
            assert!((drive[3] - mass * accel).abs() < 1e-8);
            assert!(drive[2] > 0.0);
            assert!((state[5] * inertia / dt - drive[2]).abs() < 1e-8);
        }
    }

    #[test]
    fn peers_contact_the_convex_outline_instead_of_its_empty_corner() {
        let mut physics = WasmKitchenPhysics::new();
        let mut bodies = Vec::new();
        let mut outlines = Vec::new();
        for (id, xy) in [(1.0, 5.0), (2.0, 6.2)] {
            bodies.extend_from_slice(&[
                id, xy, xy, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 36.0, 5.0, 0.6, 0.45, 0.24, xy, xy, 0.0,
                0.0, 0.0, 0.0, 1.4,
            ]);
            outlines.extend_from_slice(&[id, 4.0, 1.0, 0.0, 0.0, 1.0, -1.0, 0.0, 0.0, -1.0]);
        }
        let dt = 1.0 / 120.0;
        let broad = physics.step_fleet(18.0, 20.0, dt, false, &bodies);
        assert!(broad[21] > 0.0 && broad[BODY_OUTPUT_STRIDE + 21] > 0.0);
        physics.clear_state();
        physics.set_peer_footprints(&outlines);
        let clear = physics.step_fleet(18.0, 20.0, dt, false, &bodies);
        assert_eq!(clear[21], 0.0);
        assert_eq!(clear[BODY_OUTPUT_STRIDE + 21], 0.0);
        bodies[BODY_INPUT_STRIDE + 1] = 5.8;
        bodies[BODY_INPUT_STRIDE + 2] = 5.8;
        let impact = physics.step_fleet(18.0, 20.0, dt, false, &bodies);
        assert!(impact[21] > 0.0);
        assert_eq!(impact[21], impact[BODY_OUTPUT_STRIDE + 21]);
        assert!((impact[3] + impact[BODY_OUTPUT_STRIDE + 3]).abs() < 1e-10);
        assert!((impact[4] + impact[BODY_OUTPUT_STRIDE + 4]).abs() < 1e-10);
    }

    #[test]
    fn two_point_contact_projects_only_the_remaining_penetration() {
        let first = ObbBody {
            id: 1,
            x: 4.0,
            y: 3.0,
            yaw: 0.0,
            vx: 0.0,
            vy: 0.0,
            omega: 0.0,
            inv_mass: 0.05,
            inv_inertia: 0.2,
            half_len: 0.5,
            half_wid: 0.35,
        };
        let mut pair = [
            first,
            ObbBody {
                id: 2,
                x: 4.962,
                ..first
            },
        ];
        let initial_center = (pair[0].x + pair[1].x) * 0.5;
        let reports = DelassusContactSolver::new().solve(&mut pair, &[], 12.0, 12.0, 1.0 / 120.0);
        assert_eq!(reports[0].contact_count, 2);
        assert_eq!(reports[1].contact_count, 2);
        let remaining = 1.0 - (pair[1].x - pair[0].x);
        assert!((0.0..0.001).contains(&remaining), "{remaining}");
        assert!(((pair[0].x + pair[1].x) * 0.5 - initial_center).abs() < 1e-10);
    }

    #[test]
    fn raised_fixture_contacts_only_bodies_that_reach_it() {
        let fixture = [1.0, 3.0, 1.0, 4.0, 6.0, 0.78];
        let mut physics = WasmKitchenPhysics::new();
        physics.set_obstacles(&fixture);
        let mut inputs = Vec::new();
        for (id, y) in [(1.0, 2.0), (2.0, 4.0)] {
            inputs.extend_from_slice(&[
                id, 2.62, y, 0.0, 0.5, 0.0, 0.0, 0.40, 0.24, 50.0, 8.0, 0.5, 0.4, 0.3, 5.0, y, 0.0,
                0.5, 0.0, 0.0, 2.0,
            ]);
        }
        for (heights, expected) in [([0.35, 1.73], [false, true]), ([1.73, 0.35], [true, false])] {
            physics.set_contact_heights(&heights, &[0.53]);
            let out = physics.step_fleet(8.0, 8.0, 1.0 / 60.0, false, &inputs);
            for (body, hit) in out.as_chunks::<BODY_OUTPUT_STRIDE>().0.iter().zip(expected) {
                assert_eq!(body[20] > 0.0, hit);
                assert_eq!(body[21] > 0.0, hit);
            }
        }
        // The legacy planar upload replaces the fixture and invalidates prior clearances.
        physics.set_obstacles(&fixture);
        let out = physics.step_fleet(8.0, 8.0, 1.0 / 60.0, false, &inputs);
        assert!(
            out.as_chunks::<BODY_OUTPUT_STRIDE>()
                .0
                .iter()
                .all(|body| body[21] > 0.0)
        );
    }

    #[test]
    fn delassus_two_obbs_never_pass_through_each_other() {
        let mut phys = WasmKitchenPhysics::new();
        // Two 120 kg OBB tugs heading directly toward each other along x at 1.4 m/s
        let mut a = [
            1.0, 5.0, 10.0, 0.0, 1.4, 0.0, 0.0, 0.55, 0.34, 120.0, 22.0, 0.72, 0.58, 0.42, 9.0,
            10.0, 0.0, 1.4, 0.0, 0.0, 2.5,
        ];
        let mut b = [
            2.0,
            6.25,
            10.0,
            std::f64::consts::PI,
            1.4,
            0.0,
            0.0,
            0.55,
            0.34,
            120.0,
            22.0,
            0.72,
            0.58,
            0.42,
            2.0,
            10.0,
            std::f64::consts::PI,
            1.4,
            0.0,
            0.0,
            2.5,
        ];
        for _step in 0..90 {
            let mut input = Vec::with_capacity(BODY_INPUT_STRIDE * 2);
            input.extend_from_slice(&a);
            input.extend_from_slice(&b);
            let out = phys.step_fleet(18.0, 20.0, 1.0 / 60.0, false, &input);
            a[1] = out[0];
            a[2] = out[1];
            a[3] = out[2];
            a[4] = out[3];
            a[5] = out[4];
            a[6] = out[5];
            let o2 = &out[BODY_OUTPUT_STRIDE..];
            b[1] = o2[0];
            b[2] = o2[1];
            b[3] = o2[2];
            b[4] = o2[3];
            b[5] = o2[4];
            b[6] = o2[5];
        }
        // Center separation must remain >= 2 * half_len - small solimp compliance margin
        let dist = ((b[1] - a[1]).powi(2) + (b[2] - a[2]).powi(2)).sqrt();
        assert!(
            dist >= 1.02 && a[1] < b[1],
            "robots must collide cleanly and never tunnel past each other: dist={dist:.3}, ax={:.3}, bx={:.3}",
            a[1],
            b[1]
        );
    }

    #[test]
    fn delassus_simultaneous_three_body_squeeze_settles() {
        let mut solver = DelassusContactSolver::new();
        let mut bodies = vec![
            ObbBody {
                id: 1,
                x: 8.0,
                y: 10.0,
                yaw: 0.0,
                vx: 0.9,
                vy: 0.0,
                omega: 0.0,
                inv_mass: 1.0 / 80.0,
                inv_inertia: 1.0 / 12.0,
                half_len: 0.45,
                half_wid: 0.30,
            },
            ObbBody {
                id: 2,
                x: 8.89,
                y: 10.0,
                yaw: 0.0,
                vx: 0.0,
                vy: 0.0,
                omega: 0.0,
                inv_mass: 1.0 / 80.0,
                inv_inertia: 1.0 / 12.0,
                half_len: 0.45,
                half_wid: 0.30,
            },
            ObbBody {
                id: 3,
                x: 9.78,
                y: 10.0,
                yaw: 0.0,
                vx: -0.9,
                vy: 0.0,
                omega: 0.0,
                inv_mass: 1.0 / 80.0,
                inv_inertia: 1.0 / 12.0,
                half_len: 0.45,
                half_wid: 0.30,
            },
        ];
        let rep = solver.solve(&mut bodies, &[], 18.0, 20.0, 1.0 / 60.0);
        assert!(
            rep[1].contact_count >= 2,
            "middle body must couple both outer contacts"
        );
        assert!(bodies[0].vx <= 0.05 && bodies[2].vx >= -0.05);
    }

    #[test]
    fn split_mu_puddle_creates_real_yaw_torque_and_slip() {
        // Place robot straddling right edge of grease puddle at x=8.05, y=8.5, yaw=pi/2 (+y):
        // Left wheels (+x local -> wait: yaw=pi/2 means +y forward, -x left! Wait: cy=0, sy=1 =>
        // wx = x - ly, wy = y + lx! So left corners (ly > 0) sit at x = 8.05 - 0.30 = 7.75 (inside grease puddle core!),
        // while right corners (ly < 0) sit at x = 8.05 + 0.30 = 8.35 -> wait let's check both mu values!)
        let (mu_l, _) = surface_friction_at(7.70, 8.50, true);
        let (mu_r, _) = surface_friction_at(8.75, 8.50, true);
        assert!(
            mu_l < 0.25,
            "left corner must be inside grease spill: {mu_l}"
        );
        assert!(mu_r > 0.70, "right corner must be on dry tile: {mu_r}");

        let (_vx, _vy, omega, state) = step_4corner_split_mu(
            8.22,
            8.50,
            std::f64::consts::FRAC_PI_2,
            0.2,
            0.0,
            0.0,
            1.6,
            0.0,
            0.0,
            140.0,
            24.0,
            0.85,
            1.05,
            0.45,
            3.5,
            true,
            0.05,
        );
        assert!(
            state.fl_mu < state.fr_mu,
            "must resolve distinct left vs right mu"
        );
        assert!(
            state.split_mu_yaw_nm > 1.0,
            "right dry side pushing harder produces positive CCW yaw torque: {}",
            state.split_mu_yaw_nm
        );
        assert!(omega > 0.0, "split-mu torque induces measurable yaw drift");
    }

    #[test]
    fn frob_lie_4chart_and_cayley_subdivision_hold() {
        let p = se3_from_xyz_rpy(4.0, 5.0, 0.0, 0.0, 0.0, 0.0);
        let g_near_pi = se3_from_xyz_rpy(6.0, 5.0, 0.0, 0.0, 0.0, std::f64::consts::PI - 0.02);
        let (_xi0, pos0, rot0, _c0) = se3_error_and_log(p, g_near_pi);
        assert!(pos0 > 1.9 && rot0 > 3.0);

        let g_pi = se3_from_xyz_rpy(6.0, 5.0, 0.0, 0.0, 0.0, std::f64::consts::PI);
        let (xi, pos_err, _rot_err, chart_code) = se3_error_and_log(p, g_pi);
        assert!(pos_err > 1.9);
        assert_eq!(
            chart_code, 3,
            "exact half-turn about Z must select HalfTurnZ chart"
        );
        assert!(xi.angular.z.is_finite());

        // Large angular velocity triggering FROB-REF-212 automatic binary64 subdivision
        let big_w = twist(Vec3::new(0.0, 0.0, 12.0), Vec3::new(0.8, 0.0, 0.0));
        let (next, substeps, _wh, admitted) = integrate_cayley_bounded(p, big_w, 0.05);
        assert!(admitted);
        assert!(
            substeps >= 2,
            "must trigger automatic FROB-REF-212 subdivision: substeps={substeps}"
        );
        assert!(next.translation().x.is_finite());
    }

    #[test]
    fn badas_hyper_kernel_ring_rollouts_and_hazard_reaction() {
        let mut wm = WasmBadasKernel::new();
        let w = 64;
        let h = 64;
        let mut rgba = vec![48_u8; w * h * 4];
        // Stamp bright safety orange hazard barrier directly in center-forward FOV band
        for y in 26..48 {
            for x in 18..42 {
                let idx = (y * w + x) * 4;
                rgba[idx] = 245;
                rgba[idx + 1] = 110;
                rgba[idx + 2] = 25;
                rgba[idx + 3] = 255;
            }
        }
        let mut out = Vec::new();
        for seq in 1..=16_u32 {
            out = wm.infer_rgba(&rgba, 4, w, h, seq, 1.15, 0.72, 0.72, 0.45);
        }
        assert_eq!(
            out.len(),
            8 + GRID_CELLS + K_MODES * (8 + HORIZON_STEPS * 2)
        );
        let risk = out[0];
        let steer = out[2];
        let window_fill = out[5];
        assert!(
            (window_fill - 16.0).abs() < 1e-6,
            "T=16 window should fill: {window_fill}"
        );
        assert!(
            risk > 0.25,
            "obstacle in forward visual field must raise collision_risk: {risk}"
        );
        assert!(
            steer.abs() <= 0.46,
            "KA-266 must bound steering within max_steer: {steer}"
        );
    }
}
