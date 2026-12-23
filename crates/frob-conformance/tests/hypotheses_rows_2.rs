//! Unit and conformance tests for `N00-12`: hypothesis register rows `H-13` to `H-29`.
//!
//! Verifies all 18 rows' states, initial history entries, settling tests and owning
//! gates/bets, exact published-figure arithmetic (`H-18`, `H-22a`, `H-22b`, `H-14`),
//! proposal-only REFUTED semantics (`H-15`, `H-16`), `H-19` change-rule negative control,
//! source-register resolution, exact Markdown printout equality against `N00-12` and
//! `docs/registers/HYPOTHESES.md`, and all 8 banned-wording rows (plus round-4 note #1
//! `deployable` on `H-20`).

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use frob_conformance::hypotheses::{
    EvidenceKind, HYPOTHESES_PRINTOUT_PATH, HistoryEntry, HypothesisRegister, RULE_BANNED_WORDING,
    RULE_NEW_ENTRY_MISSING_RECORD, RULE_PROPOSAL_ONLY_CANNOT_MOVE, RULE_STATE_CHANGE_WITHOUT_ENTRY,
    VerdictState, check_change_rule, h22b_paired_gain, lint_text, render_hypotheses_markdown,
    render_hypotheses_table_rows,
};
use frob_core::registry::sources::{self, EffectiveMark};

const SECOND_EIGHTEEN_IDS: [&str; 18] = [
    "H-13", "H-14", "H-15", "H-16", "H-17", "H-18", "H-19", "H-20", "H-21", "H-22a", "H-22b",
    "H-23", "H-24", "H-25", "H-26", "H-27", "H-28", "H-29",
];

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("crates/frob-conformance sits two levels below repo root")
        .to_path_buf()
}

/// RC2-54 regression corpus. Exercise the loader once per reference so that an
/// early rejection cannot hide any of the other ten broken rows.
#[test]
fn eleven_unregistered_references_are_rejected_by_row_and_id() {
    let old = [
        ("H-04b", "KILL-SPARSE-SOLVE"),
        ("H-10", "GATE-ATEL-VOI"),
        ("H-12b", "GATE-FOUNDRY-BEAM"),
        ("H-17", "GATE-SYNTH-LOOP"),
        ("H-22b", "GATE-CORR-01"),
        ("H-23", "GATE-ATEL-FAMILY"),
        ("H-25", "GATE-ATEL-BRACKET"),
        ("H-26", "GATE-TASK-COUPLING"),
        ("H-27", "GATE-DIFF-ADJOINT"),
        ("H-28", "GATE-MISSION-SIZING"),
        ("H-29", "GATE-SENSOR-VISIBILITY"),
    ];
    let mut missed = Vec::new();
    for (id, stale) in old {
        let valid = format!(
            r#"
schema = "frob.hypothesis/1"
[[hypothesis]]
id = "{id}"
statement = "Synthetic reference check"
state = "ACTIVE"
survives = "Reference must resolve"
binds = ["BET-01"]
settled_by = ["GATE-SPARK-14"]
history = [{{ date = "2026-11-21", state = "ACTIVE", evidence = "control", kind = "recomputation" }}]
"#
        );
        HypothesisRegister::from_bytes(valid.as_bytes()).expect("valid bet and measured gate");
        for (key, reference) in [("binds", "BET-01"), ("settled_by", "GATE-SPARK-14")] {
            let broken = valid.replace(reference, stale);
            let error = HypothesisRegister::from_bytes(broken.as_bytes())
                .err()
                .map(|e| e.to_string());
            if !error
                .as_deref()
                .is_some_and(|msg| msg.contains(id) && msg.contains(key) && msg.contains(stale))
            {
                missed.push((id, key, stale, error));
            }
        }
    }
    assert!(
        missed.is_empty(),
        "accepted or misdiagnosed stale references: {missed:?}"
    );
}

