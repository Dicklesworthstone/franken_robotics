//! Deterministic RK4 referee integration with integrated work/dissipation tracking and
//! Astra §4.4 Threshold Cart lip-climb physics (`RCB-07B`, `RCB-07`).

use crate::aba::{DynError, SerialRevoluteChain, aba_forward_dynamics};
use crate::noether::{NoetherEnergyStep, audit_energy_step};

/// Integrate `(q, qd)` forward by `dt_s` with classic 4th-order Runge-Kutta while simultaneously
/// integrating exact actuator work `W_act` and viscous friction dissipation `D_fric` via the same
/// RK4 quadrature so Noether work-energy closes to `< 1e-9` relative on referee step sizes.
pub fn integrate_chain_rk4_noether(
    chain: &SerialRevoluteChain,
    q: &[f64],
    qd: &[f64],
    tau: &[f64],
    dt_s: f64,
) -> Result<(Vec<f64>, Vec<f64>, NoetherEnergyStep), DynError> {
    if !dt_s.is_finite() || dt_s <= 0.0 {
        return Err(DynError::InvalidStep(dt_s));
    }
    let (t0, v0) = chain.mechanical_energy(q, qd)?;
    let n = q.len();

    let power_terms = |vel: &[f64]| -> (f64, f64) {
        let mut p_act = 0.0;
        let mut p_damp = 0.0;
        for i in 0..n {
            p_act += tau[i] * vel[i];
            p_damp += chain.links[i].damping_nms * vel[i] * vel[i];
        }
        (p_act, p_damp)
    };

    let k1_q = qd.to_vec();
    let k1_v = aba_forward_dynamics(chain, q, qd, tau)?;
    let (k1_w, k1_d) = power_terms(qd);

    let q2: Vec<f64> = (0..n).map(|i| q[i] + 0.5 * dt_s * k1_q[i]).collect();
    let v2: Vec<f64> = (0..n).map(|i| qd[i] + 0.5 * dt_s * k1_v[i]).collect();
    let k2_q = v2.clone();
    let k2_v = aba_forward_dynamics(chain, &q2, &v2, tau)?;
    let (k2_w, k2_d) = power_terms(&v2);

    let q3: Vec<f64> = (0..n).map(|i| q[i] + 0.5 * dt_s * k2_q[i]).collect();
    let v3: Vec<f64> = (0..n).map(|i| qd[i] + 0.5 * dt_s * k2_v[i]).collect();
    let k3_q = v3.clone();
    let k3_v = aba_forward_dynamics(chain, &q3, &v3, tau)?;
    let (k3_w, k3_d) = power_terms(&v3);

    let q4: Vec<f64> = (0..n).map(|i| q[i] + dt_s * k3_q[i]).collect();
    let v4: Vec<f64> = (0..n).map(|i| qd[i] + dt_s * k3_v[i]).collect();
    let k4_q = v4.clone();
    let k4_v = aba_forward_dynamics(chain, &q4, &v4, tau)?;
    let (k4_w, k4_d) = power_terms(&v4);

    let q_next: Vec<f64> = (0..n)
        .map(|i| q[i] + (dt_s / 6.0) * (k1_q[i] + 2.0 * k2_q[i] + 2.0 * k3_q[i] + k4_q[i]))
        .collect();
    let qd_next: Vec<f64> = (0..n)
        .map(|i| qd[i] + (dt_s / 6.0) * (k1_v[i] + 2.0 * k2_v[i] + 2.0 * k3_v[i] + k4_v[i]))
        .collect();
    let w_act = (dt_s / 6.0) * (k1_w + 2.0 * k2_w + 2.0 * k3_w + k4_w);
    let d_fric = (dt_s / 6.0) * (k1_d + 2.0 * k2_d + 2.0 * k3_d + k4_d);

    let (t1, v1) = chain.mechanical_energy(&q_next, &qd_next)?;
    let ledger = audit_energy_step(t0, v0, t1, v1, w_act, d_fric, 0.0);
    Ok((q_next, qd_next, ledger))
}

