//! Runtime Control Barrier Function (CBF) safety supervisor wrapping Layer-4
//! log-domain Sinkhorn Schrödinger-Bridge policy morphing and Galois actuator shielding
//! (`RCB-19`, `RCB-09`, §22, Layer 5 rank 1).

#![forbid(unsafe_code)]

pub mod cbf_guard;

pub use cbf_guard::{
    CbfBarrierState, ShieldedMorphDecision, ShieldedMorphReport, morph_and_guard_policy,
};
