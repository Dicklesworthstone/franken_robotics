#![forbid(unsafe_code)]

//! Motor voltage-ellipse & static torque-speed-voltage operating envelope (`N15a-16`, `BD-073`, `RCB-07A`).
//!
//! Strictly typed via `frob_core::qty` (Rule L-6); zero hardcoded physical constants (`ADR-SINEW-01`).

use frob_core::qty::{
    AngularVelocity, Current, Power, Ratio, Resistance, Torque, TorqueConstant, Voltage,
};

/// Parameterized brushed/PMSM q-axis electrical torque-speed envelope (supplied by `.fcard`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MotorEnvelope {
    pub torque_constant: TorqueConstant,
    pub phase_resistance: Resistance,
    pub max_bus_voltage: Voltage,
    pub max_phase_current: Current,
}

/// Evaluates whether `(torque, omega)` sits inside the voltage & current operating envelope.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EnvelopeCheck {
    pub required_current: Current,
    pub back_emf: Voltage,
    pub required_voltage: Voltage,
    pub max_available_torque: Torque,
    pub mechanical_power: Power,
    pub within_current_limit: bool,
    pub within_voltage_limit: bool,
    pub feasible: bool,
}

impl MotorEnvelope {
    /// Maximum positive torque available at shaft speed `omega` under both bus-voltage and
    /// phase-current limits (with optional thermal derating multiplier in `[0, 1]`).
    /// Fails closed to `0.0 N*m` if any parameter or input is non-finite or physically invalid.
    #[must_use]
    pub fn max_torque_at_speed(&self, omega: AngularVelocity, thermal_derate: Ratio) -> Torque {
        let raw_kt = self.torque_constant.value();
        let raw_r = self.phase_resistance.value();
        let raw_v_bus = self.max_bus_voltage.value();
        let raw_i_max = self.max_phase_current.value();
        let raw_omega = omega.value();
        let raw_derate = thermal_derate.value();
        if !raw_kt.is_finite()
            || raw_kt <= 0.0
            || !raw_r.is_finite()
            || raw_r <= 0.0
            || !raw_v_bus.is_finite()
            || raw_v_bus < 0.0
            || !raw_i_max.is_finite()
            || raw_i_max < 0.0
            || !raw_omega.is_finite()
            || !raw_derate.is_finite()
        {
            return Torque::new(0.0);
        }
        let min_eps = 2.0_f64.powi(-40);
        let kt = raw_kt.max(min_eps);
        let r = raw_r.max(min_eps);
        let i_max = raw_i_max * raw_derate.clamp(0.0, 1.0);
        let bemf = kt * raw_omega.abs();
        let i_volt = ((raw_v_bus - bemf) / r).max(0.0);
        let cap = kt * i_max.min(i_volt);
        if cap.is_finite() && cap > 0.0 {
            Torque::new(cap)
        } else {
            Torque::new(0.0)
        }
    }

    /// Check a requested operating point `(torque, omega)` against bus voltage, phase current,
    /// and thermal derating.
    #[must_use]
    pub fn check_point(
        &self,
        torque: Torque,
        omega: AngularVelocity,
        thermal_derate: Ratio,
    ) -> EnvelopeCheck {
        let raw_kt = self.torque_constant.value();
        let raw_r = self.phase_resistance.value();
        let raw_v_bus = self.max_bus_voltage.value();
        let raw_i_max = self.max_phase_current.value();
        let raw_tau = torque.value();
        let raw_omega = omega.value();
        let raw_derate = thermal_derate.value();
        let valid = raw_kt.is_finite()
            && raw_kt > 0.0
            && raw_r.is_finite()
            && raw_r > 0.0
            && raw_v_bus.is_finite()
            && raw_v_bus >= 0.0
            && raw_i_max.is_finite()
            && raw_i_max >= 0.0
            && raw_tau.is_finite()
            && raw_omega.is_finite()
            && raw_derate.is_finite();
        let min_eps = 2.0_f64.powi(-40);
        let kt = raw_kt.max(min_eps);
        let r = raw_r.max(min_eps);
        let i_req = raw_tau / kt;
        let bemf = kt * raw_omega;
        let v_req = i_req * r + bemf;
        let i_cap = raw_i_max.max(0.0) * raw_derate.clamp(0.0, 1.0);
        let within_i = valid && i_req.is_finite() && i_req.abs() <= i_cap + min_eps;
        let within_v = valid && v_req.is_finite() && v_req.abs() <= raw_v_bus + min_eps;
        EnvelopeCheck {
            required_current: Current::new(i_req),
            back_emf: Voltage::new(bemf),
            required_voltage: Voltage::new(v_req),
            max_available_torque: self.max_torque_at_speed(omega, thermal_derate),
            mechanical_power: Power::new(raw_tau * raw_omega),
            within_current_limit: within_i,
            within_voltage_limit: within_v,
            feasible: within_i && within_v,
        }
    }
}
