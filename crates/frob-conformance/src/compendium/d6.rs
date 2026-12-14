#![deny(unsafe_code)]

//! Appendix D.6 exact reference oracles: missions, information, and certificates (`N12-46`).
//!
//! Pure `std` + `crate::compendium::rat` (arbitrary-precision exact rationals over `ℚ`).
//! Zero production crate imports (`frob_mission`, `frob_sense`, `frob_cert`, etc. are forbidden),
//! zero `unsafe`, determinism class D0, prints nothing (rule L-7).
//!
//! Every oracle is deliberately small enough to audit by reading and solves the hand-checkable
//! fixtures of Appendix D.6 by exact rational arithmetic, finite enumeration, and exact linear
//! vertex enumeration.

use crate::compendium::rat::{Rat, r, ri};

// =========================================================================
// Shared 3-tick scalar docking physics (Rows 1, 3, 5)
// =========================================================================
//
// Unit mass, three unit ticks t = 0 -> 1 -> 2 -> 3, hidden gain g > 0,
// piecewise-constant acceleration a_k = g * u_k with |u_k| <= U:
//   v_1 = g * u_1
//   v_2 = g * (u_1 + u_2)
//   v_3 = g * (u_1 + u_2 + u_3)
//   x_1 = (1/2) * g * u_1
//   x_2 = x_1 + v_1 + (1/2) * g * u_2
//   x_3 = x_2 + v_2 + (1/2) * g * u_3 = g * ((5/2)*u_1 + (3/2)*u_2 + (1/2)*u_3)
//
// Reaching rest (v_3 = 0) forces u_3 = -(u_1 + u_2), under which:
//   x_3 = g * (2*u_1 + u_2)
//   v_2 = g * (u_1 + u_2)

/// Complete trajectory of the 3-tick scalar docking fixture in exact rationals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockingTrajectory {
    pub x1: Rat,
    pub v1: Rat,
    pub x2: Rat,
    pub v2: Rat,
    pub x3: Rat,
    pub v3: Rat,
}

/// Simulate the 3-tick scalar docking model exactly in `ℚ`.
#[must_use]
pub fn docking_simulate(gain: &Rat, u1: &Rat, u2: &Rat, u3: &Rat) -> DockingTrajectory {
    let half = r(1, 2);
    let a1 = gain * u1;
    let a2 = gain * u2;
    let a3 = gain * u3;

    let v1 = a1.clone();
    let x1 = &half * &a1;

    let v2 = &v1 + &a2;
    let x2 = &x1 + &v1 + &half * &a2;

    let v3 = &v2 + &a3;
    let x3 = &x2 + &v2 + &half * &a3;

    DockingTrajectory {
        x1,
        v1,
        x2,
        v2,
        x3,
        v3,
    }
}

/// Exact commands `(u1, u2, u3)` that dock gain `g` from `(0, 0)` to `(1, 0)` given first
/// command `p = u1`.
#[must_use]
pub fn docking_commands_for_gain(gain: &Rat, p: &Rat) -> (Rat, Rat, Rat) {
    let inv_g = &Rat::one() / gain;
    let two_p = &ri(2) * p;
    let u2 = &inv_g - &two_p;
    let u3 = p - &inv_g;
    (p.clone(), u2, u3)
}

/// Check whether exact docking to `(1, 0)` with bound `U` and optional `v2 >= 0` constraint
/// is feasible for a single known gain `g` using first command `p`.
#[must_use]
pub fn docking_single_world_feasible(
    gain: &Rat,
    u_max: &Rat,
    p: &Rat,
    require_v2_nonneg: bool,
) -> bool {
    let (u1, u2, u3) = docking_commands_for_gain(gain, p);
    if u1.abs() > *u_max || u2.abs() > *u_max || u3.abs() > *u_max {
        return false;
    }
    let traj = docking_simulate(gain, &u1, &u2, &u3);
    if traj.x3 != Rat::one() || !traj.v3.is_zero() {
        return false;
    }
    if require_v2_nonneg && traj.v2.is_neg() {
        return false;
    }
    true
}

/// Feasible interval `[p_min, p_max]` of first commands `p` that can dock all gains in
/// `gains` exactly to `(1, 0)` within command bound `|u_k| <= u_max` (and optional `v2 >= 0`).
///
/// Returns `None` if no first command satisfies every gain's actuator bounds.
#[must_use]
pub fn docking_first_command_interval(
    gains: &[Rat],
    u_max: &Rat,
    require_v2_nonneg: bool,
) -> Option<(Rat, Rat)> {
    if gains.is_empty() || u_max.is_neg() {
        return None;
    }
    let mut lo = -u_max;
    let mut hi = u_max.clone();
    let two = ri(2);

    for g in gains {
        if !g.is_pos() {
            return None;
        }
        let inv_g = &Rat::one() / g;
        // |u2| = |1/g - 2p| <= U  <=>  (1/g - U)/2 <= p <= (1/g + U)/2
        let u2_lo = &(&inv_g - u_max) / &two;
        let u2_hi = &(&inv_g + u_max) / &two;
        // |u3| = |p - 1/g| <= U   <=>  1/g - U <= p <= 1/g + U
        let u3_lo = &inv_g - u_max;
        let u3_hi = &inv_g + u_max;

        if u2_lo > lo {
            lo = u2_lo;
        }
        if u3_lo > lo {
            lo = u3_lo;
        }
        if u2_hi < hi {
            hi = u2_hi;
        }
        if u3_hi < hi {
            hi = u3_hi;
        }
        if require_v2_nonneg {
            // v2 = 1 - g*p >= 0  <=>  p <= 1/g
            if inv_g < hi {
                hi = inv_g;
            }
        }
    }

    if lo <= hi { Some((lo, hi)) } else { None }
}

/// Minimum worst-case terminal position error `max_{g in gains} |g*S - 1|` achievable when one
/// single open-loop command `(p, u2, -(p+u2))` must serve every gain in `gains` without
/// distinguishing them (`x_3(g) = g * S` with `S = 2p + u2`).
///
/// Achieved at `S* = 2 / (g_min + g_max)` giving `(g_max - g_min) / (g_max + g_min)`.
#[must_use]
pub fn docking_unseparated_min_pos_error(gains: &[Rat]) -> Option<Rat> {
    let g_min = gains.iter().min()?;
    let g_max = gains.iter().max()?;
    if !g_min.is_pos() {
        return None;
    }
    let num = g_max - g_min;
    let den = g_max + g_min;
    Some(&num / &den)
}

// =========================================================================
// Row 1: Feasible set of a mission query (SPEC-C-17)
// =========================================================================

/// Quantifier verdict for a mission query over a finite set of candidate policies and worlds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuantifierCheck {
    /// True iff `∃π ∀w, accepts(π, w)` (true mission feasibility).
    pub exists_policy_forall_worlds: bool,
    /// True iff `∀w ∃π, accepts(π, w)` (weaker per-world quantifier order; NOT valid as `∃π ∀w`).
    pub forall_worlds_exists_policy: bool,
}

