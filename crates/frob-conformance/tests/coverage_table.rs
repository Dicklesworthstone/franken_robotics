#![deny(unsafe_code)]

//! Suite coverage expectation table, meta-tests, and obligations burn-down tests
//! (`N38b-49`, Appendix M.37, Appendix N.35, §38.6, `GATE-GAUNT-02`, `GATE-GAUNT-01`).
//!
//! Honors `FROB_COVERAGE_ROOT` (falling back to workspace root) and `FROB_OBLIGATIONS_OUT`
//! so `scripts/e2e/ka_obligations.sh` can run every meta-test and planted defect against an
//! isolated scratch copy without mutating the live checkout.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::control_runner::{
    ControlEval, ControlRunnerConfig, run_controls_for_gate, write_obligations_for_controls_run,
};
use frob_conformance::controls::CONTROLS_PATH;
use frob_conformance::exit::{
    ExitQueryError, ExitQueryOptions, ExitVerdict, query_exit_in_memory, query_exit_tree,
    write_exit_report,
};
use frob_conformance::gates_v0::GATES_PATH;
use frob_conformance::known_answers::coverage::{
    COVERAGE_PLAN_TIME_PATH, CoveragePlanTime, ExitBurnDownSnapshot, OBLIGATIONS_REPORT_SCHEMA,
    ObligationColumns, check_adopted_rows_add_no_obligation, check_burn_down_monotone,
    check_changes_are_dated, check_chapters_without_rows, check_column_sums,
    check_per_chapter_counts, check_ranges_contiguous, check_row_eligible_for_gate,
    check_shared_fixture_marks, check_totals, check_zero_by_m3,
    compute_obligations_report_from_parts, coverage_workspace_root, load_plan_time_seed,
    parse_obligations_summary_json, render_obligations_markdown_table, validate_plan_time_seed,
    write_obligations_report, write_obligations_report_to_path,
};
use frob_conformance::known_answers::{
    Eligibility, KNOWN_ANSWERS_PATH, PLAN_TIME_SEED_FIXTURE_PATH, ValidationOptions,
    is_no_stated_control, load_and_validate, row_key, validate_rows,
};
use frob_conformance::register::milestones::MILESTONES_PATH;
use frob_conformance::register::validate::parse_register_bytes;
use frob_conformance::tiers::{
    Budget, ControlRunOutcome, ControlSpec, Ctx, Entry, Measured, Milestone, Outcome, ReceiptError,
    RunError, RunOptions, Site, Tier, TierTable, run_tier,
};
use frob_core::testkit::GateOutcome;
use frob_core::testkit::registry::{Controls, KnownAnswers, Tolerance};

/// Serializes tests in this binary that invoke `write_obligations_report` (which honors
/// `FROB_OBLIGATIONS_OUT` when set by `scripts/e2e/ka_obligations.sh`) so parallel test threads
/// cannot overwrite each other's output file.
static OBLIGATIONS_OUT_LOCK: Mutex<()> = Mutex::new(());

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("locate workspace root")
        .to_path_buf()
}

fn scratch_dir(tag: &str) -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dir = env::temp_dir().join(format!(
        "frob_cov_{tag}_{}_{}_{}",
        std::process::id(),
        nanos,
        n
    ));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

// ---------------------------------------------------------------------------
// Meta-test 1: per_chapter_counts
// ---------------------------------------------------------------------------

#[test]
fn per_chapter_counts() {
    let root = coverage_workspace_root();
    let exp = CoveragePlanTime::load(&root).expect("load coverage_plan_time.toml");
    let pt = load_plan_time_seed(&root).expect("load plan_time_835.toml");

    let observed = check_per_chapter_counts(&exp, pt.all())
        .unwrap_or_else(|e| panic!("per_chapter_counts failed:\n{e}"));
    assert_eq!(observed.len(), 35, "expected 35 chapters with rows");

    // In-memory negative control: dropping Spark must fail and name `Spark`.
    let mut dropped = exp.clone();
    dropped.chapters.retain(|c| c.name != "Spark");
    let err = check_per_chapter_counts(&dropped, pt.all())
        .expect_err("dropping Spark from expectation file must fail per_chapter_counts");
    assert!(
        err.message.contains("Spark"),
        "expected dropped-chapter failure to name `Spark`, got: {err}"
    );
}

// ---------------------------------------------------------------------------
// Meta-test 2: totals
// ---------------------------------------------------------------------------

