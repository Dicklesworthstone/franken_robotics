#![forbid(unsafe_code)]

//! Exact rational arithmetic, exact decimal/fraction parsing, and exact rational interval
//! algebra for `frob-mission` (`RC2-24`, `BD-129`, `BD-130`).
//!
//! Uses `frob_core::proof::Ratio` (`i128 / u128`, reduced) with checked GCD-cancelled
//! operations and zero floating-point arithmetic. Determinism class D0; zero stdout/stderr.

use std::cmp::Ordering;
use std::fmt;

use frob_core::proof::Ratio;

/// Error returned by exact rational parsing or checked arithmetic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RatError {
    InvalidFormat { input: String, detail: String },
    DivisionByZero,
    Overflow { operation: &'static str },
}

impl fmt::Display for RatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidFormat { input, detail } => {
                write!(f, "invalid exact rational `{input}`: {detail}")
            }
            Self::DivisionByZero => f.write_str("exact rational division by zero"),
            Self::Overflow { operation } => {
                write!(f, "exact rational overflow during {operation}")
            }
        }
    }
}

impl std::error::Error for RatError {}

const fn gcd_u128(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a
}

fn signed_i128(mag: u128, negative: bool, operation: &'static str) -> Result<i128, RatError> {
    if negative && mag == (1_u128 << 127) {
        return Ok(i128::MIN);
    }
    let v = i128::try_from(mag).map_err(|_| RatError::Overflow { operation })?;
    Ok(if negative { -v } else { v })
}

fn from_reduced(num: i128, den: u128, operation: &'static str) -> Result<Ratio, RatError> {
    if den == 0 {
        return Err(RatError::DivisionByZero);
    }
    if num == 0 {
        return Ok(Ratio::zero());
    }
    let g = gcd_u128(num.unsigned_abs(), den);
    let rn = signed_i128(num.unsigned_abs() / g, num < 0, operation)?;
    let rd = den / g;
    if rd == (1_u128 << 127) {
        return Ratio::new(
            rn.checked_neg().ok_or(RatError::Overflow { operation })?,
            i128::MIN,
        )
        .map_err(|_| RatError::Overflow { operation });
    }
    let rd_i = i128::try_from(rd).map_err(|_| RatError::Overflow { operation })?;
    Ratio::new(rn, rd_i).map_err(|_| RatError::Overflow { operation })
}

fn scaled_num(num: i128, factor: u128, operation: &'static str) -> Result<i128, RatError> {
    let mag = num
        .unsigned_abs()
        .checked_mul(factor)
        .ok_or(RatError::Overflow { operation })?;
    signed_i128(mag, num < 0, operation)
}

/// Exact rational addition `a + b` with pre-cancellation to minimize overflow.
pub fn rat_add(a: Ratio, b: Ratio) -> Result<Ratio, RatError> {
    rat_add_sub(a, b, false)
}

/// Exact rational subtraction `a - b` with pre-cancellation to minimize overflow.
pub fn rat_sub(a: Ratio, b: Ratio) -> Result<Ratio, RatError> {
    rat_add_sub(a, b, true)
}

fn rat_add_sub(a: Ratio, b: Ratio, sub: bool) -> Result<Ratio, RatError> {
    let op = if sub { "subtraction" } else { "addition" };
    if a.is_zero() {
        return if sub { rat_neg(b) } else { Ok(b) };
    }
    if b.is_zero() {
        return Ok(a);
    }
    let g = gcd_u128(a.denom(), b.denom());
    let lhs = scaled_num(a.numer(), b.denom() / g, op)?;
    let rhs = scaled_num(b.numer(), a.denom() / g, op)?;
    let num = if sub {
        lhs.checked_sub(rhs)
    } else {
        lhs.checked_add(rhs)
    }
    .ok_or(RatError::Overflow { operation: op })?;
    if num == 0 {
        return Ok(Ratio::zero());
    }
    let c = gcd_u128(num.unsigned_abs(), g);
    let rn = signed_i128(num.unsigned_abs() / c, num < 0, op)?;
    let rd = (a.denom() / g)
        .checked_mul(b.denom() / c)
        .ok_or(RatError::Overflow { operation: op })?;
    from_reduced(rn, rd, op)
}

/// Exact rational multiplication `a * b` with cross-cancellation.
pub fn rat_mul(a: Ratio, b: Ratio) -> Result<Ratio, RatError> {
    if a.is_zero() || b.is_zero() {
        return Ok(Ratio::zero());
    }
    let op = "multiplication";
    let g1 = gcd_u128(a.numer().unsigned_abs(), b.denom());
    let g2 = gcd_u128(b.numer().unsigned_abs(), a.denom());
    let num_mag = (a.numer().unsigned_abs() / g1)
        .checked_mul(b.numer().unsigned_abs() / g2)
        .ok_or(RatError::Overflow { operation: op })?;
    let den = (a.denom() / g2)
        .checked_mul(b.denom() / g1)
        .ok_or(RatError::Overflow { operation: op })?;
    let num = signed_i128(num_mag, a.is_neg() != b.is_neg(), op)?;
    from_reduced(num, den, op)
}

