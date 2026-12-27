#![deny(unsafe_code)]

//! Unit tests for the known-answer registry (`N38a-12`, §38.6, Appendix M, `GATE-GAUNT-02`).
//!
//! Covers all 18 named unit tests from `N38a-12`'s test plan:
//! - `row_roundtrip`
//! - `ids_append_only`
//! - `eligibility_states`
//! - `fact_row_rerun_state`
//! - `boundary_is_not_control`
//! - `same_as_requires_same_fixture`
//! - `same_as_names_lower_row`
//! - `same_as_total_reported`
//! - `per_row_derivation_files`
//! - `conditional_on_exposed`
//! - `printed_value_kept`
//! - `plan_time_counts`
//! - `second_file_rejected`
//! - `slug_unique_and_optional`
//! - `safe_direction_optional`
//! - `late_row_without_number`
//! - `tier_counts_sum`
//! - `carried_items_mapped`

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::known_answers::{
    CARRIED_V02_COUNT, CarriedV02, Eligibility, PLAN_TIME_NO_CONTROL, PLAN_TIME_PRINTED_SAME_AS,
    PLAN_TIME_ROW_COUNT, PLAN_TIME_SEED_FIXTURE_PATH, PLAN_TIME_TIERS, PLAN_TIME_TO_SET,
    PRINTED_SAME_AS_PAIRS, ValidationOptions, assert_plan_time_counts, derivation_body_hash,
    diff_counts, format_row_toml, is_boundary_only, parse_and_validate, render_suite_markdown,
    run_cli, scan_second_files, select_due_keys, validate_ids_and_history, validate_rows,
};
use frob_conformance::pilots::PILOTS_PATH;
use frob_conformance::reasons::HarnessReason;
use frob_core::id::hash_blob;
use frob_core::testkit::registry::{KNOWN_ANSWERS_PATH, KnownAnswers, Safe};

static SCRATCH_COUNTER: AtomicU64 = AtomicU64::new(0);

fn scratch_dir(tag: &str) -> PathBuf {
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_nanos();
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "ka-n38a12-{tag}-{}-{n}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("resolve workspace root")
}

fn write_file(root: &Path, rel: &str, body: &str) {
    let full = root.join(rel);
    if let Some(parent) = full.parent() {
        fs::create_dir_all(parent).expect("mkdir parent");
    }
    fs::write(&full, body.as_bytes()).expect("write scratch file");
}

#[allow(clippy::too_many_arguments)]
fn minimal_row_toml(
    id: &str,
    fixture: &str,
    same_as: &str,
    case: &str,
    tol_toml: &str,
    ctrl_toml: &str,
    derivation: &str,
    label: &str,
    due: &str,
    printed: &str,
    slug: &str,
) -> String {
    format!(
        "\n[[ka]]\n\
        id = \"{id}\"\n\
        section = \"§20.16\"\n\
        owner = \"GATE-SENS-13\"\n\
        fixture = \"{fixture}\"\n\
        same_as = \"{same_as}\"\n\
        case = \"{case}\"\n\
        truth = {{ kind = \"text\", value = \"exact-truth\" }}\n\
        tolerance = {tol_toml}\n\
        tier = \"G1\"\n\
        sites = [\"host\"]\n\
        control = {ctrl_toml}\n\
        derivation = \"{derivation}\"\n\
        label = \"{label}\"\n\
        due = \"{due}\"\n\
        printed = \"{printed}\"\n\
        slug = \"{slug}\"\n"
    )
}

fn write_scratch_pilot(root: &Path, id: &str, status: &str) {
    let proto_rel = format!("docs/pilots/{id}.md");
    let proto_body = format!("# Protocol for {id}\n");
    write_file(root, &proto_rel, &proto_body);
    let ph = hash_blob(proto_body.as_bytes()).to_hex();
    let pilots_doc = format!(
        "schema = \"frob.gauntlet.pilot/1\"\n\n\
        [[pilot]]\n\
        id = \"{id}\"\n\
        mechanism = \"pt-mech\"\n\
        tier = \"F\"\n\
        owner = \"§38.5\"\n\
        bead = \"BD-041\"\n\
        work_package = \"WP-37\"\n\
        milestone = \"M0\"\n\
        protocol = {{ path = \"{proto_rel}\", blake3 = \"{ph}\", frozen = \"2026-11-24\", ledger_seq = \"10\" }}\n\
        falsifier = \"measured value differs in 1 or more cells from printed plan-time figure\"\n\
        ceiling = {{ statement = \"analytic ceiling\", value = \"2x\", basis = \"exact\" }}\n\
        fallback = {{ ships = \"exact fallback\", tier = \"S\", kill_gate = \"KILL-PT\" }}\n\
        cost = {{ cpu_core_h = \"1\", gpu_h = \"0\", wall_h = \"0.5\", envelope = \"default\" }}\n\
        tool = {{ name = \"pilot-tool\", pin = \"v1\", site = \"host\" }}\n\
        status = \"{status}\"\n"
    );
    write_file(root, PILOTS_PATH, &pilots_doc);
}