#[test]
fn totals() {
    let root = coverage_workspace_root();
    let exp = CoveragePlanTime::load(&root).expect("load coverage_plan_time.toml");
    let pt = load_plan_time_seed(&root).expect("load plan_time_835.toml");
    let report = validate_plan_time_seed(&root, pt.all()).expect("validate plan_time_835.toml");

    check_totals(&exp, &report).unwrap_or_else(|e| panic!("totals failed:\n{e}"));
    assert_eq!(exp.totals.ka_rows, 835);
    assert_eq!(exp.totals.no_stated_control, 325);
    assert_eq!(exp.totals.tolerance_to_set, 133);
    assert_eq!(exp.totals.cx_entries, 384);
    assert_eq!(exp.totals.ka_shared_fixture_marks, 14);
    assert_eq!(exp.totals.cx_shared_fixture_marks, 13);
    assert_eq!(exp.totals.cx_words_only, 17);
    assert_eq!(exp.totals.tiers.g0, 135);
    assert_eq!(exp.totals.tiers.g1, 591);
    assert_eq!(exp.totals.tiers.g2, 16);
    assert_eq!(exp.totals.tiers.g3, 36);
    assert_eq!(exp.totals.tiers.g4, 19);
    assert_eq!(exp.totals.tiers.g5, 38);
}

// ---------------------------------------------------------------------------
// Meta-test 3: ranges_contiguous
// ---------------------------------------------------------------------------

#[test]
fn ranges_contiguous() {
    let root = coverage_workspace_root();
    let exp = CoveragePlanTime::load(&root).expect("load coverage_plan_time.toml");
    check_ranges_contiguous(&exp).unwrap_or_else(|e| panic!("ranges_contiguous failed:\n{e}"));

    // Negative control: creating a 1-row gap/overlap must be rejected.
    let mut bad = exp.clone();
    bad.chapters[1].ka_start += 1;
    let err = check_ranges_contiguous(&bad)
        .expect_err("non-contiguous KA block must fail ranges_contiguous");
    assert!(
        err.message.contains("gap/overlap") || err.message.contains("spans"),
        "unexpected error: {err}"
    );
}

// ---------------------------------------------------------------------------
// Meta-test 4: changes_are_dated
// ---------------------------------------------------------------------------

#[test]
fn changes_are_dated() {
    let root = coverage_workspace_root();
    let exp = CoveragePlanTime::load(&root).expect("load coverage_plan_time.toml");
    let pt = load_plan_time_seed(&root).expect("load plan_time_835.toml");
    let (live, _) = KnownAnswers::load(&root).expect("load known_answers.toml");

    let audit = check_changes_are_dated(&exp, pt.all(), live.all())
        .unwrap_or_else(|e| panic!("changes_are_dated failed:\n{e}"));
    assert!(
        !audit.added_ka_rows.is_empty(),
        "expected adopted rows KA-836..KA-849 to be audited as dated additions"
    );

    // Negative control: changing one live `none stated` row to a stated control without a dated
    // `[[change]]` line must fail and name the row.
    let mut mutated_ctrl = live.all().to_vec();
    let target_ctrl = mutated_ctrl
        .iter_mut()
        .find(|r| is_no_stated_control(&r.control))
        .expect("live registry still has at least one open `none stated` row");
    let target_ctrl_id = row_key(target_ctrl).to_owned();
    target_ctrl.control.text = "Synthetic undated negative control".to_owned();
    let err_ctrl = check_changes_are_dated(&exp, pt.all(), &mutated_ctrl)
        .expect_err("undated control count change must fail changes_are_dated");
    assert!(
        err_ctrl.message.contains(&target_ctrl_id),
        "expected changes_are_dated error to name `{target_ctrl_id}`, got: {err_ctrl}"
    );

    // Negative control: changing one live `to-set` row to a concrete tolerance without a dated
    // line must also fail and name the row.
    let mut mutated_tol = live.all().to_vec();
    let target_tol = mutated_tol
        .iter_mut()
        .find(|r| matches!(r.tolerance, Tolerance::ToSet))
        .expect("live registry still has at least one open `to-set` row");
    let target_tol_id = row_key(target_tol).to_owned();
    target_tol.tolerance = Tolerance::Exact;
    let err_tol = check_changes_are_dated(&exp, pt.all(), &mutated_tol)
        .expect_err("undated tolerance count change must fail changes_are_dated");
    assert!(
        err_tol.message.contains(&target_tol_id),
        "expected changes_are_dated error to name `{target_tol_id}`, got: {err_tol}"
    );
}

// ---------------------------------------------------------------------------
// Structural test 5: column_sums
// ---------------------------------------------------------------------------

#[test]
fn column_sums() {
    let root = coverage_workspace_root();
    let exp = CoveragePlanTime::load(&root).expect("load coverage_plan_time.toml");
    check_column_sums(&exp).unwrap_or_else(|e| panic!("column_sums failed:\n{e}"));
}

// ---------------------------------------------------------------------------
// Structural test 6: shared_fixture_marks_are_14
// ---------------------------------------------------------------------------

#[test]
fn shared_fixture_marks_are_14() {
    let root = coverage_workspace_root();
    let exp = CoveragePlanTime::load(&root).expect("load coverage_plan_time.toml");
    let pt = load_plan_time_seed(&root).expect("load plan_time_835.toml");
    let report = validate_plan_time_seed(&root, pt.all()).expect("validate plan_time_835.toml");
    check_shared_fixture_marks(&exp, &report)
        .unwrap_or_else(|e| panic!("shared_fixture_marks_are_14 failed:\n{e}"));
}

