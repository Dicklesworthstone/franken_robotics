#![forbid(unsafe_code)]

//! Gait orbit Floquet analysis, simultaneous multi-contact impact LCP, autonomous
//! Poincaré section guards, and switched stride-sequence stability (§22).
//!
//! Determinism class `D1`; zero `unsafe`; zero stdout/stderr printing (rule L-7).

pub mod autonomous;
pub mod floquet;
pub mod impact;
pub mod stride_sequence;
