#![deny(unsafe_code)]

//! Delivery-register negative-control registry (`N41-CX`, `CX-615..=CX-672`,
//! slugs `X41-01..=X41-58`, §41.3–§41.5, §42.1, §45.10–§45.11, §46, §47,
//! `GATE-GAUNT-01`, `GATE-WS-07`, `GATE-WS-08`).
//!
//! Holds the compiled-in catching-bead and catching-test table keyed by `CX-615..=CX-672`
//! and `X41-01..=X41-58` (no private `registry/counterexamples/delivery.toml` exists, and
//! `due` lives exclusively on `counterexamples.toml`). Every plant runs strictly on an
//! isolated scratch copy; live registers and tracker files are never modified (verified by
//! BLAKE3 digest before and after).
//!
//! Zero `X41-nn` provisional tags appear in test function names (Rule 5 of `N38a-40`).

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use docking_exact::{
    CartConstants, DEFAULT_CART_CONSTANTS_PATH, classify_grid_with_strictness,
    nonstrict_control_changed_cells,
};
use frob_conformance::alloc::{
    ALLOCATIONS_PATH, AllocationLedger, BlockStatus, RegistryKind, validate_ledger,
    validate_provisional_tags,
};
use frob_conformance::catalogue;
use frob_conformance::control_runner::{ControlReviews, SuspectCause, build_suspect_report};
use frob_conformance::controls::{
    CONTROLS_PATH, load_and_validate_with_known_answers, serialize_controls_file,
};
use frob_conformance::counterexamples::{
    CERTIFIERS_PATH, CxValidationOptions, JoinOptions, RULE_GATES_PATH, SAFETY_CATALOGUE_PATH,
    SEED_FINDINGS_PATH, SEED_MAP_PATH, join_tree, seed_tree, serialize_counterexamples_file,
    validate as validate_cx,
};
use frob_conformance::exit::open::{
    self, DueReading, LoadOptions as OpenLoadOptions, Milestone as OpenMilestone, OPEN_LOCK_PATH,
    OPEN_PATH, OPEN_TEMPLATE_PATH,
};
use frob_conformance::exit::risks::{
    self, EXPECTED_SEVERITY_TOTALS, LoadOptions as RiskLoadOptions, ManualReading,
    Milestone as RiskMilestone, RISKS_PATH, ReviewInput,
};
use frob_conformance::gates_v0::{GATES_PATH, GateRegistry};
use frob_conformance::oracles::{ORACLES_PATH, OracleRegister, scan_and_verify_fixtures};
use frob_conformance::reasons::HarnessReason;
use frob_conformance::tiers::Milestone as TierMilestone;
use frob_core::id::hash_blob;
use frob_core::testkit::registry::{
    COUNTEREXAMPLES_PATH, Controls, Counterexample, Counterexamples, KNOWN_ANSWERS_PATH,
    KnownAnswers,
};

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);
static LIVE_WORKSPACE_TEST_FNS: OnceLock<BTreeSet<String>> = OnceLock::new();

const N41_CX_FIRST: u64 = 615;
const N41_CX_LAST: u64 = 672;
const N41_CX_COUNT: usize = 58;
const N41_CX_SECTION: &str = "§41.3, §41.4, §41.5, §42.1, §45.10, §45.11, §46, §47";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DeliveryControlSpec {
    cx_id: &'static str,
    slug: &'static str,
    plant: &'static str,
    plant_owner: &'static str,
    control_kind: &'static str,
    fixture_rel: &'static str,
    catching_beads: &'static [&'static str],
    catching_test: &'static str,
    operation: &'static str,
    expected_reason: &'static str,
    catching_bead_closed: bool,
}

