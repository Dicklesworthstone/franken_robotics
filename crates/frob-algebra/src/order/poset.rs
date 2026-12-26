//! Partial orders. Only an order with a distinguished least element can
//! start a Kleene chain.

/// Largest carrier accepted by the explicit relation constructor.
pub const MAX_FINITE_ORDER: usize = 4096;

/// Coordinates and relation witnesses use zero-based indices.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OrderError {
    Capacity { requested: usize, limit: usize },
    NotReflexive { a: usize },
    NotAntisymmetric { a: usize, b: usize },
    NotTransitive { a: usize, b: usize, c: usize },
    OutsideDomain,
    InvalidContraction,
    Arithmetic(frob_core::exact::Error),
}

/// A reflexive, antisymmetric, transitive relation. Equality must agree
/// with mutual comparison. Incomparable elements compare false both ways.
pub trait Poset {
    type Elem: Clone + Eq;

    fn leq(&self, a: &Self::Elem, b: &Self::Elem) -> bool;

    /// Test membership of a value whose type may be wider than the carrier.
    fn contains(&self, _: &Self::Elem) -> bool {
        true
    }

    /// Return Some(d) only for a product of d chains whose element
    /// `Ord` is the corresponding ascending lexicographic order. This
    /// permits a linear scan of a sorted two-resource frontier.
    fn lexicographic_chains(&self) -> Option<usize> {
        None
    }

    /// The first offending top-level coordinate, or zero for a scalar.
    fn first_exceeding_component(&self, a: &Self::Elem, b: &Self::Elem) -> Option<usize> {
        (!self.leq(a, b)).then_some(0)
    }
}

pub trait Bounded: Poset {
    fn bottom(&self) -> Self::Elem;
}

/// Natural total order on values at or above the supplied lower endpoint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chain<T>(pub T);

impl<T: Ord + Clone> Poset for Chain<T> {
    type Elem = T;

    fn leq(&self, a: &T, b: &T) -> bool {
        self.contains(a) && a <= b
    }

    fn contains(&self, a: &T) -> bool {
        a >= &self.0
    }

    fn lexicographic_chains(&self) -> Option<usize> {
        Some(1)
    }
}

impl<T: Ord + Clone> Bounded for Chain<T> {
    fn bottom(&self) -> T {
        self.0.clone()
    }
}

/// Reverse the relation while preserving the carrier.
#[derive(Clone, Copy, Debug)]
pub struct Opposite<P>(pub P);

impl<P: Poset> Poset for Opposite<P> {
    type Elem = P::Elem;

    fn leq(&self, a: &Self::Elem, b: &Self::Elem) -> bool {
        self.0.leq(b, a)
    }

    fn contains(&self, a: &Self::Elem) -> bool {
        self.0.contains(a)
    }

    fn first_exceeding_component(&self, a: &Self::Elem, b: &Self::Elem) -> Option<usize> {
        self.0.first_exceeding_component(b, a)
    }
}

/// Cartesian product, with componentwise comparison even when the
/// underlying tuple has a lexicographic `Ord` implementation.
#[derive(Clone, Copy, Debug)]
pub struct Product<P, Q>(pub P, pub Q);

impl<P: Poset, Q: Poset> Poset for Product<P, Q> {
    type Elem = (P::Elem, Q::Elem);

    fn leq(&self, a: &Self::Elem, b: &Self::Elem) -> bool {
        self.0.leq(&a.0, &b.0) && self.1.leq(&a.1, &b.1)
    }

    fn contains(&self, a: &Self::Elem) -> bool {
        self.0.contains(&a.0) && self.1.contains(&a.1)
    }

    fn lexicographic_chains(&self) -> Option<usize> {
        self.0
            .lexicographic_chains()?
            .checked_add(self.1.lexicographic_chains()?)
    }

    fn first_exceeding_component(&self, a: &Self::Elem, b: &Self::Elem) -> Option<usize> {
        if self.0.leq(&a.0, &b.0) {
            (!self.1.leq(&a.1, &b.1)).then_some(1)
        } else {
            Some(0)
        }
    }
}

impl<P: Bounded, Q: Bounded> Bounded for Product<P, Q> {
    fn bottom(&self) -> Self::Elem {
        (self.0.bottom(), self.1.bottom())
    }
}

/// A fixed number of coordinates. A short vector is never a prefix match.
#[derive(Clone, Debug)]
pub struct ProductN<P>(pub Vec<P>);

impl<P: Poset> Poset for ProductN<P> {
    type Elem = Vec<P::Elem>;

    fn leq(&self, a: &Self::Elem, b: &Self::Elem) -> bool {
        self.first_exceeding_component(a, b).is_none()
    }

    fn contains(&self, a: &Self::Elem) -> bool {
        a.len() == self.0.len() && self.0.iter().zip(a).all(|(p, x)| p.contains(x))
    }

