#![forbid(unsafe_code)]

//! Lever M7: CRN-paired Waudby-Smith–Ramdas ONS Betting E-Process + Giles 2-Level MLMC
//! Control Variates with Online `rho^2 < 0.50` Tier-Sensitive Reversion & `--fixed-n` Fallback
//! (`RCB-07D`, `ADR-ARENA-07`).
//!
//! Determinism class D0; zero `unsafe`; zero `serde`; zero stdout/stderr (L-7).

/// Minimum squared correlation `rho^2` required to retain a fast-tier control variate (`RCB-07D` AC4).
pub const MIN_MLMC_RHO_SQUARED: f64 = 0.50;

/// Anytime-valid stopping verdict of the ONS betting e-process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EProcessVerdict {
    /// Null hypothesis `E[X] <= mu_0` rejected by Ville's inequality (`wealth >= 1 / alpha`).
    RejectedNull,
    /// Evidence insufficient so far; continue sampling or report inconclusive at horizon.
    Continue,
}

/// Waudby-Smith–Ramdas Online Newton Step (ONS) bounded betting e-process for
/// `[0, 1]`-bounded paired advantage observations (`mu_0 = 0.5` for paired win rate).
#[derive(Debug, Clone, PartialEq)]
pub struct OnsBettingEProcess {
    alpha: f64,
    mu0: f64,
    wealth: f64,
    max_wealth: f64,
    lambda: f64,
    grad_sq_sum: f64,
    steps: usize,
}

impl OnsBettingEProcess {
    /// Create a new ONS betting e-process testing `H0: E[X] <= mu0` at significance `alpha`.
    pub fn new(alpha: f64, mu0: f64) -> Option<Self> {
        if !alpha.is_finite()
            || alpha <= 0.0
            || alpha >= 1.0
            || !(1.0 / alpha).is_finite()
            || !mu0.is_finite()
            || mu0 <= 0.0
            || mu0 >= 1.0
        {
            return None;
        }
        Some(Self {
            alpha,
            mu0,
            wealth: 1.0,
            max_wealth: 1.0,
            lambda: 0.0,
            grad_sq_sum: 1.0,
            steps: 0,
        })
    }

    /// Observe one bounded sample `x in [0, 1]` (predictable bet `lambda_t` chosen BEFORE seeing `x`).
    pub fn update(&mut self, x: f64) -> Option<EProcessVerdict> {
        if !x.is_finite() || !(0.0..=1.0).contains(&x) {
            return None;
        }
        let diff = x - self.mu0;
        let factor = 1.0 + self.lambda * diff;
        if !factor.is_finite() || factor <= 0.0 {
            self.wealth = 0.0;
        } else {
            // A long winning streak can exceed binary64 before eval.compare
            // reaches its horizon. Capping each payout can only reduce the
            // conditional expectation. Every admitted rejection threshold
            // fits in f64, so the first crossing is unchanged.
            self.wealth = (self.wealth * factor).min(f64::MAX);
            if self.wealth > self.max_wealth {
                self.max_wealth = self.wealth;
            }
        }

        // Predictable ONS update for next step's bet `lambda_{t+1}` bounded safely inside `[0, 0.5 / mu0]`
        let denom = (1.0 + self.lambda * diff).max(1e-6);
        let z = diff / denom;
        self.grad_sq_sum += z * z;
        let step = (2.0 / (2.0 - 2.0_f64.ln())) * (z / self.grad_sq_sum);
        let lambda_cap = (0.5 / self.mu0).min(0.75);
        self.lambda = (self.lambda + step).clamp(0.0, lambda_cap);
        self.steps += 1;

        if self.max_wealth >= 1.0 / self.alpha {
            Some(EProcessVerdict::RejectedNull)
        } else {
            Some(EProcessVerdict::Continue)
        }
    }

    /// Current wealth, a conservative lower bound after a payout exceeds `f64::MAX`.
    #[must_use]
    pub const fn wealth(&self) -> f64 {
        self.wealth
    }

    /// Running maximum, reported as `f64::MAX` when the exact peak exceeds it.
    #[must_use]
    pub const fn max_wealth(&self) -> f64 {
        self.max_wealth
    }

    #[must_use]
    pub const fn steps(&self) -> usize {
        self.steps
    }
}

/// Scorecard tag emitted by Giles 2-level MLMC control variate estimation (`RCB-07D` AC4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MlmcScorecardTag {
    /// Fast tier correlated (`rho^2 >= 0.50`); 2-level MLMC variance reduction active.
    MlmcActive,
    /// Online correlation guard triggered (`rho^2 < 0.50`): fast CV dropped, reverted to pure referee.
    TierSensitive,
    /// Fixed-N fallback mode requested explicitly.
    FixedNFallback,
}

