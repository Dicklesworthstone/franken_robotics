#![deny(unsafe_code)]

//! Milestone exit tooling and registers (`N40-04`, `N38b-03`, `N41-01`, `N41-03`, `N40-35`, `N40-05`, `N40-07`).
//!
//! - [`close_audit`]: Close audit over tracker exports and per-bead logs (`N38b-03`,
//!   `GATE-GAUNT-01`, `CX-002`): closed six-type close-reason vocabulary, own test,
//!   own output (`gate-record` only), no self-closure, shared reason/output detection,
//!   burst warnings (`> 5` closes in 60 s), strict `export-format-unreadable` errors,
//!   canonical D0 JSON (`frob.close-audit/1`), and `N40-05` §5a attached-check output.
//! - [`firewall`]: Dependency firewall at each milestone exit (`N40-07`, §43.2, `KA-866`,
//!   `KA-867`, `RC-22`, `RC-23`, `RC-24`): rendered nine-row by-milestone view from
//!   `franken-stack.lock` + `registries/milestones.toml`, per-exit admission parts, six-step
//!   graph/delegation/first-use/missing-route/M7-freeze check, and `"Foundations"` section.
//! - [`query`] & [`report`]: Milestone exit query over `registries/gates.toml`,
//!   `registries/milestones.toml`, `controls.toml`, and `pilots.toml`; blocking rules,
//!   recurring-gate freshness, variant records, nine-exit load table, and canonical D0
//!   Markdown/JSON (`frob.exitreport/1`) report writer (`N40-04`, `GATE-GAUNT-01`, `GATE-GAUNT-10`).
//! - [`open`]: Open-question register (`registries/open.toml`, schema `frob.open/1`),
//!   ten loader rules, append-only `registries/open.lock` (`frob.open.lock/1`),
//!   default-ADR writer (`docs/adr/templates/open-default.md`), `due(Mn)` query,
//!   all-defaults product summary (`K41-16`, `K41-17`), deterministic Markdown printout
//!   (`docs/delivery/open-questions.md`), and CLI driver for `--example open_questions`.
//! - [`owner_input`]: Owner-input calendar (`[[owner_input]]` of `registries/open.toml`): which
//!   question is put to the owner at which milestone, and the exit check `owner-calendar` (`N40-35`).
//! - [`risks`]: Risk register (`registries/risks.toml`, schema `frob.risk/1`), five loader
//!   rules + completeness + cross-register checks, growth/retirement rules, severity tally
//!   (with `X41-52` mutant `severity-tally-printed-rows-only`), exit review step (`frob.riskreview/1`,
//!   `N40-05` attached-check JSON), deterministic Markdown printout (`docs/delivery/risks.md`),
//!   and CLI driver for `--example risks`.

pub mod close_audit;
pub mod fallback_exits;
pub mod firewall;
pub mod open;
pub mod owner_input;
pub mod premortem;
pub mod query;
pub mod report;
pub mod review;
pub mod risks;

