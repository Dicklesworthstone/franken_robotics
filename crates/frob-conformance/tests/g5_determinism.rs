#![deny(unsafe_code)]

//! Gauntlet Tier G5: determinism lanes (`BD-025`, `N38a-02`).
//!
//! Run as: `FROB_TEST_SEED=<seed> cargo test -p frob-conformance --test g5_determinism -- <filter>`.

use std::io::{self, Write as _};
use std::process::ExitCode;

use frob_conformance::tiers::{builtins, tier_main};

#[path = "support/construction_monitors.rs"]
mod construction_monitors;
#[path = "support/ka_conventions_to_skeleton.rs"]
mod ka_conventions_to_skeleton;

fn main() -> ExitCode {
    match builtins::g5_table()
        .and_then(ka_conventions_to_skeleton::extend_g5)
        .and_then(construction_monitors::extend)
        .and_then(frob_conformance::control_runner::augur::extend)
        .and_then(frob_conformance::control_runner::workspace::extend)
    {
        Ok(table) => tier_main(&table),
        Err(err) => {
            let _ = writeln!(io::stderr(), "g5_determinism table error: {err}");
            ExitCode::from(101)
        }
    }
}
