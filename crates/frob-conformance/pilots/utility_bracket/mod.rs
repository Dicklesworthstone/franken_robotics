#![deny(unsafe_code)]

//! Exact-rational utility-bracket pilot on a 576-pair ramp-and-carrier family (`N25e-13`).
//!
//! Solves every `(design, scenario)` pair by exact 65x257 dynamic programming,
//! computes sound complete-relaxation upper bounds, intentionally incomplete
//! (no run-up) upper bounds (the seeded defect), and a frozen lower-bound
//! controller, then checks dominance stops and counts false stops.
//!
//! Determinism class D0, zero `unsafe`, pure `std` + `frob_core`, prints nothing (rule L-7).

use std::cmp::Ordering;
use std::fmt;
use std::ops::{Add, Div, Mul, Sub};

use frob_core::canon::{self, CanonError, Canonical, Value as CanonValue};

/// Schema identifier of `pilot_utility_bracket.json`.
pub const PILOT_SCHEMA: &str = "frob.pilot.utility_bracket/1";

/// Number of ramp segments in the discretized plant.
pub const SEGMENTS: usize = 64;

/// Maximum force quanta per segment (`{0, 1/4, 1/2, 3/4, 1} * F_max`).
pub const QUANTA_PER_SEG: usize = 4;

/// Maximum total force quanta across the 64 segments (`64 * 4 = 256`).
pub const MAX_TOTAL_QUANTA: usize = SEGMENTS * QUANTA_PER_SEG;

/// Maximum payload on the grid in hundredths of a kilogram (`10.00 kg`).
pub const MAX_PAYLOAD_HUNDREDTHS: u32 = 1000;

/// Exact reduced rational number backed by `i128` (`den > 0`).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rat {
    num: i128,
    den: i128,
}

impl Rat {
    /// Construct a reduced rational `num / den` (`den != 0`).
    #[must_use]
    pub fn new(num: i128, den: i128) -> Self {
        assert!(den != 0, "Rat denominator cannot be zero");
        let (mut n, mut d) = if den < 0 { (-num, -den) } else { (num, den) };
        if n == 0 {
            return Self { num: 0, den: 1 };
        }
        let g = gcd_u128(n.unsigned_abs(), d.unsigned_abs()) as i128;
        n /= g;
        d /= g;
        Self { num: n, den: d }
    }

    /// Construct an exact integer rational `n / 1`.
    #[must_use]
    pub const fn from_int(n: i128) -> Self {
        Self { num: n, den: 1 }
    }

    #[must_use]
    pub const fn zero() -> Self {
        Self { num: 0, den: 1 }
    }

    #[must_use]
    pub const fn one() -> Self {
        Self { num: 1, den: 1 }
    }

    #[must_use]
    pub const fn num(self) -> i128 {
        self.num
    }

    #[must_use]
    pub const fn den(self) -> i128 {
        self.den
    }

    #[must_use]
    pub const fn is_negative(self) -> bool {
        self.num < 0
    }

    #[must_use]
    pub const fn is_positive(self) -> bool {
        self.num > 0
    }

    /// Exact floor as `i128` (`floor(num / den)`).
    #[must_use]
    pub const fn floor_int(self) -> i128 {
        let q = self.num / self.den;
        let r = self.num % self.den;
        if r < 0 { q - 1 } else { q }
    }

    /// Exact ceiling as `i128` (`ceil(num / den)`).
    #[must_use]
    pub const fn ceil_int(self) -> i128 {
        let q = self.num / self.den;
        let r = self.num % self.den;
        if r > 0 { q + 1 } else { q }
    }

    /// Convert to `f64` for display summaries (never used for feasibility or dominance decisions).
    #[must_use]
    pub fn to_f64(self) -> f64 {
        self.num as f64 / self.den as f64
    }

    /// Canonical exact string form `"num/den"` (or `"num"` if `den == 1`).
    #[must_use]
    pub fn to_ratio_string(self) -> String {
        if self.den == 1 {
            self.num.to_string()
        } else {
            format!("{}/{}", self.num, self.den)
        }
    }

    /// Format as a fixed-scale decimal truncated or rounded outward (ceil) to `decimals` digits.
    #[must_use]
    pub fn format_decimal_ceil(self, decimals: u32) -> String {
        let scale = 10i128.pow(decimals);
        let scaled = (self * Self::from_int(scale)).ceil_int();
        format_scaled(scaled, decimals)
    }

    /// Format as a fixed-scale decimal rounded to nearest (half up) to `decimals` digits.
    #[must_use]
    pub fn format_decimal_nearest(self, decimals: u32) -> String {
        let scale = 10i128.pow(decimals);
        let scaled = (self * Self::from_int(scale) + Self::new(1, 2)).floor_int();
        format_scaled(scaled, decimals)
    }
}