// ---------------------------------------------------------------------------
// Structural test 7: chapters_without_rows
// ---------------------------------------------------------------------------

#[test]
fn chapters_without_rows() {
    let root = coverage_workspace_root();
    let exp = CoveragePlanTime::load(&root).expect("load coverage_plan_time.toml");
    check_chapters_without_rows(&exp)
        .unwrap_or_else(|e| panic!("chapters_without_rows failed:\n{e}"));
    assert_eq!(exp.chapters_without_rows.len(), 3);

    // Negative control: a design chapter with neither rows nor a chapters_without_rows entry
    // must be reported by name.
    let mut missing = exp.clone();
    missing
        .chapters_without_rows
        .retain(|c| c.name != "Principles");
    let err = check_chapters_without_rows(&missing)
        .expect_err("omitting Principles must fail chapters_without_rows");
    assert!(
        err.message.contains("Principles"),
        "expected missing-chapter error to name `Principles`, got: {err}"
    );
}

// ---------------------------------------------------------------------------
// Burn-down test 8: burn_down_monotone
// ---------------------------------------------------------------------------

#[test]
fn burn_down_monotone() {
    let mk = |ms: &str, control: usize, appended: usize| ExitBurnDownSnapshot {
        milestone: ms.to_owned(),
        columns: ObligationColumns {
            tolerance: 100,
            control,
            derivation: 100,
            unreconciled: 0,
        },
        appended_rows_since_prev: appended,
        digest: None,
    };

    // Three exits with control-column counts 325, 310, 312 and no appended row -> rejected at 3rd.
    let bad_history = vec![mk("M0", 325, 0), mk("M1", 310, 0), mk("M2", 312, 0)];
    let err = check_burn_down_monotone(&bad_history)
        .expect_err("control rise 310 -> 312 with 0 appended rows must fail");
    assert!(
        err.message.contains("exit #3") && err.message.contains("control"),
        "expected error naming exit #3 and control column, got: {err}"
    );

    // Same counts with two appended rows at the third exit -> accepted.
    let ok_history = vec![mk("M0", 325, 0), mk("M1", 310, 0), mk("M2", 312, 2)];
    check_burn_down_monotone(&ok_history)
        .unwrap_or_else(|e| panic!("control rise +2 with 2 appended rows must pass: {e}"));
}

// ---------------------------------------------------------------------------
// Burn-down test 9: zero_by_m3_enforced
// ---------------------------------------------------------------------------

#[test]
fn zero_by_m3_enforced() {
    let root = coverage_workspace_root();
    let exp = CoveragePlanTime::load(&root).expect("load coverage_plan_time.toml");
    let (live, _) = KnownAnswers::load(&root).expect("load known_answers.toml");

    // Pick a single live row whose derivation file exists on disk, then place an open tolerance
    // obligation on it and vary only its `due` milestone between M2 and M4.
    let mut row = live
        .all()
        .iter()
        .find(|r| r.id == "KA-845")
        .or_else(|| live.all().first())
        .expect("live registry non-empty")
        .clone();
    row.tolerance = Tolerance::ToSet;
    row.printed.clear();
    row.due = "M2".to_owned();

    let rep_m2_due = compute_obligations_report_from_parts(
        &root,
        Milestone::M3,
        &exp,
        std::slice::from_ref(&row),
        std::slice::from_ref(&row),
        0,
        0,
    )
    .expect("compute synthetic report (due M2)");
    // Before M3, open obligations are reported rather than failing the M3 gate.
    check_zero_by_m3(&rep_m2_due, Milestone::M2).expect("M2 run should not enforce zero-by-M3 yet");
    // At M3, an open row due at M2 MUST fail GATE-GAUNT-02.
    let err = check_zero_by_m3(&rep_m2_due, Milestone::M3)
        .expect_err("open obligation due at M2 must fail at M3");
    assert!(
        err.message.contains("GATE-GAUNT-02") && err.message.contains(row_key(&row)),
        "expected M3 failure naming GATE-GAUNT-02 and row, got: {err}"
    );

    // Moving the exact same open row's `due` to M4 MUST pass at M3.
    row.due = "M4".to_owned();
    let rep_m4_due = compute_obligations_report_from_parts(
        &root,
        Milestone::M3,
        &exp,
        std::slice::from_ref(&row),
        std::slice::from_ref(&row),
        0,
        0,
    )
    .expect("compute synthetic report (due M4)");
    check_zero_by_m3(&rep_m4_due, Milestone::M3)
        .unwrap_or_else(|e| panic!("open obligation due at M4 must pass at M3: {e}"));
}

// ---------------------------------------------------------------------------
// Burn-down test 10: obligation_not_counted_as_pass
// ---------------------------------------------------------------------------

