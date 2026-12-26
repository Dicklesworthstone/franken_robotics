//! World-Model & Nexar Integration verb handlers (`VERBS-wm`, `UWM-01`..`UWM-12`).
//!
//! Wires real, zero-mock `frob-worldmodel` handlers into `frob-verbs` dispatch for all ten verbs:
//! - `wm.load`, `wm.infer`, `wm.audit-physics`, `wm.probe-latent` (`decode` | `causal` |
//!   `domain-gap`), `wm.dream-vs-referee`, `wm.decode-check`, `wm.rollout`, `wm.head-refine`,
//!   `wm.export-audit`, and `wm.render-set`.

// Handlers return frob-core's public `Refusal` envelope (248 bytes) unboxed, as frob-core does.
#![allow(clippy::result_large_err)]

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use frob_core::auth::NoAuthorization;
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
use frob_worldmodel::causal::{
    LeaceReport, check_leace_width, dose_moments, run_causal_probe_with_controls,
    run_interchange_probe, run_leace_erasure_with_controls,
};
use frob_worldmodel::controller::{
    GymObstacle, GymPose, KinematicBicycleGym, MAX_ROLLOUT_TICKS, ShieldLimits,
    SubprocessVisualGym, VisualRendererConfig, WorldModelController, evaluate_dream_vs_referee,
};
use frob_worldmodel::domain_gap::{brier_and_ece, evaluate_domain_gap, spatial_token_mmd2};
use frob_worldmodel::export::ExportPhysicsScenario;
use frob_worldmodel::refine::{HeadRefineRequest, run_decode_check, run_head_refine};
use frob_worldmodel::renderset::check_renderset_with_replay;
use frob_worldmodel::{
    CandidateTrajectory, DEFAULT_ADMITTED_LICENSES, DEFAULT_RIDGE_ALPHAS, DatasetScope,
    ExportDoorOptions, ExportPilotSummary, FrameWindowInput, FrameWindowSpec, GroupSplitKey,
    GroupedProbeSample, LabelTimingSpec, LatentEditMode, LatentEditSpec, LatentProbeReport,
    LoadedWorldModel, MAX_ARRAY_BYTES, MAX_MANIFEST_BYTES, MAX_PREPARED_TENSOR_BYTES,
    NoiseCeilingResult, NpyArray, PadPolicy, PartnerAuditBundleInput, PhysicsLawfulnessScore,
    PreparedTensorWindow, ProbeSample, RenderAssetRecord, RenderFrameLabel, RenderSetRecord,
    RendererIdentity, STANDARD_GRAVITY_MPS2, SubprocessWorkerConfig, SubprocessWorldModel,
    SyntheticMockWorldModel, TailHypothesisVerdict, TemporalMetamorphicReading, TrajectoryPoint,
    VehicleKinematics, WmDeterminism, WorldModelBackend, WorldModelError, YawEquivarianceReport,
    apply_lineage_and_heldout_hygiene, audit_trajectory, build_partner_audit_bundle_with_options,
    estimate_noise_ceiling, evaluate_random_init_control, evaluate_suite,
    evaluate_temporal_metamorphic, evaluate_yaw_equivariance_t1_heldout, fit_clip_grouped_ridge,
    fit_grouped_ridge, import_renderset_from_dir, load_and_verify_bundle, load_camera_config,
    load_families_config, load_scenario_suite, paired_group_bootstrap_delta_r2,
    parse_frozen_probe_protocol, parse_world_model_manifest_toml, plan_renderset,
    select_validation_layer_and_simultaneous_ci, split_grouped_samples, split_samples_by_clip,
    validate_target_for_scope, verify_describe_handshake, write_bundle_to_dir, write_plan_to_dir,
};

use crate::dispatch::{
    DispatchCx, HandlerContext, HandlerTable, Preflight, ProgressEmit, ResolvedRequest,
    in_process::{CheckedHandler, FnHandler},
};
use crate::envelope::{
    Cost, Envelope, EvidenceBlock, HandlerFault, JsonBody, RefusalFields, Tree, Warning,
};
use crate::operator::argument_fields;

