#![deny(unsafe_code)]

//! Standalone standard-library-only exact-rational re-derivation for the cart
//! docking plan-time pilots (`BD-041`, `PILOT-PT-06`, `PILOT-PT-07`, `N41-24`,
//! `GATE-GAUNT-08`, §20.16, §25.15, §25.22, §38.5, §46, C-19, T-23).
//!
//! Determinism class D0. Uses exact reduced `i128` rationals and exact `u128`
//! integer square roots exclusively — zero floating-point types and zero
//! third-party dependencies.

#[cfg(all(feature = "conformance", not(debug_assertions)))]
compile_error!(
    "docking_exact feature `conformance` (and mutation features implying it) is forbidden in release builds (N38b-04, BD-025)"
);

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::ops::{Add, Div, Mul, Neg, Sub};
use std::path::{Path, PathBuf};

/// Exact reduced rational number `num / den` over `i128` with `den > 0` and
/// `gcd(|num|, den) == 1`. Zero is canonically `0 / 1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rat {
    num: i128,
    den: i128,
}

impl Rat {
    /// Construct the reduced rational `num / den`. Panics if `den == 0`.
    #[must_use]
    pub fn new(num: i128, den: i128) -> Self {
        assert!(den != 0, "rational denominator must be nonzero");
        if num == 0 {
            return Self { num: 0, den: 1 };
        }
        let (n, d) = if den < 0 {
            (
                num.checked_neg().expect("rational numerator overflow"),
                den.checked_neg().expect("rational denominator overflow"),
            )
        } else {
            (num, den)
        };
        let g = gcd_u128(n.unsigned_abs(), d.unsigned_abs()) as i128;
        Self {
            num: n / g,
            den: d / g,
        }
    }

    /// Construct an integer rational `n / 1`.
    #[must_use]
    pub const fn from_int(n: i128) -> Self {
        Self { num: n, den: 1 }
    }

    /// Exact zero `0 / 1`.
    #[must_use]
    pub const fn zero() -> Self {
        Self { num: 0, den: 1 }
    }

    /// Exact one `1 / 1`.
    #[must_use]
    pub const fn one() -> Self {
        Self { num: 1, den: 1 }
    }

    /// Reduced numerator.
    #[must_use]
    pub const fn num(self) -> i128 {
        self.num
    }

    /// Reduced positive denominator.
    #[must_use]
    pub const fn den(self) -> i128 {
        self.den
    }

    /// Exact absolute value `|self|`.
    #[must_use]
    pub fn abs(self) -> Self {
        Self {
            num: self.num.checked_abs().expect("rational abs overflow"),
            den: self.den,
        }
    }

    /// Exact reciprocal `1 / self`. Panics if `self == 0`.
    #[must_use]
    pub fn recip(self) -> Self {
        Self::new(self.den, self.num)
    }

    /// Parse exact `"p"` or `"p/q"` string into a reduced [`Rat`].
    pub fn parse_str(raw: &str) -> Result<Self, String> {
        let s = raw.trim();
        if let Some((a, b)) = s.split_once('/') {
            let num: i128 = a
                .trim()
                .parse()
                .map_err(|e| format!("invalid rational numerator `{s}`: {e}"))?;
            let den: i128 = b
                .trim()
                .parse()
                .map_err(|e| format!("invalid rational denominator `{s}`: {e}"))?;
            if den == 0 {
                return Err(format!("zero denominator in `{s}`"));
            }
            Ok(Self::new(num, den))
        } else {
            let num: i128 = s
                .parse()
                .map_err(|e| format!("invalid integer rational `{s}`: {e}"))?;
            Ok(Self::from_int(num))
        }
    }

    /// Format a non-negative rational rounded to `places` decimal digits using
    /// exact integer arithmetic (half-up).
    #[must_use]
    pub fn format_decimal(self, places: u32) -> String {
        let neg = self.num < 0;
        let abs_n = self.num.unsigned_abs();
        let abs_d = self.den.unsigned_abs();
        let scale = pow10_u128(places);
        let scaled_num = abs_n
            .checked_mul(scale)
            .expect("decimal format numerator overflow");
        let q = scaled_num / abs_d;
        let rem = scaled_num % abs_d;
        let rounded = if rem.checked_mul(2).expect("rem*2") >= abs_d {
            q + 1
        } else {
            q
        };
        format_scaled_u128(neg && rounded != 0, rounded, places)
    }
}

impl fmt::Display for Rat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.den == 1 {
            write!(f, "{}", self.num)
        } else {
            write!(f, "{}/{}", self.num, self.den)
        }
    }
}

impl Ord for Rat {
    fn cmp(&self, other: &Self) -> Ordering {
        // Cross-multiply with gcd reduction to avoid unnecessary overflow.
        let g = gcd_u128(self.den.unsigned_abs(), other.den.unsigned_abs()) as i128;
        let lhs = self
            .num
            .checked_mul(other.den / g)
            .expect("rational cmp lhs overflow");
        let rhs = other
            .num
            .checked_mul(self.den / g)
            .expect("rational cmp rhs overflow");
        lhs.cmp(&rhs)
    }
}

impl PartialOrd for Rat {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Add for Rat {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        let g = gcd_u128(self.den.unsigned_abs(), rhs.den.unsigned_abs()) as i128;
        let d1 = self.den / g;
        let d2 = rhs.den / g;
        let num = self
            .num
            .checked_mul(d2)
            .expect("add lhs")
            .checked_add(rhs.num.checked_mul(d1).expect("add rhs"))
            .expect("add sum");
        let den = d1.checked_mul(rhs.den).expect("add den");
        Self::new(num, den)
    }
}

