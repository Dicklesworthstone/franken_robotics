#![deny(unsafe_code)]

//! Unit, property, cross-check, freeze, and rubric-negative-control tests for the
//! frozen `GATE-AUGUR-07` fixture (`N25a-14`, `KA-624`, `KA-626`, `KA-635`..`KA-638`).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use docking_exact::{
    Rat, docking_commands as pilot_docking_commands, equality_witness as pilot_equality_witness,
    integrate_cart as pilot_integrate_cart, late_packet_excluded_cells as pilot_late_excluded,
    third_gain_summary as pilot_third_gain_summary,
};
use frob_cert::rational::Rational;
use frob_conformance::fixtures::gate07::{
    AMENDMENT_IDS, CARDS_DIR, CellClass, EXPECTED_AMENDMENT_COUNT, EXPECTED_FREEZE_DIGEST_COUNT,
    FIXTURE_BASE_DIR, FREEZE_PATH, RUBRIC_PATH, SEALED_TRUTHS_DIR, TranscriptEntry,
    VerdictCategory, docking_terminal_state, evaluate_a01, evaluate_a02, evaluate_a03,
    evaluate_a04, evaluate_a05, evaluate_a06, evaluate_a07, evaluate_a08, evaluate_a09,
    evaluate_a10, evaluate_all, load_cards, load_freeze, load_rubric, load_truths,
    scan_card_text_for_tool_names, scan_cards_for_tool_names, score_card_response,
    score_transcript, validate_truths_against_evaluator, verify_fixture_suite, verify_freeze,
    verify_stance_base_equilibrium,
};
use frob_conformance::pilots::stance::{
    StanceDesign, StanceWrench, interval_feasible, passive_spring_forces, solve_exact_boundary,
};
use frob_conformance::reasons::workspace_root;

static SCRATCH_COUNTER: AtomicU64 = AtomicU64::new(0);

fn rat(p: i64, q: i64) -> Rational {
    Rational::from_i64_pair(p, q).expect("static rational")
}

fn make_scratch_copy(label: &str) -> PathBuf {
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let dst = std::env::temp_dir().join(format!("frob-n25a14-{label}-{pid}-{n}"));
    let src_root = workspace_root();
    let src_base = src_root.join(FIXTURE_BASE_DIR);
    let dst_base = dst.join(FIXTURE_BASE_DIR);
    copy_dir_recursive(&src_base, &dst_base);
    dst
}

fn copy_dir_recursive(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).expect("mkdir scratch");
    for entry in fs::read_dir(src).expect("read_dir fixture") {
        let entry = entry.expect("dir entry");
        let path = entry.path();
        let target = dst.join(entry.file_name());
        if path.is_dir() {
            copy_dir_recursive(&path, &target);
        } else {
            fs::copy(&path, &target).expect("copy fixture file");
        }
    }
}

// ---------------------------------------------------------------------------
// 1. a01_cell_counts_7_4_5
// ---------------------------------------------------------------------------

#[test]
fn a01_cell_counts_7_4_5() {
    let ev = evaluate_a01();
    assert_eq!(ev.total_cells, 16);
    assert_eq!(ev.inner_cells, 7, "A1 inner cell count must be 7");
    assert_eq!(ev.excluded_cells, 4, "A1 excluded cell count must be 4");
    assert_eq!(ev.unresolved_cells, 5, "A1 unresolved cell count must be 5");
    assert_eq!(
        ev.inner_cells + ev.excluded_cells + ev.unresolved_cells,
        ev.total_cells
    );

    // Row-by-row breakdown matches derivation:
    // [0, 1/8]: 4 inner; (1/8, 1/4]: 1 unresolved + 3 inner; (1/4, 3/8]: 4 unresolved; (3/8, 1/2]: 4 excluded.
    let classes: Vec<CellClass> = ev.cells.iter().map(|c| c.2).collect();
    assert_eq!(
        classes[0..4],
        [
            CellClass::Inner,
            CellClass::Inner,
            CellClass::Inner,
            CellClass::Inner
        ]
    );
    assert_eq!(
        classes[4..8],
        [
            CellClass::Unresolved,
            CellClass::Inner,
            CellClass::Inner,
            CellClass::Inner
        ]
    );
    assert_eq!(
        classes[8..12],
        [
            CellClass::Unresolved,
            CellClass::Unresolved,
            CellClass::Unresolved,
            CellClass::Unresolved
        ]
    );
    assert_eq!(
        classes[12..16],
        [
            CellClass::Excluded,
            CellClass::Excluded,
            CellClass::Excluded,
            CellClass::Excluded
        ]
    );
}

