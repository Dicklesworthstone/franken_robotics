#![deny(unsafe_code)]

//! Audited exact-rational thesis ceiling calculators (`N00-17`).
//!
//! **Source boundary:** this file imports strictly `std` and `frob_cert` so that
//! `score/ceiling.rs` (`N39a-37`) and the replication kit (`N39b-19`) can compile it
//! with a bare `rustc --edition 2021` alongside `frob-cert`'s three arithmetic files
//! (`limits.rs`, `bigint.rs`, `rational.rs`) and no workspace crate.
//!
//! Zero floating-point arithmetic, zero `unsafe`, determinism class D0.

use std::fmt;

use frob_cert::bigint::{ArithError, BigInt};
use frob_cert::rational::Rational;

macro_rules! thesis_planted {
    ($id:expr) => {{
        #[cfg(feature = "planted")]
        {
            crate::planted::is_active($id)
        }
        #[cfg(not(feature = "planted"))]
        {
            false
        }
    }};
}

/// Exact rational alias backed by `frob_cert::rational::Rational`.
pub type Q = Rational;

/// Stable refusal code for out-of-domain calculator inputs.
pub const CODE_DOMAIN: &str = "thesis.domain";
/// Stable refusal code when `compose` sees a lever measured on work removed by an earlier lever.
pub const CODE_COMPOSE_REMOVED_WORK: &str = "thesis.compose-removed-work";
/// Stable refusal code when a disqualified arm (false certificate) enters a ratio.
pub const CODE_DISQUALIFIED: &str = "thesis.disqualified-arm";
/// Stable refusal code when a claimed speedup ratio exceeds its computed ceiling (`KA-001`).
pub const CODE_CLAIM_EXCEEDS_CEILING: &str = "thesis.claim-exceeds-ceiling";
/// Stable refusal code when a ratio claim uses an undeclared estimator (e.g. `median` instead of `restricted_mean`, `GB-08`).
pub const CODE_UNDECLARED_ESTIMATOR: &str = "thesis.undeclared-estimator";
/// Stable refusal code when exact arbitrary-precision arithmetic hits an auditor limit or zero division.
pub const CODE_ARITHMETIC: &str = "thesis.arithmetic";

/// Typed refusal returned by every thesis calculator on invalid domain or composition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThesisRefusal {
    /// Name of the calculator that refused the input.
    pub calculator: &'static str,
    /// Stable refusal code.
    pub code: &'static str,
    /// Human-readable explanation naming the violated constraint.
    pub message: String,
}

impl ThesisRefusal {
    /// Construct a refusal naming the calculator and stable code.
    pub fn new(calculator: &'static str, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            calculator,
            code,
            message: message.into(),
        }
    }

    fn domain(calculator: &'static str, message: impl Into<String>) -> Self {
        Self::new(calculator, CODE_DOMAIN, message)
    }

    fn arith(calculator: &'static str, err: ArithError) -> Self {
        Self::new(
            calculator,
            CODE_ARITHMETIC,
            format!("exact arithmetic error in {calculator}: {err}"),
        )
    }
}

impl fmt::Display for ThesisRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}] {}: {}", self.code, self.calculator, self.message)
    }
}

impl std::error::Error for ThesisRefusal {}

/// Speedup factor `r` for [`general_bound`] and [`compose`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Speedup {
    /// Finite positive speedup factor `r > 0`.
    Finite(Q),
    /// Infinite speedup (`f / r = 0`).
    Infinite,
}

/// One mission-completion observation entering [`restricted_mean`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissionTime {
    /// Whether the mission resolved within its own run.
    pub resolved: bool,
    /// Observed elapsed time (must be `>= 0`).
    pub time: Q,
    /// Whether the arm produced a false certificate (disqualifies the arm).
    pub false_certificate: bool,
}

/// Valid restricted mean time summary returned by [`restricted_mean`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rmt {
    /// Mean of `min(T, H)` across all `n` records (unresolved records contribute `H`).
    pub rmt: Q,
    /// Unresolved fraction `unresolved / n`.
    pub q: Q,
    /// Total mission count `n`.
    pub n: u64,
    /// Number of unresolved missions (including resolved missions with `time > H`).
    pub unresolved: u64,
}

/// Outcome of [`restricted_mean`]: either a valid [`Rmt`] or `Disqualified` when any
/// record carries a false certificate (correctness is a gate outside the ratio).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RmtOutcome {
    /// All records carried valid certificates (or none failed certification).
    Valid(Rmt),
    /// At least one record carried a false certificate; no RMT or ratio is defined.
    Disqualified { false_certificates: u64, n: u64 },
}

