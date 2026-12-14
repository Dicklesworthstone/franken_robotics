#![deny(unsafe_code)]

//! Analytic Hertz spherical indentation oracle, taxel footprint integrator,
//! centre-sampling negative control, and funding rule table for tactile arrays
//! (`N20a-18`, `WP-74`, `BD-418`, §20.5, §20.7, `KILL-TAXEL`, `KA-523`).
//!
//! Computes exact double-precision taxel integrals using analytic `y`-antiderivatives
//! and adaptive 16-point Gauss-Legendre quadrature in `u = a * sin(theta)` between
//! exact boundary-intersection breakpoints (`< 1e-12` relative error, matching `KA-523`).
//!
//! Determinism class D0; zero `unsafe`; zero `.unwrap()`/`.expect()`/`panic!`;
//! library functions print nothing (rule L-7).

use std::f64::consts::PI;

use crate::pilots::schema::PilotStatus;

/// Exact withdrawal reason required by §20.7 / `N20a-18` when no registered task names tactile sensing.
pub const TACTILE_NOT_DUE_REASON: &str = "not due: no registered task";

/// Maximum admissible added contact-and-sensing stage cost fraction under `KILL-TAXEL` (25%).
pub const TACTILE_COST_LIMIT: f64 = 0.25;

/// `KA-523` double-precision relative tolerance for resultant load equality (`1e-12`).
pub const KA_523_F64_REL_TOL: f64 = 1.0e-12;

/// `KA-523` single-precision relative tolerance (`1e-4`), which centre-sampling also fails.
pub const KA_523_F32_REL_TOL: f64 = 1.0e-4;

/// Kill gate owned by `N38a-37` and decided by `N38ap3-01`.
pub const TACTILE_KILL_GATE: &str = "KILL-TAXEL";

/// Fallback model shipped when tactile arrays are not due or their falsifier holds.
pub const TACTILE_FALLBACK_MODEL: &str = "the mask-only model";

/// 16-point Gauss-Legendre positive half-nodes on `[0, 1]`.
const GL16_HALF_NODES: [f64; 8] = [
    0.095_012_509_837_637_44,
    0.281_603_550_779_258_91,
    0.458_016_777_657_227_39,
    0.617_876_244_402_643_75,
    0.755_404_408_355_003_03,
    0.865_631_202_387_831_74,
    0.944_575_023_073_232_58,
    0.989_400_934_991_649_93,
];

/// 16-point Gauss-Legendre positive half-weights on `[0, 1]`.
const GL16_HALF_WEIGHTS: [f64; 8] = [
    0.189_450_610_455_068_50,
    0.182_603_415_044_923_59,
    0.169_156_519_395_002_54,
    0.149_595_988_816_576_73,
    0.124_628_971_255_533_87,
    0.095_158_511_682_492_78,
    0.062_253_523_938_647_89,
    0.027_152_459_411_754_09,
];

/// Hertz spherical contact parameters (`N20a-18` default: `P = 10 N`, `a = 4 mm`, `p_sat = 200 kPa`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HertzFixture {
    /// Total normal load `P` [N].
    pub load_n: f64,
    /// Contact disc radius `a` [m].
    pub radius_m: f64,
    /// Per-taxel saturation pressure `p_sat` [Pa].
    pub p_sat_pa: f64,
}

impl Default for HertzFixture {
    fn default() -> Self {
        Self {
            load_n: 10.0,
            radius_m: 0.004,
            p_sat_pa: 200_000.0,
        }
    }
}

/// Sphere centre placement relative to the square taxel grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaxelPlacement {
    /// Sphere centred on a taxel centre `(0, 0)`.
    Centre,
    /// Sphere centred on a taxel edge midpoint `(d/2, 0)`.
    Edge,
    /// Sphere centred on a taxel corner `(d/2, d/2)`.
    Corner,
}

impl TaxelPlacement {
    /// All three placements checked by `N20a-18`.
    pub const ALL: [Self; 3] = [Self::Centre, Self::Edge, Self::Corner];