#[test]
fn settlement_milestones_come_from_parts_kill_decisions_and_bets() {
    for (id, expected) in [
        ("GATE-ARENA-14", &["M2", "M3"][..]),
        ("GATE-TENFOLD-13", &["M3", "M7"]),
        ("KILL-DR", &["M3"]),
        ("BET-17", &["M3", "M4"]),
    ] {
        assert_eq!(
            HypothesisRegister::reference_milestones(id).expect(id),
            expected,
            "{id}"
        );
    }
    assert!(HypothesisRegister::reference_milestones("GATE-CORR-01").is_none());
}

#[test]
fn narrowed_and_refuted_rows_distinguish_settlers_from_fallbacks() {
    let reg = HypothesisRegister::load_embedded().expect("embedded hypotheses.toml loads");
    let h15 = reg.get("H-15").expect("H-15");
    assert_eq!(h15.binds, ["BET-08"]);
    assert!(h15.settled_by.is_empty());
    let reason = h15.unsettled.as_deref().expect("unmeasured reversal");
    assert!(reason.contains("half-precision") && reason.contains("single precision"));
    for (id, expected) in [
        ("H-16", &["GATE-HAB-09", "KILL-LIVING"][..]),
        ("H-17", &["GATE-AUGUR-18", "KILL-SYNTH-TRAJOPT"]),
        ("H-23", &["GATE-PHYLUM-08", "KILL-QDMAP", "KILL-FDGRAD"]),
    ] {
        assert_eq!(
            reg.get(id).expect(id).settled_by.as_slice(),
            expected,
            "{id}"
        );
    }
}

#[test]
fn eighteen_rows_states() {
    let reg = HypothesisRegister::load_embedded().expect("embedded hypotheses.toml loads");

    let expected = [
        ("H-13", VerdictState::Narrowed, None),
        ("H-14", VerdictState::Narrowed, None),
        ("H-15", VerdictState::Refuted, None),
        ("H-16", VerdictState::Refuted, Some("as stated")),
        ("H-17", VerdictState::Narrowed, None),
        ("H-18", VerdictState::Active, None),
        ("H-19", VerdictState::Active, None),
        ("H-20", VerdictState::Narrowed, None),
        ("H-21", VerdictState::Narrowed, None),
        ("H-22a", VerdictState::Active, None),
        ("H-22b", VerdictState::Active, None),
        ("H-23", VerdictState::Narrowed, None),
        ("H-24", VerdictState::Narrowed, None),
        ("H-25", VerdictState::Active, None),
        ("H-26", VerdictState::Active, None),
        ("H-27", VerdictState::Active, None),
        ("H-28", VerdictState::Active, None),
        ("H-29", VerdictState::Active, None),
    ];

    let mut narrowed = 0usize;
    let mut refuted = 0usize;
    let mut active = 0usize;

    for (id, want_state, want_scope) in expected {
        let row = reg
            .get(id)
            .unwrap_or_else(|| panic!("missing hypothesis row {id}"));
        assert_eq!(row.state, want_state, "{id} state mismatch");
        assert_eq!(row.scope.as_deref(), want_scope, "{id} scope mismatch");
        assert!(
            !row.history.is_empty(),
            "{id} must have initial history entry"
        );
        assert_eq!(
            row.history[0].date, "2026-11-21",
            "{id} initial history entry must be dated 2026-11-21"
        );
        assert_eq!(
            row.history[0].state, want_state,
            "{id} initial history state must match current state"
        );
        assert_eq!(row.settled_by.is_empty(), id == "H-15", "{id}");
        assert_eq!(row.unsettled.is_some(), id == "H-15", "{id}");
        assert!(
            row.settling_test
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty()),
            "{id} must carry a non-empty settling_test"
        );
        match row.state {
            VerdictState::Narrowed => narrowed += 1,
            VerdictState::Refuted => refuted += 1,
            VerdictState::Active => active += 1,
            VerdictState::Deferred => panic!("unexpected DEFERRED in H-13..H-29: {id}"),
        }
    }

    assert_eq!(narrowed, 7, "expected 7 NARROWED rows in H-13..H-29");
    assert_eq!(refuted, 2, "expected 2 REFUTED rows in H-13..H-29");
    assert_eq!(active, 9, "expected 9 ACTIVE rows in H-13..H-29");

    // Each ACTIVE row names its settling test and owning gate/bet (AC2).
    let active_settling = [
        (
            "H-18",
            "phase ledger",
            &["GATE-TENFOLD-01", "GATE-TENFOLD-02", "GATE-TENFOLD-13"][..],
        ),
        ("H-19", "recovery ratios", &["BET-14"]),
        ("H-22a", "rank-agreement experiment", &["BET-17"]),
        ("H-22b", "200 paired addresses", &["KILL-DR"]),
        (
            "H-25",
            "utility-bracket gate",
            &["GATE-AUGUR-28", "KILL-AUGUR-BRACKET"],
        ),
        (
            "H-26",
            "coupling test",
            &["GATE-ARENA-14", "KILL-EXPODOMAIN"],
        ),
        (
            "H-27",
            "step-adjoint gate",
            &["GATE-KIN-10", "KILL-STEPADJOINT"],
        ),
        (
            "H-28",
            "prescribed-motion sizing gate",
            &["GATE-AUGUR-29", "KILL-SYNTH-REGRESSOR"],
        ),
        (
            "H-29",
            "visibility gates",
            &["GATE-SENS-16", "GATE-SENS-17", "KILL-VISIBILITY"],
        ),
    ];
    for (id, want_test_sub, want_gates) in active_settling {
        let row = reg.get(id).expect(id);
        assert_eq!(row.state, VerdictState::Active);
        assert!(
            row.settling_test
                .as_deref()
                .is_some_and(|s| s.contains(want_test_sub)),
            "{id} settling_test `{:?}` must mention `{want_test_sub}`",
            row.settling_test
        );
        assert_eq!(row.settled_by.as_slice(), want_gates, "{id}");
    }
}

