//! Genuine `frob-lie` SE(3) error kinematics, bounded Cayley integration,
//! 4-corner Split-Mu Coulomb tire/foot traction with longitudinal/lateral load
//! transfer, and 3D chassis suspension dynamics (heave/pitch/roll).

use frob_lie::{
    LieAlgebra, LieError, LieGroup, Quat, RotationChart, Se3, Se3Ops, So3, Twist, Vec3, twist,
    wrench,
};

pub const STANDARD_GRAVITY_MPS2: f64 = 9.80665;
// Floor friction provenance (values unchanged; the web copy in web/src/kitchen/frankensim_physics.ts carries the same
// notes). Chang WR, Li KW, Huang YH, Filiaggi A, Courtney TK, Applied Ergonomics 35 (2004) 401-408
// (https://stacks.cdc.gov/view/cdc/217035): Brungraber Mark II slipmeters with Neolite pads on quarry tile in 10
// fast-food kitchens; mean COF 0.90-0.91 in dry areas, 0.71-0.79 in greasy areas, 0.28 (SD 0.21) at the wet sink.
// Verma SK et al., Occup Environ Med 68 (2011) 279-285 (doi:10.1136/oem.2010.056218): slipping fell 21% (95% CI 5-34%)
// per +0.1 of mean kitchen COF. A slipmeter COF is not tire or robot-sole friction.
/// Quarry tile; within Chang 2004's greasy-area range (0.71-0.79), below its dry-area means.
pub const DRY_QUARRY_MU: f64 = 0.78;
/// Below every greasy-area mean in Chang 2004 (lowest 0.71); supported only as a sink or water-wet value.
pub const GREASE_CORE_MU: f64 = 0.14;
/// Within one SD of Chang 2004's wet sink mean (0.28, SD 0.21).
pub const DISH_WET_MU: f64 = 0.24;
/// Assumed: no field measurement of frosted walk-in thresholds behind it.
pub const FREEZER_FROST_MU: f64 = 0.32;

