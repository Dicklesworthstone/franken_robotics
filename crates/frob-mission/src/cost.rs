//! Procurement and operating cost accounting over mission cells (`N25a-01`, `N25a-10`).

use frob_core::proof::Ratio;

/// Exact-rational procurement or operating cost upper/lower envelope bound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CostEnvelope {
    pub min_cost: Ratio,
    pub max_cost: Ratio,
}
