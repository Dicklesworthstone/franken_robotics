//! Kleene iteration and independently checked continuous upper bounds.

use super::{Antichain, AntichainOrder, Bounded, OrderError};
use frob_core::exact::{Budget, Error as Arithmetic, Rational};
use std::convert::Infallible;

/// Iterations count strict increases. Testing stationarity takes one
/// additional map evaluation. A budget never grants that extra evaluation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome<T> {
    FixedPoint {
        value: T,
        iterations: usize,
    },
    LeftBound {
        chain: Vec<T>,
        first_exceeding_component: usize,
    },
    Budget {
        last: T,
        iterations: usize,
    },
}

/// `k` names the input of the failed step, starting with zero at bottom.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IterationError<T, E = Infallible> {
    InvalidBound,
    OutsideDomain { k: usize },
    NotAscending { k: usize, x_k: T, x_k1: T },
    Map(E),
}

/// All discrete paths use the same distinction between an outcome and
/// a broken input contract or failed map evaluation.
pub type Iteration<T, E = Infallible> = Result<Outcome<T>, IterationError<T, E>>;

/// Compute the least fixed point, assuming a monotone endomorphism.
/// The local ascent test alone cannot establish global monotonicity.
pub fn kleene<P: Bounded>(
    mut f: impl FnMut(&P::Elem) -> P::Elem,
    order: &P,
    bound: &P::Elem,
    budget: usize,
) -> Iteration<P::Elem> {
    try_kleene(|x| Ok(f(x)), order, bound, budget)
}

/// Preserve failures from the map, including exact arithmetic refusals.
/// Retain every iterate until a first exit can be returned for replay.
pub fn try_kleene<P: Bounded, E>(
    mut f: impl FnMut(&P::Elem) -> Result<P::Elem, E>,
    order: &P,
    bound: &P::Elem,
    budget: usize,
) -> Iteration<P::Elem, E> {
    let mut x = order.bottom();
    if !order.contains(bound) || !order.leq(&x, bound) {
        return Err(IterationError::InvalidBound);
    }
    let mut chain = Vec::new();
    for k in 0..budget {
        let next = f(&x).map_err(IterationError::Map)?;
        if !order.contains(&next) {
            return Err(IterationError::OutsideDomain { k });
        }
        if !order.leq(&x, &next) {
            return Err(IterationError::NotAscending {
                k,
                x_k: x,
                x_k1: next,
            });
        }
        if next == x {
            return Ok(Outcome::FixedPoint {
                value: x,
                iterations: k,
            });
        }
        chain.push(x);
        if let Some(first_exceeding_component) = order.first_exceeding_component(&next, bound) {
            chain.push(next);
            return Ok(Outcome::LeftBound {
                chain,
                first_exceeding_component,
            });
        }
        x = next;
    }
    Ok(Outcome::Budget {
        last: x,
        iterations: budget,
    })
}

/// Each map evaluation produces resource alternatives. Reduce the
/// alternatives before comparing them, including on the final step.
pub fn kleene_antichain<P: Bounded, I: IntoIterator<Item = P::Elem>>(
    mut f: impl FnMut(&Antichain<P::Elem>) -> I,
    order: &P,
    bound: &Antichain<P::Elem>,
    budget: usize,
) -> Iteration<Antichain<P::Elem>, OrderError>
where
    P::Elem: Ord,
{
    try_kleene(
        |a| Antichain::minimal(order, f(a)),
        &AntichainOrder(order),
        bound,
        budget,
    )
}

/// How to seek a feasible upper bound. A contraction is a proposal rule
/// only. Even if the caller supplied the wrong constant, the resulting
/// candidate must pass a fresh evaluation of the actual map.
#[derive(Clone, Debug, PartialEq)]
pub enum Upper<T> {
    None,
    Witness(T),
    Contraction(T),
}

/// Continuous scalar arithmetic. Floating results retain their own label.
pub trait Continuous: Clone + PartialOrd {
    const MODE: &'static str;
    fn finite(&self) -> bool;
    fn valid_contraction(&self) -> bool;
    fn propose(prev: &Self, next: &Self, q: &Self, budget: &mut Budget)
    -> Result<Self, Arithmetic>;
}

impl Continuous for Rational {
    const MODE: &'static str = "exact-rational";

