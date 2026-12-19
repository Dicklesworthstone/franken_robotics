//! Exact rational arithmetic over Q with strict parsing and bit limits (BD-026).

use std::cmp::Ordering;
use std::fmt;

use crate::bigint::{ArithError, BigInt};
use crate::limits::COMPILED_LIMITS;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Rational {
    num: BigInt,
    den: BigInt,
}

impl Default for Rational {
    fn default() -> Self {
        Self::zero()
    }
}

fn parse_part(s: &str, label: &str) -> Result<BigInt, ArithError> {
    BigInt::parse_strict(s).map_err(|e| match e {
        ArithError::LimitsExceeded { bits, limit } => ArithError::LimitsExceeded { bits, limit },
        other => ArithError::InvalidRationalForm(format!("{label}: {other}")),
    })
}

impl Rational {
    pub fn zero() -> Self {
        Self {
            num: BigInt::zero(),
            den: BigInt::one(),
        }
    }
    pub fn one() -> Self {
        Self {
            num: BigInt::one(),
            den: BigInt::one(),
        }
    }

    pub fn from_bigint(n: BigInt) -> Result<Self, ArithError> {
        n.check_limit(COMPILED_LIMITS.max_bigint_bits)?;
        Ok(Self {
            num: n,
            den: BigInt::one(),
        })
    }

    pub fn from_i64(n: i64) -> Self {
        Self {
            num: BigInt::from_i64(n),
            den: BigInt::one(),
        }
    }

    pub fn new(num: BigInt, den: BigInt) -> Result<Self, ArithError> {
        num.check_limit(COMPILED_LIMITS.max_bigint_bits)?;
        den.check_limit(COMPILED_LIMITS.max_bigint_bits)?;
        if den.is_zero() {
            return Err(ArithError::DivisionByZero);
        }
        if num.is_zero() {
            return Ok(Self::zero());
        }
        let (n, d) = if den.is_negative() {
            (num.negate(), den.negate())
        } else {
            (num, den)
        };
        let g = n.gcd(&d)?;
        if g.is_one() {
            return Ok(Self { num: n, den: d });
        }
        let ((rn, _), (rd, _)) = (n.div_rem_trunc(&g)?, d.div_rem_trunc(&g)?);
        rn.check_limit(COMPILED_LIMITS.max_bigint_bits)?;
        rd.check_limit(COMPILED_LIMITS.max_bigint_bits)?;
        Ok(Self { num: rn, den: rd })
    }

    pub fn from_i64_pair(p: i64, q: i64) -> Result<Self, ArithError> {
        Self::new(BigInt::from_i64(p), BigInt::from_i64(q))
    }

    pub fn parse_pair_strict(p_str: &str, q_str: &str) -> Result<Self, ArithError> {
        let (p, q) = (
            parse_part(p_str, "numerator")?,
            parse_part(q_str, "denominator")?,
        );
        if !q.is_positive() {
            return Err(ArithError::InvalidRationalForm(format!(
                "denominator must be positive, got {q_str:?}"
            )));
        }
        let g = p.gcd(&q)?;
        if !g.is_one() {
            return Err(ArithError::InvalidRationalForm(format!(
                "rational {p_str}/{q_str} is not reduced (gcd = {g})"
            )));
        }
        Ok(Self { num: p, den: q })
    }

    pub fn parse_slash_strict(s: &str) -> Result<Self, ArithError> {
        if let Some((p_str, q_str)) = s.split_once('/') {
            if q_str.contains('/') {
                return Err(ArithError::InvalidRationalForm(format!(
                    "multiple '/' in {s:?}"
                )));
            }
            let r = Self::parse_pair_strict(p_str, q_str)?;
            if r.den.is_one() {
                return Err(ArithError::InvalidRationalForm(format!(
                    "whole number must omit '/1' in slash encoding: {s:?}"
                )));
            }
            Ok(r)
        } else {
            Ok(Self {
                num: parse_part(s, "whole rational")?,
                den: BigInt::one(),
            })
        }
    }

