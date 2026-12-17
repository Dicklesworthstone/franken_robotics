#![forbid(unsafe_code)]

//! SE(3) Cayley known answers and differential conventions (BD-011).
//! Rational fixtures come from the homogeneous 4x4 matrix Cayley transform,
//! not from evaluating the candidate implementation.

use frob_lie::{GaError, LieError, LieGroup, Mat3, Mat6, Quat, Se3, So3, Twist, Vec3};

fn close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        actual.is_finite() && (actual - expected).abs() <= tolerance,
        "actual {actual:.17e}, expected {expected:.17e}, tolerance {tolerance:.1e}"
    );
}

fn close_vec(actual: Vec3, expected: [f64; 3], tolerance: f64) {
    for (actual, expected) in [actual.x, actual.y, actual.z].into_iter().zip(expected) {
        close(actual, expected, tolerance);
    }
}

fn fixture() -> Twist {
    Twist::new(Vec3::new(0.0, 0.0, 2.0), Vec3::new(3.0, 4.0, 5.0))
}

fn check_block(matrix: Mat6, row: usize, col: usize, expected: [f64; 9]) {
    for i in 0..3 {
        for j in 0..3 {
            close(
                matrix.m[(row + i) * 6 + col + j],
                expected[i * 3 + j],
                2.0e-14,
            );
        }
    }
}

