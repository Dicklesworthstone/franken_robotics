//! Exclusion refutation witnesses and counterexample shrinking (`N25a-01`, `N25a-09`).

/// Reason a solver exclusion claim is refused rather than accepted (`INV-AUGUR-06`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefutationGuard {
    NumericalFailureRemainsUnresolved,
    TimeoutRemainsUnresolved,
}
