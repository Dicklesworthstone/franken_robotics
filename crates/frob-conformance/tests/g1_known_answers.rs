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
use frob_conformance::control_runner::augur;
use frob_conformance::fixtures::shortcuts;
use frob_conformance::tiers::{
    TableError, TierTable, builtins, runner::tier_main_with_peers, stance,
};

#[path = "support/actuator_gates.rs"]
mod actuator_gates;
#[path = "support/adopted.rs"]
mod adopted;
#[path = "support/algebra.rs"]
mod algebra;
#[path = "support/construction_orbits.rs"]
mod construction_orbits;
#[path = "support/g0_table.rs"]
pub mod g0_table;
#[path = "support/ka_doctrine.rs"]
pub mod ka_doctrine;
#[path = "support/ka_part0_8_controls.rs"]
mod ka_part0_8_controls;
#[path = "support/lean_admission.rs"]
mod lean_admission;

use g0_table::{
    c01, c02, c05, c12, c14, c15, construction_mechanics, construction_missions,
    construction_monitors, construction_scaling, ka_conventions_to_skeleton, ka_decide,
};

fn tables() -> Result<(TierTable, [TierTable; 5]), TableError> {
    let g1 = builtins::g1_table()
        .and_then(algebra::extend)
        .and_then(c01::extend)
        .and_then(c05::extend)
        .and_then(c12::extend)
        .and_then(c15::extend)
        .and_then(construction_mechanics::extend)
        .and_then(actuator_gates::extend)
        .and_then(construction_missions::extend)
        .and_then(construction_orbits::extend)
        .and_then(construction_monitors::extend)
        .and_then(construction_scaling::extend)
        .and_then(ka_doctrine::extend)
        .and_then(ka_conventions_to_skeleton::extend_g1)
        .and_then(ka_decide::extend_g1)
        .and_then(ka_part0_8_controls::extend)
        .and_then(augur::extend)
        .and_then(frob_conformance::control_runner::lemma::extend)
        .and_then(frob_conformance::control_runner::admission::extend)
        .and_then(frob_conformance::control_runner::workspace::extend)
        .and_then(frob_conformance::control_runner::weights::extend)
        .and_then(lean_admission::extend)
        .and_then(stance::extend)
        .and_then(shortcuts::extend)
        .and_then(adopted::extend)
        .and_then(control_matrix::extend_g1_table)?;
    let g0 = g0_table::table()?;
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
