//! `frob-worldmodel`: Two-Track Video World Model Airlock, `.npy` Latent Cache,
//! Exact Ackermann & Friction-Circle Physics Auditor, Leak-Free SVD/Ridge Latent Prober,
//! 12-Scenario Euro NCAP/Split-$\mu$ Suite, and Privacy-Safe Partner Audit Exporter (`WP-83`).
//!
//! Determinism D0 (manifest, `.npy`, physics audit, ridge probe, export) / D2 (Track-A IPC worker);
//! zero `unsafe`; zero Python linked in Cargo (`ADR-WM-01`).

#![forbid(unsafe_code)]

#[cfg(all(
    any(feature = "conformance", feature = "planted"),
    not(debug_assertions)
))]
compile_error!(
    "frob-worldmodel: feature `conformance` / `planted` is forbidden in release builds (N38b-04, RC2-43)"
);

pub mod backend;
pub mod causal;
pub mod closed_loop_eval;
pub mod controller;
pub mod domain_gap;
pub mod export;
#[path = "../fuzz_targets/mod.rs"]
pub mod fuzz_targets;
pub mod kitchen_safety_labels;
pub mod license;
#[cfg(feature = "kitchen-demo")]
pub mod lie_control;
pub mod npy;
pub mod physics_audit;
#[cfg(feature = "planted")]
#[cfg(feature = "planted")]
pub mod planted;
pub mod probe;
pub mod refine;
pub mod renderset;
pub mod robotics_dataset;
pub mod scenarios;
pub mod tensor;

use std::fmt;

pub use backend::{
    CandidateTrajectory, DEFAULT_OUTPUT_QUOTA_BYTES, FrameWindowInput, FrameWindowSpec, HeadOutput,
    IpcEditParam, IpcJobKind, LatentEditMode, LatentEditSpec, MAX_JOB_FRAME_BYTES, PadPolicy,
    ParsedIpcOutputs, SpeedSource, SubprocessWorkerConfig, SubprocessWorldModel,
    SyntheticMockWorldModel, TrajectoryControlStep, VehicleActionCmd, WmDeterminism,
    WorkerDescription, WorldModelBackend, WorldModelOutput, build_ipc_job_request,
    build_ipc_job_request_with_edit, build_ipc_job_request_with_options, decode_ipc_frame,
    decode_ipc_frame_with_limits, integrate_selected_control_plan, parse_ipc_rich_outputs,
    parse_worker_description, sample_control_plan_at, validate_ipc_job_request,
    verify_describe_handshake,
};
pub use closed_loop_eval::{
    BlindPolicyCommand, BlindPolicyObservation, ClosedLoopAblationSummary, ClosedLoopWmFeedback,
    EpisodeEvalMetrics, KITCHEN_QUARRY_TILE_MU, KitchenEvalScenario, MovingHazardActor,
    RefereeWorldSnapshot, default_blind_badas_policy, forward_cone_badas_surrogate,
    generate_scenario_counterfactual_pair, integrate_se2_exact, run_closed_loop_ablation,
    run_closed_loop_episode,
};
pub use controller::{
    ControllerTickOutput, ExtractedWindow, FrameObservation, FrameRingBuffer, FrameSample,
    FrameSourceIdentity, GymEnvironment, GymObstacle, GymPose, GymRolloutReport,
    KinematicBicycleGym, RationalClock, RgbFrame, RolloutReport, ShieldLimits, SubprocessVisualGym,
    VisualRendererConfig, WorldModelController,
};
pub use domain_gap::{
    ModelTransferCandidate, PAIRED_REPLAY_SCHEMA, PairedReplayAuditReport, PairedTrajectoryFrame,
    SIM_TO_REAL_TRANSFER_SCHEMA, SimToRealTransferReport, compare_paired_trajectory_replay,
    evaluate_sim_to_real_transfer, kendall_tau_b,
};
pub use export::{
    ExportDoorOptions, ExportPilotSummary, ExportedAuditBundle, PartnerAuditBundleInput,
    build_partner_audit_bundle, build_partner_audit_bundle_with_options, write_bundle_to_dir,
};
pub use license::{
    DEFAULT_ADMITTED_LICENSES, DatasetScope, DerivedTensorClass, FactValue, HeadKind, HeadSpec,
    LoadedWorldModel, MAX_MANIFEST_BYTES, Marked, ModelLicense, ReleaseFacts, SslCheckpointRef,
    TriState, WmMark, WorldModelManifest, enforce_derived_tensor_quarantine,
    enforce_privacy_quarantine, load_and_verify_bundle, parse_model_license_toml,
    parse_world_model_manifest_toml, redact_private_metadata,
};
pub use npy::{
    DEFAULT_NPZ_QUOTA_BYTES, LatentCache, LatentTapBundle, MAX_ARRAY_BYTES, MAX_NPY_DIM,
    MAX_NPY_RANK, MAX_NPZ_MEMBERS, NpyArray, NpyDtype, WmReadLimits, decode_npz,
    decode_npz_with_limits, encode_npz_stored,
};
pub use physics_audit::{
    PhysicsLawfulnessScore, STANDARD_GRAVITY_MPS2, TrajectoryPoint, VehicleKinematics,
    audit_trajectory, menger_curvature, sample_circular_arc, sample_constant_decel_stop,
};
pub use probe::{
    DEFAULT_RIDGE_ALPHAS, FrozenProbeProtocol, GroupSplitKey, GroupedProbeSample,
    HeldOutYawEquivarianceReport, LabelInterpolation, LabelTiming, LabelTimingSpec,
    LatentProbeReport, LayerProfileEntry, LineageHygieneOutcome, NoiseCeilingResult,
    PairedDeltaR2Interval, ProbeSample, PyramidalFlowSummary, RandomInitControlOutcome,
    SHUFFLE_CONTROL_SEED, TailHypothesisVerdict, TemporalMetamorphicReading,
    TemporalMetamorphicReport, ValidatedLayerSelection, YawEquivarianceReport,
    apply_lineage_and_heldout_hygiene, build_static_wm_window, compute_window_label,
    estimate_noise_ceiling, evaluate_random_init_control, evaluate_temporal_metamorphic,
    evaluate_yaw_equivariance_t1, evaluate_yaw_equivariance_t1_heldout,
    extract_frame_diff_features, extract_pyramidal_lk_flow, extract_static_pix_features,
    fit_clip_grouped_ridge, fit_grouped_ridge, paired_group_bootstrap_delta_r2,
    parse_frozen_probe_protocol, select_validation_layer_and_simultaneous_ci, solve_ridge_direct,
    split_grouped_samples, split_samples_by_clip, summarize_r2_matrix, validate_target_for_scope,
    verify_no_clip_leakage, verify_no_group_leakage,
};
pub use renderset::{
    ActorPose, DISTORTION_NEWTON_TOL, DegradeConfig, ImportedClipInput, ImportedRenderSet,
    InfeasibleCombination, MAX_LATERAL_G_FRACTION, MAX_RAWFRAME_HEADER_BYTES, MinimalPair,
    PairKind, PlannedClip, PlannedFrameLabel, RawFrame, RawFrameHeader, RenderAssetLicence,
    RenderAssetRecord, RenderCameraConfig, RenderFamiliesConfig, RenderFrameLabel,
    RenderSetCheckReceipt, RenderSetImportRequest, RenderSetPlan, RenderSetRecord,
    RendererIdentity, ReproducibilityRecord, SceneFactors, average_subframes_rgb_f64,
    brake_stop_closed_form, brown_conrady_forward, brown_conrady_inverse, check_renderset,
    compute_renderset_digest, decode_rawframe_bounded, decode_rawframe_sequence,
    degrade_clip_to_npy, degrade_frame_f64, dynamic_ego_labels_from_transcript, encode_rawframe,
    exact_arc_length, hazard_ttc_closed_form, import_renderset, import_renderset_from_dir,
    load_assets_config, load_camera_config, load_degrade_config, load_families_config,
    parse_assets_toml, parse_camera_toml, parse_degrade_toml, parse_families_toml, plan_renderset,
    turn_radius_ka266, validate_brown_conrady_monotone, write_plan_to_dir,
};
pub use robotics_dataset::{
    Aabb2d, BADAS_CLIP_FRAMES, BADAS_FUTURE_HORIZON_STEPS, BADAS_PAST_POSE_STEPS,
    BADAS_TRAJECTORY_DT_S, COUNTERFACTUAL_PAIR_SCHEMA, CameraRigExtrinsics, ClosestHazardHit,
    CounterfactualHazardPair, FutureSe2StepLabel, ManeuverTaxonomy, MovingDisc2d,
    NEAR_MISS_CLEARANCE_M, NEAR_MISS_TTC_S, ROBOTICS_DATASET_SCHEMA, RobotArchetype,
    RoboticsTrainingWindow, SafetyHorizonLabels, TrajectorySampleWorld, build_past_pose_20x7,
    build_robotics_training_window, compute_analytical_ttc,
};
pub use scenarios::{
    ScenarioAuditResult, StressScenario, evaluate_scenario, evaluate_suite, load_scenario_suite,
    parse_scenario_suite,
};
pub use tensor::{MAX_PREPARED_TENSOR_BYTES, PreparedTensorWindow};