#[derive(Clone, Copy, Debug, Default)]
pub struct CornerLoadState {
    pub fl_n: f64,
    pub fr_n: f64,
    pub rl_n: f64,
    pub rr_n: f64,
    pub fl_mu: f64,
    pub fr_mu: f64,
    pub rl_mu: f64,
    pub rr_mu: f64,
    pub mu_eff: f64,
    pub slip_ratio: f64,
    pub split_mu_yaw_nm: f64,
    pub traction_fx_n: f64,
    pub traction_fy_n: f64,
    pub drive_yaw_nm: f64,
    pub motor_force_limit_n: f64,
    pub motor_yaw_limit_nm: f64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SuspensionState {
    pub heave_m: f64,
    pub heave_vel: f64,
    pub pitch_rad: f64,
    pub pitch_vel: f64,
    pub roll_rad: f64,
    pub roll_vel: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct LieStepStats {
    pub pose: Se3,
    pub log_error_norm: f64,
    pub pos_error_m: f64,
    pub rot_error_rad: f64,
    pub cayley_omega_h: f64,
    pub cayley_substeps: u32,
    pub cayley_admitted: bool,
    pub power_w: f64,
    pub chart_code: u8,
}

#[inline]
#[must_use]
pub fn quat_from_rpy(roll: f64, pitch: f64, yaw: f64) -> Quat {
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

#[inline]
#[must_use]
pub fn quat_to_rpy(q: Quat) -> (f64, f64, f64) {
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

/// Construct an exact unit `Se3` pose on the `fs-ga` PGA manifold.
#[inline]
#[must_use]
pub fn se3_from_xyz_rpy(x: f64, y: f64, z: f64, roll: f64, pitch: f64, yaw: f64) -> Se3 {
    let q = quat_from_rpy(roll, pitch, yaw);
    let rot = So3::try_from_quat(q).unwrap_or_else(|_| So3::identity());
    Se3::from_parts_lie(rot, Vec3::new(x, y, z)).unwrap_or_else(|_| Se3::identity())
}

/// Left-invariant SE(3) tracking error `g_e = g^-1 g_des` and 4-chart `log(g_e)`.
#[must_use]
pub fn se3_error_and_log(pose: Se3, goal: Se3) -> (Twist, f64, f64, u8) {
    let g_e = match <Se3 as LieGroup>::inverse(pose)
        .and_then(|inv| <Se3 as LieGroup>::compose(inv, goal))
    {
        Ok(err) => err,
        Err(_) => Se3::identity(),
    };

    let (xi, chart_code) = match <Se3 as LieGroup>::log(g_e) {
        Ok(v) => (v, 0_u8),
        Err(LieError::ChartCut(cut)) => {
            let zero = Vec3::new(0.0, 0.0, 0.0);
            let v = cut
                .suggested_chart
                .log_pose(g_e)
                .unwrap_or_else(|_| twist(zero, zero));
            let code = match cut.suggested_chart {
                RotationChart::Identity => 0,
                RotationChart::HalfTurnX => 1,
                RotationChart::HalfTurnY => 2,
                RotationChart::HalfTurnZ => 3,
            };
            (v, code)
        }
        Err(_) => {
            let zero = Vec3::new(0.0, 0.0, 0.0);
            (twist(zero, zero), 0_u8)
        }
    };

    let dp = g_e.translation();
    let pos_err = (dp.x * dp.x + dp.y * dp.y + dp.z * dp.z).sqrt();
    let rot_err =
        (xi.angular.x * xi.angular.x + xi.angular.y * xi.angular.y + xi.angular.z * xi.angular.z)
            .sqrt();
    let log_norm = (xi.linear.x * xi.linear.x
        + xi.linear.y * xi.linear.y
        + xi.linear.z * xi.linear.z
        + xi.angular.x * xi.angular.x
        + xi.angular.y * xi.angular.y
        + xi.angular.z * xi.angular.z)
        .sqrt();
    (xi, pos_err.min(log_norm.max(pos_err)), rot_err, chart_code)
}

/// Integrate body twist using `<Se3 as LieGroup>::cay_step` with automatic `FROB-REF-212`
/// exact binary64 angular-step subdivision.
#[must_use]
pub fn integrate_cayley_bounded(pose: Se3, twist_cmd: Twist, dt_s: f64) -> (Se3, u32, f64, bool) {
    let w = twist_cmd.angular;
    let omega_h = (w.x * w.x + w.y * w.y + w.z * w.z).sqrt() * dt_s;
    match <Se3 as LieGroup>::cay_step(pose, twist_cmd, dt_s) {
        Ok(next) => (next, 1, omega_h, true),
        Err(LieError::CayleyBound(bound)) => {
            let mut cur = pose;
            let count = bound.substeps.clamp(2, 128);
            let sub_dt = dt_s / (count as f64);
            let mut ok = true;
            for _ in 0..count {
                match <Se3 as LieGroup>::cay_step(cur, twist_cmd, sub_dt) {
                    Ok(next) => cur = next,
                    Err(_) => {
                        ok = false;
                        break;
                    }
                }
            }
            (cur, count as u32, omega_h, ok)
        }
        Err(_) => (pose, 1, omega_h, false),
    }
}

#[inline]
#[must_use]
pub fn compute_lie_power_w(twist_cmd: Twist, tau: [f64; 3], force: [f64; 3]) -> f64 {
    let w = wrench(
        Vec3::new(tau[0], tau[1], tau[2]),
        Vec3::new(force[0], force[1], force[2]),
    );
    <Twist as LieAlgebra>::pair(twist_cmd, w).value()
}

/// Signed distance to an axis-aligned box `(min_x..max_x, min_y..max_y)` (negative inside).
#[inline]
fn aabb_signed_dist(x: f64, y: f64, min_x: f64, min_y: f64, max_x: f64, max_y: f64) -> f64 {
    let dx = (min_x - x).max(0.0).max(x - max_x);
    let dy = (min_y - y).max(0.0).max(y - max_y);
    if dx > 0.0 || dy > 0.0 {
        (dx * dx + dy * dy).sqrt()
    } else {
        let in_x = (x - min_x).min(max_x - x);
        let in_y = (y - min_y).min(max_y - y);
        -in_x.min(in_y)
    }
}

/// Evaluate real floor friction coefficient `mu(x, y)` across the commissary kitchen:
/// - Central grease/oil spill zone (`[6.55..8.15, 7.2..10.2]`, collar 0.45m) -> `0.14`
/// - Dishwashing wet apron (`[8.6..11.2, 15.2..18.4]`, collar 0.35m) -> `0.24`
/// - Freezer threshold frost strip (`[4.1..4.75, 5.2..8.2]`, collar 0.30m) -> `0.32`
/// - Dry quarry tile -> `0.78`
#[must_use]
pub fn surface_friction_at(x: f64, y: f64, wet_floor: bool) -> (f64, u8) {
    surface_friction_with_spill(x, y, wet_floor, [0.0, 0.0])
}

fn surface_friction_with_spill(
    x: f64,
    y: f64,
    wet_floor: bool,
    spill_offset: [f64; 2],
) -> (f64, u8) {
    let mut mu = DRY_QUARRY_MU;
    let mut zone = 0_u8;

    // Freezer frost condensation strip (always slightly damp/frosty even on dry mode)
    let d_frost = aabb_signed_dist(x, y, 4.10, 5.20, 4.75, 8.20);
    if d_frost < 0.30 {
        let t = ((0.30 - d_frost) / 0.45).clamp(0.0, 1.0);
        let m = DRY_QUARRY_MU + (FREEZER_FROST_MU - DRY_QUARRY_MU) * t;
        if m < mu {
            mu = m;
            zone = 3;
        }
    }

    if wet_floor {
        // Dish pit wet apron
        let d_dish = aabb_signed_dist(x, y, 8.60, 15.20, 11.20, 18.40);
        if d_dish < 0.35 {
            let t = ((0.35 - d_dish) / 0.55).clamp(0.0, 1.0);
            let m = DRY_QUARRY_MU + (DISH_WET_MU - DRY_QUARRY_MU) * t;
            if m < mu {
                mu = m;
                zone = 1;
            }
        }

        // Central spine grease spill around (7.35, 8.70)
        let d_grease = aabb_signed_dist(
            x - spill_offset[0],
            y - spill_offset[1],
            6.55,
            7.20,
            8.15,
            10.20,
        );
        if d_grease < 0.45 {
            let t = ((0.45 - d_grease) / 0.70).clamp(0.0, 1.0);
            // Smoothstep for authentic wet meniscus gradient
            let s = t * t * (3.0 - 2.0 * t);
            let m = DRY_QUARRY_MU + (GREASE_CORE_MU - DRY_QUARRY_MU) * s;
            if m < mu {
                mu = m;
                zone = 2;
            }
        }
    }

    (mu, zone)
}

/// Evaluate 4-corner normal load transfer `(Fz_FL, Fz_FR, Fz_RL, Fz_RR)`,
/// sample `surface_friction_at` at every wheel/foot corner in world frame,
/// enforce per-corner Coulomb friction cones + lateral cornering cap, and compute
/// real Split-Mu yaw disturbance torque `(Fx_R - Fx_L) * (track/2)`.
#[allow(clippy::too_many_arguments)]
pub fn step_4corner_split_mu(
    x: f64,
    y: f64,
    yaw: f64,
    vx_prev: f64,
    vy_prev: f64,
    omega_prev: f64,
    cmd_vx: f64,
    cmd_vy: f64,
    cmd_omega: f64,
    mass_kg: f64,
    inertia_zz: f64,
    wheelbase_m: f64,
    track_w_m: f64,
    cg_h_m: f64,
    max_accel_mps2: f64,
    wet_floor: bool,
    dt_s: f64,
) -> (f64, f64, f64, CornerLoadState) {
    step_4corner_with_spill(
        x,
        y,
        yaw,
        vx_prev,
        vy_prev,
        omega_prev,
        cmd_vx,
        cmd_vy,
        cmd_omega,
        mass_kg,
        inertia_zz,
        wheelbase_m,
        track_w_m,
        cg_h_m,
        max_accel_mps2,
        wet_floor,
        [0.0, 0.0],
        dt_s,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn step_4corner_with_spill(
    x: f64,
    y: f64,
    yaw: f64,
    vx_prev: f64,
    vy_prev: f64,
    omega_prev: f64,
    cmd_vx: f64,
    cmd_vy: f64,
    cmd_omega: f64,
    mass_kg: f64,
    inertia_zz: f64,
    wheelbase_m: f64,
    track_w_m: f64,
    cg_h_m: f64,
    max_accel_mps2: f64,
    wet_floor: bool,
    spill_offset: [f64; 2],
    dt_s: f64,
) -> (f64, f64, f64, CornerLoadState) {
    let dt = dt_s.max(1e-4);
    let mass = mass_kg.max(1e-6);
    let izz = inertia_zz.max(1e-6);
    let wb = wheelbase_m.max(0.24);
    let tr = track_w_m.max(0.22);
    let hl = 0.5 * wb;
    let hw = 0.5 * tr;

    let requested_ax = (cmd_vx - vx_prev) / dt;
    let requested_ay = (cmd_vy - vy_prev) / dt + vx_prev * omega_prev;
    let accel_limit = max_accel_mps2.max(0.0);
    let motor_scale = (accel_limit / requested_ax.hypot(requested_ay).max(f64::EPSILON)).min(1.0);
    let ax_req = requested_ax * motor_scale;
    let ay_req = requested_ay * motor_scale;

    // Static quarter weight + longitudinal / lateral load transfer
    let static_q = 0.25 * mass * STANDARD_GRAVITY_MPS2;
    let dfz_long = 0.5 * mass * ax_req * cg_h_m / wb;
    let dfz_lat = 0.5 * mass * ay_req * cg_h_m / tr;
    let min_fz = 0.06 * mass * STANDARD_GRAVITY_MPS2;

    let mut fl_n = (static_q - dfz_long - dfz_lat).max(min_fz);
    let mut fr_n = (static_q - dfz_long + dfz_lat).max(min_fz);
    let mut rl_n = (static_q + dfz_long - dfz_lat).max(min_fz);
    let mut rr_n = (static_q + dfz_long + dfz_lat).max(min_fz);
    let sum_fz = (fl_n + fr_n + rl_n + rr_n).max(1e-6);
    let renorm = (mass * STANDARD_GRAVITY_MPS2) / sum_fz;
    fl_n *= renorm;
    fr_n *= renorm;
    rl_n *= renorm;
    rr_n *= renorm;

    // Sample world contact friction at each corner (FL: +hl,+hw; FR: +hl,-hw; RL: -hl,+hw; RR: -hl,-hw)
    let (sy, cy) = yaw.sin_cos();
    let sample = |lx: f64, ly: f64| -> f64 {
        let wx = x + cy * lx - sy * ly;
        let wy = y + sy * lx + cy * ly;
        surface_friction_with_spill(wx, wy, wet_floor, spill_offset).0
    };
    let fl_mu = sample(hl, hw);
    let fr_mu = sample(hl, -hw);
    let rl_mu = sample(-hl, hw);
    let rr_mu = sample(-hl, -hw);

    let fmax_fl = fl_mu * fl_n;
    let fmax_fr = fr_mu * fr_n;
    let fmax_rl = rl_mu * rl_n;
    let fmax_rr = rr_mu * rr_n;
    let total_fmax = (fmax_fl + fmax_fr + fmax_rl + fmax_rr).max(1.0);
    let mu_eff = total_fmax / (mass * STANDARD_GRAVITY_MPS2);

    // The same bounded motor effort drives load transfer and the tire contact solve.
    let motor_force_limit_n = mass * accel_limit;
    let fx_req = mass * ax_req;
    let fy_req = mass * ay_req;
    let f_req_mag = fx_req.hypot(fy_req);
    let sat_scale = if f_req_mag > total_fmax {
        total_fmax / f_req_mag
    } else {
        1.0
    };

    // Per-side longitudinal force split -> real Split-Mu yaw moment when one side hits grease/water
    let fx_desired_side = 0.5 * fx_req * sat_scale;
    let fmax_left = (fmax_fl + fmax_rl).max(1e-3);
    let fmax_right = (fmax_fr + fmax_rr).max(1e-3);
    let fx_left = fx_desired_side.clamp(-fmax_left, fmax_left);
    let fx_right = fx_desired_side.clamp(-fmax_right, fmax_right);
    let fx_actual = fx_left + fx_right;
    let fy_actual = fy_req * sat_scale;
    // Fraction of motor demand lost to contact saturation, including a single slipping side.
    let slip_ratio = if f_req_mag > 1e-3 {
        ((f_req_mag - fx_actual.hypot(fy_actual)) / f_req_mag).clamp(0.0, 1.0)
    } else {
        0.0
    };

    // Right side pushing forward harder than left side (+fx_right > +fx_left) creates counter-clockwise (+z) yaw moment!
    // Conversely braking hard (-fx_right < -fx_left) pulls nose toward high-mu right side (-z).
    let split_mu_yaw_nm = (fx_right - fx_left) * hw * 0.85;

    let vx_out = vx_prev + (fx_actual / mass) * dt;
    let mut vy_out = vy_prev + ((fy_actual / mass) - vx_prev * omega_prev) * dt;

    // Lateral velocity bleed / scrub when tires are sliding on low mu
    if sat_scale < 0.99 {
        let bleed = (1.0 - sat_scale).clamp(0.0, 0.75);
        vy_out += (vx_prev * omega_prev * 0.28 * bleed).clamp(-0.65, 0.65) * dt;
    } else {
        vy_out *= 1.0 - (6.0 * dt).min(0.65);
    }

    // Yaw tracking + split-mu yaw torque perturbation + Coulomb cornering ceiling
    let tau_z_max = (total_fmax * hl * 1.15).max(8.0);
    let motor_yaw_limit_nm = (motor_force_limit_n * hl).min(tau_z_max);
    let passive_yaw_nm = split_mu_yaw_nm.clamp(-tau_z_max, tau_z_max);
    let drive_yaw_nm = (izz * (cmd_omega - omega_prev) / dt)
        .clamp(-motor_yaw_limit_nm, motor_yaw_limit_nm)
        .clamp(-tau_z_max - passive_yaw_nm, tau_z_max - passive_yaw_nm);
    let mut omega_out = omega_prev + ((passive_yaw_nm + drive_yaw_nm) / izz) * dt;

    // Speed-coupled Coulomb lateral friction circle: |v * omega| <= mu_eff * g
    let a_lat_cap = mu_eff * STANDARD_GRAVITY_MPS2;
    let lat_a = (vx_out * omega_out).abs();
    if lat_a > a_lat_cap && lat_a > 1e-6 {
        let understeer = (a_lat_cap / lat_a).sqrt().max(0.45);
        omega_out *= understeer;
    }

    (
        vx_out,
        vy_out,
        omega_out,
        CornerLoadState {
            fl_n,
            fr_n,
            rl_n,
            rr_n,
            fl_mu,
            fr_mu,
            rl_mu,
            rr_mu,
            mu_eff,
            slip_ratio: slip_ratio.clamp(0.0, 1.0),
            split_mu_yaw_nm,
            traction_fx_n: fx_actual,
            traction_fy_n: fy_actual,
            drive_yaw_nm,
            motor_force_limit_n,
            motor_yaw_limit_nm,
        },
    )
}

/// Step 3D pitch / roll / heave Kelvin-Voigt chassis suspension ODE.
pub fn step_suspension(
    susp: &mut SuspensionState,
    ax_body: f64,
    ay_body: f64,
    contact_force_n: f64,
    speed_mps: f64,
    slip_ratio: f64,
    dt_s: f64,
) {
    let dt = dt_s.clamp(1e-4, 0.05);
    // Natural frequencies & damping ratios tuned for crisp visible response without oscillation
    let k_pitch = 42.0_f64;
    let c_pitch = 9.2_f64;
    let k_roll = 48.0_f64;
    let c_roll = 9.8_f64;
    let k_heave = 68.0_f64;
    let c_heave = 13.5_f64;

    // Acceleration squats rear / lifts nose (+pitch under +ax wait: in ENU/Blender right-handed,
    // +x forward, +y left, +z up: nose-up pitch is negative rotation about +y!).
    let target_pitch = (-ax_body / STANDARD_GRAVITY_MPS2 * 0.14).clamp(-0.11, 0.11);
    let target_roll = (-ay_body / STANDARD_GRAVITY_MPS2 * 0.13).clamp(-0.10, 0.10);
    let impact_bump = -(contact_force_n / 3500.0).min(0.018);
    let target_heave = impact_bump - 0.004 * (speed_mps * (0.2 + slip_ratio)).min(1.5);

    let ap = k_pitch * (target_pitch - susp.pitch_rad) - c_pitch * susp.pitch_vel;
    susp.pitch_vel += ap * dt;
    susp.pitch_rad = (susp.pitch_rad + susp.pitch_vel * dt).clamp(-0.14, 0.14);

    let ar = k_roll * (target_roll - susp.roll_rad) - c_roll * susp.roll_vel;
    susp.roll_vel += ar * dt;
    susp.roll_rad = (susp.roll_rad + susp.roll_vel * dt).clamp(-0.14, 0.14);

    let ah = k_heave * (target_heave - susp.heave_m) - c_heave * susp.heave_vel;
    susp.heave_vel += ah * dt;
    susp.heave_m = (susp.heave_m + susp.heave_vel * dt).clamp(-0.045, 0.045);
}