    /// `(cx, cy)` offset [m] for pitch `d` [m].
    #[must_use]
    pub fn offset_m(self, pitch_m: f64) -> (f64, f64) {
        match self {
            Self::Centre => (0.0, 0.0),
            Self::Edge => (0.5 * pitch_m, 0.0),
            Self::Corner => (0.5 * pitch_m, 0.5 * pitch_m),
        }
    }
}

/// Taxel reading integration mode (supports the `N20a-18` centre-sampling negative control).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaxelSamplingMode {
    /// Honest double-precision integral of pressure over each taxel footprint.
    IntegratedFootprint,
    /// Planted negative control (`point sampling`): samples pressure only at each taxel centre.
    CentreSampleMutant,
}

/// Summary of evaluating a square taxel grid on a [`HertzFixture`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TaxelGridReport {
    /// Sum of normal taxel readings [N].
    pub normal_sum_n: f64,
    /// Relative error `|normal_sum_n - load_n| / load_n`.
    pub rel_err_vs_p: f64,
    /// Euclidean centre-of-pressure error [m].
    pub cop_err_m: f64,
    /// Sum of tangential shear readings [N].
    pub shear_sum_n: f64,
}

/// Peak Hertz contact pressure `p_0 = 3 P / (2 pi a^2)` [Pa].
#[must_use]
pub fn hertz_peak_pressure_pa(fixture: &HertzFixture) -> f64 {
    if fixture.radius_m <= 0.0 {
        return 0.0;
    }
    3.0 * fixture.load_n / (2.0 * PI * fixture.radius_m * fixture.radius_m)
}

/// Hertz contact pressure `p(rho) = p_0 * sqrt(1 - (rho / a)^2)` [Pa] for `rho <= a`, else `0`.
#[must_use]
pub fn hertz_pressure_pa(fixture: &HertzFixture, rho_m: f64) -> f64 {
    if !rho_m.is_finite() || rho_m < 0.0 || rho_m >= fixture.radius_m || fixture.radius_m <= 0.0 {
        return 0.0;
    }
    let t = rho_m / fixture.radius_m;
    hertz_peak_pressure_pa(fixture) * (1.0 - t * t).max(0.0).sqrt()
}

/// Saturation radius `rho_s = a * sqrt(1 - (p_sat / p_0)^2)` [m].
#[must_use]
pub fn saturation_radius_m(fixture: &HertzFixture) -> f64 {
    let p0 = hertz_peak_pressure_pa(fixture);
    if p0 <= 0.0 || fixture.p_sat_pa >= p0 {
        return 0.0;
    }
    let r = fixture.p_sat_pa / p0;
    fixture.radius_m * (1.0 - r * r).max(0.0).sqrt()
}

/// Closed-form clipped normal load `Delta P` [N] above `p_sat`:
/// `Delta P = (2 pi a^2 p_0 / 3) * [1 - (1 - rho_s^2 / a^2)^(3/2)] - pi * rho_s^2 * p_sat`.
#[must_use]
pub fn clipped_load_closed_form_n(fixture: &HertzFixture) -> f64 {
    let p0 = hertz_peak_pressure_pa(fixture);
    if p0 <= 0.0 || fixture.p_sat_pa >= p0 {
        return 0.0;
    }
    let rho_s = saturation_radius_m(fixture);
    let rem = (1.0 - (rho_s * rho_s) / (fixture.radius_m * fixture.radius_m)).max(0.0);
    (2.0 * PI * fixture.radius_m * fixture.radius_m * p0 / 3.0) * (1.0 - rem * rem.sqrt())
        - PI * rho_s * rho_s * fixture.p_sat_pa
}

fn int_sqrt_r2_minus_v2(v: f64, r: f64) -> f64 {
    if r <= 0.0 {
        return 0.0;
    }
    let vc = v.clamp(-r, r);
    let rad = (r * r - vc * vc).max(0.0).sqrt();
    0.5 * (vc * rad + r * r * (vc / r).clamp(-1.0, 1.0).asin())
}

