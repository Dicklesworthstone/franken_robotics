//! Band-brick binary record layout, exact 16-bit quantization/decode, and
//! explicit truncation operator (bead `N19b-01`, §19.4, KA-427, KA-428, CX-188).

use std::fmt;

use frob_core::id::{Blake3, hash_blob};

use crate::brick::bound::{BRICK_META_BYTES, BrickMeta, REFUSAL_RANGED_FIELD_BOUND};
use crate::brick::palette::{
    BRICK_PALETTE_BYTES, BRICK_PALETTE_ENTRIES, BRICK_SELECTORS_BYTES, RegionPalette,
};

/// Number of fine samples along each brick axis (`8`).
pub const BRICK_DIM: usize = 8;

/// Total fine samples per band brick (`8^3 = 512`).
pub const BRICK_SAMPLES: usize = BRICK_DIM * BRICK_DIM * BRICK_DIM;

/// Distance sample payload size per brick (`512 * 2 = 1,024` bytes, KA-428).
pub const BRICK_SAMPLES_BYTES: usize = BRICK_SAMPLES * 2;

/// Total serialized byte size of one band-brick record (`1,024 + 128 + 8 = 1,160` bytes).
pub const BRICK_RECORD_BYTES: usize =
    BRICK_SAMPLES_BYTES + BRICK_SELECTORS_BYTES + BRICK_PALETTE_BYTES;

/// Total pooled storage bytes per unique brick (`1,160` record + `4` metadata word = `1,164` bytes).
pub const BRICK_POOLED_BYTES: usize = BRICK_RECORD_BYTES + BRICK_META_BYTES;

/// Number of quantization intervals for unsigned 16-bit samples (`65,535`).
pub const QUANT_LEVELS: u32 = u16::MAX as u32;

/// Errors returned by the band-brick codec, metadata writer, and reference sampler.
#[derive(Debug, Clone, PartialEq)]
pub enum BrickError {
    /// Distance value lies outside the stated quantization range `[-T, +T]`.
    OutOfStatedRange { value: f64, truncation_m: f64 },
    /// Non-finite (`NaN` or `±Inf`) floating-point input.
    NonFiniteInput { context: &'static str, value: f64 },
    /// Invalid field spacing or truncation parameter.
    InvalidParams { detail: &'static str },
    /// Per-brick bound exceeds `u16::MAX` micrometres (`65,535 µm`); maps to `FROB-REF-303`.
    BoundOverflow {
        bound_m: f64,
        required_um: u64,
        max_um: u16,
    },
    /// Reserved bits `1..15` in the metadata word `flags` are non-zero.
    ReservedFlagsNonZero { flags: u16 },
    /// Palette selector slot out of range (`0..4`).
    SelectorOutOfRange { slot: u8 },
    /// Sample index out of range (`0..512`).
    SampleIndexOutOfRange { index: usize },
    /// Byte slice length does not match expected fixed record or metadata size.
    InvalidByteLength { expected: usize, observed: usize },
    /// `BrickDirectory` returned `Slot::Brick(id)` absent from the backing pool.
    MissingBrickSlot { slot: u32 },
    /// Local cell query coordinates outside `[0, 7]` / `[0.0, 1.0]`.
    InvalidCellCoord { detail: &'static str },
}

impl BrickError {
    /// Return the Habitat refusal code when this error maps to a compiler refusal
    /// (`FROB-REF-303` for `BoundOverflow`, per `N19b-01` §5).
    #[must_use]
    pub const fn refusal_code(&self) -> Option<&'static str> {
        match self {
            Self::BoundOverflow { .. } => Some(REFUSAL_RANGED_FIELD_BOUND),
            _ => None,
        }
    }
}

impl fmt::Display for BrickError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OutOfStatedRange {
                value,
                truncation_m,
            } => write!(
                f,
                "signed distance {value} m lies outside stated truncation range [-{truncation_m}, +{truncation_m}] m"
            ),
            Self::NonFiniteInput { context, value } => {
                write!(f, "non-finite input `{value}` in {context}")
            }
            Self::InvalidParams { detail } => write!(f, "invalid field parameters: {detail}"),
            Self::BoundOverflow {
                bound_m,
                required_um,
                max_um,
            } => write!(
                f,
                "brick error bound {bound_m} m ({required_um} um) exceeds maximum {max_um} um ({REFUSAL_RANGED_FIELD_BOUND})"
            ),
            Self::ReservedFlagsNonZero { flags } => {
                write!(
                    f,
                    "brick metadata reserved flags are non-zero: 0x{flags:04x}"
                )
            }
            Self::SelectorOutOfRange { slot } => {
                write!(f, "region selector slot {slot} out of range 0..4")
            }
            Self::SampleIndexOutOfRange { index } => {
                write!(
                    f,
                    "brick sample index {index} out of range 0..{BRICK_SAMPLES}"
                )
            }
            Self::InvalidByteLength { expected, observed } => {
                write!(f, "expected {expected} bytes, observed {observed}")
            }
            Self::MissingBrickSlot { slot } => {
                write!(f, "brick pool has no entry for directory slot {slot}")
            }
            Self::InvalidCellCoord { detail } => write!(f, "invalid cell coordinate: {detail}"),
        }
    }
}

