//! E0 N/A companion to BD-326 on the native planar task. The registration
//! below fixes selection and inference before the first run. Only a real
//! admitted E arm on the reference robot can answer the gate question.
//!
//! Each policy is frozen at cumulative original transitions. At a common
//! time cap use the last affordable export, with a missing model scoring
//! zero. Acquisition covers the fixed probe, collection, updates, validation,
//! snapshots, export, reload and independent development looks. Keep all
//! final test, patch and shift work separate. Report an A advantage only
//! with no censoring, upper sample ratio <= 0.70, positive paired lower
//! bound on full-budget matched score, and no final score or patch loss.
#[path = "learning_cost/matched.rs"]
mod matched;

use frob_core::id::{Blake3, hash_blob};
use frob_core::proof::CanonicalEncoder;
use frob_learn::ckpt::Channels;
use frob_learn::policy::augmentation::{
    Error, Tying,
    velocity::{self, Control, Episode, Evaluation, HORIZON, Plan, Run, Slopes, Split, TARGET},
};
use frob_weights::policy::{export_velocity, load_velocity};
use matched::{Curve, Estimate, Interval, Look, Point, RESAMPLES, paired, validate_pair};
use std::collections::BTreeSet;
use std::io::{self, Write};
use std::time::{Duration, Instant};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const SEEDS: [u64; 10] = [
    108_179, 110_989, 113_983, 116_593, 118_973, 121_487, 127_409, 131_591, 137_029, 139_547,
];

fn plan() -> Plan {
    Plan {
        schedule: vec![16, 32, 64, 128, 256, 512],
        evaluation_episodes: 64,
        ..Plan::default()
    }
}

fn registration() -> Blake3 {
    let mut hash = CanonicalEncoder::new();
    hash.tag(b"frob.native.learning-cost/1");
    for source in [
        include_bytes!("learning_cost.rs").as_slice(),
        include_bytes!("learning_cost/matched.rs").as_slice(),
        include_bytes!("../../frob-learn/src/policy/augmentation/velocity.rs").as_slice(),
        include_bytes!("../../frob-learn/src/policy/augmentation/velocity/plant.rs").as_slice(),
        include_bytes!("../../frob-learn/src/policy/augmentation/ppo.rs").as_slice(),
        include_bytes!("../../frob-learn/src/policy/augmentation/admission.rs").as_slice(),
        include_bytes!("../../frob-learn/src/policy/augmentation.rs").as_slice(),
        include_bytes!("../../frob-learn/src/policy.rs").as_slice(),
        include_bytes!("../../frob-learn/src/ckpt.rs").as_slice(),
        include_bytes!("../../frob-learn/src/ckpt/manifest.rs").as_slice(),
        include_bytes!("../src/safetensors.rs").as_slice(),
        include_bytes!("../src/policy.rs").as_slice(),
    ] {
        hash.blake3(hash_blob(source));
    }
    hash.finish_digest()
}

#[derive(Debug, Default)]
struct Panels {
    seen: BTreeSet<Blake3>,
    order: Vec<Blake3>,
}

impl Panels {
    fn insert(&mut self, worlds: impl IntoIterator<Item = Blake3>) -> Result<()> {
        for world in worlds {
            if !self.seen.insert(world) {
                return Err(
                    "repeated world within or between training, development and test".into(),
                );
            }
            self.order.push(world);
        }
        Ok(())
    }

    fn observe(&mut self, panel: &[Episode]) -> Result<()> {
        self.insert(panel.iter().map(|e| e.world))
    }
}

fn equal_worlds(a: &[Episode], b: &[Episode]) -> bool {
    a.iter().map(|e| e.world).eq(b.iter().map(|e| e.world))
}

fn trajectory(panel: &Evaluation) -> Blake3 {
    let mut h = CanonicalEncoder::new();
    h.tag(b"frob.native.velocity.panel/1");
    for episode in &panel.episodes {
        h.blake3(episode.world);
        h.blake3(episode.trajectory);
    }
    h.finish_digest()
}

fn rate(panel: &Evaluation) -> f64 {
    f64::from(panel.passes) / panel.episodes.len() as f64
}

fn reward(panel: &Evaluation) -> f64 {
    panel.episodes.iter().map(|e| e.return_sum).sum::<f64>() / panel.episodes.len() as f64
}

