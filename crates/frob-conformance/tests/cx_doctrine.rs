#![deny(unsafe_code)]
//! N09-CX. Exercise the real loader and seeder on isolated catalogue copies.
#[path = "support/cx_doctrine.rs"]
pub mod doctrine;

use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use doctrine::{IDS, TABLE, check, render};
use frob_conformance::alloc::{AllocationLedger, BlockStatus};
use frob_conformance::catalogue;
use frob_conformance::control_runner::{
    ControlEval, ControlRunnerConfig, evaluate_control_default, expect_matches,
};
use frob_conformance::controls::{ControlReason, check_registry, serialize_controls_file};
use frob_conformance::counterexamples::{
    CxValidationOptions, RULE_GATES_PATH, RuleGates, SeedOutput, seed_tree,
    serialize_counterexamples_file, validate,
};
use frob_conformance::gates_v0::{GATES_PATH, GateRegistry};
use frob_conformance::pilots::{PilotStatus, load_register};
use frob_conformance::tiers::Milestone;
use frob_core::testkit::registry::{
    CONTROLS_PATH, COUNTEREXAMPLES_PATH, Control, ControlState, Controls, Counterexample,
    Counterexamples,
};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn chapter() -> Vec<Counterexample> {
    let ws = root();
    let (all, _) = Counterexamples::load(&ws).unwrap();
    assert_eq!(check(&all, &CxValidationOptions::for_root(&ws)).unwrap(), 3);
    IDS.map(|id| all.get(id).unwrap().clone()).to_vec()
}

/// The live allocation ledger with every filled or closed block downgraded to reserved.
/// A catalogue copy holding only the Doctrine rows must not fail because a later
/// chapter's filled block (N39-CX, CX-401 to CX-427) is absent from it.
fn subset_allocations() -> AllocationLedger {
    let mut ledger = AllocationLedger::load(&root()).unwrap();
    for block in &mut ledger.blocks {
        if matches!(block.status, BlockStatus::Filled | BlockStatus::Closed) {
            block.status = BlockStatus::Reserved;
        }
    }
    ledger
}

fn scratch(name: &str) -> PathBuf {
    let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
    let base = std::env::var_os("FROB_CX_SCRATCH")
        .map_or_else(|| PathBuf::from(env!("CARGO_TARGET_TMPDIR")), PathBuf::from);
    fs::create_dir_all(&base).unwrap();
    let dir = base.join(format!("{name}-{}-{now}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    for path in [COUNTEREXAMPLES_PATH, RULE_GATES_PATH, GATES_PATH] {
        fs::create_dir_all(dir.join(path).parent().unwrap()).unwrap();
        fs::copy(root().join(path), dir.join(path)).unwrap();
    }
    writeln!(io::stdout().lock(), "CX_SCRATCH {name} {}", dir.display()).unwrap();
    dir
}

fn write_rows(dir: &Path, rows: &[Counterexample]) {
    fs::write(
        dir.join(COUNTEREXAMPLES_PATH),
        serialize_counterexamples_file(rows),
    )
    .unwrap();
}

fn control<'a>(out: &'a SeedOutput, id: &str) -> &'a Control {
    let controls: Vec<_> = out.controls.iter().filter(|c| c.seed == id).collect();
    assert_eq!(controls.len(), 1, "control count for {id}");
    controls[0]
}

fn reject(name: &str, raw: &str, reason: &str) {
    let dir = scratch(name);
    fs::write(dir.join(COUNTEREXAMPLES_PATH), raw).unwrap();
    let ws = root();
    let allocations = subset_allocations();
    let opts = CxValidationOptions {
        allocations: Some(&allocations),
        ..CxValidationOptions::for_root(&ws)
    };
    let error = Counterexamples::load(&dir)
        .map_err(|err| err.to_string())
        .and_then(|(rows, _)| check(&rows, &opts))
        .unwrap_err();
    assert!(error.contains(reason), "{name}: {error}");
    writeln!(io::stdout().lock(), "CX_CAUGHT {name} {reason}").unwrap();
}

