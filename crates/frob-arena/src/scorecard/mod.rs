//! Scorecards, task batteries, and denominator accounting preserving infeasible cells
//! (`ADR-ARENA-09`, `INV-ARENA-03`, `N24a-17`..`N24a-22`, `RCB-07D`).

use frob_core::auth::NoAuthorization;

use crate::metrics::{EpisodeOutcome, TaskMetricsSummary, summarize_task_metrics};
use crate::registry::SplitPartition;

/// One task row inside an Arena scorecard.
#[derive(Debug, Clone, PartialEq)]
pub struct ScorecardRow {
    pub task_name: String,
    pub split: SplitPartition,
    pub summary: TaskMetricsSummary,
}

/// Canonical Arena battery scorecard strictly preserving infeasible cells in every denominator
/// (`INV-ARENA-03`) and carrying static `NoAuthorization` (`INV-SAFE-05`).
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
    /// Assemble a scorecard from per-task episode lists, never dropping infeasible episodes
    /// from the denominator (`INV-ARENA-03`).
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