/// Output summary of 2-level MLMC estimation (`Y_ref` paired with `Y_fast` on `m` shared seeds,
/// plus `n_fast` extra fast-tier evaluations).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MlmcEstimate {
    pub estimate: f64,
    pub rho_squared: f64,
    pub beta_cv: f64,
    pub tag: MlmcScorecardTag,
}

fn safe_mean(xs: &[f64]) -> Option<f64> {
    if xs.is_empty() {
        return None;
    }
    let inv_n = 1.0 / (xs.len() as f64);
    let mut acc = 0.0f64;
    for &x in xs {
        if !x.is_finite() {
            return None;
        }
        acc += x * inv_n;
    }
    acc.is_finite().then_some(acc)
}

/// Compute Giles 2-level MLMC / control-variate estimate with automatic `rho^2 < 0.50`
/// online guard (`RCB-07D` AC3/AC4).
///
/// When `rho^2 < 0.50` (e.g., biased or uncorrelated fast tier), automatically drops the
/// fast control variate and returns the unbiased pure-referee mean tagged `TierSensitive`.
#[must_use]
pub fn estimate_mlmc_two_level(
    paired_ref: &[f64],
    paired_fast: &[f64],
    extra_fast: &[f64],
    force_fixed_n: bool,
) -> Option<MlmcEstimate> {
    let m = paired_ref.len();
    if m < 2 || m != paired_fast.len() {
        return None;
    }
    if paired_ref
        .iter()
        .chain(paired_fast.iter())
        .chain(extra_fast.iter())
        .any(|v| !v.is_finite())
    {
        return None;
    }

    let mean_ref = safe_mean(paired_ref)?;
    let mean_fast_paired = safe_mean(paired_fast)?;

    if force_fixed_n {
        return Some(MlmcEstimate {
            estimate: mean_ref,
            rho_squared: 0.0,
            beta_cv: 0.0,
            tag: MlmcScorecardTag::FixedNFallback,
        });
    }

    // Scale-invariant half-shifted deviations avoid sum/square overflow on extreme finite inputs
    // so `rho_squared` can never turn into `NaN` and bypass the `TierSensitive` guard.
    let half_mr = 0.5 * mean_ref;
    let half_mf = 0.5 * mean_fast_paired;
    let scale_r = paired_ref
        .iter()
        .map(|&r| (0.5 * r - half_mr).abs())
        .fold(0.0_f64, f64::max);
    let scale_f = paired_fast
        .iter()
        .map(|&f| (0.5 * f - half_mf).abs())
        .fold(0.0_f64, f64::max);

    let (rho_squared, beta_cv) =
        if scale_r.is_finite() && scale_f.is_finite() && scale_r > 1e-18 && scale_f > 1e-18 {
            let mut u_cov = 0.0f64;
            let mut u_var_r = 0.0f64;
            let mut u_var_f = 0.0f64;
            for (&r, &f) in paired_ref.iter().zip(paired_fast.iter()) {
                let ur = (0.5 * r - half_mr) / scale_r;
                let uf = (0.5 * f - half_mf) / scale_f;
                u_cov += ur * uf;
                u_var_r += ur * ur;
                u_var_f += uf * uf;
            }
            if u_var_r > 1e-18 && u_var_f > 1e-18 {
                let raw_r2 = (u_cov * u_cov) / (u_var_r * u_var_f);
                let r2 = if raw_r2.is_finite() {
                    raw_r2.clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let beta = (u_cov / u_var_f) * (scale_r / scale_f);
                (r2, beta)
            } else {
                (0.0, 0.0)
            }
        } else {
            (0.0, 0.0)
        };

    if !rho_squared.is_finite()
        || rho_squared < MIN_MLMC_RHO_SQUARED
        || extra_fast.is_empty()
        || !beta_cv.is_finite()
    {
        return Some(MlmcEstimate {
            estimate: mean_ref,
            rho_squared: if rho_squared.is_finite() {
                rho_squared
            } else {
                0.0
            },
            beta_cv: 0.0,
            tag: MlmcScorecardTag::TierSensitive,
        });
    }

    let total_fast_count = m + extra_fast.len();
    let inv_total = 1.0 / (total_fast_count as f64);
    let mean_fast_all: f64 = paired_fast
        .iter()
        .chain(extra_fast.iter())
        .map(|&x| x * inv_total)
        .sum();
    let delta_fast = mean_fast_all - mean_fast_paired;
    let estimate = mean_ref + beta_cv * delta_fast;
    if !mean_fast_all.is_finite() || !delta_fast.is_finite() || !estimate.is_finite() {
        return Some(MlmcEstimate {
            estimate: mean_ref,
            rho_squared,
            beta_cv: 0.0,
            tag: MlmcScorecardTag::TierSensitive,
        });
    }

    Some(MlmcEstimate {
        estimate,
        rho_squared,
        beta_cv,
        tag: MlmcScorecardTag::MlmcActive,
    })
}
