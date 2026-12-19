//! One orientation acting on N vectors. For inertial navigation columns
//! 0 and 1 are velocity and position. Remaining columns are landmarks.
//! Only O(N) storage is needed, including for a linearized transformation.

use crate::steps::require_admitted;
use crate::{
    GaError, LieAlgebra, LieError, LieGroup, Mat3, Mat6, Se3, So3, So3Tangent, Twist, Vec3,
};
use frob_core::qty::Power;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExtendedPose<const N: usize> {
    rotation: So3,
    columns: [Vec3; N],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExtendedTangent<const N: usize> {
    pub angular: Vec3,
    pub linear: [Vec3; N],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExtendedDual<const N: usize> {
    pub torque: Vec3,
    pub forces: [Vec3; N],
}

/// Arrowhead matrix: one angular block, a common diagonal block and
/// a separate lower-left block for each vector. Off-diagonal blocks
/// between different vectors are identically zero.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExtendedOperator<const N: usize> {
    pub angular: Mat3,
    pub linear: Mat3,
    pub coupling: [Mat3; N],
}

fn finite(v: Vec3, base: usize) -> Result<(), LieError> {
    if let Some(i) = [v.x, v.y, v.z].iter().position(|a| !a.is_finite()) {
        return Err(GaError::NonFinite {
            context: "extended pose",
            index: base + i,
        }
        .into());
    }
    Ok(())
}

fn finite_columns(columns: &[Vec3]) -> Result<(), LieError> {
    for (i, &column) in columns.iter().enumerate() {
        finite(column, 3 + 3 * i)?;
    }
    Ok(())
}

fn skew(v: Vec3) -> Mat3 {
    So3Tangent::new(v).ad()
}

fn block(m: Mat6, start: usize) -> Mat3 {
    Mat3 {
        m: core::array::from_fn(|i| m.m[start + 6 * (i / 3) + i % 3]),
    }
}

impl<const N: usize> ExtendedOperator<N> {
    #[must_use]
    pub fn apply(&self, v: ExtendedTangent<N>) -> ExtendedTangent<N> {
        ExtendedTangent {
            angular: self.angular.apply(v.angular),
            linear: core::array::from_fn(|i| {
                self.coupling[i].apply(v.angular) + self.linear.apply(v.linear[i])
            }),
        }
    }

    /// Pull back a dual vector. In particular adᵀ is the Lie algebra coad.
    #[must_use]
    pub fn pullback(&self, f: ExtendedDual<N>) -> ExtendedDual<N> {
        let mut torque = self.angular.transpose().apply(f.torque);
        for (q, force) in self.coupling.iter().zip(f.forces) {
            torque = torque + q.transpose().apply(force);
        }
        let r = self.linear.transpose();
        ExtendedDual {
            torque,
            forces: f.forces.map(|v| r.apply(v)),
        }
    }

    // Translation enters each lower-left block independently. Applying
    // the same SE(3) kernel column by column shares every chart condition,
    // small-angle coefficient and inverse-differential convention.
    fn differential(
        x: ExtendedTangent<N>,
        f: fn(Twist) -> Result<Mat6, LieError>,
    ) -> Result<Self, LieError> {
        let column = |v| f(Twist::new(x.angular, v));
        let first = column(x.linear.first().copied().unwrap_or_default())?;
        let mut coupling = [block(first, 18); N];
        for (q, v) in coupling.iter_mut().zip(x.linear).skip(1) {
            *q = block(column(v)?, 18);
        }
        Ok(Self {
            angular: block(first, 0),
            linear: block(first, 21),
            coupling,
        })
    }
}

impl<const N: usize> ExtendedTangent<N> {
    #[must_use]
    pub const fn new(angular: Vec3, linear: [Vec3; N]) -> Self {
        Self { angular, linear }
    }

    fn checked(self) -> Result<Self, LieError> {
        finite(self.angular, 0)?;
        finite_columns(&self.linear)?;
        Ok(self)
    }
}

impl<const N: usize> LieAlgebra for ExtendedTangent<N> {
    type Dual = ExtendedDual<N>;
    type Operator = ExtendedOperator<N>;

    fn bracket(self, rhs: Self) -> Self {
        Self {
            angular: self.angular.cross(rhs.angular),
            linear: core::array::from_fn(|i| {
                self.angular.cross(rhs.linear[i]) - rhs.angular.cross(self.linear[i])
            }),
        }
    }

    fn ad(self) -> Self::Operator {
        let w = skew(self.angular);
        ExtendedOperator {
            angular: w,
            linear: w,
            coupling: self.linear.map(skew),
        }
    }

    fn coad(self, mu: Self::Dual) -> Self::Dual {
        let mut torque = mu.torque.cross(self.angular);
        for (f, v) in mu.forces.into_iter().zip(self.linear) {
            torque = torque + f.cross(v);
        }
        ExtendedDual {
            torque,
            forces: mu.forces.map(|f| f.cross(self.angular)),
        }
    }

    fn pair(self, mu: Self::Dual) -> Power {
        let mut total = mu.torque.dot(self.angular);
        for (f, v) in mu.forces.into_iter().zip(self.linear) {
            total += f.dot(v);
        }
        Power::new(total)
    }
}

impl<const N: usize> ExtendedPose<N> {
    pub fn from_parts(rotation: So3, columns: [Vec3; N]) -> Result<Self, LieError> {
        finite_columns(&columns)?;
        Ok(Self { rotation, columns })
    }

    #[must_use]
    pub const fn rotation(&self) -> So3 {
        self.rotation
    }

    #[must_use]
    pub const fn columns(&self) -> &[Vec3; N] {
        &self.columns
    }

    /// Push forward the momentum by Ad* = Ad(g⁻¹)ᵀ. All moment arms
    /// contribute to a single total torque.
    #[must_use]
    pub fn coadjoint(self, mu: ExtendedDual<N>) -> ExtendedDual<N> {
        let r = self.rotation.matrix();
        let forces = mu.forces.map(|v| r.apply(v));
        let mut torque = r.apply(mu.torque);
        for (x, f) in self.columns.into_iter().zip(forces) {
            torque = torque + x.cross(f);
        }
        ExtendedDual { torque, forces }
    }
}

impl<const N: usize> LieGroup for ExtendedPose<N> {
    type Algebra = ExtendedTangent<N>;
    const DIM: usize = 3 + 3 * N;

    fn identity() -> Self {
        Self {
            rotation: So3::identity(),
            columns: [Vec3::default(); N],
        }
    }

    fn compose(self, rhs: Self) -> Result<Self, LieError> {
        let r = self.rotation.matrix();
        Self::from_parts(
            self.rotation.compose(rhs.rotation)?,
            core::array::from_fn(|i| r.apply(rhs.columns[i]) + self.columns[i]),
        )
    }

    fn inverse(self) -> Result<Self, LieError> {
        let rotation = self.rotation.inverse();
        let r = rotation.matrix();
        Self::from_parts(rotation, self.columns.map(|v| r.apply(v).scale(-1.)))
    }

    fn exp(x: Self::Algebra) -> Result<Self, LieError> {
        // Compute J_l once for all N columns. The host SE(3) block uses
        // parallel/perpendicular projections away from the origin, retaining
        // the small transverse displacement at a nearly complete revolution.
        // The equivalent I + a Ω + b Ω² form loses it by cancellation.
        let jacobian = Se3::left_jacobian(Twist::new(x.angular, Vec3::default()))?;
        let v = block(jacobian.matrix, 0);
        Self::from_parts(
            So3::exp(So3Tangent::new(x.angular))?,
            x.linear.map(|u| v.apply(u)),
        )
    }

    fn log(self) -> Result<Self::Algebra, LieError> {
        let omega = <So3 as LieGroup>::log(self.rotation)?;
        let v = fs_ga::so3_left_jacobian_inverse(omega)?;
        ExtendedTangent::new(omega.angular, self.columns.map(|x| v.apply(x))).checked()
    }

    fn dexp(x: Self::Algebra) -> Result<ExtendedOperator<N>, LieError> {
        ExtendedOperator::differential(x, <Se3 as LieGroup>::dexp)
    }

    fn dexp_inv(x: Self::Algebra) -> Result<ExtendedOperator<N>, LieError> {
        ExtendedOperator::differential(x, <Se3 as LieGroup>::dexp_inv)
    }

    fn cay(x: Self::Algebra) -> Result<Self, LieError> {
        let rotation = <So3 as LieGroup>::cay(So3Tangent::new(x.angular))?;
        Self::from_parts(
            rotation,
            x.linear
                .map(|v| crate::se3::cayley_translation(rotation, v)),
        )
    }

    fn cay_step(self, velocity: Self::Algebra, h: f64) -> Result<Self, LieError> {
        velocity.checked()?;
        require_admitted(velocity.angular, h)?;
        if h == 0. {
            return Ok(self);
        }
        self.compose(Self::cay(ExtendedTangent::new(
            velocity.angular.scale(h),
            velocity.linear.map(|u| u.scale(h)),
        ))?)
    }

    fn cay_inv(self) -> Result<Self::Algebra, LieError> {
        let omega = <So3 as LieGroup>::cay_inv(self.rotation)?.angular;
        let half = omega.scale(0.5);
        ExtendedTangent::new(omega, self.columns.map(|v| v - half.cross(v))).checked()
    }

    fn dcay(x: Self::Algebra) -> Result<ExtendedOperator<N>, LieError> {
        ExtendedOperator::differential(x, <Se3 as LieGroup>::dcay)
    }

    fn dcay_inv(x: Self::Algebra) -> Result<ExtendedOperator<N>, LieError> {
        ExtendedOperator::differential(x, <Se3 as LieGroup>::dcay_inv)
    }

    fn adjoint(self) -> ExtendedOperator<N> {
        let r = self.rotation.matrix();
        ExtendedOperator {
            angular: r,
            linear: r,
            coupling: self.columns.map(|x| skew(x).compose(r)),
        }
    }
}
