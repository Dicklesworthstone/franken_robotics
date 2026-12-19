//! Arbitrary-precision signed integers with strict bit-length limits (BD-026).

use std::cmp::Ordering;
use std::fmt;

use crate::limits::{
    COMPILED_LIMITS, REFUSAL_ARITHMETIC_MALFORMED, RULE_LIMITS_EXCEEDED, RULE_NUM_INT_FORM,
    RULE_NUM_RATIONAL_FORM,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArithError {
    LimitsExceeded { bits: usize, limit: usize },
    InvalidIntForm(String),
    InvalidRationalForm(String),
    DivisionByZero,
    DomainError(String),
}

impl ArithError {
    pub fn rule(&self) -> &'static str {
        match self {
            Self::LimitsExceeded { .. } => RULE_LIMITS_EXCEEDED,
            Self::InvalidIntForm(_) => RULE_NUM_INT_FORM,
            Self::InvalidRationalForm(_) | Self::DivisionByZero | Self::DomainError(_) => {
                RULE_NUM_RATIONAL_FORM
            }
        }
    }

    pub fn refusal(&self) -> Option<&'static str> {
        match self {
            Self::LimitsExceeded { .. } => None,
            _ => Some(REFUSAL_ARITHMETIC_MALFORMED),
        }
    }
}

impl fmt::Display for ArithError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LimitsExceeded { bits, limit } => {
                write!(f, "integer bit length {bits} exceeds limit {limit}")
            }
            Self::InvalidIntForm(m) => write!(f, "invalid integer form: {m}"),
            Self::InvalidRationalForm(m) => write!(f, "invalid rational form: {m}"),
            Self::DivisionByZero => write!(f, "division by zero"),
            Self::DomainError(m) => write!(f, "arithmetic domain error: {m}"),
        }
    }
}

impl std::error::Error for ArithError {}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct BigInt {
    neg: bool,
    limbs: Vec<u32>,
}

impl Default for BigInt {
    fn default() -> Self {
        Self::zero()
    }
}

impl BigInt {
    pub fn zero() -> Self {
        Self {
            neg: false,
            limbs: Vec::new(),
        }
    }
    pub fn one() -> Self {
        Self {
            neg: false,
            limbs: vec![1],
        }
    }
    pub fn from_u64(v: u64) -> Self {
        Self::from_u128(u128::from(v))
    }
    pub fn from_i64(v: i64) -> Self {
        Self::from_i128(i128::from(v))
    }

    pub fn from_u128(mut v: u128) -> Self {
        let mut limbs = Vec::with_capacity(4);
        while v != 0 {
            limbs.push(v as u32);
            v >>= 32;
        }
        Self { neg: false, limbs }
    }

    pub fn from_i128(v: i128) -> Self {
        let mut res = Self::from_u128(v.unsigned_abs());
        res.neg = v < 0;
        res
    }

    pub fn from_parts(neg: bool, limbs: Vec<u32>) -> Result<Self, ArithError> {
        let val = Self::from_parts_unchecked(neg, limbs);
        val.check_limit(COMPILED_LIMITS.max_bigint_bits)?;
        Ok(val)
    }

    pub(crate) fn from_parts_unchecked(neg: bool, mut limbs: Vec<u32>) -> Self {
        trim_limbs(&mut limbs);
        Self {
            neg: neg && !limbs.is_empty(),
            limbs,
        }
    }

    pub fn limbs(&self) -> &[u32] {
        &self.limbs
    }
    pub fn bit_len(&self) -> usize {
        mag_bit_len(&self.limbs)
    }
    pub fn check_limit(&self, max_bits: usize) -> Result<(), ArithError> {
        let bits = self.bit_len();
        if bits > max_bits {
            return Err(ArithError::LimitsExceeded {
                bits,
                limit: max_bits,
            });
        }
        Ok(())
    }

    pub fn is_zero(&self) -> bool {
        self.limbs.is_empty()
    }
    pub fn is_negative(&self) -> bool {
        self.neg && !self.limbs.is_empty()
    }
    pub fn is_positive(&self) -> bool {
        !self.neg && !self.limbs.is_empty()
    }
    pub fn is_one(&self) -> bool {
        !self.neg && self.limbs.len() == 1 && self.limbs[0] == 1
    }
    pub fn signum(&self) -> i8 {
        if self.limbs.is_empty() {
            0
        } else if self.neg {
            -1
        } else {
            1
        }
    }
    pub fn abs(&self) -> Self {
        Self {
            neg: false,
            limbs: self.limbs.clone(),
        }
    }
    pub fn negate(&self) -> Self {
        Self {
            neg: !self.limbs.is_empty() && !self.neg,
            limbs: self.limbs.clone(),
        }
    }

