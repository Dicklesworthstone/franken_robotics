//! Direct products. The two blocks of a static product may themselves
//! be products. Error indices count leaves in left-to-right order.
//! The model loader can validate a runtime list against a typed product.

use crate::{
    ExtendedOperator, ExtendedTangent, LieAlgebra, LieError, LieGroup, Mat3, Mat6, Se2Tangent,
    So2Tangent, So3Tangent, Twist,
};
use frob_core::qty::Power;

mod dynamic;
pub use dynamic::{
    DynProduct, Factor, FactorDual, FactorKind, FactorOperator, FactorTangent, FromFactors,
};

/// The same type constructor serves for group, algebra, dual and
/// block-diagonal operator. There is no dense matrix allocation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Product<A, B>(pub A, pub B);

/// Apply a Lie operator in a type-safe coordinate order. In particular
/// Mat3 acts on both planar twists and spatial angular velocities.
pub trait ApplyTangent<T> {
    fn apply_to(&self, x: T) -> T;
}

impl ApplyTangent<Twist> for Mat6 {
    fn apply_to(&self, x: Twist) -> Twist {
        self.apply_twist(x)
    }
}
impl ApplyTangent<So3Tangent> for Mat3 {
    fn apply_to(&self, x: So3Tangent) -> So3Tangent {
        So3Tangent::new(self.apply(x.angular))
    }
}
impl ApplyTangent<Se2Tangent> for Mat3 {
    fn apply_to(&self, x: Se2Tangent) -> Se2Tangent {
        x.transformed(*self)
    }
}
impl ApplyTangent<So2Tangent> for f64 {
    fn apply_to(&self, x: So2Tangent) -> So2Tangent {
        So2Tangent(*self * x.0)
    }
}
impl<const N: usize> ApplyTangent<ExtendedTangent<N>> for ExtendedOperator<N> {
    fn apply_to(&self, x: ExtendedTangent<N>) -> ExtendedTangent<N> {
        self.apply(x)
    }
}
impl<A, B, V, W> ApplyTangent<Product<V, W>> for Product<A, B>
where
    A: ApplyTangent<V>,
    B: ApplyTangent<W>,
{
    fn apply_to(&self, x: Product<V, W>) -> Product<V, W> {
        Product(self.0.apply_to(x.0), self.1.apply_to(x.1))
    }
}

impl<A: LieAlgebra, B: LieAlgebra> LieAlgebra for Product<A, B> {
    type Dual = Product<A::Dual, B::Dual>;
    type Operator = Product<A::Operator, B::Operator>;

    fn bracket(self, rhs: Self) -> Self {
        Self(self.0.bracket(rhs.0), self.1.bracket(rhs.1))
    }
    fn ad(self) -> Self::Operator {
        Product(self.0.ad(), self.1.ad())
    }
    fn coad(self, mu: Self::Dual) -> Self::Dual {
        Product(self.0.coad(mu.0), self.1.coad(mu.1))
    }
    fn pair(self, mu: Self::Dual) -> Power {
        self.0.pair(mu.0) + self.1.pair(mu.1)
    }
}

impl<A: LieGroup, B: LieGroup> Product<A, B> {
    fn checked<L, R>(
        left: Result<L, LieError>,
        right: impl FnOnce() -> Result<R, LieError>,
    ) -> Result<Product<L, R>, LieError> {
        let first = left.map_err(|e| e.in_factor(0))?;
        Ok(Product(
            first,
            right().map_err(|e| e.in_factor(A::FACTOR_COUNT))?,
        ))
    }
}

impl<A: LieGroup, B: LieGroup> LieGroup for Product<A, B> {
    type Algebra = Product<A::Algebra, B::Algebra>;
    const DIM: usize = A::DIM + B::DIM;
    const FACTOR_COUNT: usize = A::FACTOR_COUNT + B::FACTOR_COUNT;

    fn identity() -> Self {
        Self(A::identity(), B::identity())
    }
    fn compose(self, rhs: Self) -> Result<Self, LieError> {
        Self::checked(self.0.compose_factor(rhs.0), || {
            self.1.compose_factor(rhs.1)
        })
    }
    fn inverse(self) -> Result<Self, LieError> {
        Self::checked(self.0.inverse(), || self.1.inverse())
    }
    fn exp(x: Self::Algebra) -> Result<Self, LieError> {
        Self::checked(A::exp(x.0), || B::exp(x.1))
    }
    fn log(self) -> Result<Self::Algebra, LieError> {
        Self::checked(self.0.log(), || self.1.log())
    }
    fn dexp(x: Self::Algebra) -> Result<<Self::Algebra as LieAlgebra>::Operator, LieError> {
        Self::checked(A::dexp(x.0), || B::dexp(x.1))
    }
    fn dexp_inv(x: Self::Algebra) -> Result<<Self::Algebra as LieAlgebra>::Operator, LieError> {
        Self::checked(A::dexp_inv(x.0), || B::dexp_inv(x.1))
    }
    fn cay(x: Self::Algebra) -> Result<Self, LieError> {
        Self::checked(A::cay(x.0), || B::cay(x.1))
    }
    fn cay_step(self, velocity: Self::Algebra, h: f64) -> Result<Self, LieError> {
        Self::checked(self.0.cay_step(velocity.0, h), || {
            self.1.cay_step(velocity.1, h)
        })
    }
    fn cay_inv(self) -> Result<Self::Algebra, LieError> {
        Self::checked(self.0.cay_inv(), || self.1.cay_inv())
    }
    fn dcay(x: Self::Algebra) -> Result<<Self::Algebra as LieAlgebra>::Operator, LieError> {
        Self::checked(A::dcay(x.0), || B::dcay(x.1))
    }
    fn dcay_inv(x: Self::Algebra) -> Result<<Self::Algebra as LieAlgebra>::Operator, LieError> {
        Self::checked(A::dcay_inv(x.0), || B::dcay_inv(x.1))
    }
    fn adjoint(self) -> <Self::Algebra as LieAlgebra>::Operator {
        Product(self.0.adjoint(), self.1.adjoint())
    }
}
