#![forbid(unsafe_code)]

//! Independent body-frame derivative checks for the BD-011 exponential lane.
//!
//! These focused tests do not claim the full million-case Marrow gate. The AD
//! oracle differentiates quaternion and translation coordinates of the generic
//! exponential, independently of the production differential formulas.

use frob_lie::charts::INVERSE_DIFFERENTIAL_CUT_MARGIN_RAD;
use frob_lie::{
    GaError, LieError, LieGroup, Mat3, Mat6, RotationChart, Se3, So3, So3Tangent, Twist, Vec3,
    reference,
};
use fs_ad::{Dual64, gradient};
use fs_math::det;
use fs_rand::StreamKey;

fn angular(x: [f64; 3]) -> So3Tangent {
    So3Tangent::new(Vec3::new(x[0], x[1], x[2]))
}

fn twist(x: [f64; 6]) -> Twist {
    Twist::new(Vec3::new(x[0], x[1], x[2]), Vec3::new(x[3], x[4], x[5]))
}

fn rows<const N: usize>(flat: &[f64]) -> [[f64; N]; N] {
    assert_eq!(flat.len(), N * N);
    std::array::from_fn(|i| std::array::from_fn(|j| flat[i * N + j]))
}

fn assert_matrix_close<const N: usize>(name: &str, actual: [[f64; N]; N], expected: [[f64; N]; N]) {
    for i in 0..N {
        let scale = actual[i]
            .iter()
            .chain(expected[i].iter())
            .fold(1.0_f64, |scale, x| scale.max(x.abs()));
        let tolerance = 64.0 * (scale.next_up() - scale);
        for j in 0..N {
            assert!(
                actual[i][j].is_finite()
                    && expected[i][j].is_finite()
                    && (actual[i][j] - expected[i][j]).abs() <= tolerance,
                "{name}[{i},{j}]: {} versus {}, tolerance {tolerance}",
                actual[i][j],
                expected[i][j],
            );
        }
    }
}

fn assert_vector_close<const N: usize>(name: &str, actual: [f64; N], expected: [f64; N]) {
    let scale = actual
        .iter()
        .chain(expected.iter())
        .fold(1.0_f64, |scale, x| scale.max(x.abs()));
    let tolerance = 64.0 * (scale.next_up() - scale);
    for i in 0..N {
        assert!(
            actual[i].is_finite()
                && expected[i].is_finite()
                && (actual[i] - expected[i]).abs() <= tolerance,
            "{name}[{i}]: {} versus {}, tolerance {tolerance}",
            actual[i],
            expected[i],
        );
    }
}

fn cases() -> Vec<[f64; 6]> {
    let mut cases = vec![
        [0.0; 6],
        [0.0, 0.0, 0.0, 33.0, 0.0, 0.0],
        [1e-16, -2e-16, 3e-16, 1.0, -2.0, 3.0],
        [1e-7, -2e-7, 3e-7, -0.5, 1.0, 2.0],
        [1e-4, 0.0, 0.0, 2.0, -1.0, 3.0],
        [0.125, -0.25, 0.375, -2.0, 4.0, 0.5],
        [2.0, -2.0, 2.0, -3.0, 0.5, 8.0],
        [std::f64::consts::PI - 0.0002, 0.0, 0.0, 2.0, -3.0, 4.0],
    ];
    // Exercise both the upstream SO(3) coefficient transition and the local
    // SE(3) cross-block transition. Adjacent floats catch a discontinuity that
    // a coarse random sample is unlikely to hit.
    for theta in [
        0.1_f64.next_down(),
        0.1,
        0.1_f64.next_up(),
        2.0 - 1e-6,
        2.0_f64.next_down(),
        2.0,
        2.0_f64.next_up(),
        2.0 + 1e-6,
    ] {
        cases.push([0.0, 0.0, theta, -3.0, 4.0, 0.5]);
    }
    let mut stream = StreamKey {
        seed: 0x4558_504f_4e45_0001,
        kernel: 11,
        tile: 0,
    }
    .stream();
    for _ in 0..256 {
        let mut x = [0.0; 6];
        for value in &mut x[..3] {
            *value = stream.next_f64() * 2.5 - 1.25;
        }
        for value in &mut x[3..] {
            *value = stream.next_f64() * 8.0 - 4.0;
        }
        cases.push(x);
    }
    cases
}

