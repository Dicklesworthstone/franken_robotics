#![deny(unsafe_code)]

//! N25e-40, §25.38. Independent grid and interval evaluations of the
//! pad-relaxation fixture. Neither path calls the product's probe selector.

use std::cmp::Ordering;
use std::collections::BinaryHeap;
use std::fmt::{self, Write as _};
use std::ops::{Add, Div, Mul, Sub};
use std::path::Path;

use frob_conformance::pilots::{PilotSite, PilotStatus, load_register};
use frob_core::canon::{self, CanonError, Canonical, Value};
use frob_core::id::hash_blob;

pub const PILOT_ID: &str = "PILOT-NUISANCE-01";
pub const BEAD_ID: &str = "N25e-40";
pub const INTEGRATED_GATE: &str = "GATE-AUGUR-34";
pub const KILL_GATE: &str = "KILL-AUGUR-PROBE";
pub const PROTOCOL_PATH: &str = "docs/pilots/PILOT-NUISANCE-01.md";
pub const TRUTH_PATH: &str = "fixtures/augur/pad-relaxation/truth.json";
pub const TRUTH_SHA256_PATH: &str = "fixtures/augur/pad-relaxation/truth.sha256";
pub const REPORT_PATH: &str = "docs/pilots/shared_nuisance.md";

/// Check the live register and the protocol the executable was built with.
/// A result cannot be attributed to a different protocol by swapping files.
pub fn frozen_protocol(root: &Path) -> Result<String, String> {
    let reg = load_register(root).map_err(|e| e.to_string())?;
    let rec = reg
        .get(PILOT_ID)
        .ok_or_else(|| format!("missing {PILOT_ID}"))?;
    let compiled = include_bytes!("../../../../docs/pilots/PILOT-NUISANCE-01.md");
    let bytes =
        std::fs::read(root.join(PROTOCOL_PATH)).map_err(|e| format!("{PROTOCOL_PATH}: {e}"))?;
    let hex = hash_blob(&bytes).to_hex();
    if bytes.as_slice() != compiled
        || rec.protocol.normalized_hash() != Some(hex.as_str())
        || rec.protocol.path != PROTOCOL_PATH
        || !rec.protocol.is_registered()
        || rec.protocol.ledger_seq != "0001"
        || rec.bead != BEAD_ID
        || rec.tool.site != PilotSite::Host
        || rec.gated_beads != ["N25e-38", "N25e-39", "N25e-41"]
        || rec.integrated_gate.as_deref() != Some(INTEGRATED_GATE)
        || rec.fallback.kill_gate != KILL_GATE
    {
        return Err(format!(
            "invalid registration or frozen protocol for {PILOT_ID}"
        ));
    }
    match rec.status {
        PilotStatus::Registered if rec.results.is_empty() => {}
        PilotStatus::Reproduced | PilotStatus::Differs | PilotStatus::FalsifierHolds
            if rec.results.len() == 1 && rec.results[0].verdict == rec.status => {}
        _ => return Err(format!("inconsistent status and results for {PILOT_ID}")),
    }
    Ok(format!("blake3:{hex}"))
}

const GRID_POINTS: usize = 201;
pub const MARGIN_TOL_N: f64 = 1e-3;
pub const ENCLOSURE_TOL_N: f64 = 5e-4;
pub const READING_TOL: f64 = 1e-4;
pub const PRIOR_PILOT_D_SHARED_LB_N: f64 = 4.07;
const MAX_SPLITS: usize = 30_000;
const READ_ERROR: f64 = 0.02;
const SETUP_S: f64 = 0.25;

type Ratio = (u64, u64);
pub const RADII_RAT: [Ratio; 6] = [(1, 4), (1, 2), (1, 1), (3, 2), (2, 1), (3, 1)];
pub const TIMES_RAT: [Ratio; 6] = [(1, 16), (1, 8), (1, 4), (1, 2), (1, 1), (2, 1)];
pub const Q_CASE_GRID: [f64; 5] = [0.18, 0.19, 0.20, 0.21, 0.22];
pub const TAU_CASE_GRID: [f64; 5] = [0.90, 0.95, 1.00, 1.05, 1.10];
const ERRORS: [f64; 3] = [-READ_ERROR, 0.0, READ_ERROR];

fn ratio((n, d): Ratio) -> f64 {
    n as f64 / d as f64
}

