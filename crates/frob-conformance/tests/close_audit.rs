#![deny(unsafe_code)]

//! Close audit unit tests and CLI runner (`N38b-03`, `GATE-GAUNT-01`, `CX-002`).
//!
//! All unit tests operate on fixtures explicitly labelled `synthetic` with pure D0
//! determinism. The `#[ignore = "..."]` `audit` entrypoint drives `scripts/e2e/close_audit.sh`;
//! the standalone CLI driver for `scripts/exit/close-audit.sh` (`N40-05` §5a attached exit
//! check) is `examples/close_audit.rs` -> `frob_conformance::exit::close_audit::run_cli`.

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::path::{Path, PathBuf};

use frob_conformance::e2e::json;
use frob_conformance::exit::close_audit::{
    BeadLogEntry, CLOSE_AUDIT_SCHEMA, CloseAuditOptions, CloseAuditReport, DEFAULT_EXPORT_PATH,
    DEFAULT_REPORT_PATH, ReceiptControlOutcome, ReceiptRecord, TestCatalog, audit_export_file,
    audit_export_str, normalize_close_reason, run_cli, write_close_audit_report,
};
use frob_conformance::exit::review::AttachedCheckPayload;
use frob_conformance::reasons::HarnessReason;

fn repo_root() -> PathBuf {
    if let Some(ov) = env::var_os("FROB_CLOSE_AUDIT_ROOT").filter(|v| !v.is_empty()) {
        return PathBuf::from(ov);
    }
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest_dir
        .parent()
        .and_then(Path::parent)
        .expect("workspace root two levels above CARGO_MANIFEST_DIR")
        .to_path_buf()
}

/// Build a single synthetic JSONL issue line.
fn synth_bead_json(
    id: &str,
    close_reason: &str,
    closed_at: &str,
    closed_by: Option<&str>,
    implemented_by: Option<&str>,
    test_plan: &str,
    gate: Option<&str>,
) -> String {
    let mut fields = vec![
        format!("\"id\":{}", json_str(id)),
        "\"origin\":\"synthetic\"".to_owned(),
        format!("\"title\":{}", json_str(&format!("[{id}] synthetic bead"))),
        "\"status\":\"closed\"".to_owned(),
        format!("\"close_reason\":{}", json_str(close_reason)),
        format!("\"closed_at\":{}", json_str(closed_at)),
        format!("\"test_plan\":{}", json_str(test_plan)),
    ];
    if let Some(cb) = closed_by {
        fields.push(format!("\"closed_by\":{}", json_str(cb)));
    }
    if let Some(ib) = implemented_by {
        fields.push(format!("\"implemented_by\":{}", json_str(ib)));
    }
    if let Some(g) = gate {
        fields.push(format!("\"gate\":{}", json_str(g)));
        fields.push("\"labels\":[\"synthetic\",\"gate\"]".to_owned());
    } else {
        fields.push("\"labels\":[\"synthetic\"]".to_owned());
    }
    format!("{{{}}}", fields.join(","))
}

fn json_str(s: &str) -> String {
    let mut out = String::new();
    json::write_escaped_string(s, &mut out);
    out
}

fn mk_receipt(
    id: &str,
    beads: &[&str],
    verdict: &str,
    recorded_by: &str,
    controls: &[(&str, bool)],
) -> ReceiptRecord {
    ReceiptRecord {
        id: id.to_owned(),
        aliases: Vec::new(),
        beads: beads.iter().map(|s| (*s).to_owned()).collect(),
        commit: Some("aaaa1111".to_owned()),
        verdict: Some(verdict.to_owned()),
        recorded_by: Some(recorded_by.to_owned()),
        implemented_by: Vec::new(),
        controls: controls
            .iter()
            .map(|(cid, caught)| ReceiptControlOutcome {
                id: (*cid).to_owned(),
                caught: *caught,
            })
            .collect(),
    }
}

fn mk_gate_log(
    bead: &str,
    ts: &str,
    verdict: &str,
    recorded_by: &str,
    receipt: Option<&str>,
) -> BeadLogEntry {
    BeadLogEntry {
        event: "gate-record".to_owned(),
        bead: Some(bead.to_owned()),
        ts: Some(ts.to_owned()),
        commit: Some("aaaa1111".to_owned()),
        verdict: Some(verdict.to_owned()),
        recorded_by: Some(recorded_by.to_owned()),
        implemented_by: Vec::new(),
        receipt: receipt.map(str::to_owned),
        gate: None,
        cause: None,
    }
}

fn mk_non_closing_log(event: &str, bead: &str, ts: &str, recorded_by: &str) -> BeadLogEntry {
    BeadLogEntry {
        event: event.to_owned(),
        bead: Some(bead.to_owned()),
        ts: Some(ts.to_owned()),
        commit: Some("aaaa1111".to_owned()),
        verdict: Some("not-run".to_owned()),
        recorded_by: Some(recorded_by.to_owned()),
        implemented_by: Vec::new(),
        receipt: None,
        gate: None,
        cause: None,
    }
}

fn assert_canonical_json_parses(report: &CloseAuditReport) {
    let raw = report.to_canonical_json();
    let parsed = json::parse_strict(&raw).expect("close_audit canonical JSON must parse");
    assert_eq!(
        parsed.get("schema").and_then(json::JsonValue::as_str),
        Some(CLOSE_AUDIT_SCHEMA)
    );
    assert_eq!(
        parsed.get("ok").and_then(json::JsonValue::as_bool),
        Some(report.is_ok())
    );
}

// ============================================================================
// CLI entrypoint (`--ignored audit`) for scripts/e2e/close_audit.sh and
// scripts/exit/close-audit.sh (`N40-05` §5a attached check).
// ============================================================================

