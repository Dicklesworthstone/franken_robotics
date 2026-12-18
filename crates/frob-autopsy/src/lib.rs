//! Truncated Level-3 Rough-Path Signature engine (`RCB-18`, Lever M16, Layer 5 rank 2).

#![forbid(unsafe_code)]

pub mod rough_sig;

pub use rough_sig::{
    MAX_ROUGH_DIM, RoughSigError, RoughSignature, chen_multiply, compute_level3_signature,
    signature_distance,
};
