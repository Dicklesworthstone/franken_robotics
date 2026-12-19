//! Pure safe-Rust canonical SafeTensors reader and writer (`ADR-WSP-01`, `UWSP-01`).
//!
//! Interoperable byte-for-byte with Hugging Face `safetensors` and `FrankenTorch`'s
//! `ft-serialize` crate, using `frob_core::json` for strict canonical JSON admission
//! and `frob_core::id::hash_blob` for BLAKE3 content addressing (`WeightId` / `PatchId`).

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use frob_core::canon::CanonWriter;
use frob_core::id::{Blake3, BlobHasher, hash_blob};
use frob_core::json::{Limits, admit};

use crate::ulp::{
    bf16_bits_to_f64, f16_bits_to_f64, f64_to_bf16_bits, f64_to_f16_bits, quantize_f64,
};
use crate::{CheckpointDiff, TensorDtype, WeightId, WeightsError};

/// Streaming inspection metadata for one tensor inside a SafeTensors file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TensorHeaderEntry {
    pub dtype: TensorDtype,
    pub shape: Vec<usize>,
    pub element_count: usize,
    pub byte_len: usize,
    pub data_offsets: (u64, u64),
}

/// Constant-RAM streaming inspection report for a SafeTensors checkpoint (`weights.inspect`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SafeTensorsInspectReport {
    pub weight_id: WeightId,
    pub metadata: BTreeMap<String, String>,
    pub tensors: BTreeMap<String, TensorHeaderEntry>,
    pub total_params: u64,
    pub file_bytes: u64,
}

/// Maximum SafeTensors JSON header size admitted before parsing (`16 MiB`, bounded hostile-input guard).
pub const MAX_SAFETENSORS_HEADER_BYTES: usize = 16 * 1024 * 1024;

/// One decoded tensor in a SafeTensors container.
#[derive(Debug, Clone, PartialEq)]
pub struct TensorData {
    pub dtype: TensorDtype,
    pub shape: Vec<usize>,
    /// Canonical little-endian raw tensor payload bytes.
    pub bytes: Vec<u8>,
}

impl TensorData {
    /// Checked number of scalar elements implied by `shape` (never overflows).
    pub fn checked_numel_for_shape(shape: &[usize]) -> Result<usize, WeightsError> {
        shape
            .iter()
            .try_fold(1usize, |acc, &d| acc.checked_mul(d))
            .ok_or_else(|| WeightsError::DigestMismatch {
                context: "tensor shape element count overflow".to_owned(),
                expected: "valid usize".to_owned(),
                observed: "overflow".to_owned(),
            })
    }

    /// Checked payload byte length `numel(shape) * dtype.byte_width()` (never overflows).
    pub fn checked_byte_len_for(
        shape: &[usize],
        dtype: TensorDtype,
    ) -> Result<usize, WeightsError> {
        Self::checked_numel_for_shape(shape)?
            .checked_mul(dtype.byte_width())
            .ok_or_else(|| WeightsError::DigestMismatch {
                context: "tensor byte length overflow".to_owned(),
                expected: "valid usize".to_owned(),
                observed: "overflow".to_owned(),
            })
    }

    /// Number of scalar elements implied by `shape`.
    #[must_use]
    pub fn numel(&self) -> usize {
        self.shape
            .iter()
            .try_fold(1usize, |acc, &d| acc.checked_mul(d))
            .unwrap_or(usize::MAX)
    }

    /// Construct a tensor from `f64` values encoded into `dtype` little-endian bytes.
    pub fn from_f64(
        shape: Vec<usize>,
        values: &[f64],
        dtype: TensorDtype,
    ) -> Result<Self, WeightsError> {
        let expected = Self::checked_numel_for_shape(&shape)?;
        if values.len() != expected {
            return Err(WeightsError::ShapeMismatch {
                context: "TensorData::from_f64".to_owned(),
                expected: vec![expected],
                observed: vec![values.len()],
            });
        }
        let byte_len = Self::checked_byte_len_for(&shape, dtype)?;
        let mut bytes = Vec::with_capacity(byte_len);
        for &v in values {
            if !v.is_finite() || !quantize_f64(v, dtype).is_finite() {
                return Err(WeightsError::NonFinite {
                    context: "TensorData::from_f64".to_owned(),
                });
            }
            match dtype {
                TensorDtype::F64 => bytes.extend_from_slice(&v.to_le_bytes()),
                TensorDtype::F32 => bytes.extend_from_slice(&(v as f32).to_le_bytes()),
                TensorDtype::Bf16 => bytes.extend_from_slice(&f64_to_bf16_bits(v).to_le_bytes()),
                TensorDtype::F16 => bytes.extend_from_slice(&f64_to_f16_bits(v).to_le_bytes()),
            }
        }
        Ok(Self {
            dtype,
            shape,
            bytes,
        })
    }

    /// Decode raw little-endian bytes into `f64` values.
    pub fn to_f64_vec(&self) -> Result<Vec<f64>, WeightsError> {
        let w = self.dtype.byte_width();
        let numel = Self::checked_numel_for_shape(&self.shape)?;
        let expected_bytes = Self::checked_byte_len_for(&self.shape, self.dtype)?;
        if self.bytes.len() != expected_bytes {
            return Err(WeightsError::DigestMismatch {
                context: "TensorData::to_f64_vec byte length".to_owned(),
                expected: expected_bytes.to_string(),
                observed: self.bytes.len().to_string(),
            });
        }
        let mut out = Vec::with_capacity(numel);
        for chunk in self.bytes.chunks_exact(w) {
            let v = match self.dtype {
                TensorDtype::F64 => f64::from_le_bytes([
                    chunk[0], chunk[1], chunk[2], chunk[3], chunk[4], chunk[5], chunk[6], chunk[7],
                ]),
                TensorDtype::F32 => {
                    f64::from(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
                }
                TensorDtype::Bf16 => bf16_bits_to_f64(u16::from_le_bytes([chunk[0], chunk[1]])),
                TensorDtype::F16 => f16_bits_to_f64(u16::from_le_bytes([chunk[0], chunk[1]])),
            };
            out.push(v);
        }
        Ok(out)
    }
}

/// Complete SafeTensors archive in memory with sorted tensor map and metadata map.
#[derive(Debug, Clone, PartialEq)]
pub struct SafeTensorsArchive {
    pub metadata: BTreeMap<String, String>,
    pub tensors: BTreeMap<String, TensorData>,
}

/// Canonical constant-`false` authorization JSON value embedded under `frob.authorization/1`.
pub const CANONICAL_NO_AUTH_JSON: &str = r#"{"execution_authorized":false,"hardware_safety_signoff":false,"sim_to_real_certified":false}"#;

fn policy_error(context: &str) -> WeightsError {
    WeightsError::DigestMismatch {
        context: context.into(),
        expected: "canonical policy, both digests and constant-false authorization".into(),
        observed: "inconsistent policy metadata".into(),
    }
}

/// Use the same sorted tensor layout digest for in-memory and streaming
/// readers. Policy digests are raw hex, while a generic WeightId has a
/// typed prefix. No allocation proportional to the payload is needed.
pub(crate) fn policy_weight_digest(id: &WeightId) -> Result<Blake3, WeightsError> {
    id.as_str()
        .strip_prefix("w:")
        .and_then(|hex| Blake3::from_hex(hex).ok())
        .ok_or_else(|| policy_error("invalid policy weight ID"))
}

fn policy_digests(
    metadata: &BTreeMap<String, String>,
    id: &WeightId,
) -> Result<String, WeightsError> {
    if metadata.keys().any(|k| {
        !matches!(
            k.as_str(),
            "frob.policy/1" | "frob.digests/1" | "frob.authorization/1"
        )
    }) || metadata.get("frob.authorization/1").map(String::as_str)
        != Some(CANONICAL_NO_AUTH_JSON)
    {
        return Err(policy_error("policy metadata keys or authorization"));
    }
    let manifest = metadata
        .get("frob.policy/1")
        .ok_or_else(|| policy_error("missing policy manifest"))?;
    let parsed = admit(manifest.as_bytes(), &Limits::default())
        .map_err(|_| policy_error("malformed policy manifest"))?;
    let raw = parsed
        .value()
        .get("authorization")
        .ok_or_else(|| policy_error("missing policy authorization"))?;
    if parsed.value().get("schema").and_then(|v| v.as_str()) != Some("frob.policy/1")
        || manifest.get(raw.span.start..raw.span.end) != Some(CANONICAL_NO_AUTH_JSON)
    {
        return Err(policy_error("policy schema or authorization"));
    }
    parsed
        .into_canonical()
        .map_err(|_| policy_error("noncanonical policy manifest"))?;
    Ok(format!(
        r#"{{"manifest":"{}","weights":"{}"}}"#,
        hash_blob(manifest.as_bytes()),
        policy_weight_digest(id)?
    ))
}

fn verify_policy(metadata: &BTreeMap<String, String>, id: &WeightId) -> Result<(), WeightsError> {
    let expected = policy_digests(metadata, id)?;
    if metadata.get("frob.digests/1") != Some(&expected) {
        return Err(policy_error("policy manifest or tensor digest"));
    }
    Ok(())
}

impl SafeTensorsArchive {
    /// Compute canonical BLAKE3 `WeightId` strictly over sorted tensor names, dtypes,
    /// shapes, and little-endian tensor payload bytes (order-independent, D0) via streaming
    /// `BlobHasher` (zero redundant full-checkpoint allocation).
    #[must_use]
    pub fn compute_weight_id(&self) -> WeightId {
        let mut hasher = BlobHasher::new();
        // Domain-separated outer envelope matching historical `domain_hash_hex("frob.weight/1", &preimage)`.
        hasher.update(b"frob.weight/1\0");
        hasher.update(b"frob.weight/1\0");
        for (name, tensor) in &self.tensors {
            hasher.update(&(name.len() as u64).to_le_bytes());
            hasher.update(name.as_bytes());
            hasher.update(tensor.dtype.safetensors_tag().as_bytes());
            hasher.update(&[0u8]);
            hasher.update(&(tensor.shape.len() as u64).to_le_bytes());
            for &dim in &tensor.shape {
                hasher.update(&(dim as u64).to_le_bytes());
            }
            hasher.update(&(tensor.bytes.len() as u64).to_le_bytes());
            hasher.update(&tensor.bytes);
        }
        let digest_hex = hasher.finalize().to_hex();
        WeightId::from_hex_str(&digest_hex).expect("BlobHasher produces 64 lowercase hex")
    }