fn so3_body_jacobian(omega: [f64; 3]) -> [[f64; 3]; 3] {
    let q_inverse = reference::quat_conjugate(reference::so3_exp(omega));
    std::array::from_fn(|row| {
        gradient(omega, |x| {
            let q = reference::so3_exp(x);
            let local = reference::quat_mul(q_inverse.map(Dual64::<3>::constant), q);
            local[row + 1] * Dual64::constant(2.0)
        })
        .1
    })
}

fn se3_body_jacobian(xi: [f64; 6]) -> [[f64; 6]; 6] {
    let (q, _) = reference::se3_exp(xi);
    let q_inverse = reference::quat_conjugate(q);
    std::array::from_fn(|row| {
        gradient(xi, |x| {
            let (q, p) = reference::se3_exp(x);
            let inverse = q_inverse.map(Dual64::<6>::constant);
            if row < 3 {
                let local = reference::quat_mul(inverse, q);
                local[row + 1] * Dual64::constant(2.0)
            } else {
                // In g^-1 Dg, the base pose is fixed and the linear part is
                // R(g)^T Dp. Its constant translation has zero derivative.
                reference::so3_rotate(inverse, p)[row - 3]
            }
        })
        .1
    })
}

#[test]
fn dexp_at_zero_is_identity() {
    let zero = angular([0.0; 3]);
    assert_eq!(<So3 as LieGroup>::dexp(zero).unwrap(), Mat3::identity());
    assert_eq!(<So3 as LieGroup>::dexp_inv(zero).unwrap(), Mat3::identity());
    assert_eq!(
        <Se3 as LieGroup>::dexp(twist([0.0; 6])).unwrap(),
        Mat6::identity(),
    );
    assert_eq!(
        <Se3 as LieGroup>::dexp_inv(twist([0.0; 6])).unwrap(),
        Mat6::identity(),
    );
}

#[test]
fn so3_dexp_matches_duals() {
    for x in cases() {
        let omega = [x[0], x[1], x[2]];
        let actual = <So3 as LieGroup>::dexp(angular(omega)).unwrap();
        assert_matrix_close("SO3 dexp", rows(&actual.m), so3_body_jacobian(omega));
    }
}

#[test]
fn se3_dexp_matches_duals() {
    for x in cases() {
        let actual = <Se3 as LieGroup>::dexp(twist(x)).unwrap();
        assert_matrix_close("SE3 dexp", rows(&actual.m), se3_body_jacobian(x));
    }
}

#[test]
fn so3_dexp_names_match_fsga() {
    for x in cases() {
        let omega = angular([x[0], x[1], x[2]]);
        let opposite = angular([-x[0], -x[1], -x[2]]);
        let body = <So3 as LieGroup>::dexp(omega).unwrap();
        let spatial = <So3 as LieGroup>::dexp(opposite).unwrap();
        assert_eq!(
            body.m.map(f64::to_bits),
            fs_ga::so3_right_jacobian(omega)
                .unwrap()
                .m
                .map(f64::to_bits),
        );
        assert_eq!(
            spatial.m.map(f64::to_bits),
            fs_ga::so3_left_jacobian(omega).unwrap().m.map(f64::to_bits),
        );
        let theta = det::sqrt(x[0] * x[0] + x[1] * x[1] + x[2] * x[2]);
        if theta < std::f64::consts::PI - 4.0 * INVERSE_DIFFERENTIAL_CUT_MARGIN_RAD {
            assert_eq!(
                <So3 as LieGroup>::dexp_inv(omega)
                    .unwrap()
                    .m
                    .map(f64::to_bits),
                fs_ga::so3_right_jacobian_inverse(omega)
                    .unwrap()
                    .m
                    .map(f64::to_bits),
            );
        }
    }
}

#[test]
fn se3_dexp_names_match_fsga() {
    for x in cases() {
        let tangent = twist(x);
        // The upstream series intentionally refuses outside this region. The
        // independent pure-translation fixtures test the local wider domain.
        let ad = tangent.ad();
        let norm = (0..6)
            .map(|row| (0..6).map(|col| ad.m[row * 6 + col].abs()).sum::<f64>())
            .fold(0.0_f64, f64::max);
        if norm > 32.0 {
            continue;
        }
        let body = <Se3 as LieGroup>::dexp(tangent).unwrap();
        let spatial = <Se3 as LieGroup>::dexp(twist(x.map(|v| -v))).unwrap();
        assert_matrix_close::<6>(
            "SE3 body differential versus fs-ga right Jacobian",
            rows(&body.m),
            rows(&Se3::right_jacobian(tangent).unwrap().matrix.m),
        );
        assert_matrix_close::<6>(
            "SE3 spatial differential versus fs-ga left Jacobian",
            rows(&spatial.m),
            rows(&Se3::left_jacobian(tangent).unwrap().matrix.m),
        );
    }
}