pub fn fmt_rat((n, d): Ratio) -> String {
    if d == 1 {
        n.to_string()
    } else {
        format!("{n}/{d}")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Law {
    V,
    P,
    C,
    D,
}

impl Law {
    const ALL: [Self; 4] = [Self::V, Self::P, Self::C, Self::D];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::V => "V",
            Self::P => "P",
            Self::C => "C",
            Self::D => "D",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mutant {
    None,
    DAsP,
    TauSharedQIndep,
}

impl Mutant {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "none" => Some(Self::None),
            "d-as-p" => Some(Self::DAsP),
            "tau-shared-q-indep" => Some(Self::TauSharedQIndep),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::DAsP => "d-as-p",
            Self::TauSharedQIndep => "tau-shared-q-indep",
        }
    }

    fn law(self, law: Law) -> Law {
        if self == Self::DAsP && law == Law::D {
            Law::P
        } else {
            law
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ModelConfig {
    // Coulomb coefficient times the two initial normal loads, in N.
    compact: f64,
    broad: f64,
    tau: [Ratio; 2],
}

impl Default for ModelConfig {
    fn default() -> Self {
        Self {
            compact: 0.5 * 120.0,
            broad: 0.5 * 100.0,
            tau: [(9, 10), (11, 10)],
        }
    }
}

impl ModelConfig {
    pub fn with_load_scale(mut self, factor: f64) -> Self {
        assert!(factor.is_finite() && factor > 0.0);
        self.compact *= factor;
        self.broad *= factor;
        self
    }

    pub fn with_tau_box(mut self, lo: Ratio, hi: Ratio) -> Self {
        assert!(lo.0 > 0 && lo.1 > 0 && hi.1 > 0 && ratio(lo) < ratio(hi));
        self.tau = [lo, hi];
        self
    }
}

pub fn eval_exposure(law: Law, r: f64, t: f64, tau: f64, mutant: Mutant) -> f64 {
    let s = t / tau;
    match mutant.law(law) {
        Law::V => s,
        Law::C => s / r.min(1.0).powi(2),
        Law::D if r >= 1.0 => {
            let k = 1.0 / (r * r);
            k * s.min(0.25) + (1.0 + (1.0 - k) / 3.0) * (s - 0.25).max(0.0)
        }
        Law::P | Law::D => s / (r * r),
    }
}

pub fn eval_ratio(law: Law, r: f64, t: f64, q: f64, tau: f64, mutant: Mutant) -> f64 {
    q + (1.0 - q) * (-eval_exposure(law, r, t, tau, mutant)).exp()
}

pub fn eval_margin(law: Law, q: f64, tau: f64, cfg: &ModelConfig, mutant: Mutant) -> f64 {
    cfg.compact * eval_ratio(law, 1.0, 1.0, q, tau, mutant)
        - cfg.broad * eval_ratio(law, 2.0, 1.0, q, tau, mutant)
}

// Directed rounding for the finite, small arguments in this fixture. The
// endpoints of the nuisance box are rational, so enclose their conversion too.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Interval {
    pub lo: f64,
    pub hi: f64,
}

impl Interval {
    fn new(lo: f64, hi: f64) -> Self {
        assert!(lo.is_finite() && hi.is_finite() && lo <= hi);
        Self { lo, hi }
    }

    fn point(x: f64) -> Self {
        Self::new(x, x)
    }

    fn rational(nd: Ratio) -> Self {
        assert!(nd.0 <= (1 << 53) && nd.1 <= (1 << 53) && nd.1 != 0);
        let x = ratio(nd);
        Self::new(x.next_down(), x.next_up())
    }

    fn hull(self, rhs: Self) -> Self {
        Self::new(self.lo.min(rhs.lo), self.hi.max(rhs.hi))
    }

    pub fn width(self) -> f64 {
        self.hi - self.lo
    }

    fn products(v: [f64; 4]) -> Self {
        let lo = v.into_iter().fold(f64::INFINITY, f64::min);
        let hi = v.into_iter().fold(f64::NEG_INFINITY, f64::max);
        Self::new(lo.next_down(), hi.next_up())
    }
}

impl Add for Interval {
    type Output = Self;
    fn add(self, b: Self) -> Self {
        Self::new((self.lo + b.lo).next_down(), (self.hi + b.hi).next_up())
    }
}

impl Sub for Interval {
    type Output = Self;
    fn sub(self, b: Self) -> Self {
        Self::new((self.lo - b.hi).next_down(), (self.hi - b.lo).next_up())
    }
}

impl Mul for Interval {
    type Output = Self;
    fn mul(self, b: Self) -> Self {
        Self::products([
            self.lo * b.lo,
            self.lo * b.hi,
            self.hi * b.lo,
            self.hi * b.hi,
        ])
    }
}

impl Div for Interval {
    type Output = Self;
    fn div(self, b: Self) -> Self {
        assert!(b.lo > 0.0);
        Self::products([
            self.lo / b.lo,
            self.lo / b.hi,
            self.hi / b.lo,
            self.hi / b.hi,
        ])
    }
}

use Interval as Iv;

/// No platform exp in the enclosure. After exact halving to u <= 1/2,
/// the alternating terms decrease and S19 <= exp(-u) <= S20.
pub fn exp_neg_point_interval(mut u: f64) -> Iv {
    assert!(u.is_finite() && u >= 0.0);
    if u == 0.0 {
        return Iv::point(1.0);
    }
    let mut halvings = 0;
    while u > 0.5 {
        u *= 0.5;
        halvings += 1;
    }
    let mut term = Iv::point(1.0);
    let mut sum = term;
    for n in 1..=19 {
        term = term * Iv::point(u) / Iv::point(f64::from(n));
        sum = if n % 2 == 0 { sum + term } else { sum - term };
    }
    let upper = sum + term * Iv::point(u) / Iv::point(20.0);
    let mut bound = Iv::new(sum.lo.max(0.0), upper.hi.min(1.0));
    for _ in 0..halvings {
        bound = Iv::new(
            (bound.lo * bound.lo).next_down().max(0.0),
            (bound.hi * bound.hi).next_up(),
        );
    }
    bound
}

// All candidate r and t values are exactly representable dyadics.
fn decay(law: Law, r: f64, t: f64, tau: Iv) -> Iv {
    let s = Iv::point(t) / tau;
    let one = Iv::point(1.0);
    let k = one / (Iv::point(r) * Iv::point(r));
    let exposure = match law {
        Law::V => s,
        Law::C if r >= 1.0 => s,
        Law::D if r >= 1.0 => {
            let excess = s - Iv::point(0.25);
            let slope = one + (one - k) / Iv::point(3.0);
            k * Iv::new(s.lo.min(0.25), s.hi.min(0.25))
                + slope * Iv::new(excess.lo.max(0.0), excess.hi.max(0.0))
        }
        Law::P | Law::C | Law::D => s * k,
    };
    Iv::new(
        exp_neg_point_interval(exposure.hi).lo,
        exp_neg_point_interval(exposure.lo).hi,
    )
}

const Q_BOX: [Ratio; 2] = [(18, 100), (22, 100)];

fn residual(q: Iv, exp: Iv) -> Iv {
    q + (Iv::point(1.0) - q) * exp
}

// R increases with q and tau for each law, including across D's change of slope.
fn reading_bounds(law: Law, r: f64, t: f64, cfg: &ModelConfig) -> Iv {
    let [low, high] = [0, 1].map(|i| {
        residual(
            Iv::rational(Q_BOX[i]),
            decay(law, r, t, Iv::rational(cfg.tau[i])),
        )
    });
    Iv::new(low.lo, high.hi)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoundSide {
    Min,
    Max,
}

#[derive(Debug)]
pub struct EnclosureError {
    pub law: Law,
    pub side: BoundSide,
    pub splits: usize,
    pub remaining_gap_n: f64,
    pub tol_n: f64,
}

impl fmt::Display for EnclosureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let side = match self.side {
            BoundSide::Min => "min",
            BoundSide::Max => "max",
        };
        write!(
            f,
            "law {} ({side} side) after {} splits, gap {} N exceeds {} N",
            self.law.as_str(),
            self.splits,
            self.remaining_gap_n,
            self.tol_n
        )
    }
}

impl std::error::Error for EnclosureError {}

#[derive(Debug)]
pub struct SharedEnclosure {
    lo_n: f64,
    hi_n: f64,
    min_splits: usize,
    max_splits: usize,
}

#[derive(Clone, Copy, Debug)]
struct Cell {
    bound: f64,
    tau: Iv,
}

impl PartialEq for Cell {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl Eq for Cell {}
impl PartialOrd for Cell {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Cell {
    fn cmp(&self, other: &Self) -> Ordering {
        // Lowest bound first. Break ties by location for deterministic splits.
        other
            .bound
            .total_cmp(&self.bound)
            .then_with(|| other.tau.lo.total_cmp(&self.tau.lo))
            .then_with(|| other.tau.hi.total_cmp(&self.tau.hi))
    }
}

/// For fixed tau the shared margin is affine in q. Bound its two endpoints
/// separately. Taking the hull of two independently relaxed pad loads here
/// would silently change the problem, particularly for law D.
fn endpoint_margins(law: Law, tau: Iv, cfg: &ModelConfig, mutant: Mutant) -> [Iv; 2] {
    let law = mutant.law(law);
    let a = Iv::point(cfg.compact);
    let b = Iv::point(cfg.broad);
    let ea = decay(law, 1.0, 1.0, tau);
    let eb = decay(law, 2.0, 1.0, tau);
    let q = Q_BOX.map(Iv::rational);
    if mutant == Mutant::TauSharedQIndep {
        return [0, 1].map(|i| a * residual(q[i], ea) - b * residual(q[1 - i], eb));
    }
    let delta = a * ea - b * eb;
    q.map(|v| (a - b) * v + (Iv::point(1.0) - v) * delta)
}

pub fn shared_margin_enclosure_with_limit(
    law: Law,
    cfg: &ModelConfig,
    mutant: Mutant,
    tol_n: f64,
    max_splits: usize,
) -> Result<SharedEnclosure, EnclosureError> {
    let [low, high] = cfg.tau.map(Iv::rational);
    let domain = low.hull(high);
    let midpoint = |tau: Iv| f64::midpoint(tau.lo, tau.hi);

    // Minimize m and -m with the same algorithm. A point's upper endpoint
    // bounds the optimum from above. A cell's lower endpoint bounds it from
    // below. Keep the entire tau partition in the heap, including both ends.
    let solve = |side: BoundSide| {
        let evaluate = |tau: Iv| {
            let [x, y] = endpoint_margins(law, tau, cfg, mutant).map(|m| match side {
                BoundSide::Min => m,
                BoundSide::Max => Iv::new(-m.hi, -m.lo),
            });
            Iv::new(x.lo.min(y.lo), x.hi.min(y.hi))
        };
        let cell = |tau| Cell {
            bound: evaluate(tau).lo,
            tau,
        };
        let mut queue = BinaryHeap::from([cell(domain)]);
        let mut feasible = [low, high, Iv::point(midpoint(domain))]
            .map(|t| evaluate(t).hi)
            .into_iter()
            .fold(f64::INFINITY, f64::min);
        let mut splits = 0;
        loop {
            let Cell { bound, tau } = queue.pop().expect("one or more cells cover the domain");
            let gap = (feasible - bound).next_up();
            if gap <= tol_n {
                return Ok((bound, splits));
            }
            let mid = midpoint(tau);
            if splits == max_splits || mid == tau.lo || mid == tau.hi {
                return Err(EnclosureError {
                    law,
                    side,
                    splits,
                    remaining_gap_n: gap,
                    tol_n,
                });
            }
            for half in [Iv::new(tau.lo, mid), Iv::new(mid, tau.hi)] {
                queue.push(cell(half));
                let sample = midpoint(half).clamp(low.hi, high.lo);
                feasible = feasible.min(evaluate(Iv::point(sample)).hi);
            }
            splits += 1;
        }
    };
    let (lo_n, min_splits) = solve(BoundSide::Min)?;
    let (neg_hi, max_splits) = solve(BoundSide::Max)?;
    Ok(SharedEnclosure {
        lo_n,
        hi_n: -neg_hi,
        min_splits,
        max_splits,
    })
}

#[derive(Debug)]
pub struct MarginRow {
    pub law: Law,
    pub shared_grid_min_n: f64,
    pub shared_grid_min_q: f64,
    pub shared_grid_min_tau_s: f64,
    pub shared_grid_max_n: f64,
    pub shared_grid_max_q: f64,
    pub shared_grid_max_tau_s: f64,
    pub shared_enclosure_lo_n: f64,
    pub shared_enclosure_hi_n: f64,
    pub independent_grid_min_n: f64,
    pub independent_grid_max_n: f64,
    pub independent_enclosure_lo_n: f64,
    pub independent_enclosure_hi_n: f64,
    pub enclosure_consistent_with_grid: bool,
    splits: [usize; 2],
}

#[derive(Clone, Copy, Debug)]
pub struct NominalLoads {
    pub compact_n: f64,
    pub broad_v_n: f64,
    pub broad_p_n: f64,
    pub broad_c_n: f64,
    pub broad_d_n: f64,
}

pub fn compute_nominal_loads(cfg: &ModelConfig, mutant: Mutant) -> NominalLoads {
    let broad = |law| cfg.broad * eval_ratio(law, 2.0, 1.0, 0.20, 1.0, mutant);
    NominalLoads {
        compact_n: cfg.compact * eval_ratio(Law::V, 1.0, 1.0, 0.20, 1.0, mutant),
        broad_v_n: broad(Law::V),
        broad_p_n: broad(Law::P),
        broad_c_n: broad(Law::C),
        broad_d_n: broad(Law::D),
    }
}

fn grid([lo, hi]: [Ratio; 2]) -> impl Iterator<Item = f64> {
    // Form the numerator before converting so both endpoints and all
    // terminating grid decimals are rounded just once.
    let last = (GRID_POINTS - 1) as u64;
    (0..=last).map(move |i| {
        let n = (last - i) * lo.0 * hi.1 + i * hi.0 * lo.1;
        ratio((n, last * lo.1 * hi.1))
    })
}

pub fn compute_margin_table(
    cfg: &ModelConfig,
    mutant: Mutant,
) -> Result<Vec<MarginRow>, EnclosureError> {
    let mut rows = Vec::new();
    for law in Law::ALL {
        let mut min = (f64::INFINITY, 0.0, 0.0);
        let mut max = (f64::NEG_INFINITY, 0.0, 0.0);
        let mut compact = [f64::INFINITY, f64::NEG_INFINITY];
        let mut broad = compact;
        for q in grid(Q_BOX) {
            // With q split, the minimum uses the low compact and high broad
            // endpoint. Reversing them gives the maximum.
            let split = mutant == Mutant::TauSharedQIndep;
            if split && q != ratio(Q_BOX[0]) && q != ratio(Q_BOX[1]) {
                continue;
            }
            let qb = if !split {
                q
            } else if q == ratio(Q_BOX[0]) {
                ratio(Q_BOX[1])
            } else {
                ratio(Q_BOX[0])
            };
            for tau in grid(cfg.tau) {
                let a = cfg.compact * eval_ratio(law, 1.0, 1.0, q, tau, mutant);
                let b = cfg.broad * eval_ratio(law, 2.0, 1.0, qb, tau, mutant);
                let m = a - b;
                if m < min.0 {
                    min = (m, q, tau);
                }
                if m > max.0 {
                    max = (m, q, tau);
                }
                compact = [compact[0].min(a), compact[1].max(a)];
                broad = [broad[0].min(b), broad[1].max(b)];
            }
        }
        let enc =
            shared_margin_enclosure_with_limit(law, cfg, mutant, ENCLOSURE_TOL_N, MAX_SPLITS)?;
        let mut indep_min = compact[0] - broad[1];
        let mut indep_max = compact[1] - broad[0];
        let mut indep = Iv::point(cfg.compact) * reading_bounds(mutant.law(law), 1.0, 1.0, cfg)
            - Iv::point(cfg.broad) * reading_bounds(mutant.law(law), 2.0, 1.0, cfg);
        if mutant == Mutant::TauSharedQIndep {
            // Substitute the partially shared result in both columns.
            (indep_min, indep_max) = (min.0, max.0);
            indep = Iv::new(enc.lo_n, enc.hi_n);
        }
        let consistent = [
            min.0 - enc.lo_n,
            enc.hi_n - max.0,
            indep_min - indep.lo,
            indep.hi - indep_max,
        ]
        .into_iter()
        .all(|gap| (0.0..=MARGIN_TOL_N).contains(&gap));
        rows.push(MarginRow {
            law,
            shared_grid_min_n: min.0,
            shared_grid_min_q: min.1,
            shared_grid_min_tau_s: min.2,
            shared_grid_max_n: max.0,
            shared_grid_max_q: max.1,
            shared_grid_max_tau_s: max.2,
            shared_enclosure_lo_n: enc.lo_n,
            shared_enclosure_hi_n: enc.hi_n,
            independent_grid_min_n: indep_min,
            independent_grid_max_n: indep_max,
            independent_enclosure_lo_n: indep.lo,
            independent_enclosure_hi_n: indep.hi,
            enclosure_consistent_with_grid: consistent,
            splits: [enc.min_splits, enc.max_splits],
        });
    }
    Ok(rows)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProbeRow {
    pub r_rat: Ratio,
    pub t_rat: Ratio,
    pub t_s: f64,
    pub cost_s: f64,
    pub p_min: f64,
    pub p_max: f64,
    pub vcd_min: f64,
    pub vcd_max: f64,
    pub gap_after_errors: f64,
    pub enclosure_gap_after_errors: f64,
    pub separates_four_laws: bool,
    pub pd_gap_after_errors: f64,
    p_bound: Iv,
    vcd_bound: Iv,
}

fn separation(p: Iv, others: Iv) -> f64 {
    // Opposing envelopes for one observation, as in LR-M-011.
    let error = Iv::rational((2, 100));
    let forward = (p - error) - (others + error);
    let reverse = (others - error) - (p + error);
    forward.lo.max(reverse.lo)
}

pub fn compute_probe_table(cfg: &ModelConfig, mutant: Mutant) -> Vec<ProbeRow> {
    let mut probes = Vec::new();
    for t_rat in TIMES_RAT {
        let t = ratio(t_rat);
        for r_rat in RADII_RAT {
            let r = ratio(r_rat);
            let [v, p, c, d] = Law::ALL.map(|law| {
                Iv::new(
                    eval_ratio(law, r, t, ratio(Q_BOX[0]), ratio(cfg.tau[0]), mutant),
                    eval_ratio(law, r, t, ratio(Q_BOX[1]), ratio(cfg.tau[1]), mutant),
                )
            });
            let vcd = v.hull(c).hull(d);
            let [vi, pi, ci, di] = Law::ALL.map(|law| reading_bounds(mutant.law(law), r, t, cfg));
            let others = vi.hull(ci).hull(di);
            let gap = separation(pi, others);
            probes.push(ProbeRow {
                r_rat,
                t_rat,
                t_s: t,
                cost_s: t + SETUP_S,
                p_min: p.lo,
                p_max: p.hi,
                vcd_min: vcd.lo,
                vcd_max: vcd.hi,
                gap_after_errors: (p.lo - vcd.hi).max(vcd.lo - p.hi) - 2.0 * READ_ERROR,
                enclosure_gap_after_errors: gap,
                separates_four_laws: gap > 0.0,
                pd_gap_after_errors: (p.lo - d.hi).max(d.lo - p.hi) - 2.0 * READ_ERROR,
                p_bound: pi,
                vcd_bound: others,
            });
        }
    }
    probes
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Decision {
    Compact,
    Broad,
    Refusal,
}

fn decide(lo: f64, hi: f64) -> Decision {
    if lo > 0.0 {
        Decision::Compact
    } else if hi < 0.0 {
        Decision::Broad
    } else {
        Decision::Refusal
    }
}

#[derive(Debug, PartialEq)]
pub struct CaseTally {
    pub label: &'static str,
    r_rat: Ratio,
    t_rat: Ratio,
    pub total_cases: usize,
    pub correct_total: usize,
    pub v_correct: usize,
    pub p_correct: usize,
    pub c_correct: usize,
    pub d_correct: usize,
    pub d_wrong: usize,
    pub d_refusal: usize,
}

// The probe sees only the observation and the admitted laws. In particular
// it cannot look up the true law, its parameters, or its pointwise margin.
struct Classifier(Vec<(Iv, Decision)>);

impl Classifier {
    fn new(
        cfg: &ModelConfig,
        mutant: Mutant,
        margins: &[MarginRow],
        r: f64,
        t: f64,
        with_d: bool,
    ) -> Self {
        let err = Iv::rational((2, 100));
        Self(
            margins
                .iter()
                .filter(|m| with_d || m.law != Law::D)
                .map(|m| {
                    let y = reading_bounds(mutant.law(m.law), r, t, cfg);
                    let possible = Iv::new((y - err).lo, (y + err).hi);
                    (
                        possible,
                        decide(m.shared_enclosure_lo_n, m.shared_enclosure_hi_n),
                    )
                })
                .collect(),
        )
    }

    fn predict(&self, y: f64) -> Decision {
        let mut choice = None;
        for &(range, pad) in &self.0 {
            if (range.lo..=range.hi).contains(&y) {
                if choice.is_some_and(|prior| prior != pad) {
                    return Decision::Refusal;
                }
                choice = Some(pad);
            }
        }
        choice.unwrap_or(Decision::Refusal)
    }
}

fn enumerate_cases(
    cfg: &ModelConfig,
    label: &'static str,
    r_rat: Ratio,
    t_rat: Ratio,
    classifier: Option<Classifier>,
) -> CaseTally {
    let (r, t) = (ratio(r_rat), ratio(t_rat));
    let mut correct = [0; 4];
    let (mut total, mut d_wrong, mut d_refusal) = (0, 0, 0);
    for (i, truth) in Law::ALL.into_iter().enumerate() {
        for q in Q_CASE_GRID {
            for tau in TAU_CASE_GRID {
                let m = eval_margin(truth, q, tau, cfg, Mutant::None);
                let expected = decide(m, m);
                let archived = eval_ratio(truth, 1.0, 1.0, q, tau, Mutant::None);
                let sample = eval_ratio(truth, r, t, q, tau, Mutant::None);
                for ea in ERRORS {
                    for ep in ERRORS {
                        let y = sample + ep;
                        let got = if let Some(probe) = &classifier {
                            // All laws coincide at r=1. Archived read error
                            // affects the direct measurement only (BD-043).
                            probe.predict(y)
                        } else {
                            let observed = cfg.compact * (archived + ea) - cfg.broad * y;
                            let uncertainty = (cfg.compact + cfg.broad) * READ_ERROR;
                            decide(observed - uncertainty, observed + uncertainty)
                        };
                        total += 1;
                        if got == expected && got != Decision::Refusal {
                            correct[i] += 1;
                        } else if truth == Law::D {
                            if got == Decision::Refusal {
                                d_refusal += 1;
                            } else {
                                d_wrong += 1;
                            }
                        }
                    }
                }
            }
        }
    }
    let [v_correct, p_correct, c_correct, d_correct] = correct;
    CaseTally {
        label,
        r_rat,
        t_rat,
        total_cases: total,
        correct_total: correct.iter().sum(),
        v_correct,
        p_correct,
        c_correct,
        d_correct,
        d_wrong,
        d_refusal,
    }
}

fn tallies(cfg: &ModelConfig, mutant: Mutant, margins: &[MarginRow]) -> Vec<CaseTally> {
    let probe = |name, r, t, with_d| {
        let predict = Classifier::new(cfg, mutant, margins, ratio(r), ratio(t), with_d);
        enumerate_cases(cfg, name, r, t, Some(predict))
    };
    vec![
        probe("four_law_r3_2_t500ms", (3, 2), (1, 2), true),
        probe("four_law_r2_t500ms", (2, 1), (1, 2), true),
        probe("four_law_r3_t500ms", (3, 1), (1, 2), true),
        probe("three_law_r2_t125ms", (2, 1), (1, 8), false),
        enumerate_cases(cfg, "direct_mission_dwell", (2, 1), (1, 1), None),
    ]
}

#[derive(Debug)]
pub struct PilotReport {
    pub mutant: Mutant,
    pub protocol_blake3: String,
    pub nominal: NominalLoads,
    pub margins: Vec<MarginRow>,
    pub probes: Vec<ProbeRow>,
    pub selected_probe: Option<ProbeRow>,
    pub short_dwell_separating_count: usize,
    pub tallies: Vec<CaseTally>,
    pub prior_d_enclosure_consistent: bool,
    pub falsifier_holds: bool,
    pub verdict: &'static str,
    pub first_diff: Option<String>,
    controls: Vec<Control>,
}

#[derive(Debug)]
struct Control {
    plant: Mutant,
    caught: bool,
    detail: String,
}

impl PilotReport {
    pub fn all_controls_caught(&self) -> bool {
        self.controls.len() == 2 && self.controls.iter().all(|c| c.caught)
    }

    fn cheapest(&self) -> impl Iterator<Item = &ProbeRow> {
        self.probes.iter().filter(|p| {
            p.separates_four_laws && self.selected_probe.is_some_and(|s| s.cost_s == p.cost_s)
        })
    }
}

// The shorter KA-978 values are rounded display fields. LR-M-010 specifies
// the four-decimal N25e-40 targets as the basis for the 0.001 N comparison.
fn margin_diff(rows: &[MarginRow]) -> Option<String> {
    for (law, shared, independent, tau) in [
        (Law::V, 4.4994, 0.2836, 0.9),
        (Law::C, 4.4994, 0.2836, 0.9),
        (Law::D, 4.7240, -0.0776, 1.1),
        (Law::P, -13.0598, -15.0751, 0.9),
    ] {
        let Some(m) = rows.iter().find(|m| m.law == law) else {
            return Some(format!("missing margin for {law:?}"));
        };
        let minima = [
            ("shared grid minimum", m.shared_grid_min_n, shared),
            ("shared lower bound", m.shared_enclosure_lo_n, shared),
            (
                "independent grid minimum",
                m.independent_grid_min_n,
                independent,
            ),
            (
                "independent lower bound",
                m.independent_enclosure_lo_n,
                independent,
            ),
        ];
        let maxima = (law == Law::P).then_some([
            ("grid maximum", m.shared_grid_max_n, -10.0162),
            ("upper bound", m.shared_enclosure_hi_n, -10.0162),
        ]);
        for (field, actual, expected) in minima.into_iter().chain(maxima.into_iter().flatten()) {
            if !actual.is_finite() || (actual - expected).abs() > MARGIN_TOL_N {
                return Some(format!(
                    "{law:?} {field} is {actual:.8} N, expected {expected:.4} N"
                ));
            }
        }
        if m.shared_grid_min_q != 0.18 || m.shared_grid_min_tau_s != tau {
            return Some(format!(
                "{law:?} minimum at ({}, {}), expected (0.18, {tau})",
                m.shared_grid_min_q, m.shared_grid_min_tau_s
            ));
        }
    }
    None
}

fn probe_diff(rows: &[ProbeRow]) -> Option<String> {
    for (r, p_min, vcd_max, gap) in [
        ((3, 2), 0.8206, 0.7677, 0.0129),
        ((2, 1), 0.8937, 0.7874, 0.0662),
        ((3, 1), 0.9509, 0.8019, 0.1090),
    ] {
        let Some(p) = rows.iter().find(|p| p.r_rat == r && p.t_rat == (1, 2)) else {
            return Some(format!("missing probe at r={}, t=1/2", fmt_rat(r)));
        };
        for (name, actual, expected) in [
            ("min P", p.p_min, p_min),
            ("max VCD", p.vcd_max, vcd_max),
            ("gap", p.gap_after_errors, gap),
            ("outward gap", p.enclosure_gap_after_errors, gap),
        ] {
            if !actual.is_finite() || (actual - expected).abs() > READING_TOL {
                return Some(format!(
                    "r={}, t=1/2, {name} is {actual:.8}, expected {expected:.4}",
                    fmt_rat(r)
                ));
            }
        }
    }
    None
}

fn check_result(r: &PilotReport) -> Result<(), (&'static str, String)> {
    for m in &r.margins {
        if !m.enclosure_consistent_with_grid {
            return Err((
                "falsifier-holds",
                format!("{:?} grid outside enclosure or gap exceeds 0.001 N", m.law),
            ));
        }
    }
    for p in &r.probes {
        if p.t_s <= 0.25 && (p.separates_four_laws || p.pd_gap_after_errors > 0.0) {
            return Err((
                "falsifier-holds",
                format!(
                    "short-dwell separation at r={}, t={}",
                    fmt_rat(p.r_rat),
                    fmt_rat(p.t_rat)
                ),
            ));
        }
        let gaps = [
            p.p_min - p.p_bound.lo,
            p.p_bound.hi - p.p_max,
            p.vcd_min - p.vcd_bound.lo,
            p.vcd_bound.hi - p.vcd_max,
            p.gap_after_errors - p.enclosure_gap_after_errors,
        ];
        if !gaps.into_iter().all(|d| (0.0..=READING_TOL).contains(&d)) {
            return Err((
                "falsifier-holds",
                format!(
                    "probe enclosure at r={}, t={} disagrees with readings",
                    fmt_rat(p.r_rat),
                    fmt_rat(p.t_rat)
                ),
            ));
        }
    }
    if let Some(detail) = margin_diff(&r.margins).or_else(|| probe_diff(&r.probes)) {
        return Err(("differs", detail));
    }
    if !r.prior_d_enclosure_consistent {
        return Err(("differs", "D bound contradicts Appendix K".to_owned()));
    }
    if r.probes.len() != 36
        || r.cheapest().count() != 3
        || !r
            .selected_probe
            .is_some_and(|p| p.r_rat == (3, 1) && p.t_rat == (1, 2) && p.cost_s == 0.75)
    {
        return Err((
            "falsifier-holds",
            "least-cost set or largest-gap choice differs".to_owned(),
        ));
    }
    if r.tallies.len() != 5 {
        return Err(("falsifier-holds", "incomplete case enumeration".to_owned()));
    }
    for t in &r.tallies {
        let withheld = t.label == "three_law_r2_t125ms";
        let expected_d = if withheld { 0 } else { 225 };
        if t.total_cases != 900
            || t.correct_total != 675 + expected_d
            || [t.v_correct, t.p_correct, t.c_correct] != [225; 3]
            || t.d_correct != expected_d
            || t.d_wrong != 225 - expected_d
            || t.d_refusal != 0
        {
            return Err((
                "falsifier-holds",
                format!(
                    "{} decided {}/{} correctly, D wrong {}, D refusals {}",
                    t.label, t.correct_total, t.total_cases, t.d_wrong, t.d_refusal
                ),
            ));
        }
    }
    Ok(())
}

fn controls(cfg: &ModelConfig, clean: &[MarginRow]) -> Result<Vec<Control>, EnclosureError> {
    let dp = compute_probe_table(cfg, Mutant::DAsP);
    let count = dp
        .iter()
        .filter(|p| p.t_s == 0.5 && p.separates_four_laws)
        .count();
    let changed = probe_diff(&dp);
    let mid = compute_margin_table(cfg, Mutant::TauSharedQIndep)?;
    let between = clean.iter().zip(&mid).all(|(m, x)| {
        x.law == m.law
            && x.enclosure_consistent_with_grid
            && m.independent_grid_min_n + MARGIN_TOL_N < x.shared_grid_min_n
            && x.shared_grid_min_n + MARGIN_TOL_N < m.shared_grid_min_n
    });
    Ok(vec![
        Control {
            plant: Mutant::DAsP,
            caught: count == 0 && changed.is_some(),
            detail: format!(
                "{count} separating probes at 1/2 s. {}",
                changed.unwrap_or_default()
            ),
        },
        Control {
            plant: Mutant::TauSharedQIndep,
            caught: between && margin_diff(&mid).is_some(),
            detail: mid
                .iter()
                .map(|x| format!("{:?} {:.6} N", x.law, x.shared_grid_min_n))
                .collect::<Vec<_>>()
                .join(", "),
        },
    ])
}

pub fn run_pilot(
    cfg: &ModelConfig,
    mutant: Mutant,
    protocol_blake3: &str,
) -> Result<PilotReport, EnclosureError> {
    let margins = compute_margin_table(cfg, mutant)?;
    let probes = compute_probe_table(cfg, mutant);
    let selected_probe = probes
        .iter()
        .filter(|p| p.separates_four_laws)
        .min_by(|x, y| {
            x.cost_s
                .total_cmp(&y.cost_s)
                .then_with(|| y.gap_after_errors.total_cmp(&x.gap_after_errors))
        })
        .copied();
    let short_dwell_separating_count = probes
        .iter()
        .filter(|p| p.t_s <= 0.25 && (p.separates_four_laws || p.pd_gap_after_errors > 0.0))
        .count();
    let prior_d_enclosure_consistent = margins.iter().any(|m| {
        m.law == Law::D
            && m.shared_enclosure_lo_n >= PRIOR_PILOT_D_SHARED_LB_N
            && (m.independent_enclosure_lo_n + 0.0776).abs() <= MARGIN_TOL_N
    });
    let mut report = PilotReport {
        mutant,
        protocol_blake3: protocol_blake3.to_owned(),
        nominal: compute_nominal_loads(cfg, mutant),
        tallies: tallies(cfg, mutant, &margins),
        controls: if mutant == Mutant::None {
            controls(cfg, &margins)?
        } else {
            Vec::new()
        },
        prior_d_enclosure_consistent,
        short_dwell_separating_count,
        selected_probe,
        margins,
        probes,
        falsifier_holds: false,
        verdict: "reproduced",
        first_diff: None,
    };
    if let Err((verdict, detail)) = check_result(&report) {
        report.falsifier_holds = true;
        report.verdict = verdict;
        report.first_diff = Some(detail);
    }
    Ok(report)
}

// Keep nine decimal places in the fixture so tiny libm differences on the
// grid don't change the printed values. Directed fields need special care:
// nearest rounding of an independent load could cut off its true minimum.
fn decimal(x: f64) -> String {
    format!("{x:.9}")
}

fn lower(x: f64) -> String {
    decimal((x * 1e9).next_down().floor() / 1e9)
}

fn upper(x: f64) -> String {
    decimal((x * 1e9).next_up().ceil() / 1e9)
}

impl Canonical for MarginRow {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("law", self.law.as_str())?;
            o.str("shared_grid_min_n", &decimal(self.shared_grid_min_n))?;
            o.str("shared_grid_min_q", &decimal(self.shared_grid_min_q))?;
            o.str(
                "shared_grid_min_tau_s",
                &decimal(self.shared_grid_min_tau_s),
            )?;
            o.str("shared_grid_max_n", &decimal(self.shared_grid_max_n))?;
            o.str("shared_grid_max_q", &decimal(self.shared_grid_max_q))?;
            o.str(
                "shared_grid_max_tau_s",
                &decimal(self.shared_grid_max_tau_s),
            )?;
            o.str("shared_enclosure_lo_n", &lower(self.shared_enclosure_lo_n))?;
            o.str("shared_enclosure_hi_n", &upper(self.shared_enclosure_hi_n))?;
            o.int53("shared_enclosure_min_splits", self.splits[0] as i64)?;
            o.int53("shared_enclosure_max_splits", self.splits[1] as i64)?;
            o.str(
                "independent_grid_min_n",
                &decimal(self.independent_grid_min_n),
            )?;
            o.str(
                "independent_grid_max_n",
                &decimal(self.independent_grid_max_n),
            )?;
            o.str(
                "independent_enclosure_lo_n",
                &lower(self.independent_enclosure_lo_n),
            )?;
            o.str(
                "independent_enclosure_hi_n",
                &upper(self.independent_enclosure_hi_n),
            )?;
            o.bool(
                "enclosure_consistent_with_grid",
                self.enclosure_consistent_with_grid,
            )
        })
    }
}

impl Canonical for ProbeRow {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("r", &fmt_rat(self.r_rat))?;
            o.str("t_s", &fmt_rat(self.t_rat))?;
            o.str("cost_s", &decimal(self.cost_s))?;
            o.str("p_min", &decimal(self.p_min))?;
            o.str("p_max", &decimal(self.p_max))?;
            o.str("vcd_min", &decimal(self.vcd_min))?;
            o.str("vcd_max", &decimal(self.vcd_max))?;
            o.str("p_enclosure_lo", &lower(self.p_bound.lo))?;
            o.str("p_enclosure_hi", &upper(self.p_bound.hi))?;
            o.str("vcd_enclosure_lo", &lower(self.vcd_bound.lo))?;
            o.str("vcd_enclosure_hi", &upper(self.vcd_bound.hi))?;
            o.str("gap_after_errors", &decimal(self.gap_after_errors))?;
            o.str("pd_gap_after_errors", &decimal(self.pd_gap_after_errors))?;
            o.str(
                "enclosure_gap_after_errors",
                &lower(self.enclosure_gap_after_errors),
            )?;
            o.bool("separates_four_laws", self.separates_four_laws)
        })
    }
}