/// Evaluate the quantifier order on the late-packet docking fixture (`W = {1, 2}`, command bound
/// `u_max`), comparing true `∃π ∀w` against per-world `∀w ∃π`.
///
/// With the packet late, the controller receives no informative reading before ticks 2 and 3, so
/// any causal policy is an open-loop triple `(u1, u2, u3)` shared across all worlds `w ∈ W`.
#[must_use]
pub fn mission_feasible_late_packet(u_max: &Rat) -> QuantifierCheck {
    let g1 = ri(1);
    let g2 = ri(2);
    // Single-world feasibility: for g = 1, p = 1/2 gives (1/2, 0, -1/2) needing U >= 1/2;
    // for g = 2, p = 1/4 gives (1/4, 0, -1/4) needing U >= 1/4.
    let w1_ok = docking_first_command_interval(std::slice::from_ref(&g1), u_max, false).is_some();
    let w2_ok = docking_first_command_interval(std::slice::from_ref(&g2), u_max, false).is_some();

    // Joint open-loop feasibility: x3(g) = g * (2*u1 + u2) must equal 1 for BOTH g = 1 and g = 2,
    // which requires 1 * S = 1 AND 2 * S = 1 simultaneously — impossible for any (u1, u2, u3).
    let joint_ok = false;

    QuantifierCheck {
        exists_policy_forall_worlds: joint_ok,
        forall_worlds_exists_policy: w1_ok && w2_ok,
    }
}

/// Evaluate exact `∃π ∀w` vs swapped `∀w ∃π` on an arbitrary finite `policies x worlds` matrix.
#[must_use]
pub fn quantifier_order_finite(accepts: &[Vec<bool>]) -> QuantifierCheck {
    let n_worlds = accepts.first().map_or(0, Vec::len);
    if n_worlds == 0 || accepts.is_empty() {
        return QuantifierCheck {
            exists_policy_forall_worlds: false,
            forall_worlds_exists_policy: false,
        };
    }
    let exists_forall = accepts
        .iter()
        .any(|row| row.len() == n_worlds && row.iter().all(|&ok| ok));
    let forall_exists = (0..n_worlds).all(|w| accepts.iter().any(|row| row.get(w) == Some(&true)));
    QuantifierCheck {
        exists_policy_forall_worlds: exists_forall,
        forall_worlds_exists_policy: forall_exists,
    }
}

// =========================================================================
// Row 2: Inner and outer sandwich (SPEC-C-17)
// =========================================================================

/// Required positive-x foot-pair force `W * (1 + e) / 2` for the four-foot shifted-stance
/// non-convexity fixture: feet at `(±1 - e, ±1)` m each capped at `1/2` N (pair cap `1` N)
/// carrying vertical load `W` at the origin.
#[must_use]
pub fn shifted_feet_positive_pair_force(e: &Rat, load_w: &Rat) -> Rat {
    let half = r(1, 2);
    &(load_w * &(&Rat::one() + e)) * &half
}

/// Exact feasibility of `(e, W)` in the shifted-feet non-convexity fixture (`|e| < 1`,
/// each pair capped at `1` N, forces non-negative).
#[must_use]
pub fn shifted_feet_feasible(e: &Rat, load_w: &Rat) -> bool {
    if load_w.is_neg() || e.abs() >= Rat::one() {
        return false;
    }
    let f_pos = shifted_feet_positive_pair_force(e, load_w);
    let f_neg = load_w - &f_pos;
    let cap = Rat::one();
    !f_pos.is_neg() && !f_neg.is_neg() && f_pos <= cap && f_neg <= cap
}

/// Exact rational midpoint `((e1 + e2)/2, (w1 + w2)/2)` of two designs.
#[must_use]
pub fn midpoint_2d(a: (&Rat, &Rat), b: (&Rat, &Rat)) -> (Rat, Rat) {
    let half = r(1, 2);
    (&(a.0 + b.0) * &half, &(a.1 + b.1) * &half)
}

// =========================================================================
// Row 3: Monotonicity and polarity (SPEC-C-18)
// =========================================================================

/// Specification of a docking query with optional weakened terminal tolerance `pos_tol`
/// and optional strengthened mid-flight velocity constraint `v2 >= 0`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockingQuery {
    pub u_max: Rat,
    pub eps: Rat,
    pub gains: Vec<Rat>,
    pub packet_on_time: bool,
    pub pos_tol: Rat,
    pub require_v2_nonneg: bool,
}

/// Polarity table prediction for applying an amendment to an existing certificate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PolarityPrediction {
    Survives,
    MustRecheck,
}

/// Outcome of one amendment move in the twelve-move polarity check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PolarityMoveResult {
    pub label: &'static str,
    pub base_included: bool,
    pub prediction: PolarityPrediction,
    pub evaluated_included: bool,
}

/// Exact feasibility oracle for a [`DockingQuery`].
///
/// For any finite set of positive gains `gains`, a robust causal policy exists iff EITHER:
/// 1. (Unseparated / late packet) a single open-loop command satisfies `|g*S - 1| <= pos_tol`
///    and actuator/velocity bounds across all `g ∈ gains`, OR
/// 2. (On-time packet) there exists a feasible first command `p` in the intersection of
///    per-gain feasible intervals whose reading intervals `[g*p - eps, g*p + eps]` separate
///    every pair of gains whose unseparated error exceeds `pos_tol`.
///
/// For the two-gain and three-gain fixtures (`gains` sorted ascending), separation of adjacent
/// gains `g_i < g_{i+1}` requires `2 * eps < (g_{i+1} - g_i) * p` (for `p > 0`), i.e.,
/// `p > 2 * eps / (g_{i+1} - g_i)`.
#[must_use]
pub fn docking_query_feasible(q: &DockingQuery) -> bool {
    if q.gains.is_empty() || q.u_max.is_neg() || q.eps.is_neg() || q.pos_tol.is_neg() {
        return false;
    }

    // Check whether a single unseparated command suffices for all gains within `pos_tol`.
    if let Some(min_err) = docking_unseparated_min_pos_error(&q.gains)
        && min_err <= q.pos_tol
    {
        // Verify command bounds for the optimal shared S* = 2 / (g_min + g_max) with p = S*/2, u2 = 0, u3 = -p.
        let g_min = q.gains.iter().min().expect("non-empty");
        let g_max = q.gains.iter().max().expect("non-empty");
        let s_star = &ri(2) / &(g_min + g_max);
        let p_mid = &s_star / &ri(2);
        if p_mid.abs() <= q.u_max && (!q.require_v2_nonneg || !(g_max * &p_mid).is_neg()) {
            return true;
        }
    }

    if !q.packet_on_time {
        return false;
    }

    // With the packet on time, separate every pair of distinct gains whose unseparated error
    // exceeds `pos_tol`. Sort gains ascending to inspect all adjacent pairs.
    let mut sorted = q.gains.clone();
    sorted.sort();
    sorted.dedup();

    // Compute exact feasible interval [p_lo, p_hi] for the first command p when each gain
    // has its own post-reading (u2, u3) hitting x3 within [1 - pos_tol, 1 + pos_tol].
    let Some((_p_lo, p_hi)) =
        docking_first_command_interval_with_tol(&sorted, &q.u_max, &q.pos_tol, q.require_v2_nonneg)
    else {
        return false;
    };

    // Strict separation between every adjacent pair (g_i, g_{i+1}) requires:
    //   g_i * p + eps < g_{i+1} * p - eps  <=>  (g_{i+1} - g_i) * p > 2 * eps
    // Since p_hi is the largest feasible positive probe, all pairs are strictly separated by
    // some feasible p iff the minimum gap satisfies (min_gap) * p_hi > 2 * eps (and p_hi > 0).
    let two_eps = &ri(2) * &q.eps;
    for pair in sorted.windows(2) {
        let gap = &pair[1] - &pair[0];
        let pair_err = &gap / &(&pair[1] + &pair[0]);
        if pair_err > q.pos_tol {
            // Must strictly separate this pair: gap * p_hi > 2 * eps (strict inequality!).
            if !p_hi.is_pos() || &gap * &p_hi <= two_eps {
                return false;
            }
        }
    }
    true
}