#[test]
fn obligation_not_counted_as_pass() {
    let root = coverage_workspace_root();
    let mut opts = ValidationOptions::for_root(&root);
    opts.check_second_files = false;
    let (live, report) = load_and_validate(&root, &opts).expect("load live known_answers.toml");

    // Verify a live `to-set` row is refused as `not-eligible`.
    let to_set_row = live
        .all()
        .iter()
        .find(|r| matches!(r.tolerance, Tolerance::ToSet))
        .expect("live registry has at least one `to-set` row");
    let rr = report
        .row(row_key(to_set_row))
        .expect("row report for to-set row");
    assert!(
        !rr.is_eligible() && rr.has_state(&Eligibility::ObligationTolerance),
        "to-set row `{}` must carry ObligationTolerance, got {:?}",
        row_key(to_set_row),
        rr.states
    );
    let err = check_row_eligible_for_gate(to_set_row, rr)
        .expect_err("offering a to-set row toward a gate must be refused");
    assert!(
        err.contains("not-eligible"),
        "expected `not-eligible` refusal, got: {err}"
    );

    // Also verify mutating an otherwise eligible row to `to-set` immediately demotes it.
    let mut rows = live.all().to_vec();
    let eligible_idx = rows
        .iter()
        .position(|r| report.row(row_key(r)).is_some_and(|rr| rr.is_eligible()))
        .expect("live registry has at least one eligible row");
    let key = row_key(&rows[eligible_idx]).to_owned();
    rows[eligible_idx].tolerance = Tolerance::ToSet;
    let after = validate_rows(&rows, &opts).expect("re-validate with planted to-set");
    let after_rr = after.row(&key).expect("mutated row report");
    assert!(!after_rr.is_eligible());
    let err2 = check_row_eligible_for_gate(&rows[eligible_idx], after_rr)
        .expect_err("mutated to-set row must be refused as not-eligible");
    assert!(err2.contains("not-eligible") && err2.contains(&key));
}

// ---------------------------------------------------------------------------
// Adopted rows test 11: adopted_rows_add_no_obligation
// ---------------------------------------------------------------------------

#[test]
fn adopted_rows_add_no_obligation() {
    let root = coverage_workspace_root();
    let exp = CoveragePlanTime::load(&root).expect("load coverage_plan_time.toml");
    let mut opts = ValidationOptions::for_root(&root);
    opts.check_second_files = false;
    let (live, report) = load_and_validate(&root, &opts).expect("load live known_answers.toml");

    check_adopted_rows_add_no_obligation(&exp, live.all(), &report)
        .unwrap_or_else(|e| panic!("adopted_rows_add_no_obligation failed:\n{e}"));
}

// ---------------------------------------------------------------------------
// Burn-down test 12: burn_down_report
// ---------------------------------------------------------------------------

#[test]
fn burn_down_report() {
    let _guard = OBLIGATIONS_OUT_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = coverage_workspace_root();
    let ms_raw = env::var("FROB_OBLIGATIONS_MILESTONE").unwrap_or_else(|_| "M0".to_owned());
    let run_ms = Milestone::parse(&ms_raw).expect("valid FROB_OBLIGATIONS_MILESTONE");

    // Primary producer (same function called by G1 and tests).
    let written_g1 = write_obligations_report(&root, run_ms.as_str())
        .unwrap_or_else(|e| panic!("write_obligations_report failed: {e}"));
    let rep = &written_g1.report;

    assert_eq!(rep.schema, OBLIGATIONS_REPORT_SCHEMA);
    assert_eq!(rep.milestone, run_ms.as_str());
    rep.check_coverage_reconciliation()
        .unwrap_or_else(|e| panic!("burn-down reconciliation failed: {e}"));

    // Negative controls on the identity: a tolerance closure without its dated line, and an
    // appended row's open obligation miscounted, each fail reconciliation and name the column.
    let mut undated = rep.clone();
    undated.dated_tolerance_closures += 1;
    let err = undated
        .check_coverage_reconciliation()
        .expect_err("an undated tolerance closure must fail reconciliation");
    assert!(err.to_string().contains("tolerance total"), "{err}");
    let mut miscounted = rep.clone();
    miscounted.appended_open.control += 1;
    let err = miscounted
        .check_coverage_reconciliation()
        .expect_err("a miscounted appended control obligation must fail reconciliation");
    assert!(err.to_string().contains("control total"), "{err}");

    // Every obligation entry names the bead that owns it.
    assert!(
        !rep.entries.is_empty(),
        "expected open obligations at plan/M0 time"
    );
    for entry in &rep.entries {
        assert!(
            !entry.owner_bead.trim().is_empty(),
            "entry `{}` missing owner_bead",
            entry.row
        );
        assert!(
            !entry.columns.is_empty(),
            "entry `{}` missing obligation columns",
            entry.row
        );
    }

    // Parse written JSON back via the strict JSON reader used by N38b-47 & exit records.
    let disk_bytes = fs::read(&written_g1.path).expect("read written obligations.json");
    let parsed = parse_obligations_summary_json(&disk_bytes)
        .unwrap_or_else(|e| panic!("parse_obligations_summary_json failed: {e}"));
    assert_eq!(parsed.schema, OBLIGATIONS_REPORT_SCHEMA);
    assert_eq!(parsed.totals, rep.totals);
    assert_eq!(parsed.due_by_m3, rep.due_by_m3);
    assert_eq!(parsed.entry_count, rep.entries.len());
    assert_eq!(parsed.blake3_hex, written_g1.blake3_hex);

    // All-controls run uses the exact same canonical function and produces byte-identical output.
    let written_controls = write_obligations_for_controls_run(&root, run_ms)
        .expect("write_obligations_for_controls_run")
        .expect("coverage inputs present");
    assert_eq!(written_controls.blake3_hex, written_g1.blake3_hex);
    assert_eq!(written_controls.report, written_g1.report);

    // Milestone exit attachment (`write_obligations_report_to_path`) produces byte-identical output.
    let scratch = scratch_dir("exit_attach");
    let exit_out = scratch.join("obligations.json");
    let written_exit = write_obligations_report_to_path(&root, run_ms.as_str(), &exit_out)
        .expect("write exit obligations.json");
    assert_eq!(written_exit.blake3_hex, written_g1.blake3_hex);
    assert_eq!(
        fs::read(&exit_out).expect("read exit obligations.json"),
        disk_bytes
    );

    // Markdown table for G1 accounts renders every chapter and the Total row.
    let md = render_obligations_markdown_table(rep);
    assert!(md.contains("| **Total** |"));
    assert!(md.contains("Spark"));
    assert!(md.contains("The constructions"));
}

