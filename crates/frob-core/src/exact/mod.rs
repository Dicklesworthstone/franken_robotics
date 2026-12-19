//! D0 arithmetic for decisions on the stored inputs (N13-10).
//!
//! `Int` is the canonical writer's signed 32-bit-limb integer. Exact
//! computations can exchange values directly with artifact writers without
//! changing signs, parsing text or routing through a floating approximation.
//! The independent proof auditor has its own implementation.

mod float;
pub mod linalg;
mod rational;

pub use crate::canon::Int;
use crate::refusal::{Refusal, RefusalCode, Repair, RetryPolicy};
pub use rational::Rational;

pub const HOST_BITS: usize = 4096;
pub const GUARDED_BITS: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exceeded {
    pub expression: String,
    pub ranges: String,
    pub budget_bits: usize,
    pub cap_bits: usize,
}

impl Exceeded {
    #[must_use]
    pub fn refusal(&self) -> Refusal {
        Refusal::new(
            RefusalCode::FrobRef215,
            "Exact evaluation exceeds its declared bit budget",
            "/expression",
            self.budget_bits.to_string(),
            self.cap_bits.to_string(),
            "bits",
            RetryPolicy::AfterChange,
            [
                "Rescale the expression",
                "Narrow the declared input ranges",
                "Split the predicate into factors of lower degree",
                "For host computations, justify a larger declared size in the contract or use the tolerance route labelled Tested",
            ].map(Repair::new).to_vec(),
        ).with_detail(format!("expression={} ranges={} budget_bits={} cap_bits={}",
            self.expression,self.ranges,self.budget_bits,self.cap_bits))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    Budget(Exceeded),
    DivisionByZero,
    InvalidNumber,
    NonFinite,
    NonRepresentable,
    InvalidShape,
    IncompatibleField,
    Singular,
    NotSymmetric,
    ZeroPivot(usize),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Budget(b) => write!(
                f,
                "FROB-REF-215: {} needs {} bits (cap {}, ranges {})",
                b.expression, b.budget_bits, b.cap_bits, b.ranges
            ),
            Self::DivisionByZero => f.write_str("zero denominator"),
            Self::InvalidNumber => f.write_str("invalid exact number"),
            Self::NonFinite => f.write_str("nonfinite stored number"),
            Self::NonRepresentable => {
                f.write_str("number has no exact representation in this format")
            }
            Self::InvalidShape => f.write_str("inconsistent matrix dimensions"),
            Self::IncompatibleField => f.write_str("coefficient belongs to a different field"),
            Self::Singular => f.write_str("linear system has no unique solution"),
            Self::NotSymmetric => f.write_str("LDL requires a symmetric matrix"),
            Self::ZeroPivot(index) => write!(f, "nonzero column below zero scalar pivot {index}"),
        }
    }
}

impl std::error::Error for Error {}

/// The cap applies to each canonical rational and to both parts of its
/// unreduced source. Addition may need a transient product of two inputs
/// plus one carry bit. That transient is never rounded to fit.
#[derive(Clone, Debug)]
pub struct Budget {
    expression: String,
    ranges: String,
    cap_bits: usize,
    peak_bits: usize,
}

impl Default for Budget {
    fn default() -> Self {
        Self::new("host rational", "finite exact inputs", HOST_BITS)
    }
}

impl Budget {
    pub fn new(expression: impl Into<String>, ranges: impl Into<String>, cap_bits: usize) -> Self {
        Self {
            expression: expression.into(),
            ranges: ranges.into(),
            cap_bits,
            peak_bits: 0,
        }
    }

    #[must_use]
    pub const fn cap_bits(&self) -> usize {
        self.cap_bits
    }
    #[must_use]
    pub const fn peak_bits(&self) -> usize {
        self.peak_bits
    }

    pub fn check(&mut self, bits: usize) -> Result<(), Error> {
        self.peak_bits = self.peak_bits.max(bits);
        if bits > self.cap_bits {
            return Err(Error::Budget(Exceeded {
                expression: self.expression.clone(),
                ranges: self.ranges.clone(),
                budget_bits: bits,
                cap_bits: self.cap_bits,
            }));
        }
        Ok(())
    }

    pub fn admit(&mut self, x: &Rational) -> Result<(), Error> {
        self.check(x.numerator().bit_len().max(x.denominator().bit_len()))
    }
}