impl Sub for Rat {
    type Output = Self;
    fn sub(self, rhs: Self) -> Self {
        self + (-rhs)
    }
}

impl Neg for Rat {
    type Output = Self;
    fn neg(self) -> Self {
        Self {
            num: self.num.checked_neg().expect("neg overflow"),
            den: self.den,
        }
    }
}

impl Rat {
    fn mul_exact(self, rhs: Self) -> Self {
        if self.num == 0 || rhs.num == 0 {
            return Self::zero();
        }
        let g1 = gcd_u128(self.num.unsigned_abs(), rhs.den.unsigned_abs()) as i128;
        let g2 = gcd_u128(rhs.num.unsigned_abs(), self.den.unsigned_abs()) as i128;
        let num = (self.num / g1).checked_mul(rhs.num / g2).expect("mul num");
        let den = (self.den / g2).checked_mul(rhs.den / g1).expect("mul den");
        Self::new(num, den)
    }
}

impl Mul for Rat {
    type Output = Self;
    fn mul(self, rhs: Self) -> Self {
        self.mul_exact(rhs)
    }
}

impl Div for Rat {
    type Output = Self;
    fn div(self, rhs: Self) -> Self {
        self.mul_exact(rhs.recip())
    }
}

fn gcd_u128(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    if a == 0 { 1 } else { a }
}

fn pow10_u128(places: u32) -> u128 {
    let mut out = 1u128;
    for _ in 0..places {
        out = out.checked_mul(10).expect("pow10 overflow");
    }
    out
}

/// Exact floor integer square root of `n` (`isqrt(n)^2 <= n < (isqrt(n) + 1)^2`).
#[must_use]
pub fn isqrt_u128(n: u128) -> u128 {
    if n < 2 {
        return n;
    }
    let shift = (128 - n.leading_zeros()).div_ceil(2);
    let mut x = 1u128 << shift;
    loop {
        let next = (x + n / x) >> 1;
        if next >= x {
            return x;
        }
        x = next;
    }
}

/// Format `sqrt(radicand)` rounded to `places` decimal digits using exact `u128`
/// integer square roots and exact half-up inequality comparison (zero floating point).
#[must_use]
pub fn format_sqrt_decimal(radicand: Rat, places: u32) -> String {
    assert!(radicand.num >= 0, "sqrt radicand must be non-negative");
    let p = radicand.num.unsigned_abs();
    let q = radicand.den.unsigned_abs();
    let scale = pow10_u128(places);
    let scale_sq = scale.checked_mul(scale).expect("scale^2 overflow");
    let p_scaled = p.checked_mul(scale_sq).expect("p*scale^2 overflow");

    let m = isqrt_u128(p_scaled / q);
    // Exact half-up check: sqrt(p_scaled / q) >= m + 1/2  <=>  4 * p_scaled >= (2m + 1)^2 * q
    let two_m_plus_1 = 2u128
        .checked_mul(m)
        .expect("2m")
        .checked_add(1)
        .expect("2m+1");
    let lhs = p_scaled.checked_mul(4).expect("4*p_scaled");
    let rhs = two_m_plus_1
        .checked_mul(two_m_plus_1)
        .expect("(2m+1)^2")
        .checked_mul(q)
        .expect("(2m+1)^2 * q");
    let rounded = if lhs >= rhs { m + 1 } else { m };
    format_scaled_u128(false, rounded, places)
}

fn format_scaled_u128(neg: bool, scaled: u128, places: u32) -> String {
    let sign = if neg { "-" } else { "" };
    if places == 0 {
        return format!("{sign}{scaled}");
    }
    let div = pow10_u128(places);
    let whole = scaled / div;
    let frac = scaled % div;
    format!("{sign}{whole}.{frac:0width$}", width = places as usize)
}

// ===========================================================================
// Check (a): Two-gain docking grid (561 cells)
// ===========================================================================

/// Actuator bound grid size `i = 0..=16` (`U = 1/2 + i/32`).
pub const GRID_U_STEPS: u32 = 17;

/// Sensor error grid size `j = 0..=32` (`eps = j/64`).
pub const GRID_EPS_STEPS: u32 = 33;

/// Grid actuator bound `U(i) = 1/2 + i/32 = (16 + i) / 32`.
#[must_use]
pub fn grid_u(i: u32) -> Rat {
    Rat::new(16 + i128::from(i), 32)
}

/// Grid sensor error radius `eps(j) = j / 64`.
#[must_use]
pub fn grid_eps(j: u32) -> Rat {
    Rat::new(i128::from(j), 64)
}

/// True iff grid cell `(i, j)` lies strictly on the boundary `2*j == 32 + i`.
#[must_use]
pub const fn is_boundary_cell(i: u32, j: u32) -> bool {
    2 * j == 32 + i
}

/// Exact classifier on cell `(i, j)` with explicit strictness flag:
/// - `strict == true`: `eps < (U + 1/2) / 4`, equivalently `2*j < 32 + i`.
/// - `strict == false` (negative control): `eps <= (U + 1/2) / 4`, equivalently `2*j <= 32 + i`.
#[must_use]
pub fn classify_cell_with_strictness(i: u32, j: u32, strict: bool) -> bool {
    let lhs = 2 * j;
    let rhs = 32 + i;
    if strict { lhs < rhs } else { lhs <= rhs }
}

/// Production grid cell classifier: strict `<` by default; replaced by `<=` when
/// the conformance-only mutation feature `non-strict-docking-classifier` is active.
#[must_use]
pub fn classify_cell(i: u32, j: u32) -> bool {
    let strict = !cfg!(feature = "non-strict-docking-classifier");
    classify_cell_with_strictness(i, j, strict)
}

