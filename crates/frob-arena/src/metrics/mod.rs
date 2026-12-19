//! Metric definitions, verdict rates, censored time-to-verdict, and quantile estimators
//! (`N24a-17`..`N24a-22`, `RCB-07D`).

use frob_spec::VerdictKind;

/// One episode outcome contributing to an Arena task metric summary.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EpisodeOutcome {
    pub verdict: VerdictKind,
    /// Robustness margin (`>= 0` on Pass, `< 0` on Fail, `None` on Infeasible).
    pub margin: Option<f64>,
    /// Observed wall/sim time to verdict in seconds (right-censored when `censored == true`).
    pub time_to_verdict_s: f64,
    pub censored: bool,
}

/// Aggregated Arena metrics strictly preserving infeasible cells in the denominator (`INV-ARENA-03`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TaskMetricsSummary {
    pub total_episodes: usize,
    pub passed: usize,
    pub failed: usize,
    pub infeasible: usize,
    pub pass_rate: f64,
    pub worst_margin: Option<f64>,
    pub p50_time_s: f64,
    pub p95_time_s: f64,
    pub censored_count: usize,
}

/// Compute exact denominator-preserving metrics and deterministic empirical quantiles (`D0/D1`).
#[must_use]
pub fn summarize_task_metrics(episodes: &[EpisodeOutcome]) -> TaskMetricsSummary {
    let total = episodes.len();
    let mut passed = 0usize;
    let mut failed = 0usize;
    let mut infeasible = 0usize;
    let mut worst_margin: Option<f64> = None;
    let mut censored_count = 0usize;
    let mut times: Vec<f64> = Vec::with_capacity(total);

    for ep in episodes {
        match ep.verdict {
            VerdictKind::Pass => passed += 1,
            VerdictKind::Fail => failed += 1,
            VerdictKind::Infeasible => infeasible += 1,
        }
        if let Some(m) = ep.margin
            && m.is_finite()
        {
            worst_margin = Some(match worst_margin {
                Some(cur) => cur.min(m),
                None => m,
            });
        }
        if ep.censored {
            censored_count += 1;
        }
        if ep.time_to_verdict_s.is_finite() {
            times.push(ep.time_to_verdict_s.max(0.0));
        }
    }
    times.sort_by(f64::total_cmp);

    let pass_rate = if total == 0 {
        0.0
    } else {
        (passed as f64) / (total as f64)
    };
    TaskMetricsSummary {
        total_episodes: total,
        passed,
        failed,
        infeasible,
        pass_rate,
        worst_margin,
        p50_time_s: empirical_quantile(&times, 0.50),
        p95_time_s: empirical_quantile(&times, 0.95),
        censored_count,
    }
}

/// Nearest-rank upper empirical quantile over a sorted non-empty slice (`0.0` if empty).
#[must_use]
pub fn empirical_quantile(sorted: &[f64], q: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    if !q.is_finite() {
        return f64::NAN;
    }
    let clamped = q.clamp(0.0, 1.0);
    let idx = ((clamped * (sorted.len() as f64)).ceil() as usize)
        .saturating_sub(1)
        .min(sorted.len() - 1);
    sorted[idx]
}
