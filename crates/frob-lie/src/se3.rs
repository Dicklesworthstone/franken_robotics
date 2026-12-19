//! `SE(3)` and `se(3)` implementations bound directly onto `fs-ga` (`BD-010`).
//!
//! `Se3`, `Twist`, and `Wrench` are `fs_ga` types directly (ADR-MARROW-01).
//! Normative conventions:
//! - `g = (R, p)` is `a_from_b` acting on points as `x_a = R x_b + p`.
//! - Twist `xi = (omega, v)` is angular-first (`fs_ga::Twist::new(angular, linear)`).
//! - Wrench `w = (tau, f)` is torque-first (`fs_ga::Wrench::new(torque, force)`).
//! - Adjoint `Ad_g(omega, v) = (R omega, R v + p x R omega)`.
//! - Group coadjoint `Ad*_g = (Ad_g)^{-T}`: `Ad*_g(tau, f) = (R tau + p x R f, R f)`.
//! - Bracket `[xi, eta] = (omega x eta_omega, omega x eta_v + v x eta_omega)`.
//! - Infinitesimal coadjoint `ad*_xi = (ad_xi)^T` (no minus sign, ADR-MARROW-05):
//!   `ad*_xi(pi, ell) = (pi x omega + ell x v, ell x omega)`.

use frob_core::qty::Power;
use fs_ga::{GaError, Mat3, Mat6, Motor, Se3, So3, So3Tangent, Twist, Vec3, Wrench};
use fs_math::det;

use crate::charts::{INVERSE_DIFFERENTIAL_CUT_MARGIN_RAD, LOG_CUT_MARGIN_RAD, check_cut};
use crate::traits::{LieAlgebra, LieError, LieGroup};

/// Construct a twist `xi = (omega, v)` in `frob-lie`'s normative angular-first
/// order (`fs_ga::Twist::new(angular, linear)`).
#[inline]
#[must_use]
pub fn twist(angular: Vec3, linear: Vec3) -> Twist {
    #[cfg(feature = "twist-swap")]
    {
        Twist::new(linear, angular)
    }
    #[cfg(not(feature = "twist-swap"))]
    {
        Twist::new(angular, linear)
    }
}

/// Construct a wrench `w = (tau, f)` in `frob-lie`'s normative torque-first
/// order (`fs_ga::Wrench::new(torque, force)`).
#[inline]
#[must_use]
pub fn wrench(torque: Vec3, force: Vec3) -> Wrench {
    Wrench::new(torque, force)
}

/// Extension operations on `fs_ga::Se3` surfacing fallible `fs-ga` refusals as
/// [`LieError`] and providing bit-exact adjoint, group coadjoint, and pull-back maps.
pub trait Se3Ops: Sized {
    /// Construct from `(rotation, translation)` using `fs-ga`'s unit/finiteness check.
    fn from_parts_lie(rotation: So3, translation: Vec3) -> Result<Self, LieError>;

    /// Construct from a raw PGA motor using `fs-ga`'s unit/study check.
    fn try_from_motor_lie(motor: Motor) -> Result<Self, LieError>;

    /// Infallible `SE(3)` logarithm matching `fs_ga::Se3::log`.
    #[must_use]
    fn log_exact(self) -> Twist;

    /// Transform a 3D point `x_b` to `x_a = R x_b + p`.
    fn transform_point_lie(self, point: Vec3) -> Result<Vec3, LieError>;

    /// Transform a free 3D vector `v_b` to `v_a = R v_b`.
    fn transform_vector_lie(self, vec: Vec3) -> Result<Vec3, LieError>;

    /// Push forward a twist `xi_b` to `xi_a = Ad_g xi_b` via `fs_ga::Twist::transform_by`.
    #[must_use]
    fn adjoint_twist(self, xi: Twist) -> Twist;

    /// Group coadjoint matrix `Ad*_g = (Ad_g)^{-T}` via `fs_ga::Se3::coadjoint`.
    #[must_use]
    fn coadjoint_matrix(self) -> Mat6;

    /// Push forward a wrench `w_b` to `w_a = Ad*_g w_b` via `fs_ga::Wrench::transform_by`.
    #[must_use]
    fn coadjoint_wrench(self, w: Wrench) -> Wrench;

