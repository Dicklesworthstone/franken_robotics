//! Finite observation game lowering ([S], `N25a-01`).

/// Observation timing posture preserved when lowering a finite game (`INV-AUGUR-07`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObservationClock {
    ObservableAtStep,
}