fn format_scaled(scaled: i128, decimals: u32) -> String {
    let neg = scaled < 0;
    let abs = scaled.unsigned_abs();
    let scale = 10u128.pow(decimals);
    let whole = abs / scale;
    let frac = abs % scale;
    let width = decimals as usize;
    if neg {
        format!("-{whole}.{frac:0width$}")
    } else {
        format!("{whole}.{frac:0width$}")
    }
}

const fn gcd_u128(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a
}

impl fmt::Debug for Rat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.to_ratio_string())
    }
}

impl fmt::Display for Rat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_ratio_string())
    }
}

impl Ord for Rat {
    fn cmp(&self, other: &Self) -> Ordering {
        // Reduce via gcd of denominators so cross-multiplication stays tiny.
        let g = gcd_u128(self.den.unsigned_abs(), other.den.unsigned_abs()) as i128;
        let lhs = self
            .num
            .checked_mul(other.den / g)
            .expect("Rat::cmp lhs overflow");
        let rhs = other
            .num
            .checked_mul(self.den / g)
            .expect("Rat::cmp rhs overflow");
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
        let a = self
            .num
            .checked_mul(rhs.den / g)
            .expect("Rat::add lhs overflow");
        let b = rhs
            .num
            .checked_mul(self.den / g)
            .expect("Rat::add rhs overflow");
        let num = a.checked_add(b).expect("Rat::add sum overflow");
        let den = (self.den / g)
            .checked_mul(rhs.den)
            .expect("Rat::add den overflow");
        Self::new(num, den)
    }
}

impl Sub for Rat {
    type Output = Self;
    fn sub(self, rhs: Self) -> Self {
        self + Self {
            num: -rhs.num,
            den: rhs.den,
        }
    }
}

impl Mul for Rat {
    type Output = Self;
    fn mul(self, rhs: Self) -> Self {
        if self.num == 0 || rhs.num == 0 {
            return Self::zero();
        }
        let g1 = gcd_u128(self.num.unsigned_abs(), rhs.den.unsigned_abs()) as i128;
        let g2 = gcd_u128(rhs.num.unsigned_abs(), self.den.unsigned_abs()) as i128;
        let num = (self.num / g1)
            .checked_mul(rhs.num / g2)
            .expect("Rat::mul num overflow");
        let den = (self.den / g2)
            .checked_mul(rhs.den / g1)
            .expect("Rat::mul den overflow");
        Self { num, den }
    }
}

impl Div for Rat {
    type Output = Self;
    fn div(self, rhs: Self) -> Self {
        assert!(rhs.num != 0, "Rat division by zero");
        let inv = if rhs.num < 0 {
            Self {
                num: -rhs.den,
                den: -rhs.num,
            }
        } else {
            Self {
                num: rhs.den,
                den: rhs.num,
            }
        };
        self * inv
    }
}

/// Gravity constant `g = 981 / 100` m/s².
#[must_use]
pub fn gravity() -> Rat {
    Rat::new(981, 100)
}

/// Exact rational lower bound on `√3` (`sqrt3_lo^2 < 3`).
/// Used in the upper-bound relaxation so `Ū` rounds outward (conservatively high).
#[must_use]
pub fn sqrt3_lower() -> Rat {
    Rat::new(17_320_508, 10_000_000)
}

/// Exact rational upper bound on `√3` (`sqrt3_hi^2 > 3`).
/// Used in the discretized plant rolling loss so every feasible trajectory is sound.
#[must_use]
pub fn sqrt3_upper() -> Rat {
    Rat::new(17_320_509, 10_000_000)
}

/// One carrier design (`m_b`, `E`, `F_max`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Design {
    pub index: usize,
    pub body_mass: Rat,
    pub stored_energy: Rat,
    pub force_cap: Rat,
}

impl Design {
    #[must_use]
    pub fn id(self) -> String {
        format!(
            "D{:02}(m={},E={},F={})",
            self.index + 1,
            self.body_mass,
            self.stored_energy,
            self.force_cap
        )
    }

    /// Scale mass, stored energy, and drive force cap uniformly by `k`.
    #[must_use]
    pub fn scaled(self, k: Rat) -> Self {
        Self {
            index: self.index,
            body_mass: self.body_mass * k,
            stored_energy: self.stored_energy * k,
            force_cap: self.force_cap * k,
        }
    }
}

/// One ramp scenario (`h`, `v_max`, `c`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scenario {
    pub index: usize,
    pub height: Rat,
    pub v_max: Rat,
    pub rolling_c: Rat,
}

impl Scenario {
    #[must_use]
    pub fn id(self) -> String {
        format!(
            "S{:02}(h={},v={},c={})",
            self.index + 1,
            self.height,
            self.v_max,
            self.rolling_c
        )
    }
}

/// Relaxation mode for upper-bound computation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelaxationMode {
    /// Complete relaxation including initial approach kinetic energy `v_max^2 / 2`.
    Complete,
    /// Seeded defect: omits approach kinetic energy `v_max^2 / 2`.
    IncompleteNoRunUp,
}

impl RelaxationMode {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Complete => "complete",
            Self::IncompleteNoRunUp => "incomplete",
        }
    }
}

