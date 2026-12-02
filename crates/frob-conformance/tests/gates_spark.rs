#![deny(unsafe_code)]

//! Spark gate register unit tests (`N21c-32`, §21.24, §21.26, §40).
//!
//! Covers every named test of the `N21c-32` test plan plus mechanism-register
//! contract sync, milestone-exit completeness, and D0 report determinism.

use std::collections::BTreeSet;
use std::fs;

use frob_conformance::reasons::workspace_root;
use frob_conformance::register::kill::{KillDecision, KillOutcome, decisions_in_force};
use frob_conformance::register::row::{Claim, Status};
use frob_conformance::register::spark::{
    SPARK_CONTRACT_MD_REL, SPARK_GATE_IDS, SPARK_GATE_SPECS, SPARK_KILL_IDS, SPARK_KILL_SPECS,
    SPARK_MECHANISMS, SparkFindingKind, check_spark_register, extract_mechanism_register_block,
    load_spark_declarations, render_mechanism_register_markdown, spark_rows_due_at,
};
use frob_conformance::register::validate::{
    Register, ValidationContext, load as load_register, parse_register_bytes,
    validate as validate_register,
};
use frob_core::contract::{ClaimKind, GateDecl, GateRole};
use frob_core::testkit::registry::{Controls, LastSeen};

fn load_live() -> (Register, Controls, Vec<GateDecl>) {
    let root = workspace_root();
    let reg =
        load_register(&root.join("registries/gates.toml")).expect("load registries/gates.toml");
    let (controls, _) = Controls::load(&root).expect("load registry/controls.toml");
    let decls = load_spark_declarations(&root).expect("load frob-kernels/contract.toml decls");
    (reg, controls, decls)
}

fn mark_all_spark_controls_caught(controls: &Controls) -> Controls {
    let cloned: Vec<_> = controls
        .all()
        .iter()
        .map(|c| {
            let mut item = c.clone();
            if item.gate.iter().any(|g| g.starts_with("GATE-SPARK-")) {
                item.last_seen = Some(LastSeen {
                    caught: true,
                    session: "session:test-spark".to_owned(),
                    date: "2026-12-02".to_owned(),
                });
            }
            item
        })
        .collect();
    let raw = frob_conformance::controls::serialize_controls_file(&cloned);
    Controls::parse_str(&raw, "synthetic-controls.toml").expect("reparse synthetic controls")
}

#[test]
fn register_has_16_gates_8_kills() {
    let (reg, controls, decls) = load_live();
    assert_eq!(SPARK_GATE_IDS.len(), 16);
    assert_eq!(SPARK_KILL_IDS.len(), 8);
    assert_eq!(SPARK_GATE_SPECS.len(), 16);
    assert_eq!(SPARK_KILL_SPECS.len(), 8);

    let report = check_spark_register(&reg, &controls, &decls, &BTreeSet::new());
    assert!(
        report.ok,
        "live Spark register must pass all checks; findings={:?}",
        report.findings
    );
    assert_eq!(report.gate_count, 16);
    assert_eq!(report.kill_count, 8);
    assert_eq!(report.mechanism_count, 15);

    // Every Spark gate has non-empty controls and assigned execution tier(s).
    for g in &report.gates {
        assert!(!g.controls.is_empty(), "{} missing controls", g.id);
        assert!(
            !g.tier.is_empty() && !g.tier.iter().any(|t| t == "unassigned"),
            "{} has unassigned tier {:?}",
            g.id,
            g.tier
        );
        assert!(!g.measured_by.is_empty(), "{} missing measured_by", g.id);
    }

    // Every Spark kill gate is present in the ledger and has deciding bead(s).
    for k in &report.kills {
        assert!(!k.ledger_pending, "{} missing from gates.toml", k.id);
        assert!(!k.decided_by.is_empty(), "{} missing decided_by", k.id);
    }

    // Also verify all 16 Spark gates and their NC-0414..NC-0429 controls have zero BD-025
    // findings and bidirectional links in live gates.toml + controls.toml.
    let v0_gates = frob_conformance::gates_v0::GateRegistry::load(&workspace_root())
        .expect("load gates_v0 GateRegistry");
    let reg_check = frob_conformance::controls::check_registry(&v0_gates, &controls);
    let spark_controls: BTreeSet<&str> = report
        .gates
        .iter()
        .flat_map(|g| g.controls.iter().map(String::as_str))
        .collect();
    let spark_findings: Vec<_> = reg_check
        .findings
        .iter()
        .filter(|f| {
            SPARK_GATE_IDS.contains(&f.record.as_str())
                || spark_controls.contains(f.record.as_str())
        })
        .collect();
    assert!(
        spark_findings.is_empty(),
        "Spark gates/controls must have zero BD-025 registry_check findings, got: {spark_findings:?}"
    );
    for g in &report.gates {
        for cid in &g.controls {
            let ctrl = controls
                .get(cid)
                .unwrap_or_else(|| panic!("control {cid} for {} missing from controls.toml", g.id));
            assert!(
                ctrl.gate.iter().any(|gid| gid == &g.id),
                "control {cid} must link back to {}",
                g.id
            );
        }
    }
}