pub use close_audit::{
    ATTACHED_CHECK_ID as CLOSE_AUDIT_CHECK_ID, BURST_MAX_CLOSES, BURST_WINDOW_MS, BeadLogEntry,
    CLOSE_AUDIT_SCHEMA, CloseAuditFinding, CloseAuditOptions, CloseAuditReport, CloseReasonKind,
    DEFAULT_BEAD_LOGS_DIR, DEFAULT_EXPORT_PATH, DEFAULT_REPORT_PATH, ExportFormatError,
    ExportedBead, OutputRef, ParsedCloseReason, ReceiptControlOutcome, ReceiptRecord,
    SharedOutputGroup, SharedReasonGroup, TestCatalog, audit_export_file, audit_export_str,
    normalize_close_reason, parse_bead_log_ndjson, parse_export_str, parse_rfc3339_ms,
    parse_typed_close_reason, write_close_audit_report,
};
pub use fallback_exits::{
    ALL_DEFAULTS_LIMITS, ALL_DEFAULTS_MILESTONES, AllDefaultsReport, BetCoverageReport,
    BetCoverageStatus, ChainRehearsalOutcome, EXPECTED_FALLBACK_EXIT_COUNT,
    EXPECTED_REHEARSAL_COUNT, FallbackRowId, M2_NO_GPU_VARIANT_GATES, M3_NO_GPU_INHERITED_GATES,
    M4_NO_FAMILY_VARIANT_GATES, REASON_DEVICE_ONLY_GATE_IN_M2,
    REASON_FALLBACK_EXIT_WITHOUT_DECISION, REASON_KILL_DECISION_WITHOUT_RECEIPT, REHEARSAL_COMMIT,
    REHEARSAL_RECEIPT, RehearsalOutcome, canonical_fallback_exit_rows, check_bet_coverage,
    is_cpu_tier_token, is_device_only_gate, is_device_tier_token, is_m0_ledger_group,
    ledger_group_for_kill, load_or_fixture_m2_no_gpu_variant, load_or_fixture_m4_no_family_variant,
    plant_device_only_gate_in_m2, rehearsal_summary_json, rehearse_all_defaults,
    rehearse_chain_m2_then_m3, rehearse_chain_m4_then_m7, rehearse_m1_schedule_gate_exception,
    rehearse_row, rehearse_row_without_receipt, strip_m1_ledger_groups,
    validate_fallback_exit_table,
};

pub use firewall::{
    CampaignRunRecord, CargoMetadataGraph, DELEGATED_NEVER_INHERITED_SCHEMA,
    DelegatedAdmissionFinding, DelegatedCoveringRecord, DelegatedNeverInherited,
    EXIT_FIREWALL_SCHEMA, FSIM_AIRLOCK_GROUPS, FirewallEvalOptions, FirewallExitReport,
    FirewallFinding, FirewallUse, FirewallViewEntry, FirewallViewRow, FoundationLockRow,
    FreezeRecord, GateStatusSnapshot, GitRepoHistory, KIND_ADMISSION_INHERITED, KIND_DIRTY_SIBLING,
    KIND_MISSING_ROUTE, KIND_OUTSIDE_FIREWALL, KIND_PIN_MOVED_FREEZE, NeverInheritedDelegate,
    OptionalClass, OptionalFoundationStatus, OptionalRouteNote, PerFoundationSummary,
    ReachableUses, RepoHistoryReader, RequiredClass, RequiredFoundationStatus, STACK_LOCK_PATH,
    StackLockView, UseEdge, XtaskNeverInheritedDelegate, admission_parts_per_exit,
    airlock_group_first_milestone, allowed_foundations, check_siblings_clean,
    classify_package_foundation, effective_allowed_for_exit, evaluate_firewall_exit,
    evaluate_workspace_firewall, extract_reachable_uses, firewall_view, first_use_by_milestone,
    load_and_validate_admission_parts, load_campaign_runs, parse_campaign_runs_json,
    parse_delegated_never_inherited_json, render_firewall_view_markdown,
    render_foundations_section, validate_admission_parts_per_exit,
};
pub use query::{
    BlockingItem, CapabilityRemovedEntry, DueKillReport, DuePartReport, EXIT_REPORT_SCHEMA,
    EXPECTED_ADMISSION_LOAD, EXPECTED_CONVERGENCE_LOAD, EXPECTED_CONVERGENCE_PRINTED_TABLE,
    EXPECTED_EXIT_REREAD_COUNTS, EXPECTED_KILL_LOAD, ExitQueryError, ExitQueryOptions, ExitReport,
    ExitVerdict, KillDueCategory, LoadTable, NEXAR_KILL_IDS, PROGRAM_OMITTED_PARTS,
    STEP5_LATER_PARTS, UNSCHEDULED_GATES, UnscheduledGateEntry, VARIANT_RECORD_SCHEMA,
    VariantExcludedEntry, VariantGateEntry, VariantRecord, all_recurring_gate_ids,
    canonical_register_digest, compute_load_table, query_exit_in_memory, query_exit_tree,
};
pub use report::{
    EXIT_REPORT_RECEIPT_SCHEMA, WrittenExitReport, render_json, render_markdown,
    validate_exit_report_json, write_exit_report,
};