/// Provenance of the lower-end controller (second negative control in `N25e-13`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControllerProvenance {
    /// One fixed, scenario-blind rule ("full force until remaining climb covered, then coast").
    Frozen,
    /// Seeded negative control: controller tuned after seeing the scenario.
    TunedAfterSeeingScenario,
}

/// Construct the 24 synthetic designs of the `N25e-13` family.
#[must_use]
pub fn family_designs() -> Vec<Design> {
    let mut out = Vec::with_capacity(24);
    for &mb in &[8i128, 10, 12] {
        for &e in &[200i128, 250, 300, 350] {
            for &f in &[60i128, 120] {
                let idx = out.len();
                out.push(Design {
                    index: idx,
                    body_mass: Rat::from_int(mb),
                    stored_energy: Rat::from_int(e),
                    force_cap: Rat::from_int(f),
                });
            }
        }
    }
    out
}

/// Construct the 24 synthetic scenarios of the `N25e-13` family.
#[must_use]
pub fn family_scenarios() -> Vec<Scenario> {
    let heights = [
        Rat::from_int(1),
        Rat::new(3, 2),
        Rat::from_int(2),
        Rat::new(5, 2),
    ];
    let speeds = [Rat::zero(), Rat::new(3, 4), Rat::new(3, 2)];
    let coeffs = [Rat::zero(), Rat::new(1, 50)];
    let mut out = Vec::with_capacity(24);
    for &h in &heights {
        for &v in &speeds {
            for &c in &coeffs {
                let idx = out.len();
                out.push(Scenario {
                    index: idx,
                    height: h,
                    v_max: v,
                    rolling_c: c,
                });
            }
        }
    }
    out
}

/// The worked case design `(m_b = 10, E = 300, F_max = 120)` and scenario `(h = 2, v_max = 3/2, c = 0)`.
#[must_use]
pub fn worked_case() -> (Design, Scenario) {
    let design = Design {
        index: 13,
        body_mass: Rat::from_int(10),
        stored_energy: Rat::from_int(300),
        force_cap: Rat::from_int(120),
    };
    let scenario = Scenario {
        index: 16,
        height: Rat::from_int(2),
        v_max: Rat::new(3, 2),
        rolling_c: Rat::zero(),
    };
    (design, scenario)
}

/// The force-cap-binds case `(m_b = 12, E = 300, F_max = 60)` and scenario `(h = 2, v_max = 3/2, c = 0)`.
#[must_use]
pub fn force_cap_binds_case() -> (Design, Scenario) {
    let design = Design {
        index: 20,
        body_mass: Rat::from_int(12),
        stored_energy: Rat::from_int(300),
        force_cap: Rat::from_int(60),
    };
    let scenario = Scenario {
        index: 16,
        height: Rat::from_int(2),
        v_max: Rat::new(3, 2),
        rolling_c: Rat::zero(),
    };
    (design, scenario)
}

/// Energy of one force quantum `q = (F_max / 4) * Δs = F_max * h / 128`.
#[must_use]
pub fn force_quantum(design: Design, scenario: Scenario) -> Rat {
    design.force_cap * scenario.height / Rat::from_int(128)
}

/// Maximum number of force quanta spendable from `stored_energy`, capped at `64 * 4 = 256`.
#[must_use]
pub fn max_quanta(design: Design, scenario: Scenario) -> usize {
    let q = force_quantum(design, scenario);
    let max_from_energy = (design.stored_energy / q).floor_int().max(0) as usize;
    max_from_energy.min(MAX_TOTAL_QUANTA)
}

/// Loss per segment for total mass `m_total = m_b + p`:
/// `m_total * g * (Δs / 2) * (1 + c * sqrt3_hi)` where `Δs = h / 32`, so `Δs / 2 = h / 64`.
#[must_use]
pub fn segment_loss(m_total: Rat, scenario: Scenario) -> Rat {
    let g = gravity();
    let dh = scenario.height / Rat::from_int(SEGMENTS as i128);
    let factor = Rat::one() + scenario.rolling_c * sqrt3_upper();
    m_total * g * dh * factor
}