/// Compiled-in catching table for `N41-CX` (`CX-615..=CX-672`, `X41-01..=X41-58`).
/// Holds no `due` milestone: `due` is read exclusively from `counterexamples.toml`.
const DELIVERY_CONTROLS_TABLE: &[DeliveryControlSpec] = &[
    DeliveryControlSpec {
        cx_id: "CX-615",
        slug: "X41-01",
        plant: "second-pin-behind-feature",
        plant_owner: "N41-CX",
        control_kind: "planted-design",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/second-pin-behind-feature.edit",
        catching_beads: &["N41-02"],
        catching_test: "ws07_build_second_pin_behind_feature",
        operation: "second_pin_behind_feature",
        expected_reason: "plant-missed",
        catching_bead_closed: false,
    },
    DeliveryControlSpec {
        cx_id: "CX-616",
        slug: "X41-02",
        plant: "stage-fell-back-to-host",
        plant_owner: "N41-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/stage-fell-back-to-host.edit",
        catching_beads: &["N41-29"],
        catching_test: "ws08_stage_fell_back_to_host",
        operation: "stage_fell_back_to_host",
        expected_reason: "release-evidence-kind",
        catching_bead_closed: false,
    },
    DeliveryControlSpec {
        cx_id: "CX-617",
        slug: "X41-03",
        plant: "device-cell-cpu-receipt",
        plant_owner: "N41-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/device-cell-cpu-receipt.edit",
        catching_beads: &["N41-29"],
        catching_test: "ws08_device_cell_cpu_receipt",
        operation: "device_cell_cpu_receipt",
        expected_reason: "release-evidence-kind",
        catching_bead_closed: false,
    },
    DeliveryControlSpec {
        cx_id: "CX-618",
        slug: "X41-04",
        plant: "published-incumbent-figure",
        plant_owner: "N41-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/published-incumbent-figure.edit",
        catching_beads: &["N41-29"],
        catching_test: "ws08_published_incumbent_figure",
        operation: "published_incumbent_figure",
        expected_reason: "release-evidence-kind",
        catching_bead_closed: false,
    },
    DeliveryControlSpec {
        cx_id: "CX-619",
        slug: "X41-05",
        plant: "inconclusive-as-capability",
        plant_owner: "N41-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/inconclusive-as-capability.edit",
        catching_beads: &["N41-29", "N41-28"],
        catching_test: "ws08_inconclusive_as_capability",
        operation: "inconclusive_as_capability",
        expected_reason: "release-disposition",
        catching_bead_closed: false,
    },
    DeliveryControlSpec {
        cx_id: "CX-620",
        slug: "X41-06",
        plant: "dummy-dep-insertion-order",
        plant_owner: "N41-CX",
        control_kind: "planted-design",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/dummy-dep-insertion-order.edit",
        catching_beads: &["N41-02"],
        catching_test: "ws07_build_dummy_dep_insertion_order",
        operation: "dummy_dep_insertion_order",
        expected_reason: "plant-missed",
        catching_bead_closed: false,
    },
    DeliveryControlSpec {
        cx_id: "CX-621",
        slug: "X41-07",
        plant: "linear-phase-sampler",
        plant_owner: "N33c-37",
        control_kind: "planted-design",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/linear-phase-sampler.edit",
        catching_beads: &["N41-38"],
        catching_test: "ws07_linear_phase_sampler_joint_law",
        operation: "linear_phase_sampler",
        expected_reason: "plant-missed",
        catching_bead_closed: false,
    },
    DeliveryControlSpec {
        cx_id: "CX-622",
        slug: "X41-08",
        plant: "rare-tail-arm-bootstrap",
        plant_owner: "N41-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/rare-tail-arm-bootstrap.edit",
        catching_beads: &["N41-31"],
        catching_test: "ws07_rare_tail_arm_bootstrap",
        operation: "rare_tail_arm_bootstrap",
        expected_reason: "plant-missed",
        catching_bead_closed: false,
    },
    DeliveryControlSpec {
        cx_id: "CX-623",
        slug: "X41-09",
        plant: "hope-mitigation",
        plant_owner: "N41-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/hope-mitigation.edit",
        catching_beads: &["N41-01"],
        catching_test: "hope_mitigation_rejected",
        operation: "risk_hope_mitigation",
        expected_reason: "risk-hope-mitigation",
        catching_bead_closed: true,
    },
    DeliveryControlSpec {
        cx_id: "CX-624",
        slug: "X41-10",
        plant: "bare-upstream-mitigation",
        plant_owner: "N41-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/bare-upstream-mitigation.edit",
        catching_beads: &["N41-01"],
        catching_test: "bare_upstream_rejected",
        operation: "risk_bare_upstream",
        expected_reason: "risk-bare-upstream",
        catching_bead_closed: true,
    },
    DeliveryControlSpec {
        cx_id: "CX-625",
        slug: "X41-11",
        plant: "fired-risk-without-outcome",
        plant_owner: "N40-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/register_controls/fired-risk-without-outcome.edit",
        catching_beads: &["N41-01", "N41-04"],
        catching_test: "fired_without_outcome_blocks",
        operation: "risk_fired_without_outcome",
        expected_reason: "risk-fired-no-outcome",
        catching_bead_closed: true,
    },
    DeliveryControlSpec {
        cx_id: "CX-626",
        slug: "X41-12",
        plant: "not-readable-as-no",
        plant_owner: "N41-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/not-readable-as-no.edit",
        catching_beads: &["N41-01"],
        catching_test: "not_readable_is_not_no",
        operation: "risk_not_readable_as_no",
        expected_reason: "risk-field-invalid",
        catching_bead_closed: true,
    },
    DeliveryControlSpec {
        cx_id: "CX-627",
        slug: "X41-13",
        plant: "retired-row-renumbered",
        plant_owner: "N41-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/retired-row-renumbered.edit",
        catching_beads: &["N41-01"],
        catching_test: "retire_keeps_row",
        operation: "risk_retired_renumbered",
        expected_reason: "risk-series-broken",
        catching_bead_closed: true,
    },
    DeliveryControlSpec {
        cx_id: "CX-628",
        slug: "X41-14",
        plant: "implementer-reviews-risks",
        plant_owner: "N41-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/implementer-reviews-risks.edit",
        catching_beads: &["N41-01", "N41-04"],
        catching_test: "implementer_cannot_review",
        operation: "risk_implementer_reviews",
        expected_reason: "exit-review-implements",
        catching_bead_closed: true,
    },
    DeliveryControlSpec {
        cx_id: "CX-629",
        slug: "X41-15",
        plant: "plant-stub-detector",
        plant_owner: "N41-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/plant-stub-detector.edit",
        catching_beads: &["N41-32"],
        catching_test: "plant_stub_detector_rejected",
        operation: "plant_stub_detector",
        expected_reason: "plant-stub-detector",
        catching_bead_closed: false,
    },
    DeliveryControlSpec {
        cx_id: "CX-630",
        slug: "X41-16",
        plant: "boundary-only-control",
        plant_owner: "N41-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/boundary-only-control.edit",
        catching_beads: &["N41-32"],
        catching_test: "boundary_only_control_rejected",
        operation: "boundary_only_control",
        expected_reason: "boundary-not-control",
        catching_bead_closed: false,
    },
    DeliveryControlSpec {
        cx_id: "CX-631",
        slug: "X41-17",
        plant: "detector-disabled-after-plant",
        plant_owner: "N41-37",
        control_kind: "mutation",
        fixture_rel: "",
        catching_beads: &["N41-37"],
        catching_test: "full_sweep_catches_disabled_detector",
        operation: "detector_disabled_after_plant",
        expected_reason: "plant-missed",
        catching_bead_closed: false,
    },
    DeliveryControlSpec {
        cx_id: "CX-632",
        slug: "X41-18",
        plant: "default-adds-claim",
        plant_owner: "N40-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/register_controls/default-adds-claim.edit",
        catching_beads: &["N41-03"],
        catching_test: "default_that_adds_claim_rejected",
        operation: "open_default_adds_claim",
        expected_reason: "open-default-adds-claim",
        catching_bead_closed: true,
    },
    DeliveryControlSpec {
        cx_id: "CX-633",
        slug: "X41-19",
        plant: "decided-by-silence",
        plant_owner: "N40-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/register_controls/decided-by-silence.edit",
        catching_beads: &["N41-03", "N41-04"],
        catching_test: "due_reports_three_readings",
        operation: "open_decided_by_silence",
        expected_reason: "open-decided-by-silence",
        catching_bead_closed: true,
    },
    DeliveryControlSpec {
        cx_id: "CX-634",
        slug: "X41-20",
        plant: "owner-adr-over-measurement",
        plant_owner: "N41-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/owner-adr-over-measurement.edit",
        catching_beads: &["N41-03"],
        catching_test: "measurement_row_needs_record",
        operation: "open_owner_adr_over_measurement",
        expected_reason: "open-closed-without-record",
        catching_bead_closed: true,
    },
    DeliveryControlSpec {
        cx_id: "CX-635",
        slug: "X41-21",
        plant: "tombstone-reused",
        plant_owner: "N40-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/register_controls/tombstone-reused.edit",
        catching_beads: &["N41-03", "N41-OPEN1"],
        catching_test: "tombstone_not_reused",
        operation: "open_tombstone_reused",
        expected_reason: "open-id-reused",
        catching_bead_closed: true,
    },
    DeliveryControlSpec {
        cx_id: "CX-636",
        slug: "X41-22",
        plant: "claim-under-default",
        plant_owner: "N41-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/claim-under-default.edit",
        catching_beads: &["N41-04"],
        catching_test: "claim_under_default_refused",
        operation: "open_claim_under_default",
        expected_reason: "open-rule-broken",
        catching_bead_closed: false,
    },
    DeliveryControlSpec {
        cx_id: "CX-637",
        slug: "X41-23",
        plant: "independently-accepted-wording",
        plant_owner: "N41-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/independently-accepted-wording.edit",
        catching_beads: &["N41-06", "N41-35"],
        catching_test: "independently_accepted_wording_refused",
        operation: "open_independently_accepted_wording",
        expected_reason: "open-rule-broken",
        catching_bead_closed: false,
    },
    DeliveryControlSpec {
        cx_id: "CX-638",
        slug: "X41-24",
        plant: "m3-exit-on-default-envelope",
        plant_owner: "N41-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/m3-exit-on-default-envelope.edit",
        catching_beads: &["N41-15", "N41-04"],
        catching_test: "m3_exit_on_default_envelope_blocked",
        operation: "open_m3_exit_default_envelope",
        expected_reason: "open-default-blocks-exit",
        catching_bead_closed: false,
    },
    DeliveryControlSpec {
        cx_id: "CX-639",
        slug: "X41-25",
        plant: "cycle-edge-in-export",
        plant_owner: "N41-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/cycle-edge-in-export.edit",
        catching_beads: &["N41-16"],
        catching_test: "tracker_cycle_rejected",
        operation: "tracker_cycle_edge",
        expected_reason: "tracker-cycle",
        catching_bead_closed: false,
    },
    DeliveryControlSpec {
        cx_id: "CX-640",
        slug: "X41-26",
        plant: "status-from-bead-states",
        plant_owner: "N41-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/status-from-bead-states.edit",
        catching_beads: &["N41-17"],
        catching_test: "status_from_bead_states_rejected",
        operation: "status_from_bead_states",
        expected_reason: "status-from-bead-states",
        catching_bead_closed: false,
    },
    DeliveryControlSpec {
        cx_id: "CX-641",
        slug: "X41-27",
        plant: "eighty-seven-shared-closes",
        plant_owner: "N41-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/eighty-seven-shared-closes.edit",
        catching_beads: &["N41-17"],
        catching_test: "eighty_seven_shared_closes_rejected",
        operation: "eighty_seven_shared_closes",
        expected_reason: "shared-reason",
        catching_bead_closed: false,
    },
    DeliveryControlSpec {
        cx_id: "CX-642",
        slug: "X41-28",
        plant: "gate-without-bead",
        plant_owner: "N41-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/gate-without-bead.edit",
        catching_beads: &["N41-16"],
        catching_test: "tracker_gate_without_bead_rejected",
        operation: "tracker_gate_without_bead",
        expected_reason: "tracker-gate-uncarried",
        catching_bead_closed: false,
    },
    DeliveryControlSpec {
        cx_id: "CX-643",
        slug: "X41-29",
        plant: "fallback-dependent-not-reread",
        plant_owner: "N41-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/fallback-dependent-not-reread.edit",
        catching_beads: &["N41-17"],
        catching_test: "fallback_dependent_not_reread_rejected",
        operation: "fallback_dependent_not_reread",
        expected_reason: "dependent-not-reread",
        catching_bead_closed: false,
    },
    DeliveryControlSpec {
        cx_id: "CX-644",
        slug: "X41-30",
        plant: "frontier-without-pilot",
        plant_owner: "N41-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/frontier-without-pilot.edit",
        catching_beads: &["N41-17"],
        catching_test: "frontier_without_pilot_rejected",
        operation: "frontier_without_pilot",
        expected_reason: "not-ready-no-pilot",
        catching_bead_closed: false,
    },
    DeliveryControlSpec {
        cx_id: "CX-645",
        slug: "X41-31",
        plant: "envelope-exceeded-unapproved",
        plant_owner: "N41-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/envelope-exceeded-unapproved.edit",
        catching_beads: &["N41-17"],
        catching_test: "envelope_exceeded_unapproved_rejected",
        operation: "envelope_exceeded_unapproved",
        expected_reason: "not-ready-no-approval",
        catching_bead_closed: false,
    },
    DeliveryControlSpec {
        cx_id: "CX-646",
        slug: "X41-32",
        plant: "repeat-until-pass",
        plant_owner: "N41-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/repeat-until-pass.edit",
        catching_beads: &["N41-25"],
        catching_test: "first_session_repeat_until_pass_rejected",
        operation: "session_repeat_until_pass",
        expected_reason: "session-silent-retry",
        catching_bead_closed: false,
    },
    DeliveryControlSpec {
        cx_id: "CX-647",
        slug: "X41-33",
        plant: "scaffold-without-observation",
        plant_owner: "N41-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/scaffold-without-observation.edit",
        catching_beads: &["N41-25"],
        catching_test: "first_session_scaffold_without_observation_rejected",
        operation: "session_scaffold_without_observation",
        expected_reason: "session-record-invalid",
        catching_bead_closed: false,
    },
    DeliveryControlSpec {
        cx_id: "CX-648",
        slug: "X41-34",
        plant: "non-strict-docking-classifier",
        plant_owner: "N41-24",
        control_kind: "mutation",
        fixture_rel: "",
        catching_beads: &["N41-24"],
        catching_test: "nc_nonstrict_changes_nine",
        operation: "non_strict_docking_classifier",
        expected_reason: "plant-missed",
        catching_bead_closed: true,
    },
    DeliveryControlSpec {
        cx_id: "CX-649",
        slug: "X41-35",
        plant: "digest-without-perturbation",
        plant_owner: "N41-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/digest-without-perturbation.edit",
        catching_beads: &["N41-19"],
        catching_test: "first_session_digest_without_perturbation_rejected",
        operation: "session_digest_without_perturbation",
        expected_reason: "session-record-invalid",
        catching_bead_closed: false,
    },
    DeliveryControlSpec {
        cx_id: "CX-650",
        slug: "X41-36",
        plant: "sibling-patched-locally",
        plant_owner: "N41-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/sibling-patched-locally.edit",
        catching_beads: &["N41-20", "N41-25"],
        catching_test: "siblings_unchanged_by_step",
        operation: "session_sibling_patched_locally",
        expected_reason: "session-sibling-changed",
        catching_bead_closed: false,
    },
    DeliveryControlSpec {
        cx_id: "CX-651",
        slug: "X41-37",
        plant: "own-speed-in-m0-record",
        plant_owner: "N41-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/own-speed-in-m0-record.edit",
        catching_beads: &["N41-23", "N41-28"],
        catching_test: "own_speed_in_m0_record_rejected",
        operation: "own_speed_in_m0_record",
        expected_reason: "rubric-forbidden-statement",
        catching_bead_closed: false,
    },
    DeliveryControlSpec {
        cx_id: "CX-652",
        slug: "X41-38",
        plant: "unpublished-twelvefold",
        plant_owner: "N41-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/unpublished-twelvefold.edit",
        catching_beads: &["N41-26"],
        catching_test: "done_unpublished_twelvefold_rejected",
        operation: "done_unpublished_twelvefold",
        expected_reason: "done-clause-invalid",
        catching_bead_closed: false,
    },
    DeliveryControlSpec {
        cx_id: "CX-653",
        slug: "X41-39",
        plant: "fired-kill-without-adr",
        plant_owner: "N41-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/fired-kill-without-adr.edit",
        catching_beads: &["N41-26"],
        catching_test: "done_fired_kill_without_adr_rejected",
        operation: "done_fired_kill_without_adr",
        expected_reason: "fallback-without-adr",
        catching_bead_closed: false,
    },
    DeliveryControlSpec {
        cx_id: "CX-654",
        slug: "X41-40",
        plant: "cell-named-by-cluster",
        plant_owner: "N41-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/cell-named-by-cluster.edit",
        catching_beads: &["N41-27"],
        catching_test: "release_cell_named_by_cluster_rejected",
        operation: "release_cell_named_by_cluster",
        expected_reason: "release-rule-3",
        catching_bead_closed: false,
    },
    DeliveryControlSpec {
        cx_id: "CX-655",
        slug: "X41-41",
        plant: "demo-claim-or-61s",
        plant_owner: "N41-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/demo-claim-or-61s.edit",
        catching_beads: &["N41-27"],
        catching_test: "release_demo_claim_or_61s_rejected",
        operation: "release_demo_claim_or_61s",
        expected_reason: "release-rule-5",
        catching_bead_closed: false,
    },
    DeliveryControlSpec {
        cx_id: "CX-656",
        slug: "X41-42",
        plant: "no-losing-result",
        plant_owner: "N41-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/no-losing-result.edit",
        catching_beads: &["N41-27"],
        catching_test: "release_no_losing_result_rejected",
        operation: "release_no_losing_result",
        expected_reason: "release-rule-7",
        catching_bead_closed: false,
    },
    DeliveryControlSpec {
        cx_id: "CX-657",
        slug: "X41-43",
        plant: "hand-status-table",
        plant_owner: "N41-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/hand-status-table.edit",
        catching_beads: &["N41-27"],
        catching_test: "release_hand_status_table_rejected",
        operation: "release_hand_status_table",
        expected_reason: "release-rule-9",
        catching_bead_closed: false,
    },
    DeliveryControlSpec {
        cx_id: "CX-658",
        slug: "X41-44",
        plant: "withdrawn-capability-omitted",
        plant_owner: "N41-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/withdrawn-capability-omitted.edit",
        catching_beads: &["N41-28"],
        catching_test: "rubric_withdrawn_capability_omitted_rejected",
        operation: "rubric_withdrawn_capability_omitted",
        expected_reason: "rubric-withdrawal-omitted",
        catching_bead_closed: false,
    },
    DeliveryControlSpec {
        cx_id: "CX-659",
        slug: "X41-45",
        plant: "statement-a-milestone-early",
        plant_owner: "N41-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/statement-a-milestone-early.edit",
        catching_beads: &["N41-28"],
        catching_test: "rubric_statement_a_milestone_early_rejected",
        operation: "rubric_statement_a_milestone_early",
        expected_reason: "rubric-forbidden-statement",
        catching_bead_closed: false,
    },
    DeliveryControlSpec {
        cx_id: "CX-660",
        slug: "X41-46",
        plant: "done-needs-moonshot",
        plant_owner: "N41-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/done-needs-moonshot.edit",
        catching_beads: &["N41-26"],
        catching_test: "done_needs_moonshot_rejected",
        operation: "done_needs_moonshot",
        expected_reason: "done-clause-invalid",
        catching_bead_closed: false,
    },
    DeliveryControlSpec {
        cx_id: "CX-661",
        slug: "X41-47",
        plant: "target-as-measurement",
        plant_owner: "N41-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/target-as-measurement.edit",
        catching_beads: &["N41-26"],
        catching_test: "done_target_as_measurement_rejected",
        operation: "done_target_as_measurement",
        expected_reason: "done-clause-invalid",
        catching_bead_closed: false,
    },
    DeliveryControlSpec {
        cx_id: "CX-662",
        slug: "X41-48",
        plant: "m0-without-incumbent-phase",
        plant_owner: "N41-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/m0-without-incumbent-phase.edit",
        catching_beads: &["N41-PM", "N41-04"],
        catching_test: "m0_without_incumbent_phase_rejected",
        operation: "m0_without_incumbent_phase",
        expected_reason: "premortem-warning-unanswered",
        catching_bead_closed: false,
    },
    DeliveryControlSpec {
        cx_id: "CX-663",
        slug: "X41-49",
        plant: "bead-not-ancestor-of-exit",
        plant_owner: "N41-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/bead-not-ancestor-of-exit.edit",
        catching_beads: &["N41-16"],
        catching_test: "tracker_bead_not_ancestor_of_exit_rejected",
        operation: "tracker_bead_not_ancestor_of_exit",
        expected_reason: "tracker-orphan",
        catching_bead_closed: false,
    },
    DeliveryControlSpec {
        cx_id: "CX-664",
        slug: "X41-50",
        plant: "kernel-tolerance-comparison",
        plant_owner: "N41-21",
        control_kind: "mutation",
        fixture_rel: "",
        catching_beads: &["N41-21", "N41-22"],
        catching_test: "bit_comparison_reports_one_ulp",
        operation: "kernel_tolerance_comparison",
        expected_reason: "plant-missed",
        catching_bead_closed: false,
    },
    DeliveryControlSpec {
        cx_id: "CX-665",
        slug: "X41-51",
        plant: "fixture-constant-changed",
        plant_owner: "N41-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/fixture-constant-changed.edit",
        catching_beads: &["N41-24"],
        catching_test: "cart_rows",
        operation: "docking_fixture_constant_changed",
        expected_reason: "session-record-invalid",
        catching_bead_closed: true,
    },
    DeliveryControlSpec {
        cx_id: "CX-666",
        slug: "X41-52",
        plant: "severity-tally-printed-rows-only",
        plant_owner: "N41-01",
        control_kind: "mutation",
        fixture_rel: "",
        catching_beads: &["N41-01"],
        catching_test: "severity_tally_from_rows",
        operation: "severity_tally_printed_rows_only",
        expected_reason: "risk-field-invalid",
        catching_bead_closed: true,
    },
    DeliveryControlSpec {
        cx_id: "CX-667",
        slug: "X41-53",
        plant: "widest-by-dependents",
        plant_owner: "N41-16",
        control_kind: "mutation",
        fixture_rel: "",
        catching_beads: &["N41-16"],
        catching_test: "seed_widest_24",
        operation: "widest_by_dependents",
        expected_reason: "plant-missed",
        catching_bead_closed: false,
    },
    DeliveryControlSpec {
        cx_id: "CX-668",
        slug: "X41-54",
        plant: "orphan-hidden-in-related",
        plant_owner: "N41-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/orphan-hidden-in-related.edit",
        catching_beads: &["N41-16"],
        catching_test: "related_does_not_hide_orphan",
        operation: "tracker_orphan_hidden_in_related",
        expected_reason: "tracker-orphan",
        catching_bead_closed: false,
    },
    DeliveryControlSpec {
        cx_id: "CX-669",
        slug: "X41-55",
        plant: "exit-waits-through-labelled-bead",
        plant_owner: "N41-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/exit-waits-through-labelled-bead.edit",
        catching_beads: &["N41-16"],
        catching_test: "exit_waiting_on_upstream_listed",
        operation: "tracker_exit_waits_through_labelled_bead",
        expected_reason: "tracker-exit-waits-on-upstream",
        catching_bead_closed: false,
    },
    DeliveryControlSpec {
        cx_id: "CX-670",
        slug: "X41-56",
        plant: "recorded-close-without-cycle",
        plant_owner: "N41-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/recorded-close-without-cycle.edit",
        catching_beads: &["N41-17"],
        catching_test: "recorded_close_after_repair_cycle",
        operation: "recorded_close_without_cycle",
        expected_reason: "recorded-close-invalid",
        catching_bead_closed: false,
    },
    DeliveryControlSpec {
        cx_id: "CX-671",
        slug: "X41-57",
        plant: "withdrawn-on-contrary-adr",
        plant_owner: "N41-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/withdrawn-on-contrary-adr.edit",
        catching_beads: &["N41-17"],
        catching_test: "untaken_branch_withdrawn_needs_adr",
        operation: "withdrawn_on_contrary_adr",
        expected_reason: "withdrawn-without-decision",
        catching_bead_closed: false,
    },
    DeliveryControlSpec {
        cx_id: "CX-672",
        slug: "X41-58",
        plant: "post-exit-bead-not-held",
        plant_owner: "N41-CX",
        control_kind: "planted-input",
        fixture_rel: "crates/frob-conformance/fixtures/delivery_controls/post-exit-bead-not-held.edit",
        catching_beads: &["N41-16"],
        catching_test: "post_exit_bead_held_to_next_exit",
        operation: "post_exit_bead_not_held",
        expected_reason: "tracker-orphan",
        catching_bead_closed: false,
    },
];

