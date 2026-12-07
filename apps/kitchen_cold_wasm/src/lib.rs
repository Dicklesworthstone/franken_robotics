//! Digital twins of the /kitchen demo's cold chain.
//!
//! The `kitchen_*` modules below are fs-cli's source files, compiled unchanged, the same set
//! FrankenSim's kitchen-lab `engine-run` compiles for the browser. What this crate adds is the live
//! stepping: one model per placed fixture, advanced as the kitchen runs, with the crew's actions
//! (door openings, food going in and out) as inputs.
//!
//! - [`rooms::ColdRoom`]: a walk-in or a reach-in. FrankenSim's `kitchen_cold` resolves the room
//!   (`room_model`: air and structure capacity, panel and slab conductances, thermostat band,
//!   fans, defrost schedule); its own implicit evaporator (`thermostat`) and the `fs-airflow`
//!   Gosney-Olama doorway take the step, with the `fs-multiphase` Peng-Robinson cycle for the
//!   compressor and the `kitchen_food` porous bodies for the stock. A test holds the live step to
//!   `kitchen_cold`'s own `planned_step`.
//! - [`ice::IceMachine`]: the cuber of `kitchen_cold`'s ice-machine section, the `fs-multiphase`
//!   `IceHarvesterComponent` cycle over the Choi-Okos enthalpy from inlet water to ice, with a bin.
//! - [`chiller::BlastChiller`]: the blast chiller of `kitchen_cooling`: a cabinet air node on a
//!   `fs-airflow` lumped cooling-coil card with its thermostat.

#![forbid(unsafe_code)]
// fs-cli's modules carry the CLI's wrappers, reports and grades, which the twins do not call.
#![allow(dead_code, unused_imports, clippy::all)]

#[path = "../../../../frankensim/crates/fs-cli/src/cli_output.rs"]
mod cli_output;
use cli_output::{
    CommandOutput, Diagnostic, MAX_PROJECT_BYTES, OutputMode, RESULT_SCHEMA, escape_text, exit,
    push_json_string, refusal,
};

#[path = "../../../../frankensim/crates/fs-cli/src/json_read.rs"]
mod json_read;
#[path = "../../../../frankensim/crates/fs-cli/src/kitchen_appliance.rs"]
pub mod kitchen_appliance;
#[path = "../../../../frankensim/crates/fs-cli/src/kitchen_capex_demand.rs"]
mod kitchen_capex_demand;
#[path = "../../../../frankensim/crates/fs-cli/src/kitchen_cold.rs"]
pub mod kitchen_cold;
#[path = "../../../../frankensim/crates/fs-cli/src/kitchen_cook_yield.rs"]
mod kitchen_cook_yield;
#[path = "../../../../frankensim/crates/fs-cli/src/kitchen_cooling.rs"]
pub mod kitchen_cooling;
#[path = "../../../../frankensim/crates/fs-cli/src/kitchen_delivery.rs"]
mod kitchen_delivery;
#[path = "../../../../frankensim/crates/fs-cli/src/kitchen_food.rs"]
pub mod kitchen_food;
#[path = "../../../../frankensim/crates/fs-cli/src/kitchen_heat.rs"]
mod kitchen_heat;
#[path = "../../../../frankensim/crates/fs-cli/src/kitchen_ops.rs"]
mod kitchen_ops;
#[path = "../../../../frankensim/crates/fs-cli/src/kitchen_run.rs"]
pub mod kitchen_run;
#[path = "../../../../frankensim/crates/fs-cli/src/kitchen_rush.rs"]
mod kitchen_rush;
#[path = "../../../../frankensim/crates/fs-cli/src/kitchen_vent.rs"]
mod kitchen_vent;
#[path = "../../../../frankensim/crates/fs-cli/src/kitchen_whatif.rs"]
mod kitchen_whatif;

pub mod chiller;
pub mod ice;
pub mod rooms;

#[cfg(target_arch = "wasm32")]
mod web;
