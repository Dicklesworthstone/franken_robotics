//! Interval constraint lowering (`N25a-01`).

use frob_core::proof::Interval;

/// Outward-rounded box enclosure lowered for interval propagation (`ADR-AUGUR-04`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntervalConstraint(pub Interval);
