#![deny(unsafe_code)]

//! Unit and integration tests for the FrankenRobotics bet register (`N00-28`, §4, §40.5, §43.12).
//!
//! Covers all 15 named test-plan items plus negative controls (empty BET-21 fallback text,
//! gate `pass` with `controls = []`, self-certified decision record) and live README sync.
//! Never deletes files or directories (COMMON.md 9b).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use frob_conformance::bets::{
    BASE_BET_COUNT, BETS_REGISTRY_PATH, BetLoadError, BetRegister, BetRow, ClassObservation,
    ClauseReading, Comparator, DecisionRecordError, DecisionRecordInput, EXPECTED_DUE_COUNTS,
    GATES_REGISTRY_PATH, GatePartRecord, GateRecord, GateSnapshot, GateStatus, KillRecord,
    MethodExperimentParts, MissingKind, NO_KILL_BET_IDS, PreregContext, ScheduleReading,
    THESIS_BET_IDS, TenfoldStratumVerdict, ThresholdAmendment, Verdict, canonical_bet_adr_path,
    capability_display_name, preregistered, render_readme_bets_table, run_cli,
    split_readme_bets_block, status_report, validate_against_gates, validate_decision_record,
    verdict, verdict_at, write_decision_record,
};
use frob_conformance::hypotheses::HypothesisRegister;
use frob_conformance::tenfold::ids::StratumId;
use frob_core::json::{Limits, admit};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates")
        .parent()
        .expect("workspace root")
        .to_path_buf()
}

fn load_live_bets() -> BetRegister {
    BetRegister::from_path(&repo_root().join(BETS_REGISTRY_PATH))
        .expect("live crates/frob-conformance/registry/bets.toml must load")
}

fn load_live_gates() -> GateSnapshot {
    GateSnapshot::from_path(&repo_root().join(GATES_REGISTRY_PATH))
        .expect("live registries/gates.toml must load")
}

fn fresh_scratch_dir(tag: &str) -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "frob_bets_test_{tag}_{}_{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&dir).expect("mkdir scratch dir");
    dir
}

fn make_gate(
    id: &str,
    milestone: &str,
    threshold: &str,
    controls: &[&str],
    part: GatePartRecord,
) -> GateRecord {
    GateRecord {
        id: id.to_owned(),
        claim: "design-comparison".to_owned(),
        threshold: threshold.to_owned(),
        milestone: milestone.to_owned(),
        needs: "simulator".to_owned(),
        controls: controls.iter().map(|s| (*s).to_owned()).collect(),
        parts: vec![part],
    }
}

fn passing_part(milestone: &str, measured: &str, values: &[(&str, &str)]) -> GatePartRecord {
    let mut measured_values = BTreeMap::new();
    for &(k, v) in values {
        measured_values.insert(k.to_owned(), v.to_owned());
    }
    GatePartRecord {
        milestone: milestone.to_owned(),
        status: GateStatus::Pass,
        measured: measured.to_owned(),
        recorded_date: "2026-12-05".to_owned(),
        recorded_session: "session:fresh-reviewer".to_owned(),
        implemented_by: "session:builder-a".to_owned(),
        controls_caught: Some(true),
        measured_values,
        ..GatePartRecord::default()
    }
}

fn kill_record(id: &str, fallback: &str, fired: bool, scopes: &[&str]) -> KillRecord {
    KillRecord {
        id: id.to_owned(),
        trigger: "synthetic trigger".to_owned(),
        fallback: fallback.to_owned(),
        milestone: "M2".to_owned(),
        fired,
        fired_scopes: scopes.iter().map(|s| (*s).to_owned()).collect(),
    }
}

// ============================================================================
// 1. thirty_seven_bets
// ============================================================================

#[test]
fn thirty_seven_bets() {
    let reg = load_live_bets();
    let base = reg.base_37_bets();
    assert_eq!(base.len(), BASE_BET_COUNT, "must load exactly 37 base bets");
    assert!(
        reg.all_bets().len() >= BASE_BET_COUNT,
        "all_bets() must include all 37 base bets plus any dated registrations"
    );

    let expected_ids: Vec<String> = (1..=37).map(|n| format!("BET-{n:02}")).collect();
    let actual_ids: Vec<String> = base.iter().map(|b| b.id.clone()).collect();
    assert_eq!(actual_ids, expected_ids);

    // Exact 3 thesis bets: BET-13, BET-14, BET-17.
    let thesis: Vec<&str> = base
        .iter()
        .filter(|b| b.thesis)
        .map(|b| b.id.as_str())
        .collect();
    assert_eq!(thesis, THESIS_BET_IDS);

    // A further dated-registration row loads in all_bets() without being counted as one of the
    // 37 base plan rows (live bets.toml already carries UWM-11's BET-WM-01 and BET-WSP-01).
    let live_total = reg.all_bets().len();
    let mut raw = fs::read_to_string(repo_root().join(BETS_REGISTRY_PATH)).expect("read bets.toml");
    raw.push_str(
        r#"
[[bet]]
id = "BET-SYNTH-99"
name = "Synthetic dated registration outside base 37"
statement = "A synthetic dated registration reaches targets in <= 0.50x steps."
tier = "Frontier"
thesis = false
per_class = false
classes = []
arms = ["baseline arm"]
potency_controls = ["to-register"]
fallback = { text = "Baseline stays default", kill_gate = "KILL-WM-NATIVE" }
no_kill_consequence = ""
deciding_gates = ["GATE-WM-02"]
kill_gates = ["KILL-WM-NATIVE"]
milestones = ["M6"]
rolling = false
hypotheses = []
status = "untested"
decision_record = ""
preregistered_date = "2026-12-02"
dated_registration = "2026-12-02"
registration_bead = "UWM-11"

[[bet.falsifier]]
id = "a"
quantity = "synth_step_ratio"
comparator = ">"
threshold = "0.50"
unit = "ratio"
source = "GATE-WM-02"
description = "Synthetic arm fails to beat 0.50x baseline steps."
"#,
    );
    let with_extra = BetRegister::from_bytes(raw.as_bytes()).expect("dated registration loads");
    assert_eq!(with_extra.all_bets().len(), live_total + 1);
    assert_eq!(
        with_extra.base_37_bets().len(),
        37,
        "dated registration must not count among base 37 plan rows"
    );
    assert!(with_extra.get("BET-SYNTH-99").is_some());
    assert!(!with_extra.get("BET-SYNTH-99").unwrap().is_base_plan_bet());
}

// ============================================================================
// 2. gates_and_kill_gates_exist
// ============================================================================

#[test]
fn gates_and_kill_gates_exist() {
    let bets = load_live_bets();
    let gates = load_live_gates();
    let hyps = HypothesisRegister::from_path(
        &repo_root().join("crates/frob-conformance/registry/hypotheses.toml"),
    )
    .expect("load hypotheses.toml");

    let findings = validate_against_gates(&bets, &gates);
    assert!(
        findings.is_empty(),
        "live bets.toml vs registries/gates.toml must have 0 findings:\n{}",
        findings
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n")
    );

    // Every hypothesis cited by any bet resolves in hypotheses.toml.
    let hyp_ids: std::collections::BTreeSet<&str> =
        hyps.hypotheses.iter().map(|h| h.id.as_str()).collect();
    for b in bets.all_bets() {
        for h in &b.hypotheses {
            assert!(
                hyp_ids.contains(h.as_str()),
                "bet {} cites unknown hypothesis {h}",
                b.id
            );
        }
    }

    // Exact milestone due counts matching N40-31 / N40-KA R-27.
    for &(ms, expected) in EXPECTED_DUE_COUNTS {
        let actual = bets.due_at(ms).len();
        assert_eq!(actual, expected, "due count mismatch at {ms}");
    }

    // At M0 before measurements arrive, every bet prints `Untested`.
    let report = status_report(&bets, &gates, None, None);
    let expected_total = bets.all_bets().len();
    assert_eq!(report.summary.base_37, BASE_BET_COUNT);
    assert_eq!(report.summary.total, expected_total);
    assert_eq!(report.summary.untested, expected_total);
    assert_eq!(report.summary.held, 0);
    assert_eq!(report.summary.held_in_part, 0);
    assert_eq!(report.summary.falsified, 0);
    assert_eq!(report.summary.gate_failed_short, 0);
    for row in &report.rows {
        assert_eq!(row.verdict_display, "Untested", "bet {} at M0", row.id);
    }

    // Reverse index maps deciding gates and kill gates back to bets.
    let rev = bets.reverse_index();
    assert_eq!(
        rev.get("GATE-SPARK-04").map(Vec::as_slice),
        Some(&["BET-09".to_owned()][..])
    );
    assert_eq!(
        rev.get("KILL-METAL").map(Vec::as_slice),
        Some(&["BET-09".to_owned()][..])
    );
}

