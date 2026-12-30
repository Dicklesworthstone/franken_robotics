//! `frob eval run --verify`: every cell runs once more, and an answer whose cells all give the same bits again is called
//! tested. A result in the ledger shows that somebody wrote it there, not that the robot ran (RC2-06).

use super::{
    bad_input, mission, recorded,
    run::{Ran, paid_for, run_missing},
    step, study,
};
use crate::{
    dispatch::{DispatchCx, ResolvedRequest},
    envelope::{HandlerFault, Tree},
    handlers::sim_run::stack_guard::{num, object, unmapped},
};
use frob_arena::{
    cells::{Cell, CellId, CellStore, Limits, Progress, Record, Status},
    metrics::EpisodeOutcome,
    registry::SplitPartition,
    runner::{
        EpisodeExecutor, ExecutedEpisode, RecordedEpisode, RecordedScorecard, RunExecutionClass,
        RunId, RunSource, RunSourceError, RunStatus, StoredEpisodeRecord, StoredRunRecord,
        WorldAddress, issue_tested_scorecard_claim,
    },
};
use frob_chronicle::cells::ChronicleCells;
use frob_core::evidence::{ClaimKind, ClaimProduct, DetClass, FlagSet, TierMeet};
use frob_spec::VerdictKind;
use std::{
    collections::BTreeMap,
    fmt::Display,
    time::{Duration, Instant},
};

/// Whether the request asks for the second round. A cell without a mission is refused: nothing judges it, or a task that
/// this program made up.
pub(super) fn wanted(req: &ResolvedRequest, cells: &[Cell]) -> Result<bool, HandlerFault> {
    if req.args.get("verify").and_then(Tree::as_bool) != Some(true) {
        return Ok(false);
    }
    match cells.iter().position(|cell| !mission::is(&cell.mission)) {
        None => Ok(true),
        Some(i) => {
            let observed = format!("cell {} of the plan has none", i + 1);
            let required = "a mission file for every cell, which says what success is";
            Err(bad_input("verify", &observed, required))
        }
    }
}

/// Runs every cell again, if there is a result of each and the request can pay for it. Returns the claim, or none if a
/// cell is still missing, and what the answer says about the second round.
pub(super) fn again(
    ran: &mut Ran,
    cx: &DispatchCx,
) -> Result<(Option<ClaimProduct>, Tree), HandlerFault> {
    let (clock, before) = (Instant::now(), ran.lab.steps());
    let places: Vec<usize> = ran.progress.distinct().collect();
    let (mut claim, mut done) = (None, 0);
    let left = ran.limits.cells.map(|most| most - ran.progress.ran);
    if ran.progress.complete() && left.is_none_or(|left| left >= places.len()) {
        let none = vec![None; ran.cells.len()];
        let known = (ran.progress.ids.clone(), none, places.clone());
        let limits = Limits {
            cells: None,
            ..ran.limits
        };
        // How warm the motors start is measured again too.
        ran.lab.cool_down();
        // The claim reads every row once more.
        let reading = Duration::from_millis(places.len() as u64);
        let last = ran.last.map(|end| end.checked_sub(reading).unwrap_or(end));
        // A result that differs goes into the ledger beside the first, and the request ends with FROB-REF-902.
        let second = run_missing(
            cx,
            &mut ran.store,
            &mut ran.lab,
            &ran.cells,
            known,
            &limits,
            last,
        )?;
        done = places
            .iter()
            .filter(|&&i| second.records[i].is_some())
            .count();
        if done == places.len() {
            let made = claim_of(ran, &second);
            claim = Some(made.map_err(|fault| paid_for(&mut ran.store, &ran.lab, fault))?);
        }
    }
    let told = object([
        ("cells", num(done)),
        ("steps", num(ran.lab.steps() - before)),
        ("wall_s", num(clock.elapsed().as_secs_f64())),
    ]);
    Ok((claim, told))
}

