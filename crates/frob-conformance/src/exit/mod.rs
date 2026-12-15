#![deny(unsafe_code)]

//! Milestone exit tooling and registers (`N40-04`, `N41-01`, `N41-03`, `N40-35`, `N40-05`).
//!
//! - [`query`] & [`report`]: Milestone exit query over `registries/gates.toml`,
//!   `registries/milestones.toml`, `controls.toml`, and `pilots.toml`; blocking rules,
//!   recurring-gate freshness, variant records, nine-exit load table, and canonical D0
//!   Markdown/JSON (`frob.exitreport/1`) report writer (`N40-04`, `GATE-GAUNT-01`, `GATE-GAUNT-10`).
//! - [`open`]: Open-question register (`registries/open.toml`, schema `frob.open/1`),
//!   nine loader rules, append-only `registries/open.lock` (`frob.open.lock/1`),
//!   default-ADR writer (`docs/adr/templates/open-default.md`), `due(Mn)` query,
//!   all-defaults product summary (`K41-16`, `K41-17`), deterministic Markdown printout
//!   (`docs/delivery/open-questions.md`), and CLI driver for `--example open_questions`.
//! - [`risks`]: Risk register (`registries/risks.toml`, schema `frob.risk/1`), five loader
//!   rules + completeness + cross-register checks, growth/retirement rules, severity tally
//!   (with `X41-52` mutant `severity-tally-printed-rows-only`), exit review step (`frob.riskreview/1`,
//!   `N40-05` attached-check JSON), deterministic Markdown printout (`docs/delivery/risks.md`),
//!   and CLI driver for `--example risks`.

pub mod open;
pub mod query;
pub mod report;
pub mod risks;

pub use query::{
    BlockingItem, DueKillReport, DuePartReport, EXIT_REPORT_SCHEMA, EXPECTED_ADMISSION_LOAD,
    EXPECTED_CONVERGENCE_LOAD, EXPECTED_CONVERGENCE_PRINTED_TABLE, EXPECTED_EXIT_REREAD_COUNTS,
    EXPECTED_KILL_LOAD, ExitQueryError, ExitQueryOptions, ExitReport, ExitVerdict, KillDueCategory,
    LoadTable, NEXAR_KILL_IDS, PROGRAM_OMITTED_PARTS, STEP5_LATER_PARTS, UNSCHEDULED_GATES,
    UnscheduledGateEntry, VARIANT_RECORD_SCHEMA, VariantExcludedEntry, VariantGateEntry,
    VariantRecord, all_recurring_gate_ids, canonical_register_digest, compute_load_table,
    query_exit_in_memory, query_exit_tree,
};
pub use report::{
    EXIT_REPORT_RECEIPT_SCHEMA, WrittenExitReport, render_json, render_markdown,
    validate_exit_report_json, write_exit_report,
};