impl Canonical for CaseTally {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("label", self.label)?;
            o.str("r", &fmt_rat(self.r_rat))?;
            o.str("t_s", &fmt_rat(self.t_rat))?;
            o.str("cost_s", &decimal(SETUP_S + ratio(self.t_rat)))?;
            o.int53("total_cases", self.total_cases as i64)?;
            o.int53("correct_total", self.correct_total as i64)?;
            o.int53("v_correct", self.v_correct as i64)?;
            o.int53("p_correct", self.p_correct as i64)?;
            o.int53("c_correct", self.c_correct as i64)?;
            o.int53("d_correct", self.d_correct as i64)?;
            o.int53("d_wrong", self.d_wrong as i64)?;
            o.int53("d_refusal", self.d_refusal as i64)
        })
    }
}

impl PilotReport {
    // Detect even a one-bit change in the certified endpoints across hosts,
    // including changes too small to affect a displayed decimal.
    fn enclosure_digest(&self) -> String {
        let margins = self.margins.iter().flat_map(|m| {
            [
                m.shared_enclosure_lo_n,
                m.shared_enclosure_hi_n,
                m.independent_enclosure_lo_n,
                m.independent_enclosure_hi_n,
            ]
        });
        let probes = self.probes.iter().flat_map(|p| {
            [
                p.p_bound.lo,
                p.p_bound.hi,
                p.vcd_bound.lo,
                p.vcd_bound.hi,
                p.enclosure_gap_after_errors,
            ]
        });
        let bytes: Vec<u8> = margins.chain(probes).flat_map(f64::to_be_bytes).collect();
        format!("blake3:{}", hash_blob(&bytes).to_hex())
    }

