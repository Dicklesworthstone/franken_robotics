//! Deterministic PD + feedforward controller synthesis emitting `Proposed<TorqueCmd>` (`RCB-07C`).

use frob_core::m1_contracts::{Proposed, TorqueCmd};

/// Per-joint PD gains.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PdGains {
    pub kp: f64,
    pub kd: f64,
}

/// Compute unshielded `Proposed<TorqueCmd>` from tracking error and feedforward torques.
#[must_use]
pub fn propose_pd_torques(
    q: &[f64],
    qd: &[f64],
    q_ref: &[f64],
    qd_ref: &[f64],
    tau_ff: &[f64],
    gains: &[PdGains],
    tick: u64,
) -> Proposed<TorqueCmd> {
    let n = q
        .len()
        .min(qd.len())
        .min(q_ref.len())
        .min(qd_ref.len())
        .min(tau_ff.len())
        .min(gains.len());
    let mut torques_nm = Vec::with_capacity(n);
    for i in 0..n {
        let tau = tau_ff[i] + gains[i].kp * (q_ref[i] - q[i]) + gains[i].kd * (qd_ref[i] - qd[i]);
        torques_nm.push(tau);
    }
    Proposed::new(TorqueCmd { torques_nm, tick })
}
