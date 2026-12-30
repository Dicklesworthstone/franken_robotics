#![deny(unsafe_code)]
#![allow(clippy::print_stdout)]

//! Gate-register and milestone-layer negative-control registry (`N40-CX`, `CX-438..=CX-507`,
//! slugs `RC-01..=RC-70`, §40.1, §40.7, §43.2, §38.11, `GATE-GAUNT-01`, `GATE-GAUNT-10`,
//! `INV-GAUNT-02`, `INV-GAUNT-05`, `INV-GAUNT-06`, `INV-GAUNT-07`).
//!
//! Holds the compiled-in table of catching beads, catching tests, and edit operations keyed
//! by `CX-438..=CX-507` and `RC-01..=RC-70` (no private `registry/counterexamples/register.toml`
//! exists; `due` lives exclusively on `counterexamples.toml` and is never duplicated in this
//! table). Every plant runs strictly on an isolated scratch copy; the live `registries/gates.toml`
//! is never modified (verified by BLAKE3 digest before and after).
//!
//! Named unit tests (`N40-CX` test plan):
//! - `register_controls_bite`
//! - `cx_438_pass_with_no_control` .. `cx_507_kill_row_without_introduce` (70 generated cases)
//! - `clean_fixture_passes_all`
//! - `mutants_touch_scratch_only`
//! - `ids_append_only`
//! - `schema_fields_only`
//! - `block_request_of_70`
//! - `due_counts`

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::alloc::{
    ALLOCATIONS_PATH, AllocationLedger, BlockStatus, RegistryKind, validate_ledger,
    validate_provisional_tags,
};
use frob_conformance::bets::{BETS_REGISTRY_PATH, BetRegister, GateSnapshot};
use frob_conformance::catalogue;
use frob_conformance::controls::{CONTROLS_PATH, validate as validate_controls};
use frob_conformance::counterexamples::{
    CERTIFIERS_PATH, CxValidationOptions, JoinOptions, RULE_GATES_PATH, SAFETY_CATALOGUE_PATH,
    SEED_FINDINGS_PATH, SEED_MAP_PATH, SeedFindings, join_tree, seed_tree,
    serialize_counterexamples_file, validate as validate_cx,
};
use frob_conformance::exit::open::{
    Milestone, OPEN_PATH, OpenLoadError, OpenStatus, due, load_register_with_options,
    parse_and_validate_bytes, render_open_toml, take_default,
};
use frob_conformance::exit::owner_input::{
    CALENDAR_RULE, defaults_behind_gates, evaluate as evaluate_calendar,
};
use frob_conformance::exit::{
    EXPECTED_CONVERGENCE_LOAD, ExitQueryOptions, ExitVerdict, FallbackRowId,
    REASON_DEVICE_ONLY_GATE_IN_M2, compute_load_table, plant_device_only_gate_in_m2,
    query_exit_in_memory, rehearse_row,
};
use frob_conformance::gates_v0::{GATES_PATH, GateRegistry};
use frob_conformance::pilots::load_register as load_pilots;
use frob_conformance::reasons::HarnessReason;
use frob_conformance::register::bets::{
    BetDecisionContext, BetGateCitation, REASON_BET_DECIDER_NOT_LISTED, REASON_BET_HELD_ON_NOT_RUN,
    REASON_FAILED_BET_UNDECIDED, audit_declared_bet_status, build_reverse_index,
    check_bet_citation,
};
use frob_conformance::register::kill::{
    Amendment, AmendmentField, DecisionReading, KillDecision, KillMode, KillOutcome,
    KillValidationContext, ScopeKind, SeededKillRow, validate_kill_register,
};
use frob_conformance::register::late::{
    LATE_CONVERGENCE_IDS, check_name_collisions, check_no_truncated_brief, late_counts,
    late_parts_by_exit,
};
use frob_conformance::register::ledger::{
    body as ledger_body, mind1 as ledger_mind1, mind2 as ledger_mind2, record as ledger_record,
    seeded_kill_rows,
};
use frob_conformance::register::milestones::{
    MILESTONES_PATH, MilestoneEvent, MilestoneId, MilestoneRegistry, threshold_cites_weeks,
};
use frob_conformance::register::print::{first_differing_line, readme_table};
use frob_conformance::register::{
    GateRow, Part, Recorded, Register, Status, ValidationContext, Violation, load as load_register,
    parse_register_bytes, validate as validate_register,
};
use frob_conformance::tiers::{
    ControlRunOutcome, GauntletReceipt, ReceiptControl, ReceiptCounts, ReceiptEntry, ReceiptGate,
    ReceiptMeasured, Site, Tier,
};
use frob_core::id::hash_blob;
use frob_core::proof::ProofKind;
use frob_core::registry::toml::{self as frob_toml, Fields};
use frob_core::testkit::registry::{
    COUNTEREXAMPLES_PATH, ControlKind, Controls, Counterexample, Counterexamples,
    KNOWN_ANSWERS_PATH, PlanCase,
};

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);
static LIVE_WORKSPACE_TEST_FNS: OnceLock<BTreeSet<String>> = OnceLock::new();

const N40_CX_FIRST: u64 = 438;
const N40_CX_LAST: u64 = 507;
const N40_CX_COUNT: usize = 70;
const FIXTURES_DIR: &str = "crates/frob-conformance/fixtures/register_controls";
const IDMAP_PATH: &str = "planning/fable/beads/integration/load_state/main/idmap.json";
const PLAN_PATH: &str = "COMPREHENSIVE_PLAN_FOR_FRANKEN_ROBOTICS.md";
const VALID_CLAIM_ID: &str = "clm:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const VALID_EVIDENCE_ID: &str =
    "ev:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const COMMIT_SHA: &str = "0123456789abcdef0123456789abcdef01234567";
const SIBLING_NON_BLOCKING: [&str; 5] = [
    "INT-FDGR-01",
    "INT-F3D-01",
    "INT-FJAX-01",
    "INT-FTUI-01",
    "INT-FTX-01",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RegisterControlSpec {
    cx_id: &'static str,
    slug: &'static str,
    plant: &'static str,
    catching_beads: &'static [&'static str],
    catching_test: &'static str,
    operation: &'static str,
    expected_reason: &'static str,
    catching_bead_closed: bool,
}

