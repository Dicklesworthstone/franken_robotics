#![deny(unsafe_code)]

//! Gauntlet Tier G3: metamorphic relations (`BD-025`, `N38a-02`).
//!
//! Run as: `FROB_TEST_SEED=<seed> cargo test -p frob-conformance --test g3_metamorphic -- <filter>`.

use std::io::{self, Write as _};
use std::process::ExitCode;

use frob_conformance::tiers::tier_main;

#[path = "support/g3_table.rs"]
mod g3_table;

fn main() -> ExitCode {
    match g3_table::table() {
        Ok(table) => tier_main(&table),
        Err(err) => {
            let _ = writeln!(io::stderr(), "g3_metamorphic table error: {err}");
            ExitCode::from(101)
        }
    }
}
