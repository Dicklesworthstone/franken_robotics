use super::{Budget, Error, Int};
use crate::canon::ExactDecimal;
use std::{cmp::Ordering, fmt, str::FromStr};

/// Reduced pair with strictly positive denominator. The sole representation
/// of zero is 0/1. The fields are private so callers cannot bypass reduction.
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub struct Rational {
    numerator: Int,
    denominator: Int,
}

impl Rational {
    /// The numerator and denominator supplied by a caller are inputs, even
    /// when cancellation would make the final fraction small.
    pub fn new(numerator: Int, denominator: Int, budget: &mut Budget) -> Result<Self, Error> {
        budget.check(numerator.bit_len().max(denominator.bit_len()))?;
        Self::reduce(numerator, denominator, budget)
    }

    // Arithmetic on admitted operands may need 2 * cap + 1 intermediate
    // bits. Only these internal transients may skip source admission.
    fn reduce(numerator: Int, denominator: Int, budget: &mut Budget) -> Result<Self, Error> {
        if denominator.is_zero() {
            return Err(Error::DivisionByZero);
        }
        if numerator.is_zero() {
            return Self::canonical(Int::zero(), Int::one(), budget);
        }
        let common = numerator.gcd(&denominator);
        let n = numerator
            .divided_exactly(&common)
            .ok_or(Error::InvalidNumber)?;
        let d = denominator
            .divided_exactly(&common)
            .ok_or(Error::InvalidNumber)?;
        if d.is_negative() {
            Self::canonical(-&n, -&d, budget)
        } else {
            Self::canonical(n, d, budget)
        }
    }

    pub(super) fn canonical(
        numerator: Int,
        denominator: Int,
        budget: &mut Budget,
    ) -> Result<Self, Error> {
        debug_assert!(denominator.is_positive());
        let result = Self {
            numerator,
            denominator,
        };
        budget.admit(&result)?;
        Ok(result)
    }

    #[must_use]
    pub const fn numerator(&self) -> &Int {
        &self.numerator
    }
    #[must_use]
    pub const fn denominator(&self) -> &Int {
        &self.denominator
    }
    #[must_use]
    pub fn is_zero(&self) -> bool {
        self.numerator.is_zero()
    }
    #[must_use]
    pub fn sign(&self) -> Ordering {
        self.numerator.cmp(&Int::zero())
    }

    pub fn parse_design(s: &str, budget: &mut Budget) -> Result<Self, Error> {
        // A turn is already the unit of the exact angle coordinate. Do not
        // multiply by a rounded 2π. Other unit conversions belong upstream.
        let token = s.strip_suffix(" turn").unwrap_or(s);
        if let Some((n, d)) = token.split_once('/') {
            let n = source_integer(n, budget)?;
            let d = source_integer(d, budget)?;
            return Self::new(n, d, budget);
        }
        // Bound the lexical normalization work as well. A decimal mantissa
        // may contain insignificant zeros, and the exponent parser admits
        // padding, so raw byte count alone cannot prove a numeric overflow.
        if token.len() > budget.cap_bits().saturating_mul(2).saturating_add(16) {
            if !token.contains(['.', 'e', 'E']) {
                source_integer(token, budget)?;
            }
            return Err(Error::InvalidNumber);
        }
        let decimal = ExactDecimal::parse(token).map_err(|_| Error::InvalidNumber)?;
        let text = decimal.as_str();
        let Some((whole, fraction)) = text.split_once('.') else {
            let n = source_integer(text, budget)?;
            return Self::canonical(n, Int::one(), budget);
        };
        // The unreduced denominator is 10^n, hence requires > 3n bits.
        budget.check(3 * fraction.len() + 1)?;
        let digits = format!("{}{fraction}", whole.trim_start_matches('-'));
        let n = source_integer(digits.trim_start_matches('0'), budget)?;
        let n = if text.starts_with('-') { -&n } else { n };
        let mut d = Int::one();
        let ten = Int::from(10_u64);
        for _ in 0..fraction.len() {
            d = &d * &ten;
        }
        Self::new(n, d, budget)
    }

    fn check(&self, rhs: &Self, budget: &mut Budget) -> Result<(), Error> {
        budget.admit(self)?;
        budget.admit(rhs)
    }

    fn combine(&self, rhs: &Self, subtract: bool, budget: &mut Budget) -> Result<Self, Error> {
        self.check(rhs, budget)?;
        let lhs = &self.numerator * &rhs.denominator;
        let rhs_num = &rhs.numerator * &self.denominator;
        let num = if subtract {
            &lhs - &rhs_num
        } else {
            &lhs + &rhs_num
        };
        Self::reduce(num, &self.denominator * &rhs.denominator, budget)
    }

    pub fn plus(&self, rhs: &Self, budget: &mut Budget) -> Result<Self, Error> {
        self.combine(rhs, false, budget)
    }
    pub fn minus(&self, rhs: &Self, budget: &mut Budget) -> Result<Self, Error> {
        self.combine(rhs, true, budget)
    }
    pub fn times(&self, rhs: &Self, budget: &mut Budget) -> Result<Self, Error> {
        self.check(rhs, budget)?;
        Self::reduce(
            &self.numerator * &rhs.numerator,
            &self.denominator * &rhs.denominator,
            budget,
        )
    }
    pub fn divide(&self, rhs: &Self, budget: &mut Budget) -> Result<Self, Error> {
        self.check(rhs, budget)?;
        if rhs.is_zero() {
            return Err(Error::DivisionByZero);
        }
        Self::reduce(
            &self.numerator * &rhs.denominator,
            &self.denominator * &rhs.numerator,
            budget,
        )
    }
}

fn source_integer(text: &str, budget: &mut Budget) -> Result<Int, Error> {
    let digits = text.strip_prefix('-').unwrap_or(text);
    if digits.is_empty()
        || (digits.starts_with('0') && digits.len() > 1)
        || !digits.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(Error::InvalidNumber);
    }
    // 10^(n-1) >= 2^(3(n-1)). Reject long tokens before allocating limbs.
    if digits != "0" {
        budget.check((digits.len() - 1).saturating_mul(3).saturating_add(1))?;
    }
    let n = Int::parse_decimal(text).map_err(|_| Error::InvalidNumber)?;
    budget.check(n.bit_len())?;
    Ok(n)
}

impl From<i64> for Rational {
    fn from(n: i64) -> Self {
        Self {
            numerator: Int::from(n),
            denominator: Int::one(),
        }
    }
}
impl FromStr for Rational {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self, Error> {
        Self::parse_design(s, &mut Budget::default())
    }
}
impl fmt::Display for Rational {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.numerator)?;
        if !self.denominator.is_one() {
            write!(f, "/{}", self.denominator)?;
        }
        Ok(())
    }
}
impl Ord for Rational {
    fn cmp(&self, rhs: &Self) -> Ordering {
        (&self.numerator * &rhs.denominator).cmp(&(&rhs.numerator * &self.denominator))
    }
}
impl PartialOrd for Rational {
    fn partial_cmp(&self, rhs: &Self) -> Option<Ordering> {
        Some(self.cmp(rhs))
    }
}
