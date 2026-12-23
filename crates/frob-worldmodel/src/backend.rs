//! Two-Track World Model Airlock (`UWM-01`, `ADR-WM-01`):
//! - `WorldModelBackend` pure-Rust trait.
//! - `SyntheticMockWorldModel`: deterministic in-process backend explicitly tagged `synthetic`.
//! - `SubprocessWorldModel`: hermetic out-of-process Track-A worker communicating over
//!   length-prefixed canonical JSON (`frob.wm.ipc/1`) + `.npy` buffers in an isolated scratch dir,
//!   with hard wall-time watchdog (`FROB-REF-513`), D2 repeat determinism check (`FROB-REF-514`),
//!   frame-window guard (`FROB-REF-515`), and `LatentCache` hit skipping worker re-invocation.
//!
//! Determinism D0 (synthetic) / D2 (Track-A subprocess); zero `unsafe`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
#[cfg(unix)]
use std::io;
use std::io::{Read, Write};
#[cfg(unix)]
use std::net::Shutdown;
#[cfg(unix)]
use std::os::fd::OwnedFd;
#[cfg(unix)]
use std::os::unix::{fs::MetadataExt, net::UnixStream, process::CommandExt};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

use frob_core::canon::CanonWriter;
use frob_core::id::BlobHasher;
use frob_core::json::{Admitted, Json, Limits, admit};
use frob_weights::{WeightId, domain_hash_hex};

use crate::WorldModelError;
use crate::license::{DatasetScope, HeadKind, WmMark, WorldModelManifest};
use crate::npy::{LatentCache, LatentTapBundle, NpyArray, NpyDtype, WmReadLimits};
use crate::tensor::{MAX_PREPARED_TENSOR_BYTES, PreparedTensorWindow};

/// Maximum legacy one-shot `frob.wm.ipc/1` JSON frame payload size (`16 MiB`).
pub const MAX_IPC_FRAME_BYTES: usize = 16 * 1024 * 1024;
/// Maximum persistent job `frob.wm.ipc/1` JSON frame payload size (`1 MiB`, `UWM-01` §4).
pub const MAX_JOB_FRAME_BYTES: usize = 1024 * 1024;
/// Default output byte quota per worker job (`512 MiB`, `UWM-01` §3).
pub const DEFAULT_OUTPUT_QUOTA_BYTES: u64 = 512 * 1024 * 1024;
/// Maximum `.npy` tap file size read back from a Track-A worker (`256 MiB`, `FROB-REF-513`).
pub const MAX_WORKER_TAP_NPY_BYTES: usize = 256 * 1024 * 1024;
const MAX_WORKER_STDERR_BYTES: usize = 1024 * 1024;
const MAX_JSON_INT53: u64 = 9_007_199_254_740_991;
static IPC_JOB_SEQ: AtomicU64 = AtomicU64::new(0);
/// Total bytes of tap arrays one worker call may return (`512 MiB`).
const MAX_TAP_TOTAL_BYTES: usize = 512 * 1024 * 1024;
static NEXT_CALL_ID: AtomicU64 = AtomicU64::new(0);

/// Policy when an input video clip has fewer frames than `FrameWindowSpec::num_frames`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PadPolicy {
    /// Refuse short frame windows with `FROB-REF-515` (default).
    RefuseShort,
    /// Explicitly repeat the first frame (recorded in run metadata / `ClaimProduct`).
    RepeatFirst,
}

/// Determinism class recorded on a `WorldModelOutput`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WmDeterminism {
    D0,
    D2,
}

impl WmDeterminism {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::D0 => "D0",
            Self::D2 => "D2",
        }
    }
}

/// Temporal & spatial contract of a video world-model input window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameWindowSpec {
    pub num_frames: usize,
    pub fps_num: u32,
    pub fps_den: u32,
    pub width: u32,
    pub height: u32,
    pub pad_policy: PadPolicy,
}

impl FrameWindowSpec {
    /// Nexar BADAS-3.0 nominal 16-frame 2-second window at 8 fps (`UWM-01`).
    #[must_use]
    pub const fn nexar_default() -> Self {
        Self {
            num_frames: 16,
            fps_num: 8,
            fps_den: 1,
            width: 224,
            height: 224,
            pad_policy: PadPolicy::RefuseShort,
        }
    }

    #[must_use]
    pub fn descriptor(&self) -> String {
        format!(
            "f{}@{}x{}@{}/{}fps:{:?}",
            self.num_frames, self.width, self.height, self.fps_num, self.fps_den, self.pad_policy
        )
    }
}

/// Input frame window passed to `WorldModelBackend::infer_window`.
#[derive(Debug, Clone)]
pub struct FrameWindowInput {
    pub clip_id: String,
    pub scope: DatasetScope,
    /// One flat feature/pixel vector per frame (`frames.len()` = observed frame count).
    pub frames: Vec<Vec<f64>>,
    pub fps_num: u32,
    pub fps_den: u32,
}

impl FrameWindowInput {
    /// Content-addressed BLAKE3 digest of this clip's frame payload.
    #[must_use]
    pub fn clip_digest_hex(&self) -> String {
        let mut buf = Vec::new();
        buf.extend_from_slice(self.clip_id.as_bytes());
        buf.push(0);
        buf.extend_from_slice(&(self.frames.len() as u64).to_le_bytes());
        for frame in &self.frames {
            buf.extend_from_slice(&(frame.len() as u64).to_le_bytes());
            for &v in frame {
                buf.extend_from_slice(&v.to_bits().to_le_bytes());
            }
        }
        domain_hash_hex("frob.wm.clip/1", &buf)
    }

    /// Validate against `spec`, applying `PadPolicy::RepeatFirst` or refusing with `FROB-REF-515`.
    pub fn materialize_window(
        &self,
        spec: &FrameWindowSpec,
    ) -> Result<(Vec<Vec<f64>>, bool), WorldModelError> {
        if self.fps_num == 0
            || self.fps_den == 0
            || spec.fps_num == 0
            || spec.fps_den == 0
            || spec.num_frames == 0
        {
            return Err(WorldModelError::FrameWindowShort {
                observed: self.frames.len(),
                required: spec.num_frames,
                detail: format!(
                    "invalid zero FPS or window length: observed {}/{}, required {}/{} (num_frames={})",
                    self.fps_num, self.fps_den, spec.fps_num, spec.fps_den, spec.num_frames
                ),
            });
        }
        if u64::from(self.fps_num) * u64::from(spec.fps_den)
            != u64::from(spec.fps_num) * u64::from(self.fps_den)
        {
            return Err(WorldModelError::FrameWindowShort {
                observed: self.frames.len(),
                required: spec.num_frames,
                detail: format!(
                    "FPS mismatch: observed {}/{}, required {}/{}",
                    self.fps_num, self.fps_den, spec.fps_num, spec.fps_den
                ),
            });
        }
        if self.frames.is_empty() {
            return Err(WorldModelError::FrameWindowShort {
                observed: 0,
                required: spec.num_frames,
                detail: "clip has zero frames".to_owned(),
            });
        }
        if self.frames.len() >= spec.num_frames {
            return Ok((
                self.frames[self.frames.len() - spec.num_frames..].to_vec(),
                false,
            ));
        }
        match spec.pad_policy {
            PadPolicy::RefuseShort => Err(WorldModelError::FrameWindowShort {
                observed: self.frames.len(),
                required: spec.num_frames,
                detail: format!(
                    "clip `{}` has {} frames; model requires {} frames (pass PadPolicy::RepeatFirst explicitly to pad)",
                    self.clip_id,
                    self.frames.len(),
                    spec.num_frames
                ),
            }),
            PadPolicy::RepeatFirst => {
                let mut padded = Vec::with_capacity(spec.num_frames);
                let deficit = spec.num_frames - self.frames.len();
                for _ in 0..deficit {
                    padded.push(self.frames[0].clone());
                }
                padded.extend_from_slice(&self.frames);
                Ok((padded, true))
            }
        }
    }
}

/// Candidate future trajectory emitted by a multi-modal world-model head (e.g., BADAS-3.0 6 modes).
#[derive(Debug, Clone, PartialEq)]
pub struct CandidateTrajectory {
    pub mode_index: usize,
    pub probability: f64,
    /// `[x_m, y_m, t_s]` waypoints.
    pub waypoints: Vec<[f64; 3]>,
}

/// Source of the ego speed fed into BADAS 3.0 trajectory integration and mode ranking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpeedSource {
    /// Video speed head estimate (`speed_head_mps`).
    Head,
    /// External simulator / vehicle sensor speed (`sensor_speed_mps`).
    Sensor,
    /// Few-shot calibrated speed head (`speed_head_mps * speed_factor`).
    FewShot,
}

impl SpeedSource {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Head => "head",
            Self::Sensor => "sensor",
            Self::FewShot => "fewshot",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, WorldModelError> {
        match raw {
            "head" => Ok(Self::Head),
            "sensor" => Ok(Self::Sensor),
            "fewshot" => Ok(Self::FewShot),
            other => Err(WorldModelError::WorkerFault {
                detail: format!(
                    "unsupported BADAS speed_source `{other}`; expected head|sensor|fewshot"
                ),
            }),
        }
    }
}

/// One 100 ms control interval derived from BADAS 3.0 `trajectory_controls[best_mode]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrajectoryControlStep {
    /// Longitudinal acceleration `a` in m/s^2.
    pub accel_mps2: f64,
    /// Path curvature `kappa` in 1/m.
    pub curvature_inv_m: f64,
    /// Incremental heading change `v_prev * kappa * dt` in rad (BADAS stopping-integrator convention).
    pub steering_rad: f64,
    /// Desired forward speed `max(0, v_prev + a * dt)` at the end of this interval in m/s.
    pub target_speed_mps: f64,
}

/// Integrate a BADAS 3.0 selected-mode `[accel_mps2, curvature_inv_m]` sequence into per-interval
/// desired controls, matching BADAS `integrate_forward_stopping` (heading advances with incoming
/// speed and speed clamps at zero after braking).
pub fn integrate_selected_control_plan(
    controls: &[[f64; 2]],
    initial_speed_mps: f64,
    dt_s: f64,
) -> Result<Vec<TrajectoryControlStep>, WorldModelError> {
    if !initial_speed_mps.is_finite() || initial_speed_mps < 0.0 {
        return Err(WorldModelError::InvalidArgument {
            field: "initial_speed_mps".to_owned(),
            detail: format!("initial speed must be finite and >= 0, got {initial_speed_mps}"),
        });
    }
    if !dt_s.is_finite() || dt_s <= 0.0 {
        return Err(WorldModelError::InvalidArgument {
            field: "dt_s".to_owned(),
            detail: format!("dt_s must be finite and > 0, got {dt_s}"),
        });
    }
    let mut speed = initial_speed_mps;
    let mut plan = Vec::with_capacity(controls.len());
    for &[accel_mps2, curvature_inv_m] in controls {
        if !accel_mps2.is_finite() || !curvature_inv_m.is_finite() {
            return Err(WorldModelError::WorkerFault {
                detail: "trajectory_controls contained non-finite (accel, curvature)".to_owned(),
            });
        }
        let steering_rad = speed * curvature_inv_m * dt_s;
        speed = (speed + accel_mps2 * dt_s).max(0.0);
        if !steering_rad.is_finite() || !speed.is_finite() {
            return Err(WorldModelError::WorkerFault {
                detail: "integrated trajectory control plan overflowed finite range".to_owned(),
            });
        }
        plan.push(TrajectoryControlStep {
            accel_mps2,
            curvature_inv_m,
            steering_rad,
            target_speed_mps: speed,
        });
    }
    Ok(plan)
}

/// Sample a BADAS selected-mode control plan at `elapsed_s = now_s - capture_time_s`, accounting
/// for capture/queue/inference latency. Returns `None` when `elapsed_s` is negative or past horizon.
#[must_use]
pub fn sample_control_plan_at(
    plan: &[TrajectoryControlStep],
    dt_s: f64,
    elapsed_s: f64,
) -> Option<(usize, TrajectoryControlStep)> {
    if plan.is_empty()
        || !dt_s.is_finite()
        || dt_s <= 0.0
        || !elapsed_s.is_finite()
        || elapsed_s < 0.0
    {
        return None;
    }
    let raw_idx = ((elapsed_s + 1e-9) / dt_s).floor();
    if raw_idx < 0.0 || raw_idx >= plan.len() as f64 {
        return None;
    }
    let idx = raw_idx as usize;
    plan.get(idx).copied().map(|step| (idx, step))
}

/// Optional vehicle control head prediction (`steer_rad`, `throttle`, `brake`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VehicleActionCmd {
    pub steer_rad: f64,
    pub throttle: f64,
    pub brake: f64,
}

/// Named head output emitted by a world-model backend (`UWM-01` §3).
#[derive(Debug, Clone, PartialEq)]
pub struct HeadOutput {
    pub name: String,
    pub kind: HeadKind,
    pub shape: Vec<usize>,
    pub values: Vec<f64>,
}

/// Closed, versioned allowlist of `frob.wm.ipc/1` worker job kinds (`UWM-01` §3, `N37-14`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IpcJobKind {
    Describe,
    Infer,
    InferEdit,
    Shutdown,
}

/// Supported causal activation intervention modes for `frob.wm.ipc/1` `infer-edit` (`UWM-04`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LatentEditMode {
    Add,
    Erase,
    Affine,
}

impl LatentEditMode {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::Erase => "erase",
            Self::Affine => "affine",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, WorldModelError> {
        match raw {
            "add" => Ok(Self::Add),
            "erase" => Ok(Self::Erase),
            "affine" => Ok(Self::Affine),
            other => Err(WorldModelError::WorkerFault {
                detail: format!(
                    "unsupported latent edit mode `{other}`; expected add|erase|affine"
                ),
            }),
        }
    }
}

/// Typed causal activation intervention passed over `frob.wm.ipc/1` `infer-edit` (e.g. BADAS 3.0 write taps).
#[derive(Debug, Clone, PartialEq)]
pub struct LatentEditSpec {
    pub tap: String,
    pub mode: LatentEditMode,
    pub direction: Vec<f64>,
    pub scale: f64,
    pub bias: f64,
}

/// Wire-level scratch-relative reference for `params.edit` inside `build_ipc_job_request_with_edit`.
#[derive(Debug, Clone, Copy)]
pub struct IpcEditParam<'a> {
    pub tap: &'a str,
    pub mode: LatentEditMode,
    pub direction_input: &'a str,
    pub scale: f64,
    pub bias: f64,
}

impl IpcJobKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Describe => "describe",
            Self::Infer => "infer",
            Self::InferEdit => "infer-edit",
            Self::Shutdown => "shutdown",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, WorldModelError> {
        match raw {
            "describe" => Ok(Self::Describe),
            "infer" => Ok(Self::Infer),
            "infer-edit" => Ok(Self::InferEdit),
            "shutdown" => Ok(Self::Shutdown),
            other => Err(WorldModelError::WorkerFault {
                detail: format!("unsupported frob.wm.ipc/1 job kind `{other}`"),
            }),
        }
    }
}

/// Capabilities reported by the worker during the `describe` handshake (`UWM-01` §2).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WorkerDescription {
    pub input_num_frames: Option<usize>,
    pub input_width: Option<u32>,
    pub input_height: Option<u32>,
    pub heads: BTreeMap<String, Vec<usize>>,
    pub read_taps: Vec<String>,
    pub write_taps: Vec<String>,
    pub has_video_decoder: Option<bool>,
    pub supports_random_init: Option<bool>,
    pub latent_dim: Option<usize>,
}

/// Canonical inference result emitted by any `WorldModelBackend`.
#[derive(Debug, Clone, PartialEq)]
pub struct WorldModelOutput {
    pub model_weight_id: WeightId,
    pub clip_digest_hex: String,
    pub latent_cache_key_hex: String,
    pub cache_hit: bool,
    pub padded_window: bool,
    pub heads: BTreeMap<String, HeadOutput>,
    pub speed_mps: Option<f64>,
    /// Video speed-head estimate (`speed_head_mps`), preserved alongside `speed_mps` when `speed_source == Sensor`.
    pub speed_head_mps: Option<f64>,
    /// Speed conditioning source actually used by the world model (`head`, `sensor`, or `fewshot`).
    pub speed_source: Option<SpeedSource>,
    pub collision_risk: Option<f64>,
    pub risk_logit: Option<f64>,
    pub ego_path_xy: Vec<[f64; 2]>,
    pub candidate_trajectories: Vec<CandidateTrajectory>,
    pub trajectory_dt_s: Option<f64>,
    pub trajectory_best_mode: Option<usize>,
    /// Native `[mode][step][a, kappa]` controls from BADAS 3.0 `trajectory_controls`.
    pub trajectory_controls: Vec<Vec<[f64; 2]>>,
    /// Stopping-integrated per-interval control plan for `trajectory_best_mode`.
    pub selected_control_plan: Vec<TrajectoryControlStep>,
    pub action_cmd: Option<VehicleActionCmd>,
    pub wall_ms: u64,
    pub determinism: WmDeterminism,
    pub synthetic_label: bool,
    pub mark: WmMark,
}

/// Pure-Rust inference contract shared by Track A (`SubprocessWorldModel`),
/// `SyntheticMockWorldModel`, and future Track B (`FrankenTorch`, `UWM-05`).
pub trait WorldModelBackend: Send + Sync {
    fn backend_id(&self) -> &str;
    fn model_weight_id(&self) -> &WeightId;
    fn window_spec(&self) -> &FrameWindowSpec;
    fn infer_window(
        &self,
        clip: &FrameWindowInput,
        tap_layers: &[String],
        seed: u64,
    ) -> Result<(WorldModelOutput, Option<LatentTapBundle>), WorldModelError>;

    /// Run world-model inference over packed RGB8 `[T, H, W, 3]` visual frames.
    /// Non-RGB / synthetic backends default to channel-spatial pooling into `infer_window`.
    #[allow(clippy::too_many_arguments)]
    fn infer_rgb_window(
        &self,
        clip_id: &str,
        scope: &DatasetScope,
        rgb_frames: &[Vec<u8>],
        width: u32,
        height: u32,
        tap_layers: &[String],
        seed: u64,
    ) -> Result<(WorldModelOutput, Option<LatentTapBundle>), WorldModelError> {
        let expected_bytes = (width as usize)
            .checked_mul(height as usize)
            .and_then(|px| px.checked_mul(3))
            .ok_or_else(|| WorldModelError::ManifestCorrupt {
                detail: "RGB frame dimensions overflow usize".to_owned(),
            })?;
        if expected_bytes == 0 || rgb_frames.is_empty() {
            return Err(WorldModelError::ManifestCorrupt {
                detail: "infer_rgb_window requires non-empty frames and positive width/height"
                    .to_owned(),
            });
        }
        let dim = 16usize;
        let mut pooled_frames = Vec::with_capacity(rgb_frames.len());
        for rgb in rgb_frames {
            if rgb.len() != expected_bytes {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: format!(
                        "RGB frame byte length {} does not match {width}x{height}x3={expected_bytes}",
                        rgb.len()
                    ),
                });
            }
            let mut sums = vec![0.0_f64; dim];
            let mut counts = vec![0_usize; dim];
            for (idx, &b) in rgb.iter().enumerate() {
                let slot = idx % dim;
                sums[slot] += f64::from(b) / 255.0;
                counts[slot] += 1;
            }
            let vec: Vec<f64> = sums
                .into_iter()
                .zip(counts)
                .map(|(s, c)| if c > 0 { s / (c as f64) } else { 0.0 })
                .collect();
            pooled_frames.push(vec);
        }
        let spec = self.window_spec();
        let clip = FrameWindowInput {
            clip_id: clip_id.to_owned(),
            scope: scope.clone(),
            frames: pooled_frames,
            fps_num: spec.fps_num,
            fps_den: spec.fps_den,
        };
        self.infer_window(&clip, tap_layers, seed)
    }
}

/// Deterministic in-process mock world model (`synthetic`, zero Python, zero network) for unit tests & CI.
#[derive(Debug, Clone)]
pub struct SyntheticMockWorldModel {
    pub weight_id: WeightId,
    pub spec: FrameWindowSpec,
    pub latent_dim: usize,
    pub has_decoder: bool,
}

impl SyntheticMockWorldModel {
    #[must_use]
    pub fn new(spec: FrameWindowSpec, latent_dim: usize) -> Self {
        let d_hex = domain_hash_hex("frob.wm.synthetic/1", b"synthetic-nexar-mock-v1");
        Self {
            weight_id: WeightId::from_hex_str(&d_hex).expect("64 hex"),
            spec,
            latent_dim: latent_dim.max(4),
            has_decoder: false,
        }
    }
}

impl WorldModelBackend for SyntheticMockWorldModel {
    fn backend_id(&self) -> &str {
        "synthetic-mock-worldmodel"
    }

    fn model_weight_id(&self) -> &WeightId {
        &self.weight_id
    }

    fn window_spec(&self) -> &FrameWindowSpec {
        &self.spec
    }

    fn infer_window(
        &self,
        clip: &FrameWindowInput,
        tap_layers: &[String],
        seed: u64,
    ) -> Result<(WorldModelOutput, Option<LatentTapBundle>), WorldModelError> {
        let t0 = Instant::now();
        validate_tap_layers(tap_layers)?;
        let (window, padded) = clip.materialize_window(&self.spec)?;
        let clip_digest = clip.clip_digest_hex();
        let cache_key = LatentCache::compute_inference_key(
            self.weight_id.as_str(),
            &clip_digest,
            &self.spec.descriptor(),
            tap_layers,
            seed,
            &format!(
                "synthetic-mock-worldmodel/2:{}:{}",
                self.latent_dim,
                clip.scope.as_str()
            ),
        );

        // Deterministic summary of frame content (reject non-finite pixels/features and avoid v*v overflow).
        let mut f_mean = 0.0_f64;
        let mut max_abs = 0.0_f64;
        let mut count = 0usize;
        for frame in &window {
            for &v in frame {
                if !v.is_finite() {
                    return Err(WorldModelError::ManifestCorrupt {
                        detail: "clip frame contains non-finite value".to_owned(),
                    });
                }
                f_mean += v;
                let av = v.abs();
                if av > max_abs {
                    max_abs = av;
                }
                count += 1;
            }
        }
        let nf = count.max(1) as f64;
        f_mean /= nf;
        let f_rms = if max_abs == 0.0 {
            0.0
        } else {
            let mut scaled_energy = 0.0_f64;
            for frame in &window {
                for &v in frame {
                    let s = v / max_abs;
                    scaled_energy += s * s;
                }
            }
            max_abs * (scaled_energy / nf).sqrt()
        };
        if !f_mean.is_finite() || !f_rms.is_finite() {
            return Err(WorldModelError::ManifestCorrupt {
                detail: "clip frame statistics overflowed f64".to_owned(),
            });
        }

        let speed_mps = (5.0 + 10.0 * f_rms.clamp(0.0, 2.5)).min(35.0);
        let collision_risk = (0.5 * (1.0 + (f_mean - 0.5).tanh())).clamp(0.0, 1.0);
        let steer = (0.15 * f_mean.sin()).clamp(-0.5, 0.5);

        let mut ego_path_xy = Vec::with_capacity(16);
        let mut mode0_pts = Vec::with_capacity(16);
        for k in 0..16 {
            let t = (k as f64) * 0.4;
            let x = speed_mps * t;
            let y = 0.5 * steer * speed_mps * t * t * 0.05;
            ego_path_xy.push([x, y]);
            mode0_pts.push([x, y, t]);
        }

        let mut layers = BTreeMap::new();
        for (l_idx, layer_name) in tap_layers.iter().enumerate() {
            let mut vec = Vec::with_capacity(self.latent_dim);
            let scale = 1.0 + 0.1 * (l_idx as f64);
            for j in 0..self.latent_dim {
                let phase = ((j + 1) as f64) * 0.37 + ((seed & 0xFF) as f64) * 1e-4;
                vec.push(scale * (f_mean * phase.cos() + f_rms * phase.sin() + 0.01 * (j as f64)));
            }
            layers.insert(
                layer_name.clone(),
                NpyArray::new(vec![1, self.latent_dim], NpyDtype::F64, vec)?,
            );
        }

        let bundle = if tap_layers.is_empty() {
            None
        } else {
            Some(LatentTapBundle {
                cache_key_hex: cache_key.to_hex(),
                layers,
            })
        };

        let mut heads = BTreeMap::new();
        heads.insert(
            "speed_mps".to_owned(),
            HeadOutput {
                name: "speed_mps".to_owned(),
                kind: HeadKind::Speed,
                shape: vec![1],
                values: vec![speed_mps],
            },
        );
        heads.insert(
            "collision_risk".to_owned(),
            HeadOutput {
                name: "collision_risk".to_owned(),
                kind: HeadKind::CollisionRisk,
                shape: vec![1],
                values: vec![collision_risk],
            },
        );
        let mark = WmMark::from_scope_and_licence(&clip.scope, Some("Synthetic-Test-Only"));

        let out = WorldModelOutput {
            model_weight_id: self.weight_id.clone(),
            clip_digest_hex: clip_digest,
            latent_cache_key_hex: cache_key.to_hex(),
            cache_hit: false,
            padded_window: padded,
            heads,
            speed_mps: Some(speed_mps),
            speed_head_mps: None,
            speed_source: None,
            collision_risk: Some(collision_risk),
            risk_logit: None,
            ego_path_xy,
            candidate_trajectories: vec![CandidateTrajectory {
                mode_index: 0,
                probability: 1.0,
                waypoints: mode0_pts,
            }],
            trajectory_dt_s: None,
            trajectory_best_mode: Some(0),
            trajectory_controls: Vec::new(),
            selected_control_plan: Vec::new(),
            action_cmd: Some(VehicleActionCmd {
                steer_rad: steer,
                throttle: if collision_risk > 0.7 { 0.0 } else { 0.3 },
                brake: if collision_risk > 0.7 { 0.8 } else { 0.0 },
            }),
            wall_ms: t0.elapsed().as_millis() as u64,
            determinism: WmDeterminism::D0,
            synthetic_label: true,
            mark,
        };
        Ok((out, bundle))
    }
}

/// Configuration for the hermetic Track-A out-of-process worker (`frob.wm.ipc/1`).
#[derive(Debug, Clone)]
pub struct SubprocessWorkerConfig {
    pub program: String,
    pub args: Vec<String>,
    pub model_weight_id: WeightId,
    pub window_spec: FrameWindowSpec,
    pub scratch_dir: PathBuf,
    pub watchdog_timeout_ms: u64,
    /// When `Some(tol)`, executes inference twice on a cache miss and verifies `|diff| <= tol` (`FROB-REF-514`).
    pub verify_d2_tolerance: Option<f64>,
}

/// Hermetic Track-A worker communicating over `frob.wm.ipc/1` (`[u32 LE len][canonical JSON]`)
/// with `.npy` array exchange, wall-time watchdog (`FROB-REF-513`), D2 repeat verification
/// (`FROB-REF-514`), resident `--serve` process reuse, and `LatentCache` hit short-circuiting.
pub struct SubprocessWorldModel {
    config: SubprocessWorkerConfig,
    cache: LatentCache,
    invocations: AtomicU64,
    spawns: AtomicU64,
    session: Mutex<Option<PersistentServeSession>>,
}

impl SubprocessWorldModel {
    pub fn new(
        config: SubprocessWorkerConfig,
        cache_root: impl AsRef<Path>,
    ) -> Result<Self, WorldModelError> {
        fs::create_dir_all(&config.scratch_dir).map_err(|e| WorldModelError::Io {
            context: format!("create worker scratch dir {}", config.scratch_dir.display()),
            detail: e.to_string(),
        })?;
        let cache = LatentCache::open(cache_root)?;
        Ok(Self {
            config,
            cache,
            invocations: AtomicU64::new(0),
            spawns: AtomicU64::new(0),
            session: Mutex::new(None),
        })
    }

    /// Number of worker jobs dispatched (cache hits do NOT increment this!).
    #[must_use]
    pub fn worker_invocations(&self) -> u64 {
        self.invocations.load(Ordering::SeqCst)
    }

    /// Number of OS worker processes actually spawned (persistent `--serve` reuse keeps this at 1).
    #[must_use]
    pub fn worker_spawns(&self) -> u64 {
        self.spawns.load(Ordering::SeqCst)
    }

    /// Cleanly shut down any resident `--serve` worker process (`shutdown` IPC + bounded wait + kill).
    pub fn shutdown(&self) {
        match self.session.lock() {
            Ok(mut slot) => drop(slot.take()),
            Err(poisoned) => {
                let mut slot = poisoned.into_inner();
                if let Some(sess) = slot.take() {
                    sess.abort();
                }
            }
        }
    }

    fn worker_source_digest(&self) -> Result<String, WorldModelError> {
        let mut bytes = Vec::new();
        for arg in &self.config.args {
            if Path::new(arg).extension().is_some_and(|ext| ext == "py") {
                let script = read_worker_file(Path::new(arg), MAX_IPC_FRAME_BYTES)?;
                bytes.extend_from_slice(
                    domain_hash_hex("frob.wm.worker_source/1", &script).as_bytes(),
                );
            }
        }
        Ok(domain_hash_hex("frob.wm.worker_scripts/1", &bytes))
    }

