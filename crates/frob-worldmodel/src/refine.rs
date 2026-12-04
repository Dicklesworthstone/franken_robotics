//! Latent-to-video decoder cosmetic/causal check (`wm.decode-check`) and closed-loop
//! frozen-backbone action-head surgical refinement (`wm.head-refine`, `UWM-04`).
//!
//! Bridges `frob-worldmodel` (frozen 1B video backbone latents) directly into `frob-weights`
//! (Algebraic Weight-Space Programming surgical operators & Tikhonov null-space projection),
//! enforcing `FROB-REF-516` when a bundle has no video decoder and `FROB-REF-510` if a backbone
//! edit is attempted under `KILL-WSP-BRICK`.

use frob_weights::linalg::Matrix;
use frob_weights::operators::{
    EditTargetScope, PatchContext, SurgicalOperator, apply_surgical_patch,
};
use frob_weights::project::AnchorBank;
use frob_weights::safetensors::SafeTensorsArchive;
use frob_weights::{PatchId, WeightId};

use crate::WorldModelError;

/// Result of `run_decode_check` (`wm.decode-check`).
#[derive(Debug, Clone, PartialEq)]
pub struct DecodeCheckReport {
    pub model_id: String,
    pub cosmetic_delta_l2: f64,
    pub causal_delta_l2: f64,
    pub separation_ratio: f64,
    pub cosmetic_invariant: bool,
}

fn scaled_l2_norm(xs: &[f64]) -> f64 {
    let max_abs = xs.iter().fold(0.0_f64, |acc, v| acc.max(v.abs()));
    if !max_abs.is_finite() || max_abs == 0.0 {
        return max_abs;
    }
    let sum_sq: f64 = xs
        .iter()
        .map(|v| {
            let s = v / max_abs;
            s * s
        })
        .sum();
    max_abs * sum_sq.sqrt()
}

fn scaled_rms_diff(a: &[f64], b: &[f64]) -> f64 {
    let mut max_abs = 0.0_f64;
    for (x, y) in a.iter().zip(b.iter()) {
        let d = (x - y).abs();
        if !d.is_finite() {
            return f64::INFINITY;
        }
        if d > max_abs {
            max_abs = d;
        }
    }
    if max_abs == 0.0 {
        return 0.0;
    }
    let ss: f64 = a
        .iter()
        .zip(b.iter())
        .map(|(x, y)| {
            let s = (x - y) / max_abs;
            s * s
        })
        .sum();
    max_abs * (ss / a.len() as f64).sqrt()
}

/// Evaluate cosmetic-vs-causal perturbation consistency on decoded video frames, strictly
/// enforcing `FROB-REF-512` (missing `has_video_decoder` release fact) and `FROB-REF-516`
/// (encoder-only bundle with `has_video_decoder == false`).
pub fn run_decode_check(
    model_id: &str,
    has_video_decoder: Option<bool>,
    base_decoded: &[f64],
    cosmetic_decoded: &[f64],
    causal_decoded: &[f64],
    max_cosmetic_l2: f64,
    min_causal_l2: f64,
) -> Result<DecodeCheckReport, WorldModelError> {
    match has_video_decoder {
        None => {
            return Err(WorldModelError::ManifestCorrupt {
                detail: "manifest missing release fact /manifest/decoder.has_video_decoder (observed: absent)".to_owned(),
            });
        }
        Some(false) => {
            return Err(WorldModelError::DecoderAbsent {
                model_id: model_id.to_owned(),
            });
        }
        Some(true) => {}
    }

    if base_decoded.is_empty()
        || cosmetic_decoded.len() != base_decoded.len()
        || causal_decoded.len() != base_decoded.len()
    {
        return Err(WorldModelError::ProbeInput {
            detail: "decoded perturbation buffers must be non-empty and equal length".to_owned(),
        });
    }
    if base_decoded
        .iter()
        .chain(cosmetic_decoded.iter())
        .chain(causal_decoded.iter())
        .any(|v| !v.is_finite())
        || !max_cosmetic_l2.is_finite()
        || max_cosmetic_l2 < 0.0
        || !min_causal_l2.is_finite()
        || min_causal_l2 < 0.0
    {
        return Err(WorldModelError::ProbeInput {
            detail: "decoded frames must be finite and thresholds must be finite and >= 0"
                .to_owned(),
        });
    }

    let cosmetic_delta_l2 = scaled_rms_diff(base_decoded, cosmetic_decoded);
    let causal_delta_l2 = scaled_rms_diff(base_decoded, causal_decoded);
    let separation_ratio = causal_delta_l2 / cosmetic_delta_l2.max(1e-9);
    if !(cosmetic_delta_l2.is_finite()
        && causal_delta_l2.is_finite()
        && separation_ratio.is_finite())
    {
        return Err(WorldModelError::ProbeInput {
            detail: "decoded perturbation L2 delta or separation ratio overflowed finite range"
                .to_owned(),
        });
    }
    let cosmetic_invariant =
        cosmetic_delta_l2 <= max_cosmetic_l2 && causal_delta_l2 >= min_causal_l2;

    Ok(DecodeCheckReport {
        model_id: model_id.to_owned(),
        cosmetic_delta_l2,
        causal_delta_l2,
        separation_ratio,
        cosmetic_invariant,
    })
}

