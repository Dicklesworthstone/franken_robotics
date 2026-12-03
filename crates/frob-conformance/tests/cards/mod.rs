#![deny(unsafe_code)]

//! Worked-card golden conformance suite (`NEG-01`, `cargo test -p frob-conformance --test cards`).
//!
//! Per-card modules `gb_01.rs` .. `gb_41.rs` are added here by card beads `GB-01` .. `GB-41`.
//! This root module hosts the loader's own unit tests, negative controls, tolerance checks,
//! two-lane milestone status checks, metamorphic scaling check, D0 determinism check, and the
//! `cards_registry_complete` coverage lint.

mod gb_08;
mod gb_09;

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use frob_cert::bigint::BigInt;
use frob_cert::rational::Rational;
use frob_conformance::cards::{
    CARDS_DIR_REL, CARDS_TESTS_DIR_REL, CardErrorKind, CardRunResults, Exact, LaneOutcome,
    Milestone, check, default_repo_root, lint_cards_registry, load_workspace_crate_names,
    parse_card_bytes, parse_exact_rational, status, status_for_cards, status_json,
};

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn scratch_dir(label: &str) -> PathBuf {
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let base = env::temp_dir().join(format!("frob-neg01-{label}-{pid}-{seq}"));
    fs::create_dir_all(&base).expect("create scratch dir");
    base
}

fn minimal_card_toml(extra_inputs: &str, outputs: &str, controls: &str, extras: &str) -> String {
    format!(
        r#"schema = "frob.card/1"
id = "synthetic"
title = "Synthetic worked card for loader tests"
owner_crate = "frob-core"
first_milestone = "M0"
arithmetic = "exact"
supports = ["§0.1", "C-01"]
intuition = "Exact synthetic relation for unit testing."
assumptions = ["Inputs are exact rationals."]
flip = ["Changing input doubles the output."]

[[input]]
name = "x"
value = "5/16"
unit = "1"
tag = "illustrative"
{extra_inputs}
{outputs}
{controls}
{extras}
"#
    )
}

const DEFAULT_OUTPUT: &str = r#"[[output]]
name = "y"
value = "5/16"
unit = "1"
printed = "0.3125"
tol_kind = "exact"
"#;

const DEFAULT_CONTROL: &str = r#"[[control]]
name = "wrong-scale"
defect = "multiply by 2"
expect = "y == 5/8 (must differ from golden)"
"#;

#[test]
fn card_loader_parses_minimal() {
    let raw = minimal_card_toml("", DEFAULT_OUTPUT, DEFAULT_CONTROL, "");
    let card = parse_card_bytes(raw.as_bytes(), Some("synthetic"))
        .expect("minimal synthetic card must load cleanly");
    assert_eq!(card.id.as_str(), "synthetic");
    assert_eq!(card.inputs.len(), 1);
    assert_eq!(card.outputs.len(), 1);
    assert_eq!(card.controls.len(), 1);
    assert!(card.citable(), "illustrative-only card is citable");

    // Exact rational equivalence (AC4): "5/16" == "0.3125" == "3125e-4".
    let r_slash = parse_exact_rational("5/16").expect("5/16");
    let r_dec = parse_exact_rational("0.3125").expect("0.3125");
    let r_sci = parse_exact_rational("3125e-4").expect("3125e-4");
    assert_eq!(r_slash, r_dec);
    assert_eq!(r_dec, r_sci);
    assert_eq!(card.inputs[0].value, Exact::Rational(r_slash.clone()));

    let res = check(&card, "y", Exact::Rational(r_sci));
    assert!(res.passed, "3125e-4 must match 5/16 exactly: {res:?}");
}