    fn lexicographic_chains(&self) -> Option<usize> {
        self.0
            .iter()
            .try_fold(0_usize, |n, p| n.checked_add(p.lexicographic_chains()?))
    }

    fn first_exceeding_component(&self, a: &Self::Elem, b: &Self::Elem) -> Option<usize> {
        self.0
            .iter()
            .zip(a)
            .zip(b)
            .position(|((p, x), y)| !p.leq(x, y))
            .or_else(|| {
                (a.len() != self.0.len() || b.len() != self.0.len())
                    .then_some(a.len().min(b.len()).min(self.0.len()))
            })
    }
}

impl<P: Bounded> Bounded for ProductN<P> {
    fn bottom(&self) -> Self::Elem {
        self.0.iter().map(Bounded::bottom).collect()
    }
}

/// An explicit poset on `0..n`. Each row is the packed principal up-set
/// of one element. The largest relation takes 2 MiB of packed bits.
#[derive(Clone, Debug)]
pub struct FiniteOrder {
    rows: Vec<Vec<u64>>,
}

impl FiniteOrder {
    /// Evaluate the relation once per pair and check its actual bits.
    /// Transitivity requires row(b) ⊆ row(a) whenever a ≤ b.
    pub fn new(n: usize, mut leq: impl FnMut(usize, usize) -> bool) -> Result<Self, OrderError> {
        if n > MAX_FINITE_ORDER {
            return Err(OrderError::Capacity {
                requested: n,
                limit: MAX_FINITE_ORDER,
            });
        }
        let mut rows = vec![vec![0; n.div_ceil(64)]; n];
        for (a, row) in rows.iter_mut().enumerate() {
            for b in 0..n {
                if leq(a, b) {
                    row[b / 64] |= 1_u64 << (b % 64);
                }
            }
            if row[a / 64] & (1_u64 << (a % 64)) == 0 {
                return Err(OrderError::NotReflexive { a });
            }
        }
        let order = Self { rows };
        for a in 0..n {
            for b in (a + 1)..n {
                if order.leq(&a, &b) && order.leq(&b, &a) {
                    return Err(OrderError::NotAntisymmetric { a, b });
                }
            }
        }
        for (a, above_a) in order.rows.iter().enumerate() {
            for (b, above_b) in order.rows.iter().enumerate() {
                if a == b || !order.leq(&a, &b) {
                    continue;
                }
                for (i, (&small, &large)) in above_b.iter().zip(above_a).enumerate() {
                    let missing = small & !large;
                    if missing != 0 {
                        let c = 64 * i + missing.trailing_zeros() as usize;
                        return Err(OrderError::NotTransitive { a, b, c });
                    }
                }
            }
        }
        Ok(order)
    }

    pub fn elements(&self) -> std::ops::Range<usize> {
        0..self.rows.len()
    }

    /// Supply a bottom only if some element lies below the entire carrier.
    pub fn bounded(&self) -> Option<impl Bounded<Elem = usize> + '_> {
        let bottom = self
            .elements()
            .find(|a| self.elements().all(|b| self.leq(a, &b)))?;
        Some(BoundedFinite {
            order: self,
            bottom,
        })
    }
}

impl Poset for FiniteOrder {
    type Elem = usize;

    fn leq(&self, a: &usize, b: &usize) -> bool {
        self.contains(a) && self.contains(b) && self.rows[*a][*b / 64] & (1_u64 << (*b % 64)) != 0
    }

    fn contains(&self, a: &usize) -> bool {
        *a < self.rows.len()
    }
}

struct BoundedFinite<'a> {
    order: &'a FiniteOrder,
    bottom: usize,
}

impl Poset for BoundedFinite<'_> {
    type Elem = usize;

    fn leq(&self, a: &usize, b: &usize) -> bool {
        self.order.leq(a, b)
    }

    fn contains(&self, a: &usize) -> bool {
        self.order.contains(a)
    }
}

impl Bounded for BoundedFinite<'_> {
    fn bottom(&self) -> usize {
        self.bottom
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Monotonicity<T> {
    Monotone,
    Violation { a: T, b: T },
}

/// Enumerate every comparable pair in caller order, evaluating the map once
/// at each input. Include the entire finite domain for a global conclusion.
pub fn check_monotone<P: Poset>(
    f: impl FnMut(&P::Elem) -> P::Elem,
    order: &P,
    domain: &[P::Elem],
) -> Monotonicity<P::Elem> {
    let images: Vec<_> = domain.iter().map(f).collect();
    for (a, fa) in domain.iter().zip(&images) {
        for (b, fb) in domain.iter().zip(&images) {
            if order.leq(a, b) && !order.leq(fa, fb) {
                return Monotonicity::Violation {
                    a: a.clone(),
                    b: b.clone(),
                };
            }
        }
    }
    Monotonicity::Monotone
}
