#![forbid(unsafe_code)]

//! `SO(2)` and `so(2)` planar rotation group (`BD-012`, `RCB-05A`).
//!
//! Represented as a unit complex number `(cos, sin)` paired with an exact signed
//! integer turn counter `turns: i64` (`total_angle = 2*pi*turns + atan2(sin, cos)`),
//! plus explicit half-angle-tangent chart `t = tan(theta / 2) = sin / (1 + cos)`.
//!
//! Determinism class D0 (uses `fs_math::det` exclusively); zero `unsafe`; never
//! silently renormalizes off-circle inputs (returns `LieError::Host(GaError::NotUnit)`).

use core::f64::consts::{PI, TAU};

use frob_core::qty::Power;
use fs_ga::{GaError, Vec3};
use fs_math::det;

use crate::UNIT_TOLERANCE;
use crate::charts::{
    ChartCut, INVERSE_DIFFERENTIAL_CUT_MARGIN_RAD, LOG_CUT_MARGIN_RAD, RotationChart,
};
use crate::steps::cayley_admitted;
use crate::traits::{LieAlgebra, LieError, LieGroup};

/// Tangent velocity / angle increment in the 1D abelian Lie algebra `so(2) ≅ R`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct So2Tangent(pub f64);

impl So2Tangent {
    #[must_use]
    pub const fn new(omega: f64) -> Self {
        Self(omega)
    }

    #[must_use]
    pub const fn rad_per_sec(self) -> f64 {
        self.0
    }
}

impl LieAlgebra for So2Tangent {
    type Dual = f64;
    type Operator = f64;

    /// `SO(2)` is abelian: `[x, y] = 0`.
    #[inline]
    fn bracket(self, _rhs: Self) -> Self {
        Self(0.0)
    }

    /// `ad_x = 0` on abelian `so(2)`.
    #[inline]
    fn ad(self) -> Self::Operator {
        0.0
    }

    /// `ad*_x(mu) = 0` on abelian `so(2)*`.
    #[inline]
    fn coad(self, _mu: Self::Dual) -> Self::Dual {
        0.0
    }

    /// Natural dual-algebra pairing `<tau, omega> = tau * omega` [W].
    #[inline]
    fn pair(self, mu: Self::Dual) -> Power {
        Power::new(mu * self.0)
    }
}

/// Planar rotation in `SO(2)` stored as a unit complex number `(cos, sin)` with an
/// integer winding counter `turns: i64` (`BD-012`).
///
/// The principal angle `atan2(sin, cos)` lives in `(-pi, pi]`. Continuous multi-turn
/// composition tracks `turns` accurately across the `+/- pi` branch cut without losing
/// winding count or jumping discontinuously.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct So2 {
    cos: f64,
    sin: f64,
    turns: i64,
}

impl So2 {
    /// Validate `(cos, sin)` lies on the unit circle within [`UNIT_TOLERANCE`]
    /// (never silently renormalizing) and attach `turns`.
    pub fn try_from_unit_complex(cos: f64, sin: f64, turns: i64) -> Result<Self, LieError> {
        if !cos.is_finite() {
            return Err(GaError::NonFinite {
                context: "So2::try_from_unit_complex",
                index: 0,
            }
            .into());
        }
        if !sin.is_finite() {
            return Err(GaError::NonFinite {
                context: "So2::try_from_unit_complex",
                index: 1,
            }
            .into());
        }
        let norm_sq = cos * cos + sin * sin;
        let defect = (norm_sq - 1.0).abs();
        if defect > UNIT_TOLERANCE {
            return Err(GaError::NotUnit {
                context: "So2::try_from_unit_complex",
                defect,
                tolerance: UNIT_TOLERANCE,
            }
            .into());
        }
        Ok(Self { cos, sin, turns })
    }

    /// Construct from an arbitrary finite unwrapped angle `theta` [rad], splitting cleanly
    /// into integer turns `round(theta / (2*pi))` and principal residual `r in [-pi, pi]`.
    pub fn from_angle(theta: f64) -> Result<Self, LieError> {
        if !theta.is_finite() {
            return Err(GaError::NonFinite {
                context: "So2::from_angle",
                index: 0,
            }
            .into());
        }
        let turns_f = (theta / TAU).round();
        if !turns_f.is_finite() || turns_f < (i64::MIN as f64) || turns_f > (i64::MAX as f64) {
            return Err(GaError::NonFinite {
                context: "So2::from_angle(turns overflow)",
                index: 0,
            }
            .into());
        }
        let turns = turns_f as i64;
        let residual = theta - (turns as f64) * TAU;
        let (sin, cos) = det::sin_cos(residual);
        Ok(Self { cos, sin, turns })
    }

    /// Real component `cos(theta)`.
    #[must_use]
    pub const fn cos(self) -> f64 {
        self.cos
    }

    /// Imaginary component `sin(theta)`.
    #[must_use]
    pub const fn sin(self) -> f64 {
        self.sin
    }

    /// Integer winding count `turns`.
    #[must_use]
    pub const fn turns(self) -> i64 {
        self.turns
    }

