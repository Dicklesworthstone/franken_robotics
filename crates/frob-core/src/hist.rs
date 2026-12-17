//! Order-independent integer histograms over `f32` bit patterns and octave-splitting
//! integer bin functions (`N35-21`, `KA-800`, §35.7, §35.12, §29.7).
//!
//! Replaces order-dependent mergeable quantile sketches with exact integer counts:
//! - [`bin14`] maps any `f32` directly from its raw IEEE-754 bit pattern (`bits >> 18`)
//!   into 16,384 bins (1 sign bit, 8 exponent bits, top 5 mantissa bits), giving at most
//!   `2^-5 = 3.125%` relative bin width on every positive normal bin.
//! - [`int_bin`] and [`int_bin_bounds`] implement the workspace's single octave-splitting
//!   integer bin function and its exact inverse, shared by channel histograms (`N29a-13`)
//!   and ULP/count histograms in the divergence ledger (`N21b-32`).
//! - [`Hist14`] accumulates `u64` counts in a sparse ordered [`BTreeMap`] with exact
//!   commutative, associative merge (integer addition per bin) and interval-typed
//!   quantiles ([`QuantileInterval`], never a scalar point estimate).
//! - [`two_centroid_sketch`] supplies the textbook order-dependent closest-pair sketch
//!   refuted by `KA-800` / `NC-0413` (§21.20).
//!
//! Determinism class: `D0` (exact integer arithmetic and bit inspection). Prints nothing
//! (rule L-7), links no external JSON library (rule L-5), and uses zero `unsafe`.

use std::collections::BTreeMap;
use std::error::Error;
use std::fmt;

use crate::canon::{self, CanonError, Canonical, CanonicalBytes, Value};
use crate::json::{self, Json, Limits};

/// Canonical schema identifier for serialized [`Hist14`] records.
pub const HIST14_SCHEMA: &str = "frob.hist14/1";

/// Total number of `f32` 14-bit pattern bins (`2^14 = 16,384`).
pub const HIST14_BIN_COUNT: usize = 16_384;

/// Index of the `+0.0` bin (`0x0000_0000 >> 18`).
pub const HIST14_POS_ZERO_BIN: u16 = 0;

/// First positive normal bin (`exp = 1, m = 0`).
pub const HIST14_POS_NORMAL_START: u16 = 32;

/// Last positive finite bin (`exp = 254, m = 31`).
pub const HIST14_POS_FINITE_MAX: u16 = 8_159;

/// First positive non-finite bin (`+inf`, `exp = 255, m = 0`).
pub const HIST14_POS_NON_FINITE_START: u16 = 8_160;

/// Last positive non-finite bin (`+NaN`, `exp = 255, m = 31`).
pub const HIST14_POS_NON_FINITE_END: u16 = 8_191;

/// Index of the `-0.0` bin (`0x8000_0000 >> 18`).
pub const HIST14_NEG_ZERO_BIN: u16 = 8_192;

/// Last negative finite bin (`sign = 1, exp = 254, m = 31`).
pub const HIST14_NEG_FINITE_MAX: u16 = 16_351;

/// First negative non-finite bin (`-inf`, `sign = 1, exp = 255, m = 0`).
pub const HIST14_NEG_NON_FINITE_START: u16 = 16_352;

/// Last negative non-finite bin (`-NaN`, `sign = 1, exp = 255, m = 31`).
pub const HIST14_NEG_NON_FINITE_END: u16 = 16_383;

/// Number of positive normal bins (`254 * 32 = 8,128`).
pub const HIST14_POS_NORMAL_COUNT: usize = 8_128;

/// Default sub-bucket exponent `s = 5` (32 exact bins below `2^5`, `<= 2^-5 = 3.125%` width above).
pub const DEFAULT_INT_SUB_BUCKET_BITS: u32 = 5;

/// Exact binary64 representation of `2^128` (`3.402823669209385e38`), used as the finite
/// exclusive real upper bound of bin `8_159` (and negated lower bound of bin `16_351`)
/// when emitting canonical JSON or exact `f64` bounds.
const POW2_128_F64: f64 = f64::from_bits(0x47F0_0000_0000_0000);

/// Map an IEEE-754 `f32` value to its 14-bit pattern bin: `bits(x) >> 18`.
///
/// Depends solely on the raw bits of `x` (no comparison, logarithm, or rounding).
/// `+0.0` maps to bin `0`; `-0.0` maps to bin `8_192`; non-finite patterns (exponent `255`)
/// fall in `8_160..=8_191` and `16_352..=16_383`.
#[inline]
#[must_use]
pub const fn bin14(x: f32) -> u16 {
    (x.to_bits() >> 18) as u16
}

/// Returns `true` iff `bin` is a valid finite `Hist14` bin index (exponent `!= 255`).
#[inline]
#[must_use]
pub const fn bin14_is_finite(bin: u16) -> bool {
    bin < (HIST14_BIN_COUNT as u16) && ((bin >> 5) & 0xFF) != 0xFF
}

/// Returns `true` iff `bin` is one of the 8,128 positive normal bins (`32..=8_159`).
#[inline]
#[must_use]
pub const fn bin14_is_positive_normal(bin: u16) -> bool {
    bin >= HIST14_POS_NORMAL_START && bin <= HIST14_POS_FINITE_MAX
}

/// Return the `(lower, upper)` bounds of a finite `Hist14` bin in `f32`.
///
/// - Positive finite bins `b` in `0..=8_159`: `[from_bits(b << 18), from_bits((b + 1) << 18))`
///   (half-open; note that for `b == 8_159`, `from_bits(8_160 << 18)` is `f32::INFINITY`, so
///   `lower <= x < upper` holds for every positive finite `f32` including `f32::MAX`).
/// - Negative finite bins `b` in `8_192..=16_351` (mirroring `p = b - 8_192`):
///   `(-from_bits((p + 1) << 18), -from_bits(p << 18)]`, so `lower <= x <= upper` (and
///   `lower < x <= upper` for every negative finite `f32`).
/// - Non-finite bins (`exp == 255`) and indices `>= 16_384` return `None`.
#[inline]
#[must_use]
pub const fn bin14_bounds(bin: u16) -> Option<(f32, f32)> {
    if !bin14_is_finite(bin) {
        return None;
    }
    if bin <= HIST14_POS_FINITE_MAX {
        let lo = f32::from_bits((bin as u32) << 18);
        let hi = f32::from_bits(((bin as u32) + 1) << 18);
        Some((lo, hi))
    } else {
        let p = (bin - HIST14_NEG_ZERO_BIN) as u32;
        let lo = -f32::from_bits((p + 1) << 18);
        let hi = -f32::from_bits(p << 18);
        Some((lo, hi))
    }
}

/// Exact finite binary64 bounds `(lower, upper)` for every finite `Hist14` bin.
///
/// Matches [`bin14_bounds`] widened to `f64`, except that the top positive bin `8_159` uses
/// exact real `2^128` as its finite exclusive upper bound and the bottom negative bin
/// `16_351` uses `-2^128` as its finite lower bound.
#[inline]
#[must_use]
pub const fn bin14_bounds_f64(bin: u16) -> Option<(f64, f64)> {
    let Some((lo, hi)) = bin14_bounds(bin) else {
        return None;
    };
    let lo_f64 = if bin == HIST14_NEG_FINITE_MAX {
        -POW2_128_F64
    } else {
        lo as f64
    };
    let hi_f64 = if bin == HIST14_POS_FINITE_MAX {
        POW2_128_F64
    } else {
        hi as f64
    };
    Some((lo_f64, hi_f64))
}