/// Result of [`general_bound`]: ceiling `1/(1 - f + f/r + h)`, unremovable share
/// `u = 1 - f + h`, and the flag that no finite speedup of the improved part reaches ten.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneralBoundResult {
    /// Exact speedup ceiling `1 / (1 - f + f/r + h)`.
    pub ceiling: Q,
    /// Unremovable baseline fraction `u = 1 - f + h`.
    pub unremovable: Q,
    /// `true` iff ten-fold stays out of reach however large the finite speedup is: `u > 1/10`,
    /// or `u = 1/10` with a finite `r` (the ceiling then approaches 10 and never reaches it).
    pub tenfold_unreachable_in_this_stage: bool,
}

/// One ordered improvement lever passed to [`compose`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lever {
    /// Human-readable lever label (used in refusal diagnostics).
    pub name: String,
    /// Fraction of *remaining* time this lever acts on, in `[0, 1]`.
    pub fraction_of_remaining: Q,
    /// Speedup factor applied to that fraction of remaining time.
    pub speedup: Speedup,
    /// Whether this lever removes work (e.g. candidate pruning) before later levers run.
    pub removes_work: bool,
    /// Whether this lever's speedup was measured on work that an earlier lever already removed.
    pub measured_on_removed_work: bool,
}

/// Exact integer rational `n / 1`.
pub fn q_int(n: i64) -> Q {
    Rational::from_i64(n)
}

/// Exact unsigned integer rational `n / 1`.
pub fn q_u64(n: u64) -> Result<Q, ThesisRefusal> {
    Rational::from_bigint(BigInt::from_u64(n)).map_err(|e| ThesisRefusal::arith("q_u64", e))
}

/// Exact rational `num / den` from signed `i64` pair.
pub fn q_ratio(num: i64, den: i64) -> Result<Q, ThesisRefusal> {
    Rational::from_i64_pair(num, den).map_err(|e| ThesisRefusal::arith("q_ratio", e))
}

/// Exact rational `num / den` from unsigned `u64` pair.
pub fn q_ratio_u64(num: u64, den: u64) -> Result<Q, ThesisRefusal> {
    Rational::new(BigInt::from_u64(num), BigInt::from_u64(den))
        .map_err(|e| ThesisRefusal::arith("q_ratio_u64", e))
}

/// Format an exact `Rational` as a decimal string rounded half-up to `decimals` digits,
/// using pure `BigInt` arithmetic and zero floating point.
pub fn format_decimal_rounded(value: &Q, decimals: u32) -> String {
    let neg = value.is_negative();
    let abs_num = value.num().abs();
    let den = value.den();
    let ten = BigInt::from_u64(10);
    let scale = match ten.pow_u32(decimals) {
        Ok(s) => s,
        Err(_) => return value.to_slash_string(),
    };
    let scaled_num = match abs_num.mul(&scale) {
        Ok(v) => v,
        Err(_) => return value.to_slash_string(),
    };
    let (mut q, rem) = match scaled_num.div_rem_trunc(den) {
        Ok(pair) => pair,
        Err(_) => return value.to_slash_string(),
    };
    let twice_rem = match rem.mul(&BigInt::from_u64(2)) {
        Ok(v) => v,
        Err(_) => return value.to_slash_string(),
    };
    // No let-chain: this file must also build with bare `rustc --edition 2021` (thesis_arithmetic test).
    if twice_rem >= *den {
        q = q.add(&BigInt::one()).unwrap_or(q);
    }
    let sign = if neg && !q.is_zero() { "-" } else { "" };
    if decimals == 0 {
        return format!("{sign}{}", q.to_decimal_string());
    }
    let (int_part, frac_part) = match q.div_rem_trunc(&scale) {
        Ok(pair) => pair,
        Err(_) => return value.to_slash_string(),
    };
    let frac_raw = frac_part.to_decimal_string();
    let width = decimals as usize;
    let padded = if frac_raw.len() < width {
        let mut s = String::with_capacity(width);
        let pad = width - frac_raw.len();
        for _ in 0..pad {
            s.push('0');
        }
        s.push_str(&frac_raw);
        s
    } else {
        frac_raw
    };
    format!("{sign}{}.{}", int_part.to_decimal_string(), padded)
}

/// Format an exact share in `[0, 1]` (or any rational) as a percentage string rounded
/// half-up to `decimals` digits (e.g. `64/9375` with `decimals = 2` -> `"0.68%"`).
pub fn format_percent_rounded(value: &Q, decimals: u32) -> String {
    let hundred = Rational::from_i64(100);
    match value.mul(&hundred) {
        Ok(pct) => format!("{}%", format_decimal_rounded(&pct, decimals)),
        Err(_) => format!("{}%", value.to_slash_string()),
    }
}

