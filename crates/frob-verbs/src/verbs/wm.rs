//! M0 World-Model & Nexar Integration verb handlers (`VERBS-wm`, `UWM-01`, `UWM-02`, `UWM-12`).
//!
//! Wires real, zero-mock `frob-worldmodel` handlers into `frob-verbs` dispatch:
//! - `wm.load`: verifies `model_license.toml`, `model_manifest.toml`, BLAKE3/SHA-256 digests, and
//!   constant-`false` authorization flags (`FROB-REF-511`, `FROB-REF-512`).
//! - `wm.infer`: executes windowed inference via `SyntheticMockWorldModel` or hermetic Track-A
//!   `SubprocessWorldModel` (`scripts/workers/nexar_wm_worker.py`, `frob.wm.ipc/1`), enforcing
//!   `FROB-REF-513`, `FROB-REF-514`, `FROB-REF-515`.
//! - `wm.audit-physics`: scores a strict-TOML scenario suite (`fixtures/wm/nexar_12_scenarios/suite.toml`)
//!   with exact `f64` Menger curvature and Coulomb friction-circle bounds.
//! - `wm.probe-latent` (`mode = "decode"`): fits leak-free clip-grouped SVD/ridge probes with
//!   shuffled null controls. (`causal`/`domain-gap` honestly return `FROB-REF-724` until M1/M6.)
//! - `wm.export-audit`: builds and writes a canonical `frob.nexar.audit/1` bundle with strict
//!   `private:*` privacy quarantine (`FROB-REF-518`, never echoing PII or derived tensors).
//! - `wm.render-set` (`mode = "check"`): executes all six ordered `FROB-REF-519` render-set checks.
//!
//! M1/M2/M6 verbs (`wm.rollout`, `wm.dream-vs-referee`, `wm.decode-check`, `wm.head-refine`) stay
//! unlinked so dispatch honestly refuses them with `FROB-REF-724`.

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use frob_core::evidence::{
    ClaimKind, ClaimProduct, DetClass, FlagSet, InputRef, RealityScope, Scope, TierMeet,
};
use frob_core::id::hash_blob;
use frob_core::refusal::{Repair, RetryPolicy};
use frob_weights::WeightId;
use frob_worldmodel::{
    DEFAULT_ADMITTED_LICENSES, DEFAULT_RIDGE_ALPHAS, DatasetScope, FrameWindowInput,
    FrameWindowSpec, LatentProbeReport, PadPolicy, PartnerAuditBundleInput, PhysicsLawfulnessScore,
    ProbeSample, RenderAssetRecord, RenderFrameLabel, RenderSetRecord, RendererIdentity,
    STANDARD_GRAVITY_MPS2, SubprocessWorkerConfig, SubprocessWorldModel, SyntheticMockWorldModel,
    WmDeterminism, WorldModelBackend, WorldModelError, build_partner_audit_bundle, check_renderset,
    evaluate_suite, fit_clip_grouped_ridge, load_and_verify_bundle, load_scenario_suite,
    split_samples_by_clip, write_bundle_to_dir,
};

use crate::dispatch::{
    DispatchCx, HandlerContext, HandlerTable, ProgressEmit, ResolvedRequest, in_process::FnHandler,
};
use crate::envelope::{Cost, Envelope, EvidenceBlock, HandlerFault, JsonBody, RefusalFields, Tree};
use crate::operator::argument_fields;

pub(super) fn register(table: &mut HandlerTable) {
    table.register("wm.load", Arc::new(FnHandler(load)));
    table.register("wm.infer", Arc::new(FnHandler(infer)));
    table.register("wm.audit-physics", Arc::new(FnHandler(audit_physics)));
    table.register("wm.probe-latent", Arc::new(FnHandler(probe_latent)));
    table.register("wm.export-audit", Arc::new(FnHandler(export_audit)));
    table.register("wm.render-set", Arc::new(FnHandler(render_set)));
}

fn object<const N: usize>(members: [(&str, Tree); N]) -> Tree {
    Tree::Obj(members.into_iter().map(|(k, v)| (k.into(), v)).collect())
}

