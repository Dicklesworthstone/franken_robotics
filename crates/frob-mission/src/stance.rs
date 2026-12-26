#![forbid(unsafe_code)]

//! Exact rational LP feasibility + Farkas dual solver and exact parametric region
//! decomposition for the rectangular four-foot static stance family (`RC2-24`, `BD-130`,
//! `NS-13`, `KA-224`).
//!
//! Uses a general exact-rational Phase-I simplex solver (Bland's anti-cycling rule over
//! arbitrary-precision `frob_core::exact::Rational`) to solve any `m x n` box-constrained
//! linear system `A f = d, floor <= f <= capacity` and produce either:
//! - an exact rational primal vector `f` verified against `A f = d` and box bounds, or
//! - an exact rational Farkas dual `y` strictly separating `A f = d` from the box.
//!
//! Parametric programming over `v = 1/b` lifts each Farkas dual to the exact maximal open
//! excluded half-interval where `y^T (offset + v * slope) > beta(y)`, covering the whole
//! range in a handful of exact regions without any grid discretization. For `NS-13`, this
//! yields the exact boundary `b = 3/14 m`: `[3/14, 3/10]` included (closed at `3/14`) and
//! `[1/6, 3/14)` excluded (open at `3/14`, certified by one `affine-rhs-interval` dual).
//!
//! Depends only on `frob-core`; never links `frob-lemma` or `frob-cert` (Rule L-1).

use std::cmp::Ordering;

use frob_core::exact::{Budget as ExactBudget, Int as BigInt, Rational as BigRat};
use frob_core::proof::Ratio;

use crate::SafeModeOutcome;
use crate::doc::{MissionTemplate, QuantifierOrder, StanceSpec};
use crate::rat::{RatError, RatInterval, rat_add, rat_div, rat_inv, rat_mul, rat_neg, rat_sub};

/// Outcome of the general exact-rational box-constrained LP solver (`A f = d, lo <= f <= hi`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BoxLpOutcome {
    /// Mechanically verified exact primal solution `f` satisfying `A f = d` and `lo <= f <= hi`.
    Feasible(Vec<Ratio>),
    /// Mechanically verified exact Farkas dual `y` satisfying `support(A^T y, lo, hi) < y^T d`.
    Infeasible {
        dual: Vec<Ratio>,
        support_beta: Ratio,
        y_dot_d: Ratio,
        gap: Ratio,
    },
    /// Step or exact-bit budget exhausted before deciding.
    BudgetExhausted { reason: String },
}

/// One load-box corner and its certified exact force allocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StanceCornerWitness {
    pub first_moment: [Ratio; 2],
    pub support_torque: [Ratio; 3],
    pub forces_newton: [Ratio; 4],
}

/// Complete included region for rectangular stance `b in [b_lo, b_hi]` (or shifted `dx`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StanceIncludedRegion {
    pub id: String,
    pub parameter: String,
    pub interval: RatInterval,
    /// Tight boundary design `b` (or `dx`) certified with exact 4-corner `lp-primal` allocations.
    pub witness_half_width_m: Ratio,
    pub witness_center_shift_x_m: Ratio,
    pub coordinates_m: [[Ratio; 2]; 4],
    pub vertices: [StanceCornerWitness; 4],
    /// Optional second endpoint witness (for closed intervals `[b_lo, b_hi]` with `b_lo < b_hi`:
    /// convexity of normalized load feasibility certifies every interior point between endpoints).
    pub upper_endpoint_half_width_m: Option<Ratio>,
    pub upper_endpoint_coordinates_m: Option<[[Ratio; 2]; 4]>,
    pub upper_endpoint_vertices: Option<[StanceCornerWitness; 4]>,
}

/// Affine Farkas exclusion parameters over `v = 1/b` (matches `frob-lemma` `affine-rhs-interval`)
/// or fixed Farkas exclusion at a single design.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StanceFarkasCertificateSpec {
    Fixed {
        matrix: Vec<Vec<Ratio>>,
        rhs_newton: Vec<Ratio>,
        multipliers: Vec<Ratio>,
        gap: Ratio,
    },
    AffineInverseWidth {
        matrix: Vec<Vec<Ratio>>,
        parameter_name: String,
        offset: Vec<Ratio>,
        slope: Vec<Ratio>,
        v_interval: RatInterval,
        multipliers: Vec<Ratio>,
        gap_at_lower_v: Ratio,
        gap_at_upper_v: Ratio,
    },
}

/// Complete excluded region for rectangular stance with exact Farkas dual refutation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StanceExcludedRegion {
    pub id: String,
    pub parameter: String,
    pub interval: RatInterval,
    pub failing_load_corner: [Ratio; 2],
    pub farkas: StanceFarkasCertificateSpec,
    pub explanation: String,
}

/// Unresolved region when step budget stops parametric decomposition early.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StanceUndecidedRegion {
    pub id: String,
    pub parameter: String,
    pub interval: RatInterval,
    pub reason: String,
}

/// Reversed-quantifier (`forall loads exists stance`) per-corner witness.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StancePerLoadWitness {
    pub load_corner: [Ratio; 2],
    pub chosen_half_width_m: Ratio,
    pub chosen_center_shift_x_m: Ratio,
    pub forces_newton: [Ratio; 4],
}

/// Complete exact partition of a rectangular stance mission family.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StanceSolveResult {
    pub model: String,
    pub ports: [String; 4],
    pub half_length_m: Ratio,
    pub weight_newton: Ratio,
    pub capacities_newton: [Ratio; 4],
    pub force_floors_newton: [Ratio; 4],
    pub load_px: [Ratio; 2],
    pub load_py: [Ratio; 2],
    pub quantifiers: QuantifierOrder,
    pub quantifier_echo: String,
    /// Exact critical boundary `b*` when a parametric split occurred (e.g., `3/14 m` for NS-13).
    pub exact_boundary_m: Option<Ratio>,
    pub boundary_included: Option<bool>,
    pub included: Vec<StanceIncludedRegion>,
    pub excluded: Vec<StanceExcludedRegion>,
    pub undecided: Vec<StanceUndecidedRegion>,
    pub per_load_witnesses: Vec<StancePerLoadWitness>,
    pub steps_used: usize,
    pub budget_exhausted: bool,
    pub safe_mode: Option<SafeModeOutcome>,
}

// ============================================================================
// Exact rational bridge (`Ratio` <-> `frob_core::exact::Rational`)
// ============================================================================

fn ratio_to_big(r: Ratio, b: &mut ExactBudget) -> Result<BigRat, RatError> {
    let n = BigInt::parse_decimal(&r.numer().to_string()).map_err(|_| RatError::Overflow {
        operation: "big-rat convert",
    })?;
    let d = BigInt::parse_decimal(&r.denom().to_string()).map_err(|_| RatError::Overflow {
        operation: "big-rat convert",
    })?;
    BigRat::new(n, d, b).map_err(|_| RatError::Overflow {
        operation: "big-rat convert",
    })
}

fn big_to_ratio(r: &BigRat) -> Result<Ratio, RatError> {
    let n = r
        .numerator()
        .to_string()
        .parse::<i128>()
        .map_err(|_| RatError::Overflow {
            operation: "ratio convert",
        })?;
    let d = r
        .denominator()
        .to_string()
        .parse::<i128>()
        .map_err(|_| RatError::Overflow {
            operation: "ratio convert",
        })?;
    Ratio::new(n, d).map_err(|_| RatError::Overflow {
        operation: "ratio convert",
    })
}

fn consume_step(steps_used: &mut usize, budget: Option<usize>) -> bool {
    if let Some(limit) = budget
        && *steps_used >= limit
    {
        return false;
    }
    *steps_used += 1;
    true
}

// ============================================================================
// General exact-rational Phase-I simplex LP & Farkas dual solver
// ============================================================================

