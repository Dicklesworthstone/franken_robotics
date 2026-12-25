#![forbid(unsafe_code)]

//! Static thermal equilibrium, first-order `I^2 R` winding thermal dynamics, and
//! linear temperature derating (`ADR-SINEW-01`, `ADR-SINEW-04`, `ADR-SINEW-08`, `RCB-07A`).
//!
//! Strictly obeys Rule L-6 (all physical quantities typed via `frob_core::qty`, zero bare `f64`
//! in public signatures) and `ADR-SINEW-01` (zero hardcoded actuator constants in code).

use frob_core::qty::{
    Current, Energy, HeatCapacity, Power, Ratio, Resistance, Temperature, ThermalResistance, Time,
};

/// Parameterized single-node winding thermal model (all constants supplied by `.fcard`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThermalModel {
    pub winding_resistance: Resistance,
    pub thermal_resistance: ThermalResistance,
    pub heat_capacity: HeatCapacity,
    pub ambient_temp: Temperature,
    pub derate_start_temp: Temperature,
    pub max_temp: Temperature,
}

/// Outcome of one thermal integration tick `dt`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThermalStepOutcome {
    pub next_temp: Temperature,
    pub joule_power: Power,
    pub ambient_cooling_power: Power,
    pub dissipated_energy: Energy,
    /// Dimensionless derating factor in `[0, 1]` (`1.0` = full torque, `0.0` = thermal cutoff).
    pub derate_factor: Ratio,
    pub over_temperature: bool,
}

impl ThermalModel {
    /// Compute exact Joule heating `P_j = I^2 * R`.
    #[must_use]
    pub fn joule_power(&self, current: Current) -> Power {
        let i = current.value();
        Power::new(i * i * self.winding_resistance.value())
    }

    /// Steady-state winding temperature `T_eq = T_amb + P_j * R_th` under constant current.
    #[must_use]
    pub fn steady_state_temperature(&self, current: Current) -> Temperature {
        let p = self.joule_power(current);
        Temperature::new(self.ambient_temp.value() + p.value() * self.thermal_resistance.value())
    }

    /// Linear thermal derating multiplier in `[0, 1]` between `derate_start_temp` and `max_temp`.
    /// Fails closed to `0.0` (full thermal cutoff) if any temperature input or threshold is non-finite.
    #[must_use]
    pub fn derating_factor(&self, temp: Temperature) -> Ratio {
        let t = temp.value();
        let t0 = self.derate_start_temp.value();
        let t1 = self.max_temp.value();
        if !t.is_finite() || !t0.is_finite() || !t1.is_finite() || t1 <= t0 {
            Ratio::new(0.0)
        } else if t <= t0 {
            Ratio::new(1.0)
        } else if t >= t1 {
            Ratio::new(0.0)
        } else {
            Ratio::new(((t1 - t) / (t1 - t0)).clamp(0.0, 1.0))
        }
    }

    /// Advance winding temperature over positive step `dt` using exact exponential relaxation
    /// of the linear ODE `C dT/dt = I^2 R - (T - T_amb) / R_th` (unconditionally stable!).
    #[must_use]
    pub fn step(&self, temp: Temperature, current: Current, dt: Time) -> ThermalStepOutcome {
        let p_j = self.joule_power(current);
        let raw_r_th = self.thermal_resistance.value();
        let raw_c_th = self.heat_capacity.value();
        let raw_dt = dt.value();
        let t_amb = self.ambient_temp.value();
        let t_max = self.max_temp.value();
        let valid = p_j.value().is_finite()
            && self.winding_resistance.value().is_finite()
            && self.winding_resistance.value() >= 0.0
            && raw_r_th.is_finite()
            && raw_r_th > 0.0
            && raw_c_th.is_finite()
            && raw_c_th > 0.0
            && raw_dt.is_finite()
            && raw_dt >= 0.0
            && temp.value().is_finite()
            && t_amb.is_finite()
            && t_max.is_finite();
        if !valid {
            return ThermalStepOutcome {
                next_temp: Temperature::new(f64::NAN),
                joule_power: p_j,
                ambient_cooling_power: Power::new(f64::NAN),
                dissipated_energy: Energy::new(f64::NAN),
                derate_factor: Ratio::new(0.0),
                over_temperature: true,
            };
        }
        let min_eps = 2.0_f64.powi(-40);
        let r_th = raw_r_th.max(min_eps);
        let c_th = raw_c_th.max(min_eps);
        let dt_s = raw_dt.max(0.0);
        let tau = r_th * c_th;
        let x = dt_s / tau;
        let one_minus_decay = -(-x).exp_m1();
        let heating = if dt_s == 0.0 {
            0.0
        } else if x.is_finite() && x < 1.0 && x > 0.0 {
            (p_j.value() / c_th) * dt_s * (one_minus_decay / x)
        } else {
            p_j.value() * r_th * one_minus_decay
        };
        let t_next = temp.value() + (t_amb - temp.value()) * one_minus_decay + heating;
        let p_cool = Power::new((temp.value() - t_amb) / r_th);
        let next_temp = Temperature::new(t_next);
        ThermalStepOutcome {
            next_temp,
            joule_power: p_j,
            ambient_cooling_power: p_cool,
            dissipated_energy: Energy::new(p_j.value() * dt_s),
            derate_factor: self.derating_factor(next_temp),
            over_temperature: !t_next.is_finite() || t_next >= t_max,
        }
    }
}
