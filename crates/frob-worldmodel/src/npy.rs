//! Pure safe-Rust NumPy `.npy` (v1.0/v2.0/v3.0) & stored-only `.npz` (ZIP + ZIP64) codecs and
//! marked content-addressed `LatentCache` (`UWM-01`, `ADR-WM-03`, `BD-036`, `NC-0430`).
//!
//! Every `.npy` read routes byte strides explicitly through `frob_weights::stride::ByteStrides`
//! so signed byte-stride vs unsigned element-stride aliasing (`BD-036`, `CX-218`) is structurally
//! impossible. Determinism D0; zero `unsafe`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use frob_core::id::Blake3;
use frob_weights::stride::{ByteStrides, NegativeStridePolicy};
use frob_weights::{domain_hash, domain_hash_hex};

use crate::WorldModelError;
use crate::license::WmMark;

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

        let descr = extract_py_str(hdr, "descr")?;
        let dtype = NpyDtype::parse_descr(&descr)?;
        let fortran_order = extract_py_bool(hdr, "fortran_order")?;
        let shape = extract_py_shape(hdr)?;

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

#[cfg(not(feature = "nc-0430"))]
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
    if disk_no != 0 || cd_disk != 0 {
        return Err(WorldModelError::WorkerFault {
            detail: "multi-disk .npz archives are unsupported".to_owned(),
        });
    }

    // Handle ZIP64 EOCD locator (20 bytes directly preceding EOCD) when present.
    if eocd_pos >= 20 && read_u32_le(bytes, eocd_pos - 20)? == ZIP64_LOCATOR_MAGIC {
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
        total_entries = read_u64_le(bytes, z64_off_usize + 32)?;
        cd_size = read_u64_le(bytes, z64_off_usize + 40)?;
        cd_offset = read_u64_le(bytes, z64_off_usize + 48)?;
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
    if cd_end > eocd_pos {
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

        #[cfg(not(feature = "nc-0430"))]
        validate_npz_member_name(&name)?;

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

    Ok(out)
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

        out.extend_from_slice(&ZIP_LOCAL_MAGIC.to_le_bytes());
        out.extend_from_slice(&ver_needed.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // flags
        out.extend_from_slice(&0u16.to_le_bytes()); // method = stored
        out.extend_from_slice(&0u16.to_le_bytes()); // mod time
        out.extend_from_slice(&0u16.to_le_bytes()); // mod date
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size32.to_le_bytes());
        out.extend_from_slice(&size32.to_le_bytes());
        out.extend_from_slice(&(fname.len() as u16).to_le_bytes());
        out.extend_from_slice(&(extra.len() as u16).to_le_bytes());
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
        out.extend_from_slice(&(fname.len() as u16).to_le_bytes());
        out.extend_from_slice(&(extra.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // comment len
        out.extend_from_slice(&0u16.to_le_bytes()); // disk start
        out.extend_from_slice(&0u16.to_le_bytes()); // int attrs
        out.extend_from_slice(&0u32.to_le_bytes()); // ext attrs
        out.extend_from_slice(&off32.to_le_bytes());
        out.extend_from_slice(fname.as_bytes());
        out.extend_from_slice(&extra);
    }
    let cd_size = (out.len() as u64) - cd_offset;
    let count = cd_entries.len() as u16;

    // EOCD
    out.extend_from_slice(&ZIP_EOCD_MAGIC.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&(cd_size as u32).to_le_bytes());
    out.extend_from_slice(&(cd_offset as u32).to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());

    Ok(out)
}

fn extract_py_str(hdr: &str, key: &str) -> Result<String, WorldModelError> {
    let needle_sq = format!("'{key}'");
    let needle_dq = format!("\"{key}\"");
    let pos = hdr
        .find(&needle_sq)
        .or_else(|| hdr.find(&needle_dq))
        .ok_or_else(|| WorldModelError::ManifestCorrupt {
            detail: format!("npy header missing key `{key}`"),
        })?;
    let rest = &hdr[pos + key.len() + 2..];
    let colon = rest
        .find(':')
        .ok_or_else(|| WorldModelError::ManifestCorrupt {
            detail: format!("npy header missing colon after `{key}`"),
        })?;
    let after = rest[colon + 1..].trim_start();
    let quote = after
        .chars()
        .next()
        .ok_or_else(|| WorldModelError::ManifestCorrupt {
            detail: format!("npy header truncated value for `{key}`"),
        })?;
    if quote != '\'' && quote != '"' {
        return Err(WorldModelError::ManifestCorrupt {
            detail: format!("npy header expected string for `{key}`"),
        });
    }
    let val_rest = &after[1..];
    let end = val_rest
        .find(quote)
        .ok_or_else(|| WorldModelError::ManifestCorrupt {
            detail: format!("npy header unterminated string for `{key}`"),
        })?;
    Ok(val_rest[..end].to_owned())
}

fn extract_py_bool(hdr: &str, key: &str) -> Result<bool, WorldModelError> {
    let needle_sq = format!("'{key}'");
    let needle_dq = format!("\"{key}\"");
    let pos = hdr
        .find(&needle_sq)
        .or_else(|| hdr.find(&needle_dq))
        .ok_or_else(|| WorldModelError::ManifestCorrupt {
            detail: format!("npy header missing key `{key}`"),
        })?;
    let rest = &hdr[pos + key.len() + 2..];
    let colon = rest
        .find(':')
        .ok_or_else(|| WorldModelError::ManifestCorrupt {
            detail: format!("npy header missing colon after `{key}`"),
        })?;
    let after = rest[colon + 1..].trim_start();
    let has_boundary = |tail: &str| {
        tail.as_bytes()
            .first()
            .is_none_or(|&b| !(b.is_ascii_alphanumeric() || b == b'_'))
    };
    if let Some(tail) = after.strip_prefix("True")
        && has_boundary(tail)
    {
        Ok(true)
    } else if let Some(tail) = after.strip_prefix("False")
        && has_boundary(tail)
    {
        Ok(false)
    } else {
        Err(WorldModelError::ManifestCorrupt {
            detail: format!("npy header invalid bool for `{key}`"),
        })
    }
}

fn extract_py_shape(hdr: &str) -> Result<Vec<usize>, WorldModelError> {
    let pos = hdr
        .find("'shape'")
        .or_else(|| hdr.find("\"shape\""))
        .ok_or_else(|| WorldModelError::ManifestCorrupt {
            detail: "npy header missing `shape`".to_owned(),
        })?;
    let rest = &hdr[pos + 7..];
    let colon = rest
        .find(':')
        .ok_or_else(|| WorldModelError::ManifestCorrupt {
            detail: "npy header missing colon after `shape`".to_owned(),
        })?;
    let after = rest[colon + 1..].trim_start();
    let open =
        after
            .find('(')
            .filter(|&i| i == 0)
            .ok_or_else(|| WorldModelError::ManifestCorrupt {
                detail: "npy header missing `(` for shape".to_owned(),
            })?;
    let close = after[open + 1..]
        .find(')')
        .ok_or_else(|| WorldModelError::ManifestCorrupt {
            detail: "npy header missing `)` for shape".to_owned(),
        })?;
    let inner = after[open + 1..open + 1 + close].trim();
    if inner.is_empty() {
        return Ok(Vec::new());
    }
    let parts: Vec<&str> = inner.split(',').collect();
    let mut dims = Vec::with_capacity(parts.len());
    for (idx, part) in parts.iter().enumerate() {
        let p = part.trim();
        if p.is_empty() {
            // Permit only a single trailing comma after at least one dimension (e.g. `(16,)`).
            if idx + 1 == parts.len() && !dims.is_empty() {
                continue;
            }
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!("malformed empty slot in npy shape `({inner})`"),
            });
        }
        let d: usize = p.parse().map_err(|e| WorldModelError::ManifestCorrupt {
            detail: format!("invalid npy shape dim `{p}`: {e}"),
        })?;
        dims.push(d);
    }
    Ok(dims)
}

