//! Exact & tolerance-bounded oracle library for Appendix D.7: Estimation, control and safety (`N12-47`).
//!
//! Pure `std` + `crate::compendium::rat` (`D0` deterministic, zero `unsafe`, zero production
//! crate imports). Implements all seven D.7 rows: exact rational Cayley `SO(3)` invariant
//! error dynamics, attitude error `e_R`, unit-normalized temporal-logic robustness with both
//! offline brute-force and streaming monotonic-deque window semantics (`Undetermined` on
//! uncovered windows), exact rational energy budget, 1D interval tube inclusion with signed
//! Pontryagin erosion, exact rational `≤ 2n`-breakpoint single-row shield with KKT check, and
//! exact rational residual-risk bound over finite episode models.

use std::collections::VecDeque;

use crate::compendium::rat::{
    Mat3, Rat, Vec3, dot3, hat3, mat3_add, mat3_eye, mat3_mul, mat3_scale, mat3_sub, mat3_trace,
    mat3_transpose, mat3_vec, r, ri, vec3_scale, vee3,
};

// ============================================================================
// Row 1: Invariant error on SO(3) stepped by exact rational Cayley maps
// ============================================================================

/// Exact rational Cayley map `cay(w) = (I + ŵ/2)(I − ŵ/2)⁻¹ = I + (2 / (1 + ‖v‖²))(v̂ + v̂²)`
/// with `v = w / 2`. Always yields an exact orthogonal `SO(3)` matrix with `cay(w)⁻¹ = cay(w)ᵀ`.
#[must_use]
pub fn cayley_so3(w: &Vec3) -> Mat3 {
    let half = r(1, 2);
    let v = vec3_scale(&half, w);
    let norm2 = dot3(&v, &v);
    let denom = &Rat::one() + &norm2;
    let coeff = &ri(2) / &denom;
    let v_hat = hat3(&v);
    let v_hat_sq = mat3_mul(&v_hat, &v_hat);
    let delta = mat3_scale(&coeff, &mat3_add(&v_hat, &v_hat_sq));
    mat3_add(&mat3_eye(), &delta)
}

/// Exact integer rotation matrix `R_z(π/2)`.
#[must_use]
pub fn rot_z_pos_90() -> Mat3 {
    [
        [ri(0), ri(-1), ri(0)],
        [ri(1), ri(0), ri(0)],
        [ri(0), ri(0), ri(1)],
    ]
}

/// Exact integer rotation matrix `R_z(−π/2)`.
#[must_use]
pub fn rot_z_neg_90() -> Mat3 {
    [
        [ri(0), ri(1), ri(0)],
        [ri(-1), ri(0), ri(0)],
        [ri(0), ri(0), ri(1)],
    ]
}

/// Exact integer rotation matrix `R_z(π)`.
#[must_use]
pub fn rot_z_180() -> Mat3 {
    [
        [ri(-1), ri(0), ri(0)],
        [ri(0), ri(-1), ri(0)],
        [ri(0), ri(0), ri(1)],
    ]
}

/// Left-invariant error `η = X̂ᵀ · X` on `SO(3)`.
#[must_use]
pub fn left_invariant_error(x_hat: &Mat3, x_true: &Mat3) -> Mat3 {
    mat3_mul(&mat3_transpose(x_hat), x_true)
}

/// Right-invariant error `η_R = X · X̂ᵀ` on `SO(3)`.
#[must_use]
pub fn right_invariant_error(x_true: &Mat3, x_hat: &Mat3) -> Mat3 {
    mat3_mul(x_true, &mat3_transpose(x_hat))
}

/// State-independent left-invariant error recursion on `SO(3)`:
/// `η_{k+1} = cay(h · ω̃_k)ᵀ · η_k · cay(h · ω_k)`.
#[must_use]
pub fn so3_invariant_error_step(eta: &Mat3, h: &Rat, omega_true: &Vec3, omega_meas: &Vec3) -> Mat3 {
    let c_true = cayley_so3(&vec3_scale(h, omega_true));
    let c_meas_inv = mat3_transpose(&cayley_so3(&vec3_scale(h, omega_meas)));
    mat3_mul(&mat3_mul(&c_meas_inv, eta), &c_true)
}

/// Simulate one exact Cayley step of both true attitude `X_{k+1} = X_k · cay(h · ω_k)`
/// and estimated attitude `X̂_{k+1} = X̂_k · cay(h · ω̃_k)`.
#[must_use]
pub fn so3_attitude_and_estimate_step(
    x_true: &Mat3,
    x_hat: &Mat3,
    h: &Rat,
    omega_true: &Vec3,
    omega_meas: &Vec3,
) -> (Mat3, Mat3) {
    let c_true = cayley_so3(&vec3_scale(h, omega_true));
    let c_meas = cayley_so3(&vec3_scale(h, omega_meas));
    (mat3_mul(x_true, &c_true), mat3_mul(x_hat, &c_meas))
}