/// Feasible interval `[p_lo, p_hi]` of first commands `p` for which each gain `g` admits
/// some `(u2, u3)` with `|u_k| <= u_max`, `v_3 = 0`, `|g*(2p + u2) - 1| <= pos_tol`, and
/// optional `v_2 = g*(p + u2) >= 0`.
#[must_use]
pub fn docking_first_command_interval_with_tol(
    gains: &[Rat],
    u_max: &Rat,
    pos_tol: &Rat,
    require_v2_nonneg: bool,
) -> Option<(Rat, Rat)> {
    if gains.is_empty() || u_max.is_neg() || pos_tol.is_neg() {
        return None;
    }
    let mut lo = -u_max;
    let mut hi = u_max.clone();
    let two = ri(2);

    for g in gains {
        if !g.is_pos() {
            return None;
        }
        // Let x3 = g*(2p + u2) in [1 - tol, 1 + tol] => S = 2p + u2 in [(1 - tol)/g, (1 + tol)/g].
        // u2 = S - 2p in [-U, U]  <=>  S in [2p - U, 2p + U]
        // u3 = -(p + u2) = p - S in [-U, U]  <=>  S in [p - U, p + U]
        // v2 = g*(p + u2) = g*(S - p) >= 0  <=>  S >= p
        // Exists S in [S_lo, S_hi] meeting these iff:
        //   max(S_lo, 2p - U, p - U, [p]) <= min(S_hi, 2p + U, p + U)
        let s_lo = &(&Rat::one() - pos_tol) / g;
        let s_hi = &(&Rat::one() + pos_tol) / g;

        // 2p - U <= S_hi  =>  p <= (S_hi + U)/2
        let b1_hi = &(&s_hi + u_max) / &two;
        // S_lo <= 2p + U  =>  p >= (S_lo - U)/2
        let b1_lo = &(&s_lo - u_max) / &two;
        // p - U <= S_hi  =>  p <= S_hi + U
        let b2_hi = &s_hi + u_max;
        // S_lo <= p + U  =>  p >= S_lo - U
        let b2_lo = &s_lo - u_max;

        for cand in [b1_lo, b2_lo] {
            if cand > lo {
                lo = cand;
            }
        }
        for cand in [b1_hi, b2_hi] {
            if cand < hi {
                hi = cand;
            }
        }
        if require_v2_nonneg {
            // p <= S_hi
            if s_hi < hi {
                hi = s_hi;
            }
        }
    }

    if lo <= hi { Some((lo, hi)) } else { None }
}

