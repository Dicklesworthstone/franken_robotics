//! Runtime Control Barrier Function (CBF) safety supervisor wrapping Layer-4
//! log-domain Sinkhorn Schrödinger-Bridge policy morphing and Galois actuator shielding
//! (`RCB-19`, `RCB-09`, §22, Layer 5 rank 1).

#![forbid(unsafe_code)]

pub mod cbf_guard;
pub mod sos_synth;

pub use cbf_guard::{
    CbfBarrierState, ShieldedMorphDecision, ShieldedMorphReport, SosCbfTickAction,
    evaluate_sos_cbf_tick, morph_and_guard_policy,
};
pub use sos_synth::{
    ExactRationalGram, FenergyRecord, SosBarrierRuntime, SosError, WassersteinDroBudget,
    synthesize_dsos_barrier, verify_gram_psd_exact,
};