#[test]
#[ignore = "CLI close-audit runner invoked explicitly by close_audit.sh and scripts/exit/close-audit.sh via --ignored audit"]
#[allow(clippy::print_stdout)]
fn audit() {
    let root = repo_root();
    let export_path = env::var_os("FROB_CLOSE_AUDIT_EXPORT")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join(DEFAULT_EXPORT_PATH));
    let logs_dir = env::var_os("FROB_CLOSE_AUDIT_LOGS")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let receipts_dir = env::var_os("FROB_CLOSE_AUDIT_RECEIPTS")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let report_path = env::var_os("FROB_CLOSE_AUDIT_OUT")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join(DEFAULT_REPORT_PATH));
    let attached_ms = env::var("FROB_CLOSE_AUDIT_ATTACHED_MILESTONE")
        .ok()
        .filter(|s| !s.trim().is_empty());
    let fail_on_findings = env::var("FROB_CLOSE_AUDIT_FAIL_ON_FINDINGS")
        .map(|v| !(v == "0" || v.eq_ignore_ascii_case("false")))
        .unwrap_or(true);

    let opts = CloseAuditOptions {
        root: Some(&root),
        logs_dir: logs_dir.as_deref(),
        receipts_dir: receipts_dir.as_deref(),
        ..CloseAuditOptions::default()
    };

    let report = match audit_export_file(&export_path, &opts) {
        Ok(r) => r,
        Err(err) => {
            panic!("close_audit_error: {err}");
        }
    };

    write_close_audit_report(&report_path, &report)
        .unwrap_or_else(|e| panic!("write_close_audit_report failed: {e}"));

    if let Some(ms) = attached_ms {
        let rel = report_path
            .strip_prefix(&root)
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| report_path.display().to_string());
        print!("{}", report.to_attached_exit_check_json(&ms, &rel));
        return;
    }

    let flagged_shared: Vec<String> = report
        .beads_with(HarnessReason::SharedReason)
        .into_iter()
        .collect();
    let flagged_self: Vec<String> = report
        .beads_with(HarnessReason::SelfClosed)
        .into_iter()
        .collect();
    println!(
        "close_audit: ok={} checked={} failing={} untyped={} foreign_test={} no_output={} self_closed={} shared_reason={} shared_output={} burst={} report={} shared_beads={} self_closed_beads={}",
        report.is_ok(),
        report.beads_checked,
        report.findings.len(),
        report.count(HarnessReason::Untyped),
        report.count(HarnessReason::ForeignTest),
        report.count(HarnessReason::NoOutput),
        report.count(HarnessReason::SelfClosed),
        report.count(HarnessReason::SharedReason),
        report.count(HarnessReason::SharedOutput),
        report.bursts.len(),
        report_path.display(),
        flagged_shared.join(","),
        flagged_self.join(","),
    );

    if fail_on_findings && !report.is_ok() {
        panic!(
            "close_audit failed with {} finding(s): untyped={} foreign-test={} no-output={} self-closed={} shared-reason={} shared-output={}",
            report.findings.len(),
            report.count(HarnessReason::Untyped),
            report.count(HarnessReason::ForeignTest),
            report.count(HarnessReason::NoOutput),
            report.count(HarnessReason::SelfClosed),
            report.count(HarnessReason::SharedReason),
            report.count(HarnessReason::SharedOutput),
        );
    }
}

// ============================================================================
// 19 Named Unit Tests from N38b-03 Test Plan + Metamorphic & Clean-Export Tests
// ============================================================================

#[test]
fn typed_reason_required() {
    let mut catalog = TestCatalog {
        enforce_existence: true,
        ..TestCatalog::default()
    };
    catalog.insert("law_se3_adjoint", None::<String>);

    let opts = CloseAuditOptions {
        test_catalog: Some(catalog),
        in_memory_receipts: vec![mk_receipt(
            "3f9c0011",
            &["BD-SYN-02"],
            "pass",
            "session:reviewer",
            &[("NC-001", true)],
        )],
        ..CloseAuditOptions::default()
    };

    // 1. Free text `"done"` -> `untyped`.
    let bad = synth_bead_json(
        "BD-SYN-01",
        "done",
        "2026-03-02T10:00:00Z",
        Some("session:reviewer"),
        Some("session:author"),
        "law_se3_adjoint",
        None,
    );
    let rep_bad = audit_export_str(&bad, "synthetic:bad", &opts).expect("parse export");
    assert!(!rep_bad.is_ok());
    assert_eq!(rep_bad.count(HarnessReason::Untyped), 1);
    assert!(
        rep_bad
            .beads_with(HarnessReason::Untyped)
            .contains("BD-SYN-01")
    );

    // 2. Typed `pass: cargo test -p frob-lie law_se3_adjoint; receipt 3f9c…` -> accepted!
    let good = synth_bead_json(
        "BD-SYN-02",
        "pass: cargo test -p frob-lie law_se3_adjoint; receipt 3f9c…",
        "2026-03-02T10:05:00Z",
        Some("session:reviewer"),
        Some("session:author"),
        "Unit test: law_se3_adjoint",
        None,
    );
    let rep_good = audit_export_str(&good, "synthetic:good", &opts).expect("parse export");
    assert!(
        rep_good.is_ok(),
        "unexpected findings: {:?}",
        rep_good.findings
    );
    assert_canonical_json_parses(&rep_good);
}

#[test]
fn normalization() {
    let r1 = "pass: test ka_501 ok, receipt 3f9c";
    let r2 = "pass: test ka_502 ok, receipt 77aa";
    assert_eq!(normalize_close_reason(r1), normalize_close_reason(r2));

    let mut catalog = TestCatalog {
        enforce_existence: true,
        ..TestCatalog::default()
    };
    catalog.insert("ka_501", None::<String>);
    catalog.insert("ka_502", None::<String>);

    let opts = CloseAuditOptions {
        test_catalog: Some(catalog),
        in_memory_receipts: vec![
            mk_receipt("3f9c0001", &["BD-SYN-501"], "pass", "session:rev", &[]),
            mk_receipt("77aa0002", &["BD-SYN-502"], "pass", "session:rev", &[]),
        ],
        ..CloseAuditOptions::default()
    };
    let export = [
        synth_bead_json(
            "BD-SYN-501",
            r1,
            "2026-03-02T10:00:00Z",
            Some("session:rev"),
            Some("session:impl"),
            "ka_501",
            None,
        ),
        synth_bead_json(
            "BD-SYN-502",
            r2,
            "2026-03-02T10:02:00Z",
            Some("session:rev"),
            Some("session:impl"),
            "ka_502",
            None,
        ),
    ]
    .join("\n");

    let rep = audit_export_str(&export, "synthetic:norm", &opts).expect("parse");
    assert!(!rep.is_ok());
    assert_eq!(rep.count(HarnessReason::SharedReason), 2);
    assert_eq!(rep.shared_reasons.len(), 1);
    assert_eq!(
        rep.shared_reasons[0].beads,
        vec!["BD-SYN-501".to_owned(), "BD-SYN-502".to_owned()]
    );
}

#[test]
fn shared_output_detected() {
    let mut catalog = TestCatalog {
        enforce_existence: true,
        ..TestCatalog::default()
    };
    catalog.insert("test_alpha_kinematics", None::<String>);
    catalog.insert("test_beta_dynamics", None::<String>);

    // Receipt names ONLY BD-SYN-A, yet both BD-SYN-A and BD-SYN-B cite it.
    let opts = CloseAuditOptions {
        test_catalog: Some(catalog),
        in_memory_receipts: vec![mk_receipt(
            "blake3:aaaa11112222",
            &["BD-SYN-A"],
            "pass",
            "session:rev",
            &[],
        )],
        ..CloseAuditOptions::default()
    };
    let export = [
        synth_bead_json(
            "BD-SYN-A",
            "pass: cargo test -p frob-kin test_alpha_kinematics; receipt blake3:aaaa11112222",
            "2026-03-02T10:00:00Z",
            Some("session:rev"),
            Some("session:impl-a"),
            "test_alpha_kinematics",
            None,
        ),
        synth_bead_json(
            "BD-SYN-B",
            "pass: cargo test -p frob-dyn test_beta_dynamics; receipt blake3:aaaa11112222",
            "2026-03-02T10:05:00Z",
            Some("session:rev"),
            Some("session:impl-b"),
            "test_beta_dynamics",
            None,
        ),
    ]
    .join("\n");

    let rep = audit_export_str(&export, "synthetic:shared_out", &opts).expect("parse");
    assert!(!rep.is_ok());
    assert_eq!(rep.count(HarnessReason::SharedOutput), 2);
    assert_eq!(rep.shared_outputs.len(), 1);
    assert_eq!(
        rep.beads_with(HarnessReason::SharedOutput),
        BTreeSet::from(["BD-SYN-A".to_owned(), "BD-SYN-B".to_owned()])
    );
}

