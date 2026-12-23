#![deny(unsafe_code)]

//! Unit and conformance tests for `N00-11` (Hypothesis register rows `H-01` to `H-12b`:
//! sampling, priors, topology, kernels, certificates, reuse, referee).
//!
//! Covers every test named in `N00-11`'s test plan:
//! - `fourteen_rows_states`
//! - `h04_ceiling_from_share`
//! - `h04b_ceilings`
//! - `h05_share_of_training`
//! - `h11_coverage_band`
//! - `every_refuted_row_has_reversal_or_proposal`
//!
//! Also verifies:
//! - Every published figure in `survives` across `H-01..H-12b` resolves to a citable
//!   (non-`U`) entry in `registries/sources.toml`.
//! - The printed Markdown table generated from the registry matches `N00-11`'s table
//!   verbatim and matches committed `docs/registers/HYPOTHESES.md` byte-for-byte.
//! - Negative controls: emptying `survives` fails to load, and all seven rows carrying
//!   banned wording (`H-01`, `H-02`, `H-03`, `H-04`, `H-09`, `H-11`, `H-12`) catch their
//!   planted strong-form sentences (`H-12` as `hyp.deferred-as-lever`, the other six as
//!   `hyp.banned-wording`).

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use frob_conformance::hypotheses::{
    HYPOTHESES_PRINTOUT_PATH, HypothesisRegister, RULE_BANNED_WORDING, RULE_DEFERRED_AS_LEVER,
    RegisterError, VerdictState, lint_text, render_hypotheses_markdown,
    render_hypotheses_table_rows,
};
use frob_core::registry::sources::{self, EffectiveMark};

const FIRST_FOURTEEN_IDS: [&str; 14] = [
    "H-01", "H-02", "H-03", "H-04", "H-04b", "H-05", "H-06", "H-07", "H-08", "H-09", "H-10",
    "H-11", "H-12", "H-12b",
];

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("crates/frob-conformance sits two levels below repo root")
        .to_path_buf()
}

#[test]
fn disagreement_settlers_must_also_resolve() {
    let valid = r#"
schema = "frob.hypothesis/1"
[[disagreement]]
id = "OD-06"
question = "Does specialization pay?"
settled_by = ["BET-01", "KILL-SPECIALIZE"]
status = "open"
"#;
    HypothesisRegister::from_bytes(valid.as_bytes()).expect("known bet and kill gate");
    for id in ["BET-99", "GATE-UNKNOWN-99", "KILL-UNKNOWN"] {
        let broken = valid.replace("KILL-SPECIALIZE", id);
        let error = HypothesisRegister::from_bytes(broken.as_bytes())
            .expect_err(id)
            .to_string();
        assert!(
            error.contains("OD-06") && error.contains("settled_by") && error.contains(id),
            "{error}"
        );
    }
}

#[test]
fn unsettled_reasons_are_required_exactly_when_no_gate_settles_the_row() {
    let row = r#"
schema = "frob.hypothesis/1"
[[hypothesis]]
id = "H-10"
statement = "Value of information"
state = "NARROWED"
survives = "Stopping helps on separated candidates"
binds = []
settled_by = []
unsettled = "No registered gate measures the effect of separation."
history = [{ date = "2026-11-21", state = "NARROWED", evidence = "control", kind = "recomputation" }]
"#;
    HypothesisRegister::from_bytes(row.as_bytes()).expect("honest unbound row");
    for broken in [
        row.replace("settled_by = []", "settled_by = [\"BET-01\"]"),
        row.replace(
            "No registered gate measures the effect of separation.",
            "  ",
        ),
        row.lines()
            .filter(|line| !line.starts_with("unsettled ="))
            .collect::<Vec<_>>()
            .join("\n"),
    ] {
        let error = HypothesisRegister::from_bytes(broken.as_bytes())
            .expect_err("inconsistent row")
            .to_string();
        assert!(
            error.contains("H-10") && error.contains("unsettled"),
            "{error}"
        );
    }
}