/// Patch scenes start with [low, high] traction on even indices.
/// Keep this fixed hand separate from its mirror in the paired suite.
fn left_rate(panel: &Evaluation) -> f64 {
    let hit = panel
        .episodes
        .iter()
        .step_by(2)
        .filter(|e| e.verdict.is_pass())
        .count();
    hit as f64 / (panel.episodes.len() / 2) as f64
}

fn controls(seed: u64, p: &Plan, out: &mut impl Write) -> Result<bool> {
    let mut valid = true;
    for split in [Split::Test, Split::Patch] {
        let evaluate = |policy| velocity::evaluate(seed, split, policy, p);
        let zero = evaluate(Control::Zero)?;
        let parity = evaluate(Control::Constant([0.; velocity::ACTIONS]))?;
        let random = evaluate(Control::Random(seed ^ 0x9e37))?;
        let nominal = evaluate(Control::Nominal)?;
        if zero.episodes != parity.episodes
            || zero.symmetry_residual != Some(0.)
            || !equal_worlds(&zero.episodes, &random.episodes)
            || !equal_worlds(&zero.episodes, &nominal.episodes)
        {
            return Err("parity control or evaluation addresses changed".into());
        }
        valid &= !zero.reached() && !random.reached() && nominal.reached();
        writeln!(
            out,
            "control seed={seed} panel={split:?} zero={} zero_rate={} zero_residual=0 random={} random_rate={} nominal={} nominal_rate={} n={} valid={valid}",
            zero.mean_score,
            rate(&zero),
            random.mean_score,
            rate(&random),
            nominal.mean_score,
            rate(&nominal),
            zero.episodes.len()
        )?;
    }
    let left = Plan {
        slopes: Slopes::LeftOnly,
        schedule: vec![16],
        ..p.clone()
    };
    let Err(Error::Trivial(why)) = velocity::run(seed, Tying::Augmentation, &left) else {
        return Err("asymmetric law accepted or unrelated refusal".into());
    };
    let raw = velocity::run(seed, Tying::None, &left)?;
    let probe = &raw.checkpoints[0];
    let patch = velocity::evaluate(seed, Split::Patch, Control::Learned(&probe.model), &left)?;
    if patch.stats.patch_contacts == 0
        || !why.elements_dropped.iter().any(|d| {
            d.element == 1 && d.reason == frob_learn::policy::augmentation::DropReason::WorldLaw
        })
    {
        return Err("ineffective asymmetric control".into());
    }
    writeln!(
        out,
        "asymmetric seed={seed} augmentation=refused dropped={} raw_model={} patch={} crosses={} contacts={} trace={}",
        why.elements_dropped.len(),
        probe.model_id,
        left_rate(&patch),
        patch.episodes.iter().filter(|e| e.crossed).count(),
        patch.stats.patch_contacts,
        trajectory(&patch)
    )?;
    Ok(valid)
}

