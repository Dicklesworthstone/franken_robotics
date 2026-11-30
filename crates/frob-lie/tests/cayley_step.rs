#![forbid(unsafe_code)]

//! BD-011 positive Cayley steps and exact admission on stored f64 operands.
//!
//! Boundary decisions below were independently evaluated with Python's
//! `Fraction.from_float`: sum(omega_i^2) * h^2 <= Fraction.from_float(0.04).
//! They exercise host semantics, not the separate large guarded-kernel gate.

use frob_lie::{
    CAYLEY_BOUND_SQUARED, CAYLEY_BOUND_SQUARED_BITS, CayleyBound, CayleySubdivisionLimit, GaError,
    LieError, LieGroup, Quat, Se3, So3, So3Tangent, Twist, Vec3, cay_step, cayley_admitted,
};

fn vector(x: [f64; 3]) -> Vec3 {
    Vec3::new(x[0], x[1], x[2])
}

fn angular(x: [f64; 3]) -> So3Tangent {
    So3Tangent::new(vector(x))
}

fn close(actual: f64, expected: f64) {
    let tolerance = 64.0 * f64::EPSILON * expected.abs().max(1.0);
    assert!(
        actual.is_finite() && (actual - expected).abs() <= tolerance,
        "actual {actual:.17e}, expected {expected:.17e}, tolerance {tolerance:.1e}"
    );
}

fn close_vector(actual: Vec3, expected: [f64; 3]) {
    for (actual, expected) in [actual.x, actual.y, actual.z].into_iter().zip(expected) {
        close(actual, expected);
    }
}

fn quarter_turn() -> So3 {
    So3::try_from_quat(Quat {
        w: core::f64::consts::FRAC_1_SQRT_2,
        x: 0.0,
        y: 0.0,
        z: core::f64::consts::FRAC_1_SQRT_2,
    })
    .unwrap()
}

fn boundary_refusal(omega: [f64; 3], h: f64) -> CayleyBound {
    let error = cay_step(So3::identity(), angular(omega), h).unwrap_err();
    assert_eq!(error.refusal_code(), Some("FROB-REF-212"));
    assert_eq!(error.ga_error(), None);
    let LieError::CayleyBound(bound) = error else {
        panic!("expected a Cayley bound refusal, got {error:?}");
    };
    assert_eq!(bound.omega, omega);
    assert_eq!(bound.step_seconds.to_bits(), h.to_bits());
    bound
}

#[derive(Clone, Copy)]
struct AdmissionFixture {
    omega_bits: [u64; 3],
    h_bits: u64,
    admitted: bool,
}

impl AdmissionFixture {
    fn omega(self) -> Vec3 {
        vector(self.omega_bits.map(f64::from_bits))
    }

    fn h(self) -> f64 {
        f64::from_bits(self.h_bits)
    }
}