    /// Total scalar parameter count across all tensors.
    #[must_use]
    pub fn total_params(&self) -> u64 {
        self.tensors.values().map(|t| t.numel() as u64).sum()
    }

    /// Stamp canonical `frob.digests/1` and `frob.authorization/1` metadata keys
    /// (100% compatible with `N23a-13` / `N23a-15`), then encode canonical SafeTensors bytes.
    pub fn encode_canonical(&self) -> Result<Vec<u8>, WeightsError> {
        let weight_id = self.compute_weight_id();
        let mut meta = self.metadata.clone();
        meta.insert(
            "frob.authorization/1".to_owned(),
            CANONICAL_NO_AUTH_JSON.to_owned(),
        );
        let digests = if meta.contains_key("frob.policy/1") {
            if self
                .metadata
                .get("frob.authorization/1")
                .is_some_and(|s| s != CANONICAL_NO_AUTH_JSON)
            {
                return Err(policy_error("policy cannot authorize execution"));
            }
            policy_digests(&meta, &weight_id)?
        } else {
            format!(r#"{{"weights_digest":"{}"}}"#, weight_id.as_str())
        };
        meta.insert("frob.digests/1".to_owned(), digests);

        let mut data_buf = Vec::new();
        let mut entries: Vec<(&str, &TensorData, usize, usize)> =
            Vec::with_capacity(self.tensors.len());
        for (name, tensor) in &self.tensors {
            if name == "__metadata__" {
                return Err(WeightsError::DigestMismatch {
                    context: "encode_canonical reserved tensor name `__metadata__`".to_owned(),
                    expected: "tensor name != `__metadata__`".to_owned(),
                    observed: "__metadata__".to_owned(),
                });
            }
            let expected_len = TensorData::checked_byte_len_for(&tensor.shape, tensor.dtype)?;
            if tensor.bytes.len() != expected_len {
                return Err(WeightsError::DigestMismatch {
                    context: format!("encode_canonical tensor `{name}` byte length"),
                    expected: expected_len.to_string(),
                    observed: tensor.bytes.len().to_string(),
                });
            }
            let start = data_buf.len();
            data_buf.extend_from_slice(&tensor.bytes);
            let end = data_buf.len();
            entries.push((name.as_str(), tensor, start, end));
        }

        let mut writer = CanonWriter::new();
        let emit_tensor = |o: &mut frob_core::canon::Object<'_>,
                           name: &str,
                           tensor: &TensorData,
                           start: usize,
                           end: usize|
         -> Result<(), frob_core::canon::CanonError> {
            o.member(name, |tv| {
                tv.object(|to| {
                    to.array("data_offsets", |a| {
                        let start_i = i64::try_from(start).unwrap_or(i64::MAX);
                        let end_i = i64::try_from(end).unwrap_or(i64::MAX);
                        a.push_int53(start_i)?;
                        a.push_int53(end_i)?;
                        Ok(())
                    })?;
                    to.str("dtype", tensor.dtype.safetensors_tag())?;
                    to.array("shape", |a| {
                        for &d in &tensor.shape {
                            let d_i = i64::try_from(d).unwrap_or(i64::MAX);
                            a.push_int53(d_i)?;
                        }
                        Ok(())
                    })?;
                    Ok(())
                })
            })
        };
        writer
            .value()
            .and_then(|v| {
                v.object(|o| {
                    // CanonWriter requires strictly ascending UTF-8 key order: emit any tensor
                    // names sorting before "__metadata__" (e.g. digits or uppercase ASCII) first.
                    for &(name, tensor, start, end) in
                        entries.iter().filter(|(n, _, _, _)| *n < "__metadata__")
                    {
                        emit_tensor(o, name, tensor, start, end)?;
                    }
                    o.member("__metadata__", |mv| {
                        mv.object(|mo| {
                            for (k, val) in &meta {
                                mo.str(k, val)?;
                            }
                            Ok(())
                        })
                    })?;
                    for &(name, tensor, start, end) in
                        entries.iter().filter(|(n, _, _, _)| *n > "__metadata__")
                    {
                        emit_tensor(o, name, tensor, start, end)?;
                    }
                    Ok(())
                })
            })
            .map_err(|e| WeightsError::DigestMismatch {
                context: format!("canonical header serialize: {e}"),
                expected: "valid canonical json".to_owned(),
                observed: "serialize error".to_owned(),
            })?;
        let header_canon = writer.finish().map_err(|e| WeightsError::DigestMismatch {
            context: format!("canonical header finish: {e}"),
            expected: "valid canonical json".to_owned(),
            observed: "serialize error".to_owned(),
        })?;
        let header_bytes = header_canon.as_bytes();
        let mut out = Vec::with_capacity(8 + header_bytes.len() + data_buf.len());
        out.extend_from_slice(&(header_bytes.len() as u64).to_le_bytes());
        out.extend_from_slice(header_bytes);
        out.extend_from_slice(&data_buf);
        Ok(out)
    }

    /// Decode SafeTensors bytes and strictly verify `frob.digests/1` (if present) and
    /// `frob.authorization/1` (all three flags MUST be `false`), raising `FROB-REF-503` on mismatch.
    pub fn decode_and_verify(bytes: &[u8]) -> Result<Self, WeightsError> {
        if bytes.len() < 8 {
            return Err(WeightsError::DigestMismatch {
                context: "safetensors truncated header length".to_owned(),
                expected: ">= 8 bytes".to_owned(),
                observed: bytes.len().to_string(),
            });
        }
        let header_len = usize::try_from(u64::from_le_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ]))
        .map_err(|_| WeightsError::DigestMismatch {
            context: "safetensors header_len overflow".to_owned(),
            expected: "valid usize".to_owned(),
            observed: "overflow".to_owned(),
        })?;
        if header_len > MAX_SAFETENSORS_HEADER_BYTES {
            return Err(WeightsError::DigestMismatch {
                context: "safetensors header exceeds maximum cap".to_owned(),
                expected: format!("<= {MAX_SAFETENSORS_HEADER_BYTES}"),
                observed: header_len.to_string(),
            });
        }
        let header_end =
            8usize
                .checked_add(header_len)
                .ok_or_else(|| WeightsError::DigestMismatch {
                    context: "safetensors header end overflow".to_owned(),
                    expected: "within file".to_owned(),
                    observed: "overflow".to_owned(),
                })?;
        if header_end > bytes.len() {
            return Err(WeightsError::DigestMismatch {
                context: "safetensors header exceeds buffer".to_owned(),
                expected: format!("<= {}", bytes.len()),
                observed: header_end.to_string(),
            });
        }

