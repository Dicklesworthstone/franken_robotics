//! Product-system lowering (`N25a-01`, `RCB-07E`).

/// Synchronous product marker between controller policy automata and world discrete modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProductHorizon(pub u64);

impl ProductHorizon {
    /// Total synchronous product transitions bounded by `policy_modes * world_modes * horizon`.
    #[must_use]
    pub const fn max_product_states(self, policy_modes: u64, world_modes: u64) -> Option<u64> {
        match policy_modes.checked_mul(world_modes) {
            Some(mw) => mw.checked_mul(self.0),
            None => None,
        }
    }
}