/// Grid classification summary across all `17 * 33 = 561` cells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GridSummary {
    pub cells: usize,
    pub admitted: usize,
    pub excluded: usize,
    pub boundary_cells: Vec<(u32, u32)>,
}

/// Evaluate all 561 cells using `classify_cell_with_strictness(i, j, strict)`.
#[must_use]
pub fn classify_grid_with_strictness(strict: bool) -> GridSummary {
    let mut cells = 0usize;
    let mut admitted = 0usize;
    let mut excluded = 0usize;
    let mut boundary_cells = Vec::new();
    for i in 0..GRID_U_STEPS {
        for j in 0..GRID_EPS_STEPS {
            cells += 1;
            if is_boundary_cell(i, j) {
                boundary_cells.push((i, j));
            }
            if classify_cell_with_strictness(i, j, strict) {
                admitted += 1;
            } else {
                excluded += 1;
            }
        }
    }
    GridSummary {
        cells,
        admitted,
        excluded,
        boundary_cells,
    }
}

/// Evaluate all 561 cells using the active [`classify_cell`] comparator.
#[must_use]
pub fn classify_grid() -> GridSummary {
    classify_grid_with_strictness(!cfg!(feature = "non-strict-docking-classifier"))
}

/// Negative-control check (step 7): count how many cells flip label when `<` is
/// replaced by `<=` across the 561-cell grid.
#[must_use]
pub fn nonstrict_control_changed_cells() -> Vec<(u32, u32)> {
    let mut changed = Vec::new();
    for i in 0..GRID_U_STEPS {
        for j in 0..GRID_EPS_STEPS {
            if classify_cell_with_strictness(i, j, true)
                != classify_cell_with_strictness(i, j, false)
            {
                changed.push((i, j));
            }
        }
    }
    changed
}

// ===========================================================================
// Checks (b), (c), (d), (e): ZOH integration, witnesses, optimal probe, equality, late packet
// ===========================================================================

/// Exact 3-tick zero-order-hold integration from `(x_0, v_0) = (0, 0)` with
/// constant acceleration `g * u_k` per 1 s tick:
/// `x_{k+1} = x_k + v_k + (g * u_k) / 2`, `v_{k+1} = v_k + g * u_k`.
#[must_use]
pub fn integrate_cart(gain: Rat, commands: [Rat; 3]) -> (Rat, Rat) {
    let half = Rat::new(1, 2);
    let mut x = Rat::zero();
    let mut v = Rat::zero();
    for u in commands {
        let a = gain * u;
        x = x + v + a * half;
        v = v + a;
    }
    (x, v)
}

/// Closed-form terminal command sequence `(p, 1/g - 2p, p - 1/g)` targeting `(1, 0)`.
#[must_use]
pub fn docking_commands(gain: Rat, first_command: Rat) -> [Rat; 3] {
    let inv_g = gain.recip();
    let two = Rat::from_int(2);
    let u0 = first_command;
    let u1 = inv_g - two * u0;
    let u2 = u0 - inv_g;
    [u0, u1, u2]
}

/// Maximum absolute command `max_k |u_k|`.
#[must_use]
pub fn max_abs_command(commands: [Rat; 3]) -> Rat {
    commands
        .into_iter()
        .map(Rat::abs)
        .max()
        .unwrap_or_else(Rat::zero)
}

/// Witness check (c): for every `i in 0..=16`, verify that `p = (U + 1/2)/2`
/// yields valid commands within `U` reaching `(1, 0)` for both `g = 1` and `g = 2`.
#[must_use]
pub fn verify_optimal_probe_across_u_grid() -> bool {
    let half = Rat::new(1, 2);
    let two = Rat::from_int(2);
    let target = (Rat::one(), Rat::zero());
    for i in 0..GRID_U_STEPS {
        let u_bound = grid_u(i);
        let p = (u_bound + half) / two;
        for g in [Rat::from_int(1), Rat::from_int(2)] {
            let cmds = docking_commands(g, p);
            if max_abs_command(cmds) > u_bound {
                return false;
            }
            if integrate_cart(g, cmds) != target {
                return false;
            }
        }
    }
    true
}

/// Equality witness (d) at `U = 3/4, p = 5/8, eps = 5/16`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EqualityWitness {
    pub u_bound: Rat,
    pub p: Rat,
    pub eps: Rat,
    pub shared_reading: Rat,
    pub u1_g1: Rat,
    pub u1_g2: Rat,
}

/// Compute the equality-boundary aliasing witness at `U = 3/4`, `p = 5/8`, `eps = 5/16`.
#[must_use]
pub fn equality_witness() -> EqualityWitness {
    let u_bound = Rat::new(3, 4);
    let p = Rat::new(5, 8);
    let eps = Rat::new(5, 16);
    let g1_hi = p + eps;
    let g2_lo = Rat::from_int(2) * p - eps;
    assert_eq!(g1_hi, g2_lo, "reading intervals must touch at 15/16");
    let cmds_g1 = docking_commands(Rat::from_int(1), p);
    let cmds_g2 = docking_commands(Rat::from_int(2), p);
    EqualityWitness {
        u_bound,
        p,
        eps,
        shared_reading: g1_hi,
        u1_g1: cmds_g1[1],
        u1_g2: cmds_g2[1],
    }
}

