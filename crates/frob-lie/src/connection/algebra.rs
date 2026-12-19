//! Scalar-generic coordinates for differentiation of a connection.
//! A connection on a product or extended pose keeps the same factor or
//! column order as the host algebra. No additional pose storage is used.

use crate::{
    ExtendedTangent, LieAlgebra, Product, Se2Tangent, So2Tangent, So3Tangent, Twist, Vec3,
};
use fs_ad::Real;

/// Vector-space operations needed in addition to the host Lie bracket.
/// Implement this for a new group's algebra to use it with a connection.
pub trait ConnectionAlgebra: LieAlgebra {
    /// A single component of the one-form, with real or dual coordinates.
    type Coordinates<S: Real>;

    /// Extract a primal or one directional derivative from each coordinate.
    fn project<S: Real>(x: &Self::Coordinates<S>, component: impl Fn(S) -> f64 + Copy) -> Self;

    /// Return `self + coefficient * rhs`.
    #[must_use]
    fn add_scaled(self, rhs: Self, coefficient: f64) -> Self;

    #[must_use]
    fn scaled(self, coefficient: f64) -> Self;

    fn is_finite(self) -> bool;
}

fn xyz([x, y, z]: [f64; 3]) -> Vec3 {
    Vec3::new(x, y, z)
}

fn finite(x: Vec3) -> bool {
    x.x.is_finite() && x.y.is_finite() && x.z.is_finite()
}

impl ConnectionAlgebra for So2Tangent {
    type Coordinates<S: Real> = [S; 1];

    fn project<S: Real>(x: &[S; 1], f: impl Fn(S) -> f64 + Copy) -> Self {
        Self(f(x[0]))
    }
    fn add_scaled(self, rhs: Self, k: f64) -> Self {
        Self(self.0 + k * rhs.0)
    }
    fn scaled(self, k: f64) -> Self {
        Self(k * self.0)
    }
    fn is_finite(self) -> bool {
        self.0.is_finite()
    }
}

impl ConnectionAlgebra for So3Tangent {
    type Coordinates<S: Real> = [S; 3];

    fn project<S: Real>(x: &[S; 3], f: impl Fn(S) -> f64 + Copy) -> Self {
        Self::new(xyz(x.map(f)))
    }
    fn add_scaled(self, rhs: Self, k: f64) -> Self {
        Self::new(self.angular + rhs.angular.scale(k))
    }
    fn scaled(self, k: f64) -> Self {
        Self::new(self.angular.scale(k))
    }
    fn is_finite(self) -> bool {
        finite(self.angular)
    }
}

impl ConnectionAlgebra for Se2Tangent {
    type Coordinates<S: Real> = [S; 3];

    fn project<S: Real>(x: &[S; 3], f: impl Fn(S) -> f64 + Copy) -> Self {
        let [w, a, b] = x.map(f);
        Self::new(w, [a, b])
    }
    fn add_scaled(self, rhs: Self, k: f64) -> Self {
        Self::new(
            self.angular + k * rhs.angular,
            core::array::from_fn(|i| self.linear[i] + k * rhs.linear[i]),
        )
    }
    fn scaled(self, k: f64) -> Self {
        Self::new(k * self.angular, self.linear.map(|x| k * x))
    }
    fn is_finite(self) -> bool {
        self.angular.is_finite() && self.linear.into_iter().all(f64::is_finite)
    }
}

impl ConnectionAlgebra for Twist {
    type Coordinates<S: Real> = [S; 6];

    fn project<S: Real>(x: &[S; 6], f: impl Fn(S) -> f64 + Copy) -> Self {
        let [a, b, c, d, e, g] = x.map(f);
        Self::new(Vec3::new(a, b, c), Vec3::new(d, e, g))
    }
    fn add_scaled(self, rhs: Self, k: f64) -> Self {
        Self::new(
            self.angular + rhs.angular.scale(k),
            self.linear + rhs.linear.scale(k),
        )
    }
    fn scaled(self, k: f64) -> Self {
        Self::new(self.angular.scale(k), self.linear.scale(k))
    }
    fn is_finite(self) -> bool {
        finite(self.angular) && finite(self.linear)
    }
}

impl<const N: usize> ConnectionAlgebra for ExtendedTangent<N> {
    type Coordinates<S: Real> = ([S; 3], [[S; 3]; N]);

    fn project<S: Real>(x: &Self::Coordinates<S>, f: impl Fn(S) -> f64 + Copy) -> Self {
        Self::new(xyz(x.0.map(f)), x.1.map(|v| xyz(v.map(f))))
    }
    fn add_scaled(self, rhs: Self, k: f64) -> Self {
        Self::new(
            self.angular + rhs.angular.scale(k),
            core::array::from_fn(|i| self.linear[i] + rhs.linear[i].scale(k)),
        )
    }
    fn scaled(self, k: f64) -> Self {
        Self::new(self.angular.scale(k), self.linear.map(|x| x.scale(k)))
    }
    fn is_finite(self) -> bool {
        finite(self.angular) && self.linear.into_iter().all(finite)
    }
}

impl<A: ConnectionAlgebra, B: ConnectionAlgebra> ConnectionAlgebra for Product<A, B> {
    type Coordinates<S: Real> = (A::Coordinates<S>, B::Coordinates<S>);

    fn project<S: Real>(x: &Self::Coordinates<S>, f: impl Fn(S) -> f64 + Copy) -> Self {
        Self(A::project(&x.0, f), B::project(&x.1, f))
    }
    fn add_scaled(self, rhs: Self, k: f64) -> Self {
        Self(self.0.add_scaled(rhs.0, k), self.1.add_scaled(rhs.1, k))
    }
    fn scaled(self, k: f64) -> Self {
        Self(self.0.scaled(k), self.1.scaled(k))
    }
    fn is_finite(self) -> bool {
        self.0.is_finite() && self.1.is_finite()
    }
}