/// Linearized rotation-vector proxy `ξ = (η − ηᵀ)^∨` (obeys `ξ_{k+1} = Cᵀ · ξ_k` when `δ = 0`).
#[must_use]
pub fn skew_vee_of_error(eta: &Mat3) -> Vec3 {
    vee3(&mat3_sub(eta, &mat3_transpose(eta)))
}

/// Additive matrix error `e = X − X̂` (negative control: depends on `X̂` when `δ ≠ 0`).
#[must_use]
pub fn additive_matrix_error(x_true: &Mat3, x_hat: &Mat3) -> Mat3 {
    mat3_sub(x_true, x_hat)
}

/// Exact trace `tr(R)` of a 3×3 rational matrix (constant when error angle is constant).
#[must_use]
pub fn so3_trace(r_mat: &Mat3) -> Rat {
    mat3_trace(r_mat)
}

/// Exact `C⁻¹ · ξ = Cᵀ · ξ` update for the conjugated rotation-vector recursion.
#[must_use]
pub fn conjugate_xi_step(c: &Mat3, xi: &Vec3) -> Vec3 {
    mat3_vec(&mat3_transpose(c), xi)
}

// ============================================================================
// Row 2: Attitude error e_R = 1/2 * (R_d^T R - R^T R_d)^v
// ============================================================================

/// Exact rational attitude error `e_R = ½ · (R_dᵀ R − Rᵀ R_d)^∨`.
#[must_use]
pub fn attitude_error_q(r_d: &Mat3, r_cur: &Mat3) -> Vec3 {
    let rdt_r = mat3_mul(&mat3_transpose(r_d), r_cur);
    let rt_rd = mat3_transpose(&rdt_r);
    let skew = mat3_sub(&rdt_r, &rt_rd);
    vec3_scale(&r(1, 2), &vee3(&skew))
}

/// Floating-point 3×3 matrix multiply.
#[must_use]
pub fn mat3_mul_f64(a: &[[f64; 3]; 3], b: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut out = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            out[i][j] = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j];
        }
    }
    out
}

/// Rodrigues rotation matrix `exp(θ · n̂)` for a unit axis `n` and angle `θ` (rad).
#[must_use]
pub fn rodrigues_f64(unit_axis: [f64; 3], theta: f64) -> [[f64; 3]; 3] {
    let [nx, ny, nz] = unit_axis;
    let c = theta.cos();
    let s = theta.sin();
    let omc = 1.0 - c;
    [
        [
            c + nx * nx * omc,
            nx * ny * omc - nz * s,
            nx * nz * omc + ny * s,
        ],
        [
            ny * nx * omc + nz * s,
            c + ny * ny * omc,
            ny * nz * omc - nx * s,
        ],
        [
            nz * nx * omc - ny * s,
            nz * ny * omc + nx * s,
            c + nz * nz * omc,
        ],
    ]
}

/// Compendium D.7 Row 2 oracle: attitude error `e_R = ½ · (R_dᵀ R − Rᵀ R_d)^∨` in `f64`.
#[must_use]
pub fn attitude_error_f64(r_d: &[[f64; 3]; 3], r_cur: &[[f64; 3]; 3]) -> [f64; 3] {
    let mut rdt_r = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            rdt_r[i][j] =
                r_d[0][i] * r_cur[0][j] + r_d[1][i] * r_cur[1][j] + r_d[2][i] * r_cur[2][j];
        }
    }
    [
        0.5 * (rdt_r[2][1] - rdt_r[1][2]),
        0.5 * (rdt_r[0][2] - rdt_r[2][0]),
        0.5 * (rdt_r[1][0] - rdt_r[0][1]),
    ]
}

/// Euclidean norm `‖e_R‖₂`.
#[must_use]
pub fn vec3_norm_f64(v: [f64; 3]) -> f64 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

/// Geodesic angle `θ ∈ [0, π]` between `R_d` and `R`: `arccos((tr(R_dᵀ R) − 1) / 2)`.
#[must_use]
pub fn attitude_geodesic_angle_f64(r_d: &[[f64; 3]; 3], r_cur: &[[f64; 3]; 3]) -> f64 {
    let mut tr = 0.0;
    for i in 0..3 {
        for k in 0..3 {
            tr += r_d[k][i] * r_cur[k][i];
        }
    }
    ((tr - 1.0) * 0.5).clamp(-1.0, 1.0).acos()
}

// ============================================================================
// Row 3: Requirement robustness (unit-normalized atoms, offline & streaming deque)
// ============================================================================

/// Three-valued temporal-logic robustness outcome (`Known(ρ)` or `Undetermined` on uncovered windows).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Robustness {
    Known(Rat),
    Undetermined,
}

