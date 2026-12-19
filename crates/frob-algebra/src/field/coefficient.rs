//! The short form is a storage optimisation of a canonical Rational. Every
//! overflow promotes *before* evaluation to the shared arbitrary-size kernel.
//! No overflow or approximation is ever taken as an algebraic decision.

use super::{Budget, Error, Int, Rational};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Q {
    Short(i128, i128),
    Long(Box<Rational>),
}

#[derive(Clone, Debug)]
pub(super) struct Meter {
    pub budget: Budget,
    pub numerator: usize,
    pub denominator: usize,
}

impl Meter {
    fn record(&mut self, n: usize, d: usize) -> Result<(), Error> {
        self.numerator = self.numerator.max(n);
        self.denominator = self.denominator.max(d);
        self.budget.check(n.max(d))
    }

    pub fn input(&mut self, x: Rational) -> Result<Q, Error> {
        self.record(x.numerator().bit_len(), x.denominator().bit_len())?;
        if let (Some(n), Some(d)) = (signed(x.numerator()), signed(x.denominator())) {
            return Ok(Q::Short(n, d));
        }
        Ok(Q::Long(Box::new(x)))
    }

    pub fn admit(&mut self, q: &Q) -> Result<(), Error> {
        match q {
            Q::Short(n, d) => self.record(bits(*n), bits(*d)),
            Q::Long(x) => self.record(x.numerator().bit_len(), x.denominator().bit_len()),
        }
    }

    // d can have either sign. Inputs exclude i128::MIN.
    fn reduce(&mut self, n: i128, d: i128) -> Result<Q, Error> {
        if d == 0 {
            return Err(Error::DivisionByZero);
        }
        let (n, d) = if d < 0 { (-n, -d) } else { (n, d) };
        let (mut g, mut r) = (d, n.abs() % d);
        while r != 0 {
            (g, r) = (r, g % r);
        }
        let q = Q::Short(n / g, d / g);
        self.admit(&q)?;
        Ok(q)
    }

    pub fn add(&mut self, a: &Q, b: &Q, minus: bool) -> Result<Q, Error> {
        if let (Q::Short(x, u), Q::Short(y, v)) = (a, b) {
            let y = if minus { -*y } else { *y };
            if u == v {
                if let Some(n) = x.checked_add(y).filter(|n| *n != i128::MIN) {
                    return self.reduce(n, *u);
                }
            } else if let (Some(l), Some(r), Some(d)) =
                (x.checked_mul(*v), y.checked_mul(*u), u.checked_mul(*v))
                && let Some(n) = l.checked_add(r).filter(|n| *n != i128::MIN)
            {
                return self.reduce(n, d);
            }
        }
        let (a, b) = (a.rational(self)?, b.rational(self)?);
        let value = if minus {
            a.minus(&b, &mut self.budget)?
        } else {
            a.plus(&b, &mut self.budget)?
        };
        self.input(value)
    }

    pub fn product(&mut self, a: &Q, b: &Q, divide: bool) -> Result<Q, Error> {
        if let (Q::Short(x, u), Q::Short(y, v)) = (a, b) {
            let (y, v) = if divide { (*v, *y) } else { (*y, *v) };
            if let (Some(n), Some(d)) = (x.checked_mul(y), u.checked_mul(v))
                && n != i128::MIN
                && d != i128::MIN
            {
                return self.reduce(n, d);
            }
        }
        let (a, b) = (a.rational(self)?, b.rational(self)?);
        let value = if divide {
            a.divide(&b, &mut self.budget)?
        } else {
            a.times(&b, &mut self.budget)?
        };
        self.input(value)
    }
}

fn signed(x: &Int) -> Option<i128> {
    if x.bit_len() > 127 {
        return None;
    }
    let n = x
        .magnitude_limbs()
        .iter()
        .rev()
        .fold(0i128, |v, &limb| (v << 32) | i128::from(limb));
    Some(if x.is_negative() { -n } else { n })
}

fn bits(n: i128) -> usize {
    (128 - n.unsigned_abs().leading_zeros()) as usize
}

impl Q {
    pub const ZERO: Self = Self::Short(0, 1);
    pub const ONE: Self = Self::Short(1, 1);
    pub fn rational(&self, meter: &mut Meter) -> Result<Rational, Error> {
        meter.admit(self)?;
        match self {
            Self::Short(n, d) => Rational::new(Int::from(*n), Int::from(*d), &mut meter.budget),
            Self::Long(x) => Ok(*x.clone()),
        }
    }
}
