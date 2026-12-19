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
        if !self.fn_n.is_finite()
            || !self.ft1.is_finite()
            || !self.ft2.is_finite()
            || !mu.is_finite()
            || mu < 0.0
            || !tol.is_finite()
            || tol < 0.0
        {
            return false;
        }
        let t_norm = self.tangent_norm();
        if !t_norm.is_finite() {
            let scale = self.ft1.abs().max(self.ft2.abs());
            let scaled_t = (self.ft1 / scale).hypot(self.ft2 / scale);
            let scaled_fn = self.fn_n.max(0.0) / scale;
            let scaled_tol = tol / scale;
            return self.fn_n >= -tol && scaled_t <= mu * scaled_fn + scaled_tol;
        }
        self.fn_n >= -tol && t_norm <= mu * self.fn_n.max(0.0) + tol
    }
}

/// Exact Euclidean projection of `(fn_n, ft1, ft2)` onto the circular 3D Lorentz friction cone
/// `K_mu = { (z, t) : z >= 0, ||t||_2 <= mu * z }`.
///
/// Unlike a 4-facet friction pyramid, this projection is strictly rotationally isotropic
/// across all tangential directions, and uses positive-homogeneity scaling plus `hypot(1, mu)`
/// to remain overflow-free across the entire finite `f64` domain.
#[must_use]
pub fn project_lorentz_cone(raw: LorentzImpulse, mu: f64) -> LorentzImpulse {
    if !mu.is_finite() || !raw.fn_n.is_finite() || !raw.ft1.is_finite() || !raw.ft2.is_finite() {
        return LorentzImpulse::new(0.0, 0.0, 0.0);
    }
    let mu_pos = mu.max(0.0);
    if mu_pos == 0.0 {
        return LorentzImpulse::new(raw.fn_n.max(0.0), 0.0, 0.0);
    }
    let scale_in = raw.fn_n.abs().max(raw.ft1.abs()).max(raw.ft2.abs());
    if scale_in == 0.0 {
        return LorentzImpulse::new(0.0, 0.0, 0.0);
    }

    let fn_s = raw.fn_n / scale_in;
    let ft1_s = raw.ft1 / scale_in;
    let ft2_s = raw.ft2 / scale_in;
    let t_s = ft1_s.hypot(ft2_s);

    // Unit generator along cone boundary: (cos_a, sin_a) = (1, mu) / hypot(1, mu)
    let h = 1.0_f64.hypot(mu_pos);
    let cos_a = 1.0 / h;
    let sin_a = mu_pos / h;

    // Region 1: already inside K_mu (t_s <= mu * fn_s  <=>  t_s * cos_a <= sin_a * fn_s)
    if fn_s >= 0.0 && t_s * cos_a <= sin_a * fn_s {
        return raw;
    }
    // Region 2: inside polar cone -K_mu^* (projects to apex 0)
    if sin_a * t_s <= -cos_a * fn_s {
        return LorentzImpulse::new(0.0, 0.0, 0.0);
    }
    // Region 3: orthogonal projection onto cone boundary ||t||_2 = mu * z
    let proj_len = (fn_s * cos_a + t_s * sin_a).max(0.0);
    let z = (proj_len * cos_a) * scale_in;
    let (ft1_out, ft2_out) = if t_s > 0.0 {
        let t_proj_s = proj_len * sin_a;
        (
            ((ft1_s / t_s) * t_proj_s) * scale_in,
            ((ft2_s / t_s) * t_proj_s) * scale_in,
        )
    } else {
        (0.0, 0.0)
    };
    if !z.is_finite() || !ft1_out.is_finite() || !ft2_out.is_finite() {
        return LorentzImpulse::new(0.0, 0.0, 0.0);
    }
    LorentzImpulse::new(z, ft1_out, ft2_out)
}
