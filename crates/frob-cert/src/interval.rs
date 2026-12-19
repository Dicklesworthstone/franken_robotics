//! Outward-rounded dyadic interval arithmetic `frob-cert/dyadic-1` (BD-026, PO-AUGUR-03).
//!
//! Endpoints are dyadic rationals `m * 2^-p` with integer `m` and declared precision `p`.
//! No floating-point type appears anywhere in this module.

use std::fmt;

use crate::bigint::{ArithError, BigInt};
use crate::limits::COMPILED_LIMITS;
use crate::rational::Rational;

pub const INTERVAL_IMPL_ID: &str = "frob-cert/dyadic-1";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Interval {
    lo: BigInt,
    hi: BigInt,
    prec: u32,
}

impl Interval {
    pub fn from_dyadic(lo: BigInt, hi: BigInt, prec: u32) -> Result<Self, ArithError> {
        check_prec(prec)?;
        lo.check_limit(COMPILED_LIMITS.max_bigint_bits)?;
        hi.check_limit(COMPILED_LIMITS.max_bigint_bits)?;
        if lo > hi {
            return Err(ArithError::DomainError(format!(
                "interval lower bound {lo} exceeds upper bound {hi}"
            )));
        }
        Ok(Self { lo, hi, prec })
    }

    pub fn from_rational(r: &Rational, prec: u32) -> Result<Self, ArithError> {
        Self::from_rational_bounds(r, r, prec)
    }

    pub fn from_rational_bounds(
        lo_r: &Rational,
        hi_r: &Rational,
        prec: u32,
    ) -> Result<Self, ArithError> {
        check_prec(prec)?;
        if lo_r > hi_r {
            return Err(ArithError::DomainError(format!(
                "interval lower bound {lo_r} exceeds upper bound {hi_r}"
            )));
        }
        Self::from_dyadic(
            round_rational(lo_r, prec, false)?,
            round_rational(hi_r, prec, true)?,
            prec,
        )
    }

    pub fn from_i64(n: i64, prec: u32) -> Result<Self, ArithError> {
        check_prec(prec)?;
        let s = BigInt::from_i64(n).shl_bits(prec as usize)?;
        Self::from_dyadic(s.clone(), s, prec)
    }

    pub fn lo_grid(&self) -> &BigInt {
        &self.lo
    }
    pub fn hi_grid(&self) -> &BigInt {
        &self.hi
    }
    pub fn prec(&self) -> u32 {
        self.prec
    }

    pub fn lo_rational(&self) -> Result<Rational, ArithError> {
        grid_to_rational(&self.lo, self.prec)
    }
    pub fn hi_rational(&self) -> Result<Rational, ArithError> {
        grid_to_rational(&self.hi, self.prec)
    }

    pub fn contains_rational(&self, r: &Rational) -> bool {
        let scaled = r.num().shl_bits_unchecked(self.prec as usize);
        self.lo.mul_unchecked(r.den()) <= scaled && scaled <= self.hi.mul_unchecked(r.den())
    }

    pub fn contains_zero(&self) -> bool {
        !self.lo.is_positive() && !self.hi.is_negative()
    }
    pub fn is_strictly_positive(&self) -> bool {
        self.lo.is_positive()
    }
    pub fn is_strictly_negative(&self) -> bool {
        self.hi.is_negative()
    }

    fn require_same_prec(&self, other: &Self) -> Result<(), ArithError> {
        if self.prec != other.prec {
            return Err(ArithError::DomainError(format!(
                "interval precision mismatch: {} vs {}",
                self.prec, other.prec
            )));
        }
        Ok(())
    }

    pub fn negate(&self) -> Self {
        Self {
            lo: self.hi.negate(),
            hi: self.lo.negate(),
            prec: self.prec,
        }
    }

    pub fn add(&self, rhs: &Self) -> Result<Self, ArithError> {
        self.require_same_prec(rhs)?;
        Self::from_dyadic(self.lo.add(&rhs.lo)?, self.hi.add(&rhs.hi)?, self.prec)
    }

    pub fn sub(&self, rhs: &Self) -> Result<Self, ArithError> {
        self.require_same_prec(rhs)?;
        Self::from_dyadic(self.lo.sub(&rhs.hi)?, self.hi.sub(&rhs.lo)?, self.prec)
    }

    fn mul_corner_minmax(&self, rhs: &Self) -> (BigInt, BigInt) {
        let prods = [
            self.lo.mul_unchecked(&rhs.lo),
            self.lo.mul_unchecked(&rhs.hi),
            self.hi.mul_unchecked(&rhs.lo),
            self.hi.mul_unchecked(&rhs.hi),
        ];
        let min_p = prods.iter().min().cloned().unwrap_or_else(BigInt::zero);
        let max_p = prods.iter().max().cloned().unwrap_or_else(BigInt::zero);
        (min_p, max_p)
    }

