//! Algebraic Weight-Space Programming verb handlers (`VERBS-weights`, `UWSP-01`..`UWSP-04`).
//!
//! Wires real, zero-mock `frob-weights` operations into `frob-verbs` dispatch for all nine
//! verbs (`weights.inspect`, `weights.diff`, `weights.xray`, `weights.dormant`, `weights.patch`,
//! `weights.compose`, `weights.bisect`, `weights.eval`, `weights.promote`).

// Handlers return frob-core's public `Refusal` envelope (248 bytes) unboxed, as frob-core does.
#![allow(clippy::result_large_err)]

#[path = "weights/paired.rs"]
mod paired;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;

use frob_core::evidence::{
    ClaimKind, ClaimProduct, DetClass, FlagSet, InputRef, RealityScope, Scope, TierMeet,
};
use frob_core::id::{Blake3, hash_blob};
use frob_core::refusal::{Repair, RetryPolicy};
use frob_weights::gauntlet::{
    AnchorObservation, BettingStep, DetectorReport, EVAL_RECEIPT_SCHEMA, ExactRational,
    GauntletEvalReport, GauntletRequest, PairedOutcome, StageVerdict, evaluate_gauntlet,
};
use frob_weights::linalg::Matrix;
use frob_weights::operators::{
    AnalyticalModuleKind, EditTargetScope, MAX_PATCH_MEMBERS, PatchContext, SurgicalOperator,
    WeightPatch, apply_surgical_patch, bisect_patches_with_bank, compose_patches_with_bank,
    max_pairwise_cosine_overlap,
};
use frob_weights::project::{
    AnchorBank, MirrorPairs, SymmetryMode, ackermann_c2_group, check_mirror_count,
    fit_mirror_intertwiner,
};
use frob_weights::safetensors::SafeTensorsArchive;
use frob_weights::store::{
    PromotionCommitRequest, PublishBoundary, atomic_write_regular_no_symlink,
    check_artifact_destination, commit_promotion_with_hook, create_patch_artifact,
    open_authoritative_bank,
};
use frob_weights::xray::{
    Activation, DenseLayer, DormancyReceipt, MlpHead, XrayTraces, scan_stratified_dormancy,
};
use frob_weights::{PatchId, TensorDtype, WeightId, WeightsError};

use crate::dispatch::{
    DispatchCx, HandlerContext, HandlerTable, Preflight, ProgressEmit, ResolvedRequest,
    in_process::{CheckedHandler, FnHandler},
};
use crate::envelope::{Cost, Envelope, EvidenceBlock, HandlerFault, JsonBody, RefusalFields, Tree};
use crate::operator::argument_fields;
use crate::weights_harness::{
    INTERIM_FAULT_BOUNDARY_ENV, INTERIM_GAUNTLET_ENV, INTERIM_GAUNTLET_VALUE, InterimFaultBoundary,
    WeightsGauntletMode, current_interim_fault_boundary, current_weights_gauntlet_mode,
};

pub(super) fn register(table: &mut HandlerTable) {
    table.register("weights.inspect", Arc::new(FnHandler(inspect)));
    table.register("weights.diff", Arc::new(FnHandler(diff)));
    table.register("weights.xray", Arc::new(CheckedHandler(prepare_xray)));
    table.register("weights.dormant", Arc::new(CheckedHandler(prepare_dormant)));
    table.register("weights.patch", Arc::new(FnHandler(patch)));
    table.register("weights.compose", Arc::new(FnHandler(compose)));
    table.register("weights.bisect", Arc::new(CheckedHandler(prepare_bisect)));
    if current_weights_gauntlet_mode() != WeightsGauntletMode::Unavailable {
        table.register("weights.eval", Arc::new(CheckedHandler(prepare_eval)));
        table.register("weights.promote", Arc::new(FnHandler(promote)));
    }
}

fn require_interim_gauntlet_harness(verb: &str) -> Result<(), HandlerFault> {
    match current_weights_gauntlet_mode() {
        WeightsGauntletMode::InterimHarness => Ok(()),
        WeightsGauntletMode::Unavailable => Err(HandlerFault::Refused {
            code: "FROB-REF-724".into(),
            fields: RefusalFields {
                message: format!(
                    "{verb} unavailable in production build until UWSP-04 owner stages (BD-124/BD-267/BD-263/BD-259) land"
                ),
                pointer: "/mechanism".into(),
                observed: "interim-only".into(),
                required: "owner-stage-wired UWSP-04".into(),
                unit: String::new(),
                detail: None,
                affected_claims: vec![],
                retry: RetryPolicy::Never,
                repairs: vec![
                    Repair::new(format!("frob capabilities --verb {verb} --json")),
                    Repair::new(format!(
                        "For no-claim interim library/verifier verification, explicitly set {INTERIM_GAUNTLET_ENV}={INTERIM_GAUNTLET_VALUE}."
                    )),
                ],
            },
        }),
        WeightsGauntletMode::Invalid(bad) => Err(bad_arg(
            INTERIM_GAUNTLET_ENV,
            &format!(
                "unsupported {INTERIM_GAUNTLET_ENV} value `{bad}`; expected `{INTERIM_GAUNTLET_VALUE}` or unset"
            ),
        )),
    }
}

fn object<const N: usize>(members: [(&str, Tree); N]) -> Tree {
    Tree::Obj(members.into_iter().map(|(k, v)| (k.into(), v)).collect())
}

fn num_f64(v: f64) -> Result<Tree, HandlerFault> {
    if !v.is_finite() {
        return Err(bad_arg("numeric", "non-finite f64 result"));
    }
    let clean = if v == 0.0 { 0.0 } else { v };
    Ok(Tree::Num(format!("{clean}")))
}

fn bad_arg(param: &str, reason: &str) -> HandlerFault {
    HandlerFault::Refused {
        code: "FROB-REF-802".into(),
        fields: argument_fields(param, reason),
    }
}

fn weights_fault(err: WeightsError) -> HandlerFault {
    let code = err.refusal_code().to_owned();
    let repair = match &err {
        WeightsError::SymmetrizationUnsupported {
            reason: "defect-over-tolerance",
            ..
        }
        | WeightsError::SymmetryIntertwinerDefect { .. } => {
            "Use --symmetry-mode output-reynolds on admissible channels with paired evaluation."
        }
        WeightsError::SymmetrizationUnsupported {
            reason: "underdetermined",
            ..
        } => "Supply at least 4d distinct fit clips and disjoint held-out pairs with variation.",
        WeightsError::SymmetrizationUnsupported { .. } => {
            "Declare every channel and restrict symmetry to a verified observation action."
        }
        _ => "Inspect weights refusal pointer and verify SafeTensors digest/spec.",
    };
    let (pointer, observed, required) = match &err {
        WeightsError::DigestMismatch {
            context,
            expected,
            observed,
        } => (
            format!("/weight_id/{context}"),
            observed.clone(),
            expected.clone(),
        ),
        WeightsError::PatchUlpUnderflow { report } => (
            format!("/tensors/{}/dtype", report.tensor_name),
            format!("retained_ratio={:.4}", report.retained_ratio),
            ">=0.50".to_owned(),
        ),
        WeightsError::AnchorLeakageExceeded { observed, required } => (
            "/null_space/max_leakage".to_owned(),
            observed.to_string(),
            format!("<={required}"),
        ),
        WeightsError::AnchorConflict {
            index,
            observed,
            required,
        } => (
            format!("/patches/{index}"),
            format!("max_anchor_leakage={observed}"),
            format!("<={required}"),
        ),
        WeightsError::PatchConflictDetected {
            tensor,
            cosine_overlap,
            threshold,
        } => (
            format!("/patches/{tensor}"),
            format!("cos={cosine_overlap:.4}"),
            format!("<={threshold:.4}"),
        ),
        WeightsError::DormancyRegimeUnverified { detail } => (
            "/operator/neuron_indices".to_owned(),
            detail.clone(),
            "signed multi-regime dormancy receipt".to_owned(),
        ),
        WeightsError::TriggerCosmeticOverfit { detail } => (
            "/operator/trigger".to_owned(),
            detail.clone(),
            "cosmetic-invariant physical trigger".to_owned(),
        ),
        WeightsError::SymmetryIntertwinerDefect { observed, required } => (
            "/symmetry/intertwiner_defect".to_owned(),
            format!("defect={observed:.4}"),
            format!("<={required:.4}"),
        ),
        WeightsError::SymmetrizationUnsupported {
            pointer,
            observed,
            required,
            ..
        } => (pointer.clone(), observed.clone(), required.clone()),
        WeightsError::BackboneBannedAfterKill { operator } => (
            "/target_scope".to_owned(),
            operator.clone(),
            "SafeResidualSlot or AnalyticalWeightCompile on residual sub-head".to_owned(),
        ),
        WeightsError::IdempotencyConflict {
            expected_digest,
            observed_digest,
            ..
        } => (
            "/idempotency_key".to_owned(),
            observed_digest.clone(),
            expected_digest.clone(),
        ),
        WeightsError::StalePredecessor { expected, observed } => (
            "/expected_parent".to_owned(),
            observed.clone(),
            expected.clone(),
        ),
        WeightsError::InvalidStoreInput { context, detail } => (
            format!("/{context}"),
            detail.clone(),
            "valid anchor bank or store input".to_owned(),
        ),
        _ => (
            "/weights".to_owned(),
            err.to_string(),
            "valid weight input".to_owned(),
        ),
    };
    HandlerFault::Refused {
        code,
        fields: RefusalFields {
            message: err.to_string(),
            pointer,
            observed,
            required,
            unit: String::new(),
            detail: None,
            affected_claims: vec![],
            retry: RetryPolicy::AfterChange,
            repairs: vec![Repair::new(repair)],
        },
    }
}

fn completed_envelope(verb: &str, body: &Tree) -> Result<Envelope, HandlerFault> {
    let canon = body
        .to_canonical()
        .map_err(|e| HandlerFault::Unmapped(e.to_string()))?;
    let json_body = JsonBody::from_term(body).map_err(|e| HandlerFault::Unmapped(e.to_string()))?;
    let digest = hash_blob(canon.as_bytes());
    let claims = ClaimProduct::estimated(
        ClaimKind::KnownAnswer,
        InputRef::new(digest, "/result"),
        Scope::default(),
        TierMeet::Static,
        DetClass::D0Exact,
        RealityScope::NoClaim,
        FlagSet::new(),
    );
    let evidence = EvidenceBlock::from_claim_product(&claims, &format!("m:{}", digest.to_hex()))
        .map_err(|e| HandlerFault::Unmapped(e.to_string()))?;
    Envelope::completed(verb, json_body, evidence, Cost::ZERO)
        .map_err(|e| HandlerFault::Unmapped(e.to_string()))
}

/// Maximum file size admitted for in-memory SafeTensors verbs (`weights.patch`, `weights.xray`,
/// etc.); multi-GiB checkpoints use streaming `weights.inspect` and `weights.diff`.
const MAX_IN_MEMORY_ARCHIVE_BYTES: usize = 256 * 1024 * 1024;
const MAX_JSON_SPEC_BYTES: usize = 64 * 1024 * 1024;

fn read_bounded_regular(path_str: &str, cap: usize, param: &str) -> Result<Vec<u8>, HandlerFault> {
    let path = Path::new(path_str);
    let meta = fs::symlink_metadata(path)
        .map_err(|e| bad_arg(param, &format!("cannot read `{path_str}`: {e}")))?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err(bad_arg(
            param,
            &format!("`{path_str}` must be a regular non-symlink file"),
        ));
    }
    if meta.len() > cap as u64 {
        return Err(bad_arg(
            param,
            &format!("`{path_str}` exceeds bounded cap ({cap} bytes)"),
        ));
    }
    let file = fs::File::open(path)
        .map_err(|e| bad_arg(param, &format!("cannot read `{path_str}`: {e}")))?;
    let mut out = Vec::with_capacity(meta.len() as usize);
    file.take(cap as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|e| bad_arg(param, &format!("cannot read `{path_str}`: {e}")))?;
    if out.len() > cap {
        return Err(bad_arg(
            param,
            &format!("`{path_str}` grew past bounded cap ({cap} bytes)"),
        ));
    }
    Ok(out)
}

fn write_regular_no_symlink(dest: &str, bytes: &[u8], param: &str) -> Result<(), HandlerFault> {
    atomic_write_regular_no_symlink(Path::new(dest), bytes, param).map_err(|e| match e {
        WeightsError::InvalidStoreInput { detail, .. } => bad_arg(param, &detail),
        other => weights_fault(other),
    })
}

fn check_output<'a>(
    req: &'a ResolvedRequest,
    dest: &str,
    param: &str,
    inputs: impl IntoIterator<Item = &'a str>,
) -> Result<(), HandlerFault> {
    let bank = req.args.get("anchor_bank").and_then(Tree::as_str);
    check_artifact_destination(Path::new(dest), param, inputs.into_iter().chain(bank))
        .map_err(weights_fault)
}

fn parse_target_scope_and_kill(spec: &Tree) -> Result<(EditTargetScope, bool), HandlerFault> {
    let target_scope = match spec.get("target_scope") {
        None | Some(Tree::Null) => EditTargetScope::ActionHead,
        Some(node) => match node.as_str() {
            Some("ActionHead" | "action_head") => EditTargetScope::ActionHead,
            Some("Backbone" | "backbone") => EditTargetScope::Backbone,
            Some("ResidualSubHead" | "residual_sub_head") => EditTargetScope::ResidualSubHead,
            _ => {
                return Err(bad_arg(
                    "target_scope",
                    "expected `ActionHead`, `Backbone`, or `ResidualSubHead`",
                ));
            }
        },
    };
    let kill_active = match spec.get("kill_wsp_brick_active") {
        None | Some(Tree::Null) => false,
        Some(node) => node
            .as_bool()
            .ok_or_else(|| bad_arg("kill_wsp_brick_active", "expected boolean"))?,
    };
    Ok((target_scope, kill_active))
}