    fn inference_identity(&self, scope: &DatasetScope) -> Result<String, WorldModelError> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&(self.config.args.len() as u64).to_le_bytes());
        let scope_name = scope.as_str();
        for field in std::iter::once(self.config.program.as_str())
            .chain(self.config.args.iter().map(String::as_str))
            .chain(std::iter::once(scope_name.as_str()))
        {
            bytes.extend_from_slice(&(field.len() as u64).to_le_bytes());
            bytes.extend_from_slice(field.as_bytes());
        }
        // A stricter verification request cannot reuse an entry produced without
        // that repeat check, and changing a worker script invalidates old entries.
        bytes.push(u8::from(self.config.verify_d2_tolerance.is_some()));
        if let Some(tolerance) = self.config.verify_d2_tolerance {
            if !tolerance.is_finite() || tolerance < 0.0 {
                return Err(WorldModelError::DeterminismDrift {
                    max_abs_diff: f64::INFINITY,
                    tolerance,
                });
            }
            bytes.extend_from_slice(&tolerance.to_bits().to_le_bytes());
        }
        for arg in &self.config.args {
            if Path::new(arg).extension().is_some_and(|ext| ext == "py") {
                let script = read_worker_file(Path::new(arg), MAX_IPC_FRAME_BYTES)?;
                bytes.extend_from_slice(
                    domain_hash_hex("frob.wm.worker_source/1", &script).as_bytes(),
                );
            }
        }
        Ok(domain_hash_hex("frob.wm.worker_identity/1", &bytes))
    }

    fn run_worker_once(
        &self,
        frames_npy_path: &Path,
        out_dir: &Path,
        tap_layers: &[String],
        seed: u64,
    ) -> Result<(ParsedIpcOutputs, BTreeMap<String, NpyArray>), WorldModelError> {
        validate_tap_layers_for_worker(tap_layers, false)?;
        self.invocations.fetch_add(1, Ordering::SeqCst);
        self.spawns.fetch_add(1, Ordering::SeqCst);
        fs::create_dir_all(out_dir).map_err(|e| WorldModelError::Io {
            context: format!("create ipc out dir {}", out_dir.display()),
            detail: e.to_string(),
        })?;

        let mut writer = CanonWriter::new();
        writer
            .value()
            .and_then(|v| {
                v.object(|o| {
                    o.str("frames_npy", &frames_npy_path.to_string_lossy())?;
                    o.str("out_dir", &out_dir.to_string_lossy())?;
                    o.str("schema", "frob.wm.ipc/1")?;
                    if seed <= MAX_JSON_INT53 {
                        o.int53("seed", seed as i64)?;
                    } else {
                        o.u64str("seed", seed)?;
                    }
                    o.array("tap_layers", |a| {
                        for layer in tap_layers {
                            a.push_str(layer);
                        }
                        Ok(())
                    })?;
                    Ok(())
                })
            })
            .map_err(|e| WorldModelError::WorkerFault {
                detail: format!("failed encoding frob.wm.ipc/1 request JSON: {e}"),
            })?;
        let req_canon = writer.finish().map_err(|e| WorldModelError::WorkerFault {
            detail: format!("failed finalizing frob.wm.ipc/1 request JSON: {e}"),
        })?;
        let req_bytes = req_canon.as_bytes();
        if req_bytes.len() > MAX_IPC_FRAME_BYTES {
            return Err(WorldModelError::WorkerFault {
                detail: format!(
                    "frob.wm.ipc/1 request length {} exceeds cap {MAX_IPC_FRAME_BYTES}",
                    req_bytes.len()
                ),
            });
        }

        let mut cmd = match self.config.program.as_str() {
            "python3" => Command::new("python3"),
            "python" => Command::new("python"),
            "uv" => Command::new("uv"),
            other => {
                return Err(WorldModelError::WorkerFault {
                    detail: format!(
                        "Track-A worker executable `{other}` is not in the fixed allowlist (python3, python, uv)"
                    ),
                });
            }
        };
        cmd.args(&self.config.args)
            .env("HF_HUB_OFFLINE", "1")
            .env("TRANSFORMERS_OFFLINE", "1")
            .env("PYTHONDONTWRITEBYTECODE", "1");
        // The worker runs in its own process group under a wall-time watchdog and an
        // output cap; its descendants are reaped with it (`FROB-REF-513`).
        let (status, stdout_buf, stderr_buf) =
            run_supervised_worker(&mut cmd, req_bytes, self.config.watchdog_timeout_ms)?;

        if !status.success() {
            let stderr_hex = domain_hash_hex("frob.wm.worker_stderr/1", &stderr_buf);
            return Err(WorldModelError::WorkerFault {
                detail: format!(
                    "Track-A worker exited with status {status:?} (stderr_digest=b3:{})",
                    &stderr_hex[..16]
                ),
            });
        }

        if stdout_buf.len() > MAX_IPC_FRAME_BYTES + 4 {
            return Err(WorldModelError::WorkerFault {
                detail: format!(
                    "Track-A worker response exceeded frob.wm.ipc/1 frame cap ({MAX_IPC_FRAME_BYTES} bytes)"
                ),
            });
        }
        if stdout_buf.len() < 4 {
            return Err(WorldModelError::WorkerFault {
                detail: "Track-A worker returned truncated frob.wm.ipc/1 frame header".to_owned(),
            });
        }
        let resp_len =
            u32::from_le_bytes([stdout_buf[0], stdout_buf[1], stdout_buf[2], stdout_buf[3]])
                as usize;
        if resp_len > MAX_IPC_FRAME_BYTES {
            return Err(WorldModelError::WorkerFault {
                detail: format!(
                    "frob.wm.ipc/1 response header length {resp_len} exceeds cap {MAX_IPC_FRAME_BYTES}"
                ),
            });
        }
        if stdout_buf.len() != 4 + resp_len {
            return Err(WorldModelError::WorkerFault {
                detail: format!(
                    "frob.wm.ipc/1 frame length mismatch: header={resp_len}, actual={}",
                    stdout_buf.len() - 4
                ),
            });
        }
        let resp_bytes = &stdout_buf[4..];
        let parsed = parse_ipc_rich_outputs(resp_bytes, 0.1)?;

        let layers = read_worker_tap_layers(out_dir, tap_layers)?;
        Ok((parsed, layers))
    }
}

/// Validate tap layer names and reject ASCII case-folded filename collisions BEFORE spawning a worker.
fn validate_tap_layers_for_worker(
    tap_layers: &[String],
    forbid_slash: bool,
) -> Result<(), WorldModelError> {
    if tap_layers.len() > 256 {
        return Err(WorldModelError::WorkerFault {
            detail: "too many tap layers (cap 256)".to_owned(),
        });
    }
    let mut seen_folded: BTreeMap<String, &str> = BTreeMap::new();
    for layer in tap_layers {
        if layer.is_empty()
            || layer.len() > 128
            || layer.contains('\0')
            || layer.contains('\\')
            || layer.contains("..")
            || layer.starts_with('/')
            || (forbid_slash && layer.contains('/'))
            || layer
                .split('/')
                .any(|seg| seg.is_empty() || seg == "." || seg == "..")
        {
            return Err(WorldModelError::WorkerFault {
                detail: format!("invalid tap layer name `{layer}`"),
            });
        }
        let fname = format!("{}.npy", sanitize_tap_stem(layer));
        let folded = fname.to_ascii_lowercase();
        if let Some(prev) = seen_folded.insert(folded, layer.as_str())
            && prev != layer.as_str()
        {
            return Err(WorldModelError::WorkerFault {
                detail: format!(
                    "tap layers `{prev}` and `{layer}` collide on worker file `{fname}`"
                ),
            });
        }
    }
    Ok(())
}

fn sanitize_tap_stem(layer: &str) -> String {
    layer
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.') {
                ch
            } else {
                '_'
            }
        })
        .collect()
}

fn validate_worker_tap_array(arr: &NpyArray) -> Result<(), WorldModelError> {
    if arr.shape.len() > 6
        || arr.shape.iter().any(|&dimension| dimension > 2_147_483_648)
        || arr.data.iter().any(|value| !value.is_finite())
    {
        return Err(WorldModelError::WorkerFault {
            detail: "Track-A worker returned invalid tap dimensions or non-finite values"
                .to_owned(),
        });
    }
    Ok(())
}

/// Bounded, symlink-safe `.npy` tap layer reader for Track-A subprocess output (`FROB-REF-513`).
fn read_worker_tap_layers(
    out_dir: &Path,
    tap_layers: &[String],
) -> Result<BTreeMap<String, NpyArray>, WorldModelError> {
    validate_tap_layers_for_worker(tap_layers, false)?;
    let mut layers = BTreeMap::new();
    let mut total_bytes = 0usize;
    for layer in tap_layers {
        let fname = format!("{}.npy", sanitize_tap_stem(layer));
        let path = out_dir.join(&fname);
        let meta = fs::symlink_metadata(&path).map_err(|_| WorldModelError::WorkerFault {
            detail: format!("Track-A worker omitted requested tap layer file `{fname}`"),
        })?;
        if meta.file_type().is_symlink() || !meta.file_type().is_file() {
            return Err(WorldModelError::WorkerFault {
                detail: format!(
                    "Track-A worker tap file `{fname}` must be a regular non-symlink file"
                ),
            });
        }
        if meta.len() > MAX_WORKER_TAP_NPY_BYTES as u64 {
            return Err(WorldModelError::WorkerFault {
                detail: format!(
                    "Track-A worker tap file `{fname}` exceeds bounded cap ({} > {MAX_WORKER_TAP_NPY_BYTES} bytes)",
                    meta.len()
                ),
            });
        }
        let file = fs::File::open(&path).map_err(|e| WorldModelError::WorkerFault {
            detail: format!("failed opening Track-A worker tap file `{fname}`: {e}"),
        })?;
        let mut bytes = Vec::with_capacity(meta.len() as usize);
        file.take(MAX_WORKER_TAP_NPY_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| WorldModelError::WorkerFault {
                detail: format!("failed reading Track-A worker tap file `{fname}`: {e}"),
            })?;
        if bytes.len() > MAX_WORKER_TAP_NPY_BYTES {
            return Err(WorldModelError::WorkerFault {
                detail: format!(
                    "Track-A worker tap file `{fname}` grew past bounded cap ({MAX_WORKER_TAP_NPY_BYTES} bytes)"
                ),
            });
        }
        if bytes.len() as u64 != meta.len() {
            return Err(WorldModelError::WorkerFault {
                detail: format!("Track-A worker tap file `{fname}` changed while it was read"),
            });
        }
        total_bytes = total_bytes.saturating_add(bytes.len());
        if total_bytes > MAX_TAP_TOTAL_BYTES {
            return Err(WorldModelError::WorkerFault {
                detail: "Track-A tap outputs exceed the total byte quota".to_owned(),
            });
        }
        let arr = NpyArray::decode_npy(&bytes).map_err(|e| WorldModelError::WorkerFault {
            detail: format!("Track-A worker emitted malformed `.npy` tap `{fname}`: {e}"),
        })?;
        validate_worker_tap_array(&arr)?;
        layers.insert(layer.clone(), arr);
    }
    Ok(layers)
}

impl WorldModelBackend for SubprocessWorldModel {
    fn backend_id(&self) -> &str {
        "track-a-subprocess-ipc/1"
    }

    fn model_weight_id(&self) -> &WeightId {
        &self.config.model_weight_id
    }

    fn window_spec(&self) -> &FrameWindowSpec {
        &self.config.window_spec
    }

    fn infer_window(
        &self,
        clip: &FrameWindowInput,
        tap_layers: &[String],
        seed: u64,
    ) -> Result<(WorldModelOutput, Option<LatentTapBundle>), WorldModelError> {
        // Refuse an oversized or ragged window before materializing (and so repeating) it.
        let required = self.config.window_spec.num_frames;
        let observed = clip.frames.len();
        if required > 0
            && observed > 0
            && (observed >= required
                || self.config.window_spec.pad_policy == PadPolicy::RepeatFirst)
        {
            let selected = &clip.frames[observed.saturating_sub(required)..];
            let feature_dim = selected[0].len();
            if feature_dim == 0
                || selected.iter().any(|frame| frame.len() != feature_dim)
                || required
                    .checked_mul(feature_dim)
                    .and_then(|count| count.checked_mul(8))
                    .is_none_or(|bytes| bytes > MAX_PREPARED_TENSOR_BYTES)
            {
                return Err(WorldModelError::ManifestCorrupt {
                    detail:
                        "materialized frame window has inconsistent, empty or oversized dimensions"
                            .to_owned(),
                });
            }
        }
        let (window, padded) = clip.materialize_window(&self.config.window_spec)?;
        let clip_digest = clip.clip_digest_hex();
        let feat_dim = window[0].len();
        let total_elems =
            window
                .len()
                .checked_mul(feat_dim)
                .ok_or_else(|| WorldModelError::ManifestCorrupt {
                    detail: "window frame buffer element count overflow".to_owned(),
                })?;
        if total_elems
            .checked_mul(8)
            .is_none_or(|n| n > MAX_PREPARED_TENSOR_BYTES)
        {
            return Err(WorldModelError::ManifestCorrupt {
                detail: "window frame buffer exceeds the 256 MiB input limit".to_owned(),
            });
        }
        let mut flat = Vec::with_capacity(total_elems);
        for frame in &window {
            if frame.len() != feat_dim {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: "inconsistent per-frame vector length inside window".to_owned(),
                });
            }
            if frame.iter().any(|v| !v.is_finite()) {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: "clip frame contains non-finite value".to_owned(),
                });
            }
            flat.extend_from_slice(frame);
        }
        let frames_arr = NpyArray::new(vec![window.len(), feat_dim], NpyDtype::F64, flat)?;
        let frames_bytes = frames_arr.encode_npy()?;
        self.infer_encoded_window_bytes(
            &clip.scope,
            clip_digest,
            padded,
            &frames_bytes,
            tap_layers,
            seed,
        )
    }

    fn infer_rgb_window(
        &self,
        _clip_id: &str,
        scope: &DatasetScope,
        rgb_frames: &[Vec<u8>],
        width: u32,
        height: u32,
        tap_layers: &[String],
        seed: u64,
    ) -> Result<(WorldModelOutput, Option<LatentTapBundle>), WorldModelError> {
        let w = width as usize;
        let h = height as usize;
        let frame_bytes = w
            .checked_mul(h)
            .and_then(|px| px.checked_mul(3))
            .ok_or_else(|| WorldModelError::ManifestCorrupt {
                detail: "RGB window dimensions overflow usize".to_owned(),
            })?;
        if frame_bytes == 0 || rgb_frames.is_empty() {
            return Err(WorldModelError::ManifestCorrupt {
                detail: "infer_rgb_window requires non-empty frames and positive width/height"
                    .to_owned(),
            });
        }
        for frame in rgb_frames {
            if frame.len() != frame_bytes {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: format!(
                        "RGB frame byte length {} does not match {w}x{h}x3={frame_bytes}",
                        frame.len()
                    ),
                });
            }
        }
        let target_t = self.config.window_spec.num_frames;
        if target_t == 0 {
            return Err(WorldModelError::FrameWindowShort {
                observed: rgb_frames.len(),
                required: 0,
                detail: "invalid zero window length (num_frames=0)".to_owned(),
            });
        }
        let padded = rgb_frames.len() < target_t;
        if padded && self.config.window_spec.pad_policy == PadPolicy::RefuseShort {
            return Err(WorldModelError::FrameWindowShort {
                observed: rgb_frames.len(),
                required: target_t,
                detail: format!(
                    "RGB clip has {} frames; window requires {target_t} (pad_policy=refuse-short)",
                    rgb_frames.len()
                ),
            });
        }
        let total_elems =
            target_t
                .checked_mul(frame_bytes)
                .ok_or_else(|| WorldModelError::ManifestCorrupt {
                    detail: "RGB window buffer element count overflow".to_owned(),
                })?;
        if total_elems
            .checked_mul(8)
            .is_none_or(|n| n > MAX_PREPARED_TENSOR_BYTES)
        {
            return Err(WorldModelError::ManifestCorrupt {
                detail: "RGB window frame buffer exceeds the 256 MiB input limit".to_owned(),
            });
        }
        let mut flat = Vec::with_capacity(total_elems);
        if padded {
            let first = &rgb_frames[0];
            for _ in 0..(target_t - rgb_frames.len()) {
                for &b in first {
                    flat.push(f64::from(b));
                }
            }
            for fr in rgb_frames {
                for &b in fr {
                    flat.push(f64::from(b));
                }
            }
        } else {
            let start = rgb_frames.len() - target_t;
            for fr in &rgb_frames[start..] {
                for &b in fr {
                    flat.push(f64::from(b));
                }
            }
        }
        let frames_arr = NpyArray::new(vec![target_t, h, w, 3], NpyDtype::F32, flat)?;
        let frames_bytes = frames_arr.encode_npy()?;
        let clip_digest = domain_hash_hex("frob.wm.rgb_clip/1", &frames_bytes);
        self.infer_encoded_window_bytes(scope, clip_digest, padded, &frames_bytes, tap_layers, seed)
    }
}

impl SubprocessWorldModel {
    /// Take the latest recoverable cache warning for reporting at the operator boundary.
    pub fn take_cache_corruption(&self) -> Option<(String, &'static str)> {
        self.cache.take_corruption()
    }

    fn parse_cached_outputs(&self, key: &str, json: &str, dt_s: f64) -> Option<ParsedIpcOutputs> {
        parse_ipc_rich_outputs(json.as_bytes(), dt_s)
            .inspect_err(|_| {
                self.cache
                    .record_corruption(key, "invalid cached worker response")
            })
            .ok()
    }

    /// Run an already prepared tensor without changing its axes, dtype or temporal extent.
    ///
    /// The explicit temporal axis and exact frame rate/count are validated before
    /// cache lookup or worker execution. Shape, dtype, scope and interpretation are
    /// bound into the input identity, and prepared tensors are never padded.
    pub fn infer_prepared_window(
        &self,
        clip: &PreparedTensorWindow,
        tap_layers: &[String],
        seed: u64,
    ) -> Result<(WorldModelOutput, Option<LatentTapBundle>), WorldModelError> {
        validate_tap_layers(tap_layers)?;
        let (frames_npy, clip_digest) = clip.prepare(&self.config.window_spec)?;
        self.infer_encoded_window_bytes(
            &clip.scope,
            clip_digest,
            false,
            &frames_npy,
            tap_layers,
            seed,
        )
    }

    fn infer_encoded_window_bytes(
        &self,
        scope: &DatasetScope,
        clip_digest: String,
        padded: bool,
        frames_bytes: &[u8],
        tap_layers: &[String],
        seed: u64,
    ) -> Result<(WorldModelOutput, Option<LatentTapBundle>), WorldModelError> {
        let t0 = Instant::now();
        validate_tap_layers(tap_layers)?;
        let cache_key = LatentCache::compute_inference_key(
            self.config.model_weight_id.as_str(),
            &clip_digest,
            &self.config.window_spec.descriptor(),
            tap_layers,
            seed,
            &self.inference_identity(scope)?,
        );
        let key_hex = cache_key.to_hex();

        // Check content-addressed LatentCache FIRST (skipping worker spawn on hit!).
        // Corrupt cached output.json is treated as a cache miss (consistent with infer_raw_npy_window).
        let cached_entry =
            self.cache
                .get_with_mark(&key_hex, tap_layers)?
                .and_then(|(json, bundle, mark)| {
                    self.parse_cached_outputs(&key_hex, &json, 0.1)
                        .map(|parsed| (parsed, bundle, mark))
                });
        if let Some((parsed, bundle, cached_mark)) = cached_entry {
            let mark = cached_mark.unwrap_or_else(|| WmMark::from_scope_and_licence(scope, None));
            return Ok((
                WorldModelOutput {
                    model_weight_id: self.config.model_weight_id.clone(),
                    clip_digest_hex: clip_digest,
                    latent_cache_key_hex: key_hex,
                    cache_hit: true,
                    padded_window: padded,
                    heads: parsed.heads,
                    speed_mps: Some(parsed.speed_mps),
                    speed_head_mps: parsed.speed_head_mps,
                    speed_source: parsed.speed_source,
                    collision_risk: Some(parsed.collision_risk),
                    risk_logit: parsed.risk_logit,
                    ego_path_xy: parsed.ego_path_xy,
                    candidate_trajectories: parsed.candidate_trajectories,
                    trajectory_dt_s: parsed.trajectory_dt_s,
                    trajectory_best_mode: parsed.trajectory_best_mode,
                    trajectory_controls: parsed.trajectory_controls,
                    selected_control_plan: parsed.selected_control_plan,
                    action_cmd: None,
                    wall_ms: t0.elapsed().as_millis() as u64,
                    determinism: WmDeterminism::D2,
                    synthetic_label: parsed.synthetic_label,
                    mark,
                },
                if tap_layers.is_empty() {
                    None
                } else {
                    Some(bundle)
                },
            ));
        }

        let uses_serve = self.config.args.iter().any(|a| a == "--serve");
        let legacy_call_dir = if uses_serve {
            None
        } else {
            // Write contiguous frames `.npy` buffer into an isolated, never-reused IPC scratch dir:
            // concurrent or repeated calls for one key cannot read each other's files.
            let stamp_ns = SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let call_dir = self.config.scratch_dir.join(format!(
                "call-{}-{stamp_ns}-{}-{}",
                std::process::id(),
                NEXT_CALL_ID.fetch_add(1, Ordering::Relaxed),
                &key_hex[..16]
            ));
            fs::create_dir_all(&self.config.scratch_dir).map_err(|e| WorldModelError::Io {
                context: "create ipc scratch dir".to_owned(),
                detail: e.to_string(),
            })?;
            fs::create_dir(&call_dir).map_err(|e| WorldModelError::Io {
                context: "create ipc call dir".to_owned(),
                detail: e.to_string(),
            })?;
            let frames_path = call_dir.join("frames.npy");
            fs::write(&frames_path, frames_bytes).map_err(|e| WorldModelError::Io {
                context: "write frames.npy".to_owned(),
                detail: e.to_string(),
            })?;
            Some(call_dir)
        };

        let (parsed1, layers1) = if uses_serve {
            self.run_serve_infer_once(frames_bytes, tap_layers, seed, false, 0.1)?
        } else {
            let call_dir = legacy_call_dir.as_ref().expect("legacy call dir");
            self.run_worker_once(
                &call_dir.join("frames.npy"),
                &call_dir.join("run1"),
                tap_layers,
                seed,
            )?
        };

        // Optional D2 determinism repeat check (`FROB-REF-514`).
        if let Some(tol) = self.config.verify_d2_tolerance {
            if !tol.is_finite() || tol < 0.0 {
                return Err(WorldModelError::DeterminismDrift {
                    max_abs_diff: f64::INFINITY,
                    tolerance: tol,
                });
            }
            let (parsed2, layers2) = if uses_serve {
                self.run_serve_infer_once(frames_bytes, tap_layers, seed, false, 0.1)?
            } else {
                let call_dir = legacy_call_dir.as_ref().expect("legacy call dir");
                self.run_worker_once(
                    &call_dir.join("frames.npy"),
                    &call_dir.join("run2"),
                    tap_layers,
                    seed,
                )?
            };
            verify_d2_repeat_outputs(&parsed1, &layers1, &parsed2, &layers2, tol)?;
        }

        let speed1 = parsed1.speed_mps;
        let risk1 = parsed1.collision_risk;

        let bundle = LatentTapBundle {
            cache_key_hex: key_hex.clone(),
            layers: layers1,
        };
        let mark = WmMark::from_scope_and_licence(scope, None);
        let parent_digests = vec![
            self.config.model_weight_id.as_str().to_owned(),
            format!("clip:{clip_digest}"),
        ];
        self.cache.put_marked(
            &key_hex,
            &parsed1.raw_json,
            &bundle,
            Some(&mark),
            &parent_digests,
        )?;

        Ok((
            WorldModelOutput {
                model_weight_id: self.config.model_weight_id.clone(),
                clip_digest_hex: clip_digest,
                latent_cache_key_hex: key_hex,
                cache_hit: false,
                padded_window: padded,
                heads: parsed1.heads,
                speed_mps: Some(speed1),
                speed_head_mps: parsed1.speed_head_mps,
                speed_source: parsed1.speed_source,
                collision_risk: Some(risk1),
                risk_logit: parsed1.risk_logit,
                ego_path_xy: parsed1.ego_path_xy,
                candidate_trajectories: parsed1.candidate_trajectories,
                trajectory_dt_s: parsed1.trajectory_dt_s,
                trajectory_best_mode: parsed1.trajectory_best_mode,
                trajectory_controls: parsed1.trajectory_controls,
                selected_control_plan: parsed1.selected_control_plan,
                action_cmd: None,
                wall_ms: t0.elapsed().as_millis() as u64,
                determinism: WmDeterminism::D2,
                synthetic_label: parsed1.synthetic_label,
                mark,
            },
            if tap_layers.is_empty() {
                None
            } else {
                Some(bundle)
            },
        ))
    }
}

/// Decoded head fields from a `frob.wm.ipc/1` worker response (generic or BADAS 3.0 multi-head).
#[derive(Debug, Clone)]
pub struct ParsedIpcOutputs {
    pub speed_mps: f64,
    pub speed_head_mps: Option<f64>,
    pub speed_source: Option<SpeedSource>,
    pub collision_risk: f64,
    pub risk_logit: Option<f64>,
    pub ego_path_xy: Vec<[f64; 2]>,
    pub candidate_trajectories: Vec<CandidateTrajectory>,
    pub trajectory_dt_s: Option<f64>,
    pub trajectory_best_mode: Option<usize>,
    pub trajectory_controls: Vec<Vec<[f64; 2]>>,
    pub selected_control_plan: Vec<TrajectoryControlStep>,
    pub heads: BTreeMap<String, HeadOutput>,
    /// True unless the worker declared a learned model (`nexar-hf` or `badas3`).
    pub synthetic_label: bool,
    pub raw_json: String,
}

fn plain_blake3_hex(bytes: &[u8]) -> String {
    let mut h = BlobHasher::new();
    h.update(bytes);
    h.finalize().to_hex()
}

fn is_safe_scratch_name(name: &str, max_len: usize) -> bool {
    !name.is_empty()
        && name.len() <= max_len
        && name != "."
        && !name.contains("..")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

fn is_lower_hex64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Bounded pure-slice `frob.wm.ipc/1` frame decoder (`UWM-01` §4; fuzz-target ready).
///
/// Checks the 4-byte LE length prefix against `MAX_JOB_FRAME_BYTES` (1 MiB) BEFORE allocating
/// and admits the JSON body through `frob_core::json::admit`.
pub fn decode_ipc_frame(bytes: &[u8]) -> Result<Admitted<'_>, WorldModelError> {
    decode_ipc_frame_with_limits(bytes, WmReadLimits::default().max_frame_bytes)
}

/// Bounded pure-slice `frob.wm.ipc/1` frame decoder with caller-selected byte cap.
pub fn decode_ipc_frame_with_limits(
    bytes: &[u8],
    max_frame_bytes: usize,
) -> Result<Admitted<'_>, WorldModelError> {
    if bytes.len() < 4 {
        return Err(WorldModelError::WorkerFault {
            detail: "truncated frob.wm.ipc/1 4-byte frame header".to_owned(),
        });
    }
    let len = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
    if len == 0 || len > max_frame_bytes {
        return Err(WorldModelError::WorkerFault {
            detail: format!(
                "frob.wm.ipc/1 length prefix {len} out of bounds (1..={max_frame_bytes})"
            ),
        });
    }
    if bytes.len() != 4 + len {
        return Err(WorldModelError::WorkerFault {
            detail: format!(
                "frob.wm.ipc/1 frame length mismatch: header={len}, actual={}",
                bytes.len() - 4
            ),
        });
    }
    admit(&bytes[4..], &Limits::default()).map_err(|e| WorldModelError::WorkerFault {
        detail: format!("malformed frob.wm.ipc/1 JSON payload: {e}"),
    })
}

/// Build a canonical `frob.wm.ipc/1` persistent job request satisfying all `N37-14` job rules (`UWM-01` §3).
#[allow(clippy::too_many_arguments)]
pub fn build_ipc_job_request(
    kind: IpcJobKind,
    job_id: &str,
    inputs: &[(&str, &str)],
    seed: u64,
    tap_layers: &[String],
    init_mode: &str,
    init_seed: u64,
    pool_tokens: bool,
    output_quota_bytes: u64,
) -> Result<Vec<u8>, WorldModelError> {
    build_ipc_job_request_with_edit(
        kind,
        job_id,
        inputs,
        seed,
        tap_layers,
        init_mode,
        init_seed,
        pool_tokens,
        output_quota_bytes,
        None,
    )
}

/// Build a canonical `frob.wm.ipc/1` job request with optional causal `params.edit` (`infer-edit`).
#[allow(clippy::too_many_arguments)]
pub fn build_ipc_job_request_with_edit(
    kind: IpcJobKind,
    job_id: &str,
    inputs: &[(&str, &str)],
    seed: u64,
    tap_layers: &[String],
    init_mode: &str,
    init_seed: u64,
    pool_tokens: bool,
    output_quota_bytes: u64,
    edit: Option<IpcEditParam<'_>>,
) -> Result<Vec<u8>, WorldModelError> {
    build_ipc_job_request_with_options(
        kind,
        job_id,
        inputs,
        seed,
        tap_layers,
        init_mode,
        init_seed,
        pool_tokens,
        output_quota_bytes,
        edit,
        None,
    )
}

/// Build a canonical `frob.wm.ipc/1` job request with optional causal `params.edit` and optional
/// simulator/vehicle `params.sensor_speed_mps` (activates `speed_source="sensor"` in BADAS 3.0).
#[allow(clippy::too_many_arguments)]
pub fn build_ipc_job_request_with_options(
    kind: IpcJobKind,
    job_id: &str,
    inputs: &[(&str, &str)],
    seed: u64,
    tap_layers: &[String],
    init_mode: &str,
    init_seed: u64,
    pool_tokens: bool,
    output_quota_bytes: u64,
    edit: Option<IpcEditParam<'_>>,
    sensor_speed_mps: Option<f64>,
) -> Result<Vec<u8>, WorldModelError> {
    if !is_safe_scratch_name(job_id, 64) {
        return Err(WorldModelError::WorkerFault {
            detail: format!("invalid frob.wm.ipc/1 job_id `{job_id}`"),
        });
    }
    if (kind == IpcJobKind::InferEdit) != edit.is_some() {
        return Err(WorldModelError::WorkerFault {
            detail: "IpcJobKind::InferEdit requires edit param (and non-edit jobs forbid it)"
                .to_owned(),
        });
    }
    if let Some(speed) = sensor_speed_mps {
        if !matches!(kind, IpcJobKind::Infer | IpcJobKind::InferEdit) {
            return Err(WorldModelError::WorkerFault {
                detail: "sensor_speed_mps is only valid for infer and infer-edit jobs".to_owned(),
            });
        }
        if !speed.is_finite() || !(0.0..=f64::from(f32::MAX)).contains(&speed) {
            return Err(WorldModelError::WorkerFault {
                detail: format!(
                    "sensor_speed_mps must be a finite nonnegative float32 speed, got {speed}"
                ),
            });
        }
    }
    if let Some(ep) = edit
        && (!ep.scale.is_finite()
            || !ep.bias.is_finite()
            || !is_safe_scratch_name(ep.direction_input, 128))
    {
        return Err(WorldModelError::WorkerFault {
            detail: "invalid edit scale, bias, or scratch-relative direction_input".to_owned(),
        });
    }
    for &(in_name, in_b3) in inputs {
        if !is_safe_scratch_name(in_name, 128) || !is_lower_hex64(in_b3) {
            return Err(WorldModelError::WorkerFault {
                detail: "invalid scratch-relative input name or BLAKE3 digest in IPC request"
                    .to_owned(),
            });
        }
    }
    let mut writer = CanonWriter::new();
    writer
        .value()
        .and_then(|v| {
            v.object(|o| {
                o.array("inputs", |a| {
                    for &(name, b3) in inputs {
                        a.push_object(|io| {
                            io.str("blake3", b3)?;
                            io.str("name", name)?;
                            Ok(())
                        })?;
                    }
                    Ok(())
                })?;
                o.str("job", kind.as_str())?;
                o.str("job_id", job_id)?;
                if output_quota_bytes <= MAX_JSON_INT53 {
                    o.int53("output_quota_bytes", output_quota_bytes as i64)?;
                } else {
                    o.u64str("output_quota_bytes", output_quota_bytes)?;
                }
                o.object("params", |po| {
                    if matches!(kind, IpcJobKind::Infer | IpcJobKind::InferEdit) {
                        if let Some(ep) = edit {
                            let clean_bias = if ep.bias == 0.0 { 0.0 } else { ep.bias };
                            let clean_scale = if ep.scale == 0.0 { 0.0 } else { ep.scale };
                            po.object("edit", |eo| {
                                eo.f64_shortest("bias", clean_bias)?;
                                eo.str("direction_input", ep.direction_input)?;
                                eo.str("mode", ep.mode.as_str())?;
                                eo.f64_shortest("scale", clean_scale)?;
                                eo.str("tap", ep.tap)?;
                                Ok(())
                            })?;
                        }
                        po.str("init", init_mode)?;
                        if init_seed <= MAX_JSON_INT53 {
                            po.int53("init_seed", init_seed as i64)?;
                        } else {
                            po.u64str("init_seed", init_seed)?;
                        }
                        if pool_tokens {
                            po.bool("pool_tokens", true)?;
                        }
                        if seed <= MAX_JSON_INT53 {
                            po.int53("seed", seed as i64)?;
                        } else {
                            po.u64str("seed", seed)?;
                        }
                        if let Some(speed) = sensor_speed_mps {
                            let clean_speed = if speed == 0.0 { 0.0 } else { speed };
                            po.f64_shortest("sensor_speed_mps", clean_speed)?;
                        }
                        po.array("tap_layers", |ta| {
                            for layer in tap_layers {
                                ta.push_str(layer);
                            }
                            Ok(())
                        })?;
                    }
                    Ok(())
                })?;
                o.str("schema", "frob.wm.ipc/1")?;
                Ok(())
            })
        })
        .map_err(|e| WorldModelError::WorkerFault {
            detail: format!("failed encoding frob.wm.ipc/1 job request: {e}"),
        })?;
    let canon = writer.finish().map_err(|e| WorldModelError::WorkerFault {
        detail: format!("failed finalizing frob.wm.ipc/1 job request: {e}"),
    })?;
    let bytes = canon.into_bytes();
    validate_ipc_job_request(&bytes)?;
    Ok(bytes)
}