/// Ceiling 1 (completion): `1 / q` for unresolved fraction `q in (0, 1]`.
pub fn completion_cap(q: &Q) -> Result<Q, ThesisRefusal> {
    let one = Rational::one();
    if !q.is_positive() || q > &one {
        return Err(ThesisRefusal::domain(
            "completion_cap",
            format!("unresolved fraction q must be in (0, 1], got {q}"),
        ));
    }
    q.recip()
        .map_err(|e| ThesisRefusal::arith("completion_cap", e))
}

/// Restricted mean time (RMT) over a slice of mission records at deadline `H > 0`.
///
/// - Refuses an empty record list, a non-positive deadline, or any negative elapsed time.
/// - Any record with `false_certificate == true` returns [`RmtOutcome::Disqualified`].
/// - Any resolved record with `time > H` is clamped to `H` and counted as unresolved in `q`.
pub fn restricted_mean(records: &[MissionTime], deadline: &Q) -> Result<RmtOutcome, ThesisRefusal> {
    if records.is_empty() {
        return Err(ThesisRefusal::domain(
            "restricted_mean",
            "record list must be non-empty",
        ));
    }
    if !deadline.is_positive() {
        return Err(ThesisRefusal::domain(
            "restricted_mean",
            format!("deadline H must be strictly positive, got {deadline}"),
        ));
    }

    let n = records.len() as u64;
    let mut false_certs: u64 = 0;
    let mut unresolved: u64 = 0;
    let drop_censoring = thesis_planted!("nc-0665");
    let mut resolved_count: u64 = 0;
    let mut total_time = Rational::zero();

    for (idx, rec) in records.iter().enumerate() {
        if rec.time.is_negative() {
            return Err(ThesisRefusal::domain(
                "restricted_mean",
                format!("record[{idx}] has negative elapsed time {}", rec.time),
            ));
        }
        if rec.false_certificate {
            false_certs += 1;
        }
        if rec.resolved && &rec.time <= deadline {
            resolved_count += 1;
            total_time = total_time
                .add(&rec.time)
                .map_err(|e| ThesisRefusal::arith("restricted_mean", e))?;
        } else {
            unresolved += 1;
            if !drop_censoring {
                total_time = total_time
                    .add(deadline)
                    .map_err(|e| ThesisRefusal::arith("restricted_mean", e))?;
            }
        }
    }

    if false_certs > 0 {
        return Ok(RmtOutcome::Disqualified {
            false_certificates: false_certs,
            n,
        });
    }

    let rmt = if drop_censoring {
        if resolved_count > 0 {
            let rc_q = Rational::from_bigint(BigInt::from_u64(resolved_count))
                .map_err(|e| ThesisRefusal::arith("restricted_mean", e))?;
            total_time
                .div(&rc_q)
                .map_err(|e| ThesisRefusal::arith("restricted_mean", e))?
        } else {
            deadline.clone()
        }
    } else {
        let n_q = Rational::from_bigint(BigInt::from_u64(n))
            .map_err(|e| ThesisRefusal::arith("restricted_mean", e))?;
        total_time
            .div(&n_q)
            .map_err(|e| ThesisRefusal::arith("restricted_mean", e))?
    };
    let q = Rational::new(BigInt::from_u64(unresolved), BigInt::from_u64(n))
        .map_err(|e| ThesisRefusal::arith("restricted_mean", e))?;

    Ok(RmtOutcome::Valid(Rmt {
        rmt,
        q,
        n,
        unresolved,
    }))
}

/// Ratio `RMT_rival / RMT_candidate` in exact rational arithmetic.
///
/// Refuses if either arm is [`RmtOutcome::Disqualified`] or if `candidate.rmt == 0`.
pub fn restricted_mean_ratio(
    rival: &RmtOutcome,
    candidate: &RmtOutcome,
) -> Result<Q, ThesisRefusal> {
    let rival_rmt = match rival {
        RmtOutcome::Valid(v) => v,
        RmtOutcome::Disqualified {
            false_certificates, ..
        } => {
            return Err(ThesisRefusal::new(
                "restricted_mean_ratio",
                CODE_DISQUALIFIED,
                format!(
                    "rival arm disqualified with {false_certificates} false certificate(s); ratio is undefined"
                ),
            ));
        }
    };
    let cand_rmt = match candidate {
        RmtOutcome::Valid(v) => v,
        RmtOutcome::Disqualified {
            false_certificates, ..
        } => {
            return Err(ThesisRefusal::new(
                "restricted_mean_ratio",
                CODE_DISQUALIFIED,
                format!(
                    "candidate arm disqualified with {false_certificates} false certificate(s); ratio is undefined"
                ),
            ));
        }
    };
    if !cand_rmt.rmt.is_positive() {
        return Err(ThesisRefusal::domain(
            "restricted_mean_ratio",
            format!(
                "candidate RMT must be strictly positive, got {}",
                cand_rmt.rmt
            ),
        ));
    }
    rival_rmt
        .rmt
        .div(&cand_rmt.rmt)
        .map_err(|e| ThesisRefusal::arith("restricted_mean_ratio", e))
}

