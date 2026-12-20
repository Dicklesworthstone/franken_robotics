#![forbid(unsafe_code)]

//! Owned integration tests for `frob-foundry` static `authorized=false` enforcement and
//! `ADR-KILL-TOLERANCE-M5` worst-case tolerance boxes (`RCB-09`).

use frob_core::auth::PacketAuthorization;
use frob_core::qty::{Length, Mass};
use frob_core::refusal::RefusalCode;
use frob_foundry::{
    ToleranceContributor, build_non_authorizing_packet, compute_worst_case_stackup,
};
use frob_model::threshold_cart_model;

#[test]
fn foundry_packet_statically_forbids_authorization_and_enacts_worst_case_tolerance_box() {
    let contributors = vec![
        ToleranceContributor {
            part_name: "wheel_hub".to_owned(),
            nominal: Length::new(0.060),
            half_width: Length::new(0.0005),
        },
        ToleranceContributor {
            part_name: "axle_bearing_seat".to_owned(),
            nominal: Length::new(0.015),
            half_width: Length::new(0.0004),
        },
        ToleranceContributor {
            part_name: "chassis_bracket".to_owned(),
            nominal: Length::new(0.025),
            half_width: Length::new(0.0003),
        },
    ];
    let box_res = compute_worst_case_stackup(&contributors);
    // Worst-case sum = 0.0012 m strictly exceeds optimistic Gaussian RSS (~0.000707 m)
    assert!((box_res.worst_case_half_width.value() - 0.0012).abs() < 1e-12);
    assert!(box_res.worst_case_half_width.value() > box_res.refuted_rss_reference.value());

    let model =
        threshold_cart_model("cart-60mm", Length::new(0.060), Mass::new(8.5)).expect("cart model");
    let pkt = build_non_authorizing_packet("threshold-cart-build-v0", &model, box_res);
    assert!(!pkt.authorization.base.execution_authorized.as_bool());
    assert!(!pkt.authorization.base.hardware_safety_signoff.as_bool());
    assert!(!pkt.authorization.base.sim_to_real_certified.as_bool());
    assert!(!pkt.authorization.fabrication_released.as_bool());
    assert_eq!(pkt.reality_line, "reality: no-claim");

    let auth_json = pkt.authorization_json();
    assert!(PacketAuthorization::parse_json(&auth_json).is_ok());

    // Negative control: tampered JSON setting fabrication_released=true is rejected with FROB-REF-816
    let forged = auth_json.replace(
        "\"fabrication_released\":false",
        "\"fabrication_released\":true",
    );
    let err = PacketAuthorization::parse_json(&forged).expect_err("must reject forged release");
    assert_eq!(err.code, RefusalCode::FrobRef816);

    // Scale-normalized RSS stays finite and <= worst-case half-width even at large finite scale (1e200)
    let large = compute_worst_case_stackup(&[
        ToleranceContributor {
            part_name: "a".to_owned(),
            nominal: Length::new(0.0),
            half_width: Length::new(1e200),
        },
        ToleranceContributor {
            part_name: "b".to_owned(),
            nominal: Length::new(0.0),
            half_width: Length::new(1e200),
        },
    ]);
    assert!(large.refuted_rss_reference.value().is_finite());
    assert!(large.refuted_rss_reference.value() < large.worst_case_half_width.value());

    // NaN half-width alongside zero half-widths must propagate NaN into refuted_rss_reference
    // rather than collapsing to 0.0 via f64::max(0.0, NaN).
    let with_nan = compute_worst_case_stackup(&[
        ToleranceContributor {
            part_name: "zero".to_owned(),
            nominal: Length::new(0.01),
            half_width: Length::new(0.0),
        },
        ToleranceContributor {
            part_name: "corrupt".to_owned(),
            nominal: Length::new(0.02),
            half_width: Length::new(f64::NAN),
        },
    ]);
    assert!(with_nan.worst_case_half_width.value().is_nan());
    assert!(with_nan.refuted_rss_reference.value().is_nan());
}