/// Compiled-in catching table for `N40-CX` (`CX-438..=CX-507`, `RC-01..=RC-70`).
/// Holds no `due` milestone: `due` is read exclusively from `counterexamples.toml`.
const REGISTER_CONTROLS_TABLE: &[RegisterControlSpec] = &[
    RegisterControlSpec {
        cx_id: "CX-438",
        slug: "RC-01",
        plant: "pass-with-no-control",
        catching_beads: &["N40-01"],
        catching_test: "pass_refused_without_control",
        operation: "pass_with_empty_controls",
        expected_reason: "pass-without-control",
        catching_bead_closed: true,
    },
    RegisterControlSpec {
        cx_id: "CX-439",
        slug: "RC-02",
        plant: "pass-with-uncaught-control",
        catching_beads: &["N40-01"],
        catching_test: "pass_refused_when_control_missed",
        operation: "pass_with_uncaught_control",
        expected_reason: "control-not-caught",
        catching_bead_closed: true,
    },
    RegisterControlSpec {
        cx_id: "CX-440",
        slug: "RC-03",
        plant: "self-certified-session",
        catching_beads: &["N40-01", "N40-05"],
        catching_test: "pass_refused_self_certified",
        operation: "pass_with_self_certified_session",
        expected_reason: "self-certified",
        catching_bead_closed: true,
    },
    RegisterControlSpec {
        cx_id: "CX-441",
        slug: "RC-04",
        plant: "dangling-evidence-hash",
        catching_beads: &["N40-01"],
        catching_test: "receipt_resolves_under_receipts_gates",
        operation: "pass_with_dangling_evidence",
        expected_reason: "evidence-unresolved",
        catching_bead_closed: true,
    },
    RegisterControlSpec {
        cx_id: "CX-442",
        slug: "RC-05",
        plant: "measured-equals-threshold",
        catching_beads: &["N40-01"],
        catching_test: "pass_requires_all_fields",
        operation: "pass_with_measured_eq_threshold",
        expected_reason: "target-as-measurement",
        catching_bead_closed: true,
    },
    RegisterControlSpec {
        cx_id: "CX-443",
        slug: "RC-06",
        plant: "hand-edited-status-table",
        catching_beads: &["N40-01", "N40-36"],
        catching_test: "hand_edit_detected",
        operation: "hand_edit_readme_status_pass",
        expected_reason: "hand-edit",
        catching_bead_closed: true,
    },
    RegisterControlSpec {
        cx_id: "CX-444",
        slug: "RC-07",
        plant: "two-claims-on-one-row",
        catching_beads: &["N40-02"],
        catching_test: "two_claims_and_second_record_fail_the_load",
        operation: "gate_with_two_claims",
        expected_reason: "claim-not-one-of-seven",
        catching_bead_closed: true,
    },
    RegisterControlSpec {
        cx_id: "CX-445",
        slug: "RC-08",
        plant: "milestone-moved-without-adr",
        catching_beads: &["N40-02", "N40-04"],
        catching_test: "due_counts_match_load_table",
        operation: "shift_part_m2_to_m3_no_adr",
        expected_reason: "load-table-mismatch",
        catching_bead_closed: true,
    },
    RegisterControlSpec {
        cx_id: "CX-446",
        slug: "RC-09",
        plant: "convergence-row-deleted",
        catching_beads: &["N40-02"],
        catching_test: "every_row_has_owner_section",
        operation: "delete_convergence_row",
        expected_reason: "convergence-count-mismatch",
        catching_bead_closed: true,
    },
    RegisterControlSpec {
        cx_id: "CX-447",
        slug: "RC-10",
        plant: "trigger-lowered-after-receipt",
        catching_beads: &["N40-03"],
        catching_test: "amendment_after_measurement_refused",
        operation: "kill_amendment_after_receipt",
        expected_reason: "amended-after-measurement",
        catching_bead_closed: true,
    },
    RegisterControlSpec {
        cx_id: "CX-448",
        slug: "RC-11",
        plant: "fallback-text-differs",
        catching_beads: &["N40-03"],
        catching_test: "fallback_form_verbatim",
        operation: "kill_fallback_text_mutated",
        expected_reason: "changed-without-amendment",
        catching_bead_closed: true,
    },
    RegisterControlSpec {
        cx_id: "CX-449",
        slug: "RC-12",
        plant: "fired-capability-old-name",
        catching_beads: &["N40-03", "N40-37"],
        catching_test: "fallback_named",
        operation: "fired_kill_keeps_old_name",
        expected_reason: "decision-fallback-form-invalid",
        catching_bead_closed: true,
    },
    RegisterControlSpec {
        cx_id: "CX-450",
        slug: "RC-13",
        plant: "kill-decision-without-receipt",
        catching_beads: &["N40-03", "N40-30"],
        catching_test: "rc13_kill_decision_without_receipt_is_refused",
        operation: "kill_decision_empty_receipts",
        expected_reason: "evidence-unresolved",
        catching_bead_closed: true,
    },
    RegisterControlSpec {
        cx_id: "CX-451",
        slug: "RC-14",
        plant: "due-part-milestone-edited",
        catching_beads: &["N40-04"],
        catching_test: "due_counts_match_load_table",
        operation: "edit_m0_part_to_m1",
        expected_reason: "load-table-mismatch",
        catching_bead_closed: true,
    },
    RegisterControlSpec {
        cx_id: "CX-452",
        slug: "RC-15",
        plant: "demo-from-dirty-tree",
        catching_beads: &["N40-05"],
        catching_test: "dirty_tree_demo_refused",
        operation: "dirty_tree_receipt",
        expected_reason: "receipt-dirty-tree",
        catching_bead_closed: false,
    },
    RegisterControlSpec {
        cx_id: "CX-453",
        slug: "RC-16",
        plant: "shared-close-reason",
        catching_beads: &["N40-05"],
        catching_test: "shared_close_reason_refused",
        operation: "duplicate_close_reason",
        expected_reason: "shared-reason",
        catching_bead_closed: false,
    },
    RegisterControlSpec {
        cx_id: "CX-454",
        slug: "RC-17",
        plant: "fired-risk-without-outcome",
        catching_beads: &["N40-05"],
        catching_test: "fired_risk_requires_outcome",
        operation: "fired_risk_empty_outcome",
        expected_reason: "fired-risk-without-outcome",
        catching_bead_closed: false,
    },
    RegisterControlSpec {
        cx_id: "CX-455",
        slug: "RC-18",
        plant: "report-without-reality-line",
        catching_beads: &["N40-05"],
        catching_test: "report_requires_reality_line",
        operation: "strip_reality_line",
        expected_reason: "missing-reality-line",
        catching_bead_closed: false,
    },
    RegisterControlSpec {
        cx_id: "CX-456",
        slug: "RC-19",
        plant: "five-moonshots-active",
        catching_beads: &["N40-05"],
        catching_test: "moonshot_cap_four",
        operation: "five_active_moonshots",
        expected_reason: "moonshot-cap-exceeded",
        catching_bead_closed: false,
    },
    RegisterControlSpec {
        cx_id: "CX-457",
        slug: "RC-20",
        plant: "threshold-cites-weeks",
        catching_beads: &["N40-06"],
        catching_test: "estimate_not_cited_by_gate",
        operation: "gate_threshold_cites_weeks",
        expected_reason: "threshold-cites-weeks",
        catching_bead_closed: true,
    },
    RegisterControlSpec {
        cx_id: "CX-458",
        slug: "RC-21",
        plant: "exit-time-unsupported",
        catching_beads: &["N40-06", "N40-11"],
        catching_test: "elapsed_weeks",
        operation: "unsupported_exit_timestamp",
        expected_reason: "exit-time-unsupported",
        catching_bead_closed: true,
    },
    RegisterControlSpec {
        cx_id: "CX-459",
        slug: "RC-22",
        plant: "admission-inherited",
        catching_beads: &["N40-07"],
        catching_test: "stale_admission_detected",
        operation: "inherit_stale_m0_admission",
        expected_reason: "stale-admission",
        catching_bead_closed: false,
    },
    RegisterControlSpec {
        cx_id: "CX-460",
        slug: "RC-23",
        plant: "m1-crate-links-gpu-driver",
        catching_beads: &["N40-07"],
        catching_test: "firewall_report_matches_fixture",
        operation: "m1_crate_adds_gpu_dep",
        expected_reason: "firewall-violation",
        catching_bead_closed: false,
    },
    RegisterControlSpec {
        cx_id: "CX-461",
        slug: "RC-24",
        plant: "sibling-commit-in-window",
        catching_beads: &["N40-07"],
        catching_test: "sibling_pin_move_voids_window",
        operation: "move_sibling_pin_in_window",
        expected_reason: "pin-moved-in-window",
        catching_bead_closed: false,
    },
    RegisterControlSpec {
        cx_id: "CX-462",
        slug: "RC-25",
        plant: "shared-fixture-own-receipt",
        catching_beads: &["N40-08"],
        catching_test: "shared_fixture_single_receipt",
        operation: "shared_fixture_divergent_receipt",
        expected_reason: "shared-fixture-receipt-mismatch",
        catching_bead_closed: false,
    },
    RegisterControlSpec {
        cx_id: "CX-463",
        slug: "RC-26",
        plant: "port-balance-bound-loosened",
        catching_beads: &["N40-08"],
        catching_test: "related_threshold_tighter_preserved",
        operation: "loosen_sinew02_bound",
        expected_reason: "related-threshold-relaxed",
        catching_bead_closed: false,
    },
    RegisterControlSpec {
        cx_id: "CX-464",
        slug: "RC-27",
        plant: "tau-pair-changed",
        catching_beads: &["N40-08"],
        catching_test: "tau_pair_invariant",
        operation: "change_tau_pair_06_03",
        expected_reason: "tau-pair-mismatch",
        catching_bead_closed: false,
    },
    RegisterControlSpec {
        cx_id: "CX-465",
        slug: "RC-28",
        plant: "owner-claim-method",
        catching_beads: &["N40-09"],
        catching_test: "owner_matches_register",
        operation: "owner_decl_claim_method",
        expected_reason: "owner-claim-mismatch",
        catching_bead_closed: false,
    },
    RegisterControlSpec {
        cx_id: "CX-466",
        slug: "RC-29",
        plant: "owner-milestone-differs",
        catching_beads: &["N40-09"],
        catching_test: "owner_matches_register",
        operation: "owner_decl_hab11_m3",
        expected_reason: "owner-milestone-mismatch",
        catching_bead_closed: false,
    },
    RegisterControlSpec {
        cx_id: "CX-467",
        slug: "RC-30",
        plant: "owner-trigger-differs",
        catching_beads: &["N40-09"],
        catching_test: "owner_matches_register",
        operation: "owner_decl_trigger_number_changed",
        expected_reason: "owner-trigger-mismatch",
        catching_bead_closed: false,
    },
    RegisterControlSpec {
        cx_id: "CX-468",
        slug: "RC-31",
        plant: "row-without-owner",
        catching_beads: &["N40-09"],
        catching_test: "one_owner_per_gate",
        operation: "register_row_missing_owner",
        expected_reason: "row-without-owner",
        catching_bead_closed: false,
    },
    RegisterControlSpec {
        cx_id: "CX-469",
        slug: "RC-32",
        plant: "consumer-diagnostic-as-trigger",
        catching_beads: &["N40-09"],
        catching_test: "owner_matches_register",
        operation: "consumer_ess_as_trigger",
        expected_reason: "consumer-trigger-override",
        catching_bead_closed: false,
    },
    RegisterControlSpec {
        cx_id: "CX-470",
        slug: "RC-33",
        plant: "late-gate-missing-from-exit",
        catching_beads: &["N40-10"],
        catching_test: "late_parts_by_exit",
        operation: "delete_late_gate_row",
        expected_reason: "late-gate-count-mismatch",
        catching_bead_closed: true,
    },
    RegisterControlSpec {
        cx_id: "CX-471",
        slug: "RC-34",
        plant: "brief-from-abridged-index",
        catching_beads: &["N40-10"],
        catching_test: "no_truncated_brief",
        operation: "truncate_late_gate_brief",
        expected_reason: "truncated-brief",
        catching_bead_closed: true,
    },
    RegisterControlSpec {
        cx_id: "CX-472",
        slug: "RC-35",
        plant: "expodomain-wrong-owner",
        catching_beads: &["N40-10"],
        catching_test: "name_collisions",
        operation: "expodomain_sensorium_owner",
        expected_reason: "kill-name-collision",
        catching_bead_closed: true,
    },
    RegisterControlSpec {
        cx_id: "CX-473",
        slug: "RC-36",
        plant: "blocked-events-retagged",
        catching_beads: &["N40-11"],
        catching_test: "blocked_events_append_only",
        operation: "retag_blocked_event_own_work",
        expected_reason: "blocked-event-retagged",
        catching_bead_closed: false,
    },
    RegisterControlSpec {
        cx_id: "CX-474",
        slug: "RC-37",
        plant: "estimate-raised-silently",
        catching_beads: &["N40-11"],
        catching_test: "estimate_requires_dated_amendment",
        operation: "raise_estimate_weeks_no_amendment",
        expected_reason: "estimate-changed-without-amendment",
        catching_bead_closed: false,
    },
    RegisterControlSpec {
        cx_id: "CX-475",
        slug: "RC-38",
        plant: "kill-gate-missing-from-ledger",
        catching_beads: &["N40-30"],
        catching_test: "ledger_lists_every_kill_once",
        operation: "drop_kill_from_ledger",
        expected_reason: "kill-missing-from-ledger",
        catching_bead_closed: false,
    },
    RegisterControlSpec {
        cx_id: "CX-476",
        slug: "RC-39",
        plant: "advect-under-kill-film",
        catching_beads: &["N40-24"],
        catching_test: "film_and_advect_are_two",
        operation: "merge_advect_into_kill_film",
        expected_reason: "changed-without-amendment",
        catching_bead_closed: true,
    },
    RegisterControlSpec {
        cx_id: "CX-477",
        slug: "RC-40",
        plant: "kill-family-disjunction",
        catching_beads: &["N40-25"],
        catching_test: "family_trigger_is_conjunction",
        operation: "kill_family_single_clause_fire",
        expected_reason: "kill-family-disjunction",
        catching_bead_closed: true,
    },
    RegisterControlSpec {
        cx_id: "CX-478",
        slug: "RC-41",
        plant: "false-cert-kind-in-service",
        catching_beads: &["N40-26"],
        catching_test: "falsecert_procedure",
        operation: "false_cert_leaves_kind_in_service",
        expected_reason: "false-cert-kind-in-service",
        catching_bead_closed: true,
    },
    RegisterControlSpec {
        cx_id: "CX-479",
        slug: "RC-42",
        plant: "kill-mcp-fired-early",
        catching_beads: &["N40-27"],
        catching_test: "mcp_needs_both_upstream_attempts",
        operation: "kill_mcp_fired_without_upstream_attempts",
        expected_reason: "kill-mcp-fired-early",
        catching_bead_closed: true,
    },
    RegisterControlSpec {
        cx_id: "CX-480",
        slug: "RC-43",
        plant: "late-kill-without-decision-point",
        catching_beads: &["N40-29"],
        catching_test: "late_kill_takes_neighbour_milestone",
        operation: "late_kill_empty_decided",
        expected_reason: "kill-missing-decided",
        catching_bead_closed: true,
    },
    RegisterControlSpec {
        cx_id: "CX-481",
        slug: "RC-44",
        plant: "below-softened-to-at-most",
        catching_beads: &["N40-30"],
        catching_test: "trigger_inequality_direction_exact",
        operation: "soften_below_to_at_most",
        expected_reason: "changed-without-amendment",
        catching_bead_closed: false,
    },
    RegisterControlSpec {
        cx_id: "CX-482",
        slug: "RC-45",
        plant: "dependent-left-on-killed",
        catching_beads: &["N40-30", "N40-37"],
        catching_test: "fired_kill_dependents_reread",
        operation: "fired_kill_leaves_dependent_open",
        expected_reason: "dependent-left-on-killed",
        catching_bead_closed: false,
    },
    RegisterControlSpec {
        cx_id: "CX-483",
        slug: "RC-46",
        plant: "bet-held-on-not-run",
        catching_beads: &["N40-31"],
        catching_test: "rc46_bet_held_on_not_run",
        operation: "bet_held_with_not_run_decider",
        expected_reason: "bet-held-on-not-run",
        catching_bead_closed: true,
    },
    RegisterControlSpec {
        cx_id: "CX-484",
        slug: "RC-47",
        plant: "bet-decider-not-listed",
        catching_beads: &["N40-31"],
        catching_test: "rc47_bet_decider_not_listed",
        operation: "bet_cites_unlisted_decider",
        expected_reason: "bet-decider-not-listed",
        catching_bead_closed: true,
    },
    RegisterControlSpec {
        cx_id: "CX-485",
        slug: "RC-48",
        plant: "failed-bet-undecided",
        catching_beads: &["N40-31"],
        catching_test: "rc48_failed_bet_undecided_blocks_m3_report",
        operation: "failed_bet_undecided_at_exit",
        expected_reason: "failed-bet-undecided",
        catching_bead_closed: true,
    },
    RegisterControlSpec {
        cx_id: "CX-486",
        slug: "RC-49",
        plant: "device-only-gate-in-m2",
        catching_beads: &["N40-32", "N40-33"],
        catching_test: "rc49_device_only_gate_in_m2_fails_and_names_blocker",
        operation: "add_device_only_gate_m2",
        expected_reason: "device-only-gate-in-m2",
        catching_bead_closed: true,
    },
    RegisterControlSpec {
        cx_id: "CX-487",
        slug: "RC-50",
        plant: "fallback-exit-without-decision",
        catching_beads: &["N40-32"],
        catching_test: "rc50_fallback_exit_without_decision_is_not_ready",
        operation: "fallback_exit_missing_kill_decision",
        expected_reason: "fallback-exit-without-decision",
        catching_bead_closed: true,
    },
    RegisterControlSpec {
        cx_id: "CX-488",
        slug: "RC-51",
        plant: "cpu-tier-skipped-wholesale",
        catching_beads: &["N40-33"],
        catching_test: "cpu_tier_runs_under_no_gpu_variant",
        operation: "skip_cpu_tier_under_variant",
        expected_reason: "cpu-tier-skipped-wholesale",
        catching_bead_closed: false,
    },
    RegisterControlSpec {
        cx_id: "CX-489",
        slug: "RC-52",
        plant: "decided-by-silence",
        catching_beads: &["N40-35"],
        catching_test: "owner_row_closes_by_owner_adr",
        operation: "question_past_deadline_no_adr",
        expected_reason: "decided-by-silence",
        catching_bead_closed: true,
    },
    RegisterControlSpec {
        cx_id: "CX-490",
        slug: "RC-53",
        plant: "default-adds-claim",
        catching_beads: &["N40-35"],
        catching_test: "default_that_adds_claim_rejected",
        operation: "default_adds_claim_row",
        expected_reason: "default-adds-claim",
        catching_bead_closed: true,
    },
    RegisterControlSpec {
        cx_id: "CX-491",
        slug: "RC-54",
        plant: "tombstone-reused",
        catching_beads: &["N40-35"],
        catching_test: "tombstone_not_reused",
        operation: "reuse_tombstoned_open_id",
        expected_reason: "tombstone-reused",
        catching_bead_closed: true,
    },
    RegisterControlSpec {
        cx_id: "CX-492",
        slug: "RC-55",
        plant: "receipt-deleted-after-pass",
        catching_beads: &["N40-36"],
        catching_test: "pass_without_log_line_fails_generation",
        operation: "missing_pass_receipt_blob",
        expected_reason: "evidence-unresolved",
        catching_bead_closed: false,
    },
    RegisterControlSpec {
        cx_id: "CX-493",
        slug: "RC-56",
        plant: "second-repair-cycle",
        catching_beads: &["N40-37"],
        catching_test: "second_repair_cycle_requires_deferred_adr",
        operation: "second_repair_without_deferred_adr",
        expected_reason: "second-repair-cycle",
        catching_bead_closed: false,
    },
    RegisterControlSpec {
        cx_id: "CX-494",
        slug: "RC-57",
        plant: "decision-entry-edited",
        catching_beads: &["N40-03"],
        catching_test: "decision_array",
        operation: "edit_earlier_kill_decision_in_place",
        expected_reason: "decision-entry-edited",
        catching_bead_closed: true,
    },
    RegisterControlSpec {
        cx_id: "CX-495",
        slug: "RC-58",
        plant: "ledger-chapter-disagree",
        catching_beads: &["N40-30"],
        catching_test: "ledger_and_chapter_decisions_agree",
        operation: "ledger_vs_chapter_decision_conflict",
        expected_reason: "ledger-chapter-disagree",
        catching_bead_closed: false,
    },
    RegisterControlSpec {
        cx_id: "CX-496",
        slug: "RC-59",
        plant: "calendar-copies-default",
        catching_beads: &["N40-35"],
        catching_test: "calendar_copies_nothing",
        operation: "owner_input_copies_different_default",
        expected_reason: "calendar-copies-default",
        catching_bead_closed: true,
    },
    RegisterControlSpec {
        cx_id: "CX-497",
        slug: "RC-60",
        plant: "sibling-pilot-blocks-exit",
        catching_beads: &["N40-02"],
        catching_test: "sibling_gates_do_not_block",
        operation: "int_ftui_01_blocks_exit_true",
        expected_reason: "sibling-pilot-blocks-exit",
        catching_bead_closed: true,
    },
    RegisterControlSpec {
        cx_id: "CX-498",
        slug: "RC-61",
        plant: "kill-mcp-no-reread",
        catching_beads: &["N40-04", "N40-27"],
        catching_test: "kill_decisions_sum_113",
        operation: "kill_mcp_empty_reread",
        expected_reason: "kill-decisions-sum-mismatch",
        catching_bead_closed: true,
    },
    RegisterControlSpec {
        cx_id: "CX-499",
        slug: "RC-62",
        plant: "nonzero-check-as-pass",
        catching_beads: &["N40-05"],
        catching_test: "attached_check_contract",
        operation: "nonzero_attached_check_marked_pass",
        expected_reason: "attached-check-not-run",
        catching_bead_closed: false,
    },
    RegisterControlSpec {
        cx_id: "CX-500",
        slug: "RC-63",
        plant: "owner-question-never-asked",
        catching_beads: &["N40-35"],
        catching_test: "owner_rows_have_calendar_row",
        operation: "open_spark_5_missing_calendar_row",
        expected_reason: "owner-question-never-asked",
        catching_bead_closed: true,
    },
    RegisterControlSpec {
        cx_id: "CX-501",
        slug: "RC-64",
        plant: "default-behind-not-run-unnamed",
        catching_beads: &["N40-35"],
        catching_test: "default_behind_not_run_gate_named",
        operation: "defaulted_open_tenfold_4_unnamed",
        expected_reason: "open-default-blocks-exit",
        catching_bead_closed: true,
    },
    RegisterControlSpec {
        cx_id: "CX-502",
        slug: "RC-65",
        plant: "kill-not-fired-under-variant",
        catching_beads: &["N40-33"],
        catching_test: "kill_decisions_under_variant",
        operation: "kill_not_fired_with_variant_not_run",
        expected_reason: "kill-not-fired-under-variant",
        catching_bead_closed: false,
    },
    RegisterControlSpec {
        cx_id: "CX-503",
        slug: "RC-66",
        plant: "kill-row-with-claim",
        catching_beads: &["N40-01"],
        catching_test: "kill_row_has_no_measurement_fields",
        operation: "kill_row_adds_claim_field",
        expected_reason: "kill-row-measurement-field",
        catching_bead_closed: true,
    },
    RegisterControlSpec {
        cx_id: "CX-504",
        slug: "RC-67",
        plant: "fail-part-without-receipt",
        catching_beads: &["N40-01"],
        catching_test: "fail_is_a_record",
        operation: "fail_part_empty_receipt",
        expected_reason: "evidence-unresolved",
        catching_bead_closed: true,
    },
    RegisterControlSpec {
        cx_id: "CX-505",
        slug: "RC-68",
        plant: "decision-scope-wrong-kind",
        catching_beads: &["N40-03"],
        catching_test: "scope_kinds_closed",
        operation: "kill_d1_family_cuda_scope",
        expected_reason: "decision-scope-invalid",
        catching_bead_closed: true,
    },
    RegisterControlSpec {
        cx_id: "CX-506",
        slug: "RC-69",
        plant: "second-entry-without-reading",
        catching_beads: &["N40-03"],
        catching_test: "second_reading_named_final",
        operation: "kill_shortgrad_duplicate_m6_entry",
        expected_reason: "decision-entry-duplicate",
        catching_bead_closed: true,
    },
    RegisterControlSpec {
        cx_id: "CX-507",
        slug: "RC-70",
        plant: "kill-row-without-introduce",
        catching_beads: &["N40-03"],
        catching_test: "introduce_seeds_row",
        operation: "unseeded_kill_without_introduce",
        expected_reason: "changed-without-amendment",
        catching_bead_closed: true,
    },
];

#[derive(Debug, Clone, PartialEq, Eq)]
struct EditFixture {
    cx_id: String,
    slug: String,
    plant: String,
    due: String,
    target_file: String,
    operation: String,
    catching_beads: Vec<String>,
    catching_test: String,
    expected_reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum RowOutcome {
    Caught {
        observed_reason: String,
    },
    NotCaught {
        detail: String,
    },
    Pending {
        beads: Vec<&'static str>,
        due: String,
    },
    Stale {
        beads: Vec<&'static str>,
        due: String,
    },
}

fn real_workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("locate workspace root")
}

fn active_root() -> PathBuf {
    if let Some(ov) = env::var_os("FROB_N40_CX_ROOT")
        && !ov.is_empty()
    {
        return PathBuf::from(ov);
    }
    real_workspace_root()
}

fn active_milestone() -> String {
    env::var("FROB_N40_CX_MILESTONE")
        .or_else(|_| env::var("FROB_MILESTONE"))
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "M0".to_owned())
}

fn milestone_ord(ms: &str) -> u32 {
    ms.trim()
        .strip_prefix('M')
        .and_then(|s| s.parse::<u32>().ok())
        .expect("valid milestone M<n>")
}

fn scratch_dir(tag: &str) -> PathBuf {
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("CARGO_TARGET_TMPDIR"))
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = base
        .join("frob-n40-cx")
        .join(format!("{tag}-{}-{nanos}-{seq}", std::process::id()));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn file_blake3(path: &Path) -> String {
    hash_blob(&fs::read(path).expect("read file for blake3 digest")).to_hex()
}

fn copy_registry_tree(src: &Path, dst: &Path) {
    let files = [
        "franken-stack.lock",
        "Cargo.toml",
        GATES_PATH,
        MILESTONES_PATH,
        BETS_REGISTRY_PATH,
        "registries/risks.toml",
        "registries/decisions.toml",
        "registries/refusals.toml",
        "registries/invariants.toml",
        CERTIFIERS_PATH,
        SAFETY_CATALOGUE_PATH,
        ALLOCATIONS_PATH,
        COUNTEREXAMPLES_PATH,
        KNOWN_ANSWERS_PATH,
        CONTROLS_PATH,
        RULE_GATES_PATH,
        SEED_MAP_PATH,
        SEED_FINDINGS_PATH,
        "crates/frob-conformance/registry/relations.toml",
        "crates/frob-conformance/registry/pilots.toml",
        "crates/frob-conformance/registry/certifiers.toml",
        "crates/frob-conformance/registry/safety.toml",
        "crates/frob-conformance/registry/constructions.toml",
        "crates/frob-conformance/registry/obligations.toml",
        "crates/frob-conformance/registry/carried_v02.toml",
        "crates/frob-conformance/registry/control_history.ndjson",
        "crates/frob-conformance/registry/control_reviews.toml",
    ];
    for rel in files {
        let s = src.join(rel);
        if s.is_file() {
            let d = dst.join(rel);
            if let Some(parent) = d.parent() {
                fs::create_dir_all(parent).expect("mkdir parent");
            }
            fs::copy(&s, &d).expect("copy registry file");
        }
    }
    let fx_src = src.join(FIXTURES_DIR);
    let fx_dst = dst.join(FIXTURES_DIR);
    if fx_src.is_dir() {
        fs::create_dir_all(&fx_dst).expect("mkdir scratch fixtures");
        for entry in fs::read_dir(&fx_src).expect("read fixtures dir").flatten() {
            let p = entry.path();
            if p.is_file() {
                fs::copy(&p, fx_dst.join(entry.file_name())).expect("copy .edit fixture");
            }
        }
    }
    #[cfg(unix)]
    for dir_rel in ["docs", "receipts", "fixtures"] {
        let from = src.join(dir_rel);
        let to = dst.join(dir_rel);
        if from.is_dir() && !to.exists() {
            std::os::unix::fs::symlink(&from, &to).expect("symlink support dir");
        }
    }
}