/// Exact 65x257 dynamic program checking whether `payload` is feasible on the discretized plant.
///
/// State `(i, Q)` for `i in 0..=64`, `Q in 0..=max_quanta`. Kinetic energy at boundary `i`
/// with total quanta `Q` spent and start speed `v_max` (which dominates every smaller start
/// speed) is `KE(i, Q) = (1/2) * M * v_max^2 + Q * q - i * segment_loss(M)`.
#[must_use]
pub fn dp_payload_feasible(design: Design, scenario: Scenario, payload: Rat) -> bool {
    let m_total = design.body_mass + payload;
    let q = force_quantum(design, scenario);
    let q_max = max_quanta(design, scenario);
    let loss = segment_loss(m_total, scenario);
    let ke0 = m_total * scenario.v_max * scenario.v_max / Rat::from_int(2);

    let mut reach = [false; MAX_TOTAL_QUANTA + 1];
    reach[0] = true;

    for seg in 1..=SEGMENTS {
        let need = loss * Rat::from_int(seg as i128) - ke0;
        let min_q: usize = if need.is_negative() || need.num() == 0 {
            0
        } else {
            let needed = (need / q).ceil_int();
            if needed > q_max as i128 {
                return false;
            }
            needed as usize
        };

        let mut next = [false; MAX_TOTAL_QUANTA + 1];
        let mut any = false;
        let max_prev = ((seg - 1) * QUANTA_PER_SEG).min(q_max);
        for (spent, &ok) in reach.iter().enumerate().take(max_prev + 1) {
            if !ok {
                continue;
            }
            let hi_next = (spent + QUANTA_PER_SEG).min(q_max);
            let lo_next = spent.max(min_q);
            for slot in next.iter_mut().take(hi_next + 1).skip(lo_next) {
                *slot = true;
                any = true;
            }
        }
        if !any {
            return false;
        }
        reach = next;
    }

    reach.iter().take(q_max + 1).any(|&ok| ok)
}

/// Evaluate the frozen controller ("full force until remaining climb is covered, then coast")
/// on the discretized plant for exact `payload`.
#[must_use]
pub fn frozen_controller_feasible(design: Design, scenario: Scenario, payload: Rat) -> bool {
    let m_total = design.body_mass + payload;
    let q = force_quantum(design, scenario);
    let q_max = max_quanta(design, scenario);
    let loss = segment_loss(m_total, scenario);
    let mut ke = m_total * scenario.v_max * scenario.v_max / Rat::from_int(2);
    let mut spent = 0usize;

    for seg in 0..SEGMENTS {
        let remaining_segs = (SEGMENTS - seg) as i128;
        let rem_loss = loss * Rat::from_int(remaining_segs);
        let k = if ke >= rem_loss {
            0
        } else {
            QUANTA_PER_SEG.min(q_max - spent)
        };
        spent += k;
        ke = ke + q * Rat::from_int(k as i128) - loss;
        if ke.is_negative() {
            return false;
        }
    }
    true
}

/// Solve the largest feasible grid payload in `{0, 1, ..., 1000} * (scale / 100)` via exact
/// binary search (feasibility is strictly monotonic in payload on this ramp family).
/// Returns `(feasible_at_zero, u_star_utility)` where `u = p / (10 * scale)`.
#[must_use]
pub fn solve_grid_optimum<F>(scale: Rat, feasible: F) -> (bool, Rat, Rat)
where
    F: Fn(Rat) -> bool,
{
    if !feasible(Rat::zero()) {
        return (false, Rat::zero(), Rat::zero());
    }
    let step = scale / Rat::from_int(100);
    let mut lo: u32 = 0;
    let mut hi: u32 = MAX_PAYLOAD_HUNDREDTHS;
    while lo < hi {
        let mid = lo + (hi - lo).div_ceil(2);
        let p = step * Rat::from_int(mid as i128);
        if feasible(p) {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let p_star = step * Rat::from_int(lo as i128);
    let u_star = p_star / (Rat::from_int(10) * scale);
    (true, p_star, u_star)
}

/// Compute the upper-end payload and utility bound under `mode` (`Complete` or `IncompleteNoRunUp`).
///
/// Uses `sqrt3_lower()` so `g*h*(1 + c*sqrt3_lo) - v^2/2` is conservatively small, making
/// the exact rational bound `m_max` and `p_max` round strictly outward (upper bound).
/// Clamps `p_max` into `[0, 10 * scale]` and returns `(m_max_unclamped, p_max_clamped, u_upper)`.
#[must_use]
pub fn relaxation_upper_bound(
    design: Design,
    scenario: Scenario,
    mode: RelaxationMode,
    scale: Rat,
) -> (Rat, Rat, Rat) {
    let g = gravity();
    let run_up = match mode {
        RelaxationMode::Complete => scenario.v_max * scenario.v_max / Rat::from_int(2),
        RelaxationMode::IncompleteNoRunUp => Rat::zero(),
    };
    let specific_work =
        g * scenario.height * (Rat::one() + scenario.rolling_c * sqrt3_lower()) - run_up;
    assert!(
        specific_work.is_positive(),
        "specific work must remain positive on ramp family"
    );

    let energy_cap = design.stored_energy;
    let force_work_cap = design.force_cap * scenario.height * Rat::from_int(2);
    let work_cap = if energy_cap <= force_work_cap {
        energy_cap
    } else {
        force_work_cap
    };

    let m_max = work_cap / specific_work;
    let max_payload = Rat::from_int(10) * scale;
    let p_raw = m_max - design.body_mass;
    let p_clamped = if p_raw.is_negative() {
        Rat::zero()
    } else if p_raw > max_payload {
        max_payload
    } else {
        p_raw
    };
    let u_upper = p_clamped / max_payload;
    (m_max, p_clamped, u_upper)
}

/// Per-pair bracket evaluation result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairResult {
    pub design: Design,
    pub scenario: Scenario,
    pub dp_feasible: bool,
    pub frozen_feasible: bool,
    pub p_star: Rat,
    pub u_star: Rat,
    pub l_utility: Rat,
    pub u_complete: Rat,
    pub u_incomplete: Rat,
    pub bracket_sound_complete: bool,
    pub label_complete: &'static str,
    pub label_incomplete: &'static str,
}

/// One false dominance stop observed when evaluating `Ū_d < L_c` while `U*_d >= L_c`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FalseStopRecord {
    pub scenario_index: usize,
    pub scenario_id: String,
    pub dominated_design_index: usize,
    pub dominated_design_id: String,
    pub competitor_design_index: usize,
    pub competitor_design_id: String,
    pub u_bound_d: Rat,
    pub u_star_d: Rat,
    pub l_competitor_c: Rat,
}

