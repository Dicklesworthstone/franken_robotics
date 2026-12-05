//! Exact rational witness reconstruction from floating-point proposals (`N25a-01`, `N25a-06`, `ADR-AUGUR-04`).

use frob_core::proof::Ratio;

/// Reconstructs an exact rational scalar representation checked independently in `frob-cert`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExactWitnessScalar(pub Ratio);
