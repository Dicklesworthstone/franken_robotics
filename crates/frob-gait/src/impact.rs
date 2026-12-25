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

    // Exact 4-cone partition of the 2x2 symmetric SPD LCP:
    //   G = (1/m) * [[1 + 1/beta, 1 - 1/beta], [1 - 1/beta, 1 + 1/beta]]
    //   r = g_off / g_diag = (beta - 1) / (beta + 1) in (-1, 1)
    // Evaluating c0 = v0 - r * v1 and c1 = v1 - r * v0 in cancellation-free form for both
    // beta < 1 and beta >= 1 avoids g_diag * p0 + g_off * p1 cancellation at small beta
    // and avoids any tolerance floor on small approach speeds.
    let [v0, v1] = v_pre;
    let (c0, c1) = if beta >= 1.0 {
        let two_over = 2.0 / (beta + 1.0);
        ((v0 - v1) + two_over * v1, (v1 - v0) + two_over * v0)
    } else {
        let two_beta_over = (2.0 * beta) / (1.0 + beta);
        (
            (v0 + v1) - two_beta_over * v1,
            (v0 + v1) - two_beta_over * v0,
        )
    };
    if !c0.is_finite() || !c1.is_finite() {
        return Err("coupled 2-contact LCP overflowed finite f64 range");
    }

    let (normal_impulses, post_contact_velocities) = if v0 >= 0.0 && v1 >= 0.0 {
        ([0.0, 0.0], [v0, v1])
    } else if v0 < 0.0 && c1 >= 0.0 {
        let p0 = -v0 * mass * (beta / (1.0 + beta));
        ([p0, 0.0], [0.0, c1])
    } else if v1 < 0.0 && c0 >= 0.0 {
        let p1 = -v1 * mass * (beta / (1.0 + beta));
        ([0.0, p1], [c0, 0.0])
    } else {
        let scale = -0.25 * mass * (1.0 + beta);
        ([scale * c0, scale * c1], [0.0, 0.0])
    };
    if !normal_impulses[0].is_finite()
        || !normal_impulses[1].is_finite()
        || normal_impulses[0] < 0.0
        || normal_impulses[1] < 0.0
        || !post_contact_velocities[0].is_finite()
        || !post_contact_velocities[1].is_finite()
    {
        return Err("coupled 2-contact LCP failed to find feasible complementarity solution");
    }

    // Kinetic energy in contact-endpoint basis: T = 0.5 * v^T G^{-1} v.
    let ke = |v: [f64; 2]| -> f64 {
        let vc = 0.5 * (v[0] + v[1]);
        let w_l = 0.5 * (v[1] - v[0]);
        0.5 * mass * (vc * vc + beta * w_l * w_l)
    };
    let ke_pre = ke(v_pre);
    let ke_post = ke(post_contact_velocities);
    if !ke_pre.is_finite() || !ke_post.is_finite() {
        return Err("kinetic energy overflow in impact resolution");
    }
    let energy_ratio = if ke_pre > 0.0 { ke_post / ke_pre } else { 0.0 };

    Ok(ImpactResolution {
        post_contact_velocities,
        normal_impulses,
        energy_ratio,
        no_auth: NoAuthorization::VALUE,
    })
}
