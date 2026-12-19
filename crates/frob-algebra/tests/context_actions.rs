//! Held-out policy replay in two different tensor orders, with same-tick breakers.

use std::io::{self, Write};

use frob_algebra::FiniteGroup;
use frob_algebra::group::context::{
    Anchor, BilateralGenerator, BodyLayout, Breaker, Channel, Constraint, Context, Direction,
    Frame, Joint, LiveContext, Module, Observation, Placement, Subgroup, Support,
};
use frob_core::id::hash_blob;
use frob_core::m1_contracts::{ModelId, SignedPermutation};

fn fixture(reverse: bool) -> (BilateralGenerator, Context) {
    use Channel::{Axial, Polar, Velocity};
    let model = ModelId::from_canonical_bytes(if reverse { b"second" } else { b"first" });
    let generator = BilateralGenerator {
        model: model.clone(),
        joints: SignedPermutation {
            target_index: vec![1, 0],
            signs: vec![-1, -1],
        },
        // Swap x/y. The permutation determinant alone contributes a minus
        // sign for axial quantities even though all three axis signs are +1.
        axes: SignedPermutation {
            target_index: vec![1, 0, 2],
            signs: vec![1, 1, 1],
        },
    };
    let retained = Constraint {
        digest: hash_blob(b"symmetric"),
        retains_mirror: Some(true),
    };
    let context = Context {
        model,
        sensors: vec![
            Velocity(0),
            Velocity(1),
            Polar(0),
            Polar(1),
            Polar(2),
            Axial(0),
            Axial(1),
            Axial(2),
        ],
        actuators: if reverse { vec![1, 0] } else { vec![0, 1] },
        calibration: retained,
        soles: retained,
        payload: retained,
        task: retained,
        terrain: retained,
        contacts: retained,
    };
    (generator, context)
}

#[test]
fn two_layouts_preserve_power_and_commute_with_a_nonconstant_policy() {
    for reverse in [false, true] {
        let (generator, context) = fixture(reverse);
        let adapter = generator.compile(context.clone()).unwrap();
        for i in 1..=32 {
            let x = [f64::from(i), -0.25, 3., 4., 5., 6., 7., 8.];
            let policy = |v: &[f64]| {
                context
                    .actuators
                    .iter()
                    .map(|&j| -2. * v[j] + v[5 + j])
                    .collect::<Vec<_>>()
            };
            let tick = adapter.tick(Some(&context), &x, policy).unwrap();
            assert_eq!(tick.lost_mirror, None);
            assert_eq!(tick.observations, [0.25, -x[0], 4., 3., 5., -7., -6., -8.]);
            assert_eq!(tick.commands, policy(&x));
            let power = |v: &[f64], tau: &[f64]| {
                context
                    .actuators
                    .iter()
                    .zip(tau)
                    .map(|(&j, t)| v[j] * t)
                    .sum::<f64>()
            };
            assert_eq!(
                power(&x, &tick.commands),
                power(&tick.observations, &policy(&tick.observations))
            );
            let back = adapter
                .tick(Some(&context), &tick.observations, |_| {
                    tick.commands.clone()
                })
                .unwrap();
            assert_eq!(back.observations, x);
            assert_eq!(back.commands, policy(&tick.observations));
        }
    }
}

