//! Warm-started Log-Domain (`log-sum-exp`) Sinkhorn-Knopp Schrödinger-Bridge Safe Policy
//! Morphing (`RCB-19`, Lever M18).
//!
//! Operates strictly in log-space (`u`, `v` dual potentials) so entropic regularization down to
//! `eps = 1e-3` never underflows IEEE-754 `f64` to `0.0 / 0.0 = NaN`. Whenever iteration budget
//! `max_iters` is exhausted before marginal tolerance is satisfied (e.g., `K = 1` negative control),
//! fails closed with [`MorphOutcome::CbfSafeStopFallback`] (`cbf-safe-stop-fallback`).

/// Configuration for warm-started log-domain Sinkhorn-Knopp Schrödinger-Bridge morphing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MorphPolicyConfig {
    /// Entropic regularization temperature `eps > 0` (tested down to `1e-3`).
    pub eps: f64,
    /// Hard iteration budget `K` (`<= 32` typical).
    pub max_iters: usize,
    /// Target L1 marginal conservation tolerance.
    pub marginal_tol: f64,
}

impl Default for MorphPolicyConfig {
    fn default() -> Self {
        Self {
            eps: 1e-3,
            max_iters: 32,
            marginal_tol: 1e-6,
        }
    }
}

/// Result of log-domain Schrödinger-Bridge policy morphing (`RCB-19`).
#[derive(Debug, Clone, PartialEq)]
pub enum MorphOutcome {
    /// Converged within `K <= max_iters` with finite log-domain plan conserving marginals.
    Converged {
        /// Row-major `n x m` doubly-stochastic transport plan `P`.
        plan: Vec<f64>,
        rows: usize,
        cols: usize,
        iterations: usize,
        marginal_error: f64,
        dual_f: Vec<f64>,
        dual_g: Vec<f64>,
    },
    /// Budget exhausted or invalid inputs -> fail-closed safe-stop fallback (`cbf-safe-stop-fallback`).
    CbfSafeStopFallback {
        reason: String,
        iterations: usize,
        marginal_error: f64,
    },
}

fn log_sum_exp(xs: &[f64]) -> f64 {
    let mut m = f64::NEG_INFINITY;
    for &x in xs {
        if x.is_nan() {
            return f64::NAN;
        }
        if x > m {
            m = x;
        }
    }
    if !m.is_finite() {
        return m;
    }
    let sum: f64 = xs.iter().map(|&x| (x - m).exp()).sum();
    m + sum.ln()
}