#[test]
fn pass_requires_record() {
    let (mut reg, controls, decls) = load_live();
    let caught_controls = mark_all_spark_controls_caught(&controls);

    let row = reg.get_mut("GATE-SPARK-00").expect("GATE-SPARK-00");
    row.parts[0].status = Status::Pass;
    // Deliberately leave measured, commit, fingerprint, seed empty.
    row.parts[0].measured.clear();
    row.parts[0].commit.clear();
    row.parts[0].fingerprint.clear();
    row.parts[0].seed.clear();

    let report = check_spark_register(&reg, &caught_controls, &decls, &BTreeSet::new());
    assert!(!report.ok);
    assert!(
        report
            .findings
            .iter()
            .any(|f| f.id == "GATE-SPARK-00" && f.kind == SparkFindingKind::PassMissingRecord),
        "expected PassMissingRecord, got {:?}",
        report.findings
    );

    // Also confirm register validator rejects pass without record.
    let ctx = ValidationContext {
        controls: Some(caught_controls.clone()),
        ..ValidationContext::default()
    };
    let reg_v = validate_register(&reg, &ctx);
    assert!(
        reg_v
            .iter()
            .any(|v| v.gate_id.as_deref() == Some("GATE-SPARK-00")),
        "expected N40-01 register validator finding on GATE-SPARK-00 pass without record"
    );

    // Supplying all four fields (measured != threshold, commit, fingerprint, seed) clears check (2).
    let row = reg.get_mut("GATE-SPARK-00").expect("GATE-SPARK-00");
    row.parts[0].measured =
        "K-cay-step compiled and ran on CUDA rtx4090 and Metal m5-ultra: max_ulp=0".to_owned();
    row.parts[0].commit = "0123456789abcdef0123456789abcdef01234567".to_owned();
    row.parts[0].fingerprint =
        "fp:1111111111111111111111111111111111111111111111111111111111111111".to_owned();
    row.parts[0].seed = "0".to_owned();

    let ok_report = check_spark_register(&reg, &caught_controls, &decls, &BTreeSet::new());
    assert!(
        ok_report.ok,
        "valid pass record with caught control should pass, got {:?}",
        ok_report.findings
    );
}

#[test]
fn record_must_be_measurement() {
    let (mut reg, controls, decls) = load_live();
    let caught_controls = mark_all_spark_controls_caught(&controls);

    let row = reg.get_mut("GATE-SPARK-07").expect("GATE-SPARK-07");
    let copied_threshold = row.threshold.clone().expect("threshold text");
    row.parts[0].status = Status::Pass;
    row.parts[0].measured = copied_threshold;
    row.parts[0].commit = "0123456789abcdef0123456789abcdef01234567".to_owned();
    row.parts[0].fingerprint =
        "fp:2222222222222222222222222222222222222222222222222222222222222222".to_owned();
    row.parts[0].seed = "42".to_owned();

    let report = check_spark_register(&reg, &caught_controls, &decls, &BTreeSet::new());
    assert!(!report.ok);
    assert!(
        report.findings.iter().any(|f| {
            f.id == "GATE-SPARK-07" && f.kind == SparkFindingKind::MeasuredEqualsThreshold
        }),
        "expected MeasuredEqualsThreshold when measured repeats threshold text, got {:?}",
        report.findings
    );
}

