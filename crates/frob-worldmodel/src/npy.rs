//! Pure safe-Rust NumPy `.npy` (v1.0/v2.0/v3.0) & stored-only `.npz` (ZIP + ZIP64) codecs and
//! marked content-addressed `LatentCache` (`UWM-01`, `ADR-WM-03`, `BD-036`, `NC-0430`).
//!
//! Every `.npy` read routes byte strides explicitly through `frob_weights::stride::ByteStrides`
//! so signed byte-stride vs unsigned element-stride aliasing (`BD-036`, `CX-218`) is structurally
//! impossible. Determinism D0; zero `unsafe`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_core::id::Blake3;
use frob_core::json::{Limits, admit};
use frob_weights::domain_hash;
use frob_weights::stride::{ByteStrides, NegativeStridePolicy};

use crate::WorldModelError;
use crate::license::WmMark;

/// Unique suffixes for test scratch directories.
#[cfg(test)]
static CACHE_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

const NPY_MAGIC: &[u8; 6] = b"\x93NUMPY";

/// Maximum `.npy` header size accepted by the bounded reader (`64 KiB`, `UWM-01` §4).
pub const MAX_NPY_HEADER_BYTES: usize = 64 * 1024;
/// Maximum `.npy` tensor rank (`UWM-01` §4).
pub const MAX_NPY_RANK: usize = 6;
/// Maximum single dimension in `.npy` shape (`2^31`, `UWM-01` §4).
pub const MAX_NPY_DIM: usize = 1usize << 31;
/// Maximum single array payload size (`256 MiB`, `UWM-01` §4).
pub const MAX_ARRAY_BYTES: usize = 256 * 1024 * 1024;
/// Maximum number of members in a stored `.npz` bundle (`UWM-01` §4).
pub const MAX_NPZ_MEMBERS: usize = 256;
/// Default total uncompressed output quota across a `.npz` bundle (`512 MiB`, `UWM-01` §3/§4).
pub const DEFAULT_NPZ_QUOTA_BYTES: usize = 512 * 1024 * 1024;

/// Bounded hostile-input limits for `frob-worldmodel` readers (`UWM-01` §4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WmReadLimits {
    pub max_frame_bytes: usize,
    pub max_npy_header_bytes: usize,
    pub max_npy_rank: usize,
    pub max_npy_dim: usize,
    pub max_array_bytes: usize,
    pub max_npz_members: usize,
    pub max_npz_total_bytes: usize,
}

impl Default for WmReadLimits {
    fn default() -> Self {
        Self {
            max_frame_bytes: 1024 * 1024,
            max_npy_header_bytes: MAX_NPY_HEADER_BYTES,
            max_npy_rank: MAX_NPY_RANK,
            max_npy_dim: MAX_NPY_DIM,
            max_array_bytes: MAX_ARRAY_BYTES,
            max_npz_members: MAX_NPZ_MEMBERS,
            max_npz_total_bytes: DEFAULT_NPZ_QUOTA_BYTES,
        }
    }
}

/// Supported numeric dtypes for `.npy` latent and frame buffers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NpyDtype {
    F32,
    F64,
}

impl NpyDtype {
    #[must_use]
    pub const fn descr(self) -> &'static str {
        match self {
            Self::F32 => "<f4",
            Self::F64 => "<f8",
        }
    }

    #[must_use]
    pub const fn elem_bytes(self) -> usize {
        match self {
            Self::F32 => 4,
            Self::F64 => 8,
        }
    }

    pub fn parse_descr(s: &str) -> Result<Self, WorldModelError> {
        match s {
            "<f4" | "=f4" | "f4" => Ok(Self::F32),
            "<f8" | "=f8" | "f8" => Ok(Self::F64),
            other => Err(WorldModelError::ManifestCorrupt {
                detail: format!("unsupported .npy dtype `{other}`; expected <f4 or <f8"),
            }),
        }
    }
}

/// Decoded contiguous row-major numeric array from `.npy` v1.0/v2.0/v3.0.
#[derive(Debug, Clone, PartialEq)]
pub struct NpyArray {
    pub shape: Vec<usize>,
    pub dtype: NpyDtype,
    pub data: Vec<f64>,
}

impl NpyArray {
    pub fn new(
        shape: Vec<usize>,
        dtype: NpyDtype,
        data: Vec<f64>,
    ) -> Result<Self, WorldModelError> {
        let expected: usize = shape
            .iter()
            .try_fold(1usize, |acc, &d| acc.checked_mul(d))
            .ok_or_else(|| WorldModelError::ManifestCorrupt {
                detail: "npy shape overflow".to_owned(),
            })?;
        if expected != data.len() {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "npy shape {shape:?} expects {expected} elements, got {}",
                    data.len()
                ),
            });
        }
        Ok(Self { shape, dtype, data })
    }

    /// Encode into canonical NumPy `.npy` v1.0 format (64-byte aligned header, C-contiguous).
    pub fn encode_npy(&self) -> Result<Vec<u8>, WorldModelError> {
        let expected: usize = self
            .shape
            .iter()
            .try_fold(1usize, |acc, &d| acc.checked_mul(d))
            .ok_or_else(|| WorldModelError::ManifestCorrupt {
                detail: "npy shape overflow".to_owned(),
            })?;
        if expected != self.data.len() {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "npy shape {:?} expects {expected} elements, got {}",
                    self.shape,
                    self.data.len()
                ),
            });
        }
        let shape_tuple = match self.shape.len() {
            0 => "()".to_owned(),
            1 => format!("({},)", self.shape[0]),
            _ => {
                let parts: Vec<String> = self.shape.iter().map(ToString::to_string).collect();
                format!("({})", parts.join(", "))
            }
        };
        let mut dict = format!(
            "{{'descr': '{}', 'fortran_order': False, 'shape': {}, }}",
            self.dtype.descr(),
            shape_tuple
        );
        // Header total (10 bytes preamble + header_len) must be a multiple of 64 bytes, ending in '\n'.
        let unpadded = 10 + dict.len() + 1;
        let pad = (64 - (unpadded % 64)) % 64;
        for _ in 0..pad {
            dict.push(' ');
        }
        dict.push('\n');
        let hdr_len = u16::try_from(dict.len()).map_err(|_| WorldModelError::ManifestCorrupt {
            detail: "npy v1.0 header exceeds 65535 bytes".to_owned(),
        })?;

        let mut out =
            Vec::with_capacity(10 + dict.len() + self.data.len() * self.dtype.elem_bytes());
        out.extend_from_slice(NPY_MAGIC);
        out.push(1); // major version
        out.push(0); // minor version
        out.extend_from_slice(&hdr_len.to_le_bytes());
        out.extend_from_slice(dict.as_bytes());
        match self.dtype {
            NpyDtype::F32 => {
                for &v in &self.data {
                    out.extend_from_slice(&(v as f32).to_le_bytes());
                }
            }
            NpyDtype::F64 => {
                for &v in &self.data {
                    out.extend_from_slice(&v.to_le_bytes());
                }
            }
        }
        Ok(out)
    }

    /// Decode `.npy` v1.0/v2.0/v3.0 bytes under [`WmReadLimits::default`].
    pub fn decode_npy(bytes: &[u8]) -> Result<Self, WorldModelError> {
        Self::decode_npy_with_limits(bytes, &WmReadLimits::default())
    }

    /// Decode `.npy` v1.0, v2.0, or v3.0 bytes with explicit hostile-input caps, translating byte
    /// strides through `frob_weights::stride::ByteStrides` (`BD-036`) and rejecting non-finite values.
    pub fn decode_npy_with_limits(
        bytes: &[u8],
        limits: &WmReadLimits,
    ) -> Result<Self, WorldModelError> {
        if bytes.len() < 10 || &bytes[..6] != NPY_MAGIC {
            return Err(WorldModelError::ManifestCorrupt {
                detail: "invalid .npy magic header".to_owned(),
            });
        }
        let major = bytes[6];
        let minor = bytes[7];
        let (hdr_len, hdr_start) = match (major, minor) {
            (1, 0) => (u16::from_le_bytes([bytes[8], bytes[9]]) as usize, 10usize),
            (2, 0) | (3, 0) => {
                if bytes.len() < 12 {
                    return Err(WorldModelError::ManifestCorrupt {
                        detail: format!("truncated .npy v{major}.0 header"),
                    });
                }
                (
                    u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize,
                    12usize,
                )
            }
            (maj, min) => {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: format!("unsupported .npy version {maj}.{min}"),
                });
            }
        };
        if hdr_len > limits.max_npy_header_bytes {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "npy header length {hdr_len} exceeds cap {}",
                    limits.max_npy_header_bytes
                ),
            });
        }
        let payload_start =
            hdr_start
                .checked_add(hdr_len)
                .ok_or_else(|| WorldModelError::ManifestCorrupt {
                    detail: "npy header length overflow".to_owned(),
                })?;
        if bytes.len() < payload_start {
            return Err(WorldModelError::ManifestCorrupt {
                detail: "truncated .npy header body".to_owned(),
            });
        }
        let hdr = std::str::from_utf8(&bytes[hdr_start..payload_start]).map_err(|e| {
            WorldModelError::ManifestCorrupt {
                detail: format!("non-utf8 .npy header: {e}"),
            }
        })?;

        let (descr, fortran_order, shape) = parse_npy_header_dict(hdr)?;
        let dtype = NpyDtype::parse_descr(&descr)?;

        if shape.len() > limits.max_npy_rank {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "npy rank {} exceeds cap {}",
                    shape.len(),
                    limits.max_npy_rank
                ),
            });
        }
        for &d in &shape {
            if d > limits.max_npy_dim {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: format!("npy dimension {d} exceeds cap {}", limits.max_npy_dim),
                });
            }
        }

        let numel: usize = shape
            .iter()
            .try_fold(1usize, |acc, &d| acc.checked_mul(d))
            .ok_or_else(|| WorldModelError::ManifestCorrupt {
                detail: "npy shape product overflow".to_owned(),
            })?;
        let expected_bytes = numel.checked_mul(dtype.elem_bytes()).ok_or_else(|| {
            WorldModelError::ManifestCorrupt {
                detail: "npy payload byte count overflow".to_owned(),
            }
        })?;
        if expected_bytes > limits.max_array_bytes {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "npy payload size {expected_bytes} exceeds cap {}",
                    limits.max_array_bytes
                ),
            });
        }
        let payload = &bytes[payload_start..];
        if payload.len() != expected_bytes {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "npy payload length mismatch: expected {expected_bytes} bytes, got {}",
                    payload.len()
                ),
            });
        }

        let mut raw = Vec::with_capacity(numel);
        match dtype {
            NpyDtype::F32 => {
                for (idx, chunk) in payload.as_chunks::<4>().0.iter().enumerate() {
                    let v = f64::from(f32::from_le_bytes(*chunk));
                    if !v.is_finite() {
                        return Err(WorldModelError::ManifestCorrupt {
                            detail: format!("non-finite f32 value at flat index {idx}"),
                        });
                    }
                    raw.push(v);
                }
            }
            NpyDtype::F64 => {
                for (idx, chunk) in payload.as_chunks::<8>().0.iter().enumerate() {
                    let v = f64::from_le_bytes(*chunk);
                    if !v.is_finite() {
                        return Err(WorldModelError::ManifestCorrupt {
                            detail: format!("non-finite f64 value at flat index {idx}"),
                        });
                    }
                    raw.push(v);
                }
            }
        }

        // Construct explicit byte strides (signed bytes) with checked arithmetic and validate through BD-036 ByteStrides.
        let elem_size = dtype.elem_bytes();
        let elem_i = isize::try_from(elem_size).map_err(|_| WorldModelError::ManifestCorrupt {
            detail: "npy element size overflows isize".to_owned(),
        })?;
        let byte_strides = if fortran_order {
            let mut st = Vec::with_capacity(shape.len());
            let mut acc = elem_i;
            for &dim in &shape {
                st.push(acc);
                let dim_i =
                    isize::try_from(dim.max(1)).map_err(|_| WorldModelError::ManifestCorrupt {
                        detail: "npy dimension overflows isize".to_owned(),
                    })?;
                acc = acc
                    .checked_mul(dim_i)
                    .ok_or_else(|| WorldModelError::ManifestCorrupt {
                        detail: "npy Fortran byte-stride overflow".to_owned(),
                    })?;
            }
            st
        } else {
            let mut st = vec![0isize; shape.len()];
            let mut acc = elem_i;
            for i in (0..shape.len()).rev() {
                st[i] = acc;
                let dim_i = isize::try_from(shape[i].max(1)).map_err(|_| {
                    WorldModelError::ManifestCorrupt {
                        detail: "npy dimension overflows isize".to_owned(),
                    }
                })?;
                acc = acc
                    .checked_mul(dim_i)
                    .ok_or_else(|| WorldModelError::ManifestCorrupt {
                        detail: "npy C-order byte-stride overflow".to_owned(),
                    })?;
            }
            st
        };

        let bs = ByteStrides::new(shape.clone(), byte_strides, elem_size, 0).map_err(|e| {
            WorldModelError::ManifestCorrupt {
                detail: format!("BD-036 stride validation failed: {e}"),
            }
        })?;
        let conv = bs
            .convert_buffer(&raw, NegativeStridePolicy::RefuseZeroCopy)
            .map_err(|e| WorldModelError::ManifestCorrupt {
                detail: format!("BD-036 buffer stride conversion failed: {e}"),
            })?;

        // Materialize canonical row-major layout if input was Fortran-ordered.
        let data = if !fortran_order || shape.len() <= 1 {
            conv.data
        } else {
            let mut row_major = Vec::with_capacity(numel);
            let mut idx = vec![0usize; shape.len()];
            for _ in 0..numel {
                let flat = conv.strides.flat_index(&idx).map_err(|e| {
                    WorldModelError::ManifestCorrupt {
                        detail: format!("BD-036 flat index error: {e}"),
                    }
                })?;
                row_major.push(conv.data[flat]);
                for axis in (0..shape.len()).rev() {
                    idx[axis] += 1;
                    if idx[axis] < shape[axis] {
                        break;
                    }
                    idx[axis] = 0;
                }
            }
            row_major
        };

        Ok(Self { shape, dtype, data })
    }
}

