#![deny(unsafe_code)]

//! Unit tests and E2E helper entrypoints for the all-controls matrix (`N38b-09`,
//! `GATE-GAUNT-01`, §38.15, §38.11, §38.14, §40.1).
//!
//! Covers every named test in the `N38b-09` test plan:
//! - `matrix_from_outcomes` (including live-dependency +1 proof and D0/D3 determinism)
//! - `full_matrix_passes`
//! - `obligation_not_counted_as_caught`
//! - `stale_blocks`
//! - `selection_by_milestone`
//! - `interrupted_run_resumes`
//! - `ritual_run_rejected`
//! - `not_yet_due_counted_apart`
//! - `gate_entry_reads_matrix`

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::control_matrix::{
    ControlMatrix, CrateGroup, GroupCoverage, GroupOutput, MatrixBuildInput, NotYetDuePair,
    ObligationPair, PLANT_DETACH_CONTROL, PLANT_NOOP_CONTROL, PairOutcome, PlantCheckRecord,
    ReceiptRef, both_plants_caught, build_matrix, default_matrix_path, evaluate_matrix,
    extend_g1_table, matrices_deterministic_equal, pairs_from_receipt, plan_crate_groups,
    run_crate_groups_with_checkpoint, select_gates_for_milestone, verify_matrix_and_receipts,
};
use frob_conformance::control_runner::{
    ControlEval, ControlRunnerConfig, ControlStatus, run_controls_for_gate,
};
use frob_conformance::gates_v0::{GATES_PATH, GateRegistry, parse_milestone_num};
use frob_conformance::reasons::workspace_root;
use frob_conformance::tiers::receipt::{
    GAUNTLET_RECEIPT_SCHEMA, GauntletReceipt, ReceiptControl, ReceiptCounts, ReceiptEntry,
    ReceiptGate, read_and_verify_receipt, write_receipt,
};
use frob_conformance::tiers::{
    ControlRunOutcome, DeviceAvailability, Milestone, RunOptions, Site, Tier, builtins, g1,
    run_tier,
};
use frob_core::evidence::DetClass;
use frob_core::testkit::GateOutcome;
use frob_core::testkit::registry::{ControlState, Controls};

