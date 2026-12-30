#![deny(unsafe_code)]

//! Unit tests and negative controls for runtime-selected planted defects (`RC2-43`).
//!
//! Covers:
//! - Parity between `frob_core::planted` and `frob_cert::planted` (standalone auditor copy):
//!   unset/empty variable, active canonical id, alias resolution, foreign crate ignored,
//!   unknown id, malformed syntax, unlisted query id, and shared abort exit code (`97`).
//! - One-time environment variable read per process and evidence tagging (`EvidenceRecord`
//!   and `GauntletReceipt` + refusal by `record_gate`).
//! - Crate catalog loading (`crates/frob-lie/src/planted.rs`) and dual-mode `mutation_guard`.
//! - Negative controls: misspelled id rejected as an error (never an outcome), no-op defect
//!   classified as `missed`, broken baseline classified as `baseline-failed` (counting as
//!   `missed` for the gate), and `planted` in a product binary or release build rejected.

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::control_runner::{
    ControlEval, ControlRunnerConfig, ControlStatus, check_mutation_guard,
    load_crate_planted_catalog, run_controls_for_gate, validate_planted_selection,
};
use frob_conformance::reasons::workspace_root;
use frob_conformance::register::record::{RecordOptions, record_gate};
use frob_conformance::tiers::{
    ControlRunOutcome, GAUNTLET_RECEIPT_SCHEMA, GauntletReceipt, Milestone, ReceiptControl,
    ReceiptCounts, ReceiptEntry, ReceiptGate, Site, Tier, write_receipt,
};
use frob_core::evidence::DetClass;
use frob_core::planted::{
    Catalog as CoreCatalog, CheckOutcome as CoreOutcome, INVALID_EXIT_CODE as CORE_EXIT,
    evaluate_raw as core_eval,
};
use frob_core::stack::BUILT_UNDER;
use frob_core::testkit::GateOutcome;
use frob_core::testkit::evidence::{EvidenceKind, EvidenceRecord, EvidenceStatus};
use frob_core::testkit::registry::{ControlOutcome, Controls};

#[path = "../../frob-cert/src/planted.rs"]
#[allow(dead_code)]
mod cert_planted_copy;

static SEQ: AtomicU64 = AtomicU64::new(0);

