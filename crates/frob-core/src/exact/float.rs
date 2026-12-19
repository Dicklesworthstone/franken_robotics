//! Exact conversion of finite IEEE-754 storage, including subnormals.
//! Both signs of zero correspond to the single canonical rational zero.
//! The reverse conversion refuses any value that would require rounding.
use super::{Budget, Error, Int, Rational};

#[derive(Clone, Copy)]
struct Format {
    fraction: u32,
    exponent: u32,
}

const F32: Format = Format {
    fraction: 23,
    exponent: 8,
};
const F64: Format = Format {
    fraction: 52,
    exponent: 11,
};

impl Format {
    fn bias(self) -> i32 {
        (1_i32 << (self.exponent - 1)) - 1
    }

    fn decode(self, bits: u64, budget: &mut Budget) -> Result<Rational, Error> {
        let negative = bits >> (self.exponent + self.fraction) != 0;
        let exp_mask = (1_u64 << self.exponent) - 1;
        let exponent = (bits >> self.fraction) & exp_mask;
        if exponent == exp_mask {
            return Err(Error::NonFinite);
        }
        let hidden = 1_u64 << self.fraction;
        let mut significand = bits & (hidden - 1);
        if exponent != 0 {
            significand |= hidden;
        }
        if significand == 0 {
            return Rational::canonical(Int::zero(), Int::one(), budget);
        }
        let zeros = significand.trailing_zeros();
        significand >>= zeros;
        let scale = exponent.max(1) as i32 - self.bias() - self.fraction as i32 + zeros as i32;
        let signed = if negative {
            -(significand as i64)
        } else {
            significand as i64
        };
        let mut n = Int::from(signed);
        let mut d = Int::one();
        if scale >= 0 {
            n = n.times_pow2(scale as usize);
        } else {
            d = d.times_pow2(scale.unsigned_abs() as usize);
        }
        Rational::canonical(n, d, budget)
    }

    fn encode(self, x: &Rational) -> Result<u64, Error> {
        if x.is_zero() {
            return Ok(0);
        }
        let d = x.denominator();
        let n = x.numerator();
        let denominator_bits = d.trailing_zeros();
        let zeros = n.trailing_zeros();
        let significant = n.bit_len() - zeros;
        let precision = self.fraction as usize + 1;
        if d.bit_len() != denominator_bits + 1 || significant > precision {
            return Err(Error::NonRepresentable);
        }
        let shift = i64::try_from(zeros).map_err(|_| Error::NonRepresentable)?
            - i64::try_from(denominator_bits).map_err(|_| Error::NonRepresentable)?;
        let high = shift
            .checked_add(significant as i64 - 1)
            .ok_or(Error::NonRepresentable)?;
        let bias = i64::from(self.bias());
        let floor = 1 - bias - i64::from(self.fraction);
        if high > bias || shift < floor {
            return Err(Error::NonRepresentable);
        }
        let sig = n
            .trunc_pow2(zeros)
            .magnitude_u64()
            .ok_or(Error::NonRepresentable)?;
        let magnitude = if high < 1 - bias {
            sig << (shift - floor)
        } else {
            let exponent = (high + bias) as u64;
            let mask = (1_u64 << self.fraction) - 1;
            (exponent << self.fraction) | ((sig << (precision - significant)) & mask)
        };
        let sign = u64::from(n.is_negative()) << (self.exponent + self.fraction);
        Ok(sign | magnitude)
    }
}

impl Rational {
    pub fn from_f32(x: f32, budget: &mut Budget) -> Result<Self, Error> {
        F32.decode(u64::from(x.to_bits()), budget)
    }
    pub fn from_f64(x: f64, budget: &mut Budget) -> Result<Self, Error> {
        F64.decode(x.to_bits(), budget)
    }
    pub fn to_f32_exact(&self) -> Result<f32, Error> {
        Ok(f32::from_bits(F32.encode(self)? as u32))
    }
    pub fn to_f64_exact(&self) -> Result<f64, Error> {
        Ok(f64::from_bits(F64.encode(self)?))
    }
}
