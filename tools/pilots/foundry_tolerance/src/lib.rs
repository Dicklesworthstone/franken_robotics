#![deny(unsafe_code)]

//! Standalone pilot computation for `PILOT-FOUNDRY-01` (`N31b-08`, §31.11, §31.19, `KILL-TOLERANCE`).
//!
//! Runs directly against sibling `fs-toleralloc`, `fs-math::det`, and `fs-blake3` from
//! `../frankensim` with zero product crate changes. Every transcendental routes through
//! `fs_math::det` for bit-identical cross-ISA determinism.

use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use fs_math::det;
use fs_toleralloc::{
    Action, Allocation, ColorRank, Feature, RobustnessVerdict, ScalarIssue, ToleranceError,
    allocate, gdt_report, robustness_check, variance_budget,
};

/// Repository-relative path to the frozen protocol committed in `ca281216`.
pub const PROTOCOL_PATH: &str = "docs/pilots/foundry-tolerance.md";

/// BLAKE3 digest of `docs/pilots/foundry-tolerance.md` frozen before execution.
pub const PROTOCOL_BLAKE3: &str =
    "19a7519b8f10a109ff69eb9e13fe81dadbc947fd32e067c0a7483264c9bdda54";

/// Pinned sibling revision of `frankensim` supplying `fs-toleralloc`.
pub const SIBLING_PIN: &str = "frankensim@efa657c166071826221ebf8936254fd28947fca7";

/// Eight toleranced features of the planar Grashof crank-rocker four-bar linkage.
pub const FEATURE_NAMES: [&str; 8] = ["L1", "L2", "L3", "L4", "x_O4", "y_O4", "cx", "cy"];

/// Exact rational nominal dimensions in metres:
/// `(L1, L2, L3, L4, x_O4, y_O4, cx, cy)`.
pub const NOMINAL_PARAMS: [f64; 8] = [0.120, 0.035, 0.110, 0.095, 0.0, 0.0, 0.060, 0.035];

/// Five registered crank angles spanning the working stroke [deg].
pub const CRANK_ANGLES_DEG: [f64; 5] = [40.0, 60.0, 80.0, 100.0, 120.0];

/// Registered exact rational measurement unit direction `(3/5, 4/5)`.
pub const MEASURE_DIR: [f64; 2] = [0.6, 0.8];

/// Registered specification half-width `M = 300 um` in metres.
pub const SPEC_MARGIN_M: f64 = 3.0e-4;

/// Registered tolerance-to-sigma factor `k = 3`.
pub const K_SIGMA: f64 = 3.0;

/// Registered coverage target `p* = 0.9973`.
pub const TARGET_COVERAGE: f64 = 0.9973;

/// Registered held-out Monte Carlo sample count `N = 100,000`.
pub const MC_DRAWS: usize = 100_000;

/// Frozen held-out Monte Carlo seed (registered before allocation, never reused for controls).
pub const HELD_OUT_SEED: u64 = 0x4E33_3162_3038_0001;

/// Distinct control Monte Carlo seed for the near-singular potency control.
pub const CONTROL_SEED: u64 = 0x4E33_3162_3038_00FF;

/// One-sided 99% standard normal quantile `Phi^{-1}(0.99)`.
pub const Z_99_ONE_SIDED: f64 = 2.326_347_874_040_840_8;

/// `KILL-TOLERANCE` failing-feature share ceiling (`1/5 = 0.2`).
pub const MAX_FAILING_FEATURE_SHARE: f64 = 0.2;

/// Exact first-order dual number `(value, derivative)` for symbolic chain-rule differentiation.
#[derive(Debug, Clone, Copy)]
struct Dual {
    v: f64,
    d: f64,
}

impl Dual {
    const fn constant(v: f64) -> Self {
        Self { v, d: 0.0 }
    }

    const fn variable(v: f64) -> Self {
        Self { v, d: 1.0 }
    }

    fn add(self, rhs: Self) -> Self {
        Self {
            v: self.v + rhs.v,
            d: self.d + rhs.d,
        }
    }

    fn sub(self, rhs: Self) -> Self {
        Self {
            v: self.v - rhs.v,
            d: self.d - rhs.d,
        }
    }

    fn mul(self, rhs: Self) -> Self {
        Self {
            v: self.v * rhs.v,
            d: self.d * rhs.v + self.v * rhs.d,
        }
    }

    fn div(self, rhs: Self) -> Option<Self> {
        if rhs.v == 0.0 || !rhs.v.is_finite() {
            return None;
        }
        Some(Self {
            v: self.v / rhs.v,
            d: (self.d * rhs.v - self.v * rhs.d) / (rhs.v * rhs.v),
        })
    }

    fn sqrt(self) -> Option<Self> {
        if self.v <= 0.0 || !self.v.is_finite() {
            return None;
        }
        let s = det::sqrt(self.v);
        Some(Self {
            v: s,
            d: self.d / (2.0 * s),
        })
    }
}

/// Closed-form loop-closure solution at one crank angle.
#[derive(Debug, Clone, Copy)]
pub struct ClosureSolution {
    pub ax: f64,
    pub ay: f64,
    pub bx: f64,
    pub by: f64,
    pub px: f64,
    pub py: f64,
    pub q: f64,
    pub transmission_deg: f64,
    pub residual_l3: f64,
    pub residual_l4: f64,
}

/// Convert degrees to radians deterministically.
#[must_use]
pub fn deg_to_rad(deg: f64) -> f64 {
    deg * (std::f64::consts::PI / 180.0)
}

