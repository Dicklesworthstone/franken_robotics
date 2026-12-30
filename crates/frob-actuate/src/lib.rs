//! Sinew: actuators, transmissions, batteries, thermal limits, and power (`N15a-01`, §15).
//!
//! Layer 2, rank 1, tier Solid (scope cap 12 kLOC including tests).
//!
//! # Module layout
//! - [`port`]: typed power and signal ports (`ShaftPort`, `ElecPort`, `ThermalPort`,
//!   `SignalPort`), [`PowerPort`](port::PowerPort), [`PortBalance`](port::PortBalance),
//!   [`RationalSeconds`](port::RationalSeconds), and the [`Component`](port::Component) trait.
//! - [`card`]: `.fcard` schema, provenance, canonical bytes, checks, and catalog loader (`BD-069`); [`card::run`]
//!   reads the cards of a run and binds them to joints (RC2-16).
//! - [`convention`]: current conventions and power-invariant dq normalization (`N15a-02`).
//! - [`ladder`]: `ActuatorLevel` L0–L4 identity, options, and tier capability table (`N15a-04`).
//! - [`phs`]: port-Hamiltonian elements on the referee tier (`N15a-05`, `N15a-06`).
//! - [`balance`]: per-element and composite port energy ledger (`BD-076`).
//! - [`rows`]: stiction, backlash, bound, and rotor-elimination solve rows (`N15a-08`, `N15a-09`,
//!   `N15b-08`, `N15a-17`).
//! - [`thermal`]: thermal statics, duty-history initialization, and derating (`N15a-14`, `N15a-15`,
//!   `BD-072`).
//! - [`envelope`]: dq limits and static torque/speed/voltage envelopes (`N15a-16`, `BD-073`).
//! - [`transmission`]: four-quadrant loss laws, coupling, and screw mechanics (`BD-074`).
//! - [`bus`]: power bus node and battery models (`BD-075`, `OPEN-SINEW-4`).
//! - [`reference`]: host reference arithmetic for batched tiers (`N15a-07`).
//! - [`stage`]: sampled current-loop and shaft dynamics (`KA-610`).
//!
//! Standing rules: zero `unsafe`, zero stdout/stderr printing (L-7), no bare `f64` physical
//! quantities in public signatures (L-6), and no actuator physical constants in code
//! (`ADR-SINEW-01`).

#![forbid(unsafe_code)]

#[cfg(all(
    any(feature = "conformance", feature = "planted"),
    not(debug_assertions)
))]
compile_error!("frob-actuate conformance and planted features are forbidden in release builds");

pub mod balance;
pub mod bus;
pub mod card;
pub mod convention;
pub mod envelope;
pub mod ladder;
pub mod phs;
#[cfg(feature = "planted")]
pub mod planted;
pub mod port;
pub mod reference;
pub mod rows;
pub mod stage;
pub mod thermal;
pub mod transmission;

pub use port::{
    Component, ELEC_PORT_INDEX, ElecPort, PortBalance, PortInputs, PortKind, PortSet, PowerPort,
    RationalSeconds, SHAFT_PORT_INDEX, ShaftPort, SignalPort, StepError, THERMAL_PORT_INDEX,
    ThermalPort,
};
