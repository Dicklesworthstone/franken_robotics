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
    let raw_dt = dt.value();
    let p_elec = electrical_power_in.value();
    let p_mech = mechanical_power_out.value();
    let p_diss = dissipated_power.value();
    let d_stored = delta_stored_energy.value();
    if !raw_dt.is_finite()
        || raw_dt < 0.0
        || !p_elec.is_finite()
        || !p_mech.is_finite()
        || !p_diss.is_finite()
        || !d_stored.is_finite()
    {
        return EnergyBalanceCheck {
            electrical_in: Energy::new(f64::NAN),
            mechanical_out: Energy::new(f64::NAN),
            dissipated: Energy::new(f64::NAN),
            residual: Energy::new(f64::NAN),
            passive_dissipation_valid: false,
        };
    }
    let e_elec = p_elec * raw_dt;
    let e_mech = p_mech * raw_dt;
    let e_diss = p_diss * raw_dt;
    let residual = (e_elec - e_mech - e_diss) - d_stored;
    let diss_tol = 2.0_f64.powi(-40);
    EnergyBalanceCheck {
        electrical_in: Energy::new(e_elec),
        mechanical_out: Energy::new(e_mech),
        dissipated: Energy::new(e_diss),
        residual: Energy::new(residual),
        passive_dissipation_valid: p_diss >= -diss_tol && residual.is_finite(),
    }
}
