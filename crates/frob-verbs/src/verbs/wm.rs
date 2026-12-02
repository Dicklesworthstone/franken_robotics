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
    FrameWindowInput, FrameWindowSpec, LatentProbeReport, LoadedWorldModel,
    MAX_PREPARED_TENSOR_BYTES, NpyArray, PadPolicy, PartnerAuditBundleInput,
    PhysicsLawfulnessScore, PreparedTensorWindow, ProbeSample, RenderAssetRecord, RenderFrameLabel,
    RenderSetRecord, RendererIdentity, STANDARD_GRAVITY_MPS2, SubprocessWorkerConfig,
    SubprocessWorldModel, SyntheticMockWorldModel, TrajectoryPoint, VehicleKinematics,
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

/// Bind the local loader's inputs to the admitted identity before executing
/// checkpoint code. The license record itself is the only unpinned file: hashing
/// it into its own file table would be circular.
fn verify_checkpoint_runtime(model: &LoadedWorldModel) -> Result<(), HandlerFault> {
    let invalid = |detail: &str| {
        wm_fault(WorldModelError::LicenseUnverified {
            detail: detail.to_owned(),
        })
    };
    if !model.license.file_digests.contains_key("config.json") {
        return Err(invalid(
            "checkpoint config.json must be checksum-pinned in model_license.toml",
        ));
    }
    let mut pending = vec![model.bundle_dir.clone()];
    while let Some(path) = pending.pop() {
        let meta = fs::symlink_metadata(&path)
            .map_err(|_| invalid("cannot inspect checkpoint runtime file"))?;
        if meta.file_type().is_symlink() {
            return Err(invalid(
                "checkpoint runtime files and directories must not be symbolic links",
            ));
        }
        if meta.is_dir() {
            for entry in fs::read_dir(&path)
                .map_err(|_| invalid("cannot inspect checkpoint runtime directory"))?
            {
                pending.push(
                    entry
                        .map_err(|_| invalid("cannot inspect checkpoint runtime entry"))?
                        .path(),
                );
            }
        } else if meta.is_file() {
            let relative = path
                .strip_prefix(&model.bundle_dir)
                .ok()
                .and_then(Path::to_str)
                .ok_or_else(|| invalid("checkpoint runtime names must be relative UTF-8 paths"))?;
            if relative != "model_license.toml"
                && !model.license.file_digests.contains_key(relative)
            {
                return Err(invalid(
                    "every checkpoint runtime file, including model_manifest.toml, must be checksum-pinned in model_license.toml",
                ));
            }
        } else {
            return Err(invalid(
                "checkpoint runtime entries must be regular files or directories",
            ));
        }
    }
    let config_bytes = fs::read(model.bundle_dir.join("config.json"))
        .map_err(|_| invalid("cannot read admitted checkpoint config.json"))?;
    let config = Tree::parse(&config_bytes)
        .map_err(|_| invalid("checkpoint config.json must be valid JSON"))?;
    if let Some(auto_map) = config.get("auto_map") {
        let entries = auto_map
            .as_object()
            .ok_or_else(|| invalid("checkpoint auto_map must be an object"))?;
        for (_, target) in entries {
            let targets = target
                .as_array()
                .unwrap_or_else(|| std::slice::from_ref(target));
            if targets
                .iter()
                .filter_map(Tree::as_str)
                .any(|target| target.contains("--"))
            {
                return Err(invalid(
                    "checkpoint auto_map must reference local pinned code, never another repository",
                ));
            }
        }
    }
    Ok(())
}

/// A missing directory denotes explicitly selected synthetic inference, never a
/// fallback for an unavailable checkpoint.
#[derive(Debug)]
struct InferenceModel {
    model_id: String,
    spec: FrameWindowSpec,
    model_weight_id: WeightId,
    latent_dim: usize,
    tap_layers: Vec<String>,
    worker_model_dir: Option<PathBuf>,
}

fn resolve_inference_model(
    model_arg: &str,
    backend_name: &str,
    pad_policy: PadPolicy,
) -> Result<InferenceModel, HandlerFault> {
    if Path::new(model_arg).is_dir() {
        if backend_name != "track-a" {
            return Err(bad_arg(
                "backend",
                "checkpoint directories require track-a; synthetic inference does not use checkpoint weights",
            ));
        }
        let loaded =
            load_and_verify_bundle(model_arg, DEFAULT_ADMITTED_LICENSES).map_err(wm_fault)?;
        if loaded.manifest.backend_hint != "track-a" {
            return Err(wm_fault(WorldModelError::ManifestCorrupt {
                detail: "manifest backend_hint must be track-a for checkpoint inference".to_owned(),
            }));
        }
        verify_checkpoint_runtime(&loaded)?;
        let worker_model_dir = fs::canonicalize(&loaded.bundle_dir).map_err(|_| {
            wm_fault(WorldModelError::ManifestCorrupt {
                detail: "cannot resolve admitted model directory".to_owned(),
            })
        })?;
        return Ok(InferenceModel {
            model_id: loaded.manifest.model_id,
            spec: FrameWindowSpec {
                num_frames: loaded.manifest.num_frames,
                fps_num: loaded.manifest.fps_num,
                fps_den: loaded.manifest.fps_den,
                width: loaded.manifest.frame_width,
                height: loaded.manifest.frame_height,
                pad_policy,
            },
            model_weight_id: loaded.model_weight_id,
            latent_dim: loaded.manifest.latent_dim,
            tap_layers: loaded.manifest.tap_layers,
            worker_model_dir: Some(worker_model_dir),
        });
    }
    // Preserve symbolic aliases on the explicitly selected synthetic backend.
    // Track A requires a directory except for its explicitly named test fixture.
    let synthetic_fixture = model_arg == "synthetic"
        || model_arg
            .strip_prefix("synthetic:")
            .is_some_and(|name| !name.is_empty());
    if backend_name != "synthetic" && !synthetic_fixture {
        return Err(bad_arg(
            "model",
            "track-a requires an admitted local checkpoint directory, or synthetic:<name> for a synthetic fixture",
        ));
    }
    let spec = FrameWindowSpec {
        num_frames: 16,
        fps_num: 5,
        fps_den: 1,
        width: 8,
        height: 8,
        pad_policy,
    };
    let latent_dim = 16;
    let model_weight_id = if backend_name == "synthetic" {
        SyntheticMockWorldModel::new(spec.clone(), latent_dim)
            .model_weight_id()
            .clone()
    } else {
        WeightId::from_hex_str(&hash_blob(b"frob.wm.track-a.synthetic/1").to_hex())
            .map_err(|e| bad_arg("model", &e.to_string()))?
    };
    Ok(InferenceModel {
        model_id: model_arg.to_owned(),
        spec,
        model_weight_id,
        latent_dim,
        tap_layers: vec!["blocks.11".to_owned()],
        worker_model_dir: None,
    })
}