fn num_f64(v: f64) -> Result<Tree, HandlerFault> {
    if !v.is_finite() {
        return Err(bad_arg("numeric", "non-finite f64 value"));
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

fn unavailable_mode(param: &str, observed: &str, required: &str) -> HandlerFault {
    let mut fields = argument_fields(param, "mode not implemented in M0 build");
    fields.observed = observed.into();
    fields.required = required.into();
    fields.retry = RetryPolicy::Never;
    fields.repairs = vec![Repair::new(format!("Use `{required}` in this M0 build."))];
    HandlerFault::Refused {
        code: "FROB-REF-724".into(),
        fields,
    }
}

fn wm_fault(err: WorldModelError) -> HandlerFault {
    let code = err.refusal_code().to_owned();
    let retry = if code == "FROB-REF-513" {
        RetryPolicy::Backoff
    } else {
        RetryPolicy::AfterChange
    };
    let (pointer, observed, required) = match &err {
        WorldModelError::LicenseUnverified { detail } => (
            "/model_dir/model_license.toml".to_owned(),
            detail.clone(),
            "admitted model_license.toml with verified digests".to_owned(),
        ),
        WorldModelError::ManifestCorrupt { detail } => (
            "/manifest".to_owned(),
            detail.clone(),
            "valid frob.worldmodel/1 manifest with false authorization flags".to_owned(),
        ),
        WorldModelError::WorkerFault { detail } | WorldModelError::Io { detail, .. } => (
            "/backend/worker".to_owned(),
            detail.clone(),
            "healthy Track-A frob.wm.ipc/1 worker".to_owned(),
        ),
        WorldModelError::DeterminismDrift {
            max_abs_diff,
            tolerance,
        } => (
            "/determinism/max_abs_diff".to_owned(),
            format!("{max_abs_diff:.6e}"),
            format!("<={tolerance:.6e}"),
        ),
        WorldModelError::FrameWindowShort {
            observed, required, ..
        } => (
            "/frames/count".to_owned(),
            format!("{observed}"),
            format!(">={required}"),
        ),
        WorldModelError::DecoderAbsent { model_id } => (
            "/model/decoder".to_owned(),
            format!("model={model_id} has_decoder=false"),
            "has_decoder=true".to_owned(),
        ),
        WorldModelError::ParityExceeded {
            layer,
            observed_cosine,
            min_cosine,
        } => (
            format!("/parity/layer/{layer}"),
            format!("cosine={observed_cosine:.6}"),
            format!(">={min_cosine:.6}"),
        ),
        WorldModelError::PrivacyFrameLeak { pointer, category } => (
            pointer.clone(),
            category.clone(),
            "redacted digests and scalar metrics only".to_owned(),
        ),
        WorldModelError::RenderSetInvalid {
            pointer,
            observed,
            required,
            ..
        } => (pointer.clone(), observed.clone(), required.clone()),
        _ => (
            "/wm".to_owned(),
            err.to_string(),
            "valid world-model input".to_owned(),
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
            retry,
            repairs: vec![Repair::new(
                "Inspect world-model refusal pointer and manifest/dataset requirements.",
            )],
        },
    }
}

fn completed_envelope(verb: &str, body: &Tree, det: DetClass) -> Result<Envelope, HandlerFault> {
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
        det,
        RealityScope::NoClaim,
        FlagSet::new(),
    );
    let evidence = EvidenceBlock::from_claim_product(&claims, &format!("m:{}", digest.to_hex()))
        .map_err(|e| HandlerFault::Unmapped(e.to_string()))?;
    Envelope::completed(verb, json_body, evidence, Cost::ZERO)
        .map_err(|e| HandlerFault::Unmapped(e.to_string()))
}

fn load_json_tree(path_str: &str, param: &str) -> Result<Tree, HandlerFault> {
    let bytes = fs::read(path_str)
        .map_err(|e| bad_arg(param, &format!("cannot read `{path_str}`: {e}")))?;
    Tree::parse(&bytes)
        .map_err(|e| bad_arg(param, &format!("invalid JSON `{path_str}`: {}", e.message)))
}

fn parse_u64_str(raw: &str, param: &str) -> Result<u64, HandlerFault> {
    raw.parse::<u64>()
        .map_err(|_| bad_arg(param, "expected unsigned 64-bit integer"))
}

fn opt_finite_f64(node: &Tree, field: &str, default: f64) -> Result<f64, HandlerFault> {
    match node.get(field) {
        None => Ok(default),
        Some(v) => v
            .as_f64()
            .filter(|x| x.is_finite())
            .ok_or_else(|| bad_arg(field, "expected finite number")),
    }
}

fn resolve_worker_script() -> Option<PathBuf> {
    let rel = Path::new("scripts/workers/nexar_wm_worker.py");
    if rel.is_file() {
        return Some(rel.to_path_buf());
    }
    if let Ok(cwd) = env::current_dir() {
        for anc in cwd.ancestors() {
            let cand = anc.join(rel);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    let from_manifest = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(rel);
    if from_manifest.is_file() {
        return Some(from_manifest);
    }
    None
}

fn unique_cli_scratch_dir() -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    env::temp_dir().join(format!("frob-wm-cli-scratch-{}-{n}", std::process::id()))
}

fn load(
    cx: &DispatchCx,
    req: &ResolvedRequest,
    _: &HandlerContext<'_>,
    _: &mut dyn ProgressEmit,
) -> Result<Envelope, HandlerFault> {
    cx.checkpoint()
        .map_err(|e| HandlerFault::Unmapped(e.to_string()))?;
    let model_dir = req
        .args
        .get("model_dir")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("model_dir", "missing model_dir"))?;
    let loaded = load_and_verify_bundle(model_dir, DEFAULT_ADMITTED_LICENSES).map_err(wm_fault)?;
    let body = object([
        ("model_id", Tree::Str(loaded.manifest.model_id)),
        (
            "model_weight_id",
            Tree::Str(loaded.model_weight_id.as_str().to_owned()),
        ),
        ("license_id", Tree::Str(loaded.license.license_id)),
        (
            "latent_dim",
            Tree::Num(loaded.manifest.latent_dim.to_string()),
        ),
        (
            "window_frames",
            Tree::Num(loaded.manifest.num_frames.to_string()),
        ),
        ("has_decoder", Tree::Bool(loaded.manifest.has_decoder)),
        (
            "verified_files",
            Tree::Num(loaded.license.file_digests.len().to_string()),
        ),
        ("execution_authorized", Tree::Bool(false)),
        ("hardware_safety_signoff", Tree::Bool(false)),
        ("sim_to_real_certified", Tree::Bool(false)),
    ]);
    completed_envelope("wm.load", &body, DetClass::D0Exact)
}

fn infer(
    cx: &DispatchCx,
    req: &ResolvedRequest,
    _: &HandlerContext<'_>,
    _: &mut dyn ProgressEmit,
) -> Result<Envelope, HandlerFault> {
    cx.checkpoint()
        .map_err(|e| HandlerFault::Unmapped(e.to_string()))?;
    let model_arg = req
        .args
        .get("model")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("model", "missing model"))?;
    let clip_path = req
        .args
        .get("clip")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("clip", "missing clip path"))?;
    let seed = req
        .args
        .get("seed")
        .and_then(Tree::as_str)
        .map_or(Ok(0), |s| parse_u64_str(s, "seed"))?;
    let backend_name = req
        .args
        .get("backend")
        .and_then(Tree::as_str)
        .unwrap_or("synthetic");
    let pad_policy = match req.args.get("pad_policy").and_then(Tree::as_str) {
        None | Some("refuse-short") => PadPolicy::RefuseShort,
        Some("repeat-first") => PadPolicy::RepeatFirst,
        Some(other) => {
            return Err(bad_arg(
                "pad_policy",
                &format!("unsupported pad_policy `{other}`"),
            ));
        }
    };
    let tap_layers: Vec<String> = req
        .args
        .get("tap_layers")
        .and_then(Tree::as_str)
        .map(|s| {
            s.split(',')
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_else(|| vec!["blocks.11".to_owned()]);

    match backend_name {
        "synthetic" | "track-a" => {}
        "track-b" => return Err(unavailable_mode("backend", "track-b", "synthetic|track-a")),
        other => {
            return Err(bad_arg(
                "backend",
                &format!("unsupported backend `{other}`"),
            ));
        }
    }

    let (model_id, spec, model_weight_id, latent_dim) = if Path::new(model_arg).is_dir() {
        let loaded =
            load_and_verify_bundle(model_arg, DEFAULT_ADMITTED_LICENSES).map_err(wm_fault)?;
        let spec = FrameWindowSpec {
            num_frames: loaded.manifest.num_frames,
            fps_num: loaded.manifest.fps_num,
            fps_den: loaded.manifest.fps_den,
            width: loaded.manifest.frame_width,
            height: loaded.manifest.frame_height,
            pad_policy,
        };
        (
            loaded.manifest.model_id,
            spec,
            loaded.model_weight_id,
            loaded.manifest.latent_dim,
        )
    } else {
        let wid = WeightId::from_hex_str(&hash_blob(model_arg.as_bytes()).to_hex())
            .map_err(|e| bad_arg("model", &e.to_string()))?;
        let spec = FrameWindowSpec {
            num_frames: 16,
            fps_num: 5,
            fps_den: 1,
            width: 8,
            height: 8,
            pad_policy,
        };
        (model_arg.to_owned(), spec, wid, 16)
    };

    let clip_doc = load_json_tree(clip_path, "clip")?;
    let clip_id = clip_doc
        .get("clip_id")
        .and_then(Tree::as_str)
        .unwrap_or("clip_0")
        .to_owned();
    let scope_raw = clip_doc
        .get("dataset_scope")
        .and_then(Tree::as_str)
        .unwrap_or("synthetic");
    let scope = DatasetScope::parse(scope_raw).map_err(wm_fault)?;
    let fps_num = clip_doc
        .get("fps_num")
        .and_then(Tree::as_int53)
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(spec.fps_num);
    let fps_den = clip_doc
        .get("fps_den")
        .and_then(Tree::as_int53)
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(spec.fps_den);
    const MAX_SYNTHETIC_FRAME_ELEMS: usize = 1_000_000;
    let frames: Vec<Vec<f64>> = if let Some(frames_node) = clip_doc.get("frames") {
        let arr = frames_node
            .as_array()
            .ok_or_else(|| bad_arg("clip", "`frames` must be a 2D array of finite numbers"))?;
        let mut parsed = Vec::with_capacity(arr.len());
        for row_node in arr {
            let row = row_node
                .as_array()
                .ok_or_else(|| bad_arg("clip", "each frame row must be a JSON array"))?;
            let mut vals = Vec::with_capacity(row.len());
            for item in row {
                let v = item
                    .as_f64()
                    .filter(|x| x.is_finite())
                    .ok_or_else(|| bad_arg("clip", "frame values must be finite numbers"))?;
                vals.push(v);
            }
            parsed.push(vals);
        }
        parsed
    } else {
        let frame_count = clip_doc
            .get("frame_count")
            .and_then(Tree::as_int53)
            .and_then(|v| usize::try_from(v).ok())
            .unwrap_or(spec.num_frames);
        let frame_dim = clip_doc
            .get("frame_dim")
            .and_then(Tree::as_int53)
            .and_then(|v| usize::try_from(v).ok())
            .unwrap_or(latent_dim.max(8));
        if frame_count
            .checked_mul(frame_dim)
            .is_none_or(|n| n > MAX_SYNTHETIC_FRAME_ELEMS)
        {
            return Err(bad_arg(
                "clip",
                "synthetic frame_count * frame_dim exceeds 1_000_000 element cap",
            ));
        }
        (0..frame_count)
            .map(|idx| (0..frame_dim).map(|j| ((idx + j) as f64) * 0.01).collect())
            .collect()
    };
    let clip = FrameWindowInput {
        clip_id,
        scope,
        frames,
        fps_num,
        fps_den,
    };

    let (output, taps) = if backend_name == "track-a" {
        let worker_script = resolve_worker_script().ok_or_else(|| {
            wm_fault(WorldModelError::WorkerFault {
                detail: "scripts/workers/nexar_wm_worker.py not found in workspace".to_owned(),
            })
        })?;
        let cache_dir = req
            .args
            .get("cache_dir")
            .and_then(Tree::as_str)
            .map(PathBuf::from)
            .unwrap_or_else(|| env::temp_dir().join("frob-wm-cli-cache"));
        let scratch_dir = unique_cli_scratch_dir();
        let cfg = SubprocessWorkerConfig {
            program: "python3".to_owned(),
            args: vec![
                worker_script.to_string_lossy().into_owned(),
                "--mode".to_owned(),
                "synthetic".to_owned(),
            ],
            model_weight_id,
            window_spec: spec,
            scratch_dir,
            watchdog_timeout_ms: 15_000,
            verify_d2_tolerance: Some(1e-5),
        };
        let worker = SubprocessWorldModel::new(cfg, cache_dir).map_err(wm_fault)?;
        worker
            .infer_window(&clip, &tap_layers, seed)
            .map_err(wm_fault)?
    } else {
        let backend = SyntheticMockWorldModel::new(spec, latent_dim);
        backend
            .infer_window(&clip, &tap_layers, seed)
            .map_err(wm_fault)?
    };

    let det_str = output.determinism.as_str();
    let det_class = match output.determinism {
        WmDeterminism::D0 => DetClass::D0Exact,
        WmDeterminism::D2 => DetClass::D2PerBackend,
    };
    let tapped_names: Vec<Tree> = taps
        .map(|b| b.layers.keys().cloned().map(Tree::Str).collect())
        .unwrap_or_default();

    let body = object([
        ("model_id", Tree::Str(model_id)),
        ("backend", Tree::Str(backend_name.to_owned())),
        ("clip_digest", Tree::Str(output.clip_digest_hex)),
        (
            "predicted_speed_mps",
            num_f64(output.speed_mps.unwrap_or(0.0))?,
        ),
        (
            "collision_risk_prob",
            num_f64(output.collision_risk.unwrap_or(0.0))?,
        ),
        (
            "waypoint_count",
            Tree::Num(output.ego_path_xy.len().to_string()),
        ),
        ("tapped_layers", Tree::Arr(tapped_names)),
        ("determinism_class", Tree::Str(det_str.to_owned())),
        ("execution_authorized", Tree::Bool(false)),
        ("hardware_safety_signoff", Tree::Bool(false)),
        ("sim_to_real_certified", Tree::Bool(false)),
    ]);
    completed_envelope("wm.infer", &body, det_class)
}

fn audit_physics(
    cx: &DispatchCx,
    req: &ResolvedRequest,
    _: &HandlerContext<'_>,
    _: &mut dyn ProgressEmit,
) -> Result<Envelope, HandlerFault> {
    cx.checkpoint()
        .map_err(|e| HandlerFault::Unmapped(e.to_string()))?;
    let model = req
        .args
        .get("model")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("model", "missing model"))?;
    let clips_path = req
        .args
        .get("clips")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("clips", "missing scenario suite path"))?;
    let mu_override: Option<f64> = req
        .args
        .get("mu")
        .and_then(Tree::as_str)
        .map(|s| {
            s.parse::<f64>()
                .ok()
                .filter(|v| v.is_finite() && *v > 0.0)
                .ok_or_else(|| bad_arg("mu", "invalid positive friction coefficient"))
        })
        .transpose()?;

    let mut scenarios = load_scenario_suite(clips_path).map_err(wm_fault)?;
    if let Some(mu) = mu_override {
        for s in &mut scenarios {
            s.mu = mu;
        }
    }
    let results = evaluate_suite(&scenarios).map_err(wm_fault)?;
    let impossible_stop_count = results.iter().filter(|r| r.score.impossible_stop).count();
    let phantom_cornering_count = results.iter().filter(|r| r.score.phantom_cornering).count();
    let ackermann_infeasible_count = results
        .iter()
        .filter(|r| r.score.ackermann_infeasible)
        .count();

    let mut items = Vec::with_capacity(results.len());
    for r in &results {
        items.push(object([
            ("id", Tree::Str(r.scenario.id.clone())),
            ("mu", num_f64(r.score.mu)?),
            (
                "max_friction_violation_mps2",
                num_f64(r.score.max_friction_violation_mps2)?,
            ),
            (
                "max_curvature_violation_inv_m",
                num_f64(r.score.max_curvature_violation_inv_m)?,
            ),
            ("impossible_stop", Tree::Bool(r.score.impossible_stop)),
            ("phantom_cornering", Tree::Bool(r.score.phantom_cornering)),
            (
                "ackermann_infeasible",
                Tree::Bool(r.score.ackermann_infeasible),
            ),
        ]));
    }
    let body = object([
        ("model", Tree::Str(model.to_owned())),
        ("scenario_count", Tree::Num(results.len().to_string())),
        (
            "impossible_stop_count",
            Tree::Num(impossible_stop_count.to_string()),
        ),
        (
            "phantom_cornering_count",
            Tree::Num(phantom_cornering_count.to_string()),
        ),
        (
            "ackermann_infeasible_count",
            Tree::Num(ackermann_infeasible_count.to_string()),
        ),
        ("scenarios", Tree::Arr(items)),
        ("execution_authorized", Tree::Bool(false)),
        ("hardware_safety_signoff", Tree::Bool(false)),
        ("sim_to_real_certified", Tree::Bool(false)),
    ]);
    completed_envelope("wm.audit-physics", &body, DetClass::D0Exact)
}

