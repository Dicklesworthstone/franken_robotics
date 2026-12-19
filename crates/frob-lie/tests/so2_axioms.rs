#![forbid(unsafe_code)]

//! Owned Lie-group axiom, multi-turn wrap-around, branch-cut, and `g0_laws` test suite
//! for `SO(2)` (`BD-012`, `RCB-05A` AC4/AC5/AC6).

use core::f64::consts::{PI, TAU};

use frob_lie::{LieAlgebra, LieError, LieGroup, So2, So2Tangent};

#[test]
fn so2_group_axioms_and_half_angle_tangent_chart() {
    let e = So2::identity();
    let g1 = So2::exp(So2Tangent::new(0.75)).expect("exp 0.75");
    let g2 = So2::exp(So2Tangent::new(-1.10)).expect("exp -1.10");
    let g3 = So2::exp(So2Tangent::new(0.45)).expect("exp 0.45");

    // Identity & inverse
    let g1_inv = g1.inverse().expect("inv");
    let prod = g1.compose(g1_inv).expect("g * g^-1");
    assert!((prod.cos() - 1.0).abs() <= 1e-12);
    assert!(prod.sin().abs() <= 1e-12);
    assert_eq!(prod.turns(), 0);
    assert_eq!(e.compose(g1).expect("e*g").turns(), 0);

    // Associativity
    let lhs = g1
        .compose(g2)
        .expect("g1*g2")
        .compose(g3)
        .expect("(g1*g2)*g3");
    let rhs = g1
        .compose(g2.compose(g3).expect("g2*g3"))
        .expect("g1*(g2*g3)");
    assert!((lhs.cos() - rhs.cos()).abs() <= 1e-12);
    assert!((lhs.sin() - rhs.sin()).abs() <= 1e-12);
    assert_eq!(lhs.turns(), rhs.turns());

    // Log / Exp round-trip
    let theta = g1.log().expect("log");
    assert!((theta.0 - 0.75).abs() <= 1e-12);

    // Half-angle tangent chart & Cayley retraction exact round-trip
    let t = g1.to_half_angle_tangent().expect("half-angle tangent");
    let rec = So2::from_half_angle_tangent(t).expect("from half-angle tangent");
    assert!((rec.cos() - g1.cos()).abs() <= 1e-12);
    assert!((rec.sin() - g1.sin()).abs() <= 1e-12);

    let x = So2Tangent::new(0.4);
    let c = So2::cay(x).expect("cay");
    let ci = c.cay_inv().expect("cay_inv");
    assert!((ci.0 - x.0).abs() <= 1e-12);

    // dcay * dcay_inv = 1
    let dc = So2::dcay(x).expect("dcay");
    let dci = So2::dcay_inv(x).expect("dcay_inv");
    assert!((dc * dci - 1.0).abs() <= 1e-12);

    // Abelian Lie algebra laws & SI power pairing
    assert_eq!(x.bracket(So2Tangent::new(1.5)).0, 0.0);
    assert_eq!(x.ad(), 0.0);
    assert_eq!(x.coad(3.0), 0.0);
    assert!((x.pair(5.0).value() - 2.0).abs() <= 1e-12);
}

#[test]
fn so2_multi_turn_wrap_around_and_branch_cut_refusal() {
    // 100 steps of +0.2 rad = +20.0 rad (> 3 full turns)
    let step = So2::exp(So2Tangent::new(0.2)).expect("step");
    let mut acc = So2::identity();
    for _ in 0..100 {
        acc = acc.compose(step).expect("compose");
    }
    assert_eq!(acc.turns(), (20.0 / TAU).round() as i64);
    assert!((acc.total_angle_rad() - 20.0).abs() <= 1e-10);

    // Reverse 100 steps returns cleanly to 0 turns and identity
    let back = step.inverse().expect("inv");
    for _ in 0..100 {
        acc = acc.compose(back).expect("compose back");
    }
    assert_eq!(acc.turns(), 0);
    assert!(acc.total_angle_rad().abs() <= 1e-10);

    // Branch cut negative control: at +/- pi, principal log and half-angle tangent MUST refuse FROB-REF-213
    let pi_rot = So2::try_from_unit_complex(-1.0, 0.0, 0).expect("pi");
    let err = pi_rot.log().expect_err("log at pi must refuse");
    assert_eq!(err.refusal_code(), Some("FROB-REF-213"));
    assert!(pi_rot.to_half_angle_tangent().is_err());
    // Covering half-turn chart succeeds cleanly at pi with local angle 0!
    assert!(
        pi_rot
            .half_turn_chart_angle()
            .expect("half-turn chart")
            .abs()
            <= 1e-12
    );

    // Off-circle negative control: never silently renormalizes!
    let bad = So2::try_from_unit_complex(2.0, 0.0, 0);
    assert!(matches!(bad, Err(LieError::Host(_))));

    // Cayley step bound enforcement (`FROB-REF-212`)
    let ok_step = So2::identity()
        .cay_step(So2Tangent::new(1.0), 0.1)
        .expect("admitted cay_step");
    assert!((ok_step.total_angle_rad() - 2.0 * (0.05f64).atan()).abs() <= 1e-12);

    let big = So2::identity().cay_step(So2Tangent::new(10.0), 1.0);
    assert!(matches!(big, Err(LieError::CayleyBound(_))));

    // Near -pi branch cut also refuses cleanly
    let near_neg_pi = So2::from_angle(-PI + 1e-9).expect("near -pi");
    assert_eq!(
        near_neg_pi.log().expect_err("near -pi").refusal_code(),
        Some("FROB-REF-213")
    );
}