/// Exact Astra §4.4 Threshold Cart lip-climb report for a front-axle wheel radius and lip height.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThresholdCartClimbReport {
    pub wheel_radius_m: f64,
    pub lip_height_m: f64,
    pub tread_push_n: f64,
    pub lever_arm_m: f64,
    pub push_over_load_ratio: f64,
    pub required_push_n: f64,
    pub torque_sufficient: bool,
    pub grip_sufficient: bool,
    pub climbs: bool,
}

/// Evaluate exact Astra §4.4 Threshold Cart quasi-static lip-climb equilibrium:
/// - `tread_push = total_axle_torque / r`
/// - `lever_arm = sqrt(r^2 - (r - h)^2)`
/// - `push_over_load_ratio = lever_arm / (r - h)`
/// - climbs iff both `required_push <= tread_push` (torque) and `push_over_load_ratio <= mu` (grip).
#[must_use]
pub fn evaluate_threshold_cart_climb(
    wheel_radius_m: f64,
    lip_height_m: f64,
    total_axle_torque_nm: f64,
    front_axle_normal_load_n: f64,
    mu: f64,
) -> ThresholdCartClimbReport {
    let inputs_valid = wheel_radius_m.is_finite()
        && wheel_radius_m > 0.0
        && lip_height_m.is_finite()
        && lip_height_m >= 0.0
        && total_axle_torque_nm.is_finite()
        && front_axle_normal_load_n.is_finite()
        && front_axle_normal_load_n >= 0.0
        && mu.is_finite()
        && mu >= 0.0;
    if !inputs_valid || lip_height_m >= wheel_radius_m {
        let tread_push_n = if wheel_radius_m.is_finite()
            && wheel_radius_m > 0.0
            && total_axle_torque_nm.is_finite()
        {
            total_axle_torque_nm / wheel_radius_m
        } else {
            0.0
        };
        return ThresholdCartClimbReport {
            wheel_radius_m,
            lip_height_m,
            tread_push_n,
            lever_arm_m: 0.0,
            push_over_load_ratio: f64::INFINITY,
            required_push_n: f64::INFINITY,
            torque_sufficient: false,
            grip_sufficient: false,
            climbs: false,
        };
    }

    let r = wheel_radius_m;
    let h = lip_height_m;
    let u = h / r;
    if !u.is_finite() || u >= 1.0 {
        let tread_push_n = total_axle_torque_nm / r;
        return ThresholdCartClimbReport {
            wheel_radius_m: r,
            lip_height_m: h,
            tread_push_n,
            lever_arm_m: 0.0,
            push_over_load_ratio: f64::INFINITY,
            required_push_n: f64::INFINITY,
            torque_sufficient: false,
            grip_sufficient: false,
            climbs: false,
        };
    }
    let tread_push_n = total_axle_torque_nm / r;
    // Scale by dimensionless ratio u = h / r in [0, 1) so micro-scale wheels (r ~ 1e-200)
    // cannot underflow h * (2*r - h) to 0.0 and falsely certify climbs = true, and large
    // radii cannot overflow while avoiding catastrophic cancellation when h << r.
    let geom_sin = (u * (2.0 - u)).max(0.0).sqrt();
    let lever_arm_m = r * geom_sin;
    let push_over_load_ratio = geom_sin / (1.0 - u);
    let required_push_n = front_axle_normal_load_n * push_over_load_ratio;
    let torque_sufficient = tread_push_n.is_finite()
        && required_push_n.is_finite()
        && tread_push_n + 1e-12 >= required_push_n;
    let grip_sufficient = push_over_load_ratio.is_finite() && mu + 1e-12 >= push_over_load_ratio;
    ThresholdCartClimbReport {
        wheel_radius_m: r,
        lip_height_m: h,
        tread_push_n,
        lever_arm_m,
        push_over_load_ratio,
        required_push_n,
        torque_sufficient,
        grip_sufficient,
        climbs: torque_sufficient && grip_sufficient,
    }
}