fn load_archive(path_str: &str, param: &str) -> Result<SafeTensorsArchive, HandlerFault> {
    let bytes = read_bounded_regular(path_str, MAX_IN_MEMORY_ARCHIVE_BYTES, param)?;
    SafeTensorsArchive::decode_and_verify(&bytes).map_err(weights_fault)
}

fn load_json_tree(path_str: &str, param: &str) -> Result<Tree, HandlerFault> {
    let bytes = read_bounded_regular(path_str, MAX_JSON_SPEC_BYTES, param)?;
    Tree::parse(&bytes)
        .map_err(|e| bad_arg(param, &format!("invalid JSON `{path_str}`: {}", e.message)))
}

fn tree_f64_vec(node: &Tree, field: &str) -> Result<Vec<f64>, HandlerFault> {
    let arr = node
        .as_array()
        .ok_or_else(|| bad_arg(field, "expected JSON array of numbers"))?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let v = item
            .as_f64()
            .filter(|x| x.is_finite())
            .ok_or_else(|| bad_arg(field, "expected finite number"))?;
        out.push(v);
    }
    Ok(out)
}

fn tree_f64_matrix_rows(node: &Tree, field: &str) -> Result<Vec<Vec<f64>>, HandlerFault> {
    let arr = node
        .as_array()
        .ok_or_else(|| bad_arg(field, "expected 2D JSON number array"))?;
    let mut rows = Vec::with_capacity(arr.len());
    for row in arr {
        rows.push(tree_f64_vec(row, field)?);
    }
    Ok(rows)
}

fn opt_finite_f64(spec: &Tree, field: &str, default: f64) -> Result<f64, HandlerFault> {
    match spec.get(field) {
        None => Ok(default),
        Some(node) => node
            .as_f64()
            .filter(|v| v.is_finite())
            .ok_or_else(|| bad_arg(field, "expected finite number")),
    }
}

fn opt_usize(spec: &Tree, field: &str, default: usize) -> Result<usize, HandlerFault> {
    match spec.get(field) {
        None => Ok(default),
        Some(node) => node
            .as_int53()
            .and_then(|v| usize::try_from(v).ok())
            .ok_or_else(|| bad_arg(field, "expected non-negative integer")),
    }
}

fn parse_sign_vec(spec: &Tree, field: &str, default: &[f64]) -> Result<Vec<f64>, HandlerFault> {
    let vals = match spec.get(field) {
        None => default.to_vec(),
        Some(node) => tree_f64_vec(node, field)?,
    };
    if vals.is_empty() || vals.iter().any(|&s| s != 1.0 && s != -1.0) {
        return Err(bad_arg(
            field,
            "expected non-empty array of involution signs (+1 or -1)",
        ));
    }
    Ok(vals)
}

fn matrix_from_rows(rows: &[Vec<f64>], field: &str) -> Result<Matrix, HandlerFault> {
    if rows.is_empty() || rows[0].is_empty() {
        return Err(bad_arg(field, "matrix must be non-empty"));
    }
    let cols = rows[0].len();
    if rows.iter().any(|row| row.len() != cols) {
        return Err(bad_arg(field, "ragged matrix rows"));
    }
    let cap = rows
        .len()
        .checked_mul(cols)
        .ok_or_else(|| bad_arg(field, "matrix dimensions overflow usize"))?;
    let mut flat = Vec::with_capacity(cap);
    for r in rows {
        flat.extend_from_slice(r);
    }
    Matrix::from_vec(rows.len(), cols, flat).map_err(weights_fault)
}

fn parse_operator(spec: &Tree) -> Result<SurgicalOperator, HandlerFault> {
    let kind = spec
        .get("operator")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("spec", "missing string field `operator`"))?;
    match kind {
        "DormantNeuronInject" => {
            let tensor_in = spec
                .get("tensor_in")
                .and_then(Tree::as_str)
                .ok_or_else(|| bad_arg("spec", "missing `tensor_in`"))?
                .to_owned();
            let tensor_out = spec
                .get("tensor_out")
                .and_then(Tree::as_str)
                .ok_or_else(|| bad_arg("spec", "missing `tensor_out`"))?
                .to_owned();
            let idx_arr = spec
                .get("neuron_indices")
                .and_then(Tree::as_array)
                .ok_or_else(|| bad_arg("spec", "missing `neuron_indices`"))?;
            let mut neuron_indices = Vec::with_capacity(idx_arr.len());
            for it in idx_arr {
                let n = it
                    .as_int53()
                    .and_then(|v| usize::try_from(v).ok())
                    .ok_or_else(|| bad_arg("neuron_indices", "expected non-negative integer"))?;
                neuron_indices.push(n);
            }
            let trigger_weights = tree_f64_matrix_rows(
                spec.get("trigger_weights")
                    .ok_or_else(|| bad_arg("spec", "missing `trigger_weights`"))?,
                "trigger_weights",
            )?;
            let trigger_biases = tree_f64_vec(
                spec.get("trigger_biases")
                    .ok_or_else(|| bad_arg("spec", "missing `trigger_biases`"))?,
                "trigger_biases",
            )?;
            let action_deltas = tree_f64_matrix_rows(
                spec.get("action_deltas")
                    .ok_or_else(|| bad_arg("spec", "missing `action_deltas`"))?,
                "action_deltas",
            )?;
            Ok(SurgicalOperator::DormantNeuronInject {
                tensor_in,
                tensor_out,
                neuron_indices,
                trigger_weights,
                trigger_biases,
                action_deltas,
            })
        }
        "SafeResidualSlot" => {
            let slot_name = spec
                .get("slot_name")
                .and_then(Tree::as_str)
                .ok_or_else(|| bad_arg("spec", "missing `slot_name`"))?
                .to_owned();
            let tw = matrix_from_rows(
                &tree_f64_matrix_rows(
                    spec.get("trigger_weights")
                        .ok_or_else(|| bad_arg("spec", "missing `trigger_weights`"))?,
                    "trigger_weights",
                )?,
                "trigger_weights",
            )?;
            let tb = tree_f64_vec(
                spec.get("trigger_biases")
                    .ok_or_else(|| bad_arg("spec", "missing `trigger_biases`"))?,
                "trigger_biases",
            )?;
            let ad = matrix_from_rows(
                &tree_f64_matrix_rows(
                    spec.get("action_deltas")
                        .ok_or_else(|| bad_arg("spec", "missing `action_deltas`"))?,
                    "action_deltas",
                )?,
                "action_deltas",
            )?;
            Ok(SurgicalOperator::SafeResidualSlot {
                slot_name,
                trigger_weights: tw,
                trigger_biases: tb,
                action_deltas: ad,
            })
        }
        "RankKCausalEdit" => {
            let tensor = spec
                .get("tensor")
                .and_then(Tree::as_str)
                .ok_or_else(|| bad_arg("spec", "missing `tensor`"))?
                .to_owned();
            let u = matrix_from_rows(
                &tree_f64_matrix_rows(
                    spec.get("u")
                        .ok_or_else(|| bad_arg("spec", "missing `u`"))?,
                    "u",
                )?,
                "u",
            )?;
            let sigma = tree_f64_vec(
                spec.get("sigma")
                    .ok_or_else(|| bad_arg("spec", "missing `sigma`"))?,
                "sigma",
            )?;
            let v = matrix_from_rows(
                &tree_f64_matrix_rows(
                    spec.get("v")
                        .ok_or_else(|| bad_arg("spec", "missing `v`"))?,
                    "v",
                )?,
                "v",
            )?;
            Ok(SurgicalOperator::RankKCausalEdit {
                tensor,
                u,
                sigma,
                v,
            })
        }
        "NeuronSteerClamp" => {
            let tensor = spec
                .get("tensor")
                .and_then(Tree::as_str)
                .ok_or_else(|| bad_arg("spec", "missing `tensor`"))?
                .to_owned();
            let idx_arr = spec
                .get("neuron_indices")
                .and_then(Tree::as_array)
                .ok_or_else(|| bad_arg("spec", "missing `neuron_indices`"))?;
            let mut neuron_indices = Vec::with_capacity(idx_arr.len());
            for it in idx_arr {
                let n = it
                    .as_int53()
                    .and_then(|v| usize::try_from(v).ok())
                    .ok_or_else(|| bad_arg("neuron_indices", "expected non-negative integer"))?;
                neuron_indices.push(n);
            }
            let scale_factors = tree_f64_vec(
                spec.get("scale_factors")
                    .ok_or_else(|| bad_arg("spec", "missing `scale_factors`"))?,
                "scale_factors",
            )?;
            Ok(SurgicalOperator::NeuronSteerClamp {
                tensor,
                neuron_indices,
                scale_factors,
            })
        }
        "AnalyticalWeightCompile" => {
            let slot_name = spec
                .get("slot_name")
                .and_then(Tree::as_str)
                .ok_or_else(|| bad_arg("spec", "missing `slot_name`"))?
                .to_owned();
            let mod_kind = spec
                .get("module_kind")
                .and_then(Tree::as_str)
                .ok_or_else(|| bad_arg("spec", "missing `module_kind`"))?;
            let module = match mod_kind {
                "TorqueThermalBarrier" => AnalyticalModuleKind::TorqueThermalBarrier {
                    t_warn: opt_finite_f64(spec, "t_warn", 75.0)?,
                    t_max: opt_finite_f64(spec, "t_max", 95.0)?,
                    tau_max: opt_finite_f64(spec, "tau_max", 40.0)?,
                },
                "AckermannSteerRate" => AnalyticalModuleKind::AckermannSteerRate {
                    wheelbase_m: opt_finite_f64(spec, "wheelbase_m", 2.8)?,
                    delta_max_rad: opt_finite_f64(spec, "delta_max_rad", 0.55)?,
                    rate_max_rad_s: opt_finite_f64(spec, "rate_max_rad_s", 0.5)?,
                    dt_s: opt_finite_f64(spec, "dt_s", 0.2)?,
                },
                "FrictionCircle" => AnalyticalModuleKind::FrictionCircle {
                    mu: opt_finite_f64(spec, "mu", 0.85)?,
                    gravity_mps2: opt_finite_f64(spec, "gravity_mps2", 9.80665)?,
                    facets: opt_usize(spec, "facets", 16)?,
                },
                "StoppingDistance" => AnalyticalModuleKind::StoppingDistance {
                    a_max_mps2: opt_finite_f64(spec, "a_max_mps2", 8.0)?,
                    d_min_m: opt_finite_f64(spec, "d_min_m", 5.0)?,
                    v_knots: spec
                        .get("v_knots")
                        .map(|t| tree_f64_vec(t, "v_knots"))
                        .transpose()?
                        .unwrap_or_else(|| vec![0.0, 10.0, 20.0, 30.0]),
                },
                other => {
                    return Err(bad_arg(
                        "module_kind",
                        &format!("unsupported AnalyticalModuleKind `{other}`"),
                    ));
                }
            };
            Ok(SurgicalOperator::AnalyticalWeightCompile { slot_name, module })
        }
        other => Err(bad_arg(
            "operator",
            &format!("unsupported surgical operator `{other}`"),
        )),
    }
}

fn inspect(
    cx: &DispatchCx,
    req: &ResolvedRequest,
    _: &HandlerContext<'_>,
    _: &mut dyn ProgressEmit,
) -> Result<Envelope, HandlerFault> {
    cx.checkpoint()
        .map_err(|e| HandlerFault::Unmapped(e.to_string()))?;
    let path = req
        .args
        .get("path")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("path", "missing path"))?;
    match fs::symlink_metadata(path) {
        Ok(m) if !m.file_type().is_symlink() && m.file_type().is_file() => {}
        Ok(_) => {
            return Err(bad_arg(
                "path",
                &format!("`{path}` must be a regular non-symlink file"),
            ));
        }
        Err(e) => {
            return Err(bad_arg("path", &format!("cannot read `{path}`: {e}")));
        }
    }
    let report = SafeTensorsArchive::inspect_file(path).map_err(weights_fault)?;
    let tensors = report
        .tensors
        .iter()
        .map(|(name, t)| {
            object([
                ("name", Tree::Str(name.clone())),
                ("dtype", Tree::Str(t.dtype.safetensors_tag().to_owned())),
                (
                    "shape",
                    Tree::Arr(t.shape.iter().map(|d| Tree::Num(d.to_string())).collect()),
                ),
                ("element_count", Tree::Num(t.element_count.to_string())),
            ])
        })
        .collect();
    let body = object([
        ("weight_id", Tree::Str(report.weight_id.as_str().to_owned())),
        ("tensor_count", Tree::Num(report.tensors.len().to_string())),
        ("total_params", Tree::Num(report.total_params.to_string())),
        ("tensors", Tree::Arr(tensors)),
        ("execution_authorized", Tree::Bool(false)),
        ("hardware_safety_signoff", Tree::Bool(false)),
        ("sim_to_real_certified", Tree::Bool(false)),
    ]);
    completed_envelope("weights.inspect", &body)
}