fn measure(run: &Run, out: &mut impl Write) -> Result<(Curve, Panels)> {
    let seed = run.seed;
    let arm = run.tying.as_str();
    let mut panels = Panels::default();
    panels.observe(&run.train_episodes)?;
    // A probe revisits the same worlds under a fixed controller. It doubles
    // physical acquisition, without producing any optimizer examples.
    if !equal_worlds(&run.train_episodes, &run.probe_episodes) {
        return Err("world probe did not revisit the training panel".into());
    }
    let mut fixed_worlds = Vec::new();
    let mut points = Vec::new();
    let mut extra = Duration::ZERO;
    let mut extra_forwards = 0;
    let mut extra_steps = 0;
    let mut evaluation = Duration::ZERO;
    let development = Plan {
        validation_episodes: 256,
        ..run.plan.clone()
    };
    for (i, c) in run.checkpoints.iter().enumerate() {
        let w = c.work;
        let count = u64::from(c.episodes) * u64::from(HORIZON);
        let expected_copies = if run.tying == Tying::Augmentation {
            count
        } else {
            0
        };
        if w.original_transitions != count || w.synthetic_transitions != expected_copies {
            return Err("incorrect original or mirrored transition count".into());
        }
        let probe = run
            .probe_episodes
            .get(..c.episodes as usize)
            .ok_or("missing admission probe")?;
        let mut trace = CanonicalEncoder::new();
        trace.tag(b"frob.native.velocity.probe/1");
        for episode in probe {
            trace.blake3(episode.world);
            trace.blake3(episode.trajectory);
        }
        if w.probe_episodes != u64::from(c.episodes)
            || w.probe.environment_steps != w.physical.environment_steps
            || w.probe.environment_steps
                != probe.iter().map(|e| e.stats.environment_steps).sum::<u64>()
            || w.probe_elapsed.is_zero()
            || w.probe_elapsed + w.collection + w.training > w.elapsed
            || w.on_policy_drops > w.updates
        {
            return Err("invalid physical or clock accounting for the probe".into());
        }
        writeln!(
            out,
            "probe seed={seed} arm={arm} transitions={count} episodes={} env={} elapsed_ns={} trace={} updates={} on_policy_drops={} slips={} overloads={} solver_iterations={}",
            w.probe_episodes,
            w.probe.environment_steps,
            w.probe_elapsed.as_nanos(),
            trace.finish_digest(),
            w.updates,
            w.on_policy_drops,
            w.probe.slip_samples,
            w.probe.overloads,
            w.probe.solver_iterations,
        )?;
        let start = Instant::now();
        let export = export_velocity(run, i)?;
        let loaded = load_velocity(&export.bytes, export.id)?.bind(&Channels::velocity())?;
        let transfer = start.elapsed();
        // New pair addresses at each look. The learner's repeated validation
        // surface is charged for cost, but is never used to declare attainment.
        let dev_seed = seed | ((1 + i as u64) << 32);
        let dev = loaded.evaluate(dev_seed, Split::Validation, &development)?;
        let look = Look::measure(i, &dev);
        extra += start.elapsed();
        extra_forwards += dev.forwards;
        extra_steps += dev.stats.environment_steps;
        let elapsed_ns = (w.elapsed + extra).as_nanos();
        panels.observe(&dev.episodes)?;

        let test = loaded.evaluate(seed, Split::Test, &run.plan)?;
        let patch = loaded.evaluate(seed, Split::Patch, &run.plan)?;
        let shift = loaded.evaluate(seed, Split::Shift, &run.plan)?;
        if test.episodes != c.test.episodes || patch.stats.patch_contacts == 0 {
            return Err("reload disagreed or no physical patch contact".into());
        }
        let fixed = [&c.validation, &test, &patch, &shift];
        if i == 0 {
            for p in fixed {
                panels.observe(&p.episodes)?;
                fixed_worlds.extend(p.episodes.iter().map(|e| e.world));
            }
        } else if fixed
            .iter()
            .flat_map(|p| p.episodes.iter().map(|e| e.world))
            .ne(fixed_worlds.iter().copied())
        {
            return Err("fixed comparison panel moved".into());
        }
        let finals = [&c.test, &test, &patch, &shift];
        evaluation += finals.iter().map(|p| p.elapsed).sum::<Duration>();
        let final_forwards = finals.iter().map(|p| p.forwards).sum::<u64>();
        let final_steps = finals
            .iter()
            .map(|p| p.stats.environment_steps)
            .sum::<u64>();
        let forwards = w.collection_forwards
            + w.freeze_forwards
            + w.update_forwards
            + w.diagnostic_forwards
            + w.validation_forwards
            + extra_forwards;
        let env = w.physical.environment_steps
            + w.probe.environment_steps
            + w.validation_steps
            + extra_steps;
        let left = left_rate(&patch);
        writeln!(
            out,
            "checkpoint seed={seed} arm={arm} transitions={count} synthetic={} model={} policy={} trajectory={} elapsed_ns={elapsed_ns} export_bytes={} export_reload_ns={} setup_ns={} collect_ns={} train_ns={} snapshot_ns={} validation_ns={} external_ns={} forwards={forwards} collection_forwards={} freeze_forwards={} update_forwards={} diagnostic_forwards={} validation_forwards={} extra_forwards={extra_forwards} backwards={} env={env} train_env={} validation_env={} extra_env={extra_steps} train_failed={} slips={} overloads={} solver_iterations={}",
            w.synthetic_transitions,
            c.model_id,
            export.id,
            c.trajectory_id,
            export.bytes.len(),
            transfer.as_nanos(),
            w.setup.as_nanos(),
            w.collection.as_nanos(),
            w.training.as_nanos(),
            w.snapshot.as_nanos(),
            w.validation.as_nanos(),
            extra.as_nanos(),
            w.collection_forwards,
            w.freeze_forwards,
            w.update_forwards,
            w.diagnostic_forwards,
            w.validation_forwards,
            w.backwards,
            w.physical.environment_steps,
            w.validation_steps,
            w.failed_training_episodes,
            w.physical.slip_samples,
            w.physical.overloads,
            w.physical.solver_iterations
        )?;
        writeln!(
            out,
            "look seed={seed} arm={arm} transitions={count} address={dev_seed} pairs={} score={} rate={} level={} penalty={} crossed={} attained={} trace={}",
            dev.episodes.len() / 2,
            look.score,
            look.rate,
            look.level,
            look.penalty,
            look.crossed(),
            look.attained(),
            trajectory(&dev)
        )?;
        writeln!(
            out,
            "evaluation seed={seed} arm={arm} transitions={count} n={} test={} test_return={} test_hits={} test_trace={} patch={} left_rate={left} patch_return={} patch_hits={} patch_trace={} shift={} shift_return={} shift_hits={} shift_trace={} cumulative_ns={} checkpoint_forwards={final_forwards} checkpoint_steps={final_steps}",
            test.episodes.len(),
            test.mean_score,
            reward(&test),
            test.passes,
            trajectory(&test),
            patch.mean_score,
            reward(&patch),
            patch.passes,
            trajectory(&patch),
            shift.mean_score,
            reward(&shift),
            shift.passes,
            trajectory(&shift),
            evaluation.as_nanos()
        )?;
        for p in [&test, &patch, &shift] {
            for e in &p.episodes {
                if !e.verdict.is_pass() {
                    writeln!(
                        out,
                        "miss seed={seed} arm={arm} transitions={count} split={:?} i={} world={} trajectory={} score={} return={} slips={} overloads={} residual={}",
                        p.split,
                        e.index,
                        e.world,
                        e.trajectory,
                        e.score,
                        e.return_sum,
                        e.stats.slip_samples,
                        e.stats.overloads,
                        e.stats.max_residual
                    )?;
                }
            }
        }
        points.push(Point {
            transitions: count,
            elapsed_ns,
            look,
            test: test.mean_score,
            patch: left,
            shift: shift.mean_score,
            passes: rate(&test),
        });
    }
    let curve = Curve { seed, points };
    let (stop, censored) = curve.stop();
    let crossing = curve
        .points
        .iter()
        .find(|c| c.look.crossed())
        .map_or(0, |c| c.transitions);
    writeln!(
        out,
        "stop seed={seed} arm={arm} crossed_at={crossing} steps={} elapsed_ns={} censored={censored} full_run_ns={}",
        stop.transitions,
        stop.elapsed_ns,
        (run.elapsed + extra + evaluation
            - run
                .checkpoints
                .iter()
                .map(|c| c.test.elapsed)
                .sum::<Duration>())
        .as_nanos()
    )?;
    Ok((curve, panels))
}