fn scratch_dir(label: &str) -> PathBuf {
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = base
        .join("frob-rc243")
        .join(format!("{label}-{}-{nanos}-{seq}", std::process::id()));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

#[test]
fn frob_core_and_frob_cert_planted_copies_agree_on_every_case() {
    assert_eq!(CORE_EXIT, cert_planted_copy::INVALID_EXIT_CODE);

    let ids: &[&str] = &["ad-inverse", "twist-swap", "nc-0464"];
    let aliases: &[(&str, &str)] = &[("nc-0454", "ad-inverse"), ("nc-0460", "twist-swap")];
    let core_cat = CoreCatalog::new("frob-lie", ids, aliases);
    let cert_cat = cert_planted_copy::Catalog {
        crate_name: "frob-lie",
        ids,
        aliases,
    };

    let cases: &[(Option<&str>, &str, CoreOutcome, Option<bool>)] = &[
        // No variable / empty -> inactive.
        (None, "ad-inverse", CoreOutcome::Inactive, Some(false)),
        (Some(""), "ad-inverse", CoreOutcome::Inactive, Some(false)),
        // Canonical hit and miss.
        (
            Some("frob-lie/ad-inverse"),
            "ad-inverse",
            CoreOutcome::Active,
            Some(true),
        ),
        (
            Some("frob-lie/ad-inverse"),
            "twist-swap",
            CoreOutcome::Inactive,
            Some(false),
        ),
        // Alias resolution in both directions.
        (
            Some("frob-lie/nc-0454"),
            "ad-inverse",
            CoreOutcome::Active,
            Some(true),
        ),
        (
            Some("frob-lie/ad-inverse"),
            "nc-0454",
            CoreOutcome::Active,
            Some(true),
        ),
        (
            Some("frob-lie/nc-0460"),
            "ad-inverse",
            CoreOutcome::Inactive,
            Some(false),
        ),
        // Foreign crate is always ignored, even with an id unknown to this crate.
        (
            Some("frob-algebra/ka-043"),
            "ad-inverse",
            CoreOutcome::Inactive,
            Some(false),
        ),
        (
            Some("frob-cert/nc-skip-key-order"),
            "nc-0464",
            CoreOutcome::Inactive,
            Some(false),
        ),
        // Unknown id of this crate -> invalid.
        (
            Some("frob-lie/typo-id"),
            "ad-inverse",
            CoreOutcome::InvalidSelection,
            None,
        ),
        // Malformed syntax -> invalid.
        (
            Some("ad-inverse"),
            "ad-inverse",
            CoreOutcome::InvalidSelection,
            None,
        ),
        (
            Some("frob-lie/"),
            "ad-inverse",
            CoreOutcome::InvalidSelection,
            None,
        ),
        (
            Some("/ad-inverse"),
            "ad-inverse",
            CoreOutcome::InvalidSelection,
            None,
        ),
        (
            Some("frob-lie/a/b"),
            "ad-inverse",
            CoreOutcome::InvalidSelection,
            None,
        ),
        (
            Some("frob-lie/ad inverse"),
            "ad-inverse",
            CoreOutcome::InvalidSelection,
            None,
        ),
        // Unlisted query id when own crate is selected -> invalid.
        (
            Some("frob-lie/ad-inverse"),
            "unlisted-defect",
            CoreOutcome::InvalidSelection,
            None,
        ),
    ];

    for &(raw, query, expected_core, expected_cert) in cases {
        assert_eq!(
            core_eval(raw, &core_cat, query),
            expected_core,
            "frob-core mismatch for raw={raw:?} query={query}"
        );
        assert_eq!(
            cert_planted_copy::evaluate_raw(raw, &cert_cat, query),
            expected_cert,
            "frob-cert mismatch for raw={raw:?} query={query}"
        );
    }
}

#[test]
fn frob_lie_planted_catalog_covers_all_defects_and_aliases() {
    let root = workspace_root();
    let catalog = load_crate_planted_catalog(&root, "frob-lie").expect("load frob-lie catalog");
    assert!(
        catalog.ids.len() >= 28,
        "frob-lie catalog must contain at least its 28 baseline defects, got {}",
        catalog.ids.len()
    );
    assert!(
        catalog.aliases.len() >= 4,
        "frob-lie catalog must contain at least its 4 baseline aliases, got {}",
        catalog.aliases.len()
    );
    assert_eq!(catalog.resolve("nc-0454"), Some("ad-inverse"));
    assert_eq!(catalog.resolve("nc-0458"), Some("coadjoint-inverse"));
    assert_eq!(catalog.resolve("nc-0460"), Some("twist-swap"));
    assert_eq!(catalog.resolve("nc-0461"), Some("bracket-swap"));
    assert!(catalog.contains("nc-0464"));
    assert!(catalog.contains("group-inverse"));
    assert!(!catalog.contains("nc-0464-misspelled"));
}

#[test]
fn negative_control_misspelled_id_is_error_not_outcome() {
    let root = workspace_root();
    let (controls, _) = Controls::load(&root).expect("load controls.toml");

    // Valid registered frob-lie canonical id and alias both pass pre-flight validation.
    assert_eq!(
        validate_planted_selection(&root, &controls, "frob-lie/nc-0464").unwrap(),
        ("frob-lie".to_owned(), "nc-0464".to_owned())
    );
    assert_eq!(
        validate_planted_selection(&root, &controls, "frob-lie/nc-0454").unwrap(),
        ("frob-lie".to_owned(), "nc-0454".to_owned())
    );

    // Misspelled id MUST return Err (never a ControlStatus outcome).
    let err = validate_planted_selection(&root, &controls, "frob-lie/nc-0464-typo")
        .expect_err("misspelled defect id must error");
    assert!(err.contains("unknown planted defect"), "got: {err}");

    // Malformed syntax without crate prefix MUST return Err.
    let bad_syntax = validate_planted_selection(&root, &controls, "nc-0464")
        .expect_err("missing crate/ prefix must error");
    assert!(bad_syntax.contains("malformed"), "got: {bad_syntax}");
}

#[test]
fn negative_control_noop_and_baseline_failed_force_gate_failure() {
    let controls = Controls::parse_str(
        r#"schema = "frob.gauntlet.controls/1"

[[control]]
id = "NC-9901"
seed = "GATE-TEST-01"
gate = ["GATE-TEST-01"]
kind = "mutation"
target = "frob-lie::tests::laws_c01::s2_closure_and_class"
defect = "planted defect"
expect = "classification failed"
feature = "nc-0464"
due = "M0"
state = "runnable"
"#,
        "scratch-controls.toml",
    )
    .expect("parse scratch controls");

    let cfg = ControlRunnerConfig::new(workspace_root(), Milestone::M0);

    // 1. Defect that changes nothing -> Missed -> GateOutcome::Fail.
    let noop_verdict = run_controls_for_gate("GATE-TEST-01", true, &controls, &cfg, |_, _| {
        ControlEval::DidNotFail {
            detail: "no-op defect passed".to_owned(),
        }
    });
    assert_eq!(noop_verdict.lines.len(), 1);
    assert_eq!(noop_verdict.lines[0].status, ControlStatus::Missed);
    assert_eq!(*noop_verdict.gate_line.outcome(), GateOutcome::Fail);

    // 2. Broken test itself -> BaselineFailed (counts like Missed -> GateOutcome::Fail).
    let base_verdict = run_controls_for_gate("GATE-TEST-01", true, &controls, &cfg, |_, _| {
        ControlEval::BaselineFailed {
            detail: "baseline already failed before planting".to_owned(),
        }
    });
    assert_eq!(base_verdict.lines.len(), 1);
    assert_eq!(base_verdict.lines[0].status, ControlStatus::BaselineFailed);
    assert_eq!(base_verdict.lines[0].status.as_str(), "baseline-failed");
    assert_eq!(
        base_verdict.lines[0].status.to_gate_report_outcome(),
        Some(ControlOutcome::Missed)
    );
    assert_eq!(base_verdict.missed_count(), 1);
    assert_eq!(*base_verdict.gate_line.outcome(), GateOutcome::Fail);
    let ev = base_verdict.lines[0].to_evidence_record();
    assert_eq!(ev.status, EvidenceStatus::Missed);
    assert_eq!(ev.reason.as_deref(), Some("baseline-failed"));
}

#[test]
fn evidence_records_and_receipts_carry_planted_tag_and_recorder_refuses() {
    // 1. EvidenceRecord omits "planted" when clean and writes it when tagged.
    let mut rec = EvidenceRecord::new(EvidenceKind::Gate, "GATE-DEMO-01", EvidenceStatus::Pass);
    rec.planted = None;
    let clean_json = rec.to_ndjson_line();
    assert!(
        !clean_json.contains("\"planted\""),
        "clean record must omit planted field: {clean_json}"
    );
    rec.planted = Some("frob-lie/nc-0464".to_owned());
    let tagged_json = rec.to_ndjson_line();
    assert!(
        tagged_json.contains("\"planted\":\"frob-lie/nc-0464\""),
        "tagged record must carry defect id: {tagged_json}"
    );

    // 2. GauntletReceipt round-trips `planted` and `record_gate` refuses to record it.
    let dir = scratch_dir("planted_receipt_refused");
    let receipts_dir = dir.join("target/gauntlet/receipts");
    fs::create_dir_all(&receipts_dir).expect("mkdir receipts");
    fs::create_dir_all(dir.join("registries")).expect("mkdir registries");
    fs::create_dir_all(dir.join("crates/frob-conformance/registry")).expect("mkdir conf reg");

    // Initialize a minimal git repo so commit ancestor check passes and planted check fires.
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .args(args)
            .current_dir(&dir)
            .output()
            .expect("run git");
        assert!(out.status.success(), "git {args:?} failed");
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    };
    git(&["init", "-q"]);
    git(&["config", "user.email", "test@example.com"]);
    git(&["config", "user.name", "Test"]);
    fs::write(
        dir.join("registries/gates.toml"),
        r#"schema = "frob.gates/1"

[[gate]]
id = "GATE-DEMO-01"
kind = "convergence"
claim = "known-answer"
claim_id = "clm:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
section = "38.15"
threshold = "demo"
milestone = "M0"
tier = ["G0:host"]
controls = ["NC-0001"]

[[gate.part]]
milestone = "M0"
status = "not-run"
measured = ""
evidence = []
recorded = { date = "", session = "", implemented_by = "" }
"#,
    )
    .expect("write gates.toml");
    fs::write(
        dir.join("crates/frob-conformance/registry/controls.toml"),
        r#"schema = "frob.gauntlet.controls/1"

[[control]]
id = "NC-0001"
seed = "GATE-DEMO-01"
gate = ["GATE-DEMO-01"]
kind = "planted-input"
target = "frob-conformance::test::a"
defect = "planted input"
expect = "fails with code 1"
fixture = "fixtures/a.toml"
due = "M0"
state = "runnable"
"#,
    )
    .expect("write controls.toml");
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "init"]);
    let head = git(&["rev-parse", "HEAD"]);

    let receipt = GauntletReceipt {
        schema: GAUNTLET_RECEIPT_SCHEMA.to_owned(),
        tier: Tier::G0Laws,
        filter: "GATE-DEMO-01".to_owned(),
        commit: head,
        dirty: false,
        toolchain: "nightly-2026-08-31".to_owned(),
        fingerprint: "0".repeat(64),
        seed: 0,
        profile: "debug".to_owned(),
        started: "2026-12-22T00:00:00.000Z".to_owned(),
        wall_ms: 1,
        entries: vec![ReceiptEntry {
            id: "law:demo@host".to_owned(),
            site: Site::Host,
            outcome: "pass".to_owned(),
            measured: None,
            first_diff: None,
            determinism: Some(DetClass::D0Exact),
            synthetic: false,
            reduced: None,
        }],
        controls: vec![ReceiptControl {
            id: "NC-0001".to_owned(),
            gate: "GATE-DEMO-01".to_owned(),
            outcome: ControlRunOutcome::Caught,
        }],
        gates: vec![ReceiptGate {
            id: "GATE-DEMO-01".to_owned(),
            line: "pass".to_owned(),
            reduced: None,
        }],
        counts: ReceiptCounts {
            known_answers: None,
            pass: 1,
            fail: 0,
            refused: 0,
            skipped: 0,
            obligations: 0,
        },
        session: "session:recorder".to_owned(),
        stack_receipt: BUILT_UNDER.receipt.to_string(),
        stack_dev: false,
        build_identity: "depgraph-receipt".to_owned(),
        planted: Some("frob-lie/nc-0464".to_owned()),
    };

    let bytes = receipt.to_canonical_bytes().expect("canonical bytes");
    let decoded = GauntletReceipt::from_canonical_bytes(bytes.as_bytes()).expect("decode");
    assert_eq!(decoded.planted.as_deref(), Some("frob-lie/nc-0464"));

    let (_, hash) = write_receipt(&receipts_dir, &receipt).expect("write receipt");
    let mut opts = RecordOptions::new(dir, "GATE-DEMO-01", vec![hash]);
    opts.part_milestone = Some("M0".to_owned());
    opts.session = Some("session:fresh".to_owned());
    opts.date = Some("2026-12-22".to_owned());
    opts.receipts_dir = Some(receipts_dir);
    opts.skip_global_checks = true;
    opts.lock_timeout = std::time::Duration::from_secs(5);
    let refusal = record_gate(&opts).expect_err("recorder must refuse planted receipt");
    assert_eq!(
        refusal.reason, "receipt-not-of-record",
        "expected receipt-not-of-record refusal, got: {refusal:?}"
    );
    assert!(
        refusal.detail.contains("frob-lie/nc-0464"),
        "refusal must name active planted defect: {refusal:?}"
    );
}