    fn write_results(&self, o: &mut canon::Object<'_>) -> Result<(), CanonError> {
        o.str("enclosures_blake3", &self.enclosure_digest())?;
        o.str("pilot_id", PILOT_ID)?;
        o.str("bead", BEAD_ID)?;
        o.str("integrated_gate", INTEGRATED_GATE)?;
        o.str("kill_gate", KILL_GATE)?;
        o.str("protocol_blake3", &self.protocol_blake3)?;
        o.str("mutant", self.mutant.as_str())?;
        o.str("verdict", self.verdict)?;
        o.str("first_diff", self.first_diff.as_deref().unwrap_or_default())?;
        o.bool("falsifier_holds", self.falsifier_holds)?;
        o.bool(
            "prior_d_enclosure_consistent",
            self.prior_d_enclosure_consistent,
        )?;
        o.str("ceiling_modeled_time_ratio", "5/3")?;
        o.bool("all_controls_caught", self.all_controls_caught())?;
        o.array("controls", |a| {
            for c in &self.controls {
                a.push_object(|row| {
                    row.str("id", c.plant.as_str())?;
                    row.bool("caught", c.caught)?;
                    row.str("detail", &c.detail)
                })?;
            }
            Ok(())
        })?;
        o.array("margins", |a| {
            for m in &self.margins {
                a.push_term(m)?;
            }
            Ok(())
        })?;
        o.int53(
            "short_dwell_separating_count",
            self.short_dwell_separating_count as i64,
        )?;
        if let Some(p) = &self.selected_probe {
            o.member_term("selected_probe", p)?;
        } else {
            o.null("selected_probe")?;
        }
        o.array("separating_at_min_cost", |a| {
            for p in self.cheapest() {
                a.push_term(p)?;
            }
            Ok(())
        })?;
        o.array("tallies", |a| {
            for t in &self.tallies {
                a.push_term(t)?;
            }
            Ok(())
        })
    }
}