/// Boolean decision implied by a robustness value (`ρ > 0` => Sat, `ρ < 0` => Viol, `ρ == 0` => Boundary).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RobustnessSign {
    Satisfied,
    Violated,
    BoundaryInconclusive,
    Undetermined,
}

impl Robustness {
    #[must_use]
    pub fn sign(&self) -> RobustnessSign {
        match self {
            Self::Undetermined => RobustnessSign::Undetermined,
            Self::Known(v) if v.is_pos() => RobustnessSign::Satisfied,
            Self::Known(v) if v.is_neg() => RobustnessSign::Violated,
            Self::Known(_) => RobustnessSign::BoundaryInconclusive,
        }
    }
}

/// Unit-normalized atom robustness `ρ = ψ / s` for predicate `ψ(x) ≥ 0` with strictly positive scale `s`.
#[must_use]
pub fn atom_robustness(psi: &Rat, scale: &Rat) -> Rat {
    assert!(
        scale.is_pos(),
        "declared robustness scale must be strictly positive"
    );
    psi / scale
}

/// Negation `¬φ`: `−ρ`.
#[must_use]
pub fn rob_not(a: &Robustness) -> Robustness {
    match a {
        Robustness::Known(v) => Robustness::Known(-v),
        Robustness::Undetermined => Robustness::Undetermined,
    }
}

/// Conjunction `φ₁ ∧ φ₂`: `min(ρ₁, ρ₂)` (propagates `Undetermined`).
#[must_use]
pub fn rob_and(a: &Robustness, b: &Robustness) -> Robustness {
    match (a, b) {
        (Robustness::Known(x), Robustness::Known(y)) => {
            Robustness::Known(if x <= y { x.clone() } else { y.clone() })
        }
        _ => Robustness::Undetermined,
    }
}

/// Disjunction `φ₁ ∨ φ₂`: `max(ρ₁, ρ₂)` (propagates `Undetermined`).
#[must_use]
pub fn rob_or(a: &Robustness, b: &Robustness) -> Robustness {
    match (a, b) {
        (Robustness::Known(x), Robustness::Known(y)) => {
            Robustness::Known(if x >= y { x.clone() } else { y.clone() })
        }
        _ => Robustness::Undetermined,
    }
}

/// Compendium D.7 Row 3 oracle (offline brute-force): bounded future `G_[0, W] φ` at tick `t`,
/// requiring all ticks `t..=t+W` to be covered; returns `Undetermined` if `t + W >= signal.len()`.
#[must_use]
pub fn always_future_bruteforce(signal: &[Rat], t: usize, window_ticks: usize) -> Robustness {
    let Some(end) = t.checked_add(window_ticks) else {
        return Robustness::Undetermined;
    };
    if end >= signal.len() {
        return Robustness::Undetermined;
    }
    let min_val = signal[t..=end]
        .iter()
        .min()
        .expect("nonempty covered window")
        .clone();
    Robustness::Known(min_val)
}

/// Offline brute-force bounded past `H_[0, W] φ` at tick `t`, requiring `t >= W` and `t < signal.len()`.
#[must_use]
pub fn historically_past_bruteforce(signal: &[Rat], t: usize, window_ticks: usize) -> Robustness {
    if t < window_ticks || t >= signal.len() {
        return Robustness::Undetermined;
    }
    let start = t - window_ticks;
    let min_val = signal[start..=t]
        .iter()
        .min()
        .expect("nonempty covered window")
        .clone();
    Robustness::Known(min_val)
}

/// Offline brute-force bounded eventually `F_[0, W] φ` at tick `t`.
#[must_use]
pub fn eventually_future_bruteforce(signal: &[Rat], t: usize, window_ticks: usize) -> Robustness {
    let Some(end) = t.checked_add(window_ticks) else {
        return Robustness::Undetermined;
    };
    if end >= signal.len() {
        return Robustness::Undetermined;
    }
    let max_val = signal[t..=end]
        .iter()
        .max()
        .expect("nonempty covered window")
        .clone();
    Robustness::Known(max_val)
}

/// Negative control: truncated future minimum that evaluates `min(signal[t..])` even when
/// `t + window_ticks >= signal.len()` instead of returning `Undetermined`.
#[must_use]
pub fn always_future_wrong_truncated(signal: &[Rat], t: usize, window_ticks: usize) -> Robustness {
    if t >= signal.len() {
        return Robustness::Undetermined;
    }
    let end = t.saturating_add(window_ticks).min(signal.len() - 1);
    let min_val = signal[t..=end]
        .iter()
        .min()
        .expect("nonempty slice")
        .clone();
    Robustness::Known(min_val)
}

/// Streaming monotonic-deque sliding-window minimum for `H_[0, W]` (equivalently `G_[0, W]`
/// emitted with horizon delay `W`). Bounded to at most `W + 1` entries.
#[derive(Debug, Clone)]
pub struct StreamingMinDeque {
    window_ticks: usize,
    deque: VecDeque<(usize, Rat)>,
    next_index: usize,
    max_len_observed: usize,
}