#[test]
fn exponential_inverse_differentials_are_two_sided() {
    for x in cases() {
        let theta = det::sqrt(x[0] * x[0] + x[1] * x[1] + x[2] * x[2]);
        if theta > 2.5 || x[3..].iter().any(|v| v.abs() > 4.0) {
            continue;
        }
        let omega = angular([x[0], x[1], x[2]]);
        let j = <So3 as LieGroup>::dexp(omega).unwrap();
        let inv = <So3 as LieGroup>::dexp_inv(omega).unwrap();
        assert_matrix_close::<3>(
            "SO3 J^-1 J",
            rows(&inv.compose(j).m),
            rows(&Mat3::identity().m),
        );
        assert_matrix_close::<3>(
            "SO3 J J^-1",
            rows(&j.compose(inv).m),
            rows(&Mat3::identity().m),
        );
        let j = <Se3 as LieGroup>::dexp(twist(x)).unwrap();
        let inv = <Se3 as LieGroup>::dexp_inv(twist(x)).unwrap();
        assert_matrix_close::<6>(
            "SE3 J^-1 J",
            rows(&inv.compose(j).m),
            rows(&Mat6::identity().m),
        );
        assert_matrix_close::<6>(
            "SE3 J J^-1",
            rows(&j.compose(inv).m),
            rows(&Mat6::identity().m),
        );
    }
}

#[test]
fn dexp_translation_33m() {
    let x = [0.0, 0.0, 0.0, 33.0, 0.0, 0.0];
    let perturbation = Twist::new(Vec3::new(0.0, 0.0, 1.0), Vec3::new(0.0, 0.0, 0.0));
    let j = <Se3 as LieGroup>::dexp(twist(x)).expect("regular 33m translation");
    let inv = <Se3 as LieGroup>::dexp_inv(twist(x)).expect("regular 33m translation");
    let right = <Se3 as LieGroup>::dexp(twist(x.map(|v| -v))).unwrap();
    let pushed = j.apply_twist(perturbation);
    let pulled = inv.apply_twist(perturbation);
    assert_eq!(pushed.angular, perturbation.angular);
    assert_eq!(pushed.linear, Vec3::new(0.0, 16.5, 0.0));
    assert_eq!(pulled.angular, perturbation.angular);
    assert_eq!(pulled.linear, Vec3::new(0.0, -16.5, 0.0));
    assert_eq!(
        right.apply_twist(perturbation).linear,
        Vec3::new(0.0, -16.5, 0.0),
    );
    assert_matrix_close("33m AD differential", rows(&j.m), se3_body_jacobian(x));
}

#[test]
fn dexp_large_pure_translations_remain_regular() {
    for length in [1e40, 1e150, -1e150] {
        let x = twist([0.0, 0.0, 0.0, length, 0.0, 0.0]);
        // ad_x^2 = 0 here, independently fixing the complete answer.
        let mut expected = Mat6::identity();
        expected.m[4 * 6 + 2] = length * 0.5;
        expected.m[5 * 6 + 1] = -length * 0.5;
        let mut expected_inv = Mat6::identity();
        expected_inv.m[4 * 6 + 2] = -length * 0.5;
        expected_inv.m[5 * 6 + 1] = length * 0.5;
        assert_matrix_close::<6>(
            "large translation I - ad/2",
            rows(&<Se3 as LieGroup>::dexp(x).unwrap().m),
            rows(&expected.m),
        );
        assert_matrix_close::<6>(
            "large translation I + ad/2",
            rows(&<Se3 as LieGroup>::dexp_inv(x).unwrap().m),
            rows(&expected_inv.m),
        );
    }
}