// ============================================================================
// 3. prereg_rejects_non_numeric_falsifier
// ============================================================================

#[test]
fn prereg_rejects_non_numeric_falsifier() {
    let bets = load_live_bets();
    let mut bet = bets.get("BET-09").expect("BET-09").clone();
    bet.falsifier[0].threshold = "about a quarter".to_owned();

    let err = preregistered(&bet, &PreregContext::default())
        .expect_err("non-numeric falsifier threshold must fail preregistered");
    assert!(
        err.iter()
            .any(|m| m.kind == MissingKind::NonNumericThreshold),
        "expected NonNumericThreshold, got {err:?}"
    );

    // Also rejects NaN and empty thresholds.
    for bad in ["NaN", "inf", "", "fast enough"] {
        bet.falsifier[0].threshold = bad.to_owned();
        let e = preregistered(&bet, &PreregContext::default())
            .expect_err("bad threshold must be rejected");
        assert!(e.iter().any(|m| m.kind == MissingKind::NonNumericThreshold));
    }
}

// ============================================================================
// 4. prereg_requires_arm_or_control
// ============================================================================

#[test]
fn prereg_requires_arm_or_control() {
    let bets = load_live_bets();
    let mut bet = bets.get("BET-05").expect("BET-05").clone();
    bet.arms.clear();
    bet.potency_controls.clear();

    let err = preregistered(&bet, &PreregContext::default())
        .expect_err("bet with neither arm nor control must fail preregistered");
    assert!(
        err.iter().any(|m| m.kind == MissingKind::NoArmOrControl),
        "expected NoArmOrControl, got {err:?}"
    );

    // Also verify design-comparison 6-part method-experiment pre-registration requirement.
    let bet_valid = bets.get("BET-05").expect("BET-05");
    let mut ctx = PreregContext {
        require_method_experiments: true,
        ..PreregContext::default()
    };
    ctx.gate_claims
        .insert("GATE-ATEL-01".to_owned(), "design-comparison".to_owned());
    let missing_me = preregistered(bet_valid, &ctx)
        .expect_err("design-comparison gate without 6-part method experiment must fail");
    assert!(
        missing_me
            .iter()
            .any(|m| m.kind == MissingKind::IncompleteMethodExperiment)
    );

    ctx.method_experiments.insert(
        "GATE-ATEL-01".to_owned(),
        MethodExperimentParts {
            frozen_fixtures: false,
            ..MethodExperimentParts::complete()
        },
    );
    let partial_me =
        preregistered(bet_valid, &ctx).expect_err("incomplete 5/6 method experiment must fail");
    assert!(
        partial_me
            .iter()
            .any(|m| m.kind == MissingKind::IncompleteMethodExperiment
                && m.detail.contains("frozen_fixtures"))
    );

    ctx.method_experiments
        .insert("GATE-ATEL-01".to_owned(), MethodExperimentParts::complete());
    let receipt = preregistered(bet_valid, &ctx).expect("complete 6/6 method experiment passes");
    assert!(receipt.digest.starts_with("b3:"));
    assert_eq!(receipt.digest.len(), 67);
}

// ============================================================================
// 5. threshold_edit_after_measurement_rejected
// ============================================================================

#[test]
fn threshold_edit_after_measurement_rejected() {
    let bets = load_live_bets();
    let mut bet = bets.get("BET-09").expect("BET-09").clone();
    let mut ctx = PreregContext::default();
    ctx.measurement_dates
        .insert("GATE-SPARK-04".to_owned(), "2026-12-05".to_owned());

    // Amendment after measurement date -> REJECTED.
    bet.amendments = vec![ThresholdAmendment {
        date: "2026-12-10".to_owned(),
        clause_id: "a".to_owned(),
        old_threshold: Some("0.25".to_owned()),
        new_threshold: "0.20".to_owned(),
        reason: "post-hoc relaxation".to_owned(),
        measurement_date: None,
    }];
    let err_after = preregistered(&bet, &ctx)
        .expect_err("threshold edit after measurement date must be rejected");
    assert!(
        err_after
            .iter()
            .any(|m| m.kind == MissingKind::AmendmentAfterMeasurement),
        "expected AmendmentAfterMeasurement, got {err_after:?}"
    );

    // Amendment on the exact measurement date -> ALSO REJECTED (must be strictly before).
    bet.amendments[0].date = "2026-12-05".to_owned();
    let err_same =
        preregistered(&bet, &ctx).expect_err("threshold edit on measurement date must be rejected");
    assert!(
        err_same
            .iter()
            .any(|m| m.kind == MissingKind::AmendmentAfterMeasurement)
    );

    // Amendment strictly before measurement date -> ACCEPTED.
    bet.amendments[0].date = "2026-12-04".to_owned();
    bet.amendments[0].reason = "pre-measurement calibration amendment".to_owned();
    let receipt = preregistered(&bet, &ctx)
        .expect("dated amendment strictly prior to measurement must succeed");
    assert_eq!(receipt.bet_id, "BET-09");
    assert!(receipt.digest.starts_with("b3:"));
}

// ============================================================================
// 6. verdict_untested_when_gate_not_run
// ============================================================================

#[test]
fn verdict_untested_when_gate_not_run() {
    let bets = load_live_bets();
    let bet = bets.get("BET-09").expect("BET-09");
    let mut snap = GateSnapshot::default();
    snap.gates.insert(
        "GATE-SPARK-04".to_owned(),
        make_gate(
            "GATE-SPARK-04",
            "M2",
            ">= 0.25",
            &["NC-0001"],
            GatePartRecord {
                milestone: "M2".to_owned(),
                status: GateStatus::NotRun,
                ..GatePartRecord::default()
            },
        ),
    );
    let v = verdict(bet, &snap);
    assert_eq!(
        v,
        Verdict::Untested {
            reason: String::new()
        }
    );
    assert_eq!(v.display_string(), "Untested");

    // Blocked gate also returns Untested (with blocked reason).
    snap.gates.get_mut("GATE-SPARK-04").unwrap().parts[0].status = GateStatus::Blocked;
    let vb = verdict(bet, &snap);
    assert!(matches!(vb, Verdict::Untested { ref reason } if reason.contains("blocked")));
}

// ============================================================================
// 7. verdict_held_requires_caught_control
// ============================================================================

#[test]
fn verdict_held_requires_caught_control() {
    let bets = load_live_bets();
    let bet = bets.get("BET-09").expect("BET-09");

    // Negative control 1: gate marked `pass` with `controls = []` MUST NOT count as `pass`.
    let mut snap_empty_ctrl = GateSnapshot::default();
    snap_empty_ctrl.gates.insert(
        "GATE-SPARK-04".to_owned(),
        make_gate(
            "GATE-SPARK-04",
            "M2",
            ">= 0.25",
            &[],
            passing_part("M2", "0.38", &[("metal_throughput_ratio_vs_4090", "0.38")]),
        ),
    );
    let v_no_ctrl = verdict(bet, &snap_empty_ctrl);
    assert!(
        !v_no_ctrl.is_held(),
        "pass with controls=[] must never yield Held, got {v_no_ctrl:?}"
    );
    assert!(matches!(v_no_ctrl, Verdict::Untested { .. }));

    // Negative control 2: listed control not caught in the same run (`controls_caught = Some(false)`).
    let mut snap_uncaught = GateSnapshot::default();
    let mut part = passing_part("M2", "0.38", &[("metal_throughput_ratio_vs_4090", "0.38")]);
    part.controls_caught = Some(false);
    snap_uncaught.gates.insert(
        "GATE-SPARK-04".to_owned(),
        make_gate("GATE-SPARK-04", "M2", ">= 0.25", &["NC-0001"], part),
    );
    let v_uncaught = verdict(bet, &snap_uncaught);
    assert!(!v_uncaught.is_held());
    assert!(matches!(v_uncaught, Verdict::Untested { .. }));

    // Positive: passing gate WITH caught control -> Held.
    let mut snap_ok = GateSnapshot::default();
    snap_ok.gates.insert(
        "GATE-SPARK-04".to_owned(),
        make_gate(
            "GATE-SPARK-04",
            "M2",
            ">= 0.25",
            &["NC-0001"],
            passing_part("M2", "0.38", &[("metal_throughput_ratio_vs_4090", "0.38")]),
        ),
    );
    let v_ok = verdict(bet, &snap_ok);
    assert_eq!(
        v_ok,
        Verdict::Held {
            through: "M2".to_owned()
        }
    );
}

