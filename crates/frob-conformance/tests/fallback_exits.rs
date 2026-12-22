#![deny(unsafe_code)]

//! Fallback exit registry and twenty-row rehearsal suite (`N40-32`, `GATE-GAUNT-10`, §43.12).
//!
//! Proves mechanically over the live `registries/gates.toml`, `registries/milestones.toml`,
//! `crates/frob-conformance/registry/bets.toml`, `controls.toml`, and `pilots.toml` that:
//! - all twenty `[[fallback_exit]]` rows load cleanly and equal the authoritative table;
//! - every one of the twenty rows exits `exit-ready` with its decision/variant recorded
//!   (naming the fallback and listing its lost capability in `capabilities removed`) and
//!   returns `not-ready` without the decision/variant (Step 4 & Step 5);
//! - both milestone fallback chains (all M2 fallbacks -> M3; all M4 fallbacks -> M7) exit;
//! - the all-defaults posture exits M0..=M5 and M7 with all seven printed limits recorded;
//! - every one of the 37 base bets has a route to exit (with pre-M1 `pending: N40-24`..`N40-28`
//!   checked separately from M1-exit strict enforcement);
//! - `m1_schedule_gate_is_the_exception` (`BET-12` / `GATE-PROG-SCHEDULE`) stops M1 by design;
//! - planted negative controls `RC-49` (`device-only-gate-in-m2`), `RC-50`
//!   (`fallback-exit-without-decision`), and `RC-13` (`kill-decision-without-receipt`) are caught.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use frob_conformance::bets::{BASE_BET_COUNT, BETS_REGISTRY_PATH, BetRegister};
use frob_conformance::exit::{
    ALL_DEFAULTS_LIMITS, ALL_DEFAULTS_MILESTONES, BetCoverageStatus, EXPECTED_FALLBACK_EXIT_COUNT,
    EXPECTED_REHEARSAL_COUNT, ExitVerdict, FallbackRowId, REASON_DEVICE_ONLY_GATE_IN_M2,
    REASON_FALLBACK_EXIT_WITHOUT_DECISION, REASON_KILL_DECISION_WITHOUT_RECEIPT, RehearsalOutcome,
    check_bet_coverage, is_cpu_tier_token, is_device_only_gate, is_device_tier_token,
    plant_device_only_gate_in_m2, rehearsal_summary_json, rehearse_all_defaults,
    rehearse_chain_m2_then_m3, rehearse_chain_m4_then_m7, rehearse_m1_schedule_gate_exception,
    rehearse_row, rehearse_row_without_receipt, render_json, render_markdown,
    strip_m1_ledger_groups, validate_exit_report_json, validate_fallback_exit_table,
};
use frob_conformance::gates_v0::{GATES_PATH, GateRegistry};
use frob_conformance::pilots::{PILOTS_PATH, PilotRegister, load_register as load_pilots};
use frob_conformance::register::milestones::{MILESTONES_PATH, MilestoneRegistry};
use frob_conformance::register::print::parse_gates_toml;
use frob_conformance::register::row::BaseDocument;
use frob_conformance::register::validate::{Register, parse_register_bytes};
use frob_core::testkit::registry::Controls;

struct LiveFixture {
    root: PathBuf,
    register: Register,
    bets: BetRegister,
    milestones: MilestoneRegistry,
    controls: Controls,
    pilots: PilotRegister,
}