#[test]
fn receipt_naming_all_beads_allowed() {
    let mut catalog = TestCatalog {
        enforce_existence: true,
        ..TestCatalog::default()
    };
    catalog.insert("registry_rows_alpha", None::<String>);
    catalog.insert("registry_rows_beta", None::<String>);

    // One multi-bead batch receipt explicitly names EVERY bead in the batch.
    let opts = CloseAuditOptions {
        test_catalog: Some(catalog),
        in_memory_receipts: vec![mk_receipt(
            "blake3:bbbb99998888",
            &["BD-SYN-REG-A", "BD-SYN-REG-B"],
            "pass",
            "session:rev",
            &[("NC-010", true)],
        )],
        ..CloseAuditOptions::default()
    };
    let export = [
        synth_bead_json(
            "BD-SYN-REG-A",
            "pass: cargo test -p frob-conformance registry_rows_alpha; receipt blake3:bbbb99998888",
            "2026-03-02T10:00:00Z",
            Some("session:rev"),
            Some("session:impl"),
            "registry_rows_alpha",
            None,
        ),
        synth_bead_json(
            "BD-SYN-REG-B",
            "pass: cargo test -p frob-conformance registry_rows_beta; receipt blake3:bbbb99998888",
            "2026-03-02T10:01:00Z",
            Some("session:rev"),
            Some("session:impl"),
            "registry_rows_beta",
            None,
        ),
    ]
    .join("\n");

    let rep = audit_export_str(&export, "synthetic:batch_ok", &opts).expect("parse");
    assert!(
        rep.is_ok(),
        "multi-bead receipt naming all beads must be allowed: {:?}",
        rep.findings
    );
    assert_eq!(rep.count(HarnessReason::SharedOutput), 0);
    assert_eq!(rep.count(HarnessReason::SharedReason), 0);
}

#[test]
fn self_closed_detected() {
    let mut catalog = TestCatalog {
        enforce_existence: true,
        ..TestCatalog::default()
    };
    catalog.insert("test_bd_syn_self", None::<String>);

    let opts = CloseAuditOptions {
        test_catalog: Some(catalog),
        in_memory_receipts: vec![mk_receipt(
            "c1c2c3c4",
            &["BD-SYN-SELF"],
            "pass",
            "session:alice",
            &[],
        )],
        ..CloseAuditOptions::default()
    };
    let export = synth_bead_json(
        "BD-SYN-SELF",
        "pass: cargo test -p frob-core test_bd_syn_self; receipt c1c2c3c4",
        "2026-03-02T10:00:00Z",
        Some("session:alice"),
        Some("session:alice"),
        "test_bd_syn_self",
        None,
    );

    let rep = audit_export_str(&export, "synthetic:self_closed", &opts).expect("parse");
    assert!(!rep.is_ok());
    assert_eq!(rep.count(HarnessReason::SelfClosed), 1);
    assert!(
        rep.beads_with(HarnessReason::SelfClosed)
            .contains("BD-SYN-SELF")
    );
}

#[test]
fn self_closed_gate_bead_flagged() {
    let mut catalog = TestCatalog {
        enforce_existence: true,
        ..TestCatalog::default()
    };
    catalog.insert("gate_syn_verify", None::<String>);

    let opts = CloseAuditOptions {
        test_catalog: Some(catalog),
        in_memory_receipts: vec![mk_receipt(
            "d1d2d3d4",
            &["BD-SYN-GATE"],
            "pass",
            "session:builder",
            &[("NC-001", true)],
        )],
        ..CloseAuditOptions::default()
    };
    let export = synth_bead_json(
        "BD-SYN-GATE",
        "pass: cargo test -p frob-conformance gate_syn_verify; receipt d1d2d3d4",
        "2026-03-02T10:00:00Z",
        Some("session:builder"),
        Some("session:builder"),
        "gate_syn_verify",
        Some("GATE-SYN-01"),
    );

    let rep = audit_export_str(&export, "synthetic:self_closed_gate", &opts).expect("parse");
    assert!(!rep.is_ok());
    assert_eq!(rep.count(HarnessReason::SelfClosed), 1);
    assert!(
        rep.beads_with(HarnessReason::SelfClosed)
            .contains("BD-SYN-GATE")
    );
}

#[test]
fn foreign_test_detected() {
    let mut catalog = TestCatalog {
        enforce_existence: true,
        ..TestCatalog::default()
    };
    // Script owned by BD-SYN-OTHER, cited by BD-SYN-THIEF.
    catalog.insert("scripts/e2e/other_bead.sh", Some("BD-SYN-OTHER"));

    let opts = CloseAuditOptions {
        test_catalog: Some(catalog),
        in_memory_receipts: vec![mk_receipt(
            "e1e2e3e4",
            &["BD-SYN-THIEF"],
            "pass",
            "session:rev",
            &[],
        )],
        ..CloseAuditOptions::default()
    };
    let export = synth_bead_json(
        "BD-SYN-THIEF",
        "pass: scripts/e2e/other_bead.sh; receipt e1e2e3e4",
        "2026-03-02T10:00:00Z",
        Some("session:rev"),
        Some("session:impl"),
        "scripts/e2e/thief_bead.sh",
        None,
    );

    let rep = audit_export_str(&export, "synthetic:foreign", &opts).expect("parse");
    assert!(!rep.is_ok());
    assert_eq!(rep.count(HarnessReason::ForeignTest), 1);
    assert!(
        rep.beads_with(HarnessReason::ForeignTest)
            .contains("BD-SYN-THIEF")
    );
}

#[test]
fn missing_output_detected() {
    let mut catalog = TestCatalog {
        enforce_existence: true,
        ..TestCatalog::default()
    };
    catalog.insert("test_bd_syn_missing_out", None::<String>);

    let opts = CloseAuditOptions {
        test_catalog: Some(catalog),
        ..CloseAuditOptions::default()
    };
    let export = synth_bead_json(
        "BD-SYN-MISSING-OUT",
        "pass: cargo test -p frob-core test_bd_syn_missing_out; receipt f00d1234",
        "2026-03-02T10:00:00Z",
        Some("session:rev"),
        Some("session:impl"),
        "test_bd_syn_missing_out",
        None,
    );

    let rep = audit_export_str(&export, "synthetic:missing_out", &opts).expect("parse");
    assert!(!rep.is_ok());
    assert_eq!(rep.count(HarnessReason::NoOutput), 1);
    assert!(
        rep.beads_with(HarnessReason::NoOutput)
            .contains("BD-SYN-MISSING-OUT")
    );
}

