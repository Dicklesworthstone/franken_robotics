//! Synthetic reference trajectories and exact linear-Gaussian calibration.
//! No simulated truth enters an Estimator packet.

use frob_control::estimator_scoring::*;
use frob_core::qty::{Time, Velocity};
use frob_core::refusal::{RefusalCode, RetryPolicy};
use frob_lie::{So3, So3Tangent, Vec3};
use frob_sense::SensorRng;
use std::io::{self, Write};

fn log(name: &str, value: impl std::fmt::Display) {
    writeln!(io::stdout().lock(), "synthetic.estimator {name} {value}").unwrap();
}

fn rotation([x, y, z]: Vector) -> So3 {
    So3::exp(So3Tangent::new(Vec3::new(x, y, z))).unwrap()
}

fn move_pose(x: Pose, r: So3, t: Vector) -> Pose {
    let v = r
        .rotate(Vec3::new(x.position[0], x.position[1], x.position[2]))
        .unwrap();
    Pose {
        position: [v.x + t[0], v.y + t[1], v.z + t[2]],
        attitude: r.compose(x.attitude).unwrap(),
        ..x
    }
}

fn ruler(scale: f64) -> Vec<Pose> {
    (0..=10_000)
        .map(|i| Pose {
            position: [scale * f64::from(i) / 10_000., 0., 0.],
            ..Pose::default()
        })
        .collect()
}

#[test]
fn gauge_score_two_metre_estimate() {
    let score = trajectory_score(&ruler(1.), &ruler(2.), Alignment::InitialYawTranslation).unwrap();
    log("metric_drift", score.aligned_drift.value());
    log("drift_fraction", score.drift_fraction.unwrap());
    assert_eq!(score.aligned_drift.value(), 1.);
    assert_eq!(score.max_aligned_error.value(), 1.);
    assert_eq!(score.drift_fraction, Some(1.));
    // An early error cannot disappear from the maximum at the endpoint.
    let mut estimate = ruler(1.);
    estimate[100].position[2] = 3.;
    let recovered =
        trajectory_score(&ruler(1.), &estimate, Alignment::InitialYawTranslation).unwrap();
    assert_eq!(recovered.aligned_drift.value(), 0.);
    assert_eq!(recovered.max_aligned_error.value(), 3.);
}

#[test]
fn scale_fit_refused_464() {
    let truth = ruler(1.);
    let estimate = ruler(2.);
    assert!(
        truth
            .iter()
            .zip(&estimate)
            .all(|(t, e)| t.position[0] == 0.5 * e.position[0])
    );
    for rule in [
        Alignment::FittedScale,
        Alignment::FullRotation,
        Alignment::TimeWarp,
    ] {
        let Err(ScoringError::Refused(r)) = trajectory_score(&truth, &estimate, rule) else {
            panic!("accepted {rule:?}")
        };
        if rule == Alignment::FittedScale {
            log("refusal", r.code)
        }
        assert_eq!(r.code, RefusalCode::FrobRef464);
        assert_eq!(r.pointer, "/alignment");
        assert_eq!(r.retry, RetryPolicy::AfterChange);
        assert_eq!(r.repairs.len(), 2);
    }
}

