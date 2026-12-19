use frob_control::NisGateOutcome::{Accepted, SlipRejected};
use frob_control::iekf_se23::contact::{ContactOdometry, Observation, ReplayError};
use frob_control::iekf_se23::landmarks::{LandmarkFilter, SensorNoise};

const DT: f64 = 0.004;

fn sample(i: u32, left: Option<[f64; 3]>) -> Observation {
    Observation {
        from: f64::from(i) * DT,
        time: f64::from(i + 1) * DT,
        gyro: [0.; 3],
        accel: [0., 0., 9.80665],
        stance: [left, None],
    }
}

#[test]
fn yaw_and_origin_are_gauge_and_a_turn_requires_the_correct_foot_lever() {
    let mut a = ContactOdometry::new(DT, 0., [0.; 3], 11.345).unwrap();
    let mut b =
        ContactOdometry::new(DT, std::f64::consts::FRAC_PI_2, [3., -8., 1.], 11.345).unwrap();
    let mut wrong = a;
    for i in 0..100 {
        let angle = f64::from(i + 1) * DT;
        // A fixed foot at [0.5,0,-1] while the base yaws and translates.
        let x = 0.5 - 0.1 * angle;
        let mut row = sample(i, Some([x * angle.cos(), -x * angle.sin(), -1.]));
        row.gyro[2] = 1.;
        let l = a.step(row).unwrap();
        let r = b.step(row).unwrap();
        if i > 0 {
            let (Some(Accepted { nis: u, .. }), Some(Accepted { nis: v, .. })) = (l[0], r[0])
            else {
                panic!("gauge changed stance acceptance");
            };
            assert!((u - v).abs() < 1e-10);
        }
        row.stance[0].as_mut().unwrap()[0] += 0.15;
        wrong.step(row).unwrap();
        let (s, t) = (a.filter().state, b.filter().state);
        assert!((s.v[0] - t.v[1]).abs() < 1e-12 && (s.v[1] + t.v[0]).abs() < 1e-12);
        assert!((s.p[0] - t.p[1] - 8.).abs() < 1e-12);
        assert!((s.p[1] + t.p[0] - 3.).abs() < 1e-12);
        assert!((s.p[2] - t.p[2] + 1.).abs() < 1e-12);
        assert!(a.filter().vel_var > 0. && a.filter().vel_var == b.filter().vel_var);
    }
    assert!((a.filter().state.v[0] - 0.1).abs() < 1e-4);
    assert!(a.filter().state.v[1].abs() < 1e-12);
    assert!(wrong.filter().state.v[1].abs() > 0.1);
}

#[test]
fn discontinuity_cannot_reuse_stance_and_one_bad_foot_cannot_reject_the_other() {
    let mut filter = ContactOdometry::new(DT, 0., [0.; 3], 11.345).unwrap();
    let a = Some([0., 0.2, -1.]);
    let b = Some([0.25, 0.2, -1.]);
    filter.step(sample(0, a)).unwrap();
    let before = *filter.filter();
    assert_eq!(filter.step(sample(2, a)), Err(ReplayError::Clock));
    assert_eq!(filter.step(sample(0, a)), Err(ReplayError::Clock));
    let mut bad = sample(1, a);
    bad.gyro[2] = f64::NAN;
    assert_eq!(filter.step(bad), Err(ReplayError::Measurement));
    assert_eq!(*filter.filter(), before);
    filter.step(sample(1, None)).unwrap();
    let mut row = sample(2, b);
    row.stance[1] = a;
    assert_eq!(filter.step(row).unwrap(), [None; 2]);
    let mut slip = sample(3, a);
    slip.stance[1] = a;
    assert!(matches!(
        filter.step(slip).unwrap(),
        [Some(SlipRejected { .. }), Some(Accepted { .. })]
    ));
    assert_eq!(filter.filter().state.v, [0.; 3]);
    assert!(matches!(
        filter.step(sample(4, a)).unwrap()[0],
        Some(Accepted { .. })
    ));
}

