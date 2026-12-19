//! BET-30's deliberately misspecified comparator. This module is absent
//! from production builds. Even in a diagnostic build the only public
//! output is a scored trace with no checkpoint or parameter access.
use super::*;

/// The label travels with the result and every independently reported
/// prefix, including its held-out observations.
pub const M_LABEL: &str = "diagnostic-override";

#[derive(Clone, Debug)]
pub struct DiagnosticPoint {
    pub label: &'static str,
    pub episodes: u32,
    pub work: Work,
    pub trajectory_id: Blake3,
    pub model_id: Blake3,
    pub validation: Evaluation,
    pub test: Evaluation,
    pub patch: Evaluation,
    pub shift: Evaluation,
}

#[derive(Clone, Debug)]
pub struct Diagnostic {
    pub label: &'static str,
    pub seed: u64,
    pub plan: Plan,
    pub checkpoints: Vec<DiagnosticPoint>,
    pub train_episodes: Vec<Episode>,
    pub probe_episodes: Vec<Episode>,
    pub updates: Vec<Report>,
    pub elapsed: Duration,
}

/// Intentionally impose the centred sensor's D2 representation on the
/// *measured forward beam*. Keep the training scenes, admission, plant,
/// rewards, random counters, independent tests and actuator bounds real.
/// There is no flag in an ordinary run or a policy loader for doing so.
pub fn diagnostic_arm_m(seed: u64, plan: &Plan) -> Result<Diagnostic, Error> {
    if plan.cohort != Cohort::FrontLidar {
        return Err(Error::Invalid(
            "M requires the asymmetric front-only range sensor",
        ));
    }
    let started = Instant::now();
    let run = train(seed, Tying::Equivariant, plan, Mode::Diagnostic)?;
    let mut checkpoints = Vec::with_capacity(run.checkpoints.len());
    for cp in run.checkpoints {
        let policy = Control::Learned(&cp.model);
        checkpoints.push(DiagnosticPoint {
            label: M_LABEL,
            episodes: cp.episodes,
            work: cp.work,
            trajectory_id: cp.trajectory_id,
            model_id: cp.model_id,
            validation: cp.validation,
            test: cp.test,
            patch: evaluate(seed, Split::Patch, policy, plan)?,
            shift: evaluate(seed, Split::Shift, policy, plan)?,
        });
    }
    Ok(Diagnostic {
        label: M_LABEL,
        seed,
        plan: run.plan,
        checkpoints,
        train_episodes: run.train_episodes,
        probe_episodes: run.probe_episodes,
        updates: run.updates,
        elapsed: started.elapsed(),
    })
}