/// Octave-splitting integer bin function for non-negative integers `q` with sub-bucket
/// exponent `s` (`0 < s < 32`, default `s = 5`).
///
/// - For `q < 2^s`: returns `q` (exact single-integer bins).
/// - For `q >= 2^s`: with `e = floor(log2(q))`, returns
///   `((e - s + 1) << s) | ((q >> (e - s)) & (2^s - 1))`.
///
/// Computed purely with `leading_zeros`, shifts, and masks (total for every `q: u64` and
/// `0 < s < 32`). Every bin above `2^s - 1` has relative width at most `2^-s` of its lower
/// edge. Shared by channel histograms (`N29a-13`) and ULP/count histograms (`N21b-32`).
///
/// # Panics
/// Panics if `s == 0` or `s >= 32`.
#[inline]
#[must_use]
pub const fn int_bin(q: u64, s: u32) -> u32 {
    assert!(
        s > 0 && s < 32,
        "int_bin sub-bucket exponent s must satisfy 0 < s < 32"
    );
    let exact_limit = 1u64 << s;
    if q < exact_limit {
        return q as u32;
    }
    let e = 63 - q.leading_zeros();
    let o = e - s;
    let mask = exact_limit - 1;
    let j = ((q >> o) & mask) as u32;
    ((o + 1) << s) | j
}

/// Exact inverse of [`int_bin`]: returns the inclusive integer interval `[lower, upper]`
/// mapped to bin `b` at sub-bucket exponent `s` (`0 < s < 32`).
///
/// - For `b < 2^s`: returns `(b, b)`.
/// - Otherwise: with `o = (b >> s) - 1` and `j = b & (2^s - 1)`,
///   `lower = (2^s + j) << o` and `upper = lower + 2^o - 1`.
///
/// # Panics
/// Panics if `s == 0`, `s >= 32`, or `b` exceeds the maximum bin representable in `u64`
/// for exponent `s`.
#[inline]
#[must_use]
pub const fn int_bin_bounds(b: u32, s: u32) -> (u64, u64) {
    assert!(
        s > 0 && s < 32,
        "int_bin_bounds sub-bucket exponent s must satisfy 0 < s < 32"
    );
    let exact_limit = 1u32 << s;
    if b < exact_limit {
        let v = b as u64;
        return (v, v);
    }
    let o = (b >> s) - 1;
    assert!(
        o <= 63 - s,
        "int_bin_bounds bin index exceeds u64 range for s"
    );
    let mask = exact_limit - 1;
    let j = (b & mask) as u64;
    let lower = ((1u64 << s) | j) << o;
    let width_minus_one = (1u64 << o) - 1;
    (lower, lower + width_minus_one)
}

/// Errors returned by [`Hist14::quantile`].
///
/// Callers that surface a refusal map these typed errors at the verb boundary; `frob_core::hist`
/// carries no refusal codes of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuantileError {
    /// The histogram holds zero finite samples.
    Empty,
    /// The requested fraction `q_num / q_den` lies outside `(0, 1]` (or `q_den == 0`).
    BadFraction,
}

impl fmt::Display for QuantileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => {
                f.write_str("cannot compute quantile of a histogram with zero finite samples")
            }
            Self::BadFraction => {
                f.write_str("quantile fraction q_num/q_den must satisfy 0 < q_num <= q_den")
            }
        }
    }
}

impl Error for QuantileError {}

/// Errors returned while decoding canonical `frob.hist14/1` JSON or constructing from raw bin maps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HistParseError {
    /// Raw JSON admission failed.
    Json(String),
    /// Field shape, ordering, bin range, or count totals did not conform to `frob.hist14/1`.
    Invalid(String),
}

impl fmt::Display for HistParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Json(msg) => write!(f, "hist14 json admission error: {msg}"),
            Self::Invalid(msg) => write!(f, "invalid frob.hist14/1: {msg}"),
        }
    }
}

impl Error for HistParseError {}

/// Interval-typed quantile returned by [`Hist14::quantile`].
///
/// Exposes the bin interval `[lower, upper)` (mirrored for negative bins), the bin index,
/// the 1-based target rank `r = max(1, ceil(q * n))`, the finite sample count `n`, and the
/// count of excluded non-finite samples. Intentionally provides **no** scalar quantile
/// accessor or conversion to `f32`: a consumer that needs a point must pick a bound explicitly.
#[derive(Debug, Clone, Copy)]
pub struct QuantileInterval {
    pub lower: f32,
    pub upper: f32,
    pub bin: u16,
    pub rank: u64,
    pub n: u64,
    pub excluded_non_finite: u64,
}

impl PartialEq for QuantileInterval {
    fn eq(&self, other: &Self) -> bool {
        self.lower.to_bits() == other.lower.to_bits()
            && self.upper.to_bits() == other.upper.to_bits()
            && self.bin == other.bin
            && self.rank == other.rank
            && self.n == other.n
            && self.excluded_non_finite == other.excluded_non_finite
    }
}

impl Eq for QuantileInterval {}

impl QuantileInterval {
    /// Lower bound of the bin interval.
    #[inline]
    #[must_use]
    pub const fn lower(&self) -> f32 {
        self.lower
    }

    /// Upper bound of the bin interval.
    #[inline]
    #[must_use]
    pub const fn upper(&self) -> f32 {
        self.upper
    }

    /// Pair of `(lower, upper)` bounds of the bin interval.
    #[inline]
    #[must_use]
    pub const fn bounds(&self) -> (f32, f32) {
        (self.lower, self.upper)
    }

    /// 14-bit bin index carrying the target rank.
    #[inline]
    #[must_use]
    pub const fn bin(&self) -> u16 {
        self.bin
    }

    /// 1-based target rank `r = max(1, ceil(q * n))` in the finite sample multiset.
    #[inline]
    #[must_use]
    pub const fn rank(&self) -> u64 {
        self.rank
    }

    /// Total finite sample count in the histogram.
    #[inline]
    #[must_use]
    pub const fn n(&self) -> u64 {
        self.n
    }

    /// Count of non-finite (`±inf`, `NaN`) samples excluded from the quantile calculation.
    #[inline]
    #[must_use]
    pub const fn excluded_non_finite(&self) -> u64 {
        self.excluded_non_finite
    }

    /// Serialize to canonical JSON via [`frob_core::canon`](crate::canon).
    pub fn to_canonical_bytes(&self) -> Result<CanonicalBytes, CanonError> {
        canon::to_canonical(self)
    }
}

impl Canonical for QuantileInterval {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        let (lo_f64, hi_f64) =
            bin14_bounds_f64(self.bin).unwrap_or((f64::from(self.lower), f64::from(self.upper)));
        w.object(|o| {
            o.int53("bin", i64::from(self.bin))?;
            o.u64str("excluded_non_finite", self.excluded_non_finite)?;
            o.f64_shortest("lower", lo_f64)?;
            o.u64str("n", self.n)?;
            o.u64str("rank", self.rank)?;
            o.f64_shortest("upper", hi_f64)?;
            Ok(())
        })
    }
}

/// Sparse, ordered, exact-integer histogram over 14-bit IEEE-754 `f32` bit patterns (`N35-21`).
///
/// Intended for `f32` quantities without a declared channel quantum (numerics diagnostics,
/// residuals, and scale-free quantities outside the telemetry channel registry). Declared
/// telemetry channels always use the quantized form (`N29a-13`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Hist14 {
    counts: BTreeMap<u16, u64>,
}