/// Solve the general box-constrained linear feasibility system
/// `A f = d`, `floors <= f <= capacities` over exact rationals using Phase-I simplex
/// with Bland's anti-cycling rule.
///
/// Returns either a verified exact primal vector `f` OR a verified exact Farkas dual `y`
/// satisfying `sum_j max((A^T y)_j * capacities[j], (A^T y)_j * floors[j]) < y^T d`.
pub fn solve_box_lp_exact(
    a_rows: &[Vec<Ratio>],
    rhs: &[Ratio],
    floors: &[Ratio],
    capacities: &[Ratio],
    steps_used: &mut usize,
    step_budget: Option<usize>,
) -> Result<BoxLpOutcome, RatError> {
    let m = a_rows.len();
    let n = floors.len();
    if m == 0 || n == 0 || rhs.len() != m || capacities.len() != n {
        return Ok(BoxLpOutcome::BudgetExhausted {
            reason: "malformed LP dimensions".to_owned(),
        });
    }
    for row in a_rows {
        if row.len() != n {
            return Ok(BoxLpOutcome::BudgetExhausted {
                reason: "ragged LP matrix".to_owned(),
            });
        }
    }
    for j in 0..n {
        if floors[j] > capacities[j] {
            return Ok(BoxLpOutcome::BudgetExhausted {
                reason: "inverted force box".to_owned(),
            });
        }
    }

    let mut eb = ExactBudget::new("stance.lp", "box-lp", 4096);
    let zero = BigRat::from(0);
    let one = BigRat::from(1);
    let neg_one = BigRat::from(-1);

    // Shift x_j = f_j - floor_j in [0, u_j], where u_j = cap_j - floor_j, b = d - A * floor.
    let mut a_big = vec![vec![zero.clone(); n]; m];
    let mut b_big = vec![zero.clone(); m];
    let mut u_big = vec![zero.clone(); n];
    let mut lo_big = vec![zero.clone(); n];
    for j in 0..n {
        lo_big[j] = ratio_to_big(floors[j], &mut eb)?;
        let cap = ratio_to_big(capacities[j], &mut eb)?;
        u_big[j] = cap
            .minus(&lo_big[j], &mut eb)
            .map_err(|_| RatError::Overflow {
                operation: "lp shift",
            })?;
    }
    for i in 0..m {
        let mut bi = ratio_to_big(rhs[i], &mut eb)?;
        for j in 0..n {
            let aij = ratio_to_big(a_rows[i][j], &mut eb)?;
            let term = aij
                .times(&lo_big[j], &mut eb)
                .map_err(|_| RatError::Overflow {
                    operation: "lp shift",
                })?;
            bi = bi.minus(&term, &mut eb).map_err(|_| RatError::Overflow {
                operation: "lp shift",
            })?;
            a_big[i][j] = aij;
        }
        b_big[i] = bi;
    }

    // Flip signs per equality row so RHS is >= 0.
    let mut row_sign = vec![1_i8; m];
    for i in 0..m {
        if b_big[i].sign() == Ordering::Less {
            row_sign[i] = -1;
            b_big[i] = zero
                .minus(&b_big[i], &mut eb)
                .map_err(|_| RatError::Overflow {
                    operation: "lp negate",
                })?;
            for cell in &mut a_big[i] {
                *cell = zero.minus(cell, &mut eb).map_err(|_| RatError::Overflow {
                    operation: "lp negate",
                })?;
            }
        }
    }

    // Standard-form Phase-I tableau:
    // Columns: 0..n -> x_j, n..2n -> slack s_j, 2n..2n+m -> artificial a_i, last col -> RHS.
    // Rows: 0..m -> sigma_i * A_i x + a_i = sigma_i * b_i; m..m+n -> x_j + s_j = u_j.
    // Extra last row (index m+n): reduced costs `c_bar` for minimizing sum(a_i), with `-obj` in RHS.
    let total_rows = m + n;
    let total_vars = 2 * n + m;
    let rhs_col = total_vars;
    let mut tab = vec![vec![zero.clone(); total_vars + 1]; total_rows + 1];
    let mut basis = vec![0usize; total_rows];

    for i in 0..m {
        for j in 0..n {
            tab[i][j] = a_big[i][j].clone();
        }
        tab[i][2 * n + i] = one.clone();
        tab[i][rhs_col] = b_big[i].clone();
        basis[i] = 2 * n + i;
    }
    for j in 0..n {
        tab[m + j][j] = one.clone();
        tab[m + j][n + j] = one.clone();
        tab[m + j][rhs_col] = u_big[j].clone();
        basis[m + j] = n + j;
    }

    // Objective row: start with c(a_i) = 1, then eliminate basic artificials by subtracting rows 0..m.
    for i in 0..m {
        tab[total_rows][2 * n + i] = one.clone();
    }
    for i in 0..m {
        for col in 0..=rhs_col {
            let v = tab[total_rows][col]
                .minus(&tab[i][col], &mut eb)
                .map_err(|_| RatError::Overflow {
                    operation: "lp init obj",
                })?;
            tab[total_rows][col] = v;
        }
    }

    // Bland's rule exact simplex iterations.
    // A 3x5 box LP Phase-I polytope is a 5-box cut by 3 half-spaces (<= 13 facets, <= 90
    // vertices by McMullen's UBT), so 512 suffices; fail closed if a larger LP ever hits the cap.
    let max_internal_iters = 512usize;
    let mut optimal = false;
    for _ in 0..max_internal_iters {
        if !consume_step(steps_used, step_budget) {
            return Ok(BoxLpOutcome::BudgetExhausted {
                reason: "step budget exhausted during exact rational LP simplex".to_owned(),
            });
        }

        // Entering variable: smallest column index with strictly negative reduced cost.
        let entering = (0..total_vars).find(|&col| tab[total_rows][col].sign() == Ordering::Less);
        let Some(enter_col) = entering else {
            optimal = true;
            break; // Optimal!
        };

        // Leaving row: minimum ratio RHS / coeff among strictly positive column entries,
        // breaking ties by smallest basic variable index (Bland's rule).
        let mut leave: Option<(usize, BigRat, usize)> = None;
        for row in 0..total_rows {
            let coeff = &tab[row][enter_col];
            if coeff.sign() == Ordering::Greater {
                let ratio =
                    tab[row][rhs_col]
                        .divide(coeff, &mut eb)
                        .map_err(|_| RatError::Overflow {
                            operation: "lp ratio",
                        })?;
                let replace = match &leave {
                    None => true,
                    Some((_, best_ratio, best_var)) => match ratio.cmp(best_ratio) {
                        Ordering::Less => true,
                        Ordering::Equal => basis[row] < *best_var,
                        Ordering::Greater => false,
                    },
                };
                if replace {
                    leave = Some((row, ratio, basis[row]));
                }
            }
        }
        let Some((leave_row, _, _)) = leave else {
            return Ok(BoxLpOutcome::BudgetExhausted {
                reason: "unbounded Phase-I direction (unreachable for bounded Phase-I)".to_owned(),
            });
        };

        // Exact Gauss-Jordan pivot on `(leave_row, enter_col)`.
        let pivot = tab[leave_row][enter_col].clone();
        for cell in &mut tab[leave_row] {
            *cell = cell
                .divide(&pivot, &mut eb)
                .map_err(|_| RatError::Overflow {
                    operation: "lp pivot scale",
                })?;
        }
        for row in 0..=total_rows {
            if row == leave_row {
                continue;
            }
            let factor = tab[row][enter_col].clone();
            if factor.is_zero() {
                continue;
            }
            for col in 0..=rhs_col {
                let delta = factor.times(&tab[leave_row][col], &mut eb).map_err(|_| {
                    RatError::Overflow {
                        operation: "lp pivot elim",
                    }
                })?;
                tab[row][col] =
                    tab[row][col]
                        .minus(&delta, &mut eb)
                        .map_err(|_| RatError::Overflow {
                            operation: "lp pivot elim",
                        })?;
            }
        }
        basis[leave_row] = enter_col;
    }

    if !optimal {
        return Ok(BoxLpOutcome::BudgetExhausted {
            reason: "exact rational LP simplex iteration limit reached".to_owned(),
        });
    }

    // Optimal objective = -tab[total_rows][rhs_col] >= 0.
    let neg_obj = &tab[total_rows][rhs_col];
    if neg_obj.is_zero() {
        // Feasible: recover exact x and f = floor + x, and mechanically verify!
        let mut x = vec![zero.clone(); n];
        for (row, &var) in basis.iter().enumerate() {
            if var < n {
                x[var] = tab[row][rhs_col].clone();
            }
        }
        let mut f_out = Vec::with_capacity(n);
        for j in 0..n {
            let fj = lo_big[j]
                .plus(&x[j], &mut eb)
                .map_err(|_| RatError::Overflow {
                    operation: "lp recover f",
                })?;
            f_out.push(big_to_ratio(&fj)?);
        }
        // Independent exact verification of A f = d and floor <= f <= cap.
        verify_primal_box(a_rows, rhs, floors, capacities, &f_out)?;
        return Ok(BoxLpOutcome::Feasible(f_out));
    }

    // Infeasible (optimal sum of artificials > 0): extract exact Farkas dual `y`.
    // In final objective row, reduced cost of artificial `a_i` (orig cost +1) is
    // `c_bar[2n+i] = 1 - pi_i`, so `pi_i = 1 - c_bar[2n+i]`, and `y_i = row_sign[i] * pi_i`.
    let mut y_big = Vec::with_capacity(m);
    for i in 0..m {
        let pi_i = one
            .minus(&tab[total_rows][2 * n + i], &mut eb)
            .map_err(|_| RatError::Overflow {
                operation: "lp dual",
            })?;
        let yi = if row_sign[i] < 0 {
            neg_one
                .times(&pi_i, &mut eb)
                .map_err(|_| RatError::Overflow {
                    operation: "lp dual",
                })?
        } else {
            pi_i
        };
        y_big.push(yi);
    }

    let mut dual: Vec<Ratio> = y_big
        .iter()
        .map(big_to_ratio)
        .collect::<Result<Vec<_>, _>>()?;
    normalize_farkas_dual(&mut dual, a_rows)?;

    let (support_beta, y_dot_d, gap) = verify_farkas_box(a_rows, rhs, floors, capacities, &dual)?;
    Ok(BoxLpOutcome::Infeasible {
        dual,
        support_beta,
        y_dot_d,
        gap,
    })
}

