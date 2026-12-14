//! Exact IEEE-754 `bf16`, `f16`, `f32`, and `f64` round-to-nearest-even quantization
//! and ULP underflow guard (`FROB-REF-504`, `UWSP-01`).

use crate::{TensorDtype, WeightsError};

/// Summary of ULP quantization fidelity when applying a surgical delta `delta`
/// onto `base` weights in `target_dtype`.
#[derive(Debug, Clone, PartialEq)]
pub struct UlpFidelityReport {
    pub tensor_name: String,
    pub target_dtype: TensorDtype,
    pub raw_delta_frobenius: f64,
    pub quantized_delta_frobenius: f64,
    pub retained_ratio: f64,
    pub zeroed_elements: usize,
    pub nonzero_delta_elements: usize,
}

/// Minimum retained Frobenius norm ratio after target-dtype quantization (`50%`).
pub const MIN_ULP_RETAINED_RATIO: f64 = 0.50;

/// Exact single-rounding IEEE-754 round-to-nearest-even quantization of `f64` to `bf16`
/// (returning `u16` bits) directly from 64-bit significand bits (zero double rounding).
#[must_use]
pub fn f64_to_bf16_bits(x: f64) -> u16 {
    let bits = x.to_bits();
    let sign = ((bits >> 63) as u16) << 15;
    let exp64 = ((bits >> 52) & 0x7ff) as i32;
    let frac64 = bits & 0x000f_ffff_ffff_ffff;

    if exp64 == 0x7ff {
        if frac64 == 0 {
            return sign | 0x7f80;
        }
        return sign | 0x7fc0 | ((frac64 >> 45) as u16);
    }
    if exp64 == 0 {
        return sign;
    }

    let unbiased = exp64 - 1023;
    if unbiased > 127 {
        return sign | 0x7f80;
    }
    if unbiased < -134 {
        return sign;
    }
    if unbiased < -126 {
        // Subnormal bf16: value = mant * 2^-133; shift is in 46..=53.
        let full_mantissa = (1u64 << 52) | frac64;
        let shift = (-81 - unbiased) as u32;
        let kept = full_mantissa >> shift;
        let rem = full_mantissa & ((1u64 << shift) - 1);
        let half = 1u64 << (shift - 1);
        let round_up = rem > half || (rem == half && (kept & 1) == 1);
        let mant = kept + u64::from(round_up);
        // If subnormal rounds up to 0x0080, that bit pattern is the exact smallest normal (exp=1, frac=0).
        return sign | (mant as u16);
    }

    // Normal bf16: 7-bit significand, round lower 45 bits of binary64 RNE.
    let b_exp = (unbiased + 127) as u16;
    let kept = frac64 >> 45;
    let rem = frac64 & ((1u64 << 45) - 1);
    let half = 1u64 << 44;
    let round_up = rem > half || (rem == half && (kept & 1) == 1);
    let mant = kept + u64::from(round_up);
    if mant == 0x0080 {
        let next_exp = b_exp + 1;
        if next_exp >= 255 {
            return sign | 0x7f80;
        }
        return sign | (next_exp << 7);
    }
    sign | (b_exp << 7) | (mant as u16)
}

/// Exact widening from `bf16` bits to `f64`.
#[must_use]
pub fn bf16_bits_to_f64(bits: u16) -> f64 {
    f64::from(f32::from_bits(u32::from(bits) << 16))
}

/// Exact single-rounding IEEE-754 binary16 (`f16`) round-to-nearest-even conversion from `f64`
/// directly from 64-bit significand bits (zero double rounding).
#[must_use]
pub fn f64_to_f16_bits(x: f64) -> u16 {
    let bits = x.to_bits();
    let sign = ((bits >> 63) as u16) << 15;
    let exp64 = ((bits >> 52) & 0x7ff) as i32;
    let frac64 = bits & 0x000f_ffff_ffff_ffff;

    if exp64 == 0x7ff {
        if frac64 == 0 {
            return sign | 0x7c00;
        }
        return sign | 0x7e00 | ((frac64 >> 42) as u16);
    }
    if exp64 == 0 {
        return sign;
    }

    let unbiased = exp64 - 1023;
    if unbiased > 15 {
        return sign | 0x7c00;
    }
    if unbiased < -25 {
        return sign;
    }
    if unbiased < -14 {
        // Subnormal binary16: value = mant * 2^-24; shift is in 43..=53.
        let full_mantissa = (1u64 << 52) | frac64;
        let shift = (28 - unbiased) as u32;
        let kept = full_mantissa >> shift;
        let rem = full_mantissa & ((1u64 << shift) - 1);
        let half = 1u64 << (shift - 1);
        let round_up = rem > half || (rem == half && (kept & 1) == 1);
        let mant = kept + u64::from(round_up);
        // If subnormal rounds up to 0x0400, that bit pattern is the exact smallest normal (exp=1, frac=0).
        return sign | (mant as u16);
    }

    // Normal binary16: 10-bit significand, round lower 42 bits of binary64 RNE.
    let h_exp = (unbiased + 15) as u16;
    let kept = frac64 >> 42;
    let rem = frac64 & ((1u64 << 42) - 1);
    let half = 1u64 << 41;
    let round_up = rem > half || (rem == half && (kept & 1) == 1);
    let mant = kept + u64::from(round_up);
    if mant == 0x0400 {
        let next_exp = h_exp + 1;
        if next_exp >= 31 {
            return sign | 0x7c00;
        }
        return sign | (next_exp << 10);
    }
    sign | (h_exp << 10) | (mant as u16)
}

