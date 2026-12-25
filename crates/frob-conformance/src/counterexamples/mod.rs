#![deny(unsafe_code)]

//! Counterexample catalogue validation, gate resolution, deterministic negative-control
//! seeding, and PO-GAUNT-03 join (`N38b-05`, Appendix N.1, N.35, §38.11, §38.14, `GATE-GAUNT-01`).
//!
//! Single-reader architecture (`STD-TEST`): every read of `registry/counterexamples.toml`,
//! `registry/controls.toml`, and `registry/known_answers.toml` goes strictly through
//! `frob_core::testkit::registry::{Counterexamples, Controls, KnownAnswers}`.
//!
//! Determinism class D0; prints nothing (rule L-7); zero `unsafe`.

pub mod chapters;
pub mod join;
pub mod rerun;
pub mod rule_gates;
pub mod seed_files;
pub mod seeder;
pub mod validate;

use std::env;
use std::path::PathBuf;

use frob_core::testkit::registry;

pub use chapters::{
    CxChapter, PLAN_TIME_CX_CHAPTERS, PLAN_TIME_CX_COUNT, PLAN_TIME_CX_MAX_ID,
    PLAN_TIME_DIRECT_GATE_CX_COUNT, PLAN_TIME_KA_STATED_CONTROL_COUNT,
    PLAN_TIME_RULE_RESOLVED_CX_COUNT, PLAN_TIME_SAME_AS_COUNT, PLAN_TIME_WORD_ONLY_COUNT,
    PLAN_TIME_WORD_ONLY_IDS, RESERVED_NC_IDS, RESERVED_NC_NUMS, ShortcutKind, THESIS_FIXTURES,
    chapter_for_cx_num, classify_shortcut_text, control_kind_for_shortcut, cx_number,
    is_reserved_nc_num, reserved_nc_for_seed,
};
pub use join::{
    AuxiliaryRegistries, CERTIFIERS_PATH, JoinFinding, JoinOptions, JoinReport, RISKS_PATH,
    SAFETY_CATALOGUE_PATH, join_in_memory, join_tree,
};
pub use rule_gates::{
    RULE_GATES_PATH, RULE_GATES_SCHEMA, RuleGateEntry, RuleGates, RuleGatesError,
};
pub use seed_files::{
    COUNTEREXAMPLES_SCHEMA, SEED_FINDINGS_PATH, SEED_FINDINGS_SCHEMA, SEED_MAP_PATH,
    SEED_MAP_SCHEMA, SeedFileError, SeedFindingKind, SeedFindingRecord, SeedFindings, SeedMap,
    SeedMapEntry, merge_rows, serialize_counterexample, serialize_counterexamples_file,
};
pub use seeder::{
    SeedError, SeedInput, SeedOutput, derive_plant_suffix, extract_gate_ids_from_text,
    extract_plant_ids, is_plant_id_form, resolve_ka_gates, seed_in_memory, seed_tree,
};
pub use validate::{
    ChapterCount, CxValidationError, CxValidationOptions, CxValidationReport, PendingChapter,
    extract_pilot_ids, is_cx_obligation, is_fact_label, validate, validate_report,
};

/// Locate the active workspace or scratch root, honoring `FROB_SEED_ROOT` and
/// `FROB_CONFORMANCE_ROOT` before falling back to `frob_core::testkit::registry::root()`.
#[must_use]
pub fn workspace_root() -> PathBuf {
    for var in ["FROB_SEED_ROOT", "FROB_CONFORMANCE_ROOT"] {
        if let Some(ov) = env::var_os(var)
            && !ov.is_empty()
        {
            return PathBuf::from(ov);
        }
    }
    registry::root().expect("locate workspace root via franken-stack.lock")
}