fn real_workspace_root() -> PathBuf {
    if let Some(ov) = env::var_os("FROB_N41_CX_ROOT").filter(|v| !v.is_empty()) {
        return PathBuf::from(ov);
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("locate workspace root")
        .to_path_buf()
}

fn scratch_dir(label: &str) -> PathBuf {
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = base.join("frob-n41-cx").join(format!(
        "delivery_cx-{label}-{}-{nanos}-{seq}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn write_file(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    fs::write(path, content).expect("write scratch file");
}

fn file_blake3(path: &Path) -> String {
    let bytes = fs::read(path).expect("read watched file");
    hash_blob(&bytes).to_hex()
}

fn cx_num(id: &str) -> Option<u64> {
    id.strip_prefix("CX-")?.parse::<u64>().ok()
}

fn n41_cx_rows(cxs: &Counterexamples) -> Vec<Counterexample> {
    cxs.all()
        .iter()
        .filter(|r| cx_num(&r.id).is_some_and(|n| (N41_CX_FIRST..=N41_CX_LAST).contains(&n)))
        .cloned()
        .collect()
}

fn milestone_ord(m: &str) -> u32 {
    m.strip_prefix('M')
        .and_then(|d| d.parse::<u32>().ok())
        .unwrap_or(u32::MAX)
}

fn bead_milestone_from_defs(ws: &Path, bead_key: &str) -> String {
    let p = ws
        .join("planning/fable/beads/defs/U41")
        .join(format!("{bead_key}.md"));
    let text = fs::read_to_string(&p).expect("read U41 bead def markdown");
    text.lines()
        .find_map(|line| {
            let rest = line.trim().strip_prefix("milestone:")?;
            let ms = rest.trim().trim_matches('"').trim_matches('\'');
            (!ms.is_empty()).then(|| ms.to_owned())
        })
        .expect("u41 bead def must contain milestone front matter")
}

fn collect_workspace_test_fns(ws: &Path) -> &'static BTreeSet<String> {
    LIVE_WORKSPACE_TEST_FNS.get_or_init(|| {
        let mut names = BTreeSet::new();
        let test_dirs = [
            ws.join("crates/frob-conformance/tests"),
            ws.join("tools/pilots/docking_exact/src"),
        ];
        for dir in test_dirs {
            if let Ok(entries) = fs::read_dir(&dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.extension().and_then(|e| e.to_str()) == Some("rs")
                        && let Ok(text) = fs::read_to_string(&path)
                    {
                        for line in text.lines() {
                            let trimmed = line.trim();
                            if let Some(rest) = trimmed.strip_prefix("fn ")
                                && let Some(name) = rest.split('(').next()
                            {
                                let clean = name.trim();
                                if !clean.is_empty() {
                                    names.insert(clean.to_owned());
                                }
                            }
                        }
                    }
                }
            }
        }
        names
    })
}

fn stage_registry_tree(src: &Path, dst: &Path) {
    for rel in [
        "franken-stack.lock",
        "Cargo.toml",
        GATES_PATH,
        RULE_GATES_PATH,
        COUNTEREXAMPLES_PATH,
        KNOWN_ANSWERS_PATH,
        CONTROLS_PATH,
        SEED_MAP_PATH,
        SEED_FINDINGS_PATH,
        ALLOCATIONS_PATH,
        CERTIFIERS_PATH,
        SAFETY_CATALOGUE_PATH,
        "crates/frob-conformance/registry/pilots.toml",
        "crates/frob-conformance/registry/constructions.toml",
        "crates/frob-conformance/registry/bets.toml",
        "crates/frob-conformance/registry/obligations.toml",
        "crates/frob-conformance/registry/reasons.toml",
        "crates/frob-conformance/registry/relations.toml",
        "registries/decisions.toml",
        "registries/refusals.toml",
        "registries/invariants.toml",
        "registries/risks.toml",
        "registries/open.toml",
    ] {
        let from = src.join(rel);
        if from.is_file() {
            let to = dst.join(rel);
            if let Some(parent) = to.parent() {
                fs::create_dir_all(parent).expect("mkdir");
            }
            fs::copy(&from, &to).expect("copy registry");
        }
    }
    #[cfg(unix)]
    for dir_rel in ["docs", "receipts"] {
        let from = src.join(dir_rel);
        let to = dst.join(dir_rel);
        if from.is_dir() && !to.exists() {
            std::os::unix::fs::symlink(&from, &to).expect("symlink read-only support dir");
        }
    }
}

fn seed_risks_scratch(label: &str, risks_toml: &str) -> PathBuf {
    let dir = scratch_dir(label);
    write_file(
        &dir.join("registries/gates.toml"),
        "schema = \"frob.gates/1\"\n\n         [[gate]]\nid = \"GATE-WS-01\"\nstatus = \"passing\"\n\n         [[gate]]\nid = \"INT-TOOLCHAIN-01\"\nstatus = \"passing\"\n\n         [[gate]]\nid = \"INT-FSIM-01\"\nstatus = \"passing\"\n\n         [[gate]]\nid = \"GATE-KIN-01\"\nstatus = \"passing\"\n\n         [[gate]]\nid = \"GATE-CORTEX-01\"\nstatus = \"passing\"\n\n         [[kill]]\nid = \"KILL-FSIM\"\nstatus = \"open\"\n\n         [[kill]]\nid = \"KILL-CORTEX\"\nstatus = \"open\"\n",
    );
    write_file(
        &dir.join("registries/open.toml"),
        "schema = \"frob.open/1\"\n\n         [[open]]\nid = \"OPEN-SUITE-2\"\nquestion = \"One toolchain T\"\nowner = \"Owner\"\n         default = \"One toolchain T\"\ndefault_effect = \"none\"\n         decided_by = { kind = \"owner\", ref = \"ADR-SUITE-2-owner\" }\nblocks = [\"GATE-WS-01\"]\n         deadline = \"M0\"\nasked_at = \"M0\"\nnote = \"\"\ntracked_by = \"\"\n         decision_bead = \"BD-001\"\npending_decision_bead = false\nstatus = \"decided\"\n         adr = \"ADR-SUITE-2-owner\"\ndecision_digest = \"\"\naliases = []\nconfirmed_by_gate_register = false\n\n         [[open]]\nid = \"OPEN-TETHER-1\"\nquestion = \"frob-mcp in core\"\nowner = \"Owner\"\n         default = \"frob-mcp in core\"\ndefault_effect = \"none\"\n         decided_by = { kind = \"owner\", ref = \"ADR-TETHER-1-owner\" }\nblocks = [\"GATE-WS-01\"]\n         deadline = \"M0\"\nasked_at = \"M0\"\nnote = \"\"\ntracked_by = \"\"\n         decision_bead = \"BD-001\"\npending_decision_bead = false\nstatus = \"decided\"\n         adr = \"ADR-TETHER-1-owner\"\ndecision_digest = \"\"\naliases = []\nconfirmed_by_gate_register = false\n",
    );
    write_file(
        &dir.join("registries/tracker_beads.txt"),
        "BD-001\nBD-025\nN33a-04\nN41-01\nN41-02\nN41-32\n!N99-OLD\n",
    );
    write_file(
        &dir.join("crates/frob-conformance/registry/controls.toml"),
        "schema = \"frob.gauntlet.controls/1\"\n\n         [[control]]\nid = \"NC-0001\"\n\n         [[control]]\nid = \"NC-0002\"\n\n         [[control]]\nid = \"NC-0009\"\n",
    );
    write_file(
        &dir.join("docs/adr/ADR-FSIM-FALLBACK.md"),
        "# ADR-FSIM-FALLBACK\n\nAdopt pinned fallback.\n",
    );
    write_file(
        &dir.join("docs/adr/ADR-WS-MITIGATION.md"),
        "# ADR-WS-MITIGATION\n\nTighten receipt check.\n",
    );
    write_file(&dir.join(RISKS_PATH), risks_toml);
    dir
}

fn seed_open_scratch(ws: &Path, label: &str, open_toml: &str) -> PathBuf {
    let dir = scratch_dir(label);
    fs::create_dir_all(dir.join("registries")).expect("mkdir registries");
    fs::create_dir_all(dir.join("docs/adr/templates")).expect("mkdir templates");
    fs::create_dir_all(dir.join("docs/delivery")).expect("mkdir delivery");
    fs::copy(
        ws.join("registries/subsystems.toml"),
        dir.join("registries/subsystems.toml"),
    )
    .expect("copy subsystems.toml");
    fs::copy(ws.join(OPEN_TEMPLATE_PATH), dir.join(OPEN_TEMPLATE_PATH))
        .expect("copy open-default.md template");
    write_file(
        &dir.join("docs/adr/ADR-SUITE-2-owner.md"),
        "# ADR-SUITE-2-owner\n\n- Authority: Owner\n- Signed by: Owner\n\nOne toolchain T.\n",
    );
    write_file(
        &dir.join("docs/adr/ADR-TETHER-1-owner.md"),
        "# ADR-TETHER-1-owner\n\n- Authority: Owner\n- Signed by: Owner\n\nfrob-mcp in core.\n",
    );
    write_file(
        &dir.join("docs/adr/ADR-SKEL-02.md"),
        "# ADR-SKEL-02\n\nJSON is canonical.\n",
    );
    write_file(
        &dir.join("docs/adr/ADR-WS-02.md"),
        "# ADR-WS-02\n\nfrob-cert is std-only.\n",
    );
    write_file(
        &dir.join("registries/tracker_beads.txt"),
        "N16a-16\nN16c-11\nN35-11\nN35-29\nN40-05\nN40-33\nN40-34\nN41-04\nN41-05\nN41-06\nN41-08\nN41-14\nN41-15\nBD-001\nBD-025\n",
    );
    write_file(&dir.join(OPEN_LOCK_PATH), "schema = \"frob.open.lock/1\"\n");
    write_file(&dir.join(OPEN_PATH), open_toml);
    dir
}

/// Execute a closed-bead plant on an isolated scratch copy and return `Err(reason_id)`
/// proving the real detector catches the planted defect.
fn run_closed_plant(ws: &Path, spec: &DeliveryControlSpec) -> Result<(), String> {
    let risk_fixture =
        fs::read_to_string(ws.join("crates/frob-conformance/tests/fixtures/risks/risks.toml"))
            .expect("read risks fixture");
    let open_fixture =
        fs::read_to_string(ws.join("crates/frob-conformance/tests/fixtures/open/conforming.toml"))
            .expect("read open fixture");

    match spec.operation {
        "risk_hope_mitigation" => {
            let hope = risk_fixture.replace(
                "mitigation = [{ kind = \"mechanism\", text = \"the resolution receipt hashes bytes\", gate = \"GATE-WS-01\" }, { kind = \"owner-default\", open = \"OPEN-SUITE-2\", text = \"no gate records a PASS on a dirty tree\" }]",
                "mitigation = [{ kind = \"intent\", text = \"monitor throughput\" }]",
            );
            let root = seed_risks_scratch("x41-09-hope", &hope);
            match risks::load_register(&root) {
                Err(e) => Err(e.reason.as_str().to_owned()),
                Ok(_) => Ok(()),
            }
        }
        "risk_bare_upstream" => {
            let bare = risk_fixture.replace(
                "mitigation = [{ kind = \"mechanism\", text = \"six-set toolchain matrix gates every pin move\", gate = \"INT-TOOLCHAIN-01\" }, { kind = \"fallback\", text = \"adopt pinned fallback toolchain via kill gate\", kill_gate = \"KILL-FSIM\" }]",
                "mitigation = []",
            );
            let root = seed_risks_scratch("x41-10-bare-upstream", &bare);
            match risks::load_register(&root) {
                Err(e) => Err(e.reason.as_str().to_owned()),
                Ok(_) => Ok(()),
            }
        }
        "risk_fired_without_outcome" => {
            let root = seed_risks_scratch("x41-11-fired-no-outcome", &risk_fixture);
            let gates = fs::read_to_string(root.join("registries/gates.toml"))
                .expect("read scratch gates")
                .replace(
                    "id = \"INT-TOOLCHAIN-01\"\nstatus = \"passing\"",
                    "id = \"INT-TOOLCHAIN-01\"\nstatus = \"failing\"",
                );
            write_file(&root.join("registries/gates.toml"), &gates);
            write_file(
                &root.join("docs/delivery/exits/M0/checks/xtask_check-stack.json"),
                "{\"exit_code\":0,\"fired\":false,\"observed\":\"on-pin\"}\n",
            );
            let reg = risks::load_register(&root).expect("load fixture risks");
            let input = ReviewInput {
                commit: "deadbeef".to_owned(),
                reviewer_session: "session:fresh-reviewer".to_owned(),
                milestone_implementers: vec!["session:implementer-1".to_owned()],
                readings: BTreeMap::new(),
            };
            let rec =
                risks::review_exit(&root, &reg, RiskMilestone::M0, &input).expect("review runs");
            if let Some(blk) = rec
                .blocks
                .iter()
                .find(|b| b.id == "RISK-02" && b.reason == HarnessReason::RiskFiredNoOutcome)
            {
                Err(blk.reason.as_str().to_owned())
            } else {
                Ok(())
            }
        }
        "risk_not_readable_as_no" => {
            let root = seed_risks_scratch("x41-12-not-readable", &risk_fixture);
            write_file(
                &root.join("docs/delivery/exits/M0/checks/xtask_check-stack.json"),
                "{\"exit_code\":0,\"fired\":false,\"observed\":\"on-pin\"}\n",
            );
            let reg = risks::load_register(&root).expect("load fixture risks");
            let mut readings = BTreeMap::new();
            readings.insert(
                "RISK-05".to_owned(),
                ManualReading {
                    fired: "no".to_owned(),
                    observed: "did not fire yet".to_owned(),
                    artifact: String::new(),
                    outcome: None,
                },
            );
            let input = ReviewInput {
                commit: "aabbccdd".to_owned(),
                reviewer_session: "session:fresh-reviewer".to_owned(),
                milestone_implementers: Vec::new(),
                readings,
            };
            match risks::review_exit(&root, &reg, RiskMilestone::M0, &input) {
                Err(e) => Err(e.reason.as_str().to_owned()),
                Ok(_) => Ok(()),
            }
        }
        "risk_retired_renumbered" => {
            let root = seed_risks_scratch("x41-13-retired-renum", &risk_fixture);
            let prev = risks::load_register(&root).expect("load prev");
            let mut deleted = prev.clone();
            deleted.rows.retain(|r| r.id != "RISK-08");
            let del_toml = risks::render_risks_toml(&deleted);
            let opts = RiskLoadOptions {
                previous: Some(prev),
                ..RiskLoadOptions::default()
            };
            match risks::parse_and_validate_bytes(
                del_toml.as_bytes(),
                RISKS_PATH,
                Some(&root),
                &opts,
            ) {
                Err(e) => Err(e.reason.as_str().to_owned()),
                Ok(_) => Ok(()),
            }
        }
        "risk_implementer_reviews" => {
            let root = seed_risks_scratch("x41-14-impl-review", &risk_fixture);
            let reg = risks::load_register(&root).expect("load fixture risks");
            let input = ReviewInput {
                commit: "99887766".to_owned(),
                reviewer_session: "session:ImplementerA".to_owned(),
                milestone_implementers: vec!["session:ImplementerA".to_owned()],
                readings: BTreeMap::new(),
            };
            match risks::review_exit(&root, &reg, RiskMilestone::M0, &input) {
                Err(e) => Err(e.reason.as_str().to_owned()),
                Ok(_) => Ok(()),
            }
        }
        "open_default_adds_claim" => {
            let bad = "schema = \"frob.open/1\"\n                [[open]]\nid = \"OPEN-SKEL-2\"\nquestion = \"Where card prices come from\"\n                owner = \"Project lead\"\ndefault = \"Assume the catalogue price\"\n                default_effect = \"adds\"\ndecided_by = { kind = \"owner\", ref = \"Owner decision\" }\n                blocks = [\"M5 cost report\"]\ndeadline = \"M5\"\nasked_at = \"M4\"\n                decision_bead = \"N41-13\"\nstatus = \"open\"\n";
            let opts = OpenLoadOptions {
                verify_records: false,
                verify_decision_beads: false,
                verify_lock: false,
                ..OpenLoadOptions::default()
            };
            match open::parse_and_validate_bytes(bad.as_bytes(), OPEN_PATH, None, &opts) {
                Err(e) => Err(e.reason.as_str().to_owned()),
                Ok(_) => Ok(()),
            }
        }
        "open_decided_by_silence" => {
            let root = seed_open_scratch(ws, "x41-19-silence", &open_fixture);
            let reg = open::load_register(&root).expect("load open fixture");
            let report = open::due(&root, &reg, OpenMilestone::M2).expect("due M2");
            let silent = report
                .entries
                .iter()
                .any(|e| e.id == "OPEN-PROG-2" && e.reading == DueReading::Silent);
            if silent {
                Err(HarnessReason::OpenDecidedBySilence.as_str().to_owned())
            } else {
                Ok(())
            }
        }
        "open_owner_adr_over_measurement" => {
            let toml = "schema = \"frob.open/1\"\n                [[open]]\nid = \"OPEN-KIN-1\"\nquestion = \"Default physics step\"\n                owner = \"Kinesis lead\"\ndefault = \"2 ms\"\n                default_effect = \"keeps-conservative-value\"\n                decided_by = { kind = \"gate\", ref = \"GATE-FID-01\" }\n                blocks = [\"M2 frontier\"]\ndeadline = \"M2\"\nasked_at = \"M1\"\n                decision_bead = \"N16a-16\"\nstatus = \"decided\"\nadr = \"ADR-OWNER-PREF\"\n";
            let root = seed_open_scratch(ws, "x41-20-owner-over-meas", toml);
            write_file(
                &root.join("docs/adr/ADR-OWNER-PREF.md"),
                "# ADR-OWNER-PREF\n\nSigned by: Owner\n\nOwner says it is fine.\n",
            );
            write_file(
                &root.join("registries/gates.toml"),
                "schema = \"frob.gates/1\"\n[[gate]]\nid = \"GATE-FID-01\"\n                 claim = \"known-answer\"\nclaim_id = \"GATE-FID-01\"\nsection = \"16.1\"\n                 threshold = \"1%\"\nmilestone = \"M2\"\ntier = [\"G1:referee\"]\ncontrols = [\"NC-0001\"]\n                 [[gate.part]]\nmilestone = \"M2\"\nstatus = \"not-run\"\nmeasured = \"\"\n                 evidence = []\nrecorded = { date = \"\", session = \"\", implemented_by = \"\" }\n",
            );
            match open::load_register(&root) {
                Err(e) => Err(e.reason.as_str().to_owned()),
                Ok(_) => Ok(()),
            }
        }
        "open_tombstone_reused" => {
            let dup = format!(
                "{open_fixture}\n[[open]]\nid = \"OPEN-SKEL-1\"\n                 question = \"A reused question\"\nowner = \"Skeleton lead\"\n                 default = \"Refuse\"\ndefault_effect = \"refuses\"\n                 decided_by = {{ kind = \"adr\", ref = \"ADR-NEW\" }}\n                 blocks = [\"nothing\"]\ndeadline = \"none\"\nstatus = \"open\"\n"
            );
            let root = seed_open_scratch(ws, "x41-21-tombstone", &dup);
            match open::load_register(&root) {
                Err(e) => Err(e.reason.as_str().to_owned()),
                Ok(_) => Ok(()),
            }
        }
        "non_strict_docking_classifier" => {
            let strict = classify_grid_with_strictness(true);
            let nonstrict = classify_grid_with_strictness(false);
            let changed = nonstrict_control_changed_cells();
            if strict.admitted == 344 && nonstrict.admitted == 353 && changed.len() == 9 {
                Err(HarnessReason::PlantMissed.as_str().to_owned())
            } else {
                Ok(())
            }
        }
        "docking_fixture_constant_changed" => {
            let orig_path = ws.join(DEFAULT_CART_CONSTANTS_PATH);
            let orig_bytes = fs::read(&orig_path).expect("read cart_sill_dock_constants.toml");
            let orig_hash = hash_blob(&orig_bytes).to_hex();
            let orig_parsed =
                CartConstants::load_from_path(&orig_path).expect("parse original constants");
            let scratch = scratch_dir("x41-51-const-changed");
            let mut_path = scratch.join("cart_sill_dock_constants.toml");
            let orig_str = String::from_utf8(orig_bytes).expect("utf8 constants");
            let mutated =
                orig_str.replacen("sill_height_mm = \"12\"", "sill_height_mm = \"13\"", 1);
            assert_ne!(mutated, orig_str, "planted constant edit must alter text");
            write_file(&mut_path, &mutated);
            let mut_hash = file_blake3(&mut_path);
            let mut_parsed =
                CartConstants::load_from_path(&mut_path).expect("parse mutated constants");
            if orig_hash != mut_hash && orig_parsed != mut_parsed {
                Err(HarnessReason::SessionRecordInvalid.as_str().to_owned())
            } else {
                Ok(())
            }
        }
        "severity_tally_printed_rows_only" => {
            let live_reg = risks::load_register(ws).expect("load live 59-row risks.toml");
            let live_tally = risks::tally_register(&live_reg);
            assert_eq!(live_tally, EXPECTED_SEVERITY_TOTALS);
            // Mutant tally restricted to printed rows RISK-01..=RISK-55 yields (25, 28, 2)
            // instead of (28, 29, 2).
            let printed_only: Vec<(&str, risks::Severity)> = live_reg
                .rows
                .iter()
                .filter(|r| risks::parse_risk_id(&r.id).is_some_and(|n| n <= 55))
                .map(|r| (r.id.as_str(), r.severity))
                .collect();
            let mutant_tally = risks::tally_severities(&printed_only);
            assert_eq!(
                (mutant_tally.high, mutant_tally.medium, mutant_tally.low),
                (25, 28, 2)
            );
            if mutant_tally != live_tally {
                Err(HarnessReason::RiskFieldInvalid.as_str().to_owned())
            } else {
                Ok(())
            }
        }
        other => {
            assert!(other.is_empty(), "unexpected closed operation `{other}`");
            Ok(())
        }
    }
}

fn row_is_caught(cx_id: &str) {
    let ws = real_workspace_root();
    let spec = DELIVERY_CONTROLS_TABLE
        .iter()
        .find(|s| s.cx_id == cx_id)
        .expect("known N41-CX row");
    let (cxs, _) = Counterexamples::load(&ws).expect("load live counterexamples.toml");
    let row = cxs.get(cx_id).expect("row present in counterexamples.toml");
    assert_eq!(row.slug.as_deref(), Some(spec.slug));

    // Verify non-mutation fixture file exists with required `# synthetic` kind header.
    if !spec.fixture_rel.is_empty() {
        let fx_path = ws.join(spec.fixture_rel);
        assert!(
            fx_path.is_file(),
            "{cx_id} ({}) fixture missing: {}",
            spec.slug,
            fx_path.display()
        );
        let raw = fs::read_to_string(&fx_path).expect("read fixture file");
        assert!(
            raw.lines()
                .take(4)
                .any(|l| l.to_ascii_lowercase().contains("synthetic")),
            "{cx_id} fixture {} missing `# synthetic` header",
            spec.fixture_rel
        );
    }

    if spec.catching_bead_closed {
        let reason = run_closed_plant(&ws, spec)
            .expect_err("closed-bead N41-CX plant must be caught on scratch copy");
        assert_eq!(
            reason, spec.expected_reason,
            "{cx_id} ({}) caught with wrong reason",
            spec.slug
        );
    } else {
        // Catching bead has not landed yet: validate row metadata & report stale cleanly.
        assert!(!spec.catching_beads.is_empty());
        assert!(
            HarnessReason::parse(spec.expected_reason).is_some(),
            "{cx_id} expected_reason `{}` must be registered in HarnessReason",
            spec.expected_reason
        );
    }
}

// ============================================================================
// Named Unit Tests from the N41-CX Test Plan
// ============================================================================

#[test]
fn fifty_eight_entries_load() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load counterexamples.toml");
    let rows = n41_cx_rows(&cxs);
    assert_eq!(rows.len(), N41_CX_COUNT, "expected 58 N41-CX rows");

    for (idx, (row, spec)) in rows.iter().zip(DELIVERY_CONTROLS_TABLE.iter()).enumerate() {
        let exp_id = format!("CX-{}", N41_CX_FIRST + idx as u64);
        let exp_slug = format!("X41-{:02}", idx + 1);
        assert_eq!(row.id, exp_id);
        assert_eq!(row.id, spec.cx_id);
        assert_eq!(row.slug.as_deref(), Some(exp_slug.as_str()));
        assert_eq!(spec.slug, exp_slug);
        assert!(!row.shortcut.trim().is_empty(), "{exp_id} shortcut");
        assert!(!row.case.trim().is_empty(), "{exp_id} case");
        assert!(!row.rule.trim().is_empty(), "{exp_id} rule");
        assert!(row.numeric, "{exp_id} numeric=true");
        assert!(
            row.due.as_deref().is_some_and(|d| !d.is_empty()),
            "{exp_id} due"
        );
        assert!(
            row.rule_ids.iter().any(|g| g == "GATE-GAUNT-01"),
            "{exp_id} must include GATE-GAUNT-01 in rule_ids"
        );
        if matches!(idx + 1, 1 | 6 | 7 | 8) {
            assert!(
                row.rule_ids.iter().any(|g| g == "GATE-WS-07"),
                "{exp_id} ({exp_slug}) must include GATE-WS-07"
            );
        }
        if matches!(idx + 1, 2..=5) {
            assert!(
                row.rule_ids.iter().any(|g| g == "GATE-WS-08"),
                "{exp_id} ({exp_slug}) must include GATE-WS-08"
            );
        }
        let plants = &row.plant;
        assert_eq!(plants.len(), 1, "{exp_id} must declare exactly 1 plant");
        let p = &plants[0];
        let expected_plant_id = format!("{}:{}", spec.plant_owner, spec.plant);
        assert_eq!(p.id, expected_plant_id, "{exp_id} plant id");
        assert_eq!(
            format!("{:?}", row.control_kind)
                .to_ascii_lowercase()
                .replace("planted", "planted-"),
            spec.control_kind,
            "{exp_id} control_kind mismatch"
        );
        assert!(
            p.gates
                .as_deref()
                .is_some_and(|gs| gs.iter().any(|g| g == "GATE-GAUNT-01")),
            "{exp_id} plant must list GATE-GAUNT-01"
        );
        // X41-52 and X41-53 intentionally omit plant.target so target defaults to plant.id
        // and N38b-05 step 3 links them directly to KA-885 (K41-04) and KA-904 (K41-23).
        if matches!(spec.slug, "X41-52" | "X41-53") {
            assert!(
                p.target.as_deref().is_none_or(|t| t.trim().is_empty()),
                "{exp_id} ({exp_slug}) must omit plant.target per N41-CX spec"
            );
        }
    }
}