    pub fn mul(&self, rhs: &Self) -> Result<Self, ArithError> {
        self.require_same_prec(rhs)?;
        #[cfg(feature = "nc-interval-mul-nearest")]
        return self.mul_round_nearest_mutant(rhs);
        #[cfg(not(feature = "nc-interval-mul-nearest"))]
        self.mul_outward(rhs)
    }

    #[cfg(any(test, not(feature = "nc-interval-mul-nearest")))]
    fn mul_outward(&self, rhs: &Self) -> Result<Self, ArithError> {
        let (min_p, max_p) = self.mul_corner_minmax(rhs);
        let s = self.prec as usize;
        Self::from_dyadic(min_p.shr_floor_bits(s), max_p.shr_ceil_bits(s), self.prec)
    }

    /// Deliberately defective round-to-nearest interval multiply (negative control of BD-026).
    #[cfg(any(test, feature = "nc-interval-mul-nearest"))]
    pub fn mul_round_nearest_mutant(&self, rhs: &Self) -> Result<Self, ArithError> {
        self.require_same_prec(rhs)?;
        let (min_p, max_p) = self.mul_corner_minmax(rhs);
        let s = self.prec as usize;
        Self::from_dyadic(
            round_shift_nearest(&min_p, s),
            round_shift_nearest(&max_p, s),
            self.prec,
        )
    }

    pub fn div(&self, rhs: &Self) -> Result<Self, ArithError> {
        self.require_same_prec(rhs)?;
        if rhs.contains_zero() {
            return Err(ArithError::DivisionByZero);
        }
        let s = self.prec as usize;
        let corners = [
            (&self.lo, &rhs.lo),
            (&self.lo, &rhs.hi),
            (&self.hi, &rhs.lo),
            (&self.hi, &rhs.hi),
        ];
        let (mut min_p, mut max_p) = (corners[0], corners[0]);
        for &c in &corners[1..] {
            if cmp_ratio(c.0, c.1, min_p.0, min_p.1).is_lt() {
                min_p = c;
            }
            if cmp_ratio(c.0, c.1, max_p.0, max_p.1).is_gt() {
                max_p = c;
            }
        }
        let lo = min_p.0.shl_bits_unchecked(s).div_floor_unchecked(min_p.1);
        let hi = max_p.0.shl_bits_unchecked(s).div_ceil_unchecked(max_p.1);
        Self::from_dyadic(lo, hi, self.prec)
    }

    pub fn pow_u32(&self, exp: u32) -> Result<Self, ArithError> {
        if exp == 0 {
            return Self::from_i64(1, self.prec);
        }
        if exp == 1 {
            return Ok(self.clone());
        }
        let est = self
            .lo
            .bit_len()
            .max(self.hi.bit_len())
            .saturating_mul(exp as usize);
        if est <= COMPILED_LIMITS.max_bigint_bits * 2 {
            let shift = (self.prec as usize).saturating_mul((exp - 1) as usize);
            if exp & 1 == 0 {
                if self.contains_zero() {
                    let hi = pow_mag_unchecked(&self.lo.abs().max(self.hi.abs()), exp)
                        .shr_ceil_bits(shift);
                    return Self::from_dyadic(BigInt::zero(), hi, self.prec);
                }
                let (a, b) = (self.lo.abs(), self.hi.abs());
                let (lo_b, hi_b) = if a <= b { (a, b) } else { (b, a) };
                return Self::from_dyadic(
                    pow_mag_unchecked(&lo_b, exp).shr_floor_bits(shift),
                    pow_mag_unchecked(&hi_b, exp).shr_ceil_bits(shift),
                    self.prec,
                );
            }
            return Self::from_dyadic(
                pow_signed_unchecked(&self.lo, exp).shr_floor_bits(shift),
                pow_signed_unchecked(&self.hi, exp).shr_ceil_bits(shift),
                self.prec,
            );
        }
        let even_zero = exp & 1 == 0 && self.contains_zero();
        let mut base = if even_zero {
            Self::from_dyadic(BigInt::zero(), self.lo.abs().max(self.hi.abs()), self.prec)?
        } else {
            self.clone()
        };
        let mut acc = Self::from_i64(1, self.prec)?;
        let mut e = exp;
        while e > 0 {
            if e & 1 == 1 {
                acc = acc.mul(&base)?;
            }
            e >>= 1;
            if e > 0 {
                base = base.mul(&base)?;
            }
        }
        if even_zero {
            Self::from_dyadic(BigInt::zero(), acc.hi, self.prec)
        } else {
            Ok(acc)
        }
    }

