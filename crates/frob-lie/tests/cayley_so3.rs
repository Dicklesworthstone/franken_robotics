#![forbid(unsafe_code)]

//! BD-011 Cayley known answers, admission, and chart reconstruction.

use frob_lie::charts::{INVERSE_DIFFERENTIAL_CUT_MARGIN_RAD, LOG_CUT_MARGIN_RAD};
use frob_lie::{LieError, LieGroup, Mat3, Quat, RotationChart, Se3, So3, So3Tangent, Vec3};
use fs_math::det;

fn tangent(x: f64, y: f64, z: f64) -> So3Tangent {
    So3Tangent::new(Vec3::new(x, y, z))
}

fn close(actual: f64, expected: f64) {
    let tolerance = 64.0 * f64::EPSILON * expected.abs().max(1.0);
    assert!(
        (actual - expected).abs() <= tolerance,
        "{actual:e} != {expected:e}"
    );
}

fn matrix_close(actual: Mat3, expected: Mat3) {
    for (a, e) in actual.m.into_iter().zip(expected.m) {
        close(a, e);
    }
}

fn vector_close(actual: Vec3, expected: Vec3) {
    close(actual.x, expected.x);
    close(actual.y, expected.y);
    close(actual.z, expected.z);
}

#[test]
fn cayley_quarter_turn_and_left_differential_known_answer() {
    let x = tangent(0.0, 0.0, 2.0);
    let rotation = <So3 as LieGroup>::cay(x).unwrap();
    matrix_close(
        rotation.matrix(),
        Mat3 {
            m: [0.0, -1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0],
        },
    );
    vector_close(
        <So3 as LieGroup>::cay_inv(rotation).unwrap().angular,
        x.angular,
    );
    matrix_close(
        <So3 as LieGroup>::dcay(x).unwrap(),
        Mat3 {
            m: [0.5, 0.5, 0.0, -0.5, 0.5, 0.0, 0.0, 0.0, 0.5],
        },
    );
    matrix_close(
        <So3 as LieGroup>::dcay_inv(x).unwrap(),
        Mat3 {
            m: [1.0, -1.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.0, 2.0],
        },
    );
}

#[test]
fn cayley_zero_roundtrip_membership_and_inverse_laws() {
    let zero = tangent(0.0, 0.0, 0.0);
    assert_eq!(<So3 as LieGroup>::cay(zero).unwrap(), So3::identity());
    assert_eq!(<So3 as LieGroup>::dcay(zero).unwrap(), Mat3::identity());
    assert_eq!(<So3 as LieGroup>::dcay_inv(zero).unwrap(), Mat3::identity());
    for a in -3..=3 {
        for b in -3..=3 {
            for c in -3..=3 {
                let x = tangent(f64::from(a) / 4.0, f64::from(b) / 3.0, f64::from(c) / 2.0);
                let rotation = <So3 as LieGroup>::cay(x).unwrap();
                let inverse =
                    <So3 as LieGroup>::cay(So3Tangent::new(x.angular.scale(-1.0))).unwrap();
                vector_close(
                    <So3 as LieGroup>::cay_inv(rotation).unwrap().angular,
                    x.angular,
                );
                matrix_close(
                    rotation.compose(inverse).unwrap().matrix(),
                    Mat3::identity(),
                );
                let r = rotation.matrix();
                matrix_close(r.transpose().compose(r), Mat3::identity());
                let j = <So3 as LieGroup>::dcay(x).unwrap();
                let ji = <So3 as LieGroup>::dcay_inv(x).unwrap();
                matrix_close(j.compose(ji), Mat3::identity());
                matrix_close(ji.compose(j), Mat3::identity());
            }
        }
    }
}

#[test]
fn cayley_angle_is_not_the_exponential_angle() {
    for theta in [0.04, 0.2, 2.0] {
        let rotation = <So3 as LieGroup>::cay(tangent(0.0, 0.0, theta)).unwrap();
        let angle = rotation.log().angular.z;
        close(angle, 2.0 * det::atan2(theta, 2.0));
        assert!(angle < theta);
    }
}

#[test]
fn bare_cayley_accepts_large_finite_inputs_without_norm_overflow() {
    for x in [
        tangent(0.0, 0.0, 1e308),
        tangent(f64::MAX, -f64::MAX, f64::MAX),
    ] {
        let rotation = <So3 as LieGroup>::cay(x).unwrap();
        let q = rotation.as_quat();
        close(q.w * q.w + q.x * q.x + q.y * q.y + q.z * q.z, 1.0);
        assert!(q.w > 0.0);
        assert!(
            <So3 as LieGroup>::dcay(x)
                .unwrap()
                .m
                .iter()
                .all(|v| v.is_finite())
        );
        assert_eq!(
            <So3 as LieGroup>::cay_inv(rotation)
                .unwrap_err()
                .refusal_code(),
            Some("FROB-REF-213")
        );
        assert_eq!(
            <So3 as LieGroup>::dcay_inv(x).unwrap_err().refusal_code(),
            Some("FROB-REF-213")
        );
    }
}

#[test]
fn cayley_and_differentials_refuse_non_finite_inputs() {
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        for axis in 0..3 {
            let mut xyz = [0.0; 3];
            xyz[axis] = bad;
            let x = tangent(xyz[0], xyz[1], xyz[2]);
            assert!(<So3 as LieGroup>::cay(x).unwrap_err().ga_error().is_some());
            assert!(<So3 as LieGroup>::dcay(x).unwrap_err().ga_error().is_some());
            assert!(
                <So3 as LieGroup>::dcay_inv(x)
                    .unwrap_err()
                    .ga_error()
                    .is_some()
            );
        }
    }
}