#[test]
fn passed_gates_without_values_cannot_hold_any_registered_bet() {
    let bets = load_live_bets();
    assert_eq!(bets.bets.len(), 39);
    let mut incorrect = Vec::new();
    for bet in &bets.bets {
        let mut snap = GateSnapshot::default();
        for id in &bet.deciding_gates {
            let mut part = passing_part("M7", "all checks passed", &[]);
            if bet.per_class {
                part.class_observations
                    .insert(bet.classes[0].clone(), ClassObservation::default());
            }
            snap.gates
                .insert(id.clone(), make_gate(id, "M7", "pass", &["NC-0001"], part));
        }
        let v = verdict_at(bet, &snap, Some("M7"));
        if v.is_held() {
            incorrect.push(bet.id.clone());
        }
    }
    assert!(
        incorrect.is_empty(),
        "held without measurements: {incorrect:?}"
    );
}

#[test]
fn due_quantities_require_their_own_source_even_if_every_gate_passed() {
    let bets = load_live_bets();
    for id in ["BET-09", "BET-03", "BET-06"] {
        let bet = bets.get(id).expect(id);
        let clause = &bet.falsifier[0];
        let mut snap = GateSnapshot::default();
        for gate in &bet.deciding_gates {
            let mut part = passing_part("M3", "the text says 0.79", &[]);
            if bet.per_class {
                part.measured_values
                    .insert(clause.quantity.clone(), "1".to_owned());
                part.class_observations
                    .insert("quadruped".to_owned(), ClassObservation::default());
            } else if gate != &clause.source {
                // Another gate cannot supply the source measurement.
                part.measured_values
                    .insert(clause.quantity.clone(), "0.79".to_owned());
            }
            snap.gates.insert(
                gate.clone(),
                make_gate(gate, "M3", "pass", &["NC-0001"], part),
            );
        }
        let read = verdict_at(bet, &snap, Some("M3"));
        let result = match &read {
            Verdict::HeldInPart { classes } => &classes["quadruped"],
            other => other,
        };
        let expected = format!("{} is not recorded at {}", clause.quantity, clause.source);
        assert!(
            matches!(result, Verdict::Untested { reason } if reason.contains(&expected)),
            "{id}: {read:?}"
        );
    }

    let bet = bets.get("BET-01").expect("BET-01");
    let clause = &bet.falsifier[0];
    let mut snap = GateSnapshot::default();
    for gate in &bet.deciding_gates {
        let mut part = passing_part("M2", "wrong unit not inferred from text", &[]);
        if *gate == clause.source {
            part.measured_values
                .insert(clause.quantity.clone(), "99".to_owned());
        }
        snap.gates.insert(
            gate.clone(),
            make_gate(gate, "M2", "pass", &["NC-0001"], part),
        );
    }
    assert_eq!(only_clause(&verdict(bet, &snap)).quantity, clause.quantity);
}

// ============================================================================
// 8. verdict_falsified_on_clause
// ============================================================================

#[test]
fn verdict_falsified_on_clause() {
    let bets = load_live_bets();
    let bet = bets.get("BET-09").expect("BET-09");
    let mut snap = GateSnapshot::default();
    snap.gates.insert(
        "GATE-SPARK-04".to_owned(),
        make_gate(
            "GATE-SPARK-04",
            "M2",
            ">= 0.25",
            &["NC-0001"],
            GatePartRecord {
                milestone: "M2".to_owned(),
                status: GateStatus::Fail,
                measured: "metal_throughput_ratio_vs_4090=0.22".to_owned(),
                controls_caught: Some(true),
                measured_values: BTreeMap::from([(
                    "metal_throughput_ratio_vs_4090".to_owned(),
                    "0.22".to_owned(),
                )]),
                ..GatePartRecord::default()
            },
        ),
    );

    let v = verdict(bet, &snap);
    match &v {
        Verdict::Falsified {
            clauses,
            kill_gates,
            fallback_in_force,
        } => {
            assert_eq!(clauses.len(), 1);
            assert_eq!(clauses[0].clause_id, "a");
            assert_eq!(clauses[0].measured, "0.22");
            assert_eq!(clauses[0].threshold, "0.25");
            assert_eq!(clauses[0].comparator, Comparator::Lt);
            assert!(kill_gates.is_empty());
            assert!(fallback_in_force.contains("development and replay tier"));
        }
        other => panic!("expected Falsified for Metal 0.22 vs 0.25, got {other:?}"),
    }
}

// ============================================================================
// 9. verdict_falsified_on_kill_gate
// ============================================================================

#[test]
fn verdict_falsified_on_kill_gate() {
    let bets = load_live_bets();
    let bet = bets.get("BET-09").expect("BET-09");
    let fallback_text = "Metal becomes a development and replay tier; CUDA is the training tier; the Mac trains on `batch-cpu`";
    let mut snap = GateSnapshot::default();
    snap.kills.insert(
        "KILL-METAL".to_owned(),
        kill_record("KILL-METAL", fallback_text, true, &[]),
    );
    snap.gates.insert(
        "GATE-SPARK-04".to_owned(),
        make_gate(
            "GATE-SPARK-04",
            "M2",
            ">= 0.25",
            &["NC-0001"],
            GatePartRecord {
                milestone: "M2".to_owned(),
                status: GateStatus::Fail,
                measured: "0.21".to_owned(),
                ..GatePartRecord::default()
            },
        ),
    );

    let v = verdict(bet, &snap);
    match &v {
        Verdict::Falsified {
            kill_gates,
            fallback_in_force,
            ..
        } => {
            assert_eq!(kill_gates, &vec!["KILL-METAL".to_owned()]);
            assert_eq!(fallback_in_force, fallback_text);
        }
        other => panic!("expected Falsified on KILL-METAL fired, got {other:?}"),
    }

    // Capability prints under fallback's own name once falsified (N00-28 AC5).
    let cap_name = capability_display_name(bet, &v);
    assert!(
        cap_name.contains("Metal becomes a development and replay tier"),
        "expected fallback name, got {cap_name}"
    );
    assert_ne!(cap_name, bet.name);

    // Decision record names the fallback and writes cleanly to docs/adr/bet-09-m2.md.
    let scratch = fresh_scratch_dir("kill_adr");
    let input = DecisionRecordInput {
        bet_id: "BET-09".to_owned(),
        milestone: "M2".to_owned(),
        date: "2026-12-15".to_owned(),
        reviewer_session: "session:fresh-reviewer".to_owned(),
        implemented_by: "session:gpu-impl".to_owned(),
        verdict: v.clone(),
        clause_readings: vec![ClauseReading {
            clause_id: "a".to_owned(),
            quantity: "metal_throughput_ratio_vs_4090".to_owned(),
            measured: "0.21".to_owned(),
            unit: "ratio".to_owned(),
            threshold: "0.25".to_owned(),
            gate_record: "GATE-SPARK-04".to_owned(),
            fired: true,
        }],
        arm_results: vec!["RTX 4090 baseline: 1.00; Metal M5 Ultra: 0.21".to_owned()],
        controls_caught: vec!["planted-throttled-build".to_owned()],
        fallback_in_force: fallback_text.to_owned(),
        response_in_force: String::new(),
        changed_wordings_and_goals: vec![
            "README Metal claim reworded to development/replay tier".to_owned(),
        ],
        beads_stopped: vec!["metal-training-opt".to_owned()],
        beads_started: vec!["mac-batch-cpu-train".to_owned()],
    };
    let adr_path = write_decision_record(&scratch, bet, &input).expect("write ADR");
    assert!(adr_path.ends_with(canonical_bet_adr_path("BET-09", "M2")));
    let adr_text = fs::read_to_string(&adr_path).expect("read written ADR");
    assert!(adr_text.contains(fallback_text));
    assert!(adr_text.contains("## Fallback in Force"));
    assert!(adr_text.contains(&cap_name));
}

// ============================================================================
// 10. verdict_per_class
// ============================================================================

