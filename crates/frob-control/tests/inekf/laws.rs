//! Independent checks of the error chart and gauge. No extra observation
//! or absolute landmark is made available to the tested filters.

use super::*;
use frob_lie::So3;
use std::sync::OnceLock;

const DT: f64 = 0.05;
const FIXED: [Vector; 2] = [[0.3, 0.15, 0.], [-0.16, -0.14, 0.]];

fn relabel(packet: ProprioPacket, order: [usize; FEET]) -> ProprioPacket {
    ProprioPacket {
        contacts: order.map(|i| packet.contacts[i]),
        ..packet
    }
}

fn anchors(pose: Pose, tick: u64, rate: Vector, seed: u64, sd: f64) -> ProprioPacket {
    let mut packet = flight(tick);
    let inv = pose.attitude.inverse();
    for (i, point) in FIXED.into_iter().enumerate() {
        let body = apply(inv, sub(point, pose.position));
        let measured = add(body, normal(seed, tick, 43 + i as u64, sd));
        packet.contacts[i] = Some(FootKinematics {
            lever: measured,
            velocity_body: sub(apply(inv, scale(pose.velocity, -1.)), cross(rate, body)),
            covariance_body: None,
        });
    }
    packet
}

fn excited(seed: u64, model: &FilterManifest) -> (GaugeReport, GaugeReport) {
    let mut pose = Pose {
        position: [0., 0., 0.58],
        ..Pose::default()
    };
    let mut invariant = InvariantEkf::new(model.clone(), pose).unwrap();
    let mut comparator = QuaternionEkf::new(
        pose,
        model.initial_bias,
        model.gravity,
        model.noise,
        model.prior,
    )
    .unwrap();
    let first = imu(1, DT, [0.; 3], [0., 0., G]);
    let prior = anchors(pose, 1, [0.; 3], seed, 0.);
    for observer in [&mut invariant as &mut dyn Estimator, &mut comparator] {
        observer.propagate(&first).unwrap();
        assert_eq!(observer.update(&prior).unwrap().dimension, 0);
    }
    let mut right = Observability::default();
    let mut additive = Observability::default();
    for k in 1..=24 {
        let rate = normal(seed, k, 40, 1.5);
        let accel = normal(seed, k, 42, 1.4);
        let specific = apply(pose.attitude.inverse(), sub(accel, model.gravity));
        let input = imu(k + 1, DT, rate, specific);
        pose.position = add(
            pose.position,
            add(scale(pose.velocity, DT), scale(accel, 0.5 * DT * DT)),
        );
        pose.velocity = add(pose.velocity, scale(accel, DT));
        pose.attitude = pose.attitude.compose(rot(scale(rate, DT))).unwrap();
        let packet = anchors(pose, k + 1, rate, seed, 0.005);
        let h = invariant.step_traced(&input, &packet).unwrap();
        let a = comparator.step_traced(&input, &packet).unwrap();
        right.push(&h).unwrap();
        additive.push(&a).unwrap();
    }
    (right.report().unwrap(), additive.report().unwrap())
}

fn population() -> &'static [(GaugeReport, GaugeReport)] {
    static REPORTS: OnceLock<Vec<(GaugeReport, GaugeReport)>> = OnceLock::new();
    REPORTS.get_or_init(|| {
        let mut model = Trot::load().model;
        model.prior = Prior::default();
        (1..=1000).map(|seed| excited(seed, &model)).collect()
    })
}

#[test]
fn unobservable_subspace_dim4() {
    let reports = population();
    assert_eq!(reports.len(), 1000);
    for (i, (g, c)) in reports.iter().enumerate() {
        let seed = i + 1;
        let v = &g.singular_values;
        assert_eq!(v.len(), 21);
        assert_eq!(g.rows, 24 * 6);
        metric!(
            "INEKF rank {seed} 25 {} {} {:.17e} {:.17e} {:.17e} {:.17e} {:.17e} {:.17e} {:.17e} {:.17e}",
            g.nullity,
            c.nullity,
            v[0],
            v[1],
            v[2],
            v[3],
            v[4],
            v[20],
            c.singular_values[3],
            c.singular_values[20]
        );
        assert!(g.resolves(4), "{SOURCE_PATH} seed={seed} tick=25 {g:?}");
        assert!(v[3] < 1e-10 * v[20] && v[4] > 1e-6 * v[20]);
    }
}

