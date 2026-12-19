use super::fixtures::{act, defect, vector};
use frob_learn::policy::augmentation::{
    Tying,
    velocity::{
        Cohort, Control, HORIZON, Plan, Slopes, Split, evaluate, matched_width, observations,
        parameter_count, preview, run,
    },
};

fn plan(cohort: Cohort) -> Plan {
    Plan {
        cohort,
        hidden: 12,
        schedule: vec![16, 32],
        validation_episodes: 4,
        evaluation_episodes: 8,
        ..Plan::default()
    }
}

#[test]
fn exact_width_and_parameter_comparisons_have_distinct_denominators() {
    for (cohort, order, biases) in [(Cohort::Symmetric, 4, 3), (Cohort::FrontLidar, 2, 5)] {
        let equal_width = plan(cohort);
        let ordinary = parameter_count(Tying::None, &equal_width).unwrap();
        assert_eq!(ordinary, 41 * 12 + 9);
        assert_eq!(
            parameter_count(Tying::Augmentation, &equal_width).unwrap(),
            ordinary
        );
        assert_eq!(
            parameter_count(Tying::Equivariant, &equal_width).unwrap(),
            41 * 12 / order + biases
        );
        assert!(matched_width(&equal_width).is_err());
        let narrow = Plan {
            fit_output_bias: false,
            ..equal_width
        };
        let wide = Plan {
            hidden: matched_width(&narrow).unwrap(),
            ..narrow.clone()
        };
        assert_eq!(wide.hidden, narrow.hidden * order);
        assert_eq!(parameter_count(Tying::None, &narrow).unwrap(), 41 * 12);
        assert_eq!(parameter_count(Tying::Equivariant, &wide).unwrap(), 41 * 12);
        let excessive = Plan {
            hidden: 1024,
            ..narrow
        };
        assert!(matched_width(&excessive).is_err());
    }
}

#[test]
fn real_ppo_prefixes_remain_equivariant_without_augmentation() {
    for cohort in [Cohort::FrontLidar, Cohort::Symmetric] {
        let plan = plan(cohort);
        let group = observations(cohort).unwrap();
        let elts = group.elements().elements();
        let fit = run(108_179, Tying::Equivariant, &plan).unwrap();
        assert_eq!(fit.checkpoints.len(), 2);
        assert_eq!(fit.probe_episodes.len(), 32);
        let mut previous = fit.initial_model_id;
        for checkpoint in &fit.checkpoints {
            let work = checkpoint.work;
            assert_ne!(checkpoint.model_id, previous);
            previous = checkpoint.model_id;
            assert_eq!(checkpoint.latest.elements_used, elts);
            assert_eq!(
                work.free_parameters,
                parameter_count(Tying::Equivariant, &plan).unwrap()
            );
            assert_eq!(
                work.original_transitions,
                u64::from(checkpoint.episodes * HORIZON)
            );
            assert_eq!(work.synthetic_transitions, 0);
            assert_eq!(
                work.probe.environment_steps,
                work.physical.environment_steps
            );
            assert_eq!(work.expansions, 1 + work.optimizer_steps);
            assert_eq!(work.pullbacks, work.optimizer_steps);
            assert_eq!(checkpoint.latest.symmetry_loss, 0.);
            assert!(checkpoint.test.symmetry_residual.is_some_and(|v| v < 1e-11));
            let actor = checkpoint.model.actor();
            let critic = checkpoint.model.critic();
            for &g in elts {
                let (p, u) = group.channels(g).unwrap();
                for seed in [31, 71, 231, 808] {
                    let x = vector(p.perm.len(), seed);
                    let transformed = act(p, &x);
                    assert!(
                        defect(
                            &act(u, &actor.forward(&x).unwrap()),
                            &actor.forward(&transformed).unwrap()
                        ) < 1e-13
                    );
                    assert!(
                        defect(
                            &critic.forward(&x).unwrap(),
                            &critic.forward(&transformed).unwrap()
                        ) < 1e-13
                    );
                }
            }
        }
        let first = &fit.checkpoints[0];
        let replay = run(
            108_179,
            Tying::Equivariant,
            &Plan {
                schedule: vec![16],
                validation_episodes: 8,
                evaluation_episodes: 4,
                ..plan
            },
        )
        .unwrap();
        assert_eq!(replay.checkpoints[0].model_id, first.model_id);
        assert_eq!(replay.checkpoints[0].trajectory_id, first.trajectory_id);
        assert_eq!(replay.train_episodes, fit.train_episodes[..16]);
    }
}

