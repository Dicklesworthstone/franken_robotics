//! World-Model & Nexar Integration verb handlers (`VERBS-wm`, `UWM-01`..`UWM-12`).
//!
//! Wires real, zero-mock `frob-worldmodel` handlers into `frob-verbs` dispatch for all ten verbs:
//! - `wm.load`, `wm.infer`, `wm.audit-physics`, `wm.probe-latent` (`decode` | `causal` |
//!   `domain-gap`), `wm.dream-vs-referee`, `wm.decode-check`, `wm.rollout`, `wm.head-refine`,
//!   `wm.export-audit`, and `wm.render-set`.

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use frob_core::evidence::{
    ClaimKind, ClaimProduct, DetClass, FlagSet, InputRef, RealityScope, Scope, TierMeet,
};
use frob_core::id::hash_blob;
use frob_core::refusal::{Repair, RetryPolicy};
use frob_weights::WeightId;
use frob_weights::linalg::Matrix;
use frob_weights::operators::EditTargetScope;
use frob_weights::safetensors::SafeTensorsArchive;
use frob_weights::xray::{Activation, DenseLayer};
use frob_worldmodel::causal::run_causal_probe;
use frob_worldmodel::controller::{ShieldLimits, WorldModelController, evaluate_dream_vs_referee};
use frob_worldmodel::domain_gap::evaluate_domain_gap;
use frob_worldmodel::refine::{HeadRefineRequest, run_decode_check, run_head_refine};
use frob_worldmodel::{
    CandidateTrajectory, DEFAULT_ADMITTED_LICENSES, DEFAULT_RIDGE_ALPHAS, DatasetScope,
    ExportDoorOptions, ExportPilotSummary, FrameWindowInput, FrameWindowSpec, GroupSplitKey,
    GroupedProbeSample, LabelTimingSpec, LatentProbeReport, MAX_ARRAY_BYTES, MAX_MANIFEST_BYTES,
    PadPolicy, PartnerAuditBundleInput, PhysicsLawfulnessScore, ProbeSample, RenderAssetRecord,
    RenderFrameLabel, RenderSetRecord, RendererIdentity, STANDARD_GRAVITY_MPS2,
    SubprocessWorkerConfig, SubprocessWorldModel, SyntheticMockWorldModel, TailHypothesisVerdict,
    TemporalMetamorphicReading, TrajectoryPoint, VehicleKinematics, WmDeterminism,
    WorldModelBackend, WorldModelError, YawEquivarianceReport, apply_lineage_and_heldout_hygiene,
    audit_trajectory, build_partner_audit_bundle_with_options, check_renderset, evaluate_suite,
    evaluate_temporal_metamorphic, fit_clip_grouped_ridge, fit_grouped_ridge,
    load_and_verify_bundle, load_scenario_suite, parse_frozen_probe_protocol,
    parse_world_model_manifest_toml, split_grouped_samples, split_samples_by_clip,
    validate_target_for_scope, verify_describe_handshake, write_bundle_to_dir,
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
    table.register("wm.dream-vs-referee", Arc::new(FnHandler(dream_vs_referee)));
    table.register("wm.decode-check", Arc::new(FnHandler(decode_check)));
    table.register("wm.rollout", Arc::new(FnHandler(rollout)));
    table.register("wm.head-refine", Arc::new(FnHandler(head_refine)));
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
    let bytes = read_bounded_regular(Path::new(path_str), MAX_ARRAY_BYTES, param)?;
    Tree::parse(&bytes)
        .map_err(|e| bad_arg(param, &format!("invalid JSON `{path_str}`: {}", e.message)))
}

fn read_bounded_regular(path: &Path, cap: usize, param: &str) -> Result<Vec<u8>, HandlerFault> {
    let meta = fs::symlink_metadata(path)
        .map_err(|e| bad_arg(param, &format!("cannot stat `{}`: {e}", path.display())))?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err(bad_arg(
            param,
            &format!("`{}` must be a regular non-symlink file", path.display()),
        ));
    }
    if meta.len() > cap as u64 {
        return Err(bad_arg(
            param,
            &format!("`{}` exceeds bounded cap ({cap} bytes)", path.display()),
        ));
    }
    let file = fs::File::open(path)
        .map_err(|e| bad_arg(param, &format!("cannot open `{}`: {e}", path.display())))?;
    let mut out = Vec::with_capacity(meta.len() as usize);
    file.take(cap as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|e| bad_arg(param, &format!("cannot read `{}`: {e}", path.display())))?;
    if out.len() > cap {
        return Err(bad_arg(
            param,
            &format!("`{}` grew past bounded cap ({cap} bytes)", path.display()),
        ));
    }
    Ok(out)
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

fn resolve_worker_script(expected_script_blake3: Option<&str>) -> Result<PathBuf, HandlerFault> {
    let candidate = if let Some(override_path) = env::var_os("FROB_WM_WORKER_SCRIPT") {
        let p = PathBuf::from(override_path);
        if p.is_file() { Some(p) } else { None }
    } else {
        let rel = Path::new("scripts/workers/nexar_wm_worker.py");
        if rel.is_file() {
            Some(rel.to_path_buf())
        } else if let Ok(cwd) = env::current_dir()
            && let Some(found) = cwd.ancestors().map(|a| a.join(rel)).find(|c| c.is_file())
        {
            Some(found)
        } else {
            let from_manifest = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .join(rel);
            if from_manifest.is_file() {
                Some(from_manifest)
            } else {
                None
            }
        }
    };
    let script_path = candidate.ok_or_else(|| {
        wm_fault(WorldModelError::WorkerFault {
            detail: "scripts/workers/nexar_wm_worker.py not found in workspace".to_owned(),
        })
    })?;
    if let Some(expected_raw) = expected_script_blake3
        && !expected_raw.is_empty()
    {
        let expected_hex = expected_raw.strip_prefix("b3:").unwrap_or(expected_raw);
        let bytes = fs::read(&script_path).map_err(|e| {
            wm_fault(WorldModelError::WorkerFault {
                detail: format!("cannot read worker script `{}`: {e}", script_path.display()),
            })
        })?;
        let actual_hex = hash_blob(&bytes).to_hex();
        if actual_hex != expected_hex {
            return Err(wm_fault(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "worker.script_blake3 mismatch at /manifest/worker.script_blake3: observed=b3:{actual_hex}, required={expected_raw}"
                ),
            }));
        }
    }
    let script_path = fs::canonicalize(&script_path).unwrap_or(script_path);
    Ok(script_path)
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

