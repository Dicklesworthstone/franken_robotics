#![forbid(unsafe_code)]

//! Lever M8: Comba–Stolfi Affine Arithmetic, 1D Krawczyk Interval-Newton Contraction,
//! and Exact-Rational Stern–Brocot Farkas Dual Search with Honest `UnknownBudgetExhausted`
//! Fallback (`RCB-07E`, `INV-AUGUR-06`).
//!
//! Operates strictly over `frob_core::proof::Ratio` / exact `i128` arithmetic with zero
//! dependency on `frob-cert` or `frob-lemma` (rule L-1). Determinism class D0; zero `unsafe`;
//! zero stdout/stderr (rule L-7).

use frob_core::proof::Ratio;

/// Closed interval `[lo, hi]` with outward-conservative bounds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Interval {
    pub lo: f64,
    pub hi: f64,
}

impl Interval {
    pub fn new(lo: f64, hi: f64) -> Option<Self> {
        if !lo.is_finite() || !hi.is_finite() || lo > hi {
            return None;
        }
        Some(Self { lo, hi })
    }

    #[must_use]
    pub fn midpoint(self) -> f64 {
        0.5 * self.lo + 0.5 * self.hi
    }

    #[must_use]
    pub fn radius(self) -> f64 {
        0.5 * self.hi - 0.5 * self.lo
    }

    #[must_use]
    pub fn contains_interval(self, inner: Self) -> bool {
        inner.lo >= self.lo && inner.hi <= self.hi
    }
}

/// Comba–Stolfi Affine Form `x0 + sum_i (x_i * eps_i) + err * eps_err` with `eps_i in [-1, 1]`.
/// Preserves linear correlations across variables, preventing the interval wrapping explosion.
#[derive(Debug, Clone, PartialEq)]
pub struct AffineForm {
    pub center: f64,
    pub noise_terms: Vec<(u32, f64)>,
    pub rounding_radius: f64,
}

impl AffineForm {
    /// Construct an affine form from a box interval `[lo, hi]` assigned noise symbol `sym`.
    pub fn from_interval(interval: Interval, sym: u32) -> Self {
        let mid = interval.midpoint();
        let rad = interval.radius();
        let terms = if rad > 0.0 {
            vec![(sym, rad)]
        } else {
            Vec::new()
        };
        let lo_gap = ((mid - rad) - interval.lo).max(0.0);
        let hi_gap = (interval.hi - (mid + rad)).max(0.0);
        let mut rounding_radius = lo_gap.max(hi_gap);
        if mid - (rad + rounding_radius) > interval.lo
            || mid + (rad + rounding_radius) < interval.hi
        {
            let bump = (rad + rounding_radius).max(f64::EPSILON * mid.abs().max(1.0));
            rounding_radius = (rounding_radius + f64::EPSILON * (mid.abs() + bump)).next_up();
            while (mid - (rad + rounding_radius) > interval.lo
                || mid + (rad + rounding_radius) < interval.hi)
                && rounding_radius.is_finite()
                && (rad + rounding_radius).is_finite()
            {
                rounding_radius = if rounding_radius == 0.0 {
                    f64::MIN_POSITIVE
                } else {
                    rounding_radius * 2.0
                };
            }
        }
        Self {
            center: mid,
            noise_terms: terms,
            rounding_radius,
        }
    }

    #[must_use]
    pub fn constant(c: f64) -> Self {
        Self {
            center: c,
            noise_terms: Vec::new(),
            rounding_radius: 0.0,
        }
    }