#[test]
fn env_var_read_once_and_unknown_id_aborts_with_exit_97() {
    // Compile a tiny standalone probe against the exact `frob-core/src/planted.rs` rules
    // (direct `rustc`, zero Cargo build overhead) proving:
    // 1. `FROB_PLANTED` is read once per process (subsequent changes to env have no effect).
    // 2. An unknown defect id for the calling crate aborts with exit code 97.
    let root = workspace_root();
    let dir = scratch_dir("planted_once_and_abort");
    let rustc = env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let planted_src = root.join("crates/frob-core/src/planted.rs");
    let probe_rs = dir.join("probe.rs");
    let probe_bin = dir.join("probe");

    fs::write(
        &probe_rs,
        format!(
            r#"#![allow(dead_code)]
#[path = {path:?}]
mod planted;

const CAT: planted::Catalog = planted::Catalog::new(
    "probe-crate",
    &["d-one", "d-two"],
    &[("alias-one", "d-one")],
);

fn main() {{
    let first = planted::is_active(&CAT, "d-one");
    let first_alias = planted::is_active(&CAT, "alias-one");
    let other = planted::is_active(&CAT, "d-two");
    let spec = planted::active_spec().unwrap_or("");
    println!("first={{first}} alias={{first_alias}} other={{other}} spec={{spec}}");
}}
"#,
            path = planted_src.to_string_lossy()
        ),
    )
    .expect("write probe.rs");

    let compile = Command::new(&rustc)
        .args(["--edition", "2024", "-o"])
        .arg(&probe_bin)
        .arg(&probe_rs)
        .output()
        .expect("compile probe");
    assert!(
        compile.status.success(),
        "probe compile failed:\n{}",
        String::from_utf8_lossy(&compile.stderr)
    );

    // Case 1: alias activates canonical id and active_spec carries exact raw string.
    let ok_alias = Command::new(&probe_bin)
        .env("FROB_PLANTED", "probe-crate/alias-one")
        .output()
        .expect("run alias probe");
    assert!(ok_alias.status.success());
    let out = String::from_utf8_lossy(&ok_alias.stdout);
    assert!(
        out.contains("first=true alias=true other=false spec=probe-crate/alias-one"),
        "unexpected alias probe output: {out}"
    );

    // Case 2: foreign crate is ignored without aborting.
    let ok_foreign = Command::new(&probe_bin)
        .env("FROB_PLANTED", "other-crate/unknown-there")
        .output()
        .expect("run foreign probe");
    assert!(ok_foreign.status.success());
    let out = String::from_utf8_lossy(&ok_foreign.stdout);
    assert!(
        out.contains("first=false alias=false other=false spec=other-crate/unknown-there"),
        "unexpected foreign probe output: {out}"
    );

    // Case 3: unknown id for own crate aborts with INVALID_EXIT_CODE (97).
    let bad_id = Command::new(&probe_bin)
        .env("FROB_PLANTED", "probe-crate/misspelled-defect")
        .output()
        .expect("run unknown-id probe");
    assert_eq!(
        bad_id.status.code(),
        Some(CORE_EXIT),
        "unknown defect id must abort with exit {CORE_EXIT}, got {:?}, stderr: {}",
        bad_id.status.code(),
        String::from_utf8_lossy(&bad_id.stderr)
    );
}

