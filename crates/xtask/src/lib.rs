//! Workspace verification library for FrankenRobotics (`xtask`).
//!
//! Holds the compiled workspace tables and rule validators consumed by the
//! six `xtask` subcommands (`check-layers`, `check-deps`, `check-unsafe`,
//! `check-generated`, `check-contracts`, `check-stack`).

pub mod assembly;
pub mod check_contracts;
pub mod check_deps;
pub mod check_deps_airlock;
pub mod check_deps_cert;
pub mod check_deps_exception;
pub mod check_deps_ground;
pub mod check_deps_json;
pub mod check_deps_spark;
pub mod check_deps_standalone;
pub mod check_generated;
pub mod check_layers;
pub mod check_unsafe;
pub mod cli;
pub mod crate_map;
pub mod e2e_runner;
pub mod generate;
pub mod inversions;
pub mod metadata;
pub mod report;
pub mod schema_keys;
pub mod stack;
pub mod status_table;
pub mod workspaces;

// Share pure source with frob-conformance without linking the crate.
#[path = "../../frob-conformance/src/bets.rs"]
pub mod bets;
#[path = "../../frob-conformance/src/catalogue.rs"]
pub mod conformance_catalogue;
#[path = "../../frob-conformance/src/controls_print.rs"]
pub mod conformance_controls_print;
#[path = "../../frob-conformance/src/principles/register.rs"]
pub mod conformance_principles;
#[path = "../../frob-conformance/src/register/print.rs"]
mod conformance_register_print;
#[path = "../../frob-conformance/src/e2e/json.rs"]
pub mod e2e_json;
#[path = "../../frob-conformance/src/register/claim_ids.rs"]
pub mod gate_claim_ids;
#[path = "../../frob-conformance/src/review_log.rs"]
pub mod review_log;
#[path = "."]
pub(crate) mod tenfold {
    #[path = "../../frob-conformance/src/tenfold/stratum.rs"]
    pub(crate) mod stratum;
}
