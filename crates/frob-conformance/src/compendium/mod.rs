//! Mathematics compendium exact oracle library and registry validator (`N12-41`).
//!
//! Independent, exact reference implementations for Appendix D formulas live here
//! inside `frob-conformance` (layer 7); no production crate may depend on this module,
//! and no oracle value is regenerated from candidate production code.

pub mod d1;
pub mod d10;
pub mod d3;
pub mod d4;
pub mod d5;
pub mod d6;
pub mod d7;
pub mod d8;
pub mod d9;
pub mod rat;
pub mod registry;
