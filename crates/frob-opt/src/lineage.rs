//! Lineage first-change bisection with mandatory prefix scan (`N28b-02`).

use frob_core::auth::NoAuthorization;

/// Classification of a bisected edit history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BisectOutcome {
    /// Earliest failing index verified by a prefix check (`None` iff all edits pass).
    pub first_failure_index: Option<usize>,
    /// True iff the history is non-monotone (a later edit passes after an earlier failure).
    pub non_monotone_detected: bool,
    pub no_auth: NoAuthorization,
}

/// Locate the true earliest failing edit in `passes` (`true = pass`, `false = fail`).
///
/// Unlike naive binary search (which on `[true, false, true, true, true, false]` reports
/// index 5 as "first-change" per `N28b-02`), this performs a full prefix verification
/// before certifying `first_failure_index`, flagging non-monotone histories explicitly.
#[must_use]
pub fn bisect(passes: &[bool]) -> BisectOutcome {
    let first_failure_index = passes.iter().position(|&ok| !ok);
    let non_monotone_detected = match first_failure_index {
        Some(idx) => passes[idx + 1..].contains(&true),
        None => false,
    };
    BisectOutcome {
        first_failure_index,
        non_monotone_detected,
        no_auth: NoAuthorization::VALUE,
    }
}
