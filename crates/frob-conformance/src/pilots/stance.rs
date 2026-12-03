#![deny(unsafe_code)]

//! Independent exact-rational re-derivation of the static stance family pilot
//! (`BD-042`, §25.22, §25.13, §25.5.3, §38.5 rows `PILOT-PT-01` and `PILOT-PT-02`,
//! `GATE-GAUNT-08`, construction C-32, theorem card T-22).
//!
//! Determinism class D0. Uses `frob_cert::rational::Rational` exclusively — zero
//! floating-point types appear anywhere in this module. Library functions print
//! nothing (rule L-7).

use std::fmt;

use frob_cert::rational::Rational;

/// Foot ordering `[++, +-, -+, --]` as sign pairs `(sx, sy)` in `{+1, -1}^2`.
pub const FOOT_SIGNS: [(i64, i64); 4] = [(1, 1), (1, -1), (-1, 1), (-1, -1)];

/// Standard mission vertical load in Newtons (`400 N`).
pub const STANDARD_WEIGHT_N: i64 = 400;

/// Standard half-dimensions of the CoM rectangle yield first moments `±60 N·m` (x)
/// and `±30 N·m` (y) under `400 N`.
pub const STANDARD_MISSION_MOMENTS: [(i64, i64); 4] = [(60, 30), (60, -30), (-60, 30), (-60, -30)];

/// Standard fixed x half-length reciprocal `u = 1/a = 3 m^-1` (`a = 1/3 m`).
pub const STANDARD_U_PER_M: i64 = 3;

/// Standard equal foot capacity `c = 160 N`.
pub const STANDARD_CAPACITY_N: i64 = 160;

/// Validation grid values for inverse half-lengths `u, v ∈ {2, 3, 4} m^-1`.
pub const GRID_UV_VALUES: [i64; 3] = [2, 3, 4];

/// Validation grid values for independent foot capacities `c_i ∈ {0, 80, 160, 240} N`.
pub const GRID_CAPACITY_VALUES: [i64; 4] = [0, 80, 160, 240];

/// Four-foot rectangular stance design parameterized in inverse half-lengths
/// `u = 1/a`, `v = 1/b` and independent normal capacities `[c_++, c_+-, c_-+, c_--]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StanceDesign {
    pub u: Rational,
    pub v: Rational,
    pub capacities: [Rational; 4],
}

impl StanceDesign {
    /// Construct from integer inverse half-lengths `(u, v)` and integer capacities.
    #[must_use]
    pub fn from_ints(u: i64, v: i64, capacities: [i64; 4]) -> Self {
        Self {
            u: Rational::from_i64(u),
            v: Rational::from_i64(v),
            capacities: capacities.map(Rational::from_i64),
        }
    }

    /// Half-length `a = 1/u` along x (metres).
    #[must_use]
    pub fn half_length_a(&self) -> Rational {
        self.u.recip().expect("u must be nonzero")
    }

    /// Half-width `b = 1/v` along y (metres).
    #[must_use]
    pub fn half_width_b(&self) -> Rational {
        self.v.recip().expect("v must be nonzero")
    }
}

/// Static vertical load `W` (N) and first moments `(P_x, P_y) = (W·x_c, W·y_c)` (N·m).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StanceWrench {
    pub weight: Rational,
    pub px: Rational,
    pub py: Rational,
}

impl StanceWrench {
    /// Construct from integer `(W, P_x, P_y)`.
    #[must_use]
    pub fn from_ints(weight: i64, px: i64, py: i64) -> Self {
        Self {
            weight: Rational::from_i64(weight),
            px: Rational::from_i64(px),
            py: Rational::from_i64(py),
        }
    }
}

/// Authority model under which foot normal reactions are generated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthorityModel {
    /// Each foot independently commands any normal reaction in `[0, c_i]`.
    IndependentCommanded,
    /// Four equal linear springs on rigid planar ground (`f_++ + f_-- = f_+- + f_-+`).
    PassiveEqualSprings,
}

/// Structured witness-checking failure returned by primal, dual, authority, or torque checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WitnessError {
    /// Primal witness failed total-force equilibrium.
    ForceBalance {
        expected: Box<Rational>,
        actual: Box<Rational>,
    },
    /// Primal witness failed x-moment equilibrium (`u·P_x`).
    XMomentBalance {
        expected: Box<Rational>,
        actual: Box<Rational>,
    },
    /// Primal witness failed y-moment equilibrium (`v·P_y`).
    YMomentBalance {
        expected: Box<Rational>,
        actual: Box<Rational>,
    },
    /// Primal witness violated a foot capacity bound `[0, c_i]`.
    CapacityBound {
        foot_index: usize,
        force: Box<Rational>,
        capacity: Box<Rational>,
    },
    /// Dual vector failed its algebraic identity or did not certify strict exclusion.
    NotAWitness { reason: String },
    /// Authority model mismatch (e.g. active certificate offered for passive suspension).
    AuthorityMismatch { reason: String },
    /// Offered support torque disagrees with right-handed `Σ r_i × (0, 0, f_i)`.
    SupportTorqueMismatch {
        expected: Box<[Rational; 3]>,
        offered: Box<[Rational; 3]>,
    },
}

impl fmt::Display for WitnessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ForceBalance { expected, actual } => {
                write!(
                    f,
                    "force balance mismatch: expected {expected}, got {actual}"
                )
            }
            Self::XMomentBalance { expected, actual } => {
                write!(
                    f,
                    "x-moment row mismatch: expected {expected}, got {actual}"
                )
            }
            Self::YMomentBalance { expected, actual } => {
                write!(
                    f,
                    "y-moment row mismatch: expected {expected}, got {actual}"
                )
            }
            Self::CapacityBound {
                foot_index,
                force,
                capacity,
            } => write!(
                f,
                "foot[{foot_index}] force {force} outside [0, {capacity}]"
            ),
            Self::NotAWitness { reason } => write!(f, "not-a-witness: {reason}"),
            Self::AuthorityMismatch { reason } => write!(f, "authority-mismatch: {reason}"),
            Self::SupportTorqueMismatch { expected, offered } => write!(
                f,
                "support-torque mismatch: expected ({}, {}, {}), offered ({}, {}, {})",
                expected[0], expected[1], expected[2], offered[0], offered[1], offered[2]
            ),
        }
    }
}

impl std::error::Error for WitnessError {}

