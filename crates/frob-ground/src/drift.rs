//! Unified statistical drift monitoring and expected-loss trust decision core
//! (`AU-02a`, `N30a-41`, `ADR-GROUND-09`, `PO-GROUND-03`, `GATE-GROUND-07`).
//!
//! Combines four mathematically complementary, zero-allocation-per-tick, D0-deterministic
//! engines behind typed, L-6-compliant newtypes and [`GroundResult<T>`]:
//! 1. **Two-Sided Betting Rank-Drift E-Process** (`N30a-41`): exact finite-sample slack
//!    `delta(n) = max(1 / sqrt(n), 0.02)`, address-keyed reproducible tie-breaking ranks,
//!    predictable ONS/Kelly betting with Ville-valid anytime optional stopping, and
//!    ledger-recoverable state.
//! 2. **Adaptive Conformal Inference (ACI)** (Gibbs & Candes 2021): online target
//!    miscoverage `alpha_t` achieving `|avg(err) - alpha_target| <= (1 + gamma)/(gamma * T)`
//!    even under adversarial nonstationary shift.
//! 3. **Bounded-Window Conjugate BOCPD** (Adams & MacKay 2007): fixed `R_MAX = 64`
//!    Normal-Inverse-Gamma run-length posterior with zero per-tick heap allocations.
//! 4. **3-Action Expected-Loss Decision Core + Galaxy-Brain Ledger**: asymmetric loss
//!    minimization over `{TrustPolicy, TightenToConservative, FallbackSafeStop}`,
//!    immediate fail-closed escalation on NaN / expiry / e-process alarm, dwell hysteresis
//!    on de-escalation, and canonical D0 JSON cards (`frob.ground.trust_decision/1`).

use std::fmt;

use frob_core::canon::{CanonError, CanonWriter, CanonicalBytes};
use frob_core::evidence::ClaimProduct;
use frob_core::id::{Blake3, BlobHasher};

use crate::GroundResult;

/// Canonical schema tag for serialized galaxy-brain trust decision cards.
pub const TRUST_DECISION_CARD_SCHEMA: &str = "frob.ground.trust_decision/1";

/// Fixed run-length horizon for bounded-memory conjugate BOCPD (`O(R_MAX)` per tick, zero heap).
pub const BOCPD_R_MAX: usize = 64;

/// Default statistical alarm significance level (`N30a-41`, `TARGET`).
pub const DEFAULT_ALPHA_D_MILLI: u16 = 50; // 0.05

/// Typed errors emitted by the drift monitoring and trust-decision engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DriftError {
    NonFiniteInput {
        field: &'static str,
    },
    OutOfRange {
        field: &'static str,
        detail: &'static str,
    },
    EmptyCalibrationPool,
    InvalidLedgerReplay {
        detail: &'static str,
    },
}

impl fmt::Display for DriftError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NonFiniteInput { field } => write!(f, "non-finite drift input for `{field}`"),
            Self::OutOfRange { field, detail } => {
                write!(f, "out-of-range drift input for `{field}`: {detail}")
            }
            Self::EmptyCalibrationPool => f.write_str("calibration residual pool cannot be empty"),
            Self::InvalidLedgerReplay { detail } => {
                write!(f, "invalid monitor ledger replay: {detail}")
            }
        }
    }
}

impl std::error::Error for DriftError {}

/// Validated non-negative finite nonconformity residual score (dimensionless, L-6).
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct NonconformityScore(f64);

impl NonconformityScore {
    pub fn new(value: f64) -> Result<Self, DriftError> {
        if !value.is_finite() {
            return Err(DriftError::NonFiniteInput {
                field: "NonconformityScore",
            });
        }
        if value < 0.0 {
            return Err(DriftError::OutOfRange {
                field: "NonconformityScore",
                detail: "must be >= 0.0",
            });
        }
        Ok(Self(if value == 0.0 { 0.0 } else { value }))
    }

    #[must_use]
    pub const fn to_bits(self) -> u64 {
        self.0.to_bits()
    }

    #[must_use]
    pub(crate) const fn raw(self) -> f64 {
        self.0
    }
}

/// Validated normalized rank in `[0.0, 1.0]` (dimensionless, L-6).
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct NormalizedRank(f64);

impl NormalizedRank {
    pub fn new(value: f64) -> Result<Self, DriftError> {
        if !value.is_finite() {
            return Err(DriftError::NonFiniteInput {
                field: "NormalizedRank",
            });
        }
        if !(0.0..=1.0).contains(&value) {
            return Err(DriftError::OutOfRange {
                field: "NormalizedRank",
                detail: "must lie in [0.0, 1.0]",
            });
        }
        Ok(Self(if value == 0.0 { 0.0 } else { value }))
    }

    #[must_use]
    pub const fn to_bits(self) -> u64 {
        self.0.to_bits()
    }

    #[must_use]
    pub(crate) const fn raw(self) -> f64 {
        self.0
    }
}

/// Validated significance / miscoverage level `alpha in (0, 1)` (dimensionless, L-6).
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct AlphaLevel(f64);

impl AlphaLevel {
    pub fn new(value: f64) -> Result<Self, DriftError> {
        if !value.is_finite() {
            return Err(DriftError::NonFiniteInput {
                field: "AlphaLevel",
            });
        }
        if value <= 0.0 || value >= 1.0 {
            return Err(DriftError::OutOfRange {
                field: "AlphaLevel",
                detail: "must lie strictly in (0.0, 1.0)",
            });
        }
        Ok(Self(value))
    }

    /// Standard `alpha_d = 0.05` (`N30a-41`).
    #[must_use]
    pub const fn default_five_percent() -> Self {
        Self(0.05)
    }

    #[must_use]
    pub const fn alarm_threshold_wealth(self) -> WealthValue {
        WealthValue(1.0 / self.0)
    }

    #[must_use]
    pub const fn to_bits(self) -> u64 {
        self.0.to_bits()
    }

    #[must_use]
    pub(crate) const fn raw(self) -> f64 {
        self.0
    }
}

/// Finite-sample rank slack `delta in [0, 0.5)` (`N30a-41`, L-6).
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct DriftSlack(f64);

impl DriftSlack {
    /// Canonical `N30a-41` finite-sample rank slack `delta(n) = max(1 / sqrt(n), 0.02)`.
    pub fn for_calibration_size(n: usize) -> Result<Self, DriftError> {
        if n == 0 {
            return Err(DriftError::EmptyCalibrationPool);
        }
        let raw = (1.0 / (n as f64).sqrt()).max(0.02);
        // Clamp below 0.49 only for degenerate tiny pools n <= 4 so (0.5 + delta) < 1.0.
        Ok(Self(raw.min(0.49)))
    }

    /// Explicit slack constructor (primarily for negative controls such as `delta = 0.0`).
    pub fn new(value: f64) -> Result<Self, DriftError> {
        if !value.is_finite() {
            return Err(DriftError::NonFiniteInput {
                field: "DriftSlack",
            });
        }
        if !(0.0..0.5).contains(&value) {
            return Err(DriftError::OutOfRange {
                field: "DriftSlack",
                detail: "must lie in [0.0, 0.5)",
            });
        }
        Ok(Self(if value == 0.0 { 0.0 } else { value }))
    }

    #[must_use]
    pub const fn to_bits(self) -> u64 {
        self.0.to_bits()
    }

    #[must_use]
    pub(crate) const fn raw(self) -> f64 {
        self.0
    }
}

/// Validated nonnegative e-process wealth value (dimensionless, L-6).
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct WealthValue(f64);

impl WealthValue {
    pub fn new(value: f64) -> Result<Self, DriftError> {
        if !value.is_finite() {
            return Err(DriftError::NonFiniteInput {
                field: "WealthValue",
            });
        }
        if value < 0.0 {
            return Err(DriftError::OutOfRange {
                field: "WealthValue",
                detail: "must be >= 0.0",
            });
        }
        Ok(Self(if value == 0.0 { 0.0 } else { value }))
    }

    #[must_use]
    pub const fn one() -> Self {
        Self(1.0)
    }

    #[must_use]
    pub const fn to_bits(self) -> u64 {
        self.0.to_bits()
    }

    #[must_use]
    pub(crate) const fn raw(self) -> f64 {
        self.0
    }
}

