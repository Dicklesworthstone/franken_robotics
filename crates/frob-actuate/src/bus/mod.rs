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
        let r = self.internal_resistance.value().max(0.0);
        let v_term = self.open_circuit_voltage.value() - i * r;
        let p_deliv = v_term * i;
        let p_loss = i * i * r;
        BusState {
            terminal_voltage: Voltage::new(v_term),
            bus_power_delivered: Power::new(p_deliv),
            internal_heat_loss: Power::new(p_loss),
            under_voltage_fault: v_term < self.min_bus_voltage.value(),
            over_current_fault: i > self.max_discharge_current.value(),
        }
    }
}
