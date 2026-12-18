//! Coupled simultaneous multi-contact plastic impact LCP solver (`N22a-34`).

use frob_core::auth::NoAuthorization;

/// Outcome of resolving a 2-contact planar rigid-bar plastic impact.
#[derive(Debug, Clone, PartialEq)]
pub struct ImpactResolution {
    pub post_contact_velocities: [f64; 2],
    pub normal_impulses: [f64; 2],
    pub energy_ratio: f64,
    pub no_auth: NoAuthorization,
}

/// Solve a simultaneous 2-contact plastic impact for a symmetric rigid bar with dimensionless
/// inertia ratio `beta = I / (m * l^2)` (for a uniform bar, `beta = 1/3`) striking a rigid
/// plane with pre-impact endpoint normal velocities `v_pre = [v_left, v_right]` (downward `< 0`).
///
/// The coupled Delassus matrix is:
/// `G = (1/m) * [[1 + 1/beta, 1 - 1/beta], [1 - 1/beta, 1 + 1/beta]]`.
/// Solves the exact 2x2 LCP `G * p + v_pre >= 0, p >= 0, p^T (G * p + v_pre) = 0`.
/// For symmetric landing `v_pre = [-v, -v]` at `beta = 1/3`, yields exact rest
/// `v_post = [0, 0]` and `energy_ratio = 0.0` (eliminating `N22a-34` sequential rocking).
pub fn simultaneous_solve(
    mass: f64,
    beta: f64,
    v_pre: [f64; 2],
) -> Result<ImpactResolution, &'static str> {
    if !mass.is_finite()
        || mass <= 0.0
        || !beta.is_finite()
        || beta <= 0.0
        || !v_pre[0].is_finite()
        || !v_pre[1].is_finite()
    {
        return Err("invalid non-finite or non-positive impact parameters");
    }

    let g_diag = (1.0 + 1.0 / beta) / mass;
    let g_off = (1.0 - 1.0 / beta) / mass;

    // Candidate active sets for 2-contact LCP: {}, {0}, {1}, {0, 1}.
    let det = g_diag * g_diag - g_off * g_off;
    let mut best: Option<([f64; 2], [f64; 2])> = None;

    let candidates: [[f64; 2]; 4] = [
        [0.0, 0.0],
        [(-v_pre[0] / g_diag).max(0.0), 0.0],
        [0.0, (-v_pre[1] / g_diag).max(0.0)],
        if det.abs() > 1.0e-15 {
            let p0 = (-g_diag * v_pre[0] + g_off * v_pre[1]) / det;
            let p1 = (g_off * v_pre[0] - g_diag * v_pre[1]) / det;
            [p0, p1]
        } else {
            [-1.0, -1.0]
        },
    ];

    for p in candidates {
        if !p[0].is_finite() || !p[1].is_finite() || p[0] < -1.0e-12 || p[1] < -1.0e-12 {
            continue;
        }
        let p_clamped = [p[0].max(0.0), p[1].max(0.0)];
        let v_post = [
            v_pre[0] + g_diag * p_clamped[0] + g_off * p_clamped[1],
            v_pre[1] + g_off * p_clamped[0] + g_diag * p_clamped[1],
        ];
        if !v_post[0].is_finite() || !v_post[1].is_finite() {
            continue;
        }
        let feasible = v_post[0] >= -1.0e-11 && v_post[1] >= -1.0e-11;
        let comp = (p_clamped[0] * v_post[0]).abs() <= 1.0e-10
            && (p_clamped[1] * v_post[1]).abs() <= 1.0e-10;
        if feasible && comp {
            best = Some((p_clamped, v_post));
            break;
        }
    }

    let (normal_impulses, raw_v_post) =
        best.ok_or("coupled 2-contact LCP failed to find feasible complementarity solution")?;
    let post_contact_velocities = [
        if raw_v_post[0].abs() < 1.0e-12 {
            0.0
        } else {
            raw_v_post[0]
        },
        if raw_v_post[1].abs() < 1.0e-12 {
            0.0
        } else {
            raw_v_post[1]
        },
    ];

    // Kinetic energy in contact-endpoint basis: T = 0.5 * v^T G^{-1} v.
    let ke = |v: [f64; 2]| -> f64 {
        let vc = 0.5 * (v[0] + v[1]);
        let w_l = 0.5 * (v[1] - v[0]);
        0.5 * mass * (vc * vc + beta * w_l * w_l)
    };
    let ke_pre = ke(v_pre);
    let ke_post = ke(post_contact_velocities);
    let energy_ratio = if ke_pre > 0.0 { ke_post / ke_pre } else { 0.0 };

    Ok(ImpactResolution {
        post_contact_velocities,
        normal_impulses,
        energy_ratio,
        no_auth: NoAuthorization::VALUE,
    })
}