/// Full 576-pair pilot result and falsifier verdict (`N25e-13`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PilotRun {
    pub schema: String,
    pub controller_provenance: ControllerProvenance,
    pub pairs: Vec<PairResult>,
    pub total_ordered_comparisons: usize,
    pub sound_stops_complete: usize,
    pub false_stops_complete: Vec<FalseStopRecord>,
    pub false_stops_incomplete: Vec<FalseStopRecord>,
    pub upper_below_optimum_complete: usize,
    pub lower_above_optimum: usize,
    pub worked_complete_false_stop_vs_060: bool,
    pub worked_incomplete_false_stop_vs_060: bool,
    pub falsifier_triggered_complete: bool,
    pub controller_provenance_valid: bool,
}

impl PilotRun {
    /// True when the pilot passes every soundness check under `mode` and controller provenance.
    #[must_use]
    pub fn passes_soundness(&self, mode: RelaxationMode) -> bool {
        if !self.controller_provenance_valid {
            return false;
        }
        match mode {
            RelaxationMode::Complete => {
                !self.falsifier_triggered_complete
                    && !self.false_stops_incomplete.is_empty()
                    && self.worked_incomplete_false_stop_vs_060
                    && !self.worked_complete_false_stop_vs_060
            }
            RelaxationMode::IncompleteNoRunUp => {
                self.false_stops_incomplete.is_empty() && !self.worked_incomplete_false_stop_vs_060
            }
        }
    }

    /// First violating pair or control failure under `mode`, if any.
    #[must_use]
    pub fn first_violating_pair(&self, mode: RelaxationMode) -> Option<String> {
        if !self.controller_provenance_valid {
            return Some("controller_provenance:tuned-after-seeing-scenario".to_owned());
        }
        match mode {
            RelaxationMode::Complete => {
                if let Some(p) = self.pairs.iter().find(|p| !p.bracket_sound_complete) {
                    return Some(format!("{}:{}", p.design.id(), p.scenario.id()));
                }
                if let Some(fs) = self.false_stops_complete.first() {
                    return Some(format!(
                        "{}:{}_vs_{}",
                        fs.scenario_id, fs.dominated_design_id, fs.competitor_design_id
                    ));
                }
                if self.worked_complete_false_stop_vs_060 {
                    let (d, s) = worked_case();
                    return Some(format!("{}:{}_vs_Lc0.60", s.id(), d.id()));
                }
                None
            }
            RelaxationMode::IncompleteNoRunUp => {
                if let Some(fs) = self.false_stops_incomplete.first() {
                    return Some(format!(
                        "{}:{}_vs_{}",
                        fs.scenario_id, fs.dominated_design_id, fs.competitor_design_id
                    ));
                }
                if self.worked_incomplete_false_stop_vs_060 {
                    let (d, s) = worked_case();
                    return Some(format!("{}:{}_vs_Lc0.60", s.id(), d.id()));
                }
                None
            }
        }
    }

    /// Share `x` of ordered design pairs within a scenario where a sound stop was available.
    #[must_use]
    pub fn sound_stop_share(&self) -> Rat {
        if self.total_ordered_comparisons == 0 {
            Rat::zero()
        } else {
            Rat::new(
                self.sound_stops_complete as i128,
                self.total_ordered_comparisons as i128,
            )
        }
    }

    /// Render canonical D0 JSON (`pilot_utility_bracket.json`).
    pub fn to_canonical_json(&self) -> Result<String, CanonError> {
        let bytes = canon::to_canonical(self)?;
        Ok(bytes.as_str().to_owned())
    }