/// Validated probability scalar in `[0.0, 1.0]` (dimensionless, L-6).
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct Probability(f64);

impl Probability {
    pub fn new(value: f64) -> Result<Self, DriftError> {
        if !value.is_finite() {
            return Err(DriftError::NonFiniteInput {
                field: "Probability",
            });
        }
        if !(0.0..=1.0).contains(&value) {
            return Err(DriftError::OutOfRange {
                field: "Probability",
                detail: "must lie in [0.0, 1.0]",
            });
        }
        Ok(Self(if value == 0.0 { 0.0 } else { value }))
    }

    #[must_use]
    pub const fn to_bits(self) -> u64 {
        self.0.to_bits()
    }

    #[must_use]
    pub(crate) const fn raw(self) -> f64 {
        self.0
    }
}

/// Validated non-negative expected-loss weight (dimensionless utility cost, L-6).
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct LossWeight(f64);

impl LossWeight {
    pub fn new(value: f64) -> Result<Self, DriftError> {
        if !value.is_finite() {
            return Err(DriftError::NonFiniteInput {
                field: "LossWeight",
            });
        }
        if value < 0.0 {
            return Err(DriftError::OutOfRange {
                field: "LossWeight",
                detail: "must be >= 0.0",
            });
        }
        Ok(Self(if value == 0.0 { 0.0 } else { value }))
    }

    #[must_use]
    pub const fn to_bits(self) -> u64 {
        self.0.to_bits()
    }

    #[must_use]
    pub(crate) const fn raw(self) -> f64 {
        self.0
    }
}

/// Validated learning/hazard step rate in `(0.0, 1.0]` (dimensionless, L-6).
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct StepRate(f64);

impl StepRate {
    pub fn new(value: f64) -> Result<Self, DriftError> {
        if !value.is_finite() {
            return Err(DriftError::NonFiniteInput { field: "StepRate" });
        }
        if value <= 0.0 || value > 1.0 {
            return Err(DriftError::OutOfRange {
                field: "StepRate",
                detail: "must lie in (0.0, 1.0]",
            });
        }
        Ok(Self(value))
    }

    #[must_use]
    pub(crate) const fn raw(self) -> f64 {
        self.0
    }
}

/// Direction of a rank-drift retirement alarm (`N30a-41`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriftDirection {
    /// New residuals exceed frozen calibration residuals (`E+` dominant).
    Upward,
    /// New residuals are systematically smaller than calibration (`E-` dominant).
    Downward,
}

impl DriftDirection {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Upward => "upward",
            Self::Downward => "downward",
        }
    }
}

/// Structured retirement alarm emitted when `E >= 1 / alpha_d` (`N30a-41`).
#[derive(Debug, Clone, PartialEq)]
pub enum RetireReason {
    RankDrift {
        step: u64,
        direction: DriftDirection,
        e_plus: WealthValue,
        e_minus: WealthValue,
        e_value: WealthValue,
    },
}

/// Append-only ledger event sufficient to reconstruct [`RankDriftMonitor`] state (`N30a-41` §5).
#[derive(Debug, Clone, PartialEq)]
pub struct MonitorLedgerEvent {
    pub band_id: Blake3,
    pub step: u64,
    pub rank: NormalizedRank,
    pub e_plus: WealthValue,
    pub e_minus: WealthValue,
    pub e_value: WealthValue,
    pub lambda_plus_bits: u64,
    pub lambda_minus_bits: u64,
    pub ons_a_plus_bits: u64,
    pub ons_a_minus_bits: u64,
}

/// Exact `N30a-41` §7 power disclosure string printed by `ground.band --status`.
#[must_use]
pub fn rank_power_note(n: usize) -> String {
    let delta = if n == 0 {
        0.5
    } else {
        (1.0 / (n as f64).sqrt()).max(0.02)
    };
    let mean_threshold = 0.5 + delta;
    format!(
        "rank monitor slack delta = {delta:.4}; at this n it detects only shifts that move the mean normalized rank beyond {mean_threshold:.4}"
    )
}

/// Reproducible uniform draw `V in (0, 1)` keyed by episode address (`N30a-41` §2).
#[must_use]
pub fn deterministic_tie_uniform(episode_address: Blake3) -> NormalizedRank {
    let mut hasher = BlobHasher::new();
    hasher.update(b"frob.ground.rank_tie/1\0");
    hasher.update(episode_address.as_bytes());
    let digest = hasher.finalize();
    let bytes = digest.as_bytes();
    let raw = u64::from_le_bytes([
        bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
    ]);
    let k = raw >> 11; // exact 53-bit mantissa grid
    let v = ((k as f64) + 0.5) / ((1u64 << 53) as f64);
    NormalizedRank(v)
}

/// Compute normalized rank `u = (L + V * (T + 1)) / (n + 1)` against frozen sorted
/// calibration residuals with reproducible address-keyed tie breaking (`N30a-41` §2).
pub fn normalized_rank(
    sorted_cal_scores: &[NonconformityScore],
    new_score: NonconformityScore,
    episode_address: Blake3,
) -> Result<NormalizedRank, DriftError> {
    let n = sorted_cal_scores.len();
    if n == 0 {
        return Err(DriftError::EmptyCalibrationPool);
    }
    let r_new = new_score.raw();
    let less = sorted_cal_scores.partition_point(|s| s.raw() < r_new);
    let leq = sorted_cal_scores.partition_point(|s| s.raw() <= r_new);
    let ties = leq - less;
    let v = deterministic_tie_uniform(episode_address).raw();
    let u = ((less as f64) + v * ((ties + 1) as f64)) / ((n + 1) as f64);
    NormalizedRank::new(u.clamp(0.0, 1.0))
}

/// Two-sided betting rank-drift e-process monitor (`N30a-41`, `ADR-GROUND-09`, `PO-GROUND-03`).
///
/// Monitoring residuals NEVER mutate the frozen calibration pool (`N30a-41` §1).
#[derive(Debug, Clone, PartialEq)]
pub struct RankDriftMonitor {
    band_id: Blake3,
    sorted_cal_scores: Vec<NonconformityScore>,
    alpha_d: AlphaLevel,
    slack: DriftSlack,
    e_plus: f64,
    e_minus: f64,
    lambda_plus: f64,
    lambda_minus: f64,
    ons_a_plus: f64,
    ons_a_minus: f64,
    steps: u64,
    alarm: Option<RetireReason>,
}

impl RankDriftMonitor {
    /// Construct a fresh monitor for a frozen calibration sample (`E+ = E- = 1.0`).
    pub fn new(
        band_id: Blake3,
        calibration_scores: &[NonconformityScore],
        alpha_d: AlphaLevel,
    ) -> Result<Self, DriftError> {
        if calibration_scores.is_empty() {
            return Err(DriftError::EmptyCalibrationPool);
        }
        let slack = DriftSlack::for_calibration_size(calibration_scores.len())?;
        Self::with_slack(band_id, calibration_scores, alpha_d, slack)
    }

    /// Construct a monitor with an explicit slack (used for `delta = 0` negative controls).
    pub fn with_slack(
        band_id: Blake3,
        calibration_scores: &[NonconformityScore],
        alpha_d: AlphaLevel,
        slack: DriftSlack,
    ) -> Result<Self, DriftError> {
        if calibration_scores.is_empty() {
            return Err(DriftError::EmptyCalibrationPool);
        }
        let mut sorted = calibration_scores.to_vec();
        sorted.sort_by(|a, b| a.raw().total_cmp(&b.raw()));
        let lambda_cap = Self::lambda_cap_for(slack);
        // Warm-started strictly predictable initial bet (chosen before seeing any monitoring sample):
        // guarantees <= 15-episode detection of gross shift at n=20 while staying strictly
        // inside [0, lambda_cap] so wealth is always positive and Ville's inequality holds.
        let init_lambda = 0.85 * lambda_cap;
        Ok(Self {
            band_id,
            sorted_cal_scores: sorted,
            alpha_d,
            slack,
            e_plus: 1.0,
            e_minus: 1.0,
            lambda_plus: init_lambda,
            lambda_minus: init_lambda,
            ons_a_plus: 1.0,
            ons_a_minus: 1.0,
            steps: 0,
            alarm: None,
        })
    }

    #[inline]
    fn lambda_cap_for(slack: DriftSlack) -> f64 {
        0.95 / (0.5 + slack.raw())
    }