    /// Principal angle `atan2(sin, cos)` in `[-pi, pi]` via deterministic `fs_math::det::atan2`.
    #[must_use]
    pub fn principal_angle_rad(self) -> f64 {
        det::atan2(self.sin, self.cos)
    }

    /// Unwrapped total angle `2*pi*turns + atan2(sin, cos)` [rad].
    #[must_use]
    pub fn total_angle_rad(self) -> f64 {
        (self.turns as f64) * TAU + self.principal_angle_rad()
    }

    /// Rotate a 2D vector `(x, y)` in the plane: `(c*x - s*y, s*x + c*y)`.
    pub fn rotate_vec2(self, v: [f64; 2]) -> Result<[f64; 2], LieError> {
        if !v[0].is_finite() {
            return Err(GaError::NonFinite {
                context: "So2::rotate_vec2",
                index: 0,
            }
            .into());
        }
        if !v[1].is_finite() {
            return Err(GaError::NonFinite {
                context: "So2::rotate_vec2",
                index: 1,
            }
            .into());
        }
        Ok([
            self.cos * v[0] - self.sin * v[1],
            self.sin * v[0] + self.cos * v[1],
        ])
    }

    /// Half-angle tangent chart coordinate `t = tan(theta / 2) = sin / (1 + cos)`.
    /// Refuses within [`LOG_CUT_MARGIN_RAD`] of the `+/- pi` branch cut (`FROB-REF-213`).
    pub fn to_half_angle_tangent(self) -> Result<f64, LieError> {
        self.check_principal_cut("So2::to_half_angle_tangent", LOG_CUT_MARGIN_RAD)?;
        Ok(self.sin / (1.0 + self.cos))
    }

    /// Construct a principal (`turns = 0`) element from its rational half-angle tangent `t`:
    /// `cos = (1 - t^2) / (1 + t^2)`, `sin = 2t / (1 + t^2)` (algebraic `+,-,*,/` only).
    pub fn from_half_angle_tangent(t: f64) -> Result<Self, LieError> {
        if !t.is_finite() {
            return Err(GaError::NonFinite {
                context: "So2::from_half_angle_tangent",
                index: 0,
            }
            .into());
        }
        let t2 = t * t;
        let denom = 1.0 + t2;
        if !denom.is_finite() || denom == 0.0 {
            return Err(GaError::NonFinite {
                context: "So2::from_half_angle_tangent",
                index: 0,
            }
            .into());
        }
        let cos = (1.0 - t2) / denom;
        let sin = (2.0 * t) / denom;
        Self::try_from_unit_complex(cos, sin, 0)
    }

    /// Covering chart shifted by half-turn (`pi`) for angles near the principal cut:
    /// maps `g` to `(-cos, -sin)` whose local angle is safe whenever `g` is near `+/- pi`.
    pub fn half_turn_chart_angle(self) -> Result<f64, LieError> {
        let shifted = Self {
            cos: -self.cos,
            sin: -self.sin,
            turns: 0,
        };
        shifted.check_principal_cut("So2::half_turn_chart_angle", LOG_CUT_MARGIN_RAD)?;
        Ok(shifted.principal_angle_rad())
    }

    fn check_principal_cut(self, operation: &'static str, margin_rad: f64) -> Result<(), LieError> {
        let angle = self.principal_angle_rad();
        if (PI - angle.abs()) <= margin_rad {
            let half = angle * 0.5;
            let (s_half, c_half) = det::sin_cos(half);
            return Err(LieError::ChartCut(ChartCut {
                operation,
                quaternion: [c_half, 0.0, 0.0, s_half],
                translation: None,
                margin_rad,
                requested_chart: RotationChart::Identity,
                covering_charts: [false, false, false, true],
                suggested_chart: RotationChart::HalfTurnZ,
            }));
        }
        Ok(())
    }
}

impl LieGroup for So2 {
    type Algebra = So2Tangent;
    const DIM: usize = 1;

    #[inline]
    fn identity() -> Self {
        Self {
            cos: 1.0,
            sin: 0.0,
            turns: 0,
        }
    }

    fn compose(self, rhs: Self) -> Result<Self, LieError> {
        let c = self.cos * rhs.cos - self.sin * rhs.sin;
        let s = self.sin * rhs.cos + self.cos * rhs.sin;
        let a_self = self.principal_angle_rad();
        let a_rhs = rhs.principal_angle_rad();
        let a_sum = a_self + a_rhs;
        let carry: i64 = if a_sum > PI {
            1
        } else if a_sum <= -PI {
            -1
        } else {
            0
        };
        let turns = self
            .turns
            .checked_add(rhs.turns)
            .and_then(|t| t.checked_add(carry))
            .ok_or(GaError::NonFinite {
                context: "So2::compose(turns overflow)",
                index: 0,
            })?;
        // Normalize residual drift strictly within unit circle bounds if composition accumulated 1-2 ULP
        let norm = det::sqrt(c * c + s * s);
        if !norm.is_finite() || norm == 0.0 {
            return Err(GaError::DegenerateNorm {
                context: "So2::compose",
                norm_squared: c * c + s * s,
            }
            .into());
        }
        Self::try_from_unit_complex(c / norm, s / norm, turns)
    }