// ============================================================================
// Bounded stored-only `.npz` (ZIP + ZIP64) reader & writer (`UWM-01` §4, `NC-0430`)
// ============================================================================

const ZIP_LOCAL_MAGIC: u32 = 0x0403_4b50;
const ZIP_CD_MAGIC: u32 = 0x0201_4b50;
const ZIP_EOCD_MAGIC: u32 = 0x0605_4b50;
const ZIP64_EOCD_MAGIC: u32 = 0x0606_4b50;
const ZIP64_LOCATOR_MAGIC: u32 = 0x0706_4b50;

fn read_u16_le(bytes: &[u8], off: usize) -> Result<u16, WorldModelError> {
    let end = off
        .checked_add(2)
        .ok_or_else(|| WorldModelError::WorkerFault {
            detail: "truncated .npz u16 field".to_owned(),
        })?;
    let slice = bytes
        .get(off..end)
        .ok_or_else(|| WorldModelError::WorkerFault {
            detail: "truncated .npz u16 field".to_owned(),
        })?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32_le(bytes: &[u8], off: usize) -> Result<u32, WorldModelError> {
    let end = off
        .checked_add(4)
        .ok_or_else(|| WorldModelError::WorkerFault {
            detail: "truncated .npz u32 field".to_owned(),
        })?;
    let slice = bytes
        .get(off..end)
        .ok_or_else(|| WorldModelError::WorkerFault {
            detail: "truncated .npz u32 field".to_owned(),
        })?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_u64_le(bytes: &[u8], off: usize) -> Result<u64, WorldModelError> {
    let end = off
        .checked_add(8)
        .ok_or_else(|| WorldModelError::WorkerFault {
            detail: "truncated .npz u64 field".to_owned(),
        })?;
    let slice = bytes
        .get(off..end)
        .ok_or_else(|| WorldModelError::WorkerFault {
            detail: "truncated .npz u64 field".to_owned(),
        })?;
    Ok(u64::from_le_bytes([
        slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
    ]))
}

fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320u32 & mask);
        }
    }
    !crc
}

fn validate_npz_member_name(name: &str) -> Result<(), WorldModelError> {
    let Some(stem) = name.strip_suffix(".npy") else {
        return Err(WorldModelError::WorkerFault {
            detail: "npz member name must end with `.npy`".to_owned(),
        });
    };
    if stem.is_empty() || stem.len() > 128 {
        return Err(WorldModelError::WorkerFault {
            detail: "npz member stem length out of bounds (1..=128)".to_owned(),
        });
    }
    if stem == "." || stem.contains("..") {
        return Err(WorldModelError::WorkerFault {
            detail: "npz member name contains path traversal segment".to_owned(),
        });
    }
    if !stem
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
    {
        return Err(WorldModelError::WorkerFault {
            detail: "npz member name violates ^[A-Za-z0-9_.-]{1,128}\\.npy$ grammar".to_owned(),
        });
    }
    Ok(())
}

/// Parse ZIP64 extended information extra field (`header_id == 0x0001`, APPNOTE §4.5.3).
fn resolve_zip64_extra(
    extra: &[u8],
    uncomp32: u32,
    comp32: u32,
    offset32: Option<u32>,
) -> Result<(u64, u64, u64), WorldModelError> {
    let need_uncomp = uncomp32 == 0xFFFF_FFFF;
    let need_comp = comp32 == 0xFFFF_FFFF;
    let need_off = offset32 == Some(0xFFFF_FFFF);
    let mut uncomp = u64::from(uncomp32);
    let mut comp = u64::from(comp32);
    let mut offset = u64::from(offset32.unwrap_or(0));

    if !(need_uncomp || need_comp || need_off) {
        return Ok((uncomp, comp, offset));
    }

    let mut pos = 0usize;
    while let Some(hdr_end) = pos.checked_add(4)
        && hdr_end <= extra.len()
    {
        let header_id = u16::from_le_bytes([extra[pos], extra[pos + 1]]);
        let data_len = u16::from_le_bytes([extra[pos + 2], extra[pos + 3]]) as usize;
        pos = hdr_end;
        let Some(field_end) = pos.checked_add(data_len) else {
            return Err(WorldModelError::WorkerFault {
                detail: "overflowing ZIP64 extra field length in .npz".to_owned(),
            });
        };
        let Some(field) = extra.get(pos..field_end) else {
            return Err(WorldModelError::WorkerFault {
                detail: "truncated ZIP64 extra field in .npz".to_owned(),
            });
        };
        pos = field_end;
        if header_id == 0x0001 {
            let mut fpos = 0usize;
            if need_uncomp {
                uncomp = read_u64_le(field, fpos)?;
                fpos += 8;
            }
            if need_comp {
                comp = read_u64_le(field, fpos)?;
                fpos += 8;
            }
            if need_off {
                offset = read_u64_le(field, fpos)?;
            }
            return Ok((uncomp, comp, offset));
        }
    }
    Err(WorldModelError::WorkerFault {
        detail: "missing required ZIP64 extended information extra field in .npz".to_owned(),
    })
}

#[derive(Debug)]
struct CdMember {
    name: String,
    crc32: u32,
    uncomp_size: u64,
    comp_size: u64,
    local_offset: u64,
}

/// Decode a stored-only `.npz` archive (ZIP or ZIP64, such as `numpy.savez`) under default limits.
pub fn decode_npz(bytes: &[u8]) -> Result<BTreeMap<String, NpyArray>, WorldModelError> {
    decode_npz_with_limits(bytes, &WmReadLimits::default())
}

/// Decode a stored-only `.npz` archive with explicit hostile-input caps (`UWM-01` §4).
///
/// Enforces:
/// - Central directory read first; method `0` (stored) only; `compressed == uncompressed`
/// - ZIP64 extra-field (`0x0001`) support for `numpy.savez` (`force_zip64=True`)
/// - At most `limits.max_npz_members` members and `limits.max_npz_total_bytes` total payload
/// - Member name grammar `^[A-Za-z0-9_.-]{1,128}\.npy$` (skipped ONLY under feature `nc-0430`)
/// - Exact and ASCII case-folded duplicate member rejection
/// - Central-directory vs local-header name, size, method, and IEEE CRC-32 agreement
/// - Every member decoded through [`NpyArray::decode_npy_with_limits`] (`BD-036` + finiteness).
pub fn decode_npz_with_limits(
    bytes: &[u8],
    limits: &WmReadLimits,
) -> Result<BTreeMap<String, NpyArray>, WorldModelError> {
    decode_npz_with_limits_and_bytes(bytes, limits).map(|(out, _)| out)
}

