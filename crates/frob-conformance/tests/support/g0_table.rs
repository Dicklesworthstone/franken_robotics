//! The G0 table, shared by `g0_laws` and the G1 runner.
//!
//! `g1_known_answers` runs the known answers of tier G0 through this table. It used to keep a list
//! of its own, which missed the delivery chapters, so due rows with passing tests were `unbound`.

#[path = "../g0/appendix_jl.rs"]
pub mod appendix_jl;
#[path = "../g0/augur_gates.rs"]
pub mod augur_gates;
#[path = "c01.rs"]
pub mod c01;
#[path = "c02.rs"]
pub mod c02;
#[path = "c05.rs"]
pub mod c05;
#[path = "c12.rs"]
pub mod c12;
#[path = "c14.rs"]
pub mod c14;
#[path = "c15.rs"]
pub mod c15;
#[path = "construction_cayley.rs"]
pub mod construction_cayley;
#[path = "construction_contact.rs"]
pub mod construction_contact;
#[path = "construction_mechanics.rs"]
pub mod construction_mechanics;
#[path = "construction_missions.rs"]
pub mod construction_missions;
#[path = "construction_monitors.rs"]
pub mod construction_monitors;
#[path = "construction_scaling.rs"]
pub mod construction_scaling;
#[path = "cx_constructions.rs"]
pub mod cx_constructions;
#[path = "cx_conventions.rs"]
pub mod cx_conventions;
#[path = "cx_doctrine.rs"]
pub mod cx_doctrine;
#[path = "cx_marrow.rs"]
pub mod cx_marrow;
#[path = "delivery_known_answers.rs"]
pub mod delivery_known_answers;
#[path = "ka_conventions_to_skeleton.rs"]
pub mod ka_conventions_to_skeleton;
#[path = "ka_decide.rs"]
pub mod ka_decide;
#[path = "../g0/kinesis_cx.rs"]
pub mod kinesis_cx;
#[path = "../g0/kinesis_gates.rs"]
pub mod kinesis_gates;
#[path = "../g0/lemma_gates.rs"]
pub mod lemma_gates;
#[path = "../g0/pilot_funding.rs"]
pub mod pilot_funding;
#[path = "register_known_answers.rs"]
pub mod register_known_answers;
#[path = "../g0/sensorium_cx.rs"]
pub mod sensorium_cx;
#[path = "../g0/sensorium_gates.rs"]
pub mod sensorium_gates;
#[path = "../g0/sinew_cx.rs"]
pub mod sinew_cx;
#[path = "../g0/skel_cx.rs"]
pub mod skel_cx;
#[path = "../g0/spark_cx.rs"]
pub mod spark_cx;

use frob_conformance::status_accounting;
use frob_conformance::tiers::{FilterExtension, FilterResolution, TableError, TierTable, builtins};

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

pub fn table() -> Result<TierTable, TableError> {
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
        .and_then(lemma_gates::extend)
        .and_then(frob_conformance::control_runner::lemma::extend)
        .and_then(frob_conformance::control_runner::admission::extend)
        .and_then(frob_conformance::control_runner::workspace::extend)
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