/// Verify an encoded `frob.wm.ipc/1` job request satisfies `UWM-01` §3 / `N37-14` job rules:
/// closed job kind, scratch-relative input names (no `/`, `=`, URL scheme), 64-hex BLAKE3,
/// valid quota, and zero host paths / commands / env vars / scripts.
pub fn validate_ipc_job_request(req_bytes: &[u8]) -> Result<(), WorldModelError> {
    if req_bytes.len() > MAX_JOB_FRAME_BYTES {
        return Err(WorldModelError::WorkerFault {
            detail: format!(
                "frob.wm.ipc/1 job request length {} exceeds cap {MAX_JOB_FRAME_BYTES}",
                req_bytes.len()
            ),
        });
    }
    let admitted =
        admit(req_bytes, &Limits::default()).map_err(|e| WorldModelError::WorkerFault {
            detail: format!("malformed frob.wm.ipc/1 job request: {e}"),
        })?;
    let root = admitted.value();
    let schema = root.get("schema").and_then(|v| v.as_str()).ok_or_else(|| {
        WorldModelError::WorkerFault {
            detail: "frob.wm.ipc/1 job request missing `schema`".to_owned(),
        }
    })?;
    if schema != "frob.wm.ipc/1" {
        return Err(WorldModelError::WorkerFault {
            detail: format!("unexpected job schema `{schema}`"),
        });
    }
    let job_str =
        root.get("job")
            .and_then(|v| v.as_str())
            .ok_or_else(|| WorldModelError::WorkerFault {
                detail: "frob.wm.ipc/1 job request missing `job`".to_owned(),
            })?;
    let _ = IpcJobKind::parse(job_str)?;
    let job_id = root.get("job_id").and_then(|v| v.as_str()).ok_or_else(|| {
        WorldModelError::WorkerFault {
            detail: "frob.wm.ipc/1 job request missing `job_id`".to_owned(),
        }
    })?;
    if !is_safe_scratch_name(job_id, 64) {
        return Err(WorldModelError::WorkerFault {
            detail: "frob.wm.ipc/1 job_id violates scratch-relative grammar".to_owned(),
        });
    }
    if let Some(obj) = root.as_object() {
        for member in obj {
            let k = member.name.as_str();
            if !matches!(
                k,
                "schema" | "job" | "job_id" | "inputs" | "params" | "output_quota_bytes"
            ) {
                return Err(WorldModelError::WorkerFault {
                    detail: format!("disallowed top-level job field `{k}`"),
                });
            }
        }
    }
    if let Some(inputs) = root.get("inputs").and_then(|v| v.as_array()) {
        for item in inputs {
            let name = item.get("name").and_then(|v| v.as_str()).ok_or_else(|| {
                WorldModelError::WorkerFault {
                    detail: "job input missing `name`".to_owned(),
                }
            })?;
            let b3 = item.get("blake3").and_then(|v| v.as_str()).ok_or_else(|| {
                WorldModelError::WorkerFault {
                    detail: "job input missing `blake3`".to_owned(),
                }
            })?;
            if !is_safe_scratch_name(name, 128)
                || name.contains('/')
                || name.contains('\\')
                || name.contains('=')
                || name.contains("://")
            {
                return Err(WorldModelError::WorkerFault {
                    detail: "job input name contains forbidden path/env/URL syntax".to_owned(),
                });
            }
            if !is_lower_hex64(b3) {
                return Err(WorldModelError::WorkerFault {
                    detail: "job input blake3 must be 64 lowercase hex characters".to_owned(),
                });
            }
        }
    }
    // Recursively check all keys and string values inside params (including nested arrays like
    // `tap_layers` and nested objects like `edit`) never carry host paths, traversal, or URLs.
    fn check_param_value(pk: &str, v: &Json<'_>) -> Result<(), WorldModelError> {
        if let Some(s) = v.as_str() {
            if s.contains("://")
                || s.starts_with('/')
                || s.contains('/')
                || s.contains('\\')
                || s.contains("..")
                || s.contains('=')
                || s.contains('\0')
                || crate::license::looks_like_host_path(s)
            {
                return Err(WorldModelError::WorkerFault {
                    detail: format!("worker param `{pk}` contains forbidden path/URL/env syntax"),
                });
            }
            return Ok(());
        }
        if let Some(arr) = v.as_array() {
            for item in arr {
                check_param_value(pk, item)?;
            }
            return Ok(());
        }
        if let Some(obj) = v.as_object() {
            for member in obj {
                let mk = member.name.as_str();
                if matches!(
                    mk,
                    "cmd" | "command" | "env" | "shell" | "script" | "url" | "path" | "host_path"
                ) {
                    return Err(WorldModelError::WorkerFault {
                        detail: format!("forbidden nested worker param `{mk}`"),
                    });
                }
                check_param_value(mk, &member.value)?;
            }
        }
        Ok(())
    }

    if let Some(params) = root.get("params").and_then(|v| v.as_object()) {
        for member in params {
            let pk = member.name.as_str();
            let pv = &member.value;
            if matches!(
                pk,
                "cmd" | "command" | "env" | "shell" | "script" | "url" | "path" | "host_path"
            ) {
                return Err(WorldModelError::WorkerFault {
                    detail: format!("forbidden worker param `{pk}`"),
                });
            }
            check_param_value(pk, pv)?;
        }
    }
    Ok(())
}

/// Parse the `description` object of a `describe` job response (`UWM-01` §2).
pub fn parse_worker_description(resp_bytes: &[u8]) -> Result<WorkerDescription, WorldModelError> {
    let admitted =
        admit(resp_bytes, &Limits::default()).map_err(|e| WorldModelError::WorkerFault {
            detail: format!("malformed frob.wm.ipc/1 describe response: {e}"),
        })?;
    let root = admitted.value();
    if let Some(status_val) = root.get("status")
        && status_val.as_str() != Some("ok")
    {
        let detail = match status_val.as_str() {
            Some(s) => format!("worker describe returned error status `{s}`"),
            None => "worker describe returned non-string `status` field".to_owned(),
        };
        return Err(WorldModelError::WorkerFault { detail });
    }
    let desc = root
        .get("description")
        .ok_or_else(|| WorldModelError::WorkerFault {
            detail: "frob.wm.ipc/1 describe response missing `description`".to_owned(),
        })?;
    let mut out = WorkerDescription::default();
    if let Some(inp) = desc.get("input") {
        out.input_num_frames = inp
            .get("num_frames")
            .and_then(|v| v.as_int53().ok())
            .and_then(|n| usize::try_from(n).ok());
        out.input_width = inp
            .get("width")
            .and_then(|v| v.as_int53().ok())
            .and_then(|n| u32::try_from(n).ok());
        out.input_height = inp
            .get("height")
            .and_then(|v| v.as_int53().ok())
            .and_then(|n| u32::try_from(n).ok());
    }
    if let Some(heads_arr) = desc.get("heads").and_then(|v| v.as_array()) {
        for h in heads_arr {
            if let Some(name) = h.get("name").and_then(|v| v.as_str()) {
                let mut shape = Vec::new();
                if let Some(sh) = h.get("output_shape").and_then(|v| v.as_array()) {
                    for d in sh {
                        if let Ok(n) = d.as_int53()
                            && let Ok(u) = usize::try_from(n)
                        {
                            shape.push(u);
                        }
                    }
                }
                out.heads.insert(name.to_owned(), shape);
            }
        }
    }
    if let Some(taps) = desc.get("taps") {
        if let Some(read) = taps.get("read").and_then(|v| v.as_array()) {
            for t in read {
                if let Some(s) = t.as_str() {
                    out.read_taps.push(s.to_owned());
                }
            }
        }
        if let Some(write) = taps.get("write").and_then(|v| v.as_array()) {
            for t in write {
                if let Some(s) = t.as_str() {
                    out.write_taps.push(s.to_owned());
                }
            }
        }
    }
    if let Some(dec) = desc.get("decoder") {
        out.has_video_decoder = dec.get("has_video_decoder").and_then(|v| v.as_bool());
    }
    out.supports_random_init = desc.get("supports_random_init").and_then(|v| v.as_bool());
    out.latent_dim = desc
        .get("latent_dim")
        .and_then(|v| v.as_int53().ok())
        .and_then(|n| usize::try_from(n).ok());
    Ok(out)
}

/// Compare a loaded [`WorldModelManifest`] against a live [`WorkerDescription`] (`UWM-01` §2).
///
/// Any disagreement is refused with `FROB-REF-512` naming the offending field (`observed` worker
/// value, `required` manifest value); every agreeing checked field returns `"measured:describe:<field>"`.
pub fn verify_describe_handshake(
    manifest: &WorldModelManifest,
    desc: &WorkerDescription,
) -> Result<Vec<String>, WorldModelError> {
    let mut verified = Vec::new();
    if let Some(w_frames) = desc.input_num_frames
        && manifest.num_frames > 0
    {
        if w_frames != manifest.num_frames {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "describe mismatch at /manifest/input.num_frames: observed={w_frames}, required={}",
                    manifest.num_frames
                ),
            });
        }
        verified.push("measured:describe:input.num_frames".to_owned());
    }
    if let Some(w_width) = desc.input_width
        && manifest.frame_width > 0
    {
        if w_width != manifest.frame_width {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "describe mismatch at /manifest/input.width: observed={w_width}, required={}",
                    manifest.frame_width
                ),
            });
        }
        verified.push("measured:describe:input.width".to_owned());
    }
    if let Some(w_height) = desc.input_height
        && manifest.frame_height > 0
    {
        if w_height != manifest.frame_height {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "describe mismatch at /manifest/input.height: observed={w_height}, required={}",
                    manifest.frame_height
                ),
            });
        }
        verified.push("measured:describe:input.height".to_owned());
    }
    if let Some(w_ld) = desc.latent_dim
        && manifest.latent_dim > 0
    {
        if w_ld != manifest.latent_dim {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "describe mismatch at /manifest/latent_dim: observed={w_ld}, required={}",
                    manifest.latent_dim
                ),
            });
        }
        verified.push("measured:describe:latent_dim".to_owned());
    }
    for head in &manifest.release_facts.heads {
        if let Some(w_shape) = desc.heads.get(&head.name) {
            if *w_shape != head.output_shape {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: format!(
                        "describe mismatch at /manifest/head.{}.output_shape: observed={w_shape:?}, required={:?}",
                        head.name, head.output_shape
                    ),
                });
            }
            verified.push(format!("measured:describe:head.{}", head.name));
        } else if !desc.heads.is_empty() {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "describe mismatch at /manifest/head.{}: observed=absent, required={:?}",
                    head.name, head.output_shape
                ),
            });
        }
    }
    if !desc.read_taps.is_empty() && !manifest.tap_layers.is_empty() {
        for required_tap in &manifest.tap_layers {
            if !desc.read_taps.iter().any(|t| t == required_tap) {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: format!(
                        "describe mismatch at /manifest/taps.read: worker lacks manifest read tap `{required_tap}`"
                    ),
                });
            }
        }
        verified.push("measured:describe:taps.read".to_owned());
    }
    for worker_write in &desc.write_taps {
        if !manifest
            .release_facts
            .write_taps
            .iter()
            .any(|t| t == worker_write)
        {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "describe mismatch at /manifest/taps.write: observed worker write tap `{worker_write}` absent from manifest"
                ),
            });
        }
    }
    if !desc.write_taps.is_empty() {
        verified.push("measured:describe:taps.write".to_owned());
    }
    if let Some(w_dec) = desc.has_video_decoder
        && manifest
            .release_facts
            .facts
            .contains_key("decoder.has_video_decoder")
    {
        if w_dec != manifest.has_decoder {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "describe mismatch at /manifest/decoder.has_video_decoder: observed={w_dec}, required={}",
                    manifest.has_decoder
                ),
            });
        }
        verified.push("measured:describe:decoder.has_video_decoder".to_owned());
    }
    if let Some(w_sri) = desc.supports_random_init
        && let Some(m_sri) = manifest.release_facts.supports_random_init
    {
        if w_sri != m_sri {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "describe mismatch at /manifest/worker.supports_random_init: observed={w_sri}, required={m_sri}"
                ),
            });
        }
        verified.push("measured:describe:worker.supports_random_init".to_owned());
    }
    Ok(verified)
}

struct ChildGuard {
    child: Child,
    _stderr_drain: Option<std::thread::JoinHandle<()>>,
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Send `shutdown`, wait up to `min(deadline, now + 2s)` for acknowledgement and graceful exit,
/// and forcibly kill + reap the child if it stalls (`AGENTS.md` Rule 4).
fn shutdown_serve_child(
    guard: &mut ChildGuard,
    mut stdin: ChildStdin,
    reader: &FramedStdoutReader,
    deadline: Instant,
) {
    let shutdown_deadline = deadline.min(Instant::now() + Duration::from_secs(2));
    if let Ok(stop_req) = build_ipc_job_request(
        IpcJobKind::Shutdown,
        "stop",
        &[],
        0,
        &[],
        "pretrained",
        0,
        false,
        DEFAULT_OUTPUT_QUOTA_BYTES,
    ) {
        let _ = write_framed(&mut stdin, &stop_req);
        let _ = reader.recv_before(shutdown_deadline);
    }
    drop(stdin);
    loop {
        match guard.child.try_wait() {
            Ok(Some(_)) => return,
            Ok(None) => {
                if Instant::now() >= shutdown_deadline {
                    let _ = guard.child.kill();
                    let _ = guard.child.wait();
                    return;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(_) => {
                let _ = guard.child.kill();
                let _ = guard.child.wait();
                return;
            }
        }
    }
}

fn verify_edit_applied_ack(
    resp_bytes: &[u8],
    edit: &LatentEditSpec,
) -> Result<(), WorldModelError> {
    let admitted = admit(
        resp_bytes,
        &Limits {
            max_bytes: MAX_JOB_FRAME_BYTES,
            ..Limits::default()
        },
    )
    .map_err(|e| WorldModelError::WorkerFault {
        detail: format!("invalid infer-edit IPC JSON: {e}"),
    })?;
    let ack = admitted
        .value()
        .get("edit_applied")
        .ok_or_else(|| WorldModelError::WorkerFault {
            detail: "infer-edit response omitted `edit_applied` confirmation".to_owned(),
        })?;
    let obs_tap = ack.get("tap").and_then(|v| v.as_str()).unwrap_or("");
    let obs_mode = ack.get("mode").and_then(|v| v.as_str()).unwrap_or("");
    if obs_tap != edit.tap || obs_mode != edit.mode.as_str() {
        return Err(WorldModelError::WorkerFault {
            detail: format!(
                "infer-edit `edit_applied` mismatch: expected ({}, {}), got ({obs_tap}, {obs_mode})",
                edit.tap,
                edit.mode.as_str()
            ),
        });
    }
    Ok(())
}

fn write_framed(stdin: &mut ChildStdin, payload: &[u8]) -> Result<(), WorldModelError> {
    let len = u32::try_from(payload.len()).map_err(|_| WorldModelError::WorkerFault {
        detail: "IPC frame payload length overflows u32".to_owned(),
    })?;
    stdin
        .write_all(&len.to_le_bytes())
        .and_then(|()| stdin.write_all(payload))
        .and_then(|()| stdin.flush())
        .map_err(|e| WorldModelError::WorkerFault {
            detail: format!("failed writing frob.wm.ipc/1 frame: {e}"),
        })
}

/// Background reader over a child's `stdout` supporting hard deadlines (`UWM-01` §4).
struct FramedStdoutReader {
    rx: std::sync::mpsc::Receiver<Result<Vec<u8>, WorldModelError>>,
}

impl FramedStdoutReader {
    fn spawn(mut stdout: ChildStdout, max_bytes: usize) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            loop {
                let mut hdr = [0u8; 4];
                if let Err(e) = stdout.read_exact(&mut hdr) {
                    let _ = tx.send(Err(WorldModelError::WorkerFault {
                        detail: format!("truncated frob.wm.ipc/1 response header: {e}"),
                    }));
                    break;
                }
                let len = u32::from_le_bytes(hdr) as usize;
                if len == 0 || len > max_bytes {
                    let _ = tx.send(Err(WorldModelError::WorkerFault {
                        detail: format!(
                            "frob.wm.ipc/1 response header length {len} out of bounds (1..={max_bytes})"
                        ),
                    }));
                    break;
                }
                let mut body = vec![0u8; len];
                if let Err(e) = stdout.read_exact(&mut body) {
                    let _ = tx.send(Err(WorldModelError::WorkerFault {
                        detail: format!("truncated frob.wm.ipc/1 response body: {e}"),
                    }));
                    break;
                }
                if tx.send(Ok(body)).is_err() {
                    break;
                }
            }
        });
        Self { rx }
    }

    fn check_idle_empty(&self) -> Result<(), WorldModelError> {
        match self.rx.try_recv() {
            Err(std::sync::mpsc::TryRecvError::Empty) => Ok(()),
            Ok(_) => Err(WorldModelError::WorkerFault {
                detail: "resident Track-A worker emitted unsolicited stdout IPC frame".to_owned(),
            }),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Err(WorldModelError::WorkerFault {
                detail: "resident Track-A worker stdout closed unexpectedly".to_owned(),
            }),
        }
    }

    fn recv_before(&self, deadline: Instant) -> Result<Vec<u8>, WorldModelError> {
        let rem = deadline.saturating_duration_since(Instant::now());
        if rem.is_zero() {
            return Err(WorldModelError::WorkerFault {
                detail: "Track-A worker exceeded deadline waiting for IPC frame".to_owned(),
            });
        }
        match self.rx.recv_timeout(rem) {
            Ok(res) => res,
            Err(_) => Err(WorldModelError::WorkerFault {
                detail: "Track-A worker stalled mid-frame past watchdog deadline".to_owned(),
            }),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ScratchFileStat {
    len: u64,
    modified: Option<SystemTime>,
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
    #[cfg(unix)]
    mode: u32,
    #[cfg(unix)]
    mtime_nsec: i64,
    #[cfg(unix)]
    ctime: i64,
    #[cfg(unix)]
    ctime_nsec: i64,
}

fn stat_scratch_regular_file(path: &Path, name: &str) -> Result<ScratchFileStat, WorldModelError> {
    let meta = fs::symlink_metadata(path).map_err(|e| WorldModelError::WorkerFault {
        detail: format!("failed inspecting scratch entry `{name}`: {e}"),
    })?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err(WorldModelError::WorkerFault {
            detail: format!("scratch entry `{name}` must be a regular file"),
        });
    }
    #[cfg(unix)]
    if meta.nlink() != 1 {
        return Err(WorldModelError::WorkerFault {
            detail: format!(
                "scratch entry `{name}` must not be hardlinked (nlink={})",
                meta.nlink()
            ),
        });
    }
    Ok(ScratchFileStat {
        len: meta.len(),
        modified: meta.modified().ok(),
        #[cfg(unix)]
        dev: meta.dev(),
        #[cfg(unix)]
        ino: meta.ino(),
        #[cfg(unix)]
        mode: meta.mode(),
        #[cfg(unix)]
        mtime_nsec: meta.mtime_nsec(),
        #[cfg(unix)]
        ctime: meta.ctime(),
        #[cfg(unix)]
        ctime_nsec: meta.ctime_nsec(),
    })
}

fn snapshot_scratch_dir(dir: &Path) -> Result<BTreeMap<String, ScratchFileStat>, WorldModelError> {
    let mut out = BTreeMap::new();
    let rd = fs::read_dir(dir).map_err(|e| WorldModelError::Io {
        context: "scan worker scratch directory".to_owned(),
        detail: e.to_string(),
    })?;
    for entry in rd {
        let entry = entry.map_err(|e| WorldModelError::Io {
            context: "read worker scratch entry".to_owned(),
            detail: e.to_string(),
        })?;
        let fname = entry
            .file_name()
            .into_string()
            .map_err(|_| WorldModelError::WorkerFault {
                detail: "worker scratch directory contains non-UTF-8 file name".to_owned(),
            })?;
        let stat = stat_scratch_regular_file(&entry.path(), &fname)?;
        out.insert(fname, stat);
    }
    Ok(out)
}

fn verify_staged_inputs_blake3(dir: &Path, staged: &[(&str, &str)]) -> Result<(), WorldModelError> {
    for &(name, expected_b3) in staged {
        let path = dir.join(name);
        let bytes = fs::read(&path).map_err(|e| WorldModelError::WorkerFault {
            detail: format!("failed re-reading staged scratch input `{name}`: {e}"),
        })?;
        let actual_b3 = plain_blake3_hex(&bytes);
        if actual_b3 != expected_b3 {
            return Err(WorldModelError::WorkerFault {
                detail: format!(
                    "worker modified staged scratch input `{name}` in place (expected {expected_b3}, got {actual_b3})"
                ),
            });
        }
    }
    Ok(())
}

fn stage_scratch_input(
    dir: &Path,
    name: &str,
    bytes: &[u8],
    baseline: &mut BTreeMap<String, ScratchFileStat>,
) -> Result<(), WorldModelError> {
    if !is_safe_scratch_name(name, 128) {
        return Err(WorldModelError::WorkerFault {
            detail: format!("unsafe staged input file name `{name}`"),
        });
    }
    if baseline.keys().any(|k| k.eq_ignore_ascii_case(name)) {
        return Err(WorldModelError::WorkerFault {
            detail: format!("staged input `{name}` collides with existing scratch entry"),
        });
    }
    let path = dir.join(name);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|e| WorldModelError::Io {
            context: format!("create staged scratch input `{name}`"),
            detail: e.to_string(),
        })?;
    file.write_all(bytes).map_err(|e| WorldModelError::Io {
        context: format!("write staged scratch input `{name}`"),
        detail: e.to_string(),
    })?;
    file.flush().map_err(|e| WorldModelError::Io {
        context: format!("flush staged scratch input `{name}`"),
        detail: e.to_string(),
    })?;
    drop(file);
    let stat = stat_scratch_regular_file(&path, name)?;
    baseline.insert(name.to_owned(), stat);
    Ok(())
}

struct PersistentServeSession {
    guard: ChildGuard,
    stdin: Option<ChildStdin>,
    reader: FramedStdoutReader,
    scratch_dir: PathBuf,
    worker_source_digest: String,
    known_files: BTreeMap<String, ScratchFileStat>,
    cached_description: Option<WorkerDescription>,
}

impl PersistentServeSession {
    fn abort(mut self) {
        // Drop stdin without sending graceful shutdown so Drop immediately kills & reaps.
        drop(self.stdin.take());
    }

    fn is_alive(&mut self) -> bool {
        self.stdin.is_some() && matches!(self.guard.child.try_wait(), Ok(None))
    }

    fn check_idle_inventory(&self) -> Result<(), WorldModelError> {
        let current = snapshot_scratch_dir(&self.scratch_dir)?;
        if current != self.known_files {
            return Err(WorldModelError::WorkerFault {
                detail: "resident Track-A worker modified scratch directory between jobs"
                    .to_owned(),
            });
        }
        Ok(())
    }

    fn exchange(&mut self, request: &[u8], deadline: Instant) -> Result<Vec<u8>, WorldModelError> {
        self.reader.check_idle_empty()?;
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| WorldModelError::WorkerFault {
                detail: "resident worker stdin closed".to_owned(),
            })?;
        write_framed(stdin, request)?;
        self.reader.recv_before(deadline)
    }

    fn ensure_described(
        &mut self,
        deadline: Instant,
    ) -> Result<WorkerDescription, WorldModelError> {
        self.check_idle_inventory()?;
        self.reader.check_idle_empty()?;
        if let Some(desc) = &self.cached_description {
            return Ok(desc.clone());
        }
        let seq = IPC_JOB_SEQ.fetch_add(1, Ordering::Relaxed);
        let desc_job_id = format!("desc-{seq}");
        let desc_req = build_ipc_job_request(
            IpcJobKind::Describe,
            &desc_job_id,
            &[],
            0,
            &[],
            "pretrained",
            0,
            false,
            DEFAULT_OUTPUT_QUOTA_BYTES,
        )?;
        let resp = self.exchange(&desc_req, deadline)?;
        let after = snapshot_scratch_dir(&self.scratch_dir)?;
        if after != self.known_files {
            return Err(WorldModelError::WorkerFault {
                detail: "worker modified scratch directory during `describe` handshake".to_owned(),
            });
        }
        if let Ok(admitted) = admit(&resp, &Limits::default())
            && let Some(job_val) = admitted.value().get("job_id")
        {
            match job_val.as_str() {
                Some(obs) if obs == desc_job_id => {}
                Some(obs) => {
                    return Err(WorldModelError::WorkerFault {
                        detail: format!(
                            "frob.wm.ipc/1 describe response job_id `{obs}` does not match `{desc_job_id}`"
                        ),
                    });
                }
                None => {
                    return Err(WorldModelError::WorkerFault {
                        detail: "frob.wm.ipc/1 describe response `job_id` must be a string"
                            .to_owned(),
                    });
                }
            }
        }
        let desc = parse_worker_description(&resp)?;
        self.cached_description = Some(desc.clone());
        Ok(desc)
    }
}

impl Drop for PersistentServeSession {
    fn drop(&mut self) {
        if let Some(stdin) = self.stdin.take()
            && matches!(self.guard.child.try_wait(), Ok(None))
        {
            let deadline = Instant::now() + Duration::from_secs(2);
            shutdown_serve_child(&mut self.guard, stdin, &self.reader, deadline);
        }
    }
}

impl SubprocessWorldModel {
    fn spawn_serve_child(&self, scratch_dir: &Path) -> Result<ChildGuard, WorldModelError> {
        let mut cmd = match self.config.program.as_str() {
            "python3" => Command::new("python3"),
            "python" => Command::new("python"),
            "uv" => Command::new("uv"),
            other => {
                return Err(WorldModelError::WorkerFault {
                    detail: format!(
                        "Track-A worker executable `{other}` is not in the fixed allowlist (python3, python, uv)"
                    ),
                });
            }
        };
        let mut args = self.config.args.clone();
        if !args.iter().any(|a| a == "--serve") {
            args.push("--serve".to_owned());
        }
        // Replace or append --scratch-dir (both separate and `--scratch-dir=` forms).
        let scratch_str = scratch_dir.to_string_lossy().into_owned();
        if let Some(pos) = args.iter().position(|a| a.starts_with("--scratch-dir=")) {
            args[pos] = format!("--scratch-dir={scratch_str}");
        } else if let Some(pos) = args.iter().position(|a| a == "--scratch-dir") {
            if pos + 1 < args.len() {
                args[pos + 1] = scratch_str;
            } else {
                args.push(scratch_str);
            }
        } else {
            args.push("--scratch-dir".to_owned());
            args.push(scratch_str);
        }
        let mut child = cmd
            .args(&args)
            .current_dir(scratch_dir)
            .env("HF_HUB_OFFLINE", "1")
            .env("TRANSFORMERS_OFFLINE", "1")
            .env("HF_DATASETS_OFFLINE", "1")
            .env("HF_HUB_DISABLE_TELEMETRY", "1")
            .env("TOKENIZERS_PARALLELISM", "false")
            .env("PYTHONDONTWRITEBYTECODE", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| WorldModelError::WorkerFault {
                detail: format!(
                    "failed spawning persistent Track-A worker `{}`: {e}",
                    self.config.program
                ),
            })?;
        self.spawns.fetch_add(1, Ordering::SeqCst);
        // Drain stderr continuously in the background so noisy Python/PyTorch logs
        // can never fill the OS pipe buffer and deadlock the worker.
        let stderr_drain = child.stderr.take().map(|mut err_pipe| {
            std::thread::spawn(move || {
                let mut sink = [0u8; 8192];
                while let Ok(n) = err_pipe.read(&mut sink) {
                    if n == 0 {
                        break;
                    }
                }
            })
        });
        Ok(ChildGuard {
            child,
            _stderr_drain: stderr_drain,
        })
    }