pub(crate) fn decode_npz_with_limits_and_bytes(
    bytes: &[u8],
    limits: &WmReadLimits,
) -> Result<(BTreeMap<String, NpyArray>, usize), WorldModelError> {
    if bytes.len() < 22 {
        return Err(WorldModelError::WorkerFault {
            detail: "truncated .npz archive (< 22 bytes)".to_owned(),
        });
    }
    // Locate EOCD record scanning backward over the legal comment window (<= 65535 bytes).
    let search_start = bytes.len().saturating_sub(22 + 65535);
    let mut eocd_pos = None;
    for pos in (search_start..=bytes.len() - 22).rev() {
        if read_u32_le(bytes, pos)? == ZIP_EOCD_MAGIC {
            let comment_len = read_u16_le(bytes, pos + 20)? as usize;
            if pos + 22 + comment_len == bytes.len() {
                eocd_pos = Some(pos);
                break;
            }
        }
    }
    let eocd_pos = eocd_pos.ok_or_else(|| WorldModelError::WorkerFault {
        detail: "missing ZIP End of Central Directory signature in .npz".to_owned(),
    })?;

    let disk_no = read_u16_le(bytes, eocd_pos + 4)?;
    let cd_disk = read_u16_le(bytes, eocd_pos + 6)?;
    let mut total_entries = u64::from(read_u16_le(bytes, eocd_pos + 10)?);
    let mut cd_size = u64::from(read_u32_le(bytes, eocd_pos + 12)?);
    let mut cd_offset = u64::from(read_u32_le(bytes, eocd_pos + 16)?);
    let mut cd_upper_bound = eocd_pos;

    // Handle ZIP64 EOCD locator (20 bytes directly preceding EOCD) when present.
    // Standard ZIP64 writers may store 0xFFFF sentinels in classic EOCD disk fields,
    // so validate disk numbers against the ZIP64 locator and ZIP64 EOCD when present.
    if eocd_pos >= 20 && read_u32_le(bytes, eocd_pos - 20)? == ZIP64_LOCATOR_MAGIC {
        let loc_cd_disk = read_u32_le(bytes, eocd_pos - 16)?;
        let loc_total_disks = read_u32_le(bytes, eocd_pos - 4)?;
        if loc_cd_disk != 0 || loc_total_disks > 1 {
            return Err(WorldModelError::WorkerFault {
                detail: "multi-disk ZIP64 .npz archives are unsupported".to_owned(),
            });
        }
        if (disk_no != 0 && disk_no != 0xFFFF) || (cd_disk != 0 && cd_disk != 0xFFFF) {
            return Err(WorldModelError::WorkerFault {
                detail: "multi-disk .npz archives are unsupported".to_owned(),
            });
        }
        let z64_off = read_u64_le(bytes, eocd_pos - 12)?;
        let z64_off_usize = usize::try_from(z64_off).map_err(|_| WorldModelError::WorkerFault {
            detail: "ZIP64 EOCD offset overflows usize".to_owned(),
        })?;
        let z64_end =
            z64_off_usize
                .checked_add(56)
                .ok_or_else(|| WorldModelError::WorkerFault {
                    detail: "ZIP64 EOCD end offset overflows usize".to_owned(),
                })?;
        if z64_end > eocd_pos - 20 || read_u32_le(bytes, z64_off_usize)? != ZIP64_EOCD_MAGIC {
            return Err(WorldModelError::WorkerFault {
                detail: "invalid ZIP64 End of Central Directory record in .npz".to_owned(),
            });
        }
        let z64_disk_no = read_u32_le(bytes, z64_off_usize + 16)?;
        let z64_cd_disk = read_u32_le(bytes, z64_off_usize + 20)?;
        if z64_disk_no != 0 || z64_cd_disk != 0 {
            return Err(WorldModelError::WorkerFault {
                detail: "multi-disk ZIP64 .npz archives are unsupported".to_owned(),
            });
        }
        total_entries = read_u64_le(bytes, z64_off_usize + 32)?;
        cd_size = read_u64_le(bytes, z64_off_usize + 40)?;
        cd_offset = read_u64_le(bytes, z64_off_usize + 48)?;
        cd_upper_bound = z64_off_usize;
    } else if disk_no != 0 || cd_disk != 0 {
        return Err(WorldModelError::WorkerFault {
            detail: "multi-disk .npz archives are unsupported".to_owned(),
        });
    }

    if total_entries > limits.max_npz_members as u64 {
        return Err(WorldModelError::WorkerFault {
            detail: format!(
                ".npz member count {total_entries} exceeds cap {}",
                limits.max_npz_members
            ),
        });
    }
    let cd_start = usize::try_from(cd_offset).map_err(|_| WorldModelError::WorkerFault {
        detail: ".npz central directory offset overflow".to_owned(),
    })?;
    let cd_len = usize::try_from(cd_size).map_err(|_| WorldModelError::WorkerFault {
        detail: ".npz central directory size overflow".to_owned(),
    })?;
    let cd_end = cd_start
        .checked_add(cd_len)
        .ok_or_else(|| WorldModelError::WorkerFault {
            detail: ".npz central directory range overflow".to_owned(),
        })?;
    if cd_end > cd_upper_bound {
        return Err(WorldModelError::WorkerFault {
            detail: ".npz central directory extends past EOCD".to_owned(),
        });
    }

    // Pass 1: Read and validate EVERY central directory header BEFORE reading any member payload.
    let mut members = Vec::with_capacity(total_entries as usize);
    let mut seen_folded: BTreeSet<String> = BTreeSet::new();
    let mut total_uncompressed: u64 = 0;
    let mut pos = cd_start;
    for _ in 0..total_entries {
        let name_start = pos
            .checked_add(46)
            .ok_or_else(|| WorldModelError::WorkerFault {
                detail: "central directory offset overflow in .npz".to_owned(),
            })?;
        if name_start > cd_end || read_u32_le(bytes, pos)? != ZIP_CD_MAGIC {
            return Err(WorldModelError::WorkerFault {
                detail: "corrupt central directory header in .npz".to_owned(),
            });
        }
        let flags = read_u16_le(bytes, pos + 8)?;
        if (flags & 0x0001) != 0 {
            return Err(WorldModelError::WorkerFault {
                detail: "encrypted .npz members are refused".to_owned(),
            });
        }
        let method = read_u16_le(bytes, pos + 10)?;
        if method != 0 {
            return Err(WorldModelError::WorkerFault {
                detail: format!(
                    "compressed .npz member (method={method}) refused; only stored (method=0) is admitted"
                ),
            });
        }
        let crc32 = read_u32_le(bytes, pos + 16)?;
        let comp32 = read_u32_le(bytes, pos + 20)?;
        let uncomp32 = read_u32_le(bytes, pos + 24)?;
        let name_len = read_u16_le(bytes, pos + 28)? as usize;
        let extra_len = read_u16_le(bytes, pos + 30)? as usize;
        let comment_len = read_u16_le(bytes, pos + 32)? as usize;
        let local_off32 = read_u32_le(bytes, pos + 42)?;

        let name_end =
            name_start
                .checked_add(name_len)
                .ok_or_else(|| WorldModelError::WorkerFault {
                    detail: "central directory name_len overflow in .npz".to_owned(),
                })?;
        let extra_end =
            name_end
                .checked_add(extra_len)
                .ok_or_else(|| WorldModelError::WorkerFault {
                    detail: "central directory extra_len overflow in .npz".to_owned(),
                })?;
        let next_pos =
            extra_end
                .checked_add(comment_len)
                .ok_or_else(|| WorldModelError::WorkerFault {
                    detail: "central directory comment_len overflow in .npz".to_owned(),
                })?;
        if next_pos > cd_end {
            return Err(WorldModelError::WorkerFault {
                detail: "truncated central directory variable fields in .npz".to_owned(),
            });
        }
        let name = std::str::from_utf8(&bytes[name_start..name_end])
            .map_err(|_| WorldModelError::WorkerFault {
                detail: "non-UTF-8 member name in .npz".to_owned(),
            })?
            .to_owned();

        if !frob_core::planted!(crate::planted::CATALOG, "nc-0430") {
            validate_npz_member_name(&name)?;
        }

        let folded = name.to_ascii_lowercase();
        if !seen_folded.insert(folded) {
            return Err(WorldModelError::WorkerFault {
                detail: format!("duplicate (or case-colliding) .npz member `{name}`"),
            });
        }

        let extra = &bytes[name_end..extra_end];
        let (uncomp_size, comp_size, local_offset) =
            resolve_zip64_extra(extra, uncomp32, comp32, Some(local_off32))?;
        if comp_size != uncomp_size {
            return Err(WorldModelError::WorkerFault {
                detail: format!(
                    "stored .npz member `{name}` declared size mismatch (compressed={comp_size}, uncompressed={uncomp_size})"
                ),
            });
        }
        if uncomp_size > limits.max_array_bytes as u64 {
            return Err(WorldModelError::WorkerFault {
                detail: format!(
                    ".npz member `{name}` size {uncomp_size} exceeds per-array cap {}",
                    limits.max_array_bytes
                ),
            });
        }
        total_uncompressed = total_uncompressed.checked_add(uncomp_size).ok_or_else(|| {
            WorldModelError::WorkerFault {
                detail: ".npz total size overflow".to_owned(),
            }
        })?;
        if total_uncompressed > limits.max_npz_total_bytes as u64 {
            return Err(WorldModelError::WorkerFault {
                detail: format!(
                    ".npz total payload {total_uncompressed} exceeds quota {}",
                    limits.max_npz_total_bytes
                ),
            });
        }

        members.push(CdMember {
            name,
            crc32,
            uncomp_size,
            comp_size,
            local_offset,
        });
        pos = next_pos;
    }
    if pos != cd_end {
        return Err(WorldModelError::WorkerFault {
            detail: "trailing bytes inside .npz central directory".to_owned(),
        });
    }

    // Pass 2: Validate each local file header against its central directory record, verify CRC-32,
    // and decode each member payload through the bounded `.npy` reader.
    let mut out = BTreeMap::new();
    for m in members {
        let lpos = usize::try_from(m.local_offset).map_err(|_| WorldModelError::WorkerFault {
            detail: ".npz local header offset overflow".to_owned(),
        })?;
        let lname_start = lpos
            .checked_add(30)
            .ok_or_else(|| WorldModelError::WorkerFault {
                detail: ".npz local header end offset overflow".to_owned(),
            })?;
        if lname_start > cd_start || read_u32_le(bytes, lpos)? != ZIP_LOCAL_MAGIC {
            return Err(WorldModelError::WorkerFault {
                detail: format!("corrupt local file header for .npz member `{}`", m.name),
            });
        }
        let lflags = read_u16_le(bytes, lpos + 6)?;
        if (lflags & 0x0001) != 0 {
            return Err(WorldModelError::WorkerFault {
                detail: format!(
                    "encrypted local file header for .npz member `{}` refused",
                    m.name
                ),
            });
        }
        let lmethod = read_u16_le(bytes, lpos + 8)?;
        if lmethod != 0 {
            return Err(WorldModelError::WorkerFault {
                detail: format!(
                    "local header method={lmethod} != 0 for .npz member `{}`",
                    m.name
                ),
            });
        }
        let lcrc = read_u32_le(bytes, lpos + 14)?;
        let lcomp32 = read_u32_le(bytes, lpos + 18)?;
        let luncomp32 = read_u32_le(bytes, lpos + 22)?;
        let lname_len = read_u16_le(bytes, lpos + 26)? as usize;
        let lextra_len = read_u16_le(bytes, lpos + 28)? as usize;

        let lname_end =
            lname_start
                .checked_add(lname_len)
                .ok_or_else(|| WorldModelError::WorkerFault {
                    detail: ".npz local header name_len overflow".to_owned(),
                })?;
        let lextra_end =
            lname_end
                .checked_add(lextra_len)
                .ok_or_else(|| WorldModelError::WorkerFault {
                    detail: ".npz local header extra_len overflow".to_owned(),
                })?;
        if lextra_end > cd_start {
            return Err(WorldModelError::WorkerFault {
                detail: format!("truncated local header fields for .npz member `{}`", m.name),
            });
        }
        let lname = std::str::from_utf8(&bytes[lname_start..lname_end]).map_err(|_| {
            WorldModelError::WorkerFault {
                detail: "non-UTF-8 local member name in .npz".to_owned(),
            }
        })?;
        if lname != m.name {
            return Err(WorldModelError::WorkerFault {
                detail: format!(
                    "local header name `{lname}` disagrees with central directory name `{}`",
                    m.name
                ),
            });
        }

        // When data descriptor flag (bit 3) is clear, local header CRC & sizes must match CD.
        if (lflags & 0x0008) == 0 {
            let (luncomp, lcomp, _) =
                resolve_zip64_extra(&bytes[lname_end..lextra_end], luncomp32, lcomp32, None)?;
            if lcrc != m.crc32 || luncomp != m.uncomp_size || lcomp != m.comp_size {
                return Err(WorldModelError::WorkerFault {
                    detail: format!(
                        "local header metadata disagrees with central directory for .npz member `{}`",
                        m.name
                    ),
                });
            }
        }

        let data_len = usize::try_from(m.comp_size).map_err(|_| WorldModelError::WorkerFault {
            detail: ".npz member data length overflow".to_owned(),
        })?;
        let data_end =
            lextra_end
                .checked_add(data_len)
                .ok_or_else(|| WorldModelError::WorkerFault {
                    detail: ".npz member data end overflow".to_owned(),
                })?;
        if data_end > cd_start {
            return Err(WorldModelError::WorkerFault {
                detail: format!("truncated payload for .npz member `{}`", m.name),
            });
        }
        let payload = &bytes[lextra_end..data_end];
        let actual_crc = crc32_ieee(payload);
        if actual_crc != m.crc32 {
            return Err(WorldModelError::WorkerFault {
                detail: format!(
                    "CRC-32 mismatch for .npz member `{}`: expected {:#010x}, observed {actual_crc:#010x}",
                    m.name, m.crc32
                ),
            });
        }

        let arr = NpyArray::decode_npy_with_limits(payload, limits).map_err(|e| {
            WorldModelError::WorkerFault {
                detail: format!("invalid .npy payload inside .npz member `{}`: {e}", m.name),
            }
        })?;
        let key = m.name.strip_suffix(".npy").unwrap_or(&m.name).to_owned();
        out.insert(key, arr);
    }

    let total_bytes =
        usize::try_from(total_uncompressed).map_err(|_| WorldModelError::WorkerFault {
            detail: ".npz total size overflow".to_owned(),
        })?;
    Ok((out, total_bytes))
}

/// Encode named arrays into a stored-only `.npz` archive (optionally with ZIP64 extra fields
/// matching `numpy.savez(force_zip64=True)`).
pub fn encode_npz_stored(
    arrays: &BTreeMap<String, NpyArray>,
    force_zip64: bool,
) -> Result<Vec<u8>, WorldModelError> {
    let mut out = Vec::new();
    let mut cd_entries: Vec<(String, u32, u64, u64)> = Vec::with_capacity(arrays.len());

    for (raw_name, arr) in arrays {
        let fname = if raw_name.ends_with(".npy") {
            raw_name.clone()
        } else {
            format!("{raw_name}.npy")
        };
        let payload = arr.encode_npy()?;
        let crc = crc32_ieee(&payload);
        let size = payload.len() as u64;
        let local_offset = out.len() as u64;

        let mut extra = Vec::new();
        let (size32, ver_needed) = if force_zip64 || size >= 0xFFFF_FFFF {
            extra.extend_from_slice(&0x0001u16.to_le_bytes());
            extra.extend_from_slice(&16u16.to_le_bytes());
            extra.extend_from_slice(&size.to_le_bytes());
            extra.extend_from_slice(&size.to_le_bytes());
            (0xFFFF_FFFFu32, 45u16)
        } else {
            (size as u32, 20u16)
        };

        let fname_len = u16::try_from(fname.len()).map_err(|_| WorldModelError::WorkerFault {
            detail: format!(".npz member name `{fname}` length overflows u16"),
        })?;
        let extra_len = u16::try_from(extra.len()).map_err(|_| WorldModelError::WorkerFault {
            detail: ".npz local extra field length overflows u16".to_owned(),
        })?;

        out.extend_from_slice(&ZIP_LOCAL_MAGIC.to_le_bytes());
        out.extend_from_slice(&ver_needed.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // flags
        out.extend_from_slice(&0u16.to_le_bytes()); // method = stored
        out.extend_from_slice(&0u16.to_le_bytes()); // mod time
        out.extend_from_slice(&0u16.to_le_bytes()); // mod date
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size32.to_le_bytes());
        out.extend_from_slice(&size32.to_le_bytes());
        out.extend_from_slice(&fname_len.to_le_bytes());
        out.extend_from_slice(&extra_len.to_le_bytes());
        out.extend_from_slice(fname.as_bytes());
        out.extend_from_slice(&extra);
        out.extend_from_slice(&payload);

        cd_entries.push((fname, crc, size, local_offset));
    }

    let cd_offset = out.len() as u64;
    for (fname, crc, size, local_offset) in &cd_entries {
        let mut extra = Vec::new();
        let need_z64 = force_zip64 || *size >= 0xFFFF_FFFF || *local_offset >= 0xFFFF_FFFF;
        let (size32, off32, ver_needed) = if need_z64 {
            extra.extend_from_slice(&0x0001u16.to_le_bytes());
            extra.extend_from_slice(&24u16.to_le_bytes());
            extra.extend_from_slice(&size.to_le_bytes());
            extra.extend_from_slice(&size.to_le_bytes());
            extra.extend_from_slice(&local_offset.to_le_bytes());
            (0xFFFF_FFFFu32, 0xFFFF_FFFFu32, 45u16)
        } else {
            (*size as u32, *local_offset as u32, 20u16)
        };
        let fname_len = u16::try_from(fname.len()).map_err(|_| WorldModelError::WorkerFault {
            detail: format!(".npz member name `{fname}` length overflows u16"),
        })?;
        let extra_len = u16::try_from(extra.len()).map_err(|_| WorldModelError::WorkerFault {
            detail: ".npz central directory extra field length overflows u16".to_owned(),
        })?;

        out.extend_from_slice(&ZIP_CD_MAGIC.to_le_bytes());
        out.extend_from_slice(&ver_needed.to_le_bytes()); // version made by
        out.extend_from_slice(&ver_needed.to_le_bytes()); // version needed
        out.extend_from_slice(&0u16.to_le_bytes()); // flags
        out.extend_from_slice(&0u16.to_le_bytes()); // method = stored
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size32.to_le_bytes());
        out.extend_from_slice(&size32.to_le_bytes());
        out.extend_from_slice(&fname_len.to_le_bytes());
        out.extend_from_slice(&extra_len.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // comment len
        out.extend_from_slice(&0u16.to_le_bytes()); // disk start
        out.extend_from_slice(&0u16.to_le_bytes()); // int attrs
        out.extend_from_slice(&0u32.to_le_bytes()); // ext attrs
        out.extend_from_slice(&off32.to_le_bytes());
        out.extend_from_slice(fname.as_bytes());
        out.extend_from_slice(&extra);
    }
    let cd_size = (out.len() as u64) - cd_offset;
    let total_entries = cd_entries.len() as u64;
    let need_z64_eocd = force_zip64
        || total_entries >= 0xFFFF
        || cd_size >= 0xFFFF_FFFF
        || cd_offset >= 0xFFFF_FFFF;

    if need_z64_eocd {
        let z64_eocd_offset = out.len() as u64;
        // ZIP64 End of Central Directory record (56 bytes).
        out.extend_from_slice(&ZIP64_EOCD_MAGIC.to_le_bytes());
        out.extend_from_slice(&44u64.to_le_bytes());
        out.extend_from_slice(&45u16.to_le_bytes());
        out.extend_from_slice(&45u16.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&total_entries.to_le_bytes());
        out.extend_from_slice(&total_entries.to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());

        // ZIP64 End of Central Directory locator (20 bytes).
        out.extend_from_slice(&ZIP64_LOCATOR_MAGIC.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&z64_eocd_offset.to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes());
    }

    let (disk_field, count_field, cd_size_field, cd_off_field) = if need_z64_eocd {
        (
            0xFFFFu16,
            u16::try_from(total_entries).unwrap_or(0xFFFF),
            u32::try_from(cd_size).unwrap_or(0xFFFF_FFFF),
            u32::try_from(cd_offset).unwrap_or(0xFFFF_FFFF),
        )
    } else {
        (
            0u16,
            u16::try_from(total_entries).map_err(|_| WorldModelError::WorkerFault {
                detail: ".npz entry count overflows u16".to_owned(),
            })?,
            u32::try_from(cd_size).map_err(|_| WorldModelError::WorkerFault {
                detail: ".npz central directory size overflows u32".to_owned(),
            })?,
            u32::try_from(cd_offset).map_err(|_| WorldModelError::WorkerFault {
                detail: ".npz central directory offset overflows u32".to_owned(),
            })?,
        )
    };

    // EOCD
    out.extend_from_slice(&ZIP_EOCD_MAGIC.to_le_bytes());
    out.extend_from_slice(&disk_field.to_le_bytes());
    out.extend_from_slice(&disk_field.to_le_bytes());
    out.extend_from_slice(&count_field.to_le_bytes());
    out.extend_from_slice(&count_field.to_le_bytes());
    out.extend_from_slice(&cd_size_field.to_le_bytes());
    out.extend_from_slice(&cd_off_field.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());

    Ok(out)
}

