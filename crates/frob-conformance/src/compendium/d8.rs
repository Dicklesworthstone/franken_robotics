#![deny(unsafe_code)]

//! Mathematics compendium section D.8: Statistics and decisions (`N12-48`, Appendix D.8).
//!
//! Independent, pure-`std` exact reference oracles for all nineteen rows of Appendix D.8:
//! - Exact arbitrary-precision rational arithmetic (`Rat`) for every table, bound, and index.
//! - Explicit-seed deterministic PRNG (`SplitMix64`) for null-calibration simulations.
//! - High-precision pure-`std` special functions (`erfc`, regularized incomplete beta, Student's t)
//!   for tolerance-class rows (`Paired lower bound`, `Value of sample information`).
//!
//! Zero `unsafe`; zero `.unwrap()` / `.expect()` in library code; determinism class D0.

use std::cmp::Ordering;
use std::f64::consts::{FRAC_2_SQRT_PI, LN_2, PI, SQRT_2};
use std::fmt;

use crate::compendium::rat::{Rat, r, ri};

/// Errors returned by D.8 statistical and decision oracles on invalid or refused inputs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum D8Error {
    InvalidParameter(String),
    UncontrolledDeterminism,
    InsufficientPairs {
        n: usize,
        min_required: usize,
    },
    InsufficientCalibrationSamples {
        n: usize,
        required_index: usize,
    },
    OutsideCalibratedFamily,
    DependentSeeds {
        episodes: usize,
        unique_seeds: usize,
    },
    DuplicateStreams {
        expected: usize,
        unique: usize,
    },
    GoodTuringNotABound,
    EvsiNotAVerdict,
}

impl fmt::Display for D8Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidParameter(msg) => write!(f, "invalid parameter: {msg}"),
            Self::UncontrolledDeterminism => {
                write!(
                    f,
                    "betting e-process refused under uncontrolled determinism class"
                )
            }
            Self::InsufficientPairs { n, min_required } => {
                write!(
                    f,
                    "paired lower bound requires at least {min_required} pairs, got {n}"
                )
            }
            Self::InsufficientCalibrationSamples { n, required_index } => write!(
                f,
                "split-conformal quantile requires index {required_index} > n={n}"
            ),
            Self::OutsideCalibratedFamily => {
                write!(
                    f,
                    "reality band refused for design outside calibrated family"
                )
            }
            Self::DependentSeeds {
                episodes,
                unique_seeds,
            } => write!(
                f,
                "zero-failure bound requires independent episodes (got {unique_seeds} unique seeds across {episodes} episodes)"
            ),
            Self::DuplicateStreams { expected, unique } => write!(
                f,
                "splitting requires independent child streams (got {unique} unique of {expected})"
            ),
            Self::GoodTuringNotABound => {
                write!(
                    f,
                    "Good-Turing unseen-mode mass is a stopping signal, not an upper bound"
                )
            }
            Self::EvsiNotAVerdict => {
                write!(
                    f,
                    "EVSI ranks experiments only and cannot be issued as a verdict"
                )
            }
        }
    }
}

impl std::error::Error for D8Error {}

// ============================================================================
// Deterministic PRNG (`SplitMix64`, explicit seed) & pure-std math helpers
// ============================================================================

/// Explicit-seed deterministic PRNG (`SplitMix64`) for reproducible calibration tests.
#[derive(Debug, Clone)]
pub struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    #[must_use]
    pub const fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform float strictly in `(0, 1)`.
    pub fn next_open01(&mut self) -> f64 {
        let bits = self.next_u64() >> 11;
        ((bits as f64) + 0.5) * (1.0 / ((1u64 << 53) as f64))
    }

    /// Symmetric Rademacher draw in `{-1.0, +1.0}`.
    pub fn next_rademacher(&mut self) -> f64 {
        if (self.next_u64() & 1) == 0 {
            -1.0
        } else {
            1.0
        }
    }

    /// Standard normal draw via Box-Muller transform.
    pub fn next_standard_normal(&mut self) -> f64 {
        let u1 = self.next_open01();
        let u2 = self.next_open01();
        (-2.0 * u1.ln()).sqrt() * (2.0 * PI * u2).cos()
    }
}

