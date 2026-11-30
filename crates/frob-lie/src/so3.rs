//! `SO(3)` and `so(3)` implementations bound directly onto `fs-ga` (`BD-010`).
//!
//! `So3` and `So3Tangent` are `fs_ga` types directly (ADR-MARROW-01). No wrapper
//! structs are introduced; double-cover canonicalization is `fs-ga`'s rule verbatim.

use frob_core::qty::Power;
use fs_ga::{GaError, Mat3, Motor, Quat, So3, So3Tangent, Vec3};
use fs_math::det;

use crate::charts::{INVERSE_DIFFERENTIAL_CUT_MARGIN_RAD, LOG_CUT_MARGIN_RAD, check_cut};

use crate::traits::{LieAlgebra, LieError, LieGroup};

/// Extension operations on `fs_ga::So3` surfacing `fs-ga` refusals as [`LieError`]
/// and exposing the group coadjoint on `so(3)*`.
pub trait So3Ops: Sized {
    /// Construct from a raw quaternion `(w, x, y, z)` using `fs-ga`'s unit check
    /// and canonical hemisphere sign rule (never silently renormalizes).
    fn try_from_quat_lie(q: Quat) -> Result<Self, LieError>;

    /// Construct from a pure-rotation PGA motor via `fs-ga`.
    fn try_from_motor_lie(m: Motor) -> Result<Self, LieError>;

    /// Rotate a 3-vector `v_b` into frame `a`: `v_a = R v_b`.
    fn rotate_vec(self, v: Vec3) -> Result<Vec3, LieError>;

    /// Infallible `SO(3)` inverse matching `fs_ga::So3::inverse`.
    #[must_use]
    fn inverse_exact(self) -> Self;

    /// Infallible `SO(3)` logarithm matching `fs_ga::So3::log`.
    #[must_use]
    fn log_exact(self) -> So3Tangent;

    /// Group coadjoint matrix `Ad*_R = (Ad_R)^{-T} = R` on `so(3)*` (since `R` is orthogonal).
    #[must_use]
    fn coadjoint_matrix(self) -> Mat3;

    /// Push forward a dual element (torque / angular momentum) `mu in so(3)*`: `Ad*_R mu = R mu`.
    #[must_use]
    fn coadjoint_dual(self, mu: Vec3) -> Vec3;
}

impl So3Ops for So3 {
    #[inline]
    fn try_from_quat_lie(q: Quat) -> Result<Self, LieError> {
        Self::try_from_quat(q).map_err(LieError::from)
    }

    #[inline]
    fn try_from_motor_lie(m: Motor) -> Result<Self, LieError> {
        Self::try_from_motor(m).map_err(LieError::from)
    }

    #[inline]
    fn rotate_vec(self, v: Vec3) -> Result<Vec3, LieError> {
        Self::rotate(self, v).map_err(LieError::from)
    }

    #[inline]
    fn inverse_exact(self) -> Self {
        Self::inverse(self)
    }

    #[inline]
    fn log_exact(self) -> So3Tangent {
        Self::log(self)
    }

    #[inline]
    fn coadjoint_matrix(self) -> Mat3 {
        #[cfg(feature = "coadjoint-inverse")]
        {
            Self::inverse(self).matrix()
        }
        #[cfg(not(feature = "coadjoint-inverse"))]
        {
            Self::matrix(self)
        }
    }

    #[inline]
    fn coadjoint_dual(self, mu: Vec3) -> Vec3 {
        self.coadjoint_matrix().apply(mu)
    }
}

impl LieGroup for So3 {
    type Algebra = So3Tangent;
    const DIM: usize = 3;

    #[inline]
    fn identity() -> Self {
        Self::identity()
    }

    #[inline]
    fn compose(self, rhs: Self) -> Result<Self, LieError> {
        Self::compose(self, rhs).map_err(LieError::from)
    }

    #[inline]
    fn inverse(self) -> Result<Self, LieError> {
        Ok(Self::inverse(self))
    }

