//! Product-system lowering (`N25a-01`).

/// Synchronous product marker between controller policy automata and world discrete modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProductHorizon(pub u64);