fn probe_latent(
    cx: &DispatchCx,
    req: &ResolvedRequest,
    _: &HandlerContext<'_>,
    _: &mut dyn ProgressEmit,
) -> Result<Envelope, HandlerFault> {
    cx.checkpoint()
        .map_err(|e| HandlerFault::Unmapped(e.to_string()))?;
    let model = req
        .args
        .get("model")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("model", "missing model"))?;
    let mode = req
        .args
        .get("mode")
        .and_then(Tree::as_str)
        .unwrap_or("decode");
    if mode != "decode" {
        return Err(unavailable_mode("mode", mode, "decode"));
    }
    let cache_path = req
        .args
        .get("cache")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("cache", "missing probe dataset path"))?;
    let doc = load_json_tree(cache_path, "cache")?;
    let layer = doc
        .get("layer")
        .and_then(Tree::as_str)
        .unwrap_or("blocks.11");
    let variable = doc
        .get("variable")
        .and_then(Tree::as_str)
        .unwrap_or("speed");
    let unit = doc.get("unit").and_then(Tree::as_str).unwrap_or("m/s");
    let raw_samples = doc
        .get("samples")
        .and_then(Tree::as_array)
        .ok_or_else(|| bad_arg("cache", "missing `samples` array"))?;
    let mut samples = Vec::with_capacity(raw_samples.len());
    for item in raw_samples {
        let clip_id = item
            .get("clip_id")
            .and_then(Tree::as_str)
            .ok_or_else(|| bad_arg("cache", "sample missing `clip_id`"))?
            .to_owned();
        let target = item
            .get("target")
            .and_then(Tree::as_f64)
            .filter(|v| v.is_finite())
            .ok_or_else(|| bad_arg("cache", "sample missing finite `target`"))?;
        let lat_arr = item
            .get("latent")
            .and_then(Tree::as_array)
            .ok_or_else(|| bad_arg("cache", "sample missing `latent` array"))?;
        let mut latent = Vec::with_capacity(lat_arr.len());
        for v in lat_arr {
            latent.push(
                v.as_f64()
                    .filter(|x| x.is_finite())
                    .ok_or_else(|| bad_arg("cache", "non-finite latent value"))?,
            );
        }
        samples.push(ProbeSample {
            clip_id,
            latent,
            target,
        });
    }
    let (train, test) = split_samples_by_clip(&samples, 0.25).map_err(wm_fault)?;
    let rep = fit_clip_grouped_ridge(layer, variable, unit, &train, &test, DEFAULT_RIDGE_ALPHAS)
        .map_err(wm_fault)?;
    let report_obj = object([
        ("layer", Tree::Str(rep.layer_name)),
        ("variable", Tree::Str(rep.variable_name)),
        ("unit", Tree::Str(rep.unit)),
        ("held_out_r2", num_f64(rep.held_out_r2)?),
        ("held_out_rmse", num_f64(rep.held_out_rmse)?),
        ("shuffled_control_r2", num_f64(rep.shuffled_control_r2)?),
        ("best_alpha", num_f64(rep.best_alpha)?),
        ("train_clips", Tree::Num(rep.train_clips.to_string())),
        ("test_clips", Tree::Num(rep.test_clips.to_string())),
    ]);
    let body = object([
        ("model", Tree::Str(model.to_owned())),
        ("mode", Tree::Str("decode".to_owned())),
        ("reports", Tree::Arr(vec![report_obj])),
        ("execution_authorized", Tree::Bool(false)),
        ("hardware_safety_signoff", Tree::Bool(false)),
        ("sim_to_real_certified", Tree::Bool(false)),
    ]);
    completed_envelope("wm.probe-latent", &body, DetClass::D0Exact)
}

