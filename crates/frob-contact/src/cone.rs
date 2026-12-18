//! Exact 3D isotropic Lorentz-cone Coulomb friction projection (`RCB-07B`).

/// Local contact impulse `(normal, tangent_1, tangent_2)` in `N*s`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LorentzImpulse {
    pub fn_n: f64,
    pub ft1: f64,
    pub ft2: f64,
}

impl LorentzImpulse {
    #[must_use]
    pub const fn new(fn_n: f64, ft1: f64, ft2: f64) -> Self {
        Self { fn_n, ft1, ft2 }
    }

    /// Tangential Euclidean norm `sqrt(ft1^2 + ft2^2)`.
    #[must_use]
    pub fn tangent_norm(self) -> f64 {
        self.ft1.hypot(self.ft2)
    }

    /// True when impulse lies inside the circular Lorentz cone `fn_n >= 0` and `||ft||_2 <= mu * fn_n + tol`.
    #[must_use]
    pub fn in_lorentz_cone(self, mu: f64, tol: f64) -> bool {
        self.fn_n >= -tol && self.tangent_norm() <= mu * self.fn_n.max(0.0) + tol
    }
}

/// Exact Euclidean projection of `(fn_n, ft1, ft2)` onto the circular 3D Lorentz friction cone
/// `K_mu = { (z, t) : z >= 0, ||t||_2 <= mu * z }`.
///
/// Unlike a 4-facet friction pyramid, this projection is strictly rotationally isotropic
/// across all tangential directions.
#[must_use]
pub fn project_lorentz_cone(raw: LorentzImpulse, mu: f64) -> LorentzImpulse {
    let mu_pos = mu.max(0.0);
    let t_norm = raw.tangent_norm();
    if mu_pos == 0.0 {
        return LorentzImpulse::new(raw.fn_n.max(0.0), 0.0, 0.0);
    }
    // Region 1: already inside K_mu
    if raw.fn_n >= 0.0 && t_norm <= mu_pos * raw.fn_n {
        return raw;
    }
    // Region 2: inside polar cone -K_mu^* (projects to apex 0)
    if mu_pos * t_norm <= -raw.fn_n {
        return LorentzImpulse::new(0.0, 0.0, 0.0);
    }
    // Region 3: project orthogonally onto cone boundary ||t||_2 = mu * z
    let alpha = (raw.fn_n + mu_pos * t_norm) / (1.0 + mu_pos * mu_pos);
    let z = alpha.max(0.0);
    let scale = if t_norm > 0.0 {
        (mu_pos * z) / t_norm
    } else {
        0.0
    };
    LorentzImpulse::new(z, raw.ft1 * scale, raw.ft2 * scale)
}