const EXACT_FIXTURES: [AdmissionFixture; 12] = [
    // The stored 0.2 is slightly above sqrt(the stored 0.04).
    AdmissionFixture {
        omega_bits: [0x3fc9_9999_9999_9999, 0, 0],
        h_bits: 0x3ff0_0000_0000_0000,
        admitted: true,
    },
    AdmissionFixture {
        omega_bits: [0x3fc9_9999_9999_999a, 0, 0],
        h_bits: 0x3ff0_0000_0000_0000,
        admitted: false,
    },
    AdmissionFixture {
        omega_bits: [0x3fbe_b851_eb85_1eb8, 0x3fc4_7ae1_47ae_147b, 0],
        h_bits: 0x3ff0_0000_0000_0000,
        admitted: true,
    },
    // Opposite scales make direct omega^2 or h^2 overflow or underflow.
    AdmissionFixture {
        omega_bits: [0x7fe1_ccf3_85eb_c8a0, 0, 0],
        h_bits: 0x0001_702a_e4d1_fb5d,
        admitted: true,
    },
    AdmissionFixture {
        omega_bits: [0x0007_30d6_7819_e8d2, 0, 0],
        h_bits: 0x7fbc_7b1f_3cac_7433,
        admitted: true,
    },
    AdmissionFixture {
        omega_bits: [0x6974_e718_d7d7_625a, 0, 0],
        h_bits: 0x1633_9874_ddd8_c623,
        admitted: true,
    },
    AdmissionFixture {
        omega_bits: [0x1668_7e92_154e_f7ac, 0, 0],
        h_bits: 0x6940_b8e0_acac_4eaf,
        admitted: true,
    },
    // Ordinary-sized adversarial values catch both direct evaluation and
    // rounding omega*h before evaluating the squared norm.
    AdmissionFixture {
        omega_bits: [
            0x4045_d2cd_8631_9627,
            0x4049_13cf_9544_62c1,
            0xc013_8d37_1948_d5ce,
        ],
        h_bits: 0x3f68_9374_bc6a_7efa,
        admitted: false,
    },
    AdmissionFixture {
        omega_bits: [
            0x4020_670b_94cd_f1a3,
            0xc03c_7948_a8b8_9e1d,
            0xc04d_dc1b_4417_639f,
        ],
        h_bits: 0x3f68_9374_bc6a_7efa,
        admitted: false,
    },
    AdmissionFixture {
        omega_bits: [
            0x3ff1_a41a_3cba_65a7,
            0xc000_29a0_ae1a_c233,
            0x3ffb_161b_4458_33c8,
        ],
        h_bits: 0x3fb1_eb85_1eb8_51ec,
        admitted: false,
    },
    AdmissionFixture {
        omega_bits: [
            0x3fe7_2d30_5a18_bd65,
            0x4025_e723_d504_99c4,
            0xc027_48d1_0d97_7441,
        ],
        h_bits: 0x3f89_9999_9999_999a,
        admitted: true,
    },
    AdmissionFixture {
        omega_bits: [
            0x404e_60b9_59b0_2578,
            0xc03b_0d8a_aa25_b578,
            0x4012_79e2_480b_442e,
        ],
        h_bits: 0x3f68_9374_bc6a_7efa,
        admitted: true,
    },
];

#[test]
fn stored_bound_bits_and_exact_equality_are_inclusive() {
    assert_eq!(CAYLEY_BOUND_SQUARED_BITS, 0x3fa4_7ae1_47ae_147b);
    assert_eq!(CAYLEY_BOUND_SQUARED.to_bits(), CAYLEY_BOUND_SQUARED_BITS);
    assert_eq!(CAYLEY_BOUND_SQUARED.to_bits(), 0.04_f64.to_bits());

    // 23595^2 + 81338^2 + 107374149^2 = 11529215046068470.
    // Dividing by 2^58 gives 5764607523034235 / 2^57, exactly the
    // stored f64 bound. This exercises equality, not a rounded near-tie.
    let omega = vector([23595.0, 81338.0, 107374149.0]).scale(1.0 / 536870912.0);
    assert!(cayley_admitted(omega, 1.0).unwrap());
    assert!(cay_step(So3::identity(), So3Tangent::new(omega), 1.0).is_ok());
    assert!(cayley_admitted(Vec3::new(omega.x, omega.y, omega.z.next_down()), 1.0).unwrap());
    assert!(!cayley_admitted(Vec3::new(omega.x, omega.y, omega.z.next_up()), 1.0).unwrap());
}