#[path = "support/g1_table.rs"]
pub mod g1_table;

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn scratch_dir(label: &str) -> PathBuf {
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = base
        .join("frob-control-matrix")
        .join(format!("{label}-{}-{nanos}-{seq}", std::process::id()));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn six_pairs(missed_last: bool) -> Vec<PairOutcome> {
    vec![
        PairOutcome::new("NC-0101", "GATE-FIX-01", ControlRunOutcome::Caught)
            .with_crate_group("frob-core")
            .with_determinism("D0"),
        PairOutcome::new("NC-0102", "GATE-FIX-01", ControlRunOutcome::Caught)
            .with_crate_group("frob-core")
            .with_determinism("D0"),
        PairOutcome::new("NC-0103", "GATE-FIX-01", ControlRunOutcome::Caught)
            .with_crate_group("frob-core")
            .with_determinism("D0"),
        PairOutcome::new("NC-0101", "GATE-FIX-02", ControlRunOutcome::Caught)
            .with_crate_group("frob-core")
            .with_determinism("D0"),
        PairOutcome::new("NC-0102", "GATE-FIX-02", ControlRunOutcome::Caught)
            .with_crate_group("frob-core")
            .with_determinism("D0"),
        PairOutcome::new(
            "NC-0103",
            "GATE-FIX-02",
            if missed_last {
                ControlRunOutcome::Missed
            } else {
                ControlRunOutcome::Caught
            },
        )
        .with_crate_group("frob-core")
        .with_determinism("D0"),
    ]
}

fn fixture_input(pairs: Vec<PairOutcome>) -> MatrixBuildInput {
    MatrixBuildInput {
        milestone: Milestone::M1,
        seed: 0,
        selected_gates: vec!["GATE-FIX-01".to_owned(), "GATE-FIX-02".to_owned()],
        pass_gates: vec!["GATE-FIX-01".to_owned(), "GATE-FIX-02".to_owned()],
        raw_pairs: pairs,
        extra_not_yet_due: Vec::new(),
        extra_obligations: Vec::new(),
        receipts: Vec::new(),
        coverage: GroupCoverage::full(1),
        plants: both_plants_caught(),
        suspects_undisposed: 0,
    }
}

fn sample_step3_receipt(
    tier: Tier,
    gate_id: &str,
    controls: &[(&str, ControlRunOutcome)],
) -> GauntletReceipt {
    let any_bad = controls
        .iter()
        .any(|(_, o)| *o != ControlRunOutcome::Caught);
    GauntletReceipt {
        schema: GAUNTLET_RECEIPT_SCHEMA.to_owned(),
        tier,
        filter: gate_id.to_owned(),
        commit: "0000000000000000000000000000000000000000".to_owned(),
        dirty: false,
        toolchain: "nightly-2026-08-31".to_owned(),
        fingerprint: "0".repeat(64),
        seed: 0,
        profile: "debug".to_owned(),
        started: "2026-11-25T00:00:00.000Z".to_owned(),
        wall_ms: 1,
        entries: vec![ReceiptEntry {
            id: format!("ka:{gate_id}@host"),
            site: Site::Host,
            outcome: "pass".to_owned(),
            measured: None,
            first_diff: None,
            determinism: Some(DetClass::D0Exact),
            synthetic: false,
            reduced: None,
        }],
        controls: controls
            .iter()
            .map(|(cid, outcome)| ReceiptControl {
                id: (*cid).to_owned(),
                gate: gate_id.to_owned(),
                outcome: *outcome,
            })
            .collect(),
        gates: vec![ReceiptGate {
            id: gate_id.to_owned(),
            line: if any_bad { "fail" } else { "pass" }.to_owned(),
            reduced: None,
        }],
        counts: ReceiptCounts {
            pass: 1,
            ..ReceiptCounts::default()
        },
        session: "fixture-step3".to_owned(),
        stack_receipt: frob_core::stack::BUILT_UNDER.receipt.to_string(),
        stack_dev: frob_core::stack::BUILT_UNDER.dev,
        build_identity: frob_core::stack::BUILD_IDENTITY_MODE.to_owned(),
        planted: None,
    }
}

// ============================================================================
// 1. matrix_from_outcomes (+ live-dependency +1 proof + D0/D3 determinism)
// ============================================================================

#[test]
fn matrix_from_outcomes() {
    // Known answer: 3 controls x 2 pass gates with 1 missed => (5, 6, 1).
    let matrix = build_matrix(fixture_input(six_pairs(true)));
    assert_eq!(matrix.triple.as_tuple(), (5, 6, 1));
    assert!(!matrix.triple.meets_threshold());

    let verdict = evaluate_matrix(&matrix);
    assert!(!verdict.ok, "missed pair must fail evaluation");
    assert!(
        verdict.issues.iter().any(|i| {
            i.reason == "missed"
                && i.gate_id.as_deref() == Some("GATE-FIX-02")
                && i.control_id.as_deref() == Some("NC-0103")
        }),
        "verdict must name the missed (control, gate) pair: {:?}",
        verdict.issues
    );

    // Canonical D0 roundtrip & determinism: two builds on one machine are byte-identical.
    let mut rev_pairs = six_pairs(true);
    rev_pairs.reverse();
    let matrix_reversed_input = build_matrix(fixture_input(rev_pairs));
    let b1 = matrix.to_canonical_bytes().expect("canon 1");
    let b2 = matrix_reversed_input.to_canonical_bytes().expect("canon 2");
    assert_eq!(b1, b2, "D0 matrix must be input-order invariant");
    let decoded = ControlMatrix::from_canonical_bytes(b1.as_bytes()).expect("decode canon");
    assert_eq!(decoded, matrix);

    // Live-dependency proof: adding 1 control to 1 gate raises pairs_total by exactly 1.
    let mut plus_one_pairs = six_pairs(true);
    plus_one_pairs.push(
        PairOutcome::new("NC-0104", "GATE-FIX-01", ControlRunOutcome::Caught)
            .with_crate_group("frob-core")
            .with_determinism("D0"),
    );
    let plus_one = build_matrix(fixture_input(plus_one_pairs));
    assert_eq!(
        plus_one.triple.pairs_total,
        matrix.triple.pairs_total + 1,
        "adding one control to one gate must raise pairs_total by exactly 1"
    );
    assert_eq!(plus_one.triple.as_tuple(), (6, 7, 1));

    // D3 determinism comparison: D3 rows compare outcome (caught/missed), not receipt digest.
    let d3_a = build_matrix(fixture_input(vec![
        PairOutcome::new("NC-0201", "GATE-FIX-01", ControlRunOutcome::Caught)
            .with_determinism("D3")
            .with_receipt("target/gauntlet/receipts/aaaa.json"),
        PairOutcome::new("NC-0202", "GATE-FIX-02", ControlRunOutcome::Caught)
            .with_determinism("D3")
            .with_receipt("target/gauntlet/receipts/bbbb.json"),
    ]));
    let d3_b = build_matrix(fixture_input(vec![
        PairOutcome::new("NC-0201", "GATE-FIX-01", ControlRunOutcome::Caught)
            .with_determinism("D3")
            .with_receipt("target/gauntlet/receipts/cccc.json"),
        PairOutcome::new("NC-0202", "GATE-FIX-02", ControlRunOutcome::Caught)
            .with_determinism("D3")
            .with_receipt("target/gauntlet/receipts/dddd.json"),
    ]));
    assert!(
        matrices_deterministic_equal(&d3_a, &d3_b).is_ok(),
        "D3 rows with identical outcomes must agree despite differing receipt digests"
    );
    let d3_flipped = build_matrix(fixture_input(vec![
        PairOutcome::new("NC-0201", "GATE-FIX-01", ControlRunOutcome::Caught)
            .with_determinism("D3")
            .with_receipt("target/gauntlet/receipts/aaaa.json"),
        PairOutcome::new("NC-0202", "GATE-FIX-02", ControlRunOutcome::Missed)
            .with_determinism("D3")
            .with_receipt("target/gauntlet/receipts/bbbb.json"),
    ]));
    assert!(
        matrices_deterministic_equal(&d3_a, &d3_flipped).is_err(),
        "D3 rows with differing caught/missed outcomes must fail determinism comparison"
    );
}

// ============================================================================
// 2. full_matrix_passes
// ============================================================================

#[test]
fn full_matrix_passes() {
    let matrix = build_matrix(fixture_input(six_pairs(false)));
    assert_eq!(matrix.triple.as_tuple(), (6, 6, 0));
    assert!(matrix.triple.meets_threshold());

    let verdict = evaluate_matrix(&matrix);
    assert!(
        verdict.ok && verdict.issues.is_empty(),
        "full (6, 6, 0) matrix must pass cleanly, got: {:?}",
        verdict.issues
    );
}

// ============================================================================
// 3. obligation_not_counted_as_caught
// ============================================================================

#[test]
fn obligation_not_counted_as_caught() {
    // Pass gate whose only control is an `obligation`: never counted as caught,
    // pass_rows_without_caught_control increments to 1, and verdict blocks with `no-control`.
    let ob_only = build_matrix(MatrixBuildInput {
        milestone: Milestone::M0,
        seed: 0,
        selected_gates: vec!["GATE-PASS-OB".to_owned()],
        pass_gates: vec!["GATE-PASS-OB".to_owned()],
        raw_pairs: vec![PairOutcome::new(
            "NC-0900",
            "GATE-PASS-OB",
            ControlRunOutcome::Obligation,
        )],
        extra_not_yet_due: Vec::new(),
        extra_obligations: Vec::new(),
        receipts: Vec::new(),
        coverage: GroupCoverage::full(1),
        plants: both_plants_caught(),
        suspects_undisposed: 0,
    });
    assert_eq!(ob_only.triple.pairs_caught, 0);
    assert_eq!(ob_only.triple.pairs_total, 0);
    assert_eq!(ob_only.triple.pass_rows_without_caught_control, 1);
    assert_eq!(
        ob_only.obligations,
        vec![ObligationPair {
            control_id: "NC-0900".to_owned(),
            gate_id: "GATE-PASS-OB".to_owned(),
        }]
    );
    let verdict = evaluate_matrix(&ob_only);
    assert!(!verdict.ok, "obligation-only pass gate must fail");
    assert!(
        verdict
            .issues
            .iter()
            .any(|i| { i.reason == "no-control" && i.gate_id.as_deref() == Some("GATE-PASS-OB") }),
        "must report no-control on obligation-only pass gate: {:?}",
        verdict.issues
    );

    // Mixed: one passing gate with a caught control + one not-run gate with an obligation.
    // The obligation must stay in `obligations` and never increment `pairs_caught`.
    let mixed = build_matrix(MatrixBuildInput {
        milestone: Milestone::M0,
        seed: 0,
        selected_gates: vec!["GATE-PASS-OK".to_owned(), "GATE-NOTRUN-OB".to_owned()],
        pass_gates: vec!["GATE-PASS-OK".to_owned()],
        raw_pairs: vec![
            PairOutcome::new("NC-0901", "GATE-PASS-OK", ControlRunOutcome::Caught),
            PairOutcome::new("NC-0902", "GATE-NOTRUN-OB", ControlRunOutcome::Obligation),
        ],
        extra_not_yet_due: Vec::new(),
        extra_obligations: Vec::new(),
        receipts: Vec::new(),
        coverage: GroupCoverage::full(1),
        plants: both_plants_caught(),
        suspects_undisposed: 0,
    });
    assert_eq!(mixed.triple.as_tuple(), (1, 1, 0));
    assert_eq!(mixed.obligations.len(), 1);
    assert_eq!(mixed.obligations[0].control_id, "NC-0902");
    assert!(evaluate_matrix(&mixed).ok);
}

// ============================================================================
// 4. stale_blocks
// ============================================================================

#[test]
fn stale_blocks() {
    let mut pairs = six_pairs(false);
    pairs[2].outcome = ControlRunOutcome::Stale;
    pairs[2].detail = Some("mutation feature removed or fixture missing".to_owned());

    let matrix = build_matrix(fixture_input(pairs));
    assert_eq!(matrix.triple.as_tuple(), (5, 6, 1));

    let verdict = evaluate_matrix(&matrix);
    assert!(!verdict.ok, "stale control must block matrix verdict");
    assert!(
        verdict.issues.iter().any(|i| {
            i.reason == "stale"
                && i.gate_id.as_deref() == Some("GATE-FIX-01")
                && i.control_id.as_deref() == Some("NC-0103")
        }),
        "verdict must name reason=stale, gate, and control: {:?}",
        verdict.issues
    );
}

// ============================================================================
// 5. selection_by_milestone
// ============================================================================

#[test]
fn selection_by_milestone() {
    let doc = r#"schema = "frob.gates/1"

[[gate]]
id = "GATE-M0-DUE"
claim = "known-answer"
claim_id = "INV-M0"
section = "38.1"
threshold = "ok"
milestone = "M0"
tier = ["G0:host"]
controls = ["NC-0001"]

[[gate.part]]
milestone = "M0"
status = "not-run"
measured = ""
evidence = []
recorded = { date = "", session = "", implemented_by = "" }

[[gate]]
id = "GATE-M1-DUE"
claim = "known-answer"
claim_id = "INV-M1"
section = "38.1"
threshold = "ok"
milestone = "M1"
tier = ["G1:host"]
controls = ["NC-0002"]

[[gate.part]]
milestone = "M1"
status = "not-run"
measured = ""
evidence = []
recorded = { date = "", session = "", implemented_by = "" }

[[gate]]
id = "GATE-M3-NOTRUN"
claim = "known-answer"
claim_id = "INV-M3"
section = "38.1"
threshold = "ok"
milestone = "M3"
tier = ["G2:host"]
controls = ["NC-0003"]

[[gate.part]]
milestone = "M3"
status = "not-run"
measured = ""
evidence = []
recorded = { date = "", session = "", implemented_by = "" }

[[gate]]
id = "GATE-M3-PASS"
claim = "known-answer"
claim_id = "INV-M3-P"
section = "38.1"
threshold = "ok"
milestone = "M3"
tier = ["G1:host"]
controls = []

[[gate.part]]
milestone = "M3"
status = "pass"
measured = "ok"
evidence = ["ev"]
recorded = { date = "2026-11-24", session = "s1", implemented_by = "a1" }
"#;
    let reg = GateRegistry::parse_str(doc, GATES_PATH).expect("parse fixture gates.toml");

    let sel_m1 = select_gates_for_milestone(&reg, Milestone::M1);
    assert_eq!(
        sel_m1.gate_ids(),
        vec!["GATE-M0-DUE", "GATE-M1-DUE", "GATE-M3-PASS"],
        "M1 must select M0, M1, and the M3 pass row, and nothing else"
    );
    assert_eq!(sel_m1.pass_gate_ids(), vec!["GATE-M3-PASS"]);
    assert_eq!(sel_m1.pass_gates_with_zero_controls, vec!["GATE-M3-PASS"]);

    let sel_m0 = select_gates_for_milestone(&reg, Milestone::M0);
    assert_eq!(sel_m0.gate_ids(), vec!["GATE-M0-DUE", "GATE-M3-PASS"]);

    let sel_m3 = select_gates_for_milestone(&reg, Milestone::M3);
    assert_eq!(
        sel_m3.gate_ids(),
        vec![
            "GATE-M0-DUE",
            "GATE-M1-DUE",
            "GATE-M3-NOTRUN",
            "GATE-M3-PASS"
        ]
    );
}

// ============================================================================
// 6. interrupted_run_resumes
// ============================================================================

#[test]
fn interrupted_run_resumes() {
    let dir = scratch_dir("checkpoint-resume");
    let cp_path = dir.join("checkpoint_M1.json");

    let groups = vec![
        CrateGroup {
            name: "frob-core".to_owned(),
            tier_gates: vec![("g0_laws".to_owned(), "GATE-GRP-1".to_owned())],
            pairs: vec![
                ("NC-0301".to_owned(), "GATE-GRP-1".to_owned()),
                ("NC-0302".to_owned(), "GATE-GRP-1".to_owned()),
            ],
        },
        CrateGroup {
            name: "frob-kernel".to_owned(),
            tier_gates: vec![("g1_known_answers".to_owned(), "GATE-GRP-2".to_owned())],
            pairs: vec![
                ("NC-0303".to_owned(), "GATE-GRP-2".to_owned()),
                ("NC-0304".to_owned(), "GATE-GRP-2".to_owned()),
            ],
        },
        CrateGroup {
            name: "frob-lie".to_owned(),
            tier_gates: vec![("g3_metamorphic".to_owned(), "GATE-GRP-3".to_owned())],
            pairs: vec![
                ("NC-0305".to_owned(), "GATE-GRP-3".to_owned()),
                ("NC-0306".to_owned(), "GATE-GRP-3".to_owned()),
            ],
        },
    ];

    let mut run_counts: BTreeMap<String, usize> = BTreeMap::new();

    // First invocation: stopped after 2 of 3 crate groups.
    let part1 =
        run_crate_groups_with_checkpoint(&cp_path, Milestone::M1, 0, &groups, Some(2), |grp| {
            *run_counts.entry(grp.name.clone()).or_insert(0) += 1;
            let pairs = grp
                .pairs
                .iter()
                .map(|(cid, gid)| {
                    PairOutcome::new(cid.clone(), gid.clone(), ControlRunOutcome::Caught)
                        .with_crate_group(grp.name.clone())
                })
                .collect();
            Ok(GroupOutput {
                pairs,
                ..GroupOutput::default()
            })
        })
        .expect("first partial run");

    let wrong_seed =
        run_crate_groups_with_checkpoint(&cp_path, Milestone::M1, 1, &groups, None, |_| {
            panic!("a different seed must be rejected before running another group")
        });
    assert!(
        wrong_seed
            .expect_err("mixed seeds")
            .to_string()
            .contains("seed"),
        "the checkpoint refusal should identify the seed"
    );

    assert_eq!(part1.executed_this_run, vec!["frob-core", "frob-kernel"]);
    assert_eq!(part1.coverage.format_ratio(), "2/3");
    assert!(!part1.coverage.is_complete());

    // Interrupted matrix MUST report pairs_total of ONLY the 2 groups run (4, never 6)
    // and fail evaluation with incomplete-coverage.
    let partial_matrix = build_matrix(MatrixBuildInput {
        milestone: Milestone::M1,
        seed: 0,
        selected_gates: vec![
            "GATE-GRP-1".to_owned(),
            "GATE-GRP-2".to_owned(),
            "GATE-GRP-3".to_owned(),
        ],
        pass_gates: vec!["GATE-GRP-1".to_owned(), "GATE-GRP-2".to_owned()],
        raw_pairs: part1.checkpoint.pairs.clone(),
        extra_not_yet_due: part1.checkpoint.not_yet_due.clone(),
        extra_obligations: part1.checkpoint.obligations.clone(),
        receipts: part1.checkpoint.receipts.clone(),
        coverage: part1.coverage,
        plants: both_plants_caught(),
        suspects_undisposed: 0,
    });
    assert_eq!(partial_matrix.triple.pairs_total, 4);
    assert_eq!(partial_matrix.triple.pairs_caught, 4);
    assert_eq!(partial_matrix.coverage.format_ratio(), "2/3");
    let partial_verdict = evaluate_matrix(&partial_matrix);
    assert!(!partial_verdict.ok, "2/3 interrupted run must not pass");
    assert!(
        partial_verdict
            .issues
            .iter()
            .any(|i| i.reason == "incomplete-coverage" && i.detail.contains("2/3")),
        "interrupted verdict must name coverage 2/3: {:?}",
        partial_verdict.issues
    );

    // Second invocation: resumes at group 3 and re-runs NEITHER finished group.
    let part2 =
        run_crate_groups_with_checkpoint(&cp_path, Milestone::M1, 0, &groups, None, |grp| {
            *run_counts.entry(grp.name.clone()).or_insert(0) += 1;
            let pairs = grp
                .pairs
                .iter()
                .map(|(cid, gid)| {
                    PairOutcome::new(cid.clone(), gid.clone(), ControlRunOutcome::Caught)
                        .with_crate_group(grp.name.clone())
                })
                .collect();
            Ok(GroupOutput {
                pairs,
                ..GroupOutput::default()
            })
        })
        .expect("resumed completion run");

    assert_eq!(
        part2.executed_this_run,
        vec!["frob-lie"],
        "resume must execute ONLY the unfinished third group"
    );
    assert_eq!(run_counts.get("frob-core"), Some(&1));
    assert_eq!(run_counts.get("frob-kernel"), Some(&1));
    assert_eq!(run_counts.get("frob-lie"), Some(&1));
    assert_eq!(part2.coverage.format_ratio(), "3/3");
    assert!(part2.coverage.is_complete());

    let final_matrix = build_matrix(MatrixBuildInput {
        milestone: Milestone::M1,
        seed: 0,
        selected_gates: vec![
            "GATE-GRP-1".to_owned(),
            "GATE-GRP-2".to_owned(),
            "GATE-GRP-3".to_owned(),
        ],
        pass_gates: vec![
            "GATE-GRP-1".to_owned(),
            "GATE-GRP-2".to_owned(),
            "GATE-GRP-3".to_owned(),
        ],
        raw_pairs: part2.checkpoint.pairs,
        extra_not_yet_due: part2.checkpoint.not_yet_due,
        extra_obligations: part2.checkpoint.obligations,
        receipts: part2.checkpoint.receipts,
        coverage: part2.coverage,
        plants: both_plants_caught(),
        suspects_undisposed: 0,
    });
    assert_eq!(final_matrix.triple.as_tuple(), (6, 6, 0));
    assert!(evaluate_matrix(&final_matrix).ok);
}

// ============================================================================
// 7. ritual_run_rejected
// ============================================================================

#[test]
fn ritual_run_rejected() {
    // Even with a clean (6, 6, 0) matrix, an uncaught or missing plant is rejected.
    for (label, plants) in [
        (
            "detach-uncaught",
            vec![
                PlantCheckRecord::uncaught(PLANT_DETACH_CONTROL, "escaped"),
                PlantCheckRecord::caught(PLANT_NOOP_CONTROL),
            ],
        ),
        (
            "noop-uncaught",
            vec![
                PlantCheckRecord::caught(PLANT_DETACH_CONTROL),
                PlantCheckRecord::uncaught(PLANT_NOOP_CONTROL, "escaped"),
            ],
        ),
        ("no-plants-recorded", Vec::new()),
    ] {
        let mut input = fixture_input(six_pairs(false));
        input.plants = plants;
        let matrix = build_matrix(input);
        assert_eq!(matrix.triple.as_tuple(), (6, 6, 0));
        let verdict = evaluate_matrix(&matrix);
        assert!(
            !verdict.ok,
            "{label}: ritual run with uncaught/missing plant must be rejected"
        );
        assert!(
            verdict
                .issues
                .iter()
                .any(|i| i.reason == "ritual-run-rejected"),
            "{label}: expected reason=ritual-run-rejected, got {:?}",
            verdict.issues
        );
    }
}

// ============================================================================
// 8. not_yet_due_counted_apart
// ============================================================================

#[test]
fn not_yet_due_counted_apart() {
    let mut pairs = six_pairs(false);
    pairs.push(
        PairOutcome::new("NC-0777", "GATE-FIX-01", ControlRunOutcome::NotYetDue).with_due("M2"),
    );
    let matrix = build_matrix(fixture_input(pairs));

    assert_eq!(
        matrix.triple.as_tuple(),
        (6, 6, 0),
        "M2 control run for M1 must change neither pairs_caught nor pairs_total"
    );
    assert_eq!(
        matrix.not_yet_due,
        vec![NotYetDuePair {
            control_id: "NC-0777".to_owned(),
            gate_id: "GATE-FIX-01".to_owned(),
            due: "M2".to_owned(),
        }]
    );
    assert!(evaluate_matrix(&matrix).ok);
}

// ============================================================================
// 9. gate_entry_reads_matrix
// ============================================================================

fn write_fixture_workspace_matrix(
    ws: &Path,
    missed_last: bool,
    tamper_receipt_byte: bool,
) -> PathBuf {
    let receipts_dir = ws.join("target/gauntlet/receipts");
    let r1 = sample_step3_receipt(
        Tier::G0Laws,
        "GATE-FIX-01",
        &[
            ("NC-0101", ControlRunOutcome::Caught),
            ("NC-0102", ControlRunOutcome::Caught),
            ("NC-0103", ControlRunOutcome::Caught),
        ],
    );
    let r2 = sample_step3_receipt(
        Tier::G1KnownAnswers,
        "GATE-FIX-02",
        &[
            ("NC-0101", ControlRunOutcome::Caught),
            ("NC-0102", ControlRunOutcome::Caught),
            (
                "NC-0103",
                if missed_last {
                    ControlRunOutcome::Missed
                } else {
                    ControlRunOutcome::Caught
                },
            ),
        ],
    );
    let (p1, h1) = write_receipt(&receipts_dir, &r1).expect("write r1");
    let (p2, h2) = write_receipt(&receipts_dir, &r2).expect("write r2");

    let rel1 = p1
        .strip_prefix(ws)
        .expect("relative r1")
        .to_string_lossy()
        .into_owned();
    let rel2 = p2
        .strip_prefix(ws)
        .expect("relative r2")
        .to_string_lossy()
        .into_owned();

    let (mut pairs, ref1) = pairs_from_receipt(&r1, &rel1, &h1, None);
    let (pairs2, ref2) = pairs_from_receipt(&r2, &rel2, &h2, None);
    pairs.extend(pairs2);

    let matrix = build_matrix(MatrixBuildInput {
        milestone: Milestone::M0,
        seed: 0,
        selected_gates: vec!["GATE-FIX-01".to_owned(), "GATE-FIX-02".to_owned()],
        pass_gates: vec!["GATE-FIX-01".to_owned(), "GATE-FIX-02".to_owned()],
        raw_pairs: pairs,
        extra_not_yet_due: Vec::new(),
        extra_obligations: Vec::new(),
        receipts: vec![ref1, ref2],
        coverage: GroupCoverage::full(1),
        plants: both_plants_caught(),
        suspects_undisposed: 0,
    });

    let matrix_path = default_matrix_path(ws, Milestone::M0);
    matrix.write_atomic(&matrix_path).expect("write matrix");

    if tamper_receipt_byte {
        let mut raw = fs::read(&p2).expect("read r2 for tamper");
        assert!(!raw.is_empty());
        // Flip one byte in the middle of the receipt payload.
        let mid = raw.len() / 2;
        raw[mid] ^= 0x01;
        fs::write(&p2, &raw).expect("overwrite tampered receipt");
    }

    matrix_path
}

#[test]
fn matrix_catches_require_their_own_parent_receipts() {
    let ws = scratch_dir("matrix-receipts");
    let path = write_fixture_workspace_matrix(&ws, false, false);
    let good = ControlMatrix::read_verified(&path).expect("read valid matrix");
    let check = |matrix: &ControlMatrix, reason: &str| {
        let verdict = verify_matrix_and_receipts(&ws, matrix);
        assert!(!verdict.ok, "accepted {reason}");
        assert!(
            verdict.issues.iter().any(|issue| issue.reason == reason),
            "missing {reason}: {}",
            verdict.format_issues()
        );
    };
    assert!(verify_matrix_and_receipts(&ws, &good).ok);
    let mut missing = good.clone();
    missing.pairs[0].receipt = None;
    check(&missing, "receipt-missing");

    let mut wrong_seed = good.clone();
    wrong_seed.seed = 1;
    check(&wrong_seed, "receipt-identity-mismatch");
    let mut wrong_filter = good.clone();
    wrong_filter.receipts[0].filter = "GATE-OTHER".to_owned();
    check(&wrong_filter, "receipt-identity-mismatch");
    let mut wrong_tier = good.clone();
    wrong_tier.receipts[0].tier = Tier::G3Metamorphic.target_name().to_owned();
    check(&wrong_tier, "receipt-identity-mismatch");

    // A mutant can have a valid content hash, but its own run is not the
    // parent observation that the mutation was caught.
    let mut mutant = good;
    let reference = &mut mutant.receipts[0];
    let (mut child, _) =
        read_and_verify_receipt(&ws.join(&reference.path)).expect("original receipt");
    child.planted = Some("frob-conformance/nc-0101".to_owned());
    let (child_path, hash) = write_receipt(&ws.join("receipts"), &child).expect("write child");
    let old_path = reference.path.clone();
    reference.path = child_path.to_string_lossy().into_owned();
    reference.blake3 = hash;
    for pair in &mut mutant.pairs {
        if pair.receipt.as_ref() == Some(&old_path) {
            pair.receipt = Some(reference.path.clone());
        }
    }
    check(&mutant, "receipt-identity-mismatch");
}

#[test]
fn gate_entry_reads_matrix() {
    let table = extend_g1_table(builtins::g1_table().expect("builtins g1"))
        .expect("extend g1 table with GATE-GAUNT-01");

    // Case A: clean (6, 6, 0) matrix with hash-verified step-3 receipts => PASS,
    // and receipt lists BOTH NC-0001 and NC-0543 caught.
    let ws_pass = scratch_dir("entry-pass");
    write_fixture_workspace_matrix(&ws_pass, false, false);
    let mut opts_pass = RunOptions::for_scratch(ws_pass.clone(), ws_pass.join("out_receipts"));
    opts_pass.milestone = Milestone::M0;
    opts_pass.filter = Some("GATE-GAUNT-01".to_owned());
    let run_pass = run_tier(&table, &opts_pass).expect("run pass GATE-GAUNT-01");
    assert!(
        !run_pass.has_failure,
        "clean (6, 6, 0) matrix must pass GATE-GAUNT-01:\n{}",
        run_pass.text_summary
    );
    let (rec_pass, _) = read_and_verify_receipt(&run_pass.receipt_path).expect("verify receipt");
    let entry_pass = rec_pass
        .entries
        .iter()
        .find(|e| e.id == "ka:GATE-GAUNT-01@host")
        .expect("ka:GATE-GAUNT-01@host entry present");
    assert_eq!(entry_pass.outcome, "pass");
    assert_eq!(
        entry_pass.measured.as_ref().expect("triple measured").value,
        "(6, 6, 0)"
    );
    let gate_line = rec_pass
        .gates
        .iter()
        .find(|g| g.id == "GATE-GAUNT-01")
        .expect("GATE-GAUNT-01 gate line");
    assert_eq!(gate_line.line, "pass");
    let mut different_seed = RunOptions::for_scratch(ws_pass.clone(), ws_pass.join("other-seed"));
    different_seed.milestone = Milestone::M0;
    different_seed.filter = Some("GATE-GAUNT-01".to_owned());
    different_seed.seed = 1;
    let mismatch = run_tier(&table, &different_seed).expect("run with mismatched seed");
    assert!(mismatch.has_failure);
    assert!(mismatch.receipt.entries.iter().any(|entry| {
        entry.id == "ka:GATE-GAUNT-01@host"
            && entry
                .first_diff
                .as_deref()
                .is_some_and(|s| s.contains("seed-mismatch"))
    }));
    for nc in ["NC-0001", "NC-0543"] {
        let ctrl = rec_pass
            .controls
            .iter()
            .find(|c| c.id == nc && c.gate == "GATE-GAUNT-01")
            .unwrap_or_else(|| panic!("receipt must list {nc} for GATE-GAUNT-01"));
        assert_eq!(
            ctrl.outcome,
            ControlRunOutcome::Caught,
            "{nc} must be caught"
        );
    }

    // Case B: (5, 6, 1) matrix with missed pair => FAIL naming the missed pair.
    let ws_missed = scratch_dir("entry-missed");
    write_fixture_workspace_matrix(&ws_missed, true, false);
    let mut opts_missed =
        RunOptions::for_scratch(ws_missed.clone(), ws_missed.join("out_receipts"));
    opts_missed.milestone = Milestone::M0;
    opts_missed.filter = Some("GATE-GAUNT-01".to_owned());
    let run_missed = run_tier(&table, &opts_missed).expect("run missed GATE-GAUNT-01");
    assert!(run_missed.has_failure, "(5, 6, 1) matrix must fail");
    let entry_missed = run_missed
        .receipt
        .entries
        .iter()
        .find(|e| e.id == "ka:GATE-GAUNT-01@host")
        .expect("entry present");
    assert_eq!(entry_missed.outcome, "fail");
    let diff = entry_missed.first_diff.as_deref().unwrap_or("");
    assert!(
        diff.contains("NC-0103") && diff.contains("GATE-FIX-02") && diff.contains("missed"),
        "failure must name missed pair (NC-0103, GATE-FIX-02), got: {diff}"
    );
    assert_eq!(
        run_missed
            .receipt
            .gates
            .iter()
            .find(|g| g.id == "GATE-GAUNT-01")
            .expect("gate line")
            .line,
        "fail"
    );

    // Case C: 1-byte tamper in a named step-3 receipt => FAIL naming `receipt-hash-mismatch`.
    let ws_tamper = scratch_dir("entry-tamper");
    write_fixture_workspace_matrix(&ws_tamper, false, true);
    let mut opts_tamper =
        RunOptions::for_scratch(ws_tamper.clone(), ws_tamper.join("out_receipts"));
    opts_tamper.milestone = Milestone::M0;
    opts_tamper.filter = Some("GATE-GAUNT-01".to_owned());
    let run_tamper = run_tier(&table, &opts_tamper).expect("run tamper GATE-GAUNT-01");
    assert!(run_tamper.has_failure, "tampered step-3 receipt must fail");
    let entry_tamper = run_tamper
        .receipt
        .entries
        .iter()
        .find(|e| e.id == "ka:GATE-GAUNT-01@host")
        .expect("entry present");
    assert_eq!(entry_tamper.outcome, "fail");
    let tdiff = entry_tamper.first_diff.as_deref().unwrap_or("");
    assert!(
        tdiff.contains("receipt-hash-mismatch"),
        "tampered receipt must name receipt-hash-mismatch, got: {tdiff}"
    );

    // Case D: absent matrix without FROB_CONTROL_MATRIX_REQUIRE => Obligation (never fake-passes).
    let ws_absent = scratch_dir("entry-absent");
    let mut opts_absent =
        RunOptions::for_scratch(ws_absent.clone(), ws_absent.join("out_receipts"));
    opts_absent.milestone = Milestone::M0;
    opts_absent.filter = Some("GATE-GAUNT-01".to_owned());
    let run_absent = run_tier(&table, &opts_absent).expect("run absent matrix");
    assert!(!run_absent.has_failure);
    let entry_absent = run_absent
        .receipt
        .entries
        .iter()
        .find(|e| e.id == "ka:GATE-GAUNT-01@host")
        .expect("entry present");
    assert_eq!(entry_absent.outcome, "obligation");
    let gate_absent = run_absent
        .receipt
        .gates
        .iter()
        .find(|g| g.id == "GATE-GAUNT-01")
        .expect("gate line");
    assert_eq!(
        gate_absent.line, "not-eligible",
        "missing matrix must leave GATE-GAUNT-01 not-eligible, never pass"
    );

    // Case E: omitting a receipt's failed control from matrix.pairs is caught by reverse cross-check.
    let ws_omit = scratch_dir("entry-omit");
    let mpath_omit = write_fixture_workspace_matrix(&ws_omit, true, false);
    let mut forged = ControlMatrix::read_verified(&mpath_omit).expect("read forged base");
    forged
        .pairs
        .retain(|p| !(p.control_id == "NC-0103" && p.gate_id == "GATE-FIX-02"));
    forged.triple =
        frob_conformance::control_matrix::compute_triple(&forged.pass_gates, &forged.pairs);
    forged
        .write_atomic(&mpath_omit)
        .expect("write forged matrix");
    let mut opts_omit = RunOptions::for_scratch(ws_omit.clone(), ws_omit.join("out_receipts"));
    opts_omit.milestone = Milestone::M0;
    opts_omit.filter = Some("GATE-GAUNT-01".to_owned());
    let run_omit = run_tier(&table, &opts_omit).expect("run omitted pair");
    assert!(
        run_omit.has_failure,
        "omitting a receipt's failed control must fail"
    );
    let omit_diff = run_omit
        .receipt
        .entries
        .iter()
        .find(|e| e.id == "ka:GATE-GAUNT-01@host")
        .and_then(|e| e.first_diff.as_deref())
        .unwrap_or("");
    assert!(
        omit_diff.contains("receipt-pair-omitted") && omit_diff.contains("NC-0103"),
        "must reject omitted receipt pair naming NC-0103, got: {omit_diff}"
    );
}

#[test]
fn live_workspace_selection_and_grouping() {
    let root = workspace_root();
    let gates = GateRegistry::load(&root).expect("load live registries/gates.toml");
    let (controls, _) = Controls::load(&root).expect("load live registry/controls.toml");

    let sel_m0 = select_gates_for_milestone(&gates, Milestone::M0);
    assert!(
        sel_m0.gate_ids().iter().any(|id| id == "GATE-GAUNT-01"),
        "M0 selection must include GATE-GAUNT-01"
    );
    assert!(
        sel_m0.pass_gates_with_zero_controls.is_empty(),
        "live tree must have 0 pass gates with zero controls: {:?}",
        sel_m0.pass_gates_with_zero_controls
    );

    let groups_m0 = plan_crate_groups(&sel_m0, &controls, DeviceAvailability::CPU_ONLY);
    assert!(
        !groups_m0.is_empty(),
        "M0 must plan at least one crate group"
    );
    assert!(
        groups_m0.iter().any(|g| g.name == "frob-conformance"),
        "M0 crate groups must include frob-conformance"
    );

    // Dropping an entire step-3 invocation leaves no receipt from which a
    // reverse lookup could reconstruct the missing pair.
    let partial = build_matrix(MatrixBuildInput {
        milestone: Milestone::M0,
        selected_gates: sel_m0.gate_ids(),
        pass_gates: sel_m0.pass_gate_ids(),
        coverage: GroupCoverage::full(u64::try_from(groups_m0.len()).expect("group count")),
        ..fixture_input(Vec::new())
    });
    let verdict = verify_matrix_and_receipts(&root, &partial);
    assert!(!verdict.ok);
    assert!(verdict.issues.iter().any(|issue| {
        issue.reason == "missing-due-pair"
            && issue.gate_id.as_deref() == Some("GATE-GAUNT-01")
            && issue.control_id.as_deref() == Some("NC-0543")
    }));
}

// ============================================================================
// E2E CLI helpers (invoked by scripts/e2e/gauntlet_controls.sh via `--ignored`)
// ============================================================================

/// Use the same entries as a bare gate filter in each tier program. Source text
/// misses library registrations and can match a gate mentioned only in a comment.
fn tier_gate_bindings() -> BTreeSet<(&'static str, &'static str)> {
    let (answers, peers) = g1_table::tables().expect("build all tier tables for gate selection");
    // The G1 registry filter also handles its own gate without an individual entry.
    let mut bound = BTreeSet::from([(Tier::G1KnownAnswers.target_name(), g1::GATE)]);
    for table in std::iter::once(answers).chain(peers) {
        let target = table.tier().target_name();
        for entry in table.entries() {
            for &gate in entry.gates {
                bound.insert((target, gate));
            }
        }
    }
    bound
}

#[test]
fn matrix_selects_compiled_admission_and_workspace_gates_in_their_own_tier() {
    let bound = tier_gate_bindings();
    let answers = Tier::G1KnownAnswers.target_name();
    for gate in [
        "INT-FSIM-01",
        "INT-FSIM-02",
        "INT-FSIM-03",
        "INT-FSIM-05",
        "INT-FSIM-08",
        "INT-FSIM-09",
        "INT-FSIM-10",
        g1::GATE,
    ] {
        assert!(
            bound.contains(&(answers, gate)),
            "missing G1 carrier for {gate}"
        );
    }
    assert_eq!(
        bound.contains(&(answers, "INT-FSIM-06")),
        cfg!(feature = "gauntlet-mutations"),
        "the PPO probe is compiled only with the hand controls"
    );
    let laws = Tier::G0Laws.target_name();
    assert!(bound.contains(&(laws, "INT-TOOLCHAIN-01")));
    assert!(!bound.contains(&(laws, "INT-FSIM-01")));
    assert!(bound.contains(&(Tier::G3Metamorphic.target_name(), "GATE-WS-02")));
    assert!(bound.contains(&(Tier::G5Determinism.target_name(), "GATE-AUGUR-05")));
    assert!(!bound.contains(&(answers, "GATE-NOT-REGISTERED")));
}

#[test]
#[ignore = "E2E CLI helper invoked by scripts/e2e/gauntlet_controls.sh"]
#[allow(clippy::print_stdout)]
fn e2e_select_gates() {
    let root = workspace_root();
    let ms_raw = env::var("FROB_MILESTONE").unwrap_or_else(|_| "M0".to_owned());
    let milestone = Milestone::parse(ms_raw.trim())
        .unwrap_or_else(|| panic!("invalid FROB_MILESTONE `{ms_raw}` (expected M0..M8)"));
    let m_num = u32::from(milestone.number());

    let gates = GateRegistry::load(&root).expect("load registries/gates.toml");
    let (controls, _) = Controls::load(&root).expect("load registry/controls.toml");
    let sel = select_gates_for_milestone(&gates, milestone);
    let avail = DeviceAvailability::from_env();
    let groups = plan_crate_groups(&sel, &controls, avail);

    println!("MILESTONE={milestone}");
    println!("GATES_SELECTED={}", sel.selected.len());
    println!("GATES_ZERO_CONTROLS={}", sel.gates_with_zero_controls.len());
    println!(
        "PASS_GATES_ZERO_CONTROLS={}",
        sel.pass_gates_with_zero_controls.len()
    );
    println!("GROUPS_TOTAL={}", groups.len());

    for gate in &sel.selected {
        println!(
            "SELECTED_GATE\t{}\t{}",
            gate.id,
            if gate.is_pass { "1" } else { "0" }
        );
        for cid in &gate.controls {
            let Some(ctrl) = controls.get(cid) else {
                continue;
            };
            if ctrl.state != ControlState::Runnable {
                println!("OBLIGATION\t{}\t{}", ctrl.id, gate.id);
            } else if let Some(due) = ctrl.due.as_deref()
                && parse_milestone_num(due).is_some_and(|dn| dn > m_num)
            {
                println!("NOT_YET_DUE\t{}\t{}\t{}", ctrl.id, gate.id, due);
            }
        }
    }

    let pass_set: BTreeSet<&str> = sel
        .selected
        .iter()
        .filter(|g| g.is_pass)
        .map(|g| g.id.as_str())
        .collect();

    let bindings = tier_gate_bindings();
    for grp in &groups {
        println!("GROUP\t{}", grp.name);
        for (tier_target, gate_id) in &grp.tier_gates {
            let is_pass = pass_set.contains(gate_id.as_str());
            let bound = is_pass || bindings.contains(&(tier_target.as_str(), gate_id.as_str()));
            println!(
                "PLAN\t{}\t{}\t{}\t{}\t{}",
                grp.name,
                tier_target,
                gate_id,
                if is_pass { "1" } else { "0" },
                if bound { "1" } else { "0" }
            );
        }
    }
}

#[test]
#[ignore = "E2E CLI helper invoked by scripts/e2e/gauntlet_controls.sh"]
#[allow(clippy::print_stdout)]
fn e2e_build_matrix() {
    let root = workspace_root();
    let ms_raw = env::var("FROB_MILESTONE").unwrap_or_else(|_| "M0".to_owned());
    let milestone = Milestone::parse(ms_raw.trim())
        .unwrap_or_else(|| panic!("invalid FROB_MILESTONE `{ms_raw}` (expected M0..M8)"));
    let seed: u64 = env::var("FROB_TEST_SEED")
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0);
    let m_num = u32::from(milestone.number());

    let gates = GateRegistry::load(&root).expect("load registries/gates.toml");
    let (controls, _) = Controls::load(&root).expect("load registry/controls.toml");
    let sel = select_gates_for_milestone(&gates, milestone);

    let mut raw_pairs: Vec<PairOutcome> = Vec::new();
    let mut receipts: Vec<ReceiptRef> = Vec::new();
    let mut extra_nyd: Vec<NotYetDuePair> = Vec::new();
    let mut extra_obs: Vec<ObligationPair> = Vec::new();

    for gate in &sel.selected {
        for cid in &gate.controls {
            let Some(ctrl) = controls.get(cid) else {
                continue;
            };
            if ctrl.state != ControlState::Runnable {
                extra_obs.push(ObligationPair {
                    control_id: ctrl.id.clone(),
                    gate_id: gate.id.clone(),
                });
            } else if let Some(due) = ctrl.due.as_deref()
                && parse_milestone_num(due).is_some_and(|dn| dn > m_num)
            {
                extra_nyd.push(NotYetDuePair {
                    control_id: ctrl.id.clone(),
                    gate_id: gate.id.clone(),
                    due: due.to_owned(),
                });
            }
        }
    }

    if let Ok(receipts_file) = env::var("FROB_MATRIX_RECEIPTS_FILE")
        && !receipts_file.trim().is_empty()
    {
        let text = fs::read_to_string(&receipts_file)
            .unwrap_or_else(|e| panic!("read FROB_MATRIX_RECEIPTS_FILE `{receipts_file}`: {e}"));
        let mut seen_paths = BTreeSet::new();
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || !seen_paths.insert(trimmed.to_owned()) {
                continue;
            }
            let p = Path::new(trimmed);
            let abs = if p.is_absolute() {
                p.to_path_buf()
            } else {
                root.join(p)
            };
            let (receipt, hash) = read_and_verify_receipt(&abs)
                .unwrap_or_else(|e| panic!("verify step-3 receipt `{trimmed}`: {e}"));
            let stored_path = abs
                .strip_prefix(&root)
                .map(|r| r.to_string_lossy().into_owned())
                .unwrap_or_else(|_| abs.to_string_lossy().into_owned());
            let (pairs, rref) = pairs_from_receipt(&receipt, &stored_path, &hash, Some(&controls));
            raw_pairs.extend(pairs);
            receipts.push(rref);
        }
    }

    let count = |key: &str| {
        env::var(key)
            .unwrap_or_else(|_| panic!("missing {key}"))
            .trim()
            .parse::<u64>()
            .unwrap_or_else(|_| panic!("invalid {key}"))
    };
    let completed = count("FROB_MATRIX_GROUPS_COMPLETED");
    let total = count("FROB_MATRIX_GROUPS_TOTAL");
    let suspects = count("FROB_MATRIX_SUSPECTS_UNDISPOSED");

    let plant_detach = env::var("FROB_MATRIX_PLANT_DETACH").is_ok_and(|v| v.trim() == "caught");
    let plant_noop = env::var("FROB_MATRIX_PLANT_NOOP").is_ok_and(|v| v.trim() == "caught");

    let plants = vec![
        if plant_detach {
            PlantCheckRecord::caught(PLANT_DETACH_CONTROL)
        } else {
            PlantCheckRecord::uncaught(PLANT_DETACH_CONTROL, "detach-control plant not caught")
        },
        if plant_noop {
            PlantCheckRecord::caught(PLANT_NOOP_CONTROL)
        } else {
            PlantCheckRecord::uncaught(PLANT_NOOP_CONTROL, "noop-control plant not caught")
        },
    ];

    let matrix = build_matrix(MatrixBuildInput {
        milestone,
        seed,
        selected_gates: sel.gate_ids(),
        pass_gates: sel.pass_gate_ids(),
        raw_pairs,
        extra_not_yet_due: extra_nyd,
        extra_obligations: extra_obs,
        receipts,
        coverage: GroupCoverage { completed, total },
        plants,
        suspects_undisposed: suspects,
    });

    let out_path = env::var_os("FROB_MATRIX_OUT")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| default_matrix_path(&root, milestone));
    let blake3 = matrix
        .write_atomic(&out_path)
        .unwrap_or_else(|e| panic!("write matrix `{}`: {e}", out_path.display()));

    let verdict = verify_matrix_and_receipts(&root, &matrix);
    for p in &matrix.pairs {
        println!("PAIR\t{}\t{}\t{}", p.control_id, p.gate_id, p.outcome);
    }
    for nyd in &matrix.not_yet_due {
        println!(
            "NOT_YET_DUE\t{}\t{}\t{}",
            nyd.control_id, nyd.gate_id, nyd.due
        );
    }
    for ob in &matrix.obligations {
        println!("OBLIGATION\t{}\t{}", ob.control_id, ob.gate_id);
    }
    println!(
        "TRIPLE\t{}\t{}\t{}",
        verdict.recomputed_triple.pairs_caught,
        verdict.recomputed_triple.pairs_total,
        verdict.recomputed_triple.pass_rows_without_caught_control
    );
    println!("COVERAGE\t{}", matrix.coverage.format_ratio());
    println!("MATRIX_PATH\t{}", out_path.display());
    println!("MATRIX_BLAKE3\t{blake3}");
    println!("VERDICT_OK\t{}", if verdict.ok { "1" } else { "0" });

    let allow_fail =
        env::var("FROB_MATRIX_ALLOW_FAIL").is_ok_and(|v| matches!(v.trim(), "1" | "true"));
    if !verdict.ok && !allow_fail {
        panic!(
            "control matrix failed verification: {}",
            verdict.format_issues()
        );
    }
}