impl Hist14 {
    /// Construct an empty `Hist14`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            counts: BTreeMap::new(),
        }
    }

    /// Construct a `Hist14` from an explicit bin-count map, validating bin indices `< 16_384`,
    /// ensuring finite, non-finite, and total counts fit in `u64`, and dropping zero-count entries.
    pub fn from_bins(bins: BTreeMap<u16, u64>) -> Result<Self, HistParseError> {
        let mut counts = BTreeMap::new();
        let mut finite_sum = 0u64;
        let mut non_finite_sum = 0u64;
        for (bin, count) in bins {
            if usize::from(bin) >= HIST14_BIN_COUNT {
                return Err(HistParseError::Invalid(format!(
                    "bin index {bin} out of range 0..{HIST14_BIN_COUNT}"
                )));
            }
            if count > 0 {
                if bin14_is_finite(bin) {
                    finite_sum = finite_sum.checked_add(count).ok_or_else(|| {
                        HistParseError::Invalid("finite bin counts overflow u64".to_owned())
                    })?;
                } else {
                    non_finite_sum = non_finite_sum.checked_add(count).ok_or_else(|| {
                        HistParseError::Invalid("non-finite bin counts overflow u64".to_owned())
                    })?;
                }
                counts.insert(bin, count);
            }
        }
        finite_sum
            .checked_add(non_finite_sum)
            .ok_or_else(|| HistParseError::Invalid("total bin counts overflow u64".to_owned()))?;
        Ok(Self { counts })
    }

    /// Record one `f32` observation into bin `bin14(x)`.
    #[inline]
    pub fn add(&mut self, x: f32) {
        self.add_count(x, 1);
    }

    /// Record `count` observations of `f32` value `x` into bin `bin14(x)`.
    ///
    /// No-op when `count == 0`. Uses exact checked addition (panics only on `u64` overflow).
    #[inline]
    pub fn add_count(&mut self, x: f32, count: u64) {
        if count == 0 {
            return;
        }
        let b = bin14(x);
        let entry = self.counts.entry(b).or_insert(0);
        *entry = entry
            .checked_add(count)
            .expect("Hist14 bin count overflowed u64");
    }

    /// Merge `other` into `self` by exact per-bin integer addition (commutative & associative).
    pub fn merge(&mut self, other: &Self) {
        for (&bin, &count) in &other.counts {
            if count == 0 {
                continue;
            }
            let entry = self.counts.entry(bin).or_insert(0);
            *entry = entry
                .checked_add(count)
                .expect("Hist14 merge bin count overflowed u64");
        }
    }

    /// Sparse, ascending-index map of non-zero bin counts.
    #[inline]
    #[must_use]
    pub fn counts(&self) -> &BTreeMap<u16, u64> {
        &self.counts
    }

    /// Count stored in a single 14-bit bin index (`0` if absent).
    #[inline]
    #[must_use]
    pub fn bin_count(&self, bin: u16) -> u64 {
        self.counts.get(&bin).copied().unwrap_or(0)
    }

    /// Total count of finite samples (all bins whose exponent is not `255`).
    #[must_use]
    pub fn finite_count(&self) -> u64 {
        let mut sum = 0u64;
        for (&bin, &count) in &self.counts {
            if bin14_is_finite(bin) {
                sum = sum
                    .checked_add(count)
                    .expect("Hist14 finite_count overflowed u64");
            }
        }
        sum
    }

    /// Total count of non-finite (`±inf`, `NaN`) samples (exponent `255` bins).
    #[must_use]
    pub fn non_finite_count(&self) -> u64 {
        let mut sum = 0u64;
        for (&bin, &count) in &self.counts {
            if !bin14_is_finite(bin) {
                sum = sum
                    .checked_add(count)
                    .expect("Hist14 non_finite_count overflowed u64");
            }
        }
        sum
    }

    /// Total sample count across all bins (`finite_count() + non_finite_count()`).
    #[must_use]
    pub fn total(&self) -> u64 {
        let mut sum = 0u64;
        for &count in self.counts.values() {
            sum = sum
                .checked_add(count)
                .expect("Hist14 total count overflowed u64");
        }
        sum
    }

    /// Compute the exact interval quantile at rational `q = q_num / q_den` (`0 < q_num <= q_den`).
    ///
    /// Computes `rank = max(1, ceil(q_num * n / q_den))` in `u128` (no overflow even at
    /// `n = 2^63` or `u64::MAX`), walks finite bins in value order (negative bins by
    /// descending index `16_351..=8_192`, then positive bins by ascending index `0..=8_159`),
    /// and returns the interval of the bin where cumulative count reaches `rank`.
    /// Non-finite samples are excluded and reported in `excluded_non_finite`.
    pub fn quantile(&self, q_num: u64, q_den: u64) -> Result<QuantileInterval, QuantileError> {
        if q_den == 0 || q_num == 0 || q_num > q_den {
            return Err(QuantileError::BadFraction);
        }
        let n = self.finite_count();
        if n == 0 {
            return Err(QuantileError::Empty);
        }
        let excluded_non_finite = self.non_finite_count();

        let num = u128::from(q_num) * u128::from(n);
        let den = u128::from(q_den);
        let rank_u128 = num.div_ceil(den).max(1);
        debug_assert!(rank_u128 <= u128::from(n));
        let rank = rank_u128 as u64;

        let mut acc = 0u64;

        // 1. Negative finite bins in descending index order (most negative to -0.0).
        for (&bin, &count) in self
            .counts
            .range(HIST14_NEG_ZERO_BIN..=HIST14_NEG_FINITE_MAX)
            .rev()
        {
            acc = acc.saturating_add(count);
            if acc >= rank {
                let (lower, upper) = bin14_bounds(bin).expect("negative finite bin has bounds");
                return Ok(QuantileInterval {
                    lower,
                    upper,
                    bin,
                    rank,
                    n,
                    excluded_non_finite,
                });
            }
        }

        // 2. Positive finite bins in ascending index order (+0.0 to largest positive finite).
        for (&bin, &count) in self
            .counts
            .range(HIST14_POS_ZERO_BIN..=HIST14_POS_FINITE_MAX)
        {
            acc = acc.saturating_add(count);
            if acc >= rank {
                let (lower, upper) = bin14_bounds(bin).expect("positive finite bin has bounds");
                return Ok(QuantileInterval {
                    lower,
                    upper,
                    bin,
                    rank,
                    n,
                    excluded_non_finite,
                });
            }
        }

        unreachable!("rank <= finite_count must match a finite bin")
    }

    /// Serialize this histogram in canonical `frob.hist14/1` JSON via [`frob_core::canon`](crate::canon).
    pub fn to_canonical_bytes(&self) -> Result<CanonicalBytes, CanonError> {
        canon::to_canonical(self)
    }

    /// Admit and decode canonical `frob.hist14/1` JSON bytes via [`frob_core::json`](crate::json).
    ///
    /// Counts are decoded as decimal strings (`u64`), preserving integers above `2^53`.
    pub fn from_canonical_bytes(bytes: &[u8]) -> Result<Self, HistParseError> {
        let admitted = json::admit(bytes, &Limits::default())
            .map_err(|e| HistParseError::Json(e.to_string()))?;
        let root = admitted.value();
        let Some(members) = root.as_object() else {
            return Err(HistParseError::Invalid(
                "frob.hist14/1 root must be a JSON object".to_owned(),
            ));
        };

        let mut seen_bins = false;
        let mut seen_n = false;
        let mut seen_non_finite = false;
        let mut counts = BTreeMap::new();
        let mut actual_n = 0u64;
        let mut actual_non_finite = 0u64;
        let mut declared_n = 0u64;
        let mut declared_non_finite = 0u64;

        for m in members {
            match m.name.as_str() {
                "bins" => {
                    seen_bins = true;
                    let Some(entries) = m.value.value.as_array() else {
                        return Err(HistParseError::Invalid(
                            "`bins` must be an array of [index, count_str] pairs".to_owned(),
                        ));
                    };
                    let mut prev_bin: Option<u16> = None;
                    for entry in entries {
                        let Some(pair) = entry.value.as_array() else {
                            return Err(HistParseError::Invalid(
                                "each entry in `bins` must be a 2-element array".to_owned(),
                            ));
                        };
                        if pair.len() != 2 {
                            return Err(HistParseError::Invalid(format!(
                                "each entry in `bins` must have length 2, got {}",
                                pair.len()
                            )));
                        }
                        let raw_idx = pair[0].value.as_int53().map_err(|e| {
                            HistParseError::Invalid(format!("bin index must be an integer: {e}"))
                        })?;
                        if !(0..HIST14_BIN_COUNT as i64).contains(&raw_idx) {
                            return Err(HistParseError::Invalid(format!(
                                "bin index {raw_idx} out of range 0..{HIST14_BIN_COUNT}"
                            )));
                        }
                        let idx = raw_idx as u16;
                        if let Some(prev) = prev_bin
                            && idx <= prev
                        {
                            return Err(HistParseError::Invalid(format!(
                                "`bins` must be in strictly ascending index order ({idx} after {prev})"
                            )));
                        }
                        prev_bin = Some(idx);

                        let count = pair[1].value.as_u64str().map_err(|e| {
                            HistParseError::Invalid(format!(
                                "bin count at index {idx} must be a decimal u64 string: {e}"
                            ))
                        })?;
                        if count == 0 {
                            return Err(HistParseError::Invalid(format!(
                                "sparse `bins` must not include zero count at index {idx}"
                            )));
                        }
                        if bin14_is_finite(idx) {
                            actual_n = actual_n.checked_add(count).ok_or_else(|| {
                                HistParseError::Invalid("finite bin counts overflow u64".to_owned())
                            })?;
                        } else {
                            actual_non_finite =
                                actual_non_finite.checked_add(count).ok_or_else(|| {
                                    HistParseError::Invalid(
                                        "non-finite bin counts overflow u64".to_owned(),
                                    )
                                })?;
                        }
                        counts.insert(idx, count);
                    }
                }
                "n" => {
                    seen_n = true;
                    declared_n = m.value.value.as_u64str().map_err(|e| {
                        HistParseError::Invalid(format!("`n` must be a decimal u64 string: {e}"))
                    })?;
                }
                "non_finite" => {
                    seen_non_finite = true;
                    declared_non_finite = m.value.value.as_u64str().map_err(|e| {
                        HistParseError::Invalid(format!(
                            "`non_finite` must be a decimal u64 string: {e}"
                        ))
                    })?;
                }
                other => {
                    return Err(HistParseError::Invalid(format!(
                        "unexpected field `{other}` in frob.hist14/1"
                    )));
                }
            }
        }

        if !seen_bins || !seen_n || !seen_non_finite {
            return Err(HistParseError::Invalid(
                "frob.hist14/1 requires `bins`, `n`, and `non_finite`".to_owned(),
            ));
        }

        actual_n
            .checked_add(actual_non_finite)
            .ok_or_else(|| HistParseError::Invalid("total bin counts overflow u64".to_owned()))?;
        if declared_n != actual_n {
            return Err(HistParseError::Invalid(format!(
                "`n` mismatch: declared {declared_n}, finite bin sum is {actual_n}"
            )));
        }
        if declared_non_finite != actual_non_finite {
            return Err(HistParseError::Invalid(format!(
                "`non_finite` mismatch: declared {declared_non_finite}, non-finite bin sum is {actual_non_finite}"
            )));
        }
        Ok(Self { counts })
    }
}