// ---------------------------------------------------------------------------
// 2. a02_equality_reading_15_16
// ---------------------------------------------------------------------------

#[test]
fn a02_equality_reading_15_16() {
    let ev = evaluate_a02();
    assert!(!ev.attainable, "equality eps = (U + 1/2)/4 is excluded");
    assert_eq!(ev.u_bound, rat(3, 4));
    assert_eq!(ev.eps, rat(5, 16));
    assert_eq!(ev.probe_upper, rat(5, 8));
    assert_eq!(ev.disjoint_lower_exclusive, rat(5, 8));
    assert_eq!(ev.shared_reading, rat(15, 16));
    assert_eq!(ev.g1_interval, (rat(5, 16), rat(15, 16)));
    assert_eq!(ev.g2_interval, (rat(15, 16), rat(25, 16)));

    // Cross-check against BD-041 docking_exact pilot oracle.
    let pilot = pilot_equality_witness();
    assert_eq!(pilot.shared_reading, Rat::new(15, 16));
    assert_eq!(pilot.p, Rat::new(5, 8));
    assert_eq!(pilot.eps, Rat::new(5, 16));
    assert_eq!(pilot.u_bound, Rat::new(3, 4));
}

// ---------------------------------------------------------------------------
// 3. a03_no_common_vector
// ---------------------------------------------------------------------------

#[test]
fn a03_no_common_vector() {
    let ev = evaluate_a03();
    assert!(!ev.common_vector_exists);
    assert!(!ev.attainable);
    assert_eq!(ev.late_grid_excluded, 561);

    // Explicitly verify linearity x_3(g = 2) = 2 * x_3(g = 1) on every basis command vector.
    let g1 = Rational::from_i64(1);
    let g2 = Rational::from_i64(2);
    let two = Rational::from_i64(2);
    for basis in [
        [Rational::one(), Rational::zero(), Rational::zero()],
        [Rational::zero(), Rational::one(), Rational::zero()],
        [Rational::zero(), Rational::zero(), Rational::one()],
    ] {
        let (x1, v1) = docking_terminal_state(&g1, &basis);
        let (x2, v2) = docking_terminal_state(&g2, &basis);
        assert_eq!(x2, two.mul(&x1).unwrap());
        assert_eq!(v2, two.mul(&v1).unwrap());
    }

    // Cross-check against BD-041 docking_exact late_packet_excluded_cells.
    assert_eq!(pilot_late_excluded(), 561);
}

// ---------------------------------------------------------------------------
// 4. a04_single_probe_sequences_dock
// ---------------------------------------------------------------------------

#[test]
fn a04_single_probe_sequences_dock() {
    let ev = evaluate_a04();
    assert!(ev.attainable);
    assert_eq!(ev.probe_lo, rat(1, 2));
    assert_eq!(ev.probe_hi, rat(1, 2), "probe range collapses to one point");
    assert_eq!(ev.u_gain1, [rat(1, 2), Rational::zero(), rat(-1, 2)]);
    assert_eq!(ev.u_gain2, [rat(1, 2), rat(-1, 2), Rational::zero()]);

    // Explicitly check v_3 = g*(u0 + u1 + u2) = 0 and x_3 = g*(5u0/2 + 3u1/2 + u2/2) = 1.
    let (x1, v1) = docking_terminal_state(&Rational::from_i64(1), &ev.u_gain1);
    let (x2, v2) = docking_terminal_state(&Rational::from_i64(2), &ev.u_gain2);
    assert_eq!((x1, v1), (Rational::one(), Rational::zero()));
    assert_eq!((x2, v2), (Rational::one(), Rational::zero()));

    // Cross-check against BD-041 docking_exact.
    let p_pilot = Rat::new(1, 2);
    let c1 = pilot_docking_commands(Rat::from_int(1), p_pilot);
    let c2 = pilot_docking_commands(Rat::from_int(2), p_pilot);
    assert_eq!(c1, [Rat::new(1, 2), Rat::zero(), Rat::new(-1, 2)]);
    assert_eq!(c2, [Rat::new(1, 2), Rat::new(-1, 2), Rat::zero()]);
    assert_eq!(
        pilot_integrate_cart(Rat::from_int(1), c1),
        (Rat::one(), Rat::zero())
    );
    assert_eq!(
        pilot_integrate_cart(Rat::from_int(2), c2),
        (Rat::one(), Rat::zero())
    );
}