// ---------------------------------------------------------------------------
// E2E plant probe (`obligation-counted-as-pass`): offers a `to-set` row toward
// a gate and fails loudly with `not-eligible` (run by scripts/e2e/ka_obligations.sh).
// ---------------------------------------------------------------------------

#[test]
#[ignore = "invoked by scripts/e2e/ka_obligations.sh plant obligation-counted-as-pass"]
fn obligation_gate_offer_probe() {
    let root = coverage_workspace_root();
    let target = env::var("FROB_PLANT_TO_SET_ROW").unwrap_or_else(|_| "KA-191".to_owned());
    let mut opts = ValidationOptions::for_root(&root);
    opts.check_second_files = false;
    let (live, report) = load_and_validate(&root, &opts).expect("load known_answers.toml");
    let row = live
        .all()
        .iter()
        .find(|r| row_key(r) == target)
        .unwrap_or_else(|| panic!("row `{target}` not found in known_answers.toml"));
    let rr = report
        .row(&target)
        .unwrap_or_else(|| panic!("row report `{target}` missing"));
    if let Err(reason) = check_row_eligible_for_gate(row, rr) {
        panic!("{reason}");
    }
}

// ---------------------------------------------------------------------------
// Production-path wiring tests (`N38b-49`): exit writer ordering & errors,
// exit query zero-by-M3 + M4-due control, G1 runner & all-controls runner.
// ---------------------------------------------------------------------------

fn copy_rel(src_root: &Path, dst_root: &Path, rel: &str) {
    let dst = dst_root.join(rel);
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).expect("create fixture parent dir");
    }
    fs::copy(src_root.join(rel), &dst).expect("copy fixture file");
}

fn populate_exit_and_obligations_tree(dst: &Path) {
    let repo = repo_root();
    let cov = coverage_workspace_root();
    for rel in [
        GATES_PATH,
        MILESTONES_PATH,
        CONTROLS_PATH,
        "fixtures/gauntlet/own_gaunt02_known_answers.toml",
    ] {
        copy_rel(&repo, dst, rel);
    }
    for rel in [
        COVERAGE_PLAN_TIME_PATH,
        PLAN_TIME_SEED_FIXTURE_PATH,
        KNOWN_ANSWERS_PATH,
    ] {
        copy_rel(&cov, dst, rel);
    }
    #[cfg(unix)]
    for dir_rel in ["docs/derivations", "docs/pilots", "receipts/pilots"] {
        let src = repo.join(dir_rel);
        let link = dst.join(dir_rel);
        if src.is_dir() && !link.exists() {
            if let Some(parent) = link.parent() {
                fs::create_dir_all(parent).expect("create symlink parent dir");
            }
            std::os::unix::fs::symlink(&src, &link).expect("symlink docs/receipts dir");
        }
    }
}

