//! Bounded body-velocity Cayley steps (`BD-011`, `N13-11`, `FROB-REF-212`).
//!
//! Admission evaluates the degree-four polynomial on the exact values of the
//! stored binary64 operands. It does not round `omega * h`, a dot product, or a
//! square root before deciding which side of the bound contains the step.

use fs_ga::{GaError, Se3, So3, So3Tangent, Twist, Vec3};
use fs_math::det;

use crate::traits::{LieError, LieGroup};

/// IEEE-754 binary64 encoding of the normative squared angular step bound.
pub const CAYLEY_BOUND_SQUARED_BITS: u64 = 0x3fa4_7ae1_47ae_147b;

/// The stored binary64 value nearest `0.04`, used as an exact dyadic bound.
pub const CAYLEY_BOUND_SQUARED: f64 = f64::from_bits(CAYLEY_BOUND_SQUARED_BITS);

/// An oversized Cayley step and an actually admitted angular subdivision.
///
/// Apply each substep with the original body velocity and
/// `substep_seconds = step_seconds / (substeps as f64)`, rechecking admission
/// if the velocity changes. This payload does not promise that the linear
/// increment or resulting pose fits the host representation. No substeps have
/// been applied when this refusal is returned.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CayleyBound {
    /// Stored angular velocity components in radians per second.
    pub omega: [f64; 3],
    /// Requested finite, nonnegative time interval in seconds.
    pub step_seconds: f64,
    /// Finite approximate `norm(omega) * step_seconds`, for diagnostics only.
    /// This rounded value never determines admission or the returned count.
    pub omega_h: f64,
    /// Smallest `u64` count whose actual stored division admits the step.
    /// Counts above `2^53` are checked after their conversion to binary64.
    pub substeps: u64,
    /// The positive stored division `step_seconds / (substeps as f64)`.
    /// Its angular increment satisfies the exact predicate.
    pub substep_seconds: f64,
}

/// A requested angular step cannot be planned within the `u64` count domain.
///
/// Even `step_seconds / (u64::MAX as f64)` violates the exact angular bound.
/// This is an unsupported subdivision range, not a singular pose or a
/// `FROB-REF-212` payload containing a falsely admitting saturated count.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CayleySubdivisionLimit {
    pub omega: [f64; 3],
    pub step_seconds: f64,
    pub maximum_substeps: u64,
}

/// Apply the body-frame increment `g * cay(h * xi)` with exact angular admission.
///
/// Time must be finite and nonnegative; negate `xi` to reverse the motion.
/// Both signed zeros return the original pose unchanged after checking that all
/// velocity components are finite. An oversized step returns
/// [`LieError::CayleyBound`] with an admitting angular subdivision, or
/// [`LieError::CayleySubdivisionLimit`] if no `u64` count suffices.
#[inline]
pub fn cay_step<G: LieGroup>(g: G, xi: G::Algebra, h: f64) -> Result<G, LieError> {
    g.cay_step(xi, h)
}

/// Decide whether the exact stored-input value `sum(omega_i^2) * h^2` is at
/// most [`CAYLEY_BOUND_SQUARED`], including equality.
///
/// All finite angular components, including subnormals, are supported. The
/// time step must be finite and nonnegative. This checks angular admission
/// only; it does not construct or validate a pose or linear increment.
pub fn cayley_admitted(omega: Vec3, h: f64) -> Result<bool, LieError> {
    let omega = [omega.x, omega.y, omega.z];
    finite_vector(omega, 0, "Cayley step angular velocity")?;
    finite_step(h)?;
    Ok(exact_admitted(omega, h))
}

pub(crate) fn so3_step(g: So3, velocity: So3Tangent, h: f64) -> Result<So3, LieError> {
    require_admitted(velocity.angular, h)?;
    if h == 0.0 {
        return Ok(g);
    }
    let increment = <So3 as LieGroup>::cay(So3Tangent::new(velocity.angular.scale(h)))?;
    <So3 as LieGroup>::compose(g, increment)
}

pub(crate) fn se3_step(g: Se3, velocity: Twist, h: f64) -> Result<Se3, LieError> {
    finite_vector(
        [velocity.linear.x, velocity.linear.y, velocity.linear.z],
        3,
        "Cayley step linear velocity",
    )?;
    require_admitted(velocity.angular, h)?;
    if h == 0.0 {
        return Ok(g);
    }
    let increment = <Se3 as LieGroup>::cay(Twist::new(
        velocity.angular.scale(h),
        velocity.linear.scale(h),
    ))?;
    <Se3 as LieGroup>::compose(g, increment)
}

fn finite_step(h: f64) -> Result<(), LieError> {
    if h.is_finite() && h >= 0.0 {
        Ok(())
    } else {
        Err(LieError::InvalidStep { step_seconds: h })
    }
}

fn finite_vector(values: [f64; 3], offset: usize, context: &'static str) -> Result<(), LieError> {
    for (index, value) in values.into_iter().enumerate() {
        if !value.is_finite() {
            return Err(GaError::NonFinite {
                context,
                index: index + offset,
            }
            .into());
        }
    }
    Ok(())
}