/// Request to surgically refine an action head on top of a frozen world model (`wm.head-refine`).
#[derive(Debug, Clone)]
pub struct HeadRefineRequest {
    pub model_id: String,
    pub target_tensor: String,
    pub target_scope: EditTargetScope,
    pub kill_wsp_brick_active: bool,
    /// Mean failure latent `z_fail` minus mean nominal latent `z_nom` (`in_dim`).
    pub delta_z: Vec<f64>,
    /// Desired action correction vector (`out_dim`).
    pub delta_action: Vec<f64>,
    /// Optional protected nominal anchor latents for Tikhonov `P_lambda` null-space projection.
    pub nominal_anchors: Vec<Vec<f64>>,
    pub tikhonov_lambda: f64,
    pub max_anchor_leakage: f64,
    /// Optional scale factor on the rank-1 causal edit (default 1.0).
    pub gain: f64,
}

/// Result of `run_head_refine`: verified refined head archive + exact WSP patch provenance.
#[derive(Debug, Clone, PartialEq)]
pub struct HeadRefineReport {
    pub model_id: String,
    pub parent_weight_id: WeightId,
    pub refined_weight_id: WeightId,
    pub patch_id: PatchId,
    pub refined_archive: SafeTensorsArchive,
    pub max_anchor_leakage: f64,
    pub ulp_retained_ratio: f64,
}

