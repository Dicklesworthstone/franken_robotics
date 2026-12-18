#![forbid(unsafe_code)]

//! Owned integration tests for `frob-design` `.fbot` parsing, dimensional checks, and lens laws (`RCB-07A`).

use frob_design::{
    Dimension, FieldValue, LensError, SiUnit, get_field, parse_fbot, put_field,
    render_canonical_fbot,
};

#[test]
fn fbot_dimensional_check_rejects_unit_mismatch_and_lenses_satisfy_getput_putget() {
    let good_src = r#"
name = "threshold-cart-60mm"
family = "cart-2wd"
wheel_radius = 60 mm
chassis_mass = 8.5 kg
axle_torque = 2.4 N*m
"#;
    let doc = parse_fbot(good_src).expect("parse valid .fbot");
    assert!((doc.length_param("wheel_radius").expect("r").value() - 0.060).abs() < 1e-12);
    assert!((doc.mass_param("chassis_mass").expect("m").value() - 8.5).abs() < 1e-12);
    assert!((doc.torque_param("axle_torque").expect("tau").value() - 2.4).abs() < 1e-12);

    // GetPut law: put(s, get(s)) == s
    let orig_r = get_field(&doc, "wheel_radius").expect("get wheel_radius");
    let round_trip = put_field(&doc, "wheel_radius", orig_r).expect("GetPut");
    assert_eq!(round_trip, doc);

    // PutGet law: get(put(s, v)) == v
    let v75 = FieldValue::new(75.0, SiUnit::Millimeter);
    let edited = put_field(&doc, "wheel_radius", v75).expect("edit to 75mm");
    assert_eq!(get_field(&edited, "wheel_radius").expect("PutGet"), v75);
    assert!((edited.length_param("wheel_radius").expect("75mm").value() - 0.075).abs() < 1e-12);

    // Canonical render round-trips identically
    let reparsed = parse_fbot(&render_canonical_fbot(&edited)).expect("reparse canonical");
    assert_eq!(reparsed, edited);

    // Negative control 1: dimensional mismatch in .fbot (`wheel_radius = 60 kg`)
    let bad_src = "name = \"bad\"\nwheel_radius = 60 kg\n";
    let diag = parse_fbot(bad_src).expect_err("must reject kg for wheel_radius");
    assert_eq!(diag.line, 2);
    assert_eq!(diag.field, "wheel_radius");
    assert_eq!(diag.expected_dimension, Some(Dimension::Length));
    assert_eq!(diag.observed_dimension, Some(Dimension::Mass));

    // Negative control 2: lens rejects dimensional mismatch without mutating
    let err = put_field(
        &doc,
        "wheel_radius",
        FieldValue::new(12.0, SiUnit::Kilogram),
    )
    .expect_err("lens must reject mass for wheel_radius");
    assert_eq!(
        err,
        LensError::DimensionMismatch {
            field: "wheel_radius".to_owned(),
            expected: Dimension::Length,
            observed: Dimension::Mass,
        }
    );

    // Negative control 3: trailing garbage tokens after unit must fail closed
    let trailing_src = "name = \"bad-trailing\"\nwheel_radius = 60 mm bogus\n";
    let t_diag = parse_fbot(trailing_src).expect_err("must reject trailing token after unit");
    assert_eq!(t_diag.line, 2);
    assert_eq!(t_diag.field, "wheel_radius");
    assert!(t_diag.message.contains("bogus"));
}