pub(super) fn register(table: &mut HandlerTable) {
    table.register("wm.load", Arc::new(FnHandler(load)));
    table.register("wm.infer", Arc::new(CheckedHandler(prepare_infer)));
    table.register(
        "wm.audit-physics",
        Arc::new(CheckedHandler(prepare_audit_physics)),
    );
    table.register(
        "wm.probe-latent",
        Arc::new(CheckedHandler(prepare_probe_latent)),
    );
    table.register(
        "wm.dream-vs-referee",
        Arc::new(CheckedHandler(prepare_dream_vs_referee)),
    );
    table.register(
        "wm.decode-check",
        Arc::new(CheckedHandler(prepare_decode_check)),
    );
    table.register("wm.rollout", Arc::new(CheckedHandler(prepare_rollout)));
    table.register(
        "wm.head-refine",
        Arc::new(CheckedHandler(prepare_head_refine)),
    );
    table.register(
        "wm.export-audit",
        Arc::new(CheckedHandler(prepare_export_audit)),
    );
    table.register(
        "wm.render-set",
        Arc::new(CheckedHandler(prepare_render_set)),
    );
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

fn rollout_unavailable(
    pointer: &str,
    mechanism: &str,
    observed: &str,
    required: &str,
) -> HandlerFault {
    let mut fields = RefusalFields {
        message: format!(
            "wm.rollout unavailable (reason=feature-not-built, mechanism={mechanism}, declared_tier=F): {observed}"
        ),
        pointer: pointer.into(),
        observed: observed.into(),
        required: required.into(),
        unit: String::new(),
        detail: None,
        affected_claims: vec![],
        retry: RetryPolicy::Never,
        repairs: vec![
            Repair::new("frob capabilities --verb wm.rollout --json"),
            Repair::new(
                "For no-claim development/test diagnostics, explicitly set FROB_WM_ROLLOUT_BACKEND=diagnostic-pooled|diagnostic-synthetic or FROB_WM_ROLLOUT_BACKEND=track-a with a verified live checkpoint directory.",
            ),
        ],
    };
    if !fields.pointer.starts_with('/') {
        fields.pointer = format!("/{}", fields.pointer);
    }
    HandlerFault::Refused {
        code: "FROB-REF-724".into(),
        fields,
    }
}

/// Thread-local environment overrides for in-process `wm.rollout` tests (safe under
/// `#![deny(unsafe_code)]` in Rust 2024 without mutating process-global env).
///
/// Each `Option<Option<String>>` uses:
/// - `None`: fall back to the real process environment variable.
/// - `Some(None)`: treat the environment variable as unset.
/// - `Some(Some(v))`: treat the environment variable as set to `v`.
#[derive(Debug, Clone, Default)]
pub struct WmRolloutEnvOverrides {
    pub rollout_backend: Option<Option<String>>,
    pub render_backend: Option<Option<String>>,
    pub worker_script: Option<Option<String>>,
    pub render_script: Option<Option<String>>,
    pub worker_python: Option<Option<String>>,
}

thread_local! {
    static ROLLOUT_ENV_OVERRIDES: RefCell<Option<WmRolloutEnvOverrides>> = const { RefCell::new(None) };
}

/// Execute `f` with thread-local `wm.rollout` environment overrides, restoring the prior
/// override state even on panic.
pub fn with_wm_rollout_env_overrides<T>(
    overrides: WmRolloutEnvOverrides,
    f: impl FnOnce() -> T,
) -> T {
    struct ResetGuard(Option<WmRolloutEnvOverrides>);
    impl Drop for ResetGuard {
        fn drop(&mut self) {
            ROLLOUT_ENV_OVERRIDES.with(|cell| {
                *cell.borrow_mut() = self.0.take();
            });
        }
    }
    let prev = ROLLOUT_ENV_OVERRIDES.with(|cell| cell.borrow_mut().replace(overrides));
    let _guard = ResetGuard(prev);
    f()
}

fn rollout_env_var(name: &str) -> Option<String> {
    let overridden = ROLLOUT_ENV_OVERRIDES.with(|cell| {
        let guard = cell.borrow();
        let cfg = guard.as_ref()?;
        match name {
            "FROB_WM_ROLLOUT_BACKEND" => cfg.rollout_backend.clone(),
            "FROB_WM_RENDER_BACKEND" => cfg.render_backend.clone(),
            "FROB_WM_WORKER_SCRIPT" => cfg.worker_script.clone(),
            "FROB_WM_RENDER_SCRIPT" => cfg.render_script.clone(),
            "FROB_WM_PYTHON" => cfg.worker_python.clone(),
            _ => None,
        }
    });
    match overridden {
        Some(opt) => opt,
        None => env::var(name).ok(),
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
        WorldModelError::InvalidArgument { field, detail } => (
            format!("/{field}"),
            detail.clone(),
            format!("valid `{field}` argument"),
        ),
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

fn write_regular_no_symlink(dest: &str, bytes: &[u8], param: &str) -> Result<(), HandlerFault> {
    let path = Path::new(dest);
    if let Ok(meta) = fs::symlink_metadata(path)
        && (meta.file_type().is_symlink() || !meta.file_type().is_file())
    {
        return Err(bad_arg(
            param,
            &format!("refusing to overwrite symlink or non-regular path `{dest}`"),
        ));
    }
    fs::write(path, bytes).map_err(|e| bad_arg(param, &format!("failed to write `{dest}`: {e}")))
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

fn matrix_from_2d(rows: &[Vec<f64>], field: &str) -> Result<Matrix, HandlerFault> {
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
            return Err(bad_arg(field, "ragged 2D matrix rows"));
        }
        flat.extend_from_slice(r);
    }
    Matrix::from_vec(rows.len(), cols, flat).map_err(|e| bad_arg(field, &e.to_string()))
}

fn parse_vehicle_profile(
    node: Option<&Tree>,
    param: &str,
) -> Result<VehicleKinematics, HandlerFault> {
    match node {
        None | Some(Tree::Null) => Ok(VehicleKinematics::passenger_car()),
        Some(v) => match v.as_str() {
            Some("passenger-car") => Ok(VehicleKinematics::passenger_car()),
            Some("zoo-ackermann") => Ok(VehicleKinematics::zoo_ackermann()),
            Some(other) => Err(bad_arg(
                param,
                &format!(
                    "unknown vehicle_profile `{other}`; expected `passenger-car` or `zoo-ackermann`"
                ),
            )),
            None => Err(bad_arg(param, "vehicle_profile must be a string")),
        },
    }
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

fn resolve_workspace_file(
    env_override_var: &str,
    rel_path: &str,
    description: &str,
) -> Result<PathBuf, HandlerFault> {
    let candidate = if let Some(override_path) = rollout_env_var(env_override_var) {
        let p = PathBuf::from(override_path);
        if p.is_file() { Some(p) } else { None }
    } else {
        let rel = Path::new(rel_path);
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
    candidate.ok_or_else(|| {
        wm_fault(WorldModelError::WorkerFault {
            detail: format!("{description} (`{rel_path}`) not found in workspace"),
        })
    })
}

fn resolve_worker_script(expected_script_blake3: Option<&str>) -> Result<PathBuf, HandlerFault> {
    let script_path = resolve_workspace_file(
        "FROB_WM_WORKER_SCRIPT",
        "scripts/workers/nexar_wm_worker.py",
        "worker script",
    )?;
    if let Some(expected_raw) = expected_script_blake3
        && !expected_raw.is_empty()
    {
        let expected_hex = expected_raw.strip_prefix("b3:").unwrap_or(expected_raw);
        let bytes =
            read_bounded_regular(&script_path, MAX_MANIFEST_BYTES, "worker").map_err(|_| {
                wm_fault(WorldModelError::WorkerFault {
                    detail: format!(
                        "worker script `{}` must be a regular non-symlink file within size cap",
                        script_path.display()
                    ),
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

fn resolve_worker_invocation_from(
    raw_env: Option<&str>,
    is_real_hf_bundle: bool,
    home_dir: Option<&Path>,
    cwd_dir: Option<&Path>,
    script_args: Vec<String>,
) -> (String, Vec<String>) {
    let raw = raw_env.map(str::trim).filter(|v| !v.is_empty());

    let venv_candidate = match raw {
        Some(val) => {
            if matches!(val, "python3" | "python" | "uv") {
                return (val.to_owned(), script_args);
            }
            Some(val.to_owned())
        }
        None if is_real_hf_bundle => {
            let candidates = [
                home_dir.map(|h| h.join("projects/badas3/.venv/bin/python")),
                cwd_dir.and_then(|d| d.parent().map(|p| p.join("badas3/.venv/bin/python"))),
            ];
            candidates
                .into_iter()
                .flatten()
                .find(|p| p.is_file())
                .map(|p| p.to_string_lossy().into_owned())
        }
        None => None,
    };

    if let Some(python_path) = venv_candidate {
        let mut args = vec![
            "run".to_owned(),
            "--offline".to_owned(),
            "--no-project".to_owned(),
            "--python".to_owned(),
            python_path,
        ];
        args.extend(script_args);
        ("uv".to_owned(), args)
    } else {
        ("python3".to_owned(), script_args)
    }
}

fn resolve_worker_invocation(
    is_real_hf_bundle: bool,
    script_args: Vec<String>,
) -> (String, Vec<String>) {
    let raw = rollout_env_var("FROB_WM_PYTHON");
    let home = env::var_os("HOME").map(PathBuf::from);
    let cwd = env::current_dir().ok();
    resolve_worker_invocation_from(
        raw.as_deref(),
        is_real_hf_bundle,
        home.as_deref(),
        cwd.as_deref(),
        script_args,
    )
}

fn resolve_worker_device() -> Result<String, HandlerFault> {
    let raw = env::var("FROB_WM_DEVICE")
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "auto".to_owned());
    match raw.as_str() {
        "auto" | "cpu" | "mps" | "cuda" => Ok(raw),
        other => Err(bad_arg(
            "FROB_WM_DEVICE",
            &format!("unsupported FROB_WM_DEVICE `{other}`; expected auto|cpu|mps|cuda"),
        )),
    }
}

fn is_hf_checkpoint_dir(dir: &Path) -> bool {
    is_live_checkpoint_dir(dir)
}

/// Build the Track-A `frob.wm.ipc/1` subprocess config for either a real HuggingFace/BADAS
/// checkpoint directory or the offline synthetic worker, routing HF bundles through allowlisted
/// `uv run --offline --no-project --python` (`nexar-hf` mode).
fn build_track_a_subprocess_config(
    model_path: Option<&Path>,
    expected_script_blake3: Option<&str>,
    latent_dim: usize,
    model_weight_id: WeightId,
    window_spec: FrameWindowSpec,
    scratch_dir: PathBuf,
    verify_d2_tolerance: Option<f64>,
) -> Result<SubprocessWorkerConfig, HandlerFault> {
    let worker_script = resolve_worker_script(expected_script_blake3)?;
    let is_real_hf_bundle = model_path.is_some_and(is_hf_checkpoint_dir);
    let mut script_args = vec![worker_script.to_string_lossy().into_owned()];
    if is_real_hf_bundle {
        let dir = model_path.expect("checked is_some_and");
        let abs_model_dir = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
        let worker_device = resolve_worker_device()?;
        script_args.extend([
            "--mode".to_owned(),
            "nexar-hf".to_owned(),
            "--model-dir".to_owned(),
            abs_model_dir.to_string_lossy().into_owned(),
            "--device".to_owned(),
            worker_device,
            "--serve".to_owned(),
        ]);
    } else {
        script_args.extend([
            "--mode".to_owned(),
            "synthetic".to_owned(),
            "--latent-dim".to_owned(),
            latent_dim.max(1).to_string(),
            "--serve".to_owned(),
        ]);
    }
    let (program, args) = resolve_worker_invocation(is_real_hf_bundle, script_args);
    Ok(SubprocessWorkerConfig {
        program,
        args,
        model_weight_id,
        window_spec,
        scratch_dir,
        watchdog_timeout_ms: if is_real_hf_bundle { 180_000 } else { 15_000 },
        verify_d2_tolerance,
    })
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

/// A missing `worker_model_dir` denotes synthetic inference (an explicitly named
/// synthetic model, or a manifest-only bundle run by the synthetic worker under the
/// bundle's contract), never a fallback for an unavailable checkpoint.
#[derive(Debug)]
struct InferenceModel {
    model_id: String,
    spec: FrameWindowSpec,
    model_weight_id: WeightId,
    latent_dim: usize,
    tap_layers: Vec<String>,
    worker_model_dir: Option<PathBuf>,
    /// The verified bundle, when the model argument named a directory.
    loaded: Option<LoadedWorldModel>,
}

impl InferenceModel {
    /// Taps captured when the request names none: a bundle's last declared tap, else `blocks.11`.
    fn default_tap_layers(&self) -> Vec<String> {
        match &self.loaded {
            Some(loaded) => vec![
                loaded
                    .manifest
                    .tap_layers
                    .last()
                    .cloned()
                    .unwrap_or_else(|| "blocks.11".to_owned()),
            ],
            None => self.tap_layers.clone(),
        }
    }
}

/// A directory holding `config.json` is a live checkpoint whose code the worker loads.
/// A symbolic link still counts, so that runtime pinning can refuse it.
fn is_live_checkpoint_dir(dir: &Path) -> bool {
    fs::symlink_metadata(dir.join("config.json")).is_ok()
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
        // A manifest-only bundle (no checkpoint code) runs the synthetic worker under the
        // bundle's contract and is labelled synthetic. A live checkpoint must pin every file.
        let worker_model_dir = if is_live_checkpoint_dir(&loaded.bundle_dir) {
            verify_checkpoint_runtime(&loaded)?;
            Some(fs::canonicalize(&loaded.bundle_dir).map_err(|_| {
                wm_fault(WorldModelError::ManifestCorrupt {
                    detail: "cannot resolve admitted model directory".to_owned(),
                })
            })?)
        } else {
            None
        };
        return Ok(InferenceModel {
            model_id: loaded.manifest.model_id.clone(),
            spec: FrameWindowSpec {
                num_frames: loaded.manifest.num_frames,
                fps_num: loaded.manifest.fps_num,
                fps_den: loaded.manifest.fps_den,
                width: loaded.manifest.frame_width,
                height: loaded.manifest.frame_height,
                pad_policy,
            },
            model_weight_id: loaded.model_weight_id.clone(),
            latent_dim: loaded.manifest.latent_dim.max(1),
            tap_layers: loaded.manifest.tap_layers.clone(),
            worker_model_dir,
            loaded: Some(loaded),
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
        loaded: None,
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

fn read_local_npy_under_parent(
    doc_path: &str,
    rel: &str,
    cap: usize,
    param: &str,
    invalid_msg: &str,
) -> Result<Vec<u8>, HandlerFault> {
    let invalid = || bad_arg(param, invalid_msg);
    if rel.is_empty() || rel.contains('\\') || rel.contains('\0') {
        return Err(invalid());
    }
    let rel_path = Path::new(rel);
    if rel_path.is_absolute() {
        return Err(invalid());
    }
    let mut parts = Vec::new();
    for comp in rel_path.components() {
        match comp {
            Component::Normal(seg) => parts.push(seg),
            _ => return Err(invalid()),
        }
    }
    if parts.is_empty() {
        return Err(invalid());
    }
    let parent = Path::new(doc_path)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut cur = parent.to_path_buf();
    for &seg in &parts[..parts.len() - 1] {
        cur.push(seg);
        let meta = fs::symlink_metadata(&cur).map_err(|_| invalid())?;
        if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
            return Err(invalid());
        }
    }
    cur.push(parts[parts.len() - 1]);
    let metadata = fs::symlink_metadata(&cur).map_err(|_| invalid())?;
    if metadata.file_type().is_symlink()
        || !metadata.file_type().is_file()
        || metadata.len() > cap as u64
    {
        return Err(invalid());
    }
    let file = fs::File::open(&cur).map_err(|_| invalid())?;
    let opened = file.metadata().map_err(|_| invalid())?;
    if !opened.is_file() || opened.len() > cap as u64 {
        return Err(invalid());
    }
    let mut bytes = Vec::new();
    file.take(cap as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| invalid())?;
    if bytes.len() > cap || bytes.len() as u64 != opened.len() {
        return Err(invalid());
    }
    Ok(bytes)
}

fn read_prepared_tensor(clip_path: &str, name: &str) -> Result<NpyArray, HandlerFault> {
    let bytes = read_local_npy_under_parent(
        clip_path,
        name,
        MAX_PREPARED_TENSOR_BYTES,
        "clip",
        "frames_npy must name a readable regular NPY file no larger than 256 MiB",
    )?;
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
        )
        .with_store_path(unique_cli_scratch_dir().join("ledger.db"));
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
            assert!(!answer.as_str().contains("cache-corrupt"));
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
        let key = first
            .get("latent_cache_key")
            .and_then(Tree::as_str)
            .unwrap();
        let entries = frob_worldmodel::LatentCache::open(&cache).unwrap();
        let layers = first
            .get("tapped_layers")
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .map(|layer| layer.as_str().unwrap().to_owned())
            .collect::<Vec<_>>();
        let (_, taps) = entries.get(key, &layers).unwrap().unwrap();
        entries.put(key, "{}", &taps).unwrap();
        let repaired = request("7");
        assert_eq!(repaired.exit().code(), 0, "{}", repaired.as_str());
        assert_eq!(
            repaired
                .tree()
                .get("result")
                .unwrap()
                .get("cache_hit")
                .and_then(Tree::as_bool),
            Some(false)
        );
        let warnings = repaired
            .tree()
            .get("warnings")
            .and_then(Tree::as_array)
            .unwrap();
        let warning = warnings
            .iter()
            .find(|w| w.get("code").and_then(Tree::as_str) == Some("cache-corrupt"))
            .unwrap();
        assert_eq!(
            warning.get("message").and_then(Tree::as_str),
            Some(format!("key={key} invalid cached worker response").as_str())
        );
        let warm = request("7");
        assert_eq!(
            warm.tree()
                .get("result")
                .unwrap()
                .get("cache_hit")
                .and_then(Tree::as_bool),
            Some(true)
        );
        assert!(!warm.as_str().contains("cache-corrupt"));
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

    fn probe_latent_request(args: Vec<(&str, Tree)>) -> crate::dispatch::WireEnvelope {
        wm_request("wm.probe-latent", args)
    }

    fn wm_request(verb: &str, args: Vec<(&str, Tree)>) -> crate::dispatch::WireEnvelope {
        use crate::dispatch::{Dispatch, Frame, InProcess, InputSchema, Pipeline, Request};
        use crate::envelope::embedded_registry;
        use crate::registry::{VERBS, lookup, lookup_schema};

        let registry = embedded_registry().unwrap();
        let entry = lookup(verb).unwrap();
        let raw = lookup_schema(entry.input_schema.as_str()).unwrap();
        let merged = entry.input_schema_with_common_fields_json(raw).unwrap();
        let mut schemas = BTreeMap::new();
        schemas.insert(
            verb.to_owned(),
            InputSchema::compile_for(entry, &merged, registry).unwrap(),
        );
        let runner = InProcess::new(
            Pipeline::new(VERBS.to_vec(), schemas, registry.clone()),
            crate::handlers::handler_table(),
        )
        .with_store_path(unique_cli_scratch_dir().join("ledger.db"));
        let mut args: Vec<_> = args
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value))
            .collect();
        args.push((
            "idempotency_key".to_owned(),
            Tree::Str("wm-dispatch-regression".to_owned()),
        ));
        let request = Request::new(verb, Tree::Obj(args));
        let cx = DispatchCx::new();
        let mut stream = runner.submit(&cx, &request).unwrap();
        loop {
            match stream.next_frame(&cx).unwrap().expect("terminal envelope") {
                Frame::Envelope(answer) => return answer,
                Frame::Progress(_) => {}
            }
        }
    }

    fn audit_request(input: &str, redact: bool) -> (crate::dispatch::WireEnvelope, PathBuf) {
        audit_with_probe(input, redact, None)
    }

    fn audit_with_probe(
        input: &str,
        redact: bool,
        probe: Option<&str>,
    ) -> (crate::dispatch::WireEnvelope, PathBuf) {
        let dir = unique_cli_scratch_dir();
        fs::create_dir_all(&dir).unwrap();
        let audit = dir.join("input.json");
        let out = dir.join("bundle");
        fs::write(&audit, input).unwrap();
        let mut args = vec![
            ("model", Tree::Str("nexar-1b".to_owned())),
            ("audit", Tree::Str(audit.to_str().unwrap().to_owned())),
            ("out", Tree::Str(out.to_str().unwrap().to_owned())),
            ("redact_private", Tree::Bool(redact)),
        ];
        if let Some(data) = probe {
            let path = dir.join("probe.json");
            fs::write(&path, data).unwrap();
            args.push(("probe", Tree::Str(path.to_str().unwrap().to_owned())));
        }
        (wm_request("wm.export-audit", args), out)
    }

    fn assert_audit_refused(input: &str, redact: bool, code: &str) {
        let (wire, out) = audit_request(input, redact);
        let text = wire.as_str();
        assert_eq!(wire.refusal_code(), Some(code), "{input}: {text}");
        assert!(!out.try_exists().unwrap(), "unexpected bundle for {input}");
    }

    #[test]
    fn audit_export_preserves_registered_physics_envelope_and_bare_result() {
        let suite = Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .unwrap()
            .join("fixtures/wm/nexar_12_scenarios/suite.toml");
        let source = wm_request(
            "wm.audit-physics",
            vec![
                ("model", Tree::Str("nexar-1b".to_owned())),
                ("clips", Tree::Str(suite.to_str().unwrap().to_owned())),
            ],
        );
        assert_eq!(source.exit().code(), 0, "{}", source.as_str());
        let body = source.tree().get("result").unwrap();
        let original = body.get("scenarios").unwrap().as_array().unwrap();
        assert_eq!(original.len(), 12);
        let bare = body.to_canonical().unwrap();
        let mut previous = None;
        for audit in [source.as_str(), bare.as_str()] {
            let (wire, out) = audit_request(audit, false);
            assert_eq!(wire.exit().code(), 0, "{}", wire.as_str());
            let data = Tree::parse(&fs::read(out.join("audit.json")).unwrap()).unwrap();
            let md = fs::read_to_string(out.join("REPORT.md")).unwrap();
            let summary = data.get("physics_lawfulness_summary").unwrap();
            assert_eq!(summary.get("total_scenarios"), body.get("scenario_count"));
            assert!(md.contains("Scenarios audited: **12**"));
            for count in [
                "impossible_stop_count",
                "phantom_cornering_count",
                "ackermann_infeasible_count",
            ] {
                assert_eq!(summary.get(count), body.get(count), "{count}");
            }
            let rows = summary.get("scenarios").unwrap().as_array().unwrap();
            assert_eq!(rows.len(), original.len());
            for (row, src) in rows.iter().zip(original) {
                let id = src.get("id").unwrap().as_str().unwrap();
                assert_eq!(row.get("trajectory_id"), src.get("id"));
                assert!(md.contains(&format!("| `{id}` |")));
                for flag in [
                    "impossible_stop",
                    "phantom_cornering",
                    "ackermann_infeasible",
                ] {
                    assert_eq!(row.get(flag), src.get(flag), "{id}: {flag}");
                }
                for (key, tol) in [
                    ("mu", 5.01e-5),
                    ("max_friction_violation_mps2", 5.01e-7),
                    ("max_curvature_violation_inv_m", 5.01e-7),
                ] {
                    let got = row.get(key).unwrap().as_f64().unwrap();
                    let want = src.get(key).unwrap().as_f64().unwrap();
                    assert!((got - want).abs() <= tol, "{id}: {key}: {got} vs {want}");
                }
                assert_eq!(row.get("stopping_distance_shortfall_m"), Some(&Tree::Null));
            }
            let digest = fs::read(out.join("manifest.b3")).unwrap();
            assert!(!digest.is_empty());
            if let Some(first) = previous.replace(digest.clone()) {
                assert_eq!(first, digest);
            }
        }
    }

    const INLINE_PHYSICS: &str = r#"{"trajectory_id":"turn","mu":0.56,"max_curvature_violation_inv_m":0.01,"max_friction_violation_mps2":1.25,"impossible_stop":false,"phantom_cornering":true,"ackermann_infeasible":true,"stopping_distance_shortfall_m":0,"samples_evaluated":12}"#;

    #[test]
    fn audit_export_preserves_inline_distances_and_screens_trajectory_labels() {
        let other = INLINE_PHYSICS
            .replace("turn", "brake")
            .replace("shortfall_m\":0", "shortfall_m\":2.5")
            .replace("impossible_stop\":false", "impossible_stop\":true");
        let input = format!(r#"{{"physics_scores":[{INLINE_PHYSICS},{other}]}}"#);
        let (wire, out) = audit_request(&input, false);
        assert_eq!(wire.exit().code(), 0, "{}", wire.as_str());
        let data = Tree::parse(&fs::read(out.join("audit.json")).unwrap()).unwrap();
        let summary = data.get("physics_lawfulness_summary").unwrap();
        assert_eq!(
            summary.get("impossible_stop_count").unwrap().as_int53(),
            Some(1)
        );
        let rows = summary.get("scenarios").unwrap().as_array().unwrap();
        assert_eq!(rows.len(), 2);
        for (row, distance) in rows.iter().zip([0.0, 2.5]) {
            assert_eq!(
                row.get("stopping_distance_shortfall_m").unwrap().as_f64(),
                Some(distance)
            );
        }
        let private = format!(
            r#"{{"dataset_scope":"private:demo","physics_scores":[{}]}}"#,
            INLINE_PHYSICS.replace("turn", "/home/private-sentinel/clip")
        );
        assert_audit_refused(&private, false, "FROB-REF-518");
        let (wire, out) = audit_request(&private, true);
        assert_eq!(wire.exit().code(), 0, "{}", wire.as_str());
        for file in ["audit.json", "REPORT.md"] {
            let text = fs::read_to_string(out.join(file)).unwrap();
            assert!(text.contains("<redacted:b3:"));
            assert!(!text.contains("private-sentinel"));
        }
    }

    #[test]
    fn audit_export_refuses_malformed_physics_before_publication() {
        for input in [
            r#"{"scenarios":{}}"#,
            r#"{"physics_scores":null}"#,
            r#"{"physics_scores":[null]}"#,
            r#"{"scenarios":[],"physics_scores":[]}"#,
            r#"{"result":{"scenarios":[]}}"#,
            r#"{"model":"other","scenarios":[]}"#,
            r#"{"scenario_count":1}"#,
            r#"{"reports":[]}"#,
        ] {
            assert_audit_refused(input, false, "FROB-REF-512");
        }
        let inline = format!(r#"{{"physics_scores":[{INLINE_PHYSICS}]}}"#);
        for (before, after) in [
            (r#""turn""#, r#""""#),
            (r#""turn""#, r#""turn","id":"other""#),
            ("0.56", "0"),
            ("0.01", "-1"),
            ("1.25", "null"),
            ("false", "0"),
            ("true", r#""false""#),
            (r#""phantom_cornering":true,"#, ""),
            ("shortfall_m\":0", "shortfall_m\":-1"),
            (r#""samples_evaluated":12"#, r#""samples_evaluated":-1"#),
            (r#""samples_evaluated":12"#, r#""samples_evaluated":0"#),
            (r#""samples_evaluated":12"#, r#""samples_evaluated":1.5"#),
            (
                r#""stopping_distance_shortfall_m":0"#,
                r#""stopping_distance_samples_evaluated":-1"#,
            ),
        ] {
            let invalid = inline.replace(before, after);
            assert_ne!(invalid, inline);
            assert_audit_refused(&invalid, false, "FROB-REF-512");
        }
        for bad_count in [
            r#""scenario_count":0"#,
            r#""impossible_stop_count":1"#,
            r#""phantom_cornering_count":false"#,
            r#""ackermann_infeasible_count":0"#,
        ] {
            let input = format!(r#"{{{bad_count},"physics_scores":[{INLINE_PHYSICS}]}}"#);
            assert_audit_refused(&input, false, "FROB-REF-512");
        }
        let decode = decode_cache_request("");
        assert_decode_report(&decode);
        assert_audit_refused(decode.as_str(), false, "FROB-REF-512");
        let refused = wm_request(
            "wm.audit-physics",
            vec![
                ("model", Tree::Str("nexar-1b".to_owned())),
                ("clips", Tree::Str("missing-audit-suite.toml".to_owned())),
            ],
        );
        assert!(refused.refusal_code().is_some());
        assert_audit_refused(refused.as_str(), false, "FROB-REF-512");
    }

    #[test]
    fn audit_export_malformed_declarations_never_default_to_synthetic_or_false() {
        for input in [
            "[]",
            r#"{"dataset_scope":["private:demo"],"contains_raw_frames":true}"#,
            r#"{"dataset_scope":null}"#,
            r#"{"dataset_scope":"private:demo","contains_raw_frames":"true"}"#,
            r#"{"dataset_scope":"private:demo","contains_derived_tensors":1}"#,
            r#"{"authorization":null}"#,
            r#"{"authorization":[{"execution_authorized":true}]}"#,
            r#"{"authorization":{"execution_authorized":false}}"#,
            r#"{"execution_authorized":"false"}"#,
        ] {
            assert_audit_refused(input, true, "FROB-REF-512");
        }
    }

    #[test]
    fn audit_export_authorization_precedes_private_content_checks() {
        for private in [
            r#""metadata":{"gps":[0,1]}"#,
            r#""controls":{"raw_vec":[1,2]}"#,
            r#""lineage_notes":[{}]"#,
            r#""contains_raw_frames":true"#,
        ] {
            let doc = format!(r#""dataset_scope":"private:demo",{private}"#);
            let bad = r#""authorization":{"execution_authorized":false,"hardware_safety_signoff":true,"sim_to_real_certified":false}"#;
            assert_audit_refused(&format!("{{{doc},{bad}}}"), false, "FROB-REF-512");
            let flat = format!(r#"{{{doc},"sim_to_real_certified":true}}"#);
            assert_audit_refused(&flat, false, "FROB-REF-512");
            assert_audit_refused(&format!("{{{doc}}}"), false, "FROB-REF-518");
        }
        for field in ["contains_raw_frames", "contains_derived_tensors"] {
            let input = format!(r#"{{"dataset_scope":"private:demo","{field}":true}}"#);
            assert_audit_refused(&input, true, "FROB-REF-518");
        }
    }

    #[test]
    fn audit_export_private_keys_never_reach_refusals_or_files() {
        for map in ["metadata", "controls"] {
            for value in [r#""sensitive-value""#, "[1,2]"] {
                let input = format!(
                    r#"{{"dataset_scope":"private:demo","{map}":{{"/home/private-sentinel/x":{value},"weather":"rain"}}}}"#
                );
                for redact in [false, true] {
                    let (wire, out) = audit_request(&input, redact);
                    let text = wire.as_str();
                    assert!(!text.contains("private-sentinel"));
                    assert!(!text.contains("sensitive-value"));
                    if redact && value.starts_with('"') {
                        assert_eq!(wire.exit().code(), 0, "{text}");
                        for name in ["audit.json", "REPORT.md"] {
                            let contents = fs::read_to_string(out.join(name)).unwrap();
                            assert!(!contents.contains("private-sentinel"));
                            assert!(!contents.contains("sensitive-value"));
                            if map == "controls" || name == "audit.json" {
                                assert!(contents.contains("rain"));
                            }
                        }
                    } else {
                        assert_eq!(wire.refusal_code(), Some("FROB-REF-518"), "{text}");
                        assert!(!out.try_exists().unwrap());
                    }
                }
            }
        }
    }

    #[test]
    fn audit_export_preserves_valid_scope_and_false_flags_on_disk() {
        let declared = format!(
            r#"{{"dataset_scope":"private:demo","contains_raw_frames":false,"contains_derived_tensors":false,"authorization":{},"metadata":{{"stratum":"day"}}}}"#,
            NoAuthorization::VALUE.to_json()
        );
        for (input, scope) in [("{}", "synthetic"), (declared.as_str(), "private:demo")] {
            let (wire, out) = audit_request(input, true);
            assert_eq!(wire.exit().code(), 0, "{}", wire.as_str());
            let bytes = fs::read(out.join("audit.json")).unwrap();
            let audit = Tree::parse(&bytes).unwrap();
            let actual = audit.get("dataset_scope").and_then(Tree::as_str);
            assert_eq!(actual, Some(scope));
            let auth = audit.get("authorization").unwrap().to_canonical().unwrap();
            NoAuthorization::parse_json(auth.as_str()).unwrap();
            assert!(out.join("REPORT.md").is_file());
            assert!(out.join("manifest.b3").is_file());
        }
    }

    fn decode_cache_request(fields: &str) -> crate::dispatch::WireEnvelope {
        let dir = unique_cli_scratch_dir();
        fs::create_dir_all(&dir).unwrap();
        let cache = dir.join("decode.json");
        let samples = (1..=8)
            .map(|x| format!(r#"{{"clip_id":"c{x}","latent":[{x}],"target":{x}}}"#))
            .collect::<Vec<_>>()
            .join(",");
        let body = format!(r#"{{"samples":[{samples}]{fields}}}"#);
        fs::write(&cache, body).unwrap();
        probe_latent_request(vec![
            ("model", Tree::Str("nexar-1b".to_owned())),
            ("mode", Tree::Str("decode".to_owned())),
            ("cache", Tree::Str(cache.to_str().unwrap().to_owned())),
        ])
    }

    fn assert_decode_report(wire: &crate::dispatch::WireEnvelope) {
        assert_eq!(wire.exit().code(), 0, "{}", wire.as_str());
        let result = wire.tree().get("result").unwrap();
        for flag in [
            "execution_authorized",
            "hardware_safety_signoff",
            "sim_to_real_certified",
        ] {
            assert_eq!(result.get(flag), Some(&Tree::Bool(false)));
        }
        let reports = result.get("reports").and_then(Tree::as_array).unwrap();
        let [report] = reports else {
            panic!("expected one report: {}", wire.as_str());
        };
        assert_eq!(report.get("train_clips").and_then(Tree::as_int53), Some(6));
        assert_eq!(report.get("test_clips").and_then(Tree::as_int53), Some(2));
        let score = report.get("held_out_r2").and_then(Tree::as_f64).unwrap();
        assert!(score > 0.99, "{}", wire.as_str());
    }

    #[test]
    fn audit_export_carries_decode_output_and_inline_rows_to_both_reports() {
        let decode = decode_cache_request("");
        assert_decode_report(&decode);
        let result = decode.tree().get("result").unwrap();
        let reports = result.get("reports").unwrap();
        let expected = &reports.as_array().unwrap()[0];
        let rows = reports.to_canonical().unwrap();
        let inline = format!(r#"{{"probe_reports":{}}}"#, rows.as_str());
        let bare = format!(r#"{{"reports":{}}}"#, rows.as_str());
        for (audit, file) in [
            ("{}", Some(decode.as_str())),
            ("{}", Some(bare.as_str())),
            (inline.as_str(), None),
        ] {
            let (wire, out) = audit_with_probe(audit, false, file);
            assert_eq!(wire.exit().code(), 0, "{}", wire.as_str());
            let data = Tree::parse(&fs::read(out.join("audit.json")).unwrap()).unwrap();
            let matrix = data
                .get("latent_decodability_matrix")
                .unwrap()
                .as_array()
                .unwrap();
            let [row] = matrix else {
                panic!("expected one exported probe row");
            };
            for field in ["layer", "variable", "unit", "train_clips", "test_clips"] {
                assert_eq!(row.get(field), expected.get(field), "{field}");
            }
            for field in [
                "held_out_r2",
                "held_out_rmse",
                "shuffled_control_r2",
                "best_alpha",
            ] {
                let got = row.get(field).and_then(Tree::as_f64).unwrap();
                let want = expected.get(field).and_then(Tree::as_f64).unwrap();
                assert!((got - want).abs() <= 5.01e-7, "{field}: {got} vs {want}");
            }
            assert!(row.get("weights").is_none());
            let md = fs::read_to_string(out.join("REPORT.md")).unwrap();
            assert!(md.contains("## Latent Physics Decodability"));
            let r2 = expected.get("held_out_r2").and_then(Tree::as_f64).unwrap();
            assert!(md.contains(&format!("{r2:.4}")));
        }
    }

    #[test]
    fn audit_export_refuses_ambiguous_or_unrelated_probe_sources_before_writing() {
        let refused = decode_cache_request(r#","timing_spec":{}"#);
        assert_eq!(refused.refusal_code(), Some("FROB-REF-512"));
        let (unrelated, _) = audit_request("{}", false);
        assert_eq!(unrelated.exit().code(), 0);
        for (audit, probe) in [
            ("{}", refused.as_str()),
            ("{}", unrelated.as_str()),
            ("{}", r#"{"result":{"reports":[]}}"#),
            ("{}", r#"{"model":"other","reports":[]}"#),
            ("{}", r#"{"mode":"causal","reports":[]}"#),
            ("{}", r#"{"dataset_scope":"private:other","reports":[]}"#),
            ("{}", r#"{"execution_authorized":true,"reports":[]}"#),
            ("{}", r#"{"reports":[{"layer":"tap","variable":"v"}]}"#),
            (r#"{"probe_reports":[]}"#, r#"{"reports":[]}"#),
        ] {
            let (wire, out) = audit_with_probe(audit, false, Some(probe));
            assert_eq!(
                wire.refusal_code(),
                Some("FROB-REF-512"),
                "{}",
                wire.as_str()
            );
            assert!(!out.try_exists().unwrap());
        }
        for flag in ["contains_raw_frames", "contains_derived_tensors"] {
            let probe = format!(r#"{{"{flag}":true,"reports":[]}}"#);
            let (wire, out) =
                audit_with_probe(r#"{"dataset_scope":"private:demo"}"#, true, Some(&probe));
            assert_eq!(wire.refusal_code(), Some("FROB-REF-518"));
            assert!(!out.try_exists().unwrap());
        }
        for audit in [
            r#"{"probe_reports":null}"#,
            r#"{"probe_reports":[null]}"#,
            r#"{"probe_reports":[{"layer":"tap","variable":"v","train_clips":-1}]}"#,
        ] {
            assert_audit_refused(audit, false, "FROB-REF-512");
        }
    }

    #[test]
    fn decode_cache_requires_a_rate_in_declared_label_timing() {
        assert_decode_report(&decode_cache_request(""));
        let timed = |rate: &str| {
            decode_cache_request(&format!(
                r#","timing_spec":{{"timing":"window-mean","interpolation":"linear"{rate}}}"#
            ))
        };
        assert_decode_report(&timed(r#","source_rate_hz":2.5"#));
        for rate in [
            "",
            r#","source_rate_hz":null"#,
            r#","source_rate_hz":"1""#,
            r#","source_rate_hz":0"#,
            r#","source_rate_hz":-1"#,
        ] {
            let wire = timed(rate);
            let text = wire.as_str();
            assert_eq!(wire.refusal_code(), Some("FROB-REF-512"), "{text}");
            assert!(text.contains("source_rate_hz"), "{text}");
        }
    }

    #[test]
    fn decode_cache_requires_a_boolean_temporal_control() {
        // The two backends from the Nexar launch audit. A context backend
        // has identical predictions at both strides and after shuffling.
        let probe = |temporal: bool, requirement: &str| {
            let (stride, shuffled) = if temporal {
                ("[8,16,24,32]", "[10,10,10,10]")
            } else {
                ("[4,8,12,16]", "[4,8,12,16]")
            };
            decode_cache_request(&format!(
                r#","temporal_metamorphic":{{
                    "val_true":[5,10,15,20],"val_pred_w1":[5,10,15,20],
                    "test_true":[4,8,12,16],"test_pred_w1":[4,8,12,16],
                    "test_pred_w2":{stride},"test_pred_w_sh":{shuffled}{requirement}
                }}"#
            ))
        };
        let required = r#","require_temporal":true"#;
        assert_decode_report(&probe(true, required));
        assert_decode_report(&probe(false, ""));
        assert_decode_report(&probe(false, r#","require_temporal":false"#));
        let context = probe(false, required);
        assert_eq!(context.refusal_code(), Some("FROB-REF-512"));
        assert!(context.as_str().contains("scene-context"));
        for (temporal, raw) in [(false, r#""true""#), (false, "1"), (true, "null")] {
            let wire = probe(temporal, &format!(r#","require_temporal":{raw}"#));
            let text = wire.as_str();
            assert_eq!(wire.refusal_code(), Some("FROB-REF-512"), "{text}");
            assert!(text.contains("require_temporal"), "{text}");
        }
    }

    #[test]
    fn domain_gap_cache_preserves_the_requested_reference_test() {
        let probe = |split: Option<&str>| {
            let dir = unique_cli_scratch_dir();
            fs::create_dir_all(&dir).unwrap();
            let cache = dir.join("domain_gap.json");
            let field = split
                .map(|rows| format!(r#","real_ref_split":{rows}"#))
                .unwrap_or_default();
            let body = format!(
                r#"{{
                    "real_latents":[[0,0],[0,0],[0,0],[0,0]],
                    "render_latents":[[0.1,0],[0.1,0],[0.1,0],[0.1,0]],
                    "bandwidth_h":1{field}
                }}"#
            );
            fs::write(&cache, body).unwrap();
            probe_latent_request(vec![
                ("model", Tree::Str("nexar-1b".to_owned())),
                ("mode", Tree::Str("domain-gap".to_owned())),
                ("cache", Tree::Str(cache.to_str().unwrap().to_owned())),
            ])
        };
        for short in ["[]", "[[0,0]]"] {
            let wire = probe(Some(short));
            assert_eq!(
                wire.refusal_code(),
                Some("FROB-REF-512"),
                "{}",
                wire.as_str()
            );
        }
        // The shift is 2(1 - exp(-0.005)), over a reference floor of 1e-6
        // for identical real rows or over the same shift in the last case.
        for (split, passed, ratio) in [
            (None, true, None),
            (Some("null"), true, None),
            (Some("[[0,0],[0,0]]"), false, Some(9_975.041_614_635_36)),
            (Some("[[0.1,0],[0.1,0]]"), true, Some(1.0)),
        ] {
            let wire = probe(split);
            assert_eq!(wire.exit().code(), 0, "{}", wire.as_str());
            let result = wire.tree().get("result").unwrap();
            for flag in [
                "execution_authorized",
                "hardware_safety_signoff",
                "sim_to_real_certified",
            ] {
                assert_eq!(result.get(flag), Some(&Tree::Bool(false)));
            }
            let gap = result.get("domain_gap").unwrap();
            assert_eq!(gap.get("passed"), Some(&Tree::Bool(passed)));
            if let Some(expected) = ratio {
                let observed = gap.get("equivalence_ratio").and_then(Tree::as_f64).unwrap();
                assert!((observed - expected).abs() < 1e-8, "{}", wire.as_str());
            } else {
                assert!(gap.get("equivalence_ratio").is_none());
            }
        }
    }

    #[test]
    fn frames_npy_rejects_traversal_absolute_and_symlink_parent_dirs() {
        let cache = unique_cli_scratch_dir().join("cache");
        let tensor_bytes = video_tensor(vec![1, 16, 3, 2, 2], frob_worldmodel::NpyDtype::F32)
            .encode_npy()
            .unwrap();

        let outer = unique_cli_scratch_dir();
        let nested = outer.join("nested");
        fs::create_dir_all(&nested).unwrap();
        let outside_npy = outer.join("secret.npy");
        fs::write(&outside_npy, &tensor_bytes).unwrap();

        // Parent traversal `../secret.npy` must be refused.
        let dotdot_clip = nested.join("dotdot.json");
        fs::write(
            &dotdot_clip,
            br#"{"frames_npy":"../secret.npy","frame_axis":1,"fps_num":5,"fps_den":1}"#,
        )
        .unwrap();
        let ans = prepared_request(&dotdot_clip, &cache, "track-a");
        assert_eq!(ans.refusal_code(), Some("FROB-REF-802"), "{}", ans.as_str());

        // Absolute path must be refused.
        let abs_clip = nested.join("abs.json");
        fs::write(
            &abs_clip,
            format!(
                r#"{{"frames_npy":"{}","frame_axis":1,"fps_num":5,"fps_den":1}}"#,
                outside_npy.display()
            ),
        )
        .unwrap();
        let ans = prepared_request(&abs_clip, &cache, "track-a");
        assert_eq!(ans.refusal_code(), Some("FROB-REF-802"), "{}", ans.as_str());

        // Intermediate directory symlink must be refused.
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outer, nested.join("linkdir")).unwrap();
            let link_clip = nested.join("linkdir_clip.json");
            fs::write(
                &link_clip,
                br#"{"frames_npy":"linkdir/secret.npy","frame_axis":1,"fps_num":5,"fps_den":1}"#,
            )
            .unwrap();
            let ans = prepared_request(&link_clip, &cache, "track-a");
            assert_eq!(ans.refusal_code(), Some("FROB-REF-802"), "{}", ans.as_str());
        }
    }

    #[test]
    fn causal_infer_edit_enforces_backend_hint_and_checkpoint_runtime_pinning() {
        let dir = unique_cli_scratch_dir();
        fs::create_dir_all(&dir).unwrap();
        let frames_bytes = video_tensor(vec![1, 2, 3, 2, 2], frob_worldmodel::NpyDtype::F32)
            .encode_npy()
            .unwrap();
        fs::write(dir.join("frames.npy"), &frames_bytes).unwrap();
        let spec_path = dir.join("causal_spec.json");
        fs::write(
            &spec_path,
            br#"{"clip_id":"c0","frames_npy":"frames.npy","edit":{"tap":"encoder.features","mode":"erase","direction":[1.0,0.0,0.0,0.0],"scale":1.0}}"#,
        )
        .unwrap();

        // Live checkpoint with unpinned config.json must fail closed (FROB-REF-511).
        let unpinned = checkpoint("track-a", b"{}", false);
        let ans_unpinned = probe_latent_request(vec![
            ("model", Tree::Str(unpinned.to_str().unwrap().to_owned())),
            ("mode", Tree::Str("causal".to_owned())),
            ("cache", Tree::Str(spec_path.to_str().unwrap().to_owned())),
        ]);
        assert_eq!(
            ans_unpinned.refusal_code(),
            Some("FROB-REF-511"),
            "{}",
            ans_unpinned.as_str()
        );

        // Checkpoint with non-track-a backend_hint must be refused (FROB-REF-512).
        let wrong_hint = checkpoint("synthetic", b"{}", true);
        let ans_hint = probe_latent_request(vec![
            ("model", Tree::Str(wrong_hint.to_str().unwrap().to_owned())),
            ("mode", Tree::Str("causal".to_owned())),
            ("cache", Tree::Str(spec_path.to_str().unwrap().to_owned())),
        ]);
        assert_eq!(
            ans_hint.refusal_code(),
            Some("FROB-REF-512"),
            "{}",
            ans_hint.as_str()
        );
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

fn prepare_infer(req: &ResolvedRequest, _: &HandlerContext<'_>) -> Result<Preflight, HandlerFault> {
    let model_arg = req
        .args
        .get("model")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("model", "missing model"))?;
    let clip_path = req
        .args
        .get("clip")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("clip", "missing clip path"))?
        .to_owned();
    let seed = req
        .args
        .get("seed")
        .and_then(Tree::as_str)
        .map_or(Ok(0), |s| parse_u64_str(s, "seed"))?;
    let backend_name = req
        .args
        .get("backend")
        .and_then(Tree::as_str)
        .unwrap_or("synthetic")
        .to_owned();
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

    match backend_name.as_str() {
        "synthetic" | "track-a" => {}
        "track-b" => return Err(unavailable_mode("backend", "track-b", "synthetic|track-a")),
        other => {
            return Err(bad_arg(
                "backend",
                &format!("unsupported backend `{other}`"),
            ));
        }
    }

    let model = resolve_inference_model(model_arg, &backend_name, pad_policy)?;
    let synthetic = model.worker_model_dir.is_none();
    let tap_layers: Vec<String> = explicit_taps.unwrap_or_else(|| model.default_tap_layers());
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

    // UWM-01 §2: verify every needed release fact BEFORE any worker is started.
    if let Some(ref loaded) = model.loaded {
        loaded
            .manifest
            .release_facts
            .require_for_verb("wm.infer", !tap_layers.is_empty())
            .map_err(wm_fault)?;
    }

    let clip_doc = load_json_tree(&clip_path, "clip")?;
    let raw_bundle_frames = model.loaded.is_some()
        && clip_doc.get("frames_npy").is_some()
        && clip_doc.get("frame_axis").is_none();

    enum PreparedInferPlan {
        TrackARaw {
            cache_dir: PathBuf,
            clip_id: String,
            scope: DatasetScope,
            raw_bytes: Vec<u8>,
            pool_tokens: bool,
            init_mode: String,
            init_seed: u64,
        },
        TrackAClip {
            cache_dir: PathBuf,
            clip: InferenceInput,
            worker_script: PathBuf,
            device: Option<String>,
        },
        Synthetic {
            frames: FrameWindowInput,
        },
    }

    let plan = if backend_name == "track-a" {
        let expected_script_b3 = model
            .loaded
            .as_ref()
            .and_then(|l| l.manifest.release_facts.worker_script_blake3.as_deref());
        let cache_dir = req
            .args
            .get("cache_dir")
            .and_then(Tree::as_str)
            .map(PathBuf::from)
            .unwrap_or_else(|| env::temp_dir().join("frob-wm-cli-cache"));
        if raw_bundle_frames && model.loaded.is_some() {
            if ["frames", "frame_count", "frame_dim"]
                .iter()
                .any(|field| clip_doc.get(field).is_some())
            {
                return Err(bad_arg(
                    "clip",
                    "frames_npy is exclusive with frames, frame_count, and frame_dim",
                ));
            }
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
            let npy_rel = clip_doc
                .get("frames_npy")
                .and_then(Tree::as_str)
                .filter(|name| !name.is_empty())
                .ok_or_else(|| bad_arg("clip", "frames_npy must name a local NPY file"))?;
            let raw_bytes = read_local_npy_under_parent(
                &clip_path,
                npy_rel,
                MAX_ARRAY_BYTES,
                "clip",
                "frames_npy must name a readable local relative regular NPY file within size cap",
            )?;
            let pool_tokens = clip_doc
                .get("pool_tokens")
                .and_then(Tree::as_bool)
                .unwrap_or(true);
            let init_mode = match clip_doc.get("init_mode") {
                None | Some(Tree::Null) => "pretrained".to_owned(),
                Some(v) => v
                    .as_str()
                    .ok_or_else(|| {
                        wm_fault(WorldModelError::ManifestCorrupt {
                            detail: "clip `init_mode` must be `pretrained` or `random`".to_owned(),
                        })
                    })?
                    .to_owned(),
            };
            let init_seed = match clip_doc.get("init_seed") {
                None | Some(Tree::Null) => 0u64,
                Some(v) => {
                    if let Some(s) = v.as_str() {
                        parse_u64_str(s, "clip")?
                    } else {
                        v.as_int53()
                            .and_then(|n| u64::try_from(n).ok())
                            .ok_or_else(|| bad_arg("clip", "invalid `init_seed`"))?
                    }
                }
            };
            PreparedInferPlan::TrackARaw {
                cache_dir,
                clip_id,
                scope,
                raw_bytes,
                pool_tokens,
                init_mode,
                init_seed,
            }
        } else {
            let clip = inference_input(&clip_path, &clip_doc, &model, &backend_name)?;
            let worker_script = resolve_worker_script(expected_script_b3)?;
            let device = if !synthetic {
                Some(resolve_worker_device()?)
            } else {
                None
            };
            PreparedInferPlan::TrackAClip {
                cache_dir,
                clip,
                worker_script,
                device,
            }
        }
    } else {
        let clip = inference_input(&clip_path, &clip_doc, &model, &backend_name)?;
        let InferenceInput::Frames(frames) = clip else {
            return Err(bad_arg(
                "backend",
                "prepared NPY tensor inputs require track-a",
            ));
        };
        PreparedInferPlan::Synthetic { frames }
    };

    Ok(Preflight::Prepared(Box::new(move |cx, _, _, _| {
        cx.checkpoint()
            .map_err(|e| HandlerFault::Unmapped(e.to_string()))?;
        let mut cache_warning = None;
        let (output, taps) = match plan {
            PreparedInferPlan::TrackARaw {
                cache_dir,
                clip_id,
                scope,
                raw_bytes,
                pool_tokens,
                init_mode,
                init_seed,
            } => {
                let loaded = model
                    .loaded
                    .as_ref()
                    .ok_or_else(|| HandlerFault::Unmapped("missing loaded bundle".to_owned()))?;
                let expected_script_b3 = loaded
                    .manifest
                    .release_facts
                    .worker_script_blake3
                    .as_deref();
                let scratch_dir = unique_cli_scratch_dir();
                let cfg = build_track_a_subprocess_config(
                    model.worker_model_dir.as_deref(),
                    expected_script_b3,
                    model.latent_dim,
                    model.model_weight_id.clone(),
                    model.spec.clone(),
                    scratch_dir,
                    None,
                )?;
                let worker = SubprocessWorldModel::new(cfg, cache_dir).map_err(wm_fault)?;
                let (out, taps_opt, _measured) = worker
                    .infer_raw_npy_window_with_init(
                        &loaded.manifest,
                        &loaded.mark(),
                        &clip_id,
                        &scope,
                        &raw_bytes,
                        &tap_layers,
                        seed,
                        pool_tokens,
                        &init_mode,
                        init_seed,
                    )
                    .map_err(wm_fault)?;
                cache_warning = worker.take_cache_corruption();
                (out, taps_opt)
            }
            PreparedInferPlan::TrackAClip {
                cache_dir,
                clip,
                worker_script,
                device,
            } => {
                let scratch_dir = unique_cli_scratch_dir();
                let mut args = inference_worker_args(&worker_script, &model);
                if let Some(dev) = device {
                    args.extend(["--device".to_owned(), dev]);
                }
                let use_serve = model
                    .loaded
                    .as_ref()
                    .is_some_and(|l| l.manifest.release_facts.worker_script_blake3.is_some());
                if use_serve {
                    args.push("--serve".to_owned());
                }
                let (program, args) = resolve_worker_invocation(!synthetic, args);
                let cfg = SubprocessWorkerConfig {
                    program,
                    args,
                    model_weight_id: model.model_weight_id.clone(),
                    window_spec: model.spec.clone(),
                    scratch_dir,
                    watchdog_timeout_ms: if synthetic { 15_000 } else { 300_000 },
                    verify_d2_tolerance: Some(1e-5),
                };
                let worker = SubprocessWorldModel::new(cfg, cache_dir).map_err(wm_fault)?;
                if use_serve && let Some(ref loaded) = model.loaded {
                    let cached = match &clip {
                        InferenceInput::Frames(frames) => worker
                            .has_cached_window(frames, &tap_layers, seed)
                            .map_err(wm_fault)?,
                        InferenceInput::Prepared(_) => false,
                    };
                    if !cached {
                        let desc = worker.describe().map_err(wm_fault)?;
                        let _ =
                            verify_describe_handshake(&loaded.manifest, &desc).map_err(wm_fault)?;
                    }
                }
                let result = match &clip {
                    InferenceInput::Frames(frames) => {
                        worker.infer_window(frames, &tap_layers, seed)
                    }
                    InferenceInput::Prepared(tensor) => {
                        worker.infer_prepared_window(tensor, &tap_layers, seed)
                    }
                }
                .map_err(wm_fault)?;
                cache_warning = worker.take_cache_corruption();
                result
            }
            PreparedInferPlan::Synthetic { frames } => {
                let backend = SyntheticMockWorldModel::new(model.spec.clone(), model.latent_dim);
                backend
                    .infer_window(&frames, &tap_layers, seed)
                    .map_err(wm_fault)?
            }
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
            ("backend", Tree::Str(backend_name)),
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
        let mut reply = completed_envelope("wm.infer", &body, det_class)?;
        if let Some((key, reason)) = cache_warning {
            let warning = Warning::new("cache-corrupt", &format!("key={key} {reason}"))
                .map_err(|e| HandlerFault::Unmapped(e.to_string()))?;
            reply = reply.with_warning(warning);
        }
        Ok(reply)
    })))
}

fn prepare_audit_physics(
    req: &ResolvedRequest,
    _: &HandlerContext<'_>,
) -> Result<Preflight, HandlerFault> {
    let model = req
        .args
        .get("model")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("model", "missing model"))?
        .to_owned();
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

    enum AuditInput {
        Trajectories(Vec<(String, Vec<TrajectoryPoint>, VehicleKinematics, f64)>),
        Suite(Vec<frob_worldmodel::StressScenario>),
    }

    let input = if Path::new(clips_path)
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
        let mut parsed = Vec::with_capacity(traj_arr.len());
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
            let vehicle = parse_vehicle_profile(item.get("vehicle_profile"), "clips")?;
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
            parsed.push((id, pts, vehicle, item_mu));
        }
        AuditInput::Trajectories(parsed)
    } else {
        let mut scenarios = load_scenario_suite(clips_path).map_err(wm_fault)?;
        if let Some(mu) = mu_override {
            for s in &mut scenarios {
                s.mu = mu;
            }
        }
        AuditInput::Suite(scenarios)
    };

    Ok(Preflight::Prepared(Box::new(move |cx, _, _, _| {
        cx.checkpoint()
            .map_err(|e| HandlerFault::Unmapped(e.to_string()))?;
        let scores: Vec<(String, PhysicsLawfulnessScore)> = match input {
            AuditInput::Trajectories(parsed) => {
                let mut out = Vec::with_capacity(parsed.len());
                for (id, pts, vehicle, item_mu) in parsed {
                    let score =
                        audit_trajectory(&id, &pts, &vehicle, item_mu, STANDARD_GRAVITY_MPS2)
                            .map_err(wm_fault)?;
                    out.push((id, score));
                }
                out
            }
            AuditInput::Suite(scenarios) => {
                let results = evaluate_suite(&scenarios).map_err(wm_fault)?;
                results
                    .into_iter()
                    .map(|r| (r.scenario.id, r.score))
                    .collect()
            }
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
            ("model", Tree::Str(model)),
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
    })))
}

fn parse_f64_3d(node: &Tree, field: &str) -> Result<Vec<Vec<Vec<f64>>>, HandlerFault> {
    let outer = node
        .get(field)
        .and_then(Tree::as_array)
        .ok_or_else(|| bad_arg(field, &format!("missing 3D `{field}` array")))?;
    let mut out = Vec::with_capacity(outer.len());
    for sample in outer {
        let toks = sample
            .as_array()
            .ok_or_else(|| bad_arg(field, "expected 3D number array"))?;
        let mut s_rows = Vec::with_capacity(toks.len());
        for tok in toks {
            let vals = tok
                .as_array()
                .ok_or_else(|| bad_arg(field, "expected 3D number array"))?;
            let mut row = Vec::with_capacity(vals.len());
            for v in vals {
                row.push(
                    v.as_f64()
                        .filter(|x| x.is_finite())
                        .ok_or_else(|| bad_arg(field, "expected finite number"))?,
                );
            }
            s_rows.push(row);
        }
        out.push(s_rows);
    }
    Ok(out)
}

fn load_latents_from_file(path_str: &str, param: &str) -> Result<Vec<Vec<f64>>, HandlerFault> {
    let bytes = read_bounded_regular(Path::new(path_str), MAX_ARRAY_BYTES, param)?;
    if bytes.starts_with(b"\x93NUMPY") {
        let arr = NpyArray::decode_npy(&bytes).map_err(wm_fault)?;
        if arr.shape.len() != 2 || arr.shape[0] == 0 || arr.shape[1] == 0 {
            return Err(bad_arg(
                param,
                "expected rank-2 non-empty .npy matrix [n_samples, latent_dim]",
            ));
        }
        if arr.data.iter().any(|v| !v.is_finite()) {
            return Err(bad_arg(param, "non-finite value in .npy latent matrix"));
        }
        let d = arr.shape[1];
        return Ok(arr.data.chunks_exact(d).map(|c| c.to_vec()).collect());
    }
    let tree = Tree::parse(&bytes)
        .map_err(|e| bad_arg(param, &format!("invalid JSON `{path_str}`: {}", e.message)))?;
    let extract_rows = |arr: &[Tree]| -> Result<Vec<Vec<f64>>, HandlerFault> {
        let mut rows = Vec::with_capacity(arr.len());
        for item in arr {
            let vals = item
                .as_array()
                .ok_or_else(|| bad_arg(param, "expected 2D number array of latents"))?;
            let mut row = Vec::with_capacity(vals.len());
            for v in vals {
                row.push(
                    v.as_f64()
                        .filter(|x| x.is_finite())
                        .ok_or_else(|| bad_arg(param, "expected finite latent value"))?,
                );
            }
            rows.push(row);
        }
        Ok(rows)
    };
    if let Some(arr) = tree.as_array() {
        return extract_rows(arr);
    }
    for key in ["latents", "real_latents", "render_latents"] {
        if let Some(arr) = tree.get(key).and_then(Tree::as_array) {
            return extract_rows(arr);
        }
    }
    if let Some(samples) = tree.get("samples").and_then(Tree::as_array) {
        let mut rows = Vec::with_capacity(samples.len());
        for s in samples {
            let vals = s
                .get("latent")
                .and_then(Tree::as_array)
                .ok_or_else(|| bad_arg(param, "sample missing `latent` array"))?;
            let mut row = Vec::with_capacity(vals.len());
            for v in vals {
                row.push(
                    v.as_f64()
                        .filter(|x| x.is_finite())
                        .ok_or_else(|| bad_arg(param, "expected finite latent value"))?,
                );
            }
            rows.push(row);
        }
        return Ok(rows);
    }
    Err(bad_arg(
        param,
        "expected .npy matrix or JSON with 2D `latents` / `samples[*].latent`",
    ))
}

fn deterministic_unit_vector(dim: usize, seed: u64) -> Vec<f64> {
    let mut state = seed ^ 0x4652_4F42_4341_5553;
    let mut next_u64 = || -> u64 {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    };
    let mut v = Vec::with_capacity(dim);
    let mut norm_sq = 0.0_f64;
    for _ in 0..dim {
        let u1 = ((next_u64() >> 11) as f64 / ((1u64 << 53) as f64)).max(1e-12);
        let u2 = (next_u64() >> 11) as f64 / ((1u64 << 53) as f64);
        let g = (-2.0 * u1.ln()).sqrt() * (std::f64::consts::TAU * u2).cos();
        norm_sq += g * g;
        v.push(g);
    }
    let norm = norm_sq.sqrt();
    if norm <= 1e-15 {
        if let Some(first) = v.first_mut() {
            *first = 1.0;
        }
        return v;
    }
    for x in &mut v {
        *x /= norm;
    }
    v
}

fn probe_report_to_tree(rep: LatentProbeReport) -> Result<Tree, HandlerFault> {
    Ok(object([
        ("layer", Tree::Str(rep.layer_name)),
        ("variable", Tree::Str(rep.variable_name)),
        ("unit", Tree::Str(rep.unit)),
        ("held_out_r2", num_f64(rep.held_out_r2)?),
        ("held_out_rmse", num_f64(rep.held_out_rmse)?),
        ("shuffled_control_r2", num_f64(rep.shuffled_control_r2)?),
        ("best_alpha", num_f64(rep.best_alpha)?),
        ("train_clips", Tree::Num(rep.train_clips.to_string())),
        ("test_clips", Tree::Num(rep.test_clips.to_string())),
    ]))
}

fn parse_grouped_probe_samples(
    items: &[Tree],
    split_key: GroupSplitKey,
    target_name: Option<&str>,
    allow_scalar_fallback: bool,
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
        let target_node = target_name
            .and_then(|tname| item.get("targets").and_then(|tmap| tmap.get(tname)))
            .or_else(|| {
                if allow_scalar_fallback {
                    item.get("target")
                } else {
                    None
                }
            });
        let target = target_node
            .and_then(Tree::as_f64)
            .filter(|v| v.is_finite())
            .ok_or_else(|| {
                if !allow_scalar_fallback {
                    bad_arg(
                        "cache",
                        &format!(
                            "multi-target decode requires finite sample.targets.{}",
                            target_name.unwrap_or("target")
                        ),
                    )
                } else {
                    bad_arg("cache", "sample missing finite `target`")
                }
            })?;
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

fn probe_protocol(
    req: &ResolvedRequest,
) -> Result<Option<frob_worldmodel::FrozenProbeProtocol>, HandlerFault> {
    req.args
        .get("protocol")
        .and_then(Tree::as_str)
        .map(|path| {
            let bytes = read_bounded_regular(Path::new(path), MAX_MANIFEST_BYTES, "protocol")?;
            parse_frozen_probe_protocol(&bytes).map_err(wm_fault)
        })
        .transpose()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CausalMethod {
    Both,
    Leace,
    Interchange,
    Live(LatentEditMode),
}

/// Resolve the experiment and its input files once, before reserving a run.
struct CausalSelection {
    method: CausalMethod,
    tap: Option<String>,
    controls: usize,
    deltas: Vec<f64>,
    probe: Option<Tree>,
    protocol: Option<frob_worldmodel::FrozenProbeProtocol>,
}

impl CausalSelection {
    fn prepare(
        req: &ResolvedRequest,
        doc: &Tree,
        manifest: Option<&frob_worldmodel::WorldModelManifest>,
    ) -> Result<Self, HandlerFault> {
        let probe = req
            .args
            .get("probe")
            .and_then(Tree::as_str)
            .map(|p| load_json_tree(p, "probe"))
            .transpose()?;
        let edit = doc.get("edit");
        let mut tap: Option<&str> = None;
        for node in [
            req.args.get("tap"),
            edit.and_then(|e| e.get("tap")),
            doc.get("tap"),
            probe.as_ref().and_then(|p| p.get("layer")),
        ]
        .into_iter()
        .flatten()
        {
            let name = node
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| bad_arg("tap", "expected a nonempty causal tap name"))?;
            if let Some(man) = manifest
                && (!man.release_facts.write_taps.is_empty()
                    || !man.release_facts.sources.is_empty())
                && !man.release_facts.write_taps.iter().any(|t| t == name)
            {
                return Err(wm_fault(WorldModelError::ManifestCorrupt {
                    detail: format!(
                        "pointer=/manifest/taps.write observed=`{name}`: requested causal tap is not a declared write tap"
                    ),
                }));
            }
            if tap.is_some_and(|t| t != name) {
                return Err(bad_arg(
                    "tap",
                    "the requested tap, cache and fitted probe layer must agree",
                ));
            }
            tap = Some(name);
        }
        let raw = req.args.get("methods").and_then(Tree::as_str);
        let method = if doc.get("frames_npy").is_some() {
            if doc
                .get("frames_npy")
                .and_then(Tree::as_str)
                .is_none_or(str::is_empty)
            {
                return Err(bad_arg("cache", "frames_npy must be a nonempty path"));
            }
            if tap.is_none() {
                return Err(bad_arg("tap", "live causal inference requires a write tap"));
            }
            let declared = edit
                .and_then(|e| e.get("mode"))
                .map(|m| {
                    m.as_str()
                        .ok_or_else(|| bad_arg("cache", "edit.mode must be a string"))
                })
                .transpose()?;
            if let (Some(cli), Some(stored)) = (raw, declared)
                && cli.trim() != stored
            {
                return Err(bad_arg(
                    "methods",
                    "requested live edit disagrees with cache edit.mode",
                ));
            }
            let name = raw.map(str::trim).or(declared).unwrap_or("erase");
            CausalMethod::Live(LatentEditMode::parse(name).map_err(|_| {
                bad_arg(
                    "methods",
                    "choose exactly one live edit: add, erase or affine",
                )
            })?)
        } else {
            let mut names = raw.unwrap_or("leace,interchange").split(',').map(str::trim);
            match (names.next(), names.next(), names.next()) {
                (Some("leace"), None, None) => CausalMethod::Leace,
                (Some("interchange"), None, None) => CausalMethod::Interchange,
                (Some("leace"), Some("interchange"), None)
                | (Some("interchange"), Some("leace"), None) => CausalMethod::Both,
                _ => {
                    return Err(bad_arg(
                        "methods",
                        "choose leace, interchange or both once each",
                    ));
                }
            }
        };
        let (default, limit) = match method {
            CausalMethod::Live(_) => (0, 16),
            CausalMethod::Interchange => (0, 0),
            CausalMethod::Both | CausalMethod::Leace => (1, 256),
        };
        let controls = match req
            .args
            .get("random_controls")
            .or_else(|| doc.get("random_controls"))
        {
            None | Some(Tree::Null) => default,
            Some(value) => value
                .as_int53()
                .and_then(|v| usize::try_from(v).ok())
                .filter(|n| *n <= limit)
                .ok_or_else(|| {
                    bad_arg(
                        "random_controls",
                        &format!("selected method accepts 0..={limit} control draws"),
                    )
                })?,
        };
        if matches!(method, CausalMethod::Leace | CausalMethod::Both)
            && let Some(row) = doc
                .get("latents")
                .and_then(Tree::as_array)
                .and_then(|rows| rows.first())
                .and_then(Tree::as_array)
        {
            check_leace_width(row.len()).map_err(wm_fault)?;
        }
        let deltas = if matches!(method, CausalMethod::Interchange | CausalMethod::Both) {
            let values = match doc.get("deltas") {
                None | Some(Tree::Null) => vec![-2.0, -1.0, 0.0, 1.0, 2.0],
                Some(_) => parse_f64_1d(doc, "deltas")?,
            };
            dose_moments(&values).map_err(|error| match error {
                WorldModelError::ProbeInput { detail } => bad_arg("deltas", &detail),
                other => wm_fault(other),
            })?;
            values
        } else {
            Vec::new()
        };
        Ok(Self {
            method,
            tap: tap.map(str::to_owned),
            controls,
            deltas,
            probe,
            protocol: probe_protocol(req)?,
        })
    }

    fn finish(
        &self,
        model: &str,
        mut fields: Vec<(&'static str, Tree)>,
    ) -> Result<Envelope, HandlerFault> {
        fields.push(("random_controls_run", Tree::Num(self.controls.to_string())));
        if let Some(tap) = &self.tap {
            fields.push(("tap", Tree::Str(tap.clone())));
        }
        if let Some(protocol) = &self.protocol {
            fields.push(("pilot_id", Tree::Str(protocol.pilot_id.clone())));
            fields.push((
                "protocol_blake3",
                Tree::Str(protocol.protocol_blake3.clone()),
            ));
        }
        let body = object([
            ("model", Tree::Str(model.to_owned())),
            ("mode", Tree::Str("causal".to_owned())),
            ("reports", Tree::Arr(Vec::new())),
            (
                "causal",
                Tree::Obj(
                    fields
                        .into_iter()
                        .map(|(name, value)| (name.to_owned(), value))
                        .collect(),
                ),
            ),
            ("execution_authorized", Tree::Bool(false)),
            ("hardware_safety_signoff", Tree::Bool(false)),
            ("sim_to_real_certified", Tree::Bool(false)),
        ]);
        let class = match self.method {
            CausalMethod::Live(_) => DetClass::D2PerBackend,
            _ => DetClass::D0Exact,
        };
        completed_envelope("wm.probe-latent", &body, class)
    }
}

fn leace_fields(rep: &LeaceReport) -> Result<Vec<(&'static str, Tree)>, HandlerFault> {
    Ok(vec![
        ("r2_before", num_f64(rep.r2_before)?),
        ("r2_after_leace", num_f64(rep.r2_after_leace)?),
        ("post_erasure_max_cov", num_f64(rep.post_erasure_max_cov)?),
        (
            "r2_after_random_control",
            num_f64(rep.r2_after_random_control)?,
        ),
        (
            "causal_specificity_gap",
            num_f64(rep.causal_specificity_gap)?,
        ),
        ("relative_distortion", num_f64(rep.relative_distortion)?),
    ])
}

fn prepare_probe_latent(
    req: &ResolvedRequest,
    _: &HandlerContext<'_>,
) -> Result<Preflight, HandlerFault> {
    let model = req
        .args
        .get("model")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("model", "missing model"))?
        .to_owned();
    let mode = req
        .args
        .get("mode")
        .and_then(Tree::as_str)
        .unwrap_or("decode")
        .to_owned();
    if !matches!(mode.as_str(), "decode" | "causal" | "domain-gap") {
        return Err(bad_arg("mode", "expected decode, causal, or domain-gap"));
    }
    let cache_path_opt = req
        .args
        .get("cache")
        .and_then(Tree::as_str)
        .map(str::to_owned);
    let doc_opt = match cache_path_opt.as_deref() {
        Some(path) => Some(load_json_tree(path, "cache")?),
        None => None,
    };

    // When `model` points to a bundle directory with a sectioned `model_manifest.toml`,
    // enforce UWM-01 §2 / UWM-02 release-fact pre-flight checks BEFORE running the probe.
    let loaded_manifest = {
        let man_path = Path::new(&model).join("model_manifest.toml");
        if Path::new(&model).is_dir() && fs::symlink_metadata(&man_path).is_ok() {
            let bytes =
                read_bounded_regular(&man_path, MAX_MANIFEST_BYTES, "model").map_err(|_| {
                    wm_fault(WorldModelError::ManifestCorrupt {
                        detail:
                            "model_manifest.toml must be a regular non-symlink file within size cap"
                                .to_owned(),
                    })
                })?;
            Some(parse_world_model_manifest_toml(&bytes).map_err(wm_fault)?)
        } else {
            None
        }
    };
    let controls_list: Vec<String> = req
        .args
        .get("controls")
        .and_then(Tree::as_str)
        .map(|c| {
            c.split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    for ctrl in &controls_list {
        if !matches!(
            ctrl.as_str(),
            "random-init" | "baselines" | "metamorphic" | "shuffle" | "yaw-t1"
        ) {
            return Err(bad_arg(
                "controls",
                &format!(
                    "unsupported control `{ctrl}`; expected random-init|baselines|metamorphic|shuffle|yaw-t1"
                ),
            ));
        }
    }
    let want_random_init = controls_list.iter().any(|c| c == "random-init");
    if let Some(ref man) = loaded_manifest
        && !man.release_facts.sources.is_empty()
    {
        match mode.as_str() {
            "causal" => man
                .release_facts
                .require_for_verb("wm.probe-latent:causal", true)
                .map_err(wm_fault)?,
            "decode" => {
                let verb_key = if want_random_init {
                    "wm.probe-latent:random-init"
                } else {
                    "wm.probe-latent"
                };
                man.release_facts
                    .require_for_verb(verb_key, true)
                    .map_err(wm_fault)?;
            }
            "domain-gap" => man
                .release_facts
                .require_for_verb("wm.probe-latent", true)
                .map_err(wm_fault)?,
            _ => {}
        }
    }
    let mut causal = None;
    match mode.as_str() {
        "causal" => {
            let doc = doc_opt
                .as_ref()
                .ok_or_else(|| bad_arg("cache", "missing causal probe dataset path"))?;
            causal = Some(CausalSelection::prepare(
                req,
                doc,
                loaded_manifest.as_ref(),
            )?);
        }
        "domain-gap" => {
            let real_arg = req.args.get("real").and_then(Tree::as_str);
            let render_arg = req.args.get("render").and_then(Tree::as_str);
            match (real_arg, render_arg) {
                (Some(_), None) | (None, Some(_)) => {
                    return Err(bad_arg(
                        "real",
                        "domain-gap requires both `--real` and `--render` when either is provided",
                    ));
                }
                (None, None) if doc_opt.is_none() => {
                    return Err(bad_arg(
                        "cache",
                        "domain-gap requires either `--real` + `--render` or `--cache`",
                    ));
                }
                _ => {}
            }
        }
        "decode" => {
            if doc_opt.is_none() {
                return Err(bad_arg("cache", "missing probe dataset path"));
            }
            if let Some(raw_sb) = req.args.get("split_by").and_then(Tree::as_str) {
                GroupSplitKey::parse(raw_sb).map_err(wm_fault)?;
            }
        }
        _ => unreachable!(),
    }

    Ok(Preflight::Prepared(Box::new(move |cx, req, _, _| {
        run_probe_latent(
            cx,
            req,
            &model,
            &mode,
            cache_path_opt.as_deref(),
            doc_opt,
            loaded_manifest,
            want_random_init,
            causal,
        )
    })))
}

#[allow(clippy::too_many_arguments)]
fn run_probe_latent(
    cx: &DispatchCx,
    req: &ResolvedRequest,
    model: &str,
    mode: &str,
    cache_path_opt: Option<&str>,
    doc_opt: Option<Tree>,
    loaded_manifest: Option<frob_worldmodel::WorldModelManifest>,
    want_random_init: bool,
    causal: Option<CausalSelection>,
) -> Result<Envelope, HandlerFault> {
    cx.checkpoint()
        .map_err(|e| HandlerFault::Unmapped(e.to_string()))?;

    if let Some(selection) = causal {
        let cache_path =
            cache_path_opt.ok_or_else(|| bad_arg("cache", "missing causal probe dataset path"))?;
        let doc = doc_opt
            .as_ref()
            .ok_or_else(|| bad_arg("cache", "missing causal probe dataset path"))?;
        let probe_doc = selection.probe.as_ref();

        // Path 1: Live Track-A `--serve` `infer-edit` causal intervention when `frames_npy` is given.
        if let CausalMethod::Live(edit_mode) = selection.method {
            let npy_rel = doc
                .get("frames_npy")
                .and_then(Tree::as_str)
                .ok_or_else(|| bad_arg("cache", "missing frames_npy path"))?;
            if !Path::new(model).is_dir() {
                return Err(bad_arg(
                    "model",
                    "live Track-A causal `infer-edit` requires a verified model bundle directory",
                ));
            }
            let loaded =
                load_and_verify_bundle(model, DEFAULT_ADMITTED_LICENSES).map_err(wm_fault)?;
            if loaded.manifest.backend_hint != "track-a" {
                return Err(wm_fault(WorldModelError::ManifestCorrupt {
                    detail: "manifest backend_hint must be track-a for causal infer-edit"
                        .to_owned(),
                }));
            }
            let worker_model_dir = if is_live_checkpoint_dir(&loaded.bundle_dir) {
                verify_checkpoint_runtime(&loaded)?;
                Some(fs::canonicalize(&loaded.bundle_dir).map_err(|_| {
                    wm_fault(WorldModelError::ManifestCorrupt {
                        detail: "cannot resolve admitted model directory".to_owned(),
                    })
                })?)
            } else {
                None
            };
            let tap_name = selection
                .tap
                .as_deref()
                .ok_or_else(|| {
                    bad_arg(
                        "tap",
                        "live causal `infer-edit` requires `--tap` or `edit.tap`",
                    )
                })?
                .to_owned();
            let edit_node = doc.get("edit");
            let direction = if let Some(en) = edit_node
                && en.get("direction").is_some()
            {
                parse_f64_1d(en, "direction")?
            } else if doc.get("direction").is_some() {
                parse_f64_1d(doc, "direction")?
            } else if let Some(pdoc) = probe_doc {
                if pdoc.get("direction").is_some() {
                    parse_f64_1d(pdoc, "direction")?
                } else if pdoc.get("weights").is_some() {
                    parse_f64_1d(pdoc, "weights")?
                } else {
                    parse_f64_1d(pdoc, "head_weights")?
                }
            } else {
                return Err(bad_arg(
                    "cache",
                    "live causal `infer-edit` requires `edit.direction`, `direction`, or `--probe` weights",
                ));
            };
            if direction.is_empty() {
                return Err(bad_arg(
                    "cache",
                    "live causal `infer-edit` direction vector must be non-empty",
                ));
            }
            let scale = match edit_node {
                Some(en) => opt_finite_f64(en, "scale", 1.0)?,
                None => opt_finite_f64(doc, "scale", 1.0)?,
            };
            let bias = match edit_node {
                Some(en) => opt_finite_f64(en, "bias", 0.0)?,
                None => opt_finite_f64(doc, "bias", 0.0)?,
            };
            let seed = match doc.get("seed") {
                None | Some(Tree::Null) => 7u64,
                Some(node) => node
                    .as_int53()
                    .and_then(|v| u64::try_from(v).ok())
                    .ok_or_else(|| bad_arg("seed", "expected non-negative integer"))?,
            };
            let pool_tokens = doc
                .get("pool_tokens")
                .and_then(Tree::as_bool)
                .unwrap_or(true);
            let clip_id = doc
                .get("clip_id")
                .and_then(Tree::as_str)
                .unwrap_or("causal_clip_0");
            let scope_raw = doc
                .get("dataset_scope")
                .and_then(Tree::as_str)
                .unwrap_or("synthetic");
            let scope = DatasetScope::parse(scope_raw).map_err(wm_fault)?;
            let raw_bytes = read_local_npy_under_parent(
                cache_path,
                npy_rel,
                MAX_ARRAY_BYTES,
                "cache",
                "frames_npy must name a readable local relative regular NPY file within size cap",
            )?;
            let read_taps: Vec<String> = match doc.get("tap_layers").and_then(Tree::as_array) {
                Some(arr) => {
                    let mut out = Vec::with_capacity(arr.len());
                    for item in arr {
                        let s = item.as_str().ok_or_else(|| {
                            bad_arg("cache", "tap_layers entries must be strings")
                        })?;
                        out.push(s.to_owned());
                    }
                    out
                }
                None => Vec::new(),
            };

            let spec = FrameWindowSpec {
                num_frames: loaded.manifest.num_frames,
                fps_num: loaded.manifest.fps_num,
                fps_den: loaded.manifest.fps_den,
                width: loaded.manifest.frame_width,
                height: loaded.manifest.frame_height,
                pad_policy: PadPolicy::RefuseShort,
            };
            let cfg = build_track_a_subprocess_config(
                worker_model_dir.as_deref(),
                loaded
                    .manifest
                    .release_facts
                    .worker_script_blake3
                    .as_deref(),
                loaded.manifest.latent_dim,
                loaded.model_weight_id.clone(),
                spec,
                unique_cli_scratch_dir(),
                None,
            )?;
            let cache_dir = env::temp_dir().join("frob-wm-cli-cache");
            let worker = SubprocessWorldModel::new(cfg, cache_dir).map_err(wm_fault)?;

            let (base_out, _, _) = worker
                .infer_raw_npy_window(
                    &loaded.manifest,
                    &loaded.mark(),
                    clip_id,
                    &scope,
                    &raw_bytes,
                    &read_taps,
                    seed,
                    pool_tokens,
                )
                .map_err(wm_fault)?;
            let edit_spec = LatentEditSpec {
                tap: tap_name.clone(),
                mode: edit_mode,
                direction: direction.clone(),
                scale,
                bias,
            };
            let (edit_out, _, _) = worker
                .infer_edit_raw_npy_window(
                    &loaded.manifest,
                    &loaded.mark(),
                    clip_id,
                    &scope,
                    &raw_bytes,
                    &read_taps,
                    &edit_spec,
                    seed,
                    pool_tokens,
                )
                .map_err(wm_fault)?;

            let base_speed = base_out.speed_mps.unwrap_or(0.0);
            let edit_speed = edit_out.speed_mps.unwrap_or(0.0);
            let delta_speed = edit_speed - base_speed;
            let base_risk = base_out.collision_risk.unwrap_or(0.0);
            let edit_risk = edit_out.collision_risk.unwrap_or(0.0);
            let delta_risk = edit_risk - base_risk;

            let rand_k = selection.controls;
            let dir_norm = scaled_l2_norm(&direction);
            if !dir_norm.is_finite() {
                return Err(wm_fault(WorldModelError::ProbeInput {
                    detail: "causal edit direction norm overflowed finite range".to_owned(),
                }));
            }
            let dir_norm = dir_norm.max(1e-12);
            let mut rand_speed_abs_sum = 0.0_f64;
            let mut rand_risk_abs_sum = 0.0_f64;
            for k in 0..rand_k {
                let mut rdir =
                    deterministic_unit_vector(direction.len(), seed.wrapping_add(k as u64 + 1));
                for x in &mut rdir {
                    *x *= dir_norm;
                }
                let r_spec = LatentEditSpec {
                    tap: tap_name.clone(),
                    mode: edit_mode,
                    direction: rdir,
                    scale,
                    bias,
                };
                let (r_out, _, _) = worker
                    .infer_edit_raw_npy_window(
                        &loaded.manifest,
                        &loaded.mark(),
                        clip_id,
                        &scope,
                        &raw_bytes,
                        &read_taps,
                        &r_spec,
                        seed,
                        pool_tokens,
                    )
                    .map_err(wm_fault)?;
                rand_speed_abs_sum += (r_out.speed_mps.unwrap_or(0.0) - base_speed).abs();
                rand_risk_abs_sum += (r_out.collision_risk.unwrap_or(0.0) - base_risk).abs();
            }
            let rand_speed_mean = if rand_k == 0 {
                0.0
            } else {
                rand_speed_abs_sum / rand_k as f64
            };
            let rand_risk_mean = if rand_k == 0 {
                0.0
            } else {
                rand_risk_abs_sum / rand_k as f64
            };
            let verdict_pass = if rand_k > 0 {
                (delta_speed.abs() > rand_speed_mean && delta_speed.abs() > 1e-6)
                    || (delta_risk.abs() > rand_risk_mean && delta_risk.abs() > 1e-6)
            } else {
                delta_speed.abs() > 1e-6 || delta_risk.abs() > 1e-6
            };
            return selection.finish(
                model,
                vec![
                    (
                        "intervention_kind",
                        Tree::Str("live-track-a-infer-edit".to_owned()),
                    ),
                    ("mode", Tree::Str(edit_mode.as_str().to_owned())),
                    ("scale", num_f64(scale)?),
                    ("bias", num_f64(bias)?),
                    ("baseline_speed_mps", num_f64(base_speed)?),
                    ("edited_speed_mps", num_f64(edit_speed)?),
                    ("delta_speed_mps", num_f64(delta_speed)?),
                    ("baseline_collision_risk", num_f64(base_risk)?),
                    ("edited_collision_risk", num_f64(edit_risk)?),
                    ("delta_collision_risk", num_f64(delta_risk)?),
                    (
                        "random_control_mean_abs_delta_speed",
                        num_f64(rand_speed_mean)?,
                    ),
                    (
                        "random_control_mean_abs_delta_risk",
                        num_f64(rand_risk_mean)?,
                    ),
                    ("causal_verdict_pass", Tree::Bool(verdict_pass)),
                ],
            );
        }

        // Path 2: Offline LEACE erasure + linear head dose-response sweep.
        let latents = parse_f64_2d(doc, "latents")?;
        let targets = parse_f64_1d(doc, "targets")?;
        let seed = match doc.get("seed") {
            None | Some(Tree::Null) => 7u64,
            Some(node) => node
                .as_int53()
                .and_then(|v| u64::try_from(v).ok())
                .ok_or_else(|| bad_arg("seed", "expected non-negative integer"))?,
        };
        if selection.method == CausalMethod::Leace {
            let rep = run_leace_erasure_with_controls(&latents, &targets, seed, selection.controls)
                .map_err(wm_fault)?;
            return selection.finish(model, leace_fields(&rep)?);
        }
        let head_weights = if doc.get("head_weights").is_some() {
            parse_f64_1d(doc, "head_weights")?
        } else if let Some(pdoc) = probe_doc {
            if pdoc.get("head_weights").is_some() {
                parse_f64_1d(pdoc, "head_weights")?
            } else if pdoc.get("weights").is_some() {
                parse_f64_1d(pdoc, "weights")?
            } else {
                parse_f64_1d(pdoc, "direction")?
            }
        } else {
            return Err(bad_arg("head_weights", "missing `head_weights` array"));
        };
        let head_bias = if doc.get("head_bias").is_some() {
            opt_finite_f64(doc, "head_bias", 0.0)?
        } else if let Some(pdoc) = probe_doc {
            if pdoc.get("head_bias").is_some() {
                opt_finite_f64(pdoc, "head_bias", 0.0)?
            } else {
                opt_finite_f64(pdoc, "intercept", 0.0)?
            }
        } else {
            0.0
        };
        if selection.method == CausalMethod::Interchange {
            let rep = run_interchange_probe(
                &latents,
                &targets,
                &head_weights,
                head_bias,
                &selection.deltas,
            )
            .map_err(wm_fault)?;
            return selection.finish(
                model,
                vec![("observed_slope", num_f64(rep.observed_slope)?)],
            );
        }
        let target_slope = match doc.get("target_slope") {
            None | Some(Tree::Null) => None,
            Some(node) => Some(
                node.as_f64()
                    .filter(|v| v.is_finite())
                    .ok_or_else(|| bad_arg("target_slope", "expected finite number"))?,
            ),
        };
        let slope_tol = opt_finite_f64(doc, "slope_tolerance", 0.1)?;
        let rep = run_causal_probe_with_controls(
            &latents,
            &targets,
            &head_weights,
            head_bias,
            &selection.deltas,
            target_slope,
            slope_tol,
            seed,
            selection.controls,
        )
        .map_err(wm_fault)?;
        let mut fields = leace_fields(&rep.leace)?;
        fields.push(("observed_slope", num_f64(rep.observed_slope)?));
        fields.push(("causal_verdict_pass", Tree::Bool(rep.causal_verdict_pass)));
        return selection.finish(model, fields);
    }

    if mode == "domain-gap" {
        let real_arg = req.args.get("real").and_then(Tree::as_str);
        let render_arg = req.args.get("render").and_then(Tree::as_str);
        let (real_latents, render_latents) = match (real_arg, render_arg) {
            (Some(rp), Some(qp)) => (
                load_latents_from_file(rp, "real")?,
                load_latents_from_file(qp, "render")?,
            ),
            (Some(_), None) | (None, Some(_)) => {
                return Err(bad_arg(
                    "real",
                    "domain-gap requires both `--real` and `--render` when either is provided",
                ));
            }
            (None, None) => {
                let doc = doc_opt.as_ref().ok_or_else(|| {
                    bad_arg(
                        "cache",
                        "domain-gap requires either `--real` + `--render` or `--cache`",
                    )
                })?;
                (
                    parse_f64_2d(doc, "real_latents")?,
                    parse_f64_2d(doc, "render_latents")?,
                )
            }
        };
        let empty_doc = Tree::Obj(Vec::new());
        let doc = doc_opt.as_ref().unwrap_or(&empty_doc);
        let real_ref = match doc.get("real_ref_split") {
            None | Some(Tree::Null) => None,
            Some(_) => Some(parse_f64_2d(doc, "real_ref_split")?),
        };
        let ranking_real = match doc.get("ranking_real") {
            None | Some(Tree::Null) => None,
            Some(_) => Some(parse_f64_1d(doc, "ranking_real")?),
        };
        let ranking_render = match doc.get("ranking_render") {
            None | Some(Tree::Null) => None,
            Some(_) => Some(parse_f64_1d(doc, "ranking_render")?),
        };
        let bandwidth = match doc.get("bandwidth_h") {
            None | Some(Tree::Null) => None,
            Some(node) => Some(
                node.as_f64()
                    .filter(|v| v.is_finite() && *v > 0.0)
                    .ok_or_else(|| bad_arg("bandwidth_h", "expected finite positive number"))?,
            ),
        };
        let delta = opt_finite_f64(doc, "equivalence_delta", 0.5)?;
        let render_source = doc
            .get("render_source")
            .and_then(Tree::as_str)
            .unwrap_or("uwm12-threejs");
        let scene_family = req
            .args
            .get("strata")
            .and_then(Tree::as_str)
            .or_else(|| doc.get("scene_family").and_then(Tree::as_str))
            .unwrap_or("cruise");
        let layer_name = req
            .args
            .get("tap")
            .and_then(Tree::as_str)
            .or_else(|| doc.get("layer").and_then(Tree::as_str))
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
        let spatial_mmd = match (
            doc.get("real_tokens").filter(|n| !matches!(n, Tree::Null)),
            doc.get("render_tokens")
                .filter(|n| !matches!(n, Tree::Null)),
        ) {
            (Some(_), Some(_)) => {
                let p_tok = parse_f64_3d(doc, "real_tokens")?;
                let q_tok = parse_f64_3d(doc, "render_tokens")?;
                Some(spatial_token_mmd2(&p_tok, &q_tok, rep.bandwidth_h).map_err(wm_fault)?)
            }
            (Some(_), None) | (None, Some(_)) => {
                return Err(bad_arg(
                    "cache",
                    "both `real_tokens` and `render_tokens` must be provided together",
                ));
            }
            (None, None) => None,
        };
        let cal_metrics = match (
            doc.get("pred_probs").filter(|n| !matches!(n, Tree::Null)),
            doc.get("outcomes").filter(|n| !matches!(n, Tree::Null)),
        ) {
            (Some(_), Some(_)) => {
                let probs = parse_f64_1d(doc, "pred_probs")?;
                if probs.iter().any(|&p| !(0.0..=1.0).contains(&p)) {
                    return Err(bad_arg(
                        "pred_probs",
                        "pred_probs entries must lie in [0, 1]",
                    ));
                }
                let out_arr = doc
                    .get("outcomes")
                    .and_then(Tree::as_array)
                    .ok_or_else(|| {
                        bad_arg("outcomes", "expected array of booleans or 0/1 numbers")
                    })?;
                let mut outcomes = Vec::with_capacity(out_arr.len());
                for item in out_arr {
                    let y = if let Some(b) = item.as_bool() {
                        if b { 1.0 } else { 0.0 }
                    } else if let Some(f) = item
                        .as_f64()
                        .filter(|x| x.is_finite() && (0.0..=1.0).contains(x))
                    {
                        f
                    } else {
                        return Err(bad_arg(
                            "outcomes",
                            "outcomes entries must be booleans or numbers in [0, 1]",
                        ));
                    };
                    outcomes.push(y);
                }
                Some(brier_and_ece(&probs, &outcomes, 10).map_err(wm_fault)?)
            }
            (Some(_), None) | (None, Some(_)) => {
                return Err(bad_arg(
                    "cache",
                    "both `pred_probs` and `outcomes` must be provided together",
                ));
            }
            (None, None) => None,
        };
        let mut dg_fields = vec![
            ("schema".into(), Tree::Str(rep.schema)),
            ("gate_scope".into(), Tree::Str(rep.gate_scope)),
            ("scene_family".into(), Tree::Str(rep.scene_family)),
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
        if let Some(sm) = spatial_mmd {
            dg_fields.push(("spatial_token_mmd2".into(), num_f64(sm)?));
        }
        if let Some((brier, ece)) = cal_metrics {
            dg_fields.push(("brier_score".into(), num_f64(brier)?));
            dg_fields.push(("ece".into(), num_f64(ece)?));
        }
        if let Some(heads_raw) = req.args.get("heads").and_then(Tree::as_str) {
            let head_list: Vec<Tree> = heads_raw
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| Tree::Str(s.to_owned()))
                .collect();
            if !head_list.is_empty() {
                dg_fields.push(("heads".into(), Tree::Arr(head_list)));
            }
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
    let doc = doc_opt
        .as_ref()
        .ok_or_else(|| bad_arg("cache", "missing probe dataset path"))?;
    let protocol = probe_protocol(req)?;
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
    let target_vars: Vec<String> = match req.args.get("targets").and_then(Tree::as_str) {
        Some(raw) => {
            let parsed: Vec<String> = raw
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect();
            if parsed.is_empty() {
                vec![
                    doc.get("variable")
                        .and_then(Tree::as_str)
                        .unwrap_or("speed")
                        .to_owned(),
                ]
            } else {
                parsed
            }
        }
        None => vec![
            doc.get("variable")
                .and_then(Tree::as_str)
                .unwrap_or("speed")
                .to_owned(),
        ],
    };
    let unit = doc.get("unit").and_then(Tree::as_str).unwrap_or("m/s");
    let scope_raw = doc
        .get("dataset_scope")
        .and_then(Tree::as_str)
        .unwrap_or("synthetic");
    let scope = DatasetScope::parse(scope_raw).map_err(wm_fault)?;
    for var in &target_vars {
        validate_target_for_scope(var, &scope).map_err(wm_fault)?;
    }
    if let Some(timing_node) = doc.get("timing_spec") {
        let t_str = timing_node.get("timing").and_then(Tree::as_str);
        let i_str = timing_node.get("interpolation").and_then(Tree::as_str);
        let rate = timing_node
            .get("source_rate_hz")
            .and_then(Tree::as_f64)
            .ok_or_else(|| {
                wm_fault(WorldModelError::ProbeInput {
                    detail: "timing_spec requires a numeric source_rate_hz".to_owned(),
                })
            })?;
        let _ = LabelTimingSpec::parse(t_str, i_str, rate).map_err(wm_fault)?;
    }
    if let Some(meta_node) = doc.get("temporal_metamorphic") {
        let require_temporal = match meta_node.get("require_temporal") {
            None => false,
            Some(Tree::Bool(required)) => *required,
            Some(_) => {
                return Err(wm_fault(WorldModelError::ProbeInput {
                    detail: "temporal_metamorphic.require_temporal must be a boolean".to_owned(),
                }));
            }
        };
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

    let allow_scalar_fallback = target_vars.len() == 1;
    if want_random_init {
        let r_tr_opt = doc
            .get("random_train_samples")
            .filter(|n| !matches!(n, Tree::Null));
        let r_te_opt = doc
            .get("random_test_samples")
            .filter(|n| !matches!(n, Tree::Null));
        let r_all_opt = doc
            .get("random_samples")
            .filter(|n| !matches!(n, Tree::Null));
        match (r_tr_opt, r_te_opt, r_all_opt) {
            (Some(_), None, _) | (None, Some(_), _) => {
                return Err(bad_arg(
                    "cache",
                    "both `random_train_samples` and `random_test_samples` must be provided together",
                ));
            }
            (Some(r_tr_node), Some(r_te_node), _) => {
                if let Some(facts) = sectioned_facts {
                    let r_tr = r_tr_node.as_array().ok_or_else(|| {
                        bad_arg("cache", "`random_train_samples` must be an array")
                    })?;
                    let r_te = r_te_node.as_array().ok_or_else(|| {
                        bad_arg("cache", "`random_test_samples` must be an array")
                    })?;
                    for variable in &target_vars {
                        let var_unit = doc
                            .get("units")
                            .and_then(|u| u.get(variable))
                            .and_then(Tree::as_str)
                            .unwrap_or(unit);
                        let mut r_train = parse_grouped_probe_samples(
                            r_tr,
                            split_key,
                            Some(variable),
                            allow_scalar_fallback,
                        )?;
                        let mut r_test = parse_grouped_probe_samples(
                            r_te,
                            split_key,
                            Some(variable),
                            allow_scalar_fallback,
                        )?;
                        let tr_hyg = apply_lineage_and_heldout_hygiene(facts, variable, &r_train)
                            .map_err(wm_fault)?;
                        let te_hyg = apply_lineage_and_heldout_hygiene(facts, variable, &r_test)
                            .map_err(wm_fault)?;
                        r_train = tr_hyg.eligible_heldout_samples;
                        r_test = te_hyg.eligible_heldout_samples;
                        if r_train.is_empty() || r_test.is_empty() {
                            return Err(wm_fault(WorldModelError::ProbeInput {
                                detail: "not-run: no-held-out-clips in random-init control (manifest excludes released example clips)"
                                    .to_owned(),
                            }));
                        }
                        let _ = evaluate_random_init_control(
                            facts,
                            layer,
                            variable,
                            var_unit,
                            &r_train,
                            &r_test,
                            split_key,
                            alphas_slice,
                        )
                        .map_err(wm_fault)?;
                    }
                }
            }
            (None, None, Some(r_all_node)) => {
                if let Some(facts) = sectioned_facts {
                    let r_all = r_all_node
                        .as_array()
                        .ok_or_else(|| bad_arg("cache", "`random_samples` must be an array"))?;
                    for variable in &target_vars {
                        let var_unit = doc
                            .get("units")
                            .and_then(|u| u.get(variable))
                            .and_then(Tree::as_str)
                            .unwrap_or(unit);
                        let mut grouped = parse_grouped_probe_samples(
                            r_all,
                            split_key,
                            Some(variable),
                            allow_scalar_fallback,
                        )?;
                        let hyg = apply_lineage_and_heldout_hygiene(facts, variable, &grouped)
                            .map_err(wm_fault)?;
                        grouped = hyg.eligible_heldout_samples;
                        if grouped.is_empty() {
                            return Err(wm_fault(WorldModelError::ProbeInput {
                                detail: "not-run: no-held-out-clips in random-init control (manifest excludes released example clips)"
                                    .to_owned(),
                            }));
                        }
                        let (r_train, r_test) =
                            split_grouped_samples(&grouped, split_key, 0.25).map_err(wm_fault)?;
                        let _ = evaluate_random_init_control(
                            facts,
                            layer,
                            variable,
                            var_unit,
                            &r_train,
                            &r_test,
                            split_key,
                            alphas_slice,
                        )
                        .map_err(wm_fault)?;
                    }
                }
            }
            (None, None, None) => {}
        }
    }

    let mut report_trees = Vec::with_capacity(target_vars.len());
    for variable in &target_vars {
        let var_unit = doc
            .get("units")
            .and_then(|u| u.get(variable))
            .and_then(Tree::as_str)
            .unwrap_or(unit);
        let rep = if let (Some(tr_arr), Some(te_arr)) = (
            doc.get("train_samples").and_then(Tree::as_array),
            doc.get("test_samples").and_then(Tree::as_array),
        ) {
            let mut train = parse_grouped_probe_samples(
                tr_arr,
                split_key,
                Some(variable),
                allow_scalar_fallback,
            )?;
            let mut test = parse_grouped_probe_samples(
                te_arr,
                split_key,
                Some(variable),
                allow_scalar_fallback,
            )?;
            if let Some(facts) = sectioned_facts {
                let tr_hyg =
                    apply_lineage_and_heldout_hygiene(facts, variable, &train).map_err(wm_fault)?;
                let te_hyg =
                    apply_lineage_and_heldout_hygiene(facts, variable, &test).map_err(wm_fault)?;
                train = tr_hyg.eligible_heldout_samples;
                test = te_hyg.eligible_heldout_samples;
                if train.is_empty() || test.is_empty() {
                    return Err(wm_fault(WorldModelError::ProbeInput {
                        detail:
                            "not-run: no-held-out-clips (manifest excludes released example clips)"
                                .to_owned(),
                    }));
                }
            }
            fit_grouped_ridge(
                layer,
                variable,
                var_unit,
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
                    || item.get("targets").is_some()
            });
            if split_key != GroupSplitKey::Clip
                || sectioned_facts.is_some()
                || has_group_fields
                || !allow_scalar_fallback
            {
                let mut grouped = parse_grouped_probe_samples(
                    raw_samples,
                    split_key,
                    Some(variable),
                    allow_scalar_fallback,
                )?;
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
                    var_unit,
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
                fit_clip_grouped_ridge(layer, variable, var_unit, &train, &test, alphas_slice)
                    .map_err(wm_fault)?
            }
        };
        report_trees.push(probe_report_to_tree(rep)?);
    }
    let body = object([
        ("model", Tree::Str(model.to_owned())),
        ("mode", Tree::Str("decode".to_owned())),
        ("reports", Tree::Arr(report_trees)),
        ("execution_authorized", Tree::Bool(false)),
        ("hardware_safety_signoff", Tree::Bool(false)),
        ("sim_to_real_certified", Tree::Bool(false)),
    ]);
    completed_envelope("wm.probe-latent", &body, DetClass::D0Exact)
}

// UWM-02 checks authorization before reading private metadata or controls.
// Keep the legacy flat flags optional, but an explicit authorization object
// must carry the complete BD-005 declaration.
fn audit_declarations(doc: &Tree) -> Result<(DatasetScope, bool, bool), HandlerFault> {
    let malformed = invalid_audit_input;
    if doc.as_object().is_none() {
        return Err(malformed("audit input must be a JSON object"));
    }
    for field in [
        "execution_authorized",
        "hardware_safety_signoff",
        "sim_to_real_certified",
    ] {
        if doc.get(field).is_some_and(|v| v.as_bool() != Some(false)) {
            return Err(malformed(&format!("audit {field} must be false")));
        }
    }
    if let Some(auth) = doc.get("authorization") {
        let text = auth
            .to_canonical()
            .map_err(|_| malformed("invalid audit authorization"))?;
        NoAuthorization::parse_json(text.as_str())
            .map_err(|_| malformed("audit authorization requires all three flags set to false"))?;
    }
    let scope = match doc.get("dataset_scope") {
        None => DatasetScope::Synthetic,
        Some(v) => {
            let raw = v
                .as_str()
                .ok_or_else(|| malformed("audit dataset_scope must be a string"))?;
            DatasetScope::parse(raw).map_err(wm_fault)?
        }
    };
    let content_flag = |field: &str| match doc.get(field) {
        None => Ok(false),
        Some(v) => v
            .as_bool()
            .ok_or_else(|| malformed(&format!("audit {field} must be a boolean"))),
    };
    Ok((
        scope,
        content_flag("contains_raw_frames")?,
        content_flag("contains_derived_tensors")?,
    ))
}

fn invalid_probe_report(detail: &str) -> HandlerFault {
    wm_fault(WorldModelError::ManifestCorrupt {
        detail: format!("invalid audit probe report: {detail}"),
    })
}

// Read the scalar columns emitted by probe_report_to_tree. Missing
// measurements are not evidence of a zero prediction error.
fn audit_probe_rows(rows: &Tree) -> Result<Vec<LatentProbeReport>, HandlerFault> {
    let reports = rows
        .as_array()
        .ok_or_else(|| invalid_probe_report("expected an array of reports"))?;
    let mut parsed = Vec::with_capacity(reports.len());
    for row in reports {
        let label = |key: &str| {
            row.get(key)
                .and_then(Tree::as_str)
                .filter(|v| key == "unit" || !v.is_empty())
                .map(str::to_owned)
                .ok_or_else(|| invalid_probe_report(key))
        };
        let count = |key: &str| {
            row.get(key)
                .and_then(Tree::as_int53)
                .and_then(|n| usize::try_from(n).ok())
                .filter(|&n| n > 0)
                .ok_or_else(|| invalid_probe_report(key))
        };
        let metric = |key: &str| {
            row.get(key)
                .and_then(Tree::as_f64)
                .filter(|&v| !matches!(key, "held_out_rmse" | "best_alpha") || v >= 0.0)
                .ok_or_else(|| invalid_probe_report(key))
        };
        parsed.push(LatentProbeReport {
            layer_name: label("layer")?,
            variable_name: label("variable")?,
            unit: label("unit")?,
            train_clips: count("train_clips")?,
            test_clips: count("test_clips")?,
            train_samples: 0,
            test_samples: 0,
            best_alpha: metric("best_alpha")?,
            held_out_r2: metric("held_out_r2")?,
            held_out_rmse: metric("held_out_rmse")?,
            shuffled_control_r2: metric("shuffled_control_r2")?,
            weights: Vec::new(),
            intercept: 0.0,
        });
    }
    Ok(parsed)
}

fn invalid_audit_input(detail: &str) -> HandlerFault {
    wm_fault(WorldModelError::ManifestCorrupt {
        detail: detail.to_owned(),
    })
}

// Accept bare descriptors as well as completed command output. A broken
// envelope must never fall through to the empty-descriptor path.
fn export_input(path: &str, param: &str, verb: &str) -> Result<Tree, HandlerFault> {
    let bytes = read_bounded_regular(Path::new(path), MAX_ARRAY_BYTES, param)?;
    let doc = Tree::parse(&bytes).map_err(|_| invalid_audit_input("invalid audit input JSON"))?;
    if !["verb", "exit", "result", "refusal"]
        .iter()
        .any(|k| doc.get(k).is_some())
        && doc.get("schema").and_then(Tree::as_str) != Some(crate::envelope::ENVELOPE_SCHEMA_ID)
    {
        return Ok(doc);
    }
    drop(doc);
    let entry = crate::registry::lookup(verb)
        .ok_or_else(|| HandlerFault::Unmapped(format!("missing {verb} registry entry")))?;
    let schema = crate::envelope::envelope_schema(entry)
        .map_err(|e| HandlerFault::Unmapped(e.to_string()))?;
    let registry =
        crate::envelope::embedded_registry().map_err(|e| HandlerFault::Unmapped(e.to_string()))?;
    let invalid = || invalid_audit_input(&format!("expected a successful {verb} envelope"));
    let read =
        crate::envelope::read_envelope_with(&bytes, &schema, registry).map_err(|_| invalid())?;
    if read.verb() != verb || read.exit().code() != 0 {
        return Err(invalid());
    }
    read.tree().get("result").cloned().ok_or_else(invalid)
}

fn audit_probe_reports(
    audit: &Tree,
    path: Option<&str>,
    model: &str,
    scope: &DatasetScope,
) -> Result<Vec<LatentProbeReport>, HandlerFault> {
    let inline = audit.get("probe_reports");
    let Some(path) = path else {
        return inline.map_or_else(|| Ok(Vec::new()), audit_probe_rows);
    };
    if inline.is_some() {
        return Err(invalid_probe_report(
            "supply either probe_reports or --probe",
        ));
    }
    let body = export_input(path, "probe", "wm.probe-latent")?;
    let (reported_scope, frames, tensors) = audit_declarations(&body)?;
    if body
        .get("mode")
        .is_some_and(|v| v.as_str() != Some("decode"))
        || body.get("model").is_some_and(|v| v.as_str() != Some(model))
        || (body.get("dataset_scope").is_some() && reported_scope != *scope)
    {
        return Err(invalid_probe_report(
            "expected decode measurements for this model and scope",
        ));
    }
    if scope.is_private() && (frames || tensors) {
        return Err(wm_fault(WorldModelError::PrivacyFrameLeak {
            pointer: "/export/probe".to_owned(),
            category: if frames {
                "private-frame-blob"
            } else {
                "private-derived-tensor"
            }
            .to_owned(),
        }));
    }
    audit_probe_rows(
        body.get("reports")
            .ok_or_else(|| invalid_probe_report("missing reports"))?,
    )
}

fn audit_physics_scenario(row: &Tree) -> Result<ExportPhysicsScenario, HandlerFault> {
    let invalid = |key: &str| invalid_audit_input(&format!("invalid audit physics field {key}"));
    let id = match (row.get("id"), row.get("trajectory_id")) {
        (Some(a), Some(b)) if a != b => return Err(invalid("trajectory_id")),
        (Some(id), _) | (None, Some(id)) => id
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| invalid("trajectory_id"))?,
        (None, None) => return Err(invalid("trajectory_id")),
    };
    let metric = |field: &str| {
        row.get(field)
            .and_then(Tree::as_f64)
            .filter(|v| *v >= 0.0)
            .ok_or_else(|| invalid(field))
    };
    let flag = |field: &str| {
        row.get(field)
            .and_then(Tree::as_bool)
            .ok_or_else(|| invalid(field))
    };
    let mu = metric("mu")?;
    if mu <= 0.0 {
        return Err(invalid("mu"));
    }
    // Accept the registered scenario and full PhysicsLawfulnessScore fields.
    // An unrecognized measurement must not silently become a missing one.
    for (field, value) in row.as_object().ok_or_else(|| invalid("scenario"))? {
        match field.as_str() {
            "samples_evaluated" if !matches!(value.as_int53(), Some(1..)) => {
                return Err(invalid("samples_evaluated"));
            }
            "id"
            | "trajectory_id"
            | "mu"
            | "max_curvature_violation_inv_m"
            | "max_friction_violation_mps2"
            | "stopping_distance_shortfall_m"
            | "impossible_stop"
            | "phantom_cornering"
            | "ackermann_infeasible"
            | "samples_evaluated" => {}
            "gravity_mps2"
            | "friction_limit_mps2"
            | "max_curvature_limit_inv_m"
            | "observed_max_curvature_inv_m"
            | "observed_max_accel_norm_mps2"
            | "mean_friction_violation_mps2"
            | "max_lateral_accel_mps2"
            | "max_braking_decel_mps2" => {
                metric(field)?;
            }
            _ => return Err(invalid_audit_input("unknown physics scenario field")),
        }
    }
    let stopping_distance_shortfall_m = match row.get("stopping_distance_shortfall_m") {
        None | Some(Tree::Null) => None,
        Some(_) => Some(metric("stopping_distance_shortfall_m")?),
    };
    Ok(ExportPhysicsScenario {
        trajectory_id: id.to_owned(),
        mu,
        max_curvature_violation_inv_m: metric("max_curvature_violation_inv_m")?,
        max_friction_violation_mps2: metric("max_friction_violation_mps2")?,
        stopping_distance_shortfall_m,
        impossible_stop: flag("impossible_stop")?,
        phantom_cornering: flag("phantom_cornering")?,
        ackermann_infeasible: flag("ackermann_infeasible")?,
    })
}

fn audit_physics_rows(doc: &Tree, model: &str) -> Result<Vec<ExportPhysicsScenario>, HandlerFault> {
    if doc.get("model").is_some_and(|v| v.as_str() != Some(model)) || doc.get("reports").is_some() {
        return Err(invalid_audit_input(
            "expected a physics audit for this model",
        ));
    }
    let rows = match (doc.get("scenarios"), doc.get("physics_scores")) {
        (Some(_), Some(_)) => return Err(invalid_audit_input("conflicting physics sources")),
        (Some(rows), None) | (None, Some(rows)) => rows
            .as_array()
            .ok_or_else(|| invalid_audit_input("expected a physics scenario array"))?,
        (None, None) => &[],
    };
    let scenarios = rows
        .iter()
        .map(audit_physics_scenario)
        .collect::<Result<Vec<_>, _>>()?;
    for (key, count) in [
        ("scenario_count", scenarios.len()),
        (
            "impossible_stop_count",
            scenarios.iter().filter(|s| s.impossible_stop).count(),
        ),
        (
            "phantom_cornering_count",
            scenarios.iter().filter(|s| s.phantom_cornering).count(),
        ),
        (
            "ackermann_infeasible_count",
            scenarios.iter().filter(|s| s.ackermann_infeasible).count(),
        ),
    ] {
        if let Some(value) = doc.get(key)
            && value.as_int53().and_then(|v| usize::try_from(v).ok()) != Some(count)
        {
            return Err(invalid_audit_input(&format!("inconsistent audit {key}")));
        }
    }
    Ok(scenarios)
}

fn prepare_export_audit(
    req: &ResolvedRequest,
    _: &HandlerContext<'_>,
) -> Result<Preflight, HandlerFault> {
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
        .ok_or_else(|| bad_arg("out", "missing output directory"))?
        .to_owned();
    let redact_private = req
        .args
        .get("redact_private")
        .and_then(Tree::as_bool)
        .unwrap_or(false);

    let doc = export_input(audit_path, "audit", "wm.audit-physics")?;
    let (dataset_scope, contains_raw_frames, contains_derived_tensors) = audit_declarations(&doc)?;
    let reported_scenarios = audit_physics_rows(&doc, model)?;
    let probe_reports = audit_probe_reports(
        &doc,
        req.args.get("probe").and_then(Tree::as_str),
        model,
        &dataset_scope,
    )?;

    let mut metadata = BTreeMap::new();
    if let Some(meta_node) = doc.get("metadata") {
        let meta_obj = meta_node
            .as_object()
            .ok_or_else(|| bad_arg("audit", "`metadata` must be a JSON object"))?;
        for (k, v) in meta_obj {
            if let Some(s) = v.as_str() {
                metadata.insert(k.clone(), s.to_owned());
            } else if dataset_scope.is_private() {
                return Err(wm_fault(WorldModelError::PrivacyFrameLeak {
                    pointer: "/export/metadata".to_owned(),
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

    let mut opts = ExportDoorOptions {
        reported_scenarios,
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
            } else if dataset_scope.is_private() {
                return Err(wm_fault(WorldModelError::PrivacyFrameLeak {
                    pointer: "/export/controls".to_owned(),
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

    Ok(Preflight::Prepared(Box::new(move |cx, _, _, _| {
        run_export_audit(
            cx,
            doc,
            model_id,
            model_weight_id,
            license_id,
            dataset_scope,
            probe_reports,
            yaw_t1_report,
            linked_patch_ids,
            metadata,
            contains_raw_frames,
            contains_derived_tensors,
            redact_private,
            opts,
            out_dir,
        )
    })))
}

#[allow(clippy::too_many_arguments)]
fn run_export_audit(
    cx: &DispatchCx,
    doc: Tree,
    model_id: String,
    model_weight_id: WeightId,
    license_id: String,
    dataset_scope: DatasetScope,
    probe_reports: Vec<LatentProbeReport>,
    mut yaw_t1_report: Option<YawEquivarianceReport>,
    linked_patch_ids: Vec<String>,
    metadata: BTreeMap<String, String>,
    contains_raw_frames: bool,
    contains_derived_tensors: bool,
    redact_private: bool,
    mut opts: ExportDoorOptions,
    out_dir: String,
) -> Result<Envelope, HandlerFault> {
    cx.checkpoint()
        .map_err(|e| HandlerFault::Unmapped(e.to_string()))?;

    // Live UWM-02 held-out Tail Hypothesis T1 computation when raw paired train/test matrices are provided.
    if let Some(t1_data) = doc.get("yaw_t1_data").filter(|n| !matches!(n, Tree::Null)) {
        if yaw_t1_report.is_some() {
            return Err(bad_arg(
                "audit",
                "provide either `yaw_t1_report` or `yaw_t1_data`, not both",
            ));
        }
        let layer_name = match t1_data.get("layer") {
            None | Some(Tree::Null) => "blocks.11",
            Some(v) => v
                .as_str()
                .ok_or_else(|| bad_arg("audit", "yaw_t1_data `layer` must be a string"))?,
        };
        let yaw_delta_deg = opt_finite_f64(t1_data, "yaw_delta_deg", 5.0)?;
        let cols_layout = match t1_data.get("layout") {
            None | Some(Tree::Null) => false,
            Some(v) => match v.as_str() {
                Some("rows") => false,
                Some("cols") => true,
                Some(other) => {
                    return Err(bad_arg(
                        "audit",
                        &format!(
                            "yaw_t1_data `layout` `{other}` invalid; expected `rows` or `cols`"
                        ),
                    ));
                }
                None => {
                    return Err(bad_arg(
                        "audit",
                        "yaw_t1_data `layout` must be string `rows` or `cols`",
                    ));
                }
            },
        };
        let to_col_mat = |field: &str| -> Result<Matrix, HandlerFault> {
            let m = matrix_from_2d(&parse_f64_2d(t1_data, field)?, field)?;
            Ok(if cols_layout { m } else { m.transpose() })
        };
        let z_nom_tr = to_col_mat("z_nom_train")?;
        let z_yaw_tr = to_col_mat("z_yaw_train")?;
        let z_nom_te = to_col_mat("z_nom_test")?;
        let z_yaw_te = to_col_mat("z_yaw_test")?;
        let rep = evaluate_yaw_equivariance_t1_heldout(
            layer_name,
            yaw_delta_deg,
            &z_nom_tr,
            &z_yaw_tr,
            &z_nom_te,
            &z_yaw_te,
        )
        .map_err(wm_fault)?;
        if !(rep.normalized_residual.is_finite() && rep.unprojected_held_out_residual.is_finite()) {
            return Err(wm_fault(WorldModelError::ProbeInput {
                detail: "yaw_t1_data produced non-finite residual".to_owned(),
            }));
        }
        opts.controls.insert(
            "yaw_t1_projected_rank_k".to_owned(),
            rep.projected_rank_k.to_string(),
        );
        opts.controls.insert(
            "yaw_t1_unprojected_held_out_residual".to_owned(),
            format!("{:.6}", rep.unprojected_held_out_residual),
        );
        yaw_t1_report = Some(YawEquivarianceReport {
            layer_name: rep.layer_name,
            yaw_delta_deg: rep.yaw_delta_deg,
            normalized_residual: rep.normalized_residual,
            verdict: rep.verdict,
        });
    }

    // Live UWM-02 §2e reliability noise ceiling calculation when paired sensors are provided.
    if let Some(nc_node) = doc
        .get("noise_ceiling_data")
        .filter(|n| !matches!(n, Tree::Null))
    {
        let stratum = match nc_node.get("stratum") {
            None | Some(Tree::Null) => "default",
            Some(v) => v
                .as_str()
                .ok_or_else(|| bad_arg("audit", "noise_ceiling_data `stratum` must be a string"))?,
        };
        let sensor_a = parse_f64_1d(nc_node, "sensor_a")?;
        let sensor_b = parse_f64_1d(nc_node, "sensor_b")?;
        let scene_corr = match nc_node.get("scene_noise_correlated") {
            None | Some(Tree::Null) => false,
            Some(v) => v.as_bool().ok_or_else(|| {
                bad_arg(
                    "audit",
                    "noise_ceiling_data `scene_noise_correlated` must be a boolean",
                )
            })?,
        };
        let invalid_reason = match nc_node.get("invalid_reason") {
            None | Some(Tree::Null) => None,
            Some(v) => Some(v.as_str().ok_or_else(|| {
                bad_arg(
                    "audit",
                    "noise_ceiling_data `invalid_reason` must be a string",
                )
            })?),
        };
        let nc = estimate_noise_ceiling(stratum, &sensor_a, &sensor_b, scene_corr, invalid_reason)
            .map_err(wm_fault)?;
        let (key, val) = match nc {
            NoiseCeilingResult::Valid {
                stratum,
                reliability_r2_ceiling,
                n_samples,
            } => (
                format!("noise_ceiling:{stratum}"),
                format!("valid:r2={reliability_r2_ceiling:.6}(n={n_samples})"),
            ),
            NoiseCeilingResult::CeilingInvalid { stratum, reason } => (
                format!("noise_ceiling:{stratum}"),
                format!("ceiling-invalid:{reason}"),
            ),
        };
        opts.controls.insert(key, val);
    }

    // Live UWM-02 §2b paired group-bootstrap Delta R^2 CI when layer & baseline predictions are provided.
    if let Some(pb_node) = doc
        .get("paired_bootstrap_data")
        .filter(|n| !matches!(n, Tree::Null))
    {
        let g_arr = pb_node
            .get("group_ids")
            .and_then(Tree::as_array)
            .ok_or_else(|| bad_arg("audit", "paired_bootstrap_data missing `group_ids`"))?;
        let mut group_ids = Vec::with_capacity(g_arr.len());
        for item in g_arr {
            group_ids.push(
                item.as_str()
                    .ok_or_else(|| bad_arg("audit", "group_ids entries must be strings"))?
                    .to_owned(),
            );
        }
        let y_true = parse_f64_1d(pb_node, "y_true")?;
        let layer_pred = parse_f64_1d(pb_node, "layer_pred")?;
        let base_node = pb_node
            .get("baseline_preds")
            .ok_or_else(|| bad_arg("audit", "paired_bootstrap_data missing `baseline_preds`"))?;
        let base_obj = base_node.as_object().ok_or_else(|| {
            bad_arg(
                "audit",
                "paired_bootstrap_data `baseline_preds` must be an object",
            )
        })?;
        let mut baseline_preds = BTreeMap::new();
        for (bname, _) in base_obj {
            baseline_preds.insert(bname.clone(), parse_f64_1d(base_node, bname)?);
        }
        let n_boot = match pb_node.get("n_boot") {
            None | Some(Tree::Null) => 200usize,
            Some(node) => node
                .as_int53()
                .and_then(|v| usize::try_from(v).ok())
                .filter(|&v| v > 0)
                .ok_or_else(|| bad_arg("audit", "paired_bootstrap_data `n_boot` must be >= 1"))?
                .min(2_000),
        };
        let seed = match pb_node.get("seed") {
            None | Some(Tree::Null) => 7u64,
            Some(node) => node
                .as_int53()
                .and_then(|v| u64::try_from(v).ok())
                .ok_or_else(|| bad_arg("audit", "paired_bootstrap_data `seed` must be >= 0"))?,
        };
        let ci = paired_group_bootstrap_delta_r2(
            &group_ids,
            &y_true,
            &layer_pred,
            &baseline_preds,
            n_boot,
            seed,
        )
        .map_err(wm_fault)?;
        if !(ci.delta_r2.is_finite() && ci.ci95_low.is_finite() && ci.ci95_high.is_finite()) {
            return Err(bad_arg(
                "audit",
                "paired_bootstrap_data produced non-finite delta_r2 or CI",
            ));
        }
        opts.controls.insert(
            "paired_bootstrap_delta_r2".to_owned(),
            format!(
                "delta_r2={:.6},ci95=[{:.6},{:.6}],best_baseline={}",
                ci.delta_r2, ci.ci95_low, ci.ci95_high, ci.best_baseline_name
            ),
        );
    }

    // Live UWM-02 §2g validation-only layer selection & simultaneous 95% CI when multi-layer profile is provided.
    if let Some(ls_node) = doc
        .get("layer_selection_data")
        .filter(|n| !matches!(n, Tree::Null))
    {
        let ln_arr = ls_node
            .get("layer_names")
            .and_then(Tree::as_array)
            .ok_or_else(|| bad_arg("audit", "layer_selection_data missing `layer_names`"))?;
        let mut layer_names = Vec::with_capacity(ln_arr.len());
        for item in ln_arr {
            layer_names.push(
                item.as_str()
                    .ok_or_else(|| bad_arg("audit", "layer_names entries must be strings"))?
                    .to_owned(),
            );
        }
        let val_r2 = parse_f64_1d(ls_node, "val_r2_by_layer")?;
        let tg_arr = ls_node
            .get("test_group_ids")
            .and_then(Tree::as_array)
            .ok_or_else(|| bad_arg("audit", "layer_selection_data missing `test_group_ids`"))?;
        let mut test_group_ids = Vec::with_capacity(tg_arr.len());
        for item in tg_arr {
            test_group_ids.push(
                item.as_str()
                    .ok_or_else(|| bad_arg("audit", "test_group_ids entries must be strings"))?
                    .to_owned(),
            );
        }
        let test_y_true = parse_f64_1d(ls_node, "test_y_true")?;
        let test_preds_by_layer = parse_f64_2d(ls_node, "test_preds_by_layer")?;
        let base_node = ls_node.get("test_baseline_preds").ok_or_else(|| {
            bad_arg(
                "audit",
                "layer_selection_data missing `test_baseline_preds`",
            )
        })?;
        let base_obj = base_node.as_object().ok_or_else(|| {
            bad_arg(
                "audit",
                "layer_selection_data `test_baseline_preds` must be an object",
            )
        })?;
        let mut test_baseline_preds = BTreeMap::new();
        for (bname, _) in base_obj {
            test_baseline_preds.insert(bname.clone(), parse_f64_1d(base_node, bname)?);
        }
        let n_boot = match ls_node.get("n_boot") {
            None | Some(Tree::Null) => 200usize,
            Some(node) => node
                .as_int53()
                .and_then(|v| usize::try_from(v).ok())
                .filter(|&v| v > 0)
                .ok_or_else(|| bad_arg("audit", "layer_selection_data `n_boot` must be >= 1"))?
                .min(2_000),
        };
        let seed = match ls_node.get("seed") {
            None | Some(Tree::Null) => 7u64,
            Some(node) => node
                .as_int53()
                .and_then(|v| u64::try_from(v).ok())
                .ok_or_else(|| bad_arg("audit", "layer_selection_data `seed` must be >= 0"))?,
        };
        let sel = select_validation_layer_and_simultaneous_ci(
            &layer_names,
            &val_r2,
            &test_group_ids,
            &test_y_true,
            &test_preds_by_layer,
            &test_baseline_preds,
            n_boot,
            seed,
        )
        .map_err(wm_fault)?;
        let chosen_entry = sel
            .profile
            .iter()
            .find(|e| e.layer_name == sel.chosen_layer);
        let sim_ci = chosen_entry.map_or((0.0, 0.0), |e| e.simultaneous_ci95);
        if !(sel.chosen_val_r2.is_finite()
            && sel.chosen_test_delta_r2.is_finite()
            && sim_ci.0.is_finite()
            && sim_ci.1.is_finite())
        {
            return Err(bad_arg(
                "audit",
                "layer_selection_data produced non-finite R^2 or simultaneous CI",
            ));
        }
        opts.controls.insert(
            "validated_layer_selection".to_owned(),
            format!(
                "chosen_layer={},val_r2={:.6},test_delta_r2={:.6},sim_ci95=[{:.6},{:.6}]",
                sel.chosen_layer, sel.chosen_val_r2, sel.chosen_test_delta_r2, sim_ci.0, sim_ci.1
            ),
        );
    }

    let input = PartnerAuditBundleInput {
        model_id,
        model_weight_id,
        license_id,
        dataset_scope: dataset_scope.clone(),
        physics_scores: Vec::new(),
        probe_reports,
        yaw_t1_report,
        linked_patch_ids,
        metadata,
        contains_raw_frames,
        contains_derived_tensors,
        redact_private,
    };
    let bundle = build_partner_audit_bundle_with_options(&input, &opts).map_err(wm_fault)?;
    write_bundle_to_dir(&bundle, &out_dir).map_err(wm_fault)?;

    let body = object([
        ("schema", Tree::Str("frob.nexar.audit/1".to_owned())),
        ("bundle_digest", Tree::Str(bundle.bundle_digest_hex)),
        ("out_dir", Tree::Str(out_dir)),
        ("dataset_scope", Tree::Str(dataset_scope.as_str())),
        ("execution_authorized", Tree::Bool(false)),
        ("hardware_safety_signoff", Tree::Bool(false)),
        ("sim_to_real_certified", Tree::Bool(false)),
    ]);
    completed_envelope("wm.export-audit", &body, DetClass::D0Exact)
}

// The set writer emits a decimal u64 string above int53. Match the import
// parser without accepting signed or zero-padded strings via FromStr.
fn render_set_u64(value: &Tree, field: &str) -> Result<u64, HandlerFault> {
    match value {
        Tree::Str(s) if s.len() <= 20 => frob_core::json::Json::Str(s.clone()).as_u64str().ok(),
        _ => value.as_int53().and_then(|n| u64::try_from(n).ok()),
    }
    .ok_or_else(|| {
        bad_arg(
            "set",
            &format!("`{field}` must be a non-negative int53 or u64 string"),
        )
    })
}

fn prepare_render_set(
    req: &ResolvedRequest,
    _: &HandlerContext<'_>,
) -> Result<Preflight, HandlerFault> {
    let mode = req
        .args
        .get("mode")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("mode", "missing mode"))?;
    if mode == "plan" {
        let families_path = req
            .args
            .get("families")
            .and_then(Tree::as_str)
            .ok_or_else(|| bad_arg("families", "mode=plan requires --families <file>"))?;
        let camera_path = req
            .args
            .get("camera")
            .and_then(Tree::as_str)
            .ok_or_else(|| bad_arg("camera", "mode=plan requires --camera <file>"))?;
        let seed = match req.args.get("seed") {
            None | Some(Tree::Null) => 0u64,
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
        let out_dir = match req.args.get("out") {
            None | Some(Tree::Null) => None,
            Some(v) => Some(
                v.as_str()
                    .ok_or_else(|| bad_arg("out", "expected path string"))?
                    .to_owned(),
            ),
        };
        let families = load_families_config(families_path).map_err(wm_fault)?;
        let camera = load_camera_config(camera_path).map_err(wm_fault)?;
        return Ok(Preflight::Prepared(Box::new(move |cx, _, _, _| {
            cx.checkpoint()
                .map_err(|e| HandlerFault::Unmapped(e.to_string()))?;
            let plan = plan_renderset(&families, &camera, seed).map_err(wm_fault)?;
            if let Some(out_dir) = out_dir.as_deref() {
                write_plan_to_dir(&plan, out_dir).map_err(wm_fault)?;
            }
            let body = object([
                ("mode", Tree::Str("plan".to_owned())),
                ("frame_count", Tree::Num(plan.total_frames.to_string())),
                ("set_digest", Tree::Str(plan.plan_digest_hex)),
                ("is_data_not_observation", Tree::Bool(true)),
                ("execution_authorized", Tree::Bool(false)),
                ("hardware_safety_signoff", Tree::Bool(false)),
                ("sim_to_real_certified", Tree::Bool(false)),
            ]);
            completed_envelope("wm.render-set", &body, DetClass::D0Exact)
        })));
    }

    if mode == "import" {
        let frames_dir = req
            .args
            .get("frames")
            .and_then(Tree::as_str)
            .ok_or_else(|| bad_arg("frames", "mode=import requires --frames <dir>"))?
            .to_owned();
        let plan_path = req
            .args
            .get("plan")
            .and_then(Tree::as_str)
            .ok_or_else(|| bad_arg("plan", "mode=import requires --plan <dir-or-file>"))?
            .to_owned();
        let out_dir = req
            .args
            .get("out")
            .and_then(Tree::as_str)
            .ok_or_else(|| bad_arg("out", "mode=import requires --out <dir>"))?
            .to_owned();
        let degrade_path = match req.args.get("degrade") {
            None | Some(Tree::Null) => None,
            Some(v) => Some(PathBuf::from(
                v.as_str()
                    .ok_or_else(|| bad_arg("degrade", "expected path string"))?,
            )),
        };
        let seed_override = match req.args.get("seed") {
            None | Some(Tree::Null) => None,
            Some(node) => {
                if let Some(s) = node.as_str() {
                    Some(parse_u64_str(s, "seed")?)
                } else {
                    Some(
                        node.as_int53()
                            .and_then(|v| u64::try_from(v).ok())
                            .ok_or_else(|| bad_arg("seed", "expected unsigned 64-bit integer"))?,
                    )
                }
            }
        };
        let p_meta = fs::symlink_metadata(&plan_path).map_err(|e| {
            wm_fault(WorldModelError::Io {
                context: format!("stat plan {plan_path}"),
                detail: e.to_string(),
            })
        })?;
        if p_meta.file_type().is_symlink() {
            return Err(bad_arg(
                "plan",
                "plan path must be a regular file or directory, not a symlink",
            ));
        }
        let f_meta = fs::symlink_metadata(&frames_dir).map_err(|e| {
            wm_fault(WorldModelError::Io {
                context: format!("stat frames {frames_dir}"),
                detail: e.to_string(),
            })
        })?;
        if f_meta.file_type().is_symlink() || !f_meta.file_type().is_dir() {
            return Err(bad_arg(
                "frames",
                "frames path must be a regular directory, not a symlink",
            ));
        }
        return Ok(Preflight::Prepared(Box::new(move |cx, _, _, _| {
            cx.checkpoint()
                .map_err(|e| HandlerFault::Unmapped(e.to_string()))?;
            let imported = import_renderset_from_dir(
                &plan_path,
                &frames_dir,
                degrade_path.as_deref(),
                seed_override,
                &out_dir,
            )
            .map_err(wm_fault)?;
            let body = object([
                ("mode", Tree::Str("import".to_owned())),
                (
                    "frame_count",
                    Tree::Num(imported.receipt.frame_count.to_string()),
                ),
                (
                    "set_digest",
                    Tree::Str(imported.receipt.computed_set_digest_hex),
                ),
                (
                    "is_data_not_observation",
                    Tree::Bool(imported.receipt.is_data_not_observation),
                ),
                ("execution_authorized", Tree::Bool(false)),
                ("hardware_safety_signoff", Tree::Bool(false)),
                ("sim_to_real_certified", Tree::Bool(false)),
            ]);
            completed_envelope("wm.render-set", &body, DetClass::D0Exact)
        })));
    }

    if mode != "check" {
        return Err(bad_arg("mode", "expected plan, import, or check"));
    }
    let set_path = req
        .args
        .get("set")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("set", "mode=check requires --set <renderset.json>"))?;
    let doc = load_json_tree(set_path, "set")?;
    let plan_frame_count = match doc.get("plan_frame_count") {
        None | Some(Tree::Null) => 0usize,
        Some(node) => node
            .as_int53()
            .and_then(|v| usize::try_from(v).ok())
            .ok_or_else(|| bad_arg("set", "`plan_frame_count` must be a non-negative integer"))?,
    };
    let mut frames = Vec::new();
    if let Some(frames_node) = doc.get("frames").filter(|n| !matches!(n, Tree::Null)) {
        let arr = frames_node
            .as_array()
            .ok_or_else(|| bad_arg("set", "`frames` must be a JSON array"))?;
        for item in arr {
            if item.as_object().is_none() {
                return Err(bad_arg("set", "`frames[*]` entries must be JSON objects"));
            }
            let frame_index = match item.get("frame_index") {
                None | Some(Tree::Null) => usize::MAX,
                Some(v) => v
                    .as_int53()
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or_else(|| {
                        bad_arg("set", "`frame_index` must be a non-negative integer")
                    })?,
            };
            let timestamp_ms = match item.get("timestamp_ms") {
                None | Some(Tree::Null) => 0u64,
                Some(v) => render_set_u64(v, "timestamp_ms")?,
            };
            let frame_digest_hex = match item.get("frame_digest_hex") {
                None | Some(Tree::Null) => String::new(),
                Some(v) => v
                    .as_str()
                    .ok_or_else(|| bad_arg("set", "`frame_digest_hex` must be a string"))?
                    .to_owned(),
            };
            frames.push(RenderFrameLabel {
                frame_index,
                timestamp_ms,
                frame_digest_hex,
            });
        }
    }
    let id_node = match doc.get("identity") {
        None | Some(Tree::Null) => None,
        Some(node) if node.as_object().is_some() => Some(node),
        Some(_) => return Err(bad_arg("set", "`identity` must be a JSON object")),
    };
    let opt_id_str = |field: &str| -> Result<String, HandlerFault> {
        match id_node.and_then(|n| n.get(field)) {
            None | Some(Tree::Null) => Ok(String::new()),
            Some(v) => v
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| bad_arg("set", &format!("`identity.{field}` must be a string"))),
        }
    };
    let identity = RendererIdentity {
        browser: opt_id_str("browser")?,
        gpu_vendor: opt_id_str("gpu_vendor")?,
        shader_hash: opt_id_str("shader_hash")?,
        seed: match id_node.and_then(|n| n.get("seed")) {
            None | Some(Tree::Null) => 0u64,
            Some(v) => render_set_u64(v, "identity.seed")?,
        },
        same_host: match id_node.and_then(|n| n.get("same_host")) {
            None | Some(Tree::Null) => false,
            Some(v) => v
                .as_bool()
                .ok_or_else(|| bad_arg("set", "`identity.same_host` must be a boolean"))?,
        },
    };
    let mut assets = Vec::new();
    if let Some(assets_node) = doc.get("assets").filter(|n| !matches!(n, Tree::Null)) {
        let arr = assets_node
            .as_array()
            .ok_or_else(|| bad_arg("set", "`assets` must be a JSON array"))?;
        for item in arr {
            if item.as_object().is_none() {
                return Err(bad_arg("set", "`assets[*]` entries must be JSON objects"));
            }
            let asset_id = match item.get("asset_id") {
                None | Some(Tree::Null) => String::new(),
                Some(v) => v
                    .as_str()
                    .ok_or_else(|| bad_arg("set", "`assets[*].asset_id` must be a string"))?
                    .to_owned(),
            };
            let licence_admitted = match item.get("licence_admitted") {
                None | Some(Tree::Null) => false,
                Some(v) => v.as_bool().ok_or_else(|| {
                    bad_arg("set", "`assets[*].licence_admitted` must be a boolean")
                })?,
            };
            assets.push(RenderAssetRecord {
                asset_id,
                licence_admitted,
            });
        }
    }
    let declared_set_digest_hex = match doc.get("declared_set_digest_hex") {
        None | Some(Tree::Null) => String::new(),
        Some(v) => v
            .as_str()
            .ok_or_else(|| bad_arg("set", "`declared_set_digest_hex` must be a string"))?
            .to_owned(),
    };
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
    // Older manifests only signalled pairs by supplying their base digests.
    let paired = match doc.get("plan_pair_count") {
        None => pair_base_digests.is_some(),
        Some(node) => {
            node.as_int53()
                .and_then(|n| usize::try_from(n).ok())
                .ok_or_else(|| bad_arg("set", "`plan_pair_count` must be a non-negative integer"))?
                > 0
        }
    };
    let measurement = match doc.get("reproducibility") {
        None | Some(Tree::Null) => None,
        Some(node) if node.as_object().is_some() => node.get("bytes_reproducible_same_host"),
        Some(_) => return Err(bad_arg("set", "`reproducibility` must be an object")),
    };
    let measured = match measurement {
        None | Some(Tree::Null) => false,
        Some(value) => value.as_bool().ok_or_else(|| {
            bad_arg(
                "set",
                "`reproducibility.bytes_reproducible_same_host` must be a boolean",
            )
        })?,
    };

    let record = RenderSetRecord {
        plan_frame_count,
        frames,
        identity,
        assets,
        declared_set_digest_hex,
        pair_base_digests,
    };
    Ok(Preflight::Prepared(Box::new(move |cx, _, _, _| {
        cx.checkpoint()
            .map_err(|e| HandlerFault::Unmapped(e.to_string()))?;
        let receipt =
            check_renderset_with_replay(&record, paired.then_some(measured)).map_err(wm_fault)?;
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
    })))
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

fn prepare_dream_vs_referee(
    req: &ResolvedRequest,
    _: &HandlerContext<'_>,
) -> Result<Preflight, HandlerFault> {
    let model = req
        .args
        .get("model")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("model", "missing model"))?
        .to_owned();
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

    let kin = parse_vehicle_profile(doc.get("vehicle_profile"), "clips")?;
    Ok(Preflight::Prepared(Box::new(move |cx, _, _, _| {
        cx.checkpoint()
            .map_err(|e| HandlerFault::Unmapped(e.to_string()))?;
        let rep =
            evaluate_dream_vs_referee(&model, &candidates, &referee, &kin, mu, &horizons, tol_m)
                .map_err(wm_fault)?;
        let mut horizon_items = Vec::with_capacity(rep.per_horizon.len());
        for hm in rep.per_horizon {
            let mut m = vec![
                ("horizon_s".into(), num_f64(hm.horizon_s)?),
                ("status".into(), Tree::Str(hm.status)),
            ];
            if let Some(v) = hm.ade_m {
                m.push(("ade_m".into(), num_f64(v)?));
                m.push(("interpolation".into(), Tree::Str("linear".into())));
            }
            if let Some(v) = hm.best_of_k_fde_m {
                m.push(("best_of_k_fde_m".into(), num_f64(v)?));
            }
            if let Some(v) = hm.expected_fde_m {
                m.push(("expected_fde_m".into(), num_f64(v)?));
            }
            for (name, value) in [
                ("heading_error_rad", hm.heading_error_rad),
                ("speed_error_mps", hm.speed_error_mps),
                ("expected_heading_error_rad", hm.expected_heading_error_rad),
                ("expected_speed_error_mps", hm.expected_speed_error_mps),
            ] {
                if let Some(v) = value {
                    m.push((name.into(), num_f64(v)?));
                }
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
    })))
}

fn prepare_decode_check(
    req: &ResolvedRequest,
    _: &HandlerContext<'_>,
) -> Result<Preflight, HandlerFault> {
    let model = req
        .args
        .get("model")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("model", "missing model"))?
        .to_owned();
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
    let manifest_has_decoder = if Path::new(&model).is_dir() {
        let man_path = Path::new(&model).join("model_manifest.toml");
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
    let doc_has_decoder = match pert_doc
        .get("has_video_decoder")
        .or_else(|| clip_doc.get("has_video_decoder"))
    {
        None | Some(Tree::Null) => None,
        Some(v) => Some(
            v.as_bool()
                .ok_or_else(|| bad_arg("perturbations", "`has_video_decoder` must be a boolean"))?,
        ),
    };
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

    Ok(Preflight::Prepared(Box::new(move |cx, _, _, _| {
        cx.checkpoint()
            .map_err(|e| HandlerFault::Unmapped(e.to_string()))?;
        let rep = run_decode_check(
            &model,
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
    })))
}

fn prepare_head_refine(
    req: &ResolvedRequest,
    _: &HandlerContext<'_>,
) -> Result<Preflight, HandlerFault> {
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
    let target_tensor = match spec.get("target_tensor") {
        None | Some(Tree::Null) => "head.weight".to_owned(),
        Some(v) => v
            .as_str()
            .ok_or_else(|| bad_arg("suite", "`target_tensor` must be a string"))?
            .to_owned(),
    };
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
        None | Some(Tree::Null) => Vec::new(),
        Some(_) => parse_f64_2d(&spec, "nominal_anchors")?,
    };
    let tikhonov_lambda = opt_finite_f64(&spec, "tikhonov_lambda", 1e-4)?;
    let max_anchor_leakage = opt_finite_f64(&spec, "max_anchor_leakage", 0.05)?;
    let gain = opt_finite_f64(&spec, "gain", 1.0)?;
    let out_path = match spec.get("out") {
        None | Some(Tree::Null) => None,
        Some(v) => Some(
            v.as_str()
                .ok_or_else(|| bad_arg("suite", "`out` must be a path string"))?
                .to_owned(),
        ),
    };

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
    Ok(Preflight::Prepared(Box::new(move |cx, _, _, _| {
        cx.checkpoint()
            .map_err(|e| HandlerFault::Unmapped(e.to_string()))?;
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
        if let Some(out_path) = out_path {
            let encoded = rep
                .refined_archive
                .encode_canonical()
                .map_err(|e| bad_arg("suite", &e.to_string()))?;
            write_regular_no_symlink(&out_path, &encoded, "suite")?;
            members.push(("out_path".into(), Tree::Str(out_path)));
        }
        completed_envelope("wm.head-refine", &Tree::Obj(members), DetClass::D0Exact)
    })))
}

struct ResolvedRolloutBackend {
    model_id: String,
    model_source: &'static str,
    inference_backend: &'static str,
    spec: FrameWindowSpec,
    attached_backend: Option<(Arc<dyn WorldModelBackend>, Vec<String>)>,
    diagnostic_warning_msg: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RolloutBackendMode {
    TrackA,
    DiagnosticPooled,
    DiagnosticSynthetic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RolloutTask {
    LaneKeep,
    ObstacleAvoid,
    CurveEntry,
}

impl RolloutTask {
    fn parse(raw: &str) -> Result<Self, HandlerFault> {
        match raw {
            "lane-keep" => Ok(Self::LaneKeep),
            "obstacle-avoid" => Ok(Self::ObstacleAvoid),
            "curve-entry" => Ok(Self::CurveEntry),
            other => Err(bad_arg(
                "task",
                &format!(
                    "unsupported task `{other}`; expected lane-keep|obstacle-avoid|curve-entry"
                ),
            )),
        }
    }

    const fn as_str(self) -> &'static str {
        match self {
            Self::LaneKeep => "lane-keep",
            Self::ObstacleAvoid => "obstacle-avoid",
            Self::CurveEntry => "curve-entry",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RolloutArm {
    Residual,
    Baseline,
}

impl RolloutArm {
    fn parse(raw: &str) -> Result<Self, HandlerFault> {
        match raw {
            "residual" => Ok(Self::Residual),
            "baseline" => Ok(Self::Baseline),
            other => Err(bad_arg(
                "arm",
                &format!("unsupported arm `{other}`; expected residual|baseline"),
            )),
        }
    }

    const fn as_str(self) -> &'static str {
        match self {
            Self::Residual => "residual",
            Self::Baseline => "baseline",
        }
    }
}

fn prepare_rollout(
    req: &ResolvedRequest,
    _: &HandlerContext<'_>,
) -> Result<Preflight, HandlerFault> {
    let model = req
        .args
        .get("model")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("model", "missing model"))?
        .to_owned();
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
            .filter(|&v| v > 0 && v <= MAX_ROLLOUT_TICKS)
            .ok_or_else(|| {
                bad_arg(
                    "ticks",
                    &format!("expected integer in 1..={MAX_ROLLOUT_TICKS}"),
                )
            })?,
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
    let design = req
        .args
        .get("design")
        .and_then(Tree::as_str)
        .ok_or_else(|| bad_arg("design", "missing design"))?;
    let (design_profile, kinematics) = if design.contains("ackermann") || design.contains("zoo") {
        ("zoo-ackermann", VehicleKinematics::zoo_ackermann())
    } else {
        ("passenger-car", VehicleKinematics::passenger_car())
    };
    let target_speed_mps = match req.args.get("target_speed_mps") {
        None => 10.0_f64,
        Some(node) => node
            .as_f64()
            .filter(|v| v.is_finite() && *v >= 0.0)
            .ok_or_else(|| bad_arg("target_speed_mps", "expected finite non-negative speed"))?,
    };
    let task = match req.args.get("task") {
        None => RolloutTask::LaneKeep,
        Some(node) => {
            let raw = node
                .as_str()
                .ok_or_else(|| bad_arg("task", "expected task string"))?;
            RolloutTask::parse(raw)?
        }
    };
    let arm = match req.args.get("arm") {
        None => RolloutArm::Residual,
        Some(node) => {
            let raw = node
                .as_str()
                .ok_or_else(|| bad_arg("arm", "expected arm string"))?;
            RolloutArm::parse(raw)?
        }
    };
    let render_arg = req.args.get("render").and_then(Tree::as_bool) == Some(true);
    let render_browser = req
        .args
        .get("render_browser")
        .and_then(Tree::as_str)
        .unwrap_or("chromium")
        .to_owned();
    let explicit_render_width = match req.args.get("render_width") {
        None => None,
        Some(node) => {
            let v = node
                .as_int53()
                .and_then(|n| u32::try_from(n).ok())
                .filter(|&w| w > 0)
                .ok_or_else(|| bad_arg("render_width", "expected positive integer render_width"))?;
            Some(v)
        }
    };
    let explicit_render_height = match req.args.get("render_height") {
        None => None,
        Some(node) => {
            let v = node
                .as_int53()
                .and_then(|n| u32::try_from(n).ok())
                .filter(|&h| h > 0)
                .ok_or_else(|| {
                    bad_arg("render_height", "expected positive integer render_height")
                })?;
            Some(v)
        }
    };

    // Validate the head checkpoint BEFORE capability refusal so registered FROB-REF-802
    // argument-validation precedence holds even when UWM-10 is unavailable.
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
    let matching_bias_name = w_name
        .strip_suffix(".weight")
        .map(|p| format!("{p}.bias"))
        .filter(|b| archive.tensors.contains_key(b))
        .or_else(|| {
            let alt = format!("{w_name}_bias");
            archive.tensors.contains_key(&alt).then_some(alt)
        })
        .or_else(|| {
            archive
                .tensors
                .contains_key("bias")
                .then(|| "bias".to_owned())
        });
    let bias = if let Some(bname) = matching_bias_name {
        let bt = &archive.tensors[&bname];
        if bt.shape != vec![rows] {
            return Err(bad_arg(
                "head",
                &format!(
                    "head bias tensor `{bname}` shape {:?} does not match weight rows [{rows}]",
                    bt.shape
                ),
            ));
        }
        let bvals = bt
            .to_f64_vec()
            .map_err(|e| bad_arg("head", &e.to_string()))?;
        if bvals.iter().any(|v| !v.is_finite()) {
            return Err(bad_arg(
                "head",
                &format!("head bias tensor `{bname}` contains non-finite values"),
            ));
        }
        bvals
    } else {
        vec![0.0; rows]
    };

    // Strict renderer environment parsing: never silently ignore a misspelled switch or
    // silently override an explicit `render=true` request.
    let render_env = rollout_env_var("FROB_WM_RENDER_BACKEND");
    let use_visual_renderer = match render_env
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        None => render_arg,
        Some("webgl2") => true,
        Some("kinematic-gym") => {
            if render_arg {
                return Err(bad_arg(
                    "render",
                    "render=true conflicts with FROB_WM_RENDER_BACKEND=kinematic-gym",
                ));
            }
            false
        }
        Some(other) => {
            return Err(bad_arg(
                "FROB_WM_RENDER_BACKEND",
                &format!(
                    "unsupported FROB_WM_RENDER_BACKEND `{other}`; expected webgl2|kinematic-gym"
                ),
            ));
        }
    };

    // Strict rollout backend selection: ordinary requests without UWM-10's registered RGB
    // policy-camera visual controller refuse with FROB-REF-724 instead of silently substituting
    // SyntheticMockWorldModel or pooled gym observations.
    let backend_env = rollout_env_var("FROB_WM_ROLLOUT_BACKEND");
    let backend_mode = match backend_env
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        None => {
            return Err(rollout_unavailable(
                "/mechanism",
                "wm.rollout.uwm10-rgb-policy-camera",
                &format!(
                    "requested model `{model}` without UWM-10 registered RGB policy camera and visual controller path"
                ),
                "UWM-10 registered RGB policy camera + live visual world-model controller (no silent pooled or synthetic substitution)",
            ));
        }
        Some("track-a") => RolloutBackendMode::TrackA,
        Some("diagnostic-pooled") => RolloutBackendMode::DiagnosticPooled,
        Some("diagnostic-synthetic") => RolloutBackendMode::DiagnosticSynthetic,
        Some(other) => {
            return Err(bad_arg(
                "FROB_WM_ROLLOUT_BACKEND",
                &format!(
                    "unsupported FROB_WM_ROLLOUT_BACKEND `{other}`; expected track-a|diagnostic-pooled|diagnostic-synthetic"
                ),
            ));
        }
    };

    let default_diag_spec = FrameWindowSpec {
        num_frames: 4,
        fps_num: 10,
        fps_den: 1,
        width: if use_visual_renderer {
            explicit_render_width.unwrap_or(160)
        } else {
            64
        },
        height: if use_visual_renderer {
            explicit_render_height.unwrap_or(120)
        } else {
            64
        },
        pad_policy: PadPolicy::RepeatFirst,
    };

    let resolved = match backend_mode {
        RolloutBackendMode::TrackA => {
            if !Path::new(&model).is_dir() {
                return Err(rollout_unavailable(
                    "/model",
                    "wm.rollout.track-a-checkpoint",
                    &format!(
                        "model `{model}` is not a local verified checkpoint directory for FROB_WM_ROLLOUT_BACKEND=track-a"
                    ),
                    "verified local live checkpoint directory (config.json + pinned weights in model_license.toml)",
                ));
            }
            let loaded =
                load_and_verify_bundle(&model, DEFAULT_ADMITTED_LICENSES).map_err(wm_fault)?;
            if loaded.manifest.backend_hint != "track-a" {
                return Err(wm_fault(WorldModelError::ManifestCorrupt {
                    detail: "manifest backend_hint must be track-a for track-a rollout".to_owned(),
                }));
            }
            if !is_live_checkpoint_dir(&loaded.bundle_dir) {
                return Err(rollout_unavailable(
                    "/model",
                    "wm.rollout.track-a-checkpoint",
                    &format!(
                        "bundle `{model}` has no live checkpoint config.json; track-a refuses hidden synthetic worker substitution"
                    ),
                    "live Track-A checkpoint directory with pinned config.json (or explicit FROB_WM_ROLLOUT_BACKEND=diagnostic-synthetic)",
                ));
            }
            verify_checkpoint_runtime(&loaded)?;
            let spec = FrameWindowSpec {
                num_frames: loaded.manifest.num_frames,
                fps_num: loaded.manifest.fps_num,
                fps_den: loaded.manifest.fps_den,
                width: loaded.manifest.frame_width,
                height: loaded.manifest.frame_height,
                pad_policy: PadPolicy::RepeatFirst,
            };
            let taps = loaded.manifest.tap_layers.clone();
            let cfg = build_track_a_subprocess_config(
                Some(&loaded.bundle_dir),
                loaded
                    .manifest
                    .release_facts
                    .worker_script_blake3
                    .as_deref(),
                loaded.manifest.latent_dim,
                loaded.model_weight_id.clone(),
                spec.clone(),
                unique_cli_scratch_dir(),
                None,
            )?;
            let cache_dir = env::temp_dir().join("frob-wm-cli-cache");
            let backend: Arc<dyn WorldModelBackend> =
                Arc::new(SubprocessWorldModel::new(cfg, cache_dir).map_err(wm_fault)?);
            ResolvedRolloutBackend {
                model_id: loaded.manifest.model_id,
                model_source: "verified-bundle",
                inference_backend: "track-a",
                spec,
                attached_backend: Some((backend, taps)),
                diagnostic_warning_msg: "wm.rollout ran in track-a development/diagnostic mode behind kinematic audit (UWM-10 registered RGB policy camera gate remains open; no-claim)",
            }
        }
        RolloutBackendMode::DiagnosticPooled => {
            if Path::new(&model).is_dir() {
                let loaded =
                    load_and_verify_bundle(&model, DEFAULT_ADMITTED_LICENSES).map_err(wm_fault)?;
                let spec = FrameWindowSpec {
                    num_frames: loaded.manifest.num_frames,
                    fps_num: loaded.manifest.fps_num,
                    fps_den: loaded.manifest.fps_den,
                    width: loaded.manifest.frame_width,
                    height: loaded.manifest.frame_height,
                    pad_policy: PadPolicy::RepeatFirst,
                };
                ResolvedRolloutBackend {
                    model_id: loaded.manifest.model_id,
                    model_source: "verified-bundle-uninvoked",
                    inference_backend: "diagnostic-pooled-none",
                    spec,
                    attached_backend: None,
                    diagnostic_warning_msg: "wm.rollout ran in explicit diagnostic-pooled mode (bundle verified for window spec only; no world-model inference; kinematic audit only; no-claim)",
                }
            } else {
                ResolvedRolloutBackend {
                    model_id: model.to_owned(),
                    model_source: "diagnostic-token",
                    inference_backend: "diagnostic-pooled-none",
                    spec: default_diag_spec,
                    attached_backend: None,
                    diagnostic_warning_msg: "wm.rollout ran in explicit diagnostic-pooled mode (pooled gym observation; no world-model inference; kinematic audit only; no-claim)",
                }
            }
        }
        RolloutBackendMode::DiagnosticSynthetic => {
            if Path::new(&model).is_dir() {
                let loaded =
                    load_and_verify_bundle(&model, DEFAULT_ADMITTED_LICENSES).map_err(wm_fault)?;
                let spec = FrameWindowSpec {
                    num_frames: loaded.manifest.num_frames,
                    fps_num: loaded.manifest.fps_num,
                    fps_den: loaded.manifest.fps_den,
                    width: loaded.manifest.frame_width,
                    height: loaded.manifest.frame_height,
                    pad_policy: PadPolicy::RepeatFirst,
                };
                let taps = loaded.manifest.tap_layers.clone();
                let backend: Arc<dyn WorldModelBackend> = Arc::new(SyntheticMockWorldModel::new(
                    spec.clone(),
                    loaded.manifest.latent_dim.max(1),
                ));
                ResolvedRolloutBackend {
                    model_id: loaded.manifest.model_id,
                    model_source: "verified-bundle-synthetic-mock",
                    inference_backend: "diagnostic-synthetic-mock",
                    spec,
                    attached_backend: Some((backend, taps)),
                    diagnostic_warning_msg: "wm.rollout ran in explicit diagnostic-synthetic mode (SyntheticMockWorldModel; bundle weights not executed; kinematic audit only; no-claim)",
                }
            } else {
                let backend: Arc<dyn WorldModelBackend> =
                    Arc::new(SyntheticMockWorldModel::new(default_diag_spec.clone(), 16));
                ResolvedRolloutBackend {
                    model_id: model.to_owned(),
                    model_source: "diagnostic-token",
                    inference_backend: "diagnostic-synthetic-mock",
                    spec: default_diag_spec,
                    attached_backend: Some((backend, vec!["blocks.11".to_owned()])),
                    diagnostic_warning_msg: "wm.rollout ran in explicit diagnostic-synthetic mode (SyntheticMockWorldModel; kinematic audit only; no-claim)",
                }
            }
        }
    };
    let ResolvedRolloutBackend {
        model_id,
        model_source,
        inference_backend,
        spec,
        attached_backend,
        diagnostic_warning_msg,
    } = resolved;

    // Baseline arm disables the learned residual while preserving head schema validation
    // and reported head_weight_id so baseline-vs-residual A/B runs share identical setup.
    let head = match arm {
        RolloutArm::Residual => DenseLayer {
            name: w_name.clone(),
            weight,
            bias,
            activation: Activation::Linear,
        },
        RolloutArm::Baseline => DenseLayer {
            name: w_name.clone(),
            weight: Matrix::from_vec(rows, cols, vec![0.0; rows * cols])
                .map_err(|e| bad_arg("head", &e.to_string()))?,
            bias: vec![0.0; rows],
            activation: Activation::Linear,
        },
    };

    let eff_render_width = explicit_render_width.unwrap_or(spec.width);
    let eff_render_height = explicit_render_height.unwrap_or(spec.height);
    let mut ctrl = WorldModelController::new(
        model_id,
        head_weight_id,
        spec,
        1,
        head,
        ShieldLimits::default(),
    )
    .map_err(wm_fault)?;
    let has_attached_backend = attached_backend.is_some();
    if let Some((backend, taps)) = attached_backend {
        ctrl = ctrl.with_backend(backend, taps, seed);
    }

    Ok(Preflight::Prepared(Box::new(move |cx, _, _, _| {
        run_rollout(
            cx,
            ctrl,
            ticks,
            seed,
            model,
            design_profile,
            kinematics,
            target_speed_mps,
            task,
            arm,
            use_visual_renderer,
            &render_browser,
            eff_render_width,
            eff_render_height,
            model_source,
            inference_backend,
            diagnostic_warning_msg,
            has_attached_backend,
        )
    })))
}

#[allow(clippy::too_many_arguments)]
fn run_rollout(
    cx: &DispatchCx,
    mut ctrl: WorldModelController,
    ticks: u64,
    seed: u64,
    requested_model: String,
    design_profile: &'static str,
    kinematics: VehicleKinematics,
    target_speed_mps: f64,
    task: RolloutTask,
    arm: RolloutArm,
    use_visual_renderer: bool,
    render_browser: &str,
    eff_render_width: u32,
    eff_render_height: u32,
    model_source: &'static str,
    inference_backend: &'static str,
    diagnostic_warning_msg: &'static str,
    has_attached_backend: bool,
) -> Result<Envelope, HandlerFault> {
    cx.checkpoint()
        .map_err(|e| HandlerFault::Unmapped(e.to_string()))?;

    let seed_lat = if seed == 0 {
        0.0
    } else {
        (((seed % 9) as i64) - 4) as f64 * 0.05
    };
    let mu = 0.85_f64;
    let (initial_pose, lane_half_width_m, obstacles) = match task {
        RolloutTask::LaneKeep => (
            GymPose {
                x_m: 0.0,
                y_m: seed_lat,
                yaw_rad: -0.02 * seed_lat,
                speed_mps: target_speed_mps.clamp(2.0, 4.0),
                t_s: 0.0,
            },
            3.5,
            vec![GymObstacle {
                x_m: 35.0,
                y_m: 1.5,
                radius_m: 0.8,
            }],
        ),
        RolloutTask::ObstacleAvoid => (
            GymPose {
                x_m: 0.0,
                y_m: seed_lat + 0.15,
                yaw_rad: -0.02 * seed_lat,
                speed_mps: target_speed_mps.clamp(2.0, 4.0),
                t_s: 0.0,
            },
            3.5,
            vec![
                GymObstacle {
                    x_m: 12.0,
                    y_m: 0.25,
                    radius_m: 0.8,
                },
                GymObstacle {
                    x_m: 28.0,
                    y_m: -0.6,
                    radius_m: 0.8,
                },
            ],
        ),
        RolloutTask::CurveEntry => (
            GymPose {
                x_m: 0.0,
                y_m: seed_lat + 0.75,
                yaw_rad: 0.18 - 0.02 * seed_lat,
                speed_mps: target_speed_mps.clamp(3.0, 6.0),
                t_s: 0.0,
            },
            3.0,
            vec![GymObstacle {
                x_m: 22.0,
                y_m: -1.2,
                radius_m: 0.9,
            }],
        ),
    };
    let plant = KinematicBicycleGym::new(
        initial_pose,
        kinematics,
        mu,
        lane_half_width_m,
        target_speed_mps,
        obstacles,
    )
    .map_err(wm_fault)?;

    let (gym_rep, renderer_tag) = if use_visual_renderer {
        let capture_script = resolve_workspace_file(
            "FROB_WM_RENDER_SCRIPT",
            "tools/wm_render/capture.mjs",
            "WebGL2 gym render driver",
        )?;
        let cfg = VisualRendererConfig::for_capture_mjs(
            capture_script,
            render_browser,
            eff_render_width,
            eff_render_height,
        )
        .with_capture_rgb(has_attached_backend);
        let mut visual_env = SubprocessVisualGym::spawn(plant, &cfg).map_err(wm_fault)?;
        let renderer = visual_env.renderer.clone();
        let rep = ctrl
            .run_gym_rollout(&mut visual_env, &kinematics, mu, ticks, 0.1)
            .map_err(wm_fault)?;
        (rep, renderer)
    } else {
        let mut sim_env = plant;
        let rep = ctrl
            .run_gym_rollout(&mut sim_env, &kinematics, mu, ticks, 0.1)
            .map_err(wm_fault)?;
        (rep, "kinematic-gym".to_owned())
    };
    let final_pose = gym_rep.poses.last().copied().unwrap_or(GymPose {
        x_m: 0.0,
        y_m: 0.0,
        yaw_rad: 0.0,
        speed_mps: gym_rep.rollout.final_speed_mps,
        t_s: 0.0,
    });
    let physically_lawful = gym_rep.physics_score.is_physically_lawful(1e-6);

    let body = object([
        ("requested_model", Tree::Str(requested_model)),
        ("model", Tree::Str(gym_rep.rollout.model_id)),
        ("model_source", Tree::Str(model_source.to_owned())),
        ("inference_backend", Tree::Str(inference_backend.to_owned())),
        ("diagnostic_mode", Tree::Bool(true)),
        ("audit_source", Tree::Str("kinematic-audit".to_owned())),
        ("task", Tree::Str(task.as_str().to_owned())),
        ("arm", Tree::Str(arm.as_str().to_owned())),
        ("controller_id", Tree::Str(gym_rep.rollout.controller_id)),
        ("head_weight_id", Tree::Str(gym_rep.rollout.head_weight_id)),
        (
            "ticks_completed",
            Tree::Num(gym_rep.rollout.ticks_completed.to_string()),
        ),
        (
            "shield_interventions",
            Tree::Num(gym_rep.rollout.shield_interventions.to_string()),
        ),
        (
            "command_stream_digest",
            Tree::Str(gym_rep.rollout.command_stream_digest),
        ),
        ("final_speed_mps", num_f64(gym_rep.rollout.final_speed_mps)?),
        ("final_x_m", num_f64(final_pose.x_m)?),
        ("final_y_m", num_f64(final_pose.y_m)?),
        ("design_profile", Tree::Str(design_profile.to_owned())),
        ("renderer", Tree::Str(renderer_tag)),
        ("physically_lawful", Tree::Bool(physically_lawful)),
        (
            "ackermann_infeasible",
            Tree::Bool(gym_rep.physics_score.ackermann_infeasible),
        ),
        ("collision_occurred", Tree::Bool(gym_rep.collision_occurred)),
        (
            "min_obstacle_clearance_m",
            num_f64(gym_rep.min_obstacle_clearance_m)?,
        ),
        (
            "max_abs_lateral_error_m",
            num_f64(gym_rep.max_abs_lateral_error_m)?,
        ),
        ("execution_authorized", Tree::Bool(false)),
        ("hardware_safety_signoff", Tree::Bool(false)),
        ("sim_to_real_certified", Tree::Bool(false)),
    ]);
    let reply = completed_envelope("wm.rollout", &body, DetClass::D2PerBackend)?;
    let warning = Warning::new("diagnostic-mode", diagnostic_warning_msg)
        .map_err(|e| HandlerFault::Unmapped(e.to_string()))?;
    Ok(reply.with_warning(warning))
}

#[cfg(test)]
mod tests {
    use super::resolve_worker_invocation_from;

    #[test]
    fn venv_worker_python_routes_via_allowlisted_uv_offline() {
        let args = vec!["worker.py".to_owned(), "--serve".to_owned()];
        let (prog, full_args) = resolve_worker_invocation_from(
            Some("/Users/example/projects/badas3/.venv/bin/python"),
            true,
            None,
            None,
            args.clone(),
        );
        assert_eq!(prog, "uv");
        assert_eq!(
            full_args,
            vec![
                "run",
                "--offline",
                "--no-project",
                "--python",
                "/Users/example/projects/badas3/.venv/bin/python",
                "worker.py",
                "--serve",
            ]
        );

        let (plain_prog, plain_args) =
            resolve_worker_invocation_from(Some("python3"), false, None, None, args);
        assert_eq!(plain_prog, "python3");
        assert_eq!(plain_args, vec!["worker.py", "--serve"]);
    }

    #[test]
    fn track_a_subprocess_config_routes_hf_checkpoint_and_synthetic() {
        use std::{env, fs};

        use frob_core::id::hash_blob;
        use frob_weights::WeightId;
        use frob_worldmodel::{FrameWindowSpec, PadPolicy};

        let root = env::temp_dir().join(format!("frob-wm-cfg-test-{}", std::process::id()));
        let hf_dir = root.join("hf-badas");
        let syn_dir = root.join("syn-bundle");
        fs::create_dir_all(&hf_dir).unwrap();
        fs::create_dir_all(&syn_dir).unwrap();
        fs::write(hf_dir.join("config.json"), b"{}").unwrap();
        fs::write(hf_dir.join("model.safetensors"), b"ST").unwrap();

        let spec = FrameWindowSpec {
            num_frames: 4,
            fps_num: 10,
            fps_den: 1,
            width: 32,
            height: 32,
            pad_policy: PadPolicy::RepeatFirst,
        };
        let wid = WeightId::from_hex_str(&hash_blob(b"test-wm").to_hex()).unwrap();

        let hf_cfg = super::build_track_a_subprocess_config(
            Some(&hf_dir),
            None,
            16,
            wid.clone(),
            spec.clone(),
            root.join("scratch-hf"),
            None,
        )
        .unwrap();
        assert_eq!(hf_cfg.watchdog_timeout_ms, 180_000);
        assert!(hf_cfg.args.contains(&"nexar-hf".to_owned()));
        assert!(hf_cfg.args.contains(&"--model-dir".to_owned()));

        let syn_cfg = super::build_track_a_subprocess_config(
            Some(&syn_dir),
            None,
            16,
            wid,
            spec,
            root.join("scratch-syn"),
            None,
        )
        .unwrap();
        assert_eq!(syn_cfg.watchdog_timeout_ms, 15_000);
        assert!(syn_cfg.args.contains(&"synthetic".to_owned()));
        assert!(syn_cfg.args.contains(&"16".to_owned()));

        let _ = fs::remove_dir_all(&root);
    }
}
