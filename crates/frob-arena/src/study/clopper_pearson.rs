//! Exact Clopper-Pearson endpoints on a dyadic grid (`N24b-06`, PO-ARENA-03, §24.10).
//!
//! An endpoint is the integer `j` of the probability `j / 2^48`. The lower one is rounded down and the upper one up, so
//! an interval always contains the true one. A binomial tail is first enclosed with 64-bit integers that carry a bound on
//! what they rounded away. Only when the enclosure cannot tell the tail from its limit is it worked out in big integers,
//! so every endpoint is the one that big integers alone would give.
//!
//! Determinism class D0; zero floating point; zero `unsafe`; zero `serde`; zero stdout/stderr (L-7).

#![forbid(unsafe_code)]

use frob_core::canon::Int;

/// Binary digits of the grid.
pub const GRID_BITS: u32 = 48;
/// The probability one on the grid.
pub const GRID: u64 = 1 << GRID_BITS;
/// The largest sample size this module works out: 49,152-bit integers in the undecided cases.
pub const LARGEST_N: u32 = 1024;
/// The largest numerator and denominator of a reduced [`Ratio`].
const LARGEST_PART: u128 = 1 << 40;
/// The most digits of a decimal behind its point.
const MOST_DIGITS: usize = 12;

/// A reduced fraction below one: a level or a tail, which are above zero, or a margin, which may be zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Ratio {
    num: u64,
    den: u64,
}

impl Ratio {
    fn new(num: u128, den: u128) -> Option<Self> {
        if num == 0 || num >= den {
            return None;
        }
        let (mut a, mut b) = (den, num);
        while b != 0 {
            (a, b) = (b, a % b);
        }
        let (num, den) = (num / a, den / a);
        (den <= LARGEST_PART).then_some(Self {
            num: u64::try_from(num).ok()?,
            den: u64::try_from(den).ok()?,
        })
    }

    /// Reads `0.05`, `1/20` or `0.05/250500`. Nothing outside (0, 1) and nothing with more than twelve decimals passes.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let (over, under) = text.split_once('/').unwrap_or((text, "1"));
        let ((a, a_scale), (b, b_scale)) = (decimal(over)?, decimal(under)?);
        Self::new(a.checked_mul(b_scale)?, b.checked_mul(a_scale)?)
    }

    /// Reads a margin: the same, or zero.
    #[must_use]
    pub fn parse_margin(text: &str) -> Option<Self> {
        match decimal(text) {
            Some((0, _)) => Some(Self { num: 0, den: 1 }),
            _ => Self::parse(text),
        }
    }

    /// This fraction divided by `parts`.
    #[must_use]
    pub fn split(self, parts: u32) -> Option<Self> {
        Self::new(
            u128::from(self.num),
            u128::from(self.den) * u128::from(parts),
        )
    }

    /// One minus this fraction.
    #[must_use]
    pub fn complement(self) -> Self {
        Self {
            num: self.den - self.num,
            den: self.den,
        }
    }

    /// Numerator and denominator, in lowest terms.
    #[must_use]
    pub const fn parts(self) -> (u64, u64) {
        (self.num, self.den)
    }

    /// The shortest decimal that is exactly this fraction, if twelve decimals suffice.
    #[must_use]
    pub fn decimal(self) -> Option<String> {
        let scale = 10_u64.pow(12);
        if !scale.is_multiple_of(self.den) {
            return None;
        }
        if self.num == 0 {
            return Some("0".to_owned());
        }
        let digits = format!("{:012}", self.num * (scale / self.den));
        Some(format!("0.{}", digits.trim_end_matches('0')))
    }

    /// Orders `grid / 2^48` against this fraction.
    #[must_use]
    pub fn compare_grid(self, grid: i64) -> std::cmp::Ordering {
        let own = i128::from(self.num) << GRID_BITS;
        (i128::from(grid) * i128::from(self.den)).cmp(&own)
    }
}

impl std::fmt::Display for Ratio {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}", self.num, self.den)
    }
}

/// The digits of a plain decimal as an integer, and the power of ten it is divided by.
fn decimal(text: &str) -> Option<(u128, u128)> {
    let (whole, behind) = match text.split_once('.') {
        Some((_, "")) => return None,
        Some(parts) => parts,
        None => (text, ""),
    };
    let digits = |part: &str| part.bytes().all(|b| b.is_ascii_digit());
    if whole.is_empty()
        || whole.len() > 12
        || (whole.len() > 1 && whole.starts_with('0'))
        || behind.len() > MOST_DIGITS
        || !digits(whole)
        || !digits(behind)
    {
        return None;
    }
    let value = format!("{whole}{behind}").parse().ok()?;
    Some((value, 10_u128.pow(u32::try_from(behind.len()).ok()?)))
}

