//! `frob-weights`: Offline Algebraic Weight-Space Programming studio (`WP-82`, `ADR-WS-09`).
//!
//! Zero `unsafe`, zero LLMs in control loops, deterministic SafeTensors content addressing,
//! `BD-036` typed stride safety, `bf16`/`fp16` ULP guards, Tikhonov soft null-space & Dual
//! Symmetry projectors, stratified multi-regime dormancy receipts, five typed surgical edit
//! operators (including four exact zero-data `AnalyticalWeightCompile` physics barriers),
//! patch composition, and `O(log N)` bisection.

#![forbid(unsafe_code)]
#![allow(clippy::needless_range_loop)]

use std::collections::BTreeMap;
use std::fmt;

pub mod gauntlet;
pub mod linalg;
pub mod operators;
#[cfg(feature = "offline-orbit")]
pub mod policy;
pub mod project;
pub mod safetensors;
pub mod steering;
pub mod store;
pub mod stride;
pub mod ulp;
pub mod xray;

use crate::safetensors::SafeTensorsArchive;
use crate::ulp::UlpFidelityReport;

/// Domain-separated BLAKE3 hash (`domain || 0x00 || data`) on top of `frob_core::id::BlobHasher`.
#[must_use]
pub fn domain_hash(domain: &str, data: &[u8]) -> frob_core::id::Blake3 {
    let mut hasher = frob_core::id::BlobHasher::new();
    hasher.update(domain.as_bytes());
    hasher.update(&[0u8]);
    hasher.update(data);
    hasher.finalize()
}

/// Lowercase 64-hex domain-separated BLAKE3 digest.
#[must_use]
pub fn domain_hash_hex(domain: &str, data: &[u8]) -> String {
    domain_hash(domain, data).to_hex()
}

/// Streaming domain-separated BLAKE3 hash (`domain || 0x00 || stream`) using a 64 KiB buffer,
/// matching [`domain_hash`] bit-for-bit without buffering multi-gigabyte checkpoints in RAM.
pub fn domain_hash_reader(
    domain: &str,
    reader: &mut impl std::io::Read,
) -> std::io::Result<frob_core::id::Blake3> {
    let mut hasher = frob_core::id::BlobHasher::new();
    hasher.update(domain.as_bytes());
    hasher.update(&[0u8]);
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize())
}

/// Lowercase 64-hex streaming domain-separated BLAKE3 digest.
pub fn domain_hash_reader_hex(
    domain: &str,
    reader: &mut impl std::io::Read,
) -> std::io::Result<String> {
    Ok(domain_hash_reader(domain, reader)?.to_hex())
}

/// Immutable content-addressed neural checkpoint identity (`w:<64-lower-hex>`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WeightId(String);

impl WeightId {
    pub fn from_hex_str(hex: &str) -> Result<Self, WeightsError> {
        if hex.len() != 64 || !hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            return Err(WeightsError::DigestMismatch {
                context: "WeightId::from_hex_str".to_owned(),
                expected: "64 lowercase hex characters".to_owned(),
                observed: hex.to_owned(),
            });
        }
        Ok(Self(format!("w:{hex}")))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for WeightId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Immutable content-addressed `.fwpatch` identity (`wp:<64-lower-hex>`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PatchId(String);

impl PatchId {
    pub fn from_hex_str(hex: &str) -> Result<Self, WeightsError> {
        if hex.len() != 64 || !hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            return Err(WeightsError::DigestMismatch {
                context: "PatchId::from_hex_str".to_owned(),
                expected: "64 lowercase hex characters".to_owned(),
                observed: hex.to_owned(),
            });
        }
        Ok(Self(format!("wp:{hex}")))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for PatchId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Supported floating-point tensor dtypes in SafeTensors checkpoints.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TensorDtype {
    F64,
    F32,
    Bf16,
    F16,
}

impl TensorDtype {
    #[must_use]
    pub const fn byte_width(self) -> usize {
        match self {
            Self::F64 => 8,
            Self::F32 => 4,
            Self::Bf16 | Self::F16 => 2,
        }
    }

    #[must_use]
    pub const fn safetensors_tag(self) -> &'static str {
        match self {
            Self::F64 => "F64",
            Self::F32 => "F32",
            Self::Bf16 => "BF16",
            Self::F16 => "F16",
        }
    }

    pub fn from_safetensors_tag(tag: &str) -> Result<Self, WeightsError> {
        match tag {
            "F64" => Ok(Self::F64),
            "F32" => Ok(Self::F32),
            "BF16" => Ok(Self::Bf16),
            "F16" => Ok(Self::F16),
            other => Err(WeightsError::DigestMismatch {
                context: "TensorDtype::from_safetensors_tag".to_owned(),
                expected: "F64|F32|BF16|F16".to_owned(),
                observed: other.to_owned(),
            }),
        }
    }
}

/// Typed refusal-mapped errors for `frob-weights` (`NWSP-REF`, `FROB-REF-503`..`510`).
#[derive(Debug, Clone, PartialEq)]
pub enum WeightsError {
    /// `FROB-REF-503`
    DigestMismatch {
        context: String,
        expected: String,
        observed: String,
    },
    /// `FROB-REF-504`
    PatchUlpUnderflow {
        report: UlpFidelityReport,
    },
    /// `FROB-REF-505`
    AnchorLeakageExceeded {
        observed: f64,
        required: f64,
    },
    /// `FROB-REF-506`
    PatchConflictDetected {
        tensor: String,
        cosine_overlap: f64,
        threshold: f64,
    },
    /// `FROB-REF-506` — the combined action exceeds a protected sample's budget.
    AnchorConflict {
        index: usize,
        observed: f64,
        required: f64,
    },
    /// `FROB-REF-507`
    DormancyRegimeUnverified {
        detail: String,
    },
    /// `FROB-REF-508`
    TriggerCosmeticOverfit {
        detail: String,
    },
    /// `FROB-REF-509`
    SymmetryIntertwinerDefect {
        observed: f64,
        required: f64,
    },
    /// `FROB-REF-509` (5-reason precedence check per `NWSP-REF`)
    SymmetrizationUnsupported {
        reason: &'static str,
        pointer: String,
        observed: String,
        required: String,
    },
    /// `FROB-REF-510`
    BackboneBannedAfterKill {
        operator: String,
    },
    /// `FROB-REF-803` — idempotency key reused with a different request digest.
    IdempotencyConflict {
        key: String,
        expected_digest: String,
        observed_digest: String,
    },
    /// `FROB-REF-804` — expected predecessor does not match current authoritative head.
    StalePredecessor {
        expected: String,
        observed: String,
    },
    /// `FROB-REF-802` — invalid anchor bank / store input or I/O precondition failure.
    InvalidStoreInput {
        context: String,
        detail: String,
    },
    ShapeMismatch {
        context: String,
        expected: Vec<usize>,
        observed: Vec<usize>,
    },
    NonFinite {
        context: String,
    },
    InvalidStride {
        detail: String,
    },
}

impl WeightsError {
    /// Canonical `FROB-REF-nnn` code for this failure (`NWSP-REF`).
    #[must_use]
    pub const fn refusal_code(&self) -> &'static str {
        match self {
            Self::DigestMismatch { .. } => "FROB-REF-503",
            Self::PatchUlpUnderflow { .. } => "FROB-REF-504",
            Self::AnchorLeakageExceeded { .. } => "FROB-REF-505",
            Self::PatchConflictDetected { .. } | Self::AnchorConflict { .. } => "FROB-REF-506",
            Self::DormancyRegimeUnverified { .. } => "FROB-REF-507",
            Self::TriggerCosmeticOverfit { .. } => "FROB-REF-508",
            Self::SymmetryIntertwinerDefect { .. } | Self::SymmetrizationUnsupported { .. } => {
                "FROB-REF-509"
            }
            Self::BackboneBannedAfterKill { .. } => "FROB-REF-510",
            Self::IdempotencyConflict { .. } => "FROB-REF-803",
            Self::StalePredecessor { .. } => "FROB-REF-804",
            Self::InvalidStoreInput { .. }
            | Self::ShapeMismatch { .. }
            | Self::NonFinite { .. }
            | Self::InvalidStride { .. } => "FROB-REF-802",
        }
    }
}

impl fmt::Display for WeightsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}] {self:?}", self.refusal_code())
    }
}