/// Extracted intermediate layer activation bundle stored in `.npy` files inside `LatentCache`.
#[derive(Debug, Clone, PartialEq)]
pub struct LatentTapBundle {
    pub cache_key_hex: String,
    pub layers: BTreeMap<String, NpyArray>,
}

/// Content-addressed on-disk `.npy` latent activation cache (`UWM-01`, `ADR-WM-03`, §5 mark sidecars).
///
/// Keyed strictly by `BLAKE3("frob.wm.latent_cache/1" || model_weight_id || clip_digest || window_spec || tap_layers)`.
#[derive(Debug, Clone)]
pub struct LatentCache {
    root: PathBuf,
}

impl LatentCache {
    pub fn open(root: impl AsRef<Path>) -> Result<Self, WorldModelError> {
        let root = root.as_ref().to_path_buf();
        fs::create_dir_all(&root).map_err(|e| WorldModelError::Io {
            context: format!("create latent cache dir {}", root.display()),
            detail: e.to_string(),
        })?;
        Ok(Self { root })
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
        let preimage = format!(
            "{model_weight_id}|{clip_digest_hex}|{window_desc}|{}",
            sorted.join(",")
        );
        domain_hash("frob.wm.latent_cache/1", preimage.as_bytes())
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

    fn sanitize_layer_filename(layer: &str) -> Result<String, WorldModelError> {
        if layer.is_empty() || layer == "." || layer.contains("..") || layer.contains('\0') {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!("invalid latent cache layer name `{layer}`"),
            });
        }
        let mut out = String::with_capacity(layer.len());
        for ch in layer.chars() {
            if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' || ch == '.' {
                out.push(ch);
            } else {
                out.push('_');
            }
        }
        Ok(format!("{out}.npy"))
    }

    /// Read the computed `<key>.mark.json` sidecar if present (`UWM-01` §5).
    pub fn read_mark(&self, key_hex: &str) -> Result<Option<WmMark>, WorldModelError> {
        let dir = self.entry_dir(key_hex)?;
        let mark_path = dir.join(format!("{key_hex}.mark.json"));
        let Ok(meta) = fs::symlink_metadata(&mark_path) else {
            return Ok(None);
        };
        if meta.file_type().is_symlink()
            || !meta.file_type().is_file()
            || meta.len() > crate::license::MAX_MANIFEST_BYTES as u64
        {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!("invalid or oversized mark sidecar for {key_hex}"),
            });
        }
        let Some(bytes) =
            read_bounded_regular_cache_file(&mark_path, crate::license::MAX_MANIFEST_BYTES)
        else {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!("invalid or oversized mark sidecar for {key_hex}"),
            });
        };
        let (mark, _) = WmMark::from_sidecar_json(&bytes)?;
        Ok(Some(mark))
    }

    /// Look up cached `.npy` layer taps + response metadata JSON for `key_hex`.
    ///
    /// Corrupted cache entries (failing digest check or `.npy` decoding) are treated as cache
    /// misses (`Ok(None)`, `UWM-01` §4) so bad cache data is never returned.
    pub fn get(
        &self,
        key_hex: &str,
        tap_layers: &[String],
    ) -> Result<Option<(String, LatentTapBundle)>, WorldModelError> {
        Ok(self
            .get_with_mark(key_hex, tap_layers)?
            .map(|(json, bundle, _)| (json, bundle)))
    }

    /// Look up cached `.npy` layer taps, response JSON, and computed [`WmMark`] sidecar.
    pub fn get_with_mark(
        &self,
        key_hex: &str,
        tap_layers: &[String],
    ) -> Result<Option<(String, LatentTapBundle, Option<WmMark>)>, WorldModelError> {
        let dir = self.entry_dir(key_hex)?;
        let mut seen_fnames: BTreeMap<String, String> = BTreeMap::new();
        for layer in tap_layers {
            let fname = Self::sanitize_layer_filename(layer)?;
            let folded = fname.to_ascii_lowercase();
            if let Some(prev) = seen_fnames.insert(folded, layer.clone())
                && prev != *layer
            {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: format!(
                        "tap layers `{prev}` and `{layer}` collide on cache file `{fname}`"
                    ),
                });
            }
        }
        let meta_path = dir.join("output.json");
        let Some(meta_bytes) =
            read_bounded_regular_cache_file(&meta_path, crate::license::MAX_MANIFEST_BYTES)
        else {
            return Ok(None);
        };
        let Ok(meta_json) = String::from_utf8(meta_bytes) else {
            return Ok(None);
        };
        let digests_path = dir.join("digests.tsv");
        let expected_digests = if fs::symlink_metadata(&digests_path).is_ok() {
            match read_optional_digests(&digests_path) {
                Some(m) => Some(m),
                None => return Ok(None),
            }
        } else {
            None
        };
        if let Some(ref map) = expected_digests {
            let Some(expected_meta_b3) = map.get("output.json") else {
                return Ok(None);
            };
            let actual_meta_b3 = domain_hash_hex("frob.wm.cache_file/1", meta_json.as_bytes());
            if actual_meta_b3 != *expected_meta_b3 {
                return Ok(None);
            }
        }
        let mut layers = BTreeMap::new();
        for layer in tap_layers {
            let fname = Self::sanitize_layer_filename(layer)?;
            let p = dir.join(&fname);
            let Some(bytes) = read_bounded_regular_cache_file(&p, MAX_ARRAY_BYTES) else {
                return Ok(None);
            };
            if let Some(ref map) = expected_digests {
                // When digests.tsv exists, every requested layer MUST have a matching digest
                // (truncated or stripped digests.tsv is treated as a corrupt cache miss).
                let Some(expected_b3) = map.get(&fname) else {
                    return Ok(None);
                };
                let actual_b3 = domain_hash_hex("frob.wm.cache_file/1", &bytes);
                if actual_b3 != *expected_b3 {
                    return Ok(None);
                }
            }
            let Ok(arr) = NpyArray::decode_npy(&bytes) else {
                // Cache-corrupt `.npy`: treat as miss (UWM-01 §4).
                return Ok(None);
            };
            layers.insert(layer.clone(), arr);
        }
        let mark_fname = format!("{key_hex}.mark.json");
        let mark_path = dir.join(&mark_fname);
        let mark = if let Some(ref map) = expected_digests
            && let Some(expected_mark_b3) = map.get(&mark_fname)
        {
            let Some(mark_bytes) =
                read_bounded_regular_cache_file(&mark_path, crate::license::MAX_MANIFEST_BYTES)
            else {
                return Ok(None);
            };
            let actual_mark_b3 = domain_hash_hex("frob.wm.cache_file/1", &mark_bytes);
            if actual_mark_b3 != *expected_mark_b3 {
                return Ok(None);
            }
            let Ok((m, _)) = WmMark::from_sidecar_json(&mark_bytes) else {
                return Ok(None);
            };
            Some(m)
        } else {
            match self.read_mark(key_hex) {
                Ok(m) => m,
                Err(_) => return Ok(None),
            }
        };
        Ok(Some((
            meta_json,
            LatentTapBundle {
                cache_key_hex: key_hex.to_owned(),
                layers,
            },
            mark,
        )))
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

    /// Persist canonical output metadata JSON, `.npy` layer taps, per-file integrity digests,
    /// and `<key>.mark.json` (`frob.wm.mark/1`) sidecar atomically under `key_hex` (`UWM-01` §5).
    pub fn put_marked(
        &self,
        key_hex: &str,
        output_json: &str,
        bundle: &LatentTapBundle,
        mark: Option<&WmMark>,
        parent_digests: &[String],
    ) -> Result<(), WorldModelError> {
        let dir = self.entry_dir(key_hex)?;
        let mut seen_fnames: BTreeMap<String, &str> = BTreeMap::new();
        for layer in bundle.layers.keys() {
            let fname = Self::sanitize_layer_filename(layer)?;
            let folded = fname.to_ascii_lowercase();
            if let Some(prev) = seen_fnames.insert(folded, layer.as_str())
                && prev != layer.as_str()
            {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: format!(
                        "tap layers `{prev}` and `{layer}` collide on cache file `{fname}`"
                    ),
                });
            }
        }
        fs::create_dir_all(&dir).map_err(|e| WorldModelError::Io {
            context: format!("create cache entry dir {}", dir.display()),
            detail: e.to_string(),
        })?;
        let pid = std::process::id();
        let mut digests_buf = String::new();
        for (layer, arr) in &bundle.layers {
            let bytes = arr.encode_npy()?;
            let fname = Self::sanitize_layer_filename(layer)?;
            let b3 = domain_hash_hex("frob.wm.cache_file/1", &bytes);
            digests_buf.push_str(&fname);
            digests_buf.push('\t');
            digests_buf.push_str(&b3);
            digests_buf.push('\n');
            let seq = CACHE_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let tmp_path = dir.join(format!(".{fname}.{pid}.{seq}.tmp"));
            let path = dir.join(&fname);
            fs::write(&tmp_path, &bytes).map_err(|e| WorldModelError::Io {
                context: format!("write temp cached npy layer `{layer}`"),
                detail: e.to_string(),
            })?;
            fs::rename(&tmp_path, &path).map_err(|e| WorldModelError::Io {
                context: format!("rename cached npy layer `{layer}`"),
                detail: e.to_string(),
            })?;
        }
        if let Some(m) = mark {
            let sidecar_json = m.to_sidecar_json(parent_digests)?;
            let mark_fname = format!("{key_hex}.mark.json");
            let mark_b3 = domain_hash_hex("frob.wm.cache_file/1", sidecar_json.as_bytes());
            digests_buf.push_str(&mark_fname);
            digests_buf.push('\t');
            digests_buf.push_str(&mark_b3);
            digests_buf.push('\n');
            let seq_m = CACHE_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let tmp_mark = dir.join(format!(".{mark_fname}.{pid}.{seq_m}.tmp"));
            fs::write(&tmp_mark, sidecar_json.as_bytes()).map_err(|e| WorldModelError::Io {
                context: format!("write mark sidecar for {key_hex}"),
                detail: e.to_string(),
            })?;
            fs::rename(&tmp_mark, dir.join(&mark_fname)).map_err(|e| WorldModelError::Io {
                context: format!("rename mark sidecar for {key_hex}"),
                detail: e.to_string(),
            })?;
        }
        let out_b3 = domain_hash_hex("frob.wm.cache_file/1", output_json.as_bytes());
        digests_buf.push_str("output.json\t");
        digests_buf.push_str(&out_b3);
        digests_buf.push('\n');
        let seq_d = CACHE_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp_dig = dir.join(format!(".digests.tsv.{pid}.{seq_d}.tmp"));
        fs::write(&tmp_dig, digests_buf.as_bytes()).map_err(|e| WorldModelError::Io {
            context: format!("write cache digests.tsv for {key_hex}"),
            detail: e.to_string(),
        })?;
        fs::rename(&tmp_dig, dir.join("digests.tsv")).map_err(|e| WorldModelError::Io {
            context: format!("rename cache digests.tsv for {key_hex}"),
            detail: e.to_string(),
        })?;

        let seq = CACHE_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp_meta = dir.join(format!(".output.json.{pid}.{seq}.tmp"));
        fs::write(&tmp_meta, output_json.as_bytes()).map_err(|e| WorldModelError::Io {
            context: format!("write temp cache output.json for {key_hex}"),
            detail: e.to_string(),
        })?;
        fs::rename(&tmp_meta, dir.join("output.json")).map_err(|e| WorldModelError::Io {
            context: format!("rename cache output.json for {key_hex}"),
            detail: e.to_string(),
        })?;
        Ok(())
    }
}

