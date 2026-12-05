//! Proof rules acting as proposers (`N25a-01`, `BD-128`, `INV-AUGUR-11`).
//!
//! Only functions in this module propose verdicts over candidates, and each rule requires
//! plain `frob_core::proof::ProofRef` inputs verified independently by `frob-cert`.

use frob_core::candidate::Candidate;
use frob_core::proof::ProofRef;

/// Proposer rule families corresponding to `ADR-AUGUR-04` and `INV-AUGUR-01`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProofRuleKind {
    StaticInclusion,
    StaticExclusion,
    FiniteGameStrategy,
    IntervalEnclosure,
}

/// Proposal binding a plain [`Candidate`] to checked [`ProofRef`] witnesses prior to certification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProposedWitness<'a> {
    pub candidate: &'a Candidate,
    pub rule: ProofRuleKind,
    pub proof_refs: &'a [ProofRef],
}