        let limits = Limits {
            max_bytes: MAX_SAFETENSORS_HEADER_BYTES,
            ..Limits::default()
        };
        let admitted =
            admit(&bytes[8..header_end], &limits).map_err(|e| WeightsError::DigestMismatch {
                context: format!("safetensors header JSON invalid: {e}"),
                expected: "admitted JSON".to_owned(),
                observed: "malformed".to_owned(),
            })?;
        let root_members =
            admitted
                .value()
                .as_object()
                .ok_or_else(|| WeightsError::DigestMismatch {
                    context: "safetensors header root".to_owned(),
                    expected: "JSON object".to_owned(),
                    observed: "non-object".to_owned(),
                })?;

        let payload = &bytes[header_end..];
        let mut metadata = BTreeMap::new();
        let mut parsed_entries: Vec<(String, TensorDtype, Vec<usize>, usize, usize)> = Vec::new();
        let mut spans: Vec<(u64, u64, String)> = Vec::new();

        for member in root_members {
            let key = &member.name;
            let val = &member.value;
            if key == "__metadata__" {
                let meta_members = val
                    .as_object()
                    .ok_or_else(|| WeightsError::DigestMismatch {
                        context: "__metadata__".to_owned(),
                        expected: "object".to_owned(),
                        observed: "non-object".to_owned(),
                    })?;
                for mm in meta_members {
                    let s = mm
                        .value
                        .as_str()
                        .ok_or_else(|| WeightsError::DigestMismatch {
                            context: format!("__metadata__.{}", mm.name),
                            expected: "string".to_owned(),
                            observed: "non-string".to_owned(),
                        })?;
                    metadata.insert(mm.name.clone(), s.to_owned());
                }
                continue;
            }
            if val.as_object().is_none() {
                return Err(WeightsError::DigestMismatch {
                    context: format!("tensor entry `{key}`"),
                    expected: "object".to_owned(),
                    observed: "non-object".to_owned(),
                });
            }
            let dtype_str = val.get("dtype").and_then(|v| v.as_str()).ok_or_else(|| {
                WeightsError::DigestMismatch {
                    context: format!("tensor `{key}` dtype"),
                    expected: "F64|F32|BF16|F16".to_owned(),
                    observed: "missing".to_owned(),
                }
            })?;
            let dtype = TensorDtype::from_safetensors_tag(dtype_str)?;
            let shape_arr = val.get("shape").and_then(|v| v.as_array()).ok_or_else(|| {
                WeightsError::DigestMismatch {
                    context: format!("tensor `{key}` shape"),
                    expected: "array".to_owned(),
                    observed: "missing".to_owned(),
                }
            })?;
            let mut shape = Vec::with_capacity(shape_arr.len());
            for dim_v in shape_arr {
                let d = dim_v.as_int53().map_err(|_| WeightsError::DigestMismatch {
                    context: format!("tensor `{key}` shape dim"),
                    expected: "non-negative int".to_owned(),
                    observed: "invalid".to_owned(),
                })?;
                let du = usize::try_from(d).map_err(|_| WeightsError::DigestMismatch {
                    context: format!("tensor `{key}` negative dim"),
                    expected: ">= 0".to_owned(),
                    observed: d.to_string(),
                })?;
                shape.push(du);
            }
            let offsets = val
                .get("data_offsets")
                .and_then(|v| v.as_array())
                .ok_or_else(|| WeightsError::DigestMismatch {
                    context: format!("tensor `{key}` data_offsets"),
                    expected: "[start, end]".to_owned(),
                    observed: "missing".to_owned(),
                })?;
            if offsets.len() != 2 {
                return Err(WeightsError::DigestMismatch {
                    context: format!("tensor `{key}` data_offsets len"),
                    expected: "2".to_owned(),
                    observed: offsets.len().to_string(),
                });
            }
            let start = usize::try_from(offsets[0].as_int53().unwrap_or(-1)).map_err(|_| {
                WeightsError::DigestMismatch {
                    context: format!("tensor `{key}` start offset"),
                    expected: "non-negative int".to_owned(),
                    observed: "invalid".to_owned(),
                }
            })?;
            let end = usize::try_from(offsets[1].as_int53().unwrap_or(-1)).map_err(|_| {
                WeightsError::DigestMismatch {
                    context: format!("tensor `{key}` end offset"),
                    expected: "non-negative int".to_owned(),
                    observed: "invalid".to_owned(),
                }
            })?;
            if start > end || end > payload.len() {
                return Err(WeightsError::DigestMismatch {
                    context: format!("tensor `{key}` data_offsets out of range"),
                    expected: format!("0..={}", payload.len()),
                    observed: format!("{start}..{end}"),
                });
            }
            let expected_len = TensorData::checked_byte_len_for(&shape, dtype)?;
            let span_len = end - start;
            if span_len != expected_len {
                return Err(WeightsError::DigestMismatch {
                    context: format!("tensor `{key}` byte size"),
                    expected: expected_len.to_string(),
                    observed: span_len.to_string(),
                });
            }
            spans.push((start as u64, end as u64, key.clone()));
            parsed_entries.push((key.clone(), dtype, shape, start, end));
        }

        // Enforce exact contiguous tiling of [0..payload.len()] BEFORE copying any tensor slices
        // (prevents overlap-bomb memory amplification DoS where N tensors alias the same payload).
        verify_contiguous_tiling(&mut spans, payload.len() as u64)?;

        let mut tensors = BTreeMap::new();
        for (key, dtype, shape, start, end) in parsed_entries {
            let raw_slice = &payload[start..end];
            verify_chunk_finite(&key, dtype, raw_slice)?;
            tensors.insert(
                key,
                TensorData {
                    dtype,
                    shape,
                    bytes: raw_slice.to_vec(),
                },
            );
        }

        let archive = Self { metadata, tensors };

        // Enforce constant-false authorization flags whenever `frob.authorization/1` is present.
        if let Some(auth_raw) = archive.metadata.get("frob.authorization/1") {
            let auth_adm = admit(auth_raw.as_bytes(), &Limits::default()).map_err(|e| {
                WeightsError::DigestMismatch {
                    context: format!("frob.authorization/1 JSON invalid: {e}"),
                    expected: CANONICAL_NO_AUTH_JSON.to_owned(),
                    observed: auth_raw.clone(),
                }
            })?;
            for flag in [
                "execution_authorized",
                "hardware_safety_signoff",
                "sim_to_real_certified",
            ] {
                if auth_adm.value().get(flag).and_then(|v| v.as_bool()) != Some(false) {
                    return Err(WeightsError::DigestMismatch {
                        context: format!(
                            "frob.authorization/1 flag `{flag}` must be constant false"
                        ),
                        expected: "false".to_owned(),
                        observed: auth_raw.clone(),
                    });
                }
            }
        }

