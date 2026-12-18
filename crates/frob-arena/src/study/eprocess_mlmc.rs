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
            self.wealth *= factor;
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

    #[must_use]
    pub const fn wealth(&self) -> f64 {
        self.wealth
    }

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

    let mean_ref = paired_ref.iter().sum::<f64>() / (m as f64);
    let mean_fast_paired = paired_fast.iter().sum::<f64>() / (m as f64);

    if force_fixed_n {
        return Some(MlmcEstimate {
            estimate: mean_ref,
            rho_squared: 0.0,
            beta_cv: 0.0,
            tag: MlmcScorecardTag::FixedNFallback,
        });
    }

    let mut cov = 0.0f64;
    let mut var_ref = 0.0f64;
    let mut var_fast = 0.0f64;
    for (&r, &f) in paired_ref.iter().zip(paired_fast.iter()) {
        let dr = r - mean_ref;
        let df = f - mean_fast_paired;
        cov += dr * df;
        var_ref += dr * dr;
        var_fast += df * df;
    }

    let rho_squared = if var_ref > 1e-18 && var_fast > 1e-18 {
        ((cov * cov) / (var_ref * var_fast)).clamp(0.0, 1.0)
    } else {
        0.0
    };

    if rho_squared < MIN_MLMC_RHO_SQUARED || extra_fast.is_empty() {
        return Some(MlmcEstimate {
            estimate: mean_ref,
            rho_squared,
            beta_cv: 0.0,
            tag: MlmcScorecardTag::TierSensitive,
        });
    }

    let beta_cv = cov / var_fast;
    let total_fast_count = m + extra_fast.len();
    let mean_fast_all = (paired_fast.iter().sum::<f64>() + extra_fast.iter().sum::<f64>())
        / (total_fast_count as f64);
    let estimate = mean_ref + beta_cv * (mean_fast_all - mean_fast_paired);

    Some(MlmcEstimate {
        estimate,
        rho_squared,
        beta_cv,
        tag: MlmcScorecardTag::MlmcActive,
    })
}
