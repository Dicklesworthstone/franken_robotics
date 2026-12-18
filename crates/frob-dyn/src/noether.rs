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
    let scale = (t_before_j.abs()
        + v_before_j.abs()
        + t_after_j.abs()
        + v_after_j.abs()
        + w_act_j.abs()
        + d_fric_j.abs()
        + d_impact_j.abs())
    .max(1.0);
    NoetherEnergyStep {
        delta_t_j,
        delta_v_j,
        w_act_j,
        d_fric_j,
        d_impact_j,
        residual_j,
        relative_residual: residual_j.abs() / scale,
    }
}
