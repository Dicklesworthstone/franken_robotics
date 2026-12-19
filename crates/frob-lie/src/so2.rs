#![forbid(unsafe_code)]

//! `SO(2)` and `so(2)` planar rotation group (`BD-012`, `RCB-05A`).
//!
//! Represented as a unit complex number `(cos, sin)` paired with an exact signed
//! integer turn counter `turns: i64` (`total_angle = 2*pi*turns + atan2(sin, cos)`),
//! plus explicit half-angle-tangent chart `t = tan(theta / 2) = sin / (1 + cos)`.
//!
//! D0 turn updates on stored inputs, D2 floating coordinates. Zero `unsafe`; never
//! silently renormalizes off-circle inputs (returns `LieError::Host(GaError::NotUnit)`).

use core::cmp::Ordering;
use core::f64::consts::{PI, TAU};

use frob_core::qty::Power;
use fs_ga::{GaError, Vec3};
use fs_math::det;

use crate::UNIT_TOLERANCE;
use crate::charts::{
    ChartCut, INVERSE_DIFFERENTIAL_CUT_MARGIN_RAD, LOG_CUT_MARGIN_RAD, RotationChart,
};
use crate::steps::{add_word, dyadic, require_admitted};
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

    /// Decompose the stored angle with respect to the stored period.
    /// The branch is (-π, π], so the two half-turns have counters 0
    /// and −1. Integer division also preserves a turn above 2^53.
    pub fn from_angle(theta: f64) -> Result<Self, LieError> {
        if !theta.is_finite() {
            return Err(GaError::NonFinite {
                context: "So2::from_angle",
                index: 0,
            }
            .into());
        }
        let (m, e) = dyadic(theta);
        let (period, p) = dyadic(TAU);
        let overflow = GaError::NonFinite {
            context: "So2::from_angle(turns overflow)",
            index: 0,
        };
        let (whole, rem) = if e < p {
            (0, theta.abs())
        } else {
            // Even the smallest value here would exceed 2^63 periods.
            if e - p >= 64 {
                return Err(overflow.into());
            }
            let numerator = u128::from(m) << (e - p);
            let period = u128::from(period);
            (
                (numerator / period) as i128,
                (numerator % period) as f64 * 2_f64.powi(p),
            )
        };
        let carry = rem > PI || (rem == PI && theta < 0.);
        let mut k = whole + i128::from(carry);
        let mut residual = if carry { rem - TAU } else { rem };
        if theta < 0. {
            k = -k;
            residual = -residual;
        }
        let turns = i64::try_from(k).map_err(|_| overflow)?;
        let (sin, cos) = if residual == PI {
            (0., -1.)
        } else if residual.abs() == PI / 2. {
            (residual.signum(), 0.)
        } else if residual == 0. {
            (0., 1.)
        } else {
            det::sin_cos(residual)
        };
        Self::try_from_unit_complex(cos, sin, turns)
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

    /// Principal angle on (-π, π]. Both signs of zero at the cut belong
    /// to the upper side. Keep the original sine bits for diagnostics.
    #[must_use]
    pub fn principal_angle_rad(self) -> f64 {
        if self.at_cut() {
            PI
        } else {
            det::atan2(self.sin, self.cos)
        }
    }

    /// Unwrapped total angle `2*pi*turns + atan2(sin, cos)` [rad].
    #[must_use]
    pub fn total_angle_rad(self) -> f64 {
        (self.turns as f64) * TAU + self.principal_angle_rad()
    }

    /// Unwrapped encoder angle, in radians.
    #[must_use]
    pub fn lifted_angle(self) -> f64 {
        self.total_angle_rad()
    }

    fn at_cut(self) -> bool {
        self.sin == 0. && self.cos < 0.
    }

    /// Compare lifted joint coordinates, including exact limits and
    /// subnormal displacements. Never round an angle to decide a limit.
    #[must_use]
    pub fn compare_limit(self, limit: Self) -> Ordering {
        if self.turns != limit.turns {
            return self.turns.cmp(&limit.turns);
        }
        if self.at_cut() || limit.at_cut() {
            return self.at_cut().cmp(&limit.at_cut());
        }
        if (self.sin < 0.) != (limit.sin < 0.) {
            return (limit.sin < 0.).cmp(&(self.sin < 0.));
        }
        if self.cos <= -1. || limit.cos <= -1. {
            // Rounding cos(π ± δ) to -1 does not make nonzero sin a
            // cut. On either open branch cot(φ/2)=s/(1-c) decreases.
            if self.cos > -1. || limit.cos > -1. {
                // A zero denominator puts this value beyond every
                // ordinary value on this side. Use the complementary
                // chart only to order two tied zero denominators.
                let order = (self.cos <= -1.).cmp(&(limit.cos <= -1.));
                return if self.sin < 0. {
                    order.reverse()
                } else {
                    order
                };
            }
            return compare_half_angle(self, limit, -1.).reverse();
        }
        compare_half_angle(self, limit, 1.)
    }

    /// Inclusive multi-turn upper bound.
    #[must_use]
    pub fn at_or_below(self, limit: Self) -> bool {
        self.compare_limit(limit) != Ordering::Greater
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
        let out = [
            self.cos * v[0] - self.sin * v[1],
            self.sin * v[0] + self.cos * v[1],
        ];
        if let Some(index) = out.iter().position(|v| !v.is_finite()) {
            return Err(GaError::NonFinite {
                context: "So2::rotate_vec2(output)",
                index,
            }
            .into());
        }
        Ok(out)
    }

    /// Half-angle tangent chart coordinate `t = tan(theta / 2) = sin / (1 + cos)`.
    /// Refuses within [`LOG_CUT_MARGIN_RAD`] of the `+/- pi` branch cut (`FROB-REF-213`).
    pub fn to_half_angle_tangent(self) -> Result<f64, LieError> {
        self.check_principal_cut("So2::to_half_angle_tangent", LOG_CUT_MARGIN_RAD)?;
        // Avoid cancellation of 1 + c on the far side of the circle.
        Ok(if self.cos < 0. {
            (1. - self.cos) / self.sin
        } else {
            self.sin / (1. + self.cos)
        })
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
        let reciprocal = t.abs() > 1.;
        let v = if reciprocal { 1. / t } else { t };
        let t2 = v * v;
        let denom = 1.0 + t2;
        let cos = (1.0 - t2) / denom;
        let sin = (2.0 * v) / denom;
        Self::try_from_unit_complex(if reciprocal { -cos } else { cos }, sin, 0)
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

    fn normalized_product(self, rhs: Self) -> Result<(f64, f64), LieError> {
        let c = self.cos * rhs.cos - self.sin * rhs.sin;
        let s = self.sin * rhs.cos + self.cos * rhs.sin;
        let norm = det::sqrt(c * c + s * s);
        if !norm.is_finite() || norm == 0. {
            return Err(GaError::DegenerateNorm {
                context: "So2::compose",
                norm_squared: c * c + s * s,
            }
            .into());
        }
        Ok((c / norm, s / norm))
    }
}

// Exact sign of a.s*(1 + sign*b.c) - b.s*(1 + sign*a.c). Splitting
// each input into a significand and exponent avoids a rounded 1+c and
// also handles a product below the least positive subnormal. The
// admitted coordinates have magnitude < 2. Four products cannot fill
// 34 words above the least binary64 product exponent, -2148.
fn compare_half_angle(a: So2, b: So2, sign: f64) -> Ordering {
    let mut positive = [0u64; 34];
    let mut negative = [0u64; 34];
    for (x, y) in [
        (a.sin, 1.),
        (a.sin, sign * b.cos),
        (-b.sin, 1.),
        (-b.sin, sign * a.cos),
    ] {
        let (m, e) = dyadic(x);
        let (n, f) = dyadic(y);
        let product = u128::from(m) * u128::from(n);
        let sum = if x.is_sign_negative() == y.is_sign_negative() {
            &mut positive
        } else {
            &mut negative
        };
        let shift = (2148 + e + f) as usize;
        let i = shift / 64;
        let offset = shift % 64;
        add_word(sum, i, (product << offset) as u64);
        add_word(sum, i + 1, (product >> (64 - offset)) as u64);
        if offset != 0 {
            add_word(sum, i + 2, (product >> (128 - offset)) as u64);
        }
    }
    positive.iter().rev().cmp(negative.iter().rev())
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
        let (c, s) = self.normalized_product(rhs)?;
        // Sum in (-2π,2π]. Only same-side inputs can cross a cut.
        // The sum π stays in the upper branch; −π belongs to the
        // preceding revolution. Two exact half-turns give one turn.
        let carry: i128 =
            if (self.sin >= 0. && rhs.sin >= 0. && s < 0.) || (self.at_cut() && rhs.at_cut()) {
                1
            } else if self.sin < 0. && rhs.sin < 0. && s >= 0. {
                -1
            } else {
                0
            };
        let turns = i64::try_from(i128::from(self.turns) + i128::from(rhs.turns) + carry).map_err(
            |_| GaError::NonFinite {
                context: "So2::compose(turns overflow)",
                index: 0,
            },
        )?;
        Self::try_from_unit_complex(c, s, turns)
    }

    fn inverse(self) -> Result<Self, LieError> {
        // At the cut -k-1 is representable even for k=i64::MIN.
        if self.at_cut() {
            return Self::try_from_unit_complex(self.cos, 0., !self.turns);
        }
        let turns = self.turns.checked_neg().ok_or(GaError::NonFinite {
            context: "So2::inverse(turns overflow)",
            index: 0,
        })?;
        Self::try_from_unit_complex(self.cos, -self.sin, turns)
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
        if x.0.abs() <= 1. {
            // Keep the original numerator. Halving a subnormal and
            // doubling it again can otherwise erase the entire step.
            let t = 0.5 * x.0;
            let d = 1. + t * t;
            Self::try_from_unit_complex((1. - t * t) / d, x.0 / d, 0)
        } else {
            Self::from_half_angle_tangent(0.5 * x.0)
        }
    }

    /// Bounded body-velocity Cayley step reusing `frob-lie`'s exact `CAYLEY_BOUND_SQUARED` gate.
    fn cay_step(self, velocity: Self::Algebra, h: f64) -> Result<Self, LieError> {
        require_admitted(Vec3::new(0., 0., velocity.0), h)?;
        if h == 0.0 {
            return Ok(self);
        }
        let step = Self::cay(So2Tangent(velocity.0 * h))?;
        let (c, s) = self.normalized_product(step)?;
        // A bounded step crosses at most one ray. A sign change near
        // the positive real axis never increments the winding counter.
        let carry = if c < 0. && self.sin >= 0. && s < 0. {
            1
        } else if c < 0. && self.sin < 0. && s >= 0. {
            -1
        } else {
            0
        };
        let turns = self.turns.checked_add(carry).ok_or(GaError::NonFinite {
            context: "So2::cay_step(turns overflow)",
            index: 0,
        })?;
        Self::try_from_unit_complex(c, s, turns)
    }

    /// Inverse Cayley retraction `2 * tan(theta / 2) = 2 * sin / (1 + cos)`.
    fn cay_inv(self) -> Result<Self::Algebra, LieError> {
        self.check_principal_cut("So2::cay_inv", LOG_CUT_MARGIN_RAD)?;
        Ok(So2Tangent(if self.cos < 0. {
            (2. * (1. - self.cos)) / self.sin
        } else {
            (2. * self.sin) / (1. + self.cos)
        }))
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
        if x.0.abs() > 2. {
            let r = 2. / x.0;
            Ok(r * r / (1. + r * r))
        } else {
            Ok(1.0 / (1.0 + 0.25 * x.0 * x.0))
        }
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