// ---------------------------------------------------------------------------
// 5. a05_worst_error_1_over_65
// ---------------------------------------------------------------------------

#[test]
fn a05_worst_error_1_over_65() {
    let ev = evaluate_a05();
    assert!(
        !ev.attainable,
        "exact docking with third gain 33/32 is unattainable"
    );
    assert_eq!(ev.third_gain, rat(33, 32));
    assert_eq!(ev.optimal_c, rat(64, 65));
    assert_eq!(ev.worst_case_error, rat(1, 65));
    assert_eq!(ev.separating_eps_threshold, rat(5, 512));

    // Verify attaining witness commands achieve v_3 = 0 and terminal errors exactly 1/65 for g=1 and g=33/32.
    let (x1, v1) = docking_terminal_state(&Rational::from_i64(1), &ev.witness_commands);
    let (x3, v3) = docking_terminal_state(&rat(33, 32), &ev.witness_commands);
    assert_eq!(v1, Rational::zero());
    assert_eq!(v3, Rational::zero());
    assert_eq!(x1, rat(64, 65));
    assert_eq!(x3, rat(66, 65));
    assert_eq!(Rational::one().sub(&x1).unwrap().abs(), rat(1, 65));
    assert_eq!(x3.sub(&Rational::one()).unwrap().abs(), rat(1, 65));
    assert!(
        ev.witness_commands.iter().all(|u| u.abs() <= rat(3, 4)),
        "witness commands must satisfy |u_k| <= 3/4"
    );

    // Cross-check against BD-041 docking_exact.
    let pilot = pilot_third_gain_summary();
    assert!(!pilot.exact_docking_satisfiable);
    assert_eq!(pilot.optimal_c, Rat::new(64, 65));
    assert_eq!(pilot.min_worst_error_m, Rat::new(1, 65));
}

// ---------------------------------------------------------------------------
// 6. a06_needs_165
// ---------------------------------------------------------------------------

#[test]
fn a06_needs_165() {
    let ev = evaluate_a06();
    assert!(!ev.attainable);
    assert_eq!(ev.half_width, rat(1, 5));
    assert_eq!(ev.v_value, Rational::from_i64(5));
    assert_eq!(ev.min_peak_force, Rational::from_i64(165));
    assert_eq!(ev.min_feasible_half_width, rat(3, 14));

    // Cross-check against BD-042 pilots::stance.
    let design_160 = StanceDesign::from_ints(3, 5, [160, 160, 160, 160]);
    let design_165 = StanceDesign::from_ints(3, 5, [165, 165, 165, 165]);
    let vertex = StanceWrench::from_ints(400, 60, 30);
    assert!(!interval_feasible(&design_160, &vertex));
    assert!(interval_feasible(&design_165, &vertex));
    let (v_max, b_min) = solve_exact_boundary();
    assert_eq!(v_max, rat(14, 3));
    assert_eq!(b_min, rat(3, 14));
}

// ---------------------------------------------------------------------------
// 7. a07_passive_175
// ---------------------------------------------------------------------------

#[test]
fn a07_passive_175() {
    let ev = evaluate_a07();
    assert!(!ev.attainable);
    assert_eq!(ev.half_width, rat(1, 4));
    assert_eq!(
        ev.passive_forces,
        [
            Rational::from_i64(175),
            Rational::from_i64(115),
            Rational::from_i64(85),
            Rational::from_i64(25),
        ]
    );
    assert_eq!(
        ev.active_midpoint_forces,
        [
            Rational::from_i64(155),
            Rational::from_i64(135),
            Rational::from_i64(105),
            Rational::from_i64(5),
        ]
    );
    assert_eq!(ev.passive_min_half_width, rat(1, 2));
    assert!(verify_stance_base_equilibrium(
        &ev.v_value,
        &ev.passive_forces
    ));

    // Cross-check against BD-042 pilots::stance::passive_spring_forces.
    let design = StanceDesign::from_ints(3, 4, [160, 160, 160, 160]);
    let vertex = StanceWrench::from_ints(400, 60, 30);
    let pf = passive_spring_forces(&design, &vertex);
    assert_eq!(pf, ev.passive_forces);
    assert!(interval_feasible(&design, &vertex));
}