/// Normalize a nonzero Farkas dual `y` by a positive scalar so `max_j |(A^T y)_j| == 1`
/// (which keeps `y` canonical and clean, e.g. `(0, 1/2, 1/2)` for NS-13!).
fn normalize_farkas_dual(dual: &mut [Ratio], a_rows: &[Vec<Ratio>]) -> Result<(), RatError> {
    let n = a_rows[0].len();
    let mut max_aty = Ratio::zero();
    for j in 0..n {
        let mut s = Ratio::zero();
        for (i, row) in a_rows.iter().enumerate() {
            s = rat_add(s, rat_mul(dual[i], row[j])?)?;
        }
        let abs_s = if s.is_neg() { rat_neg(s)? } else { s };
        if abs_s > max_aty {
            max_aty = abs_s;
        }
    }
    if max_aty > Ratio::zero() {
        for yi in dual.iter_mut() {
            *yi = rat_div(*yi, max_aty)?;
        }
    }
    Ok(())
}

fn verify_primal_box(
    a_rows: &[Vec<Ratio>],
    rhs: &[Ratio],
    floors: &[Ratio],
    capacities: &[Ratio],
    f: &[Ratio],
) -> Result<(), RatError> {
    for j in 0..f.len() {
        if f[j] < floors[j] || f[j] > capacities[j] {
            return Err(RatError::InvalidFormat {
                input: format!("f[{j}]={}", f[j]),
                detail: "primal solution violated box bounds".to_owned(),
            });
        }
    }
    for (i, row) in a_rows.iter().enumerate() {
        let mut lhs = Ratio::zero();
        for (&a, &fj) in row.iter().zip(f.iter()) {
            lhs = rat_add(lhs, rat_mul(a, fj)?)?;
        }
        if lhs != rhs[i] {
            return Err(RatError::InvalidFormat {
                input: format!("row {i}: {lhs} != {}", rhs[i]),
                detail: "primal solution violated linear equality".to_owned(),
            });
        }
    }
    Ok(())
}

/// Compute `(beta(y), y^T d, gap = y^T d - beta(y))` and assert strict separation `gap > 0`.
fn verify_farkas_box(
    a_rows: &[Vec<Ratio>],
    rhs: &[Ratio],
    floors: &[Ratio],
    capacities: &[Ratio],
    dual: &[Ratio],
) -> Result<(Ratio, Ratio, Ratio), RatError> {
    let beta = box_support(a_rows, floors, capacities, dual)?;
    let y_dot_d = dot(dual, rhs)?;
    let gap = rat_sub(y_dot_d, beta)?;
    if gap <= Ratio::zero() {
        return Err(RatError::InvalidFormat {
            input: format!("gap={gap}"),
            detail: "Farkas dual did not strictly separate RHS from box".to_owned(),
        });
    }
    Ok((beta, y_dot_d, gap))
}

fn box_support(
    a_rows: &[Vec<Ratio>],
    floors: &[Ratio],
    capacities: &[Ratio],
    dual: &[Ratio],
) -> Result<Ratio, RatError> {
    let n = floors.len();
    let mut beta = Ratio::zero();
    for j in 0..n {
        let mut zj = Ratio::zero();
        for (i, row) in a_rows.iter().enumerate() {
            zj = rat_add(zj, rat_mul(dual[i], row[j])?)?;
        }
        let contrib = if zj >= Ratio::zero() {
            rat_mul(zj, capacities[j])?
        } else {
            rat_mul(zj, floors[j])?
        };
        beta = rat_add(beta, contrib)?;
    }
    Ok(beta)
}

fn dot(a: &[Ratio], b: &[Ratio]) -> Result<Ratio, RatError> {
    let mut sum = Ratio::zero();
    for (&x, &y) in a.iter().zip(b.iter()) {
        sum = rat_add(sum, rat_mul(x, y)?)?;
    }
    Ok(sum)
}

// ============================================================================
// Parametric rectangular four-foot stance solver
// ============================================================================

/// Normalized 3x4 rectangular-stance matrix `A` for ports `["++", "+-", "-+", "--"]`:
/// - Row 0: `f_pp + f_pm + f_mp + f_mm = W`
/// - Row 1: `f_pp + f_pm - f_mp - f_mm = (P_x - W * dx) / a`
/// - Row 2: `f_pp - f_pm + f_mp - f_mm = P_y / b = P_y * v`
#[must_use]
pub fn normalized_rect_matrix() -> Vec<Vec<Ratio>> {
    let r = |x: i128| Ratio::from_int(x);
    vec![
        vec![r(1), r(1), r(1), r(1)],
        vec![r(1), r(1), r(-1), r(-1)],
        vec![r(1), r(-1), r(1), r(-1)],
    ]
}

fn rect_coordinates(a: Ratio, b: Ratio, dx: Ratio) -> Result<[[Ratio; 2]; 4], RatError> {
    let x_hi = rat_add(dx, a)?;
    let x_lo = rat_sub(dx, a)?;
    let nb = rat_neg(b)?;
    Ok([[x_hi, b], [x_hi, nb], [x_lo, b], [x_lo, nb]])
}

fn load_corners(spec: &StanceSpec) -> [[Ratio; 2]; 4] {
    let [px0, px1] = spec.load_px;
    let [py0, py1] = spec.load_py;
    [[px1, py1], [px1, py0], [px0, py1], [px0, py0]]
}

fn rhs_for_corner_at_v(
    spec: &StanceSpec,
    corner: [Ratio; 2],
    dx: Ratio,
    v: Ratio,
) -> Result<[Ratio; 3], RatError> {
    let shifted_px = rat_sub(corner[0], rat_mul(spec.weight_newton, dx)?)?;
    let mx = rat_div(shifted_px, spec.half_length_m)?;
    let my = rat_mul(corner[1], v)?;
    Ok([spec.weight_newton, mx, my])
}

fn affine_rhs_for_corner_v(
    spec: &StanceSpec,
    corner: [Ratio; 2],
    dx: Ratio,
) -> Result<([Ratio; 3], [Ratio; 3]), RatError> {
    let shifted_px = rat_sub(corner[0], rat_mul(spec.weight_newton, dx)?)?;
    let mx = rat_div(shifted_px, spec.half_length_m)?;
    let offset = [spec.weight_newton, mx, Ratio::zero()];
    let slope = [Ratio::zero(), Ratio::zero(), corner[1]];
    Ok((offset, slope))
}

enum PointCornersOutcome {
    AllFeasible(Box<[StanceCornerWitness; 4]>),
    Infeasible {
        corner: [Ratio; 2],
        dual: Vec<Ratio>,
        support_beta: Ratio,
        gap: Ratio,
    },
    BudgetExhausted(String),
}

