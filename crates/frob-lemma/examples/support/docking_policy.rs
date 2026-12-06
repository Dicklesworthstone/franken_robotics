//! Exact two-gain policy demonstration, separate from the serialization library.
//!
//! The construction solves the terminal equalities for gains 1 and 2. It does
//! not decide whether the observations separate them or arrive soon enough.

use std::fmt;

use frob_core::proof::Ratio;
use frob_lemma::bundle::docking::ThresholdPolicy;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConstructionError {
    InvalidInput(&'static str),
    ArithmeticOverflow(&'static str),
}

impl fmt::Display for ConstructionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput(message) => f.write_str(message),
            Self::ArithmeticOverflow(operation) => write!(
                f,
                "exact rational {operation} exceeds the demonstration's integer range"
            ),
        }
    }
}

impl std::error::Error for ConstructionError {}

fn overflow(operation: &'static str) -> ConstructionError {
    ConstructionError::ArithmeticOverflow(operation)
}

fn gcd(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

fn signed(
    magnitude: u128,
    negative: bool,
    operation: &'static str,
) -> Result<i128, ConstructionError> {
    if negative && magnitude == (1_u128 << 127) {
        return Ok(i128::MIN);
    }
    let value = i128::try_from(magnitude).map_err(|_| overflow(operation))?;
    Ok(if negative { -value } else { value })
}

fn from_parts(num: i128, den: u128, operation: &'static str) -> Result<Ratio, ConstructionError> {
    if num == 0 {
        return Ok(Ratio::zero());
    }
    let cancel = gcd(num.unsigned_abs(), den);
    let num = signed(num.unsigned_abs() / cancel, num < 0, operation)?;
    let den = den / cancel;
    if den == (1_u128 << 127) {
        return Ratio::new(
            num.checked_neg().ok_or_else(|| overflow(operation))?,
            i128::MIN,
        )
        .map_err(|_| overflow(operation));
    }
    Ratio::new(num, i128::try_from(den).map_err(|_| overflow(operation))?)
        .map_err(|_| overflow(operation))
}

fn scaled_num(num: i128, scale: u128, operation: &'static str) -> Result<i128, ConstructionError> {
    let magnitude = num
        .unsigned_abs()
        .checked_mul(scale)
        .ok_or_else(|| overflow(operation))?;
    signed(magnitude, num < 0, operation)
}

fn add_or_sub(a: Ratio, b: Ratio, subtract: bool) -> Result<Ratio, ConstructionError> {
    let operation = if subtract { "subtraction" } else { "addition" };
    let shared = gcd(a.denom(), b.denom());
    let left = scaled_num(a.numer(), b.denom() / shared, operation)?;
    let right = scaled_num(b.numer(), a.denom() / shared, operation)?;
    let num = if subtract {
        left.checked_sub(right)
    } else {
        left.checked_add(right)
    }
    .ok_or_else(|| overflow(operation))?;
    if num == 0 {
        return Ok(Ratio::zero());
    }
    let cancel = gcd(num.unsigned_abs(), shared);
    let num = signed(num.unsigned_abs() / cancel, num < 0, operation)?;
    let den = (a.denom() / shared)
        .checked_mul(b.denom() / cancel)
        .ok_or_else(|| overflow(operation))?;
    from_parts(num, den, operation)
}

fn add(a: Ratio, b: Ratio) -> Result<Ratio, ConstructionError> {
    add_or_sub(a, b, false)
}

fn sub(a: Ratio, b: Ratio) -> Result<Ratio, ConstructionError> {
    add_or_sub(a, b, true)
}

fn halve(value: Ratio) -> Result<Ratio, ConstructionError> {
    if value.numer() % 2 == 0 {
        from_parts(value.numer() / 2, value.denom(), "division by two")
    } else {
        from_parts(
            value.numer(),
            value
                .denom()
                .checked_mul(2)
                .ok_or_else(|| overflow("division by two"))?,
            "division by two",
        )
    }
}

/// Derive a candidate for gains 1 and 2, with threshold `probe + reading_error`.
/// For each gain g the exact terminal equalities give
/// `u1 = 1/g - 2*probe`, `u2 = probe - 1/g`.
/// No-packet commands are zero; late arrival and overlapping readings can make
/// this candidate fail. Only the independent auditor decides success.
pub fn derive_two_gain_policy(
    command_bound: Ratio,
    reading_error: Ratio,
) -> Result<ThresholdPolicy, ConstructionError> {
    let half = Ratio::new(1, 2).expect("constant nonzero denominator");
    if command_bound < half || command_bound > Ratio::one() {
        return Err(ConstructionError::InvalidInput(
            "expected 1/2 <= command bound <= 1",
        ));
    }
    if reading_error.is_neg() {
        return Err(ConstructionError::InvalidInput(
            "reading error must be nonnegative",
        ));
    }
    let probe = halve(add(command_bound, half)?)?;
    let twice_probe = add(probe, probe)?;
    Ok(ThresholdPolicy {
        probe,
        threshold: add(probe, reading_error)?,
        without_packet: [Ratio::zero(); 2],
        reading_le: [sub(Ratio::one(), twice_probe)?, sub(probe, Ratio::one())?],
        reading_gt: [sub(half, twice_probe)?, sub(probe, half)?],
    })
}