#[test]
fn admission_matches_independent_exact_dyadic_fixtures() {
    for (index, fixture) in EXACT_FIXTURES.into_iter().enumerate() {
        let omega = fixture.omega();
        let h = fixture.h();
        assert_eq!(
            cayley_admitted(omega, h).unwrap(),
            fixture.admitted,
            "exact fixture {index}"
        );
        let rotation = cay_step(So3::identity(), So3Tangent::new(omega), h);
        let pose = Se3::identity().cay_step(Twist::new(omega, Vec3::new(0.0, 0.0, 0.0)), h);
        if fixture.admitted {
            assert!(rotation.is_ok(), "SO(3) fixture {index}: {rotation:?}");
            assert!(pose.is_ok(), "SE(3) fixture {index}: {pose:?}");
        } else {
            assert_eq!(rotation.unwrap_err().refusal_code(), Some("FROB-REF-212"));
            assert_eq!(pose.unwrap_err().refusal_code(), Some("FROB-REF-212"));
        }
    }
}

#[test]
fn admission_is_invariant_to_axis_permutation_and_velocity_sign() {
    for fixture in EXACT_FIXTURES {
        let w = fixture.omega_bits.map(f64::from_bits);
        for [i, j, k] in [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ] {
            for signs in 0..8 {
                let omega = vector(std::array::from_fn(|axis| {
                    let component = w[[i, j, k][axis]];
                    if signs & (1 << axis) == 0 {
                        component
                    } else {
                        -component
                    }
                }));
                assert_eq!(
                    cayley_admitted(omega, fixture.h()).unwrap(),
                    fixture.admitted
                );
            }
        }
    }
}

#[test]
fn published_examples_return_actionable_refusals_without_clamping() {
    let admitted = So3::identity()
        .cay_step(angular([0.0, 0.0, 0.1875]), 1.0)
        .unwrap();
    let half = 0.1875 / 2.0;
    close_vector(
        admitted.rotate(Vec3::new(1.0, 0.0, 0.0)).unwrap(),
        [
            (1.0 - half * half) / (1.0 + half * half),
            2.0 * half / (1.0 + half * half),
            0.0,
        ],
    );
    for (angle, count) in [(0.25, 2), (0.61, 4), (0.2, 2), (0.4, 3)] {
        let bound = boundary_refusal([0.0, 0.0, angle], 1.0);
        assert_eq!(bound.substeps, count);
        close(bound.omega_h, angle);
        assert_eq!(bound.substep_seconds, 1.0 / count as f64);
        // Bare cay remains available independently of the stepping policy.
        assert!(<So3 as LieGroup>::cay(angular([0.0, 0.0, angle])).is_ok());
    }
}

#[test]
fn suggested_rounded_substeps_are_actually_admitted() {
    for (omega, h) in [
        ([0.25, 0.0, 0.0], 1.0),
        ([0.2, 0.0, 0.0], 1.0),
        ([0.4, 0.0, 0.0], 1.0),
        ([3.0, 4.0, 0.0], 1.0),
        ([20.0, -10.0, 5.0], 0.025),
        ([f64::MAX, 0.0, 0.0], f64::MIN_POSITIVE),
        ([1e308, 0.0, 0.0], 1e-300),
    ] {
        let bound = boundary_refusal(omega, h);
        assert!(bound.substeps >= 2);
        let actual_h = h / bound.substeps as f64;
        assert_eq!(bound.substep_seconds.to_bits(), actual_h.to_bits());
        assert!(actual_h > 0.0 && actual_h.is_finite());
        assert!(
            cayley_admitted(vector(omega), actual_h).unwrap(),
            "{bound:?}"
        );
        assert!(cay_step(So3::identity(), angular(omega), actual_h).is_ok());
        assert!(
            cay_step(
                Se3::identity(),
                Twist::new(vector(omega), Vec3::new(1.0, -2.0, 3.0)),
                actual_h
            )
            .is_ok()
        );
    }
}