    /// Pull back a wrench `w_a` to `w_b = Ad*_{g^{-1}} w_a` by pushing forward along `g^{-1}`.
    fn pullback_wrench(self, w: Wrench) -> Result<Wrench, LieError>;

    /// Pull back a wrench `w_a` via `g^{-1}.coadjoint_matrix().apply_wrench(w_a)`.
    fn pullback_wrench_matrix(self, w: Wrench) -> Result<Wrench, LieError>;
}

impl Se3Ops for Se3 {
    #[inline]
    fn from_parts_lie(rotation: So3, translation: Vec3) -> Result<Self, LieError> {
        Self::from_parts(rotation, translation).map_err(LieError::from)
    }

    #[inline]
    fn try_from_motor_lie(motor: Motor) -> Result<Self, LieError> {
        Self::try_from_motor(motor).map_err(LieError::from)
    }

    #[inline]
    fn log_exact(self) -> Twist {
        Self::log(self)
    }

    #[inline]
    fn transform_point_lie(self, point: Vec3) -> Result<Vec3, LieError> {
        Self::transform_point(self, point).map_err(LieError::from)
    }

    #[inline]
    fn transform_vector_lie(self, vec: Vec3) -> Result<Vec3, LieError> {
        Self::transform_vector(self, vec).map_err(LieError::from)
    }

    #[inline]
    fn adjoint_twist(self, xi: Twist) -> Twist {
        #[cfg(feature = "ad-inverse")]
        {
            match Self::inverse(self) {
                Ok(inv) => xi.transform_by(&inv),
                Err(_) => xi.transform_by(&self),
            }
        }
        #[cfg(not(feature = "ad-inverse"))]
        {
            xi.transform_by(&self)
        }
    }

    #[inline]
    fn coadjoint_matrix(self) -> Mat6 {
        #[cfg(feature = "coadjoint-inverse")]
        {
            match Self::inverse(self) {
                Ok(inv) => Self::coadjoint(inv),
                Err(_) => Self::coadjoint(self),
            }
        }
        #[cfg(not(feature = "coadjoint-inverse"))]
        {
            Self::coadjoint(self)
        }
    }

    #[inline]
    fn coadjoint_wrench(self, w: Wrench) -> Wrench {
        #[cfg(feature = "coadjoint-inverse")]
        {
            match Self::inverse(self) {
                Ok(inv) => w.transform_by(&inv),
                Err(_) => w.transform_by(&self),
            }
        }
        #[cfg(not(feature = "coadjoint-inverse"))]
        {
            w.transform_by(&self)
        }
    }

    #[inline]
    fn pullback_wrench(self, w: Wrench) -> Result<Wrench, LieError> {
        let inv = Self::inverse(self).map_err(LieError::from)?;
        Ok(inv.coadjoint_wrench(w))
    }

    #[inline]
    fn pullback_wrench_matrix(self, w: Wrench) -> Result<Wrench, LieError> {
        let inv = Self::inverse(self).map_err(LieError::from)?;
        Ok(inv.coadjoint_matrix().apply_wrench(w))
    }
}

impl LieGroup for Se3 {
    type Algebra = Twist;
    const DIM: usize = 6;

    #[inline]
    fn identity() -> Self {
        Self::identity()
    }

    #[inline]
    fn compose(self, rhs: Self) -> Result<Self, LieError> {
        Self::compose(self, rhs).map_err(LieError::from)
    }

    fn compose_factor(self, rhs: Self) -> Result<Self, LieError> {
        crate::frames::compose_pose(self, rhs)
    }

    #[inline]
    fn inverse(self) -> Result<Self, LieError> {
        Self::inverse(self).map_err(LieError::from)
    }

    #[inline]
    fn exp(x: Self::Algebra) -> Result<Self, LieError> {
        Self::exp(x).map_err(LieError::from)
    }

    #[inline]
    fn log(self) -> Result<Self::Algebra, LieError> {
        check_cut(
            self.rotation(),
            Some(self.translation()),
            LOG_CUT_MARGIN_RAD,
            "Se3::log",
        )?;
        Ok(Self::log(self))
    }