#[test]
fn withheld_payload_breaks_the_physics_and_tying_before_any_update() {
    let base = plan(Cohort::FrontLidar);
    let loaded = plan(Cohort::PayloadLeft);
    let control = Control::Constant([0.6, 0.15, 0., 0.12, 0.3, -0.1, 0.2, -0.3]);
    let raw = evaluate(71, Split::Test, control, &base).unwrap();
    let actual = evaluate(71, Split::Test, control, &loaded).unwrap();
    assert!(
        raw.episodes
            .iter()
            .zip(&actual.episodes)
            .all(|(a, b)| a.world != b.world)
    );
    assert!((raw.mean_score - actual.mean_score).abs() > 1e-9);
    assert_eq!(preview(71, Tying::None, &loaded).unwrap().elements(), [0]);
    for arm in [Tying::Augmentation, Tying::Equivariant] {
        assert!(preview(71, arm, &loaded).is_err());
        assert!(run(71, arm, &loaded).is_err());
    }
    let tilted = Plan {
        slopes: Slopes::LeftOnly,
        ..base
    };
    assert!(preview(71, Tying::Equivariant, &tilted).is_err());
}

#[test]
fn zero_and_untrained_tied_controls_are_reproducible_without_learning() {
    let plan = plan(Cohort::Symmetric);
    let eval = |c| evaluate(7, Split::Test, c, &plan).unwrap();
    let zero = eval(Control::EquivariantZero);
    let random = eval(Control::EquivariantRandom(11));
    assert_eq!(zero.episodes, eval(Control::Zero).episodes);
    assert_eq!(
        random.episodes,
        eval(Control::EquivariantRandom(11)).episodes
    );
    assert_ne!(
        random.episodes,
        eval(Control::EquivariantRandom(12)).episodes
    );
    assert!(!zero.reached());
    assert!(!random.reached());
}

#[cfg(feature = "diagnostic-overrides")]
#[test]
fn diagnostic_uses_real_lidar_and_never_claims_legitimate_d2_admission() {
    use frob_learn::policy::augmentation::velocity::diagnostic_arm_m;
    let plan = plan(Cohort::FrontLidar);
    let m = diagnostic_arm_m(171, &plan).unwrap();
    let correct = run(171, Tying::Equivariant, &plan).unwrap();
    assert_eq!(m.label, "diagnostic-override");
    assert_eq!(m.probe_episodes, correct.probe_episodes);
    assert!(m.updates.iter().all(|r| r.elements_used == [0, 1]));
    let old = &m.checkpoints[1];
    let proper = &correct.checkpoints[1];
    assert_eq!(old.label, m.label);
    assert_eq!(
        old.work.original_transitions,
        proper.work.original_transitions
    );
    assert_eq!(
        old.work.physical.environment_steps,
        proper.work.physical.environment_steps
    );
    assert!(old.work.free_parameters < proper.work.free_parameters);
    assert_ne!(old.trajectory_id, proper.trajectory_id);
    assert_eq!(old.test.split, Split::Test);
    assert_eq!(old.patch.split, Split::Patch);
    assert_eq!(old.shift.split, Split::Shift);
    assert!(
        diagnostic_arm_m(
            171,
            &Plan {
                cohort: Cohort::Symmetric,
                ..plan
            }
        )
        .is_err()
    );
}
