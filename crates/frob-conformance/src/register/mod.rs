#![deny(unsafe_code)]

//! Gate-register (`frob.gates/1`) base records (`N38b-18`), full register types, nine-rule
//! validator, ten write-time refusals, and validated write path (`N40-01`, `ADR-GAUNT-04`).
//!
//! `row.rs` and `counts.rs` depend strictly on `std` and `frob-core`. `validate.rs` and
//! `write.rs` extend them additively with full `GateRow`, `Part`, `Kind`, `Needs`,
//! cross-file receipt/control/artifact-graph validation, and atomic write-time refusal checks.

pub mod augur;
pub mod bets;
pub mod claim_ids;
pub mod counts;
pub mod habitat;
pub mod kill;
pub mod kinesis;
pub mod late;
pub mod ledger;
pub mod milestones;
pub mod print;
pub mod record;
pub mod reflex;
pub mod row;
#[cfg(test)]
mod rows;
pub mod sensorium;
pub mod skel;
pub mod spark;
pub mod splice;
pub mod validate;
pub mod write;

pub use augur::{
    AUGUR_CARRIER_G1_GATES, AUGUR_CONTRACT_TOML_REL, AUGUR_GATE_IDS, AUGUR_GATE_SPECS,
    AUGUR_KILL_IDS, AUGUR_KILL_SPECS, AUGUR_LATE_POINTERS, AUGUR_REPORT_SCHEMA, AugurFinding,
    AugurGateSpec, AugurGatesReport, AugurKillSpec, AugurLatePointer, AugurPartSpec,
    AugurRowStatus, check_augur_gates, load_augur_declarations,
};
pub use bets::{
    BetDecisionContext, BetExitFinding, BetExitRowReport, BetExitState, BetGateCitation,
    BetsExitSection, KillDecisionSummary, MULTI_KILL_BET_IDS, NEXAR_BET_KILL_IDS,
    REASON_BET_DANGLING_GATE, REASON_BET_DANGLING_KILL, REASON_BET_DECIDER_NOT_LISTED,
    REASON_BET_HELD_ON_NOT_RUN, REASON_BET_README_DRIFT, REASON_BET_ROW_IN_GATES_TOML,
    REASON_FAILED_BET_UNDECIDED, all_ledger_kill_ids, audit_declared_bet_status,
    base_and_no_kill_summary, bet_status, bet_status_from_register, build_reverse_index,
    check_all_identifiers_resolve, check_base_bet_invariants, check_bet_citation,
    check_bet_citations, check_no_bet_table_in_gates_toml, check_readme_bets_table,
    due_counts_by_milestone, evaluate_bets_for_exit, has_due_deciding_part, is_bet_due_at_exit,
    snapshot_from_register,
};
pub use counts::{
    CountMismatch, CountReport, CountRevision, GATE_COUNTS_PATH, GATE_COUNTS_SCHEMA,
    GateCountsExpectation, PlanInventory,
};
pub use habitat::{
    HABITAT_CONTRACT_TOML_REL, HABITAT_GATE_IDS, HABITAT_GATE_SPECS, HABITAT_KILL_IDS,
    HABITAT_KILL_SPECS, HabitatAuditOptions, HabitatFinding, HabitatGateSpec, HabitatGatesReport,
    HabitatKillSpec, HabitatRowStatus, check_habitat_gates, load_habitat_declarations,
};
pub use kill::{
    Amendment, AmendmentField, DECISION_ADR_DIR, DecisionReading, KillDecision, KillDueContext,
    KillDueItem, KillDueStatus, KillMode, KillOutcome, KillValidationContext, LiveIdExpectation,
    STANDING_OR_ROLLING_GATES, ScopeKind, SeededKillRow, adr_exists, apply_decisions,
    canonical_decision_adr_path, decisions_in_force, decisions_in_force_at, due_kill_gates,
    effective_decided_milestone, effective_fallback_text, format_introduce_inline_table,
    kill_row_derived_state, kill_row_seed_hash, parse_introduce_inline_table,
    parse_iso_timestamp_key, parse_live_ids_file, render_readme_status_table,
    render_register_printout, verify_live_kill_ids,
};
pub use kinesis::{
    KINESIS_CONFIRMED_TWO_CLAIM, KINESIS_CONSUMER_KILL_IDS, KINESIS_CONTRACT_TOML_REL,
    KINESIS_GATE_IDS, KINESIS_GATE_SPECS, KINESIS_KILL_IDS, KINESIS_KILL_SPECS,
    KINESIS_LATE_GATE_IDS, KINESIS_LATE_KILL_IDS, KINESIS_REPORT_SCHEMA, KinesisFinding,
    KinesisGateSpec, KinesisGatesReport, KinesisKillSpec, KinesisPartSpec, KinesisRowStatus,
    check_kinesis_gates, load_kinesis_declarations,
};
pub use late::{
    COMPILED_KILLS_NAMED_BY_LATE, GAUNT_11_ADOPTED_ROWS, LATE_CONVERGENCE_IDS, LATE_KILL_IDS,
    LateCounts, TwoClaimDecision, check_name_collisions, check_no_truncated_brief,
    check_one_claim_or_blocked, classify_two_claim_reading, late_counts, late_kills_by_exit,
    late_parts_by_exit, resolve_neighbour_decided,
};
pub use milestones::{
    Estimate, EstimateAmendment, FixedEstimate, MILESTONES_PATH, MILESTONES_SCHEMA, MilestoneError,
    MilestoneEvent, MilestoneId, MilestoneRegistry, MilestoneRow, REASON_EXIT_TIME_UNSUPPORTED,
    REASON_THRESHOLD_CITES_WEEKS, RationalWeeks, milestone_names, sum_fixed_estimates,
    threshold_cites_weeks,
};
pub use print::{
    CAPABILITIES_GATES_SCHEMA, CapabilityGateEntry, DemotedMeta, GENERATED_VIEWS_PATH,
    GENERATED_VIEWS_SCHEMA, GateAmendment, GeneratedViewSpec, GeneratedViewsRegistry,
    KillDecisionEntry, KillGateRow, REGISTER_PRINTOUT_PATH, RUBRIC_STATUS_MARKER,
    RUBRIC_STATUS_PATH, RegisterKill, RegisterPart, RegisterRow, RegisterView,
    apply_decisions_to_registry, apply_decisions_to_view, capabilities_feed, capabilities_json,
    contains_forbidden_verified_word, first_differing_line, parse_generated_registry,
    parse_register_view, print_register, print_register_bytes, readme_table, readme_table_checked,
    rubric, verify_pass_bead_logs,
};
pub use reflex::{
    REFLEX_CONTRACT_PATHS, REFLEX_CX_IDS, REFLEX_GATE_IDS, REFLEX_GATE_SPECS, REFLEX_KILL_IDS,
    REFLEX_KILL_SPECS, REFLEX_LATE_GATE_IDS, REFLEX_LATE_KILL_IDS, REFLEX_REPORT_SCHEMA,
    ReflexCrateDecl, ReflexFinding, ReflexGateSpec, ReflexGatesReport, ReflexKillSpec,
    ReflexPartSpec, ReflexRowStatus, check_reflex_gates, load_reflex_declarations,
    measured_contains_target_wording,
};
pub use row::{
    BaseDocument, BaseKind, BaseRowError, Claim, GATES_SCHEMA, GateBase, KILL_FORBIDDEN_FIELDS,
    KindCounts, MeasuredFields, PartBase, Recorded, Status, parse_milestone_ord,
};
pub use sensorium::{
    SENSORIUM_CONTRACT_TOML_REL, SENSORIUM_GATE_IDS, SENSORIUM_GATE_SPECS, SENSORIUM_KILL_IDS,
    SENSORIUM_KILL_SPECS, SENSORIUM_LATE_GATE_IDS, SENSORIUM_REPORT_SCHEMA, SensoriumDueReport,
    SensoriumFinding, SensoriumGateSpec, SensoriumGatesReport, SensoriumKillSpec,
    SensoriumPartSpec, SensoriumPartStatus, SensoriumRowStatus,
    check_no_duplicate_sensorium_plants, check_sensorium_gates, check_sensorium_part_recorders,
    load_sensorium_declarations, parse_recorded_by_from_notes, sensorium_due_report,
    validate_sensorium_receipt,
};
pub use skel::{
    LIMB_PORT_FALSIFIER, SKEL_CONTRACT_TOML_REL, SKEL_GATE_IDS, SKEL_GATE_SPECS, SKEL_KILL_IDS,
    SKEL_KILL_SPECS, SKEL_OPEN_IDS, SKEL_PILOT_IDS, SKEL_PILOT_SPECS, SkelFinding, SkelFindingKind,
    SkelGateSpec, SkelKillSpec, SkelOpenDefaultState, SkelPartCarrier, SkelPilotSpec,
    SkelPreflightDefaults, SkelPreregReport, SkelRowSummary, check_open_defaults,
    check_part_recorders, check_skel_preregistration, load_known_bead_keys, load_skel_declarations,
};
pub use spark::{
    MECHANISM_TABLE_END, MECHANISM_TABLE_START, SPARK_CONTRACT_MD_REL, SPARK_CONTRACT_TOML_REL,
    SPARK_GATE_IDS, SPARK_GATE_SPECS, SPARK_KILL_IDS, SPARK_KILL_SPECS, SPARK_MECHANISMS,
    SparkFinding, SparkFindingKind, SparkGateSpec, SparkGateStatusRow, SparkKillSpec,
    SparkKillStatusRow, SparkMechanismRow, SparkStatusReport, check_spark_register,
    extract_mechanism_register_block, load_spark_declarations, render_mechanism_register_markdown,
    spark_gate_spec, spark_kill_spec, spark_rows_due_at,
};
pub use validate::{
    ADDITIVE_TOP_TABLES, AdmissionFields, COMPILED_RECURRING_GATES, FallbackExitRow, GateRow,
    KillFields, Kind, LATE_RECURRING_GATES, Needs, Part, Register, ValidationContext, Violation,
    check_append_only_ids, has_valid_killed_decision, is_known_recurring_gate,
    is_session_implementer, is_valid_blocked_detail, is_valid_pilot_id, is_valid_source_citation,
    load, load_with_context, parse_and_validate_bytes, parse_register_bytes, validate,
};
pub use write::{record, record_in_memory};

#[cfg(test)]
#[path = "base_tests.rs"]
mod base;