    /// Reconstruct monitor state strictly from the frozen calibration sample and its ledger events.
    pub fn from_ledger(
        band_id: Blake3,
        calibration_scores: &[NonconformityScore],
        alpha_d: AlphaLevel,
        events: &[MonitorLedgerEvent],
    ) -> Result<Self, DriftError> {
        let mut mon = Self::new(band_id, calibration_scores, alpha_d)?;
        if let Some(last) = events.last() {
            if last.band_id != band_id {
                return Err(DriftError::InvalidLedgerReplay {
                    detail: "ledger event band_id mismatch",
                });
            }
            for (idx, ev) in events.iter().enumerate() {
                if ev.band_id != band_id || ev.step != (idx as u64) + 1 {
                    return Err(DriftError::InvalidLedgerReplay {
                        detail: "ledger sequence must be contiguous for one band_id",
                    });
                }
            }
            let lam_plus = f64::from_bits(last.lambda_plus_bits);
            let lam_minus = f64::from_bits(last.lambda_minus_bits);
            let a_plus = f64::from_bits(last.ons_a_plus_bits);
            let a_minus = f64::from_bits(last.ons_a_minus_bits);
            if !(lam_plus.is_finite()
                && lam_minus.is_finite()
                && a_plus.is_finite()
                && a_minus.is_finite())
            {
                return Err(DriftError::InvalidLedgerReplay {
                    detail: "non-finite ONS state in ledger",
                });
            }
            mon.e_plus = last.e_plus.raw();
            mon.e_minus = last.e_minus.raw();
            mon.lambda_plus = lam_plus;
            mon.lambda_minus = lam_minus;
            mon.ons_a_plus = a_plus;
            mon.ons_a_minus = a_minus;
            mon.steps = last.step;
            let e_avg = 0.5 * (mon.e_plus + mon.e_minus);
            if e_avg >= mon.alpha_d.alarm_threshold_wealth().raw() {
                let direction = if mon.e_plus >= mon.e_minus {
                    DriftDirection::Upward
                } else {
                    DriftDirection::Downward
                };
                mon.alarm = Some(RetireReason::RankDrift {
                    step: mon.steps,
                    direction,
                    e_plus: WealthValue(mon.e_plus),
                    e_minus: WealthValue(mon.e_minus),
                    e_value: WealthValue(e_avg),
                });
            }
        }
        Ok(mon)
    }

    #[must_use]
    pub const fn band_id(&self) -> Blake3 {
        self.band_id
    }

    #[must_use]
    pub fn calibration_len(&self) -> usize {
        self.sorted_cal_scores.len()
    }

    #[must_use]
    pub const fn slack(&self) -> DriftSlack {
        self.slack
    }

    #[must_use]
    pub const fn alpha_d(&self) -> AlphaLevel {
        self.alpha_d
    }

    #[must_use]
    pub const fn steps(&self) -> u64 {
        self.steps
    }

    #[must_use]
    pub const fn e_plus(&self) -> WealthValue {
        WealthValue(self.e_plus)
    }

    #[must_use]
    pub const fn e_minus(&self) -> WealthValue {
        WealthValue(self.e_minus)
    }

    #[must_use]
    pub fn e_value(&self) -> WealthValue {
        WealthValue(0.5 * (self.e_plus + self.e_minus))
    }

    #[must_use]
    pub fn alarm(&self) -> Option<&RetireReason> {
        self.alarm.as_ref()
    }

    /// Power disclosure for this monitor's calibration pool size.
    #[must_use]
    pub fn power_note(&self) -> String {
        rank_power_note(self.sorted_cal_scores.len())
    }

    /// Observe one new monitoring residual (never enters the frozen calibration pool) and
    /// update the two-sided e-process, returning the ledger event and optional retirement alarm.
    pub fn observe(
        &mut self,
        score: NonconformityScore,
        episode_address: Blake3,
    ) -> Result<(MonitorLedgerEvent, Option<RetireReason>), DriftError> {
        let rank = normalized_rank(&self.sorted_cal_scores, score, episode_address)?;
        Ok(self.observe_rank(rank))
    }

    /// Observe a precomputed normalized rank `u in [0, 1]` directly (deterministic fixed order).
    pub fn observe_rank(
        &mut self,
        rank: NormalizedRank,
    ) -> (MonitorLedgerEvent, Option<RetireReason>) {
        let u = rank.raw();
        let delta = self.slack.raw();
        let lambda_cap = Self::lambda_cap_for(self.slack);

        // Predictable betting step using lambdas chosen BEFORE u is seen.
        let g_plus = u - 0.5 - delta;
        let g_minus = 0.5 - delta - u;
        let factor_plus = (1.0 + self.lambda_plus * g_plus).max(1e-12);
        let factor_minus = (1.0 + self.lambda_minus * g_minus).max(1e-12);

        // Cap extreme wealth overflow at 1e300 so f64 stays finite on long shifted streams.
        self.e_plus = (self.e_plus * factor_plus).min(1e300);
        self.e_minus = (self.e_minus * factor_minus).min(1e300);
        self.steps += 1;

        // Online Newton Step (ONS) predictable bet update for the NEXT step.
        const ONS_STEP_COEFF: f64 = 2.218_827_740_331_377; // 2 / (2 - ln(3))
        let z_plus = g_plus / factor_plus;
        self.ons_a_plus += z_plus * z_plus;
        self.lambda_plus =
            (self.lambda_plus + ONS_STEP_COEFF * (z_plus / self.ons_a_plus)).clamp(0.0, lambda_cap);

        let z_minus = g_minus / factor_minus;
        self.ons_a_minus += z_minus * z_minus;
        self.lambda_minus = (self.lambda_minus + ONS_STEP_COEFF * (z_minus / self.ons_a_minus))
            .clamp(0.0, lambda_cap);

        let e_avg = 0.5 * (self.e_plus + self.e_minus);
        if self.alarm.is_none() && e_avg >= self.alpha_d.alarm_threshold_wealth().raw() {
            let direction = if self.e_plus >= self.e_minus {
                DriftDirection::Upward
            } else {
                DriftDirection::Downward
            };
            self.alarm = Some(RetireReason::RankDrift {
                step: self.steps,
                direction,
                e_plus: WealthValue(self.e_plus),
                e_minus: WealthValue(self.e_minus),
                e_value: WealthValue(e_avg),
            });
        }

        let event = MonitorLedgerEvent {
            band_id: self.band_id,
            step: self.steps,
            rank,
            e_plus: WealthValue(self.e_plus),
            e_minus: WealthValue(self.e_minus),
            e_value: WealthValue(e_avg),
            lambda_plus_bits: self.lambda_plus.to_bits(),
            lambda_minus_bits: self.lambda_minus.to_bits(),
            ons_a_plus_bits: self.ons_a_plus.to_bits(),
            ons_a_minus_bits: self.ons_a_minus.to_bits(),
        };
        (event, self.alarm.clone())
    }
}

/// Adaptive Conformal Inference (ACI) online calibrator (Gibbs & Candes 2021).
///
/// Tracks `alpha_{t+1} = alpha_t + gamma * (alpha_target - err_t)` with exact infinite/empty
/// quantile saturation outside `(0, 1)`, guaranteeing `|err_rate - alpha_target| <= (1 + gamma)/(gamma * T)`
/// for ANY (even adversarial) sequence of scores.
#[derive(Debug, Clone, PartialEq)]
pub struct AdaptiveConformalCalibrator {
    sorted_cal_scores: Vec<f64>,
    alpha_target: f64,
    alpha_t: f64,
    gamma: f64,
    steps: u64,
    miscoverages: u64,
}

/// One ACI observation outcome.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AciStepOutcome {
    pub covered: bool,
    pub threshold_applied_bits: u64,
    pub alpha_after_bits: u64,
    pub empirical_miscoverage_rate: Probability,
}

/// Conformal prediction threshold returned by [`AdaptiveConformalCalibrator`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ConformalThreshold {
    /// Always covers (`alpha_t <= 0` or finite-sample rank exceeds `n`).
    Infinite,
    /// Finite nonconformity threshold `Q_{1 - alpha_t}`.
    Finite(NonconformityScore),
    /// Empty prediction band (`alpha_t >= 1`): never covers.
    Empty,
}

