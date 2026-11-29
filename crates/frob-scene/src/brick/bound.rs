//! Per-brick error bound (`KA-426`, `PO-HAB-01`) and 4-byte parallel metadata
//! word (`bound_um: u16`, `flags: u16`) (bead `N19b-01`, §19.4, §19.17).

use crate::brick::codec::{BrickError, half_quant_step};

/// Serialized size of one brick metadata word (`4` bytes, parallel to the `1,160`-byte record).
pub const BRICK_META_BYTES: usize = 4;

/// Maximum error bound storable in `bound_um: u16` (`65,535 µm = 0.065535 m`).
pub const MAX_BOUND_UM: u16 = u16::MAX;

/// Metadata flag bit 0: brick touched more than four regions (`palette_overflow`).
pub const FLAG_PALETTE_OVERFLOW: u16 = 1 << 0;

/// Habitat ranged-field refusal code when a brick bound exceeds `65,535 µm` (`N19b-01` §5).
pub const REFUSAL_RANGED_FIELD_BOUND: &str = "FROB-REF-303";

/// A-priori worst-case trilinear interpolation error for any Lipschitz-1 field
/// on a fine lattice cell of spacing `s` (`(√3 / 2) * s`, `N19b-01` §5).
///
/// Equality is attained for a point obstacle at the centre of a fine cell:
/// `17.3205 mm` at `s = 0.02 m`.
#[must_use]
pub fn lipschitz_worst_case_m(fine_spacing_m: f64) -> f64 {
    (3.0_f64.sqrt() * 0.5) * fine_spacing_m
}

/// Structured breakdown of a brick's recorded error bound (`KA-426`):
/// `bound = ε_chart + ε_tri + Δq/2`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BrickBoundComponents {
    /// Enclosure error of the source distance chart (`ε_chart`, metres).
    pub chart_enclosure_m: f64,
    /// Trilinear interpolation error on the brick lattice (`ε_tri`, metres).
    pub tri_interp_error_m: f64,
    /// Half a quantization step (`Δq / 2`, metres).
    pub half_quant_step_m: f64,
}

impl BrickBoundComponents {
    /// Construct and validate non-negative finite bound components.
    pub fn new(
        chart_enclosure_m: f64,
        tri_interp_error_m: f64,
        half_quant_step_m: f64,
    ) -> Result<Self, BrickError> {
        for (ctx, val) in [
            ("chart_enclosure_m", chart_enclosure_m),
            ("tri_interp_error_m", tri_interp_error_m),
            ("half_quant_step_m", half_quant_step_m),
        ] {
            if !val.is_finite() || val < 0.0 {
                return Err(BrickError::NonFiniteInput {
                    context: ctx,
                    value: val,
                });
            }
        }
        Ok(Self {
            chart_enclosure_m,
            tri_interp_error_m,
            half_quant_step_m,
        })
    }

    /// Construct the a-priori worst-case fallback bound using `ε_tri = (√3 / 2) * s`.
    pub fn a_priori_fallback(
        chart_enclosure_m: f64,
        fine_spacing_m: f64,
        truncation_m: f64,
    ) -> Result<Self, BrickError> {
        if !fine_spacing_m.is_finite() || fine_spacing_m <= 0.0 {
            return Err(BrickError::InvalidParams {
                detail: "fine_spacing_m must be finite and > 0",
            });
        }
        if !truncation_m.is_finite() || truncation_m <= 0.0 {
            return Err(BrickError::InvalidParams {
                detail: "truncation_m must be finite and > 0",
            });
        }
        Self::new(
            chart_enclosure_m,
            lipschitz_worst_case_m(fine_spacing_m),
            half_quant_step(truncation_m),
        )
    }

    /// Total bound in metres (`ε_chart + ε_tri + Δq/2`).
    #[must_use]
    pub fn total_m(&self) -> f64 {
        self.chart_enclosure_m + self.tri_interp_error_m + self.half_quant_step_m
    }

    /// Convert to a 4-byte metadata word, rounding up to integer micrometres.
    pub fn to_meta(&self, palette_overflow: bool) -> Result<BrickMeta, BrickError> {
        BrickMeta::from_bound_m(self.total_m(), palette_overflow)
    }
}