fn parse_clip_frames_2d(
    clip_doc: &Tree,
    spec: &FrameWindowSpec,
    latent_dim: usize,
    max_elems: usize,
) -> Result<Vec<Vec<f64>>, HandlerFault> {
    if let Some(frames_node) = clip_doc.get("frames") {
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
        Ok(parsed)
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
            .is_none_or(|n| n > max_elems)
        {
            return Err(bad_arg(
                "clip",
                "synthetic frame_count * frame_dim exceeds 1_000_000 element cap",
            ));
        }
        Ok((0..frame_count)
            .map(|idx| (0..frame_dim).map(|j| ((idx + j) as f64) * 0.01).collect())
            .collect())
    }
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
    let explicit_taps: Option<Vec<String>> =
        req.args.get("tap_layers").and_then(Tree::as_str).map(|s| {
            s.split(',')
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(str::to_owned)
                .collect()
        });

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

    let loaded_bundle = if Path::new(model_arg).is_dir() {
        Some(load_and_verify_bundle(model_arg, DEFAULT_ADMITTED_LICENSES).map_err(wm_fault)?)
    } else {
        None
    };

    let tap_layers: Vec<String> = match explicit_taps {
        Some(t) => t,
        None => loaded_bundle
            .as_ref()
            .and_then(|l| l.manifest.tap_layers.last().cloned())
            .map(|last| vec![last])
            .unwrap_or_else(|| vec!["blocks.11".to_owned()]),
    };

    // UWM-01 §2: verify every needed release fact BEFORE any worker is started.
    if let Some(ref loaded) = loaded_bundle {
        loaded
            .manifest
            .release_facts
            .require_for_verb("wm.infer", !tap_layers.is_empty())
            .map_err(wm_fault)?;
    }

    let (model_id, spec, model_weight_id, latent_dim) = if let Some(ref loaded) = loaded_bundle {
        let spec = FrameWindowSpec {
            num_frames: loaded.manifest.num_frames,
            fps_num: loaded.manifest.fps_num,
            fps_den: loaded.manifest.fps_den,
            width: loaded.manifest.frame_width,
            height: loaded.manifest.frame_height,
            pad_policy,
        };
        (
            loaded.manifest.model_id.clone(),
            spec,
            loaded.model_weight_id.clone(),
            loaded.manifest.latent_dim.max(1),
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

    // Optional raw `.npy` RGB frame path (e.g., `(16, H, W, 3)` uint8 for BADAS 3.0 live inference).
    let raw_frames_npy_bytes: Option<Vec<u8>> =
        if let Some(npy_rel) = clip_doc.get("frames_npy").and_then(Tree::as_str) {
            let p = Path::new(npy_rel);
            let resolved = if p.is_absolute() {
                p.to_path_buf()
            } else {
                Path::new(clip_path)
                    .parent()
                    .unwrap_or_else(|| Path::new("."))
                    .join(p)
            };
            let bytes = read_bounded_regular(&resolved, MAX_ARRAY_BYTES, "clip")?;
            Some(bytes)
        } else {
            None
        };

    let (output, taps) = if backend_name == "track-a" {
        let expected_script_b3 = loaded_bundle
            .as_ref()
            .and_then(|l| l.manifest.release_facts.worker_script_blake3.as_deref());
        let worker_script = resolve_worker_script(expected_script_b3)?;
        let cache_dir = req
            .args
            .get("cache_dir")
            .and_then(Tree::as_str)
            .map(PathBuf::from)
            .unwrap_or_else(|| env::temp_dir().join("frob-wm-cli-cache"));
        let scratch_dir = unique_cli_scratch_dir();
        let is_real_hf_bundle = loaded_bundle.is_some()
            && Path::new(model_arg).join("config.json").is_file()
            && Path::new(model_arg).join("model.safetensors").is_file();

        if let (Some(loaded), Some(raw_bytes)) =
            (loaded_bundle.as_ref(), raw_frames_npy_bytes.as_deref())
        {
            let mut args = vec![worker_script.to_string_lossy().into_owned()];
            if is_real_hf_bundle {
                let abs_model_dir =
                    fs::canonicalize(model_arg).unwrap_or_else(|_| PathBuf::from(model_arg));
                args.extend([
                    "--mode".to_owned(),
                    "nexar-hf".to_owned(),
                    "--model-dir".to_owned(),
                    abs_model_dir.to_string_lossy().into_owned(),
                    "--device".to_owned(),
                    "auto".to_owned(),
                    "--serve".to_owned(),
                ]);
            } else {
                args.extend([
                    "--mode".to_owned(),
                    "synthetic".to_owned(),
                    "--latent-dim".to_owned(),
                    latent_dim.to_string(),
                    "--serve".to_owned(),
                ]);
            }
            let cfg = SubprocessWorkerConfig {
                program: "python3".to_owned(),
                args,
                model_weight_id,
                window_spec: spec,
                scratch_dir,
                watchdog_timeout_ms: if is_real_hf_bundle { 180_000 } else { 15_000 },
                verify_d2_tolerance: None,
            };
            let worker = SubprocessWorldModel::new(cfg, cache_dir).map_err(wm_fault)?;
            let pool_tokens = clip_doc
                .get("pool_tokens")
                .and_then(Tree::as_bool)
                .unwrap_or(true);
            let (out, taps_opt, _measured) = worker
                .infer_raw_npy_window(
                    &loaded.manifest,
                    &loaded.mark(),
                    &clip_id,
                    &scope,
                    raw_bytes,
                    &tap_layers,
                    seed,
                    pool_tokens,
                )
                .map_err(wm_fault)?;
            (out, taps_opt)
        } else {
            const MAX_SYNTHETIC_FRAME_ELEMS: usize = 1_000_000;
            let frames =
                parse_clip_frames_2d(&clip_doc, &spec, latent_dim, MAX_SYNTHETIC_FRAME_ELEMS)?;
            let clip = FrameWindowInput {
                clip_id,
                scope,
                frames,
                fps_num,
                fps_den,
            };
            let use_serve = loaded_bundle
                .as_ref()
                .is_some_and(|l| l.manifest.release_facts.worker_script_blake3.is_some());
            let mut args = vec![
                worker_script.to_string_lossy().into_owned(),
                "--mode".to_owned(),
                "synthetic".to_owned(),
                "--latent-dim".to_owned(),
                latent_dim.to_string(),
            ];
            if use_serve {
                args.push("--serve".to_owned());
            }
            let cfg = SubprocessWorkerConfig {
                program: "python3".to_owned(),
                args,
                model_weight_id,
                window_spec: spec,
                scratch_dir,
                watchdog_timeout_ms: 15_000,
                verify_d2_tolerance: Some(1e-5),
            };
            let worker = SubprocessWorldModel::new(cfg, cache_dir).map_err(wm_fault)?;
            if use_serve
                && let Some(ref loaded) = loaded_bundle
                && !worker
                    .has_cached_window(&clip, &tap_layers)
                    .map_err(wm_fault)?
            {
                let desc = worker.describe().map_err(wm_fault)?;
                let _ = verify_describe_handshake(&loaded.manifest, &desc).map_err(wm_fault)?;
            }
            worker
                .infer_window(&clip, &tap_layers, seed)
                .map_err(wm_fault)?
        }
    } else {
        const MAX_SYNTHETIC_FRAME_ELEMS: usize = 1_000_000;
        let frames = parse_clip_frames_2d(&clip_doc, &spec, latent_dim, MAX_SYNTHETIC_FRAME_ELEMS)?;
        let clip = FrameWindowInput {
            clip_id,
            scope,
            frames,
            fps_num,
            fps_den,
        };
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

    let scores: Vec<(String, PhysicsLawfulnessScore)> = if Path::new(clips_path)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("json"))
    {
        let doc = load_json_tree(clips_path, "clips")?;
        let traj_arr = doc
            .get("trajectories")
            .and_then(Tree::as_array)
            .ok_or_else(|| bad_arg("clips", "trajectory JSON missing `trajectories` array"))?;
        if traj_arr.is_empty() {
            return Err(bad_arg("clips", "`trajectories` array must be non-empty"));
        }
        let default_mu = opt_finite_f64(&doc, "mu", 0.85)?;
        if default_mu <= 0.0 {
            return Err(bad_arg("clips", "trajectory default mu must be > 0"));
        }
        let default_dt = opt_finite_f64(&doc, "dt_s", 0.1)?;
        let mut out = Vec::with_capacity(traj_arr.len());
        for (idx, item) in traj_arr.iter().enumerate() {
            let id = item
                .get("id")
                .and_then(Tree::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| format!("traj-{idx}"));
            let item_mu = mu_override.unwrap_or(opt_finite_f64(item, "mu", default_mu)?);
            if item_mu <= 0.0 {
                return Err(bad_arg("clips", "trajectory mu must be > 0"));
            }
            let dt_s = opt_finite_f64(item, "dt_s", default_dt)?;
            if dt_s <= 0.0 {
                return Err(bad_arg("clips", "trajectory dt_s must be > 0"));
            }
            let vehicle = match item.get("vehicle_profile").and_then(Tree::as_str) {
                Some("zoo-ackermann") => VehicleKinematics::zoo_ackermann(),
                _ => VehicleKinematics::passenger_car(),
            };
            let pts: Vec<TrajectoryPoint> = if let Some(xy_arr) =
                item.get("points_xy").and_then(Tree::as_array)
            {
                let mut v = Vec::with_capacity(xy_arr.len());
                for (step, p) in xy_arr.iter().enumerate() {
                    let pair = p
                        .as_array()
                        .filter(|a| a.len() == 2)
                        .ok_or_else(|| bad_arg("clips", "points_xy entry must be [x, y]"))?;
                    let x_m = pair[0]
                        .as_f64()
                        .filter(|f| f.is_finite())
                        .ok_or_else(|| bad_arg("clips", "non-finite x in points_xy"))?;
                    let y_m = pair[1]
                        .as_f64()
                        .filter(|f| f.is_finite())
                        .ok_or_else(|| bad_arg("clips", "non-finite y in points_xy"))?;
                    v.push(TrajectoryPoint {
                        x_m,
                        y_m,
                        t_s: (step as f64) * dt_s,
                    });
                }
                v
            } else if let Some(p_arr) = item.get("points").and_then(Tree::as_array) {
                let mut v = Vec::with_capacity(p_arr.len());
                for p in p_arr {
                    let x_m = p
                        .get("x_m")
                        .and_then(Tree::as_f64)
                        .filter(|f| f.is_finite())
                        .ok_or_else(|| bad_arg("clips", "trajectory point missing finite `x_m`"))?;
                    let y_m = p
                        .get("y_m")
                        .and_then(Tree::as_f64)
                        .filter(|f| f.is_finite())
                        .ok_or_else(|| bad_arg("clips", "trajectory point missing finite `y_m`"))?;
                    let t_s = p
                        .get("t_s")
                        .and_then(Tree::as_f64)
                        .filter(|f| f.is_finite())
                        .ok_or_else(|| bad_arg("clips", "trajectory point missing finite `t_s`"))?;
                    v.push(TrajectoryPoint { x_m, y_m, t_s });
                }
                v
            } else {
                return Err(bad_arg(
                    "clips",
                    "trajectory entry missing `points_xy` or `points`",
                ));
            };
            let score = audit_trajectory(&id, &pts, &vehicle, item_mu, STANDARD_GRAVITY_MPS2)
                .map_err(wm_fault)?;
            out.push((id, score));
        }
        out
    } else {
        let mut scenarios = load_scenario_suite(clips_path).map_err(wm_fault)?;
        if let Some(mu) = mu_override {
            for s in &mut scenarios {
                s.mu = mu;
            }
        }
        let results = evaluate_suite(&scenarios).map_err(wm_fault)?;
        results
            .into_iter()
            .map(|r| (r.scenario.id, r.score))
            .collect()
    };

    let impossible_stop_count = scores.iter().filter(|(_, s)| s.impossible_stop).count();
    let phantom_cornering_count = scores.iter().filter(|(_, s)| s.phantom_cornering).count();
    let ackermann_infeasible_count = scores
        .iter()
        .filter(|(_, s)| s.ackermann_infeasible)
        .count();

    let mut items = Vec::with_capacity(scores.len());
    for (id, score) in &scores {
        items.push(object([
            ("id", Tree::Str(id.clone())),
            ("mu", num_f64(score.mu)?),
            (
                "max_friction_violation_mps2",
                num_f64(score.max_friction_violation_mps2)?,
            ),
            (
                "max_curvature_violation_inv_m",
                num_f64(score.max_curvature_violation_inv_m)?,
            ),
            ("impossible_stop", Tree::Bool(score.impossible_stop)),
            ("phantom_cornering", Tree::Bool(score.phantom_cornering)),
            (
                "ackermann_infeasible",
                Tree::Bool(score.ackermann_infeasible),
            ),
        ]));
    }
    let body = object([
        ("model", Tree::Str(model.to_owned())),
        ("scenario_count", Tree::Num(scores.len().to_string())),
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

fn parse_grouped_probe_samples(
    items: &[Tree],
    split_key: GroupSplitKey,
) -> Result<Vec<GroupedProbeSample>, HandlerFault> {
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let clip_id = item
            .get("clip_id")
            .and_then(Tree::as_str)
            .ok_or_else(|| bad_arg("cache", "sample missing `clip_id`"))?
            .to_owned();
        let drive_opt = item
            .get("drive_id")
            .and_then(Tree::as_str)
            .filter(|s| !s.trim().is_empty());
        let device_opt = item
            .get("device_id")
            .and_then(Tree::as_str)
            .filter(|s| !s.trim().is_empty());
        let geo_opt = item
            .get("geo_cell_id")
            .and_then(Tree::as_str)
            .filter(|s| !s.trim().is_empty());
        match split_key {
            GroupSplitKey::Drive if drive_opt.is_none() => {
                return Err(wm_fault(WorldModelError::ProbeInput {
                    detail: "split_by=drive requires non-empty `drive_id` on every probe sample"
                        .to_owned(),
                }));
            }
            GroupSplitKey::Device if device_opt.is_none() => {
                return Err(wm_fault(WorldModelError::ProbeInput {
                    detail: "split_by=device requires non-empty `device_id` on every probe sample"
                        .to_owned(),
                }));
            }
            GroupSplitKey::GeoCell if geo_opt.is_none() => {
                return Err(wm_fault(WorldModelError::ProbeInput {
                    detail:
                        "split_by=geo-cell requires non-empty `geo_cell_id` on every probe sample"
                            .to_owned(),
                }));
            }
            _ => {}
        }
        let drive_id = drive_opt.unwrap_or(&clip_id).to_owned();
        let device_id = device_opt.unwrap_or(&drive_id).to_owned();
        let geo_cell_id = geo_opt.unwrap_or(&drive_id).to_owned();
        let is_released_example_clip = item
            .get("is_released_example_clip")
            .and_then(Tree::as_bool)
            .unwrap_or(false);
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
        out.push(GroupedProbeSample {
            clip_id,
            drive_id,
            device_id,
            geo_cell_id,
            is_released_example_clip,
            latent,
            target,
        });
    }
    Ok(out)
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
    let cache_path = req
        .args
        .get("cache")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("cache", "missing probe dataset path"))?;
    let doc = load_json_tree(cache_path, "cache")?;

    // When `model` points to a bundle directory with a sectioned `model_manifest.toml`,
    // enforce UWM-01 §2 / UWM-02 release-fact pre-flight checks BEFORE running the probe.
    let loaded_manifest = {
        let man_path = Path::new(model).join("model_manifest.toml");
        if Path::new(model).is_dir() && man_path.is_file() {
            let meta = fs::symlink_metadata(&man_path).map_err(|e| {
                wm_fault(WorldModelError::ManifestCorrupt {
                    detail: format!("cannot stat model_manifest.toml: {e}"),
                })
            })?;
            if meta.file_type().is_symlink()
                || !meta.file_type().is_file()
                || meta.len() > MAX_MANIFEST_BYTES as u64
            {
                return Err(wm_fault(WorldModelError::ManifestCorrupt {
                    detail: "model_manifest.toml must be a regular file within size cap".to_owned(),
                }));
            }
            let bytes = fs::read(&man_path).map_err(|e| {
                wm_fault(WorldModelError::ManifestCorrupt {
                    detail: format!("cannot read model_manifest.toml: {e}"),
                })
            })?;
            Some(parse_world_model_manifest_toml(&bytes).map_err(wm_fault)?)
        } else {
            None
        }
    };
    if let Some(ref man) = loaded_manifest
        && !man.release_facts.sources.is_empty()
    {
        match mode {
            "causal" => man
                .release_facts
                .require_for_verb("wm.probe-latent:causal", true)
                .map_err(wm_fault)?,
            "decode" => {
                let want_rand = req
                    .args
                    .get("controls")
                    .and_then(Tree::as_str)
                    .is_some_and(|c| c.split(',').any(|tok| tok.trim() == "random-init"));
                let verb_key = if want_rand {
                    "wm.probe-latent:random-init"
                } else {
                    "wm.probe-latent"
                };
                man.release_facts
                    .require_for_verb(verb_key, true)
                    .map_err(wm_fault)?;
            }
            _ => {}
        }
    }

    if mode == "causal" {
        let latents = parse_f64_2d(&doc, "latents")?;
        let targets = parse_f64_1d(&doc, "targets")?;
        let head_weights = parse_f64_1d(&doc, "head_weights")?;
        let head_bias = opt_finite_f64(&doc, "head_bias", 0.0)?;
        let deltas = match doc.get("deltas") {
            Some(_) => parse_f64_1d(&doc, "deltas")?,
            None => vec![-2.0, -1.0, 0.0, 1.0, 2.0],
        };
        let target_slope = match doc.get("target_slope") {
            None | Some(Tree::Null) => None,
            Some(node) => Some(
                node.as_f64()
                    .filter(|v| v.is_finite())
                    .ok_or_else(|| bad_arg("target_slope", "expected finite number"))?,
            ),
        };
        let slope_tol = opt_finite_f64(&doc, "slope_tolerance", 0.1)?;
        let seed = match doc.get("seed") {
            None | Some(Tree::Null) => 7u64,
            Some(node) => node
                .as_int53()
                .and_then(|v| u64::try_from(v).ok())
                .ok_or_else(|| bad_arg("seed", "expected non-negative integer"))?,
        };
        let rep = run_causal_probe(
            &latents,
            &targets,
            &head_weights,
            head_bias,
            &deltas,
            target_slope,
            slope_tol,
            seed,
        )
        .map_err(wm_fault)?;
        let causal_obj = object([
            ("r2_before", num_f64(rep.leace.r2_before)?),
            ("r2_after_leace", num_f64(rep.leace.r2_after_leace)?),
            (
                "post_erasure_max_cov",
                num_f64(rep.leace.post_erasure_max_cov)?,
            ),
            (
                "r2_after_random_control",
                num_f64(rep.leace.r2_after_random_control)?,
            ),
            (
                "causal_specificity_gap",
                num_f64(rep.leace.causal_specificity_gap)?,
            ),
            (
                "relative_distortion",
                num_f64(rep.leace.relative_distortion)?,
            ),
            ("observed_slope", num_f64(rep.observed_slope)?),
            ("causal_verdict_pass", Tree::Bool(rep.causal_verdict_pass)),
        ]);
        let body = object([
            ("model", Tree::Str(model.to_owned())),
            ("mode", Tree::Str("causal".to_owned())),
            ("reports", Tree::Arr(Vec::new())),
            ("causal", causal_obj),
            ("execution_authorized", Tree::Bool(false)),
            ("hardware_safety_signoff", Tree::Bool(false)),
            ("sim_to_real_certified", Tree::Bool(false)),
        ]);
        return completed_envelope("wm.probe-latent", &body, DetClass::D0Exact);
    }

    if mode == "domain-gap" {
        let real_latents = parse_f64_2d(&doc, "real_latents")?;
        let render_latents = parse_f64_2d(&doc, "render_latents")?;
        let real_ref = match doc.get("real_ref_split") {
            Some(_) => Some(parse_f64_2d(&doc, "real_ref_split")?),
            None => None,
        };
        let ranking_real = match doc.get("ranking_real") {
            Some(_) => Some(parse_f64_1d(&doc, "ranking_real")?),
            None => None,
        };
        let ranking_render = match doc.get("ranking_render") {
            Some(_) => Some(parse_f64_1d(&doc, "ranking_render")?),
            None => None,
        };
        let bandwidth = match doc.get("bandwidth_h") {
            None | Some(Tree::Null) => None,
            Some(node) => Some(
                node.as_f64()
                    .filter(|v| v.is_finite() && *v > 0.0)
                    .ok_or_else(|| bad_arg("bandwidth_h", "expected finite positive number"))?,
            ),
        };
        let delta = opt_finite_f64(&doc, "equivalence_delta", 0.5)?;
        let render_source = doc
            .get("render_source")
            .and_then(Tree::as_str)
            .unwrap_or("uwm12-threejs");
        let scene_family = doc
            .get("scene_family")
            .and_then(Tree::as_str)
            .unwrap_or("cruise");
        let layer_name = doc
            .get("layer")
            .and_then(Tree::as_str)
            .unwrap_or("blocks.11")
            .to_owned();
        let rep = evaluate_domain_gap(
            model,
            &[layer_name],
            render_source,
            scene_family,
            &real_latents,
            &render_latents,
            real_ref.as_deref(),
            bandwidth,
            delta,
            ranking_real.as_deref(),
            ranking_render.as_deref(),
        )
        .map_err(wm_fault)?;
        let mut dg_fields = vec![
            ("schema".into(), Tree::Str(rep.schema)),
            ("gate_scope".into(), Tree::Str(rep.gate_scope)),
            ("bandwidth_h".into(), num_f64(rep.bandwidth_h)?),
            ("mmd2_unbiased".into(), num_f64(rep.mmd2_unbiased)?),
            ("c2st_raw_accuracy".into(), num_f64(rep.c2st_raw_accuracy)?),
            ("c2st_effect_size".into(), num_f64(rep.c2st_effect_size)?),
            (
                "in_support_fraction".into(),
                num_f64(rep.in_support_fraction)?,
            ),
            ("passed".into(), Tree::Bool(rep.passed)),
            ("receipt_digest".into(), Tree::Str(rep.receipt_digest)),
        ];
        if let Some(rho) = rep.spearman_rho {
            dg_fields.push(("spearman_rho".into(), num_f64(rho)?));
        }
        if let Some(eq) = rep.equivalence_ratio {
            dg_fields.push(("equivalence_ratio".into(), num_f64(eq)?));
        }
        let body = object([
            ("model", Tree::Str(model.to_owned())),
            ("mode", Tree::Str("domain-gap".to_owned())),
            ("reports", Tree::Arr(Vec::new())),
            ("domain_gap", Tree::Obj(dg_fields)),
            ("execution_authorized", Tree::Bool(false)),
            ("hardware_safety_signoff", Tree::Bool(false)),
            ("sim_to_real_certified", Tree::Bool(false)),
        ]);
        return completed_envelope("wm.probe-latent", &body, DetClass::D0Exact);
    }

    if mode != "decode" {
        return Err(bad_arg("mode", "expected decode, causal, or domain-gap"));
    }
    let protocol = if let Some(proto_path) = req.args.get("protocol").and_then(Tree::as_str) {
        let proto_bytes = fs::read(proto_path)
            .map_err(|e| bad_arg("protocol", &format!("cannot read `{proto_path}`: {e}")))?;
        Some(parse_frozen_probe_protocol(&proto_bytes).map_err(wm_fault)?)
    } else {
        None
    };
    let split_key = if let Some(raw_sb) = req.args.get("split_by").and_then(Tree::as_str) {
        GroupSplitKey::parse(raw_sb).map_err(wm_fault)?
    } else if let Some(ref proto) = protocol {
        proto.split_by
    } else {
        GroupSplitKey::Clip
    };
    let layer = doc
        .get("layer")
        .and_then(Tree::as_str)
        .unwrap_or("blocks.11");
    let variable = req
        .args
        .get("targets")
        .and_then(Tree::as_str)
        .and_then(|s| s.split(',').next().map(str::trim))
        .filter(|s| !s.is_empty())
        .or_else(|| doc.get("variable").and_then(Tree::as_str))
        .unwrap_or("speed");
    let unit = doc.get("unit").and_then(Tree::as_str).unwrap_or("m/s");
    let scope_raw = doc
        .get("dataset_scope")
        .and_then(Tree::as_str)
        .unwrap_or("synthetic");
    let scope = DatasetScope::parse(scope_raw).map_err(wm_fault)?;
    validate_target_for_scope(variable, &scope).map_err(wm_fault)?;
    if let Some(timing_node) = doc.get("timing_spec") {
        let t_str = timing_node.get("timing").and_then(Tree::as_str);
        let i_str = timing_node.get("interpolation").and_then(Tree::as_str);
        let rate = opt_finite_f64(timing_node, "source_rate_hz", 1.0)?;
        let _ = LabelTimingSpec::parse(t_str, i_str, rate).map_err(wm_fault)?;
    }
    if let Some(meta_node) = doc.get("temporal_metamorphic") {
        let val_true = parse_f64_1d(meta_node, "val_true")?;
        let val_pred_w1 = parse_f64_1d(meta_node, "val_pred_w1")?;
        let test_true = parse_f64_1d(meta_node, "test_true")?;
        let test_pred_w1 = parse_f64_1d(meta_node, "test_pred_w1")?;
        let test_pred_w2 = parse_f64_1d(meta_node, "test_pred_w2")?;
        let test_pred_w_sh = parse_f64_1d(meta_node, "test_pred_w_sh")?;
        let value_floor = opt_finite_f64(meta_node, "value_floor", 1.0)?;
        let train_abs_max = opt_finite_f64(meta_node, "train_abs_max", 40.0)?;
        let stride_band = protocol.as_ref().map_or((1.5, 2.5), |p| p.stride_band);
        let min_shuffle_drop = protocol.as_ref().map_or(0.5, |p| p.min_shuffle_drop);
        let meta_rep = evaluate_temporal_metamorphic(
            &val_true,
            &val_pred_w1,
            &test_true,
            &test_pred_w1,
            &test_pred_w2,
            &test_pred_w_sh,
            value_floor,
            train_abs_max,
            stride_band,
            min_shuffle_drop,
        )
        .map_err(wm_fault)?;
        let require_temporal = meta_node
            .get("require_temporal")
            .and_then(Tree::as_bool)
            .unwrap_or(false);
        if require_temporal && meta_rep.reading != TemporalMetamorphicReading::Temporal {
            return Err(wm_fault(WorldModelError::ProbeInput {
                detail: format!(
                    "temporal metamorphic control classified backend as `{}` (rho_stride={:.3}, shuffle_drop={:.3}); required `temporal`",
                    meta_rep.reading.as_str(),
                    meta_rep.rho_stride,
                    meta_rep.shuffle_drop
                ),
            }));
        }
    }

    let alphas_slice: &[f64] = protocol
        .as_ref()
        .map_or(DEFAULT_RIDGE_ALPHAS, |p| p.alphas.as_slice());

    let sectioned_facts = loaded_manifest
        .as_ref()
        .filter(|m| !m.release_facts.sources.is_empty())
        .map(|m| &m.release_facts);
    let rep = if let (Some(tr_arr), Some(te_arr)) = (
        doc.get("train_samples").and_then(Tree::as_array),
        doc.get("test_samples").and_then(Tree::as_array),
    ) {
        let mut train = parse_grouped_probe_samples(tr_arr, split_key)?;
        let mut test = parse_grouped_probe_samples(te_arr, split_key)?;
        if let Some(facts) = sectioned_facts {
            let tr_hyg =
                apply_lineage_and_heldout_hygiene(facts, variable, &train).map_err(wm_fault)?;
            let te_hyg =
                apply_lineage_and_heldout_hygiene(facts, variable, &test).map_err(wm_fault)?;
            train = tr_hyg.eligible_heldout_samples;
            test = te_hyg.eligible_heldout_samples;
            if train.is_empty() || test.is_empty() {
                return Err(wm_fault(WorldModelError::ProbeInput {
                    detail: "not-run: no-held-out-clips (manifest excludes released example clips)"
                        .to_owned(),
                }));
            }
        }
        fit_grouped_ridge(
            layer,
            variable,
            unit,
            &train,
            &test,
            split_key,
            alphas_slice,
        )
        .map_err(wm_fault)?
    } else {
        let raw_samples = doc
            .get("samples")
            .and_then(Tree::as_array)
            .ok_or_else(|| bad_arg("cache", "missing `samples` array"))?;
        let has_group_fields = raw_samples.iter().any(|item| {
            item.get("drive_id").is_some()
                || item.get("device_id").is_some()
                || item.get("geo_cell_id").is_some()
                || item.get("is_released_example_clip").is_some()
        });
        if split_key != GroupSplitKey::Clip || sectioned_facts.is_some() || has_group_fields {
            let mut grouped = parse_grouped_probe_samples(raw_samples, split_key)?;
            if let Some(facts) = sectioned_facts {
                let hyg = apply_lineage_and_heldout_hygiene(facts, variable, &grouped)
                    .map_err(wm_fault)?;
                grouped = hyg.eligible_heldout_samples;
                if grouped.is_empty() {
                    return Err(wm_fault(WorldModelError::ProbeInput {
                        detail:
                            "not-run: no-held-out-clips (manifest excludes released example clips)"
                                .to_owned(),
                    }));
                }
            }
            let (train, test) =
                split_grouped_samples(&grouped, split_key, 0.25).map_err(wm_fault)?;
            fit_grouped_ridge(
                layer,
                variable,
                unit,
                &train,
                &test,
                split_key,
                alphas_slice,
            )
            .map_err(wm_fault)?
        } else {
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
            fit_clip_grouped_ridge(layer, variable, unit, &train, &test, alphas_slice)
                .map_err(wm_fault)?
        }
    };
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

    let (model_id, model_weight_id, bundle_license_id) = if Path::new(model).is_dir() {
        let loaded = load_and_verify_bundle(model, DEFAULT_ADMITTED_LICENSES).map_err(wm_fault)?;
        if !loaded.manifest.release_facts.sources.is_empty() {
            loaded
                .manifest
                .release_facts
                .require_for_verb("wm.export-audit", false)
                .map_err(wm_fault)?;
        }
        (
            loaded.manifest.model_id,
            loaded.model_weight_id,
            Some(loaded.license.license_id),
        )
    } else {
        let wid = WeightId::from_hex_str(&hash_blob(model.as_bytes()).to_hex())
            .map_err(|e| bad_arg("model", &e.to_string()))?;
        (model.to_owned(), wid, None)
    };
    let license_id = doc
        .get("license_id")
        .and_then(Tree::as_str)
        .map(str::to_owned)
        .or(bundle_license_id)
        .unwrap_or_else(|| "Nexar-Open-Research-1.0".to_owned());

    let auth_flag_tripped = |flag: &str| -> bool {
        let top = doc.get(flag).is_some_and(|v| v.as_bool() != Some(false));
        let nested = doc
            .get("authorization")
            .and_then(|a| a.get(flag))
            .is_some_and(|v| v.as_bool() != Some(false));
        top || nested
    };
    let mut opts = ExportDoorOptions {
        execution_authorized: auth_flag_tripped("execution_authorized"),
        hardware_safety_signoff: auth_flag_tripped("hardware_safety_signoff"),
        sim_to_real_certified: auth_flag_tripped("sim_to_real_certified"),
        ..ExportDoorOptions::default()
    };
    if let Some(pilot_node) = doc.get("pilot")
        && let (Some(pid), Some(pb3), Some(pver)) = (
            pilot_node.get("id").and_then(Tree::as_str),
            pilot_node.get("protocol_blake3").and_then(Tree::as_str),
            pilot_node.get("verdict").and_then(Tree::as_str),
        )
    {
        opts.pilot = Some(ExportPilotSummary {
            id: pid.to_owned(),
            protocol_blake3: pb3.to_owned(),
            verdict: pver.to_owned(),
        });
    }
    if let Some(ctrl_node) = doc.get("controls") {
        let ctrl_entries = ctrl_node
            .as_object()
            .ok_or_else(|| bad_arg("audit", "`controls` must be a JSON object"))?;
        for (k, v) in ctrl_entries {
            if let Some(s) = v.as_str() {
                opts.controls.insert(k.clone(), s.to_owned());
            } else if dataset_scope.is_private() && !redact_private {
                return Err(wm_fault(WorldModelError::PrivacyFrameLeak {
                    pointer: format!("/export/controls/{k}"),
                    category: "private-non-string-metadata".to_owned(),
                }));
            } else {
                return Err(bad_arg(
                    "audit",
                    &format!("controls.{k} must be a JSON string"),
                ));
            }
        }
    }
    if let Some(notes_node) = doc.get("lineage_notes") {
        let notes_arr = notes_node
            .as_array()
            .ok_or_else(|| bad_arg("audit", "`lineage_notes` must be a JSON array"))?;
        for (idx, item) in notes_arr.iter().enumerate() {
            if let Some(s) = item.as_str() {
                opts.lineage_notes.push(s.to_owned());
            } else if dataset_scope.is_private() && !redact_private {
                return Err(wm_fault(WorldModelError::PrivacyFrameLeak {
                    pointer: format!("/export/lineage_notes/{idx}"),
                    category: "private-non-string-metadata".to_owned(),
                }));
            } else {
                return Err(bad_arg(
                    "audit",
                    &format!("lineage_notes[{idx}] must be a JSON string"),
                ));
            }
        }
    }
    let mut linked_patch_ids = Vec::new();
    if let Some(p_arr) = doc
        .get("linked_patch_ids")
        .or_else(|| doc.get("linked_wsp_patches"))
        .and_then(Tree::as_array)
    {
        for item in p_arr {
            let pid = item
                .as_str()
                .ok_or_else(|| bad_arg("audit", "linked_patch_ids entries must be strings"))?;
            linked_patch_ids.push(pid.to_owned());
        }
    }
    let yaw_t1_report = if let Some(t1_node) = doc
        .get("yaw_t1_report")
        .or_else(|| doc.get("tail_hypothesis_t1_yaw_residual"))
        .filter(|n| !matches!(n, Tree::Null))
    {
        let layer_name = t1_node
            .get("layer")
            .or_else(|| t1_node.get("layer_name"))
            .and_then(Tree::as_str)
            .ok_or_else(|| bad_arg("audit", "yaw_t1_report missing `layer`"))?
            .to_owned();
        let yaw_delta_deg = t1_node
            .get("yaw_delta_deg")
            .and_then(Tree::as_f64)
            .filter(|v| v.is_finite())
            .ok_or_else(|| bad_arg("audit", "yaw_t1_report missing finite `yaw_delta_deg`"))?;
        let normalized_residual = t1_node
            .get("normalized_residual")
            .and_then(Tree::as_f64)
            .filter(|v| v.is_finite())
            .ok_or_else(|| {
                bad_arg(
                    "audit",
                    "yaw_t1_report missing finite `normalized_residual`",
                )
            })?;
        let verdict = match t1_node.get("verdict").and_then(Tree::as_str) {
            Some("Promote" | "promote") => TailHypothesisVerdict::Promote,
            Some("Indeterminate" | "indeterminate") => TailHypothesisVerdict::Indeterminate,
            Some("Retire" | "retire") => TailHypothesisVerdict::Retire,
            _ => {
                return Err(bad_arg(
                    "audit",
                    "yaw_t1_report `verdict` must be Promote|Indeterminate|Retire",
                ));
            }
        };
        Some(YawEquivarianceReport {
            layer_name,
            yaw_delta_deg,
            normalized_residual,
            verdict,
        })
    } else {
        None
    };

    let input = PartnerAuditBundleInput {
        model_id,
        model_weight_id,
        license_id,
        dataset_scope: dataset_scope.clone(),
        physics_scores,
        probe_reports,
        yaw_t1_report,
        linked_patch_ids,
        metadata,
        contains_raw_frames,
        contains_derived_tensors,
        redact_private,
    };
    let bundle = build_partner_audit_bundle_with_options(&input, &opts).map_err(wm_fault)?;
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

fn parse_f64_1d(doc: &Tree, field: &str) -> Result<Vec<f64>, HandlerFault> {
    let arr = doc
        .get(field)
        .and_then(Tree::as_array)
        .ok_or_else(|| bad_arg(field, "missing JSON number array"))?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        out.push(
            item.as_f64()
                .filter(|v| v.is_finite())
                .ok_or_else(|| bad_arg(field, "expected finite number"))?,
        );
    }
    Ok(out)
}

fn parse_f64_2d(doc: &Tree, field: &str) -> Result<Vec<Vec<f64>>, HandlerFault> {
    let arr = doc
        .get(field)
        .and_then(Tree::as_array)
        .ok_or_else(|| bad_arg(field, "missing 2D JSON number array"))?;
    let mut rows = Vec::with_capacity(arr.len());
    for row in arr {
        let r_arr = row
            .as_array()
            .ok_or_else(|| bad_arg(field, "expected array row"))?;
        let mut vals = Vec::with_capacity(r_arr.len());
        for item in r_arr {
            vals.push(
                item.as_f64()
                    .filter(|v| v.is_finite())
                    .ok_or_else(|| bad_arg(field, "expected finite number"))?,
            );
        }
        rows.push(vals);
    }
    Ok(rows)
}

fn dream_vs_referee(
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
        .ok_or_else(|| bad_arg("clips", "missing clips JSON path"))?;
    let horizons_raw = req
        .args
        .get("horizons")
        .and_then(Tree::as_str)
        .unwrap_or("0.5,2.0,6.4");
    let mut horizons = Vec::new();
    for tok in horizons_raw
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let h = tok
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && *v > 0.0)
            .ok_or_else(|| bad_arg("horizons", "invalid positive horizon"))?;
        horizons.push(h);
    }
    if horizons.is_empty() {
        return Err(bad_arg(
            "horizons",
            "at least one positive evaluation horizon is required",
        ));
    }
    let tol_m = match req.args.get("tol_m").and_then(Tree::as_str) {
        Some(s) => s
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && *v > 0.0)
            .ok_or_else(|| bad_arg("tol_m", "invalid positive tolerance"))?,
        None => 1.0,
    };

    let doc = load_json_tree(clips_path, "clips")?;
    let mu = opt_finite_f64(&doc, "mu", 0.85)?;
    let ref_arr = doc
        .get("referee")
        .and_then(Tree::as_array)
        .ok_or_else(|| bad_arg("clips", "missing `referee` waypoint array"))?;
    let mut referee = Vec::with_capacity(ref_arr.len());
    for pt in ref_arr {
        let vals = pt
            .as_array()
            .ok_or_else(|| bad_arg("clips", "referee point must be [x, y, t]"))?;
        if vals.len() != 3 {
            return Err(bad_arg(
                "clips",
                "referee point must have 3 elements [x,y,t]",
            ));
        }
        referee.push(TrajectoryPoint {
            x_m: vals[0]
                .as_f64()
                .filter(|v| v.is_finite())
                .ok_or_else(|| bad_arg("clips", "non-finite x"))?,
            y_m: vals[1]
                .as_f64()
                .filter(|v| v.is_finite())
                .ok_or_else(|| bad_arg("clips", "non-finite y"))?,
            t_s: vals[2]
                .as_f64()
                .filter(|v| v.is_finite())
                .ok_or_else(|| bad_arg("clips", "non-finite t"))?,
        });
    }
    let cand_arr = doc
        .get("candidates")
        .and_then(Tree::as_array)
        .ok_or_else(|| bad_arg("clips", "missing `candidates` array"))?;
    let mut candidates = Vec::with_capacity(cand_arr.len());
    for (idx, c) in cand_arr.iter().enumerate() {
        let prob = opt_finite_f64(c, "probability", 1.0)?;
        let wpts_arr = c
            .get("waypoints")
            .and_then(Tree::as_array)
            .ok_or_else(|| bad_arg("clips", "candidate missing `waypoints`"))?;
        let mut waypoints = Vec::with_capacity(wpts_arr.len());
        for w in wpts_arr {
            let vals = w
                .as_array()
                .ok_or_else(|| bad_arg("clips", "waypoint must be [x,y,t]"))?;
            if vals.len() != 3 {
                return Err(bad_arg("clips", "waypoint must have 3 elements"));
            }
            waypoints.push([
                vals[0]
                    .as_f64()
                    .filter(|v| v.is_finite())
                    .ok_or_else(|| bad_arg("clips", "non-finite x"))?,
                vals[1]
                    .as_f64()
                    .filter(|v| v.is_finite())
                    .ok_or_else(|| bad_arg("clips", "non-finite y"))?,
                vals[2]
                    .as_f64()
                    .filter(|v| v.is_finite())
                    .ok_or_else(|| bad_arg("clips", "non-finite t"))?,
            ]);
        }
        candidates.push(CandidateTrajectory {
            mode_index: idx,
            probability: prob,
            waypoints,
        });
    }

    let kin = VehicleKinematics::passenger_car();
    let rep = evaluate_dream_vs_referee(model, &candidates, &referee, &kin, mu, &horizons, tol_m)
        .map_err(wm_fault)?;
    let mut horizon_items = Vec::with_capacity(rep.per_horizon.len());
    for hm in rep.per_horizon {
        let mut m = vec![
            ("horizon_s".into(), num_f64(hm.horizon_s)?),
            ("status".into(), Tree::Str(hm.status)),
        ];
        if let Some(v) = hm.ade_m {
            m.push(("ade_m".into(), num_f64(v)?));
        }
        if let Some(v) = hm.best_of_k_fde_m {
            m.push(("best_of_k_fde_m".into(), num_f64(v)?));
        }
        if let Some(v) = hm.expected_fde_m {
            m.push(("expected_fde_m".into(), num_f64(v)?));
        }
        if let Some(v) = hm.friction_circle_excess_mps2 {
            m.push(("friction_circle_excess_mps2".into(), num_f64(v)?));
        }
        if let Some(v) = hm.feasibility_gap {
            m.push(("feasibility_gap".into(), num_f64(v)?));
        }
        horizon_items.push(Tree::Obj(m));
    }

    let body = object([
        ("model", Tree::Str(rep.model_id)),
        ("trust_horizon_s", num_f64(rep.trust_horizon_s)?),
        ("tolerance_m", num_f64(rep.tolerance_m)?),
        ("per_horizon", Tree::Arr(horizon_items)),
        ("execution_authorized", Tree::Bool(false)),
        ("hardware_safety_signoff", Tree::Bool(false)),
        ("sim_to_real_certified", Tree::Bool(false)),
    ]);
    completed_envelope("wm.dream-vs-referee", &body, DetClass::D0Exact)
}