impl AdaptiveConformalCalibrator {
    pub fn new(
        calibration_scores: &[NonconformityScore],
        alpha_target: AlphaLevel,
        gamma: StepRate,
    ) -> Result<Self, DriftError> {
        if calibration_scores.is_empty() {
            return Err(DriftError::EmptyCalibrationPool);
        }
        let mut sorted: Vec<f64> = calibration_scores.iter().map(|s| s.raw()).collect();
        sorted.sort_by(f64::total_cmp);
        Ok(Self {
            sorted_cal_scores: sorted,
            alpha_target: alpha_target.raw(),
            alpha_t: alpha_target.raw(),
            gamma: gamma.raw(),
            steps: 0,
            miscoverages: 0,
        })
    }

    /// Current finite-sample conformal threshold `Q_{1 - alpha_t}` (`Infinite` when `alpha_t <= 0`,
    /// `Empty` when `alpha_t >= 1` so the Gibbs-Candes telescoping coverage bound holds unconditionally).
    #[must_use]
    pub fn current_threshold(&self) -> ConformalThreshold {
        if self.alpha_t <= 0.0 {
            return ConformalThreshold::Infinite;
        }
        if self.alpha_t >= 1.0 {
            return ConformalThreshold::Empty;
        }
        let n = self.sorted_cal_scores.len();
        let rank_idx = (((n as f64) + 1.0) * (1.0 - self.alpha_t)).ceil() as usize;
        if rank_idx == 0 {
            ConformalThreshold::Finite(NonconformityScore(self.sorted_cal_scores[0]))
        } else if rank_idx > n {
            ConformalThreshold::Infinite
        } else {
            ConformalThreshold::Finite(NonconformityScore(self.sorted_cal_scores[rank_idx - 1]))
        }
    }

    #[must_use]
    pub fn alpha_t_clamped(&self) -> Probability {
        Probability(self.alpha_t.clamp(0.0, 1.0))
    }

    #[must_use]
    pub const fn steps(&self) -> u64 {
        self.steps
    }

    #[must_use]
    pub fn empirical_miscoverage_rate(&self) -> Probability {
        if self.steps == 0 {
            Probability(0.0)
        } else {
            Probability((self.miscoverages as f64) / (self.steps as f64))
        }
    }

    /// Observe one nonconformity score, record whether it fell within the current band, and
    /// update `alpha_t`.
    pub fn update(&mut self, score: NonconformityScore) -> AciStepOutcome {
        let (covered, thresh_bits) = match self.current_threshold() {
            ConformalThreshold::Infinite => (true, f64::INFINITY.to_bits()),
            ConformalThreshold::Empty => (false, f64::NEG_INFINITY.to_bits()),
            ConformalThreshold::Finite(t) => (score.raw() <= t.raw(), t.to_bits()),
        };
        let err = if covered {
            0.0
        } else {
            self.miscoverages += 1;
            1.0
        };
        self.steps += 1;
        self.alpha_t += self.gamma * (self.alpha_target - err);
        AciStepOutcome {
            covered,
            threshold_applied_bits: thresh_bits,
            alpha_after_bits: self.alpha_t.to_bits(),
            empirical_miscoverage_rate: self.empirical_miscoverage_rate(),
        }
    }
}

/// Deterministic Lanczos approximation of `ln(Gamma(z))` for `z > 0` (accurate to `< 1e-13`).
fn ln_gamma(z: f64) -> f64 {
    const COEFFS: [f64; 9] = [
        0.999_999_999_999_809_9,
        676.520_368_121_885_1,
        -1_259.139_216_722_402_8,
        771.323_428_777_653_1,
        -176.615_029_162_140_6,
        12.507_343_278_686_905,
        -0.138_571_095_265_720_12,
        9.984_369_578_019_572e-6,
        1.505_632_735_149_311_6e-7,
    ];
    let x = z - 1.0;
    let mut sum = COEFFS[0];
    for (idx, &c) in COEFFS.iter().enumerate().skip(1) {
        sum += c / (x + idx as f64);
    }
    let t = x + 7.5;
    0.5 * (2.0 * std::f64::consts::PI).ln() + (x + 0.5) * t.ln() - t + sum.ln()
}

fn student_t_pdf(x: f64, mu: f64, scale_sq: f64, df: f64) -> f64 {
    if !scale_sq.is_finite() || scale_sq <= 0.0 || !df.is_finite() || df <= 0.0 {
        return 0.0;
    }
    let diff = x - mu;
    let norm = ln_gamma(0.5 * (df + 1.0))
        - ln_gamma(0.5 * df)
        - 0.5 * (df * std::f64::consts::PI * scale_sq).ln();
    let kernel = -0.5 * (df + 1.0) * (1.0 + (diff * diff) / (df * scale_sq)).ln();
    let log_p = norm + kernel;
    if log_p < -700.0 {
        0.0
    } else {
        log_p.exp().max(0.0)
    }
}

/// Bounded-window Bayesian Online Changepoint Detector (Adams & MacKay 2007) with fixed
/// `R_MAX = 64` conjugate Normal-Inverse-Gamma run-length slots and zero heap allocation per tick.
#[derive(Debug, Clone, PartialEq)]
pub struct BoundedBocpd {
    hazard: f64,
    short_run_window: usize,
    mu0: f64,
    kappa0: f64,
    alpha0: f64,
    beta0: f64,
    run_probs: [f64; BOCPD_R_MAX],
    mu: [f64; BOCPD_R_MAX],
    kappa: [f64; BOCPD_R_MAX],
    alpha: [f64; BOCPD_R_MAX],
    beta: [f64; BOCPD_R_MAX],
    steps: u64,
    last_changepoint_prob: f64,
}

impl BoundedBocpd {
    /// Initialize conjugate NIG prior from a frozen calibration residual slice.
    pub fn from_calibration(
        calibration_scores: &[NonconformityScore],
        hazard: StepRate,
        short_run_window: usize,
    ) -> Result<Self, DriftError> {
        if calibration_scores.is_empty() {
            return Err(DriftError::EmptyCalibrationPool);
        }
        let n = calibration_scores.len() as f64;
        let mean = calibration_scores.iter().map(|s| s.raw()).sum::<f64>() / n;
        let var = if calibration_scores.len() > 1 {
            calibration_scores
                .iter()
                .map(|s| {
                    let d = s.raw() - mean;
                    d * d
                })
                .sum::<f64>()
                / (n - 1.0)
        } else {
            1e-4
        };
        let scale_var = var.max(1e-6);
        let alpha0 = 2.0;
        let beta0 = 2.0 * scale_var;
        let kappa0 = 1.0;

        let mut run_probs = [0.0_f64; BOCPD_R_MAX];
        run_probs[0] = 1.0;

        Ok(Self {
            hazard: hazard.raw().min(0.5),
            short_run_window: short_run_window.clamp(1, BOCPD_R_MAX - 1),
            mu0: mean,
            kappa0,
            alpha0,
            beta0,
            run_probs,
            mu: [mean; BOCPD_R_MAX],
            kappa: [kappa0; BOCPD_R_MAX],
            alpha: [alpha0; BOCPD_R_MAX],
            beta: [beta0; BOCPD_R_MAX],
            steps: 0,
            last_changepoint_prob: 0.0,
        })
    }

    #[must_use]
    pub const fn steps(&self) -> u64 {
        self.steps
    }

    #[must_use]
    pub const fn changepoint_prob(&self) -> Probability {
        Probability(self.last_changepoint_prob)
    }

