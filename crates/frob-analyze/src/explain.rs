//! `explain run` failure taxonomy over Layer-0 energy/climb telemetry (`RCB-07D`).

use frob_core::m1_contracts::ContactEnergyTelemetry;

/// Canonical run-failure taxonomy class (`explain run`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FailureClass {
    Pass,
    EnergyConservationViolation,
    TorqueStall,
    FrictionSlip,
    ThermalDerateLimit,
}

/// Structured failure explanation linking telemetry root cause to repair guidance.
#[derive(Debug, Clone, PartialEq)]
pub struct RunExplanation {
    pub class: FailureClass,
    pub energy_residual_j: f64,
    pub summary: String,
}

/// Classify a completed run trace from Layer-0 `ContactEnergyTelemetry` plus climb/thermal flags.
#[must_use]
pub fn explain_run_telemetry(
    energy: &ContactEnergyTelemetry,
    energy_tol_j: f64,
    torque_sufficient: bool,
    grip_sufficient: bool,
    thermal_derate_factor: f64,
) -> RunExplanation {
    let res = energy.energy_residual_j();
    if !res.is_finite() || !energy_tol_j.is_finite() || res.abs() > energy_tol_j {
        return RunExplanation {
            class: FailureClass::EnergyConservationViolation,
            energy_residual_j: res,
            summary: format!("Noether energy residual {res:e} J exceeded tol {energy_tol_j:e} J"),
        };
    }
    if !thermal_derate_factor.is_finite() || thermal_derate_factor < 0.5 {
        return RunExplanation {
            class: FailureClass::ThermalDerateLimit,
            energy_residual_j: res,
            summary: format!(
                "thermal derate collapsed torque capacity to {thermal_derate_factor:.2}"
            ),
        };
    }
    if !grip_sufficient {
        return RunExplanation {
            class: FailureClass::FrictionSlip,
            energy_residual_j: res,
            summary: "required push/load ratio exceeded tire-lip friction coefficient mu"
                .to_owned(),
        };
    }
    if !torque_sufficient {
        return RunExplanation {
            class: FailureClass::TorqueStall,
            energy_residual_j: res,
            summary: "front-axle tread push fell below required lip-climb horizontal push"
                .to_owned(),
        };
    }
    RunExplanation {
        class: FailureClass::Pass,
        energy_residual_j: res,
        summary: "run satisfied energy conservation, thermal, grip, and torque constraints"
            .to_owned(),
    }
}
