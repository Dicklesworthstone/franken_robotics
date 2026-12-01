//! Two-Track World Model Airlock (`UWM-01`, `ADR-WM-01`):
//! - `WorldModelBackend` pure-Rust trait.
//! - `SyntheticMockWorldModel`: deterministic in-process backend explicitly tagged `synthetic`.
//! - `SubprocessWorldModel`: hermetic out-of-process Track-A worker communicating over
//!   length-prefixed canonical JSON (`frob.wm.ipc/1`) + `.npy` buffers in an isolated scratch dir,
//!   with hard wall-time watchdog (`FROB-REF-513`), D2 repeat determinism check (`FROB-REF-514`),
//!   frame-window guard (`FROB-REF-515`), and `LatentCache` hit skipping worker re-invocation.
//!
//! Determinism D0 (synthetic) / D2 (Track-A subprocess); zero `unsafe`.

use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use frob_core::canon::CanonWriter;
use frob_core::json::{Limits, admit};
use frob_weights::{WeightId, domain_hash_hex};

use crate::WorldModelError;
use crate::license::DatasetScope;
use crate::npy::{LatentCache, LatentTapBundle, NpyArray, NpyDtype};

/// Maximum `frob.wm.ipc/1` JSON frame payload size (`16 MiB`, bounded hostile-input guard).
pub const MAX_IPC_FRAME_BYTES: usize = 16 * 1024 * 1024;
/// Maximum `.npy` tap file size read back from a Track-A worker (`256 MiB`, `FROB-REF-513`).
pub const MAX_WORKER_TAP_NPY_BYTES: usize = 256 * 1024 * 1024;
const MAX_WORKER_STDERR_BYTES: usize = 1024 * 1024;
const MAX_JSON_INT53: u64 = 9_007_199_254_740_991;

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
        let (window, padded) = clip.materialize_window(&self.spec)?;
        let clip_digest = clip.clip_digest_hex();
        let cache_key = LatentCache::compute_key(
            self.weight_id.as_str(),
            &clip_digest,
            &self.spec.descriptor(),
            tap_layers,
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

    fn run_worker_once(
        &self,
        frames_npy_path: &Path,
        out_dir: &Path,
        tap_layers: &[String],
        seed: u64,
    ) -> Result<(f64, f64, BTreeMap<String, NpyArray>), WorldModelError> {
        for layer in tap_layers {
            if layer.is_empty()
                || layer.contains("..")
                || layer.contains('\\')
                || layer.contains('\0')
            {
                return Err(WorldModelError::WorkerFault {
                    detail: format!("invalid tap_layer name `{layer}`"),
                });
            }
        }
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
        let mut child = cmd
            .args(&self.config.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| WorldModelError::WorkerFault {
                detail: format!(
                    "failed to spawn Track-A worker `{}`: {e}",
                    self.config.program
                ),
            })?;

        // Drain stdout and stderr concurrently with bounded caps so large worker outputs
        // never deadlock on full OS pipe buffers and hostile frames cannot exhaust RAM.
        let stdout_pipe = child.stdout.take();
        let stderr_pipe = child.stderr.take();
        let stdout_handle = std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(out) = stdout_pipe {
                let _ = out
                    .take((MAX_IPC_FRAME_BYTES + 4 + 1) as u64)
                    .read_to_end(&mut buf);
            }
            buf
        });
        let stderr_handle = std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(err) = stderr_pipe {
                let _ = err
                    .take(MAX_WORKER_STDERR_BYTES as u64)
                    .read_to_end(&mut buf);
            }
            buf
        });

        // Send length-prefixed canonical JSON frame (`[u32 LE][UTF-8]`).
        if let Some(mut stdin) = child.stdin.take() {
            let len_bytes = (req_bytes.len() as u32).to_le_bytes();
            let write_res = stdin
                .write_all(&len_bytes)
                .and_then(|()| stdin.write_all(req_bytes));
            drop(stdin);
            if let Err(e) = write_res {
                let _ = child.kill();
                let _ = child.wait();
                let _ = stdout_handle.join();
                let _ = stderr_handle.join();
                return Err(WorldModelError::WorkerFault {
                    detail: format!("failed writing frob.wm.ipc/1 request: {e}"),
                });
            }
        }

        // Enforce E0 wall-time watchdog (`AGENTS.md` Rule 4, `FROB-REF-513`).
        let deadline =
            Instant::now() + Duration::from_millis(self.config.watchdog_timeout_ms.max(50));
        let status = loop {
            match child.try_wait() {
                Ok(Some(st)) => break st,
                Ok(None) => {
                    if Instant::now() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        let _ = stdout_handle.join();
                        let _ = stderr_handle.join();
                        return Err(WorldModelError::WorkerFault {
                            detail: format!(
                                "Track-A worker exceeded watchdog timeout ({} ms) and was killed",
                                self.config.watchdog_timeout_ms
                            ),
                        });
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(e) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = stdout_handle.join();
                    let _ = stderr_handle.join();
                    return Err(WorldModelError::WorkerFault {
                        detail: format!("worker try_wait failed: {e}"),
                    });
                }
            }
        };

        let stdout_buf = stdout_handle.join().unwrap_or_default();
        let stderr_buf = stderr_handle.join().unwrap_or_default();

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
        let (speed_mps, collision_risk) = parse_ipc_speed_and_risk(resp_bytes)?;

        let layers = read_worker_tap_layers(out_dir, tap_layers)?;
        Ok((speed_mps, collision_risk, layers))
    }
}

