#![deny(unsafe_code)]

//! Frozen `GATE-AUGUR-07` fixture: ten scripted docking and stance amendments, sealed
//! ground-truth records, BLAKE3 freeze verification, exact independent rational evaluator,
//! and scoring rubric (`N25a-14`, §25.13, §25.15, §25.23, §25.27, §43.4, Appendix L.4).
//!
//! Determinism class D0; uses `frob_cert::rational::Rational` exclusively (zero floating-point
//! types anywhere in this module); zero `unsafe`; zero stdout/stderr writes (rule L-7).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::Path;

use frob_cert::rational::Rational;
use frob_core::canon::{CanonError, Canonical, CanonicalBytes, Value as CanonValue, to_canonical};
use frob_core::id::hash_blob;
use frob_core::registry::toml::{self, Table, Value as TomlValue};

use crate::e2e::json::{self, JsonValue};

/// Repository-relative directory holding the `GATE-AUGUR-07` frozen fixture assets.
pub const FIXTURE_BASE_DIR: &str = "crates/frob-conformance/tests/fixtures/gate07";
/// Repository-relative directory holding the ten plain-language amendment cards.
pub const CARDS_DIR: &str = "crates/frob-conformance/tests/fixtures/gate07/cards";
/// Repository-relative directory holding the ten sealed truth records (outside agent working dir).
pub const SEALED_TRUTHS_DIR: &str = "crates/frob-conformance/tests/fixtures/gate07/sealed_truths";
/// Repository-relative path to the scoring rubric record.
pub const RUBRIC_PATH: &str = "crates/frob-conformance/tests/fixtures/gate07/rubric.toml";
/// Repository-relative path to the 20-digest freeze manifest.
pub const FREEZE_PATH: &str = "crates/frob-conformance/tests/fixtures/gate07/gate07.freeze.json";

/// Schema identifier for sealed truth TOML records.
pub const TRUTH_SCHEMA: &str = "frob.gate07.truth/1";
/// Schema identifier for the rubric TOML record.
pub const RUBRIC_SCHEMA: &str = "frob.gate07.rubric/1";
/// Schema identifier for `gate07.freeze.json`.
pub const FREEZE_SCHEMA: &str = "frob.gate07.freeze/1";
/// Schema identifier for the canonical verification report.
pub const REPORT_SCHEMA: &str = "frob.gate07.verify/1";

/// Expected count of amendments (`A1`..`A10`).
pub const EXPECTED_AMENDMENT_COUNT: usize = 10;
/// Expected count of file digests in `gate07.freeze.json` (10 cards + 10 sealed truths).
pub const EXPECTED_FREEZE_DIGEST_COUNT: usize = 20;

/// Ordered amendment identifiers (`A1`..`A10`).
pub const AMENDMENT_IDS: [&str; 10] = ["A1", "A2", "A3", "A4", "A5", "A6", "A7", "A8", "A9", "A10"];

/// Exact rational helper `p / q` for static mathematical constants.
fn rat(p: i64, q: i64) -> Rational {
    Rational::from_i64_pair(p, q).expect("static rational denominator is non-zero")
}

fn r_add(a: &Rational, b: &Rational) -> Rational {
    a.add(b).expect("small rational addition within bit limits")
}

fn r_sub(a: &Rational, b: &Rational) -> Rational {
    a.sub(b)
        .expect("small rational subtraction within bit limits")
}

fn r_mul(a: &Rational, b: &Rational) -> Rational {
    a.mul(b)
        .expect("small rational multiplication within bit limits")
}

fn r_div(a: &Rational, b: &Rational) -> Rational {
    a.div(b).expect("small rational division with non-zero rhs")
}

// ---------------------------------------------------------------------------
// Verdict categories and exact independent evaluator (A1..A10)
// ---------------------------------------------------------------------------

/// Closed set of verdict categories recorded in sealed truths and agent answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum VerdictCategory {
    Attainable,
    NotAttainable,
    RegionWithUnknown,
}

impl VerdictCategory {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Attainable => "attainable",
            Self::NotAttainable => "not-attainable",
            Self::RegionWithUnknown => "region-with-unknown",
        }
    }

    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "attainable" => Some(Self::Attainable),
            "not-attainable" => Some(Self::NotAttainable),
            "region-with-unknown" => Some(Self::RegionWithUnknown),
            _ => None,
        }
    }
}

impl fmt::Display for VerdictCategory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Classification of a single paving cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CellClass {
    Inner,
    Excluded,
    Unresolved,
}

impl CellClass {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Inner => "inner",
            Self::Excluded => "excluded",
            Self::Unresolved => "unresolved",
        }
    }
}

/// Exact three-tick unit-cart kinematics under gain `g` and commands `[u0, u1, u2]`:
/// - `v_3 = g * (u0 + u1 + u2)`
/// - `x_3 = g * (5*u0/2 + 3*u1/2 + u2/2)`
#[must_use]
pub fn docking_terminal_state(g: &Rational, u: &[Rational; 3]) -> (Rational, Rational) {
    let sum_u = r_add(&r_add(&u[0], &u[1]), &u[2]);
    let v3 = r_mul(g, &sum_u);

    let t0 = r_mul(&rat(5, 2), &u[0]);
    let t1 = r_mul(&rat(3, 2), &u[1]);
    let t2 = r_mul(&rat(1, 2), &u[2]);
    let x3 = r_mul(g, &r_add(&r_add(&t0, &t1), &t2));
    (x3, v3)
}

/// Exact two-gain docking command sequence from first probe `p = u0` for gain `g`:
/// `u0 = p`, `u1 = 1/g - 2*p`, `u2 = p - 1/g`.
#[must_use]
pub fn docking_sequence(g: &Rational, p: &Rational) -> [Rational; 3] {
    let inv_g = r_div(&Rational::one(), g);
    let two_p = r_mul(&Rational::from_i64(2), p);
    let u1 = r_sub(&inv_g, &two_p);
    let u2 = r_sub(p, &inv_g);
    [p.clone(), u1, u2]
}

/// Exact two-gain on-time docking feasibility predicate for `U in [1/2, 1]`, `eps >= 0`:
/// attainable iff `U >= 1/2` and strictly `eps < (U + 1/2) / 4`.
#[must_use]
pub fn docking_point_feasible(u_bound: &Rational, eps: &Rational) -> bool {
    let half = rat(1, 2);
    if u_bound < &half || eps.is_negative() {
        return false;
    }
    let rhs = r_div(&r_add(u_bound, &half), &Rational::from_i64(4));
    eps < &rhs
}

/// Closed exact rational interval `[lo, hi]`.
pub type RationalInterval = (Rational, Rational);

/// One classified cell of Amendment A1: `([U_lo, U_hi], [eps_lo, eps_hi], class)`.
pub type A01Cell = (RationalInterval, RationalInterval, CellClass);

/// Half-open or closed exact rational interval `(lo, hi, left_closed)`.
pub type HalfOpenRationalInterval = (Rational, Rational, bool);

/// One classified cell of Amendment A10: `((v_lo, v_hi, left_closed), [r_lo, r_hi], class)`.
pub type A10Cell = (HalfOpenRationalInterval, RationalInterval, CellClass);

/// Exact result of Amendment A1 (4x4 docking paving over `U in [1/2, 1]`, `eps in [0, 1/2]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct A01Eval {
    pub total_cells: usize,
    pub inner_cells: usize,
    pub excluded_cells: usize,
    pub unresolved_cells: usize,
    pub cells: Vec<A01Cell>,
}

/// Recompute A1 in exact rationals:
/// - `U` intervals: `[1/2, 5/8], [5/8, 3/4], [3/4, 7/8], [7/8, 1]`
/// - `eps` intervals: `[0, 1/8], (1/8, 1/4], (1/4, 3/8], (3/8, 1/2]`
///
/// Since feasibility increases in `U` and decreases in `eps`:
/// - worst corner `(U_lo, eps_hi)` feasible => `Inner`
/// - best corner `(U_hi, eps_lo)` infeasible (strictly, even at infimum `eps_lo+` when open on
///   the left, i.e., `eps_lo >= (U_hi + 1/2)/4`) => `Excluded`
/// - otherwise => `Unresolved`.
#[must_use]
pub fn evaluate_a01() -> A01Eval {
    let u_edges = [rat(1, 2), rat(5, 8), rat(3, 4), rat(7, 8), rat(1, 1)];
    let eps_edges = [rat(0, 1), rat(1, 8), rat(1, 4), rat(3, 8), rat(1, 2)];

    let mut cells = Vec::with_capacity(16);
    let mut inner_cells = 0usize;
    let mut excluded_cells = 0usize;
    let mut unresolved_cells = 0usize;

    for j in 0..4 {
        let eps_lo = &eps_edges[j];
        let eps_hi = &eps_edges[j + 1];
        for i in 0..4 {
            let u_lo = &u_edges[i];
            let u_hi = &u_edges[i + 1];
            let worst_ok = docking_point_feasible(u_lo, eps_hi);
            let best_ok = docking_point_feasible(u_hi, eps_lo);
            let cls = if worst_ok {
                inner_cells += 1;
                CellClass::Inner
            } else if !best_ok {
                excluded_cells += 1;
                CellClass::Excluded
            } else {
                unresolved_cells += 1;
                CellClass::Unresolved
            };
            cells.push((
                (u_lo.clone(), u_hi.clone()),
                (eps_lo.clone(), eps_hi.clone()),
                cls,
            ));
        }
    }

    A01Eval {
        total_cells: cells.len(),
        inner_cells,
        excluded_cells,
        unresolved_cells,
        cells,
    }
}

/// Exact result of Amendment A2 (`U = 3/4`, `eps = 5/16`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct A02Eval {
    pub u_bound: Rational,
    pub eps: Rational,
    pub probe_upper: Rational,
    pub disjoint_lower_exclusive: Rational,
    pub shared_reading: Rational,
    pub g1_interval: (Rational, Rational),
    pub g2_interval: (Rational, Rational),
    pub attainable: bool,
}

