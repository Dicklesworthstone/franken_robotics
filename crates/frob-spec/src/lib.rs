//! Arena requirement language, `.ftask` and `.fmission` canonical forms, and the
//! reward-free [`verdict::Verdict`] type (`N24a-01`, §24.1, §24.2, ADR-ARENA-01..06).
//!
//! A mission ([`task`]) says what a robot has to do and where. [`judge`] tells during a run whether it does: for each
//! requirement true, false or unknown, the margin, and the step that decided it.
//!
//! Layer 4, rank 1, decision plane, tier Solid (scope cap 8 kLOC including tests).
//!
//! `frob-spec` is the first crate of layer 4 and depends on no other layer-4 crate
//! (rule L-1). It owns the shared requirement grammar for `.ftask` (`N24a-02`, `BD-122`)
//! and `.fmission` (`BD-126`, `OPEN-WS-4` default), the syntax tree and margin evaluators
//! (`N24a-04`, `BD-121`), and the pure verdict record ([`verdict`], `INV-ARENA-01`).
//!
//! Standing rules: zero `unsafe`, zero stdout/stderr printing (L-7), no bare `f64`
//! physical quantities in public signatures (L-6), exact-pinned `serde`/`serde_json`
//! permitted only as a boundary crate when reading authored files (L-5).

#![forbid(unsafe_code)]

#[cfg(all(
    any(feature = "conformance", feature = "planted"),
    not(debug_assertions)
))]
compile_error!(
    "frob-spec: conformance and planted features are forbidden in release builds (N38b-04, RC2-43)"
);

pub mod ast;
pub mod eval;
pub mod job;
pub mod judge;
pub mod mission;
#[cfg(feature = "planted")]
pub mod planted;
pub mod signal;
pub mod task;
pub mod unit;
pub mod verdict;
pub mod way;

pub use verdict::{TaskId, Verdict, VerdictInput, VerdictKind};
