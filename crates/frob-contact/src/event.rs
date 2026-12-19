//! Contact impulse & energy-dissipation event record (`RCB-07B`).

use crate::cone::LorentzImpulse;

pub mod derivative;

/// Resolved contact impulse together with post-impact local velocity and non-negative dissipation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContactEvent {
    pub body_a: usize,
    pub body_b: usize,
    pub impulse: LorentzImpulse,
    pub v_post: [f64; 3],
    pub friction_dissipation_j: f64,
    pub impact_dissipation_j: f64,
}
