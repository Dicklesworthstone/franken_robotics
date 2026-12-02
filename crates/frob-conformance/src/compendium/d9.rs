#![deny(unsafe_code)]

//! Appendix D.9 exact-rational oracles: time to an answer, speed-up bounds,
//! and capacity (`N12-49`).
//!
//! Covers the nine non-thesis rows of `registries/compendium/d9.toml`:
//! 1. Restricted mean time and the ratio (`restricted_mean_time_and_ratio`)
//! 2. Rate ratio (`rate_ratio`, explicitly separate from restricted-time ratio)
//! 3. Smallest suite for a population claim (`smallest_suite_for_population_claim`)
//! 4. Recovery ratio (`recovery_ratio`)
//! 5. Padding overhead (`padding_overhead`)
//! 6. Bucket bounds (`bucket_bounds`)
//! 7. Mixing ratio (`mixing_ratio`)
//! 8. Units of throughput (`units_of_throughput`, plus `format_throughput_row`)
//! 9. Scene memory (`scene_memory`, plus narrow-band guard)
//!
//! The five thesis ceiling rows (`completion_cap`, `general_bound`,
//! `step_share_ceiling`, `turn_cap`, `compute_per_decision`, plus
//! `residual_ceiling`) live exclusively in `frob_conformance::thesis` (`N00-17`)
//! and are NOT duplicated here.
//!
//! Pure `std` + `crate::compendium::rat`, zero `unsafe`, zero floating point,
//! determinism class D0. Every oracle returns its exact rational value alongside
//! the inputs that produced it.

use std::fmt;

use crate::compendium::rat::{Rat, r, ri};

/// Domain and invariant errors returned by D.9 oracles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum D9Error {
    /// An input violated a domain constraint (empty slice, non-positive denominator, etc.).
    InvalidDomain {
        oracle: &'static str,
        detail: String,
    },
    /// Cold and warm runs may not be compared inside a single restricted-time ratio.
    RegimeMismatch {
        rival: RunRegime,
        candidate: RunRegime,
    },
    /// The word "ten-fold" attaches only to the restricted-time ratio, never the rate ratio.
    WrongEstimandForTenfold { claimed: EstimandLabel },
    /// Population-claim suite size `n_families` is below the distribution-free lower bound.
    InsufficientSuiteForPopulationClaim {
        n_families: u32,
        min_families: u32,
        alpha: Rat,
    },
    /// Recovery ratio is defined only when `F` strictly beats baseline `B` (`T_F < T_B`).
    SystemDoesNotBeatBaseline { baseline_b: Rat, system_f: Rat },
    /// A throughput table row mixed incompatible units (e.g. world-steps/s and env-steps/s).
    MixedThroughputUnits {
        first: ThroughputUnit,
        other: ThroughputUnit,
    },
    /// A narrow-band memory figure was quoted as the dense field memory.
    NarrowBandQuotedAsDense { quoted_bytes: Rat, dense_bytes: Rat },
}

impl D9Error {
    fn domain(oracle: &'static str, detail: impl Into<String>) -> Self {
        Self::InvalidDomain {
            oracle,
            detail: detail.into(),
        }
    }
}

impl fmt::Display for D9Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidDomain { oracle, detail } => write!(f, "{oracle}: {detail}"),
            Self::RegimeMismatch { rival, candidate } => write!(
                f,
                "cold and warm runs are separate results (rival={rival:?}, candidate={candidate:?})"
            ),
            Self::WrongEstimandForTenfold { claimed } => write!(
                f,
                "ten-fold attaches to RestrictedMeanTimeRatio only, refused {claimed:?}"
            ),
            Self::InsufficientSuiteForPopulationClaim {
                n_families,
                min_families,
                alpha,
            } => write!(
                f,
                "population claim at alpha={alpha} requires >= {min_families} families, got {n_families}"
            ),
            Self::SystemDoesNotBeatBaseline {
                baseline_b,
                system_f,
            } => write!(
                f,
                "recovery ratio undefined when system F ({system_f}) does not beat baseline B ({baseline_b})"
            ),
            Self::MixedThroughputUnits { first, other } => write!(
                f,
                "throughput table row cannot mix units {first:?} and {other:?}"
            ),
            Self::NarrowBandQuotedAsDense {
                quoted_bytes,
                dense_bytes,
            } => write!(
                f,
                "quoted bytes ({quoted_bytes}) do not match dense scene memory ({dense_bytes})"
            ),
        }
    }
}