/// Solve planar four-bar loop closure in the open (elbow-up, `sigma = +1`) branch.
///
/// Returns `None` if link lengths are non-positive or the triangle `A-B-O4` cannot close.
#[must_use]
pub fn solve_closure(params: &[f64; 8], theta2_rad: f64, dir: [f64; 2]) -> Option<ClosureSolution> {
    let [l1, l2, l3, l4, x_o4, y_o4, cx, cy] = *params;
    if l2 <= 0.0 || l3 <= 0.0 || l4 <= 0.0 {
        return None;
    }
    let (sin_t, cos_t) = det::sin_cos(theta2_rad);
    let ax = l2 * cos_t;
    let ay = l2 * sin_t;
    let o4x = l1 + x_o4;
    let o4y = y_o4;
    let rx = o4x - ax;
    let ry = o4y - ay;
    let d2 = rx * rx + ry * ry;
    if d2 <= 0.0 || !d2.is_finite() {
        return None;
    }
    let d = det::sqrt(d2);
    let a_proj = (d2 + l3 * l3 - l4 * l4) / (2.0 * d);
    let h2 = l3 * l3 - a_proj * a_proj;
    if h2 <= 0.0 || !h2.is_finite() {
        return None;
    }
    let h = det::sqrt(h2);
    let ex = rx / d;
    let ey = ry / d;
    let bx = ax + a_proj * ex - h * ey;
    let by = ay + a_proj * ey + h * ex;
    let ux = (bx - ax) / l3;
    let uy = (by - ay) / l3;
    let px = ax + cx * ux - cy * uy;
    let py = ay + cx * uy + cy * ux;
    let q = px * dir[0] + py * dir[1];

    let cos_mu = ((l3 * l3 + l4 * l4 - d2) / (2.0 * l3 * l4)).clamp(-1.0, 1.0);
    let transmission_deg = det::acos(cos_mu) * (180.0 / std::f64::consts::PI);

    let ab_len = det::sqrt((bx - ax) * (bx - ax) + (by - ay) * (by - ay));
    let bo4_len = det::sqrt((bx - o4x) * (bx - o4x) + (by - o4y) * (by - o4y));
    Some(ClosureSolution {
        ax,
        ay,
        bx,
        by,
        px,
        py,
        q,
        transmission_deg,
        residual_l3: (ab_len - l3).abs(),
        residual_l4: (bo4_len - l4).abs(),
    })
}

/// Evaluate `q` and its exact symbolic partial derivative with respect to feature `var_idx`.
fn eval_qoi_dual(
    params: &[f64; 8],
    theta2_rad: f64,
    dir: [f64; 2],
    var_idx: usize,
) -> Option<Dual> {
    let mut p = [Dual::constant(0.0); 8];
    for i in 0..8 {
        p[i] = if i == var_idx {
            Dual::variable(params[i])
        } else {
            Dual::constant(params[i])
        };
    }
    let [l1, l2, l3, l4, x_o4, y_o4, cx, cy] = p;
    if l2.v <= 0.0 || l3.v <= 0.0 || l4.v <= 0.0 {
        return None;
    }
    let (sin_t, cos_t) = det::sin_cos(theta2_rad);
    let ax = l2.mul(Dual::constant(cos_t));
    let ay = l2.mul(Dual::constant(sin_t));
    let o4x = l1.add(x_o4);
    let o4y = y_o4;
    let rx = o4x.sub(ax);
    let ry = o4y.sub(ay);
    let d2 = rx.mul(rx).add(ry.mul(ry));
    let d = d2.sqrt()?;
    let two_d = d.mul(Dual::constant(2.0));
    let a_proj = d2.add(l3.mul(l3)).sub(l4.mul(l4)).div(two_d)?;
    let h2 = l3.mul(l3).sub(a_proj.mul(a_proj));
    let h = h2.sqrt()?;
    let ex = rx.div(d)?;
    let ey = ry.div(d)?;
    let bx = ax.add(a_proj.mul(ex)).sub(h.mul(ey));
    let by = ay.add(a_proj.mul(ey)).add(h.mul(ex));
    let ux = bx.sub(ax).div(l3)?;
    let uy = by.sub(ay).div(l3)?;
    let px = ax.add(cx.mul(ux)).sub(cy.mul(uy));
    let py = ay.add(cx.mul(uy)).add(cy.mul(ux));
    Some(
        px.mul(Dual::constant(dir[0]))
            .add(py.mul(Dual::constant(dir[1]))),
    )
}

/// Compute nominal `q` and exact symbolic sensitivities `dq / dx_i` for all 8 features.
#[must_use]
pub fn exact_sensitivities(
    params: &[f64; 8],
    theta2_rad: f64,
    dir: [f64; 2],
) -> Option<(f64, [f64; 8])> {
    let mut sens = [0.0; 8];
    let mut q_nom = 0.0;
    for (i, slot) in sens.iter_mut().enumerate() {
        let dual = eval_qoi_dual(params, theta2_rad, dir, i)?;
        if i == 0 {
            q_nom = dual.v;
        }
        *slot = dual.d;
    }
    Some((q_nom, sens))
}

/// Central finite-difference sensitivities at step `h` for independent verification.
#[must_use]
pub fn finite_difference_sensitivities(
    params: &[f64; 8],
    theta2_rad: f64,
    dir: [f64; 2],
    step: f64,
) -> Option<[f64; 8]> {
    let mut sens = [0.0; 8];
    for i in 0..8 {
        let mut pp = *params;
        let mut pm = *params;
        pp[i] += step;
        pm[i] -= step;
        let qp = solve_closure(&pp, theta2_rad, dir)?.q;
        let qm = solve_closure(&pm, theta2_rad, dir)?.q;
        sens[i] = (qp - qm) / (2.0 * step);
    }
    Some(sens)
}

/// One-sided 99% binomial tolerance lower bound for `N` draws at nominal target `p_star`.
#[must_use]
pub fn binomial_tolerance_threshold(p_star: f64, draws: usize) -> f64 {
    let n = draws as f64;
    p_star - Z_99_ONE_SIDED * det::sqrt(p_star * (1.0 - p_star) / n)
}

/// Results for the two comparison arms at a governing sensitivity vector.
#[derive(Debug, Clone)]
pub struct TwoArms {
    pub variance_budget: f64,
    pub allocation: Allocation,
    pub allocated_tolerances_m: Vec<f64>,
    pub equal_tolerance_m: f64,
    pub equal_total_cost: f64,
    pub equal_achieved_variance: f64,
    pub cost_ratio: f64,
    pub gdt_actions: Vec<Action>,
}

/// Compute Arm (a) via sibling `fs_toleralloc::variance_budget` + `fs_toleralloc::allocate`
/// and Arm (b) equal tolerances meeting the exact same variance budget.
pub fn compute_two_arms(
    names: &[&str],
    sensitivities: &[f64],
    margin_m: f64,
    target_coverage: f64,
    k: f64,
) -> Result<TwoArms, ToleranceError> {
    let budget = variance_budget(margin_m, target_coverage)?;
    compute_two_arms_with_budget(names, sensitivities, budget, k)
}

