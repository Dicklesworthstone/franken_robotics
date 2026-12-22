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

use frob_conformance::control_matrix;
use frob_conformance::fixtures::shortcuts;
use frob_conformance::tiers::{
    TableError, TierTable, builtins, runner::tier_main_with_peers, stance,
};

#[path = "support/adopted.rs"]
mod adopted;
#[path = "support/algebra.rs"]
mod algebra;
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
#[path = "support/construction_orbits.rs"]
mod construction_orbits;
#[path = "support/construction_scaling.rs"]
mod construction_scaling;
#[path = "support/ka_conventions_to_skeleton.rs"]
mod ka_conventions_to_skeleton;
#[path = "support/ka_decide.rs"]
mod ka_decide;
#[path = "support/ka_doctrine.rs"]
pub mod ka_doctrine;
#[path = "support/ka_part0_8_controls.rs"]
mod ka_part0_8_controls;

fn tables() -> Result<(TierTable, [TierTable; 5]), TableError> {
    let g1 = builtins::g1_table()
        .and_then(algebra::extend)
        .and_then(c01::extend)
        .and_then(c05::extend)
        .and_then(c12::extend)
        .and_then(c15::extend)
        .and_then(construction_mechanics::extend)
        .and_then(construction_missions::extend)
        .and_then(construction_orbits::extend)
        .and_then(construction_monitors::extend)
        .and_then(construction_scaling::extend)
        .and_then(ka_doctrine::extend)
        .and_then(ka_conventions_to_skeleton::extend_g1)
        .and_then(ka_decide::extend_g1)
        .and_then(ka_part0_8_controls::extend)
        .and_then(stance::extend)
        .and_then(shortcuts::extend)
        .and_then(adopted::extend)
        .and_then(control_matrix::extend_g1_table)?;
    let g0 = builtins::g0_table()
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
        .and_then(ka_conventions_to_skeleton::extend_g0)
        .and_then(ka_decide::extend_g0)?;
    let g2 = builtins::g2_table()
        .and_then(c14::extend)
        .and_then(ka_doctrine::extend)
        .and_then(ka_conventions_to_skeleton::extend_g2)
        .and_then(ka_decide::extend_g2)
        .and_then(stance::extend_parity)?;
    let g3 = builtins::g3_table()
        .and_then(c02::extend)
        .and_then(construction_mechanics::extend)
        .and_then(construction_monitors::extend)
        .and_then(construction_scaling::extend)
        .and_then(ka_conventions_to_skeleton::extend_g3)
        .and_then(ka_decide::extend_g3)?;
    let g4 = builtins::g4_table().and_then(ka_conventions_to_skeleton::extend_g4)?;
    let g5 = builtins::g5_table().and_then(ka_conventions_to_skeleton::extend_g5)?;
    Ok((g1, [g0, g2, g3, g4, g5]))
}

fn main() -> ExitCode {
    match tables() {
        Ok((table, peers)) => tier_main_with_peers(&table, &peers),
        Err(err) => {
            let _ = writeln!(io::stderr(), "g1_known_answers table error: {err}");
            ExitCode::from(101)
        }
    }
}