#[test]
fn pass_requires_caught_controls() {
    let (mut reg, controls, decls) = load_live();

    // Live controls.toml has NC-0415 as obligation with last_seen = None (uncaught).
    let row = reg.get_mut("GATE-SPARK-01").expect("GATE-SPARK-01");
    row.parts[0].status = Status::Pass;
    row.parts[0].measured =
        "exhaustive f32 sqrt/rcp 2^32 bits=0_diff, 1e9 ops max_ulp=0, contraction=0".to_owned();
    row.parts[0].commit = "abcdef0123456789abcdef0123456789abcdef01".to_owned();
    row.parts[0].fingerprint =
        "fp:3333333333333333333333333333333333333333333333333333333333333333".to_owned();
    row.parts[0].seed = "7".to_owned();

    let report = check_spark_register(&reg, &controls, &decls, &BTreeSet::new());
    assert!(!report.ok);
    assert!(
        report
            .findings
            .iter()
            .any(|f| f.id == "GATE-SPARK-01" && f.kind == SparkFindingKind::UncaughtControl),
        "expected UncaughtControl on pass with uncaught NC-0415, got {:?}",
        report.findings
    );
}

#[test]
fn no_blank_after_milestone() {
    let (mut reg, controls, decls) = load_live();
    let mut closed = BTreeSet::new();
    closed.insert("M0".to_owned());

    // On the uncommitted M0 tree, GATE-SPARK-00/01/07/08 are not-run with no detail -> must fail check (4).
    let report = check_spark_register(&reg, &controls, &decls, &closed);
    assert!(!report.ok);
    for id in [
        "GATE-SPARK-00",
        "GATE-SPARK-01",
        "GATE-SPARK-07",
        "GATE-SPARK-08",
    ] {
        assert!(
            report
                .findings
                .iter()
                .any(|f| f.id == id && f.kind == SparkFindingKind::BlankAfterMilestone),
            "expected BlankAfterMilestone for {id} after M0 close, got {:?}",
            report.findings
        );
    }

    // Giving each closed M0 row an explicit explanatory detail (e.g. pending compute envelope) clears check (4).
    for id in [
        "GATE-SPARK-00",
        "GATE-SPARK-01",
        "GATE-SPARK-07",
        "GATE-SPARK-08",
    ] {
        let row = reg.get_mut(id).expect("spark M0 row");
        row.parts[0].detail =
            Some("blocked: awaiting E1 device compute-envelope approval".to_owned());
    }
    let cleared = check_spark_register(&reg, &controls, &decls, &closed);
    assert!(
        cleared.ok,
        "explicit detail on closed M0 not-run rows should satisfy check (4), got {:?}",
        cleared.findings
    );
}

#[test]
fn one_claim_per_gate() {
    // Two claims on one gate (array form and comma-joined string form) must both fail parsing.
    let two_claims_array = r#"schema = "frob.gates/1"

[[gate]]
id = "GATE-SPARK-00"
kind = "convergence"
claim = ["known-answer", "fidelity"]
claim_id = "GATE-SPARK-00"
section = "21.24"
threshold = "one dialect source"
milestone = "M0"
tier = ["G1:host"]
controls = ["NC-0414"]

[[gate.part]]
milestone = "M0"
status = "not-run"
measured = ""
evidence = []
recorded = { date = "", session = "", implemented_by = "" }
"#;
    assert!(
        parse_register_bytes(two_claims_array.as_bytes(), "two-claims-array.toml").is_err(),
        "array of two claims on GATE-SPARK-00 must fail"
    );

    let two_claims_str = r#"schema = "frob.gates/1"

[[gate]]
id = "GATE-SPARK-00"
kind = "convergence"
claim = "known-answer, fidelity"
claim_id = "GATE-SPARK-00"
section = "21.24"
threshold = "one dialect source"
milestone = "M0"
tier = ["G1:host"]
controls = ["NC-0414"]

[[gate.part]]
milestone = "M0"
status = "not-run"
measured = ""
evidence = []
recorded = { date = "", session = "", implemented_by = "" }
"#;
    assert!(
        parse_register_bytes(two_claims_str.as_bytes(), "two-claims-str.toml").is_err(),
        "comma-joined two claims on GATE-SPARK-00 must fail"
    );

    // Claim differing from the chapter's single claim is also caught by check (1).
    let (mut reg, controls, decls) = load_live();
    reg.get_mut("GATE-SPARK-02").expect("GATE-SPARK-02").claim = Some(Claim::Performance);
    let report = check_spark_register(&reg, &controls, &decls, &BTreeSet::new());
    assert!(
        report
            .findings
            .iter()
            .any(|f| f.id == "GATE-SPARK-02" && f.kind == SparkFindingKind::ClaimMismatch),
        "expected ClaimMismatch when GATE-SPARK-02 claim changes, got {:?}",
        report.findings
    );
}