    pub fn parse_strict(s: &str) -> Result<Self, ArithError> {
        Self::parse_strict_with_limit(s, COMPILED_LIMITS.max_bigint_bits)
    }

    pub fn parse_strict_with_limit(s: &str, max_bits: usize) -> Result<Self, ArithError> {
        if s.is_empty() {
            return Err(ArithError::InvalidIntForm("empty string".into()));
        }
        let (neg, digits) = match s.as_bytes() {
            [b'-', rest @ ..] => (true, rest),
            all => (false, all),
        };
        if digits.is_empty() {
            return Err(ArithError::InvalidIntForm("bare minus sign".into()));
        }
        if !digits.iter().all(u8::is_ascii_digit) {
            return Err(ArithError::InvalidIntForm(format!(
                "non-digit byte in {s:?}"
            )));
        }
        if digits.len() > 1 && digits[0] == b'0' {
            return Err(ArithError::InvalidIntForm(format!("leading zero in {s:?}")));
        }
        if digits == b"0" {
            return if neg {
                Err(ArithError::InvalidIntForm("negative zero '-0'".into()))
            } else {
                Ok(Self::zero())
            };
        }
        let min_bits = ((digits.len() - 1).saturating_mul(33_219)) / 10_000 + 1;
        if min_bits > max_bits {
            return Err(ArithError::LimitsExceeded {
                bits: min_bits,
                limit: max_bits,
            });
        }
        let mut limbs = Vec::new();
        for chunk in digits.chunks(9) {
            let (mut val, mut mul) = (0_u32, 1_u32);
            for &b in chunk {
                val = val * 10 + u32::from(b - b'0');
                mul *= 10;
            }
            mul_add_small(&mut limbs, mul, val);
            let bits = mag_bit_len(&limbs);
            if bits > max_bits {
                return Err(ArithError::LimitsExceeded {
                    bits,
                    limit: max_bits,
                });
            }
        }
        Ok(Self::from_parts_unchecked(neg, limbs))
    }

    pub fn to_decimal_string(&self) -> String {
        if self.limbs.is_empty() {
            return "0".into();
        }
        let (mut cur, mut chunks) = (self.limbs.clone(), Vec::new());
        while !cur.is_empty() {
            chunks.push(div_rem_small_in_place(&mut cur, 1_000_000_000));
        }
        let mut out = if self.neg { "-".into() } else { String::new() };
        if let Some(&top) = chunks.last() {
            out.push_str(&top.to_string());
        }
        for &c in chunks.iter().rev().skip(1) {
            out.push_str(&format!("{c:09}"));
        }
        out
    }

    pub fn add(&self, rhs: &Self) -> Result<Self, ArithError> {
        self.add_with_limit(rhs, COMPILED_LIMITS.max_bigint_bits)
    }

    pub fn add_with_limit(&self, rhs: &Self, max_bits: usize) -> Result<Self, ArithError> {
        self.check_limit(max_bits)?;
        rhs.check_limit(max_bits)?;
        let res = self.add_unchecked(rhs);
        res.check_limit(max_bits)?;
        Ok(res)
    }

    pub fn sub(&self, rhs: &Self) -> Result<Self, ArithError> {
        self.sub_with_limit(rhs, COMPILED_LIMITS.max_bigint_bits)
    }

    pub fn sub_with_limit(&self, rhs: &Self, max_bits: usize) -> Result<Self, ArithError> {
        self.add_with_limit(&rhs.negate(), max_bits)
    }

    pub fn mul(&self, rhs: &Self) -> Result<Self, ArithError> {
        self.mul_with_limit(rhs, COMPILED_LIMITS.max_bigint_bits)
    }

    pub fn mul_with_limit(&self, rhs: &Self, max_bits: usize) -> Result<Self, ArithError> {
        self.check_limit(max_bits)?;
        rhs.check_limit(max_bits)?;
        if self.is_zero() || rhs.is_zero() {
            return Ok(Self::zero());
        }
        let min_bits = self.bit_len() + rhs.bit_len() - 1;
        if min_bits > max_bits {
            return Err(ArithError::LimitsExceeded {
                bits: min_bits,
                limit: max_bits,
            });
        }
        let res = self.mul_unchecked(rhs);
        res.check_limit(max_bits)?;
        Ok(res)
    }