/// Exact ceiling of a nonnegative `Rat` as `u64` via binary search over exact `Rat` comparisons.
pub fn ceil_rat_u64(x: &Rat) -> Result<u64, D8Error> {
    if x.is_neg() {
        return Err(D8Error::InvalidParameter(format!(
            "ceil_rat_u64 requires nonnegative rational, got {x}"
        )));
    }
    if x.is_zero() {
        return Ok(0);
    }
    let mut hi: u64 = 1;
    while &Rat::from_i128(i128::from(hi), 1) < x {
        hi = hi
            .checked_mul(2)
            .ok_or_else(|| D8Error::InvalidParameter("rational exceeds u64 range".into()))?;
    }
    let mut lo: u64 = hi / 2;
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if &Rat::from_i128(i128::from(mid), 1) >= x {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    Ok(lo)
}

/// Exact rational bracket `[lo, hi]` for `ln(q)` for any rational `q > 1`.
///
/// Reduces `q = 2^k * y` with `y in [1, 2)` and applies the exact series
/// `ln(y) = 2 * sum_{j=0}^{m-1} t^(2j+1)/(2j+1)` with `t = (y - 1)/(y + 1) in [0, 1/3)`
/// and certified remainder bound `0 <= R_m <= 2 * t^(2m+1) / ((2m+1) * (1 - t^2))`.
fn ln_rational_bracket(q: &Rat, terms_y: u32, terms_ln2: u32) -> Result<(Rat, Rat), D8Error> {
    let one = Rat::one();
    if q <= &one {
        return Err(D8Error::InvalidParameter(format!(
            "ln_rational_bracket requires q > 1, got {q}"
        )));
    }
    let two = ri(2);
    let mut k: i64 = 0;
    let mut y = q.clone();
    while y >= two {
        y = &y / &two;
        k += 1;
    }

    let (ly_lo, ly_hi) = if y == one {
        (Rat::zero(), Rat::zero())
    } else {
        let t = &(&y - &one) / &(&y + &one);
        ln_from_t_bracket(&t, terms_y)
    };

    if k == 0 {
        return Ok((ly_lo, ly_hi));
    }
    let t2 = r(1, 3);
    let (l2_lo, l2_hi) = ln_from_t_bracket(&t2, terms_ln2);
    let k_rat = ri(k);
    let lo = &(&k_rat * &l2_lo) + &ly_lo;
    let hi = &(&k_rat * &l2_hi) + &ly_hi;
    Ok((lo, hi))
}

fn ln_from_t_bracket(t: &Rat, terms: u32) -> (Rat, Rat) {
    let one = Rat::one();
    let two = ri(2);
    let t2 = t * t;
    let mut pow = t.clone();
    let mut sum = Rat::zero();
    for j in 0..terms {
        let denom = ri(i64::from(2 * j + 1));
        sum = &sum + &(&pow / &denom);
        pow = &pow * &t2;
    }
    let lo = &two * &sum;
    let rem_denom = &ri(i64::from(2 * terms + 1)) * &(&one - &t2);
    let rem_hi = &(&two * &pow) / &rem_denom;
    let hi = &lo + &rem_hi;
    (lo, hi)
}

/// High-precision complementary error function `erfc(x)` (pure `std`, relative error < 1e-14).
#[must_use]
pub fn erfc_f64(x: f64) -> f64 {
    if x < 0.0 {
        return 2.0 - erfc_f64(-x);
    }
    if x == 0.0 {
        return 1.0;
    }
    if x <= 2.5 {
        // erf(x) = (2/sqrt(pi)) * exp(-x^2) * sum_{k=0..} (2^k * x^(2k+1)) / (2k+1)!!
        let x2 = x * x;
        let mut term = x;
        let mut sum = x;
        for k in 1..=80u32 {
            term *= (2.0 * x2) / f64::from(2 * k + 1);
            sum += term;
            if term <= sum * 1e-17 {
                break;
            }
        }
        let erf_val = FRAC_2_SQRT_PI * (-x2).exp() * sum;
        (1.0 - erf_val).max(0.0)
    } else {
        // Continued fraction for erfc(x) = exp(-x^2) / (sqrt(pi) * D), where
        // D = x + (1/2)/(x + 1/(x + (3/2)/(x + ...))).
        let tiny = 1e-300;
        let mut c = x;
        let mut d = 0.0_f64;
        let mut h = x;
        for k in 1..=80u32 {
            let a = 0.5 * f64::from(k);
            d = x + a * d;
            if d.abs() < tiny {
                d = tiny;
            }
            c = x + a / c;
            if c.abs() < tiny {
                c = tiny;
            }
            d = 1.0 / d;
            let delta = c * d;
            h *= delta;
            if (delta - 1.0).abs() < 1e-15 {
                break;
            }
        }
        (-x * x).exp() / (PI.sqrt() * h)
    }
}

/// Standard normal probability density `phi(z)`.
#[must_use]
pub fn normal_pdf(z: f64) -> f64 {
    (-0.5 * z * z).exp() / (2.0 * PI).sqrt()
}

/// Standard normal survival function `Phi(-z) = P(Z > z)`.
#[must_use]
pub fn normal_sf(z: f64) -> f64 {
    0.5 * erfc_f64(z / SQRT_2)
}

/// Standard normal CDF `Phi(z) = P(Z <= z)`.
#[must_use]
pub fn normal_cdf(z: f64) -> f64 {
    0.5 * erfc_f64(-z / SQRT_2)
}

/// Inverse standard normal CDF `Phi^{-1}(p)` for `p in (0, 1)` via bisection on `normal_cdf`.
pub fn normal_quantile(p: f64) -> Result<f64, D8Error> {
    if !p.is_finite() || p <= 0.0 || p >= 1.0 {
        return Err(D8Error::InvalidParameter(format!(
            "normal_quantile requires p in (0, 1), got {p}"
        )));
    }
    let mut lo = -10.0_f64;
    let mut hi = 10.0_f64;
    for _ in 0..80 {
        let mid = 0.5 * (lo + hi);
        if normal_cdf(mid) < p {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Ok(0.5 * (lo + hi))
}

/// Lanczos approximation to `ln(Gamma(z))` for `z > 0` (precision ~1e-15).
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
    let mut a = COEFFS[0];
    for (idx, &c) in COEFFS.iter().enumerate().skip(1) {
        a += c / (x + idx as f64);
    }
    let t = x + 7.5;
    0.5 * (2.0 * PI).ln() + (x + 0.5) * t.ln() - t + a.ln()
}

/// Regularized incomplete beta function `I_x(a, b)` via Lentz continued fraction.
fn betai(x: f64, a: f64, b: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    let ln_bt = ln_gamma(a + b) - ln_gamma(a) - ln_gamma(b) + a * x.ln() + b * (1.0 - x).ln();
    let bt = ln_bt.exp();
    if x < (a + 1.0) / (a + b + 2.0) {
        bt * betacf(x, a, b) / a
    } else {
        1.0 - bt * betacf(1.0 - x, b, a) / b
    }
}

fn betacf(x: f64, a: f64, b: f64) -> f64 {
    let fpmin = 1e-300;
    let qab = a + b;
    let qap = a + 1.0;
    let qam = a - 1.0;
    let mut c = 1.0_f64;
    let mut d = 1.0 - qab * x / qap;
    if d.abs() < fpmin {
        d = fpmin;
    }
    d = 1.0 / d;
    let mut h = d;
    for m in 1..=200 {
        let mf = f64::from(m);
        let m2 = 2.0 * mf;
        let aa = mf * (b - mf) * x / ((qam + m2) * (a + m2));
        d = 1.0 + aa * d;
        if d.abs() < fpmin {
            d = fpmin;
        }
        c = 1.0 + aa / c;
        if c.abs() < fpmin {
            c = fpmin;
        }
        d = 1.0 / d;
        h *= d * c;

        let aa2 = -(a + mf) * (qab + mf) * x / ((a + m2) * (qap + m2));
        d = 1.0 + aa2 * d;
        if d.abs() < fpmin {
            d = fpmin;
        }
        c = 1.0 + aa2 / c;
        if c.abs() < fpmin {
            c = fpmin;
        }
        d = 1.0 / d;
        let del = d * c;
        h *= del;
        if (del - 1.0).abs() < 1e-14 {
            break;
        }
    }
    h
}

/// 95th percentile of Student's t distribution with `df >= 1` degrees of freedom.
pub fn student_t_95(df: usize) -> Result<f64, D8Error> {
    if df == 0 {
        return Err(D8Error::InvalidParameter(
            "Student's t requires df >= 1".into(),
        ));
    }
    let v = df as f64;
    // For t >= 0, CDF(t) = 1 - 0.5 * I_{v / (v + t^2)}(v/2, 1/2) = 0.95  <=>  I = 0.10.
    let mut lo = 0.0_f64;
    let mut hi = 16.0_f64;
    for _ in 0..80 {
        let mid = 0.5 * (lo + hi);
        let x = v / (v + mid * mid);
        let two_tail = betai(x, 0.5 * v, 0.5);
        if two_tail > 0.10 {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Ok(0.5 * (lo + hi))
}

// ============================================================================
// Row 1: Ville's inequality
// ============================================================================

/// Exact Ville threshold `1 / alpha` for a nonnegative supermartingale with `E_0 = 1`.
pub fn ville_threshold_exact(alpha: &Rat) -> Result<Rat, D8Error> {
    if !alpha.is_pos() || alpha > &Rat::one() {
        return Err(D8Error::InvalidParameter(format!(
            "alpha must lie in (0, 1], got {alpha}"
        )));
    }
    Ok(&Rat::one() / alpha)
}

/// Result of a seeded null-calibration simulation under optional stopping.
#[derive(Debug, Clone, PartialEq)]
pub struct NullCalibrationResult {
    pub seed: u64,
    pub trials: usize,
    pub crossings: usize,
    pub empirical_rate: f64,
    pub binomial_se: f64,
}

/// Row 1 oracle: simulate `trials` null paths of length `horizon` with a predictable nonnegative
/// martingale (`E_0 = 1`, `E_t = E_{t-1} * (1 + lambda * d_t)`, `d_t in {-1, +1}` symmetric)
/// under optional stopping at threshold `1 / alpha`.
pub fn ville_null_calibration(
    alpha: f64,
    lambda: f64,
    trials: usize,
    horizon: usize,
    seed: u64,
) -> Result<NullCalibrationResult, D8Error> {
    if !alpha.is_finite() || alpha <= 0.0 || alpha > 1.0 {
        return Err(D8Error::InvalidParameter(format!(
            "alpha must lie in (0, 1], got {alpha}"
        )));
    }
    if !lambda.is_finite() || lambda.abs() > 1.0 {
        return Err(D8Error::InvalidParameter(format!(
            "predictable bet lambda must satisfy |lambda| <= 1, got {lambda}"
        )));
    }
    if trials == 0 || horizon == 0 {
        return Err(D8Error::InvalidParameter(
            "trials and horizon must be positive".into(),
        ));
    }
    let threshold = 1.0 / alpha;
    let mut rng = SplitMix64::new(seed);
    let mut crossings = 0usize;
    for _ in 0..trials {
        let mut e = 1.0_f64;
        for _ in 0..horizon {
            let d = rng.next_rademacher();
            e *= 1.0 + lambda * d;
            if e >= threshold {
                crossings += 1;
                break;
            }
        }
    }
    let rate = (crossings as f64) / (trials as f64);
    let se = (alpha * (1.0 - alpha) / (trials as f64)).sqrt();
    Ok(NullCalibrationResult {
        seed,
        trials,
        crossings,
        empirical_rate: rate,
        binomial_se: se,
    })
}

/// Negative control for Row 1: peeking at a fixed-n one-sided z-test at every step `1..=horizon`.
pub fn peeking_fixed_n_pvalue_simulation(
    alpha: f64,
    trials: usize,
    horizon: usize,
    seed: u64,
) -> Result<NullCalibrationResult, D8Error> {
    if !alpha.is_finite() || alpha <= 0.0 || alpha >= 1.0 {
        return Err(D8Error::InvalidParameter(format!(
            "alpha must lie in (0, 1), got {alpha}"
        )));
    }
    if trials == 0 || horizon == 0 {
        return Err(D8Error::InvalidParameter(
            "trials and horizon must be positive".into(),
        ));
    }
    let z_crit = normal_quantile(1.0 - alpha)?;
    let mut rng = SplitMix64::new(seed);
    let mut crossings = 0usize;
    for _ in 0..trials {
        let mut sum = 0.0_f64;
        for step in 1..=horizon {
            sum += rng.next_standard_normal();
            if sum / (step as f64).sqrt() >= z_crit {
                crossings += 1;
                break;
            }
        }
    }
    let rate = (crossings as f64) / (trials as f64);
    let se = (alpha * (1.0 - alpha) / (trials as f64)).sqrt();
    Ok(NullCalibrationResult {
        seed,
        trials,
        crossings,
        empirical_rate: rate,
        binomial_se: se,
    })
}

// ============================================================================
// Row 2: Betting e-process
// ============================================================================

/// Row 2 oracle: exact rational binary betting e-process on the promoting side:
/// `E_{n, k} = ((1 - p_0) / (1 - p_1))^(n - k) * (p_0 / p_1)^k`.
pub fn betting_e_binary_exact(
    p0: &Rat,
    p1: &Rat,
    n: u32,
    k: u32,
    controlled_determinism: bool,
) -> Result<Rat, D8Error> {
    if !controlled_determinism {
        return Err(D8Error::UncontrolledDeterminism);
    }
    let one = Rat::one();
    if !p0.is_pos() || p0 >= &one || !p1.is_pos() || p1 >= &one {
        return Err(D8Error::InvalidParameter(
            "p0 and p1 must lie strictly in (0, 1)".into(),
        ));
    }
    if k > n {
        return Err(D8Error::InvalidParameter(format!(
            "exceedances k={k} cannot exceed pairs n={n}"
        )));
    }
    let clean_mult = &(&one - p0) / &(&one - p1);
    let exceed_mult = p0 / p1;
    Ok(&clean_mult.powu(n - k) * &exceed_mult.powu(k))
}

/// Minimum total pairs `n >= k` needed for `betting_e_binary_exact(p0, p1, n, k, true) >= 1/alpha`.
pub fn betting_e_min_pairs_exact(p0: &Rat, p1: &Rat, alpha: &Rat, k: u32) -> Result<u32, D8Error> {
    let one = Rat::one();
    if p0 >= p1 {
        return Err(D8Error::InvalidParameter(
            "promoting side requires p0 < p1".into(),
        ));
    }
    let threshold = ville_threshold_exact(alpha)?;
    let clean_mult = &(&one - p0) / &(&one - p1);
    let exceed_mult = p0 / p1;
    let mut e = exceed_mult.powu(k);
    let mut clean: u32 = 0;
    while e < threshold {
        clean = clean
            .checked_add(1)
            .ok_or_else(|| D8Error::InvalidParameter("pair count overflow".into()))?;
        e = &e * &clean_mult;
        if clean > 10_000 {
            return Err(D8Error::InvalidParameter(
                "pair count exceeded search cap".into(),
            ));
        }
    }
    Ok(k + clean)
}

/// General bounded-difference betting e-process `E_n = prod_i (1 + lambda_i * d_i)`.
pub fn betting_e_general_exact(
    bets: &[Rat],
    diffs: &[Rat],
    controlled_determinism: bool,
) -> Result<Rat, D8Error> {
    if !controlled_determinism {
        return Err(D8Error::UncontrolledDeterminism);
    }
    if bets.len() != diffs.len() {
        return Err(D8Error::InvalidParameter(
            "bets and diffs must have equal length".into(),
        ));
    }
    let one = Rat::one();
    let mut prod = Rat::one();
    for (lam, d) in bets.iter().zip(diffs.iter()) {
        if d.abs() > one {
            return Err(D8Error::InvalidParameter(format!(
                "paired difference must satisfy |d| <= 1, got {d}"
            )));
        }
        let factor = &one + &(lam * d);
        if factor.is_neg() {
            return Err(D8Error::InvalidParameter(format!(
                "nonnegativity violated: 1 + lambda*d = {factor} < 0"
            )));
        }
        prod = &prod * &factor;
    }
    Ok(prod)
}

/// Negative control for Row 2: hindsight (non-predictable) bet `lambda_i = |lambda| * sign(d_i)`
/// chosen after observing `d_i` inflates the null crossing rate.
pub fn nonpredictable_betting_simulation(
    alpha: f64,
    bet_magnitude: f64,
    trials: usize,
    horizon: usize,
    seed: u64,
) -> Result<NullCalibrationResult, D8Error> {
    if !alpha.is_finite() || alpha <= 0.0 || alpha > 1.0 {
        return Err(D8Error::InvalidParameter("alpha must be in (0, 1]".into()));
    }
    if !bet_magnitude.is_finite() || bet_magnitude <= 0.0 || bet_magnitude > 1.0 {
        return Err(D8Error::InvalidParameter(
            "bet_magnitude must be in (0, 1]".into(),
        ));
    }
    let threshold = 1.0 / alpha;
    let mut rng = SplitMix64::new(seed);
    let mut crossings = 0usize;
    for _ in 0..trials {
        let mut e = 1.0_f64;
        for _ in 0..horizon {
            let d = rng.next_rademacher();
            // Non-predictable: chooses sign AFTER observing d!
            let lambda = if d >= 0.0 {
                bet_magnitude
            } else {
                -bet_magnitude
            };
            e *= 1.0 + lambda * d;
            if e >= threshold {
                crossings += 1;
                break;
            }
        }
    }
    let rate = (crossings as f64) / (trials as f64);
    let se = (alpha * (1.0 - alpha) / (trials as f64)).sqrt();
    Ok(NullCalibrationResult {
        seed,
        trials,
        crossings,
        empirical_rate: rate,
        binomial_se: se,
    })
}

// ============================================================================
// Row 3: Error budget for retries (compendium-only)
// ============================================================================

/// Row 3 oracle: level allocated to retry `index >= 1`, `alpha_i = alpha / (i * (i + 1))`.
pub fn retry_level_exact(alpha: &Rat, index: u64) -> Result<Rat, D8Error> {
    if !alpha.is_pos() || alpha > &Rat::one() {
        return Err(D8Error::InvalidParameter(format!(
            "alpha must lie in (0, 1], got {alpha}"
        )));
    }
    if index == 0 {
        return Err(D8Error::InvalidParameter("retry index must be >= 1".into()));
    }
    let denom = i128::from(index) * i128::from(index + 1);
    Ok(alpha / &Rat::from_i128(denom, 1))
}

/// Closed-form telescoping total spent after `m` requests: `alpha * m / (m + 1)`.
pub fn retry_budget_spent_exact(alpha: &Rat, m: u64) -> Result<Rat, D8Error> {
    if !alpha.is_pos() || alpha > &Rat::one() {
        return Err(D8Error::InvalidParameter(format!(
            "alpha must lie in (0, 1], got {alpha}"
        )));
    }
    Ok(alpha * &Rat::from_i128(i128::from(m), i128::from(m + 1)))
}

/// Negative control for Row 3: exact familywise false-promotion probability `1 - (1 - alpha)^m`
/// when spending a constant level `alpha` on each of `m` independent null retries.
pub fn constant_retry_false_promotion_exact(alpha: &Rat, m: u32) -> Result<Rat, D8Error> {
    let one = Rat::one();
    if !alpha.is_pos() || alpha > &one {
        return Err(D8Error::InvalidParameter(format!(
            "alpha must lie in (0, 1], got {alpha}"
        )));
    }
    let keep_one = &one - alpha;
    Ok(&one - &keep_one.powu(m))
}

// ============================================================================
// Row 4: Race correction (compendium-only)
// ============================================================================

/// Row 4 oracle: union-bound per-comparison level `alpha / (n_arms - 1)` for an N-way race (`N >= 2`).
pub fn race_per_comparison_level_exact(alpha: &Rat, n_arms: u64) -> Result<Rat, D8Error> {
    if !alpha.is_pos() || alpha > &Rat::one() {
        return Err(D8Error::InvalidParameter(format!(
            "alpha must lie in (0, 1], got {alpha}"
        )));
    }
    if n_arms < 2 {
        return Err(D8Error::InvalidParameter(format!(
            "race requires at least 2 arms, got {n_arms}"
        )));
    }
    Ok(alpha / &Rat::from_i128(i128::from(n_arms - 1), 1))
}

/// Simulate an N-way null race (1 incumbent vs `N - 1` equal null challengers) using per-comparison
/// level `per_comparison_alpha`; returns the empirical incumbent-retention rate.
pub fn simulate_null_race(
    n_arms: usize,
    per_comparison_alpha: f64,
    trials: usize,
    seed: u64,
) -> Result<NullCalibrationResult, D8Error> {
    if n_arms < 2 || trials == 0 {
        return Err(D8Error::InvalidParameter(
            "n_arms must be >= 2 and trials > 0".into(),
        ));
    }
    let z_crit = normal_quantile(1.0 - per_comparison_alpha)?;
    let mut rng = SplitMix64::new(seed);
    let mut incumbent_displaced = 0usize;
    for _ in 0..trials {
        let mut displaced = false;
        for _ in 0..(n_arms - 1) {
            if rng.next_standard_normal() >= z_crit {
                displaced = true;
            }
        }
        if displaced {
            incumbent_displaced += 1;
        }
    }
    let rate = (incumbent_displaced as f64) / (trials as f64);
    let se = (rate * (1.0 - rate) / (trials as f64)).sqrt();
    Ok(NullCalibrationResult {
        seed,
        trials,
        crossings: incumbent_displaced,
        empirical_rate: rate,
        binomial_se: se,
    })
}

// ============================================================================
// Row 5: Paired lower bound (compendium-only)
// ============================================================================

/// Result of the paired lower bound on log-ratios `l_i = ln(a_i / b_i)`.
#[derive(Debug, Clone, PartialEq)]
pub struct PairedLowerBound {
    pub n: usize,
    pub mean_log_ratio: f64,
    pub sample_std: f64,
    pub t_95: f64,
    pub geometric_mean_ratio: f64,
    pub admitted_ratio: f64,
}

/// Row 5 oracle: admitted lower bound `exp(l_bar - t_{0.95, n-1} * s / sqrt(n))` over `n >= 10` pairs.
pub fn paired_lower_bound(pairs: &[(f64, f64)]) -> Result<PairedLowerBound, D8Error> {
    paired_log_bound(pairs.iter().copied(), 10)
}

// Exact Shewchuk expansion summation with IEEE-754 half-ULP tie-breaking:
// bit-exact and order-invariant across arbitrary scales and signed cancellation.
fn exact_sum(values: impl Iterator<Item = f64>) -> f64 {
    let mut partials: Vec<f64> = Vec::new();
    for mut x in values {
        partials.retain_mut(|slot| {
            let mut y = *slot;
            if x.abs() < y.abs() {
                std::mem::swap(&mut x, &mut y);
            }
            let hi = x + y;
            let lo = y - (hi - x);
            x = hi;
            if lo != 0.0 {
                *slot = lo;
                true
            } else {
                false
            }
        });
        if x != 0.0 {
            partials.push(x);
        }
    }
    let Some(mut hi) = partials.pop() else {
        return 0.0;
    };
    while let Some(y) = partials.pop() {
        let x = hi;
        hi = x + y;
        let lo = y - (hi - x);
        if lo != 0.0 {
            if partials
                .last()
                .is_some_and(|&prev| lo.is_sign_positive() == prev.is_sign_positive())
            {
                let y2 = lo * 2.0;
                let x2 = hi + y2;
                if y2 == x2 - hi {
                    hi = x2;
                }
            }
            break;
        }
    }
    hi
}

/// The A/A control uses the same arithmetic, with B as the numerator
/// and a two-pair minimum. The public D.8 oracle still requires ten.
pub(crate) fn paired_log_bound(
    pairs: impl ExactSizeIterator<Item = (f64, f64)>,
    min_required: usize,
) -> Result<PairedLowerBound, D8Error> {
    let n = pairs.len();
    let min_required = min_required.max(2);
    if n < min_required {
        return Err(D8Error::InsufficientPairs { n, min_required });
    }
    let mut logs = Vec::with_capacity(n);
    let mut constant = None;
    for (a, b) in pairs {
        if !a.is_finite() || !b.is_finite() || a <= 0.0 || b <= 0.0 {
            return Err(D8Error::InvalidParameter(
                "pair values must be finite and strictly positive".into(),
            ));
        }
        let ratio = a / b;
        // Two distinct ratios can round to the same subnormal. Compare
        // those quotients at normal precision before declaring a tie.
        let key = if ratio.is_subnormal() {
            (a * 2.0_f64.powi(53)) / b
        } else {
            ratio
        };
        if logs.is_empty() {
            constant = Some((ratio, key));
        } else if constant != Some((ratio, key)) {
            constant = None;
        }
        // Division preserves cancellation near one. Use a difference of
        // logs when the intermediate quotient overflows or loses precision.
        logs.push(if ratio.is_normal() {
            ratio.ln()
        } else {
            a.ln() - b.ln()
        });
    }
    let t_95 = student_t_95(n - 1)?;
    let (mean, s, geom, admitted) = if let Some((r, key)) = constant {
        // exp(ln(r)) need not round back to r, even for ordinary ratios.
        // Lift subnormal ratios via the already-normalized key so the log
        // does not depend on which pair's scale appeared first.
        let mean = if r.is_subnormal() {
            key.ln() - 53.0 * LN_2
        } else {
            r.ln()
        };
        (mean, 0.0, r, r)
    } else {
        let nf = n as f64;
        let mean = exact_sum(logs.iter().copied()) / nf;
        // Center residuals around the rounded mean so adjacent large logs do
        // not inflate sample_std by sqrt(2) when the mean rounds to an endpoint.
        let offset_mean = exact_sum(logs.iter().map(|&l| l - mean)) / nf;
        let ss = exact_sum(logs.iter().map(|&l| ((l - mean) - offset_mean).powi(2)));
        let s = (ss / (n - 1) as f64).sqrt();
        (
            mean,
            s,
            mean.exp(),
            (mean + (offset_mean - t_95 * s / nf.sqrt())).exp(),
        )
    };
    if !geom.is_finite() || geom <= 0.0 || !admitted.is_finite() || admitted <= 0.0 {
        return Err(D8Error::InvalidParameter(
            "paired ratio result outside finite positive range".into(),
        ));
    }
    Ok(PairedLowerBound {
        n,
        mean_log_ratio: mean,
        sample_std: s,
        t_95,
        geometric_mean_ratio: geom,
        admitted_ratio: admitted,
    })
}

// ============================================================================
// Row 6: Control-variate estimator
// ============================================================================

/// Row 6 oracle: exact variance of the control-variate estimator at optimal `beta`:
/// `Var(Y_hi)/n * (1 - rho^2 * (1 - n/N))`.
pub fn control_variate_variance_exact(
    var_hi: &Rat,
    n: u64,
    big_n: u64,
    rho: &Rat,
) -> Result<Rat, D8Error> {
    let one = Rat::one();
    if var_hi.is_neg() {
        return Err(D8Error::InvalidParameter("var_hi must be >= 0".into()));
    }
    if n == 0 || big_n < n {
        return Err(D8Error::InvalidParameter(format!(
            "requires 1 <= n <= N, got n={n}, N={big_n}"
        )));
    }
    if rho.abs() > one {
        return Err(D8Error::InvalidParameter(format!(
            "correlation rho must satisfy |rho| <= 1, got {rho}"
        )));
    }
    let frac = Rat::from_i128(i128::from(n), i128::from(big_n));
    let reduction = &one - &(&(rho * rho) * &(&one - &frac));
    Ok(&(var_hi / &Rat::from_i128(i128::from(n), 1)) * &reduction)
}

/// Exact variance-saving cap `1 / (1 - rho^2)` as `N -> infinity`.
pub fn control_variate_saving_cap_exact(rho: &Rat) -> Result<Rat, D8Error> {
    let one = Rat::one();
    if rho.abs() >= one {
        return Err(D8Error::InvalidParameter(format!(
            "saving cap requires |rho| < 1, got {rho}"
        )));
    }
    Ok(&one / &(&one - &(rho * rho)))
}

/// Exact control-variate point estimate `Y_hi_bar(n) - beta * (Y_lo_bar(n) - Y_lo_bar(N))`.
pub fn control_variate_estimate_exact(
    y_hi_n: &[Rat],
    y_lo_n: &[Rat],
    y_lo_big_n: &[Rat],
    beta: &Rat,
) -> Result<Rat, D8Error> {
    if y_hi_n.is_empty() || y_hi_n.len() != y_lo_n.len() || y_lo_big_n.len() < y_lo_n.len() {
        return Err(D8Error::InvalidParameter(
            "invalid sample lengths for control-variate estimator".into(),
        ));
    }
    let mean = |xs: &[Rat]| -> Rat {
        let sum = xs.iter().fold(Rat::zero(), |acc, x| &acc + x);
        &sum / &Rat::from_i128(xs.len() as i128, 1)
    };
    let hi_bar = mean(y_hi_n);
    let lo_bar_n = mean(y_lo_n);
    let lo_bar_big = mean(y_lo_big_n);
    Ok(&hi_bar - &(beta * &(&lo_bar_n - &lo_bar_big)))
}

// ============================================================================
// Row 7: Multilevel estimator
// ============================================================================

/// Exact telescoping identity `E[Y_0] + sum_{l=1..L} (E[Y_l] - E[Y_{l-1}])`.
pub fn mlmc_telescoping_exact(level_means: &[Rat]) -> Result<Rat, D8Error> {
    let Some(first) = level_means.first() else {
        return Err(D8Error::InvalidParameter(
            "level_means must be non-empty".into(),
        ));
    };
    let mut acc = first.clone();
    for pair in level_means.windows(2) {
        acc = &acc + &(&pair[1] - &pair[0]);
    }
    Ok(acc)
}

/// Row 7 oracle: exact optimal MLMC total cost `(sum_l sqrt(V_l * C_l))^2 / eps^2` when every
/// `V_l * C_l` is a rational square.
pub fn mlmc_total_cost_exact(
    variances: &[Rat],
    costs: &[Rat],
    eps_sq: &Rat,
) -> Result<Rat, D8Error> {
    if variances.is_empty() || variances.len() != costs.len() {
        return Err(D8Error::InvalidParameter(
            "variances and costs must be non-empty and equal length".into(),
        ));
    }
    if !eps_sq.is_pos() {
        return Err(D8Error::InvalidParameter(
            "target variance eps^2 must be strictly positive".into(),
        ));
    }
    let mut sum_sqrt = Rat::zero();
    for (v, c) in variances.iter().zip(costs.iter()) {
        if !v.is_pos() || !c.is_pos() {
            return Err(D8Error::InvalidParameter(
                "level variances and costs must be strictly positive".into(),
            ));
        }
        let prod = v * c;
        let root = prod.exact_sqrt().ok_or_else(|| {
            D8Error::InvalidParameter(format!(
                "V_l * C_l = {prod} is not an exact rational square"
            ))
        })?;
        sum_sqrt = &sum_sqrt + &root;
    }
    Ok(&(&sum_sqrt * &sum_sqrt) / eps_sq)
}

/// Exact optimal continuous sample allocation `N_l = (sum_j sqrt(V_j C_j)) / eps^2 * sqrt(V_l / C_l)`.
pub fn mlmc_optimal_allocation_exact(
    variances: &[Rat],
    costs: &[Rat],
    eps_sq: &Rat,
) -> Result<Vec<Rat>, D8Error> {
    if variances.is_empty() || variances.len() != costs.len() || !eps_sq.is_pos() {
        return Err(D8Error::InvalidParameter(
            "invalid inputs for MLMC allocation".into(),
        ));
    }
    let mut sum_sqrt = Rat::zero();
    let mut ratios = Vec::with_capacity(variances.len());
    for (v, c) in variances.iter().zip(costs.iter()) {
        if !v.is_pos() || !c.is_pos() {
            return Err(D8Error::InvalidParameter(
                "variances and costs must be positive".into(),
            ));
        }
        let s_prod = (v * c)
            .exact_sqrt()
            .ok_or_else(|| D8Error::InvalidParameter("V_l * C_l not a rational square".into()))?;
        let s_quot = (v / c)
            .exact_sqrt()
            .ok_or_else(|| D8Error::InvalidParameter("V_l / C_l not a rational square".into()))?;
        sum_sqrt = &sum_sqrt + &s_prod;
        ratios.push(s_quot);
    }
    let scale = &sum_sqrt / eps_sq;
    Ok(ratios.into_iter().map(|q| &scale * &q).collect())
}

// ============================================================================
// Row 8: Doubly robust estimator
// ============================================================================

/// Single doubly robust observation `Z = m + A * (Y - m) / p`.
pub fn doubly_robust_value_exact(
    m: &Rat,
    observed: bool,
    y: &Rat,
    p: &Rat,
) -> Result<Rat, D8Error> {
    if !p.is_pos() || p > &Rat::one() {
        return Err(D8Error::InvalidParameter(format!(
            "audit probability p must lie in (0, 1], got {p}"
        )));
    }
    if observed {
        Ok(m + &(&(y - m) / p))
    } else {
        Ok(m.clone())
    }
}

/// Row 8 oracle: exact enumeration of `(E[Z], Var(Z))` for `Y ~ Bernoulli(theta)`, constant cheap
/// prediction `m`, and independent audit indicator `A ~ Bernoulli(p)`.
pub fn doubly_robust_enumeration_exact(
    theta: &Rat,
    m: &Rat,
    p: &Rat,
) -> Result<(Rat, Rat), D8Error> {
    let zero = Rat::zero();
    let one = Rat::one();
    if theta.is_neg() || theta > &one {
        return Err(D8Error::InvalidParameter(format!(
            "theta must lie in [0, 1], got {theta}"
        )));
    }
    if !p.is_pos() || p > &one {
        return Err(D8Error::InvalidParameter(format!(
            "p must lie in (0, 1], got {p}"
        )));
    }
    let states = [
        (theta * p, doubly_robust_value_exact(m, true, &one, p)?),
        (
            theta * &(&one - p),
            doubly_robust_value_exact(m, false, &one, p)?,
        ),
        (
            &(&one - theta) * p,
            doubly_robust_value_exact(m, true, &zero, p)?,
        ),
        (
            &(&one - theta) * &(&one - p),
            doubly_robust_value_exact(m, false, &zero, p)?,
        ),
    ];
    let mut ez = Rat::zero();
    let mut ez2 = Rat::zero();
    for (prob, z) in &states {
        ez = &ez + &(prob * z);
        ez2 = &ez2 + &(prob * &(z * z));
    }
    let var_z = &ez2 - &(&ez * &ez);
    Ok((ez, var_z))
}

/// Exact added variance `((1 - p) / p) * err^2` for a constant prediction error `err = Y - m`.
pub fn doubly_robust_added_variance_exact(err: &Rat, p: &Rat) -> Result<Rat, D8Error> {
    let one = Rat::one();
    if !p.is_pos() || p > &one {
        return Err(D8Error::InvalidParameter("p must lie in (0, 1]".into()));
    }
    Ok(&(&(&one - p) / p) * &(err * err))
}

// ============================================================================
// Row 9: Kendall tau and its top-weighted form
// ============================================================================

/// Row 9 oracle: exact Kendall rank correlation `tau = (concordant - discordant) / C(n, 2)`.
pub fn kendall_tau_exact(x: &[Rat], y: &[Rat]) -> Result<Rat, D8Error> {
    let n = x.len();
    if n < 2 || y.len() != n {
        return Err(D8Error::InvalidParameter(
            "Kendall tau requires equal-length slices of length >= 2".into(),
        ));
    }
    let mut conc: i128 = 0;
    let mut disc: i128 = 0;
    for i in 0..n {
        for j in (i + 1)..n {
            let sx = x[i].cmp(&x[j]);
            let sy = y[i].cmp(&y[j]);
            match (sx, sy) {
                (Ordering::Equal, _) | (_, Ordering::Equal) => {}
                (a, b) if a == b => conc += 1,
                _ => disc += 1,
            }
        }
    }
    let pairs = (n as i128) * ((n - 1) as i128) / 2;
    Ok(Rat::from_i128(conc - disc, pairs))
}

/// Indices in the top band: union of top `m = max(10, 3 * k)` items under `x` and under `y`
/// (higher values are better).
#[must_use]
pub fn kendall_top_band_indices(x: &[Rat], y: &[Rat], k: usize) -> Vec<usize> {
    let n = x.len().min(y.len());
    let m = 10usize.max(3 * k).min(n);
    let top_m = |vals: &[Rat]| -> Vec<usize> {
        let mut idx: Vec<usize> = (0..n).collect();
        idx.sort_by(|&a, &b| vals[b].cmp(&vals[a]).then_with(|| a.cmp(&b)));
        idx.truncate(m);
        idx
    };
    let mut band = top_m(x);
    for i in top_m(y) {
        if !band.contains(&i) {
            band.push(i);
        }
    }
    band.sort_unstable();
    band
}

/// Exact Kendall tau restricted to the top band `m = max(10, 3 * k)`.
pub fn kendall_tau_top_band_exact(x: &[Rat], y: &[Rat], k: usize) -> Result<Rat, D8Error> {
    let idx = kendall_top_band_indices(x, y, k);
    let bx: Vec<Rat> = idx.iter().map(|&i| x[i].clone()).collect();
    let by: Vec<Rat> = idx.iter().map(|&i| y[i].clone()).collect();
    kendall_tau_exact(&bx, &by)
}

/// Seeded bootstrap confidence interval `(lo, hi)` for Kendall tau on float pairs.
pub fn kendall_tau_bootstrap_ci(
    x: &[f64],
    y: &[f64],
    resamples: usize,
    alpha: f64,
    seed: u64,
) -> Result<(f64, f64), D8Error> {
    let n = x.len();
    if n < 2 || y.len() != n || resamples < 20 {
        return Err(D8Error::InvalidParameter(
            "invalid inputs for Kendall bootstrap CI".into(),
        ));
    }
    let mut rng = SplitMix64::new(seed);
    let mut taus = Vec::with_capacity(resamples);
    let mut sx = vec![0.0; n];
    let mut sy = vec![0.0; n];
    for _ in 0..resamples {
        for slot in 0..n {
            let pick = (rng.next_u64() as usize) % n;
            sx[slot] = x[pick];
            sy[slot] = y[pick];
        }
        taus.push(kendall_tau_f64(&sx, &sy));
    }
    taus.sort_by(|a, b| a.total_cmp(b));
    let lo_idx = ((0.5 * alpha) * (resamples as f64)).floor() as usize;
    let hi_idx = (((1.0 - 0.5 * alpha) * (resamples as f64)).ceil() as usize)
        .saturating_sub(1)
        .min(resamples - 1);
    Ok((taus[lo_idx.min(resamples - 1)], taus[hi_idx]))
}

#[must_use]
pub fn kendall_tau_f64(x: &[f64], y: &[f64]) -> f64 {
    let n = x.len().min(y.len());
    if n < 2 {
        return 0.0;
    }
    let mut conc: i64 = 0;
    let mut disc: i64 = 0;
    for i in 0..n {
        for j in (i + 1)..n {
            let dx = x[i] - x[j];
            let dy = y[i] - y[j];
            let p = dx * dy;
            if p > 0.0 {
                conc += 1;
            } else if p < 0.0 {
                disc += 1;
            }
        }
    }
    let pairs = (n * (n - 1) / 2) as f64;
    ((conc - disc) as f64) / pairs
}

// ============================================================================
// Row 10: Split-conformal survivor set
// ============================================================================

/// Row 10 oracle: exact 1-based split-conformal order-statistic index `ceil((n + 1) * (1 - alpha))`.
/// Refuses when the required index exceeds `n` (e.g., `n = 18` at `alpha = 0.05` needs index 19).
pub fn conformal_quantile_index_exact(n: usize, alpha: &Rat) -> Result<usize, D8Error> {
    let one = Rat::one();
    if !alpha.is_pos() || alpha >= &one {
        return Err(D8Error::InvalidParameter(format!(
            "alpha must lie strictly in (0, 1), got {alpha}"
        )));
    }
    let prod = &Rat::from_i128((n + 1) as i128, 1) * &(&one - alpha);
    let idx = ceil_rat_u64(&prod)? as usize;
    if idx == 0 || idx > n {
        return Err(D8Error::InsufficientCalibrationSamples {
            n,
            required_index: idx,
        });
    }
    Ok(idx)
}

/// Exact split-conformal radius `q_hat` (the `ceil((n+1)(1-alpha))`-th smallest residual).
pub fn conformal_qhat_exact(residuals: &[Rat], alpha: &Rat) -> Result<Rat, D8Error> {
    let idx = conformal_quantile_index_exact(residuals.len(), alpha)?;
    let mut sorted = residuals.to_vec();
    for val in &sorted {
        if val.is_neg() {
            return Err(D8Error::InvalidParameter(
                "conformal residuals must be nonnegative".into(),
            ));
        }
    }
    sorted.sort();
    Ok(sorted[idx - 1].clone())
}

/// Exact split-conformal survivor indices: every design within `2 * q_hat` of the `k`-th best
/// cheap score (higher-is-better) advances.
pub fn conformal_survivors_exact(
    cheap_scores: &[Rat],
    k: usize,
    qhat: &Rat,
) -> Result<Vec<usize>, D8Error> {
    if k == 0 || k > cheap_scores.len() || qhat.is_neg() {
        return Err(D8Error::InvalidParameter(
            "invalid k or negative qhat for survivor set".into(),
        ));
    }
    let mut desc = cheap_scores.to_vec();
    desc.sort_by(|a, b| b.cmp(a));
    let kth_best = &desc[k - 1];
    let cutoff = kth_best - &(&ri(2) * qhat);
    Ok(cheap_scores
        .iter()
        .enumerate()
        .filter_map(|(i, s)| (s >= &cutoff).then_some(i))
        .collect())
}

// ============================================================================
// Row 11: Reality band (compendium-only)
// ============================================================================

/// Calibrated reality band `[y_hat - q_hat, y_hat + q_hat]` with sample size and guaranteed level.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RealityBand {
    pub lower: Rat,
    pub upper: Rat,
    pub q_hat: Rat,
    pub n: usize,
    pub order_stat_k: usize,
    pub coverage_level: Rat,
}

/// Exact finite-sample exchangeability coverage `k / (n + 1)` for the `k`-th smallest of `n`
/// calibration residuals (e.g., `n = 20`, 19th order statistic -> `19/21`).
pub fn reality_band_coverage_exact(n: usize, order_stat_k: usize) -> Result<Rat, D8Error> {
    if n == 0 || order_stat_k == 0 || order_stat_k > n {
        return Err(D8Error::InvalidParameter(format!(
            "order statistic k={order_stat_k} must lie in 1..={n}"
        )));
    }
    Ok(Rat::from_i128(order_stat_k as i128, (n + 1) as i128))
}

/// Row 11 oracle: issue a reality band for a calibrated-family design, or refuse uncalibrated ones.
pub fn reality_band_exact(
    y_hat: &Rat,
    calibration_residuals: &[Rat],
    order_stat_k: usize,
    design_in_calibrated_family: bool,
) -> Result<RealityBand, D8Error> {
    if !design_in_calibrated_family {
        return Err(D8Error::OutsideCalibratedFamily);
    }
    let n = calibration_residuals.len();
    let coverage_level = reality_band_coverage_exact(n, order_stat_k)?;
    let mut sorted = calibration_residuals.to_vec();
    for val in &sorted {
        if val.is_neg() {
            return Err(D8Error::InvalidParameter(
                "calibration residuals must be nonnegative".into(),
            ));
        }
    }
    sorted.sort();
    let q_hat = sorted[order_stat_k - 1].clone();
    Ok(RealityBand {
        lower: y_hat - &q_hat,
        upper: y_hat + &q_hat,
        q_hat,
        n,
        order_stat_k,
        coverage_level,
    })
}

// ============================================================================
// Row 12: Zero-failure bound
// ============================================================================

/// Row 12 oracle: exact minimum independent zero-failure episodes `n` satisfying `(1 - p*)^n <= delta`.
///
/// Certified by exact rational logarithmic enclosure `[ln_lo, ln_hi]`, proving both
/// `(1 - p*)^(n - 1) > delta` and `(1 - p*)^n <= delta` with zero floating-point ambiguity.
pub fn zero_failure_min_episodes_exact(p_star: &Rat, delta: &Rat) -> Result<u64, D8Error> {
    let one = Rat::one();
    if !p_star.is_pos() || p_star >= &one {
        return Err(D8Error::InvalidParameter(format!(
            "p_star must lie strictly in (0, 1), got {p_star}"
        )));
    }
    if !delta.is_pos() || delta >= &one {
        return Err(D8Error::InvalidParameter(format!(
            "delta must lie strictly in (0, 1), got {delta}"
        )));
    }
    let inv_delta = &one / delta;
    let inv_one_minus_p = &one / &(&one - p_star);

    let mut terms_y = 8u32;
    let mut terms_ln2 = 16u32;
    for _ in 0..6 {
        let (num_lo, num_hi) = ln_rational_bracket(&inv_delta, terms_y, terms_ln2)?;
        let (den_lo, den_hi) = ln_rational_bracket(&inv_one_minus_p, terms_y, terms_ln2)?;
        let n_lo = ceil_rat_u64(&(&num_lo / &den_hi))?;
        let n_hi = ceil_rat_u64(&(&num_hi / &den_lo))?;
        if n_lo == n_hi {
            return Ok(n_lo);
        }
        terms_y += 8;
        terms_ln2 += 8;
    }
    Err(D8Error::InvalidParameter(
        "failed to isolate exact integer episode count".into(),
    ))
}

/// Certify a zero-failure run's exact upper bound `1 - delta^(1/n) <= ln(1/delta)/n` after verifying
/// episode seed independence.
pub fn zero_failure_upper_bounds(seeds: &[u64], delta: f64) -> Result<(f64, f64), D8Error> {
    if seeds.is_empty() || !delta.is_finite() || delta <= 0.0 || delta >= 1.0 {
        return Err(D8Error::InvalidParameter(
            "invalid seeds or delta for zero-failure bound".into(),
        ));
    }
    let mut sorted = seeds.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    if sorted.len() < seeds.len() {
        return Err(D8Error::DependentSeeds {
            episodes: seeds.len(),
            unique_seeds: sorted.len(),
        });
    }
    let nf = seeds.len() as f64;
    let exact_bound = 1.0 - delta.powf(1.0 / nf);
    let log_bound = (1.0 / delta).ln() / nf;
    Ok((exact_bound, log_bound))
}

// ============================================================================
// Row 13: Bounded-weight importance sampling
// ============================================================================

/// Row 13 oracle: exact importance weight `w = p / (beta * p + (1 - beta) * q_prime)` under a
/// defensive mixture `q = beta * p + (1 - beta) * q'`.
pub fn defensive_mixture_weight_exact(
    p_x: &Rat,
    q_prime_x: &Rat,
    beta: &Rat,
) -> Result<Rat, D8Error> {
    let one = Rat::one();
    if !beta.is_pos() || beta > &one {
        return Err(D8Error::InvalidParameter(format!(
            "defensive mixture beta must lie in (0, 1], got {beta}"
        )));
    }
    if p_x.is_neg() || q_prime_x.is_neg() {
        return Err(D8Error::InvalidParameter(
            "probabilities p_x and q_prime_x must be nonnegative".into(),
        ));
    }
    let q_x = &(beta * p_x) + &(&(&one - beta) * q_prime_x);
    if q_x.is_zero() {
        if p_x.is_zero() {
            return Ok(Rat::zero());
        }
        return Err(D8Error::InvalidParameter(
            "proposal density q(x) = 0 where p(x) > 0".into(),
        ));
    }
    Ok(p_x / &q_x)
}

/// Exact defensive-mixture weight cap and zero-failure bound multiplier `1 / beta`.
pub fn defensive_mixture_bound_factor_exact(beta: &Rat) -> Result<Rat, D8Error> {
    let one = Rat::one();
    if !beta.is_pos() || beta > &one {
        return Err(D8Error::InvalidParameter(format!(
            "beta must lie in (0, 1], got {beta}"
        )));
    }
    Ok(&one / beta)
}

/// Exact expectation `E_q[w(X) * 1[fail(X)]]` over a finite support `[(p_i, q'_i, is_fail)]`.
pub fn importance_sampling_expectation_exact(
    support: &[(Rat, Rat, bool)],
    beta: &Rat,
) -> Result<(Rat, Rat), D8Error> {
    let one = Rat::one();
    let mut sum_p = Rat::zero();
    let mut sum_qp = Rat::zero();
    let mut max_w = Rat::zero();
    let mut est_mean = Rat::zero();
    for (p_i, qp_i, fail) in support {
        sum_p = &sum_p + p_i;
        sum_qp = &sum_qp + qp_i;
        let q_i = &(beta * p_i) + &(&(&one - beta) * qp_i);
        let w_i = defensive_mixture_weight_exact(p_i, qp_i, beta)?;
        if w_i > max_w {
            max_w = w_i.clone();
        }
        if *fail {
            est_mean = &est_mean + &(&q_i * &w_i);
        }
    }
    if sum_p != one || sum_qp != one {
        return Err(D8Error::InvalidParameter(
            "support distributions p and q' must each sum to 1".into(),
        ));
    }
    Ok((est_mean, max_w))
}

// ============================================================================
// Row 14: Splitting variance (evidence_class = "Estimated")
// ============================================================================

/// Row 14 oracle: exact squared coefficient of variation `L * (1 - p_0) / (p_0 * N)` for
/// `L` splitting levels with conditional probability `p_0` and `N` trials per level.
pub fn splitting_cv_squared_exact(
    levels: u64,
    p0: &Rat,
    trials_per_level: u64,
) -> Result<Rat, D8Error> {
    let one = Rat::one();
    if levels == 0 || trials_per_level == 0 {
        return Err(D8Error::InvalidParameter(
            "levels and trials_per_level must be >= 1".into(),
        ));
    }
    if !p0.is_pos() || p0 >= &one {
        return Err(D8Error::InvalidParameter(format!(
            "conditional probability p0 must lie in (0, 1), got {p0}"
        )));
    }
    let num = &Rat::from_i128(i128::from(levels), 1) * &(&one - p0);
    let den = p0 * &Rat::from_i128(i128::from(trials_per_level), 1);
    Ok(&num / &den)
}

/// Validate that child splitting streams are pairwise distinct (no parent-stream cloning).
pub fn verify_splitting_child_streams(stream_ids: &[u64]) -> Result<(), D8Error> {
    let mut uniq = stream_ids.to_vec();
    uniq.sort_unstable();
    uniq.dedup();
    if uniq.len() < stream_ids.len() {
        return Err(D8Error::DuplicateStreams {
            expected: stream_ids.len(),
            unique: uniq.len(),
        });
    }
    Ok(())
}

/// Seeded multilevel splitting estimate of the gambler's ruin hitting probability
/// `P(hit 2^levels before 0 starting from 1) = 1 / 2^levels` using thresholds `2, 4, ..., 2^levels`.
pub fn simulate_random_walk_splitting(
    levels: usize,
    trials_per_level: usize,
    seed: u64,
    duplicate_streams: bool,
) -> Result<f64, D8Error> {
    if levels == 0 || trials_per_level == 0 {
        return Err(D8Error::InvalidParameter(
            "levels and trials_per_level must be >= 1".into(),
        ));
    }
    let mut master = SplitMix64::new(seed);
    let mut prod = 1.0_f64;
    for lvl in 0..levels {
        let start: i64 = 1i64 << lvl;
        let target: i64 = 1i64 << (lvl + 1);
        let shared_seed = master.next_u64();
        let mut hits = 0usize;
        for _ in 0..trials_per_level {
            let child_seed = if duplicate_streams {
                shared_seed
            } else {
                master.next_u64()
            };
            let mut rng = SplitMix64::new(child_seed);
            let mut pos = start;
            while pos > 0 && pos < target {
                if (rng.next_u64() & 1) == 0 {
                    pos += 1;
                } else {
                    pos -= 1;
                }
            }
            if pos == target {
                hits += 1;
            }
        }
        prod *= (hits as f64) / (trials_per_level as f64);
    }
    Ok(prod)
}

// ============================================================================
// Row 15: Unseen-mode mass (Good-Turing)
// ============================================================================

/// Row 15 oracle: exact Good-Turing unseen-mode mass `singleton_modes / failures_seen`.
pub fn good_turing_unseen_mass_exact(
    singleton_modes: u64,
    failures_seen: u64,
) -> Result<Rat, D8Error> {
    if failures_seen == 0 {
        return Err(D8Error::InvalidParameter(
            "failures_seen must be >= 1".into(),
        ));
    }
    if singleton_modes > failures_seen {
        return Err(D8Error::InvalidParameter(format!(
            "singleton_modes={singleton_modes} cannot exceed failures_seen={failures_seen}"
        )));
    }
    Ok(Rat::from_i128(
        i128::from(singleton_modes),
        i128::from(failures_seen),
    ))
}

/// Guard enforcing Row 15's validity domain: Good-Turing is an exploration stopping signal, never
/// an upper bound on unseen failure rate.
pub fn good_turing_as_upper_bound(
    _singleton_modes: u64,
    _failures_seen: u64,
) -> Result<Rat, D8Error> {
    Err(D8Error::GoodTuringNotABound)
}

// ============================================================================
// Row 16: Probability of necessity and contrast
// ============================================================================

/// Attribution verdict comparing `PN(c)` against the placebo flip rate `rho_0`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttributionVerdict {
    NamedCause,
    NotACause,
    ChaoticUnattributable,
}

impl AttributionVerdict {
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::NamedCause => "named-cause",
            Self::NotACause => "not-a-cause",
            Self::ChaoticUnattributable => "chaotic: unattributable",
        }
    }
}