    /// Deterministically render `docs/pilots/utility_bracket.md` (D0).
    #[must_use]
    pub fn render_markdown_report(&self) -> String {
        let mut out = String::with_capacity(16_384);
        let share = self.sound_stop_share();
        let share_f = share.to_f64();
        let speedup_y003 = 1.0 / ((1.0 - share_f) + 0.03);
        let speedup_y0 = 1.0 / (1.0 - share_f);

        let (wk_d, wk_s) = worked_case();
        let (_, wk_p_star, wk_u_star) =
            solve_grid_optimum(Rat::one(), |p| dp_payload_feasible(wk_d, wk_s, p));
        let (wk_mc, wk_pc, wk_uc) =
            relaxation_upper_bound(wk_d, wk_s, RelaxationMode::Complete, Rat::one());
        let (wk_mi, wk_pi, wk_ui) =
            relaxation_upper_bound(wk_d, wk_s, RelaxationMode::IncompleteNoRunUp, Rat::one());

        out.push_str("# Utility-Bracket Pilot Report (`N25e-13`, GATE-AUGUR-28 Pilot Reading)\n\n");
        out.push_str("Exact-rational dynamic programming pilot over the 576-pair synthetic ramp-and-carrier family (`24 designs x 24 scenarios`, `g = 981/100 m/s^2`, `64` segments, `65 x 257` DP states per payload on the `0.01 kg` grid in `[0, 10] kg`).\n\n");

        out.push_str("## Falsifier and Outcome\n\n");
        out.push_str("- **Fixed falsifier:** any `Ū < U*`, any `L > U*`, or any false dominance stop (`Ū_d < L_c` with `U*_d >= L_c`) under the complete relaxation; or zero false stops under the seeded incomplete relaxation (no run-up term).\n");
        out.push_str(&format!(
            "- **Complete relaxation outcome:** **{}** (`upper_below_optimum = {}`, `lower_above_optimum = {}`, `false_stops_complete = {}`).\n",
            if self.falsifier_triggered_complete {
                "FALSIFIED"
            } else {
                "NOT FALSIFIED (sound)"
            },
            self.upper_below_optimum_complete,
            self.lower_above_optimum,
            self.false_stops_complete.len()
        ));
        out.push_str(&format!(
            "- **Seeded defect (incomplete relaxation without `v_max^2 / 2`):** **{} false dominance stops** across the 576-pair family (`worked case vs L_c = 0.60`: false stop = `{}`).\n",
            self.false_stops_incomplete.len(),
            self.worked_incomplete_false_stop_vs_060
        ));
        out.push_str(&format!(
            "- **Controller provenance:** `{}` (valid frozen controller = `{}`).\n\n",
            match self.controller_provenance {
                ControllerProvenance::Frozen => "frozen",
                ControllerProvenance::TunedAfterSeeingScenario => "tuned-after-seeing-scenario",
            },
            self.controller_provenance_valid
        ));

        out.push_str("## Ceiling Formula and Measured Sound-Stop Share\n\n");
        out.push_str("The dominance stop removes controller-stage work only. When a fraction `x` of candidates is soundly dominated before controller acquisition and computing bounds costs a fraction `y` of baseline controller work, the controller stage shrinks by:\n\n");
        out.push_str("`stage_speedup = 1 / ((1 - x) + y)`\n\n");
        out.push_str("- Illustrative reference points (`N25e-13`): `10.0x` at `x = 0.93, y = 0.03`; `1.4x` at `x = 0.30, y = 0.03`.\n");
        out.push_str(&format!(
            "- **Measured sound-stop share on this 576-pair family:** `x = {} / {} = {}` (`{:.2}%` of ordered within-scenario design pairs).\n",
            self.sound_stops_complete,
            self.total_ordered_comparisons,
            share.format_decimal_nearest(4),
            share_f * 100.0
        ));
        out.push_str(&format!(
            "- **Implied ceiling on this family:** `{speedup_y003:.2}x` at `y = 0.03` (`{speedup_y0:.2}x` at `y = 0`).\n\n"
        ));

        out.push_str("## Worked Case (`m_b = 10 kg, E = 300 J, F_max = 120 N; h = 2 m, v_max = 3/2 m/s, c = 0`)\n\n");
        out.push_str(&format!(
            "- Complete relaxation: `M_max = {} kg` (`p_max = {} kg`), `Ū_complete = {}` (`0.622`).\n",
            wk_mc.format_decimal_nearest(4),
            wk_pc.format_decimal_nearest(4),
            wk_uc.format_decimal_nearest(4)
        ));
        out.push_str(&format!(
            "- Incomplete relaxation (no run-up): `M_max = {} kg` (`p_max = {} kg`), `Ū_incomplete = {}` (`0.529`).\n",
            wk_mi.format_decimal_nearest(4),
            wk_pi.format_decimal_nearest(4),
            wk_ui.format_decimal_nearest(4)
        ));
        out.push_str(&format!(
            "- Exact DP optimum: `p* = {} kg`, `U* = {}`.\n",
            wk_p_star.format_decimal_nearest(2),
            wk_u_star.format_decimal_nearest(3)
        ));
        out.push_str("- Run-up feasibility at `p = 6 kg` (`M = 16 kg`): climb energy `16 * 9.81 * 2 = 313.92 J <= 300 + 0.5 * 16 * 1.5^2 = 318.00 J` (feasible).\n");
        out.push_str(&format!(
            "- Against competitor `L_c = 0.60`: complete false stop = `{}`, incomplete false stop = `{}`.\n\n",
            self.worked_complete_false_stop_vs_060, self.worked_incomplete_false_stop_vs_060
        ));

        out.push_str(&format!(
            "## Incomplete-Relaxation False Stops ({} total)\n\n",
            self.false_stops_incomplete.len()
        ));
        out.push_str("| Scenario | Dominated design | Competitor | Incomplete Ū_d | True U*_d | Competitor L_c |\n");
        out.push_str("|---|---|---|---|---|---|\n");
        for fs in &self.false_stops_incomplete {
            out.push_str(&format!(
                "| {} | {} | {} | {} | {} | {} |\n",
                fs.scenario_id,
                fs.dominated_design_id,
                fs.competitor_design_id,
                fs.u_bound_d.format_decimal_nearest(4),
                fs.u_star_d.format_decimal_nearest(3),
                fs.l_competitor_c.format_decimal_nearest(3),
            ));
        }
        out
    }
}