#[test]
fn cx_doctrine_count() {
    let rows = chapter();
    assert_eq!(rows.len(), 3);
    reject(
        "missing-entry",
        &serialize_counterexamples_file(&rows[..2]),
        "Doctrine",
    );
}

#[test]
fn cx_doctrine_append_only() {
    let mut rows = chapter();
    assert_eq!(rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), IDS);
    rows[2].id = rows[1].id.clone();
    reject(
        "duplicate-entry",
        &serialize_counterexamples_file(&rows),
        "duplicate id",
    );
    rows[2].id = "CX-019".into();
    reject(
        "renumbered",
        &serialize_counterexamples_file(&rows),
        "Doctrine",
    );
}

#[test]
fn cx_doctrine_entry_shape() {
    let mut rows = chapter();
    let raw = serialize_counterexamples_file(&rows);
    let broken = raw.replacen(
        "control_kind = \"mutation\"",
        "control_kind = \"mutaton\"",
        1,
    );
    assert_ne!(raw, broken);
    reject("bad-kind", &broken, "mutaton");
    rows[1].rerun = None;
    reject(
        "missing-rerun",
        &serialize_counterexamples_file(&rows),
        "FACT entry",
    );
    rows[1].rerun = Some(true);
    rows[1].rerun_receipt.clear();
    reject(
        "no-receipt",
        &serialize_counterexamples_file(&rows),
        "PILOT-PT-15",
    );
}

#[test]
fn cx_doctrine_planted_by_resolves() {
    let mut rows = chapter();
    rows[2].plant[0].id = "N10a-99:missing".into();
    reject(
        "wrong-owner",
        &serialize_counterexamples_file(&rows),
        "N10a-06",
    );
}

#[test]
fn cx_doctrine_printout_round_trip() {
    let mut rows = chapter();
    let expected = fs::read_to_string(root().join(TABLE)).unwrap();
    assert_eq!(render(&rows), expected);
    rows.reverse();
    assert_eq!(render(&rows), expected);
    let input = fs::read(root().join(COUNTEREXAMPLES_PATH)).unwrap();
    let full = catalogue::print(&input).unwrap();
    assert_eq!(
        full,
        fs::read_to_string(root().join(catalogue::COUNTEREXAMPLES_PRINTOUT_PATH)).unwrap()
    );
    for row in &rows {
        assert!(full.contains(&format!("| {} | {} |", row.id, row.defined_in)));
        assert!(full.contains(&row.shortcut));
    }
    let reversed = serialize_counterexamples_file(&rows);
    let sorted = catalogue::print(reversed.as_bytes()).unwrap();
    rows.reverse();
    assert_eq!(
        sorted,
        catalogue::print(serialize_counterexamples_file(&rows).as_bytes()).unwrap()
    );
}

#[test]
fn cx_doctrine_numbers() {
    let rows = chapter();
    for (row, terms) in rows.iter().zip([
        &["400 N", "1/3 m", "one solve", "3/14 m"][..],
        &[
            "452 false admissions",
            "23,438 false exclusions",
            "65,536",
            "produced none",
        ][..],
        &[
            "1.48 to 0.92",
            "24 of 156",
            "33/32",
            "reversed every feasible label",
        ][..],
    ]) {
        for term in terms {
            assert!(row.case.contains(term), "{} missing {term}", row.id);
        }
    }
}

