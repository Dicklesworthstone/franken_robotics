//! BD-326 paired CPU study on a planar, four-contact velocity plant.
//! Entry points: `protocol` and `run PIN SEED`, each with optional `--small`.
//! Each seed is an independent E0 job. Never export the misspecified M arm.
#[path = "cortex_equivariance/protocol.rs"]
mod protocol;
#[path = "cortex_equivariance/trace.rs"]
mod trace;

use frob_learn::{
    ckpt::Channels,
    policy::augmentation::{
        Tying,
        velocity::{self, Cohort, Control, Episode, Evaluation, Plan, Split},
    },
};
use frob_weights::policy::{export_velocity, load_velocity};
use protocol::{Cell, cells, registration, seeds};
use std::{
    env,
    io::{self, Write},
    time::{Duration, Instant},
};
use trace::{Measurements, Recorder, controls};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const BATTERY: [Split; 3] = [Split::Test, Split::LeftPatch, Split::Shift];

fn ordinary(seed: u64, cell: &Cell) -> Result<(Vec<String>, Vec<String>)> {
    let plan = &cell.plan;
    let mut checks = Vec::new();
    let (zero, random) = if cell.tying.tied() {
        (Control::EquivariantZero, Control::EquivariantRandom(seed))
    } else {
        (Control::Zero, Control::Random(seed))
    };
    for split in BATTERY {
        let z = velocity::evaluate(seed, split, zero, plan)?;
        let r = velocity::evaluate(seed, split, random, plan)?;
        checks.push(controls(cell, &z, &r, split)?);
    }
    let trial = velocity::run(seed, cell.tying, plan)?;
    let mut recorder = Recorder::new(
        cell,
        &trial.train_episodes,
        &trial.probe_episodes,
        &trial.updates,
    )?;
    let mut rows = Vec::new();
    let dev_plan = Plan {
        validation_episodes: cell.development,
        ..plan.clone()
    };
    for (i, c) in trial.checkpoints.iter().enumerate() {
        let start = Instant::now();
        let file = export_velocity(&trial, i)?;
        let loaded =
            load_velocity(&file.bytes, file.id)?.bind(&Channels::for_cohort(plan.cohort))?;
        let transfer = start.elapsed();
        let dev = loaded.evaluate(
            velocity::development_seed(seed, i)?,
            Split::Validation,
            &dev_plan,
        )?;
        let test = loaded.evaluate(seed, Split::Test, plan)?;
        if test.episodes != c.test.episodes {
            return Err("policy export changed the trajectories".into());
        }
        let patch = loaded.evaluate(seed, Split::LeftPatch, plan)?;
        let shift = loaded.evaluate(seed, Split::Shift, plan)?;
        rows.push(recorder.record(
            i,
            Measurements {
                validation: &c.validation,
                development: &dev,
                test: &test,
                patch: &patch,
                shift: &shift,
                transfer,
                export: Some(file.weights_digest),
                weights: c.model_id,
                trajectory: c.trajectory_id,
                episodes: c.episodes,
                work: c.work,
            },
        )?);
    }
    Ok((checks, rows))
}

fn diagnostic(seed: u64, cell: &Cell) -> Result<(Vec<String>, Vec<String>)> {
    let trial = velocity::diagnostic_arm_m_with_development(seed, &cell.plan, cell.development)?;
    if trial.label != cell.label()
        || trial.seed != seed
        || trial.plan != cell.plan
        || trial.controls.len() != BATTERY.len()
    {
        return Err("inconsistent diagnostic identity".into());
    }
    let mut checks = Vec::new();
    for ((z, r), split) in trial.controls.iter().zip(BATTERY) {
        checks.push(controls(cell, z, r, split)?);
    }
    let mut recorder = Recorder::new(
        cell,
        &trial.train_episodes,
        &trial.probe_episodes,
        &trial.updates,
    )?;
    let mut rows = Vec::new();
    for (i, c) in trial.checkpoints.iter().enumerate() {
        if c.label != trial.label {
            return Err("unlabelled diagnostic checkpoint".into());
        }
        rows.push(recorder.record(
            i,
            Measurements {
                validation: &c.validation,
                development: &c.development,
                test: &c.test,
                patch: &c.left_patch,
                shift: &c.shift,
                transfer: Duration::ZERO,
                export: None,
                weights: c.model_id,
                trajectory: c.trajectory_id,
                episodes: c.episodes,
                work: c.work,
            },
        )?);
    }
    Ok((checks, rows))
}