#[test]
fn yaw_and_translation_are_free() {
    let truth = ruler(1.);
    let r = rotation([0., 0., 30_f64.to_radians()]);
    let estimate = truth
        .iter()
        .map(|&x| move_pose(x, r, [5., -3., 2.]))
        .collect::<Vec<_>>();
    let score = trajectory_score(&truth, &estimate, Alignment::InitialYawTranslation).unwrap();
    log("gauge_error", score.max_aligned_error.value());
    assert!(score.max_aligned_error.value() < 1e-12);
    let x = Pose {
        attitude: rotation([0., std::f64::consts::FRAC_PI_2, 0.]),
        ..Pose::default()
    };
    let gauge = gauge_align(
        x,
        move_pose(x, r, [0.; 3]),
        Alignment::InitialYawTranslation,
    )
    .unwrap();
    assert_eq!(gauge.axis, 1);
    assert!((gauge.yaw.value() + 30_f64.to_radians()).abs() < 1e-12);
    let near_vertical = |x: f64| Pose {
        attitude: rotation([0., x.acos(), 0.])
            .compose(rotation([std::f64::consts::FRAC_PI_4, 0., 0.]))
            .unwrap(),
        ..Pose::default()
    };
    let gauge = gauge_align(
        near_vertical(0.001 - 1e-9),
        near_vertical(0.001 + 1e-9),
        Alignment::InitialYawTranslation,
    )
    .unwrap();
    assert_eq!(gauge.axis, 1);
    assert!(gauge.yaw.value().abs() < 1e-10);
    let y = Pose {
        attitude: rotation([std::f64::consts::FRAC_PI_2, 0., 0.]),
        ..Pose::default()
    };
    assert!(gauge_align(x, y, Alignment::InitialYawTranslation).is_err());
}

#[test]
fn roll_offset_is_charged() {
    let truth = [
        Pose::default(),
        Pose {
            position: [0., 1., 0.],
            ..Pose::default()
        },
    ];
    let roll = 5_f64.to_radians();
    let estimate = truth.map(|x| move_pose(x, rotation([roll, 0., 0.]), [0.; 3]));
    let score = trajectory_score(&truth, &estimate, Alignment::InitialYawTranslation).unwrap();
    log("roll_drift", score.aligned_drift.value());
    assert!((score.aligned_drift.value() - 2. * (roll / 2.).sin()).abs() < 1e-14);
    assert!((score.tilt_error.value() - roll).abs() < 1e-14);
}

#[test]
fn least_squares_alignment_closed_form() {
    let score = trajectory_score(&ruler(1.), &ruler(2.), Alignment::InitialYawTranslation).unwrap();
    log("alignment_rms", score.aligned_rms.value());
    assert!((score.aligned_rms.value() - 0.2887).abs() < 5e-5);
    // Independent brute-force search. This non-symmetric horizontal cloud
    // has a nonzero optimizer, a vertical residual and no free scale.
    let truth = [[1., 0., 1.], [0., 2., 0.], [-1., 0., -1.], [0., -2., 0.]].map(|position| Pose {
        position,
        ..Pose::default()
    });
    let estimate = truth.map(|mut x| {
        x.position[0] *= 1.2;
        x.position[2] *= 0.9;
        move_pose(x, rotation([0., 0., 0.57631]), [0.; 3])
    });
    let fitted = trajectory_score(&truth, &estimate, Alignment::InitialYawTranslation)
        .unwrap()
        .aligned_rms
        .value();
    let mut best = f64::INFINITY;
    for step in -250_000..=250_000 {
        let (s, c) = (std::f64::consts::PI * f64::from(step) / 250_000.).sin_cos();
        let mut loss = 0.;
        for (x, y) in truth.iter().zip(estimate) {
            let [a, b, d] = y.position;
            let [u, v, w] = x.position;
            loss += (u - c * a + s * b).powi(2) + (v - s * a - c * b).powi(2) + (w - d).powi(2);
        }
        best = best.min((loss / 4.).sqrt());
    }
    log("rms_search_error", (best - fitted).abs());
    assert!((best - fitted).abs() < 1e-9);
}

#[test]
fn chi_square_bounds_table() {
    for (m, [lo, hi]) in [
        (3, [2.85008494, 3.15370349]),
        (12, [11.69826241, 12.30552616]),
    ] {
        let b = ChiSquare::new((m * 1000) as f64, 1000, m * 1000, 0.95).unwrap();
        let diff = (b.lower - lo).abs().max((b.upper - hi).abs());
        log(&format!("chi{m}_error"), diff);
        assert!(diff < 1e-8);
    }
    assert!((chi_square_quantile(5, 0.999).unwrap() - 20.51500565).abs() < 1e-8);
    assert!((chi_square_quantile(1, 0.95).unwrap() - 3.841458820694124).abs() < 1e-11);
    assert!((chi_square_quantile(2, 0.95).unwrap() + 2. * 0.05_f64.ln()).abs() < 1e-11);
    for p in [1e-12_f64, 1. - 1e-12] {
        let exact = -2. * (-p).ln_1p();
        assert!((chi_square_quantile(2, p).unwrap() / exact - 1.).abs() < 1e-12);
    }
    assert!(chi_square_quantile(0, 0.1).is_err());
    assert!(chi_square_quantile(3, f64::NAN).is_err());
    assert!(ChiSquare::independent_nees(&[], 0.95).is_err());
}

