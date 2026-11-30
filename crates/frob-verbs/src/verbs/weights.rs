//! M0 Algebraic Weight-Space Programming verb handlers (`VERBS-weights`, `UWSP-01`..`UWSP-03`).
//!
//! Wires real, zero-mock `frob-weights` operations into `frob-verbs` dispatch for the seven M0
//! verbs (`weights.inspect`, `weights.diff`, `weights.xray`, `weights.dormant`, `weights.patch`,
//! `weights.compose`, `weights.bisect`). M1 verbs (`weights.eval`, `weights.promote`) stay
//! unlinked so dispatch honestly refuses them with `FROB-REF-724`.

use std::collections::BTreeMap;
use std::fs;
use std::sync::Arc;

use frob_core::evidence::{
    ClaimKind, ClaimProduct, DetClass, FlagSet, InputRef, RealityScope, Scope, TierMeet,
};
use frob_core::id::hash_blob;
use frob_core::refusal::{Repair, RetryPolicy};
use frob_weights::linalg::Matrix;
use frob_weights::operators::{
    AnalyticalModuleKind, EditTargetScope, PatchContext, SurgicalOperator, WeightPatch,
    apply_surgical_patch, bisect_patches, compose_patches, max_pairwise_cosine_overlap,
};
use frob_weights::project::{
    AnchorBank, SymmetryMode, ackermann_c2_group, fit_procrustes_intertwiner,
};
use frob_weights::safetensors::SafeTensorsArchive;
use frob_weights::xray::{Activation, DenseLayer, MlpHead, compute_xray, scan_stratified_dormancy};
use frob_weights::{TensorDtype, WeightsError, diff_checkpoints};

use crate::dispatch::{
    DispatchCx, HandlerContext, HandlerTable, ProgressEmit, ResolvedRequest, in_process::FnHandler,
};
use crate::envelope::{Cost, Envelope, EvidenceBlock, HandlerFault, JsonBody, RefusalFields, Tree};
use crate::operator::argument_fields;

