//! Semismooth-Newton / Alart-Curnier 3D Lorentz-cone Coulomb SOCP contact solver (`RCB-07B`).

use std::fmt;

use crate::cone::{LorentzImpulse, project_lorentz_cone};

/// Single-contact or diagonal-block 3D Lorentz-cone contact problem:
/// `v_post = v_free + W * lambda`, subject to Signorini-Coulomb complementarity on `K_mu`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContactProblem {
    /// Unconstrained pre-contact local velocity `[v_n, v_t1, v_t2]` (`m/s`).
    pub v_free: [f64; 3],
    /// Symmetric positive-definite `3x3` Delassus inverse-inertia compliance matrix `W`.
    pub delassus: [[f64; 3]; 3],
    /// Coulomb friction coefficient `mu >= 0`.
    pub mu: f64,
    /// Newton restitution coefficient `e in [0, 1]`.
    pub restitution: f64,
}

/// Converged contact impulse, post-contact velocity, and complementarity residual.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContactSolution {
    pub impulse: LorentzImpulse,
    pub v_post: [f64; 3],
    pub residual: f64,
    pub iterations: usize,
    pub friction_dissipation_j: f64,
    pub impact_dissipation_j: f64,
}

/// Deterministic contact solver validation errors.
#[derive(Debug, Clone, PartialEq)]
pub enum ContactSolverError {
    InvalidFriction(f64),
    InvalidRestitution(f64),
    NonPositiveDelassusDiagonal { axis: usize, value: f64 },
    NonFiniteInput { field: &'static str },
}

impl fmt::Display for ContactSolverError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidFriction(mu) => write!(f, "friction mu must be finite >= 0 (got {mu})"),
            Self::InvalidRestitution(e) => {
                write!(f, "restitution e must be in [0, 1] (got {e})")
            }
            Self::NonPositiveDelassusDiagonal { axis, value } => {
                write!(
                    f,
                    "Delassus diagonal W[{axis},{axis}] must be > 0 (got {value})"
                )
            }
            Self::NonFiniteInput { field } => {
                write!(f, "non-finite or invalid contact solver input `{field}`")
            }
        }
    }
}

impl std::error::Error for ContactSolverError {}

fn mat3_vec(m: &[[f64; 3]; 3], x: [f64; 3]) -> [f64; 3] {
    [
        m[0][0] * x[0] + m[0][1] * x[1] + m[0][2] * x[2],
        m[1][0] * x[0] + m[1][1] * x[1] + m[1][2] * x[2],
        m[2][0] * x[0] + m[2][1] * x[1] + m[2][2] * x[2],
    ]
}

