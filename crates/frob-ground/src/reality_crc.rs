#![forbid(unsafe_code)]

//! Lever M11: Online Conformal Martingale Exchangeability Surveillance integrated with
//! `AU-02` `TrustDecisionCore` and `GroundResult<T>` (`RCB-17` AC2/AC3, `RCB-09` AC8).
//!
//! Reconciles the `Conformal (-) Changepoint` tension: whenever streaming nonconformity
//! scores lose exchangeability (e.g., `+0.25` gravel friction shift), the power conformal
//! martingale `M_t = prod_i (eps * p_i^(eps - 1))` crosses `1 / alpha` within `<= 20`
//! episodes and immediately transitions the Ground decision to `ShiftAbstainNoClaim`
//! (`reality: no-claim`, never fabricating calibrated coverage under distribution shift).
//!
//! Strictly obeys `frob-ground` standing rules: `#![forbid(unsafe_code)]`, file-in/file-out
//! only, `GroundResult<T>` (`EvidenceClass::Estimated`), zero `serde`, zero stdout/stderr.

use frob_core::evidence::ClaimProduct;

use crate::GroundResult;

/// Online validity state emitted by the Conformal Martingale surveillance engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RealityShiftVerdict {
    /// Exchangeability holds (`martingale_wealth < 1 / alpha`); calibrated band valid.
    ExchangeableCalibrated,
    /// Exchangeability lost (`martingale_wealth >= 1 / alpha`): abstain and emit `reality: no-claim`.
    ShiftAbstainNoClaim,
}

/// Per-episode conformal martingale surveillance decision wrapped in [`GroundResult`].
#[derive(Debug, Clone, PartialEq)]
pub struct RealityMartingaleReport {
    pub episode_index: usize,
    pub conformal_p_value: f64,
    pub martingale_wealth: f64,
    pub alarm_threshold: f64,
    pub verdict: RealityShiftVerdict,
    /// Always `"no-claim"` once exchangeability is violated (`RCB-17` AC2, `RCB-09` AC8).
    pub reality_line: &'static str,
}

/// Power Conformal Martingale (`Vovk et al. 2005`, `eps in (0, 1)`) monitoring online
/// exchangeability of streaming hardware/sim nonconformity residuals against a fixed
/// calibration reference pool.
#[derive(Debug, Clone, PartialEq)]
pub struct ConformalMartingaleMonitor {
    calibration_scores: Vec<f64>,
    alpha: f64,
    epsilon: f64,
    wealth: f64,
    episodes_seen: usize,
    tripped_at_episode: Option<usize>,
    tie_state: u64,
}

impl ConformalMartingaleMonitor {
    /// Construct a monitor from finite calibration nonconformity scores, alarm level `alpha`,
    /// power betting exponent `epsilon in (0, 1)` (typical `0.25`–`0.5`), and deterministic seed.
    pub fn new(calibration_scores: &[f64], alpha: f64, epsilon: f64, seed: u64) -> Option<Self> {
        if calibration_scores.is_empty()
            || calibration_scores.iter().any(|s| !s.is_finite())
            || !alpha.is_finite()
            || alpha <= 0.0
            || alpha >= 1.0
            || !(1.0 / alpha).is_finite()
            || !epsilon.is_finite()
            || epsilon <= 0.0
            || epsilon >= 1.0
        {
            return None;
        }
        Some(Self {
            calibration_scores: calibration_scores.to_vec(),
            alpha,
            epsilon,
            wealth: 1.0,
            episodes_seen: 0,
            tripped_at_episode: None,
            tie_state: seed ^ 0x9e37_79b9_7f4a_7c15,
        })
    }

    fn next_tie_u01(&mut self) -> f64 {
        self.tie_state = self.tie_state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.tie_state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^= z >> 31;
        ((z >> 11) as f64) * (1.0 / ((1u64 << 53) as f64))
    }

    /// Observe one new episode's nonconformity score and return a `GroundResult<RealityMartingaleReport>`.
    pub fn observe(
        &mut self,
        score: f64,
        inputs: &[ClaimProduct],
    ) -> Option<GroundResult<RealityMartingaleReport>> {
        if !score.is_finite() {
            return None;
        }
        self.episodes_seen += 1;
        let n = self.calibration_scores.len();
        let mut greater = 0usize;
        let mut equal = 0usize;
        for &c in &self.calibration_scores {
            if c > score {
                greater += 1;
            } else if (c - score).abs() <= 1e-15 {
                equal += 1;
            }
        }
        let u = self.next_tie_u01();
        let p_val = ((greater as f64) + u * ((equal + 1) as f64)) / ((n + 1) as f64);
        let p_safe = p_val.clamp(1.0 / ((n + 1) as f64), 1.0);
        let threshold = 1.0 / self.alpha;
        let wealth_cap = threshold.max(1e12);
        // Power betting function `f(p) = eps * p^(eps - 1)` integrates to 1 over [0, 1]
        let bet_factor = self.epsilon * p_safe.powf(self.epsilon - 1.0);
        let next_wealth = self.wealth * bet_factor;
        self.wealth = if next_wealth.is_finite() {
            next_wealth.min(wealth_cap)
        } else {
            wealth_cap
        };

        if self.wealth >= threshold && self.tripped_at_episode.is_none() {
            self.tripped_at_episode = Some(self.episodes_seen);
        }

        let (verdict, reality_line) = if self.tripped_at_episode.is_some() {
            (RealityShiftVerdict::ShiftAbstainNoClaim, "no-claim")
        } else {
            (
                RealityShiftVerdict::ExchangeableCalibrated,
                "calibrated-estimated",
            )
        };

        Some(GroundResult::estimated(
            RealityMartingaleReport {
                episode_index: self.episodes_seen,
                conformal_p_value: p_safe,
                martingale_wealth: self.wealth,
                alarm_threshold: threshold,
                verdict,
                reality_line,
            },
            inputs,
        ))
    }

    #[must_use]
    pub const fn tripped_at_episode(&self) -> Option<usize> {
        self.tripped_at_episode
    }

    #[must_use]
    pub const fn wealth(&self) -> f64 {
        self.wealth
    }
}