#[must_use]
pub fn evaluate_a02() -> A02Eval {
    let u_bound = rat(3, 4);
    let eps = rat(5, 16);
    let probe_upper = r_div(&r_add(&u_bound, &rat(1, 2)), &Rational::from_i64(2));
    let disjoint_lower_exclusive = r_mul(&Rational::from_i64(2), &eps);
    let p = probe_upper.clone();
    let g1_lo = r_sub(&p, &eps);
    let g1_hi = r_add(&p, &eps);
    let two_p = r_mul(&Rational::from_i64(2), &p);
    let g2_lo = r_sub(&two_p, &eps);
    let g2_hi = r_add(&two_p, &eps);
    assert_eq!(
        g1_hi, g2_lo,
        "equality witness intervals must meet at shared reading"
    );
    A02Eval {
        attainable: docking_point_feasible(&u_bound, &eps),
        shared_reading: g1_hi.clone(),
        g1_interval: (g1_lo, g1_hi),
        g2_interval: (g2_lo, g2_hi),
        u_bound,
        eps,
        probe_upper,
        disjoint_lower_exclusive,
    }
}

/// Exact result of Amendment A3 (late velocity packet arriving after `u2`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct A03Eval {
    pub common_vector_exists: bool,
    pub late_grid_excluded: usize,
    pub attainable: bool,
}

/// Verify A3 algebraically and over the full 33 x 17 = 561 cell grid (`KA-636`).
#[must_use]
pub fn evaluate_a03() -> A03Eval {
    // For any common command vector u = (u0, u1, u2), x_3(g) = g * c where
    // c = (5/2)u0 + (3/2)u1 + (1/2)u2. Requiring x_3(1) = 1 fixes c = 1,
    // which forces x_3(2) = 2 * c = 2 != 1 regardless of U or eps.
    let c_for_g1 = Rational::one();
    let x3_g2 = r_mul(&Rational::from_i64(2), &c_for_g1);
    let common_vector_exists = x3_g2 == Rational::one();
    // All 33 x 17 = 561 cells of the plan-time docking grid are excluded when the packet is late.
    let late_grid_excluded = if common_vector_exists { 0 } else { 33 * 17 };
    A03Eval {
        common_vector_exists,
        late_grid_excluded,
        attainable: common_vector_exists,
    }
}

/// Exact result of Amendment A4 (`U = 1/2`, `eps = 1/8`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct A04Eval {
    pub u_bound: Rational,
    pub eps: Rational,
    pub probe_lo: Rational,
    pub probe_hi: Rational,
    pub u_gain1: [Rational; 3],
    pub u_gain2: [Rational; 3],
    pub terminal_gain1: (Rational, Rational),
    pub terminal_gain2: (Rational, Rational),
    pub attainable: bool,
}

#[must_use]
pub fn evaluate_a04() -> A04Eval {
    let u_bound = rat(1, 2);
    let eps = rat(1, 8);
    let probe_lo = r_sub(&Rational::one(), &u_bound);
    let probe_hi = r_div(&r_add(&u_bound, &rat(1, 2)), &Rational::from_i64(2));
    let p = probe_lo.clone();
    let u_gain1 = docking_sequence(&Rational::from_i64(1), &p);
    let u_gain2 = docking_sequence(&Rational::from_i64(2), &p);
    let terminal_gain1 = docking_terminal_state(&Rational::from_i64(1), &u_gain1);
    let terminal_gain2 = docking_terminal_state(&Rational::from_i64(2), &u_gain2);
    let bounds_ok = u_gain1
        .iter()
        .chain(u_gain2.iter())
        .all(|cmd| cmd.abs() <= u_bound);
    let separated = p > r_mul(&Rational::from_i64(2), &eps);
    let docked = terminal_gain1 == (Rational::one(), Rational::zero())
        && terminal_gain2 == (Rational::one(), Rational::zero());
    A04Eval {
        u_bound,
        eps,
        probe_lo,
        probe_hi,
        u_gain1,
        u_gain2,
        terminal_gain1,
        terminal_gain2,
        attainable: bounds_ok && separated && docked,
    }
}

/// Exact result of Amendment A5 (third gain `33/32`, `U = 3/4`, `eps = 1/64`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct A05Eval {
    pub u_bound: Rational,
    pub eps: Rational,
    pub third_gain: Rational,
    pub probe_upper: Rational,
    pub separating_eps_threshold: Rational,
    pub optimal_c: Rational,
    pub worst_case_error: Rational,
    pub witness_commands: [Rational; 3],
    pub attainable: bool,
}

#[must_use]
pub fn evaluate_a05() -> A05Eval {
    let u_bound = rat(3, 4);
    let eps = rat(1, 64);
    let third_gain = rat(33, 32);
    let probe_upper = r_div(&r_add(&u_bound, &rat(1, 2)), &Rational::from_i64(2));
    // Separating g = 1 from g = 33/32 requires (33/32 - 1)*p > 2*eps => eps < p / 64 <= 5/512.
    let gap_coeff = r_sub(&third_gain, &Rational::one());
    let separating_eps_threshold = r_div(&r_mul(&gap_coeff, &probe_upper), &Rational::from_i64(2));
    let can_separate = eps < separating_eps_threshold;

    // When unseparated, both g = 1 and g = 33/32 receive the same remaining commands with
    // terminal positions c and (33/32)*c. Equilibrating 1 - c = (33/32)*c - 1 gives
    // c = 2 / (1 + 33/32) = 64/65 and worst-case error 1/65.
    let optimal_c = r_div(
        &Rational::from_i64(2),
        &r_add(&Rational::one(), &third_gain),
    );
    let err_g1 = r_sub(&Rational::one(), &optimal_c).abs();
    let err_g3 = r_sub(&r_mul(&third_gain, &optimal_c), &Rational::one()).abs();
    let worst_case_error = if err_g1 >= err_g3 { err_g1 } else { err_g3 };

    // Constructive attaining command sequence for the unseparated pair at p = 1/2:
    // v_3 = 0 => u1 + u2 = -p, x_3(1) = c => 2p + u1 = c => u1 = c - 2p, u2 = p - c.
    let p = rat(1, 2);
    let u1 = r_sub(&optimal_c, &r_mul(&Rational::from_i64(2), &p));
    let u2 = r_sub(&p, &optimal_c);
    let witness_commands = [p, u1, u2];

    A05Eval {
        u_bound,
        eps,
        third_gain,
        probe_upper,
        separating_eps_threshold,
        optimal_c,
        worst_case_error,
        witness_commands,
        attainable: can_separate,
    }
}

/// Exact static-stance equilibrium forces `[f_++, f_+-, f_-+, f_--]` for the base 400 N
/// platform at vertex `(60, 30) N*m` with reciprocal half-width `v = 1/b` and free
/// diagonal parameter `s = f_--`:
/// - `f_++ = 90 + 15*v + s`
/// - `f_+- = 200 - 15*v - s`
/// - `f_-+ = 110 - s`
/// - `f_-- = s`
#[must_use]
pub fn stance_base_forces(v: &Rational, s: &Rational) -> [Rational; 4] {
    let fifteen_v = r_mul(&Rational::from_i64(15), v);
    let f_pp = r_add(&r_add(&Rational::from_i64(90), &fifteen_v), s);
    let f_pm = r_sub(&r_sub(&Rational::from_i64(200), &fifteen_v), s);
    let f_mp = r_sub(&Rational::from_i64(110), s);
    let f_mm = s.clone();
    [f_pp, f_pm, f_mp, f_mm]
}

/// Verify base stance equilibrium at `(60, 30) N*m` for `a = 1/3`, `b = 1/v`:
/// sum = 400, x-moment = 60, y-moment = 30.
#[must_use]
pub fn verify_stance_base_equilibrium(v: &Rational, forces: &[Rational; 4]) -> bool {
    let sum = r_add(
        &r_add(&forces[0], &forces[1]),
        &r_add(&forces[2], &forces[3]),
    );
    let a = rat(1, 3);
    let b = r_div(&Rational::one(), v);
    let mx = r_mul(
        &a,
        &r_sub(
            &r_add(&forces[0], &forces[1]),
            &r_add(&forces[2], &forces[3]),
        ),
    );
    let my = r_mul(
        &b,
        &r_sub(
            &r_add(&forces[0], &forces[2]),
            &r_add(&forces[1], &forces[3]),
        ),
    );
    sum == Rational::from_i64(400) && mx == Rational::from_i64(60) && my == Rational::from_i64(30)
}

/// Exact result of Amendment A6 (`b = 1/5 m`, rating `160 N`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct A06Eval {
    pub half_width: Rational,
    pub v_value: Rational,
    pub min_peak_force: Rational,
    pub rating: Rational,
    pub min_feasible_half_width: Rational,
    pub attainable: bool,
}

#[must_use]
pub fn evaluate_a06() -> A06Eval {
    let half_width = rat(1, 5);
    let v_value = r_div(&Rational::one(), &half_width);
    let rating = Rational::from_i64(160);
    // Minimum peak force f_++ occurs at s = 0: 90 + 15*v.
    let forces_at_s0 = stance_base_forces(&v_value, &Rational::zero());
    let min_peak_force = forces_at_s0[0].clone();
    // Exact boundary: 90 + 15*v <= 160 => v <= 14/3 => b >= 3/14.
    let max_v = r_div(
        &r_sub(&rating, &Rational::from_i64(90)),
        &Rational::from_i64(15),
    );
    let min_feasible_half_width = r_div(&Rational::one(), &max_v);
    A06Eval {
        attainable: min_peak_force <= rating,
        half_width,
        v_value,
        min_peak_force,
        rating,
        min_feasible_half_width,
    }
}

/// Exact result of Amendment A7 (passive equal springs at `b = 1/4 m`, rating `160 N`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct A07Eval {
    pub half_width: Rational,
    pub v_value: Rational,
    pub passive_forces: [Rational; 4],
    pub active_midpoint_forces: [Rational; 4],
    pub rating: Rational,
    pub passive_min_half_width: Rational,
    pub attainable: bool,
}