pub(crate) fn require_admitted(omega: Vec3, h: f64) -> Result<(), LieError> {
    if cayley_admitted(omega, h)? {
        return Ok(());
    }
    let omega = [omega.x, omega.y, omega.z];
    let omega_h = approximate_angular_step(omega, h);
    // This estimate is only a search seed. Saturating float-to-integer
    // conversion cannot produce a recommendation without an exact recheck.
    let candidate = ((omega_h / 0.2).ceil() as u64).max(2);
    let admits = |count| exact_admitted(omega, h / (count as f64));
    let mut lower = 1; // The original step is known to fail.
    let mut upper;
    if admits(candidate) {
        if candidate == 2 || !admits(candidate - 1) {
            return Err(bound_refusal(omega, h, omega_h, candidate));
        }
        upper = candidate - 1;
    } else {
        if candidate < u64::MAX && admits(candidate + 1) {
            return Err(bound_refusal(omega, h, omega_h, candidate + 1));
        }
        if candidate == u64::MAX || !admits(u64::MAX) {
            return Err(LieError::CayleySubdivisionLimit(CayleySubdivisionLimit {
                omega,
                step_seconds: h,
                maximum_substeps: u64::MAX,
            }));
        }
        lower = candidate;
        upper = u64::MAX;
    }
    // Integer conversion and division are monotone, including plateaus above
    // 2^53 and subnormal results. Search for the first actually admitted stored
    // step, rather than trusting ceil(norm(omega) * h / 0.2).
    while upper - lower > 1 {
        let middle = lower + (upper - lower) / 2;
        if admits(middle) {
            upper = middle;
        } else {
            lower = middle;
        }
    }
    Err(bound_refusal(omega, h, omega_h, upper))
}

fn bound_refusal(omega: [f64; 3], h: f64, omega_h: f64, substeps: u64) -> LieError {
    LieError::CayleyBound(CayleyBound {
        omega,
        step_seconds: h,
        omega_h,
        substeps,
        substep_seconds: h / (substeps as f64),
    })
}

fn approximate_angular_step(omega: [f64; 3], h: f64) -> f64 {
    let scale = omega.into_iter().map(f64::abs).fold(0.0, f64::max);
    let unit = omega.map(|component| component / scale);
    (scale * h) * det::sqrt(unit[0] * unit[0] + unit[1] * unit[1] + unit[2] * unit[2])
}

// Every finite binary64 is m * 2^e with m at most 53 bits and
// -1074 <= e <= 971. Each positive monomial omega_i^2 * h^2 therefore has
// at most 212 mantissa bits and exponent at least -4296. Any monomial whose
// top bit exceeds -5 already exceeds the bound and can be refused alone.
// The remaining three terms and their sum fit in this 4352-bit fixed grid:
// its top bit is 55, while the sum's top bit is at most -3.
const MIN_MONOMIAL_EXPONENT: i32 = -4296;
const ACCUMULATOR_WORDS: usize = 68;
const BOUND_MANTISSA: u64 = 0x0014_7ae1_47ae_147b;

fn exact_admitted(omega: [f64; 3], h: f64) -> bool {
    let (h_mantissa, h_exponent) = dyadic(h);
    if h_mantissa == 0 {
        return true;
    }
    let mut sum = [0_u64; ACCUMULATOR_WORDS];
    for component in omega {
        let (mantissa, exponent) = dyadic(component);
        if mantissa == 0 {
            continue;
        }
        let pair = u128::from(mantissa) * u128::from(h_mantissa);
        let product = square_pair(pair);
        let exponent = 2 * (exponent + h_exponent);
        let highest_word = if product[3] != 0 {
            3
        } else if product[2] != 0 {
            2
        } else if product[1] != 0 {
            1
        } else {
            // Both input mantissas are nonzero, so the square is nonzero.
            0
        };
        let top_bit = highest_word as i32 * 64 + 63 - product[highest_word].leading_zeros() as i32;
        if exponent + top_bit > -5 {
            return false;
        }
        let shift = (exponent - MIN_MONOMIAL_EXPONENT) as usize;
        let word_shift = shift / 64;
        let bit_shift = shift % 64;
        for (index, word) in product.into_iter().enumerate() {
            add_word(&mut sum, word_shift + index, word << bit_shift);
            if bit_shift != 0 {
                add_word(&mut sum, word_shift + index + 1, word >> (64 - bit_shift));
            }
        }
    }
    // The stored bound is BOUND_MANTISSA * 2^-57, placing its mantissa
    // 4239 = 66 * 64 + 15 bits above this grid's least significant bit.
    for index in (0..ACCUMULATOR_WORDS).rev() {
        let bound = match index {
            66 => BOUND_MANTISSA << 15,
            67 => BOUND_MANTISSA >> 49,
            _ => 0,
        };
        match sum[index].cmp(&bound) {
            core::cmp::Ordering::Less => return true,
            core::cmp::Ordering::Greater => return false,
            core::cmp::Ordering::Equal => {}
        }
    }
    true
}

/// Decompose the magnitude of a finite binary64 without rounding.
pub(crate) fn dyadic(value: f64) -> (u64, i32) {
    let bits = value.to_bits();
    let exponent = ((bits >> 52) & 0x7ff) as i32;
    let fraction = bits & 0x000f_ffff_ffff_ffff;
    if exponent == 0 {
        (fraction, -1074)
    } else {
        ((1_u64 << 52) | fraction, exponent - 1075)
    }
}

/// Square a product of two 53-bit mantissas exactly into four words.
fn square_pair(pair: u128) -> [u64; 4] {
    let input = [pair as u64, (pair >> 64) as u64];
    let mut product = [0_u64; 4];
    for i in 0..2 {
        let mut carry = 0_u128;
        for j in 0..2 {
            let value =
                u128::from(input[i]) * u128::from(input[j]) + u128::from(product[i + j]) + carry;
            product[i + j] = value as u64;
            carry = value >> 64;
        }
        product[i + 2] = carry as u64;
    }
    product
}

pub(crate) fn add_word(sum: &mut [u64], mut index: usize, mut value: u64) {
    // Leading zero product words may lie beyond the grid; never index them.
    // All nonzero bits and carries fit by the exponent/top-bit check above.
    while value != 0 {
        let (result, carry) = sum[index].overflowing_add(value);
        sum[index] = result;
        value = u64::from(carry);
        index += 1;
    }
}