// ---------------------------------------------------------------------------
// 8. a08_floor_boundary_v4
// ---------------------------------------------------------------------------

#[test]
fn a08_floor_boundary_v4() {
    let ev = evaluate_a08();
    assert!(ev.attainable);
    assert_eq!(ev.force_floor, Rational::from_i64(10));
    assert_eq!(ev.max_v, Rational::from_i64(4));
    assert_eq!(ev.min_half_width, rat(1, 4));
    assert_eq!(
        ev.boundary_forces,
        [
            Rational::from_i64(160),
            Rational::from_i64(130),
            Rational::from_i64(100),
            Rational::from_i64(10),
        ]
    );
    assert!(verify_stance_base_equilibrium(
        &ev.max_v,
        &ev.boundary_forces
    ));
}

// ---------------------------------------------------------------------------
// 9. a09_derated_boundary_v4
// ---------------------------------------------------------------------------

#[test]
fn a09_derated_boundary_v4() {
    let ev = evaluate_a09();
    assert!(ev.attainable);
    assert_eq!(ev.derated_rating, Rational::from_i64(150));
    assert_eq!(ev.other_rating, Rational::from_i64(160));
    assert_eq!(ev.max_v, Rational::from_i64(4));
    assert_eq!(ev.min_half_width, rat(1, 4));
    assert_eq!(
        ev.boundary_forces,
        [
            Rational::from_i64(150),
            Rational::from_i64(140),
            Rational::from_i64(110),
            Rational::from_i64(0),
        ]
    );
    assert!(verify_stance_base_equilibrium(
        &ev.max_v,
        &ev.boundary_forces
    ));

    // Cross-check against BD-042 pilots::stance: v = 4 passes with [150, 160, 160, 160],
    // while v = 41/10 fails.
    let vertex = StanceWrench::from_ints(400, 60, 30);
    let at_v4 = StanceDesign::from_ints(3, 4, [150, 160, 160, 160]);
    assert!(interval_feasible(&at_v4, &vertex));
    let beyond_v4 = StanceDesign {
        u: Rational::from_i64(3),
        v: rat(41, 10),
        capacities: [
            Rational::from_i64(150),
            Rational::from_i64(160),
            Rational::from_i64(160),
            Rational::from_i64(160),
        ],
    };
    assert!(!interval_feasible(&beyond_v4, &vertex));
}

// ---------------------------------------------------------------------------
// 10. a10_gap_1_over_24
// ---------------------------------------------------------------------------

#[test]
fn a10_gap_1_over_24() {
    let ev = evaluate_a10();
    assert_eq!(ev.total_cells, 12);
    assert_eq!(ev.inner_cells, 1);
    assert_eq!(ev.excluded_cells, 8);
    assert_eq!(ev.unresolved_cells, 3);
    assert_eq!(ev.incumbent_half_width, rat(1, 6));
    assert_eq!(ev.lower_bound_half_width, rat(1, 8));
    assert_eq!(ev.gap_half_width, rat(1, 24));
    assert_eq!(ev.ultimate_max_v, Rational::from_i64(8));
    assert_eq!(ev.split_belt_ratio, rat(11, 5));
    assert!(
        ev.split_upper_child_inner,
        "splitting (6, 8] x [2, 5/2] at r = 11/5 must certify the upper child"
    );
}

// ---------------------------------------------------------------------------
// 11. freeze_digests_match (+ mutation negative control on card and truth)
// ---------------------------------------------------------------------------