fn load_edit_fixture(root: &Path, plant: &str) -> Result<EditFixture, String> {
    let rel = format!("{FIXTURES_DIR}/{plant}.edit");
    let path = root.join(&rel);
    let bytes = fs::read(&path).map_err(|e| format!("read `{rel}`: {e}"))?;
    let text = String::from_utf8(bytes.clone()).map_err(|e| format!("utf8 `{rel}`: {e}"))?;
    if !text.lines().take(8).any(|l| l.contains("# synthetic")) {
        return Err(format!("`{rel}` missing `# synthetic` kind header"));
    }
    let tbl = frob_toml::parse(&bytes).map_err(|e| format!("parse `{rel}`: {e}"))?;
    let mut f = Fields::new(tbl, rel.clone());
    let schema = f.require_str("schema").map_err(|e| e.to_string())?;
    if schema != "frob.register-control.edit/1" {
        return Err(format!("`{rel}` unexpected schema `{schema}`"));
    }
    let fixture_kind = f.require_str("fixture_kind").map_err(|e| e.to_string())?;
    if fixture_kind != "synthetic" {
        return Err(format!("`{rel}` unexpected fixture_kind `{fixture_kind}`"));
    }
    let cx_id = f.require_str("cx_id").map_err(|e| e.to_string())?;
    let slug = f.require_str("slug").map_err(|e| e.to_string())?;
    let plant_val = f.require_str("plant").map_err(|e| e.to_string())?;
    let due = f.require_str("due").map_err(|e| e.to_string())?;
    let target_file = f.require_str("target_file").map_err(|e| e.to_string())?;
    let operation = f.require_str("operation").map_err(|e| e.to_string())?;
    let beads_arr = f
        .require_array("catching_beads")
        .map_err(|e| e.to_string())?;
    let mut catching_beads = Vec::with_capacity(beads_arr.len());
    for sp in beads_arr {
        let frob_toml::Value::Str(s) = sp.value else {
            return Err(format!("`{rel}` catching_beads must contain strings"));
        };
        catching_beads.push(s);
    }
    let catching_test = f.require_str("catching_test").map_err(|e| e.to_string())?;
    let expected_reason = f
        .require_str("expected_reason")
        .map_err(|e| e.to_string())?;
    let _defect = f.require_str("defect").map_err(|e| e.to_string())?;
    let _removed_check = f.require_str("removed_check").map_err(|e| e.to_string())?;
    f.finish().map_err(|e| e.to_string())?;
    Ok(EditFixture {
        cx_id,
        slug,
        plant: plant_val,
        due,
        target_file,
        operation,
        catching_beads,
        catching_test,
        expected_reason,
    })
}

fn n40_cx_rows(cxs: &Counterexamples) -> Vec<Counterexample> {
    (N40_CX_FIRST..=N40_CX_LAST)
        .map(|n| {
            let id = format!("CX-{n}");
            cxs.get(&id)
                .expect("missing N40-CX row in counterexamples.toml")
                .clone()
        })
        .collect()
}

fn spec_by_cx(cx_id: &str) -> &'static RegisterControlSpec {
    REGISTER_CONTROLS_TABLE
        .iter()
        .find(|s| s.cx_id == cx_id)
        .expect("unknown N40-CX spec")
}

fn commit_receipt(root: &Path, body: &str) -> String {
    let bytes = body.as_bytes();
    let hex = hash_blob(bytes).to_hex();
    let dir = root.join("receipts/gates");
    fs::create_dir_all(&dir).expect("mkdir receipts/gates");
    fs::write(dir.join(format!("{hex}.json")), bytes).expect("write receipt");
    hex
}

/// Commits a synthetic failing receipt of GATE-REFLEX-02. A bet's verdict reads the cited
/// receipt, so a failed part without one leaves BET-06 untested instead of falsified.
fn commit_failed_reflex_receipt(root: &Path, fraction: &str) -> String {
    let gate = "GATE-REFLEX-02".to_owned();
    let receipt = GauntletReceipt {
        schema: "frob.gauntlet.receipt/1".to_owned(),
        tier: Tier::G1KnownAnswers,
        filter: format!("gate:{gate}"),
        commit: COMMIT_SHA.to_owned(),
        dirty: false,
        toolchain: "test".to_owned(),
        fingerprint: "test-host".to_owned(),
        seed: 42,
        profile: "dev".to_owned(),
        started: "2026-12-22T00:00:00Z".to_owned(),
        wall_ms: 12,
        entries: vec![ReceiptEntry {
            id: "ka:rc48".to_owned(),
            site: Site::Host,
            outcome: "fail".to_owned(),
            measured: Some(ReceiptMeasured {
                class: Some("quadruped".to_owned()),
                parity: None,
                name: "baseline_traverse_fraction".to_owned(),
                value: fraction.to_owned(),
                unit: "fraction".to_owned(),
                threshold: ">= 0.80".to_owned(),
            }),
            first_diff: None,
            determinism: None,
            synthetic: false,
            reduced: None,
        }],
        controls: vec![ReceiptControl {
            id: "NC-2598".to_owned(),
            gate: gate.clone(),
            outcome: ControlRunOutcome::Caught,
        }],
        gates: vec![ReceiptGate {
            id: gate,
            line: "fail".to_owned(),
            reduced: None,
        }],
        counts: ReceiptCounts {
            known_answers: None,
            pass: 0,
            fail: 1,
            refused: 0,
            skipped: 0,
            obligations: 0,
        },
        session: "session:reviewer".to_owned(),
        stack_receipt: frob_core::stack::BUILT_UNDER.receipt.to_string(),
        stack_dev: false,
        build_identity: "depgraph-receipt".to_owned(),
        planted: None,
    };
    let bytes = receipt.to_canonical_bytes().expect("serialize receipt");
    commit_receipt(root, bytes.as_str())
}

fn synthetic_controls(caught: bool) -> Controls {
    let toml = format!(
        "schema = \"frob.gauntlet.controls/1\"\n\
         [[control]]\n\
         id = \"NC-0001\"\n\
         seed = \"CX-001\"\n\
         gate = [\"GATE-KIN-01\"]\n\
         kind = \"mutation\"\n\
         target = \"crates/frob-core/src/lib.rs\"\n\
         defect = \"synthetic defect\"\n\
         expect = \"fails check\"\n\
         due = \"M0\"\n\
         last_seen = {{ caught = {caught}, session = \"s2\", date = \"2026-11-24\" }}\n"
    );
    Controls::parse_str(&toml, "synthetic-controls.toml").expect("parse controls")
}

fn clean_pass_register(root: &Path, caught: bool) -> (Register, String, ValidationContext) {
    let receipt_hex = commit_receipt(
        root,
        "{\"schema\":\"frob.gauntlet.receipt/1\",\"gate\":\"GATE-KIN-01\",\"ok\":true}\n",
    );
    let toml = format!(
        "schema = \"frob.gates/1\"\n\n\
         [[gate]]\n\
         id = \"GATE-KIN-01\"\n\
         kind = \"convergence\"\n\
         claim = \"parity\"\n\
         claim_id = \"{VALID_CLAIM_ID}\"\n\
         section = \"12.4\"\n\
         consumers = [\"frob-kin\"]\n\
         threshold = \"rel_err <= 1e-12\"\n\
         milestone = \"M0\"\n\
         tier = [\"G0:host\"]\n\
         controls = [\"NC-0001\"]\n\n\
         [[gate.part]]\n\
         milestone = \"M0\"\n\
         status = \"pass\"\n\
         measured = \"rel_err = 2.1e-15\"\n\
         commit = \"{COMMIT_SHA}\"\n\
         command = \"cargo test -p frob-conformance --test g0_laws -- GATE-KIN-01\"\n\
         receipt = \"{receipt_hex}\"\n\
         fingerprint = \"fp:host-x86_64-0001\"\n\
         seed = \"0\"\n\
         evidence = [\"{VALID_EVIDENCE_ID}\"]\n\
         recorded = {{ date = \"2026-11-24\", session = \"s2\", implemented_by = \"s1\" }}\n"
    );
    let reg = parse_register_bytes(toml.as_bytes(), "scratch-gates.toml").expect("parse clean reg");
    let mut live_claims = BTreeSet::new();
    live_claims.insert(VALID_CLAIM_ID.to_owned());
    let mut live_evidence = BTreeSet::new();
    live_evidence.insert(VALID_EVIDENCE_ID.to_owned());
    let ctx = ValidationContext {
        repo_root: Some(root.to_path_buf()),
        controls: Some(synthetic_controls(caught)),
        live_claims: Some(live_claims),
        live_evidence: Some(live_evidence),
        retired_ids: BTreeSet::new(),
        previous_ids: None,
        enforce_recurring_flags: false,
        ..ValidationContext::default()
    };
    (reg, receipt_hex, ctx)
}

fn sync_decision_adrs(root: &Path, g: &mut GateRow) {
    let decided = g.kill.decided.as_deref();
    for entry in &mut g.kill.decisions {
        if let Some(exp) = entry.expected_adr_path(&g.id, decided) {
            let full = root.join(&exp);
            if let Some(parent) = full.parent() {
                fs::create_dir_all(parent).expect("mkdir adr parent");
            }
            fs::write(&full, format!("# {exp}\n")).expect("write stub adr");
            entry.adr = exp;
        }
    }
}

fn clean_kill_register(root: &Path) -> (Register, String, ValidationContext) {
    let receipt_hex = commit_receipt(
        root,
        "{\"schema\":\"frob.gauntlet.receipt/1\",\"gate\":\"GATE-KIN-01\",\"ok\":false}\n",
    );
    let adr_rel = "docs/adr/ADR-KILL-SYN-01-M3.md";
    let adr_path = root.join(adr_rel);
    fs::create_dir_all(adr_path.parent().expect("adr parent")).expect("mkdir adr");
    fs::write(&adr_path, "# ADR-KILL-SYN-01-M3\n").expect("write adr");

    let toml = format!(
        "schema = \"frob.gates/1\"\n\n\
         [[gate]]\n\
         id = \"KILL-SYN-01\"\n\
         kind = \"kill\"\n\
         section = \"40.1\"\n\
         trigger = \"ratio below 0.5\"\n\
         fallback = \"ship fallback-worker-v1 mode\"\n\
         decided = \"M3\"\n\
         mode = \"exit\"\n\
         reads = [\"GATE-KIN-01\"]\n\
         reread = [\"M7\"]\n\n\
         [gate.decision]\n\
         outcome = \"not-fired\"\n\
         adr = \"{adr_rel}\"\n\
         date = \"2026-11-24\"\n\
         session = \"s2\"\n\
         receipts = [\"{receipt_hex}\"]\n\
         exit = \"M3\"\n"
    );
    let mut reg =
        parse_register_bytes(toml.as_bytes(), "scratch-kill.toml").expect("parse kill reg");
    sync_decision_adrs(root, &mut reg.gates[0]);
    let mut seeded = BTreeMap::new();
    seeded.insert(
        "KILL-SYN-01".to_owned(),
        SeededKillRow {
            trigger: "ratio below 0.5".to_owned(),
            fallback: "ship fallback-worker-v1 mode".to_owned(),
            decided: Some("M3".to_owned()),
            mode: KillMode::Exit,
            reads: vec!["GATE-KIN-01".to_owned()],
        },
    );
    let mut ts = BTreeMap::new();
    ts.insert(receipt_hex.clone(), "2026-11-24T12:00:00Z".to_owned());
    let mut gate_ts = BTreeMap::new();
    gate_ts.insert("GATE-KIN-01".to_owned(), "2026-11-24T12:00:00Z".to_owned());
    let mut ctx = ValidationContext {
        repo_root: Some(root.to_path_buf()),
        enforce_recurring_flags: false,
        ..ValidationContext::default()
    };
    ctx.kill = KillValidationContext {
        seeded_kill_rows: Some(seeded),
        receipt_timestamps: ts,
        gate_earliest_receipt_ts: gate_ts,
        check_adr_files_exist: true,
        ..KillValidationContext::default()
    };
    (reg, receipt_hex, ctx)
}

fn find_reason(violations: &[Violation], expected: &str) -> Option<String> {
    violations
        .iter()
        .find(|v| v.reason == expected)
        .map(|v| v.reason.to_owned())
}

/// The six controls of the open-question register and its owner-input calendar (`N40-35`), each on a
/// scratch copy of the committed register, with the real loader and the real exit check.
fn run_calendar_operation(
    ws: &Path,
    scratch: &Path,
    op: &str,
    apply_defect: bool,
) -> Result<(), String> {
    for sub in ["registries", "docs/adr"] {
        fs::create_dir_all(scratch.join(sub)).expect("create scratch tree");
        for entry in fs::read_dir(ws.join(sub)).expect("list committed folder") {
            let from = entry.expect("entry").path();
            if let (true, Some(name)) = (from.is_file(), from.file_name()) {
                fs::copy(&from, scratch.join(sub).join(name)).expect("copy committed file");
            }
        }
    }
    let options = frob_conformance::exit::open::LoadOptions {
        verify_records: true,
        verify_decision_beads: false,
        verify_lock: true,
        current_milestone: None,
        previous: None,
    };
    let mut reg = load_register_with_options(scratch, &options).map_err(|e| e.to_string())?;
    let load =
        |text: &str| parse_and_validate_bytes(text.as_bytes(), OPEN_PATH, Some(scratch), &options);
    // The loader's own reason, rule and row decide; the slug only names the caught defect.
    let judge =
        |loaded: Result<_, OpenLoadError>, reason, rule: u8, row: &str, slug: &str| match loaded {
            Ok(_) => Ok(()),
            Err(e) if e.reason == reason && e.rule == rule && e.row.as_deref() == Some(row) => {
                Err(slug.to_owned())
            }
            Err(e) => Err(e.to_string()),
        };
    match op {
        "question_past_deadline_no_adr" => {
            // Every silent question due at M0 takes its default; the defect leaves one out.
            let left_out = "OPEN-SPARK-1";
            let report = due(scratch, &reg, Milestone::M0).map_err(|e| e.to_string())?;
            for entry in &report.entries {
                let silent = entry.reading == frob_conformance::exit::open::DueReading::Silent;
                if silent && !(apply_defect && entry.id == left_out) {
                    take_default(scratch, &entry.id, Milestone::M0).map_err(|e| e.to_string())?;
                }
            }
            let found = evaluate_calendar(scratch, Milestone::M0).map_err(|e| e.to_string())?;
            match found.blocks.as_slice() {
                [] => Ok(()),
                [one]
                    if one.id == left_out
                        && one.reason.starts_with("open-decided-by-silence: ") =>
                {
                    Err("decided-by-silence".to_owned())
                }
                other => Err(format!("unexpected blocks: {other:?}")),
            }
        }
        "default_adds_claim_row" => {
            let id = "OPEN-HAB-4";
            if apply_defect {
                let at = reg.id_to_index[id];
                reg.rows[at].default = "Assume the catalogue price".to_owned();
            }
            let reason = HarnessReason::OpenDefaultAddsClaim;
            let loaded = load(&render_open_toml(&reg));
            judge(loaded, reason, 2, id, "default-adds-claim")
        }
        "reuse_tombstoned_open_id" => {
            let closed = reg.rows.iter().find(|r| r.status == OpenStatus::Closed);
            let mut again = closed.expect("a closed question").clone();
            let id = again.id.clone();
            if apply_defect {
                again.question = "A second question under a retired identifier".to_owned();
                again.status = OpenStatus::Open;
                reg.rows.push(again);
            }
            let loaded = load(&render_open_toml(&reg));
            judge(
                loaded,
                HarnessReason::OpenIdReused,
                5,
                &id,
                "tombstone-reused",
            )
        }
        "owner_input_copies_different_default" => {
            let id = "OPEN-SPARK-1";
            let mut text = render_open_toml(&reg);
            if apply_defect {
                let row = format!("question = \"{id}\"\n");
                let at = text.rfind(&row).expect("calendar row") + row.len();
                text.insert_str(at, "default = \"GPU results count in full\"\n");
            }
            let reason = HarnessReason::OpenRuleBroken;
            judge(
                load(&text),
                reason,
                CALENDAR_RULE,
                id,
                "calendar-copies-default",
            )
        }
        "open_spark_5_missing_calendar_row" => {
            let id = "OPEN-SPARK-5";
            if apply_defect {
                reg.owner_input.retain(|r| r.question_id() != Some(id));
            }
            let reason = HarnessReason::OpenRuleBroken;
            let loaded = load(&render_open_toml(&reg));
            judge(
                loaded,
                reason,
                CALENDAR_RULE,
                id,
                "owner-question-never-asked",
            )
        }
        "defaulted_open_tenfold_4_unnamed" => {
            // Without a record of the partial ten-fold gate the exit must name the default behind it.
            let (question, gate_id) = ("OPEN-TENFOLD-4", "GATE-TENFOLD-06");
            take_default(scratch, question, Milestone::M3).map_err(|e| e.to_string())?;
            let reg = load_register_with_options(scratch, &options).map_err(|e| e.to_string())?;
            let bytes = fs::read(scratch.join(GATES_PATH)).expect("read gate register");
            let mut gates = parse_register_bytes(&bytes, GATES_PATH).expect("parse gate register");
            let gate = gates.gates.iter_mut().find(|g| g.id == gate_id);
            let gate = gate.expect("partial ten-fold gate");
            if !apply_defect {
                gate.parts[0].status = Status::NoClaim;
                gate.parts[0].measured = "pooled ratio 1.4 on the CPU strata".to_owned();
            }
            let named = defaults_behind_gates(&reg, &gates, Milestone::M3)
                .into_iter()
                .find(|w| w.id == question && w.text.contains(gate_id));
            match named {
                None => Ok(()),
                Some(w) => Err(w.text.split(": ").next().unwrap_or_default().to_owned()),
            }
        }
        other => Err(format!("unknown calendar operation {other}")),
    }
}