#[test]
fn manifest_changes_with_each_protocol_field() {
    let m = ScoringManifest::new(0, 240);
    log("manifest", m.digest());
    log("seed_range", "0..199");
    for alt in [
        ScoringManifest {
            alignment: Alignment::TimeWarp,
            ..m
        },
        ScoringManifest {
            consistency_level: 0.96,
            ..m
        },
        ScoringManifest {
            coverage_level: 0.94,
            ..m
        },
        ScoringManifest {
            upper_nees_level: 0.99,
            ..m
        },
        ScoringManifest {
            min_coverage: 0.79,
            ..m
        },
        ScoringManifest {
            max_drift: 0.019,
            ..m
        },
        ScoringManifest { seed: 1, ..m },
        ScoringManifest { packets: 239, ..m },
    ] {
        assert_ne!(m.digest(), alt.digest())
    }
}

// Synthetic linear system with two tilt components, three velocities and
// three relative positions. Independent diagonal measurement noise allows
// exact scalar conditioning. P(p,v) is carried through both corrections.
fn reference(seed: u64, planted_accel: f64) -> Consistency {
    const DT: f64 = 0.2;
    const STEPS: u64 = 240;
    let q = [1e-6_f64, 1e-6, 1e-4, 1e-4, 1e-4, 1e-4, 1e-4, 1e-4];
    let mut rng = SensorRng::new(seed);
    let mut normal = || rng.next_standard_normal().value();
    let mut estimate = [0.; 8];
    estimate[2] = 0.5;
    let mut truth = estimate;
    let mut p = q;
    p[5..].fill(0.);
    let mut pv = [0.; 3];
    let mut nis = Vec::new();
    let mut length = 0.;
    for i in 0..5 {
        truth[i] += normal() * p[i].sqrt();
    }
    let squared = |e: &[f64; 8], t: &[f64; 8], p: &[f64; 8], range: std::ops::Range<usize>| {
        range.map(|i| (e[i] - t[i]).powi(2) / p[i]).sum::<f64>()
    };
    let mut obs = vec![squared(&estimate, &truth, &p, 0..5)];
    let mut relative = Vec::new();
    for _ in 0..STEPS {
        let previous = truth;
        for i in 0..3 {
            truth[5 + i] += DT * truth[2 + i];
            estimate[5 + i] += DT * estimate[2 + i];
            p[5 + i] += 2. * DT * pv[i] + DT * DT * p[2 + i];
            pv[i] += DT * p[2 + i];
        }
        estimate[2] += planted_accel * DT;
        estimate[5] += 0.5 * planted_accel * DT * DT;
        for i in 0..8 {
            p[i] += q[i];
            truth[i] += normal() * q[i].sqrt();
        }
        length += (5..8)
            .map(|i| (truth[i] - previous[i]).powi(2))
            .sum::<f64>()
            .sqrt();
        let mut innovation = InnovationRecord {
            dimension: 8,
            ..InnovationRecord::default()
        };
        for i in 0..8 {
            let residual = truth[i] + normal() * q[i].sqrt() - estimate[i];
            let s = p[i] + q[i];
            innovation.residual[i] = residual;
            innovation.covariance[i][i] = s;
            let gain = p[i] / s;
            estimate[i] += gain * residual;
            if i >= 2 {
                let axis = (i - 2) % 3;
                let other = if i < 5 { i + 3 } else { i - 3 };
                estimate[other] += pv[axis] / s * residual;
                p[other] -= pv[axis] * pv[axis] / s;
                pv[axis] *= 1. - gain;
            }
            p[i] *= 1. - gain;
        }
        nis.push(innovation.accepted_nis().unwrap().unwrap());
        obs.push(squared(&estimate, &truth, &p, 0..5));
        relative.push(squared(&estimate, &truth, &p, 5..8));
    }
    let drift = (5..8)
        .map(|i| (truth[i] - estimate[i]).powi(2))
        .sum::<f64>()
        .sqrt()
        / length;
    consistency(
        ScoringManifest::new(seed, STEPS),
        Some(drift),
        &nis,
        &obs,
        &relative,
    )
    .unwrap()
}

