//! Scorecards, task batteries, and denominator accounting preserving infeasible cells
//! (`ADR-ARENA-09`, `INV-ARENA-03`, `N24a-17`..`N24a-22`, `RCB-07D`, `RC2-06`).

use std::fmt;

use frob_core::addr::WorldAddr;
use frob_core::auth::NoAuthorization;
use frob_core::id::Blake3;
use frob_core::m1_contracts::RunId as M1RunId;

use crate::metrics::{EpisodeOutcome, TaskMetricsSummary, summarize_task_metrics};
use crate::registry::SplitPartition;

/// World address of a recorded simulation episode (`RC2-06`).
pub type WorldAddress = WorldAddr;

/// Non-empty, printable-ASCII ledger run identifier (`r:<hex>` or content-addressed run ID).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RunId(String);

impl RunId {
    /// Construct a `RunId` from a non-empty printable ASCII identifier (no control bytes).
    #[must_use]
    pub fn new(raw: impl Into<String>) -> Option<Self> {
        let s = raw.into();
        if s.is_empty() || s.bytes().any(|b| b < 32 || b == 127) {
            return None;
        }
        Some(Self(s))
    }

    /// Borrow the canonical ledger run key string.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for RunId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<M1RunId> for RunId {
    fn from(id: M1RunId) -> Self {
        Self(id.as_str().to_owned())
    }
}

/// One episode outcome bound to a specific recorded ledger run, world address, and trace digest (`RC2-06`).
#[derive(Debug, Clone, PartialEq)]
pub struct RecordedEpisode {
    pub run: RunId,
    pub world: WorldAddress,
    pub trace_digest: Blake3,
    pub outcome: EpisodeOutcome,
}

/// One task row of ledger-backed [`RecordedEpisode`] rows inside a [`RecordedScorecard`].
#[derive(Debug, Clone, PartialEq)]
pub struct RecordedTaskRow {
    pub task_name: String,
    pub split: SplitPartition,
    pub episodes: Vec<RecordedEpisode>,
}

/// One task row inside an Arena scorecard.
#[derive(Debug, Clone, PartialEq)]
pub struct ScorecardRow {
    pub task_name: String,
    pub split: SplitPartition,
    pub summary: TaskMetricsSummary,
}

/// Canonical Arena battery scorecard strictly preserving infeasible cells in every denominator
/// (`INV-ARENA-03`) and carrying static `NoAuthorization` (`INV-SAFE-05`).
///
/// Built via [`Scorecard::build`] for display only; cannot cross the `Tested` doorway without
/// recorded ledger runs ([`RecordedScorecard`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Scorecard {
    pub battery_name: String,
    pub rows: Vec<ScorecardRow>,
    pub total_episodes: usize,
    pub total_passed: usize,
    pub total_infeasible: usize,
    pub aggregate_pass_rate: f64,
    pub tier_sensitive: bool,
    pub authorization: NoAuthorization,
}

impl Scorecard {
    /// Assemble a display scorecard from per-task episode lists, never dropping infeasible
    /// episodes from the denominator (`INV-ARENA-03`). Gives no evidence claim.
    #[must_use]
    pub fn build(
        battery_name: impl Into<String>,
        tasks: &[(&str, SplitPartition, &[EpisodeOutcome])],
        tier_sensitive: bool,
    ) -> Self {
        let mut rows = Vec::with_capacity(tasks.len());
        let mut total_episodes = 0usize;
        let mut total_passed = 0usize;
        let mut total_infeasible = 0usize;
        for &(name, split, eps) in tasks {
            let summary = summarize_task_metrics(eps);
            total_episodes += summary.total_episodes;
            total_passed += summary.passed;
            total_infeasible += summary.infeasible;
            rows.push(ScorecardRow {
                task_name: name.to_owned(),
                split,
                summary,
            });
        }
        let aggregate_pass_rate = if total_episodes == 0 {
            0.0
        } else {
            (total_passed as f64) / (total_episodes as f64)
        };
        Self {
            battery_name: battery_name.into(),
            rows,
            total_episodes,
            total_passed,
            total_infeasible,
            aggregate_pass_rate,
            tier_sensitive,
            authorization: NoAuthorization::VALUE,
        }
    }
}

/// Claimable Arena scorecard built exclusively from [`RecordedEpisode`] rows (`RC2-06`).
///
/// Pairs the denominator-preserving display [`Scorecard`] with the target `design_id`,
/// `controller_id`, and ordered recorded episode references required by the `Tested` doorway.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordedScorecard {
    scorecard: Scorecard,
    design_id: String,
    controller_id: String,
    tasks: Vec<RecordedTaskRow>,
}

impl RecordedScorecard {
    /// Assemble a claimable scorecard from per-task [`RecordedEpisode`] slices, preserving
    /// infeasible cells in every denominator (`INV-ARENA-03`).
    #[must_use]
    pub fn build(
        battery_name: impl Into<String>,
        design_id: impl Into<String>,
        controller_id: impl Into<String>,
        tasks: &[(&str, SplitPartition, &[RecordedEpisode])],
        tier_sensitive: bool,
    ) -> Self {
        let outcome_vecs: Vec<Vec<EpisodeOutcome>> = tasks
            .iter()
            .map(|&(_, _, eps)| eps.iter().map(|ep| ep.outcome).collect())
            .collect();
        let display_tasks: Vec<(&str, SplitPartition, &[EpisodeOutcome])> = tasks
            .iter()
            .zip(outcome_vecs.iter())
            .map(|(&(name, split, _), outs)| (name, split, outs.as_slice()))
            .collect();
        let scorecard = Scorecard::build(battery_name, &display_tasks, tier_sensitive);
        let recorded_tasks = tasks
            .iter()
            .map(|&(name, split, eps)| RecordedTaskRow {
                task_name: name.to_owned(),
                split,
                episodes: eps.to_vec(),
            })
            .collect();
        Self {
            scorecard,
            design_id: design_id.into(),
            controller_id: controller_id.into(),
            tasks: recorded_tasks,
        }
    }

    #[must_use]
    pub const fn scorecard(&self) -> &Scorecard {
        &self.scorecard
    }

    #[must_use]
    pub fn into_scorecard(self) -> Scorecard {
        self.scorecard
    }

    #[must_use]
    pub fn design_id(&self) -> &str {
        &self.design_id
    }

    #[must_use]
    pub fn controller_id(&self) -> &str {
        &self.controller_id
    }

    #[must_use]
    pub fn tasks(&self) -> &[RecordedTaskRow] {
        &self.tasks
    }

    /// Iterate over every recorded episode in deterministic `(task_name, row_index, episode)` order.
    pub fn recorded_episodes(&self) -> impl Iterator<Item = (&str, usize, &RecordedEpisode)> {
        self.tasks.iter().flat_map(|row| {
            row.episodes
                .iter()
                .enumerate()
                .map(move |(idx, ep)| (row.task_name.as_str(), idx, ep))
        })
    }
}