fn diff(
    cx: &DispatchCx,
    req: &ResolvedRequest,
    _: &HandlerContext<'_>,
    _: &mut dyn ProgressEmit,
) -> Result<Envelope, HandlerFault> {
    cx.checkpoint()
        .map_err(|e| HandlerFault::Unmapped(e.to_string()))?;
    let parent_path = req
        .args
        .get("parent")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("parent", "missing parent path"))?;
    let child_path = req
        .args
        .get("child")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("child", "missing child path"))?;
    match fs::symlink_metadata(parent_path) {
        Ok(m) if !m.file_type().is_symlink() && m.file_type().is_file() => {}
        Ok(_) => {
            return Err(bad_arg(
                "parent",
                &format!("`{parent_path}` must be a regular non-symlink file"),
            ));
        }
        Err(e) => {
            return Err(bad_arg(
                "parent",
                &format!("cannot read `{parent_path}`: {e}"),
            ));
        }
    }
    match fs::symlink_metadata(child_path) {
        Ok(m) if !m.file_type().is_symlink() && m.file_type().is_file() => {}
        Ok(_) => {
            return Err(bad_arg(
                "child",
                &format!("`{child_path}` must be a regular non-symlink file"),
            ));
        }
        Err(e) => {
            return Err(bad_arg(
                "child",
                &format!("cannot read `{child_path}`: {e}"),
            ));
        }
    }
    let d = SafeTensorsArchive::diff_files(parent_path, child_path).map_err(weights_fault)?;
    let body = object([
        (
            "parent_weight_id",
            Tree::Str(d.parent_weight_id.as_str().to_owned()),
        ),
        (
            "child_weight_id",
            Tree::Str(d.child_weight_id.as_str().to_owned()),
        ),
        ("params_modified", Tree::Num(d.params_modified.to_string())),
        ("params_total", Tree::Num(d.params_total.to_string())),
        ("modified_fraction", num_f64(d.modified_fraction)?),
        ("frobenius_norm_delta", num_f64(d.frobenius_norm_delta)?),
        ("max_abs_delta", num_f64(d.max_abs_delta)?),
        (
            "added_tensors",
            Tree::Arr(d.added_tensors.into_iter().map(Tree::Str).collect()),
        ),
        ("execution_authorized", Tree::Bool(false)),
        ("hardware_safety_signoff", Tree::Bool(false)),
        ("sim_to_real_certified", Tree::Bool(false)),
    ]);
    completed_envelope("weights.diff", &body)
}

fn xray_fields(node: &Tree, field: &str, allowed: &[&str]) -> Result<(), HandlerFault> {
    let members = node
        .as_object()
        .ok_or_else(|| bad_arg(field, "expected an object"))?;
    for (key, _) in members {
        if !allowed.contains(&key.as_str()) {
            return Err(bad_arg(field, &format!("unknown field `{key}`")));
        }
    }
    Ok(())
}

fn xray_string<'a>(node: &'a Tree, field: &str) -> Result<&'a str, HandlerFault> {
    node.get(field)
        .and_then(Tree::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| bad_arg(field, "expected a non-empty string"))
}

/// Resolve every layer against the same verified bytes. Presence, even of a
/// null or ill-typed field, must never silently select the headless diagnostic.
fn xray_head(
    spec: &Tree,
    archive: &SafeTensorsArchive,
    weight_id: &WeightId,
    inputs: usize,
) -> Result<Option<MlpHead>, HandlerFault> {
    let legacy = spec.get("w1_tensor").is_some() || spec.get("b1_tensor").is_some();
    let mut descriptors = Vec::new();
    if let Some(head) = spec.get("head") {
        if legacy {
            return Err(bad_arg(
                "head",
                "cannot combine head with w1_tensor or b1_tensor",
            ));
        }
        xray_fields(head, "head", &["weight_id", "layers"])?;
        let expected = parse_weight_id_str(xray_string(head, "weight_id")?, "head.weight_id")?;
        if &expected != weight_id {
            return Err(weights_fault(WeightsError::DigestMismatch {
                context: "xray.head".into(),
                expected: expected.as_str().into(),
                observed: weight_id.as_str().into(),
            }));
        }
        let layers = head
            .get("layers")
            .and_then(Tree::as_array)
            .filter(|layers| !layers.is_empty())
            .ok_or_else(|| bad_arg("head.layers", "expected a non-empty array"))?;
        for layer in layers {
            xray_fields(
                layer,
                "head.layers",
                &["weight_tensor", "bias_tensor", "activation"],
            )?;
            let activation = match xray_string(layer, "activation")? {
                "linear" => Activation::Linear,
                "relu" => Activation::Relu,
                "tanh" => Activation::Tanh,
                _ => return Err(bad_arg("activation", "expected linear, relu or tanh")),
            };
            descriptors.push((
                xray_string(layer, "weight_tensor")?,
                xray_string(layer, "bias_tensor")?,
                activation,
            ));
        }
    } else if legacy {
        descriptors.push((
            xray_string(spec, "w1_tensor")?,
            xray_string(spec, "b1_tensor")?,
            Activation::Relu,
        ));
    } else {
        return Ok(None);
    }

    // MlpHead starts with an inputs² identity and materializes a rows × inputs
    // Jacobian per layer. A narrow bottleneck can hide a huge intermediate.
    let max_rows = MAX_IN_MEMORY_ARCHIVE_BYTES / size_of::<f64>() / inputs;
    if inputs > max_rows {
        return Err(bad_arg(
            "fail_traces",
            "input Jacobian exceeds the memory cap",
        ));
    }
    let mut used = BTreeSet::new();
    let mut tensor = |name| {
        if !used.insert(name) {
            return Err(bad_arg("spec", &format!("reused tensor `{name}`")));
        }
        archive
            .tensors
            .get(name)
            .ok_or_else(|| bad_arg("spec", &format!("tensor `{name}` not in archive")))
    };
    let mut channels = inputs;
    let mut layers = Vec::with_capacity(descriptors.len());
    for (name, bias_name, activation) in descriptors {
        let weight = tensor(name)?;
        let bias = tensor(bias_name)?;
        let &[rows, cols] = weight.shape.as_slice() else {
            return Err(bad_arg("spec", &format!("`{name}` must have rank two")));
        };
        if cols != channels || rows == 0 || bias.shape != [rows] {
            return Err(bad_arg(
                "spec",
                &format!(
                    "expected `{name}` [out, {channels}] and `{bias_name}` [out] with out > 0"
                ),
            ));
        }
        if rows > max_rows {
            return Err(bad_arg(
                "head.layers",
                "layer Jacobian exceeds the memory cap",
            ));
        }
        layers.push(DenseLayer {
            name: name.to_owned(),
            weight: Matrix::from_vec(rows, cols, weight.to_f64_vec().map_err(weights_fault)?)
                .map_err(weights_fault)?,
            bias: bias.to_f64_vec().map_err(weights_fault)?,
            activation,
        });
        channels = rows;
    }
    Ok(Some(MlpHead { layers }))
}

fn prepare_xray(req: &ResolvedRequest, _: &HandlerContext<'_>) -> Result<Preflight, HandlerFault> {
    let weight_path = req
        .args
        .get("weight")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("weight", "missing checkpoint path"))?;
    let spec_path = req
        .args
        .get("spec")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("spec", "missing xray spec path"))?;
    let top_k = match req.args.get("top_k") {
        None => 4usize,
        Some(node) => node
            .as_int53()
            .and_then(|v| usize::try_from(v).ok())
            .filter(|&v| v > 0)
            .ok_or_else(|| bad_arg("top_k", "expected positive integer"))?,
    };
    let archive = load_archive(weight_path, "weight")?;
    let spec = load_json_tree(spec_path, "spec")?;
    xray_fields(
        &spec,
        "spec",
        &[
            "fail_traces",
            "pass_traces",
            "anchor_spectral_floor",
            "head",
            "w1_tensor",
            "b1_tensor",
        ],
    )?;
    let fail = matrix_from_rows(
        &tree_f64_matrix_rows(
            spec.get("fail_traces")
                .ok_or_else(|| bad_arg("spec", "missing `fail_traces`"))?,
            "fail_traces",
        )?,
        "fail_traces",
    )?;
    let pass = matrix_from_rows(
        &tree_f64_matrix_rows(
            spec.get("pass_traces")
                .ok_or_else(|| bad_arg("spec", "missing `pass_traces`"))?,
            "pass_traces",
        )?,
        "pass_traces",
    )?;
    let weight_id = archive.compute_weight_id();
    let head = xray_head(&spec, &archive, &weight_id, fail.cols)?;
    // Only the explicit descriptor identifies an output tensor. Keep the
    // historical brief's dtype selection for the other two modes.
    let dtype = spec
        .get("head")
        .and_then(|_| head.as_ref()?.layers.last())
        .and_then(|output| archive.tensors.get(&output.name))
        .or_else(|| archive.tensors.values().next())
        .map_or(TensorDtype::F32, |t| t.dtype);
    let anchor_spectral_floor = opt_finite_f64(&spec, "anchor_spectral_floor", 0.0)?;
    if anchor_spectral_floor < 0.0 {
        return Err(bad_arg(
            "anchor_spectral_floor",
            "expected finite number >= 0",
        ));
    }
    let traces = if let Some(path) = req.args.get("cosmetic_twins").and_then(Tree::as_str) {
        let cache = load_archive(path, "cosmetic_twins")?;
        let activations = cache
            .tensors
            .get("activations")
            .filter(|_| cache.tensors.len() == 1)
            .ok_or_else(|| {
                bad_arg(
                    "cosmetic_twins",
                    "expected one SafeTensors tensor named activations",
                )
            })?;
        XrayTraces::new(fail, &pass, Some(activations))
            .map_err(|error| bad_arg("cosmetic_twins", &error.to_string()))?
    } else {
        XrayTraces::new(fail, &pass, None).map_err(weights_fault)?
    };
    Ok(Preflight::Prepared(Box::new(move |cx, _, _, _| {
        cx.checkpoint()
            .map_err(|e| HandlerFault::Unmapped(e.to_string()))?;
        let (report, brief_json) = traces
            .diagnose(weight_id, head.as_ref(), anchor_spectral_floor, dtype)
            .map_err(weights_fault)?;
        let mut svs = Vec::new();
        for &sv in report.singular_values.iter().take(top_k) {
            svs.push(num_f64(sv)?);
        }
        let body = object([
            ("weight_id", Tree::Str(report.weight_id.as_str().to_owned())),
            ("top_singular_values", Tree::Arr(svs)),
            (
                "jacobian_condition_number",
                num_f64(report.jacobian_condition_number)?,
            ),
            ("agent_brief_bytes", Tree::Num(brief_json.len().to_string())),
            ("agent_brief_json", Tree::Str(brief_json)),
            ("execution_authorized", Tree::Bool(false)),
            ("hardware_safety_signoff", Tree::Bool(false)),
            ("sim_to_real_certified", Tree::Bool(false)),
        ]);
        completed_envelope("weights.xray", &body)
    })))
}

fn prepare_dormant(
    req: &ResolvedRequest,
    _: &HandlerContext<'_>,
) -> Result<Preflight, HandlerFault> {
    let weight_path = req
        .args
        .get("weight")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("weight", "missing checkpoint path"))?;
    let strata_path = req
        .args
        .get("strata")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("strata", "missing strata path"))?;
    let eps: f64 = req
        .args
        .get("eps")
        .and_then(Tree::as_str)
        .map_or(Ok(1e-4), |s| {
            s.parse::<f64>()
                .ok()
                .filter(|v| v.is_finite() && *v > 0.0)
                .ok_or_else(|| bad_arg("eps", "invalid positive decimal"))
        })?;
    let archive = load_archive(weight_path, "weight")?;
    let doc = load_json_tree(strata_path, "strata")?;
    let layer_name = doc
        .get("layer")
        .and_then(Tree::as_str)
        .unwrap_or("head.w1")
        .to_owned();
    let strata_obj = doc
        .get("strata")
        .and_then(Tree::as_object)
        .ok_or_else(|| bad_arg("strata", "missing `strata` object"))?;
    let mut map = BTreeMap::new();
    for (name, samples) in strata_obj {
        map.insert(name.clone(), tree_f64_matrix_rows(samples, name)?);
    }
    let weight_id = archive.compute_weight_id();
    Ok(Preflight::Prepared(Box::new(move |cx, _, _, _| {
        run_dormant(cx, weight_id, &layer_name, &map, eps)
    })))
}

fn run_dormant(
    cx: &DispatchCx,
    weight_id: WeightId,
    layer_name: &str,
    map: &BTreeMap<String, Vec<Vec<f64>>>,
    eps: f64,
) -> Result<Envelope, HandlerFault> {
    cx.checkpoint()
        .map_err(|e| HandlerFault::Unmapped(e.to_string()))?;
    let receipt =
        scan_stratified_dormancy(weight_id, layer_name, map, eps).map_err(weights_fault)?;
    let body = object([
        (
            "weight_id",
            Tree::Str(receipt.weight_id.as_str().to_owned()),
        ),
        ("receipt_digest", Tree::Str(receipt.compute_digest())),
        (
            "stratum_count",
            Tree::Num(receipt.strata_names.len().to_string()),
        ),
        (
            "dormant_indices",
            Tree::Arr(
                receipt
                    .safe_dormant_indices
                    .iter()
                    .map(|i| Tree::Num(i.to_string()))
                    .collect(),
            ),
        ),
        ("execution_authorized", Tree::Bool(false)),
        ("hardware_safety_signoff", Tree::Bool(false)),
        ("sim_to_real_certified", Tree::Bool(false)),
    ]);
    completed_envelope("weights.dormant", &body)
}

/// Resolve the same authoritative committed `AnchorBank` generation across `weights.patch`,
/// `weights.compose`, `weights.bisect`, `weights.eval`, and `weights.promote` (`frob-hcz7d`).
fn load_anchor_bank(path: &str, for_promotion: bool) -> Result<AnchorBank, HandlerFault> {
    open_authoritative_bank(Path::new(path), for_promotion)
        .map(|opened| opened.bank)
        .map_err(weights_fault)
}

fn request_bank(req: &ResolvedRequest) -> Result<Option<AnchorBank>, HandlerFault> {
    req.args
        .get("anchor_bank")
        .and_then(Tree::as_str)
        .map(|path| load_anchor_bank(path, false))
        .transpose()
}