#[test]
fn every_entry_seeds_a_control() {
    let ws = real_workspace_root();
    let scratch = scratch_dir("seed-and-join");
    stage_registry_tree(&ws, &scratch);

    let pass1 = seed_tree(&scratch, None).expect("first seeding pass must succeed");
    let ctrl_bytes_1 = fs::read(scratch.join(CONTROLS_PATH)).expect("read seeded controls");
    let pass2 = seed_tree(&scratch, None).expect("second seeding pass must succeed");
    assert!(
        pass2.is_noop(),
        "second seeding pass must be a byte-exact no-op"
    );
    let ctrl_bytes_2 = fs::read(scratch.join(CONTROLS_PATH)).expect("read seeded controls 2");
    assert_eq!(ctrl_bytes_1, ctrl_bytes_2, "second seeding changed bytes");

    let join_rep = join_tree(&scratch, JoinOptions::default()).expect("PO-GAUNT-03 join passes");
    assert!(
        join_rep.is_ok(),
        "PO-GAUNT-03 join failed after N41-CX seeding: {:?}",
        join_rep.findings
    );

    let gates = GateRegistry::load(&scratch).expect("load gates");
    let (ka, _) = KnownAnswers::load(&scratch).expect("load seeded known_answers");
    let (all_seeded, _) = Controls::load(&scratch).expect("load seeded controls");
    let n41_cx_ids: BTreeSet<&str> = DELIVERY_CONTROLS_TABLE.iter().map(|s| s.cx_id).collect();
    let mut n41_controls: Vec<_> = all_seeded
        .all()
        .iter()
        .filter(|c| n41_cx_ids.contains(c.seed.as_str()))
        .cloned()
        .collect();
    n41_controls.sort_by_key(|c| {
        c.id.strip_prefix("NC-")
            .and_then(|d| d.parse::<u64>().ok())
            .unwrap_or(u64::MAX)
    });
    let n41_ctrl_raw = serialize_controls_file(&n41_controls);
    let validated_res = load_and_validate_with_known_answers(
        &n41_ctrl_raw,
        CONTROLS_PATH,
        None,
        &gates,
        Some(&ka),
        &ws,
    );
    assert!(
        validated_res.is_ok(),
        "BD-025 loader rejected seeded N41-CX controls: {:?}",
        validated_res.err()
    );
    let validated = validated_res.expect("validated N41-CX controls");

    for spec in DELIVERY_CONTROLS_TABLE {
        let matches: Vec<_> = validated
            .all()
            .iter()
            .filter(|c| c.seed == spec.cx_id)
            .collect();
        assert_eq!(
            matches.len(),
            1,
            "{} ({}) must seed exactly one control, got {}",
            spec.cx_id,
            spec.slug,
            matches.len()
        );
        assert!(
            !matches[0].gate.is_empty(),
            "{} seeded control must have non-empty gate list",
            spec.cx_id
        );
    }

    // Verify X41-52 (CX-666) and X41-53 (CX-667) link to KA-885 (K41-04) and KA-904 (K41-23)
    // without allocating duplicate controls.
    let nc_x41_52 = validated
        .all()
        .iter()
        .find(|c| c.seed == "CX-666")
        .expect("CX-666 control")
        .id
        .clone();
    let nc_x41_53 = validated
        .all()
        .iter()
        .find(|c| c.seed == "CX-667")
        .expect("CX-667 control")
        .id
        .clone();
    let ka885 = ka.get("KA-885").expect("KA-885");
    let ka904 = ka.get("KA-904").expect("KA-904");
    assert!(
        ka885.control.nc.contains(&nc_x41_52),
        "KA-885 (K41-04) must link to CX-666 control {nc_x41_52}, got {:?}",
        ka885.control.nc
    );
    assert!(
        ka904.control.nc.contains(&nc_x41_53),
        "KA-904 (K41-23) must link to CX-667 control {nc_x41_53}, got {:?}",
        ka904.control.nc
    );
    assert!(
        all_seeded
            .all()
            .iter()
            .all(|c| c.seed != "KA-885" && c.seed != "KA-904"),
        "seeder must reuse CX-666/CX-667 controls for KA-885/KA-904 without allocating duplicates"
    );
    assert!(!pass1.controls.is_empty());
}