impl std::error::Error for D9Error {}

// ============================================================================
// Row 1: Restricted mean time and the ratio
// ============================================================================

/// Execution warmth regime: cold and warm runs are reported separately.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunRegime {
    Cold,
    Warm,
}

/// Outcome of one mission entering a restricted mean time computation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MissionOutcome {
    /// Mission resolved in exact elapsed time `t >= 0` (clamped at deadline `H`).
    Resolved(Rat),
    /// Mission did not resolve within deadline `H`; costs `H`.
    Unresolved,
}

/// Exact restricted mean time result for a single arm, carrying its inputs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RmtArmReport {
    pub regime: RunRegime,
    pub deadline: Rat,
    pub outcomes: Vec<MissionOutcome>,
    pub rmt: Rat,
    pub unresolved_count: usize,
    pub total_count: usize,
}

/// Exact restricted mean time ratio `R = RMT_rival / RMT_frob`, carrying its inputs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RmtRatioReport {
    pub estimand: EstimandLabel,
    pub regime: RunRegime,
    pub deadline: Rat,
    pub rival: RmtArmReport,
    pub candidate: RmtArmReport,
    pub ratio: Rat,
}

/// Compute `RMT = E[min(T, H)]` in exact rational arithmetic; unresolved missions cost `H`.
pub fn restricted_mean_time(
    outcomes: &[MissionOutcome],
    deadline: &Rat,
    regime: RunRegime,
) -> Result<RmtArmReport, D9Error> {
    if outcomes.is_empty() {
        return Err(D9Error::domain(
            "restricted_mean_time",
            "outcomes must be non-empty",
        ));
    }
    if !deadline.is_pos() {
        return Err(D9Error::domain(
            "restricted_mean_time",
            format!("deadline H must be strictly positive, got {deadline}"),
        ));
    }

    let mut total = Rat::zero();
    let mut unresolved_count = 0usize;
    for (idx, outcome) in outcomes.iter().enumerate() {
        match outcome {
            MissionOutcome::Resolved(t) => {
                if t.is_neg() {
                    return Err(D9Error::domain(
                        "restricted_mean_time",
                        format!("outcome[{idx}] has negative time {t}"),
                    ));
                }
                if t <= deadline {
                    total = &total + t;
                } else {
                    unresolved_count += 1;
                    total = &total + deadline;
                }
            }
            MissionOutcome::Unresolved => {
                unresolved_count += 1;
                total = &total + deadline;
            }
        }
    }

    let n = Rat::from_i128(outcomes.len() as i128, 1);
    let rmt = &total / &n;
    Ok(RmtArmReport {
        regime,
        deadline: deadline.clone(),
        outcomes: outcomes.to_vec(),
        rmt,
        unresolved_count,
        total_count: outcomes.len(),
    })
}

/// Compute `R = E[min(T_rival, H)] / E[min(T_frob, H)]` at a common deadline `H`
/// and matching run regime (cold vs cold, or warm vs warm).
pub fn restricted_mean_time_and_ratio(
    rival_outcomes: &[MissionOutcome],
    rival_regime: RunRegime,
    candidate_outcomes: &[MissionOutcome],
    candidate_regime: RunRegime,
    deadline: &Rat,
) -> Result<RmtRatioReport, D9Error> {
    if rival_regime != candidate_regime {
        return Err(D9Error::RegimeMismatch {
            rival: rival_regime,
            candidate: candidate_regime,
        });
    }
    let rival = restricted_mean_time(rival_outcomes, deadline, rival_regime)?;
    let candidate = restricted_mean_time(candidate_outcomes, deadline, candidate_regime)?;
    if !candidate.rmt.is_pos() {
        return Err(D9Error::domain(
            "restricted_mean_time_and_ratio",
            format!(
                "candidate RMT must be strictly positive, got {}",
                candidate.rmt
            ),
        ));
    }
    let ratio = &rival.rmt / &candidate.rmt;
    Ok(RmtRatioReport {
        estimand: EstimandLabel::RestrictedMeanTimeRatio,
        regime: rival_regime,
        deadline: deadline.clone(),
        rival,
        candidate,
        ratio,
    })
}