/// Ceiling 2 (engine speed alone): `1 / (1 - s)` for step share `s in [0, 1)`.
pub fn step_share_ceiling(s: &Q) -> Result<Q, ThesisRefusal> {
    let one = Rational::one();
    if s.is_negative() || s >= &one {
        return Err(ThesisRefusal::domain(
            "step_share_ceiling",
            format!("step share s must be in [0, 1), got {s}"),
        ));
    }
    if thesis_planted!("nc-0666") {
        if s.is_zero() {
            return Err(ThesisRefusal::domain(
                "step_share_ceiling",
                "step share s must be positive under mutant 1/s",
            ));
        }
        return s
            .recip()
            .map_err(|e| ThesisRefusal::arith("step_share_ceiling", e));
    }
    let denom = one
        .sub(s)
        .map_err(|e| ThesisRefusal::arith("step_share_ceiling", e))?;
    denom
        .recip()
        .map_err(|e| ThesisRefusal::arith("step_share_ceiling", e))
}

/// Ceiling 3 (design cycle alone): `incumbent_cycle / our_cycle`, both `> 0`.
pub fn cycle_ratio(incumbent_cycle: &Q, our_cycle: &Q) -> Result<Q, ThesisRefusal> {
    if !incumbent_cycle.is_positive() {
        return Err(ThesisRefusal::domain(
            "cycle_ratio",
            format!("incumbent cycle time must be positive, got {incumbent_cycle}"),
        ));
    }
    if !our_cycle.is_positive() {
        return Err(ThesisRefusal::domain(
            "cycle_ratio",
            format!("our cycle time must be positive, got {our_cycle}"),
        ));
    }
    if thesis_planted!("nc-0667") {
        let training_only = Rational::from_i64(300);
        return training_only
            .div(our_cycle)
            .map_err(|e| ThesisRefusal::arith("cycle_ratio", e));
    }
    incumbent_cycle
        .div(our_cycle)
        .map_err(|e| ThesisRefusal::arith("cycle_ratio", e))
}

/// Ceiling 4 (one design per agent turn): `(T_tr + t) / t` for `T_tr >= 0` and `t > 0`.
pub fn turn_cap(training: &Q, agent_latency: &Q) -> Result<Q, ThesisRefusal> {
    if training.is_negative() {
        return Err(ThesisRefusal::domain(
            "turn_cap",
            format!("incumbent training time T_tr must be non-negative, got {training}"),
        ));
    }
    if !agent_latency.is_positive() {
        return Err(ThesisRefusal::domain(
            "turn_cap",
            format!("agent latency t must be strictly positive, got {agent_latency}"),
        ));
    }
    if thesis_planted!("nc-0668") {
        return training
            .div(agent_latency)
            .map_err(|e| ThesisRefusal::arith("turn_cap", e));
    }
    let num = training
        .add(agent_latency)
        .map_err(|e| ThesisRefusal::arith("turn_cap", e))?;
    num.div(agent_latency)
        .map_err(|e| ThesisRefusal::arith("turn_cap", e))
}