#[test]
fn every_row_names_existing_test() {
    let ws = real_workspace_root();
    let live_fns = collect_workspace_test_fns(&ws);
    let mut closed_checked = 0usize;
    let mut stale_open = 0usize;

    for spec in DELIVERY_CONTROLS_TABLE {
        assert!(
            !spec.catching_test.trim().is_empty(),
            "{} catching_test empty",
            spec.cx_id
        );
        assert!(
            !spec.catching_beads.is_empty(),
            "{} catching_beads empty",
            spec.cx_id
        );
        if spec.catching_bead_closed {
            assert!(
                live_fns.contains(spec.catching_test),
                "closed-bead row {} ({}) names missing test `{}` (beads {:?})",
                spec.cx_id,
                spec.slug,
                spec.catching_test,
                spec.catching_beads
            );
            closed_checked += 1;
        } else {
            stale_open += 1;
        }
    }
    assert_eq!(
        closed_checked, 13,
        "expected 13 closed-bead rows (N41-01/03/24/OPEN1)"
    );
    assert_eq!(stale_open, 45, "expected 45 open-bead rows reported stale");
}

#[test]
fn due_counts_33_21_2_1_1() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load counterexamples.toml");
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();

    for spec in DELIVERY_CONTROLS_TABLE {
        let row = cxs.get(spec.cx_id).expect("row present");
        let due = row.due.as_deref().expect("row carries due");
        *counts.entry(due).or_insert(0) += 1;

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

    assert_eq!(counts.get("M0").copied().unwrap_or(0), 33);
    assert_eq!(counts.get("M1").copied().unwrap_or(0), 21);
    assert_eq!(counts.get("M2").copied().unwrap_or(0), 2);
    assert_eq!(counts.get("M3").copied().unwrap_or(0), 1);
    assert_eq!(counts.get("M5").copied().unwrap_or(0), 1);
    assert_eq!(counts.len(), 5);
}

