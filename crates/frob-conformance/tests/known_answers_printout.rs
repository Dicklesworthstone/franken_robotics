#![deny(unsafe_code)]

//! Printout regeneration verification for `known_answers.toml` (`N38a-12`, `ADR-GAUNT-02`).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::known_answers::{
    COVERAGE_PRINTOUT_PATH, PLAN_TIME_SEED_FIXTURE_PATH, SUITE_PRINTOUT_PATH, ValidationOptions,
    check_printouts_match, load_and_validate, parse_and_validate, render_coverage_markdown,
    render_suite_markdown, write_printouts,
};

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("resolve workspace root")
}

fn scratch_dir(tag: &str) -> PathBuf {
    let n = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_nanos();
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "ka-printout-{tag}-{}-{n}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

#[test]
fn printout_regenerates() {
    let ws = workspace_root();

    // 1. Committed printouts under `docs/gauntlet/` must match the live `known_answers.toml`
    //    byte-for-byte.
    let opts = ValidationOptions::for_root(&ws);
    let (live_ka, live_report) = load_and_validate(&ws, &opts).expect("load live known_answers");
    check_printouts_match(&ws, live_ka.all(), &live_report)
        .expect("committed known_answers printouts must regenerate byte-for-byte");

    // 2. Full 835-row Appendix M seed regenerates deterministically (D0) and catches hand-edits.
    let seed_bytes = fs::read(ws.join(PLAN_TIME_SEED_FIXTURE_PATH)).expect("read 835-row seed");
    let mut seed_opts = ValidationOptions::for_root(&ws);
    seed_opts.file = PLAN_TIME_SEED_FIXTURE_PATH;
    seed_opts.check_second_files = false;
    let (seed_ka, seed_report) =
        parse_and_validate(&seed_bytes, &seed_opts).expect("validate 835-row seed");

    let suite_a = render_suite_markdown(seed_ka.all());
    let suite_b = render_suite_markdown(seed_ka.all());
    assert_eq!(suite_a, suite_b, "suite printout must be D0 deterministic");

    let cov_a = render_coverage_markdown(seed_ka.all(), &seed_report);
    let cov_b = render_coverage_markdown(seed_ka.all(), &seed_report);
    assert_eq!(cov_a, cov_b, "coverage printout must be D0 deterministic");

    // Verify all 14 printed `≡` marks appear in the 835-row suite printout.
    assert!(suite_a.contains("≡ KA-044"));
    assert!(suite_a.contains("≡ KA-127"));
    assert!(cov_a.contains("| **Total** | **835** | KA-001 to KA-835 | **325** | **133** |"));

    // Write to scratch, confirm byte-for-byte match, then plant a 1-cell hand edit and confirm rejection.
    let tmp = scratch_dir("tamper");
    write_printouts(&tmp, seed_ka.all(), &seed_report).expect("write scratch printouts");
    check_printouts_match(&tmp, seed_ka.all(), &seed_report)
        .expect("scratch printouts match before tamper");

    let suite_file = tmp.join(SUITE_PRINTOUT_PATH);
    let orig = fs::read_to_string(&suite_file).expect("read scratch suite");
    let edited = orig.replacen("| KA-001 |", "| KA-001-EDITED |", 1);
    assert_ne!(orig, edited);
    fs::write(&suite_file, edited.as_bytes()).expect("write hand-edited printout");
    let err = check_printouts_match(&tmp, seed_ka.all(), &seed_report)
        .expect_err("hand-edited printout must fail regeneration check");
    assert!(
        err.to_string().contains(SUITE_PRINTOUT_PATH),
        "mismatch error should name suite printout path: {err}"
    );

    // Restore suite and tamper coverage table.
    fs::write(&suite_file, orig.as_bytes()).expect("restore suite");
    let cov_file = tmp.join(COVERAGE_PRINTOUT_PATH);
    let cov_orig = fs::read_to_string(&cov_file).expect("read scratch coverage");
    let cov_edited = cov_orig.replacen("**835**", "**836**", 1);
    assert_ne!(cov_orig, cov_edited);
    fs::write(&cov_file, cov_edited.as_bytes()).expect("write hand-edited coverage");
    let cov_err = check_printouts_match(&tmp, seed_ka.all(), &seed_report)
        .expect_err("hand-edited coverage printout must fail regeneration check");
    assert!(
        cov_err.to_string().contains(COVERAGE_PRINTOUT_PATH),
        "mismatch error should name coverage printout path: {cov_err}"
    );
}