#[test]
fn card_rejects_float_literal() {
    let raw = r#"schema = "frob.card/1"
id = "synthetic"
title = "Float literal rejection"
owner_crate = "frob-core"
first_milestone = "M0"
arithmetic = "illustrative"
supports = ["§0.1"]
intuition = "Float literals must be rejected."
assumptions = ["Exact string numbers only."]
flip = ["None."]

[[input]]
name = "R0"
value = 0.20
unit = "ohm"
tag = "illustrative"

[[output]]
name = "y"
value = "0.20"
unit = "ohm"
printed = "0.20"
tol_kind = "exact"

[[control]]
name = "zero-r"
defect = "R0 = 0"
expect = "y == 0"
"#;
    let err = parse_card_bytes(raw.as_bytes(), Some("synthetic"))
        .expect_err("TOML float literal must be rejected");
    assert_eq!(err.kind, CardErrorKind::FloatLiteral, "got {err}");
    assert_eq!(
        err.field, "value",
        "error must name the `value` field: {err}"
    );
}

#[test]
fn card_rejects_missing_control() {
    let raw = minimal_card_toml("", DEFAULT_OUTPUT, "", "");
    let err = parse_card_bytes(raw.as_bytes(), Some("synthetic"))
        .expect_err("card without [[control]] must fail validation");
    assert_eq!(err.kind, CardErrorKind::MissingControl, "got {err}");
    assert!(
        err.field.contains("control"),
        "error must name `control`: {err}"
    );
}

#[test]
fn card_rejects_fact_without_source() {
    let bad_fact = r#"
[[input]]
name = "rho"
value = "1.225"
unit = "kg/m^3"
tag = "FACT"
reread = "pending"
"#;
    let raw = minimal_card_toml(bad_fact, DEFAULT_OUTPUT, DEFAULT_CONTROL, "");
    let err = parse_card_bytes(raw.as_bytes(), Some("synthetic"))
        .expect_err("FACT input without source must fail validation");
    assert_eq!(err.kind, CardErrorKind::FactMissingSource, "got {err}");
    assert!(
        err.field.contains("source"),
        "error must name `source`: {err}"
    );
}

#[test]
fn card_printed_roundtrip() {
    let ok_out = r#"[[output]]
name = "ratio"
value = "0.5536688302318253"
unit = "1"
printed = "0.55"
tol_kind = "rel"
tol = "1e-9"
"#;
    let raw_ok = minimal_card_toml("", ok_out, DEFAULT_CONTROL, "");
    parse_card_bytes(raw_ok.as_bytes(), Some("synthetic"))
        .expect("0.5536688302318253 rounds to 0.55");

    let bad_out = ok_out.replace("printed = \"0.55\"", "printed = \"0.57\"");
    let raw_bad = minimal_card_toml("", &bad_out, DEFAULT_CONTROL, "");
    let err = parse_card_bytes(raw_bad.as_bytes(), Some("synthetic"))
        .expect_err("0.5536688302318253 must not accept printed 0.57");
    assert_eq!(err.kind, CardErrorKind::PrintedMismatch, "got {err}");
    assert!(err.field.contains("printed"), "got {err}");
}

#[test]
fn card_printed_half_even() {
    // 2.5 -> 2 (even) passes; 3 fails.
    let out_2 = r#"[[output]]
name = "half"
value = "2.5"
unit = "1"
printed = "2"
tol_kind = "exact"
"#;
    parse_card_bytes(
        minimal_card_toml("", out_2, DEFAULT_CONTROL, "").as_bytes(),
        Some("synthetic"),
    )
    .expect("2.5 half-to-even rounds to 2");

    let out_3 = out_2.replace("printed = \"2\"", "printed = \"3\"");
    let err_3 = parse_card_bytes(
        minimal_card_toml("", &out_3, DEFAULT_CONTROL, "").as_bytes(),
        Some("synthetic"),
    )
    .expect_err("2.5 half-to-even must reject 3");
    assert_eq!(err_3.kind, CardErrorKind::PrintedMismatch, "got {err_3}");

    // 7.69230769 -> 7.7 passes; 7.8 fails (discrepancy-list case).
    let out_77 = r#"[[output]]
name = "disc"
value = "7.69230769"
unit = "1"
printed = "7.7"
tol_kind = "rel"
tol = "1e-9"
"#;
    parse_card_bytes(
        minimal_card_toml("", out_77, DEFAULT_CONTROL, "").as_bytes(),
        Some("synthetic"),
    )
    .expect("7.69230769 rounds to 7.7");

    let out_78 = out_77.replace("printed = \"7.7\"", "printed = \"7.8\"");
    let err_78 = parse_card_bytes(
        minimal_card_toml("", &out_78, DEFAULT_CONTROL, "").as_bytes(),
        Some("synthetic"),
    )
    .expect_err("7.69230769 must reject 7.8");
    assert_eq!(err_78.kind, CardErrorKind::PrintedMismatch, "got {err_78}");
}

