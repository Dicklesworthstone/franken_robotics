#![deny(unsafe_code)]

//! Status-accounting gate (`GATE-GAUNT-10`, `N38b-21`) integration tests and
//! E2E helper entrypoints (`§38.13`, `§38.15`, `INV-GAUNT-02`, `INV-GAUNT-05`,
//! `INV-GAUNT-06`).

use std::env;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::control_runner::ControlEval;
use frob_conformance::controls::{ControlReason, check_registry};
use frob_conformance::gates_v0::{GATES_PATH, GateRegistry};
use frob_conformance::reasons::workspace_root;
use frob_conformance::register::validate::{ValidationContext, parse_register_bytes, validate};
use frob_conformance::status_accounting::{
    GATE_GAUNT_10, GATE_GAUNT_10_ENTRY_ID, GATE_TEST_ACCT, SESSION_FRESH, SESSION_IMPL,
    check_committed_views_equal, check_no_claim_raise_law, evaluate_fixture_control,
    evaluate_nc_0004, evaluate_nc_0561, evaluate_nc_0562, extend_g0_table,
    extract_readme_status_block, verify_self_certification_refused,
    verify_uncaught_control_refused,
};
use frob_conformance::tiers::receipt::{read_and_verify_receipt, write_receipt};
use frob_conformance::tiers::{ControlRunOutcome, Milestone, RunOptions, builtins, run_tier};
use frob_core::evidence::EvidenceClass;
use frob_core::testkit::registry::{Control, ControlKind, ControlState, Controls};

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
        .join("frob-n38b21-tests")
        .join(format!("{label}-{}-{nanos}-{seq}", std::process::id()));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

#[test]
fn clause1_committed_views_match_fresh_generation() {
    let root = workspace_root();
    let summary = check_committed_views_equal(&root)
        .expect("committed README/STATUS/REGISTER must match fresh generation");
    assert!(
        summary.views_checked >= 1,
        "must verify at least README status block"
    );
    assert_eq!(summary.gates_blake3.len(), 64);
    assert_eq!(summary.readme_block_blake3.len(), 64);
}

#[test]
fn clause1_detects_hand_edited_readme_cell() {
    let root = workspace_root();
    let ws = scratch_dir("hand-edit-readme");
    fs::create_dir_all(ws.join("registries")).expect("mkdir registries");
    fs::copy(root.join(GATES_PATH), ws.join(GATES_PATH)).expect("copy gates.toml");

    let readme = fs::read_to_string(root.join("README.md")).expect("read README.md");
    assert!(
        readme.contains("| open "),
        "README.md status block must contain at least one open row"
    );
    let tampered = readme.replacen("| open ", "| pass ", 1);
    assert_ne!(tampered, readme);
    fs::write(ws.join("README.md"), tampered).expect("write tampered README.md");

    let err = check_committed_views_equal(&ws)
        .expect_err("hand-edited README cell must fail views equality check");
    assert!(
        err.contains("views-differ") && err.contains("README.md") && err.contains("line "),
        "failure must name views-differ, README.md, and line number: {err}"
    );
}

#[test]
fn clause2_self_certification_refused_and_fresh_passes() {
    let detail = verify_self_certification_refused(SESSION_IMPL, SESSION_FRESH)
        .expect("clause 2 must refuse self-certification and admit fresh session");
    assert!(detail.contains("self-certified"), "{detail}");
}

#[test]
fn clause3_uncaught_control_refused_and_handwritten_pass_rejected() {
    let detail = verify_uncaught_control_refused(SESSION_IMPL, SESSION_FRESH)
        .expect("clause 3 must refuse missed control and reject hand-written pass");
    assert!(
        detail.contains("control-not-caught") && detail.contains("uncaught-control"),
        "{detail}"
    );
}

#[test]
fn gate_gaunt_10_g0_entry_passes_with_all_three_controls_caught() {
    let root = workspace_root();
    let table =
        extend_g0_table(builtins::g0_table().expect("builtins g0")).expect("extend g0 table");
    let receipts_dir = scratch_dir("gaunt10-receipts");

    let mut opts = RunOptions::for_scratch(root, receipts_dir);
    opts.milestone = Milestone::M0;
    opts.filter = Some(GATE_GAUNT_10.to_owned());

    let out = run_tier(&table, &opts).expect("run GATE-GAUNT-10 on G0");
    assert!(
        !out.has_failure,
        "GATE-GAUNT-10 G0 entry must pass on clean checkout:\n{}",
        out.text_summary
    );

    let (receipt, _) = read_and_verify_receipt(&out.receipt_path).expect("verify receipt hash");
    let entry = receipt
        .entries
        .iter()
        .find(|e| e.id == GATE_GAUNT_10_ENTRY_ID)
        .expect("law:status-accounting@host entry present");
    assert_eq!(entry.outcome, "pass");
    assert_eq!(
        entry.measured.as_ref().expect("measured").value,
        "equal=true,self_cert_refused=true,uncaught_refused=true"
    );

    let gline = receipt
        .gates
        .iter()
        .find(|g| g.id == GATE_GAUNT_10)
        .expect("GATE-GAUNT-10 gate line present");
    assert_eq!(gline.line, "pass");

    for nc in ["NC-0004", "NC-0561", "NC-0562"] {
        let row = receipt
            .controls
            .iter()
            .find(|c| c.id == nc && c.gate == GATE_GAUNT_10)
            .unwrap_or_else(|| panic!("receipt must list control {nc} for {GATE_GAUNT_10}"));
        assert_eq!(
            row.outcome,
            ControlRunOutcome::Caught,
            "control {nc} must be caught in same-run receipt:\n{}",
            out.text_summary
        );
    }
}