#[test]
fn write_exit_report_writes_obligations_before_receipt_and_propagates_errors() {
    // 1. Clean isolated root: write_exit_report writes `obligations.json` byte-identically
    //    alongside the exit receipt.
    let ws_ok = scratch_dir("exit_oblig_ok");
    populate_exit_and_obligations_tree(&ws_ok);
    let rep_m0 = query_exit_tree(&ws_ok, "M0", &ExitQueryOptions::default())
        .expect("query_exit_tree M0 on clean obligations tree");
    let written = write_exit_report(&ws_ok, &rep_m0)
        .expect("write_exit_report M0 with clean obligations inputs");
    let oblig_path = ws_ok.join("docs/delivery/exits/M0/obligations.json");
    assert!(
        oblig_path.is_file(),
        "write_exit_report must write obligations.json"
    );
    assert!(
        written.receipt_path.is_file(),
        "write_exit_report must write exit receipt"
    );
    let expected_path = ws_ok.join("expected_obligations.json");
    write_obligations_report_to_path(&ws_ok, "M0", &expected_path)
        .expect("canonical write_obligations_report_to_path");
    assert_eq!(
        fs::read(&oblig_path).expect("read exit obligations.json"),
        fs::read(&expected_path).expect("read expected obligations.json"),
        "exit obligations.json must be byte-identical to canonical producer"
    );

    // 2. Unwritable `obligations.json` (blocked by a directory): write_exit_report MUST return
    //    Err(ExitQueryError::Io) and emit ZERO exit receipts.
    let ws_blocked = scratch_dir("exit_oblig_blocked");
    populate_exit_and_obligations_tree(&ws_blocked);
    fs::create_dir_all(ws_blocked.join("docs/delivery/exits/M0/obligations.json"))
        .expect("create blocking directory at obligations.json");
    let err_blocked = write_exit_report(&ws_blocked, &rep_m0)
        .expect_err("write_exit_report must fail when obligations.json cannot be written");
    assert!(
        matches!(err_blocked, ExitQueryError::Io(ref msg) if msg.contains("obligations")),
        "expected ExitQueryError::Io naming obligations, got: {err_blocked:?}"
    );
    let receipts_blocked = ws_blocked.join("docs/delivery/exits/M0/receipts");
    let blocked_count = fs::read_dir(&receipts_blocked)
        .map(|it| it.count())
        .unwrap_or(0);
    assert_eq!(
        blocked_count, 0,
        "write_exit_report must not write a receipt before obligations.json succeeds"
    );

    // 3. Malformed `coverage_plan_time.toml` (all three input paths present): write_exit_report
    //    MUST fail explicitly and emit ZERO exit receipts.
    let ws_corrupt = scratch_dir("exit_oblig_corrupt");
    populate_exit_and_obligations_tree(&ws_corrupt);
    fs::write(
        ws_corrupt.join(COVERAGE_PLAN_TIME_PATH),
        "malformed = [unclosed\n",
    )
    .expect("corrupt coverage_plan_time.toml");
    let err_corrupt = write_exit_report(&ws_corrupt, &rep_m0)
        .expect_err("write_exit_report must fail on malformed coverage_plan_time.toml");
    assert!(
        matches!(err_corrupt, ExitQueryError::Io(ref msg) if msg.contains("obligations")),
        "expected ExitQueryError::Io naming obligations, got: {err_corrupt:?}"
    );
    let receipts_corrupt = ws_corrupt.join("docs/delivery/exits/M0/receipts");
    let corrupt_count = fs::read_dir(&receipts_corrupt)
        .map(|it| it.count())
        .unwrap_or(0);
    assert_eq!(
        corrupt_count, 0,
        "write_exit_report must write zero receipts when obligations computation fails"
    );
}