    fn inverse(self) -> Result<Self, LieError> {
        let neg_turns = self.turns.checked_neg().ok_or(GaError::NonFinite {
            context: "So2::inverse(turns overflow)",
            index: 0,
        })?;
        // If sin == 0 and cos == -1 (exact pi), principal inverse is also pi with carry -1
        let (sin_inv, carry) = if self.sin == 0.0 && self.cos < 0.0 {
            (0.0, -1i64)
        } else {
            (-self.sin, 0i64)
        };
        let turns = neg_turns.checked_add(carry).ok_or(GaError::NonFinite {
            context: "So2::inverse(turns overflow)",
            index: 0,
        })?;
        Self::try_from_unit_complex(self.cos, sin_inv, turns)
    }

    fn exp(x: Self::Algebra) -> Result<Self, LieError> {
        Self::from_angle(x.0)
    }

    fn log(self) -> Result<Self::Algebra, LieError> {
        self.check_principal_cut("So2::log", LOG_CUT_MARGIN_RAD)?;
        Ok(So2Tangent(self.principal_angle_rad()))
    }

    fn dexp(x: Self::Algebra) -> Result<f64, LieError> {
        if !x.0.is_finite() {
            return Err(GaError::NonFinite {
                context: "So2::dexp",
                index: 0,
            }
            .into());
        }
        Ok(1.0)
    }

    fn dexp_inv(x: Self::Algebra) -> Result<f64, LieError> {
        if !x.0.is_finite() {
            return Err(GaError::NonFinite {
                context: "So2::dexp_inv",
                index: 0,
            }
            .into());
        }
        Ok(1.0)
    }

    /// Bare Cayley retraction on `SO(2)` via half-angle tangent `t = x / 2`.
    fn cay(x: Self::Algebra) -> Result<Self, LieError> {
        if !x.0.is_finite() {
            return Err(GaError::NonFinite {
                context: "So2::cay",
                index: 0,
            }
            .into());
        }
        Self::from_half_angle_tangent(0.5 * x.0)
    }

    /// Bounded body-velocity Cayley step reusing `frob-lie`'s exact `CAYLEY_BOUND_SQUARED` gate.
    fn cay_step(self, velocity: Self::Algebra, h: f64) -> Result<Self, LieError> {
        if !velocity.0.is_finite() {
            return Err(GaError::NonFinite {
                context: "So2::cay_step",
                index: 0,
            }
            .into());
        }
        if !h.is_finite() || h < 0.0 {
            return Err(LieError::InvalidStep { step_seconds: h });
        }
        if !cayley_admitted(Vec3::new(0.0, 0.0, velocity.0), h)? {
            // Re-run `so3_step` admission via exact bound refusal helper? Return structured CayleyBound.
            let omega_h = velocity.0.abs() * h;
            let bound = det::sqrt(crate::CAYLEY_BOUND_SQUARED);
            let mut substeps = (omega_h / bound).ceil().max(1.0) as u64;
            while substeps < u64::MAX
                && !cayley_admitted(Vec3::new(0.0, 0.0, velocity.0), h / (substeps as f64))?
            {
                substeps = substeps.saturating_add(1);
            }
            return Err(LieError::CayleyBound(crate::CayleyBound {
                omega: [0.0, 0.0, velocity.0],
                step_seconds: h,
                omega_h,
                substeps,
                substep_seconds: h / (substeps as f64),
            }));
        }
        if h == 0.0 {
            return Ok(self);
        }
        let step = Self::cay(So2Tangent(velocity.0 * h))?;
        self.compose(step)
    }

    /// Inverse Cayley retraction `2 * tan(theta / 2) = 2 * sin / (1 + cos)`.
    fn cay_inv(self) -> Result<Self::Algebra, LieError> {
        Ok(So2Tangent(2.0 * self.to_half_angle_tangent()?))
    }

    /// Left-trivialized Cayley differential `dcay(x) = 1 / (1 + x^2 / 4)`.
    fn dcay(x: Self::Algebra) -> Result<f64, LieError> {
        if !x.0.is_finite() {
            return Err(GaError::NonFinite {
                context: "So2::dcay",
                index: 0,
            }
            .into());
        }
        Ok(1.0 / (1.0 + 0.25 * x.0 * x.0))
    }

    /// Inverse Cayley differential `dcay_inv(x) = 1 + x^2 / 4`, refusing near `+/- pi`.
    fn dcay_inv(x: Self::Algebra) -> Result<f64, LieError> {
        if !x.0.is_finite() {
            return Err(GaError::NonFinite {
                context: "So2::dcay_inv",
                index: 0,
            }
            .into());
        }
        let g = Self::cay(x)?;
        g.check_principal_cut("So2::dcay_inv", INVERSE_DIFFERENTIAL_CUT_MARGIN_RAD)?;
        Ok(1.0 + 0.25 * x.0 * x.0)
    }

    /// Adjoint on abelian `SO(2)` is the identity `1.0`.
    #[inline]
    fn adjoint(self) -> f64 {
        1.0
    }
}