/// A positive number rounded down to `m * 2^e` with `2^63 <= m`. Every operation loses less than the share `2^-62` of its
/// result, so after a chain of `k` operations the true value is below `m * 2^e * (1 + k * 2^-61)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Low {
    // The order of the fields makes the derived order the order of the values.
    e: i32,
    m: u64,
}

impl Low {
    fn normal(wide: u128, e: i32) -> Self {
        let up = 64 - i32::try_from(wide.leading_zeros()).unwrap_or(64);
        let m = if up >= 0 { wide >> up } else { wide << -up };
        Self {
            e: e + up,
            m: m as u64,
        }
    }

    /// Exact. `n` is not zero.
    pub(super) fn of(n: u64) -> Self {
        debug_assert!(n != 0, "zero has no leading digit");
        Self::normal(u128::from(n), 0)
    }

    pub(super) fn times(self, other: Self) -> Self {
        Self::normal(u128::from(self.m) * u128::from(other.m), self.e + other.e)
    }

    /// Division by a whole number that is exact and not zero.
    pub(super) fn over(self, n: u64) -> Self {
        Self::normal((u128::from(self.m) << 64) / u128::from(n), self.e - 64)
    }

    pub(super) fn plus(self, other: Self) -> Self {
        let (small, big) = if self < other {
            (self, other)
        } else {
            (other, self)
        };
        let apart = big.e - small.e;
        if apart >= 64 {
            return big;
        }
        Self::normal(u128::from(big.m) + u128::from(small.m >> apart), big.e)
    }

    fn power(self, mut k: u32) -> Self {
        let (mut out, mut square) = (Self::of(1), self);
        while k > 0 {
            if k & 1 == 1 {
                out = out.times(square);
            }
            square = square.times(square);
            k >>= 1;
        }
        out
    }

    pub(super) fn factorial(n: u32) -> Self {
        (2..=u64::from(n)).fold(Self::of(1), |product, i| product.times(Self::of(i)))
    }

    /// A number the true value stays below after `steps` operations.
    pub(super) fn raised(self, steps: u32) -> Self {
        let more = (u128::from(self.m) * u128::from(steps)) >> 61;
        let wide = u128::from(self.m) + more + 1;
        match u64::try_from(wide) {
            Ok(m) => Self { e: self.e, m },
            Err(_) => Self {
                e: self.e + 1,
                m: wide.div_ceil(2) as u64,
            },
        }
    }

    /// The nearest whole number, halves to the even one. The value is below `2^32`.
    pub(super) fn nearest(self) -> u64 {
        let down = u32::try_from(-self.e).unwrap_or(0);
        if down > 65 {
            return 0;
        }
        let wide = u128::from(self.m);
        let (whole, rest) = (wide >> down, wide & ((1 << down) - 1));
        let half = 1_u128 << (down - 1);
        let up = rest > half || (rest == half && whole & 1 == 1);
        whole as u64 + u64::from(up)
    }
}

/// Whether P(X >= k) exceeds `tail` for X ~ Binomial(n, j / 2^48), with 0 < k <= n and 0 < j < 2^48.
///
/// With r = 2^48 - j the tail is `j^k * A / ((n - k)! * 2^(48 n))`, where A and B start at one and, for i from n - 1 down to
/// k, `B <- (i + 1) r B` and `A <- B + (n - i) j A`.
fn exceeds(n: u32, k: u32, j: u64, tail: Ratio) -> bool {
    let (mut a, mut b) = (Low::of(1), Low::of(1));
    for i in (k..n).rev() {
        b = b.times(Low::of(u64::from(i + 1) * (GRID - j)));
        a = b.plus(a.times(Low::of(u64::from(n - i) * j)));
    }
    let left = a.times(Low::of(j).power(k)).times(Low::of(tail.den));
    let mut right = Low::factorial(n - k).times(Low::of(tail.num));
    right.e += (GRID_BITS * n) as i32;
    // The sum takes two steps for each of its terms, a power as many as its exponent, a factorial as many as its factors.
    let steps = 4 * n + 8;
    if left > right.raised(steps) {
        true
    } else if left.raised(steps) <= right {
        false
    } else {
        exceeds_exactly(n, k, j, tail)
    }
}

