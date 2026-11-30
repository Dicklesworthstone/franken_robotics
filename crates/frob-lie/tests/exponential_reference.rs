#![forbid(unsafe_code)]

//! Map-level checks for the scalar-generic BD-011 exponential reference.
//!
//! These tests establish the independent forward-AD map used by the host
//! differential checks; they do not claim the full Marrow law or gate campaign.

use frob_lie::{Se3, So3, So3Tangent, Twist, Vec3, reference};
use fs_ad::{Dual64, gradient, second_directional};
use fs_math::det;
use fs_rand::StreamKey;

fn assert_close<const N: usize>(label: &str, actual: [f64; N], expected: [f64; N]) {
    let scale = actual
        .iter()
        .chain(expected.iter())
        .fold(1.0_f64, |scale, value| scale.max(value.abs()));
    let tolerance = 64.0 * (scale.next_up() - scale);
    for i in 0..N {
        assert!(
            actual[i].is_finite()
                && expected[i].is_finite()
                && (actual[i] - expected[i]).abs() <= tolerance,
            "{label}[{i}]: {} versus {}, tolerance {tolerance}",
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
        [1e-8, -2e-8, 3e-8, 1.0, -2.0, 3.0],
        [1e-4, -2e-4, 3e-4, 1.0, -2.0, 3.0],
        [0.125, -0.25, 0.375, -2.0, 4.0, 0.5],
        [0.0, 0.0, 2.0_f64.next_down(), 1.0, -2.0, 3.0],
        [0.0, 0.0, 2.0, 1.0, -2.0, 3.0],
        [0.0, 0.0, 2.0_f64.next_up(), 1.0, -2.0, 3.0],
        [0.0, 0.0, 4.0, 1.0, -2.0, 3.0],
    ];
    let mut stream = StreamKey {
        seed: 0x4558_504d_4150_0001,
        kernel: 11,
        tile: 0,
    }
    .stream();
    for _ in 0..256 {
        cases.push(std::array::from_fn(|_| stream.next_f64() * 6.0 - 3.0));
    }
    cases
}

#[test]
fn exponential_reference_matches_fsga_maps() {
    for x in cases() {
        let omega = [x[0], x[1], x[2]];
        let tangent = So3Tangent::new(Vec3::new(x[0], x[1], x[2]));
        let host_rotation = So3::exp(tangent).expect("finite host rotation");
        let host_q = host_rotation.as_quat();
        assert_close(
            "SO3 quaternion",
            reference::quat_canonicalize(reference::so3_exp(omega)),
            [host_q.w, host_q.x, host_q.y, host_q.z],
        );

        let host = Se3::exp(Twist::new(tangent.angular, Vec3::new(x[3], x[4], x[5])))
            .expect("finite host pose");
        let (q, p) = reference::se3_exp(x);
        let rotation = host.rotation();
        let host_q = rotation.as_quat();
        let host_p = host.translation();
        assert_close(
            "SE3 quaternion",
            reference::quat_canonicalize(q),
            [host_q.w, host_q.x, host_q.y, host_q.z],
        );
        assert_close("SE3 translation", p, [host_p.x, host_p.y, host_p.z]);
    }
}

#[test]
fn exponential_reference_has_known_screw_motion() {
    let angle = core::f64::consts::FRAC_PI_2;
    let (q, p) = reference::se3_exp([0.0, 0.0, angle, 1.0, 0.0, 2.0]);
    let half_root = det::sqrt(0.5);
    assert_close(
        "quarter-turn quaternion",
        q,
        [half_root, 0.0, 0.0, half_root],
    );
    assert_close(
        "screw translation",
        p,
        [
            core::f64::consts::FRAC_2_PI,
            core::f64::consts::FRAC_2_PI,
            2.0,
        ],
    );
}

#[test]
fn exponential_reference_zero_angle_keeps_first_derivatives() {
    for row in 0..4 {
        let (value, derivative) = gradient([0.0; 3], |x| reference::so3_exp(x)[row]);
        assert_eq!(value, if row == 0 { 1.0 } else { 0.0 });
        assert_eq!(
            derivative,
            std::array::from_fn(|column| if row == column + 1 { 0.5 } else { 0.0 }),
        );
    }
    for row in 0..3 {
        let (value, derivative) = gradient([0.0; 6], |x| reference::se3_exp(x).1[row]);
        assert_eq!(value, 0.0);
        assert_eq!(
            derivative,
            std::array::from_fn(|column| if column == row + 3 { 1.0 } else { 0.0 }),
        );
    }
}

#[test]
fn exponential_reference_translation_33m_keeps_rotation_derivative() {
    let x = [0.0, 0.0, 0.0, 33.0, 0.0, 0.0];
    let expected = [
        [0.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 16.5, 0.0, 1.0, 0.0],
        [0.0, -16.5, 0.0, 0.0, 0.0, 1.0],
    ];
    for (row, expected) in expected.into_iter().enumerate() {
        let (_, derivative) = gradient(x, |x| reference::se3_exp(x).1[row]);
        assert_eq!(derivative, expected);
    }
}

#[test]
fn exponential_reference_zero_angle_keeps_second_derivatives() {
    let (value, first, second) =
        second_directional([0.0; 3], [0.0, 0.0, 1.0], |x| reference::so3_exp(x)[0]);
    assert_eq!([value, first, second], [1.0, 0.0, -0.25]);

    // With v = (3, 0, 0) and omega = (0, 0, t), p_x = 3 sin(t)/t.
    // Its second derivative at zero is -1, although its first is zero.
    let (value, first, second) = second_directional(
        [0.0, 0.0, 0.0, 3.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0, 0.0, 0.0],
        |x| reference::se3_exp(x).1[0],
    );
    assert_eq!([value, first, second], [3.0, 0.0, -1.0]);
}

#[test]
fn exponential_reference_series_boundary_matches_analytic_derivatives() {
    for angle in [
        2.0 - 1e-6,
        2.0_f64.next_down(),
        2.0,
        2.0_f64.next_up(),
        2.0 + 1e-6,
    ] {
        let sine = det::sin(angle);
        let cosine = det::cos(angle);
        let half_sine = det::sin(0.5 * angle);
        let half_cosine = det::cos(0.5 * angle);
        let sinc = sine / angle;
        let b = 2.0 * half_sine * half_sine / angle;
        let expected_values = [half_cosine, half_sine, sinc, b];
        let expected_derivatives = [
            -0.5 * half_sine,
            0.5 * half_cosine,
            (cosine - sinc) / angle,
            (sine - b) / angle,
        ];
        for row in 0..4 {
            let (value, derivative) = gradient([angle], |x| {
                let zero = Dual64::constant(0.0);
                let one = Dual64::constant(1.0);
                let (q, p) = reference::se3_exp([zero, zero, x[0], one, zero, zero]);
                match row {
                    0 => q[0],
                    1 => q[3],
                    2 => p[0],
                    _ => p[1],
                }
            });
            assert_close(
                "series boundary value and derivative",
                [value, derivative[0]],
                [expected_values[row], expected_derivatives[row]],
            );
        }
    }
}

#[test]
fn exponential_reference_retains_raw_quaternion_sign() {
    let q = reference::so3_exp([0.0, 0.0, core::f64::consts::TAU]);
    assert!(q[0] < -0.999, "a full turn has negative raw scalar");
    assert!(reference::quat_canonicalize(q)[0] > 0.999);

    let before = reference::so3_exp([0.0, 0.0, core::f64::consts::PI - 1e-9]);
    let after = reference::so3_exp([0.0, 0.0, core::f64::consts::PI + 1e-9]);
    assert!(before[0] > 0.0 && after[0] < 0.0);
    assert!(
        before.iter().zip(after).map(|(a, b)| a * b).sum::<f64>() > 0.999,
        "the raw representation must remain continuous at the half-turn",
    );
}

#[test]
fn exponential_reference_large_angle_avoids_squared_norm_overflow() {
    let angle = 1e200;
    let (q, p) = reference::se3_exp([0.0, 0.0, angle, angle, 0.0, 0.0]);
    assert!(q.into_iter().chain(p).all(f64::is_finite));
    let half_sine = det::sin(0.5 * angle);
    assert_close(
        "large-angle perpendicular translation",
        p,
        [det::sin(angle), 2.0 * half_sine * half_sine, 0.0],
    );
    let norm_squared = q.into_iter().map(|value| value * value).sum::<f64>();
    assert!((norm_squared - 1.0).abs() <= 8.0 * f64::EPSILON);
}

#[test]
fn exponential_reference_negative_generator_is_group_inverse() {
    for x in cases() {
        let (q, p) = reference::se3_exp(x);
        let (inverse_q, inverse_p) = reference::se3_exp(x.map(|value| -value));
        let (identity_q, zero_p) = reference::se3_compose(q, p, inverse_q, inverse_p);
        assert_close("exp(x) exp(-x) rotation", identity_q, [1.0, 0.0, 0.0, 0.0]);
        assert_close("exp(x) exp(-x) translation", zero_p, [0.0; 3]);
    }
}