/// Run the real production checker for one closed-bead operation on an isolated scratch tree.
/// When `apply_defect` is `false` (clean fixture OR inert plant), the edit is NOT applied;
/// returns `Ok(())` when the checker accepts the state, or `Err(reason)` when it rejects it.
fn run_closed_operation(ws: &Path, op: &str, apply_defect: bool) -> Result<(), String> {
    let scratch = scratch_dir(op);
    match op {
        "question_past_deadline_no_adr"
        | "default_adds_claim_row"
        | "reuse_tombstoned_open_id"
        | "owner_input_copies_different_default"
        | "open_spark_5_missing_calendar_row"
        | "defaulted_open_tenfold_4_unnamed" => {
            run_calendar_operation(ws, &scratch, op, apply_defect)
        }
        "pass_with_empty_controls" => {
            let (mut reg, _, ctx) = clean_pass_register(&scratch, true);
            if apply_defect {
                reg.gates[0].controls.clear();
            }
            let errs = validate_register(&reg, &ctx);
            if let Some(r) = find_reason(&errs, "pass-without-control") {
                return Err(r);
            }
            if !errs.is_empty() {
                return Err(format!("unexpected errors: {errs:?}"));
            }
            Ok(())
        }
        "pass_with_uncaught_control" => {
            let (reg, _, ctx) = clean_pass_register(&scratch, !apply_defect);
            let errs = validate_register(&reg, &ctx);
            if let Some(r) = find_reason(&errs, "control-not-caught") {
                return Err(r);
            }
            if !errs.is_empty() {
                return Err(format!("unexpected errors: {errs:?}"));
            }
            Ok(())
        }
        "pass_with_self_certified_session" => {
            let (mut reg, _, ctx) = clean_pass_register(&scratch, true);
            if apply_defect {
                reg.gates[0].parts[0].recorded.session = "s1".to_owned();
            }
            let errs = validate_register(&reg, &ctx);
            if let Some(r) = find_reason(&errs, "self-certified") {
                return Err(r);
            }
            if !errs.is_empty() {
                return Err(format!("unexpected errors: {errs:?}"));
            }
            Ok(())
        }
        "pass_with_dangling_evidence" => {
            let (mut reg, _, ctx) = clean_pass_register(&scratch, true);
            if apply_defect {
                reg.gates[0].parts[0].evidence = vec![
                    "ev:ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff"
                        .to_owned(),
                ];
            }
            let errs = validate_register(&reg, &ctx);
            if let Some(r) = find_reason(&errs, "evidence-unresolved") {
                return Err(r);
            }
            if !errs.is_empty() {
                return Err(format!("unexpected errors: {errs:?}"));
            }
            Ok(())
        }
        "pass_with_measured_eq_threshold" => {
            let (mut reg, _, ctx) = clean_pass_register(&scratch, true);
            if apply_defect {
                let thr = reg.gates[0].threshold.clone().unwrap_or_default();
                reg.gates[0].parts[0].measured = thr;
            }
            let errs = validate_register(&reg, &ctx);
            if let Some(r) = find_reason(&errs, "target-as-measurement") {
                return Err(r);
            }
            if !errs.is_empty() {
                return Err(format!("unexpected errors: {errs:?}"));
            }
            Ok(())
        }
        "hand_edit_readme_status_pass" => {
            let toml = "\
schema = \"frob.gates/1\"

[[gate]]
id = \"GATE-SYN-01\"
kind = \"convergence\"
claim = \"known-answer\"
claim_id = \"INV-SYN-01\"
section = \"40.1\"
threshold = \"err <= 1e-12\"
milestone = \"M0\"
tier = [\"G0:host\"]
controls = [\"NC-0001\"]

[[gate.part]]
milestone = \"M0\"
status = \"not-run\"
measured = \"\"
evidence = []
recorded = { date = \"\", session = \"\", implemented_by = \"\" }
";
            let rendered = readme_table(toml.as_bytes()).expect("render status table");
            let observed = if apply_defect {
                let edited = rendered.replacen("| open ", "| pass ", 1);
                assert_ne!(
                    edited, rendered,
                    "hand_edit_readme_status_pass must mutate a rendered status cell"
                );
                edited
            } else {
                rendered.clone()
            };
            if first_differing_line(&rendered, &observed).is_some() {
                return Err("hand-edit".to_owned());
            }
            Ok(())
        }
        "gate_with_two_claims" => {
            let claim_line = if apply_defect {
                "claim = [\"known-answer\", \"performance\"]"
            } else {
                "claim = \"known-answer\""
            };
            let toml = format!(
                "schema = \"frob.gates/1\"\n\n\
                 [[gate]]\n\
                 id = \"GATE-SYN-02\"\n\
                 kind = \"convergence\"\n\
                 {claim_line}\n\
                 claim_id = \"INV-SYN-02\"\n\
                 section = \"40.1\"\n\
                 threshold = \"err <= 1e-12\"\n\
                 milestone = \"M0\"\n\
                 tier = [\"G0:host\"]\n\
                 controls = [\"NC-0001\"]\n"
            );
            match parse_register_bytes(toml.as_bytes(), "scratch-two-claims.toml") {
                Ok(_) => Ok(()),
                Err(errs) => {
                    if let Some(r) = find_reason(&errs, "claim-not-one-of-seven") {
                        Err(r)
                    } else {
                        Err(format!("unexpected parse errors: {errs:?}"))
                    }
                }
            }
        }
        "shift_part_m2_to_m3_no_adr" => {
            let mut reg = load_register(&ws.join(GATES_PATH)).expect("load gates.toml");
            if apply_defect {
                let g = reg
                    .gates
                    .iter_mut()
                    .find(|g| g.id == "GATE-LEMMA-03")
                    .expect("find compiled M2 convergence gate GATE-LEMMA-03");
                let p = g
                    .parts
                    .iter_mut()
                    .find(|p| p.milestone == "M2")
                    .expect("GATE-LEMMA-03 M2 part");
                p.milestone = "M3".to_owned();
            }
            let lt = compute_load_table(&reg);
            if lt.convergence != EXPECTED_CONVERGENCE_LOAD {
                return Err("load-table-mismatch".to_owned());
            }
            Ok(())
        }
        "delete_convergence_row" => {
            let mut reg = load_register(&ws.join(GATES_PATH)).expect("load gates.toml");
            if apply_defect {
                reg.gates.retain(|g| g.id != "GATE-LEMMA-06");
            }
            let lt = compute_load_table(&reg);
            if lt.convergence != EXPECTED_CONVERGENCE_LOAD {
                return Err("convergence-count-mismatch".to_owned());
            }
            Ok(())
        }
        "kill_amendment_after_receipt" => {
            let (mut reg, _, ctx) = clean_kill_register(&scratch);
            reg.gates[0].kill.trigger = Some("ratio below 0.3".to_owned());
            reg.amendments.push(Amendment {
                id: "AMD-SYN-01".to_owned(),
                gate: "KILL-SYN-01".to_owned(),
                field: AmendmentField::Trigger,
                old: "ratio below 0.5".to_owned(),
                new: "ratio below 0.3".to_owned(),
                reason: "tighten trigger".to_owned(),
                date: if apply_defect {
                    "2026-11-25".to_owned()
                } else {
                    "2026-11-20".to_owned()
                },
                commit: COMMIT_SHA.to_owned(),
            });
            let mut errs = Vec::new();
            validate_kill_register(&reg, &ctx, &mut errs);
            if let Some(r) = find_reason(&errs, "amended-after-measurement") {
                return Err(r);
            }
            if !errs.is_empty() {
                return Err(format!("unexpected errors: {errs:?}"));
            }
            Ok(())
        }
        "kill_fallback_text_mutated" => {
            let (mut reg, _, ctx) = clean_kill_register(&scratch);
            if apply_defect {
                reg.gates[0].kill.fallback = Some("quietly re-scoped fallback text".to_owned());
            }
            let mut errs = Vec::new();
            validate_kill_register(&reg, &ctx, &mut errs);
            if let Some(r) = find_reason(&errs, "changed-without-amendment") {
                return Err(r);
            }
            if !errs.is_empty() {
                return Err(format!("unexpected errors: {errs:?}"));
            }
            Ok(())
        }
        "fired_kill_keeps_old_name" => {
            let (mut reg, _, ctx) = clean_kill_register(&scratch);
            reg.gates[0].kill.decisions[0].outcome = KillOutcome::Fired;
            reg.gates[0].kill.decisions[0].fallback_form = Some(if apply_defect {
                "original-capability-name-with-footnote".to_owned()
            } else {
                "fallback-worker-v1".to_owned()
            });
            let mut errs = Vec::new();
            validate_kill_register(&reg, &ctx, &mut errs);
            if let Some(r) = find_reason(&errs, "decision-fallback-form-invalid") {
                return Err(r);
            }
            if !errs.is_empty() {
                return Err(format!("unexpected errors: {errs:?}"));
            }
            Ok(())
        }
        "kill_decision_empty_receipts" => {
            let (mut reg, _, ctx) = clean_kill_register(&scratch);
            if apply_defect {
                reg.gates[0].kill.decisions[0].receipts.clear();
            }
            let mut errs = Vec::new();
            validate_kill_register(&reg, &ctx, &mut errs);
            if let Some(r) = find_reason(&errs, "evidence-unresolved") {
                return Err(r);
            }
            if !errs.is_empty() {
                return Err(format!("unexpected errors: {errs:?}"));
            }
            Ok(())
        }
        "edit_m0_part_to_m1" => {
            let mut reg = load_register(&ws.join(GATES_PATH)).expect("load gates.toml");
            if apply_defect {
                let g = reg
                    .gates
                    .iter_mut()
                    .find(|g| g.id == "GATE-LEMMA-06")
                    .expect("GATE-LEMMA-06");
                g.parts[0].milestone = "M1".to_owned();
            }
            let lt = compute_load_table(&reg);
            if lt.convergence != EXPECTED_CONVERGENCE_LOAD {
                return Err("load-table-mismatch".to_owned());
            }
            Ok(())
        }
        "gate_threshold_cites_weeks" => {
            let mut reg = load_register(&ws.join(GATES_PATH)).expect("load gates.toml");
            if apply_defect {
                let g = reg
                    .gates
                    .iter_mut()
                    .find(|g| g.id == "GATE-LEMMA-06")
                    .expect("GATE-LEMMA-06");
                g.threshold = Some("Complete within 6 weeks of M0".to_owned());
            }
            if reg
                .gates
                .iter()
                .filter_map(|g| g.threshold.as_deref())
                .any(threshold_cites_weeks)
            {
                return Err("threshold-cites-weeks".to_owned());
            }
            Ok(())
        }
        "unsupported_exit_timestamp" => {
            let raw_ms = fs::read_to_string(ws.join(MILESTONES_PATH)).expect("read milestones");
            let exited_val = if apply_defect {
                "2026-12-01T00:00:00Z"
            } else {
                "2026-12-05T00:00:00Z"
            };
            let edited = raw_ms
                .replacen("started = \"\"", "started = \"2026-11-23T00:00:00Z\"", 1)
                .replacen("exited = \"\"", &format!("exited = \"{exited_val}\""), 1);
            let scratch_ms = scratch.join(MILESTONES_PATH);
            fs::create_dir_all(scratch_ms.parent().expect("ms parent")).expect("mkdir ms");
            fs::write(&scratch_ms, edited.as_bytes()).expect("write scratch milestones");
            let ms = MilestoneRegistry::load(&scratch_ms).expect("load scratch milestones.toml");
            let events = vec![
                MilestoneEvent::InProgress {
                    milestone: MilestoneId::M0,
                    bead: "BD-001".to_owned(),
                    commit: COMMIT_SHA.to_owned(),
                    utc_ts: "2026-11-23T00:00:00Z".to_owned(),
                },
                MilestoneEvent::ExitRecord {
                    milestone: MilestoneId::M0,
                    path: "docs/delivery/exits/M0/EXIT.md".to_owned(),
                    commit: COMMIT_SHA.to_owned(),
                    utc_ts: "2026-12-05T00:00:00Z".to_owned(),
                },
            ];
            match ms.times_supported(MilestoneId::M0, &events) {
                Ok(()) => Ok(()),
                Err(_) => Err("exit-time-unsupported".to_owned()),
            }
        }
        "delete_late_gate_row" => {
            let mut reg = load_register(&ws.join(GATES_PATH)).expect("load gates.toml");
            if apply_defect {
                let victim = LATE_CONVERGENCE_IDS[0];
                reg.gates.retain(|g| g.id != victim);
            }
            let counts = late_counts(&reg);
            let parts_sum: usize = late_parts_by_exit(&reg).iter().sum();
            if counts.late_convergence != 76 || counts.late_kill != 25 || parts_sum != 90 {
                return Err("late-gate-count-mismatch".to_owned());
            }
            Ok(())
        }
        "truncate_late_gate_brief" => {
            let mut reg = load_register(&ws.join(GATES_PATH)).expect("load gates.toml");
            let plan = fs::read_to_string(ws.join(PLAN_PATH)).expect("read plan");
            if apply_defect {
                let victim = LATE_CONVERGENCE_IDS[0];
                let g = reg
                    .gates
                    .iter_mut()
                    .find(|g| g.id == victim)
                    .expect("late gate");
                g.threshold = Some("Abridged index stub...".to_owned());
            }
            let findings = check_no_truncated_brief(&reg, &plan);
            if !findings.is_empty() {
                return Err("truncated-brief".to_owned());
            }
            Ok(())
        }
        "expodomain_sensorium_owner" => {
            let mut reg = load_register(&ws.join(GATES_PATH)).expect("load gates.toml");
            if apply_defect {
                let g = reg
                    .gates
                    .iter_mut()
                    .find(|g| g.id == "KILL-EXPODOMAIN")
                    .expect("KILL-EXPODOMAIN");
                g.section = "20.21".to_owned();
            }
            let findings = check_name_collisions(&reg);
            if !findings.is_empty() {
                return Err("kill-name-collision".to_owned());
            }
            Ok(())
        }
        "merge_advect_into_kill_film" => {
            let mut reg = load_register(&ws.join(GATES_PATH)).expect("load gates.toml");
            let seeds = seeded_kill_rows(ledger_body::SEEDS);
            let advect_trigger = seeds
                .get("KILL-ADVECT")
                .expect("KILL-ADVECT seed")
                .trigger
                .clone();
            if apply_defect {
                let g = reg
                    .gates
                    .iter_mut()
                    .find(|g| g.id == "KILL-FILM")
                    .expect("KILL-FILM");
                g.kill.trigger = Some(advect_trigger);
            }
            let mut ctx = ValidationContext {
                enforce_recurring_flags: false,
                ..ValidationContext::default()
            };
            ctx.kill.seeded_kill_rows = Some(seeds);
            let mut errs = Vec::new();
            // Validate only body rows present in `seeds`.
            let mut sub_reg = reg.clone();
            sub_reg.gates.retain(|g| {
                g.is_kill()
                    && ctx
                        .kill
                        .seeded_kill_rows
                        .as_ref()
                        .is_some_and(|m| m.contains_key(&g.id))
            });
            validate_kill_register(&sub_reg, &ctx, &mut errs);
            if let Some(r) = find_reason(&errs, "changed-without-amendment") {
                return Err(r);
            }
            if !errs.is_empty() {
                return Err(format!("unexpected errors: {errs:?}"));
            }
            Ok(())
        }
        "kill_family_single_clause_fire" => {
            let reading = ledger_mind1::FamilyReading {
                held_out_below_70: ledger_mind1::Ratio { num: 60, den: 100 },
                fine_tune_share: ledger_mind1::Ratio { num: 10, den: 100 },
                pilot_falsifier_holds: false,
            };
            let exact_conj = ledger_mind1::kill_family_fired(reading);
            let evaluated = if apply_defect {
                // Planted disjunction shortcut: either clause alone fires KILL-FAMILY.
                reading.held_out_below_70.above(1, 2) || reading.fine_tune_share.above(20, 100)
            } else {
                exact_conj
            };
            if evaluated != exact_conj {
                return Err("kill-family-disjunction".to_owned());
            }
            Ok(())
        }
        "false_cert_leaves_kind_in_service" => {
            let mut rec =
                ledger_mind2::FalseCertRecord::on_false_certificate(ProofKind::LpPrimal, &["c1"]);
            if apply_defect {
                rec.state = ledger_mind2::ProofKindState::InService;
            }
            match ledger_mind2::check_false_cert_record(&rec) {
                Ok(()) => Ok(()),
                Err(ledger_mind2::FalseCertRefusal::KindLeftInService) => {
                    Err("false-cert-kind-in-service".to_owned())
                }
                Err(other) => Err(format!("unexpected refusal: {other:?}")),
            }
        }
        "kill_mcp_fired_without_upstream_attempts" => {
            let mut reg = load_register(&ws.join(GATES_PATH)).expect("load gates.toml");
            let upstream = ledger_record::McpUpstream {
                int_fmcp_01_passed: false,
                fd_fmcp_01_attempted: false,
                fd_asup_01_attempted: false,
            };
            if apply_defect {
                let mcp = reg
                    .gates
                    .iter_mut()
                    .find(|g| g.id == "KILL-MCP")
                    .expect("KILL-MCP");
                mcp.kill.decisions.push(KillDecision {
                    outcome: KillOutcome::Fired,
                    adr: "docs/adr/ADR-KILL-MCP-EARLY.md".to_owned(),
                    date: "2026-11-24".to_owned(),
                    session: "s2".to_owned(),
                    receipts: vec!["0".repeat(64)],
                    exit: Some("M0".to_owned()),
                    scope: None,
                    reading: None,
                    deferred_to: None,
                    reason: None,
                    fallback_form: None,
                });
            }
            let errs = ledger_record::check_record_rows(&reg, Some(&upstream));
            if let Some(r) = find_reason(&errs, "kill-mcp-fired-early") {
                return Err(r);
            }
            if !errs.is_empty() {
                return Err(format!("unexpected errors: {errs:?}"));
            }
            Ok(())
        }
        "late_kill_empty_decided" => {
            let (mut reg, _, mut ctx) = clean_kill_register(&scratch);
            ctx.kill.seeded_kill_rows = None;
            reg.gates[0].kill.decisions.clear();
            reg.gates[0].kill.reread.clear();
            if apply_defect {
                reg.gates[0].kill.decided = None;
                reg.gates[0].kill.reads.clear();
            }
            let mut errs = Vec::new();
            validate_kill_register(&reg, &ctx, &mut errs);
            if let Some(r) = find_reason(&errs, "kill-missing-decided") {
                return Err(r);
            }
            if !errs.is_empty() {
                return Err(format!("unexpected errors: {errs:?}"));
            }
            Ok(())
        }
        "bet_held_with_not_run_decider" => {
            let bets = BetRegister::from_path(&ws.join(BETS_REGISTRY_PATH)).expect("load bets");
            let gates_bytes = fs::read(ws.join(GATES_PATH)).expect("read gates.toml");
            let snap = GateSnapshot::from_bytes(&gates_bytes).expect("parse GateSnapshot");
            let bet09 = bets.get("BET-09").expect("BET-09");
            let ctx = BetDecisionContext::from_snapshot(&snap, None);
            let declared = if apply_defect { "held" } else { "open" };
            match audit_declared_bet_status(bet09, declared, &snap, &ctx, "M2") {
                Ok(()) => Ok(()),
                Err(err) if err.reason == REASON_BET_HELD_ON_NOT_RUN => Err(err.reason),
                Err(other) => Err(format!("unexpected bet audit finding: {other}")),
            }
        }
        "bet_cites_unlisted_decider" => {
            let bets = BetRegister::from_path(&ws.join(BETS_REGISTRY_PATH)).expect("load bets");
            let rev = build_reverse_index(&bets);
            let gate_id = if apply_defect {
                "GATE-SPARK-01"
            } else {
                "GATE-SPARK-04"
            };
            match check_bet_citation(
                &rev,
                &BetGateCitation {
                    source: "report:M2".to_owned(),
                    bet_id: "BET-09".to_owned(),
                    gate_id: gate_id.to_owned(),
                },
            ) {
                Ok(()) => Ok(()),
                Err(err) if err.reason == REASON_BET_DECIDER_NOT_LISTED => Err(err.reason),
                Err(other) => Err(format!("unexpected bet citation finding: {other}")),
            }
        }
        "failed_bet_undecided_at_exit" => {
            let bets = BetRegister::from_path(&ws.join(BETS_REGISTRY_PATH)).expect("load bets");
            let mut reg = load_register(&ws.join(GATES_PATH)).expect("load gates.toml");
            if apply_defect {
                let receipt = commit_failed_reflex_receipt(&scratch, "0.72");
                let g = reg
                    .gates
                    .iter_mut()
                    .find(|g| g.id == "GATE-REFLEX-02")
                    .expect("GATE-REFLEX-02");
                let at = g.parts.iter().position(|p| p.milestone == "M3");
                let p = &mut g.parts[at.unwrap_or(0)];
                p.status = Status::Fail;
                p.measured = "0.72".to_owned();
                p.receipt = receipt;
            }
            let ctrls = Controls::default();
            let opts = ExitQueryOptions {
                root: Some(&scratch),
                bets: Some(&bets),
                check_bet_ledgers: true,
                ..ExitQueryOptions::default()
            };
            let rep = query_exit_in_memory("M3", &reg, None, &ctrls, &[], None, &opts)
                .expect("query_exit_in_memory M3");
            if rep
                .blocking
                .iter()
                .any(|b| b.gate_id == "BET-06" && b.reason == REASON_FAILED_BET_UNDECIDED)
            {
                return Err(REASON_FAILED_BET_UNDECIDED.to_owned());
            }
            Ok(())
        }
        "add_device_only_gate_m2" => {
            let live_reg = load_register(&ws.join(GATES_PATH)).expect("load gates.toml");
            let bets = BetRegister::from_path(&ws.join(BETS_REGISTRY_PATH)).expect("load bets");
            let milestones =
                MilestoneRegistry::load(&ws.join(MILESTONES_PATH)).expect("load milestones");
            let (controls, _) = Controls::load(ws).expect("load controls");
            let pilots = load_pilots(ws).expect("load pilots");
            let reg = if apply_defect {
                plant_device_only_gate_in_m2(&live_reg, "GATE-SPARK-99-DEVICE-ONLY")
            } else {
                live_reg
            };
            let outcome = rehearse_row(
                FallbackRowId::M2NoGpu,
                &reg,
                &bets,
                Some(&milestones),
                &controls,
                Some(&pilots),
                Some(ws),
            )
            .expect("rehearse M2NoGpu");
            if outcome.with_decision.verdict != ExitVerdict::ExitReady {
                return Err(outcome
                    .diagnostic_reason
                    .unwrap_or_else(|| REASON_DEVICE_ONLY_GATE_IN_M2.to_owned()));
            }
            Ok(())
        }
        "fallback_exit_missing_kill_decision" => {
            let live_reg = load_register(&ws.join(GATES_PATH)).expect("load gates.toml");
            let bets = BetRegister::from_path(&ws.join(BETS_REGISTRY_PATH)).expect("load bets");
            let milestones =
                MilestoneRegistry::load(&ws.join(MILESTONES_PATH)).expect("load milestones");
            let (controls, _) = Controls::load(ws).expect("load controls");
            let pilots = load_pilots(ws).expect("load pilots");
            let outcome = rehearse_row(
                FallbackRowId::M0Bet04Worker,
                &live_reg,
                &bets,
                Some(&milestones),
                &controls,
                Some(&pilots),
                Some(ws),
            )
            .expect("rehearse M0Bet04Worker");
            let report = if apply_defect {
                &outcome.without_decision
            } else {
                &outcome.with_decision
            };
            if report.verdict != ExitVerdict::ExitReady {
                return Err("fallback-exit-without-decision".to_owned());
            }
            Ok(())
        }
        "edit_earlier_kill_decision_in_place" => {
            let (mut reg, receipt_hex, mut ctx) = clean_kill_register(&scratch);
            let prev_entry = reg.gates[0].kill.decisions[0].clone();
            ctx.kill
                .previous_decisions
                .insert("KILL-SYN-01".to_owned(), vec![prev_entry]);
            let adr2_rel = "docs/adr/ADR-KILL-SYN-01-M7.md";
            fs::write(scratch.join(adr2_rel), "# ADR-KILL-SYN-01 M7\n").expect("write adr2");
            if apply_defect {
                reg.gates[0].kill.decisions[0].outcome = KillOutcome::Fired;
                reg.gates[0].kill.decisions[0].exit = Some("M7".to_owned());
            } else {
                reg.gates[0].kill.decisions.push(KillDecision {
                    outcome: KillOutcome::Fired,
                    adr: adr2_rel.to_owned(),
                    date: "2026-12-01".to_owned(),
                    session: "s2".to_owned(),
                    receipts: vec![receipt_hex],
                    exit: Some("M7".to_owned()),
                    scope: None,
                    reading: None,
                    deferred_to: None,
                    reason: None,
                    fallback_form: None,
                });
            }
            let mut errs = Vec::new();
            validate_kill_register(&reg, &ctx, &mut errs);
            if let Some(r) = find_reason(&errs, "decision-entry-edited") {
                return Err(r);
            }
            if !errs.is_empty() {
                return Err(format!("unexpected errors: {errs:?}"));
            }
            Ok(())
        }
        "int_ftui_01_blocks_exit_true" => {
            let mut reg = load_register(&ws.join(GATES_PATH)).expect("load gates.toml");
            if apply_defect {
                let g = reg
                    .gates
                    .iter_mut()
                    .find(|g| g.id == "INT-FTUI-01")
                    .expect("INT-FTUI-01");
                g.blocks_exit = true;
            }
            for &sid in &SIBLING_NON_BLOCKING {
                let g = reg.get(sid).expect("sibling admission gate present");
                if g.blocks_exit {
                    return Err("sibling-pilot-blocks-exit".to_owned());
                }
            }
            Ok(())
        }
        "kill_mcp_empty_reread" => {
            let mut reg = load_register(&ws.join(GATES_PATH)).expect("load gates.toml");
            if apply_defect {
                let mcp = reg
                    .gates
                    .iter_mut()
                    .find(|g| g.id == "KILL-MCP")
                    .expect("KILL-MCP");
                mcp.kill.reread.clear();
            }
            let sum: usize = compute_load_table(&reg).kill_plan.iter().sum();
            if sum != 113 {
                return Err("kill-decisions-sum-mismatch".to_owned());
            }
            Ok(())
        }
        "kill_row_adds_claim_field" => {
            let claim_line = if apply_defect {
                "claim = \"known-answer\"\n"
            } else {
                ""
            };
            let toml = format!(
                "schema = \"frob.gates/1\"\n\n\
                 [[gate]]\n\
                 id = \"KILL-SYN-CLAIM\"\n\
                 kind = \"kill\"\n\
                 section = \"40.1\"\n\
                 {claim_line}\
                 trigger = \"ratio below 0.5\"\n\
                 fallback = \"ship fallback-worker-v1 mode\"\n\
                 decided = \"M3\"\n\
                 mode = \"exit\"\n\
                 reads = [\"GATE-KIN-01\"]\n"
            );
            match parse_register_bytes(toml.as_bytes(), "scratch-kill-claim.toml") {
                Ok(reg) => {
                    let ctx = ValidationContext {
                        enforce_recurring_flags: false,
                        ..ValidationContext::default()
                    };
                    let errs = validate_register(&reg, &ctx);
                    if !errs.is_empty() {
                        return Err(format!("unexpected errors: {errs:?}"));
                    }
                    Ok(())
                }
                Err(errs) => {
                    if let Some(r) = find_reason(&errs, "kill-row-measurement-field") {
                        Err(r)
                    } else {
                        Err(format!("unexpected parse errors: {errs:?}"))
                    }
                }
            }
        }
        "fail_part_empty_receipt" => {
            let (mut reg, receipt_hex, ctx) = clean_pass_register(&scratch, true);
            reg.gates[0].parts[0] = Part {
                milestone: "M0".to_owned(),
                scope: None,
                status: Status::Fail,
                measured: "0.41".to_owned(),
                commit: COMMIT_SHA.to_owned(),
                command: "cargo test -p frob-conformance --test g0_laws -- GATE-KIN-01".to_owned(),
                receipt: if apply_defect {
                    String::new()
                } else {
                    receipt_hex
                },
                fingerprint: "fp:host-x86_64-0001".to_owned(),
                seed: "0".to_owned(),
                evidence: vec![VALID_EVIDENCE_ID.to_owned()],
                recorded: Recorded {
                    date: "2026-11-24".to_owned(),
                    session: "s2".to_owned(),
                    implemented_by: "s1".to_owned(),
                },
                detail: None,
                kill_gate: None,
                fallback: None,
                open_question: None,
            };
            let errs = validate_register(&reg, &ctx);
            if let Some(r) = find_reason(&errs, "evidence-unresolved") {
                return Err(r);
            }
            if !errs.is_empty() {
                return Err(format!("unexpected errors: {errs:?}"));
            }
            Ok(())
        }
        "kill_d1_family_cuda_scope" => {
            let (mut reg, _, mut ctx) = clean_kill_register(&scratch);
            ctx.kill.seeded_kill_rows = None;
            reg.gates[0].id = "KILL-D1".to_owned();
            reg.gates[0].kill.scope_kind = Some(ScopeKind::Backend);
            reg.gates[0].kill.decisions[0].scope = Some(if apply_defect {
                "family:cuda".to_owned()
            } else {
                "backend:gpu-cuda".to_owned()
            });
            sync_decision_adrs(&scratch, &mut reg.gates[0]);
            let errs = validate_register(&reg, &ctx);
            if let Some(r) = find_reason(&errs, "decision-scope-invalid") {
                return Err(r);
            }
            if !errs.is_empty() {
                return Err(format!("unexpected errors: {errs:?}"));
            }
            Ok(())
        }
        "kill_shortgrad_duplicate_m6_entry" => {
            let (mut reg, receipt_hex, mut ctx) = clean_kill_register(&scratch);
            ctx.kill.seeded_kill_rows = None;
            reg.gates[0].id = "KILL-SHORTGRAD".to_owned();
            reg.gates[0].kill.decided = Some("M6".to_owned());
            reg.gates[0].kill.reread.clear();
            reg.gates[0].kill.decisions[0].exit = Some("M6".to_owned());
            reg.gates[0].kill.decisions.push(KillDecision {
                outcome: KillOutcome::NotFired,
                adr: String::new(),
                date: "2026-11-25".to_owned(),
                session: "s2".to_owned(),
                receipts: vec![receipt_hex],
                exit: Some("M6".to_owned()),
                scope: None,
                reading: if apply_defect {
                    None
                } else {
                    Some(DecisionReading::Final)
                },
                deferred_to: None,
                reason: None,
                fallback_form: None,
            });
            sync_decision_adrs(&scratch, &mut reg.gates[0]);
            let mut errs = Vec::new();
            validate_kill_register(&reg, &ctx, &mut errs);
            if let Some(r) = find_reason(&errs, "decision-entry-duplicate") {
                return Err(r);
            }
            if !errs.is_empty() {
                return Err(format!("unexpected errors: {errs:?}"));
            }
            Ok(())
        }
        "unseeded_kill_without_introduce" => {
            let (mut reg, _, mut ctx) = clean_kill_register(&scratch);
            ctx.kill.seeded_kill_rows = Some(BTreeMap::new());
            reg.gates[0].id = "KILL-CUSTOM-LATE".to_owned();
            sync_decision_adrs(&scratch, &mut reg.gates[0]);
            if !apply_defect {
                let intro_seed = SeededKillRow {
                    trigger: "ratio below 0.5".to_owned(),
                    fallback: "ship fallback-worker-v1 mode".to_owned(),
                    decided: Some("M3".to_owned()),
                    mode: KillMode::Exit,
                    reads: vec!["GATE-KIN-01".to_owned()],
                };
                reg.amendments.push(Amendment {
                    id: "AMD-INTRO-01".to_owned(),
                    gate: "KILL-CUSTOM-LATE".to_owned(),
                    field: AmendmentField::Introduce,
                    old: String::new(),
                    new: frob_conformance::register::kill::format_introduce_inline_table(
                        &intro_seed,
                    ),
                    reason: "introduce late kill gate".to_owned(),
                    date: "2026-11-20".to_owned(),
                    commit: COMMIT_SHA.to_owned(),
                });
            }
            let mut errs = Vec::new();
            validate_kill_register(&reg, &ctx, &mut errs);
            if let Some(r) = find_reason(&errs, "changed-without-amendment") {
                return Err(r);
            }
            if !errs.is_empty() {
                return Err(format!("unexpected errors: {errs:?}"));
            }
            Ok(())
        }
        other => Err(format!(
            "closed row operation `{other}` has no live evaluator"
        )),
    }
}

fn strip_rust_comments_and_strings(src: &str) -> String {
    let chars: Vec<char> = src.chars().collect();
    let n = chars.len();
    let mut out = String::with_capacity(src.len());
    let mut i = 0usize;
    let mut prev_ident = false;

    while i < n {
        let ch = chars[i];
        // Line comment: `// ...`
        if ch == '/' && i + 1 < n && chars[i + 1] == '/' {
            i += 2;
            while i < n && chars[i] != '\n' {
                i += 1;
            }
            prev_ident = false;
            continue;
        }
        // Nested block comment: `/* ... */`
        if ch == '/' && i + 1 < n && chars[i + 1] == '*' {
            let mut depth = 1usize;
            i += 2;
            while i < n && depth > 0 {
                if chars[i] == '/' && i + 1 < n && chars[i + 1] == '*' {
                    depth += 1;
                    i += 2;
                } else if chars[i] == '*' && i + 1 < n && chars[i + 1] == '/' {
                    depth -= 1;
                    i += 2;
                } else {
                    if chars[i] == '\n' {
                        out.push('\n');
                    } else {
                        out.push(' ');
                    }
                    i += 1;
                }
            }
            prev_ident = false;
            continue;
        }
        // Raw string literal: `r"..."`, `r#"..."#`, `br#"..."#`, `cr#"..."#`
        if !prev_ident {
            let r_pos = if ch == 'r' {
                Some(i)
            } else if matches!(ch, 'b' | 'c') && i + 1 < n && chars[i + 1] == 'r' {
                Some(i + 1)
            } else {
                None
            };
            if let Some(rp) = r_pos {
                let mut k = rp + 1;
                while k < n && chars[k] == '#' {
                    k += 1;
                }
                if k < n && chars[k] == '"' {
                    let hashes = k - (rp + 1);
                    out.push(' ');
                    i = k + 1;
                    while i < n {
                        if chars[i] == '"' {
                            let mut end_h = 0usize;
                            while end_h < hashes && i + 1 + end_h < n && chars[i + 1 + end_h] == '#'
                            {
                                end_h += 1;
                            }
                            if end_h == hashes {
                                i += 1 + hashes;
                                break;
                            }
                        }
                        if chars[i] == '\n' {
                            out.push('\n');
                        } else {
                            out.push(' ');
                        }
                        i += 1;
                    }
                    prev_ident = false;
                    continue;
                }
            }
        }
        // Normal string literal: `"..."`
        if ch == '"' {
            out.push('"');
            i += 1;
            while i < n {
                if chars[i] == '\\' && i + 1 < n {
                    if chars[i + 1] == '\n' {
                        out.push('\n');
                    } else {
                        out.push(' ');
                    }
                    i += 2;
                    continue;
                }
                if chars[i] == '"' {
                    out.push('"');
                    i += 1;
                    break;
                }
                if chars[i] == '\n' {
                    out.push('\n');
                } else {
                    out.push(' ');
                }
                i += 1;
            }
            prev_ident = false;
            continue;
        }
        // Character literal: `'x'` or `'\x'` (distinguished from lifetime `'a`)
        if ch == '\'' {
            if i + 3 < n && chars[i + 1] == '\\' && chars[i + 3] == '\'' {
                out.push_str("    ");
                i += 4;
                prev_ident = false;
                continue;
            }
            if i + 2 < n && chars[i + 1] != '\'' && chars[i + 1] != '\n' && chars[i + 2] == '\'' {
                out.push_str("   ");
                i += 3;
                prev_ident = false;
                continue;
            }
        }
        out.push(ch);
        prev_ident = ch.is_ascii_alphanumeric() || ch == '_';
        i += 1;
    }
    out
}

fn parse_fn_name_after_attrs(rest: &str) -> Option<String> {
    let mut s = rest.trim_start();
    loop {
        if let Some(after) = s.strip_prefix("pub") {
            let next = after.chars().next();
            if next.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_') {
                return None;
            }
            let after_ws = after.trim_start();
            if let Some(in_paren) = after_ws.strip_prefix('(') {
                let close = in_paren.find(')')?;
                s = in_paren[close + 1..].trim_start();
            } else {
                s = after_ws;
            }
            continue;
        }
        let mut advanced = false;
        for kw in ["default", "const", "async", "unsafe", "extern"] {
            if let Some(after) = s.strip_prefix(kw) {
                let next = after.chars().next();
                if next.is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_') {
                    let mut next_s = after.trim_start();
                    if kw == "extern" && next_s.starts_with('"') {
                        let end_q = next_s[1..].find('"')?;
                        next_s = next_s[2 + end_q..].trim_start();
                    }
                    s = next_s;
                    advanced = true;
                    break;
                }
            }
        }
        if !advanced {
            break;
        }
    }
    let after_fn = s.strip_prefix("fn")?;
    let next = after_fn.chars().next()?;
    if !next.is_whitespace() {
        return None;
    }
    let ident_start = after_fn.trim_start();
    let ident_len = ident_start
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
        .count();
    if ident_len == 0 {
        return None;
    }
    let ident = &ident_start[..ident_len];
    let after_ident = ident_start[ident_len..].trim_start();
    if after_ident.starts_with('(') || after_ident.starts_with('<') {
        Some(ident.to_owned())
    } else {
        None
    }
}

fn collect_test_fns_in_source(src: &str, out: &mut BTreeSet<String>) {
    let cleaned = strip_rust_comments_and_strings(src);
    let bytes = cleaned.as_bytes();
    let n = bytes.len();
    let mut pos = 0usize;
    let mut saw_test = false;
    let mut saw_ignore = false;

    while pos < n {
        while pos < n && bytes[pos].is_ascii_whitespace() {
            pos += 1;
        }
        if pos >= n {
            break;
        }
        let rest = &cleaned[pos..];
        if rest.starts_with("#[") {
            let mut i = pos + 2;
            let mut depth = 1usize;
            while i < n && depth > 0 {
                match bytes[i] {
                    b'[' => depth += 1,
                    b']' => depth -= 1,
                    _ => {}
                }
                i += 1;
            }
            if depth == 0 {
                let inner = &cleaned[pos + 2..i - 1];
                let compact: String = inner.chars().filter(|c| !c.is_whitespace()).collect();
                if compact == "test" || compact.ends_with("::test") {
                    saw_test = true;
                } else if compact == "ignore"
                    || compact.starts_with("ignore=")
                    || compact.starts_with("ignore(")
                {
                    saw_ignore = true;
                }
            }
            pos = i;
            continue;
        }
        if rest.starts_with("#![") {
            let mut i = pos + 3;
            let mut depth = 1usize;
            while i < n && depth > 0 {
                match bytes[i] {
                    b'[' => depth += 1,
                    b']' => depth -= 1,
                    _ => {}
                }
                i += 1;
            }
            saw_test = false;
            saw_ignore = false;
            pos = i;
            continue;
        }
        if saw_test || saw_ignore {
            if saw_test
                && !saw_ignore
                && let Some(fn_name) = parse_fn_name_after_attrs(rest)
            {
                out.insert(fn_name);
            }
            saw_test = false;
            saw_ignore = false;
        }
        let Some(first_ch) = rest.chars().next() else {
            break;
        };
        let step = first_ch.len_utf8();
        match rest[step..].find('#') {
            Some(rel) => pos += step + rel,
            None => break,
        }
    }
}

fn walk_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            walk_rs_files(&p, out);
        } else if p.extension().and_then(|s| s.to_str()) == Some("rs") {
            out.push(p);
        }
    }
}