/// Late-packet linearity check (e): verify for all three basis command vectors
/// that `x_3(g=2) == 2 * x_3(g=1)`, proving no single causal command vector can
/// achieve `x_3 = 1` in both worlds; returns all 561 cells excluded.
#[must_use]
pub fn late_packet_excluded_cells() -> usize {
    let basis = [
        [Rat::one(), Rat::zero(), Rat::zero()],
        [Rat::zero(), Rat::one(), Rat::zero()],
        [Rat::zero(), Rat::zero(), Rat::one()],
    ];
    let g1 = Rat::from_int(1);
    let g2 = Rat::from_int(2);
    let two = Rat::from_int(2);
    for e in basis {
        let (x1, v1) = integrate_cart(g1, e);
        let (x2, v2) = integrate_cart(g2, e);
        assert_eq!(x2, two * x1, "terminal position must scale linearly with g");
        assert_eq!(v2, two * v1, "terminal velocity must scale linearly with g");
    }
    (GRID_U_STEPS as usize) * (GRID_EPS_STEPS as usize)
}

// ===========================================================================
// Checks (f) and (g): Third gain 33/32 and 65,536-row integer corpus
// ===========================================================================

/// Worst absolute terminal position error across gains `{1, 33/32}` given common
/// base position `c = 2*p + u_1` (with `v_3 = 0`): `max(|c - 1|, |(33/32)*c - 1|)`.
#[must_use]
pub fn third_gain_worst_error_for_c(c: Rat) -> Rat {
    let g3 = Rat::new(33, 32);
    let e1 = (c - Rat::one()).abs();
    let e3 = (g3 * c - Rat::one()).abs();
    if e1 >= e3 { e1 } else { e3 }
}

/// Exact three-gain analysis at `U = 3/4, eps = 1/64` with gains `{1, 33/32, 2}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThirdGainSummary {
    pub added_gain: Rat,
    pub optimal_c: Rat,
    pub min_worst_error_m: Rat,
    pub attaining_commands: [Rat; 3],
    pub final_g1: (Rat, Rat),
    pub final_g33_32: (Rat, Rat),
    pub exact_docking_satisfiable: bool,
}

/// Compute and verify the exact three-gain minimax error and attaining command vector.
#[must_use]
pub fn third_gain_summary() -> ThirdGainSummary {
    let added_gain = Rat::new(33, 32);
    let u_bound = Rat::new(3, 4);
    let eps = Rat::new(1, 64);

    // Midpoint reading (65/64)*p lies at distance |p|/64 from both p and (33/32)*p.
    // For every |p| <= 3/4, |p|/64 <= 3/256 < 1/64 = eps, so g=1 and g=33/32 alias.
    let max_half_gap = u_bound / Rat::from_int(64);
    assert!(
        max_half_gap < eps,
        "midpoint half-gap {max_half_gap} must lie strictly inside eps={eps}"
    );

    // Equalizing 1 - c = (33/32)*c - 1 gives (65/32)*c = 2 => c = 64/65, error = 1/65.
    let optimal_c = Rat::new(64, 65);
    let min_worst_error_m = third_gain_worst_error_for_c(optimal_c);
    let attaining_commands = [Rat::new(1, 2), Rat::new(-1, 65), Rat::new(-63, 130)];
    assert!(
        max_abs_command(attaining_commands) <= u_bound,
        "attaining commands must stay within U = 3/4"
    );

    let final_g1 = integrate_cart(Rat::from_int(1), attaining_commands);
    let final_g33_32 = integrate_cart(added_gain, attaining_commands);
    assert_eq!(final_g1, (Rat::new(64, 65), Rat::zero()));
    assert_eq!(final_g33_32, (Rat::new(66, 65), Rat::zero()));

    ThirdGainSummary {
        added_gain,
        optimal_c,
        min_worst_error_m,
        attaining_commands,
        final_g1,
        final_g33_32,
        exact_docking_satisfiable: false,
    }
}

/// Integer corpus row count (`2^16 = 65,536`).
pub const CORPUS_ROWS: usize = 65_536;

/// Check (g): exact integer corpus counts for scale `s` (`s = 1` or `s = 2048`):
/// returns `(nominal_positives, ambiguous_close_gain_rows)`.
#[must_use]
pub fn integer_corpus_counts(scale: i128) -> (usize, usize) {
    let h: i128 = 1i128 << 27;
    let mut positives = 0usize;
    let mut ambiguous = 0usize;
    for n in 0..(CORPUS_ROWS as i128) {
        let u = h + ((n * 65_537) % (h + 1));
        let e = (u + h) / 4 + ((n % 9) - 4) * scale;
        if 4 * e < u + h {
            positives += 1;
        }
        if u <= 64 * e {
            ambiguous += 1;
        }
    }
    (positives, ambiguous)
}

// ===========================================================================
// Step 8: Arithmetic rows of fixture:cart-sill-dock (from constants TOML)
// ===========================================================================

/// Workspace-relative path of the cart-sill-dock fixture constants file.
pub const DEFAULT_CART_CONSTANTS_PATH: &str = "fixtures/pilots/cart_sill_dock_constants.toml";

/// Exact rational constants of `fixture:cart-sill-dock`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CartConstants {
    pub chassis_mass_kg: Rat,
    pub payload_mass_kg: Rat,
    pub rear_wheel_mass_kg: Rat,
    pub design_a_front_wheel_mass_kg: Rat,
    pub design_b_front_wheel_mass_kg: Rat,
    pub driven_wheels: Rat,
    pub motor_kt_nm_per_a: Rat,
    pub current_limit_a: Rat,
    pub sill_height_mm: Rat,
    pub design_a_wheel_radius_mm: Rat,
    pub design_b_wheel_radius_mm: Rat,
}

impl CartConstants {
    /// Load exact rational constants from a simple `key = "value"` TOML file
    /// (standard library only, zero external crates).
    pub fn load_from_path(path: &Path) -> Result<Self, String> {
        let text = fs::read_to_string(path)
            .map_err(|e| format!("failed to read `{}`: {e}", path.display()))?;
        Self::parse_toml_str(&text)
    }