#[test]
fn failing_verdict_rejected() {
    let mut catalog = TestCatalog {
        enforce_existence: true,
        ..TestCatalog::default()
    };
    catalog.insert("test_bd_syn_fail_verdict", None::<String>);

    let mut logs = BTreeMap::new();
    logs.insert(
        "BD-SYN-FAIL-V".to_owned(),
        vec![mk_gate_log(
            "BD-SYN-FAIL-V",
            "2026-03-02T10:10:00Z",
            "fail",
            "session:rev",
            Some("aa11bb22"),
        )],
    );

    let opts = CloseAuditOptions {
        test_catalog: Some(catalog),
        in_memory_logs: logs,
        ..CloseAuditOptions::default()
    };
    let export = synth_bead_json(
        "BD-SYN-FAIL-V",
        "pass: cargo test -p frob-core test_bd_syn_fail_verdict; line 2026-03-02T10:10:00Z",
        "2026-03-02T10:12:00Z",
        Some("session:rev"),
        Some("session:impl"),
        "test_bd_syn_fail_verdict",
        None,
    );

    let rep = audit_export_str(&export, "synthetic:failing_verdict", &opts).expect("parse");
    assert!(!rep.is_ok());
    assert_eq!(rep.count(HarnessReason::NoOutput), 1);
    assert!(
        rep.beads_with(HarnessReason::NoOutput)
            .contains("BD-SYN-FAIL-V")
    );
}

#[test]
fn test_named_in_own_test_plan_accepted() {
    let mut catalog = TestCatalog {
        enforce_existence: true,
        ..TestCatalog::default()
    };
    // Test name carries NO bead key at all, but IS named in BD-SYN-PLAN's own test plan.
    catalog.insert("se3_exponential_map_inverse", None::<String>);

    let opts = CloseAuditOptions {
        test_catalog: Some(catalog),
        in_memory_receipts: vec![mk_receipt(
            "99887766",
            &["BD-SYN-PLAN"],
            "pass",
            "session:rev",
            &[],
        )],
        ..CloseAuditOptions::default()
    };
    let export = synth_bead_json(
        "BD-SYN-PLAN",
        "pass: cargo test -p frob-lie se3_exponential_map_inverse; receipt 99887766",
        "2026-03-02T10:00:00Z",
        Some("session:rev"),
        Some("session:impl"),
        "Unit tests: se3_exponential_map_inverse verifies log(exp(xi)) == xi.",
        None,
    );

    let rep = audit_export_str(&export, "synthetic:own_plan", &opts).expect("parse");
    assert!(
        rep.is_ok(),
        "test named in bead's own test plan must be bound: {:?}",
        rep.findings
    );
}

#[test]
fn close_reason_without_test_id_rejected() {
    let opts = CloseAuditOptions {
        in_memory_receipts: vec![mk_receipt(
            "3f9c1234",
            &["BD-SYN-NOTEST"],
            "pass",
            "session:rev",
            &[],
        )],
        ..CloseAuditOptions::default()
    };
    // `pass` reason carries an output receipt but NO test identifier -> `untyped`.
    let export = synth_bead_json(
        "BD-SYN-NOTEST",
        "pass: receipt 3f9c1234",
        "2026-03-02T10:00:00Z",
        Some("session:rev"),
        Some("session:impl"),
        "unit_check",
        None,
    );

    let rep = audit_export_str(&export, "synthetic:no_test", &opts).expect("parse");
    assert!(!rep.is_ok());
    assert_eq!(rep.count(HarnessReason::Untyped), 1);
    assert!(
        rep.beads_with(HarnessReason::Untyped)
            .contains("BD-SYN-NOTEST")
    );
}

#[test]
fn unreadable_export_is_not_a_pass() {
    // Close-reason field renamed to `closure_note` -> must return `export-format-unreadable`, NEVER pass!
    let renamed = r#"{"id":"BD-SYN-RENAME","status":"closed","closure_note":"pass: test foo; receipt 1234","closed_at":"2026-03-02T10:00:00Z"}"#;
    let err = audit_export_str(renamed, "synthetic:renamed", &CloseAuditOptions::default())
        .expect_err("renamed close_reason field must error, never pass");
    assert_eq!(err.field, "close_reason");
    assert!(
        err.to_string()
            .contains(HarnessReason::ExportFormatUnreadable.as_str()),
        "error message must name export-format-unreadable: {err}"
    );
}

#[test]
fn burst_threshold() {
    let build_export = |count: usize| {
        let mut catalog = TestCatalog {
            enforce_existence: true,
            ..TestCatalog::default()
        };
        let mut receipts = Vec::new();
        let mut lines = Vec::new();
        let names = [
            "alpha", "bravo", "charlie", "delta", "echo", "foxtrot", "golf",
        ];
        for (i, name) in names.iter().enumerate().take(count) {
            let bid = format!("BD-SYN-B{i}");
            let test_name = format!("verify_module_{name}");
            let rhash = format!("1000000{i}");
            let ts = format!("2026-03-02T10:00:{:02}Z", i * 10);
            catalog.insert(test_name.clone(), None::<String>);
            receipts.push(mk_receipt(
                &rhash,
                &[&bid],
                "pass",
                "session:burst-rev",
                &[],
            ));
            lines.push(synth_bead_json(
                &bid,
                &format!("pass: cargo test -p frob-core {test_name}; receipt {rhash}"),
                &ts,
                Some("session:burst-rev"),
                Some("session:impl"),
                &test_name,
                None,
            ));
        }
        (lines.join("\n"), catalog, receipts)
    };

    // Five closes inside 60 seconds -> PASS (0 bursts).
    let (exp5, cat5, rec5) = build_export(5);
    let opts5 = CloseAuditOptions {
        test_catalog: Some(cat5),
        in_memory_receipts: rec5,
        ..CloseAuditOptions::default()
    };
    let rep5 = audit_export_str(&exp5, "synthetic:burst5", &opts5).expect("parse 5");
    assert!(rep5.is_ok(), "unexpected findings: {:?}", rep5.findings);
    assert_eq!(
        rep5.bursts.len(),
        0,
        "five closes in 60s must not trigger burst"
    );

    // Six closes inside 60 seconds -> listed as 1 burst warning (and `is_ok()` remains true
    // because burst is a warning for written disposition, not a hard finding on its own).
    let (exp6, cat6, rec6) = build_export(6);
    let opts6 = CloseAuditOptions {
        test_catalog: Some(cat6),
        in_memory_receipts: rec6,
        ..CloseAuditOptions::default()
    };
    let rep6 = audit_export_str(&exp6, "synthetic:burst6", &opts6).expect("parse 6");
    assert!(
        rep6.is_ok(),
        "burst alone is a warning: {:?}",
        rep6.findings
    );
    assert_eq!(
        rep6.bursts.len(),
        1,
        "six closes in 60s must trigger 1 burst"
    );
    assert_eq!(rep6.bursts[0].count, 6);
    assert_eq!(rep6.bursts[0].session, "session:burst-rev");
}