#[test]
fn cx_doctrine_seeded_once() {
    let dir = scratch("idempotent");
    let rows = chapter();
    write_rows(&dir, &rows);
    let pilots = load_register(&root()).unwrap();
    let first = seed_tree(&dir, Some(&pilots)).unwrap();
    let bytes = fs::read(dir.join(CONTROLS_PATH)).unwrap();
    let second = seed_tree(&dir, Some(&pilots)).unwrap();
    assert!(second.is_noop());
    assert_eq!(bytes, fs::read(dir.join(CONTROLS_PATH)).unwrap());
    assert_eq!(first.controls.len(), 3);
    let mut obligations = 0;
    for row in rows {
        let c = control(&second, &row.id);
        assert_eq!(c.id, control(&first, &row.id).id);
        assert_eq!(c.kind, row.control_kind);
        assert_eq!(c.defect, row.shortcut);
        assert_eq!(c.state == ControlState::Runnable, row.rerun == Some(true));
        obligations += usize::from(c.state == ControlState::Obligation);
        writeln!(
            io::stdout().lock(),
            "CX_ROW {} {} {:?} {} {}",
            row.id,
            c.id,
            c.state,
            row.label,
            row.plant[0].id
        )
        .unwrap();
    }
    writeln!(
        io::stdout().lock(),
        "CX_COUNTS entries=3 controls={} runnable={} obligations={obligations} findings={}",
        second.controls.len(),
        second.controls.len() - obligations,
        second.findings.findings.len()
    )
    .unwrap();
}

#[test]
fn cx_doctrine_gates_resolved() {
    let dir = scratch("gates");
    let mut rows = chapter();
    write_rows(&dir, &rows);
    let pilots = load_register(&root()).unwrap();
    // Recreate the pre-mapping state. The live doctrine map now includes D-19.
    fs::write(
        dir.join(RULE_GATES_PATH),
        RuleGates::default().to_canonical_toml(),
    )
    .unwrap();
    let initial = seed_tree(&dir, Some(&pilots)).unwrap();
    assert!(
        initial
            .findings
            .has_rule_without_gate("CX-018", &rows[2].plant[0].id)
    );
    assert!(
        initial
            .findings
            .findings
            .iter()
            .any(|f| f.entry == "CX-018" && f.dispositions.iter().any(|s| s == "gate-added"))
    );
    fs::copy(root().join(RULE_GATES_PATH), dir.join(RULE_GATES_PATH)).unwrap();
    let mapped = seed_tree(&dir, Some(&pilots)).unwrap();
    assert_eq!(control(&mapped, "CX-016").gate, ["GATE-GAUNT-09"]);
    assert_eq!(control(&mapped, "CX-017").gate, ["GATE-SPARK-08"]);
    let gates = GateRegistry::load(&dir).unwrap();
    let (rules, _) = RuleGates::load(&dir).unwrap();
    assert_eq!(
        control(&mapped, "CX-018").gate,
        rules.resolve_rule_ids(&rows[2].rule_ids, &gates)
    );
    assert!(
        !mapped
            .findings
            .has_rule_without_gate("CX-018", &rows[2].plant[0].id)
    );
    rows[0].rule_ids.retain(|id| id != "GATE-GAUNT-09");
    reject(
        "missing-gate",
        &serialize_counterexamples_file(&rows),
        "CX-016 rule_ids",
    );
}

fn assert_no_control(c: &Control) {
    assert_eq!(c.state, ControlState::Obligation);
    let gate = &c.gate[0];
    let text = format!(
        r#"# synthetic gate attempting to pass with only a pending control
schema = "frob.gates/1"
[[gate]]
id = "{gate}"
claim = "known-answer"
claim_id = "{gate}"
section = "38.15"
threshold = "synthetic"
milestone = "M0"
tier = ["G0:host"]
controls = ["{}"]
[[gate.part]]
milestone = "M0"
status = "pass"
measured = "synthetic"
evidence = []
recorded = {{ date = "2026-11-24", session = "synthetic", implemented_by = "" }}
"#,
        c.id
    );
    let gates = GateRegistry::parse_str(&text, GATES_PATH).unwrap();
    let raw = serialize_controls_file(std::slice::from_ref(c));
    let controls = Controls::parse_str(&raw, CONTROLS_PATH).unwrap();
    let report = check_registry(&gates, &controls);
    assert!(
        report
            .findings
            .iter()
            .any(|f| f.record == *gate && f.reason == ControlReason::NoControl)
    );
}