impl std::error::Error for WeightsError {}

/// Tensor-wise diff summary between two SafeTensors checkpoints (`weights.diff`).
#[derive(Debug, Clone, PartialEq)]
pub struct CheckpointDiff {
    pub parent_weight_id: WeightId,
    pub child_weight_id: WeightId,
    pub params_modified: u64,
    pub params_total: u64,
    pub modified_fraction: f64,
    pub frobenius_norm_delta: f64,
    pub max_abs_delta: f64,
    pub added_tensors: Vec<String>,
    pub removed_tensors: Vec<String>,
    pub per_tensor_frobenius: BTreeMap<String, f64>,
}

/// Compute exact tensor-wise difference statistics between `parent` and `child` (`weights.diff`).
pub fn diff_checkpoints(
    parent: &SafeTensorsArchive,
    child: &SafeTensorsArchive,
) -> Result<CheckpointDiff, WeightsError> {
    let mut params_modified = 0u64;
    let mut frob_sq = 0.0_f64;
    let mut max_abs = 0.0_f64;
    let mut added_tensors = Vec::new();
    let mut removed_tensors = Vec::new();
    let mut per_tensor_frobenius = BTreeMap::new();

    for (name, c_tensor) in &child.tensors {
        let c_vals = c_tensor.to_f64_vec()?;
        if let Some(p_tensor) = parent.tensors.get(name) {
            if p_tensor.shape != c_tensor.shape {
                return Err(WeightsError::ShapeMismatch {
                    context: format!("diff_checkpoints({name})"),
                    expected: p_tensor.shape.clone(),
                    observed: c_tensor.shape.clone(),
                });
            }
            let p_vals = p_tensor.to_f64_vec()?;
            let mut t_sq = 0.0;
            for (&a, &b) in p_vals.iter().zip(c_vals.iter()) {
                if !a.is_finite() || !b.is_finite() {
                    return Err(WeightsError::NonFinite {
                        context: format!("diff_checkpoints({name})"),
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
            if !t_sq.is_finite() {
                return Err(WeightsError::NonFinite {
                    context: format!("diff_checkpoints({name}) norm overflow"),
                });
            }
            if t_sq > 0.0 {
                frob_sq += t_sq;
                per_tensor_frobenius.insert(name.clone(), t_sq.sqrt());
            }
        } else {
            added_tensors.push(name.clone());
            params_modified = params_modified.saturating_add(c_vals.len() as u64);
            let mut t_sq = 0.0_f64;
            for &v in &c_vals {
                if !v.is_finite() {
                    return Err(WeightsError::NonFinite {
                        context: format!("diff_checkpoints(added {name})"),
                    });
                }
                t_sq += v * v;
                if v.abs() > max_abs {
                    max_abs = v.abs();
                }
            }
            if !t_sq.is_finite() {
                return Err(WeightsError::NonFinite {
                    context: format!("diff_checkpoints(added {name}) norm overflow"),
                });
            }
            frob_sq += t_sq;
            per_tensor_frobenius.insert(name.clone(), t_sq.sqrt());
        }
    }

    for (name, p_tensor) in &parent.tensors {
        if child.tensors.contains_key(name) {
            continue;
        }
        let p_vals = p_tensor.to_f64_vec()?;
        removed_tensors.push(name.clone());
        params_modified = params_modified.saturating_add(p_vals.len() as u64);
        let mut t_sq = 0.0_f64;
        for &v in &p_vals {
            if !v.is_finite() {
                return Err(WeightsError::NonFinite {
                    context: format!("diff_checkpoints(removed {name})"),
                });
            }
            t_sq += v * v;
            if v.abs() > max_abs {
                max_abs = v.abs();
            }
        }
        if !t_sq.is_finite() {
            return Err(WeightsError::NonFinite {
                context: format!("diff_checkpoints(removed {name}) norm overflow"),
            });
        }
        frob_sq += t_sq;
        per_tensor_frobenius.insert(name.clone(), t_sq.sqrt());
    }

    let frobenius_norm_delta = frob_sq.sqrt();
    if !frobenius_norm_delta.is_finite() || !max_abs.is_finite() {
        return Err(WeightsError::NonFinite {
            context: "diff_checkpoints total norm overflow".to_owned(),
        });
    }

    let params_total = parent.total_params().max(child.total_params());
    let modified_fraction = if params_total == 0 {
        0.0
    } else {
        (params_modified as f64) / (params_total as f64)
    };

    Ok(CheckpointDiff {
        parent_weight_id: parent.compute_weight_id(),
        child_weight_id: child.compute_weight_id(),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::linalg::{Matrix, ridge_solve_svd, thin_svd};
    use crate::operators::{
        AnalyticalModuleKind, EditTargetScope, PatchContext, SurgicalOperator,
        apply_friction_circle_barrier, apply_surgical_patch, bisect_patches,
        check_cosmetic_twin_invariance, compose_patches,
    };
    use crate::project::{
        AnchorBank, ChannelChirality, ChannelDeclaration, SymmetryAdmissibility, SymmetryMode,
        TikhonovProjector, ackermann_c2_group, apply_symmetry_projection,
        check_symmetry_admissibility, eval_output_reynolds, fit_procrustes_intertwiner,
    };
    use crate::safetensors::{SafeTensorsArchive, TensorData};
    use crate::stride::{ByteStrides, NegativeStridePolicy};
    use crate::ulp::check_ulp_fidelity;
    use crate::xray::{
        Activation, DenseLayer, MAX_AGENT_BRIEF_BYTES, MlpHead, compute_xray,
        scan_stratified_dormancy,
    };

    fn sample_archive(dtype: TensorDtype) -> SafeTensorsArchive {
        let mut tensors = BTreeMap::new();
        tensors.insert(
            "head.w1".to_owned(),
            TensorData::from_f64(vec![4, 4], &[1.0; 16], dtype).unwrap(),
        );
        tensors.insert(
            "head.w2".to_owned(),
            TensorData::from_f64(vec![3, 4], &[0.5; 12], dtype).unwrap(),
        );
        SafeTensorsArchive {
            metadata: BTreeMap::new(),
            tensors,
        }
    }

    #[test]
    fn store_safetensors_roundtrip_and_tamper_503() {
        let arch = sample_archive(TensorDtype::F32);
        let bytes = arch.encode_canonical().unwrap();
        let decoded = SafeTensorsArchive::decode_and_verify(&bytes).unwrap();
        assert_eq!(arch.compute_weight_id(), decoded.compute_weight_id());
        assert_eq!(
            decoded
                .metadata
                .get("frob.authorization/1")
                .map(String::as_str),
            Some(crate::safetensors::CANONICAL_NO_AUTH_JSON)
        );

        // Negative control 1: flip one payload byte -> FROB-REF-503 digest mismatch.
        let mut tampered = bytes.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 0x01;
        let err = SafeTensorsArchive::decode_and_verify(&tampered).unwrap_err();
        assert_eq!(err.refusal_code(), "FROB-REF-503");

        // Negative control 2: non-false authorization flag in header -> FROB-REF-503.
        let mut bad_auth_bytes = bytes;
        let hdr_len = u64::from_le_bytes(bad_auth_bytes[..8].try_into().unwrap()) as usize;
        let needle = br#"\"execution_authorized\":false"#;
        let repl = br#"\"execution_authorized\":true "#;
        assert_eq!(needle.len(), repl.len());
        let hdr = &mut bad_auth_bytes[8..8 + hdr_len];
        let pos = hdr
            .windows(needle.len())
            .position(|w| w == needle)
            .expect("canonical header must embed frob.authorization/1");
        hdr[pos..pos + repl.len()].copy_from_slice(repl);
        let err2 = SafeTensorsArchive::decode_and_verify(&bad_auth_bytes).unwrap_err();
        assert_eq!(err2.refusal_code(), "FROB-REF-503");
    }

    #[test]
    fn bridge_stride_fixture_reads_element_3_not_12() {
        // BD-036 known answer: 2x2 f32 buffer with byte strides (8, 4) -> element strides (2, 1).
        let backing: Vec<f32> = (0..16).map(|i| i as f32).collect();
        let bs = ByteStrides::new(vec![2, 2], vec![8, 4], 4, 0).unwrap();
        let es = bs.to_element_strides().unwrap();
        assert_eq!(es.elem_strides(), &[2, 1]);
        assert_eq!(es.flat_index(&[1, 1]).unwrap(), 3);
        let conv = bs
            .convert_buffer(&backing, NegativeStridePolicy::RefuseZeroCopy)
            .unwrap();
        assert!(!conv.materialized_copy);
        assert_eq!(conv.data[conv.strides.flat_index(&[1, 1]).unwrap()], 3.0);

        // Negative stride fixture: origin 4 bytes, strides (8, -4) -> elements (1, 0, 3, 2).
        let neg = ByteStrides::new(vec![2, 2], vec![8, -4], 4, 4).unwrap();
        assert!(
            neg.convert_buffer(&backing, NegativeStridePolicy::RefuseZeroCopy)
                .is_err()
        );
        let mat = neg
            .convert_buffer(&backing, NegativeStridePolicy::MaterializeCopy)
            .unwrap();
        assert!(mat.materialized_copy);
        assert_eq!(mat.data, vec![1.0, 0.0, 3.0, 2.0]);
    }

    #[test]
    fn ulp_guard_catches_bf16_underflow_504() {
        // Hand known answer: bf16 ULP at 1.0 is 2^-7 = 0.0078125; delta 1e-4 rounds to 0 -> FROB-REF-504.
        let err =
            check_ulp_fidelity("w", &[1.0, 1.0], &[1e-4, 1e-4], TensorDtype::Bf16).unwrap_err();
        assert_eq!(err.refusal_code(), "FROB-REF-504");

        // Delta of 2 * ULP = 0.015625 retains 100% Frobenius norm.
        let ok = check_ulp_fidelity("w", &[1.0, 1.0], &[0.015625, -0.015625], TensorDtype::Bf16)
            .unwrap();
        assert!((ok.retained_ratio - 1.0).abs() < 1e-12);
    }

    #[test]
    fn tikhonov_projector_hand_known_answer_and_incremental_anchor() {
        // Hand known answer: C_0 = diag(4, 0), lambda = 1 -> P_lambda = diag(1/5, 1).
        let cov = Matrix::from_vec(2, 2, vec![4.0, 0.0, 0.0, 0.0]).unwrap();
        let p = TikhonovProjector::from_covariance(&cov, 1.0, 1e-12).unwrap();
        assert!((p.matrix.get(0, 0) - 0.2).abs() < 1e-12);
        assert!((p.matrix.get(1, 1) - 1.0).abs() < 1e-12);
        assert!(p.matrix.get(0, 1).abs() < 1e-12);

        // Hard null-space at lambda = 0 -> diag(0, 1).
        let p0 = TikhonovProjector::from_covariance(&cov, 0.0, 1e-12).unwrap();
        assert!(p0.matrix.get(0, 0).abs() < 1e-12);
        assert!((p0.matrix.get(1, 1) - 1.0).abs() < 1e-12);

        // Incremental anchor bank protects Patch 1's repaired direction from Patch 2.
        let mut bank = AnchorBank::new(2);
        bank.push_batch("nominal", &[vec![2.0, 0.0]]).unwrap();
        bank.push_batch("patch1_mcw", &[vec![0.0, 2.0]]).unwrap();
        let p_inc = TikhonovProjector::from_anchor_bank(&bank, 1e-4, 1e-12).unwrap();
        let delta = Matrix::from_vec(1, 2, vec![1.0, 1.0]).unwrap();
        let (safe, leak) = p_inc.project_and_check(&delta, &bank, 1e-2).unwrap();
        assert!(leak < 1e-3);
        assert!(safe.frobenius_norm() < 1e-3);

        // Negative control: large lambda leaks > 0.01 -> FROB-REF-505.
        let p_loose = TikhonovProjector::from_anchor_bank(&bank, 100.0, 1e-12).unwrap();
        let err = p_loose.project_and_check(&delta, &bank, 0.01).unwrap_err();
        assert_eq!(err.refusal_code(), "FROB-REF-505");
    }

    #[test]
    fn dual_symmetry_exact_c2_and_procrustes_509_and_output_antisym() {
        // Exact Ackermann C2 mirror group (input [lat_err, speed], output [steer, throttle, brake]).
        let group = ackermann_c2_group(&[-1.0, 1.0], &[-1.0, 1.0, 1.0]);
        let asymmetric_delta = Matrix::from_vec(
            3,
            2,
            vec![
                0.5, 0.3, // steer depends on speed (breaks C2!)
                0.2, 0.4, // throttle depends on lat_err (breaks C2!)
                -0.1, 0.6,
            ],
        )
        .unwrap();
        let (sym, defect) =
            apply_symmetry_projection(&asymmetric_delta, &SymmetryMode::ExactGroup(group)).unwrap();
        assert!(defect < 1e-12);
        // Equivariance zeros out steer-from-speed and throttle/brake-from-lat_err!
        assert!((sym.get(0, 0) - 0.5).abs() < 1e-12);
        assert!(sym.get(0, 1).abs() < 1e-12);
        assert!(sym.get(1, 0).abs() < 1e-12);
        assert!((sym.get(1, 1) - 0.4).abs() < 1e-12);

        // Empirical Procrustes recovers exact planted orthogonal reflection R = diag(-1, 1, -1).
        let z = Matrix::from_vec(
            4,
            3,
            vec![
                1.0, 2.0, 0.5, -1.5, 0.4, 2.0, 0.7, -1.2, -0.3, 2.1, 0.8, -1.7,
            ],
        )
        .unwrap();
        let z_flip_exact = Matrix::from_vec(
            4,
            3,
            vec![
                -1.0, 2.0, -0.5, 1.5, 0.4, -2.0, -0.7, -1.2, 0.3, -2.1, 0.8, 1.7,
            ],
        )
        .unwrap();
        let inter = fit_procrustes_intertwiner(&z, &z_flip_exact).unwrap();
        assert!(inter.equivariance_defect < 1e-12);
        assert!(inter.involution_defect < 1e-12);

        // Corrupted non-equivariant visual backbone -> FROB-REF-509!
        let z_flip_bad = Matrix::from_vec(
            4,
            3,
            vec![
                0.2, -0.9, 1.4, 0.3, 2.1, 0.1, -1.8, 0.5, 1.1, 0.4, -0.7, 0.9,
            ],
        )
        .unwrap();
        let bad_inter = fit_procrustes_intertwiner(&z, &z_flip_bad).unwrap();
        assert!(bad_inter.equivariance_defect > 0.2);
        let rho_out =
            Matrix::from_vec(3, 3, vec![-1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]).unwrap();
        let delta3 = Matrix::from_vec(3, 3, vec![0.1; 9]).unwrap();
        let err = apply_symmetry_projection(
            &delta3,
            &SymmetryMode::EmpiricalProcrustes {
                intertwiner: bad_inter,
                rho_out_flip: rho_out.clone(),
                max_defect: 0.05,
            },
        )
        .unwrap_err();
        assert_eq!(err.refusal_code(), "FROB-REF-509");

        // OutputReynolds restores exact C2 equivariance (< 1e-14) on any arbitrary outputs.
        let s1 = eval_output_reynolds(&[0.4, 0.2, 0.6], &[-0.2, 0.3, 0.5], &rho_out).unwrap();
        let s2 = eval_output_reynolds(&[-0.2, 0.3, 0.5], &[0.4, 0.2, 0.6], &rho_out).unwrap();
        assert!((s1[0] + s2[0]).abs() < 1e-14);
        assert!((s1[1] - s2[1]).abs() < 1e-14);
        assert!((s1[2] - s2[2]).abs() < 1e-14);
    }

    #[test]
    fn xray_jacobian_agent_brief_and_stratified_dormancy_507() {
        let head = MlpHead {
            layers: vec![
                DenseLayer {
                    name: "h1".to_owned(),
                    weight: Matrix::from_vec(2, 2, vec![1.2, -0.4, 0.3, 0.9]).unwrap(),
                    bias: vec![0.1, -0.2],
                    activation: Activation::Tanh,
                },
                DenseLayer {
                    name: "out".to_owned(),
                    weight: Matrix::from_vec(2, 2, vec![0.7, 0.5, -0.6, 1.1]).unwrap(),
                    bias: vec![0.0, 0.05],
                    activation: Activation::Linear,
                },
            ],
        };
        let x0 = [0.5, -0.3];
        let jac = head.input_output_jacobian(&x0).unwrap();
        // Verify exact analytical Jacobian against central finite differences (< 1e-7).
        let h = 1e-6;
        for j in 0..2 {
            let mut xp = x0;
            let mut xm = x0;
            xp[j] += h;
            xm[j] -= h;
            let fp = head.forward(&xp).unwrap();
            let fm = head.forward(&xm).unwrap();
            for i in 0..2 {
                let fd = (fp[i] - fm[i]) / (2.0 * h);
                assert!((jac.get(i, j) - fd).abs() < 1e-7);
            }
        }

        // Stratified dormancy: neuron #1 silent in day, active in night -> MUST NOT be safe_dormant!
        let mut strata = BTreeMap::new();
        strata.insert(
            "day".to_owned(),
            vec![vec![0.5, 0.0, 0.0], vec![0.3, 0.0, 0.0]],
        );
        strata.insert(
            "night".to_owned(),
            vec![vec![0.4, 1.8, 0.0], vec![0.2, 0.9, 0.0]],
        );
        let wid = sample_archive(TensorDtype::F32).compute_weight_id();
        let receipt = scan_stratified_dormancy(wid.clone(), "head.w1", &strata, 1e-4).unwrap();
        assert_eq!(receipt.safe_dormant_indices, vec![2]);
        assert!(receipt.verify_neurons(&wid, "head.w1", &[2]).is_ok());
        let err = receipt.verify_neurons(&wid, "head.w1", &[1]).unwrap_err();
        assert_eq!(err.refusal_code(), "FROB-REF-507");

        // X-Ray brief <= 4096 bytes.
        let fail = Matrix::from_vec(2, 2, vec![5.0, 0.0, 0.0, 2.0]).unwrap();
        let pass = Matrix::zeros(2, 2);
        let xr = compute_xray(
            wid,
            &fail,
            &pass,
            Some(&head),
            1e-3,
            TensorDtype::F32,
            Some(&receipt),
        )
        .unwrap();
        assert!((xr.singular_values[0] - 5.0).abs() < 1e-11);
        assert!((xr.singular_values[1] - 2.0).abs() < 1e-11);
        let brief = xr.to_agent_brief_json().unwrap();
        assert!(brief.len() <= MAX_AGENT_BRIEF_BYTES);
        assert!(brief.contains("\"execution_authorized\":false"));
    }

    #[test]
    fn analytical_physics_compilers_known_answers_exact() {
        // 1. Torque-thermal barrier: exact midpoint 0.5 * tau_max.
        let therm = AnalyticalModuleKind::TorqueThermalBarrier {
            t_warn: 60.0,
            t_max: 100.0,
            tau_max: 40.0,
        }
        .compile()
        .unwrap();
        assert!((therm.head.forward(&[50.0]).unwrap()[0] - 40.0).abs() < 1e-12);
        assert!((therm.head.forward(&[80.0]).unwrap()[0] - 20.0).abs() < 1e-12);
        assert!(therm.head.forward(&[120.0]).unwrap()[0].abs() < 1e-12);

        // 2. Ackermann steer-rate limiter (KA-266: delta_max = 35 deg = 0.610865238 rad).
        let delta_max = 35.0_f64.to_radians();
        let ack = AnalyticalModuleKind::AckermannSteerRate {
            wheelbase_m: 0.50,
            delta_max_rad: delta_max,
            rate_max_rad_s: 2.0,
            dt_s: 0.1,
        }
        .compile()
        .unwrap();
        // Rate step limit = 0.2 rad: prev = 0.0, cmd = 0.5 -> clamped to 0.2 exact!
        assert!((ack.head.forward(&[0.5, 0.0]).unwrap()[0] - 0.2).abs() < 1e-12);
        // Saturation limit: prev = 0.55, cmd = 0.70 -> rate allows 0.70, angle clamps to delta_max exact!
        assert!((ack.head.forward(&[0.70, 0.55]).unwrap()[0] - delta_max).abs() < 1e-12);

        // 3. Friction circle: output norm strictly <= mu * g everywhere.
        let mu = 0.25;
        let g = 9.80665;
        for deg in (0..360).step_by(15) {
            let rad = (deg as f64).to_radians();
            let (ax, ay) = apply_friction_circle_barrier(
                3.0 * mu * g * rad.cos(),
                3.0 * mu * g * rad.sin(),
                mu,
                g,
            );
            assert!((ax * ax + ay * ay).sqrt() <= mu * g + 1e-12);
        }

        // 4. Stopping distance PWL compiler within certified bound.
        let stop = AnalyticalModuleKind::StoppingDistance {
            a_max_mps2: 8.0,
            d_min_m: 10.0,
            v_knots: vec![0.0, 2.0, 4.0, 6.0, 8.0, 10.0, 12.0, 15.0],
        }
        .compile()
        .unwrap();
        let out_10 = stop.head.forward(&[10.0]).unwrap()[0]; // exact 100 / 20 = 5.0
        assert!((out_10 - 5.0).abs() <= stop.max_pwl_error_bound + 1e-12);
        let out_20 = stop.head.forward(&[20.0]).unwrap()[0]; // saturated at 8.0
        assert!((out_20 - 8.0).abs() < 1e-12);
    }

    #[test]
    fn cosmetic_twin_508_kill_510_compose_506_and_bisect_16() {
        // Cosmetic-twin filter refuses spurious texture trigger (508).
        let fail_twins = vec![vec![1.0, 1.0], vec![1.0, -1.0]]; // dim 0 = physics, dim 1 = texture!
        let safe_twins = vec![vec![0.0, 1.0], vec![0.0, -1.0]];
        let err508 =
            check_cosmetic_twin_invariance(&[0.0, 1.0], 0.5, &fail_twins, &safe_twins, 0.1)
                .unwrap_err();
        assert_eq!(err508.refusal_code(), "FROB-REF-508");
        assert!(
            check_cosmetic_twin_invariance(&[1.0, 0.0], 0.5, &fail_twins, &safe_twins, 0.1).is_ok()
        );

        // KILL-WSP-BRICK refuses direct backbone edit (510), admits SafeResidualSlot.
        let arch = sample_archive(TensorDtype::F32);
        let op_rank = SurgicalOperator::RankKCausalEdit {
            tensor: "head.w1".to_owned(),
            u: Matrix::from_vec(4, 1, vec![1.0, 0.0, 0.0, 0.0]).unwrap(),
            sigma: vec![0.1],
            v: Matrix::from_vec(4, 1, vec![0.0, 1.0, 0.0, 0.0]).unwrap(),
        };
        let kill_ctx = PatchContext {
            target_scope: EditTargetScope::Backbone,
            kill_wsp_brick_active: true,
            anchor_bank: None,
            tikhonov_lambda: 1e-3,
            max_anchor_leakage: 0.05,
            symmetry: None,
            dormancy_receipt: None,
            cosmetic_failure_twins: None,
            physical_safe_twins: None,
            min_cosmetic_margin: 0.05,
        };
        let err510 = apply_surgical_patch(&arch, &op_rank, &kill_ctx).unwrap_err();
        assert_eq!(err510.refusal_code(), "FROB-REF-510");

        let op_slot = SurgicalOperator::SafeResidualSlot {
            slot_name: "wet_brake".to_owned(),
            trigger_weights: Matrix::from_vec(1, 4, vec![1.0, 0.0, 0.0, 0.0]).unwrap(),
            trigger_biases: vec![-2.0],
            action_deltas: Matrix::from_vec(3, 1, vec![0.0, 0.0, 0.5]).unwrap(),
        };
        assert!(apply_surgical_patch(&arch, &op_slot, &kill_ctx).is_ok());

        // Compose: colliding patches -> FROB-REF-506; orthogonal patches -> ok.
        let ok_ctx = PatchContext {
            target_scope: EditTargetScope::ActionHead,
            kill_wsp_brick_active: false,
            anchor_bank: None,
            tikhonov_lambda: 1e-3,
            max_anchor_leakage: 0.05,
            symmetry: None,
            dormancy_receipt: None,
            cosmetic_failure_twins: None,
            physical_safe_twins: None,
            min_cosmetic_margin: 0.05,
        };
        let (_, p1) = apply_surgical_patch(&arch, &op_rank, &ok_ctx).unwrap();
        let (_, p2) = apply_surgical_patch(&arch, &op_rank, &ok_ctx).unwrap();
        let err506 = compose_patches(&arch, &[p1.clone(), p2], 0.5).unwrap_err();
        assert_eq!(err506.refusal_code(), "FROB-REF-506");

        // Bisect over 16 disjoint patches where patch #11 injects a huge negative poison -> found in <= 5 evals!
        let mut big_tensors = BTreeMap::new();
        big_tensors.insert(
            "w".to_owned(),
            TensorData::from_f64(vec![16, 1], &[1.0; 16], TensorDtype::F32).unwrap(),
        );
        let big_arch = SafeTensorsArchive {
            metadata: BTreeMap::new(),
            tensors: big_tensors,
        };
        let mut stack = Vec::new();
        for i in 0..16 {
            let mut u_vec = vec![0.0; 16];
            u_vec[i] = 1.0;
            let op_i = SurgicalOperator::RankKCausalEdit {
                tensor: "w".to_owned(),
                u: Matrix::from_vec(16, 1, u_vec).unwrap(),
                sigma: vec![if i == 11 { -10.0 } else { 0.01 }],
                v: Matrix::from_vec(1, 1, vec![1.0]).unwrap(),
            };
            let (_, pi) = apply_surgical_patch(&big_arch, &op_i, &ok_ctx).unwrap();
            stack.push(pi);
        }
        let bis = bisect_patches(&big_arch, &stack, |cand| {
            cand.tensors["w"]
                .to_f64_vec()
                .unwrap()
                .iter()
                .all(|&v| v > 0.0)
        })
        .unwrap();
        assert_eq!(bis.offending_index, Some(11));
        assert!(bis.evaluations <= 6); // <= 5 binary steps + 1 excision check
        assert!(bis.excision_restores_pass);
    }

    #[test]
    fn svd_and_ridge_hand_known_answer() {
        // Z = diag(2, 1), y = [4, 1], alpha = 1 -> w = [8/5, 1/2].
        let z = Matrix::from_vec(2, 2, vec![2.0, 0.0, 0.0, 1.0]).unwrap();
        let svd = thin_svd(&z).unwrap();
        assert!((svd.s[0] - 2.0).abs() < 1e-12);
        assert!((svd.s[1] - 1.0).abs() < 1e-12);
        let w = ridge_solve_svd(&z, &[4.0, 1.0], 1.0).unwrap();
        assert!((w[0] - 1.6).abs() < 1e-12);
        assert!((w[1] - 0.5).abs() < 1e-12);
    }

    #[test]
    fn ackermann_wsp_surgery_under_0_1_pct_preserves_20_nominal_and_fixes_4_edges() {
        // Standalone M0 Ackermann benchmark (UWSP-03): ~65,536-param baseline checkpoint +
        // surgical SafeResidualSlot (< 0.1% params) fixing wet-patch braking & left/right split-mu skids
        // with exact C2 symmetry and 0.0 deviation on 20/20 nominal dry-asphalt episodes!
        let mut tensors = BTreeMap::new();
        tensors.insert(
            "backbone_head.fc1".to_owned(),
            TensorData::from_f64(vec![256, 256], &[0.01; 65536], TensorDtype::F32).unwrap(),
        );
        let base = SafeTensorsArchive {
            metadata: BTreeMap::new(),
            tensors,
        };
        // Features: [v_mps, d_clear_m, yaw_slip_rad_s, wet_indicator] (nominal dry has wet_indicator = 0.0)
        let mut bank = AnchorBank::new(4);
        let nominal_states: Vec<Vec<f64>> = (0..20)
            .map(|i| {
                vec![
                    5.0 + 0.5 * (i as f64),
                    30.0,
                    0.02 * ((i % 3) as f64 - 1.0),
                    0.0,
                ]
            })
            .collect();
        bank.push_batch("nominal_dry_20", &nominal_states).unwrap();

        // Symmetrized SafeResidualSlot (2 hidden neurons: left-skid & mirrored right-skid + wet brake = 16 params = 0.024%!)
        let op = SurgicalOperator::SafeResidualSlot {
            slot_name: "ackermann_wet_c2".to_owned(),
            trigger_weights: Matrix::from_vec(
                3,
                4,
                vec![
                    0.0, 0.0, 0.0, 1.0, // wet-patch brake trigger (C2 even)
                    0.0, 0.0, 1.0, 1.0, // left-skid wet trigger
                    0.0, 0.0, -1.0, 1.0, // mirrored right-skid wet trigger
                ],
            )
            .unwrap(),
            trigger_biases: vec![-0.5, -1.2, -1.2],
            action_deltas: Matrix::from_vec(
                3,
                3,
                vec![
                    0.0, -0.35, 0.35, // steer: odd under C2 (left/right exact opposite!)
                    0.0, 0.0, 0.0, // throttle
                    0.8, 0.2, 0.2, // brake: even under C2
                ],
            )
            .unwrap(),
        };

        let ctx = PatchContext {
            target_scope: EditTargetScope::ResidualSubHead,
            kill_wsp_brick_active: false,
            anchor_bank: Some(&bank),
            tikhonov_lambda: 1e-3,
            max_anchor_leakage: 1e-6,
            symmetry: None,
            dormancy_receipt: None,
            cosmetic_failure_twins: None,
            physical_safe_twins: None,
            min_cosmetic_margin: 0.05,
        };
        let (patched, patch) = apply_surgical_patch(&base, &op, &ctx).unwrap();
        let diff = diff_checkpoints(&base, &patched).unwrap();

        // Verify < 0.1% params modified (24 / 65560 = 0.0366%), zero nominal leakage, exact C2 symmetry!
        assert!(
            patch.modified_fraction() < 0.001,
            "edited {}",
            patch.modified_fraction()
        );
        assert!(diff.modified_fraction < 0.001);
        assert_eq!(patch.max_anchor_leakage, 0.0);

        // Verify patched residual fires symmetrically on left-skid vs mirrored right-skid!
        let eval_slot = |z: &[f64]| -> Vec<f64> {
            let tw = Matrix::from_vec(
                3,
                4,
                patched.tensors["residual_slot.ackermann_wet_c2.trigger_weight"]
                    .to_f64_vec()
                    .unwrap(),
            )
            .unwrap();
            let tb = patched.tensors["residual_slot.ackermann_wet_c2.trigger_bias"]
                .to_f64_vec()
                .unwrap();
            let ad = Matrix::from_vec(
                3,
                3,
                patched.tensors["residual_slot.ackermann_wet_c2.action_delta"]
                    .to_f64_vec()
                    .unwrap(),
            )
            .unwrap();
            let hid: Vec<f64> = tw
                .mul_vec(z)
                .unwrap()
                .iter()
                .zip(&tb)
                .map(|(p, b)| (p + b).max(0.0))
                .collect();
            ad.mul_vec(&hid).unwrap()
        };
        // 20/20 nominal dry states -> exact 0.0 delta!
        for z in &nominal_states {
            assert_eq!(eval_slot(z), vec![0.0, 0.0, 0.0]);
        }
        // Wet-patch brake + left-skid + mirrored right-skid:
        let wet_brake = eval_slot(&[15.0, 12.0, 0.0, 1.0]);
        assert!(wet_brake[2] > 0.35 && wet_brake[0].abs() < 1e-12);
        let left_skid = eval_slot(&[12.0, 20.0, 0.6, 1.0]);
        let right_skid = eval_slot(&[12.0, 20.0, -0.6, 1.0]);
        assert!(left_skid[0] < -0.1);
        assert!((left_skid[0] + right_skid[0]).abs() < 1e-6); // exact C2 steering anti-symmetry!
        assert!((left_skid[2] - right_skid[2]).abs() < 1e-6); // exact C2 brake symmetry!
    }

    #[test]
    fn safetensors_uppercase_names_overlap_overflow_and_header_cap_regressions() {
        // 1. Tensor names sorting before "__metadata__" (digits & uppercase ASCII) roundtrip cleanly.
        let mut tensors = BTreeMap::new();
        tensors.insert(
            "0.bias".to_owned(),
            TensorData::from_f64(vec![2], &[1.0, -2.0], TensorDtype::F32).unwrap(),
        );
        tensors.insert(
            "Encoder.w1".to_owned(),
            TensorData::from_f64(vec![2, 2], &[0.5, 1.5, -0.5, 2.0], TensorDtype::F32).unwrap(),
        );
        tensors.insert(
            "z_tail".to_owned(),
            TensorData::from_f64(vec![1], &[3.0], TensorDtype::F32).unwrap(),
        );
        let arch = SafeTensorsArchive {
            metadata: BTreeMap::new(),
            tensors,
        };
        let encoded = arch.encode_canonical().unwrap();
        let decoded = SafeTensorsArchive::decode_and_verify(&encoded).unwrap();
        assert_eq!(decoded.compute_weight_id(), arch.compute_weight_id());
        assert_eq!(decoded.tensors.len(), 3);

        // 2. Overlapping data_offsets refused with FROB-REF-503.
        let overlap_hdr = br#"{"a":{"data_offsets":[0,8],"dtype":"F32","shape":[2]},"b":{"data_offsets":[4,12],"dtype":"F32","shape":[2]}}"#;
        let mut overlap_bytes = Vec::new();
        overlap_bytes.extend_from_slice(&(overlap_hdr.len() as u64).to_le_bytes());
        overlap_bytes.extend_from_slice(overlap_hdr);
        overlap_bytes.extend_from_slice(&[0u8; 12]);
        assert_eq!(
            SafeTensorsArchive::decode_and_verify(&overlap_bytes)
                .unwrap_err()
                .refusal_code(),
            "FROB-REF-503"
        );

        // 3. Shape product overflow refused cleanly without panicking.
        let overflow_hdr =
            br#"{"a":{"data_offsets":[0,0],"dtype":"F64","shape":[1000000000000,1000000000000]}}"#;
        let mut overflow_bytes = Vec::new();
        overflow_bytes.extend_from_slice(&(overflow_hdr.len() as u64).to_le_bytes());
        overflow_bytes.extend_from_slice(overflow_hdr);
        assert_eq!(
            SafeTensorsArchive::decode_and_verify(&overflow_bytes)
                .unwrap_err()
                .refusal_code(),
            "FROB-REF-503"
        );

        // 4. Oversized header_len refused before parsing.
        let huge_hdr_len = (crate::safetensors::MAX_SAFETENSORS_HEADER_BYTES as u64) + 1;
        let mut cap_bytes = Vec::new();
        cap_bytes.extend_from_slice(&huge_hdr_len.to_le_bytes());
        assert_eq!(
            SafeTensorsArchive::decode_and_verify(&cap_bytes)
                .unwrap_err()
                .refusal_code(),
            "FROB-REF-503"
        );
    }

    #[test]
    fn output_reynolds_projection_equivariance_idempotence_and_bias_cancellation() {
        let rho_out =
            Matrix::from_vec(3, 3, vec![-1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]).unwrap();
        let f_i = [0.35, 0.20, 0.60];
        let f_gi = [-0.15, 0.30, 0.50];

        // 1. Equivariance: f_sym(gI) == rho * f_sym(I).
        let s_i = eval_output_reynolds(&f_i, &f_gi, &rho_out).unwrap();
        let s_gi = eval_output_reynolds(&f_gi, &f_i, &rho_out).unwrap();
        let rho_si = rho_out.mul_vec(&s_i).unwrap();
        for (a, b) in s_gi.iter().zip(rho_si.iter()) {
            assert!((a - b).abs() < 1e-14);
        }

        // 2. Idempotence: P(P(f))(I) == P(f)(I).
        let p2 = eval_output_reynolds(&s_i, &s_gi, &rho_out).unwrap();
        for (a, b) in p2.iter().zip(s_i.iter()) {
            assert!((a - b).abs() < 1e-14);
        }

        // 3. Constant steering bias (same bias on I and gI) cancels to 0.
        let bias = [0.25, 0.0, 0.0];
        let cancelled = eval_output_reynolds(&bias, &bias, &rho_out).unwrap();
        assert!(cancelled[0].abs() < 1e-14);

        // 4. Non-square rho_out refused instead of silently truncating.
        let bad_rho = Matrix::from_vec(3, 1, vec![-1.0, 1.0, 1.0]).unwrap();
        assert!(eval_output_reynolds(&f_i, &f_gi, &bad_rho).is_err());
    }

    #[test]
    fn symmetry_509_precedence_checks_all_five_reasons() {
        let admissible = ChannelDeclaration {
            name: "yaw_rate".to_owned(),
            chirality: ChannelChirality::Admissible,
            relabeled_by_rho: true,
        };
        let chiral = ChannelDeclaration {
            name: "cam_front_rgb".to_owned(),
            chirality: ChannelChirality::Chiral,
            relabeled_by_rho: false,
        };
        let undeclared = ChannelDeclaration {
            name: "cam_front_feat".to_owned(),
            chirality: ChannelChirality::Undeclared,
            relabeled_by_rho: false,
        };

        // Precedence: chiral-channel beats defect-over-tolerance even when defect is huge.
        let err = check_symmetry_admissibility(&SymmetryAdmissibility {
            channels: vec![admissible.clone(), chiral.clone()],
            signed_representation: true,
            relu_hidden_layer: true,
            procrustes_fit_pairs: Some((2, 16)),
            held_out_defect: Some((0.95, 0.10)),
        })
        .unwrap_err();
        assert_eq!(err.refusal_code(), "FROB-REF-509");
        assert!(matches!(
            err,
            WeightsError::SymmetrizationUnsupported {
                reason: "chiral-channel",
                ref pointer,
                ..
            } if pointer == "/symmetry/channels/cam_front_rgb"
        ));

        // 1. undeclared-channel beats chiral-channel.
        let err1 = check_symmetry_admissibility(&SymmetryAdmissibility {
            channels: vec![chiral, undeclared],
            signed_representation: false,
            relu_hidden_layer: false,
            procrustes_fit_pairs: None,
            held_out_defect: None,
        })
        .unwrap_err();
        assert!(matches!(
            err1,
            WeightsError::SymmetrizationUnsupported {
                reason: "undeclared-channel",
                ..
            }
        ));

        // 3. signed-representation-on-relu-layer.
        let err3 = check_symmetry_admissibility(&SymmetryAdmissibility {
            channels: vec![admissible.clone()],
            signed_representation: true,
            relu_hidden_layer: true,
            procrustes_fit_pairs: Some((2, 16)),
            held_out_defect: Some((0.9, 0.1)),
        })
        .unwrap_err();
        assert!(matches!(
            err3,
            WeightsError::SymmetrizationUnsupported {
                reason: "signed-representation-on-relu-layer",
                ..
            }
        ));

        // 4. underdetermined.
        let err4 = check_symmetry_admissibility(&SymmetryAdmissibility {
            channels: vec![admissible.clone()],
            signed_representation: false,
            relu_hidden_layer: false,
            procrustes_fit_pairs: Some((4, 16)),
            held_out_defect: Some((0.9, 0.1)),
        })
        .unwrap_err();
        assert!(matches!(
            err4,
            WeightsError::SymmetrizationUnsupported {
                reason: "underdetermined",
                ..
            }
        ));

        // 5. defect-over-tolerance.
        let err5 = check_symmetry_admissibility(&SymmetryAdmissibility {
            channels: vec![admissible.clone()],
            signed_representation: false,
            relu_hidden_layer: false,
            procrustes_fit_pairs: Some((32, 8)),
            held_out_defect: Some((0.87, 0.10)),
        })
        .unwrap_err();
        assert!(matches!(
            err5,
            WeightsError::SymmetrizationUnsupported {
                reason: "defect-over-tolerance",
                ..
            }
        ));

        // Passing case.
        assert!(
            check_symmetry_admissibility(&SymmetryAdmissibility {
                channels: vec![admissible],
                signed_representation: false,
                relu_hidden_layer: false,
                procrustes_fit_pairs: Some((32, 8)),
                held_out_defect: Some((0.03, 0.10)),
            })
            .is_ok()
        );
    }

    #[test]
    fn ulp_f16_overflow_scalar_stride_oob_and_nan_guards() {
        // f16 overflow (max 65504) must return NonFinite, never pass with Inf/NaN retained_ratio.
        let err = check_ulp_fidelity("w", &[65500.0], &[100.0], TensorDtype::F16).unwrap_err();
        assert!(matches!(err, WeightsError::NonFinite { .. }));

        // 0-rank scalar with empty backing must fail bounds check.
        let scalar = ByteStrides::new(vec![], vec![], 4, 0).unwrap();
        let empty: [f32; 0] = [];
        assert!(
            scalar
                .convert_buffer(&empty, NegativeStridePolicy::RefuseZeroCopy)
                .is_err()
        );
        assert!(
            scalar
                .convert_buffer(&[42.0_f32], NegativeStridePolicy::RefuseZeroCopy)
                .is_ok()
        );

        // NaN max_leakage must not bypass FROB-REF-505.
        let mut bank = AnchorBank::new(2);
        bank.push_batch("nom", &[vec![1.0, 0.0]]).unwrap();
        let proj = TikhonovProjector::from_anchor_bank(&bank, 1.0, 1e-12).unwrap();
        let delta = Matrix::from_vec(1, 2, vec![1.0, 0.0]).unwrap();
        assert!(proj.project_and_check(&delta, &bank, f64::NAN).is_err());

        // Out-of-bounds NeuronSteerClamp refused cleanly.
        let arch = sample_archive(TensorDtype::F32);
        let ctx = PatchContext {
            target_scope: EditTargetScope::ActionHead,
            kill_wsp_brick_active: false,
            anchor_bank: None,
            tikhonov_lambda: 1e-3,
            max_anchor_leakage: 0.05,
            symmetry: None,
            dormancy_receipt: None,
            cosmetic_failure_twins: None,
            physical_safe_twins: None,
            min_cosmetic_margin: 0.05,
        };
        let bad_clamp = SurgicalOperator::NeuronSteerClamp {
            tensor: "head.w1".to_owned(),
            neuron_indices: vec![99],
            scale_factors: vec![0.5],
        };
        assert!(apply_surgical_patch(&arch, &bad_clamp, &ctx).is_err());
    }

    #[test]
    fn domain_hash_reader_matches_domain_hash_across_buffers() {
        let data: Vec<u8> = (0usize..150_003)
            .map(|i| (i.wrapping_mul(17) & 0xff) as u8)
            .collect();
        let expected = domain_hash_hex("frob.wm.file/1", &data);
        let mut cursor = std::io::Cursor::new(&data);
        let streamed = domain_hash_reader_hex("frob.wm.file/1", &mut cursor).unwrap();
        assert_eq!(streamed, expected);
    }
}