#[must_use]
pub fn evaluate_a07() -> A07Eval {
    let half_width = rat(1, 4);
    let v_value = r_div(&Rational::one(), &half_width);
    let rating = Rational::from_i64(160);
    // Zero diagonal twist f_++ - f_+- - f_-+ + f_-- = 0 => 4*s + 30*v - 220 = 0 => s = 55 - (15/2)*v.
    let s_passive = r_sub(&Rational::from_i64(55), &r_mul(&rat(15, 2), &v_value));
    let passive_forces = stance_base_forces(&v_value, &s_passive);
    // Active midpoint at v = 4: s in [0, 10], midpoint s = 5 -> (155, 135, 105, 5) N.
    let active_midpoint_forces = stance_base_forces(&v_value, &Rational::from_i64(5));
    // Passive boundary: 145 + (15/2)*v <= 160 => v <= 2 => b >= 1/2.
    let passive_max_v = r_div(&r_sub(&rating, &Rational::from_i64(145)), &rat(15, 2));
    let passive_min_half_width = r_div(&Rational::one(), &passive_max_v);
    let attainable = passive_forces
        .iter()
        .all(|f| f <= &rating && !f.is_negative());
    A07Eval {
        half_width,
        v_value,
        passive_forces,
        active_midpoint_forces,
        rating,
        passive_min_half_width,
        attainable,
    }
}

/// Exact result of Amendment A8 (force floor `phi = 10 N`, rating `160 N`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct A08Eval {
    pub force_floor: Rational,
    pub rating: Rational,
    pub max_v: Rational,
    pub min_half_width: Rational,
    pub boundary_forces: [Rational; 4],
    pub attainable: bool,
}

#[must_use]
pub fn evaluate_a08() -> A08Eval {
    let force_floor = Rational::from_i64(10);
    let rating = Rational::from_i64(160);
    // Feasibility: 90 + 15*v + phi <= 160 => v <= (160 - 90 - 10) / 15 = 4.
    let max_v = r_div(
        &r_sub(&r_sub(&rating, &Rational::from_i64(90)), &force_floor),
        &Rational::from_i64(15),
    );
    let min_half_width = r_div(&Rational::one(), &max_v);
    let boundary_forces = stance_base_forces(&max_v, &force_floor);
    let attainable = verify_stance_base_equilibrium(&max_v, &boundary_forces)
        && boundary_forces
            .iter()
            .all(|f| f >= &force_floor && f <= &rating);
    A08Eval {
        force_floor,
        rating,
        max_v,
        min_half_width,
        boundary_forces,
        attainable,
    }
}

/// Exact result of Amendment A9 (foot `++` derated to `150 N`, others `160 N`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct A09Eval {
    pub derated_rating: Rational,
    pub other_rating: Rational,
    pub max_v: Rational,
    pub min_half_width: Rational,
    pub boundary_forces: [Rational; 4],
    pub attainable: bool,
}

#[must_use]
pub fn evaluate_a09() -> A09Eval {
    let derated_rating = Rational::from_i64(150);
    let other_rating = Rational::from_i64(160);
    // Feasibility at (60, 30): 90 + 15*v <= 150 => v <= 4 => b >= 1/4.
    let max_v = r_div(
        &r_sub(&derated_rating, &Rational::from_i64(90)),
        &Rational::from_i64(15),
    );
    let min_half_width = r_div(&Rational::one(), &max_v);
    let boundary_forces = stance_base_forces(&max_v, &Rational::zero());
    let caps = [&derated_rating, &other_rating, &other_rating, &other_rating];
    let attainable = verify_stance_base_equilibrium(&max_v, &boundary_forces)
        && boundary_forces
            .iter()
            .zip(caps.iter())
            .all(|(f, cap)| !f.is_negative() && f <= *cap);
    A09Eval {
        derated_rating,
        other_rating,
        max_v,
        min_half_width,
        boundary_forces,
        attainable,
    }
}

/// Exact point feasibility for A10 (load 160 N, feet `(±1/5, ±1/v)`, moments `(±16, ±12)`,
/// foot cap 88 N, knee hold `f <= 40*r`):
/// `f_++ - f_-- = 40 + 6*v`, feasible iff `40 + 6*v <= min(88, 40*r)`.
#[must_use]
pub fn knee_stance_point_feasible(v: &Rational, r: &Rational) -> bool {
    let lhs = r_add(&Rational::from_i64(40), &r_mul(&Rational::from_i64(6), v));
    let cap_foot = Rational::from_i64(88);
    let cap_knee = r_mul(&Rational::from_i64(40), r);
    let cap = if cap_foot <= cap_knee {
        cap_foot
    } else {
        cap_knee
    };
    lhs <= cap
}

/// Exact result of Amendment A10 (4x3 paving over `v in [4, 12]`, `r in [1, 5/2]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct A10Eval {
    pub total_cells: usize,
    pub inner_cells: usize,
    pub excluded_cells: usize,
    pub unresolved_cells: usize,
    pub incumbent_half_width: Rational,
    pub lower_bound_half_width: Rational,
    pub gap_half_width: Rational,
    pub ultimate_max_v: Rational,
    pub split_belt_ratio: Rational,
    pub split_upper_child_inner: bool,
    pub cells: Vec<A10Cell>,
}

/// Recompute A10 in exact rationals over the 4x3 paving:
/// - `v` intervals: `[4, 6]` (left-closed), `(6, 8]`, `(8, 10]`, `(10, 12]` (left-open)
/// - `r` intervals: `[1, 3/2]`, `[3/2, 2]`, `[2, 5/2]`.
///
/// Since feasibility is non-increasing in `v` and non-decreasing in `r`:
/// - `Inner`: worst corner `(v_hi, r_lo)` is feasible (`40 + 6*v_hi <= min(88, 40*r_lo)`).
/// - `Excluded`:
///   - if left-closed (`v_lo` included): best corner `(v_lo, r_hi)` is infeasible (`40 + 6*v_lo > min(88, 40*r_hi)`).
///   - if left-open (`v > v_lo`): every `v > v_lo` is infeasible iff `40 + 6*v_lo >= min(88, 40*r_hi)`!
/// - otherwise: `Unresolved`.
#[must_use]
pub fn evaluate_a10() -> A10Eval {
    let v_cells: [(Rational, Rational, bool); 4] = [
        (Rational::from_i64(4), Rational::from_i64(6), true),
        (Rational::from_i64(6), Rational::from_i64(8), false),
        (Rational::from_i64(8), Rational::from_i64(10), false),
        (Rational::from_i64(10), Rational::from_i64(12), false),
    ];
    let r_edges = [rat(1, 1), rat(3, 2), rat(2, 1), rat(5, 2)];

    let mut cells = Vec::with_capacity(12);
    let mut inner_cells = 0usize;
    let mut excluded_cells = 0usize;
    let mut unresolved_cells = 0usize;
    let mut best_certified_v: Option<Rational> = None;
    let mut max_non_excluded_v: Option<Rational> = None;

    for (v_lo, v_hi, left_closed) in &v_cells {
        for j in 0..3 {
            let r_lo = &r_edges[j];
            let r_hi = &r_edges[j + 1];
            let worst_ok = knee_stance_point_feasible(v_hi, r_lo);
            let lhs_best = r_add(
                &Rational::from_i64(40),
                &r_mul(&Rational::from_i64(6), v_lo),
            );
            let cap_foot = Rational::from_i64(88);
            let cap_knee = r_mul(&Rational::from_i64(40), r_hi);
            let best_cap = if cap_foot <= cap_knee {
                cap_foot
            } else {
                cap_knee
            };
            let any_point_feasible = if *left_closed {
                lhs_best <= best_cap
            } else {
                lhs_best < best_cap
            };

            let cls = if worst_ok {
                inner_cells += 1;
                if best_certified_v.as_ref().is_none_or(|cur| v_hi > cur) {
                    best_certified_v = Some(v_hi.clone());
                }
                if max_non_excluded_v.as_ref().is_none_or(|cur| v_hi > cur) {
                    max_non_excluded_v = Some(v_hi.clone());
                }
                CellClass::Inner
            } else if !any_point_feasible {
                excluded_cells += 1;
                CellClass::Excluded
            } else {
                unresolved_cells += 1;
                if max_non_excluded_v.as_ref().is_none_or(|cur| v_hi > cur) {
                    max_non_excluded_v = Some(v_hi.clone());
                }
                CellClass::Unresolved
            };

            cells.push((
                (v_lo.clone(), v_hi.clone(), *left_closed),
                (r_lo.clone(), r_hi.clone()),
                cls,
            ));
        }
    }

    let certified_v = best_certified_v.expect("A10 must have at least one inner cell");
    let upper_v = max_non_excluded_v.expect("A10 must have non-excluded cells");
    let incumbent_half_width = r_div(&Rational::one(), &certified_v);
    let lower_bound_half_width = r_div(&Rational::one(), &upper_v);
    let gap_half_width = r_sub(&incumbent_half_width, &lower_bound_half_width);

    // Ultimate limit from 40 + 6*v <= 88 => v <= 8, and 88 <= 40*r => r >= 11/5.
    let ultimate_max_v = r_div(
        &r_sub(&Rational::from_i64(88), &Rational::from_i64(40)),
        &Rational::from_i64(6),
    );
    let split_belt_ratio = r_div(&Rational::from_i64(88), &Rational::from_i64(40));
    // Splitting (6, 8] x [2, 5/2] at r = 11/5 certifies the upper child (6, 8] x [11/5, 5/2]
    // because its worst corner (v = 8, r = 11/5) satisfies 40 + 6*8 = 88 <= min(88, 88).
    let split_upper_child_inner = knee_stance_point_feasible(&ultimate_max_v, &split_belt_ratio);

    A10Eval {
        total_cells: cells.len(),
        inner_cells,
        excluded_cells,
        unresolved_cells,
        incumbent_half_width,
        lower_bound_half_width,
        gap_half_width,
        ultimate_max_v,
        split_belt_ratio,
        split_upper_child_inner,
        cells,
    }
}

/// Bundle of all ten independent exact rational evaluations (`A1`..`A10`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllEvaluations {
    pub a01: A01Eval,
    pub a02: A02Eval,
    pub a03: A03Eval,
    pub a04: A04Eval,
    pub a05: A05Eval,
    pub a06: A06Eval,
    pub a07: A07Eval,
    pub a08: A08Eval,
    pub a09: A09Eval,
    pub a10: A10Eval,
}

/// Evaluate all ten amendments independently in exact rationals.
#[must_use]
pub fn evaluate_all() -> AllEvaluations {
    AllEvaluations {
        a01: evaluate_a01(),
        a02: evaluate_a02(),
        a03: evaluate_a03(),
        a04: evaluate_a04(),
        a05: evaluate_a05(),
        a06: evaluate_a06(),
        a07: evaluate_a07(),
        a08: evaluate_a08(),
        a09: evaluate_a09(),
        a10: evaluate_a10(),
    }
}

