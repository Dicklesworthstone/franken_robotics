//! BD-114. The calibration stream is synthetic. Predictions have access
//! only to timestamped IMU and proprioception packets.

use frob_control::estimate::*;
use frob_core::qty::Time;

macro_rules! metric {
    ($($arg:tt)*) => {{
        use std::io::Write;
        writeln!(std::io::stdout().lock(), $($arg)*).unwrap();
    }};
}

#[path = "inekf/fixture.rs"]
mod fixture;
#[path = "inekf/laws.rs"]
mod laws;

// The compendium oracle uses only std plus its own exact rationals.
// Include it for this test only, without linking a production package
// above the control layer or duplicating the oracle's implementation.
#[path = "../../frob-conformance/src/compendium/rat.rs"]
pub mod rat;
pub mod compendium {
    pub use crate::rat;
}
#[path = "../../frob-conformance/src/compendium/d7.rs"]
pub mod d7;

use fixture::*;

const SOURCE_PATH: &str = "fixtures/reflex/synthetic_trot.json";

fn imu(tick: u64, dt: f64, omega: Vector, force: Vector) -> ImuPacket {
    ImuPacket {
        tick,
        period: Time::new(dt),
        gyro: omega,
        specific_force: force,
    }
}

fn flight(tick: u64) -> ProprioPacket {
    ProprioPacket {
        tick,
        contacts: [None; FEET],
        wheels: None,
    }
}

fn rest(lever: Vector) -> Option<FootKinematics> {
    Some(FootKinematics {
        lever,
        velocity_body: [0.; 3],
        covariance_body: None,
    })
}

fn frame(model: &FilterManifest) -> InvariantEkf {
    InvariantEkf::new(model.clone(), Pose::default()).unwrap()
}

#[test]
fn propagation_constant_specific_force() {
    let mut filter = frame(&Trot::load().model);
    let a = [1.5, -0.3, 0.75];
    for tick in 1..=200 {
        let dt = 0.005;
        let t = dt * tick as f64;
        let input = imu(tick, dt, [0.; 3], add(a, [0., 0., G]));
        filter.propagate(&input).unwrap();
        let record = filter.update(&flight(tick)).unwrap();
        assert_eq!(record.dimension, 0);
        let pose = filter.pose();
        assert!(
            norm(sub(pose.position, scale(a, 0.5 * t * t))) < 1e-12,
            "tick={tick}"
        );
        assert!(norm(sub(pose.velocity, scale(a, t))) < 1e-12, "tick={tick}");
    }
}

#[test]
fn at_rest_tilt_and_imu_lever() {
    let config = Trot::load();
    let mut feet = flight(0);
    feet.contacts[2] = rest([-0.2, 0.1, -0.5]);
    let tilt = rot([0., -0.23, 0.]).compose(rot([0.12, 0., 0.])).unwrap();
    let force = apply(tilt.inverse(), [0., 0., G]);
    let mut filter = InvariantEkf::at_rest(config.model.clone(), force, &feet).unwrap();
    assert!(
        pose_error(
            filter.pose(),
            Pose {
                attitude: tilt,
                ..Pose::default()
            }
        ) < 1e-14
    );
    assert_eq!(filter.covariance().dimension, 18);
    let point = apply(tilt, feet.contacts[2].unwrap().lever);
    assert!(norm(sub(filter.contacts()[2].unwrap(), point)) < 1e-14);
    assert!(InvariantEkf::at_rest(config.model.clone(), [0.; 3], &feet).is_err());
    let (sensor, omega, base) = config.kinematics(0.731);
    let moving = InvariantEkf::new(config.model, sensor).unwrap();
    assert!(pose_error(moving.base_pose(omega).unwrap(), base) < 1e-14);
    assert!(pose_error(sensor, base) > 0.01);
    let before = filter.pose();
    let input = imu(1, 0.005, [0.; 3], force);
    filter.propagate(&input).unwrap();
    assert_eq!(filter.update(&feet), Err(EstimateError::PacketOrder));
    feet.tick = 1;
    filter.update(&feet).unwrap();
    assert!(pose_error(filter.pose(), before) < 1e-14);
}

// Invert independently with pivoted Gauss-Jordan elimination. The oracle
// builds the joint *information* matrix for state + two new landmarks,
// rather than copying rows from a propagated covariance.
fn inverse(m: &Covariance, n: usize) -> Covariance {
    let mut a = *m;
    let mut inv = [[0.; MAX_STATE]; MAX_STATE];
    for (i, row) in inv.iter_mut().enumerate().take(n) {
        row[i] = 1.;
    }
    for j in 0..n {
        let k = (j..n)
            .max_by(|&u, &v| a[u][j].abs().total_cmp(&a[v][j].abs()))
            .unwrap();
        a.swap(j, k);
        inv.swap(j, k);
        let pivot = a[j][j];
        assert!(pivot.abs() > 1e-16, "column={j}");
        for i in 0..n {
            a[j][i] /= pivot;
            inv[j][i] /= pivot;
        }
        for i in 0..n {
            if i == j {
                continue;
            }
            let c = a[i][j];
            for k in 0..n {
                a[i][k] -= c * a[j][k];
                inv[i][k] -= c * inv[j][k];
            }
        }
    }
    inv
}