    /// Exact affine linear combination `a * self + b * other + c` with correlated symbol cancellation!
    #[must_use]
    pub fn linear_comb(&self, a: f64, other: &Self, b: f64, c: f64) -> Self {
        let mut terms: Vec<(u32, f64)> = Vec::new();
        for &(id, coeff) in &self.noise_terms {
            let scaled = a * coeff;
            if scaled != 0.0 {
                terms.push((id, scaled));
            }
        }
        let mut merge_err = 0.0_f64;
        for &(id, coeff) in &other.noise_terms {
            let scaled = b * coeff;
            if let Some((_, slot)) = terms.iter_mut().find(|(k, _)| *k == id) {
                merge_err += f64::EPSILON * (slot.abs() + scaled.abs());
                *slot += scaled;
            } else if scaled != 0.0 {
                terms.push((id, scaled));
            }
        }
        terms.retain(|(_, v)| *v != 0.0);
        let rad = a.abs() * self.rounding_radius
            + b.abs() * other.rounding_radius
            + merge_err
            + 4.0
                * f64::EPSILON
                * (self.center.abs() * a.abs() + other.center.abs() * b.abs() + c.abs());
        Self {
            center: a * self.center + b * other.center + c,
            noise_terms: terms,
            rounding_radius: rad,
        }
    }

    /// Conservative affine multiplication `self * other` absorbing quadratic cross-terms into `rounding_radius`.
    #[must_use]
    pub fn mul(&self, other: &Self) -> Self {
        let r_self = self.total_radius();
        let r_other = other.total_radius();
        let mut combined = self.linear_comb(
            other.center,
            other,
            self.center,
            -(self.center * other.center),
        );
        combined.rounding_radius += r_self * r_other;
        combined
    }

    #[must_use]
    pub fn total_radius(&self) -> f64 {
        let sym_sum: f64 = self.noise_terms.iter().map(|(_, v)| v.abs()).sum();
        sym_sum + self.rounding_radius
    }

    /// Project affine form to its outward-conservative interval enclosure `[lo, hi]`.
    #[must_use]
    pub fn to_interval(&self) -> Interval {
        let r = self.total_radius();
        Interval {
            lo: self.center - r,
            hi: self.center + r,
        }
    }
}

/// 1D Krawczyk interval-Newton contraction operator verdict.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum KrawczykVerdict {
    /// Certified unique root inside `refined` (`K(X) ⊂ int(X)`).
    UniqueRootCertified { refined: Interval },
    /// Refined enclosure without interior contraction proof yet.
    RefinedNotCertified { refined: Interval },
    /// Certified no root inside `X` (`K(X) ∩ X = ∅`).
    NoRootCertified,
}

/// Run one 1D Krawczyk step for `f(x) = 0` on box `x`, given exact midpoint value `f_mid`,
/// derivative enclosure `df_box` over `x`, and preconditioner `y = 1 / df_mid`.
#[must_use]
pub fn krawczyk_step_1d(x: Interval, f_mid: f64, df_box: Interval) -> KrawczykVerdict {
    if !x.lo.is_finite()
        || !x.hi.is_finite()
        || x.lo > x.hi
        || !f_mid.is_finite()
        || !df_box.lo.is_finite()
        || !df_box.hi.is_finite()
        || df_box.lo > df_box.hi
    {
        return KrawczykVerdict::RefinedNotCertified { refined: x };
    }
    let mid = x.midpoint();
    let df_mid = df_box.midpoint();
    if !mid.is_finite() || !df_mid.is_finite() || df_mid.abs() < 1e-15 {
        return KrawczykVerdict::RefinedNotCertified { refined: x };
    }
    let y = 1.0 / df_mid;
    // Outward-conservative enclosure of 1 - y * df_box and mid - y * f_mid,
    // accounting for cancellation error in `mid - y * f_mid` and ULP error in `1 - y * df`.
    let y_df_lo = y * df_box.lo;
    let y_df_hi = y * df_box.hi;
    let p1 = 1.0 - y_df_lo;
    let p2 = 1.0 - y_df_hi;
    let m_err = 2.0 * f64::EPSILON * (1.0 + y_df_lo.abs().max(y_df_hi.abs()));
    let max_abs_m = p1.abs().max(p2.abs()) + m_err;
    let rad = x.radius();
    let x_rad = rad
        + ((mid - rad) - x.lo)
            .max(0.0)
            .max((x.hi - (mid + rad)).max(0.0));
    let yf = y * f_mid;
    let k_center = mid - yf;
    let center_err = 4.0 * f64::EPSILON * (mid.abs() + yf.abs() + k_center.abs() + 1.0);
    let k_rad = max_abs_m * x_rad * (1.0 + 4.0 * f64::EPSILON) + center_err;
    let k_box = Interval {
        lo: k_center - k_rad,
        hi: k_center + k_rad,
    };
    if !k_center.is_finite() || !k_rad.is_finite() || !k_box.lo.is_finite() || !k_box.hi.is_finite()
    {
        return KrawczykVerdict::RefinedNotCertified { refined: x };
    }

    if k_box.hi < x.lo || k_box.lo > x.hi {
        return KrawczykVerdict::NoRootCertified;
    }
    let inter = Interval {
        lo: k_box.lo.max(x.lo),
        hi: k_box.hi.min(x.hi),
    };
    if k_box.lo > x.lo && k_box.hi < x.hi {
        KrawczykVerdict::UniqueRootCertified { refined: inter }
    } else {
        KrawczykVerdict::RefinedNotCertified { refined: inter }
    }
}

