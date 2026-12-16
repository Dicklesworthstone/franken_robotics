#![deny(unsafe_code)]

//! Suite coverage expectation table, meta-tests, and obligations burn-down tests
//! (`N38b-49`, Appendix M.37, Appendix N.35, §38.6, `GATE-GAUNT-02`, `GATE-GAUNT-01`).
//!
//! Honors `FROB_COVERAGE_ROOT` (falling back to workspace root) and `FROB_OBLIGATIONS_OUT`
//! so `scripts/e2e/ka_obligations.sh` can run every meta-test and planted defect against an
//! isolated scratch copy without mutating the live checkout.

use std::env;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::control_runner::write_obligations_for_controls_run;
use frob_conformance::known_answers::coverage::{
    CoveragePlanTime, ExitBurnDownSnapshot, OBLIGATIONS_REPORT_SCHEMA, ObligationColumns,
    check_adopted_rows_add_no_obligation, check_burn_down_monotone, check_changes_are_dated,
    check_chapters_without_rows, check_column_sums, check_per_chapter_counts,
    check_ranges_contiguous, check_row_eligible_for_gate, check_shared_fixture_marks, check_totals,
    check_zero_by_m3, compute_obligations_report_from_parts, coverage_workspace_root,
    load_plan_time_seed, parse_obligations_summary_json, render_obligations_markdown_table,
    validate_plan_time_seed, write_obligations_report, write_obligations_report_to_path,
};
use frob_conformance::known_answers::{
    Eligibility, ValidationOptions, is_no_stated_control, load_and_validate, row_key, validate_rows,
};
use frob_conformance::tiers::Milestone;
use frob_core::testkit::registry::{KnownAnswers, Tolerance};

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
    check_zero_by_m3(&rep_m2_due, Milestone::M2)
        .expect("M2 run should not enforce zero-by-M3 yet");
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
    let target = env::var("FROB_PLANT_TO_SET_ROW").unwrap_or_else(|_| "KA-001".to_owned());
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