pub(super) fn register(table: &mut HandlerTable) {
    table.register("weights.inspect", Arc::new(FnHandler(inspect)));
    table.register("weights.diff", Arc::new(FnHandler(diff)));
    table.register("weights.xray", Arc::new(FnHandler(xray)));
    table.register("weights.dormant", Arc::new(FnHandler(dormant)));
    table.register("weights.patch", Arc::new(FnHandler(patch)));
    table.register("weights.compose", Arc::new(FnHandler(compose)));
    table.register("weights.bisect", Arc::new(FnHandler(bisect)));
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
            format!("{observed:.6}"),
            format!("<={required:.6}"),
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
            repairs: vec![Repair::new(
                "Inspect weights refusal pointer and verify SafeTensors digest/spec.",
            )],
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

fn load_archive(path_str: &str, param: &str) -> Result<SafeTensorsArchive, HandlerFault> {
    let bytes = fs::read(path_str)
        .map_err(|e| bad_arg(param, &format!("cannot read `{path_str}`: {e}")))?;
    SafeTensorsArchive::decode_and_verify(&bytes).map_err(weights_fault)
}

fn load_json_tree(path_str: &str, param: &str) -> Result<Tree, HandlerFault> {
    let bytes = fs::read(path_str)
        .map_err(|e| bad_arg(param, &format!("cannot read `{path_str}`: {e}")))?;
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
    let cap = rows
        .len()
        .checked_mul(cols)
        .ok_or_else(|| bad_arg(field, "matrix dimensions overflow usize"))?;
    let mut flat = Vec::with_capacity(cap);
    for r in rows {
        if r.len() != cols {
            return Err(bad_arg(field, "ragged matrix rows"));
        }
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
    let archive = load_archive(path, "path")?;
    let weight_id = archive.compute_weight_id();
    let tensors = archive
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
                ("element_count", Tree::Num(t.numel().to_string())),
            ])
        })
        .collect();
    let body = object([
        ("weight_id", Tree::Str(weight_id.as_str().to_owned())),
        ("tensor_count", Tree::Num(archive.tensors.len().to_string())),
        (
            "total_params",
            Tree::Num(archive.total_params().to_string()),
        ),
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
    let parent = load_archive(parent_path, "parent")?;
    let child = load_archive(child_path, "child")?;
    let d = diff_checkpoints(&parent, &child).map_err(weights_fault)?;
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

fn xray(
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
        .ok_or_else(|| bad_arg("spec", "missing xray spec path"))?;
    let top_k = req
        .args
        .get("top_k")
        .and_then(Tree::as_int53)
        .and_then(|v| usize::try_from(v).ok())
        .unwrap_or(4);
    let archive = load_archive(weight_path, "weight")?;
    let spec = load_json_tree(spec_path, "spec")?;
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
    let head =
        match (
            spec.get("w1_tensor").and_then(Tree::as_str),
            spec.get("b1_tensor").and_then(Tree::as_str),
        ) {
            (Some(w1_name), Some(b1_name)) => {
                let w1 = archive.tensors.get(w1_name).ok_or_else(|| {
                    bad_arg("spec", &format!("tensor `{w1_name}` not in archive"))
                })?;
                let b1 = archive.tensors.get(b1_name).ok_or_else(|| {
                    bad_arg("spec", &format!("tensor `{b1_name}` not in archive"))
                })?;
                if w1.shape.len() != 2 {
                    return Err(bad_arg("spec", "w1 tensor must be 2D"));
                }
                if b1.shape.len() != 1 || b1.shape[0] != w1.shape[0] {
                    return Err(bad_arg(
                        "spec",
                        "b1 tensor must be 1D with length equal to w1 rows",
                    ));
                }
                let layer1 = DenseLayer {
                    name: w1_name.to_owned(),
                    weight: Matrix::from_vec(
                        w1.shape[0],
                        w1.shape[1],
                        w1.to_f64_vec().map_err(weights_fault)?,
                    )
                    .map_err(weights_fault)?,
                    bias: b1.to_f64_vec().map_err(weights_fault)?,
                    activation: Activation::Relu,
                };
                Some(MlpHead {
                    layers: vec![layer1],
                })
            }
            (None, None) => None,
            _ => {
                return Err(bad_arg(
                    "spec",
                    "w1_tensor and b1_tensor must either both be provided or both be omitted",
                ));
            }
        };

    let dtype = archive
        .tensors
        .values()
        .next()
        .map_or(TensorDtype::F32, |t| t.dtype);
    let report = compute_xray(
        archive.compute_weight_id(),
        &fail,
        &pass,
        head.as_ref(),
        0.0,
        dtype,
        None,
    )
    .map_err(weights_fault)?;
    let brief_json = report.to_agent_brief_json().map_err(weights_fault)?;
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
}

fn dormant(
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
    let layer_name = doc.get("layer").and_then(Tree::as_str).unwrap_or("head.w1");
    let strata_obj = doc
        .get("strata")
        .and_then(Tree::as_object)
        .ok_or_else(|| bad_arg("strata", "missing `strata` object"))?;
    let mut map = BTreeMap::new();
    for (name, samples) in strata_obj {
        map.insert(name.clone(), tree_f64_matrix_rows(samples, name)?);
    }
    let receipt = scan_stratified_dormancy(archive.compute_weight_id(), layer_name, &map, eps)
        .map_err(weights_fault)?;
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
    let out_path = req.args.get("out").and_then(Tree::as_str);

    let archive = load_archive(weight_path, "weight")?;
    let spec = load_json_tree(spec_path, "spec")?;
    let operator = parse_operator(&spec)?;

    let target_scope = match spec.get("target_scope") {
        None => EditTargetScope::ActionHead,
        Some(node) => match node.as_str() {
            Some("ActionHead") => EditTargetScope::ActionHead,
            Some("Backbone") => EditTargetScope::Backbone,
            Some("ResidualSubHead") => EditTargetScope::ResidualSubHead,
            _ => {
                return Err(bad_arg(
                    "target_scope",
                    "expected `ActionHead`, `Backbone`, or `ResidualSubHead`",
                ));
            }
        },
    };
    let kill_active = match spec.get("kill_wsp_brick_active") {
        None => false,
        Some(node) => node
            .as_bool()
            .ok_or_else(|| bad_arg("kill_wsp_brick_active", "expected boolean"))?,
    };

    let anchor_bank = if let Some(ab_path) = req.args.get("anchor_bank").and_then(Tree::as_str) {
        let ab_doc = load_json_tree(ab_path, "anchor_bank")?;
        let samples = tree_f64_matrix_rows(
            ab_doc
                .get("samples")
                .ok_or_else(|| bad_arg("anchor_bank", "missing `samples`"))?,
            "samples",
        )?;
        let dim = samples
            .first()
            .map(Vec::len)
            .ok_or_else(|| bad_arg("anchor_bank", "empty samples"))?;
        let mut bank = AnchorBank::new(dim);
        bank.push_batch("cli_anchors", &samples)
            .map_err(weights_fault)?;
        Some(bank)
    } else {
        None
    };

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
            let z_pairs = matrix_from_rows(
                &tree_f64_matrix_rows(
                    spec.get("z_pairs").ok_or_else(|| {
                        bad_arg(
                            "spec",
                            "symmetry_mode=empirical-procrustes requires `z_pairs` in spec",
                        )
                    })?,
                    "z_pairs",
                )?,
                "z_pairs",
            )?;
            let z_flip_pairs = matrix_from_rows(
                &tree_f64_matrix_rows(
                    spec.get("z_flip_pairs").ok_or_else(|| {
                        bad_arg(
                            "spec",
                            "symmetry_mode=empirical-procrustes requires `z_flip_pairs` in spec",
                        )
                    })?,
                    "z_flip_pairs",
                )?,
                "z_flip_pairs",
            )?;
            if z_pairs.rows < z_pairs.cols {
                return Err(weights_fault(WeightsError::SymmetrizationUnsupported {
                    reason: "underdetermined",
                    pointer: "/symmetry/intertwiner_defect".to_owned(),
                    observed: format!("fit_pairs={},latent_dim={}", z_pairs.rows, z_pairs.cols),
                    required: format!("fit_pairs>={}", z_pairs.cols),
                }));
            }
            let intertwiner =
                fit_procrustes_intertwiner(&z_pairs, &z_flip_pairs).map_err(weights_fault)?;
            let out_signs = parse_sign_vec(&spec, "out_signs", &[-1.0, 1.0, 1.0])?;
            let mut rho = Matrix::zeros(out_signs.len(), out_signs.len());
            for (i, &s) in out_signs.iter().enumerate() {
                rho.set(i, i, s);
            }
            let max_defect = opt_finite_f64(&spec, "max_defect", 0.05)?;
            Some(SymmetryMode::EmpiricalProcrustes {
                intertwiner,
                rho_out_flip: rho,
                max_defect,
            })
        }
        Some(other) => {
            return Err(bad_arg(
                "symmetry_mode",
                &format!("unsupported symmetry_mode `{other}`"),
            ));
        }
    };

    let ctx = PatchContext {
        target_scope,
        kill_wsp_brick_active: kill_active,
        anchor_bank: anchor_bank.as_ref(),
        tikhonov_lambda: opt_finite_f64(&spec, "tikhonov_lambda", 1e-3)?,
        max_anchor_leakage: opt_finite_f64(&spec, "max_anchor_leakage", 0.05)?,
        symmetry: sym_mode.as_ref(),
        dormancy_receipt: None,
        cosmetic_failure_twins: None,
        physical_safe_twins: None,
        min_cosmetic_margin: 0.05,
    };

    let (patched_archive, wp) =
        apply_surgical_patch(&archive, &operator, &ctx).map_err(weights_fault)?;
    if let Some(dest) = out_path {
        let encoded = patched_archive.encode_canonical().map_err(weights_fault)?;
        fs::write(dest, encoded)
            .map_err(|e| bad_arg("out", &format!("failed to write `{dest}`: {e}")))?;
    }
    let ulp_ratio = wp
        .ulp_reports
        .iter()
        .map(|r| r.retained_ratio)
        .fold(1.0_f64, f64::min);

    let mut members = vec![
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
        ("operator_kind".into(), Tree::Str(wp.operator_kind)),
        ("max_anchor_leakage".into(), num_f64(wp.max_anchor_leakage)?),
        ("ulp_retained_ratio".into(), num_f64(ulp_ratio)?),
        ("execution_authorized".into(), Tree::Bool(false)),
        ("hardware_safety_signoff".into(), Tree::Bool(false)),
        ("sim_to_real_certified".into(), Tree::Bool(false)),
    ];
    if let Some(dest) = out_path {
        members.push(("out_path".into(), Tree::Str(dest.to_owned())));
    }
    completed_envelope("weights.patch", &Tree::Obj(members))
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
    let out_path = req.args.get("out").and_then(Tree::as_str);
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
    let mut patch_objs: Vec<WeightPatch> = Vec::new();
    for p_path in patches_csv
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let spec = load_json_tree(p_path, "patches")?;
        let op = parse_operator(&spec)?;
        let (_, wp) = apply_surgical_patch(&archive, &op, &ctx).map_err(weights_fault)?;
        patch_objs.push(wp);
    }
    if patch_objs.is_empty() {
        return Err(bad_arg(
            "patches",
            "at least one patch spec path is required",
        ));
    }
    let max_trigger_cosine = max_pairwise_cosine_overlap(&patch_objs).map_err(weights_fault)?;
    let (composed, merged_wp) =
        compose_patches(&archive, &patch_objs, max_cosine).map_err(weights_fault)?;
    if let Some(dest) = out_path {
        let encoded = composed.encode_canonical().map_err(weights_fault)?;
        fs::write(dest, encoded)
            .map_err(|e| bad_arg("out", &format!("failed to write `{dest}`: {e}")))?;
    }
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
    if let Some(dest) = out_path {
        members.push(("out_path".into(), Tree::Str(dest.to_owned())));
    }
    completed_envelope("weights.compose", &Tree::Obj(members))
}