/// Attribution report for one candidate intervention against a placebo replay control.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttributionReport {
    pub pn: Rat,
    pub placebo_flip_rate: Rat,
    pub contrast: Rat,
    pub verdict: AttributionVerdict,
}

/// Row 16 oracle: exact probability of necessity `PN(c) = rescued / failures`.
pub fn probability_of_necessity_exact(rescued: u64, failures: u64) -> Result<Rat, D8Error> {
    if failures == 0 || rescued > failures {
        return Err(D8Error::InvalidParameter(format!(
            "requires 0 <= rescued <= failures and failures >= 1, got {rescued}/{failures}"
        )));
    }
    Ok(Rat::from_i128(i128::from(rescued), i128::from(failures)))
}

/// Exact attribution contrast `PN(c) - rho_0` with chaotic-unattributable detection.
pub fn attribution_contrast_exact(
    cause_rescued: u64,
    placebo_rescued: u64,
    failures: u64,
) -> Result<AttributionReport, D8Error> {
    let pn = probability_of_necessity_exact(cause_rescued, failures)?;
    let rho0 = probability_of_necessity_exact(placebo_rescued, failures)?;
    let contrast = &pn - &rho0;
    let verdict = if rho0 == Rat::one() {
        AttributionVerdict::ChaoticUnattributable
    } else if contrast.is_pos() {
        AttributionVerdict::NamedCause
    } else {
        AttributionVerdict::NotACause
    };
    Ok(AttributionReport {
        pn,
        placebo_flip_rate: rho0,
        contrast,
        verdict,
    })
}

