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
use std::fs;
use std::io::Read;
#[cfg(unix)]
use std::io::{self, Write};
#[cfg(unix)]
use std::net::Shutdown;
#[cfg(unix)]
use std::os::fd::OwnedFd;
#[cfg(unix)]
use std::os::unix::{net::UnixStream, process::CommandExt};
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::process::{Child, Stdio};
use std::process::{Command, ExitStatus};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use frob_core::canon::CanonWriter;
use frob_core::json::{Limits, admit};
use frob_weights::{WeightId, domain_hash_hex};

use crate::WorldModelError;
use crate::license::DatasetScope;
use crate::npy::{LatentCache, LatentTapBundle, NpyArray, NpyDtype};
use crate::tensor::{MAX_PREPARED_TENSOR_BYTES, PreparedTensorWindow, encode_prepared_tensor};

/// Maximum `frob.wm.ipc/1` JSON frame payload size (`16 MiB`, bounded hostile-input guard).
pub const MAX_IPC_FRAME_BYTES: usize = 16 * 1024 * 1024;
const MAX_WORKER_STDERR_BYTES: usize = 1024 * 1024;
const MAX_JSON_INT53: u64 = 9_007_199_254_740_991;
const MAX_TAP_BYTES: usize = 256 * 1024 * 1024;
const MAX_TAP_TOTAL_BYTES: usize = 512 * 1024 * 1024;
static NEXT_CALL_ID: AtomicU64 = AtomicU64::new(0);

/// Keep the admitted worker response intact so a cache hit cannot round predictions
/// or discard the evidence label supplied by the worker.
#[derive(Debug)]
struct IpcPredictions {
    speed_mps: f64,
    collision_risk: f64,
    synthetic_label: bool,
    response_json: String,
}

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

/// Optional vehicle control head prediction (`steer_rad`, `throttle`, `brake`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VehicleActionCmd {
    pub steer_rad: f64,
    pub throttle: f64,
    pub brake: f64,
}

/// Canonical inference result emitted by any `WorldModelBackend`.
#[derive(Debug, Clone, PartialEq)]
pub struct WorldModelOutput {
    pub model_weight_id: WeightId,
    pub clip_digest_hex: String,
    pub latent_cache_key_hex: String,
    pub cache_hit: bool,
    pub padded_window: bool,
    pub speed_mps: Option<f64>,
    pub collision_risk: Option<f64>,
    pub ego_path_xy: Vec<[f64; 2]>,
    pub candidate_trajectories: Vec<CandidateTrajectory>,
    pub action_cmd: Option<VehicleActionCmd>,
    pub wall_ms: u64,
    pub determinism: WmDeterminism,
    pub synthetic_label: bool,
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

        let out = WorldModelOutput {
            model_weight_id: self.weight_id.clone(),
            clip_digest_hex: clip_digest,
            latent_cache_key_hex: cache_key.to_hex(),
            cache_hit: false,
            padded_window: padded,
            speed_mps: Some(speed_mps),
            collision_risk: Some(collision_risk),
            ego_path_xy,
            candidate_trajectories: vec![CandidateTrajectory {
                mode_index: 0,
                probability: 1.0,
                waypoints: mode0_pts,
            }],
            action_cmd: Some(VehicleActionCmd {
                steer_rad: steer,
                throttle: if collision_risk > 0.7 { 0.0 } else { 0.3 },
                brake: if collision_risk > 0.7 { 0.8 } else { 0.0 },
            }),
            wall_ms: t0.elapsed().as_millis() as u64,
            determinism: WmDeterminism::D0,
            synthetic_label: true,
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
/// (`FROB-REF-514`), and `LatentCache` hit short-circuiting.
pub struct SubprocessWorldModel {
    config: SubprocessWorkerConfig,
    cache: LatentCache,
    invocations: AtomicU64,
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
        })
    }

    /// Number of times the external subprocess was actually spawned (cache hits do NOT increment this!).
    #[must_use]
    pub fn worker_invocations(&self) -> u64 {
        self.invocations.load(Ordering::SeqCst)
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
    ) -> Result<(IpcPredictions, BTreeMap<String, NpyArray>), WorldModelError> {
        self.invocations.fetch_add(1, Ordering::SeqCst);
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
        let predictions = parse_ipc_predictions(resp_bytes)?;

        let mut layers = BTreeMap::new();
        let mut total_bytes = 0usize;
        for layer in tap_layers {
            let fname = format!("{}.npy", layer.replace('/', "_"));
            let path = out_dir.join(&fname);
            let bytes = read_worker_file(&path, MAX_TAP_BYTES)?;
            total_bytes = total_bytes.saturating_add(bytes.len());
            if total_bytes > MAX_TAP_TOTAL_BYTES {
                return Err(WorldModelError::WorkerFault {
                    detail: "Track-A tap outputs exceed the total byte quota".to_owned(),
                });
            }
            let array = NpyArray::decode_npy(&bytes).map_err(|_| WorldModelError::WorkerFault {
                detail: "Track-A worker returned a malformed tap array".to_owned(),
            })?;
            if array.shape.len() > 6
                || array
                    .shape
                    .iter()
                    .any(|&dimension| dimension > 2_147_483_648)
                || array.data.iter().any(|value| !value.is_finite())
            {
                return Err(WorldModelError::WorkerFault {
                    detail: "Track-A worker returned invalid tap dimensions or non-finite values"
                        .to_owned(),
                });
            }
            layers.insert(layer.clone(), array);
        }
        Ok((predictions, layers))
    }
}