fn inference_worker_args(worker_script: &Path, model: &InferenceModel) -> Vec<String> {
    let mut args = vec![
        worker_script.to_string_lossy().into_owned(),
        "--mode".to_owned(),
    ];
    if let Some(model_dir) = &model.worker_model_dir {
        args.extend([
            "nexar-hf".to_owned(),
            "--model-dir".to_owned(),
            model_dir.to_string_lossy().into_owned(),
        ]);
    } else {
        args.extend([
            "synthetic".to_owned(),
            "--latent-dim".to_owned(),
            model.latent_dim.to_string(),
        ]);
    }
    args
}

enum InferenceInput {
    Frames(FrameWindowInput),
    Prepared(PreparedTensorWindow),
}

fn clip_fps(clip: &Tree, field: &str, default: u32) -> Result<u32, HandlerFault> {
    match clip.get(field) {
        None => Ok(default),
        Some(value) => value
            .as_int53()
            .and_then(|value| u32::try_from(value).ok())
            .filter(|&value| value > 0)
            .ok_or_else(|| bad_arg("clip", &format!("{field} must be a positive u32 integer"))),
    }
}

fn read_prepared_tensor(clip_path: &str, name: &str) -> Result<NpyArray, HandlerFault> {
    let invalid = || {
        bad_arg(
            "clip",
            "frames_npy must name a readable regular NPY file no larger than 256 MiB",
        )
    };
    let parent = Path::new(clip_path)
        .parent()
        .unwrap_or_else(|| Path::new("."));
    let path = parent.join(name);
    let metadata = fs::symlink_metadata(&path).map_err(|_| invalid())?;
    if !metadata.file_type().is_file() || metadata.len() > MAX_PREPARED_TENSOR_BYTES as u64 {
        return Err(invalid());
    }
    let file = fs::File::open(&path).map_err(|_| invalid())?;
    let opened = file.metadata().map_err(|_| invalid())?;
    if !opened.is_file() || opened.len() > MAX_PREPARED_TENSOR_BYTES as u64 {
        return Err(invalid());
    }
    let mut bytes = Vec::new();
    file.take(MAX_PREPARED_TENSOR_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| invalid())?;
    if bytes.len() > MAX_PREPARED_TENSOR_BYTES || bytes.len() as u64 != opened.len() {
        return Err(invalid());
    }
    // Decode the captured bytes. The backend stages their admitted tensor, never
    // reopens the caller's file after validation.
    NpyArray::decode_npy(&bytes).map_err(wm_fault)
}

fn inference_input(
    clip_path: &str,
    clip_doc: &Tree,
    model: &InferenceModel,
    backend_name: &str,
) -> Result<InferenceInput, HandlerFault> {
    let clip_id = clip_doc
        .get("clip_id")
        .and_then(Tree::as_str)
        .unwrap_or("clip_0")
        .to_owned();
    let scope_raw = match clip_doc.get("dataset_scope") {
        None => "synthetic",
        Some(value) => value
            .as_str()
            .ok_or_else(|| bad_arg("clip", "dataset_scope must be a string"))?,
    };
    let scope = DatasetScope::parse(scope_raw).map_err(wm_fault)?;
    let fps_num = clip_fps(clip_doc, "fps_num", model.spec.fps_num)?;
    let fps_den = clip_fps(clip_doc, "fps_den", model.spec.fps_den)?;

    if let Some(tensor_path) = clip_doc.get("frames_npy") {
        if ["frames", "frame_count", "frame_dim"]
            .iter()
            .any(|field| clip_doc.get(field).is_some())
        {
            return Err(bad_arg(
                "clip",
                "frames_npy is exclusive with frames, frame_count, and frame_dim",
            ));
        }
        if backend_name != "track-a" {
            return Err(bad_arg(
                "backend",
                "prepared NPY tensor inputs require track-a",
            ));
        }
        let name = tensor_path
            .as_str()
            .filter(|name| !name.is_empty())
            .ok_or_else(|| bad_arg("clip", "frames_npy must name a local NPY file"))?;
        let frame_axis = clip_doc
            .get("frame_axis")
            .and_then(Tree::as_int53)
            .and_then(|axis| usize::try_from(axis).ok())
            .ok_or_else(|| {
                bad_arg(
                    "clip",
                    "frames_npy requires an explicit non-negative integer frame_axis",
                )
            })?;
        return Ok(InferenceInput::Prepared(PreparedTensorWindow {
            clip_id,
            scope,
            tensor: read_prepared_tensor(clip_path, name)?,
            frame_axis,
            fps_num,
            fps_den,
        }));
    }
    if clip_doc.get("frame_axis").is_some() {
        return Err(bad_arg("clip", "frame_axis requires frames_npy"));
    }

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
        if model.worker_model_dir.is_some() || scope != DatasetScope::Synthetic {
            return Err(bad_arg(
                "clip",
                "explicit frames or frames_npy are required for checkpoint inference and non-synthetic datasets",
            ));
        }
        let dimension = |field: &str, default: usize| -> Result<usize, HandlerFault> {
            match clip_doc.get(field) {
                None => Ok(default),
                Some(value) => value
                    .as_int53()
                    .and_then(|value| usize::try_from(value).ok())
                    .filter(|&value| value > 0)
                    .ok_or_else(|| {
                        bad_arg("clip", &format!("{field} must be a positive usize integer"))
                    }),
            }
        };
        let frame_count = dimension("frame_count", model.spec.num_frames)?;
        let frame_dim = dimension("frame_dim", model.latent_dim.max(8))?;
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
    Ok(InferenceInput::Frames(FrameWindowInput {
        clip_id,
        scope,
        frames,
        fps_num,
        fps_den,
    }))
}