    pub fn sqrt(&self) -> Result<Self, ArithError> {
        if self.lo.is_negative() {
            return Err(ArithError::DomainError(
                "square root of interval with negative lower bound".into(),
            ));
        }
        let s = self.prec as usize;
        Self::from_dyadic(
            self.lo.shl_bits_unchecked(s).isqrt_floor_unchecked(),
            self.hi.shl_bits_unchecked(s).isqrt_ceil_unchecked(),
            self.prec,
        )
    }

    pub fn abs(&self) -> Self {
        if self.contains_zero() {
            Self {
                lo: BigInt::zero(),
                hi: self.lo.abs().max(self.hi.abs()),
                prec: self.prec,
            }
        } else if self.hi.is_negative() {
            self.negate()
        } else {
            self.clone()
        }
    }

    pub fn min(&self, rhs: &Self) -> Result<Self, ArithError> {
        self.require_same_prec(rhs)?;
        Ok(Self {
            lo: self.lo.clone().min(rhs.lo.clone()),
            hi: self.hi.clone().min(rhs.hi.clone()),
            prec: self.prec,
        })
    }

    pub fn max(&self, rhs: &Self) -> Result<Self, ArithError> {
        self.require_same_prec(rhs)?;
        Ok(Self {
            lo: self.lo.clone().max(rhs.lo.clone()),
            hi: self.hi.clone().max(rhs.hi.clone()),
            prec: self.prec,
        })
    }
}

impl fmt::Display for Interval {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}, {}] * 2^-{}", self.lo, self.hi, self.prec)
    }
}

fn check_prec(prec: u32) -> Result<(), ArithError> {
    if (prec as usize) >= COMPILED_LIMITS.max_bigint_bits {
        return Err(ArithError::LimitsExceeded {
            bits: prec as usize,
            limit: COMPILED_LIMITS.max_bigint_bits,
        });
    }
    Ok(())
}

fn grid_to_rational(grid: &BigInt, prec: u32) -> Result<Rational, ArithError> {
    Rational::new(grid.clone(), BigInt::one().shl_bits(prec as usize)?)
}

fn round_rational(r: &Rational, prec: u32, ceil: bool) -> Result<BigInt, ArithError> {
    let scaled = r.num().shl_bits_unchecked(prec as usize);
    let q = if ceil {
        scaled.div_ceil_unchecked(r.den())
    } else {
        scaled.div_floor_unchecked(r.den())
    };
    q.check_limit(COMPILED_LIMITS.max_bigint_bits)?;
    Ok(q)
}

fn cmp_ratio(an: &BigInt, ad: &BigInt, bn: &BigInt, bd: &BigInt) -> std::cmp::Ordering {
    let norm = |n: &BigInt, d: &BigInt| {
        if d.is_negative() {
            (n.negate(), d.negate())
        } else {
            (n.clone(), d.clone())
        }
    };
    let ((an, ad), (bn, bd)) = (norm(an, ad), norm(bn, bd));
    an.mul_unchecked(&bd).cmp(&bn.mul_unchecked(&ad))
}

fn pow_mag_unchecked(base: &BigInt, mut exp: u32) -> BigInt {
    let (mut b, mut acc) = (base.abs(), BigInt::one());
    while exp > 0 {
        if exp & 1 == 1 {
            acc = acc.mul_unchecked(&b);
        }
        exp >>= 1;
        if exp > 0 {
            b = b.mul_unchecked(&b);
        }
    }
    acc
}

fn pow_signed_unchecked(base: &BigInt, exp: u32) -> BigInt {
    let mag = pow_mag_unchecked(base, exp);
    if base.is_negative() && (exp & 1 == 1) {
        mag.negate()
    } else {
        mag
    }
}

#[cfg(any(test, feature = "nc-interval-mul-nearest"))]
fn round_shift_nearest(x: &BigInt, shift: usize) -> BigInt {
    if shift == 0 {
        return x.clone();
    }
    x.add_unchecked(&BigInt::one().shl_bits_unchecked(shift - 1))
        .shr_floor_bits(shift)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nc_interval_mul_nearest_mutant_breaks_enclosure() {
        let a = Interval::from_dyadic(BigInt::from_i64(1), BigInt::from_i64(1), 2).unwrap();
        let b = Interval::from_dyadic(BigInt::from_i64(3), BigInt::from_i64(3), 2).unwrap();
        let exact = Rational::from_i64_pair(3, 16).unwrap();
        assert!(a.mul_outward(&b).unwrap().contains_rational(&exact));
        assert!(
            !a.mul_round_nearest_mutant(&b)
                .unwrap()
                .contains_rational(&exact)
        );
        let exact_sq = Rational::from_i64_pair(1, 16).unwrap();
        assert!(a.mul_outward(&a).unwrap().contains_rational(&exact_sq));
        assert!(
            !a.mul_round_nearest_mutant(&a)
                .unwrap()
                .contains_rational(&exact_sq)
        );
    }
}
