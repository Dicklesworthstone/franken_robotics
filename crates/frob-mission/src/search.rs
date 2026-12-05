//! Deterministic cell worklist scheduling (`N25a-01`, `INV-AUGUR-10`).
//!
//! Scheduling heuristics determine work order and cost only; verdicts depend solely on
//! checked proof obligations (`INV-AUGUR-10`).

/// Worklist priority policy metadata for cell refinement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorklistPolicy {
    BreadthFirst,
    UnresolvedMarginFirst,
}
