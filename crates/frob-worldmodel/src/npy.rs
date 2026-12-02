//! Pure safe-Rust NumPy `.npy` v1.0 codec and content-addressed `LatentCache` (`UWM-01`, `ADR-WM-03`, `BD-036`).
//!
//! Every `.npy` read routes byte strides explicitly through `frob_weights::stride::ByteStrides`
//! so signed byte-stride vs unsigned element-stride aliasing (`BD-036`, `CX-218`) is structurally
//! impossible. Determinism D0; zero `unsafe`.

use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_core::id::Blake3;
use frob_core::json::{Limits, admit};
use frob_weights::domain_hash;
use frob_weights::stride::{ByteStrides, NegativeStridePolicy};

use crate::WorldModelError;

const NPY_MAGIC: &[u8; 6] = b"\x93NUMPY";

/// Maximum `.npy` header size accepted by the bounded reader (`64 KiB`, `UWM-01`).
pub const MAX_NPY_HEADER_BYTES: usize = 64 * 1024;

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

    /// Decode `.npy` v1.0 (or v2.0) bytes, translating explicit byte strides through
    /// `frob_weights::stride::ByteStrides` (`BD-036`) to guarantee zero stride aliasing.
    pub fn decode_npy(bytes: &[u8]) -> Result<Self, WorldModelError> {
        if bytes.len() < 10 || &bytes[..6] != NPY_MAGIC {
            return Err(WorldModelError::ManifestCorrupt {
                detail: "invalid .npy magic header".to_owned(),
            });
        }
        let major = bytes[6];
        let (hdr_len, hdr_start) = match major {
            1 => (u16::from_le_bytes([bytes[8], bytes[9]]) as usize, 10usize),
            2 => {
                if bytes.len() < 12 {
                    return Err(WorldModelError::ManifestCorrupt {
                        detail: "truncated .npy v2 header".to_owned(),
                    });
                }
                (
                    u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize,
                    12usize,
                )
            }
            other => {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: format!("unsupported .npy version {other}"),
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
    if after.starts_with("True") {
        Ok(true)
    } else if after.starts_with("False") {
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
    let mut dims = Vec::new();
    for part in inner.split(',') {
        let p = part.trim();
        if p.is_empty() {
            continue;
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
/// Each entry publishes an immutable, digest-checked generation through one atomic index
/// replacement. Readers therefore never combine the metadata and taps of concurrent writes.
#[derive(Debug, Clone)]
pub struct LatentCache {
    root: PathBuf,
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

    fn layer_filename(layer: &str) -> String {
        format!(
            "layer-{}.npy",
            domain_hash("frob.wm.cache.layer/2", layer.as_bytes()).to_hex()
        )
    }

    /// Look up cached `.npy` layer taps + response metadata JSON for `key_hex`.
    pub fn get(
        &self,
        key_hex: &str,
        tap_layers: &[String],
    ) -> Result<Option<(String, LatentTapBundle)>, WorldModelError> {
        let dir = self.entry_dir(key_hex)?;
        // Version-one entries had neither integrity records nor an atomic generation.
        // Treat them as misses rather than trusting or trying to repair their contents.
        if fs::symlink_metadata(dir.join("current")).is_err() {
            return Ok(None);
        }
        let result = self.read_generation(&dir, key_hex, tap_layers);
        if result.is_none() {
            eprintln!("frob-worldmodel: cache-corrupt key={key_hex}");
        }
        Ok(result)
    }

    fn read_generation(
        &self,
        dir: &Path,
        key_hex: &str,
        tap_layers: &[String],
    ) -> Option<(String, LatentTapBundle)> {
        if !is_cache_directory(dir) || tap_layers.len() > MAX_CACHE_LAYERS {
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
        Some((
            meta_json,
            LatentTapBundle {
                cache_key_hex: key_hex.to_owned(),
                layers,
            },
        ))
    }

    /// Persist canonical output metadata JSON and `.npy` layer taps atomically under `key_hex`.
    pub fn put(
        &self,
        key_hex: &str,
        output_json: &str,
        bundle: &LatentTapBundle,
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
                || manifest.files.len() > MAX_CACHE_LAYERS + 1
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
        cache.put(&key, r#"{"version":1}"#, &bundle).unwrap();
        let old = generation_dir(&cache, &key);
        fs::write(old.join("output.json"), br#"{"version":2}"#).unwrap();
        assert!(cache.get(&key, &taps).unwrap().is_none());

        cache.put(&key, r#"{"version":1}"#, &bundle).unwrap();
        assert!(old.is_dir(), "repair preserves existing generations");
        assert!(cache.get(&key, &taps).unwrap().is_some());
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
}