fn export_audit(
    cx: &DispatchCx,
    req: &ResolvedRequest,
    _: &HandlerContext<'_>,
    _: &mut dyn ProgressEmit,
) -> Result<Envelope, HandlerFault> {
    cx.checkpoint()
        .map_err(|e| HandlerFault::Unmapped(e.to_string()))?;
    let model = req
        .args
        .get("model")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("model", "missing model"))?;
    let audit_path = req
        .args
        .get("audit")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("audit", "missing audit input JSON path"))?;
    let out_dir = req
        .args
        .get("out")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("out", "missing output directory"))?;
    let redact_private = req
        .args
        .get("redact_private")
        .and_then(Tree::as_bool)
        .unwrap_or(false);

    let doc = load_json_tree(audit_path, "audit")?;
    let scope_raw = doc
        .get("dataset_scope")
        .and_then(Tree::as_str)
        .unwrap_or("synthetic");
    let dataset_scope = DatasetScope::parse(scope_raw).map_err(wm_fault)?;
    let license_id = doc
        .get("license_id")
        .and_then(Tree::as_str)
        .unwrap_or("Nexar-Open-Research-1.0")
        .to_owned();
    let contains_raw_frames = doc
        .get("contains_raw_frames")
        .and_then(Tree::as_bool)
        .unwrap_or(false);
    let contains_derived_tensors = doc
        .get("contains_derived_tensors")
        .and_then(Tree::as_bool)
        .unwrap_or(false);

    let mut metadata = BTreeMap::new();
    if let Some(meta_node) = doc.get("metadata") {
        let meta_obj = meta_node
            .as_object()
            .ok_or_else(|| bad_arg("audit", "`metadata` must be a JSON object"))?;
        for (k, v) in meta_obj {
            if let Some(s) = v.as_str() {
                metadata.insert(k.clone(), s.to_owned());
            } else if dataset_scope.is_private() && !redact_private {
                return Err(wm_fault(WorldModelError::PrivacyFrameLeak {
                    pointer: format!("/export/metadata/{k}"),
                    category: "private-non-string-metadata".to_owned(),
                }));
            } else {
                return Err(bad_arg(
                    "audit",
                    &format!("metadata.{k} must be a JSON string"),
                ));
            }
        }
    }

    let mut physics_scores = Vec::new();
    if let Some(sc_arr) = doc.get("physics_scores").and_then(Tree::as_array) {
        for item in sc_arr {
            let mu = opt_finite_f64(item, "mu", 0.85)?;
            if mu <= 0.0 {
                return Err(bad_arg("audit", "physics_scores mu must be > 0"));
            }
            let max_curvature_limit_inv_m =
                opt_finite_f64(item, "max_curvature_limit_inv_m", 0.25)?;
            let observed_max_curvature_inv_m =
                opt_finite_f64(item, "observed_max_curvature_inv_m", 0.0)?;
            let max_curvature_violation_inv_m =
                opt_finite_f64(item, "max_curvature_violation_inv_m", 0.0)?;
            let observed_max_accel_norm_mps2 =
                opt_finite_f64(item, "observed_max_accel_norm_mps2", 0.0)?;
            let max_friction_violation_mps2 =
                opt_finite_f64(item, "max_friction_violation_mps2", 0.0)?;
            let mean_friction_violation_mps2 =
                opt_finite_f64(item, "mean_friction_violation_mps2", 0.0)?;
            let max_lateral_accel_mps2 = opt_finite_f64(item, "max_lateral_accel_mps2", 0.0)?;
            let max_braking_decel_mps2 = opt_finite_f64(item, "max_braking_decel_mps2", 0.0)?;
            let stopping_distance_shortfall_m =
                opt_finite_f64(item, "stopping_distance_shortfall_m", 0.0)?;
            let samples_evaluated = item
                .get("samples_evaluated")
                .and_then(Tree::as_int53)
                .and_then(|v| usize::try_from(v).ok())
                .unwrap_or(21);
            physics_scores.push(PhysicsLawfulnessScore {
                trajectory_id: item
                    .get("trajectory_id")
                    .and_then(Tree::as_str)
                    .unwrap_or("s0")
                    .to_owned(),
                mu,
                gravity_mps2: STANDARD_GRAVITY_MPS2,
                friction_limit_mps2: mu * STANDARD_GRAVITY_MPS2,
                max_curvature_limit_inv_m,
                observed_max_curvature_inv_m,
                max_curvature_violation_inv_m,
                observed_max_accel_norm_mps2,
                max_friction_violation_mps2,
                mean_friction_violation_mps2,
                max_lateral_accel_mps2,
                max_braking_decel_mps2,
                stopping_distance_shortfall_m,
                impossible_stop: item
                    .get("impossible_stop")
                    .and_then(Tree::as_bool)
                    .unwrap_or(false),
                phantom_cornering: item
                    .get("phantom_cornering")
                    .and_then(Tree::as_bool)
                    .unwrap_or(false),
                ackermann_infeasible: item
                    .get("ackermann_infeasible")
                    .and_then(Tree::as_bool)
                    .unwrap_or(false),
                samples_evaluated,
            });
        }
    }

    let mut probe_reports = Vec::new();
    if let Some(probe_path) = req.args.get("probe").and_then(Tree::as_str) {
        let probe_doc = load_json_tree(probe_path, "probe")?;
        let reps = probe_doc
            .get("reports")
            .and_then(Tree::as_array)
            .ok_or_else(|| bad_arg("probe", "probe report JSON missing `reports` array"))?;
        for rep in reps {
            probe_reports.push(LatentProbeReport {
                layer_name: rep
                    .get("layer")
                    .and_then(Tree::as_str)
                    .ok_or_else(|| bad_arg("probe", "probe report missing `layer`"))?
                    .to_owned(),
                variable_name: rep
                    .get("variable")
                    .and_then(Tree::as_str)
                    .ok_or_else(|| bad_arg("probe", "probe report missing `variable`"))?
                    .to_owned(),
                unit: rep
                    .get("unit")
                    .and_then(Tree::as_str)
                    .unwrap_or("")
                    .to_owned(),
                train_clips: rep
                    .get("train_clips")
                    .and_then(Tree::as_int53)
                    .and_then(|v| usize::try_from(v).ok())
                    .unwrap_or(0),
                test_clips: rep
                    .get("test_clips")
                    .and_then(Tree::as_int53)
                    .and_then(|v| usize::try_from(v).ok())
                    .unwrap_or(0),
                train_samples: 0,
                test_samples: 0,
                best_alpha: opt_finite_f64(rep, "best_alpha", 1.0)?,
                held_out_r2: opt_finite_f64(rep, "held_out_r2", 0.0)?,
                held_out_rmse: opt_finite_f64(rep, "held_out_rmse", 0.0)?,
                shuffled_control_r2: opt_finite_f64(rep, "shuffled_control_r2", 0.0)?,
                weights: Vec::new(),
                intercept: 0.0,
            });
        }
    }

    let (model_id, model_weight_id) = if Path::new(model).is_dir() {
        let loaded = load_and_verify_bundle(model, DEFAULT_ADMITTED_LICENSES).map_err(wm_fault)?;
        (loaded.manifest.model_id, loaded.model_weight_id)
    } else {
        let wid = WeightId::from_hex_str(&hash_blob(model.as_bytes()).to_hex())
            .map_err(|e| bad_arg("model", &e.to_string()))?;
        (model.to_owned(), wid)
    };
    let input = PartnerAuditBundleInput {
        model_id,
        model_weight_id,
        license_id,
        dataset_scope: dataset_scope.clone(),
        physics_scores,
        probe_reports,
        yaw_t1_report: None,
        linked_patch_ids: Vec::new(),
        metadata,
        contains_raw_frames,
        contains_derived_tensors,
        redact_private,
    };
    let bundle = build_partner_audit_bundle(&input).map_err(wm_fault)?;
    write_bundle_to_dir(&bundle, out_dir).map_err(wm_fault)?;

    let body = object([
        ("schema", Tree::Str("frob.nexar.audit/1".to_owned())),
        ("bundle_digest", Tree::Str(bundle.bundle_digest_hex)),
        ("out_dir", Tree::Str(out_dir.to_owned())),
        ("dataset_scope", Tree::Str(dataset_scope.as_str())),
        ("execution_authorized", Tree::Bool(false)),
        ("hardware_safety_signoff", Tree::Bool(false)),
        ("sim_to_real_certified", Tree::Bool(false)),
    ]);
    completed_envelope("wm.export-audit", &body, DetClass::D0Exact)
}