    fn spawn_persistent_session(
        &self,
        worker_source_digest: String,
    ) -> Result<PersistentServeSession, WorldModelError> {
        let seq = IPC_JOB_SEQ.fetch_add(1, Ordering::Relaxed);
        let stamp_ns = SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let scratch_dir = self
            .config
            .scratch_dir
            .join(format!("serve-{}-{stamp_ns}-{seq}", std::process::id()));
        fs::create_dir_all(&self.config.scratch_dir).map_err(|e| WorldModelError::Io {
            context: "create persistent serve scratch root".to_owned(),
            detail: e.to_string(),
        })?;
        fs::create_dir(&scratch_dir).map_err(|e| WorldModelError::Io {
            context: "create persistent serve scratch dir".to_owned(),
            detail: e.to_string(),
        })?;
        let mut guard = self.spawn_serve_child(&scratch_dir)?;
        let stdin = guard
            .child
            .stdin
            .take()
            .ok_or_else(|| WorldModelError::WorkerFault {
                detail: "worker stdin unavailable".to_owned(),
            })?;
        let stdout = guard
            .child
            .stdout
            .take()
            .ok_or_else(|| WorldModelError::WorkerFault {
                detail: "worker stdout unavailable".to_owned(),
            })?;
        let reader = FramedStdoutReader::spawn(stdout, MAX_JOB_FRAME_BYTES);
        Ok(PersistentServeSession {
            guard,
            stdin: Some(stdin),
            reader,
            scratch_dir,
            worker_source_digest,
            known_files: BTreeMap::new(),
            cached_description: None,
        })
    }

    /// Borrow the resident `--serve` session, spawning it lazily and tearing it down immediately
    /// on any worker/protocol/inventory fault so a corrupted child is never reused.
    fn with_persistent_session<T, F>(&self, op: F) -> Result<T, WorldModelError>
    where
        F: FnOnce(&mut PersistentServeSession, Instant) -> Result<T, WorldModelError>,
    {
        let source_digest = self.worker_source_digest()?;
        let mut slot = self.session.lock().unwrap_or_else(|e| {
            let mut inner = e.into_inner();
            if let Some(poisoned) = inner.take() {
                poisoned.abort();
            }
            inner
        });
        let mut sess = match slot.take() {
            Some(mut existing) => {
                if !existing.is_alive() {
                    existing.abort();
                    self.spawn_persistent_session(source_digest)?
                } else if existing.worker_source_digest == source_digest {
                    existing
                } else {
                    drop(existing);
                    self.spawn_persistent_session(source_digest)?
                }
            }
            None => self.spawn_persistent_session(source_digest)?,
        };
        let deadline =
            Instant::now() + Duration::from_millis(self.config.watchdog_timeout_ms.max(50));
        match op(&mut sess, deadline) {
            Ok(value) => {
                *slot = Some(sess);
                Ok(value)
            }
            Err(err) => {
                if matches!(err, WorldModelError::ManifestCorrupt { .. })
                    && sess.is_alive()
                    && sess.check_idle_inventory().is_ok()
                    && sess.reader.check_idle_empty().is_ok()
                {
                    *slot = Some(sess);
                } else {
                    sess.abort();
                }
                Err(err)
            }
        }
    }

    /// Execute the `describe` job against the resident Track-A `--serve` worker (`UWM-01` §2).
    pub fn describe(&self) -> Result<WorkerDescription, WorldModelError> {
        self.with_persistent_session(|sess, deadline| sess.ensure_described(deadline))
    }

    /// Check whether `LatentCache` already has a verified entry for `(clip, tap_layers)`.
    pub fn has_cached_window(
        &self,
        clip: &FrameWindowInput,
        tap_layers: &[String],
        seed: u64,
    ) -> Result<bool, WorldModelError> {
        let clip_digest = clip.clip_digest_hex();
        let cache_key = LatentCache::compute_inference_key(
            self.config.model_weight_id.as_str(),
            &clip_digest,
            &self.config.window_spec.descriptor(),
            tap_layers,
            seed,
            &self.inference_identity(&clip.scope)?,
        );
        let key = cache_key.to_hex();
        Ok(self
            .cache
            .get_with_mark(&key, tap_layers)?
            .is_some_and(|(json, ..)| self.parse_cached_outputs(&key, &json, 0.1).is_some()))
    }

    fn run_serve_infer_once(
        &self,
        frames_npy_bytes: &[u8],
        tap_layers: &[String],
        seed: u64,
        pool_tokens: bool,
        dt_s: f64,
    ) -> Result<(ParsedIpcOutputs, BTreeMap<String, NpyArray>), WorldModelError> {
        validate_tap_layers_for_worker(tap_layers, true)?;
        let input_b3 = plain_blake3_hex(frames_npy_bytes);
        self.with_persistent_session(|sess, deadline| {
            sess.check_idle_inventory()?;
            let seq = IPC_JOB_SEQ.fetch_add(1, Ordering::Relaxed);
            let job_id = format!("j{seq}");
            let input_name = format!("{job_id}_frames.npy");
            let infer_req = build_ipc_job_request(
                IpcJobKind::Infer,
                &job_id,
                &[(&input_name, &input_b3)],
                seed,
                tap_layers,
                "pretrained",
                0,
                pool_tokens,
                DEFAULT_OUTPUT_QUOTA_BYTES,
            )?;
            let mut before = sess.known_files.clone();
            stage_scratch_input(
                &sess.scratch_dir,
                &input_name,
                frames_npy_bytes,
                &mut before,
            )?;
            self.invocations.fetch_add(1, Ordering::SeqCst);
            let resp_bytes = sess.exchange(&infer_req, deadline)?;
            let (layers, after) = verify_and_read_serve_outputs_delta(
                &sess.scratch_dir,
                &resp_bytes,
                tap_layers,
                &job_id,
                &before,
                &[(&input_name, &input_b3)],
                DEFAULT_OUTPUT_QUOTA_BYTES,
            )?;
            let parsed = parse_ipc_rich_outputs(&resp_bytes, dt_s)?;
            sess.known_files = after;
            Ok((parsed, layers))
        })
    }

    /// Execute `describe` handshake + verified `--serve` inference on raw `.npy` frames
    /// (e.g., `(16, H, W, 3)` uint8 RGB frames for BADAS 3.0), checking `ReleaseFacts::require_for_verb`
    /// BEFORE starting any worker and persisting `WmMark` sidecar in `LatentCache`.
    #[allow(clippy::too_many_arguments)]
    pub fn infer_raw_npy_window(
        &self,
        manifest: &WorldModelManifest,
        model_mark: &WmMark,
        clip_id: &str,
        scope: &DatasetScope,
        raw_npy_bytes: &[u8],
        tap_layers: &[String],
        seed: u64,
        pool_tokens: bool,
    ) -> Result<(WorldModelOutput, Option<LatentTapBundle>, Vec<String>), WorldModelError> {
        self.infer_raw_npy_window_with_init(
            manifest,
            model_mark,
            clip_id,
            scope,
            raw_npy_bytes,
            tap_layers,
            seed,
            pool_tokens,
            "pretrained",
            0,
        )
    }

    /// Execute `describe` handshake + verified `--serve` inference on raw `.npy` frames with
    /// explicit initialization mode (`"pretrained"` or `"random"` for `UWM-02` §2a random-init
    /// controls), keeping random-init cache entries strictly isolated from pretrained caches.
    #[allow(clippy::too_many_arguments)]
    pub fn infer_raw_npy_window_with_init(
        &self,
        manifest: &WorldModelManifest,
        model_mark: &WmMark,
        clip_id: &str,
        scope: &DatasetScope,
        raw_npy_bytes: &[u8],
        tap_layers: &[String],
        seed: u64,
        pool_tokens: bool,
        init_mode: &str,
        init_seed: u64,
    ) -> Result<(WorldModelOutput, Option<LatentTapBundle>, Vec<String>), WorldModelError> {
        self.infer_raw_npy_window_with_sensor_speed(
            manifest,
            model_mark,
            clip_id,
            scope,
            raw_npy_bytes,
            tap_layers,
            seed,
            pool_tokens,
            init_mode,
            init_seed,
            None,
        )
    }

    /// Execute `describe` handshake + verified `--serve` inference on raw `.npy` frames with
    /// optional ground-truth simulator/vehicle `sensor_speed_mps` (`speed_source="sensor"` in
    /// BADAS 3.0), isolating sensor-speed cache entries from video-head entries in `LatentCache`.
    #[allow(clippy::too_many_arguments)]
    pub fn infer_raw_npy_window_with_sensor_speed(
        &self,
        manifest: &WorldModelManifest,
        model_mark: &WmMark,
        clip_id: &str,
        scope: &DatasetScope,
        raw_npy_bytes: &[u8],
        tap_layers: &[String],
        seed: u64,
        pool_tokens: bool,
        init_mode: &str,
        init_seed: u64,
        sensor_speed_mps: Option<f64>,
    ) -> Result<(WorldModelOutput, Option<LatentTapBundle>, Vec<String>), WorldModelError> {
        let t0 = Instant::now();
        if !matches!(init_mode, "pretrained" | "random") {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "invalid init_mode `{init_mode}`; expected `pretrained` or `random`"
                ),
            });
        }
        if let Some(speed) = sensor_speed_mps
            && (!speed.is_finite() || !(0.0..=f64::from(f32::MAX)).contains(&speed))
        {
            return Err(WorldModelError::InvalidArgument {
                field: "sensor_speed_mps".to_owned(),
                detail: format!(
                    "sensor_speed_mps must be a finite nonnegative float32 speed, got {speed}"
                ),
            });
        }
        // Pre-flight manifest check BEFORE starting any worker (UWM-01 §2).
        manifest
            .release_facts
            .require_for_verb("wm.infer", !tap_layers.is_empty())?;
        if init_mode == "random" {
            let _ = manifest
                .release_facts
                .require("worker.supports_random_init")?;
            if manifest.release_facts.supports_random_init != Some(true) {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: "pointer=/manifest/worker.supports_random_init observed=false: random-init inference refused"
                        .to_owned(),
                });
            }
        }
        validate_tap_layers_for_worker(tap_layers, true)?;
        // Pre-flight frame count check against manifest window spec (FROB-REF-515) when raw .npy carries shape.
        if let Some(obs_frames) = peek_npy_first_dim(raw_npy_bytes)
            && self.config.window_spec.num_frames > 0
            && obs_frames < self.config.window_spec.num_frames
        {
            return Err(WorldModelError::FrameWindowShort {
                observed: obs_frames,
                required: self.config.window_spec.num_frames,
                detail: format!(
                    "raw npy clip `{clip_id}` has {obs_frames} frames; manifest requires {}",
                    self.config.window_spec.num_frames
                ),
            });
        }
        let clip_digest = domain_hash_hex("frob.wm.raw_clip/1", raw_npy_bytes);
        let mut cache_desc = if init_mode == "random" {
            format!(
                "{}:pool={pool_tokens}:init=random:{init_seed}",
                self.config.window_spec.descriptor()
            )
        } else {
            format!(
                "{}:pool={pool_tokens}",
                self.config.window_spec.descriptor()
            )
        };
        if let Some(speed) = sensor_speed_mps {
            let clean_speed = if speed == 0.0 { 0.0 } else { speed };
            cache_desc.push_str(&format!(":sensor_speed={:016x}", clean_speed.to_bits()));
        }
        let mark_json = model_mark.to_sidecar_json(&[])?;
        let worker_identity = format!(
            "{}:mark={}",
            self.inference_identity(scope)?,
            domain_hash_hex("frob.wm.model_mark/1", mark_json.as_bytes()),
        );
        let cache_key = LatentCache::compute_inference_key(
            self.config.model_weight_id.as_str(),
            &clip_digest,
            &cache_desc,
            tap_layers,
            seed,
            &worker_identity,
        );
        let key_hex = cache_key.to_hex();
        let dt_s = manifest
            .release_facts
            .head_of_kind(HeadKind::Trajectories)
            .map_or(0.1, |h| if h.dt_s > 0.0 { h.dt_s } else { 0.1 });

        if let Some((cached_json, bundle, cached_mark)) =
            self.cache.get_with_mark(&key_hex, tap_layers)?
            && let Some(parsed) = self.parse_cached_outputs(&key_hex, &cached_json, dt_s)
        {
            let expected_mark =
                WmMark::join(&[model_mark, &WmMark::from_scope_and_licence(scope, None)]);
            let mark = match cached_mark {
                Some(cm) => WmMark::join(&[&cm, &expected_mark]),
                None => expected_mark,
            };
            return Ok((
                WorldModelOutput {
                    model_weight_id: self.config.model_weight_id.clone(),
                    clip_digest_hex: clip_digest,
                    latent_cache_key_hex: key_hex,
                    cache_hit: true,
                    padded_window: false,
                    heads: parsed.heads,
                    speed_mps: Some(parsed.speed_mps),
                    speed_head_mps: parsed.speed_head_mps,
                    speed_source: parsed.speed_source,
                    collision_risk: Some(parsed.collision_risk),
                    risk_logit: parsed.risk_logit,
                    ego_path_xy: parsed.ego_path_xy,
                    candidate_trajectories: parsed.candidate_trajectories,
                    trajectory_dt_s: parsed.trajectory_dt_s,
                    trajectory_best_mode: parsed.trajectory_best_mode,
                    trajectory_controls: parsed.trajectory_controls,
                    selected_control_plan: parsed.selected_control_plan,
                    action_cmd: None,
                    wall_ms: t0.elapsed().as_millis() as u64,
                    determinism: WmDeterminism::D2,
                    synthetic_label: parsed.synthetic_label,
                    mark,
                },
                if tap_layers.is_empty() {
                    None
                } else {
                    Some(bundle)
                },
                vec!["measured:cache_hit".to_owned()],
            ));
        }

        // Persistent resident worker session: reuse live child across repeated clips/inits!
        let input_b3 = plain_blake3_hex(raw_npy_bytes);
        let verify_tol = self.config.verify_d2_tolerance;
        if let Some(tol) = verify_tol
            && (!tol.is_finite() || tol < 0.0)
        {
            return Err(WorldModelError::DeterminismDrift {
                max_abs_diff: f64::INFINITY,
                tolerance: tol,
            });
        }
        let (measured_describe, parsed, layers) =
            self.with_persistent_session(|sess, deadline| {
                // 1. Handshake: describe once per spawned process -> verify against caller manifest.
                let desc = sess.ensure_described(deadline)?;
                let measured_describe = verify_describe_handshake(manifest, &desc)?;

                let mut run_one = || -> Result<(ParsedIpcOutputs, BTreeMap<String, NpyArray>), WorldModelError> {
                    // 2. Stage unique input and execute inference over the resident process.
                    sess.check_idle_inventory()?;
                    let seq = IPC_JOB_SEQ.fetch_add(1, Ordering::Relaxed);
                    let job_id = format!("live{seq}");
                    let input_name = format!("{job_id}_frames.npy");
                    let infer_req = build_ipc_job_request_with_options(
                        IpcJobKind::Infer,
                        &job_id,
                        &[(&input_name, &input_b3)],
                        seed,
                        tap_layers,
                        init_mode,
                        init_seed,
                        pool_tokens,
                        DEFAULT_OUTPUT_QUOTA_BYTES,
                        None,
                        sensor_speed_mps,
                    )?;
                    let mut before = sess.known_files.clone();
                    stage_scratch_input(
                        &sess.scratch_dir,
                        &input_name,
                        raw_npy_bytes,
                        &mut before,
                    )?;
                    self.invocations.fetch_add(1, Ordering::SeqCst);
                    let resp_bytes = sess.exchange(&infer_req, deadline)?;
                    let (layers, after) = verify_and_read_serve_outputs_delta(
                        &sess.scratch_dir,
                        &resp_bytes,
                        tap_layers,
                        &job_id,
                        &before,
                        &[(&input_name, &input_b3)],
                        DEFAULT_OUTPUT_QUOTA_BYTES,
                    )?;
                    let parsed = parse_ipc_rich_outputs(&resp_bytes, dt_s)?;
                    sess.known_files = after;
                    Ok((parsed, layers))
                };

                let (parsed1, layers1) = run_one()?;
                if let Some(tol) = verify_tol {
                    let (parsed2, layers2) = run_one()?;
                    verify_d2_repeat_outputs(&parsed1, &layers1, &parsed2, &layers2, tol)?;
                }
                Ok((measured_describe, parsed1, layers1))
            })?;
        let bundle = LatentTapBundle {
            cache_key_hex: key_hex.clone(),
            layers,
        };
        let clip_mark = WmMark::from_scope_and_licence(scope, None);
        let joined_mark = WmMark::join(&[model_mark, &clip_mark]);
        let parent_digests = vec![
            self.config.model_weight_id.as_str().to_owned(),
            format!("clip:{clip_id}:{clip_digest}"),
        ];
        self.cache.put_marked(
            &key_hex,
            &parsed.raw_json,
            &bundle,
            Some(&joined_mark),
            &parent_digests,
        )?;

        Ok((
            WorldModelOutput {
                model_weight_id: self.config.model_weight_id.clone(),
                clip_digest_hex: clip_digest,
                latent_cache_key_hex: key_hex,
                cache_hit: false,
                padded_window: false,
                heads: parsed.heads,
                speed_mps: Some(parsed.speed_mps),
                speed_head_mps: parsed.speed_head_mps,
                speed_source: parsed.speed_source,
                collision_risk: Some(parsed.collision_risk),
                risk_logit: parsed.risk_logit,
                ego_path_xy: parsed.ego_path_xy,
                candidate_trajectories: parsed.candidate_trajectories,
                trajectory_dt_s: parsed.trajectory_dt_s,
                trajectory_best_mode: parsed.trajectory_best_mode,
                trajectory_controls: parsed.trajectory_controls,
                selected_control_plan: parsed.selected_control_plan,
                action_cmd: None,
                wall_ms: t0.elapsed().as_millis() as u64,
                determinism: WmDeterminism::D2,
                synthetic_label: parsed.synthetic_label,
                mark: joined_mark,
            },
            if tap_layers.is_empty() {
                None
            } else {
                Some(bundle)
            },
            measured_describe,
        ))
    }

    /// Execute a live causal activation edit (`frob.wm.ipc/1` `infer-edit`) against a Track-A
    /// `--serve` worker (e.g., BADAS 3.0 directional erasure / addition on any of the 41 write
    /// taps), verifying `taps.write` admission BEFORE spawning and NEVER polluting `LatentCache`.
    #[allow(clippy::too_many_arguments)]
    pub fn infer_edit_raw_npy_window(
        &self,
        manifest: &WorldModelManifest,
        model_mark: &WmMark,
        clip_id: &str,
        scope: &DatasetScope,
        raw_npy_bytes: &[u8],
        tap_layers: &[String],
        edit: &LatentEditSpec,
        seed: u64,
        pool_tokens: bool,
    ) -> Result<(WorldModelOutput, Option<LatentTapBundle>, Vec<String>), WorldModelError> {
        let t0 = Instant::now();
        manifest
            .release_facts
            .require_for_verb("wm.infer", !tap_layers.is_empty())?;
        manifest
            .release_facts
            .require_for_verb("wm.probe-latent:causal", true)?;
        if !manifest
            .release_facts
            .write_taps
            .iter()
            .any(|t| t == &edit.tap)
        {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "pointer=/manifest/taps.write observed=`{}`: requested edit tap is not a declared write tap",
                    edit.tap
                ),
            });
        }
        if edit.direction.is_empty()
            || edit.direction.iter().any(|v| !v.is_finite())
            || !edit.scale.is_finite()
            || !edit.bias.is_finite()
        {
            return Err(WorldModelError::ProbeInput {
                detail: "infer-edit requires non-empty finite direction, scale, and bias"
                    .to_owned(),
            });
        }
        validate_tap_layers_for_worker(tap_layers, true)?;
        if let Some(obs_frames) = peek_npy_first_dim(raw_npy_bytes)
            && self.config.window_spec.num_frames > 0
            && obs_frames < self.config.window_spec.num_frames
        {
            return Err(WorldModelError::FrameWindowShort {
                observed: obs_frames,
                required: self.config.window_spec.num_frames,
                detail: format!(
                    "raw npy clip `{clip_id}` has {obs_frames} frames; manifest requires {}",
                    self.config.window_spec.num_frames
                ),
            });
        }

        let dir_bytes = NpyArray::new(
            vec![edit.direction.len()],
            NpyDtype::F64,
            edit.direction.clone(),
        )?
        .encode_npy()?;
        let clip_digest = domain_hash_hex("frob.wm.raw_clip/1", raw_npy_bytes);
        let dir_digest = plain_blake3_hex(&dir_bytes);
        let dt_s = manifest
            .release_facts
            .head_of_kind(HeadKind::Trajectories)
            .map_or(0.1, |h| if h.dt_s > 0.0 { h.dt_s } else { 0.1 });

        let input_b3 = plain_blake3_hex(raw_npy_bytes);
        let (measured_describe, parsed, layers) =
            self.with_persistent_session(|sess, deadline| {
                // 1. Handshake: describe once per spawned process -> verify against manifest.
                let desc = sess.ensure_described(deadline)?;
                let measured_describe = verify_describe_handshake(manifest, &desc)?;

                // 2. Stage unique frames + direction vector and run infer-edit over resident process.
                sess.check_idle_inventory()?;
                let seq = IPC_JOB_SEQ.fetch_add(1, Ordering::Relaxed);
                let job_id = format!("edit{seq}");
                let input_name = format!("{job_id}_frames.npy");
                let dir_name = format!("{job_id}_dir.npy");
                let edit_req = build_ipc_job_request_with_edit(
                    IpcJobKind::InferEdit,
                    &job_id,
                    &[(&input_name, &input_b3), (&dir_name, &dir_digest)],
                    seed,
                    tap_layers,
                    "pretrained",
                    0,
                    pool_tokens,
                    DEFAULT_OUTPUT_QUOTA_BYTES,
                    Some(IpcEditParam {
                        tap: &edit.tap,
                        mode: edit.mode,
                        direction_input: &dir_name,
                        scale: edit.scale,
                        bias: edit.bias,
                    }),
                )?;
                let mut before = sess.known_files.clone();
                stage_scratch_input(&sess.scratch_dir, &input_name, raw_npy_bytes, &mut before)?;
                stage_scratch_input(&sess.scratch_dir, &dir_name, &dir_bytes, &mut before)?;
                self.invocations.fetch_add(1, Ordering::SeqCst);
                let resp_bytes = sess.exchange(&edit_req, deadline)?;
                let (layers, after) = verify_and_read_serve_outputs_delta(
                    &sess.scratch_dir,
                    &resp_bytes,
                    tap_layers,
                    &job_id,
                    &before,
                    &[(&input_name, &input_b3), (&dir_name, &dir_digest)],
                    DEFAULT_OUTPUT_QUOTA_BYTES,
                )?;
                verify_edit_applied_ack(&resp_bytes, edit)?;
                let parsed = parse_ipc_rich_outputs(&resp_bytes, dt_s)?;
                sess.known_files = after;
                Ok((measured_describe, parsed, layers))
            })?;
        let clean_scale = if edit.scale == 0.0 { 0.0 } else { edit.scale };
        let clean_bias = if edit.bias == 0.0 { 0.0 } else { edit.bias };
        let edit_key_hex = LatentCache::compute_key(
            self.config.model_weight_id.as_str(),
            &clip_digest,
            &format!(
                "{}:pool={pool_tokens}:edit:{}:{}:{}:{}:{}",
                self.config.window_spec.descriptor(),
                edit.tap,
                edit.mode.as_str(),
                dir_digest,
                clean_scale.to_bits(),
                clean_bias.to_bits()
            ),
            tap_layers,
        )
        .to_hex();
        let bundle = LatentTapBundle {
            cache_key_hex: edit_key_hex.clone(),
            layers,
        };
        let clip_mark = WmMark::from_scope_and_licence(scope, None);
        let joined_mark = WmMark::join(&[model_mark, &clip_mark]);

        Ok((
            WorldModelOutput {
                model_weight_id: self.config.model_weight_id.clone(),
                clip_digest_hex: clip_digest,
                latent_cache_key_hex: edit_key_hex,
                cache_hit: false,
                padded_window: false,
                heads: parsed.heads,
                speed_mps: Some(parsed.speed_mps),
                speed_head_mps: parsed.speed_head_mps,
                speed_source: parsed.speed_source,
                collision_risk: Some(parsed.collision_risk),
                risk_logit: parsed.risk_logit,
                ego_path_xy: parsed.ego_path_xy,
                candidate_trajectories: parsed.candidate_trajectories,
                trajectory_dt_s: parsed.trajectory_dt_s,
                trajectory_best_mode: parsed.trajectory_best_mode,
                trajectory_controls: parsed.trajectory_controls,
                selected_control_plan: parsed.selected_control_plan,
                action_cmd: None,
                wall_ms: t0.elapsed().as_millis() as u64,
                determinism: WmDeterminism::D2,
                synthetic_label: parsed.synthetic_label,
                mark: joined_mark,
            },
            if tap_layers.is_empty() {
                None
            } else {
                Some(bundle)
            },
            measured_describe,
        ))
    }
}

/// Verify two back-to-back worker inference runs agree within D2 tolerance (`FROB-REF-514`).
fn verify_d2_repeat_outputs(
    parsed1: &ParsedIpcOutputs,
    layers1: &BTreeMap<String, NpyArray>,
    parsed2: &ParsedIpcOutputs,
    layers2: &BTreeMap<String, NpyArray>,
    tol: f64,
) -> Result<(), WorldModelError> {
    let drift_inf = || WorldModelError::DeterminismDrift {
        max_abs_diff: f64::INFINITY,
        tolerance: tol,
    };
    if !tol.is_finite() || tol < 0.0 {
        return Err(drift_inf());
    }
    if parsed1.synthetic_label != parsed2.synthetic_label
        || parsed1.speed_source != parsed2.speed_source
        || parsed1.trajectory_best_mode != parsed2.trajectory_best_mode
        || parsed1.ego_path_xy.len() != parsed2.ego_path_xy.len()
        || parsed1.candidate_trajectories.len() != parsed2.candidate_trajectories.len()
        || parsed1.trajectory_controls.len() != parsed2.trajectory_controls.len()
        || parsed1.selected_control_plan.len() != parsed2.selected_control_plan.len()
        || layers1.len() != layers2.len()
    {
        return Err(drift_inf());
    }
    let mut max_diff = 0.0_f64;
    let mut check_f64 = |a: f64, b: f64| -> Result<(), WorldModelError> {
        if !a.is_finite() || !b.is_finite() {
            return Err(drift_inf());
        }
        let d = (a - b).abs();
        if !d.is_finite() {
            return Err(drift_inf());
        }
        if d > max_diff {
            max_diff = d;
        }
        Ok(())
    };
    check_f64(parsed1.speed_mps, parsed2.speed_mps)?;
    check_f64(parsed1.collision_risk, parsed2.collision_risk)?;
    for (a, b) in [
        (parsed1.speed_head_mps, parsed2.speed_head_mps),
        (parsed1.risk_logit, parsed2.risk_logit),
        (parsed1.trajectory_dt_s, parsed2.trajectory_dt_s),
    ] {
        match (a, b) {
            (Some(x), Some(y)) => check_f64(x, y)?,
            (None, None) => {}
            _ => return Err(drift_inf()),
        }
    }
    for (p1, p2) in parsed1.ego_path_xy.iter().zip(&parsed2.ego_path_xy) {
        check_f64(p1[0], p2[0])?;
        check_f64(p1[1], p2[1])?;
    }
    for (c1, c2) in parsed1
        .candidate_trajectories
        .iter()
        .zip(&parsed2.candidate_trajectories)
    {
        if c1.mode_index != c2.mode_index || c1.waypoints.len() != c2.waypoints.len() {
            return Err(drift_inf());
        }
        check_f64(c1.probability, c2.probability)?;
        for (w1, w2) in c1.waypoints.iter().zip(&c2.waypoints) {
            check_f64(w1[0], w2[0])?;
            check_f64(w1[1], w2[1])?;
            check_f64(w1[2], w2[2])?;
        }
    }
    for (m1, m2) in parsed1
        .trajectory_controls
        .iter()
        .zip(&parsed2.trajectory_controls)
    {
        if m1.len() != m2.len() {
            return Err(drift_inf());
        }
        for (s1, s2) in m1.iter().zip(m2) {
            check_f64(s1[0], s2[0])?;
            check_f64(s1[1], s2[1])?;
        }
    }
    for (s1, s2) in parsed1
        .selected_control_plan
        .iter()
        .zip(&parsed2.selected_control_plan)
    {
        check_f64(s1.accel_mps2, s2.accel_mps2)?;
        check_f64(s1.curvature_inv_m, s2.curvature_inv_m)?;
        check_f64(s1.steering_rad, s2.steering_rad)?;
        check_f64(s1.target_speed_mps, s2.target_speed_mps)?;
    }
    for (name, arr1) in layers1 {
        let arr2 = layers2.get(name).ok_or_else(drift_inf)?;
        if arr1.shape != arr2.shape
            || arr1.dtype != arr2.dtype
            || arr1.data.len() != arr2.data.len()
        {
            return Err(drift_inf());
        }
        for (&a, &b) in arr1.data.iter().zip(arr2.data.iter()) {
            check_f64(a, b)?;
        }
    }
    if !max_diff.is_finite() || max_diff > tol {
        return Err(WorldModelError::DeterminismDrift {
            max_abs_diff: max_diff,
            tolerance: tol,
        });
    }
    Ok(())
}

/// Safely inspect the first shape dimension of any NumPy `.npy` v1/v2/v3 header (including uint8 RGB frames).
///
/// Returns `Some(0)` for valid 0-D scalar `.npy` buffers (`'shape': ()`) so pre-flight frame-count
/// validation catches them instead of silently bypassing `FROB-REF-515`.
fn peek_npy_first_dim(bytes: &[u8]) -> Option<usize> {
    if bytes.len() < 10 || &bytes[..6] != b"\x93NUMPY" {
        return None;
    }
    let (start, hdr_len) = match (bytes[6], bytes[7]) {
        (1, 0) => (10usize, u16::from_le_bytes([bytes[8], bytes[9]]) as usize),
        (2, 0) | (3, 0) if bytes.len() >= 12 => (
            12usize,
            u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize,
        ),
        _ => return None,
    };
    if hdr_len > crate::npy::MAX_NPY_HEADER_BYTES || bytes.len() < start.checked_add(hdr_len)? {
        return None;
    }
    let hdr = std::str::from_utf8(&bytes[start..start + hdr_len]).ok()?;
    let (_, _, shape) = crate::npy::parse_npy_header_dict(hdr).ok()?;
    Some(shape.first().copied().unwrap_or(0))
}

type ServeOutputsDelta = (
    BTreeMap<String, NpyArray>,
    BTreeMap<String, ScratchFileStat>,
);

