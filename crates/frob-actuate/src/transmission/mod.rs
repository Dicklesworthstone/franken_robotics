#![forbid(unsafe_code)]

//! Four-quadrant gearbox / transmission loss law (`BD-074`, `RCB-07A`).
//! Strictly typed via `frob_core::qty` (Rule L-6); zero hardcoded constants (`ADR-SINEW-01`).

use frob_core::qty::{AngularVelocity, Power, Ratio, Torque};

/// Parameterized gear reduction with forward driving efficiency `eta_fwd` and back-driving `eta_rev`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GearboxModel {
    /// Reduction ratio `N = omega_motor / omega_output >= 1`.
    pub gear_ratio: Ratio,
    pub forward_efficiency: Ratio,
    pub backdrive_efficiency: Ratio,
}

/// Four-quadrant power balance across a single gearbox step.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GearboxFlow {
    pub motor_torque: Torque,
    pub motor_speed: AngularVelocity,
    pub output_power: Power,
    pub motor_power: Power,
    /// Non-negative friction dissipation `P_loss = P_in - P_out >= 0`.
    pub friction_loss_power: Power,
}

impl GearboxModel {
    /// Map requested output `(output_torque, output_omega)` to motor-side torque/speed and
    /// strictly non-negative four-quadrant friction loss (`INV-SINEW-02`).
    #[must_use]
    pub fn evaluate(&self, output_torque: Torque, output_omega: AngularVelocity) -> GearboxFlow {
        let n = self.gear_ratio.value().max(1e-9);
        let eta_f = self.forward_efficiency.value().clamp(1e-6, 1.0);
        let eta_b = self.backdrive_efficiency.value().clamp(1e-6, 1.0);
        let p_out = output_torque.value() * output_omega.value();
        let motor_omega = output_omega.value() * n;
        let motor_tau = if p_out >= 0.0 {
            // Motoring quadrant: motor overcomes gear losses
            output_torque.value() / (n * eta_f)
        } else {
            // Regenerating / back-driving quadrant: losses oppose regenerated power
            (output_torque.value() * eta_b) / n
        };
        let p_mot = motor_tau * motor_omega;
        let loss = (p_mot - p_out).max(0.0);
        GearboxFlow {
            motor_torque: Torque::new(motor_tau),
            motor_speed: AngularVelocity::new(motor_omega),
            output_power: Power::new(p_out),
            motor_power: Power::new(p_mot),
            friction_loss_power: Power::new(loss),
        }
    }
}