    pub(crate) fn mul_unchecked(&self, rhs: &Self) -> Self {
        if self.is_zero() || rhs.is_zero() {
            return Self::zero();
        }
        Self::from_parts_unchecked(self.neg ^ rhs.neg, mul_mag(&self.limbs, &rhs.limbs))
    }

    pub fn div_rem_euclid(&self, rhs: &Self) -> Result<(Self, Self), ArithError> {
        self.div_rem_euclid_with_limit(rhs, COMPILED_LIMITS.max_bigint_bits)
    }

    pub fn div_rem_euclid_with_limit(
        &self,
        rhs: &Self,
        max_bits: usize,
    ) -> Result<(Self, Self), ArithError> {
        self.check_limit(max_bits)?;
        rhs.check_limit(max_bits)?;
        if rhs.is_zero() {
            return Err(ArithError::DivisionByZero);
        }
        if self.is_zero() {
            return Ok((Self::zero(), Self::zero()));
        }
        let (qm, rm) = div_rem_mag(&self.limbs, &rhs.limbs);
        let qt = Self::from_parts_unchecked(self.neg ^ rhs.neg, qm);
        let rt = Self::from_parts_unchecked(self.neg, rm);
        let (q, r) = if rt.is_negative() {
            if rhs.is_positive() {
                (
                    qt.sub_with_limit(&Self::one(), max_bits)?,
                    rt.add_with_limit(rhs, max_bits)?,
                )
            } else {
                (
                    qt.add_with_limit(&Self::one(), max_bits)?,
                    rt.sub_with_limit(rhs, max_bits)?,
                )
            }
        } else {
            (qt, rt)
        };
        q.check_limit(max_bits)?;
        r.check_limit(max_bits)?;
        Ok((q, r))
    }

    pub fn div_rem_trunc(&self, rhs: &Self) -> Result<(Self, Self), ArithError> {
        self.check_limit(COMPILED_LIMITS.max_bigint_bits)?;
        rhs.check_limit(COMPILED_LIMITS.max_bigint_bits)?;
        if rhs.is_zero() {
            return Err(ArithError::DivisionByZero);
        }
        if self.is_zero() {
            return Ok((Self::zero(), Self::zero()));
        }
        let (qm, rm) = div_rem_mag(&self.limbs, &rhs.limbs);
        Ok((
            Self::from_parts(self.neg ^ rhs.neg, qm)?,
            Self::from_parts(self.neg, rm)?,
        ))
    }

    pub fn div_floor(&self, rhs: &Self) -> Result<Self, ArithError> {
        if rhs.is_zero() {
            return Err(ArithError::DivisionByZero);
        }
        let res = self.div_floor_unchecked(rhs);
        res.check_limit(COMPILED_LIMITS.max_bigint_bits)?;
        Ok(res)
    }

    pub fn div_ceil(&self, rhs: &Self) -> Result<Self, ArithError> {
        if rhs.is_zero() {
            return Err(ArithError::DivisionByZero);
        }
        let res = self.div_ceil_unchecked(rhs);
        res.check_limit(COMPILED_LIMITS.max_bigint_bits)?;
        Ok(res)
    }

    pub fn gcd(&self, rhs: &Self) -> Result<Self, ArithError> {
        self.check_limit(COMPILED_LIMITS.max_bigint_bits)?;
        rhs.check_limit(COMPILED_LIMITS.max_bigint_bits)?;
        let (mut a, mut b) = (self.limbs.clone(), rhs.limbs.clone());
        while !b.is_empty() {
            let (_, r) = div_rem_mag(&a, &b);
            a = b;
            b = r;
        }
        Self::from_parts(false, a)
    }

    pub fn shl_bits(&self, bits: usize) -> Result<Self, ArithError> {
        self.shl_bits_with_limit(bits, COMPILED_LIMITS.max_bigint_bits)
    }

    pub fn shl_bits_with_limit(&self, bits: usize, max_bits: usize) -> Result<Self, ArithError> {
        self.check_limit(max_bits)?;
        if self.is_zero() || bits == 0 {
            return Ok(self.clone());
        }
        let new_bits = self.bit_len().saturating_add(bits);
        if new_bits > max_bits {
            return Err(ArithError::LimitsExceeded {
                bits: new_bits,
                limit: max_bits,
            });
        }
        Ok(self.shl_bits_unchecked(bits))
    }