/// Ceiling 5 (compute per decision): `C / (c + c_T * f)`.
///
/// Requires `c_inc > 0`, `cheap >= 0`, `c_train >= 0`, `f in [0, 1]`, and `cheap + c_train * f > 0`.
pub fn compute_per_decision(c_inc: &Q, cheap: &Q, c_train: &Q, f: &Q) -> Result<Q, ThesisRefusal> {
    let one = Rational::one();
    if !c_inc.is_positive() {
        return Err(ThesisRefusal::domain(
            "compute_per_decision",
            format!("incumbent cost C must be positive, got {c_inc}"),
        ));
    }
    if cheap.is_negative() {
        return Err(ThesisRefusal::domain(
            "compute_per_decision",
            format!("cheap-rung cost c must be non-negative, got {cheap}"),
        ));
    }
    if c_train.is_negative() {
        return Err(ThesisRefusal::domain(
            "compute_per_decision",
            format!("training-rung cost c_T must be non-negative, got {c_train}"),
        ));
    }
    if f.is_negative() || f > &one {
        return Err(ThesisRefusal::domain(
            "compute_per_decision",
            format!("trained fraction f must be in [0, 1], got {f}"),
        ));
    }
    let train_term = c_train
        .mul(f)
        .map_err(|e| ThesisRefusal::arith("compute_per_decision", e))?;
    if thesis_planted!("nc-0669") {
        if train_term.is_zero() {
            return Ok(Rational::from_i64(1_000_000_000));
        }
        return c_inc
            .div(&train_term)
            .map_err(|e| ThesisRefusal::arith("compute_per_decision", e));
    }
    let denom = cheap
        .add(&train_term)
        .map_err(|e| ThesisRefusal::arith("compute_per_decision", e))?;
    if !denom.is_positive() {
        return Err(ThesisRefusal::domain(
            "compute_per_decision",
            "denominator c + c_T * f must be strictly positive",
        ));
    }
    c_inc
        .div(&denom)
        .map_err(|e| ThesisRefusal::arith("compute_per_decision", e))
}

/// Largest trained fraction `f` reaching `goal`: `(c_inc / goal - cheap) / c_train`.
///
/// - Returns `Ok(None)` when `cheap > c_inc / goal` (no `f >= 0` reaches `goal`).
/// - Returns `Ok(Some(0))` when `cheap == c_inc / goal` (goal met only with no design trained).
/// - Clamps to `Some(1)` if the algebraic upper bound exceeds `1`.
pub fn max_trained_fraction(
    c_inc: &Q,
    cheap: &Q,
    c_train: &Q,
    goal: &Q,
) -> Result<Option<Q>, ThesisRefusal> {
    if !c_inc.is_positive() {
        return Err(ThesisRefusal::domain(
            "max_trained_fraction",
            format!("incumbent cost C must be positive, got {c_inc}"),
        ));
    }
    if cheap.is_negative() {
        return Err(ThesisRefusal::domain(
            "max_trained_fraction",
            format!("cheap-rung cost c must be non-negative, got {cheap}"),
        ));
    }
    if !c_train.is_positive() {
        return Err(ThesisRefusal::domain(
            "max_trained_fraction",
            format!("training-rung cost c_T must be positive, got {c_train}"),
        ));
    }
    if !goal.is_positive() {
        return Err(ThesisRefusal::domain(
            "max_trained_fraction",
            format!("goal ratio must be positive, got {goal}"),
        ));
    }

    let budget = c_inc
        .div(goal)
        .map_err(|e| ThesisRefusal::arith("max_trained_fraction", e))?;
    if thesis_planted!("nc-0669") {
        let f = budget
            .div(c_train)
            .map_err(|e| ThesisRefusal::arith("max_trained_fraction", e))?;
        let one = Rational::one();
        return if f > one { Ok(Some(one)) } else { Ok(Some(f)) };
    }
    if cheap > &budget {
        return Ok(None);
    }
    if cheap == &budget {
        return Ok(Some(Rational::zero()));
    }
    let margin = budget
        .sub(cheap)
        .map_err(|e| ThesisRefusal::arith("max_trained_fraction", e))?;
    let f = margin
        .div(c_train)
        .map_err(|e| ThesisRefusal::arith("max_trained_fraction", e))?;
    let one = Rational::one();
    if f > one { Ok(Some(one)) } else { Ok(Some(f)) }
}

/// Human-readable boundary note for [`max_trained_fraction`] (`N00-17` step 1 DESIGN rule).
pub fn max_trained_fraction_note(fraction: &Option<Q>) -> &'static str {
    match fraction {
        None => "no trained fraction reaches goal",
        Some(f) if f.is_zero() => "only with no design trained",
        Some(_) => "positive trained fraction allowed",
    }
}