fn execute(mut args: Vec<String>, out: &mut impl Write) -> Result<()> {
    let small = args.last().is_some_and(|s| s == "--small");
    if small {
        args.pop();
    }
    let pin = registration(small);
    let mut arms = cells(small)?;
    if args == ["protocol"] {
        let mut design = Vec::new();
        for c in &arms {
            design.push(format!(
                r#"{{"arm":"{}","label":"{}","design":"{}","tying":"{}","observed":{},"hidden":{},"bias":{},"free":{}}}"#,
                c.name,c.label(),c.plan.cohort.name(),c.tying.as_str(),c.observed,c.plan.hidden,c.plan.fit_output_bias,c.free,
            ));
        }
        let cell = &arms[0];
        writeln!(
            out,
            r#"{{"study":"frob.cortex.equivariance.planar/1","registration":"{pin}","small":{small},"seeds":{:?},"arms":[{}],"episodes":{:?},"development":{},"evaluation":{},"horizon":{},"score_target":{},"alpha":0.05,"upper_ratio":0.7,"return_slack":0.02,"patch_slack":0.02,"patch_floor":0.6,"gate_claimable":false}}"#,
            seeds(small),
            design.join(","),
            cell.plan.schedule,
            cell.development,
            cell.plan.evaluation_episodes,
            velocity::HORIZON,
            velocity::TARGET,
        )?;
        return Ok(());
    }
    let [op, expected, raw] = args.as_slice() else {
        return Err("expected protocol or run PIN SEED [--small]".into());
    };
    if op != "run" || expected != &pin.to_hex() {
        return Err("unregistered experiment or changed implementation".into());
    }
    let seed: u64 = raw.parse()?;
    let index = seeds(small)
        .iter()
        .position(|&s| s == seed)
        .ok_or("unregistered training seed")?;
    // Offset and reverse alternate rows to avoid measuring E consistently
    // last in a warm process. The arm labels and random addresses stay fixed.
    let period = arms.len();
    arms.rotate_left(index % period);
    if index % 2 != 0 {
        arms.reverse();
    }
    for cell in &arms {
        let start = Instant::now();
        let (checks, rows) = if cell.name == "M" {
            diagnostic(seed, cell)?
        } else {
            ordinary(seed, cell)?
        };
        if rows.len() != cell.plan.schedule.len() {
            return Err("missing checkpoint".into());
        }
        writeln!(
            out,
            r#"{{"study":"frob.cortex.equivariance.planar/1","registration":"{pin}","small":{small},"class":"D2","seed":{seed},"arm":"{}","label":"{}","design":"{}","tying":"{}","observed":{},"hidden":{},"bias":{},"free":{},"controls":[{}],"looks":[{}],"wall_ns":{},"gate_claimable":false}}"#,
            cell.name,
            cell.label(),
            cell.plan.cohort.name(),
            cell.tying.as_str(),
            cell.observed,
            cell.plan.hidden,
            cell.plan.fit_output_bias,
            cell.free,
            checks.join(","),
            rows.join(","),
            start.elapsed().as_nanos(),
        )?;
        out.flush()?;
    }
    Ok(())
}

fn main() -> Result<()> {
    execute(env::args().skip(1).collect(), &mut io::stdout().lock())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registration_and_seed_are_checked_before_collection() {
        let mut out = Vec::new();
        execute(vec!["protocol".into()], &mut out).unwrap();
        let data = String::from_utf8(out).unwrap();
        assert!(data.contains(&registration(false).to_hex()));
        assert!(data.contains(r#""gate_claimable":false"#));
        for (pin, seed) in [
            (registration(true), seeds(false)[0]),
            (registration(false), u64::MAX),
        ] {
            let mut output = Vec::new();
            assert!(
                execute(
                    vec!["run".into(), pin.to_hex(), seed.to_string()],
                    &mut output
                )
                .is_err()
            );
            assert!(output.is_empty());
        }
    }

    #[test]
    fn arms_paired_same_seeds_and_addresses() {
        let seed = seeds(true)[0];
        let mut original = None;
        for cell in cells(true).unwrap().into_iter().take(3) {
            let run = velocity::run(seed, cell.tying, &cell.plan).unwrap();
            let row = trace::worlds(&run.train_episodes);
            assert_eq!(row, *original.get_or_insert(row));
            let mut seen = trace::Panels::default();
            seen.fresh(&run.train_episodes).unwrap();
            assert!(seen.fresh(&run.probe_episodes).is_err());
            let mut edited = run.train_episodes.clone();
            edited.swap(0, 1);
            assert_ne!(trace::worlds(&edited), row);
            assert!(Recorder::new(&cell, &edited, &run.probe_episodes, &run.updates).is_err());
        }
    }
}