#[test]
fn comparator_gains_spurious_yaw() {
    for (i, (_, c)) in population().iter().enumerate() {
        assert!(c.resolves(3), "{SOURCE_PATH} seed={} tick=25 {c:?}", i + 1);
        assert!(c.gauge_max[1..].iter().all(|&x| x < 1e-12));
    }
}

#[test]
fn null_vectors_are_yaw_and_translation() {
    for (g, _) in population() {
        assert!(g.gauge_max.iter().all(|&x| x < 1e-12), "{g:?}");
    }
    // A yaw component in a position row must register immediately.
    let mut bad = Linearization {
        dimension: 18,
        rows: 3,
        observation: [[0.; MAX_STATE]; MAX_OBS],
        transition: [[0.; MAX_STATE]; MAX_STATE],
    };
    bad.observation[0][2] = 0.25;
    let mut audit = Observability::default();
    for _ in 0..6 {
        audit.push(&bad).unwrap();
    }
    let report = audit.report().unwrap();
    assert_eq!(report.gauge_max[0], 0.25);
    assert!(!report.resolves(4));
}

fn gauge(pose: Pose, yaw: So3, displacement: Vector) -> Pose {
    Pose {
        attitude: yaw.compose(pose.attitude).unwrap(),
        velocity: apply(yaw, pose.velocity),
        position: add(apply(yaw, pose.position), displacement),
    }
}

#[test]
fn gauge_perturbation_invariance() {
    let run = Trot::load().generate(31, Variant::Nominal);
    let original = run.packets[..200].to_vec();
    let yaw = rot([0., 0., 1.369]);
    let shift = [1.25, -0.875, 1.9];
    let mut a = run.invariant();
    let mut b = InvariantEkf::new(run.model.clone(), gauge(run.initial, yaw, shift)).unwrap();
    let mut peak = 0_f64;
    for (imu, packet) in &run.packets[..200] {
        a.propagate(imu).unwrap();
        b.propagate(imu).unwrap();
        assert_eq!(
            a.update(packet).unwrap().slipping,
            b.update(packet).unwrap().slipping
        );
        peak = peak.max(pose_error(gauge(a.pose(), yaw, shift), b.pose()));
        for (x, y) in a.contacts().into_iter().zip(b.contacts()) {
            if let Some(x) = x {
                peak = peak.max(norm(sub(add(apply(yaw, x), shift), y.unwrap())));
            } else {
                assert_eq!(y, None);
            }
        }
        assert!(peak < 1e-12, "seed=31 tick={} gauge {peak}", imu.tick);
    }
    assert_eq!(&original[..], &run.packets[..200]);
    metric!("INEKF gauge 31 200 {peak:.17e}");
}

fn polar([x, y, z]: Vector) -> Vector {
    [x, -y, z]
}
fn axial(v: Vector) -> Vector {
    scale(polar(v), -1.)
}
fn mirror(pose: Pose) -> Pose {
    Pose {
        attitude: rot(axial(vec(pose.attitude.log().angular))),
        velocity: polar(pose.velocity),
        position: polar(pose.position),
    }
}
fn mirrored(packet: ProprioPacket) -> ProprioPacket {
    let mut r = packet;
    for foot in r.contacts.iter_mut().flatten() {
        foot.lever = polar(foot.lever);
        foot.velocity_body = polar(foot.velocity_body);
        assert!(foot.covariance_body.is_none());
    }
    r
}