#[test]
fn quarter_turn_pose_has_rational_translation() {
    let pose = <Se3 as LieGroup>::cay(fixture()).unwrap();
    close_vec(pose.translation(), [-0.5, 3.5, 5.0], 2.0e-14);
    let expected = [0.0, -1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
    for (actual, expected) in pose.rotation().matrix().m.into_iter().zip(expected) {
        close(actual, expected, 2.0e-14);
    }
    close_vec(
        pose.transform_point(Vec3::new(2.0, 1.0, -3.0)).unwrap(),
        [-1.5, 5.5, 2.0],
        2.0e-14,
    );
    let recovered = <Se3 as LieGroup>::cay_inv(pose).unwrap();
    close_vec(recovered.angular, [0.0, 0.0, 2.0], 2.0e-14);
    close_vec(recovered.linear, [3.0, 4.0, 5.0], 2.0e-14);
}

#[test]
fn quarter_turn_differentials_match_rational_matrices() {
    let jacobian = <Se3 as LieGroup>::dcay(fixture()).unwrap();
    check_block(
        jacobian,
        0,
        0,
        [0.5, 0.5, 0.0, -0.5, 0.5, 0.0, 0.0, 0.0, 0.5],
    );
    check_block(jacobian, 0, 3, [0.0; 9]);
    check_block(
        jacobian,
        3,
        0,
        [-1.25, 1.25, -1.0, -1.25, -1.25, 0.75, 1.75, 0.25, 0.0],
    );
    check_block(
        jacobian,
        3,
        3,
        [0.5, 0.5, 0.0, -0.5, 0.5, 0.0, 0.0, 0.0, 1.0],
    );

    let inverse = <Se3 as LieGroup>::dcay_inv(fixture()).unwrap();
    check_block(
        inverse,
        0,
        0,
        [1.0, -1.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.0, 2.0],
    );
    check_block(inverse, 0, 3, [0.0; 9]);
    check_block(
        inverse,
        3,
        0,
        [-2.5, -2.5, 3.5, 2.5, -2.5, 0.5, -2.0, 1.5, 0.0],
    );
    check_block(
        inverse,
        3,
        3,
        [1.0, -1.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.0, 1.0],
    );
}

#[test]
fn non_axis_aligned_rational_fixture() {
    let x = Twist::new(Vec3::new(2.0, -1.0, 3.0), Vec3::new(4.0, 5.0, -2.0));
    let pose = <Se3 as LieGroup>::cay(x).unwrap();
    close_vec(
        pose.translation(),
        [-8.0 / 9.0, 55.0 / 18.0, 11.0 / 18.0],
        2.0e-14,
    );
    let jacobian = <Se3 as LieGroup>::dcay(x).unwrap();
    check_block(
        jacobian,
        3,
        0,
        [
            11.0 / 18.0,
            1.0 / 3.0,
            -7.0 / 9.0,
            0.0,
            -1.0 / 9.0,
            5.0 / 9.0,
            11.0 / 9.0,
            7.0 / 18.0,
            -1.0 / 6.0,
        ],
    );
    check_block(
        jacobian,
        3,
        3,
        [
            4.0 / 9.0,
            2.0 / 9.0,
            4.0 / 9.0,
            -4.0 / 9.0,
            5.0 / 18.0,
            1.0 / 18.0,
            2.0 / 9.0,
            -7.0 / 18.0,
            13.0 / 18.0,
        ],
    );
}

#[test]
fn pure_translation_preserves_the_moment_arm_sign_at_33_metres() {
    let x = Twist::new(Vec3::new(0.0, 0.0, 0.0), Vec3::new(33.0, 0.0, 0.0));
    let direction = Twist::new(Vec3::new(0.0, 0.0, 1.0), Vec3::new(0.0, 0.0, 0.0));
    let image = <Se3 as LieGroup>::dcay(x).unwrap().apply_twist(direction);
    assert_eq!(image.angular, direction.angular);
    assert_eq!(image.linear, Vec3::new(0.0, 16.5, 0.0));
    let inverse = <Se3 as LieGroup>::dcay_inv(x)
        .unwrap()
        .apply_twist(direction);
    assert_eq!(inverse.angular, direction.angular);
    assert_eq!(inverse.linear, Vec3::new(0.0, -16.5, 0.0));
    assert_eq!(<Se3 as LieGroup>::cay(x).unwrap().translation(), x.linear);
}

fn perturb(x: Twist, index: usize, amount: f64) -> Twist {
    let mut a = x.to_array();
    a[index] += amount;
    Twist::new(Vec3::new(a[0], a[1], a[2]), Vec3::new(a[3], a[4], a[5]))
}

#[test]
fn differential_is_body_trivialized_for_all_six_coordinates() {
    let cases = [
        fixture(),
        Twist::new(Vec3::new(-0.4, 0.7, 0.3), Vec3::new(7.0, -2.0, 11.0)),
        Twist::new(
            Vec3::new(1.0e-8, -2.0e-8, 3.0e-8),
            Vec3::new(3.0, 2.0, -1.0),
        ),
        Twist::new(Vec3::new(0.0, 0.0, 0.0), Vec3::new(33.0, 0.0, 0.0)),
    ];
    let epsilon = 1.0 / 262_144.0;
    for x in cases {
        let pose = <Se3 as LieGroup>::cay(x).unwrap();
        let inverse_rotation = pose.rotation().matrix().transpose();
        let jacobian = <Se3 as LieGroup>::dcay(x).unwrap();
        for col in 0..6 {
            let plus = <Se3 as LieGroup>::cay(perturb(x, col, epsilon)).unwrap();
            let minus = <Se3 as LieGroup>::cay(perturb(x, col, -epsilon)).unwrap();
            let a = plus.rotation().matrix();
            let b = minus.rotation().matrix();
            let dr = Mat3 {
                m: core::array::from_fn(|i| (a.m[i] - b.m[i]) / (2.0 * epsilon)),
            };
            let body = inverse_rotation.compose(dr);
            let p = plus.translation();
            let m = minus.translation();
            let linear = inverse_rotation.apply(Vec3::new(
                (p.x - m.x) / (2.0 * epsilon),
                (p.y - m.y) / (2.0 * epsilon),
                (p.z - m.z) / (2.0 * epsilon),
            ));
            let derivative = [
                (body.m[7] - body.m[5]) * 0.5,
                (body.m[2] - body.m[6]) * 0.5,
                (body.m[3] - body.m[1]) * 0.5,
                linear.x,
                linear.y,
                linear.z,
            ];
            for (row, expected) in derivative.into_iter().enumerate() {
                close(jacobian.m[row * 6 + col], expected, 2.0e-8);
            }
        }
    }
}

#[test]
fn mixed_pose_inverse_differentials_and_retraction_laws() {
    for x in [
        Twist::new(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 0.0)),
        fixture(),
        Twist::new(Vec3::new(2.0, -1.0, 3.0), Vec3::new(4.0, 5.0, -2.0)),
        Twist::new(Vec3::new(-0.03, 0.002, 0.4), Vec3::new(100.0, -33.0, 19.0)),
    ] {
        let j = <Se3 as LieGroup>::dcay(x).unwrap();
        let inverse = <Se3 as LieGroup>::dcay_inv(x).unwrap();
        for product in [j.compose(inverse), inverse.compose(j)] {
            for (actual, expected) in product.m.into_iter().zip(Mat6::identity().m) {
                close(actual, expected, 2.0e-12);
            }
        }
        let pose = <Se3 as LieGroup>::cay(x).unwrap();
        let recovered = <Se3 as LieGroup>::cay_inv(pose).unwrap();
        for (actual, expected) in recovered.to_array().into_iter().zip(x.to_array()) {
            close(actual, expected, 2.0e-12);
        }
        let negative = Twist::new(x.angular.scale(-1.0), x.linear.scale(-1.0));
        let product = pose
            .compose(<Se3 as LieGroup>::cay(negative).unwrap())
            .unwrap();
        close_vec(product.translation(), [0.0; 3], 2.0e-12);
        for (actual, expected) in product
            .rotation()
            .matrix()
            .m
            .into_iter()
            .zip(Mat3::identity().m)
        {
            close(actual, expected, 2.0e-14);
        }
    }
}