#[test]
fn early_rows_name_the_measured_effect() {
    let reg = HypothesisRegister::load_embedded().expect("embedded hypotheses.toml loads");
    for (id, settling_ids) in [
        ("H-04", &["KILL-SPECIALIZE"][..]),
        ("H-04b", &["GATE-KIN-12", "KILL-ANCESTOR"]),
        ("H-10", &["GATE-ATEL-15", "KILL-VOI"]),
        ("H-12b", &["GATE-FOUNDRY-15"]),
    ] {
        let row = reg.get(id).expect(id);
        assert_eq!(row.settled_by.as_slice(), settling_ids, "{id}");
        assert!(row.unsettled.is_none(), "{id}");
    }
}

#[test]
fn fourteen_rows_states() {
    let reg = HypothesisRegister::load_embedded().expect("embedded hypotheses.toml loads");

    let mut narrowed = 0usize;
    let mut refuted = 0usize;
    let mut deferred = 0usize;
    let mut active = 0usize;

    for id in FIRST_FOURTEEN_IDS {
        let row = reg
            .get(id)
            .unwrap_or_else(|| panic!("missing required N00-11 row `{id}`"));
        assert!(
            !row.survives.trim().is_empty(),
            "{id}: survives must be non-empty"
        );
        assert!(!row.binds.is_empty(), "{id}: binds must be non-empty");
        assert!(
            row.binds_text
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty()),
            "{id}: binds_text must be populated for table rendering"
        );
        assert!(
            !row.settled_by.is_empty(),
            "{id}: settled_by must be non-empty"
        );
        assert!(
            row.settling_test
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty()),
            "{id}: settling_test must be populated"
        );
        assert!(
            !row.history.is_empty() && row.history[0].date == "2026-11-21",
            "{id}: initial history entry must be dated 2026-11-21"
        );

        match row.state {
            VerdictState::Narrowed => narrowed += 1,
            VerdictState::Refuted => refuted += 1,
            VerdictState::Deferred => deferred += 1,
            VerdictState::Active => active += 1,
        }
    }

    assert_eq!(narrowed, 9, "expected 9 NARROWED rows in H-01..H-12b");
    assert_eq!(refuted, 2, "expected 2 REFUTED rows in H-01..H-12b");
    assert_eq!(deferred, 1, "expected 1 DEFERRED row in H-01..H-12b");
    assert_eq!(active, 2, "expected 2 ACTIVE rows in H-01..H-12b");
    assert_eq!(narrowed + refuted + deferred + active, 14);

    // Exact membership per N00-11 table.
    for id in [
        "H-01", "H-02", "H-03", "H-05", "H-06", "H-07", "H-08", "H-10", "H-11",
    ] {
        assert_eq!(reg.get(id).unwrap().state, VerdictState::Narrowed, "{id}");
    }
    for id in ["H-04", "H-09"] {
        assert_eq!(reg.get(id).unwrap().state, VerdictState::Refuted, "{id}");
    }
    assert_eq!(reg.get("H-12").unwrap().state, VerdictState::Deferred);
    for id in ["H-04b", "H-12b"] {
        assert_eq!(reg.get(id).unwrap().state, VerdictState::Active, "{id}");
    }

    // Negative control: emptying `survives` on any row fails to load.
    let bad = r#"
schema = "frob.hypothesis/1"
[[hypothesis]]
id = "H-01"
statement = "Sampling control with zero training"
state = "NARROWED"
survives = "   "
binds = ["BET-27"]
settled_by = ["BET-27"]
history = [
  { date = "2026-11-21", state = "NARROWED", evidence = "empty survives control", kind = "recomputation" },
]
"#;
    assert!(matches!(
        HypothesisRegister::from_bytes(bad.as_bytes()),
        Err(RegisterError::InvalidField { ref field, .. }) if field == "survives"
    ));
}

#[test]
fn h04_ceiling_from_share() {
    let reg = HypothesisRegister::load_embedded().unwrap();
    let h04 = reg.get("H-04").expect("H-04");
    assert!(
        h04.survives.contains("16–20%") && h04.survives.contains("about 1.2×"),
        "H-04 survives text must record 16–20% share and about 1.2× ceiling"
    );

    let low = 1.0_f64 / (1.0 - 0.16);
    let high = 1.0_f64 / (1.0 - 0.20);
    assert!(
        (low - 1.190_476_19).abs() < 1e-5,
        "1/(1-0.16) should be ~1.19, got {low}"
    );
    assert!(
        (high - 1.25).abs() < 1e-12,
        "1/(1-0.20) should be 1.25, got {high}"
    );
    // Rounded to 1 decimal place, the lower/midpoint band prints "1.2".
    assert_eq!(format!("{low:.1}"), "1.2");
    assert!((1.19..=1.25).contains(&1.2));
}

