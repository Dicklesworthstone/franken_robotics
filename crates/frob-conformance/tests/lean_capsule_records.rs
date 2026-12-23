#![deny(unsafe_code)]

//! INT-FLN-01/02. Inspect the writer's actual records against the gate run and its pins.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use frob_conformance::admission::{AdmissionRecord, AdmissionStatus, MeasureNum, MeasureRelation};
use frob_conformance::control_runner::verify_synthetic_fixture;
use frob_conformance::counterexamples::rule_gates::RuleGates;
use frob_conformance::gates_v0::GateRegistry;
use frob_conformance::reasons::workspace_root;
use frob_conformance::register::claim_ids;
use frob_conformance::tiers::{ControlRunOutcome, Tier, read_and_verify_receipt};
use frob_core::id::{Blake3, hash_blob};
use frob_core::json::{Limits, admit};
use frob_core::testkit::registry::{ControlState, Controls};

const GATES: [(&str, &str, &[&str]); 2] = [
    ("INT-FLN-01", "frob_trivial", &["NC-2693"]),
    (
        "INT-FLN-02",
        "gear_power_balance",
        &["NC-2694", "NC-2695", "NC-2696", "NC-2697", "NC-2698"],
    ),
];

fn field(json: &[u8], name: &str) -> String {
    let doc = admit(json, &Limits::default()).expect("admit JSON");
    doc.value()
        .get(name)
        .and_then(|v| v.value.as_str())
        .expect("required JSON string")
        .to_owned()
}

fn mathlib_pin(manifest: &[u8]) -> String {
    let doc = admit(manifest, &Limits::default()).expect("Lake manifest");
    let packages = doc
        .value()
        .get("packages")
        .and_then(|v| v.value.as_array())
        .expect("Lake packages");
    let mut matching = packages
        .iter()
        .filter(|p| p.value.get("name").and_then(|v| v.value.as_str()) == Some("mathlib"));
    let mathlib = matching.next().expect("Mathlib package");
    assert!(matching.next().is_none(), "ambiguous Mathlib pin");
    mathlib
        .value
        .get("rev")
        .and_then(|v| v.value.as_str())
        .expect("Mathlib revision")
        .to_owned()
}

fn check_environment(inputs: &[u8], manifest: &[u8]) -> Result<(), &'static str> {
    if field(inputs, "mathlib") != mathlib_pin(manifest) {
        return Err("environment-mismatch");
    }
    Ok(())
}

#[test]
fn capsule_env_mismatch_reported() {
    let manifest = fs::read_to_string(workspace_root().join("lean/lake-manifest.json"))
        .expect("pinned manifest");
    let pin = mathlib_pin(manifest.as_bytes());
    assert_eq!(pin.len(), 40);
    let inputs = format!(r#"{{"mathlib":"{pin}"}}"#);
    assert_eq!(
        check_environment(inputs.as_bytes(), manifest.as_bytes()),
        Ok(())
    );
    let changed = manifest.replacen(&pin, &"0".repeat(40), 1);
    assert_eq!(
        check_environment(inputs.as_bytes(), changed.as_bytes()),
        Err("environment-mismatch")
    );
}

#[test]
fn lean_controls_registered() {
    let root = workspace_root();
    let register = GateRegistry::load(&root).expect("gate register");
    let (controls, _) = Controls::load(&root).expect("control register");
    let (rules, _) = RuleGates::load(&root).expect("rule map");
    let rule = rules.get("INV-LEMMA-06").expect("capsule invariant");
    assert_eq!(rule.gates, ["INT-FLN-01", "INT-FLN-02"]);
    for (gate, _, ids) in GATES {
        let row = register.get(gate).expect("admission gate");
        assert_eq!(row.tier, ["G1:host"]);
        assert_eq!(row.controls, ids);
        assert_eq!(claim_ids::defining_rule(gate), Some("INV-LEMMA-06"));
        assert_eq!(
            row.claim_id,
            claim_ids::derive(gate, &row.claim, &row.threshold, &row.tier).expect("claim id")
        );
        assert_eq!(controls.for_gate(gate).len(), ids.len());
        for id in ids {
            let control = controls.get(id).expect("registered control");
            assert_eq!(control.seed, "INV-LEMMA-06");
            assert_eq!(control.gate, [gate]);
            assert_eq!(control.state, ControlState::Runnable);
            assert_eq!(control.due.as_deref(), Some("M5"));
            assert!(control.target.starts_with("annex:lean::"));
            let input = control.fixture.as_deref().expect("planted input");
            verify_synthetic_fixture(&root, input).expect("synthetic fixture in the workspace");
        }
    }
}

fn fact<'a>(record: &'a AdmissionRecord, name: &str) -> &'a str {
    let mut values = record.facts_reread.iter().filter(|v| v.fact == name);
    let value = values.next().expect("required admission fact");
    assert!(values.next().is_none(), "duplicate fact {name}");
    assert!(!value.path.is_empty() && !value.value.is_empty(), "{name}");
    &value.value
}