fn verify_and_read_serve_outputs_delta(
    scratch_dir: &Path,
    resp_bytes: &[u8],
    tap_layers: &[String],
    job_id: &str,
    baseline: &BTreeMap<String, ScratchFileStat>,
    staged_inputs: &[(&str, &str)],
    output_quota_bytes: u64,
) -> Result<ServeOutputsDelta, WorldModelError> {
    let (layers, verified_after) = verify_and_read_serve_outputs_inner(
        scratch_dir,
        resp_bytes,
        tap_layers,
        job_id,
        Some(baseline),
        &[],
        output_quota_bytes,
    )?;
    let verified_after = verified_after.expect("delta mode always produces verified snapshot");
    // Re-hash the current job's staged inputs to catch same-size, same-timer-tick in-place overwrites.
    verify_staged_inputs_blake3(scratch_dir, staged_inputs)?;
    // Re-snapshot after all reads so a live worker cannot sneak new/modified files into known_files.
    let post_read = snapshot_scratch_dir(scratch_dir)?;
    if post_read != verified_after {
        return Err(WorldModelError::WorkerFault {
            detail: "resident Track-A worker modified scratch directory during output verification"
                .to_owned(),
        });
    }
    Ok((layers, verified_after))
}

/// Verify response `outputs` quota + per-file BLAKE3 digests BEFORE reading and decoding `.npy`/`.npz` taps (`UWM-01` §3).
#[cfg(test)]
fn verify_and_read_serve_outputs(
    scratch_dir: &Path,
    resp_bytes: &[u8],
    tap_layers: &[String],
    job_id: &str,
    allowed_inputs: &[&str],
    output_quota_bytes: u64,
) -> Result<BTreeMap<String, NpyArray>, WorldModelError> {
    verify_and_read_serve_outputs_inner(
        scratch_dir,
        resp_bytes,
        tap_layers,
        job_id,
        None,
        allowed_inputs,
        output_quota_bytes,
    )
    .map(|(layers, _)| layers)
}

#[allow(clippy::type_complexity)]
fn verify_and_read_serve_outputs_inner(
    scratch_dir: &Path,
    resp_bytes: &[u8],
    tap_layers: &[String],
    job_id: &str,
    baseline: Option<&BTreeMap<String, ScratchFileStat>>,
    allowed_inputs: &[&str],
    output_quota_bytes: u64,
) -> Result<
    (
        BTreeMap<String, NpyArray>,
        Option<BTreeMap<String, ScratchFileStat>>,
    ),
    WorldModelError,
> {
    let admitted =
        admit(resp_bytes, &Limits::default()).map_err(|e| WorldModelError::WorkerFault {
            detail: format!("malformed frob.wm.ipc/1 response: {e}"),
        })?;
    let root = admitted.value();
    if let Some(status_val) = root.get("status")
        && status_val.as_str() != Some("ok")
    {
        let detail = match status_val.as_str() {
            Some(s) => format!("Track-A worker returned error status `{s}`"),
            None => "Track-A worker returned non-string `status` field".to_owned(),
        };
        return Err(WorldModelError::WorkerFault { detail });
    }
    if let Some(job_val) = root.get("job_id") {
        match job_val.as_str() {
            Some(obs_job_id) if obs_job_id == job_id => {}
            Some(obs_job_id) => {
                return Err(WorldModelError::WorkerFault {
                    detail: format!(
                        "frob.wm.ipc/1 response job_id `{obs_job_id}` does not match `{job_id}`"
                    ),
                });
            }
            None => {
                return Err(WorldModelError::WorkerFault {
                    detail: "frob.wm.ipc/1 response `job_id` must be a string".to_owned(),
                });
            }
        }
    }
    let outputs_arr = root
        .get("outputs")
        .and_then(|v| v.as_array())
        .ok_or_else(|| WorldModelError::WorkerFault {
            detail: "frob.wm.ipc/1 response missing `outputs` list".to_owned(),
        })?;
    let mut declared: BTreeMap<String, (u64, String)> = BTreeMap::new();
    let mut seen_folded: BTreeSet<String> = BTreeSet::new();
    let mut sum_bytes: u64 = 0;
    for entry in outputs_arr {
        let name = entry.get("name").and_then(|v| v.as_str()).ok_or_else(|| {
            WorldModelError::WorkerFault {
                detail: "worker output entry missing `name`".to_owned(),
            }
        })?;
        if !is_safe_scratch_name(name, 128) {
            return Err(WorldModelError::WorkerFault {
                detail: format!("unsafe worker output file name `{name}`"),
            });
        }
        let folded = name.to_ascii_lowercase();
        if !seen_folded.insert(folded.clone()) {
            return Err(WorldModelError::WorkerFault {
                detail: format!("duplicate or case-colliding worker output name `{name}`"),
            });
        }
        if let Some(before) = baseline
            && before.keys().any(|k| k.to_ascii_lowercase() == folded)
        {
            return Err(WorldModelError::WorkerFault {
                detail: format!("worker output `{name}` collides with pre-existing scratch file"),
            });
        }
        let b3 = entry
            .get("blake3")
            .and_then(|v| v.as_str())
            .ok_or_else(|| WorldModelError::WorkerFault {
                detail: "worker output entry missing `blake3`".to_owned(),
            })?;
        if !is_lower_hex64(b3) {
            return Err(WorldModelError::WorkerFault {
                detail: "worker output entry has invalid `blake3` digest".to_owned(),
            });
        }
        let sz = entry
            .get("bytes")
            .and_then(|v| v.as_int53().ok())
            .and_then(|n| u64::try_from(n).ok())
            .ok_or_else(|| WorldModelError::WorkerFault {
                detail: "worker output entry has invalid `bytes`".to_owned(),
            })?;
        if sz > MAX_WORKER_TAP_NPY_BYTES as u64 {
            return Err(WorldModelError::WorkerFault {
                detail: format!(
                    "worker output `{name}` size {sz} exceeds per-array cap {MAX_WORKER_TAP_NPY_BYTES}"
                ),
            });
        }
        sum_bytes = sum_bytes
            .checked_add(sz)
            .ok_or_else(|| WorldModelError::WorkerFault {
                detail: "worker output byte sum overflow".to_owned(),
            })?;
        if sum_bytes > output_quota_bytes {
            return Err(WorldModelError::WorkerFault {
                detail: format!(
                    "worker output sum {sum_bytes} exceeds job quota {output_quota_bytes}"
                ),
            });
        }
        declared.insert(name.to_owned(), (sz, b3.to_owned()));
    }

    // Refuse any unlisted, deleted, or overwritten file inside the scratch directory (`UWM-01` §3).
    let verified_after = if let Some(before) = baseline {
        let after = snapshot_scratch_dir(scratch_dir)?;
        for (fname, prev_stat) in before {
            match after.get(fname) {
                Some(cur_stat) if cur_stat == prev_stat => {}
                Some(_) => {
                    return Err(WorldModelError::WorkerFault {
                        detail: format!("worker modified pre-existing scratch file `{fname}`"),
                    });
                }
                None => {
                    return Err(WorldModelError::WorkerFault {
                        detail: format!("worker removed pre-existing scratch file `{fname}`"),
                    });
                }
            }
        }
        for fname in after.keys() {
            if before.contains_key(fname) || declared.contains_key(fname) {
                continue;
            }
            return Err(WorldModelError::WorkerFault {
                detail: format!("unlisted worker output file `{fname}` in scratch directory"),
            });
        }
        Some(after)
    } else {
        let read_dir = fs::read_dir(scratch_dir).map_err(|e| WorldModelError::Io {
            context: "scan worker scratch directory".to_owned(),
            detail: e.to_string(),
        })?;
        for dir_entry in read_dir {
            let dir_entry = dir_entry.map_err(|e| WorldModelError::Io {
                context: "read worker scratch entry".to_owned(),
                detail: e.to_string(),
            })?;
            let fname = dir_entry.file_name().to_string_lossy().into_owned();
            if allowed_inputs.iter().any(|&a| a == fname) || declared.contains_key(&fname) {
                continue;
            }
            return Err(WorldModelError::WorkerFault {
                detail: format!("unlisted worker output file `{fname}` in scratch directory"),
            });
        }
        None
    };

    let read_verified_file = |fname: &str,
                              decl_sz: u64,
                              decl_b3: &str|
     -> Result<Vec<u8>, WorldModelError> {
        let path = scratch_dir.join(fname);
        let meta = fs::symlink_metadata(&path).map_err(|_| WorldModelError::WorkerFault {
            detail: format!("worker output file `{fname}` missing on disk"),
        })?;
        if meta.file_type().is_symlink() || !meta.file_type().is_file() {
            return Err(WorldModelError::WorkerFault {
                detail: format!("worker output `{fname}` must be a regular file"),
            });
        }
        if meta.len() != decl_sz {
            return Err(WorldModelError::WorkerFault {
                detail: format!(
                    "worker output `{fname}` size {} disagrees with declared {decl_sz}",
                    meta.len()
                ),
            });
        }
        let file = fs::File::open(&path).map_err(|e| WorldModelError::WorkerFault {
            detail: format!("failed opening worker output `{fname}`: {e}"),
        })?;
        let mut bytes = Vec::with_capacity(decl_sz as usize);
        file.take(MAX_WORKER_TAP_NPY_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| WorldModelError::WorkerFault {
                detail: format!("failed reading worker output `{fname}`: {e}"),
            })?;
        if bytes.len() as u64 != decl_sz {
            return Err(WorldModelError::WorkerFault {
                detail: format!(
                    "worker output `{fname}` read length {} disagrees with declared {decl_sz}",
                    bytes.len()
                ),
            });
        }
        let actual_b3 = plain_blake3_hex(&bytes);
        if actual_b3 != decl_b3 {
            return Err(WorldModelError::WorkerFault {
                detail: format!(
                    "worker output `{fname}` BLAKE3 mismatch: declared {decl_b3}, observed {actual_b3}"
                ),
            });
        }
        Ok(bytes)
    };

    let verify_declared_file_streaming = |fname: &str,
                                          decl_sz: u64,
                                          decl_b3: &str|
     -> Result<(), WorldModelError> {
        let path = scratch_dir.join(fname);
        let meta = fs::symlink_metadata(&path).map_err(|_| WorldModelError::WorkerFault {
            detail: format!("worker output file `{fname}` missing on disk"),
        })?;
        if meta.file_type().is_symlink() || !meta.file_type().is_file() {
            return Err(WorldModelError::WorkerFault {
                detail: format!("worker output `{fname}` must be a regular file"),
            });
        }
        if meta.len() != decl_sz {
            return Err(WorldModelError::WorkerFault {
                detail: format!(
                    "worker output `{fname}` size {} disagrees with declared {decl_sz}",
                    meta.len()
                ),
            });
        }
        let file = fs::File::open(&path).map_err(|e| WorldModelError::WorkerFault {
            detail: format!("failed opening worker output `{fname}`: {e}"),
        })?;
        let mut reader = file.take(MAX_WORKER_TAP_NPY_BYTES as u64 + 1);
        let mut hasher = BlobHasher::new();
        let mut buf = [0u8; 8192];
        let mut total_read = 0u64;
        loop {
            let n = reader
                .read(&mut buf)
                .map_err(|e| WorldModelError::WorkerFault {
                    detail: format!("failed reading worker output `{fname}`: {e}"),
                })?;
            if n == 0 {
                break;
            }
            total_read = total_read.saturating_add(n as u64);
            hasher.update(&buf[..n]);
        }
        if total_read != decl_sz {
            return Err(WorldModelError::WorkerFault {
                detail: format!(
                    "worker output `{fname}` read length {total_read} disagrees with declared {decl_sz}"
                ),
            });
        }
        let actual_b3 = hasher.finalize().to_hex();
        if actual_b3 != decl_b3 {
            return Err(WorldModelError::WorkerFault {
                detail: format!(
                    "worker output `{fname}` BLAKE3 mismatch: declared {decl_b3}, observed {actual_b3}"
                ),
            });
        }
        Ok(())
    };

    // Verify EVERY declared output file against its on-disk regular-file status, exact byte size
    // (enforcing `output_quota_bytes` against actual disk bytes), and BLAKE3 digest.
    let expected_tap_names: BTreeSet<String> = tap_layers
        .iter()
        .map(|layer| format!("{job_id}.{}.npy", sanitize_tap_stem(layer)))
        .collect();
    let mut npz_members: BTreeMap<String, NpyArray> = BTreeMap::new();
    let mut npz_members_folded: BTreeSet<String> = BTreeSet::new();
    let default_limits = WmReadLimits::default();
    let npz_total_budget = usize::try_from(output_quota_bytes)
        .unwrap_or(usize::MAX)
        .min(default_limits.max_npz_total_bytes);
    let mut npz_bytes_used: usize = 0;
    let mut npz_members_used: usize = 0;
    let mut verified_tap_bytes: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    for (fname, (decl_sz, decl_b3)) in &declared {
        if fname.ends_with(".npz") {
            let bytes = read_verified_file(fname, *decl_sz, decl_b3)?;
            let limits = WmReadLimits {
                max_npz_total_bytes: npz_total_budget.saturating_sub(npz_bytes_used),
                max_npz_members: default_limits
                    .max_npz_members
                    .saturating_sub(npz_members_used),
                ..default_limits
            };
            let (decoded, archive_bytes) =
                crate::npy::decode_npz_with_limits_and_bytes(&bytes, &limits)?;
            npz_bytes_used = npz_bytes_used.saturating_add(archive_bytes);
            npz_members_used = npz_members_used.saturating_add(decoded.len());
            for (k, v) in decoded {
                if !npz_members_folded.insert(k.to_ascii_lowercase()) {
                    return Err(WorldModelError::WorkerFault {
                        detail: format!(
                            "duplicate (or case-colliding) .npz member `{k}` across worker outputs"
                        ),
                    });
                }
                npz_members.insert(k, v);
            }
        } else if expected_tap_names.contains(fname.as_str()) {
            let bytes = read_verified_file(fname, *decl_sz, decl_b3)?;
            verified_tap_bytes.insert(fname.clone(), bytes);
        } else {
            verify_declared_file_streaming(fname, *decl_sz, decl_b3)?;
        }
    }

    let mut layers = BTreeMap::new();
    for layer in tap_layers {
        let safe_stem = sanitize_tap_stem(layer);
        let expected_name = format!("{job_id}.{safe_stem}.npy");
        let leaf_name = format!("{safe_stem}.npy");
        if let Some(bytes) = verified_tap_bytes.get(&expected_name) {
            let arr = NpyArray::decode_npy(bytes).map_err(|e| WorldModelError::WorkerFault {
                detail: format!("malformed worker .npy output `{expected_name}`: {e}"),
            })?;
            validate_worker_tap_array(&arr)?;
            layers.insert(layer.clone(), arr);
        } else if let Some(arr) = npz_members
            .get(&expected_name)
            .or_else(|| npz_members.get(&leaf_name))
            .or_else(|| npz_members.get(layer))
            .cloned()
        {
            validate_worker_tap_array(&arr)?;
            layers.insert(layer.clone(), arr);
        } else {
            return Err(WorldModelError::WorkerFault {
                detail: format!(
                    "worker response omitted declared output `{expected_name}` for tap `{layer}`"
                ),
            });
        }
    }
    Ok((layers, verified_after))
}

/// Parse rich multi-head outputs (speed, risk, optional `pose_xy`, optional 6-mode `trajectory_xy`).
pub fn parse_ipc_rich_outputs(
    json_bytes: &[u8],
    dt_s: f64,
) -> Result<ParsedIpcOutputs, WorldModelError> {
    let admitted =
        admit(json_bytes, &Limits::default()).map_err(|e| WorldModelError::WorkerFault {
            detail: format!("malformed frob.wm.ipc/1 JSON response: {e}"),
        })?;
    let root = admitted.value();
    let synthetic_label = check_ipc_response_header(root)?;
    let speed_mps = root
        .get("speed_mps")
        .ok_or_else(|| WorldModelError::WorkerFault {
            detail: "frob.wm.ipc/1 response missing `speed_mps`".to_owned(),
        })?
        .as_f64_lexeme()
        .map_err(|e| WorldModelError::WorkerFault {
            detail: format!("invalid `speed_mps` in frob.wm.ipc/1 response: {e}"),
        })?
        .1;
    let collision_risk = root
        .get("collision_risk")
        .ok_or_else(|| WorldModelError::WorkerFault {
            detail: "frob.wm.ipc/1 response missing `collision_risk`".to_owned(),
        })?
        .as_f64_lexeme()
        .map_err(|e| WorldModelError::WorkerFault {
            detail: format!("invalid `collision_risk` in frob.wm.ipc/1 response: {e}"),
        })?
        .1;
    if !speed_mps.is_finite() || !collision_risk.is_finite() {
        return Err(WorldModelError::WorkerFault {
            detail: "frob.wm.ipc/1 response contained non-finite speed_mps or collision_risk"
                .to_owned(),
        });
    }
    if !(0.0..=1.0).contains(&collision_risk) {
        return Err(WorldModelError::WorkerFault {
            detail: "Track-A collision risk must lie in [0, 1]".to_owned(),
        });
    }

    let mut heads = BTreeMap::new();
    heads.insert(
        "speed_mps".to_owned(),
        HeadOutput {
            name: "speed_mps".to_owned(),
            kind: HeadKind::Speed,
            shape: vec![1],
            values: vec![speed_mps],
        },
    );
    heads.insert(
        "risk_prob".to_owned(),
        HeadOutput {
            name: "risk_prob".to_owned(),
            kind: HeadKind::CollisionRisk,
            shape: vec![1],
            values: vec![collision_risk],
        },
    );

    let mut ego_path_xy = Vec::new();
    if let Some(pose_val) = root.get("pose_xy").filter(|v| !v.is_null()) {
        let pose_arr = pose_val
            .as_array()
            .ok_or_else(|| WorldModelError::WorkerFault {
                detail: "pose_xy must be an array of [x, y]".to_owned(),
            })?;
        let mut flat_pose = Vec::with_capacity(pose_arr.len() * 2);
        for pt in pose_arr {
            let coords = pt.as_array().ok_or_else(|| WorldModelError::WorkerFault {
                detail: "pose_xy entry must be a 2-element array".to_owned(),
            })?;
            if coords.len() != 2 {
                return Err(WorldModelError::WorkerFault {
                    detail: "pose_xy entry must have length 2".to_owned(),
                });
            }
            let x = coords[0]
                .as_f64_lexeme()
                .map_err(|e| WorldModelError::WorkerFault {
                    detail: format!("invalid pose_xy x: {e}"),
                })?
                .1;
            let y = coords[1]
                .as_f64_lexeme()
                .map_err(|e| WorldModelError::WorkerFault {
                    detail: format!("invalid pose_xy y: {e}"),
                })?
                .1;
            if !x.is_finite() || !y.is_finite() {
                return Err(WorldModelError::WorkerFault {
                    detail: "non-finite pose_xy coordinate".to_owned(),
                });
            }
            ego_path_xy.push([x, y]);
            flat_pose.push(x);
            flat_pose.push(y);
        }
        heads.insert(
            "pose_xy".to_owned(),
            HeadOutput {
                name: "pose_xy".to_owned(),
                kind: HeadKind::EgoPath,
                shape: vec![ego_path_xy.len(), 2],
                values: flat_pose,
            },
        );
    }

    let trajectory_dt_s = match root.get("trajectory_dt_s") {
        None => None,
        Some(v) => {
            let val = v
                .as_f64_lexeme()
                .map_err(|e| WorldModelError::WorkerFault {
                    detail: format!("invalid `trajectory_dt_s` in frob.wm.ipc/1 response: {e}"),
                })?
                .1;
            if !val.is_finite() || val <= 0.0 {
                return Err(WorldModelError::WorkerFault {
                    detail: "frob.wm.ipc/1 `trajectory_dt_s` must be finite and > 0".to_owned(),
                });
            }
            Some(val)
        }
    };
    let effective_dt_s = trajectory_dt_s.unwrap_or(dt_s);

    let mut candidate_trajectories = Vec::new();
    if let Some(traj_val) = root.get("trajectory_xy").filter(|v| !v.is_null()) {
        let traj_modes = traj_val
            .as_array()
            .ok_or_else(|| WorldModelError::WorkerFault {
                detail: "trajectory_xy must be an array of modes".to_owned(),
            })?;
        let probs: Vec<f64> = match root.get("trajectory_mode_probs").filter(|v| !v.is_null()) {
            None => Vec::new(),
            Some(v) => {
                let arr = v.as_array().ok_or_else(|| WorldModelError::WorkerFault {
                    detail: "trajectory_mode_probs must be an array of numbers".to_owned(),
                })?;
                if arr.len() != traj_modes.len() {
                    return Err(WorldModelError::WorkerFault {
                        detail: format!(
                            "trajectory_mode_probs length {} does not match trajectory_xy mode count {}",
                            arr.len(),
                            traj_modes.len()
                        ),
                    });
                }
                let mut parsed_probs = Vec::with_capacity(arr.len());
                for p in arr {
                    let val = p
                        .as_f64_lexeme()
                        .map_err(|e| WorldModelError::WorkerFault {
                            detail: format!("invalid trajectory_mode_probs entry: {e}"),
                        })?
                        .1;
                    if !val.is_finite() {
                        return Err(WorldModelError::WorkerFault {
                            detail: "non-finite trajectory_mode_probs entry".to_owned(),
                        });
                    }
                    parsed_probs.push(val);
                }
                parsed_probs
            }
        };
        let mut flat_traj = Vec::new();
        let mut expected_steps: Option<usize> = None;
        for (m_idx, mode_node) in traj_modes.iter().enumerate() {
            let pts = mode_node
                .as_array()
                .ok_or_else(|| WorldModelError::WorkerFault {
                    detail: "trajectory_xy mode must be an array of [x, y]".to_owned(),
                })?;
            if let Some(prev) = expected_steps {
                if pts.len() != prev {
                    return Err(WorldModelError::WorkerFault {
                        detail: "ragged step counts across trajectory_xy modes".to_owned(),
                    });
                }
            } else {
                expected_steps = Some(pts.len());
            }
            let mut waypoints = Vec::with_capacity(pts.len());
            for (k, pt) in pts.iter().enumerate() {
                let coords = pt.as_array().ok_or_else(|| WorldModelError::WorkerFault {
                    detail: "trajectory_xy point must be [x, y]".to_owned(),
                })?;
                if coords.len() != 2 {
                    return Err(WorldModelError::WorkerFault {
                        detail: "trajectory_xy point must have length 2".to_owned(),
                    });
                }
                let x = coords[0]
                    .as_f64_lexeme()
                    .map_err(|e| WorldModelError::WorkerFault {
                        detail: format!("invalid trajectory_xy x: {e}"),
                    })?
                    .1;
                let y = coords[1]
                    .as_f64_lexeme()
                    .map_err(|e| WorldModelError::WorkerFault {
                        detail: format!("invalid trajectory_xy y: {e}"),
                    })?
                    .1;
                if !x.is_finite() || !y.is_finite() {
                    return Err(WorldModelError::WorkerFault {
                        detail: "non-finite trajectory_xy coordinate".to_owned(),
                    });
                }
                waypoints.push([x, y, (k as f64) * effective_dt_s]);
                flat_traj.push(x);
                flat_traj.push(y);
            }
            let prob = probs
                .get(m_idx)
                .copied()
                .unwrap_or(1.0 / (traj_modes.len().max(1) as f64));
            candidate_trajectories.push(CandidateTrajectory {
                mode_index: m_idx,
                probability: prob,
                waypoints,
            });
        }
        heads.insert(
            "trajectory_xy".to_owned(),
            HeadOutput {
                name: "trajectory_xy".to_owned(),
                kind: HeadKind::Trajectories,
                shape: vec![candidate_trajectories.len(), expected_steps.unwrap_or(0), 2],
                values: flat_traj,
            },
        );
    }

    let speed_source = match root.get("speed_source") {
        None => None,
        Some(v) => {
            let s = v.as_str().ok_or_else(|| WorldModelError::WorkerFault {
                detail: "frob.wm.ipc/1 `speed_source` must be a string".to_owned(),
            })?;
            Some(SpeedSource::parse(s)?)
        }
    };
    if speed_source == Some(SpeedSource::Sensor) && speed_mps < 0.0 {
        return Err(WorldModelError::WorkerFault {
            detail: "frob.wm.ipc/1 `speed_mps` must be nonnegative when speed_source is `sensor`"
                .to_owned(),
        });
    }
    let speed_head_mps = match root.get("speed_head_mps") {
        None => None,
        Some(v) => {
            let val = v
                .as_f64_lexeme()
                .map_err(|e| WorldModelError::WorkerFault {
                    detail: format!("invalid `speed_head_mps` in frob.wm.ipc/1 response: {e}"),
                })?
                .1;
            if !val.is_finite() {
                return Err(WorldModelError::WorkerFault {
                    detail: "non-finite `speed_head_mps` in frob.wm.ipc/1 response".to_owned(),
                });
            }
            Some(val)
        }
    };
    let risk_logit = match root.get("risk_logit") {
        None => None,
        Some(v) => {
            let val = v
                .as_f64_lexeme()
                .map_err(|e| WorldModelError::WorkerFault {
                    detail: format!("invalid `risk_logit` in frob.wm.ipc/1 response: {e}"),
                })?
                .1;
            if !val.is_finite() {
                return Err(WorldModelError::WorkerFault {
                    detail: "non-finite `risk_logit` in frob.wm.ipc/1 response".to_owned(),
                });
            }
            Some(val)
        }
    };

    let trajectory_best_mode = match root.get("trajectory_best_mode") {
        None => None,
        Some(v) => {
            let idx = v.as_int53().map_err(|e| WorldModelError::WorkerFault {
                detail: format!("invalid `trajectory_best_mode` in frob.wm.ipc/1 response: {e}"),
            })?;
            if idx < 0 {
                return Err(WorldModelError::WorkerFault {
                    detail: "negative `trajectory_best_mode` in frob.wm.ipc/1 response".to_owned(),
                });
            }
            Some(idx as usize)
        }
    };

    let mut trajectory_controls: Vec<Vec<[f64; 2]>> = Vec::new();
    if let Some(ctrl_val) = root.get("trajectory_controls").filter(|v| !v.is_null()) {
        let ctrl_modes = ctrl_val
            .as_array()
            .ok_or_else(|| WorldModelError::WorkerFault {
                detail: "trajectory_controls must be an array of modes".to_owned(),
            })?;
        let mut expected_steps: Option<usize> = None;
        for mode_node in ctrl_modes {
            let steps = mode_node
                .as_array()
                .ok_or_else(|| WorldModelError::WorkerFault {
                    detail: "trajectory_controls mode must be an array of [accel, curvature]"
                        .to_owned(),
                })?;
            if let Some(prev) = expected_steps {
                if steps.len() != prev {
                    return Err(WorldModelError::WorkerFault {
                        detail: "ragged step counts across trajectory_controls modes".to_owned(),
                    });
                }
            } else {
                expected_steps = Some(steps.len());
            }
            let mut mode_controls = Vec::with_capacity(steps.len());
            for step in steps {
                let pair = step
                    .as_array()
                    .ok_or_else(|| WorldModelError::WorkerFault {
                        detail: "trajectory_controls entry must be [accel, curvature]".to_owned(),
                    })?;
                if pair.len() != 2 {
                    return Err(WorldModelError::WorkerFault {
                        detail: "trajectory_controls entry must have length 2".to_owned(),
                    });
                }
                let accel = pair[0]
                    .as_f64_lexeme()
                    .map_err(|e| WorldModelError::WorkerFault {
                        detail: format!("invalid trajectory_controls accel: {e}"),
                    })?
                    .1;
                let kappa = pair[1]
                    .as_f64_lexeme()
                    .map_err(|e| WorldModelError::WorkerFault {
                        detail: format!("invalid trajectory_controls curvature: {e}"),
                    })?
                    .1;
                if !accel.is_finite() || !kappa.is_finite() {
                    return Err(WorldModelError::WorkerFault {
                        detail: "non-finite trajectory_controls entry".to_owned(),
                    });
                }
                mode_controls.push([accel, kappa]);
            }
            trajectory_controls.push(mode_controls);
        }
        if !candidate_trajectories.is_empty()
            && (trajectory_controls.len() != candidate_trajectories.len()
                || trajectory_controls
                    .iter()
                    .zip(&candidate_trajectories)
                    .any(|(c, t)| c.len() != t.waypoints.len()))
        {
            return Err(WorldModelError::WorkerFault {
                detail: "trajectory_controls shape does not match trajectory_xy".to_owned(),
            });
        }
    }

    let resolved_best_mode = match trajectory_best_mode {
        Some(idx) => {
            if !candidate_trajectories.is_empty() && idx >= candidate_trajectories.len() {
                return Err(WorldModelError::WorkerFault {
                    detail: format!(
                        "trajectory_best_mode {idx} out of range for {} modes",
                        candidate_trajectories.len()
                    ),
                });
            }
            if !trajectory_controls.is_empty() && idx >= trajectory_controls.len() {
                return Err(WorldModelError::WorkerFault {
                    detail: format!(
                        "trajectory_best_mode {idx} out of range for {} control modes",
                        trajectory_controls.len()
                    ),
                });
            }
            Some(idx)
        }
        None if !candidate_trajectories.is_empty() => candidate_trajectories
            .iter()
            .enumerate()
            .max_by(|(_, a), (_, b)| a.probability.total_cmp(&b.probability))
            .map(|(i, _)| i),
        None if !trajectory_controls.is_empty() => Some(0),
        None => None,
    };

    let selected_control_plan = match (resolved_best_mode, trajectory_controls.is_empty()) {
        (Some(best_idx), false) if speed_mps >= 0.0 => integrate_selected_control_plan(
            &trajectory_controls[best_idx],
            speed_mps,
            effective_dt_s,
        )?,
        _ => Vec::new(),
    };

    let raw_json = std::str::from_utf8(json_bytes).unwrap_or("{}").to_owned();
    Ok(ParsedIpcOutputs {
        speed_mps,
        speed_head_mps,
        speed_source,
        collision_risk,
        risk_logit,
        ego_path_xy,
        candidate_trajectories,
        trajectory_dt_s,
        trajectory_best_mode: resolved_best_mode,
        trajectory_controls,
        selected_control_plan,
        heads,
        synthetic_label,
        raw_json,
    })
}