    /// Parse exact rational constants from TOML text.
    pub fn parse_toml_str(text: &str) -> Result<Self, String> {
        let mut kv: BTreeMap<String, String> = BTreeMap::new();
        for (line_idx, raw_line) in text.lines().enumerate() {
            let line = raw_line.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                return Err(format!("line {}: expected key = value", line_idx + 1));
            };
            let key = k.trim().to_owned();
            let val = v.trim();
            let unquoted = val
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .unwrap_or(val)
                .to_owned();
            kv.insert(key, unquoted);
        }
        let req = |k: &str| -> Result<Rat, String> {
            let v = kv
                .get(k)
                .ok_or_else(|| format!("missing constant key `{k}`"))?;
            Rat::parse_str(v)
        };
        Ok(Self {
            chassis_mass_kg: req("chassis_mass_kg")?,
            payload_mass_kg: req("payload_mass_kg")?,
            rear_wheel_mass_kg: req("rear_wheel_mass_kg")?,
            design_a_front_wheel_mass_kg: req("design_a_front_wheel_mass_kg")?,
            design_b_front_wheel_mass_kg: req("design_b_front_wheel_mass_kg")?,
            driven_wheels: req("driven_wheels")?,
            motor_kt_nm_per_a: req("motor_kt_nm_per_a")?,
            current_limit_a: req("current_limit_a")?,
            sill_height_mm: req("sill_height_mm")?,
            design_a_wheel_radius_mm: req("design_a_wheel_radius_mm")?,
            design_b_wheel_radius_mm: req("design_b_wheel_radius_mm")?,
        })
    }
}

/// Exact arithmetic rows of `fixture:cart-sill-dock` (`BD-041` step 8, `N41-24` step 7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CartFixtureRows {
    pub total_mass_a_kg: Rat,
    pub total_mass_b_kg: Rat,
    pub tread_force_cap_a_n: Rat,
    pub tread_force_cap_b_n: Rat,
    pub lip_lever_a_sq_mm2: Rat,
    pub lip_lever_b_sq_mm2: Rat,
    pub lip_lever_a_exact_mm: Option<Rat>,
    pub friction_demand_a_exact: Option<Rat>,
    pub friction_demand_b_sq: Rat,
    pub total_mass_a_str: String,
    pub total_mass_b_str: String,
    pub tread_force_cap_a_str: String,
    pub tread_force_cap_b_str: String,
    pub lip_lever_a_mm_str: String,
    pub lip_lever_b_mm_str: String,
    pub friction_demand_a_str: String,
    pub friction_demand_b_str: String,
}

fn exact_rational_sqrt(r: Rat) -> Option<Rat> {
    if r.num < 0 {
        return None;
    }
    let sn = isqrt_u128(r.num.unsigned_abs());
    let sd = isqrt_u128(r.den.unsigned_abs());
    if sn * sn == r.num.unsigned_abs() && sd * sd == r.den.unsigned_abs() {
        Some(Rat::new(sn as i128, sd as i128))
    } else {
        None
    }
}

/// Recompute the eight exact arithmetic rows of `fixture:cart-sill-dock` from its
/// constants without using any floating-point type.
#[must_use]
pub fn compute_cart_rows(c: &CartConstants) -> CartFixtureRows {
    let two = Rat::from_int(2);
    let thousand = Rat::from_int(1000);

    let total_mass_a_kg = c.chassis_mass_kg
        + c.payload_mass_kg
        + two * c.rear_wheel_mass_kg
        + two * c.design_a_front_wheel_mass_kg;
    let total_mass_b_kg = c.chassis_mass_kg
        + c.payload_mass_kg
        + two * c.rear_wheel_mass_kg
        + two * c.design_b_front_wheel_mass_kg;

    let driven_torque_nm = c.driven_wheels * c.motor_kt_nm_per_a * c.current_limit_a;
    let radius_a_m = c.design_a_wheel_radius_mm / thousand;
    let radius_b_m = c.design_b_wheel_radius_mm / thousand;
    let tread_force_cap_a_n = driven_torque_nm / radius_a_m;
    let tread_force_cap_b_n = driven_torque_nm / radius_b_m;

    let h = c.sill_height_mm;
    let ra = c.design_a_wheel_radius_mm;
    let rb = c.design_b_wheel_radius_mm;
    let lip_lever_a_sq_mm2 = two * ra * h - h * h;
    let lip_lever_b_sq_mm2 = two * rb * h - h * h;

    let lip_lever_a_exact_mm = exact_rational_sqrt(lip_lever_a_sq_mm2);
    let denom_a = ra - h;
    let denom_b = rb - h;
    let friction_demand_a_exact = lip_lever_a_exact_mm.map(|l| l / denom_a);
    let friction_demand_a_sq = lip_lever_a_sq_mm2 / (denom_a * denom_a);
    let friction_demand_b_sq = lip_lever_b_sq_mm2 / (denom_b * denom_b);

    CartFixtureRows {
        total_mass_a_kg,
        total_mass_b_kg,
        tread_force_cap_a_n,
        tread_force_cap_b_n,
        lip_lever_a_sq_mm2,
        lip_lever_b_sq_mm2,
        lip_lever_a_exact_mm,
        friction_demand_a_exact,
        friction_demand_b_sq,
        total_mass_a_str: total_mass_a_kg.format_decimal(3),
        total_mass_b_str: total_mass_b_kg.format_decimal(3),
        tread_force_cap_a_str: tread_force_cap_a_n.format_decimal(0),
        tread_force_cap_b_str: tread_force_cap_b_n.format_decimal(0),
        lip_lever_a_mm_str: format_sqrt_decimal(lip_lever_a_sq_mm2, 3),
        lip_lever_b_mm_str: format_sqrt_decimal(lip_lever_b_sq_mm2, 3),
        friction_demand_a_str: format_sqrt_decimal(friction_demand_a_sq, 4),
        friction_demand_b_str: format_sqrt_decimal(friction_demand_b_sq, 4),
    }
}