fn paired_runs(seed: u64, swap: bool, p: &Plan, out: &mut impl Write) -> Result<(Curve, Curve)> {
    let run = |arm| velocity::run(seed, arm, p);
    let (n, a) = if swap {
        let a = run(Tying::Augmentation)?;
        (run(Tying::None)?, a)
    } else {
        (run(Tying::None)?, run(Tying::Augmentation)?)
    };
    let prefix = p.episodes_per_update as usize;
    if n.initial_model_id != a.initial_model_id
        || n.train_episodes[..prefix] != a.train_episodes[..prefix]
        || !equal_worlds(&n.train_episodes, &a.train_episodes)
        || n.probe_episodes != a.probe_episodes
    {
        return Err("initial model, common prefix or paired training worlds changed".into());
    }
    let ((raw, wn), (aug, wa)) = if swap {
        let aug = measure(&a, out)?;
        (measure(&n, out)?, aug)
    } else {
        (measure(&n, out)?, measure(&a, out)?)
    };
    if wn.order != wa.order {
        return Err("world pairing failed".into());
    }
    let steps: Vec<_> = p
        .schedule
        .iter()
        .map(|&e| u64::from(e) * u64::from(HORIZON))
        .collect();
    validate_pair(&raw, &aug, seed, &steps)?;
    writeln!(
        out,
        "pair seed={seed} first={} initial={} unique_worlds={} schedule={}",
        if swap { "augmentation" } else { "none" },
        n.initial_model_id,
        wn.order.len(),
        steps.len()
    )?;
    Ok((raw, aug))
}