// ============================================================================
// Row 17: Shapley summary
// ============================================================================

fn factorial_i128(k: usize) -> i128 {
    let mut acc: i128 = 1;
    for i in 2..=k {
        acc *= i as i128;
    }
    acc
}

/// Row 17 oracle: exact Shapley value vector `phi_i` over all `2^n` coalitions (`1 <= n <= 12`).
///
/// `v[mask]` is the fraction of failures prevented by coalition `mask`.
pub fn shapley_values_exact(n: usize, v: &[Rat]) -> Result<Vec<Rat>, D8Error> {
    if n == 0 || n > 12 {
        return Err(D8Error::InvalidParameter(format!(
            "Shapley oracle requires 1 <= n <= 12, got {n}"
        )));
    }
    let expected_len = 1usize << n;
    if v.len() != expected_len {
        return Err(D8Error::InvalidParameter(format!(
            "coalition table length {} != 2^{n} ({expected_len})",
            v.len()
        )));
    }
    let n_fact = factorial_i128(n);
    let mut phi = vec![Rat::zero(); n];
    for (i, slot) in phi.iter_mut().enumerate() {
        let bit = 1usize << i;
        let mut acc = Rat::zero();
        for mask in 0..expected_len {
            if (mask & bit) != 0 {
                continue;
            }
            let s = mask.count_ones() as usize;
            let weight = Rat::from_i128(factorial_i128(s) * factorial_i128(n - s - 1), n_fact);
            let marginal = &v[mask | bit] - &v[mask];
            acc = &acc + &(&weight * &marginal);
        }
        *slot = acc;
    }
    Ok(phi)
}