#[test]
#[ignore = "E2E CLI helper invoked by scripts/e2e/gauntlet_controls.sh"]
#[allow(clippy::print_stdout)]
fn e2e_plant_noop_control() {
    let root = workspace_root();
    let ms_raw = env::var("FROB_MILESTONE").unwrap_or_else(|_| "M0".to_owned());
    let milestone = Milestone::parse(ms_raw.trim()).unwrap_or(Milestone::M0);

    const PROBE_CONTROLS: &str = r#"schema = "frob.gauntlet.controls/1"

[[control]]
id = "NC-0543"
seed = "GATE-GAUNT-01"
gate = ["GATE-GAUNT-01"]
kind = "planted-input"
target = "frob-conformance::control_runner::run_controls_for_gate"
defect = "no-op mutation leaves planted gate check passing"
expect = "missed: control runner flags survived control"
fixture = "fixtures/gauntlet/own_gaunt01_noop_control.toml"
due = "M0"
state = "runnable"
"#;
    let probe = Controls::parse_str(PROBE_CONTROLS, "plant-noop").expect("parse probe");
    let mut cfg = ControlRunnerConfig::new(root, milestone);
    cfg.evidence_dir = None;

    let verdict = run_controls_for_gate("GATE-GAUNT-01", true, &probe, &cfg, |_c, _cfg| {
        ControlEval::DidNotFail {
            detail: "planted no-op mutation did not cause gate check to fail".to_owned(),
        }
    });
    let missed = verdict
        .lines
        .iter()
        .any(|l| l.status == ControlStatus::Missed);
    let refused = *verdict.gate_line.outcome() == GateOutcome::Fail;

    let matrix = build_matrix(MatrixBuildInput {
        milestone,
        seed: 0,
        selected_gates: vec!["GATE-GAUNT-01".to_owned()],
        pass_gates: vec!["GATE-GAUNT-01".to_owned()],
        raw_pairs: vec![PairOutcome::new(
            "NC-0543",
            "GATE-GAUNT-01",
            if missed {
                ControlRunOutcome::Missed
            } else {
                ControlRunOutcome::Caught
            },
        )],
        extra_not_yet_due: Vec::new(),
        extra_obligations: Vec::new(),
        receipts: Vec::new(),
        coverage: GroupCoverage::full(1),
        plants: both_plants_caught(),
        suspects_undisposed: 0,
    });
    let mv = evaluate_matrix(&matrix);

    assert!(
        missed && refused && !mv.ok && matrix.triple.as_tuple() == (0, 1, 1),
        "noop-control plant must yield missed pair and below-threshold triple (0, 1, 1): \
         missed={missed} refused={refused} triple={} verdict={:?}",
        matrix.triple,
        mv.issues
    );
    println!("PLANT_NOOP_MISSED=1");
    println!("PLANT_NOOP_TRIPLE={}", matrix.triple);

    if env::var("FROB_PLANT_NOOP_EXPECT_FAIL")
        .is_ok_and(|v| matches!(v.trim(), "1" | "true" | "yes" | "TRUE"))
    {
        assert!(
            mv.ok,
            "noop-control plant rejected by matrix evaluator: {}",
            mv.format_issues()
        );
    }
}