/// Exact rational division `a / b` with cross-cancellation.
pub fn rat_div(a: Ratio, b: Ratio) -> Result<Ratio, RatError> {
    if b.is_zero() {
        return Err(RatError::DivisionByZero);
    }
    if a.is_zero() {
        return Ok(Ratio::zero());
    }
    let op = "division";
    let gn = gcd_u128(a.numer().unsigned_abs(), b.numer().unsigned_abs());
    let gd = gcd_u128(a.denom(), b.denom());
    let num_mag = (a.numer().unsigned_abs() / gn)
        .checked_mul(b.denom() / gd)
        .ok_or(RatError::Overflow { operation: op })?;
    let den = (a.denom() / gd)
        .checked_mul(b.numer().unsigned_abs() / gn)
        .ok_or(RatError::Overflow { operation: op })?;
    let num = signed_i128(num_mag, a.is_neg() != b.is_neg(), op)?;
    from_reduced(num, den, op)
}

/// Exact negation `-a`.
pub fn rat_neg(a: Ratio) -> Result<Ratio, RatError> {
    a.neg_exact().map_err(|_| RatError::Overflow {
        operation: "negation",
    })
}

/// Exact absolute value `|a|`.
pub fn rat_abs(a: Ratio) -> Result<Ratio, RatError> {
    if a.is_neg() { rat_neg(a) } else { Ok(a) }
}

/// Exact reciprocal `1 / a`.
pub fn rat_inv(a: Ratio) -> Result<Ratio, RatError> {
    rat_div(Ratio::one(), a)
}

/// Exact midpoint `(a + b) / 2`.
pub fn rat_midpoint(a: Ratio, b: Ratio) -> Result<Ratio, RatError> {
    rat_div(rat_add(a, b)?, Ratio::from_int(2))
}

/// Parse an exact rational string: integer (`"400"`, `"-60"`), slash fraction (`"3/14"`,
/// `"-1/2"`), or exact finite decimal (`"0.25"`, `"-0.5"`). Rejects floats with exponents,
/// non-ASCII junk, zero denominators, and NaN/Inf.
pub fn parse_ratio(raw: &str) -> Result<Ratio, RatError> {
    let s = raw.trim();
    if s.is_empty() {
        return Err(RatError::InvalidFormat {
            input: raw.to_owned(),
            detail: "empty rational string".to_owned(),
        });
    }
    if s.contains(['e', 'E']) {
        return Err(RatError::InvalidFormat {
            input: raw.to_owned(),
            detail: "scientific notation is rejected; use exact integer, p/q, or finite decimal"
                .to_owned(),
        });
    }
    if let Some((num_s, den_s)) = s.split_once('/') {
        if den_s.contains('/') {
            return Err(RatError::InvalidFormat {
                input: raw.to_owned(),
                detail: "multiple `/` separators".to_owned(),
            });
        }
        let num = parse_signed_i128(num_s, raw)?;
        let den = parse_unsigned_u128(den_s, raw)?;
        if den == 0 {
            return Err(RatError::DivisionByZero);
        }
        return from_reduced(num, den, "parse");
    }
    if let Some((whole_s, frac_s)) = s.split_once('.') {
        if frac_s.contains('.') || frac_s.is_empty() {
            return Err(RatError::InvalidFormat {
                input: raw.to_owned(),
                detail: "malformed finite decimal".to_owned(),
            });
        }
        let negative = whole_s.starts_with('-');
        let whole_digits = whole_s.strip_prefix('-').unwrap_or(whole_s);
        if whole_digits.is_empty()
            || !whole_digits.bytes().all(|b| b.is_ascii_digit())
            || !frac_s.bytes().all(|b| b.is_ascii_digit())
        {
            return Err(RatError::InvalidFormat {
                input: raw.to_owned(),
                detail: "decimal digits must be ASCII 0-9".to_owned(),
            });
        }
        if frac_s.len() > 36 {
            return Err(RatError::Overflow {
                operation: "decimal scaling",
            });
        }
        let mut scale: u128 = 1;
        for _ in 0..frac_s.len() {
            scale = scale.checked_mul(10).ok_or(RatError::Overflow {
                operation: "decimal scaling",
            })?;
        }
        let whole_mag = parse_unsigned_u128(whole_digits, raw)?;
        let frac_mag = parse_unsigned_u128(frac_s, raw)?;
        let total_mag = whole_mag
            .checked_mul(scale)
            .and_then(|w| w.checked_add(frac_mag))
            .ok_or(RatError::Overflow {
                operation: "decimal scaling",
            })?;
        let num = signed_i128(total_mag, negative && total_mag != 0, "parse")?;
        return from_reduced(num, scale, "parse");
    }
    let num = parse_signed_i128(s, raw)?;
    Ok(Ratio::from_int(num))
}