#[test]
fn simultaneous_contacts_are_equivariant_with_axial_gyro() {
    let run = Trot::load().generate(23, Variant::Nominal);
    let order = [3, 2, 1, 0];
    // Coordinate algebra only. No inference of a task symmetry is made.
    let mut reflected = run.model.clone();
    reflected.imu_lever = polar(reflected.imu_lever);
    let mirror_initial = mirror(run.initial);
    let mut normal = run.invariant();
    let mut sorted = run.invariant();
    let mut permuted = run.invariant();
    let mut opposite = InvariantEkf::new(reflected.clone(), mirror_initial).unwrap();
    let mut both = opposite.clone();
    let mut wrong = opposite.clone();
    let mut worst = 0_f64;
    let mut wrong_peak = 0_f64;
    for &(input, packet) in &run.packets[..400] {
        let mirrored_input = ImuPacket {
            gyro: axial(input.gyro),
            specific_force: polar(input.specific_force),
            ..input
        };
        let m = mirrored(packet);
        let swap = relabel(packet, order);
        normal.propagate(&input).unwrap();
        let record = normal.update(&packet).unwrap();
        sorted.propagate(&input).unwrap();
        // Receiving the same identities in reverse order, then sorting by
        // identity before the solve, must be exactly reproducible.
        assert_eq!(sorted.update(&relabel(swap, order)).unwrap(), record);
        assert_eq!(normal.pose(), sorted.pose());
        assert_eq!(normal.covariance().matrix, sorted.covariance().matrix);
        let expected = normal.pose();
        for (observer, sensor, packet, reflected, swapped) in [
            (&mut permuted, input, swap, false, true),
            (&mut opposite, mirrored_input, m, true, false),
            (&mut both, mirrored_input, relabel(m, order), true, true),
        ] {
            observer.propagate(&sensor).unwrap();
            let report = observer.update(&packet).unwrap();
            let map = if swapped { order } else { [0, 1, 2, 3] };
            assert_eq!(report.slipping, map.map(|i| record.slipping[i]));
            let expected = if reflected {
                mirror(expected)
            } else {
                expected
            };
            worst = worst.max(pose_error(expected, observer.pose()));
            for (j, i) in map.into_iter().enumerate() {
                let point = normal.contacts()[i].map(|x| if reflected { polar(x) } else { x });
                if let Some(x) = point {
                    worst = worst.max(norm(sub(x, observer.contacts()[j].unwrap())));
                } else {
                    assert!(observer.contacts()[j].is_none());
                }
            }
            assert!(worst < 1e-10, "seed=23 tick={} error={worst}", input.tick);
        }
        wrong
            .propagate(&ImuPacket {
                gyro: polar(input.gyro),
                ..mirrored_input
            })
            .unwrap();
        wrong.update(&m).unwrap();
        wrong_peak = wrong_peak.max(pose_error(mirror(expected), wrong.pose()));
    }
    metric!("INEKF symmetry 23 400 {worst:.17e} {wrong_peak:.17e}");
    assert!(wrong_peak > 0.01);
}

// Differentiate the nonlinear error, without using any dynamics or
// Jacobian builder in the observer. In particular the angular velocity
// of the *relative* frame affects every moving column.
fn nonlinear(
    pose: Pose,
    feet: &[Vector],
    rate: Vector,
    force: Vector,
    column: usize,
    epsilon: f64,
) -> ([f64; MAX_STATE], [f64; MAX_OBS]) {
    let n = 15 + 3 * feet.len();
    let delta = |i: usize| std::array::from_fn(|j| if column == i + j { epsilon } else { 0. });
    let s = rot(delta(0));
    let estimate = s.compose(pose.attitude).unwrap();
    let omega = sub(
        apply(estimate, sub(rate, delta(n - 6))),
        apply(s, apply(pose.attitude, rate)),
    );
    let velocity = apply(s, pose.velocity);
    let position = apply(s, pose.position);
    let g = [0., 0., -G];
    let accel = add(apply(pose.attitude, force), g);
    let a_hat = add(apply(estimate, sub(force, delta(n - 3))), g);
    let dv = sub(sub(a_hat, cross(omega, velocity)), apply(s, accel));
    let dp = sub(
        sub(add(velocity, delta(3)), cross(omega, position)),
        velocity,
    );
    let mut derivative = [0.; MAX_STATE];
    let mut residual = [0.; MAX_OBS];
    derivative[..3].copy_from_slice(&omega);
    derivative[3..6].copy_from_slice(&dv);
    derivative[6..9].copy_from_slice(&dp);
    for (i, &point) in feet.iter().enumerate() {
        let rotated = apply(s, point);
        let derivative_foot = scale(cross(omega, rotated), -1.);
        derivative[9 + 3 * i..12 + 3 * i].copy_from_slice(&derivative_foot);
        let kinematics = apply(pose.attitude.inverse(), sub(point, pose.position));
        let predicted = sub(add(rotated, delta(9 + 3 * i)), add(position, delta(6)));
        let z = sub(apply(estimate, kinematics), predicted);
        residual[3 * i..3 * i + 3].copy_from_slice(&z);
    }
    (derivative, residual)
}

