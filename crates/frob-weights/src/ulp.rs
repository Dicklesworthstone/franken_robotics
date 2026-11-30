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

/// Exact IEEE-754 round-to-nearest-even quantization of `f64` to `bf16` (returning `u16` bits).
#[must_use]
pub fn f64_to_bf16_bits(x: f64) -> u16 {
    let f = x as f32;
    let bits = f.to_bits();
    let exp = (bits >> 23) & 0xff;
    let frac = bits & 0x007f_ffff;
    if exp == 0xff {
        // Infinity or NaN: preserve quiet NaN payload if non-zero.
        let top = (bits >> 16) as u16;
        if frac != 0 {
            return top | 0x0040;
        }
        return top;
    }
    // Round-to-nearest-even on lower 16 bits of binary32.
    let lsb = (bits >> 16) & 1;
    let rounding_bias = 0x7fffu32 + lsb;
    let rounded = bits.wrapping_add(rounding_bias);
    (rounded >> 16) as u16
}

/// Exact widening from `bf16` bits to `f64`.
#[must_use]
pub fn bf16_bits_to_f64(bits: u16) -> f64 {
    f64::from(f32::from_bits(u32::from(bits) << 16))
}

/// Exact IEEE-754 binary16 (`f16`) round-to-nearest-even conversion from `f64`.
#[must_use]
pub fn f64_to_f16_bits(x: f64) -> u16 {
    let f = x as f32;
    let bits = f.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xff) as i32;
    let frac = bits & 0x007f_ffff;

    if exp == 0xff {
        if frac == 0 {
            return sign | 0x7c00;
        }
        let nan_payload = ((frac >> 13) as u16) | 0x0200;
        return sign | 0x7c00 | nan_payload;
    }

    let unbiased = exp - 127;
    if unbiased > 15 {
        return sign | 0x7c00; // overflow to infinity
    }
    if unbiased < -25 {
        return sign; // underflow to signed zero
    }
    if unbiased < -14 {
        // Subnormal binary16: restore implicit leading 1 and shift right with RNE.
        let mantissa_full = 0x0080_0000u32 | frac;
        let shift = (-14 - unbiased) as u32 + 13; // 14..=24
        let kept = mantissa_full >> shift;
        let rem_mask = (1u32 << shift) - 1;
        let rem = mantissa_full & rem_mask;
        let half = 1u32 << (shift - 1);
        let round_up = rem > half || (rem == half && (kept & 1) == 1);
        let mant = kept + u32::from(round_up);
        return sign | (mant as u16);
    }

    // Normal binary16: 10-bit significand, round lower 13 bits of binary32 RNE.
    let h_exp = (unbiased + 15) as u32;
    let kept = frac >> 13;
    let rem = frac & 0x1fff;
    let round_up = rem > 0x1000 || (rem == 0x1000 && (kept & 1) == 1);
    let rounded_mant = kept + u32::from(round_up);
    if rounded_mant == 0x0400 {
        let next_exp = h_exp + 1;
        if next_exp >= 31 {
            return sign | 0x7c00;
        }
        return sign | ((next_exp as u16) << 10);
    }
    sign | ((h_exp as u16) << 10) | (rounded_mant as u16)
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

    let mut raw_sq = 0.0_f64;
    let mut quant_sq = 0.0_f64;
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
            raw_sq += d * d;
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
            quant_sq += qd * qd;
            if qd == 0.0 {
                zeroed_elements += 1;
            }
        }
    }

    let raw_norm = raw_sq.sqrt();
    let quant_norm = quant_sq.sqrt();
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