#[test]
fn two_gates_use_one_prediction_and_fuse_both_observations() {
    let mut a = ContactOdometry::new(DT, 0., [0.; 3], 11.345).unwrap();
    let mut b = a;
    let mut row = sample(0, Some([0., 0., -1.]));
    row.stance[1] = row.stance[0];
    a.step(row).unwrap();
    b.step(row).unwrap();
    // Each foot is admissible at the prior, but a sequential update would
    // reject the second and reverse the sign of v on swapping foot labels.
    let mut row = sample(1, Some([-0.5 * DT, 0., -1.]));
    row.stance[1] = Some([0.4 * DT, 0., -1.]);
    let u = a.step(row).unwrap();
    row.stance.reverse();
    let mut v = b.step(row).unwrap();
    v.reverse();
    assert!(matches!(u, [Some(Accepted { .. }), Some(Accepted { .. })]));
    assert_eq!(u, v);
    assert_eq!(a.filter(), b.filter());
    let prior = 0.05 + 2. * DT * 0.02;
    let gain = prior / (prior + 0.01 / 2.);
    assert!((a.filter().state.v[0] - gain * 0.05).abs() < 1e-14);
    assert!((a.filter().vel_var - (1. - gain) * prior).abs() < 1e-14);
}

fn stationary() -> LandmarkFilter {
    LandmarkFilter::new(DT, 0., [0.; 3], SensorNoise::KITCHEN).unwrap()
}

// Independent LDLᵀ factorization. A positive diagonal alone cannot detect
// invalid cross-covariances introduced by switching support.
fn assert_spd(filter: &LandmarkFilter) {
    let p = filter.covariance();
    let mut l = vec![vec![0.; p.len()]; p.len()];
    for i in 0..p.len() {
        for j in 0..=i {
            assert_eq!(p[i][j], p[j][i]);
            let v = p[i][j] - (0..j).map(|k| l[i][k] * l[k][k] * l[j][k]).sum::<f64>();
            if i == j {
                assert!(v.is_finite() && v > 0., "nonpositive pivot {i}: {v}");
                l[i][i] = v;
            } else {
                l[i][j] = v / l[j][j];
            }
        }
    }
}

#[test]
fn touchdown_copies_all_correlations_liftoff_removes_history_and_bad_clocks_are_atomic() {
    let mut filter = stationary();
    let mut both = sample(0, Some([0.1, 0.15, -0.7]));
    both.stance[1] = Some([0.1, -0.15, -0.7]);
    assert_eq!(filter.dimension(), 15);
    assert_eq!(filter.step(both).unwrap().dimension, 0);
    assert_eq!(filter.dimension(), 21);
    assert_spd(&filter);
    for i in 0..3 {
        let p = filter.covariance();
        for j in 0..15 {
            assert_eq!(p[15 + i][j], p[6 + i][j]);
            assert_eq!(p[18 + i][j], p[6 + i][j]);
        }
        assert_eq!(p[15 + i][18 + i], p[6 + i][6 + i]);
        assert!((p[15 + i][15 + i] - p[6 + i][6 + i] - SensorNoise::KITCHEN.lever).abs() < 1e-16);
    }
    let snapshot = filter.clone();
    for bad in [
        sample(0, None),
        sample(2, None),
        Observation {
            time: f64::NAN,
            ..sample(1, None)
        },
    ] {
        assert_eq!(filter.step(bad), Err(ReplayError::Clock));
        assert_eq!(filter, snapshot);
    }
    let mut invalid = sample(1, Some([0., f64::INFINITY, 0.]));
    assert_eq!(filter.step(invalid), Err(ReplayError::Measurement));
    invalid.stance = [None; 2];
    invalid.gyro[0] = f64::MAX;
    assert_eq!(filter.step(invalid), Err(ReplayError::Divergence));
    assert_eq!(filter, snapshot);
    let mut right = sample(1, None);
    right.stance[1] = both.stance[1];
    let update = filter.step(right).unwrap();
    assert_eq!(update.dimension, 3);
    assert_eq!(update.speed_mps, [None, Some(0.)]);
    assert_eq!(filter.dimension(), 18);
    assert_eq!(filter.landmarks(), right.stance);
    assert_spd(&filter);
    let new_left = Some([2., 0.15, -0.7]);
    let mut shifted = sample(2, new_left);
    shifted.stance[1] = both.stance[1];
    let update = filter.step(shifted).unwrap();
    assert_eq!(update.speed_mps, [None, Some(0.)]);
    assert_eq!(filter.landmarks(), shifted.stance);
    assert_spd(&filter);
    assert_eq!(filter.step(sample(3, None)).unwrap().dimension, 0);
    assert_eq!(filter.dimension(), 15);
    assert_eq!(filter.landmarks(), [None; 2]);
    assert_spd(&filter);
}