        // Verify embedded `frob.digests/1` weights_digest matches recomputed WeightId (FROB-REF-503).
        if archive.metadata.contains_key("frob.policy/1") {
            verify_policy(&archive.metadata, &archive.compute_weight_id())?;
        } else if let Some(dig_raw) = archive.metadata.get("frob.digests/1") {
            let dig_adm = admit(dig_raw.as_bytes(), &Limits::default()).map_err(|e| {
                WeightsError::DigestMismatch {
                    context: format!("frob.digests/1 JSON invalid: {e}"),
                    expected: "valid digest object".to_owned(),
                    observed: format!("{e}"),
                }
            })?;
            let claimed = dig_adm
                .value()
                .get("weights_digest")
                .and_then(|v| v.as_str())
                .ok_or_else(|| WeightsError::DigestMismatch {
                    context: "frob.digests/1 missing weights_digest string".to_owned(),
                    expected: "w:<64-hex>".to_owned(),
                    observed: dig_raw.clone(),
                })?;
            let actual = archive.compute_weight_id();
            if claimed != actual.as_str() {
                return Err(WeightsError::DigestMismatch {
                    context: "frob.digests/1 weights_digest mismatch".to_owned(),
                    expected: claimed.to_owned(),
                    observed: actual.as_str().to_owned(),
                });
            }
        }

        Ok(archive)
    }

    /// Inspect and verify a SafeTensors checkpoint file using constant RAM (64 KiB stream buffer),
    /// computing the exact same `WeightId` as [`Self::compute_weight_id`] while validating header
    /// bounds, non-overlapping spans, scalar finiteness, `frob.authorization/1`, and `frob.digests/1`.
    ///
    /// Designed for multi-gigabyte checkpoints (e.g. 1.04B / 4.16 GiB BADAS 3.0 `model.safetensors`)
    /// under the E0 memory envelope without loading tensor payloads into RAM.
    pub fn inspect_file(path: impl AsRef<Path>) -> Result<SafeTensorsInspectReport, WeightsError> {
        Self::inspect_file_with_handle(path.as_ref()).map(|(rep, _, _)| rep)
    }