/// One weak-screen false-approval counterexample (`BD-042` §3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WeakCounterexample {
    pub design: StanceDesign,
    pub wrench: StanceWrench,
    pub t_lo: Rational,
    pub t_hi: Rational,
}

/// One boundary vertex witness `(t_lo, t_hi, forces)` at `b = 3/14 m`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundaryWitness {
    pub wrench: StanceWrench,
    pub t_lo: Rational,
    pub t_hi: Rational,
    pub forces: [Rational; 4],
}

/// Complete exact-rational output of the static stance family pilot (`BD-042`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StancePilotReport {
    pub designs: usize,
    pub robust_feasible_designs: usize,
    pub states: usize,
    pub feasible_states_primal_verified: usize,
    pub exact_mismatches: usize,
    pub weak_false_approvals: usize,
    pub weak_counterexample: WeakCounterexample,
    pub exact_optimum_v: Rational,
    pub exact_minimum_halftrack_m: Rational,
    pub boundary_witnesses: [BoundaryWitness; 4],
    pub beyond_boundary_t_conflict: (Rational, Rational),
    pub adjustable_t_interval: (Rational, Rational),
    pub adjustable_midpoint_forces: [Rational; 4],
    pub passive_spring_forces: [Rational; 4],
    pub passive_spring_excess_n: Rational,
    pub support_torque_nm: [Rational; 3],
}

/// Return the four standard mission corner wrenches `(400, ±60, ±30)`.
#[must_use]
pub fn standard_mission_vertices() -> [StanceWrench; 4] {
    STANDARD_MISSION_MOMENTS.map(|(px, py)| StanceWrench::from_ints(STANDARD_WEIGHT_N, px, py))
}

/// Return the five grid load states: four mission vertices plus centroid `(400, 0, 0)`.
#[must_use]
pub fn grid_load_states() -> [StanceWrench; 5] {
    let verts = standard_mission_vertices();
    [
        verts[0].clone(),
        verts[1].clone(),
        verts[2].clone(),
        verts[3].clone(),
        StanceWrench::from_ints(STANDARD_WEIGHT_N, 0, 0),
    ]
}

// ---------------------------------------------------------------------------
// Exact arithmetic helpers (all infallible for small bounded rationals)
// ---------------------------------------------------------------------------

fn r_add(a: &Rational, b: &Rational) -> Rational {
    a.add(b).expect("exact rational add within bit limits")
}

fn r_sub(a: &Rational, b: &Rational) -> Rational {
    a.sub(b).expect("exact rational sub within bit limits")
}

fn r_mul(a: &Rational, b: &Rational) -> Rational {
    a.mul(b).expect("exact rational mul within bit limits")
}

fn r_div(a: &Rational, b: &Rational) -> Rational {
    a.div(b)
        .expect("exact rational div nonzero within bit limits")
}

fn r_max(a: Rational, b: Rational) -> Rational {
    if a >= b { a } else { b }
}

fn r_min(a: Rational, b: Rational) -> Rational {
    if a <= b { a } else { b }
}

fn r_half() -> Rational {
    Rational::from_i64_pair(1, 2).expect("1/2")
}

fn r_quarter() -> Rational {
    Rational::from_i64_pair(1, 4).expect("1/4")
}

fn cross3(a: &[Rational; 3], b: &[Rational; 3]) -> [Rational; 3] {
    [
        r_sub(&r_mul(&a[1], &b[2]), &r_mul(&a[2], &b[1])),
        r_sub(&r_mul(&a[2], &b[0]), &r_mul(&a[0], &b[2])),
        r_sub(&r_mul(&a[0], &b[1]), &r_mul(&a[1], &b[0])),
    ]
}

fn dot3(a: &[Rational; 3], b: &[Rational; 3]) -> Rational {
    let p0 = r_mul(&a[0], &b[0]);
    let p1 = r_mul(&a[1], &b[1]);
    let p2 = r_mul(&a[2], &b[2]);
    r_add(&r_add(&p0, &p1), &p2)
}

// ---------------------------------------------------------------------------
// Classifier 1: Exact one-parameter interval test on t = f_++
// ---------------------------------------------------------------------------

/// Compute exact bounds `(t_lo, t_hi)` for `t = f_++` in the one-parameter equilibrium
/// family `f = (t, r - t, s - t, W - r - s + t)`.
///
/// The state is feasible under independent foot capacities iff `t_lo <= t_hi`.
#[must_use]
pub fn interval_bounds(design: &StanceDesign, wrench: &StanceWrench) -> (Rational, Rational) {
    let half = r_half();
    let w = &wrench.weight;
    let r = r_mul(&r_add(w, &r_mul(&design.u, &wrench.px)), &half);
    let s = r_mul(&r_add(w, &r_mul(&design.v, &wrench.py)), &half);
    let r_plus_s_minus_w = r_sub(&r_add(&r, &s), w);

    let [c_pp, c_pm, c_mp, c_mm] = &design.capacities;
    let mut t_lo = Rational::zero();
    t_lo = r_max(t_lo, r_sub(&r, c_pm));
    t_lo = r_max(t_lo, r_sub(&s, c_mp));
    t_lo = r_max(t_lo, r_plus_s_minus_w.clone());

    let mut t_hi = c_pp.clone();
    t_hi = r_min(t_hi, r);
    t_hi = r_min(t_hi, s);
    t_hi = r_min(t_hi, r_add(c_mm, &r_plus_s_minus_w));

    (t_lo, t_hi)
}

/// Reconstruct the primal normal-force vector `f = [f_++, f_+-, f_-+, f_--]` for a given `t`.
#[must_use]
pub fn forces_from_t(design: &StanceDesign, wrench: &StanceWrench, t: &Rational) -> [Rational; 4] {
    let half = r_half();
    let w = &wrench.weight;
    let r = r_mul(&r_add(w, &r_mul(&design.u, &wrench.px)), &half);
    let s = r_mul(&r_add(w, &r_mul(&design.v, &wrench.py)), &half);
    let f_pp = t.clone();
    let f_pm = r_sub(&r, t);
    let f_mp = r_sub(&s, t);
    let f_mm = r_add(&r_sub(&r_sub(w, &r), &s), t);
    [f_pp, f_pm, f_mp, f_mm]
}

