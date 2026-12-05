//! Chance-constraint and transport bounds over uncertain worlds (`N25a-01`, `N25a-11`).

use frob_core::proof::Ratio;

/// Exact probability level backing a chance-constrained mission claim (`D0`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChanceLevel(pub Ratio);