/// Solve the 3D circular Lorentz-cone Coulomb contact problem via damped Alart-Curnier
/// fixed-point / semismooth-Newton iterations on the exact second-order cone.
pub fn solve_lorentz_socp(
    prob: ContactProblem,
    max_iters: usize,
    tol: f64,
) -> Result<ContactSolution, ContactSolverError> {
    if !prob.mu.is_finite() || prob.mu < 0.0 {
        return Err(ContactSolverError::InvalidFriction(prob.mu));
    }
    if !prob.restitution.is_finite() || !(0.0..=1.0).contains(&prob.restitution) {
        return Err(ContactSolverError::InvalidRestitution(prob.restitution));
    }
    if !tol.is_finite() || tol < 0.0 {
        return Err(ContactSolverError::NonFiniteInput { field: "tol" });
    }
    if prob.v_free.iter().any(|v| !v.is_finite()) {
        return Err(ContactSolverError::NonFiniteInput { field: "v_free" });
    }
    for (axis, row) in prob.delassus.iter().enumerate() {
        if row.iter().any(|v| !v.is_finite()) {
            return Err(ContactSolverError::NonFiniteInput { field: "delassus" });
        }
        let d = row[axis];
        if d <= 0.0 {
            return Err(ContactSolverError::NonPositiveDelassusDiagonal { axis, value: d });
        }
    }

    // Diagonal-congruence symmetry & Sylvester SPD validation (C = D^{-1/2} W D^{-1/2})
    // prevents non-physical asymmetric or indefinite Delassus matrices from silently producing
    // invalid impulses while remaining invariant to extreme scale and anisotropy.
    let s = [
        prob.delassus[0][0].sqrt(),
        prob.delassus[1][1].sqrt(),
        prob.delassus[2][2].sqrt(),
    ];
    if s.iter().any(|&v| !v.is_finite() || v <= 0.0) {
        return Err(ContactSolverError::NonFiniteInput { field: "delassus" });
    }
    let c01 = (prob.delassus[0][1] / s[0]) / s[1];
    let c10 = (prob.delassus[1][0] / s[1]) / s[0];
    let c02 = (prob.delassus[0][2] / s[0]) / s[2];
    let c20 = (prob.delassus[2][0] / s[2]) / s[0];
    let c12 = (prob.delassus[1][2] / s[1]) / s[2];
    let c21 = (prob.delassus[2][1] / s[2]) / s[1];
    if !((c01 - c10).abs() <= 1e-9 && (c02 - c20).abs() <= 1e-9 && (c12 - c21).abs() <= 1e-9) {
        return Err(ContactSolverError::NonFiniteInput {
            field: "delassus_asymmetric",
        });
    }
    let a = 0.5 * (c01 + c10);
    let b = 0.5 * (c02 + c20);
    let c = 0.5 * (c12 + c21);
    let minor2 = 1.0 - a * a;
    let det3 = 1.0 - a * a - b * b - c * c + 2.0 * a * b * c;
    if !minor2.is_finite() || minor2 <= 0.0 || !det3.is_finite() || det3 <= 0.0 {
        return Err(ContactSolverError::NonFiniteInput {
            field: "delassus_not_spd",
        });
    }

    // Effective free normal velocity including Newton restitution bounce target e * min(v_n, 0)
    let v_target = [
        prob.v_free[0] + prob.restitution * prob.v_free[0].min(0.0),
        prob.v_free[1],
        prob.v_free[2],
    ];
    if !v_target[0].is_finite() {
        return Err(ContactSolverError::NonFiniteInput { field: "v_target" });
    }

    // Separating contact: no normal penetration impulse needed
    if v_target[0] >= 0.0 {
        return Ok(ContactSolution {
            impulse: LorentzImpulse::new(0.0, 0.0, 0.0),
            v_post: prob.v_free,
            residual: 0.0,
            iterations: 0,
            friction_dissipation_j: 0.0,
            impact_dissipation_j: 0.0,
        });
    }

    // Diagonal-preconditioned Alart-Curnier step sizes R = omega * D'^{-1}, with
    // D' = diag(W_nn, W_t, W_t) and W_t = max(W[1][1], W[2][2]) (one tangential step keeps the
    // disk projection isotropic). C = D'^{-1/2} W D'^{-1/2} is SPD with a diagonal no larger than
    // 1, so every |C_ij| <= 1 and its Gershgorin bound g (largest absolute row sum) is below 3.
    // omega = min(1, 1.5 / g) keeps 0 < R^{1/2} W R^{1/2} = omega C <= 1.5 I for every SPD W,
    // the same guarantee as a fixed omega = 0.5, while not paying the worst case's slow
    // contraction on a weakly coupled W: a fixed 0.5 left the quadruped plant of `frob-learn`
    // 2.5e-9 short of 1e-11 after 64 iterations (RC2-07).
    let w_t = prob.delassus[1][1].max(prob.delassus[2][2]);
    let s_t = w_t.sqrt();
    let c_nt1 = a.abs() * (s[1] / s_t);
    let c_nt2 = b.abs() * (s[2] / s_t);
    let c_tt = c.abs() * (s[1] / s_t) * (s[2] / s_t);
    let gershgorin = (1.0 + c_nt1 + c_nt2)
        .max((s[1] / s_t).powi(2) + c_nt1 + c_tt)
        .max((s[2] / s_t).powi(2) + c_nt2 + c_tt);
    let omega = if gershgorin.is_finite() && gershgorin > 0.0 {
        (1.5 / gershgorin).min(1.0)
    } else {
        0.5
    };
    let r_n = omega / prob.delassus[0][0];
    let r_t = omega / w_t;
    let fn_init_raw = -v_target[0] / prob.delassus[0][0];
    if !r_n.is_finite() || !r_t.is_finite() || r_n <= 0.0 || r_t <= 0.0 || !fn_init_raw.is_finite()
    {
        return Err(ContactSolverError::NonFiniteInput {
            field: "solution_overflow",
        });
    }
    let fn_init = fn_init_raw.max(0.0);

    let mut lam = LorentzImpulse::new(fn_init, 0.0, 0.0);
    let mut residual = f64::INFINITY;
    let mut iters = 0;

    for k in 0..max_iters.max(1) {
        iters = k + 1;
        let w_lam = mat3_vec(&prob.delassus, [lam.fn_n, lam.ft1, lam.ft2]);
        let v_eff = [
            v_target[0] + w_lam[0],
            v_target[1] + w_lam[1],
            v_target[2] + w_lam[2],
        ];
        if !v_eff[0].is_finite() || !v_eff[1].is_finite() || !v_eff[2].is_finite() {
            return Err(ContactSolverError::NonFiniteInput {
                field: "solution_overflow",
            });
        }
        // Normal projection: fn >= 0, v_n >= 0, fn * v_n == 0
        let fn_raw = lam.fn_n - r_n * v_eff[0];
        // Tangential projection onto circular disk ||ft||_2 <= mu * fn_next
        let ft1_raw = lam.ft1 - r_t * v_eff[1];
        let ft2_raw = lam.ft2 - r_t * v_eff[2];
        if !fn_raw.is_finite() || !ft1_raw.is_finite() || !ft2_raw.is_finite() {
            return Err(ContactSolverError::NonFiniteInput {
                field: "solution_overflow",
            });
        }
        let fn_next = fn_raw.max(0.0);
        let ft_norm = ft1_raw.hypot(ft2_raw);
        let limit = prob.mu * fn_next;
        let (ft1_next, ft2_next) = if limit.is_finite() && ft_norm > limit && ft_norm > 0.0 {
            if ft_norm.is_finite() {
                let s = limit / ft_norm;
                (ft1_raw * s, ft2_raw * s)
            } else {
                let scale = ft1_raw.abs().max(ft2_raw.abs());
                let scaled_norm = (ft1_raw / scale).hypot(ft2_raw / scale);
                (
                    (ft1_raw / scale / scaled_norm) * limit,
                    (ft2_raw / scale / scaled_norm) * limit,
                )
            }
        } else {
            (ft1_raw, ft2_raw)
        };
        let next = project_lorentz_cone(LorentzImpulse::new(fn_next, ft1_next, ft2_next), prob.mu);

        let raw_step = (next.fn_n - lam.fn_n)
            .hypot(next.ft1 - lam.ft1)
            .hypot(next.ft2 - lam.ft2);
        let vel_step = ((next.fn_n - lam.fn_n) / r_n)
            .hypot((next.ft1 - lam.ft1) / r_t)
            .hypot((next.ft2 - lam.ft2) / r_t);
        residual = raw_step.max(vel_step);
        lam = next;
        if residual <= tol {
            break;
        }
    }

    let w_lam = mat3_vec(&prob.delassus, [lam.fn_n, lam.ft1, lam.ft2]);
    let v_post = [
        prob.v_free[0] + w_lam[0],
        prob.v_free[1] + w_lam[1],
        prob.v_free[2] + w_lam[2],
    ];
    // Energy dissipated by contact impulse: -(v_free + v_post)/2 . lambda (split normal vs tangential)
    let raw_impact_diss = -0.5 * (prob.v_free[0] + v_post[0]) * lam.fn_n;
    let raw_friction_diss =
        -0.5 * ((prob.v_free[1] + v_post[1]) * lam.ft1 + (prob.v_free[2] + v_post[2]) * lam.ft2);
    if !lam.fn_n.is_finite()
        || !lam.ft1.is_finite()
        || !lam.ft2.is_finite()
        || v_post.iter().any(|v| !v.is_finite())
        || !residual.is_finite()
        || !raw_impact_diss.is_finite()
        || !raw_friction_diss.is_finite()
    {
        return Err(ContactSolverError::NonFiniteInput {
            field: "solution_overflow",
        });
    }
    let total_diss = (raw_impact_diss + raw_friction_diss).max(0.0);
    let (impact_dissipation_j, friction_dissipation_j) =
        if raw_impact_diss >= 0.0 && raw_friction_diss >= 0.0 {
            (raw_impact_diss, raw_friction_diss)
        } else if raw_friction_diss < 0.0 {
            (total_diss, 0.0)
        } else {
            (0.0, total_diss)
        };

    Ok(ContactSolution {
        impulse: lam,
        v_post,
        residual,
        iterations: iters,
        friction_dissipation_j,
        impact_dissipation_j,
    })
}