/// Ceiling 6 (general bound): `1 / (1 - f + f/r + h)` and unremovable share `u = 1 - f + h`.
///
/// Sets `tenfold_unreachable_in_this_stage = true` iff `u > 1/10`, or `u = 1/10` and `r` is finite.
/// Requires `f in [0, 1]`, `h >= 0`, `r > 0` (when finite), and denominator `> 0`.
pub fn general_bound(f: &Q, r: &Speedup, h: &Q) -> Result<GeneralBoundResult, ThesisRefusal> {
    let one = Rational::one();
    if f.is_negative() || f > &one {
        return Err(ThesisRefusal::domain(
            "general_bound",
            format!("improved fraction f must be in [0, 1], got {f}"),
        ));
    }
    if h.is_negative() {
        return Err(ThesisRefusal::domain(
            "general_bound",
            format!("overhead fraction h must be non-negative, got {h}"),
        ));
    }

    let improved_term = match r {
        Speedup::Infinite => Rational::zero(),
        Speedup::Finite(rv) => {
            if !rv.is_positive() {
                return Err(ThesisRefusal::domain(
                    "general_bound",
                    format!("finite speedup r must be strictly positive, got {rv}"),
                ));
            }
            f.div(rv)
                .map_err(|e| ThesisRefusal::arith("general_bound", e))?
        }
    };

    let one_minus_f = one
        .sub(f)
        .map_err(|e| ThesisRefusal::arith("general_bound", e))?;
    let unremovable = one_minus_f
        .add(h)
        .map_err(|e| ThesisRefusal::arith("general_bound", e))?;
    let denom = unremovable
        .add(&improved_term)
        .map_err(|e| ThesisRefusal::arith("general_bound", e))?;
    if !denom.is_positive() {
        return Err(ThesisRefusal::domain(
            "general_bound",
            "denominator 1 - f + f/r + h must be strictly positive (f = 1, r = inf, h = 0 is unbounded)",
        ));
    }

    let ceiling = denom
        .recip()
        .map_err(|e| ThesisRefusal::arith("general_bound", e))?;
    let one_tenth =
        Rational::from_i64_pair(1, 10).map_err(|e| ThesisRefusal::arith("general_bound", e))?;
    // At u = 1/10 the ceiling is 10 only for an infinite r; any finite r leaves f/r > 0.
    let tenfold_unreachable_in_this_stage =
        unremovable > one_tenth || (unremovable == one_tenth && improved_term.is_positive());

    Ok(GeneralBoundResult {
        ceiling,
        unremovable,
        tenfold_unreachable_in_this_stage,
    })
}

/// Ceiling 7 (unremovable cost): `total / untouched` for `0 < untouched <= total`.
pub fn residual_ceiling(total: &Q, untouched: &Q) -> Result<Q, ThesisRefusal> {
    if !total.is_positive() {
        return Err(ThesisRefusal::domain(
            "residual_ceiling",
            format!("total time must be positive, got {total}"),
        ));
    }
    if !untouched.is_positive() {
        return Err(ThesisRefusal::domain(
            "residual_ceiling",
            format!("untouched residual must be positive, got {untouched}"),
        ));
    }
    if untouched > total {
        return Err(ThesisRefusal::domain(
            "residual_ceiling",
            format!("untouched residual ({untouched}) cannot exceed total ({total})"),
        ));
    }
    total
        .div(untouched)
        .map_err(|e| ThesisRefusal::arith("residual_ceiling", e))
}

/// Ceiling 8 (pruning): `1 / (1 - p)` for trivial-failure fraction `p in [0, 1)`.
pub fn pruning_cap(p: &Q) -> Result<Q, ThesisRefusal> {
    let one = Rational::one();
    if p.is_negative() || p >= &one {
        return Err(ThesisRefusal::domain(
            "pruning_cap",
            format!("pruned fraction p must be in [0, 1), got {p}"),
        ));
    }
    if thesis_planted!("nc-0670") {
        return one
            .add(p)
            .map_err(|e| ThesisRefusal::arith("pruning_cap", e));
    }
    let denom = one
        .sub(p)
        .map_err(|e| ThesisRefusal::arith("pruning_cap", e))?;
    denom
        .recip()
        .map_err(|e| ThesisRefusal::arith("pruning_cap", e))
}

/// Ceiling 9 (paired tier correction): `1 / (1 - rho^2)` for correlation `rho in (-1, 1)`.
///
/// Holds for the optimal control-variate coefficient. Plain differencing of paired samples
/// (coefficient 1) at equal variances gains only `1 / (2 (1 - rho))`, below one for `rho < 1/2`.
pub fn paired_gain(rho: &Q) -> Result<Q, ThesisRefusal> {
    let one = Rational::one();
    let neg_one = Rational::from_i64(-1);
    if rho <= &neg_one || rho >= &one {
        return Err(ThesisRefusal::domain(
            "paired_gain",
            format!("tier correlation rho must be in (-1, 1), got {rho}"),
        ));
    }
    if thesis_planted!("nc-0671") {
        let denom = one
            .sub(rho)
            .map_err(|e| ThesisRefusal::arith("paired_gain", e))?;
        return denom
            .recip()
            .map_err(|e| ThesisRefusal::arith("paired_gain", e));
    }
    let rho_sq = rho
        .mul(rho)
        .map_err(|e| ThesisRefusal::arith("paired_gain", e))?;
    let denom = one
        .sub(&rho_sq)
        .map_err(|e| ThesisRefusal::arith("paired_gain", e))?;
    denom
        .recip()
        .map_err(|e| ThesisRefusal::arith("paired_gain", e))
}