#[test]
fn negative_control_product_binary_with_planted_rejected_by_guard() {
    let ws = scratch_dir("prod_bin_planted");
    let bin_dir = ws.join("crates/frob");
    fs::create_dir_all(bin_dir.join("src")).expect("mkdir frob src");
    fs::create_dir_all(ws.join("crates/frob-conformance/registry")).expect("mkdir reg");
    fs::write(
        ws.join("crates/frob-conformance/registry/controls.toml"),
        "schema = \"frob.gauntlet.controls/1\"\n",
    )
    .expect("write controls");
    fs::write(
        bin_dir.join("Cargo.toml"),
        r#"[package]
name = "frob"
version = "0.1.0"
edition = "2024"

[[bin]]
name = "frob"
path = "src/main.rs"

[dependencies]
frob-lie = { path = "../frob-lie", features = ["planted"] }
"#,
    )
    .expect("write frob Cargo.toml");
    fs::write(bin_dir.join("src/main.rs"), "fn main() {}\n").expect("write main.rs");

    let rep = check_mutation_guard(&ws, true).expect("check product binary");
    assert!(
        !rep.is_ok(),
        "product binary enabling `planted` MUST fail mutation_guard"
    );
    assert!(
        rep.violations
            .iter()
            .any(|v| v.crate_name == "frob" && v.feature.contains("planted")),
        "expected violation naming product binary and `planted`: {:?}",
        rep.violations
    );
}