    fn inspect_file_with_handle(
        path_ref: &Path,
    ) -> Result<(SafeTensorsInspectReport, File, u64), WeightsError> {
        let mut file = File::open(path_ref).map_err(|e| WeightsError::DigestMismatch {
            context: format!("cannot open `{}`: {e}", path_ref.display()),
            expected: "readable SafeTensors file".to_owned(),
            observed: "io error".to_owned(),
        })?;
        let file_bytes = file
            .metadata()
            .map_err(|e| WeightsError::DigestMismatch {
                context: format!("cannot stat `{}`: {e}", path_ref.display()),
                expected: "file metadata".to_owned(),
                observed: "io error".to_owned(),
            })?
            .len();
        if file_bytes < 8 {
            return Err(WeightsError::DigestMismatch {
                context: "safetensors truncated header length".to_owned(),
                expected: ">= 8 bytes".to_owned(),
                observed: file_bytes.to_string(),
            });
        }
        let mut len_buf = [0u8; 8];
        file.read_exact(&mut len_buf)
            .map_err(|e| WeightsError::DigestMismatch {
                context: format!("safetensors header length read failed: {e}"),
                expected: "8 bytes".to_owned(),
                observed: "truncated".to_owned(),
            })?;
        let header_len_u64 = u64::from_le_bytes(len_buf);
        if header_len_u64 > MAX_SAFETENSORS_HEADER_BYTES as u64 {
            return Err(WeightsError::DigestMismatch {
                context: "safetensors header exceeds maximum cap".to_owned(),
                expected: format!("<= {MAX_SAFETENSORS_HEADER_BYTES}"),
                observed: header_len_u64.to_string(),
            });
        }
        let header_len =
            usize::try_from(header_len_u64).map_err(|_| WeightsError::DigestMismatch {
                context: "safetensors header_len overflow".to_owned(),
                expected: "valid usize".to_owned(),
                observed: header_len_u64.to_string(),
            })?;
        let header_end =
            8u64.checked_add(header_len_u64)
                .ok_or_else(|| WeightsError::DigestMismatch {
                    context: "safetensors header end overflow".to_owned(),
                    expected: "within file".to_owned(),
                    observed: "overflow".to_owned(),
                })?;
        if header_end > file_bytes {
            return Err(WeightsError::DigestMismatch {
                context: "safetensors header exceeds file size".to_owned(),
                expected: format!("<= {file_bytes}"),
                observed: header_end.to_string(),
            });
        }

        let mut header_bytes = vec![0u8; header_len];
        file.read_exact(&mut header_bytes)
            .map_err(|e| WeightsError::DigestMismatch {
                context: format!("safetensors header read failed: {e}"),
                expected: format!("{header_len} bytes"),
                observed: "truncated".to_owned(),
            })?;
        let limits = Limits {
            max_bytes: MAX_SAFETENSORS_HEADER_BYTES,
            ..Limits::default()
        };
        let admitted = admit(&header_bytes, &limits).map_err(|e| WeightsError::DigestMismatch {
            context: format!("safetensors header JSON invalid: {e}"),
            expected: "admitted JSON".to_owned(),
            observed: "malformed".to_owned(),
        })?;
        let root_members =
            admitted
                .value()
                .as_object()
                .ok_or_else(|| WeightsError::DigestMismatch {
                    context: "safetensors header root".to_owned(),
                    expected: "JSON object".to_owned(),
                    observed: "non-object".to_owned(),
                })?;

        let payload_len = file_bytes - header_end;
        let mut metadata = BTreeMap::new();
        let mut tensors = BTreeMap::new();
        let mut spans: Vec<(u64, u64, String)> = Vec::new();
        let mut total_params = 0u64;

        for member in root_members {
            let key = &member.name;
            let val = &member.value;
            if key == "__metadata__" {
                let meta_members = val
                    .as_object()
                    .ok_or_else(|| WeightsError::DigestMismatch {
                        context: "__metadata__".to_owned(),
                        expected: "object".to_owned(),
                        observed: "non-object".to_owned(),
                    })?;
                for mm in meta_members {
                    let s = mm
                        .value
                        .as_str()
                        .ok_or_else(|| WeightsError::DigestMismatch {
                            context: format!("__metadata__.{}", mm.name),
                            expected: "string".to_owned(),
                            observed: "non-string".to_owned(),
                        })?;
                    metadata.insert(mm.name.clone(), s.to_owned());
                }
                continue;
            }
            if val.as_object().is_none() {
                return Err(WeightsError::DigestMismatch {
                    context: format!("tensor entry `{key}`"),
                    expected: "object".to_owned(),
                    observed: "non-object".to_owned(),
                });
            }
            let dtype_str = val.get("dtype").and_then(|v| v.as_str()).ok_or_else(|| {
                WeightsError::DigestMismatch {
                    context: format!("tensor `{key}` dtype"),
                    expected: "F64|F32|BF16|F16".to_owned(),
                    observed: "missing".to_owned(),
                }
            })?;
            let dtype = TensorDtype::from_safetensors_tag(dtype_str)?;
            let shape_arr = val.get("shape").and_then(|v| v.as_array()).ok_or_else(|| {
                WeightsError::DigestMismatch {
                    context: format!("tensor `{key}` shape"),
                    expected: "array".to_owned(),
                    observed: "missing".to_owned(),
                }
            })?;
            let mut shape = Vec::with_capacity(shape_arr.len());
            for dim_v in shape_arr {
                let d = dim_v.as_int53().map_err(|_| WeightsError::DigestMismatch {
                    context: format!("tensor `{key}` shape dim"),
                    expected: "non-negative int".to_owned(),
                    observed: "invalid".to_owned(),
                })?;
                let du = usize::try_from(d).map_err(|_| WeightsError::DigestMismatch {
                    context: format!("tensor `{key}` negative dim"),
                    expected: ">= 0".to_owned(),
                    observed: d.to_string(),
                })?;
                shape.push(du);
            }
            let offsets = val
                .get("data_offsets")
                .and_then(|v| v.as_array())
                .ok_or_else(|| WeightsError::DigestMismatch {
                    context: format!("tensor `{key}` data_offsets"),
                    expected: "[start, end]".to_owned(),
                    observed: "missing".to_owned(),
                })?;
            if offsets.len() != 2 {
                return Err(WeightsError::DigestMismatch {
                    context: format!("tensor `{key}` data_offsets len"),
                    expected: "2".to_owned(),
                    observed: offsets.len().to_string(),
                });
            }
            let start = u64::try_from(offsets[0].as_int53().unwrap_or(-1)).map_err(|_| {
                WeightsError::DigestMismatch {
                    context: format!("tensor `{key}` start offset"),
                    expected: "non-negative int".to_owned(),
                    observed: "invalid".to_owned(),
                }
            })?;
            let end = u64::try_from(offsets[1].as_int53().unwrap_or(-1)).map_err(|_| {
                WeightsError::DigestMismatch {
                    context: format!("tensor `{key}` end offset"),
                    expected: "non-negative int".to_owned(),
                    observed: "invalid".to_owned(),
                }
            })?;
            if start > end || end > payload_len {
                return Err(WeightsError::DigestMismatch {
                    context: format!("tensor `{key}` data_offsets out of range"),
                    expected: format!("0..={payload_len}"),
                    observed: format!("{start}..{end}"),
                });
            }
            let element_count = TensorData::checked_numel_for_shape(&shape)?;
            let byte_len = TensorData::checked_byte_len_for(&shape, dtype)?;
            let span_len = end - start;
            if span_len != byte_len as u64 {
                return Err(WeightsError::DigestMismatch {
                    context: format!("tensor `{key}` byte size"),
                    expected: byte_len.to_string(),
                    observed: span_len.to_string(),
                });
            }
            total_params = total_params
                .checked_add(element_count as u64)
                .ok_or_else(|| WeightsError::DigestMismatch {
                    context: "total_params overflow".to_owned(),
                    expected: "u64".to_owned(),
                    observed: "overflow".to_owned(),
                })?;
            spans.push((start, end, key.clone()));
            tensors.insert(
                key.clone(),
                TensorHeaderEntry {
                    dtype,
                    shape,
                    element_count,
                    byte_len,
                    data_offsets: (start, end),
                },
            );
        }

        // Enforce exact contiguous tiling of [0..payload_len] (no overlaps, no gaps, no trailing bytes).
        verify_contiguous_tiling(&mut spans, payload_len)?;

        // Enforce constant-false authorization flags whenever `frob.authorization/1` is present.
        if let Some(auth_raw) = metadata.get("frob.authorization/1") {
            let auth_adm = admit(auth_raw.as_bytes(), &Limits::default()).map_err(|e| {
                WeightsError::DigestMismatch {
                    context: format!("frob.authorization/1 JSON invalid: {e}"),
                    expected: CANONICAL_NO_AUTH_JSON.to_owned(),
                    observed: auth_raw.clone(),
                }
            })?;
            for flag in [
                "execution_authorized",
                "hardware_safety_signoff",
                "sim_to_real_certified",
            ] {
                if auth_adm.value().get(flag).and_then(|v| v.as_bool()) != Some(false) {
                    return Err(WeightsError::DigestMismatch {
                        context: format!(
                            "frob.authorization/1 flag `{flag}` must be constant false"
                        ),
                        expected: "false".to_owned(),
                        observed: auth_raw.clone(),
                    });
                }
            }
        }

        // Stream-hash tensors in canonical BTreeMap name order + scan scalar finiteness in 64 KiB chunks.
        let mut hasher = BlobHasher::new();
        hasher.update(b"frob.weight/1\0");
        hasher.update(b"frob.weight/1\0");
        let mut buf = [0u8; 64 * 1024];
        for (name, entry) in &tensors {
            hasher.update(&(name.len() as u64).to_le_bytes());
            hasher.update(name.as_bytes());
            hasher.update(entry.dtype.safetensors_tag().as_bytes());
            hasher.update(&[0u8]);
            hasher.update(&(entry.shape.len() as u64).to_le_bytes());
            for &dim in &entry.shape {
                hasher.update(&(dim as u64).to_le_bytes());
            }
            hasher.update(&(entry.byte_len as u64).to_le_bytes());

            let abs_start = header_end
                .checked_add(entry.data_offsets.0)
                .ok_or_else(|| WeightsError::DigestMismatch {
                    context: format!("tensor `{name}` file offset overflow"),
                    expected: "within file".to_owned(),
                    observed: "overflow".to_owned(),
                })?;
            file.seek(SeekFrom::Start(abs_start))
                .map_err(|e| WeightsError::DigestMismatch {
                    context: format!("tensor `{name}` seek failed: {e}"),
                    expected: format!("seek to {abs_start}"),
                    observed: "io error".to_owned(),
                })?;
            let mut remaining = entry.byte_len;
            while remaining > 0 {
                // `buf.len()` is 64 KiB (divisible by 8, 4, and 2), so every chunk aligns on `dtype.byte_width()`.
                let step = remaining.min(buf.len());
                let slice = &mut buf[..step];
                file.read_exact(slice)
                    .map_err(|e| WeightsError::DigestMismatch {
                        context: format!("tensor `{name}` payload read failed: {e}"),
                        expected: format!("{step} bytes"),
                        observed: "truncated".to_owned(),
                    })?;
                verify_chunk_finite(name, entry.dtype, slice)?;
                hasher.update(slice);
                remaining -= step;
            }
        }
        let weight_id =
            WeightId::from_hex_str(&hasher.finalize().to_hex()).expect("64 lowercase hex");

        if metadata.contains_key("frob.policy/1") {
            verify_policy(&metadata, &weight_id)?;
        } else if let Some(dig_raw) = metadata.get("frob.digests/1") {
            let dig_adm = admit(dig_raw.as_bytes(), &Limits::default()).map_err(|e| {
                WeightsError::DigestMismatch {
                    context: format!("frob.digests/1 JSON invalid: {e}"),
                    expected: "valid digest object".to_owned(),
                    observed: format!("{e}"),
                }
            })?;
            let claimed = dig_adm
                .value()
                .get("weights_digest")
                .and_then(|v| v.as_str())
                .ok_or_else(|| WeightsError::DigestMismatch {
                    context: "frob.digests/1 missing weights_digest string".to_owned(),
                    expected: "w:<64-hex>".to_owned(),
                    observed: dig_raw.clone(),
                })?;
            if claimed != weight_id.as_str() {
                return Err(WeightsError::DigestMismatch {
                    context: "frob.digests/1 weights_digest mismatch".to_owned(),
                    expected: claimed.to_owned(),
                    observed: weight_id.as_str().to_owned(),
                });
            }
        }

        Ok((
            SafeTensorsInspectReport {
                weight_id,
                metadata,
                tensors,
                total_params,
                file_bytes,
            },
            file,
            header_end,
        ))
    }