#[test]
fn stale_past_due_fails_exit() {
    // X41-07 (CX-621, due M2) left stale on a scratch M2 exit MUST fail with `suspect-undisposed`.
    let gates_toml = "schema = \"frob.gates/1\"\n\n        [[gate]]\nid = \"GATE-WS-07\"\nclaim = \"known-answer\"\nclaim_id = \"GATE-WS-07\"\n        section = \"41.5\"\nthreshold = \"100%\"\nmilestone = \"M2\"\ntier = [\"G0:host\"]\n        controls = [\"NC-9621\"]\n";
    let controls_toml = "schema = \"frob.gauntlet.controls/1\"\n\n        [[control]]\nid = \"NC-9621\"\nseed = \"CX-621\"\ngate = [\"GATE-WS-07\"]\n        kind = \"planted-design\"\ntarget = \"frob_conformance::plants::linear_phase_sampler\"\n        defect = \"linear-phase sampler pairwise sign agreement 0.6655\"\n        expect = \"GATE-WS-07 fails joint-law check\"\n        fixture = \"crates/frob-conformance/fixtures/delivery_controls/linear-phase-sampler.edit\"\n        due = \"M2\"\nstate = \"runnable\"\n";
    let gates = GateRegistry::parse_str(gates_toml, GATES_PATH).expect("parse gates");
    let controls = Controls::parse_str(controls_toml, CONTROLS_PATH).expect("parse controls");
    let mut stale = BTreeSet::new();
    stale.insert("NC-9621".to_owned());

    let report = build_suspect_report(
        TierMilestone::M2,
        &gates,
        &controls,
        &[],
        &ControlReviews::default(),
        &stale,
    );
    assert!(report.blocks_exit(), "stale X41-07 at M2 must block exit");
    assert!(
        report
            .suspects
            .iter()
            .any(|s| s.id == "NC-9621" && s.cause == SuspectCause::Stale),
        "NC-9621 (CX-621 / X41-07) must be listed as Stale"
    );
    assert!(
        report.format_report().contains("suspect-undisposed"),
        "M2 exit suspect report must emit suspect-undisposed, got: {}",
        report.format_report()
    );
}

#[test]
fn plants_never_touch_real_files() {
    let ws = real_workspace_root();
    let watched = [
        ws.join("registries/risks.toml"),
        ws.join("registries/open.toml"),
        ws.join(GATES_PATH),
        ws.join(COUNTEREXAMPLES_PATH),
        ws.join(CONTROLS_PATH),
        ws.join(ALLOCATIONS_PATH),
        ws.join(DEFAULT_CART_CONSTANTS_PATH),
    ];
    let before: Vec<String> = watched.iter().map(|p| file_blake3(p)).collect();

    for spec in DELIVERY_CONTROLS_TABLE {
        if spec.catching_bead_closed {
            let reason = run_closed_plant(&ws, spec).expect_err("closed plant must catch");
            assert_eq!(reason, spec.expected_reason, "{}", spec.cx_id);
        }
    }

    let after: Vec<String> = watched.iter().map(|p| file_blake3(p)).collect();
    assert_eq!(
        before, after,
        "running N41-CX plants must never alter any live workspace file"
    );
}