#[test]
fn planted_control_evaluators_catch_all_three_gaunt10_defects() {
    let root = workspace_root();
    let nc0004_text =
        fs::read_to_string(root.join("fixtures/gauntlet/v0_uncaught_control_pass.toml"))
            .expect("read v0_uncaught_control_pass.toml");
    assert!(
        matches!(evaluate_nc_0004(&nc0004_text), ControlEval::Failed { ref observed } if observed.contains("uncaught-control")),
        "NC-0004 must catch uncaught-control"
    );

    let gaunt10_text = fs::read_to_string(root.join("fixtures/gauntlet/own_gaunt10_status.toml"))
        .expect("read own_gaunt10_status.toml");
    assert!(
        matches!(evaluate_nc_0561(&gaunt10_text), ControlEval::Failed { ref observed } if observed.contains("self-certified")),
        "NC-0561 must catch self-certified"
    );
    assert!(
        matches!(evaluate_nc_0562(&root, &gaunt10_text), ControlEval::Failed { ref observed } if observed.contains("views-differ")),
        "NC-0562 must catch views-differ"
    );
}

#[test]
fn gate_test_acct_law_and_mutation_feature_gating() {
    assert_eq!(
        check_no_claim_raise_law().expect("no-claim-raise law"),
        EvidenceClass::Estimated
    );

    let c_law = Control {
        id: "NC-9901".to_owned(),
        seed: GATE_GAUNT_10.to_owned(),
        gate: vec![GATE_TEST_ACCT.to_owned()],
        kind: ControlKind::PlantedInput,
        target: "frob-conformance::status_accounting::no_claim_raise_law".to_owned(),
        defect: "claim raise".to_owned(),
        expect: "claim-raise rejected".to_owned(),
        feature: None,
        fixture: Some("fixtures/gauntlet/status_acct_probe.toml".to_owned()),
        due: Some("M0".to_owned()),
        state: ControlState::Runnable,
        permanent: false,
        last_seen: None,
        removed_check: None,
        registered: None,
    };
    assert!(
        matches!(evaluate_fixture_control(&c_law), ControlEval::Failed { ref observed } if observed.contains("claim-raise"))
    );

    let c_mut = Control {
        id: "NC-9902".to_owned(),
        target: "frob-conformance::status_accounting::no_claim_raise_mutation".to_owned(),
        ..c_law
    };
    let res = evaluate_fixture_control(&c_mut);
    if cfg!(feature = "gauntlet-mutations") {
        assert!(
            matches!(res, ControlEval::Failed { ref observed } if observed.contains("claim-raise")),
            "with gauntlet-mutations feature, NC-9902 must catch the planted mutation, got {res:?}"
        );
    } else {
        assert!(
            matches!(res, ControlEval::Stale { .. }),
            "without gauntlet-mutations feature, NC-9902 must read stale, got {res:?}"
        );
    }
}

#[test]
fn readme_status_block_marker_edge_cases_rejected() {
    assert!(
        extract_readme_status_block("no markers here").is_err(),
        "missing markers must fail"
    );
    assert!(
        extract_readme_status_block("<!-- status:end -->\n<!-- status:begin -->\n").is_err(),
        "reversed markers must fail"
    );
    assert!(
        extract_readme_status_block(
            "<!-- status:begin -->\n<!-- status:begin -->\n<!-- status:end -->\n"
        )
        .is_err(),
        "duplicate begin marker must fail"
    );
    let (inner, line) =
        extract_readme_status_block("line1\r\n<!-- status:begin -->\r\nrow\r\n<!-- status:end -->")
            .expect("CRLF status block must parse");
    assert_eq!(inner, "row\r\n");
    assert_eq!(line, 3);
}

// ============================================================================
// E2E CLI helpers invoked by scripts/e2e/status_accounting.sh via `--ignored`
// ============================================================================