    fn dexp(x: Self::Algebra) -> Result<Mat6, LieError> {
        finite_twist(x, "Se3::dexp")?;
        let j = <So3 as LieGroup>::dexp(So3Tangent::new(x.angular))?;
        let coupling = exponential_coupling(x.angular);
        block_matrix(j, combine_coupling(coupling, x.linear), j, "Se3::dexp")
    }

    fn dexp_inv(x: Self::Algebra) -> Result<Mat6, LieError> {
        finite_twist(x, "Se3::dexp_inv")?;
        let angular = So3Tangent::new(x.angular);
        let inverse = crate::so3::exponential_inverse_matrix(angular)?;
        let rotation = So3::exp(angular)?;
        match check_cut(
            rotation,
            None,
            INVERSE_DIFFERENTIAL_CUT_MARGIN_RAD,
            "Se3::dexp_inv",
        ) {
            Ok(()) => {}
            Err(LieError::ChartCut(mut cut)) => {
                // Construct the host pose only for the diagnostic. A regular
                // differential need not materialize a large PGA translation.
                let p = Self::exp(x)?.translation();
                cut.translation = Some([p.x, p.y, p.z]);
                return Err(LieError::ChartCut(cut));
            }
            Err(error) => return Err(error),
        }
        // Invert [[J, 0], [Q, J]] analytically. Apply both matrix products
        // before introducing the translation components, avoiding intermediate
        // overflow without normalizing away small but representable components.
        let coupling = exponential_coupling(x.angular)
            .map(|q| scale_matrix(inverse.compose(q).compose(inverse), -1.0));
        block_matrix(
            inverse,
            combine_coupling(coupling, x.linear),
            inverse,
            "Se3::dexp_inv",
        )
    }

    fn cay(x: Self::Algebra) -> Result<Self, LieError> {
        finite_twist(x, "Se3::cay")?;
        let rotation = <So3 as LieGroup>::cay(So3Tangent::new(x.angular))?;
        let translation = cayley_translation(rotation, x.linear);
        finite_twist(Twist::new(x.angular, translation), "Se3::cay")?;
        Self::from_parts(rotation, translation).map_err(LieError::from)
    }

    #[inline]
    fn cay_step(self, velocity: Self::Algebra, h: f64) -> Result<Self, LieError> {
        crate::steps::se3_step(self, velocity, h)
    }

    fn cay_inv(self) -> Result<Self::Algebra, LieError> {
        let rotation = self.rotation();
        let p = self.translation();
        check_cut(rotation, Some(p), LOG_CUT_MARGIN_RAD, "Se3::cay_inv")?;
        let angular = <So3 as LieGroup>::cay_inv(rotation)?.angular;
        let w = [angular.x * 0.5, angular.y * 0.5, angular.z * 0.5];
        let p = [p.x, p.y, p.z];
        // v = (I - omega_hat / 2) p. Keep cancellation before adding a small
        // residual instead of first constructing a potentially large cross product.
        let v: [f64; 3] = core::array::from_fn(|i| {
            let j = (i + 1) % 3;
            let k = (i + 2) % 3;
            let b = -w[j] * p[k];
            let c = w[k] * p[j];
            if b.is_finite() && c.is_finite() {
                sum3(p[i], b, c)
            } else {
                scaled_inverse_component(p[i], -w[j], p[k], w[k], p[j])
            }
        });
        let x = Twist::new(angular, Vec3::new(v[0], v[1], v[2]));
        finite_twist(x, "Se3::cay_inv")?;
        Ok(x)
    }

    fn dcay(x: Self::Algebra) -> Result<Mat6, LieError> {
        finite_twist(x, "Se3::dcay")?;
        let angular = So3Tangent::new(x.angular);
        let j = <So3 as LieGroup>::dcay(angular)?;
        let k = crate::so3::cayley_translation_matrix(x.angular, -1.0)?;
        let rotation = <So3 as LieGroup>::cay(angular)?;
        let q = rotation.as_quat();

        // The inverse's lower-left block factors as (I + W/2) V/2, so
        // dcay = [[J, 0], [-V J/2, (I + W/2)^-1]]. With q = (s, u),
        // J = s^2 I - s u_hat. Form Q as t_hat u_hat - s t_hat,
        // t = s v/2, so s^2 never underflows before multiplication by v.
        let t = skew(Vec3::new(
            (x.linear.x * 0.5) * q.w,
            (x.linear.y * 0.5) * q.w,
            (x.linear.z * 0.5) * q.w,
        ));
        let product = t.compose(skew(Vec3::new(q.x, q.y, q.z)));
        let cross = Mat3 {
            m: core::array::from_fn(|i| product.m[i] - q.w * t.m[i]),
        };
        block_matrix(j, cross, k, "Se3::dcay")
    }

