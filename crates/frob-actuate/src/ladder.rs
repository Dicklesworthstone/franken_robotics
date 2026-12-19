//! Actuator model ladder (`L0`–`L4`) identity, options, tier capability table, and L1
//! screening rules (`N15a-04`, `RCB-07A`). Strictly typed via `frob_core::qty` (Rule L-6).

use frob_core::qty::{Power, Torque};

/// Five-rung Sinew fidelity ladder (`L0` ideal torque source through `L4` coupled thermal-electrical PHS).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ActuatorLevel {
    /// Ideal torque saturation only.
    L0IdealClamp,
    /// Static torque-speed-voltage envelope screening.
    L1StaticEnvelope,
    /// L1 + four-quadrant transmission losses & reflected rotor inertia.
    L2TransmissionDynamic,
    /// L2 + coupled battery bus sag & first-order thermal derating.
    L3BusThermal,
    /// Full port-Hamiltonian electrical-mechanical-thermal referee model.
    L4PortHamiltonianReferee,
}

impl ActuatorLevel {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::L0IdealClamp => "L0",
            Self::L1StaticEnvelope => "L1",
            Self::L2TransmissionDynamic => "L2",
            Self::L3BusThermal => "L3",
            Self::L4PortHamiltonianReferee => "L4",
        }
    }

    /// True when this fidelity rung enforces First-Law port power conservation.
    #[must_use]
    pub const fn enforces_first_law_ports(self) -> bool {
        matches!(
            self,
            Self::L2TransmissionDynamic | Self::L3BusThermal | Self::L4PortHamiltonianReferee
        )
    }

    /// True when this rung is admissible on batched GPU tiers (`L0`..`L3`; `L4` is referee-only).
    #[must_use]
    pub const fn gpu_batch_compatible(self) -> bool {
        !matches!(self, Self::L4PortHamiltonianReferee)
    }
}

/// L1 fast screening verdict prior to full L3/L4 rollout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScreeningVerdict {
    PassToHigherRung,
    RejectTorqueExceedsPeak,
    RejectPowerExceedsBus,
}

/// Fast L1 static screening filter (`N15a-04`): rejects designs violating static peak torque or power
/// before investing higher-rung simulation budget. Fails closed on non-finite inputs or negative caps.
#[must_use]
pub fn screen_l1_operating_point(
    required_torque: Torque,
    peak_torque_cap: Torque,
    required_power: Power,
    bus_power_cap: Power,
) -> ScreeningVerdict {
    let tol = 2.0_f64.powi(-40);
    let rt = required_torque.value();
    let pt = peak_torque_cap.value();
    if !rt.is_finite() || !pt.is_finite() || pt < 0.0 || rt.abs() > pt + tol {
        return ScreeningVerdict::RejectTorqueExceedsPeak;
    }
    let rp = required_power.value();
    let bp = bus_power_cap.value();
    if !rp.is_finite() || !bp.is_finite() || bp < 0.0 || rp > bp + tol {
        return ScreeningVerdict::RejectPowerExceedsBus;
    }
    ScreeningVerdict::PassToHigherRung
}