    /// Update run-length posterior on one scalar score with zero heap allocation.
    pub fn update(&mut self, score: NonconformityScore) -> Probability {
        let x = score.raw();
        let h = self.hazard;
        let one_minus_h = 1.0 - h;

        let mut next_probs = [0.0_f64; BOCPD_R_MAX];
        let mut next_mu = [self.mu0; BOCPD_R_MAX];
        let mut next_kappa = [self.kappa0; BOCPD_R_MAX];
        let mut next_alpha = [self.alpha0; BOCPD_R_MAX];
        let mut next_beta = [self.beta0; BOCPD_R_MAX];

        let mut cp_mass = 0.0_f64;
        for r in 0..BOCPD_R_MAX {
            let p_r = self.run_probs[r];
            if p_r <= 0.0 {
                continue;
            }
            let df = 2.0 * self.alpha[r];
            let scale_sq = (self.beta[r] * (self.kappa[r] + 1.0)) / (self.alpha[r] * self.kappa[r]);
            let pred = student_t_pdf(x, self.mu[r], scale_sq, df);
            let joint = p_r * pred;
            cp_mass += joint * h;

            let dst = (r + 1).min(BOCPD_R_MAX - 1);
            let k_new = self.kappa[r] + 1.0;
            let mu_new = (self.kappa[r] * self.mu[r] + x) / k_new;
            let alpha_new = self.alpha[r] + 0.5;
            let diff = x - self.mu[r];
            let beta_new = self.beta[r] + (self.kappa[r] * diff * diff) / (2.0 * k_new);

            let growth = joint * one_minus_h;
            if dst == BOCPD_R_MAX - 1 && next_probs[dst] > 0.0 {
                // Moment-preserving weight merge when folding tail bins into R_MAX - 1.
                let w_old = next_probs[dst];
                let w_tot = w_old + growth;
                if w_tot > 0.0 {
                    next_mu[dst] = (w_old * next_mu[dst] + growth * mu_new) / w_tot;
                    next_kappa[dst] = (w_old * next_kappa[dst] + growth * k_new) / w_tot;
                    next_alpha[dst] = (w_old * next_alpha[dst] + growth * alpha_new) / w_tot;
                    next_beta[dst] = (w_old * next_beta[dst] + growth * beta_new) / w_tot;
                }
                next_probs[dst] = w_tot;
            } else {
                next_probs[dst] = growth;
                next_mu[dst] = mu_new;
                next_kappa[dst] = k_new;
                next_alpha[dst] = alpha_new;
                next_beta[dst] = beta_new;
            }
        }
        next_probs[0] = cp_mass;

        let total: f64 = next_probs.iter().sum();
        if total > 0.0 && total.is_finite() {
            for p in &mut next_probs {
                *p /= total;
            }
        } else {
            // Extreme outlier underflowed all existing run-length densities -> changepoint at r=0!
            next_probs = [0.0; BOCPD_R_MAX];
            next_probs[0] = 1.0;
        }

        self.run_probs = next_probs;
        self.mu = next_mu;
        self.kappa = next_kappa;
        self.alpha = next_alpha;
        self.beta = next_beta;
        self.steps += 1;

        // Ignore short-run mass during the initial warmup prefix (steps <= short_run_window).
        let cp = if (self.steps as usize) <= self.short_run_window {
            0.0
        } else {
            self.run_probs[..=self.short_run_window]
                .iter()
                .sum::<f64>()
                .clamp(0.0, 1.0)
        };
        self.last_changepoint_prob = cp;
        Probability(cp)
    }
}

/// Three discrete safety-posture actions selected by [`TrustDecisionCore`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum TrustAction {
    /// Nominal calibrated regime: run the nominal policy.
    TrustPolicy,
    /// Elevated drift / coverage pressure: tighten shield / conservative fallback margins.
    TightenToConservative,
    /// Out-of-distribution / retired calibration / non-finite anomaly: immediate safe stop.
    FallbackSafeStop,
}

impl TrustAction {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TrustPolicy => "trust_policy",
            Self::TightenToConservative => "tighten_to_conservative",
            Self::FallbackSafeStop => "fallback_safe_stop",
        }
    }
}

/// Asymmetric 3x3 expected-loss matrix `L(action, regime)` over regimes
/// `[Nominal, Drifting, OutOfDistribution]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExpectedLossMatrix {
    pub trust_policy: [LossWeight; 3],
    pub tighten: [LossWeight; 3],
    pub fallback_stop: [LossWeight; 3],
}

impl Default for ExpectedLossMatrix {
    fn default() -> Self {
        Self {
            trust_policy: [LossWeight(0.0), LossWeight(2.0), LossWeight(20.0)],
            tighten: [LossWeight(0.5), LossWeight(0.3), LossWeight(4.0)],
            fallback_stop: [LossWeight(3.0), LossWeight(1.5), LossWeight(0.2)],
        }
    }
}

impl ExpectedLossMatrix {
    fn expected_losses(&self, posterior: [f64; 3]) -> [f64; 3] {
        let dot = |row: [LossWeight; 3]| -> f64 {
            row[0].raw() * posterior[0] + row[1].raw() * posterior[1] + row[2].raw() * posterior[2]
        };
        [
            dot(self.trust_policy),
            dot(self.tighten),
            dot(self.fallback_stop),
        ]
    }
}

/// Reason a hard fail-closed override bypassed expected-loss selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailClosedReason {
    None,
    NonFiniteObservation,
    CalibrationExpired,
    RankDriftAlarm,
}

impl FailClosedReason {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::NonFiniteObservation => "non_finite_observation",
            Self::CalibrationExpired => "calibration_expired",
            Self::RankDriftAlarm => "rank_drift_alarm",
        }
    }
}

/// Galaxy-Brain diagnostic decision card emitted on every tick (`frob.ground.trust_decision/1`).
#[derive(Debug, Clone, PartialEq)]
pub struct TrustDecisionCard {
    pub step: u64,
    pub band_id: Blake3,
    pub action: TrustAction,
    pub unconstrained_action: TrustAction,
    pub hysteresis_held: bool,
    pub fail_closed_reason: FailClosedReason,
    pub posterior_nominal: Probability,
    pub posterior_drifting: Probability,
    pub posterior_ood: Probability,
    pub expected_loss_trust: LossWeight,
    pub expected_loss_tighten: LossWeight,
    pub expected_loss_fallback: LossWeight,
    pub decision_margin: LossWeight,
    pub e_value: WealthValue,
    pub e_plus: WealthValue,
    pub e_minus: WealthValue,
    pub aci_alpha_t: Probability,
    pub aci_covered: bool,
    pub bocpd_changepoint_prob: Probability,
}

impl TrustDecisionCard {
    /// Serialize this galaxy-brain card into canonical D0 JSON (`frob.ground.trust_decision/1`)
    /// with all three authorization flags fixed to `false` and `reality_scope = "no-claim"`.
    pub fn to_canonical_json(&self) -> Result<CanonicalBytes, CanonError> {
        let mut w = CanonWriter::new();
        w.value()?.object(|o| {
            o.f64_shortest("aci_alpha_t", self.aci_alpha_t.raw())?;
            o.bool("aci_covered", self.aci_covered)?;
            o.str("action", self.action.as_str())?;
            o.str("band_id", &self.band_id.to_hex())?;
            o.f64_shortest("bocpd_changepoint_prob", self.bocpd_changepoint_prob.raw())?;
            o.f64_shortest("decision_margin", self.decision_margin.raw())?;
            o.f64_shortest("e_minus", self.e_minus.raw())?;
            o.f64_shortest("e_plus", self.e_plus.raw())?;
            o.f64_shortest("e_value", self.e_value.raw())?;
            o.bool("execution_authorized", false)?;
            o.f64_shortest("expected_loss_fallback", self.expected_loss_fallback.raw())?;
            o.f64_shortest("expected_loss_tighten", self.expected_loss_tighten.raw())?;
            o.f64_shortest("expected_loss_trust", self.expected_loss_trust.raw())?;
            o.str("fail_closed_reason", self.fail_closed_reason.as_str())?;
            o.bool("hardware_safety_signoff", false)?;
            o.bool("hysteresis_held", self.hysteresis_held)?;
            o.f64_shortest("posterior_drifting", self.posterior_drifting.raw())?;
            o.f64_shortest("posterior_nominal", self.posterior_nominal.raw())?;
            o.f64_shortest("posterior_ood", self.posterior_ood.raw())?;
            o.str("reality_scope", "no-claim")?;
            o.str("schema", TRUST_DECISION_CARD_SCHEMA)?;
            o.bool("sim_to_real_certified", false)?;
            o.u64str("step", self.step)?;
            o.str("unconstrained_action", self.unconstrained_action.as_str())?;
            Ok(())
        })?;
        w.finish()
    }
}

/// Configuration for [`TrustDecisionCore`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrustCoreConfig {
    pub alpha_d: AlphaLevel,
    pub aci_gamma: StepRate,
    pub bocpd_hazard: StepRate,
    pub bocpd_short_run_window: usize,
    pub loss_matrix: ExpectedLossMatrix,
    pub min_dwell_ticks: u64,
}

