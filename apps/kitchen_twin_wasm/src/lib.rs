//! Digital twins of the /kitchen demo's powered fixtures.
//!
//! Each twin is stepped by FrankenSim's own appliance physics. `kitchen_appliance` and
//! `kitchen_food` below are fs-cli's source files, compiled unchanged, as FrankenSim's kitchen-lab
//! `engine-run` compiles them for the browser. What this crate adds is the stepping: one model
//! per placed fixture, advanced as the kitchen runs, with the crew's actions (burner settings,
//! what goes into a pot) as inputs.
//!
//! - [`hob::step_pot`]: a pot on one open-top gas burner of a range, or carried off it. It is the
//!   step of FrankenSim's `run_hob_day` (ASTM F1521 range-top grade): the GRI-Mech 3.0 burner's
//!   heat into the pot bottom, the lid and side-wall losses, IF97 water, and steam once the pot is
//!   at the boil. The kitchen owns what is in the pot, so the step is stateless; only the burner,
//!   whose probe flame is costly to solve, is kept ([`hob::Burner`]). A test holds it to `run_day`.
//! - [`combi::Combi`]: a combination oven, FrankenSim's `Oven` (fan-stirred cavity, thermostat,
//!   steam generator and IF97 steam books) fitted as FrankenSim's cook-yield fits it to the ASTM
//!   F2861 record of a measured 22.4 kW, twelve-pan electric combi.

#![forbid(unsafe_code)]
// fs-cli's modules carry the CLI's wrappers and grades, which the twins do not call.
#![allow(dead_code, clippy::all)]

#[path = "../../../../frankensim/crates/fs-cli/src/kitchen_appliance.rs"]
pub mod kitchen_appliance;
#[path = "../../../../frankensim/crates/fs-cli/src/kitchen_food.rs"]
pub mod kitchen_food;

pub mod combi;
pub mod hob;

#[cfg(target_arch = "wasm32")]
mod web;
