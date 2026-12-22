//! Quantified mission queries over design families (`N25a-01`, `ADR-AUGUR-05`).
//!
//! Layer 5 (rank 8), determinism D0 for exact fragments. Proposes inner/outer partition
//! claims using plain `frob_core::proof` objects only; never links `frob-cert`,
//! `frob-lemma`, `frob-verbs`, `frob-conformance`, or any `fsci-*` crate.

#![forbid(unsafe_code)]

pub mod admit;
pub mod answer;
pub mod chance;
pub mod cost;
pub mod doc;
pub mod docking;
pub mod exact;
pub mod kernel;
pub mod lower;
pub mod rat;
pub mod refute;
pub mod revalidate;
pub mod rules;
pub mod search;
pub mod stance;

/// Declared module surface for the Solid and gated Frontier/Moonshot mission fragments.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MissionFragment {
    /// Static linear and conic programs ([S]).
    StaticLp,
    /// Finite observation games ([S]).
    FiniteGame,
    /// Outward-rounded interval constraints ([F]).
    Interval,
    /// Product-system reachability and exclusion ([F]).
    Product,
    /// Multi-world simulation campaigns ([F]).
    Campaign,
}

/// Safe-mode degradation outcome recorded when mission search stops on budget (`INV-AUGUR-06`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SafeModeOutcome {
    /// Publish certified inner/outer cells and keep exhausted cells unresolved.
    PreserveUnresolvedRemainder,
}
