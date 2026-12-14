#![deny(unsafe_code)]
#![allow(clippy::print_stdout, clippy::print_stderr)]

//! Gauntlet G0 doctrine tests (`N10a-01`, D-2 construction register, contract
//! template, four obligations, grace rule, reading rules, cross-registry checks,
//! exit-review template, and hash-named G0 receipt).
//!
//! Run as: `cargo test -p frob-conformance --test g0_doctrine -- d2 --nocapture`
//! Honors `FROB_LINT_ROOT=<dir>` for scratch-tree defect planting and
//! `FROB_MILESTONE=M<n>` for milestone evaluation (`N10a-01` §7, `NAB-02`).
//! Never deletes files or directories (COMMON.md 9b).

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use frob_conformance::constructions::{
    CANONICAL_CONSTRUCTIONS, CONSTRUCTIONS_PATH, CONTRACT_TEMPLATE_PATH, CheckOptions,
    ConstructionStatus, D2Context, D2Finding, D2Reason, EXIT_TEMPLATE_PATH, check_register,
    check_tree, lint_root, load_constructions, parse_constructions_bytes,
    validate_contract_reading_rules, validate_contract_shape, validate_exit_template,
    validate_register_identity, write_d2_receipt,
};
use frob_conformance::gates_v0::{GATES_PATH, GateRegistry};
use frob_conformance::tiers::{Tier, read_and_verify_receipt};
use frob_core::testkit::registry::{self, Controls, KnownAnswers};

// Compile-time `use <rust_type> as _;` checks generated from the committed
// `crates/frob-conformance/registry/constructions.toml` by `build.rs` (`N10a-01` §7 step 2).
include!(concat!(env!("OUT_DIR"), "/d2_rust_type_checks.rs"));

#[test]
fn d2_generated_imports_cover_active_rows() {
    // Keep the negative control separate from the live count, including at M0.
    assert_eq!(D2_NC_0449_TYPES, &["frob_core::id::Blake3"]);
    let reg = load_constructions(&real_workspace_root()).expect("committed register");
    let expected: Vec<_> = reg
        .rows
        .iter()
        .filter(|row| row.status == ConstructionStatus::Active)
        .map(|row| row.rust_type.trim())
        .filter(|path| !path.is_empty())
        .collect();
    assert_eq!(
        D2_CHECKED_TYPES,
        expected.as_slice(),
        "each populated active row needs a compiled D-2 import"
    );
}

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
        .join("frob-doctrine-d2")
        .join(format!("g0_doctrine-{label}-{nanos}-{seq}"));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn real_workspace_root() -> PathBuf {
    registry::root().expect("locate workspace root via franken-stack.lock")
}

fn has_reason(findings: &[D2Finding], reason: D2Reason) -> bool {
    findings.iter().any(|f| f.reason == reason)
}

fn sample_gates(milestone: &str) -> GateRegistry {
    let raw = format!(
        r#"# synthetic
schema = "frob.gates/1"

[[gate]]
id = "GATE-GAUNT-01"
claim = "known-answer"
claim_id = "INV-GAUNT-02"
section = "38.15"
threshold = "every pass gate has a caught negative control"
milestone = "{milestone}"
tier = ["G0:host"]
controls = ["NC-0001"]

[[gate.part]]
milestone = "{milestone}"
status = "not-run"
measured = ""
evidence = []
recorded = {{ date = "", session = "", implemented_by = "" }}
"#
    );
    GateRegistry::parse_str(&raw, GATES_PATH).expect("parse synthetic gates")
}

fn sample_controls(state: &str, caught: bool) -> Controls {
    let last_seen = if caught {
        "last_seen = { caught = true, session = \"sess-2026-12-13\", date = \"2026-12-13\" }\n"
    } else {
        "last_seen = { caught = false, session = \"sess-2026-12-13\", date = \"2026-12-13\" }\n"
    };
    let raw = format!(
        "# synthetic\n\
         schema = \"frob.gauntlet.controls/1\"\n\n\
         [[control]]\n\
         id = \"NC-0001\"\n\
         seed = \"GATE-GAUNT-01\"\n\
         gate = [\"GATE-GAUNT-01\"]\n\
         kind = \"planted-input\"\n\
         target = \"frob-conformance::constructions::check_register\"\n\
         defect = \"synthetic defect\"\n\
         expect = \"fails with expected reason\"\n\
         {last_seen}\
         fixture = \"fixtures/gauntlet/v0_empty_controls.toml\"\n\
         due = \"M0\"\n\
         state = \"{state}\"\n"
    );
    Controls::parse_str(&raw, "controls.toml").expect("parse synthetic controls")
}

