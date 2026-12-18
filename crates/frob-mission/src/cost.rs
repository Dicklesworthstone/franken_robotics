//! Procurement and operating cost accounting over mission cells (`N25a-01`, `N25a-10`, `RCB-07E`).

use frob_core::proof::Ratio;

/// Exact-rational procurement or operating cost upper/lower envelope bound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CostEnvelope {
    pub min_cost: Ratio,
    pub max_cost: Ratio,
}

impl CostEnvelope {
    /// True when `min_cost <= max_cost` and `min_cost >= 0`.
    #[must_use]
    pub fn is_well_formed(self) -> bool {
        self.min_cost.numer() >= 0 && self.min_cost <= self.max_cost
    }

    /// True when even the worst-case upper cost fits inside `budget`.
    #[must_use]
    pub fn certified_within_budget(self, budget: Ratio) -> bool {
        self.is_well_formed() && self.max_cost <= budget
    }

    /// True when even the best-case lower cost exceeds `budget` (exact pruning).
    #[must_use]
    pub fn provably_over_budget(self, budget: Ratio) -> bool {
        self.is_well_formed() && self.min_cost > budget
    }
}