/// Exact Classifier 1 (interval test): returns `Some(midpoint_forces)` when feasible,
/// after verifying the reconstructed primal allocation directly against equilibrium and bounds.
#[must_use]
pub fn interval_feasible_allocation(
    design: &StanceDesign,
    wrench: &StanceWrench,
) -> Option<[Rational; 4]> {
    let (t_lo, t_hi) = interval_bounds(design, wrench);
    if t_lo > t_hi {
        return None;
    }
    let t_mid = r_mul(&r_add(&t_lo, &t_hi), &r_half());
    let forces = forces_from_t(design, wrench, &t_mid);
    verify_primal_witness(design, wrench, &forces).expect("reconstructed primal witness valid");
    Some(forces)
}

/// Exact Classifier 1 boolean predicate (`t_lo <= t_hi`).
#[must_use]
pub fn interval_feasible(design: &StanceDesign, wrench: &StanceWrench) -> bool {
    let (t_lo, t_hi) = interval_bounds(design, wrench);
    t_lo <= t_hi
}

// ---------------------------------------------------------------------------
// Classifier 2: Independent wrench-zonotope facet-support test
// ---------------------------------------------------------------------------

/// Exact Classifier 2 (zonotope facet-support test, written independently of Classifier 1):
/// forms the four physical wrench generators `g_i = (1, sx_i/u, sy_i/v)` and tests
/// `Σ_i min(0, c_i·(n·g_i)) <= n·w <= Σ_i max(0, c_i·(n·g_i))` for every generator pair
/// normal `n = g_j × g_k` (`0 <= j < k < 4`).
#[must_use]
pub fn zonotope_feasible(design: &StanceDesign, wrench: &StanceWrench) -> bool {
    let a = design.half_length_a();
    let b = design.half_width_b();
    let gens: [[Rational; 3]; 4] = FOOT_SIGNS.map(|(sx, sy)| {
        [
            Rational::one(),
            r_mul(&Rational::from_i64(sx), &a),
            r_mul(&Rational::from_i64(sy), &b),
        ]
    });
    let w = [wrench.weight.clone(), wrench.px.clone(), wrench.py.clone()];
    let zero = Rational::zero();

    for j in 0..4 {
        for k in (j + 1)..4 {
            let n = cross3(&gens[j], &gens[k]);
            if n[0].is_zero() && n[1].is_zero() && n[2].is_zero() {
                continue;
            }
            let mut lo = Rational::zero();
            let mut hi = Rational::zero();
            for i in 0..4 {
                let term = r_mul(&design.capacities[i], &dot3(&n, &gens[i]));
                if term < zero {
                    lo = r_add(&lo, &term);
                } else if term > zero {
                    hi = r_add(&hi, &term);
                }
            }
            let nw = dot3(&n, &w);
            if nw < lo || nw > hi {
                return false;
            }
        }
    }
    true
}

// ---------------------------------------------------------------------------
// Weak screen (registered negative control: support polygon + total capacity)
// ---------------------------------------------------------------------------

/// Weak screen: centre of mass inside support polygon (`u·|P_x| <= W`, `v·|P_y| <= W`)
/// and total capacity `Σ c_i >= W`.
#[must_use]
pub fn weak_screen_feasible(design: &StanceDesign, wrench: &StanceWrench) -> bool {
    let total_cap = design
        .capacities
        .iter()
        .fold(Rational::zero(), |acc, c| r_add(&acc, c));
    if total_cap < wrench.weight {
        return false;
    }
    let ux = r_mul(&design.u, &wrench.px.abs());
    let vy = r_mul(&design.v, &wrench.py.abs());
    ux <= wrench.weight && vy <= wrench.weight
}

/// True if `design` passes the weak screen on all four mission vertices.
#[must_use]
pub fn weak_screen_covers_mission(design: &StanceDesign, vertices: &[StanceWrench]) -> bool {
    vertices.iter().all(|w| weak_screen_feasible(design, w))
}

/// True if `design` is exact-feasible on all mission vertices.
#[must_use]
pub fn exact_covers_mission(design: &StanceDesign, vertices: &[StanceWrench]) -> bool {
    vertices.iter().all(|w| interval_feasible(design, w))
}

// ---------------------------------------------------------------------------
// Primal witness, dual exclusion, passive springs, authority, and torque checks
// ---------------------------------------------------------------------------

/// Verify a primal normal-force witness `f = [f_++, f_+-, f_-+, f_--]` against all three
/// equilibrium equations and per-foot capacity bounds `[0, c_i]`.
pub fn verify_primal_witness(
    design: &StanceDesign,
    wrench: &StanceWrench,
    forces: &[Rational; 4],
) -> Result<(), WitnessError> {
    let zero = Rational::zero();
    for (idx, (fi, ci)) in forces.iter().zip(design.capacities.iter()).enumerate() {
        if *fi < zero || fi > ci {
            return Err(WitnessError::CapacityBound {
                foot_index: idx,
                force: Box::new(fi.clone()),
                capacity: Box::new(ci.clone()),
            });
        }
    }

    let sum = r_add(
        &r_add(&forces[0], &forces[1]),
        &r_add(&forces[2], &forces[3]),
    );
    if sum != wrench.weight {
        return Err(WitnessError::ForceBalance {
            expected: Box::new(wrench.weight.clone()),
            actual: Box::new(sum),
        });
    }

    let x_lhs = r_sub(
        &r_add(&forces[0], &forces[1]),
        &r_add(&forces[2], &forces[3]),
    );
    let x_rhs = r_mul(&design.u, &wrench.px);
    if x_lhs != x_rhs {
        return Err(WitnessError::XMomentBalance {
            expected: Box::new(x_rhs),
            actual: Box::new(x_lhs),
        });
    }

    let y_lhs = r_sub(
        &r_add(&forces[0], &forces[2]),
        &r_add(&forces[1], &forces[3]),
    );
    let y_rhs = r_mul(&design.v, &wrench.py);
    if y_lhs != y_rhs {
        return Err(WitnessError::YMomentBalance {
            expected: Box::new(y_rhs),
            actual: Box::new(y_lhs),
        });
    }

    Ok(())
}

/// Evaluate `y^T A` for multiplier `y = [y_0, y_1, y_2]` against the three equilibrium rows
/// `[1, 1, 1, 1]`, `[1, 1, -1, -1]`, `[1, -1, 1, -1]`.
#[must_use]
pub fn dual_row_combination(y: &[Rational; 3]) -> [Rational; 4] {
    FOOT_SIGNS.map(|(sx, sy)| {
        let t0 = y[0].clone();
        let t1 = r_mul(&y[1], &Rational::from_i64(sx));
        let t2 = r_mul(&y[2], &Rational::from_i64(sy));
        r_add(&r_add(&t0, &t1), &t2)
    })
}