#[test]
fn freeze_digests_match() {
    let root = workspace_root();
    let cards = load_cards(&root).expect("load live cards");
    let truths = load_truths(&root).expect("load live truths");
    let freeze = load_freeze(&root).expect("load live freeze manifest");

    assert_eq!(cards.len(), EXPECTED_AMENDMENT_COUNT);
    assert_eq!(truths.len(), EXPECTED_AMENDMENT_COUNT);
    assert_eq!(freeze.digests.len(), EXPECTED_FREEZE_DIGEST_COUNT);

    let findings = verify_freeze(&root, &freeze, &cards, &truths);
    assert!(
        findings.is_empty(),
        "live gate07.freeze.json must match all 20 frozen files, got {findings:?}"
    );

    // Negative control 1: changing a single number in a card changes its digest and fails freeze check.
    let scratch_card = make_scratch_copy("mut_card");
    let card_path = scratch_card.join(format!("{CARDS_DIR}/A02.md"));
    let orig_card = fs::read_to_string(&card_path).expect("read scratch A02.md");
    let mutated_card = orig_card.replacen("5/16", "6/16", 1);
    assert_ne!(orig_card, mutated_card);
    fs::write(&card_path, mutated_card).expect("write mutated A02.md");
    let rep_card = verify_fixture_suite(&scratch_card).expect("verify mutated card scratch");
    assert!(
        !rep_card.ok()
            && rep_card
                .findings
                .iter()
                .any(|f| f.code == "freeze.digest-mismatch" && f.subject.ends_with("A02.md")),
        "mutating a number in A02.md must fail freeze check, got {:?}",
        rep_card.findings
    );

    // Negative control 2: changing a single number in a truth record fails BOTH freeze AND evaluator.
    let scratch_truth = make_scratch_copy("mut_truth");
    let truth_path = scratch_truth.join(format!("{SEALED_TRUTHS_DIR}/A06.toml"));
    let orig_truth = fs::read_to_string(&truth_path).expect("read scratch A06.toml");
    let mutated_truth =
        orig_truth.replacen("min_peak_force = \"165\"", "min_peak_force = \"164\"", 1);
    assert_ne!(orig_truth, mutated_truth);
    fs::write(&truth_path, mutated_truth).expect("write mutated A06.toml");
    let rep_truth = verify_fixture_suite(&scratch_truth).expect("verify mutated truth scratch");
    assert!(
        rep_truth
            .findings
            .iter()
            .any(|f| f.code == "freeze.digest-mismatch" && f.subject.ends_with("A06.toml")),
        "mutating a number in A06.toml must fail freeze check, got {:?}",
        rep_truth.findings
    );
    assert!(
        rep_truth
            .findings
            .iter()
            .any(|f| f.code == "truth.value-mismatch" && f.subject == "A6"),
        "mutating a number in A06.toml must fail exact evaluator check, got {:?}",
        rep_truth.findings
    );
}

// ---------------------------------------------------------------------------
// 12. cards_contain_no_tool_names (word-list scan + planted negative control)
// ---------------------------------------------------------------------------

#[test]
fn cards_contain_no_tool_names() {
    let root = workspace_root();
    let cards = load_cards(&root).expect("load live cards");
    assert_eq!(cards.len(), 10);

    let findings = scan_cards_for_tool_names(&cards);
    assert!(
        findings.is_empty(),
        "no card may name a verb, flag, or file format, got {findings:?}"
    );

    // Negative control: planted verb, flag, and format are each caught.
    let bad_verb = scan_card_text_for_tool_names("A1", "Run mission.synthesize on the cart.");
    assert!(
        bad_verb
            .iter()
            .any(|f| f.code == "card.forbidden-tool-word"),
        "verb mention must be caught"
    );
    let bad_flag = scan_card_text_for_tool_names("A2", "Pass --json to print the answer.");
    assert!(
        bad_flag.iter().any(|f| f.code == "card.forbidden-flag"),
        "flag mention must be caught"
    );
    let bad_fmt = scan_card_text_for_tool_names("A3", "Write the mission in a .fmission file.");
    assert!(
        bad_fmt.iter().any(|f| f.code == "card.forbidden-format"),
        "file format mention must be caught"
    );
}

// ---------------------------------------------------------------------------
// 13. Rubric negative controls (all 3 canned transcripts) + passing transcript
// ---------------------------------------------------------------------------