/// Check a worker response's schema, status, evidence label and authorization flags.
///
/// Returns the synthetic label: a response is learned-model evidence only when the
/// worker declares `nexar-hf` or `badas3`. A refusal never becomes a prediction, and
/// a response that declares a mode must carry constant-false authorization flags.
fn check_ipc_response_header(root: &Json<'_>) -> Result<bool, WorldModelError> {
    if root.get("schema").and_then(|value| value.as_str()) != Some("frob.wm.ipc/1") {
        return Err(WorldModelError::WorkerFault {
            detail: "Track-A worker response has an unsupported schema".to_owned(),
        });
    }
    if root
        .get("status")
        .is_some_and(|value| value.as_str() != Some("ok"))
    {
        return Err(WorldModelError::WorkerFault {
            detail: "Track-A worker refused the inference request".to_owned(),
        });
    }
    let mode = root.get("model_mode");
    let synthetic_label = match mode {
        Some(value) => match value.as_str() {
            Some("synthetic") => true,
            Some("nexar-hf" | "badas3") => false,
            _ => {
                return Err(WorldModelError::WorkerFault {
                    detail: "Track-A worker returned an unknown model mode".to_owned(),
                });
            }
        },
        // Legacy test workers did not declare a mode. Their predictions can
        // still be read, but they cannot be presented as learned-model evidence.
        None => true,
    };
    let authorization = root.get("authorization");
    if mode.is_some() || authorization.is_some() {
        for flag in [
            "execution_authorized",
            "hardware_safety_signoff",
            "sim_to_real_certified",
        ] {
            if authorization
                .and_then(|value| value.get(flag))
                .and_then(|value| value.as_bool())
                != Some(false)
            {
                return Err(WorldModelError::WorkerFault {
                    detail: "Track-A worker response must carry constant-false authorization flags"
                        .to_owned(),
                });
            }
        }
    }
    Ok(synthetic_label)
}

fn read_worker_file(path: &Path, max_bytes: usize) -> Result<Vec<u8>, WorldModelError> {
    let fault = || WorldModelError::WorkerFault {
        detail: "worker file is absent, non-regular, or exceeds its byte limit".to_owned(),
    };
    let metadata = fs::symlink_metadata(path).map_err(|_| fault())?;
    if !metadata.file_type().is_file() || metadata.len() > max_bytes as u64 {
        return Err(fault());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .map_err(|_| fault())?
        .take(max_bytes as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| fault())?;
    if bytes.len() > max_bytes || bytes.len() as u64 != metadata.len() {
        return Err(fault());
    }
    Ok(bytes)
}

fn validate_tap_layers(tap_layers: &[String]) -> Result<(), WorldModelError> {
    let mut filenames = BTreeSet::new();
    if tap_layers.len() > 256 {
        return Err(WorldModelError::WorkerFault {
            detail: "too many requested tap layers".to_owned(),
        });
    }
    for layer in tap_layers {
        if layer.is_empty()
            || layer.len() > 124
            || layer.contains("..")
            || !layer
                .bytes()
                .all(|ch| ch.is_ascii_alphanumeric() || b"_-/.".contains(&ch))
            || !filenames.insert(layer.replace('/', "_").to_ascii_lowercase())
        {
            return Err(WorldModelError::WorkerFault {
                detail: "invalid or colliding tap layer names".to_owned(),
            });
        }
    }
    Ok(())
}

/// The supported Track-A platforms are Unix. Socket stdio provides safe, interruptible
/// reads and writes; anonymous pipes do not expose deadlines through the standard library.
#[cfg(unix)]
fn run_supervised_worker(
    command: &mut Command,
    request: &[u8],
    timeout_ms: u64,
) -> Result<(ExitStatus, Vec<u8>, Vec<u8>), WorldModelError> {
    let deadline = Instant::now()
        .checked_add(Duration::from_millis(timeout_ms.max(50)))
        .ok_or_else(|| WorldModelError::WorkerFault {
            detail: "Track-A watchdog duration is out of range".to_owned(),
        })?;
    if !Path::new("/bin/kill").is_file() {
        return Err(WorldModelError::WorkerFault {
            detail: "Track-A process-group supervision requires /bin/kill".to_owned(),
        });
    }
    let fault = |operation, error| worker_io_fault(operation, error, timeout_ms);
    let (mut stdin, child_stdin) = UnixStream::pair().map_err(|e| fault("stdin setup", e))?;
    let (stdout, child_stdout) = UnixStream::pair().map_err(|e| fault("stdout setup", e))?;
    let (stderr, child_stderr) = UnixStream::pair().map_err(|e| fault("stderr setup", e))?;
    command
        .process_group(0)
        .stdin(Stdio::from(OwnedFd::from(child_stdin)))
        .stdout(Stdio::from(OwnedFd::from(child_stdout)))
        .stderr(Stdio::from(OwnedFd::from(child_stderr)));
    let spawned = command.spawn();
    // Command retains its configured descriptors for reuse. Drop those parent-side
    // copies so EOF depends only on the worker and its descendants.
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut worker = SupervisedChild {
        child: spawned.map_err(|e| fault("spawn", e))?,
        group_stopped: false,
    };
    let mut stdout_reader = DeadlineReader::spawn(stdout, MAX_IPC_FRAME_BYTES + 4, deadline)
        .map_err(|e| fault("stdout reader setup", e))?;
    let mut stderr_reader = DeadlineReader::spawn(stderr, MAX_WORKER_STDERR_BYTES, deadline)
        .map_err(|e| fault("stderr reader setup", e))?;

    let outcome = (|| {
        write_before_deadline(&mut stdin, &(request.len() as u32).to_le_bytes(), deadline)
            .and_then(|()| write_before_deadline(&mut stdin, request, deadline))
            .map_err(|e| fault("request write", e))?;
        let _ = stdin.shutdown(Shutdown::Write);
        let mut status = None;
        let mut stdout_bytes = None;
        let mut stderr_bytes = None;
        loop {
            let remaining = deadline_remaining(deadline).map_err(|e| fault("watchdog", e))?;
            if stdout_bytes.is_none()
                && let Some(result) = stdout_reader.try_join()
            {
                stdout_bytes = Some(result.map_err(|e| fault("stdout read", e))?);
            }
            if stderr_bytes.is_none()
                && let Some(result) = stderr_reader.try_join()
            {
                stderr_bytes = Some(result.map_err(|e| fault("stderr read", e))?);
            }
            if status.is_none()
                && let Some(exited) = worker.child.try_wait().map_err(|e| fault("wait", e))?
            {
                status = Some(exited);
                // Descendants have no independent job lifetime. Terminating the
                // worker's own group also closes their inherited output handles.
                worker
                    .stop_group()
                    .map_err(|e| fault("process-group cleanup", e))?;
            }
            if let Some(exited) = status
                && stdout_bytes.is_some()
                && stderr_bytes.is_some()
            {
                return Ok((
                    exited,
                    stdout_bytes.take().expect("checked stdout completion"),
                    stderr_bytes.take().expect("checked stderr completion"),
                ));
            }
            std::thread::sleep(remaining.min(Duration::from_millis(5)));
        }
    })();

    // This path runs for successful exits, write failures, quotas and timeouts alike.
    // Shutdown interrupts a reader even if an inherited descriptor remains open.
    let cleanup = worker.stop();
    let _ = stdin.shutdown(Shutdown::Both);
    stdout_reader.cancel_and_join();
    stderr_reader.cancel_and_join();
    match outcome {
        Ok(captured) => {
            cleanup.map_err(|e| fault("process-group cleanup", e))?;
            Ok(captured)
        }
        Err(error) => Err(error),
    }
}

#[cfg(not(unix))]
fn run_supervised_worker(
    _command: &mut Command,
    _request: &[u8],
    _timeout_ms: u64,
) -> Result<(ExitStatus, Vec<u8>, Vec<u8>), WorldModelError> {
    Err(WorldModelError::WorkerFault {
        detail: "Track-A subprocess inference requires Unix deadline-aware process supervision"
            .to_owned(),
    })
}

#[cfg(unix)]
fn worker_io_fault(operation: &str, error: io::Error, timeout_ms: u64) -> WorldModelError {
    WorldModelError::WorkerFault {
        detail: if error.kind() == io::ErrorKind::TimedOut {
            format!("Track-A worker exceeded watchdog timeout ({timeout_ms} ms) during {operation}")
        } else {
            format!("Track-A worker {operation} failed: {error}")
        },
    }
}

#[cfg(unix)]
fn deadline_remaining(deadline: Instant) -> io::Result<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|duration| !duration.is_zero())
        .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "worker deadline elapsed"))
}

/// macOS refuses to set a socket timeout (`EINVAL`) once the other end has
/// closed, even while its last output is still unread. The next call cannot
/// block then: a read returns the rest and EOF, a write fails with `EPIPE`.
/// So a worker that answers and exits at once must not lose its reply here.
#[cfg(unix)]
fn unless_peer_closed(set_timeout: io::Result<()>) -> io::Result<()> {
    match set_timeout {
        Err(error) if error.kind() == io::ErrorKind::InvalidInput => Ok(()),
        other => other,
    }
}