/// Faulty estimator for negative-control testing: drops unresolved missions from the mean.
pub fn mean_dropping_unresolved(
    outcomes: &[MissionOutcome],
    deadline: &Rat,
) -> Result<Rat, D9Error> {
    if !deadline.is_pos() {
        return Err(D9Error::domain(
            "mean_dropping_unresolved",
            format!("deadline H must be strictly positive, got {deadline}"),
        ));
    }
    let mut sum = Rat::zero();
    let mut count = 0i128;
    for outcome in outcomes {
        if let MissionOutcome::Resolved(t) = outcome {
            if t.is_neg() {
                return Err(D9Error::domain(
                    "mean_dropping_unresolved",
                    format!("negative time {t}"),
                ));
            }
            if t <= deadline {
                sum = &sum + t;
                count += 1;
            }
        }
    }
    if count == 0 {
        return Err(D9Error::domain(
            "mean_dropping_unresolved",
            "no resolved missions to average",
        ));
    }
    Ok(&sum / &Rat::from_i128(count, 1))
}

// ============================================================================
// Row 3: Rate ratio (distinct estimand from restricted-time ratio)
// ============================================================================

/// Explicit estimand label ensuring the rate ratio and restricted-time ratio never share a name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EstimandLabel {
    RestrictedMeanTimeRatio,
    RateRatio,
}

/// Arm input for [`rate_ratio`]: accepted mission count and total makespan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RateArmInput {
    pub accepted: u64,
    pub makespan: Rat,
}

/// Exact rate ratio `R_rate = (accepted_frob / makespan_frob) / (accepted_rival / makespan_rival)`,
/// carrying both arm inputs and intermediate rates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RateRatioReport {
    pub estimand: EstimandLabel,
    pub rival: RateArmInput,
    pub candidate: RateArmInput,
    pub rival_rate: Rat,
    pub candidate_rate: Rat,
    pub rate_ratio: Rat,
}

/// Labelled pair comparing the restricted-time ratio and the rate ratio on the same two-arm fixture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DualEstimandComparison {
    pub deadline: Rat,
    pub restricted_mean_time_ratio: RmtRatioReport,
    pub rate_ratio: RateRatioReport,
}

/// Compute `R_rate = (accepted_frob / makespan_frob) / (accepted_rival / makespan_rival)`.
///
/// Separate API from [`restricted_mean_time_and_ratio`]; carries [`EstimandLabel::RateRatio`].
pub fn rate_ratio(
    rival: RateArmInput,
    candidate: RateArmInput,
) -> Result<RateRatioReport, D9Error> {
    if rival.accepted == 0 {
        return Err(D9Error::domain(
            "rate_ratio",
            "rival accepted mission count must be > 0",
        ));
    }
    if candidate.accepted == 0 {
        return Err(D9Error::domain(
            "rate_ratio",
            "candidate accepted mission count must be > 0",
        ));
    }
    if !rival.makespan.is_pos() {
        return Err(D9Error::domain(
            "rate_ratio",
            format!(
                "rival makespan must be strictly positive, got {}",
                rival.makespan
            ),
        ));
    }
    if !candidate.makespan.is_pos() {
        return Err(D9Error::domain(
            "rate_ratio",
            format!(
                "candidate makespan must be strictly positive, got {}",
                candidate.makespan
            ),
        ));
    }

    let rival_acc = Rat::from_i128(i128::from(rival.accepted), 1);
    let cand_acc = Rat::from_i128(i128::from(candidate.accepted), 1);
    let rival_rate = &rival_acc / &rival.makespan;
    let candidate_rate = &cand_acc / &candidate.makespan;
    let ratio = &candidate_rate / &rival_rate;

    Ok(RateRatioReport {
        estimand: EstimandLabel::RateRatio,
        rival,
        candidate,
        rival_rate,
        candidate_rate,
        rate_ratio: ratio,
    })
}

/// Compute both labelled estimands (`RestrictedMeanTimeRatio` and `RateRatio`) on a
/// two-arm serial fixture where each mission runs up to `deadline`.
pub fn compare_rmt_and_rate_ratios(
    rival_outcomes: &[MissionOutcome],
    candidate_outcomes: &[MissionOutcome],
    deadline: &Rat,
    regime: RunRegime,
) -> Result<DualEstimandComparison, D9Error> {
    let rmt_report = restricted_mean_time_and_ratio(
        rival_outcomes,
        regime,
        candidate_outcomes,
        regime,
        deadline,
    )?;

    let rival_accepted = (rmt_report.rival.total_count - rmt_report.rival.unresolved_count) as u64;
    let cand_accepted =
        (rmt_report.candidate.total_count - rmt_report.candidate.unresolved_count) as u64;
    let rival_makespan =
        &rmt_report.rival.rmt * &Rat::from_i128(rmt_report.rival.total_count as i128, 1);
    let cand_makespan =
        &rmt_report.candidate.rmt * &Rat::from_i128(rmt_report.candidate.total_count as i128, 1);

    let rate_report = rate_ratio(
        RateArmInput {
            accepted: rival_accepted,
            makespan: rival_makespan,
        },
        RateArmInput {
            accepted: cand_accepted,
            makespan: cand_makespan,
        },
    )?;

    Ok(DualEstimandComparison {
        deadline: deadline.clone(),
        restricted_mean_time_ratio: rmt_report,
        rate_ratio: rate_report,
    })
}

