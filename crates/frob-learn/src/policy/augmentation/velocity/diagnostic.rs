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
    pub development: Evaluation,
    pub test: Evaluation,
    pub patch: Evaluation,
    pub left_patch: Evaluation,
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
    /// Untrained controls use the same (deliberately wrong) representation
    /// as M. Only their evaluation traces leave this module.
    pub controls: Vec<(Evaluation, Evaluation)>,
    pub elapsed: Duration,
}

/// Intentionally impose the centred sensor's D2 representation on the
/// *measured forward beam*. Keep the training scenes, admission, plant,
/// rewards, random counters, independent tests and actuator bounds real.
/// There is no flag in an ordinary run or a policy loader for doing so.
pub fn diagnostic_arm_m(seed: u64, plan: &Plan) -> Result<Diagnostic, Error> {
    diagnostic_arm_m_with_development(seed, plan, plan.validation_episodes)
}

/// Score M on the same non-overlapping looks as the admissible policy,
/// without exposing weights even to the development runner.
pub fn diagnostic_arm_m_with_development(
    seed: u64,
    plan: &Plan,
    development_episodes: u32,
) -> Result<Diagnostic, Error> {
    if plan.cohort != Cohort::FrontLidar {
        return Err(Error::Invalid(
            "M requires the asymmetric front-only range sensor",
        ));
    }
    let panels = Plan {
        validation_episodes: development_episodes,
        ..plan.clone()
    };
    panels.validate()?;
    let started = Instant::now();
    let group = observations(Cohort::FrontLidar)?;
    let mechanical = observations(Cohort::Symmetric)?;
    let untrained = |zero| {
        Coordinates::diagnostic(
            &group,
            &mechanical,
            &axes(plan.sigma),
            &network(seed, plan.hidden, zero)?,
            plan.fit_output_bias,
        )?
        .model()
    };
    let zero = untrained(true)?;
    let random = untrained(false)?;
    let mut controls = Vec::new();
    for split in [Split::Test, Split::LeftPatch, Split::Shift] {
        controls.push((
            evaluate(seed, split, Control::Learned(&zero), plan)?,
            evaluate(seed, split, Control::Learned(&random), plan)?,
        ));
    }
    let run = train(seed, Tying::Equivariant, plan, Mode::Diagnostic)?;
    let mut checkpoints = Vec::with_capacity(run.checkpoints.len());
    for (look, cp) in run.checkpoints.into_iter().enumerate() {
        let policy = Control::Learned(&cp.model);
        checkpoints.push(DiagnosticPoint {
            label: M_LABEL,
            episodes: cp.episodes,
            work: cp.work,
            trajectory_id: cp.trajectory_id,
            model_id: cp.model_id,
            validation: cp.validation,
            development: evaluate(
                development_seed(seed, look)?,
                Split::Validation,
                policy,
                &panels,
            )?,
            test: cp.test,
            patch: evaluate(seed, Split::Patch, policy, plan)?,
            left_patch: evaluate(seed, Split::LeftPatch, policy, plan)?,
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
        controls,
        elapsed: started.elapsed(),
    })
}