#[test]
fn h18_information_cap() {
    // Training share 0.96 -> non-training share 0.04; information features that remove no
    // training cap at 1 / (1 - 0.04) = 1 / 0.96 = 1.041666... (~1.04x).
    let training_share: f64 = 0.96;
    let non_training_share: f64 = 1.0 - training_share;
    let cap: f64 = 1.0 / (1.0 - non_training_share);
    assert!((non_training_share - 0.04).abs() < 1e-12);
    assert!((cap - (1.0 / 0.96)).abs() < 1e-12);
    assert_eq!(format!("{cap:.2}"), "1.04");

    // Once controller acquisition is amortized, agent turns are 2/3 of elapsed time.
    let agent_share: f64 = 2.0 / 3.0;
    let non_agent_ceiling: f64 = 1.0 / agent_share;
    assert!((non_agent_ceiling - 1.5).abs() < 1e-12);
}

#[test]
fn h22a_winner_lost_example() {
    // 40 designs; cheap top ten carry true ranks (2, 3, 1, 4, 5, 6, 7, 8, 9, 10)
    // and cheap ranks 11..=40 carry true ranks 11..=40.
    let mut cheap_order_true_ranks: Vec<usize> = vec![2, 3, 1, 4, 5, 6, 7, 8, 9, 10];
    cheap_order_true_ranks.extend(11..=40);
    assert_eq!(cheap_order_true_ranks.len(), 40);

    // True best (rank 1) sits at cheap rank 3 (0-based index 2).
    let best_cheap_rank = cheap_order_true_ranks
        .iter()
        .position(|&true_rank| true_rank == 1)
        .expect("true rank 1 present")
        + 1;
    assert_eq!(best_cheap_rank, 3);

    // A cut to top 2 discards the true winner.
    let top_two_contains_best = cheap_order_true_ranks[..2].contains(&1);
    assert!(!top_two_contains_best);

    // Compute exact Kendall tau on the top 10 (45 pairs).
    let top_ten = &cheap_order_true_ranks[..10];
    let mut concordant: usize = 0;
    let mut discordant: usize = 0;
    for (i, &left) in top_ten.iter().enumerate() {
        for &right in &top_ten[(i + 1)..] {
            if left < right {
                concordant += 1;
            } else {
                discordant += 1;
            }
        }
    }
    let total_pairs = concordant + discordant;
    assert_eq!(total_pairs, 45);
    assert_eq!(concordant, 43);
    assert_eq!(discordant, 2);

    let tau: f64 = (concordant as f64 - discordant as f64) / (total_pairs as f64);
    assert!((tau - (41.0 / 45.0)).abs() < 1e-12);
    assert!(tau >= 0.9, "expected tau >= 0.9, got {tau}");
    assert_eq!(format!("{tau:.3}"), "0.911");
    assert_eq!(format!("{tau:.2}"), "0.91");
}