#[test]
#[ignore = "E2E CLI helper invoked by scripts/e2e/status_accounting.sh"]
#[allow(clippy::print_stdout)]
fn e2e_check_views() {
    let root = workspace_root();
    match check_committed_views_equal(&root) {
        Ok(summary) => {
            println!("VIEWS_EQUAL=1");
            println!("VIEWS_CHECKED={}", summary.views_checked);
            println!("GATES_BLAKE3={}", summary.gates_blake3);
            println!("README_BLOCK_BLAKE3={}", summary.readme_block_blake3);
        }
        Err(err) => {
            panic!("{err}");
        }
    }
}

#[test]
#[ignore = "E2E CLI helper invoked by scripts/e2e/status_accounting.sh"]
#[allow(clippy::print_stdout)]
fn e2e_validate_register() {
    let root = workspace_root();
    let raw = fs::read(root.join(GATES_PATH)).expect("read registries/gates.toml");
    let reg = parse_register_bytes(&raw, GATES_PATH).expect("parse register");
    let (ctrls, _) = Controls::load(&root).expect("load controls.toml");
    let ctx = ValidationContext {
        repo_root: Some(root.clone()),
        controls: Some(ctrls.clone()),
        ..ValidationContext::default()
    };
    let violations = validate(&reg, &ctx);

    let v0 = GateRegistry::parse_bytes(&raw, GATES_PATH).expect("parse v0 gates.toml");
    let reg_report = check_registry(&v0, &ctrls);

    let uncaught_found = reg_report
        .findings
        .iter()
        .any(|f| f.reason == ControlReason::UncaughtControl);

    println!("REGISTER_VIOLATIONS={}", violations.len());
    println!("CONTROL_FINDINGS={}", reg_report.findings.len());
    println!("UNCAUGHT_CONTROL_FOUND={}", usize::from(uncaught_found));
    for v in &violations {
        println!("VIOLATION: {v}");
    }
    for f in &reg_report.findings {
        println!("FINDING: {f}");
    }
    assert!(
        violations.is_empty() && reg_report.is_ok(),
        "register validation failed: {} violation(s), {} control finding(s)",
        violations.len(),
        reg_report.findings.len()
    );
}

#[test]
#[ignore = "E2E CLI helper invoked by scripts/e2e/status_accounting.sh step 6"]
#[allow(clippy::print_stdout)]
fn e2e_produce_missed_receipt() {
    let root = workspace_root();
    let receipts_dir = env::var_os("FROB_GAUNTLET_RECEIPTS_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("target/gauntlet/receipts"));
    let table =
        extend_g0_table(builtins::g0_table().expect("builtins g0")).expect("extend g0 table");
    let mut opts = RunOptions::for_scratch(root, receipts_dir.clone());
    opts.milestone = Milestone::M0;
    opts.filter = Some(GATE_TEST_ACCT.to_owned());

    // 1. Run the real G0 tier with FROB_STATUS_ACCT_PLANT_NOOP=1 (`--features gauntlet-mutations`)
    //    and prove the tier runner itself flags NC-9902 = missed and GATE-TEST-ACCT = fail.
    let out = run_tier(&table, &opts).expect("run GATE-TEST-ACCT with noop control");
    let has_missed = out
        .receipt
        .controls
        .iter()
        .any(|c| c.gate == GATE_TEST_ACCT && c.outcome == ControlRunOutcome::Missed);
    let tier_failed_gate = out
        .receipt
        .gates
        .iter()
        .any(|g| g.id == GATE_TEST_ACCT && g.line == "fail");
    assert!(
        out.has_failure && has_missed && tier_failed_gate,
        "expected tier runner to flag NC-9902 missed and GATE-TEST-ACCT fail when FROB_STATUS_ACCT_PLANT_NOOP=1:\n{}",
        out.text_summary
    );

    // 2. Emit a canonical BLAKE3-named receipt from that exact real run with GATE-TEST-ACCT's
    //    gate line claiming `pass` while keeping the real `NC-9902 = missed` control outcome, so
    //    `record_gate` enters Step 4 and refuses with `reason=control-not-caught` (rather than
    //    recording `status = "fail"`).
    let mut pass_with_missed = out.receipt;
    for g in &mut pass_with_missed.gates {
        if g.id == GATE_TEST_ACCT {
            g.line = "pass".to_owned();
        }
    }
    let (missed_path, hash) =
        write_receipt(&receipts_dir, &pass_with_missed).expect("write missed-control receipt");
    let (_, verified_hash) =
        read_and_verify_receipt(&missed_path).expect("verify missed-control receipt hash");
    assert_eq!(hash, verified_hash);
    println!("MISSED_RECEIPT={}", missed_path.display());
    println!("MISSED_HASH={hash}");
}