#[test]
fn kalman_reference_is_consistent() {
    let mut nis = 0;
    let mut nees = 0;
    let mut alarm = 0;
    let mut endpoints = Vec::new();
    for seed in 0..200 {
        let c = reference(seed, 0.);
        nis += usize::from(c.nis.unwrap().inside());
        nees += usize::from(c.nees.inside());
        alarm += usize::from(c.overconfident);
        endpoints.push(c.nees.mean);
    }
    log("nis_inside", nis);
    log("nees_inside", nees);
    log("false_alarms", alarm);
    assert!(
        nis >= 180 && nees >= 180 && alarm <= 2,
        "{nis} {nees} {alarm}"
    );
    let pooled = ChiSquare::independent_nees(&endpoints, 0.95).unwrap();
    assert_eq!((pooled.count, pooled.dof), (200, 1000));
    assert!(pooled.inside());
}

#[test]
fn planted_bias_sets_overconfident() {
    let clean = reference(0, 0.);
    let planted = reference(0, 0.2);
    log("bias_coverage", planted.coverage);
    log("bias_nees", planted.nees.mean);
    assert!(!clean.overconfident);
    assert!(planted.overconfident && !planted.drifting);
    assert!(planted.coverage < 0.8 && planted.nees.mean > 20.515);
}

#[test]
fn drift_and_overconfident_are_independent() {
    // A 3 cm error in 1 m with an inflated 10 cm standard deviation.
    let report = |fraction, obs: &[f64]| {
        consistency(
            ScoringManifest::new(7, 3),
            Some(fraction),
            &[],
            obs,
            &[0.01, 0.04, 0.09],
        )
        .unwrap()
    };
    let high = report(0.03, &[0., 0.01, 0.04, 0.09]);
    assert!(high.drifting && !high.overconfident);
    let low = report(0.01, &[0., 0., 0., 21.]);
    assert!(!low.drifting && low.overconfident);
    assert!(report(0.01, &[0., 13., 13., 1.]).overconfident);
    assert!(!report(0., &[0., 13., 13., 21.]).overconfident);
    log(
        "inflated_drift_only",
        usize::from(high.drifting && !high.overconfident),
    );
}

fn filter() -> QuaternionEkf {
    let noise = SensorNoise {
        gyro: 0.,
        gyro_walk: 0.,
        accel_walk: 0.,
        contact_walk: 0.,
        accel: 4e-6,
        lever: 1e-6,
        ..SensorNoise::KITCHEN
    };
    let prior = Prior {
        gyro_bias: [0.; 3],
        accel_bias: [0.; 3],
        ..Prior::default()
    };
    QuaternionEkf::new(
        Pose::default(),
        Bias::default(),
        [0., 0., -9.81],
        noise,
        prior,
    )
    .unwrap()
}

fn standing(tick: u64) -> (ImuPacket, ProprioPacket) {
    let imu = ImuPacket {
        tick,
        period: Time::new(0.01),
        gyro: [0.; 3],
        specific_force: [0., 0., 9.81],
    };
    let contacts = std::array::from_fn(|i| {
        Some(FootKinematics {
            lever: [
                if i < 2 { 0.2 } else { -0.2 },
                if i % 2 == 0 { 0.15 } else { -0.15 },
                -0.5,
            ],
            velocity_body: [0.; 3],
            covariance_body: None,
        })
    });
    (
        imu,
        ProprioPacket {
            tick,
            contacts,
            wheels: None,
        },
    )
}

