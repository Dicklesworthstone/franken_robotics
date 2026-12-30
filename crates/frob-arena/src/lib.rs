//! Arena task and fixture registry, metric definitions, scorecards, study plans, and
//! blinded qualification service (`N24a-01`, §24.1, §24.2, ADR-ARENA-01..10).
//!
//! Layer 4, rank 6, decision plane, tier Solid (scope cap 14 kLOC including tests).
//!
//! `frob-arena` sits after `frob-spec`, `frob-control`, `frob-gait`, `frob-analyze`, and
//! `frob-learn`, and strictly before `frob-opt` (rank 7; `CX-363`). It receives typed
//! values from `frob-spec`, carries zero `serde`/`serde_json` dependency (rule L-5), and
//! persists through `frob_core::ports::{EvidenceSink, TraceSource}` (rule L-10).
//!
//! Standing rules: zero `unsafe`, zero stdout/stderr printing (L-7), no bare `f64`
//! physical quantities in public signatures (L-6), never names `frob-opt` or
//! `frob-nemesis`.

#![forbid(unsafe_code)]

#[cfg(all(
    any(feature = "conformance", feature = "planted"),
    not(debug_assertions)
))]
compile_error!(
    "frob-arena: conformance and planted features are forbidden in release builds (N38b-04, RC2-43)"
);

pub mod cells;
pub mod metrics;
#[cfg(feature = "planted")]
#[cfg(feature = "planted")]
pub mod planted;
pub mod qual;
pub mod registry;
pub mod runner;
pub mod scorecard;
pub mod study;

pub use frob_spec::verdict::{TaskId, Verdict, VerdictInput, VerdictKind};

/// The ten Arena Architecture Decision Records governed by `N24a-01` (`docs/adr/ADR-ARENA-01.md`..`-10.md`).
pub const ARENA_DECISION_IDS: [&str; 10] = [
    "ADR-ARENA-01",
    "ADR-ARENA-02",
    "ADR-ARENA-03",
    "ADR-ARENA-04",
    "ADR-ARENA-05",
    "ADR-ARENA-06",
    "ADR-ARENA-07",
    "ADR-ARENA-08",
    "ADR-ARENA-09",
    "ADR-ARENA-10",
];