#[test]
fn all_converted_crates_fail_release_build_with_planted_and_load_catalogs() {
    let root = workspace_root();
    let out_dir = scratch_dir("rustc_all_crates_planted_release");
    let rustc = env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());

    let converted_crates = [
        ("frob-actuate", 1usize),
        ("frob-algebra", 24),
        ("frob-analyze", 2),
        ("frob-arena", 27),
        ("frob-cert", 6),
        ("frob-conformance", 64),
        ("frob-control", 8),
        ("frob-core", 12),
        ("frob-design", 4),
        ("frob-kir", 16),
        ("frob-lie", 28),
        ("frob-scene", 6),
        ("frob-spec", 3),
        ("frob-verbs", 7),
        ("frob-worldmodel", 1),
    ];

    for (crate_name, min_ids) in converted_crates {
        let cat = load_crate_planted_catalog(&root, crate_name)
            .unwrap_or_else(|e| panic!("failed to load {crate_name} catalog: {e}"));
        assert!(
            cat.ids.len() >= min_ids,
            "{crate_name} catalog canonical id count {} < baseline {min_ids}",
            cat.ids.len()
        );

        let lib_rs = root.join("crates").join(crate_name).join("src/lib.rs");
        let output = Command::new(&rustc)
            .args([
                "--edition",
                "2024",
                "--crate-type",
                "lib",
                "--crate-name",
                &format!("{}_release_planted_probe", crate_name.replace('-', "_")),
                "--cfg",
                "feature=\"planted\"",
                "--cfg",
                "feature=\"conformance\"",
                "-O",
                "--out-dir",
            ])
            .arg(&out_dir)
            .arg(&lib_rs)
            .output()
            .unwrap_or_else(|e| panic!("invoke rustc for {crate_name} release probe: {e}"));

        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success(),
            "compiling {crate_name} under -O with feature=planted MUST fail"
        );
        assert!(
            stderr.contains("forbidden") && stderr.contains("release"),
            "{crate_name}: expected release compile_error! diagnostic, stderr:\n{stderr}"
        );
    }
}