#[test]
fn finite_extreme_rotation_preserves_representable_translation_and_coupling() {
    let x = Twist::new(Vec3::new(0.0, 0.0, 1.0e308), Vec3::new(1.0e308, 0.0, 0.0));
    let p = <Se3 as LieGroup>::cay(x).unwrap().translation();
    assert!(
        p.x > 0.0,
        "squared reciprocal must not underflow before multiplying v"
    );
    close(p.x / 4.0e-308, 1.0, 2.0e-14);
    close(p.y, 2.0, 2.0e-14);
    assert_eq!(p.z, 0.0);
    let differential = <Se3 as LieGroup>::dcay(x).unwrap();
    close(differential.m[4 * 6 + 2] / 2.0e-308, 1.0, 2.0e-14);
    close(differential.m[5 * 6 + 1] / -2.0e-308, 1.0, 2.0e-14);
    close(differential.m[5 * 6], 1.0, 2.0e-14);
    assert!(matches!(
        <Se3 as LieGroup>::dcay_inv(x),
        Err(LieError::ChartCut(_))
    ));
}

#[test]
fn inverse_cayley_recovers_parallel_and_nearly_parallel_large_translations() {
    let rotation = So3::try_from_quat(Quat {
        w: 1.0 / 3.0,
        x: 2.0 / 3.0,
        y: 2.0 / 3.0,
        z: 0.0,
    })
    .unwrap();
    let large = 9.0 * 2.0_f64.powi(1020);
    let nearby = f64::from_bits(large.to_bits() - 32);
    for (x, y) in [(large, large), (large, nearby), (nearby, large)] {
        let pose = Se3::from_parts(rotation, Vec3::new(x, y, 0.0)).unwrap();
        // The motor owns the stored coordinates. Subtract these first so
        // the oracle never forms either overflowing product.
        let p = pose.translation();
        assert!((2.0 * p.x).is_infinite() && (2.0 * p.y).is_infinite());
        let expected_z = p.z + 2.0 * (p.x - p.y);
        if x != y {
            assert_eq!(expected_z.signum(), (x - y).signum());
            assert_ne!(expected_z, 0.0);
        }
        let result = <Se3 as LieGroup>::cay_inv(pose).unwrap();
        close_vec(result.angular, [4.0, 4.0, 0.0], 0.0);
        close_vec(
            result.linear,
            [p.x - 2.0 * p.z, p.y + 2.0 * p.z, expected_z],
            0.0,
        );
    }
}

