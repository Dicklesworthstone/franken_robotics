//! Native CPU velocity training example. This drives the same in-memory
//! optimizer and admission that a job runner can use. It does not submit,
//! publish or certify jobs. Use --dry-run to inspect declaration alone.
use frob_core::canon::CanonWriter;
use frob_learn::policy::augmentation::{
    Error, Trivial, Tying,
    velocity::{Control, Plan, Slopes, Split, evaluate, preview, run},
};
use std::io::{self, Write};
use std::process::ExitCode;

fn execute() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let mut plan = Plan::default();
    let mut seed = 5;
    let mut tying = Tying::None;
    let mut dry = false;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--seed" => seed = args.next().ok_or("missing --seed value")?.parse()?,
            "--tying" => tying = args.next().ok_or("missing --tying value")?.parse()?,
            "--dry-run" => dry = true,
            "--left-only" => plan.slopes = Slopes::LeftOnly,
            _ => {
                return Err(
                    "expected --tying none|augmentation --seed N [--dry-run] [--left-only]".into(),
                );
            }
        }
    }
    let mut out = io::stdout().lock();
    let admission = preview(seed, tying, &plan)?;
    writeln!(
        out,
        "native=planar-quad seed={seed} group.tying={} declared={:?} dropped={:?} slopes={:?} schedule={:?}",
        tying.as_str(),
        admission.elements(),
        admission.dropped(),
        plan.slopes,
        plan.schedule
    )?;
    if dry {
        return Ok(());
    }
    let trial = run(seed, tying, &plan)?;
    for (i, report) in trial.updates.iter().enumerate() {
        let c = &report.cost;
        let count = plan.episodes_per_update as usize;
        let probe_steps = trial.probe_episodes[i * count..(i + 1) * count]
            .iter()
            .map(|e| e.stats.environment_steps)
            .sum::<u64>();
        let mut status = CanonWriter::new();
        status.value()?.object(|record| {
            report.write_augmentation(record)?;
            record.u64str("backwards", c.backwards)?;
            record.u64str("diagnostic_forwards", c.diagnostic_forwards)?;
            record.u64str("environment_steps", c.environment_steps + probe_steps)?;
            record.u64str("probe_environment_steps", probe_steps)?;
            record.u64str("freeze_forwards", c.freeze_forwards)?;
            record.u64str("original_transitions", c.original_transitions)?;
            record.u64str("synthetic_transitions", c.synthetic_transitions)?;
            record.str("tying", report.tying.as_str())?;
            record.int53("update", (i + 1) as i64)?;
            record.u64str("update_forwards", c.update_forwards)
        })?;
        out.write_all(status.finish()?.as_bytes())?;
        writeln!(out)?;
    }
    for c in &trial.checkpoints {
        writeln!(
            out,
            "episodes={} model={} trajectory={} steps={} probe_steps={} probe_us={} behavior_drops={} validation={} validation_hit={} test={} test_hit={} residual={:?}",
            c.episodes,
            c.model_id,
            c.trajectory_id,
            c.work.physical.environment_steps + c.work.probe.environment_steps,
            c.work.probe.environment_steps,
            c.work.probe_elapsed.as_micros(),
            c.work.on_policy_drops,
            c.validation.mean_score,
            c.validation.reached(),
            c.test.mean_score,
            c.test.reached(),
            c.test.symmetry_residual
        )?;
    }
    let last = trial.checkpoints.last().ok_or("missing checkpoint")?;
    for (name, control) in [
        ("trained", Control::Learned(&last.model)),
        ("zero", Control::Zero),
        ("random-7", Control::Random(7)),
    ] {
        let patch = evaluate(seed, Split::Patch, control, &plan)?;
        writeln!(
            out,
            "patch={name} score={} hits={} of={} crossed={} samples={}",
            patch.mean_score,
            patch.passes,
            patch.episodes.len(),
            patch.episodes.iter().filter(|e| e.crossed).count(),
            patch.stats.patch_contacts
        )?;
    }
    Ok(())
}

fn main() -> ExitCode {
    match execute() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let mut err = io::stderr().lock();
            if let Some(Error::Trivial(report)) = error.downcast_ref::<Error>() {
                let _ = writeln!(
                    err,
                    "refusal={} pointer={} observed={} required={} elements_dropped={:?}",
                    Trivial::SLUG,
                    Trivial::POINTER,
                    Trivial::OBSERVED,
                    Trivial::REQUIRED,
                    report.elements_dropped
                );
                for repair in Trivial::REPAIRS {
                    let _ = writeln!(err, "{repair}");
                }
                ExitCode::from(Trivial::EXIT)
            } else {
                let _ = writeln!(err, "{error}");
                ExitCode::FAILURE
            }
        }
    }
}