fn inner_slice_force_per_m(
    u: f64,
    v0: f64,
    v1: f64,
    a: f64,
    p0: f64,
    p_sat_pa: Option<f64>,
    rho_s: f64,
) -> f64 {
    let r2 = a * a - u * u;
    if r2 <= 0.0 {
        return 0.0;
    }
    let r = r2.sqrt();
    let va = v0.max(-r);
    let vb = v1.min(r);
    if vb <= va {
        return 0.0;
    }
    let full = (p0 / a) * (int_sqrt_r2_minus_v2(vb, r) - int_sqrt_r2_minus_v2(va, r));
    let Some(p_sat) = p_sat_pa else {
        return full;
    };
    if rho_s <= 0.0 {
        return full;
    }
    let rs2 = rho_s * rho_s - u * u;
    if rs2 <= 0.0 {
        return full;
    }
    let rs = rs2.sqrt();
    let sa = va.max(-rs);
    let sb = vb.min(rs);
    if sb <= sa {
        return full;
    }
    let hertz_on_sat = (p0 / a) * (int_sqrt_r2_minus_v2(sb, r) - int_sqrt_r2_minus_v2(sa, r));
    let cap_on_sat = p_sat * (sb - sa);
    full - (hertz_on_sat - cap_on_sat)
}

#[allow(clippy::too_many_arguments)]
fn gl16_theta(
    ta: f64,
    tb: f64,
    v0: f64,
    v1: f64,
    a: f64,
    p0: f64,
    p_sat_pa: Option<f64>,
    rho_s: f64,
) -> f64 {
    let mid = 0.5 * (ta + tb);
    let half = 0.5 * (tb - ta);
    let mut sub = 0.0;
    for (&node, &weight) in GL16_HALF_NODES.iter().zip(GL16_HALF_WEIGHTS.iter()) {
        for sign in [-1.0_f64, 1.0_f64] {
            let th = mid + sign * half * node;
            let u = a * th.sin();
            let du_dth = a * th.cos();
            sub += weight * inner_slice_force_per_m(u, v0, v1, a, p0, p_sat_pa, rho_s) * du_dth;
        }
    }
    half * sub
}

#[allow(clippy::too_many_arguments)]
fn adaptive_theta(
    ta: f64,
    tb: f64,
    whole: f64,
    tol: f64,
    depth: usize,
    v0: f64,
    v1: f64,
    a: f64,
    p0: f64,
    p_sat_pa: Option<f64>,
    rho_s: f64,
) -> f64 {
    let tm = 0.5 * (ta + tb);
    let left = gl16_theta(ta, tm, v0, v1, a, p0, p_sat_pa, rho_s);
    let right = gl16_theta(tm, tb, v0, v1, a, p0, p_sat_pa, rho_s);
    let comb = left + right;
    if depth == 0 || (comb - whole).abs() <= tol {
        return comb;
    }
    adaptive_theta(
        ta,
        tm,
        left,
        0.5 * tol,
        depth - 1,
        v0,
        v1,
        a,
        p0,
        p_sat_pa,
        rho_s,
    ) + adaptive_theta(
        tm,
        tb,
        right,
        0.5 * tol,
        depth - 1,
        v0,
        v1,
        a,
        p0,
        p_sat_pa,
        rho_s,
    )
}