#[test]
fn linearization_matches_finite_differences() {
    let model = Trot::load().model;
    let mut worst = 0_f64;
    let mut negative = 0_f64;
    for seed in 1..=100 {
        let draw = |channel| normal(seed, 0, channel, 0.45);
        let initial = Pose {
            attitude: rot(draw(0)),
            velocity: draw(1),
            position: draw(2),
        };
        let mut filter = InvariantEkf::new(model.clone(), initial).unwrap();
        let input = imu(1, 0.005, draw(3), draw(4));
        filter.propagate(&input).unwrap();
        let mut packet = flight(1);
        let count = 1 + seed as usize % 4;
        for (i, contact) in packet.contacts[..count].iter_mut().enumerate() {
            *contact = rest(draw(10 + i as u64));
        }
        filter.update(&packet).unwrap();
        let pose = filter.pose();
        let feet: Vec<_> = filter.contacts().into_iter().flatten().collect();
        let a = filter.dynamics();
        let step = imu(2, 0.005, draw(5), draw(6));
        packet.tick = 2;
        let trace = filter.step_traced(&step, &packet).unwrap();
        assert_eq!(trace.dimension, 15 + 3 * count);
        assert_eq!(trace.rows, 3 * count);
        for column in 0..trace.dimension {
            let eps = 1e-5;
            let eval = |e| nonlinear(pose, &feet, step.gyro, step.specific_force, column, e);
            let (ap, zp) = eval(eps);
            let (am, zm) = eval(-eps);
            let relative = |x: f64, y: f64| (x - y).abs() / x.abs().max(y.abs()).max(1.);
            for row in 0..trace.dimension {
                let observed = (ap[row] - am[row]) / (2. * eps);
                worst = worst.max(relative(observed, a[row][column]));
                if (3..6).contains(&row) && column < 3 {
                    negative = negative.max((observed + a[row][column]).abs());
                }
                assert!(
                    worst < 1e-6,
                    "seed={seed} A[{row},{column}] {observed} != {}",
                    a[row][column]
                );
            }
            for row in 0..trace.rows {
                let expected = trace.observation[row][column];
                let observed = (zm[row] - zp[row]) / (2. * eps);
                worst = worst.max(relative(observed, expected));
                assert!(
                    worst < 1e-6,
                    "seed={seed} H[{row},{column}] {observed} != {expected}"
                );
            }
        }
    }
    metric!("INEKF deriv 100 {worst:.17e} {negative:.17e}");
    assert!(negative > 19.);
}

#[test]
fn covariance_transport_left_right() {
    let mut worst = 0_f64;
    for seed in 1..=10000 {
        let vector = |channel| normal(seed, 1, channel, 0.4);
        let pose = Pose {
            attitude: rot(vector(0)),
            velocity: vector(1),
            position: vector(2),
        };
        let count = seed as usize % 5;
        let feet = std::array::from_fn(|i| (i < count).then(|| vector(3 + i as u64)));
        let n = 15 + 3 * count;
        // A rank-one covariance makes the direct push-forward independently
        // calculable from R times a tangent and the moment arm x cross Rw.
        // Every trial includes bias cross terms and all active landmarks.
        let mut left = [0.; MAX_STATE];
        let (blocks, tail) = left[..n].as_chunks_mut::<3>();
        assert!(tail.is_empty(), "state must contain complete vector blocks");
        for (i, block) in blocks.iter_mut().enumerate() {
            *block = vector(8 + i as u64);
        }
        let direction = |i: usize| [left[i], left[i + 1], left[i + 2]];
        let w = apply(pose.attitude, direction(0));
        let mut right = left;
        right[..3].copy_from_slice(&w);
        for (i, position) in [pose.velocity, pose.position]
            .into_iter()
            .chain(feet.into_iter().flatten())
            .enumerate()
        {
            let row = 3 + 3 * i;
            right[row..row + 3].copy_from_slice(&add(
                apply(pose.attitude, direction(row)),
                cross(position, w),
            ));
        }
        let outer =
            |v: &[f64; MAX_STATE]| std::array::from_fn(|i| std::array::from_fn(|j| v[i] * v[j]));
        let source: Covariance = outer(&left);
        let expected: Covariance = outer(&right);
        let result = transport_covariance(
            pose,
            feet,
            &source,
            ErrorConvention::LeftInvariant,
            ErrorConvention::RightInvariant,
        )
        .unwrap();
        let roundtrip = transport_covariance(
            pose,
            feet,
            &result,
            ErrorConvention::RightInvariant,
            ErrorConvention::LeftInvariant,
        )
        .unwrap();
        for (x, y) in [(&result, &expected), (&roundtrip, &source)] {
            for (u, v) in x.iter().flatten().zip(y.iter().flatten()) {
                worst = worst.max((u - v).abs());
            }
        }
        assert!(worst < 1e-12, "seed={seed} error={worst}");
    }
    metric!("INEKF transport 10000 {worst:.17e}");
}