#[test]
fn card_tolerance_kinds() {
    let outputs = r#"[[output]]
name = "rel_one"
value = "1"
unit = "1"
printed = "1"
tol_kind = "rel"
tol = "1e-9"

[[output]]
name = "abs_ten"
value = "10"
unit = "1"
printed = "10"
tol_kind = "abs"
tol = "1e-3"

[[output]]
name = "enum_count"
value = "616"
unit = "count"
printed = "616"
tol_kind = "count"

[[output]]
name = "pos_zero"
value = "0x00000000"
unit = "bits"
unprinted = true
tol_kind = "bits"
width = 32
"#;
    let card = parse_card_bytes(
        minimal_card_toml("", outputs, DEFAULT_CONTROL, "").as_bytes(),
        Some("synthetic"),
    )
    .expect("tolerance card must load");

    // rel 1e-9: accepts 1 + 5e-10, rejects 1 + 2e-9.
    assert!(
        check(&card, "rel_one", Exact::from_f64(1.0 + 5e-10).expect("f64")).passed,
        "1 + 5e-10 within rel 1e-9"
    );
    assert!(
        !check(&card, "rel_one", Exact::from_f64(1.0 + 2e-9).expect("f64")).passed,
        "1 + 2e-9 exceeds rel 1e-9"
    );

    // abs 1e-3: accepts 10.0005, rejects 10.002.
    assert!(
        check(
            &card,
            "abs_ten",
            Exact::parse_rational("10.0005").expect("r")
        )
        .passed
    );
    assert!(
        !check(
            &card,
            "abs_ten",
            Exact::parse_rational("10.002").expect("r")
        )
        .passed
    );

    // count: accepts 616, rejects 615.
    assert!(check(&card, "enum_count", Exact::Count(616)).passed);
    assert!(!check(&card, "enum_count", Exact::Count(615)).passed);

    // bits: distinguishes +0.0 from -0.0.
    assert!(check(&card, "pos_zero", Exact::f32_bits(0.0_f32)).passed);
    assert!(!check(&card, "pos_zero", Exact::f32_bits(-0.0_f32)).passed);
}

#[test]
fn card_status_not_run_is_not_pass() {
    let pending_fact = r#"
[[input]]
name = "mu"
value = "0.8"
unit = "1"
tag = "FACT"
source = "SRC-PUB-001"
reread = "pending"
"#;
    let raw = minimal_card_toml(pending_fact, DEFAULT_OUTPUT, DEFAULT_CONTROL, "")
        .replace("first_milestone = \"M0\"", "first_milestone = \"M2\"");
    let card = parse_card_bytes(raw.as_bytes(), Some("synthetic")).expect("M2 card loads");
    assert!(
        !card.citable(),
        "card with pending FACT input must report citable = false"
    );

    let mut runs = CardRunResults::default();
    runs.lane_a.insert("synthetic".to_owned(), Ok(()));
    runs.lane_b.insert("synthetic".to_owned(), Ok(())); // gated out at M0 because card is M2
    runs.controls_caught.insert("synthetic".to_owned(), 1);

    let report = status_for_cards(&[card], Milestone::M0, &runs);
    assert_eq!(report.cards.len(), 1);
    let st = &report.cards[0];
    assert_eq!(st.lane_a, LaneOutcome::Pass);
    assert_eq!(
        st.lane_b,
        LaneOutcome::NotRun {
            waiting_for: Milestone::M2
        },
        "M2 card built at M0 must report lane B `not run`, never `pass`"
    );
    assert!(!st.citable);
    assert_eq!(report.summary.lane_b_pass, 0);
    assert_eq!(report.summary.lane_b_not_run, 1);
    assert_eq!(report.summary.uncitable_cards, 1);
}

