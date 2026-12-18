//! Exact $O(n)$ Featherstone Articulated-Body Algorithm (ABA), Discrete Noether work-energy
//! auditor, and Threshold Cart referee stepping (`RCB-07B`, §16).

#![forbid(unsafe_code)]

pub mod aba;
pub mod noether;
pub mod step;

pub use aba::{DynError, PlanarLink, SerialRevoluteChain, aba_forward_dynamics};
pub use noether::{NoetherEnergyStep, audit_energy_step};
pub use step::{
    ThresholdCartClimbReport, evaluate_threshold_cart_climb, integrate_chain_rk4_noether,
};