    pub(crate) fn shl_bits_unchecked(&self, bits: usize) -> Self {
        if self.is_zero() || bits == 0 {
            return self.clone();
        }
        Self::from_parts_unchecked(self.neg, shl_mag(&self.limbs, bits))
    }

    fn shr_directed(&self, bits: usize, ceil: bool) -> Self {
        if self.is_zero() || bits == 0 {
            return self.clone();
        }
        let (q_mag, sticky) = shr_mag_with_sticky(&self.limbs, bits);
        let mag = if sticky && (self.neg != ceil) {
            add_mag(&q_mag, &[1])
        } else {
            q_mag
        };
        Self::from_parts_unchecked(self.neg, mag)
    }

    pub fn shr_floor_bits(&self, bits: usize) -> Self {
        self.shr_directed(bits, false)
    }
    pub fn shr_ceil_bits(&self, bits: usize) -> Self {
        self.shr_directed(bits, true)
    }

    pub fn pow_u32(&self, mut exp: u32) -> Result<Self, ArithError> {
        self.check_limit(COMPILED_LIMITS.max_bigint_bits)?;
        if exp == 0 || self.is_one() {
            return Ok(Self::one());
        }
        if self.is_zero() {
            return Ok(Self::zero());
        }
        if self.neg && self.limbs == [1] {
            return Ok(if exp & 1 == 0 {
                Self::one()
            } else {
                self.clone()
            });
        }
        let min_bits = (self.bit_len() - 1)
            .saturating_mul(exp as usize)
            .saturating_add(1);
        if min_bits > COMPILED_LIMITS.max_bigint_bits {
            return Err(ArithError::LimitsExceeded {
                bits: min_bits,
                limit: COMPILED_LIMITS.max_bigint_bits,
            });
        }
        let (mut base, mut acc) = (self.clone(), Self::one());
        while exp > 0 {
            if exp & 1 == 1 {
                acc = acc.mul(&base)?;
            }
            exp >>= 1;
            if exp > 0 {
                base = base.mul(&base)?;
            }
        }
        Ok(acc)
    }

    pub fn isqrt_floor(&self) -> Result<Self, ArithError> {
        if self.is_negative() {
            return Err(ArithError::DomainError(
                "square root of negative integer".into(),
            ));
        }
        let res = self.isqrt_floor_unchecked();
        res.check_limit(COMPILED_LIMITS.max_bigint_bits)?;
        Ok(res)
    }

    pub fn isqrt_ceil(&self) -> Result<Self, ArithError> {
        let floor = self.isqrt_floor()?;
        if &floor.mul_unchecked(&floor) == self {
            Ok(floor)
        } else {
            floor.add(&Self::one())
        }
    }

    pub(crate) fn div_floor_unchecked(&self, rhs: &Self) -> Self {
        let (qm, rm) = div_rem_mag(&self.limbs, &rhs.limbs);
        let qt = Self::from_parts_unchecked(self.neg ^ rhs.neg, qm);
        if !rm.is_empty() && (self.neg ^ rhs.neg) {
            qt.sub_unchecked(&Self::one())
        } else {
            qt
        }
    }

    pub(crate) fn div_ceil_unchecked(&self, rhs: &Self) -> Self {
        let (qm, rm) = div_rem_mag(&self.limbs, &rhs.limbs);
        let qt = Self::from_parts_unchecked(self.neg ^ rhs.neg, qm);
        if !rm.is_empty() && !(self.neg ^ rhs.neg) {
            qt.add_unchecked(&Self::one())
        } else {
            qt
        }
    }

    pub(crate) fn add_unchecked(&self, rhs: &Self) -> Self {
        if self.neg == rhs.neg {
            return Self::from_parts_unchecked(self.neg, add_mag(&self.limbs, &rhs.limbs));
        }
        match cmp_mag(&self.limbs, &rhs.limbs) {
            Ordering::Equal => Self::zero(),
            Ordering::Greater => {
                Self::from_parts_unchecked(self.neg, sub_mag(&self.limbs, &rhs.limbs))
            }
            Ordering::Less => Self::from_parts_unchecked(rhs.neg, sub_mag(&rhs.limbs, &self.limbs)),
        }
    }

    pub(crate) fn sub_unchecked(&self, rhs: &Self) -> Self {
        self.add_unchecked(&rhs.negate())
    }

    pub(crate) fn isqrt_floor_unchecked(&self) -> Self {
        debug_assert!(!self.is_negative());
        Self::from_parts_unchecked(false, isqrt_mag(&self.limbs))
    }