    fn finite(&self) -> bool {
        true
    }

    fn valid_contraction(&self) -> bool {
        self >= &Self::from(0) && self < &Self::from(1)
    }

    fn propose(prev: &Self, next: &Self, q: &Self, b: &mut Budget) -> Result<Self, Arithmetic> {
        let delta = next.minus(prev, b)?;
        let denominator = Self::from(1).minus(q, b)?;
        let tail = q.times(&delta, b)?.divide(&denominator, b)?;
        next.plus(&tail, b)
    }
}

impl Continuous for f64 {
    const MODE: &'static str = "continuous-f64";

    fn finite(&self) -> bool {
        self.is_finite()
    }

    fn valid_contraction(&self) -> bool {
        (0.0..1.0).contains(self)
    }

    fn propose(prev: &Self, next: &Self, q: &Self, _: &mut Budget) -> Result<Self, Arithmetic> {
        let upper = next + q * (next - prev) / (1.0 - q);
        upper
            .is_finite()
            .then_some(upper)
            .ok_or(Arithmetic::NonFinite)
    }
}

/// A finite prefix of a continuous iteration. There is deliberately no
/// conversion from a narrow bracket to an exact fixed point.
#[derive(Clone, Debug, PartialEq)]
pub struct Bracket<T> {
    lower: T,
    upper: Option<T>,
}

impl<T: Continuous> Bracket<T> {
    pub fn lower(&self) -> &T {
        &self.lower
    }

    pub fn upper(&self) -> Option<&T> {
        self.upper.as_ref()
    }

    pub fn arithmetic(&self) -> &'static str {
        T::MODE
    }

    pub fn label(&self) -> &'static str {
        if self.upper.is_some() {
            "bracket"
        } else {
            "lower-bound-only"
        }
    }
}

/// Evaluate the pre-fixed inequality `f(u) ≤ u` once for a finite candidate.
pub fn is_upper_witness<T: Continuous>(
    f: impl FnOnce(&T) -> Result<T, Arithmetic>,
    candidate: &T,
) -> Result<bool, Arithmetic> {
    if !candidate.finite() {
        return Err(Arithmetic::NonFinite);
    }
    let image = f(candidate)?;
    if !image.finite() {
        return Err(Arithmetic::NonFinite);
    }
    Ok(&image <= candidate)
}

/// Calculate `x_steps` from the bottom of the admitted scalar interval.
/// A contraction proposal uses the last two iterates, so needs at least
/// one step. A feasible upper is checked separately from that step budget.
/// No tolerance, including a rounded zero increment, establishes equality.
pub fn bracket<T: Continuous>(
    mut f: impl FnMut(&T, &mut Budget) -> Result<T, Arithmetic>,
    bottom: T,
    steps: usize,
    upper: Upper<T>,
    budget: &mut Budget,
) -> Result<Bracket<T>, IterationError<T, OrderError>> {
    let arithmetic = |e| IterationError::Map(OrderError::Arithmetic(e));
    if !bottom.finite() {
        return Err(arithmetic(Arithmetic::NonFinite));
    }
    if let Upper::Contraction(q) = &upper
        && !q.valid_contraction()
    {
        return Err(IterationError::Map(OrderError::InvalidContraction));
    }
    let mut lower = bottom;
    let mut previous = None;
    for k in 0..steps {
        let next = f(&lower, budget).map_err(arithmetic)?;
        if !next.finite() {
            return Err(arithmetic(Arithmetic::NonFinite));
        }
        if next < lower {
            return Err(IterationError::NotAscending {
                k,
                x_k: lower,
                x_k1: next,
            });
        }
        previous = Some(lower);
        lower = next;
    }
    let candidate = match upper {
        Upper::None => None,
        Upper::Witness(value) => Some(value),
        Upper::Contraction(q) => previous
            .map(|prev| T::propose(&prev, &lower, &q, budget))
            .transpose()
            .map_err(arithmetic)?,
    };
    let upper = if let Some(u) = candidate {
        let feasible = is_upper_witness(|x| f(x, budget), &u).map_err(arithmetic)?;
        (feasible && lower <= u).then_some(u)
    } else {
        None
    };
    Ok(Bracket { lower, upper })
}
