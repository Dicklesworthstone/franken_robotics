#![deny(unsafe_code)]

//! N38a-05. Compile-fail cases live on ParityResult, the recorder case
//! lives alongside its scratch repository in tests/recorder.rs.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use frob_conformance::e2e::sha256::sha256_file;
use frob_conformance::oracles::{AdmissionStatus, OracleRegister, scan_and_verify_fixtures};
use frob_conformance::parity::{Comparison, ParityResult, ParityStatus, anchor, graph, process};
use frob_conformance::tiers::{
    ControlRunOutcome, GauntletReceipt, Measured, Outcome, RunOptions, builtins,
    read_and_verify_receipt, run_tier,
};
use frob_core::{evidence::ClaimKind, testkit::registry};

fn root() -> PathBuf {
    registry::root().expect("workspace")
}

fn scratch(label: &str) -> PathBuf {
    let timestamp_ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let base = std::env::var_os("BIG_SCRATCH")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let p = base.join(format!(
        "frob-parity-{label}-{}-{timestamp_ns}",
        std::process::id()
    ));
    fs::create_dir(&p).unwrap();
    p
}

#[test]
fn parity_kind_is_constant() {
    for status in [
        ParityStatus::Oracle,
        ParityStatus::PublishedAnchor,
        ParityStatus::Synthetic,
        ParityStatus::DevelopmentOracle,
    ] {
        let source = Comparison::new(status, "reference", "v1", "trial").unwrap();
        let result = ParityResult::new(source, Measured::exact("residual", "0", "m", "0"));
        assert_eq!(result.claim_kind(), ClaimKind::Parity);
        assert_eq!(result.comparison().status(), status);
        let Outcome::Pass { synthetic, .. } = result.into_outcome() else {
            panic!("expected match")
        };
        assert_eq!(synthetic, status == ParityStatus::Synthetic);
    }
    for bad in ["", " ", "line\nbreak"] {
        assert!(Comparison::new(ParityStatus::Oracle, "tool", bad, "fixture").is_err());
    }
}

#[test]
fn published_anchor_is_parity() {
    let result = anchor(42, 45, 10).unwrap();
    assert_eq!(result.claim_kind(), ClaimKind::Parity);
    assert_eq!(result.comparison().status(), ParityStatus::PublishedAnchor);
    assert!(matches!(result.into_outcome(), Outcome::Pass { .. }));
    for (value, expected) in [(90, true), (110, true), (89, false), (111, false)] {
        assert_eq!(
            matches!(
                anchor(value, 100, 10).unwrap().into_outcome(),
                Outcome::Pass { .. }
            ),
            expected
        );
    }
    assert!(anchor(42, 0, 10).is_err());
    assert!(matches!(
        anchor(51, 45, 10).unwrap().into_outcome(),
        Outcome::Fail { .. }
    ));
}

#[test]
fn wording_is_permitted_form() {
    let line = anchor(42, 45, 10).unwrap().report();
    assert_eq!(
        line,
        "claim=parity status=published-anchor matches cost-of-transport example at 45/100 within 10% on N38a-05"
    );
    assert!(!line.contains("verified"));
    assert!(
        anchor(51, 45, 10)
            .unwrap()
            .report()
            .contains("does not match")
    );
    writeln!(std::io::stdout().lock(), "{line}").unwrap();
}

#[test]
fn production_graph_clean() {
    let reg = OracleRegister::load(&root()).unwrap();
    let bins = graph::production_graph(&root(), &reg).unwrap();
    assert!(bins.contains("frob") && bins.contains("frob-verify"));
    writeln!(
        std::io::stdout().lock(),
        "PARITY_GRAPH binaries={} targets={bins:?}",
        bins.len()
    )
    .unwrap();
}

#[test]
fn production_graph_plant_caught() {
    let reg = OracleRegister::load(&root()).unwrap();
    graph::probe_dependency(&reg, "mujoco-sys", true).expect("dev-only package");
    graph::probe_dependency(&reg, "math-utils", false).expect("ordinary production dependency");
    for package in ["mujoco-sys", "pyo3_ffi", "reference-rbd-autodiff"] {
        let err = graph::probe_dependency(&reg, package, false).unwrap_err();
        assert_eq!(err, format!("foreign-dependency: frob reaches {package}"));
        writeln!(std::io::stdout().lock(), "PARITY_PLANT {err}").unwrap();
    }
}