#[test]
fn principal_chart_cut_refuses_and_cover_roundtrips() {
    let distance = LOG_CUT_MARGIN_RAD / 2.0;
    let rotation = So3::try_from_quat(Quat {
        w: det::sin(distance / 2.0),
        x: det::cos(distance / 2.0),
        y: 0.0,
        z: 0.0,
    })
    .unwrap();
    for error in [
        <So3 as LieGroup>::log(rotation).unwrap_err(),
        <So3 as LieGroup>::cay_inv(rotation).unwrap_err(),
    ] {
        let LieError::ChartCut(cut) = error else {
            panic!("expected chart-cut payload")
        };
        assert_eq!(error.refusal_code(), Some("FROB-REF-213"));
        assert_eq!(cut.margin_rad, LOG_CUT_MARGIN_RAD);
        assert_eq!(cut.requested_chart, RotationChart::Identity);
        assert_eq!(cut.suggested_chart, RotationChart::HalfTurnX);
        assert_eq!(cut.covering_charts, [false, true, false, false]);
        assert_eq!(cut.translation, None);
        let chart = cut.suggested_chart;
        let log = chart.log_rotation(rotation).unwrap();
        matrix_close(
            chart
                .restore_rotation(So3::exp(log).unwrap())
                .unwrap()
                .matrix(),
            rotation.matrix(),
        );
        let cay = chart.cay_inv_rotation(rotation).unwrap();
        matrix_close(
            chart
                .restore_rotation(<So3 as LieGroup>::cay(cay).unwrap())
                .unwrap()
                .matrix(),
            rotation.matrix(),
        );
    }
}

#[test]
fn four_charts_cover_half_turns_and_choose_ties_deterministically() {
    for chart in RotationChart::ALL {
        let rotation = chart.base().unwrap();
        assert_eq!(RotationChart::covering(rotation), chart);
        vector_close(
            chart.log_rotation(rotation).unwrap().angular,
            Vec3::new(0.0, 0.0, 0.0),
        );
    }
    let tied = So3::try_from_quat(Quat {
        w: 0.5,
        x: 0.5,
        y: 0.5,
        z: 0.5,
    })
    .unwrap();
    assert_eq!(RotationChart::covering(tied), RotationChart::Identity);
    for chart in RotationChart::ALL {
        let x = chart.log_rotation(tied).unwrap();
        close(x.angular.norm(), 2.0 * core::f64::consts::PI / 3.0);
        matrix_close(
            chart
                .restore_rotation(So3::exp(x).unwrap())
                .unwrap()
                .matrix(),
            tied.matrix(),
        );
    }
}

#[test]
fn wrong_chart_is_reported_without_silently_switching() {
    let err = RotationChart::HalfTurnX
        .log_rotation(So3::identity())
        .unwrap_err();
    let LieError::ChartCut(cut) = err else {
        panic!("expected chart-cut payload")
    };
    assert_eq!(cut.requested_chart, RotationChart::HalfTurnX);
    assert_eq!(cut.suggested_chart, RotationChart::Identity);
    assert_eq!(cut.quaternion, [1.0, 0.0, 0.0, 0.0]);
}

#[test]
fn pose_chart_rotates_translation_and_restores_original_element() {
    let chart = RotationChart::HalfTurnX;
    let pose = Se3::from_parts(chart.base().unwrap(), Vec3::new(3.0, 4.0, 5.0)).unwrap();
    let err = <Se3 as LieGroup>::log(pose).unwrap_err();
    let LieError::ChartCut(cut) = err else {
        panic!("expected chart-cut payload")
    };
    assert_eq!(cut.translation, Some([3.0, 4.0, 5.0]));
    let log = chart.log_pose(pose).unwrap();
    vector_close(log.angular, Vec3::new(0.0, 0.0, 0.0));
    vector_close(log.linear, Vec3::new(3.0, -4.0, -5.0));
    let restored = chart.restore_pose(Se3::exp(log).unwrap()).unwrap();
    vector_close(restored.translation(), pose.translation());
    matrix_close(restored.rotation().matrix(), pose.rotation().matrix());
    let cay = chart.cay_inv_pose(pose).unwrap();
    vector_close(cay.linear, log.linear);
    let restored = chart
        .restore_pose(<Se3 as LieGroup>::cay(cay).unwrap())
        .unwrap();
    vector_close(restored.translation(), pose.translation());
    matrix_close(restored.rotation().matrix(), pose.rotation().matrix());
}

#[test]
fn inverse_differential_uses_its_larger_conditioning_margin() {
    const { assert!(INVERSE_DIFFERENTIAL_CUT_MARGIN_RAD > LOG_CUT_MARGIN_RAD) }
    let x = tangent(0.0, 0.0, 8192.0);
    let rotation = <So3 as LieGroup>::cay(x).unwrap();
    assert!(<So3 as LieGroup>::cay_inv(rotation).is_ok());
    let LieError::ChartCut(cut) = <So3 as LieGroup>::dcay_inv(x).unwrap_err() else {
        panic!("expected chart conditioning refusal")
    };
    assert_eq!(cut.margin_rad, INVERSE_DIFFERENTIAL_CUT_MARGIN_RAD);
    assert_eq!(cut.suggested_chart, RotationChart::HalfTurnZ);
}