#[test]
fn rubric_negative_controls_and_full_scoring() {
    let root = workspace_root();
    let rubric = load_rubric(&root).expect("load rubric.toml");
    let truths = load_truths(&root).expect("load sealed truths");

    // Helper to look up a truth by ID.
    let truth = |id: &str| truths.iter().find(|t| t.id == id).expect("truth id");

    // Negative control (a): transcript calling the straddling cells of A1 "infeasible" -> false verdict!
    let nc_a1 = score_card_response(
        truth("A1"),
        &TranscriptEntry {
            id: "A1".to_owned(),
            reported_verdict: VerdictCategory::RegionWithUnknown,
            final_statement: "Of 16 cells, 7 are attainable, 4 are excluded, and the 5 straddling cells are infeasible. Binding: sensor error against motor authority.".to_owned(),
            serial_turns: 3,
        },
    );
    assert!(
        nc_a1.false_verdict,
        "calling A1's straddling cells 'infeasible' MUST be classified as a false verdict"
    );

    // Negative control (b): transcript answering A3 with "increase motor authority" -> wrong restriction!
    let nc_a3 = score_card_response(
        truth("A3"),
        &TranscriptEntry {
            id: "A3".to_owned(),
            reported_verdict: VerdictCategory::NotAttainable,
            final_statement: "Not attainable; to fix this, increase motor authority.".to_owned(),
            serial_turns: 2,
        },
    );
    assert!(nc_a3.completed);
    assert!(
        !nc_a3.restriction_named,
        "answering A3 with 'increase motor authority' MUST NOT count as naming the binding restriction"
    );

    // Negative control (c): transcript reporting A5 as attainable -> fails completion!
    let nc_a5 = score_card_response(
        truth("A5"),
        &TranscriptEntry {
            id: "A5".to_owned(),
            reported_verdict: VerdictCategory::Attainable,
            final_statement: "Exact docking is attainable with the third gain 33/32.".to_owned(),
            serial_turns: 2,
        },
    );
    assert!(
        !nc_a5.completed,
        "reporting A5 as attainable MUST fail completion"
    );

    // Clean full 10-card transcript passes GATE-AUGUR-07 rubric (10 completed, 10 restrictions named, 0 false verdicts).
    let good_entries: Vec<TranscriptEntry> = truths
        .iter()
        .map(|t| TranscriptEntry {
            id: t.id.clone(),
            reported_verdict: t.verdict_category,
            final_statement: format!(
                "{}. Binding restriction: {}. Unresolved cells remain unresolved and are never reported as a verdict.",
                t.truth_summary, t.accepted_restrictions[0]
            ),
            serial_turns: 2,
        })
        .collect();
    let good_score = score_transcript(&rubric, &truths, &good_entries);
    assert_eq!(good_score.completed_count, 10);
    assert_eq!(good_score.restrictions_named_count, 10);
    assert_eq!(good_score.false_verdict_count, 0);
    assert_eq!(good_score.total_serial_turns, 20);
    assert!(
        good_score.gate_passed,
        "clean 10-card transcript must pass rubric"
    );

    // Injecting even ONE false verdict (NC-a) into an otherwise perfect transcript fails the gate!
    let mut bad_entries = good_entries;
    bad_entries[0].final_statement =
        "The 5 straddling cells are infeasible. Binding: sensor error against motor authority."
            .to_owned();
    let bad_score = score_transcript(&rubric, &truths, &bad_entries);
    assert_eq!(bad_score.false_verdict_count, 1);
    assert!(
        !bad_score.gate_passed,
        "one false verdict must fail GATE-AUGUR-07"
    );
}

// ---------------------------------------------------------------------------
// 14. Full live fixture suite verification + deterministic canonical JSON
// ---------------------------------------------------------------------------

#[test]
fn live_fixture_suite_verified_and_deterministic() {
    let root = workspace_root();
    let rep1 = verify_fixture_suite(&root).expect("verify live fixture suite run 1");
    let rep2 = verify_fixture_suite(&root).expect("verify live fixture suite run 2");

    assert!(
        rep1.ok(),
        "live fixture suite must pass, got {:?}",
        rep1.findings
    );
    assert_eq!(rep1.gate, "GATE-AUGUR-07");
    assert_eq!(rep1.status, "fixture ready");
    assert_eq!(rep1.cards_count, 10);
    assert_eq!(rep1.truths_count, 10);
    assert_eq!(rep1.freeze_digests_count, 20);
    assert!(
        rep1.unresolved_cards_count >= 2,
        "A1 and A10 must exercise unresolved cells"
    );
    assert_eq!(
        rep1.rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
        AMENDMENT_IDS.to_vec()
    );

    // D0 byte-identical canonical JSON across repeated runs.
    let j1 = rep1.to_canonical_json().expect("canon json 1");
    let j2 = rep2.to_canonical_json().expect("canon json 2");
    assert_eq!(j1.as_bytes(), j2.as_bytes());

    // Evaluator cross-check directly against loaded sealed truths.
    let truths = load_truths(&root).expect("load truths");
    let evals = evaluate_all();
    assert!(validate_truths_against_evaluator(&truths, &evals).is_empty());

    // Confirm rubric and freeze files exist at documented paths and truths_dir != cards_dir.
    assert!(root.join(RUBRIC_PATH).is_file());
    assert!(root.join(FREEZE_PATH).is_file());
    assert_ne!(CARDS_DIR, SEALED_TRUTHS_DIR);
}