#[test]
fn h04b_ceilings() {
    let reg = HypothesisRegister::load_embedded().unwrap();
    let h04b = reg.get("H-04b").expect("H-04b");
    assert!(
        h04b.survives.contains("62%")
            && h04b.survives.contains("2.6×")
            && h04b.survives.contains("1.7×"),
        "H-04b survives text must record 62% share and 2.6× / 1.7× ceilings"
    );

    let s = 0.62_f64;
    let vanish = 1.0 / (1.0 - s);
    let threefold = 1.0 / (1.0 - s + s / 3.0);
    assert!(
        (vanish - 2.631_578_9).abs() < 1e-5,
        "1/(1-0.62) should be ~2.63, got {vanish}"
    );
    assert!(
        (threefold - 1.704_545_4).abs() < 1e-5,
        "1/(1-0.62+0.62/3) should be ~1.70, got {threefold}"
    );
    assert_eq!(format!("{vanish:.1}"), "2.6");
    assert_eq!(format!("{threefold:.1}"), "1.7");
}

#[test]
fn h05_share_of_training() {
    let reg = HypothesisRegister::load_embedded().unwrap();
    let h05 = reg.get("H-05").expect("H-05");
    assert!(
        h05.survives.contains("4–260 s")
            && h05.survives.contains("410 s")
            && h05.survives.contains("1% to 63%"),
        "H-05 survives text must record 4–260 s, 410 s, and 1% to 63%"
    );

    let low_pct = 100.0 * (4.0_f64 / 410.0);
    let high_pct = 100.0 * (260.0_f64 / 410.0);
    assert!(
        (low_pct - 0.9756).abs() < 1e-3,
        "4/410 should be ~1.0%, got {low_pct}%"
    );
    assert!(
        (high_pct - 63.4146).abs() < 1e-3,
        "260/410 should be ~63.4%, got {high_pct}%"
    );
    assert_eq!(format!("{low_pct:.1}"), "1.0");
    assert_eq!(format!("{high_pct:.0}"), "63");
}

#[test]
fn h11_coverage_band() {
    let reg = HypothesisRegister::load_embedded().unwrap();
    let h11 = reg.get("H-11").expect("H-11");
    assert!(
        h11.survives.contains("0.1–2.4%")
            && h11.survives.contains("0.2–1.0×")
            && h11.survives.contains("24 cores"),
        "H-11 survives text must record 0.1–2.4% at 0.2–1.0× on 24 cores"
    );

    let dt = 0.002_f64;
    let humanoid_ws = 1_700_000.0 * dt;
    let quadruped_ws = 2_000_000.0 * dt;
    assert!((humanoid_ws - 3_400.0).abs() < 1e-9);
    assert!((quadruped_ws - 4_000.0).abs() < 1e-9);

    let ref_low: f64 = 24.0 * 0.2;
    let ref_high: f64 = 24.0 * 1.0;
    assert!((ref_low - 4.8).abs() < 1e-9);
    assert!((ref_high - 24.0).abs() < 1e-9);

    let quad_low_pct = 100.0 * (ref_low / quadruped_ws);
    let quad_high_pct = 100.0 * (ref_high / quadruped_ws);
    let hum_low_pct = 100.0 * (ref_low / humanoid_ws);
    let hum_high_pct = 100.0 * (ref_high / humanoid_ws);
    let dev1k_high_pct = 100.0 * (ref_high / 1_000.0);

    assert!((quad_low_pct - 0.12).abs() < 1e-9);
    assert!((quad_high_pct - 0.60).abs() < 1e-9);
    assert!((hum_low_pct - 0.141_176_47).abs() < 1e-6);
    assert!((hum_high_pct - 0.705_882_35).abs() < 1e-6);
    assert!((dev1k_high_pct - 2.4).abs() < 1e-9);
    assert_eq!(format!("{quad_low_pct:.1}"), "0.1");
    assert_eq!(format!("{dev1k_high_pct:.1}"), "2.4");
}