impl StreamingMinDeque {
    #[must_use]
    pub fn new(window_ticks: usize) -> Self {
        Self {
            window_ticks,
            deque: VecDeque::with_capacity(window_ticks.saturating_add(1)),
            next_index: 0,
            max_len_observed: 0,
        }
    }

    /// Push the next trace sample and return `H_[0, W]` at this tick (`Undetermined` until
    /// `W + 1` samples have arrived so the window `[t - W, t]` is fully covered).
    pub fn push(&mut self, value: Rat) -> Robustness {
        let idx = self.next_index;
        self.next_index += 1;
        let window_samples = self.window_ticks + 1;

        while let Some(&(front_idx, _)) = self.deque.front() {
            if front_idx + window_samples <= idx {
                self.deque.pop_front();
            } else {
                break;
            }
        }
        while let Some((_, back_val)) = self.deque.back() {
            if *back_val >= value {
                self.deque.pop_back();
            } else {
                break;
            }
        }
        self.deque.push_back((idx, value));
        if self.deque.len() > self.max_len_observed {
            self.max_len_observed = self.deque.len();
        }

        if idx < self.window_ticks {
            Robustness::Undetermined
        } else {
            Robustness::Known(self.deque.front().expect("deque nonempty").1.clone())
        }
    }

    #[must_use]
    pub fn current_len(&self) -> usize {
        self.deque.len()
    }

    #[must_use]
    pub fn max_len_observed(&self) -> usize {
        self.max_len_observed
    }

    #[must_use]
    pub fn capacity_bound(&self) -> usize {
        self.window_ticks + 1
    }
}

/// Evaluate `G_[0, W]` across an entire trace using [`StreamingMinDeque`], returning one
/// [`Robustness`] per tick (`Undetermined` on the trailing `W` ticks whose future window is uncovered).
#[must_use]
pub fn always_future_streaming_deque(
    signal: &[Rat],
    window_ticks: usize,
) -> (Vec<Robustness>, usize) {
    let mut dq = StreamingMinDeque::new(window_ticks);
    let mut out = vec![Robustness::Undetermined; signal.len()];
    for (t, v) in signal.iter().enumerate() {
        let h_val = dq.push(v.clone());
        if t >= window_ticks {
            out[t - window_ticks] = h_val;
        }
    }
    (out, dq.max_len_observed())
}

// ============================================================================
// Row 4: Energy budget
// ============================================================================

/// Inputs to the guided-boundary energy budget (all exact rationals in SI: kg, m/s, W, s, J).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnergyBudgetInputs {
    pub m_cap_kg: Rat,
    pub v_mps: Rat,
    pub p_elec_w: Rat,
    pub t_cutoff_s: Rat,
    pub e_stored_j: Rat,
    pub e_gravity_j: Rat,
    pub e_other_j: Rat,
    pub e_reserve_j: Rat,
    pub w_abs_min_j: Rat,
}

/// Exact energy budget breakdown and admissibility verdict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnergyBudgetResult {
    pub e_kinetic_j: Rat,
    pub e_elec_j: Rat,
    pub total_energy_j: Rat,
    pub margin_j: Rat,
    pub admissible: bool,
}

/// Exact gravitational energy term `m · g · Δz` (`Δz = stroke · slope` or vertical sill drop).
#[must_use]
pub fn energy_gravity_j(mass_kg: &Rat, g_mps2: &Rat, height_drop_m: &Rat) -> Rat {
    &(mass_kg * g_mps2) * height_drop_m
}

/// Compendium D.7 Row 4 oracle: evaluate
/// `½·m_cap·v² + max(P_elec, 0)·t_cut + E_stored + E_gravity + E_other + E_reserve ≤ W_abs,min`.
#[must_use]
pub fn energy_budget_evaluate(inp: &EnergyBudgetInputs) -> EnergyBudgetResult {
    let e_kinetic_j = &(&r(1, 2) * &inp.m_cap_kg) * &(&inp.v_mps * &inp.v_mps);
    let p_pos = if inp.p_elec_w.is_pos() {
        inp.p_elec_w.clone()
    } else {
        Rat::zero()
    };
    let e_elec_j = &p_pos * &inp.t_cutoff_s;
    let total_energy_j = &(&(&(&(&e_kinetic_j + &e_elec_j) + &inp.e_stored_j) + &inp.e_gravity_j)
        + &inp.e_other_j)
        + &inp.e_reserve_j;
    let margin_j = &inp.w_abs_min_j - &total_energy_j;
    let admissible = !margin_j.is_neg();
    EnergyBudgetResult {
        e_kinetic_j,
        e_elec_j,
        total_energy_j,
        margin_j,
        admissible,
    }
}