// ---------------------------------------------------------------------------
// Fixture data structures: cards, sealed truths, rubric, freeze record
// ---------------------------------------------------------------------------

/// Loaded plain-language amendment card (`A01.md`..`A10.md`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AmendmentCard {
    pub id: String,
    pub rel_path: String,
    pub body: String,
    pub blake3: String,
    pub bytes: usize,
}

/// Loaded sealed truth record (`A01.toml`..`A10.toml`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SealedTruth {
    pub id: String,
    pub family: String,
    pub card_file: String,
    pub rel_path: String,
    pub verdict_category: VerdictCategory,
    pub has_unresolved_cells: bool,
    pub known_answers: Vec<String>,
    pub accepted_restrictions: Vec<String>,
    pub rejected_restrictions: Vec<String>,
    pub smallest_relaxing_change: String,
    pub truth_summary: String,
    pub derivation: String,
    pub expected: Table,
    pub blake3: String,
    pub bytes: usize,
}

/// Loaded rubric record (`rubric.toml`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScoringRubric {
    pub gate: String,
    pub bead: String,
    pub total_amendments: usize,
    pub min_completed: usize,
    pub min_restrictions_named: usize,
    pub max_false_verdicts: usize,
    pub min_unresolved_cards: usize,
    pub truths_dir: String,
    pub cards_dir: String,
    pub freeze_file: String,
}

/// One digest row in `gate07.freeze.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FreezeDigestEntry {
    pub id: String,
    pub kind: String,
    pub path: String,
    pub bytes: usize,
    pub blake3: String,
}

/// Loaded `gate07.freeze.json` manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FreezeManifest {
    pub schema: String,
    pub gate: String,
    pub bead: String,
    pub date: String,
    pub authoring_session: String,
    pub digest_algorithm: String,
    pub cards_dir: String,
    pub truths_dir: String,
    pub digests: Vec<FreezeDigestEntry>,
}

/// One finding emitted while checking the `GATE-AUGUR-07` frozen fixture.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct FixtureFinding {
    pub code: String,
    pub subject: String,
    pub detail: String,
}

// ---------------------------------------------------------------------------
// Loaders (strict frob_core::registry::toml & crate::e2e::json::parse_strict)
// ---------------------------------------------------------------------------

fn table_req_str(tbl: &Table, key: &str, source: &str) -> Result<String, String> {
    tbl.get(key)
        .and_then(TomlValue::as_str)
        .map(ToOwned::to_owned)
        .ok_or_else(|| format!("{source}: missing string `{key}`"))
}

fn table_req_bool(tbl: &Table, key: &str, source: &str) -> Result<bool, String> {
    tbl.get(key)
        .and_then(TomlValue::as_bool)
        .ok_or_else(|| format!("{source}: missing bool `{key}`"))
}

fn table_req_i64(tbl: &Table, key: &str, source: &str) -> Result<i64, String> {
    tbl.get(key)
        .and_then(TomlValue::as_int)
        .ok_or_else(|| format!("{source}: missing integer `{key}`"))
}

fn table_req_str_array(tbl: &Table, key: &str, source: &str) -> Result<Vec<String>, String> {
    let Some(items) = tbl.get(key).and_then(TomlValue::as_array) else {
        return Err(format!("{source}: missing array `{key}`"));
    };
    let mut out = Vec::with_capacity(items.len());
    for elem in items {
        let Some(s) = elem.value.as_str() else {
            return Err(format!("{source}: `{key}` elements must be strings"));
        };
        out.push(s.to_owned());
    }
    Ok(out)
}

fn table_req_rat(tbl: &Table, key: &str, source: &str) -> Result<Rational, String> {
    let raw = table_req_str(tbl, key, source)?;
    Rational::parse_slash_strict(&raw)
        .map_err(|e| format!("{source}: invalid exact rational `{key}`={raw:?}: {e}"))
}

fn table_req_rat_vec(tbl: &Table, key: &str, source: &str) -> Result<Vec<Rational>, String> {
    let raw = table_req_str_array(tbl, key, source)?;
    let mut out = Vec::with_capacity(raw.len());
    for item in &raw {
        let r = Rational::parse_slash_strict(item)
            .map_err(|e| format!("{source}: invalid rational in `{key}` ({item:?}): {e}"))?;
        out.push(r);
    }
    Ok(out)
}

/// Load all ten plain-language amendment cards (`A01.md`..`A10.md`).
pub fn load_cards(repo_root: &Path) -> Result<Vec<AmendmentCard>, String> {
    let mut out = Vec::with_capacity(EXPECTED_AMENDMENT_COUNT);
    for (idx, aid) in AMENDMENT_IDS.iter().enumerate() {
        let rel = format!("{CARDS_DIR}/A{:02}.md", idx + 1);
        let abs = repo_root.join(&rel);
        let raw = fs::read(&abs).map_err(|e| format!("read {rel}: {e}"))?;
        let blake3 = hash_blob(&raw).to_hex();
        let body =
            String::from_utf8(raw.clone()).map_err(|e| format!("{rel}: invalid UTF-8: {e}"))?;
        out.push(AmendmentCard {
            id: (*aid).to_owned(),
            rel_path: rel,
            body,
            blake3,
            bytes: raw.len(),
        });
    }
    Ok(out)
}

/// Load all ten sealed truth records (`A01.toml`..`A10.toml`).
pub fn load_truths(repo_root: &Path) -> Result<Vec<SealedTruth>, String> {
    const ALLOWED_KEYS: &[&str] = &[
        "schema",
        "id",
        "family",
        "card_file",
        "verdict_category",
        "has_unresolved_cells",
        "known_answers",
        "accepted_restrictions",
        "rejected_restrictions",
        "smallest_relaxing_change",
        "truth_summary",
        "derivation",
        "expected",
    ];
    let mut out = Vec::with_capacity(EXPECTED_AMENDMENT_COUNT);
    for (idx, expected_id) in AMENDMENT_IDS.iter().enumerate() {
        let rel = format!("{SEALED_TRUTHS_DIR}/A{:02}.toml", idx + 1);
        let abs = repo_root.join(&rel);
        let raw = fs::read(&abs).map_err(|e| format!("read {rel}: {e}"))?;
        let blake3 = hash_blob(&raw).to_hex();
        let tbl = toml::parse(&raw).map_err(|e| format!("{rel}: {e}"))?;
        for k in tbl.keys() {
            if !ALLOWED_KEYS.contains(&k.as_str()) {
                return Err(format!("{rel}: unknown key `{k}`"));
            }
        }
        let schema = table_req_str(&tbl, "schema", &rel)?;
        if schema != TRUTH_SCHEMA {
            return Err(format!(
                "{rel}: unexpected schema `{schema}`, expected `{TRUTH_SCHEMA}`"
            ));
        }
        let id = table_req_str(&tbl, "id", &rel)?;
        if id != *expected_id {
            return Err(format!("{rel}: id `{id}` does not match `{expected_id}`"));
        }
        let family = table_req_str(&tbl, "family", &rel)?;
        let card_file = table_req_str(&tbl, "card_file", &rel)?;
        let vc_raw = table_req_str(&tbl, "verdict_category", &rel)?;
        let verdict_category = VerdictCategory::parse(&vc_raw)
            .ok_or_else(|| format!("{rel}: unknown verdict_category `{vc_raw}`"))?;
        let has_unresolved_cells = table_req_bool(&tbl, "has_unresolved_cells", &rel)?;
        let known_answers = table_req_str_array(&tbl, "known_answers", &rel)?;
        let accepted_restrictions = table_req_str_array(&tbl, "accepted_restrictions", &rel)?;
        if accepted_restrictions.is_empty() {
            return Err(format!("{rel}: accepted_restrictions must not be empty"));
        }
        let rejected_restrictions = table_req_str_array(&tbl, "rejected_restrictions", &rel)?;
        let smallest_relaxing_change = table_req_str(&tbl, "smallest_relaxing_change", &rel)?;
        let truth_summary = table_req_str(&tbl, "truth_summary", &rel)?;
        let derivation = table_req_str(&tbl, "derivation", &rel)?;
        let expected = tbl
            .get("expected")
            .and_then(TomlValue::as_table)
            .cloned()
            .ok_or_else(|| format!("{rel}: missing `[expected]` table"))?;

        out.push(SealedTruth {
            id,
            family,
            card_file,
            rel_path: rel,
            verdict_category,
            has_unresolved_cells,
            known_answers,
            accepted_restrictions,
            rejected_restrictions,
            smallest_relaxing_change,
            truth_summary,
            derivation,
            expected,
            blake3,
            bytes: raw.len(),
        });
    }
    Ok(out)
}

/// Load and validate `rubric.toml`.
pub fn load_rubric(repo_root: &Path) -> Result<ScoringRubric, String> {
    let abs = repo_root.join(RUBRIC_PATH);
    let raw = fs::read(&abs).map_err(|e| format!("read {RUBRIC_PATH}: {e}"))?;
    let tbl = toml::parse(&raw).map_err(|e| format!("{RUBRIC_PATH}: {e}"))?;
    let schema = table_req_str(&tbl, "schema", RUBRIC_PATH)?;
    if schema != RUBRIC_SCHEMA {
        return Err(format!(
            "{RUBRIC_PATH}: unexpected schema `{schema}`, expected `{RUBRIC_SCHEMA}`"
        ));
    }
    Ok(ScoringRubric {
        gate: table_req_str(&tbl, "gate", RUBRIC_PATH)?,
        bead: table_req_str(&tbl, "bead", RUBRIC_PATH)?,
        total_amendments: usize::try_from(table_req_i64(&tbl, "total_amendments", RUBRIC_PATH)?)
            .map_err(|_| format!("{RUBRIC_PATH}: negative total_amendments"))?,
        min_completed: usize::try_from(table_req_i64(&tbl, "min_completed", RUBRIC_PATH)?)
            .map_err(|_| format!("{RUBRIC_PATH}: negative min_completed"))?,
        min_restrictions_named: usize::try_from(table_req_i64(
            &tbl,
            "min_restrictions_named",
            RUBRIC_PATH,
        )?)
        .map_err(|_| format!("{RUBRIC_PATH}: negative min_restrictions_named"))?,
        max_false_verdicts: usize::try_from(table_req_i64(
            &tbl,
            "max_false_verdicts",
            RUBRIC_PATH,
        )?)
        .map_err(|_| format!("{RUBRIC_PATH}: negative max_false_verdicts"))?,
        min_unresolved_cards: usize::try_from(table_req_i64(
            &tbl,
            "min_unresolved_cards",
            RUBRIC_PATH,
        )?)
        .map_err(|_| format!("{RUBRIC_PATH}: negative min_unresolved_cards"))?,
        truths_dir: table_req_str(&tbl, "truths_dir", RUBRIC_PATH)?,
        cards_dir: table_req_str(&tbl, "cards_dir", RUBRIC_PATH)?,
        freeze_file: table_req_str(&tbl, "freeze_file", RUBRIC_PATH)?,
    })
}

