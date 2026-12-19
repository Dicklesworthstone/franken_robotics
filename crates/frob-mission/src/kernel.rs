//! Semantic kernel vocabulary: quantifier prefixes, cells, and three-way partitions
//! (`N25a-01`, `BD-128`, `N25a-03`, `N25a-04`, `RCB-07E`).

use frob_core::proof::Ratio;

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

/// Exact-rational 1D parameter box cell tracked by Augur partition refinement (`D0`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PartitionCell {
    pub cell_id: u64,
    pub lower: Ratio,
    pub upper: Ratio,
    pub status: CellStatus,
}

impl PartitionCell {
    #[must_use]
    pub const fn new(cell_id: u64, lower: Ratio, upper: Ratio, status: CellStatus) -> Self {
        Self {
            cell_id,
            lower,
            upper,
            status,
        }
    }

    /// Exact rational midpoint `(lower + upper) / 2` for deterministic bisection.
    #[must_use]
    pub fn exact_midpoint(&self) -> Option<Ratio> {
        let ld = i128::try_from(self.lower.denom()).ok()?;
        let ud = i128::try_from(self.upper.denom()).ok()?;
        let num = self
            .lower
            .numer()
            .checked_mul(ud)?
            .checked_add(self.upper.numer().checked_mul(ld)?)?;
        let den = ld.checked_mul(ud)?.checked_mul(2)?;
        Ratio::new(num, den).ok()
    }

    /// Bisect an unresolved cell into two child cells `[lower, mid]` and `[mid, upper]`.
    #[must_use]
    pub fn bisect(&self, left_id: u64, right_id: u64) -> Option<(Self, Self)> {
        if self.lower > self.upper {
            return None;
        }
        let mid = self.exact_midpoint()?;
        Some((
            Self::new(left_id, self.lower, mid, CellStatus::Unresolved),
            Self::new(right_id, mid, self.upper, CellStatus::Unresolved),
        ))
    }
}