/// Exact single-intervention but-for necessity indicators `v({i}) - v(empty) == 1`.
pub fn shapley_but_for_causes(n: usize, v: &[Rat]) -> Result<Vec<usize>, D8Error> {
    if n == 0 || n > 12 || v.len() != (1usize << n) {
        return Err(D8Error::InvalidParameter(
            "invalid coalition table for but-for necessity".into(),
        ));
    }
    let mut out = Vec::new();
    for i in 0..n {
        let single_rescue = &v[1usize << i] - &v[0];
        if single_rescue == Rat::one() {
            out.push(i);
        }
    }
    Ok(out)
}

// ============================================================================
// Row 18: Value of sample information (EVSI)
// ============================================================================

/// Row 18 oracle: `EVSI = s_tilde * [phi(z) - z * Phi(-z)]` with `z = |m| / s_tilde`.
pub fn evsi_normal(m: f64, s_tilde: f64) -> Result<f64, D8Error> {
    if !m.is_finite() || !s_tilde.is_finite() || s_tilde < 0.0 {
        return Err(D8Error::InvalidParameter(format!(
            "EVSI requires finite m and s_tilde >= 0, got m={m}, s_tilde={s_tilde}"
        )));
    }
    if s_tilde == 0.0 {
        return Ok(0.0);
    }
    let z = m.abs() / s_tilde;
    Ok(s_tilde * (normal_pdf(z) - z * normal_sf(z)))
}