#[test]
fn fallback_reason_needs_kill_gate() {
    let opts = CloseAuditOptions::default();

    // Valid fallback naming kill gate, fallback name, and ADR -> accepted.
    let ok_line = synth_bead_json(
        "BD-SYN-FB-OK",
        "fallback: KILL-TEST-01 fired, external referee fallback, docs/adr/ADR-KILL-TEST-01-M0.md",
        "2026-03-02T10:00:00Z",
        Some("session:rev"),
        None,
        "",
        None,
    );
    let rep_ok = audit_export_str(&ok_line, "synthetic:fb_ok", &opts).expect("parse");
    assert!(
        rep_ok.is_ok(),
        "valid fallback must pass: {:?}",
        rep_ok.findings
    );

    // Missing kill gate -> untyped.
    let no_kill = synth_bead_json(
        "BD-SYN-FB-NOKILL",
        "fallback: external referee fallback, docs/adr/ADR-KILL-TEST-01-M0.md",
        "2026-03-02T10:01:00Z",
        Some("session:rev"),
        None,
        "",
        None,
    );
    let rep_nk = audit_export_str(&no_kill, "synthetic:fb_nk", &opts).expect("parse");
    assert_eq!(rep_nk.count(HarnessReason::Untyped), 1);

    // Missing ADR decision record -> untyped.
    let no_adr = synth_bead_json(
        "BD-SYN-FB-NOADR",
        "fallback: KILL-TEST-01 fired, external referee fallback",
        "2026-03-02T10:02:00Z",
        Some("session:rev"),
        None,
        "",
        None,
    );
    let rep_na = audit_export_str(&no_adr, "synthetic:fb_na", &opts).expect("parse");
    assert_eq!(rep_na.count(HarnessReason::Untyped), 1);
}

#[test]
fn superseded_needs_decision_id() {
    let opts = CloseAuditOptions::default();

    let ok_line = synth_bead_json(
        "BD-SYN-SUP-OK",
        "superseded: docs/adr/ADR-KILL-TEST-01-M1.md",
        "2026-03-02T10:00:00Z",
        Some("session:rev"),
        None,
        "",
        None,
    );
    let rep_ok = audit_export_str(&ok_line, "synthetic:sup_ok", &opts).expect("parse");
    assert!(
        rep_ok.is_ok(),
        "superseded with ADR must pass: {:?}",
        rep_ok.findings
    );

    let bad_line = synth_bead_json(
        "BD-SYN-SUP-BAD",
        "superseded: replaced by newer design",
        "2026-03-02T10:01:00Z",
        Some("session:rev"),
        None,
        "",
        None,
    );
    let rep_bad = audit_export_str(&bad_line, "synthetic:sup_bad", &opts).expect("parse");
    assert_eq!(rep_bad.count(HarnessReason::Untyped), 1);
}

#[test]
fn recorded_reason_content() {
    let make_catalog = || {
        let mut c = TestCatalog {
            enforce_existence: true,
            ..TestCatalog::default()
        };
        c.insert("g1_known_answers", None::<String>);
        c
    };

    let good_reason = "recorded: cargo test -p frob-conformance --test g1_known_answers -- GATE-TEST-01; line 2026-03-02T10:15:00Z; KILL-TEST-01";

    // 1. Valid `recorded`: fail gate-record line, other session, receipt shows every control caught -> accepted!
    let mut logs1 = BTreeMap::new();
    logs1.insert(
        "BD-SYN-REC-1".to_owned(),
        vec![mk_gate_log(
            "BD-SYN-REC-1",
            "2026-03-02T10:15:00Z",
            "fail",
            "session:reviewer",
            Some("blake3:a1a2a3a4a5a6"),
        )],
    );
    let opts1 = CloseAuditOptions {
        test_catalog: Some(make_catalog()),
        in_memory_logs: logs1,
        in_memory_receipts: vec![mk_receipt(
            "blake3:a1a2a3a4a5a6",
            &["BD-SYN-REC-1"],
            "fail",
            "session:reviewer",
            &[("NC-901", true), ("NC-902", true)],
        )],
        ..CloseAuditOptions::default()
    };
    let exp1 = synth_bead_json(
        "BD-SYN-REC-1",
        good_reason,
        "2026-03-02T10:16:00Z",
        Some("session:reviewer"),
        Some("session:author"),
        "g1_known_answers",
        Some("GATE-TEST-01"),
    );
    let rep1 = audit_export_str(&exp1, "synthetic:rec1", &opts1).expect("parse");
    assert!(
        rep1.is_ok(),
        "valid recorded close must pass: {:?}",
        rep1.findings
    );

    // 2. Missing kill gate -> `untyped`.
    let no_kill_reason = "recorded: cargo test -p frob-conformance --test g1_known_answers -- GATE-TEST-01; line 2026-03-02T10:15:00Z";
    let exp2 = synth_bead_json(
        "BD-SYN-REC-1",
        no_kill_reason,
        "2026-03-02T10:16:00Z",
        Some("session:reviewer"),
        Some("session:author"),
        "g1_known_answers",
        Some("GATE-TEST-01"),
    );
    let rep2 = audit_export_str(&exp2, "synthetic:rec2", &opts1).expect("parse");
    assert_eq!(rep2.count(HarnessReason::Untyped), 1);

    // 3a. Citing a `pass` gate-record line -> `no-output`.
    let mut logs3a = BTreeMap::new();
    logs3a.insert(
        "BD-SYN-REC-3A".to_owned(),
        vec![mk_gate_log(
            "BD-SYN-REC-3A",
            "2026-03-02T10:15:00Z",
            "pass",
            "session:reviewer",
            Some("blake3:a1a2a3a4a5a6"),
        )],
    );
    let opts3a = CloseAuditOptions {
        test_catalog: Some(make_catalog()),
        in_memory_logs: logs3a,
        in_memory_receipts: vec![mk_receipt(
            "blake3:a1a2a3a4a5a6",
            &["BD-SYN-REC-3A"],
            "pass",
            "session:reviewer",
            &[("NC-901", true)],
        )],
        ..CloseAuditOptions::default()
    };
    let exp3a = synth_bead_json(
        "BD-SYN-REC-3A",
        good_reason,
        "2026-03-02T10:16:00Z",
        Some("session:reviewer"),
        Some("session:author"),
        "g1_known_answers",
        Some("GATE-TEST-01"),
    );
    let rep3a = audit_export_str(&exp3a, "synthetic:rec3a", &opts3a).expect("parse");
    assert_eq!(rep3a.count(HarnessReason::NoOutput), 1);

    // 3b. Citing a receipt with one control `missed` -> `no-output`.
    let mut logs3b = BTreeMap::new();
    logs3b.insert(
        "BD-SYN-REC-3B".to_owned(),
        vec![mk_gate_log(
            "BD-SYN-REC-3B",
            "2026-03-02T10:15:00Z",
            "fail",
            "session:reviewer",
            Some("blake3:b1b2b3b4b5b6"),
        )],
    );
    let opts3b = CloseAuditOptions {
        test_catalog: Some(make_catalog()),
        in_memory_logs: logs3b,
        in_memory_receipts: vec![mk_receipt(
            "blake3:b1b2b3b4b5b6",
            &["BD-SYN-REC-3B"],
            "fail",
            "session:reviewer",
            &[("NC-901", true), ("NC-902", false)],
        )],
        ..CloseAuditOptions::default()
    };
    let exp3b = synth_bead_json(
        "BD-SYN-REC-3B",
        good_reason,
        "2026-03-02T10:16:00Z",
        Some("session:reviewer"),
        Some("session:author"),
        "g1_known_answers",
        Some("GATE-TEST-01"),
    );
    let rep3b = audit_export_str(&exp3b, "synthetic:rec3b", &opts3b).expect("parse");
    assert_eq!(rep3b.count(HarnessReason::NoOutput), 1);

    // 4. Recorded by an implementing session -> `self-closed`.
    let mut logs4 = BTreeMap::new();
    logs4.insert(
        "BD-SYN-REC-4".to_owned(),
        vec![mk_gate_log(
            "BD-SYN-REC-4",
            "2026-03-02T10:15:00Z",
            "fail",
            "session:author",
            Some("blake3:c1c2c3c4c5c6"),
        )],
    );
    let opts4 = CloseAuditOptions {
        test_catalog: Some(make_catalog()),
        in_memory_logs: logs4,
        in_memory_receipts: vec![mk_receipt(
            "blake3:c1c2c3c4c5c6",
            &["BD-SYN-REC-4"],
            "fail",
            "session:author",
            &[("NC-901", true)],
        )],
        ..CloseAuditOptions::default()
    };
    let exp4 = synth_bead_json(
        "BD-SYN-REC-4",
        good_reason,
        "2026-03-02T10:16:00Z",
        Some("session:author"),
        Some("session:author"),
        "g1_known_answers",
        Some("GATE-TEST-01"),
    );
    let rep4 = audit_export_str(&exp4, "synthetic:rec4", &opts4).expect("parse");
    assert_eq!(rep4.count(HarnessReason::SelfClosed), 1);
}