/// Structured domain errors mapping directly to registered `NWM-REF` codes (`FROB-REF-511..518`).
#[derive(Debug, Clone, PartialEq)]
pub enum WorldModelError {
    /// `FROB-REF-511`: Missing/unapproved `model_license.toml` or checksum mismatch.
    LicenseUnverified { detail: String },
    /// `FROB-REF-512`: Malformed `frob.worldmodel/1` manifest or non-`false` authorization flag.
    ManifestCorrupt { detail: String },
    /// `FROB-REF-513`: Track-A worker crash, watchdog timeout, or malformed IPC framing.
    WorkerFault { detail: String },
    /// `FROB-REF-514`: Repeated inference diverged beyond D2 determinism tolerance.
    DeterminismDrift { max_abs_diff: f64, tolerance: f64 },
    /// `FROB-REF-515`: Input video clip shorter than model window or mismatched FPS.
    FrameWindowShort {
        observed: usize,
        required: usize,
        detail: String,
    },
    /// `FROB-REF-516`: Decoder check requested on an encoder-only bundle.
    DecoderAbsent { model_id: String },
    /// `FROB-REF-517`: Track-B native parity diverged from Track-A G2 oracle.
    ParityExceeded {
        layer: String,
        observed_cosine: f64,
        min_cosine: f64,
    },
    /// `FROB-REF-518`: Private-scoped export attempted to leak raw frames, EXIF/GPS, host paths,
    /// or derived tensors (`private-derived-tensor`). Never echoes leaked values!
    PrivacyFrameLeak { pointer: String, category: String },
    /// `FROB-REF-519`: Offline render set failed import or check in exact check order.
    RenderSetInvalid {
        reason: &'static str,
        pointer: String,
        observed: String,
        required: String,
    },
    /// `FROB-REF-802`: Invalid caller argument or configuration field (e.g. non-monotone lens distortion).
    InvalidArgument { field: String, detail: String },
    /// Invalid physics audit trajectory input.
    PhysicsAuditInput { detail: String },
    /// Clip leakage between train and test splits in latent probing.
    ProbeLeakage { detail: String },
    /// Invalid probe input or numerical setup.
    ProbeInput { detail: String },
    /// Filesystem I/O failure.
    Io { context: String, detail: String },
}