#[test]
fn kill_state_machine() {
    // 1. Outcome outside the four valid values must be rejected at parse time.
    let bad_outcome = r#"schema = "frob.gates/1"

[[gate]]
id = "KILL-KIR"
kind = "kill"
section = "21.24"
trigger = "derivation toolchain cannot express >20%"
fallback = "hand-written Rust and dialect"
decided = "M2"
mode = "exit"
reads = ["GATE-SPARK-02"]
decision = [{ outcome = "waived", adr = "docs/adr/ADR-KILL-KIR-M2.md", date = "2026-12-02", session = "s1", receipts = [] }]
"#;
    assert!(
        parse_register_bytes(bad_outcome.as_bytes(), "bad-kill-outcome.toml").is_err(),
        "outcome outside not-fired/fired/not-reached/deferred must be rejected"
    );

    // 2. Missing ADR on a kill decision must fail check (5).
    let (mut reg, controls, decls) = load_live();
    reg.get_mut("KILL-KIR")
        .expect("KILL-KIR")
        .kill
        .decisions
        .push(KillDecision {
            outcome: KillOutcome::NotReached,
            adr: String::new(),
            date: "2026-12-02".to_owned(),
            session: "session:test".to_owned(),
            receipts: Vec::new(),
            exit: Some("M2".to_owned()),
            scope: None,
            reading: None,
            deferred_to: None,
            reason: None,
            fallback_form: None,
        });
    let r_no_adr = check_spark_register(&reg, &controls, &decls, &BTreeSet::new());
    assert!(
        r_no_adr
            .findings
            .iter()
            .any(|f| f.id == "KILL-KIR" && f.kind == SparkFindingKind::KillMissingAdr),
        "expected KillMissingAdr, got {:?}",
        r_no_adr.findings
    );

    // 3. Deferred entry without deferred_to and reason must fail check (5).
    let (mut reg, controls, decls) = load_live();
    reg.get_mut("KILL-METAL")
        .expect("KILL-METAL")
        .kill
        .decisions
        .push(KillDecision {
            outcome: KillOutcome::Deferred,
            adr: "docs/adr/ADR-KILL-METAL-M2.md".to_owned(),
            date: "2026-12-02".to_owned(),
            session: "session:test".to_owned(),
            receipts: Vec::new(),
            exit: Some("M2".to_owned()),
            scope: None,
            reading: None,
            deferred_to: None,
            reason: None,
            fallback_form: None,
        });
    let r_def = check_spark_register(&reg, &controls, &decls, &BTreeSet::new());
    assert!(
        r_def
            .findings
            .iter()
            .any(|f| f.id == "KILL-METAL" && f.kind == SparkFindingKind::KillDeferredIncomplete),
        "expected KillDeferredIncomplete, got {:?}",
        r_def.findings
    );

    // 4. Not-fired without receipt must fail check (5).
    let (mut reg, controls, decls) = load_live();
    reg.get_mut("KILL-D1")
        .expect("KILL-D1")
        .kill
        .decisions
        .push(KillDecision {
            outcome: KillOutcome::NotFired,
            adr: "docs/adr/ADR-KILL-D1-M2.md".to_owned(),
            date: "2026-12-02".to_owned(),
            session: "session:test".to_owned(),
            receipts: Vec::new(),
            exit: Some("M2".to_owned()),
            scope: None,
            reading: None,
            deferred_to: None,
            reason: None,
            fallback_form: None,
        });
    let r_nf = check_spark_register(&reg, &controls, &decls, &BTreeSet::new());
    assert!(
        r_nf.findings
            .iter()
            .any(|f| f.id == "KILL-D1" && f.kind == SparkFindingKind::KillNotFiredMissingReceipt),
        "expected KillNotFiredMissingReceipt, got {:?}",
        r_nf.findings
    );

    // 5. Two entries for one scope: the later entry is in force, and fired prints fallback text.
    let (mut reg, controls, decls) = load_live();
    let metal = reg.get_mut("KILL-METAL").expect("KILL-METAL");
    metal.kill.decisions.push(KillDecision {
        outcome: KillOutcome::Deferred,
        adr: "docs/adr/ADR-KILL-METAL-M2.md".to_owned(),
        date: "2026-12-01".to_owned(),
        session: "session:test".to_owned(),
        receipts: Vec::new(),
        exit: Some("M2".to_owned()),
        scope: None,
        reading: None,
        deferred_to: Some("M3".to_owned()),
        reason: Some("awaiting M5 Ultra driver update".to_owned()),
        fallback_form: None,
    });
    metal.kill.decisions.push(KillDecision {
        outcome: KillOutcome::Fired,
        adr: "docs/adr/ADR-KILL-METAL-M3.md".to_owned(),
        date: "2026-12-02".to_owned(),
        session: "session:test".to_owned(),
        receipts: vec!["rcpt:aaaa".to_owned()],
        exit: Some("M3".to_owned()),
        scope: None,
        reading: None,
        deferred_to: None,
        reason: None,
        fallback_form: None,
    });
    let active = decisions_in_force(reg.get("KILL-METAL").expect("KILL-METAL"), &reg);
    assert_eq!(active.len(), 1);
    let active_entry = active
        .get(&None)
        .copied()
        .expect("whole-row KILL-METAL decision in force");
    assert_eq!(active_entry.outcome, KillOutcome::Fired);
    assert_eq!(active_entry.adr, "docs/adr/ADR-KILL-METAL-M3.md");

    let r_fired = check_spark_register(&reg, &controls, &decls, &BTreeSet::new());
    assert!(
        r_fired.ok,
        "valid deferred -> fired transition should pass check (5), got {:?}",
        r_fired.findings
    );
    let metal_status = r_fired
        .kills
        .iter()
        .find(|k| k.id == "KILL-METAL")
        .expect("KILL-METAL status row");
    assert!(
        metal_status.state.starts_with("fired: "),
        "fired kill gate must print fallback text, got: {}",
        metal_status.state
    );
    assert!(!metal_status.fallback.is_empty());
}

