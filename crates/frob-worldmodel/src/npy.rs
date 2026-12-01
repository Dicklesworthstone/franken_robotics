//! Pure safe-Rust NumPy `.npy` v1.0 codec and content-addressed `LatentCache` (`UWM-01`, `ADR-WM-03`, `BD-036`).
//!
//! Every `.npy` read routes byte strides explicitly through `frob_weights::stride::ByteStrides`
//! so signed byte-stride vs unsigned element-stride aliasing (`BD-036`, `CX-218`) is structurally
//! impossible. Determinism D0; zero `unsafe`.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use frob_core::id::Blake3;
use frob_weights::domain_hash;
use frob_weights::stride::{ByteStrides, NegativeStridePolicy};

use crate::WorldModelError;

static CACHE_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

const NPY_MAGIC: &[u8; 6] = b"\x93NUMPY";

/// Maximum `.npy` header size accepted by the bounded reader (`1 MiB`).
pub const MAX_NPY_HEADER_BYTES: usize = 1024 * 1024;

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

/// Decoded contiguous row-major numeric array from `.npy` v1.0.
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

    /// Decode `.npy` v1.0, v2.0, or v3.0 bytes, translating explicit byte strides through
    /// `frob_weights::stride::ByteStrides` (`BD-036`) to guarantee zero stride aliasing.
    pub fn decode_npy(bytes: &[u8]) -> Result<Self, WorldModelError> {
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
        if hdr_len > MAX_NPY_HEADER_BYTES {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!("npy header length {hdr_len} exceeds cap {MAX_NPY_HEADER_BYTES}"),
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

        let numel: usize = shape
            .iter()
            .try_fold(1usize, |acc, &d| acc.checked_mul(d))
            .ok_or_else(|| WorldModelError::ManifestCorrupt {
                detail: "npy shape product overflow".to_owned(),
            })?;
        let payload = &bytes[payload_start..];
        let expected_bytes = numel.checked_mul(dtype.elem_bytes()).ok_or_else(|| {
            WorldModelError::ManifestCorrupt {
                detail: "npy payload byte count overflow".to_owned(),
            }
        })?;
        if payload.len() != expected_bytes {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "npy payload length mismatch: expected {expected_bytes} bytes, got {}",
                    payload.len()
                ),
            });
        }

        let raw: Vec<f64> = match dtype {
            NpyDtype::F32 => payload
                .as_chunks::<4>()
                .0
                .iter()
                .map(|&c| f64::from(f32::from_le_bytes(c)))
                .collect(),
            NpyDtype::F64 => payload
                .as_chunks::<8>()
                .0
                .iter()
                .map(|&c| f64::from_le_bytes(c))
                .collect(),
        };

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
    let open = rest
        .find('(')
        .ok_or_else(|| WorldModelError::ManifestCorrupt {
            detail: "npy header missing `(` for shape".to_owned(),
        })?;
    let close = rest[open + 1..]
        .find(')')
        .ok_or_else(|| WorldModelError::ManifestCorrupt {
            detail: "npy header missing `)` for shape".to_owned(),
        })?;
    let inner = rest[open + 1..open + 1 + close].trim();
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

/// Content-addressed on-disk `.npy` latent activation cache (`UWM-01`, `ADR-WM-03`).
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

    fn sanitize_layer_filename(layer: &str) -> String {
        let mut out = String::with_capacity(layer.len());
        for ch in layer.chars() {
            if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' || ch == '.' {
                out.push(ch);
            } else {
                out.push('_');
            }
        }
        format!("{out}.npy")
    }

    /// Look up cached `.npy` layer taps + response metadata JSON for `key_hex`.
    pub fn get(
        &self,
        key_hex: &str,
        tap_layers: &[String],
    ) -> Result<Option<(String, LatentTapBundle)>, WorldModelError> {
        let dir = self.entry_dir(key_hex)?;
        let meta_path = dir.join("output.json");
        if !meta_path.is_file() {
            return Ok(None);
        }
        let meta_json = fs::read_to_string(&meta_path).map_err(|e| WorldModelError::Io {
            context: format!("read cache output.json for {key_hex}"),
            detail: e.to_string(),
        })?;
        let mut seen_fnames: BTreeMap<String, String> = BTreeMap::new();
        let mut layers = BTreeMap::new();
        for layer in tap_layers {
            let fname = Self::sanitize_layer_filename(layer);
            if let Some(prev) = seen_fnames.insert(fname.clone(), layer.clone())
                && prev != *layer
            {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: format!(
                        "tap layers `{prev}` and `{layer}` collide on cache file `{fname}`"
                    ),
                });
            }
            let p = dir.join(&fname);
            if !p.is_file() {
                return Ok(None);
            }
            let bytes = fs::read(&p).map_err(|e| WorldModelError::Io {
                context: format!("read cached npy layer `{layer}`"),
                detail: e.to_string(),
            })?;
            layers.insert(layer.clone(), NpyArray::decode_npy(&bytes)?);
        }
        Ok(Some((
            meta_json,
            LatentTapBundle {
                cache_key_hex: key_hex.to_owned(),
                layers,
            },
        )))
    }

    /// Persist canonical output metadata JSON and `.npy` layer taps atomically under `key_hex`.
    pub fn put(
        &self,
        key_hex: &str,
        output_json: &str,
        bundle: &LatentTapBundle,
    ) -> Result<(), WorldModelError> {
        let dir = self.entry_dir(key_hex)?;
        let mut seen_fnames: BTreeMap<String, &str> = BTreeMap::new();
        for layer in bundle.layers.keys() {
            let fname = Self::sanitize_layer_filename(layer);
            if let Some(prev) = seen_fnames.insert(fname.clone(), layer.as_str())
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
        for (layer, arr) in &bundle.layers {
            let bytes = arr.encode_npy()?;
            let fname = Self::sanitize_layer_filename(layer);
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