fn sample_verbs() -> BTreeSet<String> {
    ["doctor", "capabilities", "analyze.mobility"]
        .into_iter()
        .map(str::to_owned)
        .collect()
}

fn synthetic_valid_row_toml(
    rust_type: &str,
    verb: &str,
    test_path: &str,
    control: &str,
    payoff_gate: &str,
    payoff_measured: &str,
    payoff_by: &str,
) -> String {
    format!(
        r#"# synthetic
schema = "frob.constructions/1"

[[construction]]
id = "C-01"
title = "Configuration is a Lie group, and joints are subgroups"
tier = ["S", "F"]
chapters = ["13", "14"]
crates = ["frob-lie", "frob-model"]
contract = "docs/math/TEMPLATE.md"
status = "active"
rust_type = "{rust_type}"
verb = "{verb}"
failing_test = {{ test = "{test_path}", control = "{control}" }}
payoff = {{ gate = "{payoff_gate}", measured = "{payoff_measured}", by = "{payoff_by}" }}
statements = ["C-00.S1"]
known_answers = []
cards = []
gates = ["GATE-GAUNT-01"]
pilot = []
generic_comparator = "rank of constraint Jacobian"
retired_when = ""
"#
    )
}

fn valid_contract_md() -> String {
    let root = real_workspace_root();
    fs::read_to_string(root.join(CONTRACT_TEMPLATE_PATH)).expect("read docs/math/TEMPLATE.md")
}

fn write_minimal_known_answers(section: &str) -> KnownAnswers {
    let raw = format!(
        r#"# synthetic
schema = "frob.gauntlet.known-answers/1"

[[ka]]
id = "KA-037"
section = "{section}"
owner = ""
fixture = "synthetic-c01"
same_as = ""
case = "synthetic C-01 mobility case"
truth = {{ kind = "text", value = "1" }}
tolerance = {{ kind = "exact" }}
tier = "G0"
sites = ["host"]
control = {{ text = "synthetic control", nc = ["NC-0001"] }}
derivation = "docs/derivations/example.md"
label = "DESIGN arithmetic"
due = "M1"
printed = ""
slug = ""
"#
    );
    KnownAnswers::parse_str(&raw, "known_answers.toml").expect("parse synthetic known_answers")
}

// ============================================================================
// 1. Committed register identity (`d2_register_identity`)
// ============================================================================

#[test]
fn d2_register_identity() {
    let root = real_workspace_root();
    let reg = load_constructions(&root).expect("load committed constructions.toml");
    assert_eq!(reg.rows.len(), 40, "expected exactly 40 rows C-01..C-40");
    for (idx, (row, expected)) in reg
        .rows
        .iter()
        .zip(CANONICAL_CONSTRUCTIONS.iter())
        .enumerate()
    {
        assert_eq!(row.id, expected.id, "row {idx} id mismatch");
        assert_eq!(row.title, expected.title, "row {} title mismatch", row.id);
    }
    let identity_findings = validate_register_identity(&reg);
    assert!(
        identity_findings.is_empty(),
        "committed register identity check failed: {identity_findings:?}"
    );

    // Planted defect: renumber C-40 to C-41 -> must fail with UnexpectedConstruction + MissingConstruction.
    let raw = fs::read_to_string(root.join(CONSTRUCTIONS_PATH)).expect("read constructions.toml");
    let renumbered = raw.replacen("id = \"C-40\"", "id = \"C-41\"", 1);
    let bad_reg =
        parse_constructions_bytes(renumbered.as_bytes(), CONSTRUCTIONS_PATH).expect("parse C-41");
    let bad_findings = validate_register_identity(&bad_reg);
    assert!(
        has_reason(&bad_findings, D2Reason::UnexpectedConstruction),
        "expected UnexpectedConstruction for C-41, got {bad_findings:?}"
    );
    assert!(
        has_reason(&bad_findings, D2Reason::MissingConstruction),
        "expected MissingConstruction for missing C-40, got {bad_findings:?}"
    );

    // Planted defect: unknown field in row -> strict TOML loader must refuse.
    let with_unknown = format!("{raw}\nextra_ornamental_field = \"nope\"\n");
    let err = parse_constructions_bytes(with_unknown.as_bytes(), CONSTRUCTIONS_PATH)
        .expect_err("unknown field must be rejected");
    assert!(
        err.to_string().contains("extra_ornamental_field") || err.to_string().contains("unknown"),
        "unexpected error: {err}"
    );
}