/// Exact rational number pair `(num, den > 0)` with exact cross-multiplication arithmetic.
fn rat_add(a: Ratio, b: Ratio) -> Option<Ratio> {
    let na = a.numer();
    let da = i128::try_from(a.denom()).ok()?;
    let nb = b.numer();
    let db = i128::try_from(b.denom()).ok()?;
    let num = na.checked_mul(db)?.checked_add(nb.checked_mul(da)?)?;
    let den = da.checked_mul(db)?;
    Ratio::new(num, den).ok()
}

fn rat_mul(a: Ratio, b: Ratio) -> Option<Ratio> {
    let na = a.numer();
    let da = i128::try_from(a.denom()).ok()?;
    let nb = b.numer();
    let db = i128::try_from(b.denom()).ok()?;
    let num = na.checked_mul(nb)?;
    let den = da.checked_mul(db)?;
    Ratio::new(num, den).ok()
}

/// Stern–Brocot exact-rational mediant approximant of `val >= 0` with denominator `<= max_den`.
#[must_use]
pub fn stern_brocot_approx(val: f64, max_den: u64) -> Ratio {
    if !val.is_finite() || val <= 0.0 || max_den == 0 {
        return Ratio::from_int(0);
    }
    let whole = val.floor();
    if whole >= (i128::MAX as f64) {
        return Ratio::from_int(i128::MAX);
    }
    let frac = val - whole;
    let whole_i = whole as i128;
    if frac <= 1e-12 {
        return Ratio::from_int(whole_i);
    }
    let (mut p_lo, mut q_lo) = (0u64, 1u64);
    let (mut p_hi, mut q_hi) = (1u64, 1u64);
    let (mut best_p, mut best_q, mut best_err) = if 1.0 - frac < frac {
        (1u64, 1u64, 1.0 - frac)
    } else {
        (0u64, 1u64, frac)
    };
    if best_err <= 1e-12 {
        let num = whole_i
            .checked_mul(i128::from(best_q))
            .and_then(|w| w.checked_add(i128::from(best_p)));
        return match num {
            Some(n) => {
                Ratio::new(n, i128::from(best_q)).unwrap_or_else(|_| Ratio::from_int(whole_i))
            }
            None => Ratio::from_int(whole_i),
        };
    }
    for _ in 0..128 {
        let pm = p_lo.saturating_add(p_hi);
        let qm = q_lo.saturating_add(q_hi);
        if qm > max_den {
            break;
        }
        let approx = (pm as f64) / (qm as f64);
        let err = (approx - frac).abs();
        if err < best_err {
            best_err = err;
            best_p = pm;
            best_q = qm;
        }
        if err <= 1e-12 {
            break;
        }
        if approx < frac {
            p_lo = pm;
            q_lo = qm;
        } else {
            p_hi = pm;
            q_hi = qm;
        }
    }
    let Some(num) = whole_i
        .checked_mul(i128::from(best_q))
        .and_then(|w| w.checked_add(i128::from(best_p)))
    else {
        return Ratio::from_int(whole_i);
    };
    Ratio::new(num, i128::from(best_q)).unwrap_or_else(|_| Ratio::from_int(whole_i))
}