#[test]
fn row_roundtrip() {
    let canonical = "\
[[ka]]
id = \"KA-501\"
section = \"§20.16\"
owner = \"GATE-SENS-13\"
fixture = \"docking-grid\"
same_as = \"\"
case = \"U = ½ + i/32, i = 0…16; ε = j/64, j = 0…32\"
truth = { kind = \"counts\", value = { admitted = 344, boundary = 9, excluded = 217 } }
tolerance = { kind = \"exact\" }
tier = \"G1\"
sites = [\"host\", \"strict\", \"cuda\", \"metal\"]
control = { text = \"Unguarded single precision misclassifies near the boundary\", nc = [\"NC-0001\"] }
derivation = \"docs/derivations/docking-fixture.md\"
label = \"DESIGN\"
due = \"M1\"
printed = \"\"
slug = \"\"
";

    let parsed = KnownAnswers::parse_str(canonical, "example.toml").expect("parse example row");
    assert_eq!(parsed.all().len(), 1);
    let row = &parsed.all()[0];
    let printed = format_row_toml(row);
    assert_eq!(
        printed, canonical,
        "example row must parse and print identically"
    );
    let reparsed = KnownAnswers::parse_str(&printed, "roundtrip.toml").expect("reparse printed");
    assert!(row.eq_values(&reparsed.all()[0]));
}

#[test]
fn ids_append_only() {
    let row = |id: &str, case: &str| {
        minimal_row_toml(
            id,
            &format!("fx-{id}"),
            "",
            case,
            "{ kind = \"exact\" }",
            "{ text = \"ctrl\", nc = [\"NC-0001\"] }",
            "docs/derivations/d.md",
            "DESIGN",
            "M1",
            "",
            "",
        )
    };

    // KA-010 twice -> error
    let dup_toml = format!(
        "schema = \"frob.gauntlet.known-answers/1\"{}{}",
        row("KA-010", "case-a"),
        row("KA-010", "case-b")
    );
    assert!(
        KnownAnswers::parse_str(&dup_toml, "dup.toml").is_err(),
        "KA-010 twice must fail"
    );

    // A gap (KA-010 -> KA-012) -> error
    let gap_toml = format!(
        "schema = \"frob.gauntlet.known-answers/1\"{}{}",
        row("KA-010", "case-a"),
        row("KA-012", "case-c")
    );
    let gap_ka = KnownAnswers::parse_str(&gap_toml, "gap.toml").expect("parse gap");
    let gap_err = validate_ids_and_history(None, gap_ka.all(), "gap.toml", true)
        .expect_err("identifier gap must fail");
    assert_eq!(gap_err.reason, Some(HarnessReason::Gap));

    // KA-012 changed to a different case -> error (renumbered)
    let prev_toml = format!(
        "schema = \"frob.gauntlet.known-answers/1\"{}{}{}",
        row("KA-010", "case-10"),
        row("KA-011", "case-11"),
        row("KA-012", "original-case-12")
    );
    let next_toml = format!(
        "schema = \"frob.gauntlet.known-answers/1\"{}{}{}",
        row("KA-010", "case-10"),
        row("KA-011", "case-11"),
        row("KA-012", "mutated-case-12")
    );
    let prev = KnownAnswers::parse_str(&prev_toml, "prev.toml").expect("parse prev");
    let next = KnownAnswers::parse_str(&next_toml, "next.toml").expect("parse next");
    let renum_err = validate_ids_and_history(Some(prev.all()), next.all(), "next.toml", true)
        .expect_err("changing KA-012 case must fail");
    assert_eq!(renum_err.reason, Some(HarnessReason::Renumbered));
    assert_eq!(renum_err.row.as_deref(), Some("KA-012"));
}

#[test]
fn eligibility_states() {
    let root = scratch_dir("eligibility");
    write_scratch_pilot(&root, "PILOT-PT-06", "registered");

    write_file(
        &root,
        "docs/derivations/shared.md",
        "+++\nrows = [\"KA-001\", \"KA-002\", \"KA-003\", \"KA-006\"]\n+++\nModel and error budget.\n",
    );
    write_file(
        &root,
        "docs/derivations/fact.md",
        "+++\nrows = [\"KA-005\"]\npilot = \"PILOT-PT-06\"\n+++\nFACT pilot derivation.\n",
    );

    let doc = format!(
        "schema = \"frob.gauntlet.known-answers/1\"{}{}{}{}{}{}",
        // KA-001: eligible
        minimal_row_toml(
            "KA-001",
            "fx-1",
            "",
            "eligible case",
            "{ kind = \"exact\" }",
            "{ text = \"mutated constant fails\", nc = [\"NC-0001\"] }",
            "docs/derivations/shared.md",
            "DESIGN",
            "M1",
            "",
            "",
        ),
        // KA-002: obligation: tolerance (to-set)
        minimal_row_toml(
            "KA-002",
            "fx-2",
            "",
            "to-set case",
            "{ kind = \"to-set\" }",
            "{ text = \"mutated constant fails\", nc = [\"NC-0002\"] }",
            "docs/derivations/shared.md",
            "DESIGN",
            "M1",
            "",
            "",
        ),
        // KA-003: obligation: control (none stated)
        minimal_row_toml(
            "KA-003",
            "fx-3",
            "",
            "no-control case",
            "{ kind = \"exact\" }",
            "{ text = \"none stated\", nc = [] }",
            "docs/derivations/shared.md",
            "DESIGN",
            "M1",
            "",
            "",
        ),
        // KA-004: obligation: derivation (missing file)
        minimal_row_toml(
            "KA-004",
            "fx-4",
            "",
            "missing derivation case",
            "{ kind = \"exact\" }",
            "{ text = \"mutated constant fails\", nc = [\"NC-0004\"] }",
            "docs/derivations/does-not-exist.md",
            "DESIGN",
            "M1",
            "",
            "",
        ),
        // KA-005: obligation: rerun (FACT row with registered pilot)
        minimal_row_toml(
            "KA-005",
            "fx-5",
            "",
            "fact rerun case",
            "{ kind = \"exact\" }",
            "{ text = \"mutated constant fails\", nc = [\"NC-0005\"] }",
            "docs/derivations/fact.md",
            "FACT",
            "M1",
            "",
            "",
        ),
        // KA-006: flagged: unreconciled (non-empty `printed`)
        minimal_row_toml(
            "KA-006",
            "fx-6",
            "",
            "unreconciled printed case",
            "{ kind = \"exact\" }",
            "{ text = \"mutated constant fails\", nc = [\"NC-0006\"] }",
            "docs/derivations/shared.md",
            "DESIGN",
            "M1",
            "about 7.8",
            "",
        ),
    );

    let opts = ValidationOptions::for_root(&root);
    let (_, report) = parse_and_validate(doc.as_bytes(), &opts).expect("validate six states");

    assert_eq!(
        report.row("KA-001").unwrap().eligibility,
        Eligibility::Eligible
    );
    assert_eq!(
        report.row("KA-002").unwrap().eligibility,
        Eligibility::ObligationTolerance
    );
    assert!(!report.row("KA-002").unwrap().is_eligible());
    assert_eq!(
        report.row("KA-003").unwrap().eligibility,
        Eligibility::ObligationControl
    );
    assert!(!report.row("KA-003").unwrap().is_eligible());
    assert_eq!(
        report.row("KA-004").unwrap().eligibility,
        Eligibility::ObligationDerivation
    );
    assert_eq!(
        report.row("KA-005").unwrap().eligibility,
        Eligibility::ObligationRerun
    );
    assert_eq!(
        report.row("KA-006").unwrap().eligibility,
        Eligibility::FlaggedUnreconciled
    );
    assert!(report.row("KA-006").unwrap().is_unreconciled());

    assert_eq!(report.eligibility_counts.eligible, 1);
    assert_eq!(report.eligibility_counts.obligation_tolerance, 1);
    assert_eq!(report.eligibility_counts.obligation_control, 1);
    assert_eq!(report.eligibility_counts.obligation_derivation, 1);
    assert_eq!(report.eligibility_counts.obligation_rerun, 1);
    assert_eq!(report.eligibility_counts.flagged_unreconciled, 1);
}

#[test]
fn fact_row_rerun_state() {
    let root = scratch_dir("fact_rerun");

    write_file(
        &root,
        "docs/derivations/fact-pilot.md",
        "+++\nrows = [\"KA-001\"]\npilot = \"PILOT-PT-06\"\n+++\nPilot-sourced FACT derivation.\n",
    );
    write_file(
        &root,
        "docs/derivations/fact-reread-ok.md",
        "+++\nrows = [\"KA-002\"]\nreread = { receipt = \"blake3:0123456789abcdef\", session = \"sess-1\", date = \"2026-12-01\" }\n+++\nRe-read with receipt.\n",
    );
    write_file(
        &root,
        "docs/derivations/fact-reread-empty.md",
        "+++\nrows = [\"KA-003\"]\nreread = { receipt = \"\", session = \"sess-1\", date = \"2026-12-01\" }\n+++\nRe-read missing receipt.\n",
    );

    let doc = format!(
        "schema = \"frob.gauntlet.known-answers/1\"{}{}{}",
        minimal_row_toml(
            "KA-001",
            "fx-pilot",
            "",
            "pilot fact",
            "{ kind = \"exact\" }",
            "{ text = \"ctrl\", nc = [\"NC-0001\"] }",
            "docs/derivations/fact-pilot.md",
            "FACT",
            "M1",
            "",
            "",
        ),
        minimal_row_toml(
            "KA-002",
            "fx-reread-ok",
            "",
            "reread with receipt",
            "{ kind = \"exact\" }",
            "{ text = \"ctrl\", nc = [\"NC-0002\"] }",
            "docs/derivations/fact-reread-ok.md",
            "FACT",
            "M1",
            "",
            "",
        ),
        minimal_row_toml(
            "KA-003",
            "fx-reread-empty",
            "",
            "reread without receipt",
            "{ kind = \"exact\" }",
            "{ text = \"ctrl\", nc = [\"NC-0003\"] }",
            "docs/derivations/fact-reread-empty.md",
            "FACT",
            "M1",
            "",
            "",
        ),
    );

    // 1. PILOT-PT-06 `registered` -> KA-001 is `obligation: rerun`, KA-002 `eligible`, KA-003 `obligation: rerun`.
    write_scratch_pilot(&root, "PILOT-PT-06", "registered");
    let opts = ValidationOptions::for_root(&root);
    let (_, rep_reg) = parse_and_validate(doc.as_bytes(), &opts).expect("validate registered");
    assert_eq!(
        rep_reg.row("KA-001").unwrap().eligibility,
        Eligibility::ObligationRerun
    );
    assert!(!rep_reg.row("KA-001").unwrap().is_unreconciled());
    assert_eq!(
        rep_reg.row("KA-002").unwrap().eligibility,
        Eligibility::Eligible
    );
    assert_eq!(
        rep_reg.row("KA-003").unwrap().eligibility,
        Eligibility::ObligationRerun
    );

    // 2. PILOT-PT-06 `reproduced` -> KA-001 becomes `eligible`.
    write_scratch_pilot(&root, "PILOT-PT-06", "reproduced");
    let (_, rep_ok) = parse_and_validate(doc.as_bytes(), &opts).expect("validate reproduced");
    assert_eq!(
        rep_ok.row("KA-001").unwrap().eligibility,
        Eligibility::Eligible
    );

    // 3. PILOT-PT-06 `differs` -> KA-001 is `obligation: rerun` PLUS `flagged: unreconciled`.
    write_scratch_pilot(&root, "PILOT-PT-06", "differs");
    let (_, rep_diff) = parse_and_validate(doc.as_bytes(), &opts).expect("validate differs");
    let r1 = rep_diff.row("KA-001").unwrap();
    assert_eq!(r1.eligibility, Eligibility::ObligationRerun);
    assert!(r1.has_state(&Eligibility::ObligationRerun));
    assert!(r1.has_state(&Eligibility::FlaggedUnreconciled));
    assert!(r1.is_unreconciled());

    // 4. Derivation naming `PILOT-PT-99` (no record in register) -> load error.
    write_file(
        &root,
        "docs/derivations/fact-missing-pilot.md",
        "+++\nrows = [\"KA-001\"]\npilot = \"PILOT-PT-99\"\n+++\nMissing pilot.\n",
    );
    let missing_pilot_doc = format!(
        "schema = \"frob.gauntlet.known-answers/1\"{}",
        minimal_row_toml(
            "KA-001",
            "fx-missing",
            "",
            "missing pilot",
            "{ kind = \"exact\" }",
            "{ text = \"ctrl\", nc = [\"NC-0001\"] }",
            "docs/derivations/fact-missing-pilot.md",
            "FACT",
            "M1",
            "",
            "",
        )
    );
    let err = parse_and_validate(missing_pilot_doc.as_bytes(), &opts)
        .expect_err("unknown pilot PILOT-PT-99 must fail load");
    assert!(
        err.to_string().contains("PILOT-PT-99"),
        "error should name PILOT-PT-99: {err}"
    );

    // 5. A row carrying `rerun = true` is refused by the parser as an unknown field.
    let bad_field_doc = format!(
        "schema = \"frob.gauntlet.known-answers/1\"{}rerun = true\n",
        minimal_row_toml(
            "KA-001",
            "fx-bad",
            "",
            "bad rerun field",
            "{ kind = \"exact\" }",
            "{ text = \"ctrl\", nc = [\"NC-0001\"] }",
            "docs/derivations/fact-pilot.md",
            "FACT",
            "M1",
            "",
            "",
        )
    );
    let field_err = KnownAnswers::parse_str(&bad_field_doc, "bad_rerun.toml")
        .expect_err("`rerun = true` on [[ka]] must be rejected as unknown field");
    assert!(
        field_err.to_string().contains("rerun"),
        "error should name unknown field `rerun`: {field_err}"
    );
}

#[test]
fn boundary_is_not_control() {
    let root = scratch_dir("boundary_only");
    write_file(
        &root,
        "docs/derivations/film.md",
        "+++\nrows = [\"KA-001\"]\n+++\nFilm thickness check.\n",
    );
    let doc = format!(
        "schema = \"frob.gauntlet.known-answers/1\"{}",
        minimal_row_toml(
            "KA-001",
            "fx-film",
            "",
            "4 mm film boundary",
            "{ kind = \"exact\" }",
            "{ text = \"a 4 mm film is refused\", nc = [] }",
            "docs/derivations/film.md",
            "DESIGN",
            "M1",
            "",
            "",
        )
    );
    let opts = ValidationOptions::for_root(&root);
    let (ka, report) =
        parse_and_validate(doc.as_bytes(), &opts).expect("boundary-only loads with flag");
    assert!(is_boundary_only(&ka.all()[0].control));
    let row_rep = report.row("KA-001").unwrap();
    assert!(row_rep.has_flag(HarnessReason::BoundaryOnly));
    assert_eq!(row_rep.eligibility, Eligibility::ObligationControl);
    assert!(!row_rep.is_eligible());
    assert!(
        report
            .flags
            .iter()
            .any(|f| f.row == "KA-001" && f.reason == HarnessReason::BoundaryOnly)
    );
}

#[test]
fn same_as_requires_same_fixture() {
    let root = scratch_dir("same_as_fixture");
    let doc = format!(
        "schema = \"frob.gauntlet.known-answers/1\"{}{}",
        minimal_row_toml(
            "KA-001",
            "fixture-alpha",
            "",
            "case-1",
            "{ kind = \"exact\" }",
            "{ text = \"ctrl\", nc = [\"NC-0001\"] }",
            "docs/derivations/a.md",
            "DESIGN",
            "M1",
            "",
            "",
        ),
        minimal_row_toml(
            "KA-002",
            "fixture-beta",
            "KA-001",
            "case-2",
            "{ kind = \"exact\" }",
            "{ text = \"ctrl\", nc = [\"NC-0002\"] }",
            "docs/derivations/a.md",
            "DESIGN",
            "M1",
            "",
            "",
        ),
    );
    let opts = ValidationOptions::for_root(&root);
    let err = parse_and_validate(doc.as_bytes(), &opts)
        .expect_err("same_as with differing fixture must fail");
    assert_eq!(err.reason, Some(HarnessReason::SameAsInvalid));
    assert!(err.to_string().contains("fixture-alpha") && err.to_string().contains("fixture-beta"));
}

#[test]
fn same_as_names_lower_row() {
    let root = scratch_dir("same_as_lower");
    let row_low = |sa: &str| {
        minimal_row_toml(
            "KA-840",
            "shared-post-plan-fx",
            sa,
            "lower post-plan row",
            "{ kind = \"exact\" }",
            "{ text = \"ctrl\", nc = [\"NC-0001\"] }",
            "docs/derivations/shared.md",
            "DESIGN",
            "M2",
            "",
            "",
        )
    };
    let row_high = |sa: &str| {
        minimal_row_toml(
            "KA-850",
            "shared-post-plan-fx",
            sa,
            "higher post-plan row",
            "{ kind = \"exact\" }",
            "{ text = \"ctrl\", nc = [\"NC-0002\"] }",
            "docs/derivations/shared.md",
            "DESIGN",
            "M2",
            "",
            "",
        )
    };
    let opts = ValidationOptions::for_root(&root);

    // Order 1: lower appended first, higher names lower -> OK
    let order1 = format!(
        "schema = \"frob.gauntlet.known-answers/1\"{}{}",
        row_low(""),
        row_high("KA-840")
    );
    parse_and_validate(order1.as_bytes(), &opts).expect("lower then higher loads");

    // Order 2: higher appended first, higher names lower -> OK
    let order2 = format!(
        "schema = \"frob.gauntlet.known-answers/1\"{}{}",
        row_high("KA-840"),
        row_low("")
    );
    parse_and_validate(order2.as_bytes(), &opts).expect("higher then lower loads");

    // Lower naming higher -> FAIL
    let bad_dir = format!(
        "schema = \"frob.gauntlet.known-answers/1\"{}{}",
        row_low("KA-850"),
        row_high("")
    );
    let err_dir =
        parse_and_validate(bad_dir.as_bytes(), &opts).expect_err("lower naming higher must fail");
    assert_eq!(err_dir.reason, Some(HarnessReason::SameAsInvalid));

    // Naming absent row -> FAIL
    let bad_absent = format!(
        "schema = \"frob.gauntlet.known-answers/1\"{}",
        row_high("KA-839")
    );
    let err_abs = parse_and_validate(bad_absent.as_bytes(), &opts)
        .expect_err("same_as naming absent row must fail");
    assert_eq!(err_abs.reason, Some(HarnessReason::SameAsInvalid));
}

#[test]
fn same_as_total_reported() {
    let root = scratch_dir("same_as_total");
    let extra_links: &[(&str, &str)] = &[
        ("KA-809", "KA-014"),
        ("KA-812", "KA-001"),
        ("KA-818", "KA-010"),
        ("KA-819", "KA-013"),
        ("KA-820", "KA-011"),
        ("KA-821", "KA-361"),
        ("KA-828", "KA-030"),
    ];

    // Load the 835-row plan-time seed and attach the 7 registry-only links with shared fixtures.
    let ws = workspace_root();
    let seed_bytes = fs::read(ws.join(PLAN_TIME_SEED_FIXTURE_PATH)).expect("read seed fixture");
    let mut seed_rows = KnownAnswers::parse_bytes(&seed_bytes, PLAN_TIME_SEED_FIXTURE_PATH)
        .expect("parse seed")
        .all()
        .to_vec();

    for &(src, dst) in extra_links {
        let dst_fx = seed_rows
            .iter()
            .find(|r| r.id == dst)
            .expect("target row")
            .fixture
            .clone();
        let src_row = seed_rows.iter_mut().find(|r| r.id == src).expect("src row");
        src_row.same_as = dst.to_owned();
        src_row.fixture = dst_fx;
    }

    let mut opts = ValidationOptions::for_root(&root);
    opts.check_second_files = false;
    let report = validate_rows(&seed_rows, &opts).expect("validate 21 same_as links");
    assert_eq!(report.same_as.total_count, 21);
    assert_eq!(report.same_as.printed_count, 14);
    assert_eq!(report.same_as.registry_only_count, 7);

    // Every single one of the 21 linked rows prints `≡ <target>` in the generated printout.
    let rendered = render_suite_markdown(&seed_rows);
    for &(src, dst) in PRINTED_SAME_AS_PAIRS.iter().chain(extra_links.iter()) {
        let expected_needle = format!("| {src} |");
        let line = rendered
            .lines()
            .find(|l| l.starts_with(&expected_needle))
            .unwrap_or_else(|| panic!("missing row {src} in printout"));
        assert!(
            line.contains(&format!("≡ {dst}")),
            "expected `≡ {dst}` on printout line for {src}: {line}"
        );
    }

    // Dropping KA-821's link reports KA-821 as the change and leaves printed_count at 14.
    let mut dropped_rows = seed_rows.clone();
    let r821 = dropped_rows.iter_mut().find(|r| r.id == "KA-821").unwrap();
    r821.same_as.clear();
    let rep_after = validate_rows(&dropped_rows, &opts).expect("validate after drop");
    assert_eq!(rep_after.same_as.total_count, 20);
    assert_eq!(rep_after.same_as.printed_count, 14);
    assert_eq!(rep_after.same_as.registry_only_count, 6);

    let diff = diff_counts(&seed_rows, &dropped_rows);
    assert_eq!(diff.total_same_as_before, 21);
    assert_eq!(diff.total_same_as_after, 20);
    assert_eq!(diff.printed_same_as_before, 14);
    assert_eq!(diff.printed_same_as_after, 14);
    assert!(
        diff.changes
            .iter()
            .any(|c| c.row_key == "KA-821" && c.field == "same_as" && c.before == "KA-361"),
        "diff must report KA-821 as the changed row: {:?}",
        diff.changes
    );
}

#[test]
fn per_row_derivation_files() {
    let root = scratch_dir("per_row_deriv");
    let rel = "docs/derivations/fixture-x/row-a.md";
    let body_section =
        "Exact analytic derivation: F = m * a = 12 N.\nError budget: exact rational.\n";

    // 1. Per-row derivation file lists KA-001 with `pending = "BD-123"`.
    let fm_pending = format!(
        "+++\nrows = [\"KA-001\"]\npending = \"BD-123\"\ncarrier = \"N24b-04\"\n+++\n{body_section}"
    );
    write_file(&root, rel, &fm_pending);

    let doc = format!(
        "schema = \"frob.gauntlet.known-answers/1\"{}",
        minimal_row_toml(
            "KA-001",
            "fixture-x",
            "",
            "row-a analytic case",
            "{ kind = \"exact\" }",
            "{ text = \"ctrl\", nc = [\"NC-0001\"] }",
            rel,
            "DESIGN",
            "M1",
            "",
            "",
        )
    );
    let opts = ValidationOptions::for_root(&root);
    let (_, rep1) =
        parse_and_validate(doc.as_bytes(), &opts).expect("load with per-row derivation");
    assert_eq!(
        rep1.row("KA-001").unwrap().eligibility,
        Eligibility::Eligible
    );
    let h1 = derivation_body_hash(fm_pending.as_bytes(), rel).expect("hash 1");

    // 2. Replacing `pending = "BD-123"` by a test name in front matter leaves body hash UNCHANGED.
    let fm_tests = format!(
        "+++\nrows = [\"KA-001\"]\ntests = [\"frob-conformance::fixture_x::row_a (N24b-04)\"]\ncarrier = \"N24b-04\"\n+++\n{body_section}"
    );
    write_file(&root, rel, &fm_tests);
    let h2 = derivation_body_hash(fm_tests.as_bytes(), rel).expect("hash 2");
    assert_eq!(
        h1, h2,
        "front-matter edit must leave derivation body hash unchanged"
    );

    // 3. One changed character of the body CHANGES the hash.
    let fm_body_changed = format!(
        "+++\nrows = [\"KA-001\"]\ntests = [\"frob-conformance::fixture_x::row_a (N24b-04)\"]\ncarrier = \"N24b-04\"\n+++\n{}",
        body_section.replace("12 N", "13 N")
    );
    let h3 = derivation_body_hash(fm_body_changed.as_bytes(), rel).expect("hash 3");
    assert_ne!(h1, h3, "1-character body edit must change body hash");

    // 4. File not listing KA-001 gives `obligation: derivation`.
    let fm_unlisted = format!("+++\nrows = [\"KA-999\"]\n+++\n{body_section}");
    write_file(&root, rel, &fm_unlisted);
    let (_, rep_unlisted) =
        parse_and_validate(doc.as_bytes(), &opts).expect("load with unlisted derivation");
    assert_eq!(
        rep_unlisted.row("KA-001").unwrap().eligibility,
        Eligibility::ObligationDerivation
    );
}

#[test]
fn conditional_on_exposed() {
    let root = scratch_dir("conditional_on");
    let rel = "docs/derivations/cond-row.md";
    write_file(
        &root,
        rel,
        "+++\nrows = [\"KA-779\"]\nconditional_on = \"BD-031: escape-hatch\"\n+++\nConditional derivation.\n",
    );

    let make_doc = |tol: &str| {
        format!(
            "schema = \"frob.gauntlet.known-answers/1\"{}",
            minimal_row_toml(
                "KA-779",
                "fx-cond",
                "",
                "conditional case",
                tol,
                "{ text = \"ctrl\", nc = [\"NC-0001\"] }",
                rel,
                "DESIGN",
                "M2",
                "",
                "",
            )
        )
    };
    let opts = ValidationOptions::for_root(&root);

    // Complete fields -> conditional (BD-031: escape-hatch), neither eligible nor obligation.
    let (_, rep_complete) = parse_and_validate(make_doc("{ kind = \"exact\" }").as_bytes(), &opts)
        .expect("validate conditional complete");
    let r_c = rep_complete.row("KA-779").unwrap();
    assert_eq!(
        r_c.eligibility,
        Eligibility::Conditional("BD-031: escape-hatch".to_owned())
    );
    assert_eq!(
        r_c.eligibility.label(),
        "conditional (BD-031: escape-hatch)"
    );
    assert!(!r_c.is_eligible());
    assert!(!r_c.is_obligation());
    assert!(r_c.is_conditional());
    assert_eq!(
        r_c.conditional_decision.as_deref(),
        Some("BD-031: escape-hatch")
    );

    // With tolerance `to-set` -> STILL conditional (BD-031: escape-hatch), not an obligation!
    let (_, rep_toset) = parse_and_validate(make_doc("{ kind = \"to-set\" }").as_bytes(), &opts)
        .expect("validate conditional to-set");
    let r_t = rep_toset.row("KA-779").unwrap();
    assert_eq!(
        r_t.eligibility,
        Eligibility::Conditional("BD-031: escape-hatch".to_owned())
    );
    assert!(!r_t.is_obligation());

    // With key removed -> takes ordinary state (`eligible` when exact, `obligation: tolerance` when to-set).
    write_file(
        &root,
        rel,
        "+++\nrows = [\"KA-779\"]\n+++\nConditional derivation opened.\n",
    );
    let (_, rep_open_exact) =
        parse_and_validate(make_doc("{ kind = \"exact\" }").as_bytes(), &opts)
            .expect("validate opened exact");
    assert_eq!(
        rep_open_exact.row("KA-779").unwrap().eligibility,
        Eligibility::Eligible
    );
    let (_, rep_open_toset) =
        parse_and_validate(make_doc("{ kind = \"to-set\" }").as_bytes(), &opts)
            .expect("validate opened to-set");
    assert_eq!(
        rep_open_toset.row("KA-779").unwrap().eligibility,
        Eligibility::ObligationTolerance
    );

    // `conditional_on = "escape-hatch"` (no bead) -> fails the load naming the file.
    write_file(
        &root,
        rel,
        "+++\nrows = [\"KA-779\"]\nconditional_on = \"escape-hatch\"\n+++\nBad conditional.\n",
    );
    let err = parse_and_validate(make_doc("{ kind = \"exact\" }").as_bytes(), &opts)
        .expect_err("conditional_on without bead must fail");
    assert!(
        err.to_string().contains(rel),
        "error must name derivation file `{rel}`: {err}"
    );
}

#[test]
fn printed_value_kept() {
    let root = scratch_dir("printed_kept");
    write_file(
        &root,
        "docs/derivations/recomp.md",
        "+++\nrows = [\"KA-010\"]\n+++\n1/(1-0.87) = 7.69.\n",
    );
    let doc = "\
schema = \"frob.gauntlet.known-answers/1\"

[[ka]]
id = \"KA-010\"
section = \"§2.3\"
owner = \"\"
fixture = \"engine-ceiling\"
same_as = \"\"
case = \"s = 87%\"
truth = { kind = \"real\", value = \"7.69\" }
tolerance = { kind = \"printed-digits\", digits = 2 }
tier = \"G1\"
sites = [\"host\"]
control = { text = \"wrong denominator\", nc = [\"NC-0010\"] }
derivation = \"docs/derivations/recomp.md\"
label = \"DESIGN\"
due = \"M1\"
printed = \"about 7.8\"
slug = \"\"
";
    let opts = ValidationOptions::for_root(&root);
    let (ka, report) =
        parse_and_validate(doc.as_bytes(), &opts).expect("load printed mismatch row");
    let row = &ka.all()[0];
    assert_eq!(row.printed, "about 7.8");
    assert_eq!(row.truth.value.as_str(), Some("7.69"));
    let rr = report.row("KA-010").unwrap();
    assert_eq!(rr.eligibility, Eligibility::FlaggedUnreconciled);
    assert!(rr.is_unreconciled());
    assert!(!rr.is_eligible());
}

#[test]
fn plan_time_counts() {
    let ws = workspace_root();
    let seed_path = ws.join(PLAN_TIME_SEED_FIXTURE_PATH);
    let bytes = fs::read(&seed_path).expect("read plan-time 835-row seed fixture");
    let mut opts = ValidationOptions::for_root(&ws);
    opts.file = PLAN_TIME_SEED_FIXTURE_PATH;
    opts.check_second_files = false;
    let (ka, report) = parse_and_validate(&bytes, &opts).expect("validate plan-time seed");

    assert_plan_time_counts(ka.all(), &report).expect("all 10 plan-time counts match");
    assert_eq!(report.row_count, PLAN_TIME_ROW_COUNT);
    assert_eq!(report.to_set_count, PLAN_TIME_TO_SET);
    assert_eq!(report.no_stated_control_count, PLAN_TIME_NO_CONTROL);
    assert_eq!(report.tier_counts.as_pairs(), PLAN_TIME_TIERS);
    assert_eq!(report.same_as.printed_count, PLAN_TIME_PRINTED_SAME_AS);

    for &(src, dst) in PRINTED_SAME_AS_PAIRS {
        let row = ka.get(src).unwrap_or_else(|| panic!("missing {src}"));
        assert_eq!(
            row.same_as, dst,
            "expected printed shared-fixture mark {src} -> {dst}"
        );
    }

    // No row with `to-set` or `none stated` may ever be reported `eligible`.
    for (row, rep) in ka.all().iter().zip(report.rows.iter()) {
        if matches!(
            row.tolerance,
            frob_core::testkit::registry::Tolerance::ToSet
        ) || row
            .control
            .text
            .trim()
            .to_ascii_lowercase()
            .starts_with("none stated")
        {
            assert!(
                !rep.is_eligible(),
                "row {} with to-set or none-stated must never be eligible",
                row.id
            );
        }
    }
}

/// `scripts/e2e/known_answer_registry.sh` names the seed by its absolute path.
#[test]
fn cli_checks_the_plan_time_seed_by_absolute_path() {
    let ws = workspace_root();
    let seed = ws.join(PLAN_TIME_SEED_FIXTURE_PATH);
    let text = fs::read_to_string(&seed).expect("read 835-row seed");
    let scratch = scratch_dir("seed_cli");
    write_file(&scratch, "copy.toml", &text);
    let (head, tail) = text.split_at(text.find("id = \"KA-012\"").expect("row KA-012"));
    write_file(
        &scratch,
        "renumbered.toml",
        &format!(
            "{head}{}",
            tail.replacen("case = \"", "case = \"another case, once ", 1)
        ),
    );
    let run = |command: &str, file: &Path, more: &[&str]| {
        let mut args = vec![command.to_owned(), "--root".to_owned()];
        args.push(ws.display().to_string());
        args.push("--file".to_owned());
        args.push(file.display().to_string());
        args.extend(more.iter().map(|arg| (*arg).to_owned()));
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run_cli(&args, &mut out, &mut err);
        (code, String::from_utf8(err).expect("UTF-8 diagnostics"))
    };
    let previous = seed.display().to_string();
    let history = ["--prev", &previous, "--no-second-file-scan"];

    assert_eq!(run("validate", &seed, &history), (Ok(()), String::new()));
    assert_eq!(
        run("counts", &seed, &["--assert-plan-time"]),
        (Ok(()), String::new())
    );
    // Only the seed itself is older than the blocks issued after KA-835.
    let (code, why) = run("validate", &scratch.join("copy.toml"), &history);
    assert_eq!(code, Err(101));
    assert!(why.contains("neither present nor `void`"), "{why}");
    let (code, why) = run("validate", &scratch.join("renumbered.toml"), &history);
    assert_eq!(code, Err(101));
    assert!(
        why.contains("reason=renumbered") && why.contains("KA-012"),
        "{why}"
    );
}

#[test]
fn second_file_rejected() {
    let bad_paths = [
        "registries/known-answers/lemma.toml",
        "crates/frob-conformance/registry/known_answers/traction.toml",
        "registries/known_answers/atelier.toml",
    ];
    for planted in bad_paths {
        let root = scratch_dir("second_file");
        write_file(
            &root,
            KNOWN_ANSWERS_PATH,
            "schema = \"frob.gauntlet.known-answers/1\"\n",
        );
        write_file(
            &root,
            planted,
            &format!(
                "schema = \"frob.gauntlet.known-answers/1\"{}",
                minimal_row_toml(
                    "KA-001",
                    "fx-planted",
                    "",
                    "planted second file row",
                    "{ kind = \"exact\" }",
                    "{ text = \"ctrl\", nc = [\"NC-0001\"] }",
                    "docs/derivations/d.md",
                    "DESIGN",
                    "M1",
                    "",
                    "",
                )
            ),
        );

        let err = scan_second_files(&root)
            .expect_err(&format!("second file `{planted}` must be rejected"));
        assert_eq!(err.reason, Some(HarnessReason::KaSecondFile));
        assert!(
            err.to_string().contains(planted),
            "error must name `{planted}`: {err}"
        );
    }

    // The live workspace itself must pass the one-file check.
    let ws = workspace_root();
    scan_second_files(&ws).expect("live workspace has no second known-answer file");
}

#[test]
fn slug_unique_and_optional() {
    // Plan-time row without `slug` field loads cleanly.
    let no_slug = "\
schema = \"frob.gauntlet.known-answers/1\"

[[ka]]
id = \"KA-001\"
section = \"§0.7\"
fixture = \"fx-1\"
case = \"case-1\"
truth = { kind = \"int\", value = 1 }
tolerance = { kind = \"exact\" }
tier = \"G0\"
sites = [\"host\"]
control = { text = \"ctrl\", nc = [\"NC-0001\"] }
derivation = \"docs/derivations/d.md\"
label = \"DESIGN\"
";
    let parsed = KnownAnswers::parse_str(no_slug, "no_slug.toml").expect("row without slug loads");
    assert_eq!(parsed.all()[0].slug, "");

    // Two rows with the same non-empty `slug` fail naming BOTH rows.
    let dup_slug = format!(
        "schema = \"frob.gauntlet.known-answers/1\"{}{}",
        minimal_row_toml(
            "KA-836",
            "fx-a",
            "",
            "first slug row",
            "{ kind = \"exact\" }",
            "{ text = \"ctrl\", nc = [\"NC-0001\"] }",
            "docs/derivations/a.md",
            "DESIGN",
            "M1",
            "",
            "reflex-lift-linear",
        ),
        minimal_row_toml(
            "KA-837",
            "fx-b",
            "",
            "second slug row",
            "{ kind = \"exact\" }",
            "{ text = \"ctrl\", nc = [\"NC-0002\"] }",
            "docs/derivations/b.md",
            "DESIGN",
            "M1",
            "",
            "reflex-lift-linear",
        ),
    );
    let err = KnownAnswers::parse_str(&dup_slug, "dup_slug.toml")
        .expect_err("duplicate non-empty slug must fail");
    let msg = err.to_string();
    assert!(
        msg.contains("KA-836") && msg.contains("KA-837"),
        "duplicate slug error must name both rows: {msg}"
    );
}

#[test]
fn safe_direction_optional() {
    let make = |id: &str, safe_line: &str| {
        format!(
            "schema = \"frob.gauntlet.known-answers/1\"{}{}",
            minimal_row_toml(
                id,
                "fx-safe",
                "",
                "threshold row",
                "{ kind = \"exact\" }",
                "{ text = \"ctrl\", nc = [\"NC-0001\"] }",
                "docs/derivations/s.md",
                "DESIGN",
                "M1",
                "",
                "",
            ),
            safe_line
        )
    };

    let hi = KnownAnswers::parse_str(&make("KA-664", "safe = \"higher\"\n"), "hi.toml")
        .expect("safe=higher loads");
    assert_eq!(hi.all()[0].safe, Some(Safe::Higher));

    let lo = KnownAnswers::parse_str(&make("KA-665", "safe = \"lower\"\n"), "lo.toml")
        .expect("safe=lower loads");
    assert_eq!(lo.all()[0].safe, Some(Safe::Lower));

    let none =
        KnownAnswers::parse_str(&make("KA-666", ""), "none.toml").expect("omitted safe loads");
    assert_eq!(none.all()[0].safe, None);

    let bad = KnownAnswers::parse_str(&make("KA-667", "safe = \"up\"\n"), "bad.toml")
        .expect_err("safe=up must fail");
    assert!(
        bad.to_string().contains("KA-667"),
        "invalid safe error must name row KA-667: {bad}"
    );
}

#[test]
fn late_row_without_number() {
    let ws = workspace_root();
    let root = scratch_dir("late_row");
    let seed_bytes = fs::read(ws.join(PLAN_TIME_SEED_FIXTURE_PATH)).expect("read 835-row seed");
    let seed_text = String::from_utf8(seed_bytes).expect("utf8 seed");

    let late_unnumbered = minimal_row_toml(
        "",
        "fx-late-01",
        "",
        "late unnumbered case",
        "{ kind = \"exact\" }",
        "{ text = \"ctrl\", nc = [\"NC-0001\"] }",
        "docs/derivations/late-01.md",
        "DESIGN",
        "M1",
        "",
        "late-01",
    );
    let doc_with_late = format!("{seed_text}{late_unnumbered}");

    let mut opts = ValidationOptions::for_root(&root);
    opts.check_second_files = false;
    let (ka_late, report_late) = parse_and_validate(doc_with_late.as_bytes(), &opts)
        .expect("KA-001..KA-835 plus unnumbered late-01 passes contiguity check");
    assert_eq!(report_late.row_count, 836);

    // `due:M1` selects the late row and reports it as `late-01`.
    let due_m1 = select_due_keys(ka_late.all(), "due:M1");
    assert_eq!(due_m1, vec!["late-01".to_owned()]);
    assert_eq!(report_late.row("late-01").unwrap().key, "late-01");

    // Row with empty `id` and empty `slug` fails load.
    let bad_neither = format!(
        "schema = \"frob.gauntlet.known-answers/1\"{}",
        minimal_row_toml(
            "",
            "fx-empty",
            "",
            "neither id nor slug",
            "{ kind = \"exact\" }",
            "{ text = \"ctrl\", nc = [\"NC-0001\"] }",
            "docs/derivations/d.md",
            "DESIGN",
            "M1",
            "",
            "",
        )
    );
    assert!(
        KnownAnswers::parse_str(&bad_neither, "neither.toml").is_err(),
        "empty id + empty slug must fail"
    );

    // Second row whose `same_as` is `"late-01"` fails.
    let bad_same_as = format!(
        "{doc_with_late}{}",
        minimal_row_toml(
            "",
            "fx-late-01",
            "late-01",
            "cannot reference unnumbered late row",
            "{ kind = \"exact\" }",
            "{ text = \"ctrl\", nc = [\"NC-0002\"] }",
            "docs/derivations/late-01.md",
            "DESIGN",
            "M1",
            "",
            "late-02",
        )
    );
    let err_sa = parse_and_validate(bad_same_as.as_bytes(), &opts)
        .expect_err("same_as targeting unnumbered late-01 must fail");
    assert_eq!(err_sa.reason, Some(HarnessReason::SameAsInvalid));

    // Next commit sets `id = "KA-836"` with `slug = "late-01"` kept -> passes append-only check.
    let late_numbered = minimal_row_toml(
        "KA-836",
        "fx-late-01",
        "",
        "late unnumbered case",
        "{ kind = \"exact\" }",
        "{ text = \"ctrl\", nc = [\"NC-0001\"] }",
        "docs/derivations/late-01.md",
        "DESIGN",
        "M1",
        "",
        "late-01",
    );
    let doc_numbered = format!("{seed_text}{late_numbered}");
    let ka_num = KnownAnswers::parse_str(&doc_numbered, "numbered.toml").expect("parse numbered");
    validate_ids_and_history(Some(ka_late.all()), ka_num.all(), "numbered.toml", true)
        .expect("setting id = KA-836 while keeping slug = late-01 is a valid append");
}

#[test]
fn tier_counts_sum() {
    let sum: usize = PLAN_TIME_TIERS.iter().map(|(_, c)| *c).sum();
    assert_eq!(sum, 835);
    assert_eq!(
        135 + 591 + 16 + 36 + 19 + 38,
        PLAN_TIME_ROW_COUNT,
        "tier counts must sum to 835"
    );
}

#[test]
fn carried_items_mapped() {
    let ws = workspace_root();
    let carried = CarriedV02::load(&ws).expect("load carried_v02.toml");
    assert_eq!(carried.items.len(), CARRIED_V02_COUNT);

    let seed_bytes = fs::read(ws.join(PLAN_TIME_SEED_FIXTURE_PATH)).expect("read seed fixture");
    let seed = KnownAnswers::parse_bytes(&seed_bytes, PLAN_TIME_SEED_FIXTURE_PATH)
        .expect("parse seed fixture");
    let audit = carried.audit(Some(seed.all()));
    assert!(
        audit.is_ok(),
        "all 12 carried v0.2 items must map to valid rows: {audit:?}"
    );
    assert_eq!(audit.item_count, 12);
    assert_eq!(audit.mapped_count, 12);
    assert!(audit.unmapped_items.is_empty());
    assert!(audit.missing_row_refs.is_empty());

    // Negative control: an item with zero rows fails the carried-list audit.
    let mut bad = carried;
    bad.items[0].rows.clear();
    let bad_audit = bad.audit(Some(seed.all()));
    assert!(!bad_audit.is_ok());
    assert_eq!(bad_audit.unmapped_items, vec![bad.items[0].id.clone()]);
}
