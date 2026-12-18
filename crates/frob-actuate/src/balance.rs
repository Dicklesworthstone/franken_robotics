#![forbid(unsafe_code)]

//! Port-Hamiltonian composite actuator energy-balance checker (`BD-076`, `INV-SINEW-02`, `RCB-07A`).
//! Strictly typed via `frob_core::qty` (Rule L-6).

use frob_core::qty::{Energy, Power, Time};

/// Single-tick First-Law energy balance residual:
/// `residual = (P_elec_in - P_mech_out - P_diss) * dt - delta_stored_energy`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EnergyBalanceCheck {
    pub electrical_in: Energy,
    pub mechanical_out: Energy,
    pub dissipated: Energy,
    pub residual: Energy,
    pub passive_dissipation_valid: bool,
}

/// Verify First-Law power conservation and Stronge/port-Hamiltonian non-negative dissipation.
#[must_use]
pub fn check_port_energy_balance(
    electrical_power_in: Power,
    mechanical_power_out: Power,
    dissipated_power: Power,
    delta_stored_energy: Energy,
    dt: Time,
) -> EnergyBalanceCheck {
    let dt_s = dt.value().max(0.0);
    let e_elec = electrical_power_in.value() * dt_s;
    let e_mech = mechanical_power_out.value() * dt_s;
    let e_diss = dissipated_power.value() * dt_s;
    let residual = (e_elec - e_mech - e_diss) - delta_stored_energy.value();
    EnergyBalanceCheck {
        electrical_in: Energy::new(e_elec),
        mechanical_out: Energy::new(e_mech),
        dissipated: Energy::new(e_diss),
        residual: Energy::new(residual),
        passive_dissipation_valid: dissipated_power.value() >= -1e-12,
    }
}