#[test]
fn card_mechanism_milestones() {
    let extras = r#"[[mechanism]]
name = "hash_check_m0"
first_milestone = "M0"

[[mechanism]]
name = "rewrite_trace_m4"
first_milestone = "M4"

[[surface]]
verb = "actuator.thermal"
first_milestone = "M2"
args = ["<card>", "--current", "20A"]
map = { y = "equilibrium.rise_K" }
"#;
    let raw = minimal_card_toml("", DEFAULT_OUTPUT, DEFAULT_CONTROL, extras);
    let card = parse_card_bytes(raw.as_bytes(), Some("synthetic"))
        .expect("card with mixed mechanism/surface milestones loads");

    let mut runs = CardRunResults::default();
    runs.lane_a.insert("synthetic".to_owned(), Ok(()));
    runs.lane_b.insert("synthetic".to_owned(), Ok(()));
    runs.mechanisms
        .insert(("synthetic".to_owned(), "hash_check_m0".to_owned()), Ok(()));
    runs.controls_caught.insert("synthetic".to_owned(), 1);

    let report = status_for_cards(&[card], Milestone::M0, &runs);
    let st = &report.cards[0];
    assert_eq!(st.lane_b, LaneOutcome::Pass);
    assert_eq!(st.mechanisms[0].outcome, LaneOutcome::Pass);
    assert_eq!(
        st.mechanisms[1].outcome,
        LaneOutcome::NotRun {
            waiting_for: Milestone::M4
        }
    );
    assert_eq!(
        st.mechanisms[1].outcome.display_with_milestone(),
        "not run (M4)"
    );
    assert_eq!(
        st.surfaces[0].outcome,
        LaneOutcome::NotRun {
            waiting_for: Milestone::M2
        }
    );
    assert_eq!(
        st.surfaces[0].outcome.display_with_milestone(),
        "not run (M2)"
    );

    // Summary counts the two `not run` items separately from passes.
    assert_eq!(report.summary.lane_b_pass, 1);
    assert_eq!(report.summary.mechanisms_pass, 1);
    assert_eq!(report.summary.mechanisms_not_run, 1);
    assert_eq!(report.summary.surfaces_pass, 0);
    assert_eq!(report.summary.surfaces_not_run, 1);
    assert_eq!(report.summary.total_not_run, 2);
}