// ============================================================================
// 2. Four obligations of D-2 (`d2_four_obligations`)
// ============================================================================

#[test]
fn d2_source_paths_respect_modules_and_attributes() {
    use frob_core::testkit::l6_l7::{SourceItem, declares_item};

    let dir = scratch_dir("source-paths");
    let lib = dir.join("lib.rs");
    fs::write(
        &lib,
        r##"
#![deny(unsafe_code)]
// pub struct Comment;
const TEXT: &str = r#"#[test] fn string() {}"#;
mod hidden { pub struct Internal; }
pub use hidden::{Internal as Visible};
#[cfg(test)] pub struct TestOnly;
pub mod algebra;
#[cfg(test)]
mod tests {
    /* #[test] fn commented() {} */
    #[test] #[ignore] fn skipped() {}
    fn helper() { #[test] fn local() {} }
    #[test]
    #[should_panic]
    fn rejects
        () { panic!() }
}
"##,
    )
    .expect("source root");
    fs::write(
        dir.join("algebra.rs"),
        "pub(crate) struct Hidden; pub struct Law;",
    )
    .expect("module");
    let public = |path: &[&str]| declares_item(&lib, path, SourceItem::Public);
    assert!(public(&["Visible"]));
    assert!(public(&["algebra", "Law"]));
    assert!(!public(&["algebra", "Hidden"]));
    assert!(!public(&["hidden", "Internal"]));
    for name in ["Internal", "Comment", "Law", "Vis", "TestOnly"] {
        assert!(!public(&[name]), "{name}");
    }
    assert!(declares_item(&lib, &["tests", "rejects"], SourceItem::Test));
    for name in ["commented", "skipped", "helper", "local", "reject"] {
        assert!(
            !declares_item(&lib, &["tests", name], SourceItem::Test),
            "{name}"
        );
    }
    for name in ["string", "rejects"] {
        assert!(!declares_item(&lib, &[name], SourceItem::Test), "{name}");
    }
}

#[test]
fn d2_four_obligations() {
    let root = real_workspace_root();
    let gates = sample_gates("M0");
    let controls_ok = sample_controls("runnable", true);
    let ka = KnownAnswers::default();
    let verbs = sample_verbs();
    let ctx_ok = D2Context {
        gates: &gates,
        controls: &controls_ok,
        known_answers: &ka,
        verbs: &verbs,
        theorems: None,
    };
    let opts = CheckOptions::synthetic(0);

    // Fully populated synthetic active row passes.
    let good_toml = synthetic_valid_row_toml(
        "frob_core::id::Blake3",
        "doctor",
        "frob-conformance::g0_doctrine::d2_register_identity",
        "NC-0001",
        "GATE-GAUNT-01",
        "1/1 pass",
        "M0",
    );
    let good_reg = parse_constructions_bytes(good_toml.as_bytes(), "synthetic.toml")
        .expect("parse good synthetic register");
    let rep_ok = check_register(&root, &good_reg, &ctx_ok, &opts);
    assert!(
        rep_ok.is_ok(),
        "valid populated row must pass, got:\n{}",
        rep_ok.format_summary()
    );
    assert_eq!(rep_ok.active_discharged, 1);

    // Check the same names with rustc and with the scratch-tree walker. These
    // include a pilot, a dependency re-export and both Rust module layouts.
    #[allow(unused_imports)]
    use {
        docking_exact::Rat as _, frob_kir::ir::Program as _, frob_lie::So3 as _,
        frob_scene::brick::BrickRecord as _,
    };
    for path in [
        "docking_exact::Rat",
        "frob_kir::ir::Program",
        "frob_lie::So3",
        "frob_scene::brick::BrickRecord",
    ] {
        let mut alternate = good_reg.clone();
        alternate.rows[0].rust_type = path.to_owned();
        let report = check_register(&root, &alternate, &ctx_ok, &opts);
        assert!(report.is_ok(), "{path}: {:?}", report.findings);
        assert_eq!(report.active_discharged, 1);
    }

    for path in [
        "frob_core::absent::Blake3",
        "frob_core::id::Blake",
        "frob_core::Blake3",
    ] {
        let mut wrong = good_reg.clone();
        wrong.rows[0].rust_type = path.to_owned();
        let report = check_register(&root, &wrong, &ctx_ok, &opts);
        assert_eq!(report.active_discharged, 0, "{path}");
        assert_eq!(report.findings.len(), 1, "{path}: {:?}", report.findings);
        assert_eq!(
            report.findings[0].reason,
            D2Reason::UnresolvedRustType,
            "{path}"
        );
    }
    for path in [
        "frob-conformance::absent::d2_register_identity",
        "frob-conformance::g0_doctrine::scratch_dir",
        "frob-conformance::g0_doctrine::real_workspace_root",
        "frob-conformance::g0_doctrine::other::d2_register_identity",
    ] {
        let mut wrong = good_reg.clone();
        wrong.rows[0].failing_test.test = path.to_owned();
        let report = check_register(&root, &wrong, &ctx_ok, &opts);
        assert_eq!(report.active_discharged, 0, "{path}");
        assert_eq!(report.findings.len(), 1, "{path}: {:?}", report.findings);
        assert_eq!(
            report.findings[0].reason,
            D2Reason::UnresolvedFailingTest,
            "{path}"
        );
    }

    // Variant 1: blank rust_type -> fails naming rust_type.
    let no_type = synthetic_valid_row_toml(
        "",
        "doctor",
        "frob-conformance::g0_doctrine::d2_register_identity",
        "NC-0001",
        "GATE-GAUNT-01",
        "1/1 pass",
        "M0",
    );
    let rep_no_type = check_register(
        &root,
        &parse_constructions_bytes(no_type.as_bytes(), "s.toml").expect("parse"),
        &ctx_ok,
        &opts,
    );
    assert!(
        has_reason(&rep_no_type.findings, D2Reason::MissingRustType),
        "expected MissingRustType, got {:?}",
        rep_no_type.findings
    );

    // Variant 2: blank verb -> fails naming verb (negative control a).
    let no_verb = synthetic_valid_row_toml(
        "frob_core::id::Blake3",
        "",
        "frob-conformance::g0_doctrine::d2_register_identity",
        "NC-0001",
        "GATE-GAUNT-01",
        "1/1 pass",
        "M0",
    );
    let rep_no_verb = check_register(
        &root,
        &parse_constructions_bytes(no_verb.as_bytes(), "s.toml").expect("parse"),
        &ctx_ok,
        &opts,
    );
    assert!(
        has_reason(&rep_no_verb.findings, D2Reason::MissingVerb),
        "expected MissingVerb, got {:?}",
        rep_no_verb.findings
    );

    // Variant 3: blank failing_test -> fails naming failing_test.test and failing_test.control.
    let no_test = synthetic_valid_row_toml(
        "frob_core::id::Blake3",
        "doctor",
        "",
        "",
        "GATE-GAUNT-01",
        "1/1 pass",
        "M0",
    );
    let rep_no_test = check_register(
        &root,
        &parse_constructions_bytes(no_test.as_bytes(), "s.toml").expect("parse"),
        &ctx_ok,
        &opts,
    );
    assert!(
        has_reason(&rep_no_test.findings, D2Reason::MissingFailingTest),
        "expected MissingFailingTest, got {:?}",
        rep_no_test.findings
    );
    assert!(
        has_reason(&rep_no_test.findings, D2Reason::MissingControl),
        "expected MissingControl, got {:?}",
        rep_no_test.findings
    );

    // Variant 4: blank payoff -> fails naming payoff.
    let no_payoff = synthetic_valid_row_toml(
        "frob_core::id::Blake3",
        "doctor",
        "frob-conformance::g0_doctrine::d2_register_identity",
        "NC-0001",
        "",
        "",
        "",
    );
    let rep_no_payoff = check_register(
        &root,
        &parse_constructions_bytes(no_payoff.as_bytes(), "s.toml").expect("parse"),
        &ctx_ok,
        &opts,
    );
    assert!(
        has_reason(&rep_no_payoff.findings, D2Reason::MissingPayoff),
        "expected MissingPayoff, got {:?}",
        rep_no_payoff.findings
    );

    // Negative control (b): uncaught control fails with UncaughtControl.
    let controls_uncaught = sample_controls("runnable", false);
    let ctx_uncaught = D2Context {
        gates: &gates,
        controls: &controls_uncaught,
        known_answers: &ka,
        verbs: &verbs,
        theorems: None,
    };
    let rep_uncaught = check_register(&root, &good_reg, &ctx_uncaught, &opts);
    assert!(
        has_reason(&rep_uncaught.findings, D2Reason::UncaughtControl),
        "expected UncaughtControl, got {:?}",
        rep_uncaught.findings
    );

    // Obligation-state control does NOT discharge D-2.
    let controls_obl = sample_controls("obligation", true);
    let ctx_obl = D2Context {
        gates: &gates,
        controls: &controls_obl,
        known_answers: &ka,
        verbs: &verbs,
        theorems: None,
    };
    let rep_obl = check_register(&root, &good_reg, &ctx_obl, &opts);
    assert!(
        has_reason(&rep_obl.findings, D2Reason::ControlNotRunnable),
        "expected ControlNotRunnable, got {:?}",
        rep_obl.findings
    );

    // Past `payoff.by` milestone with empty `payoff.measured` -> fails PayoffOverdue.
    let overdue_toml = synthetic_valid_row_toml(
        "frob_core::id::Blake3",
        "doctor",
        "frob-conformance::g0_doctrine::d2_register_identity",
        "NC-0001",
        "GATE-GAUNT-01",
        "",
        "M0",
    );
    let overdue_reg =
        parse_constructions_bytes(overdue_toml.as_bytes(), "overdue.toml").expect("parse overdue");
    let rep_overdue = check_register(&root, &overdue_reg, &ctx_ok, &CheckOptions::synthetic(1));
    assert!(
        has_reason(&rep_overdue.findings, D2Reason::PayoffOverdue),
        "expected PayoffOverdue when M0 passed with empty payoff.measured, got {:?}",
        rep_overdue.findings
    );
}

// ============================================================================
// 3. Grace rule (`d2_grace_rule`)
// ============================================================================

#[test]
fn d2_grace_rule() {
    let root = real_workspace_root();
    let gates = sample_gates("M2");
    let controls = sample_controls("runnable", true);
    let ka = KnownAnswers::default();
    let verbs = sample_verbs();
    let ctx = D2Context {
        gates: &gates,
        controls: &controls,
        known_answers: &ka,
        verbs: &verbs,
        theorems: None,
    };

    // Row with payoff.by = "M2" and empty verb (+ non-empty cards while theorems.toml absent).
    let raw = r#"# synthetic
schema = "frob.constructions/1"

[[construction]]
id = "C-01"
title = "Configuration is a Lie group, and joints are subgroups"
tier = ["S", "F"]
chapters = ["13", "14"]
crates = ["frob-lie", "frob-model"]
contract = "docs/math/TEMPLATE.md"
status = "active"
rust_type = "frob_core::id::Blake3"
verb = ""
failing_test = { test = "frob-conformance::g0_doctrine::d2_register_identity", control = "NC-0001" }
payoff = { gate = "GATE-GAUNT-01", measured = "", by = "M2" }
statements = ["C-00.S1"]
known_answers = []
cards = ["T-11"]
gates = ["GATE-GAUNT-01"]
pilot = []
generic_comparator = "rank of constraint Jacobian"
retired_when = ""
"#;
    let reg = parse_constructions_bytes(raw.as_bytes(), "grace.toml").expect("parse grace");

    // Evaluated at M1 (before M2) -> pending, no failure.
    let rep_m1 = check_register(&root, &reg, &ctx, &CheckOptions::synthetic(1));
    assert!(
        rep_m1.is_ok(),
        "before milestone M2, row should be pending without failing:\n{}",
        rep_m1.format_summary()
    );
    assert_eq!(rep_m1.pending.len(), 1);
    assert_eq!(rep_m1.pending[0].id, "C-01");
    assert!(rep_m1.pending[0].missing_fields.iter().any(|f| f == "verb"));

    // Evaluated at M2 -> fails on empty verb AND missing theorems.toml.
    let rep_m2 = check_register(&root, &reg, &ctx, &CheckOptions::synthetic(2));
    assert!(!rep_m2.is_ok(), "at milestone M2, missing verb must fail");
    assert!(
        has_reason(&rep_m2.findings, D2Reason::MissingVerb),
        "expected MissingVerb at M2, got {:?}",
        rep_m2.findings
    );
    assert!(
        has_reason(&rep_m2.findings, D2Reason::MissingTheoremsRegistry),
        "expected MissingTheoremsRegistry at M2, got {:?}",
        rep_m2.findings
    );
}

// ============================================================================
// 4. Contract template shape & statement classes (`d2_contract_shape`)
// ============================================================================

#[test]
fn d2_contract_shape() {
    let tpl = valid_contract_md();
    let (parsed, shape_findings) =
        validate_contract_shape(CONTRACT_TEMPLATE_PATH, &tpl, &["C-00.S1".to_owned()]);
    assert!(
        shape_findings.is_empty(),
        "docs/math/TEMPLATE.md must pass shape validation: {shape_findings:?}"
    );
    assert_eq!(parsed.sections.len(), 10);
    assert_eq!(parsed.statements.len(), 1);

    // Missing section 8 fails ContractSectionMissing.
    let missing_sec8 = tpl.replace("## 8. What it does not claim", "## Note");
    let (_, miss_findings) = validate_contract_shape("C-01", &missing_sec8, &[]);
    assert!(
        has_reason(&miss_findings, D2Reason::ContractSectionMissing),
        "missing section 8 must fail: {miss_findings:?}"
    );

    // Sections 7 and 8 swapped fails ContractSectionOrder.
    let idx7 = tpl.find("## 7. ").expect("section 7");
    let idx8 = tpl.find("## 8. ").expect("section 8");
    let idx9 = tpl.find("## 9. ").expect("section 9");
    let swapped = format!(
        "{}{}{}{}",
        &tpl[..idx7],
        &tpl[idx8..idx9],
        &tpl[idx7..idx8],
        &tpl[idx9..]
    );
    let (_, swap_findings) = validate_contract_shape("C-01", &swapped, &[]);
    assert!(
        has_reason(&swap_findings, D2Reason::ContractSectionOrder),
        "swapped sections 7 & 8 must fail: {swap_findings:?}"
    );

    // Statement class "Verified" fails ForbiddenVerifiedWord (negative control c).
    let root = real_workspace_root();
    let plant_c = fs::read_to_string(root.join("fixtures/gauntlet/d2_verified_proof_class.md"))
        .expect("read plant c fixture");
    let (_, plant_c_findings) = validate_contract_shape("C-01", &plant_c, &["C-01.S1".to_owned()]);
    assert!(
        has_reason(&plant_c_findings, D2Reason::ForbiddenVerifiedWord),
        "proof class `Verified` must fail: {plant_c_findings:?}"
    );

    // Statement class outside closed set ("Speculative") fails InvalidProofClass.
    let bad_class = tpl.replace("| Tested |", "| Speculative |");
    let (_, bad_class_findings) = validate_contract_shape("C-01", &bad_class, &[]);
    assert!(
        has_reason(&bad_class_findings, D2Reason::InvalidProofClass),
        "unknown proof class must fail: {bad_class_findings:?}"
    );
}

// ============================================================================
// 5. Four reading rules (`d2_reading_rules`)
// ============================================================================

#[test]
fn d2_reading_rules() {
    let root = real_workspace_root();
    let tpl = valid_contract_md();
    let clean_rules = validate_contract_reading_rules(CONTRACT_TEMPLATE_PATH, &tpl);
    assert!(
        clean_rules.is_empty(),
        "docs/math/TEMPLATE.md must satisfy reading rules 1-3: {clean_rules:?}"
    );

    // Rule 2: fixture number without exact/DESIGN/FACT tag fails.
    let untagged_fixture = tpl.replace(
        "- `KA-000` (`docs/derivations/example.md`): fixture parameter `a = 3/4` exact, reference output `y = 9/16` exact.",
        "- `KA-000` (`docs/derivations/example.md`): fixture parameter `a = 3/4`, reference output `y = 9/16`.",
    );
    let f_r2 = validate_contract_reading_rules("C-01", &untagged_fixture);
    assert!(
        has_reason(&f_r2, D2Reason::FixtureUntaggedNumber),
        "untagged fixture number must fail rule 2: {f_r2:?}"
    );

    // Rule 3 (negative control d): threshold without TARGET/FACT label fails.
    let plant_d = fs::read_to_string(root.join("fixtures/gauntlet/d2_unlabeled_threshold.md"))
        .expect("read plant d fixture");
    let f_r3 = validate_contract_reading_rules("C-01", &plant_d);
    assert!(
        has_reason(&f_r3, D2Reason::UnlabeledThreshold),
        "unlabeled threshold must fail rule 3: {f_r3:?}"
    );

    // Rule 1 (negative control e): foundation line missing pin fails.
    let plant_e = fs::read_to_string(root.join("fixtures/gauntlet/d2_foundation_missing_pin.md"))
        .expect("read plant e fixture");
    let f_r1_pin = validate_contract_reading_rules("C-01", &plant_e);
    assert!(
        has_reason(&f_r1_pin, D2Reason::FoundationMissingPin),
        "foundation line without pin must fail rule 1: {f_r1_pin:?}"
    );

    // Rule 1: foundation line missing date and admission also fails.
    let bad_found = tpl.replace(
        "- FACT: repo `frankensim`, path `crates/fs-math/src/lib.rs`, pin `483d09c682f2`, date `2026-11-21`, admission `INT-FSIM-01`.",
        "- FACT: repo `frankensim`, path `crates/fs-math/src/lib.rs`, pin `483d09c682f2`.",
    );
    let f_r1_date = validate_contract_reading_rules("C-01", &bad_found);
    assert!(
        has_reason(&f_r1_date, D2Reason::FoundationMissingDate),
        "expected FoundationMissingDate, got {f_r1_date:?}"
    );
    assert!(
        has_reason(&f_r1_date, D2Reason::FoundationMissingAdmission),
        "expected FoundationMissingAdmission, got {f_r1_date:?}"
    );

    // Rule 4: gate named in row and absent from gates.toml fails.
    let gates = sample_gates("M0");
    let controls = sample_controls("runnable", true);
    let ka = KnownAnswers::default();
    let verbs = sample_verbs();
    let ctx = D2Context {
        gates: &gates,
        controls: &controls,
        known_answers: &ka,
        verbs: &verbs,
        theorems: None,
    };
    let bad_gate_toml = synthetic_valid_row_toml(
        "frob_core::id::Blake3",
        "doctor",
        "frob-conformance::g0_doctrine::d2_register_identity",
        "NC-0001",
        "GATE-DOES-NOT-EXIST-99",
        "ok",
        "M0",
    );
    let bad_gate_reg =
        parse_constructions_bytes(bad_gate_toml.as_bytes(), "bad_gate.toml").expect("parse");
    let rep_r4 = check_register(&root, &bad_gate_reg, &ctx, &CheckOptions::synthetic(0));
    assert!(
        has_reason(&rep_r4.findings, D2Reason::UnknownGate),
        "unknown gate must fail rule 4: {:?}",
        rep_r4.findings
    );
}

// ============================================================================
// 6. Cross-registry check (`d2_cross_registry`)
// ============================================================================

#[test]
fn d2_cross_registry() {
    let root = real_workspace_root();
    let gates = sample_gates("M0");
    let controls = sample_controls("runnable", true);
    let verbs = sample_verbs();
    let opts = CheckOptions::synthetic(0);

    let row_with_ka = r#"# synthetic
schema = "frob.constructions/1"

[[construction]]
id = "C-01"
title = "Configuration is a Lie group, and joints are subgroups"
tier = ["S", "F"]
chapters = ["13", "14"]
crates = ["frob-lie", "frob-model"]
contract = "docs/math/TEMPLATE.md"
status = "active"
rust_type = "frob_core::id::Blake3"
verb = "doctor"
failing_test = { test = "frob-conformance::g0_doctrine::d2_register_identity", control = "NC-0001" }
payoff = { gate = "GATE-GAUNT-01", measured = "ok", by = "M0" }
statements = ["C-00.S1"]
known_answers = ["KA-037"]
cards = []
gates = ["GATE-GAUNT-01"]
pilot = []
generic_comparator = "rank of constraint Jacobian"
retired_when = ""
"#;
    let reg = parse_constructions_bytes(row_with_ka.as_bytes(), "ka.toml").expect("parse");

    // Matching section "§10 C-01" passes.
    let ka_good = write_minimal_known_answers("§10 C-01");
    let ctx_good = D2Context {
        gates: &gates,
        controls: &controls,
        known_answers: &ka_good,
        verbs: &verbs,
        theorems: None,
    };
    let rep_good = check_register(&root, &reg, &ctx_good, &opts);
    assert_eq!(rep_good.active_discharged, 1);
    assert!(
        rep_good.is_ok(),
        "KA naming C-01 in section must pass:\n{}",
        rep_good.format_summary()
    );

    // Wrong construction "§10 C-02" fails KnownAnswerWrongConstruction.
    let ka_wrong = write_minimal_known_answers("§10 C-02");
    let ctx_wrong = D2Context {
        gates: &gates,
        controls: &controls,
        known_answers: &ka_wrong,
        verbs: &verbs,
        theorems: None,
    };
    let rep_wrong = check_register(&root, &reg, &ctx_wrong, &opts);
    assert_eq!(rep_wrong.active_discharged, 0);
    assert!(
        has_reason(&rep_wrong.findings, D2Reason::KnownAnswerWrongConstruction),
        "KA listed under wrong construction must fail: {:?}",
        rep_wrong.findings
    );

    // Absent KA fails UnknownKnownAnswer.
    let ka_empty = KnownAnswers::default();
    let ctx_empty = D2Context {
        gates: &gates,
        controls: &controls,
        known_answers: &ka_empty,
        verbs: &verbs,
        theorems: None,
    };
    let rep_missing = check_register(&root, &reg, &ctx_empty, &opts);
    assert_eq!(rep_missing.active_discharged, 0);
    assert!(
        has_reason(&rep_missing.findings, D2Reason::UnknownKnownAnswer),
        "absent KA must fail: {:?}",
        rep_missing.findings
    );
}

// ============================================================================
// 7. Committed tree (or FROB_LINT_ROOT), exit template, and G0 receipt
// ============================================================================

#[test]
fn d2_committed_register_and_receipt() {
    let t0 = Instant::now();
    let root = lint_root();
    let opts = CheckOptions::for_tree(&root);
    let report = check_tree(&root, &opts)
        .unwrap_or_else(|e| panic!("D-2 tree load failed under `{}`: {e}", root.display()));

    print!("{}", report.format_summary());

    let receipts_dir = env::var_os("FROB_GAUNTLET_RECEIPTS_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| scratch_dir("receipts"));
    let session = env::var("FROB_SESSION_ID")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "g0-doctrine-d2".to_owned());
    let wall_ms = u64::try_from(t0.elapsed().as_millis()).unwrap_or(u64::MAX);

    let (receipt, receipt_path, receipt_hash) =
        write_d2_receipt(&root, &receipts_dir, &report, wall_ms, &session)
            .expect("write G0 doctrine receipt");
    let (verified, verified_hash) =
        read_and_verify_receipt(&receipt_path).expect("read back written G0 doctrine receipt");
    assert_eq!(verified, receipt);
    assert_eq!(verified_hash, receipt_hash);
    assert_eq!(verified.tier, Tier::G0Laws);
    assert!(!verified.commit.is_empty(), "receipt must name commit");
    assert_eq!(
        verified.entries[0]
            .measured
            .as_ref()
            .expect("register hash measurement")
            .value,
        report.register_blake3,
        "receipt must record constructions.toml content hash"
    );

    println!("receipt: {}", receipt_path.display());

    // Exit-review template independently verified as well.
    let exit_findings = validate_exit_template(&root);
    assert!(
        exit_findings.is_empty(),
        "exit-review template `{EXIT_TEMPLATE_PATH}` check failed: {exit_findings:?}"
    );

    assert!(
        report.is_ok(),
        "D-2 doctrine check failed on `{}`:\n{}",
        root.display(),
        report.format_summary()
    );
}