fn read_bounded_regular_cache_file(path: &Path, cap: usize) -> Option<Vec<u8>> {
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() || meta.len() > cap as u64 {
        return None;
    }
    let file = fs::File::open(path).ok()?;
    let mut out = Vec::with_capacity(meta.len() as usize);
    file.take(cap as u64 + 1).read_to_end(&mut out).ok()?;
    if out.len() > cap {
        return None;
    }
    Some(out)
}

fn read_optional_digests(path: &Path) -> Option<BTreeMap<String, String>> {
    let bytes = read_bounded_regular_cache_file(path, crate::license::MAX_MANIFEST_BYTES)?;
    let text = String::from_utf8(bytes).ok()?;
    let mut map = BTreeMap::new();
    for line in text.lines() {
        if line.is_empty() {
            continue;
        }
        let (k, v) = line.split_once('\t')?;
        if k.is_empty()
            || v.len() != 64
            || !v.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        {
            return None;
        }
        map.insert(k.to_owned(), v.to_owned());
    }
    Some(map)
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
    fn latent_cache_rejects_colliding_sanitized_layer_names() {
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
        assert!(cache.put(&key, "{}", &bundle).is_err());
        assert!(
            cache
                .get(&key, &["a/b".to_owned(), "a_b".to_owned()])
                .is_err()
        );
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

        // Truncate digests.tsv so `pool.npy` digest is missing -> must miss cleanly!
        fs::write(dir.join(&key).join("digests.tsv"), b"").unwrap();
        assert!(cache.get(&key, &["pool".to_owned()]).unwrap().is_none());

        // 3. Case-colliding tap layers (`Block.0`, `block.0`) MUST be refused on put & get.
        assert!(
            cache
                .get(&key, &["Block.0".to_owned(), "block.0".to_owned()])
                .is_err()
        );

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

        // Overwrite mark sidecar with downgraded public mark -> MUST miss (Ok(None))!
        let downgraded = pub_mark.to_sidecar_json(&[]).unwrap();
        fs::write(
            dir.join(&key_priv).join(format!("{key_priv}.mark.json")),
            downgraded.as_bytes(),
        )
        .unwrap();
        assert!(
            cache
                .get_with_mark(&key_priv, &["pool".to_owned()])
                .unwrap()
                .is_none()
        );
    }
}