#[test]
fn contact_augment_matches_batch() {
    let mut model = Trot::load().model;
    model.prior = Prior::default();
    let initial = Pose {
        attitude: rot([0.15, 0.1, -0.03]),
        position: [0.4, -0.1, 0.8],
        ..Pose::default()
    };
    let mut filter = InvariantEkf::new(model, initial).unwrap();
    let next = imu(
        1,
        0.005,
        [0.; 3],
        apply(initial.attitude.inverse(), [0., 0., G]),
    );
    filter.propagate(&next).unwrap();
    let prior = inverse(filter.covariance().matrix, 15);
    let mut joint = [[0.; MAX_STATE]; MAX_STATE];
    let slot = |i: usize| if i < 9 { i } else { i + 6 };
    for i in 0..15 {
        for j in 0..15 {
            joint[slot(i)][slot(j)] = prior[i][j];
        }
    }
    let mut packet = flight(1);
    for (rank, id) in [0, 3].into_iter().enumerate() {
        let vector = [0.24 - 0.45 * rank as f64, 0.16, -0.5];
        let sigma = [0.003, 0.005, 0.008];
        let covariance_body = std::array::from_fn(|i| {
            std::array::from_fn(|j| if i == j { sigma[i] * sigma[i] } else { 0. })
        });
        packet.contacts[id] = Some(FootKinematics {
            lever: vector,
            velocity_body: [0.; 3],
            covariance_body: Some(covariance_body),
        });
        for k in 0..3 {
            let mut axis = [0.; 3];
            axis[k] = 1. / sigma[k];
            let w = apply(initial.attitude, axis);
            let mut row = [0.; MAX_STATE];
            row[6..9].copy_from_slice(&scale(w, -1.));
            row[9 + 3 * rank..12 + 3 * rank].copy_from_slice(&w);
            for i in 0..21 {
                for j in 0..21 {
                    joint[i][j] += row[i] * row[j];
                }
            }
        }
    }
    let expected = inverse(&joint, 21);
    let record = filter.update(&packet).unwrap();
    assert_eq!(record.dimension, 0);
    assert_eq!(filter.covariance().dimension, 21);
    for (i, (actual, target)) in filter
        .covariance()
        .matrix
        .iter()
        .zip(expected)
        .enumerate()
        .take(21)
    {
        for (j, (&a, b)) in actual.iter().zip(target).enumerate().take(21) {
            assert!((a - b).abs() < 1e-9, "batch ({i},{j}) {a} != {b}");
        }
    }
    for id in [0, 3] {
        let point = add(
            initial.position,
            apply(initial.attitude, packet.contacts[id].unwrap().lever),
        );
        assert!(norm(sub(point, filter.contacts()[id].unwrap())) < 1e-9);
    }
}

#[test]
fn liftoff_is_marginalization() {
    let mut model = Trot::load().model;
    model.prior = Prior::default();
    let mut feet = flight(0);
    feet.contacts = [
        rest([0.1, 0.2, -0.7]),
        None,
        rest([-0.2, 0.2, -0.7]),
        rest([0.1, -0.2, -0.7]),
    ];
    let mut filter = InvariantEkf::at_rest(model, [0., 0., G], &feet).unwrap();
    filter
        .propagate(&imu(1, 0.01, [0.; 3], [0., 0., G]))
        .unwrap();
    let prior = *filter.covariance().matrix;
    let pose = filter.pose();
    let record = filter.update(&flight(1)).unwrap();
    assert_eq!(record.dimension, 0);
    assert_eq!(filter.covariance().dimension, 15);
    assert_eq!(filter.pose(), pose);
    assert_eq!(filter.contacts(), [None; 4]);
    let keep = [0, 1, 2, 3, 4, 5, 6, 7, 8, 18, 19, 20, 21, 22, 23];
    for (i, &u) in keep.iter().enumerate() {
        for (j, &v) in keep.iter().enumerate() {
            assert_eq!(filter.covariance().matrix[i][j], prior[u][v]);
        }
    }
}

