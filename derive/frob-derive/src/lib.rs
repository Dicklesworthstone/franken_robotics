#![forbid(unsafe_code)]

//! Build-time symbolic derivation and `frob.kir/1` kernel code generation annex
//! (`BD-019`, `RCB-05B`, `INV-SPARK-08`).
//!
//! Determinism class `D0`; zero `unsafe`; zero stdout/stderr printing (rule L-7).

pub mod codegen;

pub use codegen::{
    CayleyJacobianCheck, ContractionProbeResult, DeriveError, DerivedKernelArtifact,
    NC0414_EXPECTED_STRICT_BITS, NC0414_PLANTED_CONTRACTED_BITS, NC0414_PROBE_A_BITS,
    NC0414_PROBE_B_BITS, derive_k_cay_step, derive_program, evaluate_contraction_probe,
    verify_k_cay_analytic_jacobian,
};