#[test]
fn unrepresentable_subdivision_counts_have_a_distinct_error() {
    for h in [1.0, f64::MAX] {
        let omega = [f64::MAX, -f64::MAX, f64::MAX];
        let error = cay_step(So3::identity(), angular(omega), h).unwrap_err();
        assert_eq!(error.refusal_code(), None);
        assert_eq!(error.ga_error(), None);
        let LieError::CayleySubdivisionLimit(CayleySubdivisionLimit {
            omega: returned_omega,
            step_seconds,
            maximum_substeps,
        }) = error
        else {
            panic!("expected subdivision-domain error, got {error:?}");
        };
        assert_eq!(returned_omega, omega);
        assert_eq!(step_seconds, h);
        assert_eq!(maximum_substeps, u64::MAX);
        assert!(!cayley_admitted(vector(omega), h / maximum_substeps as f64).unwrap());
    }
}

#[test]
fn opposite_extreme_scales_preserve_nonzero_motion() {
    let smallest = f64::from_bits(1);
    for (omega, h) in [(f64::MAX, smallest), (smallest, f64::MAX)] {
        assert!(cayley_admitted(Vec3::new(omega, 0.0, 0.0), h).unwrap());
        let result = cay_step(So3::identity(), angular([omega, 0.0, 0.0]), h).unwrap();
        let q = result.as_quat();
        assert!(q.x > 0.0 && q.x.is_finite());
        // At this scale, 1 + (omega*h/2)^2 rounds to exactly one.
        assert_eq!(q.x, omega * h / 2.0);
        assert_eq!(q.w, 1.0);
    }
}

#[test]
fn rotation_step_uses_body_frame_right_composition() {
    let result = cay_step(quarter_turn(), angular([0.125, 0.0, 0.0]), 1.0).unwrap();
    let half = 0.0625;
    let sine = 2.0 * half / (1.0 + half * half);
    let cosine = (1.0 - half * half) / (1.0 + half * half);
    close_vector(
        result.rotate(Vec3::new(0.0, 0.0, 1.0)).unwrap(),
        [sine, 0.0, cosine],
    );
    close_vector(
        result.rotate(Vec3::new(1.0, 0.0, 0.0)).unwrap(),
        [0.0, 1.0, 0.0],
    );
}

#[test]
fn rigid_body_step_preserves_cayley_translation_coupling() {
    let pose = Se3::from_parts(quarter_turn(), Vec3::new(2.0, -3.0, 5.0)).unwrap();
    let velocity = Twist::new(Vec3::new(0.0, 0.0, 0.125), Vec3::new(1.0, 0.0, 0.0));
    let result = pose.cay_step(velocity, 1.0).unwrap();
    let half = 0.0625;
    let denominator = 1.0 + half * half;
    // (I - hat(omega)/2)^-1 v = (1, half, 0)/(1 + half^2),
    // then the initial quarter-turn transports it to the parent frame.
    close_vector(
        result.translation(),
        [2.0 - half / denominator, -3.0 + 1.0 / denominator, 5.0],
    );
    close_vector(
        result.rotation().rotate(Vec3::new(1.0, 0.0, 0.0)).unwrap(),
        [
            -2.0 * half / denominator,
            (1.0 - half * half) / denominator,
            0.0,
        ],
    );
}

#[test]
fn pure_translation_is_unbounded_by_the_angular_phase_policy() {
    let pose = Se3::from_parts(quarter_turn(), Vec3::new(2.0, -3.0, 5.0)).unwrap();
    let result = cay_step(
        pose,
        Twist::new(Vec3::new(0.0, 0.0, 0.0), Vec3::new(100.0, -50.0, 25.0)),
        2.0,
    )
    .unwrap();
    close_vector(result.translation(), [102.0, 197.0, 55.0]);
    for (actual, expected) in result
        .rotation()
        .matrix()
        .m
        .into_iter()
        .zip(pose.rotation().matrix().m)
    {
        close(actual, expected);
    }
}