/// Exact largest admissible electrical cutoff time `(W_abs,min − E_non_elec) / P_elec` (seconds).
/// Returns `None` if `P_elec ≤ 0`.
#[must_use]
pub fn energy_budget_max_cutoff_s(inp: &EnergyBudgetInputs) -> Option<Rat> {
    if !inp.p_elec_w.is_pos() {
        return None;
    }
    let e_kin = &(&r(1, 2) * &inp.m_cap_kg) * &(&inp.v_mps * &inp.v_mps);
    let fixed =
        &(&(&(&e_kin + &inp.e_stored_j) + &inp.e_gravity_j) + &inp.e_other_j) + &inp.e_reserve_j;
    let avail = &inp.w_abs_min_j - &fixed;
    Some(&avail / &inp.p_elec_w)
}

/// Negative control: energy budget that omits its gravity term (`e_gravity_j` forced to 0).
#[must_use]
pub fn energy_budget_without_gravity(inp: &EnergyBudgetInputs) -> EnergyBudgetResult {
    let mut dropped = inp.clone();
    dropped.e_gravity_j = Rat::zero();
    energy_budget_evaluate(&dropped)
}

// ============================================================================
// Row 5: Tube inclusion R_mn((K_m ⊕ E) ∩ G_mn, D) ⊆ K_n ⊖ (−E)
// ============================================================================

/// Exact closed rational interval `[lo, hi]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntervalQ {
    pub lo: Rat,
    pub hi: Rat,
}

impl IntervalQ {
    #[must_use]
    pub fn new(lo: Rat, hi: Rat) -> Self {
        assert!(lo <= hi, "IntervalQ requires lo <= hi");
        Self { lo, hi }
    }

    /// Minkowski sum `A ⊕ B = [a_lo + b_lo, a_hi + b_hi]`.
    #[must_use]
    pub fn minkowski_add(&self, rhs: &Self) -> Self {
        Self::new(&self.lo + &rhs.lo, &self.hi + &rhs.hi)
    }

    /// Negation `−E = [−e_hi, −e_lo]`.
    #[must_use]
    pub fn negate(&self) -> Self {
        Self::new(-&self.hi, -&self.lo)
    }

    /// Pontryagin difference `A ⊖ B = { x : x + B ⊆ A } = [a_lo − b_lo, a_hi − b_hi]`.
    /// Returns `None` if the eroded set is empty.
    #[must_use]
    pub fn pontryagin_sub(&self, rhs: &Self) -> Option<Self> {
        let lo = &self.lo - &rhs.lo;
        let hi = &self.hi - &rhs.hi;
        if lo <= hi {
            Some(Self { lo, hi })
        } else {
            None
        }
    }

    /// Intersection `A ∩ B`, returning `None` if disjoint.
    #[must_use]
    pub fn intersect(&self, rhs: &Self) -> Option<Self> {
        let lo = if self.lo >= rhs.lo {
            self.lo.clone()
        } else {
            rhs.lo.clone()
        };
        let hi = if self.hi <= rhs.hi {
            self.hi.clone()
        } else {
            rhs.hi.clone()
        };
        if lo <= hi {
            Some(Self { lo, hi })
        } else {
            None
        }
    }

    /// Check `self ⊆ other`.
    #[must_use]
    pub fn is_subset_of(&self, other: &Self) -> bool {
        other.lo <= self.lo && self.hi <= other.hi
    }

    /// Check membership `x ∈ self`.
    #[must_use]
    pub fn contains(&self, x: &Rat) -> bool {
        self.lo <= *x && *x <= self.hi
    }
}

/// Compendium D.7 Row 5 oracle: exact 1D tube inclusion check
/// `((K_m ⊕ E) ∩ G_mn) ⊕ D ⊆ K_n ⊖ (−E)` under identity reset with disturbance `D`.
#[must_use]
pub fn tube_inclusion_holds_1d(
    k_m: &IntervalQ,
    e: &IntervalQ,
    guard: Option<&IntervalQ>,
    disturbance: &IntervalQ,
    k_n: &IntervalQ,
) -> bool {
    let true_states = k_m.minkowski_add(e);
    let enabled = match guard {
        Some(g) => match true_states.intersect(g) {
            Some(iv) => iv,
            None => return true, // guard vacuously disabled
        },
        None => true_states,
    };
    let next_true = enabled.minkowski_add(disturbance);
    let neg_e = e.negate();
    let Some(target_eroded) = k_n.pontryagin_sub(&neg_e) else {
        return false;
    };
    next_true.is_subset_of(&target_eroded)
}

/// Negative control: wrong erosion sign `K_n ⊖ E` instead of `K_n ⊖ (−E)`.
#[must_use]
pub fn tube_inclusion_wrong_erosion_sign_1d(
    k_m: &IntervalQ,
    e: &IntervalQ,
    guard: Option<&IntervalQ>,
    disturbance: &IntervalQ,
    k_n: &IntervalQ,
) -> bool {
    let true_states = k_m.minkowski_add(e);
    let enabled = match guard {
        Some(g) => match true_states.intersect(g) {
            Some(iv) => iv,
            None => return true,
        },
        None => true_states,
    };
    let next_true = enabled.minkowski_add(disturbance);
    let Some(wrong_eroded) = k_n.pontryagin_sub(e) else {
        return false;
    };
    next_true.is_subset_of(&wrong_eroded)
}