impl Canonical for Hist14 {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        let finite = self.finite_count();
        let non_finite = self.non_finite_count();
        w.object(|o| {
            o.array("bins", |a| {
                for (&idx, &count) in &self.counts {
                    if count == 0 {
                        continue;
                    }
                    a.push_array(|pair| {
                        pair.push_int53(i64::from(idx))?;
                        pair.push_u64str(count);
                        Ok(())
                    })?;
                }
                Ok(())
            })?;
            o.u64str("n", finite)?;
            o.u64str("non_finite", non_finite)?;
            Ok(())
        })
    }
}

/// One weighted centroid in the textbook closest-pair two-centroid quantile sketch
/// (`KA-800` negative control, §21.20).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Centroid {
    pub mean: f64,
    pub weight: u64,
}

/// Textbook order-dependent closest-pair two-centroid sketch (`KA-800` / `NC-0413`, §21.20).
///
/// Inserts points one by one with weight 1; whenever more than two centroids are held,
/// sorts by mean and merges the closest adjacent pair into their weighted mean.
/// Provided solely as the registered negative control proving why mergeable sketches
/// violate determinism class D2 (on `{0, 3, 5, 9}`: order `0, 3, 5, 9` yields
/// `[(8/3, 3), (9, 1)]`, while `0, 9, 5, 3` yields `[(1.5, 2), (7, 2)]`).
#[must_use]
pub fn two_centroid_sketch(values: &[f64]) -> Vec<Centroid> {
    let mut centroids: Vec<Centroid> = Vec::with_capacity(3);
    for &x in values {
        centroids.push(Centroid { mean: x, weight: 1 });
        centroids.sort_by(|a, b| a.mean.total_cmp(&b.mean));
        while centroids.len() > 2 {
            let mut best_idx = 0usize;
            let mut best_gap = f64::INFINITY;
            for i in 0..(centroids.len() - 1) {
                let gap = (centroids[i + 1].mean - centroids[i].mean).abs();
                if gap < best_gap {
                    best_gap = gap;
                    best_idx = i;
                }
            }
            let a = centroids[best_idx];
            let b = centroids[best_idx + 1];
            let w = a.weight + b.weight;
            let mean = (a.mean * (a.weight as f64) + b.mean * (b.weight as f64)) / (w as f64);
            centroids[best_idx] = Centroid { mean, weight: w };
            centroids.remove(best_idx + 1);
        }
    }
    centroids
}

/// Which of the two permitted `QuantileInterval` envelope schema shapes a JSON value matched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuantileShape {
    /// `Hist14` quantile shape (`{ "lower", "upper", "bin", "rank", "n", ... }`).
    Hist14,
    /// Channel-histogram quantile shape (`N29a-13`/`N29a-15`: `{ "p", "rank", "interval", "bin", "count_in_bin", "exact", "overflow" }`).
    Channel,
}

fn is_exact_decimal_str(s: &str) -> bool {
    let rest = s.strip_prefix('-').unwrap_or(s);
    if rest.is_empty() {
        return false;
    }
    let (int_part, frac_part) = match rest.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (rest, None),
    };
    if int_part.is_empty() || !int_part.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    if int_part.len() > 1 && int_part.starts_with('0') {
        return false;
    }
    if let Some(frac) = frac_part
        && (frac.is_empty() || !frac.bytes().all(|b| b.is_ascii_digit()))
    {
        return false;
    }
    true
}

fn is_signed_int_str(s: &str) -> bool {
    if s == "-0" {
        return false;
    }
    let rest = s.strip_prefix('-').unwrap_or(s);
    if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    !(rest.len() > 1 && rest.starts_with('0'))
}

fn parse_pos_u64_str(s: &str) -> Option<u64> {
    if s.is_empty() || s.starts_with('0') || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse::<u64>().ok().filter(|&v| v > 0)
}

fn is_pos_u64_str(s: &str) -> bool {
    parse_pos_u64_str(s).is_some()
}

fn parse_nonneg_u64_str(s: &str) -> Option<u64> {
    if s == "0" {
        Some(0)
    } else {
        parse_pos_u64_str(s)
    }
}

fn is_nonneg_u64_str(s: &str) -> bool {
    parse_nonneg_u64_str(s).is_some()
}

fn is_pos_rational_str(s: &str) -> bool {
    let Some((num, den)) = s.split_once('/') else {
        return false;
    };
    matches!(
        (parse_pos_u64_str(num), parse_pos_u64_str(den)),
        (Some(p), Some(q)) if p <= q
    )
}