fn report(
    out: &mut impl Write,
    name: &str,
    budget: u64,
    data: &[(f64, f64)],
    stat: Estimate,
) -> Result<Interval> {
    let r = paired(data, stat)?;
    let n = data.iter().map(|v| v.0).sum::<f64>() / data.len() as f64;
    let a = data.iter().map(|v| v.1).sum::<f64>() / data.len() as f64;
    writeln!(
        out,
        "paired metric={name} budget={budget} estimator={stat:?} raw={n} augmentation={a} value={} lower={} upper={} seeds={} resamples={RESAMPLES}",
        r.estimate,
        r.lower,
        r.upper,
        data.len()
    )?;
    Ok(r)
}

fn compare(pairs: &[(Curve, Curve)], valid: bool, out: &mut impl Write) -> Result<()> {
    if pairs.len() != SEEDS.len()
        || pairs
            .iter()
            .zip(SEEDS)
            .any(|((n, a), s)| n.seed != s || a.seed != s)
    {
        return Err("incomplete or duplicated seed block".into());
    }
    let stops = |f: fn(Point) -> f64| {
        pairs
            .iter()
            .map(|(n, a)| (f(n.stop().0), f(a.stop().0)))
            .collect::<Vec<_>>()
    };
    let sample = report(
        out,
        "restricted_steps",
        0,
        &stops(|p| p.transitions as f64),
        Estimate::Ratio,
    )?;
    report(
        out,
        "restricted_ns",
        0,
        &stops(|p| p.elapsed_ns as f64),
        Estimate::Ratio,
    )?;
    let censored_n = pairs.iter().filter(|(n, _)| n.stop().1).count();
    let censored_a = pairs.iter().filter(|(_, a)| a.stop().1).count();
    let mut advantage = valid && censored_n + censored_a == 0 && sample.upper <= 0.70;
    let schedule = &pairs[0].0.points;
    for (i, p) in schedule.iter().enumerate() {
        let cells = |f: fn(Point) -> f64| {
            pairs
                .iter()
                .map(|(n, a)| (f(n.points[i]), f(a.points[i])))
                .collect::<Vec<_>>()
        };
        let score = report(
            out,
            "equal_steps_score",
            p.transitions,
            &cells(|p| p.test),
            Estimate::Difference,
        )?;
        let patch = report(
            out,
            "equal_steps_left",
            p.transitions,
            &cells(|p| p.patch),
            Estimate::Difference,
        )?;
        report(
            out,
            "equal_steps_shift",
            p.transitions,
            &cells(|p| p.shift),
            Estimate::Difference,
        )?;
        report(
            out,
            "equal_steps_pass",
            p.transitions,
            &cells(|p| p.passes),
            Estimate::Difference,
        )?;
        report(
            out,
            "equal_steps_ns",
            p.transitions,
            &cells(|p| p.elapsed_ns as f64),
            Estimate::Ratio,
        )?;
        if i + 1 == schedule.len() {
            advantage &= score.lower >= 0. && patch.lower >= 0.;
        }
    }
    // Selection depends only on source clocks. Do not interpolate across snapshots.
    for percent in [25_u64, 50, 100] {
        let mut scores = Vec::new();
        let mut patches = Vec::new();
        let mut shifts = Vec::new();
        for (n, a) in pairs {
            let i = schedule.len() - 1;
            let budget =
                n.points[i].elapsed_ns.min(a.points[i].elapsed_ns) * u128::from(percent) / 100;
            let x = n.by_time(budget);
            let y = a.by_time(budget);
            let matched = |f: fn(Point) -> f64| (x.map_or(0., f), y.map_or(0., f));
            scores.push(matched(|p| p.test));
            patches.push(matched(|p| p.patch));
            shifts.push(matched(|p| p.shift));
            writeln!(
                out,
                "matched seed={} percent={percent} budget_ns={budget} raw_steps={} augmentation_steps={} raw_ns={} augmentation_ns={} raw_score={} augmentation_score={} raw_miss={} augmentation_miss={}",
                n.seed,
                x.map_or(0, |p| p.transitions),
                y.map_or(0, |p| p.transitions),
                x.map_or(0, |p| p.elapsed_ns),
                y.map_or(0, |p| p.elapsed_ns),
                x.map_or(0., |p| p.test),
                y.map_or(0., |p| p.test),
                x.is_none(),
                y.is_none()
            )?;
            if percent == 100 {
                advantage &= x.is_some() && y.is_some();
            }
        }
        let score = report(
            out,
            "equal_cost_score",
            percent,
            &scores,
            Estimate::Difference,
        )?;
        report(
            out,
            "equal_cost_left",
            percent,
            &patches,
            Estimate::Difference,
        )?;
        report(
            out,
            "equal_cost_shift",
            percent,
            &shifts,
            Estimate::Difference,
        )?;
        if percent == 100 {
            advantage &= score.lower > 0.;
        }
    }
    writeln!(
        out,
        "diagnostic paired_seeds={} controls={valid} censored_raw={censored_n} censored_augmentation={censored_a} augmentation_advantage={advantage} gate_claimable=false",
        pairs.len()
    )?;
    Ok(())
}