fn render_set(
    cx: &DispatchCx,
    req: &ResolvedRequest,
    _: &HandlerContext<'_>,
    _: &mut dyn ProgressEmit,
) -> Result<Envelope, HandlerFault> {
    cx.checkpoint()
        .map_err(|e| HandlerFault::Unmapped(e.to_string()))?;
    let mode = req
        .args
        .get("mode")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("mode", "missing mode"))?;
    if mode != "check" {
        return Err(unavailable_mode("mode", mode, "check"));
    }
    let set_path = req
        .args
        .get("set")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("set", "mode=check requires --set <renderset.json>"))?;
    let doc = load_json_tree(set_path, "set")?;
    let plan_frame_count = doc
        .get("plan_frame_count")
        .and_then(Tree::as_int53)
        .and_then(|v| usize::try_from(v).ok())
        .unwrap_or(0);
    let mut frames = Vec::new();
    if let Some(arr) = doc.get("frames").and_then(Tree::as_array) {
        for item in arr {
            frames.push(RenderFrameLabel {
                frame_index: item
                    .get("frame_index")
                    .and_then(Tree::as_int53)
                    .and_then(|v| usize::try_from(v).ok())
                    .unwrap_or(usize::MAX),
                timestamp_ms: item
                    .get("timestamp_ms")
                    .and_then(Tree::as_int53)
                    .and_then(|v| u64::try_from(v).ok())
                    .unwrap_or(0),
                frame_digest_hex: item
                    .get("frame_digest_hex")
                    .and_then(Tree::as_str)
                    .unwrap_or("")
                    .to_owned(),
            });
        }
    }
    let id_node = doc.get("identity");
    let identity = RendererIdentity {
        browser: id_node
            .and_then(|n| n.get("browser"))
            .and_then(Tree::as_str)
            .unwrap_or("")
            .to_owned(),
        gpu_vendor: id_node
            .and_then(|n| n.get("gpu_vendor"))
            .and_then(Tree::as_str)
            .unwrap_or("")
            .to_owned(),
        shader_hash: id_node
            .and_then(|n| n.get("shader_hash"))
            .and_then(Tree::as_str)
            .unwrap_or("")
            .to_owned(),
        seed: id_node
            .and_then(|n| n.get("seed"))
            .and_then(Tree::as_int53)
            .and_then(|v| u64::try_from(v).ok())
            .unwrap_or(0),
        same_host: id_node
            .and_then(|n| n.get("same_host"))
            .and_then(Tree::as_bool)
            .unwrap_or(false),
    };
    let mut assets = Vec::new();
    if let Some(arr) = doc.get("assets").and_then(Tree::as_array) {
        for item in arr {
            assets.push(RenderAssetRecord {
                asset_id: item
                    .get("asset_id")
                    .and_then(Tree::as_str)
                    .unwrap_or("")
                    .to_owned(),
                licence_admitted: item
                    .get("licence_admitted")
                    .and_then(Tree::as_bool)
                    .unwrap_or(false),
            });
        }
    }
    let declared_set_digest_hex = doc
        .get("declared_set_digest_hex")
        .and_then(Tree::as_str)
        .unwrap_or("")
        .to_owned();
    let pair_base_digests = match doc.get("pair_base_digests") {
        None | Some(Tree::Null) => None,
        Some(node) => {
            let arr = node.as_array().ok_or_else(|| {
                bad_arg(
                    "set",
                    "`pair_base_digests` must be a 2-element array of hex strings",
                )
            })?;
            if arr.len() != 2 {
                return Err(bad_arg(
                    "set",
                    "`pair_base_digests` must contain exactly 2 digest strings",
                ));
            }
            let first = arr[0]
                .as_str()
                .ok_or_else(|| bad_arg("set", "`pair_base_digests[0]` must be a string"))?;
            let second = arr[1]
                .as_str()
                .ok_or_else(|| bad_arg("set", "`pair_base_digests[1]` must be a string"))?;
            Some((first.to_owned(), second.to_owned()))
        }
    };

    let record = RenderSetRecord {
        plan_frame_count,
        frames,
        identity,
        assets,
        declared_set_digest_hex,
        pair_base_digests,
    };
    let receipt = check_renderset(&record).map_err(wm_fault)?;
    let body = object([
        ("mode", Tree::Str("check".to_owned())),
        ("frame_count", Tree::Num(receipt.frame_count.to_string())),
        ("set_digest", Tree::Str(receipt.computed_set_digest_hex)),
        (
            "is_data_not_observation",
            Tree::Bool(receipt.is_data_not_observation),
        ),
        ("execution_authorized", Tree::Bool(false)),
        ("hardware_safety_signoff", Tree::Bool(false)),
        ("sim_to_real_certified", Tree::Bool(false)),
    ]);
    completed_envelope("wm.render-set", &body, DetClass::D0Exact)
}