/// The same question in big integers.
fn exceeds_exactly(n: u32, k: u32, j: u64, tail: Ratio) -> bool {
    let int = Int::from_u64;
    let (mut a, mut b) = (Int::one(), Int::one());
    for i in (k..n).rev() {
        b = &b * &int(u64::from(i + 1) * (GRID - j));
        a = &b + &(&a * &int(u64::from(n - i) * j));
    }
    let left = (0..k).fold(&a * &int(tail.den), |product, _| &product * &int(j));
    let right = (2..=u64::from(n - k)).fold(int(tail.num), |product, i| &product * &int(i));
    left > right.times_pow2((GRID_BITS * n) as usize)
}

/// The lower endpoint for `k` of `n` with `tail` below it, rounded down to the grid.
///
/// # Panics
/// When `k` exceeds `n` or `n` exceeds [`LARGEST_N`].
#[must_use]
pub fn lower(n: u32, k: u32, tail: Ratio) -> u64 {
    assert!(k <= n && n <= LARGEST_N, "{k} of {n} is not a count here");
    if k == 0 {
        return 0;
    }
    if frob_core::planted!(crate::planted::CATALOG, "nc-2913") {
        // The normal approximation, for a tail of 1/80.
        let p = f64::from(k) / f64::from(n);
        let low = p - 2.241_402_727_604_947 * (p * (1.0 - p) / f64::from(n)).sqrt();
        return (low.max(0.0) * GRID as f64) as u64;
    }
    let (mut low, mut high) = (0, GRID);
    while high - low > 1 {
        let middle = low + (high - low) / 2;
        if exceeds(n, k, middle, tail) {
            high = middle;
        } else {
            low = middle;
        }
    }
    if frob_core::planted!(crate::planted::CATALOG, "nc-2911") {
        return high;
    }
    low
}

/// The upper endpoint for `k` of `n` with `tail` above it, rounded up to the grid: `n - k` misses read from the other side.
///
/// # Panics
/// When `k` exceeds `n` or `n` exceeds [`LARGEST_N`].
#[must_use]
pub fn upper(n: u32, k: u32, tail: Ratio) -> u64 {
    assert!(k <= n, "{k} of {n} is not a count");
    GRID - lower(n, n - k, tail)
}