    #[inline]
    fn exp(x: Self::Algebra) -> Result<Self, LieError> {
        Self::exp(x).map_err(LieError::from)
    }

    #[inline]
    fn log(self) -> Result<Self::Algebra, LieError> {
        check_cut(self, None, LOG_CUT_MARGIN_RAD, "So3::log")?;
        Ok(Self::log(self))
    }

    #[inline]
    fn dexp(x: Self::Algebra) -> Result<Mat3, LieError> {
        exponential_evaluation_domain(x)?;
        finite_matrix(fs_ga::so3_right_jacobian(x)?, "So3::dexp")
    }

    #[inline]
    fn dexp_inv(x: Self::Algebra) -> Result<Mat3, LieError> {
        // Evaluate at x, not log(exp(x)): full turns have a singular
        // exponential differential even though their group element is identity.
        let inverse = exponential_inverse_matrix(x)?;
        check_cut(
            Self::exp(x)?,
            None,
            INVERSE_DIFFERENTIAL_CUT_MARGIN_RAD,
            "So3::dexp_inv",
        )?;
        Ok(inverse)
    }

    #[inline]
    fn cay(x: Self::Algebra) -> Result<Self, LieError> {
        Self::try_from_quat(cayley_quaternion(x.angular)?).map_err(LieError::from)
    }

    #[inline]
    fn cay_step(self, velocity: Self::Algebra, h: f64) -> Result<Self, LieError> {
        crate::steps::so3_step(self, velocity, h)
    }

    #[inline]
    fn cay_inv(self) -> Result<Self::Algebra, LieError> {
        check_cut(self, None, LOG_CUT_MARGIN_RAD, "So3::cay_inv")?;
        let q = self.as_quat();
        Ok(So3Tangent::new(Vec3::new(
            2.0 * (q.x / q.w),
            2.0 * (q.y / q.w),
            2.0 * (q.z / q.w),
        )))
    }

    #[inline]
    fn dcay(x: Self::Algebra) -> Result<Mat3, LieError> {
        // 4/(4+|omega|²) I - 2/(4+|omega|²) omega_hat, evaluated
        // from bounded quaternion components so |omega|² cannot overflow.
        let q = cayley_quaternion(x.angular)?;
        let diagonal = q.w * q.w;
        let x = q.w * q.x;
        let y = q.w * q.y;
        let z = q.w * q.z;
        Ok(Mat3 {
            m: [diagonal, z, -y, -z, diagonal, x, y, -x, diagonal],
        })
    }

    #[inline]
    fn dcay_inv(x: Self::Algebra) -> Result<Mat3, LieError> {
        let rotation = <Self as LieGroup>::cay(x)?;
        check_cut(
            rotation,
            None,
            INVERSE_DIFFERENTIAL_CUT_MARGIN_RAD,
            "So3::dcay_inv",
        )?;
        let a = x.angular.scale(0.5);
        // I + omega_hat/2 + omega omega^T/4. Admission keeps this
        // polynomial well-conditioned in the selected principal chart.
        Ok(Mat3 {
            m: [
                1.0 + a.x * a.x,
                a.x * a.y - a.z,
                a.x * a.z + a.y,
                a.y * a.x + a.z,
                1.0 + a.y * a.y,
                a.y * a.z - a.x,
                a.z * a.x - a.y,
                a.z * a.y + a.x,
                1.0 + a.z * a.z,
            ],
        })
    }

    #[inline]
    fn adjoint(self) -> Mat3 {
        #[cfg(feature = "ad-inverse")]
        {
            Self::inverse(self).matrix()
        }
        #[cfg(not(feature = "ad-inverse"))]
        {
            Self::matrix(self)
        }
    }
}

/// Preserve upstream inverse-Jacobian parity and genuine singularity refusals.
/// SE(3) applies its own chart check so diagnostics retain the pose translation.
pub(crate) fn exponential_inverse_matrix(x: So3Tangent) -> Result<Mat3, LieError> {
    exponential_evaluation_domain(x)?;
    finite_matrix(fs_ga::so3_right_jacobian_inverse(x)?, "So3::dexp_inv")
}