fn check_measurements(record: &AdmissionRecord) {
    use MeasureRelation::{Eq, Ge, Le};
    let expected = [
        ("wall_ms", "ms", Le, 3_600_000),
        ("peak_rss_kib", "KiB", Le, 16 * 1024 * 1024),
        ("modules", "count", Ge, 1),
        ("declarations", "count", Ge, 1),
        ("closure_bytes", "bytes", Ge, 1),
        ("blocked", "count", Eq, 0),
    ];
    assert_eq!(record.measured.len(), expected.len());
    for (name, unit, relation, limit) in expected {
        let m = record
            .measured
            .iter()
            .find(|m| m.name == name)
            .expect("required closure measurement");
        let value = m.value.expect("measured value");
        assert_eq!(m.unit, unit);
        assert_eq!(m.relation, relation);
        assert_eq!(m.threshold, MeasureNum::Int(limit));
        assert!(relation.satisfied(value, m.threshold), "{name}");
        assert!(name == "blocked" || value.as_f64() > 0.0, "{name}");
    }
}

fn read_record(root: &Path, dir: &Path, gate: &str) -> AdmissionRecord {
    let output = fs::read(dir.join("writer.json")).expect("N33a-07 writer output");
    assert_eq!(field(&output, "status"), "pass");
    let hash = Blake3::from_hex(&field(&output, "record")).expect("record digest");
    let file = format!("{hash}.json");
    assert_eq!(
        field(&output, "path"),
        format!("receipts/admissions/{gate}/{file}")
    );
    let bytes =
        fs::read(root.join("receipts/admissions").join(gate).join(file)).expect("admission record");
    assert_eq!(hash_blob(&bytes), hash);
    let record = AdmissionRecord::from_json_bytes(&bytes).expect("frob.admission/1");
    assert_eq!(
        record.to_canonical_bytes().expect("canonical").as_bytes(),
        bytes
    );
    assert_eq!(record.gate, gate);
    assert_eq!(record.foundation, "FD-FLN");
    assert_eq!(record.status, AdmissionStatus::Pass);
    assert_eq!(record.exit, 0);
    assert_ne!(record.recorded.session, record.recorded.implemented_by);
    assert!(record.command.iter().any(|s| s == "replay"));
    record
}

#[test]
#[ignore = "requires the real trivial capsule from scripts/e2e/lean_admission.sh"]
fn capsule_tamper_rejected() {
    let run = PathBuf::from(env::var_os("FROB_LEAN_ADMISSION").expect("Linux run"));
    let dir = run.join("INT-FLN-01");
    let original = fs::read(run.join("trivial.flncap")).expect("original capsule");
    let damaged = fs::read(dir.join("flipped.flncap")).expect("damaged capsule");
    let theorem = fs::read(dir.join("Trivial.olean")).expect("compiled trivial theorem");
    assert!(!theorem.is_empty());
    assert_eq!(original.len(), damaged.len());
    let mut edits = original
        .iter()
        .zip(&damaged)
        .enumerate()
        .filter(|(_, (a, b))| a != b);
    let (offset, (before, after)) = edits.next().expect("one byte changed");
    assert_eq!(before ^ after, 1);
    assert!(edits.next().is_none());
    let start = offset
        .checked_sub(theorem.len() / 2)
        .expect("payload offset");
    assert_eq!(
        original.get(start..start + theorem.len()),
        Some(theorem.as_slice())
    );
    let record = read_record(&workspace_root(), &dir, "INT-FLN-01");
    assert_eq!(
        fact(&record, "control.NC-2693"),
        "transport: byte-flipped payload"
    );
    for path in [
        dir.join("commands/payload.json"),
        run.join("peer/commands/flipped.json"),
    ] {
        let event = fs::read(path).expect("actual verifier diagnostics");
        let error = field(&event, "stderr");
        assert_eq!(field(error.as_bytes(), "class"), "transport");
        assert_eq!(field(error.as_bytes(), "outcome"), "error");
    }
}

