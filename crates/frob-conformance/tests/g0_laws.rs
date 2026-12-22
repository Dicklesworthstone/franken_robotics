#![deny(unsafe_code)]

//! Gauntlet Tier G0: laws and self-tests (`BD-025`, `N38a-02`).
//!
//! Run as: `FROB_TEST_SEED=<seed> cargo test -p frob-conformance --test g0_laws -- <filter>`.
//! Builds on host with no device annex (`cuda` / `metal`).

use std::io::{self, Write as _};
use std::process::ExitCode;

use frob_conformance::tiers::tier_main;

#[path = "support/g0_table.rs"]
pub mod g0_table;

fn main() -> ExitCode {
    match g0_table::table() {
        Ok(table) => tier_main(&table),
        Err(err) => {
            let _ = writeln!(io::stderr(), "g0_laws table error: {err}");
            ExitCode::from(101)
        }
    }
}