struct PyHeaderParser<'a> {
    src: &'a str,
    pos: usize,
}

impl<'a> PyHeaderParser<'a> {
    fn new(src: &'a str) -> Self {
        Self { src, pos: 0 }
    }

    fn rest(&self) -> &'a str {
        &self.src[self.pos..]
    }

    fn peek(&self) -> Option<u8> {
        self.src.as_bytes().get(self.pos).copied()
    }

    fn skip_ws(&mut self) {
        while let Some(b) = self.peek() {
            if matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn expect_byte(&mut self, expected: u8, context: &str) -> Result<(), WorldModelError> {
        if self.peek() == Some(expected) {
            self.pos += 1;
            Ok(())
        } else {
            Err(WorldModelError::ManifestCorrupt {
                detail: format!("npy header expected `{}` {context}", expected as char),
            })
        }
    }

    fn parse_str(&mut self, context: &str) -> Result<String, WorldModelError> {
        let quote = self
            .peek()
            .ok_or_else(|| WorldModelError::ManifestCorrupt {
                detail: format!("npy header truncated string for {context}"),
            })?;
        if quote != b'\'' && quote != b'"' {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!("npy header expected quoted string for {context}"),
            });
        }
        self.pos += 1;
        let start = self.pos;
        let bytes = self.src.as_bytes();
        while self.pos < bytes.len() {
            let b = bytes[self.pos];
            if b == quote {
                let s = self.src[start..self.pos].to_owned();
                self.pos += 1;
                return Ok(s);
            }
            if b == b'\\' || b < 0x20 || b == 0x7F {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: format!("npy header disallowed character in string for {context}"),
                });
            }
            self.pos += 1;
        }
        Err(WorldModelError::ManifestCorrupt {
            detail: format!("npy header unterminated string for {context}"),
        })
    }

    fn parse_bool(&mut self) -> Result<bool, WorldModelError> {
        let has_boundary = |tail: &str| {
            tail.as_bytes()
                .first()
                .is_none_or(|&b| !(b.is_ascii_alphanumeric() || b == b'_'))
        };
        let rest = self.rest();
        if let Some(tail) = rest.strip_prefix("True")
            && has_boundary(tail)
        {
            self.pos += 4;
            Ok(true)
        } else if let Some(tail) = rest.strip_prefix("False")
            && has_boundary(tail)
        {
            self.pos += 5;
            Ok(false)
        } else {
            Err(WorldModelError::ManifestCorrupt {
                detail: "npy header invalid bool for `fortran_order`".to_owned(),
            })
        }
    }

    fn parse_usize(&mut self) -> Result<usize, WorldModelError> {
        let start = self.pos;
        while let Some(b) = self.peek() {
            if b.is_ascii_digit() {
                self.pos += 1;
            } else {
                break;
            }
        }
        if self.pos == start {
            return Err(WorldModelError::ManifestCorrupt {
                detail: "npy header expected unsigned integer dimension in `shape`".to_owned(),
            });
        }
        let digits = &self.src[start..self.pos];
        digits
            .parse::<usize>()
            .map_err(|e| WorldModelError::ManifestCorrupt {
                detail: format!("invalid npy shape dim `{digits}`: {e}"),
            })
    }

    fn parse_shape(&mut self) -> Result<Vec<usize>, WorldModelError> {
        self.expect_byte(b'(', "for `shape`")?;
        self.skip_ws();
        if self.peek() == Some(b')') {
            self.pos += 1;
            return Ok(Vec::new());
        }
        let mut dims = Vec::new();
        dims.push(self.parse_usize()?);
        self.skip_ws();
        match self.peek() {
            Some(b',') => {
                self.pos += 1;
                self.skip_ws();
            }
            _ => {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: "npy 1-D `shape` tuple requires a trailing comma".to_owned(),
                });
            }
        }
        loop {
            if self.peek() == Some(b')') {
                self.pos += 1;
                return Ok(dims);
            }
            dims.push(self.parse_usize()?);
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                    self.skip_ws();
                }
                Some(b')') => {
                    self.pos += 1;
                    return Ok(dims);
                }
                _ => {
                    return Err(WorldModelError::ManifestCorrupt {
                        detail: "npy header expected `,` or `)` in `shape` tuple".to_owned(),
                    });
                }
            }
        }
    }
}

pub(crate) fn parse_npy_header_dict(
    hdr: &str,
) -> Result<(String, bool, Vec<usize>), WorldModelError> {
    let mut p = PyHeaderParser::new(hdr);
    p.skip_ws();
    p.expect_byte(b'{', "to open header dict")?;
    p.skip_ws();

    let mut descr: Option<String> = None;
    let mut fortran_order: Option<bool> = None;
    let mut shape: Option<Vec<usize>> = None;

    while p.peek() != Some(b'}') {
        let key = p.parse_str("dict key")?;
        p.skip_ws();
        p.expect_byte(b':', &format!("after key `{key}`"))?;
        p.skip_ws();
        match key.as_str() {
            "descr" => {
                if descr.is_some() {
                    return Err(WorldModelError::ManifestCorrupt {
                        detail: "npy header duplicate key `descr`".to_owned(),
                    });
                }
                descr = Some(p.parse_str("`descr`")?);
            }
            "fortran_order" => {
                if fortran_order.is_some() {
                    return Err(WorldModelError::ManifestCorrupt {
                        detail: "npy header duplicate key `fortran_order`".to_owned(),
                    });
                }
                fortran_order = Some(p.parse_bool()?);
            }
            "shape" => {
                if shape.is_some() {
                    return Err(WorldModelError::ManifestCorrupt {
                        detail: "npy header duplicate key `shape`".to_owned(),
                    });
                }
                shape = Some(p.parse_shape()?);
            }
            other => {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: format!("npy header unexpected key `{other}`"),
                });
            }
        }
        p.skip_ws();
        match p.peek() {
            Some(b',') => {
                p.pos += 1;
                p.skip_ws();
            }
            Some(b'}') => break,
            _ => {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: format!("npy header expected `,` or `}}` after `{key}`"),
                });
            }
        }
    }
    p.expect_byte(b'}', "to close header dict")?;
    p.skip_ws();
    if p.pos != hdr.len() {
        return Err(WorldModelError::ManifestCorrupt {
            detail: "npy header has trailing non-whitespace bytes after `}`".to_owned(),
        });
    }

    let descr = descr.ok_or_else(|| WorldModelError::ManifestCorrupt {
        detail: "npy header missing key `descr`".to_owned(),
    })?;
    let fortran_order = fortran_order.ok_or_else(|| WorldModelError::ManifestCorrupt {
        detail: "npy header missing key `fortran_order`".to_owned(),
    })?;
    let shape = shape.ok_or_else(|| WorldModelError::ManifestCorrupt {
        detail: "npy header missing `shape`".to_owned(),
    })?;
    Ok((descr, fortran_order, shape))
}

/// Extracted intermediate layer activation bundle stored in `.npy` files inside `LatentCache`.
#[derive(Debug, Clone, PartialEq)]
pub struct LatentTapBundle {
    pub cache_key_hex: String,
    pub layers: BTreeMap<String, NpyArray>,
}

/// Content-addressed on-disk `.npy` latent activation cache (`UWM-01`, `ADR-WM-03`, §5 mark sidecars).
///
/// Each entry publishes an immutable, digest-checked generation through one atomic index
/// replacement. Readers therefore never combine the metadata and taps of concurrent writes.
#[derive(Debug, Clone)]
pub struct LatentCache {
    root: PathBuf,
    last_corruption: Arc<Mutex<Option<(String, &'static str)>>>,
}

const MAX_CACHE_METADATA_BYTES: usize = 1024 * 1024;
const MAX_CACHE_ARRAY_BYTES: usize = 256 * 1024 * 1024;
const MAX_CACHE_ENTRY_BYTES: usize = 512 * 1024 * 1024;
const MAX_CACHE_LAYERS: usize = 256;
const MAX_CACHE_INDEX_BYTES: usize = 256;
const MAX_CACHE_MANIFEST_BYTES: usize = 64 * 1024;
const CACHE_INDEX_SCHEMA: &str = "frob.wm.cache.current/2";
const CACHE_MANIFEST_SCHEMA: &str = "frob.wm.cache.manifest/2";
static NEXT_CACHE_GENERATION: AtomicU64 = AtomicU64::new(0);

impl LatentCache {
    pub fn open(root: impl AsRef<Path>) -> Result<Self, WorldModelError> {
        let root = root.as_ref().to_path_buf();
        fs::create_dir_all(&root).map_err(|e| WorldModelError::Io {
            context: format!("create latent cache dir {}", root.display()),
            detail: e.to_string(),
        })?;
        Ok(Self {
            root,
            last_corruption: Arc::default(),
        })
    }

    /// Take the latest corrupt cache key and cause observed through this handle or its clones.
    /// A cold miss or a later successful repair leaves a pending diagnostic available.
    pub fn take_corruption(&self) -> Option<(String, &'static str)> {
        self.last_corruption
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
    }

    pub(crate) fn record_corruption(&self, key: &str, cause: &'static str) {
        *self
            .last_corruption
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((key.to_owned(), cause));
    }

    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Compute canonical content-addressed cache key for `(model_weight_id, clip_digest, window_desc, tap_layers)`.
    #[must_use]
    pub fn compute_key(
        model_weight_id: &str,
        clip_digest_hex: &str,
        window_desc: &str,
        tap_layers: &[String],
    ) -> Blake3 {
        let mut sorted: Vec<&str> = tap_layers.iter().map(String::as_str).collect();
        sorted.sort_unstable();
        let mut preimage = Vec::new();
        append_cache_field(&mut preimage, model_weight_id.as_bytes());
        append_cache_field(&mut preimage, clip_digest_hex.as_bytes());
        append_cache_field(&mut preimage, window_desc.as_bytes());
        preimage.extend_from_slice(&(sorted.len() as u64).to_le_bytes());
        for layer in sorted {
            append_cache_field(&mut preimage, layer.as_bytes());
        }
        domain_hash("frob.wm.latent_cache/2", &preimage)
    }