#[cfg(test)]
mod inference_admission_tests {
    use super::*;

    // These are admission fixtures, not learned-model or physical evidence.
    fn checkpoint(backend_hint: &str, config: &[u8], pin_config: bool) -> PathBuf {
        let dir = unique_cli_scratch_dir().join("checkpoint");
        fs::create_dir_all(&dir).unwrap();
        let manifest = format!(
            "schema = \"frob.worldmodel/1\"\n\
             model_id = \"local-admission-fixture\"\n\
             backend_hint = \"{backend_hint}\"\n\
             num_frames = 2\nfps_num = 7\nfps_den = 1\n\
             frame_width = 3\nframe_height = 2\nlatent_dim = 4\n\
             has_decoder = false\ntap_layers = [\"encoder.features\"]\n\
             [authorization]\nexecution_authorized = false\n\
             hardware_safety_signoff = false\nsim_to_real_certified = false\n"
        );
        let files = [
            ("config.json", config),
            ("model_manifest.toml", manifest.as_bytes()),
            (
                "weights.bin",
                b"synthetic admission fixture; never executed".as_slice(),
            ),
        ];
        let mut license = String::from(
            "model_id = \"local-admission-fixture\"\nlicense_id = \"MIT\"\n\
             commercial_ok = true\nredistribution_ok = true\n\
             source_ref = \"local-synthetic-test\"\n[files]\n",
        );
        for (name, bytes) in files {
            fs::write(dir.join(name), bytes).unwrap();
            if name != "config.json" || pin_config {
                let digest = frob_weights::domain_hash_hex("frob.wm.file/1", bytes);
                license.push_str(&format!("\"{name}\" = \"{digest}\"\n"));
            }
        }
        fs::write(dir.join("model_license.toml"), license).unwrap();
        dir
    }

    fn resolve(dir: &Path, backend: &str) -> Result<InferenceModel, HandlerFault> {
        resolve_inference_model(dir.to_str().unwrap(), backend, PadPolicy::RefuseShort)
    }

    fn refusal_code(fault: HandlerFault) -> String {
        match fault {
            HandlerFault::Refused { code, .. } => code,
            other => panic!("expected domain refusal, observed {other:?}"),
        }
    }

    #[test]
    fn admitted_checkpoint_selects_live_worker_and_manifest_contract() {
        let dir = checkpoint("track-a", b"{}", true);
        let model = resolve(&dir, "track-a").unwrap();
        let admitted = load_and_verify_bundle(&dir, DEFAULT_ADMITTED_LICENSES).unwrap();
        assert_eq!(model.model_weight_id, admitted.model_weight_id);
        assert_eq!(model.spec.num_frames, 2);
        assert_eq!((model.spec.fps_num, model.spec.fps_den), (7, 1));
        assert_eq!((model.spec.width, model.spec.height), (3, 2));
        assert_eq!(model.tap_layers, ["encoder.features"]);
        let args = inference_worker_args(Path::new("worker.py"), &model);
        assert_eq!(
            args,
            vec![
                "worker.py".to_owned(),
                "--mode".to_owned(),
                "nexar-hf".to_owned(),
                "--model-dir".to_owned(),
                fs::canonicalize(dir).unwrap().to_str().unwrap().to_owned()
            ]
        );
    }

    #[test]
    fn checkpoints_cannot_be_relabelled_as_synthetic_inference() {
        let dir = checkpoint("track-a", b"{}", true);
        assert_eq!(
            refusal_code(resolve(&dir, "synthetic").unwrap_err()),
            "FROB-REF-802"
        );
        let mismatched = checkpoint("track-b", b"{}", true);
        assert_eq!(
            refusal_code(resolve(&mismatched, "track-a").unwrap_err()),
            "FROB-REF-512"
        );
    }

    #[test]
    fn live_checkpoint_refuses_unpinned_configuration_or_runtime_code() {
        let unpinned_config = checkpoint("track-a", b"{}", false);
        assert_eq!(
            refusal_code(resolve(&unpinned_config, "track-a").unwrap_err()),
            "FROB-REF-511"
        );
        let unpinned_code = checkpoint("track-a", b"{}", true);
        fs::write(unpinned_code.join("modeling.py"), b"# unpinned code\n").unwrap();
        assert_eq!(
            refusal_code(resolve(&unpinned_code, "track-a").unwrap_err()),
            "FROB-REF-511"
        );
    }