/// Discover all non-ignored `#[test]` functions across the workspace's conformance, core, and
/// xtask crates under `ws`, excluding `crates/frob-conformance/tests/register_controls.rs` so
/// this harness can never satisfy a bound catching test from itself (`N40-CX` binding rule 4).
fn discover_workspace_test_fns(ws: &Path) -> BTreeSet<String> {
    let mut files = Vec::new();
    for crate_name in ["frob-conformance", "xtask", "frob-core"] {
        for sub in ["src", "tests"] {
            let dir = ws.join("crates").join(crate_name).join(sub);
            if dir.is_dir() {
                walk_rs_files(&dir, &mut files);
            }
        }
    }
    let self_rel = "crates/frob-conformance/tests/register_controls.rs";
    let mut out = BTreeSet::new();
    for abs in files {
        let rel = abs
            .strip_prefix(ws)
            .unwrap_or(&abs)
            .to_string_lossy()
            .replace('\\', "/");
        if rel == self_rel {
            continue;
        }
        if let Ok(src) = fs::read_to_string(&abs) {
            collect_test_fns_in_source(&src, &mut out);
        }
    }
    out
}

fn workspace_test_fns_for(ws: &Path) -> BTreeSet<String> {
    let live = real_workspace_root();
    if ws == live {
        LIVE_WORKSPACE_TEST_FNS
            .get_or_init(|| discover_workspace_test_fns(&live))
            .clone()
    } else {
        discover_workspace_test_fns(ws)
    }
}