fn solve_all_corners_at_point(
    spec: &StanceSpec,
    a_mat: &[Vec<Ratio>],
    dx: Ratio,
    v: Ratio,
    steps_used: &mut usize,
    budget: Option<usize>,
) -> Result<PointCornersOutcome, RatError> {
    let corners = load_corners(spec);
    let mut witnesses: Vec<StanceCornerWitness> = Vec::with_capacity(4);
    for corner in corners {
        let rhs = rhs_for_corner_at_v(spec, corner, dx, v)?;
        match solve_box_lp_exact(
            a_mat,
            &rhs,
            &spec.force_floors_newton,
            &spec.capacities_newton,
            steps_used,
            budget,
        )? {
            BoxLpOutcome::Feasible(forces) => {
                let f4: [Ratio; 4] = forces.try_into().expect("4 forces");
                witnesses.push(StanceCornerWitness {
                    first_moment: corner,
                    support_torque: [corner[1], rat_neg(corner[0])?, Ratio::zero()],
                    forces_newton: f4,
                });
            }
            BoxLpOutcome::Infeasible {
                dual,
                support_beta,
                gap,
                ..
            } => {
                return Ok(PointCornersOutcome::Infeasible {
                    corner,
                    dual,
                    support_beta,
                    gap,
                });
            }
            BoxLpOutcome::BudgetExhausted { reason } => {
                return Ok(PointCornersOutcome::BudgetExhausted(reason));
            }
        }
    }
    Ok(PointCornersOutcome::AllFeasible(Box::new(
        witnesses.try_into().expect("4 corners"),
    )))
}

fn invert_v_interval_to_b(v_iv: RatInterval) -> Result<RatInterval, RatError> {
    // v = 1/b is strictly decreasing on (0, +inf):
    // v in [v_lo, v_hi] with (lc, uc) <=> b in [1/v_hi, 1/v_lo] with (uc, lc)!
    let b_lo = rat_inv(v_iv.hi)?;
    let b_hi = rat_inv(v_iv.lo)?;
    Ok(RatInterval {
        lo: b_lo,
        hi: b_hi,
        lo_closed: v_iv.hi_closed,
        hi_closed: v_iv.lo_closed,
    })
}

enum PerLoadParam {
    /// Varying `half_width_m` (`v = 1/b in [v_lo, v_hi]`), or a point stance (`v_lo == v_hi`).
    InverseHalfWidth {
        v_lo: Ratio,
        v_hi: Ratio,
        fixed_dx: Ratio,
    },
    /// Varying `center_shift_x_m` (`dx in [dx_lo, dx_hi]`) at fixed `b`.
    CenterShiftX {
        fixed_b: Ratio,
        fixed_v: Ratio,
        dx_lo: Ratio,
        dx_hi: Ratio,
    },
}

enum PerLoadCornerOutcome {
    Feasible(Box<StancePerLoadWitness>),
    Infeasible(Box<StanceExcludedRegion>),
    BudgetExhausted(String),
}

fn verify_per_load_witness(
    spec: &StanceSpec,
    witness: &StancePerLoadWitness,
) -> Result<(), RatError> {
    let b = witness.chosen_half_width_m;
    let dx = witness.chosen_center_shift_x_m;
    if b <= Ratio::zero() || b < spec.half_width_m.lo || b > spec.half_width_m.hi {
        return Err(RatError::InvalidFormat {
            input: format!("b={b}"),
            detail: "per-load stance witness half_width_m outside allowed family".to_owned(),
        });
    }
    if dx < spec.center_shift_x_m.lo || dx > spec.center_shift_x_m.hi {
        return Err(RatError::InvalidFormat {
            input: format!("dx={dx}"),
            detail: "per-load stance witness center_shift_x_m outside allowed family".to_owned(),
        });
    }
    for (j, (&fj, (&fl, &cap))) in witness
        .forces_newton
        .iter()
        .zip(
            spec.force_floors_newton
                .iter()
                .zip(spec.capacities_newton.iter()),
        )
        .enumerate()
    {
        if fj < fl || fj > cap {
            return Err(RatError::InvalidFormat {
                input: format!("f[{j}]={fj}"),
                detail: "per-load stance witness force outside [floor, capacity]".to_owned(),
            });
        }
    }
    let coords = rect_coordinates(spec.half_length_m, b, dx)?;
    let mut sum_f = Ratio::zero();
    let mut sum_px = Ratio::zero();
    let mut sum_py = Ratio::zero();
    for (coord, &fj) in coords.iter().zip(witness.forces_newton.iter()) {
        sum_f = rat_add(sum_f, fj)?;
        sum_px = rat_add(sum_px, rat_mul(coord[0], fj)?)?;
        sum_py = rat_add(sum_py, rat_mul(coord[1], fj)?)?;
    }
    if sum_f != spec.weight_newton
        || sum_px != witness.load_corner[0]
        || sum_py != witness.load_corner[1]
    {
        return Err(RatError::InvalidFormat {
            input: format!(
                "(W, Px, Py)=({sum_f}, {sum_px}, {sum_py}) != ({}, {}, {})",
                spec.weight_newton, witness.load_corner[0], witness.load_corner[1]
            ),
            detail: "per-load stance witness violated static equilibrium".to_owned(),
        });
    }
    Ok(())
}

