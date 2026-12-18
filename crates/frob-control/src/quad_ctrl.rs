//! Quadruped 12-DoF symmetric stance/swing PD controller (`RCB-07C`).

use frob_core::m1_contracts::{Proposed, TorqueCmd};

use crate::synth::{PdGains, propose_pd_torques};

/// 12-DoF `D_2`-symmetric quadruped stance controller.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct QuadrupedStanceController {
    pub leg_gains: [PdGains; 3],
}

impl QuadrupedStanceController {
    #[must_use]
    pub const fn new(hip: PdGains, thigh: PdGains, calf: PdGains) -> Self {
        Self {
            leg_gains: [hip, thigh, calf],
        }
    }

    #[must_use]
    pub fn propose_stance(
        &self,
        q: &[f64; 12],
        qd: &[f64; 12],
        q_ref: &[f64; 12],
        tick: u64,
    ) -> Proposed<TorqueCmd> {
        let mut gains = [self.leg_gains[0]; 12];
        for leg in 0..4 {
            gains[leg * 3] = self.leg_gains[0];
            gains[leg * 3 + 1] = self.leg_gains[1];
            gains[leg * 3 + 2] = self.leg_gains[2];
        }
        propose_pd_torques(q, qd, q_ref, &[0.0; 12], &[0.0; 12], &gains, tick)
    }
}
