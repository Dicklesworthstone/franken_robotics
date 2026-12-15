#![deny(unsafe_code)]

//! Gauntlet Tier G1: known answers (`BD-025`, `N38a-02`).
//!
//! Run as: `FROB_TEST_SEED=<seed> cargo test -p frob-conformance --test g1_known_answers -- <filter>`.
//! Builds on host with no device annex (`cuda` / `metal`).

use std::io::{self, Write as _};
use std::process::ExitCode;

use frob_conformance::tiers::{builtins, tier_main};

#[path = "support/c01.rs"]
pub mod c01;
#[path = "support/c05.rs"]
pub mod c05;
#[path = "support/c12.rs"]
pub mod c12;
#[path = "support/c15.rs"]
pub mod c15;
#[path = "support/ka_doctrine.rs"]
pub mod ka_doctrine;

fn main() -> ExitCode {
    match builtins::g1_table()
        .and_then(c01::extend)
        .and_then(c05::extend)
        .and_then(c12::extend)
        .and_then(c15::extend)
        .and_then(ka_doctrine::extend)
    {
        Ok(table) => tier_main(&table),
        Err(err) => {
            let _ = writeln!(io::stderr(), "g1_known_answers table error: {err}");
            ExitCode::from(101)
        }
    }
}