impl std::error::Error for BrickError {}

/// Parametric spacings and truncation distance for a two-level scene field (`OPEN-HAB-3`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FieldParams {
    /// Fine lattice spacing `s` in metres (M2 default: `0.02 m`).
    pub fine_spacing_m: f64,
    /// Coarse lattice spacing `S = 8 * s` in metres (M2 default: `0.16 m`).
    pub coarse_spacing_m: f64,
    /// Truncation half-range `T` in metres (M2 default: `0.08 m` = 4 fine voxels).
    pub truncation_m: f64,
}

impl FieldParams {
    /// M2 default parameters (`s = 2 cm`, `S = 16 cm`, `T = 8 cm`).
    pub const DEFAULT_M2: Self = Self {
        fine_spacing_m: 0.02,
        coarse_spacing_m: 0.16,
        truncation_m: 0.08,
    };

    /// Construct and validate parametric field spacings (`S = 8 * s`, `s > 0`, `T > 0`).
    pub fn new(fine_spacing_m: f64, truncation_m: f64) -> Result<Self, BrickError> {
        if !fine_spacing_m.is_finite() || fine_spacing_m <= 0.0 {
            return Err(BrickError::InvalidParams {
                detail: "fine_spacing_m must be finite and strictly positive",
            });
        }
        if !truncation_m.is_finite()
            || truncation_m <= 0.0
            || !(2.0 * truncation_m).is_finite()
            || quant_step(truncation_m) <= 0.0
        {
            return Err(BrickError::InvalidParams {
                detail: "truncation_m must be finite, positive, and keep 2*T / 65535 finite and > 0",
            });
        }
        let coarse_spacing_m = fine_spacing_m * (BRICK_DIM as f64);
        if !coarse_spacing_m.is_finite() || coarse_spacing_m <= 0.0 {
            return Err(BrickError::InvalidParams {
                detail: "coarse_spacing_m overflowed",
            });
        }
        Ok(Self {
            fine_spacing_m,
            coarse_spacing_m,
            truncation_m,
        })
    }

    /// Validate that stored `fine_spacing_m`, `coarse_spacing_m`, and `truncation_m` are consistent.
    pub fn validate(&self) -> Result<(), BrickError> {
        if !self.fine_spacing_m.is_finite() || self.fine_spacing_m <= 0.0 {
            return Err(BrickError::InvalidParams {
                detail: "fine_spacing_m must be finite and > 0",
            });
        }
        if !self.coarse_spacing_m.is_finite() || self.coarse_spacing_m <= 0.0 {
            return Err(BrickError::InvalidParams {
                detail: "coarse_spacing_m must be finite and > 0",
            });
        }
        if !self.truncation_m.is_finite()
            || self.truncation_m <= 0.0
            || !(2.0 * self.truncation_m).is_finite()
            || quant_step(self.truncation_m) <= 0.0
        {
            return Err(BrickError::InvalidParams {
                detail: "truncation_m must be finite, positive, and keep 2*T / 65535 finite and > 0",
            });
        }
        let expected_coarse = self.fine_spacing_m * (BRICK_DIM as f64);
        let tol = expected_coarse * 1e-12;
        if !expected_coarse.is_finite() || (self.coarse_spacing_m - expected_coarse).abs() > tol {
            return Err(BrickError::InvalidParams {
                detail: "coarse_spacing_m must equal 8 * fine_spacing_m",
            });
        }
        Ok(())
    }

    /// Quantization step `Δq = 2*T / 65,535` (metres).
    #[must_use]
    pub fn quant_step(&self) -> f64 {
        quant_step(self.truncation_m)
    }

    /// Half quantization step `Δq / 2` (metres).
    #[must_use]
    pub fn half_quant_step(&self) -> f64 {
        half_quant_step(self.truncation_m)
    }
}

