//! Finite observation game lowering ([S], `N25a-01`, `RCB-07E`).

/// Observation timing posture preserved when lowering a finite game (`INV-AUGUR-07`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObservationClock {
    ObservableAtStep,
}

/// Finite discrete safety game over `states` transitions (`D0`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FiniteGameLowering {
    pub clock: ObservationClock,
    pub horizon_steps: u64,
    pub safe_state_count: usize,
}

impl FiniteGameLowering {
    #[must_use]
    pub const fn has_winning_budget(&self) -> bool {
        self.horizon_steps > 0 && self.safe_state_count > 0
    }
}