/// Same as [`compute_two_arms`], accepting an explicit variance budget `B`.
pub fn compute_two_arms_with_budget(
    names: &[&str],
    sensitivities: &[f64],
    budget: f64,
    k: f64,
) -> Result<TwoArms, ToleranceError> {
    let sum_s2: f64 = sensitivities.iter().map(|s| s * s).sum();
    let equal_tolerance_m = k * det::sqrt(budget / sum_s2);
    let features: Vec<Feature> = names
        .iter()
        .zip(sensitivities.iter())
        .map(|(name, &s)| Feature {
            name: (*name).to_owned(),
            sensitivity: s.abs(),
            sensitivity_color: ColorRank::Verified,
            cost_coeff: 1.0,
            baseline_tolerance: equal_tolerance_m,
        })
        .collect();
    let allocation = allocate(&features, budget, k)?;
    let suggestions = gdt_report(&allocation)?;
    let gdt_actions = suggestions.iter().map(|s| s.action).collect();
    let allocated_tolerances_m: Vec<f64> = allocation.items.iter().map(|it| it.tolerance).collect();
    let equal_total_cost = (names.len() as f64) / equal_tolerance_m;
    let equal_achieved_variance: f64 = sensitivities
        .iter()
        .map(|s| {
            let term = s * (equal_tolerance_m / k);
            term * term
        })
        .sum();
    let cost_ratio = allocation.total_cost / equal_total_cost;
    Ok(TwoArms {
        variance_budget: budget,
        allocation,
        allocated_tolerances_m,
        equal_tolerance_m,
        equal_total_cost,
        equal_achieved_variance,
        cost_ratio,
        gdt_actions,
    })
}

/// Result of the `N31a-33` / `N31b-08` step-4 band-extreme linearization check for one angle.
#[derive(Debug, Clone)]
pub struct BandExtremeAngleResult {
    pub single_extreme_failures: usize,
    pub corner_failures: usize,
    pub corners_checked: usize,
    pub max_discrepancy_m: f64,
    pub max_linear_corner_m: f64,
    pub failed_features: Vec<bool>,
    pub corner_qois: Vec<f64>,
}

/// Exact `N31a-33` step-2 / `N31b-08` step-4 band-extreme linearization check and attribution rule.
///
/// `eval_qoi(delta)` returns `Some(q(x_nom + delta))` or `None` if closure fails.
/// Requires `n <= 12` so all `2^n` corners are enumerated exhaustively.
pub fn band_extreme_check_angle<F>(
    tolerances: &[f64],
    sensitivities: &[f64],
    q_nom: f64,
    margin: f64,
    mut eval_qoi: F,
) -> BandExtremeAngleResult
where
    F: FnMut(&[f64]) -> Option<f64>,
{
    let n = tolerances.len();
    assert_eq!(n, sensitivities.len());
    assert!(n <= 12, "exhaustive corner check requires n <= 12");
    let lin_limit = 0.1 * margin;

    let mut failed_features = vec![false; n];
    let mut single_extreme_failures = 0usize;
    let mut max_discrepancy_m = 0.0_f64;

    let discrepancy = |delta: &[f64], eval: &mut F| -> (f64, Option<f64>) {
        let lin: f64 = sensitivities
            .iter()
            .zip(delta.iter())
            .map(|(s, d)| s * d)
            .sum();
        match eval(delta) {
            Some(q) if q.is_finite() => ((q - q_nom - lin).abs(), Some(q)),
            _ => (f64::INFINITY, None),
        }
    };

    // 1. Single-feature extremes (+/- t_i, all other deviations 0).
    let mut delta = vec![0.0_f64; n];
    for i in 0..n {
        for sign in [-1.0_f64, 1.0_f64] {
            delta[i] = sign * tolerances[i];
            let (disc, _) = discrepancy(&delta, &mut eval_qoi);
            if disc.is_finite() {
                max_discrepancy_m = max_discrepancy_m.max(disc);
            } else {
                max_discrepancy_m = f64::INFINITY;
            }
            if !disc.is_finite() || disc > lin_limit {
                single_extreme_failures += 1;
                failed_features[i] = true;
            }
            delta[i] = 0.0;
        }
    }

    // 2. All 2^n corners of the tolerance box.
    let total_corners = 1usize << n;
    let mut corner_failures = 0usize;
    let mut max_linear_corner_m = 0.0_f64;
    let mut corner_qois = Vec::with_capacity(total_corners);

    for mask in 0..total_corners {
        let mut corner = vec![0.0_f64; n];
        let mut lin_sum = 0.0_f64;
        for i in 0..n {
            let sgn = if (mask >> i) & 1 == 1 { 1.0 } else { -1.0 };
            corner[i] = sgn * tolerances[i];
            lin_sum += sensitivities[i] * corner[i];
        }
        max_linear_corner_m = max_linear_corner_m.max(lin_sum.abs());
        let (disc, q_opt) = discrepancy(&corner, &mut eval_qoi);
        if let Some(q) = q_opt {
            corner_qois.push(q);
        }
        if disc.is_finite() {
            max_discrepancy_m = max_discrepancy_m.max(disc);
        } else {
            max_discrepancy_m = f64::INFINITY;
        }
        if !disc.is_finite() || disc > lin_limit {
            corner_failures += 1;
            // Attribution pass 1: single features whose return to nominal lowers d <= 0.1*M.
            let mut single_attr = Vec::new();
            for i in 0..n {
                let saved = corner[i];
                corner[i] = 0.0;
                let (d_ret, _) = discrepancy(&corner, &mut eval_qoi);
                corner[i] = saved;
                if d_ret <= lin_limit {
                    single_attr.push(i);
                }
            }
            if !single_attr.is_empty() {
                for i in single_attr {
                    failed_features[i] = true;
                }
            } else {
                // Attribution pass 2: greedy smallest subset by largest discrepancy reduction.
                let mut cur = corner;
                let mut remaining: Vec<usize> = (0..n).collect();
                let mut cur_disc = disc;
                while (!cur_disc.is_finite() || cur_disc > lin_limit) && !remaining.is_empty() {
                    let mut best_pos = 0usize;
                    let mut best_disc = f64::INFINITY;
                    for (pos, &idx) in remaining.iter().enumerate() {
                        let saved = cur[idx];
                        cur[idx] = 0.0;
                        let (cand_disc, _) = discrepancy(&cur, &mut eval_qoi);
                        cur[idx] = saved;
                        if cand_disc < best_disc {
                            best_disc = cand_disc;
                            best_pos = pos;
                        }
                    }
                    let chosen = remaining.remove(best_pos);
                    cur[chosen] = 0.0;
                    failed_features[chosen] = true;
                    cur_disc = best_disc;
                }
            }
        }
    }

    BandExtremeAngleResult {
        single_extreme_failures,
        corner_failures,
        corners_checked: total_corners,
        max_discrepancy_m,
        max_linear_corner_m,
        failed_features,
        corner_qois,
    }
}

/// Deterministic `SplitMix64` PRNG + Box-Muller standard normal sampler routed through `fs_math::det`.
#[derive(Debug, Clone)]
pub struct DeterministicRng {
    state: u64,
    spare: Option<f64>,
}