    pub(crate) fn isqrt_ceil_unchecked(&self) -> Self {
        let floor = self.isqrt_floor_unchecked();
        if &floor.mul_unchecked(&floor) == self {
            floor
        } else {
            floor.add_unchecked(&Self::one())
        }
    }
}

impl Ord for BigInt {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self.is_negative(), other.is_negative()) {
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            (false, false) => cmp_mag(&self.limbs, &other.limbs),
            (true, true) => cmp_mag(&other.limbs, &self.limbs),
        }
    }
}

impl PartialOrd for BigInt {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for BigInt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_decimal_string())
    }
}

fn trim_limbs(limbs: &mut Vec<u32>) {
    while limbs.last() == Some(&0) {
        limbs.pop();
    }
}

fn mag_bit_len(limbs: &[u32]) -> usize {
    limbs.last().map_or(0, |&top| {
        (limbs.len() - 1) * 32 + (32 - top.leading_zeros() as usize)
    })
}

fn cmp_mag(a: &[u32], b: &[u32]) -> Ordering {
    a.len().cmp(&b.len()).then_with(|| {
        a.iter()
            .rev()
            .zip(b.iter().rev())
            .find_map(|(x, y)| match x.cmp(y) {
                Ordering::Equal => None,
                ord => Some(ord),
            })
            .unwrap_or(Ordering::Equal)
    })
}

fn add_mag(a: &[u32], b: &[u32]) -> Vec<u32> {
    let n = a.len().max(b.len());
    let (mut out, mut carry) = (Vec::with_capacity(n + 1), 0_u64);
    for i in 0..n {
        let sum = u64::from(*a.get(i).unwrap_or(&0)) + u64::from(*b.get(i).unwrap_or(&0)) + carry;
        out.push(sum as u32);
        carry = sum >> 32;
    }
    if carry != 0 {
        out.push(carry as u32);
    }
    trim_limbs(&mut out);
    out
}

fn sub_mag(a: &[u32], b: &[u32]) -> Vec<u32> {
    let (mut out, mut borrow) = (Vec::with_capacity(a.len()), 0_i64);
    for (i, &limb) in a.iter().enumerate() {
        let mut diff = i64::from(limb) - i64::from(*b.get(i).unwrap_or(&0)) - borrow;
        if diff < 0 {
            diff += 1_i64 << 32;
            borrow = 1;
        } else {
            borrow = 0;
        }
        out.push(diff as u32);
    }
    debug_assert_eq!(borrow, 0);
    trim_limbs(&mut out);
    out
}

fn mul_add_small(limbs: &mut Vec<u32>, mul: u32, add: u32) {
    let (m, mut carry) = (u64::from(mul), u64::from(add));
    for limb in limbs.iter_mut() {
        let prod = u64::from(*limb) * m + carry;
        *limb = prod as u32;
        carry = prod >> 32;
    }
    if carry != 0 {
        limbs.push(carry as u32);
    }
    trim_limbs(limbs);
}

fn div_rem_small_in_place(limbs: &mut Vec<u32>, divisor: u32) -> u32 {
    let (d, mut rem) = (u64::from(divisor), 0_u64);
    for limb in limbs.iter_mut().rev() {
        let cur = (rem << 32) | u64::from(*limb);
        *limb = (cur / d) as u32;
        rem = cur % d;
    }
    trim_limbs(limbs);
    rem as u32
}

fn mul_mag(a: &[u32], b: &[u32]) -> Vec<u32> {
    if a.is_empty() || b.is_empty() {
        return Vec::new();
    }
    let mut out = vec![0_u32; a.len() + b.len()];
    for (i, &ai) in a.iter().enumerate() {
        let ai64 = u64::from(ai);
        if ai64 == 0 {
            continue;
        }
        let mut carry = 0_u64;
        for (j, &bj) in b.iter().enumerate() {
            let cur = u64::from(out[i + j]) + ai64 * u64::from(bj) + carry;
            out[i + j] = cur as u32;
            carry = cur >> 32;
        }
        out[i + b.len()] = carry as u32;
    }
    trim_limbs(&mut out);
    out
}

fn shl_mag(a: &[u32], bits: usize) -> Vec<u32> {
    if a.is_empty() {
        return Vec::new();
    }
    let (ws, bs) = (bits / 32, (bits % 32) as u32);
    let mut out = vec![0_u32; ws + a.len() + usize::from(bs > 0)];
    if bs == 0 {
        out[ws..ws + a.len()].copy_from_slice(a);
    } else {
        let mut carry = 0_u32;
        for (i, &limb) in a.iter().enumerate() {
            out[ws + i] = (limb << bs) | carry;
            carry = limb >> (32 - bs);
        }
        if carry != 0 {
            out[ws + a.len()] = carry;
        }
    }
    trim_limbs(&mut out);
    out
}