/// Evaluate `y^T rhs` for multiplier `y = [y_0, y_1, y_2]` and equilibrium rhs `[W, u·P_x, v·P_y]`.
#[must_use]
pub fn dual_rhs_value(design: &StanceDesign, wrench: &StanceWrench, y: &[Rational; 3]) -> Rational {
    let rhs = [
        wrench.weight.clone(),
        r_mul(&design.u, &wrench.px),
        r_mul(&design.v, &wrench.py),
    ];
    dot3(y, &rhs)
}

/// Verify a dual exclusion certificate `(y, expected_y_t_a)` for `(design, wrench)`.
///
/// Enforces exact row identity `y^T A == expected_y_t_a` (never accepting a perturbed
/// multiplier as a weaker bound) and strict infeasibility `y^T rhs > Σ_i max(0, (y^T A)_i) c_i`.
/// Returns `(y^T rhs, upper_bound)` on success.
pub fn verify_exclusion_dual(
    design: &StanceDesign,
    wrench: &StanceWrench,
    y: &[Rational; 3],
    expected_y_t_a: &[Rational; 4],
) -> Result<(Rational, Rational), WitnessError> {
    let yta = dual_row_combination(y);
    if &yta != expected_y_t_a {
        return Err(WitnessError::NotAWitness {
            reason: format!(
                "dual multiplier y^T A = [{}, {}, {}, {}] does not equal required [{}, {}, {}, {}]",
                yta[0],
                yta[1],
                yta[2],
                yta[3],
                expected_y_t_a[0],
                expected_y_t_a[1],
                expected_y_t_a[2],
                expected_y_t_a[3],
            ),
        });
    }

    let zero = Rational::zero();
    let mut upper = Rational::zero();
    for (ai, ci) in yta.iter().zip(design.capacities.iter()) {
        if *ai > zero {
            upper = r_add(&upper, &r_mul(ai, ci));
        }
    }
    let rhs_val = dual_rhs_value(design, wrench, y);
    if rhs_val <= upper {
        return Err(WitnessError::NotAWitness {
            reason: format!(
                "y^T rhs ({rhs_val}) does not strictly exceed capacity upper bound ({upper})"
            ),
        });
    }

    Ok((rhs_val, upper))
}

/// Solve the four-equation equal-spring passive suspension system exactly
/// (`3` equilibrium equations + planar compatibility `f_++ + f_-- = f_+- + f_-+`).
#[must_use]
pub fn passive_spring_forces(design: &StanceDesign, wrench: &StanceWrench) -> [Rational; 4] {
    let q = r_quarter();
    let w = &wrench.weight;
    let ux = r_mul(&design.u, &wrench.px);
    let vy = r_mul(&design.v, &wrench.py);

    let f_pp = r_mul(&r_add(&r_add(w, &ux), &vy), &q);
    let f_pm = r_mul(&r_sub(&r_add(w, &ux), &vy), &q);
    let f_mp = r_mul(&r_add(&r_sub(w, &ux), &vy), &q);
    let f_mm = r_mul(&r_sub(&r_sub(w, &ux), &vy), &q);
    [f_pp, f_pm, f_mp, f_mm]
}

/// Check whether a body's inclusion certificate proved under `certified_authority` is valid
/// under `claimed_authority` at `wrench`.
///
/// Rejects offering an independent-commanded inclusion certificate for a passive equal-spring
/// suspension (control CX-078 / CX-273).
pub fn verify_authority_inclusion(
    design: &StanceDesign,
    wrench: &StanceWrench,
    certified_authority: AuthorityModel,
    claimed_authority: AuthorityModel,
) -> Result<[Rational; 4], WitnessError> {
    if certified_authority != claimed_authority {
        return Err(WitnessError::AuthorityMismatch {
            reason: format!(
                "certificate proved under {certified_authority:?} cannot certify {claimed_authority:?}"
            ),
        });
    }
    match claimed_authority {
        AuthorityModel::IndependentCommanded => interval_feasible_allocation(design, wrench)
            .ok_or_else(|| WitnessError::NotAWitness {
                reason: "infeasible under independent commanded forces".to_owned(),
            }),
        AuthorityModel::PassiveEqualSprings => {
            let forces = passive_spring_forces(design, wrench);
            verify_primal_witness(design, wrench, &forces)?;
            Ok(forces)
        }
    }
}

/// Compute exact right-handed support torque `Σ r_i × (0, 0, f_i)` with `+z` up,
/// yielding `(P_y, -P_x, 0) N·m`.
#[must_use]
pub fn support_torque(design: &StanceDesign, forces: &[Rational; 4]) -> [Rational; 3] {
    let a = design.half_length_a();
    let b = design.half_width_b();
    let mut tau_x = Rational::zero();
    let mut tau_y = Rational::zero();
    for (&(sx, sy), fi) in FOOT_SIGNS.iter().zip(forces.iter()) {
        // r_i = (sx*a, sy*b, 0), F_i = (0, 0, f_i) => r_i × F_i = (sy*b*f_i, -sx*a*f_i, 0).
        let ry = r_mul(&Rational::from_i64(sy), &b);
        let rx = r_mul(&Rational::from_i64(sx), &a);
        tau_x = r_add(&tau_x, &r_mul(&ry, fi));
        tau_y = r_sub(&tau_y, &r_mul(&rx, fi));
    }
    [tau_x, tau_y, Rational::zero()]
}

/// Verify an offered support torque vector against right-handed `Σ r_i × (0, 0, f_i)`
/// (control CX-077: rejects passing first moment `(P_x, P_y, 0)` as torque).
pub fn verify_support_torque(
    design: &StanceDesign,
    forces: &[Rational; 4],
    offered: &[Rational; 3],
) -> Result<[Rational; 3], WitnessError> {
    let expected = support_torque(design, forces);
    if &expected != offered {
        return Err(WitnessError::SupportTorqueMismatch {
            expected: Box::new(expected),
            offered: Box::new(offered.clone()),
        });
    }
    Ok(expected)
}