/// Locate the repository root from `CARGO_MANIFEST_DIR` (`tools/pilots/docking_exact` -> `../../..`).
#[must_use]
pub fn default_repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .unwrap_or_else(|_| PathBuf::from("."))
}

/// Complete exact-rational report emitted by `docking_exact`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockingReport {
    pub grid: GridSummary,
    pub witness_g1_final: (Rat, Rat),
    pub witness_g2_final: (Rat, Rat),
    pub optimal_probe_grid_ok: bool,
    pub equality: EqualityWitness,
    pub late_packet_excluded: usize,
    pub third_gain: ThirdGainSummary,
    pub corpus_scale_1: (usize, usize),
    pub corpus_scale_2048: (usize, usize),
    pub nonstrict_changed_cells: usize,
    pub cart_rows: CartFixtureRows,
}

/// Execute all checks (a)–(g), the negative control, and step 8's cart fixture rows.
pub fn run_all(constants_path: &Path) -> Result<DockingReport, String> {
    let constants = CartConstants::load_from_path(constants_path)?;
    let grid = classify_grid();
    let witness_g1_final = integrate_cart(
        Rat::from_int(1),
        [Rat::new(1, 4), Rat::new(1, 2), Rat::new(-3, 4)],
    );
    let witness_g2_final = integrate_cart(
        Rat::from_int(2),
        [Rat::new(1, 4), Rat::zero(), Rat::new(-1, 4)],
    );
    let optimal_probe_grid_ok = verify_optimal_probe_across_u_grid();
    let equality = equality_witness();
    let late_packet_excluded = late_packet_excluded_cells();
    let third_gain = third_gain_summary();
    let corpus_scale_1 = integer_corpus_counts(1);
    let corpus_scale_2048 = integer_corpus_counts(2048);
    let nonstrict_changed_cells = nonstrict_control_changed_cells().len();
    let cart_rows = compute_cart_rows(&constants);

    Ok(DockingReport {
        grid,
        witness_g1_final,
        witness_g2_final,
        optimal_probe_grid_ok,
        equality,
        late_packet_excluded,
        third_gain,
        corpus_scale_1,
        corpus_scale_2048,
        nonstrict_changed_cells,
        cart_rows,
    })
}

/// Render [`DockingReport`] as deterministic D0 JSON (byte-identical across
/// debug/release and Linux/macOS).
#[must_use]
pub fn render_json(rep: &DockingReport) -> String {
    let boundary_pairs: Vec<String> = rep
        .grid
        .boundary_cells
        .iter()
        .map(|(i, j)| format!("[{i}, {j}]"))
        .collect();
    format!(
        "{{\n\
         \x20 \"source\": \"rust:docking_exact\",\n\
         \x20 \"cells\": {},\n\
         \x20 \"admitted\": {},\n\
         \x20 \"excluded\": {},\n\
         \x20 \"boundary\": {},\n\
         \x20 \"boundary_cells\": [{}],\n\
         \x20 \"witness_g1_final\": [\"{}\", \"{}\"],\n\
         \x20 \"witness_g2_final\": [\"{}\", \"{}\"],\n\
         \x20 \"optimal_probe_grid_ok\": {},\n\
         \x20 \"equality_reading\": \"{}\",\n\
         \x20 \"equality_u1\": [\"{}\", \"{}\"],\n\
         \x20 \"late_packet_excluded\": {},\n\
         \x20 \"third_gain_added\": \"{}\",\n\
         \x20 \"third_gain_exact_docking_satisfiable\": {},\n\
         \x20 \"third_gain_optimal_c\": \"{}\",\n\
         \x20 \"third_gain_worst_error_m\": \"{}\",\n\
         \x20 \"third_gain_attaining_commands\": [\"{}\", \"{}\", \"{}\"],\n\
         \x20 \"corpus_scale_1\": [{}, {}],\n\
         \x20 \"corpus_scale_2048\": [{}, {}],\n\
         \x20 \"control_cells_changed\": {},\n\
         \x20 \"cart_rows\": {{\n\
         \x20   \"total_mass_a_kg\": \"{}\",\n\
         \x20   \"total_mass_b_kg\": \"{}\",\n\
         \x20   \"tread_force_cap_a_n\": \"{}\",\n\
         \x20   \"tread_force_cap_b_n\": \"{}\",\n\
         \x20   \"lip_lever_a_mm\": \"{}\",\n\
         \x20   \"lip_lever_b_mm\": \"{}\",\n\
         \x20   \"friction_demand_a\": \"{}\",\n\
         \x20   \"friction_demand_b\": \"{}\"\n\
         \x20 }}\n\
         }}\n",
        rep.grid.cells,
        rep.grid.admitted,
        rep.grid.excluded,
        rep.grid.boundary_cells.len(),
        boundary_pairs.join(", "),
        rep.witness_g1_final.0,
        rep.witness_g1_final.1,
        rep.witness_g2_final.0,
        rep.witness_g2_final.1,
        rep.optimal_probe_grid_ok,
        rep.equality.shared_reading,
        rep.equality.u1_g1,
        rep.equality.u1_g2,
        rep.late_packet_excluded,
        rep.third_gain.added_gain,
        rep.third_gain.exact_docking_satisfiable,
        rep.third_gain.optimal_c,
        rep.third_gain.min_worst_error_m,
        rep.third_gain.attaining_commands[0],
        rep.third_gain.attaining_commands[1],
        rep.third_gain.attaining_commands[2],
        rep.corpus_scale_1.0,
        rep.corpus_scale_1.1,
        rep.corpus_scale_2048.0,
        rep.corpus_scale_2048.1,
        rep.nonstrict_changed_cells,
        rep.cart_rows.total_mass_a_str,
        rep.cart_rows.total_mass_b_str,
        rep.cart_rows.tread_force_cap_a_str,
        rep.cart_rows.tread_force_cap_b_str,
        rep.cart_rows.lip_lever_a_mm_str,
        rep.cart_rows.lip_lever_b_mm_str,
        rep.cart_rows.friction_demand_a_str,
        rep.cart_rows.friction_demand_b_str,
    )
}