#[test]
fn left_and_right_reports_share_one_physical_estimate() {
    let run = Trot::load().generate(11, Variant::Slip);
    let mut m = run.model.clone();
    m.convention = ErrorConvention::LeftInvariant;
    let mut left = InvariantEkf::new(m, run.initial).unwrap();
    let mut right = run.invariant();
    for (input, packet) in &run.packets {
        left.propagate(input).unwrap();
        right.propagate(input).unwrap();
        assert_eq!(left.update(packet).unwrap(), right.update(packet).unwrap());
        assert_eq!(left.pose(), right.pose());
        assert_eq!(left.contacts(), right.contacts());
        let expected = transport_covariance(
            left.pose(),
            left.contacts(),
            left.covariance().matrix,
            ErrorConvention::LeftInvariant,
            ErrorConvention::RightInvariant,
        )
        .unwrap();
        let diff = expected
            .iter()
            .flatten()
            .zip(right.covariance().matrix.iter().flatten())
            .map(|(a, b)| (a - b).abs())
            .fold(0., f64::max);
        assert!(diff < 1e-12);
        let truth = run.truth[input.tick as usize].pose;
        let a = observable_nees(truth, left.pose(), left.covariance()).unwrap();
        let b = observable_nees(truth, right.pose(), right.covariance()).unwrap();
        assert!((a - b).abs() < 1e-9, "tick={} {a} {b}", input.tick);
    }
}

fn departure(seed: u64, injected: f64) -> f64 {
    let config = Trot::load();
    let initial = config.kinematics(0.).0;
    let filter = InvariantEkf::new(config.model, initial).unwrap();
    let packets: Vec<_> = (1..=200)
        .map(|tick| {
            imu(
                tick,
                0.005,
                normal(seed, tick, 37, 1.),
                add(normal(seed, tick, 38, 2.), [0., 0., G]),
            )
        })
        .collect();
    let mut worst = 0_f64;
    for magnitude in [0.01, 0.1, 1.] {
        let initial = [41, 42, 43].map(|channel| {
            let v = normal(seed, 0, channel, 1.);
            scale(v, magnitude / norm(v))
        });
        let bias = Bias {
            gyro: [injected, 0., 0.],
            ..Bias::default()
        };
        let report = filter.probe(&packets, initial, bias).unwrap();
        assert_eq!(report.departure.len(), 200);
        assert!((report.departure.last().unwrap().0.value() - 1.).abs() < 1e-13);
        for &(time, error) in &report.departure {
            assert!(error.is_finite(), "seed={seed} t={time:?}");
            worst = worst.max(error);
        }
    }
    worst
}

#[test]
fn log_linear_exact_without_bias() {
    for seed in 1..=50 {
        let error = departure(seed, 0.);
        metric!("INEKF log {seed} 200 {error:.17e}");
        assert!(error < 1e-9, "seed={seed} tick=200 {error}");
    }
}

#[test]
fn log_linear_departure_reported_with_bias() {
    assert!(Trot::load().model.imperfect_invariant());
    let error = departure(1, 0.01);
    metric!("INEKF gyro 1 200 {error:.17e}");
    assert!(error > 1e-9);
}