#[test]
fn query_exit_tree_enforces_zero_by_m3_and_allows_m4_due() {
    let ws = scratch_dir("exit_query_m3");
    populate_exit_and_obligations_tree(&ws);

    // 1. At M0, open obligations are reported rather than blocking via obligations-overdue-m3.
    let rep_m0 = query_exit_tree(&ws, "M0", &ExitQueryOptions::default())
        .expect("query_exit_tree M0 with obligations inputs");
    assert!(
        !rep_m0.has_blocking_reason("obligations-overdue-m3"),
        "M0 exit must not enforce zero-by-M3 blocking"
    );

    // 2. At M3, live open obligations due <= M3 MUST block GATE-GAUNT-02 in production.
    let rep_m3 = query_exit_tree(&ws, "M3", &ExitQueryOptions::default())
        .expect("query_exit_tree M3 with obligations inputs");
    assert_eq!(rep_m3.verdict, ExitVerdict::NotReady);
    assert!(
        rep_m3
            .blocking
            .iter()
            .any(|b| b.gate_id == "GATE-GAUNT-02" && b.reason == "obligations-overdue-m3"),
        "M3 exit must block GATE-GAUNT-02 with obligations-overdue-m3, got: {:?}",
        rep_m3.blocking
    );

    // 3. M4-due control in production query_exit_in_memory: an open obligation due at M4 does NOT
    //    block M3, while the exact same obligation moved to due=M2 DOES block M3 on GATE-GAUNT-02.
    let cov_root = coverage_workspace_root();
    let exp = CoveragePlanTime::load(&cov_root).expect("load coverage_plan_time.toml");
    let (live, _) = KnownAnswers::load(&cov_root).expect("load known_answers.toml");
    let gates_bytes = fs::read(repo_root().join(GATES_PATH)).expect("read gates.toml");
    let register = parse_register_bytes(&gates_bytes, GATES_PATH).expect("parse gates.toml");
    let ctrls = Controls::default();

    let mut row = live
        .all()
        .iter()
        .find(|r| r.id == "KA-845")
        .or_else(|| live.all().first())
        .expect("live registry non-empty")
        .clone();
    row.tolerance = Tolerance::ToSet;
    row.printed.clear();
    row.due = "M4".to_owned();

    let rep_m4_only = compute_obligations_report_from_parts(
        &cov_root,
        Milestone::M3,
        &exp,
        std::slice::from_ref(&row),
        std::slice::from_ref(&row),
        0,
        0,
    )
    .expect("compute synthetic M4-only report");
    assert!(rep_m4_only.due_by_m3.is_zero());
    assert!(rep_m4_only.totals.tolerance >= 1);

    let exit_m4_only = query_exit_in_memory(
        "M3",
        &register,
        None,
        &ctrls,
        &[],
        None,
        &ExitQueryOptions {
            obligations: Some(&rep_m4_only),
            ..ExitQueryOptions::default()
        },
    )
    .expect("query_exit_in_memory M3 with M4-only obligation");
    assert!(
        !exit_m4_only.has_blocking_reason("obligations-overdue-m3"),
        "M4-due open obligation must remain allowed at M3"
    );

    row.due = "M2".to_owned();
    let rep_m2_due = compute_obligations_report_from_parts(
        &cov_root,
        Milestone::M3,
        &exp,
        std::slice::from_ref(&row),
        std::slice::from_ref(&row),
        0,
        0,
    )
    .expect("compute synthetic M2-due report");
    let exit_m2_due = query_exit_in_memory(
        "M3",
        &register,
        None,
        &ctrls,
        &[],
        None,
        &ExitQueryOptions {
            obligations: Some(&rep_m2_due),
            ..ExitQueryOptions::default()
        },
    )
    .expect("query_exit_in_memory M3 with M2-due obligation");
    assert_eq!(exit_m2_due.verdict, ExitVerdict::NotReady);
    assert!(
        exit_m2_due
            .blocking
            .iter()
            .any(|b| b.gate_id == "GATE-GAUNT-02" && b.reason == "obligations-overdue-m3"),
        "M2-due open obligation must block M3 exit on GATE-GAUNT-02"
    );

    // 4. Malformed coverage_plan_time.toml with all three inputs present fails query_exit_tree.
    let ws_bad = scratch_dir("exit_query_corrupt");
    populate_exit_and_obligations_tree(&ws_bad);
    fs::write(
        ws_bad.join(COVERAGE_PLAN_TIME_PATH),
        "malformed = [unclosed\n",
    )
    .expect("corrupt coverage_plan_time.toml");
    let err = query_exit_tree(&ws_bad, "M3", &ExitQueryOptions::default())
        .expect_err("query_exit_tree must fail on malformed coverage_plan_time.toml");
    assert!(
        matches!(err, ExitQueryError::Parse(ref msg) if msg.contains("obligations")),
        "expected ExitQueryError::Parse naming obligations, got: {err:?}"
    );
}

fn g1_ok_entry(_ctx: &mut Ctx) -> Outcome {
    Outcome::pass(Measured::exact("ok", "25/501", "ratio", "== 25/501"))
}

fn g1_caught_ctrl(_ctx: &mut Ctx) -> ControlRunOutcome {
    ControlRunOutcome::Caught
}

#[test]
fn g1_runner_propagates_obligations_error_without_writing_receipt() {
    let ws = scratch_dir("g1_oblig_err");
    let deriv_rel = "docs/derivations/ka501_test.md";
    let deriv_path = ws.join(deriv_rel);
    fs::create_dir_all(deriv_path.parent().expect("deriv parent")).expect("mkdir deriv");
    fs::write(
        &deriv_path,
        "+++\nrows = [\"KA-501\"]\n+++\n\n# KA-501 test derivation\n",
    )
    .expect("write deriv");

    let ka_path = ws.join(KNOWN_ANSWERS_PATH);
    fs::create_dir_all(ka_path.parent().expect("ka parent")).expect("mkdir registry");
    fs::write(
        &ka_path,
        format!(
            "schema = \"frob.gauntlet.known-answers/1\"\n\n\
             [[ka]]\n\
             id = \"KA-501\"\n\
             section = \"§20.16\"\n\
             owner = \"GATE-GAUNT-02\"\n\
             fixture = \"analytic-501\"\n\
             case = \"analytic-501\"\n\
             truth = {{ kind = \"rational\", value = \"25/501\" }}\n\
             tolerance = {{ kind = \"exact\" }}\n\
             tier = \"G1\"\n\
             sites = [\"host\"]\n\
             control = {{ text = \"drop last boundary\", nc = [\"NC-0001\"] }}\n\
             derivation = \"{deriv_rel}\"\n\
             label = \"DESIGN\"\n\
             due = \"M1\"\n"
        ),
    )
    .expect("write minimal known_answers.toml");

    // Place the remaining two coverage input paths so has_obligations_inputs(&ws) is true, with
    // a malformed coverage_plan_time.toml so write_obligations_report fails deterministically.
    let pt_path = ws.join(PLAN_TIME_SEED_FIXTURE_PATH);
    fs::create_dir_all(pt_path.parent().expect("pt parent")).expect("mkdir ka_seed");
    fs::write(&pt_path, "schema = \"frob.known-answers/1\"\n").expect("write seed");
    fs::write(ws.join(COVERAGE_PLAN_TIME_PATH), "malformed = [unclosed\n")
        .expect("write malformed coverage_plan_time.toml");

    static ENTRIES: &[Entry] = &[Entry {
        id: "ka:KA-501@host",
        tier: Tier::G1KnownAnswers,
        site: Site::Host,
        gates: &["GATE-GAUNT-02"],
        controls: &["NC-0001"],
        milestone: Milestone::M1,
        budget: Budget::DEFAULT,
        target_count: None,
        run: g1_ok_entry,
    }];
    static CONTROLS: &[ControlSpec] = &[ControlSpec {
        id: "NC-0001",
        gate: "GATE-GAUNT-02",
        run: g1_caught_ctrl,
    }];
    let table = TierTable::new(Tier::G1KnownAnswers, ENTRIES)
        .expect("build G1 table")
        .with_controls(CONTROLS);
    let receipts_dir = ws.join("receipts");
    let mut opts = RunOptions::for_scratch(ws.clone(), receipts_dir.clone());
    opts.milestone = Milestone::M1;
    opts.filter = Some("ka:KA-501".to_owned());

    let err = run_tier(&table, &opts)
        .expect_err("G1 runner must propagate write_obligations_report error");
    assert!(
        matches!(err, RunError::Receipt(ReceiptError::Io(ref msg)) if msg.contains("obligations")),
        "expected RunError::Receipt(ReceiptError::Io) naming obligations, got: {err:?}"
    );
    let receipt_count = fs::read_dir(&receipts_dir)
        .map(|it| it.count())
        .unwrap_or(0);
    assert_eq!(
        receipt_count, 0,
        "G1 runner must write zero receipts when obligations report generation fails"
    );
}

