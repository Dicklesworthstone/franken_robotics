//! Chance-constraint and transport bounds over uncertain worlds (`N25a-01`, `N25a-11`, `RCB-07E`).

use frob_core::proof::Ratio;

/// Exact probability level backing a chance-constrained mission claim (`D0`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChanceLevel(pub Ratio);

impl ChanceLevel {
    /// Validate that `p` lies strictly within `(0, 1]`.
    #[must_use]
    pub fn is_valid(self) -> bool {
        let Ok(d) = i128::try_from(self.0.denom()) else {
            return false;
        };
        self.0.numer() > 0 && self.0.numer() <= d
    }

    /// True when empirical exact-rational success ratio `passed / total >= required_level`,
    /// failing closed when `total == 0`, `passed > total`, or `self` is invalid.
    #[must_use]
    pub fn satisfied_by_counts(self, passed: u64, total: u64) -> bool {
        if total == 0 || passed > total || !self.is_valid() {
            return false;
        }
        let Ok(d) = i128::try_from(self.0.denom()) else {
            return false;
        };
        let Some(lhs) = i128::from(passed).checked_mul(d) else {
            return false;
        };
        let Some(rhs) = i128::from(total).checked_mul(self.0.numer()) else {
            return false;
        };
        lhs >= rhs
    }
}