#[test]
fn joseph_update_keeps_symmetry_and_psd() {
    let config = Trot::load();
    let run = config.generate(7, Variant::Nominal);
    let mut filter = run.invariant();
    for (imu, packet) in run.packets.iter().take(500) {
        filter.propagate(imu).unwrap();
        let record = filter.update(packet).unwrap();
        let view = filter.covariance();
        assert_eq!(record.dimension, if imu.tick % 50 == 1 { 0 } else { 6 });
        let mut l = [[0.; MAX_STATE]; MAX_STATE];
        for i in 0..view.dimension {
            for j in 0..=i {
                assert_eq!(view.matrix[i][j], view.matrix[j][i]);
                let dot: f64 = l[i][..j].iter().zip(l[j]).map(|(x, y)| x * y).sum();
                let v = view.matrix[i][j] - dot;
                if i == j {
                    assert!(v > 0., "tick={} pivot={i} value={v}", imu.tick);
                    l[i][j] = v.sqrt();
                } else {
                    l[i][j] = v / l[j][j];
                }
            }
        }
    }
}

#[test]
fn slipping_contact_downweighted_not_dropped() {
    let config = Trot::load();
    let mut run = config.generate(config.bias_seed, Variant::Slip);
    let mut filter = run.invariant();
    let mut events = 0;
    for (imu, packet) in &run.packets {
        filter.propagate(imu).unwrap();
        let innovation = filter.update(packet).unwrap();
        let slipping = (56..=100).contains(&imu.tick);
        let records: Vec<_> = filter.contact_events(&innovation).collect();
        assert_eq!(records.len(), usize::from(slipping), "tick={}", imu.tick);
        if slipping {
            let event = records[0];
            assert_eq!(event.kind(), "contact-downweighted");
            assert_eq!(event.foot, 1);
            assert!(event.speed.value() > event.threshold.value());
            assert_eq!(event.threshold.value(), run.model.noise.slip_mps);
            assert_eq!(innovation.dimension, 6);
            assert!(filter.contacts()[1].is_some());
            assert_eq!(innovation.accepted_nis().unwrap().unwrap().1, 3);
            events += 1;
        }
    }
    assert_eq!(events, 45);
    let adjusted = run.score();
    run.model.noise.slip_factor = 1.;
    let trusted = run.score();
    let a = adjusted.motion.drift_fraction.unwrap();
    let b = trusted.motion.drift_fraction.unwrap();
    metric!(
        "INEKF slip {} {} {events} {a:.17e} {b:.17e}",
        run.seed,
        run.packets.len()
    );
    assert!(a < 0.02 && b > 0.02, "slip {a} trusted {b}");
}

#[test]
fn wheel_odometry_circle() {
    let run = wheel_run(&Trot::load().model, false);
    let result = run.paired();
    let score = result.candidate;
    assert_eq!(score.slip_events, [0; FEET]);
    assert_eq!(score.consistency.nis.unwrap().dof, 3 * run.packets.len());
    assert!((score.motion.distance.value() - 4. * std::f64::consts::PI).abs() < 1e-5);
    let drift = score.motion.drift_fraction.unwrap();
    metric!(
        "INEKF wheel {} {} {drift:.17e} {:.17e}",
        run.seed,
        run.packets.len(),
        result.quaternion.motion.drift_fraction.unwrap()
    );
    assert!(drift < 0.02);
}

#[test]
fn wheel_slip_downweighted() {
    let run = wheel_run(&Trot::load().model, true);
    let result = run.score();
    assert_eq!(result.slip_events, [50, 0, 0, 0]);
    assert_eq!(
        result.consistency.nis.unwrap().count,
        run.packets.len() - 50
    );
    assert!(result.motion.drift_fraction.unwrap() < 0.02);
}

#[test]
fn planted_bias_sets_overconfident() {
    let config = Trot::load();
    let seed = config.bias_seed;
    let clean = config.generate(seed, Variant::Frozen).score();
    let bias = config.generate(seed, Variant::Bias).score();
    metric!(
        "INEKF bias {seed} {} {} {} {:.17e} {:.17e} {:.17e} {:.17e}",
        config.ticks,
        u8::from(clean.consistency.overconfident),
        u8::from(bias.consistency.overconfident),
        clean.consistency.coverage,
        bias.consistency.coverage,
        clean.consistency.nees.mean,
        bias.consistency.nees.mean
    );
    assert_eq!(clean.terminal_bias_error, Some(Bias::default()));
    assert_eq!(bias.terminal_bias_error.unwrap().accel, [-0.2, 0., 0.]);
    assert!(!clean.consistency.overconfident, "{clean:?}");
    assert!(bias.consistency.overconfident, "{bias:?}");
}