#[test]
fn comparator_matches_closed_form_static() {
    let mut filter = filter();
    let before = *filter.covariance().matrix;
    for tick in 1..=150 {
        let (imu, packet) = standing(tick);
        filter.propagate(&imu).unwrap();
        let z = filter.update(&packet).unwrap();
        assert_eq!(z.dimension, if tick == 1 { 0 } else { 12 });
        assert_eq!(z.residual, [0.; 12]);
        assert_eq!(filter.pose(), Pose::default());
        assert_eq!(filter.covariance().dimension, 27);
    }
    let after = filter.covariance().matrix;
    let shrink = (after[0][0] / before[0][0]).max(after[1][1] / before[1][1]);
    log("horizontal_ratio", shrink);
    log("yaw_variance_change", (after[2][2] - before[2][2]).abs());
    assert!(shrink > 0. && shrink < 0.1);
    assert!((after[2][2] - before[2][2]).abs() < 1e-12);
}

#[test]
fn paired_stream_count_bias_and_stationary_gauge() {
    let packets = (1..=35).map(standing).collect::<Vec<_>>();
    let bias = Bias {
        gyro: [0.; 3],
        accel: [0.2, 0., 0.],
    };
    let truth = vec![
        TruthSample {
            pose: Pose::default(),
            planted_bias: Some(bias)
        };
        36
    ];
    let m = ScoringManifest::new(22, 35);
    let report = paired_report(m, &packets, &truth, &mut filter(), &mut filter()).unwrap();
    assert_eq!(report.candidate, report.quaternion);
    let q = report.quaternion;
    assert_eq!((q.packets, q.manifest), (35, m.digest()));
    assert_eq!(q.motion.drift_fraction, None);
    assert_eq!(q.consistency.nis.unwrap().dof, 34 * 12);
    assert_eq!(q.consistency.coverage, 1.);
    assert_eq!(q.consistency.relative_coverage, 1.);
    assert_eq!(q.terminal_bias_error.unwrap().accel, [-0.2, 0., 0.]);
    log("paired_packets", report.candidate.packets);
    assert!(score_stream(m, &packets, &truth[1..], &mut filter()).is_err());
}

#[test]
fn marginalization_slip_and_bad_packet_retry() {
    let mut filter = filter();
    let (imu, row) = standing(1);
    assert_eq!(filter.update(&row), Err(EstimateError::PacketOrder));
    filter.propagate(&imu).unwrap();
    assert_eq!(filter.propagate(&imu), Err(EstimateError::PacketOrder));
    let mut invalid = row;
    invalid.contacts[2].as_mut().unwrap().covariance_body = Some([[0.; 3]; 3]);
    let p = *filter.covariance().matrix;
    assert_eq!(
        filter.update(&invalid),
        Err(EstimateError::NonPositiveCovariance)
    );
    assert_eq!(filter.covariance().matrix, &p);
    filter.update(&row).unwrap();
    let (imu, mut row) = standing(2);
    row.contacts[1] = None;
    row.contacts[3].as_mut().unwrap().velocity_body[0] = 1.;
    filter.propagate(&imu).unwrap();
    let z = filter.update(&row).unwrap();
    assert_eq!(z.dimension, 9);
    assert_eq!(z.accepted_nis().unwrap(), Some((0., 6)));
    assert!(z.slipping[3] && filter.contacts()[3].is_some());
    assert!(filter.contacts()[1].is_none());
    assert_eq!(filter.covariance().dimension, 24);
    let (imu, mut row) = standing(3);
    row.contacts = [None; 4];
    row.wheels = Some(WheelOdometry {
        velocity_body: [0.01, 0., 0.],
        covariance_body: [[1e-4, 0., 0.], [0., 1e-4, 0.], [0., 0., 1e-4]],
        slip: Velocity::new(0.),
    });
    filter.propagate(&imu).unwrap();
    let z = filter.update(&row).unwrap();
    assert_eq!(z.dimension, 3);
    assert_eq!(filter.covariance().dimension, 15);
    assert!(filter.pose().velocity[0] > 0.);
    log("accepted_rows", 6);
}