#[test]
fn card_printed_conventions() {
    // "2000.6" with printed "2000" (1 sig fig) passes.
    let out_2000 = r#"[[output]]
name = "big"
value = "2000.6"
unit = "1"
printed = "2000"
tol_kind = "rel"
tol = "1e-9"
"#;
    parse_card_bytes(
        minimal_card_toml("", out_2000, DEFAULT_CONTROL, "").as_bytes(),
        Some("synthetic"),
    )
    .expect("2000.6 rounded to 1 sig fig matches 2000");

    // Same with printed_sig = 4 fails (rounds to 2001 != 2000).
    let out_2000_sig4 = format!("{out_2000}printed_sig = 4\n");
    let err_sig4 = parse_card_bytes(
        minimal_card_toml("", &out_2000_sig4, DEFAULT_CONTROL, "").as_bytes(),
        Some("synthetic"),
    )
    .expect_err("2000.6 with printed_sig = 4 must fail against 2000");
    assert_eq!(
        err_sig4.kind,
        CardErrorKind::PrintedMismatch,
        "got {err_sig4}"
    );

    // "2,000" rejected as malformed.
    let out_comma = out_2000.replace("printed = \"2000\"", "printed = \"2,000\"");
    let err_comma = parse_card_bytes(
        minimal_card_toml("", &out_comma, DEFAULT_CONTROL, "").as_bytes(),
        Some("synthetic"),
    )
    .expect_err("printed `2,000` must be rejected as malformed");
    assert_eq!(
        err_comma.kind,
        CardErrorKind::MalformedPrinted,
        "got {err_comma}"
    );

    // "0.33%" rejected as malformed.
    let out_pct = r#"[[output]]
name = "pct"
value = "0.0033"
unit = "1"
printed = "0.33%"
tol_kind = "rel"
tol = "1e-9"
"#;
    let err_pct = parse_card_bytes(
        minimal_card_toml("", out_pct, DEFAULT_CONTROL, "").as_bytes(),
        Some("synthetic"),
    )
    .expect_err("printed `0.33%` must be rejected as malformed");
    assert_eq!(
        err_pct.kind,
        CardErrorKind::MalformedPrinted,
        "got {err_pct}"
    );
}

#[test]
fn card_value_kinds() {
    let outputs = r#"[[output]]
name = "verdict"
value = "rejected"
unit = ""
unprinted = true
tol_kind = "exact"

[[output]]
name = "one_f32"
value = "0x3F800000"
unit = "bits"
unprinted = true
tol_kind = "bits"
width = 32

[[output]]
name = "zero_f32"
value = "0x00000000"
unit = "bits"
unprinted = true
tol_kind = "bits"
width = 32

[[output]]
name = "vec4"
value = ["160", "130", "110", "0"]
unit = "N"
unprinted = true
tol_kind = "exact"

[[output]]
name = "mat2x2"
value = [["-0.8", "0"], ["8.829", "-0.8"]]
unit = "1"
unprinted = true
tol_kind = "rel"
tol = "1e-9"
"#;
    let card = parse_card_bytes(
        minimal_card_toml("", outputs, DEFAULT_CONTROL, "").as_bytes(),
        Some("synthetic"),
    )
    .expect("value-kinds card must load");

    // Token compares by string.
    assert!(check(&card, "verdict", Exact::Token("rejected".to_owned())).passed);
    assert!(!check(&card, "verdict", Exact::Token("accepted".to_owned())).passed);

    // Bits: 0x3F800000 == 1.0f32; 0x00000000 != 0x80000000.
    assert!(check(&card, "one_f32", Exact::f32_bits(1.0_f32)).passed);
    assert!(
        check(
            &card,
            "zero_f32",
            Exact::Bits {
                width: 32,
                bits: 0x0000_0000
            }
        )
        .passed
    );
    assert!(
        !check(
            &card,
            "zero_f32",
            Exact::Bits {
                width: 32,
                bits: 0x8000_0000
            }
        )
        .passed
    );

    // 4-element vector: passes exact, fails when one element is off.
    let v_ok = Exact::Vector(vec![
        Rational::from_i64(160),
        Rational::from_i64(130),
        Rational::from_i64(110),
        Rational::from_i64(0),
    ]);
    assert!(check(&card, "vec4", v_ok).passed);
    let v_bad = Exact::Vector(vec![
        Rational::from_i64(160),
        Rational::from_i64(130),
        Rational::from_i64(111),
        Rational::from_i64(0),
    ]);
    assert!(!check(&card, "vec4", v_bad).passed);

    // 2x2 matrix: passes within rel 1e-9, fails if one cell is off.
    assert!(
        check(
            &card,
            "mat2x2",
            Exact::from_f64_matrix(&[&[-0.8, 0.0], &[8.829, -0.8]]).expect("mat")
        )
        .passed
    );
    assert!(
        !check(
            &card,
            "mat2x2",
            Exact::from_f64_matrix(&[&[-0.8, 0.0], &[8.830, -0.8]]).expect("mat")
        )
        .passed
    );

    // `unprinted = true` WITH `printed` is rejected.
    let both = r#"[[output]]
name = "both"
value = "1"
unit = "1"
printed = "1"
unprinted = true
tol_kind = "exact"
"#;
    let err_both = parse_card_bytes(
        minimal_card_toml("", both, DEFAULT_CONTROL, "").as_bytes(),
        Some("synthetic"),
    )
    .expect_err("unprinted + printed together must be rejected");
    assert_eq!(
        err_both.kind,
        CardErrorKind::UnprintedWithPrinted,
        "got {err_both}"
    );

    // Neither `printed` nor `unprinted = true` is rejected.
    let neither = r#"[[output]]
name = "neither"
value = "1"
unit = "1"
tol_kind = "exact"
"#;
    let err_neither = parse_card_bytes(
        minimal_card_toml("", neither, DEFAULT_CONTROL, "").as_bytes(),
        Some("synthetic"),
    )
    .expect_err("missing printed without unprinted = true must be rejected");
    assert_eq!(
        err_neither.kind,
        CardErrorKind::MissingPrinted,
        "got {err_neither}"
    );
}