#[test]
fn h22b_gain_table() {
    // Known answers: 1/(1 - rho^2) = 1.96 at 0.7 (2.0x), 2.78 at 0.8 (2.8x), 5.26 at 0.9 (5.3x).
    let cases = [
        (0.7_f64, 1.0 / 0.51, "1.96", "2.0"),
        (0.8_f64, 1.0 / 0.36, "2.78", "2.8"),
        (0.9_f64, 1.0 / 0.19, "5.26", "5.3"),
    ];
    for (rho, exact, two_dp, one_dp) in cases {
        let g = h22b_paired_gain(rho);
        assert!(
            (g - exact).abs() < 1e-12,
            "rho={rho}: got {g}, want {exact}"
        );
        assert_eq!(format!("{g:.2}"), two_dp, "rho={rho} 2dp mismatch");
        assert_eq!(format!("{g:.1}"), one_dp, "rho={rho} 1dp mismatch");
    }
}

#[test]
fn h14_coverage_19_over_21() {
    // At calibration size n = 20 and target 1 - alpha = 0.90:
    // conformal rank index k = ceil((n + 1) * (1 - alpha)) = ceil(21 * 0.90) = 19,
    // nominal coverage = 19 / 21 = 0.90476... (~0.905).
    let n: usize = 20;
    let target: f64 = 0.90;
    let k: usize = (((n + 1) as f64) * target).ceil() as usize;
    assert_eq!(k, 19);

    let nominal: f64 = (k as f64) / ((n + 1) as f64);
    assert!((nominal - (19.0 / 21.0)).abs() < 1e-12);
    assert_eq!(format!("{nominal:.3}"), "0.905");
    assert!(nominal >= target && nominal < target + 1.0 / ((n + 1) as f64));

    // Finite-sample coverage standard deviation Beta(k, n + 1 - k) = Beta(19, 2): ~6.3 points.
    let a = k as f64;
    let b = ((n + 1) - k) as f64;
    let std_dev = ((a * b) / ((a + b).powi(2) * (a + b + 1.0))).sqrt();
    assert!(
        (std_dev - 0.0626).abs() < 0.005,
        "expected ~6 percentage point std dev at n=20, got {std_dev}"
    );
}