    /// Bind stochastic inference and worker provenance into the cache identity.
    ///
    /// Every variable-length field is length-prefixed, so delimiters in names cannot alias
    /// other inputs. Tap order is retained because a backend may use it when constructing
    /// its outputs. `worker_identity` must include the selected implementation/mode and
    /// any other configuration that can affect the result or its verification.
    #[must_use]
    pub fn compute_inference_key(
        model_weight_id: &str,
        clip_digest_hex: &str,
        window_desc: &str,
        tap_layers: &[String],
        seed: u64,
        worker_identity: &str,
    ) -> Blake3 {
        let mut preimage = Vec::new();
        append_cache_field(&mut preimage, model_weight_id.as_bytes());
        append_cache_field(&mut preimage, clip_digest_hex.as_bytes());
        append_cache_field(&mut preimage, window_desc.as_bytes());
        preimage.extend_from_slice(&seed.to_le_bytes());
        append_cache_field(&mut preimage, worker_identity.as_bytes());
        preimage.extend_from_slice(&(tap_layers.len() as u64).to_le_bytes());
        for layer in tap_layers {
            append_cache_field(&mut preimage, layer.as_bytes());
        }
        domain_hash("frob.wm.inference_cache/2", &preimage)
    }

    fn entry_dir(&self, key_hex: &str) -> Result<PathBuf, WorldModelError> {
        if key_hex.len() != 64
            || !key_hex
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        {
            return Err(WorldModelError::ManifestCorrupt {
                detail: "latent cache key must be 64 lowercase hex characters".to_owned(),
            });
        }
        Ok(self.root.join(key_hex))
    }

    /// Hashed, so distinct tap names (`a/b`, `a_b`, `Block.0`, `block.0`) can never share a file,
    /// even on a case-insensitive filesystem.
    fn layer_filename(layer: &str) -> String {
        format!(
            "layer-{}.npy",
            domain_hash("frob.wm.cache.layer/2", layer.as_bytes()).to_hex()
        )
    }

    /// Read the entry's computed [`WmMark`] (`frob.wm.mark/1`) if it has one (`UWM-01` §5).
    ///
    /// The mark lives in the entry's current generation and is authenticated by its integrity
    /// manifest; a missing entry or an unmarked entry is `Ok(None)`.
    ///
    /// # Errors
    /// The mark fails its integrity digest or does not parse.
    pub fn read_mark(&self, key_hex: &str) -> Result<Option<WmMark>, WorldModelError> {
        let dir = self.entry_dir(key_hex)?;
        if fs::symlink_metadata(dir.join("current")).is_err() {
            return Ok(None);
        }
        let Some((generation_dir, manifest)) = self.current_generation(&dir, key_hex) else {
            return Err(cache_invalid(&format!(
                "corrupt cache generation for {key_hex}"
            )));
        };
        if !manifest.files.contains_key(CACHE_MARK_FILE) {
            return Ok(None);
        }
        let Some(bytes) = manifest.read(
            &generation_dir,
            CACHE_MARK_FILE,
            crate::license::MAX_MANIFEST_BYTES,
        ) else {
            return Err(cache_invalid(&format!(
                "invalid or tampered mark sidecar for {key_hex}"
            )));
        };
        let (mark, _) = WmMark::from_sidecar_json(&bytes)?;
        Ok(Some(mark))
    }

    /// Look up cached `.npy` layer taps + response metadata JSON for `key_hex`.
    ///
    /// Corrupt entries (integrity, `.npy` decoding or bounds) are cache misses (`Ok(None)`,
    /// `UWM-01` §4), so bad cache data is never returned.
    pub fn get(
        &self,
        key_hex: &str,
        tap_layers: &[String],
    ) -> Result<Option<(String, LatentTapBundle)>, WorldModelError> {
        Ok(self
            .get_with_mark(key_hex, tap_layers)?
            .map(|(json, bundle, _)| (json, bundle)))
    }

    /// Look up cached `.npy` layer taps, response JSON, and the computed [`WmMark`] sidecar.
    pub fn get_with_mark(
        &self,
        key_hex: &str,
        tap_layers: &[String],
    ) -> Result<Option<(String, LatentTapBundle, Option<WmMark>)>, WorldModelError> {
        let dir = self.entry_dir(key_hex)?;
        // Version-one entries had neither integrity records nor an atomic generation.
        // Treat them as misses rather than trusting or trying to repair their contents.
        if fs::symlink_metadata(dir.join("current")).is_err() {
            return Ok(None);
        }
        let result = self.read_generation(&dir, key_hex, tap_layers);
        if result.is_none() {
            self.record_corruption(key_hex, "invalid cache generation");
        }
        Ok(result)
    }

    fn current_generation(&self, dir: &Path, key_hex: &str) -> Option<(PathBuf, CacheManifest)> {
        if !is_cache_directory(dir) {
            return None;
        }
        let index = read_cache_file(&dir.join("current"), MAX_CACHE_INDEX_BYTES)?;
        let index = std::str::from_utf8(&index).ok()?;
        let mut lines = index.lines();
        if lines.next()? != CACHE_INDEX_SCHEMA {
            return None;
        }
        let generation = lines.next()?;
        let manifest_digest = lines.next()?;
        if lines.next().is_some()
            || !generation.starts_with("g-")
            || generation.len() > 96
            || !generation[2..]
                .bytes()
                .all(|b| b.is_ascii_digit() || b == b'-')
            || !is_cache_digest(manifest_digest)
        {
            return None;
        }
        let generation_dir = dir.join(generation);
        if !is_cache_directory(&generation_dir) {
            return None;
        }
        let manifest_bytes =
            read_cache_file(&generation_dir.join("integrity"), MAX_CACHE_MANIFEST_BYTES)?;
        if cache_file_digest(&manifest_bytes) != manifest_digest {
            return None;
        }
        let manifest = CacheManifest::parse(&manifest_bytes, key_hex)?;
        Some((generation_dir, manifest))
    }

    fn read_generation(
        &self,
        dir: &Path,
        key_hex: &str,
        tap_layers: &[String],
    ) -> Option<(String, LatentTapBundle, Option<WmMark>)> {
        if tap_layers.len() > MAX_CACHE_LAYERS {
            return None;
        }
        let (generation_dir, manifest) = self.current_generation(dir, key_hex)?;
        let meta_bytes = manifest.read(&generation_dir, "output.json", MAX_CACHE_METADATA_BYTES)?;
        admit(&meta_bytes, &Limits::default()).ok()?;
        let meta_json = String::from_utf8(meta_bytes).ok()?;
        let mut layers = BTreeMap::new();
        for layer in tap_layers {
            let bytes = manifest.read(
                &generation_dir,
                &Self::layer_filename(layer),
                MAX_CACHE_ARRAY_BYTES,
            )?;
            let array = NpyArray::decode_npy(&bytes).ok()?;
            validate_cache_array(&array).ok()?;
            layers.insert(layer.clone(), array);
        }
        let mark = if manifest.files.contains_key(CACHE_MARK_FILE) {
            // A mark that fails its digest (for example a privacy downgrade) is a miss.
            let bytes = manifest.read(
                &generation_dir,
                CACHE_MARK_FILE,
                crate::license::MAX_MANIFEST_BYTES,
            )?;
            Some(WmMark::from_sidecar_json(&bytes).ok()?.0)
        } else {
            None
        };
        Some((
            meta_json,
            LatentTapBundle {
                cache_key_hex: key_hex.to_owned(),
                layers,
            },
            mark,
        ))
    }

    /// Persist canonical output metadata JSON and `.npy` layer taps atomically under `key_hex`.
    pub fn put(
        &self,
        key_hex: &str,
        output_json: &str,
        bundle: &LatentTapBundle,
    ) -> Result<(), WorldModelError> {
        self.put_marked(key_hex, output_json, bundle, None, &[])
    }

    /// Persist canonical output metadata JSON, `.npy` layer taps and, when given, the computed
    /// [`WmMark`] sidecar (`frob.wm.mark/1`, `UWM-01` §5) as one new immutable generation, every
    /// file covered by the generation's integrity manifest, published by one atomic rename.
    pub fn put_marked(
        &self,
        key_hex: &str,
        output_json: &str,
        bundle: &LatentTapBundle,
        mark: Option<&WmMark>,
        parent_digests: &[String],
    ) -> Result<(), WorldModelError> {
        let dir = self.entry_dir(key_hex)?;
        if bundle.cache_key_hex != key_hex
            || bundle.layers.len() > MAX_CACHE_LAYERS
            || output_json.len() > MAX_CACHE_METADATA_BYTES
        {
            return Err(cache_invalid(
                "invalid cache key, layer count or metadata size",
            ));
        }
        admit(output_json.as_bytes(), &Limits::default())
            .map_err(|_| cache_invalid("cache metadata is not admitted JSON"))?;
        let sidecar_json = mark
            .map(|m| m.to_sidecar_json(parent_digests))
            .transpose()?;
        if sidecar_json
            .as_ref()
            .is_some_and(|json| json.len() > crate::license::MAX_MANIFEST_BYTES)
        {
            return Err(cache_invalid("cache mark sidecar exceeds its byte limit"));
        }
        let mut bound = output_json.len();
        for array in bundle.layers.values() {
            bound = bound
                .checked_add(validate_cache_array(array)?)
                .ok_or_else(|| cache_invalid("cache entry size overflow"))?;
        }
        if bound > MAX_CACHE_ENTRY_BYTES {
            return Err(cache_invalid("cache entry exceeds its byte quota"));
        }
        match fs::create_dir(&dir) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && is_cache_directory(&dir) => {
            }
            Err(e) => return Err(cache_io("create cache entry directory", e)),
        }

        // Each writer owns its generation and index temporary file. Existing generations
        // remain immutable, including when an entry is repaired after a corruption miss.
        let (generation, generation_dir) = create_cache_generation(&dir)?;
        let mut manifest = CacheManifest::default();
        write_cache_file(&generation_dir.join("output.json"), output_json.as_bytes())?;
        manifest.add("output.json".to_owned(), output_json.as_bytes());
        for (layer, arr) in &bundle.layers {
            let bytes = arr.encode_npy()?;
            let fname = Self::layer_filename(layer);
            write_cache_file(&generation_dir.join(&fname), &bytes)?;
            manifest.add(fname, &bytes);
        }
        if let Some(json) = &sidecar_json {
            write_cache_file(&generation_dir.join(CACHE_MARK_FILE), json.as_bytes())?;
            manifest.add(CACHE_MARK_FILE.to_owned(), json.as_bytes());
        }
        let manifest_bytes = manifest.encode(key_hex);
        write_cache_file(&generation_dir.join("integrity"), manifest_bytes.as_bytes())?;
        let index = format!(
            "{CACHE_INDEX_SCHEMA}\n{generation}\n{}\n",
            cache_file_digest(manifest_bytes.as_bytes())
        );
        let index_tmp = dir.join(format!(".{generation}.index"));
        write_cache_file(&index_tmp, index.as_bytes())?;
        fs::rename(&index_tmp, dir.join("current"))
            .map_err(|e| cache_io("publish cache generation", e))?;
        Ok(())
    }
}

/// The computed [`WmMark`] sidecar of a cache generation (`UWM-01` §5).
const CACHE_MARK_FILE: &str = "mark.json";

fn append_cache_field(out: &mut Vec<u8>, value: &[u8]) {
    out.extend_from_slice(&(value.len() as u64).to_le_bytes());
    out.extend_from_slice(value);
}

fn cache_invalid(detail: &str) -> WorldModelError {
    WorldModelError::ManifestCorrupt {
        detail: detail.to_owned(),
    }
}

fn cache_io(context: &str, error: std::io::Error) -> WorldModelError {
    WorldModelError::Io {
        context: context.to_owned(),
        detail: error.to_string(),
    }
}

fn is_cache_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn cache_file_digest(bytes: &[u8]) -> String {
    domain_hash("frob.wm.cache.file/2", bytes).to_hex()
}

fn is_cache_directory(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| metadata.file_type().is_dir())
}

fn read_cache_file(path: &Path, cap: usize) -> Option<Vec<u8>> {
    let metadata = fs::symlink_metadata(path).ok()?;
    if !metadata.file_type().is_file() || metadata.len() > cap as u64 {
        return None;
    }
    let file = fs::File::open(path).ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || metadata.len() > cap as u64 {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(cap as u64 + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() <= cap).then_some(bytes)
}

fn write_cache_file(path: &Path, bytes: &[u8]) -> Result<(), WorldModelError> {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| cache_io("create cache generation file", e))?;
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(|e| cache_io("write cache generation file", e))
}

