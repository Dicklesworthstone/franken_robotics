#![deny(unsafe_code)]

//! Gauntlet Tier G2: parity with pinned oracles (`BD-025`, `N38a-02`).
//!
//! Run as: `FROB_TEST_SEED=<seed> cargo test -p frob-conformance --test g2_parity -- <filter>`.

use std::io::{self, Write as _};
use std::process::ExitCode;

use frob_conformance::tiers::{builtins, stance, tier_main};

#[path = "support/c14.rs"]
pub mod c14;
#[path = "support/ka_conventions_to_skeleton.rs"]
mod ka_conventions_to_skeleton;
#[path = "support/ka_decide.rs"]
mod ka_decide;
#[path = "support/ka_doctrine.rs"]
pub mod ka_doctrine;

fn main() -> ExitCode {
    match builtins::g2_table()
        .and_then(c14::extend)
        .and_then(ka_doctrine::extend)
        .and_then(ka_conventions_to_skeleton::extend_g2)
        .and_then(ka_decide::extend_g2)
        .and_then(stance::extend_parity)
    {
        Ok(table) => tier_main(&table),
        Err(err) => {
            let _ = writeln!(io::stderr(), "g2_parity table error: {err}");
            ExitCode::from(101)
        }
    }
}