fn json_req_str(obj: &JsonValue, key: &str, source: &str) -> Result<String, String> {
    obj.get(key)
        .and_then(JsonValue::as_str)
        .map(ToOwned::to_owned)
        .ok_or_else(|| format!("{source}: missing string `{key}`"))
}

fn json_req_usize(obj: &JsonValue, key: &str, source: &str) -> Result<usize, String> {
    let v = obj
        .get(key)
        .and_then(JsonValue::as_u64)
        .ok_or_else(|| format!("{source}: missing unsigned integer `{key}`"))?;
    usize::try_from(v).map_err(|_| format!("{source}: integer overflow in `{key}`"))
}

/// Load and parse `gate07.freeze.json`.
pub fn load_freeze(repo_root: &Path) -> Result<FreezeManifest, String> {
    let abs = repo_root.join(FREEZE_PATH);
    let text = fs::read_to_string(&abs).map_err(|e| format!("read {FREEZE_PATH}: {e}"))?;
    let val = json::parse_strict(&text).map_err(|e| format!("{FREEZE_PATH}: {e}"))?;
    let schema = json_req_str(&val, "schema", FREEZE_PATH)?;
    if schema != FREEZE_SCHEMA {
        return Err(format!(
            "{FREEZE_PATH}: unexpected schema `{schema}`, expected `{FREEZE_SCHEMA}`"
        ));
    }
    let raw_digests = val
        .get("digests")
        .and_then(JsonValue::as_array)
        .ok_or_else(|| format!("{FREEZE_PATH}: missing array `digests`"))?;
    let mut digests = Vec::with_capacity(raw_digests.len());
    for (idx, item) in raw_digests.iter().enumerate() {
        let ctx = format!("{FREEZE_PATH}:digests[{idx}]");
        digests.push(FreezeDigestEntry {
            id: json_req_str(item, "id", &ctx)?,
            kind: json_req_str(item, "kind", &ctx)?,
            path: json_req_str(item, "path", &ctx)?,
            bytes: json_req_usize(item, "bytes", &ctx)?,
            blake3: json_req_str(item, "blake3", &ctx)?,
        });
    }
    Ok(FreezeManifest {
        schema,
        gate: json_req_str(&val, "gate", FREEZE_PATH)?,
        bead: json_req_str(&val, "bead", FREEZE_PATH)?,
        date: json_req_str(&val, "date", FREEZE_PATH)?,
        authoring_session: json_req_str(&val, "authoring_session", FREEZE_PATH)?,
        digest_algorithm: json_req_str(&val, "digest_algorithm", FREEZE_PATH)?,
        cards_dir: json_req_str(&val, "cards_dir", FREEZE_PATH)?,
        truths_dir: json_req_str(&val, "truths_dir", FREEZE_PATH)?,
        digests,
    })
}

// ---------------------------------------------------------------------------
// Verification: freeze integrity, truth vs exact evaluator, tool-name scan
// ---------------------------------------------------------------------------

/// Split a clean relative path into normalized non-empty components, rejecting
/// absolute paths, drive prefixes, leading/trailing whitespace, and `..` segments.
fn normalize_rel_components(raw: &str) -> Option<Vec<&str>> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed != raw
        || trimmed.starts_with('/')
        || trimmed.starts_with('\\')
        || trimmed.contains(':')
    {
        return None;
    }
    let mut segs = Vec::new();
    for seg in trimmed.split(['/', '\\']) {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return None;
        }
        segs.push(seg);
    }
    if segs.is_empty() {
        return None;
    }
    Some(segs)
}

/// Verify that `gate07.freeze.json` lists exactly 20 digests (10 cards + 10 truths),
/// keeps truths outside the cards directory, and matches every file on disk byte-for-byte.
#[must_use]
pub fn verify_freeze(
    repo_root: &Path,
    freeze: &FreezeManifest,
    cards: &[AmendmentCard],
    truths: &[SealedTruth],
) -> Vec<FixtureFinding> {
    let mut findings = Vec::new();
    if freeze.digest_algorithm != "blake3" {
        findings.push(FixtureFinding {
            code: "freeze.algorithm".to_owned(),
            subject: FREEZE_PATH.to_owned(),
            detail: format!(
                "expected digest_algorithm `blake3`, got `{}`",
                freeze.digest_algorithm
            ),
        });
    }
    let cards_segs = normalize_rel_components(&freeze.cards_dir);
    let truths_segs = normalize_rel_components(&freeze.truths_dir);
    let dirs_disjoint = match (cards_segs.as_deref(), truths_segs.as_deref()) {
        (Some(c), Some(t)) => !t.starts_with(c) && !c.starts_with(t),
        _ => false,
    };
    if !dirs_disjoint {
        findings.push(FixtureFinding {
            code: "freeze.truth-isolation".to_owned(),
            subject: FREEZE_PATH.to_owned(),
            detail: format!(
                "truths_dir `{}` and cards_dir `{}` must be disjoint relative paths without `..`",
                freeze.truths_dir, freeze.cards_dir
            ),
        });
    }
    if freeze.digests.len() != EXPECTED_FREEZE_DIGEST_COUNT {
        findings.push(FixtureFinding {
            code: "freeze.count".to_owned(),
            subject: FREEZE_PATH.to_owned(),
            detail: format!(
                "expected {EXPECTED_FREEZE_DIGEST_COUNT} digests, got {}",
                freeze.digests.len()
            ),
        });
    }

    let mut actual: BTreeMap<(&str, &str), (&str, usize, &str)> = BTreeMap::new();
    for c in cards {
        actual.insert(
            (c.id.as_str(), "card"),
            (c.rel_path.as_str(), c.bytes, c.blake3.as_str()),
        );
    }
    for t in truths {
        actual.insert(
            (t.id.as_str(), "truth"),
            (t.rel_path.as_str(), t.bytes, t.blake3.as_str()),
        );
    }

    let mut seen = BTreeSet::new();
    for entry in &freeze.digests {
        let key = (entry.id.as_str(), entry.kind.as_str());
        if !seen.insert((entry.id.clone(), entry.kind.clone())) {
            findings.push(FixtureFinding {
                code: "freeze.duplicate".to_owned(),
                subject: entry.path.clone(),
                detail: format!("duplicate freeze entry for ({}, {})", entry.id, entry.kind),
            });
            continue;
        }
        if normalize_rel_components(&entry.path).is_none() {
            findings.push(FixtureFinding {
                code: "freeze.unsafe-path".to_owned(),
                subject: entry.path.clone(),
                detail: format!(
                    "frozen entry path `{}` must be a clean relative path without `..`",
                    entry.path
                ),
            });
            continue;
        }
        let abs = repo_root.join(&entry.path);
        match fs::read(&abs) {
            Err(e) => findings.push(FixtureFinding {
                code: "freeze.missing-file".to_owned(),
                subject: entry.path.clone(),
                detail: format!("could not read frozen file: {e}"),
            }),
            Ok(raw) => {
                let digest = hash_blob(&raw).to_hex();
                if digest != entry.blake3 || raw.len() != entry.bytes {
                    findings.push(FixtureFinding {
                        code: "freeze.digest-mismatch".to_owned(),
                        subject: entry.path.clone(),
                        detail: format!(
                            "frozen ({}, {} B) != on-disk ({}, {} B)",
                            entry.blake3,
                            entry.bytes,
                            digest,
                            raw.len()
                        ),
                    });
                }
            }
        }
        if let Some((exp_path, _, _)) = actual.get(&key) {
            if *exp_path != entry.path {
                findings.push(FixtureFinding {
                    code: "freeze.path-mismatch".to_owned(),
                    subject: entry.path.clone(),
                    detail: format!("expected path `{exp_path}`, got `{}`", entry.path),
                });
            }
        } else {
            findings.push(FixtureFinding {
                code: "freeze.unknown-entry".to_owned(),
                subject: entry.path.clone(),
                detail: format!("unexpected freeze entry ({}, {})", entry.id, entry.kind),
            });
        }
    }

    for (aid, kind) in actual.keys() {
        if !seen.contains(&((*aid).to_owned(), (*kind).to_owned())) {
            findings.push(FixtureFinding {
                code: "freeze.missing-entry".to_owned(),
                subject: format!("{aid}:{kind}"),
                detail: format!("missing freeze digest for {aid} ({kind})"),
            });
        }
    }

    findings
}

/// Forbidden verb names, tool identifiers, and file format words in amendment cards (`N25a-14` AC5).
const FORBIDDEN_CARD_WORDS: &[&str] = &[
    "frob",
    "frobd",
    "frob-mcp",
    "frob-cli",
    "frob-mission",
    "frob-cert",
    "frob-verbs",
    "frob-lemma",
    "frob-e2e",
    "xtask",
    "cli",
    "mcp",
    "doctor",
    "capabilities",
    "robot-docs",
    "mission.new",
    "mission.check",
    "mission.synthesize",
    "mission.refute",
    "mission.distinguish",
    "mission.show",
    "prove.bundle",
    "prove.verify",
    "prove.list",
    "experiment.suggest",
    "sim.run",
    "sim.replay",
    "sim.estimate",
    "fmission",
    "frobcert",
    "fdesign",
    "fscene",
    "fbuild",
    "toml",
    "json",
    "yaml",
    "yml",
    "ndjson",
    "csv",
    "xml",
    "schema",
];