#[test]
fn out_of_process_spawn_only() {
    // An isolated copy of a row and a byte echo program test the transport.
    // This neither admits a comparator nor records any numerical evidence.
    let reg = OracleRegister::load(&root()).unwrap();
    let mut row = reg.get("mujoco-c-f64").unwrap().clone();
    row.pin.executable = None;
    assert_eq!(process::executable(&row).unwrap_err(), "missing executable");
    let cat = Path::new("/bin/cat");
    row.pin.executable = Some(cat.display().to_string());
    row.pin.sha256 = Some(sha256_file(cat).unwrap());
    row.admission.status = AdmissionStatus::NotAdmitted;
    assert!(process::executable(&row).is_err());
    row.admission.status = AdmissionStatus::Admitted;
    let dir = scratch("child");
    let input = dir.join("input");
    let output = dir.join("output");
    let bytes = b"transport test\0\n";
    fs::write(&input, bytes).unwrap();
    assert!(process::run(&row, &input, &output, Duration::ZERO).is_err());
    assert!(!output.exists());
    let timeout = Duration::from_secs(5);
    assert_eq!(process::run(&row, &input, &output, timeout).unwrap(), bytes);
    assert!(process::run(&row, &input, &output, timeout).is_err());
    assert_eq!(fs::read(output).unwrap(), bytes);
    row.pin.sha256 = Some("0".repeat(64));
    assert!(
        process::executable(&row)
            .unwrap_err()
            .contains("does not match pin")
    );
}

#[test]
fn only_declared_non_oracle_records_are_excluded() {
    let reg = OracleRegister::load(&root()).unwrap();
    let tmp = scratch("json");
    let rel = "crates/frob-conformance/fixtures/perf/incumbent-trace.json";
    let path = tmp.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let good = fs::read_to_string(root().join(rel)).unwrap();
    fs::write(&path, &good).unwrap();
    assert!(scan_and_verify_fixtures(&tmp, &reg).unwrap().is_empty());
    for bad in [
        "{".to_owned(),
        good.replace("recorded", "oracle"),
        good.replace("frob.perf.", "unknown."),
    ] {
        fs::write(&path, bad).unwrap();
        assert!(scan_and_verify_fixtures(&tmp, &reg).is_err());
    }
    fs::write(&path, &good).unwrap();
    fs::write(path.with_file_name("other.json"), good).unwrap();
    assert!(scan_and_verify_fixtures(&tmp, &reg).is_err());
}

#[test]
fn hygiene_claim_keeps_the_rule_binding() {
    use frob_conformance::{counterexamples::RuleGates, gates_v0::GateRegistry};
    let gates = GateRegistry::load(&root()).unwrap();
    let derived = RuleGates::derive_from_workspace(&root(), &gates);
    let (registered, present) = RuleGates::load(&root()).unwrap();
    assert!(present);
    let rule = derived.get("INV-GAUNT-01").unwrap();
    assert_eq!(rule.gates, ["GATE-GAUNT-05"]);
    assert_eq!(Some(rule), registered.get("INV-GAUNT-01"));
}

#[test]
fn typed_round_trip() {
    let mut opts = RunOptions::for_scratch(root(), scratch("receipts"));
    opts.filter = Some("gate:GATE-GAUNT-05".into());
    let output = run_tier(&builtins::g2_table().unwrap(), &opts).unwrap();
    assert!(!output.has_failure, "{}", output.text_summary);
    assert!(
        output
            .text_summary
            .contains("claim=parity status=synthetic matches")
    );
    let (receipt, hash) = read_and_verify_receipt(&output.receipt_path).unwrap();
    assert_eq!(hash, output.receipt_hash);
    assert_eq!(receipt, output.receipt);
    for id in ["NC-0002", "NC-0540", "NC-0541", "NC-0542"] {
        assert!(
            receipt
                .controls
                .iter()
                .any(|c| c.id == id && c.outcome == ControlRunOutcome::Caught),
            "{id}: {:?}",
            receipt.controls
        );
    }
    assert_eq!(receipt.entries.len(), 4);
    let mut altered = receipt.clone();
    let entry = altered
        .entries
        .iter_mut()
        .find(|e| e.id == "par:se3-cayley@host")
        .unwrap();
    assert_eq!(
        entry
            .measured
            .as_ref()
            .unwrap()
            .parity
            .as_ref()
            .unwrap()
            .status(),
        ParityStatus::Synthetic
    );
    entry.synthetic = false;
    assert!(altered.to_canonical_bytes().is_err());
    let bytes = frob_core::canon::to_canonical(&altered).unwrap();
    assert!(GauntletReceipt::from_canonical_bytes(bytes.as_bytes()).is_err());
    altered
        .entries
        .iter_mut()
        .find(|e| e.id == "par:se3-cayley@host")
        .unwrap()
        .measured
        .as_mut()
        .unwrap()
        .parity = None;
    assert_ne!(altered.digest_hex().unwrap(), hash);
}
