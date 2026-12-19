#![forbid(unsafe_code)]

//! Owned Lie-group axiom, multi-turn wrap-around, branch-cut, and `g0_laws` test suite
//! for `SO(2)` (`BD-012`, `RCB-05A` AC4/AC5/AC6).

use core::f64::consts::{PI, TAU};

use frob_lie::{LieAlgebra, LieError, LieGroup, So2, So2Tangent};
use fs_rand::StreamKey;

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

fn step(z: So2, increment: f64) -> So2 {
    z.cay_step(So2Tangent(increment), 1.).unwrap()
}

fn angle_close(a: f64, reference: f64) {
    let spacing = reference.abs().next_up() - reference.abs();
    assert!(
        (a - reference).abs() <= 4. * spacing,
        "{a:e} differs from {reference:e}"
    );
}

#[test]
fn from_angle_roundtrip() {
    for theta in [
        0.,
        PI,
        -PI,
        TAU,
        7.5,
        -100.25,
        PI.next_down(),
        PI.next_up(),
        (-PI).next_down(),
        (-PI).next_up(),
        5. * PI,
        -5. * PI,
    ] {
        let z = So2::from_angle(theta).unwrap();
        angle_close(z.lifted_angle(), theta);
        let reciprocal = z.inverse().unwrap();
        assert_eq!(reciprocal.compose(z).unwrap().turns(), 0);
    }
    for (theta, turns) in [(PI, 0), (-PI, -1), (5. * PI, 2), (-5. * PI, -3)] {
        let z = So2::from_angle(theta).unwrap();
        assert_eq!((z.cos(), z.sin().to_bits(), z.turns()), (-1., 0, turns));
    }
    assert_eq!(So2::from_angle(PI.next_up()).unwrap().turns(), 1);
    assert_eq!(So2::from_angle((-PI).next_up()).unwrap().turns(), 0);
    assert!(So2::from_angle(TAU * 2f64.powi(63)).is_err());
    assert_eq!(
        So2::from_angle(-TAU * 2f64.powi(63)).unwrap().turns(),
        i64::MIN
    );
    assert!(So2::from_angle(f64::MAX).is_err());
}

#[test]
fn planar_cayley_angle() {
    for a in [0.04, 0.2, -0.2] {
        let z = So2::cay(So2Tangent(a)).unwrap();
        let reference = 2. * (0.5 * a).atan();
        angle_close(z.principal_angle_rad(), reference);
        if a == 0.04 {
            assert!((reference - 0.039994668).abs() < 1e-9);
            assert!(((1. - reference / a) - 1.333e-4).abs() < 1e-7);
        }
    }
    let x = So2::identity();
    assert!(x.cay_step(So2Tangent(0.2_f64.next_down()), 1.).is_ok());
    assert_eq!(
        x.cay_step(So2Tangent(0.2), 1.).unwrap_err().refusal_code(),
        Some("FROB-REF-212")
    );
    assert!(matches!(
        x.cay_step(So2Tangent(f64::MAX), f64::MAX),
        Err(LieError::CayleySubdivisionLimit(_))
    ));
}

#[test]
fn cut_crossing_both_directions() {
    let initial = So2::from_angle(PI - 0.05).unwrap();
    let a = 0.2_f64.next_down();
    let next = step(initial, a);
    assert_eq!(next.turns(), 1);
    angle_close(
        next.principal_angle_rad(),
        -PI - 0.05 + 2. * (a * 0.5).atan(),
    );
    let restored = step(next, -a);
    assert_eq!(restored.turns(), 0);
    angle_close(restored.lifted_angle(), PI - 0.05);
    // A counter looking at c>0 misses the very first turn.
    let wrong =
        initial.turns() + i64::from(next.cos() > 0. && initial.sin() >= 0. && next.sin() < 0.);
    assert_ne!(wrong, next.turns());
    assert!(
        So2::try_from_unit_complex(-1., 0., i64::MAX)
            .unwrap()
            .cay_step(So2Tangent(a), 1.)
            .is_err()
    );
    let min = So2::try_from_unit_complex(-1., 0., i64::MIN).unwrap();
    assert_eq!(min.inverse().unwrap().turns(), i64::MAX);
    assert_eq!(min.compose(min.inverse().unwrap()).unwrap().turns(), 0);
    let too_far = So2::try_from_unit_complex(1., 0., i64::MAX).unwrap();
    assert!(too_far.compose(So2::from_angle(TAU).unwrap()).is_err());
}

#[test]
fn exactly_on_cut_belongs_to_upper_side() {
    for (angle, k) in [(PI / 2., 0), (-PI / 2., -1)] {
        let z = So2::from_angle(angle).unwrap();
        let cut = z.compose(z).unwrap();
        assert_eq!((cut.sin(), cut.cos(), cut.turns()), (0., -1., k));
    }
    for zero in [0., -0.] {
        let cut = So2::try_from_unit_complex(-1., zero, 0).unwrap();
        assert_eq!(cut.lifted_angle(), PI);
        assert_eq!(cut.inverse().unwrap().turns(), -1);
        assert_eq!(cut.compose(cut).unwrap().turns(), 1);
        assert_eq!(cut.compose(So2::identity()).unwrap().turns(), 0);
        let next = step(cut, 1e-9);
        assert_eq!(next.turns(), 1);
        let wrong = cut.turns() + i64::from(next.cos() < 0. && cut.sin() > 0. && next.sin() < 0.);
        assert_ne!(wrong, next.turns());
        let reverse = step(cut, -1e-9);
        assert_eq!(reverse.turns(), 0);
    }
    let nearly = So2::try_from_unit_complex(-1., -f64::from_bits(1), -1).unwrap();
    assert_eq!(nearly.compose(So2::identity()).unwrap().turns(), -1);
}

