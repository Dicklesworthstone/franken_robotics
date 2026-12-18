#![forbid(unsafe_code)]

//! Design optimization, lineage bisection, selecting-rung retention, item-bank
//! defensive-mixture estimation, and controller-budget curve-fit guards (§28).
//!
//! Determinism class `D1`; zero `unsafe`; zero stdout/stderr printing (rule L-7).

pub mod curve_fit;
pub mod item_bank;
pub mod lineage;
pub mod selecting_rung;