/// Evaluate all twelve moves of the Appendix D.6 polarity table on the docking family:
/// six amendments applied to an inclusion certificate at `(U, eps) = (3/4, 1/4)` and to an
/// exclusion certificate at `(U, eps) = (3/4, 3/8)`.
#[must_use]
pub fn polarity_evaluate_twelve_moves() -> Vec<PolarityMoveResult> {
    let gains = vec![ri(1), ri(2)];
    let base_in = DockingQuery {
        u_max: r(3, 4),
        eps: r(1, 4),
        gains: gains.clone(),
        packet_on_time: true,
        pos_tol: Rat::zero(),
        require_v2_nonneg: false,
    };
    let base_ex = DockingQuery {
        u_max: r(3, 4),
        eps: r(3, 8),
        gains,
        packet_on_time: true,
        pos_tol: Rat::zero(),
        require_v2_nonneg: false,
    };

    let mut out = Vec::with_capacity(12);

    // Six moves applied to the inclusion certificate at (3/4, 1/4):
    let in_moves: [(&'static str, PolarityPrediction, DockingQuery); 6] = [
        (
            "in:W-shrinks(eps=1/8)",
            PolarityPrediction::Survives,
            DockingQuery {
                eps: r(1, 8),
                ..base_in.clone()
            },
        ),
        (
            "in:W-grows(eps=3/8)",
            PolarityPrediction::MustRecheck,
            DockingQuery {
                eps: r(3, 8),
                ..base_in.clone()
            },
        ),
        (
            "in:Pi-grows(U=1)",
            PolarityPrediction::Survives,
            DockingQuery {
                u_max: ri(1),
                ..base_in.clone()
            },
        ),
        (
            "in:Pi-shrinks(U=1/2)",
            PolarityPrediction::MustRecheck,
            DockingQuery {
                u_max: r(1, 2),
                ..base_in.clone()
            },
        ),
        (
            "in:A-weakens(tol=1/100)",
            PolarityPrediction::Survives,
            DockingQuery {
                pos_tol: r(1, 100),
                ..base_in.clone()
            },
        ),
        (
            "in:A-strengthens(v2>=0)",
            PolarityPrediction::MustRecheck,
            DockingQuery {
                require_v2_nonneg: true,
                ..base_in.clone()
            },
        ),
    ];

    for (label, pred, q) in in_moves {
        out.push(PolarityMoveResult {
            label,
            base_included: true,
            prediction: pred,
            evaluated_included: docking_query_feasible(&q),
        });
    }

    // Six moves applied to the exclusion certificate at (3/4, 3/8):
    let ex_moves: [(&'static str, PolarityPrediction, DockingQuery); 6] = [
        (
            "ex:W-shrinks(eps=1/8)",
            PolarityPrediction::MustRecheck,
            DockingQuery {
                eps: r(1, 8),
                ..base_ex.clone()
            },
        ),
        (
            "ex:W-grows(eps=1/2)",
            PolarityPrediction::Survives,
            DockingQuery {
                eps: r(1, 2),
                ..base_ex.clone()
            },
        ),
        (
            "ex:Pi-grows(U=1)",
            PolarityPrediction::MustRecheck,
            DockingQuery {
                u_max: ri(1),
                ..base_ex.clone()
            },
        ),
        (
            "ex:Pi-shrinks(U=1/2)",
            PolarityPrediction::Survives,
            DockingQuery {
                u_max: r(1, 2),
                ..base_ex.clone()
            },
        ),
        (
            "ex:A-weakens(tol=1/100)",
            PolarityPrediction::MustRecheck,
            DockingQuery {
                pos_tol: r(1, 100),
                ..base_ex.clone()
            },
        ),
        (
            "ex:A-strengthens(v2>=0)",
            PolarityPrediction::Survives,
            DockingQuery {
                require_v2_nonneg: true,
                ..base_ex.clone()
            },
        ),
    ];

    for (label, pred, q) in ex_moves {
        out.push(PolarityMoveResult {
            label,
            base_included: false,
            prediction: pred,
            evaluated_included: docking_query_feasible(&q),
        });
    }

    out
}

// =========================================================================
// Row 4: Design–world duality (SPEC-C-18, SPEC-C-28)
// =========================================================================

/// Compute `X↑ = { w ∈ W : ∀x ∈ X, R(x, w) }` on an `8 x 8` binary relation represented by
/// `rel[x]` = bitmask of worlds satisfied by closed loop `x`.
#[must_use]
pub fn galois_up(rel: &[u8; 8], x_mask: u8) -> u8 {
    let mut out = 0xFF_u8;
    for (i, &w_mask) in rel.iter().enumerate() {
        if ((x_mask >> i) & 1) != 0 {
            out &= w_mask;
        }
    }
    out
}

/// Compute `V↓ = { x ∈ X : ∀w ∈ V, R(x, w) }` on an `8 x 8` binary relation.
#[must_use]
pub fn galois_down(rel: &[u8; 8], v_mask: u8) -> u8 {
    let mut out = 0_u8;
    for (i, &w_mask) in rel.iter().enumerate() {
        if (w_mask & v_mask) == v_mask {
            out |= 1_u8 << i;
        }
    }
    out
}

/// Closure operator `C(X) = (X↑)↓` of the antitone Galois connection.
#[must_use]
pub fn galois_closure(rel: &[u8; 8], x_mask: u8) -> u8 {
    galois_down(rel, galois_up(rel, x_mask))
}

// =========================================================================
// Row 5: Docking boundary (SPEC-C-19)
// =========================================================================

/// Exact counts from the exhaustive 561-cell docking grid (`U = 1/2 + i/32`, `i = 0..=16`;
/// `eps = j/64`, `j = 0..=32`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockingGridSummary {
    pub total_cells: usize,
    pub admitted: usize,
    pub excluded: usize,
    pub boundary_excluded: usize,
    pub late_packet_admitted: usize,
}

/// Exhaustively evaluate the 561-cell rational docking grid (`U = 1/2 + i/32`, `i = 0..=16`;
/// `eps = j/64`, `j = 0..=32`) using the exact docking oracle.
///
/// When `admit_boundary_equality` is `false` (the true rule `eps < (U + 1/2)/4`), yields
/// `344` admitted, `217` excluded, `9` boundary cells excluded, `0` late-packet admitted.
#[must_use]
pub fn docking_boundary_grid(admit_boundary_equality: bool) -> DockingGridSummary {
    let gains = [ri(1), ri(2)];
    let mut total_cells = 0usize;
    let mut admitted = 0usize;
    let mut excluded = 0usize;
    let mut boundary_excluded = 0usize;
    let mut late_packet_admitted = 0usize;

    for i in 0..=16_i64 {
        let u_max = r(16 + i, 32); // 1/2 + i/32
        let (p_lo, p_hi) = docking_first_command_interval(&gains, &u_max, false)
            .expect("U in [1/2, 1] always has non-empty feasible first-command interval");
        debug_assert!(p_lo <= p_hi);
        let max_eps_boundary = &p_hi / &ri(2); // (U + 1/2)/4

        for j in 0..=32_i64 {
            let eps = r(j, 64);
            total_cells += 1;

            let on_boundary = eps == max_eps_boundary;
            let on_time_ok = if admit_boundary_equality {
                eps <= max_eps_boundary
            } else {
                docking_query_feasible(&DockingQuery {
                    u_max: u_max.clone(),
                    eps: eps.clone(),
                    gains: gains.to_vec(),
                    packet_on_time: true,
                    pos_tol: Rat::zero(),
                    require_v2_nonneg: false,
                })
            };

            if on_time_ok {
                admitted += 1;
            } else {
                excluded += 1;
                if on_boundary {
                    boundary_excluded += 1;
                }
            }

            let late_ok = docking_query_feasible(&DockingQuery {
                u_max: u_max.clone(),
                eps,
                gains: gains.to_vec(),
                packet_on_time: false,
                pos_tol: Rat::zero(),
                require_v2_nonneg: false,
            });
            if late_ok {
                late_packet_admitted += 1;
            }
        }
    }

    DockingGridSummary {
        total_cells,
        admitted,
        excluded,
        boundary_excluded,
        late_packet_admitted,
    }
}

// =========================================================================
// Row 6: Two-world success cap (SPEC-C-19)
// =========================================================================

/// Exact total variation distance `TV(P, Q) = (1/2) * sum_y |P(y) - Q(y)|`.
#[must_use]
pub fn total_variation_distance(p: &[Rat], q: &[Rat]) -> Rat {
    assert_eq!(p.len(), q.len(), "distributions must share outcome support");
    let mut sum = Rat::zero();
    for (pi, qi) in p.iter().zip(q.iter()) {
        sum = &sum + &(pi - qi).abs();
    }
    &sum * &r(1, 2)
}

/// Exact two-world success cap `(1 + TV(P, Q)) / 2` under equal priors.
#[must_use]
pub fn two_world_success_cap(p: &[Rat], q: &[Rat]) -> Rat {
    let tv = total_variation_distance(p, q);
    &(&Rat::one() + &tv) * &r(1, 2)
}

/// Exhaustively enumerate all `2^k` deterministic decision rules on a `k`-outcome reading
/// (up to `k <= 16`) and return `(best_success_probability, best_rule_mask)` under equal priors.
#[must_use]
pub fn best_decision_rule_exact(p: &[Rat], q: &[Rat]) -> (Rat, u32) {
    assert_eq!(p.len(), q.len(), "distributions must share outcome support");
    let k = p.len();
    assert!(k <= 16, "exhaustive enumeration limited to k <= 16");
    let half = r(1, 2);
    let mut best = Rat::zero();
    let mut best_mask = 0u32;

    for mask in 0..(1u32 << k) {
        let mut s = Rat::zero();
        for i in 0..k {
            if ((mask >> i) & 1) == 0 {
                // Rule chooses world P on outcome i
                s = &s + &p[i];
            } else {
                // Rule chooses world Q on outcome i
                s = &s + &q[i];
            }
        }
        let prob = &s * &half;
        if prob > best {
            best = prob;
            best_mask = mask;
        }
    }
    (best, best_mask)
}

// =========================================================================
// Row 7: Majority of repeated reads (SPEC-C-19)
// =========================================================================

/// Exact binomial coefficient `C(n, k)` in `u128`.
#[must_use]
pub fn binomial_u128(n: u32, k: u32) -> u128 {
    if k > n {
        return 0;
    }
    let k = k.min(n - k);
    let mut acc: u128 = 1;
    for i in 0..k {
        acc = acc * u128::from(n - i) / u128::from(i + 1);
    }
    acc
}

/// Exact rational probability that the majority of `n` independent reads (each correct with
/// probability `q`) is correct: `sum_{k > n/2} C(n, k) * q^k * (1 - q)^(n - k)`.
#[must_use]
pub fn majority_independent_reads(n: u32, q: &Rat) -> Rat {
    let one_minus_q = &Rat::one() - q;
    let start = n / 2 + 1;
    let mut acc = Rat::zero();
    for k in start..=n {
        let coeff = Rat::from_i128(binomial_u128(n, k) as i128, 1);
        let term = &(&coeff * &q.powu(k)) * &one_minus_q.powu(n - k);
        acc = &acc + &term;
    }
    acc
}

/// Exact probability that the majority of `n` reads sharing one single fault bit (correct with
/// probability `q`) is correct: always equals `q`, independent of `n`.
#[must_use]
pub fn majority_shared_fault_bit(_n: u32, q: &Rat) -> Rat {
    q.clone()
}

// =========================================================================
// Row 8: Observability Gramian (SPEC-C-20)
// =========================================================================

/// Exact `2 x 2` rational observability information matrix `W = sum_i h_i * h_i^T / r_i`
/// for 2D range anchors with unit variances `r_i = 1`, using the rational outer product
/// `h_i * h_i^T = ((p - a_i) (p - a_i)^T) / ||p - a_i||^2`.
///
/// Returns `None` if `point` coincides with any anchor.
#[must_use]
pub fn range_observability_gramian_2d(
    point: (&Rat, &Rat),
    anchors: &[(&Rat, &Rat)],
) -> Option<[[Rat; 2]; 2]> {
    let mut w = [[Rat::zero(), Rat::zero()], [Rat::zero(), Rat::zero()]];
    for &(ax, ay) in anchors {
        let dx = point.0 - ax;
        let dy = point.1 - ay;
        let dist_sq = &(&dx * &dx) + &(&dy * &dy);
        if dist_sq.is_zero() {
            return None;
        }
        w[0][0] = &w[0][0] + &(&(&dx * &dx) / &dist_sq);
        w[0][1] = &w[0][1] + &(&(&dx * &dy) / &dist_sq);
        w[1][0] = &w[1][0] + &(&(&dy * &dx) / &dist_sq);
        w[1][1] = &w[1][1] + &(&(&dy * &dy) / &dist_sq);
    }
    Some(w)
}

/// Exact squared range `||p - a||^2` in `ℚ`.
#[must_use]
pub fn range_squared_2d(point: (&Rat, &Rat), anchor: (&Rat, &Rat)) -> Rat {
    let dx = point.0 - anchor.0;
    let dy = point.1 - anchor.1;
    &(&dx * &dx) + &(&dy * &dy)
}

/// Check whether closed range reading intervals `[r_a - eps, r_a + eps]` and
/// `[r_b - eps, r_b + eps]` (with exact rational ranges `r_a, r_b`) separate strictly.
#[must_use]
pub fn range_intervals_separate(r_a: &Rat, r_b: &Rat, eps: &Rat) -> bool {
    let gap = (r_a - r_b).abs();
    &ri(2) * eps < gap
}

// =========================================================================
// Row 9: Region certificate (SPEC-C-32)
// =========================================================================

/// Exact closed rational interval `[lo, hi]` (`lo <= hi`) for outward-rounded enclosures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntervalRat {
    pub lo: Rat,
    pub hi: Rat,
}