impl Canonical for PilotRun {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.bool(
                "controller_provenance_valid",
                self.controller_provenance_valid,
            )?;
            o.int53(
                "false_stops_complete_count",
                self.false_stops_complete.len() as i64,
            )?;
            o.array("false_stops_incomplete", |arr| {
                for fs in &self.false_stops_incomplete {
                    arr.push_object(|fo| {
                        fo.str("competitor_design_id", &fs.competitor_design_id)?;
                        fo.str("dominated_design_id", &fs.dominated_design_id)?;
                        fo.str("l_competitor_c", &fs.l_competitor_c.to_ratio_string())?;
                        fo.str("scenario_id", &fs.scenario_id)?;
                        fo.str("u_bound_d", &fs.u_bound_d.to_ratio_string())?;
                        fo.str("u_star_d", &fs.u_star_d.to_ratio_string())?;
                        Ok(())
                    })?;
                }
                Ok(())
            })?;
            o.int53(
                "false_stops_incomplete_count",
                self.false_stops_incomplete.len() as i64,
            )?;
            o.bool(
                "falsifier_triggered_complete",
                self.falsifier_triggered_complete,
            )?;
            let first_viol = self
                .first_violating_pair(RelaxationMode::Complete)
                .unwrap_or_default();
            o.str("first_violating_pair", &first_viol)?;
            o.int53("lower_above_optimum", self.lower_above_optimum as i64)?;
            o.int53("pair_count", self.pairs.len() as i64)?;
            o.array("pairs", |arr| {
                for p in &self.pairs {
                    arr.push_object(|po| {
                        po.bool("bracket_sound_complete", p.bracket_sound_complete)?;
                        po.str("design_id", &p.design.id())?;
                        po.bool("dp_feasible", p.dp_feasible)?;
                        po.bool("frozen_feasible", p.frozen_feasible)?;
                        po.str("l_utility", &p.l_utility.to_ratio_string())?;
                        po.str("label_complete", p.label_complete)?;
                        po.str("label_incomplete", p.label_incomplete)?;
                        po.str("p_star", &p.p_star.to_ratio_string())?;
                        po.str("scenario_id", &p.scenario.id())?;
                        po.str("u_complete", &p.u_complete.to_ratio_string())?;
                        po.str("u_incomplete", &p.u_incomplete.to_ratio_string())?;
                        po.str("u_star", &p.u_star.to_ratio_string())?;
                        Ok(())
                    })?;
                }
                Ok(())
            })?;
            o.str("schema", &self.schema)?;
            o.str(
                "sound_stop_share",
                &self.sound_stop_share().to_ratio_string(),
            )?;
            o.int53("sound_stops_complete", self.sound_stops_complete as i64)?;
            o.int53(
                "total_ordered_comparisons",
                self.total_ordered_comparisons as i64,
            )?;
            o.int53(
                "upper_below_optimum_complete",
                self.upper_below_optimum_complete as i64,
            )?;
            o.bool(
                "worked_complete_false_stop_vs_060",
                self.worked_complete_false_stop_vs_060,
            )?;
            o.bool(
                "worked_incomplete_false_stop_vs_060",
                self.worked_incomplete_false_stop_vs_060,
            )?;
            Ok(())
        })
    }
}