/// Solve `A f = offset + t * slope` with `floor <= f <= cap` and `t in [lo, hi]` as one 3x5
/// exact-rational box LP (`A f - t * slope = offset`), covering varying `half_width_m`,
/// varying `center_shift_x_m`, and point designs (`lo == hi`).
fn solve_per_load_corner(
    spec: &StanceSpec,
    a_mat: &[Vec<Ratio>],
    param: &PerLoadParam,
    corner: [Ratio; 2],
    steps_used: &mut usize,
    budget: Option<usize>,
) -> Result<PerLoadCornerOutcome, RatError> {
    let (offset, slope, lo, hi) = match *param {
        PerLoadParam::InverseHalfWidth {
            v_lo,
            v_hi,
            fixed_dx,
        } => {
            let (offset, slope) = affine_rhs_for_corner_v(spec, corner, fixed_dx)?;
            (offset, slope, v_lo, v_hi)
        }
        PerLoadParam::CenterShiftX {
            fixed_v,
            dx_lo,
            dx_hi,
            ..
        } => {
            let offset = [
                spec.weight_newton,
                rat_div(corner[0], spec.half_length_m)?,
                rat_mul(corner[1], fixed_v)?,
            ];
            let slope = [
                Ratio::zero(),
                rat_neg(rat_div(spec.weight_newton, spec.half_length_m)?)?,
                Ratio::zero(),
            ];
            (offset, slope, dx_lo, dx_hi)
        }
    };

    let mut a_ext = Vec::with_capacity(a_mat.len());
    for (row, &s) in a_mat.iter().zip(slope.iter()) {
        let mut ext_row = Vec::with_capacity(row.len() + 1);
        ext_row.extend_from_slice(row);
        ext_row.push(rat_neg(s)?);
        a_ext.push(ext_row);
    }
    let mut floors_ext = Vec::with_capacity(spec.force_floors_newton.len() + 1);
    floors_ext.extend_from_slice(&spec.force_floors_newton);
    floors_ext.push(lo);
    let mut caps_ext = Vec::with_capacity(spec.capacities_newton.len() + 1);
    caps_ext.extend_from_slice(&spec.capacities_newton);
    caps_ext.push(hi);

    match solve_box_lp_exact(&a_ext, &offset, &floors_ext, &caps_ext, steps_used, budget)? {
        BoxLpOutcome::Feasible(sol) => {
            let [f0, f1, f2, f3, t]: [Ratio; 5] =
                sol.try_into().map_err(|_| RatError::InvalidFormat {
                    input: "affine stance LP solution".to_owned(),
                    detail: "expected 5 variables from 3x5 box LP".to_owned(),
                })?;
            let (b, dx) = match *param {
                PerLoadParam::InverseHalfWidth { fixed_dx, .. } => (rat_inv(t)?, fixed_dx),
                PerLoadParam::CenterShiftX { fixed_b, .. } => (fixed_b, t),
            };
            let witness = StancePerLoadWitness {
                load_corner: corner,
                chosen_half_width_m: b,
                chosen_center_shift_x_m: dx,
                forces_newton: [f0, f1, f2, f3],
            };
            verify_per_load_witness(spec, &witness)?;
            Ok(PerLoadCornerOutcome::Feasible(Box::new(witness)))
        }
        BoxLpOutcome::Infeasible { mut dual, .. } => {
            normalize_farkas_dual(&mut dual, a_mat)?;
            let check_endpoint = |t: Ratio, y: &[Ratio]| -> Result<([Ratio; 3], Ratio), RatError> {
                let rhs = [
                    rat_add(offset[0], rat_mul(slope[0], t)?)?,
                    rat_add(offset[1], rat_mul(slope[1], t)?)?,
                    rat_add(offset[2], rat_mul(slope[2], t)?)?,
                ];
                let (_, _, gap) = verify_farkas_box(
                    a_mat,
                    &rhs,
                    &spec.force_floors_newton,
                    &spec.capacities_newton,
                    y,
                )?;
                Ok((rhs, gap))
            };
            let (rhs_lo, gap_lo) = check_endpoint(lo, &dual)?;
            let (rhs_hi, gap_hi) = if lo == hi {
                (rhs_lo, gap_lo)
            } else {
                check_endpoint(hi, &dual)?
            };

            let (parameter, interval, farkas, explanation) = match *param {
                PerLoadParam::InverseHalfWidth { fixed_dx, .. } if lo == hi => {
                    let b_iv = spec.half_width_m.as_closed_interval();
                    (
                        "half_width_m",
                        b_iv,
                        StanceFarkasCertificateSpec::Fixed {
                            matrix: a_mat.to_vec(),
                            rhs_newton: rhs_lo.to_vec(),
                            multipliers: dual,
                            gap: gap_lo,
                        },
                        format!(
                            "even under reversed quantifiers (per-payload stance), fixed stance b={} m, dx={fixed_dx} m cannot carry load corner ({}, {}) (Farkas gap {gap_lo} N)",
                            b_iv.lo, corner[0], corner[1]
                        ),
                    )
                }
                PerLoadParam::InverseHalfWidth { .. } => {
                    let b_iv = spec.half_width_m.as_closed_interval();
                    let v_iv = RatInterval::closed(lo, hi).expect("v_lo <= v_hi");
                    (
                        "half_width_m",
                        b_iv,
                        StanceFarkasCertificateSpec::AffineInverseWidth {
                            matrix: a_mat.to_vec(),
                            parameter_name: "v".to_owned(),
                            offset: offset.to_vec(),
                            slope: slope.to_vec(),
                            v_interval: v_iv,
                            multipliers: dual,
                            gap_at_lower_v: gap_lo,
                            gap_at_upper_v: gap_hi,
                        },
                        format!(
                            "even under reversed quantifiers (per-payload stance), no half_width_m in {} (v = 1/b in {}) carries load corner ({}, {}) (affine Farkas gaps {gap_lo} N at v_lo, {gap_hi} N at v_hi)",
                            b_iv.bracket_string(),
                            v_iv.bracket_string(),
                            corner[0],
                            corner[1]
                        ),
                    )
                }
                PerLoadParam::CenterShiftX { fixed_b, .. } => {
                    let dx_iv = spec.center_shift_x_m.as_closed_interval();
                    let (tight_rhs, tight_gap) = if gap_lo <= gap_hi {
                        (rhs_lo, gap_lo)
                    } else {
                        (rhs_hi, gap_hi)
                    };
                    (
                        "center_shift_x_m",
                        dx_iv,
                        StanceFarkasCertificateSpec::Fixed {
                            matrix: a_mat.to_vec(),
                            rhs_newton: tight_rhs.to_vec(),
                            multipliers: dual,
                            gap: tight_gap,
                        },
                        format!(
                            "even under reversed quantifiers (per-payload stance), no center_shift_x_m in {} at b={fixed_b} m carries load corner ({}, {}) (Farkas gaps {gap_lo} N at dx_lo, {gap_hi} N at dx_hi)",
                            dx_iv.bracket_string(),
                            corner[0],
                            corner[1]
                        ),
                    )
                }
            };
            Ok(PerLoadCornerOutcome::Infeasible(Box::new(
                StanceExcludedRegion {
                    id: "stance-per-load-excluded".to_owned(),
                    parameter: parameter.to_owned(),
                    interval,
                    failing_load_corner: corner,
                    farkas,
                    explanation,
                },
            )))
        }
        BoxLpOutcome::BudgetExhausted { reason } => {
            Ok(PerLoadCornerOutcome::BudgetExhausted(reason))
        }
    }
}