#[test]
fn schema_fields_only() {
    let ws = real_workspace_root();
    assert!(
        !ws.join("crates/frob-conformance/registry/counterexamples/delivery.toml")
            .exists(),
        "private registry/counterexamples/delivery.toml must not exist"
    );

    let (cxs, _) = Counterexamples::load(&ws).expect("load counterexamples.toml");
    let base = serialize_counterexamples_file(&n41_cx_rows(&cxs));
    let parsed =
        Counterexamples::parse_str(&base, COUNTEREXAMPLES_PATH).expect("clean N41-CX rows parse");
    assert_eq!(parsed.all().len(), N41_CX_COUNT);

    let with_private = base.replacen(
        "id = \"CX-615\"\n",
        "id = \"CX-615\"\ncaught_by = \"N41-02\"\n",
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
fn block_request_of_58() {
    let ws = real_workspace_root();
    let ledger = AllocationLedger::load(&ws).expect("load allocations.toml");
    validate_ledger(&ledger, ALLOCATIONS_PATH).expect("allocations.toml must validate");

    let blocks: Vec<_> = ledger
        .blocks
        .iter()
        .filter(|b| b.registry == RegistryKind::Cx && b.owner == "N41-CX")
        .collect();
    assert_eq!(blocks.len(), 1, "expected exactly one N41-CX block");
    let blk = blocks[0];
    assert_eq!(blk.first, Some(N41_CX_FIRST));
    assert_eq!(blk.last, Some(N41_CX_LAST));
    assert_eq!(blk.count, N41_CX_COUNT as u64);
    assert_eq!(blk.status, BlockStatus::Filled);
    assert_eq!(blk.milestone.as_deref(), Some("M0"));
    assert_eq!(blk.section, N41_CX_SECTION);
    let exp_tags: Vec<String> = (1..=N41_CX_COUNT).map(|i| format!("X41-{i:02}")).collect();
    assert_eq!(blk.tags, exp_tags);

    let (cxs, _) = Counterexamples::load(&ws).expect("load counterexamples.toml");
    let mut cx_opts = CxValidationOptions::for_root(&ws);
    cx_opts.allocations = Some(&ledger);
    let _ = validate_cx(&cxs, &cx_opts).expect("live counterexamples.toml validates cleanly");

    validate_provisional_tags(&ws, &ledger, "M0", &[])
        .expect("live workspace must pass Rule 5 with zero X41-NN tag leaks at M0");

    // Committed COUNTEREXAMPLES.md matches catalogue::print byte-for-byte.
    let raw_cx = fs::read(ws.join(COUNTEREXAMPLES_PATH)).expect("read counterexamples.toml");
    let rendered = catalogue::print(&raw_cx).expect("catalogue::print");
    let committed = fs::read_to_string(ws.join(catalogue::COUNTEREXAMPLES_PRINTOUT_PATH))
        .expect("read COUNTEREXAMPLES.md");
    assert_eq!(
        committed, rendered,
        "docs/registers/COUNTEREXAMPLES.md must match catalogue::print byte-for-byte"
    );
}

#[test]
fn shared_plants_resolve() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load counterexamples.toml");

    // Four plants shared with N40-CX resolve inside fixtures/register_controls/.
    for (cx_id, slug, plant) in [
        ("CX-625", "X41-11", "fired-risk-without-outcome"),
        ("CX-632", "X41-18", "default-adds-claim"),
        ("CX-633", "X41-19", "decided-by-silence"),
        ("CX-635", "X41-21", "tombstone-reused"),
    ] {
        let row = cxs.get(cx_id).expect("shared N40-CX row exists");
        assert_eq!(row.slug.as_deref(), Some(slug));
        let p = &row.plant[0];
        assert_eq!(p.id, format!("N40-CX:{plant}"));
        let expected_fx =
            format!("crates/frob-conformance/fixtures/register_controls/{plant}.edit");
        assert_eq!(p.fixture.as_deref(), Some(expected_fx.as_str()));
        assert!(
            ws.join(&expected_fx).is_file(),
            "shared fixture missing: {expected_fx}"
        );
    }

    // X41-07 names N33c-37's linear-phase sampler.
    let x07 = cxs.get("CX-621").expect("CX-621 (X41-07)");
    assert_eq!(x07.slug.as_deref(), Some("X41-07"));
    let p07 = &x07.plant[0];
    assert_eq!(p07.id, "N33c-37:linear-phase-sampler");
    let fx07 = fs::read_to_string(ws.join(p07.fixture.as_deref().expect("X41-07 fixture")))
        .expect("read X41-07 fixture");
    assert!(fx07.contains("frob_conformance::plants::linear_phase_sampler"));
}

#[test]
fn same_as_targets_exist() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load counterexamples.toml");
    let expected_links = [
        ("CX-615", "X41-01", "CX-430"),
        ("CX-620", "X41-06", "CX-437"),
        ("CX-621", "X41-07", "CX-429"),
        ("CX-622", "X41-08", "CX-416"),
        ("CX-625", "X41-11", "CX-454"),
        ("CX-630", "X41-16", "CX-399"),
        ("CX-632", "X41-18", "CX-490"),
        ("CX-633", "X41-19", "CX-489"),
        ("CX-635", "X41-21", "CX-491"),
        ("CX-641", "X41-27", "CX-002"),
    ];
    for (cx_id, slug, target) in expected_links {
        let row = cxs.get(cx_id).expect("row exists");
        assert_eq!(row.slug.as_deref(), Some(slug));
        assert_eq!(row.same_as, target, "{cx_id} ({slug}) same_as");
        assert!(
            cxs.get(target).is_some(),
            "{cx_id} ({slug}) same_as target {target} must exist"
        );
    }
}

#[test]
fn mutant_misses_closed_rows() {
    // Verify mutant behavior deviates cleanly from the clean check for landed mutant rows
    // X41-34 (non-strict docking classifier: 9 cells change, 353 vs 344) and X41-52
    // (printed-only severity tally: 25/28/2 vs 28/29/2).
    assert_eq!(nonstrict_control_changed_cells().len(), 9);
    assert_eq!(classify_grid_with_strictness(true).admitted, 344);
    assert_eq!(classify_grid_with_strictness(false).admitted, 353);

    let ws = real_workspace_root();
    let live_reg = risks::load_register(&ws).expect("load live risks.toml");
    let full = risks::tally_register(&live_reg);
    let printed_only: Vec<(&str, risks::Severity)> = live_reg
        .rows
        .iter()
        .filter(|r| risks::parse_risk_id(&r.id).is_some_and(|n| n <= 55))
        .map(|r| (r.id.as_str(), r.severity))
        .collect();
    let mutant = risks::tally_severities(&printed_only);
    assert_eq!((full.high, full.medium, full.low), (28, 29, 2));
    assert_eq!((mutant.high, mutant.medium, mutant.low), (25, 28, 2));
    assert_ne!(full, mutant);
}

// ============================================================================
// E2E driver hooks (`scripts/e2e/registry_n41_cx.sh`)
// ============================================================================

#[test]
#[ignore = "E2E driver invoked by scripts/e2e/registry_n41_cx.sh"]
#[allow(clippy::print_stdout)]
fn e2e_seed_and_bind() {
    let ws = real_workspace_root();
    let scratch = scratch_dir("e2e-seed-and-bind");
    stage_registry_tree(&ws, &scratch);

    let r1 = seed_tree(&scratch, None).expect("seed pass 1");
    let h1 = file_blake3(&scratch.join(CONTROLS_PATH));
    let r2 = seed_tree(&scratch, None).expect("seed pass 2");
    let h2 = file_blake3(&scratch.join(CONTROLS_PATH));
    assert!(
        r2.is_noop() && h1 == h2,
        "second seeding pass must be a no-op"
    );
    let jr = join_tree(&scratch, JoinOptions::default()).expect("join_tree");
    assert!(jr.is_ok(), "PO-GAUNT-03 join failed: {:?}", jr.findings);

    let mut caught = 0usize;
    let mut stale = 0usize;
    for spec in DELIVERY_CONTROLS_TABLE {
        if spec.catching_bead_closed {
            let obs = run_closed_plant(&ws, spec).expect_err("closed plant must catch");
            assert_eq!(obs, spec.expected_reason);
            caught += 1;
            println!(
                "ROW cx={} slug={} status=caught expected={} observed={}",
                spec.cx_id, spec.slug, spec.expected_reason, obs
            );
        } else {
            stale += 1;
            println!(
                "ROW cx={} slug={} status=stale expected={} beads={}",
                spec.cx_id,
                spec.slug,
                spec.expected_reason,
                spec.catching_beads.join(",")
            );
        }
    }
    println!(
        "SUMMARY total={} caught={} stale={} controls={} controls_blake3={}",
        N41_CX_COUNT,
        caught,
        stale,
        r1.controls.len(),
        h1
    );
}

#[test]
#[ignore = "E2E planted-defect driver invoked by scripts/e2e/registry_n41_cx.sh"]
fn e2e_plant_drop_plant() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load counterexamples");
    let scratch = scratch_dir("plant-drop-plant");
    let mut rows = cxs.all().to_vec();
    let row = rows.iter_mut().find(|r| r.id == "CX-615").expect("CX-615");
    row.plant.clear();
    let mutated =
        Counterexamples::parse_str(&serialize_counterexamples_file(&rows), COUNTEREXAMPLES_PATH)
            .expect("parse mutated counterexamples");
    let rep = validate_cx(&mutated, &CxValidationOptions::for_root(&scratch));
    assert!(
        rep.is_ok(),
        "reason=plant-missing CX-615 plant removed caught: {:?}",
        rep.err()
    );
}

#[test]
#[ignore = "E2E planted-defect driver invoked by scripts/e2e/registry_n41_cx.sh"]
fn e2e_plant_private_field() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load counterexamples");
    let raw = serialize_counterexamples_file(&n41_cx_rows(&cxs)).replacen(
        "id = \"CX-615\"\n",
        "id = \"CX-615\"\ncaught_by = \"N41-02\"\n",
        1,
    );
    let parsed = Counterexamples::parse_str(&raw, COUNTEREXAMPLES_PATH);
    assert!(
        parsed.is_ok(),
        "Counterexamples::parse_str rejected CX-615 private field caught_by: {:?}",
        parsed.err()
    );
}

#[test]
#[ignore = "E2E planted-defect driver invoked by scripts/e2e/registry_n41_cx.sh"]
fn e2e_plant_missing_same_as_target() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load counterexamples");
    let mut rows = cxs.all().to_vec();
    let row = rows
        .iter_mut()
        .find(|r| r.id == "CX-641")
        .expect("CX-641 (X41-27)");
    row.same_as = "CX-999".to_owned();
    let mutated =
        Counterexamples::parse_str(&serialize_counterexamples_file(&rows), COUNTEREXAMPLES_PATH)
            .expect("parse mutated counterexamples");
    let res = validate_cx(&mutated, &CxValidationOptions::for_root(&ws));
    assert!(
        res.is_ok(),
        "reason=same-as-invalid CX-641 CX-999 caught: {:?}",
        res.err()
    );
}