/// Bisection-free exact algebraic solution of the binding boundary pair `t_lo(v) = c_++`
/// at vertex `(W, P_x, P_y) = (400, 60, 30)` with `u = 3` and `c = 160`:
/// `r = (W + u·P_x)/2 = 290`, `r + s(v) - W = 90 + (P_y/2)·v = c` => `v = (c - (r - W/2)) / (P_y/2) = 14/3`,
/// `b = 1/v = 3/14 m`.
///
/// Returns `(v_opt, b_min)` as exact rationals.
#[must_use]
pub fn solve_exact_boundary() -> (Rational, Rational) {
    let half = r_half();
    let w = Rational::from_i64(STANDARD_WEIGHT_N);
    let u = Rational::from_i64(STANDARD_U_PER_M);
    let px = Rational::from_i64(60);
    let py = Rational::from_i64(30);
    let c = Rational::from_i64(STANDARD_CAPACITY_N);

    let r = r_mul(&r_add(&w, &r_mul(&u, &px)), &half);
    let base = r_sub(&r, &r_mul(&w, &half)); // 290 - 200 = 90
    let slope = r_mul(&py, &half); // 15
    let v_opt = r_div(&r_sub(&c, &base), &slope); // (160 - 90) / 15 = 14/3
    let b_min = v_opt.recip().expect("v_opt nonzero"); // 3/14
    (v_opt, b_min)
}

