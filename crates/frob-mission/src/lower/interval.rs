//! Interval constraint lowering (`N25a-01`, `RCB-07E`).

use frob_core::proof::{Interval, Ratio};

/// Outward-rounded box enclosure lowered for interval propagation (`ADR-AUGUR-04`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntervalConstraint(pub Interval);

impl IntervalConstraint {
    /// True when the entire lowered interval lies above `floor` (`lo >= floor`), certifying inclusion.
    #[must_use]
    pub fn certified_at_least(&self, floor: Ratio) -> bool {
        self.0.lo() >= floor
    }

    /// True when the entire lowered interval lies strictly below `floor` (`hi < floor`), certifying exclusion.
    #[must_use]
    pub fn certified_below(&self, floor: Ratio) -> bool {
        self.0.hi() < floor
    }
}