#[test]
fn dexp_inverse_rejects_nonzero_full_turns() {
    let tau = std::f64::consts::TAU;
    for theta in [tau, -tau, 2.0 * tau, -2.0 * tau, tau - 1e-13, tau + 1e-13] {
        let omega = angular([0.0, 0.0, theta]);
        let tangent = twist([0.0, 0.0, theta, 3.0, -4.0, 5.0]);
        assert!(
            <So3 as LieGroup>::dexp(omega)
                .unwrap()
                .m
                .iter()
                .all(|v| v.is_finite())
        );
        assert!(
            <Se3 as LieGroup>::dexp(tangent)
                .unwrap()
                .m
                .iter()
                .all(|v| v.is_finite())
        );
        // exp(x) is near the identity: a principal-log reduction or a check
        // only for a pi chart cut would incorrectly admit these coordinates.
        for error in [
            <So3 as LieGroup>::dexp_inv(omega).unwrap_err(),
            <Se3 as LieGroup>::dexp_inv(tangent).unwrap_err(),
        ] {
            assert!(
                matches!(error, LieError::Host(GaError::IllConditioned { .. })),
                "nonzero full-turn singularity must be retained: {error}"
            );
        }
    }
}

#[test]
fn dexp_preserves_translation_components_with_extreme_relative_scales() {
    let small = 1e-20;
    for angle in [0.0_f64, 0.5, 2.0, -4.0] {
        // For omega along x, the angular-z to linear-x entry contains only
        // v_y: -B v_y in J and +v_y/2 in J^-1. The enormous v_x must not
        // erase it when the coupling is evaluated.
        let x = twist([angle, 0.0, 0.0, 1e308, small, 0.0]);
        let j = <Se3 as LieGroup>::dexp(x).unwrap();
        let inverse = <Se3 as LieGroup>::dexp_inv(x).unwrap();
        let b = if angle == 0.0 {
            0.5
        } else {
            let half_sine = det::sin(0.5 * angle);
            2.0 * (half_sine / angle) * (half_sine / angle)
        };
        let observed = j.m[3 * 6 + 2] / small;
        let observed_inverse = inverse.m[3 * 6 + 2] / small;
        assert!((observed + b).abs() <= 64.0 * f64::EPSILON);
        assert!((observed_inverse - 0.5).abs() <= 64.0 * f64::EPSILON);
        if angle == 0.0 {
            assert_eq!(j.m[3 * 6 + 2], -0.5 * small);
            assert_eq!(inverse.m[3 * 6 + 2], 0.5 * small);
        }
    }
}

#[test]
fn exponential_differentials_refuse_overflowing_coefficient_evaluation() {
    // The pinned SO(3) formula can return a finite identity matrix if theta^3
    // overflows: C incorrectly becomes zero. Checking the matrix alone would
    // admit that wrong value. This is an arithmetic limit, not a singular pose.
    let omega = angular([0.0, 0.0, 1e110]);
    let x = twist([0.0, 0.0, 1e110, 1.0, 2.0, 3.0]);
    for error in [
        <So3 as LieGroup>::dexp(omega).unwrap_err(),
        <So3 as LieGroup>::dexp_inv(omega).unwrap_err(),
        <Se3 as LieGroup>::dexp(x).unwrap_err(),
        <Se3 as LieGroup>::dexp_inv(x).unwrap_err(),
    ] {
        assert!(matches!(error, LieError::Host(GaError::NonFinite { .. })));
    }
}