#[test]
fn refuted_rows_have_proposal_only() {
    let base = HypothesisRegister::load_embedded().unwrap();

    for (id, want_proposal_sub) in [
        ("H-15", "99% of states after scaling"),
        ("H-16", "byte model and a measured step cost"),
    ] {
        let row = base.get(id).expect(id);
        assert_eq!(row.state, VerdictState::Refuted);
        assert!(row.reversal.is_none(), "{id} must leave `reversal` absent");
        assert!(row.is_proposal_only(), "{id} must be proposal-only");
        let prop = row
            .reversal_proposed
            .as_deref()
            .expect("reversal_proposed must be present");
        assert!(
            prop.contains("no reversal recorded: not reopened"),
            "{id} reversal_proposed must record no-reversal note: `{prop}`"
        );
        assert!(
            prop.contains(want_proposal_sub),
            "{id} reversal_proposed must name proposed default `{want_proposal_sub}`: `{prop}`"
        );

        // Any history entry trying to move either H-15 or H-16 is rejected by the change rule.
        let mut attempt = base.clone();
        let target = attempt.get_mut(id).expect(id);
        target.state = VerdictState::Active;
        target.history.push(HistoryEntry {
            date: "2026-12-20".to_owned(),
            state: VerdictState::Active,
            evidence: "attempted move on proposal-only refuted row".to_owned(),
            kind: EvidenceKind::GateMeasurement,
            record: Some("GATE-TEST:rec-01".to_owned()),
            reversal_met: true,
            owner_decision: None,
        });
        let violations = check_change_rule(&base, &attempt);
        assert!(
            violations
                .iter()
                .any(|v| v.rule == RULE_PROPOSAL_ONLY_CANNOT_MOVE && v.row_id == id),
            "{id}: expected RULE_PROPOSAL_ONLY_CANNOT_MOVE, got {violations:?}"
        );
    }

    // Negative control (N00-12): H-19 leaves ACTIVE with no history entry citing a gate record.
    let mut h19_unlogged = base.clone();
    h19_unlogged.get_mut("H-19").unwrap().state = VerdictState::Refuted;
    let v_unlogged = check_change_rule(&base, &h19_unlogged);
    assert!(
        v_unlogged
            .iter()
            .any(|v| v.rule == RULE_STATE_CHANGE_WITHOUT_ENTRY && v.row_id == "H-19"),
        "H-19 leaving ACTIVE without history entry must fail change rule: {v_unlogged:?}"
    );

    let mut h19_no_rec = base.clone();
    let h19 = h19_no_rec.get_mut("H-19").unwrap();
    h19.state = VerdictState::Narrowed;
    h19.history.push(HistoryEntry {
        date: "2026-12-20".to_owned(),
        state: VerdictState::Narrowed,
        evidence: "unrecorded recovery ratio claim".to_owned(),
        kind: EvidenceKind::GateMeasurement,
        record: None,
        reversal_met: false,
        owner_decision: None,
    });
    let v_no_rec = check_change_rule(&base, &h19_no_rec);
    assert!(
        v_no_rec
            .iter()
            .any(|v| v.rule == RULE_NEW_ENTRY_MISSING_RECORD && v.row_id == "H-19"),
        "H-19 leaving ACTIVE without cited gate record must fail change rule: {v_no_rec:?}"
    );
}

#[test]
fn published_figures_resolve_to_source_register_rows_2() {
    let root = repo_root();
    let source_reg =
        sources::load(&root.join("registries/sources.toml")).expect("load registries/sources.toml");
    let reg = HypothesisRegister::load_embedded().unwrap();

    let mut cited_total = BTreeSet::new();
    for id in SECOND_EIGHTEEN_IDS {
        let row = reg.get(id).unwrap();
        assert!(
            !row.sources.is_empty(),
            "{id}: must list resolving SRC-* source-register entries"
        );
        for src_id in &row.sources {
            let src = source_reg.get(src_id).unwrap_or_else(|| {
                panic!("{id}: source `{src_id}` not found in registries/sources.toml")
            });
            assert_ne!(
                src.weakest_mark,
                EffectiveMark::U,
                "{id}: source `{src_id}` has mark U (non-citable)"
            );
            cited_total.insert(src_id.clone());
        }
    }
    assert!(
        cited_total.len() >= 40,
        "expected rich multi-source provenance across H-13..H-29, got {}",
        cited_total.len()
    );
}

