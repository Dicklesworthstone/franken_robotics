#![forbid(unsafe_code)]

//! Power bus node and internal-resistance battery pack model (`BD-075`, `RCB-07A`).
//! Strictly typed via `frob_core::qty` (Rule L-6); zero hardcoded constants (`ADR-SINEW-01`).

use frob_core::qty::{Current, Power, Resistance, Voltage};

/// Parameterized DC battery & shared bus model (`V_bus = V_oc - I_bus * R_int`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BatteryBusModel {
    pub open_circuit_voltage: Voltage,
    pub internal_resistance: Resistance,
    pub min_bus_voltage: Voltage,
    pub max_discharge_current: Current,
}

/// Bus operating point under aggregate current draw `i_total` (`> 0` discharging, `< 0` regen).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BusState {
    pub terminal_voltage: Voltage,
    pub bus_power_delivered: Power,
    pub internal_heat_loss: Power,
    pub under_voltage_fault: bool,
    pub over_current_fault: bool,
}

impl BatteryBusModel {
    #[must_use]
    pub fn evaluate_bus(&self, total_current: Current) -> BusState {
        let i = total_current.value();
        let raw_r = self.internal_resistance.value();
        let v_oc = self.open_circuit_voltage.value();
        let v_min = self.min_bus_voltage.value();
        let i_max = self.max_discharge_current.value();
        let r_valid = raw_r.is_finite() && raw_r >= 0.0;
        if !i.is_finite() || !r_valid || !v_oc.is_finite() {
            return BusState {
                terminal_voltage: Voltage::new(f64::NAN),
                bus_power_delivered: Power::new(f64::NAN),
                internal_heat_loss: Power::new(f64::NAN),
                under_voltage_fault: true,
                over_current_fault: true,
            };
        }
        let v_term = v_oc - i * raw_r;
        let p_deliv = v_term * i;
        let p_loss = i * i * raw_r;
        let power_finite = p_deliv.is_finite() && p_loss.is_finite();
        BusState {
            terminal_voltage: Voltage::new(v_term),
            bus_power_delivered: Power::new(p_deliv),
            internal_heat_loss: Power::new(p_loss),
            under_voltage_fault: !v_term.is_finite()
                || !v_min.is_finite()
                || !power_finite
                || v_term < v_min,
            over_current_fault: !i_max.is_finite() || i_max < 0.0 || !power_finite || i > i_max,
        }
    }
}