impl IntervalRat {
    #[must_use]
    pub fn new(lo: Rat, hi: Rat) -> Self {
        assert!(lo <= hi, "IntervalRat requires lo <= hi");
        Self { lo, hi }
    }

    #[must_use]
    pub fn point(v: Rat) -> Self {
        Self {
            lo: v.clone(),
            hi: v,
        }
    }

    #[must_use]
    pub fn contains(&self, v: &Rat) -> bool {
        *v >= self.lo && *v <= self.hi
    }

    #[must_use]
    pub fn add(&self, other: &Self) -> Self {
        Self {
            lo: &self.lo + &other.lo,
            hi: &self.hi + &other.hi,
        }
    }

    #[must_use]
    pub fn sub(&self, other: &Self) -> Self {
        Self {
            lo: &self.lo - &other.hi,
            hi: &self.hi - &other.lo,
        }
    }

    #[must_use]
    pub fn mul(&self, other: &Self) -> Self {
        let products = [
            &self.lo * &other.lo,
            &self.lo * &other.hi,
            &self.hi * &other.lo,
            &self.hi * &other.hi,
        ];
        let lo = products.iter().min().expect("4 products").clone();
        let hi = products.iter().max().expect("4 products").clone();
        Self { lo, hi }
    }
}

/// Classification of a constraint enclosure `[c](B)` for `c(theta) <= 0`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegionVerdict {
    Feasible,
    Infeasible,
    Undecided,
}

/// Classify a constraint enclosure `[c](B)` for `c(theta) <= 0`:
/// - `Feasible` if `hi <= 0`,
/// - `Infeasible` if `lo > 0`,
/// - `Undecided` otherwise (bisect).
#[must_use]
pub fn classify_region_enclosure(enclosure: &IntervalRat) -> RegionVerdict {
    if !enclosure.hi.is_pos() {
        RegionVerdict::Feasible
    } else if enclosure.lo.is_pos() {
        RegionVerdict::Infeasible
    } else {
        RegionVerdict::Undecided
    }
}

/// Remaining uniform side fraction `2^(-k / n)` after `k` bisections in `n` dimensions.
#[must_use]
pub fn paving_side_fraction(bisections: u32, dims: u32) -> f64 {
    assert!(dims > 0, "dims must be positive");
    2.0_f64.powf(-(f64::from(bisections)) / f64::from(dims))
}

// =========================================================================
// Row 10: Farkas witness (SPEC-C-32)
// =========================================================================

/// Verdict of exact rational Farkas witness verification for `{ x >= 0, M x = r }`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FarkasVerdict {
    /// Strict witness verified: `M^T y >= 0` and `r^T y < 0`.
    InfeasibleCertified,
    /// Not a valid strict witness (`M^T y` has a negative entry or `r^T y >= 0`); verdict is `unknown`.
    Unknown,
}

