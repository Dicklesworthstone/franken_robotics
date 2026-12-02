#![deny(unsafe_code)]

//! Tests for `xtask::generate::ev_matrix` (`NAB-17`, Appendix C.1, `check-generated` row `"ev-matrix"`).
//!
//! Never deletes files or directories (COMMON.md 9b).

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use frob_core::registry::ev_matrix;
use xtask::check_generated::run_check;
use xtask::generate::ev_matrix::{
    EV_MATRIX_MARKER, EV_MATRIX_MD_REL, EV_MATRIX_TOML_REL, render_markdown,
};
use xtask::generate::{BUILTIN_GENERATORS, GeneratorRow, RULE_DIFFERS};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates")
        .parent()
        .expect("workspace root")
        .to_path_buf()
}

fn fresh_dir(tag: &str) -> PathBuf {
    static CTR: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "frob_xtask_ev_matrix_{tag}_{}_{}",
        std::process::id(),
        CTR.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&dir).expect("mkdir scratch");
    dir
}

fn ev_matrix_row() -> &'static GeneratorRow {
    BUILTIN_GENERATORS
        .iter()
        .find(|r| r.name == "ev-matrix")
        .expect("BUILTIN_GENERATORS must contain row `ev-matrix`")
}

#[test]
fn live_ev_matrix_doc_is_current() {
    let rows = std::slice::from_ref(ev_matrix_row());
    let outcome = run_check(&repo_root(), rows, false).expect("check live ev-matrix");
    assert!(
        outcome.findings.is_empty(),
        "live docs/decisions/ev-matrix.md must be current under check-generated, got: {:?}",
        outcome.findings
    );
}

#[test]
fn populated_ev_matrix_renders_deterministically_and_catches_drift() {
    let dir = fresh_dir("populated");
    fs::create_dir_all(dir.join("registries")).expect("mkdir registries");
    fs::create_dir_all(dir.join("docs/decisions")).expect("mkdir docs/decisions");

    let sample_toml = r#"schema = "frob.evmatrix/1"

[[family]]
id = "EV-S01"
table = "solid"
family = "Inertia on the positive-definite cone"
where = ["C-03", "§11.5"]
impact = 4
confidence = 5
effort = 1
score = "20.0"
decision = "adopted"
tiers = ["S"]
decision_text = "Adopted [S]"

[[family]]
id = "EV-F26"
table = "frontier-moonshot"
family = "Derived kernels with dimension typing"
where = ["C-14", "§21.6"]
impact = 4
confidence = 3
effort = 4
score = "3.0"
decision = "adopted"
tiers = ["F"]
decision_text = "Adopted [F]; KILL-KIR"
kill_gates = ["KILL-KIR"]

[[family]]
id = "EV-P01"
table = "parked"
family = "Bandit allocation for the ladder"
where = ["DC-02", "§28.19.4"]
impact = 3
confidence = 3
effort = 3
score = "3.0"
decision = "rejected"
tiers = []
decision_text = "Rejected: regret is the wrong objective"
killed_idea = ["KI-45"]
reason = "regret is the wrong objective"

[[moonshot_queue]]
id = "MQ-01"
order = 1
item = "Fused per-world step kernel"
where = ["§21.18"]
pilot = "Fuse kinematics, dynamics terms and one Newton iteration"
kill_gate = "KILL-MEGA"
fallback = "the staged step plan"
milestone = "M2"
milestone_note = "After the M2 profile"
family = []
state = "queued"
"#;

    let parsed = ev_matrix::parse_str(sample_toml, "sample.toml").expect("parse sample");
    let md_a = render_markdown(&parsed);
    let md_b = render_markdown(&parsed);
    assert_eq!(md_a, md_b, "D0 determinism violated");
    assert!(md_a.starts_with(EV_MATRIX_MARKER));
    assert!(md_a.contains("EV-S01"));
    assert!(md_a.contains("EV-F26"));
    assert!(md_a.contains("EV-P01"));
    assert!(md_a.contains("MQ-01"));
    assert!(md_a.contains("KILL-MEGA; the staged step plan"));

    fs::write(dir.join(EV_MATRIX_TOML_REL), sample_toml).expect("write toml");
    fs::write(dir.join(EV_MATRIX_MD_REL), &md_a).expect("write md");

    let rows = std::slice::from_ref(ev_matrix_row());
    let ok = run_check(&dir, rows, false).expect("check clean");
    assert!(
        ok.findings.is_empty(),
        "expected clean, got {:?}",
        ok.findings
    );

    // Hand-edit drift must be caught with gen.differs, and --write must restore exact bytes.
    let drifted = format!("{md_a}\n<!-- stray hand edit -->\n");
    fs::write(dir.join(EV_MATRIX_MD_REL), &drifted).expect("write drift");
    let bad = run_check(&dir, rows, false).expect("check drift");
    assert!(
        bad.findings.iter().any(|f| f.rule == RULE_DIFFERS),
        "expected gen.differs on hand-edited ev-matrix.md, got {:?}",
        bad.findings
    );

    let written = run_check(&dir, rows, true).expect("rewrite");
    assert!(written.findings.is_empty());
    let restored = fs::read_to_string(dir.join(EV_MATRIX_MD_REL)).expect("read restored");
    assert_eq!(restored, md_a);
}

#[test]
fn empty_minimal_scratch_repo_skips_ev_matrix_gracefully() {
    let dir = fresh_dir("empty_scratch");
    let rows = std::slice::from_ref(ev_matrix_row());
    let ok = run_check(&dir, rows, false).expect("check empty scratch");
    assert!(ok.findings.is_empty());
}
