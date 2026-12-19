#![forbid(unsafe_code)]
//! BD-045. These integration tests use public operations, including
//! checked conversion from a runtime configuration to nested products.

use frob_lie::{
    ApplyTangent, DynProduct, ExtendedDual, ExtendedPose, ExtendedTangent, Factor, FactorDual,
    FactorFailure, FactorKind, FactorTangent, LieAlgebra, LieError, LieGroup, Mat3, Product, Se2,
    Se2Tangent, Se2Wrench, Se3, So2, So2Tangent, So3, So3Tangent, Twist, Vec3, Wrench,
};
use std::f64::consts::{FRAC_2_PI, PI};

#[cfg(feature = "testkit")]
#[path = "pose_groups/ledger.rs"]
mod ledger;
#[cfg(feature = "testkit")]
#[path = "support/marrow.rs"]
mod marrow;
#[cfg(feature = "testkit")]
#[path = "pose_groups/operations.rs"]
mod operations;
#[path = "pose_groups/reference.rs"]
mod oracle;

fn close(left: f64, right: f64) {
    let scale = left.abs().max(right.abs()).max(1.);
    assert!(
        (left - right).abs() <= 64. * (scale.next_up() - scale),
        "left={left:?} right={right:?}"
    );
}

fn vector(u: Vec3, v: Vec3) {
    close(u.x, v.x);
    close(u.y, v.y);
    close(u.z, v.z);
}

fn planar(omega: f64) -> Se2Tangent {
    Se2Tangent::new(omega, [0.375, -0.625])
}

#[test]
fn se2_chord_half_turn() {
    let g = Se2::exp(Se2Tangent::new(PI, [1., 0.])).unwrap();
    close(g.translation()[0], 0.);
    close(g.translation()[1], FRAC_2_PI);
    assert_eq!(g.unit_complex(), [-1., 0.]);
    for refusal in [g.log().unwrap_err(), g.cay_inv().unwrap_err()] {
        assert_eq!(refusal.refusal_code(), Some("FROB-REF-213"));
    }
    // KA-244 negative control. Angular and forward increments cannot be swapped.
    let swapped = Se2::exp(Se2Tangent::new(1., [PI, 0.])).unwrap();
    assert!(swapped.translation()[0] > 2.);
}

#[test]
fn se2_near_straight() {
    let heading = So2::from_angle(32.).unwrap();
    let start = Se2::from_parts(heading, [0.; 2]).unwrap();
    assert_eq!(start.rotation().unwrap().turns(), 0);
    let end = start
        .compose(Se2::exp(Se2Tangent::new(6e-13, [1., 0.])).unwrap())
        .unwrap();
    let [x, y] = end.translation();
    assert!((x - 32f64.cos()).abs() <= 1e-12);
    assert!((y - 32f64.sin()).abs() <= 1e-12);
    close(x.hypot(y), 1.);
}

#[test]
fn se2_dexp_closed_form_vs_series() {
    for w in [0., 1e-9, 0.5, 3.] {
        let v = planar(w);
        let op = v.ad();
        let mut sum = Mat3::identity();
        let mut term = sum;
        for k in 1..=30 {
            term = term.compose(op);
            for (x, y) in term.m.iter_mut().zip(&mut sum.m) {
                *x /= -f64::from(k + 1);
                *y += *x;
            }
        }
        for (actual, expected) in Se2::dexp(v).unwrap().m.into_iter().zip(sum.m) {
            close(actual, expected);
        }
        for (jacobian, inverse) in [
            (Se2::dexp(v), Se2::dexp_inv(v)),
            (Se2::dcay(v), Se2::dcay_inv(v)),
        ] {
            for (x, y) in jacobian
                .unwrap()
                .compose(inverse.unwrap())
                .m
                .into_iter()
                .zip(Mat3::identity().m)
            {
                close(x, y);
            }
        }
    }
}