#[test]
fn printed_table_matches_n00_12_and_committed_printout() {
    let reg = HypothesisRegister::load_embedded().unwrap();
    let actual_18 = render_hypotheses_table_rows(&reg, Some(&SECOND_EIGHTEEN_IDS));
    let expected_18 = concat!(
        "| ID | Hypothesis | State | What survives | Where it binds |\n",
        "|---|---|---|---|---|\n",
        "| H-13 | Requirements replace rewards | NARROWED | Bounded-time requirements as the acceptance metric and as a falsification score. Not a replacement for shaped rewards | Missions are requirements; training keeps reward terms (BET-24) |\n",
        "| H-14 | Conformal reality bands | NARROWED | Coverage within one calibrated robot and task family, varying by about six points at n = 20. Nothing for designs that were never built | Ground issues bands per calibrated family and refuses elsewhere (BET-28) |\n",
        "| H-15 | Half precision | REFUTED | The condition number times half-precision round-off is at or above one in 37–64% of sampled contact states, and refinement alone costs more than the single-precision factorization | Not built. Single precision with diagonal scaling (BET-08). No gate tests the proposed half-precision reversal |\n",
        "| H-16 | Living multiphysics in every world | REFUTED as stated | Full-room fluid is out of memory by orders of magnitude, and coupled cloth and cable at batch speed are out of reach on present foundations. A contact-level film-friction law and rigid proxies are the Solid substitutes; whether they reproduce the failures of coupled models is untested | The film law and the proxies are Solid. The proxy-adequacy pilot decides the proxies' claim and whether a coupled island is ever funded; islands are Moonshot (BET-36) |\n",
        "| H-17 | From mission to design by solving | NARROWED | Trajectory optimization with design variables as local refinement (about 12 degrees of freedom, up to 17 parameters, 4–10 minutes). Polynomial synthesis only inside the symbolic library's caps. Monotone catalog selection of actuators, batteries and compute, with no measured timing. The pass rate of synthesized designs under independent closed-loop evaluation is unknown | A bounded exact synthesis lane, a refinement lane and catalog selection; continuation is Moonshot, on the CPU; every synthesized candidate passes the ordinary ladder |\n",
        "| H-18 | Information, not the engine, is the lever | ACTIVE | No instrumented design session exists. Where every candidate is trained, training is about 96% of an illustrative campaign and information features that do not remove training cap near 1.04×. Once controller acquisition is amortized, agent turns are about two thirds of elapsed time. Which regime a mission is in is a measurement | The ten-fold test measures decisions, with a phase ledger and three single-change ablations |\n",
        "| H-19 | A thin layer over an incumbent would do | ACTIVE | Decided by a measured recovery ratio, not by a count of gaps. Documented engine-internal gaps: a mixed-topology batch with run-to-run replay; a Metal tier. Unconfirmed gaps, to be checked before they are relied on: replay of one world outside its batch; solver-internal certificates. In the incumbent documents read, run-to-run determinism, heterogeneous worlds and the fastest solver sit on different solver paths, so each is available and their conjunction is not shown | The ten-fold test has three arms and reports how much of the gain a composed incumbent recovers; the design says what it does if that arm ties (BET-14) |\n",
        "| H-20 | Proof-guided control | NARROWED | Reduced-order barrier shields with a statistically measured margin. No full-order certificates | An energy-budget tier and runtime filters, classed Tested (BET-25) |\n",
        "| H-21 | Policy inheritance | NARROWED | No published figure measures a small typed parameter edit from parent to child. Transfer from a multi-embodiment prior to a similar body costs about 2–25% of a from-scratch run stopped at matched return; the one parent-to-child figure is about 50%. Single-limb topology edits: 33–100%. Chained inheritance risks loss of plasticity and narrows morphological diversity | Inheritance for parameter edits must beat an early-stopped from-scratch control per edit class before it is the default. Resets follow a measured regression of an audit twin, with a depth schedule as fallback (BET-16) |\n",
        "| H-22a | Rank fidelity between rungs | ACTIVE | No published rank agreement between a shared policy and specialists was found. The nearest figure, 0.40, compares a critic with its own policy. A high rank correlation does not protect the winner: with 40 designs and the true best at cheap rank 3, τ is 0.91 on the top ten and a cut to two discards it | The rank-agreement experiment is the decisive early experiment of the program, and it reports containment and regret beside τ (BET-17) |\n",
        "| H-22b | The fast tier as a paired control | ACTIVE | A paired correction gains 1/(1 − ρ²) before cost: 2.0× at 0.7, 2.8× at 0.8, 5.3× at 0.9. The correlation is unmeasured and is reported separately for continuous metrics and for binary outcomes | The tier-correction ledger |\n",
        "| H-23 | A family per dispatch | NARROWED | Fewer rounds are plausible; measured compute gains in published population methods are about 3–4×. Paired finite-difference gradients are unproven over long contact-rich horizons | Families per dispatch, with short-horizon paired differences |\n",
        "| H-24 | A geometric-algebra tree policy | NARROWED | Invariance to heading and to description conventions is necessary, and augmentation recovers most of it. There is no locomotion evidence for the geometric-algebra specifics: expect 0–1.3× | A Moonshot experiment with a plain morphology transformer as the control arm (BET-30) |\n",
        "| H-25 | Brackets on what a body can achieve | ACTIVE | A controller-independent upper bound and an achieved lower bound on task utility; controller effort stops only when a checked upper bound falls below a competitor's lower bound. The bound is often vacuous for contact-rich full-order tasks | Utility brackets and the dominance stop in mission queries and the studio |\n",
        "| H-26 | Common randomness compiled from the task | ACTIVE | Separate address domains for world fields, absolute time and task-triggered events keep paired draws paired across retiming and topology changes. A paired contrast's variance scales with 1 − ρ. Any change in a marginal distribution is a failure of the mechanism | Exposure domains and the coupling test in the task layer; randomness by address |\n",
        "| H-27 | Step adjoints with short-horizon joint training | ACTIVE | Implicit-function adjoints through the converged contact solve are exact for a fixed active set and cheap. Several incumbents differentiate their step, so this is no differentiator. Gradients say nothing about outcomes decided by a change of contact sequence | Moonshot, off the critical path |\n",
        "| H-28 | Placement and sizing along a prescribed motion | ACTIVE | Inverse dynamics is linear in inertial parameters and contact forces for a fixed motion, so placement and sizing is one cone program. Its certificate excludes a motion, not a design; gear ratios are enumerated; link lengths are not variables | The prescribed-motion sizing query of the mission engine |\n",
        "| H-29 | Visibility and observability in sensor placement | ACTIVE | Visibility along a motion with the robot's own limbs and payload as occluders is a cheap, missing analysis. The observability index is exact only without bias states. The share of estimated-state failures it explains is unknown | Visibility under self-occlusion, and sensor mounts as design variables |\n",
    );
    assert_eq!(actual_18, expected_18);

    // Committed docs/registers/HYPOTHESES.md matches fresh generation byte-for-byte.
    let committed = fs::read_to_string(repo_root().join(HYPOTHESES_PRINTOUT_PATH))
        .expect("read docs/registers/HYPOTHESES.md");
    let rendered = render_hypotheses_markdown(&reg);
    assert_eq!(committed, rendered);
}