fn decode_check(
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
    let clip_path = req
        .args
        .get("clip")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("clip", "missing clip path"))?;
    let pert_path = req
        .args
        .get("perturbations")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("perturbations", "missing perturbations path"))?;

    let clip_doc = load_json_tree(clip_path, "clip")?;
    let pert_doc = load_json_tree(pert_path, "perturbations")?;
    let manifest_has_decoder = if Path::new(model).is_dir() {
        let man_path = Path::new(model).join("model_manifest.toml");
        if fs::symlink_metadata(&man_path).is_ok() {
            let man_bytes = read_bounded_regular(&man_path, MAX_MANIFEST_BYTES, "model")?;
            let man = parse_world_model_manifest_toml(&man_bytes).map_err(wm_fault)?;
            if !man.release_facts.sources.is_empty() {
                man.release_facts
                    .require_for_verb("wm.decode-check", false)
                    .map_err(wm_fault)?;
            }
            Some(man.has_decoder)
        } else {
            None
        }
    } else {
        None
    };
    let doc_has_decoder = pert_doc
        .get("has_video_decoder")
        .or_else(|| clip_doc.get("has_video_decoder"))
        .and_then(Tree::as_bool);
    let has_decoder = match (manifest_has_decoder, doc_has_decoder) {
        (Some(false), Some(true)) => {
            return Err(wm_fault(WorldModelError::ManifestCorrupt {
                detail: "input claims has_video_decoder=true, contradicting manifest decoder.has_video_decoder=false".to_owned(),
            }));
        }
        (Some(m), _) => Some(m),
        (None, d) => d,
    };
    let base_decoded = parse_f64_1d(&clip_doc, "base_decoded")?;
    let cosmetic_decoded = parse_f64_1d(&pert_doc, "cosmetic_decoded")?;
    let causal_decoded = parse_f64_1d(&pert_doc, "causal_decoded")?;
    let max_cosmetic_l2 = opt_finite_f64(&pert_doc, "max_cosmetic_l2", 0.05)?;
    let min_causal_l2 = opt_finite_f64(&pert_doc, "min_causal_l2", 0.15)?;

    let rep = run_decode_check(
        model,
        has_decoder,
        &base_decoded,
        &cosmetic_decoded,
        &causal_decoded,
        max_cosmetic_l2,
        min_causal_l2,
    )
    .map_err(wm_fault)?;
    let body = object([
        ("model", Tree::Str(rep.model_id)),
        ("cosmetic_invariant", Tree::Bool(rep.cosmetic_invariant)),
        ("cosmetic_delta_l2", num_f64(rep.cosmetic_delta_l2)?),
        ("causal_delta_l2", num_f64(rep.causal_delta_l2)?),
        ("separation_ratio", num_f64(rep.separation_ratio)?),
        ("execution_authorized", Tree::Bool(false)),
        ("hardware_safety_signoff", Tree::Bool(false)),
        ("sim_to_real_certified", Tree::Bool(false)),
    ]);
    completed_envelope("wm.decode-check", &body, DetClass::D0Exact)
}