    #[test]
    fn live_checkpoint_refuses_external_auto_map_code() {
        let dir = checkpoint(
            "track-a",
            br#"{"auto_map":{"AutoModel":"external/repository--modeling.Model"}}"#,
            true,
        );
        assert_eq!(
            refusal_code(resolve(&dir, "track-a").unwrap_err()),
            "FROB-REF-511"
        );
    }

    #[cfg(unix)]
    #[test]
    fn live_checkpoint_refuses_symlinked_runtime_inputs() {
        let dir = checkpoint("track-a", b"{}", true);
        std::os::unix::fs::symlink("weights.bin", dir.join("extra.safetensors")).unwrap();
        assert_eq!(
            refusal_code(resolve(&dir, "track-a").unwrap_err()),
            "FROB-REF-511"
        );
    }

    #[test]
    fn symbolic_model_cannot_silently_select_a_synthetic_track_a_worker() {
        assert_eq!(
            refusal_code(
                resolve_inference_model("nexar-1b", "track-a", PadPolicy::RefuseShort).unwrap_err()
            ),
            "FROB-REF-802"
        );
        let fixture =
            resolve_inference_model("synthetic:protocol", "track-a", PadPolicy::RefuseShort)
                .unwrap();
        assert_eq!(
            inference_worker_args(Path::new("worker.py"), &fixture),
            ["worker.py", "--mode", "synthetic", "--latent-dim", "16"]
        );
        let alias =
            resolve_inference_model("nexar-1b", "synthetic", PadPolicy::RefuseShort).unwrap();
        let actual = SyntheticMockWorldModel::new(alias.spec, alias.latent_dim);
        assert_eq!(&alias.model_weight_id, actual.model_weight_id());
    }