/// Verify a Farkas infeasibility witness `y` for `{ x >= 0, M * x = r }` in exact rationals.
///
/// Only a strictly negative `r^T y < 0` with `M^T y >= 0` is accepted; a non-strict witness
/// (`r^T y == 0`) returns [`FarkasVerdict::Unknown`].
#[must_use]
pub fn verify_farkas_witness(m: &[Vec<Rat>], r_vec: &[Rat], y: &[Rat]) -> FarkasVerdict {
    if m.is_empty() || m.len() != r_vec.len() || m.len() != y.len() {
        return FarkasVerdict::Unknown;
    }
    let n_cols = m[0].len();
    if n_cols == 0 || m.iter().any(|row| row.len() != n_cols) {
        return FarkasVerdict::Unknown;
    }

    // Check M^T y >= 0 for every column j.
    for j in 0..n_cols {
        let mut acc = Rat::zero();
        for (i, row) in m.iter().enumerate() {
            acc = &acc + &(&row[j] * &y[i]);
        }
        if acc.is_neg() {
            return FarkasVerdict::Unknown;
        }
    }

    // Check r^T y < 0 strictly.
    let mut rty = Rat::zero();
    for (ri_val, yi) in r_vec.iter().zip(y.iter()) {
        rty = &rty + &(ri_val * yi);
    }
    if rty.is_neg() {
        FarkasVerdict::InfeasibleCertified
    } else {
        FarkasVerdict::Unknown
    }
}

/// Solve a small linear system `A x = b` (`k x k`) by exact rational Gaussian elimination.
/// Returns `None` if singular.
#[must_use]
pub fn solve_linear_exact(a: &[Vec<Rat>], b: &[Rat]) -> Option<Vec<Rat>> {
    let n = a.len();
    if n == 0 || b.len() != n || a.iter().any(|row| row.len() != n) {
        return None;
    }
    let mut aug: Vec<Vec<Rat>> = a
        .iter()
        .zip(b.iter())
        .map(|(row, rhs)| {
            let mut r_ext = row.clone();
            r_ext.push(rhs.clone());
            r_ext
        })
        .collect();

    for col in 0..n {
        let pivot = (col..n).find(|&row| !aug[row][col].is_zero())?;
        aug.swap(col, pivot);
        let pv = aug[col][col].clone();
        for cell in &mut aug[col][col..=n] {
            *cell = &*cell / &pv;
        }
        for row in 0..n {
            if row == col || aug[row][col].is_zero() {
                continue;
            }
            let factor = aug[row][col].clone();
            for j in col..=n {
                let delta = &factor * &aug[col][j];
                aug[row][j] = &aug[row][j] - &delta;
            }
        }
    }
    Some(aug.into_iter().map(|row| row[n].clone()).collect())
}

/// Enumerate all basic feasible solutions (vertices) of `{ x >= 0, M x = r }` by exact
/// rational subset-basis enumeration (for small `n_cols <= 12`).
#[must_use]
pub fn enumerate_basic_feasible_solutions(m: &[Vec<Rat>], r_vec: &[Rat]) -> Vec<Vec<Rat>> {
    let n_rows = m.len();
    if n_rows == 0 || r_vec.len() != n_rows {
        return Vec::new();
    }
    let n_cols = m[0].len();
    if n_cols < n_rows || n_cols > 12 || m.iter().any(|row| row.len() != n_cols) {
        return Vec::new();
    }

    let mut bases = Vec::new();
    let mut cur = Vec::with_capacity(n_rows);
    collect_combinations(0, n_cols, n_rows, &mut cur, &mut bases);

    let mut vertices = Vec::new();
    for basis in bases {
        let sub: Vec<Vec<Rat>> = m
            .iter()
            .map(|row| basis.iter().map(|&c| row[c].clone()).collect())
            .collect();
        if let Some(x_b) = solve_linear_exact(&sub, r_vec)
            && x_b.iter().all(|v| !v.is_neg())
        {
            let mut full = vec![Rat::zero(); n_cols];
            for (&c, val) in basis.iter().zip(x_b) {
                full[c] = val;
            }
            if !vertices.contains(&full) {
                vertices.push(full);
            }
        }
    }
    vertices
}

fn collect_combinations(
    start: usize,
    n: usize,
    k: usize,
    cur: &mut Vec<usize>,
    out: &mut Vec<Vec<usize>>,
) {
    if cur.len() == k {
        out.push(cur.clone());
        return;
    }
    let rem = k - cur.len();
    if start + rem > n {
        return;
    }
    for i in start..=(n - rem) {
        cur.push(i);
        collect_combinations(i + 1, n, k, cur, out);
        cur.pop();
    }
}

// =========================================================================
// Row 11: Stance family (SPEC-C-32)
// =========================================================================

/// Exact linear standard form `{ x >= 0, M x = r }` for the four-foot stance problem with
/// feet at `(±a, ±b)`, weight `W`, moment load `(mx, my)`, and per-foot capacity `cap`.
///
/// Variables: `x = (f1, f2, f3, f4, s1, s2, s3, s4) >= 0` with `f_i + s_i = cap`.
/// Foot order: `(1)=(+a,+b), (2)=(+a,-b), (3)=(-a,+b), (4)=(-a,-b)`.
#[must_use]
pub fn stance_standard_form(
    a: &Rat,
    b: &Rat,
    weight: &Rat,
    mx: &Rat,
    my: &Rat,
    cap: &Rat,
) -> (Vec<Vec<Rat>>, Vec<Rat>) {
    let z = Rat::zero();
    let one = Rat::one();
    let na = -a;
    let nb = -b;
    let m = vec![
        vec![
            one.clone(),
            one.clone(),
            one.clone(),
            one.clone(),
            z.clone(),
            z.clone(),
            z.clone(),
            z.clone(),
        ],
        vec![
            a.clone(),
            a.clone(),
            na.clone(),
            na.clone(),
            z.clone(),
            z.clone(),
            z.clone(),
            z.clone(),
        ],
        vec![
            b.clone(),
            nb.clone(),
            b.clone(),
            nb.clone(),
            z.clone(),
            z.clone(),
            z.clone(),
            z.clone(),
        ],
        vec![
            one.clone(),
            z.clone(),
            z.clone(),
            z.clone(),
            one.clone(),
            z.clone(),
            z.clone(),
            z.clone(),
        ],
        vec![
            z.clone(),
            one.clone(),
            z.clone(),
            z.clone(),
            z.clone(),
            one.clone(),
            z.clone(),
            z.clone(),
        ],
        vec![
            z.clone(),
            z.clone(),
            one.clone(),
            z.clone(),
            z.clone(),
            z.clone(),
            one.clone(),
            z.clone(),
        ],
        vec![
            z.clone(),
            z.clone(),
            z.clone(),
            one.clone(),
            z.clone(),
            z.clone(),
            z.clone(),
            one,
        ],
    ];
    let rhs = vec![
        weight.clone(),
        mx.clone(),
        my.clone(),
        cap.clone(),
        cap.clone(),
        cap.clone(),
        cap.clone(),
    ];
    (m, rhs)
}

