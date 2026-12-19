//! Outward-rounded dyadic intervals. A pair (lo, hi) encloses the real
//! value in [lo/2^b, hi/2^b]. Truncation toward zero is corrected separately
//! at each endpoint. Integer products and the shifted dividend are transient,
//! like the unreduced cross-products in the rational kernel.

use super::{Budget, Cyclotomic, CyclotomicField, Error, Int, Rational};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bounds {
    pub lo: Rational,
    pub hi: Rational,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComplexBounds {
    pub real: Bounds,
    pub imag: Bounds,
}

#[derive(Debug, Clone)]
struct Pair {
    lo: Int,
    hi: Int,
}

#[derive(Debug, Clone)]
pub(super) struct Root {
    bits: usize,
    c: Pair,
    s: Pair,
}

fn outward(q: Int, negative: bool, inexact: bool, lower: bool) -> Int {
    if !inexact || lower != negative {
        q
    } else if lower {
        &q - &Int::one()
    } else {
        &q + &Int::one()
    }
}

fn quotient(x: &Int, d: &Int, lower: bool) -> Int {
    debug_assert!(d.is_positive());
    let (q, r) = x.div_rem(d).expect("positive denominator");
    outward(q, x.is_negative(), !r.is_zero(), lower)
}

fn shifted(x: &Int, b: usize, lower: bool) -> Int {
    outward(
        x.trunc_pow2(b),
        x.is_negative(),
        !x.is_zero() && x.trailing_zeros() < b,
        lower,
    )
}

impl Pair {
    fn point(x: Int) -> Self {
        Self {
            lo: x.clone(),
            hi: x,
        }
    }
    fn add(&self, rhs: &Self) -> Self {
        Self {
            lo: &self.lo + &rhs.lo,
            hi: &self.hi + &rhs.hi,
        }
    }
    fn sub(&self, rhs: &Self) -> Self {
        Self {
            lo: &self.lo - &rhs.hi,
            hi: &self.hi - &rhs.lo,
        }
    }
    fn scale(&self, n: u64) -> Self {
        let n = Int::from(n);
        Self {
            lo: &self.lo * &n,
            hi: &self.hi * &n,
        }
    }
    fn divide(&self, d: &Int) -> Self {
        Self {
            lo: quotient(&self.lo, d, true),
            hi: quotient(&self.hi, d, false),
        }
    }
    fn mul(&self, rhs: &Self, b: usize) -> Self {
        let p = [
            &self.lo * &rhs.lo,
            &self.lo * &rhs.hi,
            &self.hi * &rhs.lo,
            &self.hi * &rhs.hi,
        ];
        Self {
            lo: shifted(p.iter().min().expect("four endpoints"), b, true),
            hi: shifted(p.iter().max().expect("four endpoints"), b, false),
        }
    }
    fn check(&self, budget: &mut Budget) -> Result<(), Error> {
        budget.check(self.lo.bit_len().max(self.hi.bit_len()))
    }
    fn finish(self, unit: &Int, budget: &mut Budget) -> Result<Bounds, Error> {
        Ok(Bounds {
            lo: Rational::new(self.lo, unit.clone(), budget)?,
            hi: Rational::new(self.hi, unit.clone(), budget)?,
        })
    }
}

// atan(1/k) = Σ (-1)^j / ((2j+1) k^(2j+1)). At the first term
// below one ulp, the alternating remainder is no larger than that term.
fn atan(k: u64, unit: &Int) -> Pair {
    let mut sum = Pair::point(Int::zero());
    let mut power = Int::from(k);
    let square = Int::from(k * k);
    for j in 0u64.. {
        let d = &power * &Int::from(2 * j + 1);
        if d > *unit {
            return Pair {
                lo: &sum.lo - &Int::one(),
                hi: &sum.hi + &Int::one(),
            };
        }
        let term = Pair::point(unit.clone()).divide(&d);
        sum = if j.is_multiple_of(2) {
            sum.add(&term)
        } else {
            sum.sub(&term)
        };
        power = &power * &square;
    }
    unreachable!("strictly increasing denominators")
}

fn taylor(angle: &Pair, sine: bool, unit: &Int, b: usize) -> Pair {
    let square = angle.mul(angle, b);
    let mut term = if sine {
        angle.clone()
    } else {
        Pair::point(unit.clone())
    };
    let mut sum = term.clone();
    for j in 1u64.. {
        let degree = 2 * j + u64::from(sine);
        term = term
            .mul(&square, b)
            .divide(&Int::from(degree * (degree - 1)));
        // 0 < θ ≤ 2π/3, so terms past degree 3 strictly decrease.
        // Enclose the whole alternating tail beginning at this term.
        if j >= 2 && term.hi <= Int::from(4u64) {
            return Pair {
                lo: &sum.lo - &term.hi,
                hi: &sum.hi + &term.hi,
            };
        }
        sum = if j.is_multiple_of(2) {
            sum.add(&term)
        } else {
            sum.sub(&term)
        };
    }
    unreachable!("factorial growth")
}

fn primitive(m: u32, unit: &Int, bits: usize) -> Root {
    let (c, s) = match m {
        1 => (Pair::point(unit.clone()), Pair::point(Int::zero())),
        2 => (Pair::point(-unit), Pair::point(Int::zero())),
        4 => (Pair::point(Int::zero()), Pair::point(unit.clone())),
        _ => {
            let pi = atan(5, unit).scale(16).sub(&atan(239, unit).scale(4));
            let theta = pi.scale(2).divide(&Int::from(u64::from(m)));
            (
                taylor(&theta, false, unit, bits),
                taylor(&theta, true, unit, bits),
            )
        }
    };
    Root { bits, c, s }
}

pub(super) fn evaluate<const M: u32>(
    field: &mut CyclotomicField<M>,
    x: &Cyclotomic<M>,
    bits: usize,
) -> Result<ComplexBounds, Error> {
    let b = bits.max(16);
    field
        .meter
        .budget
        .check(b.checked_add(6).ok_or(Error::InvalidShape)?)?;
    let unit = Int::one().times_pow2(b);
    if field.root.as_ref().is_none_or(|root| root.bits != b) {
        field.root = Some(primitive(M, &unit, b));
    }
    let root = field.root.as_ref().expect("root at requested precision");
    let (mut real, mut imag) = (Pair::point(Int::zero()), Pair::point(Int::zero()));
    for c in x.0.iter().rev() {
        let q = c.rational(&mut field.meter)?;
        let a = Pair::point(q.numerator().times_pow2(b)).divide(q.denominator());
        let nr = real.mul(&root.c, b).sub(&imag.mul(&root.s, b)).add(&a);
        let ni = real.mul(&root.s, b).add(&imag.mul(&root.c, b));
        nr.check(&mut field.meter.budget)?;
        ni.check(&mut field.meter.budget)?;
        (real, imag) = (nr, ni);
    }
    Ok(ComplexBounds {
        real: real.finish(&unit, &mut field.meter.budget)?,
        imag: imag.finish(&unit, &mut field.meter.budget)?,
    })
}