#[test]
fn verdict_per_class() {
    let bets = load_live_bets();
    let bet = bets.get("BET-17").expect("BET-17");

    let mut classes = BTreeMap::new();
    classes.insert(
        "quadruped".to_owned(),
        ClassObservation {
            status: Some(GateStatus::Pass),
            controls_caught: Some(true),
            measured_values: BTreeMap::from([(
                "kendall_tau_lower_bound".to_owned(),
                "0.74".to_owned(),
            )]),
            ..ClassObservation::default()
        },
    );
    classes.insert(
        "biped".to_owned(),
        ClassObservation {
            status: Some(GateStatus::Fail),
            controls_caught: Some(true),
            measured_values: BTreeMap::from([(
                "kendall_tau_lower_bound".to_owned(),
                "0.41".to_owned(),
            )]),
            ..ClassObservation::default()
        },
    );

    let mut snap = GateSnapshot::default();
    for gid in ["GATE-REFLEX-04", "GATE-CORTEX-12", "GATE-ATEL-07"] {
        let mut p = passing_part("M4", "per-class", &[]);
        p.class_observations = classes.clone();
        snap.gates.insert(
            gid.to_owned(),
            make_gate(gid, "M4", ">= 0.70", &["NC-0001"], p),
        );
    }

    // A passing rank bound cannot establish that the cut kept the winner
    // and eight of the ten best designs. A poor bound still refutes the bet.
    let Verdict::HeldInPart { classes: tau_only } = verdict(bet, &snap) else {
        panic!("expected separate readings for the two classes");
    };
    assert!(
        matches!(&tau_only["quadruped"], Verdict::Untested { reason }
        if reason.contains("GATE-CORTEX-12"))
    );
    assert_eq!(only_clause(&tau_only["biped"]).clause_id, "a");
    snap.gates.insert(
        "GATE-CORTEX-21".to_owned(),
        make_gate(
            "GATE-CORTEX-21",
            "M3",
            "fixture",
            &["NC-2622"],
            passing_part("M3", "tau=41/45", &[]),
        ),
    );
    let experiment = &mut snap
        .gates
        .get_mut("GATE-CORTEX-12")
        .expect("experiment")
        .parts[0];
    for obs in experiment.class_observations.values_mut() {
        obs.measured_values = BTreeMap::from([
            ("winner_discarded_count".to_owned(), "0".to_owned()),
            ("top10_survivor_count".to_owned(), "8".to_owned()),
        ]);
    }

    let v = verdict(bet, &snap);
    match v {
        Verdict::HeldInPart { classes: map } => {
            assert_eq!(map.len(), 2);
            assert!(
                matches!(map.get("quadruped"), Some(Verdict::Held { .. })),
                "quadruped tau=0.74 with verified recall and winner must be Held, got {:?}",
                map.get("quadruped")
            );
            assert!(
                matches!(map.get("biped"), Some(Verdict::Falsified { .. })),
                "biped tau=0.41 must be Falsified, got {:?}",
                map.get("biped")
            );
        }
        other => panic!("expected HeldInPart for BET-17, got {other:?}"),
    }

    // Repeated tau values at the other gates must not replace the deciding
    // measurement. Out-of-domain values are neither evidence for nor against.
    for tau in [None, Some("1.1"), Some("-1.1")] {
        let mut invalid = snap.clone();
        let gate = invalid.gates.get_mut("GATE-ATEL-07").expect("rank gate");
        let q = gate.parts[0]
            .class_observations
            .get_mut("quadruped")
            .expect("quadruped");
        q.measured_values.clear();
        if let Some(value) = tau {
            q.measured_values
                .insert("kendall_tau_lower_bound".to_owned(), value.to_owned());
        }
        let Verdict::HeldInPart { classes } = verdict(bet, &invalid) else {
            panic!("per-class evidence expected");
        };
        assert!(matches!(&classes["quadruped"], Verdict::Untested { reason }
            if reason.contains("GATE-ATEL-07") && reason.contains("kendall_tau_lower_bound")));
        assert_eq!(only_clause(&classes["biped"]).clause_id, "a");
    }
    for gid in &bet.deciding_gates {
        let part = &mut snap.gates.get_mut(gid).expect(gid).parts[0];
        part.measured_values = part.class_observations["quadruped"].measured_values.clone();
        part.class_observations.clear();
    }
    assert!(matches!(verdict(bet, &snap), Verdict::Untested { reason }
        if reason.contains("per-class")));
}

// ============================================================================
// 11. import_lane_no_claim_is_untested_no_data
// ============================================================================

#[test]
fn import_lane_no_claim_is_untested_no_data() {
    let bets = load_live_bets();
    let bet = bets.get("BET-28").expect("BET-28");

    let mut snap = GateSnapshot::default();
    snap.gates.insert(
        "GATE-GROUND-06".to_owned(),
        make_gate(
            "GATE-GROUND-06",
            "M5",
            "exact",
            &["NC-0001"],
            passing_part(
                "M5",
                "rehearsal ok",
                &[("band_issued_for_unbuilt_design", "0")],
            ),
        ),
    );
    snap.gates.insert(
        "GATE-GROUND-07".to_owned(),
        make_gate(
            "GATE-GROUND-07",
            "M5",
            "drift ok",
            &["NC-0001"],
            passing_part(
                "M5",
                "drift ok",
                &[("band_issued_after_exchangeability_alarm", "0")],
            ),
        ),
    );
    snap.gates.insert(
        "GATE-GROUND-10".to_owned(),
        GateRecord {
            id: "GATE-GROUND-10".to_owned(),
            claim: "reality".to_owned(),
            threshold: "imported real data".to_owned(),
            milestone: "M5".to_owned(),
            needs: "import-lane".to_owned(),
            controls: vec!["NC-0001".to_owned()],
            parts: vec![GatePartRecord {
                milestone: "M5".to_owned(),
                status: GateStatus::NoClaim,
                measured: "no imported robot dataset yet".to_owned(),
                ..GatePartRecord::default()
            }],
        },
    );

    let v = verdict(bet, &snap);
    assert_eq!(
        v,
        Verdict::Untested {
            reason: "no data".to_owned()
        }
    );
    assert_eq!(v.display_string(), "Untested: no data");
}

// ============================================================================
// 12. bet13_needs_ten_fold_verdict
// ============================================================================

