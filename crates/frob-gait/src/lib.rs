#![forbid(unsafe_code)]

//! Gait orbit Floquet analysis, simultaneous multi-contact impact LCP, autonomous
//! Poincaré section guards, and switched stride-sequence stability (§22).
//!
//! Determinism class `D1`; zero `unsafe`; zero stdout/stderr printing (rule L-7).

#[cfg(all(
    any(feature = "conformance", feature = "planted"),
    not(debug_assertions)
))]
compile_error!("frob-gait: conformance and planted features are forbidden in release builds");

pub mod autonomous;
pub mod floquet;
pub mod impact;
#[cfg(feature = "planted")]
pub mod planted;
pub mod stride_sequence;