/// Exact-rational Farkas infeasibility witness for `A x <= b`:
/// satisfies `y >= 0`, `y^T A = 0`, and `y^T b < 0` in exact arithmetic (`RCB-07E` AC2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExactFarkasWitness {
    pub dual_y: Vec<Ratio>,
    pub y_dot_b: Ratio,
}

/// Outcome of exact-rational Farkas refutation search (`INV-AUGUR-06`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FarkasSearchOutcome {
    /// Certified infeasible with verified exact-rational Farkas dual `y`.
    Refuted(ExactFarkasWitness),
    /// Certified feasible via verified primal point `x` satisfying `A x <= b`.
    Feasible(Vec<Ratio>),
    /// Honest fail-closed safe-mode outcome when iteration/denominator budget exhausts.
    UnknownBudgetExhausted { evaluations: usize },
}

/// Mechanically verify an exact-rational Farkas dual `y` for `A x <= b`:
/// checks `y_i >= 0`, `(y^T A)_j == 0` for every column `j`, and `y^T b < 0` in exact `Ratio`.
#[must_use]
pub fn verify_exact_farkas_witness(
    a_rows: &[Vec<Ratio>],
    b: &[Ratio],
    dual_y: &[Ratio],
) -> Option<ExactFarkasWitness> {
    let m = a_rows.len();
    if m == 0 || b.len() != m || dual_y.len() != m {
        return None;
    }
    let n = a_rows[0].len();
    if a_rows.iter().any(|r| r.len() != n) {
        return None;
    }
    if dual_y.iter().any(|y| y.numer() < 0) {
        return None;
    }
    let mut col_sums = vec![Ratio::from_int(0); n];
    for (&y, a_row) in dual_y.iter().zip(a_rows) {
        for (sum, &a_rc) in col_sums.iter_mut().zip(a_row) {
            let prod = rat_mul(y, a_rc)?;
            *sum = rat_add(*sum, prod)?;
        }
    }
    if col_sums.iter().any(|s| s.numer() != 0) {
        return None;
    }
    let mut yb = Ratio::from_int(0);
    for row in 0..m {
        let prod = rat_mul(dual_y[row], b[row])?;
        yb = rat_add(yb, prod)?;
    }
    if yb.numer() < 0 {
        Some(ExactFarkasWitness {
            dual_y: dual_y.to_vec(),
            y_dot_b: yb,
        })
    } else {
        None
    }
}