fn main() -> Result<()> {
    let mut out = io::BufWriter::new(io::stdout().lock());
    let p = plan();
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let pin = registration();
    match args.as_slice() {
        [cmd] if cmd == "protocol" => writeln!(out, "{pin}")?,
        [cmd, expected] if cmd == "run" && *expected == pin.to_string() => {
            writeln!(
                out,
                "registration pin={pin} model=planar-quad target={TARGET} arms=none,augmentation looks={} pairs_per_look=128 alpha=0.05 cores=1 gpu_seconds=0",
                p.schedule.len()
            )?;
            out.flush()?;
            let mut pairs = Vec::new();
            let mut valid = true;
            for (index, seed) in SEEDS.into_iter().enumerate() {
                valid &= controls(seed, &p, &mut out)?;
                pairs.push(paired_runs(seed, index % 2 == 1, &p, &mut out)?);
                out.flush()?;
            }
            compare(&pairs, valid, &mut out)?;
        }
        _ => return Err("usage: learning_cost protocol | run EXACT_PROTOCOL_DIGEST".into()),
    }
    out.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_leakage_including_repeated_world_is_refused() {
        let mut panels = Panels::default();
        let train = hash_blob(b"train");
        let dev = hash_blob(b"dev");
        panels.insert([train, dev]).unwrap();
        assert!(panels.insert([hash_blob(b"test"), dev]).is_err());
        assert!(Panels::default().insert([dev, dev]).is_err());
    }

    #[test]
    fn uncharged_or_substituted_probe_is_refused_before_comparison() {
        let p = Plan {
            schedule: vec![16],
            ..plan()
        };
        let mut run = velocity::run(SEEDS[0], Tying::None, &p).unwrap();
        let original = run.checkpoints[0].work.probe.environment_steps;
        run.checkpoints[0].work.probe.environment_steps = 0;
        assert!(
            measure(&run, &mut io::sink())
                .unwrap_err()
                .to_string()
                .contains("clock accounting")
        );
        run.checkpoints[0].work.probe.environment_steps = original;
        run.probe_episodes.swap(0, 1);
        assert!(
            measure(&run, &mut io::sink())
                .unwrap_err()
                .to_string()
                .contains("revisit")
        );
    }

    #[test]
    fn replay_prefix_and_left_only_rejection_with_real_policies() {
        let seed = SEEDS[0];
        let p = Plan {
            schedule: vec![16],
            ..plan()
        };
        let mut log = Vec::new();
        let valid = controls(seed, &p, &mut log).unwrap();
        assert!(valid, "constant parity cannot establish tracking");
        let (n, a) = paired_runs(seed, false, &p, &mut log).unwrap();
        let mut repeat = Vec::new();
        let (n2, a2) = paired_runs(seed, true, &p, &mut repeat).unwrap();
        for (x, y) in [(n, n2), (a, a2)] {
            let mut point = x.points[0];
            assert!(point.elapsed_ns > 0);
            point.elapsed_ns = y.points[0].elapsed_ns;
            assert_eq!(point, y.points[0]);
        }
        let identities = |bytes: Vec<u8>| {
            let mut keys = String::from_utf8(bytes)
                .unwrap()
                .lines()
                .filter(|line| line.starts_with("checkpoint ") || line.starts_with("evaluation "))
                .map(|line| {
                    line.split_ascii_whitespace()
                        .filter(|v| {
                            v.starts_with("model=")
                                || v.starts_with("trajectory=")
                                || v.contains("_trace=")
                        })
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .collect::<Vec<_>>();
            keys.sort();
            keys
        };
        let a = identities(log);
        assert_eq!(a.len(), 4);
        assert_eq!(a, identities(repeat));
    }
}