struct MaterializedWindow {
    clip_digest: String,
    scope: DatasetScope,
    frames_npy: Vec<u8>,
    padded: bool,
}

impl SubprocessWorldModel {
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
        let t0 = Instant::now();
        let (frames_npy, clip_digest) = clip.prepare(&self.config.window_spec)?;
        self.infer_materialized_window(
            MaterializedWindow {
                clip_digest,
                scope: clip.scope.clone(),
                frames_npy,
                padded: false,
            },
            tap_layers,
            seed,
            t0,
        )
    }

    fn infer_materialized_window(
        &self,
        input: MaterializedWindow,
        tap_layers: &[String],
        seed: u64,
        t0: Instant,
    ) -> Result<(WorldModelOutput, Option<LatentTapBundle>), WorldModelError> {
        validate_tap_layers(tap_layers)?;
        let MaterializedWindow {
            clip_digest,
            scope,
            frames_npy,
            padded,
        } = input;
        let cache_key = LatentCache::compute_inference_key(
            self.config.model_weight_id.as_str(),
            &clip_digest,
            &self.config.window_spec.descriptor(),
            tap_layers,
            seed,
            &self.inference_identity(&scope)?,
        );
        let key_hex = cache_key.to_hex();

        // Check content-addressed LatentCache FIRST (skipping worker spawn on hit!).
        let cached_entry = self
            .cache
            .get(&key_hex, tap_layers)?
            .and_then(
                |(json, bundle)| match parse_ipc_predictions(json.as_bytes()) {
                    Ok(predictions) => Some((predictions, bundle)),
                    Err(_) => {
                        eprintln!("worldmodel cache-corrupt key={key_hex}");
                        None
                    }
                },
            );
        if let Some((cached, bundle)) = cached_entry {
            return Ok((
                WorldModelOutput {
                    model_weight_id: self.config.model_weight_id.clone(),
                    clip_digest_hex: clip_digest,
                    latent_cache_key_hex: key_hex,
                    cache_hit: true,
                    padded_window: padded,
                    speed_mps: Some(cached.speed_mps),
                    collision_risk: Some(cached.collision_risk),
                    ego_path_xy: Vec::new(),
                    candidate_trajectories: Vec::new(),
                    action_cmd: None,
                    wall_ms: t0.elapsed().as_millis() as u64,
                    determinism: WmDeterminism::D2,
                    synthetic_label: cached.synthetic_label,
                },
                if tap_layers.is_empty() {
                    None
                } else {
                    Some(bundle)
                },
            ));
        }

        // Write contiguous frames `.npy` buffer into isolated IPC scratch dir.
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let call_dir = self.config.scratch_dir.join(format!(
            "call-{}-{nonce}-{}-{}",
            std::process::id(),
            NEXT_CALL_ID.fetch_add(1, Ordering::Relaxed),
            &key_hex[..16]
        ));
        fs::create_dir(&call_dir).map_err(|e| WorldModelError::Io {
            context: "create ipc call dir".to_owned(),
            detail: e.to_string(),
        })?;
        let frames_path = call_dir.join("frames.npy");
        fs::write(&frames_path, &frames_npy).map_err(|e| WorldModelError::Io {
            context: "write frames.npy".to_owned(),
            detail: e.to_string(),
        })?;

        let (predictions1, layers1) =
            self.run_worker_once(&frames_path, &call_dir.join("run1"), tap_layers, seed)?;
        let speed1 = predictions1.speed_mps;
        let risk1 = predictions1.collision_risk;

        // Optional D2 determinism repeat check (`FROB-REF-514`).
        if let Some(tol) = self.config.verify_d2_tolerance {
            let (predictions2, layers2) =
                self.run_worker_once(&frames_path, &call_dir.join("run2"), tap_layers, seed)?;
            let speed2 = predictions2.speed_mps;
            let risk2 = predictions2.collision_risk;
            if predictions1.synthetic_label != predictions2.synthetic_label {
                return Err(WorldModelError::DeterminismDrift {
                    max_abs_diff: f64::INFINITY,
                    tolerance: tol,
                });
            }
            if !(speed1.is_finite() && speed2.is_finite() && risk1.is_finite() && risk2.is_finite())
            {
                return Err(WorldModelError::DeterminismDrift {
                    max_abs_diff: f64::INFINITY,
                    tolerance: tol,
                });
            }
            let mut max_diff = (speed1 - speed2).abs().max((risk1 - risk2).abs());
            for (name, arr1) in &layers1 {
                let arr2 = layers2.get(name).ok_or(WorldModelError::DeterminismDrift {
                    max_abs_diff: f64::INFINITY,
                    tolerance: tol,
                })?;
                if arr1.shape != arr2.shape
                    || arr1.dtype != arr2.dtype
                    || arr1.data.len() != arr2.data.len()
                {
                    return Err(WorldModelError::DeterminismDrift {
                        max_abs_diff: f64::INFINITY,
                        tolerance: tol,
                    });
                }
                for (&a, &b) in arr1.data.iter().zip(arr2.data.iter()) {
                    if !a.is_finite() || !b.is_finite() {
                        return Err(WorldModelError::DeterminismDrift {
                            max_abs_diff: f64::INFINITY,
                            tolerance: tol,
                        });
                    }
                    let d = (a - b).abs();
                    if d > max_diff {
                        max_diff = d;
                    }
                }
            }
            if !max_diff.is_finite() || max_diff > tol {
                return Err(WorldModelError::DeterminismDrift {
                    max_abs_diff: max_diff,
                    tolerance: tol,
                });
            }
        }

        let bundle = LatentTapBundle {
            cache_key_hex: key_hex.clone(),
            layers: layers1,
        };
        self.cache
            .put(&key_hex, &predictions1.response_json, &bundle)?;

        Ok((
            WorldModelOutput {
                model_weight_id: self.config.model_weight_id.clone(),
                clip_digest_hex: clip_digest,
                latent_cache_key_hex: key_hex,
                cache_hit: false,
                padded_window: padded,
                speed_mps: Some(speed1),
                collision_risk: Some(risk1),
                ego_path_xy: Vec::new(),
                candidate_trajectories: Vec::new(),
                action_cmd: None,
                wall_ms: t0.elapsed().as_millis() as u64,
                determinism: WmDeterminism::D2,
                synthetic_label: predictions1.synthetic_label,
            },
            if tap_layers.is_empty() {
                None
            } else {
                Some(bundle)
            },
        ))
    }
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
        let t0 = Instant::now();
        let required = self.config.window_spec.num_frames;
        let observed = clip.frames.len();
        // Admission precedes materialize_window: RepeatFirst must not clone a
        // tiny source into an unbounded allocation before the NPY size check.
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
            flat.extend_from_slice(frame);
        }
        let frames = NpyArray::new(vec![window.len(), feat_dim], NpyDtype::F64, flat)?;
        self.infer_materialized_window(
            MaterializedWindow {
                clip_digest: clip.clip_digest_hex(),
                scope: clip.scope.clone(),
                frames_npy: encode_prepared_tensor(&frames)?,
                padded,
            },
            tap_layers,
            seed,
            t0,
        )
    }
}