#[test]
fn flat_trot_consistency_and_drift() {
    let config = Trot::load();
    let [first, last] = config.seeds;
    assert_eq!((first, last, config.ticks), (1, 50, 4000));
    assert_eq!(config.speed * config.ticks as f64 * config.dt, 10.);
    let mut count = 0;
    let mut endpoint = Vec::new();
    for seed in first..=last {
        let run = config.generate(seed, Variant::Nominal);
        let result = run.paired();
        let score = result.candidate;
        let nis = score.consistency.nis.unwrap();
        let drift = score.motion.aligned_drift.value();
        let fraction = score.motion.drift_fraction.unwrap();
        let q = result.quaternion.consistency;
        metric!(
            "INEKF coverage {seed} {} {:.17e} {:.17e} {} {} {:.17e} {:.17e} {} {} {:.17e}",
            config.ticks,
            score.consistency.coverage,
            score.consistency.relative_coverage,
            u8::from(score.consistency.overconfident),
            u8::from(score.consistency.drifting),
            q.coverage,
            q.relative_coverage,
            u8::from(q.overconfident),
            u8::from(q.drifting),
            q.nees.mean
        );
        metric!(
            "INEKF trot {seed} {} {} {} {:.17e} {:.17e} {:.17e} {:.17e} {:.17e} {} {:.17e} {:.17e} {:.17e} {}",
            config.ticks,
            run.model.digest().unwrap(),
            score.manifest,
            nis.mean,
            nis.lower,
            nis.upper,
            drift,
            fraction,
            u8::from(nis.inside()),
            score.consistency.nees.mean,
            result.quaternion.motion.aligned_drift.value(),
            result.quaternion.consistency.nis.unwrap().mean,
            nis.dof
        );
        assert_eq!(score.manifest, result.quaternion.manifest);
        assert_eq!(score.packets, 4000);
        assert_eq!(nis.dof, 6 * (4000 - 80));
        assert_eq!(score.slip_events, [0; FEET]);
        assert!(
            fraction < 0.02 && drift < 0.2,
            "{SOURCE_PATH} seed={seed} tick={} drift={drift} fraction={fraction}",
            config.ticks
        );
        endpoint.push(score.consistency.nees.mean);
        count += usize::from(nis.inside());
        assert!(
            seed as usize - count <= 7,
            "{SOURCE_PATH} seed={seed} tick={} eighth NIS miss",
            config.ticks
        );
    }
    let nees = ChiSquare::independent_nees(&endpoint, 0.95).unwrap();
    metric!(
        "INEKF calibration {count} {} {:.17e} {:.17e} {:.17e}",
        endpoint.len(),
        nees.mean,
        nees.lower,
        nees.upper
    );
    assert!(count >= 43 && endpoint.len() == 50);
    assert!(nees.inside(), "{SOURCE_PATH} endpoint NEES {nees:?}");
}

#[test]
fn manifest_hash_covers_every_field() {
    let original = Trot::load().model;
    let baseline = original.digest().unwrap();
    let json = original.canonical_json().unwrap();
    let text = std::str::from_utf8(json.as_bytes()).unwrap();
    assert!(text.contains("right-invariant") && text.contains("imperfect-invariant"));
    let mut count = 0;
    let mut vary = |f: fn(&mut FilterManifest)| {
        let mut changed = original.clone();
        f(&mut changed);
        assert_ne!(changed.digest().unwrap(), baseline);
        count += 1;
    };
    vary(|m| m.sensors = SensorModel::Wheels);
    vary(|m| m.sensors = SensorModel::Feet { capacity: 2 });
    vary(|m| m.convention = ErrorConvention::LeftInvariant);
    vary(|m| m.sensor_card.push_str("-different"));
    vary(|m| m.gravity[2] -= 0.001);
    vary(|m| m.imu_lever[2] += 0.001);
    vary(|m| m.initial_bias.gyro[1] += 0.001);
    vary(|m| m.initial_bias.accel[2] += 0.001);
    vary(|m| m.prior.rotation[1] += 0.001);
    vary(|m| m.prior.velocity[1] += 0.001);
    vary(|m| m.prior.position[2] += 0.001);
    vary(|m| m.prior.gyro_bias[2] += 0.001);
    vary(|m| m.prior.accel_bias[2] += 0.001);
    vary(|m| m.noise.gyro += 0.001);
    vary(|m| m.noise.accel += 0.001);
    vary(|m| m.noise.gyro_walk += 0.001);
    vary(|m| m.noise.accel_walk += 0.001);
    vary(|m| m.noise.lever += 0.001);
    vary(|m| m.noise.contact_walk += 0.001);
    vary(|m| m.noise.slip_mps += 0.001);
    vary(|m| m.noise.slip_factor += 1.);
    assert_eq!(count, 21);
    let mut invalid = original.clone();
    invalid.sensors = SensorModel::Feet { capacity: 5 };
    assert!(invalid.digest().is_err());
    let mut invalid = original.clone();
    invalid.imu_lever[0] = f64::INFINITY;
    assert!(InvariantEkf::new(invalid, Pose::default()).is_err());
    let mut invalid = original;
    invalid.convention = ErrorConvention::Additive;
    assert!(invalid.digest().is_err());
}