#[test]
fn planar_signs_pairing_and_dynamic_projection() {
    let g = Se2::from_parts(So2::from_angle(-0.75).unwrap(), [-1., 1.]).unwrap();
    let v = planar(1.25);
    let f = Se2Wrench {
        torque: 0.25,
        force: [-2., 3.],
    };
    let u = Se2Tangent::new(-0.25, [0.8, 0.5]);
    close(
        v.pair(f).value(),
        g.adjoint()
            .apply_to(v)
            .pair(g.coadjoint(f).unwrap())
            .value(),
    );
    close(u.pair(v.coad(f)).value(), v.bracket(u).pair(f).value());
    let d = DynProduct::new(vec![Factor::Se2(g), Factor::So3(So3::identity())]);
    let x = DynProduct::new(vec![
        FactorTangent::Se2(v),
        FactorTangent::So3(So3Tangent::default()),
    ]);
    let w = DynProduct::new(vec![FactorDual::Se2(f), FactorDual::So3(Vec3::default())]);
    assert_eq!(d.dim(), 6);
    let y = d.adjoint().apply(&x).unwrap();
    assert_eq!(y.factors()[0], FactorTangent::Se2(g.adjoint().apply_to(v)));
    close(
        y.pair(&d.coadjoint(&w).unwrap()).unwrap().value(),
        v.pair(f).value(),
    );
}

#[test]
fn extended_pose_adjoint_blocks() {
    let r = So3::exp(So3Tangent::new(Vec3::new(0.1, 0.4, -0.7))).unwrap();
    let zero = Vec3::default();
    let a = Vec3::new(2., 1., -0.5);
    let g = ExtendedPose::from_parts(r, [a, Vec3::new(1., 0., 2.)]).unwrap();
    let x = ExtendedTangent::new(zero, [a, zero]);
    let op = g.adjoint();
    let y = op.apply(x);
    assert_eq!(y.angular, zero);
    vector(y.linear[0], r.rotate(a).unwrap());
    assert_eq!(y.linear[1], zero);
    let w = Vec3::new(0., 0.75, 1.);
    let rotated = r.rotate(w).unwrap();
    let angular = ExtendedTangent::new(w, [zero; 2]);
    let u = op.apply(angular);
    for (&p, v) in g.columns().iter().zip(u.linear) {
        vector(v, p.cross(rotated));
    }
    let mut mutant = op;
    mutant.coupling[0] = op.coupling[0].transpose();
    assert!((mutant.apply(angular).linear[0] - u.linear[0]).norm() > 0.1);
    let mu = ExtendedDual {
        torque: a,
        forces: [a, w],
    };
    vector(op.pullback(g.coadjoint(mu)).torque, mu.torque);
    vector(x.ad().pullback(mu).torque, x.coad(mu).torque);
    assert_eq!(ExtendedPose::<0>::DIM, 3);
    assert_eq!(ExtendedPose::<1>::DIM, 6);
    assert_eq!(ExtendedPose::<2>::DIM, 9);
    assert_eq!(ExtendedPose::<6>::DIM, 21);
}