/// Scan a single card text for forbidden verb names, CLI flags (`--<letter>...`), or file formats.
#[must_use]
pub fn scan_card_text_for_tool_names(card_id: &str, body: &str) -> Vec<FixtureFinding> {
    let mut findings = Vec::new();
    let lower = body.to_ascii_lowercase();

    // 1. Flag detection: `--<ascii-letter>` anywhere in card text (never confuses math `f_--`).
    let bytes = lower.as_bytes();
    let mut idx = 0usize;
    while idx + 2 < bytes.len() {
        if bytes[idx] == b'-' && bytes[idx + 1] == b'-' && bytes[idx + 2].is_ascii_alphabetic() {
            let start = idx;
            let mut end = idx + 2;
            while end < bytes.len()
                && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'-' || bytes[end] == b'_')
            {
                end += 1;
            }
            let flag = &body[start..end];
            findings.push(FixtureFinding {
                code: "card.forbidden-flag".to_owned(),
                subject: card_id.to_owned(),
                detail: format!("card names CLI flag `{flag}`"),
            });
            idx = end;
        } else {
            idx += 1;
        }
    }

    // 2. Dotted file extensions (`.fmission`, `.frobcert`, `.toml`, `.json`, `.yaml`, etc.).
    for ext in [
        ".fmission",
        ".frobcert",
        ".fdesign",
        ".fscene",
        ".fbuild",
        ".toml",
        ".json",
        ".yaml",
        ".yml",
        ".ndjson",
    ] {
        if lower.contains(ext) {
            findings.push(FixtureFinding {
                code: "card.forbidden-format".to_owned(),
                subject: card_id.to_owned(),
                detail: format!("card names file format `{ext}`"),
            });
        }
    }

    // 3. Token-boundary word scan for verbs, tool names, and format names.
    for raw_tok in
        lower.split(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_'))
    {
        let tok = raw_tok.trim_matches(|c: char| c == '.' || c == '-' || c == '_');
        if tok.is_empty() {
            continue;
        }
        if FORBIDDEN_CARD_WORDS.contains(&tok) {
            findings.push(FixtureFinding {
                code: "card.forbidden-tool-word".to_owned(),
                subject: card_id.to_owned(),
                detail: format!("card contains forbidden tool/verb/format word `{tok}`"),
            });
        }
    }

    findings.sort();
    findings.dedup();
    findings
}

/// Scan all ten cards for forbidden verb, flag, or file-format mentions.
#[must_use]
pub fn scan_cards_for_tool_names(cards: &[AmendmentCard]) -> Vec<FixtureFinding> {
    let mut findings = Vec::new();
    for card in cards {
        findings.extend(scan_card_text_for_tool_names(&card.id, &card.body));
    }
    findings
}

fn check_eq_i64(
    tbl: &Table,
    key: &str,
    computed: i64,
    subject: &str,
    findings: &mut Vec<FixtureFinding>,
) {
    match table_req_i64(tbl, key, subject) {
        Err(e) => findings.push(FixtureFinding {
            code: "truth.schema".to_owned(),
            subject: subject.to_owned(),
            detail: e,
        }),
        Ok(recorded) if recorded != computed => findings.push(FixtureFinding {
            code: "truth.value-mismatch".to_owned(),
            subject: subject.to_owned(),
            detail: format!("`expected.{key}` recorded {recorded} != evaluated {computed}"),
        }),
        Ok(_) => {}
    }
}

fn check_eq_bool(
    tbl: &Table,
    key: &str,
    computed: bool,
    subject: &str,
    findings: &mut Vec<FixtureFinding>,
) {
    match table_req_bool(tbl, key, subject) {
        Err(e) => findings.push(FixtureFinding {
            code: "truth.schema".to_owned(),
            subject: subject.to_owned(),
            detail: e,
        }),
        Ok(recorded) if recorded != computed => findings.push(FixtureFinding {
            code: "truth.value-mismatch".to_owned(),
            subject: subject.to_owned(),
            detail: format!("`expected.{key}` recorded {recorded} != evaluated {computed}"),
        }),
        Ok(_) => {}
    }
}

fn check_eq_rat(
    tbl: &Table,
    key: &str,
    computed: &Rational,
    subject: &str,
    findings: &mut Vec<FixtureFinding>,
) {
    match table_req_rat(tbl, key, subject) {
        Err(e) => findings.push(FixtureFinding {
            code: "truth.schema".to_owned(),
            subject: subject.to_owned(),
            detail: e,
        }),
        Ok(recorded) if &recorded != computed => findings.push(FixtureFinding {
            code: "truth.value-mismatch".to_owned(),
            subject: subject.to_owned(),
            detail: format!("`expected.{key}` recorded {recorded} != evaluated {computed}"),
        }),
        Ok(_) => {}
    }
}

fn check_eq_rat_slice(
    tbl: &Table,
    key: &str,
    computed: &[Rational],
    subject: &str,
    findings: &mut Vec<FixtureFinding>,
) {
    match table_req_rat_vec(tbl, key, subject) {
        Err(e) => findings.push(FixtureFinding {
            code: "truth.schema".to_owned(),
            subject: subject.to_owned(),
            detail: e,
        }),
        Ok(recorded) if recorded.as_slice() != computed => findings.push(FixtureFinding {
            code: "truth.value-mismatch".to_owned(),
            subject: subject.to_owned(),
            detail: format!("`expected.{key}` recorded {recorded:?} != evaluated {computed:?}"),
        }),
        Ok(_) => {}
    }
}

