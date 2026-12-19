//! D0 host polynomial predicates on the values actually stored in binary32.
//! The tree fixes both the polynomial and its single-precision evaluation
//! order. A rounded comparison is a distinct, explicit policy.

mod budget;
mod guarded;

use crate::exact::{Error, Int};
use std::cmp::Ordering;

pub type Sign = Ordering;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PredicateClass {
    Exact,
    Guarded,
    Plain,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Comparator {
    Less,
    LessEq,
    Equal,
}

impl Comparator {
    #[must_use]
    pub const fn accepts(self, sign: Sign) -> bool {
        match self {
            Self::Less => sign.is_lt(),
            Self::LessEq => !sign.is_gt(),
            Self::Equal => sign.is_eq(),
        }
    }
}

/// Zero is always allowed. Other finite magnitudes must lie in [2^lo, 2^hi].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InputRange {
    pub lo: i16,
    pub hi: i16,
}

impl InputRange {
    fn contains(self, x: f32) -> bool {
        fn power(e: i16) -> u32 {
            if e < -126 {
                1 << (e + 149)
            } else {
                ((e + 127) as u32) << 23
            }
        }
        let magnitude = x.to_bits() & 0x7fff_ffff;
        magnitude == 0 || (power(self.lo)..=power(self.hi)).contains(&magnitude)
    }
}

/// Leaves are stored values, including the coefficients. Operations are
/// separate IEEE additions, subtractions and multiplications, never fused.
#[derive(Clone, Copy, Debug)]
pub enum Polynomial<'a> {
    Input(usize),
    Constant(f32),
    Add(&'a Self, &'a Self),
    Sub(&'a Self, &'a Self),
    Mul(&'a Self, &'a Self),
}

#[derive(Clone, Copy, Debug)]
pub struct PredicateSpec<'a> {
    pub id: &'a str,
    pub polynomial: Polynomial<'a>,
    pub inputs: &'a [InputRange],
    pub comparator: Comparator,
    pub class: PredicateClass,
    pub outcome: &'a str,
}

/// The polynomial branch of the half-angle comparison for two joint
/// coordinates [cos, sin, cos_limit, sin_limit]. A caller must separately
/// handle the antipodal endpoint before applying this comparison.
pub const JOINT_LIMIT: PredicateSpec<'static> = {
    use Polynomial::{Add, Constant, Input, Mul, Sub};
    PredicateSpec {
        id: "s*(1+c_lim)-s_lim*(1+c)",
        polynomial: Sub(
            &Mul(&Input(1), &Add(&Constant(1.0), &Input(2))),
            &Mul(&Input(3), &Add(&Constant(1.0), &Input(0))),
        ),
        inputs: &[InputRange { lo: -40, hi: 0 }; 4],
        comparator: Comparator::LessEq,
        class: PredicateClass::Guarded,
        outcome: "joint at or below the limit within this branch",
    }
};

/// Squared Cayley admission threshold stored in the binary32 manifest.
/// The binary64 stepping API retains its own stored binary64 coefficient.
pub const CAYLEY_KAPPA: f32 = f32::from_bits(0x3d23_d70a);

/// Spatial [ω_x, ω_y, ω_z, h] with nonnegative step duration in seconds.
/// Step validation and any subdivision remain the integrator's job.
pub const CAYLEY_STEP: PredicateSpec<'static> = {
    use Polynomial::{Add, Constant, Input, Mul, Sub};
    const RATE: InputRange = InputRange { lo: -20, hi: 10 };
    PredicateSpec {
        id: "(x*x+y*y+z*z)*(h*h)-kappa",
        polynomial: Sub(
            &Mul(
                &Add(
                    &Add(&Mul(&Input(0), &Input(0)), &Mul(&Input(1), &Input(1))),
                    &Mul(&Input(2), &Input(2)),
                ),
                &Mul(&Input(3), &Input(3)),
            ),
            &Constant(CAYLEY_KAPPA),
        ),
        inputs: &[RATE, RATE, RATE, InputRange { lo: -14, hi: -4 }],
        comparator: Comparator::LessEq,
        class: PredicateClass::Guarded,
        outcome: "Cayley substep admitted",
    }
};

#[derive(Clone, Copy, Debug)]
pub struct Predicate<'a> {
    spec: PredicateSpec<'a>,
    budget_bits: usize,
    operations: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Route {
    Exact,
    Fast,
    Fallback,
    OutOfRange,
    Plain,
}

#[derive(Clone, Copy, Debug)]
pub struct Decision {
    pub sign: Sign,
    pub accepted: bool,
    pub route: Route,
    pub rounded: f32,
    pub bound: f32,
}