/// Solve a rectangular stance mission family via exact rational LP + parametric dual cuts.
pub fn solve_stance_family(
    spec: &StanceSpec,
    quantifiers: QuantifierOrder,
    budget_steps: Option<usize>,
) -> Result<StanceSolveResult, RatError> {
    let a_mat = normalized_rect_matrix();
    let mut steps_used = 0usize;
    let mut included = Vec::new();
    let mut excluded = Vec::new();
    let mut undecided = Vec::new();
    let mut per_load_witnesses = Vec::new();
    let mut budget_exhausted = false;
    let mut exact_boundary_m: Option<Ratio> = None;
    let mut boundary_included: Option<bool> = None;

    // Reversed quantifiers: `forall loads in load_box, exists stance in family`.
    //
    // Why 4-corner feasibility is exact for the entire axis-aligned load box (including across
    // `P_y = 0`): let `K = {(m_x, m_y) : A f = (W, m_x, m_y), floor <= f <= cap}` be the compact
    // convex feasible normalized-moment polygon, with vertical slices `K(m_x) = [L(m_x), U(m_x)]`
    // (`L` convex, `U` concave).
    // - Point or varying `center_shift_x_m`: feasible loads `{(a*m_x + W*dx, b*m_y)}` form a
    //   linear image of the convex set `K x [dx_lo, dx_hi]`, hence convex in `(P_x, P_y)`.
    // - Varying `half_width_m` (`b in [b_lo, b_hi]`, `0 < b_lo <= b_hi`): each vertical slice
    //   `Y(m_x) = union_{b} [b*L(m_x), b*U(m_x)]` is a single closed interval, and each horizontal
    //   slice `{m_x : c in Y(m_x)}` (for `c > 0`, `c = 0`, or `c < 0`) is defined by
    //   `L(m_x) <= c_hi` and `U(m_x) >= c_lo`, hence a convex interval. Thus the feasible load
    //   set is orthogonally convex, so `[px_lo, px_hi] x [py_lo, py_hi]` lies inside it iff all 4
    //   corners do (covering every interior point, including `P_y = 0`).
    if quantifiers == QuantifierOrder::PerWorldExists {
        if spec.half_length_m <= Ratio::zero()
            || spec.half_width_m.lo <= Ratio::zero()
            || spec.half_width_m.lo > spec.half_width_m.hi
            || spec.center_shift_x_m.lo > spec.center_shift_x_m.hi
            || spec.weight_newton <= Ratio::zero()
            || (!spec.half_width_m.is_point() && !spec.center_shift_x_m.is_point())
        {
            return Err(RatError::InvalidFormat {
                input: format!(
                    "half_length={}, half_width={}..{}, center_shift_x={}..{}, weight={}",
                    spec.half_length_m,
                    spec.half_width_m.lo,
                    spec.half_width_m.hi,
                    spec.center_shift_x_m.lo,
                    spec.center_shift_x_m.hi,
                    spec.weight_newton
                ),
                detail: "invalid or doubly-varying stance specification".to_owned(),
            });
        }

        let (param, param_name, param_iv) = if !spec.center_shift_x_m.is_point() {
            let fixed_b = spec.half_width_m.lo;
            (
                PerLoadParam::CenterShiftX {
                    fixed_b,
                    fixed_v: rat_inv(fixed_b)?,
                    dx_lo: spec.center_shift_x_m.lo,
                    dx_hi: spec.center_shift_x_m.hi,
                },
                "center_shift_x_m",
                spec.center_shift_x_m.as_closed_interval(),
            )
        } else {
            (
                PerLoadParam::InverseHalfWidth {
                    v_lo: rat_inv(spec.half_width_m.hi)?,
                    v_hi: rat_inv(spec.half_width_m.lo)?,
                    fixed_dx: spec.center_shift_x_m.lo,
                },
                "half_width_m",
                spec.half_width_m.as_closed_interval(),
            )
        };

        for corner in load_corners(spec) {
            match solve_per_load_corner(
                spec,
                &a_mat,
                &param,
                corner,
                &mut steps_used,
                budget_steps,
            )? {
                PerLoadCornerOutcome::Feasible(witness) => {
                    per_load_witnesses.push(*witness);
                }
                PerLoadCornerOutcome::Infeasible(region) => {
                    excluded.push(*region);
                    break;
                }
                PerLoadCornerOutcome::BudgetExhausted(reason) => {
                    budget_exhausted = true;
                    undecided.push(StanceUndecidedRegion {
                        id: "stance-per-load-undecided".to_owned(),
                        parameter: param_name.to_owned(),
                        interval: param_iv,
                        reason,
                    });
                    break;
                }
            }
        }

        if excluded.is_empty() && !budget_exhausted && per_load_witnesses.len() == 4 {
            // Package the per-load witness summary as an included reversed-quantifier cell.
            let first = &per_load_witnesses[0];
            let mut vertex_vec = Vec::with_capacity(4);
            for w in &per_load_witnesses {
                vertex_vec.push(StanceCornerWitness {
                    first_moment: w.load_corner,
                    support_torque: [w.load_corner[1], rat_neg(w.load_corner[0])?, Ratio::zero()],
                    forces_newton: w.forces_newton,
                });
            }
            let vertices: [StanceCornerWitness; 4] = vertex_vec.try_into().expect("4 corners");
            included.push(StanceIncludedRegion {
                id: "stance-per-load-included".to_owned(),
                parameter: param_name.to_owned(),
                interval: param_iv,
                witness_half_width_m: first.chosen_half_width_m,
                witness_center_shift_x_m: first.chosen_center_shift_x_m,
                coordinates_m: rect_coordinates(
                    spec.half_length_m,
                    first.chosen_half_width_m,
                    first.chosen_center_shift_x_m,
                )?,
                vertices,
                upper_endpoint_half_width_m: None,
                upper_endpoint_coordinates_m: None,
                upper_endpoint_vertices: None,
            });
        }
        return Ok(StanceSolveResult {
            model: spec.model.clone(),
            ports: spec.ports.clone(),
            half_length_m: spec.half_length_m,
            weight_newton: spec.weight_newton,
            capacities_newton: spec.capacities_newton,
            force_floors_newton: spec.force_floors_newton,
            load_px: spec.load_px,
            load_py: spec.load_py,
            quantifiers,
            quantifier_echo: quantifiers
                .plain_english(MissionTemplate::Stance)
                .to_owned(),
            exact_boundary_m,
            boundary_included,
            included,
            excluded,
            undecided,
            per_load_witnesses,
            steps_used,
            budget_exhausted,
            safe_mode: budget_exhausted.then_some(SafeModeOutcome::PreserveUnresolvedRemainder),
        });
    }

    // Normal quantifiers (`exists stance forall loads`):
    // Case A: Varying `center_shift_x_m` at fixed `half_width_m` (exact parametric split over `dx`).
    if !spec.center_shift_x_m.is_point() {
        let b = spec.half_width_m.lo;
        let v = rat_inv(b)?;
        let mut worklist = vec![spec.center_shift_x_m.as_closed_interval()];
        let mut idx = 0usize;
        while let Some(dx_iv) = worklist.pop() {
            idx += 1;
            // Test both endpoints of `dx_iv`: by convexity in `dx`, if all 4 corners are feasible
            // at both `dx_lo` and `dx_hi`, every `dx in dx_iv` is feasible!
            let lo_res = solve_all_corners_at_point(
                spec,
                &a_mat,
                dx_iv.lo,
                v,
                &mut steps_used,
                budget_steps,
            )?;
            let lo_verts = match lo_res {
                PointCornersOutcome::AllFeasible(verts) => *verts,
                PointCornersOutcome::BudgetExhausted(reason) => {
                    budget_exhausted = true;
                    undecided.push(StanceUndecidedRegion {
                        id: format!("stance-dx-undecided-{idx}"),
                        parameter: "center_shift_x_m".to_owned(),
                        interval: dx_iv,
                        reason,
                    });
                    continue;
                }
                PointCornersOutcome::Infeasible {
                    corner,
                    dual,
                    support_beta,
                    gap,
                } => {
                    // Affine RHS in `dx`: `offset = [W, P_x/a, P_y/b]`, `slope = [0, -W/a, 0]`.
                    let offset = [
                        spec.weight_newton,
                        rat_div(corner[0], spec.half_length_m)?,
                        rat_mul(corner[1], v)?,
                    ];
                    let slope = [
                        Ratio::zero(),
                        rat_neg(rat_div(spec.weight_newton, spec.half_length_m)?)?,
                        Ratio::zero(),
                    ];
                    let y_off = dot(&dual, &offset)?;
                    let y_slp = dot(&dual, &slope)?;
                    let alpha = rat_sub(y_off, support_beta)?;
                    if y_slp.is_zero() {
                        excluded.push(StanceExcludedRegion {
                            id: format!("stance-dx-excluded-{idx}"),
                            parameter: "center_shift_x_m".to_owned(),
                            interval: dx_iv,
                            failing_load_corner: corner,
                            farkas: StanceFarkasCertificateSpec::Fixed {
                                matrix: a_mat.clone(),
                                rhs_newton: rhs_for_corner_at_v(spec, corner, dx_iv.lo, v)?
                                    .to_vec(),
                                multipliers: dual,
                                gap,
                            },
                            explanation: format!(
                                "no center shift dx in {} carries load corner ({}, {})",
                                dx_iv.bracket_string(),
                                corner[0],
                                corner[1]
                            ),
                        });
                    } else {
                        // `alpha + y_slp * dx > 0`
                        let dx_star = rat_div(rat_neg(alpha)?, y_slp)?;
                        let (exc_part, rem_part) = if y_slp > Ratio::zero() {
                            (
                                RatInterval::new(dx_star, dx_iv.hi, false, dx_iv.hi_closed)
                                    .and_then(|iv| iv.intersect(dx_iv)),
                                RatInterval::new(dx_iv.lo, dx_star, dx_iv.lo_closed, true)
                                    .and_then(|iv| iv.intersect(dx_iv)),
                            )
                        } else {
                            (
                                RatInterval::new(dx_iv.lo, dx_star, dx_iv.lo_closed, false)
                                    .and_then(|iv| iv.intersect(dx_iv)),
                                RatInterval::new(dx_star, dx_iv.hi, true, dx_iv.hi_closed)
                                    .and_then(|iv| iv.intersect(dx_iv)),
                            )
                        };
                        if let Some(exc) = exc_part {
                            let rep = exc.pick_point(true)?;
                            let rhs_rep = rhs_for_corner_at_v(spec, corner, rep, v)?;
                            let (_, _, rep_gap) = verify_farkas_box(
                                &a_mat,
                                &rhs_rep,
                                &spec.force_floors_newton,
                                &spec.capacities_newton,
                                &dual,
                            )?;
                            excluded.push(StanceExcludedRegion {
                                id: format!("stance-dx-excluded-{idx}"),
                                parameter: "center_shift_x_m".to_owned(),
                                interval: exc,
                                failing_load_corner: corner,
                                farkas: StanceFarkasCertificateSpec::Fixed {
                                    matrix: a_mat.clone(),
                                    rhs_newton: rhs_rep.to_vec(),
                                    multipliers: dual,
                                    gap: rep_gap,
                                },
                                explanation: format!(
                                    "Farkas dual excludes center_shift_x in {} on load corner ({}, {})",
                                    exc.bracket_string(),
                                    corner[0],
                                    corner[1]
                                ),
                            });
                        }
                        if let Some(rem) = rem_part
                            && rem != dx_iv
                        {
                            worklist.push(rem);
                        }
                    }
                    continue;
                }
            };

            if dx_iv.is_point() {
                included.push(StanceIncludedRegion {
                    id: format!("stance-dx-included-{idx}"),
                    parameter: "center_shift_x_m".to_owned(),
                    interval: dx_iv,
                    witness_half_width_m: b,
                    witness_center_shift_x_m: dx_iv.lo,
                    coordinates_m: rect_coordinates(spec.half_length_m, b, dx_iv.lo)?,
                    vertices: lo_verts,
                    upper_endpoint_half_width_m: None,
                    upper_endpoint_coordinates_m: None,
                    upper_endpoint_vertices: None,
                });
                continue;
            }

            let hi_res = solve_all_corners_at_point(
                spec,
                &a_mat,
                dx_iv.hi,
                v,
                &mut steps_used,
                budget_steps,
            )?;
            match hi_res {
                PointCornersOutcome::AllFeasible(hi_verts) => {
                    included.push(StanceIncludedRegion {
                        id: format!("stance-dx-included-{idx}"),
                        parameter: "center_shift_x_m".to_owned(),
                        interval: dx_iv,
                        witness_half_width_m: b,
                        witness_center_shift_x_m: dx_iv.lo,
                        coordinates_m: rect_coordinates(spec.half_length_m, b, dx_iv.lo)?,
                        vertices: lo_verts,
                        upper_endpoint_half_width_m: Some(b),
                        upper_endpoint_coordinates_m: Some(rect_coordinates(
                            spec.half_length_m,
                            b,
                            dx_iv.hi,
                        )?),
                        upper_endpoint_vertices: Some(*hi_verts),
                    });
                }
                PointCornersOutcome::BudgetExhausted(reason) => {
                    budget_exhausted = true;
                    undecided.push(StanceUndecidedRegion {
                        id: format!("stance-dx-undecided-{idx}"),
                        parameter: "center_shift_x_m".to_owned(),
                        interval: dx_iv,
                        reason,
                    });
                }
                PointCornersOutcome::Infeasible {
                    corner,
                    dual,
                    support_beta,
                    ..
                } => {
                    let offset = [
                        spec.weight_newton,
                        rat_div(corner[0], spec.half_length_m)?,
                        rat_mul(corner[1], v)?,
                    ];
                    let slope = [
                        Ratio::zero(),
                        rat_neg(rat_div(spec.weight_newton, spec.half_length_m)?)?,
                        Ratio::zero(),
                    ];
                    let alpha = rat_sub(dot(&dual, &offset)?, support_beta)?;
                    let y_slp = dot(&dual, &slope)?;
                    if !y_slp.is_zero() {
                        let dx_star = rat_div(rat_neg(alpha)?, y_slp)?;
                        let (exc_part, rem_part) = if y_slp > Ratio::zero() {
                            (
                                RatInterval::new(dx_star, dx_iv.hi, false, dx_iv.hi_closed)
                                    .and_then(|iv| iv.intersect(dx_iv)),
                                RatInterval::new(dx_iv.lo, dx_star, dx_iv.lo_closed, true)
                                    .and_then(|iv| iv.intersect(dx_iv)),
                            )
                        } else {
                            (
                                RatInterval::new(dx_iv.lo, dx_star, dx_iv.lo_closed, false)
                                    .and_then(|iv| iv.intersect(dx_iv)),
                                RatInterval::new(dx_star, dx_iv.hi, true, dx_iv.hi_closed)
                                    .and_then(|iv| iv.intersect(dx_iv)),
                            )
                        };
                        if let Some(exc) = exc_part {
                            let rep = exc.pick_point(false)?;
                            let rhs_rep = rhs_for_corner_at_v(spec, corner, rep, v)?;
                            let (_, _, rep_gap) = verify_farkas_box(
                                &a_mat,
                                &rhs_rep,
                                &spec.force_floors_newton,
                                &spec.capacities_newton,
                                &dual,
                            )?;
                            excluded.push(StanceExcludedRegion {
                                id: format!("stance-dx-excluded-{idx}"),
                                parameter: "center_shift_x_m".to_owned(),
                                interval: exc,
                                failing_load_corner: corner,
                                farkas: StanceFarkasCertificateSpec::Fixed {
                                    matrix: a_mat.clone(),
                                    rhs_newton: rhs_rep.to_vec(),
                                    multipliers: dual,
                                    gap: rep_gap,
                                },
                                explanation: format!(
                                    "Farkas dual excludes center_shift_x in {} on load corner ({}, {})",
                                    exc.bracket_string(),
                                    corner[0],
                                    corner[1]
                                ),
                            });
                        }
                        if let Some(rem) = rem_part
                            && rem != dx_iv
                        {
                            worklist.push(rem);
                        }
                    }
                }
            }
        }
        return Ok(StanceSolveResult {
            model: spec.model.clone(),
            ports: spec.ports.clone(),
            half_length_m: spec.half_length_m,
            weight_newton: spec.weight_newton,
            capacities_newton: spec.capacities_newton,
            force_floors_newton: spec.force_floors_newton,
            load_px: spec.load_px,
            load_py: spec.load_py,
            quantifiers,
            quantifier_echo: quantifiers
                .plain_english(MissionTemplate::Stance)
                .to_owned(),
            exact_boundary_m,
            boundary_included,
            included,
            excluded,
            undecided,
            per_load_witnesses,
            steps_used,
            budget_exhausted,
            safe_mode: budget_exhausted.then_some(SafeModeOutcome::PreserveUnresolvedRemainder),
        });
    }

    // Case B: Exact parametric decomposition over `half_width_m in [b_lo, b_hi]` via `v = 1/b`.
    let dx = spec.center_shift_x_m.lo;
    let v_lo = rat_inv(spec.half_width_m.hi)?;
    let v_hi = rat_inv(spec.half_width_m.lo)?;
    let mut worklist = vec![RatInterval::closed(v_lo, v_hi).expect("v_lo <= v_hi")];
    let mut region_counter = 0usize;

    while let Some(v_iv) = worklist.pop() {
        region_counter += 1;
        if region_counter > 64 {
            budget_exhausted = true;
            undecided.push(StanceUndecidedRegion {
                id: format!("stance-undecided-{region_counter}"),
                parameter: "half_width_m".to_owned(),
                interval: invert_v_interval_to_b(v_iv)?,
                reason: "parametric region limit reached".to_owned(),
            });
            break;
        }

        // Probe the high-v endpoint first (narrowest stance `b = 1/v_hi`, highest `|P_y|/b`).
        let hi_probe =
            solve_all_corners_at_point(spec, &a_mat, dx, v_iv.hi, &mut steps_used, budget_steps)?;
        match hi_probe {
            PointCornersOutcome::BudgetExhausted(reason) => {
                budget_exhausted = true;
                undecided.push(StanceUndecidedRegion {
                    id: format!("stance-undecided-{region_counter}"),
                    parameter: "half_width_m".to_owned(),
                    interval: invert_v_interval_to_b(v_iv)?,
                    reason,
                });
                continue;
            }
            PointCornersOutcome::Infeasible {
                corner,
                dual,
                support_beta,
                gap,
            } => {
                let b_iv_full = invert_v_interval_to_b(v_iv)?;
                if v_iv.is_point() {
                    let rhs_pt = rhs_for_corner_at_v(spec, corner, dx, v_iv.hi)?;
                    excluded.push(StanceExcludedRegion {
                        id: format!("stance-excluded-{region_counter}"),
                        parameter: "half_width_m".to_owned(),
                        interval: b_iv_full,
                        failing_load_corner: corner,
                        farkas: StanceFarkasCertificateSpec::Fixed {
                            matrix: a_mat.clone(),
                            rhs_newton: rhs_pt.to_vec(),
                            multipliers: dual,
                            gap,
                        },
                        explanation: format!(
                            "fixed stance b={} m is excluded by exact Farkas dual on load corner ({}, {}) with gap {gap} N",
                            b_iv_full.lo, corner[0], corner[1]
                        ),
                    });
                    continue;
                }
                let (offset, slope) = affine_rhs_for_corner_v(spec, corner, dx)?;
                let alpha = rat_sub(dot(&dual, &offset)?, support_beta)?;
                let gamma = dot(&dual, &slope)?;
                if gamma.is_zero() {
                    // Constant exclusion over the entire interval!
                    excluded.push(StanceExcludedRegion {
                        id: format!("stance-excluded-{region_counter}"),
                        parameter: "half_width_m".to_owned(),
                        interval: b_iv_full,
                        failing_load_corner: corner,
                        farkas: StanceFarkasCertificateSpec::AffineInverseWidth {
                            matrix: a_mat.clone(),
                            parameter_name: "v".to_owned(),
                            offset: offset.to_vec(),
                            slope: slope.to_vec(),
                            v_interval: v_iv,
                            multipliers: dual,
                            gap_at_lower_v: alpha,
                            gap_at_upper_v: alpha,
                        },
                        explanation: format!(
                            "constant Farkas dual excludes every b in {} (v in {}) on load corner ({}, {}) with gap {alpha} N",
                            b_iv_full.bracket_string(),
                            v_iv.bracket_string(),
                            corner[0],
                            corner[1]
                        ),
                    });
                    continue;
                }
                // Solve `alpha + gamma * v == 0` => `v_star = -alpha / gamma`.
                let v_star = rat_div(rat_neg(alpha)?, gamma)?;
                let (exc_v_opt, rem_v_opt) = if gamma > Ratio::zero() {
                    // `gap(v) > 0 <=> v > v_star`: open at `v_star`, closed at `v_hi`.
                    (
                        RatInterval::new(v_star, v_iv.hi, false, v_iv.hi_closed)
                            .and_then(|iv| iv.intersect(v_iv)),
                        RatInterval::new(v_iv.lo, v_star, v_iv.lo_closed, true)
                            .and_then(|iv| iv.intersect(v_iv)),
                    )
                } else {
                    // `gap(v) > 0 <=> v < v_star` (unreachable when failing at `v_hi` unless whole interval fails).
                    (
                        RatInterval::new(v_iv.lo, v_star, v_iv.lo_closed, false)
                            .and_then(|iv| iv.intersect(v_iv)),
                        RatInterval::new(v_star, v_iv.hi, true, v_iv.hi_closed)
                            .and_then(|iv| iv.intersect(v_iv)),
                    )
                };
                if let Some(exc_v) = exc_v_opt {
                    let gap_lo = rat_add(alpha, rat_mul(gamma, exc_v.lo)?)?;
                    let gap_hi = rat_add(alpha, rat_mul(gamma, exc_v.hi)?)?;
                    let exc_b = invert_v_interval_to_b(exc_v)?;
                    if v_star > v_iv.lo && v_star <= v_iv.hi {
                        exact_boundary_m = Some(rat_inv(v_star)?);
                    }
                    excluded.push(StanceExcludedRegion {
                        id: format!("stance-excluded-{region_counter}"),
                        parameter: "half_width_m".to_owned(),
                        interval: exc_b,
                        failing_load_corner: corner,
                        farkas: StanceFarkasCertificateSpec::AffineInverseWidth {
                            matrix: a_mat.clone(),
                            parameter_name: "v".to_owned(),
                            offset: offset.to_vec(),
                            slope: slope.to_vec(),
                            v_interval: exc_v,
                            multipliers: dual,
                            gap_at_lower_v: gap_lo,
                            gap_at_upper_v: gap_hi,
                        },
                        explanation: format!(
                            "one affine-RHS Farkas dual excludes b in {} (v = 1/b in {}) on load corner ({}, {}); exact threshold is b = {} m (open on excluded side)",
                            exc_b.bracket_string(),
                            exc_v.bracket_string(),
                            corner[0],
                            corner[1],
                            rat_inv(v_star)?
                        ),
                    });
                }
                if let Some(rem_v) = rem_v_opt
                    && rem_v != v_iv
                {
                    worklist.push(rem_v);
                }
                continue;
            }
            PointCornersOutcome::AllFeasible(hi_v_verts) => {
                // `v_iv.hi` (narrowest stance `b_lo = 1/v_iv.hi`) is feasible!
                let hi_v_verts = *hi_v_verts;
                let b_iv = invert_v_interval_to_b(v_iv)?;
                if v_iv.is_point() {
                    if exact_boundary_m == Some(b_iv.lo) {
                        boundary_included = Some(true);
                    }
                    included.push(StanceIncludedRegion {
                        id: format!("stance-included-{region_counter}"),
                        parameter: "half_width_m".to_owned(),
                        interval: b_iv,
                        witness_half_width_m: b_iv.lo,
                        witness_center_shift_x_m: dx,
                        coordinates_m: rect_coordinates(spec.half_length_m, b_iv.lo, dx)?,
                        vertices: hi_v_verts,
                        upper_endpoint_half_width_m: None,
                        upper_endpoint_coordinates_m: None,
                        upper_endpoint_vertices: None,
                    });
                    continue;
                }
                // Also verify `v_iv.lo` (widest stance `b_hi = 1/v_iv.lo`): by convexity of
                // `{d : exists f in [lo, cap], A f = d}`, feasibility at both `v_lo` and `v_hi`
                // certifies every `v in [v_lo, v_hi]` (hence every `b in [1/v_hi, 1/v_lo]`).
                let lo_probe = solve_all_corners_at_point(
                    spec,
                    &a_mat,
                    dx,
                    v_iv.lo,
                    &mut steps_used,
                    budget_steps,
                )?;
                match lo_probe {
                    PointCornersOutcome::AllFeasible(lo_v_verts) => {
                        if exact_boundary_m == Some(b_iv.lo) {
                            boundary_included = Some(true);
                        }
                        included.push(StanceIncludedRegion {
                            id: format!("stance-included-{region_counter}"),
                            parameter: "half_width_m".to_owned(),
                            interval: b_iv,
                            witness_half_width_m: b_iv.lo,
                            witness_center_shift_x_m: dx,
                            coordinates_m: rect_coordinates(spec.half_length_m, b_iv.lo, dx)?,
                            vertices: hi_v_verts,
                            upper_endpoint_half_width_m: Some(b_iv.hi),
                            upper_endpoint_coordinates_m: Some(rect_coordinates(
                                spec.half_length_m,
                                b_iv.hi,
                                dx,
                            )?),
                            upper_endpoint_vertices: Some(*lo_v_verts),
                        });
                    }
                    PointCornersOutcome::BudgetExhausted(reason) => {
                        budget_exhausted = true;
                        undecided.push(StanceUndecidedRegion {
                            id: format!("stance-undecided-{region_counter}"),
                            parameter: "half_width_m".to_owned(),
                            interval: b_iv,
                            reason,
                        });
                    }
                    PointCornersOutcome::Infeasible {
                        corner,
                        dual,
                        support_beta,
                        ..
                    } => {
                        // Asymmetric load box where smaller `v` (larger `b`) fails: split at `v_star`!
                        let (offset, slope) = affine_rhs_for_corner_v(spec, corner, dx)?;
                        let alpha = rat_sub(dot(&dual, &offset)?, support_beta)?;
                        let gamma = dot(&dual, &slope)?;
                        if !gamma.is_zero() {
                            let v_star = rat_div(rat_neg(alpha)?, gamma)?;
                            if let Some(exc_v) =
                                RatInterval::new(v_iv.lo, v_star, v_iv.lo_closed, false)
                                    .and_then(|iv| iv.intersect(v_iv))
                            {
                                let exc_b = invert_v_interval_to_b(exc_v)?;
                                let gap_lo = rat_add(alpha, rat_mul(gamma, exc_v.lo)?)?;
                                let gap_hi = rat_add(alpha, rat_mul(gamma, exc_v.hi)?)?;
                                excluded.push(StanceExcludedRegion {
                                    id: format!("stance-excluded-{region_counter}"),
                                    parameter: "half_width_m".to_owned(),
                                    interval: exc_b,
                                    failing_load_corner: corner,
                                    farkas: StanceFarkasCertificateSpec::AffineInverseWidth {
                                        matrix: a_mat.clone(),
                                        parameter_name: "v".to_owned(),
                                        offset: offset.to_vec(),
                                        slope: slope.to_vec(),
                                        v_interval: exc_v,
                                        multipliers: dual,
                                        gap_at_lower_v: gap_lo,
                                        gap_at_upper_v: gap_hi,
                                    },
                                    explanation: format!(
                                        "affine-RHS Farkas dual excludes b in {} on load corner ({}, {})",
                                        exc_b.bracket_string(),
                                        corner[0],
                                        corner[1]
                                    ),
                                });
                            }
                            if let Some(rem_v) =
                                RatInterval::new(v_star, v_iv.hi, true, v_iv.hi_closed)
                                    .and_then(|iv| iv.intersect(v_iv))
                                && rem_v != v_iv
                            {
                                worklist.push(rem_v);
                            }
                        }
                    }
                }
            }
        }
    }

    // Sort regions deterministically by lower interval bound.
    included.sort_by_key(|r| r.interval.lo);
    excluded.sort_by_key(|r| r.interval.lo);
    undecided.sort_by_key(|r| r.interval.lo);

    Ok(StanceSolveResult {
        model: spec.model.clone(),
        ports: spec.ports.clone(),
        half_length_m: spec.half_length_m,
        weight_newton: spec.weight_newton,
        capacities_newton: spec.capacities_newton,
        force_floors_newton: spec.force_floors_newton,
        load_px: spec.load_px,
        load_py: spec.load_py,
        quantifiers,
        quantifier_echo: quantifiers
            .plain_english(MissionTemplate::Stance)
            .to_owned(),
        exact_boundary_m,
        boundary_included,
        included,
        excluded,
        undecided,
        per_load_witnesses,
        steps_used,
        budget_exhausted,
        safe_mode: budget_exhausted.then_some(SafeModeOutcome::PreserveUnresolvedRemainder),
    })
}