fn parse_signed_i128(s: &str, full: &str) -> Result<i128, RatError> {
    let negative = s.starts_with('-');
    let digits = s.strip_prefix('-').unwrap_or(s);
    let mag = parse_unsigned_u128(digits, full)?;
    signed_i128(mag, negative && mag != 0, "parse")
}

fn parse_unsigned_u128(digits: &str, full: &str) -> Result<u128, RatError> {
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(RatError::InvalidFormat {
            input: full.to_owned(),
            detail: format!("expected digits, got `{digits}`"),
        });
    }
    digits.parse::<u128>().map_err(|_| RatError::Overflow {
        operation: "integer parse",
    })
}

/// Format a `Ratio` in canonical slash notation (`"p"` or `"p/q"`).
#[must_use]
pub fn format_ratio(r: Ratio) -> String {
    r.to_string()
}

/// One nonempty exact rational interval with explicit open/closed endpoint flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RatInterval {
    pub lo: Ratio,
    pub hi: Ratio,
    pub lo_closed: bool,
    pub hi_closed: bool,
}

impl RatInterval {
    /// Construct an interval if nonempty; returns `None` when empty.
    #[must_use]
    pub fn new(lo: Ratio, hi: Ratio, lo_closed: bool, hi_closed: bool) -> Option<Self> {
        match lo.cmp(&hi) {
            Ordering::Greater => None,
            Ordering::Equal if !(lo_closed && hi_closed) => None,
            _ => Some(Self {
                lo,
                hi,
                lo_closed,
                hi_closed,
            }),
        }
    }

    /// Construct a closed interval `[lo, hi]`.
    #[must_use]
    pub fn closed(lo: Ratio, hi: Ratio) -> Option<Self> {
        Self::new(lo, hi, true, true)
    }

    /// Construct a singleton closed interval `[x, x]`.
    #[must_use]
    pub const fn point(x: Ratio) -> Self {
        Self {
            lo: x,
            hi: x,
            lo_closed: true,
            hi_closed: true,
        }
    }

    #[must_use]
    pub fn is_point(self) -> bool {
        self.lo == self.hi && self.lo_closed && self.hi_closed
    }

    #[must_use]
    pub fn contains(self, x: Ratio) -> bool {
        let ge_lo = match x.cmp(&self.lo) {
            Ordering::Greater => true,
            Ordering::Equal => self.lo_closed,
            Ordering::Less => false,
        };
        let le_hi = match x.cmp(&self.hi) {
            Ordering::Less => true,
            Ordering::Equal => self.hi_closed,
            Ordering::Greater => false,
        };
        ge_lo && le_hi
    }

    /// Exact intersection of two intervals (`None` if empty).
    #[must_use]
    pub fn intersect(self, other: Self) -> Option<Self> {
        let (lo, lo_closed) = match self.lo.cmp(&other.lo) {
            Ordering::Greater => (self.lo, self.lo_closed),
            Ordering::Less => (other.lo, other.lo_closed),
            Ordering::Equal => (self.lo, self.lo_closed && other.lo_closed),
        };
        let (hi, hi_closed) = match self.hi.cmp(&other.hi) {
            Ordering::Less => (self.hi, self.hi_closed),
            Ordering::Greater => (other.hi, other.hi_closed),
            Ordering::Equal => (self.hi, self.hi_closed && other.hi_closed),
        };
        Self::new(lo, hi, lo_closed, hi_closed)
    }

    /// Exact set difference `self \ cut` returning 0, 1, or 2 disjoint intervals.
    #[must_use]
    pub fn subtract(self, cut: Self) -> Vec<Self> {
        if self.intersect(cut).is_none() {
            return vec![self];
        }
        let mut out = Vec::new();
        // Left piece: points in `self` strictly below `cut` (or at `cut.lo` when `!cut.lo_closed`).
        let left_hi_closed = !cut.lo_closed;
        if let Some(left) = match self.lo.cmp(&cut.lo) {
            Ordering::Less => Self::new(self.lo, cut.lo, self.lo_closed, left_hi_closed),
            Ordering::Equal => {
                if self.lo_closed && !cut.lo_closed {
                    Some(Self::point(self.lo))
                } else {
                    None
                }
            }
            Ordering::Greater => None,
        } {
            out.push(left);
        }
        // Right piece: points in `self` strictly above `cut` (or at `cut.hi` when `!cut.hi_closed`).
        let right_lo_closed = !cut.hi_closed;
        if let Some(right) = match cut.hi.cmp(&self.hi) {
            Ordering::Less => Self::new(cut.hi, self.hi, right_lo_closed, self.hi_closed),
            Ordering::Equal => {
                if self.hi_closed && !cut.hi_closed {
                    Some(Self::point(self.hi))
                } else {
                    None
                }
            }
            Ordering::Greater => None,
        } {
            out.push(right);
        }
        out
    }