/// Compute the entropic optimal-transport Schrödinger-Bridge coupling between source policy
/// distribution `a` (`n`) and target policy distribution `b` (`m`) over row-major cost matrix `cost`
/// (`n * m`) strictly in log-domain (`log-sum-exp`).
///
/// Optional warm-start dual potentials `(warm_f, warm_g)` accelerate consecutive morph ticks.
#[must_use]
pub fn log_sinkhorn_morph(
    a: &[f64],
    b: &[f64],
    cost: &[f64],
    cfg: MorphPolicyConfig,
    warm_start: Option<(&[f64], &[f64])>,
) -> MorphOutcome {
    let n = a.len();
    let m = b.len();
    if n == 0
        || m == 0
        || n.checked_mul(m) != Some(cost.len())
        || !cfg.eps.is_finite()
        || cfg.eps <= 0.0
        || !cfg.marginal_tol.is_finite()
        || cfg.marginal_tol < 0.0
    {
        return MorphOutcome::CbfSafeStopFallback {
            reason:
                "cbf-safe-stop-fallback: invalid dimensions, non-positive eps, or invalid tolerance"
                    .to_owned(),
            iterations: 0,
            marginal_error: f64::INFINITY,
        };
    }
    if a.iter().any(|&v| !v.is_finite() || v <= 0.0)
        || b.iter().any(|&v| !v.is_finite() || v <= 0.0)
        || cost.iter().any(|&v| !v.is_finite())
    {
        return MorphOutcome::CbfSafeStopFallback {
            reason: "cbf-safe-stop-fallback: non-positive or non-finite marginal/cost".to_owned(),
            iterations: 0,
            marginal_error: f64::INFINITY,
        };
    }

    let sum_a: f64 = a.iter().sum();
    let sum_b: f64 = b.iter().sum();
    if !sum_a.is_finite() || sum_a <= 0.0 || !sum_b.is_finite() || sum_b <= 0.0 {
        return MorphOutcome::CbfSafeStopFallback {
            reason: "cbf-safe-stop-fallback: marginal normalization sum overflowed".to_owned(),
            iterations: 0,
            marginal_error: f64::INFINITY,
        };
    }
    let log_a: Vec<f64> = a.iter().map(|&v| (v / sum_a).ln()).collect();
    let log_b: Vec<f64> = b.iter().map(|&v| (v / sum_b).ln()).collect();
    if log_a.iter().any(|v| !v.is_finite()) || log_b.iter().any(|v| !v.is_finite()) {
        return MorphOutcome::CbfSafeStopFallback {
            reason: "cbf-safe-stop-fallback: non-finite log marginal underflow".to_owned(),
            iterations: 0,
            marginal_error: f64::INFINITY,
        };
    }

    // Subtract the constant minimum cost shift so Sinkhorn is exact and free of catastrophic
    // cancellation even when cost has a huge constant offset (e.g. C_0 = 1e13 at eps = 1e-3).
    let c_shift = cost.iter().copied().fold(f64::INFINITY, f64::min);
    let shifted_cost: Vec<f64> = cost.iter().map(|&c| c - c_shift).collect();
    if shifted_cost.iter().any(|v| !v.is_finite()) {
        return MorphOutcome::CbfSafeStopFallback {
            reason: "cbf-safe-stop-fallback: shifted cost range overflowed".to_owned(),
            iterations: 0,
            marginal_error: f64::INFINITY,
        };
    }

    let mut f = vec![0.0; n];
    let mut g = match warm_start {
        Some((_, wg)) if wg.len() == m && wg.iter().all(|v| v.is_finite()) => {
            // Center warm-start dual potential g (invariant under (f + s, g - s)) so shifted
            // warm-starts never lose precision in `(g[j] - shifted_cost) / eps`.
            let g_mean = wg.iter().sum::<f64>() / (m as f64);
            if g_mean.is_finite() {
                wg.iter().map(|&v| v - g_mean).collect()
            } else {
                vec![0.0; m]
            }
        }
        _ => vec![0.0; m],
    };

    let mut scratch_m = vec![0.0; m];
    let mut scratch_n = vec![0.0; n];
    let mut marginal_err = f64::INFINITY;
    let mut iters = 0;

    for iter in 0..cfg.max_iters {
        iters = iter + 1;
        // f_i = eps * log(a_i) - eps * logsumexp_j((g_j - C'_{ij}) / eps)
        for i in 0..n {
            for j in 0..m {
                scratch_m[j] = (g[j] - shifted_cost[i * m + j]) / cfg.eps;
            }
            f[i] = cfg.eps * (log_a[i] - log_sum_exp(&scratch_m));
        }
        // g_j = eps * log(b_j) - eps * logsumexp_i((f_i - C'_{ij}) / eps)
        for j in 0..m {
            for i in 0..n {
                scratch_n[i] = (f[i] - shifted_cost[i * m + j]) / cfg.eps;
            }
            g[j] = cfg.eps * (log_b[j] - log_sum_exp(&scratch_n));
        }

        // Compute L1 row & column marginal error cleanly in log-domain
        let mut row_err = 0.0;
        let mut col_sums = vec![0.0; m];
        for i in 0..n {
            let mut row_sum = 0.0;
            for j in 0..m {
                let p_ij = ((f[i] + g[j] - shifted_cost[i * m + j]) / cfg.eps).exp();
                row_sum += p_ij;
                col_sums[j] += p_ij;
            }
            row_err += (row_sum - a[i] / sum_a).abs();
        }
        let col_err: f64 = col_sums
            .iter()
            .enumerate()
            .map(|(j, &cs)| (cs - b[j] / sum_b).abs())
            .sum();
        marginal_err = if !row_err.is_finite() || !col_err.is_finite() {
            f64::NAN
        } else {
            row_err.max(col_err)
        };

        if marginal_err.is_finite()
            && marginal_err <= cfg.marginal_tol
            && f.iter().all(|v| v.is_finite())
            && g.iter().all(|v| v.is_finite())
        {
            let mut plan = Vec::with_capacity(n * m);
            for i in 0..n {
                for j in 0..m {
                    plan.push(((f[i] + g[j] - shifted_cost[i * m + j]) / cfg.eps).exp());
                }
            }
            let dual_f: Vec<f64> = f.iter().map(|&v| v + c_shift).collect();
            if plan.iter().all(|v| v.is_finite() && *v >= 0.0)
                && dual_f.iter().all(|v| v.is_finite())
            {
                return MorphOutcome::Converged {
                    plan,
                    rows: n,
                    cols: m,
                    iterations: iters,
                    marginal_error: marginal_err,
                    dual_f,
                    dual_g: g,
                };
            }
        }
    }

    MorphOutcome::CbfSafeStopFallback {
        reason: format!(
            "cbf-safe-stop-fallback: Sinkhorn did not converge within K={} (err={marginal_err:e})",
            cfg.max_iters
        ),
        iterations: iters,
        marginal_error: marginal_err,
    }
}