/// Linear sample index inside an `8^3` brick (`x` fastest, then `y`, then `z`).
#[must_use]
pub const fn linear_index(i: usize, j: usize, k: usize) -> usize {
    i + BRICK_DIM * (j + BRICK_DIM * k)
}

/// Exact quantization step `Δq = 2 * T / 65,535` (metres).
#[must_use]
pub fn quant_step(truncation_m: f64) -> f64 {
    (2.0 * truncation_m) / f64::from(u16::MAX)
}

/// Half quantization step `Δq / 2` (metres).
#[must_use]
pub fn half_quant_step(truncation_m: f64) -> f64 {
    quant_step(truncation_m) * 0.5
}

/// Explicit truncation operator (`N19b-01` §2): returns `(clamp(φ, -T, +T), was_clamped)`.
pub fn truncate(phi: f64, truncation_m: f64) -> Result<(f64, bool), BrickError> {
    if !truncation_m.is_finite() || truncation_m <= 0.0 {
        return Err(BrickError::InvalidParams {
            detail: "truncation_m must be finite and > 0",
        });
    }
    if !phi.is_finite() {
        return Err(BrickError::NonFiniteInput {
            context: "truncate",
            value: phi,
        });
    }
    if phi > truncation_m {
        Ok((truncation_m, true))
    } else if phi < -truncation_m {
        Ok((-truncation_m, true))
    } else {
        Ok((phi, false))
    }
}

/// Quantize a signed distance `φ ∈ [-T, +T]` to `u16` using exact round-half-to-even (`D0`).
///
/// Refuses any `|φ| > T` with `Err(BrickError::OutOfStatedRange)` and never clamps
/// (unless the dev-only negative-control feature `clamp-on-encode` is enabled).
pub fn encode(phi: f64, truncation_m: f64) -> Result<u16, BrickError> {
    if !truncation_m.is_finite()
        || truncation_m <= 0.0
        || !(2.0 * truncation_m).is_finite()
        || quant_step(truncation_m) <= 0.0
    {
        return Err(BrickError::InvalidParams {
            detail: "truncation_m must be finite, positive, and keep 2*T / 65535 finite and > 0",
        });
    }
    if !phi.is_finite() {
        return Err(BrickError::NonFiniteInput {
            context: "encode",
            value: phi,
        });
    }

    let phi = if frob_core::planted!(crate::planted::CATALOG, "clamp-on-encode") {
        phi.clamp(-truncation_m, truncation_m)
    } else {
        if phi < -truncation_m || phi > truncation_m {
            return Err(BrickError::OutOfStatedRange {
                value: phi,
                truncation_m,
            });
        }
        phi
    };

    let dq = quant_step(truncation_m);
    let scaled = (phi + truncation_m) / dq;
    let rounded = scaled.round_ties_even();
    // Range check above guarantees rounded lies in [0, 65_535] up to boundary float rounding.
    let q = rounded.clamp(0.0, f64::from(u16::MAX)) as u16;
    Ok(q)
}

/// Decode a quantized `u16` distance sample back to `f64` metres (`φ̂ = -T + q * Δq`).
#[must_use]
pub fn decode(q: u16, truncation_m: f64) -> f64 {
    let dq = quant_step(truncation_m);
    -truncation_m + f64::from(q) * dq
}

/// Decode a quantized `u16` distance sample to `f32` metres for the GPU `K-np-sdf` CPU reference.
#[must_use]
pub fn decode_f32(q: u16, truncation_m: f32) -> f32 {
    let dq = (2.0_f32 * truncation_m) / (u16::MAX as f32);
    -truncation_m + (q as f32) * dq
}

/// One serialized band brick (`1,160` bytes on wire: 1,024 B samples + 128 B selectors + 8 B palette).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrickRecord {
    /// 512 quantized `u16` samples, `x` fastest, then `y`, then `z`.
    pub samples: [u16; BRICK_SAMPLES],
    /// 512 packed 2-bit region selectors (little-endian bit pairs, same axis order).
    pub selectors: [u8; BRICK_SELECTORS_BYTES],
    /// 4-entry region palette (`0xFFFF` marks an unused slot).
    pub palette: RegionPalette,
}

impl BrickRecord {
    /// Construct a brick from pre-quantized samples, packed selectors, and palette.
    #[must_use]
    pub const fn new(
        samples: [u16; BRICK_SAMPLES],
        selectors: [u8; BRICK_SELECTORS_BYTES],
        palette: RegionPalette,
    ) -> Self {
        Self {
            samples,
            selectors,
            palette,
        }
    }

