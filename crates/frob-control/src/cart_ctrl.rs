//! Threshold Cart differential-drive controller emitting `Proposed<TorqueCmd>` (`RCB-07C`).

use frob_core::m1_contracts::{Proposed, TorqueCmd};

/// Deterministic two-wheel front-axle speed & torque controller for `cart-2wd`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThresholdCartController {
    pub kp_vel: f64,
    pub ff_torque_per_wheel_nm: f64,
}

impl ThresholdCartController {
    #[must_use]
    pub const fn new(kp_vel: f64, ff_torque_per_wheel_nm: f64) -> Self {
        Self {
            kp_vel,
            ff_torque_per_wheel_nm,
        }
    }

    #[must_use]
    pub fn propose_drive(
        &self,
        wheel_omega_lr: [f64; 2],
        target_omega_lr: [f64; 2],
        tick: u64,
    ) -> Proposed<TorqueCmd> {
        let tl =
            self.ff_torque_per_wheel_nm + self.kp_vel * (target_omega_lr[0] - wheel_omega_lr[0]);
        let tr =
            self.ff_torque_per_wheel_nm + self.kp_vel * (target_omega_lr[1] - wheel_omega_lr[1]);
        Proposed::new(TorqueCmd {
            torques_nm: vec![tl, tr],
            tick,
        })
    }
}