/// Guard enforcing that the word "ten-fold" attaches only to `RestrictedMeanTimeRatio`.
pub fn check_tenfold_estimand_label(label: EstimandLabel) -> Result<(), D9Error> {
    match label {
        EstimandLabel::RestrictedMeanTimeRatio => Ok(()),
        EstimandLabel::RateRatio => Err(D9Error::WrongEstimandForTenfold { claimed: label }),
    }
}

// ============================================================================
// Row 4: Smallest suite for a population claim
// ============================================================================

/// Exact integer-power suite-size lower bound `(10/11)^n <= alpha`, carrying its inputs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SmallestSuiteReport {
    pub alpha: Rat,
    pub min_families: u32,
    pub power_at_min: Rat,
    pub power_at_prev: Option<Rat>,
}

/// Compute the smallest `n >= 1` such that `(10/11)^n <= alpha` using exact integer powers.
pub fn smallest_suite_for_population_claim(alpha: &Rat) -> Result<SmallestSuiteReport, D9Error> {
    let one = Rat::one();
    if !alpha.is_pos() || alpha >= &one {
        return Err(D9Error::domain(
            "smallest_suite_for_population_claim",
            format!("one-sided level alpha must be in (0, 1), got {alpha}"),
        ));
    }

    let base = r(10, 11);
    let mut prev: Option<Rat> = None;
    let mut cur = base.clone();
    let mut n: u32 = 1;
    const MAX_N: u32 = 10_000;

    while &cur > alpha {
        if n >= MAX_N {
            return Err(D9Error::domain(
                "smallest_suite_for_population_claim",
                format!("alpha {alpha} exceeds exact power search cap {MAX_N}"),
            ));
        }
        prev = Some(cur.clone());
        cur = &cur * &base;
        n += 1;
    }

    Ok(SmallestSuiteReport {
        alpha: alpha.clone(),
        min_families: n,
        power_at_min: cur,
        power_at_prev: prev,
    })
}

/// Verify that `n_families` satisfies the distribution-free population-claim floor at `alpha`.
pub fn check_population_claim_suite_size(
    n_families: u32,
    alpha: &Rat,
) -> Result<SmallestSuiteReport, D9Error> {
    let report = smallest_suite_for_population_claim(alpha)?;
    if n_families < report.min_families {
        return Err(D9Error::InsufficientSuiteForPopulationClaim {
            n_families,
            min_families: report.min_families,
            alpha: alpha.clone(),
        });
    }
    Ok(report)
}

// ============================================================================
// Row 5: Recovery ratio
// ============================================================================

/// Exact recovery ratio `r = (B - W) / (B - F)` for baseline `B`, composed `W`, and system `F`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryRatioReport {
    pub baseline_b: Rat,
    pub composed_w: Rat,
    pub system_f: Rat,
    pub recovery_ratio: Rat,
}

/// Compute `r = (B - W) / (B - F)` in exact rational arithmetic.
///
/// Refuses whenever `F` does not strictly beat `B` (`system_f >= baseline_b`).
pub fn recovery_ratio(
    baseline_b: &Rat,
    composed_w: &Rat,
    system_f: &Rat,
) -> Result<RecoveryRatioReport, D9Error> {
    if !baseline_b.is_pos() {
        return Err(D9Error::domain(
            "recovery_ratio",
            format!("baseline B must be strictly positive, got {baseline_b}"),
        ));
    }
    if composed_w.is_neg() {
        return Err(D9Error::domain(
            "recovery_ratio",
            format!("composed incumbent W must be non-negative, got {composed_w}"),
        ));
    }
    if system_f.is_neg() {
        return Err(D9Error::domain(
            "recovery_ratio",
            format!("system F must be non-negative, got {system_f}"),
        ));
    }
    if system_f >= baseline_b {
        return Err(D9Error::SystemDoesNotBeatBaseline {
            baseline_b: baseline_b.clone(),
            system_f: system_f.clone(),
        });
    }

    let num = baseline_b - composed_w;
    let den = baseline_b - system_f;
    let ratio = &num / &den;

    Ok(RecoveryRatioReport {
        baseline_b: baseline_b.clone(),
        composed_w: composed_w.clone(),
        system_f: system_f.clone(),
        recovery_ratio: ratio,
    })
}