#[test]
fn bet13_needs_ten_fold_verdict() {
    let bets = load_live_bets();
    let bet = bets.get("BET-13").expect("BET-13");

    // Case A at M3: every stratum `measured` at ratio 6 -> neither Held nor Falsified.
    let mut classes_all_measured = BTreeMap::new();
    for stratum in &bet.classes {
        classes_all_measured.insert(
            stratum.to_owned(),
            ClassObservation {
                status: Some(GateStatus::Pass),
                controls_caught: Some(true),
                measured_values: BTreeMap::from([("tenfold_ratio".to_owned(), "6".to_owned())]),
                tenfold_verdict: Some(TenfoldStratumVerdict::Measured),
                ..ClassObservation::default()
            },
        );
    }
    let mut snap_a = GateSnapshot::default();
    let mut pilot = passing_part("M3", "measured 6x", &[]);
    pilot.class_observations = classes_all_measured.clone();
    snap_a.gates.insert(
        "GATE-TENFOLD-06".to_owned(),
        make_gate("GATE-TENFOLD-06", "M3", ">= 10", &["NC-0001"], pilot),
    );
    let va = verdict_at(bet, &snap_a, Some("M3"));
    assert!(!va.is_held(), "measured ratio 6 must NOT be Held: {va:?}");
    assert!(
        !va.is_falsified(),
        "measured ratio 6 must NOT be Falsified: {va:?}"
    );
    if let Verdict::HeldInPart { classes } = &va {
        assert_eq!(classes.len(), StratumId::ALL.len());
        for (st, cv) in classes {
            assert!(
                matches!(cv, Verdict::Untested { reason } if reason.contains('6')),
                "stratum {st} at measured ratio 6 must stay Untested printing ratio 6, got {cv:?}"
            );
        }
    } else {
        panic!("expected HeldInPart map for BET-13 strata, got {va:?}");
    }

    // Case B at M3: one stratum `ten-fold` (ratio 12) -> Held for that stratum;
    //         one stratum `withdrawn` (ratio 2.1) -> Falsified for that class only;
    //         one stratum `measured` (ratio 6) -> Untested.
    let mut classes_mixed = BTreeMap::new();
    classes_mixed.insert(
        "legged-quad".to_owned(),
        ClassObservation {
            status: Some(GateStatus::Pass),
            controls_caught: Some(true),
            measured_values: BTreeMap::from([("tenfold_ratio".to_owned(), "12".to_owned())]),
            tenfold_verdict: Some(TenfoldStratumVerdict::TenFold),
            ..ClassObservation::default()
        },
    );
    classes_mixed.insert(
        "wheeled".to_owned(),
        ClassObservation {
            status: Some(GateStatus::Fail),
            controls_caught: Some(true),
            measured_values: BTreeMap::from([("tenfold_ratio".to_owned(), "2.1".to_owned())]),
            tenfold_verdict: Some(TenfoldStratumVerdict::Withdrawn),
            ..ClassObservation::default()
        },
    );
    classes_mixed.insert(
        "envelope".to_owned(),
        ClassObservation {
            status: Some(GateStatus::Pass),
            controls_caught: Some(true),
            measured_values: BTreeMap::from([("tenfold_ratio".to_owned(), "6".to_owned())]),
            tenfold_verdict: Some(TenfoldStratumVerdict::Measured),
            ..ClassObservation::default()
        },
    );

    let mut snap_b = GateSnapshot::default();
    let mut pilot = passing_part("M3", "mixed strata", &[]);
    pilot.class_observations = classes_mixed;
    snap_b.gates.insert(
        "GATE-TENFOLD-06".to_owned(),
        make_gate("GATE-TENFOLD-06", "M3", ">= 10", &["NC-0001"], pilot),
    );
    let vb = verdict_at(bet, &snap_b, Some("M3"));
    match vb {
        Verdict::HeldInPart { classes } => {
            assert!(matches!(
                classes.get("legged-quad"),
                Some(Verdict::Held { .. })
            ));
            assert!(matches!(
                classes.get("wheeled"),
                Some(Verdict::Falsified { .. })
            ));
            assert!(matches!(
                classes.get("envelope"),
                Some(Verdict::Untested { .. })
            ));
        }
        other => panic!("expected HeldInPart for BET-13 mixed strata, got {other:?}"),
    }

    // Case C: publish exactly A's readings at M7. Only the whole-bet clause fires.
    let mut sealed = passing_part(
        "M7",
        "published 6x",
        &[("tenfold_confirmed_strata_count", "9")],
    );
    sealed.class_observations = classes_all_measured;
    let gate = "GATE-TENFOLD-07";
    snap_a.gates.insert(
        gate.to_owned(),
        make_gate(gate, "M7", "published", &["NC-0001"], sealed),
    );
    assert_eq!(verdict_at(bet, &snap_a, Some("M3")), va);
    let final_reading = verdict_at(bet, &snap_a, Some("M7"));
    assert_eq!(final_reading, verdict(bet, &snap_a));
    let fired = only_clause(&final_reading);
    assert_eq!(fired.clause_id, "b");
    assert_eq!(fired.quantity, "tenfold_confirmed_strata_count");
    assert_eq!(fired.source, gate);
    assert_eq!(fired.measured, "0");
    assert!(fired.unrun_classes.is_empty());

    // A provisional confirmation in the pilot cannot rescue the final publication.
    let mut provisional = snap_a.clone();
    let pilot = &mut provisional
        .gates
        .get_mut("GATE-TENFOLD-06")
        .expect("pilot")
        .parts[0];
    let quad = pilot
        .class_observations
        .get_mut("legged-quad")
        .expect("quad");
    quad.tenfold_verdict = Some(TenfoldStratumVerdict::TenFold);
    quad.measured_values
        .insert("tenfold_ratio".to_owned(), "12".to_owned());
    assert!(verdict_at(bet, &provisional, Some("M3")).is_held());
    assert_eq!(verdict_at(bet, &provisional, Some("M7")), final_reading);

    // Removing b must actually change the M7 answer.
    let mut missing_clause = bet.clone();
    missing_clause.falsifier.retain(|cl| cl.id != "b");
    assert!(!verdict_at(&missing_clause, &snap_a, Some("M7")).is_falsified());

    // A missing or explicitly unrun stratum cannot indefinitely postpone a decision.
    let part = &mut snap_a.gates.get_mut(gate).expect("sealed").parts[0];
    part.class_observations
        .remove("facility")
        .expect("facility");
    let stale = part.class_observations.get_mut("hybrid").expect("hybrid");
    stale.status = Some(GateStatus::NotRun);
    stale.tenfold_verdict = Some(TenfoldStratumVerdict::TenFold);
    let partial = verdict_at(bet, &snap_a, Some("M7"));
    assert_eq!(only_clause(&partial).unrun_classes, ["hybrid", "facility"]);
    assert_eq!(only_clause(&partial).measured, "0");
    assert!(
        partial
            .display_string()
            .contains("not run: hybrid, facility")
    );

    // A valid M7 confirmation holds that class. The skipped classes remain visible.
    let part = &mut snap_a.gates.get_mut(gate).expect("sealed").parts[0];
    let biped = part
        .class_observations
        .get_mut("legged-biped")
        .expect("biped");
    biped.tenfold_verdict = Some(TenfoldStratumVerdict::TenFold);
    biped
        .measured_values
        .insert("tenfold_ratio".to_owned(), "12".to_owned());
    let Verdict::HeldInPart { classes } = verdict_at(bet, &snap_a, Some("M7")) else {
        panic!("one confirmed stratum must hold");
    };
    assert_eq!(classes.len(), 11);
    assert_eq!(
        classes["legged-biped"],
        Verdict::Held {
            through: "M7".to_owned()
        }
    );
    assert!(!classes["wheeled"].is_held());
    assert!(classes["facility"].display_string().contains("not run"));
    let part = &mut snap_a.gates.get_mut(gate).expect("sealed").parts[0];
    part.class_observations
        .get_mut("legged-biped")
        .expect("biped")
        .controls_caught = Some(false);
    assert_eq!(
        only_clause(&verdict_at(bet, &snap_a, Some("M7"))).clause_id,
        "b"
    );

    // An entirely empty publication counts zero. An unpublished gate stays open.
    snap_a.gates.get_mut(gate).expect("sealed").parts[0]
        .class_observations
        .clear();
    let empty = verdict_at(bet, &snap_a, Some("M7"));
    assert_eq!(only_clause(&empty).unrun_classes, bet.classes);
    for status in [GateStatus::NotRun, GateStatus::Blocked, GateStatus::NoClaim] {
        snap_a.gates.get_mut(gate).expect("sealed").parts[0].status = status;
        let open = verdict_at(bet, &snap_a, Some("M7"));
        assert!(
            matches!(&open, Verdict::Untested { reason } if reason.contains(gate)),
            "{open:?}"
        );
    }
}

fn only_clause(v: &Verdict) -> &frob_conformance::bets::FiredClause {
    let clauses = match v {
        Verdict::Falsified { clauses, .. } => clauses.as_slice(),
        _ => &[],
    };
    assert_eq!(clauses.len(), 1, "expected a single falsifier, got {v:?}");
    &clauses[0]
}

#[test]
fn bet17_recall_and_winner_require_a_verified_real_design_record() {
    let bets = load_live_bets();
    let bet = bets.get("BET-17").expect("BET-17");
    let experiment = "GATE-CORTEX-12";
    let check = "GATE-CORTEX-21";
    let fixture = passing_part("M3", "tau=41/45", &[]);
    let read =
        |source: &str, survivors: &str, discarded: &str, check_part: Option<GatePartRecord>| {
            let mut snap = GateSnapshot::default();
            for gid in &bet.deciding_gates {
                let mut part = passing_part("M4", "real designs", &[]);
                let mut obs = ClassObservation::default();
                if gid == "GATE-ATEL-07" {
                    obs.measured_values
                        .insert("kendall_tau_lower_bound".to_owned(), "0.91".to_owned());
                }
                if gid == source && !survivors.is_empty() {
                    obs.measured_values
                        .insert("top10_survivor_count".to_owned(), survivors.to_owned());
                }
                if gid == source && !discarded.is_empty() {
                    obs.measured_values
                        .insert("winner_discarded_count".to_owned(), discarded.to_owned());
                }
                part.class_observations.insert("quadruped".to_owned(), obs);
                snap.gates.insert(
                    gid.clone(),
                    make_gate(gid, "M4", "designs", &["NC-2628"], part),
                );
            }
            if let Some(p) = check_part {
                snap.gates.insert(
                    check.to_owned(),
                    make_gate(check, "M3", "fixture", &["NC-2622"], p),
                );
            }
            let Verdict::HeldInPart { mut classes } = verdict_at(bet, &snap, Some("M4")) else {
                panic!("a per-class experiment must produce a class verdict");
            };
            classes.remove("quadruped").expect("quadruped")
        };
    for (survivors, discarded, clause, value, unit) in [
        ("7", "0", "c", "7", "designs"),
        ("8", "1", "b", "1", "count"),
    ] {
        let result = read(experiment, survivors, discarded, Some(fixture.clone()));
        let fired = only_clause(&result);
        assert_eq!(fired.clause_id, clause);
        assert_eq!(fired.source, experiment);
        assert_eq!(fired.measured, value);
        assert_eq!(fired.unit, unit);
    }
    assert!(read(experiment, "8", "0", Some(fixture.clone())).is_held());
    for (survivors, discarded, missing) in [
        ("", "0", "top10_survivor_count"),
        ("8", "", "winner_discarded_count"),
        ("11", "0", "top10_survivor_count"),
        ("7.5", "0", "top10_survivor_count"),
        ("8", "-1", "winner_discarded_count"),
        ("8", "0.5", "winner_discarded_count"),
        ("invalid", "0", "top10_survivor_count"),
    ] {
        let incomplete = read(experiment, survivors, discarded, Some(fixture.clone()));
        assert!(
            matches!(&incomplete, Verdict::Untested { reason }
                if reason.contains(experiment) && reason.contains(missing)),
            "{survivors:?} survivors, {discarded:?} discarded: {incomplete:?}"
        );
    }
    let misplaced = read("GATE-REFLEX-04", "7", "1", Some(fixture.clone()));
    assert!(
        matches!(&misplaced, Verdict::Untested { reason } if reason.contains(experiment)),
        "{misplaced:?}"
    );

    let mut failed = fixture.clone();
    failed.status = GateStatus::Fail;
    let mut missed = fixture.clone();
    missed.controls_caught = Some(false);
    let mut self_certified = fixture.clone();
    self_certified
        .recorded_session
        .clone_from(&fixture.implemented_by);
    let mut future = fixture;
    future.milestone = "M5".to_owned();
    for check_part in [
        None,
        Some(GatePartRecord::default()),
        Some(failed),
        Some(missed),
        Some(self_certified),
        Some(future),
    ] {
        for (survivors, discarded) in [("7", "0"), ("8", "0"), ("8", "1")] {
            let v = read(experiment, survivors, discarded, check_part.clone());
            assert!(
                matches!(&v, Verdict::Untested { reason } if reason.contains(check)),
                "{v:?}"
            );
        }
    }
}