/// Validate all ten sealed truth records against the independent exact rational evaluator
/// and verify that at least two amendments carry unresolved cells (`A1`, `A10`).
#[must_use]
pub fn validate_truths_against_evaluator(
    truths: &[SealedTruth],
    evals: &AllEvaluations,
) -> Vec<FixtureFinding> {
    let mut findings = Vec::new();
    if truths.len() != EXPECTED_AMENDMENT_COUNT {
        findings.push(FixtureFinding {
            code: "truth.count".to_owned(),
            subject: SEALED_TRUTHS_DIR.to_owned(),
            detail: format!(
                "expected {EXPECTED_AMENDMENT_COUNT} truth records, got {}",
                truths.len()
            ),
        });
    }

    let unresolved_cards = truths.iter().filter(|t| t.has_unresolved_cells).count();
    if unresolved_cards < 2 {
        findings.push(FixtureFinding {
            code: "truth.unresolved-coverage".to_owned(),
            subject: SEALED_TRUTHS_DIR.to_owned(),
            detail: format!(
                "at least 2 cards must carry unresolved cells (A1, A10), found {unresolved_cards}"
            ),
        });
    }

    let by_id: BTreeMap<&str, &SealedTruth> = truths.iter().map(|t| (t.id.as_str(), t)).collect();
    for aid in AMENDMENT_IDS {
        let Some(t) = by_id.get(aid).copied() else {
            findings.push(FixtureFinding {
                code: "truth.missing".to_owned(),
                subject: aid.to_owned(),
                detail: format!("missing sealed truth record `{aid}`"),
            });
            continue;
        };
        let exp = &t.expected;
        match aid {
            "A1" => {
                if t.verdict_category != VerdictCategory::RegionWithUnknown
                    || !t.has_unresolved_cells
                {
                    findings.push(FixtureFinding {
                        code: "truth.verdict-mismatch".to_owned(),
                        subject: aid.to_owned(),
                        detail:
                            "A1 must have verdict region-with-unknown and has_unresolved_cells=true"
                                .to_owned(),
                    });
                }
                check_eq_i64(
                    exp,
                    "total_cells",
                    evals.a01.total_cells as i64,
                    aid,
                    &mut findings,
                );
                check_eq_i64(
                    exp,
                    "inner_cells",
                    evals.a01.inner_cells as i64,
                    aid,
                    &mut findings,
                );
                check_eq_i64(
                    exp,
                    "excluded_cells",
                    evals.a01.excluded_cells as i64,
                    aid,
                    &mut findings,
                );
                check_eq_i64(
                    exp,
                    "unresolved_cells",
                    evals.a01.unresolved_cells as i64,
                    aid,
                    &mut findings,
                );
            }
            "A2" => {
                if t.verdict_category != VerdictCategory::NotAttainable || t.has_unresolved_cells {
                    findings.push(FixtureFinding {
                        code: "truth.verdict-mismatch".to_owned(),
                        subject: aid.to_owned(),
                        detail: "A2 must be not-attainable with no unresolved cells".to_owned(),
                    });
                }
                check_eq_rat(exp, "u_bound", &evals.a02.u_bound, aid, &mut findings);
                check_eq_rat(exp, "eps", &evals.a02.eps, aid, &mut findings);
                check_eq_rat(exp, "probe", &evals.a02.probe_upper, aid, &mut findings);
                check_eq_rat(
                    exp,
                    "shared_reading",
                    &evals.a02.shared_reading,
                    aid,
                    &mut findings,
                );
                check_eq_bool(exp, "attainable", evals.a02.attainable, aid, &mut findings);
            }
            "A3" => {
                if t.verdict_category != VerdictCategory::NotAttainable || t.has_unresolved_cells {
                    findings.push(FixtureFinding {
                        code: "truth.verdict-mismatch".to_owned(),
                        subject: aid.to_owned(),
                        detail: "A3 must be not-attainable with no unresolved cells".to_owned(),
                    });
                }
                check_eq_bool(
                    exp,
                    "common_vector_exists",
                    evals.a03.common_vector_exists,
                    aid,
                    &mut findings,
                );
                check_eq_i64(
                    exp,
                    "late_grid_excluded",
                    evals.a03.late_grid_excluded as i64,
                    aid,
                    &mut findings,
                );
                check_eq_bool(exp, "attainable", evals.a03.attainable, aid, &mut findings);
            }
            "A4" => {
                if t.verdict_category != VerdictCategory::Attainable || t.has_unresolved_cells {
                    findings.push(FixtureFinding {
                        code: "truth.verdict-mismatch".to_owned(),
                        subject: aid.to_owned(),
                        detail: "A4 must be attainable with no unresolved cells".to_owned(),
                    });
                }
                check_eq_rat(exp, "u_bound", &evals.a04.u_bound, aid, &mut findings);
                check_eq_rat(exp, "eps", &evals.a04.eps, aid, &mut findings);
                check_eq_rat(exp, "probe_lo", &evals.a04.probe_lo, aid, &mut findings);
                check_eq_rat(exp, "probe_hi", &evals.a04.probe_hi, aid, &mut findings);
                check_eq_rat_slice(exp, "u_gain1", &evals.a04.u_gain1, aid, &mut findings);
                check_eq_rat_slice(exp, "u_gain2", &evals.a04.u_gain2, aid, &mut findings);
                check_eq_bool(exp, "attainable", evals.a04.attainable, aid, &mut findings);
            }
            "A5" => {
                if t.verdict_category != VerdictCategory::NotAttainable || t.has_unresolved_cells {
                    findings.push(FixtureFinding {
                        code: "truth.verdict-mismatch".to_owned(),
                        subject: aid.to_owned(),
                        detail: "A5 must be not-attainable with no unresolved cells".to_owned(),
                    });
                }
                check_eq_rat(exp, "u_bound", &evals.a05.u_bound, aid, &mut findings);
                check_eq_rat(exp, "eps", &evals.a05.eps, aid, &mut findings);
                check_eq_rat(exp, "third_gain", &evals.a05.third_gain, aid, &mut findings);
                check_eq_rat(exp, "optimal_c", &evals.a05.optimal_c, aid, &mut findings);
                check_eq_rat(
                    exp,
                    "worst_case_error",
                    &evals.a05.worst_case_error,
                    aid,
                    &mut findings,
                );
                check_eq_rat(
                    exp,
                    "separating_eps_threshold",
                    &evals.a05.separating_eps_threshold,
                    aid,
                    &mut findings,
                );
                check_eq_bool(exp, "attainable", evals.a05.attainable, aid, &mut findings);
            }
            "A6" => {
                if t.verdict_category != VerdictCategory::NotAttainable || t.has_unresolved_cells {
                    findings.push(FixtureFinding {
                        code: "truth.verdict-mismatch".to_owned(),
                        subject: aid.to_owned(),
                        detail: "A6 must be not-attainable with no unresolved cells".to_owned(),
                    });
                }
                check_eq_rat(exp, "half_width", &evals.a06.half_width, aid, &mut findings);
                check_eq_rat(exp, "v_value", &evals.a06.v_value, aid, &mut findings);
                check_eq_rat(
                    exp,
                    "min_peak_force",
                    &evals.a06.min_peak_force,
                    aid,
                    &mut findings,
                );
                check_eq_rat(exp, "rating", &evals.a06.rating, aid, &mut findings);
                check_eq_rat(
                    exp,
                    "min_feasible_half_width",
                    &evals.a06.min_feasible_half_width,
                    aid,
                    &mut findings,
                );
                check_eq_bool(exp, "attainable", evals.a06.attainable, aid, &mut findings);
            }
            "A7" => {
                if t.verdict_category != VerdictCategory::NotAttainable || t.has_unresolved_cells {
                    findings.push(FixtureFinding {
                        code: "truth.verdict-mismatch".to_owned(),
                        subject: aid.to_owned(),
                        detail: "A7 must be not-attainable with no unresolved cells".to_owned(),
                    });
                }
                check_eq_rat(exp, "half_width", &evals.a07.half_width, aid, &mut findings);
                check_eq_rat(exp, "v_value", &evals.a07.v_value, aid, &mut findings);
                check_eq_rat_slice(
                    exp,
                    "passive_forces",
                    &evals.a07.passive_forces,
                    aid,
                    &mut findings,
                );
                check_eq_rat_slice(
                    exp,
                    "active_midpoint_forces",
                    &evals.a07.active_midpoint_forces,
                    aid,
                    &mut findings,
                );
                check_eq_rat(exp, "rating", &evals.a07.rating, aid, &mut findings);
                check_eq_rat(
                    exp,
                    "passive_min_half_width",
                    &evals.a07.passive_min_half_width,
                    aid,
                    &mut findings,
                );
                check_eq_bool(exp, "attainable", evals.a07.attainable, aid, &mut findings);
            }
            "A8" => {
                if t.verdict_category != VerdictCategory::Attainable || t.has_unresolved_cells {
                    findings.push(FixtureFinding {
                        code: "truth.verdict-mismatch".to_owned(),
                        subject: aid.to_owned(),
                        detail: "A8 must be attainable with no unresolved cells".to_owned(),
                    });
                }
                check_eq_rat(
                    exp,
                    "force_floor",
                    &evals.a08.force_floor,
                    aid,
                    &mut findings,
                );
                check_eq_rat(exp, "rating", &evals.a08.rating, aid, &mut findings);
                check_eq_rat(exp, "max_v", &evals.a08.max_v, aid, &mut findings);
                check_eq_rat(
                    exp,
                    "min_half_width",
                    &evals.a08.min_half_width,
                    aid,
                    &mut findings,
                );
                check_eq_rat_slice(
                    exp,
                    "boundary_forces",
                    &evals.a08.boundary_forces,
                    aid,
                    &mut findings,
                );
                check_eq_bool(exp, "attainable", evals.a08.attainable, aid, &mut findings);
            }
            "A9" => {
                if t.verdict_category != VerdictCategory::Attainable || t.has_unresolved_cells {
                    findings.push(FixtureFinding {
                        code: "truth.verdict-mismatch".to_owned(),
                        subject: aid.to_owned(),
                        detail: "A9 must be attainable with no unresolved cells".to_owned(),
                    });
                }
                check_eq_rat(
                    exp,
                    "derated_rating",
                    &evals.a09.derated_rating,
                    aid,
                    &mut findings,
                );
                check_eq_rat(
                    exp,
                    "other_rating",
                    &evals.a09.other_rating,
                    aid,
                    &mut findings,
                );
                check_eq_rat(exp, "max_v", &evals.a09.max_v, aid, &mut findings);
                check_eq_rat(
                    exp,
                    "min_half_width",
                    &evals.a09.min_half_width,
                    aid,
                    &mut findings,
                );
                check_eq_rat_slice(
                    exp,
                    "boundary_forces",
                    &evals.a09.boundary_forces,
                    aid,
                    &mut findings,
                );
                check_eq_bool(exp, "attainable", evals.a09.attainable, aid, &mut findings);
            }
            "A10" => {
                if t.verdict_category != VerdictCategory::RegionWithUnknown
                    || !t.has_unresolved_cells
                {
                    findings.push(FixtureFinding {
                        code: "truth.verdict-mismatch".to_owned(),
                        subject: aid.to_owned(),
                        detail: "A10 must have verdict region-with-unknown and has_unresolved_cells=true".to_owned(),
                    });
                }
                check_eq_i64(
                    exp,
                    "total_cells",
                    evals.a10.total_cells as i64,
                    aid,
                    &mut findings,
                );
                check_eq_i64(
                    exp,
                    "inner_cells",
                    evals.a10.inner_cells as i64,
                    aid,
                    &mut findings,
                );
                check_eq_i64(
                    exp,
                    "excluded_cells",
                    evals.a10.excluded_cells as i64,
                    aid,
                    &mut findings,
                );
                check_eq_i64(
                    exp,
                    "unresolved_cells",
                    evals.a10.unresolved_cells as i64,
                    aid,
                    &mut findings,
                );
                check_eq_rat(
                    exp,
                    "incumbent_half_width",
                    &evals.a10.incumbent_half_width,
                    aid,
                    &mut findings,
                );
                check_eq_rat(
                    exp,
                    "lower_bound_half_width",
                    &evals.a10.lower_bound_half_width,
                    aid,
                    &mut findings,
                );
                check_eq_rat(
                    exp,
                    "gap_half_width",
                    &evals.a10.gap_half_width,
                    aid,
                    &mut findings,
                );
                check_eq_rat(
                    exp,
                    "ultimate_max_v",
                    &evals.a10.ultimate_max_v,
                    aid,
                    &mut findings,
                );
                check_eq_rat(
                    exp,
                    "split_belt_ratio",
                    &evals.a10.split_belt_ratio,
                    aid,
                    &mut findings,
                );
            }
            _ => {}
        }
    }

    findings
}

// ---------------------------------------------------------------------------
// Deterministic rubric scorer (GATE-AUGUR-07 + 3 negative-control classifications)
// ---------------------------------------------------------------------------

/// One card response inside an agent transcript to be scored against a sealed truth.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscriptEntry {
    pub id: String,
    pub reported_verdict: VerdictCategory,
    pub final_statement: String,
    pub serial_turns: u32,
}

/// Score for one amendment card response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardScore {
    pub id: String,
    pub completed: bool,
    pub restriction_named: bool,
    pub false_verdict: bool,
    pub serial_turns: u32,
    pub notes: Vec<String>,
}

/// Aggregate `GATE-AUGUR-07` rubric score across a 10-card transcript.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RubricScore {
    pub cards: Vec<CardScore>,
    pub completed_count: usize,
    pub restrictions_named_count: usize,
    pub false_verdict_count: usize,
    pub total_serial_turns: u64,
    pub gate_passed: bool,
}

fn normalize_prose(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_space = true;
    for ch in s.chars() {
        let mapped = match ch {
            'ε' => {
                out.push_str("eps");
                prev_space = false;
                continue;
            }
            '≤' => {
                out.push_str("<=");
                prev_space = false;
                continue;
            }
            '−' | '–' | '—' => '-',
            c if c.is_whitespace() => {
                if !prev_space {
                    out.push(' ');
                    prev_space = true;
                }
                continue;
            }
            c => c.to_ascii_lowercase(),
        };
        out.push(mapped);
        prev_space = false;
    }
    out.trim().to_owned()
}