/// Solve the four-foot stance family by exact rational vertex enumeration (`0 <= f_i <= cap`),
/// returning all basic feasible foot-force allocations `[f1, f2, f3, f4]`.
#[must_use]
pub fn stance_solve_vertices(
    a: &Rat,
    b: &Rat,
    weight: &Rat,
    mx: &Rat,
    my: &Rat,
    cap: &Rat,
) -> Vec<[Rat; 4]> {
    let (m, rhs) = stance_standard_form(a, b, weight, mx, my, cap);
    enumerate_basic_feasible_solutions(&m, &rhs)
        .into_iter()
        .map(|v| [v[0].clone(), v[1].clone(), v[2].clone(), v[3].clone()])
        .collect()
}

/// Construct the exact Farkas dual witness `y` for the four-foot stance problem in standard
/// form when the foot-1 lower bound `mx/(2a) + my/(2b)` exceeds `cap`.
///
/// The multiplier vector `y = [0, -1/(2a), -1/(2b), 1, 0, 0, 0]` satisfies:
/// - `(M^T y) = [0, 0, 0, 1, 1, 0, 0, 0] >= 0` (non-negative on all 8 variables),
/// - `r^T y = cap - (mx/(2a) + my/(2b))` (strictly negative iff `mx/(2a) + my/(2b) > cap`).
#[must_use]
pub fn stance_farkas_dual_witness(a: &Rat, b: &Rat) -> Vec<Rat> {
    let two = ri(2);
    vec![
        Rat::zero(),
        -&(&Rat::one() / &(&two * a)),
        -&(&Rat::one() / &(&two * b)),
        Rat::one(),
        Rat::zero(),
        Rat::zero(),
        Rat::zero(),
    ]
}

/// Minimum required force on foot 1 `(mx/(2a) + my/(2b))` for the four-foot stance corner
/// `(mx >= 0, my >= 0)`.
#[must_use]
pub fn stance_foot1_min_force(a: &Rat, b: &Rat, mx: &Rat, my: &Rat) -> Rat {
    let two = ri(2);
    &(mx / &(&two * a)) + &(my / &(&two * b))
}

/// Minimum feasible half-width `b_min` for the four-foot stance corner `(mx, my)` with
/// foot x-coordinate `a` and per-foot capacity `cap`:
/// `mx/(2a) + my/(2b) <= cap  <=>  b >= my / (2 * (cap - mx/(2a)))`.
#[must_use]
pub fn stance_minimum_half_width(a: &Rat, mx: &Rat, my: &Rat, cap: &Rat) -> Option<Rat> {
    let two = ri(2);
    let rem = cap - &(mx / &(&two * a));
    if !rem.is_pos() {
        return None;
    }
    Some(my / &(&two * &rem))
}

/// Passive equal-spring suspension foot forces `[f1, f2, f3, f4]` for a rigid body on four
/// equal-stiffness springs at `(±a, ±b)` supporting `(weight, mx, my)`:
/// `f_i = W/4 + (mx / (4a^2)) * x_i + (my / (4b^2)) * y_i`.
#[must_use]
pub fn stance_passive_equal_springs(
    a: &Rat,
    b: &Rat,
    weight: &Rat,
    mx: &Rat,
    my: &Rat,
) -> [Rat; 4] {
    let four = ri(4);
    let base = weight / &four;
    let dx = mx / &(&four * a);
    let dy = my / &(&four * b);
    [
        &(&base + &dx) + &dy,
        &(&base + &dx) - &dy,
        &(&base - &dx) + &dy,
        &(&base - &dx) - &dy,
    ]
}

/// Naive support-polygon + total-capacity check (negative control: ignores individual foot caps).
#[must_use]
pub fn stance_support_polygon_only(
    a: &Rat,
    b: &Rat,
    weight: &Rat,
    mx: &Rat,
    my: &Rat,
    cap: &Rat,
) -> bool {
    if !weight.is_pos() {
        return false;
    }
    let com_x = (mx / weight).abs();
    let com_y = (my / weight).abs();
    com_x <= *a && com_y <= *b && *weight <= &ri(4) * cap
}

// =========================================================================
// Row 12: Dominance by unreachability (SPEC-C-40)
// =========================================================================

/// Outcome report of exact joint product-system analysis over `z ∈ [0, 1]` where design `A`
/// succeeds iff `z >= thresh_a` and design `B` succeeds iff `z >= thresh_b`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DominanceReport {
    pub reachable_pairs: Vec<(bool, bool)>,
    pub b_dominates_a: bool,
    /// Exact rational measure of `{ z ∈ [0, 1] : !A(z) && B(z) }`.
    pub b_gain_measure: Rat,
}

/// Compute exact reachable joint outcome pairs `(A(z), B(z))` on shared input `z ∈ [0, 1]`,
/// dominance verdict (`(true, false)` unreachable), and exact gain measure of `B` over `A`.
#[must_use]
pub fn dominance_threshold_product(thresh_a: &Rat, thresh_b: &Rat) -> DominanceReport {
    let zero = Rat::zero();
    let one = Rat::one();
    let mut knots = vec![zero.clone(), one.clone()];
    for t in [thresh_a, thresh_b] {
        if *t > zero && *t < one && !knots.contains(t) {
            knots.push(t.clone());
        }
    }
    knots.sort();

    let mut pairs: Vec<(bool, bool)> = Vec::new();
    let mut gain = Rat::zero();
    let half = r(1, 2);

    // Inspect each open subinterval (knots[k], knots[k+1]) via its exact midpoint, plus endpoints.
    for seg in knots.windows(2) {
        let mid = &(&seg[0] + &seg[1]) * &half;
        let a_ok = mid >= *thresh_a;
        let b_ok = mid >= *thresh_b;
        let pair = (a_ok, b_ok);
        if !pairs.contains(&pair) {
            pairs.push(pair);
        }
        if !a_ok && b_ok {
            gain = &gain + &(&seg[1] - &seg[0]);
        }
    }
    // Check closed endpoints (in case a threshold hits 0 or 1 exactly).
    for pt in &knots {
        let pair = (pt >= thresh_a, pt >= thresh_b);
        if !pairs.contains(&pair) {
            pairs.push(pair);
        }
    }
    pairs.sort();

    let b_dominates_a = !pairs.contains(&(true, false));
    DominanceReport {
        reachable_pairs: pairs,
        b_dominates_a,
        b_gain_measure: gain,
    }
}