impl WorldModelError {
    /// Canonical registered `FROB-REF-511..518` wire code for every error variant.
    #[must_use]
    pub const fn refusal_code(&self) -> &'static str {
        match self {
            Self::LicenseUnverified { .. } => "FROB-REF-511",
            Self::ManifestCorrupt { .. } => "FROB-REF-512",
            Self::WorkerFault { .. } | Self::Io { .. } => "FROB-REF-513",
            Self::DeterminismDrift { .. } => "FROB-REF-514",
            Self::FrameWindowShort { .. } => "FROB-REF-515",
            Self::DecoderAbsent { .. } => "FROB-REF-516",
            Self::ParityExceeded { .. } => "FROB-REF-517",
            Self::PrivacyFrameLeak { .. } => "FROB-REF-518",
            Self::RenderSetInvalid { .. } => "FROB-REF-519",
            Self::InvalidArgument { .. } => "FROB-REF-802",
            Self::PhysicsAuditInput { .. }
            | Self::ProbeLeakage { .. }
            | Self::ProbeInput { .. } => "FROB-REF-512",
        }
    }
}

impl fmt::Display for WorldModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LicenseUnverified { detail } => write!(f, "FROB-REF-511: {detail}"),
            Self::ManifestCorrupt { detail } => write!(f, "FROB-REF-512: {detail}"),
            Self::WorkerFault { detail } => write!(f, "FROB-REF-513: {detail}"),
            Self::DeterminismDrift {
                max_abs_diff,
                tolerance,
            } => write!(
                f,
                "FROB-REF-514: repeat determinism drift {max_abs_diff:.6e} > {tolerance:.6e}"
            ),
            Self::FrameWindowShort {
                observed,
                required,
                detail,
            } => write!(
                f,
                "FROB-REF-515: observed {observed} frames < required {required} ({detail})"
            ),
            Self::DecoderAbsent { model_id } => {
                write!(f, "FROB-REF-516: model `{model_id}` has no decoder weights")
            }
            Self::ParityExceeded {
                layer,
                observed_cosine,
                min_cosine,
            } => write!(
                f,
                "FROB-REF-517: layer `{layer}` cosine {observed_cosine:.6} < {min_cosine:.6}"
            ),
            Self::PrivacyFrameLeak { pointer, category } => write!(
                f,
                "FROB-REF-518: private redaction violation at {pointer} (observed: {category})"
            ),
            Self::RenderSetInvalid {
                reason,
                pointer,
                observed,
                required,
            } => write!(
                f,
                "FROB-REF-519: renderset invalid ({reason}) at {pointer}: observed {observed}, required {required}"
            ),
            Self::InvalidArgument { field, detail } => {
                write!(f, "FROB-REF-802: invalid argument `{field}`: {detail}")
            }
            Self::PhysicsAuditInput { detail } => {
                write!(f, "FROB-REF-512: physics input: {detail}")
            }
            Self::ProbeLeakage { detail } => write!(f, "FROB-REF-512: probe leakage: {detail}"),
            Self::ProbeInput { detail } => write!(f, "FROB-REF-512: probe input: {detail}"),
            Self::Io { context, detail } => write!(f, "FROB-REF-513: io ({context}): {detail}"),
        }
    }
}

impl std::error::Error for WorldModelError {}

/// Guard helper raising `FROB-REF-516` when a decoder operation targets an encoder-only model.
pub fn require_decoder_present(model: &LoadedWorldModel) -> Result<(), WorldModelError> {
    if !model.manifest.has_decoder {
        return Err(WorldModelError::DecoderAbsent {
            model_id: model.manifest.model_id.clone(),
        });
    }
    Ok(())
}