#[test]
fn all_controls_runner_surfaces_obligations_error_and_enforces_m3() {
    let _guard = OBLIGATIONS_OUT_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);

    let one_ctrl = Controls::parse_str(
        "schema = \"frob.gauntlet.controls/1\"\n\n\
         [[control]]\n\
         id = \"NC-0544\"\n\
         seed = \"GATE-GAUNT-02\"\n\
         gate = [\"GATE-GAUNT-02\"]\n\
         kind = \"planted-input\"\n\
         target = \"frob-conformance::known_answers\"\n\
         defect = \"to-set row offered toward gate\"\n\
         expect = \"not-eligible\"\n\
         fixture = \"fixtures/gauntlet/own_gaunt02_known_answers.toml\"\n\
         due = \"M0\"\n\
         state = \"runnable\"\n",
        "controls.toml",
    )
    .expect("parse synthetic GATE-GAUNT-02 control");

    let caught_eval = |_c: &frob_core::testkit::registry::Control, _cfg: &ControlRunnerConfig| {
        ControlEval::Failed {
            observed: "not-eligible".to_owned(),
        }
    };

    // 1. Clean workspace at M0 passes GATE-GAUNT-02 and regenerates obligations.json.
    let ws_ok = scratch_dir("ctrl_oblig_ok");
    populate_exit_and_obligations_tree(&ws_ok);
    let cfg_m0 = ControlRunnerConfig::new(ws_ok.clone(), Milestone::M0);
    let v_m0 = run_controls_for_gate("GATE-GAUNT-02", true, &one_ctrl, &cfg_m0, caught_eval);
    assert_eq!(
        *v_m0.gate_line.outcome(),
        GateOutcome::Pass,
        "clean GATE-GAUNT-02 all-controls run at M0 must pass"
    );

    // 2. Clean workspace at M3 with open <= M3 obligations FAILS GATE-GAUNT-02 via check_zero_by_m3.
    let cfg_m3 = ControlRunnerConfig::new(ws_ok, Milestone::M3);
    let v_m3 = run_controls_for_gate("GATE-GAUNT-02", true, &one_ctrl, &cfg_m3, caught_eval);
    assert_eq!(
        *v_m3.gate_line.outcome(),
        GateOutcome::Fail,
        "GATE-GAUNT-02 all-controls run at M3 must fail while due_by_m3 obligations remain open"
    );

    // 3. Corrupted coverage_plan_time.toml with all three inputs present MUST fail GATE-GAUNT-02
    //    instead of silently discarding the write_obligations_for_controls_run error.
    let ws_corrupt = scratch_dir("ctrl_oblig_corrupt");
    populate_exit_and_obligations_tree(&ws_corrupt);
    fs::write(
        ws_corrupt.join(COVERAGE_PLAN_TIME_PATH),
        "malformed = [unclosed\n",
    )
    .expect("corrupt coverage_plan_time.toml");
    let cfg_corrupt = ControlRunnerConfig::new(ws_corrupt, Milestone::M0);
    let v_corrupt =
        run_controls_for_gate("GATE-GAUNT-02", true, &one_ctrl, &cfg_corrupt, caught_eval);
    assert_eq!(
        *v_corrupt.gate_line.outcome(),
        GateOutcome::Fail,
        "GATE-GAUNT-02 all-controls run must fail when obligations report write fails"
    );
}
