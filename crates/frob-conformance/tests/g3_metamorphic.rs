#![deny(unsafe_code)]

//! Gauntlet Tier G3: metamorphic relations (`BD-025`, `N38a-02`).
//!
//! Run as: `FROB_TEST_SEED=<seed> cargo test -p frob-conformance --test g3_metamorphic -- <filter>`.

use std::io::{self, Write as _};
use std::process::ExitCode;

use frob_conformance::tiers::{builtins, tier_main};

#[path = "support/c02.rs"]
mod c02;
#[path = "support/construction_mechanics.rs"]
mod construction_mechanics;
#[path = "support/construction_monitors.rs"]
mod construction_monitors;
#[path = "support/construction_scaling.rs"]
mod construction_scaling;

fn main() -> ExitCode {
    match builtins::g3_table()
        .and_then(c02::extend)
        .and_then(construction_mechanics::extend)
        .and_then(construction_monitors::extend)
        .and_then(construction_scaling::extend)
    {
        Ok(table) => tier_main(&table),
        Err(err) => {
            let _ = writeln!(io::stderr(), "g3_metamorphic table error: {err}");
            ExitCode::from(101)
        }
    }
}