#[test]
fn product_binaries_omit_planted_and_conformance_in_cargo_tree() {
    let root = workspace_root();
    let manifest = root.join("Cargo.toml");
    for (pkg, rel_manifest) in [
        ("frob-cli", "crates/frob-cli/Cargo.toml"),
        ("frob-daemon", "crates/frob-daemon/Cargo.toml"),
        ("frobd", "crates/frobd/Cargo.toml"),
        ("frob-mcp", "surface/frob-mcp/Cargo.toml"),
        ("frob-cert", "crates/frob-cert/Cargo.toml"),
    ] {
        if !root.join(rel_manifest).is_file() {
            continue;
        }
        let output = Command::new("cargo")
            .args([
                "tree",
                "--manifest-path",
                manifest.to_str().expect("utf8 manifest"),
                "--offline",
                "--locked",
                "-p",
                pkg,
                "-e",
                "features,no-dev",
            ])
            .current_dir(&root)
            .output()
            .unwrap_or_else(|e| panic!("invoke cargo tree for {pkg}: {e}"));
        if output.status.success() {
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                !stdout.contains("feature \"planted\"")
                    && !stdout.contains("feature \"conformance\""),
                "product binary package `{pkg}` must not depend on `planted` or `conformance`:\n{stdout}"
            );
        } else {
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(
                stderr.contains("cannot update the lock file"),
                "cargo tree failed for {pkg}: {stderr}"
            );
        }
    }
}