fn verify_bank_pin(spec: &Tree, bank: Option<&AnchorBank>) -> Result<(), HandlerFault> {
    if let Some(pin) = spec.get("anchor_bank_digest") {
        let bank = bank.ok_or_else(|| bad_arg("anchor_bank", "a pinned bank must be supplied"))?;
        let expected = pin
            .as_str()
            .ok_or_else(|| bad_arg("anchor_bank_digest", "expected a sample digest"))?;
        bank.verify_digest(expected).map_err(weights_fault)?;
    }
    Ok(())
}

fn empirical_mirror(spec: &Tree) -> Result<(SymmetryMode, Tree), HandlerFault> {
    let matrix = |field: &str| {
        let node = spec
            .get(field)
            .ok_or_else(|| bad_arg(field, "missing paired embeddings"))?;
        matrix_from_rows(&tree_f64_matrix_rows(node, field)?, field)
    };
    let ids = |field: &str| {
        spec.get(field)
            .and_then(Tree::as_array)
            .ok_or_else(|| bad_arg(field, "expected one clip ID per pair"))?
            .iter()
            .map(|id| {
                id.as_str()
                    .ok_or_else(|| bad_arg(field, "expected a clip ID string"))
            })
            .collect::<Result<Vec<_>, _>>()
    };
    let z = matrix("z_pairs")?;
    check_mirror_count(z.rows, z.cols).map_err(weights_fault)?;
    let seed = opt_usize(spec, "shuffle_seed", 0)?;
    let fit = fit_mirror_intertwiner(
        MirrorPairs {
            z: &z,
            z_flip: &matrix("z_flip_pairs")?,
            clip_ids: &ids("fit_clip_ids")?,
        },
        MirrorPairs {
            z: &matrix("z_held_out")?,
            z_flip: &matrix("z_flip_held_out")?,
            clip_ids: &ids("held_out_clip_ids")?,
        },
        seed as u64,
    )
    .map_err(weights_fault)?;
    let max_defect = opt_finite_f64(spec, "max_defect", 0.05)?;
    let held = fit.intertwiner.equivariance_defect;
    if max_defect < 0.0 {
        return Err(bad_arg("max_defect", "expected a non-negative tolerance"));
    }
    if held > max_defect {
        return Err(weights_fault(WeightsError::SymmetrizationUnsupported {
            reason: "defect-over-tolerance",
            pointer: "/symmetry/intertwiner_defect".into(),
            observed: format!("held_out_defect={held}"),
            required: format!("<={max_defect}"),
        }));
    }
    let diagnostics = object([
        ("fit_defect", num_f64(fit.fit_defect)?),
        ("held_out_defect", num_f64(held)?),
        ("shuffled_defect", num_f64(fit.shuffled_defect)?),
        ("shuffle_seed", Tree::Num(seed.to_string())),
        ("tied_modes", Tree::Num(fit.tied_modes.to_string())),
        (
            "involution_defect",
            num_f64(fit.intertwiner.involution_defect)?,
        ),
        (
            "unconstrained_fit_defect",
            num_f64(fit.unconstrained.equivariance_defect)?,
        ),
        (
            "unconstrained_involution_defect",
            num_f64(fit.unconstrained.involution_defect)?,
        ),
    ]);
    let out_signs = parse_sign_vec(spec, "out_signs", &[-1.0, 1.0, 1.0])?;
    let mut rho = Matrix::zeros(out_signs.len(), out_signs.len());
    for (i, &s) in out_signs.iter().enumerate() {
        rho.set(i, i, s);
    }
    Ok((
        SymmetryMode::EmpiricalProcrustes {
            intertwiner: fit.intertwiner,
            rho_out_flip: rho,
            max_defect,
        },
        diagnostics,
    ))
}

fn patch(
    cx: &DispatchCx,
    req: &ResolvedRequest,
    _: &HandlerContext<'_>,
    _: &mut dyn ProgressEmit,
) -> Result<Envelope, HandlerFault> {
    cx.checkpoint()
        .map_err(|e| HandlerFault::Unmapped(e.to_string()))?;
    let weight_path = req
        .args
        .get("weight")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("weight", "missing checkpoint path"))?;
    let spec_path = req
        .args
        .get("spec")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("spec", "missing patch spec path"))?;
    let archive = load_archive(weight_path, "weight")?;
    let spec = load_json_tree(spec_path, "spec")?;
    let anchor_bank = request_bank(req)?;

    let mut mirror_diagnostics = None;
    let sym_mode = match req.args.get("symmetry_mode").and_then(Tree::as_str) {
        None | Some("none") => None,
        Some("exact-group") => {
            let in_signs = parse_sign_vec(&spec, "in_signs", &[-1.0, 1.0])?;
            let out_signs = parse_sign_vec(&spec, "out_signs", &[-1.0, 1.0, 1.0])?;
            Some(SymmetryMode::ExactGroup(ackermann_c2_group(
                &in_signs, &out_signs,
            )))
        }
        Some("output-reynolds") => {
            let out_signs = parse_sign_vec(&spec, "out_signs", &[-1.0, 1.0, 1.0])?;
            let mut rho = Matrix::zeros(out_signs.len(), out_signs.len());
            for (i, &s) in out_signs.iter().enumerate() {
                rho.set(i, i, s);
            }
            Some(SymmetryMode::OutputReynolds { rho_out_flip: rho })
        }
        Some("empirical-procrustes") => {
            let (mode, diagnostics) = empirical_mirror(&spec)?;
            mirror_diagnostics = Some(diagnostics);
            Some(mode)
        }
        Some(other) => {
            return Err(bad_arg(
                "symmetry_mode",
                &format!("unsupported symmetry_mode `{other}`"),
            ));
        }
    };

    let dormancy_receipt = match spec.get("dormancy_receipt") {
        None | Some(Tree::Null) => None,
        Some(node) => {
            let schema = node
                .get("schema")
                .and_then(Tree::as_str)
                .unwrap_or("frob.dormancy/1")
                .to_owned();
            let weight_id = parse_weight_id_str(
                node.get("weight_id")
                    .and_then(Tree::as_str)
                    .ok_or_else(|| bad_arg("dormancy_receipt", "missing `weight_id`"))?,
                "dormancy_receipt.weight_id",
            )?;
            let layer_name = node
                .get("layer_name")
                .and_then(Tree::as_str)
                .ok_or_else(|| bad_arg("dormancy_receipt", "missing `layer_name`"))?
                .to_owned();
            let eps = opt_finite_f64(node, "eps", 1e-4)?;
            let neuron_count = opt_usize(node, "neuron_count", 0)?;
            let strata_arr = node
                .get("strata_names")
                .and_then(Tree::as_array)
                .ok_or_else(|| bad_arg("dormancy_receipt", "missing `strata_names`"))?;
            let mut strata_names = Vec::with_capacity(strata_arr.len());
            for item in strata_arr {
                strata_names.push(
                    item.as_str()
                        .ok_or_else(|| bad_arg("dormancy_receipt", "strata_names must be strings"))?
                        .to_owned(),
                );
            }
            let idx_arr = node
                .get("safe_dormant_indices")
                .and_then(Tree::as_array)
                .ok_or_else(|| bad_arg("dormancy_receipt", "missing `safe_dormant_indices`"))?;
            let mut safe_dormant_indices = Vec::with_capacity(idx_arr.len());
            for item in idx_arr {
                safe_dormant_indices.push(
                    item.as_int53()
                        .and_then(|v| usize::try_from(v).ok())
                        .ok_or_else(|| {
                            bad_arg(
                                "dormancy_receipt",
                                "safe_dormant_indices must be non-negative integers",
                            )
                        })?,
                );
            }
            let receipt_digest = node
                .get("receipt_digest")
                .and_then(Tree::as_str)
                .ok_or_else(|| bad_arg("dormancy_receipt", "missing `receipt_digest`"))?
                .to_owned();
            Some(DormancyReceipt {
                schema,
                weight_id,
                layer_name,
                eps,
                neuron_count,
                strata_names,
                safe_dormant_indices,
                per_stratum: BTreeMap::new(),
                receipt_digest,
            })
        }
    };
    let (patched_archive, wp) = apply_spec(
        &archive,
        &spec,
        anchor_bank.as_ref(),
        sym_mode.as_ref(),
        dormancy_receipt.as_ref(),
        None,
    )?;
    let mut result = patch_result(&wp)?;
    if let Some(diagnostics) = mirror_diagnostics {
        result.push(("mirror_fit".into(), diagnostics));
    }
    if let Some(node) = spec.get("paired_head") {
        let Some(SymmetryMode::OutputReynolds { rho_out_flip }) = &sym_mode else {
            return Err(bad_arg(
                "paired_head",
                "requires --symmetry-mode output-reynolds",
            ));
        };
        let pin = paired::patch_pin(node, &patched_archive, &wp, rho_out_flip)?;
        result.push(("paired_head_blake3".into(), Tree::Str(pin)));
    }
    finish_edit(
        "weights.patch",
        req,
        [weight_path, spec_path],
        &patched_archive,
        &wp,
        result,
    )
}

// All three entry points rebuild the same operator with the same guards.
fn apply_spec(
    archive: &SafeTensorsArchive,
    spec: &Tree,
    anchor_bank: Option<&AnchorBank>,
    symmetry: Option<&SymmetryMode>,
    dormancy_receipt: Option<&DormancyReceipt>,
    bisect_index: Option<usize>,
) -> Result<(SafeTensorsArchive, WeightPatch), HandlerFault> {
    let operator = parse_operator(spec)?;
    let (target_scope, kill_active) = parse_target_scope_and_kill(spec)?;
    verify_bank_pin(spec, anchor_bank)?;
    let cosmetic_failure_twins = match spec.get("cosmetic_failure_twins") {
        None | Some(Tree::Null) => None,
        Some(node) => Some(tree_f64_matrix_rows(node, "cosmetic_failure_twins")?),
    };
    let physical_safe_twins = match spec.get("physical_safe_twins") {
        None | Some(Tree::Null) => None,
        Some(node) => Some(tree_f64_matrix_rows(node, "physical_safe_twins")?),
    };
    let min_cosmetic_margin = opt_finite_f64(spec, "min_cosmetic_margin", 0.05)?;

    let ctx = PatchContext {
        target_scope,
        kill_wsp_brick_active: kill_active,
        anchor_bank,
        tikhonov_lambda: opt_finite_f64(spec, "tikhonov_lambda", 1e-3)?,
        max_anchor_leakage: opt_finite_f64(spec, "max_anchor_leakage", 0.05)?,
        symmetry,
        dormancy_receipt,
        cosmetic_failure_twins: cosmetic_failure_twins.as_deref(),
        physical_safe_twins: physical_safe_twins.as_deref(),
        min_cosmetic_margin,
    };

    let (patched_archive, wp) = apply_surgical_patch(archive, &operator, &ctx).map_err(|err| {
        match (err, bisect_index) {
            // VERBS-weights assigns stack conflicts, including a single
            // leaking member during bisection, to FROB-REF-506.
            (WeightsError::AnchorLeakageExceeded { observed, required }, Some(index)) => {
                weights_fault(WeightsError::AnchorConflict {
                    index,
                    observed,
                    required,
                })
            }
            (other, _) => weights_fault(other),
        }
    })?;
    if spec.get("anchor_bank_digest").is_some() && wp.anchor_bank_digest.is_none() {
        return Err(bad_arg(
            "anchor_bank_digest",
            "this operator does not measure anchor leakage",
        ));
    }
    Ok((patched_archive, wp))
}

// A WeightId covers tensors only. Rebuild the edit under the normal guards
// and compare the entire canonical file, including the ordered bank and
// constituent IDs. Never apply deltas supplied by the replay file.
fn finish_edit<'a>(
    verb: &str,
    req: &'a ResolvedRequest,
    inputs: impl IntoIterator<Item = &'a str>,
    checkpoint: &SafeTensorsArchive,
    patch: &WeightPatch,
    mut members: Vec<(String, Tree)>,
) -> Result<Envelope, HandlerFault> {
    let out = req.args.get("out").and_then(Tree::as_str);
    let save = req.args.get("out_patch").and_then(Tree::as_str);
    let expect = req.args.get("expect_patch").and_then(Tree::as_str);
    if let Some(dest) = out {
        check_output(req, dest, "out", inputs.into_iter().chain(expect))?;
        members.push(("out_path".into(), Tree::Str(dest.to_owned())));
    }
    if let Some(digest) = patch.anchor_bank_digest {
        members.push(("anchor_bank_digest".into(), Tree::Str(digest.to_hex())));
    }
    let artifact = if save.is_some() || expect.is_some() {
        if patch.anchor_bank_digest.is_none() {
            return Err(bad_arg(
                "anchor_bank",
                "saving or checking a measured edit requires protected samples",
            ));
        }
        let bytes = patch.to_safetensors_bytes().map_err(weights_fault)?;
        if bytes.len() > MAX_IN_MEMORY_ARCHIVE_BYTES {
            return Err(bad_arg(
                "out_patch",
                "measured edit exceeds replay size limit",
            ));
        }
        let digest = hash_blob(&bytes).to_hex();
        if let Some(source) = expect {
            let saved = read_bounded_regular(source, MAX_IN_MEMORY_ARCHIVE_BYTES, "expect_patch")?;
            if saved != bytes {
                return Err(weights_fault(WeightsError::DigestMismatch {
                    context: "expect_patch".into(),
                    expected: hash_blob(&saved).to_hex(),
                    observed: digest,
                }));
            }
        }
        members.push(("patch_blake3".into(), Tree::Str(digest)));
        save.map(|path| {
            members.push(("patch_path".into(), Tree::Str(path.to_owned())));
            (path, bytes)
        })
    } else {
        None
    };
    let result = completed_envelope(verb, &Tree::Obj(members))?;
    let encoded = out
        .map(|_| checkpoint.encode_canonical())
        .transpose()
        .map_err(weights_fault)?;
    if let Some((dest, bytes)) = artifact {
        create_patch_artifact(Path::new(dest), &bytes, out.map(Path::new))
            .map_err(weights_fault)?;
        // Once the file exists, the filesystem can also resolve aliases on
        // case-insensitive and Unicode-normalizing volumes.
        if let Some(path) = out {
            check_output(req, path, "out", [dest])?;
        }
    }
    if let (Some(dest), Some(bytes)) = (out, encoded) {
        write_regular_no_symlink(dest, &bytes, "out")?;
    }
    Ok(result)
}