#[test]
fn exponential_differential_chart_policy() {
    let margin = INVERSE_DIFFERENTIAL_CUT_MARGIN_RAD;
    for side in [-1.0, 1.0] {
        let theta = std::f64::consts::PI + side * margin * 0.5;
        let omega = angular([theta, 0.0, 0.0]);
        let tangent = twist([theta, 0.0, 0.0, 2.0, -3.0, 4.0]);
        let rotation = So3::exp(omega).unwrap();
        let pose = Se3::exp(tangent).unwrap();
        // The forward differential is regular; the inverse's pi exclusion is
        // the documented chart-conditioning policy, not a forward singularity.
        assert!(<So3 as LieGroup>::dexp(omega).is_ok());
        assert!(<Se3 as LieGroup>::dexp(tangent).is_ok());
        let LieError::ChartCut(rotation_cut) = <So3 as LieGroup>::dexp_inv(omega).unwrap_err()
        else {
            panic!("expected SO(3) inverse-differential chart refusal");
        };
        assert_eq!(rotation_cut.operation, "So3::dexp_inv");
        assert_eq!(rotation_cut.margin_rad, margin);
        assert_eq!(rotation_cut.requested_chart, RotationChart::Identity);
        assert_eq!(rotation_cut.suggested_chart, RotationChart::HalfTurnX);
        assert_eq!(rotation_cut.covering_charts, [false, true, false, false]);
        assert_eq!(rotation_cut.translation, None);
        assert_eq!(
            LieError::ChartCut(rotation_cut).refusal_code(),
            Some("FROB-REF-213"),
        );
        let q = rotation.as_quat();
        assert_vector_close(
            "original rotation",
            rotation_cut.quaternion,
            [q.w, q.x, q.y, q.z],
        );
        let local = rotation_cut.suggested_chart.log_rotation(rotation).unwrap();
        assert!(<So3 as LieGroup>::dexp_inv(local).is_ok());

        let LieError::ChartCut(pose_cut) = <Se3 as LieGroup>::dexp_inv(tangent).unwrap_err() else {
            panic!("expected SE(3) inverse-differential chart refusal");
        };
        assert_eq!(pose_cut.operation, "Se3::dexp_inv");
        assert_eq!(pose_cut.margin_rad, margin);
        assert_eq!(pose_cut.requested_chart, RotationChart::Identity);
        assert_eq!(pose_cut.suggested_chart, RotationChart::HalfTurnX);
        assert_eq!(pose_cut.covering_charts, [false, true, false, false]);
        let p = pose.translation();
        assert_vector_close(
            "original pose translation",
            pose_cut
                .translation
                .expect("refusal retains the original translation"),
            [p.x, p.y, p.z],
        );
        let pose_rotation = pose.rotation();
        let q = pose_rotation.as_quat();
        assert_vector_close(
            "original pose rotation",
            pose_cut.quaternion,
            [q.w, q.x, q.y, q.z],
        );
        let local = pose_cut.suggested_chart.log_pose(pose).unwrap();
        assert!(<Se3 as LieGroup>::dexp_inv(local).is_ok());
    }
    let outside = std::f64::consts::PI - 2.0 * margin;
    assert!(<So3 as LieGroup>::dexp_inv(angular([outside, 0.0, 0.0])).is_ok());
    assert!(<Se3 as LieGroup>::dexp_inv(twist([outside, 0.0, 0.0, 2.0, -3.0, 4.0])).is_ok());
}

#[test]
fn exponential_differentials_refuse_non_finite_inputs() {
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        for axis in 0..6 {
            let mut x = [0.0; 6];
            x[axis] = bad;
            for error in [
                <Se3 as LieGroup>::dexp(twist(x)).unwrap_err(),
                <Se3 as LieGroup>::dexp_inv(twist(x)).unwrap_err(),
            ] {
                assert!(matches!(error, LieError::Host(GaError::NonFinite { .. })));
            }
            if axis < 3 {
                let omega = angular([x[0], x[1], x[2]]);
                for error in [
                    <So3 as LieGroup>::dexp(omega).unwrap_err(),
                    <So3 as LieGroup>::dexp_inv(omega).unwrap_err(),
                ] {
                    assert!(matches!(error, LieError::Host(GaError::NonFinite { .. })));
                }
            }
        }
    }
}

#[test]
fn finite_inputs_never_return_non_finite_differentials() {
    // Finiteness of the input does not guarantee representable intermediate or
    // output values. Such a case must be a refusal, never a successful NaN matrix.
    for x in [
        [1e308, 0.0, 0.0, 1.0, -2.0, 3.0],
        [f64::MAX, -f64::MAX, f64::MAX, 0.0, 0.0, 0.0],
        [1.0, -2.0, 3.0, f64::MAX, -f64::MAX, f64::MAX],
    ] {
        let omega = angular([x[0], x[1], x[2]]);
        for matrix in [
            <So3 as LieGroup>::dexp(omega),
            <So3 as LieGroup>::dexp_inv(omega),
        ]
        .into_iter()
        .flatten()
        {
            assert!(matrix.m.iter().all(|value| value.is_finite()));
        }
        for matrix in [
            <Se3 as LieGroup>::dexp(twist(x)),
            <Se3 as LieGroup>::dexp_inv(twist(x)),
        ]
        .into_iter()
        .flatten()
        {
            assert!(matrix.m.iter().all(|value| value.is_finite()));
        }
    }
}

#[test]
fn wrong_exponential_trivialization_is_detected() {
    let x = [0.4, -0.3, 0.2, 2.0, -1.0, 3.0];
    let expected = se3_body_jacobian(x);
    let wrong = <Se3 as LieGroup>::dexp(twist(x.map(|v| -v))).unwrap();
    let worst = wrong
        .m
        .iter()
        .enumerate()
        .fold(0.0_f64, |worst, (i, value)| {
            worst.max((value - expected[i / 6][i % 6]).abs())
        });
    assert!(worst > 0.1, "the right-trivialized control must be caught");
}