// ============================================================================
// Row 6: Single-row shield u(λ) = clip(u_π + λ·R⁻¹·a, lo, hi)
// ============================================================================

/// Exact rational solution to the box-constrained single-row shield projection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShieldSolution {
    pub lambda: Rat,
    pub u: Vec<Rat>,
    pub breakpoints: Vec<Rat>,
}

/// Evaluate `u(λ) = clip(u_π + λ · R⁻¹ · a, lo, hi)` coordinatewise in exact rationals.
#[must_use]
pub fn shield_u_of_lambda(
    r_diag: &[Rat],
    u_pi: &[Rat],
    a: &[Rat],
    lo: &[Rat],
    hi: &[Rat],
    lambda: &Rat,
) -> Vec<Rat> {
    let n = u_pi.len();
    assert_eq!(r_diag.len(), n);
    assert_eq!(a.len(), n);
    assert_eq!(lo.len(), n);
    assert_eq!(hi.len(), n);
    (0..n)
        .map(|i| {
            assert!(r_diag[i].is_pos(), "diagonal metric R must be positive");
            assert!(lo[i] <= hi[i], "box requires lo <= hi");
            let raw = &u_pi[i] + &(lambda * &(&a[i] / &r_diag[i]));
            if raw < lo[i] {
                lo[i].clone()
            } else if raw > hi[i] {
                hi[i].clone()
            } else {
                raw
            }
        })
        .collect()
}

/// Dot product `aᵀ u` in exact rationals.
#[must_use]
pub fn dot_q(a: &[Rat], u: &[Rat]) -> Rat {
    assert_eq!(a.len(), u.len());
    let mut acc = Rat::zero();
    for (ai, ui) in a.iter().zip(u.iter()) {
        acc = &acc + &(ai * ui);
    }
    acc
}

/// Collect all strictly positive breakpoints of `u(λ)` (at most `2n` of them), sorted and deduplicated.
#[must_use]
pub fn shield_positive_breakpoints(
    r_diag: &[Rat],
    u_pi: &[Rat],
    a: &[Rat],
    lo: &[Rat],
    hi: &[Rat],
) -> Vec<Rat> {
    let n = u_pi.len();
    let mut bps = Vec::with_capacity(2 * n);
    for i in 0..n {
        assert!(r_diag[i].is_pos());
        assert!(lo[i] <= hi[i]);
        if a[i].is_zero() {
            continue;
        }
        let d_i = &a[i] / &r_diag[i];
        let lam_lo = &(&lo[i] - &u_pi[i]) / &d_i;
        let lam_hi = &(&hi[i] - &u_pi[i]) / &d_i;
        if lam_lo.is_pos() {
            bps.push(lam_lo);
        }
        if lam_hi.is_pos() {
            bps.push(lam_hi);
        }
    }
    bps.sort();
    bps.dedup();
    bps
}

/// Compendium D.7 Row 6 oracle: exact least `λ ≥ 0` with `aᵀ u(λ) ≥ b` by sorting the at-most-`2n`
/// breakpoints and interpolating linearly on the active segment. Returns `None` if the row is
/// infeasible on the box `[lo, hi]`.
#[must_use]
pub fn single_row_shield_exact(
    r_diag: &[Rat],
    u_pi: &[Rat],
    a: &[Rat],
    b: &Rat,
    lo: &[Rat],
    hi: &[Rat],
) -> Option<ShieldSolution> {
    let bps = shield_positive_breakpoints(r_diag, u_pi, a, lo, hi);
    let mut knots = Vec::with_capacity(bps.len() + 1);
    knots.push(Rat::zero());
    knots.extend(bps.iter().cloned());

    let u0 = shield_u_of_lambda(r_diag, u_pi, a, lo, hi, &knots[0]);
    let f0 = dot_q(a, &u0);
    if f0 >= *b {
        return Some(ShieldSolution {
            lambda: Rat::zero(),
            u: u0,
            breakpoints: bps,
        });
    }

    let mut prev_lam = knots[0].clone();
    let mut prev_f = f0;
    for next_lam in knots.iter().skip(1) {
        let u_next = shield_u_of_lambda(r_diag, u_pi, a, lo, hi, next_lam);
        let f_next = dot_q(a, &u_next);
        if f_next >= *b {
            let df = &f_next - &prev_f;
            let lam_star = if df.is_zero() {
                prev_lam
            } else {
                let frac = &(b - &prev_f) / &df;
                &prev_lam + &(&frac * &(next_lam - &prev_lam))
            };
            let u_star = shield_u_of_lambda(r_diag, u_pi, a, lo, hi, &lam_star);
            return Some(ShieldSolution {
                lambda: lam_star,
                u: u_star,
                breakpoints: bps,
            });
        }
        prev_lam = next_lam.clone();
        prev_f = f_next;
    }

    // All coordinates with a_i != 0 are saturated beyond the last breakpoint, so no larger
    // value of a^T u(lambda) is achievable on [lo, hi].
    None
}