    /// Compute exact tensor-wise [`CheckpointDiff`] between two SafeTensors files in constant RAM
    /// (streaming 8,192 elements = `<= 64 KiB` per chunk per file), verifying contiguous tiling,
    /// scalar finiteness, `frob.authorization/1`, and `frob.digests/1` on both checkpoints.
    ///
    /// Handles multi-gigabyte 1B+ checkpoints (e.g., BADAS 3.0 `model.safetensors`) well inside
    /// the E0 memory envelope without loading either checkpoint into RAM.
    pub fn diff_files(
        parent_path: impl AsRef<Path>,
        child_path: impl AsRef<Path>,
    ) -> Result<CheckpointDiff, WeightsError> {
        let (p_rep, mut p_file, p_hdr_end) = Self::inspect_file_with_handle(parent_path.as_ref())?;
        let (c_rep, mut c_file, c_hdr_end) = Self::inspect_file_with_handle(child_path.as_ref())?;

        const CHUNK_ELEMS: usize = 8192;
        let mut p_buf = vec![0u8; CHUNK_ELEMS * 8];
        let mut c_buf = vec![0u8; CHUNK_ELEMS * 8];

        let mut params_modified = 0u64;
        let mut frob_sq = 0.0_f64;
        let mut max_abs = 0.0_f64;
        let mut added_tensors = Vec::new();
        let mut removed_tensors = Vec::new();
        let mut per_tensor_frobenius = BTreeMap::new();

        for (name, c_entry) in &c_rep.tensors {
            if let Some(p_entry) = p_rep.tensors.get(name) {
                if p_entry.shape != c_entry.shape {
                    return Err(WeightsError::ShapeMismatch {
                        context: format!("diff_files({name})"),
                        expected: p_entry.shape.clone(),
                        observed: c_entry.shape.clone(),
                    });
                }
                let p_abs = p_hdr_end
                    .checked_add(p_entry.data_offsets.0)
                    .ok_or_else(|| WeightsError::DigestMismatch {
                        context: format!("diff_files({name}) parent offset overflow"),
                        expected: "within file".to_owned(),
                        observed: "overflow".to_owned(),
                    })?;
                let c_abs = c_hdr_end
                    .checked_add(c_entry.data_offsets.0)
                    .ok_or_else(|| WeightsError::DigestMismatch {
                        context: format!("diff_files({name}) child offset overflow"),
                        expected: "within file".to_owned(),
                        observed: "overflow".to_owned(),
                    })?;
                p_file
                    .seek(SeekFrom::Start(p_abs))
                    .map_err(|e| WeightsError::DigestMismatch {
                        context: format!("diff_files({name}) parent seek failed: {e}"),
                        expected: format!("seek {p_abs}"),
                        observed: "io error".to_owned(),
                    })?;
                c_file
                    .seek(SeekFrom::Start(c_abs))
                    .map_err(|e| WeightsError::DigestMismatch {
                        context: format!("diff_files({name}) child seek failed: {e}"),
                        expected: format!("seek {c_abs}"),
                        observed: "io error".to_owned(),
                    })?;

                let pw = p_entry.dtype.byte_width();
                let cw = c_entry.dtype.byte_width();
                let mut rem_elems = c_entry.element_count;
                let mut t_sq = 0.0_f64;
                while rem_elems > 0 {
                    let step = rem_elems.min(CHUNK_ELEMS);
                    let ps = &mut p_buf[..step * pw];
                    let cs = &mut c_buf[..step * cw];
                    p_file
                        .read_exact(ps)
                        .map_err(|e| WeightsError::DigestMismatch {
                            context: format!("diff_files({name}) parent read failed: {e}"),
                            expected: format!("{} bytes", ps.len()),
                            observed: "truncated".to_owned(),
                        })?;
                    c_file
                        .read_exact(cs)
                        .map_err(|e| WeightsError::DigestMismatch {
                            context: format!("diff_files({name}) child read failed: {e}"),
                            expected: format!("{} bytes", cs.len()),
                            observed: "truncated".to_owned(),
                        })?;
                    for (pc, cc) in ps.chunks_exact(pw).zip(cs.chunks_exact(cw)) {
                        let a = decode_scalar_f64(p_entry.dtype, pc);
                        let b = decode_scalar_f64(c_entry.dtype, cc);
                        if !a.is_finite() || !b.is_finite() {
                            return Err(WeightsError::NonFinite {
                                context: format!("diff_files({name})"),
                            });
                        }
                        let d = (b - a).abs();
                        if d > 0.0 {
                            params_modified = params_modified.saturating_add(1);
                            t_sq += d * d;
                            if d > max_abs {
                                max_abs = d;
                            }
                        }
                    }
                    rem_elems -= step;
                }
                if !t_sq.is_finite() {
                    return Err(WeightsError::NonFinite {
                        context: format!("diff_files({name}) norm overflow"),
                    });
                }
                if t_sq > 0.0 {
                    frob_sq += t_sq;
                    per_tensor_frobenius.insert(name.clone(), t_sq.sqrt());
                }
            } else {
                let (t_sq, t_max) =
                    stream_tensor_l2_and_max(&mut c_file, c_hdr_end, name, c_entry, &mut c_buf)?;
                added_tensors.push(name.clone());
                params_modified = params_modified.saturating_add(c_entry.element_count as u64);
                frob_sq += t_sq;
                if t_max > max_abs {
                    max_abs = t_max;
                }
                per_tensor_frobenius.insert(name.clone(), t_sq.sqrt());
            }
        }

        for (name, p_entry) in &p_rep.tensors {
            if c_rep.tensors.contains_key(name) {
                continue;
            }
            let (t_sq, t_max) =
                stream_tensor_l2_and_max(&mut p_file, p_hdr_end, name, p_entry, &mut p_buf)?;
            removed_tensors.push(name.clone());
            params_modified = params_modified.saturating_add(p_entry.element_count as u64);
            frob_sq += t_sq;
            if t_max > max_abs {
                max_abs = t_max;
            }
            per_tensor_frobenius.insert(name.clone(), t_sq.sqrt());
        }

        let frobenius_norm_delta = frob_sq.sqrt();
        if !frobenius_norm_delta.is_finite() || !max_abs.is_finite() {
            return Err(WeightsError::NonFinite {
                context: "diff_files total norm overflow".to_owned(),
            });
        }
        let params_total = p_rep.total_params.max(c_rep.total_params);
        let modified_fraction = if params_total == 0 {
            0.0
        } else {
            (params_modified as f64) / (params_total as f64)
        };

        Ok(CheckpointDiff {
            parent_weight_id: p_rep.weight_id,
            child_weight_id: c_rep.weight_id,
            params_modified,
            params_total,
            modified_fraction,
            frobenius_norm_delta,
            max_abs_delta: max_abs,
            added_tensors,
            removed_tensors,
            per_tensor_frobenius,
        })
    }
}

fn decode_scalar_f64(dtype: TensorDtype, chunk: &[u8]) -> f64 {
    match dtype {
        TensorDtype::F64 => f64::from_le_bytes([
            chunk[0], chunk[1], chunk[2], chunk[3], chunk[4], chunk[5], chunk[6], chunk[7],
        ]),
        TensorDtype::F32 => f64::from(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]])),
        TensorDtype::Bf16 => bf16_bits_to_f64(u16::from_le_bytes([chunk[0], chunk[1]])),
        TensorDtype::F16 => f16_bits_to_f64(u16::from_le_bytes([chunk[0], chunk[1]])),
    }
}

fn stream_tensor_l2_and_max(
    file: &mut File,
    hdr_end: u64,
    name: &str,
    entry: &TensorHeaderEntry,
    buf: &mut [u8],
) -> Result<(f64, f64), WeightsError> {
    let abs =
        hdr_end
            .checked_add(entry.data_offsets.0)
            .ok_or_else(|| WeightsError::DigestMismatch {
                context: format!("diff_files({name}) offset overflow"),
                expected: "within file".to_owned(),
                observed: "overflow".to_owned(),
            })?;
    file.seek(SeekFrom::Start(abs))
        .map_err(|e| WeightsError::DigestMismatch {
            context: format!("diff_files({name}) seek failed: {e}"),
            expected: format!("seek {abs}"),
            observed: "io error".to_owned(),
        })?;
    let w = entry.dtype.byte_width();
    let max_elems = buf.len() / w;
    let mut rem_elems = entry.element_count;
    let mut t_sq = 0.0_f64;
    let mut t_max = 0.0_f64;
    while rem_elems > 0 {
        let step = rem_elems.min(max_elems);
        let slice = &mut buf[..step * w];
        file.read_exact(slice)
            .map_err(|e| WeightsError::DigestMismatch {
                context: format!("diff_files({name}) read failed: {e}"),
                expected: format!("{} bytes", slice.len()),
                observed: "truncated".to_owned(),
            })?;
        for ch in slice.chunks_exact(w) {
            let v = decode_scalar_f64(entry.dtype, ch);
            if !v.is_finite() {
                return Err(WeightsError::NonFinite {
                    context: format!("diff_files({name})"),
                });
            }
            t_sq += v * v;
            let av = v.abs();
            if av > t_max {
                t_max = av;
            }
        }
        rem_elems -= step;
    }
    if !t_sq.is_finite() {
        return Err(WeightsError::NonFinite {
            context: format!("diff_files({name}) norm overflow"),
        });
    }
    Ok((t_sq, t_max))
}