#[test]
fn eight_planted_strong_form_sentences_and_deployable_caught() {
    let reg = HypothesisRegister::load_embedded().unwrap();
    let cases = [
        (
            "H-13",
            "In this framework, requirements replace rewards for locomotion training.\n",
        ),
        (
            "H-14",
            "The report template emits a reality band for an unbuilt design.\n",
        ),
        (
            "H-15",
            "Contact solves run in half precision on tensor cores.\n",
        ),
        (
            "H-16",
            "We simulate full multiphysics in every world at batch speed.\n",
        ),
        (
            "H-17",
            "Our solver delivers mission to design by solving as a general capability.\n",
        ),
        (
            "H-20",
            "The shield produces a certified controller with full-order safety certificates.\n",
        ),
        (
            "H-20",
            "The shield exports a deployable safety filter and deployable controller.\n",
        ),
        (
            "H-24",
            "Geometric-algebra tree policies provide a clear advantage over plain transformers.\n",
        ),
        (
            "H-27",
            "Differentiability through contact is our unique differentiator.\n",
        ),
    ];

    for (row_id, sentence) in cases {
        let findings = lint_text(&reg, "docs/planted_rows_2.md", sentence);
        assert!(
            findings
                .iter()
                .any(|f| f.row_id == row_id && f.rule == RULE_BANNED_WORDING),
            "expected hyp.banned-wording for {row_id} on `{sentence}`, got: {findings:?}"
        );
    }
}