    /// Pick a canonical exact rational point inside this interval.
    /// When `prefer_lower` is true, returns `lo` if `lo_closed`, else the exact midpoint `(lo+hi)/2`.
    /// When `prefer_lower` is false, returns `hi` if `hi_closed`, else the exact midpoint `(lo+hi)/2`.
    pub fn pick_point(self, prefer_lower: bool) -> Result<Ratio, RatError> {
        if self.is_point() {
            return Ok(self.lo);
        }
        if prefer_lower {
            if self.lo_closed {
                return Ok(self.lo);
            }
            return rat_midpoint(self.lo, self.hi);
        }
        if self.hi_closed {
            return Ok(self.hi);
        }
        rat_midpoint(self.lo, self.hi)
    }

    /// Human-readable bracket notation, e.g. `"[3/14, 3/10]"` or `"[1/6, 3/14)"`.
    #[must_use]
    pub fn bracket_string(self) -> String {
        let l = if self.lo_closed { '[' } else { '(' };
        let r = if self.hi_closed { ']' } else { ')' };
        format!("{l}{}, {}{r}", self.lo, self.hi)
    }
}

/// Finite union of sorted, disjoint, nonempty exact rational intervals.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RatIntervalSet {
    pub pieces: Vec<RatInterval>,
}

impl RatIntervalSet {
    #[must_use]
    pub const fn empty() -> Self {
        Self { pieces: Vec::new() }
    }

    #[must_use]
    pub fn from_interval(iv: RatInterval) -> Self {
        Self { pieces: vec![iv] }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.pieces.is_empty()
    }

    #[must_use]
    pub fn contains(&self, x: Ratio) -> bool {
        self.pieces.iter().any(|p| p.contains(x))
    }

    /// Intersect this set with one interval.
    #[must_use]
    pub fn intersect_interval(&self, iv: RatInterval) -> Self {
        let pieces = self.pieces.iter().filter_map(|p| p.intersect(iv)).collect();
        Self { pieces }
    }

    /// Subtract one interval from every piece, keeping pieces sorted and disjoint.
    #[must_use]
    pub fn subtract_interval(&self, cut: RatInterval) -> Self {
        let mut pieces = Vec::new();
        for &p in &self.pieces {
            pieces.extend(p.subtract(cut));
        }
        Self { pieces }
    }

    /// Exact supremum of `|x|` across this nonempty set, together with a witness point if
    /// the supremum is attained (closed) or a nearby boundary point.
    pub fn max_abs(&self) -> Result<Option<(Ratio, bool, Ratio)>, RatError> {
        let mut best: Option<(Ratio, bool, Ratio)> = None;
        for &p in &self.pieces {
            let candidates = [
                (rat_abs(p.lo)?, p.lo_closed, p.lo),
                (rat_abs(p.hi)?, p.hi_closed, p.hi),
            ];
            for (mag, closed, pt) in candidates {
                let replace = match best {
                    None => true,
                    Some((b_mag, b_closed, _)) => {
                        mag > b_mag || (mag == b_mag && closed && !b_closed)
                    }
                };
                if replace {
                    best = Some((mag, closed, pt));
                }
            }
        }
        Ok(best)
    }

    /// Pick a canonical exact rational member of this set (if nonempty).
    pub fn pick_point(&self, prefer_lower_positive: bool) -> Result<Option<Ratio>, RatError> {
        if self.pieces.is_empty() {
            return Ok(None);
        }
        if prefer_lower_positive {
            for &p in &self.pieces {
                if p.lo > Ratio::zero() && p.lo_closed {
                    return Ok(Some(p.lo));
                }
            }
        }
        // Prefer the piece with largest `|x|` endpoint to maximize observation separation margin.
        let mut chosen = self.pieces[0];
        let mut best_mag = rat_abs(chosen.lo)?.max(rat_abs(chosen.hi)?);
        for &p in &self.pieces[1..] {
            let m = rat_abs(p.lo)?.max(rat_abs(p.hi)?);
            if m > best_mag {
                best_mag = m;
                chosen = p;
            }
        }
        let prefer_lo = rat_abs(chosen.lo)? > rat_abs(chosen.hi)?;
        chosen.pick_point(prefer_lo).map(Some)
    }
}
