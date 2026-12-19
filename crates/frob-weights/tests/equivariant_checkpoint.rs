#![cfg(feature = "frontier-equivariant")]
#![forbid(unsafe_code)]

use frob_learn::ckpt::{Channels, Error as ContractError, PolicyManifest};
use frob_learn::policy::{
    NetKind,
    augmentation::{
        Tying,
        velocity::{Cohort, Plan, Slopes, Split, run},
    },
};
use frob_weights::policy::{Error, export_velocity, load_velocity};
use std::io::{self, Write};

#[test]
fn every_prefix_records_the_three_actions_and_replays_only_on_its_own_design() {
    for (cohort, group) in [(Cohort::FrontLidar, "C2"), (Cohort::Symmetric, "C2xC2")] {
        let plan = Plan {
            cohort,
            schedule: vec![16, 32],
            validation_episodes: 4,
            evaluation_episodes: 8,
            hidden: 12,
            addressed_noise: true,
            ..Default::default()
        };
        let run = run(118, Tying::Equivariant, &plan).unwrap();
        let mut previous = None;
        for (index, checkpoint) in run.checkpoints.iter().enumerate() {
            let export = export_velocity(&run, index).unwrap();
            assert_ne!(previous, Some(export.id));
            previous = Some(export.id);
            let loaded = load_velocity(&export.bytes, export.id).unwrap();
            let manifest = loaded.manifest();
            assert_eq!(manifest.kind(), NetKind::Equivariant);
            assert_eq!(manifest.cohort(), cohort);
            assert_eq!(manifest.tying(), Tying::Equivariant);
            let action = manifest.representations().unwrap().unwrap();
            assert_eq!(action.mech, "C2xC2");
            assert_eq!(action.obs, group);
            assert_eq!(action.free_parameters, checkpoint.work.free_parameters);
            assert_eq!(action.actor, action.critic);
            assert_ne!(action.actor, action.action);
            let canonical = manifest.canonical().unwrap();
            assert_eq!(canonical, export.manifest);
            for token in [
                format!("\"obs\":\"{group}\""),
                format!("\"free_parameters\":{}", action.free_parameters),
                format!("\"actor_rep\":\"{}\"", action.actor.to_hex()),
                format!("\"critic_rep\":\"{}\"", action.critic.to_hex()),
                format!("\"action_rep\":\"{}\"", action.action.to_hex()),
            ] {
                let changed = canonical.replace(&token, "\"other\":0");
                assert_ne!(changed, canonical);
                assert!(PolicyManifest::parse_velocity(&changed).is_err());
            }
            let target = Channels::for_cohort(cohort);
            let bound = loaded.bind(&target).unwrap();
            let replay = bound.evaluate(run.seed, Split::Test, &plan).unwrap();
            assert_eq!(replay.episodes, checkpoint.test.episodes);
            let wrong = Channels::for_cohort(Cohort::PayloadLeft);
            // Front and loaded have exactly the same tensor shapes and
            // named roles. The admissible transformations still differ.
            if cohort == Cohort::FrontLidar {
                assert_eq!(target.observations, wrong.observations);
                assert_eq!(target.actions, wrong.actions);
            }
            let fault = load_velocity(&export.bytes, export.id)
                .unwrap()
                .bind(&wrong)
                .unwrap_err();
            assert!(matches!(
                &fault,
                Error::Contract(ContractError::Mapping { role, .. }) if role == "group.obs"
            ));
            assert!(fault.to_string().contains("FROB-REF-531"));
            let edited = Plan {
                cohort: Cohort::PayloadLeft,
                ..plan.clone()
            };
            assert!(matches!(
                bound.evaluate(run.seed, Split::Test, &edited),
                Err(ContractError::Mapping { role, .. }) if role == "group.obs"
            ));
            let left_only = Plan {
                slopes: Slopes::LeftOnly,
                ..plan.clone()
            };
            assert!(matches!(
                bound.evaluate(run.seed, Split::Test, &left_only),
                Err(ContractError::Mapping { role, reason }) if role == "group.obs" && reason.contains("task")
            ));
            for split in [Split::Patch, Split::Shift] {
                let shifted = bound.evaluate(run.seed, split, &plan).unwrap();
                assert_eq!(shifted.episodes.len(), replay.episodes.len());
                assert!(
                    shifted
                        .episodes
                        .iter()
                        .zip(&replay.episodes)
                        .all(|(probe, baseline)| probe.world != baseline.world)
                );
            }
            writeln!(
                io::stdout().lock(),
                "equivariant_replay design={} episodes={} free={} id={} held_out={}",
                cohort.name(),
                checkpoint.episodes,
                action.free_parameters,
                export.id,
                replay.episodes.len()
            )
            .unwrap();
        }
        for defect in 0..10 {
            let mut changed = run.clone();
            match defect {
                0 => changed.plan.cohort = Cohort::PayloadLeft,
                1 => changed.plan.fit_output_bias = false,
                2 => changed.checkpoints[0].work.free_parameters += 1,
                3 => changed.probe_episodes.clear(),
                4 => changed.probe_episodes[0].index += 1,
                5 => changed.probe_episodes[0].trajectory = changed.train_episodes[0].trajectory,
                6 => changed.checkpoints[0].work.probe_episodes = 0,
                7 => changed.probe_episodes[0].stats.active_contacts = u64::MAX,
                8 => changed.checkpoints[0].work.probe.solver_iterations = 0,
                _ => changed.probe_episodes[0].world = frob_core::id::hash_blob(b"different world"),
            }
            assert!(export_velocity(&changed, 0).is_err());
        }
        let mut truncated = run.clone();
        truncated
            .probe_episodes
            .truncate(run.checkpoints[0].episodes as usize);
        assert_eq!(
            export_velocity(&truncated, 0).unwrap().id,
            export_velocity(&run, 0).unwrap().id
        );
        assert!(export_velocity(&truncated, 1).is_err());
    }
}

#[test]
fn omitted_output_bias_is_a_real_constraint_at_equal_parameter_count() {
    for arm in [Tying::None, Tying::Augmentation, Tying::Equivariant] {
        let plan = Plan {
            cohort: Cohort::Symmetric,
            schedule: vec![16],
            fit_output_bias: false,
            validation_episodes: 4,
            evaluation_episodes: 4,
            addressed_noise: true,
            hidden: if arm == Tying::Equivariant { 48 } else { 12 },
            ..Default::default()
        };
        let trial = run(88, arm, &plan).unwrap();
        let ck = &trial.checkpoints[0];
        assert_eq!(ck.work.free_parameters, 41 * 12);
        assert_eq!(ck.model.actor().b2, vec![0.; 8]);
        assert_eq!(ck.model.critic().b2, vec![0.; 1]);
        let saved = export_velocity(&trial, 0).unwrap();
        let loaded = load_velocity(&saved.bytes, saved.id).unwrap();
        let bound = loaded.bind(&Channels::for_cohort(plan.cohort)).unwrap();
        assert_eq!(
            bound.evaluate(88, Split::Test, &plan).unwrap().episodes,
            ck.test.episodes
        );
    }
}