/// The exact value is coefficient × 2^exponent. Nonzero results have odd
/// coefficients. The high-water mark includes a sign bit and every shift
/// and unreduced intermediate, even if all high bits ultimately cancel.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Dyadic {
    pub coefficient: Int,
    pub exponent: i32,
    pub peak_bits: usize,
}

impl Dyadic {
    #[must_use]
    pub fn sign(&self) -> Sign {
        self.coefficient.cmp(&Int::zero())
    }

    fn atom(x: f32) -> Self {
        let bits = x.to_bits();
        let biased = (bits >> 23) & 0xff;
        let mantissa = (bits & 0x7f_ffff) | (u32::from(biased != 0) << 23);
        let shift = if mantissa == 0 {
            0
        } else {
            mantissa.trailing_zeros()
        };
        let n = i64::from(mantissa >> shift);
        let exponent = if n == 0 {
            0
        } else {
            biased.max(1) as i32 - 150 + shift as i32
        };
        let coefficient = Int::from(if x.is_sign_negative() { -n } else { n });
        Self {
            peak_bits: coefficient.bit_len() + 1,
            coefficient,
            exponent,
        }
    }

    fn align(&mut self, scale: i32) {
        if self.exponent > scale && !self.coefficient.is_zero() {
            self.coefficient = self
                .coefficient
                .times_pow2((self.exponent - scale) as usize);
            self.peak_bits = self.peak_bits.max(self.coefficient.bit_len() + 1);
        }
    }

    fn combine(mut left: Self, mut right: Self, op: Polynomial<'_>) -> Self {
        let (mut coefficient, mut exponent) = if matches!(op, Polynomial::Mul(_, _)) {
            (
                &left.coefficient * &right.coefficient,
                left.exponent + right.exponent,
            )
        } else {
            let scale = if left.coefficient.is_zero() {
                right.exponent
            } else if right.coefficient.is_zero() {
                left.exponent
            } else {
                left.exponent.min(right.exponent)
            };
            left.align(scale);
            right.align(scale);
            let n = if matches!(op, Polynomial::Add(_, _)) {
                &left.coefficient + &right.coefficient
            } else {
                &left.coefficient - &right.coefficient
            };
            (n, scale)
        };
        let peak_bits = left
            .peak_bits
            .max(right.peak_bits)
            .max(coefficient.bit_len() + 1);
        if coefficient.is_zero() {
            exponent = 0;
        } else {
            let trailing = coefficient.trailing_zeros();
            if trailing != 0 {
                coefficient = coefficient.trunc_pow2(trailing);
                exponent += trailing as i32;
            }
        }
        Self {
            coefficient,
            exponent,
            peak_bits,
        }
    }
}

impl Polynomial<'_> {
    fn exact(self, values: &[f32]) -> Dyadic {
        match self {
            Self::Input(i) => Dyadic::atom(values[i]),
            Self::Constant(x) => Dyadic::atom(x),
            Self::Add(a, b) | Self::Sub(a, b) | Self::Mul(a, b) => {
                Dyadic::combine(a.exact(values), b.exact(values), self)
            }
        }
    }
}

impl<'a> Predicate<'a> {
    #[must_use]
    pub const fn spec(&self) -> PredicateSpec<'a> {
        self.spec
    }

    #[must_use]
    pub const fn budget_bits(&self) -> usize {
        self.budget_bits
    }

    #[must_use]
    pub const fn operations(&self) -> usize {
        self.operations
    }

    fn validate(&self, values: &[f32]) -> Result<bool, Error> {
        if values.len() != self.spec.inputs.len() {
            return Err(Error::InvalidShape);
        }
        let mut inside = true;
        for (&value, &range) in values.iter().zip(self.spec.inputs) {
            if !value.is_finite() {
                return Err(Error::NonFinite);
            }
            inside &= range.contains(value);
        }
        Ok(inside)
    }

    /// Unbounded stored-input oracle, also valid outside the declared box.
    pub fn exact_value(&self, values: &[f32]) -> Result<Dyadic, Error> {
        self.validate(values)?;
        Ok(self.spec.polynomial.exact(values))
    }

    pub fn sign_exact(&self, values: &[f32]) -> Result<Sign, Error> {
        Ok(self.exact_value(values)?.sign())
    }
}

/// One-shot oracle. For repeated evaluations derive the predicate once.
pub fn sign_exact(mut spec: PredicateSpec<'_>, values: &[f32]) -> Result<Sign, Error> {
    spec.class = PredicateClass::Exact;
    Predicate::derive(spec)?.sign_exact(values)
}
