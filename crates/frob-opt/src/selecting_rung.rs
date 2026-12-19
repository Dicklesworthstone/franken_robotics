//! Selecting-rung winner-containment and regret retention checks (`N23b-35:cx-511`).

use std::cmp::Ordering;

use frob_core::auth::NoAuthorization;

/// Outcome of auditing a selecting rung at retention cut `k`.
#[derive(Debug, Clone, PartialEq)]
pub struct RungSelectionVerdict {
    pub accepted: bool,
    pub kendall_tau: f64,
    pub winner_contained: bool,
    pub retained_regret: f64,
    pub true_winner_predicted_rank: usize,
    pub refusal_reason: Option<&'static str>,
    pub no_auth: NoAuthorization,
}

/// Compute exact Kendall rank correlation `tau-a` between two score slices (higher is better).
#[must_use]
pub fn kendall_tau(true_scores: &[f64], predicted_scores: &[f64]) -> Option<f64> {
    let n = true_scores.len();
    if n < 2
        || predicted_scores.len() != n
        || true_scores.iter().any(|v| !v.is_finite())
        || predicted_scores.iter().any(|v| !v.is_finite())
    {
        return None;
    }
    let mut concordant = 0_i64;
    let mut discordant = 0_i64;
    for i in 0..n {
        for j in (i + 1)..n {
            match (
                true_scores[i].partial_cmp(&true_scores[j]),
                predicted_scores[i].partial_cmp(&predicted_scores[j]),
            ) {
                (Some(Ordering::Equal), _) | (_, Some(Ordering::Equal)) | (None, _) | (_, None) => {
                }
                (Some(a), Some(b)) if a == b => concordant += 1,
                _ => discordant += 1,
            }
        }
    }
    let pairs = (n * (n - 1) / 2) as f64;
    Some((concordant - discordant) as f64 / pairs)
}

/// Audit a selecting rung retaining top `k` designs by `predicted_scores` against `true_scores`
/// (higher is better).
///
/// Enforces ALL three gates simultaneously (`GATE-CORTEX-21`, `N23b-35:cx-511`):
/// 1. `kendall_tau >= min_tau`
/// 2. True #1 design is contained inside the retained top `k` (`winner_contained`)
/// 3. Regret `(true_best - best_retained_true) <= max_regret`
#[must_use]
pub fn winner_check(
    true_scores: &[f64],
    predicted_scores: &[f64],
    k: usize,
    min_tau: f64,
    max_regret: f64,
) -> Option<RungSelectionVerdict> {
    let n = true_scores.len();
    if k == 0 || k > n || !min_tau.is_finite() || !max_regret.is_finite() || max_regret < 0.0 {
        return None;
    }
    let tau = kendall_tau(true_scores, predicted_scores)?;

    let mut true_order: Vec<usize> = (0..n).collect();
    true_order.sort_by(|&a, &b| {
        true_scores[b]
            .total_cmp(&true_scores[a])
            .then_with(|| a.cmp(&b))
    });
    let true_best = true_scores[true_order[0]];

    // Break predicted-score ties conservatively (lowest true score ranked first) so an
    // uninformative flat/tied predictor cannot pass by index-order luck at the retention cut.
    let mut pred_order: Vec<usize> = (0..n).collect();
    pred_order.sort_by(|&a, &b| {
        predicted_scores[b]
            .total_cmp(&predicted_scores[a])
            .then_with(|| true_scores[a].total_cmp(&true_scores[b]))
            .then_with(|| a.cmp(&b))
    });

    // Any design achieving `true_best` is a true winner; report the best (1-based) predicted rank
    // among true winners under the conservative tie ordering.
    let true_winner_predicted_rank = pred_order
        .iter()
        .position(|&idx| true_scores[idx] == true_best)
        .map_or(n, |pos| pos + 1);
    let retained = &pred_order[..k];
    let winner_contained = retained.iter().any(|&idx| true_scores[idx] == true_best);

    let best_retained_true = retained
        .iter()
        .map(|&idx| true_scores[idx])
        .fold(f64::NEG_INFINITY, f64::max);
    let retained_regret = (true_best - best_retained_true).max(0.0);

    let refusal_reason = if tau < min_tau {
        Some("kendall-tau-below-threshold")
    } else if !winner_contained {
        Some("winner-not-contained-in-retained-cut")
    } else if retained_regret > max_regret {
        Some("retained-regret-exceeds-bound")
    } else {
        None
    };

    Some(RungSelectionVerdict {
        accepted: refusal_reason.is_none(),
        kendall_tau: tau,
        winner_contained,
        retained_regret,
        true_winner_predicted_rank,
        refusal_reason,
        no_auth: NoAuthorization::VALUE,
    })
}