fn write_dummy_card(cards_dir: &Path, id: &str, milestone: &str) {
    let body = format!(
        r#"schema = "frob.card/1"
id = "{id}"
title = "Dummy card {id}"
owner_crate = "frob-core"
first_milestone = "{milestone}"
arithmetic = "exact"
supports = ["§0.1"]
intuition = "Synthetic scratch card."
assumptions = ["None."]
flip = ["None."]

[[input]]
name = "x"
value = "1"
unit = "1"
tag = "illustrative"

[[output]]
name = "y"
value = "1"
unit = "1"
printed = "1"
tol_kind = "exact"

[[control]]
name = "flip"
defect = "negate"
expect = "y == -1"
"#
    );
    fs::write(cards_dir.join(format!("{id}.toml")), body).expect("write dummy card");
}

fn write_dummy_card_test(tests_dir: &Path, num: &str, include_controls: bool) {
    let mut body =
        format!("#[test]\nfn gb_{num}_reference() {{}}\n\n#[test]\nfn gb_{num}_mechanism() {{}}\n");
    if include_controls {
        body.push_str(&format!("\n#[test]\nfn gb_{num}_controls() {{}}\n"));
    }
    fs::write(tests_dir.join(format!("gb_{num}.rs")), body).expect("write dummy test");
}