/// Exact widening from `f16` bits to `f64`.
#[must_use]
pub fn f16_bits_to_f64(bits: u16) -> f64 {
    let sign = if (bits & 0x8000) != 0 { -1.0 } else { 1.0 };
    let exp = (bits >> 10) & 0x1f;
    let frac = bits & 0x03ff;
    match exp {
        0 => {
            if frac == 0 {
                sign * 0.0
            } else {
                sign * (f64::from(frac) * 2.0_f64.powi(-24))
            }
        }
        31 => {
            if frac == 0 {
                sign * f64::INFINITY
            } else {
                f64::NAN
            }
        }
        _ => sign * (1.0 + f64::from(frac) / 1024.0) * 2.0_f64.powi(i32::from(exp) - 15),
    }
}

/// Quantize a single `f64` value to `dtype` and widen back to `f64`.
#[must_use]
pub fn quantize_f64(x: f64, dtype: TensorDtype) -> f64 {
    match dtype {
        TensorDtype::F64 => x,
        TensorDtype::F32 => f64::from(x as f32),
        TensorDtype::Bf16 => bf16_bits_to_f64(f64_to_bf16_bits(x)),
        TensorDtype::F16 => f16_bits_to_f64(f64_to_f16_bits(x)),
    }
}

/// Evaluate ULP quantization fidelity of `base + delta` in `target_dtype`.
///
/// Refuses with `FROB-REF-504` (`WeightsError::PatchUlpUnderflow`) if `delta` has
/// non-zero Frobenius norm yet rounds to zero or loses more than 50% Frobenius norm.
pub fn check_ulp_fidelity(
    tensor_name: &str,
    base: &[f64],
    delta: &[f64],
    target_dtype: TensorDtype,
) -> Result<UlpFidelityReport, WeightsError> {
    if base.len() != delta.len() {
        return Err(WeightsError::ShapeMismatch {
            context: format!("ulp_fidelity({tensor_name})"),
            expected: vec![base.len()],
            observed: vec![delta.len()],
        });
    }

    let mut raw_norm = 0.0_f64;
    let mut quant_norm = 0.0_f64;
    let mut zeroed_elements = 0usize;
    let mut nonzero_delta_elements = 0usize;

    for (&b, &d) in base.iter().zip(delta.iter()) {
        if !b.is_finite() || !d.is_finite() {
            return Err(WeightsError::NonFinite {
                context: format!("ulp_fidelity({tensor_name})"),
            });
        }
        if d != 0.0 {
            nonzero_delta_elements += 1;
            // Keep representable tiny edits distinguishable from a true no-op.
            raw_norm = raw_norm.hypot(d);
            let qb = quantize_f64(b, target_dtype);
            let qsum = quantize_f64(b + d, target_dtype);
            let qd = qsum - qb;
            if !qb.is_finite() || !qsum.is_finite() || !qd.is_finite() {
                return Err(WeightsError::NonFinite {
                    context: format!(
                        "ulp_fidelity({tensor_name}) overflowed target dtype {}",
                        target_dtype.safetensors_tag()
                    ),
                });
            }
            quant_norm = quant_norm.hypot(qd);
            if qd == 0.0 {
                zeroed_elements += 1;
            }
        }
    }

    if !raw_norm.is_finite() || !quant_norm.is_finite() {
        return Err(WeightsError::NonFinite {
            context: format!("ulp_fidelity({tensor_name}) norm overflow"),
        });
    }
    let retained_ratio = if raw_norm == 0.0 {
        1.0
    } else {
        quant_norm / raw_norm
    };

    let report = UlpFidelityReport {
        tensor_name: tensor_name.to_owned(),
        target_dtype,
        raw_delta_frobenius: raw_norm,
        quantized_delta_frobenius: quant_norm,
        retained_ratio,
        zeroed_elements,
        nonzero_delta_elements,
    };

    if raw_norm > 0.0 && (quant_norm == 0.0 || retained_ratio < MIN_ULP_RETAINED_RATIO) {
        return Err(WeightsError::PatchUlpUnderflow { report });
    }
    Ok(report)
}