/// Verify all KKT conditions for `min ½(u − u_π)ᵀ R (u − u_π)` subject to `lo ≤ u ≤ hi, aᵀ u ≥ b`.
#[must_use]
pub fn verify_shield_kkt(
    r_diag: &[Rat],
    u_pi: &[Rat],
    a: &[Rat],
    b: &Rat,
    lo: &[Rat],
    hi: &[Rat],
    sol: &ShieldSolution,
) -> bool {
    if sol.lambda.is_neg() {
        return false;
    }
    let val = dot_q(a, &sol.u);
    if val < *b {
        return false;
    }
    // Complementary slackness: λ · (aᵀ u − b) == 0.
    if !(&sol.lambda * &(&val - b)).is_zero() {
        return false;
    }
    // Primal box feasibility and normal-cone stationarity.
    for i in 0..u_pi.len() {
        let ui = &sol.u[i];
        if *ui < lo[i] || *ui > hi[i] {
            return false;
        }
        // Gradient of Lagrangian: g_i = R_ii * (u_i - u_pi_i) - lambda * a_i.
        let grad_i = &(&r_diag[i] * &(ui - &u_pi[i])) - &(&sol.lambda * &a[i]);
        let at_lo = *ui == lo[i];
        let at_hi = *ui == hi[i];
        if !at_lo && !at_hi && !grad_i.is_zero() {
            return false;
        }
        if at_lo && !at_hi && grad_i.is_neg() {
            return false;
        }
        if at_hi && !at_lo && grad_i.is_pos() {
            return false;
        }
    }
    true
}

/// Negative control: unconstrained projection onto `aᵀ u ≥ b` followed by box clipping.
/// Returns `(u_projected_unconstrained, u_clipped)`.
#[must_use]
pub fn shield_wrong_project_then_clip(
    r_diag: &[Rat],
    u_pi: &[Rat],
    a: &[Rat],
    b: &Rat,
    lo: &[Rat],
    hi: &[Rat],
) -> (Vec<Rat>, Vec<Rat>) {
    let n = u_pi.len();
    let cur = dot_q(a, u_pi);
    let u_proj = if cur >= *b {
        u_pi.to_vec()
    } else {
        let mut denom = Rat::zero();
        for i in 0..n {
            denom = &denom + &(&(&a[i] * &a[i]) / &r_diag[i]);
        }
        let lam = &(b - &cur) / &denom;
        (0..n)
            .map(|i| &u_pi[i] + &(&lam * &(&a[i] / &r_diag[i])))
            .collect()
    };
    let u_clip = (0..n)
        .map(|i| {
            if u_proj[i] < lo[i] {
                lo[i].clone()
            } else if u_proj[i] > hi[i] {
                hi[i].clone()
            } else {
                u_proj[i].clone()
            }
        })
        .collect();
    (u_proj, u_clip)
}

/// Check quantifier order for a 1D robust safety band `|u + w| ≤ band` on `u ∈ [lo, hi]` and
/// finite disturbance set `W`:
/// - Correct `∃u ∈ [lo, hi] ∀w ∈ W: |u + w| ≤ band` requires
///   `max(lo, max_w(-band - w)) ≤ min(hi, min_w(band - w))`.
/// - Wrong `∀w ∈ W ∃u ∈ [lo, hi]: |u + w| ≤ band` only checks each `w` separately and falsely
///   certifies sets where different `w` require incompatible `u`.
#[must_use]
pub fn shield_quantifier_exists_u_forall_w(lo: &Rat, hi: &Rat, band: &Rat, w_set: &[Rat]) -> bool {
    assert!(!w_set.is_empty() && lo <= hi && !band.is_neg());
    let mut u_min = lo.clone();
    let mut u_max = hi.clone();
    for w in w_set {
        let req_lo = &(-band) - w;
        let req_hi = band - w;
        if req_lo > u_min {
            u_min = req_lo;
        }
        if req_hi < u_max {
            u_max = req_hi;
        }
    }
    u_min <= u_max
}

#[must_use]
pub fn shield_wrong_quantifier_forall_w_exists_u(
    lo: &Rat,
    hi: &Rat,
    band: &Rat,
    w_set: &[Rat],
) -> bool {
    assert!(!w_set.is_empty() && lo <= hi && !band.is_neg());
    w_set.iter().all(|w| {
        let req_lo = &(-band) - w;
        let req_hi = band - w;
        let eff_lo = if req_lo > *lo { req_lo } else { lo.clone() };
        let eff_hi = if req_hi < *hi { req_hi } else { hi.clone() };
        eff_lo <= eff_hi
    })
}