fn exponential_evaluation_domain(x: So3Tangent) -> Result<(), LieError> {
    // The pinned host coefficient C divides by theta^3. An overflowing
    // denominator can silently turn C into zero and return a finite but wrong
    // Jacobian. Report this arithmetic limit, not a singular group element.
    let squared = x.angular.dot(x.angular);
    if !(squared * det::sqrt(squared)).is_finite() {
        return Err(GaError::NonFinite {
            context: "exponential differential coefficient denominator",
            index: 0,
        }
        .into());
    }
    Ok(())
}

fn finite_matrix(matrix: Mat3, context: &'static str) -> Result<Mat3, LieError> {
    for (index, value) in matrix.m.iter().enumerate() {
        if !value.is_finite() {
            return Err(GaError::NonFinite { context, index }.into());
        }
    }
    Ok(matrix)
}

/// Normalize `[2, omega]` without squaring an unbounded angular coordinate.
/// This is the definition of the Cayley map, not a projection of invalid state.
fn cayley_quaternion(omega: Vec3) -> Result<Quat, LieError> {
    for (index, value) in [omega.x, omega.y, omega.z].into_iter().enumerate() {
        if !value.is_finite() {
            return Err(GaError::NonFinite {
                context: "SO(3) Cayley",
                index,
            }
            .into());
        }
    }
    let scale = 2.0_f64
        .max(omega.x.abs())
        .max(omega.y.abs())
        .max(omega.z.abs());
    let w = 2.0 / scale;
    let x = omega.x / scale;
    let y = omega.y / scale;
    let z = omega.z / scale;
    let norm = det::sqrt(w * w + x * x + y * y + z * z);
    Ok(Quat {
        w: w / norm,
        x: x / norm,
        y: y / norm,
        z: z / norm,
    })
}

/// `(I - sign * omega_hat/2)^-1`, with `sign` either +1 or -1.
/// Coefficients remain bounded even when the angular norm would overflow.
pub(crate) fn cayley_translation_matrix(omega: Vec3, sign: f64) -> Result<Mat3, LieError> {
    let q = cayley_quaternion(omega)?;
    let d = q.w * q.w;
    let x = sign * q.w * q.x;
    let y = sign * q.w * q.y;
    let z = sign * q.w * q.z;
    Ok(Mat3 {
        m: [
            d + q.x * q.x,
            q.x * q.y - z,
            q.x * q.z + y,
            q.y * q.x + z,
            d + q.y * q.y,
            q.y * q.z - x,
            q.z * q.x - y,
            q.z * q.y + x,
            d + q.z * q.z,
        ],
    })
}

impl LieAlgebra for So3Tangent {
    type Dual = Vec3;
    type Operator = Mat3;

    #[inline]
    fn bracket(self, rhs: Self) -> Self {
        #[cfg(feature = "bracket-swap")]
        {
            Self::new(rhs.angular.cross(self.angular))
        }
        #[cfg(not(feature = "bracket-swap"))]
        {
            Self::new(self.angular.cross(rhs.angular))
        }
    }

    #[inline]
    fn ad(self) -> Mat3 {
        let w = self.angular;
        #[cfg(feature = "bracket-swap")]
        {
            Mat3 {
                m: [0.0, w.z, -w.y, -w.z, 0.0, w.x, w.y, -w.x, 0.0],
            }
        }
        #[cfg(not(feature = "bracket-swap"))]
        {
            Mat3 {
                m: [0.0, -w.z, w.y, w.z, 0.0, -w.x, -w.y, w.x, 0.0],
            }
        }
    }

    #[inline]
    fn coad(self, mu: Vec3) -> Vec3 {
        // ad*_omega(mu) = (ad_omega)^T mu = mu x omega (no minus sign, ADR-MARROW-05).
        // Satisfies <mu x omega, eta> = <mu, omega x eta> = <mu, [omega, eta]>.
        mu.cross(self.angular)
    }

    #[inline]
    fn pair(self, mu: Vec3) -> Power {
        Power::new(mu.dot(self.angular))
    }
}
