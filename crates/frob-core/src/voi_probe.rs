#![deny(unsafe_code)]

//! Bayesian Value-of-Information (`VOI(E) / c(E)`) probe ranker with strict
//! particle-budget capping and deterministic minimax-regret fallback (`RCB-14`,
//! Lever M17, `GALAXY-BRAIN.md` §1–§7).
//!
//! Computes `VOI(E) = E_E[max_a U(a | x, E)] - max_a U(a | x)` over a finite
//! posterior particle grid (`<= 256` particles by default), ranking candidate
//! experiments/probes by `VOI(E) / cost_s`. When particle count exceeds
//! `budget.max_particles` or the prior is underspecified/degenerate, deterministically
//! falls back to `VoiMode::MinimaxRegretFallback`.
//!
//! Determinism class D0; zero `unsafe`; zero `serde`; zero stdout/stderr (rule L-7).

/// Execution mode recorded on every [`VoiRankingReport`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VoiMode {
    ExactBayesQuadrature,
    MinimaxRegretFallback,
}

impl VoiMode {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ExactBayesQuadrature => "exact-bayes-quadrature",
            Self::MinimaxRegretFallback => "minimax-regret-fallback",
        }
    }
}

/// Hard compute cap for VOI quadrature (`<= 256` particles, `<= 50 ms`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VoiBudget {
    pub max_particles: usize,
    pub max_wall_ms: u64,
}

impl Default for VoiBudget {
    fn default() -> Self {
        Self {
            max_particles: 256,
            max_wall_ms: 50,
        }
    }
}

/// One candidate information-gathering probe `E`.
#[derive(Debug, Clone, PartialEq)]
pub struct ProbeCandidate {
    pub probe_id: String,
    pub command: String,
    /// Wall-clock or monetary cost `c(E) > 0`.
    pub cost_s: f64,
    /// Discretized observation bucket index for each posterior particle `0..M`.
    /// Particles sharing the same bucket ID are indistinguishable under probe `E`.
    pub particle_obs_buckets: Vec<u32>,
}

/// Ranked probe score emitted by [`rank_probes`].
#[derive(Debug, Clone, PartialEq)]
pub struct RankedProbe {
    pub probe_id: String,
    pub command: String,
    pub voi: f64,
    pub cost_s: f64,
    pub voi_per_cost: f64,
}

/// Complete deterministic VOI ranking report (`frob.voi-ranking/1`).
#[derive(Debug, Clone, PartialEq)]
pub struct VoiRankingReport {
    pub schema: String,
    pub voi_mode: VoiMode,
    pub fallback_reason: Option<String>,
    pub prior_best_utility: f64,
    pub ranked: Vec<RankedProbe>,
}