fn shr_mag_with_sticky(a: &[u32], bits: usize) -> (Vec<u32>, bool) {
    if a.is_empty() {
        return (Vec::new(), false);
    }
    let (ws, bs) = (bits / 32, (bits % 32) as u32);
    if ws >= a.len() {
        return (Vec::new(), true);
    }
    let sticky = a[..ws].iter().any(|&w| w != 0) || (bs > 0 && (a[ws] & ((1_u32 << bs) - 1)) != 0);
    let rem_len = a.len() - ws;
    let mut out = vec![0_u32; rem_len];
    if bs == 0 {
        out.copy_from_slice(&a[ws..]);
    } else {
        for i in 0..rem_len {
            let hi = if ws + i + 1 < a.len() {
                a[ws + i + 1] << (32 - bs)
            } else {
                0
            };
            out[i] = (a[ws + i] >> bs) | hi;
        }
    }
    trim_limbs(&mut out);
    (out, sticky)
}

/// Knuth's Algorithm D (TAOCP Vol. 2, §4.3.1) for unsigned base-`2^32` division.
fn div_rem_mag(u: &[u32], v: &[u32]) -> (Vec<u32>, Vec<u32>) {
    debug_assert!(!v.is_empty());
    match cmp_mag(u, v) {
        Ordering::Less => return (Vec::new(), u.to_vec()),
        Ordering::Equal => return (vec![1], Vec::new()),
        Ordering::Greater => {}
    }
    let n = v.len();
    if n == 1 {
        let mut q = u.to_vec();
        let rem = div_rem_small_in_place(&mut q, v[0]);
        return (q, if rem == 0 { Vec::new() } else { vec![rem] });
    }
    const BASE: u64 = 1_u64 << 32;
    let m = u.len() - n;
    let s = v[n - 1].leading_zeros();
    let vn = if s == 0 {
        v.to_vec()
    } else {
        shl_mag(v, s as usize)
    };
    let mut un = if s == 0 {
        u.to_vec()
    } else {
        shl_mag(u, s as usize)
    };
    un.resize(m + n + 1, 0);
    let (mut q, vn1, vn2) = (
        vec![0_u32; m + 1],
        u64::from(vn[n - 1]),
        u64::from(vn[n - 2]),
    );
    for j in (0..=m).rev() {
        let num = (u64::from(un[j + n]) << 32) | u64::from(un[j + n - 1]);
        let (mut qhat, mut rhat) = (num / vn1, num % vn1);
        if qhat >= BASE {
            qhat = BASE - 1;
            rhat = num - qhat * vn1;
        }
        while rhat < BASE && qhat * vn2 > (rhat << 32) | u64::from(un[j + n - 2]) {
            qhat -= 1;
            rhat += vn1;
        }
        let mut borrow = 0_i128;
        for i in 0..n {
            let p = u128::from(qhat) * u128::from(vn[i]);
            let t = i128::from(un[j + i]) - borrow - (p as u32 as i128);
            un[j + i] = t as u32;
            borrow = ((p >> 32) as i128) - (t >> 32);
        }
        let t = i128::from(un[j + n]) - borrow;
        un[j + n] = t as u32;
        if t < 0 {
            qhat -= 1;
            let mut carry = 0_u64;
            for i in 0..n {
                let sum = u64::from(un[j + i]) + u64::from(vn[i]) + carry;
                un[j + i] = sum as u32;
                carry = sum >> 32;
            }
            un[j + n] = un[j + n].wrapping_add(carry as u32);
        }
        q[j] = qhat as u32;
    }
    un.truncate(n);
    trim_limbs(&mut un);
    let r = if s == 0 {
        un
    } else {
        shr_mag_with_sticky(&un, s as usize).0
    };
    trim_limbs(&mut q);
    (q, r)
}

fn isqrt_mag(n: &[u32]) -> Vec<u32> {
    if n.is_empty() {
        return Vec::new();
    }
    let mut x = shl_mag(&[1], mag_bit_len(n).div_ceil(2));
    loop {
        let (q, _) = div_rem_mag(n, &x);
        let (next, _) = shr_mag_with_sticky(&add_mag(&x, &q), 1);
        if cmp_mag(&next, &x) != Ordering::Less {
            return x;
        }
        x = next;
    }
}
