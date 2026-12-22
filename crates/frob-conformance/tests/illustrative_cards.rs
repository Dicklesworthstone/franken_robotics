#![deny(unsafe_code)]

//! Two formulas served by two illustrative cards each, kept as separate fixture identities
//! (`N38b-48`, `ADR-GAUNT-06`, Appendix M.37, `GATE-GAUNT-02`).
//!
//! Covers all eight named unit tests from `N38b-48`'s test plan:
//! - `backlash_card_actuator`
//! - `backlash_card_contact`
//! - `critical_current_cards`
//! - `swap_fails_rows`
//! - `merged_fixture_rejected`
//! - `formula_rows_have_distinct_cards`
//! - `formula_rows_listed`
//! - `same_fixture_marks_count_is_14`
//!
//! Honors `FROB_ILLUSTRATIVE_ROOT` (falling back to the workspace root) so
//! `scripts/e2e/illustrative_cards.sh` can run clean and scratch-planted checks without
//! recompiling Rust. Never deletes files or directories (AGENTS.md Rule 6).

use std::collections::BTreeMap;
use std::env;
use std::f64::consts::PI;
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::compendium::rat::{r, ri};
use frob_conformance::known_answers::{
    COVERAGE_PRINTOUT_PATH, FIXTURE_BACKLASH_ACTUATOR, FIXTURE_BACKLASH_CONTACT,
    FIXTURE_THERMAL_ADOPTED, FIXTURE_THERMAL_CHAPTER, FIXTURE_THERMAL_CONSTRUCTION,
    FORMULA_INELASTIC_CLOSURE, FORMULA_THERMAL_CRITICAL_CURRENT, KNOWN_ANSWERS_PATH,
    PLAN_TIME_PRINTED_SAME_AS, PLAN_TIME_SEED_FIXTURE_PATH, SUITE_PRINTOUT_PATH, ValidationOptions,
    adopted_thermal_card, adopted_thermal_slope_w_per_k, check_illustrative_card_against_row,
    check_illustrative_same_as_and_count, check_printouts_match, eval_inelastic_closure,
    eval_thermal_critical_current, format_registry_toml, formula_derivation_path,
    formula_listing_json, formula_listings,
    formula_rows_have_distinct_cards as check_distinct_cards, inelastic_closure_card_from_row,
    load_and_validate, thermal_card_from_row, validate_formula_derivations, validate_rows,
};
use frob_conformance::reasons::HarnessReason;
use frob_core::registry::toml::Value;
use frob_core::testkit::registry::{KnownAnswers, constants_equal};

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn real_workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("resolve workspace root")
}

fn active_root() -> (PathBuf, bool) {
    if let Some(ov) = env::var_os("FROB_ILLUSTRATIVE_ROOT")
        && !ov.is_empty()
    {
        return (PathBuf::from(ov), true);
    }
    (real_workspace_root(), false)
}