fn patch_result(wp: &WeightPatch) -> Result<Vec<(String, Tree)>, HandlerFault> {
    let ulp_ratio = wp
        .ulp_reports
        .iter()
        .map(|r| r.retained_ratio)
        .fold(1.0_f64, f64::min);

    Ok(vec![
        (
            "patch_id".into(),
            Tree::Str(wp.patch_id.as_str().to_owned()),
        ),
        (
            "parent_weight_id".into(),
            Tree::Str(wp.parent_weight_id.as_str().to_owned()),
        ),
        (
            "patched_weight_id".into(),
            Tree::Str(wp.patched_weight_id.as_str().to_owned()),
        ),
        ("operator_kind".into(), Tree::Str(wp.operator_kind.clone())),
        ("max_anchor_leakage".into(), num_f64(wp.max_anchor_leakage)?),
        ("ulp_retained_ratio".into(), num_f64(ulp_ratio)?),
        ("execution_authorized".into(), Tree::Bool(false)),
        ("hardware_safety_signoff".into(), Tree::Bool(false)),
        ("sim_to_real_certified".into(), Tree::Bool(false)),
    ])
}

// Digest order is significant. Validate the complete list, including
// members beyond a bisection failure, before evaluating a single prefix.
fn load_measured_stack(
    archive: &SafeTensorsArchive,
    bank: Option<&AnchorBank>,
    paths: &str,
    digests: &str,
) -> Result<Vec<WeightPatch>, HandlerFault> {
    let bank =
        bank.ok_or_else(|| bad_arg("anchor_bank", "saved edits require their measured bank"))?;
    let files = paths.split(',').map(str::trim);
    let pins = digests.split(',').map(str::trim);
    let count = files.clone().count();
    if count > MAX_PATCH_MEMBERS || files.clone().any(str::is_empty) {
        return Err(bad_arg("patches", "expected 1 to 1024 nonempty file paths"));
    }
    if pins.clone().count() != count
        || pins.clone().any(|pin| {
            pin.len() != 64
                || !pin
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
    {
        return Err(bad_arg(
            "patch_digests",
            "expected one lowercase BLAKE3 hex digest per file",
        ));
    }
    let mut remaining = MAX_IN_MEMORY_ARCHIVE_BYTES;
    let mut edits = Vec::with_capacity(count);
    for (path, pin) in files.zip(pins) {
        let bytes = read_bounded_regular(path, remaining, "patches")?;
        remaining -= bytes.len();
        edits.push(WeightPatch::read_measured(&bytes, pin, archive, bank).map_err(weights_fault)?);
    }
    Ok(edits)
}

fn compose(
    cx: &DispatchCx,
    req: &ResolvedRequest,
    _: &HandlerContext<'_>,
    _: &mut dyn ProgressEmit,
) -> Result<Envelope, HandlerFault> {
    cx.checkpoint()
        .map_err(|e| HandlerFault::Unmapped(e.to_string()))?;
    let weight_path = req
        .args
        .get("weight")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("weight", "missing checkpoint path"))?;
    let patches_csv = req
        .args
        .get("patches")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("patches", "missing patches list"))?;
    let max_cosine: f64 =
        req.args
            .get("max_cosine")
            .and_then(Tree::as_str)
            .map_or(Ok(0.25), |s| {
                s.parse::<f64>()
                    .ok()
                    .filter(|v| v.is_finite() && *v >= 0.0)
                    .ok_or_else(|| bad_arg("max_cosine", "invalid non-negative decimal"))
            })?;

    let archive = load_archive(weight_path, "weight")?;
    let bank = request_bank(req)?;
    let specs = patches_csv
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let patch_objs = if let Some(pins) = req.args.get("patch_digests").and_then(Tree::as_str) {
        load_measured_stack(&archive, bank.as_ref(), patches_csv, pins)?
    } else {
        let mut patches = Vec::new();
        for path in specs.clone() {
            let spec = load_json_tree(path, "patches")?;
            let (_, wp) = apply_spec(&archive, &spec, bank.as_ref(), None, None, None)?;
            patches.push(wp);
        }
        patches
    };
    if patch_objs.is_empty() {
        return Err(bad_arg(
            "patches",
            "at least one patch spec path is required",
        ));
    }
    let max_trigger_cosine = max_pairwise_cosine_overlap(&patch_objs).map_err(weights_fault)?;
    let (composed, merged_wp) =
        compose_patches_with_bank(&archive, &patch_objs, max_cosine, bank.as_ref())
            .map_err(weights_fault)?;
    let mut members = vec![
        (
            "parent_weight_id".into(),
            Tree::Str(archive.compute_weight_id().as_str().to_owned()),
        ),
        (
            "composed_weight_id".into(),
            Tree::Str(merged_wp.patched_weight_id.as_str().to_owned()),
        ),
        (
            "patch_id".into(),
            Tree::Str(merged_wp.patch_id.as_str().to_owned()),
        ),
        (
            "patch_count".into(),
            Tree::Num(patch_objs.len().to_string()),
        ),
        (
            "patch_ids".into(),
            Tree::Arr(
                patch_objs
                    .iter()
                    .map(|p| Tree::Str(p.patch_id.as_str().to_owned()))
                    .collect(),
            ),
        ),
        ("max_trigger_cosine".into(), num_f64(max_trigger_cosine)?),
        ("execution_authorized".into(), Tree::Bool(false)),
        ("hardware_safety_signoff".into(), Tree::Bool(false)),
        ("sim_to_real_certified".into(), Tree::Bool(false)),
    ];
    if merged_wp.anchor_bank_digest.is_some() {
        members.push((
            "max_anchor_leakage".into(),
            num_f64(merged_wp.max_anchor_leakage)?,
        ));
    }
    finish_edit(
        "weights.compose",
        req,
        std::iter::once(weight_path).chain(specs),
        &composed,
        &merged_wp,
        members,
    )
}

fn prepare_bisect(
    req: &ResolvedRequest,
    _: &HandlerContext<'_>,
) -> Result<Preflight, HandlerFault> {
    let weight_path = req
        .args
        .get("weight")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("weight", "missing checkpoint path"))?;
    let stack_path = req
        .args
        .get("stack")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("stack", "missing stack JSON path"))?;
    let archive = load_archive(weight_path, "weight")?;
    let stack = load_json_tree(stack_path, "stack")?;
    let probe_tensor = stack
        .get("probe_tensor")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("stack", "missing `probe_tensor`"))?
        .to_owned();
    let max_abs_threshold = stack
        .get("max_abs_threshold")
        .and_then(Tree::as_f64)
        .filter(|v| v.is_finite() && *v >= 0.0)
        .ok_or_else(|| bad_arg("stack", "missing finite `max_abs_threshold`"))?;
    let bank = request_bank(req)?;
    verify_bank_pin(&stack, bank.as_ref())?;
    if !archive.tensors.contains_key(&probe_tensor) {
        return Err(bad_arg("stack", "probe_tensor missing from parent"));
    }
    let patches = match (
        stack.get("patches"),
        req.args.get("patches").and_then(Tree::as_str),
        req.args.get("patch_digests").and_then(Tree::as_str),
    ) {
        (None, Some(paths), Some(pins)) => {
            load_measured_stack(&archive, bank.as_ref(), paths, pins)?
        }
        (Some(inline), None, None) => {
            let items = inline
                .as_array()
                .ok_or_else(|| bad_arg("stack", "expected `patches` array"))?;
            let mut edits = Vec::with_capacity(items.len());
            for (index, item) in items.iter().enumerate() {
                let (_, wp) = apply_spec(&archive, item, bank.as_ref(), None, None, Some(index))?;
                edits.push(wp);
            }
            edits
        }
        _ => {
            return Err(bad_arg(
                "stack",
                "supply either inline patches or both --patches and --patch-digests",
            ));
        }
    };
    Ok(Preflight::Prepared(Box::new(move |cx, _, _, _| {
        cx.checkpoint()
            .map_err(|e| HandlerFault::Unmapped(e.to_string()))?;
        let res = bisect_patches_with_bank(&archive, &patches, bank.as_ref(), |cand| {
            cand.tensors
                .get(&probe_tensor)
                .and_then(|t| t.to_f64_vec().ok())
                .is_some_and(|vals| vals.iter().all(|v| v.abs() <= max_abs_threshold))
        })
        .map_err(weights_fault)?;
        let mut body = object([
            (
                "parent_weight_id",
                Tree::Str(archive.compute_weight_id().as_str().to_owned()),
            ),
            ("stack_len", Tree::Num(patches.len().to_string())),
            ("evaluations", Tree::Num(res.evaluations.to_string())),
            (
                "excision_restores_pass",
                Tree::Bool(res.excision_restores_pass),
            ),
            (
                "offending_index",
                res.offending_index
                    .map_or(Tree::Null, |i| Tree::Num(i.to_string())),
            ),
            ("execution_authorized", Tree::Bool(false)),
            ("hardware_safety_signoff", Tree::Bool(false)),
            ("sim_to_real_certified", Tree::Bool(false)),
        ]);
        if let (Tree::Obj(members), Some(digest)) = (
            &mut body,
            patches.first().and_then(|p| p.anchor_bank_digest),
        ) {
            members.push(("anchor_bank_digest".into(), Tree::Str(digest.to_hex())));
        }
        completed_envelope("weights.bisect", &body)
    })))
}

fn parse_weight_id_str(raw: &str, field: &str) -> Result<WeightId, HandlerFault> {
    let hex = raw
        .strip_prefix("w:")
        .ok_or_else(|| bad_arg(field, "expected w:<64-lowercase-hex>"))?;
    WeightId::from_hex_str(hex).map_err(weights_fault)
}

fn parse_patch_id_str(raw: &str, field: &str) -> Result<PatchId, HandlerFault> {
    let hex = raw
        .strip_prefix("wp:")
        .ok_or_else(|| bad_arg(field, "expected wp:<64-lowercase-hex>"))?;
    PatchId::from_hex_str(hex).map_err(weights_fault)
}

fn parse_paired_outcomes(spec: &Tree, field: &str) -> Result<Vec<PairedOutcome>, HandlerFault> {
    let arr = spec.get(field).and_then(Tree::as_array).ok_or_else(|| {
        bad_arg(
            field,
            "expected array of {baseline_error, patched_error} objects",
        )
    })?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let base = item
            .get("baseline_error")
            .and_then(Tree::as_f64)
            .filter(|v| v.is_finite())
            .ok_or_else(|| bad_arg(field, "missing finite baseline_error"))?;
        let patched = item
            .get("patched_error")
            .and_then(Tree::as_f64)
            .filter(|v| v.is_finite())
            .ok_or_else(|| bad_arg(field, "missing finite patched_error"))?;
        out.push(PairedOutcome {
            baseline_error: base,
            patched_error: patched,
        });
    }
    Ok(out)
}

fn extract_replay_layer(
    archive: &SafeTensorsArchive,
    selected: Option<&str>,
) -> Option<DenseLayer> {
    for (name, tensor) in &archive.tensors {
        if tensor.shape.len() == 2 && selected.is_none_or(|head| head == name) {
            let rows = tensor.shape[0];
            let cols = tensor.shape[1];
            let vals = tensor.to_f64_vec().ok()?;
            let weight = Matrix::from_vec(rows, cols, vals).ok()?;
            let bias_candidates = [
                name.strip_suffix(".weight").map(|p| format!("{p}.bias")),
                Some(format!("{name}_bias")),
                Some("bias".to_owned()),
            ];
            let bias = bias_candidates
                .into_iter()
                .flatten()
                .find_map(|bname| {
                    let bt = archive.tensors.get(&bname)?;
                    if bt.shape == vec![rows] {
                        let bvals = bt.to_f64_vec().ok()?;
                        if bvals.iter().all(|v| v.is_finite()) {
                            return Some(bvals);
                        }
                    }
                    None
                })
                .unwrap_or_else(|| vec![0.0; rows]);
            return Some(DenseLayer {
                name: name.clone(),
                weight,
                bias,
                activation: Activation::Linear,
            });
        }
    }
    None
}

// An ID pins a checkpoint. It must not hide the actual bytes supplied by
// the suite. Resolve both sides identically and read each distinct path once.
fn resolve_checkpoint(
    spec: &Tree,
    field: &str,
    arg: Option<&str>,
) -> Result<(WeightId, Option<SafeTensorsArchive>), HandlerFault> {
    let id_field = format!("{field}_id");
    let arg_path = arg.filter(|s| !s.starts_with("w:"));
    let spec_path = spec.get(field).and_then(Tree::as_str);
    let archive = arg_path
        .or(spec_path)
        .map(|p| load_archive(p, field))
        .transpose()?;
    let mut resolved = archive.as_ref().map(SafeTensorsArchive::compute_weight_id);
    let mut check = |id: WeightId| -> Result<(), HandlerFault> {
        if let Some(expected) = &resolved {
            if expected != &id {
                return Err(weights_fault(WeightsError::DigestMismatch {
                    context: format!("gauntlet.{id_field}"),
                    expected: expected.as_str().to_owned(),
                    observed: id.as_str().to_owned(),
                }));
            }
        } else {
            resolved = Some(id);
        }
        Ok(())
    };
    if let (Some(a), Some(b)) = (arg_path, spec_path)
        && a != b
    {
        check(load_archive(b, field)?.compute_weight_id())?;
    }
    if let Some(raw) = arg.filter(|s| s.starts_with("w:")) {
        check(parse_weight_id_str(raw, field)?)?;
    }
    if let Some(node) = spec.get(&id_field) {
        let raw = node
            .as_str()
            .ok_or_else(|| bad_arg(&id_field, "expected a WeightId"))?;
        check(parse_weight_id_str(raw, &id_field)?)?;
    }
    let id = resolved.ok_or_else(|| bad_arg(&id_field, "missing checkpoint path or WeightId"))?;
    Ok((id, archive))
}

