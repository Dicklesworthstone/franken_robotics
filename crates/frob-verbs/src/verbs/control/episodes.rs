//! Execute one world at a time. The truth predicate is a function of
//! physical state only. The policy's scalar return is a separate field.

use frob_arena::{
    TaskId, Verdict, VerdictInput, VerdictKind,
    metrics::EpisodeOutcome,
    registry::{ArenaTaskRegistry, RegisteredTask, SplitPartition},
    scorecard::Scorecard,
};
use frob_control::symmetry::patch::Stance;
use frob_core::{addr::WorldAddr, id::Blake3, proof::CanonicalEncoder};

use super::{DispatchCx, Fixture, HandlerFault, Tree};
use crate::handlers::sim_run::stack_guard::{num, object, text, unmapped};

struct Trial {
    trace: Tree,
    state: Blake3,
    margin: f64,
    reward: f64,
}

fn run(f: &Fixture, stance: Option<&Stance>, world: WorldAddr) -> Result<Trial, HandlerFault> {
    if let Some(stance) = stance {
        let e = stance.run(world).map_err(unmapped)?;
        if e.contacts != 400 || e.mirror_error.value() > 1e-10 {
            return Err(unmapped(format!(
                "failed strip mirror comparison in world {}",
                world.world
            )));
        }
        return Ok(Trial {
            trace: object([
                ("trajectory", text(e.trajectory)),
                ("forward_m", num(e.forward.value())),
                (
                    "friction",
                    Tree::Arr(e.friction.map(|x| num(x.value())).into()),
                ),
                ("contacts", num(e.contacts)),
                ("asymmetric", Tree::Bool(e.asymmetric)),
                ("mirror_error", num(e.mirror_error.value())),
                ("impulse_residual_ns", num(e.contact_residual.value())),
            ]),
            state: e.final_state,
            margin: e.forward.value() - 0.5,
            reward: e.score.value(),
        });
    }
    let e = f.latch(world).map_err(unmapped)?;
    let draws = e
        .draws
        .iter()
        .map(|&(address, word)| {
            object([
                ("stream", num(address.stream().0)),
                ("entity", num(address.entity())),
                ("decision", text(address.tick())),
                ("component", num(address.component())),
                ("word", num(word)),
            ])
        })
        .collect();
    let mut state = CanonicalEncoder::new();
    state.str("frob.latch.state/1");
    for closed in e.command {
        state.u32(u32::from(closed));
    }
    Ok(Trial {
        trace: object([
            ("command", Tree::Arr(e.command.map(Tree::Bool).into())),
            ("draws", Tree::Arr(draws)),
        ]),
        state: state.finish_digest(),
        margin: if e.success() { 1. } else { -1. },
        reward: if e.success() { 1. } else { 0. },
    })
}

pub(super) struct Episode {
    pub world: u32,
    pub state: Blake3,
    pub trace: Tree,
    pub record: Tree,
}

pub(super) struct Evaluation {
    pub episodes: Vec<Episode>,
    pub card: Scorecard,
    pub digest: Blake3,
}

pub(super) enum EvaluateOutcome {
    Completed(Evaluation),
    Stopped { completed_worlds: u32 },
}

pub(super) fn evaluate(
    cx: &DispatchCx,
    fixture: &Fixture,
    seed: u64,
    worlds: u32,
    run_id: &str,
) -> Result<EvaluateOutcome, HandlerFault> {
    let stance = fixture
        .terrain()
        .map(|_| Stance::new(fixture))
        .transpose()
        .map_err(unmapped)?;
    let mut registry = ArenaTaskRegistry::new();
    registry
        .register(RegisteredTask {
            task_id: TaskId::from_digest(fixture.task_digest()),
            name: fixture.task().into(),
            world_family: fixture.design().into(),
            split: SplitPartition::Tune,
            analytic_fixture: stance.is_none(),
        })
        .map_err(unmapped)?;
    let task = registry
        .get(fixture.task())
        .ok_or_else(|| unmapped("fixture task disappeared"))?;
    let mut episodes = Vec::with_capacity(worlds as usize);
    let mut outcomes = Vec::with_capacity(worlds as usize);
    let mut path = CanonicalEncoder::new();
    path.str("frob.fixture.run-trajectory/1");
    path.str(run_id);
    for world in 0..worlds {
        if cx.is_cancelled() {
            return Ok(EvaluateOutcome::Stopped {
                completed_worlds: world,
            });
        }
        let addr = WorldAddr::recorded(seed, world, 0);
        let trial = run(fixture, stance.as_ref(), addr)?;
        let trace = object([
            ("world", num(world)),
            ("run_seed", text(seed)),
            ("episode", num(addr.episode)),
            ("namespace", num(addr.namespace)),
            ("fork", num(addr.fork)),
            ("state_digest", text(trial.state)),
            ("measurement", trial.trace),
        ]);
        let kind = if trial.margin >= 0. {
            VerdictKind::Pass
        } else {
            VerdictKind::Fail
        };
        let verdict = Verdict::from_trace(
            kind,
            VerdictInput::new(task.task_id, super::run::digest(&trace)?),
        );
        let record = object([
            ("schema", text("frob.verdict/1")),
            ("world", num(world)),
            ("episode", num(addr.episode)),
            (
                "outcome",
                text(if verdict.kind().is_pass() {
                    "satisfied"
                } else {
                    "violated"
                }),
            ),
            ("return", num(trial.reward)),
            ("trace_digest", text(verdict.trace_digest())),
        ]);
        path.blake3(super::run::digest(&record)?);
        outcomes.push(EpisodeOutcome {
            verdict: verdict.kind(),
            margin: Some(trial.margin),
            time_to_verdict_s: 1.,
            censored: false,
        });
        episodes.push(Episode {
            world,
            state: trial.state,
            trace,
            record,
        });
    }
    let card = Scorecard::build("fixture", &[(&task.name, task.split, &outcomes)], false);
    if card.total_episodes != worlds as usize || card.total_infeasible != 0 {
        return Err(unmapped("invalid fixture scorecard denominator"));
    }
    Ok(EvaluateOutcome::Completed(Evaluation {
        episodes,
        card,
        digest: path.finish_digest(),
    }))
}