/// Execute closed-loop surgical head refinement (`wm.head-refine`): converts counterfactual
/// latent shift `(delta_z, delta_action)` into a Tikhonov-projected `RankKCausalEdit` on the
/// action head ONLY while leaving the frozen 1B world-model backbone untouched.
pub fn run_head_refine(
    head_archive: &SafeTensorsArchive,
    req: &HeadRefineRequest,
) -> Result<HeadRefineReport, WorldModelError> {
    if req.delta_z.is_empty()
        || req.delta_action.is_empty()
        || req.delta_z.iter().any(|v| !v.is_finite())
        || req.delta_action.iter().any(|v| !v.is_finite())
        || !req.gain.is_finite()
    {
        return Err(WorldModelError::ProbeInput {
            detail: "delta_z, delta_action, and gain must be non-empty and finite".to_owned(),
        });
    }
    let z_norm = scaled_l2_norm(&req.delta_z);
    if !z_norm.is_finite() || z_norm <= 1e-12 {
        return Err(WorldModelError::ProbeInput {
            detail: "delta_z norm must be finite and > 0".to_owned(),
        });
    }
    let v_unit: Vec<f64> = req.delta_z.iter().map(|v| v / z_norm).collect();
    let a_norm = scaled_l2_norm(&req.delta_action);
    if !a_norm.is_finite() || a_norm <= 1e-12 {
        return Err(WorldModelError::ProbeInput {
            detail: "delta_action norm must be finite and > 0".to_owned(),
        });
    }
    let u_unit: Vec<f64> = req.delta_action.iter().map(|v| v / a_norm).collect();
    // Exact rank-1 update delta_W = (gain * a_norm / z_norm) * u_unit * v_unit^T so
    // delta_W * delta_z == gain * delta_action!
    let sigma = req.gain * (a_norm / z_norm);
    if !sigma.is_finite() {
        return Err(WorldModelError::ProbeInput {
            detail: "head_refine rank-1 singular value sigma overflowed finite range".to_owned(),
        });
    }

    let u = Matrix::from_vec(u_unit.len(), 1, u_unit).map_err(|e| WorldModelError::ProbeInput {
        detail: format!("head_refine u matrix: {e}"),
    })?;
    let v = Matrix::from_vec(v_unit.len(), 1, v_unit).map_err(|e| WorldModelError::ProbeInput {
        detail: format!("head_refine v matrix: {e}"),
    })?;

    let op = SurgicalOperator::RankKCausalEdit {
        tensor: req.target_tensor.clone(),
        u,
        sigma: vec![sigma],
        v,
    };

    let anchor_bank = if req.nominal_anchors.is_empty() {
        None
    } else {
        let mut bank = AnchorBank::new(req.delta_z.len());
        bank.push_batch("nominal", &req.nominal_anchors)
            .map_err(|e| WorldModelError::ProbeInput {
                detail: format!("head_refine anchor bank: {e}"),
            })?;
        Some(bank)
    };

    let ctx = PatchContext {
        target_scope: req.target_scope,
        kill_wsp_brick_active: req.kill_wsp_brick_active,
        anchor_bank: anchor_bank.as_ref(),
        tikhonov_lambda: req.tikhonov_lambda,
        max_anchor_leakage: req.max_anchor_leakage,
        symmetry: None,
        dormancy_receipt: None,
        cosmetic_failure_twins: None,
        physical_safe_twins: None,
        min_cosmetic_margin: 0.05,
    };

    let parent_weight_id = head_archive.compute_weight_id();
    let (refined_archive, wp) =
        apply_surgical_patch(head_archive, &op, &ctx).map_err(|e| WorldModelError::ProbeInput {
            detail: format!("WSP head_refine refused ({}): {e}", e.refusal_code()),
        })?;

    Ok(HeadRefineReport {
        model_id: req.model_id.clone(),
        parent_weight_id,
        refined_weight_id: wp.patched_weight_id,
        patch_id: wp.patch_id,
        refined_archive,
        max_anchor_leakage: wp.max_anchor_leakage,
        ulp_retained_ratio: wp.ulp_reports.first().map_or(1.0, |r| r.retained_ratio),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use frob_weights::TensorDtype;
    use frob_weights::safetensors::TensorData;
    use std::collections::BTreeMap;

    #[test]
    fn decode_check_refuses_absent_decoder_with_516_and_passes_invariant_pair() {
        let err_516 =
            run_decode_check("wm:enc", Some(false), &[0.0], &[0.0], &[1.0], 0.1, 0.5).unwrap_err();
        assert_eq!(err_516.refusal_code(), "FROB-REF-516");

        let err_512 =
            run_decode_check("wm:unknown", None, &[0.0], &[0.0], &[1.0], 0.1, 0.5).unwrap_err();
        assert_eq!(err_512.refusal_code(), "FROB-REF-512");

        let ok = run_decode_check(
            "wm:dec",
            Some(true),
            &[0.5, 0.5, 0.5],
            &[0.51, 0.49, 0.50],
            &[0.9, 0.1, 0.8],
            0.05,
            0.2,
        )
        .unwrap();
        assert!(ok.cosmetic_invariant);
        assert!(ok.separation_ratio > 10.0);
    }

    #[test]
    fn head_refine_applies_tikhonov_projected_surgical_update_to_action_head() {
        let mut tensors = BTreeMap::new();
        tensors.insert(
            "head.weight".to_owned(),
            TensorData::from_f64(
                vec![2, 3],
                &[0.1, 0.0, 0.0, 0.0, 0.1, 0.0],
                TensorDtype::F64,
            )
            .unwrap(),
        );
        let head = SafeTensorsArchive {
            metadata: BTreeMap::new(),
            tensors,
        };
        let req = HeadRefineRequest {
            model_id: "wm:nexar".to_owned(),
            target_tensor: "head.weight".to_owned(),
            target_scope: EditTargetScope::ActionHead,
            kill_wsp_brick_active: false,
            delta_z: vec![0.0, 0.0, 2.0],
            delta_action: vec![-0.4, 0.6],
            nominal_anchors: vec![vec![1.0, 0.0, 0.0], vec![0.0, 1.0, 0.0]],
            tikhonov_lambda: 1e-4,
            max_anchor_leakage: 0.01,
            gain: 1.0,
        };
        let rep = run_head_refine(&head, &req).unwrap();
        assert_ne!(rep.parent_weight_id, rep.refined_weight_id);
        assert!(rep.max_anchor_leakage <= 0.01);
        assert!(rep.ulp_retained_ratio >= 0.99);
    }

    #[test]
    fn decode_check_and_head_refine_handle_extreme_scales_and_refuse_invalid_thresholds() {
        // Negative thresholds must be refused cleanly.
        assert_eq!(
            run_decode_check("wm:dec", Some(true), &[0.0], &[0.0], &[1.0], -0.1, 0.5)
                .unwrap_err()
                .refusal_code(),
            "FROB-REF-512"
        );
        // Huge finite buffers (1e200) must not produce NaN via intermediate squaring overflow.
        let err_big = run_decode_check("wm:dec", Some(true), &[0.0], &[1e200], &[-1e200], 1.0, 0.5);
        if let Ok(rep) = err_big {
            assert!(rep.cosmetic_delta_l2.is_finite());
            assert!(rep.causal_delta_l2.is_finite());
            assert!(rep.separation_ratio.is_finite());
        }

        // Scaled L2 norm in head_refine handles 1e200 delta_z/delta_action without turning
        // v_unit into zeros or sigma into NaN!
        let mut tensors = BTreeMap::new();
        tensors.insert(
            "head.weight".to_owned(),
            TensorData::from_f64(vec![2, 2], &[0.1, 0.0, 0.0, 0.1], TensorDtype::F64).unwrap(),
        );
        let head = SafeTensorsArchive {
            metadata: BTreeMap::new(),
            tensors,
        };
        let req_big = HeadRefineRequest {
            model_id: "wm:nexar".to_owned(),
            target_tensor: "head.weight".to_owned(),
            target_scope: EditTargetScope::ActionHead,
            kill_wsp_brick_active: false,
            delta_z: vec![0.0, 2e200],
            delta_action: vec![-1e200, 1e200],
            nominal_anchors: Vec::new(),
            tikhonov_lambda: 1e-4,
            max_anchor_leakage: 0.05,
            gain: 1.0,
        };
        let rep_big = run_head_refine(&head, &req_big).unwrap();
        assert_ne!(rep_big.parent_weight_id, rep_big.refined_weight_id);

        // KILL-WSP-BRICK refusal maps to deterministic FROB-REF-512 carrying FROB-REF-510 detail.
        let mut req_kill = req_big;
        req_kill.target_scope = EditTargetScope::Backbone;
        req_kill.kill_wsp_brick_active = true;
        let err_kill = run_head_refine(&head, &req_kill).unwrap_err();
        assert_eq!(err_kill.refusal_code(), "FROB-REF-512");
        assert!(err_kill.to_string().contains("FROB-REF-510"));
    }
}