/// Rank candidate probes by `VOI(E) / c(E)`.
///
/// - `prior_weights`: length-`M` particle prior weights (must be finite, non-negative, positive sum).
/// - `utility_by_action`: slice of actions, where `utility_by_action[a][m]` is `U(a | x_m)`.
/// - `probes`: candidate experiments/probes.
/// - `budget`: particle cap (`<= 256`). Overflow or invalid prior triggers `MinimaxRegretFallback`.
#[must_use]
pub fn rank_probes(
    prior_weights: &[f64],
    utility_by_action: &[Vec<f64>],
    probes: &[ProbeCandidate],
    budget: VoiBudget,
) -> VoiRankingReport {
    let m = prior_weights.len();
    let mut fallback_reason: Option<String> = None;

    if m == 0 || utility_by_action.is_empty() {
        fallback_reason = Some("underspecified-prior-or-actions".to_owned());
    } else if m > budget.max_particles {
        fallback_reason = Some(format!(
            "particle-budget-exceeded: {m} > {}",
            budget.max_particles
        ));
    } else if utility_by_action
        .iter()
        .any(|u| u.len() != m || u.iter().any(|v| !v.is_finite()))
    {
        fallback_reason = Some("malformed-utility-matrix".to_owned());
    }

    let weight_sum: f64 = prior_weights.iter().copied().sum();
    let weights_valid = fallback_reason.is_none()
        && weight_sum.is_finite()
        && weight_sum > 0.0
        && prior_weights.iter().all(|w| w.is_finite() && *w >= 0.0);
    if fallback_reason.is_none() && !weights_valid {
        fallback_reason = Some("degenerate-prior-weights".to_owned());
    }

    if let Some(reason) = fallback_reason {
        return build_minimax_fallback(utility_by_action, probes, reason);
    }

    // Normalize prior weights
    let probs: Vec<f64> = prior_weights.iter().map(|&w| w / weight_sum).collect();

    // Baseline max_a E[U(a | x)]
    let mut prior_best = f64::NEG_INFINITY;
    for action_u in utility_by_action {
        let ev: f64 = probs
            .iter()
            .zip(action_u.iter())
            .map(|(&p, &u)| p * u)
            .sum();
        if !ev.is_finite() {
            return build_minimax_fallback(
                utility_by_action,
                probes,
                "non-finite-expected-utility".to_owned(),
            );
        }
        if ev > prior_best {
            prior_best = ev;
        }
    }

    let mut ranked = Vec::with_capacity(probes.len());
    for p in probes {
        let cost = if p.cost_s.is_finite() && p.cost_s > 0.0 {
            p.cost_s
        } else {
            1.0
        };
        let voi = if p.particle_obs_buckets.len() != m {
            0.0
        } else {
            // Group particles by observation bucket ID deterministically via BTreeMap
            let mut buckets: std::collections::BTreeMap<u32, Vec<usize>> =
                std::collections::BTreeMap::new();
            for (idx, &b) in p.particle_obs_buckets.iter().enumerate() {
                buckets.entry(b).or_default().push(idx);
            }
            let mut post_ev = 0.0f64;
            let mut overflowed = false;
            for indices in buckets.values() {
                let mut best_bucket_weighted = f64::NEG_INFINITY;
                for action_u in utility_by_action {
                    let mut weighted_u = 0.0f64;
                    for &idx in indices {
                        if let (Some(&pr), Some(&u)) = (probs.get(idx), action_u.get(idx)) {
                            weighted_u += pr * u;
                        }
                    }
                    if !weighted_u.is_finite() {
                        overflowed = true;
                        break;
                    }
                    if weighted_u > best_bucket_weighted {
                        best_bucket_weighted = weighted_u;
                    }
                }
                if overflowed {
                    break;
                }
                if best_bucket_weighted.is_finite() {
                    post_ev += best_bucket_weighted;
                }
            }
            if overflowed || !post_ev.is_finite() {
                return build_minimax_fallback(
                    utility_by_action,
                    probes,
                    "non-finite-posterior-utility".to_owned(),
                );
            }
            let raw_voi = post_ev - prior_best;
            if raw_voi.is_finite() {
                raw_voi.max(0.0)
            } else {
                return build_minimax_fallback(
                    utility_by_action,
                    probes,
                    "non-finite-voi-difference".to_owned(),
                );
            }
        };
        let voi_per_cost = safe_ratio(voi, cost);
        ranked.push(RankedProbe {
            probe_id: p.probe_id.clone(),
            command: p.command.clone(),
            voi,
            cost_s: cost,
            voi_per_cost,
        });
    }
    sort_ranked(&mut ranked);

    VoiRankingReport {
        schema: "frob.voi-ranking/1".to_owned(),
        voi_mode: VoiMode::ExactBayesQuadrature,
        fallback_reason: None,
        prior_best_utility: prior_best,
        ranked,
    }
}

fn build_minimax_fallback(
    utility_by_action: &[Vec<f64>],
    probes: &[ProbeCandidate],
    reason: String,
) -> VoiRankingReport {
    let mut ranked = Vec::with_capacity(probes.len());
    // Minimax regret fallback: score each probe by worst-case regret reduction proxy
    // (distinct observation partitions capped by uniform action spread) / cost.
    let spread = compute_action_spread(utility_by_action);
    for p in probes {
        let cost = if p.cost_s.is_finite() && p.cost_s > 0.0 {
            p.cost_s
        } else {
            1.0
        };
        let distinct = count_distinct_u32(&p.particle_obs_buckets);
        let frac = if p.particle_obs_buckets.is_empty() {
            0.0
        } else {
            (distinct as f64) / (p.particle_obs_buckets.len() as f64)
        };
        let regret_score = spread * frac;
        ranked.push(RankedProbe {
            probe_id: p.probe_id.clone(),
            command: p.command.clone(),
            voi: regret_score,
            cost_s: cost,
            voi_per_cost: safe_ratio(regret_score, cost),
        });
    }
    sort_ranked(&mut ranked);
    VoiRankingReport {
        schema: "frob.voi-ranking/1".to_owned(),
        voi_mode: VoiMode::MinimaxRegretFallback,
        fallback_reason: Some(reason),
        prior_best_utility: 0.0,
        ranked,
    }
}

fn safe_ratio(num: f64, den: f64) -> f64 {
    if !num.is_finite() || num <= 0.0 || !den.is_finite() || den <= 0.0 {
        return 0.0;
    }
    let ratio = num / den;
    if ratio.is_finite() { ratio } else { f64::MAX }
}

fn sort_ranked(ranked: &mut [RankedProbe]) {
    ranked.sort_by(|a, b| {
        b.voi_per_cost
            .total_cmp(&a.voi_per_cost)
            .then_with(|| a.probe_id.cmp(&b.probe_id))
    });
}

fn count_distinct_u32(xs: &[u32]) -> usize {
    let mut set = std::collections::BTreeSet::new();
    for &x in xs {
        set.insert(x);
    }
    set.len()
}

fn compute_action_spread(utility_by_action: &[Vec<f64>]) -> f64 {
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for row in utility_by_action {
        for &v in row {
            if v.is_finite() {
                if v < lo {
                    lo = v;
                }
                if v > hi {
                    hi = v;
                }
            }
        }
    }
    if lo.is_finite() && hi.is_finite() && hi >= lo && (hi - lo).is_finite() {
        hi - lo
    } else {
        1.0
    }
}
