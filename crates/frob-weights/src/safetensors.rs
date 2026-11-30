//! Pure safe-Rust canonical SafeTensors reader and writer (`ADR-WSP-01`, `UWSP-01`).
//!
//! Interoperable byte-for-byte with Hugging Face `safetensors` and `FrankenTorch`'s
//! `ft-serialize` crate, using `frob_core::json` for strict canonical JSON admission
//! and `frob_core::id::hash_blob` for BLAKE3 content addressing (`WeightId` / `PatchId`).

use std::collections::BTreeMap;

use frob_core::canon::CanonWriter;
use frob_core::json::{Limits, admit};

use crate::domain_hash_hex;
use crate::ulp::{
    bf16_bits_to_f64, f16_bits_to_f64, f64_to_bf16_bits, f64_to_f16_bits, quantize_f64,
};
use crate::{TensorDtype, WeightId, WeightsError};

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

impl SafeTensorsArchive {
    /// Compute canonical BLAKE3 `WeightId` strictly over sorted tensor names, dtypes,
    /// shapes, and little-endian tensor payload bytes (order-independent, D0).
    #[must_use]
    pub fn compute_weight_id(&self) -> WeightId {
        let mut preimage = Vec::new();
        preimage.extend_from_slice(b"frob.weight/1\0");
        for (name, tensor) in &self.tensors {
            preimage.extend_from_slice(&(name.len() as u64).to_le_bytes());
            preimage.extend_from_slice(name.as_bytes());
            preimage.extend_from_slice(tensor.dtype.safetensors_tag().as_bytes());
            preimage.push(0);
            preimage.extend_from_slice(&(tensor.shape.len() as u64).to_le_bytes());
            for &dim in &tensor.shape {
                preimage.extend_from_slice(&(dim as u64).to_le_bytes());
            }
            preimage.extend_from_slice(&(tensor.bytes.len() as u64).to_le_bytes());
            preimage.extend_from_slice(&tensor.bytes);
        }
        let digest_hex = domain_hash_hex("frob.weight/1", &preimage);
        WeightId::from_hex_str(&digest_hex).expect("domain_hash_hex produces 64 lowercase hex")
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
        meta.insert(
            "frob.digests/1".to_owned(),
            format!(r#"{{"weights_digest":"{}"}}"#, weight_id.as_str()),
        );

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

        let admitted = admit(&bytes[8..header_end], &Limits::default()).map_err(|e| {
            WeightsError::DigestMismatch {
                context: format!("safetensors header JSON invalid: {e}"),
                expected: "admitted JSON".to_owned(),
                observed: "malformed".to_owned(),
            }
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
        let mut tensors = BTreeMap::new();
        let mut spans: Vec<(usize, usize, String)> = Vec::new();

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
            spans.push((start, end, key.clone()));
            let slice = payload[start..end].to_vec();
            tensors.insert(
                key.clone(),
                TensorData {
                    dtype,
                    shape,
                    bytes: slice,
                },
            );
        }

        // Reject overlapping tensor payload spans (`UWSP-01` hostile-input layout rule).
        spans.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        for pair in spans.windows(2) {
            let (s0, e0, ref k0) = pair[0];
            let (s1, e1, ref k1) = pair[1];
            if e0 > s1 {
                return Err(WeightsError::DigestMismatch {
                    context: format!(
                        "overlapping SafeTensors data_offsets between `{k0}` and `{k1}`"
                    ),
                    expected: format!("non-overlapping spans (next start >= {e0})"),
                    observed: format!("{s0}..{e0} overlaps {s1}..{e1}"),
                });
            }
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
        if let Some(dig_raw) = archive.metadata.get("frob.digests/1") {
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
}