fn verify_contiguous_tiling(
    spans: &mut [(u64, u64, String)],
    payload_len: u64,
) -> Result<(), WeightsError> {
    spans.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let mut cursor = 0u64;
    for (s, e, name) in spans.iter() {
        if *s < cursor {
            return Err(WeightsError::DigestMismatch {
                context: format!("overlapping SafeTensors data_offsets at `{name}`"),
                expected: format!("contiguous span starting at {cursor}"),
                observed: format!("{s}..{e} overlaps prior end {cursor}"),
            });
        }
        if *s > cursor {
            return Err(WeightsError::DigestMismatch {
                context: format!("unhashed gap before SafeTensors tensor `{name}`"),
                expected: format!("contiguous span starting at {cursor}"),
                observed: format!("gap {cursor}..{s}"),
            });
        }
        cursor = *e;
    }
    if cursor != payload_len {
        return Err(WeightsError::DigestMismatch {
            context: "trailing unhashed bytes in SafeTensors payload".to_owned(),
            expected: format!("payload_len == {cursor}"),
            observed: format!("payload_len == {payload_len}"),
        });
    }
    Ok(())
}

fn verify_chunk_finite(
    tensor_name: &str,
    dtype: TensorDtype,
    bytes: &[u8],
) -> Result<(), WeightsError> {
    let w = dtype.byte_width();
    for chunk in bytes.chunks_exact(w) {
        let finite = match dtype {
            TensorDtype::F64 => f64::from_le_bytes([
                chunk[0], chunk[1], chunk[2], chunk[3], chunk[4], chunk[5], chunk[6], chunk[7],
            ])
            .is_finite(),
            TensorDtype::F32 => {
                f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]).is_finite()
            }
            TensorDtype::Bf16 => {
                bf16_bits_to_f64(u16::from_le_bytes([chunk[0], chunk[1]])).is_finite()
            }
            TensorDtype::F16 => {
                f16_bits_to_f64(u16::from_le_bytes([chunk[0], chunk[1]])).is_finite()
            }
        };
        if !finite {
            return Err(WeightsError::NonFinite {
                context: format!("safetensors tensor `{tensor_name}` contains NaN/Inf"),
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inspect_file_matches_in_memory_weight_id_and_rejects_nonfinite_and_tamper() {
        let mut tensors = BTreeMap::new();
        // Multi-chunk (> 64 KiB) F32 tensor + 0-D scalar + F64 + BF16 + F16.
        let big_vals: Vec<f64> = (0..20_000)
            .map(|i| ((i % 97) as f64 - 48.0) * 0.25)
            .collect();
        tensors.insert(
            "encoder.layer.0.weight".to_owned(),
            TensorData::from_f64(vec![100, 200], &big_vals, TensorDtype::F32).unwrap(),
        );
        tensors.insert(
            "trajectory_head.selector.risk_mu".to_owned(),
            TensorData::from_f64(vec![], &[0.42], TensorDtype::F32).unwrap(),
        );
        tensors.insert(
            "head.bf16".to_owned(),
            TensorData::from_f64(vec![2, 2], &[1.0, -2.0, 0.5, 4.0], TensorDtype::Bf16).unwrap(),
        );
        tensors.insert(
            "head.f16".to_owned(),
            TensorData::from_f64(vec![3], &[0.125, -0.5, 2.0], TensorDtype::F16).unwrap(),
        );
        tensors.insert(
            "head.f64".to_owned(),
            TensorData::from_f64(vec![2], &[std::f64::consts::PI, -1.0], TensorDtype::F64).unwrap(),
        );
        let archive = SafeTensorsArchive {
            metadata: BTreeMap::from([("format".to_owned(), "pt".to_owned())]),
            tensors,
        };
        let encoded = archive.encode_canonical().unwrap();
        let decoded = SafeTensorsArchive::decode_and_verify(&encoded).unwrap();
        let expected_id = decoded.compute_weight_id();

        let dir = std::env::temp_dir().join(format!(
            "frob_weights_inspect_stream_{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let ok_path = dir.join("ok.safetensors");
        std::fs::write(&ok_path, &encoded).unwrap();

        let rep = SafeTensorsArchive::inspect_file(&ok_path).unwrap();
        assert_eq!(rep.weight_id, expected_id);
        assert_eq!(rep.total_params, decoded.total_params());
        assert_eq!(rep.tensors.len(), 5);
        assert_eq!(
            rep.tensors["trajectory_head.selector.risk_mu"].shape,
            Vec::<usize>::new()
        );
        assert_eq!(
            rep.tensors["trajectory_head.selector.risk_mu"].element_count,
            1
        );

        // Tamper 1 payload byte -> embedded frob.digests/1 mismatch (FROB-REF-503).
        let mut tampered = encoded.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 0x01;
        let tamper_path = dir.join("tampered.safetensors");
        std::fs::write(&tamper_path, &tampered).unwrap();
        let err = SafeTensorsArchive::inspect_file(&tamper_path).unwrap_err();
        assert_eq!(err.refusal_code(), "FROB-REF-503");

        // Plant NaN in an un-signed SafeTensors file -> NonFinite.
        let mut nan_hdr = BTreeMap::new();
        nan_hdr.insert(
            "bad.weight".to_owned(),
            TensorData {
                dtype: TensorDtype::F32,
                shape: vec![2],
                bytes: [1.0_f32.to_le_bytes(), f32::NAN.to_le_bytes()].concat(),
            },
        );
        let nan_arch = SafeTensorsArchive {
            metadata: BTreeMap::new(),
            tensors: nan_hdr,
        };
        let nan_bytes = nan_arch.encode_canonical().unwrap();
        let nan_path = dir.join("nan.safetensors");
        std::fs::write(&nan_path, &nan_bytes).unwrap();
        let nan_err = SafeTensorsArchive::inspect_file(&nan_path).unwrap_err();
        assert!(matches!(nan_err, WeightsError::NonFinite { .. }));
        // In-memory decode_and_verify MUST equally reject NaN tensors (parity with inspect_file).
        let nan_mem_err = SafeTensorsArchive::decode_and_verify(&nan_bytes).unwrap_err();
        assert!(matches!(nan_mem_err, WeightsError::NonFinite { .. }));

        // Hostile trailing unhashed bytes appended to valid SafeTensors MUST be refused by both paths.
        let mut with_tail = encoded.clone();
        with_tail.extend_from_slice(&[0xDE, 0xAD, 0xBE, 0xEF]);
        assert_eq!(
            SafeTensorsArchive::decode_and_verify(&with_tail)
                .unwrap_err()
                .refusal_code(),
            "FROB-REF-503"
        );
        let tail_path = dir.join("trailing_bytes.safetensors");
        std::fs::write(&tail_path, &with_tail).unwrap();
        assert_eq!(
            SafeTensorsArchive::inspect_file(&tail_path)
                .unwrap_err()
                .refusal_code(),
            "FROB-REF-503"
        );

        // Hostile interior gap between tensors MUST be refused by both paths.
        let gap_hdr = br#"{"a":{"data_offsets":[0,4],"dtype":"F32","shape":[1]},"b":{"data_offsets":[8,12],"dtype":"F32","shape":[1]}}"#;
        let mut with_gap = (gap_hdr.len() as u64).to_le_bytes().to_vec();
        with_gap.extend_from_slice(gap_hdr);
        with_gap.extend_from_slice(&1.0_f32.to_le_bytes());
        with_gap.extend_from_slice(&[0u8; 4]); // unhashed gap bytes 4..8
        with_gap.extend_from_slice(&2.0_f32.to_le_bytes());
        assert_eq!(
            SafeTensorsArchive::decode_and_verify(&with_gap)
                .unwrap_err()
                .refusal_code(),
            "FROB-REF-503"
        );
        let gap_path = dir.join("interior_gap.safetensors");
        std::fs::write(&gap_path, &with_gap).unwrap();
        assert_eq!(
            SafeTensorsArchive::inspect_file(&gap_path)
                .unwrap_err()
                .refusal_code(),
            "FROB-REF-503"
        );
    }

    #[test]
    fn overlapping_bomb_refused_before_alloc_and_streaming_diff_matches_in_memory() {
        // 1. Overlapping tensors aliasing the same 4-byte payload MUST refuse with FROB-REF-503
        // BEFORE copying slices (guarding against memory amplification bombs).
        let overlap_hdr = br#"{"a":{"data_offsets":[0,4],"dtype":"F32","shape":[1]},"b":{"data_offsets":[0,4],"dtype":"F32","shape":[1]}}"#;
        let mut overlap = (overlap_hdr.len() as u64).to_le_bytes().to_vec();
        overlap.extend_from_slice(overlap_hdr);
        overlap.extend_from_slice(&1.0_f32.to_le_bytes());
        assert_eq!(
            SafeTensorsArchive::decode_and_verify(&overlap)
                .unwrap_err()
                .refusal_code(),
            "FROB-REF-503"
        );

        // 2. Streaming diff_files matches in-memory diff_checkpoints across modified, added,
        // removed, multi-chunk (> 8192 elems), and mixed-dtype tensors, and rejects reshaped tensors.
        let big_p: Vec<f64> = (0..10_000).map(|i| (i % 53) as f64 * 0.125).collect();
        let mut big_c = big_p.clone();
        big_c[0] += 1.5;
        big_c[9_999] -= 2.25;

        let mut p_tensors = BTreeMap::new();
        p_tensors.insert(
            "big.w".to_owned(),
            TensorData::from_f64(vec![100, 100], &big_p, TensorDtype::F32).unwrap(),
        );
        p_tensors.insert(
            "removed.b".to_owned(),
            TensorData::from_f64(vec![2], &[3.0, -4.0], TensorDtype::F16).unwrap(),
        );
        let p_arch = SafeTensorsArchive {
            metadata: BTreeMap::new(),
            tensors: p_tensors,
        };

        let mut c_tensors = BTreeMap::new();
        c_tensors.insert(
            "big.w".to_owned(),
            TensorData::from_f64(vec![100, 100], &big_c, TensorDtype::F32).unwrap(),
        );
        c_tensors.insert(
            "added.slot".to_owned(),
            TensorData::from_f64(vec![2], &[0.5, 1.5], TensorDtype::Bf16).unwrap(),
        );
        let c_arch = SafeTensorsArchive {
            metadata: BTreeMap::new(),
            tensors: c_tensors,
        };

        let mem_diff = crate::diff_checkpoints(&p_arch, &c_arch).unwrap();
        assert_eq!(mem_diff.added_tensors, vec!["added.slot"]);
        assert_eq!(mem_diff.removed_tensors, vec!["removed.b"]);
        assert_eq!(mem_diff.params_modified, 2 + 2 + 2);

        let dir =
            std::env::temp_dir().join(format!("frob_weights_diff_stream_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p_path = dir.join("parent.safetensors");
        let c_path = dir.join("child.safetensors");
        std::fs::write(&p_path, p_arch.encode_canonical().unwrap()).unwrap();
        std::fs::write(&c_path, c_arch.encode_canonical().unwrap()).unwrap();

        let stream_diff = SafeTensorsArchive::diff_files(&p_path, &c_path).unwrap();
        assert_eq!(stream_diff.parent_weight_id, mem_diff.parent_weight_id);
        assert_eq!(stream_diff.child_weight_id, mem_diff.child_weight_id);
        assert_eq!(stream_diff.params_modified, mem_diff.params_modified);
        assert_eq!(stream_diff.params_total, mem_diff.params_total);
        assert_eq!(stream_diff.added_tensors, mem_diff.added_tensors);
        assert_eq!(stream_diff.removed_tensors, mem_diff.removed_tensors);
        assert!((stream_diff.frobenius_norm_delta - mem_diff.frobenius_norm_delta).abs() < 1e-12);
        assert!((stream_diff.max_abs_delta - mem_diff.max_abs_delta).abs() < 1e-12);
        assert_eq!(
            stream_diff.per_tensor_frobenius.keys().collect::<Vec<_>>(),
            mem_diff.per_tensor_frobenius.keys().collect::<Vec<_>>()
        );

        // Reshaped tensor with same element count ([2, 3] vs [3, 2]) MUST refuse ShapeMismatch.
        let mut r1 = BTreeMap::new();
        r1.insert(
            "w".to_owned(),
            TensorData::from_f64(vec![2, 3], &[1.0; 6], TensorDtype::F32).unwrap(),
        );
        let mut r2 = BTreeMap::new();
        r2.insert(
            "w".to_owned(),
            TensorData::from_f64(vec![3, 2], &[1.0; 6], TensorDtype::F32).unwrap(),
        );
        let a1 = SafeTensorsArchive {
            metadata: BTreeMap::new(),
            tensors: r1,
        };
        let a2 = SafeTensorsArchive {
            metadata: BTreeMap::new(),
            tensors: r2,
        };
        assert!(matches!(
            crate::diff_checkpoints(&a1, &a2),
            Err(WeightsError::ShapeMismatch { .. })
        ));
        let r1_path = dir.join("r1.safetensors");
        let r2_path = dir.join("r2.safetensors");
        std::fs::write(&r1_path, a1.encode_canonical().unwrap()).unwrap();
        std::fs::write(&r2_path, a2.encode_canonical().unwrap()).unwrap();
        assert!(matches!(
            SafeTensorsArchive::diff_files(&r1_path, &r2_path),
            Err(WeightsError::ShapeMismatch { .. })
        ));
    }

    #[test]
    fn ulp_f64_to_bf16_and_f16_avoid_double_rounding_on_ties() {
        // Double-rounding witness for bf16:
        // Odd LSB value v = 1.0 + 2^-7 (bf16 = 0x3f81); exact tie to 0x3f82 is v + 2^-8.
        // Subtract 2^-26 (smaller than f32's 2^-23 ULP so f64->f32 rounds UP to the exact tie,
        // and then f32->bf16 would erroneously tie-break UP to 0x3f82!).
        // True single-rounding RNE from f64 MUST keep 0x3f81!
        let bf16_witness = 1.0_f64 + 2.0_f64.powi(-7) + 2.0_f64.powi(-8) - 2.0_f64.powi(-26);
        assert_eq!(f64_to_bf16_bits(bf16_witness), 0x3f81);
        // Exact tie at odd LSB rounds up to even 0x3f82:
        let bf16_tie = 1.0_f64 + 2.0_f64.powi(-7) + 2.0_f64.powi(-8);
        assert_eq!(f64_to_bf16_bits(bf16_tie), 0x3f82);
        // Subnormal bf16 tie boundary at half smallest subnormal (2^-134):
        assert_eq!(f64_to_bf16_bits(2.0_f64.powi(-134)), 0x0000);
        assert_eq!(f64_to_bf16_bits(2.0_f64.powi(-134) * (1.0 + 1e-9)), 0x0001);

        // Double-rounding witness for f16:
        // Odd LSB value v = 1.0 + 2^-10 (f16 = 0x3c01); exact tie to 0x3c02 is v + 2^-11.
        // Subtract 2^-26: f64->f32 rounds UP to exact tie -> double rounding would give 0x3c02!
        // True single-rounding RNE from f64 MUST keep 0x3c01!
        let f16_witness = 1.0_f64 + 2.0_f64.powi(-10) + 2.0_f64.powi(-11) - 2.0_f64.powi(-26);
        assert_eq!(f64_to_f16_bits(f16_witness), 0x3c01);
        let f16_tie = 1.0_f64 + 2.0_f64.powi(-10) + 2.0_f64.powi(-11);
        assert_eq!(f64_to_f16_bits(f16_tie), 0x3c02);
        // Subnormal f16 tie boundary at half smallest subnormal (2^-25):
        assert_eq!(f64_to_f16_bits(2.0_f64.powi(-25)), 0x0000);
        assert_eq!(f64_to_f16_bits(2.0_f64.powi(-25) * (1.0 + 1e-9)), 0x0001);
    }
}
