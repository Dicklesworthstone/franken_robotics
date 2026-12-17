#![forbid(unsafe_code)]

//! Independent forward-AD checks for the BD-011 Cayley differential convention.
//!
//! These focused tests do not claim the full million-case Marrow gate. They derive
//! body perturbations from quaternion/translation derivatives rather than from
//! the production differential formulas, so swapping left and right signs fails.

use frob_lie::{LieGroup, Mat3, Mat6, Se3, So3, So3Tangent, Twist, Vec3, reference};
use fs_ad::{Dual64, gradient};
use fs_rand::StreamKey;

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
        [0.125, -0.25, 0.375, -2.0, 4.0, 0.5],
        [2.0, 0.0, 0.0, 0.5, -1.0, 1.0],
        [2.0, -2.0, 2.0, -3.0, 0.5, 8.0],
        [2.0_f64.next_down(), 0.0, 0.0, -1.0, 1.0, 0.0],
        [2.0_f64.next_up(), 0.0, 0.0, -1.0, 1.0, 0.0],
        [12.0, -9.0, 6.0, 33.0, -17.0, 2.5],
    ];
    let mut stream = StreamKey {
        seed: 0x4341_594c_4559_0001,
        kernel: 11,
        tile: 0,
    }
    .stream();
    for _ in 0..256 {
        cases.push(std::array::from_fn(|_| stream.next_f64() * 8.0 - 4.0));
    }
    cases
}

fn so3_body_jacobian(omega: [f64; 3]) -> [[f64; 3]; 3] {
    let q_inverse = reference::quat_conjugate(reference::so3_cay(omega));
    std::array::from_fn(|row| {
        gradient(omega, |x| {
            let q = reference::so3_cay(x);
            let local = reference::quat_mul(q_inverse.map(Dual64::<3>::constant), q);
            local[row + 1] * Dual64::constant(2.0)
        })
        .1
    })
}

fn se3_body_jacobian(xi: [f64; 6]) -> [[f64; 6]; 6] {
    let (q, _) = reference::se3_cay(xi);
    let q_inverse = reference::quat_conjugate(q);
    std::array::from_fn(|row| {
        gradient(xi, |x| {
            let (q, p) = reference::se3_cay(x);
            let inverse = q_inverse.map(Dual64::<6>::constant);
            if row < 3 {
                let local = reference::quat_mul(inverse, q);
                local[row + 1] * Dual64::constant(2.0)
            } else {
                // For g^-1 Dg the linear block is R(g)^T Dp; p(g) is fixed.
                reference::so3_rotate(inverse, p)[row - 3]
            }
        })
        .1
    })
}

#[test]
fn so3_dcay_matches_duals() {
    for x in cases() {
        let omega = [x[0], x[1], x[2]];
        let tangent = So3Tangent::new(Vec3::new(x[0], x[1], x[2]));
        let actual = <So3 as LieGroup>::dcay(tangent).expect("finite differential");
        assert_matrix_close("SO3 dcay", rows(&actual.m), so3_body_jacobian(omega));
    }
}

#[test]
fn se3_dcay_matches_duals() {
    for x in cases() {
        let actual = <Se3 as LieGroup>::dcay(twist(x)).expect("finite differential");
        assert_matrix_close("SE3 dcay", rows(&actual.m), se3_body_jacobian(x));
    }
}