#[test]
fn withdrawn_cites_decision() {
    let opts = CloseAuditOptions::default();

    let good = [
        synth_bead_json(
            "BD-SYN-W1",
            "withdrawn: not needed: KILL-X not fired, docs/adr/ADR-KILL-X-M2.md",
            "2026-03-02T10:00:00Z",
            Some("session:rev"),
            None,
            "",
            None,
        ),
        synth_bead_json(
            "BD-SYN-W2",
            "withdrawn: not run: no envelope, R3",
            "2026-03-02T10:05:00Z",
            Some("session:rev"),
            None,
            "",
            None,
        ),
    ]
    .join("\n");
    let rep_good = audit_export_str(&good, "synthetic:w_good", &opts).expect("parse");
    assert!(
        rep_good.is_ok(),
        "typed withdrawn decisions must pass: {:?}",
        rep_good.findings
    );

    let bare = synth_bead_json(
        "BD-SYN-W3",
        "withdrawn",
        "2026-03-02T10:10:00Z",
        Some("session:rev"),
        None,
        "",
        None,
    );
    let rep_bare = audit_export_str(&bare, "synthetic:w_bare", &opts).expect("parse");
    assert_eq!(rep_bare.count(HarnessReason::Untyped), 1);
}

#[test]
fn only_gate_record_lines_close() {
    let mut catalog = TestCatalog {
        enforce_existence: true,
        ..TestCatalog::default()
    };
    catalog.insert("test_only_gate_rec_a", None::<String>);
    catalog.insert("test_only_gate_rec_b", None::<String>);
    catalog.insert("test_only_gate_rec_c", None::<String>);

    // 1a. `pass` citing an `implement` line -> `no-output`.
    // 1b. `pass` citing a `note` line -> `no-output`.
    // 2. Bead whose ONLY implementer appears on an `implement` line and who also recorded
    //    the closing `gate-record` line -> `self-closed`.
    let mut logs = BTreeMap::new();
    logs.insert(
        "BD-SYN-LOG-A".to_owned(),
        vec![mk_non_closing_log(
            "implement",
            "BD-SYN-LOG-A",
            "2026-03-02T10:00:00Z",
            "session:dev",
        )],
    );
    logs.insert(
        "BD-SYN-LOG-B".to_owned(),
        vec![mk_non_closing_log(
            "note",
            "BD-SYN-LOG-B",
            "2026-03-02T10:05:00Z",
            "session:rev",
        )],
    );
    logs.insert(
        "BD-SYN-LOG-C".to_owned(),
        vec![
            mk_non_closing_log(
                "implement",
                "BD-SYN-LOG-C",
                "2026-03-02T10:10:00Z",
                "session:solo-dev",
            ),
            mk_gate_log(
                "BD-SYN-LOG-C",
                "2026-03-02T10:15:00Z",
                "pass",
                "session:solo-dev",
                Some("blake3:90909090"),
            ),
        ],
    );

    let opts = CloseAuditOptions {
        test_catalog: Some(catalog),
        in_memory_logs: logs,
        ..CloseAuditOptions::default()
    };
    let export = [
        synth_bead_json(
            "BD-SYN-LOG-A",
            "pass: cargo test -p frob-core test_only_gate_rec_a; line 2026-03-02T10:00:00Z",
            "2026-03-02T10:01:00Z",
            Some("session:rev"),
            Some("session:dev"),
            "test_only_gate_rec_a",
            None,
        ),
        synth_bead_json(
            "BD-SYN-LOG-B",
            "pass: cargo test -p frob-core test_only_gate_rec_b; line 2026-03-02T10:05:00Z",
            "2026-03-02T10:06:00Z",
            Some("session:rev"),
            Some("session:dev"),
            "test_only_gate_rec_b",
            None,
        ),
        // Note: NO `implemented_by` on export record — implementer appears ONLY on `implement` log line!
        synth_bead_json(
            "BD-SYN-LOG-C",
            "pass: cargo test -p frob-core test_only_gate_rec_c; line 2026-03-02T10:15:00Z",
            "2026-03-02T10:16:00Z",
            None,
            None,
            "test_only_gate_rec_c",
            None,
        ),
    ]
    .join("\n");

    let rep = audit_export_str(&export, "synthetic:only_gate_record", &opts).expect("parse");
    assert!(!rep.is_ok());
    assert_eq!(
        rep.beads_with(HarnessReason::NoOutput),
        BTreeSet::from(["BD-SYN-LOG-A".to_owned(), "BD-SYN-LOG-B".to_owned()])
    );
    assert_eq!(
        rep.beads_with(HarnessReason::SelfClosed),
        BTreeSet::from(["BD-SYN-LOG-C".to_owned()])
    );
}

#[test]
fn sibling_incident_fixture() {
    // Registered control CX-002 (FACT): 87 beads closed inside 12 seconds with one shared close reason.
    let mut lines = Vec::with_capacity(87);
    for i in 0..87 {
        let sec = (i * 12) / 86;
        let ms = ((i * 12_000) / 86) % 1000;
        let ts = format!("2026-03-02T12:00:{sec:02}.{ms:03}Z");
        lines.push(synth_bead_json(
            &format!("BD-CX002-{i:03}"),
            "all verification checks passed with stand-in figures",
            &ts,
            Some("session:swarm-burst"),
            Some("session:swarm-burst"),
            "",
            None,
        ));
    }
    let export = lines.join("\n");
    let rep = audit_export_str(&export, "synthetic:cx002", &CloseAuditOptions::default())
        .expect("parse cx002 fixture");

    assert!(!rep.is_ok());
    assert_eq!(rep.beads_checked, 87);
    assert_eq!(
        rep.count(HarnessReason::SharedReason),
        87,
        "CX-002 must flag all 87 beads as shared-reason"
    );
    assert_eq!(
        rep.bursts.len(),
        1,
        "CX-002 (87 closes in 12s) must produce exactly 1 burst"
    );
    assert_eq!(rep.bursts[0].count, 87);
    assert!(rep.bursts[0].duration_ms <= 12_000);
    assert_canonical_json_parses(&rep);
}