    pub fn num(&self) -> &BigInt {
        &self.num
    }
    pub fn den(&self) -> &BigInt {
        &self.den
    }
    pub fn is_zero(&self) -> bool {
        self.num.is_zero()
    }
    pub fn is_negative(&self) -> bool {
        self.num.is_negative()
    }
    pub fn is_positive(&self) -> bool {
        self.num.is_positive()
    }
    pub fn signum(&self) -> i8 {
        self.num.signum()
    }
    pub fn negate(&self) -> Self {
        Self {
            num: self.num.negate(),
            den: self.den.clone(),
        }
    }
    pub fn abs(&self) -> Self {
        Self {
            num: self.num.abs(),
            den: self.den.clone(),
        }
    }

    pub fn recip(&self) -> Result<Self, ArithError> {
        if self.is_zero() {
            return Err(ArithError::DivisionByZero);
        }
        Ok(if self.num.is_negative() {
            Self {
                num: self.den.negate(),
                den: self.num.abs(),
            }
        } else {
            Self {
                num: self.den.clone(),
                den: self.num.clone(),
            }
        })
    }

    pub fn add(&self, rhs: &Self) -> Result<Self, ArithError> {
        if self.is_zero() {
            return Ok(rhs.clone());
        }
        if rhs.is_zero() {
            return Ok(self.clone());
        }
        let g = self.den.gcd(&rhs.den)?;
        let ((d1, _), (d2, _)) = (self.den.div_rem_trunc(&g)?, rhs.den.div_rem_trunc(&g)?);
        Self::new(
            self.num.mul(&d2)?.add(&rhs.num.mul(&d1)?)?,
            d1.mul(&rhs.den)?,
        )
    }

    pub fn sub(&self, rhs: &Self) -> Result<Self, ArithError> {
        self.add(&rhs.negate())
    }

    pub fn mul(&self, rhs: &Self) -> Result<Self, ArithError> {
        if self.is_zero() || rhs.is_zero() {
            return Ok(Self::zero());
        }
        let (g1, g2) = (self.num.gcd(&rhs.den)?, rhs.num.gcd(&self.den)?);
        let ((n1, _), (d2, _)) = (self.num.div_rem_trunc(&g1)?, rhs.den.div_rem_trunc(&g1)?);
        let ((n2, _), (d1, _)) = (rhs.num.div_rem_trunc(&g2)?, self.den.div_rem_trunc(&g2)?);
        Self::new(n1.mul(&n2)?, d1.mul(&d2)?)
    }

    pub fn div(&self, rhs: &Self) -> Result<Self, ArithError> {
        self.mul(&rhs.recip()?)
    }

    pub fn pow_u32(&self, exp: u32) -> Result<Self, ArithError> {
        if exp == 0 {
            return Ok(Self::one());
        }
        if self.is_zero() {
            return Ok(Self::zero());
        }
        Ok(Self {
            num: self.num.pow_u32(exp)?,
            den: self.den.pow_u32(exp)?,
        })
    }

    pub fn floor(&self) -> Result<BigInt, ArithError> {
        self.num.div_floor(&self.den)
    }
    pub fn ceil(&self) -> Result<BigInt, ArithError> {
        self.num.div_ceil(&self.den)
    }

    pub fn to_pair_strings(&self) -> (String, String) {
        (self.num.to_decimal_string(), self.den.to_decimal_string())
    }

    pub fn to_slash_string(&self) -> String {
        if self.den.is_one() {
            self.num.to_decimal_string()
        } else {
            format!(
                "{}/{}",
                self.num.to_decimal_string(),
                self.den.to_decimal_string()
            )
        }
    }
}

impl Ord for Rational {
    fn cmp(&self, other: &Self) -> Ordering {
        if self.signum() != other.signum() {
            return self.signum().cmp(&other.signum());
        }
        if self.den == other.den {
            return self.num.cmp(&other.num);
        }
        self.num
            .mul_unchecked(&other.den)
            .cmp(&other.num.mul_unchecked(&self.den))
    }
}

impl PartialOrd for Rational {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for Rational {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_slash_string())
    }
}