impl Canonical for PilotReport {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("schema", "frob.augur.pad-relaxation-truth/1")?;
            self.write_results(o)?;
            o.int53("grid_points_per_axis", GRID_POINTS as i64)?;
            o.str("margin_tolerance_n", "0.001")?;
            o.str("enclosure_target_gap_n", "0.0005")?;
            o.str("reading_tolerance", "0.0001")?;
            o.str("read_error", "0.02")?;
            o.str("q_box", "[0.18,0.22]")?;
            o.str("tau_box_s", "[0.9,1.1]")?;
            o.object("nominal_loads_n", |n| {
                n.str("compact", &decimal(self.nominal.compact_n))?;
                n.str("broad_v", &decimal(self.nominal.broad_v_n))?;
                n.str("broad_p", &decimal(self.nominal.broad_p_n))?;
                n.str("broad_c", &decimal(self.nominal.broad_c_n))?;
                n.str("broad_d", &decimal(self.nominal.broad_d_n))
            })?;
            o.array("probes", |a| {
                for p in &self.probes {
                    a.push_term(p)?;
                }
                Ok(())
            })
        })
    }
}

struct Receipt<'a> {
    report: &'a PilotReport,
    truth_blake3: &'a str,
}

impl Canonical for Receipt<'_> {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("schema", "frob.gauntlet.pilot-receipt.shared-nuisance/1")?;
            o.str("site", "host")?;
            o.str("truth_blake3", &format!("blake3:{}", self.truth_blake3))?;
            self.report.write_results(o)
        })
    }
}