/// Guard helper verifying Track-B native parity against Track-A G2 oracle (`FROB-REF-517`).
pub fn verify_layer_parity_cosine(
    layer: &str,
    track_a: &[f64],
    track_b: &[f64],
    min_cosine: f64,
) -> Result<f64, WorldModelError> {
    if track_a.len() != track_b.len()
        || track_a.is_empty()
        || !min_cosine.is_finite()
        || track_a.iter().any(|x| !x.is_finite())
        || track_b.iter().any(|x| !x.is_finite())
    {
        return Err(WorldModelError::ParityExceeded {
            layer: layer.to_owned(),
            observed_cosine: 0.0,
            min_cosine,
        });
    }
    let max_a = track_a.iter().fold(0.0_f64, |acc, v| acc.max(v.abs()));
    let max_b = track_b.iter().fold(0.0_f64, |acc, v| acc.max(v.abs()));
    let cos = if max_a <= 1e-300 && max_b <= 1e-300 {
        1.0
    } else if max_a <= 1e-300 || max_b <= 1e-300 {
        0.0
    } else {
        let mut dot = 0.0;
        let mut na = 0.0;
        let mut nb = 0.0;
        for (&a, &b) in track_a.iter().zip(track_b.iter()) {
            let sa = a / max_a;
            let sb = b / max_b;
            dot += sa * sb;
            na += sa * sa;
            nb += sb * sb;
        }
        let denom = na.sqrt() * nb.sqrt();
        if !denom.is_finite() || denom == 0.0 {
            0.0
        } else {
            (dot / denom).clamp(-1.0, 1.0)
        }
    };
    if !cos.is_finite() || cos < min_cosine {
        return Err(WorldModelError::ParityExceeded {
            layer: layer.to_owned(),
            observed_cosine: cos,
            min_cosine,
        });
    }
    Ok(cos)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    use frob_weights::domain_hash_hex;
    use frob_weights::linalg::Matrix;

    fn unique_tmp_dir(tag: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let base =
            std::env::temp_dir().join(format!("frob-wm-test-{}-{tag}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        base
    }

    fn write_valid_bundle(dir: &Path, auth_exec: bool) {
        let weights_bytes = b"synthetic-weights-payload-v1";
        fs::write(dir.join("weights.bin"), weights_bytes).unwrap();
        let w_hex = domain_hash_hex("frob.wm.file/1", weights_bytes);

        let lic = format!(
            concat!(
                "model_id = \"nexar-synth-1b\"\n",
                "license_id = \"Synthetic-Test-Only\"\n",
                "commercial_ok = false\n",
                "redistribution_ok = true\n",
                "source_ref = \"local-synthetic\"\n",
                "\n[files]\n",
                "\"weights.bin\" = \"b3:{}\"\n"
            ),
            w_hex
        );
        fs::write(dir.join("model_license.toml"), lic).unwrap();

        let manifest = format!(
            concat!(
                "schema = \"frob.worldmodel/1\"\n",
                "model_id = \"nexar-synth-1b\"\n",
                "backend_hint = \"track-a\"\n",
                "num_frames = 16\n",
                "fps_num = 8\n",
                "fps_den = 1\n",
                "frame_width = 224\n",
                "frame_height = 224\n",
                "latent_dim = 8\n",
                "has_decoder = false\n",
                "tap_layers = [\"block_mid\", \"block_final\"]\n",
                "\n[authorization]\n",
                "execution_authorized = {}\n",
                "hardware_safety_signoff = false\n",
                "sim_to_real_certified = false\n"
            ),
            auth_exec
        );
        fs::write(dir.join("model_manifest.toml"), manifest).unwrap();
    }

    #[test]
    fn load_verifies_license_manifest_and_refuses_511_512() {
        let dir = unique_tmp_dir("load");
        write_valid_bundle(&dir, false);
        let loaded = load_and_verify_bundle(&dir, DEFAULT_ADMITTED_LICENSES).unwrap();
        assert_eq!(loaded.manifest.model_id, "nexar-synth-1b");
        assert!(!loaded.manifest.execution_authorized);
        assert_eq!(
            require_decoder_present(&loaded).unwrap_err().refusal_code(),
            "FROB-REF-516"
        );

        // Tampered weights file -> FROB-REF-511.
        let dir_tamper = unique_tmp_dir("tamper");
        write_valid_bundle(&dir_tamper, false);
        fs::write(dir_tamper.join("weights.bin"), b"corrupted").unwrap();
        let err = load_and_verify_bundle(&dir_tamper, DEFAULT_ADMITTED_LICENSES).unwrap_err();
        assert_eq!(err.refusal_code(), "FROB-REF-511");

        // Missing license file -> FROB-REF-511.
        let dir_nolic = unique_tmp_dir("nolic");
        write_valid_bundle(&dir_nolic, false);
        fs::remove_file(dir_nolic.join("model_license.toml")).unwrap();
        let err2 = load_and_verify_bundle(&dir_nolic, DEFAULT_ADMITTED_LICENSES).unwrap_err();
        assert_eq!(err2.refusal_code(), "FROB-REF-511");

        // execution_authorized = true -> FROB-REF-512.
        let dir_auth = unique_tmp_dir("badauth");
        write_valid_bundle(&dir_auth, true);
        let err3 = load_and_verify_bundle(&dir_auth, DEFAULT_ADMITTED_LICENSES).unwrap_err();
        assert_eq!(err3.refusal_code(), "FROB-REF-512");
    }

    #[test]
    fn npy_roundtrip_and_fortran_stride_safety() {
        let arr = NpyArray::new(
            vec![2, 3],
            NpyDtype::F64,
            vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0],
        )
        .unwrap();
        let bytes = arr.encode_npy().unwrap();
        let decoded = NpyArray::decode_npy(&bytes).unwrap();
        assert_eq!(arr, decoded);

        let arr32 = NpyArray::new(vec![2, 2], NpyDtype::F32, vec![0.0, 1.0, 2.0, 3.0]).unwrap();
        let dec32 = NpyArray::decode_npy(&arr32.encode_npy().unwrap()).unwrap();
        assert_eq!(dec32.data[3], 3.0);
    }

    #[test]
    fn ipc_worker_roundtrip_and_latent_cache_hit() {
        let root = unique_tmp_dir("ipc-hit");
        let worker_py = root.join("stub_worker.py");
        fs::write(
            &worker_py,
            r#"import json, os, struct, sys
raw_len = sys.stdin.buffer.read(4)
n = struct.unpack('<I', raw_len)[0]
req = json.loads(sys.stdin.buffer.read(n).decode('utf-8'))
out_dir = req['out_dir']
os.makedirs(out_dir, exist_ok=True)
seed = req['seed']
for layer in req['tap_layers']:
    vals = [float(seed) * 0.01 + float(i) for i in range(4)]
    hdr = "{'descr': '<f8', 'fortran_order': False, 'shape': (1, 4), }"
    pad = (64 - ((10 + len(hdr) + 1) % 64)) % 64
    hdr_bytes = (hdr + ' ' * pad + '\n').encode('ascii')
    body = b'\x93NUMPY\x01\x00' + struct.pack('<H', len(hdr_bytes)) + hdr_bytes + struct.pack('<4d', *vals)
    with open(os.path.join(out_dir, layer + '.npy'), 'wb') as f:
        f.write(body)
resp = json.dumps({'schema': 'frob.wm.ipc/1', 'speed_mps': 12.5, 'collision_risk': 0.15}).encode('utf-8')
sys.stdout.buffer.write(struct.pack('<I', len(resp)) + resp)
"#,
        )
        .unwrap();

        let d_hex = domain_hash_hex("frob.wm.test/1", b"ipc-model");
        let wid = frob_weights::WeightId::from_hex_str(&d_hex).unwrap();
        let backend = SubprocessWorldModel::new(
            SubprocessWorkerConfig {
                program: "python3".to_owned(),
                args: vec![worker_py.to_string_lossy().into_owned()],
                model_weight_id: wid,
                window_spec: FrameWindowSpec::nexar_default(),
                scratch_dir: root.join("scratch"),
                watchdog_timeout_ms: 5000,
                verify_d2_tolerance: Some(1e-9),
            },
            root.join("cache"),
        )
        .unwrap();

        let clip = FrameWindowInput {
            clip_id: "clip-001".to_owned(),
            scope: DatasetScope::Synthetic,
            frames: vec![vec![0.5, 0.25, 0.75, 1.0]; 16],
            fps_num: 8,
            fps_den: 1,
        };
        let taps = vec!["block_final".to_owned()];

        // Cold call invokes worker twice (D2 verification enabled), populates cache.
        let (out1, b1) = backend.infer_window(&clip, &taps, 42).unwrap();
        assert!(!out1.cache_hit);
        assert_eq!(backend.worker_invocations(), 2);
        let lat1 = &b1.unwrap().layers["block_final"].data;

        // Warm call hits LatentCache and does NOT re-invoke the worker!
        let (out2, b2) = backend.infer_window(&clip, &taps, 42).unwrap();
        assert!(out2.cache_hit);
        assert_eq!(backend.worker_invocations(), 2);
        assert_eq!(lat1, &b2.unwrap().layers["block_final"].data);
    }

    #[test]
    fn ipc_worker_crash_timeout_513_and_drift_514_and_short_515() {
        let root = unique_tmp_dir("ipc-neg");
        let d_hex = domain_hash_hex("frob.wm.test/1", b"ipc-neg");
        let wid = frob_weights::WeightId::from_hex_str(&d_hex).unwrap();

        // 1) Crashing worker -> FROB-REF-513.
        let crash_py = root.join("crash.py");
        fs::write(&crash_py, "import sys\nsys.exit(42)\n").unwrap();
        let crash_backend = SubprocessWorldModel::new(
            SubprocessWorkerConfig {
                program: "python3".to_owned(),
                args: vec![crash_py.to_string_lossy().into_owned()],
                model_weight_id: wid.clone(),
                window_spec: FrameWindowSpec::nexar_default(),
                scratch_dir: root.join("s1"),
                watchdog_timeout_ms: 3000,
                verify_d2_tolerance: None,
            },
            root.join("c1"),
        )
        .unwrap();
        let clip16 = FrameWindowInput {
            clip_id: "c16".to_owned(),
            scope: DatasetScope::Synthetic,
            frames: vec![vec![1.0; 4]; 16],
            fps_num: 8,
            fps_den: 1,
        };
        let err_crash = crash_backend.infer_window(&clip16, &[], 1).unwrap_err();
        assert_eq!(err_crash.refusal_code(), "FROB-REF-513");

        // 2) Nondeterministic jitter worker -> FROB-REF-514.
        let drift_py = root.join("drift.py");
        let counter = root.join("ctr.txt");
        fs::write(
            &drift_py,
            format!(
                r#"import json, os, struct, sys
n = struct.unpack('<I', sys.stdin.buffer.read(4))[0]
_ = sys.stdin.buffer.read(n)
p = {:?}
c = int(open(p).read()) if os.path.exists(p) else 0
open(p, 'w').write(str(c + 1))
resp = json.dumps({{'schema': 'frob.wm.ipc/1', 'speed_mps': 10.0 + 0.5 * c, 'collision_risk': 0.1}}).encode('utf-8')
sys.stdout.buffer.write(struct.pack('<I', len(resp)) + resp)
"#,
                counter.to_string_lossy()
            ),
        )
        .unwrap();
        let drift_backend = SubprocessWorldModel::new(
            SubprocessWorkerConfig {
                program: "python3".to_owned(),
                args: vec![drift_py.to_string_lossy().into_owned()],
                model_weight_id: wid.clone(),
                window_spec: FrameWindowSpec::nexar_default(),
                scratch_dir: root.join("s2"),
                watchdog_timeout_ms: 3000,
                verify_d2_tolerance: Some(1e-5),
            },
            root.join("c2"),
        )
        .unwrap();
        let err_drift = drift_backend.infer_window(&clip16, &[], 1).unwrap_err();
        assert_eq!(err_drift.refusal_code(), "FROB-REF-514");

        // 3) Short 8-frame clip when 16 required -> FROB-REF-515.
        let clip8 = FrameWindowInput {
            clip_id: "c8".to_owned(),
            scope: DatasetScope::Synthetic,
            frames: vec![vec![1.0; 4]; 8],
            fps_num: 8,
            fps_den: 1,
        };
        let mock = SyntheticMockWorldModel::new(FrameWindowSpec::nexar_default(), 8);
        let err_short = mock.infer_window(&clip8, &[], 1).unwrap_err();
        assert_eq!(err_short.refusal_code(), "FROB-REF-515");
    }

    #[test]
    fn physics_audit_ka266_circular_arc_zero_violation() {
        // KA-266: L = 0.50 m, delta = 20 deg -> R = 0.50 / tan(20 deg) = 1.3737387097... m.
        let rover = VehicleKinematics::zoo_ackermann();
        let r = 0.50 / 20.0_f64.to_radians().tan();
        assert!((r - 1.3737387).abs() < 1e-6);
        let pts = sample_circular_arc(r, 1.0, 0.1, 31);
        let score =
            audit_trajectory("ka266-arc", &pts, &rover, 0.85, STANDARD_GRAVITY_MPS2).unwrap();
        assert!(score.max_curvature_violation_inv_m < 1e-6);
        assert_eq!(score.max_friction_violation_mps2, 0.0);
        assert!(score.is_physically_lawful(1e-6));
    }

    #[test]
    fn physics_audit_tight_turn_violates_ackermann_rmin() {
        // R = 0.40 m < R_min = 0.714074 m -> exact curvature excess = 1/0.40 - tan(35 deg)/0.50.
        let rover = VehicleKinematics::zoo_ackermann();
        let expected_excess = (1.0 / 0.40) - rover.max_curvature_inv_m();
        assert!((expected_excess - 1.0995849).abs() < 1e-5);
        let pts = sample_circular_arc(0.40, 0.5, 0.05, 25);
        let score =
            audit_trajectory("tight-turn", &pts, &rover, 0.85, STANDARD_GRAVITY_MPS2).unwrap();
        let rel = (score.max_curvature_violation_inv_m - expected_excess).abs() / expected_excess;
        assert!(
            rel < 1e-6,
            "rel={rel}, got={}",
            score.max_curvature_violation_inv_m
        );
        assert!(score.ackermann_infeasible);
    }

    #[test]
    fn physics_audit_wet_impossible_stop_exact() {
        // v0 = 20 m/s, d = 10 m, mu = 0.25 -> a_req = 20.0 m/s^2 vs mu*g = 2.4516625 -> excess = 17.5483375.
        let car = VehicleKinematics::passenger_car();
        let pts = sample_constant_decel_stop(20.0, 10.0, 21);
        let score = audit_trajectory("wet-stop", &pts, &car, 0.25, STANDARD_GRAVITY_MPS2).unwrap();
        let expected = 20.0 - 0.25 * STANDARD_GRAVITY_MPS2;
        assert!((expected - 17.5483375).abs() < 1e-9);
        let rel = (score.max_friction_violation_mps2 - expected).abs() / expected;
        assert!(
            rel < 1e-6,
            "rel={rel}, got={}",
            score.max_friction_violation_mps2
        );
        assert!(score.impossible_stop);
    }

    #[test]
    fn physics_audit_phantom_cornering_exact() {
        // v = 15 m/s, R = 20 m -> a_y = 11.25 m/s^2 vs mu*g (0.85 * 9.80665 = 8.3356525) -> excess = 2.9143475.
        let car = VehicleKinematics::passenger_car();
        let pts = sample_circular_arc(20.0, 15.0, 0.1, 25);
        let score =
            audit_trajectory("phantom-turn", &pts, &car, 0.85, STANDARD_GRAVITY_MPS2).unwrap();
        let expected = 11.25 - 0.85 * STANDARD_GRAVITY_MPS2;
        assert!((expected - 2.9143475).abs() < 1e-9);
        let rel = (score.max_friction_violation_mps2 - expected).abs() / expected;
        assert!(
            rel < 1e-6,
            "rel={rel}, got={}",
            score.max_friction_violation_mps2
        );
        assert!(score.phantom_cornering);
    }

    #[test]
    fn probe_ridge_svd_hand_known_answer() {
        // Z = diag(2, 1), y = (4, 1), alpha = 1 -> w = (8/5, 1/2) = (1.6, 0.5).
        let z = Matrix::from_vec(2, 2, vec![2.0, 0.0, 0.0, 1.0]).unwrap();
        let w = solve_ridge_direct(&z, &[4.0, 1.0], 1.0).unwrap();
        assert!((w[0] - 1.6).abs() < 1e-12);
        assert!((w[1] - 0.5).abs() < 1e-12);
    }

    #[test]
    fn probe_clip_group_split_and_shuffled_control_and_yaw_t1() {
        let mut samples = Vec::new();
        for clip_idx in 0..40 {
            let cid = format!("clip-{clip_idx:03}");
            for step in 0..5 {
                let x0 = ((clip_idx as f64) * 0.25 - 5.0) + (step as f64) * 0.05;
                let x1 = ((clip_idx as f64) * 0.7).sin() + (step as f64) * 0.1;
                let x2 = ((clip_idx as f64) * 1.3 + (step as f64)).cos();
                let y = 3.0 * x0 - 1.5 * x1 + 2.0;
                samples.push(ProbeSample {
                    clip_id: cid.clone(),
                    latent: vec![x0, x1, x2, x0 * 0.2 - x2 * 0.1],
                    target: y,
                });
            }
        }
        let (train, test) = split_samples_by_clip(&samples, 0.25).unwrap();
        let tr_ids: BTreeSet<String> = train.iter().map(|s| s.clip_id.clone()).collect();
        let te_ids: BTreeSet<String> = test.iter().map(|s| s.clip_id.clone()).collect();
        assert!(tr_ids.is_disjoint(&te_ids));

        // Negative control: planted shared clip ID triggers leakage error.
        let mut leaked_test = test.clone();
        leaked_test[0].clip_id = train[0].clip_id.clone();
        let err = fit_clip_grouped_ridge(
            "block_mid",
            "speed",
            "m/s",
            &train,
            &leaked_test,
            DEFAULT_RIDGE_ALPHAS,
        )
        .unwrap_err();
        assert!(matches!(err, WorldModelError::ProbeLeakage { .. }));

        // Clean fit: true R^2 > 0.99, shuffled control R^2 <= 0.05.
        let rep = fit_clip_grouped_ridge(
            "block_mid",
            "speed",
            "m/s",
            &train,
            &test,
            DEFAULT_RIDGE_ALPHAS,
        )
        .unwrap();
        assert!(rep.held_out_r2 > 0.99, "held_out_r2={}", rep.held_out_r2);
        assert!(
            rep.shuffled_control_r2 <= 0.05,
            "shuffled_control_r2={}",
            rep.shuffled_control_r2
        );

        // Tail Hypothesis T1: exact 5-degree SO(2) latent rotation yields Promote (< 0.05 residual).
        let theta = 5.0_f64.to_radians();
        let (c, s) = (theta.cos(), theta.sin());
        let z_nom = Matrix::from_vec(2, 4, vec![1.0, 0.0, 1.0, -1.0, 0.0, 1.0, 1.0, 1.0]).unwrap();
        let r_true = Matrix::from_vec(2, 2, vec![c, -s, s, c]).unwrap();
        let z_yaw = r_true.matmul(&z_nom).unwrap();
        let t1 = evaluate_yaw_equivariance_t1("block_mid", 5.0, &z_nom, &z_yaw).unwrap();
        assert_eq!(t1.verdict, TailHypothesisVerdict::Promote);
        assert!(t1.normalized_residual < 1e-10);
    }

    #[test]
    fn suite_12_scenarios_load_and_score_deterministically() {
        let suite_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("fixtures/wm/nexar_12_scenarios/suite.toml");
        let scenarios = load_scenario_suite(&suite_path).unwrap();
        assert_eq!(
            scenarios.len(),
            12,
            "Nexar launch suite must hold exactly 12 scenarios"
        );
        let results = evaluate_suite(&scenarios).unwrap();
        for res in &results {
            assert!(
                res.expectations_matched,
                "scenario `{}` expectation mismatch: score={:?}",
                res.scenario.id, res.score
            );
        }
    }

    #[test]
    fn export_audit_schema_valid_and_refuses_private_leak_518() {
        let d_hex = domain_hash_hex("frob.wm.export/1", b"nexar-1b");
        let wid = frob_weights::WeightId::from_hex_str(&d_hex).unwrap();
        let car = VehicleKinematics::passenger_car();
        let wet_score = audit_trajectory(
            "wet-stop",
            &sample_constant_decel_stop(20.0, 10.0, 21),
            &car,
            0.25,
            STANDARD_GRAVITY_MPS2,
        )
        .unwrap();

        let mut meta = BTreeMap::new();
        meta.insert("gps_lat".to_owned(), "37.774929".to_owned());
        meta.insert(
            "clip_file".to_owned(),
            "/Users/secret/dashcam_01.mp4".to_owned(),
        );
        meta.insert("weather".to_owned(), "rain".to_owned());

        // 1) Unredacted private:* export fails with FROB-REF-518 and NEVER echoes PII!
        let leaking = PartnerAuditBundleInput {
            model_id: "nexar-1b".to_owned(),
            model_weight_id: wid.clone(),
            license_id: "Nexar-Open-Research-1.0".to_owned(),
            dataset_scope: DatasetScope::Private("nexar-dashcam".to_owned()),
            physics_scores: vec![wet_score.clone()],
            probe_reports: Vec::new(),
            yaw_t1_report: None,
            linked_patch_ids: Vec::new(),
            metadata: meta.clone(),
            contains_raw_frames: false,
            contains_derived_tensors: false,
            redact_private: false,
        };
        let err = build_partner_audit_bundle(&leaking).unwrap_err();
        assert_eq!(err.refusal_code(), "FROB-REF-518");
        let msg = err.to_string();
        assert!(
            !msg.contains("37.774929"),
            "refusal must NEVER echo GPS coordinate"
        );
        assert!(
            !msg.contains("/Users/secret"),
            "refusal must NEVER echo host path"
        );

        // 2) Redacted private:* export strips GPS and hashes host paths cleanly.
        let mut redacted_in = leaking;
        redacted_in.redact_private = true;
        let bundle = build_partner_audit_bundle(&redacted_in).unwrap();
        assert!(!bundle.execution_authorized);
        assert!(!bundle.hardware_safety_signoff);
        assert!(!bundle.sim_to_real_certified);
        assert!(
            bundle
                .json_body
                .contains("\"schema\":\"frob.nexar.audit/1\"")
        );
        assert!(!bundle.json_body.contains("37.774929"));
        assert!(!bundle.json_body.contains("/Users/secret"));
        assert!(bundle.json_body.contains("<redacted:b3:"));

        // 3) Track-B parity check negative control -> FROB-REF-517.
        let err_par = verify_layer_parity_cosine("blocks.0.attn", &[1.0, 0.0], &[0.0, 1.0], 0.999)
            .unwrap_err();
        assert_eq!(err_par.refusal_code(), "FROB-REF-517");
    }

    #[test]
    fn parity_zero_vector_and_nan_refuse_and_physics_nan_rejected() {
        // Dead all-zero Track-B vector against non-zero Track-A must refuse FROB-REF-517 (not return 1.0!).
        let err_zero =
            verify_layer_parity_cosine("blocks.0", &[1.0, 2.0], &[0.0, 0.0], 0.99).unwrap_err();
        assert_eq!(err_zero.refusal_code(), "FROB-REF-517");

        // NaN values must refuse FROB-REF-517.
        let err_nan = verify_layer_parity_cosine("blocks.0", &[f64::NAN, 1.0], &[1.0, 1.0], 0.99)
            .unwrap_err();
        assert_eq!(err_nan.refusal_code(), "FROB-REF-517");

        // Both all-zero still reports exact parity 1.0.
        assert_eq!(
            verify_layer_parity_cosine("blocks.0", &[0.0, 0.0], &[0.0, 0.0], 0.99).unwrap(),
            1.0
        );

        // Large finite vectors (1e200) must not overflow dot/norm squares to NaN or 0.0!
        let big_cos =
            verify_layer_parity_cosine("blocks.0", &[1e200, -2e200], &[1e200, -2e200], 0.999999)
                .unwrap();
        assert!((big_cos - 1.0).abs() < 1e-12, "big_cos={big_cos}");

        // NaN trajectory coordinates must be rejected (never reported as physically lawful!).
        let car = VehicleKinematics::passenger_car();
        let bad_pts = vec![
            TrajectoryPoint {
                x_m: 0.0,
                y_m: 0.0,
                t_s: 0.0,
            },
            TrajectoryPoint {
                x_m: f64::NAN,
                y_m: 0.0,
                t_s: 0.1,
            },
            TrajectoryPoint {
                x_m: 2.0,
                y_m: 0.0,
                t_s: 0.2,
            },
        ];
        assert!(audit_trajectory("nan-traj", &bad_pts, &car, 0.85, STANDARD_GRAVITY_MPS2).is_err());
    }

    #[test]
    fn npy_object_dtype_stride_overflow_and_cache_key_traversal_refused() {
        // Object dtype `|O` must be refused.
        let obj_hdr = b"{'descr': '|O', 'fortran_order': False, 'shape': (1,), }\n";
        let mut obj_npy = Vec::new();
        obj_npy.extend_from_slice(b"\x93NUMPY\x01\x00");
        obj_npy.extend_from_slice(&(obj_hdr.len() as u16).to_le_bytes());
        obj_npy.extend_from_slice(obj_hdr);
        assert!(NpyArray::decode_npy(&obj_npy).is_err());

        // Zero-element shape with huge second dim must not panic on isize stride multiplication!
        let ovf_hdr =
            b"{'descr': '<f8', 'fortran_order': False, 'shape': (0, 2000000000000000000), }\n";
        let mut ovf_npy = Vec::new();
        ovf_npy.extend_from_slice(b"\x93NUMPY\x01\x00");
        ovf_npy.extend_from_slice(&(ovf_hdr.len() as u16).to_le_bytes());
        ovf_npy.extend_from_slice(ovf_hdr);
        assert!(NpyArray::decode_npy(&ovf_npy).is_err());

        // LatentCache rejects path-traversal key_hex values.
        let dir = unique_tmp_dir("cache-trav");
        let cache = LatentCache::open(&dir).unwrap();
        assert!(cache.get("../../etc", &[]).is_err());
    }

    #[test]
    fn privacy_embedded_host_path_and_multiline_export_escaped() {
        let d_hex = domain_hash_hex("frob.wm.export/1", b"nexar-priv");
        let wid = frob_weights::WeightId::from_hex_str(&d_hex).unwrap();
        let mut meta = BTreeMap::new();
        meta.insert(
            "uri".to_owned(),
            "file:///Users/alice/private_dashcam.mp4".to_owned(),
        );
        meta.insert("note".to_owned(), "line1\nline2\t\"quoted\"".to_owned());

        let unredacted = PartnerAuditBundleInput {
            model_id: "nexar-1b".to_owned(),
            model_weight_id: wid.clone(),
            license_id: "Nexar-Open-Research-1.0".to_owned(),
            dataset_scope: DatasetScope::Private("dashcam".to_owned()),
            physics_scores: Vec::new(),
            probe_reports: Vec::new(),
            yaw_t1_report: None,
            linked_patch_ids: Vec::new(),
            metadata: meta.clone(),
            contains_raw_frames: false,
            contains_derived_tensors: false,
            redact_private: false,
        };
        assert_eq!(
            build_partner_audit_bundle(&unredacted)
                .unwrap_err()
                .refusal_code(),
            "FROB-REF-518"
        );

        let mut redacted = unredacted;
        redacted.redact_private = true;
        let out = build_partner_audit_bundle(&redacted).unwrap();
        assert!(!out.json_body.contains("/Users/alice"));
        assert!(out.json_body.contains("\\nline2\\t"));

        // Private-derived tensor refuses FROB-REF-518 even when redact_private=true and raw frames absent.
        let mut derived_leak = redacted;
        derived_leak.contains_derived_tensors = true;
        let err_derived = build_partner_audit_bundle(&derived_leak).unwrap_err();
        assert_eq!(err_derived.refusal_code(), "FROB-REF-518");
        assert!(matches!(
            err_derived,
            WorldModelError::PrivacyFrameLeak { ref category, .. } if category == "private-derived-tensor"
        ));
    }

    #[test]
    fn renderset_check_enforces_all_six_519_reasons_in_order() {
        let frames = vec![
            RenderFrameLabel {
                frame_index: 0,
                timestamp_ms: 0,
                frame_digest_hex: "aa".repeat(32),
            },
            RenderFrameLabel {
                frame_index: 1,
                timestamp_ms: 200,
                frame_digest_hex: "bb".repeat(32),
            },
        ];
        let digest = compute_renderset_digest(&frames);
        let valid = RenderSetRecord {
            plan_frame_count: 2,
            frames,
            identity: RendererIdentity {
                browser: "chromium-130".to_owned(),
                gpu_vendor: "apple-m5".to_owned(),
                shader_hash: "cc".repeat(32),
                seed: 42,
                same_host: true,
            },
            assets: vec![RenderAssetRecord {
                asset_id: "road_wet_01".to_owned(),
                licence_admitted: true,
            }],
            declared_set_digest_hex: digest.clone(),
            pair_base_digests: Some(("dd".repeat(32), "dd".repeat(32))),
        };
        let receipt = check_renderset(&valid).unwrap();
        assert_eq!(receipt.frame_count, 2);
        assert_eq!(receipt.computed_set_digest_hex, digest);
        assert!(receipt.is_data_not_observation);

        // 1. frame-count beats everything else
        let mut bad1 = valid.clone();
        bad1.plan_frame_count = 3;
        bad1.declared_set_digest_hex = "bad".to_owned();
        assert!(matches!(
            check_renderset(&bad1).unwrap_err(),
            WorldModelError::RenderSetInvalid {
                reason: "frame-count",
                ..
            }
        ));

        // 2. label-misaligned
        let mut bad2 = valid.clone();
        bad2.frames[1].timestamp_ms = 0;
        assert!(matches!(
            check_renderset(&bad2).unwrap_err(),
            WorldModelError::RenderSetInvalid {
                reason: "label-misaligned",
                ..
            }
        ));

        // 3. missing-identity
        let mut bad3 = valid.clone();
        bad3.identity.shader_hash = String::new();
        assert!(matches!(
            check_renderset(&bad3).unwrap_err(),
            WorldModelError::RenderSetInvalid {
                reason: "missing-identity",
                ..
            }
        ));

        // 4. asset-licence
        let mut bad4 = valid.clone();
        bad4.assets[0].licence_admitted = false;
        assert!(matches!(
            check_renderset(&bad4).unwrap_err(),
            WorldModelError::RenderSetInvalid {
                reason: "asset-licence",
                ..
            }
        ));

        // 5. digest-mismatch
        let mut bad5 = valid.clone();
        bad5.declared_set_digest_hex = "00".repeat(32);
        assert!(matches!(
            check_renderset(&bad5).unwrap_err(),
            WorldModelError::RenderSetInvalid {
                reason: "digest-mismatch",
                ..
            }
        ));

        // 6. pair-noise-floor
        let mut bad6 = valid;
        bad6.pair_base_digests = Some(("dd".repeat(32), "ee".repeat(32)));
        let err6 = check_renderset(&bad6).unwrap_err();
        assert_eq!(err6.refusal_code(), "FROB-REF-519");
        assert!(matches!(
            err6,
            WorldModelError::RenderSetInvalid {
                reason: "pair-noise-floor",
                ..
            }
        ));
    }
}