    fn infer_request(args: Vec<(&str, Tree)>) -> crate::dispatch::WireEnvelope {
        use crate::dispatch::{Dispatch, Frame, InProcess, InputSchema, Pipeline, Request};
        use crate::envelope::embedded_registry;
        use crate::registry::{VERBS, lookup, lookup_schema};

        let registry = embedded_registry().unwrap();
        let entry = lookup("wm.infer").unwrap();
        let raw = lookup_schema(entry.input_schema.as_str()).unwrap();
        let merged = entry.input_schema_with_common_fields_json(raw).unwrap();
        let mut schemas = BTreeMap::new();
        schemas.insert(
            "wm.infer".to_owned(),
            InputSchema::compile_for(entry, &merged, registry).unwrap(),
        );
        let runner = InProcess::new(
            Pipeline::new(VERBS.to_vec(), schemas, registry.clone()),
            crate::handlers::handler_table(),
        );
        let mut args: Vec<_> = args
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value))
            .collect();
        args.push((
            "idempotency_key".to_owned(),
            Tree::Str("wm-infer-regression".to_owned()),
        ));
        let request = Request::new("wm.infer", Tree::Obj(args));
        let cx = DispatchCx::new();
        let mut stream = runner.submit(&cx, &request).unwrap();
        loop {
            match stream.next_frame(&cx).unwrap().expect("terminal envelope") {
                Frame::Envelope(answer) => return answer,
                Frame::Progress(_) => {}
            }
        }
    }

    fn clip_file(bytes: &[u8]) -> PathBuf {
        let dir = unique_cli_scratch_dir();
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("clip.json");
        fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn synthetic_dispatch_reports_actual_mock_identity_and_provenance() {
        let clip = clip_file(br#"{"dataset_scope":"synthetic","frame_count":16,"frame_dim":4}"#);
        let answer = infer_request(vec![
            ("model", Tree::Str("nexar-1b".to_owned())),
            ("backend", Tree::Str("synthetic".to_owned())),
            ("clip", Tree::Str(clip.to_str().unwrap().to_owned())),
        ]);
        assert_eq!(answer.exit().code(), 0, "{}", answer.as_str());
        let result = answer.tree().get("result").unwrap();
        let model =
            resolve_inference_model("nexar-1b", "synthetic", PadPolicy::RefuseShort).unwrap();
        assert_eq!(
            result.get("model_weight_id").and_then(Tree::as_str),
            Some(model.model_weight_id.as_str())
        );
        assert_eq!(
            result.get("synthetic_label").and_then(Tree::as_bool),
            Some(true)
        );
        assert_eq!(
            result.get("padded_window").and_then(Tree::as_bool),
            Some(false)
        );
        assert_eq!(
            result.get("determinism_class").and_then(Tree::as_str),
            Some("D0")
        );
    }

    #[test]
    fn checkpoint_dispatch_requires_real_frames_and_declared_taps() {
        let dir = checkpoint("track-a", b"{}", true);
        let clip = clip_file(br#"{"dataset_scope":"public","frame_count":2,"frame_dim":4}"#);
        let args = vec![
            ("model", Tree::Str(dir.to_str().unwrap().to_owned())),
            ("backend", Tree::Str("track-a".to_owned())),
            ("clip", Tree::Str(clip.to_str().unwrap().to_owned())),
        ];
        let answer = infer_request(args.clone());
        assert_eq!(
            answer.refusal_code(),
            Some("FROB-REF-802"),
            "{}",
            answer.as_str()
        );
        assert!(answer.as_str().contains("explicit frames"));
        let mut wrong_tap = args;
        wrong_tap.push(("tap_layers", Tree::Str("guessed.layer".to_owned())));
        let answer = infer_request(wrong_tap);
        assert_eq!(answer.refusal_code(), Some("FROB-REF-802"));
        assert!(answer.as_str().contains("not declared"));
    }

    #[test]
    fn non_synthetic_datasets_do_not_receive_generated_frame_fixtures() {
        let clip =
            clip_file(br#"{"dataset_scope":"private:dashcam","frame_count":16,"frame_dim":4}"#);
        let answer = infer_request(vec![
            ("model", Tree::Str("fixture".to_owned())),
            ("backend", Tree::Str("synthetic".to_owned())),
            ("clip", Tree::Str(clip.to_str().unwrap().to_owned())),
        ]);
        assert_eq!(answer.refusal_code(), Some("FROB-REF-802"));
        assert!(answer.as_str().contains("explicit frames"));
    }

    #[test]
    fn track_a_synthetic_dispatch_preserves_provenance_on_cache_hits() {
        let clip = clip_file(br#"{"dataset_scope":"synthetic","frame_count":16,"frame_dim":4}"#);
        let cache = unique_cli_scratch_dir().join("cache");
        let request = |seed: &str| {
            infer_request(vec![
                ("model", Tree::Str("synthetic:worker-protocol".to_owned())),
                ("backend", Tree::Str("track-a".to_owned())),
                ("clip", Tree::Str(clip.to_str().unwrap().to_owned())),
                ("cache_dir", Tree::Str(cache.to_str().unwrap().to_owned())),
                ("seed", Tree::Str(seed.to_owned())),
            ])
        };
        let first = request("7");
        let second = request("7");
        for answer in [&first, &second] {
            assert_eq!(answer.exit().code(), 0, "{}", answer.as_str());
            assert_eq!(
                answer
                    .tree()
                    .get("result")
                    .unwrap()
                    .get("synthetic_label")
                    .and_then(Tree::as_bool),
                Some(true)
            );
        }
        let first = first.tree().get("result").unwrap();
        let second = second.tree().get("result").unwrap();
        assert_eq!(first.get("cache_hit").and_then(Tree::as_bool), Some(false));
        assert_eq!(second.get("cache_hit").and_then(Tree::as_bool), Some(true));
        for field in [
            "predicted_speed_mps",
            "collision_risk_prob",
            "latent_cache_key",
            "model_weight_id",
            "tapped_layers",
        ] {
            assert_eq!(first.get(field), second.get(field), "cache changed {field}");
        }
        let different_seed = request("8");
        assert_eq!(
            different_seed.exit().code(),
            0,
            "{}",
            different_seed.as_str()
        );
        let different_seed = different_seed.tree().get("result").unwrap();
        assert_eq!(
            different_seed.get("cache_hit").and_then(Tree::as_bool),
            Some(false)
        );
        assert_ne!(
            first.get("latent_cache_key"),
            different_seed.get("latent_cache_key")
        );
    }
    fn video_tensor(shape: Vec<usize>, dtype: frob_worldmodel::NpyDtype) -> NpyArray {
        let count: usize = shape.iter().product();
        NpyArray::new(shape, dtype, (0..count).map(|n| n as f64 * 0.25).collect()).unwrap()
    }

    fn prepared_clip(tensor: &NpyArray, descriptor: &[u8]) -> PathBuf {
        let path = clip_file(descriptor);
        fs::write(
            path.parent().unwrap().join("video.npy"),
            tensor.encode_npy().unwrap(),
        )
        .unwrap();
        path
    }

    fn prepared_request(clip: &Path, cache: &Path, backend: &str) -> crate::dispatch::WireEnvelope {
        infer_request(vec![
            ("model", Tree::Str("synthetic:prepared-video".to_owned())),
            ("backend", Tree::Str(backend.to_owned())),
            ("clip", Tree::Str(clip.to_str().unwrap().to_owned())),
            ("cache_dir", Tree::Str(cache.to_str().unwrap().to_owned())),
            // Prepared windows must remain exact even with this legacy policy.
            ("pad_policy", Tree::Str("repeat-first".to_owned())),
        ])
    }

    const VIDEO_DESCRIPTOR: &[u8] = br#"{"clip_id":"video","dataset_scope":"synthetic","frames_npy":"video.npy","frame_axis":1,"fps_num":5,"fps_den":1}"#;

    #[test]
    fn prepared_rank_five_f32_dispatch_preserves_dtype_shape_and_cache_identity() {
        use frob_worldmodel::NpyDtype;

        let tensor = video_tensor(vec![1, 16, 3, 2, 2], NpyDtype::F32);
        let clip = prepared_clip(&tensor, VIDEO_DESCRIPTOR);
        let cache = unique_cli_scratch_dir().join("cache");
        let first = prepared_request(&clip, &cache, "track-a");
        let second = prepared_request(&clip, &cache, "track-a");
        for answer in [&first, &second] {
            assert_eq!(answer.exit().code(), 0, "{}", answer.as_str());
            let result = answer.tree().get("result").unwrap();
            assert_eq!(
                result.get("synthetic_label").and_then(Tree::as_bool),
                Some(true)
            );
            assert_eq!(
                result.get("padded_window").and_then(Tree::as_bool),
                Some(false)
            );
        }
        let first_result = first.tree().get("result").unwrap();
        let second_result = second.tree().get("result").unwrap();
        assert_eq!(
            first_result.get("cache_hit").and_then(Tree::as_bool),
            Some(false)
        );
        assert_eq!(
            second_result.get("cache_hit").and_then(Tree::as_bool),
            Some(true)
        );
        for field in [
            "predicted_speed_mps",
            "collision_risk_prob",
            "clip_digest",
            "latent_cache_key",
            "model_weight_id",
            "tapped_layers",
        ] {
            assert_eq!(first_result.get(field), second_result.get(field), "{field}");
        }

        // Check the admitted tensor and its identity independently. The shipped
        // worker supplies the cold and warm predictions above.
        let admitted = read_prepared_tensor(clip.to_str().unwrap(), "video.npy").unwrap();
        assert_eq!(admitted, tensor);
        let model = resolve_inference_model(
            "synthetic:prepared-video",
            "track-a",
            PadPolicy::RepeatFirst,
        )
        .unwrap();
        let (_, expected_digest) = PreparedTensorWindow {
            clip_id: "video".to_owned(),
            scope: DatasetScope::Synthetic,
            tensor: tensor.clone(),
            frame_axis: 1,
            fps_num: 5,
            fps_den: 1,
        }
        .prepare(&model.spec)
        .unwrap();
        assert_eq!(
            first_result.get("clip_digest").and_then(Tree::as_str),
            Some(expected_digest.as_str())
        );

        let mut reshaped = tensor.clone();
        reshaped.shape = vec![1, 16, 2, 3, 2];
        let mut widened = tensor.clone();
        widened.dtype = NpyDtype::F64;
        let private_descriptor = br#"{"clip_id":"video","dataset_scope":"private:dashcam","frames_npy":"video.npy","frame_axis":1,"fps_num":5,"fps_den":1}"#;
        for (changed, descriptor) in [
            (&reshaped, VIDEO_DESCRIPTOR),
            (&widened, VIDEO_DESCRIPTOR),
            (&tensor, private_descriptor.as_slice()),
        ] {
            let changed_clip = prepared_clip(changed, descriptor);
            let answer = prepared_request(&changed_clip, &cache, "track-a");
            assert_eq!(answer.exit().code(), 0, "{}", answer.as_str());
            let result = answer.tree().get("result").unwrap();
            assert_eq!(result.get("cache_hit").and_then(Tree::as_bool), Some(false));
            assert_ne!(
                first_result.get("latent_cache_key"),
                result.get("latent_cache_key")
            );
        }

        // File location is not tensor identity: an identical captured tensor
        // beside another descriptor reuses the original entry.
        let copied = prepared_clip(&tensor, VIDEO_DESCRIPTOR);
        let answer = prepared_request(&copied, &cache, "track-a");
        assert_eq!(answer.exit().code(), 0, "{}", answer.as_str());
        assert_eq!(
            answer
                .tree()
                .get("result")
                .unwrap()
                .get("cache_hit")
                .and_then(Tree::as_bool),
            Some(true)
        );
    }

    #[test]
    fn prepared_dispatch_requires_explicit_axis_and_exclusive_input_source() {
        let tensor = video_tensor(vec![1, 16, 3, 2, 2], frob_worldmodel::NpyDtype::F32);
        let cache = unique_cli_scratch_dir().join("cache");
        let cases: &[(&[u8], &str)] = &[
            (br#"{"frames_npy":"video.npy"}"#, "frame_axis"),
            (
                br#"{"frames_npy":"video.npy","frame_axis":"1"}"#,
                "frame_axis",
            ),
            (
                br#"{"frames_npy":"video.npy","frame_axis":true}"#,
                "frame_axis",
            ),
            (
                br#"{"frames_npy":"video.npy","frame_axis":-1}"#,
                "frame_axis",
            ),
            (
                br#"{"frames_npy":"video.npy","frame_axis":1.5}"#,
                "frame_axis",
            ),
            (
                br#"{"frames_npy":"video.npy","frame_axis":1,"frames":[[1]]}"#,
                "exclusive",
            ),
            (
                br#"{"frames_npy":"video.npy","frame_axis":1,"frame_count":16}"#,
                "exclusive",
            ),
            (
                br#"{"frames_npy":"video.npy","frame_axis":1,"frame_dim":12}"#,
                "exclusive",
            ),
            (
                br#"{"frame_axis":1,"frame_count":16,"frame_dim":12}"#,
                "requires frames_npy",
            ),
        ];
        for &(descriptor, expected) in cases {
            let clip = prepared_clip(&tensor, descriptor);
            let answer = prepared_request(&clip, &cache, "track-a");
            assert_eq!(
                answer.refusal_code(),
                Some("FROB-REF-802"),
                "{}",
                answer.as_str()
            );
            assert!(answer.as_str().contains(expected), "{}", answer.as_str());
        }
    }

    #[test]
    fn supplied_frame_rates_are_never_silently_replaced_by_manifest_defaults() {
        let tensor = video_tensor(vec![1, 16, 3, 2, 2], frob_worldmodel::NpyDtype::F32);
        let cache = unique_cli_scratch_dir().join("cache");
        for (field, value) in [
            ("fps_num", r#""5""#),
            ("fps_num", "true"),
            ("fps_num", "null"),
            ("fps_num", "-1"),
            ("fps_num", "0"),
            ("fps_num", "1.5"),
            ("fps_num", "4294967296"),
            ("fps_den", r#""1""#),
            ("fps_den", "0"),
        ] {
            let descriptor =
                format!(r#"{{"frames_npy":"video.npy","frame_axis":1,"{field}":{value}}}"#);
            let clip = prepared_clip(&tensor, descriptor.as_bytes());
            let answer = prepared_request(&clip, &cache, "track-a");
            assert_eq!(
                answer.refusal_code(),
                Some("FROB-REF-802"),
                "{}",
                answer.as_str()
            );
            assert!(answer.as_str().contains(field), "{}", answer.as_str());
        }
    }

    #[test]
    fn generated_fixtures_refuse_zero_or_malformed_dimensions_before_allocation() {
        let descriptors: &[&[u8]] = &[
            br#"{"dataset_scope":"synthetic","frame_count":9007199254740991,"frame_dim":0}"#,
            br#"{"dataset_scope":"synthetic","frame_count":0,"frame_dim":4}"#,
            br#"{"dataset_scope":"synthetic","frame_count":16,"frame_dim":"4"}"#,
            br#"{"dataset_scope":"synthetic","frame_count":"16","frame_dim":4}"#,
            br#"{"dataset_scope":"synthetic","frame_count":true,"frame_dim":4}"#,
            br#"{"dataset_scope":"synthetic","frame_count":16,"frame_dim":null}"#,
            br#"{"dataset_scope":"synthetic","frame_count":16,"frame_dim":-1}"#,
            br#"{"dataset_scope":"synthetic","frame_count":16,"frame_dim":1.5}"#,
            br#"{"dataset_scope":"synthetic","frame_count":9007199254740991,"frame_dim":1}"#,
        ];
        for &descriptor in descriptors {
            let clip = clip_file(descriptor);
            let answer = infer_request(vec![
                ("model", Tree::Str("synthetic:bounded-fixture".to_owned())),
                ("backend", Tree::Str("synthetic".to_owned())),
                ("clip", Tree::Str(clip.to_str().unwrap().to_owned())),
            ]);
            assert_eq!(
                answer.refusal_code(),
                Some("FROB-REF-802"),
                "{}",
                answer.as_str()
            );
        }
    }

    #[test]
    fn prepared_dispatch_refuses_nonfinite_frames_and_inexact_temporal_contracts() {
        let tensor = video_tensor(vec![1, 16, 3, 2, 2], frob_worldmodel::NpyDtype::F32);
        let cache = unique_cli_scratch_dir().join("cache");
        let mut nonfinite = tensor.clone();
        nonfinite.data[0] = f64::NAN;
        let clip = prepared_clip(&nonfinite, VIDEO_DESCRIPTOR);
        let answer = prepared_request(&clip, &cache, "track-a");
        assert_eq!(
            answer.refusal_code(),
            Some("FROB-REF-512"),
            "{}",
            answer.as_str()
        );

        let mismatched_fps =
            br#"{"frames_npy":"video.npy","frame_axis":1,"fps_num":6,"fps_den":1}"#;
        let clip = prepared_clip(&tensor, mismatched_fps);
        let answer = prepared_request(&clip, &cache, "track-a");
        assert_eq!(
            answer.refusal_code(),
            Some("FROB-REF-515"),
            "{}",
            answer.as_str()
        );

        for frames in [15, 17] {
            let tensor = video_tensor(vec![1, frames, 3, 2, 2], frob_worldmodel::NpyDtype::F32);
            let clip = prepared_clip(&tensor, VIDEO_DESCRIPTOR);
            let answer = prepared_request(&clip, &cache, "track-a");
            assert_eq!(
                answer.refusal_code(),
                Some("FROB-REF-515"),
                "{}",
                answer.as_str()
            );
        }
    }

    #[test]
    fn prepared_dispatch_refuses_nonregular_and_oversized_files_before_reading() {
        let cache = unique_cli_scratch_dir().join("cache");
        let directory = clip_file(br#"{"frames_npy":".","frame_axis":1}"#);
        let answer = prepared_request(&directory, &cache, "track-a");
        assert_eq!(
            answer.refusal_code(),
            Some("FROB-REF-802"),
            "{}",
            answer.as_str()
        );

        let oversized = clip_file(VIDEO_DESCRIPTOR);
        fs::File::create(oversized.parent().unwrap().join("video.npy"))
            .unwrap()
            .set_len(MAX_PREPARED_TENSOR_BYTES as u64 + 1)
            .unwrap();
        let answer = prepared_request(&oversized, &cache, "track-a");
        assert_eq!(
            answer.refusal_code(),
            Some("FROB-REF-802"),
            "{}",
            answer.as_str()
        );
        assert!(answer.as_str().contains("256 MiB"));

        #[cfg(unix)]
        {
            let link = clip_file(VIDEO_DESCRIPTOR);
            let target = link.parent().unwrap().join("target.npy");
            fs::write(
                &target,
                video_tensor(vec![1, 16, 3, 2, 2], frob_worldmodel::NpyDtype::F32)
                    .encode_npy()
                    .unwrap(),
            )
            .unwrap();
            std::os::unix::fs::symlink("target.npy", link.parent().unwrap().join("video.npy"))
                .unwrap();
            let answer = prepared_request(&link, &cache, "track-a");
            assert_eq!(
                answer.refusal_code(),
                Some("FROB-REF-802"),
                "{}",
                answer.as_str()
            );
        }
    }

    #[test]
    fn in_process_synthetic_does_not_flatten_prepared_tensor_inputs() {
        let tensor = video_tensor(vec![1, 16, 3, 2, 2], frob_worldmodel::NpyDtype::F32);
        let clip = prepared_clip(&tensor, VIDEO_DESCRIPTOR);
        let cache = unique_cli_scratch_dir().join("cache");
        let answer = prepared_request(&clip, &cache, "synthetic");
        assert_eq!(
            answer.refusal_code(),
            Some("FROB-REF-802"),
            "{}",
            answer.as_str()
        );
        assert!(answer.as_str().contains("require track-a"));
    }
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

    let model = resolve_inference_model(model_arg, backend_name, pad_policy)?;
    let synthetic = model.worker_model_dir.is_none();
    let tap_layers = req
        .args
        .get("tap_layers")
        .and_then(Tree::as_str)
        .map(|s| {
            s.split(',')
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .unwrap_or_else(|| model.tap_layers.clone());
    if !synthetic
        && tap_layers
            .iter()
            .any(|layer| !model.tap_layers.contains(layer))
    {
        return Err(bad_arg(
            "tap_layers",
            "requested tap is not declared by the admitted manifest",
        ));
    }

    let clip_doc = load_json_tree(clip_path, "clip")?;
    let clip = inference_input(clip_path, &clip_doc, &model, backend_name)?;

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
            args: inference_worker_args(&worker_script, &model),
            model_weight_id: model.model_weight_id.clone(),
            window_spec: model.spec.clone(),
            scratch_dir,
            watchdog_timeout_ms: if synthetic { 15_000 } else { 300_000 },
            verify_d2_tolerance: Some(1e-5),
        };
        let worker = SubprocessWorldModel::new(cfg, cache_dir).map_err(wm_fault)?;
        match &clip {
            InferenceInput::Frames(frames) => worker.infer_window(frames, &tap_layers, seed),
            InferenceInput::Prepared(tensor) => {
                worker.infer_prepared_window(tensor, &tap_layers, seed)
            }
        }
        .map_err(wm_fault)?
    } else {
        let InferenceInput::Frames(frames) = &clip else {
            return Err(bad_arg(
                "backend",
                "prepared NPY tensor inputs require track-a",
            ));
        };
        let backend = SyntheticMockWorldModel::new(model.spec, model.latent_dim);
        backend
            .infer_window(frames, &tap_layers, seed)
            .map_err(wm_fault)?
    };

    let det_str = output.determinism.as_str();
    if output.synthetic_label != synthetic || output.model_weight_id != model.model_weight_id {
        return Err(wm_fault(WorldModelError::WorkerFault {
            detail: "inference result does not match the selected model identity and mode"
                .to_owned(),
        }));
    }
    let speed_mps = output.speed_mps.ok_or_else(|| {
        wm_fault(WorldModelError::WorkerFault {
            detail: "inference response omitted required scalar speed head".to_owned(),
        })
    })?;
    let collision_risk = output.collision_risk.ok_or_else(|| {
        wm_fault(WorldModelError::WorkerFault {
            detail: "inference response omitted required scalar collision-risk head".to_owned(),
        })
    })?;
    let det_class = match output.determinism {
        WmDeterminism::D0 => DetClass::D0Exact,
        WmDeterminism::D2 => DetClass::D2PerBackend,
    };
    let tapped_names: Vec<Tree> = taps
        .map(|b| b.layers.keys().cloned().map(Tree::Str).collect())
        .unwrap_or_default();

    let body = object([
        ("model_id", Tree::Str(model.model_id)),
        (
            "model_weight_id",
            Tree::Str(output.model_weight_id.as_str().to_owned()),
        ),
        ("backend", Tree::Str(backend_name.to_owned())),
        ("synthetic_label", Tree::Bool(output.synthetic_label)),
        ("cache_hit", Tree::Bool(output.cache_hit)),
        ("latent_cache_key", Tree::Str(output.latent_cache_key_hex)),
        ("padded_window", Tree::Bool(output.padded_window)),
        ("clip_digest", Tree::Str(output.clip_digest_hex)),
        ("predicted_speed_mps", num_f64(speed_mps)?),
        ("collision_risk_prob", num_f64(collision_risk)?),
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
    let cache_path = req
        .args
        .get("cache")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("cache", "missing probe dataset path"))?;
    let doc = load_json_tree(cache_path, "cache")?;

    if mode == "causal" {
        let latents = parse_f64_2d(&doc, "latents")?;
        let targets = parse_f64_1d(&doc, "targets")?;
        let head_weights = parse_f64_1d(&doc, "head_weights")?;
        let head_bias = opt_finite_f64(&doc, "head_bias", 0.0)?;
        let deltas = match doc.get("deltas") {
            Some(_) => parse_f64_1d(&doc, "deltas")?,
            None => vec![-2.0, -1.0, 0.0, 1.0, 2.0],
        };
        let target_slope = doc.get("target_slope").and_then(Tree::as_f64);
        let slope_tol = opt_finite_f64(&doc, "slope_tolerance", 0.1)?;
        let seed = doc
            .get("seed")
            .and_then(Tree::as_int53)
            .and_then(|v| u64::try_from(v).ok())
            .unwrap_or(7);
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
        let bandwidth = doc.get("bandwidth_h").and_then(Tree::as_f64);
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
    let has_decoder = pert_doc
        .get("has_video_decoder")
        .or_else(|| clip_doc.get("has_video_decoder"))
        .and_then(Tree::as_bool);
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

    let head_bytes = fs::read(head_path)
        .map_err(|e| bad_arg("head", &format!("cannot read `{head_path}`: {e}")))?;
    let head_archive = SafeTensorsArchive::decode_and_verify(&head_bytes)
        .map_err(|e| bad_arg("head", &e.to_string()))?;
    let spec = load_json_tree(suite_path, "suite")?;
    let target_tensor = spec
        .get("target_tensor")
        .and_then(Tree::as_str)
        .unwrap_or("head.weight")
        .to_owned();
    let target_scope = match spec.get("target_scope").and_then(Tree::as_str) {
        Some("backbone") => EditTargetScope::Backbone,
        _ => EditTargetScope::ActionHead,
    };
    let kill_active = spec
        .get("kill_wsp_brick_active")
        .and_then(Tree::as_bool)
        .unwrap_or(false);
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
    let ticks = req
        .args
        .get("ticks")
        .and_then(Tree::as_int53)
        .and_then(|v| u64::try_from(v).ok())
        .unwrap_or(100);
    let seed = req
        .args
        .get("seed")
        .and_then(Tree::as_str)
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);

    let head_bytes = fs::read(head_path)
        .map_err(|e| bad_arg("head", &format!("cannot read `{head_path}`: {e}")))?;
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

    let spec = FrameWindowSpec {
        num_frames: 4,
        fps_num: 10,
        fps_den: 1,
        width: 64,
        height: 64,
        pad_policy: PadPolicy::RepeatFirst,
    };
    let mut ctrl = WorldModelController::new(
        model.to_owned(),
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
