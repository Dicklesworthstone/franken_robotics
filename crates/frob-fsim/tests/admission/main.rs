#![forbid(unsafe_code)]
#![allow(clippy::print_stdout)] // admission records quote the printed measurements

//! Admission tests of FrankenSim routines against answers this project derives itself: one module
//! per gate. Run a gate alone with `cargo test -p frob-fsim --test admission int_fsim_05`.

// The oracle belongs to `frob-conformance`, a layer above this crate, so its source is included
// here instead of adding a dependency upwards. It uses only `frob_core` and `fs_math`.
#[allow(dead_code)] // the sibling test needs only part of the oracle
#[path = "../../../frob-conformance/src/oracles/planar_chord.rs"]
mod planar_chord;
#[path = "../../../frob-conformance/src/oracles/planar_chord_planted.rs"]
mod planar_chord_planted;

mod record;

mod int_fsim_02;
mod int_fsim_03;
mod int_fsim_05;
#[cfg(all(feature = "geometry", feature = "actuation", feature = "optimize"))]
mod int_fsim_08;
#[cfg(all(feature = "actuation", feature = "optimize"))]
mod int_fsim_09;
#[cfg(all(feature = "actuation", feature = "optimize"))]
mod int_fsim_10;