/// Whether the upper endpoint for `k` of `n` lies above the grid point `j`, with k < n and 0 < j < 2^48.
pub(super) fn upper_is_above(n: u32, k: u32, j: u64, tail: Ratio) -> bool {
    exceeds(n, n - k, GRID - j, tail)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ratio(text: &str) -> Ratio {
        Ratio::parse(text).unwrap()
    }

    /// The probability at a grid point.
    fn shown(grid: u64) -> f64 {
        grid as f64 / GRID as f64
    }

    fn near(grid: u64, expected: f64) {
        assert!(
            (shown(grid) - expected).abs() <= 1e-6,
            "{} is not {expected}",
            shown(grid)
        );
    }

    /// P(X >= k) as `sum / 2^(48 n)`, term by term from Pascal's triangle: it shares nothing with `exceeds`.
    fn tail_sum(n: u32, k: u32, j: u64) -> Int {
        let mut row = vec![Int::one()];
        for _ in 0..n {
            let mut next = vec![Int::one()];
            next.extend(row.windows(2).map(|pair| &pair[0] + &pair[1]));
            next.push(Int::one());
            row = next;
        }
        let powers = |base: u64| {
            let mut out = vec![Int::one()];
            for i in 0..n as usize {
                out.push(&out[i] * &Int::from_u64(base));
            }
            out
        };
        let (hit, miss) = (powers(j), powers(GRID - j));
        (k..=n).fold(Int::from_u64(0), |sum, i| {
            let (i, rest) = (i as usize, (n - i) as usize);
            &sum + &(&row[i] * &(&hit[i] * &miss[rest]))
        })
    }

    fn above(n: u32, k: u32, j: u64, tail: Ratio) -> bool {
        let (num, den) = tail.parts();
        &tail_sum(n, k, j) * &Int::from_u64(den)
            > Int::from_u64(num).times_pow2((GRID_BITS * n) as usize)
    }

    #[test]
    fn ratios_are_read_in_lowest_terms() {
        assert_eq!(ratio("0.05"), ratio("1/20"));
        assert_eq!(ratio("0.05/250500").to_string(), "1/5010000");
        assert_eq!(ratio("0.050").decimal().unwrap(), "0.05");
        assert_eq!(ratio("1/3").decimal(), None);
        assert_eq!(ratio("1/40").complement().to_string(), "39/40");
        for wrong in [
            "0",
            "0.0",
            "1",
            "1.5",
            "-0.1",
            "",
            ".5",
            "5.",
            "0.05/",
            "/20",
            "1/0",
            "01/20",
            "1e-3",
            "0.0000000000001",
            "1/2/3",
            "1/2000000000000",
        ] {
            assert_eq!(Ratio::parse(wrong), None, "{wrong}");
        }
        for zero in ["0", "0.0"] {
            let margin = Ratio::parse_margin(zero).unwrap();
            assert_eq!(margin.decimal().unwrap(), "0");
            assert_eq!(margin.compare_grid(0), std::cmp::Ordering::Equal);
        }
        assert_eq!(Ratio::parse_margin("0.05"), Ratio::parse("1/20"));
        for wrong in ["1", "-0", "0/20", ""] {
            assert_eq!(Ratio::parse_margin(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn cp_zero_count_upper() {
        let u = upper(64, 0, ratio("1/80"));
        near(u, 0.066_178);
        assert!(shown(u) >= 1.0 - 0.0125_f64.powf(1.0 / 64.0) - 1e-15);
        assert_eq!(lower(64, 0, ratio("1/80")), 0);
        assert_eq!(upper(64, 64, ratio("1/80")), GRID);
    }

    #[test]
    fn cp_interval_15_of_64() {
        near(lower(64, 15, ratio("1/80")), 0.126_606);
        near(upper(64, 15, ratio("1/80")), 0.374_338);
    }

    #[test]
    fn cp_interval_1_of_64() {
        near(lower(64, 1, ratio("1/80")), 0.000_197);
        near(upper(64, 1, ratio("1/80")), 0.095_612);
    }

    /// Every endpoint is the outermost grid point next to the true one, for a thousand cases drawn at random.
    #[test]
    fn cp_outward_rounding() {
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        let mut draw = |below: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state % below
        };
        for _ in 0..1_000 {
            let n = 1 + draw(48) as u32;
            let k = draw(u64::from(n) + 1) as u32;
            let tail = Ratio::new(1 + u128::from(draw(500)), 2_000).unwrap();
            let (l, u) = (lower(n, k, tail), upper(n, k, tail));
            if k > 0 {
                assert!(!above(n, k, l, tail), "L({k}; {n}, {tail}) is too high");
                assert!(above(n, k, l + 1, tail), "L({k}; {n}, {tail}) is too low");
            }
            if k < n {
                // P(X <= k | u) = P(Y >= n - k | 1 - u).
                assert!(
                    !above(n, n - k, GRID - u, tail),
                    "U({k}; {n}, {tail}) is too low"
                );
                assert!(
                    above(n, n - k, GRID - u + 1, tail),
                    "U({k}; {n}, {tail}) is too high"
                );
            }
        }
    }

    /// Where the 64-bit enclosure gives an answer, it is the one of the big integers, right beside the limit too.
    #[test]
    fn the_enclosure_agrees_with_big_integers() {
        for (n, k) in [
            (1, 1),
            (2, 1),
            (64, 15),
            (86, 86),
            (256, 3),
            (256, 200),
            (1024, 1024),
        ] {
            for tail in ["1/80", "0.05/1002000", "0.9"] {
                let tail = ratio(tail);
                let l = lower(n, k, tail);
                for j in l.saturating_sub(2).max(1)..=(l + 3).min(GRID - 1) {
                    assert_eq!(
                        exceeds(n, k, j, tail),
                        exceeds_exactly(n, k, j, tail),
                        "{k} of {n} at {j}"
                    );
                }
            }
        }
    }

    #[test]
    fn rounded_numbers_stay_below_the_true_ones() {
        let third = Low::of(1).over(3);
        let sum = third.plus(third).plus(third);
        assert!(sum < Low::of(1) && Low::of(1) < sum.raised(3));
        assert_eq!(Low::factorial(20), Low::of(2_432_902_008_176_640_000));
        assert_eq!(Low::of(7).over(2).nearest(), 4);
        assert_eq!(Low::of(5).over(2).nearest(), 2);
        assert_eq!(Low::of(1).over(2).nearest(), 0);
        assert_eq!(Low::of(1_000_000).nearest(), 1_000_000);
        assert_eq!(Low::of(1).over(1 << 40).nearest(), 0);
    }
}