#[test]
fn cayley_inverse_differentials_are_two_sided() {
    // Moderate coordinates avoid making an identity residual primarily a test
    // of cancellation in a poorly conditioned matrix product.
    for x in cases()
        .into_iter()
        .filter(|x| x.iter().all(|v| v.abs() <= 4.0))
    {
        let omega = So3Tangent::new(Vec3::new(x[0], x[1], x[2]));
        let j = <So3 as LieGroup>::dcay(omega).expect("SO3 differential");
        let inv = <So3 as LieGroup>::dcay_inv(omega).expect("SO3 inverse differential");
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

        let j = <Se3 as LieGroup>::dcay(twist(x)).expect("SE3 differential");
        let inv = <Se3 as LieGroup>::dcay_inv(twist(x)).expect("SE3 inverse differential");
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
fn cayley_differential_translation_33m() {
    let x = [0.0, 0.0, 0.0, 33.0, 0.0, 0.0];
    let j = <Se3 as LieGroup>::dcay(twist(x)).expect("regular translation is supported");
    let inv = <Se3 as LieGroup>::dcay_inv(twist(x)).expect("regular translation is supported");
    let perturbation = Twist::new(Vec3::new(0.0, 0.0, 1.0), Vec3::new(0.0, 0.0, 0.0));
    let pushed = j.apply_twist(perturbation);
    let pulled = inv.apply_twist(perturbation);
    assert_eq!(pushed.angular, perturbation.angular);
    assert_eq!(pushed.linear, Vec3::new(0.0, 16.5, 0.0));
    assert_eq!(pulled.angular, perturbation.angular);
    assert_eq!(pulled.linear, Vec3::new(0.0, -16.5, 0.0));
    assert_matrix_close("33m AD differential", rows(&j.m), se3_body_jacobian(x));
}

#[test]
fn cayley_reference_matches_host_and_roundtrips() {
    for x in cases() {
        let (q, p) = reference::se3_cay(x);
        let host = <Se3 as LieGroup>::cay(twist(x)).expect("finite Cayley pose");
        let rotation = host.rotation();
        let host_q = rotation.as_quat();
        let host_p = host.translation();
        assert_vector_close("quaternion", q, [host_q.w, host_q.x, host_q.y, host_q.z]);
        assert_vector_close("translation", p, [host_p.x, host_p.y, host_p.z]);
        assert_vector_close("reference roundtrip", reference::se3_cay_inv(q, p), x);
    }
}

#[test]
fn cayley_reference_roundtrip_derivative_is_identity() {
    for x in [[0.0; 6], [2.0, -2.0, 2.0, 3.0, -1.0, 0.5]] {
        let jacobian = std::array::from_fn(|row| {
            gradient(x, |input| {
                let (q, p) = reference::se3_cay(input);
                reference::se3_cay_inv(q, p)[row]
            })
            .1
        });
        assert_matrix_close::<6>("reference inverse AD", jacobian, rows(&Mat6::identity().m));
    }
}

#[test]
fn wrong_trivialization_is_detected() {
    let x = [0.4, -0.3, 0.2, 2.0, -1.0, 3.0];
    let expected = se3_body_jacobian(x);
    let wrong =
        <Se3 as LieGroup>::dcay(twist(x.map(|v| -v))).expect("negative-control differential");
    let worst = wrong
        .m
        .iter()
        .enumerate()
        .fold(0.0_f64, |worst, (i, value)| {
            worst.max((value - expected[i / 6][i % 6]).abs())
        });
    assert!(worst > 0.1, "the right-trivialized control must be caught");
}

#[test]
fn raw_cayley_updates_do_not_flip_sign() {
    let delta = reference::so3_cay([0.0, 0.0, 0.125]);
    let mut q = [1.0_f64, 0.0, 0.0, 0.0];
    for _ in 0..32 {
        let next = reference::quat_mul(q, delta);
        for i in 0..4 {
            assert!((next[i] - q[i]).abs() < 0.1, "raw state jumped at the cut");
        }
        q = next;
    }
    assert!(
        q[0] < 0.0,
        "a raw quaternion must continue across the half turn"
    );
    assert!(reference::quat_canonicalize(q)[0] > 0.0);
}

#[test]
fn inverse_cayley_cancellation_keeps_translation_gradient() {
    let large = 9.0 * 2.0_f64.powi(1020);
    let tiny = f64::from_bits(1);
    for ratio in [2.0_f64, 3.0] {
        let w = (1.0 + 2.0 * ratio * ratio).sqrt().recip();
        for sign in [1.0, -1.0] {
            let q = [sign * w, sign * ratio * w, sign * ratio * w, 0.0];
            let factor = q[1] / q[0];
            for y in [large, large.next_down(), large.next_up()] {
                // Difference first is exact here. At ratio three, rounding
                // the scaled products separately loses part of this step.
                let expected = tiny + factor * (large - y);
                let p = [large, y, tiny];
                let x = reference::se3_cay_inv(q, p);
                let (value, derivative) = gradient(p, |point| {
                    reference::se3_cay_inv(q.map(Dual64::constant), point)[5]
                });
                assert_eq!(x[5], expected);
                assert_eq!(value, expected);
                assert_eq!(derivative, [factor, -factor, 1.0]);
            }
        }
    }
}

#[test]
fn inverse_cayley_reference_checks_range_after_halving() {
    let unit = 2.0_f64.powi(1020);
    let q = reference::so3_cay([4.0, 0.0, 0.0]);
    let x = reference::se3_cay_inv(q, [0.0, 9.0 * unit, 3.0 * unit]);
    assert_eq!([x[4] / unit, x[5] / unit], [15.0, -15.0]);
    let overflow = reference::se3_cay_inv(q, [0.0, 9.0 * unit, 0.0]);
    assert_eq!(overflow[5], f64::NEG_INFINITY);
}

#[test]
fn cayley_reference_preserves_extreme_finite_translations() {
    // Squaring w before multiplying v, or scaling v and rescaling only at the
    // end, would silently erase the representable x component in this case.
    let (q, p) = reference::se3_cay([0.0, 0.0, 1e308, 1e308, 0.0, 0.0]);
    assert!(q.into_iter().chain(p).all(f64::is_finite));
    assert!(p[0] > 0.0, "the tiny translation must not underflow away");
    assert!((p[0] / 4e-308 - 1.0).abs() <= 16.0 * f64::EPSILON);
    assert!((p[1] - 2.0).abs() <= 16.0 * f64::EPSILON);
    assert_eq!(p[2], 0.0);

    let (q, p) = reference::se3_cay([1e300, -2e300, 3e300, 4e300, -5e300, 6e300]);
    assert!(q.into_iter().chain(p).all(f64::is_finite));
    let norm_squared = q.into_iter().map(|v| v * v).sum::<f64>();
    assert!((norm_squared - 1.0).abs() <= 4.0 * f64::EPSILON);
    // In this scale regime the perpendicular terms are far below one ulp. The
    // independently known parallel projection is omega*(omega.v)/|omega|^2.
    assert_vector_close(
        "large-angle projection",
        p.map(|v| v / 1e300),
        [16.0 / 7.0, -32.0 / 7.0, 48.0 / 7.0],
    );
}