#[test]
fn tournament_classes_and_deciding_sources_are_closed_at_load() {
    let bets = load_live_bets();
    for id in ["BET-13", "BET-14"] {
        let bet = bets.get(id).expect("tournament bet");
        assert_eq!(bet.classes.len(), StratumId::ALL.len());
        for (name, expected) in bet.classes.iter().zip(StratumId::ALL) {
            assert_eq!(
                StratumId::parse(name, "classes").expect("known class"),
                expected
            );
        }
    }
    let live = fs::read_to_string(repo_root().join(BETS_REGISTRY_PATH)).expect("read bets.toml");
    let refused = |from: &str, to: &str| {
        assert!(live.contains(from), "no mutation target: {from}");
        BetRegister::from_bytes(live.replacen(from, to, 1).as_bytes())
            .expect_err(to)
            .to_string()
    };
    let error = refused("\"legged-quad\"", "\"legged-quadruped\"");
    assert!(
        error.contains("BET-13") && error.contains("legged-quadruped"),
        "{error}"
    );
    assert!(
        error.contains(&StratumId::ALL.map(StratumId::as_str).join(", ")),
        "{error}"
    );
    assert!(refused("\"legged-quad\", ", "").contains("one class per registered stratum"));
    assert!(refused("\"legged-biped\"", "\"legged-quad\"").contains("duplicate"));
    let error = refused("source = \"GATE-CORTEX-12\"", "source = \"GATE-CORTEX-21\"");
    assert!(
        error.contains("BET-17") && error.contains("not a deciding gate"),
        "{error}"
    );
    assert!(refused("scope = \"bet\"", "scope = \"all\"").contains("invalid clause scope"));
    assert!(refused("due = \"M7\"", "due = \"M9\"").contains("due milestone"));
    // Match an entire assignment. The registry header also explains `added = true`.
    let added = "\nadded = true\n";
    assert!(refused(added, "\nadded = false\n").contains("old_threshold"));
    assert!(refused(added, "\nadded = true\nold_threshold = \"0\"\n").contains("old_threshold"));
}

#[test]
fn tournament_amendments_precede_measurement_and_preserve_log_recovery() {
    let bets = load_live_bets();
    for (id, amendments) in [("BET-13", 1), ("BET-14", 1), ("BET-17", 2)] {
        let bet = bets.get(id).expect("amended bet");
        assert_eq!(bet.amendments.len(), amendments);
        preregistered(bet, &PreregContext::default()).expect("amendments valid");
        for am in &bet.amendments {
            let cl = bet
                .falsifier
                .iter()
                .find(|c| c.id == am.clause_id)
                .expect("clause");
            assert_eq!(cl.threshold, am.new_threshold);
            assert!(am.reason.contains("ADR-TENFOLD-01"));
            let mut ctx = PreregContext::default();
            ctx.measurement_dates
                .insert(cl.source.clone(), am.date.clone());
            let violations = preregistered(bet, &ctx).expect_err("same-day amendment");
            assert!(
                violations
                    .iter()
                    .any(|v| v.kind == MissingKind::AmendmentAfterMeasurement)
            );
        }
    }
    let bet = bets.get("BET-14").expect("BET-14");
    let recovery = bet
        .falsifier
        .iter()
        .find(|c| c.id == "b")
        .expect("recovery");
    assert!(recovery.description.contains("log scale"));
    for (ratio, ties) in [("0.7999", false), ("0.80", true)] {
        let mut snap = GateSnapshot::default();
        for gid in &bet.deciding_gates {
            let mut p = passing_part("M7", "log recovery", &[]);
            let mut obs = ClassObservation::default();
            if gid == "GATE-TENFOLD-06" {
                obs.measured_values
                    .insert("composed_incumbent_time_ratio".to_owned(), "2".to_owned());
            }
            if gid == &recovery.source {
                obs.measured_values
                    .insert(recovery.quantity.clone(), ratio.to_owned());
            }
            p.class_observations.insert("legged-biped".to_owned(), obs);
            snap.gates
                .insert(gid.clone(), make_gate(gid, "M7", "0.80", &["NC-0001"], p));
        }
        let Verdict::HeldInPart { classes } = verdict_at(bet, &snap, Some("M7")) else {
            panic!("expected recovery verdict by stratum");
        };
        let v = &classes["legged-biped"];
        assert_eq!(v.is_falsified(), ties);
        assert_eq!(v.is_held(), !ties);
        if ties {
            assert_eq!(only_clause(v).source, "GATE-TENFOLD-13");
        }
    }
}

// ============================================================================
// 13. four_without_kill_gate_have_consequence (+ BET-21 empty fallback negative control)
// ============================================================================

#[test]
fn four_without_kill_gate_have_consequence() {
    let bets = load_live_bets();
    let base = bets.base_37_bets();

    let mut no_kill = Vec::new();
    let mut with_consequence = Vec::new();
    for b in &base {
        if b.kill_gates.is_empty() {
            no_kill.push(b.id.as_str());
            assert!(
                !b.no_kill_consequence.trim().is_empty(),
                "{} has no kill gate and must carry non-empty no_kill_consequence",
                b.id
            );
        } else {
            assert!(
                b.no_kill_consequence.trim().is_empty(),
                "{} has kill gate(s) and must not carry no_kill_consequence",
                b.id
            );
        }
        if !b.no_kill_consequence.trim().is_empty() {
            with_consequence.push(b.id.as_str());
        }
    }
    assert_eq!(no_kill, NO_KILL_BET_IDS);
    assert_eq!(with_consequence, NO_KILL_BET_IDS);

    // Negative control: a register in which BET-21's fallback text is empty MUST be rejected.
    let raw = fs::read_to_string(repo_root().join(BETS_REGISTRY_PATH)).expect("read bets.toml");
    let target = "fallback = { text = \"Fixed-n exact confirmation with a hard cap on submissions per campaign; nothing is called qualified until the fallback is in force\", kill_gate = \"\" }";
    assert!(raw.contains(target), "expected BET-21 fallback line");
    let tampered = raw.replacen(target, "fallback = { text = \"\", kill_gate = \"\" }", 1);
    let err = BetRegister::from_bytes(tampered.as_bytes())
        .expect_err("register with empty BET-21 fallback text must be rejected");
    assert_eq!(
        err,
        BetLoadError::EmptyFallback {
            bet_id: "BET-21".to_owned()
        }
    );

    // Also verified directly inside `preregistered`.
    let mut bet21: BetRow = bets.get("BET-21").expect("BET-21").clone();
    bet21.fallback.text.clear();
    let perr = preregistered(&bet21, &PreregContext::default())
        .expect_err("preregistered must reject empty BET-21 fallback text");
    assert!(perr.iter().any(|m| m.kind == MissingKind::MissingFallback));
}

