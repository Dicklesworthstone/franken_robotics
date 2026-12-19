#![deny(unsafe_code)]
#![allow(clippy::print_stdout, clippy::print_stderr)]

//! Gauntlet G0 doctrine tests:
//! - D-2 construction register, contract template, four obligations, grace rule,
//!   reading rules, cross-registry checks, exit-review template, and receipt (`N10a-01`).
//! - D-6 Moonshot cap of four, single-file queue, record completeness, activation-needs-pilot,
//!   and critical-path isolation (`N10a-02`).
//! - D-10 pilot register completeness, ceiling-before-timing, `thesis::general_bound`
//!   known answers & limits, and non-nested work-set composition (`N10a-02`).
//! - D-17 generic comparator presence, equal-resource competing arms, and tie-ships-generic (`N10a-02`).
//!
//! Run as:
//! - `cargo test -p frob-conformance --test g0_doctrine -- d2 --nocapture`
//! - `cargo test -p frob-conformance --test g0_doctrine -- d6 d10 d17 --nocapture`
//!
//! Honors `FROB_LINT_ROOT=<dir>` for scratch-tree defect planting and
//! `FROB_MILESTONE=M<n>` for milestone evaluation (`N10a-01` §7, `N10a-02`, `NAB-02`).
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

// ============================================================================
// 8. Doctrine D-6, D-10, D-17 checks (`N10a-02`)
// ============================================================================

mod doctrine_funding_tests {
    use super::*;
    use std::collections::BTreeMap;

    use frob_conformance::doctrine::d6::{
        BEAD_GRAPH_ENV, BEAD_GRAPH_REL, CriticalPathOutcome, MAX_MOONSHOT_CAP, check_critical_path,
        check_critical_path_jsonl, check_moonshot_queue, check_queue_pilot_agreement,
        check_queue_record, is_plan_time_queue_shape, load_ev_matrix_with_bytes, moonshot_cap,
    };
    use frob_conformance::doctrine::d10::{
        D10Options, SpeedComparison, SpeedFactor, check_ceiling_before_timing,
        check_construction_pilots, check_factor_work_sets, check_funded_work_packages,
        check_pilot_records, check_speed_comparison, compute_d10_ceiling, parse_pilots_bytes,
    };
    use frob_conformance::doctrine::d17::{
        D17Options, ExperimentArm, ExperimentOutcome, MethodExperiment,
        check_construction_comparators, check_method_experiment,
    };
    use frob_conformance::doctrine::{
        DoctrineFinding, DoctrineReason, check_funding_tree, write_doctrine_funding_receipt,
    };
    use frob_conformance::pilots::schema::PilotRegister;
    use frob_conformance::thesis::{
        Speedup, format_decimal_rounded, general_bound, q_int, q_ratio,
    };
    use frob_core::registry::ev_matrix::{
        EV_MATRIX_REL, MOONSHOT_QUEUE_LEN, MoonshotQueueItem, QueueState,
    };

    fn has_doctrine_reason(findings: &[DoctrineFinding], reason: DoctrineReason) -> bool {
        findings.iter().any(|f| f.reason == reason)
    }