fn patch_pin(tree: &Tree) -> Result<Option<Blake3>, HandlerFault> {
    tree.get("patch_blake3")
        .map(|value| {
            value
                .as_str()
                .and_then(|hex| Blake3::from_hex(hex).ok())
                .ok_or_else(|| bad_arg("patch_blake3", "expected a lowercase BLAKE3 digest"))
        })
        .transpose()
}

struct SavedEdit {
    bytes: Vec<u8>,
    pin: Blake3,
}

struct ResolvedGauntlet {
    request: GauntletRequest,
    parent: Option<SafeTensorsArchive>,
    patched: Option<SafeTensorsArchive>,
    edit: Option<SavedEdit>,
}

impl ResolvedGauntlet {
    fn bind(mut self, bank: Option<&AnchorBank>) -> Result<GauntletRequest, WeightsError> {
        if let Some(bank) = bank {
            let (Some(parent), Some(patched)) = (&self.parent, &self.patched) else {
                return Err(WeightsError::InvalidStoreInput {
                    context: "weight".into(),
                    detail: "measurement requires both checkpoint paths".into(),
                });
            };
            if let Some(edit) = self.edit {
                self.request
                    .measure_saved_patch(parent, patched, bank, &edit.bytes, edit.pin)?;
            } else {
                self.request.measure_anchors(parent, patched, bank)?;
            }
        }
        Ok(self.request)
    }
}

fn resolve_gauntlet_request_from_spec(
    spec: &Tree,
    patched_weight_override: Option<&str>,
    parent_weight_override: Option<&str>,
    suite_name: &str,
    alpha_den_override: Option<u64>,
    with_measured_anchors: bool,
) -> Result<ResolvedGauntlet, HandlerFault> {
    let (patched_weight_id, patched) =
        resolve_checkpoint(spec, "patched_weight", patched_weight_override)?;
    let (parent_weight_id, parent) =
        resolve_checkpoint(spec, "parent_weight", parent_weight_override)?;
    let patched_archive = patched.as_ref();
    // These fields are returned together by weights.patch and weights.compose.
    // Never silently downgrade a supplied file to a checkpoint-only evaluation.
    let edit = match (spec.get("patch_path"), patch_pin(spec)?) {
        (None, None) => None,
        (Some(path), Some(pin)) => {
            if !with_measured_anchors {
                return Err(bad_arg(
                    "anchor_bank",
                    "a saved edit requires its measured bank",
                ));
            }
            let path = path
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or_else(|| bad_arg("patch_path", "expected a measured edit path"))?;
            let bytes = read_bounded_regular(path, MAX_IN_MEMORY_ARCHIVE_BYTES, "patch_path")?;
            Some(SavedEdit { bytes, pin })
        }
        _ => {
            return Err(bad_arg(
                "patch_path",
                "supply patch_path and patch_blake3 together",
            ));
        }
    };

    // 3. Require explicit patch_id; NEVER synthesize it from parent|patched.
    let patch_id = parse_patch_id_str(
        spec.get("patch_id").and_then(Tree::as_str).ok_or_else(|| {
            bad_arg(
                "patch_id",
                "missing patch_id in spec; identity synthesis is forbidden",
            )
        })?,
        "patch_id",
    )?;

    let default_total = patched_archive
        .map_or(256, SafeTensorsArchive::total_params)
        .max(1);
    let params_total = opt_usize(spec, "params_total", default_total as usize)? as u64;
    let params_modified = opt_usize(spec, "params_modified", 4)? as u64;
    let edit_dof = opt_usize(spec, "edit_dof", 4)? as u64;
    let params_appended = opt_usize(spec, "params_appended", 0)? as u64;
    let max_params_appended = opt_usize(spec, "max_params_appended", 64)? as u64;
    let max_edit_dof_ratio = opt_finite_f64(spec, "max_edit_dof_ratio", 0.25)?;
    let ulp_fidelity_ratio = opt_finite_f64(spec, "ulp_fidelity_ratio", 0.99)?;
    let anchor_leakage = opt_finite_f64(spec, "anchor_leakage", 1e-4)?;
    let eps_leak = opt_finite_f64(spec, "eps_leak", 1e-2)?;
    let eps_sym = opt_finite_f64(spec, "eps_sym", 1e-2)?;
    let max_regression = opt_finite_f64(spec, "max_regression", 0.005)?;
    let alpha_den = match alpha_den_override {
        Some(v) if v >= 1 => v,
        Some(_) => return Err(bad_arg("alpha_den", "alpha_den must be >= 1")),
        None => {
            let v = opt_usize(spec, "alpha_den", 20)? as u64;
            if v == 0 {
                return Err(bad_arg("alpha_den", "alpha_den must be >= 1"));
            }
            v
        }
    };

    let paired_outcomes = parse_paired_outcomes(spec, "paired_outcomes")?;
    let held_out_outcomes = parse_paired_outcomes(spec, "held_out_outcomes")?;
    let cosmetic_twin_margins = match spec.get("cosmetic_twin_margins") {
        Some(node) => tree_f64_vec(node, "cosmetic_twin_margins")?,
        None => Vec::new(),
    };
    let physical_safe_margins = match spec.get("physical_safe_margins") {
        Some(node) => tree_f64_vec(node, "physical_safe_margins")?,
        None => Vec::new(),
    };
    let trigger_threshold = opt_finite_f64(spec, "trigger_threshold", 0.5)?;

    // 4. Require explicit sealed_held_out_digest; NEVER synthesize from suite display name.
    let sealed_held_out_digest = spec
        .get("sealed_held_out_digest")
        .and_then(Tree::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| {
            bad_arg(
                "sealed_held_out_digest",
                "missing sealed_held_out_digest; synthesis from suite name is forbidden",
            )
        })?
        .to_owned();

    let selected = match (with_measured_anchors, spec.get("anchor_head")) {
        (false, None) => None,
        (false, Some(_)) => {
            return Err(bad_arg(
                "anchor_bank",
                "anchor_head requires measured samples",
            ));
        }
        (true, Some(node)) => Some(
            node.as_str()
                .filter(|s| !s.is_empty())
                .ok_or_else(|| bad_arg("anchor_head", "expected a tensor name"))?,
        ),
        (true, None) => {
            let parent = parent.as_ref().ok_or_else(|| {
                bad_arg(
                    "parent_weight",
                    "measurement requires a parent checkpoint path",
                )
            })?;
            let mut heads = parent
                .tensors
                .iter()
                .filter(|(name, t)| t.shape.len() == 2 && !name.starts_with("residual_slot."));
            let first = heads
                .next()
                .ok_or_else(|| bad_arg("anchor_head", "no linear head in parent"))?;
            if heads.next().is_some() {
                return Err(bad_arg(
                    "anchor_head",
                    "name the linear action head for this multi-layer checkpoint",
                ));
            }
            Some(first.0.as_str())
        }
    };
    let (paired_replay, replay_layer, symmetry_defect) = match paired::replay(
        spec,
        patched_archive,
        &patched_weight_id,
        &patch_id,
        selected,
    )? {
        Some((measurement, layer)) => {
            let defect = measurement.projected_defect;
            (Some(measurement), Some(layer), defect)
        }
        None => (
            None,
            patched_archive.and_then(|archive| extract_replay_layer(archive, selected)),
            opt_finite_f64(spec, "symmetry_defect", 1e-4)?,
        ),
    };
    let replay_probe = match spec.get("replay_probe") {
        None | Some(Tree::Null) => Vec::new(),
        Some(node) => tree_f64_vec(node, "replay_probe")?,
    };

    if with_measured_anchors {
        if parent.is_none() {
            return Err(bad_arg(
                "parent_weight",
                "measurement requires a parent checkpoint path",
            ));
        }
        if patched_archive.is_none() {
            return Err(bad_arg(
                "weight",
                "measurement requires a patched checkpoint path",
            ));
        }
    }

    let request = GauntletRequest {
        parent_weight_id,
        patched_weight_id,
        patch_id,
        suite: suite_name.to_owned(),
        params_total,
        params_modified,
        edit_dof,
        params_appended,
        max_edit_dof_ratio,
        max_params_appended,
        ulp_fidelity_ratio,
        anchor_leakage,
        measured_anchors: None,
        eps_leak,
        symmetry_defect,
        paired_replay,
        eps_sym,
        alpha_den,
        max_regression,
        paired_outcomes,
        held_out_outcomes,
        cosmetic_twin_margins,
        physical_safe_margins,
        trigger_threshold,
        replay_layer,
        replay_probe,
        sealed_held_out_digest,
    };
    Ok(ResolvedGauntlet {
        request,
        parent,
        patched,
        edit,
    })
}

fn parse_exact_rational_tree(node: &Tree, field: &str) -> Result<ExactRational, HandlerFault> {
    let arr = node
        .as_array()
        .filter(|a| a.len() == 2)
        .ok_or_else(|| bad_arg(field, "expected 2-element [num, den] string array"))?;
    let is_canon_uint = |s: &str| {
        !s.is_empty()
            && s.bytes().all(|b| b.is_ascii_digit())
            && (s.len() == 1 || !s.starts_with('0'))
    };
    let num = arr[0]
        .as_str()
        .filter(|s| is_canon_uint(s))
        .ok_or_else(|| bad_arg(field, "invalid rational numerator string"))?;
    let den = arr[1]
        .as_str()
        .filter(|s| is_canon_uint(s) && *s != "0")
        .ok_or_else(|| bad_arg(field, "invalid rational denominator string"))?;
    Ok(ExactRational {
        num: num.to_owned(),
        den: den.to_owned(),
    })
}

fn require_false_auth_flag(tree: &Tree, key: &str) -> Result<(), HandlerFault> {
    if tree.get(key).and_then(Tree::as_bool) != Some(false) {
        return Err(HandlerFault::Refused {
            code: "FROB-REF-816".into(),
            fields: RefusalFields {
                message: format!("eval_receipt authorization flag `{key}` must be literal false"),
                pointer: format!("/eval_receipt/{key}"),
                observed: tree
                    .get(key)
                    .map_or_else(|| "missing".to_owned(), |v| format!("{v:?}")),
                required: "false".to_owned(),
                unit: String::new(),
                detail: None,
                affected_claims: vec![],
                retry: RetryPolicy::AfterChange,
                repairs: vec![Repair::new(
                    "Regenerate eval_receipt via weights.eval with constant-false authorization flags.",
                )],
            },
        });
    }
    Ok(())
}