#[test]
fn observable_projection_preserves_gauge_and_conventions() {
    let truth = Pose {
        velocity: [3., 4., 0.],
        ..Pose::default()
    };
    let estimate = Pose {
        attitude: rotation([0., 0., std::f64::consts::FRAC_PI_2]),
        velocity: [-4., 3., 0.],
        position: [1e5, -1e4, 2.],
    };
    let mut matrix = [[0.; MAX_STATE]; MAX_STATE];
    for (i, row) in matrix.iter_mut().take(9).enumerate() {
        row[i] = 1.;
    }
    for convention in [
        ErrorConvention::RightInvariant,
        ErrorConvention::LeftInvariant,
        ErrorConvention::Additive,
    ] {
        let view = CovarianceView {
            convention,
            matrix: &matrix,
            dimension: 9,
            relative_position: [None; 2],
        };
        let free = observable_nees(truth, estimate, view).unwrap();
        assert!(free < 1e-20);
        let perturbed = Pose {
            velocity: [-4., 3., 1.],
            ..estimate
        };
        let measured = observable_nees(truth, perturbed, view).unwrap();
        // Tilt is held fixed by the first two coordinates. An unobserved
        // heading perturbation cannot affect vertical velocity.
        assert!((measured - 1.).abs() < 1e-12);
    }
    log("charts", 3);
}

#[test]
fn heterogeneous_accepted_rows_and_positive_pivots() {
    let mut z = InnovationRecord {
        dimension: 3,
        ..InnovationRecord::default()
    };
    z.residual[..3].copy_from_slice(&[1., 90., 2.]);
    z.downweighted[1] = true;
    z.covariance[0][0] = 2.;
    z.covariance[0][2] = 1.;
    z.covariance[2][0] = 1.;
    z.covariance[2][2] = 2.;
    let (nis, m) = z.accepted_nis().unwrap().unwrap();
    assert_eq!(m, 2);
    assert!((nis - 2.).abs() < 1e-12);
    z.covariance[0][2] = 3.;
    assert_eq!(z.accepted_nis(), Err(EstimateError::NonPositiveCovariance));
    // Scale and row order cannot decide whether an asymmetric covariance
    // passes. Exercise the actual selected principal submatrix in both orders.
    for (a, b) in [(0, 2), (2, 0)] {
        z.covariance[a][a] = 1e14;
        z.covariance[b][b] = 1e-14;
        z.residual[a] = 1e7;
        z.residual[b] = 1e-7;
        z.covariance[a][b] = 25.;
        z.covariance[b][a] = 0.;
        assert_eq!(z.accepted_nis(), Err(EstimateError::NonPositiveCovariance));
        z.covariance[a][b] = 0.25;
        z.covariance[b][a] = 0.25;
        let (scaled, rows) = z.accepted_nis().unwrap().unwrap();
        assert_eq!(rows, 2);
        assert!((scaled - 1.6).abs() < 1e-12);
        for invalid in [0., -1., f64::NAN, f64::INFINITY] {
            z.covariance[b][b] = invalid;
            assert_eq!(z.accepted_nis(), Err(EstimateError::NonPositiveCovariance));
        }
    }
    let c = consistency(
        ScoringManifest::new(1, 2),
        None,
        &[(nis, m), (3., 3)],
        &[1.; 3],
        &[1.; 2],
    )
    .unwrap();
    assert_eq!(c.nis.unwrap().dof, 5);
    assert_eq!(c.nis.unwrap().mean, 2.5);
    log("mixed_dof", c.nis.unwrap().dof);
}