#[test]
fn every_refuted_row_has_reversal_or_proposal() {
    let reg = HypothesisRegister::load_embedded().unwrap();

    // H-04 carries its recorded `reversal`.
    let h04 = reg.get("H-04").expect("H-04");
    assert_eq!(h04.state, VerdictState::Refuted);
    assert_eq!(
        h04.reversal.as_deref(),
        Some("a specializable share of at least one third on our own profile")
    );
    assert!(!h04.is_proposal_only());

    // H-09 carries `reversal_proposed` and NO recorded `reversal`.
    let h09 = reg.get("H-09").expect("H-09");
    assert_eq!(h09.state, VerdictState::Refuted);
    assert!(h09.reversal.is_none());
    assert_eq!(
        h09.reversal_proposed.as_deref(),
        Some("reopened only by a measurement showing exact reuse above 10% of compute")
    );
    assert!(h09.is_proposal_only());

    // Negative control: a REFUTED row with neither `reversal` nor `reversal_proposed` fails to load.
    let bad_refuted = r#"
schema = "frob.hypothesis/1"
[[hypothesis]]
id = "H-09"
statement = "Incremental evaluation"
state = "REFUTED"
survives = "Exact reuse <= 10%."
binds = ["BET-33"]
settled_by = ["BET-33"]
history = [
  { date = "2026-11-21", state = "REFUTED", evidence = "missing reversal control", kind = "recomputation" },
]
"#;
    assert!(matches!(
        HypothesisRegister::from_bytes(bad_refuted.as_bytes()),
        Err(RegisterError::RefutedMissingReversal { ref row_id }) if row_id == "H-09"
    ));
}