    fn dcay_inv(x: Self::Algebra) -> Result<Mat6, LieError> {
        finite_twist(x, "Se3::dcay_inv")?;
        let angular = So3Tangent::new(x.angular);
        let rotation = <So3 as LieGroup>::cay(angular)?;
        let translation = cayley_translation(rotation, x.linear);
        finite_twist(Twist::new(x.angular, translation), "Se3::dcay_inv")?;
        check_cut(
            rotation,
            Some(translation),
            INVERSE_DIFFERENTIAL_CUT_MARGIN_RAD,
            "Se3::dcay_inv",
        )?;
        let j_inv = <So3 as LieGroup>::dcay_inv(angular)?;
        let mut d = skew(Vec3::new(
            x.angular.x * 0.5,
            x.angular.y * 0.5,
            x.angular.z * 0.5,
        ));
        d.m[0] = 1.0;
        d.m[4] = 1.0;
        d.m[8] = 1.0;
        let cross = d.compose(skew(Vec3::new(
            x.linear.x * 0.5,
            x.linear.y * 0.5,
            x.linear.z * 0.5,
        )));
        block_matrix(j_inv, cross, d, "Se3::dcay_inv")
    }

    #[inline]
    fn adjoint(self) -> Mat6 {
        #[cfg(feature = "ad-inverse")]
        {
            match Self::inverse(self) {
                Ok(inv) => Self::adjoint(inv),
                Err(_) => Self::adjoint(self),
            }
        }
        #[cfg(not(feature = "ad-inverse"))]
        {
            Self::adjoint(self)
        }
    }
}

fn finite_twist(x: Twist, context: &'static str) -> Result<(), LieError> {
    for (index, value) in x.to_array().into_iter().enumerate() {
        if !value.is_finite() {
            return Err(GaError::NonFinite { context, index }.into());
        }
    }
    Ok(())
}

fn skew(v: Vec3) -> Mat3 {
    Mat3 {
        m: [0.0, -v.z, v.y, v.z, 0.0, -v.x, -v.y, v.x, 0.0],
    }
}

fn scale_matrix(matrix: Mat3, scale: f64) -> Mat3 {
    Mat3 {
        m: matrix.m.map(|value| value * scale),
    }
}

/// Translation-linear basis of the lower-left block of dexp.
///
/// For W = hat(omega), V = hat(v), the block is the Frechet derivative of
/// J_r(omega) = I - B W + C W^2 in direction v. This follows directly from
/// applying the same analytic matrix function to [[W, 0], [V, W]]. It avoids
/// a 6x6 power series and its artificial translation-norm admission limit.
fn exponential_coupling(omega: Vec3) -> [Mat3; 3] {
    let z = omega.dot(omega);
    let (axis, b, c, d, e) = if z <= 4.0 {
        // No sqrt or division by theta at zero. The derivative polynomials
        // come from differentiating the same B and C series, not differencing
        // nearly equal transcendental values.
        let (b, db) = polynomial_and_derivative(&EXP_B, z);
        let (c, dc) = polynomial_and_derivative(&EXP_C, z);
        (omega, b, c, -2.0 * db, 2.0 * dc)
    } else {
        // Normalized-axis form: no powers of a large angular coordinate.
        let theta = det::sqrt(z);
        let inverse_theta = 1.0 / theta;
        let sine = det::sin(theta);
        let cosine = det::cos(theta);
        let half_sine = det::sin(0.5 * theta);
        let a = sine * inverse_theta;
        let b = 2.0 * (half_sine * inverse_theta) * (half_sine * inverse_theta);
        (
            omega.scale(inverse_theta),
            b,
            (1.0 - a) * inverse_theta,
            2.0 * b - a,
            (3.0 * a - cosine - 2.0) * inverse_theta,
        )
    };
    let wh = skew(axis);
    let ww = wh.compose(wh);
    let axis = [axis.x, axis.y, axis.z];
    core::array::from_fn(|component| {
        let mut unit = [0.0; 3];
        unit[component] = 1.0;
        let vh = skew(Vec3::new(unit[0], unit[1], unit[2]));
        let radial = axis[component];
        Mat3 {
            m: core::array::from_fn(|i| {
                let row = i / 3;
                let col = i % 3;
                // W V + V W = axis unit^T + unit axis^T - 2(axis.unit) I.
                let symmetric = axis[row] * unit[col] + unit[row] * axis[col]
                    - if row == col { 2.0 * radial } else { 0.0 };
                sum3(
                    -b * vh.m[i],
                    c * symmetric,
                    radial * (d * wh.m[i] + e * ww.m[i]),
                )
            }),
        }
    })
}

