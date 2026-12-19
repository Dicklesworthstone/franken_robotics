//! Runtime products for heterogeneous joint lists. A model carries its
//! concrete sequence of factors, so an operation can validate shape even
//! when two distinct factor types have the same dimension.

use super::{ApplyTangent, Product};
use crate::{
    FactorFailure, LieAlgebra, LieError, LieGroup, Mat3, Mat6, Se2, Se2Tangent, Se2Wrench, Se3,
    Se3Ops, So2, So2Tangent, So3, So3Tangent, Twist, Vec3, Wrench,
};
use frob_core::qty::Power;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactorKind {
    So2,
    So3,
    Se2,
    Se3,
}

impl FactorKind {
    #[must_use]
    pub const fn dim(self) -> usize {
        match self {
            Self::So2 => So2::DIM,
            Self::So3 => So3::DIM,
            Self::Se2 => Se2::DIM,
            Self::Se3 => Se3::DIM,
        }
    }
    #[must_use]
    pub fn identity(self) -> Factor {
        match self {
            Self::So2 => Factor::So2(So2::identity()),
            Self::So3 => Factor::So3(So3::identity()),
            Self::Se2 => Factor::Se2(Se2::identity()),
            Self::Se3 => Factor::Se3(Se3::identity()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Factor {
    So2(So2),
    So3(So3),
    Se2(Se2),
    Se3(Se3),
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FactorTangent {
    So2(So2Tangent),
    So3(So3Tangent),
    Se2(Se2Tangent),
    Se3(Twist),
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FactorDual {
    So2(f64),
    So3(Vec3),
    Se2(Se2Wrench),
    Se3(Wrench),
}
#[derive(Debug, Clone, PartialEq)]
pub enum FactorOperator {
    So2(f64),
    So3(Mat3),
    Se2(Mat3),
    Se3(Box<Mat6>),
}

macro_rules! kind {
    ($name:ident) => {
        impl $name {
            #[must_use]
            pub const fn kind(&self) -> FactorKind {
                match self {
                    Self::So2(_) => FactorKind::So2,
                    Self::So3(_) => FactorKind::So3,
                    Self::Se2(_) => FactorKind::Se2,
                    Self::Se3(_) => FactorKind::Se3,
                }
            }
        }
    };
}
kind!(Factor);
kind!(FactorTangent);
kind!(FactorDual);
kind!(FactorOperator);

fn shape(index: usize, expected: Option<FactorKind>, actual: Option<FactorKind>) -> LieError {
    LieError::Component {
        index,
        cause: FactorFailure::Shape { expected, actual },
    }
}

/// Decode the entire factor sequence, retaining nesting and encounter order.
pub trait FromFactors: LieGroup {
    fn from_factors(factors: &[Factor]) -> Result<Self, LieError>;
}
macro_rules! leaf {
    ($group:ident) => {
        impl FromFactors for $group {
            fn from_factors(factors: &[Factor]) -> Result<Self, LieError> {
                match factors {
                    [Factor::$group(value)] => Ok(*value),
                    [Factor::$group(_), next, ..] => Err(shape(1, None, Some(next.kind()))),
                    _ => Err(shape(
                        0,
                        Some(FactorKind::$group),
                        factors.first().map(Factor::kind),
                    )),
                }
            }
        }
    };
}
leaf!(So2);
leaf!(So3);
leaf!(Se2);
leaf!(Se3);

impl<A: FromFactors, B: FromFactors> FromFactors for Product<A, B> {
    fn from_factors(factors: &[Factor]) -> Result<Self, LieError> {
        let (left, right) = factors.split_at(A::FACTOR_COUNT.min(factors.len()));
        Self::checked(A::from_factors(left), || B::from_factors(right))
    }
}

/// A host list with a runtime dimension. Unlike the fixed-shape Product,
/// it has no single constant dimension or shape-independent identity.
#[derive(Debug, Clone, PartialEq)]
pub struct DynProduct<T = Factor>(Vec<T>);

impl<T> DynProduct<T> {
    #[must_use]
    pub fn new(factors: Vec<T>) -> Self {
        Self(factors)
    }

    #[must_use]
    pub fn factors(&self) -> &[T] {
        &self.0
    }

    fn map<U>(&self, f: impl Fn(&T) -> Result<U, LieError>) -> Result<DynProduct<U>, LieError> {
        self.0
            .iter()
            .enumerate()
            .map(|(i, v)| f(v).map_err(|e| e.in_factor(i)))
            .collect::<Result<Vec<_>, _>>()
            .map(DynProduct)
    }

    // Check arity at the actual first missing element. Earlier kind
    // mismatches or physical refusals take precedence over a later missing
    // factor. A zip alone would silently drop the trailing factors.
    fn zip<U, V>(
        &self,
        rhs: &DynProduct<U>,
        left: fn(&T) -> FactorKind,
        right: fn(&U) -> FactorKind,
        f: impl Fn(&T, &U) -> Result<V, LieError>,
    ) -> Result<DynProduct<V>, LieError> {
        let n = self.0.len().min(rhs.0.len());
        let mut out = Vec::with_capacity(n);
        for (i, (a, b)) in self.0.iter().zip(&rhs.0).enumerate() {
            out.push(f(a, b).map_err(|e| e.in_factor(i))?);
        }
        if self.0.len() != rhs.0.len() {
            return Err(shape(n, self.0.get(n).map(left), rhs.0.get(n).map(right)));
        }
        Ok(DynProduct(out))
    }
}

macro_rules! unary {
    ($self:expr, $src:ident, $output:ident, $op:ident) => {
        $self.map(|v| match *v {
            $src::So2(x) => <So2 as LieGroup>::$op(x).map($output::So2),
            $src::So3(x) => <So3 as LieGroup>::$op(x).map($output::So3),
            $src::Se2(x) => <Se2 as LieGroup>::$op(x).map($output::Se2),
            $src::Se3(x) => <Se3 as LieGroup>::$op(x).map($output::Se3),
        })
    };
}

macro_rules! differential {
    ($x:expr, $op:ident) => {
        $x.map(|v| {
            Ok(match *v {
                FactorTangent::So2(x) => FactorOperator::So2(<So2 as LieGroup>::$op(x)?),
                FactorTangent::So3(x) => FactorOperator::So3(<So3 as LieGroup>::$op(x)?),
                FactorTangent::Se2(x) => FactorOperator::Se2(<Se2 as LieGroup>::$op(x)?),
                FactorTangent::Se3(x) => FactorOperator::Se3(Box::new(<Se3 as LieGroup>::$op(x)?)),
            })
        })
    };
}

macro_rules! binary {
    ($x:expr, $y:expr, $a:ident, $b:ident, $out:ident, $op:ident $(, $h:expr)?) => {
        $x.zip($y, $a::kind, $b::kind, |x, y| match (*x, *y) {
            ($a::So2(x), $b::So2(y)) => <So2 as LieGroup>::$op(x,y $(,$h)?).map($out::So2),
            ($a::So3(x), $b::So3(y)) => <So3 as LieGroup>::$op(x,y $(,$h)?).map($out::So3),
            ($a::Se2(x), $b::Se2(y)) => <Se2 as LieGroup>::$op(x,y $(,$h)?).map($out::Se2),
            ($a::Se3(x), $b::Se3(y)) => <Se3 as LieGroup>::$op(x,y $(,$h)?).map($out::Se3),
            _ => Err(shape(0, Some(x.kind()), Some(y.kind()))),
        })
    };
}

impl DynProduct {
    #[must_use]
    pub fn identity(kinds: &[FactorKind]) -> Self {
        Self(kinds.iter().map(|k| k.identity()).collect())
    }
    #[must_use]
    pub fn dim(&self) -> usize {
        self.0.iter().map(|g| g.kind().dim()).sum()
    }
    pub fn typed<G: FromFactors>(&self) -> Result<G, LieError> {
        G::from_factors(&self.0)
    }
    pub fn compose(&self, rhs: &Self) -> Result<Self, LieError> {
        binary!(self, rhs, Factor, Factor, Factor, compose_factor)
    }
    pub fn inverse(&self) -> Result<Self, LieError> {
        unary!(self, Factor, Factor, inverse)
    }
    pub fn exp(x: &DynProduct<FactorTangent>) -> Result<Self, LieError> {
        unary!(x, FactorTangent, Factor, exp)
    }
    pub fn log(&self) -> Result<DynProduct<FactorTangent>, LieError> {
        unary!(self, Factor, FactorTangent, log)
    }
    pub fn cay(x: &DynProduct<FactorTangent>) -> Result<Self, LieError> {
        unary!(x, FactorTangent, Factor, cay)
    }
    pub fn cay_step(&self, x: &DynProduct<FactorTangent>, h: f64) -> Result<Self, LieError> {
        binary!(self, x, Factor, FactorTangent, Factor, cay_step, h)
    }
    pub fn cay_inv(&self) -> Result<DynProduct<FactorTangent>, LieError> {
        unary!(self, Factor, FactorTangent, cay_inv)
    }
    pub fn dexp(x: &DynProduct<FactorTangent>) -> Result<DynProduct<FactorOperator>, LieError> {
        differential!(x, dexp)
    }
    pub fn dexp_inv(x: &DynProduct<FactorTangent>) -> Result<DynProduct<FactorOperator>, LieError> {
        differential!(x, dexp_inv)
    }
    pub fn dcay(x: &DynProduct<FactorTangent>) -> Result<DynProduct<FactorOperator>, LieError> {
        differential!(x, dcay)
    }
    pub fn dcay_inv(x: &DynProduct<FactorTangent>) -> Result<DynProduct<FactorOperator>, LieError> {
        differential!(x, dcay_inv)
    }
    #[must_use]
    pub fn adjoint(&self) -> DynProduct<FactorOperator> {
        DynProduct(
            self.0
                .iter()
                .map(|g| match *g {
                    Factor::So2(g) => FactorOperator::So2(g.adjoint()),
                    Factor::So3(g) => FactorOperator::So3(g.adjoint()),
                    Factor::Se2(g) => FactorOperator::Se2(g.adjoint()),
                    Factor::Se3(g) => FactorOperator::Se3(Box::new(LieGroup::adjoint(g))),
                })
                .collect(),
        )
    }
    pub fn coadjoint(
        &self,
        mu: &DynProduct<FactorDual>,
    ) -> Result<DynProduct<FactorDual>, LieError> {
        self.zip(mu, Factor::kind, FactorDual::kind, |a, b| {
            Ok(match (*a, *b) {
                (Factor::So2(_), FactorDual::So2(f)) => FactorDual::So2(f),
                (Factor::So3(g), FactorDual::So3(f)) => FactorDual::So3(g.rotate(f)?),
                (Factor::Se2(g), FactorDual::Se2(f)) => FactorDual::Se2(g.coadjoint(f)?),
                (Factor::Se3(g), FactorDual::Se3(f)) => FactorDual::Se3(g.coadjoint_wrench(f)),
                _ => return Err(shape(0, Some(a.kind()), Some(b.kind()))),
            })
        })
    }
}

impl DynProduct<FactorOperator> {
    pub fn apply(
        &self,
        v: &DynProduct<FactorTangent>,
    ) -> Result<DynProduct<FactorTangent>, LieError> {
        self.zip(v, FactorOperator::kind, FactorTangent::kind, |a, b| {
            Ok(match (a, *b) {
                (FactorOperator::So2(op), FactorTangent::So2(v)) => {
                    FactorTangent::So2(op.apply_to(v))
                }
                (FactorOperator::So3(op), FactorTangent::So3(v)) => {
                    FactorTangent::So3(op.apply_to(v))
                }
                (FactorOperator::Se2(op), FactorTangent::Se2(v)) => {
                    FactorTangent::Se2(op.apply_to(v))
                }
                (FactorOperator::Se3(op), FactorTangent::Se3(v)) => {
                    FactorTangent::Se3(op.apply_to(v))
                }
                _ => return Err(shape(0, Some(a.kind()), Some(b.kind()))),
            })
        })
    }
}

impl DynProduct<FactorTangent> {
    #[must_use]
    pub fn ad(&self) -> DynProduct<FactorOperator> {
        DynProduct(
            self.0
                .iter()
                .map(|v| match *v {
                    FactorTangent::So2(v) => FactorOperator::So2(v.ad()),
                    FactorTangent::So3(v) => FactorOperator::So3(v.ad()),
                    FactorTangent::Se2(v) => FactorOperator::Se2(v.ad()),
                    FactorTangent::Se3(v) => FactorOperator::Se3(Box::new(LieAlgebra::ad(v))),
                })
                .collect(),
        )
    }

    pub fn bracket(&self, rhs: &Self) -> Result<Self, LieError> {
        use FactorTangent::*;
        self.zip(rhs, FactorTangent::kind, FactorTangent::kind, |a, b| {
            Ok(match (*a, *b) {
                (So2(x), So2(y)) => So2(x.bracket(y)),
                (So3(x), So3(y)) => So3(x.bracket(y)),
                (Se2(x), Se2(y)) => Se2(x.bracket(y)),
                (Se3(x), Se3(y)) => Se3(LieAlgebra::bracket(x, y)),
                _ => return Err(shape(0, Some(a.kind()), Some(b.kind()))),
            })
        })
    }

    pub fn coad(&self, mu: &DynProduct<FactorDual>) -> Result<DynProduct<FactorDual>, LieError> {
        self.zip(mu, FactorTangent::kind, FactorDual::kind, |a, b| {
            Ok(match (*a, *b) {
                (FactorTangent::So2(x), FactorDual::So2(y)) => FactorDual::So2(x.coad(y)),
                (FactorTangent::So3(x), FactorDual::So3(y)) => FactorDual::So3(x.coad(y)),
                (FactorTangent::Se2(x), FactorDual::Se2(y)) => FactorDual::Se2(x.coad(y)),
                (FactorTangent::Se3(x), FactorDual::Se3(y)) => FactorDual::Se3(x.coad(y)),
                _ => return Err(shape(0, Some(a.kind()), Some(b.kind()))),
            })
        })
    }

    pub fn pair(&self, mu: &DynProduct<FactorDual>) -> Result<Power, LieError> {
        let terms = self.zip(mu, FactorTangent::kind, FactorDual::kind, |a, b| {
            Ok(match (*a, *b) {
                (FactorTangent::So2(x), FactorDual::So2(y)) => x.pair(y),
                (FactorTangent::So3(x), FactorDual::So3(y)) => x.pair(y),
                (FactorTangent::Se2(x), FactorDual::Se2(y)) => x.pair(y),
                (FactorTangent::Se3(x), FactorDual::Se3(y)) => x.pair(y),
                _ => return Err(shape(0, Some(a.kind()), Some(b.kind()))),
            })
        })?;
        Ok(terms.0.into_iter().fold(Power::new(0.), |a, b| a + b))
    }
}