// ============================================================================
// Row 7: Residual risk of a shield
// ============================================================================

/// One atomic episode outcome in a finite probability space.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpisodeOutcome {
    pub prob: Rat,
    pub n_breach: u64,
    pub n_alarm: u64,
    /// Number of breaches in this episode on which every monitor stayed silent
    /// (must satisfy `silent_breaches <= n_breach`, and `silent_breaches == n_breach` whenever `n_alarm == 0`).
    pub silent_breaches: u64,
    pub violation: bool,
}

/// Exact residual-risk quantities computed over a finite episode distribution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResidualRiskSummary {
    pub p_violation: Rat,
    pub e_n_breach: Rat,
    pub p_alarm_ge_1: Rat,
    pub delta_1_true: Rat,
    pub delta_2: Rat,
    pub delta_3: Rat,
    pub upper_bound: Rat,
    pub bound_holds: bool,
}

/// Compendium D.7 Row 7 oracle: exact residual-risk bound
/// `P(violation) ≤ E[N_breach]·δ₁ + P(N_alarm ≥ 1)·δ₂ + δ₃` over a finite episode model.
#[must_use]
pub fn residual_risk_evaluate(outcomes: &[EpisodeOutcome]) -> ResidualRiskSummary {
    let mut p_sum = Rat::zero();
    let mut p_violation = Rat::zero();
    let mut e_n_breach = Rat::zero();
    let mut e_silent_breach = Rat::zero();
    let mut p_alarm_ge_1 = Rat::zero();
    let mut p_viol_and_alarm = Rat::zero();
    let mut delta_3 = Rat::zero();

    for ep in outcomes {
        assert!(
            !ep.prob.is_neg(),
            "episode probability must be non-negative"
        );
        assert!(
            ep.silent_breaches <= ep.n_breach,
            "silent breaches cannot exceed total breaches"
        );
        if ep.n_alarm == 0 {
            assert_eq!(
                ep.silent_breaches, ep.n_breach,
                "when N_alarm == 0 every breach in the episode is silent"
            );
        }
        p_sum = &p_sum + &ep.prob;
        if ep.violation {
            p_violation = &p_violation + &ep.prob;
        }
        e_n_breach = &e_n_breach + &(&ep.prob * &ri(i64::try_from(ep.n_breach).expect("fits")));
        e_silent_breach =
            &e_silent_breach + &(&ep.prob * &ri(i64::try_from(ep.silent_breaches).expect("fits")));
        if ep.n_alarm >= 1 {
            p_alarm_ge_1 = &p_alarm_ge_1 + &ep.prob;
            if ep.violation {
                p_viol_and_alarm = &p_viol_and_alarm + &ep.prob;
            }
        } else if ep.n_breach == 0 && ep.violation {
            delta_3 = &delta_3 + &ep.prob;
        }
    }
    assert_eq!(p_sum, Rat::one(), "episode probabilities must sum to 1");

    let delta_1_true = if e_n_breach.is_zero() {
        Rat::zero()
    } else {
        &e_silent_breach / &e_n_breach
    };
    let delta_2 = if p_alarm_ge_1.is_zero() {
        Rat::zero()
    } else {
        &p_viol_and_alarm / &p_alarm_ge_1
    };
    let upper_bound = &(&(&e_n_breach * &delta_1_true) + &(&p_alarm_ge_1 * &delta_2)) + &delta_3;
    let bound_holds = p_violation <= upper_bound;

    ResidualRiskSummary {
        p_violation,
        e_n_breach,
        p_alarm_ge_1,
        delta_1_true,
        delta_2,
        delta_3,
        upper_bound,
        bound_holds,
    }
}

/// Negative control: estimate `δ₁` from the monitor's own alarms (`N_alarm ≥ 1` only, where the
/// monitor cannot observe silent breaches on episodes with `N_alarm == 0`), giving `δ₁_est = 0`
/// and an invalid bound whenever silent breaches cause violations.
#[must_use]
pub fn residual_risk_wrong_self_labeled_delta1(outcomes: &[EpisodeOutcome]) -> (Rat, Rat, bool) {
    let summary = residual_risk_evaluate(outcomes);
    // A monitor observing only its own alarmed episodes never sees silent breaches (alarms == 0)
    // and estimates delta_1 = 0.
    let delta_1_from_own_alarms = Rat::zero();
    let bad_bound = &(&(&summary.e_n_breach * &delta_1_from_own_alarms)
        + &(&summary.p_alarm_ge_1 * &summary.delta_2))
        + &summary.delta_3;
    let valid = summary.p_violation <= bad_bound;
    (delta_1_from_own_alarms, bad_bound, valid)
}
