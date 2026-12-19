//! Reorder the two front legs in the sensor and actuator tensors.
//! This permutation does not commute with the fore-aft reflection.
//! Run both plants separately and keep innovations attached to physical legs.

use super::*;

const SEED: u64 = 1801;
const WIDTH: usize = 8;

fn swap_motors<T>(values: &mut [T]) {
    values.swap(0, 2);
    values.swap(1, 3);
}

fn relabel(mut net: MlpPolicy) -> MlpPolicy {
    let (rows, remainder) = net.w1.as_chunks_mut::<INPUTS>();
    assert!(remainder.is_empty());
    for row in rows {
        row.swap(10, 11);
    }
    if net.out_dim == ACTIONS {
        for k in 0..2 * WIDTH {
            net.w2.swap(k, 2 * WIDTH + k);
        }
        swap_motors(&mut net.b2);
    }
    net
}

fn update(
    trainer: &mut Trainer,
    permit: &Admission,
    scenes: &[Scene; 4],
    first: u32,
    relabeled: bool,
) -> (Vec<f64>, Report) {
    let sensor = |mut obs: Vec<f64>| {
        if relabeled {
            obs.swap(10, 11);
        }
        obs
    };
    let mut probe = Probe {
        first,
        observations: Vec::new(),
    };
    let mut rows = Vec::new();
    let mut trace = Vec::new();
    for (j, &scene) in scenes.iter().enumerate() {
        let index = first + j as u32;
        play(scene, index, permit, Policy::Probe(&mut probe)).unwrap();
        let mut state = State::default();
        for tick in 0..HORIZON {
            let x = sensor(state.observe(scene));
            let mut z = [0.; ACTIONS];
            crate::policy::innovations(
                WorldAddr::recorded(SEED, index, 0),
                u64::from(tick),
                &mut z,
            )
            .unwrap();
            if relabeled {
                swap_motors(&mut z);
            }
            let mut draw = trainer.model().draw(permit, &x, &z).unwrap();
            if relabeled {
                swap_motors(&mut draw.limited);
            }
            trace.extend_from_slice(&draw.limited);
            let step = state.step(scene, &draw.limited, 64).unwrap();
            trace.push(step.reward);
            trace.push(draw.value);
            let hit = errors(step.rates, scene.goal())
                .iter()
                .all(|e| e.abs() <= 1.);
            rows.push(Sample {
                transition: Transition {
                    tick: u64::from(index * HORIZON + tick),
                    obs: x,
                    action: draw.latent,
                    reward: step.reward,
                    value_estimate: draw.value,
                    done: tick + 1 == HORIZON,
                    task_verdict: if hit {
                        VerdictKind::Pass
                    } else {
                        VerdictKind::Fail
                    },
                },
                next_obs: sensor(state.observe(scene)),
                log_prob: draw.log_prob,
                dt_sim: Time::new(PERIOD),
                environment_steps: SUBSTEPS,
                weight: 1.,
                advantage: 0.,
                value_target: 0.,
            });
        }
    }
    if relabeled {
        for row in &mut probe.observations {
            row.swap(10, 11);
        }
    }
    targets(&mut rows).unwrap();
    let report = trainer
        .update_with_probe(permit, &rows, Config::default(), &probe)
        .unwrap();
    (trace, report)
}

#[test]
fn relabeling_limbs_conjugates_training_and_preserves_the_physical_curve() {
    let plan = Plan {
        cohort: Cohort::Symmetric,
        hidden: WIDTH,
        ..Plan::default()
    };
    let a = observations(plan.cohort).unwrap();
    let mut key = a.key().clone();
    key.sensors.swap(10, 11);
    swap_motors(&mut key.actuators);
    let b = a.mechanical().clone().observe(key).unwrap();
    assert_ne!(a.channels(2).unwrap().0, b.channels(2).unwrap().0);
    assert_ne!(a.channels(2).unwrap().1, b.channels(2).unwrap().1);
    let axis = axes(plan.sigma);
    let init = network(SEED, WIDTH, false).unwrap();
    let swapped = ActorCritic::new(
        relabel(init.actor().clone()),
        relabel(init.critic().clone()),
    )
    .unwrap();
    let mut left = Trainer::tied(Coordinates::new(&a, &axis, &init, true).unwrap()).unwrap();
    let mut right = Trainer::tied(Coordinates::new(&b, &axis, &swapped, true).unwrap()).unwrap();
    let before = model_id(left.model());
    for first in [0, 4, 8] {
        let scenes: [_; 4] =
            std::array::from_fn(|j| scene(SEED, Split::Train, first + j as u32, &plan));
        let worlds = scenes.map(Scene::atom);
        let permit = |obs| Admission::declare(obs, &worlds, &axis, Tying::Equivariant).unwrap();
        let (p, x) = update(&mut left, &permit(&a), &scenes, first, false);
        let (q, y) = update(&mut right, &permit(&b), &scenes, first, true);
        assert_eq!(x.cost.synthetic_transitions, 0);
        assert_eq!(x.cost.environment_steps, u64::from(4 * HORIZON * SUBSTEPS));
        assert_eq!(p.len(), q.len());
        for (i, (u, v)) in p.iter().zip(q).enumerate() {
            assert!((u - v).abs() < 1e-10, "first={first} item={i}: {u} vs {v}");
        }
        assert!((x.objective - y.objective).abs() < 1e-10);
    }
    assert_ne!(before, model_id(left.model()));
}