fn scratch_dir(tag: &str) -> PathBuf {
    let base = env::var_os("FROB_KA_SCRATCH")
        .or_else(|| env::var_os("BIG_SCRATCH"))
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_TARGET_TMPDIR")));
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = base
        .join("frob-n38b-48")
        .join(format!("{tag}-{}-{nanos}-{seq}", std::process::id()));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn load_active_ka(root: &Path) -> KnownAnswers {
    let (ka, found) = KnownAnswers::load(root).expect("load known_answers.toml");
    assert!(found, "known_answers.toml missing under {}", root.display());
    ka
}

fn write_line(msg: impl std::fmt::Display) {
    writeln!(io::stdout().lock(), "{msg}").expect("write stdout");
}

// ============================================================================
// 1. backlash_card_actuator
// ============================================================================

#[test]
fn backlash_card_actuator() {
    let (root, _) = active_root();
    let ka = load_active_ka(&root);
    let row = ka.get("KA-302").expect("KA-302 present");
    assert_eq!(row.fixture, FIXTURE_BACKLASH_ACTUATOR);
    assert_eq!(row.formula, FORMULA_INELASTIC_CLOSURE);
    assert!(row.same_as.is_empty(), "KA-302 same_as must stay empty");
    assert_eq!(
        row.derivation,
        "docs/derivations/backlash-closure/actuator-card.md"
    );

    let card = inelastic_closure_card_from_row(row).expect("parse KA-302 card constants");
    let res = eval_inelastic_closure(&card);

    // Exact rational verification: J_1 = 0.0081, w_c = 162/281 ≈ 0.5765, dE = 81/7025 ≈ 0.01153.
    let j1_q = ri(9) * ri(9) * r(1, 10_000);
    let j2_q = r(2, 100);
    let dw_q = ri(2);
    let w_q = (&j1_q * &dw_q) / (&j1_q + &j2_q);
    let de_q = r(1, 2) * (&j1_q * &j2_q) / (&j1_q + &j2_q) * dw_q.clone() * dw_q;
    assert_eq!(j1_q, r(81, 10_000));
    assert_eq!(w_q, r(162, 281));
    assert_eq!(de_q, r(81, 7025));

    let check = check_illustrative_card_against_row(row, row).expect("evaluate KA-302 card");
    for c in &check.checks {
        write_line(format_args!(
            "CARD_VALUE\tKA-302\t{}\t{:.6}\t{}\t{:.6}\t{:.6}\t{:.6}",
            c.name, c.observed, c.unit, c.expected, c.rel_error, c.tolerance_rel
        ));
    }
    assert!(
        check.all_passed(),
        "KA-302 card failed its own row check: {check:?}"
    );
    assert!((res.j_1 - 0.0081).abs() < 1e-12, "J_1={}", res.j_1);
    assert!(
        (res.common_speed_rad_s - 0.5765124555).abs() < 1e-6,
        "common_speed={}",
        res.common_speed_rad_s
    );
    assert!(
        (res.energy_lost_j - 0.0115302491).abs() < 1e-6,
        "energy_lost={}",
        res.energy_lost_j
    );
}

// ============================================================================
// 2. backlash_card_contact
// ============================================================================

#[test]
fn backlash_card_contact() {
    let (root, _) = active_root();
    let ka = load_active_ka(&root);
    let row = ka.get("KA-403").expect("KA-403 present");
    assert_eq!(row.fixture, FIXTURE_BACKLASH_CONTACT);
    assert_eq!(row.formula, FORMULA_INELASTIC_CLOSURE);
    assert!(row.same_as.is_empty(), "KA-403 same_as must stay empty");
    assert_eq!(
        row.derivation,
        "docs/derivations/backlash-closure/contact-card.md"
    );

    let card = inelastic_closure_card_from_row(row).expect("parse KA-403 card constants");
    let res = eval_inelastic_closure(&card);

    // Exact rational check for output speed: J_1 = 0.01, dw = 0.5, w_out = 0.01 * 0.5 / 0.06 = 1/12.
    let j1_q = ri(10) * ri(10) * r(1, 10_000);
    let j2_q = r(5, 100);
    let dw_q = r(5, 10);
    let w_q = (&j1_q * &dw_q) / (&j1_q + &j2_q);
    assert_eq!(j1_q, r(1, 100));
    assert_eq!(w_q, r(1, 12));

    let check = check_illustrative_card_against_row(row, row).expect("evaluate KA-403 card");
    for c in &check.checks {
        write_line(format_args!(
            "CARD_VALUE\tKA-403\t{}\t{:.6}\t{}\t{:.6}\t{:.6}\t{:.6}",
            c.name, c.observed, c.unit, c.expected, c.rel_error, c.tolerance_rel
        ));
    }
    assert!(
        check.all_passed(),
        "KA-403 card failed its own row check: {check:?}"
    );
    let t_cross_s = res
        .crossing_time_s
        .expect("KA-403 must carry crossing time (beta_deg and omega_0)");
    assert!((res.j_1 - 0.01).abs() < 1e-12, "J_1={}", res.j_1);
    assert!(
        (res.delta_omega - 0.5).abs() < 1e-12,
        "dw={}",
        res.delta_omega
    );
    assert!(
        (t_cross_s - (0.5 * (PI / 180.0) * 10.0 / 5.0)).abs() < 1e-12
            && (t_cross_s - 0.0174532925).abs() < 1e-7,
        "crossing_time_s={t_cross_s}"
    );
    assert!(
        (res.common_speed_rad_s - 1.0 / 12.0).abs() < 1e-12
            && (res.common_speed_rad_s - 0.0833333333).abs() < 1e-7,
        "output_speed={}",
        res.common_speed_rad_s
    );
}

// ============================================================================
// 3. critical_current_cards
// ============================================================================

#[test]
fn critical_current_cards() {
    let (root, _) = active_root();
    let ka = load_active_ka(&root);

    let row308 = ka.get("KA-308").expect("KA-308 present");
    assert_eq!(row308.fixture, FIXTURE_THERMAL_CHAPTER);
    assert_eq!(row308.formula, FORMULA_THERMAL_CRITICAL_CURRENT);
    assert!(row308.same_as.is_empty(), "KA-308 same_as must stay empty");
    assert_eq!(
        row308.derivation,
        "docs/derivations/thermal-runaway/chapter-card.md"
    );

    let row185 = ka.get("KA-185").expect("KA-185 present");
    assert_eq!(row185.fixture, FIXTURE_THERMAL_CONSTRUCTION);
    assert_eq!(row185.formula, FORMULA_THERMAL_CRITICAL_CURRENT);
    assert!(row185.same_as.is_empty(), "KA-185 same_as must stay empty");
    assert_eq!(
        row185.derivation,
        "docs/derivations/thermal-runaway/construction-card.md"
    );

    let c308 = thermal_card_from_row(row308).expect("parse KA-308 constants");
    let c185 = thermal_card_from_row(row185).expect("parse KA-185 constants");
    let i308 = eval_thermal_critical_current(&c308);
    let i185 = eval_thermal_critical_current(&c185);

    let chk308 = check_illustrative_card_against_row(row308, row308).expect("check KA-308");
    let chk185 = check_illustrative_card_against_row(row185, row185).expect("check KA-185");
    for (id, chk) in [("KA-308", &chk308), ("KA-185", &chk185)] {
        for c in &chk.checks {
            write_line(format_args!(
                "CARD_VALUE\t{id}\t{}\t{:.6}\t{}\t{:.6}\t{:.6}\t{:.6}",
                c.name, c.observed, c.unit, c.expected, c.rel_error, c.tolerance_rel
            ));
        }
        assert!(chk.all_passed(), "{id} failed its own card check: {chk:?}");
    }

    assert!((i308 - 31.9031613611).abs() < 1e-6, "i308={i308}");
    assert!((i185 - 35.8057437020).abs() < 1e-6, "i185={i185}");

    // Third card: the adopted corrected thermal fixture (KA-836, out of scope for N38b-48
    // tagging, kept under its own distinct fixture identity `thermal-runaway-card2`).
    let adopted = adopted_thermal_card();
    let i_adopted = eval_thermal_critical_current(&adopted);
    let s_adopted = adopted_thermal_slope_w_per_k(&adopted, 25.4);
    assert!(
        (i_adopted - 14.6350936048).abs() < 1e-6,
        "adopted card I_crit={i_adopted} (expected 14.635 A)"
    );
    assert!(
        (s_adopted - 1.369159).abs() < 1e-4 && s_adopted > adopted.g,
        "adopted card s={s_adopted} must exceed G={}",
        adopted.g
    );
    let row836 = ka.get("KA-836").expect("KA-836 adopted card present");
    assert_eq!(row836.fixture, FIXTURE_THERMAL_ADOPTED);
    assert_ne!(row836.fixture, row308.fixture);
    assert_ne!(row836.fixture, row185.fixture);
    assert!(row836.same_as.is_empty());
}

// ============================================================================
// 4. swap_fails_rows
// ============================================================================

#[test]
fn swap_fails_rows() {
    let (root, _) = active_root();
    let ka = load_active_ka(&root);

    let ka302 = ka.get("KA-302").expect("KA-302");
    let ka403 = ka.get("KA-403").expect("KA-403");
    let ka308 = ka.get("KA-308").expect("KA-308");
    let ka185 = ka.get("KA-185").expect("KA-185");

    // 1. KA-302 evaluated on KA-403's contact card: 0.0833 vs 0.577 rad/s.
    let s302 = check_illustrative_card_against_row(ka302, ka403).expect("eval KA-302 on contact");
    assert!(
        !s302.all_passed(),
        "KA-302 must fail on contact card: {s302:?}"
    );
    let w302 = s302
        .checks
        .iter()
        .find(|c| c.name == "common_speed")
        .expect("common_speed check");
    assert!(!w302.passed && (w302.observed - 1.0 / 12.0).abs() < 1e-4 && w302.rel_error > 0.80);

    // 2. KA-403 evaluated on KA-302's actuator card: 0.5765 vs 0.083 rad/s.
    let s403 = check_illustrative_card_against_row(ka403, ka302).expect("eval KA-403 on actuator");
    assert!(
        !s403.all_passed(),
        "KA-403 must fail on actuator card: {s403:?}"
    );
    let w403 = s403
        .checks
        .iter()
        .find(|c| c.name == "output_speed")
        .expect("output_speed check");
    assert!(!w403.passed && (w403.observed - 162.0 / 281.0).abs() < 1e-4 && w403.rel_error > 5.0);

    // 3. KA-308 evaluated on KA-185's construction card: 35.81 vs 31.90 A (~12%, outside 0.5%).
    let s308 =
        check_illustrative_card_against_row(ka308, ka185).expect("eval KA-308 on construction");
    assert!(
        !s308.all_passed(),
        "KA-308 must fail on construction card: {s308:?}"
    );
    let i308 = &s308.checks[0];
    assert!(
        !i308.passed && (i308.observed - 35.8057).abs() < 1e-3 && i308.rel_error > 0.10,
        "KA-308 swap check unexpected: {i308:?}"
    );

    // 4. KA-185 evaluated on KA-308's chapter card: 31.90 vs 35.81 A (~11%, outside 0.5%).
    let s185 = check_illustrative_card_against_row(ka185, ka308).expect("eval KA-185 on chapter");
    assert!(
        !s185.all_passed(),
        "KA-185 must fail on chapter card: {s185:?}"
    );
    let i185 = &s185.checks[0];
    assert!(
        !i185.passed && (i185.observed - 31.9032).abs() < 1e-3 && i185.rel_error > 0.10,
        "KA-185 swap check unexpected: {i185:?}"
    );
}

// ============================================================================
// 5. merged_fixture_rejected
// ============================================================================

#[test]
fn merged_fixture_rejected() {
    let ws = real_workspace_root();
    let (ka, report) = load_and_validate(&ws, &ValidationOptions::for_root(&ws))
        .expect("live known_answers.toml validates");
    check_printouts_match(&ws, ka.all(), &report).expect("live printouts match");

    // Stage committed printouts into scratch so we never touch committed files.
    let tmp = scratch_dir("merged-fixture");
    for rel in [SUITE_PRINTOUT_PATH, COVERAGE_PRINTOUT_PATH] {
        let dst = tmp.join(rel);
        fs::create_dir_all(dst.parent().expect("parent")).expect("mkdir");
        fs::copy(ws.join(rel), dst).expect("copy committed printout");
    }

    // Merge KA-302 and KA-403 onto one constants block (KA-302's actuator constants):
    // KA-403's printed output speed would change from 0.083 rad/s to 0.577 rad/s.
    let ka302 = ka.get("KA-302").expect("KA-302");
    let actuator_res =
        eval_inelastic_closure(&inelastic_closure_card_from_row(ka302).expect("parse KA-302 card"));
    let mut merged_rows = ka.all().to_vec();
    let row403 = merged_rows
        .iter_mut()
        .find(|r| r.id == "KA-403")
        .expect("KA-403");
    row403.fixture = FIXTURE_BACKLASH_ACTUATOR.to_owned();
    row403.constants = ka302.constants.clone();
    row403.truth.value = Value::Str(format!(
        "Crossing time β·N/ω₀ = 17.5 ms (17.45 ms); output speed J·N·ω₀/(J·N² + I_out) = {:.3} rad/s ({:.4} rad/s)",
        actuator_res.common_speed_rad_s, actuator_res.common_speed_rad_s
    ));

    let err = check_printouts_match(&tmp, &merged_rows, &report)
        .expect_err("merging KA-302 and KA-403 onto one constants block must fail printout check");
    let msg = err.to_string();
    assert!(
        msg.contains("KA-403") || msg.contains("does not match generated output"),
        "unexpected merged-fixture printout error: {msg}"
    );
}

// ============================================================================
// 6. formula_rows_have_distinct_cards
// ============================================================================

#[test]
fn formula_rows_have_distinct_cards() {
    let (root, is_override) = active_root();
    let ka = load_active_ka(&root);
    check_distinct_cards(ka.all(), KNOWN_ANSWERS_PATH)
        .expect("active registry formula rows must have distinct cards");

    if is_override {
        return;
    }

    // Plant 1: copy KA-302's constants onto KA-403 while keeping distinct fixture names.
    let mut dup_backlash = ka.all().to_vec();
    let c302 = ka.get("KA-302").expect("KA-302").constants.clone();
    dup_backlash
        .iter_mut()
        .find(|r| r.id == "KA-403")
        .expect("KA-403")
        .constants = c302;
    let err1 = check_distinct_cards(&dup_backlash, KNOWN_ANSWERS_PATH)
        .expect_err("identical constants under two backlash fixtures must be rejected");
    let msg1 = err1.to_string();
    assert!(
        msg1.contains("KA-302")
            && msg1.contains("KA-403")
            && msg1.contains(FORMULA_INELASTIC_CLOSURE),
        "unexpected duplicate-card diagnostic: {msg1}"
    );
    // Also verify the full loader validator catches the same plant.
    let err1_val = validate_rows(&dup_backlash, &ValidationOptions::for_root(&root))
        .expect_err("validate_rows must reject duplicate formula card");
    assert_eq!(err1_val.reason, Some(HarnessReason::SameAsInvalid));

    // Plant 2: semantically identical constants written in alternate rational/decimal notation
    // on KA-185 vs KA-308 (e.g. "0.8" == "0.80", "2/10" == "0.20", "393e-5" == "0.00393").
    let mut dup_thermal = ka.all().to_vec();
    let alt_308 = BTreeMap::from([
        ("G".to_owned(), "0.8".to_owned()),
        ("R_0".to_owned(), "2/10".to_owned()),
        ("alpha".to_owned(), "393e-5".to_owned()),
    ]);
    assert!(constants_equal(
        &ka.get("KA-308").expect("KA-308").constants,
        &alt_308
    ));
    dup_thermal
        .iter_mut()
        .find(|r| r.id == "KA-185")
        .expect("KA-185")
        .constants = alt_308;
    let err2 = check_distinct_cards(&dup_thermal, KNOWN_ANSWERS_PATH)
        .expect_err("semantically equal thermal constants under two fixtures must be rejected");
    let msg2 = err2.to_string();
    assert!(
        msg2.contains("KA-185")
            && msg2.contains("KA-308")
            && msg2.contains(FORMULA_THERMAL_CRITICAL_CURRENT),
        "unexpected semantic-duplicate diagnostic: {msg2}"
    );
}

// ============================================================================
// 7. formula_rows_listed
// ============================================================================

#[test]
fn formula_rows_listed() {
    let (root, is_override) = active_root();
    let mut opts = ValidationOptions::for_root(&root);
    opts.check_second_files = !is_override;
    let (ka, report) = load_and_validate(&root, &opts)
        .unwrap_or_else(|e| panic!("known_answers.toml validation failed: {e}"));
    validate_formula_derivations(&root, ka.all(), KNOWN_ANSWERS_PATH)
        .unwrap_or_else(|e| panic!("formula derivation citation check failed: {e}"));
    check_printouts_match(&root, ka.all(), &report)
        .unwrap_or_else(|e| panic!("printout check failed: {e}"));
    let marks = check_illustrative_same_as_and_count(ka.all(), &report, KNOWN_ANSWERS_PATH)
        .unwrap_or_else(|e| panic!("same-fixture marks check failed: {e}"));

    let listings = formula_listings(ka.all()).expect("compute formula listings");
    assert_eq!(
        listings.len(),
        2,
        "expected exactly 2 formula groups, got {listings:?}"
    );

    for group in &listings {
        let line = formula_listing_json(group).expect("encode formula JSON");
        write_line(format_args!("FORMULA_JSON {line}"));
    }
    write_line(format_args!(
        "ILLUSTRATIVE_META {{\"formula_groups\":{},\"same_fixture_marks\":{marks}}}",
        listings.len()
    ));

    let inelastic = listings
        .iter()
        .find(|g| g.formula == FORMULA_INELASTIC_CLOSURE)
        .expect("inelastic-closure group");
    assert_eq!(
        inelastic.formula_derivation,
        formula_derivation_path(FORMULA_INELASTIC_CLOSURE)
    );
    let inelastic_ids: Vec<&str> = inelastic.fixtures.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(inelastic_ids, vec!["KA-302", "KA-403"]);
    assert_eq!(inelastic.fixtures[0].fixture, FIXTURE_BACKLASH_ACTUATOR);
    assert_eq!(inelastic.fixtures[1].fixture, FIXTURE_BACKLASH_CONTACT);
    assert_ne!(inelastic.fixtures[0].fixture, inelastic.fixtures[1].fixture);
    assert!(inelastic.fixtures.iter().all(|r| r.same_as.is_empty()));
    assert_eq!(
        inelastic.fixtures[0].derivation,
        "docs/derivations/backlash-closure/actuator-card.md"
    );
    assert_eq!(
        inelastic.fixtures[1].derivation,
        "docs/derivations/backlash-closure/contact-card.md"
    );

    let thermal = listings
        .iter()
        .find(|g| g.formula == FORMULA_THERMAL_CRITICAL_CURRENT)
        .expect("thermal-critical-current group");
    assert_eq!(
        thermal.formula_derivation,
        formula_derivation_path(FORMULA_THERMAL_CRITICAL_CURRENT)
    );
    let thermal_ids: Vec<&str> = thermal.fixtures.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(thermal_ids, vec!["KA-185", "KA-308"]);
    assert_eq!(thermal.fixtures[0].fixture, FIXTURE_THERMAL_CONSTRUCTION);
    assert_eq!(thermal.fixtures[1].fixture, FIXTURE_THERMAL_CHAPTER);
    assert_ne!(thermal.fixtures[0].fixture, thermal.fixtures[1].fixture);
    assert!(thermal.fixtures.iter().all(|r| r.same_as.is_empty()));
    assert_eq!(
        thermal.fixtures[0].derivation,
        "docs/derivations/thermal-runaway/construction-card.md"
    );
    assert_eq!(
        thermal.fixtures[1].derivation,
        "docs/derivations/thermal-runaway/chapter-card.md"
    );

    // Confirm round-trip serialization preserves `formula` and `constants` identically.
    let reparsed = KnownAnswers::parse_str(&format_registry_toml(ka.all()), KNOWN_ANSWERS_PATH)
        .expect("reparse formatted registry");
    for id in ["KA-185", "KA-302", "KA-308", "KA-403"] {
        assert!(
            ka.get(id)
                .expect("orig")
                .eq_values(reparsed.get(id).expect("reparsed")),
            "roundtrip drifted on {id}"
        );
    }
}

// ============================================================================
// 8. same_fixture_marks_count_is_14
// ============================================================================

#[test]
fn same_fixture_marks_count_is_14() {
    let (root, is_override) = active_root();
    let mut opts = ValidationOptions::for_root(&root);
    opts.check_second_files = !is_override;
    let (ka, report) = load_and_validate(&root, &opts)
        .unwrap_or_else(|e| panic!("known_answers.toml failed validation: {e}"));

    for id in ["KA-185", "KA-302", "KA-308", "KA-403"] {
        let row = ka.get(id).unwrap_or_else(|| panic!("missing {id}"));
        assert!(
            row.same_as.is_empty(),
            "{id} must not carry a same_as mark, found `{}`",
            row.same_as
        );
    }

    let marks = check_illustrative_same_as_and_count(ka.all(), &report, KNOWN_ANSWERS_PATH)
        .unwrap_or_else(|e| panic!("same-fixture marks check failed: {e}"));
    assert_eq!(marks, PLAN_TIME_PRINTED_SAME_AS);
    assert_eq!(report.same_as.printed_count, 14);

    if is_override {
        return;
    }

    // Verify the 835-row plan-time suite carries exactly 14 same-fixture marks as well.
    let seed_bytes = fs::read(root.join(PLAN_TIME_SEED_FIXTURE_PATH)).expect("read plan-time seed");
    let seed_ka = KnownAnswers::parse_bytes(&seed_bytes, PLAN_TIME_SEED_FIXTURE_PATH)
        .expect("parse plan-time seed");
    let seed_marks = seed_ka
        .all()
        .iter()
        .filter(|r| !r.same_as.trim().is_empty())
        .count();
    assert_eq!(seed_marks, 14, "plan-time seed must have exactly 14 marks");

    // Negative control 1: planting `same_as = "KA-185"` on KA-308 with distinct fixtures is
    // refused by `validate_rows` (`SameAsInvalid`).
    let mut planted_distinct = ka.all().to_vec();
    planted_distinct
        .iter_mut()
        .find(|r| r.id == "KA-308")
        .expect("KA-308")
        .same_as = "KA-185".to_owned();
    let err_distinct = validate_rows(&planted_distinct, &ValidationOptions::for_root(&root))
        .expect_err("same_as between KA-308 and KA-185 with distinct fixtures must fail");
    assert_eq!(err_distinct.reason, Some(HarnessReason::SameAsInvalid));

    // Negative control 2: even if fixtures were forced identical so `validate_same_as` accepted
    // the link, `check_illustrative_same_as_and_count` rejects it because the mark count becomes 15.
    let mut planted_unified = planted_distinct;
    let c185 = ka.get("KA-185").expect("KA-185").constants.clone();
    let r308 = planted_unified
        .iter_mut()
        .find(|r| r.id == "KA-308")
        .expect("KA-308");
    r308.fixture = FIXTURE_THERMAL_CONSTRUCTION.to_owned();
    r308.constants = c185;
    let mut u_opts = ValidationOptions::for_root(&root);
    u_opts.check_second_files = false;
    let u_report = validate_rows(&planted_unified, &u_opts).expect("structural validation passes");
    let err_count =
        check_illustrative_same_as_and_count(&planted_unified, &u_report, KNOWN_ANSWERS_PATH)
            .expect_err("adding same_as between KA-308 and KA-185 must fail count == 14 check");
    let msg = err_count.to_string();
    assert!(
        msg.contains("KA-308") && msg.contains("15"),
        "expected diagnostic naming KA-308 and count 15, got: {msg}"
    );
}