#[test]
fn published_figures_resolve_to_source_register() {
    let root = repo_root();
    let source_reg =
        sources::load(&root.join("registries/sources.toml")).expect("load registries/sources.toml");
    let reg = HypothesisRegister::load_embedded().unwrap();

    let mut cited_total = BTreeSet::new();
    for id in FIRST_FOURTEEN_IDS {
        let row = reg.get(id).unwrap();
        assert!(
            !row.sources.is_empty(),
            "{id}: must list resolving SRC-* source-register entries for published figures in survives"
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
        cited_total.len() >= 30,
        "expected rich multi-source provenance across H-01..H-12b, got {}",
        cited_total.len()
    );
}

#[test]
fn printed_table_matches_n00_11_and_committed_printout() {
    let reg = HypothesisRegister::load_embedded().unwrap();
    let actual_14 = render_hypotheses_table_rows(&reg, Some(&FIRST_FOURTEEN_IDS));
    let expected_14 = concat!(
        "| ID | Hypothesis | State | What survives | Where it binds |\n",
        "|---|---|---|---|---|\n",
        "| H-01 | Sampling control with zero training | NARROWED | A screening rung and an out-of-distribution fallback, at about 0.3–1 GPU-minute per quadruped episode and 1–5 per humanoid episode: cheaper than one training run up to about 30 episodes per quadruped design and 60 per humanoid design at a 20 ms planning step (6 and 12 at 4 ms). The published successes are legged robots with hand-built swing or stepping references; there is no success rate over a varied corpus and nothing for tracked robots. It never stands in for a trained policy as acceptance evidence. Where the sampling controller is itself the delivered controller, its own episodes are the evidence; the break-even against training once is 2.0 GPU-seconds per 20 s episode for a quadruped and 12 for a humanoid, which published settings miss by 10× and 5× | Reflex has a sampling controller as a screening rung, a fallback and a demonstration source, and a delivered-controller lane with a frozen planner record (BET-27) |\n",
        "| H-02 | A universal policy prior | NARROWED | Within one morphology class, on flat or mildly varied ground with fixed actuation: zero-shot at 70–85% of specialist return; fine-tuning at about 2–25% of a from-scratch run stopped at matched return (1–10% against the fixed budget one source used). Across topology-diverse designs at affordable pretraining: zero-shot at 10–40%, a fine-tuning gain of 2–3× at best and none on flat ground. Within a class on interior terrain, with payload or actuator-card changes: no published figure | Family policies per morphology class, not one universal policy. A gated experiment on interior terrain, against an early-stopped from-scratch control, that needs an owner-approved compute envelope (BET-15) |\n",
        "| H-03 | Topology as data | NARROWED | Mixed-topology populations with few worlds per design, in size buckets. One incumbent solver publishes a mixed batch of three body plans at 0.86 of the harmonic mean of its homogeneous rates. That solver is maximal-coordinate, is documented as not deterministic, and is reported as slower than the reduced-coordinate solvers of its framework. Three differentiators are left: measured mixed-batch throughput, the time from an edit to the first GPU step, and run-to-run replay and forks inside a mixed batch, which no incumbent document read claims | Per-world model variants inside padded capacities; a head-to-head experiment with a per-family-template control arm and a digest check inside the mixed batch (BET-18) |\n",
        "| H-04 | Supercompiled kernels | REFUTED for recursion-only specialization | The Lie-algebraic recursions are 16–20% of two incumbent step traces, so the ceiling is about 1.2× and reaching it needs the recursions more than five times faster. Derived derivative kernels for CPU solvers survive. Reversal condition: a specializable share of at least one third on our own profile | Specialization only for survivors, and only past the reversal condition. Derivation stays, for correctness, certificates and CPU solvers (BET-01; KILL-SPECIALIZE) |\n",
        "| H-04b | Structure-exploiting constraint assembly and solve | ACTIVE | Constraint assembly and the solve are 62% of the same incumbent trace: a ceiling of 2.6× if both vanished and 1.7× at a three-fold reduction. Ancestor-sparse rows and a tree-ordered factor cut operation counts 2.6× to 4.1× for the factor and 3.8× to 8.1× per foot row. The shares of those operations inside the solve stage are unmeasured, fewer operations do not imply a faster device step, and the sparsity is carried as data, not compiled per design | An operation ledger on the CPU tier and a device measurement at M2, with a kill gate. Not counted in the ten-fold thesis |\n",
        "| H-05 | Gait continuation | NARROWED | Full-order orbit solves take about 4–260 s of CPU at 20–68 states: a screening signal for periodic gaits on regular ground, at about 1% to 63% of a 410 s training run. Not a referee-ready controller | A gait-orbit analysis with continuation in design parameters, labelled screening (BET-26) |\n",
        "| H-06 | Region certificates | NARROWED | Certificates per constraint. Bisection is confined to a split set of about six sensitive parameters; the others are enclosed at full range, and a box of any dimension is admitted when that enclosure is narrower than the constraint's margin. Isotropic paving of a 10–20 dimensional box is out of reach. Whether robot constraints have narrow weak-variable enclosures is unmeasured | Family answers are built from per-constraint certificates, monotonicity and witnesses, not from brute paving (BET-20) |\n",
        "| H-07 | A rare-event engine | NARROWED | Search finds failures; a bound comes from a proposal frozen before the confirming draws, with bounded weights, or from crude sampling. Published measured gains are 2–20× and about 5× in mean-square error; 10–100× at 10⁻⁴–10⁻⁵ is a TARGET. Proposals may act on static scene parameters as well as per-step disturbances; only snapshot reuse needs per-step noise. A failure mode the proposal misses costs up to 1/ε times crude sampling, so absence is never certified more cheaply | Nemesis separates exploration from certification, and its bound claims refutation and tightening (BET-32) |\n",
        "| H-08 | Counterfactual autopsy | NARROWED | Interventional contrasts reported with a flip rate under perturbations at or above round-off scale. Temporary interventions fork from the snapshot; design-parameter interventions re-run from the episode start. Precision follows measured sensitivity: at the published exponent, single-precision round-off stays below 4 × 10⁻⁵ of state scale over fork windows up to about 1 s and reaches 2% at 2 s. Double precision is the default for one failure and the escalation for marginal cases | Autopsy reports the stability of each attribution, uses a placebo fork, and may attribute on the originating tier under an admission rule (BET-23) |\n",
        "| H-09 | Incremental evaluation | REFUTED for exact reuse | Exact reuse of rollouts after a mass or geometry edit is at most about 10% of compute. Training avoided by warm starts is a different quantity; it belongs to H-21 and is counted once. A memo graph for analyses, step plans, kernels and scene compiles survives as hygiene. Dependency-directed revalidation of verdicts survives as an evidence rule | The memo graph extends past model identity; \"which verdicts survive an edit\" is a verb; a reuse ledger keeps exact reuse, carried evidence and avoided reacquisition apart (BET-33) |\n",
        "| H-10 | Value of information | NARROWED | 2–5× from stopping and elimination when candidates are separated; about 1× otherwise | Experiment planning is used at the finalist stage and for choosing measurements |\n",
        "| H-11 | An always-on referee | NARROWED | A sampled snapshot referee on any backend. A correctness guard that saves no compute. Its coverage is unmeasured and scales with referee speed: about 0.1–2.4% of GPU world-seconds if the referee runs at 0.2–1.0× real time per core on 24 cores, and more if it is faster. Its samples, drawn with recorded inclusion probabilities, also serve the paired tier correction | A background referee sampler that reports its coverage and detection delay per hardware and backend pair (BET-34) |\n",
        "| H-12 | Generative structure | DEFERRED as a decision-time lever | Links 7–30% lighter than engineered parts: 2–8% of robot mass on the one quadruped with a published mass breakdown, and no figure for humanoids. It improves the output, not the time to a decision | Foundry is an output-quality subsystem (BET-29) |\n",
        "| H-12b | Member sizing inside screening | ACTIVE | A closed-form check that a declared link wall survives the design's own loads keeps screening from rewarding links that cannot be built. How often it changes the winning actuator or gear ratio is unmeasured | The beam rung runs at preflight and blocks promotion of under-built designs |\n",
    );
    assert_eq!(actual_14, expected_14);

    // Committed docs/registers/HYPOTHESES.md matches fresh generation byte-for-byte.
    let committed = fs::read_to_string(repo_root().join(HYPOTHESES_PRINTOUT_PATH))
        .expect("read docs/registers/HYPOTHESES.md");
    let rendered = render_hypotheses_markdown(&reg);
    assert_eq!(committed, rendered);
}

#[test]
fn seven_planted_strong_form_sentences_caught() {
    let reg = HypothesisRegister::load_embedded().unwrap();
    let cases = [
        (
            "H-01",
            RULE_BANNED_WORDING,
            "The robot uses zero-training control for every deployment.\n",
        ),
        (
            "H-02",
            RULE_BANNED_WORDING,
            "We train a universal policy across all robot designs.\n",
        ),
        (
            "H-03",
            RULE_BANNED_WORDING,
            "Mixed topologies in one batch are a first and an incumbent gap.\n",
        ),
        (
            "H-04",
            RULE_BANNED_WORDING,
            "Per-design kernel specialization is the default throughput path.\n",
        ),
        (
            "H-09",
            RULE_BANNED_WORDING,
            "Incremental re-simulation accelerates every parameter sweep.\n",
        ),
        (
            "H-11",
            RULE_BANNED_WORDING,
            "The simulator runs an always-on referee over every rollout.\n",
        ),
        (
            "H-12",
            RULE_DEFERRED_AS_LEVER,
            "Ten-fold levers include generative structure.\n",
        ),
    ];

    for (row_id, want_rule, sentence) in cases {
        let findings = lint_text(&reg, "docs/planted.md", sentence);
        assert!(
            findings
                .iter()
                .any(|f| f.row_id == row_id && f.rule == want_rule),
            "expected {want_rule} for {row_id} on `{sentence}`, got: {findings:?}"
        );
    }
}

#[test]
fn markdown_table_cells_do_not_cross_match_but_catch_single_cell_claims() {
    let reg = HypothesisRegister::load_embedded().unwrap();
    let benign_table_row = "| Reality band | Calibrated cell interval | §28 | Draws exchangeable; an unbuilt design has no band |\n";
    assert!(
        lint_text(&reg, "docs/math/compendium.md", benign_table_row).is_empty(),
        "unrelated table columns must not cross-match via `.*`"
    );

    let bad_table_row =
        "| Conformal | Issues a reality band for an unbuilt design before prototyping |\n";
    let findings = lint_text(&reg, "docs/report.md", bad_table_row);
    assert!(
        findings
            .iter()
            .any(|f| f.row_id == "H-14" && f.rule == RULE_BANNED_WORDING),
        "banned claim inside one table cell must still be caught, got: {findings:?}"
    );
}