/// Naive separate-enclosure Cartesian product of outcomes (negative control: drops shared input
/// coupling and spuriously admits `(true, false)` even when `B` dominates `A`).
#[must_use]
pub fn dominance_separate_enclosures(thresh_a: &Rat, thresh_b: &Rat) -> Vec<(bool, bool)> {
    let zero = Rat::zero();
    let one = Rat::one();
    let a_vals: Vec<bool> = [false, true]
        .into_iter()
        .filter(|&v| {
            if v {
                *thresh_a <= one
            } else {
                *thresh_a > zero
            }
        })
        .collect();
    let b_vals: Vec<bool> = [false, true]
        .into_iter()
        .filter(|&v| {
            if v {
                *thresh_b <= one
            } else {
                *thresh_b > zero
            }
        })
        .collect();
    let mut out = Vec::new();
    for &a in &a_vals {
        for &b in &b_vals {
            out.push((a, b));
        }
    }
    out
}

// =========================================================================
// Row 13: Smale's α-test (SPEC-C-34)
// =========================================================================

/// Exact rational evaluation of Smale's α-test for a quadratic polynomial
/// `f(x) = a*x^2 + b*x + c` at `z`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlphaTestResult {
    pub beta: Rat,
    pub gamma: Rat,
    pub alpha: Rat,
    /// True iff `13 - 4*alpha > 0` and `(13 - 4*alpha)^2 > 153` (exact test for
    /// `alpha < (13 - 3*sqrt(17))/4`).
    pub certified_quadratic: bool,
    /// True iff `alpha < 3/100` (robust real-root threshold for real `z`).
    pub certified_robust_real: bool,
}

/// Evaluate Smale's α-test in exact rationals for `f(x) = a*x^2 + b*x + c` at real `z`.
///
/// Returns `None` if `f'(z) == 0` (singular derivative; cannot certify).
#[must_use]
pub fn smale_alpha_quadratic(a: &Rat, b: &Rat, c: &Rat, z: &Rat) -> Option<AlphaTestResult> {
    let fz = &(&(a * &(z * z)) + &(b * z)) + c;
    let fpz = &(&(&ri(2) * a) * z) + b;
    if fpz.is_zero() {
        return None;
    }
    let beta = (&fz / &fpz).abs();
    // For quadratic f, f''(z)/2! = a and all higher derivatives vanish, so gamma = |a / f'(z)|.
    let gamma = (a / &fpz).abs();
    let alpha = &beta * &gamma;

    let lhs = &ri(13) - &(&ri(4) * &alpha);
    let certified_quadratic = lhs.is_pos() && (&lhs * &lhs) > ri(153);
    let certified_robust_real = alpha < r(3, 100);

    Some(AlphaTestResult {
        beta,
        gamma,
        alpha,
        certified_quadratic,
        certified_robust_real,
    })
}

// =========================================================================
// Row 14: Three-pose dyad (SPEC-C-34)
// =========================================================================

/// Exact solution of a three-pose dyad fixed pivot `O` and squared link radius `R^2`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DyadPivot {
    pub center: (Rat, Rat),
    pub radius_sq: Rat,
}

/// Solve the three-pose dyad circumcentre `2*(P_i - P_1) · O = ||P_i||^2 - ||P_1||^2` (`i = 2, 3`)
/// in exact rationals.
///
/// Returns `Err(det)` with `det == 0` when the three positions are collinear (degenerate).
pub fn three_pose_circumcentre(
    p1: (&Rat, &Rat),
    p2: (&Rat, &Rat),
    p3: (&Rat, &Rat),
) -> Result<DyadPivot, Rat> {
    let two = ri(2);
    let a11 = &two * &(p2.0 - p1.0);
    let a12 = &two * &(p2.1 - p1.1);
    let a21 = &two * &(p3.0 - p1.0);
    let a22 = &two * &(p3.1 - p1.1);

    let det = &(&a11 * &a22) - &(&a12 * &a21);
    if det.is_zero() {
        return Err(det);
    }

    let n1 = &(p1.0 * p1.0) + &(p1.1 * p1.1);
    let n2 = &(p2.0 * p2.0) + &(p2.1 * p2.1);
    let n3 = &(p3.0 * p3.0) + &(p3.1 * p3.1);
    let b1 = &n2 - &n1;
    let b2 = &n3 - &n1;

    let ox = &(&(&b1 * &a22) - &(&a12 * &b2)) / &det;
    let oy = &(&(&a11 * &b2) - &(&b1 * &a21)) / &det;

    let dx = &ox - p1.0;
    let dy = &oy - p1.1;
    let radius_sq = &(&dx * &dx) + &(&dy * &dy);

    Ok(DyadPivot {
        center: (ox, oy),
        radius_sq,
    })
}

// =========================================================================
// Row 15: Minimal failing ideal (SPEC-C-28)
// =========================================================================

/// Check whether bitmask `subset` is a valid order ideal under prerequisite masks `prereqs`
/// (for every edit `e` in `subset`, every prerequisite bit in `prereqs[e]` is also in `subset`).
#[must_use]
pub fn is_order_ideal(subset: u32, prereqs: &[u32]) -> bool {
    for (e, &req) in prereqs.iter().enumerate() {
        if ((subset >> e) & 1) != 0 && (subset & req) != req {
            return false;
        }
    }
    true
}

/// Find a 1-minimal failing order ideal starting from an initial failing order ideal `start`
/// (`n <= 32` edits, prerequisite masks `prereqs`, failure predicate `fails`).
///
/// Removes one edit at a time in deterministic ascending index order whenever the reduced set
/// remains a valid order ideal and still fails, terminating when no single edit can be removed.
/// Returns `None` if `start` is not a valid failing order ideal.
pub fn find_minimal_failing_ideal<F>(start: u32, prereqs: &[u32], mut fails: F) -> Option<u32>
where
    F: FnMut(u32) -> bool,
{
    if !is_order_ideal(start, prereqs) || !fails(start) {
        return None;
    }
    let n = prereqs.len();
    let mut cur = start;
    loop {
        let mut reduced = false;
        for e in 0..n {
            let bit = 1u32 << e;
            if (cur & bit) == 0 {
                continue;
            }
            let cand = cur & !bit;
            if is_order_ideal(cand, prereqs) && fails(cand) {
                cur = cand;
                reduced = true;
                break;
            }
        }
        if !reduced {
            return Some(cur);
        }
    }
}

/// Verify that `ideal` is 1-minimal failing: it is a valid failing order ideal, and removing
/// any single edit either leaves the order-ideal family or stops failing.
pub fn is_one_minimal_failing_ideal<F>(ideal: u32, prereqs: &[u32], mut fails: F) -> bool
where
    F: FnMut(u32) -> bool,
{
    if !is_order_ideal(ideal, prereqs) || !fails(ideal) {
        return false;
    }
    for e in 0..prereqs.len() {
        let bit = 1u32 << e;
        if (ideal & bit) == 0 {
            continue;
        }
        let cand = ideal & !bit;
        if is_order_ideal(cand, prereqs) && fails(cand) {
            return false;
        }
    }
    true
}
