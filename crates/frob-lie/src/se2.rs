//! The planar subgroup in angular-first coordinates. Unlike a joint, a
//! rigid frame has no distinguished winding, including at the negative ray.

use crate::{
    GaError, LieAlgebra, LieError, LieGroup, Mat3, Mat6, Se3, So2, So2Tangent, So3Tangent, Twist,
    Vec3, reference, steps::require_admitted,
};
use frob_core::qty::Power;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Se2 {
    z: [f64; 2],
    p: [f64; 2],
}

/// Angular velocity about z and body velocity along x and y.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Se2Tangent {
    pub angular: f64,
    pub linear: [f64; 2],
}

/// Torque about z and force in the plane, both in the same frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Se2Wrench {
    pub torque: f64,
    pub force: [f64; 2],
}

fn finite<const N: usize>(values: [f64; N]) -> Result<[f64; N], LieError> {
    if let Some(index) = values.iter().position(|v| !v.is_finite()) {
        Err(GaError::NonFinite {
            context: "SE(2)",
            index,
        }
        .into())
    } else {
        Ok(values)
    }
}

fn cross(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

/// A planar translation v contributes −J v to the first column of ad.
pub(crate) fn ad_column([x, y]: [f64; 2]) -> [f64; 2] {
    [y, -x]
}

impl Se2Tangent {
    #[must_use]
    pub const fn new(angular: f64, linear: [f64; 2]) -> Self {
        Self { angular, linear }
    }

    #[must_use]
    pub fn transformed(self, op: Mat3) -> Self {
        let v = op.apply(Vec3::new(self.angular, self.linear[0], self.linear[1]));
        Self::new(v.x, [v.y, v.z])
    }

    fn checked(self) -> Result<Self, LieError> {
        finite([self.angular, self.linear[0], self.linear[1]])?;
        Ok(self)
    }

    fn embedded(self) -> Twist {
        Twist::new(
            Vec3::new(0., 0., self.angular),
            Vec3::new(self.linear[0], self.linear[1], 0.),
        )
    }
}

impl LieAlgebra for Se2Tangent {
    type Dual = Se2Wrench;
    type Operator = Mat3;

    fn bracket(self, rhs: Self) -> Self {
        let [x, y] = self.linear;
        let [u, v] = rhs.linear;
        Self::new(
            0.,
            [
                rhs.angular * y - self.angular * v,
                self.angular * u - rhs.angular * x,
            ],
        )
    }

    fn ad(self) -> Mat3 {
        let [a, b] = ad_column(self.linear);
        Mat3 {
            m: [0., 0., 0., a, 0., -self.angular, b, self.angular, 0.],
        }
    }

    fn coad(self, mu: Self::Dual) -> Self::Dual {
        Se2Wrench {
            torque: cross(mu.force, self.linear),
            force: ad_column(mu.force).map(|v| v * self.angular),
        }
    }

    fn pair(self, mu: Self::Dual) -> Power {
        Power::new(
            self.angular * mu.torque + self.linear[0] * mu.force[0] + self.linear[1] * mu.force[1],
        )
    }
}

// Restrict the closed-form matrix functions to (ω_z, v_x, v_y).
// This invariant subspace is closed under bracket and both retractions.
// In particular X³ = −ω² X, so the restriction of dexp is exactly
// I − B X + C X². Its small-angle numerics are shared with SE(3).
fn planar(op: Mat6) -> Mat3 {
    const I: [usize; 3] = [2, 3, 4];
    Mat3 {
        m: core::array::from_fn(|k| op.m[6 * I[k / 3] + I[k % 3]]),
    }
}

fn differential(x: Se2Tangent, column: [f64; 2]) -> Result<Mat3, LieError> {
    // Recover v = J column for the shared translation-linear coupling.
    let v = [-column[1], column[0]];
    <Se3 as LieGroup>::dexp(Se2Tangent::new(x.angular, v).embedded()).map(planar)
}

impl Se2 {
    /// Project away the joint winding when a rotation becomes an orientation.
    pub fn from_parts(rotation: So2, translation: [f64; 2]) -> Result<Self, LieError> {
        Ok(Self {
            z: [rotation.cos(), rotation.sin()],
            p: finite(translation)?,
        })
    }

    #[must_use]
    pub const fn unit_complex(self) -> [f64; 2] {
        self.z
    }

    pub fn rotation(self) -> Result<So2, LieError> {
        So2::try_from_unit_complex(self.z[0], self.z[1], 0)
    }

    #[must_use]
    pub const fn translation(self) -> [f64; 2] {
        self.p
    }

    pub fn transform_point(self, v: [f64; 2]) -> Result<[f64; 2], LieError> {
        let [x, y] = self.rotation()?.rotate_vec2(v)?;
        finite([x + self.p[0], y + self.p[1]])
    }

    pub fn coadjoint(self, mu: Se2Wrench) -> Result<Se2Wrench, LieError> {
        let force = self.rotation()?.rotate_vec2(mu.force)?;
        let [torque] = finite([mu.torque + cross(self.p, force)])?;
        Ok(Se2Wrench { torque, force })
    }

    /// Apply a single caller-scoped control to the production coupling.
    #[cfg(feature = "testkit")]
    pub fn dexp_with_ops(x: Se2Tangent, ops: crate::testkit::Ops) -> Result<Mat3, LieError> {
        differential(x, (ops.se2_column)(x.linear))
    }
}

impl LieGroup for Se2 {
    type Algebra = Se2Tangent;
    const DIM: usize = 3;

    fn identity() -> Self {
        Self {
            z: [1., 0.],
            p: [0.; 2],
        }
    }

    fn compose(self, rhs: Self) -> Result<Self, LieError> {
        Self::from_parts(
            self.rotation()?.compose(rhs.rotation()?)?,
            self.transform_point(rhs.p)?,
        )
    }

    fn inverse(self) -> Result<Self, LieError> {
        let z = self.rotation()?.inverse()?;
        Self::from_parts(z, z.rotate_vec2(self.p.map(|p| -p))?)
    }

    fn exp(x: Se2Tangent) -> Result<Self, LieError> {
        let x = x.checked()?;
        // The z-axis restriction gives V v, including the limiting chord v.
        let (_, [u, v, _]) = reference::se3_exp(x.embedded().to_array());
        Self::from_parts(So2::from_angle(x.angular)?, [u, v])
    }

    fn log(self) -> Result<Se2Tangent, LieError> {
        let omega = self.rotation()?.log()?.0;
        let inv = fs_ga::so3_left_jacobian_inverse(So3Tangent::new(Vec3::new(0., 0., omega)))?;
        let v = inv.apply(Vec3::new(self.p[0], self.p[1], 0.));
        Se2Tangent::new(omega, [v.x, v.y]).checked()
    }

    fn dexp(x: Se2Tangent) -> Result<Mat3, LieError> {
        differential(x, ad_column(x.linear))
    }

    fn dexp_inv(x: Se2Tangent) -> Result<Mat3, LieError> {
        <Se3 as LieGroup>::dexp_inv(x.embedded()).map(planar)
    }

    fn cay(x: Se2Tangent) -> Result<Self, LieError> {
        let x = x.checked()?;
        let (_, [u, v, _]) = reference::se3_cay(x.embedded().to_array());
        Self::from_parts(So2::cay(So2Tangent(x.angular))?, [u, v])
    }

    fn cay_step(self, velocity: Se2Tangent, h: f64) -> Result<Self, LieError> {
        let x = velocity.checked()?;
        require_admitted(x.embedded().angular, h)?;
        if h == 0. {
            return Ok(self);
        }
        self.compose(Self::cay(Se2Tangent::new(
            x.angular * h,
            x.linear.map(|v| v * h),
        ))?)
    }

    fn cay_inv(self) -> Result<Se2Tangent, LieError> {
        let omega = self.rotation()?.cay_inv()?.0;
        let [x, y] = self.p;
        let half = omega * 0.5;
        Se2Tangent::new(omega, [x + half * y, y - half * x]).checked()
    }

    fn dcay(x: Se2Tangent) -> Result<Mat3, LieError> {
        <Se3 as LieGroup>::dcay(x.embedded()).map(planar)
    }

    fn dcay_inv(x: Se2Tangent) -> Result<Mat3, LieError> {
        <Se3 as LieGroup>::dcay_inv(x.embedded()).map(planar)
    }

    fn adjoint(self) -> Mat3 {
        let [c, s] = self.z;
        let [x, y] = self.p;
        Mat3 {
            m: [1., 0., 0., y, c, -s, -x, s, c],
        }
    }
}