/// Maximum composed-incumbent measure `W` that achieves recovery ratio `>= target_r`:
/// `W <= B - target_r * (B - F)`.
pub fn composed_threshold_for_recovery(
    baseline_b: &Rat,
    system_f: &Rat,
    target_r: &Rat,
) -> Result<Rat, D9Error> {
    if !baseline_b.is_pos() || system_f.is_neg() {
        return Err(D9Error::domain(
            "composed_threshold_for_recovery",
            "baseline B must be > 0 and system F >= 0",
        ));
    }
    if system_f >= baseline_b {
        return Err(D9Error::SystemDoesNotBeatBaseline {
            baseline_b: baseline_b.clone(),
            system_f: system_f.clone(),
        });
    }
    let gap = baseline_b - system_f;
    Ok(baseline_b - &(target_r * &gap))
}

// ============================================================================
// Row 10: Padding overhead
// ============================================================================

/// Exact padding overhead `Omega_p = L_max^p / E[L^p]` and its bounds `1/r <= Omega_p <= r^(-p)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaddingOverheadReport {
    pub lengths: Vec<Rat>,
    pub exponent_p: u32,
    pub l_max: Rat,
    pub mean_length: Rat,
    pub fill_ratio_r: Rat,
    pub omega_p: Rat,
    pub lower_bound: Rat,
    pub upper_bound: Rat,
}

/// Compute `Omega_p = L_max^p / E[L^p]`, `r = E[L] / L_max`, and the exact bounds
/// `1/r <= Omega_p <= r^(-p)` for `1 <= p <= 3`.
pub fn padding_overhead(
    lengths: &[Rat],
    exponent_p: u32,
) -> Result<PaddingOverheadReport, D9Error> {
    if lengths.is_empty() {
        return Err(D9Error::domain(
            "padding_overhead",
            "cohort lengths must be non-empty",
        ));
    }
    if !(1..=3).contains(&exponent_p) {
        return Err(D9Error::domain(
            "padding_overhead",
            format!("exponent p must be in 1..=3, got {exponent_p}"),
        ));
    }

    let mut l_max = Rat::zero();
    let mut sum_l = Rat::zero();
    let mut sum_lp = Rat::zero();
    for (idx, len) in lengths.iter().enumerate() {
        if !len.is_pos() {
            return Err(D9Error::domain(
                "padding_overhead",
                format!("length[{idx}] must be strictly positive, got {len}"),
            ));
        }
        if len > &l_max {
            l_max = len.clone();
        }
        sum_l = &sum_l + len;
        sum_lp = &sum_lp + &len.powu(exponent_p);
    }

    let n = Rat::from_i128(lengths.len() as i128, 1);
    let mean_length = &sum_l / &n;
    let mean_lp = &sum_lp / &n;
    let fill_ratio_r = &mean_length / &l_max;
    let omega_p = &l_max.powu(exponent_p) / &mean_lp;
    let lower_bound = &Rat::one() / &fill_ratio_r;
    let upper_bound = lower_bound.powu(exponent_p);

    Ok(PaddingOverheadReport {
        lengths: lengths.to_vec(),
        exponent_p,
        l_max,
        mean_length,
        fill_ratio_r,
        omega_p,
        lower_bound,
        upper_bound,
    })
}

// ============================================================================
// Row 11: Bucket bounds
// ============================================================================

/// Exact inside-bucket overhead caps for a bucket ratio `q >= 1`: linear `q`, cubic `q^3`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BucketCapsReport {
    pub bucket_ratio_q: Rat,
    pub linear_cap: Rat,
    pub cubic_cap: Rat,
}

/// Exact bucket break-even evaluation: `N * tau * (Omega - Omega_b) > (B - 1) * c_L`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BucketBreakevenReport {
    pub n_steps: Rat,
    pub tau: Rat,
    pub omega_coarse: Rat,
    pub omega_fine: Rat,
    pub buckets_b: u64,
    pub launch_cost_cl: Rat,
    pub saved_compute: Rat,
    pub extra_launch_cost: Rat,
    pub finer_plan_wins: bool,
}