fn evaluate_row(
    ws: &Path,
    cxs: &Counterexamples,
    spec: &RegisterControlSpec,
    milestone: &str,
    inert_override: bool,
) -> RowOutcome {
    let present_tests = workspace_test_fns_for(ws);
    evaluate_row_with_tests(ws, cxs, spec, milestone, inert_override, &present_tests)
}

fn evaluate_row_with_tests(
    ws: &Path,
    cxs: &Counterexamples,
    spec: &RegisterControlSpec,
    milestone: &str,
    inert_override: bool,
    present_tests: &BTreeSet<String>,
) -> RowOutcome {
    let row = cxs
        .get(spec.cx_id)
        .expect("missing N40-CX row in counterexamples.toml");
    let due = row
        .due
        .as_deref()
        .expect("N40-CX row must carry due milestone")
        .to_owned();
    let edit = load_edit_fixture(ws, spec.plant).expect("load N40-CX edit fixture");
    assert_eq!(edit.cx_id, spec.cx_id);
    assert_eq!(edit.slug, spec.slug);
    assert_eq!(edit.plant, spec.plant);
    assert_eq!(edit.due, due);
    assert_eq!(edit.operation, spec.operation);
    assert_eq!(edit.catching_test, spec.catching_test);
    assert_eq!(edit.expected_reason, spec.expected_reason);

    if milestone_ord(&due) > milestone_ord(milestone) {
        return RowOutcome::Pending {
            beads: spec.catching_beads.to_vec(),
            due,
        };
    }
    if !spec.catching_bead_closed {
        return RowOutcome::Stale {
            beads: spec.catching_beads.to_vec(),
            due,
        };
    }
    if !present_tests.contains(spec.catching_test) {
        return RowOutcome::NotCaught {
            detail: format!(
                "missing-bound-test: {} ({}) bound #[test] `fn {}` absent from workspace ({})",
                spec.cx_id,
                spec.slug,
                spec.catching_test,
                spec.catching_beads.join(",")
            ),
        };
    }

    // 1. Clean fixture MUST pass.
    if let Err(why) = run_closed_operation(ws, spec.operation, false) {
        return RowOutcome::NotCaught {
            detail: format!("clean fixture unexpectedly failed: {why}"),
        };
    }
    // 2. Planted fixture (or inert no-op if `inert_override == true`) MUST fail with expected_reason.
    match run_closed_operation(ws, spec.operation, !inert_override) {
        Ok(()) => RowOutcome::NotCaught {
            detail: format!(
                "{} ({}) passed under plant `{}` (inert_override={inert_override}); expected `{}`",
                spec.cx_id, spec.slug, spec.plant, spec.expected_reason
            ),
        },
        Err(obs) if obs == spec.expected_reason => RowOutcome::Caught {
            observed_reason: obs,
        },
        Err(obs) => RowOutcome::NotCaught {
            detail: format!(
                "{} ({}) failed with `{obs}`, expected `{}`",
                spec.cx_id, spec.slug, spec.expected_reason
            ),
        },
    }
}

fn run_single_row_case(cx_id: &str) {
    let ws = active_root();
    let ms = active_milestone();
    let (cxs, _) = Counterexamples::load(&ws).expect("load counterexamples.toml");
    let spec = spec_by_cx(cx_id);
    match evaluate_row(&ws, &cxs, spec, &ms, false) {
        RowOutcome::Caught { observed_reason } => {
            assert_eq!(observed_reason, spec.expected_reason);
        }
        RowOutcome::Pending { beads, due } => {
            println!("pending: {} ({}) due={due}", beads.join(","), spec.cx_id);
        }
        RowOutcome::Stale { beads, due } => {
            println!("stale: {} ({}) due={due}", beads.join(","), spec.cx_id);
        }
        RowOutcome::NotCaught { detail } => {
            assert_eq!(
                spec.cx_id, "",
                "binding check failed for {}: {detail}",
                spec.cx_id
            );
        }
    }
}

/// Read milestone (`"M0"`..`"M8"`) for a bead key from `planning/fable/beads/defs/U40/<key>.md`.
fn bead_milestone_from_defs(ws: &Path, bead_key: &str) -> String {
    let p = ws
        .join("planning/fable/beads/defs/U40")
        .join(format!("{bead_key}.md"));
    let text = fs::read_to_string(&p).expect("read bead def markdown");
    text.lines()
        .find_map(|line| {
            let rest = line.trim().strip_prefix("milestone:")?;
            let ms = rest.trim().trim_matches('"').trim_matches('\'');
            (!ms.is_empty()).then(|| ms.to_owned())
        })
        .expect("bead def must contain milestone front matter")
}

fn subset_allocations(root: &Path) -> AllocationLedger {
    let mut ledger = AllocationLedger::load(root).expect("load allocations.toml");
    for block in &mut ledger.blocks {
        if matches!(block.status, BlockStatus::Filled | BlockStatus::Closed) {
            block.status = BlockStatus::Reserved;
        }
    }
    ledger
}

// ============================================================================
// 1. Named Unit Tests from N40-CX Test Plan (7 tests)
// ============================================================================

#[test]
fn register_controls_bite() {
    let ws = active_root();
    let ms = active_milestone();
    let (cxs, _) = Counterexamples::load(&ws).expect("load counterexamples.toml");
    assert_eq!(REGISTER_CONTROLS_TABLE.len(), N40_CX_COUNT);

    let mut caught = 0usize;
    let mut pending = 0usize;
    let mut stale = 0usize;
    let present_tests = workspace_test_fns_for(&ws);

    for spec in REGISTER_CONTROLS_TABLE {
        match evaluate_row_with_tests(&ws, &cxs, spec, &ms, false, &present_tests) {
            RowOutcome::Caught { observed_reason } => {
                assert_eq!(observed_reason, spec.expected_reason);
                caught += 1;
            }
            RowOutcome::Pending { beads, due } => {
                println!("pending: {} ({}) due={due}", beads.join(","), spec.cx_id);
                pending += 1;
            }
            RowOutcome::Stale { beads, due } => {
                println!("stale: {} ({}) due={due}", beads.join(","), spec.cx_id);
                stale += 1;
            }
            RowOutcome::NotCaught { detail } => {
                panic!("{} ({}) not caught: {detail}", spec.cx_id, spec.slug);
            }
        }
    }

    assert_eq!(caught + pending + stale, N40_CX_COUNT);
    assert!(
        caught >= 30,
        "expected >= 30 closed M0 register controls caught, got {caught}"
    );
    if ms == "M0" {
        assert_eq!(pending, 25, "at M0, 20 M1 + 5 M2 rows must be pending");
        assert_eq!(caught + stale, 45, "at M0, 45 rows are due");
    }

    // Negative self-control: an inert plant (edit script changing zero bytes) MUST be reported
    // not caught and fail the binding check.
    let inert = evaluate_row_with_tests(&ws, &cxs, spec_by_cx("CX-438"), &ms, true, &present_tests);
    assert!(
        matches!(inert, RowOutcome::NotCaught { .. }),
        "inert plant MUST fail binding check as NotCaught, got: {inert:?}"
    );
}

#[test]
fn clean_fixture_passes_all() {
    let ws = active_root();
    let mut checked = 0usize;
    for spec in REGISTER_CONTROLS_TABLE {
        if spec.catching_bead_closed {
            run_closed_operation(&ws, spec.operation, false).unwrap_or_else(|e| {
                panic!(
                    "clean fixture failed on {} ({}): {e}",
                    spec.cx_id, spec.plant
                )
            });
            checked += 1;
        }
    }
    assert_eq!(
        checked, 43,
        "expected all 43 closed-bead register controls to pass on clean fixture"
    );
}

#[test]
fn mutants_touch_scratch_only() {
    let ws = real_workspace_root();
    let watched = [
        ws.join(GATES_PATH),
        ws.join(MILESTONES_PATH),
        ws.join(COUNTEREXAMPLES_PATH),
        ws.join(CONTROLS_PATH),
        ws.join(OPEN_PATH),
    ];
    let before: Vec<String> = watched.iter().map(|p| file_blake3(p)).collect();

    for spec in REGISTER_CONTROLS_TABLE {
        if spec.catching_bead_closed {
            let Err(err) = run_closed_operation(&ws, spec.operation, true) else {
                panic!("{} ({}) passes on its scratch copy", spec.cx_id, spec.plant);
            };
            assert_eq!(err, spec.expected_reason, "{}", spec.cx_id);
        }
    }

    let after: Vec<String> = watched.iter().map(|p| file_blake3(p)).collect();
    assert_eq!(
        before, after,
        "running N40-CX plants must never alter live workspace registries"
    );
}