impl DeterministicRng {
    #[must_use]
    pub const fn new(seed: u64) -> Self {
        Self {
            state: seed,
            spare: None,
        }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in `(0, 1]` using top 53 bits, strictly positive so `ln(u1)` is always finite.
    fn next_unit_open_zero(&mut self) -> f64 {
        let bits = self.next_u64() >> 11; // 53 bits in [0, 2^53 - 1]
        ((bits as f64) + 0.5) * (1.0 / ((1u64 << 53) as f64))
    }

    /// Standard normal draw via Box-Muller using deterministic `fs_math::det::{ln, sqrt, sin_cos}`.
    pub fn next_standard_normal(&mut self) -> f64 {
        if let Some(z) = self.spare.take() {
            return z;
        }
        let u1 = self.next_unit_open_zero();
        let u2 = self.next_unit_open_zero();
        let r = det::sqrt(-2.0 * det::ln(u1));
        let (s, c) = det::sin_cos(2.0 * std::f64::consts::PI * u2);
        self.spare = Some(r * s);
        r * c
    }
}

/// Held-out Monte Carlo coverage summary.
#[derive(Debug, Clone)]
pub struct MonteCarloResult {
    pub seed: u64,
    pub draws: usize,
    pub in_spec: usize,
    pub closure_failures: usize,
    pub coverage: f64,
    pub ci99_lower: f64,
    pub ci99_upper: f64,
    pub per_angle_coverage: Vec<f64>,
    pub max_abs_error_m: f64,
}

/// Fixed kinematic and specification setup for held-out Monte Carlo evaluation.
#[derive(Debug, Clone, Copy)]
pub struct MonteCarloSpec<'a> {
    pub nominal: &'a [f64; 8],
    pub angles_rad: &'a [f64],
    pub q_nominals: &'a [f64],
    pub dir: [f64; 2],
    pub margin_m: f64,
    pub k: f64,
}

/// Run deterministic held-out Monte Carlo across all given crank angles.
///
/// Refuses if `seed` appears in `forbidden_seeds` (`seed-reused` negative control).
pub fn run_monte_carlo(
    spec: &MonteCarloSpec<'_>,
    tolerances_m: &[f64; 8],
    draws: usize,
    seed: u64,
    forbidden_seeds: &[u64],
) -> Result<MonteCarloResult, String> {
    if forbidden_seeds.contains(&seed) {
        return Err(format!(
            "seed-reused: Monte Carlo seed 0x{seed:016X} matches a forbidden tuning/control seed"
        ));
    }
    let mut rng = DeterministicRng::new(seed);
    let sigmas = tolerances_m.map(|t| t / spec.k);
    let mut in_spec = 0usize;
    let mut closure_failures = 0usize;
    let mut per_angle_in_spec = vec![0usize; spec.angles_rad.len()];
    let mut max_abs_error_m = 0.0_f64;

    for _ in 0..draws {
        let mut p = *spec.nominal;
        for i in 0..8 {
            p[i] += sigmas[i] * rng.next_standard_normal();
        }
        let mut all_ok = true;
        let mut draw_closed = true;
        for (a_idx, (&theta, &q0)) in spec
            .angles_rad
            .iter()
            .zip(spec.q_nominals.iter())
            .enumerate()
        {
            match solve_closure(&p, theta, spec.dir) {
                Some(sol) => {
                    let err = (sol.q - q0).abs();
                    if err > max_abs_error_m {
                        max_abs_error_m = err;
                    }
                    if err <= spec.margin_m {
                        per_angle_in_spec[a_idx] += 1;
                    } else {
                        all_ok = false;
                    }
                }
                None => {
                    draw_closed = false;
                    all_ok = false;
                }
            }
        }
        if !draw_closed {
            closure_failures += 1;
        }
        if all_ok {
            in_spec += 1;
        }
    }

    let n = draws as f64;
    let coverage = (in_spec as f64) / n;
    // Two-sided 99% Wilson score interval (z = 2.5758293035489004).
    let z = 2.575_829_303_548_900_4_f64;
    let z2 = z * z;
    let denom = 1.0 + z2 / n;
    let center = (coverage + z2 / (2.0 * n)) / denom;
    let half = (z / denom) * det::sqrt(coverage * (1.0 - coverage) / n + z2 / (4.0 * n * n));
    let ci99_lower = (center - half).clamp(0.0, 1.0);
    let ci99_upper = (center + half).clamp(0.0, 1.0);
    let per_angle_coverage = per_angle_in_spec
        .into_iter()
        .map(|c| (c as f64) / n)
        .collect();

    Ok(MonteCarloResult {
        seed,
        draws,
        in_spec,
        closure_failures,
        coverage,
        ci99_lower,
        ci99_upper,
        per_angle_coverage,
        max_abs_error_m,
    })
}

/// Complete pilot report emitted as deterministic compact JSON.
#[derive(Debug, Clone)]
pub struct PilotReport {
    pub protocol_path: String,
    pub protocol_blake3: String,
    pub sibling_pin: String,
    pub held_out_seed: u64,
    pub control_seed: u64,
    pub draws: usize,
    pub spec_margin_um: f64,
    pub target_coverage: f64,
    pub coverage_threshold: f64,
    pub governing_angle_idx: usize,
    pub governing_angle_deg: f64,
    pub transmission_angles_deg: [f64; 5],
    pub sensitivities_per_angle: [[f64; 8]; 5],
    pub tolerances_allocated_um: [f64; 8],
    pub tolerances_equal_um: [f64; 8],
    pub allocated_total_cost: f64,
    pub equal_total_cost: f64,
    pub cost_ratio: f64,
    pub corner_failures_per_angle: [usize; 5],
    pub total_corner_failures: usize,
    pub single_extreme_failures_total: usize,
    pub max_band_discrepancy_um: f64,
    pub failed_features: Vec<String>,
    pub failing_feature_share: f64,
    pub sibling_robustness_confirmed: bool,
    pub sibling_robustness_max_dev_um: f64,
    pub coverage_allocated: MonteCarloResult,
    pub coverage_equal: MonteCarloResult,
    pub worked_t1_um: f64,
    pub worked_t2_um: f64,
    pub worked_cost_ratio: f64,
    pub worked_ok: bool,
    pub potency_transmission_deg: f64,
    pub potency_coverage: f64,
    pub potency_closure_failures: usize,
    pub potency_failed_coverage: bool,
    pub null_met_coverage: bool,
    pub zero_sensitivity_refused: bool,
    pub seed_reuse_refused: bool,
    pub verdict: String,
    pub consequence: String,
}