// ============================================================================
// 14. gate_failed_short_of_falsifier
// ============================================================================

#[test]
fn gate_failed_short_of_falsifier() {
    let bets = load_live_bets();
    let bet = bets.get("BET-18").expect("BET-18");

    // (a) Mixed-batch ratio 0.62 -> GATE-PHYLUM-03 `fail`, clause (c) false (0.62 >= 0.50),
    //     KILL-PHYLUM not fired -> GateFailedShort printed `open: gate failed short of the falsifier`.
    let mut snap_short = GateSnapshot::default();
    snap_short.gates.insert(
        "GATE-PHYLUM-02".to_owned(),
        make_gate(
            "GATE-PHYLUM-02",
            "M2",
            "0 mismatches",
            &["NC-0001"],
            passing_part("M2", "0", &[("mixed_cohort_digest_mismatches", "0")]),
        ),
    );
    snap_short.gates.insert(
        "GATE-SPARK-10".to_owned(),
        make_gate(
            "GATE-SPARK-10",
            "M2",
            "<= 8 buckets",
            &["NC-0001"],
            passing_part("M2", "6 buckets", &[("bucket_count_required", "6")]),
        ),
    );
    snap_short.gates.insert(
        "GATE-PHYLUM-03".to_owned(),
        make_gate(
            "GATE-PHYLUM-03",
            "M2",
            "0.70",
            &["NC-0001"],
            GatePartRecord {
                milestone: "M2".to_owned(),
                status: GateStatus::Fail,
                measured: "0.62".to_owned(),
                controls_caught: Some(true),
                measured_values: BTreeMap::from([
                    ("mixed_batch_ratio".to_owned(), "0.62".to_owned()),
                    (
                        "incumbent_loss_both_metrics_flag".to_owned(),
                        "0".to_owned(),
                    ),
                ]),
                ..GatePartRecord::default()
            },
        ),
    );
    snap_short.kills.insert(
        "KILL-PHYLUM".to_owned(),
        kill_record(
            "KILL-PHYLUM",
            "Per-family templates become the engine",
            false,
            &[],
        ),
    );
    snap_short.kills.insert(
        "KILL-BUCKET".to_owned(),
        kill_record(
            "KILL-BUCKET",
            "At most nine padded per-family templates",
            false,
            &[],
        ),
    );

    let v_short = verdict(bet, &snap_short);
    match &v_short {
        Verdict::GateFailedShort { gates } => {
            assert_eq!(gates.len(), 1);
            assert_eq!(gates[0].gate_id, "GATE-PHYLUM-03");
            assert_eq!(gates[0].measured, "0.62");
            assert_eq!(gates[0].gate_threshold, "0.70");
            assert_eq!(gates[0].falsifier_threshold, "0.50");
        }
        other => panic!("expected GateFailedShort at 0.62, got {other:?}"),
    }
    let printed = v_short.display_string();
    assert!(
        printed.starts_with("open: gate failed short of the falsifier"),
        "got: {printed}"
    );
    assert!(printed.contains("GATE-PHYLUM-03"));
    assert!(printed.contains("0.62"));
    assert!(printed.contains("0.70"));
    assert!(printed.contains("0.50"));

    let mut incomplete = snap_short.clone();
    let gate = incomplete.gates.get_mut("GATE-SPARK-10").unwrap();
    gate.parts[0].measured_values.clear();
    assert!(
        matches!(verdict(bet, &incomplete), Verdict::Untested { reason }
        if reason.contains("bucket_count_required is not recorded at GATE-SPARK-10"))
    );
    incomplete.gates.get_mut("GATE-SPARK-10").unwrap().parts[0].status = GateStatus::NotRun;
    assert!(matches!(
        verdict(bet, &incomplete),
        Verdict::Untested { .. }
    ));
    incomplete.kills.get_mut("KILL-PHYLUM").unwrap().fired = true;
    assert!(verdict(bet, &incomplete).is_falsified());

    // (b) At 0.78 with GATE-PHYLUM-03 passing and caught control -> Held.
    let mut snap_held = snap_short.clone();
    snap_held.gates.insert(
        "GATE-PHYLUM-03".to_owned(),
        make_gate(
            "GATE-PHYLUM-03",
            "M2",
            "0.70",
            &["NC-0001"],
            passing_part(
                "M2",
                "0.78",
                &[
                    ("mixed_batch_ratio", "0.78"),
                    ("incumbent_loss_both_metrics_flag", "0"),
                ],
            ),
        ),
    );
    assert_eq!(
        verdict(bet, &snap_held),
        Verdict::Held {
            through: "M2".to_owned()
        }
    );

    // (c) At 0.44 with KILL-PHYLUM fired -> Falsified.
    let mut snap_fail = snap_short;
    let p3 = &mut snap_fail.gates.get_mut("GATE-PHYLUM-03").unwrap().parts[0];
    p3.measured = "0.44".to_owned();
    p3.measured_values
        .insert("mixed_batch_ratio".to_owned(), "0.44".to_owned());
    snap_fail.kills.get_mut("KILL-PHYLUM").unwrap().fired = true;

    let v_fail = verdict(bet, &snap_fail);
    match v_fail {
        Verdict::Falsified {
            clauses,
            kill_gates,
            ..
        } => {
            assert!(
                clauses
                    .iter()
                    .any(|c| c.clause_id == "c" && c.measured == "0.44")
            );
            assert!(kill_gates.contains(&"KILL-PHYLUM".to_owned()));
        }
        other => panic!("expected Falsified at 0.44 + KILL-PHYLUM, got {other:?}"),
    }
}

// ============================================================================
// 15. bet02_per_device_family
// ============================================================================

#[test]
fn bet02_per_device_family() {
    let bets = load_live_bets();
    let bet = bets.get("BET-02").expect("BET-02");

    let mut classes = BTreeMap::new();
    classes.insert(
        "cuda".to_owned(),
        ClassObservation {
            status: Some(GateStatus::Pass),
            controls_caught: Some(true),
            measured_values: BTreeMap::from([
                ("cross_backend_disagreement_ulp".to_owned(), "0".to_owned()),
                ("batch_invariance_mismatches".to_owned(), "0".to_owned()),
            ]),
            ..ClassObservation::default()
        },
    );
    classes.insert(
        "metal".to_owned(),
        ClassObservation {
            status: Some(GateStatus::Fail),
            controls_caught: Some(true),
            measured_values: BTreeMap::from([
                ("cross_backend_disagreement_ulp".to_owned(), "3".to_owned()),
                ("batch_invariance_mismatches".to_owned(), "0".to_owned()),
            ]),
            fired_kill_gates: vec!["KILL-D1".to_owned()],
            ..ClassObservation::default()
        },
    );

    let mut snap = GateSnapshot::default();
    for (gid, ms) in [
        ("GATE-SPARK-01", "M0"),
        ("GATE-SPARK-02", "M2"),
        ("GATE-SPARK-15", "M2"),
        ("GATE-SPARK-16", "M2"),
    ] {
        let mut p = passing_part(ms, "per-device-family", &[]);
        p.class_observations = classes.clone();
        snap.gates.insert(
            gid.to_owned(),
            make_gate(gid, ms, "D1 bit-equal", &["NC-0001"], p),
        );
    }
    snap.kills.insert(
        "KILL-D1".to_owned(),
        kill_record(
            "KILL-D1",
            "That family is class D2 for itself and D3 against others",
            false,
            &["metal"],
        ),
    );

    let v = verdict(bet, &snap);
    match v {
        Verdict::HeldInPart { classes: map } => {
            assert!(
                matches!(map.get("cuda"), Some(Verdict::Held { .. })),
                "cuda bit-equal must be Held, got {:?}",
                map.get("cuda")
            );
            match map.get("metal") {
                Some(Verdict::Falsified {
                    clauses,
                    kill_gates,
                    ..
                }) => {
                    assert!(clauses.iter().any(|c| c.measured == "3"));
                    assert!(kill_gates.contains(&"KILL-D1".to_owned()));
                }
                other => panic!("metal 3 ulp + KILL-D1 must be Falsified, got {other:?}"),
            }
        }
        other => panic!("expected HeldInPart for BET-02, got {other:?}"),
    }
}

// ============================================================================
// 16. Per-bet special readings: BET-12 (3 branches), BET-14, BET-34, BET-04
// ============================================================================