/// Combined bucket-caps and break-even report carrying all inputs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BucketBoundsReport {
    pub caps: BucketCapsReport,
    pub breakeven: BucketBreakevenReport,
}

/// Compute linear (`q`) and cubic (`q^3`) inside-bucket overhead caps for `q >= 1`.
pub fn bucket_caps(bucket_ratio_q: &Rat) -> Result<BucketCapsReport, D9Error> {
    if bucket_ratio_q < &Rat::one() {
        return Err(D9Error::domain(
            "bucket_caps",
            format!("bucket ratio q must be >= 1, got {bucket_ratio_q}"),
        ));
    }
    Ok(BucketCapsReport {
        bucket_ratio_q: bucket_ratio_q.clone(),
        linear_cap: bucket_ratio_q.clone(),
        cubic_cap: bucket_ratio_q.powu(3),
    })
}

/// Evaluate whether a `B`-bucket plan beats a coarser plan:
/// `N * tau * (Omega - Omega_b) > (B - 1) * c_L`.
pub fn bucket_breakeven(
    n_steps: &Rat,
    tau: &Rat,
    omega_coarse: &Rat,
    omega_fine: &Rat,
    buckets_b: u64,
    launch_cost_cl: &Rat,
) -> Result<BucketBreakevenReport, D9Error> {
    if !n_steps.is_pos() {
        return Err(D9Error::domain(
            "bucket_breakeven",
            format!("N must be strictly positive, got {n_steps}"),
        ));
    }
    if !tau.is_pos() {
        return Err(D9Error::domain(
            "bucket_breakeven",
            format!("tau must be strictly positive, got {tau}"),
        ));
    }
    if omega_coarse < &Rat::one() || omega_fine < &Rat::one() {
        return Err(D9Error::domain(
            "bucket_breakeven",
            format!("overheads must be >= 1 (got coarse={omega_coarse}, fine={omega_fine})"),
        ));
    }
    if buckets_b < 1 {
        return Err(D9Error::domain(
            "bucket_breakeven",
            "bucket count B must be >= 1",
        ));
    }
    if launch_cost_cl.is_neg() {
        return Err(D9Error::domain(
            "bucket_breakeven",
            format!("launch cost c_L must be non-negative, got {launch_cost_cl}"),
        ));
    }

    let delta_omega = omega_coarse - omega_fine;
    let saved_compute = &(n_steps * tau) * &delta_omega;
    let extra_buckets = Rat::from_i128(i128::from(buckets_b - 1), 1);
    let extra_launch_cost = &extra_buckets * launch_cost_cl;
    let finer_plan_wins = saved_compute > extra_launch_cost;

    Ok(BucketBreakevenReport {
        n_steps: n_steps.clone(),
        tau: tau.clone(),
        omega_coarse: omega_coarse.clone(),
        omega_fine: omega_fine.clone(),
        buckets_b,
        launch_cost_cl: launch_cost_cl.clone(),
        saved_compute,
        extra_launch_cost,
        finer_plan_wins,
    })
}

/// Evaluate both inside-bucket overhead caps (`q`, `q^3`) and the `B`-bucket break-even inequality.
pub fn bucket_bounds(
    bucket_ratio_q: &Rat,
    n_steps: &Rat,
    tau: &Rat,
    omega_coarse: &Rat,
    omega_fine: &Rat,
    buckets_b: u64,
    launch_cost_cl: &Rat,
) -> Result<BucketBoundsReport, D9Error> {
    let caps = bucket_caps(bucket_ratio_q)?;
    let breakeven = bucket_breakeven(
        n_steps,
        tau,
        omega_coarse,
        omega_fine,
        buckets_b,
        launch_cost_cl,
    )?;
    Ok(BucketBoundsReport { caps, breakeven })
}

// ============================================================================
// Row 12: Mixing ratio
// ============================================================================

/// Exact mixing ratio `D * (c_L + W * tau) / (c_L + Omega * D * W * tau)` with its two limits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MixingRatioReport {
    pub designs_d: u64,
    pub worlds_per_design_w: u64,
    pub launch_cost_cl: Rat,
    pub step_cost_tau: Rat,
    pub padding_omega: Rat,
    pub gain: Rat,
    pub small_w_limit: Rat,
    pub large_w_limit: Rat,
}