#[test]
fn cx_doctrine_obligation_until_rerun() {
    let dir = scratch("transition");
    let mut rows = chapter();
    let live = load_register(&root()).unwrap();
    let mut pending = live.clone();
    for case in &mut rows {
        case.rerun = Some(false);
        case.rerun_receipt.clear();
    }
    let p = pending.get_mut("PILOT-PT-01").unwrap();
    p.results.clear();
    p.status = PilotStatus::Registered;
    write_rows(&dir, &rows);
    let before = seed_tree(&dir, Some(&pending)).unwrap();
    for id in IDS {
        assert_no_control(control(&before, id));
    }
    write_rows(&dir, &chapter());
    let after = seed_tree(&dir, Some(&live)).unwrap();
    assert_eq!(control(&before, "CX-016").id, control(&after, "CX-016").id);
    assert_eq!(control(&after, "CX-016").state, ControlState::Runnable);
}

#[test]
fn cx_doctrine_joint_receipts() {
    let ws = root();
    let mut rows = chapter();
    let reg = load_register(&ws).unwrap();
    let allocations = subset_allocations();
    let opts = CxValidationOptions {
        allocations: Some(&allocations),
        ..CxValidationOptions::with_pilots(&ws, &reg)
    };
    // Use two already-reproduced pilots to test a fully licensed scratch
    // case without inventing a successful wheel run.
    let receipts =
        ["PILOT-PT-07", "PILOT-PT-01"].map(|id| reg.get(id).unwrap().results[0].receipt.clone());
    let validate_copy = |records: &[Counterexample]| {
        let raw = serialize_counterexamples_file(records);
        validate(
            &Counterexamples::parse_str(&raw, COUNTEREXAMPLES_PATH).unwrap(),
            &opts,
        )
    };
    rows[2].label = "FACT synthetic PILOT-PT-07 PILOT-PT-01".into();
    rows[2].rerun = Some(true);
    rows[2].rerun_receipt = receipts.join(" ");
    assert!(
        validate_copy(&rows)
            .unwrap()
            .runnable
            .contains(&"CX-018".to_owned())
    );
    for invalid in [
        receipts[0].clone(),
        format!("{} {}", receipts[1], receipts[0]),
        format!("{} {}", receipts[0], receipts[0]),
    ] {
        rows[2].rerun_receipt = invalid;
        assert!(validate_copy(&rows).is_err());
    }
    rows[2].label = "FACT synthetic PILOT-PT-17 PILOT-PT-999".into();
    rows[2].rerun = Some(false);
    rows[2].rerun_receipt.clear();
    assert!(
        validate_copy(&rows)
            .unwrap_err()
            .iter()
            .any(|e| e.detail.contains("PILOT-PT-999"))
    );
}

#[test]
fn cx_doctrine_comparator_pair() {
    let dir = scratch("comparator");
    let out = seed_tree(&dir, Some(&load_register(&root()).unwrap())).unwrap();
    let ctrl = control(&out, "CX-016");
    let path = ctrl.fixture.as_ref().unwrap();
    assert_eq!(path, "fixtures/gauntlet/cx016_method_experiments.toml");
    let valid = fs::read_to_string(root().join(path)).unwrap();
    let cfg = ControlRunnerConfig::new(dir.clone(), Milestone::M0);
    let evaluate = |text: &str| {
        fs::create_dir_all(dir.join(path).parent().unwrap()).unwrap();
        fs::write(dir.join(path), text).unwrap();
        evaluate_control_default(ctrl, "GATE-GAUNT-09", &cfg)
    };
    let ControlEval::Failed { observed } = evaluate(&valid) else {
        panic!("failed to catch both CX-016 requests")
    };
    assert!(expect_matches(&ctrl.expect, &observed));
    for fixed in [
        valid.replacen("claims_advantage = true", "claims_advantage = false", 1),
        valid.replace("ships = \"specialized\"", "ships = \"generic\""),
    ] {
        assert!(matches!(evaluate(&fixed), ControlEval::DidNotFail { .. }));
    }
    assert!(matches!(
        evaluate("# synthetic\ninvalid"),
        ControlEval::Stale { .. }
    ));
}
