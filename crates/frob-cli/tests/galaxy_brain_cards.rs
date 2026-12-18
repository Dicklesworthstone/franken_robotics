#![deny(unsafe_code)]

//! Integration tests for `RCB-14` Galaxy-Brain Transparency Cards (`--explain-level 0..3`).

use frob_cli::galaxy_brain::{ExplainLevel, GalaxyBrainCard, GalaxyBrainError};

fn sample_card() -> GalaxyBrainCard {
    GalaxyBrainCard {
        subsystem: "design.check".to_owned(),
        verdict: "PASS".to_owned(),
        equation: "margin_ratio = tau_max / tau_peak >= 1.25".to_owned(),
        substituted_values: "10.0 Nm / 6.25 Nm = 1.60 >= 1.25".to_owned(),
        intuition: "Peak wheel torque has 60% headroom above static stall under 12 mm lip climb.".to_owned(),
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