#[test]
fn every_stale_or_unknown_constraint_loses_the_generator_before_inference() {
    let (generator, key) = fixture(false);
    let adapter = generator.compile(key.clone()).unwrap();
    let x = [1., 2., 3., 4., 5., 6., 7., 8.];
    let changed = Constraint {
        digest: hash_blob(b"changed"),
        retains_mirror: Some(true),
    };
    for reason in [
        Breaker::Calibration,
        Breaker::Soles,
        Breaker::Payload,
        Breaker::Terrain,
        Breaker::Task,
        Breaker::Contacts,
        Breaker::SensorOrder,
        Breaker::ActuatorOrder,
        Breaker::Model,
        Breaker::UnknownContext,
    ] {
        let mut live = key.clone();
        match reason {
            Breaker::Calibration => live.calibration = changed,
            Breaker::Soles => live.soles = changed,
            Breaker::Payload => live.payload.retains_mirror = Some(false),
            Breaker::Terrain => live.terrain = changed,
            Breaker::Task => live.task = changed,
            Breaker::Contacts => live.contacts.retains_mirror = None,
            Breaker::SensorOrder => live.sensors.swap(0, 1),
            Breaker::ActuatorOrder => live.actuators.swap(0, 1),
            Breaker::Model => live.model = ModelId::from_canonical_bytes(b"other"),
            Breaker::UnknownContext => {}
            Breaker::Gravity
            | Breaker::Geometry
            | Breaker::JointAxis
            | Breaker::Transmission
            | Breaker::JointLimits
            | Breaker::Stale => panic!("unexpected breaker in bilateral fixture: {reason:?}"),
        }
        let now = (reason != Breaker::UnknownContext).then_some(&live);
        let tick = adapter
            .tick(now, &x, |obs| {
                assert_eq!(obs, x);
                vec![7., 9.]
            })
            .unwrap();
        assert_eq!(tick.commands, [7., 9.]);
        assert_eq!(tick.lost_mirror, Some(reason));
    }
    let mut asymmetric = key;
    asymmetric.payload.retains_mirror = Some(false);
    let rebuilt = generator.compile(asymmetric.clone()).unwrap();
    assert_eq!(rebuilt.breaker(Some(&asymmetric)), Some(Breaker::Payload));
}

#[test]
fn invalid_actions_never_reach_a_policy() {
    let (mut generator, key) = fixture(false);
    let mut partial = key.clone();
    partial.sensors.remove(1);
    assert!(generator.compile(partial).is_err());
    let mut duplicate = key.clone();
    duplicate.actuators = vec![0, 0];
    assert!(generator.compile(duplicate).is_err());
    let adapter = generator.compile(key.clone()).unwrap();
    assert!(
        adapter
            .tick(Some(&key), &[0.; 7], |_| panic!("wrong width"))
            .is_err()
    );
    assert!(adapter.tick(Some(&key), &[0.; 8], |_| vec![0.]).is_err());
    generator.joints.signs[0] = 1;
    assert!(generator.compile(key.clone()).is_err());
    generator.joints.target_index[0] = 0;
    assert!(generator.compile(key).is_err());
}

fn site(at: Anchor, reverse: bool) -> Module {
    Module {
        at,
        card: hash_blob(b"two hinge module; symmetric geometry"),
        joints: (0..2)
            .map(|axis| Joint {
                axis: Direction { axis, sign: 1 },
                limits: [-300_000, 300_000],
                gear: if reverse { -6 } else { 6 },
                motor_direction: if reverse { -1 } else { 1 },
                actuator_card: hash_blob(b"6:1 motor"),
            })
            .collect(),
    }
}

fn mounted(at: Anchor) -> Placement {
    Placement {
        at,
        facing: None,
        card: hash_blob(b"six-axis sensor: 1kHz,phase=0"),
    }
}

fn layout(group: FiniteGroup) -> (BodyLayout, LiveContext) {
    let sites: Vec<_> = match group {
        FiniteGroup::C2 => [-1, 1]
            .map(|y| site(Anchor::Grid([0, y * 80_000, 0]), false))
            .to_vec(),
        FiniteGroup::D2 => [(1, 1), (1, -1), (-1, 1), (-1, -1)]
            .map(|(x, y)| site(Anchor::Grid([x * 320_000, y * 150_000, 0]), y < 0))
            .to_vec(),
        FiniteGroup::Dn(n) => (0..n)
            .map(|index| {
                site(
                    Anchor::Spoke {
                        index,
                        radius_um: 300_000,
                        z_um: 0,
                    },
                    index % 2 == 1,
                )
            })
            .collect(),
    };
    let n = sites.len();
    let model = ModelId::from_canonical_bytes(format!("test chassis {group:?}").as_bytes());
    let mut sensors: Vec<_> = (0..2 * n).map(Channel::Velocity).collect();
    sensors.extend((0..2 * n).map(Channel::Position));
    sensors.extend((0..n).map(Channel::Contact));
    let calibration = sites
        .iter()
        .enumerate()
        .map(|(i, m)| {
            sensors.push(Channel::Reading(i));
            for k in 0..3 {
                sensors.push(Channel::MeasuredPolar(i, k));
                sensors.push(Channel::MeasuredAxial(i, k));
            }
            mounted(m.at)
        })
        .collect();
    let key = LiveContext {
        observation: Observation {
            model: model.clone(),
            sensors,
            actuators: (0..2 * n).rev().collect(),
            calibration: Some(calibration),
            soles: Some(vec![hash_blob(b"dry rubber"); n]),
            payload: Some(vec![]),
            task: Some(vec![]),
        },
        gravity: Some([0, 0, -1]),
        terrain: Some(vec![]),
        contacts: Some(vec![
            Support {
                loaded: true,
                slipping: false,
                phase: 0
            };
            n
        ]),
    };
    (
        BodyLayout {
            model,
            candidates: group,
            chassis_moments: [3, 3, 4],
            sites,
        },
        key,
    )
}