#[test]
fn zero_crossing_does_not_count() {
    let mut z = So2::from_angle(-0.01).unwrap();
    for _ in 0..1000 {
        z = step(z, 0.02);
        assert!(z.sin() > 0. && z.turns() == 0);
        z = step(z, -0.02);
        assert!(z.sin() < 0. && z.turns() == 0);
    }
}

#[test]
fn limit_lexicographic_order() {
    let mut rng = StreamKey {
        seed: 12599,
        kernel: 12,
        tile: 4,
    }
    .stream();
    for _ in 0..2000 {
        let a = So2::from_angle(12. * TAU * (rng.next_f64() - 0.5)).unwrap();
        let b = So2::from_angle(12. * TAU * (rng.next_f64() - 0.5)).unwrap();
        assert!((a.lifted_angle() - b.lifted_angle()).abs() > 1e-9);
        assert_eq!(a.at_or_below(b), a.lifted_angle() <= b.lifted_angle());
        assert_eq!(a.compare_limit(b), b.compare_limit(a).reverse());
    }
    for i in 0..2000 {
        // At this endpoint the ordinary binary64 products are tied.
        // The stored-input half-angle predicate still has a strict sign.
        let k = i64::from(i) - 1000;
        let above = So2::try_from_unit_complex(0., 1., k).unwrap();
        let below = So2::try_from_unit_complex(f64::from_bits(i as u64 + 1), 1., k).unwrap();
        assert_eq!(1. + below.cos(), 1.);
        assert!(below.at_or_below(above));
        assert!(!above.at_or_below(below));
        assert_eq!(below.compare_limit(below), core::cmp::Ordering::Equal);
        assert!(below.at_or_below(below));
    }
    let cut = So2::from_angle(PI).unwrap();
    let before = So2::from_angle(PI - 1e-9).unwrap();
    let after = So2::from_angle(PI + 1e-9).unwrap();
    assert!(before.at_or_below(cut) && !cut.at_or_below(before));
    assert!(cut.at_or_below(after) && !after.at_or_below(cut));
    let limit = So2::from_angle(3. * PI / 4.).unwrap();
    let quarter = So2::from_angle(PI / 2.).unwrap();
    assert!(quarter.at_or_below(limit));
    assert!(quarter.sin() > limit.sin(), "raw-sine mutant must disagree");
}

#[test]
fn so2_both_retractions() {
    let tiny = f64::from_bits(1);
    let infinitesimal = So2::cay(So2Tangent(tiny)).unwrap();
    assert_eq!(infinitesimal.sin().to_bits(), 1);
    assert_eq!(infinitesimal.cay_inv().unwrap().0, tiny);
    for a in [1e-9, 0.2, 1.5] {
        for tau in [So2::exp, So2::cay] {
            let x = tau(So2Tangent(a)).unwrap();
            let y = tau(So2Tangent(-a)).unwrap();
            let e = x.compose(y).unwrap();
            assert!(
                (e.cos() - 1.).abs() <= 4. * f64::EPSILON && e.sin().abs() <= 4. * f64::EPSILON
            );
            assert_eq!(e.turns(), 0);
        }
        let x = So2::cay(So2Tangent(a)).unwrap();
        angle_close(x.cay_inv().unwrap().0, a);
    }
    let z = So2::from_angle(PI - 2f64.powi(-21)).unwrap();
    let LieError::ChartCut(error) = z.log().unwrap_err() else {
        panic!("missing covering chart")
    };
    assert!(error.covering_charts[3]);
    assert_eq!(
        z.cay_inv().unwrap_err().refusal_code(),
        Some("FROB-REF-213")
    );
    assert!(So2::cay(So2Tangent(f64::MAX)).unwrap().sin().is_finite());
    assert!(
        So2::from_angle(PI / 4.)
            .unwrap()
            .rotate_vec2([f64::MAX, f64::MAX])
            .is_err()
    );
}

#[test]
fn spring_energy_distinguishes_turns() {
    let start = So2::identity();
    let end = So2::from_angle(TAU).unwrap();
    assert_eq!((end.cos(), end.sin(), end.turns()), (1., 0., 1));
    for (z, energy, torque) in [(start, 0., 0.), (end, PI * PI, -PI)] {
        assert_eq!(0.25 * z.lifted_angle().powi(2), energy);
        assert_eq!(-0.5 * z.lifted_angle(), torque);
    }
    assert_eq!(
        end.compose(So2::from_angle(-TAU).unwrap()).unwrap().turns(),
        0
    );
}