fn workspace_root() -> PathBuf {
    for var in ["FROB_FALLBACK_ROOT", "FROB_CONFORMANCE_ROOT"] {
        if let Some(ov) = env::var_os(var)
            && !ov.is_empty()
        {
            return PathBuf::from(ov);
        }
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("resolve workspace root")
}

fn load_live() -> LiveFixture {
    let root = workspace_root();
    let gates_bytes = fs::read(root.join(GATES_PATH)).expect("read registries/gates.toml");
    let register =
        parse_register_bytes(&gates_bytes, GATES_PATH).expect("parse registries/gates.toml");
    let bets = BetRegister::from_path(&root.join(BETS_REGISTRY_PATH)).expect("load bets.toml");
    let milestones =
        MilestoneRegistry::load(&root.join(MILESTONES_PATH)).expect("load milestones.toml");
    let (controls, _) = Controls::load(&root).expect("load controls.toml");
    let pilots = if root.join(PILOTS_PATH).is_file() {
        load_pilots(&root).expect("load pilots.toml")
    } else {
        PilotRegister::default()
    };
    LiveFixture {
        root,
        register,
        bets,
        milestones,
        controls,
        pilots,
    }
}

fn assert_row_rehearsal_passes(row_id: FallbackRowId) -> RehearsalOutcome {
    let live = load_live();
    let outcome = rehearse_row(
        row_id,
        &live.register,
        &live.bets,
        Some(&live.milestones),
        &live.controls,
        Some(&live.pilots),
        Some(&live.root),
    )
    .expect("rehearse_row must succeed");

    // Step 4: WITH decision/variant -> `exit-ready`, naming fallback and listing `r.lost`
    // in the exit record's `capabilities removed` section.
    assert_eq!(
        outcome.with_decision.verdict,
        ExitVerdict::ExitReady,
        "{} Step 4 expected exit-ready, got blocking: {:?}",
        row_id.slug(),
        outcome.with_decision.blocking
    );
    assert!(
        outcome.with_decision.capabilities_removed.iter().any(|c| {
            c.fallback.contains(&outcome.row.exit_with) && c.lost.contains(&outcome.row.lost)
        }),
        "{} Step 4 capabilities_removed missing fallback `{}` / lost `{}`: {:?}",
        row_id.slug(),
        outcome.row.exit_with,
        outcome.row.lost,
        outcome.with_decision.capabilities_removed
    );

    let md = render_markdown(&outcome.with_decision);
    assert!(
        md.contains("## Capabilities Removed"),
        "{} Markdown report must contain `## Capabilities Removed`",
        row_id.slug()
    );
    assert!(
        md.contains(&outcome.row.exit_with),
        "{} Markdown report must name fallback `{}`",
        row_id.slug(),
        outcome.row.exit_with
    );
    assert!(
        md.contains(&outcome.row.lost),
        "{} Markdown report must list lost capability `{}`",
        row_id.slug(),
        outcome.row.lost
    );

    let js = render_json(&outcome.with_decision);
    validate_exit_report_json(&js).expect("rehearsal JSON report must satisfy frob.exitreport/1");
    assert!(
        js.contains("\"capabilities_removed\""),
        "{} JSON report must serialize capabilities_removed",
        row_id.slug()
    );

    // Step 5 (negative control): same failure WITHOUT recording decision or variant -> `not-ready`.
    assert_eq!(
        outcome.without_decision.verdict,
        ExitVerdict::NotReady,
        "{} Step 5 control expected not-ready without decision/variant, got exit-ready",
        row_id.slug()
    );
    assert!(
        !outcome.without_decision.blocking.is_empty(),
        "{} Step 5 control must list at least one blocking item",
        row_id.slug()
    );
    assert!(
        outcome.passed(),
        "{} RehearsalOutcome::passed() must be true",
        row_id.slug()
    );

    outcome
}

// ---------------------------------------------------------------------------
// Structural table validation & all-parser compatibility (AC1)
// ---------------------------------------------------------------------------

#[test]
fn twenty_rows_load_and_round_trip() {
    let live = load_live();
    assert_eq!(
        live.register.fallback_exits.len(),
        EXPECTED_FALLBACK_EXIT_COUNT,
        "registries/gates.toml must carry exactly 20 [[fallback_exit]] rows"
    );
    validate_fallback_exit_table(&live.register)
        .expect("committed [[fallback_exit]] rows must equal N40-32 §1 table");

    // Round-trip through `Register::print_toml()` -> `parse_register_bytes()` preserves all 20 rows.
    let printed = live.register.print_toml();
    let reparsed = parse_register_bytes(printed.as_bytes(), "roundtrip-gates.toml")
        .expect("round-tripped gates.toml with [[fallback_exit]] must re-parse cleanly");
    assert_eq!(
        reparsed.fallback_exits, live.register.fallback_exits,
        "print_toml must preserve all 20 [[fallback_exit]] rows verbatim"
    );

    // Confirm every other strict parser of `registries/gates.toml` accepts `[[fallback_exit]]`.
    let raw = fs::read(live.root.join(GATES_PATH)).expect("read raw gates.toml");
    let _ = GateRegistry::parse_bytes(&raw, GATES_PATH)
        .expect("gates_v0::GateRegistry must accept [[fallback_exit]]");
    let _ = BaseDocument::parse_bytes(&raw, GATES_PATH)
        .expect("register::row::BaseDocument must accept [[fallback_exit]]");
    let _ = parse_gates_toml(&raw)
        .expect("register::print::parse_gates_toml must accept [[fallback_exit]]");
}

#[test]
fn dropping_referenced_kill_gate_fails_table_validation() {
    let mut live = load_live();
    let before = live.register.gates.len();
    live.register.gates.retain(|g| g.id != "KILL-FSIM");
    assert_eq!(
        live.register.gates.len(),
        before - 1,
        "KILL-FSIM must exist in live register"
    );
    let errs = validate_fallback_exit_table(&live.register)
        .expect_err("dropping referenced KILL-FSIM must fail validate_fallback_exit_table");
    assert!(
        errs.iter().any(|e| e.contains("KILL-FSIM")),
        "expected missing KILL-FSIM diagnostic, got {errs:?}"
    );
}

// ---------------------------------------------------------------------------
// Twenty required per-row rehearsal tests (N40-32 Test plan)
// ---------------------------------------------------------------------------

#[test]
fn m0_bet04_worker() {
    let o = assert_row_rehearsal_passes(FallbackRowId::M0Bet04Worker);
    assert!(o.pending_groups.is_empty());
}

#[test]
fn m0_mcp_socket_then_cli() {
    let o = assert_row_rehearsal_passes(FallbackRowId::M0McpSocketThenCli);
    assert!(o.pending_groups.is_empty());
}

#[test]
fn m1_foundation_fails() {
    let _ = assert_row_rehearsal_passes(FallbackRowId::M1FoundationFails);
}

#[test]
fn m1_bet19_conventional_program() {
    let _ = assert_row_rehearsal_passes(FallbackRowId::M1Bet19ConventionalProgram);
}

#[test]
fn m2_no_gpu() {
    let o = assert_row_rehearsal_passes(FallbackRowId::M2NoGpu);
    assert!(
        !o.with_decision.variants_excluded.is_empty(),
        "m2_no_gpu must record variant-excluded device gates"
    );
    assert!(o.device_only_m2_blockers.is_empty());
    // The queue throughput gate has only device tiers. In contrast, the
    // dynamics comparison still has two referee tiers to exercise on CPU.
    for (id, device_only) in [("GATE-KIN-08", true), ("GATE-KIN-11", false)] {
        assert_eq!(
            o.with_decision
                .variants_excluded
                .iter()
                .any(|entry| entry.gate_id == id),
            device_only,
            "{id} variant exclusion"
        );
        assert_eq!(
            o.without_decision
                .blocking
                .iter()
                .any(|entry| entry.gate_id == id),
            device_only,
            "{id} without the variant"
        );
    }
}

#[test]
fn qualified_cpu_sites_keep_mixed_m2_gates_in_the_rehearsal() {
    let live = load_live();
    let mut gate = live
        .register
        .get("GATE-KIN-08")
        .expect("queue gate")
        .clone();
    assert!(is_device_only_gate(&gate));
    assert!(!is_device_only_gate(
        live.register.get("GATE-KIN-11").expect("dynamics gate")
    ));
    for site in ["host", "referee", "strict", "batch-cpu", "lockstep"] {
        assert!(is_cpu_tier_token(site));
        gate.tier.push(format!("G2:{site}"));
        assert!(!is_device_only_gate(&gate), "{site}");
        gate.tier.pop();
    }
    for site in ["G2:hosted", "G2:referee-extra", "G2:cuda", "G5:metal"] {
        assert!(!is_cpu_tier_token(site), "{site}");
    }
    for site in ["cuda", "G5:metal", "G2:@CUDA", "GPU"] {
        assert!(is_device_tier_token(site), "{site}");
    }
    assert!(!is_device_tier_token("G2:metallic"));
}

#[test]
fn m2_bet18_templates() {
    let o = assert_row_rehearsal_passes(FallbackRowId::M2Bet18Templates);
    assert!(
        o.pending_groups.is_empty(),
        "live register already carries N40-24 rows; pending must be empty"
    );
}

#[test]
fn m2_bet09_metal() {
    let _ = assert_row_rehearsal_passes(FallbackRowId::M2Bet09Metal);
}

#[test]
fn m2_bet34_strict_adjudicator() {
    let _ = assert_row_rehearsal_passes(FallbackRowId::M2Bet34StrictAdjudicator);
}

#[test]
fn m3_bet06_baselines() {
    let _ = assert_row_rehearsal_passes(FallbackRowId::M3Bet06Baselines);
}

#[test]
fn m3_bet21_fixed_n() {
    let _ = assert_row_rehearsal_passes(FallbackRowId::M3Bet21FixedN);
}

#[test]
fn m3_bet22_23_search_attribution() {
    let _ = assert_row_rehearsal_passes(FallbackRowId::M3Bet2223SearchAttribution);
}

#[test]
fn m3_no_neutral_party() {
    let _ = assert_row_rehearsal_passes(FallbackRowId::M3NoNeutralParty);
}

#[test]
fn m4_no_family_policy() {
    let _ = assert_row_rehearsal_passes(FallbackRowId::M4NoFamilyPolicy);
}

#[test]
fn m4_bet17_low_rank() {
    let _ = assert_row_rehearsal_passes(FallbackRowId::M4Bet17LowRank);
}

#[test]
fn m4_bet20_regions() {
    let _ = assert_row_rehearsal_passes(FallbackRowId::M4Bet20Regions);
}

#[test]
fn m5_bet11_certificates() {
    let _ = assert_row_rehearsal_passes(FallbackRowId::M5Bet11Certificates);
}

#[test]
fn m5_bet28_no_data() {
    let o = assert_row_rehearsal_passes(FallbackRowId::M5Bet28NoData);
    assert!(
        o.with_decision
            .unscheduled
            .iter()
            .any(|u| u.gate_id == "GATE-GROUND-10" && u.printed_status == "no-claim"),
        "m5_bet28_no_data must report GATE-GROUND-10 as `no-claim`"
    );
}

#[test]
fn m5_bet29_structure() {
    let _ = assert_row_rehearsal_passes(FallbackRowId::M5Bet29Structure);
}

#[test]
fn m7_bet13_under_ten() {
    let _ = assert_row_rehearsal_passes(FallbackRowId::M7Bet13UnderTen);
}

#[test]
fn m7_bet14_tie() {
    let _ = assert_row_rehearsal_passes(FallbackRowId::M7Bet14Tie);
}

// ---------------------------------------------------------------------------
// All-defaults rehearsal, bet coverage, synthetic kill row, schedule exception
// ---------------------------------------------------------------------------

#[test]
fn all_defaults_exit() {
    let live = load_live();
    let report = rehearse_all_defaults(
        &live.register,
        &live.bets,
        Some(&live.milestones),
        &live.controls,
        Some(&live.pilots),
        Some(&live.root),
    )
    .expect("rehearse_all_defaults must succeed");

    assert_eq!(report.reports.len(), ALL_DEFAULTS_MILESTONES.len());
    for &ms in ALL_DEFAULTS_MILESTONES {
        let r = report
            .reports
            .get(ms)
            .unwrap_or_else(|| panic!("missing all-defaults report for {ms}"));
        assert_eq!(
            r.verdict,
            ExitVerdict::ExitReady,
            "all-defaults exit for {ms} blocked by {:?}",
            r.blocking
        );
        let md = render_markdown(r);
        assert!(
            md.contains("## Capabilities Removed"),
            "all-defaults {ms} Markdown must print limits section"
        );
        for &(_, _, limit_text) in ALL_DEFAULTS_LIMITS {
            assert!(
                md.contains(limit_text),
                "all-defaults {ms} report missing printed limit `{limit_text}`"
            );
        }
        let js = render_json(r);
        validate_exit_report_json(&js).expect("all-defaults JSON valid");
    }
    assert!(report.all_exit_ready());
}

#[test]
fn every_bet_has_a_route() {
    let live = load_live();

    // Full ledger (M1 exit reference): all 37 base bets covered (with BET-12 as the schedule exception).
    let cov = check_bet_coverage(
        &live.register,
        &live.bets,
        "M1",
        Some(&live.milestones),
        &live.controls,
        Some(&live.pilots),
    );
    assert_eq!(cov.total_bets_checked, BASE_BET_COUNT);
    assert!(
        cov.failures().is_empty(),
        "every_bet_has_a_route unexpected failures on full ledger: {:?}",
        cov.failures()
    );
    assert!(
        cov.pending().is_empty(),
        "every_bet_has_a_route unexpected pending entries on full ledger: {:?}",
        cov.pending()
    );
    assert!(cov.all_covered());
    assert!(matches!(
        cov.entries.get("BET-12"),
        Some(BetCoverageStatus::ScheduleException { .. })
    ));

    // Negative control: removing one M1 ledger group while M1 is the reference MUST fail.
    let stripped = strip_m1_ledger_groups(&live.register);
    let cov_m1_missing = check_bet_coverage(
        &stripped,
        &live.bets,
        "M1",
        Some(&live.milestones),
        &live.controls,
        Some(&live.pilots),
    );
    assert!(
        !cov_m1_missing.failures().is_empty(),
        "missing M1 ledger groups must fail once M1 exit is the reference"
    );
    assert!(
        cov_m1_missing
            .entries
            .get("BET-02")
            .is_some_and(BetCoverageStatus::is_failure),
        "BET-02 must fail when N40-24 is absent at M1 exit"
    );
}

#[test]
fn coverage_pending_before_m1() {
    let live = load_live();
    let m0_only = strip_m1_ledger_groups(&live.register);

    // At M0 reference with only M0 groups (`N40-23`, `N40-27`) present:
    // - BET-04 is covered (KILL-FSIM is in N40-23);
    // - BET-02 and BET-18 (whose kill gates are in N40-24) are `pending: N40-24`, NOT failures!
    let cov_m0 = check_bet_coverage(
        &m0_only,
        &live.bets,
        "M0",
        Some(&live.milestones),
        &live.controls,
        Some(&live.pilots),
    );
    assert_eq!(cov_m0.total_bets_checked, BASE_BET_COUNT);
    assert!(
        cov_m0.failures().is_empty(),
        "pre-M1 coverage with M0 groups present must have 0 failures, got: {:?}",
        cov_m0.failures()
    );
    assert!(matches!(
        cov_m0.entries.get("BET-04"),
        Some(BetCoverageStatus::Covered { .. })
    ));
    assert_eq!(
        cov_m0
            .entries
            .get("BET-02")
            .and_then(BetCoverageStatus::pending_bead),
        Some("N40-24"),
        "BET-02 must report pending: N40-24 at M0 when only M0 groups are present"
    );
    assert_eq!(
        cov_m0
            .entries
            .get("BET-18")
            .and_then(BetCoverageStatus::pending_bead),
        Some("N40-24"),
        "BET-18 must report pending: N40-24 at M0 when only M0 groups are present"
    );

    // Same stripped register with M1 exit as reference MUST fail BET-02 and BET-18!
    let cov_m1 = check_bet_coverage(
        &m0_only,
        &live.bets,
        "M1",
        Some(&live.milestones),
        &live.controls,
        Some(&live.pilots),
    );
    assert!(
        cov_m1
            .entries
            .get("BET-02")
            .is_some_and(BetCoverageStatus::is_failure),
        "BET-02 must fail once M1 exit is the reference"
    );
    assert!(
        cov_m1
            .entries
            .get("BET-18")
            .is_some_and(BetCoverageStatus::is_failure),
        "BET-18 must fail once M1 exit is the reference"
    );
}

#[test]
fn rehearsal_on_synthetic_kill_row() {
    let live = load_live();

    // 1. With only M0 ledger groups present: `m2_bet18_templates` synthesizes KILL-PHYLUM and
    //    KILL-BUCKET from BET-18, returns `exit-ready`, and reports `pending: N40-24`.
    let m0_only = strip_m1_ledger_groups(&live.register);
    let syn_out = rehearse_row(
        FallbackRowId::M2Bet18Templates,
        &m0_only,
        &live.bets,
        Some(&live.milestones),
        &live.controls,
        Some(&live.pilots),
        Some(&live.root),
    )
    .expect("rehearsal on synthetic kill row must succeed");
    assert_eq!(syn_out.with_decision.verdict, ExitVerdict::ExitReady);
    assert_eq!(syn_out.without_decision.verdict, ExitVerdict::NotReady);
    assert_eq!(syn_out.pending_labels(), vec!["pending: N40-24".to_owned()]);

    // 2. With N40-24's committed rows entered (live register): reads directly from them and is
    //    no longer `pending`.
    let live_out = rehearse_row(
        FallbackRowId::M2Bet18Templates,
        &live.register,
        &live.bets,
        Some(&live.milestones),
        &live.controls,
        Some(&live.pilots),
        Some(&live.root),
    )
    .expect("rehearsal on committed N40-24 rows must succeed");
    assert_eq!(live_out.with_decision.verdict, ExitVerdict::ExitReady);
    assert_eq!(live_out.without_decision.verdict, ExitVerdict::NotReady);
    assert!(
        live_out.pending_labels().is_empty(),
        "once N40-24 rows are entered, pending must be empty, got: {:?}",
        live_out.pending_labels()
    );
}

#[test]
fn m1_schedule_gate_is_the_exception() {
    let live = load_live();
    let rep = rehearse_m1_schedule_gate_exception(
        &live.register,
        Some(&live.milestones),
        &live.controls,
        Some(&live.pilots),
    )
    .expect("m1 schedule gate rehearsal must execute");

    assert_eq!(
        rep.verdict,
        ExitVerdict::NotReady,
        "a `not met` schedule gate (BET-12 / GATE-PROG-SCHEDULE) must make M1 not-ready by design"
    );
    assert!(
        rep.blocking
            .iter()
            .any(|b| b.gate_id == "GATE-PROG-SCHEDULE"),
        "blocking list must name GATE-PROG-SCHEDULE, got: {:?}",
        rep.blocking
    );
}

// ---------------------------------------------------------------------------
// Two milestone fallback chains & three negative controls (RC-49, RC-50, RC-13)
// ---------------------------------------------------------------------------

#[test]
fn milestone_chains_m2_to_m3_and_m4_to_m7() {
    let live = load_live();

    let c1 = rehearse_chain_m2_then_m3(
        &live.register,
        &live.bets,
        Some(&live.milestones),
        &live.controls,
        Some(&live.pilots),
        Some(&live.root),
    )
    .expect("chain M2 -> M3 must execute");
    assert!(
        c1.passed(),
        "Chain 1 (all M2 fallbacks -> M3) failed: M2={:?} M3={:?}",
        c1.first_report.blocking,
        c1.second_report.blocking
    );
    assert!(
        !c1.second_report.capabilities_removed.is_empty(),
        "M3 exit report must carry forward M2 lost capabilities"
    );

    let c2 = rehearse_chain_m4_then_m7(
        &live.register,
        &live.bets,
        Some(&live.milestones),
        &live.controls,
        Some(&live.pilots),
        Some(&live.root),
    )
    .expect("chain M4 -> M7 must execute");
    assert!(
        c2.passed(),
        "Chain 2 (all M4 fallbacks -> M7) failed: M4={:?} M7={:?}",
        c2.first_report.blocking,
        c2.second_report.blocking
    );
    assert!(
        !c2.second_report.capabilities_removed.is_empty(),
        "M7 exit report must carry forward M4 lost capabilities"
    );
}

#[test]
fn rc49_device_only_gate_in_m2_fails_and_names_blocker() {
    let live = load_live();
    let planted_gate = "GATE-SPARK-99-DEVICE-ONLY";
    let mutated = plant_device_only_gate_in_m2(&live.register, planted_gate);
    let outcome = rehearse_row(
        FallbackRowId::M2NoGpu,
        &mutated,
        &live.bets,
        Some(&live.milestones),
        &live.controls,
        Some(&live.pilots),
        Some(&live.root),
    )
    .expect("planted RC-49 rehearsal executes");

    assert_eq!(
        outcome.with_decision.verdict,
        ExitVerdict::NotReady,
        "adding an unlisted device-only gate to M2 must break m2_no_gpu (RC-49)"
    );
    assert_eq!(
        outcome.diagnostic_reason.as_deref(),
        Some(REASON_DEVICE_ONLY_GATE_IN_M2)
    );
    assert!(
        outcome
            .device_only_m2_blockers
            .iter()
            .any(|g| g == planted_gate),
        "RC-49 blocker list must name `{planted_gate}`, got: {:?}",
        outcome.device_only_m2_blockers
    );
}

#[test]
fn rc50_fallback_exit_without_decision_is_not_ready() {
    let live = load_live();
    let outcome = rehearse_row(
        FallbackRowId::M0Bet04Worker,
        &live.register,
        &live.bets,
        Some(&live.milestones),
        &live.controls,
        Some(&live.pilots),
        Some(&live.root),
    )
    .expect("rehearsal executes");
    assert_eq!(outcome.without_decision.verdict, ExitVerdict::NotReady);
    assert!(
        outcome
            .without_decision
            .blocking
            .iter()
            .any(|b| b.gate_id == "INT-FSIM-01" || b.gate_id == "KILL-FSIM"),
        "RC-50 without-decision report must block on INT-FSIM-01 / KILL-FSIM: {:?}",
        outcome.without_decision.blocking
    );
}

#[test]
fn rc13_kill_decision_without_receipt_is_refused() {
    let live = load_live();
    let outcome = rehearse_row_without_receipt(
        FallbackRowId::M0Bet04Worker,
        &live.register,
        &live.bets,
        Some(&live.milestones),
        &live.controls,
        Some(&live.pilots),
        Some(&live.root),
    )
    .expect("rehearsal without receipt executes");
    assert_eq!(
        outcome.with_decision.verdict,
        ExitVerdict::NotReady,
        "stripping cited receipt from KILL-FSIM decision must refuse exit (RC-13)"
    );
    assert_eq!(
        outcome.diagnostic_reason.as_deref(),
        Some(REASON_KILL_DECISION_WITHOUT_RECEIPT)
    );
    assert!(
        outcome
            .with_decision
            .blocking
            .iter()
            .any(|b| b.reason == "evidence-unresolved" && b.detail.contains("RC-13")),
        "RC-13 blocking item must cite evidence-unresolved + RC-13: {:?}",
        outcome.with_decision.blocking
    );
}

// ---------------------------------------------------------------------------
// E2E driver invoked by `scripts/e2e/fallback_exits.sh` (--ignored)
// ---------------------------------------------------------------------------

#[test]
#[ignore = "CLI driver invoked by scripts/e2e/fallback_exits.sh"]
#[allow(clippy::print_stdout, clippy::print_stderr)]
fn fallback_exits_e2e_driver() {
    let live = load_live();
    let out_dir = env::var_os("FROB_FALLBACK_OUT_DIR").map(PathBuf::from);
    if let Some(ref d) = out_dir {
        fs::create_dir_all(d).expect("create FROB_FALLBACK_OUT_DIR");
    }

    if let Ok(plant) = env::var("FROB_FALLBACK_PLANT")
        && !plant.trim().is_empty()
    {
        match plant.trim() {
            REASON_DEVICE_ONLY_GATE_IN_M2 => {
                let planted_gate = "GATE-SPARK-99-DEVICE-ONLY";
                let mutated = plant_device_only_gate_in_m2(&live.register, planted_gate);
                let o = rehearse_row(
                    FallbackRowId::M2NoGpu,
                    &mutated,
                    &live.bets,
                    Some(&live.milestones),
                    &live.controls,
                    Some(&live.pilots),
                    Some(&live.root),
                )
                .expect("execute RC-49 plant");
                let report_path = out_dir.as_ref().map(|d| {
                    let p = d.join("plant_rc49_m2_no_gpu.json");
                    fs::write(&p, render_json(&o.with_decision)).expect("write RC-49 report");
                    p
                });
                assert!(
                    !o.with_decision.is_exit_ready()
                        && o.diagnostic_reason.as_deref() == Some(REASON_DEVICE_ONLY_GATE_IN_M2)
                        && o.device_only_m2_blockers.iter().any(|g| g == planted_gate),
                    "RC-49 plant was NOT caught!"
                );
                eprintln!(
                    "PLANT_CAUGHT reason={REASON_DEVICE_ONLY_GATE_IN_M2} cx=RC-49 blocking={planted_gate} report={}",
                    report_path
                        .as_deref()
                        .map_or("none".to_owned(), |p| p.display().to_string())
                );
                panic!(
                    "reason={REASON_DEVICE_ONLY_GATE_IN_M2} blocking={planted_gate} (RC-49 caught as expected)"
                );
            }
            REASON_FALLBACK_EXIT_WITHOUT_DECISION => {
                let o = rehearse_row(
                    FallbackRowId::M2Bet18Templates,
                    &live.register,
                    &live.bets,
                    Some(&live.milestones),
                    &live.controls,
                    Some(&live.pilots),
                    Some(&live.root),
                )
                .expect("execute RC-50 plant");
                let report_path = out_dir.as_ref().map(|d| {
                    let p = d.join("plant_rc50_without_decision.json");
                    fs::write(&p, render_json(&o.without_decision)).expect("write RC-50 report");
                    p
                });
                assert!(
                    !o.without_decision.is_exit_ready(),
                    "RC-50 plant was NOT caught!"
                );
                let first_blk = o
                    .without_decision
                    .blocking
                    .first()
                    .map_or("unknown", |b| b.gate_id.as_str());
                eprintln!(
                    "PLANT_CAUGHT reason={REASON_FALLBACK_EXIT_WITHOUT_DECISION} cx=RC-50 verdict={} blocking={first_blk} report={}",
                    o.without_decision.verdict.as_str(),
                    report_path
                        .as_deref()
                        .map_or("none".to_owned(), |p| p.display().to_string())
                );
                panic!(
                    "reason={REASON_FALLBACK_EXIT_WITHOUT_DECISION} verdict=not-ready blocking={first_blk} (RC-50 caught as expected)"
                );
            }
            REASON_KILL_DECISION_WITHOUT_RECEIPT => {
                let o = rehearse_row_without_receipt(
                    FallbackRowId::M0Bet04Worker,
                    &live.register,
                    &live.bets,
                    Some(&live.milestones),
                    &live.controls,
                    Some(&live.pilots),
                    Some(&live.root),
                )
                .expect("execute RC-13 plant");
                let report_path = out_dir.as_ref().map(|d| {
                    let p = d.join("plant_rc13_without_receipt.json");
                    fs::write(&p, render_json(&o.with_decision)).expect("write RC-13 report");
                    p
                });
                assert!(
                    !o.with_decision.is_exit_ready()
                        && o.diagnostic_reason.as_deref()
                            == Some(REASON_KILL_DECISION_WITHOUT_RECEIPT),
                    "RC-13 plant was NOT caught!"
                );
                let first_blk = o
                    .with_decision
                    .blocking
                    .first()
                    .map_or("unknown", |b| b.gate_id.as_str());
                eprintln!(
                    "PLANT_CAUGHT reason={REASON_KILL_DECISION_WITHOUT_RECEIPT} cx=RC-13 verdict={} blocking={first_blk} report={}",
                    o.with_decision.verdict.as_str(),
                    report_path
                        .as_deref()
                        .map_or("none".to_owned(), |p| p.display().to_string())
                );
                panic!(
                    "reason={REASON_KILL_DECISION_WITHOUT_RECEIPT} verdict=not-ready blocking={first_blk} (RC-13 caught as expected)"
                );
            }
            other => panic!("unknown FROB_FALLBACK_PLANT `{other}`"),
        }
    }

    // Normal mode: execute all 20 row rehearsals + all-defaults rehearsal (21 total), write reports.
    let mut passed = 0usize;
    let mut summaries = Vec::new();
    for &row_id in FallbackRowId::ALL {
        let o = rehearse_row(
            row_id,
            &live.register,
            &live.bets,
            Some(&live.milestones),
            &live.controls,
            Some(&live.pilots),
            Some(&live.root),
        )
        .expect("rehearse_row");
        assert!(
            o.passed(),
            "rehearsal `{}` failed: with={:?} without={:?}",
            o.row_id,
            o.with_decision.blocking,
            o.without_decision.blocking
        );
        if let Some(ref d) = out_dir {
            fs::write(
                d.join(format!("{}.md", o.row_id)),
                render_markdown(&o.with_decision),
            )
            .expect("write row md");
            fs::write(
                d.join(format!("{}.json", o.row_id)),
                render_json(&o.with_decision),
            )
            .expect("write row json");
            fs::write(
                d.join(format!("{}_summary.json", o.row_id)),
                rehearsal_summary_json(&o),
            )
            .expect("write row summary json");
        }
        summaries.push(rehearsal_summary_json(&o));
        passed += 1;
    }

    let all_def = rehearse_all_defaults(
        &live.register,
        &live.bets,
        Some(&live.milestones),
        &live.controls,
        Some(&live.pilots),
        Some(&live.root),
    )
    .expect("rehearse_all_defaults");
    assert!(all_def.all_exit_ready(), "all-defaults rehearsal failed");
    if let Some(ref d) = out_dir {
        for &ms in ALL_DEFAULTS_MILESTONES {
            let r = all_def.reports.get(ms).expect("milestone report");
            fs::write(d.join(format!("all_defaults_{ms}.md")), render_markdown(r))
                .expect("write all-defaults md");
            fs::write(d.join(format!("all_defaults_{ms}.json")), render_json(r))
                .expect("write all-defaults json");
        }
    }
    passed += 1;

    assert_eq!(passed, EXPECTED_REHEARSAL_COUNT);
    println!();
    println!("FALLBACK_EXITS_PASSED={passed}/{EXPECTED_REHEARSAL_COUNT}");
    if let Some(ref d) = out_dir {
        let manifest = format!("[\n{}]\n", summaries.join(",\n"));
        fs::write(d.join("rehearsals_manifest.json"), manifest).expect("write manifest");
    }
}