#[test]
fn discovery_induces_products_inverses_and_power_in_arbitrary_channel_order() {
    for group in [FiniteGroup::C2, FiniteGroup::D2, FiniteGroup::Dn(6)] {
        let (body, mut live) = layout(group);
        let n = body.sites.len();
        live.observation.sensors.rotate_left(3);
        let obs = body
            .clone()
            .discover()
            .unwrap()
            .observe(live.observation.clone())
            .unwrap();
        assert_eq!(obs.elements().elements().len(), group.order().unwrap());
        let mut adapter = obs.clone().compile(live.clone()).unwrap();
        let index = |channel| {
            live.observation
                .sensors
                .iter()
                .position(|&c| c == channel)
                .unwrap()
        };
        let ratio = |j: usize| f64::from(body.sites[j / 2].joints[j % 2].gear);
        let policy = |v: &[f64]| {
            live.observation
                .actuators
                .iter()
                .map(|&j| {
                    (-2. * v[index(Channel::Velocity(j))] - 0.125 * v[index(Channel::Position(j))]
                        + v[index(Channel::MeasuredAxial(j / 2, j % 2))])
                        / ratio(j)
                })
                .collect::<Vec<_>>()
        };
        let work = |v: &[f64], u: &[f64]| {
            u.iter()
                .zip(&live.observation.actuators)
                .map(|(t, &j)| t * ratio(j) * v[index(Channel::Velocity(j))])
                .sum::<f64>()
        };
        let mut tick = 0;
        for &g in obs.elements().elements() {
            let (x, u) = obs.channels(g).unwrap();
            let inverse = obs.elements().inverse(g).unwrap();
            let (xi, ui) = obs.channels(inverse).unwrap();
            assert_eq!(x.to_matrix().transpose(), xi.to_matrix());
            assert_eq!(u.to_matrix().transpose(), ui.to_matrix());
            for &h in obs.elements().elements() {
                let (y, v) = obs.channels(h).unwrap();
                let (a, b) = obs.channels(obs.elements().compose(g, h).unwrap()).unwrap();
                assert_eq!(x.to_matrix().matmul(&y.to_matrix()).unwrap(), a.to_matrix());
                assert_eq!(u.to_matrix().matmul(&v.to_matrix()).unwrap(), b.to_matrix());
            }
            let mut largest = 0.0f64;
            for i in 1..=32 {
                let values: Vec<_> = (0..live.observation.sensors.len())
                    .map(|j| ((i * 937 + j * 17 + j * j * 13) % 211) as f64 / 16. - 6.)
                    .collect();
                let measured = adapter
                    .tick(tick, g, Some((tick, &live)), &values, policy)
                    .unwrap();
                assert_eq!(measured.breaker, None);
                assert_eq!(measured.applied, g);
                assert_eq!(measured.commands, policy(&values));
                let motor = policy(&measured.observations);
                assert!(
                    (work(&values, &measured.commands) - work(&measured.observations, &motor))
                        .abs()
                        < 1e-10
                );
                let back = adapter
                    .tick(
                        tick + 1,
                        inverse,
                        Some((tick + 1, &live)),
                        &measured.observations,
                        policy,
                    )
                    .unwrap();
                assert_eq!(back.observations, values);
                largest = measured
                    .observations
                    .iter()
                    .zip(&values)
                    .map(|(a, b)| (a - b).abs())
                    .fold(largest, f64::max);
                tick += 2;
            }
            if g != 0 {
                assert!(largest > 0.);
            }
            writeln!(io::stdout().lock(),"group={group:?} sites={n} element={g} inverse={inverse} held_out=32 max_observation_change={largest} order={}",adapter.report().retained.elements().len()).unwrap();
        }
    }
}