#[test]
fn cards_registry_complete() {
    let root = default_repo_root();
    let live_cards_dir = root.join(CARDS_DIR_REL);
    let live_tests_dir = root.join(CARDS_TESTS_DIR_REL);
    let ws_crates = load_workspace_crate_names(&root).expect("load workspace crates");

    let env_expect = match env::var("FROB_CARDS_EXPECT_THROUGH") {
        Ok(raw) if !raw.trim().is_empty() => Some(Milestone::parse(&raw).unwrap_or_else(|| {
            panic!("invalid FROB_CARDS_EXPECT_THROUGH={raw:?}; expected M0..M8")
        })),
        _ => None,
    };

    let live_report = lint_cards_registry(&live_cards_dir, &live_tests_dir, &ws_crates, env_expect)
        .expect("live cards registry lint must run");
    assert_eq!(
        live_report.indexed_cards, 41,
        "INDEX.toml must hold 41 cards"
    );
    assert!(
        live_report.is_ok(),
        "live cards registry failed coverage lint (expect_through={env_expect:?}): {:?}",
        live_report.findings
    );

    // With zero cards on file and expect_through=M0, fails naming all five M0 cards.
    if live_report.present_cards.is_empty() {
        assert_eq!(live_report.missing_cards.len(), 41);
        let m0_fail = lint_cards_registry(
            &live_cards_dir,
            &live_tests_dir,
            &ws_crates,
            Some(Milestone::M0),
        )
        .expect("M0 check");
        let missing_ids: BTreeSet<&str> = m0_fail
            .findings
            .iter()
            .filter(|f| f.code == "missing-expected-card")
            .filter_map(|f| f.card_id.as_deref())
            .collect();
        let expected_m0: BTreeSet<&str> = ["GB-01", "GB-08", "GB-09", "GB-18", "GB-25"]
            .into_iter()
            .collect();
        assert_eq!(
            missing_ids, expected_m0,
            "FROB_CARDS_EXPECT_THROUGH=M0 with zero cards must name the 5 M0 cards"
        );
    }

    // Scratch negative control 1: planted extra file GB-42.toml fails.
    let s1 = scratch_dir("extra");
    let s1_cards = s1.join("cards");
    let s1_tests = s1.join("tests");
    fs::create_dir_all(&s1_cards).expect("mkdir");
    fs::create_dir_all(&s1_tests).expect("mkdir");
    fs::copy(
        live_cards_dir.join("INDEX.toml"),
        s1_cards.join("INDEX.toml"),
    )
    .expect("copy index");
    write_dummy_card(&s1_cards, "GB-42", "M0");
    let r1 = lint_cards_registry(&s1_cards, &s1_tests, &ws_crates, None).expect("lint s1");
    assert!(
        r1.findings
            .iter()
            .any(|f| f.code == "extra-card-file" && f.card_id.as_deref() == Some("GB-42")),
        "extra file GB-42.toml must fail lint: {:?}",
        r1.findings
    );

    // Scratch negative control 2: planted missing test kind (GB-01 missing gb_01_controls).
    let s2 = scratch_dir("missing-kind");
    let s2_cards = s2.join("cards");
    let s2_tests = s2.join("tests");
    fs::create_dir_all(&s2_cards).expect("mkdir");
    fs::create_dir_all(&s2_tests).expect("mkdir");
    fs::copy(
        live_cards_dir.join("INDEX.toml"),
        s2_cards.join("INDEX.toml"),
    )
    .expect("copy index");
    write_dummy_card(&s2_cards, "GB-01", "M0");
    write_dummy_card_test(&s2_tests, "01", false);
    let r2 = lint_cards_registry(&s2_cards, &s2_tests, &ws_crates, None).expect("lint s2");
    assert!(
        r2.findings.iter().any(|f| {
            f.code == "missing-test-kind"
                && f.card_id.as_deref() == Some("GB-01")
                && f.message.contains("gb_01_controls")
        }),
        "missing gb_01_controls must fail lint: {:?}",
        r2.findings
    );

    // Scratch negative control 3: FROB_CARDS_EXPECT_THROUGH=M1 on a scratch registry holding
    // only the five M0 cards passes M0 and fails M1 naming all thirteen M1 cards.
    let s3 = scratch_dir("expect-m1");
    let s3_cards = s3.join("cards");
    let s3_tests = s3.join("tests");
    fs::create_dir_all(&s3_cards).expect("mkdir");
    fs::create_dir_all(&s3_tests).expect("mkdir");
    fs::copy(
        live_cards_dir.join("INDEX.toml"),
        s3_cards.join("INDEX.toml"),
    )
    .expect("copy index");
    for (id, num) in [
        ("GB-01", "01"),
        ("GB-08", "08"),
        ("GB-09", "09"),
        ("GB-18", "18"),
        ("GB-25", "25"),
    ] {
        write_dummy_card(&s3_cards, id, "M0");
        write_dummy_card_test(&s3_tests, num, true);
    }
    let r3_m0 = lint_cards_registry(&s3_cards, &s3_tests, &ws_crates, Some(Milestone::M0))
        .expect("lint s3 M0");
    assert!(
        r3_m0.is_ok(),
        "five M0 cards with all 3 test kinds must pass M0: {:?}",
        r3_m0.findings
    );
    let r3_m1 = lint_cards_registry(&s3_cards, &s3_tests, &ws_crates, Some(Milestone::M1))
        .expect("lint s3 M1");
    let missing_m1: BTreeSet<&str> = r3_m1
        .findings
        .iter()
        .filter(|f| f.code == "missing-expected-card")
        .filter_map(|f| f.card_id.as_deref())
        .collect();
    let expected_m1: BTreeSet<&str> = [
        "GB-02", "GB-03", "GB-05", "GB-06", "GB-10", "GB-11", "GB-12", "GB-13", "GB-19", "GB-23",
        "GB-24", "GB-30", "GB-31",
    ]
    .into_iter()
    .collect();
    assert_eq!(
        missing_m1, expected_m1,
        "FROB_CARDS_EXPECT_THROUGH=M1 with only M0 cards must name all 13 M1 cards"
    );
}

