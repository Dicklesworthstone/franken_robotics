//! Arithmetic on the same signed little-endian integer that the canonical
//! writer serializes. Signed zero is normalized by every constructor.
use super::{CanonInt as Int, cmp_mag, div_rem_u32, shr_mag, sub_mag_in_place, trailing_zeros_mag};
use std::{
    cmp::Ordering,
    ops::{Add, Mul, Neg, Sub},
};

impl Int {
    #[must_use]
    pub fn bit_len(&self) -> usize {
        self.limbs.last().map_or(0, |top| {
            self.limbs.len() * 32 - top.leading_zeros() as usize
        })
    }

    #[must_use]
    pub fn abs(&self) -> Self {
        Self::from_le_limbs(false, self.limbs.clone())
    }

    #[must_use]
    pub fn trailing_zeros(&self) -> usize {
        trailing_zeros_mag(&self.limbs)
    }

    /// Multiply by a power of two. Only nonzero values require storage.
    #[must_use]
    pub fn times_pow2(&self, bits: usize) -> Self {
        if self.is_zero() || bits == 0 {
            return self.clone();
        }
        let mut out = vec![0; bits / 32];
        let mut carry = 0_u64;
        for &limb in &self.limbs {
            let wide = (u64::from(limb) << (bits % 32)) | carry;
            out.push(wide as u32);
            carry = wide >> 32;
        }
        if carry != 0 {
            out.push(carry as u32);
        }
        Self::from_le_limbs(self.negative, out)
    }

    /// Divide by a power of two, truncating toward zero.
    #[must_use]
    pub fn trunc_pow2(&self, bits: usize) -> Self {
        let mut mag = self.limbs.clone();
        shr_mag(&mut mag, bits);
        Self::from_le_limbs(self.negative, mag)
    }

    #[must_use]
    pub fn magnitude_u64(&self) -> Option<u64> {
        match self.limbs.as_slice() {
            [] => Some(0),
            [x] => Some(u64::from(*x)),
            [lo, hi] => Some((u64::from(*hi) << 32) | u64::from(*lo)),
            _ => None,
        }
    }

    /// Nonnegative greatest common divisor, with gcd(0,0) = 0.
    #[must_use]
    pub fn gcd(&self, rhs: &Self) -> Self {
        if let (Some(mut a), Some(mut b)) = (self.magnitude_u64(), rhs.magnitude_u64()) {
            while b != 0 {
                (a, b) = (b, a % b);
            }
            return Self::from(a);
        }
        if self.is_zero() {
            return rhs.abs();
        }
        if rhs.is_zero() {
            return self.abs();
        }
        let (az, bz) = (self.trailing_zeros(), rhs.trailing_zeros());
        let mut a = self.trunc_pow2(az);
        let mut b = rhs.trunc_pow2(bz);
        a.negative = false;
        b.negative = false;
        loop {
            match cmp_mag(&a.limbs, &b.limbs) {
                Ordering::Equal => return a.times_pow2(az.min(bz)),
                Ordering::Less => std::mem::swap(&mut a, &mut b),
                Ordering::Greater => {}
            }
            sub_mag_in_place(&mut a.limbs, &b.limbs);
            let zeros = a.trailing_zeros();
            shr_mag(&mut a.limbs, zeros);
        }
    }

    /// Truncating quotient and remainder. The remainder has the dividend's
    /// sign. None denotes division by zero.
    #[must_use]
    pub fn div_rem(&self, divisor: &Self) -> Option<(Self, Self)> {
        if divisor.is_zero() {
            return None;
        }
        let neg = self.negative != divisor.negative;
        if cmp_mag(&self.limbs, &divisor.limbs) == Ordering::Less {
            return Some((Self::zero(), self.clone()));
        }
        if let [d] = divisor.limbs.as_slice() {
            let mut q = self.limbs.clone();
            let r = div_rem_u32(&mut q, *d);
            return Some((
                Self::from_le_limbs(neg, q),
                Self::from_le_limbs(self.negative, vec![r]),
            ));
        }
        let scale = self.bit_len() - divisor.bit_len();
        let mut shift = divisor.times_pow2(scale).limbs;
        let mut q = vec![0; 1 + scale / 32];
        let mut rem = self.limbs.clone();
        for bit in (0..=scale).rev() {
            if cmp_mag(&rem, &shift) != Ordering::Less {
                sub_mag_in_place(&mut rem, &shift);
                q[bit / 32] |= 1_u32 << (bit % 32);
                if rem.is_empty() {
                    break;
                }
            }
            shr_mag(&mut shift, 1);
        }
        Some((
            Self::from_le_limbs(neg, q),
            Self::from_le_limbs(self.negative, rem),
        ))
    }

    /// Divide only when there is no remainder.
    #[must_use]
    pub fn divided_exactly(&self, d: &Self) -> Option<Self> {
        if d.is_one() {
            return Some(self.clone());
        }
        let (q, r) = self.div_rem(d)?;
        r.is_zero().then_some(q)
    }

    fn sum(&self, other: &Self, negate_other: bool) -> Self {
        let sign = other.negative != negate_other;
        if self.negative != sign {
            let (big, small, negative) = match cmp_mag(&self.limbs, &other.limbs) {
                Ordering::Equal => return Self::zero(),
                Ordering::Greater => (self, other, self.negative),
                Ordering::Less => (other, self, sign),
            };
            let mut limbs = big.limbs.clone();
            sub_mag_in_place(&mut limbs, &small.limbs);
            return Self::from_le_limbs(negative, limbs);
        }
        let n = self.limbs.len().max(other.limbs.len());
        let mut limbs = Vec::with_capacity(n + 1);
        let mut carry = 0_u64;
        for i in 0..n {
            let a = u64::from(self.limbs.get(i).copied().unwrap_or(0));
            let b = u64::from(other.limbs.get(i).copied().unwrap_or(0));
            let sum = a + b + carry;
            limbs.push(sum as u32);
            carry = sum >> 32;
        }
        if carry != 0 {
            limbs.push(carry as u32);
        }
        Self::from_le_limbs(sign, limbs)
    }
}
impl Add for &Int {
    type Output = Int;
    fn add(self, rhs: Self) -> Int {
        self.sum(rhs, false)
    }
}
impl Sub for &Int {
    type Output = Int;
    fn sub(self, rhs: Self) -> Int {
        self.sum(rhs, true)
    }
}
impl Neg for &Int {
    type Output = Int;
    fn neg(self) -> Int {
        Int::from_le_limbs(!self.negative, self.limbs.clone())
    }
}
impl Mul for &Int {
    type Output = Int;
    fn mul(self, rhs: Self) -> Int {
        if self.is_zero() || rhs.is_zero() {
            return Int::zero();
        }
        let mut result = vec![0_u32; self.limbs.len() + rhs.limbs.len()];
        for (i, &a) in self.limbs.iter().enumerate() {
            let mut carry = 0_u64;
            for (j, &b) in rhs.limbs.iter().enumerate() {
                // (B-1)^2 + 2(B-1) = B^2-1 for B = 2^32.
                let t = u64::from(a) * u64::from(b) + u64::from(result[i + j]) + carry;
                result[i + j] = t as u32;
                carry = t >> 32;
            }
            result[i + rhs.limbs.len()] = carry as u32;
        }
        Int::from_le_limbs(self.negative != rhs.negative, result)
    }
}
