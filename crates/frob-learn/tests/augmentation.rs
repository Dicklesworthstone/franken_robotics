//! Paired CPU measurements. The free-base benchmark and cost-matched
//! cross-seed study have distinct qualifications. This lane fixes one
//! seed and the actual number of physical substeps in each budget.
use frob_learn::policy::augmentation::{
    DropReason, Error, Trivial, Tying,
    velocity::{
        Cohort, Control, HORIZON, Plan, Run, Slopes, Split, evaluate, model_id, preview, run,
    },
};
use std::io::{self, Write};

#[test]
fn dry_run_uses_the_training_law_and_reports_ordered_repairs() {
    let mut plan = Plan::default();
    let tying = "augmentation".parse().unwrap();
    let accepted = preview(5, tying, &plan).unwrap();
    assert_eq!(accepted.elements(), [0, 1]);
    assert_eq!(accepted.dropped().len(), 2);
    assert_eq!(tying, Tying::Augmentation);
    assert_eq!("none".parse(), Ok(Tying::None));
    assert!("tying".parse::<Tying>().is_err());
    plan.slopes = Slopes::LeftOnly;
    let Err(Error::Trivial(why)) = preview(5, tying, &plan) else {
        panic!("an asymmetric slope law licensed a mirror");
    };
    assert_eq!(why.elements_dropped[0].reason, DropReason::WorldLaw);
    assert_eq!(run(5, tying, &plan).unwrap_err(), Error::Trivial(why));
    assert_eq!(preview(5, Tying::None, &plan).unwrap().elements(), [0]);
    let left = Plan {
        schedule: vec![16],
        validation_episodes: 2,
        evaluation_episodes: 2,
        ..plan.clone()
    };
    let raw = run(5, Tying::None, &left).unwrap();
    assert_eq!(raw.checkpoints[0].test.symmetry_residual, None);
    let status = &raw.updates[0];
    assert_eq!(status.symmetry_residual, None);
    assert_eq!(status.cost.diagnostic_forwards, 0);
    let mut writer = frob_core::canon::CanonWriter::new();
    writer
        .value()
        .unwrap()
        .object(|out| status.write_augmentation(out))
        .unwrap();
    let bytes = writer.finish().unwrap();
    let fields =
        frob_core::json::admit(bytes.as_bytes(), &frob_core::json::Limits::default()).unwrap();
    let block = fields.value().get("augmentation").unwrap();
    assert_eq!(
        block
            .get("elements_used")
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let dropped = block.get("elements_dropped").unwrap().as_array().unwrap();
    assert_eq!(dropped.len(), 3);
    assert_eq!(
        dropped[0].get("reason").unwrap().as_str(),
        Some("world-law")
    );
    assert_eq!(
        block
            .get("update_cost_multiplier")
            .unwrap()
            .as_f64_lexeme()
            .unwrap()
            .1,
        1.
    );
    assert!(matches!(
        block.get("symmetry_residual").unwrap().value,
        frob_core::json::Json::Null
    ));
    writeln!(io::stdout().lock(),
        "admission seed=5 lidar_order={} exit={} refusal={} pointer={} observed={} required={} repair1={} repair2={}",
        accepted.elements().len(), Trivial::EXIT, Trivial::SLUG, Trivial::POINTER,
        Trivial::OBSERVED, Trivial::REQUIRED, Trivial::REPAIRS[0], Trivial::REPAIRS[1]
    ).unwrap();
}

#[test]
fn validation_cadence_and_test_volume_do_not_advance_training() {
    let mut plan = Plan {
        schedule: vec![16, 32],
        validation_episodes: 2,
        evaluation_episodes: 4,
        ..Plan::default()
    };
    let a = run(5, Tying::Augmentation, &plan).unwrap();
    plan.schedule = vec![32];
    plan.evaluation_episodes = 6;
    plan.validation_episodes = 4;
    let b = run(5, Tying::Augmentation, &plan).unwrap();
    let (a32, b32) = (&a.checkpoints[1], &b.checkpoints[0]);
    assert_eq!(a.train_episodes, b.train_episodes);
    assert_eq!(a.probe_episodes, b.probe_episodes);
    assert_eq!(a32.model, b32.model);
    assert_eq!(a32.model_id, b32.model_id);
    assert_eq!(a32.trajectory_id, b32.trajectory_id);
    assert_eq!(a32.test.episodes, b32.test.episodes[..4]);
    assert_ne!(b.initial_model_id, b32.model_id);
    assert_ne!(a.checkpoints[0].model_id, a32.model_id);
    assert_ne!(a.checkpoints[0].trajectory_id, a32.trajectory_id);
    for e in &b32.test.episodes {
        assert!(
            b.train_episodes
                .iter()
                .chain(&b32.validation.episodes)
                .all(|other| other.world != e.world)
        );
    }
    for invalid in [vec![], vec![1], vec![16, 16], vec![32, 16]] {
        plan.schedule = invalid;
        assert!(matches!(
            preview(5, Tying::None, &plan),
            Err(Error::Invalid(_))
        ));
    }
}

#[test]
fn policy_lateral_drift_is_reported_separately_from_the_same_world_probe() {
    // The original multi-seed study stopped on this exact training prefix.
    // Preserve its diagnostic without changing the admitted worlds or PPO.
    let plan = Plan {
        evaluation_episodes: 64,
        ..Plan::default()
    };
    let trial = run(108179, Tying::Augmentation, &plan).unwrap();
    assert!(
        trial
            .updates
            .iter()
            .any(|u| u.behavior_dropped.iter().any(|d| {
                d.element == 1
                    && d.reason
                        == DropReason::Statistics {
                            channel: 4,
                            moment: 1,
                        }
            }))
    );
    assert!(trial.updates.iter().all(|u| u.elements_used == [0, 1]));
    let last = trial.checkpoints.last().unwrap();
    assert_eq!(
        last.work.on_policy_drops,
        trial
            .updates
            .iter()
            .filter(|u| !u.behavior_dropped.is_empty())
            .count() as u64
    );
    assert!(last.work.on_policy_drops > 0);
    assert_eq!(trial.probe_episodes.len(), 512);
    assert_eq!(last.work.probe.environment_steps, 409_600);
    assert_eq!(last.work.physical.environment_steps, 409_600);
    for (probe, actor) in trial.probe_episodes.iter().zip(&trial.train_episodes) {
        assert_eq!((probe.index, probe.world), (actor.index, actor.world));
        assert_ne!(probe.trajectory, actor.trajectory);
    }
}

fn measured(run: &Run, suffix: &str, admitted: &[usize]) {
    let mut out = io::stdout().lock();
    let mut first = None;
    let elements = if run.tying == Tying::Augmentation {
        admitted
    } else {
        &[0][..]
    };
    let multiplier = elements.len() as u64;
    for report in &run.updates {
        assert_eq!(report.elements_used, elements);
        assert_eq!(report.elements_dropped.len(), 4 - admitted.len());
    }
    for (&episodes, checkpoint) in run.plan.schedule.iter().zip(&run.checkpoints) {
        let work = checkpoint.work;
        let originals = u64::from(episodes) * u64::from(HORIZON);
        assert_eq!(checkpoint.episodes, episodes);
        assert_eq!(model_id(&checkpoint.model), checkpoint.model_id);
        assert_eq!(work.original_transitions, originals);
        assert_eq!(work.physical.environment_steps, originals * 80);
        assert_eq!(work.probe.environment_steps, originals * 80);
        assert_eq!(work.probe_episodes, u64::from(episodes));
        assert_eq!(work.probe.active_contacts, 2 * work.probe.environment_steps);
        assert!(work.probe.max_residual <= 1e-11);
        assert!(work.elapsed >= work.probe_elapsed + work.training + work.collection);
        assert_eq!(
            work.physical.active_contacts,
            2 * work.physical.environment_steps
        );
        assert!(work.physical.solver_iterations >= work.physical.active_contacts);
        assert!(work.physical.max_residual <= 1e-11);
        assert!(work.physical.patch_contacts > 0);
        assert_eq!(work.synthetic_transitions, originals * (multiplier - 1));
        assert_eq!(work.collection_forwards, 2 * originals);
        assert_eq!(work.freeze_forwards, 2 * originals * multiplier);
        assert_eq!(
            work.update_forwards,
            work.freeze_forwards * u64::from(run.plan.optimizer.epochs)
        );
        assert_eq!(work.update_forwards, work.backwards);
        assert_eq!(checkpoint.latest.elements_used.len(), multiplier as usize);
        assert_eq!(checkpoint.latest.update_cost_multiplier, multiplier as f64);
        assert!(checkpoint.test.symmetry_residual.unwrap().is_finite());
        if checkpoint.validation.reached() && first.is_none() {
            first = Some(work.physical.environment_steps + work.probe.environment_steps);
        }
        writeln!(out,
            "checkpoint{suffix} arm={} episodes={episodes} model={} trajectory={} steps={} originals={} synthetic={} backwards={} forward={} solver_iterations={} slip={} failures={} validation={} test={} test_passes={} residual={} elapsed_us={} probe_steps={} probe_us={} behavior_drops={}",
            run.tying.as_str(), checkpoint.model_id, checkpoint.trajectory_id,
            work.physical.environment_steps + work.probe.environment_steps, originals, work.synthetic_transitions, work.backwards,
            work.update_forwards, work.physical.solver_iterations, work.physical.slip_samples,
            work.failed_training_episodes, checkpoint.validation.mean_score, checkpoint.test.mean_score,
            checkpoint.test.passes, checkpoint.test.symmetry_residual.unwrap(), work.elapsed.as_micros(),
            work.probe.environment_steps, work.probe_elapsed.as_micros(), work.on_policy_drops
        ).unwrap();
    }
    let last = run.checkpoints.last().unwrap();
    let patch = evaluate(
        run.seed,
        Split::Patch,
        Control::Learned(&last.model),
        &run.plan,
    )
    .unwrap();
    let crossed = patch.episodes.iter().filter(|e| e.crossed).count();
    assert!(patch.episodes.iter().all(|e| e.stats.patch_contacts > 0));
    // A censored run has zero *observed* threshold steps and hit=0.
    writeln!(out,
        "arm{suffix} name={} seed={} residual={} hit={} steps_to_threshold={} multiplier={} elements_used={} elements_dropped={} score={} passed={} crossed={} patch_n={} used={:?} dropped={:?}",
        run.tying.as_str(), run.seed, last.test.symmetry_residual.unwrap(), u8::from(first.is_some()),
        first.unwrap_or(0), last.latest.update_cost_multiplier, last.latest.elements_used.len(),
        last.latest.elements_dropped.len(), last.test.mean_score, u8::from(last.test.reached()), crossed,
        patch.episodes.len(), last.latest.elements_used, last.latest.elements_dropped
    ).unwrap();
}

#[test]
fn paired_velocity_controls_and_held_out_measurements() {
    paired(Plan::default(), "", &[0, 1]);
}

// Same prescribed seed, prefix budget and hyperparameters as the
// front-only lidar comparison. Four-element orbits include reverse travel.
#[test]
fn symmetric_quad_paired_velocity_controls_and_held_out_measurements() {
    paired(
        Plan {
            cohort: Cohort::Symmetric,
            ..Plan::default()
        },
        "_d2",
        &[0, 1, 2, 3],
    );
}

fn paired(plan: Plan, suffix: &str, admitted: &[usize]) {
    let seed = 5;
    let raw = run(seed, Tying::None, &plan).unwrap();
    measured(&raw, suffix, admitted);
    let aug = run(seed, Tying::Augmentation, &plan).unwrap();
    measured(&aug, suffix, admitted);
    assert_eq!(raw.initial_model_id, aug.initial_model_id);
    assert_eq!(raw.probe_episodes, aug.probe_episodes);
    assert_eq!(raw.train_episodes[..16], aug.train_episodes[..16]);
    assert_eq!(raw.train_episodes.len(), aug.train_episodes.len());
    assert_eq!(raw.updates.len(), aug.updates.len());
    for (a, b) in raw.train_episodes.iter().zip(&aug.train_episodes) {
        assert_eq!(a.world, b.world);
    }
    let a = raw.checkpoints.last().unwrap();
    let b = aug.checkpoints.last().unwrap();
    assert_ne!(a.model_id, b.model_id);
    assert_eq!(
        a.work.physical.environment_steps,
        b.work.physical.environment_steps
    );
    assert_eq!(a.work.backwards * admitted.len() as u64, b.work.backwards);
    assert_eq!(a.test.episodes.len(), plan.evaluation_episodes as usize);
    for (x, y) in a.test.episodes.iter().zip(&b.test.episodes) {
        assert_eq!(x.world, y.world);
    }
    for split in [Split::Test, Split::Patch] {
        let zero = evaluate(seed, split, Control::Zero, &plan).unwrap();
        let random = evaluate(seed, split, Control::Random(7), &plan).unwrap();
        let nominal = evaluate(seed, split, Control::Nominal, &plan).unwrap();
        let replay = evaluate(seed, split, Control::Constant([0.; 8]), &plan).unwrap();
        assert_eq!(zero.episodes, replay.episodes);
        assert_ne!(zero.episodes, random.episodes);
        assert!(
            nominal.reached(),
            "plant failed nominal control on {split:?}"
        );
        writeln!(io::stdout().lock(),
            "controls{suffix} split={split:?} zero={} random={} nominal={} zero_pass={} random_pass={} nominal_pass={}",
            zero.mean_score, random.mean_score, nominal.mean_score, u8::from(zero.reached()),
            u8::from(random.reached()), u8::from(nominal.reached())
        ).unwrap();
        assert!(!zero.reached() && !random.reached());
    }
    // Keep the measured comparison visible even on a failed learning
    // hypothesis. The E2E gate checks factor >= 5, threshold and crossing.
    let (raw_r, aug_r) = (
        a.test.symmetry_residual.unwrap(),
        b.test.symmetry_residual.unwrap(),
    );
    assert!(raw_r.is_finite() && aug_r.is_finite());
    assert!(raw_r > 0. && aug_r >= 0.);
    writeln!(
        io::stdout().lock(),
        "comparison{suffix} factor={} seed={seed}",
        raw_r / aug_r.max(f64::EPSILON)
    )
    .unwrap();
}