#[test]
#[ignore = "live Linux evidence, explicitly run by scripts/e2e/lean_admission.sh"]
fn lean_capsule_records() {
    let run = PathBuf::from(env::var_os("FROB_LEAN_ADMISSION").expect("Linux run"));
    let root = workspace_root();
    let manifest = fs::read(root.join("lean/lake-manifest.json")).expect("Lake manifest");
    let pins = fs::read(run.join("pins.json")).expect("SUITE.lock pins");
    let mut binary = None;
    for (gate, theorem, ids) in GATES {
        let dir = run.join(gate);
        let record = read_record(&root, &dir, gate);
        let tool = record.covers.tool.as_ref().expect("fln subprocess");
        assert!(record.covers.crates.is_empty() && record.covers.groups.is_empty());
        assert!(tool.is_pinned());
        assert_eq!(tool.name, "fln");
        assert_eq!(tool.rev.as_deref(), Some(fact(&record, "franken_lean")));
        let hash = tool.binary_hash.as_deref().expect("checker hash");
        assert_eq!(binary.get_or_insert_with(|| hash.to_owned()).as_str(), hash);
        for pin in ["lean", "lean_commit", "mathlib", "franken_lean"] {
            assert_eq!(fact(&record, pin), field(&pins, pin));
        }
        let inputs = fact(&record, "environment").as_bytes();
        assert_eq!(field(inputs, "binary_hash"), hash);
        assert_eq!(check_environment(inputs, &manifest), Ok(()));
        if gate == "INT-FLN-02" {
            let changed = fs::read(dir.join("lake-manifest.json")).expect("mutated manifest");
            assert_eq!(
                check_environment(inputs, &changed),
                Err("environment-mismatch")
            );
        }
        assert_eq!(fact(&record, "theorem"), theorem);
        assert_eq!(fact(&record, "proof_class"), "Proved");
        assert_eq!(record.host.class, "trj");
        assert!(!fact(&record, "host").is_empty());
        assert_ne!(fact(&record, "host"), fact(&record, "peer_host"));
        for stage in ["check", "seal", "reseal", "verify"] {
            let event = fact(&record, &format!("command.{gate}.{stage}"));
            assert_eq!(field(event.as_bytes(), "output_sha256").len(), 64);
        }
        for key in [
            "capsule_sha256",
            "environment_sha256",
            "modules_sha256",
            "receipt_chain",
        ] {
            assert_eq!(fact(&record, key).len(), 64);
        }
        let axioms = admit(fact(&record, "axioms").as_bytes(), &Limits::default()).expect("axioms");
        for axiom in axioms.value().as_array().expect("axiom list") {
            assert!(matches!(
                axiom.value.as_str(),
                Some("propext" | "Quot.sound" | "Classical.choice")
            ));
        }
        check_measurements(&record);
        let receipt_hash = record.harness_receipt.as_ref().expect("harness receipt");
        let digest = Blake3::from_hex(receipt_hash).expect("receipt digest");
        let (receipt, actual) =
            read_and_verify_receipt(&run.join("receipts").join(format!("{digest}.json")))
                .expect("canonical G1 receipt");
        assert_eq!(&actual, receipt_hash);
        assert_eq!(receipt.tier, Tier::G1KnownAnswers);
        assert_eq!(receipt.seed, 0);
        assert_eq!(receipt.commit, record.repo_rev);
        assert!(!receipt.dirty && !receipt.stack_dev && receipt.planted.is_none());
        assert_eq!(receipt.stack_receipt, record.stack_receipt);
        assert_eq!(receipt.gates.len(), 1);
        assert_eq!(receipt.gates[0].id, gate);
        assert_eq!(receipt.gates[0].line, "pass");
        assert_eq!(receipt.entries.len(), 1);
        let entry = &receipt.entries[0];
        assert_eq!(entry.outcome, "pass");
        assert!(!entry.synthetic && entry.reduced.is_none());
        assert_eq!(
            entry.measured.as_ref().expect("capsule measurement").value,
            fact(&record, "capsule_sha256")
        );
        assert_eq!(record.controls.len(), ids.len());
        assert_eq!(receipt.controls.len(), ids.len());
        for &id in ids {
            assert!(record.controls.iter().any(|c| c.id == id && c.caught));
            assert!(
                receipt.controls.iter().any(|c| c.id == id
                    && c.gate == gate
                    && c.outcome == ControlRunOutcome::Caught)
            );
            assert!(!fact(&record, &format!("control.{id}")).is_empty());
        }
    }
}