#[test]
fn duplicate_reason_content() {
    let opts = CloseAuditOptions::default();

    let ok = synth_bead_json(
        "BD-SYN-DUP-1",
        "duplicate: BD-025",
        "2026-03-02T10:00:00Z",
        Some("session:rev"),
        None,
        "",
        None,
    );
    assert!(
        audit_export_str(&ok, "synthetic:dup_ok", &opts)
            .expect("parse")
            .is_ok()
    );

    // Self-duplicate or missing bead ID -> untyped.
    let self_dup = synth_bead_json(
        "BD-SYN-DUP-2",
        "duplicate: BD-SYN-DUP-2",
        "2026-03-02T10:01:00Z",
        Some("session:rev"),
        None,
        "",
        None,
    );
    assert_eq!(
        audit_export_str(&self_dup, "synthetic:dup_self", &opts)
            .expect("parse")
            .count(HarnessReason::Untyped),
        1
    );
}

#[test]
fn metamorphic_reordering_invariance() {
    // Reordering the export lines MUST change zero findings, zero bursts, and zero bytes of JSON (D0).
    let mut lines = Vec::new();
    for i in 0..8 {
        let ts = format!("2026-03-02T10:00:{:02}Z", i * 5);
        lines.push(synth_bead_json(
            &format!("BD-SYN-MR-{i:02}"),
            if i % 2 == 0 {
                "done: shared prose"
            } else {
                "withdrawn: not run: no envelope, R4"
            },
            &ts,
            Some("session:mr-sess"),
            Some("session:impl"),
            "",
            None,
        ));
    }
    let forward = lines.join("\n");
    let mut rev_lines = lines.clone();
    rev_lines.reverse();
    let reversed = rev_lines.join("\n");

    let mut rotated = lines;
    rotated.rotate_left(3);
    let rotated_s = rotated.join("\n");

    let opts = CloseAuditOptions::default();
    let r_fwd = audit_export_str(&forward, "synthetic:mr", &opts).expect("forward");
    let r_rev = audit_export_str(&reversed, "synthetic:mr", &opts).expect("reversed");
    let r_rot = audit_export_str(&rotated_s, "synthetic:mr", &opts).expect("rotated");

    assert_eq!(r_fwd, r_rev, "reversing export must not change findings");
    assert_eq!(r_fwd, r_rot, "rotating export must not change findings");
    assert_eq!(
        r_fwd.to_canonical_json(),
        r_rev.to_canonical_json(),
        "canonical D0 JSON must be byte-identical under permutation"
    );
}

#[test]
fn clean_export_and_attached_exit_check_json() {
    let mut catalog = TestCatalog {
        enforce_existence: true,
        ..TestCatalog::default()
    };
    catalog.insert("canon_roundtrip_law", None::<String>);
    catalog.insert("scripts/e2e/close_audit.sh", Some("N38b-03"));

    let mut ancestors = BTreeSet::new();
    ancestors.insert("aaaa1111".to_owned());

    let opts = CloseAuditOptions {
        test_catalog: Some(catalog),
        in_memory_receipts: vec![
            mk_receipt("1111aaaa", &["BD-SYN-C1"], "pass", "session:rev-1", &[]),
            mk_receipt("2222bbbb", &["N38b-03"], "pass", "session:rev-2", &[]),
        ],
        ancestor_commits: Some(ancestors),
        ..CloseAuditOptions::default()
    };

    let export = [
        synth_bead_json(
            "BD-SYN-C1",
            "pass: cargo test -p frob-core canon_roundtrip_law; receipt 1111aaaa",
            "2026-03-02T10:00:00Z",
            Some("session:rev-1"),
            Some("session:impl-1"),
            "canon_roundtrip_law",
            None,
        ),
        synth_bead_json(
            "N38b-03",
            "pass: scripts/e2e/close_audit.sh; receipt 2222bbbb",
            "2026-03-02T10:05:00Z",
            Some("session:rev-2"),
            Some("session:impl-2"),
            "scripts/e2e/close_audit.sh",
            None,
        ),
    ]
    .join("\n");

    let rep = audit_export_str(&export, "synthetic:clean", &opts).expect("parse");
    assert!(
        rep.is_ok(),
        "conforming export must pass: {:?}",
        rep.findings
    );
    assert_eq!(rep.beads_checked, 2);

    let attached_raw = rep.to_attached_exit_check_json("M0", DEFAULT_REPORT_PATH);
    let attached = json::parse_strict(&attached_raw).expect("attached exit check JSON parses");
    assert_eq!(
        attached.get("check").and_then(json::JsonValue::as_str),
        Some("close-audit")
    );
    assert_eq!(
        attached.get("milestone").and_then(json::JsonValue::as_str),
        Some("M0")
    );
    assert_eq!(
        attached
            .get("blocks")
            .and_then(json::JsonValue::as_array)
            .map(<[_]>::len),
        Some(0)
    );

    // Also verify non-ancestor commit is rejected as `no-output`.
    let mut bad_ancestors = BTreeSet::new();
    bad_ancestors.insert("dead0000".to_owned());
    let opts_bad_commit = CloseAuditOptions {
        ancestor_commits: Some(bad_ancestors),
        ..opts
    };
    let rep_bad_c =
        audit_export_str(&export, "synthetic:bad_commit", &opts_bad_commit).expect("parse");
    assert_eq!(rep_bad_c.count(HarnessReason::NoOutput), 2);
}