/// Verify the protocol file on disk matches the frozen pre-registration BLAKE3 digest.
pub fn verify_protocol_hash(protocol_file: &Path) -> Result<String, String> {
    let bytes = fs::read(protocol_file)
        .map_err(|e| format!("failed to read protocol {}: {e}", protocol_file.display()))?;
    let actual = fs_blake3::hash_bytes(&bytes).to_hex();
    if actual != PROTOCOL_BLAKE3 {
        return Err(format!(
            "protocol-edited-after-registration: {} hashes to blake3:{actual}, expected blake3:{PROTOCOL_BLAKE3}",
            protocol_file.display()
        ));
    }
    Ok(actual)
}

/// Run the entire registered `PILOT-FOUNDRY-01` experiment and all controls.
pub fn run_registered_pilot(
    protocol_file: &Path,
    held_out_seed: u64,
    forbidden_seeds: &[u64],
) -> Result<PilotReport, String> {
    let protocol_blake3 = verify_protocol_hash(protocol_file)?;
    if forbidden_seeds.contains(&held_out_seed) || held_out_seed == CONTROL_SEED {
        return Err(format!(
            "seed-reused: held-out seed 0x{held_out_seed:016X} conflicts with a control/tuning seed"
        ));
    }

    let angles_rad = CRANK_ANGLES_DEG.map(deg_to_rad);
    let mut transmission_angles_deg = [0.0; 5];
    let mut q_nominals = [0.0; 5];
    let mut sensitivities_per_angle = [[0.0; 8]; 5];
    let mut norms = [0.0; 5];

    for (idx, &theta) in angles_rad.iter().enumerate() {
        let sol = solve_closure(&NOMINAL_PARAMS, theta, MEASURE_DIR)
            .ok_or_else(|| format!("nominal closure failed at angle {}", CRANK_ANGLES_DEG[idx]))?;
        transmission_angles_deg[idx] = sol.transmission_deg;
        let (q0, sens) = exact_sensitivities(&NOMINAL_PARAMS, theta, MEASURE_DIR)
            .ok_or_else(|| format!("sensitivity failed at angle {}", CRANK_ANGLES_DEG[idx]))?;
        q_nominals[idx] = q0;
        sensitivities_per_angle[idx] = sens;
        norms[idx] = det::sqrt(sens.iter().map(|s| s * s).sum::<f64>());
    }

    // Worst of the five angles: largest L2 sensitivity norm (largest equal-tolerance variance).
    let mut governing_angle_idx = 0usize;
    for idx in 1..5 {
        if norms[idx] > norms[governing_angle_idx] {
            governing_angle_idx = idx;
        }
    }
    let gov_sens = sensitivities_per_angle[governing_angle_idx];
    let arms = compute_two_arms(
        &FEATURE_NAMES,
        &gov_sens,
        SPEC_MARGIN_M,
        TARGET_COVERAGE,
        K_SIGMA,
    )
    .map_err(|e| format!("fs_toleralloc failed on registered linkage: {e:?}"))?;

    let mut tol_alloc = [0.0; 8];
    tol_alloc.copy_from_slice(&arms.allocated_tolerances_m[..8]);
    let tol_eq = [arms.equal_tolerance_m; 8];

    // Band-extreme check across all 5 crank angles (256 corners per angle).
    let mut corner_failures_per_angle = [0usize; 5];
    let mut total_corner_failures = 0usize;
    let mut single_extreme_failures_total = 0usize;
    let mut max_band_discrepancy_m = 0.0_f64;
    let mut any_failed = [false; 8];
    let mut gov_robustness: Option<RobustnessVerdict> = None;

    for idx in 0..5 {
        let theta = angles_rad[idx];
        let q0 = q_nominals[idx];
        let sens = sensitivities_per_angle[idx];
        let res = band_extreme_check_angle(&tol_alloc, &sens, q0, SPEC_MARGIN_M, |delta| {
            let mut p = NOMINAL_PARAMS;
            for i in 0..8 {
                p[i] += delta[i];
            }
            solve_closure(&p, theta, MEASURE_DIR).map(|s| s.q)
        });
        corner_failures_per_angle[idx] = res.corner_failures;
        total_corner_failures += res.corner_failures;
        single_extreme_failures_total += res.single_extreme_failures;
        if res.max_discrepancy_m > max_band_discrepancy_m {
            max_band_discrepancy_m = res.max_discrepancy_m;
        }
        for i in 0..8 {
            if res.failed_features[i] {
                any_failed[i] = true;
            }
        }
        if idx == governing_angle_idx {
            let rv = robustness_check(&arms.allocation, &res.corner_qois, q0, K_SIGMA, 0.1)
                .map_err(|e| format!("sibling robustness_check failed: {e:?}"))?;
            gov_robustness = Some(rv);
        }
    }
    let gov_rv = gov_robustness.ok_or_else(|| "missing governing robustness check".to_owned())?;
    let failed_features: Vec<String> = FEATURE_NAMES
        .iter()
        .enumerate()
        .filter_map(|(i, name)| any_failed[i].then_some((*name).to_owned()))
        .collect();
    let failing_feature_share = (failed_features.len() as f64) / 8.0;

    // Held-out Monte Carlo for both arms (same held-out seed for paired comparison;
    // forbidden list prevents reuse of CONTROL_SEED or any tuning seed).
    let mut forbid = forbidden_seeds.to_vec();
    forbid.push(CONTROL_SEED);
    let nominal_spec = MonteCarloSpec {
        nominal: &NOMINAL_PARAMS,
        angles_rad: &angles_rad,
        q_nominals: &q_nominals,
        dir: MEASURE_DIR,
        margin_m: SPEC_MARGIN_M,
        k: K_SIGMA,
    };
    let coverage_allocated =
        run_monte_carlo(&nominal_spec, &tol_alloc, MC_DRAWS, held_out_seed, &forbid)?;
    let coverage_equal = run_monte_carlo(&nominal_spec, &tol_eq, MC_DRAWS, held_out_seed, &forbid)?;

    let coverage_threshold = binomial_tolerance_threshold(TARGET_COVERAGE, MC_DRAWS);

    // Control 1: Known answer — two-feature worked case (sensitivities 1 and 4, sqrt(B) = 10 um).
    let worked = compute_two_arms_with_budget(&["f1", "f2"], &[1.0, 4.0], 1.0e-10, 3.0)
        .map_err(|e| format!("worked case failed: {e:?}"))?;
    let worked_t1_um = worked.allocated_tolerances_m[0] * 1.0e6;
    let worked_t2_um = worked.allocated_tolerances_m[1] * 1.0e6;
    let worked_cost_ratio = worked.cost_ratio;
    let worked_ok = (worked_t1_um - 15.990_412).abs() < 1.0e-5
        && (worked_t2_um - 6.345_799).abs() < 1.0e-5
        && (worked_cost_ratio - 0.800_812).abs() < 1.0e-4;

    // Control 2: Potency — near-singular four-bar linkage at transmission angle 10 degrees.
    // Keep L3 = 0.110, L4 = 0.095; solve d_10 so cos(10 deg) = (L3^2 + L4^2 - d_10^2)/(2 L3 L4),
    // placed at crank angle theta2 = 0 with L1 = L2 + d_10 (exact transmission angle 10.0 deg).
    let (sin10, cos10) = det::sin_cos(deg_to_rad(10.0));
    let _ = sin10;
    let l3 = 0.110_f64;
    let l4 = 0.095_f64;
    let d_10 = det::sqrt(l3 * l3 + l4 * l4 - 2.0 * l3 * l4 * cos10);
    let pot_params = [0.035 + d_10, 0.035, l3, l4, 0.0, 0.0, 0.060, 0.035];
    // Evaluate near toggle across 5 tightly spaced angles around 0 deg where mu ~ 10 deg,
    // with margin 15 mm so the allocated tolerance box decisively crosses the inner toggle
    // singularity (closure failures and coverage ~0.977 << 0.99692).
    let pot_angles = [-2.0_f64, -1.0, 0.0, 1.0, 2.0].map(deg_to_rad);
    let pot_margin = 15.0e-3;
    let mut pot_q0 = [0.0; 5];
    let mut pot_sens = [[0.0; 8]; 5];
    let mut pot_worst = 0usize;
    let mut pot_worst_norm = 0.0_f64;
    for idx in 0..5 {
        let (q0, s) = exact_sensitivities(&pot_params, pot_angles[idx], MEASURE_DIR)
            .ok_or_else(|| "potency linkage failed nominal closure".to_owned())?;
        pot_q0[idx] = q0;
        pot_sens[idx] = s;
        let norm = det::sqrt(s.iter().map(|v| v * v).sum::<f64>());
        if norm > pot_worst_norm {
            pot_worst_norm = norm;
            pot_worst = idx;
        }
    }
    let pot_sol_center = solve_closure(&pot_params, 0.0, MEASURE_DIR)
        .ok_or_else(|| "potency center closure failed".to_owned())?;
    let pot_arms = compute_two_arms(
        &FEATURE_NAMES,
        &pot_sens[pot_worst],
        pot_margin,
        TARGET_COVERAGE,
        K_SIGMA,
    )
    .map_err(|e| format!("potency allocation failed: {e:?}"))?;
    let mut pot_tol = [0.0; 8];
    pot_tol.copy_from_slice(&pot_arms.allocated_tolerances_m[..8]);
    let pot_spec = MonteCarloSpec {
        nominal: &pot_params,
        angles_rad: &pot_angles,
        q_nominals: &pot_q0,
        dir: MEASURE_DIR,
        margin_m: pot_margin,
        k: K_SIGMA,
    };
    let pot_mc = run_monte_carlo(
        &pot_spec,
        &pot_tol,
        MC_DRAWS,
        CONTROL_SEED,
        &[held_out_seed],
    )?;
    let potency_failed_coverage = pot_mc.coverage < coverage_threshold;

    // Control 3: Null — equal-tolerance arm on the registered non-singular linkage meets coverage.
    let null_met_coverage = coverage_equal.coverage >= coverage_threshold;

    // Control 4: Zero sensitivity — 9th symmetric quadratic feature (sensitivity = 0) is refused.
    let mut nine_features: Vec<Feature> = FEATURE_NAMES
        .iter()
        .zip(gov_sens.iter())
        .map(|(name, &s)| Feature {
            name: (*name).to_owned(),
            sensitivity: s.abs(),
            sensitivity_color: ColorRank::Verified,
            cost_coeff: 1.0,
            baseline_tolerance: arms.equal_tolerance_m,
        })
        .collect();
    nine_features.push(Feature {
        name: "symmetric_offset_x9".to_owned(),
        sensitivity: 0.0,
        sensitivity_color: ColorRank::Verified,
        cost_coeff: 1.0,
        baseline_tolerance: arms.equal_tolerance_m,
    });
    let zero_sensitivity_refused = matches!(
        allocate(&nine_features, arms.variance_budget, K_SIGMA),
        Err(ToleranceError::InvalidFeatureField {
            index: 8,
            field: "sensitivity",
            issue: ScalarIssue::NonPositive,
            ..
        })
    );

    // Control 5: Seed reuse refusal check.
    let seed_reuse_refused = run_monte_carlo(
        &nominal_spec,
        &tol_alloc,
        10,
        held_out_seed,
        &[held_out_seed],
    )
    .is_err();

    // Honest verdict strictly from registered falsifier + KILL-TOLERANCE one-fifth clause.
    let alloc_meets_coverage = coverage_allocated.coverage >= coverage_threshold;
    let band_within_fifth = failing_feature_share <= MAX_FAILING_FEATURE_SHARE;
    let (verdict, consequence) = if alloc_meets_coverage && band_within_fifth {
        (
            "falsifier-rejected".to_owned(),
            "positive pilot: sensitivity-driven allocation meets held-out 5-angle coverage target and stays within the 1/5 band-extreme share; proceed to WP-71 tolerance beads (N31a-31..N31a-33, BD-406) where spatial chains and correlated stacks are gated by GATE-FOUNDRY-08".to_owned(),
        )
    } else if !alloc_meets_coverage && !band_within_fifth {
        (
            "falsifier-holds".to_owned(),
            "negative pilot: allocated arm failed both held-out 5-angle coverage target and the 1/5 band-extreme feature share; fall back to worst-case boxes per interface (KILL-TOLERANCE)".to_owned(),
        )
    } else if !alloc_meets_coverage {
        (
            "falsifier-holds".to_owned(),
            "negative pilot: allocated arm fell below held-out 5-angle coverage target; fall back to worst-case boxes per interface (KILL-TOLERANCE)".to_owned(),
        )
    } else {
        (
            "falsifier-holds".to_owned(),
            "negative pilot: band-extreme linearization check failed on more than 1/5 of features; fall back to worst-case boxes per interface (KILL-TOLERANCE)".to_owned(),
        )
    };

    Ok(PilotReport {
        protocol_path: PROTOCOL_PATH.to_owned(),
        protocol_blake3,
        sibling_pin: SIBLING_PIN.to_owned(),
        held_out_seed,
        control_seed: CONTROL_SEED,
        draws: MC_DRAWS,
        spec_margin_um: SPEC_MARGIN_M * 1.0e6,
        target_coverage: TARGET_COVERAGE,
        coverage_threshold,
        governing_angle_idx,
        governing_angle_deg: CRANK_ANGLES_DEG[governing_angle_idx],
        transmission_angles_deg,
        sensitivities_per_angle,
        tolerances_allocated_um: tol_alloc.map(|t| t * 1.0e6),
        tolerances_equal_um: tol_eq.map(|t| t * 1.0e6),
        allocated_total_cost: arms.allocation.total_cost,
        equal_total_cost: arms.equal_total_cost,
        cost_ratio: arms.cost_ratio,
        corner_failures_per_angle,
        total_corner_failures,
        single_extreme_failures_total,
        max_band_discrepancy_um: max_band_discrepancy_m * 1.0e6,
        failed_features,
        failing_feature_share,
        sibling_robustness_confirmed: gov_rv.confirmed,
        sibling_robustness_max_dev_um: gov_rv.sampled_max_deviation * 1.0e6,
        coverage_allocated,
        coverage_equal,
        worked_t1_um,
        worked_t2_um,
        worked_cost_ratio,
        worked_ok,
        potency_transmission_deg: pot_sol_center.transmission_deg,
        potency_coverage: pot_mc.coverage,
        potency_closure_failures: pot_mc.closure_failures,
        potency_failed_coverage,
        null_met_coverage,
        zero_sensitivity_refused,
        seed_reuse_refused,
        verdict,
        consequence,
    })
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn fmt_f64_array(vals: &[f64], decimals: usize) -> String {
    let mut out = String::from("[");
    for (i, &v) in vals.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let _ = write!(out, "{v:.decimals$}");
    }
    out.push(']');
    out
}