/// Ordered lever composition (`N00-17` step 2).
///
/// Applies each lever in declared order to the time left by earlier levers. Refuses any
/// lever whose speedup was measured on work that an earlier lever already removed (such
/// as multiplying a pruning ratio by a GPU speedup measured on the unpruned full set).
///
/// A lever carries no overhead of its own here, so the result is an upper bound on the
/// composed ratio. Overhead belongs in [`general_bound`]'s `h`.
pub fn compose(levers: &[Lever]) -> Result<Q, ThesisRefusal> {
    if levers.is_empty() {
        return Err(ThesisRefusal::domain(
            "compose",
            "lever slice must be non-empty",
        ));
    }
    let one = Rational::one();
    let mut remaining = Rational::one();
    let mut prior_removed_work = false;
    let mut first_remover: Option<&str> = None;

    for (idx, lever) in levers.iter().enumerate() {
        if lever.fraction_of_remaining.is_negative() || lever.fraction_of_remaining > one {
            return Err(ThesisRefusal::domain(
                "compose",
                format!(
                    "lever[{idx}] '{}' fraction_of_remaining must be in [0, 1], got {}",
                    lever.name, lever.fraction_of_remaining
                ),
            ));
        }
        if lever.measured_on_removed_work {
            let prior = first_remover.unwrap_or("an earlier lever");
            return Err(ThesisRefusal::new(
                "compose",
                CODE_COMPOSE_REMOVED_WORK,
                format!(
                    "lever[{idx}] '{}' was measured on work already removed by {}; refusing invalid product",
                    lever.name, prior
                ),
            ));
        }
        let improved_part = match &lever.speedup {
            Speedup::Infinite => Rational::zero(),
            Speedup::Finite(rv) => {
                if !rv.is_positive() {
                    return Err(ThesisRefusal::domain(
                        "compose",
                        format!(
                            "lever[{idx}] '{}' finite speedup must be strictly positive, got {rv}",
                            lever.name
                        ),
                    ));
                }
                lever
                    .fraction_of_remaining
                    .div(rv)
                    .map_err(|e| ThesisRefusal::arith("compose", e))?
            }
        };
        let untouched_part = one
            .sub(&lever.fraction_of_remaining)
            .map_err(|e| ThesisRefusal::arith("compose", e))?;
        let stage_factor = untouched_part
            .add(&improved_part)
            .map_err(|e| ThesisRefusal::arith("compose", e))?;
        remaining = remaining
            .mul(&stage_factor)
            .map_err(|e| ThesisRefusal::arith("compose", e))?;
        if lever.removes_work {
            if !prior_removed_work {
                first_remover = Some(lever.name.as_str());
            }
            prior_removed_work = true;
        }
    }

    if !remaining.is_positive() {
        return Err(ThesisRefusal::domain(
            "compose",
            "composed remaining time reached zero (unbounded ratio)",
        ));
    }

    remaining
        .recip()
        .map_err(|e| ThesisRefusal::arith("compose", e))
}

/// Machine-scale helper 1: fraction of device memory occupied by `worlds` worlds at
/// `(low, high)` bytes per world on a device of `device_bytes` bytes (decimal units:
/// kB = 10^3 B, GB = 10^9 B).
pub fn world_state_share(
    worlds: u64,
    bytes_per_world: (u64, u64),
    device_bytes: u64,
) -> Result<(Q, Q), ThesisRefusal> {
    if worlds == 0 {
        return Err(ThesisRefusal::domain(
            "world_state_share",
            "worlds must be strictly positive",
        ));
    }
    if device_bytes == 0 {
        return Err(ThesisRefusal::domain(
            "world_state_share",
            "device_bytes must be strictly positive",
        ));
    }
    let (lo_b, hi_b) = bytes_per_world;
    if lo_b > hi_b {
        return Err(ThesisRefusal::domain(
            "world_state_share",
            format!("bytes_per_world low ({lo_b}) exceeds high ({hi_b})"),
        ));
    }
    let w = BigInt::from_u64(worlds);
    let dev = BigInt::from_u64(device_bytes);
    let lo_total = w
        .mul(&BigInt::from_u64(lo_b))
        .map_err(|e| ThesisRefusal::arith("world_state_share", e))?;
    let hi_total = w
        .mul(&BigInt::from_u64(hi_b))
        .map_err(|e| ThesisRefusal::arith("world_state_share", e))?;
    let lo = Rational::new(lo_total, dev.clone())
        .map_err(|e| ThesisRefusal::arith("world_state_share", e))?;
    let hi =
        Rational::new(hi_total, dev).map_err(|e| ThesisRefusal::arith("world_state_share", e))?;
    Ok((lo, hi))
}