fn parse_ipc_predictions(json_bytes: &[u8]) -> Result<IpcPredictions, WorldModelError> {
    let admitted =
        admit(json_bytes, &Limits::default()).map_err(|e| WorldModelError::WorkerFault {
            detail: format!("malformed frob.wm.ipc/1 JSON response: {e}"),
        })?;
    let root = admitted.value();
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
            Some("nexar-hf") => false,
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
    Ok(IpcPredictions {
        speed_mps,
        collision_risk,
        synthetic_label,
        response_json: std::str::from_utf8(json_bytes)
            .expect("admitted JSON is UTF-8")
            .to_owned(),
    })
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

#[cfg(unix)]
fn write_before_deadline(
    stream: &mut UnixStream,
    mut bytes: &[u8],
    deadline: Instant,
) -> io::Result<()> {
    while !bytes.is_empty() {
        stream.set_write_timeout(Some(deadline_remaining(deadline)?))?;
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
                    stream.set_read_timeout(Some(deadline_remaining(deadline)?))?;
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
        assert_eq!(parse_ipc_predictions(&stdout[4..]).unwrap().speed_mps, 1.25);
        let pid = fs::read_to_string(pid_file)
            .unwrap()
            .parse::<u32>()
            .unwrap();
        assert_worker_process_terminated(pid);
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
        let parsed = parse_ipc_predictions(&raw).unwrap();
        assert!(parsed.synthetic_label);
        assert_eq!(parsed.speed_mps.to_bits(), 1.2345678901234567_f64.to_bits());
        assert_eq!(parsed.response_json.as_bytes(), raw);
        let cached = parse_ipc_predictions(parsed.response_json.as_bytes()).unwrap();
        assert_eq!(cached.speed_mps.to_bits(), parsed.speed_mps.to_bits());
        assert_eq!(
            cached.collision_risk.to_bits(),
            parsed.collision_risk.to_bits()
        );
        assert!(cached.synthetic_label);
        assert!(
            !parse_ipc_predictions(&response("nexar-hf", 1.0))
                .unwrap()
                .synthetic_label
        );

        // Older fixture workers have no model claim. They remain explicitly synthetic.
        let legacy = br#"{"schema":"frob.wm.ipc/1","speed_mps":1,"collision_risk":0}"#;
        assert!(parse_ipc_predictions(legacy).unwrap().synthetic_label);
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
                parse_ipc_predictions(malformed.as_bytes()).unwrap_err().refusal_code(),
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
}