/// Parallel 4-byte metadata word stored beside each `1,160`-byte band-brick record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BrickMeta {
    /// Per-brick error bound in micrometres, rounded up (`0..=65,535`).
    pub bound_um: u16,
    /// Bit 0: `palette_overflow`; bits `1..15` reserved and zero.
    pub flags: u16,
}

impl BrickMeta {
    /// Construct from an error bound in metres (rounded UP to micrometres) and overflow flag.
    ///
    /// Refuses any bound rounding above `65,535 µm` with [`BrickError::BoundOverflow`]
    /// (`FROB-REF-303`), never saturating to `65,535`.
    pub fn from_bound_m(bound_m: f64, palette_overflow: bool) -> Result<Self, BrickError> {
        if !bound_m.is_finite() || bound_m < 0.0 {
            return Err(BrickError::NonFiniteInput {
                context: "brick bound_m",
                value: bound_m,
            });
        }
        let max_m = f64::from(MAX_BOUND_UM) / 1_000_000.0;
        if bound_m > max_m {
            let um_f = (bound_m * 1_000_000.0).ceil();
            let required_um = if um_f.is_finite() && um_f >= 0.0 {
                (um_f as u64).max(u64::from(MAX_BOUND_UM) + 1)
            } else {
                u64::MAX
            };
            return Err(BrickError::BoundOverflow {
                bound_m,
                required_um,
                max_um: MAX_BOUND_UM,
            });
        }
        // Exact round-up without +1 um float drift on exact micrometre values
        // (e.g., 123/1e6 * 1e6 == 123.00000000000001 -> stays 123, not 124).
        let mut um = (bound_m * 1_000_000.0).floor() as u64;
        while (um as f64) / 1_000_000.0 < bound_m {
            um += 1;
        }
        if um > u64::from(MAX_BOUND_UM) {
            return Err(BrickError::BoundOverflow {
                bound_m,
                required_um: um,
                max_um: MAX_BOUND_UM,
            });
        }
        let flags = if palette_overflow {
            FLAG_PALETTE_OVERFLOW
        } else {
            0
        };
        Ok(Self {
            bound_um: um as u16,
            flags,
        })
    }

    /// Read back the recorded error bound in metres (`bound_um / 1_000_000`).
    #[must_use]
    pub fn bound_m(self) -> f64 {
        let exact = f64::from(self.bound_um) / 1_000_000.0;
        #[cfg(feature = "halve-bound")]
        {
            exact * 0.5
        }
        #[cfg(not(feature = "halve-bound"))]
        {
            exact
        }
    }

    /// True iff `palette_overflow` (bit 0 of `flags`) is set.
    #[must_use]
    pub const fn palette_overflow(self) -> bool {
        (self.flags & FLAG_PALETTE_OVERFLOW) != 0
    }

    /// Serialize into exact 4 little-endian bytes `[bound_um_lo, bound_um_hi, flags_lo, flags_hi]`.
    #[must_use]
    pub const fn to_le_bytes(self) -> [u8; BRICK_META_BYTES] {
        let b = self.bound_um.to_le_bytes();
        let f = self.flags.to_le_bytes();
        [b[0], b[1], f[0], f[1]]
    }

    /// Deserialize from exact 4 little-endian bytes, refusing any non-zero reserved flag bit.
    pub fn from_le_bytes(bytes: &[u8]) -> Result<Self, BrickError> {
        if bytes.len() != BRICK_META_BYTES {
            return Err(BrickError::InvalidByteLength {
                expected: BRICK_META_BYTES,
                observed: bytes.len(),
            });
        }
        let bound_um = u16::from_le_bytes([bytes[0], bytes[1]]);
        let flags = u16::from_le_bytes([bytes[2], bytes[3]]);
        if (flags & !FLAG_PALETTE_OVERFLOW) != 0 {
            return Err(BrickError::ReservedFlagsNonZero { flags });
        }
        Ok(Self { bound_um, flags })
    }
}