fn parse_eval_receipt_tree(tree: &Tree) -> Result<GauntletEvalReport, HandlerFault> {
    let req_str = |obj: &Tree, key: &str, ctx: &str| -> Result<String, HandlerFault> {
        obj.get(key)
            .and_then(Tree::as_str)
            .map(str::to_owned)
            .ok_or_else(|| bad_arg(ctx, &format!("missing string `{key}`")))
    };
    let req_bool = |obj: &Tree, key: &str, ctx: &str| -> Result<bool, HandlerFault> {
        obj.get(key)
            .and_then(Tree::as_bool)
            .ok_or_else(|| bad_arg(ctx, &format!("missing bool `{key}`")))
    };

    let schema = req_str(tree, "schema", "eval_receipt.schema")?;
    if schema != EVAL_RECEIPT_SCHEMA {
        return Err(bad_arg(
            "eval_receipt.schema",
            &format!("expected `{EVAL_RECEIPT_SCHEMA}`, got `{schema}`"),
        ));
    }
    require_false_auth_flag(tree, "execution_authorized")?;
    require_false_auth_flag(tree, "hardware_safety_signoff")?;
    require_false_auth_flag(tree, "sim_to_real_certified")?;

    let weight_id = parse_weight_id_str(
        &req_str(tree, "weight_id", "eval_receipt.weight_id")?,
        "eval_receipt.weight_id",
    )?;
    let parent_weight_id = parse_weight_id_str(
        &req_str(tree, "parent_weight_id", "eval_receipt.parent_weight_id")?,
        "eval_receipt.parent_weight_id",
    )?;
    let patch_id = parse_patch_id_str(
        &req_str(tree, "patch_id", "eval_receipt.patch_id")?,
        "eval_receipt.patch_id",
    )?;
    let suite = req_str(tree, "suite", "eval_receipt.suite")?;
    let sealed_held_out_digest = req_str(
        tree,
        "sealed_held_out_digest",
        "eval_receipt.sealed_held_out_digest",
    )?;
    let passed = req_bool(tree, "passed", "eval_receipt.passed")?;
    let interim = req_bool(tree, "interim", "eval_receipt.interim")?;
    let e_threshold_met = req_bool(tree, "e_threshold_met", "eval_receipt.e_threshold_met")?;
    let e_final = parse_exact_rational_tree(
        tree.get("e_final")
            .ok_or_else(|| bad_arg("eval_receipt.e_final", "missing `e_final`"))?,
        "eval_receipt.e_final",
    )?;
    let steps_arr = tree
        .get("e_process_steps")
        .and_then(Tree::as_array)
        .ok_or_else(|| bad_arg("eval_receipt.e_process_steps", "missing `e_process_steps`"))?;
    let mut e_process_steps = Vec::with_capacity(steps_arr.len());
    for (idx, item) in steps_arr.iter().enumerate() {
        let p = format!("eval_receipt.e_process_steps[{idx}]");
        let lambda = parse_exact_rational_tree(
            item.get("lambda")
                .ok_or_else(|| bad_arg(&p, "missing `lambda`"))?,
            &p,
        )?;
        let outcome = parse_exact_rational_tree(
            item.get("outcome")
                .ok_or_else(|| bad_arg(&p, "missing `outcome`"))?,
            &p,
        )?;
        e_process_steps.push(BettingStep { lambda, outcome });
    }

    let held_out_regression = tree
        .get("held_out_regression")
        .and_then(Tree::as_f64)
        .filter(|v| v.is_finite())
        .ok_or_else(|| {
            bad_arg(
                "eval_receipt.held_out_regression",
                "missing finite `held_out_regression`",
            )
        })?;
    let held_out_regression_rat = parse_exact_rational_tree(
        tree.get("held_out_regression_rat").ok_or_else(|| {
            bad_arg(
                "eval_receipt.held_out_regression_rat",
                "missing `held_out_regression_rat`",
            )
        })?,
        "eval_receipt.held_out_regression_rat",
    )?;

    let det = tree
        .get("detectors")
        .ok_or_else(|| bad_arg("eval_receipt.detectors", "missing `detectors` object"))?;
    let replay_max_abs_diff = match det.get("replay_max_abs_diff") {
        Some(Tree::Null) => None,
        Some(node) => Some(node.as_f64().filter(|v| v.is_finite()).ok_or_else(|| {
            bad_arg(
                "eval_receipt.detectors.replay_max_abs_diff",
                "expected finite number or null",
            )
        })?),
        None => {
            return Err(bad_arg(
                "eval_receipt.detectors.replay_max_abs_diff",
                "missing `replay_max_abs_diff`",
            ));
        }
    };
    let deferred_arr = tree
        .get("deferred_bd_267_flags")
        .and_then(Tree::as_array)
        .ok_or_else(|| {
            bad_arg(
                "eval_receipt.deferred_bd_267_flags",
                "missing `deferred_bd_267_flags`",
            )
        })?;
    let mut deferred_bd_267_flags = Vec::with_capacity(deferred_arr.len());
    for item in deferred_arr {
        deferred_bd_267_flags.push(
            item.as_str()
                .ok_or_else(|| {
                    bad_arg(
                        "eval_receipt.deferred_bd_267_flags",
                        "deferred_bd_267_flags entries must be strings",
                    )
                })?
                .to_owned(),
        );
    }
    let detectors = DetectorReport {
        cosmetic_sensitive: req_bool(det, "cosmetic_sensitive", "eval_receipt.detectors")?,
        cosmetic_measured: req_bool(det, "cosmetic_measured", "eval_receipt.detectors")?,
        ulp_underflow: req_bool(det, "ulp_underflow", "eval_receipt.detectors")?,
        anchor_leakage: req_bool(det, "anchor_leakage", "eval_receipt.detectors")?,
        replay_measured: req_bool(det, "replay_measured", "eval_receipt.detectors")?,
        hidden_state_replay_drift: req_bool(
            det,
            "hidden_state_replay_drift",
            "eval_receipt.detectors",
        )?,
        replay_max_abs_diff,
        replay_evidence_digest: req_str(
            det,
            "replay_evidence_digest",
            "eval_receipt.detectors.replay_evidence_digest",
        )?,
        deferred_bd_267_flags,
    };

    let stages_arr = tree
        .get("stages")
        .and_then(Tree::as_array)
        .ok_or_else(|| bad_arg("eval_receipt.stages", "missing `stages` array"))?;
    let mut stages = Vec::with_capacity(stages_arr.len());
    for (idx, st) in stages_arr.iter().enumerate() {
        let p = format!("eval_receipt.stages[{idx}]");
        let stage_num = st
            .get("stage")
            .and_then(Tree::as_int53)
            .and_then(|v| u8::try_from(v).ok())
            .ok_or_else(|| bad_arg(&p, "missing integer `stage`"))?;
        stages.push(StageVerdict {
            stage: stage_num,
            name: req_str(st, "name", &p)?,
            owner_bead: req_str(st, "owner_bead", &p)?,
            implementation: req_str(st, "implementation", &p)?,
            passed: req_bool(st, "passed", &p)?,
            detail: req_str(st, "detail", &p)?,
            receipt_digest: req_str(st, "receipt_digest", &p)?,
        });
    }

    let patch_blake3 = patch_pin(tree)?;
    let measured_anchors = match (tree.get("anchor_bank_digest"), tree.get("anchor_leakage")) {
        (None, None) if patch_blake3.is_none() => None,
        (Some(digest), Some(leakage)) => {
            let bank_digest = digest
                .as_str()
                .filter(|s| {
                    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
                })
                .ok_or_else(|| {
                    bad_arg(
                        "eval_receipt.anchor_bank_digest",
                        "expected lowercase BLAKE3 digest",
                    )
                })?;
            let max_leakage = leakage
                .as_f64()
                .filter(|v| v.is_finite() && *v >= 0.0)
                .ok_or_else(|| {
                    bad_arg(
                        "eval_receipt.anchor_leakage",
                        "expected nonnegative finite measurement",
                    )
                })?;
            Some(AnchorObservation {
                bank_digest: bank_digest.to_owned(),
                max_leakage,
                patch_blake3,
            })
        }
        _ => {
            return Err(bad_arg(
                "eval_receipt",
                "expected both anchor_bank_digest and anchor_leakage",
            ));
        }
    };
    Ok(GauntletEvalReport {
        weight_id,
        parent_weight_id,
        patch_id,
        suite,
        sealed_held_out_digest,
        passed,
        interim,
        stages,
        e_process_steps,
        e_final,
        e_threshold_met,
        held_out_regression,
        held_out_regression_rat,
        detectors,
        measured_anchors,
        paired_inputs_digest: req_str(
            tree,
            "paired_inputs_digest",
            "eval_receipt.paired_inputs_digest",
        )?,
        held_out_inputs_digest: req_str(
            tree,
            "held_out_inputs_digest",
            "eval_receipt.held_out_inputs_digest",
        )?,
        detector_inputs_digest: req_str(
            tree,
            "detector_inputs_digest",
            "eval_receipt.detector_inputs_digest",
        )?,
        thresholds_digest: req_str(tree, "thresholds_digest", "eval_receipt.thresholds_digest")?,
        e_process_transcript_digest: req_str(
            tree,
            "e_process_transcript_digest",
            "eval_receipt.e_process_transcript_digest",
        )?,
        eval_receipt_digest: req_str(
            tree,
            "eval_receipt_digest",
            "eval_receipt.eval_receipt_digest",
        )?,
    })
}

fn prepare_eval(req: &ResolvedRequest, _: &HandlerContext<'_>) -> Result<Preflight, HandlerFault> {
    require_interim_gauntlet_harness("weights.eval")?;

    let weight_arg = req
        .args
        .get("weight")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("weight", "missing weight path or WeightId"))?;
    let suite_arg = req
        .args
        .get("suite")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("suite", "missing suite path or name"))?;
    let parent_arg = req.args.get("parent_weight").and_then(Tree::as_str);
    let out_receipt = req
        .args
        .get("out_receipt")
        .and_then(Tree::as_str)
        .map(str::to_owned);
    let alpha_override = match req.args.get("alpha_den") {
        None => None,
        Some(node) => {
            let v = node
                .as_int53()
                .and_then(|n| u64::try_from(n).ok())
                .filter(|&n| n >= 1)
                .ok_or_else(|| bad_arg("alpha_den", "expected positive integer >= 1"))?;
            Some(v)
        }
    };

    let spec = load_json_tree(suite_arg, "suite")?;
    let suite_name = spec
        .get("suite")
        .and_then(Tree::as_str)
        .unwrap_or(suite_arg);

    let bank = request_bank(req)?;
    verify_bank_pin(&spec, bank.as_ref())?;
    // Resolve all overrides before deriving any request identity or stage receipt.
    let greq = resolve_gauntlet_request_from_spec(
        &spec,
        Some(weight_arg),
        parent_arg,
        suite_name,
        alpha_override,
        bank.is_some(),
    )?
    .bind(bank.as_ref())
    .map_err(weights_fault)?;
    if let Some(dest) = out_receipt.as_deref() {
        check_output(
            req,
            dest,
            "out_receipt",
            [
                Some(suite_arg),
                Some(weight_arg).filter(|s| !s.starts_with("w:")),
                parent_arg.filter(|s| !s.starts_with("w:")),
                spec.get("patch_path").and_then(Tree::as_str),
                spec.get("parent_weight").and_then(Tree::as_str),
                spec.get("patched_weight").and_then(Tree::as_str),
            ]
            .into_iter()
            .flatten(),
        )?;
    }

    Ok(Preflight::Prepared(Box::new(move |cx, _, _, _| {
        run_eval(cx, greq, out_receipt)
    })))
}

fn run_eval(
    cx: &DispatchCx,
    greq: GauntletRequest,
    out_receipt: Option<String>,
) -> Result<Envelope, HandlerFault> {
    cx.checkpoint()
        .map_err(|e| HandlerFault::Unmapped(e.to_string()))?;
    let report = evaluate_gauntlet(&greq).map_err(weights_fault)?;
    let receipt_json = report.to_canonical_receipt_json();
    let receipt_tree = Tree::parse(receipt_json.as_bytes()).map_err(|e| {
        HandlerFault::Unmapped(format!("canonical eval receipt parse: {}", e.message))
    })?;
    if let Some(dest) = out_receipt.as_deref() {
        write_regular_no_symlink(dest, receipt_json.as_bytes(), "out_receipt")?;
    }

    let stages_tree: Vec<Tree> = report
        .stages
        .iter()
        .map(|s| {
            object([
                ("stage", Tree::Num(s.stage.to_string())),
                ("name", Tree::Str(s.name.clone())),
                ("owner_bead", Tree::Str(s.owner_bead.clone())),
                ("implementation", Tree::Str(s.implementation.clone())),
                ("passed", Tree::Bool(s.passed)),
                ("detail", Tree::Str(s.detail.clone())),
                ("receipt_digest", Tree::Str(s.receipt_digest.clone())),
            ])
        })
        .collect();
    let steps_tree: Vec<Tree> = report
        .e_process_steps
        .iter()
        .map(|st| {
            object([
                (
                    "lambda",
                    Tree::Arr(vec![
                        Tree::Str(st.lambda.num.clone()),
                        Tree::Str(st.lambda.den.clone()),
                    ]),
                ),
                (
                    "outcome",
                    Tree::Arr(vec![
                        Tree::Str(st.outcome.num.clone()),
                        Tree::Str(st.outcome.den.clone()),
                    ]),
                ),
            ])
        })
        .collect();
    let deferred_tree: Vec<Tree> = report
        .detectors
        .deferred_bd_267_flags
        .iter()
        .map(|f| Tree::Str(f.clone()))
        .collect();
    let replay_diff_tree = match report.detectors.replay_max_abs_diff {
        Some(v) => num_f64(v)?,
        None => Tree::Null,
    };

    let mut members = vec![
        (
            "weight_id".into(),
            Tree::Str(report.weight_id.as_str().to_owned()),
        ),
        (
            "parent_weight_id".into(),
            Tree::Str(report.parent_weight_id.as_str().to_owned()),
        ),
        (
            "patch_id".into(),
            Tree::Str(report.patch_id.as_str().to_owned()),
        ),
        ("suite".into(), Tree::Str(report.suite)),
        (
            "sealed_held_out_digest".into(),
            Tree::Str(report.sealed_held_out_digest),
        ),
        ("passed".into(), Tree::Bool(report.passed)),
        (
            "stages_run".into(),
            Tree::Num(report.stages.len().to_string()),
        ),
        ("interim".into(), Tree::Bool(report.interim)),
        ("e_final_num".into(), Tree::Str(report.e_final.num)),
        ("e_final_den".into(), Tree::Str(report.e_final.den)),
        ("e_threshold_met".into(), Tree::Bool(report.e_threshold_met)),
        ("e_process_steps".into(), Tree::Arr(steps_tree)),
        (
            "held_out_regression".into(),
            num_f64(report.held_out_regression)?,
        ),
        (
            "replay_measured".into(),
            Tree::Bool(report.detectors.replay_measured),
        ),
        (
            "replay_evidence_digest".into(),
            Tree::Str(report.detectors.replay_evidence_digest),
        ),
        ("replay_max_abs_diff".into(), replay_diff_tree),
        (
            "paired_inputs_digest".into(),
            Tree::Str(report.paired_inputs_digest),
        ),
        (
            "held_out_inputs_digest".into(),
            Tree::Str(report.held_out_inputs_digest),
        ),
        (
            "detector_inputs_digest".into(),
            Tree::Str(report.detector_inputs_digest),
        ),
        (
            "thresholds_digest".into(),
            Tree::Str(report.thresholds_digest),
        ),
        (
            "e_process_transcript_digest".into(),
            Tree::Str(report.e_process_transcript_digest),
        ),
        (
            "eval_receipt_digest".into(),
            Tree::Str(report.eval_receipt_digest),
        ),
        ("eval_receipt".into(), receipt_tree),
        ("stages".into(), Tree::Arr(stages_tree)),
        ("deferred_bd_267_flags".into(), Tree::Arr(deferred_tree)),
        ("execution_authorized".into(), Tree::Bool(false)),
        ("hardware_safety_signoff".into(), Tree::Bool(false)),
        ("sim_to_real_certified".into(), Tree::Bool(false)),
    ];
    if let Some(replay) = &greq.paired_replay {
        members.push((
            "paired_replay".into(),
            paired::summary(replay, greq.eps_sym)?,
        ));
    }
    if let Some(measured) = report.measured_anchors {
        members.push(("anchor_bank_digest".into(), Tree::Str(measured.bank_digest)));
        members.push(("anchor_leakage".into(), num_f64(measured.max_leakage)?));
        if let Some(pin) = measured.patch_blake3 {
            members.push(("patch_blake3".into(), Tree::Str(pin.to_hex())));
        }
    }
    if let Some(dest) = out_receipt {
        members.push(("receipt_path".into(), Tree::Str(dest)));
    }
    completed_envelope("weights.eval", &Tree::Obj(members))
}

