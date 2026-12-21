#![deny(unsafe_code)]

//! Gauntlet Tier G4: chaos and fault injection (`BD-025`, `N38a-02`).
//!
//! Run as: `FROB_TEST_SEED=<seed> cargo test -p frob-conformance --test g4_chaos -- <filter>`.

use std::io::{self, Write as _};
use std::process::ExitCode;

use frob_conformance::tiers::{builtins, tier_main};

#[path = "support/ka_conventions_to_skeleton.rs"]
mod ka_conventions_to_skeleton;

fn main() -> ExitCode {
    match builtins::g4_table().and_then(ka_conventions_to_skeleton::extend_g4) {
        Ok(table) => tier_main(&table),
        Err(err) => {
            let _ = writeln!(io::stderr(), "g4_chaos table error: {err}");
            ExitCode::from(101)
        }
    }
}
