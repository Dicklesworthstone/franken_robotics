use frob_control::NisGateOutcome::{Accepted, SlipRejected};
use frob_control::iekf_se23::contact::{ContactOdometry, Observation, ReplayError};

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
