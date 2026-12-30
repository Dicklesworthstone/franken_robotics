//! Right-Invariant EKF on $SE_2(3)$, Galois torque safety shield, cart/quadruped controllers,
//! and warm-started log-domain Sinkhorn-Knopp Schrödinger-Bridge policy morphing (`RCB-07C`, `RCB-19`).

#![forbid(unsafe_code)]

#[cfg(all(feature = "conformance", not(debug_assertions)))]
compile_error!(
    "frob-control feature `conformance` is forbidden in release builds \
     (`not(debug_assertions)`); see N38b-04 / ADR-GAUNT-03"
);

#[cfg(feature = "planted")]
pub(crate) mod planted;

pub mod baseline;
pub mod cart_ctrl;
pub mod estimate;
pub mod iekf_se23;
pub mod quad_ctrl;
pub mod schrodinger_morph;
pub mod shield;
pub mod symmetry;
pub mod synth;

pub use cart_ctrl::ThresholdCartController;
pub use estimate as estimator_scoring;
pub use iekf_se23::{NisGateOutcome, RightInvariantEkf, Se23State};
pub use quad_ctrl::QuadrupedStanceController;
pub use schrodinger_morph::{MorphOutcome, MorphPolicyConfig, log_sinkhorn_morph};
pub use shield::GaloisActuatorShield;
pub use synth::{PdGains, propose_pd_torques};