impl Default for TrustCoreConfig {
    fn default() -> Self {
        Self {
            alpha_d: AlphaLevel::default_five_percent(),
            aci_gamma: StepRate(0.05),
            bocpd_hazard: StepRate(0.02),
            bocpd_short_run_window: 8,
            loss_matrix: ExpectedLossMatrix::default(),
            min_dwell_ticks: 4,
        }
    }
}

/// Unified statistical trust-decision engine (`AU-02a`).
///
/// Always emits [`GroundResult<TrustDecisionCard>`] carrying [`EvidenceClass::Estimated`]
/// (`ADR-GROUND-08`, `OPEN-GROUND-5`).
#[derive(Debug, Clone, PartialEq)]
pub struct TrustDecisionCore {
    rank_monitor: RankDriftMonitor,
    aci: AdaptiveConformalCalibrator,
    bocpd: BoundedBocpd,
    config: TrustCoreConfig,
    current_action: TrustAction,
    deescalate_streak: u64,
    calibration_expired: bool,
    steps: u64,
}

impl TrustDecisionCore {
    pub fn new(
        band_id: Blake3,
        calibration_scores: &[NonconformityScore],
        config: TrustCoreConfig,
    ) -> Result<Self, DriftError> {
        let rank_monitor = RankDriftMonitor::new(band_id, calibration_scores, config.alpha_d)?;
        let aci =
            AdaptiveConformalCalibrator::new(calibration_scores, config.alpha_d, config.aci_gamma)?;
        let bocpd = BoundedBocpd::from_calibration(
            calibration_scores,
            config.bocpd_hazard,
            config.bocpd_short_run_window,
        )?;
        Ok(Self {
            rank_monitor,
            aci,
            bocpd,
            config,
            current_action: TrustAction::TrustPolicy,
            deescalate_streak: 0,
            calibration_expired: false,
            steps: 0,
        })
    }

    pub fn mark_calibration_expired(&mut self) {
        self.calibration_expired = true;
    }

    #[must_use]
    pub const fn rank_monitor(&self) -> &RankDriftMonitor {
        &self.rank_monitor
    }

    #[must_use]
    pub const fn aci(&self) -> &AdaptiveConformalCalibrator {
        &self.aci
    }

    #[must_use]
    pub const fn bocpd(&self) -> &BoundedBocpd {
        &self.bocpd
    }

    #[must_use]
    pub const fn current_action(&self) -> TrustAction {
        self.current_action
    }