    /// Encode a brick from `512` distances in `[-T, +T]` (never clamps) and `512` region IDs.
    /// Returns `(record, palette_overflow)`.
    pub fn encode_from_fields(
        distances_m: &[f64; BRICK_SAMPLES],
        regions: &[u16; BRICK_SAMPLES],
        truncation_m: f64,
    ) -> Result<(Self, bool), BrickError> {
        let mut samples = [0u16; BRICK_SAMPLES];
        for (idx, &phi) in distances_m.iter().enumerate() {
            samples[idx] = encode(phi, truncation_m)?;
        }
        let (palette, selectors, overflow) = crate::brick::palette::pack_regions(regions);
        Ok((
            Self {
                samples,
                selectors,
                palette,
            },
            overflow,
        ))
    }

    /// Read quantized sample `u16` at fine coordinates `(i, j, k)` (`0..8`).
    #[must_use]
    pub const fn sample_u16(&self, i: usize, j: usize, k: usize) -> u16 {
        self.samples[linear_index(i, j, k)]
    }

    /// Read region identifier at fine coordinates `(i, j, k)` (`0..8`).
    #[must_use]
    pub const fn region_id(&self, i: usize, j: usize, k: usize) -> u16 {
        self.palette
            .region_at_index(&self.selectors, linear_index(i, j, k))
    }

    /// Serialize into the exact `1,160`-byte little-endian wire layout (`KA-428`).
    #[must_use]
    pub fn to_le_bytes(&self) -> [u8; BRICK_RECORD_BYTES] {
        let mut out = [0u8; BRICK_RECORD_BYTES];
        for (idx, &sample) in self.samples.iter().enumerate() {
            let le = sample.to_le_bytes();
            out[idx * 2] = le[0];
            out[idx * 2 + 1] = le[1];
        }
        out[BRICK_SAMPLES_BYTES..BRICK_SAMPLES_BYTES + BRICK_SELECTORS_BYTES]
            .copy_from_slice(&self.selectors);
        let pal_offset = BRICK_SAMPLES_BYTES + BRICK_SELECTORS_BYTES;
        for (p, &entry) in self.palette.entries.iter().enumerate() {
            let le = entry.to_le_bytes();
            out[pal_offset + p * 2] = le[0];
            out[pal_offset + p * 2 + 1] = le[1];
        }
        out
    }

    /// Deserialize from an exact `1,160`-byte little-endian wire slice.
    pub fn from_le_bytes(bytes: &[u8]) -> Result<Self, BrickError> {
        if bytes.len() != BRICK_RECORD_BYTES {
            return Err(BrickError::InvalidByteLength {
                expected: BRICK_RECORD_BYTES,
                observed: bytes.len(),
            });
        }
        let mut samples = [0u16; BRICK_SAMPLES];
        for (idx, slot) in samples.iter_mut().enumerate() {
            *slot = u16::from_le_bytes([bytes[idx * 2], bytes[idx * 2 + 1]]);
        }
        let mut selectors = [0u8; BRICK_SELECTORS_BYTES];
        selectors.copy_from_slice(
            &bytes[BRICK_SAMPLES_BYTES..BRICK_SAMPLES_BYTES + BRICK_SELECTORS_BYTES],
        );
        let pal_offset = BRICK_SAMPLES_BYTES + BRICK_SELECTORS_BYTES;
        let mut entries = [0u16; BRICK_PALETTE_ENTRIES];
        for (p, slot) in entries.iter_mut().enumerate() {
            *slot = u16::from_le_bytes([bytes[pal_offset + p * 2], bytes[pal_offset + p * 2 + 1]]);
        }
        Ok(Self {
            samples,
            selectors,
            palette: RegionPalette { entries },
        })
    }

    /// Content identity covering BOTH the `1,160`-byte record AND its `4`-byte
    /// metadata word (`N19b-01` §1, `BD-164`). Two bricks with identical samples
    /// and different error bounds yield distinct content hashes.
    #[must_use]
    pub fn content_hash(&self, meta: BrickMeta) -> Blake3 {
        let mut buf = [0u8; BRICK_POOLED_BYTES];
        buf[..BRICK_RECORD_BYTES].copy_from_slice(&self.to_le_bytes());
        buf[BRICK_RECORD_BYTES..].copy_from_slice(&meta.to_le_bytes());
        hash_blob(&buf)
    }
}