fn artifact(value: &impl Canonical) -> (String, String) {
    let body = format!(
        "{}\n",
        canon::to_canonical(value)
            .expect("valid pilot document")
            .as_str()
    );
    let digest = hash_blob(body.as_bytes()).to_hex();
    (body, digest)
}

pub fn render_truth_json(report: &PilotReport) -> (String, String) {
    artifact(report)
}

pub fn render_receipt_json(report: &PilotReport, truth_blake3: &str) -> (String, String) {
    artifact(&Receipt {
        report,
        truth_blake3,
    })
}

pub fn render_report_markdown(
    r: &PilotReport,
    truth_blake3: &str,
    truth_sha256: &str,
    receipt_blake3: &str,
) -> String {
    let mut md = format!(
        "# Shared nuisance parameters and the four-law probe\n\n\
         **{}** for [{PILOT_ID}](PILOT-NUISANCE-01.md), {BEAD_ID}, {INTEGRATED_GATE} pilot reading.\n\n\
         The modeled exposure-time ceiling was fixed at **5/3** against direct measurement \
         (1.25 s versus 0.75 s) and **1** against an expert given the same four laws.\n\n\
         The falsifier holds if a margin misses by more than 0.001 N or a reading or gap by \
         more than 0.0001, an enclosure contradicts the grid, any dwell up to 1/4 s \
         separates the two decisions, or any of the three probes scores below 900/900.\n\n",
        r.verdict
    );
    if let Some(error) = &r.first_diff {
        let _ = writeln!(md, "First difference — {error}.\n");
    }
    let _ = writeln!(md, "## KA-978 — margins in newtons\n");
    let _ = writeln!(
        md,
        "The {GRID_POINTS} × {GRID_POINTS} grid shares q and τ within a trial. \
        The independent column lets the pads take opposite extremes. Bounds are rounded outward.\n"
    );
    let _ = writeln!(
        md,
        "| Law | Shared min | At (q, τ in s) | Shared max | Shared bounds | Independent min | Independent bounds |"
    );
    let _ = writeln!(md, "| --- | ---: | --- | ---: | --- | ---: | --- |");
    for m in &r.margins {
        let _ = writeln!(
            md,
            "| {} | {:.6} | ({:.4}, {:.4}) | {:.6} | [{}, {}] | {:.6} | [{}, {}] |",
            m.law.as_str(),
            m.shared_grid_min_n,
            m.shared_grid_min_q,
            m.shared_grid_min_tau_s,
            m.shared_grid_max_n,
            lower(m.shared_enclosure_lo_n),
            upper(m.shared_enclosure_hi_n),
            m.independent_grid_min_n,
            lower(m.independent_enclosure_lo_n),
            upper(m.independent_enclosure_hi_n)
        );
    }
    let _ = writeln!(
        md,
        "\nAgreement with Appendix K (D at least 4.07 N shared, −0.0776 N independent) is **{}**.\n",
        r.prior_d_enclosure_consistent
    );
    let _ = writeln!(md, "## KA-979 — least-cost separating probes\n");
    let _ = writeln!(
        md,
        "The gap includes ±0.02 on each opposing envelope of one observation. \
        {} candidates at or below 1/4 s separated P from D or the full opposing class.\n",
        r.short_dwell_separating_count
    );
    let _ = writeln!(
        md,
        "| Radius | Dwell (s) | Least P | Greatest V, C, D | Gap | Lower bound | Cost (s) |"
    );
    let _ = writeln!(md, "| --- | ---: | ---: | ---: | ---: | ---: | ---: |");
    for p in r.cheapest() {
        let _ = writeln!(
            md,
            "| {} | {} | {:.6} | {:.6} | {:.6} | {} | {} |",
            fmt_rat(p.r_rat),
            fmt_rat(p.t_rat),
            p.p_min,
            p.vcd_max,
            p.gap_after_errors,
            lower(p.enclosure_gap_after_errors),
            p.cost_s
        );
    }
    if let Some(p) = r.selected_probe {
        let _ = writeln!(
            md,
            "\nLargest gap at minimum cost selects r = {} at {} s.\n",
            fmt_rat(p.r_rat),
            fmt_rat(p.t_rat)
        );
    }
    let _ = writeln!(md, "## Correct decisions out of 225 trials per law\n");
    let _ = writeln!(
        md,
        "| Schedule | V | P | C | D | D wrong | D refusals | All laws |"
    );
    let _ = writeln!(
        md,
        "| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |"
    );
    for t in &r.tallies {
        let _ = writeln!(
            md,
            "| {} | {} | {} | {} | {} | {} | {} | {}/{} |",
            t.label,
            t.v_correct,
            t.p_correct,
            t.c_correct,
            t.d_correct,
            t.d_wrong,
            t.d_refusal,
            t.correct_total,
            t.total_cases
        );
    }
    let _ = writeln!(
        md,
        "\nBD-043's PILOT-PT-03 gives 675/675 in class and 0/225 on withheld D \
        at r = 2 and 1/8 s (KA-639 and CX-279). Direct measurement uses both noisy readings.\n"
    );
    let _ = writeln!(md, "## Negative controls\n");
    for c in &r.controls {
        let _ = writeln!(
            md,
            "- {} caught = {}. {}",
            c.plant.as_str(),
            c.caught,
            c.detail
        );
    }
    let _ = writeln!(md, "\n## Scope and provenance\n");
    let _ = writeln!(
        md,
        "This synthetic fixture cannot establish physical performance. \
        A fifth law can reverse the decision. The frozen protocol identifies the earlier \
        exploratory Python and Rust evaluations. The compiled Rust example produced the reported values.\n"
    );
    let _ = writeln!(md, "- Protocol `{}`", r.protocol_blake3);
    let _ = writeln!(
        md,
        "- Truth `{TRUTH_PATH}` (`blake3:{truth_blake3}`, `sha256:{truth_sha256}`)"
    );
    let _ = writeln!(md, "- Receipt `receipts/pilots/{receipt_blake3}.json`");
    md
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn predictions_depend_on_shared_bounds_and_truth_on_trial_loads() {
        let cfg = ModelConfig::default();
        let mut rows = compute_margin_table(&cfg, Mutant::None).unwrap();
        let d = rows.iter_mut().find(|m| m.law == Law::D).unwrap();
        d.shared_enclosure_lo_n = d.independent_enclosure_lo_n;
        let uncertain = Classifier::new(&cfg, Mutant::None, &rows, 3.0, 0.5, true);
        let tally = enumerate_cases(&cfg, "unshared-d", (3, 1), (1, 2), Some(uncertain));
        assert_eq!(tally.d_correct, 0);
        assert_eq!(tally.d_refusal, 225);
        assert_eq!(tally.d_wrong, 0);
        assert_eq!(tally.p_correct, 225);

        let reversed = Classifier(vec![(Iv::new(-1.0, 2.0), Decision::Broad)]);
        let tally = enumerate_cases(&cfg, "all-broad", (3, 1), (1, 2), Some(reversed));
        assert_eq!(
            (tally.p_correct, tally.d_wrong, tally.correct_total),
            (225, 225, 225)
        );
    }

    #[test]
    fn printed_bounds_keep_their_direction_and_raw_bits_are_bound() {
        for x in [-15.0751401, -0.0776246537, 0.0, 0.2835726911, 4.724] {
            let lo = lower(x).parse::<f64>().unwrap();
            let hi = upper(x).parse::<f64>().unwrap();
            assert!(lo <= x && x <= hi && hi - lo <= 2.1e-9);
        }
        let mut report = run_pilot(&ModelConfig::default(), Mutant::None, "blake3:test").unwrap();
        let digest = report.enclosure_digest();
        let m = &mut report.margins[0];
        m.shared_enclosure_lo_n = m.shared_enclosure_lo_n.next_down();
        assert_ne!(report.enclosure_digest(), digest);
    }

    #[test]
    fn numerical_and_structural_differences_are_named_separately() {
        let mut report = run_pilot(&ModelConfig::default(), Mutant::None, "blake3:test").unwrap();
        report.margins[0].shared_grid_min_n += 0.002;
        let (verdict, detail) = check_result(&report).unwrap_err();
        assert_eq!(verdict, "differs");
        assert!(detail.contains("V shared grid minimum") && detail.contains("4.4994"));
        report.margins[0].shared_grid_min_n -= 0.002;
        report.tallies[0].correct_total -= 1;
        let (verdict, detail) = check_result(&report).unwrap_err();
        assert_eq!(verdict, "falsifier-holds");
        assert!(detail.contains("899/900"));
    }
}