/// One scorecard for each robot with its controller, and the weakest claim among them for all.
fn claim_of(ran: &Ran, second: &Progress) -> Result<ClaimProduct, HandlerFault> {
    let mut places = BTreeMap::new();
    let mut cards: BTreeMap<_, BTreeMap<&str, Vec<RecordedEpisode>>> = BTreeMap::new();
    for i in second.distinct() {
        let (cell, id) = (&ran.cells[i], &ran.progress.ids[i]);
        let missing = || unmapped(format!("{id} has no result"));
        let record = ran.progress.records[i].as_ref().ok_or_else(missing)?;
        let run = RunId::new(id.to_string()).ok_or_else(missing)?;
        let episode = RecordedEpisode {
            run,
            world: recorded(&cell.address)?,
            trace_digest: record.digest().map_err(unmapped)?,
            outcome: outcome(cell, record)?,
        };
        let card = cards.entry((&cell.design, &cell.controller)).or_default();
        card.entry(&cell.mission).or_default().push(episode);
        places.insert(id.to_string(), i);
    }
    let ledger = Ledger {
        store: &ran.store,
        ids: &ran.progress.ids,
        places: &places,
    };
    let mut runner = SecondRound {
        second,
        places: &places,
    };
    let mut parts = Vec::with_capacity(cards.len());
    for ((design, controller), missions) in &cards {
        // Nobody held these worlds back.
        let tasks = missions
            .iter()
            .map(|(name, episodes)| (*name, SplitPartition::Tune, episodes.as_slice()));
        let tasks: Vec<_> = tasks.collect();
        let card = RecordedScorecard::build("frob.eval.run/1", *design, *controller, &tasks, false);
        let issued = issue_tested_scorecard_claim(
            card,
            &ledger,
            Some(&mut runner),
            TierMeet::Referee,
            DetClass::D2PerBackend,
            FlagSet::new(),
        );
        parts.push(issued.map_err(|e| unmapped(e.to_string()))?.claim);
    }
    ClaimProduct::combine(ClaimKind::DesignComparison, &parts).map_err(|e| unmapped(e.to_string()))
}

fn outcome(cell: &Cell, record: &Record) -> Result<EpisodeOutcome, HandlerFault> {
    let verdict = verdict(record.status);
    let decided = study::decided(record).and_then(|m| m.margin);
    Ok(EpisodeOutcome {
        verdict,
        margin: decided.filter(|_| verdict != VerdictKind::Infeasible),
        time_to_verdict_s: record.ticks as f64 * step(cell)?.1,
        censored: false,
    })
}

/// A run that came to no judgement is neither a pass nor a fail, and stays in the denominator.
const fn verdict(status: Status) -> VerdictKind {
    match status {
        Status::Completed => VerdictKind::Pass,
        Status::FailedTask => VerdictKind::Fail,
        Status::Quarantined | Status::Refused | Status::Unknown => VerdictKind::Infeasible,
    }
}

fn unread(e: impl Display) -> RunSourceError {
    RunSourceError::new(e.to_string())
}

/// What the ledger says about the cells.
struct Ledger<'a> {
    store: &'a ChronicleCells,
    ids: &'a [CellId],
    places: &'a BTreeMap<String, usize>,
}

impl Ledger<'_> {
    fn row(&self, run: &RunId) -> Result<Option<(&CellId, Cell)>, RunSourceError> {
        let Some(&i) = self.places.get(run.as_str()) else {
            return Ok(None);
        };
        let cell = self.store.cell(&self.ids[i]).map_err(unread)?;
        Ok(cell.map(|cell| (&self.ids[i], cell)))
    }
}

impl RunSource for Ledger<'_> {
    fn lookup_run(&self, run: &RunId) -> Result<Option<StoredRunRecord>, RunSourceError> {
        let row = self.row(run)?;
        Ok(row.map(|(_, cell)| StoredRunRecord {
            run: run.clone(),
            // Half an episode is no result, and no such row is ever written.
            status: RunStatus::Completed,
            design_id: cell.design,
            controller_id: cell.controller,
            execution_class: if mission::is(&cell.mission) {
                RunExecutionClass::Referee
            } else {
                RunExecutionClass::Fixture
            },
            task: cell.mission,
        }))
    }

    fn lookup_episode(
        &self,
        run: &RunId,
        _world: WorldAddress,
    ) -> Result<Option<StoredEpisodeRecord>, RunSourceError> {
        let Some((id, cell)) = self.row(run)? else {
            return Ok(None);
        };
        let Some(record) = self.store.record(id).map_err(unread)? else {
            return Ok(None);
        };
        let world = recorded(&cell.address)
            .map_err(|_| RunSourceError::new(format!("{id} has no address on the referee")))?;
        Ok(Some(StoredEpisodeRecord {
            world,
            trace_digest: record.digest().map_err(unread)?,
            verdict: verdict(record.status),
        }))
    }
}

/// Hands out what the second round gave. It never looks into the ledger.
struct SecondRound<'a> {
    second: &'a Progress,
    places: &'a BTreeMap<String, usize>,
}

impl EpisodeExecutor for SecondRound<'_> {
    fn execute(
        &mut self,
        run: &RunId,
        _world: WorldAddress,
    ) -> Result<ExecutedEpisode, RunSourceError> {
        let place = self.places.get(run.as_str());
        let record = place.and_then(|&i| self.second.records[i].as_ref());
        let record =
            record.ok_or_else(|| RunSourceError::new(format!("{run} did not run again")))?;
        Ok(ExecutedEpisode {
            trace_digest: record.digest().map_err(unread)?,
            verdict: verdict(record.status),
        })
    }
}