/// Source lint: assert that no Rust file under `tools/pilots/docking_exact/src/`
/// contains any floating-point primitive type token (`f` + `32` or `f` + `64`).
pub fn check_source_has_no_float_type(src_dir: &Path) -> Result<(), String> {
    let forbidden_a = ["f", "32"].concat();
    let forbidden_b = ["f", "64"].concat();
    let entries = fs::read_dir(src_dir)
        .map_err(|e| format!("failed reading `{}`: {e}", src_dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("dir entry error: {e}"))?;
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("rs") {
            continue;
        }
        let body = fs::read_to_string(&path)
            .map_err(|e| format!("failed reading `{}`: {e}", path.display()))?;
        for (line_no, line) in body.lines().enumerate() {
            for token in line.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) {
                if token == forbidden_a || token == forbidden_b {
                    return Err(format!(
                        "{}:{}: forbidden floating-point type token `{token}`",
                        path.display(),
                        line_no + 1
                    ));
                }
            }
        }
    }
    Ok(())
}

/// Manifest lint (BD-041 + Round-4 note 1): verify `[dependencies]`,
/// `[dev-dependencies]`, and `[build-dependencies]` tables in
/// `tools/pilots/docking_exact/Cargo.toml` are completely empty (the `[features]`
/// table is permitted to declare `conformance` and `non-strict-docking-classifier`).
pub fn check_manifest_has_no_dependencies(manifest_path: &Path) -> Result<(), String> {
    let text = fs::read_to_string(manifest_path)
        .map_err(|e| format!("failed reading `{}`: {e}", manifest_path.display()))?;
    let mut section = String::new();
    for (idx, raw) in text.lines().enumerate() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].trim().to_owned();
            continue;
        }
        let is_dep_section = section == "dependencies"
            || section == "dev-dependencies"
            || section == "build-dependencies"
            || section.ends_with(".dependencies")
            || section.ends_with(".dev-dependencies")
            || section.ends_with(".build-dependencies");
        if is_dep_section {
            return Err(format!(
                "{}:{}: unexpected dependency entry `{line}` in `[{section}]`",
                manifest_path.display(),
                idx + 1
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn default_constants() -> CartConstants {
        let path = default_repo_root().join(DEFAULT_CART_CONSTANTS_PATH);
        CartConstants::load_from_path(&path).expect("load cart_sill_dock_constants.toml")
    }

    #[test]
    fn grid_counts() {
        let g = classify_grid();
        assert_eq!(g.cells, 561);
        assert_eq!(g.admitted, 344);
        assert_eq!(g.excluded, 217);
        assert_eq!(g.boundary_cells.len(), 9);
    }

    #[test]
    fn late_packet_all_excluded() {
        assert_eq!(late_packet_excluded_cells(), 561);
    }

    #[test]
    fn boundary_cells_are_even_k() {
        let g = classify_grid_with_strictness(true);
        let expected: Vec<(u32, u32)> = (0..=8).map(|m| (2 * m, 16 + m)).collect();
        assert_eq!(g.boundary_cells, expected);
        assert_eq!(g.boundary_cells.len(), 9);
        for &(i, j) in &expected {
            assert!(!classify_cell_with_strictness(i, j, true));
            assert!(classify_cell_with_strictness(i, j, false));
        }
    }

    #[test]
    fn rational_type_reduces() {
        let r = Rat::new(2, 4);
        assert_eq!(r.num(), 1);
        assert_eq!(r.den(), 2);
        assert_eq!(r.to_string(), "1/2");
        assert_eq!(Rat::new(-6, -3).to_string(), "2");
        assert_eq!(Rat::new(0, 99).to_string(), "0");
    }

    #[test]
    fn lip_lever_r60_is_36_exact() {
        let rows = compute_cart_rows(&default_constants());
        assert_eq!(rows.lip_lever_a_sq_mm2, Rat::from_int(1296));
        assert_eq!(rows.lip_lever_a_exact_mm, Some(Rat::from_int(36)));
        assert_eq!(rows.lip_lever_a_mm_str, "36.000");
    }

    #[test]
    fn lip_lever_r75_squared_is_1656() {
        let rows = compute_cart_rows(&default_constants());
        assert_eq!(rows.lip_lever_b_sq_mm2, Rat::from_int(1656));
        assert_eq!(rows.lip_lever_b_mm_str, "40.694");
    }

    #[test]
    fn friction_demand_three_quarters_exact() {
        let rows = compute_cart_rows(&default_constants());
        assert_eq!(rows.friction_demand_a_exact, Some(Rat::new(3, 4)));
        assert_eq!(rows.friction_demand_a_str, "0.7500");
    }

    #[test]
    fn manifest_has_no_dependencies() {
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        check_manifest_has_no_dependencies(&manifest)
            .expect("docking_exact Cargo.toml must have empty dependency tables");
    }

    #[test]
    fn source_has_no_float_type() {
        let src_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        check_source_has_no_float_type(&src_dir)
            .expect("docking_exact src must contain zero floating-point types");
    }

    #[test]
    fn witness_g1() {
        let cmds = [Rat::new(1, 4), Rat::new(1, 2), Rat::new(-3, 4)];
        assert!(max_abs_command(cmds) <= Rat::new(3, 4));
        assert_eq!(
            integrate_cart(Rat::from_int(1), cmds),
            (Rat::one(), Rat::zero())
        );
    }

    #[test]
    fn witness_g2() {
        let cmds = [Rat::new(1, 4), Rat::zero(), Rat::new(-1, 4)];
        assert!(max_abs_command(cmds) <= Rat::new(3, 4));
        assert_eq!(
            integrate_cart(Rat::from_int(2), cmds),
            (Rat::one(), Rat::zero())
        );
    }

    #[test]
    fn probe_tradeoff() {
        let u = Rat::new(3, 4);
        let p_fixed = Rat::new(1, 4);
        let p_opt = (u + Rat::new(1, 2)) / Rat::from_int(2);
        assert_eq!(p_opt, Rat::new(5, 8));
        assert_eq!(p_fixed / Rat::from_int(2), Rat::new(1, 8));
        assert_eq!(p_opt / Rat::from_int(2), Rat::new(5, 16));
        assert!(verify_optimal_probe_across_u_grid());
    }

    #[test]
    fn equality_reading() {
        let eq = equality_witness();
        assert_eq!(eq.shared_reading, Rat::new(15, 16));
        assert_eq!(eq.u1_g1, Rat::new(-1, 4));
        assert_eq!(eq.u1_g2, Rat::new(-3, 4));
    }

    #[test]
    fn third_gain_worst_error() {
        let summary = third_gain_summary();
        assert_eq!(summary.optimal_c, Rat::new(64, 65));
        assert_eq!(summary.min_worst_error_m, Rat::new(1, 65));
        let err_at_1 = third_gain_worst_error_for_c(Rat::one());
        let err_at_32_33 = third_gain_worst_error_for_c(Rat::new(32, 33));
        assert_eq!(err_at_1, Rat::new(1, 32));
        assert_eq!(err_at_32_33, Rat::new(1, 33));
        assert!(err_at_1 > summary.min_worst_error_m);
        assert!(err_at_32_33 > summary.min_worst_error_m);
    }

    #[test]
    fn third_gain_attained() {
        let cmds = [Rat::new(1, 2), Rat::new(-1, 65), Rat::new(-63, 130)];
        assert_eq!(
            integrate_cart(Rat::from_int(1), cmds),
            (Rat::new(64, 65), Rat::zero())
        );
        assert_eq!(
            integrate_cart(Rat::new(33, 32), cmds),
            (Rat::new(66, 65), Rat::zero())
        );
    }

    #[test]
    fn corpus_counts() {
        assert_eq!(integer_corpus_counts(1), (34_590, 65_536));
        assert_eq!(integer_corpus_counts(2048), (34_590, 65_536));
    }

    #[test]
    fn nc_nonstrict_changes_nine() {
        let strict = classify_grid_with_strictness(true);
        let nonstrict = classify_grid_with_strictness(false);
        let changed = nonstrict_control_changed_cells();
        assert_eq!(strict.admitted, 344);
        assert_eq!(nonstrict.admitted, 353);
        assert_eq!(changed.len(), 9);
        assert_eq!(changed, strict.boundary_cells);
        assert_ne!(
            nonstrict.admitted, 344,
            "planted <= comparator must violate strict admitted count 344"
        );
    }

    #[test]
    fn cart_rows() {
        let rows = compute_cart_rows(&default_constants());
        assert_eq!(rows.total_mass_a_str, "8.000");
        assert_eq!(rows.total_mass_b_str, "8.225");
        assert_eq!(rows.tread_force_cap_a_str, "40");
        assert_eq!(rows.tread_force_cap_b_str, "32");
        assert_eq!(rows.lip_lever_a_mm_str, "36.000");
        assert_eq!(rows.lip_lever_b_mm_str, "40.694");
        assert_eq!(rows.friction_demand_a_str, "0.7500");
        assert_eq!(rows.friction_demand_b_str, "0.6459");
    }

    #[test]
    fn metamorphic_power_of_two_scaling() {
        // Scaling target distance, U, and eps by any power of two preserves every cell label
        // and terminal docking ratio exactly.
        let scale = Rat::from_int(8);
        for i in 0..GRID_U_STEPS {
            let u = grid_u(i);
            let p_scaled = (u * scale + Rat::new(1, 2) * scale) / Rat::from_int(2);
            for g in [Rat::from_int(1), Rat::from_int(2)] {
                let u1 = scale / g - Rat::from_int(2) * p_scaled;
                let u2 = p_scaled - scale / g;
                let (x3, v3) = integrate_cart(g, [p_scaled, u1, u2]);
                assert_eq!((x3, v3), (scale, Rat::zero()));
                assert!(max_abs_command([p_scaled, u1, u2]) <= u * scale);
            }
            for j in 0..GRID_EPS_STEPS {
                let eps = grid_eps(j);
                let orig = classify_cell_with_strictness(i, j, true);
                let scaled_ok =
                    (eps * scale) < ((u * scale + Rat::new(1, 2) * scale) / Rat::from_int(4));
                assert_eq!(orig, scaled_ok);
            }
        }
    }
}