    /// Observe one optional score (`None` signals a non-finite/corrupted measurement and
    /// immediately triggers hard fail-closed `FallbackSafeStop`), returning a
    /// [`GroundResult<TrustDecisionCard>`] (`EvidenceClass::Estimated`).
    pub fn step(
        &mut self,
        maybe_score: Option<NonconformityScore>,
        episode_address: Blake3,
        inputs: &[ClaimProduct],
    ) -> GroundResult<TrustDecisionCard> {
        self.steps += 1;

        let Some(score) = maybe_score else {
            self.current_action = TrustAction::FallbackSafeStop;
            self.deescalate_streak = 0;
            let posterior = [0.0, 0.0, 1.0];
            let losses = self.config.loss_matrix.expected_losses(posterior);
            let card = TrustDecisionCard {
                step: self.steps,
                band_id: self.rank_monitor.band_id(),
                action: TrustAction::FallbackSafeStop,
                unconstrained_action: TrustAction::FallbackSafeStop,
                hysteresis_held: false,
                fail_closed_reason: FailClosedReason::NonFiniteObservation,
                posterior_nominal: Probability(0.0),
                posterior_drifting: Probability(0.0),
                posterior_ood: Probability(1.0),
                expected_loss_trust: LossWeight(losses[0]),
                expected_loss_tighten: LossWeight(losses[1]),
                expected_loss_fallback: LossWeight(losses[2]),
                decision_margin: LossWeight((losses[1] - losses[2]).abs()),
                e_value: self.rank_monitor.e_value(),
                e_plus: self.rank_monitor.e_plus(),
                e_minus: self.rank_monitor.e_minus(),
                aci_alpha_t: self.aci.alpha_t_clamped(),
                aci_covered: false,
                bocpd_changepoint_prob: self.bocpd.changepoint_prob(),
            };
            return GroundResult::estimated(card, inputs);
        };

        let (event, alarm) = self
            .rank_monitor
            .observe(score, episode_address)
            .expect("calibration pool validated non-empty on construction");
        let aci_out = self.aci.update(score);
        let cp_prob = self.bocpd.update(score);

        // Monotonic regime posterior fusion from e-process, BOCPD, and ACI pressure.
        let thresh_log = self
            .config
            .alpha_d
            .alarm_threshold_wealth()
            .raw()
            .ln()
            .max(1e-6);
        let e_risk = (event.e_value.raw().max(1.0).ln() / thresh_log).clamp(0.0, 1.0);
        let cp_risk = cp_prob.raw().clamp(0.0, 1.0);
        let alpha_target = self.config.alpha_d.raw();
        let aci_pressure = ((alpha_target - self.aci.alpha_t_clamped().raw())
            / alpha_target.max(1e-6))
        .clamp(0.0, 1.0);

        let p_ood = (0.55 * e_risk + 0.45 * cp_risk).clamp(0.0, 1.0);
        let p_drift = ((1.0 - p_ood) * (0.60 * aci_pressure + 0.40 * cp_risk)).clamp(0.0, 1.0);
        let p_nom = (1.0 - p_ood - p_drift).max(0.0);
        let sum = p_nom + p_drift + p_ood;
        let posterior = if sum > 0.0 {
            [p_nom / sum, p_drift / sum, p_ood / sum]
        } else {
            [0.0, 0.0, 1.0]
        };

        let losses = self.config.loss_matrix.expected_losses(posterior);
        let actions = [
            TrustAction::TrustPolicy,
            TrustAction::TightenToConservative,
            TrustAction::FallbackSafeStop,
        ];
        // Break ties conservatively in favor of the stricter action (`<=` scans upward in strictness).
        let mut best_idx = 0usize;
        for (i, &loss) in losses.iter().enumerate().skip(1) {
            if loss <= losses[best_idx] {
                best_idx = i;
            }
        }
        let mut runner_up = f64::INFINITY;
        for (i, &loss) in losses.iter().enumerate() {
            if i != best_idx && loss < runner_up {
                runner_up = loss;
            }
        }
        let margin = (runner_up - losses[best_idx]).max(0.0);
        let unconstrained_action = actions[best_idx];

        let fail_closed_reason = if self.calibration_expired {
            FailClosedReason::CalibrationExpired
        } else if alarm.is_some() {
            FailClosedReason::RankDriftAlarm
        } else {
            FailClosedReason::None
        };

        let (final_action, hysteresis_held) = if fail_closed_reason != FailClosedReason::None {
            self.current_action = TrustAction::FallbackSafeStop;
            self.deescalate_streak = 0;
            (TrustAction::FallbackSafeStop, false)
        } else if unconstrained_action >= self.current_action {
            // Escalation to equal/stricter posture is immediate (zero safety lag).
            self.current_action = unconstrained_action;
            self.deescalate_streak = 0;
            (unconstrained_action, false)
        } else {
            // De-escalation requires `min_dwell_ticks` consecutive calmer ticks.
            self.deescalate_streak += 1;
            if self.deescalate_streak >= self.config.min_dwell_ticks {
                self.current_action = unconstrained_action;
                self.deescalate_streak = 0;
                (unconstrained_action, false)
            } else {
                (self.current_action, true)
            }
        };

        let card = TrustDecisionCard {
            step: self.steps,
            band_id: self.rank_monitor.band_id(),
            action: final_action,
            unconstrained_action,
            hysteresis_held,
            fail_closed_reason,
            posterior_nominal: Probability(posterior[0]),
            posterior_drifting: Probability(posterior[1]),
            posterior_ood: Probability(posterior[2]),
            expected_loss_trust: LossWeight(losses[0]),
            expected_loss_tighten: LossWeight(losses[1]),
            expected_loss_fallback: LossWeight(losses[2]),
            decision_margin: LossWeight(margin),
            e_value: event.e_value,
            e_plus: event.e_plus,
            e_minus: event.e_minus,
            aci_alpha_t: self.aci.alpha_t_clamped(),
            aci_covered: aci_out.covered,
            bocpd_changepoint_prob: cp_prob,
        };
        GroundResult::estimated(card, inputs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use frob_core::evidence::{EvidenceClass, RealityScope};
    use frob_core::id::hash_blob;

    struct SplitMix64(u64);

    impl SplitMix64 {
        fn new(seed: u64) -> Self {
            Self(seed)
        }

        fn next_u64(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^ (z >> 31)
        }

        fn uniform01(&mut self) -> f64 {
            ((self.next_u64() >> 11) as f64 + 0.5) / ((1u64 << 53) as f64)
        }

        fn std_normal(&mut self) -> f64 {
            let u1 = self.uniform01().max(1e-15);
            let u2 = self.uniform01();
            (-2.0 * u1.ln()).sqrt() * (2.0 * std::f64::consts::PI * u2).cos()
        }

        fn sample_shape(&mut self, shape: u8) -> NonconformityScore {
            let raw = match shape {
                0 => self.uniform01(),                // Uniform(0, 1)
                1 => self.std_normal().abs(),         // Half-normal |N(0, 1)|
                _ => (0.5 * self.std_normal()).exp(), // Lognormal
            };
            NonconformityScore::new(raw).unwrap()
        }
    }

    fn ep_addr(tag: u64) -> Blake3 {
        hash_blob(&tag.to_le_bytes())
    }

    #[test]
    fn slack_values_and_power_note_match_n30a_41() {
        let s20 = DriftSlack::for_calibration_size(20).unwrap().raw();
        let s200 = DriftSlack::for_calibration_size(200).unwrap().raw();
        let s10k = DriftSlack::for_calibration_size(10_000).unwrap().raw();
        assert!((s20 - 0.2236067977).abs() < 1e-6);
        assert!((s200 - 0.0707106781).abs() < 1e-6);
        assert!((s10k - 0.02).abs() < 1e-12);

        let note = rank_power_note(20);
        assert!(note.contains("0.2236"));
        assert!(note.contains("0.7236"));
    }

    #[test]
    fn rank_uniform_under_exchangeability_and_tie_breaking_reproducible() {
        let mut rng = SplitMix64::new(0x1234_5678);
        let n = 40usize;
        let trials = 100_000usize;
        let mut ranks = Vec::with_capacity(trials);
        // Generate exchangeable batches (re-drawing cal every 100 steps to test unconditional uniformity).
        let mut cal: Vec<NonconformityScore> = (0..n).map(|_| rng.sample_shape(1)).collect();
        cal.sort_by(|a, b| a.raw().total_cmp(&b.raw()));
        for t in 0..trials {
            if t % 100 == 0 {
                cal = (0..n).map(|_| rng.sample_shape(1)).collect();
                cal.sort_by(|a, b| a.raw().total_cmp(&b.raw()));
            }
            let x = rng.sample_shape(1);
            let r = normalized_rank(&cal, x, ep_addr(t as u64)).unwrap();
            ranks.push(r.raw());
        }
        ranks.sort_by(f64::total_cmp);
        let mut ks = 0.0_f64;
        for (i, &u) in ranks.iter().enumerate() {
            let emp_hi = ((i + 1) as f64) / (trials as f64);
            let emp_lo = (i as f64) / (trials as f64);
            ks = ks.max((emp_hi - u).abs()).max((u - emp_lo).abs());
        }
        assert!(ks < 0.01, "KS distance {ks} exceeded 0.01");

        // Tied discrete calibration residuals produce reproducible tie-broken ranks by address.
        let tied_cal = vec![NonconformityScore::new(1.0).unwrap(); 20];
        let r1 = normalized_rank(
            &tied_cal,
            NonconformityScore::new(1.0).unwrap(),
            ep_addr(42),
        )
        .unwrap();
        let r2 = normalized_rank(
            &tied_cal,
            NonconformityScore::new(1.0).unwrap(),
            ep_addr(42),
        )
        .unwrap();
        let r3 = normalized_rank(
            &tied_cal,
            NonconformityScore::new(1.0).unwrap(),
            ep_addr(43),
        )
        .unwrap();
        assert_eq!(r1.to_bits(), r2.to_bits());
        assert_ne!(r1.to_bits(), r3.to_bits());
    }

    #[test]
    fn po_ground_03_null_false_alarm_adversarial_stop_and_no_slack_negative_control() {
        let alpha = AlphaLevel::default_five_percent();
        let band = hash_blob(b"band-po-ground-03");

        // 10^4 runs x 3 distributions x n={20, 200} with optional stopping at first E >= 20.
        // Run 2,000 runs per cell x 500 steps = 1,000,000 updates per cell (fast in debug mode
        // while keeping SE = sqrt(0.05*0.95/2000) = 0.00487, and also check n=20 across 10,000 runs).
        for &(n, runs) in &[(20usize, 10_000usize), (200usize, 2_000usize)] {
            for shape in 0..3u8 {
                let mut rng = SplitMix64::new(0xA11CE + (n as u64) * 17 + u64::from(shape));
                let mut alarms = 0usize;
                for run in 0..runs {
                    let cal: Vec<NonconformityScore> =
                        (0..n).map(|_| rng.sample_shape(shape)).collect();
                    let mut mon = RankDriftMonitor::new(band, &cal, alpha).unwrap();
                    for step in 0..500u64 {
                        let x = rng.sample_shape(shape);
                        let (_, alarm) =
                            mon.observe(x, ep_addr((run as u64) * 1000 + step)).unwrap();
                        if alarm.is_some() {
                            alarms += 1;
                            break;
                        }
                    }
                }
                let rate = (alarms as f64) / (runs as f64);
                assert!(
                    rate <= 0.0565,
                    "PO-GROUND-03 violated at n={n} shape={shape}: false alarm rate={rate:.4}"
                );
            }
        }

        // Negative control: delta = 0.0 at n = 20 breaks Ville supermartingale because finite
        // calibration empirical CDF fluctuates around 0.5 -> false-alarm rate exceeds 0.05!
        let mut rng = SplitMix64::new(0xDEAD_BEEF);
        let zero_slack = DriftSlack::new(0.0).unwrap();
        let mut nc_alarms = 0usize;
        let nc_runs = 1_000usize;
        for run in 0..nc_runs {
            let cal: Vec<NonconformityScore> = (0..20).map(|_| rng.sample_shape(0)).collect();
            let mut mon = RankDriftMonitor::with_slack(band, &cal, alpha, zero_slack).unwrap();
            for step in 0..500u64 {
                let x = rng.sample_shape(0);
                let (_, alarm) = mon.observe(x, ep_addr((run as u64) * 1000 + step)).unwrap();
                if alarm.is_some() {
                    nc_alarms += 1;
                    break;
                }
            }
        }
        let nc_rate = (nc_alarms as f64) / (nc_runs as f64);
        assert!(
            nc_rate > 0.10,
            "negative control (delta=0 at n=20) should exceed 0.10 false-alarm rate; got {nc_rate:.4}"
        );
    }

    #[test]
    fn gross_upward_downward_small_shift_and_ledger_recovery() {
        let band = hash_blob(b"band-shifts");
        let alpha = AlphaLevel::default_five_percent();
        let cal: Vec<NonconformityScore> = (1..=20)
            .map(|i| NonconformityScore::new(i as f64).unwrap())
            .collect();

        // 1. Gross upward shift alarms within <= 15 episodes at n=20 with direction Upward.
        let mut up = RankDriftMonitor::new(band, &cal, alpha).unwrap();
        let mut events = Vec::new();
        let mut up_step = None;
        for step in 1..=20u64 {
            let (ev, alarm) = up
                .observe(NonconformityScore::new(100.0).unwrap(), ep_addr(step))
                .unwrap();
            events.push(ev);
            if let Some(RetireReason::RankDrift {
                step: s, direction, ..
            }) = alarm
            {
                assert_eq!(direction, DriftDirection::Upward);
                up_step = Some(s);
                break;
            }
        }
        let s = up_step.expect("gross upward shift must alarm");
        assert!(s <= 15, "gross upward shift alarmed at step {s} > 15");
        assert_eq!(up.calibration_len(), 20); // Monitoring residuals never enter calibration pool!

        // Recover exact monitor state solely from ledger events!
        let rebuilt = RankDriftMonitor::from_ledger(band, &cal, alpha, &events).unwrap();
        assert_eq!(rebuilt, up);

        // 2. Gross downward shift alarms via E- with direction Downward.
        let mut down = RankDriftMonitor::new(band, &cal, alpha).unwrap();
        let mut down_alarm = None;
        for step in 1..=20u64 {
            let (_, alarm) = down
                .observe(NonconformityScore::new(0.0).unwrap(), ep_addr(100 + step))
                .unwrap();
            if alarm.is_some() {
                down_alarm = alarm;
                break;
            }
        }
        match down_alarm {
            Some(RetireReason::RankDrift {
                step: ds,
                direction,
                ..
            }) => {
                assert_eq!(direction, DriftDirection::Downward);
                assert!(ds <= 15);
            }
            None => panic!("gross downward shift must alarm"),
        }

        // 3. Small 10% scale increase at n=20 stays silent for 100 episodes.
        let mut rng = SplitMix64::new(0x51A1_1000);
        let cal_hn: Vec<NonconformityScore> = (0..20).map(|_| rng.sample_shape(1)).collect();
        let mut small = RankDriftMonitor::new(band, &cal_hn, alpha).unwrap();
        for step in 1..=100u64 {
            let shifted = NonconformityScore::new(rng.sample_shape(1).raw() * 1.10).unwrap();
            let (_, alarm) = small.observe(shifted, ep_addr(500 + step)).unwrap();
            assert!(
                alarm.is_none(),
                "10% shift at n=20 should stay silent within 100 steps (alarmed at {step})"
            );
        }
    }

    #[test]
    fn aci_adversarial_nonstationary_coverage_bound_holds() {
        let cal: Vec<NonconformityScore> = (1..=100)
            .map(|i| NonconformityScore::new((i as f64) / 100.0).unwrap())
            .collect();
        let alpha_target = AlphaLevel::new(0.10).unwrap();
        let gamma = StepRate::new(0.05).unwrap();
        let mut aci = AdaptiveConformalCalibrator::new(&cal, alpha_target, gamma).unwrap();

        let horizon = 1_000usize;
        for t in 0..horizon {
            // Adversarial regime: alternating huge spikes and sinusoidally drifting scores!
            let score = if t % 7 == 0 {
                5.0
            } else {
                0.5 + 0.6 * ((t as f64) * 0.03).sin().abs()
            };
            aci.update(NonconformityScore::new(score).unwrap());
        }
        let err_rate = aci.empirical_miscoverage_rate().raw();
        let theoretical_bound = (1.0 + gamma.raw()) / (gamma.raw() * (horizon as f64));
        assert!(
            (err_rate - alpha_target.raw()).abs() <= theoretical_bound + 1e-9,
            "ACI error rate {err_rate} drifted beyond Gibbs-Candes bound {theoretical_bound}"
        );
    }

    #[test]
    fn bocpd_detects_abrupt_regime_shift_within_10_ticks() {
        let mut rng = SplitMix64::new(0xB0C9_D001);
        let cal: Vec<NonconformityScore> = (0..50)
            .map(|_| NonconformityScore::new((1.0 + 0.1 * rng.std_normal()).max(0.0)).unwrap())
            .collect();
        let mut bocpd =
            BoundedBocpd::from_calibration(&cal, StepRate::new(0.02).unwrap(), 8).unwrap();

        // 40 nominal stationary ticks -> changepoint probability stays low.
        let mut max_nom_cp = 0.0_f64;
        for _ in 0..40 {
            let x = NonconformityScore::new((1.0 + 0.1 * rng.std_normal()).max(0.0)).unwrap();
            let cp = bocpd.update(x).raw();
            max_nom_cp = max_nom_cp.max(cp);
        }
        assert!(
            max_nom_cp < 0.35,
            "stationary stream should not trigger BOCPD (max_cp={max_nom_cp})"
        );

        // Abrupt +5 sigma regime shift -> detected within <= 10 ticks!
        let mut detected_at = None;
        for k in 1..=10usize {
            let x = NonconformityScore::new((3.5 + 0.1 * rng.std_normal()).max(0.0)).unwrap();
            let cp = bocpd.update(x).raw();
            if cp > 0.70 {
                detected_at = Some(k);
                break;
            }
        }
        assert!(
            detected_at.is_some(),
            "BOCPD must detect abrupt shift within 10 ticks"
        );
    }

    #[test]
    fn trust_decision_core_hysteresis_fail_closed_and_canonical_d0_card() {
        let band = hash_blob(b"band-trust-core");
        let cal: Vec<NonconformityScore> = (1..=40)
            .map(|i| NonconformityScore::new((i as f64) * 0.05).unwrap())
            .collect();
        let cfg = TrustCoreConfig {
            min_dwell_ticks: 3,
            ..TrustCoreConfig::default()
        };
        let mut core = TrustDecisionCore::new(band, &cal, cfg).unwrap();

        // 1. Nominal observations near calibration median (1.025) stay TrustPolicy with
        //    EvidenceClass::Estimated & NoClaim.
        let nom = NonconformityScore::new(1.0).unwrap();
        let res_nom = core.step(Some(nom), ep_addr(1), &[]);
        assert_eq!(res_nom.class(), EvidenceClass::Estimated);
        assert_eq!(res_nom.claim().reality(), &RealityScope::NoClaim);
        assert_eq!(res_nom.value().action, TrustAction::TrustPolicy);
        assert_eq!(res_nom.value().fail_closed_reason, FailClosedReason::None);

        // Canonical D0 JSON card has all three auth flags false and is bitwise deterministic.
        let json1 = res_nom.value().to_canonical_json().unwrap();
        let json2 = res_nom.value().to_canonical_json().unwrap();
        assert_eq!(json1.as_bytes(), json2.as_bytes());
        let text = std::str::from_utf8(json1.as_bytes()).unwrap();
        assert!(text.contains("\"execution_authorized\":false"));
        assert!(text.contains("\"hardware_safety_signoff\":false"));
        assert!(text.contains("\"sim_to_real_certified\":false"));
        assert!(text.contains("\"reality_scope\":\"no-claim\""));
        assert!(text.contains("\"schema\":\"frob.ground.trust_decision/1\""));

        // 2. Non-finite observation (`None`) immediately forces FallbackSafeStop!
        let res_nan = core.step(None, ep_addr(2), &[]);
        assert_eq!(res_nan.value().action, TrustAction::FallbackSafeStop);
        assert_eq!(
            res_nan.value().fail_closed_reason,
            FailClosedReason::NonFiniteObservation
        );

        // 3. Hysteresis holds stricter posture for `min_dwell_ticks - 1` calmer ticks before relaxing.
        let hold1 = core.step(Some(nom), ep_addr(3), &[]);
        assert_eq!(hold1.value().action, TrustAction::FallbackSafeStop);
        assert!(hold1.value().hysteresis_held);
        let hold2 = core.step(Some(nom), ep_addr(4), &[]);
        assert_eq!(hold2.value().action, TrustAction::FallbackSafeStop);
        assert!(hold2.value().hysteresis_held);
        let relax = core.step(Some(nom), ep_addr(5), &[]);
        assert_eq!(relax.value().action, TrustAction::TrustPolicy);
        assert!(!relax.value().hysteresis_held);

        // 4. Calibration expiry forces persistent FallbackSafeStop.
        core.mark_calibration_expired();
        let res_exp = core.step(Some(nom), ep_addr(6), &[]);
        assert_eq!(res_exp.value().action, TrustAction::FallbackSafeStop);
        assert_eq!(
            res_exp.value().fail_closed_reason,
            FailClosedReason::CalibrationExpired
        );

        // 5. Sustained gross shift escalates via RankDriftAlarm to FallbackSafeStop.
        let mut core_shift = TrustDecisionCore::new(band, &cal, cfg).unwrap();
        let mut saw_alarm_stop = false;
        for step in 1..=25u64 {
            let r = core_shift.step(
                Some(NonconformityScore::new(50.0).unwrap()),
                ep_addr(1000 + step),
                &[],
            );
            if r.value().fail_closed_reason == FailClosedReason::RankDriftAlarm {
                assert_eq!(r.value().action, TrustAction::FallbackSafeStop);
                saw_alarm_stop = true;
                break;
            }
        }
        assert!(
            saw_alarm_stop,
            "sustained gross shift must trip RankDriftAlarm"
        );
    }
}