#[test]
fn real_placements_break_the_same_tick_and_never_resurrect_a_previous_key() {
    let (body, live) = layout(FiniteGroup::D2);
    let obs = body
        .discover()
        .unwrap()
        .observe(live.observation.clone())
        .unwrap();
    let inputs: Vec<_> = (0..live.observation.sensors.len())
        .map(|i| i as f64 + 1.)
        .collect();
    let policy = |x: &[f64]| x[0..8].to_vec();
    for (reason, expected) in [
        (Breaker::Calibration, vec![0]),
        (Breaker::Soles, vec![0]),
        (Breaker::Payload, vec![0, 2]),
        (Breaker::Gravity, vec![0, 2]),
        (Breaker::Task, vec![0, 2]),
        (Breaker::Terrain, vec![0, 2]),
        (Breaker::Contacts, vec![0, 3]),
        (Breaker::UnknownContext, vec![0]),
        (Breaker::Stale, vec![0]),
    ] {
        let mut adapter = obs.clone().compile(live.clone()).unwrap();
        let first = adapter
            .tick(9, 1, Some((9, &live)), &inputs, policy)
            .unwrap();
        assert_eq!(first.applied, 1);
        let mut changed = live.clone();
        let side = mounted(Anchor::Grid([0, 12_000, 0]));
        match reason {
            Breaker::Calibration => {
                changed.observation.calibration.as_mut().unwrap()[0].at =
                    Anchor::Grid([320_000, 162_000, 0])
            }
            Breaker::Soles => changed.observation.soles.as_mut().unwrap()[0] = hash_blob(b"teflon"),
            Breaker::Payload => changed.observation.payload = Some(vec![side]),
            Breaker::Gravity => changed.gravity = Some([0, 174, -985]),
            Breaker::Task => changed.observation.task = Some(vec![side]),
            Breaker::Terrain => changed.terrain = Some(vec![side]),
            Breaker::Contacts => {
                let feet = changed.contacts.as_mut().unwrap();
                feet[0].phase = 1;
                feet[3].phase = 1;
            }
            Breaker::UnknownContext | Breaker::Stale => (),
            _ => unreachable!(),
        }
        let now = match reason {
            Breaker::UnknownContext => None,
            Breaker::Stale => Some((9, &changed)),
            _ => Some((10, &changed)),
        };
        let result = adapter
            .tick(10, 1, now, &inputs, |x| {
                assert_eq!(x, inputs);
                policy(x)
            })
            .unwrap();
        assert_eq!(result.breaker, Some(reason));
        assert_eq!(result.applied, 0);
        assert_eq!(result.commands, policy(&inputs));
        assert_eq!(
            adapter
                .tick(11, 1, Some((11, &live)), &inputs, policy)
                .unwrap()
                .applied,
            0
        );
        if now.is_some_and(|(t, _)| t == 10) {
            let fresh = obs
                .mechanical()
                .clone()
                .observe(changed.observation.clone())
                .unwrap()
                .compile(changed)
                .unwrap();
            let r = fresh.report();
            assert_eq!(r.retained.elements(), expected);
            assert!(r.lost.contains(&(1, reason)));
            writeln!(io::stdout().lock(),"tick=10 invalidated=1 reason={reason:?} mechanical={} observed={} retained={:?} lost={:?} max_channel_change={}",
                r.mechanical.elements().len(),r.observed.elements().len(),r.retained.elements(),r.lost,
                first.observations.iter().zip(&inputs).map(|(a,b)|(a-b).abs()).fold(0.,f64::max)).unwrap();
        }
    }
}