/// Search for an exact-rational Farkas dual or primal feasibility witness for a 1D box/linear
/// system `a_i * x <= b_i` (e.g., Threshold Cart required torque vs available motor torque)
/// within `max_evaluations`, failing closed to `UnknownBudgetExhausted` on budget exhaustion.
#[must_use]
pub fn search_exact_farkas_1d(
    a_col: &[Ratio],
    b: &[Ratio],
    max_evaluations: usize,
) -> FarkasSearchOutcome {
    if max_evaluations == 0 || a_col.is_empty() || a_col.len() != b.len() {
        return FarkasSearchOutcome::UnknownBudgetExhausted { evaluations: 0 };
    }
    let m = a_col.len();
    let mut evals = 0usize;

    // 1. Check direct 0 * x <= b_i < 0 infeasibility
    for i in 0..m {
        evals += 1;
        if evals > max_evaluations {
            return FarkasSearchOutcome::UnknownBudgetExhausted {
                evaluations: evals - 1,
            };
        }
        if a_col[i].numer() == 0 && b[i].numer() < 0 {
            let mut y = vec![Ratio::from_int(0); m];
            y[i] = Ratio::from_int(1);
            let a_rows: Vec<Vec<Ratio>> = a_col.iter().map(|&v| vec![v]).collect();
            if let Some(w) = verify_exact_farkas_witness(&a_rows, b, &y) {
                return FarkasSearchOutcome::Refuted(w);
            }
        }
    }

    // 2. Check all opposite-sign pairs `(i: a_i > 0, j: a_j < 0)` yielding exact dual
    //    `y_i = -a_j > 0`, `y_j = a_i > 0` -> `y_i * a_i + y_j * a_j = 0`!
    let a_rows: Vec<Vec<Ratio>> = a_col.iter().map(|&v| vec![v]).collect();
    let mut upper_bound: Option<Ratio> = None;
    let mut lower_bound: Option<Ratio> = None;
    for i in 0..m {
        let ai = a_col[i];
        if ai.numer() > 0 {
            // x <= b_i / a_i
            if let Ok(den_i) = i128::try_from(ai.denom())
                && let Ok(inv_ai) = Ratio::new(den_i, ai.numer())
                && let Some(ub) = rat_mul(b[i], inv_ai)
            {
                upper_bound = Some(match upper_bound {
                    Some(cur) if cur <= ub => cur,
                    _ => ub,
                });
            }
        } else if ai.numer() < 0 {
            // x >= b_i / a_i
            if let Ok(den_i) = i128::try_from(ai.denom())
                && let Ok(inv_ai) = Ratio::new(den_i, ai.numer())
                && let Some(lb) = rat_mul(b[i], inv_ai)
            {
                lower_bound = Some(match lower_bound {
                    Some(cur) if cur >= lb => cur,
                    _ => lb,
                });
            }
        }
        for j in 0..m {
            if a_col[i].numer() > 0 && a_col[j].numer() < 0 {
                evals += 1;
                if evals > max_evaluations {
                    return FarkasSearchOutcome::UnknownBudgetExhausted {
                        evaluations: evals - 1,
                    };
                }
                let mut y = vec![Ratio::from_int(0); m];
                if let Some(neg_num) = a_col[j].numer().checked_neg()
                    && let Ok(den_j) = i128::try_from(a_col[j].denom())
                    && let Ok(yi) = Ratio::new(neg_num, den_j)
                {
                    y[i] = yi;
                    y[j] = a_col[i];
                    if let Some(w) = verify_exact_farkas_witness(&a_rows, b, &y) {
                        return FarkasSearchOutcome::Refuted(w);
                    }
                }
            }
        }
    }

    // 3. Otherwise emit primal witness ONLY if mechanically verified against every constraint
    //    in exact Ratio arithmetic (prevents false Feasible under i128 overflow).
    let witness_x = match (lower_bound, upper_bound) {
        (Some(lb), Some(ub)) if lb <= ub => rat_add(lb, ub)
            .and_then(|s| rat_mul(s, Ratio::new(1, 2).ok()?))
            .unwrap_or(lb),
        (Some(lb), None) => lb,
        (None, Some(ub)) => ub,
        (None, None) => Ratio::from_int(0),
        _ => return FarkasSearchOutcome::UnknownBudgetExhausted { evaluations: evals },
    };
    for (&ai, &bi) in a_col.iter().zip(b.iter()) {
        let Some(lhs) = rat_mul(ai, witness_x) else {
            return FarkasSearchOutcome::UnknownBudgetExhausted { evaluations: evals };
        };
        if lhs > bi {
            return FarkasSearchOutcome::UnknownBudgetExhausted { evaluations: evals };
        }
    }
    FarkasSearchOutcome::Feasible(vec![witness_x])
}