fn combine_coupling(basis: [Mat3; 3], linear: Vec3) -> Mat3 {
    // A shared max-norm scale would erase, for example, the 1e-20 component
    // of (1e308, 1e-20, 0). Sum the three independently scaled contributions.
    Mat3 {
        m: core::array::from_fn(|i| {
            sum3(
                basis[0].m[i] * linear.x,
                basis[1].m[i] * linear.y,
                basis[2].m[i] * linear.z,
            )
        }),
    }
}

// B(z) = (1 - cos(sqrt(z))) / z, C(z) = (sqrt(z) - sin(sqrt(z))) / z^(3/2).
// Twelve terms through z^11, used for |omega| <= 2. The first omitted terms
// there are at most 4^12/26! < 4.2e-20 and 4^12/27! < 1.6e-21.
const EXP_B: [f64; 12] = [
    1.0 / 2.0,
    -1.0 / 24.0,
    1.0 / 720.0,
    -1.0 / 40_320.0,
    1.0 / 3_628_800.0,
    -1.0 / 479_001_600.0,
    1.0 / 87_178_291_200.0,
    -1.0 / 20_922_789_888_000.0,
    1.0 / 6_402_373_705_728_000.0,
    -1.0 / 2_432_902_008_176_640_000.0,
    1.0 / 1_124_000_727_777_607_680_000.0,
    -1.0 / 620_448_401_733_239_439_360_000.0,
];

const EXP_C: [f64; 12] = [
    1.0 / 6.0,
    -1.0 / 120.0,
    1.0 / 5040.0,
    -1.0 / 362_880.0,
    1.0 / 39_916_800.0,
    -1.0 / 6_227_020_800.0,
    1.0 / 1_307_674_368_000.0,
    -1.0 / 355_687_428_096_000.0,
    1.0 / 121_645_100_408_832_000.0,
    -1.0 / 51_090_942_171_709_440_000.0,
    1.0 / 25_852_016_738_884_976_640_000.0,
    -1.0 / 15_511_210_043_330_985_984_000_000.0,
];

fn polynomial_and_derivative(coefficients: &[f64; 12], z: f64) -> (f64, f64) {
    let mut value = coefficients[11];
    let mut derivative = 0.0;
    for index in (0..11).rev() {
        derivative = derivative * z + value;
        value = value * z + coefficients[index];
    }
    (value, derivative)
}

fn block_matrix(
    angular: Mat3,
    cross: Mat3,
    linear: Mat3,
    context: &'static str,
) -> Result<Mat6, LieError> {
    let mut result = Mat6::zero();
    for row in 0..3 {
        for col in 0..3 {
            result.m[row * 6 + col] = angular.m[row * 3 + col];
            result.m[(row + 3) * 6 + col] = cross.m[row * 3 + col];
            result.m[(row + 3) * 6 + col + 3] = linear.m[row * 3 + col];
        }
    }
    for (index, value) in result.m.iter().enumerate() {
        if !value.is_finite() {
            return Err(GaError::NonFinite { context, index }.into());
        }
    }
    Ok(result)
}

