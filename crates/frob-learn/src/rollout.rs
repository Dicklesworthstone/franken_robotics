//! Deterministic rollout transition buffer preserving reward-free `VerdictKind` separation.

use frob_spec::VerdictKind;

/// Single environment transition stored in a deterministic rollout buffer.
#[derive(Debug, Clone, PartialEq)]
pub struct Transition {
    pub tick: u64,
    pub obs: Vec<f64>,
    pub action: Vec<f64>,
    pub reward: f64,
    pub value_estimate: f64,
    pub done: bool,
    /// Separate reward-free task verdict (`INV-ARENA-01`).
    pub task_verdict: VerdictKind,
}

/// Fixed-order rollout buffer collecting transitions for GAE and policy evaluation.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RolloutBuffer {
    transitions: Vec<Transition>,
}

impl RolloutBuffer {
    /// Create an empty rollout buffer with reserved capacity.
    #[must_use]
    pub fn with_capacity(cap: usize) -> Self {
        Self {
            transitions: Vec::with_capacity(cap),
        }
    }

    /// Append one transition.
    pub fn push(&mut self, transition: Transition) {
        self.transitions.push(transition);
    }

    /// Borrow stored transitions in insertion order.
    #[must_use]
    pub fn transitions(&self) -> &[Transition] {
        &self.transitions
    }

    /// Number of transitions stored.
    #[must_use]
    pub fn len(&self) -> usize {
        self.transitions.len()
    }

    /// True if empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.transitions.is_empty()
    }

    /// Count completed episodes (`done == true`).
    #[must_use]
    pub fn episode_count(&self) -> usize {
        self.transitions.iter().filter(|t| t.done).count()
    }

    /// Count transitions with `VerdictKind::Pass`.
    #[must_use]
    pub fn pass_verdict_count(&self) -> usize {
        self.transitions
            .iter()
            .filter(|t| t.task_verdict == VerdictKind::Pass)
            .count()
    }
}