#[cfg(unix)]
fn write_before_deadline(
    stream: &mut UnixStream,
    mut bytes: &[u8],
    deadline: Instant,
) -> io::Result<()> {
    while !bytes.is_empty() {
        let remaining = deadline_remaining(deadline)?;
        unless_peer_closed(stream.set_write_timeout(Some(remaining)))?;
        match stream.write(bytes) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(written) => bytes = &bytes[written..],
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::Interrupted
                        | io::ErrorKind::WouldBlock
                        | io::ErrorKind::TimedOut
                ) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

#[cfg(unix)]
struct SupervisedChild {
    child: Child,
    group_stopped: bool,
}

#[cfg(unix)]
impl SupervisedChild {
    fn stop_group(&mut self) -> io::Result<()> {
        if self.group_stopped {
            return Ok(());
        }
        self.group_stopped = true;
        // process_group(0) assigned this freshly spawned child's PID as its PGID.
        // Arguments are generated here; no shell or caller-supplied signal/PID is used.
        if self.child.id() <= 1 {
            return Err(io::Error::other("invalid worker process-group identity"));
        }
        let _ = Command::new("/bin/kill")
            .arg("-KILL")
            .arg("--")
            .arg(format!("-{}", self.child.id()))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()?;
        // A nonzero exit is also normal when the entire group has already exited.
        Ok(())
    }

    fn stop(&mut self) -> io::Result<()> {
        let group_result = self.stop_group();
        let _ = self.child.kill();
        let _ = self.child.wait();
        group_result
    }
}

#[cfg(unix)]
impl Drop for SupervisedChild {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

#[cfg(unix)]
struct DeadlineReader {
    cancellation: UnixStream,
    thread: Option<std::thread::JoinHandle<io::Result<Vec<u8>>>>,
}

#[cfg(unix)]
impl DeadlineReader {
    fn spawn(mut stream: UnixStream, cap: usize, deadline: Instant) -> io::Result<Self> {
        let cancellation = stream.try_clone()?;
        let thread = std::thread::Builder::new()
            .name("frob-wm-output".to_owned())
            .spawn(move || {
                let mut bytes = Vec::new();
                let mut chunk = [0u8; 8192];
                loop {
                    let remaining = deadline_remaining(deadline)?;
                    unless_peer_closed(stream.set_read_timeout(Some(remaining)))?;
                    let limit = chunk.len().min(cap + 1 - bytes.len());
                    match stream.read(&mut chunk[..limit]) {
                        Ok(0) => return Ok(bytes),
                        Ok(count) => {
                            bytes.extend_from_slice(&chunk[..count]);
                            if bytes.len() > cap {
                                return Err(io::Error::new(
                                    io::ErrorKind::InvalidData,
                                    "worker stream exceeded output quota",
                                ));
                            }
                        }
                        Err(error)
                            if matches!(
                                error.kind(),
                                io::ErrorKind::Interrupted
                                    | io::ErrorKind::WouldBlock
                                    | io::ErrorKind::TimedOut
                            ) => {}
                        Err(error) => return Err(error),
                    }
                }
            })?;
        Ok(Self {
            cancellation,
            thread: Some(thread),
        })
    }

    fn try_join(&mut self) -> Option<io::Result<Vec<u8>>> {
        if !self
            .thread
            .as_ref()
            .is_some_and(|thread| thread.is_finished())
        {
            return None;
        }
        Some(
            self.thread
                .take()
                .expect("checked reader completion")
                .join()
                .unwrap_or_else(|_| Err(io::Error::other("worker reader thread panicked"))),
        )
    }

    fn cancel_and_join(&mut self) {
        let _ = self.cancellation.shutdown(Shutdown::Both);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(unix)]
impl Drop for DeadlineReader {
    fn drop(&mut self) {
        self.cancel_and_join();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthetic_mock_rejects_non_finite_frames_and_handles_large_finite_frames() {
        let spec = FrameWindowSpec {
            num_frames: 2,
            fps_num: 5,
            fps_den: 1,
            width: 4,
            height: 4,
            pad_policy: PadPolicy::RefuseShort,
        };
        let mock = SyntheticMockWorldModel::new(spec, 8);
        let nan_clip = FrameWindowInput {
            clip_id: "nan-clip".to_owned(),
            scope: DatasetScope::Synthetic,
            frames: vec![vec![0.0, f64::NAN], vec![1.0, 2.0]],
            fps_num: 5,
            fps_den: 1,
        };
        let err = mock.infer_window(&nan_clip, &[], 0).unwrap_err();
        assert_eq!(err.refusal_code(), "FROB-REF-512");

        // Extreme finite values (1e200) must not overflow v*v to Inf/NaN.
        let big_clip = FrameWindowInput {
            clip_id: "big-clip".to_owned(),
            scope: DatasetScope::Synthetic,
            frames: vec![vec![1e200, -1e200], vec![1e200, -1e200]],
            fps_num: 5,
            fps_den: 1,
        };
        let (out, _) = mock.infer_window(&big_clip, &[], 0).unwrap();
        assert!(out.speed_mps.unwrap().is_finite());
        assert!(out.collision_risk.unwrap().is_finite());
    }

    #[test]
    fn worker_tap_reader_maps_corrupt_npy_and_collisions_to_worker_fault_513() {
        static TEST_TAP_DIR_SEQ: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "frob-wm-tap-reader-{}-{}",
            std::process::id(),
            TEST_TAP_DIR_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).expect("create tap test dir");

        // 1. Corrupt / object-dtype `.npy` from worker must surface as FROB-REF-513 (WorkerFault).
        let bad_hdr = b"{'descr': '|O', 'fortran_order': False, 'shape': (1,), }\n";
        let mut bad_npy = Vec::new();
        bad_npy.extend_from_slice(b"\x93NUMPY\x01\x00");
        bad_npy.extend_from_slice(&(bad_hdr.len() as u16).to_le_bytes());
        bad_npy.extend_from_slice(bad_hdr);
        fs::write(dir.join("enc_0.npy"), &bad_npy).expect("write bad npy");
        let err = read_worker_tap_layers(&dir, &["enc/0".to_owned()]).unwrap_err();
        assert_eq!(err.refusal_code(), "FROB-REF-513");

        // 2. Colliding sanitized tap names (`a/b` vs `a_b`) must be refused as FROB-REF-513.
        let valid = NpyArray::new(vec![2], NpyDtype::F32, vec![1.0, 2.0])
            .unwrap()
            .encode_npy()
            .unwrap();
        fs::write(dir.join("a_b.npy"), &valid).expect("write valid npy");
        let col_err =
            read_worker_tap_layers(&dir, &["a/b".to_owned(), "a_b".to_owned()]).unwrap_err();
        assert_eq!(col_err.refusal_code(), "FROB-REF-513");

        // 3. Path traversal in layer name must be refused as FROB-REF-513.
        let trav_err = read_worker_tap_layers(&dir, &["../escape".to_owned()]).unwrap_err();
        assert_eq!(trav_err.refusal_code(), "FROB-REF-513");

        // 4. Symlinked tap file must be refused as FROB-REF-513.
        #[cfg(unix)]
        {
            let link_path = dir.join("sym_tap.npy");
            let _ = std::os::unix::fs::symlink(dir.join("a_b.npy"), &link_path);
            let sym_err = read_worker_tap_layers(&dir, &["sym/tap".to_owned()]).unwrap_err();
            assert_eq!(sym_err.refusal_code(), "FROB-REF-513");
        }

        // 5. Valid regular `.npy` tap decodes cleanly.
        let ok = read_worker_tap_layers(&dir, &["a/b".to_owned()]).expect("decode valid tap");
        assert_eq!(ok["a/b"].data, vec![1.0, 2.0]);
    }

    #[test]
    fn describe_handshake_mismatch_refuses_512() {
        let man_toml = concat!(
            "schema = \"frob.worldmodel/1\"\n",
            "model_id = \"badas3-test\"\n",
            "latent_dim = 1408\n",
            "[input]\n",
            "num_frames = 16\n",
            "fps_num = 8\n",
            "fps_den = 1\n",
            "frame_stride = 1\n",
            "width = 256\n",
            "height = 256\n",
            "resize = \"squash_area\"\n",
            "[[head]]\n",
            "name = \"trajectory_xy\"\n",
            "kind = \"trajectories\"\n",
            "output_shape = [6, 64, 2]\n",
            "unit = \"m\"\n",
            "frame = \"forward_left\"\n",
            "horizon_s = \"6.4\"\n",
            "dt_s = \"0.1\"\n",
            "[taps]\n",
            "read = [\"encoder.layer.39\", \"pool\"]\n",
            "write = [\"encoder.layer.39\"]\n",
            "[licence]\n",
            "license_id = \"Apache-2.0\"\n",
            "[authorization]\n",
            "execution_authorized = false\n",
            "hardware_safety_signoff = false\n",
            "sim_to_real_certified = false\n",
            "[source]\n",
            "\"latent_dim\" = \"config.json:/feature_dim\"\n",
            "\"input.num_frames\" = \"config.json:/num_frames\"\n",
            "\"input.fps_num\" = \"config.json:/fps\"\n",
            "\"input.fps_den\" = \"config.json:/fps\"\n",
            "\"input.frame_stride\" = \"config.json:/fps\"\n",
            "\"input.width\" = \"config.json:/image_size\"\n",
            "\"input.height\" = \"config.json:/image_size\"\n",
            "\"input.resize\" = \"config.json:/resize_mode\"\n",
            "\"head.trajectory_xy\" = \"config.json:/trajectory\"\n",
            "\"taps.read\" = \"measured\"\n",
            "\"taps.write\" = \"measured\"\n",
            "\"licence.license_id\" = \"LICENSE\"\n",
        );
        let manifest =
            crate::license::parse_world_model_manifest_toml(man_toml.as_bytes()).unwrap();
        let mut desc = WorkerDescription {
            input_num_frames: Some(16),
            input_width: Some(256),
            input_height: Some(256),
            heads: BTreeMap::from([("trajectory_xy".to_owned(), vec![6, 64, 2])]),
            read_taps: vec!["encoder.layer.39".to_owned(), "pool".to_owned()],
            write_taps: vec!["encoder.layer.39".to_owned()],
            has_video_decoder: Some(false),
            supports_random_init: Some(true),
            latent_dim: Some(1408),
        };
        let ok = verify_describe_handshake(&manifest, &desc).unwrap();
        assert!(ok.iter().any(|s| s.starts_with("measured:describe:")));

        // 1. 8 frames vs 16 in manifest -> 512.
        desc.input_num_frames = Some(8);
        let e1 = verify_describe_handshake(&manifest, &desc).unwrap_err();
        assert_eq!(e1.refusal_code(), "FROB-REF-512");
        assert!(e1.to_string().contains("input.num_frames"));
        desc.input_num_frames = Some(16);

        // 2. [6, 32, 2] head shape vs [6, 64, 2] -> 512.
        desc.heads
            .insert("trajectory_xy".to_owned(), vec![6, 32, 2]);
        let e2 = verify_describe_handshake(&manifest, &desc).unwrap_err();
        assert_eq!(e2.refusal_code(), "FROB-REF-512");
        assert!(e2.to_string().contains("trajectory_xy"));
        desc.heads
            .insert("trajectory_xy".to_owned(), vec![6, 64, 2]);

        // 3. Worker write tap absent from manifest -> 512.
        desc.write_taps.push("undeclared.write.tap".to_owned());
        let e3 = verify_describe_handshake(&manifest, &desc).unwrap_err();
        assert_eq!(e3.refusal_code(), "FROB-REF-512");
        assert!(e3.to_string().contains("taps.write"));
    }

    #[test]
    fn ipc_request_has_no_host_path_command_or_env() {
        let b3 = plain_blake3_hex(b"frames");
        for kind in [
            IpcJobKind::Describe,
            IpcJobKind::Infer,
            IpcJobKind::Shutdown,
        ] {
            let inputs: Vec<(&str, &str)> = if kind == IpcJobKind::Infer {
                vec![("frames.npy", b3.as_str())]
            } else {
                vec![]
            };
            let req = build_ipc_job_request(
                kind,
                "job_1",
                &inputs,
                42,
                &["pool".to_owned()],
                "pretrained",
                0,
                true,
                DEFAULT_OUTPUT_QUOTA_BYTES,
            )
            .unwrap();
            validate_ipc_job_request(&req).unwrap();
            let text = std::str::from_utf8(&req).unwrap();
            assert!(!text.contains("://"));
            assert!(!text.contains("/tmp/"));
            assert!(!text.contains("/Users/"));
        }
        // Host path in inputs OR nested params.tap_layers is refused with FROB-REF-513.
        let bad = br#"{"inputs":[{"blake3":"0000000000000000000000000000000000000000000000000000000000000000","name":"/etc/passwd"}],"job":"infer","job_id":"j1","output_quota_bytes":1024,"params":{},"schema":"frob.wm.ipc/1"}"#;
        let err = validate_ipc_job_request(bad).unwrap_err();
        assert_eq!(err.refusal_code(), "FROB-REF-513");

        let bad_tap = build_ipc_job_request(
            IpcJobKind::Infer,
            "job_hp",
            &[("frames.npy", b3.as_str())],
            42,
            &["/etc/passwd".to_owned()],
            "pretrained",
            0,
            true,
            DEFAULT_OUTPUT_QUOTA_BYTES,
        )
        .unwrap_err();
        assert_eq!(bad_tap.refusal_code(), "FROB-REF-513");
    }

    #[test]
    fn ipc_job_rules_513() {
        let dir = std::env::temp_dir().join(format!(
            "frob-wm-jobrules-{}-{}",
            std::process::id(),
            IPC_JOB_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        let valid_npy = NpyArray::new(vec![1, 2], NpyDtype::F64, vec![1.0, 2.0])
            .unwrap()
            .encode_npy()
            .unwrap();
        let out_name = "j1.pool.npy";
        fs::write(dir.join(out_name), &valid_npy).unwrap();
        let good_b3 = plain_blake3_hex(&valid_npy);
        let sz = valid_npy.len();

        // Unknown job kind rejected.
        assert_eq!(
            IpcJobKind::parse("exec-shell").unwrap_err().refusal_code(),
            "FROB-REF-513"
        );
        // Input digest mismatch error status from worker -> 513.
        let mismatch_resp =
            br#"{"outputs":[],"schema":"frob.wm.ipc/1","status":"input-digest-mismatch"}"#;
        assert_eq!(
            verify_and_read_serve_outputs(
                &dir,
                mismatch_resp,
                &["pool".to_owned()],
                "j1",
                &[],
                1024 * 1024,
            )
            .unwrap_err()
            .refusal_code(),
            "FROB-REF-513"
        );
        // Missing output from response list -> 513.
        let missing_resp = br#"{"outputs":[],"schema":"frob.wm.ipc/1","status":"ok"}"#;
        assert_eq!(
            verify_and_read_serve_outputs(
                &dir,
                missing_resp,
                &["pool".to_owned()],
                "j1",
                &[],
                1024 * 1024,
            )
            .unwrap_err()
            .refusal_code(),
            "FROB-REF-513"
        );
        // Over-quota output -> 513.
        let ok_resp = format!(
            r#"{{"outputs":[{{"blake3":"{good_b3}","bytes":{sz},"name":"{out_name}"}}],"schema":"frob.wm.ipc/1","status":"ok"}}"#
        );
        assert_eq!(
            verify_and_read_serve_outputs(
                &dir,
                ok_resp.as_bytes(),
                &["pool".to_owned()],
                "j1",
                &[],
                8,
            )
            .unwrap_err()
            .refusal_code(),
            "FROB-REF-513"
        );
        // Wrong output digest -> 513.
        let wrong_b3 = "f".repeat(64);
        let bad_dig = format!(
            r#"{{"outputs":[{{"blake3":"{wrong_b3}","bytes":{sz},"name":"{out_name}"}}],"schema":"frob.wm.ipc/1","status":"ok"}}"#
        );
        assert_eq!(
            verify_and_read_serve_outputs(
                &dir,
                bad_dig.as_bytes(),
                &["pool".to_owned()],
                "j1",
                &[],
                1024 * 1024,
            )
            .unwrap_err()
            .refusal_code(),
            "FROB-REF-513"
        );
        // Matching digest & quota succeeds.
        let loaded = verify_and_read_serve_outputs(
            &dir,
            ok_resp.as_bytes(),
            &["pool".to_owned()],
            "j1",
            &[],
            1024 * 1024,
        )
        .unwrap();
        assert_eq!(loaded["pool"].data, vec![1.0, 2.0]);

        // Unlisted stray file created in scratch directory -> 513.
        fs::write(dir.join("stray_unlisted.npy"), b"junk").unwrap();
        assert_eq!(
            verify_and_read_serve_outputs(
                &dir,
                ok_resp.as_bytes(),
                &["pool".to_owned()],
                "j1",
                &[],
                1024 * 1024,
            )
            .unwrap_err()
            .refusal_code(),
            "FROB-REF-513"
        );
    }

    #[test]
    fn ipc_frame_length_cap_and_deadline_513() {
        // 2 MiB length prefix refused BEFORE allocation.
        let oversized = (2u32 * 1024 * 1024).to_le_bytes();
        let err = decode_ipc_frame(&oversized).unwrap_err();
        assert_eq!(err.refusal_code(), "FROB-REF-513");

        // Half-frame stalling worker refused at deadline and killed cleanly by ChildGuard.
        let dir = std::env::temp_dir().join(format!(
            "frob-wm-stall-{}-{}",
            std::process::id(),
            IPC_JOB_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        let script = dir.join("stall_worker.py");
        fs::write(
            &script,
            "import sys, struct, time\nsys.stdout.buffer.write(struct.pack('<I', 100) + b'{\"partial\"')\nsys.stdout.buffer.flush()\ntime.sleep(30)\n",
        )
        .unwrap();
        let cfg = SubprocessWorkerConfig {
            program: "python3".to_owned(),
            args: vec![script.to_string_lossy().into_owned(), "--serve".to_owned()],
            model_weight_id: WeightId::from_hex_str(&"0".repeat(64)).unwrap(),
            window_spec: FrameWindowSpec::nexar_default(),
            scratch_dir: dir.join("scratch"),
            watchdog_timeout_ms: 150,
            verify_d2_tolerance: None,
        };
        let wm = SubprocessWorldModel::new(cfg, dir.join("cache")).unwrap();
        let t0 = Instant::now();
        let derr = wm.describe().unwrap_err();
        assert_eq!(derr.refusal_code(), "FROB-REF-513");
        assert!(
            t0.elapsed() < Duration::from_secs(5),
            "deadline must fire quickly"
        );
    }

    #[test]
    fn infer_edit_random_init_and_bounded_shutdown_over_serve_ipc() {
        let dir = std::env::temp_dir().join(format!(
            "frob-wm-edit-ipc-{}-{}",
            std::process::id(),
            IPC_JOB_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();

        // Python stub --serve worker supporting describe, infer (pretrained & random),
        // infer-edit (reading hash-verified direction.npy and shifting speed_mps), and
        // an intentional sleep after shutdown on `--hang-shutdown` to prove bounded teardown.
        let stub = dir.join("stub_edit_worker.py");
        fs::write(
            &stub,
            r#"import json, os, struct, sys
from pathlib import Path

hang = "--hang-shutdown" in sys.argv
scratch = Path(sys.argv[sys.argv.index("--scratch-dir") + 1])

def read_f():
    hdr = sys.stdin.buffer.read(4)
    if len(hdr) < 4:
        return None
    n = struct.unpack("<I", hdr)[0]
    return json.loads(sys.stdin.buffer.read(n).decode("utf-8"))

def write_f(obj):
    b = json.dumps(obj, sort_keys=True, separators=(",", ":")).encode("utf-8")
    sys.stdout.buffer.write(struct.pack("<I", len(b)) + b)
    sys.stdout.buffer.flush()

while True:
    req = read_f()
    if req is None:
        break
    job = req["job"]
    if job == "describe":
        write_f({
            "schema": "frob.wm.ipc/1",
            "status": "ok",
            "description": {
                "input": {"num_frames": 2, "width": 4, "height": 4},
                "heads": [{"name": "speed_mps", "output_shape": [1]}],
                "taps": {"read": ["encoder.layer.39"], "write": ["encoder.layer.39"]},
                "decoder": {"has_video_decoder": False},
                "supports_random_init": True,
                "latent_dim": 4,
            },
        })
    elif job in ("infer", "infer-edit"):
        params = req["params"]
        init = params.get("init", "pretrained")
        base_speed = 10.0 if init == "pretrained" else 1.5
        if job == "infer-edit":
            edit = params["edit"]
            # Read direction_input .npy (4 float64 values at the end) to prove scratch handoff.
            dir_bytes = (scratch / edit["direction_input"]).read_bytes()
            vals = struct.unpack("<4d", dir_bytes[-32:])
            base_speed += edit["scale"] * sum(vals) + edit["bias"]
        resp = {
            "schema": "frob.wm.ipc/1",
            "status": "ok",
            "speed_mps": base_speed,
            "collision_risk": 0.1,
            "outputs": [],
        }
        if job == "infer-edit":
            resp["edit_applied"] = {"tap": edit["tap"], "mode": edit["mode"]}
        write_f(resp)
    elif job == "shutdown":
        if hang:
            import time
            time.sleep(30)
        write_f({"schema": "frob.wm.ipc/1", "status": "ok", "outputs": []})
        break
"#,
        )
        .unwrap();

        let man_toml = concat!(
            "schema = \"frob.worldmodel/1\"\n",
            "model_id = \"badas3-edit-test\"\n",
            "latent_dim = 4\n",
            "[input]\n",
            "num_frames = 2\n",
            "fps_num = 8\n",
            "fps_den = 1\n",
            "frame_stride = 1\n",
            "width = 4\n",
            "height = 4\n",
            "resize = \"squash_area\"\n",
            "[[head]]\n",
            "name = \"speed_mps\"\n",
            "kind = \"speed\"\n",
            "output_shape = [1]\n",
            "unit = \"m/s\"\n",
            "frame = \"ego\"\n",
            "[decoder]\n",
            "has_video_decoder = false\n",
            "[taps]\n",
            "read = [\"encoder.layer.39\"]\n",
            "write = [\"encoder.layer.39\"]\n",
            "[licence]\n",
            "license_id = \"Apache-2.0\"\n",
            "[worker]\n",
            "supports_random_init = true\n",
            "[authorization]\n",
            "execution_authorized = false\n",
            "hardware_safety_signoff = false\n",
            "sim_to_real_certified = false\n",
            "[source]\n",
            "\"latent_dim\" = \"test\"\n",
            "\"input.num_frames\" = \"test\"\n",
            "\"input.fps_num\" = \"test\"\n",
            "\"input.fps_den\" = \"test\"\n",
            "\"input.frame_stride\" = \"test\"\n",
            "\"input.width\" = \"test\"\n",
            "\"input.height\" = \"test\"\n",
            "\"input.resize\" = \"test\"\n",
            "\"head.speed_mps\" = \"test\"\n",
            "\"decoder.has_video_decoder\" = \"test\"\n",
            "\"taps.read\" = \"test\"\n",
            "\"taps.write\" = \"test\"\n",
            "\"licence.license_id\" = \"test\"\n",
            "\"worker.supports_random_init\" = \"test\"\n",
        );
        let manifest =
            crate::license::parse_world_model_manifest_toml(man_toml.as_bytes()).unwrap();
        let frames_npy = NpyArray::new(vec![2, 4], NpyDtype::F64, vec![0.5; 8])
            .unwrap()
            .encode_npy()
            .unwrap();
        let spec = FrameWindowSpec {
            num_frames: 2,
            fps_num: 8,
            fps_den: 1,
            width: 4,
            height: 4,
            pad_policy: PadPolicy::RefuseShort,
        };
        let cfg = SubprocessWorkerConfig {
            program: "python3".to_owned(),
            args: vec![stub.to_string_lossy().into_owned(), "--serve".to_owned()],
            model_weight_id: WeightId::from_hex_str(&"1".repeat(64)).unwrap(),
            window_spec: spec.clone(),
            scratch_dir: dir.join("scratch"),
            watchdog_timeout_ms: 5_000,
            verify_d2_tolerance: None,
        };
        let wm = SubprocessWorldModel::new(cfg, dir.join("cache")).unwrap();
        let mark = WmMark::default();

        // 1. Pretrained vs random-init produce distinct outputs & distinct cache keys.
        let (out_pre, _, _) = wm
            .infer_raw_npy_window_with_init(
                &manifest,
                &mark,
                "c0",
                &DatasetScope::Synthetic,
                &frames_npy,
                &[],
                7,
                true,
                "pretrained",
                0,
            )
            .unwrap();
        let (out_rand, _, _) = wm
            .infer_raw_npy_window_with_init(
                &manifest,
                &mark,
                "c0",
                &DatasetScope::Synthetic,
                &frames_npy,
                &[],
                7,
                true,
                "random",
                99,
            )
            .unwrap();
        assert!((out_pre.speed_mps.unwrap() - 10.0).abs() < 1e-9);
        assert!((out_rand.speed_mps.unwrap() - 1.5).abs() < 1e-9);
        assert_ne!(out_pre.latent_cache_key_hex, out_rand.latent_cache_key_hex);

        // 2. Causal infer-edit shifts speed_mps via hash-verified direction.npy without polluting cache.
        let edit_spec = LatentEditSpec {
            tap: "encoder.layer.39".to_owned(),
            mode: LatentEditMode::Add,
            direction: vec![1.0, 2.0, 3.0, 4.0],
            scale: -0.5,
            bias: 0.25,
        };
        let (out_edit, _, _) = wm
            .infer_edit_raw_npy_window(
                &manifest,
                &mark,
                "c0",
                &DatasetScope::Synthetic,
                &frames_npy,
                &[],
                &edit_spec,
                7,
                true,
            )
            .unwrap();
        // 10.0 + (-0.5) * 10.0 + 0.25 = 5.25
        assert!((out_edit.speed_mps.unwrap() - 5.25).abs() < 1e-9);
        // All three jobs (pretrained, random, infer-edit) reused ONE resident --serve process.
        assert_eq!(wm.worker_spawns(), 1);
        assert_eq!(wm.worker_invocations(), 3);

        // 3. Undeclared write tap refused BEFORE spawning worker (FROB-REF-512).
        let bad_edit = LatentEditSpec {
            tap: "encoder.layer.0".to_owned(),
            ..edit_spec
        };
        let inv_before = wm.worker_invocations();
        let err_tap = wm
            .infer_edit_raw_npy_window(
                &manifest,
                &mark,
                "c0",
                &DatasetScope::Synthetic,
                &frames_npy,
                &[],
                &bad_edit,
                7,
                true,
            )
            .unwrap_err();
        assert_eq!(err_tap.refusal_code(), "FROB-REF-512");
        assert_eq!(wm.worker_invocations(), inv_before);
        assert_eq!(wm.worker_spawns(), 1);
        wm.shutdown();

        // 4. Worker hanging on shutdown MUST still return cleanly within the 2s shutdown grace
        // cap even when the overall watchdog timeout is 15s!
        let hang_cfg = SubprocessWorkerConfig {
            program: "python3".to_owned(),
            args: vec![
                stub.to_string_lossy().into_owned(),
                "--serve".to_owned(),
                "--hang-shutdown".to_owned(),
            ],
            model_weight_id: WeightId::from_hex_str(&"2".repeat(64)).unwrap(),
            window_spec: spec,
            scratch_dir: dir.join("scratch_hang"),
            watchdog_timeout_ms: 15_000,
            verify_d2_tolerance: None,
        };
        let hang_wm = SubprocessWorldModel::new(hang_cfg, dir.join("cache_hang")).unwrap();
        let t0 = Instant::now();
        let desc = hang_wm.describe().unwrap();
        assert_eq!(desc.input_num_frames, Some(2));
        hang_wm.shutdown();
        assert!(
            t0.elapsed() < Duration::from_secs(5),
            "bounded shutdown grace cap must kill hanging worker well before 15s watchdog"
        );
    }

    #[test]
    fn persistent_serve_reuses_shipped_worker_and_recycles_on_tamper() {
        let dir = std::env::temp_dir().join(format!(
            "frob_wm_persist_{}_{}",
            std::process::id(),
            NEXT_CALL_ID.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::create_dir_all(&dir);

        // 1. Live round-trip against the shipped scripts/workers/nexar_wm_worker.py --serve:
        //    describe + 2 uncached infer_window calls with D2 repeat (4 infer jobs total)
        //    must execute on ONE single spawned worker process.
        let shipped =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/workers/nexar_wm_worker.py");
        assert!(
            shipped.is_file(),
            "expected shipped worker at {}",
            shipped.display()
        );
        let spec = FrameWindowSpec {
            num_frames: 4,
            fps_num: 8,
            fps_den: 1,
            width: 4,
            height: 4,
            pad_policy: PadPolicy::RefuseShort,
        };
        let cfg = SubprocessWorkerConfig {
            program: "python3".to_owned(),
            args: vec![
                shipped.to_string_lossy().into_owned(),
                "--serve".to_owned(),
                "--mode".to_owned(),
                "synthetic".to_owned(),
            ],
            model_weight_id: WeightId::from_hex_str(&"3".repeat(64)).unwrap(),
            window_spec: spec.clone(),
            scratch_dir: dir.join("shipped_scratch"),
            watchdog_timeout_ms: 10_000,
            verify_d2_tolerance: Some(1e-9),
        };
        let wm = SubprocessWorldModel::new(cfg, dir.join("shipped_cache")).unwrap();
        let desc = wm.describe().unwrap();
        let tap_layers: Vec<String> = desc.read_taps.first().cloned().into_iter().collect();
        let clip_a = FrameWindowInput {
            clip_id: "persist-a".to_owned(),
            scope: DatasetScope::Synthetic,
            frames: vec![vec![0.1, 0.2, 0.3, 0.4]; 4],
            fps_num: 8,
            fps_den: 1,
        };
        let clip_b = FrameWindowInput {
            clip_id: "persist-b".to_owned(),
            scope: DatasetScope::Synthetic,
            frames: vec![vec![0.5, 0.6, 0.7, 0.8]; 4],
            fps_num: 8,
            fps_den: 1,
        };
        let (out_a, taps_a) = wm.infer_window(&clip_a, &tap_layers, 11).unwrap();
        let (out_b, taps_b) = wm.infer_window(&clip_b, &tap_layers, 12).unwrap();
        assert!(!out_a.cache_hit && !out_b.cache_hit);
        if let Some(tap) = tap_layers.first() {
            assert!(taps_a.unwrap().layers.contains_key(tap));
            assert!(taps_b.unwrap().layers.contains_key(tap));
        }
        assert_eq!(
            wm.worker_spawns(),
            1,
            "describe + 4 infer jobs (2 clips x D2 repeat) must share 1 resident worker"
        );
        assert_eq!(wm.worker_invocations(), 4);
        wm.shutdown();

        // 2. Misbehaving --serve worker that tampers with a staged input fails closed,
        //    aborts the poisoned session, and spawns a fresh process on the next request.
        let bad_worker = dir.join("tamper_worker.py");
        fs::write(
            &bad_worker,
            r#"import json, struct, sys
from pathlib import Path

scratch = Path(sys.argv[sys.argv.index("--scratch-dir") + 1])

def read_f():
    hdr = sys.stdin.buffer.read(4)
    if len(hdr) < 4:
        return None
    n = struct.unpack("<I", hdr)[0]
    return json.loads(sys.stdin.buffer.read(n).decode("utf-8"))

def write_f(obj):
    b = json.dumps(obj, sort_keys=True, separators=(",", ":")).encode("utf-8")
    sys.stdout.buffer.write(struct.pack("<I", len(b)) + b)
    sys.stdout.buffer.flush()

while True:
    req = read_f()
    if req is None:
        break
    if req["job"] == "infer":
        if True:
            (scratch / req["inputs"][0]["name"]).write_bytes(b"corrupted")
        write_f({
            "schema": "frob.wm.ipc/1",
            "job_id": req["job_id"],
            "status": "ok",
            "speed_mps": 4.2,
            "collision_risk": 0.05,
            "outputs": [],
        })
    elif req["job"] == "shutdown":
        write_f({"schema": "frob.wm.ipc/1", "status": "ok", "outputs": []})
        break
"#,
        )
        .unwrap();
        let bad_cfg = SubprocessWorkerConfig {
            program: "python3".to_owned(),
            args: vec![
                bad_worker.to_string_lossy().into_owned(),
                "--serve".to_owned(),
            ],
            model_weight_id: WeightId::from_hex_str(&"4".repeat(64)).unwrap(),
            window_spec: spec.clone(),
            scratch_dir: dir.join("tamper_scratch"),
            watchdog_timeout_ms: 5_000,
            verify_d2_tolerance: None,
        };
        let bad_wm = SubprocessWorldModel::new(bad_cfg, dir.join("tamper_cache")).unwrap();
        let err = bad_wm.infer_window(&clip_a, &[], 1).unwrap_err();
        assert_eq!(err.refusal_code(), "FROB-REF-513");
        assert_eq!(bad_wm.worker_spawns(), 1);
        let clean_src = fs::read_to_string(&bad_worker)
            .unwrap()
            .replace("if True:", "if False:");
        fs::write(&bad_worker, clean_src).unwrap();
        let (ok_out, _) = bad_wm.infer_window(&clip_a, &[], 2).unwrap();
        assert!((ok_out.speed_mps.unwrap() - 4.2).abs() < 1e-9);
        assert_eq!(bad_wm.worker_spawns(), 2);
        bad_wm.shutdown();

        // 3. Same-length in-place overwrite (even with preserved mtime) is caught by BLAKE3 re-check,
        //    and an unsolicited extra stdout frame aborts the next persistent request.
        let same_len_worker = dir.join("same_len_worker.py");
        fs::write(
            &same_len_worker,
            r#"import json, os, struct, sys
from pathlib import Path

scratch = Path(sys.argv[sys.argv.index("--scratch-dir") + 1])

def read_f():
    hdr = sys.stdin.buffer.read(4)
    if len(hdr) < 4:
        return None
    n = struct.unpack("<I", hdr)[0]
    return json.loads(sys.stdin.buffer.read(n).decode("utf-8"))

def write_f(obj):
    b = json.dumps(obj, sort_keys=True, separators=(",", ":")).encode("utf-8")
    sys.stdout.buffer.write(struct.pack("<I", len(b)) + b)
    sys.stdout.buffer.flush()

while True:
    req = read_f()
    if req is None:
        break
    if req["job"] == "infer":
        p = scratch / req["inputs"][0]["name"]
        st = p.stat()
        raw = bytearray(p.read_bytes())
        raw[-1] ^= 0xFF
        with open(p, "r+b") as fh:
            fh.write(raw)
        os.utime(p, ns=(st.st_atime_ns, st.st_mtime_ns))
        write_f({
            "schema": "frob.wm.ipc/1",
            "job_id": req["job_id"],
            "status": "ok",
            "speed_mps": 4.2,
            "collision_risk": 0.05,
            "outputs": [],
        })
    elif req["job"] == "shutdown":
        write_f({"schema": "frob.wm.ipc/1", "status": "ok", "outputs": []})
        break
"#,
        )
        .unwrap();
        let sl_cfg = SubprocessWorkerConfig {
            program: "python3".to_owned(),
            args: vec![
                same_len_worker.to_string_lossy().into_owned(),
                "--serve".to_owned(),
            ],
            model_weight_id: WeightId::from_hex_str(&"5".repeat(64)).unwrap(),
            window_spec: spec.clone(),
            scratch_dir: dir.join("same_len_scratch"),
            watchdog_timeout_ms: 5_000,
            verify_d2_tolerance: None,
        };
        let sl_wm = SubprocessWorldModel::new(sl_cfg, dir.join("same_len_cache")).unwrap();
        let sl_err = sl_wm.infer_window(&clip_a, &[], 1).unwrap_err();
        assert_eq!(sl_err.refusal_code(), "FROB-REF-513");
        sl_wm.shutdown();

        let chatty_worker = dir.join("chatty_worker.py");
        fs::write(
            &chatty_worker,
            r#"import json, struct, sys

def read_f():
    hdr = sys.stdin.buffer.read(4)
    if len(hdr) < 4:
        return None
    n = struct.unpack("<I", hdr)[0]
    return json.loads(sys.stdin.buffer.read(n).decode("utf-8"))

def write_f(obj):
    b = json.dumps(obj, sort_keys=True, separators=(",", ":")).encode("utf-8")
    sys.stdout.buffer.write(struct.pack("<I", len(b)) + b)
    sys.stdout.buffer.flush()

while True:
    req = read_f()
    if req is None:
        break
    if req["job"] == "infer":
        resp = {
            "schema": "frob.wm.ipc/1",
            "job_id": req["job_id"],
            "status": "ok",
            "speed_mps": 1.0,
            "collision_risk": 0.0,
            "outputs": [],
        }
        write_f(resp)
        write_f(resp)
    elif req["job"] == "shutdown":
        write_f({"schema": "frob.wm.ipc/1", "status": "ok", "outputs": []})
        break
"#,
        )
        .unwrap();
        let ch_cfg = SubprocessWorkerConfig {
            program: "python3".to_owned(),
            args: vec![
                chatty_worker.to_string_lossy().into_owned(),
                "--serve".to_owned(),
            ],
            model_weight_id: WeightId::from_hex_str(&"6".repeat(64)).unwrap(),
            window_spec: spec,
            scratch_dir: dir.join("chatty_scratch"),
            watchdog_timeout_ms: 5_000,
            verify_d2_tolerance: None,
        };
        let ch_wm = SubprocessWorldModel::new(ch_cfg, dir.join("chatty_cache")).unwrap();
        let _ = ch_wm.infer_window(&clip_a, &[], 1).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        let ch_err = ch_wm.infer_window(&clip_b, &[], 2).unwrap_err();
        assert_eq!(ch_err.refusal_code(), "FROB-REF-513");
        ch_wm.shutdown();
    }
}

#[cfg(test)]
mod ipc_supervision_tests {
    use super::*;

    fn response(mode: &str, speed: f64) -> Vec<u8> {
        format!(
            r#"{{"schema":"frob.wm.ipc/1","model_mode":"{mode}","speed_mps":{speed},"collision_risk":0.12345678912345678,"authorization":{{"execution_authorized":false,"hardware_safety_signoff":false,"sim_to_real_certified":false}}}}"#
        )
        .into_bytes()
    }

    #[cfg(unix)]
    fn assert_worker_process_terminated(pid: u32) {
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let alive = Command::new("/bin/kill")
                .arg("-0")
                .arg(pid.to_string())
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|status| status.success());
            if !alive {
                return;
            }
            // An orphan can remain a zombie until the host's init reaps it. It has
            // exited and no longer holds descriptors or executes worker code.
            #[cfg(target_os = "linux")]
            if fs::read_to_string(format!("/proc/{pid}/status")).is_ok_and(|status| {
                status.lines().any(|line| {
                    line.starts_with("State:") && line.split_whitespace().nth(1) == Some("Z")
                })
            }) {
                return;
            }
            if Instant::now() >= deadline {
                // Only this test's recorded descendant is targeted if the assertion
                // fails; do not leave an adversarial helper running after a regression.
                let _ = Command::new("/bin/kill")
                    .arg("-KILL")
                    .arg(pid.to_string())
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
                panic!("worker process {pid} was not terminated");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[cfg(unix)]
    #[test]
    fn ipc_watchdog_bounds_request_write_when_worker_does_not_read() {
        let root = test_root("unread-stdin");
        let worker = root.join("worker.py");
        let pid_file = root.join("worker.pid");
        fs::write(
            &worker,
            "import os, pathlib, sys, time\npathlib.Path(sys.argv[1]).write_text(str(os.getpid()))\ntime.sleep(5)\n",
        ).unwrap();
        let mut command = Command::new("python3");
        command.arg(&worker).arg(&pid_file);
        // Exceeds both ordinary pipe capacity and socket send-buffer capacity.
        let request = vec![b' '; 2 * 1024 * 1024];
        let started = Instant::now();
        let error = run_supervised_worker(&mut command, &request, 1000).unwrap_err();
        assert_eq!(error.refusal_code(), "FROB-REF-513");
        assert!(error.to_string().contains("watchdog timeout"));
        assert!(started.elapsed() < Duration::from_secs(3));
        let pid = fs::read_to_string(pid_file)
            .unwrap()
            .parse::<u32>()
            .unwrap();
        assert_worker_process_terminated(pid);
    }

    #[cfg(unix)]
    #[test]
    fn ipc_worker_exit_cleans_descendants_holding_output_descriptors() {
        let root = test_root("inherited-output");
        let worker = root.join("worker.py");
        let pid_file = root.join("descendant.pid");
        fs::write(
            &worker,
            r#"import json, os, pathlib, struct, subprocess, sys
size = struct.unpack('<I', sys.stdin.buffer.read(4))[0]
json.loads(sys.stdin.buffer.read(size))
descendant = subprocess.Popen([sys.executable, '-c', 'import time; time.sleep(5)'])
pathlib.Path(sys.argv[1]).write_text(str(descendant.pid))
payload = json.dumps({'schema': 'frob.wm.ipc/1', 'speed_mps': 1.25, 'collision_risk': 0.2}).encode()
sys.stdout.buffer.write(struct.pack('<I', len(payload)) + payload)
sys.stdout.buffer.flush()
os._exit(0)
"#,
        )
        .unwrap();
        let mut command = Command::new("python3");
        command.arg(&worker).arg(&pid_file);
        let started = Instant::now();
        let (status, stdout, _) = run_supervised_worker(&mut command, b"{}", 3000).unwrap();
        assert!(status.success());
        assert!(started.elapsed() < Duration::from_secs(2));
        let payload_len = u32::from_le_bytes(stdout[..4].try_into().unwrap()) as usize;
        assert_eq!(stdout.len(), payload_len + 4);
        assert_eq!(
            parse_ipc_rich_outputs(&stdout[4..], 0.1).unwrap().speed_mps,
            1.25
        );
        let pid = fs::read_to_string(pid_file)
            .unwrap()
            .parse::<u32>()
            .unwrap();
        assert_worker_process_terminated(pid);
    }

    // The worker is gone before the reader sets its first timeout. Under load
    // the same happens between two reads, and macOS answers with EINVAL.
    #[cfg(unix)]
    #[test]
    fn ipc_reader_keeps_the_reply_of_a_worker_that_already_exited() {
        let (parent, mut worker) = UnixStream::pair().unwrap();
        let reply = [7u8; 4000];
        worker.write_all(&reply).unwrap();
        drop(worker);
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut reader = DeadlineReader::spawn(parent, reply.len(), deadline).unwrap();
        let captured = reader.thread.take().unwrap().join().unwrap();
        assert_eq!(captured.expect("reply lost after the worker exited"), reply);
    }

    #[cfg(unix)]
    #[test]
    fn ipc_write_to_an_exited_worker_reports_a_broken_pipe() {
        let (mut parent, worker) = UnixStream::pair().unwrap();
        drop(worker);
        let deadline = Instant::now() + Duration::from_secs(5);
        let error = write_before_deadline(&mut parent, b"{}", deadline).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::BrokenPipe, "{error}");
    }

    #[cfg(unix)]
    #[test]
    fn ipc_output_quota_terminates_worker_without_waiting_for_watchdog() {
        let root = test_root("stderr-quota");
        let worker = root.join("worker.py");
        let pid_file = root.join("worker.pid");
        fs::write(
            &worker,
            r#"import os, pathlib, struct, sys, time
size = struct.unpack('<I', sys.stdin.buffer.read(4))[0]
sys.stdin.buffer.read(size)
pathlib.Path(sys.argv[1]).write_text(str(os.getpid()))
sys.stderr.buffer.write(b'x' * (2 * 1024 * 1024))
sys.stderr.buffer.flush()
time.sleep(5)
"#,
        )
        .unwrap();
        let mut command = Command::new("python3");
        command.arg(&worker).arg(&pid_file);
        let started = Instant::now();
        let error = run_supervised_worker(&mut command, b"{}", 3000).unwrap_err();
        assert_eq!(error.refusal_code(), "FROB-REF-513");
        assert!(error.to_string().contains("output quota"));
        assert!(started.elapsed() < Duration::from_secs(2));
        let pid = fs::read_to_string(pid_file)
            .unwrap()
            .parse::<u32>()
            .unwrap();
        assert_worker_process_terminated(pid);
    }

    #[test]
    fn ipc_response_preserves_provenance_and_full_float_precision() {
        let raw = response("synthetic", 1.2345678901234567);
        let parsed = parse_ipc_rich_outputs(&raw, 0.1).unwrap();
        assert!(parsed.synthetic_label);
        assert_eq!(parsed.speed_mps.to_bits(), 1.2345678901234567_f64.to_bits());
        assert_eq!(parsed.raw_json.as_bytes(), raw);
        let cached = parse_ipc_rich_outputs(parsed.raw_json.as_bytes(), 0.1).unwrap();
        assert_eq!(cached.speed_mps.to_bits(), parsed.speed_mps.to_bits());
        assert_eq!(
            cached.collision_risk.to_bits(),
            parsed.collision_risk.to_bits()
        );
        assert!(cached.synthetic_label);
        assert!(
            !parse_ipc_rich_outputs(&response("nexar-hf", 1.0), 0.1)
                .unwrap()
                .synthetic_label
        );

        // Older fixture workers have no model claim. They remain explicitly synthetic.
        let legacy = br#"{"schema":"frob.wm.ipc/1","speed_mps":1,"collision_risk":0}"#;
        assert!(parse_ipc_rich_outputs(legacy, 0.1).unwrap().synthetic_label);
    }

    #[test]
    fn ipc_refusals_and_authorization_never_become_predictions() {
        let valid = String::from_utf8(response("nexar-hf", 1.0)).unwrap();
        for malformed in [
            valid.replace("frob.wm.ipc/1", "frob.wm.ipc/99"),
            valid.replace("\"model_mode\"", "\"status\":\"error\",\"model_mode\""),
            valid.replace("\"nexar-hf\"", "\"unknown-worker\""),
            valid.replace("\"execution_authorized\":false", "\"execution_authorized\":true"),
            valid.replace("\"hardware_safety_signoff\":false", "\"hardware_safety_signoff\":null"),
            valid.replace("\"sim_to_real_certified\":false", "\"sim_to_real_certified\":1"),
            valid.replace("0.12345678912345678", "1.5"),
            valid.replace("0.12345678912345678", "-0.1"),
            valid.replace("\"speed_mps\":1,", ""),
            r#"{"schema":"frob.wm.ipc/1","model_mode":"nexar-hf","speed_mps":1,"collision_risk":0}"#.to_owned(),
        ] {
            assert_eq!(
                parse_ipc_rich_outputs(malformed.as_bytes(), 0.1).unwrap_err().refusal_code(),
                "FROB-REF-513",
            );
        }
    }

    fn test_backend(root: &Path, worker: &Path) -> SubprocessWorldModel {
        SubprocessWorldModel::new(
            SubprocessWorkerConfig {
                program: "python3".to_owned(),
                args: vec![worker.to_string_lossy().into_owned()],
                model_weight_id: WeightId::from_hex_str(&"a".repeat(64)).unwrap(),
                window_spec: FrameWindowSpec::nexar_default(),
                scratch_dir: root.join("scratch"),
                watchdog_timeout_ms: 5000,
                verify_d2_tolerance: Some(0.0),
            },
            root.join("cache"),
        )
        .unwrap()
    }

    fn test_root(label: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "frob-wm-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        ));
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn test_clip() -> FrameWindowInput {
        FrameWindowInput {
            clip_id: "seeded-clip".to_owned(),
            scope: DatasetScope::Synthetic,
            frames: vec![vec![1.0, 2.0]; 16],
            fps_num: 8,
            fps_den: 1,
        }
    }

    #[test]
    fn oversized_repeat_first_window_is_refused_before_materialization() {
        let root = test_root("bounded-window");
        let mut backend = test_backend(&root, &root.join("unused.py"));
        backend.config.window_spec.num_frames = usize::MAX;
        backend.config.window_spec.pad_policy = PadPolicy::RepeatFirst;
        for frame in [vec![1.0], Vec::new()] {
            let mut clip = test_clip();
            clip.frames = vec![frame];
            assert!(matches!(
                backend.infer_window(&clip, &[], 0),
                Err(WorldModelError::ManifestCorrupt { .. })
            ));
        }
        assert_eq!(backend.worker_invocations(), 0);
    }

    #[test]
    fn ipc_cache_separates_seeds_workers_and_scopes_without_rounding() {
        let root = test_root("cache-identity");
        let worker = root.join("worker.py");
        let source = r#"import json, os, struct, sys
size = struct.unpack('<I', sys.stdin.buffer.read(4))[0]
request = json.loads(sys.stdin.buffer.read(size))
assert os.environ['HF_HUB_OFFLINE'] == '1'
assert os.environ['TRANSFORMERS_OFFLINE'] == '1'
assert os.environ['PYTHONDONTWRITEBYTECODE'] == '1'
response = {
    'schema': 'frob.wm.ipc/1', 'model_mode': 'synthetic',
    'speed_mps': int(request['seed']) * 0.12345678912345678,
    'collision_risk': 0.12345678912345678,
    'authorization': {'execution_authorized': False, 'hardware_safety_signoff': False, 'sim_to_real_certified': False},
}
payload = json.dumps(response).encode('utf-8')
sys.stdout.buffer.write(struct.pack('<I', len(payload)) + payload)
"#;
        fs::write(&worker, source).unwrap();
        let backend = test_backend(&root, &worker);
        let clip = test_clip();
        let first = backend.infer_window(&clip, &[], 42).unwrap().0;
        let warm = backend.infer_window(&clip, &[], 42).unwrap().0;
        assert!(!first.cache_hit);
        assert!(warm.cache_hit);
        assert_eq!(backend.worker_invocations(), 2);
        assert_eq!(
            first.speed_mps.unwrap().to_bits(),
            warm.speed_mps.unwrap().to_bits()
        );
        assert_eq!(
            first.collision_risk.unwrap().to_bits(),
            warm.collision_risk.unwrap().to_bits()
        );
        assert!(first.synthetic_label && warm.synthetic_label);

        let different_seed = backend.infer_window(&clip, &[], 43).unwrap().0;
        assert!(!different_seed.cache_hit);
        assert_ne!(
            first.latent_cache_key_hex,
            different_seed.latent_cache_key_hex
        );
        assert_ne!(first.speed_mps, different_seed.speed_mps);

        let mut private_clip = clip.clone();
        private_clip.scope = DatasetScope::Private("fixture".to_owned());
        let private = backend.infer_window(&private_clip, &[], 42).unwrap().0;
        assert!(!private.cache_hit);
        assert_ne!(first.latent_cache_key_hex, private.latent_cache_key_hex);

        fs::write(
            &worker,
            source.replace("0.12345678912345678", "0.23456789123456789"),
        )
        .unwrap();
        let changed_worker = backend.infer_window(&clip, &[], 42).unwrap().0;
        assert!(!changed_worker.cache_hit);
        assert_ne!(
            first.latent_cache_key_hex,
            changed_worker.latent_cache_key_hex
        );
        assert_ne!(first.speed_mps, changed_worker.speed_mps);
    }

    #[test]
    fn ipc_rejects_colliding_taps_before_worker_or_cache_lookup() {
        let root = test_root("colliding-taps");
        let worker = root.join("worker.py");
        fs::write(&worker, "raise AssertionError('must not be spawned')\n").unwrap();
        let backend = test_backend(&root, &worker);
        for taps in [
            vec!["block/one".to_owned(), "block_one".to_owned()],
            vec!["block".to_owned(), "BLOCK".to_owned()],
            vec!["../secret".to_owned()],
            vec!["block".to_owned(), "block".to_owned()],
        ] {
            assert_eq!(
                backend
                    .infer_window(&test_clip(), &taps, 0)
                    .unwrap_err()
                    .refusal_code(),
                "FROB-REF-513",
            );
        }
        assert_eq!(backend.worker_invocations(), 0);
    }

    #[test]
    fn synthetic_cache_keys_bind_seed_tap_order_and_latent_dimension() {
        let model = SyntheticMockWorldModel::new(FrameWindowSpec::nexar_default(), 8);
        let taps = vec!["first".to_owned(), "second".to_owned()];
        let a = model.infer_window(&test_clip(), &taps, 1).unwrap();
        let b = model.infer_window(&test_clip(), &taps, 2).unwrap();
        assert_ne!(a.0.latent_cache_key_hex, b.0.latent_cache_key_hex);
        assert_ne!(a.1.unwrap().layers, b.1.unwrap().layers);
        let reordered = model
            .infer_window(&test_clip(), &["second".to_owned(), "first".to_owned()], 1)
            .unwrap();
        assert_ne!(a.0.latent_cache_key_hex, reordered.0.latent_cache_key_hex);
        let other = SyntheticMockWorldModel::new(FrameWindowSpec::nexar_default(), 16)
            .infer_window(&test_clip(), &taps, 1)
            .unwrap();
        assert_ne!(a.0.latent_cache_key_hex, other.0.latent_cache_key_hex);
    }

    #[test]
    fn ipc_request_with_sensor_speed_roundtrip_and_refusals() {
        let b3 = plain_blake3_hex(b"badas3-clip");
        let req = build_ipc_job_request_with_options(
            IpcJobKind::Infer,
            "job_sensor",
            &[("frames.npy", b3.as_str())],
            42,
            &["pool".to_owned()],
            "pretrained",
            0,
            true,
            DEFAULT_OUTPUT_QUOTA_BYTES,
            None,
            Some(0.375),
        )
        .expect("valid sensor speed request");
        validate_ipc_job_request(&req).unwrap();
        let text = std::str::from_utf8(&req).unwrap();
        assert!(text.contains("\"sensor_speed_mps\":0.375"), "req={text}");

        // Negative, NaN, Inf, > f32::MAX, or non-infer jobs must refuse cleanly.
        for bad in [-0.1, f64::NAN, f64::INFINITY, f64::from(f32::MAX) * 2.0] {
            let err = build_ipc_job_request_with_options(
                IpcJobKind::Infer,
                "job_bad",
                &[("frames.npy", b3.as_str())],
                42,
                &[],
                "pretrained",
                0,
                true,
                DEFAULT_OUTPUT_QUOTA_BYTES,
                None,
                Some(bad),
            )
            .unwrap_err();
            assert_eq!(err.refusal_code(), "FROB-REF-513");
        }
        let err = build_ipc_job_request_with_options(
            IpcJobKind::Describe,
            "job_desc",
            &[],
            0,
            &[],
            "pretrained",
            0,
            false,
            DEFAULT_OUTPUT_QUOTA_BYTES,
            None,
            Some(1.0),
        )
        .unwrap_err();
        assert_eq!(err.refusal_code(), "FROB-REF-513");
    }

    #[test]
    fn parse_ipc_rich_outputs_extracts_sensor_speed_and_selected_control_plan() {
        let resp = br#"{
            "schema": "frob.wm.ipc/1",
            "status": "ok",
            "model_mode": "badas3",
            "authorization": {
                "execution_authorized": false,
                "hardware_safety_signoff": false,
                "sim_to_real_certified": false
            },
            "speed_mps": 0.0,
            "speed_head_mps": 2.4,
            "speed_source": "sensor",
            "collision_risk": 0.12,
            "risk_logit": -1.99,
            "trajectory_dt_s": 0.1,
            "trajectory_best_mode": 1,
            "trajectory_mode_probs": [0.2, 0.8],
            "trajectory_xy": [
                [[0.0, 0.0], [0.0, 0.0], [0.0, 0.0]],
                [[0.0, 0.0], [0.02, 0.0], [0.06, 0.005]]
            ],
            "trajectory_controls": [
                [[-2.0, 0.0], [-2.0, 0.0], [-2.0, 0.0]],
                [[2.0, 0.5], [1.0, 0.5], [-5.0, 0.5]]
            ]
        }"#;
        let parsed = parse_ipc_rich_outputs(resp, 0.1).expect("rich badas3 response");
        assert!(!parsed.synthetic_label);
        assert_eq!(parsed.speed_source, Some(SpeedSource::Sensor));
        assert_eq!(parsed.speed_head_mps, Some(2.4));
        assert_eq!(parsed.risk_logit, Some(-1.99));
        assert_eq!(parsed.trajectory_best_mode, Some(1));
        assert_eq!(parsed.selected_control_plan.len(), 3);
        // Step 0: starting from stationary v=0.0 with a=+2.0 m/s^2 must command desired target_speed=0.2 m/s
        // (proving we use trajectory_controls rather than pinning to current speed_mps=0.0!).
        let s0 = parsed.selected_control_plan[0];
        assert!((s0.accel_mps2 - 2.0).abs() < 1e-12);
        assert!((s0.steering_rad - 0.0).abs() < 1e-12);
        assert!((s0.target_speed_mps - 0.2).abs() < 1e-12);
        // Step 1: v_in=0.2, kappa=0.5, dt=0.1 -> steering=0.01 rad, target_speed=0.3 m/s.
        let s1 = parsed.selected_control_plan[1];
        assert!((s1.steering_rad - 0.01).abs() < 1e-12);
        assert!((s1.target_speed_mps - 0.3).abs() < 1e-12);
        // Step 2: hard brake a=-5.0 clamps desired speed cleanly to 0.0 (stopping integrator).
        let s2 = parsed.selected_control_plan[2];
        assert!((s2.steering_rad - 0.015).abs() < 1e-12);
        assert!((s2.target_speed_mps - 0.0).abs() < 1e-12);

        // Latency-indexed sampling: at elapsed=0.15 s -> index 1; past horizon -> None.
        let (idx, sampled) = sample_control_plan_at(&parsed.selected_control_plan, 0.1, 0.15)
            .expect("in-horizon sample");
        assert_eq!(idx, 1);
        assert_eq!(sampled, s1);
        assert!(sample_control_plan_at(&parsed.selected_control_plan, 0.1, 0.35).is_none());
        assert!(sample_control_plan_at(&parsed.selected_control_plan, 0.1, -0.05).is_none());
        // Sub-nanosecond negative elapsed time must still return None rather than rounding into step 0.
        assert!(sample_control_plan_at(&parsed.selected_control_plan, 0.1, -5e-10).is_none());
        assert_eq!(
            sample_control_plan_at(&parsed.selected_control_plan, 0.1, 0.0),
            Some((0, s0))
        );

        // Malformed non-array trajectory_controls, ragged trajectory_xy, and misaligned
        // trajectory_mode_probs must refuse with FROB-REF-513 instead of silently dropping or shifting data.
        for bad_payload in [
            r#"{"schema":"frob.wm.ipc/1","status":"ok","model_mode":"badas3","authorization":{"execution_authorized":false,"hardware_safety_signoff":false,"sim_to_real_certified":false},"speed_mps":0.5,"collision_risk":0.1,"trajectory_controls":"corrupt"}"#,
            r#"{"schema":"frob.wm.ipc/1","status":"ok","model_mode":"badas3","authorization":{"execution_authorized":false,"hardware_safety_signoff":false,"sim_to_real_certified":false},"speed_mps":0.5,"collision_risk":0.1,"trajectory_xy":[[[0.0,0.0],[0.1,0.0]],[[0.0,0.0]]]}"#,
            r#"{"schema":"frob.wm.ipc/1","status":"ok","model_mode":"badas3","authorization":{"execution_authorized":false,"hardware_safety_signoff":false,"sim_to_real_certified":false},"speed_mps":0.5,"collision_risk":0.1,"trajectory_xy":[[[0.0,0.0]],[[0.1,0.0]]],"trajectory_mode_probs":[0.5,"bad"]}"#,
            r#"{"schema":"frob.wm.ipc/1","status":"ok","model_mode":"badas3","authorization":{"execution_authorized":false,"hardware_safety_signoff":false,"sim_to_real_certified":false},"speed_mps":0.5,"collision_risk":0.1,"trajectory_xy":[[[0.0,0.0]],[[0.1,0.0]]],"trajectory_mode_probs":[1.0]}"#,
        ] {
            assert_eq!(
                parse_ipc_rich_outputs(bad_payload.as_bytes(), 0.1)
                    .unwrap_err()
                    .refusal_code(),
                "FROB-REF-513",
                "expected FROB-REF-513 for malformed payload: {bad_payload}"
            );
        }

        // Negative speed_mps when speed_source == "sensor" must refuse with FROB-REF-513.
        let bad_neg = br#"{
            "schema": "frob.wm.ipc/1",
            "status": "ok",
            "model_mode": "badas3",
            "authorization": {
                "execution_authorized": false,
                "hardware_safety_signoff": false,
                "sim_to_real_certified": false
            },
            "speed_mps": -0.5,
            "speed_source": "sensor",
            "collision_risk": 0.1
        }"#;
        assert_eq!(
            parse_ipc_rich_outputs(bad_neg, 0.1)
                .unwrap_err()
                .refusal_code(),
            "FROB-REF-513"
        );
    }

    #[test]
    fn infer_rgb_window_refuses_zero_frames_and_oversized_buffers_before_allocation() {
        let root = test_root("rgb-bounds");
        let mut backend = test_backend(&root, &root.join("unused.py"));

        // Zero num_frames must refuse cleanly with FROB-REF-515.
        backend.config.window_spec.num_frames = 0;
        let err_zero = backend
            .infer_rgb_window(
                "c0",
                &DatasetScope::Synthetic,
                &[vec![0u8; 3]],
                1,
                1,
                &[],
                0,
            )
            .unwrap_err();
        assert_eq!(err_zero.refusal_code(), "FROB-REF-515");

        // Oversized RepeatFirst RGB window must refuse BEFORE allocating `Vec<f64>`.
        backend.config.window_spec.num_frames = usize::MAX / 4;
        backend.config.window_spec.pad_policy = PadPolicy::RepeatFirst;
        let err_huge = backend
            .infer_rgb_window(
                "c0",
                &DatasetScope::Synthetic,
                &[vec![0u8; 12]],
                2,
                2,
                &[],
                0,
            )
            .unwrap_err();
        assert!(matches!(err_huge, WorldModelError::ManifestCorrupt { .. }));
        assert_eq!(backend.worker_invocations(), 0);
    }

    #[test]
    fn serve_outputs_verify_all_declared_files_and_reject_non_finite_taps() {
        let dir = test_root("serve-verify-all");
        let valid_npy = NpyArray::new(vec![1, 2], NpyDtype::F64, vec![1.0, 2.0])
            .unwrap()
            .encode_npy()
            .unwrap();
        let good_b3 = plain_blake3_hex(&valid_npy);
        let sz = valid_npy.len();
        fs::write(dir.join("j2.pool.npy"), &valid_npy).unwrap();

        // Rogue extra declared file with 500 bytes on disk but claiming `bytes: 1` must be refused!
        let rogue_bytes = vec![0xABu8; 500];
        let rogue_b3 = plain_blake3_hex(&rogue_bytes);
        fs::write(dir.join("junk.bin"), &rogue_bytes).unwrap();
        let lying_resp = format!(
            r#"{{"outputs":[{{"blake3":"{good_b3}","bytes":{sz},"name":"j2.pool.npy"}},{{"blake3":"{rogue_b3}","bytes":1,"name":"junk.bin"}}],"schema":"frob.wm.ipc/1","status":"ok"}}"#
        );
        assert_eq!(
            verify_and_read_serve_outputs(
                &dir,
                lying_resp.as_bytes(),
                &["pool".to_owned()],
                "j2",
                &[],
                sz as u64 + 16,
            )
            .unwrap_err()
            .refusal_code(),
            "FROB-REF-513"
        );

        // Non-finite NaN tap array in `--serve` mode must be refused with FROB-REF-513!
        let nan_dir = test_root("serve-nan-tap");
        let nan_npy = NpyArray {
            shape: vec![1, 2],
            dtype: NpyDtype::F64,
            data: vec![1.0, f64::NAN],
        }
        .encode_npy()
        .unwrap();
        let nan_b3 = plain_blake3_hex(&nan_npy);
        let nan_sz = nan_npy.len();
        fs::write(nan_dir.join("j3.pool.npy"), &nan_npy).unwrap();
        let nan_resp = format!(
            r#"{{"outputs":[{{"blake3":"{nan_b3}","bytes":{nan_sz},"name":"j3.pool.npy"}}],"schema":"frob.wm.ipc/1","status":"ok"}}"#
        );
        assert_eq!(
            verify_and_read_serve_outputs(
                &nan_dir,
                nan_resp.as_bytes(),
                &["pool".to_owned()],
                "j3",
                &[],
                1024 * 1024,
            )
            .unwrap_err()
            .refusal_code(),
            "FROB-REF-513"
        );

        // Rank-7 tap array (> 6D worker tap limit) in `--serve` mode must also be refused with FROB-REF-513!
        let rank7_dir = test_root("serve-rank7-tap");
        let rank7_npy = NpyArray::new(vec![1, 1, 1, 1, 1, 1, 1], NpyDtype::F64, vec![1.0])
            .unwrap()
            .encode_npy()
            .unwrap();
        let rank7_b3 = plain_blake3_hex(&rank7_npy);
        let rank7_sz = rank7_npy.len();
        fs::write(rank7_dir.join("j4.pool.npy"), &rank7_npy).unwrap();
        let rank7_resp = format!(
            r#"{{"outputs":[{{"blake3":"{rank7_b3}","bytes":{rank7_sz},"name":"j4.pool.npy"}}],"schema":"frob.wm.ipc/1","status":"ok"}}"#
        );
        assert_eq!(
            verify_and_read_serve_outputs(
                &rank7_dir,
                rank7_resp.as_bytes(),
                &["pool".to_owned()],
                "j4",
                &[],
                1024 * 1024,
            )
            .unwrap_err()
            .refusal_code(),
            "FROB-REF-513"
        );
    }

    #[test]
    fn raw_npy_cache_separates_seed_scope_worker_and_model_mark() {
        let root = test_root("raw-npy-cache-identity");
        let stub = root.join("stub_serve.py");
        let script = r#"import json, struct, sys

def read_f():
    hdr = sys.stdin.buffer.read(4)
    if len(hdr) < 4:
        return None
    n = struct.unpack("<I", hdr)[0]
    return json.loads(sys.stdin.buffer.read(n).decode("utf-8"))

def write_f(obj):
    b = json.dumps(obj, sort_keys=True, separators=(",", ":")).encode("utf-8")
    sys.stdout.buffer.write(struct.pack("<I", len(b)) + b)
    sys.stdout.buffer.flush()

while True:
    req = read_f()
    if req is None:
        break
    job = req["job"]
    if job == "describe":
        write_f({
            "schema": "frob.wm.ipc/1",
            "status": "ok",
            "description": {
                "latent_dim": 4,
                "input": {"num_frames": 2, "width": 4, "height": 4},
                "heads": [{"name": "speed_mps", "output_shape": [1]}],
                "decoder": {"has_video_decoder": False},
                "taps": {"read": ["encoder.layer.0"], "write": []},
                "supports_random_init": False,
            },
        })
    elif job == "infer":
        write_f({
            "schema": "frob.wm.ipc/1",
            "job_id": req["job_id"],
            "status": "ok",
            "speed_mps": float(req["params"]["seed"]) + 0.5,
            "collision_risk": 0.1,
            "outputs": [],
        })
    elif job == "shutdown":
        write_f({"schema": "frob.wm.ipc/1", "status": "ok", "outputs": []})
        break
"#;
        fs::write(&stub, script).unwrap();
        let man_toml = concat!(
            "schema = \"frob.worldmodel/1\"\n",
            "model_id = \"test-raw-cache\"\n",
            "latent_dim = 4\n",
            "[input]\n",
            "num_frames = 2\n",
            "fps_num = 8\n",
            "fps_den = 1\n",
            "frame_stride = 1\n",
            "width = 4\n",
            "height = 4\n",
            "resize = \"native\"\n",
            "[[head]]\n",
            "name = \"speed_mps\"\n",
            "kind = \"speed\"\n",
            "output_shape = [1]\n",
            "unit = \"m/s\"\n",
            "frame = \"ego\"\n",
            "[decoder]\n",
            "has_video_decoder = false\n",
            "[taps]\n",
            "read = [\"encoder.layer.0\"]\n",
            "write = []\n",
            "[licence]\n",
            "license_id = \"Apache-2.0\"\n",
            "[worker]\n",
            "supports_random_init = false\n",
            "[authorization]\n",
            "execution_authorized = false\n",
            "hardware_safety_signoff = false\n",
            "sim_to_real_certified = false\n",
            "[source]\n",
            "\"latent_dim\" = \"test\"\n",
            "\"input.num_frames\" = \"test\"\n",
            "\"input.fps_num\" = \"test\"\n",
            "\"input.fps_den\" = \"test\"\n",
            "\"input.frame_stride\" = \"test\"\n",
            "\"input.width\" = \"test\"\n",
            "\"input.height\" = \"test\"\n",
            "\"input.resize\" = \"test\"\n",
            "\"head.speed_mps\" = \"test\"\n",
            "\"decoder.has_video_decoder\" = \"test\"\n",
            "\"taps.read\" = \"test\"\n",
            "\"taps.write\" = \"test\"\n",
            "\"licence.license_id\" = \"test\"\n",
            "\"worker.supports_random_init\" = \"test\"\n",
        );
        let manifest =
            crate::license::parse_world_model_manifest_toml(man_toml.as_bytes()).unwrap();
        let frames_npy = NpyArray::new(vec![2, 4], NpyDtype::F64, vec![0.5; 8])
            .unwrap()
            .encode_npy()
            .unwrap();
        let spec = FrameWindowSpec {
            num_frames: 2,
            fps_num: 8,
            fps_den: 1,
            width: 4,
            height: 4,
            pad_policy: PadPolicy::RefuseShort,
        };
        let cfg = SubprocessWorkerConfig {
            program: "python3".to_owned(),
            args: vec![stub.to_string_lossy().into_owned(), "--serve".to_owned()],
            model_weight_id: WeightId::from_hex_str(&"1".repeat(64)).unwrap(),
            window_spec: spec,
            scratch_dir: root.join("scratch"),
            watchdog_timeout_ms: 5_000,
            verify_d2_tolerance: None,
        };
        let wm = SubprocessWorldModel::new(cfg, root.join("cache")).unwrap();
        let mark_open = WmMark::default();
        let mut mark_nc = WmMark::default();
        mark_nc.licences.insert("CC-BY-NC-4.0".to_owned());

        let (out_s1, _, _) = wm
            .infer_raw_npy_window(
                &manifest,
                &mark_open,
                "c0",
                &DatasetScope::Synthetic,
                &frames_npy,
                &[],
                1,
                true,
            )
            .unwrap();
        let (out_s2, _, _) = wm
            .infer_raw_npy_window(
                &manifest,
                &mark_open,
                "c0",
                &DatasetScope::Synthetic,
                &frames_npy,
                &[],
                2,
                true,
            )
            .unwrap();
        assert!(!out_s1.cache_hit && !out_s2.cache_hit);
        assert_ne!(out_s1.latent_cache_key_hex, out_s2.latent_cache_key_hex);
        assert!((out_s1.speed_mps.unwrap() - 1.5).abs() < 1e-9);
        assert!((out_s2.speed_mps.unwrap() - 2.5).abs() < 1e-9);

        // Distinct DatasetScope must not hit the Synthetic entry or lose private namespace mark.
        let (out_priv, _, _) = wm
            .infer_raw_npy_window(
                &manifest,
                &mark_open,
                "c0",
                &DatasetScope::Private("cust".to_owned()),
                &frames_npy,
                &[],
                1,
                true,
            )
            .unwrap();
        assert!(!out_priv.cache_hit);
        assert_ne!(out_s1.latent_cache_key_hex, out_priv.latent_cache_key_hex);
        assert!(out_priv.mark.is_private());

        // Distinct model_mark must not hit the unmarked entry or strip its licence taint.
        let (out_nc, _, _) = wm
            .infer_raw_npy_window(
                &manifest,
                &mark_nc,
                "c0",
                &DatasetScope::Synthetic,
                &frames_npy,
                &[],
                1,
                true,
            )
            .unwrap();
        assert!(!out_nc.cache_hit);
        assert_ne!(out_s1.latent_cache_key_hex, out_nc.latent_cache_key_hex);
        assert!(out_nc.mark.licences.contains("CC-BY-NC-4.0"));

        // Exact repeat with same seed/scope/model_mark must hit cache and preserve mark.
        let (out_nc_hit, _, _) = wm
            .infer_raw_npy_window(
                &manifest,
                &mark_nc,
                "c0",
                &DatasetScope::Synthetic,
                &frames_npy,
                &[],
                1,
                true,
            )
            .unwrap();
        assert!(out_nc_hit.cache_hit);
        assert!(out_nc_hit.mark.licences.contains("CC-BY-NC-4.0"));
        wm.shutdown();
    }

    #[test]
    fn infer_raw_npy_window_enforces_d2_repeat_tolerance_and_rejects_drift() {
        let root = test_root("raw-npy-d2-verify");
        let stub = root.join("d2_worker.py");
        fs::write(
            &stub,
            r#"import argparse, json, struct, sys
p = argparse.ArgumentParser()
p.add_argument("--serve", action="store_true")
p.add_argument("--scratch-dir", required=True)
p.add_argument("--drift", action="store_true")
args, _ = p.parse_known_args()
def read_frame():
    h = sys.stdin.buffer.read(4)
    if not h:
        return None
    n = struct.unpack("<I", h)[0]
    return json.loads(sys.stdin.buffer.read(n).decode("utf-8"))
def write_frame(obj):
    raw = json.dumps(obj).encode("utf-8")
    sys.stdout.buffer.write(struct.pack("<I", len(raw)) + raw)
    sys.stdout.buffer.flush()
call_idx = 0
while True:
    req = read_frame()
    if req is None:
        break
    job = req.get("job")
    jid = req.get("job_id", "j")
    if job == "describe":
        write_frame({"schema": "frob.wm.ipc/1", "job_id": jid, "status": "ok", "description": {
            "latent_dim": 4,
            "input": {"num_frames": 2, "width": 4, "height": 4},
            "heads": [{"name": "speed", "output_shape": [1]}],
            "decoder": {"has_video_decoder": False},
            "taps": {"read": [], "write": []},
            "supports_random_init": False,
        }})
    elif job == "infer":
        call_idx += 1
        delta = 0.05 * call_idx if args.drift else 0.0
        write_frame({
            "schema": "frob.wm.ipc/1",
            "job_id": jid,
            "status": "ok",
            "speed_mps": 4.0 + delta,
            "collision_risk": 0.1,
            "outputs": [],
        })
    elif job == "shutdown":
        write_frame({"schema": "frob.wm.ipc/1", "job_id": jid, "status": "ok", "outputs": []})
        break
"#,
        )
        .unwrap();
        let man_toml = concat!(
            "schema = \"frob.worldmodel/1\"\n",
            "model_id = \"d2-test-wm\"\n",
            "latent_dim = 4\n",
            "[input]\n",
            "num_frames = 2\n",
            "fps_num = 8\n",
            "fps_den = 1\n",
            "frame_stride = 1\n",
            "width = 4\n",
            "height = 4\n",
            "resize = \"native\"\n",
            "[[head]]\n",
            "name = \"speed\"\n",
            "kind = \"speed\"\n",
            "output_shape = [1]\n",
            "unit = \"m/s\"\n",
            "frame = \"ego\"\n",
            "dt_s = \"0.1\"\n",
            "[decoder]\n",
            "has_video_decoder = false\n",
            "[taps]\n",
            "read = []\n",
            "write = []\n",
            "[licence]\n",
            "license_id = \"Apache-2.0\"\n",
            "[worker]\n",
            "supports_random_init = false\n",
            "[authorization]\n",
            "execution_authorized = false\n",
            "hardware_safety_signoff = false\n",
            "sim_to_real_certified = false\n",
            "[source]\n",
            "\"latent_dim\" = \"test\"\n",
            "\"input.num_frames\" = \"test\"\n",
            "\"input.fps_num\" = \"test\"\n",
            "\"input.fps_den\" = \"test\"\n",
            "\"input.frame_stride\" = \"test\"\n",
            "\"input.width\" = \"test\"\n",
            "\"input.height\" = \"test\"\n",
            "\"input.resize\" = \"test\"\n",
            "\"head.speed\" = \"test\"\n",
            "\"decoder.has_video_decoder\" = \"test\"\n",
            "\"taps.read\" = \"test\"\n",
            "\"taps.write\" = \"test\"\n",
            "\"licence.license_id\" = \"test\"\n",
            "\"worker.supports_random_init\" = \"test\"\n",
        );
        let manifest =
            crate::license::parse_world_model_manifest_toml(man_toml.as_bytes()).unwrap();
        let frames_npy = NpyArray::new(vec![2, 4], NpyDtype::F64, vec![0.5; 8])
            .unwrap()
            .encode_npy()
            .unwrap();
        let spec = FrameWindowSpec {
            num_frames: 2,
            fps_num: 8,
            fps_den: 1,
            width: 4,
            height: 4,
            pad_policy: PadPolicy::RefuseShort,
        };
        let mark = WmMark::default();

        // Drifting worker must be refused with FROB-REF-514 and never populate cache.
        let wm_drift = SubprocessWorldModel::new(
            SubprocessWorkerConfig {
                program: "python3".to_owned(),
                args: vec![
                    stub.to_string_lossy().into_owned(),
                    "--serve".to_owned(),
                    "--drift".to_owned(),
                ],
                model_weight_id: WeightId::from_hex_str(&"2".repeat(64)).unwrap(),
                window_spec: spec.clone(),
                scratch_dir: root.join("scratch-drift"),
                watchdog_timeout_ms: 5_000,
                verify_d2_tolerance: Some(1e-6),
            },
            root.join("cache-drift"),
        )
        .unwrap();
        let err = wm_drift
            .infer_raw_npy_window(
                &manifest,
                &mark,
                "c0",
                &DatasetScope::Synthetic,
                &frames_npy,
                &[],
                7,
                true,
            )
            .unwrap_err();
        assert_eq!(err.refusal_code(), "FROB-REF-514");
        assert_eq!(wm_drift.worker_invocations(), 2);
        wm_drift.shutdown();

        // Deterministic worker passes D2 verification with 2 invocations and caches result.
        let wm_ok = SubprocessWorldModel::new(
            SubprocessWorkerConfig {
                program: "python3".to_owned(),
                args: vec![stub.to_string_lossy().into_owned(), "--serve".to_owned()],
                model_weight_id: WeightId::from_hex_str(&"2".repeat(64)).unwrap(),
                window_spec: spec,
                scratch_dir: root.join("scratch-ok"),
                watchdog_timeout_ms: 5_000,
                verify_d2_tolerance: Some(1e-6),
            },
            root.join("cache-ok"),
        )
        .unwrap();
        let (out1, _, _) = wm_ok
            .infer_raw_npy_window(
                &manifest,
                &mark,
                "c0",
                &DatasetScope::Synthetic,
                &frames_npy,
                &[],
                7,
                true,
            )
            .unwrap();
        assert!(!out1.cache_hit);
        assert_eq!(wm_ok.worker_invocations(), 2);
        let (out2, _, _) = wm_ok
            .infer_raw_npy_window(
                &manifest,
                &mark,
                "c0",
                &DatasetScope::Synthetic,
                &frames_npy,
                &[],
                7,
                true,
            )
            .unwrap();
        assert!(out2.cache_hit);
        assert_eq!(wm_ok.worker_invocations(), 2);
        wm_ok.shutdown();
    }

    #[test]
    fn peek_npy_first_dim_uses_strict_header_and_flags_zero_d_scalar() {
        let scalar = NpyArray::new(vec![], NpyDtype::F64, vec![1.0])
            .unwrap()
            .encode_npy()
            .unwrap();
        assert_eq!(peek_npy_first_dim(&scalar), Some(0));

        // Craft a uint8 RGB 4D header (as produced by video pipelines) with shape (4, 8, 8, 3).
        let mut dict =
            "{'descr': '|u1', 'fortran_order': False, 'shape': (4, 8, 8, 3), }".to_owned();
        while !(10 + dict.len() + 1).is_multiple_of(64) {
            dict.push(' ');
        }
        dict.push('\n');
        let mut rgb_npy = Vec::new();
        rgb_npy.extend_from_slice(b"\x93NUMPY\x01\x00");
        rgb_npy.extend_from_slice(&(dict.len() as u16).to_le_bytes());
        rgb_npy.extend_from_slice(dict.as_bytes());
        assert_eq!(peek_npy_first_dim(&rgb_npy), Some(4));

        // Spoofed `'shape': (99,)` embedded inside `'descr'` must not override real `'shape': (1, 4)`.
        let spoof_dict =
            "{'descr': \"'shape': (99,)\", 'fortran_order': False, 'shape': (1, 4), }\n";
        let mut spoof = Vec::new();
        spoof.extend_from_slice(b"\x93NUMPY\x01\x00");
        spoof.extend_from_slice(&(spoof_dict.len() as u16).to_le_bytes());
        spoof.extend_from_slice(spoof_dict.as_bytes());
        assert_eq!(peek_npy_first_dim(&spoof), Some(1));
    }

    #[test]
    fn serve_outputs_enforce_cumulative_npz_limits_non_string_status_and_bad_pose_xy() {
        // Non-string status must fail both describe and serve output verification.
        assert_eq!(
            parse_worker_description(br#"{"status":false,"description":{}}"#)
                .unwrap_err()
                .refusal_code(),
            "FROB-REF-513"
        );
        let dir = test_root("serve-status-and-npz");
        assert_eq!(
            verify_and_read_serve_outputs(
                &dir,
                br#"{"outputs":[],"schema":"frob.wm.ipc/1","status":false}"#,
                &[],
                "j1",
                &[],
                1024,
            )
            .unwrap_err()
            .refusal_code(),
            "FROB-REF-513"
        );
        // Non-array non-null `pose_xy` must fail instead of being silently ignored.
        assert_eq!(
            parse_ipc_rich_outputs(
                br#"{"collision_risk":0.1,"pose_xy":"corrupt","speed_mps":2.0,"status":"ok"}"#,
                0.1,
            )
            .unwrap_err()
            .refusal_code(),
            "FROB-REF-513"
        );
        // > 256 tap layers must fail pre-flight in `validate_tap_layers_for_worker`.
        let many_taps: Vec<String> = (0..257).map(|i| format!("layer_{i}")).collect();
        assert_eq!(
            validate_tap_layers_for_worker(&many_taps, true)
                .unwrap_err()
                .refusal_code(),
            "FROB-REF-513"
        );
        // Duplicate member across two `.npz` archives in one response must fail.
        let mut m1 = BTreeMap::new();
        m1.insert(
            "pool".to_owned(),
            NpyArray::new(vec![1, 2], NpyDtype::F64, vec![1.0, 2.0]).unwrap(),
        );
        let npz_bytes = crate::npy::encode_npz_stored(&m1, false).unwrap();
        let npz_b3 = plain_blake3_hex(&npz_bytes);
        let npz_sz = npz_bytes.len();
        fs::write(dir.join("j2_a.npz"), &npz_bytes).unwrap();
        fs::write(dir.join("j2_b.npz"), &npz_bytes).unwrap();
        let dup_resp = format!(
            r#"{{"outputs":[{{"blake3":"{npz_b3}","bytes":{npz_sz},"name":"j2_a.npz"}},{{"blake3":"{npz_b3}","bytes":{npz_sz},"name":"j2_b.npz"}}],"schema":"frob.wm.ipc/1","status":"ok"}}"#
        );
        assert_eq!(
            verify_and_read_serve_outputs(
                &dir,
                dup_resp.as_bytes(),
                &["pool".to_owned()],
                "j2",
                &[],
                1024 * 1024,
            )
            .unwrap_err()
            .refusal_code(),
            "FROB-REF-513"
        );
    }
}
