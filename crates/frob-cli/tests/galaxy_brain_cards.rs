#![deny(unsafe_code)]

//! Integration tests for `RCB-14` Galaxy-Brain Transparency Cards (`--explain-level 0..3`).

use frob_cli::galaxy_brain::{ExplainLevel, GalaxyBrainCard, GalaxyBrainError};

fn sample_card() -> GalaxyBrainCard {
    GalaxyBrainCard {
        subsystem: "design.check".to_owned(),
        verdict: "PASS".to_owned(),
        equation: "margin_ratio = tau_max / tau_peak >= 1.25".to_owned(),
        substituted_values: "10.0 Nm / 6.25 Nm = 1.60 >= 1.25".to_owned(),
        intuition: "Peak wheel torque has 60% headroom above static stall under 12 mm lip climb."
            .to_owned(),
        validity_assumptions: "Dry tile mu=0.60, rigid rim, E0 referee step 1/480 s.".to_owned(),
        what_would_change_decision: "Drop in mu below 0.35 or +40% chassis payload.".to_owned(),
        raw_witness_json: Some(r#"{"peak_tau_nm":6.25,"lip_mm":12}"#.to_owned()),
    }
}

#[test]
fn explain_levels_0_through_3_render_cleanly() {
    let card = sample_card();
    assert_eq!(ExplainLevel::from_u8(0), Ok(ExplainLevel::Level0Verdict));
    assert_eq!(ExplainLevel::from_u8(3), Ok(ExplainLevel::Level3Witness));
    assert!(matches!(
        ExplainLevel::from_u8(4),
        Err(GalaxyBrainError::InvalidExplainLevel(4))
    ));

    let l0 = card.render(ExplainLevel::Level0Verdict).expect("L0");
    assert!(l0.contains("verdict=PASS"));
    assert!(!l0.contains("equation:"));

    let l2 = card.render(ExplainLevel::Level2Card).expect("L2");
    for field in [
        "equation:",
        "substituted_values:",
        "intuition:",
        "validity_assumptions:",
        "what_would_change_decision:",
    ] {
        assert!(l2.contains(field), "Level 2 missing {field}");
    }

    let l3 = card.render(ExplainLevel::Level3Witness).expect("L3");
    assert!(l3.contains("raw_witness:"));
}

#[test]
fn negative_control_omitting_mandatory_field_fails_level_2() {
    let mut bad = sample_card();
    bad.what_would_change_decision = "   ".to_owned();
    let err = bad.render(ExplainLevel::Level2Card);
    assert_eq!(
        err,
        Err(GalaxyBrainError::MissingMandatoryField(
            "what_would_change_decision"
        ))
    );
}

#[test]
fn live_frob_binary_renders_explain_levels_0_through_3() {
    use std::process::Command;

    let bin = env!("CARGO_BIN_EXE_frob");
    let run = |args: &[&str]| {
        Command::new(bin)
            .env_remove("FROB_DISPATCH")
            .env_remove("FROB_SESSION")
            .args(args)
            .output()
            .expect("invoke compiled frob binary")
    };

    // Level 0: concise verdict only, no equation/witness disclosure.
    let l0 = run(&["capabilities", "--no-daemon", "--explain-level", "0"]);
    assert_eq!(l0.status.code(), Some(0), "{l0:?}");
    assert!(l0.stderr.is_empty(), "{l0:?}");
    let l0_out = String::from_utf8(l0.stdout).expect("utf8");
    assert!(l0_out.contains("[capabilities] verdict=PASS"), "{l0_out}");
    assert!(!l0_out.contains("equation:"), "{l0_out}");

    // Level 1: intuition + substituted values.
    let l1 = run(&["capabilities", "--no-daemon", "--explain-level=1"]);
    assert_eq!(l1.status.code(), Some(0), "{l1:?}");
    assert!(l1.stderr.is_empty(), "{l1:?}");
    let l1_out = String::from_utf8(l1.stdout).expect("utf8");
    assert!(
        l1_out.contains("intuition=") && l1_out.contains("values="),
        "{l1_out}"
    );

    // Level 2: all 5 mandatory Galaxy-Brain Card fields non-empty.
    let l2 = run(&["capabilities", "--no-daemon", "--explain-level", "2"]);
    assert_eq!(l2.status.code(), Some(0), "{l2:?}");
    assert!(l2.stderr.is_empty(), "{l2:?}");
    let l2_out = String::from_utf8(l2.stdout).expect("utf8");
    for field in [
        "equation:",
        "substituted_values:",
        "intuition:",
        "validity_assumptions:",
        "what_would_change_decision:",
    ] {
        assert!(
            l2_out.contains(field),
            "Level 2 missing `{field}`: {l2_out}"
        );
    }
    assert!(!l2_out.contains("raw_witness:"), "{l2_out}");

    // Level 3: includes canonical raw JSON envelope witness terminated by a single newline.
    let l3 = run(&["capabilities", "--no-daemon", "--explain-level", "3"]);
    assert_eq!(l3.status.code(), Some(0), "{l3:?}");
    assert!(l3.stderr.is_empty(), "{l3:?}");
    let l3_out = String::from_utf8(l3.stdout).expect("utf8");
    let (_, witness) = l3_out
        .split_once("raw_witness: ")
        .expect("Level 3 must emit raw_witness:");
    assert!(
        witness.ends_with('\n') && !witness.starts_with(char::is_whitespace),
        "raw_witness must be a single canonical newline-terminated stream line: {witness:?}"
    );
    let checked = frob_verbs::envelope::check_stream(witness.as_bytes())
        .expect("raw_witness must be a valid canonical frob.envelope/1 stream");
    assert_eq!(checked.envelope.exit().code(), 0);
}

#[test]
fn level_3_wire_envelope_raw_witness_stream_requires_trailing_newline() {
    use frob_verbs::dispatch::WireEnvelope;
    use frob_verbs::envelope::{StreamError, check_stream, embedded_registry};
    use frob_verbs::operator;
    use frob_verbs::registry::VERBS;

    let registry = embedded_registry().expect("embedded refusal registry");
    let entry = VERBS
        .iter()
        .find(|v| v.name == "capabilities")
        .expect("capabilities verb");
    let env = operator::help(entry, registry).expect("help envelope");
    let wire = WireEnvelope::from_envelope(&env, registry).expect("canonical wire envelope");
    let card = GalaxyBrainCard::from_wire_envelope(&wire);
    let rendered = card
        .render(ExplainLevel::Level3Witness)
        .expect("Level 3 render");
    let (_, raw_line) = rendered
        .split_once("raw_witness: ")
        .expect("Level 3 must emit raw_witness:");

    // Without the trailing stream newline (as `str::trim` would strip), check_stream rejects.
    assert!(matches!(
        check_stream(raw_line.as_bytes()),
        Err(StreamError::Unterminated)
    ));

    // With the single trailing newline emitted by `writeln!(out, "{rendered}")`, it parses cleanly.
    let stream = format!("{raw_line}\n");
    let checked = check_stream(stream.as_bytes()).expect("newline-terminated raw_witness parses");
    assert_eq!(checked.envelope.exit().code(), 0);
}

#[test]
fn live_frob_binary_rejects_invalid_explain_level_and_preserves_json_envelope() {
    use std::process::Command;

    let bin = env!("CARGO_BIN_EXE_frob");
    let run = |args: &[&str]| {
        Command::new(bin)
            .env_remove("FROB_DISPATCH")
            .env_remove("FROB_SESSION")
            .args(args)
            .output()
            .expect("invoke compiled frob binary")
    };

    // Out-of-range, negative, and missing values fail closed with FROB-REF-802 exit 3.
    for bad_args in [
        &[
            "capabilities",
            "--no-daemon",
            "--explain-level",
            "4",
            "--json",
        ][..],
        &[
            "capabilities",
            "--no-daemon",
            "--explain-level=-1",
            "--json",
        ][..],
        &["capabilities", "--no-daemon", "--explain-level", "--json"][..],
    ] {
        let out = run(bad_args);
        assert_eq!(out.status.code(), Some(3), "{bad_args:?} -> {out:?}");
        assert!(out.stderr.is_empty(), "{bad_args:?} -> {out:?}");
        let parsed = frob_verbs::envelope::check_stream(&out.stdout)
            .expect("single validated refusal envelope");
        assert_eq!(parsed.envelope.exit().code(), 3);
        let refusal = parsed.envelope.tree().get("refusal").expect("refusal");
        assert_eq!(
            refusal
                .get("code")
                .and_then(frob_verbs::envelope::Tree::as_str),
            Some("FROB-REF-802")
        );
        assert_eq!(
            refusal
                .get("pointer")
                .and_then(frob_verbs::envelope::Tree::as_str),
            Some("/explain_level")
        );
    }

    // --json + valid --explain-level preserves strict N32a-03 single canonical envelope on stdout.
    let json_out = run(&[
        "capabilities",
        "--no-daemon",
        "--explain-level",
        "2",
        "--json",
    ]);
    assert_eq!(json_out.status.code(), Some(0), "{json_out:?}");
    assert!(json_out.stderr.is_empty(), "{json_out:?}");
    let parsed = frob_verbs::envelope::check_stream(&json_out.stdout)
        .expect("strict single canonical JSON envelope under --json --explain-level");
    assert_eq!(parsed.envelope.exit().code(), 0);
}