#[test]
fn signed_zero_steps_return_the_original_pose_after_validation() {
    let rotation = quarter_turn();
    let pose = Se3::from_parts(rotation, Vec3::new(2.0, -3.0, 5.0)).unwrap();
    let huge = Vec3::new(f64::MAX, -f64::MAX, f64::MAX);
    for h in [0.0, -0.0] {
        assert!(cayley_admitted(huge, h).unwrap());
        assert_eq!(
            rotation.cay_step(So3Tangent::new(huge), h).unwrap(),
            rotation
        );
        assert_eq!(pose.cay_step(Twist::new(huge, huge), h).unwrap(), pose);
    }
}

#[test]
fn negating_velocity_reverses_an_admitted_positive_step() {
    let pose = Se3::from_parts(quarter_turn(), Vec3::new(2.0, -3.0, 5.0)).unwrap();
    let velocity = Twist::new(Vec3::new(0.3, -0.2, 0.5), Vec3::new(3.0, 4.0, -2.0));
    let forward = pose.cay_step(velocity, 0.125).unwrap();
    let backward = forward.cay_step(velocity.scale(-1.0), 0.125).unwrap();
    close_vector(backward.translation(), [2.0, -3.0, 5.0]);
    for (actual, expected) in backward
        .rotation()
        .matrix()
        .m
        .into_iter()
        .zip(pose.rotation().matrix().m)
    {
        close(actual, expected);
    }
    let rotation = pose.rotation();
    let angular = So3Tangent::new(velocity.angular);
    let recovered = cay_step(
        cay_step(rotation, angular, 0.125).unwrap(),
        angular.scale(-1.0),
        0.125,
    )
    .unwrap();
    for (actual, expected) in recovered.matrix().m.into_iter().zip(rotation.matrix().m) {
        close(actual, expected);
    }
}

#[test]
fn negative_and_nonfinite_time_steps_are_typed_errors() {
    for h in [
        -1.0,
        -f64::from_bits(1),
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
    ] {
        let omega = Vec3::new(0.0, 0.0, 0.0);
        for error in [
            cayley_admitted(omega, h).unwrap_err(),
            cay_step(So3::identity(), So3Tangent::new(omega), h).unwrap_err(),
            cay_step(Se3::identity(), Twist::zero(), h).unwrap_err(),
        ] {
            let LieError::InvalidStep { step_seconds } = error else {
                panic!("expected invalid time-step error, got {error:?}");
            };
            assert_eq!(step_seconds.to_bits(), h.to_bits());
            assert_eq!(error.refusal_code(), None);
        }
    }
}

#[test]
fn all_velocity_coordinates_are_validated_even_at_zero_time() {
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        for axis in 0..6 {
            let mut coordinates = [0.0; 6];
            coordinates[axis] = bad;
            let omega = vector([coordinates[0], coordinates[1], coordinates[2]]);
            let velocity = Twist::new(
                omega,
                vector([coordinates[3], coordinates[4], coordinates[5]]),
            );
            for h in [0.0, -0.0, 1.0] {
                let error = cay_step(Se3::identity(), velocity, h).unwrap_err();
                assert!(matches!(error, LieError::Host(GaError::NonFinite { .. })));
                if axis < 3 {
                    assert!(matches!(
                        cayley_admitted(omega, h),
                        Err(LieError::Host(GaError::NonFinite { .. }))
                    ));
                    assert!(matches!(
                        cay_step(So3::identity(), So3Tangent::new(omega), h),
                        Err(LieError::Host(GaError::NonFinite { .. }))
                    ));
                }
            }
        }
    }
}

#[test]
fn unrepresentable_translation_increment_is_not_an_angular_refusal() {
    let velocity = Twist::new(Vec3::new(0.0, 0.0, 0.0), Vec3::new(f64::MAX, 0.0, 0.0));
    assert!(cayley_admitted(velocity.angular, 2.0).unwrap());
    let error = cay_step(Se3::identity(), velocity, 2.0).unwrap_err();
    assert!(matches!(error, LieError::Host(GaError::NonFinite { .. })));
    assert_eq!(error.refusal_code(), None);
}