#[test]
fn run_cli_emits_pure_attached_json_without_libtest_framing_and_handles_errors() {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_nanos();
    let scratch = env::temp_dir().join(format!(
        "frob-close-audit-cli-{}-{stamp}",
        std::process::id()
    ));
    fs::create_dir_all(scratch.join("scripts/e2e")).expect("create scripts/e2e");
    fs::create_dir_all(scratch.join("receipts/gates")).expect("create receipts/gates");
    fs::create_dir_all(scratch.join("docs/delivery/logs")).expect("create logs");

    fs::write(
        scratch.join("scripts/e2e/syn_cli_alpha.sh"),
        "#!/usr/bin/env bash\n# bead=BD-SYN-CLI-1 milestone=M0\n",
    )
    .expect("write synthetic e2e");
    fs::write(
        scratch.join("receipts/gates/1111aaaa.json"),
        concat!(
            "{\"schema\":\"frob.gauntlet.receipt/1\",\"receipt_hash\":\"1111aaaa\",",
            "\"beads\":[\"BD-SYN-CLI-1\"],\"commit\":\"aaaa1111\",\"verdict\":\"pass\",",
            "\"recorded_by\":\"session:reviewer-a\",",
            "\"controls\":[{\"id\":\"NC-SYN-01\",\"caught\":true}]}\n"
        ),
    )
    .expect("write clean receipt");

    let clean_export = scratch.join("clean.jsonl");
    fs::write(
        &clean_export,
        format!(
            "{}\n",
            synth_bead_json(
                "BD-SYN-CLI-1",
                "pass: scripts/e2e/syn_cli_alpha.sh; receipt 1111aaaa",
                "2026-03-02T10:00:00Z",
                Some("session:reviewer-a"),
                Some("session:author-a"),
                "scripts/e2e/syn_cli_alpha.sh",
                None,
            )
        ),
    )
    .expect("write clean export");

    let out_report = scratch.join("target/gauntlet/close_audit.json");
    let args = |xs: &[&str]| xs.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();

    // 1. Clean export with --json emits pure single-object JSON parseable by exit::review.
    let mut out = Vec::new();
    let mut err = Vec::new();
    let res = run_cli(
        &args(&[
            "M0",
            "--root",
            scratch.to_str().unwrap(),
            "--export",
            clean_export.to_str().unwrap(),
            "--out",
            out_report.to_str().unwrap(),
            "--json",
        ]),
        &mut out,
        &mut err,
    );
    assert_eq!(res, Ok(()), "stderr: {}", String::from_utf8_lossy(&err));
    assert!(
        err.is_empty(),
        "unexpected stderr: {}",
        String::from_utf8_lossy(&err)
    );
    let stdout_s = String::from_utf8(out).expect("utf8 stdout");
    let parsed = json::parse_strict(&stdout_s).expect("stdout must be pure valid JSON");
    assert_eq!(
        parsed.get("check").and_then(json::JsonValue::as_str),
        Some("close-audit")
    );
    assert_eq!(
        parsed.get("milestone").and_then(json::JsonValue::as_str),
        Some("M0")
    );
    assert_eq!(
        parsed.get("report_path").and_then(json::JsonValue::as_str),
        Some("target/gauntlet/close_audit.json")
    );
    let payload = AttachedCheckPayload::parse_json(&stdout_s, "close-audit")
        .expect("exit::review parser must accept close_audit --json stdout");
    assert!(
        payload.blocks.is_empty(),
        "clean export should have 0 blocks"
    );
    assert!(payload.warnings.is_empty());
    assert!(out_report.is_file(), "report JSON must be written to --out");

    // 2. Without --json emits Markdown section.
    let mut md_out = Vec::new();
    let mut md_err = Vec::new();
    assert_eq!(
        run_cli(
            &args(&[
                "M0",
                "--root",
                scratch.to_str().unwrap(),
                "--export",
                clean_export.to_str().unwrap(),
                "--out",
                out_report.to_str().unwrap(),
            ]),
            &mut md_out,
            &mut md_err,
        ),
        Ok(())
    );
    assert!(
        String::from_utf8(md_out)
            .expect("utf8 md")
            .starts_with("## Close Audit (M0)\n")
    );

    // 3. Export with planted self-closed finding: exits Ok(()) in attached mode with block in blocks[],
    //    and exits Err(1) when --fail-on-findings is also set.
    fs::write(
        scratch.join("receipts/gates/5555eeee.json"),
        concat!(
            "{\"schema\":\"frob.gauntlet.receipt/1\",\"receipt_hash\":\"5555eeee\",",
            "\"beads\":[\"BD-SYN-SELF\"],\"commit\":\"aaaa1111\",\"verdict\":\"pass\",",
            "\"recorded_by\":\"session:solo-agent\",",
            "\"controls\":[{\"id\":\"NC-SYN-01\",\"caught\":true}]}\n"
        ),
    )
    .expect("write self-close receipt");
    fs::write(
        scratch.join("scripts/e2e/syn_cli_self.sh"),
        "#!/usr/bin/env bash\n# bead=BD-SYN-SELF milestone=M0\n",
    )
    .expect("write self-close e2e");
    let self_export = scratch.join("self_close.jsonl");
    fs::write(
        &self_export,
        format!(
            "{}\n",
            synth_bead_json(
                "BD-SYN-SELF",
                "pass: scripts/e2e/syn_cli_self.sh; receipt 5555eeee",
                "2026-03-02T10:00:00Z",
                Some("session:solo-agent"),
                Some("session:solo-agent"),
                "scripts/e2e/syn_cli_self.sh",
                None,
            )
        ),
    )
    .expect("write self-close export");

    let mut blk_out = Vec::new();
    let mut blk_err = Vec::new();
    assert_eq!(
        run_cli(
            &args(&[
                "M1",
                "--root",
                scratch.to_str().unwrap(),
                "--export",
                self_export.to_str().unwrap(),
                "--out",
                out_report.to_str().unwrap(),
                "--json",
            ]),
            &mut blk_out,
            &mut blk_err,
        ),
        Ok(())
    );
    let blk_payload =
        AttachedCheckPayload::parse_json(&String::from_utf8(blk_out).unwrap(), "close-audit")
            .expect("finding JSON parses");
    assert_eq!(blk_payload.milestone, "M1");
    assert_eq!(blk_payload.blocks.len(), 1);
    assert_eq!(blk_payload.blocks[0].id, "BD-SYN-SELF");
    assert_eq!(blk_payload.blocks[0].reason, "self-closed");

    let mut strict_out = Vec::new();
    let mut strict_err = Vec::new();
    assert_eq!(
        run_cli(
            &args(&[
                "M1",
                "--root",
                scratch.to_str().unwrap(),
                "--export",
                self_export.to_str().unwrap(),
                "--out",
                out_report.to_str().unwrap(),
                "--json",
                "--fail-on-findings",
            ]),
            &mut strict_out,
            &mut strict_err,
        ),
        Err(1)
    );
    assert!(json::parse_strict(&String::from_utf8(strict_out).unwrap()).is_ok());

    // 4. Unreadable/malformed export exits Err(1), leaves stdout empty, names export-format-unreadable on stderr.
    let bad_export = scratch.join("malformed.jsonl");
    fs::write(&bad_export, "{\"id\":\"BD-BAD\"}\n").expect("write malformed export");
    let mut bad_out = Vec::new();
    let mut bad_err = Vec::new();
    assert_eq!(
        run_cli(
            &args(&[
                "M0",
                "--root",
                scratch.to_str().unwrap(),
                "--export",
                bad_export.to_str().unwrap(),
                "--out",
                out_report.to_str().unwrap(),
                "--json",
            ]),
            &mut bad_out,
            &mut bad_err,
        ),
        Err(1)
    );
    assert!(bad_out.is_empty(), "error path must not pollute stdout");
    assert!(
        String::from_utf8_lossy(&bad_err).contains("export-format-unreadable"),
        "stderr should report export-format-unreadable: {}",
        String::from_utf8_lossy(&bad_err)
    );

    // 5. Usage and argument validation.
    let mut help_out = Vec::new();
    let mut help_err = Vec::new();
    assert_eq!(
        run_cli(&args(&["--help"]), &mut help_out, &mut help_err),
        Ok(())
    );
    assert!(String::from_utf8_lossy(&help_out).contains("usage: close_audit"));

    for bad_args in [
        args(&[]),
        args(&["M9"]),
        args(&["M0", "M1"]),
        args(&["M0", "--root"]),
        args(&["M0", "--root", ""]),
        args(&["M0", "--bogus"]),
        args(&["--json"]),
    ] {
        let mut u_out = Vec::new();
        let mut u_err = Vec::new();
        assert_eq!(
            run_cli(&bad_args, &mut u_out, &mut u_err),
            Err(2),
            "expected Err(2) for {bad_args:?}"
        );
        assert!(u_out.is_empty(), "usage error must not write to stdout");
    }
}
