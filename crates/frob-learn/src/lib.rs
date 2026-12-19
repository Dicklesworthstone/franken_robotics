//! Deterministic RL rollout storage, pure-Rust 2-layer `tanh` MLP and linear policy
//! forward inference, and Generalized Advantage Estimation (`RCB-08`, §23, Layer 4 rank 5).

#![forbid(unsafe_code)]

pub mod ckpt;
pub mod gae;
pub mod policy;
pub mod rollout;

pub use gae::{GaeConfig, GaeError, GaeTrajectory, compute_gae};
pub use policy::{LinearPolicy, MlpPolicy, PolicyError};
pub use rollout::{RolloutBuffer, Transition};