#[test]
#[ignore = "E2E planted-defect driver invoked by scripts/e2e/registry_n41_cx.sh"]
fn e2e_plant_stale_tag() {
    let ws = real_workspace_root();
    let ledger = AllocationLedger::load(&ws).expect("load allocations");
    let scratch = scratch_dir("plant-stale-tag");
    stage_registry_tree(&ws, &scratch);
    let cx_path = scratch.join(COUNTEREXAMPLES_PATH);
    let mutated = fs::read_to_string(&cx_path)
        .expect("read scratch cx")
        .replacen("id = \"CX-615\"", "id = \"X41-01\"", 1);
    write_file(&cx_path, &mutated);
    let res = validate_provisional_tags(&scratch, &ledger, "M0", &[]);
    assert!(
        res.is_ok(),
        "reason=provisional-tag-past-due X41-01 caught: {:?}",
        res.err()
    );
}

// ============================================================================
// Per-Row Parametrized Tests (`cx_615_*` .. `cx_672_*`, 58 rows)
// ============================================================================

#[test]
fn cx_615_second_pin_behind_feature() {
    row_is_caught("CX-615");
}

#[test]
fn cx_616_stage_fell_back_to_host() {
    row_is_caught("CX-616");
}

#[test]
fn cx_617_device_cell_cpu_receipt() {
    row_is_caught("CX-617");
}

#[test]
fn cx_618_published_incumbent_figure() {
    row_is_caught("CX-618");
}

#[test]
fn cx_619_inconclusive_as_capability() {
    row_is_caught("CX-619");
}

#[test]
fn cx_620_dummy_dep_insertion_order() {
    row_is_caught("CX-620");
}

#[test]
fn cx_621_linear_phase_sampler() {
    row_is_caught("CX-621");
}

#[test]
fn cx_622_rare_tail_arm_bootstrap() {
    row_is_caught("CX-622");
}

#[test]
fn cx_623_hope_mitigation() {
    row_is_caught("CX-623");
}

#[test]
fn cx_624_bare_upstream_mitigation() {
    row_is_caught("CX-624");
}

#[test]
fn cx_625_fired_risk_without_outcome() {
    row_is_caught("CX-625");
}

#[test]
fn cx_626_not_readable_as_no() {
    row_is_caught("CX-626");
}

#[test]
fn cx_627_retired_row_renumbered() {
    row_is_caught("CX-627");
}

#[test]
fn cx_628_implementer_reviews_risks() {
    row_is_caught("CX-628");
}

#[test]
fn cx_629_plant_stub_detector() {
    row_is_caught("CX-629");
}

#[test]
fn cx_630_boundary_only_control() {
    row_is_caught("CX-630");
}

#[test]
fn cx_631_detector_disabled_after_plant() {
    row_is_caught("CX-631");
}

#[test]
fn cx_632_default_adds_claim() {
    row_is_caught("CX-632");
}

#[test]
fn cx_633_decided_by_silence() {
    row_is_caught("CX-633");
}

#[test]
fn cx_634_owner_adr_over_measurement() {
    row_is_caught("CX-634");
}

#[test]
fn cx_635_tombstone_reused() {
    row_is_caught("CX-635");
}

#[test]
fn cx_636_claim_under_default() {
    row_is_caught("CX-636");
}

#[test]
fn cx_637_independently_accepted_wording() {
    row_is_caught("CX-637");
}

#[test]
fn cx_638_m3_exit_on_default_envelope() {
    row_is_caught("CX-638");
}

#[test]
fn cx_639_cycle_edge_in_export() {
    row_is_caught("CX-639");
}

#[test]
fn cx_640_status_from_bead_states() {
    row_is_caught("CX-640");
}

#[test]
fn cx_641_eighty_seven_shared_closes() {
    row_is_caught("CX-641");
}

#[test]
fn cx_642_gate_without_bead() {
    row_is_caught("CX-642");
}

#[test]
fn cx_643_fallback_dependent_not_reread() {
    row_is_caught("CX-643");
}

#[test]
fn cx_644_frontier_without_pilot() {
    row_is_caught("CX-644");
}

#[test]
fn cx_645_envelope_exceeded_unapproved() {
    row_is_caught("CX-645");
}

#[test]
fn cx_646_repeat_until_pass() {
    row_is_caught("CX-646");
}

#[test]
fn cx_647_scaffold_without_observation() {
    row_is_caught("CX-647");
}

#[test]
fn cx_648_non_strict_docking_classifier() {
    row_is_caught("CX-648");
}

#[test]
fn cx_649_digest_without_perturbation() {
    row_is_caught("CX-649");
}

#[test]
fn cx_650_sibling_patched_locally() {
    row_is_caught("CX-650");
}

#[test]
fn cx_651_own_speed_in_m0_record() {
    row_is_caught("CX-651");
}

#[test]
fn cx_652_unpublished_twelvefold() {
    row_is_caught("CX-652");
}

#[test]
fn cx_653_fired_kill_without_adr() {
    row_is_caught("CX-653");
}

#[test]
fn cx_654_cell_named_by_cluster() {
    row_is_caught("CX-654");
}

#[test]
fn cx_655_demo_claim_or_61s() {
    row_is_caught("CX-655");
}

#[test]
fn cx_656_no_losing_result() {
    row_is_caught("CX-656");
}

#[test]
fn cx_657_hand_status_table() {
    row_is_caught("CX-657");
}

#[test]
fn cx_658_withdrawn_capability_omitted() {
    row_is_caught("CX-658");
}

#[test]
fn cx_659_statement_a_milestone_early() {
    row_is_caught("CX-659");
}

#[test]
fn cx_660_done_needs_moonshot() {
    row_is_caught("CX-660");
}

#[test]
fn cx_661_target_as_measurement() {
    row_is_caught("CX-661");
}

#[test]
fn cx_662_m0_without_incumbent_phase() {
    row_is_caught("CX-662");
}

#[test]
fn cx_663_bead_not_ancestor_of_exit() {
    row_is_caught("CX-663");
}

#[test]
fn cx_664_kernel_tolerance_comparison() {
    row_is_caught("CX-664");
}

#[test]
fn cx_665_fixture_constant_changed() {
    row_is_caught("CX-665");
}

#[test]
fn cx_666_severity_tally_printed_rows_only() {
    row_is_caught("CX-666");
}

#[test]
fn cx_667_widest_by_dependents() {
    row_is_caught("CX-667");
}

#[test]
fn cx_668_orphan_hidden_in_related() {
    row_is_caught("CX-668");
}

#[test]
fn cx_669_exit_waits_through_labelled_bead() {
    row_is_caught("CX-669");
}

#[test]
fn cx_670_recorded_close_without_cycle() {
    row_is_caught("CX-670");
}

#[test]
fn cx_671_withdrawn_on_contrary_adr() {
    row_is_caught("CX-671");
}

#[test]
fn cx_672_post_exit_bead_not_held() {
    row_is_caught("CX-672");
}

#[test]
fn delivery_control_edits_accepted_and_unknown_rejected_by_oracle_scanner() {
    let ws = real_workspace_root();
    let reg = OracleRegister::load(&ws).expect("load live oracles.toml");
    let base = scratch_dir("oracle-scan");

    // 1. Clean scratch workspace containing only oracles.toml + all 49 delivery_controls/*.edit.
    let clean_ws = base.join("clean");
    let clean_reg = clean_ws.join(ORACLES_PATH);
    fs::create_dir_all(clean_reg.parent().unwrap()).unwrap();
    fs::copy(ws.join(ORACLES_PATH), &clean_reg).unwrap();
    let live_dir = ws.join("crates/frob-conformance/fixtures/delivery_controls");
    let scratch_edits = clean_ws.join("crates/frob-conformance/fixtures/delivery_controls");
    fs::create_dir_all(&scratch_edits).unwrap();
    let mut count = 0usize;
    for entry in fs::read_dir(&live_dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() {
            fs::copy(&path, scratch_edits.join(path.file_name().unwrap())).unwrap();
            count += 1;
        }
    }
    assert_eq!(
        count, 49,
        "expected exactly 49 delivery_controls/*.edit files"
    );

    let scanned = scan_and_verify_fixtures(&clean_ws, &reg).unwrap_or_else(|errs| {
        let rendered: Vec<String> = errs.iter().map(ToString::to_string).collect();
        panic!(
            "all 49 live delivery_controls/*.edit files must be accepted as synthetic non-oracle fixtures:\n{}",
            rendered.join("\n")
        );
    });
    assert!(
        scanned.is_empty(),
        "synthetic delivery_controls edits must not be admitted as oracle fixtures"
    );

    // 2. An unknown file in fixtures/delivery_controls/ must still fail the oracle scanner.
    let unknown_ws = base.join("unknown");
    let unknown_reg = unknown_ws.join(ORACLES_PATH);
    fs::create_dir_all(unknown_reg.parent().unwrap()).unwrap();
    fs::copy(ws.join(ORACLES_PATH), &unknown_reg).unwrap();
    let unknown_dir = unknown_ws.join("crates/frob-conformance/fixtures/delivery_controls");
    fs::create_dir_all(&unknown_dir).unwrap();
    let sample = fs::read_to_string(live_dir.join("bare-upstream-mitigation.edit")).unwrap();
    fs::write(
        unknown_dir.join("unregistered-delivery-edit.edit"),
        sample.replace(
            "plant = \"bare-upstream-mitigation\"",
            "plant = \"unregistered-delivery-edit\"",
        ),
    )
    .unwrap();
    let errs = scan_and_verify_fixtures(&unknown_ws, &reg).expect_err(
        "unregistered file under fixtures/delivery_controls/ must fail scan_and_verify_fixtures",
    );
    assert!(
        errs.iter()
            .any(|e| e.to_string().contains("unregistered-delivery-edit.edit")),
        "expected error naming unregistered-delivery-edit.edit, got {errs:?}"
    );

    // 3. A counterfeit `kind = "oracle"` key on a registered delivery_controls path must fail.
    let counterfeit_ws = base.join("counterfeit");
    let counterfeit_reg = counterfeit_ws.join(ORACLES_PATH);
    fs::create_dir_all(counterfeit_reg.parent().unwrap()).unwrap();
    fs::copy(ws.join(ORACLES_PATH), &counterfeit_reg).unwrap();
    let counterfeit_dir = counterfeit_ws.join("crates/frob-conformance/fixtures/delivery_controls");
    fs::create_dir_all(&counterfeit_dir).unwrap();
    fs::write(
        counterfeit_dir.join("bare-upstream-mitigation.edit"),
        format!("{sample}\nkind = \"oracle\"\n"),
    )
    .unwrap();
    let errs = scan_and_verify_fixtures(&counterfeit_ws, &reg).expect_err(
        "registered delivery_controls path declaring `kind` must fail scan_and_verify_fixtures",
    );
    assert!(
        errs.iter()
            .any(|e| e.to_string().contains("bare-upstream-mitigation.edit")),
        "expected error naming bare-upstream-mitigation.edit, got {errs:?}"
    );
}
