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
    /// Fails closed to `NaN` outputs if any parameter or input is non-finite or non-positive.
    #[must_use]
    pub fn evaluate(&self, output_torque: Torque, output_omega: AngularVelocity) -> GearboxFlow {
        let raw_n = self.gear_ratio.value();
        let raw_ef = self.forward_efficiency.value();
        let raw_eb = self.backdrive_efficiency.value();
        let raw_tau = output_torque.value();
        let raw_omega = output_omega.value();
        if !raw_n.is_finite()
            || raw_n <= 0.0
            || !raw_ef.is_finite()
            || raw_ef <= 0.0
            || raw_ef > 1.0
            || !raw_eb.is_finite()
            || raw_eb <= 0.0
            || raw_eb > 1.0
            || !raw_tau.is_finite()
            || !raw_omega.is_finite()
        {
            return GearboxFlow {
                motor_torque: Torque::new(f64::NAN),
                motor_speed: AngularVelocity::new(f64::NAN),
                output_power: Power::new(f64::NAN),
                motor_power: Power::new(f64::NAN),
                friction_loss_power: Power::new(f64::NAN),
            };
        }
        let min_n = 2.0_f64.powi(-30);
        let min_eta = 2.0_f64.powi(-20);
        let n = raw_n.max(min_n);
        let eta_f = raw_ef.clamp(min_eta, 1.0);
        let eta_b = raw_eb.clamp(min_eta, 1.0);
        let p_out = raw_tau * raw_omega;
        let motor_omega = raw_omega * n;
        let motor_tau = if p_out >= 0.0 {
            // Motoring quadrant: motor overcomes gear losses
            raw_tau / (n * eta_f)
        } else {
            // Regenerating / back-driving quadrant: losses oppose regenerated power
            (raw_tau * eta_b) / n
        };
        let p_mot = motor_tau * motor_omega;
        let raw_loss = p_mot - p_out;
        if !p_out.is_finite()
            || !motor_omega.is_finite()
            || !motor_tau.is_finite()
            || !p_mot.is_finite()
            || !raw_loss.is_finite()
        {
            return GearboxFlow {
                motor_torque: Torque::new(f64::NAN),
                motor_speed: AngularVelocity::new(f64::NAN),
                output_power: Power::new(f64::NAN),
                motor_power: Power::new(f64::NAN),
                friction_loss_power: Power::new(f64::NAN),
            };
        }
        let loss = raw_loss.max(0.0);
        GearboxFlow {
            motor_torque: Torque::new(motor_tau),
            motor_speed: AngularVelocity::new(motor_omega),
            output_power: Power::new(p_out),
            motor_power: Power::new(p_mot),
            friction_loss_power: Power::new(loss),
        }
    }
}