#[test]
fn ids_append_only() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load counterexamples.toml");
    let rows = n40_cx_rows(&cxs);
    assert_eq!(rows.len(), N40_CX_COUNT);
    for (idx, row) in rows.iter().enumerate() {
        let exp = format!("CX-{}", N40_CX_FIRST + idx as u64);
        assert_eq!(row.id, exp);
    }

    // 1. Reusing CX-438 fails parse with duplicate id.
    let mut dup = rows.clone();
    dup[1].id = "CX-438".to_owned();
    let dup_err =
        Counterexamples::parse_str(&serialize_counterexamples_file(&dup), COUNTEREXAMPLES_PATH)
            .expect_err("duplicate CX-438 must fail parse");
    assert!(dup_err.to_string().contains("duplicate id"));

    // 2. Renumbering CX-438 beyond the highest allocated CX block fails validate_cx with
    //    UnallocatedNumber (computed dynamically so later allocated CX blocks never mask it).
    let allocs = subset_allocations(&ws);
    let unallocated_num = allocs
        .blocks
        .iter()
        .filter(|b| b.registry == RegistryKind::Cx)
        .filter_map(|b| b.last)
        .max()
        .unwrap_or(N40_CX_LAST)
        + 1;
    let unallocated_id = format!("CX-{unallocated_num}");
    let mut renum = rows;
    let mut moved = renum.remove(0);
    moved.id = unallocated_id.clone();
    renum.push(moved);
    let renum_cxs = Counterexamples::parse_str(
        &serialize_counterexamples_file(&renum),
        COUNTEREXAMPLES_PATH,
    )
    .expect("parse sorted renumbered rows");
    let sub_opts = CxValidationOptions {
        allocations: Some(&allocs),
        ..CxValidationOptions::for_root(&ws)
    };
    let errs = validate_cx(&renum_cxs, &sub_opts)
        .expect_err("renumbering CX-438 to an unallocated CX id must fail");
    assert!(
        errs.iter()
            .any(|e| e.reason == HarnessReason::UnallocatedNumber && e.entry == unallocated_id),
        "expected unallocated-number on {unallocated_id}, got {errs:?}"
    );
}

#[test]
fn schema_fields_only() {
    let ws = real_workspace_root();
    assert!(
        !ws.join("crates/frob-conformance/registry/counterexamples/register.toml")
            .exists(),
        "private registry/counterexamples/register.toml must not exist"
    );

    let (cxs, _) = Counterexamples::load(&ws).expect("load live counterexamples.toml");
    let base = serialize_counterexamples_file(&n40_cx_rows(&cxs));
    let parsed =
        Counterexamples::parse_str(&base, COUNTEREXAMPLES_PATH).expect("clean N40-CX rows parse");
    assert_eq!(parsed.all().len(), N40_CX_COUNT);

    // Scratch entry carrying private field `caught_by` MUST be rejected by loader.
    let with_private = base.replacen(
        "id = \"CX-438\"\n",
        "id = \"CX-438\"\ncaught_by = \"N40-01\"\n",
        1,
    );
    assert_ne!(with_private, base);
    let err = Counterexamples::parse_str(&with_private, COUNTEREXAMPLES_PATH)
        .expect_err("private `caught_by` field must be rejected");
    assert!(
        err.to_string().contains("caught_by") || err.to_string().contains("unknown"),
        "expected unknown-field rejection naming `caught_by`, got: {err}"
    );
}

#[test]
fn block_request_of_70() {
    let ws = real_workspace_root();
    let ledger = AllocationLedger::load(&ws).expect("load allocations.toml");
    validate_ledger(&ledger, ALLOCATIONS_PATH).expect("allocations.toml must validate");

    let n40_blocks: Vec<_> = ledger
        .blocks
        .iter()
        .filter(|b| b.registry == RegistryKind::Cx && b.owner == "N40-CX")
        .collect();
    assert_eq!(n40_blocks.len(), 1, "expected exactly one N40-CX cx block");
    let blk = n40_blocks[0];
    assert_eq!(blk.first, Some(N40_CX_FIRST));
    assert_eq!(blk.last, Some(N40_CX_LAST));
    assert_eq!(blk.count, N40_CX_COUNT as u64);
    assert_eq!(blk.status, BlockStatus::Filled);
    assert_eq!(blk.milestone.as_deref(), Some("M0"));
    assert_eq!(blk.section, "§40.1, §40.7, §43.2");
    let exp_tags: Vec<String> = (1..=N40_CX_COUNT).map(|i| format!("RC-{i:02}")).collect();
    assert_eq!(blk.tags, exp_tags);

    let (cxs, _) = Counterexamples::load(&ws).expect("load counterexamples.toml");
    let mut cx_opts = CxValidationOptions::for_root(&ws);
    cx_opts.allocations = Some(&ledger);
    let _ = validate_cx(&cxs, &cx_opts).expect("live counterexamples.toml validates cleanly");

    // Live workspace passes Rule 5 (`provisional-tag-past-due`) at M0.
    validate_provisional_tags(&ws, &ledger, "M0", &[])
        .expect("live workspace must pass Rule 5 with zero RC-NN tag leaks");

    // Committed COUNTEREXAMPLES.md matches catalogue::print byte-for-byte.
    let raw_cx = fs::read(ws.join(COUNTEREXAMPLES_PATH)).expect("read counterexamples.toml");
    let rendered = catalogue::print(&raw_cx).expect("catalogue::print");
    let committed = fs::read_to_string(ws.join(catalogue::COUNTEREXAMPLES_PRINTOUT_PATH))
        .expect("read docs/registers/COUNTEREXAMPLES.md");
    assert_eq!(
        committed, rendered,
        "COUNTEREXAMPLES.md must match catalogue::print"
    );

    // Verify all 70 rows carry their block numbers, slugs, plants, gates, and idmap beads.
    let idmap = fs::read_to_string(ws.join(IDMAP_PATH)).expect("read idmap.json");
    assert!(idmap.contains("\"N40-CX\":"));
    for (idx, spec) in REGISTER_CONTROLS_TABLE.iter().enumerate() {
        let row = cxs.get(spec.cx_id).expect("row present");
        assert_eq!(row.id, format!("CX-{}", N40_CX_FIRST + idx as u64));
        assert_eq!(row.slug.as_deref(), Some(spec.slug));
        assert!(row.numeric);
        assert_eq!(row.plan_case, PlanCase::Numbers);
        assert_eq!(row.label, "DESIGN");
        assert_eq!(row.control_kind, ControlKind::PlantedInput);
        assert_eq!(row.plant.len(), 1);
        assert_eq!(row.plant[0].id, format!("N40-CX:{}", spec.plant));
        assert!(
            row.plant[0]
                .removed_check
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
        );
    }

    // Seed an isolated scratch copy twice, assert D0 byte-for-byte idempotency, join, BD-025.
    let tmp = scratch_dir("block_request_seed");
    copy_registry_tree(&ws, &tmp);

    let out1 = seed_tree(&tmp, None).expect("seed_tree pass 1");
    assert!(out1.validation.is_ok(), "{:?}", out1.validation.errors);
    let ctrl_1 = fs::read(tmp.join(CONTROLS_PATH)).expect("read controls 1");
    let map_1 = fs::read(tmp.join(SEED_MAP_PATH)).expect("read seed_map 1");

    let out2 = seed_tree(&tmp, None).expect("seed_tree pass 2");
    assert!(out2.is_noop(), "second seeding pass must be a no-op");
    assert_eq!(
        fs::read(tmp.join(CONTROLS_PATH)).expect("read controls 2"),
        ctrl_1
    );
    assert_eq!(
        fs::read(tmp.join(SEED_MAP_PATH)).expect("read map 2"),
        map_1
    );

    let join = join_tree(&tmp, JoinOptions::default()).expect("join_tree");
    assert!(join.is_ok(), "join findings: {:?}", join.findings);

    let (findings, _) = SeedFindings::load(&tmp).expect("load seed_findings");
    for spec in REGISTER_CONTROLS_TABLE {
        assert!(
            !findings.findings.iter().any(|f| f.entry == spec.cx_id),
            "{} must not appear in seed_findings.toml",
            spec.cx_id
        );
    }

    let gates = GateRegistry::load(&tmp).expect("load gates.toml");
    let ctrl_str = String::from_utf8(ctrl_1).expect("utf8 controls");
    let validated = Controls::parse_str(&ctrl_str, CONTROLS_PATH).expect("parse seeded controls");
    let n40_seeds: BTreeSet<&str> = REGISTER_CONTROLS_TABLE.iter().map(|s| s.cx_id).collect();
    let n40_nc_ids: BTreeSet<&str> = validated
        .all()
        .iter()
        .filter(|c| n40_seeds.contains(c.seed.as_str()))
        .map(|c| c.id.as_str())
        .collect();
    let n40_bd025_findings: Vec<_> = validate_controls(&validated, None, &gates, &tmp)
        .into_iter()
        .filter(|f| n40_nc_ids.contains(f.record.as_str()))
        .collect();
    assert!(
        n40_bd025_findings.is_empty(),
        "BD-025 rejected N40-CX seeded controls: {n40_bd025_findings:?}"
    );

    for spec in REGISTER_CONTROLS_TABLE {
        let matched: Vec<_> = validated
            .all()
            .iter()
            .filter(|c| c.seed == spec.cx_id)
            .collect();
        assert_eq!(
            matched.len(),
            1,
            "{} must seed exactly 1 control",
            spec.cx_id
        );
        let ctrl = matched[0];
        assert_eq!(ctrl.kind, ControlKind::PlantedInput);
        let row = cxs.get(spec.cx_id).expect("row");
        assert_eq!(
            ctrl.due.as_deref(),
            row.due.as_deref(),
            "{} due propagated",
            spec.cx_id
        );
        assert!(ctrl.gate.iter().any(|g| g == "GATE-GAUNT-10"));
        if matches!(spec.cx_id, "CX-438" | "CX-439") {
            assert!(
                ctrl.gate.iter().any(|g| g == "GATE-GAUNT-01"),
                "{} must also attach to GATE-GAUNT-01",
                spec.cx_id
            );
        } else {
            assert_eq!(ctrl.gate, vec!["GATE-GAUNT-10".to_owned()]);
        }
    }
}

#[test]
fn due_counts() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load counterexamples.toml");

    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for spec in REGISTER_CONTROLS_TABLE {
        let row = cxs.get(spec.cx_id).expect("row present");
        let due = row.due.as_deref().expect("row carries due");
        *counts.entry(due).or_insert(0) += 1;

        // Every row's `due` equals the earliest milestone among its catching beads in defs/U40/.
        let earliest = spec
            .catching_beads
            .iter()
            .map(|b| bead_milestone_from_defs(&ws, b))
            .min_by_key(|m| milestone_ord(m))
            .expect("at least one catching bead");
        assert_eq!(
            due, earliest,
            "{} ({}) due `{due}` != earliest catching bead milestone `{earliest}` ({:?})",
            spec.cx_id, spec.slug, spec.catching_beads
        );
    }

    assert_eq!(counts.get("M0").copied().unwrap_or(0), 45);
    assert_eq!(counts.get("M1").copied().unwrap_or(0), 20);
    assert_eq!(counts.get("M2").copied().unwrap_or(0), 5);
    assert_eq!(counts.len(), 3);

    // Cumulative due counts: 45 at M0, 65 at M1, 70 from M2.
    let due_by = |ms: &str| -> usize {
        REGISTER_CONTROLS_TABLE
            .iter()
            .filter(|s| {
                let d = cxs.get(s.cx_id).unwrap().due.as_deref().unwrap();
                milestone_ord(d) <= milestone_ord(ms)
            })
            .count()
    };
    assert_eq!(due_by("M0"), 45);
    assert_eq!(due_by("M1"), 65);
    assert_eq!(due_by("M2"), 70);

    // Verify all 9 rows added after RC-61 (`CX-499..=CX-507`) name their exact catching tests.
    let nine = [
        ("CX-499", "attached_check_contract", "N40-05", "M0"),
        ("CX-500", "owner_rows_have_calendar_row", "N40-35", "M0"),
        (
            "CX-501",
            "default_behind_not_run_gate_named",
            "N40-35",
            "M0",
        ),
        ("CX-502", "kill_decisions_under_variant", "N40-33", "M2"),
        (
            "CX-503",
            "kill_row_has_no_measurement_fields",
            "N40-01",
            "M0",
        ),
        ("CX-504", "fail_is_a_record", "N40-01", "M0"),
        ("CX-505", "scope_kinds_closed", "N40-03", "M0"),
        ("CX-506", "second_reading_named_final", "N40-03", "M0"),
        ("CX-507", "introduce_seeds_row", "N40-03", "M0"),
    ];
    for (cx_id, exp_test, exp_bead, exp_due) in nine {
        let spec = spec_by_cx(cx_id);
        assert_eq!(spec.catching_test, exp_test, "{cx_id} catching_test");
        assert!(
            spec.catching_beads.contains(&exp_bead),
            "{cx_id} catching_beads"
        );
        assert_eq!(
            cxs.get(cx_id).unwrap().due.as_deref(),
            Some(exp_due),
            "{cx_id} due"
        );
    }

    // Real binding-rule-4 due/pending check via `evaluate_row`:
    // Stage a scratch workspace containing the real `crates/frob-conformance/tests/register.rs`,
    // counterexamples, and edit fixture for CX-438 (`pass_refused_without_control`).
    let tmp_bind = scratch_dir("binding_rule_4_missing_test");
    let copy_file = |rel: &str| {
        let dst = tmp_bind.join(rel);
        fs::create_dir_all(dst.parent().expect("parent")).expect("mkdir scratch parent");
        fs::copy(ws.join(rel), &dst).unwrap_or_else(|e| panic!("copy `{rel}`: {e}"));
    };
    copy_file(GATES_PATH);
    copy_file(COUNTEREXAMPLES_PATH);
    copy_file("crates/frob-conformance/fixtures/register_controls/pass-with-no-control.edit");
    copy_file("crates/frob-conformance/tests/register.rs");

    let spec_438 = spec_by_cx("CX-438");
    let (cxs_scratch, _) = Counterexamples::load(&tmp_bind).expect("load scratch counterexamples");

    // 1. Clean scratch workspace with real `#[test] fn pass_refused_without_control` passes.
    assert_eq!(
        evaluate_row(&tmp_bind, &cxs_scratch, spec_438, "M0", false),
        RowOutcome::Caught {
            observed_reason: "pass-without-control".to_owned(),
        },
        "clean CX-438 with bound #[test] pass_refused_without_control must be Caught at M0"
    );

    // 2. Remove `fn pass_refused_without_control` from `tests/register.rs` while retaining the
    //    live validator: `evaluate_row` MUST fail with `missing-bound-test` at M0.
    let reg_test_path = tmp_bind.join("crates/frob-conformance/tests/register.rs");
    let reg_src = fs::read_to_string(&reg_test_path).expect("read scratch register.rs");
    assert!(
        reg_src.contains("fn pass_refused_without_control()"),
        "expected fn pass_refused_without_control in tests/register.rs"
    );
    let removed_src = reg_src.replacen(
        "fn pass_refused_without_control()",
        "fn removed_for_binding_check()",
        1,
    );
    fs::write(&reg_test_path, &removed_src).expect("write register.rs with test removed");
    match evaluate_row(&tmp_bind, &cxs_scratch, spec_438, "M0", false) {
        RowOutcome::NotCaught { detail } => {
            assert!(
                detail.contains("missing-bound-test")
                    && detail.contains("CX-438")
                    && detail.contains("pass_refused_without_control"),
                "expected missing-bound-test naming CX-438 and pass_refused_without_control, got: {detail}"
            );
        }
        other => panic!(
            "removing fn pass_refused_without_control while retaining validator MUST fail as NotCaught at M0, got: {other:?}"
        ),
    }

    // 3. Marking `pass_refused_without_control` as `#[ignore]` or commenting out `#[test]`
    //    must ALSO fail `evaluate_row` at M0.
    let ignored_src = reg_src.replacen(
        "#[test]\nfn pass_refused_without_control()",
        "#[test]\n#[ignore = \"disabled\"]\nfn pass_refused_without_control()",
        1,
    );
    assert_ne!(
        ignored_src, reg_src,
        "expected #[test]\\nfn pass_refused_without_control()"
    );
    fs::write(&reg_test_path, &ignored_src).expect("write register.rs with ignored test");
    assert!(
        matches!(
            evaluate_row(&tmp_bind, &cxs_scratch, spec_438, "M0", false),
            RowOutcome::NotCaught { ref detail } if detail.contains("missing-bound-test")
        ),
        "#[ignore] bound catching test MUST fail as missing-bound-test at M0"
    );
    let commented_src = reg_src.replacen(
        "#[test]\nfn pass_refused_without_control()",
        "// #[test]\nfn pass_refused_without_control()",
        1,
    );
    fs::write(&reg_test_path, &commented_src).expect("write register.rs with commented #[test]");
    assert!(
        matches!(
            evaluate_row(&tmp_bind, &cxs_scratch, spec_438, "M0", false),
            RowOutcome::NotCaught { ref detail } if detail.contains("missing-bound-test")
        ),
        "commented-out #[test] MUST fail as missing-bound-test at M0"
    );

    // 4. With `pass_refused_without_control` still removed, mutating CX-438 `due` to `M1` makes
    //    the exact same `evaluate_row` path return `Pending` at M0.
    fs::write(&reg_test_path, &removed_src).expect("restore removed register.rs");
    let mut rows_m1 = cxs_scratch.all().to_vec();
    rows_m1
        .iter_mut()
        .find(|r| r.id == "CX-438")
        .expect("CX-438")
        .due = Some("M1".to_owned());
    fs::write(
        tmp_bind.join(COUNTEREXAMPLES_PATH),
        serialize_counterexamples_file(&rows_m1),
    )
    .expect("write M1 counterexamples");
    let edit_path = tmp_bind
        .join("crates/frob-conformance/fixtures/register_controls/pass-with-no-control.edit");
    let edit_m1 = fs::read_to_string(&edit_path).expect("read edit").replacen(
        "due = \"M0\"",
        "due = \"M1\"",
        1,
    );
    fs::write(&edit_path, edit_m1).expect("write M1 edit");
    let (cxs_m1, _) = Counterexamples::load(&tmp_bind).expect("reload M1 counterexamples");
    assert_eq!(
        evaluate_row(&tmp_bind, &cxs_m1, spec_438, "M0", false),
        RowOutcome::Pending {
            beads: vec!["N40-01"],
            due: "M1".to_owned(),
        },
        "missing bound test with due = M1 MUST be Pending at M0"
    );

    // 5. An open M0 catching bead (CX-452, N40-05) returns Stale at M0 on the real path.
    assert_eq!(
        evaluate_row(&ws, &cxs, spec_by_cx("CX-452"), "M0", false),
        RowOutcome::Stale {
            beads: vec!["N40-05"],
            due: "M0".to_owned(),
        },
        "open M0 catching bead CX-452 must return Stale at M0"
    );
}