    fn synthetic_queue_item(id: &str, order: u32, state: QueueState) -> MoonshotQueueItem {
        // synthetic fixture
        MoonshotQueueItem {
            id: id.to_owned(),
            order,
            item: format!("synthetic moonshot item {id}"),
            where_refs: vec!["§22.1".to_owned()],
            pilot: format!("synthetic pilot description for {id}"),
            pilot_gate: "GATE-SYNTH-01".to_owned(),
            kill_gate: "KILL-SYNTH-01".to_owned(),
            fallback: "solid fallback".to_owned(),
            milestone: "M6".to_owned(),
            milestone_note: "M6".to_owned(),
            register_milestone: "M6".to_owned(),
            waits_for: Vec::new(),
            frontier_part_first: false,
            family: vec!["EV-F01".to_owned()],
            state,
            feature_flag: format!("synth-flag-{}", id.to_ascii_lowercase()),
            epic: "BD-426".to_owned(),
            pilot_id: if state == QueueState::Active {
                format!("PILOT-SYNTH-{order:02}")
            } else {
                String::new()
            },
            falsifier: "gain below 1.2x".to_owned(),
            expiry_gate: "GATE-SYNTH-01".to_owned(),
            activated_at: if state == QueueState::Active {
                "2026-12-14".to_owned()
            } else {
                String::new()
            },
            adr: "docs/adr/ADR-SYNTH.md".to_owned(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn synthetic_pilot_toml(
        id: &str,
        tier: &str,
        status: &str,
        protocol_frozen: &str,
        protocol_seq: &str,
        ceiling_val: &str,
        kill_gate: &str,
        tool_pin: &str,
        falsifier: &str,
        result_block: &str,
    ) -> String {
        let req_by = if tier == "S" {
            "required_by = \"§38.5\"\n"
        } else {
            ""
        };
        format!(
            r#"# synthetic
[[pilot]]
id = "{id}"
mechanism = "synthetic mechanism for {id}"
tier = "{tier}"
{req_by}owner = "§10"
bead = "N10a-02"
work_package = "WP-99"
milestone = "M6"
protocol = {{ path = "docs/pilots/synth.md", blake3 = "blake3:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef", frozen = "{protocol_frozen}", ledger_seq = "{protocol_seq}" }}
falsifier = "{falsifier}"
ceiling = {{ statement = "synthetic ceiling", value = "{ceiling_val}", basis = "synthetic basis" }}
fallback = {{ ships = "solid baseline", tier = "S", kill_gate = "{kill_gate}" }}
cost = {{ cpu_core_h = "1.0", gpu_h = "0", wall_h = "0.5", envelope = "E0" }}
tool = {{ name = "synthetic-tool", pin = "{tool_pin}", site = "host" }}
status = "{status}"
{result_block}
"#
        )
    }

    fn parse_synthetic_pilots(body: &str) -> PilotRegister {
        let full = format!("# synthetic\nschema = \"frob.gauntlet.pilot/1\"\n\n{body}");
        parse_pilots_bytes(full.as_bytes(), "synthetic-pilots.toml")
            .expect("parse synthetic pilots.toml")
    }

    // ------------------------------------------------------------------------
    // D-6 tests
    // ------------------------------------------------------------------------

    #[test]
    fn d6_cap() {
        // synthetic queue with 4 active items passes
        let q4: Vec<MoonshotQueueItem> = (1..=6)
            .map(|i| {
                let state = if i <= 4 {
                    QueueState::Active
                } else {
                    QueueState::Queued
                };
                synthetic_queue_item(&format!("MQ-{i:02}"), i, state)
            })
            .collect();
        assert!(
            moonshot_cap(&q4, 4).is_ok(),
            "4 active items must pass cap 4"
        );

        // synthetic queue with 5 active items fails and names all 5 identifiers
        let q5: Vec<MoonshotQueueItem> = (1..=6)
            .map(|i| {
                let state = if i <= 5 {
                    QueueState::Active
                } else {
                    QueueState::Queued
                };
                synthetic_queue_item(&format!("MQ-{i:02}"), i, state)
            })
            .collect();
        let err = moonshot_cap(&q5, 4).expect_err("5 active items must exceed cap 4");
        assert!(!err.cap_too_high);
        assert_eq!(
            err.active,
            vec!["MQ-01", "MQ-02", "MQ-03", "MQ-04", "MQ-05"]
        );
        let msg = err.to_string();
        for id in ["MQ-01", "MQ-02", "MQ-03", "MQ-04", "MQ-05"] {
            assert!(msg.contains(id), "error message must name `{id}`: {msg}");
        }
    }

    #[test]
    fn d6_cap_lowered() {
        let q4: Vec<MoonshotQueueItem> = (1..=4)
            .map(|i| synthetic_queue_item(&format!("MQ-{i:02}"), i, QueueState::Active))
            .collect();
        let err = moonshot_cap(&q4, 3).expect_err("4 active items must fail lowered cap 3");
        assert!(!err.cap_too_high);
        assert_eq!(err.cap, 3);
        assert_eq!(err.active.len(), 4);
    }

    #[test]
    fn d6_cap_not_raised() {
        let empty: Vec<MoonshotQueueItem> = Vec::new();
        let err = moonshot_cap(&empty, 5).expect_err("cap 5 must be rejected even on empty queue");
        assert!(err.cap_too_high);
        assert_eq!(err.cap, 5);
        assert_eq!(err.max_cap, MAX_MOONSHOT_CAP);
    }

    #[test]
    fn d6_activation_needs_pilot() {
        let empty_feats = BTreeMap::new();
        let empty_pilots = PilotRegister::default();

        // Active record with empty pilot_id fails.
        let mut no_pid = synthetic_queue_item("MQ-01", 1, QueueState::Active);
        no_pid.pilot_id.clear();
        let f_empty = check_queue_record(&no_pid, &empty_pilots, &empty_feats);
        assert!(
            has_doctrine_reason(&f_empty, DoctrineReason::D6ActiveMissingPilot),
            "expected D6ActiveMissingPilot, got {f_empty:?}"
        );

        // Active record whose pilot_id resolves to no record fails.
        let missing_pid = synthetic_queue_item("MQ-02", 2, QueueState::Active);
        let f_unknown = check_queue_record(&missing_pid, &empty_pilots, &empty_feats);
        assert!(
            has_doctrine_reason(&f_unknown, DoctrineReason::D6ActiveUnknownPilot),
            "expected D6ActiveUnknownPilot, got {f_unknown:?}"
        );

        // Active record whose pilot's protocol freeze date is later than its first result fails.
        let late_result = r#"[[pilot.result]]
date = "2026-12-01"
ledger_seq = "0002"
protocol_blake3 = "blake3:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
site = "host"
environment = "synthetic"
commands = ["echo synthetic"]
values = []
verdict = "falsifier-rejected"
limits = ["synthetic"]
receipt = "blake3:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
synthetic = true"#;
        let pilots_late = parse_synthetic_pilots(&synthetic_pilot_toml(
            "PILOT-SYNTH-01",
            "M",
            "running",
            "2026-12-10",
            "0001",
            "2.0x",
            "KILL-SYNTH-01",
            "deadbeef",
            "gain below 1.2x",
            late_result,
        ));
        let active_item = synthetic_queue_item("MQ-01", 1, QueueState::Active);
        let f_late = check_queue_record(&active_item, &pilots_late, &empty_feats);
        assert!(
            has_doctrine_reason(&f_late, DoctrineReason::D6ActivationProtocolAfterResult),
            "protocol frozen after first result must fail, got {f_late:?}"
        );

        // Active record with protocol hash predating its first result passes.
        let pilots_ok = parse_synthetic_pilots(&synthetic_pilot_toml(
            "PILOT-SYNTH-01",
            "M",
            "running",
            "2026-11-30",
            "0001",
            "2.0x",
            "KILL-SYNTH-01",
            "deadbeef",
            "gain below 1.2x",
            late_result,
        ));
        let f_ok = check_queue_record(&active_item, &pilots_ok, &empty_feats);
        assert!(
            f_ok.is_empty(),
            "valid active pilot link must pass: {f_ok:?}"
        );

        // Active Moonshot record citing a Frontier (`F`) pilot fails tier bookkeeping check.
        let pilots_frontier = parse_synthetic_pilots(&synthetic_pilot_toml(
            "PILOT-SYNTH-01",
            "F",
            "running",
            "2026-11-30",
            "0001",
            "2.0x",
            "KILL-SYNTH-01",
            "deadbeef",
            "gain below 1.2x",
            "",
        ));
        let f_tier = check_queue_record(&active_item, &pilots_frontier, &empty_feats);
        assert!(
            has_doctrine_reason(&f_tier, DoctrineReason::D6QueuePilotBookkeepingMismatch),
            "Frontier pilot must not satisfy active Moonshot item: {f_tier:?}"
        );

        // Two active Moonshot items sharing the same pilot_id fail bookkeeping agreement.
        let mut active_dup = synthetic_queue_item("MQ-02", 2, QueueState::Active);
        active_dup.pilot_id = active_item.pilot_id.clone();
        let f_dup = check_queue_pilot_agreement(&[active_item, active_dup], &pilots_ok);
        assert!(
            has_doctrine_reason(&f_dup, DoctrineReason::D6QueuePilotBookkeepingMismatch),
            "duplicate pilot_id across two active Moonshot items must fail: {f_dup:?}"
        );
    }

    #[test]
    fn d6_falsified_not_active() {
        let empty_feats = BTreeMap::new();
        let held_result = r#"[[pilot.result]]
date = "2026-12-05"
ledger_seq = "0002"
protocol_blake3 = "blake3:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
site = "host"
environment = "synthetic"
commands = ["echo synthetic"]
values = []
verdict = "falsifier-holds"
limits = ["synthetic"]
receipt = "blake3:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
synthetic = true"#;
        let pilots = parse_synthetic_pilots(&synthetic_pilot_toml(
            "PILOT-SYNTH-01",
            "M",
            "falsifier-holds",
            "2026-12-01",
            "0001",
            "2.0x",
            "KILL-SYNTH-01",
            "deadbeef",
            "gain below 1.2x",
            held_result,
        ));
        let active_item = synthetic_queue_item("MQ-01", 1, QueueState::Active);
        let findings = check_queue_record(&active_item, &pilots, &empty_feats);
        assert!(
            has_doctrine_reason(&findings, DoctrineReason::D6FalsifiedItemActive),
            "falsified pilot cannot remain active, got {findings:?}"
        );
    }

    #[test]
    fn d6_record_completeness() {
        let empty_feats = BTreeMap::new();
        let pilots = parse_synthetic_pilots(&synthetic_pilot_toml(
            "PILOT-SYNTH-01",
            "M",
            "running",
            "2026-12-01",
            "0001",
            "2.0x",
            "KILL-SYNTH-01",
            "deadbeef",
            "gain below 1.2x",
            "",
        ));

        // Queued record with neither kill_gate nor fallback fails.
        let mut neither = synthetic_queue_item("MQ-01", 1, QueueState::Queued);
        neither.kill_gate.clear();
        neither.fallback.clear();
        let f_neither = check_queue_record(&neither, &pilots, &empty_feats);
        assert!(
            has_doctrine_reason(&f_neither, DoctrineReason::D6MissingKillGateAndFallback),
            "expected D6MissingKillGateAndFallback, got {f_neither:?}"
        );

        // Queued record with fallback alone and empty kill_gate loads cleanly.
        let mut fallback_only = synthetic_queue_item("MQ-02", 2, QueueState::Queued);
        fallback_only.kill_gate.clear();
        let f_fb = check_queue_record(&fallback_only, &pilots, &empty_feats);
        assert!(
            f_fb.is_empty(),
            "queued record with fallback alone must pass: {f_fb:?}"
        );

        // Same record made active with empty expiry_gate fails.
        let mut no_expiry = synthetic_queue_item("MQ-01", 1, QueueState::Active);
        no_expiry.kill_gate.clear();
        no_expiry.expiry_gate.clear();
        let f_exp = check_queue_record(&no_expiry, &pilots, &empty_feats);
        assert!(
            has_doctrine_reason(&f_exp, DoctrineReason::D6ActiveMissingExpiryGate),
            "active record without expiry_gate must fail: {f_exp:?}"
        );

        // Feature flag enabled in Cargo.toml `[features].default` fails.
        let dir = scratch_dir("d6-default-flag");
        fs::create_dir_all(dir.join("crates/frob-synth")).expect("create crate dir");
        fs::write(
            dir.join("crates/frob-synth/Cargo.toml"),
            "[package]\nname = \"frob-synth\"\nversion = \"0.1.0\"\n\n[features]\ndefault = [\"synth-flag-mq-01\"]\nsynth-flag-mq-01 = []\n",
        )
        .expect("write Cargo.toml");
        let item_default = synthetic_queue_item("MQ-01", 1, QueueState::Queued);
        let f_flag = check_moonshot_queue(&dir, &[item_default], &pilots, 4);
        assert!(
            has_doctrine_reason(&f_flag, DoctrineReason::D6FeatureFlagOnByDefault),
            "default-on feature flag must fail: {f_flag:?}"
        );
    }

    #[test]
    fn d6_reads_one_file() {
        let root = real_workspace_root();
        let (matrix, _) = load_ev_matrix_with_bytes(&root).expect("load registries/ev_matrix.toml");
        assert_eq!(
            matrix.moonshot_queue.len(),
            MOONSHOT_QUEUE_LEN,
            "committed {EV_MATRIX_REL} must contain 21 moonshot_queue items"
        );
        assert!(
            is_plan_time_queue_shape(&matrix.moonshot_queue),
            "committed {EV_MATRIX_REL} must currently have 20 queued + MQ-21 deferred"
        );

        // Plant a forbidden `moonshots.toml` in a scratch tree -> must fail with D6SecondQueueFile.
        let dir = scratch_dir("d6-second-copy");
        fs::create_dir_all(dir.join("registries")).expect("create registries dir");
        fs::write(dir.join("registries/moonshots.toml"), "# synthetic\n")
            .expect("write forbidden moonshots.toml");
        let findings =
            check_moonshot_queue(&dir, &matrix.moonshot_queue, &PilotRegister::default(), 4);
        assert!(
            has_doctrine_reason(&findings, DoctrineReason::D6SecondQueueFile),
            "moonshots.toml second copy must fail: {findings:?}"
        );
    }

    #[test]
    fn d6_critical_path() {
        // Synthetic bead graph 1: M3 exit ancestor carries label `moonshot` -> fails naming M3.
        let m3_direct = concat!(
            "{\"id\":\"b-m3\",\"external_ref\":\"BD-319\",\"title\":\"[BD-319] M3 exit review\",\"labels\":[\"exit-review\",\"m3\"],\"dependencies\":[{\"depends_on_id\":\"b-moon\",\"type\":\"blocks\"}]}\n",
            "{\"id\":\"b-moon\",\"external_ref\":\"N99-01\",\"title\":\"[N99-01] synthetic moonshot\",\"labels\":[\"moonshot\",\"m3\"],\"dependencies\":[]}\n"
        );
        match check_critical_path_jsonl(m3_direct.as_bytes(), "synthetic-m3-direct.jsonl")
            .expect("parse synthetic graph")
        {
            CriticalPathOutcome::Checked { violations, .. } => {
                assert_eq!(violations.len(), 1, "expected 1 violation: {violations:?}");
                assert_eq!(violations[0].exit_milestone, "M3");
                assert_eq!(violations[0].bead_key, "N99-01");
            }
            other => panic!("expected Checked, got {other:?}"),
        }

        // Synthetic bead graph 2: critical-path bead depends transitively on a `moonshot` bead -> fails naming M3.
        let m3_transitive = concat!(
            "{\"id\":\"b-m3\",\"external_ref\":\"BD-319\",\"title\":\"[BD-319] M3 exit review\",\"labels\":[\"exit-review\",\"m3\"],\"dependencies\":[{\"depends_on_id\":\"b-mid\",\"type\":\"blocks\"}]}\n",
            "{\"id\":\"b-mid\",\"external_ref\":\"N99-02\",\"title\":\"[N99-02] solid critical bead\",\"labels\":[\"solid\",\"m3\"],\"dependencies\":[{\"depends_on_id\":\"b-moon\",\"type\":\"blocks\"}]}\n",
            "{\"id\":\"b-moon\",\"external_ref\":\"N99-03\",\"title\":\"[N99-03] transitive moonshot\",\"labels\":[\"moonshot\",\"m3\"],\"dependencies\":[]}\n"
        );
        match check_critical_path_jsonl(m3_transitive.as_bytes(), "synthetic-m3-trans.jsonl")
            .expect("parse transitive graph")
        {
            CriticalPathOutcome::Checked { violations, .. } => {
                assert_eq!(violations.len(), 1);
                assert_eq!(violations[0].exit_milestone, "M3");
                assert_eq!(violations[0].bead_key, "N99-03");
                assert_eq!(violations[0].path, vec!["BD-319", "N99-02", "N99-03"]);
            }
            other => panic!("expected Checked, got {other:?}"),
        }

        // Synthetic bead graph 3: same graph with the moonshot bead also labelled `pilot` -> passes.
        let m3_pilot = concat!(
            "{\"id\":\"b-m3\",\"external_ref\":\"BD-319\",\"title\":\"[BD-319] M3 exit review\",\"labels\":[\"exit-review\",\"m3\"],\"dependencies\":[{\"depends_on_id\":\"b-mid\",\"type\":\"blocks\"}]}\n",
            "{\"id\":\"b-mid\",\"external_ref\":\"N99-02\",\"title\":\"[N99-02] solid critical bead\",\"labels\":[\"solid\",\"m3\"],\"dependencies\":[{\"depends_on_id\":\"b-moon\",\"type\":\"blocks\"}]}\n",
            "{\"id\":\"b-moon\",\"external_ref\":\"N99-03\",\"title\":\"[N99-03] moonshot pilot\",\"labels\":[\"moonshot\",\"pilot\",\"m3\"],\"dependencies\":[]}\n"
        );
        match check_critical_path_jsonl(m3_pilot.as_bytes(), "synthetic-m3-pilot.jsonl")
            .expect("parse pilot graph")
        {
            CriticalPathOutcome::Checked { violations, .. } => {
                assert!(
                    violations.is_empty(),
                    "moonshot bead also labelled `pilot` must pass: {violations:?}"
                );
            }
            other => panic!("expected Checked, got {other:?}"),
        }

        // Synthetic bead graph 4: `moonshot` bead among M6 exit ancestors alone -> passes (M6 is frontier).
        let m6_only = concat!(
            "{\"id\":\"b-m3\",\"external_ref\":\"BD-319\",\"title\":\"[BD-319] M3 exit review\",\"labels\":[\"exit-review\",\"m3\"],\"dependencies\":[]}\n",
            "{\"id\":\"b-m6\",\"external_ref\":\"BD-427\",\"title\":\"[BD-427] M6 exit review\",\"labels\":[\"exit-review\",\"m6\",\"moonshot\"],\"dependencies\":[{\"depends_on_id\":\"b-moon\",\"type\":\"blocks\"}]}\n",
            "{\"id\":\"b-moon\",\"external_ref\":\"N99-04\",\"title\":\"[N99-04] M6 moonshot\",\"labels\":[\"moonshot\",\"m6\"],\"dependencies\":[]}\n"
        );
        match check_critical_path_jsonl(m6_only.as_bytes(), "synthetic-m6.jsonl")
            .expect("parse M6 graph")
        {
            CriticalPathOutcome::Checked { violations, .. } => {
                assert!(
                    violations.is_empty(),
                    "M6-only moonshot ancestor must pass: {violations:?}"
                );
            }
            other => panic!("expected Checked, got {other:?}"),
        }

        // Missing export file -> Skipped with printed notice.
        let empty_dir = scratch_dir("d6-missing-export");
        let missing = check_critical_path(&empty_dir).expect("missing export must skip cleanly");
        match missing {
            CriticalPathOutcome::Skipped { notice, .. } => {
                assert!(notice.contains("skipped"), "expected skip notice: {notice}");
            }
            other => panic!("expected Skipped, got {other:?}"),
        }
    }

    #[test]
    fn d6_single_cap_predicate_in_exit_module() {
        // Acceptance Criterion 2: verify `crates/frob-conformance/src/exit/` holds no second
        // Moonshot cap counter of its own (callers must invoke `doctrine::d6::moonshot_cap`).
        let exit_dir = real_workspace_root().join("crates/frob-conformance/src/exit");
        let entries = fs::read_dir(&exit_dir).expect("read src/exit/");
        for entry in entries.flatten() {
            let p = entry.path();
            if p.extension().and_then(|e| e.to_str()) != Some("rs") {
                continue;
            }
            let src = fs::read_to_string(&p).expect("read exit source");
            assert!(
                !src.contains("QueueState::Active") && !src.contains("MOONSHOT_CAP"),
                "`{}` must call `doctrine::d6::moonshot_cap` instead of counting active Moonshots directly",
                p.display()
            );
        }
    }

    // ------------------------------------------------------------------------
    // D-10 tests (calling `thesis::general_bound`; never defining `speedup_bound`)
    // ------------------------------------------------------------------------

    #[test]
    fn d10_ceiling_known_values() {
        // 1. f = 0.97, r = 40, h = 0.02 -> 4000/297 = 13.47 (printed "about 13.5")
        let b1 = compute_d10_ceiling(
            &q_ratio(97, 100).unwrap(),
            &Speedup::Finite(q_int(40)),
            &q_ratio(2, 100).unwrap(),
        )
        .expect("general_bound case 1");
        assert_eq!(b1.ceiling, q_ratio(4000, 297).unwrap());
        assert_eq!(format_decimal_rounded(&b1.ceiling, 2), "13.47");
        assert_eq!(format_decimal_rounded(&b1.ceiling, 1), "13.5");

        // 2. f = 0.85, r = inf, h = 0 -> 20/3 = 6.67, below 10
        let b2 = compute_d10_ceiling(&q_ratio(85, 100).unwrap(), &Speedup::Infinite, &q_int(0))
            .expect("general_bound case 2");
        assert_eq!(b2.ceiling, q_ratio(20, 3).unwrap());
        assert_eq!(format_decimal_rounded(&b2.ceiling, 2), "6.67");
        assert!(b2.ceiling < q_int(10));
        assert!(b2.tenfold_unreachable_in_this_stage);

        // 3. f = 1 - 575.7/842.8 = 2671/8428, r = inf, h = 0 -> 8428/5757 = 1.464 ("about 1.46", KA-001)
        let f3 = q_int(1)
            .sub(&q_ratio(5757, 8428).unwrap())
            .expect("1 - 5757/8428");
        let b3 =
            compute_d10_ceiling(&f3, &Speedup::Infinite, &q_int(0)).expect("general_bound case 3");
        assert_eq!(b3.ceiling, q_ratio(8428, 5757).unwrap());
        assert_eq!(format_decimal_rounded(&b3.ceiling, 3), "1.464");
        assert_eq!(format_decimal_rounded(&b3.ceiling, 2), "1.46");

        // Exact agreement with direct `thesis::general_bound`.
        let direct = general_bound(&f3, &Speedup::Infinite, &q_int(0)).unwrap();
        assert_eq!(b3, direct);

        // Acceptance Criterion 6: no function named `speedup_bound` exists in `frob-conformance/src/`.
        let src_dir = real_workspace_root().join("crates/frob-conformance/src");
        let mut stack = vec![src_dir];
        while let Some(dir) = stack.pop() {
            for entry in fs::read_dir(&dir).expect("read src dir").flatten() {
                let p = entry.path();
                if p.is_dir() {
                    stack.push(p);
                } else if p.extension().and_then(|e| e.to_str()) == Some("rs") {
                    let src = fs::read_to_string(&p).expect("read rs");
                    assert!(
                        !src.contains("fn speedup_bound"),
                        "forbidden duplicate ceiling function `speedup_bound` found in `{}`",
                        p.display()
                    );
                }
            }
        }
    }

    #[test]
    fn d10_ceiling_limits() {
        let h = q_ratio(3, 100).unwrap();
        let expected_no_gain = q_int(1).add(&h).unwrap().recip().unwrap();

        // r = 1 gives 1/(1 + h) for any f in [0, 1].
        for num in [0, 25, 50, 100] {
            let f = q_ratio(num, 100).unwrap();
            let b = compute_d10_ceiling(&f, &Speedup::Finite(q_int(1)), &h).unwrap();
            assert_eq!(b.ceiling, expected_no_gain);
        }

        // f = 0 gives 1/(1 + h) for any r >= 1 or r = inf.
        for r in [
            Speedup::Finite(q_int(1)),
            Speedup::Finite(q_int(100)),
            Speedup::Infinite,
        ] {
            let b = compute_d10_ceiling(&q_int(0), &r, &h).unwrap();
            assert_eq!(b.ceiling, expected_no_gain);
        }

        // r -> inf increases monotonically toward 1/(1 - f + h).
        let f = q_ratio(80, 100).unwrap();
        let lim = compute_d10_ceiling(&f, &Speedup::Infinite, &h)
            .unwrap()
            .ceiling;
        let expected_lim = q_int(1).sub(&f).unwrap().add(&h).unwrap().recip().unwrap();
        assert_eq!(lim, expected_lim);
        let b10 = compute_d10_ceiling(&f, &Speedup::Finite(q_int(10)), &h)
            .unwrap()
            .ceiling;
        let b100 = compute_d10_ceiling(&f, &Speedup::Finite(q_int(100)), &h)
            .unwrap()
            .ceiling;
        let b10000 = compute_d10_ceiling(&f, &Speedup::Finite(q_int(10_000)), &h)
            .unwrap()
            .ceiling;
        assert!(b10 < b100 && b100 < b10000 && b10000 < lim);

        // r < 1 is rejected by D-10.
        assert!(compute_d10_ceiling(&f, &Speedup::Finite(q_ratio(1, 2).unwrap()), &h).is_err());
    }

    #[test]
    fn d10_ceiling_refuses_claim_above_bound() {
        // KA-001: f = 1 - 575.7/842.8, r = inf, h = 0 -> ceiling 8428/5757 ≈ 1.464.
        // Claiming 1.6x must be refused.
        let f = q_int(1).sub(&q_ratio(5757, 8428).unwrap()).unwrap();
        let bad = SpeedComparison {
            id: "KA-001-plant".to_owned(),
            baseline: "strongest-baseline-critical-path".to_owned(),
            f: f.clone(),
            r: Speedup::Infinite,
            h: q_int(0),
            claimed_ratio: q_ratio(16, 10).unwrap(),
            factors: Vec::new(),
        };
        let errs = check_speed_comparison(&bad)
            .expect_err("claim 1.6 above 1.464 ceiling must be refused");
        assert!(
            has_doctrine_reason(&errs, DoctrineReason::D10ClaimExceedsCeiling),
            "expected D10ClaimExceedsCeiling, got {errs:?}"
        );

        // Claiming 1.345x (observed warm KA-001 ratio <= 1.464) passes.
        let ok = SpeedComparison {
            id: "KA-001-ok".to_owned(),
            baseline: "strongest-baseline-critical-path".to_owned(),
            f,
            r: Speedup::Infinite,
            h: q_int(0),
            claimed_ratio: q_ratio(1345, 1000).unwrap(),
            factors: Vec::new(),
        };
        assert!(check_speed_comparison(&ok).is_ok());
    }

    #[test]
    fn d10_no_nested_factor_sets() {
        // CX-007: pruning ratio measured on `all-candidates` producing `survivors`
        // multiplied by a speedup measured on `survivors` (nested subset) -> refused.
        let nested = vec![
            SpeedFactor {
                name: "cheap-prune".to_owned(),
                work_set: "all-candidates".to_owned(),
                subset_of: None,
                prunes_work: true,
                pruned_to: Some("post-prune-survivors".to_owned()),
                ratio: q_int(4),
            },
            SpeedFactor {
                name: "fast-kernel".to_owned(),
                work_set: "post-prune-survivors".to_owned(),
                subset_of: Some("all-candidates".to_owned()),
                prunes_work: false,
                pruned_to: None,
                ratio: q_int(3),
            },
        ];
        let errs = check_factor_work_sets("CX-007-plant", &nested);
        assert!(
            has_doctrine_reason(&errs, DoctrineReason::D10NestedFactorWorkSets),
            "nested factor work sets must be refused: {errs:?}"
        );

        // Disjoint work sets pass.
        let disjoint = vec![
            SpeedFactor {
                name: "collision-stage".to_owned(),
                work_set: "stage-collision".to_owned(),
                subset_of: None,
                prunes_work: false,
                pruned_to: None,
                ratio: q_int(2),
            },
            SpeedFactor {
                name: "render-stage".to_owned(),
                work_set: "stage-render".to_owned(),
                subset_of: None,
                prunes_work: false,
                pruned_to: None,
                ratio: q_int(2),
            },
        ];
        assert!(check_factor_work_sets("disjoint-ok", &disjoint).is_empty());

        // Regression: an earlier factor with an empty `work_set` must not shift indices when
        // detecting subsequent same-work-set pruning overlaps.
        let shifted = vec![
            SpeedFactor {
                name: "undeclared".to_owned(),
                work_set: String::new(),
                subset_of: None,
                prunes_work: false,
                pruned_to: None,
                ratio: q_int(2),
            },
            SpeedFactor {
                name: "prune-same".to_owned(),
                work_set: "all-candidates".to_owned(),
                subset_of: None,
                prunes_work: true,
                pruned_to: None,
                ratio: q_int(4),
            },
            SpeedFactor {
                name: "kernel-same".to_owned(),
                work_set: "all-candidates".to_owned(),
                subset_of: None,
                prunes_work: false,
                pruned_to: None,
                ratio: q_int(3),
            },
        ];
        let shifted_errs = check_factor_work_sets("shifted-overlap", &shifted);
        assert!(
            shifted_errs.iter().any(
                |f| f.field == "factors" && f.reason == DoctrineReason::D10NestedFactorWorkSets
            ),
            "pruned overlap after empty work_set must still be caught: {shifted_errs:?}"
        );

        // Non-positive claimed_ratio must be refused.
        let zero_claim = SpeedComparison {
            id: "zero-claim".to_owned(),
            baseline: "strongest".to_owned(),
            f: q_ratio(1, 2).unwrap(),
            r: Speedup::Finite(q_int(2)),
            h: q_int(0),
            claimed_ratio: q_int(0),
            factors: Vec::new(),
        };
        let zero_errs = check_speed_comparison(&zero_claim).expect_err("zero claim must fail");
        assert!(has_doctrine_reason(
            &zero_errs,
            DoctrineReason::D10InvalidCeilingDomain
        ));
    }

    #[test]
    fn d10_pilot_list() {
        let pilots = parse_synthetic_pilots(&format!(
            "{}\n{}",
            synthetic_pilot_toml(
                "PILOT-C-06-law",
                "F",
                "registered",
                "2026-12-01",
                "0001",
                "1.5x",
                "KILL-CONTACT-01",
                "deadbeef",
                "residual above 1e-6",
                "",
            ),
            synthetic_pilot_toml(
                "PILOT-C-06-reuse",
                "F",
                "registered",
                "2026-12-01",
                "0001",
                "1.5x",
                "KILL-CONTACT-01",
                "deadbeef",
                "speedup below 1.2x",
                "",
            ),
        ));

        let make_row = |id: &str, tier: &str, pilot_list: &str| {
            let raw = format!(
                r#"# synthetic
schema = "frob.constructions/1"

[[construction]]
id = "{id}"
title = "Synthetic construction {id}"
tier = {tier}
chapters = ["18"]
crates = ["frob-contact"]
contract = "docs/math/TEMPLATE.md"
status = "active"
rust_type = ""
verb = ""
failing_test = {{ test = "", control = "" }}
payoff = {{ gate = "", measured = "", by = "" }}
statements = []
known_answers = []
cards = []
gates = []
pilot = {pilot_list}
generic_comparator = "dense solver"
retired_when = ""
"#
            );
            parse_constructions_bytes(raw.as_bytes(), "synthetic-constructions.toml")
                .expect("parse synthetic constructions")
        };

        let strict = D10Options {
            current_milestone: 0,
            strict_pilots: true,
        };

        // Tier ["S", "F"] with both C-06 pilots present passes.
        let reg_ok = make_row(
            "C-06",
            r#"["S", "F"]"#,
            r#"["PILOT-C-06-law", "PILOT-C-06-reuse"]"#,
        );
        let rep_ok = check_construction_pilots(&reg_ok, &pilots, None, strict);
        assert!(
            rep_ok.findings.is_empty(),
            "valid pilot list must pass: {rep_ok:?}"
        );

        // Same row with pilot = [] fails naming C-06.
        let reg_empty = make_row("C-06", r#"["S", "F"]"#, "[]");
        let rep_empty = check_construction_pilots(&reg_empty, &pilots, None, strict);
        assert!(has_doctrine_reason(
            &rep_empty.findings,
            DoctrineReason::D10MissingPilotList
        ));
        assert!(rep_empty.findings[0].subject == "C-06");

        // Same row naming absent "PILOT-C-06" fails naming the entry.
        let reg_absent = make_row("C-06", r#"["S", "F"]"#, r#"["PILOT-C-06"]"#);
        let rep_absent = check_construction_pilots(&reg_absent, &pilots, None, strict);
        assert!(has_doctrine_reason(
            &rep_absent.findings,
            DoctrineReason::D10UnknownPilot
        ));
        assert!(rep_absent.findings[0].detail.contains("PILOT-C-06"));

        // Tier ["S"] alone with empty pilot list passes.
        let reg_solid = make_row("C-02", r#"["S"]"#, "[]");
        let rep_solid = check_construction_pilots(&reg_solid, &pilots, None, strict);
        assert!(rep_solid.findings.is_empty());
    }

    #[test]
    fn d10_pilot_fields() {
        // Valid record with fallback.kill_gate = "to-register" loads and passes.
        let ok = parse_synthetic_pilots(&synthetic_pilot_toml(
            "PILOT-SYNTH-01",
            "F",
            "registered",
            "2026-12-01",
            "0001",
            "1.5x",
            "to-register",
            "abc12345",
            "gain below 1.2x",
            "",
        ));
        assert!(check_pilot_records(&ok, None, None).is_empty());

        // Missing falsifier, ceiling, fallback.kill_gate, and tool.pin each fail naming the field.
        let cases: &[(&str, String)] = &[
            (
                "falsifier",
                synthetic_pilot_toml(
                    "PILOT-SYNTH-01",
                    "F",
                    "registered",
                    "2026-12-01",
                    "0001",
                    "1.5x",
                    "to-register",
                    "abc12345",
                    "",
                    "",
                ),
            ),
            (
                "ceiling.value",
                synthetic_pilot_toml(
                    "PILOT-SYNTH-01",
                    "F",
                    "registered",
                    "2026-12-01",
                    "0001",
                    "",
                    "to-register",
                    "abc12345",
                    "gain below 1.2x",
                    "",
                ),
            ),
            (
                "fallback.kill_gate",
                synthetic_pilot_toml(
                    "PILOT-SYNTH-01",
                    "F",
                    "registered",
                    "2026-12-01",
                    "0001",
                    "1.5x",
                    "",
                    "abc12345",
                    "gain below 1.2x",
                    "",
                ),
            ),
            (
                "tool.pin",
                synthetic_pilot_toml(
                    "PILOT-SYNTH-01",
                    "F",
                    "registered",
                    "2026-12-01",
                    "0001",
                    "1.5x",
                    "to-register",
                    "",
                    "gain below 1.2x",
                    "",
                ),
            ),
        ];
        for (expected_field, body) in cases {
            let reg = parse_synthetic_pilots(body);
            let findings = check_pilot_records(&reg, None, None);
            assert!(
                findings
                    .iter()
                    .any(|f| f.reason == DoctrineReason::D10PilotFieldMissing
                        && f.field == *expected_field),
                "expected missing field `{expected_field}`, got {findings:?}"
            );
        }

        // Pre-freeze `status = "registered"` placeholder with empty `protocol.frozen` loads,
        // whereas a `running` pilot with empty `protocol.frozen` fails naming `protocol.frozen`.
        let pre_freeze = parse_synthetic_pilots(&synthetic_pilot_toml(
            "PILOT-SYNTH-02",
            "F",
            "registered",
            "",
            "",
            "1.5x",
            "to-register",
            "abc12345",
            "gain below 1.2x",
            "",
        ));
        assert!(check_pilot_records(&pre_freeze, None, None).is_empty());

        let running_unfrozen = parse_synthetic_pilots(&synthetic_pilot_toml(
            "PILOT-SYNTH-03",
            "F",
            "running",
            "",
            "",
            "1.5x",
            "to-register",
            "abc12345",
            "gain below 1.2x",
            "",
        ));
        let unfrozen_findings = check_pilot_records(&running_unfrozen, None, None);
        assert!(
            unfrozen_findings
                .iter()
                .any(|f| f.reason == DoctrineReason::D10PilotFieldMissing
                    && f.field == "protocol.frozen"),
            "running pilot missing protocol.frozen must fail: {unfrozen_findings:?}"
        );

        // Registered `KILL-*` rows live in `GateRegistry::is_kill_gate`, not `GateRegistry::get`.
        // Valid kill gates pass, whereas an unregistered kill gate is rejected as unknown.
        let gates = GateRegistry::load(&real_workspace_root()).expect("load registries/gates.toml");
        let known_kill = parse_synthetic_pilots(&synthetic_pilot_toml(
            "PILOT-SYNTH-04",
            "F",
            "registered",
            "2026-12-01",
            "0001",
            "1.5x",
            "KILL-EXPOSURE",
            "abc12345",
            "gain below 1.2x",
            "",
        ));
        assert!(
            check_pilot_records(&known_kill, None, Some(&gates)).is_empty(),
            "registered kill gate KILL-EXPOSURE must be accepted"
        );

        let unknown_kill = parse_synthetic_pilots(&synthetic_pilot_toml(
            "PILOT-SYNTH-05",
            "F",
            "registered",
            "2026-12-01",
            "0001",
            "1.5x",
            "KILL-NONEXISTENT-99",
            "abc12345",
            "gain below 1.2x",
            "",
        ));
        let unknown_kill_findings = check_pilot_records(&unknown_kill, None, Some(&gates));
        assert!(
            unknown_kill_findings
                .iter()
                .any(|f| f.reason == DoctrineReason::D10UnknownKillGate
                    && f.field == "fallback.kill_gate"),
            "unknown kill gate must fail with D10UnknownKillGate: {unknown_kill_findings:?}"
        );
    }

    #[test]
    fn d10_ceiling_before_timing() {
        let one_result = r#"[[pilot.result]]
date = "2026-12-05"
ledger_seq = "0002"
protocol_blake3 = "blake3:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
site = "host"
environment = "synthetic"
commands = ["echo synthetic"]
values = []
verdict = "falsifier-rejected"
limits = ["synthetic"]
receipt = "blake3:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
synthetic = true"#;

        // Previous commit already had one [[pilot.result]], current changed ceiling -> FAIL.
        let prev_with_res = parse_synthetic_pilots(&synthetic_pilot_toml(
            "PILOT-SYNTH-01",
            "F",
            "falsifier-rejected",
            "2026-12-01",
            "0001",
            "1.46x",
            "to-register",
            "abc12345",
            "gain below 1.2x",
            one_result,
        ));
        let curr_changed = parse_synthetic_pilots(&synthetic_pilot_toml(
            "PILOT-SYNTH-01",
            "F",
            "falsifier-rejected",
            "2026-12-01",
            "0001",
            "2.10x",
            "to-register",
            "abc12345",
            "gain below 1.2x",
            one_result,
        ));
        let errs = check_ceiling_before_timing(&curr_changed, &prev_with_res);
        assert!(
            has_doctrine_reason(&errs, DoctrineReason::D10CeilingChangedAfterResult),
            "changing ceiling after first result must fail: {errs:?}"
        );

        // Same ceiling change when previous commit had NO result -> PASS.
        let prev_no_res = parse_synthetic_pilots(&synthetic_pilot_toml(
            "PILOT-SYNTH-01",
            "F",
            "registered",
            "2026-12-01",
            "0001",
            "1.46x",
            "to-register",
            "abc12345",
            "gain below 1.2x",
            "",
        ));
        let ok = check_ceiling_before_timing(&curr_changed, &prev_no_res);
        assert!(
            ok.is_empty(),
            "changing ceiling before any result existed must pass: {ok:?}"
        );

        // Funded work package check: passes when falsifier rejected, fails when falsifier holds
        // or when a later re-run falsified the pilot.
        assert!(check_funded_work_packages(&["WP-99".to_owned()], &curr_changed).is_empty());
        assert!(
            !check_funded_work_packages(&["WP-99".to_owned()], &prev_no_res).is_empty(),
            "funded work package without passing pilot result must fail"
        );
        let later_falsified = parse_synthetic_pilots(&synthetic_pilot_toml(
            "PILOT-SYNTH-01",
            "F",
            "falsifier-holds",
            "2026-12-01",
            "0001",
            "1.46x",
            "to-register",
            "abc12345",
            "gain below 1.2x",
            one_result,
        ));
        assert!(
            !check_funded_work_packages(&["WP-99".to_owned()], &later_falsified).is_empty(),
            "funded work package with falsifier-holds status must fail"
        );
    }

    // ------------------------------------------------------------------------
    // D-17 tests
    // ------------------------------------------------------------------------

    #[test]
    fn d17_comparator_present() {
        // Construction row with empty generic_comparator fails.
        let raw = r#"# synthetic
schema = "frob.constructions/1"

[[construction]]
id = "C-08"
title = "Locomotion is holonomy"
tier = ["F"]
chapters = ["28"]
crates = ["frob-analyze"]
contract = "docs/math/TEMPLATE.md"
status = "active"
rust_type = ""
verb = ""
failing_test = { test = "", control = "" }
payoff = { gate = "", measured = "", by = "" }
statements = []
known_answers = []
cards = []
gates = []
pilot = []
generic_comparator = ""
retired_when = ""
"#;
        let reg = parse_constructions_bytes(raw.as_bytes(), "synthetic-d17.toml").unwrap();
        let rep = check_construction_comparators(&reg, None, D17Options::default());
        assert!(
            has_doctrine_reason(&rep.findings, DoctrineReason::D17MissingComparator),
            "active construction with contract and empty generic_comparator must fail: {rep:?}"
        );

        // Method experiment claiming advantage with no generic comparator fails (CX-016).
        let no_comp = MethodExperiment {
            id: "EXP-SYNTH-01".to_owned(),
            construction: "C-08".to_owned(),
            claims_advantage: true,
            generic_comparator: String::new(),
            arms: vec![ExperimentArm {
                name: "specialized".to_owned(),
                is_generic_comparator: false,
                budget_units: 100,
            }],
            outcome: ExperimentOutcome::SpecializedWins,
            ships: "specialized".to_owned(),
        };
        let f_no_comp = check_method_experiment(&no_comp);
        assert!(has_doctrine_reason(
            &f_no_comp,
            DoctrineReason::D17MissingComparator
        ));
        assert!(has_doctrine_reason(
            &f_no_comp,
            DoctrineReason::D17ComparatorNotInArms
        ));

        // Unequal arm resources fail.
        let unequal = MethodExperiment {
            id: "EXP-SYNTH-02".to_owned(),
            construction: "C-08".to_owned(),
            claims_advantage: true,
            generic_comparator: "lifted LP".to_owned(),
            arms: vec![
                ExperimentArm {
                    name: "lifted LP".to_owned(),
                    is_generic_comparator: true,
                    budget_units: 50,
                },
                ExperimentArm {
                    name: "specialized".to_owned(),
                    is_generic_comparator: false,
                    budget_units: 100,
                },
            ],
            outcome: ExperimentOutcome::SpecializedWins,
            ships: "specialized".to_owned(),
        };
        assert!(has_doctrine_reason(
            &check_method_experiment(&unequal),
            DoctrineReason::D17UnequalArmResources
        ));

        // Equal-resource arms including generic comparator pass.
        let good = MethodExperiment {
            id: "EXP-SYNTH-03".to_owned(),
            construction: "C-08".to_owned(),
            claims_advantage: true,
            generic_comparator: "lifted LP".to_owned(),
            arms: vec![
                ExperimentArm {
                    name: "lifted LP".to_owned(),
                    is_generic_comparator: true,
                    budget_units: 100,
                },
                ExperimentArm {
                    name: "specialized".to_owned(),
                    is_generic_comparator: false,
                    budget_units: 100,
                },
            ],
            outcome: ExperimentOutcome::SpecializedWins,
            ships: "specialized".to_owned(),
        };
        assert!(check_method_experiment(&good).is_empty());
    }

    #[test]
    fn d17_tie_ships_generic() {
        let arms = vec![
            ExperimentArm {
                name: "lifted robust LP".to_owned(),
                is_generic_comparator: true,
                budget_units: 100,
            },
            ExperimentArm {
                name: "specialized projection".to_owned(),
                is_generic_comparator: false,
                budget_units: 100,
            },
        ];

        // KA-033 / CX-016: tie recorded with ships = "specialized" MUST fail.
        let bad_tie = MethodExperiment {
            id: "EXP-STANCE-PLANT".to_owned(),
            construction: "C-17".to_owned(),
            claims_advantage: true,
            generic_comparator: "lifted robust LP".to_owned(),
            arms: arms.clone(),
            outcome: ExperimentOutcome::Tie,
            ships: "specialized".to_owned(),
        };
        let errs = check_method_experiment(&bad_tie);
        assert!(
            has_doctrine_reason(&errs, DoctrineReason::D17TieMustShipGeneric),
            "tie shipping specialized must be refused: {errs:?}"
        );

        // Tie recorded with ships = "generic" passes.
        let ok_tie = MethodExperiment {
            id: "EXP-STANCE-OK".to_owned(),
            construction: "C-17".to_owned(),
            claims_advantage: true,
            generic_comparator: "lifted robust LP".to_owned(),
            arms,
            outcome: ExperimentOutcome::Tie,
            ships: "generic".to_owned(),
        };
        assert!(check_method_experiment(&ok_tie).is_empty());
    }

    // ------------------------------------------------------------------------
    // Committed-tree (or FROB_LINT_ROOT) D-6 / D-10 / D-17 check + receipt + status tables
    // ------------------------------------------------------------------------

    #[test]
    fn d6_d10_d17_committed_funding_and_receipt() {
        let t0 = Instant::now();
        let root = lint_root();
        let real_root = real_workspace_root();
        let is_scratch_or_override = env::var_os(BEAD_GRAPH_ENV).is_some_and(|v| !v.is_empty())
            || (root != real_root && root.join(BEAD_GRAPH_REL).is_file());

        let report = check_funding_tree(&root, MAX_MOONSHOT_CAP).unwrap_or_else(|e| {
            panic!(
                "D-6/D-10/D-17 tree load failed under `{}`: {e}",
                root.display()
            )
        });

        print!("{}", report.format_summary());
        print!("{}", report.format_status_report());

        // Compute the three canonical D-10 ceilings through `thesis::general_bound` so E2E
        // metrics record real computed outputs rather than hardcoded constants.
        let c1 = compute_d10_ceiling(
            &q_ratio(97, 100).unwrap(),
            &Speedup::Finite(q_int(40)),
            &q_ratio(2, 100).unwrap(),
        )
        .expect("D-10 ceiling case 1");
        let c2 = compute_d10_ceiling(&q_ratio(85, 100).unwrap(), &Speedup::Infinite, &q_int(0))
            .expect("D-10 ceiling case 2");
        let f3 = q_int(1).sub(&q_ratio(5757, 8428).unwrap()).unwrap();
        let c3 =
            compute_d10_ceiling(&f3, &Speedup::Infinite, &q_int(0)).expect("D-10 ceiling case 3");
        println!(
            "doctrine_ceilings: case1={} case2={} case3={}",
            format_decimal_rounded(&c1.ceiling, 2),
            format_decimal_rounded(&c2.ceiling, 2),
            format_decimal_rounded(&c3.ceiling, 3),
        );

        let receipts_dir = env::var_os("FROB_GAUNTLET_RECEIPTS_DIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| scratch_dir("doctrine-funding-receipts"));
        let session = env::var("FROB_SESSION_ID")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "g0-doctrine-funding".to_owned());
        let wall_ms = u64::try_from(t0.elapsed().as_millis()).unwrap_or(u64::MAX);

        let (receipt, receipt_path, receipt_hash) = write_doctrine_funding_receipt(
            &root,
            &receipts_dir,
            &report,
            is_scratch_or_override,
            wall_ms,
            &session,
        )
        .expect("write G0 doctrine funding receipt");
        let (verified, verified_hash) =
            read_and_verify_receipt(&receipt_path).expect("verify G0 doctrine funding receipt");
        assert_eq!(verified, receipt);
        assert_eq!(verified_hash, receipt_hash);
        assert_eq!(verified.tier, Tier::G0Laws);
        assert!(!verified.commit.is_empty(), "receipt must name commit");

        let ev_entry = verified
            .entries
            .iter()
            .find(|e| e.id == "doctrine:d6")
            .expect("doctrine:d6 entry");
        assert_eq!(
            ev_entry.measured.as_ref().unwrap().value,
            report.hashes.ev_matrix_blake3
        );
        let p_entry = verified
            .entries
            .iter()
            .find(|e| e.id == "doctrine:d10")
            .expect("doctrine:d10 entry");
        assert_eq!(
            p_entry.measured.as_ref().unwrap().value,
            report.hashes.pilots_blake3
        );
        let c_entry = verified
            .entries
            .iter()
            .find(|e| e.id == "doctrine:d17")
            .expect("doctrine:d17 entry");
        assert_eq!(
            c_entry.measured.as_ref().unwrap().value,
            report.hashes.constructions_blake3
        );

        println!("receipt: {}", receipt_path.display());

        // Enforce strict critical-path isolation when an explicit bead graph export is supplied
        // (`FROB_BEAD_GRAPH` or scratch `FROB_LINT_ROOT/.beads/issues.jsonl`).
        if is_scratch_or_override
            && let CriticalPathOutcome::Checked { ref violations, .. } = report.critical_path
        {
            assert!(
                violations.is_empty(),
                "D-6 critical-path check failed on `{}`:\n{}",
                root.display(),
                report.format_summary()
            );
        }

        assert!(
            report.registries_ok(),
            "D-6/D-10/D-17 doctrine check failed on `{}`:\n{}",
            root.display(),
            report.format_summary()
        );
    }
}

// ============================================================================
// 9. Doctrine D-4 & D-9 checks (`N10a-05`)
// ============================================================================

mod doctrine_structure_tests {
    use super::*;
    use std::collections::BTreeMap;

    use frob_conformance::compendium::rat::{r, ri};
    use frob_conformance::constructions::parse_constructions_bytes;
    use frob_conformance::counterexamples::{SeedFindings, SeedMap};
    use frob_conformance::doctrine::d4_d9::{
        D4D9Context, D4D9Finding, D4D9Hashes, D4D9Options, D4D9Reason, GeneratorAuditStatus,
        NamedExampleStatus, PinnedRelationStatus, TestSymbolIndex, check_d4_d9,
        check_d9_append_only, check_d9_new_rule_hook, check_structure_tree,
        evaluate_d9_four_examples, generate_relation_stubs, parse_decision_records_bytes,
        render_generated_relations_toml, write_doctrine_structure_receipt,
    };
    use frob_core::testkit::registry::{Counterexamples, Relations};

    fn has_d4d9_reason(findings: &[D4D9Finding], reason: D4D9Reason) -> bool {
        findings.iter().any(|f| f.reason == reason)
    }

    fn write_synthetic_contract(dir: &std::path::Path, rel: &str, rows_md: &str) {
        let path = dir.join(rel);
        if let Some(p) = path.parent() {
            fs::create_dir_all(p).expect("mkdir contract parent");
        }
        let doc = format!(
            "# synthetic\n\
             ## 1. Object and definitions\nSynthetic object.\n\n\
             ## 2. What it replaces and the payoff\nSynthetic payoff.\n\n\
             ## 3. Conventions fixed\nSynthetic conventions.\n\n\
             ## 4. Statements\n\n\
             | id | kind | statement | proof class | route and checker | test | negative control |\n\
             |---|---|---|---|---|---|---|\n\
             {rows_md}\n\n\
             ## 5. Formulas\nSynthetic.\n\n\
             ## 6. Fixtures and known answers\nSynthetic.\n\n\
             ## 7. Failure cases, refusals and the retirement condition\nSynthetic.\n\n\
             ## 8. What it does not claim\nSynthetic.\n\n\
             ## 9. Foundations\nSynthetic.\n\n\
             ## 10. Implementation map\nSynthetic.\n"
        );
        fs::write(&path, doc).expect("write synthetic contract");
    }

    fn synthetic_constructions_toml(
        rows_toml: &str,
    ) -> frob_conformance::constructions::ConstructionRegister {
        let raw = format!("# synthetic\nschema = \"frob.constructions/1\"\n\n{rows_toml}\n");
        parse_constructions_bytes(raw.as_bytes(), "synthetic_constructions.toml")
            .expect("parse synthetic constructions")
    }

    fn synthetic_construction_entry(id: &str, contract: &str, gate: &str) -> String {
        let gates_field = if gate.is_empty() {
            "[]".to_owned()
        } else {
            format!("[\"{gate}\"]")
        };
        format!(
            "[[construction]]\n\
             id = \"{id}\"\n\
             title = \"Synthetic {id}\"\n\
             tier = [\"S\"]\n\
             chapters = [\"13\"]\n\
             crates = [\"frob-lie\"]\n\
             contract = \"{contract}\"\n\
             status = \"active\"\n\
             rust_type = \"frob_core::id::Blake3\"\n\
             verb = \"doctor\"\n\
             failing_test = {{ test = \"s1_ok\", control = \"\" }}\n\
             payoff = {{ gate = \"{gate}\", measured = \"\", by = \"\" }}\n\
             statements = []\n\
             known_answers = []\n\
             cards = []\n\
             gates = {gates_field}\n\
             pilot = []\n\
             generic_comparator = \"\"\n\
             retired_when = \"\"\n"
        )
    }

    fn synthetic_gate_toml(gate_id: &str, milestone: &str) -> GateRegistry {
        let raw = format!(
            "# synthetic\n\
             schema = \"frob.gates/1\"\n\n\
             [[gate]]\n\
             id = \"{gate_id}\"\n\
             claim = \"known-answer\"\n\
             claim_id = \"{gate_id}\"\n\
             section = \"10\"\n\
             threshold = \"synthetic\"\n\
             milestone = \"{milestone}\"\n\
             tier = [\"G0:host\"]\n\
             controls = [\"NC-0901\"]\n\n\
             [[gate.part]]\n\
             milestone = \"{milestone}\"\n\
             status = \"not-run\"\n\
             measured = \"\"\n\
             evidence = []\n\
             recorded = {{ date = \"\", session = \"\", implemented_by = \"\" }}\n"
        );
        GateRegistry::parse_str(&raw, GATES_PATH).expect("parse synthetic gate")
    }

    fn synthetic_controls_toml(entries: &str) -> Controls {
        let raw = format!("# synthetic\nschema = \"frob.gauntlet.controls/1\"\n\n{entries}\n");
        Controls::parse_str(&raw, "synthetic_controls.toml").expect("parse synthetic controls")
    }

    fn synthetic_control_entry(
        id: &str,
        seed: &str,
        gate: &str,
        caught: bool,
        due: &str,
    ) -> String {
        let gate_arr = if gate.is_empty() {
            "[]".to_owned()
        } else {
            format!("[\"{gate}\"]")
        };
        let last_seen = if caught {
            "last_seen = { caught = true, session = \"sess-syn\", date = \"2026-12-19\" }\n"
        } else {
            "last_seen = { caught = false, session = \"sess-syn\", date = \"2026-12-19\" }\n"
        };
        format!(
            "[[control]]\n\
             id = \"{id}\"\n\
             seed = \"{seed}\"\n\
             gate = {gate_arr}\n\
             kind = \"planted-input\"\n\
             target = \"frob-conformance::doctrine::d4_d9\"\n\
             defect = \"synthetic defect\"\n\
             expect = \"fails with expected reason\"\n\
             {last_seen}\
             fixture = \"fixtures/gauntlet/v0_empty_controls.toml\"\n\
             due = \"{due}\"\n\
             state = \"runnable\"\n"
        )
    }

    fn synthetic_relations_toml(entries: &str) -> Relations {
        let raw = format!("# synthetic\nschema = \"frob.gauntlet.relations/1\"\n\n{entries}\n");
        Relations::parse_str(&raw, "synthetic_relations.toml").expect("parse synthetic relations")
    }

    fn synthetic_cx_toml(entries: &str) -> Counterexamples {
        let raw =
            format!("# synthetic\nschema = \"frob.gauntlet.counterexamples/1\"\n\n{entries}\n");
        Counterexamples::parse_str(&raw, "synthetic_cx.toml").expect("parse synthetic cx")
    }

    #[test]
    fn d4_statement_has_test_and_control() {
        let dir = scratch_dir("d4-stmt-test-ctrl");
        write_synthetic_contract(
            &dir,
            "docs/math/C-01.md",
            "| C-01.S1 | verdict | Synthetic verdict | Tested | route | `s1_real_test` | NC-0901 |",
        );
        let cons = synthetic_constructions_toml(&synthetic_construction_entry(
            "C-01",
            "docs/math/C-01.md",
            "GATE-SYN-01",
        ));
        let gates = synthetic_gate_toml("GATE-SYN-01", "M1");
        let controls_ok = synthetic_controls_toml(&synthetic_control_entry(
            "NC-0901",
            "C-01",
            "GATE-SYN-01",
            true,
            "M1",
        ));
        let rels = Relations::default();
        let cxs = Counterexamples::default();
        let smap = SeedMap::default();
        let sfind = SeedFindings::default();
        let idx_ok = TestSymbolIndex::from_names(["s1_real_test"]);
        let opts = D4D9Options::synthetic(1);

        // 1. Valid case passes.
        let rep = check_d4_d9(
            &dir,
            &D4D9Context {
                constructions: &cons,
                gates: &gates,
                controls: &controls_ok,
                relations: &rels,
                counterexamples: &cxs,
                seed_map: &smap,
                seed_findings: &sfind,
                decisions: &[],
                test_index: &idx_ok,
            },
            &opts,
            D4D9Hashes::default(),
        );
        assert!(rep.is_ok(), "valid case must pass: {:?}", rep.d4_findings);

        // 2. Missing test fails naming C-01.S1.
        let idx_missing = TestSymbolIndex::default();
        let rep_no_test = check_d4_d9(
            &dir,
            &D4D9Context {
                constructions: &cons,
                gates: &gates,
                controls: &controls_ok,
                relations: &rels,
                counterexamples: &cxs,
                seed_map: &smap,
                seed_findings: &sfind,
                decisions: &[],
                test_index: &idx_missing,
            },
            &opts,
            D4D9Hashes::default(),
        );
        assert!(has_d4d9_reason(
            &rep_no_test.d4_findings,
            D4D9Reason::D4StatementTestMissing
        ));
        assert!(
            rep_no_test
                .d4_findings
                .iter()
                .any(|f| f.subject == "C-01.S1")
        );

        // 3. Missing control fails naming C-01.S1.
        let controls_empty = Controls::default();
        let rep_no_ctrl = check_d4_d9(
            &dir,
            &D4D9Context {
                constructions: &cons,
                gates: &gates,
                controls: &controls_empty,
                relations: &rels,
                counterexamples: &cxs,
                seed_map: &smap,
                seed_findings: &sfind,
                decisions: &[],
                test_index: &idx_ok,
            },
            &opts,
            D4D9Hashes::default(),
        );
        assert!(has_d4d9_reason(
            &rep_no_ctrl.d4_findings,
            D4D9Reason::D4StatementControlMissing
        ));
        assert!(
            rep_no_ctrl
                .d4_findings
                .iter()
                .any(|f| f.subject == "C-01.S1")
        );

        // 4. Uncaught control fails naming C-01.S1.
        let controls_uncaught = synthetic_controls_toml(&synthetic_control_entry(
            "NC-0901",
            "C-01",
            "GATE-SYN-01",
            false,
            "M1",
        ));
        let rep_uncaught = check_d4_d9(
            &dir,
            &D4D9Context {
                constructions: &cons,
                gates: &gates,
                controls: &controls_uncaught,
                relations: &rels,
                counterexamples: &cxs,
                seed_map: &smap,
                seed_findings: &sfind,
                decisions: &[],
                test_index: &idx_ok,
            },
            &opts,
            D4D9Hashes::default(),
        );
        assert!(has_d4d9_reason(
            &rep_uncaught.d4_findings,
            D4D9Reason::D4StatementControlUncaught
        ));
        assert!(
            rep_uncaught
                .d4_findings
                .iter()
                .any(|f| f.subject == "C-01.S1")
        );

        // 5. Control with empty gate fails naming NC-0901.
        let controls_nogate =
            synthetic_controls_toml(&synthetic_control_entry("NC-0901", "C-01", "", true, "M1"));
        let rep_nogate = check_d4_d9(
            &dir,
            &D4D9Context {
                constructions: &cons,
                gates: &gates,
                controls: &controls_nogate,
                relations: &rels,
                counterexamples: &cxs,
                seed_map: &smap,
                seed_findings: &sfind,
                decisions: &[],
                test_index: &idx_ok,
            },
            &opts,
            D4D9Hashes::default(),
        );
        assert!(has_d4d9_reason(
            &rep_nogate.d9_findings,
            D4D9Reason::D9ControlWithoutGate
        ));
        assert!(
            rep_nogate
                .d9_findings
                .iter()
                .any(|f| f.subject == "NC-0901")
        );
    }

    #[test]
    fn d4_structure_has_relation() {
        let dir = scratch_dir("d4-structure-rel");
        write_synthetic_contract(
            &dir,
            "docs/math/C-05.md",
            "| C-05.S1 | conservation | Energy conserved | Tested | route | `s1_energy` | NC-0901 |\n\
             | C-05.S2 | enumeration | Finite table enumeration | Tested | route | `s2_enum` | NC-0901 |",
        );
        let cons = synthetic_constructions_toml(&synthetic_construction_entry(
            "C-05",
            "docs/math/C-05.md",
            "GATE-SYN-05",
        ));
        let gates = synthetic_gate_toml("GATE-SYN-05", "M1");
        let controls = synthetic_controls_toml(&synthetic_control_entry(
            "NC-0901",
            "C-05",
            "GATE-SYN-05",
            true,
            "M1",
        ));
        let rels_empty = Relations::default();
        let cxs = Counterexamples::default();
        let smap = SeedMap::default();
        let sfind = SeedFindings::default();
        let idx = TestSymbolIndex::from_names(["s1_energy", "s2_enum"]);

        // At M2 with no relation: conservation fails naming C-05.S1; enumeration does NOT fail.
        let rep = check_d4_d9(
            &dir,
            &D4D9Context {
                constructions: &cons,
                gates: &gates,
                controls: &controls,
                relations: &rels_empty,
                counterexamples: &cxs,
                seed_map: &smap,
                seed_findings: &sfind,
                decisions: &[],
                test_index: &idx,
            },
            &D4D9Options::synthetic(2),
            D4D9Hashes::default(),
        );
        assert!(has_d4d9_reason(
            &rep.d4_findings,
            D4D9Reason::D4StructureMissingRelation
        ));
        assert!(rep.d4_findings.iter().any(|f| f.subject == "C-05.S1"));
        assert!(!rep.d4_findings.iter().any(|f| f.subject == "C-05.S2"));

        // An enumeration-only contract passes at M2 without any relation.
        write_synthetic_contract(
            &dir,
            "docs/math/C-05.md",
            "| C-05.S2 | enumeration | Finite table enumeration | Tested | route | `s2_enum` | NC-0901 |",
        );
        let rep_enum = check_d4_d9(
            &dir,
            &D4D9Context {
                constructions: &cons,
                gates: &gates,
                controls: &controls,
                relations: &rels_empty,
                counterexamples: &cxs,
                seed_map: &smap,
                seed_findings: &sfind,
                decisions: &[],
                test_index: &idx,
            },
            &D4D9Options::synthetic(2),
            D4D9Hashes::default(),
        );
        assert!(
            rep_enum.is_ok(),
            "enumeration-only contract should pass without relation: {:?}",
            rep_enum.d4_findings
        );
    }

    #[test]
    fn d4_generator_deterministic() {
        let root = real_workspace_root();
        let cons = load_constructions(&root).expect("load committed constructions");
        let stubs_a = generate_relation_stubs(&root, &cons);
        let stubs_b = generate_relation_stubs(&root, &cons);
        assert_eq!(stubs_a, stubs_b, "generator stubs must be D0 deterministic");
        assert!(
            !stubs_a.is_empty(),
            "active contracts must yield at least one relation stub"
        );
        let toml_a = render_generated_relations_toml(&stubs_a);
        let toml_b = render_generated_relations_toml(&stubs_b);
        assert_eq!(
            toml_a, toml_b,
            "rendered generated relations must match byte-for-byte"
        );
        assert!(toml_a.contains("generated_from = \""));
    }

    #[test]
    fn d4_relation_grace() {
        let dir = scratch_dir("d4-rel-grace");
        write_synthetic_contract(
            &dir,
            "docs/math/C-09.md",
            "| C-09.S1 | symmetry | Equivariance under mechanical group | Tested | route | `s1_sym` | NC-0901 |",
        );
        let cons = synthetic_constructions_toml(&synthetic_construction_entry(
            "C-09",
            "docs/math/C-09.md",
            "GATE-SYN-09",
        ));
        let gates = synthetic_gate_toml("GATE-SYN-09", "M1");
        let controls = synthetic_controls_toml(&synthetic_control_entry(
            "NC-0901",
            "C-09",
            "GATE-SYN-09",
            true,
            "M1",
        ));
        let idx = TestSymbolIndex::from_names(["s1_sym"]);
        let cxs = Counterexamples::default();
        let smap = SeedMap::default();
        let sfind = SeedFindings::default();

        // 1. Symmetry statement of an M1 construction with no relation: pending at M1, fails at M2.
        let rep_m1 = check_d4_d9(
            &dir,
            &D4D9Context {
                constructions: &cons,
                gates: &gates,
                controls: &controls,
                relations: &Relations::default(),
                counterexamples: &cxs,
                seed_map: &smap,
                seed_findings: &sfind,
                decisions: &[],
                test_index: &idx,
            },
            &D4D9Options::synthetic(1),
            D4D9Hashes::default(),
        );
        assert!(
            rep_m1.is_ok(),
            "missing relation must be pending at M1: {:?}",
            rep_m1.d4_findings
        );
        assert_eq!(rep_m1.coverage[0].relations_pending, 1);

        let rep_m2 = check_d4_d9(
            &dir,
            &D4D9Context {
                constructions: &cons,
                gates: &gates,
                controls: &controls,
                relations: &Relations::default(),
                counterexamples: &cxs,
                seed_map: &smap,
                seed_findings: &sfind,
                decisions: &[],
                test_index: &idx,
            },
            &D4D9Options::synthetic(2),
            D4D9Hashes::default(),
        );
        assert!(has_d4d9_reason(
            &rep_m2.d4_findings,
            D4D9Reason::D4StructureMissingRelation
        ));

        // 2. Pinned MR-C01 present at M2 with valid mutation passes; empty mutation fails;
        //    MR-38 with C-14 passes as C-14's relation; MR-38 without C-14 fails naming MR-38.
        let mut opts_pinned = D4D9Options::synthetic(2);
        opts_pinned.check_pinned_relations = true;
        // Restrict due override so only MR-C01 and MR-38 are due at M2 (others at M3 for this focused test).
        for id in [
            "MR-C02", "MR-C03", "MR-C04", "MR-C05", "MR-C11", "MR-41", "MR-14", "MR-28", "MR-25",
        ] {
            opts_pinned.pinned_due_overrides.insert(id.to_owned(), 3);
        }

        let rels_ok = synthetic_relations_toml(
            r#"
[[relation]]
id = "MR-C01"
statement = "Symmetry equivariance."
source = ["C-09"]
sites = ["host"]
compare = "bits"
mutation = { name = "limb-labels", text = "Omit limb permutation.", control = "NC-0577", feature = "nc-0577" }
entry = "mr:MR-C01"
owner = "§13"
due = "M2"

[[relation]]
id = "MR-38"
statement = "Class-E rewrite changes no bit."
source = ["C-14", "INV-SPARK-09"]
sites = ["host"]
compare = "bits"
mutation = { name = "reassoc-class-e", text = "File a reassociation as class E.", control = "NC-0620", feature = "nc-0620" }
entry = "mr:MR-38"
owner = "§21"
due = "M2"
"#,
        );
        let rep_ok = check_d4_d9(
            &dir,
            &D4D9Context {
                constructions: &cons,
                gates: &gates,
                controls: &controls,
                relations: &rels_ok,
                counterexamples: &cxs,
                seed_map: &smap,
                seed_findings: &sfind,
                decisions: &[],
                test_index: &idx,
            },
            &opts_pinned,
            D4D9Hashes::default(),
        );
        assert!(
            rep_ok.is_ok(),
            "pinned MR-C01 + MR-38 with C-14 must pass: {:?}",
            rep_ok.d4_findings
        );
        assert!(matches!(
            rep_ok.pinned_relations.get("MR-C01"),
            Some(PinnedRelationStatus::Present { .. })
        ));
        assert!(matches!(
            rep_ok.pinned_relations.get("MR-38"),
            Some(PinnedRelationStatus::Present { .. })
        ));

        // MR-C01 with empty mutation fails naming MR-C01.
        let rels_empty_mut = synthetic_relations_toml(
            r#"
[[relation]]
id = "MR-C01"
statement = "Symmetry equivariance."
source = ["C-09"]
sites = ["host"]
compare = "bits"
mutation = []
entry = "mr:MR-C01"
owner = "§13"
due = "M2"

[[relation]]
id = "MR-38"
statement = "Class-E rewrite changes no bit."
source = ["C-14", "INV-SPARK-09"]
sites = ["host"]
compare = "bits"
mutation = { name = "reassoc-class-e", text = "File a reassociation as class E.", control = "NC-0620", feature = "nc-0620" }
entry = "mr:MR-38"
owner = "§21"
due = "M2"
"#,
        );
        let rep_empty_mut = check_d4_d9(
            &dir,
            &D4D9Context {
                constructions: &cons,
                gates: &gates,
                controls: &controls,
                relations: &rels_empty_mut,
                counterexamples: &cxs,
                seed_map: &smap,
                seed_findings: &sfind,
                decisions: &[],
                test_index: &idx,
            },
            &opts_pinned,
            D4D9Hashes::default(),
        );
        assert!(has_d4d9_reason(
            &rep_empty_mut.d4_findings,
            D4D9Reason::D4RelationMissingMutation
        ));
        assert!(
            rep_empty_mut
                .d4_findings
                .iter()
                .any(|f| f.subject == "MR-C01")
        );

        // MR-38 with C-14 removed from source fails naming MR-38.
        let rels_bad_src = synthetic_relations_toml(
            r#"
[[relation]]
id = "MR-C01"
statement = "Symmetry equivariance."
source = ["C-09"]
sites = ["host"]
compare = "bits"
mutation = { name = "limb-labels", text = "Omit limb permutation.", control = "NC-0577", feature = "nc-0577" }
entry = "mr:MR-C01"
owner = "§13"
due = "M2"

[[relation]]
id = "MR-38"
statement = "Class-E rewrite changes no bit."
source = ["INV-SPARK-09"]
sites = ["host"]
compare = "bits"
mutation = { name = "reassoc-class-e", text = "File a reassociation as class E.", control = "NC-0620", feature = "nc-0620" }
entry = "mr:MR-38"
owner = "§21"
due = "M2"
"#,
        );
        let rep_bad_src = check_d4_d9(
            &dir,
            &D4D9Context {
                constructions: &cons,
                gates: &gates,
                controls: &controls,
                relations: &rels_bad_src,
                counterexamples: &cxs,
                seed_map: &smap,
                seed_findings: &sfind,
                decisions: &[],
                test_index: &idx,
            },
            &opts_pinned,
            D4D9Hashes::default(),
        );
        assert!(has_d4d9_reason(
            &rep_bad_src.d4_findings,
            D4D9Reason::D4PinnedRelationWrongSource
        ));
        assert!(rep_bad_src.d4_findings.iter().any(|f| f.subject == "MR-38"));

        // Pinned C-09 record MR-C01 made due at M1 and then removed fails naming MR-C01 (AC2).
        let mut opts_m1_removed = D4D9Options::synthetic(1);
        opts_m1_removed.check_pinned_relations = true;
        opts_m1_removed
            .pinned_due_overrides
            .insert("MR-C01".to_owned(), 1);
        let rep_removed = check_d4_d9(
            &dir,
            &D4D9Context {
                constructions: &cons,
                gates: &gates,
                controls: &controls,
                relations: &Relations::default(),
                counterexamples: &cxs,
                seed_map: &smap,
                seed_findings: &sfind,
                decisions: &[],
                test_index: &idx,
            },
            &opts_m1_removed,
            D4D9Hashes::default(),
        );
        assert!(has_d4d9_reason(
            &rep_removed.d4_findings,
            D4D9Reason::D4PinnedRelationMissing
        ));
        assert!(
            rep_removed
                .d4_findings
                .iter()
                .any(|f| f.subject == "MR-C01")
        );
    }

    #[test]
    fn d4_generated_from_resolves() {
        let dir = scratch_dir("d4-gen-from");
        write_synthetic_contract(
            &dir,
            "docs/math/C-09.md",
            "| C-09.S2 | symmetry | Mass matrix equivariance | Tested | route | `s2_mass` | NC-0901 |",
        );
        let cons = synthetic_constructions_toml(&synthetic_construction_entry(
            "C-09",
            "docs/math/C-09.md",
            "GATE-SYN-09",
        ));
        let gates = synthetic_gate_toml("GATE-SYN-09", "M1");
        let controls = synthetic_controls_toml(&synthetic_control_entry(
            "NC-0901",
            "C-09",
            "GATE-SYN-09",
            true,
            "M1",
        ));
        let idx = TestSymbolIndex::from_names(["s2_mass"]);
        let cxs = Counterexamples::default();
        let smap = SeedMap::default();
        let sfind = SeedFindings::default();

        // 1. Empty relations.toml reports Pending, never Checked/pass (AC5).
        let rep_empty = check_d4_d9(
            &dir,
            &D4D9Context {
                constructions: &cons,
                gates: &gates,
                controls: &controls,
                relations: &Relations::default(),
                counterexamples: &cxs,
                seed_map: &smap,
                seed_findings: &sfind,
                decisions: &[],
                test_index: &idx,
            },
            &D4D9Options::synthetic(1),
            D4D9Hashes::default(),
        );
        assert_eq!(rep_empty.generator_status, GeneratorAuditStatus::Pending);

        // 2. Valid `generated_from = "C-09.S2"` counted as generated; record without field counted as hand-written.
        let rels_valid = synthetic_relations_toml(
            r#"
[[relation]]
id = "MR-C01"
statement = "Mass matrix equivariance."
source = ["C-09"]
sites = ["host"]
compare = "bits"
mutation = { name = "m1", text = "d1", control = "NC-0901", feature = "nc-0901" }
entry = "mr:MR-C01"
owner = "§13"
due = "M2"
generated_from = "C-09.S2"

[[relation]]
id = "MR-C02"
statement = "Hand-written horizontal invariance."
source = ["C-09"]
sites = ["host"]
compare = "bits"
mutation = { name = "m2", text = "d2", control = "NC-0901", feature = "nc-0901" }
entry = "mr:MR-C02"
owner = "§20"
due = "M2"
"#,
        );
        let rep_valid = check_d4_d9(
            &dir,
            &D4D9Context {
                constructions: &cons,
                gates: &gates,
                controls: &controls,
                relations: &rels_valid,
                counterexamples: &cxs,
                seed_map: &smap,
                seed_findings: &sfind,
                decisions: &[],
                test_index: &idx,
            },
            &D4D9Options::synthetic(2),
            D4D9Hashes::default(),
        );
        assert!(rep_valid.is_ok(), "{:?}", rep_valid.d4_findings);
        assert_eq!(
            rep_valid.generator_status,
            GeneratorAuditStatus::Checked {
                total_records: 2,
                generated_total: 1,
                hand_written_total: 1,
                generated_per_construction: BTreeMap::from([("C-09".to_owned(), 1)]),
                hand_written_per_construction: BTreeMap::from([("C-09".to_owned(), 1)]),
            }
        );

        // 3. Planted `generated_from = "C-09.S99"` fails naming MR-C01.
        let rels_bad = synthetic_relations_toml(
            r#"
[[relation]]
id = "MR-C01"
statement = "Invalid origin."
source = ["C-09"]
sites = ["host"]
compare = "bits"
mutation = { name = "m1", text = "d1", control = "NC-0901", feature = "nc-0901" }
entry = "mr:MR-C01"
owner = "§13"
due = "M2"
generated_from = "C-09.S99"
"#,
        );
        let rep_bad = check_d4_d9(
            &dir,
            &D4D9Context {
                constructions: &cons,
                gates: &gates,
                controls: &controls,
                relations: &rels_bad,
                counterexamples: &cxs,
                seed_map: &smap,
                seed_findings: &sfind,
                decisions: &[],
                test_index: &idx,
            },
            &D4D9Options::synthetic(2),
            D4D9Hashes::default(),
        );
        assert!(has_d4d9_reason(
            &rep_bad.d4_findings,
            D4D9Reason::D4InvalidGeneratedFrom
        ));
        assert!(
            rep_bad
                .d4_findings
                .iter()
                .any(|f| f.subject == "MR-C01" && f.detail.contains("C-09.S99"))
        );
    }

    #[test]
    fn d9_four_examples() {
        let res = evaluate_d9_four_examples();

        // Example 1 (CX-023, KA-049/KA-050): torques (-3, -3) vs shortcut (0, 0),
        // velocity (-0.03, 0.08), power -0.3 W by both computations.
        assert_eq!(res.jacobian_true_torques, [ri(-3), ri(-3)]);
        assert_eq!(res.jacobian_shortcut_torques, [ri(0), ri(0)]);
        assert_ne!(res.jacobian_true_torques, res.jacobian_shortcut_torques);
        assert_eq!(res.jacobian_tool_velocity, [r(-3, 100), r(8, 100)]);
        assert_eq!(res.jacobian_power_task, r(-3, 10));
        assert_eq!(res.jacobian_power_joint, r(-3, 10));
        assert_eq!(res.jacobian_power_task, res.jacobian_power_joint);

        // Example 2 (CX-074, KA-155): unconstrained (1.25, 0.25), clipped (1, 0.25) violates 1.5,
        // exact breakpoint answer (1, 0.5) satisfies 1.5.
        assert_eq!(res.proj_unconstrained, [r(5, 4), r(1, 4)]);
        assert_eq!(res.proj_clipped, [ri(1), r(1, 4)]);
        assert_eq!(res.proj_clipped_lhs, r(5, 4));
        assert!(res.proj_clipped_lhs < res.proj_rhs);
        assert_eq!(res.proj_breakpoint, [ri(1), r(1, 2)]);
        assert_eq!(res.proj_breakpoint_lhs, res.proj_rhs);
        assert_ne!(res.proj_breakpoint, res.proj_clipped);

        // Example 3 (CX-051, KA-105): docking with late packet, strict inclusion F(V) ⊊ ⋂ F({w}).
        assert_eq!(res.docking_grid_size, 729);
        assert!(res.docking_feasible_gain1 > 0);
        assert!(res.docking_feasible_gain2 > 0);
        assert_eq!(res.docking_feasible_joint, 0);
        assert!(res.docking_shortcut_claims_feasible);

        // Example 4 (CX-048, KA-114): pairwise non-empty, triple empty (Farkas gap 1/3), 2 labels.
        assert_eq!(res.pairwise_s1_s2_witness, [r(2, 3), r(2, 3)]);
        assert_eq!(res.pairwise_s1_s3_witness, [r(2, 3), r(1, 3)]);
        assert_eq!(res.pairwise_s2_s3_witness, [r(1, 3), r(2, 3)]);
        assert_eq!(res.pairwise_triple_farkas_gap, r(1, 3));
        assert_eq!(res.pairwise_min_labels, 2);
        assert!(res.pairwise_shortcut_claims_one_label);

        // AC3: scratch check where C-04 is due at M1 and CX-023's control is removed fails naming CX-023.
        let dir = scratch_dir("d9-cx023-removed");
        let cons =
            synthetic_constructions_toml(&synthetic_construction_entry("C-04", "", "GATE-SYN-04"));
        let gates = synthetic_gate_toml("GATE-SYN-04", "M1");
        let cxs = synthetic_cx_toml(
            r#"
[[cx]]
id = "CX-023"
shortcut = "Lower three rows of space Jacobian"
case = "2R planar chain"
numeric = true
plan_case = "numbers"
rule = "Use point Jacobian"
rule_ids = ["C-04"]
defined_in = "C-04"
label = "DESIGN"
control_kind = "mutation"
plant = "SPEC-C-04:cx-023"

[[cx]]
id = "CX-048"
shortcut = "Pairwise as joint"
case = "Three sets"
numeric = true
plan_case = "numbers"
rule = "Joint check"
rule_ids = ["C-18"]
defined_in = "C-18"
label = "DESIGN"
control_kind = "mutation"
plant = "SPEC-C-18:cx-048"

[[cx]]
id = "CX-051"
shortcut = "Per-world intersection"
case = "Docking"
numeric = true
plan_case = "numbers"
rule = "Causal policy"
rule_ids = ["C-19"]
defined_in = "C-19"
label = "DESIGN"
control_kind = "mutation"
plant = "N10b-09:cx-051"

[[cx]]
id = "CX-074"
shortcut = "Project then clip"
case = "Box constraint"
numeric = true
plan_case = "numbers"
rule = "Breakpoint method"
rule_ids = ["C-31"]
defined_in = "C-31"
label = "DESIGN"
control_kind = "mutation"
plant = "N10c-02:project_then_clip"
"#,
        );
        let mut opts = D4D9Options::synthetic(1);
        opts.check_named_examples = true;
        let rep = check_d4_d9(
            &dir,
            &D4D9Context {
                constructions: &cons,
                gates: &gates,
                controls: &Controls::default(),
                relations: &Relations::default(),
                counterexamples: &cxs,
                seed_map: &SeedMap::default(),
                seed_findings: &SeedFindings::default(),
                decisions: &[],
                test_index: &TestSymbolIndex::default(),
            },
            &opts,
            D4D9Hashes::default(),
        );
        assert!(has_d4d9_reason(
            &rep.d9_findings,
            D4D9Reason::D9CounterexampleWithoutControl
        ));
        assert!(rep.d9_findings.iter().any(|f| f.subject == "CX-023"));
        assert!(matches!(
            rep.named_examples.get("CX-023"),
            Some(NamedExampleStatus::Failed { .. })
        ));
        assert!(matches!(
            rep.named_examples.get("CX-048"),
            Some(NamedExampleStatus::Pending { .. })
        ));
    }

    #[test]
    fn d9_cx_join_for_constructions() {
        let dir = scratch_dir("d9-cx-join");
        let cons =
            synthetic_constructions_toml(&synthetic_construction_entry("C-04", "", "GATE-SYN-04"));
        let gates = synthetic_gate_toml("GATE-SYN-04", "M1");
        let cxs = synthetic_cx_toml(
            r#"
[[cx]]
id = "CX-023"
shortcut = "Lower three rows"
case = "2R chain"
numeric = true
plan_case = "numbers"
rule = "Point Jacobian"
rule_ids = ["C-04"]
defined_in = "C-04"
label = "DESIGN"
control_kind = "mutation"
plant = "SPEC-C-04:cx-023"

[[cx]]
id = "CX-024"
shortcut = "Unmatched shortcut"
case = "Synthetic case"
numeric = true
plan_case = "numbers"
rule = "Synthetic rule"
rule_ids = ["C-04"]
defined_in = "C-04"
label = "DESIGN"
control_kind = "mutation"
plant = "SPEC-C-04:cx-024"
"#,
        );
        let controls_partial = synthetic_controls_toml(&synthetic_control_entry(
            "NC-0910",
            "CX-023",
            "GATE-SYN-04",
            true,
            "M1",
        ));
        let rep = check_d4_d9(
            &dir,
            &D4D9Context {
                constructions: &cons,
                gates: &gates,
                controls: &controls_partial,
                relations: &Relations::default(),
                counterexamples: &cxs,
                seed_map: &SeedMap::default(),
                seed_findings: &SeedFindings::default(),
                decisions: &[],
                test_index: &TestSymbolIndex::default(),
            },
            &D4D9Options::synthetic(1),
            D4D9Hashes::default(),
        );
        assert!(has_d4d9_reason(
            &rep.d9_findings,
            D4D9Reason::D9CounterexampleWithoutControl
        ));
        assert!(rep.d9_findings.iter().any(|f| f.subject == "CX-024"));
        assert!(!rep.d9_findings.iter().any(|f| f.subject == "CX-023"));
    }

    #[test]
    fn d9_new_rule_hook() {
        let cxs = synthetic_cx_toml(
            r#"
[[cx]]
id = "CX-023"
shortcut = "Lower three rows"
case = "2R chain"
numeric = true
plan_case = "numbers"
rule = "Point Jacobian"
rule_ids = ["C-04"]
defined_in = "C-04"
label = "DESIGN"
control_kind = "mutation"
plant = "SPEC-C-04:cx-023"
"#,
        );
        let raw_ok = r#"
schema = "frob.decisions/1"

[[decision]]
id = "ADR-SYN-OK"
doc = "docs/adr/ADR-SYN-OK.md"
status = "accepted"
tags = ["forbids-shortcut"]
counterexamples = ["CX-023"]

[[decision]]
id = "ADR-SYN-UNTAGGED"
doc = "docs/adr/ADR-SYN-UNTAGGED.md"
status = "accepted"
"#;
        let dec_ok = parse_decision_records_bytes(raw_ok.as_bytes(), "decisions.toml")
            .expect("parse ok decisions");
        assert!(check_d9_new_rule_hook(&dec_ok, &cxs).is_empty());

        let raw_bad = r#"
schema = "frob.decisions/1"

[[decision]]
id = "ADR-SYN-MISSING-CX"
doc = "docs/adr/ADR-SYN-MISSING-CX.md"
status = "accepted"
tags = ["forbids-shortcut"]
enforcement = ["GATE-SYN-01"]
"#;
        let dec_bad = parse_decision_records_bytes(raw_bad.as_bytes(), "decisions.toml")
            .expect("parse bad decisions");
        let findings = check_d9_new_rule_hook(&dec_bad, &cxs);
        assert!(has_d4d9_reason(
            &findings,
            D4D9Reason::D9ForbidsShortcutMissingCx
        ));
        assert!(findings.iter().any(|f| f.subject == "ADR-SYN-MISSING-CX"));
    }

    #[test]
    fn d9_append_only() {
        let base = synthetic_cx_toml(
            r#"
[[cx]]
id = "CX-023"
shortcut = "Lower three rows"
case = "2R chain"
numeric = true
plan_case = "numbers"
rule = "Point Jacobian"
rule_ids = ["C-04"]
defined_in = "C-04"
label = "DESIGN"
control_kind = "mutation"
plant = "SPEC-C-04:cx-023"
"#,
        );
        // Appending CX-024 passes.
        let appended = synthetic_cx_toml(
            r#"
[[cx]]
id = "CX-023"
shortcut = "Lower three rows"
case = "2R chain"
numeric = true
plan_case = "numbers"
rule = "Point Jacobian"
rule_ids = ["C-04"]
defined_in = "C-04"
label = "DESIGN"
control_kind = "mutation"
plant = "SPEC-C-04:cx-023"

[[cx]]
id = "CX-024"
shortcut = "Another shortcut"
case = "Case 2"
numeric = true
plan_case = "numbers"
rule = "Rule 2"
rule_ids = ["C-04"]
defined_in = "C-04"
label = "DESIGN"
control_kind = "mutation"
plant = "SPEC-C-04:cx-024"
"#,
        );
        assert!(check_d9_append_only(&base, &appended).is_empty());

        // Reusing/repurposing CX-023 fails with D9RenumberedCx.
        let reused = synthetic_cx_toml(
            r#"
[[cx]]
id = "CX-023"
shortcut = "Different repurposed shortcut"
case = "Other case"
numeric = true
plan_case = "numbers"
rule = "Other rule"
rule_ids = ["C-05"]
defined_in = "C-05"
label = "DESIGN"
control_kind = "mutation"
plant = "SPEC-C-05:other"
"#,
        );
        let findings_reused = check_d9_append_only(&base, &reused);
        assert!(has_d4d9_reason(
            &findings_reused,
            D4D9Reason::D9RenumberedCx
        ));
        assert!(findings_reused.iter().any(|f| f.subject == "CX-023"));

        // Renumbering CX-023 -> CX-024 (deleting CX-023) fails with D9RenumberedCx.
        let renumbered = synthetic_cx_toml(
            r#"
[[cx]]
id = "CX-024"
shortcut = "Lower three rows"
case = "2R chain"
numeric = true
plan_case = "numbers"
rule = "Point Jacobian"
rule_ids = ["C-04"]
defined_in = "C-04"
label = "DESIGN"
control_kind = "mutation"
plant = "SPEC-C-04:cx-023"
"#,
        );
        let findings_renum = check_d9_append_only(&base, &renumbered);
        assert!(has_d4d9_reason(&findings_renum, D4D9Reason::D9RenumberedCx));
        assert!(findings_renum.iter().any(|f| f.subject == "CX-023"));
    }

    #[test]
    fn d4_d9_committed_structure_and_coverage() {
        let t0 = Instant::now();
        let root = lint_root();
        let opts = D4D9Options::for_tree(&root);
        let report = check_structure_tree(&root, &opts).expect("D-4/D-9 tree load must succeed");

        print!("{}", report.format_summary());

        let receipts_dir = env::var_os("FROB_GAUNTLET_RECEIPTS_DIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| scratch_dir("doctrine-structure-receipts"));
        let session = env::var("FROB_SESSION_ID")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "g0-doctrine-structure".to_owned());
        let wall_ms = u64::try_from(t0.elapsed().as_millis()).unwrap_or(u64::MAX);

        let (receipt, receipt_path, receipt_hash) =
            write_doctrine_structure_receipt(&root, &receipts_dir, &report, wall_ms, &session)
                .expect("write G0 doctrine structure receipt");
        let (verified, verified_hash) =
            read_and_verify_receipt(&receipt_path).expect("verify G0 doctrine structure receipt");
        assert_eq!(verified, receipt);
        assert_eq!(verified_hash, receipt_hash);
        assert_eq!(verified.tier, Tier::G0Laws);
        assert!(!verified.commit.is_empty(), "receipt must name commit");

        println!("receipt: {}", receipt_path.display());

        assert!(
            report.is_ok(),
            "D-4/D-9 doctrine check failed on `{}`:\n{}",
            root.display(),
            report.format_summary()
        );
    }
}
