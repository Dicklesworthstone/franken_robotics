//! Discrete Noether Work-Energy Auditor (`RCB-07B`, §16).

/// Exact per-step Noether work-energy ledger in Joules:
/// `delta_t + delta_v - w_act + d_fric + d_impact == residual_j`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NoetherEnergyStep {
    pub delta_t_j: f64,
    pub delta_v_j: f64,
    pub w_act_j: f64,
    pub d_fric_j: f64,
    pub d_impact_j: f64,
    pub residual_j: f64,
    pub relative_residual: f64,
}

/// Compute the exact discrete Noether energy ledger across one step or trajectory interval.
#[must_use]
pub fn audit_energy_step(
    t_before_j: f64,
    v_before_j: f64,
    t_after_j: f64,
    v_after_j: f64,
    w_act_j: f64,
    d_fric_j: f64,
    d_impact_j: f64,
) -> NoetherEnergyStep {
    let delta_t_j = t_after_j - t_before_j;
    let delta_v_j = v_after_j - v_before_j;
    let residual_j = (delta_t_j + delta_v_j) - w_act_j + d_fric_j + d_impact_j;
    let terms = [
        t_before_j, v_before_j, t_after_j, v_after_j, w_act_j, d_fric_j, d_impact_j,
    ];
    let relative_residual = if !residual_j.is_finite() || terms.iter().any(|x| !x.is_finite()) {
        f64::NAN
    } else {
        let sum_abs: f64 = terms.iter().map(|x| x.abs()).sum();
        if sum_abs.is_finite() {
            residual_j.abs() / sum_abs.max(1.0)
        } else {
            // Avoid masking large finite energy violations as 0.0 when `sum_abs` overflows f64.
            let max_mag = terms
                .iter()
                .map(|x| x.abs())
                .fold(0.0_f64, f64::max)
                .max(1.0);
            let scaled_sum: f64 = terms.iter().map(|x| x.abs() / max_mag).sum();
            (residual_j.abs() / max_mag) / scaled_sum
        }
    };
    NoetherEnergyStep {
        delta_t_j,
        delta_v_j,
        w_act_j,
        d_fric_j,
        d_impact_j,
        residual_j,
        relative_residual,
    }
}