#[test]
fn one_record_per_identifier() {
    // Planted second record for a Spark identifier in gates.toml fails load with duplicate-id.
    let root = workspace_root();
    let raw = fs::read_to_string(root.join("registries/gates.toml")).expect("read gates.toml");
    let dup = format!(
        "{raw}\n\n[[gate]]\nid = \"GATE-SPARK-00\"\nkind = \"convergence\"\nclaim = \"known-answer\"\nclaim_id = \"GATE-SPARK-00\"\nsection = \"21.24\"\nthreshold = \"duplicate planted record\"\nmilestone = \"M0\"\ntier = [\"G1:host\"]\ncontrols = [\"NC-0414\"]\n\n[[gate.part]]\nmilestone = \"M0\"\nstatus = \"not-run\"\nmeasured = \"\"\nevidence = []\nrecorded = {{ date = \"\", session = \"\", implemented_by = \"\" }}\n"
    );
    let err = parse_register_bytes(dup.as_bytes(), "dup-spark.toml")
        .expect_err("planted duplicate GATE-SPARK-00 must fail load with duplicate-id");
    assert!(
        err.iter()
            .any(|v| v.reason == "duplicate-id" && v.gate_id.as_deref() == Some("GATE-SPARK-00")),
        "expected duplicate-id violation on load for planted duplicate GATE-SPARK-00, got: {err:?}"
    );

    // Defense in depth: check_spark_register also flags an in-memory duplicate record.
    let (mut dup_reg, controls, decls) = load_live();
    let cloned_row = dup_reg.get("GATE-SPARK-00").expect("GATE-SPARK-00").clone();
    dup_reg.gates.push(cloned_row);
    let spark_report = check_spark_register(&dup_reg, &controls, &decls, &BTreeSet::new());
    assert!(
        spark_report
            .findings
            .iter()
            .any(|f| { f.id == "GATE-SPARK-00" && f.kind == SparkFindingKind::DuplicateRecord }),
        "expected DuplicateRecord in check_spark_register, got {:?}",
        spark_report.findings
    );
}