/// Guard enforcing Row 18's validity domain: EVSI ranks experiments only and cannot issue a verdict.
pub fn evsi_as_verdict(_m: f64, _s_tilde: f64) -> Result<bool, D8Error> {
    Err(D8Error::EvsiNotAVerdict)
}

// ============================================================================
// Row 19: Disjoint-reading probe
// ============================================================================

/// Row 19 oracle: exact closed-interval separation check `[a_lo, a_hi] cap [b_lo, b_hi] == empty`.
pub fn probe_separates_intervals_exact(a: (&Rat, &Rat), b: (&Rat, &Rat)) -> Result<bool, D8Error> {
    if a.0 > a.1 || b.0 > b.1 {
        return Err(D8Error::InvalidParameter(
            "interval lower bound cannot exceed upper bound".into(),
        ));
    }
    Ok(a.1 < b.0 || b.1 < a.0)
}

/// Exact reading-interval separation for scalar readings `(r1, r2)` under error radius `eps >= 0`.
pub fn probe_separates_readings_exact(r1: &Rat, r2: &Rat, eps: &Rat) -> Result<bool, D8Error> {
    if eps.is_neg() {
        return Err(D8Error::InvalidParameter(
            "reading error radius eps must be >= 0".into(),
        ));
    }
    let a_lo = r1 - eps;
    let a_hi = r1 + eps;
    let b_lo = r2 - eps;
    let b_hi = r2 + eps;
    probe_separates_intervals_exact((&a_lo, &a_hi), (&b_lo, &b_hi))
}

/// Friction-law fixture of Row 19:
/// `mu_1(v) = 1/2`, `mu_2(v) = 3/10 + (2/5) * v`, and omitted third law `mu_3(v)` that matches
/// `mu_1` up to `v = 1 m/s` and rises linearly to `mu_2(3/2) = 9/10` at `v = 3/2 m/s`.
#[must_use]
pub fn friction_law_mu1(_v: &Rat) -> Rat {
    r(1, 2)
}

#[must_use]
pub fn friction_law_mu2(v: &Rat) -> Rat {
    &r(3, 10) + &(&r(2, 5) * v)
}

#[must_use]
pub fn friction_law_mu3_omitted(v: &Rat) -> Rat {
    let one = Rat::one();
    if v <= &one {
        r(1, 2)
    } else {
        &r(1, 2) + &(&r(4, 5) * &(v - &one))
    }
}