/// Bounded, symlink-safe `.npy` tap layer reader for Track-A subprocess output (`FROB-REF-513`).
fn read_worker_tap_layers(
    out_dir: &Path,
    tap_layers: &[String],
) -> Result<BTreeMap<String, NpyArray>, WorldModelError> {
    let mut seen_fnames: BTreeMap<String, String> = BTreeMap::new();
    let mut layers = BTreeMap::new();
    for layer in tap_layers {
        if layer.is_empty()
            || layer.contains('\0')
            || layer.contains('\\')
            || layer
                .split('/')
                .any(|seg| seg.is_empty() || seg == "." || seg == "..")
        {
            return Err(WorldModelError::WorkerFault {
                detail: format!("invalid tap layer name `{layer}`"),
            });
        }
        let fname = format!("{}.npy", layer.replace('/', "_"));
        if let Some(prev) = seen_fnames.insert(fname.clone(), layer.clone())
            && prev != *layer
        {
            return Err(WorldModelError::WorkerFault {
                detail: format!(
                    "tap layers `{prev}` and `{layer}` collide on worker file `{fname}`"
                ),
            });
        }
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
        let arr = NpyArray::decode_npy(&bytes).map_err(|e| WorldModelError::WorkerFault {
            detail: format!("Track-A worker emitted malformed `.npy` tap `{fname}`: {e}"),
        })?;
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
        let t0 = Instant::now();
        let (window, padded) = clip.materialize_window(&self.config.window_spec)?;
        let clip_digest = clip.clip_digest_hex();
        let cache_key = LatentCache::compute_key(
            self.config.model_weight_id.as_str(),
            &clip_digest,
            &self.config.window_spec.descriptor(),
            tap_layers,
        );
        let key_hex = cache_key.to_hex();

        // Check content-addressed LatentCache FIRST (skipping worker spawn on hit!).
        if let Some((cached_json, bundle)) = self.cache.get(&key_hex, tap_layers)? {
            let (speed, risk) = parse_ipc_speed_and_risk(cached_json.as_bytes())?;
            return Ok((
                WorldModelOutput {
                    model_weight_id: self.config.model_weight_id.clone(),
                    clip_digest_hex: clip_digest,
                    latent_cache_key_hex: key_hex,
                    cache_hit: true,
                    padded_window: padded,
                    speed_mps: Some(speed),
                    collision_risk: Some(risk),
                    ego_path_xy: Vec::new(),
                    candidate_trajectories: Vec::new(),
                    action_cmd: None,
                    wall_ms: t0.elapsed().as_millis() as u64,
                    determinism: WmDeterminism::D2,
                    synthetic_label: false,
                },
                if tap_layers.is_empty() {
                    None
                } else {
                    Some(bundle)
                },
            ));
        }

        // Write contiguous frames `.npy` buffer into isolated IPC scratch dir.
        let call_dir = self
            .config
            .scratch_dir
            .join(format!("call-{}", &key_hex[..16]));
        fs::create_dir_all(&call_dir).map_err(|e| WorldModelError::Io {
            context: "create ipc call dir".to_owned(),
            detail: e.to_string(),
        })?;
        let feat_dim = window[0].len();
        let total_elems =
            window
                .len()
                .checked_mul(feat_dim)
                .ok_or_else(|| WorldModelError::ManifestCorrupt {
                    detail: "window frame buffer element count overflow".to_owned(),
                })?;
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
        let frames_path = call_dir.join("frames.npy");
        fs::write(&frames_path, frames_arr.encode_npy()?).map_err(|e| WorldModelError::Io {
            context: "write frames.npy".to_owned(),
            detail: e.to_string(),
        })?;

        let (speed1, risk1, layers1) =
            self.run_worker_once(&frames_path, &call_dir.join("run1"), tap_layers, seed)?;

        // Optional D2 determinism repeat check (`FROB-REF-514`).
        if let Some(tol) = self.config.verify_d2_tolerance {
            if !tol.is_finite() || tol < 0.0 {
                return Err(WorldModelError::DeterminismDrift {
                    max_abs_diff: f64::INFINITY,
                    tolerance: tol,
                });
            }
            let (speed2, risk2, layers2) =
                self.run_worker_once(&frames_path, &call_dir.join("run2"), tap_layers, seed)?;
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
                if arr1.data.len() != arr2.data.len() {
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
        let clean_risk = if risk1 == 0.0 { 0.0 } else { risk1 };
        let clean_speed = if speed1 == 0.0 { 0.0 } else { speed1 };
        let meta_json =
            format!(r#"{{"collision_risk":{clean_risk:.9},"speed_mps":{clean_speed:.9}}}"#);
        self.cache.put(&key_hex, &meta_json, &bundle)?;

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
                synthetic_label: false,
            },
            if tap_layers.is_empty() {
                None
            } else {
                Some(bundle)
            },
        ))
    }
}

fn parse_ipc_speed_and_risk(json_bytes: &[u8]) -> Result<(f64, f64), WorldModelError> {
    let admitted =
        admit(json_bytes, &Limits::default()).map_err(|e| WorldModelError::WorkerFault {
            detail: format!("malformed frob.wm.ipc/1 JSON response: {e}"),
        })?;
    let root = admitted.value();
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
    Ok((speed_mps, collision_risk))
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
}
