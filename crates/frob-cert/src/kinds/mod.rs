//! Closed proof-kind registry and rule identifier catalogue for `frob-cert` (N12-02).

pub mod alias_pair;
pub(crate) mod common;
pub mod finite_game;
pub mod interval_box;
pub mod lp_farkas;
pub mod lp_farkas_interval;
pub mod lp_primal;
pub mod poly_identity;
pub mod rational_ldlt;
pub mod registry;
pub mod rules;
pub mod weight_patch_audit;
