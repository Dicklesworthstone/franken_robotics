#![deny(unsafe_code)]

//! Gauntlet Tier G1: known answers (`BD-025`, `N38a-02`).
//!
//! Run as: `FROB_TEST_SEED=<seed> cargo test -p frob-conformance --test g1_known_answers -- <filter>`.
//! Builds on host with no device annex (`cuda` / `metal`).
//! Use `due:M1` for a cumulative run across tiers, or `ch:20`, `site:host`,
//! `gate:GATE-GAUNT-02` or `ka:KA-037` for a registry subset. A bare KA
//! number and a fully qualified entry id still select the direct carrier.

use std::io::{self, Write as _};
use std::process::ExitCode;

use frob_conformance::tiers::runner::tier_main_with_peers;

#[path = "support/g1_table.rs"]
pub mod g1_table;

fn main() -> ExitCode {
    match g1_table::tables() {
        Ok((table, peers)) => tier_main_with_peers(&table, &peers),
        Err(err) => {
            let _ = writeln!(io::stderr(), "g1_known_answers table error: {err}");
            ExitCode::from(101)
        }
    }
}