/// Machine-scale helper 2 (`KA-361`): CPU referee shadow share of a GPU batch's
/// `gpu_world_seconds_per_second` (`T * h`) given `cores` CPU cores running at
/// `(low_rt, high_rt)` real-time factor per core.
pub fn referee_coverage(
    cores: u64,
    realtime_factor: (&Q, &Q),
    gpu_world_seconds_per_second: &Q,
) -> Result<(Q, Q), ThesisRefusal> {
    if cores == 0 {
        return Err(ThesisRefusal::domain(
            "referee_coverage",
            "cores must be strictly positive",
        ));
    }
    let (lo_rt, hi_rt) = realtime_factor;
    if !lo_rt.is_positive() || !hi_rt.is_positive() {
        return Err(ThesisRefusal::domain(
            "referee_coverage",
            format!("realtime factors must be positive, got ({lo_rt}, {hi_rt})"),
        ));
    }
    if lo_rt > hi_rt {
        return Err(ThesisRefusal::domain(
            "referee_coverage",
            format!("realtime factor low ({lo_rt}) exceeds high ({hi_rt})"),
        ));
    }
    if !gpu_world_seconds_per_second.is_positive() {
        return Err(ThesisRefusal::domain(
            "referee_coverage",
            format!(
                "gpu_world_seconds_per_second must be positive, got {gpu_world_seconds_per_second}"
            ),
        ));
    }
    let c = Rational::from_bigint(BigInt::from_u64(cores))
        .map_err(|e| ThesisRefusal::arith("referee_coverage", e))?;
    let lo_rate = c
        .mul(lo_rt)
        .map_err(|e| ThesisRefusal::arith("referee_coverage", e))?;
    let hi_rate = c
        .mul(hi_rt)
        .map_err(|e| ThesisRefusal::arith("referee_coverage", e))?;
    let lo = lo_rate
        .div(gpu_world_seconds_per_second)
        .map_err(|e| ThesisRefusal::arith("referee_coverage", e))?;
    let hi = hi_rate
        .div(gpu_world_seconds_per_second)
        .map_err(|e| ThesisRefusal::arith("referee_coverage", e))?;
    Ok((lo, hi))
}

/// Ceiling pre-check (`KA-001`): refuse any speed comparison whose claimed speedup ratio
/// exceeds its computed ceiling before the comparison is locked.
pub fn check_speed_claim(claimed_ratio: &Q, computed_ceiling: &Q) -> Result<(), ThesisRefusal> {
    if !claimed_ratio.is_positive() {
        return Err(ThesisRefusal::domain(
            "check_speed_claim",
            format!("claimed_ratio must be positive, got {claimed_ratio}"),
        ));
    }
    if !computed_ceiling.is_positive() {
        return Err(ThesisRefusal::domain(
            "check_speed_claim",
            format!("computed_ceiling must be positive, got {computed_ceiling}"),
        ));
    }
    if claimed_ratio > computed_ceiling {
        return Err(ThesisRefusal::new(
            "check_speed_claim",
            CODE_CLAIM_EXCEEDS_CEILING,
            format!(
                "claimed speedup ratio {} ({}) exceeds computed ceiling {} ({})",
                claimed_ratio.to_slash_string(),
                format_decimal_rounded(claimed_ratio, 4),
                computed_ceiling.to_slash_string(),
                format_decimal_rounded(computed_ceiling, 4),
            ),
        ));
    }
    Ok(())
}

/// Estimator-declaration guard (`GB-08`, §2.1): only the declared restricted mean time
/// (`"restricted_mean"` / `"rmt"`) is permitted for ten-fold stratum ratios.
///
/// Medians or means over resolved-only missions reward arms for abandoning hard missions
/// and are refused with [`CODE_UNDECLARED_ESTIMATOR`].
pub fn validate_ratio_estimator(estimator: &str) -> Result<(), ThesisRefusal> {
    match estimator.trim() {
        "restricted_mean" | "rmt" => Ok(()),
        other => Err(ThesisRefusal::new(
            "validate_ratio_estimator",
            CODE_UNDECLARED_ESTIMATOR,
            format!(
                "undeclared ratio estimator `{other}`; only `restricted_mean` (`rmt`) is permitted"
            ),
        )),
    }
}