#[test]
fn product_refusal_carries_index() {
    let cut = So2::from_angle(PI).unwrap();
    let ids = [FactorKind::Se3, FactorKind::So2, FactorKind::So2];
    let mut factors = DynProduct::identity(&ids).factors().to_vec();
    factors[2] = Factor::So2(cut);
    let g = DynProduct::new(factors);
    type Nested = Product<Se3, Product<So2, So2>>;
    assert_eq!(g.dim(), Nested::DIM);
    assert_eq!(Nested::FACTOR_COUNT, 3);
    let typed: Nested = g.typed().unwrap();
    assert_eq!(typed.1.1, cut);
    for e in [
        g.log().unwrap_err(),
        g.cay_inv().unwrap_err(),
        typed.log().unwrap_err(),
        typed.cay_inv().unwrap_err(),
    ] {
        assert_eq!(e.component_index(), Some(2));
        assert_eq!(e.refusal_code(), Some("FROB-REF-213"));
        assert!(matches!(
            e,
            LieError::Component {
                cause: FactorFailure::ChartCut(_),
                ..
            }
        ));
    }
    let x = Product(Twist::default(), Product(So2Tangent(0.), So2Tangent(2.)));
    let dynamic = DynProduct::new(vec![
        FactorTangent::Se3(x.0),
        FactorTangent::So2(x.1.0),
        FactorTangent::So2(x.1.1),
    ]);
    let y = typed.cay_step(x, 0.05).unwrap();
    assert_eq!(
        g.cay_step(&dynamic, 0.05)
            .unwrap()
            .typed::<Nested>()
            .unwrap(),
        y
    );
    for e in [
        g.cay_step(&dynamic, 1.).unwrap_err(),
        typed.cay_step(x, 1.).unwrap_err(),
    ] {
        assert_eq!(e.refusal_code(), Some("FROB-REF-212"));
        assert_eq!(e.component_index(), Some(2));
        let LieError::Component {
            cause: FactorFailure::CayleyBound(b),
            ..
        } = e
        else {
            panic!("lost subdivision")
        };
        assert!(b.substeps > 1);
    }
    let left = Product(Product(typed.0, typed.1.0), typed.1.1);
    assert_eq!(left.log().unwrap_err().component_index(), Some(2));
}

#[test]
fn runtime_layout_is_checked_for_every_binary_operation() {
    let state = DynProduct::identity(&[FactorKind::Se3, FactorKind::Se2]);
    let v = state.log().unwrap();
    let op = state.adjoint();
    let check = |e: LieError| {
        assert_eq!(e.component_index(), Some(1));
        assert!(matches!(
            e,
            LieError::Component {
                cause: FactorFailure::Shape { .. },
                ..
            }
        ));
    };
    for wrong in [
        DynProduct::identity(&[FactorKind::Se3, FactorKind::So3]),
        DynProduct::identity(&[FactorKind::Se3]),
    ] {
        let x = wrong.log().unwrap();
        let mut terms = vec![FactorDual::Se3(Wrench::default())];
        if x.factors().len() == 2 {
            terms.push(FactorDual::So3(Vec3::default()));
            assert_eq!(wrong.dim(), state.dim());
        }
        let mu = DynProduct::new(terms);
        check(state.compose(&wrong).unwrap_err());
        check(wrong.compose(&state).unwrap_err());
        check(state.cay_step(&x, 0.).unwrap_err());
        check(op.apply(&x).unwrap_err());
        check(v.bracket(&x).unwrap_err());
        check(v.pair(&mu).unwrap_err());
        check(v.coad(&mu).unwrap_err());
        check(state.coadjoint(&mu).unwrap_err());
        check(wrong.typed::<Product<Se3, Se2>>().unwrap_err());
    }
    check(state.typed::<Se3>().unwrap_err());
    assert_eq!(
        state
            .typed::<Product<Se2, Se3>>()
            .unwrap_err()
            .component_index(),
        Some(0)
    );
}

#[test]
fn invalid_coordinates_and_chart_boundaries_are_not_silently_projected() {
    let invalid = Vec3::new(0., 0., f64::INFINITY);
    let pose = ExtendedPose::<2>::identity();
    let bad = ExtendedTangent::new(Vec3::default(), [Vec3::default(), invalid]);
    assert!(ExtendedPose::from_parts(So3::identity(), [invalid]).is_err());
    assert!(pose.cay_step(bad, 0.).is_err());
    assert!(ExtendedPose::exp(bad).is_err());
    assert!(Se2::exp(Se2Tangent::new(0., [0., f64::NAN])).is_err());
    assert!(Se2::identity().cay_step(planar(0.), -1.).is_err());
    let cut = ExtendedTangent::new(Vec3::new(PI, 0., 0.), [Vec3::default(); 2]);
    let half = ExtendedPose::exp(cut).unwrap();
    for error in [
        half.log().unwrap_err(),
        half.cay_inv().unwrap_err(),
        ExtendedPose::dexp_inv(cut).unwrap_err(),
    ] {
        assert_eq!(error.refusal_code(), Some("FROB-REF-213"));
    }
}