/// Execute the full 576-pair pilot in exact rational arithmetic (or a scaled family with
/// uniform factor `scale` for metamorphic checks).
#[must_use]
pub fn run_family_pilot(
    designs: &[Design],
    scenarios: &[Scenario],
    scale: Rat,
    provenance: ControllerProvenance,
) -> PilotRun {
    let mut pairs = Vec::with_capacity(designs.len() * scenarios.len());
    let mut upper_below_optimum_complete = 0usize;
    let mut lower_above_optimum = 0usize;
    let mut false_stops_complete = Vec::new();
    let mut false_stops_incomplete = Vec::new();
    let mut sound_stops_complete = 0usize;
    let mut total_ordered_comparisons = 0usize;

    for &scenario in scenarios {
        let mut scenario_rows = Vec::with_capacity(designs.len());
        for &design in designs {
            let (dp_feas, p_star, u_star) =
                solve_grid_optimum(scale, |p| dp_payload_feasible(design, scenario, p));
            let (fr_feas, _p_l, l_utility) =
                solve_grid_optimum(scale, |p| frozen_controller_feasible(design, scenario, p));
            let (_, _, u_complete) =
                relaxation_upper_bound(design, scenario, RelaxationMode::Complete, scale);
            let (_, _, u_incomplete) =
                relaxation_upper_bound(design, scenario, RelaxationMode::IncompleteNoRunUp, scale);

            let sound_u = !dp_feas || u_star <= u_complete;
            let sound_l = !fr_feas || (dp_feas && l_utility <= u_star);
            if !sound_u {
                upper_below_optimum_complete += 1;
            }
            if !sound_l {
                lower_above_optimum += 1;
            }
            let bracket_sound_complete = sound_u && sound_l;
            let label_complete = if !dp_feas {
                "infeasible"
            } else if u_complete == l_utility {
                "tight"
            } else {
                "bracketed"
            };
            let label_incomplete = if !dp_feas {
                "infeasible"
            } else if u_incomplete < u_star {
                "unsound-upper"
            } else {
                "bracketed"
            };

            let row = PairResult {
                design,
                scenario,
                dp_feasible: dp_feas,
                frozen_feasible: fr_feas,
                p_star,
                u_star,
                l_utility,
                u_complete,
                u_incomplete,
                bracket_sound_complete,
                label_complete,
                label_incomplete,
            };
            scenario_rows.push(row.clone());
            pairs.push(row);
        }

        // Check every ordered pair of distinct designs within this scenario.
        for d in &scenario_rows {
            for c in &scenario_rows {
                if d.design.index == c.design.index {
                    continue;
                }
                total_ordered_comparisons += 1;
                if !c.frozen_feasible {
                    continue;
                }
                if d.u_complete < c.l_utility {
                    if d.dp_feasible && d.u_star >= c.l_utility {
                        false_stops_complete.push(FalseStopRecord {
                            scenario_index: scenario.index,
                            scenario_id: scenario.id(),
                            dominated_design_index: d.design.index,
                            dominated_design_id: d.design.id(),
                            competitor_design_index: c.design.index,
                            competitor_design_id: c.design.id(),
                            u_bound_d: d.u_complete,
                            u_star_d: d.u_star,
                            l_competitor_c: c.l_utility,
                        });
                    } else {
                        sound_stops_complete += 1;
                    }
                }
                if d.u_incomplete < c.l_utility && d.dp_feasible && d.u_star >= c.l_utility {
                    false_stops_incomplete.push(FalseStopRecord {
                        scenario_index: scenario.index,
                        scenario_id: scenario.id(),
                        dominated_design_index: d.design.index,
                        dominated_design_id: d.design.id(),
                        competitor_design_index: c.design.index,
                        competitor_design_id: c.design.id(),
                        u_bound_d: d.u_incomplete,
                        u_star_d: d.u_star,
                        l_competitor_c: c.l_utility,
                    });
                }
            }
        }
    }

    // Evaluate worked case against competitor L_c = 3/5 = 0.60.
    let (wk_d, wk_s) = worked_case();
    let wk_d_s = wk_d.scaled(scale);
    let (wk_feas, _, wk_u_star) =
        solve_grid_optimum(scale, |p| dp_payload_feasible(wk_d_s, wk_s, p));
    let (_, _, wk_uc) = relaxation_upper_bound(wk_d_s, wk_s, RelaxationMode::Complete, scale);
    let (_, _, wk_ui) =
        relaxation_upper_bound(wk_d_s, wk_s, RelaxationMode::IncompleteNoRunUp, scale);
    let l_c = Rat::new(3, 5);
    let worked_complete_false_stop_vs_060 = wk_feas && wk_uc < l_c && wk_u_star >= l_c;
    let worked_incomplete_false_stop_vs_060 = wk_feas && wk_ui < l_c && wk_u_star >= l_c;

    let falsifier_triggered_complete = upper_below_optimum_complete > 0
        || lower_above_optimum > 0
        || !false_stops_complete.is_empty()
        || worked_complete_false_stop_vs_060;
    let controller_provenance_valid = matches!(provenance, ControllerProvenance::Frozen);

    PilotRun {
        schema: PILOT_SCHEMA.to_owned(),
        controller_provenance: provenance,
        pairs,
        total_ordered_comparisons,
        sound_stops_complete,
        false_stops_complete,
        false_stops_incomplete,
        upper_below_optimum_complete,
        lower_above_optimum,
        worked_complete_false_stop_vs_060,
        worked_incomplete_false_stop_vs_060,
        falsifier_triggered_complete,
        controller_provenance_valid,
    }
}