fn create_cache_generation(dir: &Path) -> Result<(String, PathBuf), WorldModelError> {
    for _ in 0..16 {
        let seq = NEXT_CACHE_GENERATION.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let name = format!("g-{}-{nanos}-{seq}", std::process::id());
        let path = dir.join(&name);
        match fs::create_dir(&path) {
            Ok(()) => return Ok((name, path)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(cache_io("create cache generation", e)),
        }
    }
    Err(cache_invalid("cannot allocate a unique cache generation"))
}

fn validate_cache_array(array: &NpyArray) -> Result<usize, WorldModelError> {
    if array.shape.len() > 6 || array.shape.iter().any(|&d| d > (1usize << 31)) {
        return Err(cache_invalid(
            "cached array exceeds rank or dimension limits",
        ));
    }
    let elements = array
        .shape
        .iter()
        .try_fold(1usize, |n, &d| n.checked_mul(d))
        .ok_or_else(|| cache_invalid("cached array shape overflows"))?;
    if elements != array.data.len()
        || array
            .data
            .iter()
            .any(|&x| !x.is_finite() || (array.dtype == NpyDtype::F32 && !(x as f32).is_finite()))
    {
        return Err(cache_invalid(
            "cached array has inconsistent shape or non-finite values",
        ));
    }
    // Rank <= 6 and dimensions <= 2^31 bound the canonical v1 header below 256 bytes.
    let bound = elements
        .checked_mul(array.dtype.elem_bytes())
        .and_then(|bytes| bytes.checked_add(256))
        .ok_or_else(|| cache_invalid("cached array byte count overflows"))?;
    if bound > MAX_CACHE_ARRAY_BYTES {
        return Err(cache_invalid("cached array exceeds its byte quota"));
    }
    Ok(bound)
}

#[derive(Default)]
struct CacheManifest {
    files: BTreeMap<String, (usize, String)>,
}

impl CacheManifest {
    fn add(&mut self, name: String, bytes: &[u8]) {
        self.files
            .insert(name, (bytes.len(), cache_file_digest(bytes)));
    }

    fn encode(&self, key_hex: &str) -> String {
        let mut text = format!("{CACHE_MANIFEST_SCHEMA}\nkey {key_hex}\n");
        for (name, (len, digest)) in &self.files {
            text.push_str(&format!("{name} {len} {digest}\n"));
        }
        text
    }

    fn parse(bytes: &[u8], key_hex: &str) -> Option<Self> {
        let text = std::str::from_utf8(bytes).ok()?;
        let mut lines = text.lines();
        if lines.next()? != CACHE_MANIFEST_SCHEMA || lines.next()? != format!("key {key_hex}") {
            return None;
        }
        let mut manifest = Self::default();
        let mut total = 0usize;
        for line in lines {
            let mut fields = line.split(' ');
            let name = fields.next()?;
            let size = fields.next()?.parse::<usize>().ok()?;
            let digest = fields.next()?;
            if fields.next().is_some() || !is_cache_digest(digest) {
                return None;
            }
            let cap = if name == "output.json" {
                MAX_CACHE_METADATA_BYTES
            } else if name == CACHE_MARK_FILE {
                crate::license::MAX_MANIFEST_BYTES
            } else {
                let hash = name.strip_prefix("layer-")?.strip_suffix(".npy")?;
                if !is_cache_digest(hash) {
                    return None;
                }
                MAX_CACHE_ARRAY_BYTES
            };
            total = total.checked_add(size)?;
            if size > cap
                || total > MAX_CACHE_ENTRY_BYTES
                || manifest
                    .files
                    .insert(name.to_owned(), (size, digest.to_owned()))
                    .is_some()
                || manifest.files.len() > MAX_CACHE_LAYERS + 2
            {
                return None;
            }
        }
        manifest
            .files
            .contains_key("output.json")
            .then_some(manifest)
    }

    fn read(&self, dir: &Path, name: &str, cap: usize) -> Option<Vec<u8>> {
        let (size, digest) = self.files.get(name)?;
        let bytes = read_cache_file(&dir.join(name), cap.min(*size))?;
        (bytes.len() == *size && cache_file_digest(&bytes) == *digest).then_some(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::license::{DatasetScope, Marked};

    #[test]
    fn encode_npy_rejects_mismatched_shape_and_data_len() {
        let bad = NpyArray {
            shape: vec![2, 3],
            dtype: NpyDtype::F32,
            data: vec![1.0, 2.0],
        };
        assert!(bad.encode_npy().is_err());
    }

    #[test]
    fn decode_npy_handles_v3_and_rejects_bad_minor_bool_and_shape() {
        // Valid v3.0 header (4-byte header len + UTF-8 dict).
        let hdr = b"{'descr': '<f4', 'fortran_order': False, 'shape': (2,), }\n";
        let mut v3 = Vec::new();
        v3.extend_from_slice(NPY_MAGIC);
        v3.push(3);
        v3.push(0);
        v3.extend_from_slice(&(hdr.len() as u32).to_le_bytes());
        v3.extend_from_slice(hdr);
        v3.extend_from_slice(&1.5f32.to_le_bytes());
        v3.extend_from_slice(&(-2.0f32).to_le_bytes());
        let decoded = NpyArray::decode_npy(&v3).expect("decode .npy v3.0");
        assert_eq!(decoded.shape, vec![2]);
        assert_eq!(decoded.data, vec![1.5, -2.0]);

        // Non-zero minor version `(1, 1)` rejected.
        let mut bad_minor = decoded.encode_npy().unwrap();
        bad_minor[7] = 1;
        assert!(NpyArray::decode_npy(&bad_minor).is_err());

        // `Trueish` lacks token boundary -> rejected.
        let bad_bool_hdr = b"{'descr': '<f4', 'fortran_order': Trueish, 'shape': (1,), }\n";
        let mut bad_bool = Vec::new();
        bad_bool.extend_from_slice(NPY_MAGIC);
        bad_bool.extend_from_slice(&[1, 0]);
        bad_bool.extend_from_slice(&(bad_bool_hdr.len() as u16).to_le_bytes());
        bad_bool.extend_from_slice(bad_bool_hdr);
        bad_bool.extend_from_slice(&0.0f32.to_le_bytes());
        assert!(NpyArray::decode_npy(&bad_bool).is_err());

        // Interior empty shape tuple slot `(2, , 3)` -> rejected.
        let bad_shape_hdr = b"{'descr': '<f4', 'fortran_order': False, 'shape': (2, , 3), }\n";
        let mut bad_shape = Vec::new();
        bad_shape.extend_from_slice(NPY_MAGIC);
        bad_shape.extend_from_slice(&[1, 0]);
        bad_shape.extend_from_slice(&(bad_shape_hdr.len() as u16).to_le_bytes());
        bad_shape.extend_from_slice(bad_shape_hdr);
        assert!(NpyArray::decode_npy(&bad_shape).is_err());
    }

    #[test]
    fn npy_reader_rejects_object_dtype_and_oversized_header() {
        for bad_descr in ["|O", "[('x', '<f4')]"] {
            let hdr =
                format!("{{'descr': '{bad_descr}', 'fortran_order': False, 'shape': (1,), }}\n");
            let mut raw = Vec::new();
            raw.extend_from_slice(NPY_MAGIC);
            raw.extend_from_slice(&[1, 0]);
            raw.extend_from_slice(&(hdr.len() as u16).to_le_bytes());
            raw.extend_from_slice(hdr.as_bytes());
            assert!(NpyArray::decode_npy(&raw).is_err());
        }
        // 70 KiB header exceeds 64 KiB cap (v2.0 4-byte header length).
        let mut big_hdr = String::from("{'descr': '<f4', 'fortran_order': False, 'shape': (1,), }");
        while big_hdr.len() < 70 * 1024 {
            big_hdr.push(' ');
        }
        big_hdr.push('\n');
        let mut raw = Vec::new();
        raw.extend_from_slice(NPY_MAGIC);
        raw.extend_from_slice(&[2, 0]);
        raw.extend_from_slice(&(big_hdr.len() as u32).to_le_bytes());
        raw.extend_from_slice(big_hdr.as_bytes());
        raw.extend_from_slice(&1.0f32.to_le_bytes());
        assert!(NpyArray::decode_npy(&raw).is_err());
    }

    #[test]
    fn npy_reader_rejects_shape_overflow_and_length_mismatch() {
        let ovf_hdr =
            b"{'descr': '<f8', 'fortran_order': False, 'shape': (2147483648, 2147483648, 8), }\n";
        let mut raw = Vec::new();
        raw.extend_from_slice(NPY_MAGIC);
        raw.extend_from_slice(&[1, 0]);
        raw.extend_from_slice(&(ovf_hdr.len() as u16).to_le_bytes());
        raw.extend_from_slice(ovf_hdr);
        assert!(NpyArray::decode_npy(&raw).is_err());

        let valid = NpyArray::new(vec![2], NpyDtype::F64, vec![1.0, 2.0])
            .unwrap()
            .encode_npy()
            .unwrap();
        let mut trailing = valid.clone();
        trailing.push(0);
        assert!(NpyArray::decode_npy(&trailing).is_err());
        let missing = &valid[..valid.len() - 1];
        assert!(NpyArray::decode_npy(missing).is_err());
    }

    #[test]
    fn npy_reader_finiteness_scan() {
        let nan_bytes = NpyArray::new(vec![2], NpyDtype::F64, vec![1.0, f64::NAN])
            .unwrap()
            .encode_npy()
            .unwrap();
        assert!(NpyArray::decode_npy(&nan_bytes).is_err());

        let inf_bytes = NpyArray::new(vec![2], NpyDtype::F32, vec![1.0, f64::INFINITY])
            .unwrap()
            .encode_npy()
            .unwrap();
        assert!(NpyArray::decode_npy(&inf_bytes).is_err());

        let ok_arr = NpyArray::new(vec![2], NpyDtype::F64, vec![-3.25, 42.5]).unwrap();
        let dec = NpyArray::decode_npy(&ok_arr.encode_npy().unwrap()).unwrap();
        assert_eq!(dec, ok_arr);
    }

    type RawZipMember<'a> = (
        &'a str,
        u16,
        &'a [u8],
        Option<u32>,
        Option<u32>,
        Option<u32>,
    );

    fn build_raw_zip(members: &[RawZipMember<'_>]) -> Vec<u8> {
        // Each tuple: (name, method, payload, cd_crc_override, cd_uncomp_override, local_crc_override)
        let mut out = Vec::new();
        let mut meta = Vec::new();
        for &(name, method, payload, cd_crc_ov, cd_uncomp_ov, lcrc_ov) in members {
            let crc = crc32_ieee(payload);
            let lcrc = lcrc_ov.unwrap_or(crc);
            let off = out.len() as u32;
            out.extend_from_slice(&ZIP_LOCAL_MAGIC.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&method.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&lcrc.to_le_bytes());
            out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(payload);
            meta.push((
                name,
                method,
                cd_crc_ov.unwrap_or(crc),
                payload.len() as u32,
                cd_uncomp_ov.unwrap_or(payload.len() as u32),
                off,
            ));
        }
        let cd_off = out.len() as u32;
        for (name, method, crc, comp, uncomp, off) in &meta {
            out.extend_from_slice(&ZIP_CD_MAGIC.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&method.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&comp.to_le_bytes());
            out.extend_from_slice(&uncomp.to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&off.to_le_bytes());
            out.extend_from_slice(name.as_bytes());
        }
        let cd_size = (out.len() as u32) - cd_off;
        let count = meta.len() as u16;
        out.extend_from_slice(&ZIP_EOCD_MAGIC.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_off.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[test]
    fn npz_reader_rejects_traversal_duplicates_compressed_and_size_mismatch() {
        let valid_npy = NpyArray::new(vec![2], NpyDtype::F64, vec![1.0, 2.0])
            .unwrap()
            .encode_npy()
            .unwrap();

        // Path traversal / illegal names (must be refused; fails under `--features nc-0430` mutation control!).
        for bad_name in ["../x.npy", "/x.npy", "a\\b.npy"] {
            let z = build_raw_zip(&[(bad_name, 0, &valid_npy, None, None, None)]);
            let res = decode_npz(&z);
            assert!(
                res.is_err(),
                "expected refusal for traversal member `{bad_name}` (caught nc-0430 if Ok)"
            );
        }

        // Case-folded duplicate (`z.npy` vs `Z.npy`).
        let dup = build_raw_zip(&[
            ("z.npy", 0, &valid_npy, None, None, None),
            ("Z.npy", 0, &valid_npy, None, None, None),
        ]);
        assert!(decode_npz(&dup).is_err());

        // Deflate member (method = 8).
        let deflated = build_raw_zip(&[("z.npy", 8, &valid_npy, None, None, None)]);
        assert!(decode_npz(&deflated).is_err());

        // Stored member with uncompressed != compressed size.
        let mismatch = build_raw_zip(&[(
            "z.npy",
            0,
            &valid_npy,
            None,
            Some(valid_npy.len() as u32 + 16),
            None,
        )]);
        assert!(decode_npz(&mismatch).is_err());

        // CD vs local-header CRC disagreement.
        let crc_bad = build_raw_zip(&[("z.npy", 0, &valid_npy, None, None, Some(0xDEAD_BEEF))]);
        assert!(decode_npz(&crc_bad).is_err());

        // 257 members exceeds cap of 256.
        let names: Vec<String> = (0..257).map(|i| format!("m_{i}.npy")).collect();
        let specs: Vec<RawZipMember<'_>> = names
            .iter()
            .map(|n| (n.as_str(), 0u16, valid_npy.as_slice(), None, None, None))
            .collect();
        let too_many = build_raw_zip(&specs);
        assert!(decode_npz(&too_many).is_err());
    }

    #[test]
    fn npz_reader_accepts_numpy_savez_zip64_members() {
        let mut map = BTreeMap::new();
        map.insert(
            "encoder.layer.39".to_owned(),
            NpyArray::new(vec![1, 4], NpyDtype::F64, vec![0.25, -1.5, 2.0, 3.75]).unwrap(),
        );
        map.insert(
            "pool".to_owned(),
            NpyArray::new(vec![1, 2], NpyDtype::F32, vec![1.0, -0.5]).unwrap(),
        );
        let z64_bytes = encode_npz_stored(&map, true).unwrap();
        let decoded = decode_npz(&z64_bytes).unwrap();
        assert_eq!(decoded, map);

        // Verify ZIP64 EOCD & locator with 0xFFFF disk sentinels were emitted and accepted.
        let eocd_pos = z64_bytes.len() - 22;
        assert_eq!(read_u32_le(&z64_bytes, eocd_pos).unwrap(), ZIP_EOCD_MAGIC);
        assert_eq!(read_u16_le(&z64_bytes, eocd_pos + 4).unwrap(), 0xFFFF);
        assert_eq!(read_u16_le(&z64_bytes, eocd_pos + 6).unwrap(), 0xFFFF);
        assert_eq!(
            read_u32_le(&z64_bytes, eocd_pos - 20).unwrap(),
            ZIP64_LOCATOR_MAGIC
        );

        // Multi-disk ZIP64 archive (total_disks = 2 in locator) must be refused.
        let mut multi_disk_z64 = z64_bytes.clone();
        let loc_disks_pos = eocd_pos - 4;
        multi_disk_z64[loc_disks_pos..loc_disks_pos + 4].copy_from_slice(&2u32.to_le_bytes());
        assert!(decode_npz(&multi_disk_z64).is_err());

        // Local header encryption flag mismatch (CD clear, local encrypted bit set) must be refused.
        let mut local_enc = encode_npz_stored(&map, false).unwrap();
        local_enc[6..8].copy_from_slice(&0x0001u16.to_le_bytes());
        assert!(decode_npz(&local_enc).is_err());

        // Overlong member name (> u16::MAX) must error instead of silently truncating.
        let mut overlong = BTreeMap::new();
        overlong.insert(
            "a".repeat(70_000),
            NpyArray::new(vec![1], NpyDtype::F64, vec![1.0]).unwrap(),
        );
        assert!(encode_npz_stored(&overlong, false).is_err());

        // Enforce per-array cap against ZIP64 sizes.
        let tiny_limits = WmReadLimits {
            max_array_bytes: 16,
            ..WmReadLimits::default()
        };
        assert!(decode_npz_with_limits(&z64_bytes, &tiny_limits).is_err());
    }

    #[test]
    fn latent_cache_entry_of_private_clip_is_private() {
        let dir = std::env::temp_dir().join(format!(
            "frob-wm-cache-mark-{}-{}",
            std::process::id(),
            CACHE_TMP_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let cache = LatentCache::open(&dir).expect("open cache");
        let model_mark = WmMark::from_scope_and_licence(&DatasetScope::Public, Some("Apache-2.0"));
        let priv_clip = Marked::from_clip_scope(
            "clip-priv",
            &DatasetScope::Private("fixture".to_owned()),
            Some("Partner-Private"),
        );
        let pub_clip =
            Marked::from_clip_scope("clip-pub", &DatasetScope::Public, Some("CC-BY-4.0"));

        let priv_key =
            LatentCache::compute_key("w:0", "priv", "16@8", &["pool".to_owned()]).to_hex();
        let mut layers = BTreeMap::new();
        layers.insert(
            "pool".to_owned(),
            NpyArray::new(vec![1, 2], NpyDtype::F64, vec![1.0, 2.0]).unwrap(),
        );
        let bundle = LatentTapBundle {
            cache_key_hex: priv_key.clone(),
            layers: layers.clone(),
        };
        let joined_priv = WmMark::join(&[&model_mark, priv_clip.mark()]);
        cache
            .put_marked(
                &priv_key,
                "{}",
                &bundle,
                Some(&joined_priv),
                &["parent:1".to_owned()],
            )
            .unwrap();
        let (_, _, loaded_mark) = cache
            .get_with_mark(&priv_key, &["pool".to_owned()])
            .unwrap()
            .unwrap();
        let loaded_mark = loaded_mark.expect("mark sidecar present");
        assert!(loaded_mark.is_private());
        assert!(loaded_mark.private_namespaces.contains("private:fixture"));
        assert!(loaded_mark.licences.contains("Apache-2.0"));
        // Covariance derived via Marked::derive inherits private:fixture.
        let cov = Marked::<Vec<f64>>::derive(&[&loaded_mark], || vec![1.0, 0.0, 0.0, 1.0]);
        assert!(cov.mark().is_private());
        assert!(cov.mark().private_namespaces.contains("private:fixture"));

        // Public clip entry carries no private namespaces.
        let pub_key = LatentCache::compute_key("w:0", "pub", "16@8", &["pool".to_owned()]).to_hex();
        let pub_bundle = LatentTapBundle {
            cache_key_hex: pub_key.clone(),
            layers,
        };
        let joined_pub = WmMark::join(&[&model_mark, pub_clip.mark()]);
        cache
            .put_marked(
                &pub_key,
                "{}",
                &pub_bundle,
                Some(&joined_pub),
                &["parent:2".to_owned()],
            )
            .unwrap();
        let (_, _, pub_loaded_mark) = cache
            .get_with_mark(&pub_key, &["pool".to_owned()])
            .unwrap()
            .unwrap();
        assert!(!pub_loaded_mark.unwrap().is_private());
    }

    #[test]
    fn latent_cache_keeps_layers_whose_sanitized_names_would_collide() {
        // Cache files are named by a hash of the full tap name, so `a/b` and `a_b` (which a
        // character-sanitizing scheme maps to one file) are stored and returned separately.
        let dir = std::env::temp_dir().join(format!(
            "frob-wm-cache-col-{}-{}",
            std::process::id(),
            CACHE_TMP_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let cache = LatentCache::open(&dir).expect("open cache");
        let key = LatentCache::compute_key("w:0", "abc", "16@5", &[]).to_hex();
        let mut layers = BTreeMap::new();
        layers.insert(
            "a/b".to_owned(),
            NpyArray::new(vec![1], NpyDtype::F32, vec![1.0]).unwrap(),
        );
        layers.insert(
            "a_b".to_owned(),
            NpyArray::new(vec![1], NpyDtype::F32, vec![2.0]).unwrap(),
        );
        let bundle = LatentTapBundle {
            cache_key_hex: key.clone(),
            layers,
        };
        cache.put(&key, "{}", &bundle).unwrap();
        let (_, got) = cache
            .get(&key, &["a/b".to_owned(), "a_b".to_owned()])
            .unwrap()
            .expect("both layers cached");
        assert_eq!(got.layers["a/b"].data, vec![1.0]);
        assert_eq!(got.layers["a_b"].data, vec![2.0]);
    }

    #[test]
    fn npz_zip64_overflowing_offsets_and_truncated_cache_digests_fail_safely() {
        // 1. Hostile ZIP64 EOCD locator pointing at u64::MAX - 5 must NEVER panic on +56 overflow.
        let mut hostile_z64 = Vec::new();
        hostile_z64.extend_from_slice(&ZIP64_LOCATOR_MAGIC.to_le_bytes());
        hostile_z64.extend_from_slice(&0u32.to_le_bytes());
        hostile_z64.extend_from_slice(&(u64::MAX - 5).to_le_bytes());
        hostile_z64.extend_from_slice(&1u32.to_le_bytes());
        hostile_z64.extend_from_slice(&ZIP_EOCD_MAGIC.to_le_bytes());
        hostile_z64.extend_from_slice(&[0u8; 18]);
        assert!(decode_npz(&hostile_z64).is_err());

        // 2. Truncated digests.tsv in LatentCache must be treated as a cache miss (Ok(None)).
        let dir = std::env::temp_dir().join(format!(
            "frob-wm-cache-trunc-{}-{}",
            std::process::id(),
            CACHE_TMP_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let cache = LatentCache::open(&dir).expect("open cache");
        let key = LatentCache::compute_key("w:0", "abc", "16@8", &["pool".to_owned()]).to_hex();
        let mut layers = BTreeMap::new();
        layers.insert(
            "pool".to_owned(),
            NpyArray::new(vec![2], NpyDtype::F32, vec![1.0, 2.0]).unwrap(),
        );
        let bundle = LatentTapBundle {
            cache_key_hex: key.clone(),
            layers,
        };
        cache.put(&key, r#"{"ok":true}"#, &bundle).unwrap();
        assert!(cache.get(&key, &["pool".to_owned()]).unwrap().is_some());

        // Truncate the generation's integrity manifest -> must miss cleanly!
        let current = fs::read_to_string(dir.join(&key).join("current")).unwrap();
        let generation = current.lines().nth(1).unwrap().to_owned();
        fs::write(dir.join(&key).join(&generation).join("integrity"), b"").unwrap();
        assert!(cache.get(&key, &["pool".to_owned()]).unwrap().is_none());

        // 3. Case-variant tap layers (`Block.0`, `block.0`) are distinct layers, stored in
        // distinct hashed files even on a case-insensitive filesystem.
        let case_key =
            LatentCache::compute_key("w:0", "case", "16@8", &["Block.0".to_owned()]).to_hex();
        let case_bundle = LatentTapBundle {
            cache_key_hex: case_key.clone(),
            layers: BTreeMap::from([
                (
                    "Block.0".to_owned(),
                    NpyArray::new(vec![1], NpyDtype::F32, vec![1.0]).unwrap(),
                ),
                (
                    "block.0".to_owned(),
                    NpyArray::new(vec![1], NpyDtype::F32, vec![2.0]).unwrap(),
                ),
            ]),
        };
        cache.put(&case_key, "{}", &case_bundle).unwrap();
        let (_, case_got) = cache
            .get(&case_key, &["Block.0".to_owned(), "block.0".to_owned()])
            .unwrap()
            .expect("case-variant layers cached");
        assert_eq!(case_got.layers["Block.0"].data, vec![1.0]);
        assert_eq!(case_got.layers["block.0"].data, vec![2.0]);

        // 4. Privacy-mark downgrade attack: rewriting `<key>.mark.json` to strip `private:acme`
        // MUST trigger a cache miss via digests.tsv!
        let key_priv =
            LatentCache::compute_key("w:0", "priv", "16@8", &["pool".to_owned()]).to_hex();
        let priv_mark = WmMark::from_scope_and_licence(
            &DatasetScope::Private("acme".to_owned()),
            Some("Apache-2.0"),
        );
        let pub_mark = WmMark::from_scope_and_licence(&DatasetScope::Public, Some("Apache-2.0"));
        let priv_bundle = LatentTapBundle {
            cache_key_hex: key_priv.clone(),
            layers: BTreeMap::from([(
                "pool".to_owned(),
                NpyArray::new(vec![2], NpyDtype::F32, vec![1.0, 2.0]).unwrap(),
            )]),
        };
        cache
            .put_marked(
                &key_priv,
                r#"{"ok":true}"#,
                &priv_bundle,
                Some(&priv_mark),
                &[],
            )
            .unwrap();
        let hit = cache
            .get_with_mark(&key_priv, &["pool".to_owned()])
            .unwrap()
            .expect("marked cache hit");
        assert!(hit.2.as_ref().unwrap().is_private());

        // Overwrite the generation's mark with a downgraded public mark -> MUST miss (Ok(None)),
        // because the integrity manifest no longer authenticates it; read_mark refuses it.
        let downgraded = pub_mark.to_sidecar_json(&[]).unwrap();
        let current = fs::read_to_string(dir.join(&key_priv).join("current")).unwrap();
        let generation = current.lines().nth(1).unwrap().to_owned();
        let mark_path = dir.join(&key_priv).join(&generation).join(CACHE_MARK_FILE);
        fs::remove_file(&mark_path).unwrap();
        fs::write(&mark_path, downgraded.as_bytes()).unwrap();
        assert!(
            cache
                .get_with_mark(&key_priv, &["pool".to_owned()])
                .unwrap()
                .is_none()
        );
        assert!(cache.read_mark(&key_priv).is_err());
    }
}

#[cfg(test)]
mod cache_tests {
    use super::*;

    fn fixture(label: &str) -> (LatentCache, String) {
        let seq = NEXT_CACHE_GENERATION.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "frob-cache-{label}-{}-{nanos}-{seq}",
            std::process::id()
        ));
        (LatentCache::open(root).unwrap(), "a".repeat(64))
    }

    fn scalar_bundle(key: &str, value: f64) -> LatentTapBundle {
        LatentTapBundle {
            cache_key_hex: key.to_owned(),
            layers: BTreeMap::from([(
                "block/final".to_owned(),
                NpyArray::new(vec![1], NpyDtype::F64, vec![value]).unwrap(),
            )]),
        }
    }

    fn generation_dir(cache: &LatentCache, key: &str) -> PathBuf {
        let dir = cache.entry_dir(key).unwrap();
        let index = fs::read_to_string(dir.join("current")).unwrap();
        dir.join(index.lines().nth(1).unwrap())
    }

    #[test]
    fn inference_cache_key_binds_seed_worker_and_unambiguous_taps() {
        let taps = vec!["a".to_owned(), "b".to_owned()];
        let key = |seed, worker, names: &[String]| {
            LatentCache::compute_inference_key("model", "clip", "window", names, seed, worker)
                .to_hex()
        };
        assert_ne!(key(1, "live", &taps), key(2, "live", &taps));
        assert_ne!(key(1, "live", &taps), key(1, "synthetic", &taps));
        assert_ne!(key(1, "live", &taps), key(1, "live", &["a,b".to_owned()]));
        assert_ne!(
            key(1, "live", &taps),
            key(1, "live", &["b".to_owned(), "a".to_owned()])
        );
        assert_ne!(
            LatentCache::compute_key("m|c", "d", "w", &taps),
            LatentCache::compute_key("m", "c|d", "w", &taps),
        );
        assert_eq!(
            LatentCache::compute_key("m", "c", "w", &taps),
            LatentCache::compute_key("m", "c", "w", &["b".to_owned(), "a".to_owned()]),
        );
    }

    #[test]
    fn cache_roundtrip_preserves_colliding_layer_names_and_metadata_bytes() {
        let (cache, key) = fixture("names");
        let bundle = LatentTapBundle {
            cache_key_hex: key.clone(),
            layers: BTreeMap::from([
                (
                    "block/final".to_owned(),
                    NpyArray::new(vec![], NpyDtype::F64, vec![1.25]).unwrap(),
                ),
                (
                    "block_final".to_owned(),
                    NpyArray::new(vec![2], NpyDtype::F32, vec![2.5, -3.0]).unwrap(),
                ),
            ]),
        };
        let metadata = r#"{"speed_mps":1.2345678901234567,"collision_risk":0.0000000000123,"model_mode":"synthetic"}"#;
        cache.put(&key, metadata, &bundle).unwrap();
        let taps = bundle.layers.keys().cloned().collect::<Vec<_>>();
        let (roundtrip_metadata, roundtrip_bundle) = cache.get(&key, &taps).unwrap().unwrap();
        assert_eq!(roundtrip_metadata, metadata);
        assert_eq!(roundtrip_bundle, bundle);
    }

    #[test]
    fn cache_corrupt_metadata_and_latents_are_misses_and_can_be_replaced() {
        let (cache, key) = fixture("corrupt");
        let bundle = scalar_bundle(&key, 1.0);
        let taps = vec!["block/final".to_owned()];
        assert!(cache.get(&key, &taps).unwrap().is_none());
        assert_eq!(cache.take_corruption(), None);
        cache.put(&key, r#"{"version":1}"#, &bundle).unwrap();
        let old = generation_dir(&cache, &key);
        fs::write(old.join("output.json"), br#"{"version":2}"#).unwrap();
        assert!(cache.get(&key, &taps).unwrap().is_none());

        cache.put(&key, r#"{"version":1}"#, &bundle).unwrap();
        assert!(old.is_dir(), "repair preserves existing generations");
        assert!(cache.get(&key, &taps).unwrap().is_some());
        assert_eq!(
            cache.clone().take_corruption(),
            Some((key.clone(), "invalid cache generation"))
        );
        assert_eq!(cache.take_corruption(), None);
        let file = generation_dir(&cache, &key).join(LatentCache::layer_filename(&taps[0]));
        let mut bytes = fs::read(&file).unwrap();
        *bytes.last_mut().unwrap() ^= 1;
        fs::write(file, bytes).unwrap();
        assert!(cache.get(&key, &taps).unwrap().is_none());
    }

    #[test]
    fn cache_rejects_invalid_arrays_and_authenticated_non_finite_payloads() {
        let (cache, key) = fixture("finite");
        for value in [f64::NAN, f64::INFINITY] {
            assert!(cache.put(&key, "{}", &scalar_bundle(&key, value)).is_err());
        }
        let mut overflow = scalar_bundle(&key, f64::MAX);
        overflow.layers.get_mut("block/final").unwrap().dtype = NpyDtype::F32;
        assert!(cache.put(&key, "{}", &overflow).is_err());
        let mut wrong_shape = scalar_bundle(&key, 1.0);
        wrong_shape.layers.get_mut("block/final").unwrap().shape = vec![2];
        assert!(cache.put(&key, "{}", &wrong_shape).is_err());

        cache.put(&key, "{}", &scalar_bundle(&key, 1.0)).unwrap();
        let dir = generation_dir(&cache, &key);
        let name = LatentCache::layer_filename("block/final");
        let bytes = NpyArray::new(vec![1], NpyDtype::F64, vec![f64::NAN])
            .unwrap()
            .encode_npy()
            .unwrap();
        fs::write(dir.join(&name), &bytes).unwrap();
        let mut manifest =
            CacheManifest::parse(&fs::read(dir.join("integrity")).unwrap(), &key).unwrap();
        manifest.add(name, &bytes);
        let manifest_bytes = manifest.encode(&key);
        fs::write(dir.join("integrity"), manifest_bytes.as_bytes()).unwrap();
        let generation = dir.file_name().unwrap().to_str().unwrap();
        let index = format!(
            "{CACHE_INDEX_SCHEMA}\n{generation}\n{}\n",
            cache_file_digest(manifest_bytes.as_bytes())
        );
        fs::write(cache.entry_dir(&key).unwrap().join("current"), index).unwrap();
        assert!(
            cache
                .get(&key, &["block/final".to_owned()])
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn cache_bounds_manifests_and_refuses_unverified_legacy_entries() {
        let (cache, key) = fixture("bounds");
        let dir = cache.entry_dir(&key).unwrap();
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("output.json"), b"{}").unwrap();
        assert!(cache.get(&key, &[]).unwrap().is_none());

        let digest = "0".repeat(64);
        let oversized = format!(
            "{CACHE_MANIFEST_SCHEMA}\nkey {key}\noutput.json {} {digest}\n",
            MAX_CACHE_METADATA_BYTES + 1
        );
        assert!(CacheManifest::parse(oversized.as_bytes(), &key).is_none());
        let duplicate = format!(
            "{CACHE_MANIFEST_SCHEMA}\nkey {key}\noutput.json 2 {digest}\noutput.json 2 {digest}\n"
        );
        assert!(CacheManifest::parse(duplicate.as_bytes(), &key).is_none());
        let wrong_key = format!(
            "{CACHE_MANIFEST_SCHEMA}\nkey {}\noutput.json 2 {digest}\n",
            "b".repeat(64)
        );
        assert!(CacheManifest::parse(wrong_key.as_bytes(), &key).is_none());

        let huge = dir.join("oversized");
        fs::File::create(&huge).unwrap().set_len(1024).unwrap();
        assert!(read_cache_file(&huge, 16).is_none());
        let traversal = format!("{CACHE_INDEX_SCHEMA}\n../outside\n{digest}\n");
        fs::write(dir.join("current"), traversal).unwrap();
        assert!(cache.get(&key, &[]).unwrap().is_none());
    }

    #[test]
    fn cache_refuses_hash_valid_npy_headers_over_64_kib() {
        let (cache, key) = fixture("header-cap");
        cache.put(&key, "{}", &scalar_bundle(&key, 1.0)).unwrap();
        let mut header = "{'descr': '<f8', 'fortran_order': False, 'shape': (1,), }".to_owned();
        // A v2 header can represent this length; its valid shape and finite payload
        // must not let it bypass the independent 64 KiB header budget.
        header.extend(std::iter::repeat_n(' ', 65536 - header.len()));
        header.push('\n');
        let mut bytes = b"\x93NUMPY\x02\x00".to_vec();
        bytes.extend_from_slice(&(header.len() as u32).to_le_bytes());
        bytes.extend_from_slice(header.as_bytes());
        bytes.extend_from_slice(&1.0_f64.to_le_bytes());
        assert!(NpyArray::decode_npy(&bytes).is_err());

        let dir = generation_dir(&cache, &key);
        let name = LatentCache::layer_filename("block/final");
        fs::write(dir.join(&name), &bytes).unwrap();
        let mut manifest =
            CacheManifest::parse(&fs::read(dir.join("integrity")).unwrap(), &key).unwrap();
        manifest.add(name, &bytes);
        let manifest_bytes = manifest.encode(&key);
        fs::write(dir.join("integrity"), manifest_bytes.as_bytes()).unwrap();
        let generation = dir.file_name().unwrap().to_str().unwrap();
        let index = format!(
            "{CACHE_INDEX_SCHEMA}\n{generation}\n{}\n",
            cache_file_digest(manifest_bytes.as_bytes())
        );
        fs::write(cache.entry_dir(&key).unwrap().join("current"), index).unwrap();
        assert!(
            cache
                .get(&key, &["block/final".to_owned()])
                .unwrap()
                .is_none()
        );
    }

    #[cfg(unix)]
    #[test]
    fn cache_reader_does_not_follow_symlinks() {
        let (cache, _) = fixture("symlink");
        let regular = cache.root().join("regular");
        let link = cache.root().join("link");
        fs::write(&regular, b"{}").unwrap();
        std::os::unix::fs::symlink(&regular, &link).unwrap();
        assert_eq!(read_cache_file(&regular, 16).unwrap(), b"{}");
        assert!(read_cache_file(&link, 16).is_none());
    }

    #[test]
    fn concurrent_cache_writers_publish_complete_snapshots() {
        let (cache, key) = fixture("concurrent");
        cache
            .put(&key, r#"{"version":0}"#, &scalar_bundle(&key, 0.0))
            .unwrap();
        let mut writers = Vec::new();
        for version in [1, 2] {
            let writer = cache.clone();
            let writer_key = key.clone();
            writers.push(std::thread::spawn(move || {
                for _ in 0..8 {
                    writer
                        .put(
                            &writer_key,
                            &format!(r#"{{"version":{version}}}"#),
                            &scalar_bundle(&writer_key, f64::from(version)),
                        )
                        .unwrap();
                }
            }));
        }
        for _ in 0..100 {
            let (metadata, bundle) = cache
                .get(&key, &["block/final".to_owned()])
                .unwrap()
                .unwrap();
            let version = bundle.layers["block/final"].data[0] as u32;
            assert_eq!(metadata, format!(r#"{{"version":{version}}}"#));
            std::thread::yield_now();
        }
        for writer in writers {
            writer.join().unwrap();
        }
    }

    #[test]
    fn decode_npy_enforces_strict_python_dict_header_grammar() {
        let wrap = |hdr: &str, payload: &[u8]| -> Vec<u8> {
            let mut out = Vec::new();
            out.extend_from_slice(NPY_MAGIC);
            out.extend_from_slice(&[1, 0]);
            out.extend_from_slice(&(hdr.len() as u16).to_le_bytes());
            out.extend_from_slice(hdr.as_bytes());
            out.extend_from_slice(payload);
            out
        };

        // Valid double-quoted dict with reordered keys and 0-D scalar shape `()`.
        let ok_scalar = wrap(
            "{\"shape\": (), \"fortran_order\": False, \"descr\": \"<f4\"}\n",
            &3.25f32.to_le_bytes(),
        );
        let decoded = NpyArray::decode_npy(&ok_scalar).expect("valid 0-D scalar");
        assert!(decoded.shape.is_empty());
        assert_eq!(decoded.data, vec![3.25]);

        // Hostile headers that ad-hoc `find()` scanners previously accepted.
        let one_f32 = 1.0f32.to_le_bytes();
        for bad_hdr in [
            // Missing braces / unclosed dict
            "'descr': '<f4', 'fortran_order': False, 'shape': (1,)\n",
            "{'descr': '<f4', 'fortran_order': False, 'shape': (1,)\n",
            // Trailing junk after `}`
            "{'descr': '<f4', 'fortran_order': False, 'shape': (1,)} trailing\n",
            // Duplicate key
            "{'descr': '<f4', 'descr': '<f8', 'fortran_order': False, 'shape': (1,)}\n",
            // Unknown extra key
            "{'descr': '<f4', 'fortran_order': False, 'shape': (1,), 'extra': 1}\n",
            // Garbage between key and colon
            "{'descr' junk : '<f4', 'fortran_order': False, 'shape': (1,)}\n",
            // 1-D tuple missing trailing comma
            "{'descr': '<f4', 'fortran_order': False, 'shape': (1)}\n",
            // Signed integer in shape tuple
            "{'descr': '<f4', 'fortran_order': False, 'shape': (+1,)}\n",
        ] {
            let raw = wrap(bad_hdr, &one_f32);
            assert!(
                NpyArray::decode_npy(&raw).is_err(),
                "hostile header must be rejected: {bad_hdr:?}"
            );
        }
    }
}