/// Apply (I - omega_hat/2)^-1 from its normalized Cayley quaternion (s, u).
/// The expansion is s^2 v + s (u x v) + u (u . v). Multiplying each factor
/// into v before combining prevents underflow in s^2, or overflow in u . v,
/// from destroying a representable translation.
pub(crate) fn cayley_translation(rotation: So3, linear: Vec3) -> Vec3 {
    let q = rotation.as_quat();
    let u = [q.x, q.y, q.z];
    let v = [linear.x, linear.y, linear.z];
    let p: [f64; 3] = core::array::from_fn(|i| {
        let j = (i + 1) % 3;
        let k = (i + 2) % 3;
        let diagonal = q.w * (q.w * v[i]) + u[i] * (u[i] * v[i]);
        let from_j = u[i] * (u[j] * v[j]) - q.w * (u[k] * v[j]);
        let from_k = u[i] * (u[k] * v[k]) + q.w * (u[j] * v[k]);
        sum3(diagonal, from_j, from_k)
    });
    Vec3::new(p[0], p[1], p[2])
}

/// Recover a + b*x + c*y when a product overflowed before cancellation.
/// In the admitted chart |q_i/q_w| < 2^22 (margin 2^-20 rad). Scaling
/// by 2^-24 therefore leaves room for both products and the translation.
/// Keep the product tails: almost parallel axes can cancel all leading bits.
#[cold]
fn scaled_inverse_component(a: f64, b: f64, x: f64, c: f64, y: f64) -> f64 {
    const SCALE: f64 = (1_u32 << 24) as f64;
    let (left, left_tail) = fs_math::eft::two_prod(b / SCALE, x);
    let (right, right_tail) = fs_math::eft::two_prod(c / SCALE, y);
    let (cross, carry) = fs_math::eft::two_sum(left, right);
    let tail = sum3(carry, left_tail, right_tail);
    if cross == 0.0 && tail == 0.0 {
        // Preserve a subnormal translation even when a / SCALE would vanish.
        return a;
    }
    sum3(a / SCALE, cross, tail) * SCALE
}

/// Compensated three-term sum, pairing unlike signs first to avoid overflow
/// when large contributions cancel to a finite result.
fn sum3(a: f64, b: f64, c: f64) -> f64 {
    let (b, c) = if a.is_sign_negative() == b.is_sign_negative()
        && a.is_sign_negative() != c.is_sign_negative()
    {
        (c, b)
    } else {
        (b, c)
    };
    let first = a + b;
    if !first.is_finite() {
        return first;
    }
    let error = if a.abs() >= b.abs() {
        (a - first) + b
    } else {
        (b - first) + a
    };
    let total = first + c;
    if !total.is_finite() {
        return total;
    }
    let tail = if first.abs() >= c.abs() {
        (first - total) + c
    } else {
        (c - total) + first
    };
    total + (error + tail)
}

impl LieAlgebra for Twist {
    type Dual = Wrench;
    type Operator = Mat6;

    #[inline]
    fn bracket(self, rhs: Self) -> Self {
        #[cfg(feature = "bracket-swap")]
        {
            Self::bracket(rhs, self)
        }
        #[cfg(not(feature = "bracket-swap"))]
        {
            Self::bracket(self, rhs)
        }
    }

    #[inline]
    fn ad(self) -> Mat6 {
        #[cfg(feature = "bracket-swap")]
        {
            let mut m = Self::ad(self);
            for slot in &mut m.m {
                *slot = -*slot;
            }
            m
        }
        #[cfg(not(feature = "bracket-swap"))]
        {
            Self::ad(self)
        }
    }

    #[inline]
    fn coad(self, mu: Wrench) -> Wrench {
        // ad*_xi(pi, ell) = (ad_xi)^T (pi, ell) = (pi x omega + ell x v, ell x omega)
        // with NO minus sign (ADR-MARROW-05).
        // Proof: <ad*_xi(pi, ell), (eta_w, eta_v)>
        //      = (pi x omega + ell x v) . eta_w + (ell x omega) . eta_v
        //      = pi . (omega x eta_w) + ell . (v x eta_w + omega x eta_v)
        //      = <(pi, ell), [xi, eta]>.
        let torque = mu.torque.cross(self.angular) + mu.force.cross(self.linear);
        let force = mu.force.cross(self.angular);
        Wrench::new(torque, force)
    }

    #[inline]
    fn pair(self, mu: Wrench) -> Power {
        Power::new(mu.pairing(self))
    }
}
