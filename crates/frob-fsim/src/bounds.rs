//! Recheck an untrusted numerical lower bound on the authored polynomial.
//!
//! Coefficients are closed binary64 enclosures in order of increasing degree.
//! The result only applies to those coefficients and that domain. No process
//! rounding mode is changed. The independent rational test is in conformance.

pub use frob_core::m1_contracts::Proposed;

/// Only the interval recheck constructs a bound in this module.
#[doc = concat!(
    "\n```compile_fail,E0277\n",
    include_str!("../tests/compile_fail/proposed_into_evidence.rs"),
    "\n```"
)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CheckedLowerBound(f64);

impl CheckedLowerBound {
    #[must_use]
    pub const fn value(self) -> f64 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Recheck {
    Accepted {
        bound: CheckedLowerBound,
    },
    Rejected {
        proposed: f64,
        enclosure_lower: CheckedLowerBound,
    },
}

impl Recheck {
    /// A rejected proposal contributes no value to the replacement bound.
    #[must_use]
    pub const fn checked(self) -> CheckedLowerBound {
        match self {
            Self::Accepted { bound } => bound,
            Self::Rejected {
                enclosure_lower, ..
            } => enclosure_lower,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BoundError {
    EmptyPolynomial,
    InvalidInterval,
    NonFiniteProposal,
    Overflow,
}

#[derive(Clone, Copy)]
struct Interval {
    lo: f64,
    hi: f64,
}

impl Interval {
    fn new((lo, hi): (f64, f64)) -> Result<Self, BoundError> {
        if lo.is_finite() && hi.is_finite() && lo <= hi {
            Ok(Self { lo, hi })
        } else {
            Err(BoundError::InvalidInterval)
        }
    }

    fn rounded(x: f64, residual: f64) -> Result<Self, BoundError> {
        let lo = if residual < 0. { x.next_down() } else { x };
        let hi = if residual > 0. { x.next_up() } else { x };
        Self::new((lo, hi)).map_err(|_| BoundError::Overflow)
    }

    fn sum(a: f64, b: f64) -> Result<Self, BoundError> {
        let (large, small) = if a.abs() >= b.abs() { (a, b) } else { (b, a) };
        let s = large + small;
        // FastTwoSum gives the sign of the exact tail, including a tie.
        Self::rounded(s, small - (s - large))
    }

    fn product(a: f64, b: f64) -> Result<Self, BoundError> {
        let p = a * b;
        if a == 0. || b == 0. || a.abs() == 1. || b.abs() == 1. {
            return Ok(Self { lo: p, hi: p });
        }
        let tail = a.mul_add(b, -p);
        // A binary64 product has up to 106 significant bits. Below
        // 2^-969 the residual can itself round to zero. Enclose both
        // neighbours then, preserving the known sign for underflow to zero.
        if tail == 0. && p.abs() < f64::MIN_POSITIVE * ((1_u64 << 53) as f64) {
            return Ok(if p.is_sign_negative() {
                Self {
                    lo: p.next_down(),
                    hi: p.next_up().min(0.),
                }
            } else {
                Self {
                    lo: p.next_down().max(0.),
                    hi: p.next_up(),
                }
            });
        }
        Self::rounded(p, tail)
    }

    fn horner(self, x: Self, coefficient: Self) -> Result<Self, BoundError> {
        let mut lo = f64::INFINITY;
        let mut hi = f64::NEG_INFINITY;
        for a in [self.lo, self.hi] {
            for b in [x.lo, x.hi] {
                let product = Self::product(a, b)?;
                lo = lo.min(product.lo);
                hi = hi.max(product.hi);
            }
        }
        Ok(Self {
            lo: Self::sum(lo, coefficient.lo)?.lo,
            hi: Self::sum(hi, coefficient.hi)?.hi,
        })
    }
}

fn enclose(
    leading: Interval,
    remaining: &[Interval],
    domain: Interval,
    depth: u8,
) -> Result<f64, BoundError> {
    let Interval { lo, hi } = domain;
    let mid = lo.midpoint(hi);
    if depth > 0 && lo < mid && mid < hi {
        // Both children use this exact same cut, even for subnormal widths.
        let left = enclose(leading, remaining, Interval { lo, hi: mid }, depth - 1)?;
        let right = enclose(leading, remaining, Interval { lo: mid, hi }, depth - 1)?;
        return Ok(left.min(right));
    }
    let range = remaining
        .iter()
        .rev()
        .try_fold(leading, |value, &c| value.horner(domain, c))?;
    Ok(range.lo)
}

/// Recompute a lower enclosure using the authored coefficients. Linear
/// polynomials attain the minimum at an endpoint. Higher degrees use
/// interval Horner evaluation on at most 1024 closed subintervals.
///
/// # Errors
/// Invalid or nonfinite inputs and unrepresentable enclosures fail closed.
pub fn recheck_univariate(
    coefficients: &[(f64, f64)],
    domain: (f64, f64),
    proposed: f64,
) -> Result<Recheck, BoundError> {
    if !proposed.is_finite() {
        return Err(BoundError::NonFiniteProposal);
    }
    let domain = Interval::new(domain)?;
    let coefficients = coefficients
        .iter()
        .copied()
        .map(Interval::new)
        .collect::<Result<Vec<_>, _>>()?;
    let (&leading, remaining) = coefficients
        .split_last()
        .ok_or(BoundError::EmptyPolynomial)?;
    let lower = match remaining {
        [] => leading.lo,
        [constant] => {
            let endpoint = |x| leading.horner(Interval { lo: x, hi: x }, *constant);
            endpoint(domain.lo)?.lo.min(endpoint(domain.hi)?.lo)
        }
        _ => enclose(leading, remaining, domain, 10)?,
    };
    Ok(if proposed <= lower {
        Recheck::Accepted {
            bound: CheckedLowerBound(proposed),
        }
    } else {
        Recheck::Rejected {
            proposed,
            enclosure_lower: CheckedLowerBound(lower),
        }
    })
}

#[cfg(test)]
mod probe_sos_bounds {
    use super::{BoundError, Interval, Recheck, recheck_univariate};

    #[test]
    fn nonfinite_reversed_and_overflowing_inputs_refuse() {
        use super::recheck_univariate as check;
        let unit = (1., 1.);
        assert_eq!(check(&[], unit, 0.), Err(BoundError::EmptyPolynomial));
        for invalid in [(0., -1.), (f64::NAN, 1.), (0., f64::INFINITY)] {
            assert_eq!(
                check(&[unit], invalid, 0.),
                Err(BoundError::InvalidInterval)
            );
            assert_eq!(
                check(&[invalid], unit, 0.),
                Err(BoundError::InvalidInterval)
            );
        }
        assert_eq!(
            check(&[unit], unit, f64::NEG_INFINITY),
            Err(BoundError::NonFiniteProposal)
        );
        let huge = (f64::MAX, f64::MAX);
        assert_eq!(check(&[huge, huge], unit, 0.), Err(BoundError::Overflow));
        assert_eq!(
            check(&[unit, huge], (2., 2.), 0.),
            Err(BoundError::Overflow)
        );
    }

    #[test]
    fn interval_coefficients_and_domain_are_both_authoritative() {
        let coeffs = [(1., 2.), (-3., 4.)];
        let domain = (-2., 1.);
        let loose = recheck_univariate(&coeffs, domain, -8.).expect("loose");
        assert!(matches!(loose, Recheck::Accepted { bound } if bound.value() == -8.));
        let high = recheck_univariate(&coeffs, domain, -6.).expect("high");
        assert!(matches!(high, Recheck::Rejected { proposed: -6., .. }));
        assert_eq!(high.checked().value(), -7.);
        let quadratic = [(0., 0.), (0., 0.), (1., 1.)];
        let interior = recheck_univariate(&quadratic, (-1., 1.), 1.).expect("square");
        assert_eq!(interior.checked().value(), 0.);
    }

    #[test]
    fn subnormal_product_cannot_round_an_overstatement_to_zero() {
        let tiny = f64::from_bits(1);
        let negative = Interval::product(-tiny, 0.5).expect("negative underflow");
        let positive = Interval::product(tiny, 0.5).expect("positive underflow");
        assert_eq!((negative.lo, negative.hi), (-tiny, 0.));
        assert_eq!((positive.lo, positive.hi), (0., tiny));
        let decision = recheck_univariate(&[(0., 0.), (-tiny, -tiny)], (0., 0.5), 0.)
            .expect("subnormal enclosure");
        assert!(matches!(decision, Recheck::Rejected { .. }));
        assert_eq!(decision.checked().value(), -tiny);
    }
}