#[test]
fn inverse_cayley_checks_range_after_adding_the_translation() {
    let rotation = <Se3 as LieGroup>::cay(Twist::new(
        Vec3::new(4.0, 0.0, 0.0),
        Vec3::new(0.0, 0.0, 0.0),
    ))
    .unwrap()
    .rotation();
    let unit = 2.0_f64.powi(1020);
    // 9 + 2*3 = 15 and 3 - 2*9 = -15 fit, whereas 2*9 does not.
    let pose = Se3::from_parts(rotation, Vec3::new(0.0, 9.0 * unit, 3.0 * unit)).unwrap();
    let p = pose.translation();
    assert!((2.0 * p.y).is_infinite());
    let v = <Se3 as LieGroup>::cay_inv(pose).unwrap().linear;
    close(v.y / unit, 15.0, 2.0e-14);
    close(v.z / unit, -15.0, 2.0e-14);

    let overflow = Se3::from_parts(rotation, Vec3::new(0.0, 9.0 * unit, 0.0)).unwrap();
    assert!(matches!(
        <Se3 as LieGroup>::cay_inv(overflow),
        Err(LieError::Host(GaError::NonFinite { index: 5, .. }))
    ));
}

#[test]
fn inverse_chart_refusals_preserve_pose_translation() {
    let rotation = So3::try_from_quat(Quat {
        w: 0.0,
        x: 0.0,
        y: 0.0,
        z: 1.0,
    })
    .unwrap();
    let pose = Se3::from_parts(rotation, Vec3::new(2.0, 3.0, 4.0)).unwrap();
    for error in [
        <Se3 as LieGroup>::cay_inv(pose).unwrap_err(),
        <Se3 as LieGroup>::log(pose).unwrap_err(),
    ] {
        assert_eq!(error.refusal_code(), Some("FROB-REF-213"));
        let LieError::ChartCut(cut) = error else {
            panic!("wrong error: {error:?}")
        };
        assert_eq!(cut.translation, Some([2.0, 3.0, 4.0]));
        assert!(!cut.covering_charts[0]);
        let coordinates = cut.suggested_chart.cay_inv_pose(pose).unwrap();
        let reconstructed = cut
            .suggested_chart
            .restore_pose(<Se3 as LieGroup>::cay(coordinates).unwrap())
            .unwrap();
        close_vec(reconstructed.translation(), [2.0, 3.0, 4.0], 2.0e-14);
        for (actual, expected) in reconstructed
            .rotation()
            .matrix()
            .m
            .into_iter()
            .zip(rotation.matrix().m)
        {
            close(actual, expected, 2.0e-14);
        }
    }
}

#[test]
fn nonfinite_coordinates_and_overflowed_differentials_are_errors() {
    for index in 0..6 {
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let x = perturb(fixture(), index, bad);
            for result in [
                <Se3 as LieGroup>::cay(x).map(|_| ()),
                <Se3 as LieGroup>::dcay(x).map(|_| ()),
                <Se3 as LieGroup>::dcay_inv(x).map(|_| ()),
            ] {
                assert!(matches!(
                    result,
                    Err(LieError::Host(GaError::NonFinite { index: actual, .. }))
                        if actual == index
                ));
            }
        }
    }
    let overflow = Twist::new(Vec3::new(100.0, 0.0, 0.0), Vec3::new(0.0, 1.0e308, 0.0));
    assert!(matches!(
        <Se3 as LieGroup>::dcay_inv(overflow),
        Err(LieError::Host(GaError::NonFinite { .. }))
    ));
}