#[test]
fn front_sensor_mounted_vectors_and_compensated_drive_obey_parity() {
    let (body, mut live) = layout(FiniteGroup::D2);
    live.observation
        .calibration
        .as_mut()
        .unwrap()
        .push(Placement {
            facing: Some(Direction { axis: 0, sign: 1 }),
            ..mounted(Anchor::Grid([160_000, 0, 0]))
        });
    let group = body
        .discover()
        .unwrap()
        .observe(live.observation.clone())
        .unwrap();
    assert_eq!(group.elements().elements(), [0, 1]);
    assert_eq!(group.breaker(2), Some(Breaker::Calibration));
    assert_eq!(group.breaker(3), Some(Breaker::Calibration));
    let (x, u) = group.channels(1).unwrap();
    let index = |c| {
        live.observation
            .sensors
            .iter()
            .position(|&s| s == c)
            .unwrap()
    };
    for i in 0..3 {
        let a = index(Channel::MeasuredPolar(0, i));
        let b = index(Channel::MeasuredAxial(0, i));
        assert_eq!(x.perm[a], index(Channel::MeasuredPolar(1, i)));
        assert_eq!(x.perm[b], index(Channel::MeasuredAxial(1, i)));
        assert_eq!(x.signs[a], [1, -1, 1][i]);
        assert_eq!(x.signs[b], [-1, 1, -1][i]);
    }
    assert_eq!(x.signs[index(Channel::Velocity(0))], -1);
    assert_eq!(u.signs[7], 1);
    assert_eq!(
        Frame::new(FiniteGroup::D2, 1)
            .unwrap()
            .vector([2., 3., 4.], true),
        [-2., 3., -4.]
    );
}

#[test]
fn missing_mounting_evidence_preserves_identity_and_never_guesses_a_sensor_map() {
    let (body, mut live) = layout(FiniteGroup::D2);
    live.observation.calibration = None;
    let mut action = body
        .discover()
        .unwrap()
        .observe(live.observation.clone())
        .unwrap()
        .compile(live.clone())
        .unwrap();
    let inputs = (0..live.observation.sensors.len())
        .map(|i| i as f64)
        .collect::<Vec<_>>();
    let n = live.observation.actuators.len();
    let tick = action
        .tick(7, 1, Some((7, &live)), &inputs, |x| {
            assert_eq!(x, inputs);
            x[..n].to_vec()
        })
        .unwrap();
    assert_eq!(action.report().retained.elements(), [0]);
    assert_eq!(tick.breaker, Some(Breaker::Calibration));
    assert_eq!(tick.applied, 0);
    assert_eq!(tick.commands, inputs[..n]);

    let mirror = Frame::new(FiniteGroup::D2, 1).unwrap();
    assert_eq!(mirror.grid_vector([2, 3, 4], true), Some([-2, 3, -4]));
    assert_eq!(mirror.grid_vector([i64::MIN, 0, 0], true), None);
}

#[test]
fn malformed_subgroups_bad_model_channels_and_unknown_evidence_fail_closed() {
    for elements in [vec![], vec![1], vec![0, 1, 2], vec![0, 1, 1], vec![0, 4]] {
        assert!(Subgroup::new(FiniteGroup::D2, elements).is_err());
    }
    assert!(Subgroup::new(FiniteGroup::Dn(13), vec![0]).is_err());
    let (mut body, live) = layout(FiniteGroup::D2);
    for change in 0..6 {
        let mut key = live.observation.clone();
        match change {
            0 => key.model = ModelId::from_canonical_bytes(b"other"),
            1 => key.actuators[1] = key.actuators[0],
            2 => {
                key.actuators.pop();
            }
            3 => key.sensors.push(Channel::MeasuredAxial(15, 1)),
            4 => key.sensors.push(Channel::Position(0)),
            _ => {
                key.soles.as_mut().unwrap().pop();
            }
        }
        assert!(body.clone().discover().unwrap().observe(key).is_err());
    }
    let mut unknown = live.clone();
    unknown.contacts = None;
    let action = body
        .clone()
        .discover()
        .unwrap()
        .observe(unknown.observation.clone())
        .unwrap()
        .compile(unknown)
        .unwrap();
    assert!(!action.report().known);
    assert_eq!(action.report().retained.elements(), [0]);
    body.sites[0].joints[0].gear *= -1;
    let asymmetric = body.discover().unwrap();
    assert_eq!(asymmetric.elements().elements(), [0]);
    assert_eq!(asymmetric.breaker(1), Some(Breaker::Transmission));
}