#[test]
fn card_metamorphic_scaling_and_d0_determinism() {
    // Metamorphic relation: scaling every input and output by a power of two (2^k) leaves an
    // `exact` verdict unchanged.
    for shift in [0u32, 1, 3, 7, 12] {
        let scale = BigInt::one().shl_bits(shift as usize).expect("2^k");
        let scale_rat = Rational::new(scale, BigInt::one()).expect("rat");
        let base_x = parse_exact_rational("5/16").expect("5/16");
        let base_y = parse_exact_rational("15/16").expect("15/16");
        let sx = base_x.mul(&scale_rat).expect("mul");
        let sy = base_y.mul(&scale_rat).expect("mul");

        let raw = format!(
            r#"schema = "frob.card/1"
id = "synthetic"
title = "Power-of-two scaled exact card"
owner_crate = "frob-core"
first_milestone = "M0"
arithmetic = "exact"
supports = ["§0.1"]
intuition = "y = 3x is scale invariant."
assumptions = ["Linear exact relation."]
flip = ["Non-linear term."]

[[input]]
name = "x"
value = "{}"
unit = "1"
tag = "illustrative"

[[output]]
name = "y"
value = "{}"
unit = "1"
unprinted = true
tol_kind = "exact"

[[control]]
name = "wrong-factor"
defect = "y = 2x"
expect = "differs from 3x"
"#,
            sx.to_slash_string(),
            sy.to_slash_string(),
        );
        let card = parse_card_bytes(raw.as_bytes(), Some("synthetic")).expect("scaled card loads");
        let Exact::Rational(in_x) = &card.inputs[0].value else {
            panic!("expected rational input");
        };
        let computed_y = in_x.mul(&Rational::from_i64(3)).expect("3*x");
        assert!(
            check(&card, "y", Exact::Rational(computed_y)).passed,
            "power-of-two scale 2^{shift} must preserve exact verdict"
        );
    }

    // Determinism (D0): parse_card_bytes and status_json are byte-identical on repeated calls.
    let raw = minimal_card_toml("", DEFAULT_OUTPUT, DEFAULT_CONTROL, "");
    let c1 = parse_card_bytes(raw.as_bytes(), Some("synthetic")).expect("parse 1");
    let c2 = parse_card_bytes(raw.as_bytes(), Some("synthetic")).expect("parse 2");
    assert_eq!(c1, c2);

    let mut runs = CardRunResults::default();
    runs.lane_a.insert("synthetic".to_owned(), Ok(()));
    runs.lane_b.insert("synthetic".to_owned(), Ok(()));
    runs.controls_caught.insert("synthetic".to_owned(), 1);
    let r1 = status_for_cards(&[c1], Milestone::M0, &runs);
    let r2 = status_for_cards(&[c2], Milestone::M0, &runs);
    let j1 = status_json(&r1).expect("json 1");
    let j2 = status_json(&r2).expect("json 2");
    assert_eq!(j1, j2, "status_json must be byte-identical D0");
    assert!(j1.contains("\"schema\":\"frob.cards.status/1\""));

    // Live status() executes cleanly on the empty live registry.
    let _live_rows = status();
}
