//! Exact rational cyclotomic arithmetic for mechanical decisions (N13-13).
//!
//! In ℚ[ζ_M] a value is the unique polynomial of degree below φ(M) in the
//! primitive root ζ_M = exp(2πi/M). Equality, inversion, trig identities and
//! conjugation here are algebraic. Only display and ordering use intervals.
//! A context supplies the coefficient budget for each operation, including
//! admitting values previously computed using a different context.

use frob_core::exact::{Budget, Error, HOST_BITS, Int, Rational, linalg::Field};
use std::cmp::Ordering;

mod coefficient;
mod interval;
mod isometry;
mod poly;

use coefficient::{Meter, Q};
pub use interval::{Bounds, ComplexBounds};
pub use isometry::{Coordinates, ExactIsometry, Matrix};
use poly::{add, cyclotomic, reduce, times};

/// Mechanical exact-route policy. The field implementation is independent of it.
pub const MAX_ROTATION_ORDER: u32 = 12;
pub const COEFFICIENT_BITS: usize = HOST_BITS;
pub const ROUTE: &str = "rational-cyclotomic";

type Poly = Vec<Q>;

/// Least field order containing ζ_n and i for the trigonometric construction.
pub fn rotation_field_order(n: u32) -> Result<u32, Error> {
    if n == 0 {
        return Err(Error::IncompatibleField);
    }
    n.checked_mul(4 >> n.trailing_zeros().min(2))
        .ok_or(Error::InvalidShape)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cyclotomic<const M: u32>(Poly);

impl<const M: u32> Cyclotomic<M> {
    #[must_use]
    pub fn is_zero(&self) -> bool {
        self.0.is_empty()
    }
    #[must_use]
    pub fn is_rational(&self) -> bool {
        self.0.len() <= 1
    }
}

/// A real value certified algebraically by equality with its conjugate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Real<const M: u32>(Cyclotomic<M>);

impl<const M: u32> Real<M> {
    #[must_use]
    pub fn value(&self) -> &Cyclotomic<M> {
        &self.0
    }
}

#[derive(Debug, Clone)]
pub struct CyclotomicField<const M: u32> {
    phi: Poly,
    meter: Meter,
    root: Option<interval::Root>,
}

impl<const M: u32> CyclotomicField<M> {
    pub fn new(budget: Budget) -> Result<Self, Error> {
        // Conservatively check the addressable dense workspace *before*
        // constructing Φ, independently of any mechanical policy on n.
        if M as usize > (64 << 20) / (8 * size_of::<Q>()) {
            return Err(Error::InvalidShape);
        }
        let mut meter = Meter {
            budget,
            numerator: 0,
            denominator: 0,
        };
        meter.admit(&Q::ONE)?;
        let phi = cyclotomic(&mut meter, M)?;
        Ok(Self {
            phi,
            meter,
            root: None,
        })
    }

    #[must_use]
    pub fn budget(&self) -> &Budget {
        &self.meter.budget
    }

    /// Maximum numerator and denominator bit counts of canonical coefficients.
    #[must_use]
    pub fn coefficient_peaks(&self) -> (usize, usize) {
        (self.meter.numerator, self.meter.denominator)
    }

    #[must_use]
    pub fn degree(&self) -> usize {
        self.phi.len() - 1
    }

    pub fn modulus(&mut self) -> Result<Vec<Rational>, Error> {
        self.phi
            .iter()
            .map(|a| a.rational(&mut self.meter))
            .collect()
    }

    /// Minimal polynomial of ζ + ζ⁻¹, in increasing power order.
    pub fn minimal_cosine(&mut self) -> Result<Vec<Rational>, Error> {
        poly::real_minimal(&mut self.meter, &self.phi)?
            .iter()
            .map(|a| a.rational(&mut self.meter))
            .collect()
    }

    pub fn coefficients(&mut self, x: &Cyclotomic<M>) -> Result<Vec<Rational>, Error> {
        x.0.iter().map(|c| c.rational(&mut self.meter)).collect()
    }

    pub fn polynomial(&mut self, coefficients: &[Rational]) -> Result<Cyclotomic<M>, Error> {
        let p = coefficients
            .iter()
            .cloned()
            .map(|x| self.meter.input(x))
            .collect::<Result<_, _>>()?;
        reduce(&mut self.meter, p, &self.phi).map(Cyclotomic)
    }

    /// A polynomial with one common denominator. No conversion via a float.
    pub fn ratio(
        &mut self,
        coefficients: &[i64],
        denominator: i64,
    ) -> Result<Cyclotomic<M>, Error> {
        if denominator == 0 {
            return Err(Error::DivisionByZero);
        }
        let den = Q::Short(i128::from(denominator), 1);
        self.meter.admit(&den)?;
        let mut p = Vec::with_capacity(coefficients.len());
        for &n in coefficients {
            let num = Q::Short(i128::from(n), 1);
            self.meter.admit(&num)?;
            p.push(self.meter.product(&num, &den, true)?);
        }
        reduce(&mut self.meter, p, &self.phi).map(Cyclotomic)
    }

    pub fn zeta(&mut self, power: u32) -> Result<Cyclotomic<M>, Error> {
        let mut p = vec![Q::ZERO; (power % M) as usize];
        p.push(Q::ONE);
        reduce(&mut self.meter, p, &self.phi).map(Cyclotomic)
    }

    pub fn inverse(&mut self, x: &Cyclotomic<M>) -> Result<Cyclotomic<M>, Error> {
        self.admit(x)?;
        poly::inverse(&mut self.meter, &x.0, &self.phi).map(Cyclotomic)
    }

    pub fn conjugate(&mut self, x: &Cyclotomic<M>) -> Result<Cyclotomic<M>, Error> {
        self.admit(x)?;
        if x.is_rational() {
            return Ok(x.clone());
        }
        let mut p = vec![Q::ZERO; M as usize];
        p[0] = x.0[0].clone();
        for (to, from) in p.iter_mut().rev().zip(&x.0[1..]) {
            *to = from.clone();
        }
        reduce(&mut self.meter, p, &self.phi).map(Cyclotomic)
    }

    pub fn is_real(&mut self, x: &Cyclotomic<M>) -> Result<bool, Error> {
        Ok(self.conjugate(x)? == *x)
    }

    pub fn real(&mut self, x: &Cyclotomic<M>) -> Result<Real<M>, Error> {
        if !self.is_real(x)? {
            return Err(Error::NonRepresentable);
        }
        Ok(Real(x.clone()))
    }

    /// Canonical embedding into any common multiple, e.g. lcm(M, N).
    pub fn embed<const N: u32>(&mut self, x: &Cyclotomic<N>) -> Result<Cyclotomic<M>, Error> {
        if N == 0 || !M.is_multiple_of(N) {
            return Err(Error::IncompatibleField);
        }
        let mut p = vec![Q::ZERO; x.0.len() * (M / N) as usize];
        for (to, c) in p.iter_mut().step_by((M / N) as usize).zip(&x.0) {
            self.meter.admit(c)?;
            *to = c.clone();
        }
        reduce(&mut self.meter, p, &self.phi).map(Cyclotomic)
    }

    /// Return (cos(2π/n), sin(2π/n)). The presence of i is checked, not assumed.
    pub fn trig(&mut self, n: u32) -> Result<(Cyclotomic<M>, Cyclotomic<M>), Error> {
        if !M.is_multiple_of(rotation_field_order(n)?) {
            return Err(Error::IncompatibleField);
        }
        let z = self.zeta(M / n)?;
        let bar = self.conjugate(&z)?;
        let half = self.ratio(&[1], 2)?;
        let minus_i = self.zeta(M / 4 * 3)?;
        let sum = self.add(&z, &bar)?;
        let diff = self.sub(&z, &bar)?;
        let real = self.mul(&diff, &minus_i)?;
        Ok((self.mul(&sum, &half)?, self.mul(&real, &half)?))
    }

    pub fn bounds(&mut self, x: &Cyclotomic<M>, bits: usize) -> Result<ComplexBounds, Error> {
        self.admit(x)?;
        interval::evaluate(self, x, bits)
    }

    /// Comparison with zero for the distinguished real embedding only.
    pub fn real_sign(&mut self, x: &Real<M>) -> Result<Ordering, Error> {
        self.admit(&x.0)?;
        if x.0.is_zero() {
            return Ok(Ordering::Equal);
        }
        if x.0.is_rational() {
            return Ok(x.0.0[0].rational(&mut self.meter)?.sign());
        }
        let mut bits = 32;
        loop {
            let bounds = self.bounds(&x.0, bits)?.real;
            if bounds.lo.sign() == Ordering::Greater {
                return Ok(Ordering::Greater);
            }
            if bounds.hi.sign() == Ordering::Less {
                return Ok(Ordering::Less);
            }
            bits = bits.checked_mul(2).ok_or(Error::InvalidShape)?;
        }
    }
}

impl<const M: u32> Field for CyclotomicField<M> {
    type Element = Cyclotomic<M>;
    fn zero(&self) -> Self::Element {
        Cyclotomic(vec![])
    }
    fn one(&self) -> Self::Element {
        Cyclotomic(vec![Q::ONE])
    }
    fn admit(&mut self, x: &Self::Element) -> Result<(), Error> {
        x.0.iter().try_for_each(|q| self.meter.admit(q))
    }
    fn add(&mut self, a: &Self::Element, b: &Self::Element) -> Result<Self::Element, Error> {
        self.admit(a)?;
        self.admit(b)?;
        add(&mut self.meter, a.0.clone(), &b.0, false).map(Cyclotomic)
    }
    fn sub(&mut self, a: &Self::Element, b: &Self::Element) -> Result<Self::Element, Error> {
        self.admit(a)?;
        self.admit(b)?;
        add(&mut self.meter, a.0.clone(), &b.0, true).map(Cyclotomic)
    }
    fn mul(&mut self, a: &Self::Element, b: &Self::Element) -> Result<Self::Element, Error> {
        self.admit(a)?;
        self.admit(b)?;
        let p = times(&mut self.meter, &a.0, &b.0)?;
        reduce(&mut self.meter, p, &self.phi).map(Cyclotomic)
    }
    fn div(&mut self, a: &Self::Element, b: &Self::Element) -> Result<Self::Element, Error> {
        let inv = self.inverse(b)?;
        self.mul(a, &inv)
    }
}