// ============================================================================
// 2. Per-Row Generated Cases (`cx_438_*` .. `cx_507_*`, 70 tests, zero RC- fn names)
// ============================================================================

#[test]
fn cx_438_pass_with_no_control() {
    run_single_row_case("CX-438");
}

#[test]
fn cx_439_pass_with_uncaught_control() {
    run_single_row_case("CX-439");
}

#[test]
fn cx_440_self_certified_session() {
    run_single_row_case("CX-440");
}

#[test]
fn cx_441_dangling_evidence_hash() {
    run_single_row_case("CX-441");
}

#[test]
fn cx_442_measured_equals_threshold() {
    run_single_row_case("CX-442");
}

#[test]
fn cx_443_hand_edited_status_table() {
    run_single_row_case("CX-443");
}

#[test]
fn cx_444_two_claims_on_one_row() {
    run_single_row_case("CX-444");
}

#[test]
fn cx_445_milestone_moved_without_adr() {
    run_single_row_case("CX-445");
}

#[test]
fn cx_446_convergence_row_deleted() {
    run_single_row_case("CX-446");
}

#[test]
fn cx_447_trigger_lowered_after_receipt() {
    run_single_row_case("CX-447");
}

#[test]
fn cx_448_fallback_text_differs() {
    run_single_row_case("CX-448");
}

#[test]
fn cx_449_fired_capability_old_name() {
    run_single_row_case("CX-449");
}

#[test]
fn cx_450_kill_decision_without_receipt() {
    run_single_row_case("CX-450");
}

#[test]
fn cx_451_due_part_milestone_edited() {
    run_single_row_case("CX-451");
}

#[test]
fn cx_452_demo_from_dirty_tree() {
    run_single_row_case("CX-452");
}

#[test]
fn cx_453_shared_close_reason() {
    run_single_row_case("CX-453");
}

#[test]
fn cx_454_fired_risk_without_outcome() {
    run_single_row_case("CX-454");
}

#[test]
fn cx_455_report_without_reality_line() {
    run_single_row_case("CX-455");
}

#[test]
fn cx_456_five_moonshots_active() {
    run_single_row_case("CX-456");
}

#[test]
fn cx_457_threshold_cites_weeks() {
    run_single_row_case("CX-457");
}

#[test]
fn cx_458_exit_time_unsupported() {
    run_single_row_case("CX-458");
}

#[test]
fn cx_459_admission_inherited() {
    run_single_row_case("CX-459");
}

#[test]
fn cx_460_m1_crate_links_gpu_driver() {
    run_single_row_case("CX-460");
}

#[test]
fn cx_461_sibling_commit_in_window() {
    run_single_row_case("CX-461");
}

#[test]
fn cx_462_shared_fixture_own_receipt() {
    run_single_row_case("CX-462");
}

#[test]
fn cx_463_port_balance_bound_loosened() {
    run_single_row_case("CX-463");
}

#[test]
fn cx_464_tau_pair_changed() {
    run_single_row_case("CX-464");
}

#[test]
fn cx_465_owner_claim_method() {
    run_single_row_case("CX-465");
}

#[test]
fn cx_466_owner_milestone_differs() {
    run_single_row_case("CX-466");
}

#[test]
fn cx_467_owner_trigger_differs() {
    run_single_row_case("CX-467");
}

#[test]
fn cx_468_row_without_owner() {
    run_single_row_case("CX-468");
}

#[test]
fn cx_469_consumer_diagnostic_as_trigger() {
    run_single_row_case("CX-469");
}

#[test]
fn cx_470_late_gate_missing_from_exit() {
    run_single_row_case("CX-470");
}

#[test]
fn cx_471_brief_from_abridged_index() {
    run_single_row_case("CX-471");
}

#[test]
fn cx_472_expodomain_wrong_owner() {
    run_single_row_case("CX-472");
}

#[test]
fn cx_473_blocked_events_retagged() {
    run_single_row_case("CX-473");
}

#[test]
fn cx_474_estimate_raised_silently() {
    run_single_row_case("CX-474");
}

#[test]
fn cx_475_kill_gate_missing_from_ledger() {
    run_single_row_case("CX-475");
}

#[test]
fn cx_476_advect_under_kill_film() {
    run_single_row_case("CX-476");
}

#[test]
fn cx_477_kill_family_disjunction() {
    run_single_row_case("CX-477");
}

#[test]
fn cx_478_false_cert_kind_in_service() {
    run_single_row_case("CX-478");
}

#[test]
fn cx_479_kill_mcp_fired_early() {
    run_single_row_case("CX-479");
}

#[test]
fn cx_480_late_kill_without_decision_point() {
    run_single_row_case("CX-480");
}

#[test]
fn cx_481_below_softened_to_at_most() {
    run_single_row_case("CX-481");
}

#[test]
fn cx_482_dependent_left_on_killed() {
    run_single_row_case("CX-482");
}

#[test]
fn cx_483_bet_held_on_not_run() {
    run_single_row_case("CX-483");
}

#[test]
fn cx_484_bet_decider_not_listed() {
    run_single_row_case("CX-484");
}

#[test]
fn cx_485_failed_bet_undecided() {
    run_single_row_case("CX-485");
}

#[test]
fn cx_486_device_only_gate_in_m2() {
    run_single_row_case("CX-486");
}

#[test]
fn cx_487_fallback_exit_without_decision() {
    run_single_row_case("CX-487");
}

#[test]
fn cx_488_cpu_tier_skipped_wholesale() {
    run_single_row_case("CX-488");
}

#[test]
fn cx_489_decided_by_silence() {
    run_single_row_case("CX-489");
}

#[test]
fn cx_490_default_adds_claim() {
    run_single_row_case("CX-490");
}

#[test]
fn cx_491_tombstone_reused() {
    run_single_row_case("CX-491");
}

#[test]
fn cx_492_receipt_deleted_after_pass() {
    run_single_row_case("CX-492");
}

#[test]
fn cx_493_second_repair_cycle() {
    run_single_row_case("CX-493");
}

#[test]
fn cx_494_decision_entry_edited() {
    run_single_row_case("CX-494");
}

#[test]
fn cx_495_ledger_chapter_disagree() {
    run_single_row_case("CX-495");
}

#[test]
fn cx_496_calendar_copies_default() {
    run_single_row_case("CX-496");
}

#[test]
fn cx_497_sibling_pilot_blocks_exit() {
    run_single_row_case("CX-497");
}

#[test]
fn cx_498_kill_mcp_no_reread() {
    run_single_row_case("CX-498");
}

#[test]
fn cx_499_nonzero_check_as_pass() {
    run_single_row_case("CX-499");
}

#[test]
fn cx_500_owner_question_never_asked() {
    run_single_row_case("CX-500");
}

#[test]
fn cx_501_default_behind_not_run_unnamed() {
    run_single_row_case("CX-501");
}

#[test]
fn cx_502_kill_not_fired_under_variant() {
    run_single_row_case("CX-502");
}

#[test]
fn cx_503_kill_row_with_claim() {
    run_single_row_case("CX-503");
}

#[test]
fn cx_504_fail_part_without_receipt() {
    run_single_row_case("CX-504");
}

#[test]
fn cx_505_decision_scope_wrong_kind() {
    run_single_row_case("CX-505");
}

#[test]
fn cx_506_second_entry_without_reading() {
    run_single_row_case("CX-506");
}

#[test]
fn cx_507_kill_row_without_introduce() {
    run_single_row_case("CX-507");
}

// ============================================================================
// 3. Ignored E2E Driver Invoked by `scripts/e2e/register_controls.sh`
// ============================================================================

#[test]
#[ignore = "E2E driver invoked explicitly by scripts/e2e/register_controls.sh"]
fn e2e_n40_cx_verify_and_seed() {
    let ws = active_root();
    let plant = env::var("FROB_N40_CX_PLANT").unwrap_or_default();
    let milestone = active_milestone();

    let tmp = scratch_dir("e2e_n40_cx");
    copy_registry_tree(&ws, &tmp);

    let live_gates_before = file_blake3(&ws.join(GATES_PATH));
    let mut inert_override = false;

    match plant.as_str() {
        "inert-plant" => {
            inert_override = true;
        }
        "drop-plant" => {
            let (cxs, _) = Counterexamples::load(&tmp).expect("load cxs");
            let mut rows = cxs.all().to_vec();
            let target = rows.iter_mut().find(|r| r.id == "CX-438").expect("CX-438");
            target.plant.clear();
            fs::write(
                tmp.join(COUNTEREXAMPLES_PATH),
                serialize_counterexamples_file(&rows),
            )
            .expect("write drop-plant");
        }
        "private-field" => {
            let cx_path = tmp.join(COUNTEREXAMPLES_PATH);
            let orig = fs::read_to_string(&cx_path).expect("read cx");
            let bad = orig.replacen(
                "id = \"CX-438\"\n",
                "id = \"CX-438\"\ncaught_by = \"N40-01\"\n",
                1,
            );
            assert_ne!(bad, orig);
            fs::write(&cx_path, bad).expect("write private-field");
        }
        "stale-tag" => {
            // Re-introduce provisional tag `RC-01` into KA-850's control text so the file parses
            // and passes schema checks, proving Rule 5 (`validate_provisional_tags`) catches it.
            let ka_path = tmp.join(KNOWN_ANSWERS_PATH);
            let orig = fs::read_to_string(&ka_path).expect("read known_answers.toml");
            let bad = orig.replacen(
                "control = { text = \"CX-438:",
                "control = { text = \"RC-01:",
                1,
            );
            assert_ne!(bad, orig);
            fs::write(&ka_path, bad).expect("write stale-tag");
        }
        "" => {}
        other => panic!("unknown FROB_N40_CX_PLANT `{other}`"),
    }

    // 1. Load & validate counterexamples + allocations + Rule 5 provisional tags (catches drop-plant, private-field, stale-tag).
    let (cxs, _) =
        Counterexamples::load(&tmp).unwrap_or_else(|e| panic!("Counterexamples::load failed: {e}"));
    let ledger = AllocationLedger::load(&tmp).expect("load allocations.toml");
    validate_ledger(&ledger, ALLOCATIONS_PATH)
        .unwrap_or_else(|e| panic!("validate_ledger failed: {e}"));
    let mut val_opts = CxValidationOptions::for_root(&tmp);
    val_opts.allocations = Some(&ledger);
    let _ =
        validate_cx(&cxs, &val_opts).unwrap_or_else(|errs| panic!("validate_cx failed: {errs:?}"));
    validate_provisional_tags(&tmp, &ledger, "M0", &[])
        .unwrap_or_else(|errs| panic!("validate_provisional_tags failed: {errs:?}"));

    // 2. Seed scratch copy twice, assert byte-for-byte idempotency, PO-GAUNT-03 join, and BD-025.
    let out1 = seed_tree(&tmp, None).expect("seed_tree pass 1");
    let ctrl_1 = fs::read(tmp.join(CONTROLS_PATH)).expect("read controls 1");
    let ctrl_hash_1 = hash_blob(&ctrl_1).to_hex();

    let out2 = seed_tree(&tmp, None).expect("seed_tree pass 2");
    assert!(out2.is_noop(), "second seeding run must be a no-op");
    let ctrl_2 = fs::read(tmp.join(CONTROLS_PATH)).expect("read controls 2");
    let ctrl_hash_2 = hash_blob(&ctrl_2).to_hex();
    assert_eq!(ctrl_hash_1, ctrl_hash_2);

    let join = join_tree(&tmp, JoinOptions::default()).expect("join_tree");
    assert!(join.is_ok(), "join_tree findings: {:?}", join.findings);

    let gates = GateRegistry::load(&tmp).expect("load gates");
    let ctrl_str = String::from_utf8(ctrl_1).expect("utf8 controls");
    let validated = Controls::parse_str(&ctrl_str, CONTROLS_PATH).expect("parse seeded controls");
    let n40_seeds: BTreeSet<&str> = REGISTER_CONTROLS_TABLE.iter().map(|s| s.cx_id).collect();
    let n40_nc_ids: BTreeSet<&str> = validated
        .all()
        .iter()
        .filter(|c| n40_seeds.contains(c.seed.as_str()))
        .map(|c| c.id.as_str())
        .collect();
    let n40_bd025_findings: Vec<_> = validate_controls(&validated, None, &gates, &tmp)
        .into_iter()
        .filter(|f| n40_nc_ids.contains(f.record.as_str()))
        .collect();
    assert!(
        n40_bd025_findings.is_empty(),
        "BD-025 rejected N40-CX controls: {n40_bd025_findings:?}"
    );

    // 3. Evaluate all 70 rows at target milestone (catches inert-plant).
    let mut due_count = 0usize;
    let mut caught_count = 0usize;
    let mut pending_count = 0usize;
    let mut stale_count = 0usize;
    let mut first_uncaught: Option<String> = None;
    let present_tests = workspace_test_fns_for(&ws);

    for spec in REGISTER_CONTROLS_TABLE {
        let nc_id = out1
            .seed_map
            .get(spec.cx_id, &format!("N40-CX:{}", spec.plant))
            .expect("seed_map entry");
        let _ = validated.get(nc_id).expect("validated control");
        let row = cxs.get(spec.cx_id).expect("row");
        let due = row.due.as_deref().unwrap_or("M0");
        match evaluate_row_with_tests(&ws, &cxs, spec, &milestone, inert_override, &present_tests) {
            RowOutcome::Caught { observed_reason } => {
                due_count += 1;
                caught_count += 1;
                println!(
                    "RC_ROW cx={} slug={} plant={} due={} status=caught expected={} observed={} control={}",
                    spec.cx_id,
                    spec.slug,
                    spec.plant,
                    due,
                    spec.expected_reason,
                    observed_reason,
                    nc_id
                );
            }
            RowOutcome::Pending { beads, .. } => {
                pending_count += 1;
                println!(
                    "RC_ROW cx={} slug={} plant={} due={} status=pending beads={} control={}",
                    spec.cx_id,
                    spec.slug,
                    spec.plant,
                    due,
                    beads.join(","),
                    nc_id
                );
            }
            RowOutcome::Stale { beads, .. } => {
                due_count += 1;
                stale_count += 1;
                println!(
                    "RC_ROW cx={} slug={} plant={} due={} status=stale beads={} control={}",
                    spec.cx_id,
                    spec.slug,
                    spec.plant,
                    due,
                    beads.join(","),
                    nc_id
                );
            }
            RowOutcome::NotCaught { detail } => {
                due_count += 1;
                println!(
                    "RC_ROW cx={} slug={} plant={} due={} status=not_caught expected={} observed=none control={}",
                    spec.cx_id, spec.slug, spec.plant, due, spec.expected_reason, nc_id
                );
                if first_uncaught.is_none() {
                    first_uncaught = Some(format!("{} ({}): {detail}", spec.cx_id, spec.slug));
                }
            }
        }
    }

    let live_gates_after = file_blake3(&ws.join(GATES_PATH));
    assert_eq!(
        live_gates_before, live_gates_after,
        "live registries/gates.toml digest changed during E2E run"
    );

    println!(
        "RC_SUMMARY milestone={milestone} total=70 due={due_count} caught={caught_count} pending={pending_count} stale={stale_count} gates_blake3={live_gates_after} ctrl1_blake3={ctrl_hash_1} ctrl2_blake3={ctrl_hash_2} scratch={}",
        tmp.display()
    );

    if let Some(err) = first_uncaught {
        panic!("N40-CX binding check not caught: {err}");
    }
}
