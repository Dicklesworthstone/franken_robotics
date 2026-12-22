#![deny(unsafe_code)]

//! Gauntlet Tier G0: laws and self-tests (`BD-025`, `N38a-02`).
//!
//! Run as: `FROB_TEST_SEED=<seed> cargo test -p frob-conformance --test g0_laws -- <filter>`.
//! Builds on host with no device annex (`cuda` / `metal`).

use std::io::{self, Write as _};
use std::process::ExitCode;

use frob_conformance::status_accounting;
use frob_conformance::tiers::{
    FilterExtension, FilterResolution, TableError, TierTable, builtins, tier_main,
};

#[path = "g0/appendix_jl.rs"]
pub mod appendix_jl;
#[path = "g0/augur_gates.rs"]
pub mod augur_gates;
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
#[path = "support/ka_conventions_to_skeleton.rs"]
pub mod ka_conventions_to_skeleton;
#[path = "support/ka_decide.rs"]
pub mod ka_decide;
#[path = "g0/kinesis_cx.rs"]
pub mod kinesis_cx;
#[path = "g0/kinesis_gates.rs"]
pub mod kinesis_gates;
#[path = "g0/pilot_funding.rs"]
pub mod pilot_funding;
#[path = "support/register_known_answers.rs"]
pub mod register_known_answers;
#[path = "g0/sensorium_cx.rs"]
pub mod sensorium_cx;
#[path = "g0/sensorium_gates.rs"]
pub mod sensorium_gates;
#[path = "g0/sinew_cx.rs"]
pub mod sinew_cx;
#[path = "g0/skel_cx.rs"]
pub mod skel_cx;
#[path = "g0/spark_cx.rs"]
pub mod spark_cx;

// G0 uses a custom harness. Make the module filters used by the catalogue and
// known-answer scripts (`sensorium_cx`, `appendix_jl`) work without treating
// arbitrary substrings as test selections.
// A fallback runs only after exact IDs, row filters and existing extensions.
const CX_CHAPTERS: FilterExtension = FilterExtension {
    name: "counterexample_chapters",
    prefix: "",
    resolve: |filter, args, table| {
        let is_module = table.entries().iter().any(|entry| {
            entry
                .id
                .rsplit_once("::")
                .is_some_and(|(module, _)| module == filter)
        });
        if !args.is_empty() || (filter != "cx" && !filter.ends_with("_cx") && !is_module) {
            return Err(format!(
                "unknown G0 filter or extra arguments: {filter} {args:?}"
            ));
        }
        let entry_ids = table
            .entries()
            .iter()
            .filter(|entry| {
                if let Some((chapter, _)) = entry.id.rsplit_once("::") {
                    filter == chapter || (filter == "cx" && chapter.ends_with("_cx"))
                } else {
                    filter == "cx" && entry.id.starts_with("law:cx_")
                }
            })
            .map(|entry| entry.id.to_owned())
            .collect();
        Ok(FilterResolution {
            entry_ids,
            count_override: None,
        })
    },
};

fn g0_table() -> Result<TierTable, TableError> {
    builtins::g0_table()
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
        .and_then(augur_gates::extend)
        .and_then(kinesis_cx::extend)
        .and_then(kinesis_gates::extend)
        .and_then(pilot_funding::extend)
        .and_then(sensorium_cx::extend)
        .and_then(sensorium_gates::extend)
        .and_then(skel_cx::extend)
        .and_then(sinew_cx::extend)
        .and_then(spark_cx::extend)
        .and_then(ka_conventions_to_skeleton::extend_g0)
        .and_then(ka_decide::extend_g0)
        // `with_extensions` appends, so the table's own extensions must not be passed again.
        .and_then(|table| table.with_extensions(&[CX_CHAPTERS]))
}

fn main() -> ExitCode {
    match g0_table() {
        Ok(table) => tier_main(&table),
        Err(err) => {
            let _ = writeln!(io::stderr(), "g0_laws table error: {err}");
            ExitCode::from(101)
        }
    }
}
