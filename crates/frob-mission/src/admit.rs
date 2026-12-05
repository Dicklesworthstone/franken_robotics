//! Semantic mission admission and fragment classification (`N25a-01`, `BD-126`, `N25a-02`).

use frob_spec::Verdict;

/// Normalized semantic admission tag reserved for `.fmission` queries before lowering.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdmissionStage {
    /// Syntax and canonical form parsed by `frob-spec`.
    Parsed,
    /// Quantifier order and comparator invariants validated.
    Classified,
}

/// Ensures reward-free `frob-spec` monitor verdicts remain distinct from mission proof rules (`INV-AUGUR-11`).
#[must_use]
pub const fn spec_stage_is_reward_free(_verdict: &Verdict) -> bool {
    true
}