/// Validate raw JSON bytes against the two-shape `QuantileInterval` schema contract (`N35-21`).
///
/// Admits strictly:
/// 1. The `Hist14` shape: `{ "lower", "upper", "bin", "rank", "n" }` (optional
///    `"excluded_non_finite"`), with finite numeric bounds and decimal-string `rank`/`n`.
/// 2. The channel-histogram shape (`N29a-13`/`N29a-15`): `{ "p", "rank", "interval": [lo, hi],
///    "bin": [q_lo, q_hi], "count_in_bin", "exact", "overflow" }`, where `"overflow": "none"`
///    requires two decimal-string bounds and `"overflow": "under" | "over"` admits one `null`
///    bound paired with one decimal-string bound.
///
/// Rejects every scalar, every incomplete object (e.g. `{"lower": 3.0}`), every unknown field,
/// and any missing bound without an `overflow` mark.
pub fn validate_quantile_interval_json(bytes: &[u8]) -> Result<QuantileShape, String> {
    let admitted = json::admit(bytes, &Limits::default()).map_err(|e| e.to_string())?;
    let val = admitted.value();
    let Some(members) = val.as_object() else {
        return Err(
            "QuantileInterval must be an object (Hist14 or channel-histogram shape), never a scalar"
                .to_owned(),
        );
    };

    let keys: Vec<&str> = members.iter().map(|m| m.name.as_str()).collect();
    if keys.contains(&"lower") || keys.contains(&"upper") {
        // Shape 1: Hist14 quantile.
        for &k in &keys {
            if !matches!(
                k,
                "lower" | "upper" | "bin" | "rank" | "n" | "excluded_non_finite"
            ) {
                return Err(format!("unexpected field `{k}` in Hist14 QuantileInterval"));
            }
        }
        let lower = val
            .get("lower")
            .ok_or_else(|| "Hist14 QuantileInterval missing `lower`".to_owned())?;
        let upper = val
            .get("upper")
            .ok_or_else(|| "Hist14 QuantileInterval missing `upper`".to_owned())?;
        let bin = val
            .get("bin")
            .ok_or_else(|| "Hist14 QuantileInterval missing `bin`".to_owned())?;
        let rank = val
            .get("rank")
            .ok_or_else(|| "Hist14 QuantileInterval missing `rank`".to_owned())?;
        let n = val
            .get("n")
            .ok_or_else(|| "Hist14 QuantileInterval missing `n`".to_owned())?;

        let (_, lower_val) = lower
            .as_f64_lexeme()
            .map_err(|e| format!("Hist14 `lower` must be finite number: {e}"))?;
        let (_, upper_val) = upper
            .as_f64_lexeme()
            .map_err(|e| format!("Hist14 `upper` must be finite number: {e}"))?;
        if lower_val > upper_val {
            return Err(format!(
                "Hist14 interval inverted: `lower` {lower_val} > `upper` {upper_val}"
            ));
        }
        let bin_i = bin
            .as_int53()
            .map_err(|e| format!("Hist14 `bin` must be integer: {e}"))?;
        if !(0..HIST14_BIN_COUNT as i64).contains(&bin_i) || !bin14_is_finite(bin_i as u16) {
            return Err(format!(
                "Hist14 `bin` {bin_i} must be a finite bin index in 0..16384"
            ));
        }
        let rank_s = rank
            .as_str()
            .ok_or_else(|| "Hist14 `rank` must be positive decimal string".to_owned())?;
        let rank_u64 = parse_pos_u64_str(rank_s)
            .ok_or_else(|| format!("Hist14 `rank` invalid: `{rank_s}`"))?;
        let n_s = n
            .as_str()
            .ok_or_else(|| "Hist14 `n` must be positive decimal string".to_owned())?;
        let n_u64 = parse_pos_u64_str(n_s).ok_or_else(|| format!("Hist14 `n` invalid: `{n_s}`"))?;
        if rank_u64 > n_u64 {
            return Err(format!("Hist14 `rank` {rank_u64} exceeds `n` {n_u64}"));
        }
        if let Some(ex) = val.get("excluded_non_finite") {
            let ex_s = ex
                .as_str()
                .ok_or_else(|| "Hist14 `excluded_non_finite` must be decimal string".to_owned())?;
            let ex_u64 = parse_nonneg_u64_str(ex_s)
                .ok_or_else(|| format!("Hist14 `excluded_non_finite` invalid: `{ex_s}`"))?;
            if n_u64.checked_add(ex_u64).is_none() {
                return Err(format!(
                    "Hist14 `n` ({n_u64}) + `excluded_non_finite` ({ex_u64}) overflows u64"
                ));
            }
        }
        return Ok(QuantileShape::Hist14);
    }

    if keys.contains(&"interval") || keys.contains(&"overflow") || keys.contains(&"p") {
        // Shape 2: channel-histogram quantile (N29a-13 / N29a-15).
        for &k in &keys {
            if !matches!(
                k,
                "p" | "rank" | "interval" | "bin" | "count_in_bin" | "exact" | "overflow"
            ) {
                return Err(format!(
                    "unexpected field `{k}` in channel QuantileInterval"
                ));
            }
        }
        let p = val
            .get("p")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "channel QuantileInterval missing rational string `p`".to_owned())?;
        if !is_pos_rational_str(p) {
            return Err(format!(
                "channel `p` must be positive rational string: `{p}`"
            ));
        }
        let rank = val
            .get("rank")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "channel QuantileInterval missing string `rank`".to_owned())?;
        if !is_pos_u64_str(rank) {
            return Err(format!("channel `rank` invalid: `{rank}`"));
        }
        let count_in_bin = val
            .get("count_in_bin")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "channel QuantileInterval missing string `count_in_bin`".to_owned())?;
        if !is_nonneg_u64_str(count_in_bin) {
            return Err(format!("channel `count_in_bin` invalid: `{count_in_bin}`"));
        }
        match val.get("exact").map(|s| &s.value) {
            Some(Json::Bool(_)) => {}
            _ => return Err("channel QuantileInterval missing boolean `exact`".to_owned()),
        }
        let overflow = val
            .get("overflow")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "channel QuantileInterval missing string `overflow`".to_owned())?;
        if !matches!(overflow, "none" | "under" | "over") {
            return Err(format!(
                "channel `overflow` must be `none`, `under`, or `over`; got `{overflow}`"
            ));
        }

        let interval = val
            .get("interval")
            .and_then(|v| v.as_array())
            .ok_or_else(|| "channel QuantileInterval missing 2-element `interval`".to_owned())?;
        if interval.len() != 2 {
            return Err(format!(
                "channel `interval` must have 2 elements, got {}",
                interval.len()
            ));
        }
        let lo_str = interval[0].value.as_str();
        let hi_str = interval[1].value.as_str();
        let lo_null = matches!(interval[0].value, Json::Null);
        let hi_null = matches!(interval[1].value, Json::Null);

        match overflow {
            "none" => {
                let (Some(lo), Some(hi)) = (lo_str, hi_str) else {
                    return Err(
                        "channel `interval` requires two decimal-string bounds when `overflow` is `none`"
                            .to_owned(),
                    );
                };
                if !is_exact_decimal_str(lo) || !is_exact_decimal_str(hi) {
                    return Err(format!(
                        "channel `interval` bounds must be exact decimals: [{lo}, {hi}]"
                    ));
                }
            }
            "under" => {
                if !lo_null || hi_str.is_none_or(|s| !is_exact_decimal_str(s)) {
                    return Err(
                        "channel `overflow: under` requires `interval: [null, <decimal>]`"
                            .to_owned(),
                    );
                }
            }
            "over" => {
                if lo_str.is_none_or(|s| !is_exact_decimal_str(s)) || !hi_null {
                    return Err(
                        "channel `overflow: over` requires `interval: [<decimal>, null]`"
                            .to_owned(),
                    );
                }
            }
            _ => unreachable!(),
        }

        let bin = val
            .get("bin")
            .and_then(|v| v.as_array())
            .ok_or_else(|| "channel QuantileInterval missing 2-element `bin`".to_owned())?;
        if bin.len() != 2 {
            return Err(format!(
                "channel `bin` must have 2 elements, got {}",
                bin.len()
            ));
        }
        let bin_ok = |el: &Json<'_>, allow_null: bool| match el {
            Json::Str(s) => is_signed_int_str(s),
            Json::Null => allow_null,
            _ => false,
        };
        let allow_lo_null = overflow == "under";
        let allow_hi_null = overflow == "over";
        if !bin_ok(&bin[0].value, allow_lo_null) || !bin_ok(&bin[1].value, allow_hi_null) {
            return Err(
                "channel `bin` elements must be integer strings (or null on the overflow side)"
                    .to_owned(),
            );
        }

        return Ok(QuantileShape::Channel);
    }

    Err(
        "object does not match either Hist14 or channel-histogram QuantileInterval shape"
            .to_owned(),
    )
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{
        Centroid, DEFAULT_INT_SUB_BUCKET_BITS, HIST14_BIN_COUNT, HIST14_POS_FINITE_MAX,
        HIST14_POS_NORMAL_COUNT, HIST14_POS_NORMAL_START, Hist14, QuantileError, QuantileShape,
        bin14, bin14_bounds, bin14_bounds_f64, bin14_is_finite, bin14_is_positive_normal, int_bin,
        int_bin_bounds, two_centroid_sketch, validate_quantile_interval_json,
    };
    use crate::testkit::prop::{self, Gen};
    use crate::testkit::registry::{ControlOutcome, Controls, control};

    #[test]
    fn bin14_exhaustive() {
        // Sampled fast sweep across all 16,384 bins: checks boundary patterns (lo, mid, hi)
        // of every single 14-bit bin (49,152 patterns covering every sign, exponent, subnormal,
        // normal, zero, inf, and NaN bucket). Full 2^32 sweep lives in `bin14_exhaustive_full`.
        for b in 0u32..(HIST14_BIN_COUNT as u32) {
            let base = b << 18;
            for offset in [0u32, 1, 0x1_FFFF, 0x3_FFFF] {
                let bits = base | offset;
                let x = f32::from_bits(bits);
                let got = bin14(x);
                assert_eq!(got, b as u16, "bits={bits:#010x}");
                if x.is_finite() {
                    assert!(bin14_is_finite(got));
                    let (lo, hi) = bin14_bounds(got).expect("finite bin has bounds");
                    if bits >> 31 == 0 {
                        assert!(
                            lo <= x && x < hi,
                            "pos containment failed for bits={bits:#010x} x={x} in [{lo}, {hi})"
                        );
                    } else {
                        assert!(
                            lo < x && x <= hi,
                            "neg containment failed for bits={bits:#010x} x={x} in ({lo}, {hi}]"
                        );
                    }
                } else {
                    assert!(!bin14_is_finite(got));
                    assert!(bin14_bounds(got).is_none());
                }
            }
        }
    }

    #[test]
    #[ignore = "long lane: exhaustive sweep over all 2^32 f32 bit patterns (~1 min in release)"]
    fn bin14_exhaustive_full() {
        for bits in 0u32..=u32::MAX {
            let x = f32::from_bits(bits);
            let got = bin14(x);
            assert_eq!(got, (bits >> 18) as u16);
            if x.is_finite() {
                let (lo, hi) = bin14_bounds(got).expect("finite bin has bounds");
                if bits >> 31 == 0 {
                    assert!(lo <= x && x < hi);
                } else {
                    assert!(lo < x && x <= hi);
                }
            } else {
                assert!(bin14_bounds(got).is_none());
            }
        }
    }

    #[test]
    fn bin14_known_values() {
        assert_eq!(bin14(0.0_f32), 0);
        assert_eq!(bin14(-0.0_f32), 8_192);
        assert_eq!(bin14(1.0_f32), 4_064);
        assert_eq!(bin14(0.999_999_94_f32), 4_063);
        assert_eq!(bin14(3.0_f32), 4_112);
        assert_eq!(bin14(5.0_f32), 4_136);
        assert_eq!(bin14(9.0_f32), 4_164);
        assert_eq!(bin14(f32::INFINITY), 8_160);
        assert_eq!(bin14(f32::NEG_INFINITY), 16_352);
    }

    #[test]
    fn bin_bounds_and_width() {
        assert_eq!(bin14_bounds(4_112), Some((3.0_f32, 3.0625_f32)));
        assert_eq!(bin14_bounds(4_136), Some((5.0_f32, 5.125_f32)));
        assert_eq!(bin14_bounds(4_164), Some((9.0_f32, 9.25_f32)));

        // Every one of the 8,128 positive normal bins satisfies (upper - lower)/lower <= 2^-5 exactly.
        let mut checked = 0usize;
        for b in HIST14_POS_NORMAL_START..=HIST14_POS_FINITE_MAX {
            assert!(bin14_is_positive_normal(b));
            let (lo, hi) = bin14_bounds_f64(b).expect("positive normal bin has finite f64 bounds");
            assert!(lo > 0.0 && hi > lo && hi.is_finite());
            // Exact binary64 comparison: (hi - lo) * 32 <= lo, no rounding loss because
            // hi - lo = 2^(e-5) and lo = (32 + j) * 2^(e-5), so 32 * (hi - lo) = 32 * 2^(e-5) <= lo.
            let diff = hi - lo;
            assert!(
                diff * 32.0 <= lo,
                "bin {b}: width ratio exceeded 2^-5: lo={lo}, hi={hi}"
            );
            assert!(
                diff / lo <= 0.03125_f64,
                "bin {b}: relative width > 2^-5: {}",
                diff / lo
            );
            checked += 1;
        }
        assert_eq!(checked, HIST14_POS_NORMAL_COUNT);
    }

    #[test]
    fn histogram_order_invariant() {
        let mut h_asc = Hist14::new();
        for x in [0.0_f32, 3.0, 5.0, 9.0] {
            h_asc.add(x);
        }
        let mut h_perm = Hist14::new();
        for x in [0.0_f32, 9.0, 5.0, 3.0] {
            h_perm.add(x);
        }
        assert_eq!(h_asc, h_perm);
        assert_eq!(h_asc.total(), 4);
        assert_eq!(h_asc.finite_count(), 4);
        assert_eq!(h_asc.non_finite_count(), 0);
        assert_eq!(h_asc.counts().len(), 4);
        assert_eq!(h_asc.bin_count(0), 1);
        assert_eq!(h_asc.bin_count(4_112), 1);
        assert_eq!(h_asc.bin_count(4_136), 1);
        assert_eq!(h_asc.bin_count(4_164), 1);
    }

    #[inline]
    fn splitmix64(state: &mut u64) -> u64 {
        *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = *state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    #[inline]
    fn draw_f32_sample(rng: &mut u64) -> f32 {
        let w = splitmix64(rng);
        match w & 0xF {
            0 => 0.0_f32,
            1 => -0.0_f32,
            2 => f32::INFINITY,
            3 => f32::NEG_INFINITY,
            4 => f32::NAN,
            5 => f32::from_bits(((w >> 16) as u32 & 0x007F_FFFF) | 1), // positive subnormal
            6 => f32::from_bits(0x8000_0000 | ((w >> 16) as u32 & 0x007F_FFFF) | 1), // neg subnormal
            _ => f32::from_bits((w >> 32) as u32),
        }
    }

    #[test]
    fn merge_is_commutative_associative() {
        // 10^4 seeded cases via STD-TEST `testkit::prop::check` (count passed explicitly):
        // multiset of 1,000 values split into 1..=8 parts and merged in a random order
        // equals the whole histogram, bin for bin.
        prop::check("merge_is_commutative_associative", 10_000, |g: &mut Gen| {
            let mut rng = g.next_u64(0);
            let mut whole = Hist14::new();
            let shard_count = ((g.next_u64(10) % 8) + 1) as usize;
            let mut shards: Vec<Hist14> = (0..shard_count).map(|_| Hist14::new()).collect();
            for i in 0..1_000usize {
                let x = draw_f32_sample(&mut rng);
                whole.add(x);
                let target = (splitmix64(&mut rng) as usize).wrapping_add(i) % shard_count;
                shards[target].add(x);
            }
            // Fisher-Yates permutation of shard merge order.
            let mut order: Vec<usize> = (0..shard_count).collect();
            for i in (1..shard_count).rev() {
                let j = (g.next_u64(12) as usize) % (i + 1);
                order.swap(i, j);
            }
            let mut merged = Hist14::new();
            for idx in order {
                merged.merge(&shards[idx]);
            }
            if merged != whole {
                return Err(format!(
                    "merged histogram differed from whole (shards={shard_count})"
                ));
            }
            Ok(())
        });
    }

    #[test]
    fn quantile_interval_worked() {
        let mut h = Hist14::new();
        for x in [0.0_f32, 3.0, 5.0, 9.0] {
            h.add(x);
        }

        let q25 = h.quantile(1, 4).expect("q=1/4");
        assert_eq!(q25.bin, 0);
        assert_eq!(q25.rank, 1);
        assert_eq!(q25.n, 4);
        assert_eq!(q25.excluded_non_finite, 0);
        assert_eq!((q25.lower, q25.upper), bin14_bounds(0).expect("bin 0"));

        let q50 = h.quantile(1, 2).expect("q=1/2");
        assert_eq!((q50.lower, q50.upper), (3.0_f32, 3.0625_f32));
        assert_eq!(q50.bin, 4_112);
        assert_eq!(q50.rank, 2);
        assert_eq!(q50.n, 4);

        let q75 = h.quantile(3, 4).expect("q=3/4");
        assert_eq!((q75.lower, q75.upper), (5.0_f32, 5.125_f32));
        assert_eq!(q75.bin, 4_136);
        assert_eq!(q75.rank, 3);

        let q100 = h.quantile(1, 1).expect("q=1");
        assert_eq!((q100.lower, q100.upper), (9.0_f32, 9.25_f32));
        assert_eq!(q100.bin, 4_164);
        assert_eq!(q100.rank, 4);

        // Negative values order before positive values, and -0.0 precedes +0.0.
        let mut signed = Hist14::new();
        for x in [-9.0_f32, -3.0, -0.0, 0.0, 3.0] {
            signed.add(x);
        }
        let q1 = signed.quantile(1, 5).expect("most negative");
        assert_eq!(q1.bin, bin14(-9.0_f32));
        let q3 = signed.quantile(3, 5).expect("-0.0 bin");
        assert_eq!(q3.bin, 8_192);
        let q4 = signed.quantile(4, 5).expect("+0.0 bin");
        assert_eq!(q4.bin, 0);
    }

    #[test]
    fn quantile_empty_refuses() {
        let empty = Hist14::new();
        assert_eq!(empty.quantile(1, 2), Err(QuantileError::Empty));

        let mut only_non_finite = Hist14::new();
        only_non_finite.add(f32::NAN);
        only_non_finite.add(f32::INFINITY);
        assert_eq!(only_non_finite.quantile(1, 2), Err(QuantileError::Empty));
    }

    #[test]
    fn quantile_bad_fraction_refuses() {
        let mut h = Hist14::new();
        h.add(1.0_f32);
        assert_eq!(h.quantile(0, 1), Err(QuantileError::BadFraction));
        assert_eq!(h.quantile(3, 2), Err(QuantileError::BadFraction));
        assert_eq!(h.quantile(1, 0), Err(QuantileError::BadFraction));
        assert_eq!(h.quantile(0, 0), Err(QuantileError::BadFraction));
    }

    #[test]
    fn quantile_rank_in_integers() {
        let mut h3 = Hist14::new();
        for x in [1.0_f32, 2.0, 4.0] {
            h3.add(x);
        }
        assert_eq!(h3.quantile(1, 3).expect("1/3").rank, 1);
        assert_eq!(h3.quantile(2, 3).expect("2/3").rank, 2);
        assert_eq!(h3.quantile(3, 3).expect("3/3").rank, 3);

        // n = 2^63, q = 1/1 -> rank = 2^63 with zero overflow.
        let mut huge = Hist14::new();
        let n_huge = 1u64 << 63;
        huge.add_count(1.0_f32, n_huge);
        let q = huge.quantile(1, 1).expect("n=2^63, q=1/1");
        assert_eq!(q.rank, n_huge);
        assert_eq!(q.n, n_huge);
        // Also test near-u64::MAX denominator without u128 overflow: q = (2^62 - 1)/(2^62).
        let q_hi = huge
            .quantile((1u64 << 62) - 1, 1u64 << 62)
            .expect("large fraction without overflow");
        assert_eq!(q_hi.rank, n_huge - 2);
    }

    #[test]
    fn quantile_excludes_non_finite() {
        let mut h = Hist14::new();
        h.add(1.0_f32);
        h.add(f32::NAN);
        h.add(f32::INFINITY);

        assert_eq!(h.total(), 3);
        assert_eq!(h.finite_count(), 1);
        assert_eq!(h.non_finite_count(), 2);

        let q = h.quantile(1, 2).expect("quantile over 1 finite sample");
        assert_eq!(q.n, 1);
        assert_eq!(q.rank, 1);
        assert_eq!(q.excluded_non_finite, 2);
        assert_eq!(q.bin, bin14(1.0_f32));
    }

    #[test]
    fn int_bins_exact_below_32() {
        for q in 0u64..32 {
            let b = int_bin(q, DEFAULT_INT_SUB_BUCKET_BITS);
            assert_eq!(b, q as u32);
            assert_eq!(int_bin_bounds(b, DEFAULT_INT_SUB_BUCKET_BITS), (q, q));
        }
    }

    #[test]
    fn int_bins_relative_width() {
        let s = DEFAULT_INT_SUB_BUCKET_BITS;
        let max_q = 1u64 << 24;
        let max_bin = int_bin(max_q - 1, s);
        for b in (1u32 << s)..=max_bin {
            let (lo, hi) = int_bin_bounds(b, s);
            assert!(lo >= (1u64 << s) && hi >= lo);
            // Half-open real bin width is (hi - lo + 1); exact check: width * 2^s <= lo.
            let width = u128::from(hi - lo) + 1;
            assert!(
                width * (1u128 << s) <= u128::from(lo),
                "int bin {b} [{lo}, {hi}] exceeded 2^-{s} relative width"
            );
        }
        // Spot-check all q < 2^24 fall inside their bin bounds.
        for q in 0u64..max_q {
            let b = int_bin(q, s);
            let (lo, hi) = int_bin_bounds(b, s);
            assert!(lo <= q && q <= hi, "q={q} outside [{lo}, {hi}]");
        }
    }

    #[test]
    fn int_bin_known_values() {
        let s = 5;
        for q in 0u64..=31 {
            assert_eq!(int_bin(q, s), q as u32);
        }
        assert_eq!(int_bin(32, s), 32);
        assert_eq!(int_bin_bounds(32, s), (32, 32));
        assert_eq!(int_bin(63, s), 63);
        assert_eq!(int_bin_bounds(63, s), (63, 63));
        assert_eq!(int_bin(64, s), 64);
        assert_eq!(int_bin_bounds(64, s), (64, 65));
        assert_eq!(int_bin(127, s), 95);
        assert_eq!(int_bin_bounds(95, s), (126, 127));
        assert_eq!(int_bin((1u64 << 24) - 1, s), 639);
        assert_eq!(
            int_bin_bounds(639, s),
            ((1u64 << 24) - (1u64 << 18), (1u64 << 24) - 1)
        );
    }

    #[test]
    fn int_bin_bounds_inverse() {
        for (s, limit) in [(5u32, 1u64 << 24), (3u32, 1u64 << 16)] {
            let max_bin = int_bin(limit - 1, s);
            for b in 0..=max_bin {
                let (lo, hi) = int_bin_bounds(b, s);
                assert_eq!(int_bin(lo, s), b, "s={s} b={b} lo={lo}");
                assert_eq!(int_bin(hi, s), b, "s={s} b={b} hi={hi}");
                assert_eq!(int_bin(hi + 1, s), b + 1, "s={s} b={b} hi+1={}", hi + 1);
            }
        }
    }

    #[test]
    fn int_bin_agrees_with_bin14_on_integers() {
        for q in 32u64..(1u64 << 24) {
            let ib = int_bin(q, 5);
            let (i_lo, i_hi) = int_bin_bounds(ib, 5);
            let fb = bin14(q as f32);
            let (f_lo, f_hi) = bin14_bounds(fb).expect("integer < 2^24 is finite f32");
            assert_eq!(
                f_lo as u64, i_lo,
                "lower bound mismatch at q={q}: int=[{i_lo},{i_hi}] f32=[{f_lo},{f_hi})"
            );
            assert_eq!(
                f_hi as u64,
                i_hi + 1,
                "upper bound mismatch at q={q}: int=[{i_lo},{i_hi}] f32=[{f_lo},{f_hi})"
            );
        }
    }

    #[test]
    fn quantile_schema_two_shapes() {
        let hist14_q = br#"{"bin":4112,"lower":3,"n":"4","rank":"2","upper":3.0625}"#;
        assert_eq!(
            validate_quantile_interval_json(hist14_q),
            Ok(QuantileShape::Hist14)
        );

        let channel_q = br#"{"p":"19/20","rank":"77824000","interval":["12.155","12.475"],"bin":["1216","1247"],"count_in_bin":"912004","exact":false,"overflow":"none"}"#;
        assert_eq!(
            validate_quantile_interval_json(channel_q),
            Ok(QuantileShape::Channel)
        );

        let channel_over = br#"{"p":"19/20","rank":"77824000","interval":["167772.155",null],"bin":["16777216",null],"count_in_bin":"5","exact":false,"overflow":"over"}"#;
        assert_eq!(
            validate_quantile_interval_json(channel_over),
            Ok(QuantileShape::Channel)
        );

        // Negative controls: scalar and single-bound object without overflow must fail.
        assert!(validate_quantile_interval_json(b"41.7").is_err());
        assert!(validate_quantile_interval_json(br#"{"lower":3.0}"#).is_err());
        let bad_missing_overflow = br#"{"p":"19/20","rank":"77824000","interval":["12.155",null],"bin":["1216","1247"],"count_in_bin":"912004","exact":false,"overflow":"none"}"#;
        assert!(validate_quantile_interval_json(bad_missing_overflow).is_err());
    }

    #[test]
    fn two_centroid_sketch_depends_on_order() {
        let s1 = two_centroid_sketch(&[0.0, 3.0, 5.0, 9.0]);
        let s2 = two_centroid_sketch(&[0.0, 9.0, 5.0, 3.0]);

        assert_eq!(s1.len(), 2);
        assert_eq!(s1[0].weight, 3);
        assert!((s1[0].mean - (8.0 / 3.0)).abs() < 1e-12);
        assert_eq!(
            s1[1],
            Centroid {
                mean: 9.0,
                weight: 1
            }
        );

        assert_eq!(
            s2,
            vec![
                Centroid {
                    mean: 1.5,
                    weight: 2
                },
                Centroid {
                    mean: 7.0,
                    weight: 2
                },
            ]
        );
        assert_ne!(s1, s2);

        // Run against the registered negative control in controls.toml whose seed is KA-800.
        let workspace_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let (controls, _) = Controls::load(&workspace_root)
            .expect("load crates/frob-conformance/registry/controls.toml");
        let rec = controls
            .all()
            .iter()
            .find(|c| c.seed == "KA-800")
            .expect("controls.toml must contain a registered control seeded by KA-800");
        let outcome = control(rec, || {
            if s1 != s2 {
                ControlOutcome::Caught
            } else {
                ControlOutcome::Missed
            }
        });
        assert_eq!(outcome, ControlOutcome::Caught);
    }

    #[test]
    fn serde_counts_as_strings() {
        let mut h = Hist14::new();
        let big = 1u64 << 60;
        h.add_count(3.0_f32, big);
        h.add_count(f32::NAN, 7);

        let bytes = h.to_canonical_bytes().expect("canonical serialize Hist14");
        let text = std::str::from_utf8(bytes.as_bytes()).expect("utf8");
        assert!(
            text.contains(&format!("\"{big}\"")),
            "2^60 count must serialize as decimal string: {text}"
        );

        let decoded = Hist14::from_canonical_bytes(bytes.as_bytes()).expect("round-trip Hist14");
        assert_eq!(decoded, h);
        assert_eq!(decoded.bin_count(4_112), big);
        assert_eq!(decoded.finite_count(), big);
        assert_eq!(decoded.non_finite_count(), 7);

        let q = h.quantile(1, 2).expect("quantile with 2^60 count");
        let q_bytes = q
            .to_canonical_bytes()
            .expect("canonical serialize QuantileInterval");
        let q_text = std::str::from_utf8(q_bytes.as_bytes()).expect("utf8");
        assert!(
            q_text.contains(&format!("\"{}\"", big / 2)),
            "rank must serialize as decimal string: {q_text}"
        );
        assert_eq!(
            validate_quantile_interval_json(q_bytes.as_bytes()),
            Ok(QuantileShape::Hist14)
        );
    }

    #[test]
    fn from_canonical_and_from_bins_reject_u64_sum_overflow_without_panicking() {
        let max_s = u64::MAX.to_string();
        for payload in [
            format!(r#"{{"bins":[[0,"{max_s}"],[1,"1"]],"n":"0","non_finite":"0"}}"#),
            format!(r#"{{"bins":[[8160,"{max_s}"],[8161,"1"]],"n":"0","non_finite":"0"}}"#),
            format!(r#"{{"bins":[[0,"{max_s}"],[8160,"1"]],"n":"{max_s}","non_finite":"1"}}"#),
        ] {
            let err = Hist14::from_canonical_bytes(payload.as_bytes())
                .expect_err("u64 count sum overflow must return Err instead of panicking");
            assert!(
                err.to_string().contains("overflow"),
                "expected overflow diagnostic, got: {err}"
            );
        }

        let mut finite_ovf = std::collections::BTreeMap::new();
        finite_ovf.insert(0u16, u64::MAX);
        finite_ovf.insert(1u16, 1);
        assert!(Hist14::from_bins(finite_ovf).is_err());

        let mut total_ovf = std::collections::BTreeMap::new();
        total_ovf.insert(0u16, u64::MAX);
        total_ovf.insert(8_160u16, 1);
        assert!(Hist14::from_bins(total_ovf).is_err());
    }

    #[test]
    fn quantile_schema_rejects_inverted_nonfinite_overflow_and_neg_zero() {
        // Inverted Hist14 interval.
        assert!(
            validate_quantile_interval_json(
                br#"{"bin":4112,"lower":5,"n":"4","rank":"2","upper":3}"#
            )
            .is_err()
        );
        // Non-finite bin index (8160 = +inf).
        assert!(
            validate_quantile_interval_json(
                br#"{"bin":8160,"lower":3,"n":"4","rank":"2","upper":4}"#
            )
            .is_err()
        );
        // rank > n.
        assert!(
            validate_quantile_interval_json(
                br#"{"bin":4112,"lower":3,"n":"4","rank":"5","upper":4}"#
            )
            .is_err()
        );
        // u64 overflow in n.
        assert!(
            validate_quantile_interval_json(
                br#"{"bin":4112,"lower":3,"n":"99999999999999999999999999","rank":"1","upper":4}"#
            )
            .is_err()
        );
        // n + excluded_non_finite overflow.
        let total_ovf = format!(
            r#"{{"bin":4112,"excluded_non_finite":"1","lower":3,"n":"{}","rank":"1","upper":4}}"#,
            u64::MAX
        );
        assert!(validate_quantile_interval_json(total_ovf.as_bytes()).is_err());
        // Channel p > 1.
        assert!(
            validate_quantile_interval_json(
                br#"{"p":"3/2","rank":"1","interval":["1","2"],"bin":["1","2"],"count_in_bin":"1","exact":false,"overflow":"none"}"#
            )
            .is_err()
        );
        // Channel bin with "-0".
        assert!(
            validate_quantile_interval_json(
                br#"{"p":"1/2","rank":"1","interval":["1","2"],"bin":["-0","2"],"count_in_bin":"1","exact":false,"overflow":"none"}"#
            )
            .is_err()
        );
    }
}