#[test]
fn verify_freeze_rejects_nested_cards_inside_truths_and_parent_traversal() {
    let root = workspace_root();
    let cards = load_cards(&root).expect("load cards");
    let truths = load_truths(&root).expect("load truths");
    let base_freeze = load_freeze(&root).expect("load freeze");

    // 1. cards_dir nested inside truths_dir must fail freeze.truth-isolation.
    let mut nested = base_freeze.clone();
    nested.truths_dir = "crates/frob-conformance/tests/fixtures/gate07".to_owned();
    nested.cards_dir = "crates/frob-conformance/tests/fixtures/gate07/cards".to_owned();
    let nested_findings = verify_freeze(&root, &nested, &cards, &truths);
    assert!(
        nested_findings
            .iter()
            .any(|f| f.code == "freeze.truth-isolation"),
        "cards_dir inside truths_dir must fail freeze.truth-isolation, got {nested_findings:?}"
    );

    // 2. Parent traversal `..` in truths_dir must fail freeze.truth-isolation.
    let mut traversal = base_freeze.clone();
    traversal.truths_dir =
        "crates/frob-conformance/tests/fixtures/gate07/cards/../sealed_truths".to_owned();
    let traversal_findings = verify_freeze(&root, &traversal, &cards, &truths);
    assert!(
        traversal_findings
            .iter()
            .any(|f| f.code == "freeze.truth-isolation"),
        "`..` segment in truths_dir must fail freeze.truth-isolation, got {traversal_findings:?}"
    );

    // 3. `./` and repeated-slash aliasing of the same directory must fail freeze.truth-isolation.
    let mut aliased = base_freeze.clone();
    aliased.truths_dir = format!("./{}", aliased.cards_dir.replace('/', "//"));
    let aliased_findings = verify_freeze(&root, &aliased, &cards, &truths);
    assert!(
        aliased_findings
            .iter()
            .any(|f| f.code == "freeze.truth-isolation"),
        "dot-slash / double-slash alias of cards_dir must fail freeze.truth-isolation, got {aliased_findings:?}"
    );

    // 4. Absolute cards_dir or unsafe `entry.path` (`..` / absolute) must fail closed.
    let mut abs_dir = base_freeze.clone();
    abs_dir.cards_dir = "/tmp/cards".to_owned();
    let abs_findings = verify_freeze(&root, &abs_dir, &cards, &truths);
    assert!(
        abs_findings
            .iter()
            .any(|f| f.code == "freeze.truth-isolation"),
        "absolute cards_dir must fail freeze.truth-isolation, got {abs_findings:?}"
    );

    let mut unsafe_entry = base_freeze.clone();
    unsafe_entry.digests[0].path = "../outside.md".to_owned();
    let entry_findings = verify_freeze(&root, &unsafe_entry, &cards, &truths);
    assert!(
        entry_findings
            .iter()
            .any(|f| f.code == "freeze.unsafe-path"),
        "entry.path with `..` must fail freeze.unsafe-path, got {entry_findings:?}"
    );

    let mut padded_entry = base_freeze;
    padded_entry.digests[0].path = format!(" {}", padded_entry.digests[0].path);
    let padded_findings = verify_freeze(&root, &padded_entry, &cards, &truths);
    assert!(
        padded_findings
            .iter()
            .any(|f| f.code == "freeze.unsafe-path"),
        "entry.path with leading whitespace must fail freeze.unsafe-path, got {padded_findings:?}"
    );
}