#[test]
fn special_bet_readings_bet12_bet14_bet34_bet04() {
    let bets = load_live_bets();

    // BET-12: three branches of GATE-PROG-SCHEDULE (theta = 10.5 weeks).
    let bet12 = bets.get("BET-12").expect("BET-12");
    let make_bet12_snap = |t: &str, bq: &str, bn: &str, causes: &str| {
        let mut snap = GateSnapshot::default();
        let mut p = passing_part("M1", &format!("T={t}, B_q={bq}"), &[]);
        p.schedule = Some(ScheduleReading {
            elapsed_weeks: t.to_owned(),
            qualifying_blocked_weeks: bq.to_owned(),
            non_qualifying_blocked_weeks: bn.to_owned(),
            slip_causes: causes.to_owned(),
        });
        snap.gates.insert(
            "GATE-PROG-SCHEDULE".to_owned(),
            make_gate("GATE-PROG-SCHEDULE", "M1", "<= 10.5 weeks", &[], p),
        );
        snap
    };
    // Branch 1: T = 9.5 <= 10.5 -> Held
    assert_eq!(
        verdict(bet12, &make_bet12_snap("9.5", "0", "0", "")),
        Verdict::Held {
            through: "M1".to_owned()
        }
    );
    // Branch 2: T = 12.0 > 10.5 and T - B_q = 9.0 <= 10.5 -> Falsified
    assert!(matches!(
        verdict(bet12, &make_bet12_snap("12.0", "3.0", "0", "")),
        Verdict::Falsified { .. }
    ));
    // Branch 3: T = 12.0 > 10.5 and T - B_q = 11.0 > 10.5 -> Held with recorded slip
    assert!(matches!(
        verdict(bet12, &make_bet12_snap("12.0", "1.0", "2.0", "own-work")),
        Verdict::Held { ref through } if through.contains("own-work")
    ));

    // BET-14: stratum where engine advantage over ablation arm is not established -> Untested.
    let bet14 = bets.get("BET-14").expect("BET-14");
    let mut snap14 = GateSnapshot::default();
    let mut obs14 = BTreeMap::new();
    obs14.insert(
        "wheeled".to_owned(),
        ClassObservation {
            status: Some(GateStatus::Pass),
            controls_caught: Some(true),
            advantage_not_established: true,
            ..ClassObservation::default()
        },
    );
    for gid in ["GATE-TENFOLD-06", "GATE-TENFOLD-07", "GATE-TENFOLD-13"] {
        let mut p = passing_part("M3", "mixed", &[]);
        p.class_observations = obs14.clone();
        snap14.gates.insert(
            gid.to_owned(),
            make_gate(gid, "M3", "recovery < 0.8", &["NC-0001"], p),
        );
    }
    let v14 = verdict(bet14, &snap14);
    assert!(!v14.is_held() && !v14.is_falsified());

    // BET-34: per robot class with referee battery completion < 0.90 -> Falsified for that class only.
    let bet34 = bets.get("BET-34").expect("BET-34");
    let mut obs34 = BTreeMap::new();
    obs34.insert(
        "quadruped".to_owned(),
        ClassObservation {
            status: Some(GateStatus::Pass),
            controls_caught: Some(true),
            measured_values: BTreeMap::from([
                ("referee_battery_completion".to_owned(), "0.96".to_owned()),
                (
                    "sampled_referee_coverage_fraction".to_owned(),
                    "0.005".to_owned(),
                ),
            ]),
            ..ClassObservation::default()
        },
    );
    obs34.insert(
        "humanoid".to_owned(),
        ClassObservation {
            status: Some(GateStatus::Fail),
            controls_caught: Some(true),
            measured_values: BTreeMap::from([
                ("referee_battery_completion".to_owned(), "0.84".to_owned()),
                (
                    "sampled_referee_coverage_fraction".to_owned(),
                    "0.005".to_owned(),
                ),
            ]),
            ..ClassObservation::default()
        },
    );
    let mut snap34 = GateSnapshot::default();
    for gid in ["GATE-FID-03", "GATE-FID-07"] {
        let mut p = passing_part("M2", "per-class", &[]);
        p.class_observations = obs34.clone();
        snap34.gates.insert(
            gid.to_owned(),
            make_gate(gid, "M2", ">= 0.90", &["NC-0001"], p),
        );
    }
    match verdict(bet34, &snap34) {
        Verdict::HeldInPart { classes } => {
            assert!(matches!(
                classes.get("quadruped"),
                Some(Verdict::Held { .. })
            ));
            assert!(matches!(
                classes.get("humanoid"),
                Some(Verdict::Falsified { .. })
            ));
        }
        other => panic!("expected HeldInPart for BET-34, got {other:?}"),
    }

    // BET-04: rolling while KILL-FSIM is open.
    assert!(bets.get("BET-04").expect("BET-04").rolling);
    assert!(
        bets.due_at_with_rolling("M4", true)
            .iter()
            .any(|b| b.id == "BET-04")
    );
    assert!(
        !bets
            .due_at_with_rolling("M4", false)
            .iter()
            .any(|b| b.id == "BET-04")
    );
    let _ = verdict_at(bet12, &GateSnapshot::default(), Some("M0"));
}

// ============================================================================
// 17. Negative control: decision record rejects self-certification
// ============================================================================

#[test]
fn decision_record_rejects_self_certification() {
    let bets = load_live_bets();
    let bet = bets.get("BET-01").expect("BET-01");
    let mut input = DecisionRecordInput {
        bet_id: "BET-01".to_owned(),
        milestone: "M2".to_owned(),
        date: "2026-12-15".to_owned(),
        reviewer_session: "session:builder-alpha".to_owned(),
        implemented_by: "session:builder-alpha, session:builder-beta".to_owned(),
        verdict: Verdict::Held {
            through: "M2".to_owned(),
        },
        clause_readings: Vec::new(),
        arm_results: vec!["ratio 1.12x".to_owned()],
        controls_caught: vec!["planted-2x-slowdown".to_owned()],
        fallback_in_force: String::new(),
        response_in_force: String::new(),
        changed_wordings_and_goals: Vec::new(),
        beads_stopped: Vec::new(),
        beads_started: Vec::new(),
    };

    let err = validate_decision_record(bet, &input)
        .expect_err("self-certified decision record MUST be rejected");
    assert!(
        matches!(err, DecisionRecordError::SelfCertification { .. }),
        "expected SelfCertification, got {err:?}"
    );

    // Fresh non-implementer reviewer succeeds.
    input.reviewer_session = "session:independent-auditor".to_owned();
    validate_decision_record(bet, &input).expect("fresh reviewer passes");
}

// ============================================================================
// 18. CLI status/check + live README bets table exact match
// ============================================================================

#[test]
fn cli_status_json_and_live_readme_bets_table_match() {
    let root = repo_root();
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let args: Vec<String> = [
        "status",
        "--root",
        root.to_str().expect("utf8 root"),
        "--json",
    ]
    .into_iter()
    .map(ToOwned::to_owned)
    .collect();
    run_cli(&args, &mut stdout, &mut stderr).expect("bets status --json must succeed");
    assert!(
        stderr.is_empty(),
        "unexpected stderr: {}",
        String::from_utf8_lossy(&stderr)
    );

    let adm = admit(&stdout, &Limits::default()).expect("strict canonical JSON");
    assert_eq!(
        adm.value().get("ok").and_then(|v| v.value.as_bool()),
        Some(true)
    );
    assert_eq!(
        adm.value().get("schema").and_then(|v| v.value.as_str()),
        Some("frob.bets.status/1")
    );
    let summary = &adm.value().get("summary").expect("summary object").value;
    assert_eq!(
        summary.get("base_37").and_then(|v| v.as_int53().ok()),
        Some(37)
    );
    assert_eq!(
        summary.get("thesis").and_then(|v| v.as_int53().ok()),
        Some(3)
    );
    assert_eq!(
        summary.get("no_kill").and_then(|v| v.as_int53().ok()),
        Some(4)
    );
    let expected_total = load_live_bets().all_bets().len() as i64;
    assert_eq!(
        summary.get("total").and_then(|v| v.as_int53().ok()),
        Some(expected_total)
    );
    assert_eq!(
        summary.get("untested").and_then(|v| v.as_int53().ok()),
        Some(expected_total)
    );

    // Verify README.md `<!-- bets:begin -->..<!-- bets:end -->` equals generator output byte-for-byte.
    let readme = fs::read_to_string(Path::new(&root).join("README.md")).expect("read README.md");
    let (_, actual_block, _, _) =
        split_readme_bets_block(&readme).expect("README.md must carry bets markers");
    let expected_block = render_readme_bets_table(
        &status_report(&load_live_bets(), &load_live_gates(), None, None),
        false,
    );
    assert_eq!(
        actual_block, expected_block,
        "README.md bets block must equal render_readme_bets_table output byte-for-byte"
    );
}
