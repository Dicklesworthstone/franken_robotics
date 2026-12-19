#![forbid(unsafe_code)]

//! Lever M16: Foster–Stine Online Alpha-Investing FDR Control with Bonferroni–Holm Fallback
//! (`RCB-18` AC3).
//!
//! Maintains online alpha-wealth `W_t >= 0` across sequential gate hypotheses so that
//! expected false discovery rate stays bounded `<= q`, with deterministic Bonferroni–Holm
//! batch fallback whenever wealth is exhausted.
//! Determinism class D0; zero `unsafe`; zero `serde`; zero stdout/stderr (L-7).

/// Online Alpha-Investing FDR controller (`Foster & Stine 2008`).
#[derive(Debug, Clone, PartialEq)]
pub struct AlphaInvestingController {
    target_fdr_q: f64,
    wealth: f64,
    reward_psi: f64,
    tests_seen: usize,
    rejections: usize,
    exhausted_fallback_active: bool,
}

/// Single-gate decision emitted by [`AlphaInvestingController::test_pvalue`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OnlineFdrDecision {
    pub rejected: bool,
    pub alpha_spent: f64,
    pub wealth_after: f64,
    pub exhausted_fallback: bool,
}

impl AlphaInvestingController {
    /// Initialize online alpha-investing with target FDR `q in (0, 1)`.
    /// Initial wealth `W_0 = q / 2`, reward on rejection `psi = q / 2`.
    pub fn new(target_fdr_q: f64) -> Option<Self> {
        if !target_fdr_q.is_finite() || target_fdr_q <= 0.0 || target_fdr_q >= 1.0 {
            return None;
        }
        Some(Self {
            target_fdr_q,
            wealth: 0.5 * target_fdr_q,
            reward_psi: 0.5 * target_fdr_q,
            tests_seen: 0,
            rejections: 0,
            exhausted_fallback_active: false,
        })
    }

    /// Test one sequential hypothesis with p-value `p in [0, 1]`.
    pub fn test_pvalue(&mut self, p_value: f64) -> Option<OnlineFdrDecision> {
        if !p_value.is_finite() || !(0.0..=1.0).contains(&p_value) {
            return None;
        }
        self.tests_seen += 1;
        if self.wealth <= 1e-12 {
            self.wealth = 0.0;
            self.exhausted_fallback_active = true;
            return Some(OnlineFdrDecision {
                rejected: false,
                alpha_spent: 0.0,
                wealth_after: 0.0,
                exhausted_fallback: true,
            });
        }
        // Conservative spend fraction `alpha_t = min(wealth / (1 + wealth), wealth / 4)`
        let alpha_t = (self.wealth / (1.0 + self.wealth)).min(0.25 * self.wealth);
        let rejected = p_value <= alpha_t;
        if rejected {
            self.rejections += 1;
            self.wealth += self.reward_psi;
        } else {
            let cost = alpha_t / (1.0 - alpha_t).max(1e-9);
            self.wealth = (self.wealth - cost).max(0.0);
        }
        Some(OnlineFdrDecision {
            rejected,
            alpha_spent: alpha_t,
            wealth_after: self.wealth,
            exhausted_fallback: false,
        })
    }

    #[must_use]
    pub const fn target_fdr_q(&self) -> f64 {
        self.target_fdr_q
    }

    #[must_use]
    pub const fn wealth(&self) -> f64 {
        self.wealth
    }

    #[must_use]
    pub const fn rejections(&self) -> usize {
        self.rejections
    }

    #[must_use]
    pub const fn tests_seen(&self) -> usize {
        self.tests_seen
    }

    #[must_use]
    pub const fn exhausted_fallback_active(&self) -> bool {
        self.exhausted_fallback_active
    }
}

/// Deterministic batch Bonferroni–Holm step-down fallback (`RCB-18` AC3).
/// Returns a `Vec<bool>` indicating rejected indices at FWER/FDR cap `alpha`.
#[must_use]
pub fn bonferroni_holm_fallback(p_values: &[f64], alpha: f64) -> Option<Vec<bool>> {
    if !alpha.is_finite() || alpha <= 0.0 || alpha >= 1.0 {
        return None;
    }
    if p_values
        .iter()
        .any(|p| !p.is_finite() || !(0.0..=1.0).contains(p))
    {
        return None;
    }
    let m = p_values.len();
    let mut order: Vec<(usize, f64)> = p_values.iter().copied().enumerate().collect();
    order.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));

    let mut rejected = vec![false; m];
    for (rank, &(orig_idx, p)) in order.iter().enumerate() {
        let thresh = alpha / ((m - rank) as f64);
        if p <= thresh {
            rejected[orig_idx] = true;
        } else {
            break;
        }
    }
    Some(rejected)
}