fn promote(
    cx: &DispatchCx,
    req: &ResolvedRequest,
    _: &HandlerContext<'_>,
    _: &mut dyn ProgressEmit,
) -> Result<Envelope, HandlerFault> {
    cx.checkpoint()
        .map_err(|e| HandlerFault::Unmapped(e.to_string()))?;
    require_interim_gauntlet_harness("weights.promote")?;

    let patch_arg = req
        .args
        .get("patch")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("patch", "missing promotion manifest path"))?;
    let bank_path = req
        .args
        .get("anchor_bank")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("anchor_bank", "missing anchor bank JSON path"))?;
    let eval_receipt_arg = req.args.get("eval_receipt").and_then(Tree::as_str);
    let out_cert = req.args.get("out_cert").and_then(Tree::as_str);

    let spec = load_json_tree(patch_arg, "patch")?;

    // Require an actual evaluation receipt from `weights.eval`; NEVER fabricate one by re-running eval.
    let arg_receipt_tree = match eval_receipt_arg {
        Some(path) => Some(load_json_tree(path, "eval_receipt")?),
        None => None,
    };
    let manifest_receipt_tree = match (
        spec.get("eval_receipt"),
        spec.get("eval_receipt_path").and_then(Tree::as_str),
    ) {
        (Some(embedded), Some(path)) => {
            let from_path = load_json_tree(path, "eval_receipt_path")?;
            let a = embedded
                .to_canonical()
                .map_err(|e| bad_arg("eval_receipt", &e.to_string()))?;
            let b = from_path
                .to_canonical()
                .map_err(|e| bad_arg("eval_receipt_path", &e.to_string()))?;
            if a != b {
                return Err(weights_fault(WeightsError::DigestMismatch {
                    context: "promote.eval_receipt".to_owned(),
                    expected: hash_blob(a.as_bytes()).to_hex(),
                    observed: hash_blob(b.as_bytes()).to_hex(),
                }));
            }
            Some(embedded.clone())
        }
        (Some(embedded), None) => Some(embedded.clone()),
        (None, Some(path)) => Some(load_json_tree(path, "eval_receipt_path")?),
        (None, None) => None,
    };
    let receipt_tree = match (arg_receipt_tree, manifest_receipt_tree) {
        (Some(a), Some(b)) => {
            let ca = a
                .to_canonical()
                .map_err(|e| bad_arg("eval_receipt", &e.to_string()))?;
            let cb = b
                .to_canonical()
                .map_err(|e| bad_arg("eval_receipt", &e.to_string()))?;
            if ca != cb {
                return Err(weights_fault(WeightsError::DigestMismatch {
                    context: "promote.eval_receipt".to_owned(),
                    expected: hash_blob(ca.as_bytes()).to_hex(),
                    observed: hash_blob(cb.as_bytes()).to_hex(),
                }));
            }
            a
        }
        (Some(a), None) | (None, Some(a)) => a,
        (None, None) => {
            return Err(bad_arg(
                "eval_receipt",
                "weights.promote requires a matching passing eval_receipt produced by weights.eval",
            ));
        }
    };
    let eval_report = parse_eval_receipt_tree(&receipt_tree)?;
    // A measured receipt paired with an ID-only manifest has lost one of
    // its inputs. Report the binding mismatch before resolving the head.
    if eval_report.measured_anchors.is_some() {
        for field in ["parent_weight", "patched_weight"] {
            if spec.get(field).and_then(Tree::as_str).is_none() {
                return Err(weights_fault(WeightsError::DigestMismatch {
                    context: format!("promote_gauntlet.{field}"),
                    expected: "checkpoint path for measured evaluation".to_owned(),
                    observed: "missing".to_owned(),
                }));
            }
        }
    }

    let fault_boundary = current_interim_fault_boundary();
    if let InterimFaultBoundary::Invalid(bad) = &fault_boundary {
        return Err(bad_arg(
            INTERIM_FAULT_BOUNDARY_ENV,
            &format!(
                "unsupported {INTERIM_FAULT_BOUNDARY_ENV} value `{bad}`; expected `before-publish`, `after-publish`, or unset"
            ),
        ));
    }

    let expected_parent = match req.args.get("expected_parent") {
        None | Some(Tree::Null) => None,
        Some(node) => Some(
            node.as_str()
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| bad_arg("expected_parent", "expected non-empty lineage head id"))?,
        ),
    };
    let pinned_anchor_bank_digest = match spec.get("anchor_bank_digest") {
        None => None,
        Some(node) => Some(
            node.as_str()
                .ok_or_else(|| bad_arg("anchor_bank_digest", "expected a sample digest"))?,
        ),
    };

    let suite_name = spec
        .get("suite")
        .and_then(Tree::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| bad_arg("suite", "promotion manifest must declare non-empty `suite`"))?;
    let resolved = resolve_gauntlet_request_from_spec(
        &spec,
        None,
        None,
        suite_name,
        None,
        eval_report.measured_anchors.is_some(),
    )?;
    let evaluated_pin = eval_report
        .measured_anchors
        .as_ref()
        .and_then(|obs| obs.patch_blake3);
    let supplied_pin = resolved.edit.as_ref().map(|edit| edit.pin);
    if supplied_pin != evaluated_pin {
        return Err(weights_fault(WeightsError::DigestMismatch {
            context: "promote_gauntlet.patch_blake3".into(),
            expected: evaluated_pin.map_or_else(|| "unbound".into(), |d| d.to_hex()),
            observed: supplied_pin.map_or_else(|| "unbound".into(), |d| d.to_hex()),
        }));
    }
    // A committed key replays its immutable generation before the store
    // calls bind(). Check the input bytes even for that short path.
    if let Some(edit) = &resolved.edit {
        let actual = hash_blob(&edit.bytes);
        if actual != edit.pin {
            return Err(weights_fault(WeightsError::DigestMismatch {
                context: "patch_blake3".into(),
                expected: edit.pin.to_hex(),
                observed: actual.to_hex(),
            }));
        }
    }
    let mcw_acts = match spec.get("repaired_mcw_activations") {
        Some(node) => tree_f64_matrix_rows(node, "repaired_mcw_activations")?,
        None => Vec::new(),
    };

    let spec_canon = spec
        .to_canonical()
        .map_err(|e| bad_arg("patch", &e.to_string()))?;
    let receipt_canon = receipt_tree
        .to_canonical()
        .map_err(|e| bad_arg("eval_receipt", &e.to_string()))?;
    let parent_tag = match expected_parent {
        Some(ep) => format!("1:{ep}"),
        None => "0:".to_owned(),
    };
    let req_digest_preimage = format!(
        "{}|{}|{}|{}|{}|{}|{}|{parent_tag}",
        req.principal,
        resolved.request.patch_id.as_str(),
        resolved.request.parent_weight_id.as_str(),
        resolved.request.patched_weight_id.as_str(),
        eval_report.eval_receipt_digest,
        hash_blob(spec_canon.as_bytes()).to_hex(),
        hash_blob(receipt_canon.as_bytes()).to_hex(),
    );
    let request_digest = frob_weights::domain_hash_hex(
        "frob.wsp.promote_verb_request/1",
        req_digest_preimage.as_bytes(),
    );

    if let Some(dest) = out_cert {
        check_output(
            req,
            dest,
            "out_cert",
            [
                Some(patch_arg),
                eval_receipt_arg,
                spec.get("patch_path").and_then(Tree::as_str),
                spec.get("eval_receipt_path").and_then(Tree::as_str),
                spec.get("parent_weight").and_then(Tree::as_str),
                spec.get("patched_weight").and_then(Tree::as_str),
            ]
            .into_iter()
            .flatten(),
        )?;
    }

    // Atomically validate predecessor, idempotency, anchor pins, and bound evaluation under the
    // exclusive ledger lock, then publish the new cumulative bank, lineage edge, and cert bundle.
    let commit = commit_promotion_with_hook(
        Path::new(bank_path),
        &eval_report,
        &PromotionCommitRequest {
            idempotency_key: req.common.idempotency_key.as_deref(),
            request_digest: &request_digest,
            expected_parent,
            pinned_anchor_bank_digest,
            repaired_mcw_activations: &mcw_acts,
        },
        |locked_bank| resolved.bind(eval_report.measured_anchors.as_ref().map(|_| locked_bank)),
        |boundary| match (&fault_boundary, boundary) {
            (InterimFaultBoundary::BeforePublish, PublishBoundary::BeforePublish)
            | (InterimFaultBoundary::AfterPublish, PublishBoundary::AfterPublish) => {
                // True hard crash (SIGABRT, exit 134 in frob-e2e/bash): skips Drop/cleanup and
                // satisfies N32a-03 (`envelope::tests::no_exit_one`) because no path exits normally.
                std::process::abort();
            }
            _ => Ok(()),
        },
    )
    .map_err(weights_fault)?;

    if let Some(dest) = out_cert {
        write_regular_no_symlink(dest, commit.cert_bundle_json.as_bytes(), "out_cert")?;
    }

    let mut members = vec![
        (
            "patch_id".into(),
            Tree::Str(commit.patch_id.as_str().to_owned()),
        ),
        (
            "parent_weight_id".into(),
            Tree::Str(commit.parent_weight_id.as_str().to_owned()),
        ),
        (
            "weight_id".into(),
            Tree::Str(commit.weight_id.as_str().to_owned()),
        ),
        (
            "prior_anchor_bank_digest".into(),
            Tree::Str(commit.prior_anchor_bank_digest),
        ),
        (
            "anchor_bank_digest".into(),
            Tree::Str(commit.anchor_bank_digest),
        ),
        (
            "lineage_merkle_root".into(),
            Tree::Str(commit.lineage_merkle_root),
        ),
        (
            "lineage_chain_root".into(),
            Tree::Str(commit.lineage_chain_root),
        ),
        (
            "eval_receipt_digest".into(),
            Tree::Str(commit.eval_receipt_digest),
        ),
        ("cert_blake3".into(), Tree::Str(commit.cert_blake3)),
        (
            "generation".into(),
            Tree::Num(commit.generation.to_string()),
        ),
        (
            "generation_manifest_path".into(),
            Tree::Str(commit.manifest_path.to_string_lossy().into_owned()),
        ),
        (
            "generation_manifest_blake3".into(),
            Tree::Str(commit.manifest_blake3),
        ),
        (
            "batch_count".into(),
            Tree::Num(commit.batch_count.to_string()),
        ),
        (
            "sample_count".into(),
            Tree::Num(commit.sample_count.to_string()),
        ),
        ("replayed".into(), Tree::Bool(commit.replayed)),
        ("interim".into(), Tree::Bool(commit.interim)),
        (
            "stages_run".into(),
            Tree::Num(commit.stages_run.to_string()),
        ),
        ("execution_authorized".into(), Tree::Bool(false)),
        ("hardware_safety_signoff".into(), Tree::Bool(false)),
        ("sim_to_real_certified".into(), Tree::Bool(false)),
    ];
    if let Some(pin) = evaluated_pin {
        members.push(("patch_blake3".into(), Tree::Str(pin.to_hex())));
    }
    if let Some(dest) = out_cert {
        members.push(("cert_path".into(), Tree::Str(dest.to_owned())));
    }
    let env = completed_envelope("weights.promote", &Tree::Obj(members))?;
    Ok(if commit.replayed { env.replayed() } else { env })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xray_tied_tug_has_zero_cross_sensitivity_on_axis() {
        let archive = SafeTensorsArchive::decode_and_verify(include_bytes!(
            "../../tests/fixtures/tug-100011-tied-8.safetensors"
        ))
        .unwrap();
        let spec = Tree::parse(include_bytes!("../../tests/fixtures/tug-xray.json")).unwrap();
        let head = xray_head(&spec, &archive, &archive.compute_weight_id(), 2)
            .unwrap()
            .unwrap();
        let jac = head.input_output_jacobian(&[0.0, 0.30]).unwrap();
        assert_eq!((jac.rows, jac.cols), (3, 2));
        // Steering is odd in lateral error. Throttle and brake are even.
        assert!(jac.get(0, 1).abs() < 1e-14);
        assert!(jac.get(1, 0).abs() < 1e-14);
        assert!(jac.get(2, 0).abs() < 1e-14);
        assert!(jac.get(0, 0).abs() > 0.5);
        assert!(jac.get(1, 1).abs() > 0.05);
        assert!(jac.get(2, 1).abs() > 0.1);
    }

    #[test]
    fn parse_exact_rational_tree_rejects_multi_zero_and_leading_zero_tokens() {
        let pair = |a: &str, b: &str| Tree::Arr(vec![Tree::Str(a.into()), Tree::Str(b.into())]);

        let ok_zero = parse_exact_rational_tree(&pair("0", "1"), "r").expect("0/1 valid");
        assert_eq!(ok_zero.num, "0");
        assert_eq!(ok_zero.den, "1");

        let ok_frac = parse_exact_rational_tree(&pair("7", "1024"), "r").expect("7/1024 valid");
        assert_eq!(ok_frac.num, "7");
        assert_eq!(ok_frac.den, "1024");

        for (n, d) in [
            ("1", "0"),
            ("1", "00"),
            ("1", "000"),
            ("00", "1"),
            ("01", "2"),
            ("1", "02"),
        ] {
            assert!(
                parse_exact_rational_tree(&pair(n, d), "r").is_err(),
                "must reject non-canonical/zero rational [{n:?}, {d:?}]"
            );
        }
    }
}
