//! Exact orders and monotone iteration for C-12 (BD-052).
//!
//! A finite catalogue admits an equality test for convergence. On a
//! continuous domain a finite prefix is only a lower bound. Supply an
//! independently checkable upper witness to enclose the least fixed point.
//! The caller must establish monotonicity on the whole admitted domain.

mod antichain;
mod kleene;
mod poset;

pub use antichain::{
    Antichain, AntichainOrder, DownSet, MAX_ANTICHAIN, UpSet, dominates, is_antichain, one_minimal,
};
pub use kleene::{
    Bracket, Continuous, Iteration, IterationError, Outcome, Upper, bracket, is_upper_witness,
    kleene, kleene_antichain, try_kleene,
};
pub use poset::{
    Bounded, Chain, FiniteOrder, MAX_FINITE_ORDER, Monotonicity, Opposite, OrderError, Poset,
    Product, ProductN, check_monotone,
};