/// Compute `D * (c_L + W * tau) / (c_L + Omega * D * W * tau)` in exact rational arithmetic.
pub fn mixing_ratio(
    designs_d: u64,
    worlds_per_design_w: u64,
    launch_cost_cl: &Rat,
    step_cost_tau: &Rat,
    padding_omega: &Rat,
) -> Result<MixingRatioReport, D9Error> {
    if designs_d == 0 {
        return Err(D9Error::domain(
            "mixing_ratio",
            "design count D must be >= 1",
        ));
    }
    if worlds_per_design_w == 0 {
        return Err(D9Error::domain(
            "mixing_ratio",
            "worlds per design W must be >= 1",
        ));
    }
    if launch_cost_cl.is_neg() {
        return Err(D9Error::domain(
            "mixing_ratio",
            format!("launch cost c_L must be non-negative, got {launch_cost_cl}"),
        ));
    }
    if !step_cost_tau.is_pos() {
        return Err(D9Error::domain(
            "mixing_ratio",
            format!("step cost tau must be strictly positive, got {step_cost_tau}"),
        ));
    }
    if padding_omega < &Rat::one() {
        return Err(D9Error::domain(
            "mixing_ratio",
            format!("padding overhead Omega must be >= 1, got {padding_omega}"),
        ));
    }

    let d = Rat::from_i128(i128::from(designs_d), 1);
    let w = Rat::from_i128(i128::from(worlds_per_design_w), 1);
    let w_tau = &w * step_cost_tau;
    let num = &d * &(launch_cost_cl + &w_tau);
    let den = launch_cost_cl + &(&(padding_omega * &d) * &w_tau);
    let gain = &num / &den;
    let large_w_limit = &Rat::one() / padding_omega;
    let small_w_limit = if launch_cost_cl.is_pos() {
        d
    } else {
        large_w_limit.clone()
    };

    Ok(MixingRatioReport {
        designs_d,
        worlds_per_design_w,
        launch_cost_cl: launch_cost_cl.clone(),
        step_cost_tau: step_cost_tau.clone(),
        padding_omega: padding_omega.clone(),
        gain,
        small_w_limit,
        large_w_limit,
    })
}

// ============================================================================
// Row 13: Units of throughput
// ============================================================================

/// Distinct throughput units that must never be mixed in one table row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThroughputUnit {
    WorldStepsPerSecond,
    EnvStepsPerSecond,
    WorldSecondsPerSecond,
}

impl ThroughputUnit {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::WorldStepsPerSecond => "world-steps/s",
            Self::EnvStepsPerSecond => "env-steps/s",
            Self::WorldSecondsPerSecond => "world-seconds/s",
        }
    }
}

/// One labelled throughput cell in a formatted report row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThroughputCell {
    pub label: String,
    pub value: Rat,
    pub unit: ThroughputUnit,
}

/// Exact throughput unit conversions carrying their inputs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThroughputUnitsReport {
    pub step_size_h_s: Rat,
    pub control_period_s: Rat,
    pub world_steps_per_s: Rat,
    pub decimation_d: Rat,
    pub env_steps_per_s: Rat,
    pub world_steps_per_world_second: Rat,
}

/// Convert between `world-steps/s`, `env-steps/s`, and `world-seconds` for fixed `h` and control period.
pub fn units_of_throughput(
    step_size_h_s: &Rat,
    control_period_s: &Rat,
    world_steps_per_s: &Rat,
) -> Result<ThroughputUnitsReport, D9Error> {
    if !step_size_h_s.is_pos() {
        return Err(D9Error::domain(
            "units_of_throughput",
            format!("step size h must be strictly positive, got {step_size_h_s}"),
        ));
    }
    if !control_period_s.is_pos() {
        return Err(D9Error::domain(
            "units_of_throughput",
            format!("control period must be strictly positive, got {control_period_s}"),
        ));
    }
    if control_period_s < step_size_h_s {
        return Err(D9Error::domain(
            "units_of_throughput",
            format!("control period ({control_period_s}) must be >= step size h ({step_size_h_s})"),
        ));
    }
    if world_steps_per_s.is_neg() {
        return Err(D9Error::domain(
            "units_of_throughput",
            format!("world-steps/s must be non-negative, got {world_steps_per_s}"),
        ));
    }

    let decimation_d = control_period_s / step_size_h_s;
    let env_steps_per_s = world_steps_per_s / &decimation_d;
    let world_steps_per_world_second = &Rat::one() / step_size_h_s;

    Ok(ThroughputUnitsReport {
        step_size_h_s: step_size_h_s.clone(),
        control_period_s: control_period_s.clone(),
        world_steps_per_s: world_steps_per_s.clone(),
        decimation_d,
        env_steps_per_s,
        world_steps_per_world_second,
    })
}