// Corrected D.7 identity, N12-47 and BD-114 review #708. With equal
// body rates, right error is fixed. Left error is conjugated by the
// common increment; only its angle is necessarily fixed.
#[test]
fn oracle_cross_check_d7_invariant_error() {
    use rat::{mat3_eye, mat3_mul, r, ri};
    let h = r(1, 10);
    let axis = [ri(0), ri(0), ri(1)];
    let x = mat3_eye();
    let y = d7::cayley_so3(&[r(1, 2), ri(0), ri(0)]);
    let (x1, y1) = d7::so3_attitude_and_estimate_step(&x, &y, &h, &axis, &axis);
    let left = d7::left_invariant_error(&y, &x);
    let next = d7::left_invariant_error(&y1, &x1);
    assert_eq!(next, d7::so3_invariant_error_step(&left, &h, &axis, &axis));
    assert_ne!(next, left);
    assert_eq!(d7::so3_trace(&next), d7::so3_trace(&left));
    assert_eq!(
        d7::right_invariant_error(&x, &y),
        d7::right_invariant_error(&x1, &y1)
    );

    // Same nonzero additive difference from two different attitude pairs.
    // Only the rate mismatch makes their subsequent differences diverge.
    let a = mat3_eye();
    let b = d7::rot_z_pos_90();
    let c = mat3_mul(&d7::rot_z_180(), &b);
    let d = d7::rot_z_180();
    let common = d7::additive_matrix_error(&a, &b);
    assert_eq!(common, d7::additive_matrix_error(&c, &d));
    let additive = |u, v, rate| {
        let (p, q) = d7::so3_attitude_and_estimate_step(u, v, &h, &axis, rate);
        d7::additive_matrix_error(&p, &q)
    };
    let equal = additive(&a, &b, &axis);
    assert_eq!(equal, additive(&c, &d, &axis));
    assert_eq!(equal, mat3_mul(&common, &x1));
    let wrong = [ri(0), ri(0), r(11, 10)];
    assert_ne!(additive(&a, &b, &wrong), additive(&c, &d, &wrong));

    // The rational oracle defines Cayley increments. Convert each once
    // to f64 and feed the equivalent angle/second to the real IMU step.
    let increments: Vec<_> = (0..3)
        .flat_map(|k| {
            [-1_i64, 1].into_iter().map(move |sign| {
                let mut tangent = [ri(0), ri(0), ri(0)];
                tangent[k] = r(sign, 10);
                let matrix = d7::cayley_so3(&tangent).map(|row| row.map(|v| v.to_f64()));
                let mut gyro = [0.; 3];
                gyro[k] = sign as f64 * 20. * 0.05_f64.atan();
                (gyro, matrix)
            })
        })
        .collect();
    let transpose = |m: Square<3>| std::array::from_fn(|i| std::array::from_fn(|j| m[j][i]));
    let matrix = |r: So3| {
        let m = r.matrix();
        std::array::from_fn(|i| std::array::from_fn(|j| m.m[3 * i + j]))
    };
    let mul = d7::mat3_mul_f64;
    let mut max_error = 0_f64;
    let mut rotated = 0;
    let model = Trot::load().model;
    for seed in 1..=100 {
        let initial = rot(normal(seed, 0, 50, 0.4));
        let axis = normal(seed, 0, 51, 1.);
        let error = rot(scale(axis, 0.01 * seed as f64 / norm(axis)));
        let mut filter = InvariantEkf::new(
            model.clone(),
            Pose {
                attitude: error.compose(initial).unwrap(),
                ..Pose::default()
            },
        )
        .unwrap();
        let mut truth = matrix(initial);
        let mut left = mul(&transpose(matrix(filter.pose().attitude)), &truth);
        let start = left;
        let right = matrix(error);
        let mut change = 0_f64;
        for tick in 1..=100 {
            let index = frob_core::testkit::prop::Gen::new(seed, tick).draw_at(52, 0) % 6;
            let (gyro, c) = increments[index as usize];
            truth = mul(&truth, &c);
            left = mul(&mul(&transpose(c), &left), &c);
            filter
                .propagate(&imu(tick, 0.1, gyro, [0., 0., G]))
                .unwrap();
            filter.update(&flight(tick)).unwrap();
            let estimate = matrix(filter.pose().attitude);
            let actual = mul(&transpose(estimate), &truth);
            let actual_right = mul(&estimate, &transpose(truth));
            for i in 0..3 {
                for j in 0..3 {
                    max_error = max_error
                        .max((actual[i][j] - left[i][j]).abs())
                        .max((actual_right[i][j] - right[i][j]).abs());
                    change = change.max((actual[i][j] - start[i][j]).abs());
                }
            }
            assert!(
                max_error < 1e-12,
                "D7 seed={seed} tick={tick} discrepancy={max_error}"
            );
        }
        rotated += usize::from(change > 1e-6);
    }
    metric!("INEKF oracle {rotated} 100 {max_error:.17e}");
    assert_eq!(rotated, 100);
}