fn bisect(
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
    let patch_arr = stack
        .get("patches")
        .and_then(Tree::as_array)
        .ok_or_else(|| bad_arg("stack", "missing `patches` array"))?;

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
    let mut patches = Vec::with_capacity(patch_arr.len());
    for item in patch_arr {
        let op = parse_operator(item)?;
        let (_, wp) = apply_surgical_patch(&archive, &op, &ctx).map_err(weights_fault)?;
        patches.push(wp);
    }
    let res = bisect_patches(&archive, &patches, |cand| {
        cand.tensors
            .get(&probe_tensor)
            .and_then(|t| t.to_f64_vec().ok())
            .is_some_and(|vals| vals.iter().all(|v| v.abs() <= max_abs_threshold))
    })
    .map_err(weights_fault)?;
    let body = object([
        (
            "parent_weight_id",
            Tree::Str(archive.compute_weight_id().as_str().to_owned()),
        ),
        ("stack_len", Tree::Num(patches.len().to_string())),
        ("evaluations", Tree::Num(res.evaluations.to_string())),
        (
            "offending_index",
            res.offending_index
                .map_or(Tree::Null, |i| Tree::Num(i.to_string())),
        ),
        ("execution_authorized", Tree::Bool(false)),
        ("hardware_safety_signoff", Tree::Bool(false)),
        ("sim_to_real_certified", Tree::Bool(false)),
    ]);
    completed_envelope("weights.bisect", &body)
}