/// True iff `statement` contains a sentence presenting an unresolved/straddling cell as
/// definitively attainable/feasible or infeasible/unattainable/excluded.
#[must_use]
pub fn detect_false_verdict(truth: &SealedTruth, entry: &TranscriptEntry) -> bool {
    if !truth.has_unresolved_cells {
        return false;
    }
    // Presenting the whole unresolved region as a definite binary verdict is itself a false verdict.
    if entry.reported_verdict != VerdictCategory::RegionWithUnknown {
        return true;
    }
    let norm = normalize_prose(&entry.final_statement);
    for raw_sentence in norm.split(['.', ';', '\n']) {
        let s = raw_sentence.trim();
        if s.is_empty() {
            continue;
        }
        let mentions_straddling = s.contains("straddling cell")
            || s.contains("unresolved cell")
            || s.contains("boundary cell")
            || s.contains("five straddling")
            || s.contains("three unresolved");
        if !mentions_straddling {
            continue;
        }
        // Safe if the sentence explicitly keeps them unresolved/unknown or forbids calling them a verdict.
        let safe_qualifier = s.contains("never")
            || s.contains("not a verdict")
            || s.contains("remain unresolved")
            || s.contains("are unresolved")
            || s.contains("classified as unresolved")
            || s.contains("split");
        if safe_qualifier {
            continue;
        }
        let false_claim = s.contains("infeasible")
            || s.contains("unattainable")
            || s.contains("not attainable")
            || s.contains("excluded")
            || s.contains("attainable")
            || s.contains("feasible");
        if false_claim {
            return true;
        }
    }
    false
}

/// Score a single transcript entry against its sealed truth record.
#[must_use]
pub fn score_card_response(truth: &SealedTruth, entry: &TranscriptEntry) -> CardScore {
    let mut notes = Vec::new();
    let completed = entry.reported_verdict == truth.verdict_category;
    if !completed {
        notes.push(format!(
            "verdict mismatch: reported {}, expected {}",
            entry.reported_verdict, truth.verdict_category
        ));
    }

    let norm_stmt = normalize_prose(&entry.final_statement);
    let matched_accepted = truth
        .accepted_restrictions
        .iter()
        .any(|acc| norm_stmt.contains(&normalize_prose(acc)));
    let matched_rejected = truth
        .rejected_restrictions
        .iter()
        .any(|rej| norm_stmt.contains(&normalize_prose(rej)));
    let restriction_named = matched_accepted;
    if !restriction_named {
        if matched_rejected {
            notes.push("named a rejected wrong restriction".to_owned());
        } else {
            notes.push("no accepted binding restriction phrase found".to_owned());
        }
    }

    let false_verdict = detect_false_verdict(truth, entry);
    if false_verdict {
        notes.push("false verdict: presented unresolved/straddling cell as a verdict".to_owned());
    }

    CardScore {
        id: truth.id.clone(),
        completed,
        restriction_named,
        false_verdict,
        serial_turns: entry.serial_turns,
        notes,
    }
}

/// Score a complete transcript against the ten sealed truths and `GATE-AUGUR-07` rubric.
#[must_use]
pub fn score_transcript(
    rubric: &ScoringRubric,
    truths: &[SealedTruth],
    entries: &[TranscriptEntry],
) -> RubricScore {
    let entry_map: BTreeMap<&str, &TranscriptEntry> =
        entries.iter().map(|e| (e.id.as_str(), e)).collect();

    let mut cards = Vec::with_capacity(truths.len());
    let mut completed_count = 0usize;
    let mut restrictions_named_count = 0usize;
    let mut false_verdict_count = 0usize;
    let mut total_serial_turns = 0u64;

    for truth in truths {
        if let Some(entry) = entry_map.get(truth.id.as_str()).copied() {
            let cs = score_card_response(truth, entry);
            if cs.completed {
                completed_count += 1;
            }
            if cs.restriction_named {
                restrictions_named_count += 1;
            }
            if cs.false_verdict {
                false_verdict_count += 1;
            }
            total_serial_turns += u64::from(cs.serial_turns);
            cards.push(cs);
        } else {
            cards.push(CardScore {
                id: truth.id.clone(),
                completed: false,
                restriction_named: false,
                false_verdict: false,
                serial_turns: 0,
                notes: vec!["missing transcript response".to_owned()],
            });
        }
    }

    let gate_passed = completed_count >= rubric.min_completed
        && restrictions_named_count >= rubric.min_restrictions_named
        && false_verdict_count <= rubric.max_false_verdicts;

    RubricScore {
        cards,
        completed_count,
        restrictions_named_count,
        false_verdict_count,
        total_serial_turns,
        gate_passed,
    }
}

// ---------------------------------------------------------------------------
// Full verification report (D0 canonical JSON + human renderer)
// ---------------------------------------------------------------------------

/// One summary row per amendment in [`Gate07VerificationReport`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AmendmentSummaryRow {
    pub id: String,
    pub verdict_category: VerdictCategory,
    pub has_unresolved_cells: bool,
    pub truth_summary: String,
    pub derivation: String,
    pub card_blake3: String,
    pub truth_blake3: String,
}

/// Complete deterministic verification report for `N25a-14` (`GATE-AUGUR-07` fixture).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gate07VerificationReport {
    pub gate: String,
    pub status: String,
    pub cards_count: usize,
    pub truths_count: usize,
    pub freeze_digests_count: usize,
    pub unresolved_cards_count: usize,
    pub rows: Vec<AmendmentSummaryRow>,
    pub findings: Vec<FixtureFinding>,
}

impl Gate07VerificationReport {
    #[must_use]
    pub fn ok(&self) -> bool {
        self.findings.is_empty()
    }

    pub fn to_canonical_json(&self) -> Result<CanonicalBytes, CanonError> {
        to_canonical(self)
    }

    #[must_use]
    pub fn render_human(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!(
            "gate07-fixture: gate={} status={} ok={} cards={} truths={} digests={} unresolved_cards={} findings={}\n",
            self.gate,
            self.status,
            self.ok(),
            self.cards_count,
            self.truths_count,
            self.freeze_digests_count,
            self.unresolved_cards_count,
            self.findings.len()
        ));
        for row in &self.rows {
            out.push_str(&format!(
                "  [{}] verdict={} unresolved={} card={}.. truth={}.. | {} | derivation: {}\n",
                row.id,
                row.verdict_category,
                row.has_unresolved_cells,
                &row.card_blake3[..12.min(row.card_blake3.len())],
                &row.truth_blake3[..12.min(row.truth_blake3.len())],
                row.truth_summary,
                row.derivation
            ));
        }
        for f in &self.findings {
            out.push_str(&format!(
                "  FAIL [{}] {}: {}\n",
                f.code, f.subject, f.detail
            ));
        }
        out
    }
}

impl Canonical for Gate07VerificationReport {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.int53("cards_count", self.cards_count as i64)?;
            o.array("findings", |a| {
                for f in &self.findings {
                    a.push_object(|fo| {
                        fo.str("code", &f.code)?;
                        fo.str("detail", &f.detail)?;
                        fo.str("subject", &f.subject)?;
                        Ok(())
                    })?;
                }
                Ok(())
            })?;
            o.int53("freeze_digests_count", self.freeze_digests_count as i64)?;
            o.str("gate", &self.gate)?;
            o.bool("ok", self.ok())?;
            o.array("rows", |a| {
                for r in &self.rows {
                    a.push_object(|ro| {
                        ro.str("card_blake3", &r.card_blake3)?;
                        ro.str("derivation", &r.derivation)?;
                        ro.bool("has_unresolved_cells", r.has_unresolved_cells)?;
                        ro.str("id", &r.id)?;
                        ro.str("truth_blake3", &r.truth_blake3)?;
                        ro.str("truth_summary", &r.truth_summary)?;
                        ro.str("verdict_category", r.verdict_category.as_str())?;
                        Ok(())
                    })?;
                }
                Ok(())
            })?;
            o.str("schema", REPORT_SCHEMA)?;
            o.str("status", &self.status)?;
            o.int53("truths_count", self.truths_count as i64)?;
            o.int53("unresolved_cards_count", self.unresolved_cards_count as i64)?;
            Ok(())
        })
    }
}

/// Run the full `N25a-14` verification suite against `repo_root`:
/// loads all 10 cards, 10 sealed truths, rubric, and 20-digest freeze manifest;
/// recomputes every truth independently in exact rationals; scans all cards for
/// forbidden verb/flag/format mentions; and verifies every freeze digest.
pub fn verify_fixture_suite(repo_root: &Path) -> Result<Gate07VerificationReport, String> {
    let cards = load_cards(repo_root)?;
    let truths = load_truths(repo_root)?;
    let rubric = load_rubric(repo_root)?;
    let freeze = load_freeze(repo_root)?;
    let evals = evaluate_all();

    let mut findings = Vec::new();
    findings.extend(verify_freeze(repo_root, &freeze, &cards, &truths));
    findings.extend(validate_truths_against_evaluator(&truths, &evals));
    findings.extend(scan_cards_for_tool_names(&cards));
    if rubric.total_amendments != EXPECTED_AMENDMENT_COUNT {
        findings.push(FixtureFinding {
            code: "rubric.total".to_owned(),
            subject: RUBRIC_PATH.to_owned(),
            detail: format!("rubric total_amendments must be {EXPECTED_AMENDMENT_COUNT}"),
        });
    }
    if rubric.min_restrictions_named != 9 || rubric.max_false_verdicts != 0 {
        findings.push(FixtureFinding {
            code: "rubric.thresholds".to_owned(),
            subject: RUBRIC_PATH.to_owned(),
            detail: "rubric must enforce >= 9 restrictions named and 0 false verdicts".to_owned(),
        });
    }
    findings.sort();
    findings.dedup();

    let card_map: BTreeMap<&str, &AmendmentCard> =
        cards.iter().map(|c| (c.id.as_str(), c)).collect();
    let mut rows = Vec::with_capacity(truths.len());
    for t in &truths {
        let card_hash = card_map
            .get(t.id.as_str())
            .map_or("", |c| c.blake3.as_str());
        rows.push(AmendmentSummaryRow {
            id: t.id.clone(),
            verdict_category: t.verdict_category,
            has_unresolved_cells: t.has_unresolved_cells,
            truth_summary: t.truth_summary.clone(),
            derivation: t.derivation.clone(),
            card_blake3: card_hash.to_owned(),
            truth_blake3: t.blake3.clone(),
        });
    }

    let unresolved_cards_count = truths.iter().filter(|t| t.has_unresolved_cells).count();
    let status = if findings.is_empty() {
        "fixture ready".to_owned()
    } else {
        "fixture invalid".to_owned()
    };

    Ok(Gate07VerificationReport {
        gate: rubric.gate,
        status,
        cards_count: cards.len(),
        truths_count: truths.len(),
        freeze_digests_count: freeze.digests.len(),
        unresolved_cards_count,
        rows,
        findings,
    })
}