fn fmt_usize_array(vals: &[usize]) -> String {
    let mut out = String::from("[");
    for (i, &v) in vals.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let _ = write!(out, "{v}");
    }
    out.push(']');
    out
}

fn fmt_str_array(vals: &[String]) -> String {
    let mut out = String::from("[");
    for (i, v) in vals.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&json_escape(v));
    }
    out.push(']');
    out
}

/// Serialize [`PilotReport`] as deterministic sorted-key compact UTF-8 JSON with trailing LF.
#[must_use]
pub fn report_to_canonical_json(r: &PilotReport) -> String {
    let mut sens_rows = String::from("[");
    for (i, row) in r.sensitivities_per_angle.iter().enumerate() {
        if i > 0 {
            sens_rows.push(',');
        }
        sens_rows.push_str(&fmt_f64_array(row, 12));
    }
    sens_rows.push(']');

    let mut out = String::with_capacity(2048);
    let _ = writeln!(
        out,
        "{{\
\"allocated_total_cost\":{:.6},\
\"consequence\":{},\
\"control_seed\":\"0x{:016X}\",\
\"controls\":{{\
\"known_answer_worked\":{{\"cost_ratio\":{:.6},\"ok\":{},\"t1_um\":{:.6},\"t2_um\":{:.6}}},\
\"null_equal_arm\":{{\"coverage\":{:.6},\"met_target\":{}}},\
\"potency_near_singular\":{{\"closure_failures\":{},\"coverage\":{:.6},\"failed_coverage\":{},\"transmission_deg\":{:.6}}},\
\"seed_reuse_refused\":{},\
\"zero_sensitivity_refused\":{}\
}},\
\"corner_failures\":{},\
\"corner_failures_per_angle\":{},\
\"cost_ratio\":{:.6},\
\"coverage_allocated\":{:.6},\
\"coverage_allocated_ci99\":[{:.6},{:.6}],\
\"coverage_allocated_closure_failures\":{},\
\"coverage_allocated_per_angle\":{},\
\"coverage_equal\":{:.6},\
\"coverage_equal_ci99\":[{:.6},{:.6}],\
\"coverage_equal_closure_failures\":{},\
\"coverage_equal_per_angle\":{},\
\"coverage_threshold\":{:.8},\
\"draws\":{},\
\"equal_total_cost\":{:.6},\
\"failed_features\":{},\
\"failing_feature_share\":{:.6},\
\"governing_angle_deg\":{:.1},\
\"governing_angle_idx\":{},\
\"held_out_seed\":\"0x{:016X}\",\
\"max_band_discrepancy_um\":{:.6},\
\"pilot_id\":\"PILOT-FOUNDRY-01\",\
\"protocol_blake3\":{},\
\"protocol_path\":{},\
\"sensitivities_per_angle\":{},\
\"sibling_pin\":{},\
\"sibling_robustness_confirmed\":{},\
\"sibling_robustness_max_dev_um\":{:.6},\
\"single_extreme_failures\":{},\
\"spec_margin_um\":{:.3},\
\"target_coverage\":{:.6},\
\"tolerances_allocated_um\":{},\
\"tolerances_equal_um\":{},\
\"transmission_angles_deg\":{},\
\"verdict\":{}\
}}",
        r.allocated_total_cost,
        json_escape(&r.consequence),
        r.control_seed,
        r.worked_cost_ratio,
        r.worked_ok,
        r.worked_t1_um,
        r.worked_t2_um,
        r.coverage_equal.coverage,
        r.null_met_coverage,
        r.potency_closure_failures,
        r.potency_coverage,
        r.potency_failed_coverage,
        r.potency_transmission_deg,
        r.seed_reuse_refused,
        r.zero_sensitivity_refused,
        r.total_corner_failures,
        fmt_usize_array(&r.corner_failures_per_angle),
        r.cost_ratio,
        r.coverage_allocated.coverage,
        r.coverage_allocated.ci99_lower,
        r.coverage_allocated.ci99_upper,
        r.coverage_allocated.closure_failures,
        fmt_f64_array(&r.coverage_allocated.per_angle_coverage, 6),
        r.coverage_equal.coverage,
        r.coverage_equal.ci99_lower,
        r.coverage_equal.ci99_upper,
        r.coverage_equal.closure_failures,
        fmt_f64_array(&r.coverage_equal.per_angle_coverage, 6),
        r.coverage_threshold,
        r.draws,
        r.equal_total_cost,
        fmt_str_array(&r.failed_features),
        r.failing_feature_share,
        r.governing_angle_deg,
        r.governing_angle_idx,
        r.held_out_seed,
        r.max_band_discrepancy_um,
        json_escape(&format!("blake3:{}", r.protocol_blake3)),
        json_escape(&r.protocol_path),
        sens_rows,
        json_escape(&r.sibling_pin),
        r.sibling_robustness_confirmed,
        r.sibling_robustness_max_dev_um,
        r.single_extreme_failures_total,
        r.spec_margin_um,
        r.target_coverage,
        fmt_f64_array(&r.tolerances_allocated_um, 6),
        fmt_f64_array(&r.tolerances_equal_um, 6),
        fmt_f64_array(&r.transmission_angles_deg, 6),
        json_escape(&r.verdict),
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four_bar_closure_solves() {
        for &deg in &CRANK_ANGLES_DEG {
            let sol = solve_closure(&NOMINAL_PARAMS, deg_to_rad(deg), MEASURE_DIR)
                .expect("nominal linkage must close at every registered crank angle");
            assert!(
                sol.residual_l3 < 1.0e-12,
                "angle {deg} residual_l3={} >= 1e-12",
                sol.residual_l3
            );
            assert!(
                sol.residual_l4 < 1.0e-12,
                "angle {deg} residual_l4={} >= 1e-12",
                sol.residual_l4
            );
            assert!(
                (40.0..=140.0).contains(&sol.transmission_deg),
                "angle {deg} transmission_deg={} outside [40, 140]",
                sol.transmission_deg
            );
        }
    }

    #[test]
    fn sensitivities_match_finite_differences() {
        for &deg in &CRANK_ANGLES_DEG {
            let theta = deg_to_rad(deg);
            let (_, exact) = exact_sensitivities(&NOMINAL_PARAMS, theta, MEASURE_DIR)
                .expect("exact sensitivities must succeed");
            let fd = finite_difference_sensitivities(&NOMINAL_PARAMS, theta, MEASURE_DIR, 1.0e-6)
                .expect("finite differences must succeed");
            for i in 0..8 {
                let rel = (exact[i] - fd[i]).abs() / exact[i].abs().max(1.0e-12);
                assert!(
                    rel < 1.0e-6,
                    "angle {deg} feature {} exact={} fd={} rel={rel}",
                    FEATURE_NAMES[i],
                    exact[i],
                    fd[i]
                );
            }
        }
    }

    #[test]
    fn worked_case_allocation() {
        let arms = compute_two_arms_with_budget(&["f1", "f2"], &[1.0, 4.0], 1.0e-10, 3.0)
            .expect("worked case must succeed");
        let t1_um = arms.allocated_tolerances_m[0] * 1.0e6;
        let t2_um = arms.allocated_tolerances_m[1] * 1.0e6;
        assert!((t1_um - 15.990_412).abs() < 1.0e-5, "t1_um={t1_um}");
        assert!((t2_um - 6.345_799).abs() < 1.0e-5, "t2_um={t2_um}");
        assert!(
            (arms.cost_ratio - 0.800_811_5).abs() < 1.0e-5,
            "cost_ratio={}",
            arms.cost_ratio
        );
    }

    #[test]
    fn budget_met_by_both_arms() {
        let (_, sens) = exact_sensitivities(&NOMINAL_PARAMS, deg_to_rad(60.0), MEASURE_DIR)
            .expect("sensitivities at 60 deg");
        let arms = compute_two_arms(
            &FEATURE_NAMES,
            &sens,
            SPEC_MARGIN_M,
            TARGET_COVERAGE,
            K_SIGMA,
        )
        .expect("two arms");
        let var_alloc: f64 = sens
            .iter()
            .zip(arms.allocated_tolerances_m.iter())
            .map(|(s, t)| {
                let v = s * (t / K_SIGMA);
                v * v
            })
            .sum();
        let rel_alloc = (var_alloc - arms.variance_budget).abs() / arms.variance_budget;
        let rel_eq =
            (arms.equal_achieved_variance - arms.variance_budget).abs() / arms.variance_budget;
        assert!(
            rel_alloc < 1.0e-12,
            "allocated variance rel_err={rel_alloc}"
        );
        assert!(rel_eq < 1.0e-12, "equal variance rel_err={rel_eq}");
    }

    #[test]
    fn binomial_tolerance() {
        let thr = binomial_tolerance_threshold(0.9973, 100_000);
        assert!(
            (thr - 0.996_918_258_4).abs() < 1.0e-9,
            "unexpected binomial threshold {thr}"
        );
        assert_eq!(format!("{thr:.5}"), "0.99692");
    }

    #[test]
    fn band_extreme_rule_matches_product() {
        // Synthetic q = x1 + x2 + x3 + x1*x3/L, L = 1 mm, M = 10 um, t_i = 40 um.
        let l = 1.0e-3_f64;
        let m = 10.0e-6_f64;
        let t = [40.0e-6_f64; 3];
        let s = [1.0, 1.0, 1.0];
        let res = band_extreme_check_angle(&t, &s, 0.0, m, |d| {
            Some(d[0] + d[1] + d[2] + (d[0] * d[2]) / l)
        });
        assert_eq!(res.single_extreme_failures, 0);
        assert_eq!(res.corner_failures, 8);
        assert!((res.max_discrepancy_m - 1.6e-6).abs() < 1.0e-15);
        assert_eq!(res.failed_features, vec![true, false, true]);

        // Two-feature linear worked case: worst linear corner is 41.37 um > 30 um margin,
        // yet zero features fail because discrepancy is 0.
        let worked = compute_two_arms_with_budget(&["f1", "f2"], &[1.0, 4.0], 1.0e-10, 3.0)
            .expect("worked case");
        let res_lin = band_extreme_check_angle(
            &worked.allocated_tolerances_m,
            &[1.0, 4.0],
            0.0,
            30.0e-6,
            |d| Some(d[0] + 4.0 * d[1]),
        );
        assert!(res_lin.max_linear_corner_m > 41.3e-6);
        assert_eq!(res_lin.corner_failures, 0);
        assert_eq!(res_lin.failed_features, vec![false, false]);
    }

    #[test]
    fn zero_sensitivity_and_seed_reuse_refused() {
        let zero_feat = Feature {
            name: "sym".to_owned(),
            sensitivity: 0.0,
            sensitivity_color: ColorRank::Verified,
            cost_coeff: 1.0,
            baseline_tolerance: 1.0e-4,
        };
        let err = allocate(&[zero_feat], 1.0e-10, 3.0).expect_err("zero sensitivity must fail");
        assert!(matches!(
            err,
            ToleranceError::InvalidFeatureField {
                field: "sensitivity",
                issue: ScalarIssue::NonPositive,
                ..
            }
        ));

        let angles = CRANK_ANGLES_DEG.map(deg_to_rad);
        let q0 = [0.0; 5];
        let spec = MonteCarloSpec {
            nominal: &NOMINAL_PARAMS,
            angles_rad: &angles,
            q_nominals: &q0,
            dir: MEASURE_DIR,
            margin_m: SPEC_MARGIN_M,
            k: K_SIGMA,
        };
        let err_seed = run_monte_carlo(&spec, &[1.0e-5; 8], 10, HELD_OUT_SEED, &[HELD_OUT_SEED])
            .expect_err("reused seed must be refused");
        assert!(err_seed.contains("seed-reused"));
    }
}