fn head_refine(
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
    let head_path = req
        .args
        .get("head")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("head", "missing head checkpoint path"))?;
    let suite_path = req
        .args
        .get("suite")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("suite", "missing head-refine suite JSON path"))?;

    let head_bytes = read_bounded_regular(Path::new(head_path), MAX_ARRAY_BYTES, "head")?;
    let head_archive = SafeTensorsArchive::decode_and_verify(&head_bytes)
        .map_err(|e| bad_arg("head", &e.to_string()))?;
    let spec = load_json_tree(suite_path, "suite")?;
    let target_tensor = spec
        .get("target_tensor")
        .and_then(Tree::as_str)
        .unwrap_or("head.weight")
        .to_owned();
    let target_scope = match spec.get("target_scope") {
        None | Some(Tree::Null) => EditTargetScope::ActionHead,
        Some(node) => match node.as_str() {
            Some("backbone" | "Backbone") => EditTargetScope::Backbone,
            Some("action_head" | "ActionHead") => EditTargetScope::ActionHead,
            Some("residual_sub_head" | "ResidualSubHead") => EditTargetScope::ResidualSubHead,
            _ => {
                return Err(bad_arg(
                    "target_scope",
                    "expected `ActionHead`/`action_head`, `Backbone`/`backbone`, or `ResidualSubHead`/`residual_sub_head`",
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
    let delta_z = parse_f64_1d(&spec, "delta_z")?;
    let delta_action = parse_f64_1d(&spec, "delta_action")?;
    let nominal_anchors = match spec.get("nominal_anchors") {
        Some(_) => parse_f64_2d(&spec, "nominal_anchors")?,
        None => Vec::new(),
    };
    let tikhonov_lambda = opt_finite_f64(&spec, "tikhonov_lambda", 1e-4)?;
    let max_anchor_leakage = opt_finite_f64(&spec, "max_anchor_leakage", 0.05)?;
    let gain = opt_finite_f64(&spec, "gain", 1.0)?;

    let hreq = HeadRefineRequest {
        model_id: model.to_owned(),
        target_tensor,
        target_scope,
        kill_wsp_brick_active: kill_active,
        delta_z,
        delta_action,
        nominal_anchors,
        tikhonov_lambda,
        max_anchor_leakage,
        gain,
    };
    let rep = run_head_refine(&head_archive, &hreq).map_err(wm_fault)?;
    let mut members = vec![
        ("model".into(), Tree::Str(rep.model_id)),
        (
            "parent_weight_id".into(),
            Tree::Str(rep.parent_weight_id.as_str().to_owned()),
        ),
        (
            "refined_weight_id".into(),
            Tree::Str(rep.refined_weight_id.as_str().to_owned()),
        ),
        (
            "patch_id".into(),
            Tree::Str(rep.patch_id.as_str().to_owned()),
        ),
        (
            "max_anchor_leakage".into(),
            num_f64(rep.max_anchor_leakage)?,
        ),
        (
            "ulp_retained_ratio".into(),
            num_f64(rep.ulp_retained_ratio)?,
        ),
        ("execution_authorized".into(), Tree::Bool(false)),
        ("hardware_safety_signoff".into(), Tree::Bool(false)),
        ("sim_to_real_certified".into(), Tree::Bool(false)),
    ];
    if let Some(out_path) = spec.get("out").and_then(Tree::as_str) {
        let encoded = rep
            .refined_archive
            .encode_canonical()
            .map_err(|e| bad_arg("suite", &e.to_string()))?;
        fs::write(out_path, encoded)
            .map_err(|e| bad_arg("suite", &format!("failed to write `{out_path}`: {e}")))?;
        members.push(("out_path".into(), Tree::Str(out_path.to_owned())));
    }
    completed_envelope("wm.head-refine", &Tree::Obj(members), DetClass::D0Exact)
}

fn rollout(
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
    let head_path = req
        .args
        .get("head")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("head", "missing head checkpoint path"))?;
    let ticks = match req.args.get("ticks") {
        None => 100u64,
        Some(node) => node
            .as_int53()
            .and_then(|v| u64::try_from(v).ok())
            .filter(|&v| v > 0)
            .ok_or_else(|| bad_arg("ticks", "expected positive integer"))?,
    };
    let seed = match req.args.get("seed") {
        None => 0u64,
        Some(node) => {
            if let Some(s) = node.as_str() {
                parse_u64_str(s, "seed")?
            } else {
                node.as_int53()
                    .and_then(|v| u64::try_from(v).ok())
                    .ok_or_else(|| bad_arg("seed", "expected unsigned 64-bit integer"))?
            }
        }
    };

    let head_bytes = read_bounded_regular(Path::new(head_path), MAX_ARRAY_BYTES, "head")?;
    let archive = SafeTensorsArchive::decode_and_verify(&head_bytes)
        .map_err(|e| bad_arg("head", &e.to_string()))?;
    let head_weight_id = archive.compute_weight_id().as_str().to_owned();

    let (w_name, w_tensor) = archive
        .tensors
        .iter()
        .find(|(_, t)| t.shape.len() == 2 && t.shape[0] >= 3)
        .ok_or_else(|| {
            bad_arg(
                "head",
                "head archive needs a 2D tensor with >= 3 output rows",
            )
        })?;
    let rows = w_tensor.shape[0];
    let cols = w_tensor.shape[1];
    let vals = w_tensor
        .to_f64_vec()
        .map_err(|e| bad_arg("head", &e.to_string()))?;
    let weight = Matrix::from_vec(rows, cols, vals).map_err(|e| bad_arg("head", &e.to_string()))?;
    let head = DenseLayer {
        name: w_name.clone(),
        weight,
        bias: vec![0.0; rows],
        activation: Activation::Linear,
    };

    let (model_id, spec) = if Path::new(model).is_dir() {
        let loaded = load_and_verify_bundle(model, DEFAULT_ADMITTED_LICENSES).map_err(wm_fault)?;
        (
            loaded.manifest.model_id,
            FrameWindowSpec {
                num_frames: loaded.manifest.num_frames,
                fps_num: loaded.manifest.fps_num,
                fps_den: loaded.manifest.fps_den,
                width: loaded.manifest.frame_width,
                height: loaded.manifest.frame_height,
                pad_policy: PadPolicy::RepeatFirst,
            },
        )
    } else {
        (
            model.to_owned(),
            FrameWindowSpec {
                num_frames: 4,
                fps_num: 10,
                fps_den: 1,
                width: 64,
                height: 64,
                pad_policy: PadPolicy::RepeatFirst,
            },
        )
    };
    let mut ctrl = WorldModelController::new(
        model_id,
        head_weight_id,
        spec,
        1,
        head,
        ShieldLimits::default(),
    )
    .map_err(wm_fault)?;
    let rep = ctrl.run_rollout(ticks, seed, 0.1).map_err(wm_fault)?;

    let body = object([
        ("model", Tree::Str(rep.model_id)),
        ("controller_id", Tree::Str(rep.controller_id)),
        ("head_weight_id", Tree::Str(rep.head_weight_id)),
        (
            "ticks_completed",
            Tree::Num(rep.ticks_completed.to_string()),
        ),
        (
            "shield_interventions",
            Tree::Num(rep.shield_interventions.to_string()),
        ),
        (
            "command_stream_digest",
            Tree::Str(rep.command_stream_digest),
        ),
        ("final_speed_mps", num_f64(rep.final_speed_mps)?),
        ("execution_authorized", Tree::Bool(false)),
        ("hardware_safety_signoff", Tree::Bool(false)),
        ("sim_to_real_certified", Tree::Bool(false)),
    ]);
    completed_envelope("wm.rollout", &body, DetClass::D2PerBackend)
}