#[test]
fn declarations_agree_with_records() {
    let (reg, controls, mut decls) = load_live();

    // Baseline live declarations pass 100%.
    let clean = check_spark_register(&reg, &controls, &decls, &BTreeSet::new());
    assert!(
        clean.ok,
        "live declarations must agree: {:?}",
        clean.findings
    );

    // Mutate claim on GATE-SPARK-08 declaration -> DeclarationClaimMismatch.
    let d8 = decls
        .iter_mut()
        .find(|d| d.id == "GATE-SPARK-08")
        .expect("GATE-SPARK-08 decl");
    d8.claim = Some(ClaimKind::Performance);
    let bad_claim = check_spark_register(&reg, &controls, &decls, &BTreeSet::new());
    assert!(
        bad_claim.findings.iter().any(|f| {
            f.id == "GATE-SPARK-08" && f.kind == SparkFindingKind::DeclarationClaimMismatch
        }),
        "expected DeclarationClaimMismatch, got {:?}",
        bad_claim.findings
    );

    // Mutate milestone_parts on GATE-SPARK-23 -> DeclarationPartsMismatch.
    let (_, _, mut decls2) = load_live();
    let d23 = decls2
        .iter_mut()
        .find(|d| d.id == "GATE-SPARK-23")
        .expect("GATE-SPARK-23 decl");
    d23.milestone_parts = vec!["M0: whole".to_owned()];
    let bad_parts = check_spark_register(&reg, &controls, &decls2, &BTreeSet::new());
    assert!(
        bad_parts.findings.iter().any(|f| {
            f.id == "GATE-SPARK-23" && f.kind == SparkFindingKind::DeclarationPartsMismatch
        }),
        "expected DeclarationPartsMismatch, got {:?}",
        bad_parts.findings
    );

    // Flip KILL-SLOT role to Owner -> DeclarationRoleMismatch (daemon owns KILL-SLOT).
    let (_, _, mut decls3) = load_live();
    let dslot = decls3
        .iter_mut()
        .find(|d| d.id == "KILL-SLOT")
        .expect("KILL-SLOT decl");
    dslot.role = GateRole::Owner;
    let bad_role = check_spark_register(&reg, &controls, &decls3, &BTreeSet::new());
    assert!(
        bad_role.findings.iter().any(|f| {
            f.id == "KILL-SLOT" && f.kind == SparkFindingKind::DeclarationRoleMismatch
        }),
        "expected DeclarationRoleMismatch on KILL-SLOT, got {:?}",
        bad_role.findings
    );
}

#[test]
fn mechanism_register_and_milestone_exit_rows() {
    // 1. All 15 mechanisms exist and frob-kernels/CONTRACT.md matches the generated table byte-for-byte.
    assert_eq!(SPARK_MECHANISMS.len(), 15);
    let root = workspace_root();
    let contract_md = fs::read_to_string(root.join(SPARK_CONTRACT_MD_REL))
        .expect("read frob-kernels/CONTRACT.md");
    let found_block = extract_mechanism_register_block(&contract_md)
        .expect("frob-kernels/CONTRACT.md must contain Spark mechanism register markers");
    assert_eq!(
        found_block,
        render_mechanism_register_markdown(),
        "mechanism register in frob-kernels/CONTRACT.md drifted from generator"
    );

    // 2. Milestone exit row sets match N21c-32 AC5 exactly.
    assert_eq!(
        spark_rows_due_at("M0"),
        vec![
            "GATE-SPARK-00",
            "GATE-SPARK-01",
            "GATE-SPARK-07",
            "GATE-SPARK-08",
        ]
    );
    assert_eq!(
        spark_rows_due_at("M2"),
        vec![
            "GATE-SPARK-02",
            "GATE-SPARK-03",
            "GATE-SPARK-04",
            "GATE-SPARK-05",
            "GATE-SPARK-06",
            "GATE-SPARK-09",
            "GATE-SPARK-10",
            "GATE-SPARK-11",
            "GATE-SPARK-12",
            "GATE-SPARK-23",
            "KILL-KIR",
            "KILL-BUCKET",
            "KILL-D1",
            "KILL-METAL",
        ]
    );
    assert_eq!(spark_rows_due_at("M3"), vec!["KILL-SLOT"]);
    assert_eq!(
        spark_rows_due_at("M4"),
        vec![
            "GATE-SPARK-13",
            "GATE-SPARK-14",
            "KILL-FLEET",
            "KILL-SPECIALIZE",
        ]
    );
    assert_eq!(spark_rows_due_at("M8"), vec!["KILL-MEGA"]);

    // 3. Canonical JSON status report is strictly D0 deterministic across repeated invocations.
    let (reg, controls, decls) = load_live();
    let r1 = check_spark_register(&reg, &controls, &decls, &BTreeSet::new())
        .to_canonical_json()
        .expect("canonical json 1");
    let r2 = check_spark_register(&reg, &controls, &decls, &BTreeSet::new())
        .to_canonical_json()
        .expect("canonical json 2");
    assert_eq!(r1, r2);
}
