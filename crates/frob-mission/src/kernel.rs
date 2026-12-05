//! Semantic kernel vocabulary: quantifier prefixes, cells, explanations (`N25a-01`, `BD-128`, `N25a-03`, `N25a-04`).

/// Three-way partition status of an admissible cell under `INV-AUGUR-02`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellStatus {
    /// Certified member of the inner set `I`.
    Inner,
    /// Excluded outside the outer set `O`.
    Excluded,
    /// Unresolved cell in `O \ I`.
    Unresolved,
}