/// Integrate Hertz pressure (optionally capped at `p_sat_pa`) over rectangle `[x0, x1] x [y0, y1]`.
#[allow(clippy::too_many_arguments)]
#[must_use]
pub fn integrate_hertz_over_rect(
    fixture: &HertzFixture,
    x0: f64,
    x1: f64,
    y0: f64,
    y1: f64,
    cx: f64,
    cy: f64,
    apply_saturation: bool,
) -> f64 {
    let a = fixture.radius_m;
    let u0 = (x0 - cx).max(-a);
    let u1 = (x1 - cx).min(a);
    let v0 = y0 - cy;
    let v1 = y1 - cy;
    if u1 <= u0 || v1 <= v0 || a <= 0.0 {
        return 0.0;
    }
    let p0 = hertz_peak_pressure_pa(fixture);
    let p_sat_opt = apply_saturation.then_some(fixture.p_sat_pa);
    let rho_s = if apply_saturation {
        saturation_radius_m(fixture)
    } else {
        0.0
    };

    let mut u_breaks = Vec::with_capacity(14);
    u_breaks.push(u0);
    u_breaks.push(u1);
    for rad in [a, rho_s] {
        if rad <= 0.0 {
            continue;
        }
        for val in [-rad, rad] {
            if val > u0 && val < u1 {
                u_breaks.push(val);
            }
        }
        for v_edge in [v0, v1] {
            let d2 = rad * rad - v_edge * v_edge;
            if d2 > 0.0 {
                let u_hit = d2.sqrt();
                for cand in [-u_hit, u_hit] {
                    if cand > u0 && cand < u1 {
                        u_breaks.push(cand);
                    }
                }
            }
        }
    }
    u_breaks.sort_by(f64::total_cmp);

    let tol = 1.0e-15 * fixture.load_n.abs().max(1.0);
    let mut total = 0.0;
    for pair in u_breaks.windows(2) {
        let ta = (pair[0] / a).clamp(-1.0, 1.0).asin();
        let tb = (pair[1] / a).clamp(-1.0, 1.0).asin();
        if tb - ta <= 1.0e-15 {
            continue;
        }
        let whole = gl16_theta(ta, tb, v0, v1, a, p0, p_sat_opt, rho_s);
        total += adaptive_theta(ta, tb, whole, tol, 18, v0, v1, a, p0, p_sat_opt, rho_s);
    }
    total
}

/// Numeric 1-D radial integration of `2 pi r * p(r)` over `[0, a]` (oracle cross-check).
#[must_use]
pub fn numeric_disc_total_load_n(fixture: &HertzFixture) -> f64 {
    integrate_hertz_over_rect(
        fixture,
        -fixture.radius_m,
        fixture.radius_m,
        -fixture.radius_m,
        fixture.radius_m,
        0.0,
        0.0,
        false,
    )
}

/// Numeric integration of the clipped excess `p(r) - p_sat` over `r <= rho_s` (oracle cross-check).
#[must_use]
pub fn numeric_clipped_load_n(fixture: &HertzFixture) -> f64 {
    let full = numeric_disc_total_load_n(fixture);
    let capped = integrate_hertz_over_rect(
        fixture,
        -fixture.radius_m,
        fixture.radius_m,
        -fixture.radius_m,
        fixture.radius_m,
        0.0,
        0.0,
        true,
    );
    full - capped
}

/// Evaluate a square taxel grid of pitch `pitch_m` [m] covering the contact disc.
#[must_use]
pub fn evaluate_taxel_grid(
    fixture: &HertzFixture,
    pitch_m: f64,
    placement: TaxelPlacement,
    apply_saturation: bool,
    shear_q_n: f64,
    mode: TaxelSamplingMode,
) -> TaxelGridReport {
    if !pitch_m.is_finite()
        || pitch_m <= 0.0
        || !fixture.radius_m.is_finite()
        || fixture.radius_m <= 0.0
    {
        return TaxelGridReport {
            normal_sum_n: 0.0,
            rel_err_vs_p: if fixture.load_n > 0.0 { 1.0 } else { 0.0 },
            cop_err_m: 0.0,
            shear_sum_n: 0.0,
        };
    }
    let (cx, cy) = placement.offset_m(pitch_m);
    let half_idx = ((fixture.radius_m + cx.abs().max(cy.abs())) / pitch_m).ceil() as isize + 2;
    let area = pitch_m * pitch_m;
    let mut sum_n = 0.0;
    let mut sum_q = 0.0;
    let mut sum_mx = 0.0;
    let mut sum_my = 0.0;

    for ix in -half_idx..=half_idx {
        let tx = (ix as f64) * pitch_m;
        let x0 = tx - 0.5 * pitch_m;
        let x1 = tx + 0.5 * pitch_m;
        for iy in -half_idx..=half_idx {
            let ty = (iy as f64) * pitch_m;
            let y0 = ty - 0.5 * pitch_m;
            let y1 = ty + 0.5 * pitch_m;
            let f_i = match mode {
                TaxelSamplingMode::IntegratedFootprint => {
                    integrate_hertz_over_rect(fixture, x0, x1, y0, y1, cx, cy, apply_saturation)
                }
                TaxelSamplingMode::CentreSampleMutant => {
                    let rho = (tx - cx).hypot(ty - cy);
                    let mut p = hertz_pressure_pa(fixture, rho);
                    if apply_saturation {
                        p = p.min(fixture.p_sat_pa);
                    }
                    p * area
                }
            };
            sum_n += f_i;
            sum_mx += f_i * tx;
            sum_my += f_i * ty;
            if shear_q_n != 0.0 && fixture.load_n > 0.0 {
                sum_q += f_i * (shear_q_n / fixture.load_n);
            }
        }
    }

    let cop_x = if sum_n > 0.0 { sum_mx / sum_n } else { 0.0 };
    let cop_y = if sum_n > 0.0 { sum_my / sum_n } else { 0.0 };
    let cop_err_m = (cop_x - cx).hypot(cop_y - cy);
    let rel_err_vs_p = if fixture.load_n > 0.0 {
        (sum_n - fixture.load_n).abs() / fixture.load_n
    } else {
        0.0
    };

    TaxelGridReport {
        normal_sum_n: sum_n,
        rel_err_vs_p,
        cop_err_m,
        shear_sum_n: sum_q,
    }
}

