#![deny(unsafe_code)]

//! Gauntlet Tier G0: laws and self-tests (`BD-025`, `N38a-02`).
//!
//! Run as: `FROB_TEST_SEED=<seed> cargo test -p frob-conformance --test g0_laws -- <filter>`.
//! Builds on host with no device annex (`cuda` / `metal`).

use std::io::{self, Write as _};
use std::process::ExitCode;

use frob_conformance::status_accounting;
use frob_conformance::tiers::{builtins, tier_main};

#[path = "g0/appendix_jl.rs"]
pub mod appendix_jl;
#[path = "support/c01.rs"]
pub mod c01;
#[path = "support/c02.rs"]
mod c02;
#[path = "support/c05.rs"]
pub mod c05;
#[path = "support/c12.rs"]
pub mod c12;
#[path = "support/c14.rs"]
pub mod c14;
#[path = "support/c15.rs"]
pub mod c15;
#[path = "support/construction_cayley.rs"]
mod construction_cayley;
#[path = "support/construction_contact.rs"]
mod construction_contact;
#[path = "support/construction_mechanics.rs"]
mod construction_mechanics;
#[path = "support/construction_missions.rs"]
mod construction_missions;
#[path = "support/construction_monitors.rs"]
mod construction_monitors;
#[path = "support/construction_scaling.rs"]
mod construction_scaling;
#[path = "support/cx_constructions.rs"]
pub mod cx_constructions;
#[path = "support/cx_conventions.rs"]
pub mod cx_conventions;
#[path = "support/cx_doctrine.rs"]
pub mod cx_doctrine;
#[path = "support/cx_marrow.rs"]
pub mod cx_marrow;
#[path = "support/delivery_known_answers.rs"]
pub mod delivery_known_answers;
#[path = "g0/kinesis_cx.rs"]
pub mod kinesis_cx;
#[path = "support/register_known_answers.rs"]
pub mod register_known_answers;
#[path = "g0/sensorium_cx.rs"]
pub mod sensorium_cx;
#[path = "g0/sinew_cx.rs"]
pub mod sinew_cx;
#[path = "g0/skel_cx.rs"]
pub mod skel_cx;
#[path = "g0/spark_cx.rs"]
pub mod spark_cx;

fn main() -> ExitCode {
    match builtins::g0_table()
        .and_then(c01::extend)
        .and_then(c02::extend)
        .and_then(c05::extend)
        .and_then(c12::extend)
        .and_then(c14::extend)
        .and_then(c15::extend)
        .and_then(construction_mechanics::extend)
        .and_then(construction_missions::extend)
        .and_then(construction_scaling::extend)
        .and_then(construction_cayley::extend)
        .and_then(construction_contact::extend)
        .and_then(construction_monitors::extend)
        .and_then(cx_doctrine::extend)
        .and_then(cx_conventions::extend)
        .and_then(cx_marrow::extend)
        .and_then(cx_constructions::extend)
        .and_then(status_accounting::extend_g0_table)
        .and_then(register_known_answers::extend)
        .and_then(delivery_known_answers::extend_g0_table)
        .and_then(appendix_jl::extend)
        .and_then(kinesis_cx::extend)
        .and_then(sensorium_cx::extend)
        .and_then(skel_cx::extend)
        .and_then(sinew_cx::extend)
        .and_then(spark_cx::extend)
    {
        Ok(table) => tier_main(&table),
        Err(err) => {
            let _ = writeln!(io::stderr(), "g0_laws table error: {err}");
            ExitCode::from(101)
        }
    }
}