#[test]
fn slip_inflates_both_noise_terms_for_one_foot_then_recovers() {
    let mut a = stationary();
    let mut b = LandmarkFilter::new(
        DT,
        0.,
        [0.; 3],
        SensorNoise {
            slip_factor: 1.,
            ..SensorNoise::KITCHEN
        },
    )
    .unwrap();
    let mut row = sample(0, Some([0., 0.1, -1.]));
    row.stance[1] = Some([0., -0.1, -1.]);
    a.step(row).unwrap();
    b.step(row).unwrap();
    let mut slip = sample(1, Some([0.003, 0.1, -1.]));
    slip.stance[1] = row.stance[1];
    let weighted = a.step(slip).unwrap();
    let full = b.step(slip).unwrap();
    assert_eq!(weighted.dimension, 6);
    assert_eq!(weighted.downweighted, [true, false]);
    assert_eq!(weighted.speed_mps, [Some(0.75), Some(0.)]);
    assert!((weighted.residual[0] - 0.003).abs() < 1e-14);
    assert!(weighted.covariance[0][3] > 0.);
    let q = SensorNoise::KITCHEN;
    let delta = (q.slip_factor - 1.) * (q.lever + DT * q.contact_walk);
    for i in 0..6 {
        let expected = if i < 3 { delta } else { 0. };
        assert!((weighted.covariance[i][i] - full.covariance[i][i] - expected).abs() < 1e-15);
    }
    assert!(weighted.nis < full.nis);
    assert!(a.state().v[0].abs() < b.state().v[0].abs());
    assert_eq!(a.dimension(), 21);
    let recovered = a
        .step(Observation {
            stance: slip.stance,
            ..sample(2, None)
        })
        .unwrap();
    assert_eq!(recovered.downweighted, [false; 2]);
    assert_spd(&a);
}

#[test]
fn stacked_updates_commute_with_yaw_translation_and_left_right_relabelling() {
    let mut a = stationary();
    let mut swapped = a.clone();
    let mut gauge = LandmarkFilter::new(
        DT,
        std::f64::consts::FRAC_PI_2,
        [3., -2., 0.7],
        SensorNoise::KITCHEN,
    )
    .unwrap();
    for i in 0..240 {
        let t = f64::from(i) * DT;
        let mut row = sample(
            i,
            (i % 67 < 53).then_some([0.1 + 0.003 * t.sin(), 0.1, -0.8]),
        );
        row.stance[1] = (i % 59 < 41).then_some([0.2, -0.12 + 0.002 * t.cos(), -0.8]);
        row.accel = [0.1 * t.cos(), 0.2 * t.sin(), 9.8];
        row.gyro = [0.001, 0.004, 0.06];
        let obs = a.step(row).unwrap();
        let transformed = gauge.step(row).unwrap();
        row.stance.reverse();
        let other = swapped.step(row).unwrap();
        assert_eq!(obs.dimension, other.dimension);
        assert_eq!(obs.downweighted, transformed.downweighted);
        assert!((obs.nis - other.nis).abs() < 1e-9);
        assert!((obs.nis - transformed.nis).abs() < 1e-7);
        let (s, g, b) = (a.state(), gauge.state(), swapped.state());
        let p = [3. - s.p[1], -2. + s.p[0], 0.7 + s.p[2]];
        let v = [-s.v[1], s.v[0], s.v[2]];
        let r = [s.r[1].map(|x| -x), s.r[0], s.r[2]];
        for j in 0..3 {
            assert!((p[j] - g.p[j]).abs() < 1e-9);
            assert!((v[j] - g.v[j]).abs() < 1e-9);
            assert!((s.p[j] - b.p[j]).abs() < 1e-9);
            assert!((s.v[j] - b.v[j]).abs() < 1e-9);
            for k in 0..3 {
                assert!((r[j][k] - g.r[j][k]).abs() < 1e-9);
                assert!((s.r[j][k] - b.r[j][k]).abs() < 1e-9);
            }
        }
        assert_spd(&gauge);
    }
    let (bg, ba) = a.biases();
    assert!(bg.iter().any(|x| x.abs() > 1e-9) && ba.iter().any(|x| x.abs() > 1e-9));
}