/// Funding decision for tactile arrays (`N20a-18` steps 3–5, `KILL-TAXEL`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TactileArrayVerdict {
    /// No registered task names tactile sensing -> `withdrawn` with [`TACTILE_NOT_DUE_REASON`].
    Withdrawn { reason: &'static str },
    /// Task registered, taxel decision accuracy beats six-axis resultant within 25% cost -> fund (`falsifier-rejected`).
    Fund,
    /// Task registered, but falsifier holds (no accuracy gain or cost > 25%) -> mask-only fallback (`falsifier-holds`).
    Fallback { reason: &'static str },
}

impl TactileArrayVerdict {
    /// Corresponding `PilotStatus` in `pilots.toml`.
    #[must_use]
    pub const fn pilot_status(&self) -> PilotStatus {
        match self {
            Self::Withdrawn { .. } => PilotStatus::Withdrawn,
            Self::Fund => PilotStatus::FalsifierRejected,
            Self::Fallback { .. } => PilotStatus::FalsifierHolds,
        }
    }
}

/// Inputs to the `N20a-18` tactile-array funding & falsifier rule.
#[derive(Debug, Clone, PartialEq)]
pub struct TactileDecisionInput {
    /// Registered task ID naming tactile sensing (`None` -> not due).
    pub registering_task: Option<String>,
    /// Decision accuracy achieved with taxel readings at candidate pitch.
    pub taxel_decision_accuracy: f64,
    /// Decision accuracy achieved with six-axis resultant alone on the same offset sweep.
    pub resultant_decision_accuracy: f64,
    /// Estimated added cost fraction of the contact-and-sensing stage (`<= 0.25` required).
    pub added_cost_fraction: f64,
}

/// Evaluate the frozen §20.5 / `N20a-18` funding & falsifier rule.
#[must_use]
pub fn decide_tactile_arrays(input: &TactileDecisionInput) -> TactileArrayVerdict {
    if input
        .registering_task
        .as_deref()
        .is_none_or(|t| t.trim().is_empty())
    {
        return TactileArrayVerdict::Withdrawn {
            reason: TACTILE_NOT_DUE_REASON,
        };
    }
    if !input.added_cost_fraction.is_finite() || input.added_cost_fraction > TACTILE_COST_LIMIT {
        return TactileArrayVerdict::Fallback {
            reason: "estimated added cost exceeds 25% of contact-and-sensing stage",
        };
    }
    if !input.taxel_decision_accuracy.is_finite()
        || !input.resultant_decision_accuracy.is_finite()
        || input.taxel_decision_accuracy <= input.resultant_decision_accuracy
    {
        return TactileArrayVerdict::Fallback {
            reason: "taxel readings give no better decision accuracy than six-axis resultant",
        };
    }
    TactileArrayVerdict::Fund
}