/// Format a throughput table row, rejecting any row that mixes throughput units.
pub fn format_throughput_row(cells: &[ThroughputCell]) -> Result<String, D9Error> {
    let Some(first) = cells.first() else {
        return Err(D9Error::domain(
            "format_throughput_row",
            "table row must contain at least one cell",
        ));
    };
    let expected_unit = first.unit;
    let mut parts = Vec::with_capacity(cells.len());
    for cell in cells {
        if cell.unit != expected_unit {
            return Err(D9Error::MixedThroughputUnits {
                first: expected_unit,
                other: cell.unit,
            });
        }
        parts.push(format!(
            "{}={} {}",
            cell.label,
            cell.value,
            cell.unit.as_str()
        ));
    }
    Ok(parts.join(" | "))
}

// ============================================================================
// Row 14: Scene memory
// ============================================================================

/// Representation tag distinguishing dense SDF grids from narrow-band storage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FieldStorageKind {
    Dense,
    NarrowBand { saving_factor: Rat },
}

/// Exact scene-field sample count and 16-bit byte footprint, carrying all inputs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneMemoryReport {
    pub dims_m: [Rat; 3],
    pub spacing_m: Rat,
    pub volume_m3: Rat,
    pub samples: Rat,
    pub bytes: Rat,
    pub megabytes_decimal: Rat,
    pub storage_kind: FieldStorageKind,
}

/// Compute exact dense scene memory: `samples = volume / spacing^3`, `bytes = 2 * samples` (16-bit).
pub fn scene_memory(dims_m: [Rat; 3], spacing_m: &Rat) -> Result<SceneMemoryReport, D9Error> {
    for (axis, dim) in dims_m.iter().enumerate() {
        if !dim.is_pos() {
            return Err(D9Error::domain(
                "scene_memory",
                format!("dimension[{axis}] must be strictly positive, got {dim}"),
            ));
        }
    }
    if !spacing_m.is_pos() {
        return Err(D9Error::domain(
            "scene_memory",
            format!("spacing must be strictly positive, got {spacing_m}"),
        ));
    }

    let [dx, dy, dz] = &dims_m;
    let volume_m3 = &(dx * dy) * dz;
    let cell_vol = spacing_m.powu(3);
    let samples = &volume_m3 / &cell_vol;
    let bytes = &ri(2) * &samples;
    let megabytes_decimal = &bytes / &ri(1_000_000);

    Ok(SceneMemoryReport {
        dims_m,
        spacing_m: spacing_m.clone(),
        volume_m3,
        samples,
        bytes,
        megabytes_decimal,
        storage_kind: FieldStorageKind::Dense,
    })
}

/// Compute narrow-band scene memory for an explicit saving factor in `[1, 5]`.
pub fn narrow_band_scene_memory(
    dims_m: [Rat; 3],
    spacing_m: &Rat,
    saving_factor: &Rat,
) -> Result<SceneMemoryReport, D9Error> {
    if saving_factor < &Rat::one() || saving_factor > &ri(5) {
        return Err(D9Error::domain(
            "narrow_band_scene_memory",
            format!("narrow-band saving factor must be in [1, 5], got {saving_factor}"),
        ));
    }
    let dense = scene_memory(dims_m, spacing_m)?;
    let samples = &dense.samples / saving_factor;
    let bytes = &dense.bytes / saving_factor;
    let megabytes_decimal = &bytes / &ri(1_000_000);

    Ok(SceneMemoryReport {
        dims_m: dense.dims_m,
        spacing_m: dense.spacing_m,
        volume_m3: dense.volume_m3,
        samples,
        bytes,
        megabytes_decimal,
        storage_kind: FieldStorageKind::NarrowBand {
            saving_factor: saving_factor.clone(),
        },
    })
}

/// Guard rejecting a narrow-band memory figure when quoted as the dense scene memory.
pub fn verify_dense_scene_memory_quote(
    quoted_bytes: &Rat,
    dims_m: [Rat; 3],
    spacing_m: &Rat,
) -> Result<SceneMemoryReport, D9Error> {
    let dense = scene_memory(dims_m, spacing_m)?;
    if quoted_bytes != &dense.bytes {
        return Err(D9Error::NarrowBandQuotedAsDense {
            quoted_bytes: quoted_bytes.clone(),
            dense_bytes: dense.bytes,
        });
    }
    Ok(dense)
}
