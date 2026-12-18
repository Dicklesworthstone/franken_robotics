//! Held-out policy replay in two different tensor orders, with same-tick breakers.

use frob_algebra::group::context::{BilateralGenerator, Breaker, Channel, Constraint, Context};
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