/// Run the full exact-rational static stance family pilot re-derivation (`BD-042`).
#[must_use]
pub fn run_stance_pilot() -> StancePilotReport {
    let vertices = standard_mission_vertices();
    let loads = grid_load_states();

    let mut designs = 0usize;
    let mut robust_feasible_designs = 0usize;
    let mut states = 0usize;
    let mut feasible_states_primal_verified = 0usize;
    let mut exact_mismatches = 0usize;
    let mut weak_false_approvals = 0usize;
    let mut first_weak_cex: Option<WeakCounterexample> = None;

    for &u in &GRID_UV_VALUES {
        for &v in &GRID_UV_VALUES {
            for &c0 in &GRID_CAPACITY_VALUES {
                for &c1 in &GRID_CAPACITY_VALUES {
                    for &c2 in &GRID_CAPACITY_VALUES {
                        for &c3 in &GRID_CAPACITY_VALUES {
                            designs += 1;
                            let d = StanceDesign::from_ints(u, v, [c0, c1, c2, c3]);

                            let mut mission_exact_ok = true;
                            for (idx, w) in loads.iter().enumerate() {
                                states += 1;
                                let alloc = interval_feasible_allocation(&d, w);
                                let f1 = alloc.is_some();
                                let f2 = zonotope_feasible(&d, w);
                                if f1 != f2 {
                                    exact_mismatches += 1;
                                }
                                if f1 {
                                    feasible_states_primal_verified += 1;
                                }
                                if idx < 4 && !f1 {
                                    mission_exact_ok = false;
                                }
                            }

                            if mission_exact_ok {
                                robust_feasible_designs += 1;
                            } else if weak_screen_covers_mission(&d, &vertices) {
                                weak_false_approvals += 1;
                                if first_weak_cex.is_none() && c0 > 0 && c1 > 0 && c2 > 0 && c3 > 0
                                {
                                    for w in &vertices {
                                        let (t_lo, t_hi) = interval_bounds(&d, w);
                                        if t_lo > t_hi {
                                            first_weak_cex = Some(WeakCounterexample {
                                                design: d.clone(),
                                                wrench: w.clone(),
                                                t_lo,
                                                t_hi,
                                            });
                                            break;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    let (exact_optimum_v, exact_minimum_halftrack_m) = solve_exact_boundary();
    let boundary_design = StanceDesign {
        u: Rational::from_i64(STANDARD_U_PER_M),
        v: exact_optimum_v.clone(),
        capacities: [STANDARD_CAPACITY_N; 4].map(Rational::from_i64),
    };
    let boundary_witnesses: [BoundaryWitness; 4] = vertices.clone().map(|w| {
        let (t_lo, t_hi) = interval_bounds(&boundary_design, &w);
        let forces = interval_feasible_allocation(&boundary_design, &w)
            .expect("boundary vertex must be feasible");
        BoundaryWitness {
            wrench: w,
            t_lo,
            t_hi,
            forces,
        }
    });

    // Beyond boundary at b = 1/5 m (v = 5) on vertex (400, 60, 30).
    let beyond_design = StanceDesign::from_ints(STANDARD_U_PER_M, 5, [STANDARD_CAPACITY_N; 4]);
    let beyond_boundary_t_conflict = interval_bounds(&beyond_design, &vertices[0]);

    // Authority comparison at b = 1/4 m (v = 4) on vertex (400, 60, 30).
    let quarter_design = StanceDesign::from_ints(STANDARD_U_PER_M, 4, [STANDARD_CAPACITY_N; 4]);
    let adjustable_t_interval = interval_bounds(&quarter_design, &vertices[0]);
    let adjustable_midpoint_forces = interval_feasible_allocation(&quarter_design, &vertices[0])
        .expect("b = 1/4 m must be feasible under independent commanded forces");
    let passive_spring_forces = passive_spring_forces(&quarter_design, &vertices[0]);
    let passive_spring_excess_n = r_sub(
        &passive_spring_forces[0],
        &Rational::from_i64(STANDARD_CAPACITY_N),
    );

    // Support torque sign control at b = 3/14 m, vertex (400, 60, 30).
    let support_torque_nm = support_torque(&boundary_design, &boundary_witnesses[0].forces);

    StancePilotReport {
        designs,
        robust_feasible_designs,
        states,
        feasible_states_primal_verified,
        exact_mismatches,
        weak_false_approvals,
        weak_counterexample: first_weak_cex
            .expect("weak screen must produce at least one false approval on the grid"),
        exact_optimum_v,
        exact_minimum_halftrack_m,
        boundary_witnesses,
        beyond_boundary_t_conflict,
        adjustable_t_interval,
        adjustable_midpoint_forces,
        passive_spring_forces,
        passive_spring_excess_n,
        support_torque_nm,
    }
}

/// Format a [`Rational`] as an exact JSON string token (`"p"` or `"p/q"`).
fn json_rat_str(r: &Rational) -> String {
    format!("\"{r}\"")
}

/// Render [`StancePilotReport`] as deterministic D0 JSON in the layout of `P01-results.json`
/// (`BD-042` step 4).
#[must_use]
pub fn render_p01_json(rep: &StancePilotReport) -> String {
    let cex = &rep.weak_counterexample;
    let cex_design = format!(
        "[{}, {}, {}, {}, {}, {}]",
        cex.design.u,
        cex.design.v,
        cex.design.capacities[0],
        cex.design.capacities[1],
        cex.design.capacities[2],
        cex.design.capacities[3]
    );
    let cex_wrench = format!(
        "[{}, {}, {}]",
        cex.wrench.weight, cex.wrench.px, cex.wrench.py
    );
    let bw_rows: Vec<String> = rep
        .boundary_witnesses
        .iter()
        .map(|bw| {
            format!(
                "    [{}, {}, [{}, {}, {}, {}]]",
                json_rat_str(&bw.t_lo),
                json_rat_str(&bw.t_hi),
                json_rat_str(&bw.forces[0]),
                json_rat_str(&bw.forces[1]),
                json_rat_str(&bw.forces[2]),
                json_rat_str(&bw.forces[3]),
            )
        })
        .collect();

    format!(
        "{{\n\
         \x20 \"source\": \"rust:frob_conformance::pilots::stance\",\n\
         \x20 \"designs\": {},\n\
         \x20 \"robust_feasible_designs\": {},\n\
         \x20 \"states\": {},\n\
         \x20 \"feasible_states_primal_verified\": {},\n\
         \x20 \"exact_mismatches\": {},\n\
         \x20 \"weak_false_approvals\": {},\n\
         \x20 \"weak_counterexample\": {{\n\
         \x20   \"design\": {cex_design},\n\
         \x20   \"wrench\": {cex_wrench},\n\
         \x20   \"conflicting_t_interval\": [{}, {}]\n\
         \x20 }},\n\
         \x20 \"exact_optimum_v\": {},\n\
         \x20 \"exact_minimum_halftrack_m\": {},\n\
         \x20 \"boundary_witnesses\": [\n\
         {}\n\
         \x20 ],\n\
         \x20 \"beyond_boundary_t_conflict\": [{}, {}],\n\
         \x20 \"adjustable_example\": [{}, {}, [{}, {}, {}, {}]],\n\
         \x20 \"passive_spring_forces\": [{}, {}, {}, {}],\n\
         \x20 \"passive_spring_excess_N\": {},\n\
         \x20 \"support_torque_nm\": [{}, {}, {}]\n\
         }}\n",
        rep.designs,
        rep.robust_feasible_designs,
        rep.states,
        rep.feasible_states_primal_verified,
        rep.exact_mismatches,
        rep.weak_false_approvals,
        json_rat_str(&cex.t_lo),
        json_rat_str(&cex.t_hi),
        json_rat_str(&rep.exact_optimum_v),
        json_rat_str(&rep.exact_minimum_halftrack_m),
        bw_rows.join(",\n"),
        rep.beyond_boundary_t_conflict.0,
        rep.beyond_boundary_t_conflict.1,
        json_rat_str(&rep.adjustable_t_interval.0),
        json_rat_str(&rep.adjustable_t_interval.1),
        json_rat_str(&rep.adjustable_midpoint_forces[0]),
        json_rat_str(&rep.adjustable_midpoint_forces[1]),
        json_rat_str(&rep.adjustable_midpoint_forces[2]),
        json_rat_str(&rep.adjustable_midpoint_forces[3]),
        json_rat_str(&rep.passive_spring_forces[0]),
        json_rat_str(&rep.passive_spring_forces[1]),
        json_rat_str(&rep.passive_spring_forces[2]),
        json_rat_str(&rep.passive_spring_forces[3]),
        rep.passive_spring_excess_n,
        rep.support_torque_nm[0],
        rep.support_torque_nm[1],
        rep.support_torque_nm[2],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pilots::{load_register, workspace_root};

    fn rat(p: i64, q: i64) -> Rational {
        Rational::from_i64_pair(p, q).expect("valid rational")
    }

    #[test]
    fn stance_boundary_is_3_over_14() {
        let (v_opt, b_min) = solve_exact_boundary();
        assert_eq!(v_opt, rat(14, 3));
        assert_eq!(b_min, rat(3, 14));
        assert_eq!(v_opt.to_string(), "14/3");
        assert_eq!(b_min.to_string(), "3/14");
    }

    #[test]
    fn stance_vertex_witnesses() {
        let (v_opt, _) = solve_exact_boundary();
        let design = StanceDesign {
            u: Rational::from_i64(3),
            v: v_opt,
            capacities: [160; 4].map(Rational::from_i64),
        };
        let verts = standard_mission_vertices();
        let expected: [[i64; 4]; 4] = [
            [160, 130, 110, 0],
            [130, 160, 0, 110],
            [110, 0, 160, 130],
            [0, 110, 130, 160],
        ];
        for (w, exp_ints) in verts.iter().zip(expected.iter()) {
            let forces =
                interval_feasible_allocation(&design, w).expect("boundary vertex must be feasible");
            let exp = exp_ints.map(Rational::from_i64);
            assert_eq!(forces, exp);
            verify_primal_witness(&design, w, &forces).expect("witness satisfies equilibrium");
            assert!(zonotope_feasible(&design, w));
        }
    }

    #[test]
    fn stance_dual_excludes_b_one_fifth() {
        let design = StanceDesign::from_ints(3, 5, [160, 160, 160, 160]);
        let wrench = StanceWrench::from_ints(400, 60, 30);
        let y = [Rational::zero(), rat(1, 2), rat(1, 2)];
        let expected_row = [
            Rational::one(),
            Rational::zero(),
            Rational::zero(),
            Rational::from_i64(-1),
        ];

        assert_eq!(dual_row_combination(&y), expected_row);
        let (rhs_val, upper) =
            verify_exclusion_dual(&design, &wrench, &y, &expected_row).expect("valid dual");
        assert_eq!(rhs_val, Rational::from_i64(165));
        assert_eq!(upper, Rational::from_i64(160));
        assert!(!interval_feasible(&design, &wrench));
        assert!(!zonotope_feasible(&design, &wrench));
    }

    #[test]
    fn stance_grid_classifiers_agree() {
        let rep = run_stance_pilot();
        assert_eq!(rep.states, 11_520);
        assert_eq!(rep.exact_mismatches, 0);
    }

    #[test]
    fn stance_grid_counts() {
        let rep = run_stance_pilot();
        assert_eq!(rep.designs, 2_304);
        assert_eq!(rep.states, 11_520);
        assert_eq!(rep.feasible_states_primal_verified, 2_254);
        assert_eq!(rep.robust_feasible_designs, 114);
        assert_eq!(rep.exact_mismatches, 0);
    }

    #[test]
    fn stance_weak_screen_false_accepts_1596() {
        let rep = run_stance_pilot();
        assert_eq!(rep.weak_false_approvals, 1_596);
        let cex = &rep.weak_counterexample;
        assert_eq!(cex.design, StanceDesign::from_ints(2, 2, [80, 80, 80, 160]));
        assert_eq!(cex.wrench, StanceWrench::from_ints(400, 60, 30));
        assert_eq!(cex.t_lo, Rational::from_i64(180));
        assert_eq!(cex.t_hi, Rational::from_i64(80));
        assert!(weak_screen_covers_mission(
            &cex.design,
            &standard_mission_vertices()
        ));
        assert!(!exact_covers_mission(
            &cex.design,
            &standard_mission_vertices()
        ));
    }

    #[test]
    fn stance_passive_springs_175_115_85_25() {
        let design = StanceDesign::from_ints(3, 4, [160, 160, 160, 160]);
        let wrench = StanceWrench::from_ints(400, 60, 30);
        let passive = passive_spring_forces(&design, &wrench);
        assert_eq!(passive, [175, 115, 85, 25].map(Rational::from_i64));
        assert_eq!(
            r_sub(&passive[0], &Rational::from_i64(160)),
            Rational::from_i64(15)
        );
        // Active certificate offered for passive suspension must be rejected.
        let mismatch = verify_authority_inclusion(
            &design,
            &wrench,
            AuthorityModel::IndependentCommanded,
            AuthorityModel::PassiveEqualSprings,
        )
        .expect_err("active certificate must not pass passive authority check");
        assert!(matches!(mismatch, WitnessError::AuthorityMismatch { .. }));

        // Direct passive inclusion check must also fail capacity bound at foot 0 (175 > 160).
        let cap_err = verify_authority_inclusion(
            &design,
            &wrench,
            AuthorityModel::PassiveEqualSprings,
            AuthorityModel::PassiveEqualSprings,
        )
        .expect_err("passive springs exceed 160 N on foot 0");
        assert!(matches!(
            cap_err,
            WitnessError::CapacityBound { foot_index: 0, .. }
        ));
    }

    #[test]
    fn stance_active_midpoint_155_135_105_5() {
        let design = StanceDesign::from_ints(3, 4, [160, 160, 160, 160]);
        let wrench = StanceWrench::from_ints(400, 60, 30);
        let (t_lo, t_hi) = interval_bounds(&design, &wrench);
        assert_eq!(t_lo, Rational::from_i64(150));
        assert_eq!(t_hi, Rational::from_i64(160));
        let active =
            interval_feasible_allocation(&design, &wrench).expect("active allocation feasible");
        assert_eq!(active, [155, 135, 105, 5].map(Rational::from_i64));
        verify_primal_witness(&design, &wrench, &active).expect("active midpoint valid");
    }

    #[test]
    fn stance_support_torque_sign() {
        let (v_opt, _) = solve_exact_boundary();
        let design = StanceDesign {
            u: Rational::from_i64(3),
            v: v_opt,
            capacities: [160; 4].map(Rational::from_i64),
        };
        let forces = [160, 130, 110, 0].map(Rational::from_i64);
        let torque = support_torque(&design, &forces);
        assert_eq!(torque, [30, -60, 0].map(Rational::from_i64));
        verify_support_torque(&design, &forces, &[30, -60, 0].map(Rational::from_i64))
            .expect("exact right-handed torque passes");
    }

    #[test]
    fn stance_mutation_swapped_foot_order() {
        let (v_opt, _) = solve_exact_boundary();
        let design = StanceDesign {
            u: Rational::from_i64(3),
            v: v_opt,
            capacities: [160; 4].map(Rational::from_i64),
        };
        let wrench = StanceWrench::from_ints(400, 60, 30);
        // Relabelled forces: satisfies total (400) and x-moment (180), fails y-moment (80 vs 140).
        let swapped = [130, 160, 110, 0].map(Rational::from_i64);
        let err = verify_primal_witness(&design, &wrench, &swapped)
            .expect_err("swapped foot order must fail y-moment row");
        assert_eq!(
            err,
            WitnessError::YMomentBalance {
                expected: Box::new(Rational::from_i64(140)),
                actual: Box::new(Rational::from_i64(80)),
            }
        );
        assert!(
            err.to_string().contains("y-moment"),
            "error must name y-moment row, got: {err}"
        );
    }

    #[test]
    fn stance_mutation_perturbed_multiplier() {
        let design = StanceDesign::from_ints(3, 5, [160, 160, 160, 160]);
        let wrench = StanceWrench::from_ints(400, 60, 30);
        let perturbed_y = [Rational::zero(), rat(1, 2), rat(49, 100)];
        let expected_row = [
            Rational::one(),
            Rational::zero(),
            Rational::zero(),
            Rational::from_i64(-1),
        ];

        assert_ne!(dual_row_combination(&perturbed_y), expected_row);
        let err = verify_exclusion_dual(&design, &wrench, &perturbed_y, &expected_row)
            .expect_err("perturbed dual multiplier must return not-a-witness");
        assert!(matches!(err, WitnessError::NotAWitness { .. }));
        assert!(
            err.to_string().contains("not-a-witness"),
            "error must report not-a-witness, got: {err}"
        );
    }

    #[test]
    fn stance_mutation_moment_as_torque() {
        let (v_opt, _) = solve_exact_boundary();
        let design = StanceDesign {
            u: Rational::from_i64(3),
            v: v_opt,
            capacities: [160; 4].map(Rational::from_i64),
        };
        let forces = [160, 130, 110, 0].map(Rational::from_i64);
        let offered_moment = [60, 30, 0].map(Rational::from_i64);
        let err = verify_support_torque(&design, &forces, &offered_moment)
            .expect_err("first moment (60, 30, 0) offered as torque must fail");
        assert_eq!(
            err,
            WitnessError::SupportTorqueMismatch {
                expected: Box::new([30, -60, 0].map(Rational::from_i64)),
                offered: Box::new(offered_moment),
            }
        );
    }

    #[test]
    fn stance_feasible_iff_interval_nonempty() {
        // Deterministic SplitMix64 generator over 10,000 random rational designs and wrenches
        // in the grid's ranges (u, v in [2, 4], c_i in [0, 240], W in [0, 600], P_x in [-90, 90], P_y in [-45, 45]).
        let mut state: u64 = 0xBD04_2000_0001_5961;
        let mut next_u64 = || -> u64 {
            state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        };
        let mut rand_rat = |lo_num: i64, hi_num: i64, max_den: i64| -> Rational {
            let den =
                1 + i64::try_from(next_u64() % u64::try_from(max_den).unwrap_or(1)).unwrap_or(0);
            let span = u64::try_from((hi_num - lo_num) * den + 1).unwrap_or(1);
            let num = lo_num * den + i64::try_from(next_u64() % span).unwrap_or(0);
            Rational::from_i64_pair(num, den).expect("valid random rational")
        };

        for _ in 0..10_000 {
            let design = StanceDesign {
                u: rand_rat(2, 4, 6),
                v: rand_rat(2, 4, 6),
                capacities: [
                    rand_rat(0, 240, 4),
                    rand_rat(0, 240, 4),
                    rand_rat(0, 240, 4),
                    rand_rat(0, 240, 4),
                ],
            };
            let wrench = StanceWrench {
                weight: rand_rat(0, 600, 4),
                px: rand_rat(-90, 90, 4),
                py: rand_rat(-45, 45, 4),
            };
            let by_interval = interval_feasible(&design, &wrench);
            let by_zonotope = zonotope_feasible(&design, &wrench);
            assert_eq!(
                by_interval, by_zonotope,
                "interval and zonotope classifiers disagreed on design={design:?} wrench={wrench:?}"
            );
        }
    }

    #[test]
    fn stance_registry_rows_exact() {
        let root = workspace_root();
        let reg = load_register(&root).expect("load pilots.toml");
        let rep = run_stance_pilot();

        let pt01 = reg.get("PILOT-PT-01").expect("PILOT-PT-01");
        let pt02 = reg.get("PILOT-PT-02").expect("PILOT-PT-02");

        for exp in pt01.expected.iter().chain(pt02.expected.iter()) {
            assert_eq!(
                exp.kind, "exact",
                "expected value `{}` must be typed `exact`",
                exp.name
            );
        }

        let check_val = |rec: &crate::pilots::PilotRecord, name: &str, actual: &str| {
            let exp = rec
                .expected
                .iter()
                .find(|e| e.name == name)
                .unwrap_or_else(|| panic!("missing expected `{name}` on {}", rec.id));
            assert_eq!(
                exp.value, actual,
                "{}:{} expected `{}` vs Rust `{actual}`",
                rec.id, name, exp.value
            );
        };

        check_val(
            pt01,
            "states_agreed",
            &(rep.states - rep.exact_mismatches).to_string(),
        );
        check_val(pt01, "states_total", &rep.states.to_string());
        check_val(
            pt01,
            "feasible_allocations",
            &rep.feasible_states_primal_verified.to_string(),
        );
        check_val(
            pt01,
            "bodies_covering_mission",
            &rep.robust_feasible_designs.to_string(),
        );
        check_val(pt01, "bodies_total", &rep.designs.to_string());
        check_val(
            pt01,
            "half_width",
            &rep.exact_minimum_halftrack_m.to_string(),
        );
        check_val(
            pt01,
            "weak_screen_false_accepts",
            &rep.weak_false_approvals.to_string(),
        );

        check_val(
            pt02,
            "spring_load_1",
            &rep.passive_spring_forces[0].to_string(),
        );
        check_val(
            pt02,
            "spring_load_2",
            &rep.passive_spring_forces[1].to_string(),
        );
        check_val(
            pt02,
            "spring_load_3",
            &rep.passive_spring_forces[2].to_string(),
        );
        check_val(
            pt02,
            "spring_load_4",
            &rep.passive_spring_forces[3].to_string(),
        );
        check_val(pt02, "foot_rating", &STANDARD_CAPACITY_N.to_string());
        check_val(
            pt02,
            "active_allocation_peak",
            &rep.adjustable_midpoint_forces[0].to_string(),
        );
    }

    #[test]
    fn stance_metamorphic_reflection_scaling_and_d0_json() {
        let design = StanceDesign::from_ints(3, 4, [160, 120, 80, 200]);
        let wrench = StanceWrench::from_ints(400, 60, 30);
        let orig = interval_feasible(&design, &wrench);

        // Reflect x: swap (++, -+) and (+-, --), negate Px -> identical feasibility.
        let refl_x_design = StanceDesign {
            u: design.u.clone(),
            v: design.v.clone(),
            capacities: [
                design.capacities[2].clone(),
                design.capacities[3].clone(),
                design.capacities[0].clone(),
                design.capacities[1].clone(),
            ],
        };
        let refl_x_wrench = StanceWrench {
            weight: wrench.weight.clone(),
            px: wrench.px.negate(),
            py: wrench.py.clone(),
        };
        assert_eq!(interval_feasible(&refl_x_design, &refl_x_wrench), orig);

        // Reflect y: swap (++, +-) and (-+, --), negate Py -> identical feasibility.
        let refl_y_design = StanceDesign {
            u: design.u.clone(),
            v: design.v.clone(),
            capacities: [
                design.capacities[1].clone(),
                design.capacities[0].clone(),
                design.capacities[3].clone(),
                design.capacities[2].clone(),
            ],
        };
        let refl_y_wrench = StanceWrench {
            weight: wrench.weight.clone(),
            px: wrench.px.clone(),
            py: wrench.py.negate(),
        };
        assert_eq!(interval_feasible(&refl_y_design, &refl_y_wrench), orig);

        // Scale all forces, moments, and capacities by 7/3 -> identical feasibility.
        let k = rat(7, 3);
        let scaled_design = StanceDesign {
            u: design.u.clone(),
            v: design.v.clone(),
            capacities: design.capacities.clone().map(|c| r_mul(&c, &k)),
        };
        let scaled_wrench = StanceWrench {
            weight: r_mul(&wrench.weight, &k),
            px: r_mul(&wrench.px, &k),
            py: r_mul(&wrench.py, &k),
        };
        assert_eq!(interval_feasible(&scaled_design, &scaled_wrench), orig);

        // JSON rendering is strictly D0 deterministic byte-for-byte.
        let rep = run_stance_pilot();
        let j1 = render_p01_json(&rep);
        let j2 = render_p01_json(&rep);
        assert_eq!(j1, j2);
        assert!(j1.contains("\"exact_minimum_halftrack_m\": \"3/14\""));
        assert!(j1.contains("\"weak_false_approvals\": 1596"));
    }
}
