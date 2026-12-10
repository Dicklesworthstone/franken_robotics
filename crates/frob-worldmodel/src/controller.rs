//! World-model controller, manifest-sized rolling frame ring buffer, bounded residual rollout
//! behind a kinematic safety shield, and open-loop `dream_vs_referee` trust horizon (`UWM-03`, `UWM-10`).
//!
//! Pure safe Rust (`#![forbid(unsafe_code)]`), deterministic (D0/D2). No hardcoded window length
//! — ring capacity comes strictly from `FrameWindowSpec::num_frames`.

use std::fmt;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use frob_core::canon::CanonWriter;
use frob_core::json::{Limits, admit};
use frob_weights::domain_hash_hex;
use frob_weights::xray::DenseLayer;

use crate::WorldModelError;
use crate::backend::{
    CandidateTrajectory, FrameWindowInput, FrameWindowSpec, PadPolicy, VehicleActionCmd,
    WorldModelBackend,
};
use crate::license::DatasetScope;
use crate::physics_audit::{
    PhysicsLawfulnessScore, STANDARD_GRAVITY_MPS2, TrajectoryPoint, VehicleKinematics,
    audit_trajectory,
};

/// Maximum closed-loop rollout horizon admitted in a single `run_rollout` call (`UWM-10`),
/// preventing unbounded memory/CPU consumption on arbitrary `u64` tick counts.
pub const MAX_ROLLOUT_TICKS: u64 = 1_000_000;

/// Manifest-sized rolling frame ring buffer with deterministic save/load replay identity (`UWM-03`).
#[derive(Debug, Clone, PartialEq)]
pub struct FrameRingBuffer {
    pub spec: FrameWindowSpec,
    pub frame_stride: usize,
    frames: Vec<Vec<f64>>,
    pub tick_counter: u64,
    pub episode_id: u64,
}

impl FrameRingBuffer {
    pub fn new(spec: FrameWindowSpec, frame_stride: usize) -> Result<Self, WorldModelError> {
        if spec.num_frames == 0 || frame_stride == 0 || spec.fps_num == 0 || spec.fps_den == 0 {
            return Err(WorldModelError::ManifestCorrupt {
                detail:
                    "FrameWindowSpec num_frames, fps_num, fps_den, and frame_stride must be > 0"
                        .to_owned(),
            });
        }
        if spec.num_frames.checked_mul(frame_stride).is_none() {
            return Err(WorldModelError::ManifestCorrupt {
                detail: "FrameRingBuffer capacity num_frames * frame_stride overflows usize"
                    .to_owned(),
            });
        }
        Ok(Self {
            spec,
            frame_stride,
            frames: Vec::new(),
            tick_counter: 0,
            episode_id: 0,
        })
    }

    /// Push one finite frame feature vector, keeping at most `num_frames * frame_stride` history.
    pub fn push_frame(&mut self, frame: Vec<f64>) -> Result<(), WorldModelError> {
        if frame.is_empty() || frame.iter().any(|v| !v.is_finite()) {
            return Err(WorldModelError::WorkerFault {
                detail: "frame must be non-empty and finite".to_owned(),
            });
        }
        if let Some(first) = self.frames.first()
            && first.len() != frame.len()
        {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "frame width mismatch: expected {}, got {}",
                    first.len(),
                    frame.len()
                ),
            });
        }
        let max_keep = self
            .spec
            .num_frames
            .saturating_mul(self.frame_stride)
            .max(self.spec.num_frames);
        self.frames.push(frame);
        if self.frames.len() > max_keep {
            let drop_n = self.frames.len() - max_keep;
            self.frames.drain(0..drop_n);
        }
        self.tick_counter += 1;
        Ok(())
    }

    /// Clear all episode history cleanly so ring buffer state never leaks across episodes.
    pub fn reset_episode(&mut self) {
        self.frames.clear();
        self.tick_counter = 0;
        self.episode_id += 1;
    }

    /// Extract a strided window of exact length `spec.num_frames`, enforcing `FROB-REF-515`
    /// unless `spec.pad_policy == PadPolicy::RepeatFirst`.
    pub fn extract_window(&self) -> Result<Vec<Vec<f64>>, WorldModelError> {
        let req = self.spec.num_frames;
        let stride = self.frame_stride;
        let mut sampled: Vec<Vec<f64>> = self
            .frames
            .iter()
            .rev()
            .step_by(stride)
            .take(req)
            .cloned()
            .collect();
        sampled.reverse();

        if sampled.len() < req {
            match self.spec.pad_policy {
                PadPolicy::RefuseShort => {
                    return Err(WorldModelError::FrameWindowShort {
                        observed: sampled.len(),
                        required: req,
                        detail: "ring buffer shorter than manifest window without repeat-first pad policy"
                            .to_owned(),
                    });
                }
                PadPolicy::RepeatFirst => {
                    let Some(first) = sampled.first().cloned() else {
                        return Err(WorldModelError::FrameWindowShort {
                            observed: 0,
                            required: req,
                            detail: "ring buffer is completely empty".to_owned(),
                        });
                    };
                    let mut padded = vec![first; req - sampled.len()];
                    padded.extend(sampled);
                    return Ok(padded);
                }
            }
        }
        Ok(sampled)
    }

    /// Deterministic binary checkpoint serialization capturing full ring history + counters.
    #[must_use]
    pub fn save_state(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"FRBRING1");
        out.extend_from_slice(&(self.spec.num_frames as u64).to_le_bytes());
        out.extend_from_slice(&(self.frame_stride as u64).to_le_bytes());
        out.extend_from_slice(&self.spec.fps_num.to_le_bytes());
        out.extend_from_slice(&self.spec.fps_den.to_le_bytes());
        out.extend_from_slice(&self.spec.width.to_le_bytes());
        out.extend_from_slice(&self.spec.height.to_le_bytes());
        out.push(match self.spec.pad_policy {
            PadPolicy::RefuseShort => 0,
            PadPolicy::RepeatFirst => 1,
        });
        out.extend_from_slice(&self.tick_counter.to_le_bytes());
        out.extend_from_slice(&self.episode_id.to_le_bytes());
        out.extend_from_slice(&(self.frames.len() as u64).to_le_bytes());
        let width = self.frames.first().map_or(0, Vec::len);
        out.extend_from_slice(&(width as u64).to_le_bytes());
        for frame in &self.frames {
            for &v in frame {
                out.extend_from_slice(&v.to_bits().to_le_bytes());
            }
        }
        out
    }

    /// Restore a `FrameRingBuffer` from `save_state()` bytes with exact replay identity.
    pub fn load_state(bytes: &[u8]) -> Result<Self, WorldModelError> {
        let header_len = 8 + 8 + 8 + 4 * 4 + 1 + 8 * 4;
        if bytes.len() < header_len || &bytes[0..8] != b"FRBRING1" {
            return Err(WorldModelError::ManifestCorrupt {
                detail: "invalid FrameRingBuffer checkpoint magic/length".to_owned(),
            });
        }
        let read_u64 = |off: usize| -> u64 {
            u64::from_le_bytes(bytes[off..off + 8].try_into().expect("8 bytes"))
        };
        let read_u32 = |off: usize| -> u32 {
            u32::from_le_bytes(bytes[off..off + 4].try_into().expect("4 bytes"))
        };
        let num_frames =
            usize::try_from(read_u64(8)).map_err(|_| WorldModelError::ManifestCorrupt {
                detail: "ring buffer checkpoint num_frames overflow".to_owned(),
            })?;
        let frame_stride =
            usize::try_from(read_u64(16)).map_err(|_| WorldModelError::ManifestCorrupt {
                detail: "ring buffer checkpoint frame_stride overflow".to_owned(),
            })?;
        let fps_num = read_u32(24);
        let fps_den = read_u32(28);
        let width_px = read_u32(32);
        let height_px = read_u32(36);
        let pad_policy = match bytes[40] {
            0 => PadPolicy::RefuseShort,
            1 => PadPolicy::RepeatFirst,
            other => {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: format!("invalid pad_policy byte {other}"),
                });
            }
        };
        let tick_counter = read_u64(41);
        let episode_id = read_u64(49);
        let stored_frames =
            usize::try_from(read_u64(57)).map_err(|_| WorldModelError::ManifestCorrupt {
                detail: "ring buffer checkpoint stored_frames overflow".to_owned(),
            })?;
        let feat_width =
            usize::try_from(read_u64(65)).map_err(|_| WorldModelError::ManifestCorrupt {
                detail: "ring buffer checkpoint feat_width overflow".to_owned(),
            })?;
        let mut rb = Self::new(
            FrameWindowSpec {
                num_frames,
                fps_num,
                fps_den,
                width: width_px,
                height: height_px,
                pad_policy,
            },
            frame_stride,
        )?;
        let max_keep = rb
            .spec
            .num_frames
            .saturating_mul(rb.frame_stride)
            .max(rb.spec.num_frames);
        if stored_frames > max_keep {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "ring buffer checkpoint has {stored_frames} frames exceeding capacity {max_keep}"
                ),
            });
        }
        if (stored_frames > 0 && feat_width == 0) || (stored_frames == 0 && feat_width > 0) {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "inconsistent ring buffer frame geometry: stored_frames={stored_frames}, feat_width={feat_width}"
                ),
            });
        }
        let mut cursor = header_len;
        let needed = stored_frames
            .checked_mul(feat_width)
            .and_then(|n| n.checked_mul(8))
            .ok_or_else(|| WorldModelError::ManifestCorrupt {
                detail: "ring buffer checkpoint size overflow".to_owned(),
            })?;
        let expected_len =
            cursor
                .checked_add(needed)
                .ok_or_else(|| WorldModelError::ManifestCorrupt {
                    detail: "ring buffer checkpoint total byte length overflow".to_owned(),
                })?;
        if bytes.len() != expected_len {
            return Err(WorldModelError::ManifestCorrupt {
                detail: "ring buffer checkpoint payload truncated or trailing bytes".to_owned(),
            });
        }
        let mut frames = Vec::with_capacity(stored_frames);
        for _ in 0..stored_frames {
            let mut row = Vec::with_capacity(feat_width);
            for _ in 0..feat_width {
                let v = f64::from_bits(read_u64(cursor));
                cursor += 8;
                if !v.is_finite() {
                    return Err(WorldModelError::ManifestCorrupt {
                        detail: "non-finite float in ring buffer checkpoint".to_owned(),
                    });
                }
                row.push(v);
            }
            frames.push(row);
        }
        rb.frames = frames;
        rb.tick_counter = tick_counter;
        rb.episode_id = episode_id;
        Ok(rb)
    }
}

/// Action-space bounds and safety shield limits for residual closed-loop rollout (`UWM-10`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShieldLimits {
    pub max_abs_steer_rad: f64,
    pub max_residual_steer_rad: f64,
    pub max_throttle: f64,
    pub max_brake: f64,
}

impl Default for ShieldLimits {
    fn default() -> Self {
        Self {
            max_abs_steer_rad: 0.45,
            max_residual_steer_rad: 0.15,
            max_throttle: 1.0,
            max_brake: 1.0,
        }
    }
}

/// Bounded residual visual-control head over a frozen world-model representation behind a hard
/// kinematic safety shield (`UWM-03` / `UWM-10`).
pub struct WorldModelController {
    pub model_id: String,
    pub head_weight_id: String,
    pub layer_tag: String,
    pub ring: FrameRingBuffer,
    pub head: DenseLayer,
    pub shield: ShieldLimits,
    pub shield_interventions: u64,
    backend: Option<Arc<dyn WorldModelBackend>>,
    tap_layers: Vec<String>,
    seed: u64,
}

impl fmt::Debug for WorldModelController {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WorldModelController")
            .field("model_id", &self.model_id)
            .field("head_weight_id", &self.head_weight_id)
            .field("layer_tag", &self.layer_tag)
            .field("ring", &self.ring)
            .field("head", &self.head)
            .field("shield", &self.shield)
            .field("shield_interventions", &self.shield_interventions)
            .field(
                "backend_id",
                &self.backend.as_ref().map(|b| b.backend_id().to_owned()),
            )
            .field("tap_layers", &self.tap_layers)
            .field("seed", &self.seed)
            .finish()
    }
}

impl Clone for WorldModelController {
    fn clone(&self) -> Self {
        Self {
            model_id: self.model_id.clone(),
            head_weight_id: self.head_weight_id.clone(),
            layer_tag: self.layer_tag.clone(),
            ring: self.ring.clone(),
            head: self.head.clone(),
            shield: self.shield,
            shield_interventions: self.shield_interventions,
            backend: self.backend.clone(),
            tap_layers: self.tap_layers.clone(),
            seed: self.seed,
        }
    }
}

impl PartialEq for WorldModelController {
    fn eq(&self, other: &Self) -> bool {
        self.model_id == other.model_id
            && self.head_weight_id == other.head_weight_id
            && self.layer_tag == other.layer_tag
            && self.ring == other.ring
            && self.head == other.head
            && self.shield == other.shield
            && self.shield_interventions == other.shield_interventions
            && self.backend.as_ref().map(|b| b.backend_id())
                == other.backend.as_ref().map(|b| b.backend_id())
            && self.tap_layers == other.tap_layers
            && self.seed == other.seed
    }
}

/// One rollout tick output with explicit safety-shield flag.
#[derive(Debug, Clone, PartialEq)]
pub struct ControllerTickOutput {
    pub tick: u64,
    pub command: VehicleActionCmd,
    pub shield_intervened: bool,
}

/// Summary of a deterministic closed-loop bounded-residual rollout (`wm.rollout`).
#[derive(Debug, Clone, PartialEq)]
pub struct RolloutReport {
    pub controller_id: String,
    pub model_id: String,
    pub head_weight_id: String,
    pub ticks_completed: u64,
    pub shield_interventions: u64,
    pub command_stream_digest: String,
    pub final_speed_mps: f64,
    pub execution_authorized: bool,
    pub hardware_safety_signoff: bool,
    pub sim_to_real_certified: bool,
}

impl WorldModelController {
    pub fn new(
        model_id: String,
        head_weight_id: String,
        spec: FrameWindowSpec,
        frame_stride: usize,
        head: DenseLayer,
        shield: ShieldLimits,
    ) -> Result<Self, WorldModelError> {
        if head.weight.rows < 3 || head.weight.cols == 0 || head.bias.len() != head.weight.rows {
            return Err(WorldModelError::ManifestCorrupt {
                detail: "Ackermann action head must have >= 3 output rows, >= 1 input col, and matching bias length"
                    .to_owned(),
            });
        }
        if head.weight.data.iter().any(|v| !v.is_finite())
            || head.bias.iter().any(|v| !v.is_finite())
        {
            return Err(WorldModelError::ManifestCorrupt {
                detail: "Ackermann action head weights and bias must be finite".to_owned(),
            });
        }
        if !(shield.max_abs_steer_rad.is_finite()
            && shield.max_abs_steer_rad >= 0.0
            && shield.max_abs_steer_rad < std::f64::consts::FRAC_PI_2
            && shield.max_residual_steer_rad.is_finite()
            && shield.max_residual_steer_rad >= 0.0
            && shield.max_throttle.is_finite()
            && shield.max_throttle >= 0.0
            && shield.max_brake.is_finite()
            && shield.max_brake >= 0.0)
        {
            return Err(WorldModelError::ManifestCorrupt {
                detail:
                    "ShieldLimits bounds must all be finite, >= 0, and max_abs_steer_rad < pi/2"
                        .to_owned(),
            });
        }
        Ok(Self {
            model_id,
            head_weight_id,
            layer_tag: "policy".to_owned(),
            ring: FrameRingBuffer::new(spec, frame_stride)?,
            head,
            shield,
            shield_interventions: 0,
            backend: None,
            tap_layers: Vec::new(),
            seed: 0,
        })
    }

    /// Attach a real `WorldModelBackend` (`SubprocessWorldModel` or `SyntheticMockWorldModel`)
    /// so each `step` / `run_rollout` tick runs live world-model window inference before the
    /// residual action head and kinematic safety shield.
    #[must_use]
    pub fn with_backend(
        mut self,
        backend: Arc<dyn WorldModelBackend>,
        tap_layers: Vec<String>,
        seed: u64,
    ) -> Self {
        self.backend = Some(backend);
        self.tap_layers = tap_layers;
        self.seed = seed;
        self
    }

    #[must_use]
    pub fn controller_id(&self) -> String {
        let preimage = format!(
            "{}|{}|{}|{}|{}/{}",
            self.model_id,
            self.head_weight_id,
            self.ring.spec.num_frames,
            self.ring.frame_stride,
            self.ring.spec.fps_num,
            self.ring.spec.fps_den
        );
        format!(
            "ctrl:{}",
            domain_hash_hex("frob.wm.controller/1", preimage.as_bytes())
        )
    }

    /// Observe one frame, form a deterministic pooled latent feature matching `head.weight.cols`,
    /// apply bounded residual over `baseline`, and enforce the kinematic safety shield.
    pub fn step(
        &mut self,
        frame: Vec<f64>,
        baseline: VehicleActionCmd,
    ) -> Result<ControllerTickOutput, WorldModelError> {
        self.step_with_optional_rgb(frame, None, baseline)
    }

    fn step_with_optional_rgb(
        &mut self,
        frame: Vec<f64>,
        rgb_window_opt: Option<(u32, u32, &[Vec<u8>])>,
        baseline: VehicleActionCmd,
    ) -> Result<ControllerTickOutput, WorldModelError> {
        if !(baseline.steer_rad.is_finite()
            && baseline.throttle.is_finite()
            && baseline.brake.is_finite())
        {
            return Err(WorldModelError::WorkerFault {
                detail: "baseline VehicleActionCmd must have finite steer, throttle, and brake"
                    .to_owned(),
            });
        }
        self.ring.push_frame(frame)?;
        let window = self.ring.extract_window()?;
        let dim = self.head.weight.cols;
        let pooled = if let Some(ref backend) = self.backend {
            let clip_id = format!("rollout-tick-{}", self.ring.tick_counter);
            let (wm_out, taps_opt) = if let Some((w, h, rgb_frames)) = rgb_window_opt {
                backend.infer_rgb_window(
                    &clip_id,
                    &DatasetScope::Synthetic,
                    rgb_frames,
                    w,
                    h,
                    &self.tap_layers,
                    self.seed,
                )?
            } else {
                let clip_in = FrameWindowInput {
                    clip_id,
                    scope: DatasetScope::Synthetic,
                    frames: window.clone(),
                    fps_num: self.ring.spec.fps_num,
                    fps_den: self.ring.spec.fps_den,
                };
                backend.infer_window(&clip_in, &self.tap_layers, self.seed)?
            };
            pool_backend_features(&wm_out, taps_opt.as_ref(), &window, dim)
        } else {
            pool_window_features(&window, dim)
        };
        let raw_residual =
            self.head
                .forward(&pooled)
                .map_err(|e| WorldModelError::WorkerFault {
                    detail: format!("action head forward failed: {e}"),
                })?;
        if raw_residual.len() < 3 || raw_residual[..3].iter().any(|v| !v.is_finite()) {
            return Err(WorldModelError::WorkerFault {
                detail: "action head returned fewer than 3 finite residual outputs".to_owned(),
            });
        }

        let mut intervened = false;
        let raw_res_steer = raw_residual[0];
        let clamped_res_steer = raw_res_steer.clamp(
            -self.shield.max_residual_steer_rad,
            self.shield.max_residual_steer_rad,
        );
        if (clamped_res_steer - raw_res_steer).abs() > 1e-12 {
            intervened = true;
        }
        let proposed_steer = baseline.steer_rad + clamped_res_steer;
        let steer = proposed_steer.clamp(
            -self.shield.max_abs_steer_rad,
            self.shield.max_abs_steer_rad,
        );
        if (steer - proposed_steer).abs() > 1e-12 {
            intervened = true;
        }

        let proposed_throttle = baseline.throttle + 0.25 * raw_residual[1].tanh();
        let throttle = proposed_throttle.clamp(0.0, self.shield.max_throttle);
        if (throttle - proposed_throttle).abs() > 1e-12 {
            intervened = true;
        }
        let proposed_brake = baseline.brake + 0.25 * raw_residual[2].tanh();
        let brake = proposed_brake.clamp(0.0, self.shield.max_brake);
        if (brake - proposed_brake).abs() > 1e-12 {
            intervened = true;
        }
        if intervened {
            self.shield_interventions += 1;
        }

        Ok(ControllerTickOutput {
            tick: self.ring.tick_counter,
            command: VehicleActionCmd {
                steer_rad: steer,
                throttle,
                brake,
            },
            shield_intervened: intervened,
        })
    }

    /// Run a deterministic closed-loop kinematic rollout for `ticks` steps behind the safety shield.
    pub fn run_rollout(
        &mut self,
        ticks: u64,
        seed: u64,
        dt_s: f64,
    ) -> Result<RolloutReport, WorldModelError> {
        if ticks == 0 || ticks > MAX_ROLLOUT_TICKS || !dt_s.is_finite() || dt_s <= 0.0 {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "rollout ticks must be in 1..={MAX_ROLLOUT_TICKS} and dt_s finite > 0"
                ),
            });
        }
        let dim = self.head.weight.cols;
        let mut speed = 10.0_f64;
        let mut yaw = 0.0_f64;
        let mut cmd_stream = Vec::new();
        for t in 0..ticks {
            let phase = (t as f64) * dt_s + ((seed % 1000) as f64) * 1e-3;
            let frame: Vec<f64> = (0..dim)
                .map(|j| ((phase * (j as f64 + 1.0) * 0.37).sin()) * 0.5 + speed * 0.05)
                .collect();
            let baseline = VehicleActionCmd {
                steer_rad: -0.1 * yaw,
                throttle: if speed < 12.0 { 0.2 } else { 0.0 },
                brake: if speed > 15.0 { 0.3 } else { 0.0 },
            };
            let out = self.step(frame, baseline)?;
            let accel = 3.0 * out.command.throttle - 6.0 * out.command.brake;
            speed = (speed + accel * dt_s).clamp(0.0, 35.0);
            yaw += (speed / 2.75) * out.command.steer_rad.tan() * dt_s;
            if !yaw.is_finite() {
                return Err(WorldModelError::WorkerFault {
                    detail: "rollout kinematics yaw overflowed finite range".to_owned(),
                });
            }
            cmd_stream.extend_from_slice(&out.command.steer_rad.to_bits().to_le_bytes());
            cmd_stream.extend_from_slice(&out.command.throttle.to_bits().to_le_bytes());
            cmd_stream.extend_from_slice(&out.command.brake.to_bits().to_le_bytes());
        }
        let digest = domain_hash_hex("frob.wm.rollout_stream/1", &cmd_stream);
        Ok(RolloutReport {
            controller_id: self.controller_id(),
            model_id: self.model_id.clone(),
            head_weight_id: self.head_weight_id.clone(),
            ticks_completed: ticks,
            shield_interventions: self.shield_interventions,
            command_stream_digest: digest,
            final_speed_mps: speed,
            execution_authorized: false,
            hardware_safety_signoff: false,
            sim_to_real_certified: false,
        })
    }

    /// Execute a real closed-loop rollout against a stateful [`GymEnvironment`] plant,
    /// feeding each tick's environment observation through the attached world model (if any),
    /// residual action head, and kinematic safety shield before stepping the plant and auditing
    /// the resulting physical trajectory via [`audit_trajectory`].
    pub fn run_gym_rollout(
        &mut self,
        env: &mut dyn GymEnvironment,
        kinematics: &VehicleKinematics,
        mu: f64,
        ticks: u64,
        dt_s: f64,
    ) -> Result<GymRolloutReport, WorldModelError> {
        if ticks == 0 || ticks > MAX_ROLLOUT_TICKS {
            return Err(WorldModelError::WorkerFault {
                detail: format!(
                    "rollout ticks {ticks} outside admitted range 1..={MAX_ROLLOUT_TICKS}"
                ),
            });
        }
        if !dt_s.is_finite() || dt_s <= 0.0 || dt_s > 1.0 {
            return Err(WorldModelError::WorkerFault {
                detail: "rollout dt_s must be finite and in (0, 1] seconds".to_owned(),
            });
        }

        let feat_dim = self.head.weight.cols;
        let initial_pose = env.pose();
        let mut poses = Vec::with_capacity(ticks as usize + 1);
        let mut trajectory = Vec::with_capacity(ticks as usize + 1);
        poses.push(initial_pose);
        trajectory.push(TrajectoryPoint {
            x_m: initial_pose.x_m,
            y_m: initial_pose.y_m,
            t_s: initial_pose.t_s,
        });

        let mut cmd_stream = Vec::with_capacity((ticks as usize).saturating_mul(24));
        let mut max_abs_lateral_error_m = initial_pose.y_m.abs();
        let mut collision_occurred = env.has_collided();
        let mut min_clearance_m = f64::INFINITY;
        let mut rgb_ring: Vec<Vec<u8>> = Vec::with_capacity(self.ring.spec.num_frames);

        for _ in 0..ticks {
            let frame = env.observe(feat_dim)?;
            let baseline = env.baseline_command();
            let rgb_win_dims = if let Some((w, h, rgb)) = env.last_rgb_frame() {
                if rgb_ring.len() >= self.ring.spec.num_frames {
                    rgb_ring.remove(0);
                }
                rgb_ring.push(rgb.to_vec());
                Some((w, h))
            } else {
                None
            };
            let out = self.step_with_optional_rgb(
                frame,
                rgb_win_dims.map(|(w, h)| (w, h, rgb_ring.as_slice())),
                baseline,
            )?;
            cmd_stream.extend_from_slice(&out.command.steer_rad.to_bits().to_le_bytes());
            cmd_stream.extend_from_slice(&out.command.throttle.to_bits().to_le_bytes());
            cmd_stream.extend_from_slice(&out.command.brake.to_bits().to_le_bytes());

            env.step_plant(&out.command, dt_s)?;
            let p = env.pose();
            max_abs_lateral_error_m = max_abs_lateral_error_m.max(p.y_m.abs());
            collision_occurred |= env.has_collided();
            min_clearance_m = min_clearance_m.min(env.min_obstacle_clearance_m());
            trajectory.push(TrajectoryPoint {
                x_m: p.x_m,
                y_m: p.y_m,
                t_s: p.t_s,
            });
            poses.push(p);
        }

        let final_speed_mps = poses.last().map_or(0.0, |p| p.speed_mps);
        let digest = domain_hash_hex("frob.wm.rollout_stream/1", &cmd_stream);
        let rollout = RolloutReport {
            controller_id: self.controller_id(),
            model_id: self.model_id.clone(),
            head_weight_id: self.head_weight_id.clone(),
            ticks_completed: ticks,
            shield_interventions: self.shield_interventions,
            command_stream_digest: digest,
            final_speed_mps,
            execution_authorized: false,
            hardware_safety_signoff: false,
            sim_to_real_certified: false,
        };
        let physics_score = audit_trajectory(
            "gym-rollout",
            &trajectory,
            kinematics,
            mu,
            STANDARD_GRAVITY_MPS2,
        )?;
        Ok(GymRolloutReport {
            rollout,
            poses,
            trajectory,
            physics_score,
            max_abs_lateral_error_m,
            collision_occurred,
            min_obstacle_clearance_m: if min_clearance_m.is_finite() {
                min_clearance_m
            } else {
                0.0
            },
        })
    }
}

/// Instantaneous planar robot state inside a closed-loop gym environment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GymPose {
    pub x_m: f64,
    pub y_m: f64,
    pub yaw_rad: f64,
    pub speed_mps: f64,
    pub t_s: f64,
}

/// Static planar obstacle cylinder tracked by [`KinematicBicycleGym`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GymObstacle {
    pub x_m: f64,
    pub y_m: f64,
    pub radius_m: f64,
}

/// Closed-loop plant/simulator interface driven tick-by-tick by [`WorldModelController`].
/// Implementors may compute analytical/sensor observations (`KinematicBicycleGym`) or fetch
/// rendered visual frames (e.g. WebGL2 `capture.mjs serve-gym` + BADAS 3.0 worker).
pub trait GymEnvironment {
    fn pose(&self) -> GymPose;
    fn observe(&mut self, feat_dim: usize) -> Result<Vec<f64>, WorldModelError>;
    fn baseline_command(&self) -> VehicleActionCmd;
    fn step_plant(&mut self, cmd: &VehicleActionCmd, dt_s: f64) -> Result<(), WorldModelError>;
    fn has_collided(&self) -> bool {
        false
    }
    fn min_obstacle_clearance_m(&self) -> f64 {
        f64::INFINITY
    }
    fn last_rgb_frame(&self) -> Option<(u32, u32, &[u8])> {
        None
    }
}

/// Complete closed-loop gym evaluation report pairing control stream telemetry with physical
/// lawfulness scoring (`physics_audit::audit_trajectory`).
#[derive(Debug, Clone, PartialEq)]
pub struct GymRolloutReport {
    pub rollout: RolloutReport,
    pub poses: Vec<GymPose>,
    pub trajectory: Vec<TrajectoryPoint>,
    pub physics_score: PhysicsLawfulnessScore,
    pub max_abs_lateral_error_m: f64,
    pub collision_occurred: bool,
    pub min_obstacle_clearance_m: f64,
}

/// Deterministic D0 planar Ackermann bicycle gym plant with lane boundaries and static obstacles.
#[derive(Debug, Clone, PartialEq)]
pub struct KinematicBicycleGym {
    pub pose: GymPose,
    pub kinematics: VehicleKinematics,
    pub mu: f64,
    pub ego_radius_m: f64,
    pub lane_half_width_m: f64,
    pub target_speed_mps: f64,
    pub obstacles: Vec<GymObstacle>,
    pub min_clearance_observed_m: f64,
    pub collided: bool,
}

impl KinematicBicycleGym {
    pub fn new(
        initial_pose: GymPose,
        kinematics: VehicleKinematics,
        mu: f64,
        lane_half_width_m: f64,
        target_speed_mps: f64,
        obstacles: Vec<GymObstacle>,
    ) -> Result<Self, WorldModelError> {
        if !(initial_pose.x_m.is_finite()
            && initial_pose.y_m.is_finite()
            && initial_pose.yaw_rad.is_finite()
            && initial_pose.speed_mps.is_finite()
            && initial_pose.t_s.is_finite()
            && initial_pose.speed_mps >= 0.0
            && kinematics.wheelbase_m.is_finite()
            && kinematics.wheelbase_m > 0.0
            && mu.is_finite()
            && mu > 0.0
            && lane_half_width_m.is_finite()
            && lane_half_width_m > 0.0
            && target_speed_mps.is_finite()
            && target_speed_mps >= 0.0)
        {
            return Err(WorldModelError::WorkerFault {
                detail: "invalid KinematicBicycleGym parameters: finite positive kinematics/mu/lane required"
                    .to_owned(),
            });
        }
        let mut gym = Self {
            pose: initial_pose,
            kinematics,
            mu,
            ego_radius_m: 0.5 * kinematics.track_width_m.max(0.4),
            lane_half_width_m,
            target_speed_mps,
            obstacles,
            min_clearance_observed_m: f64::INFINITY,
            collided: false,
        };
        gym.update_collision_state();
        Ok(gym)
    }

    fn update_collision_state(&mut self) {
        if self.pose.y_m.abs() > self.lane_half_width_m {
            self.collided = true;
        }
        for obs in &self.obstacles {
            let dist =
                ((self.pose.x_m - obs.x_m).powi(2) + (self.pose.y_m - obs.y_m).powi(2)).sqrt();
            let clearance = dist - (obs.radius_m + self.ego_radius_m);
            self.min_clearance_observed_m = self.min_clearance_observed_m.min(clearance);
            if clearance <= 0.0 {
                self.collided = true;
            }
        }
    }
}

impl GymEnvironment for KinematicBicycleGym {
    fn pose(&self) -> GymPose {
        self.pose
    }

    fn observe(&mut self, feat_dim: usize) -> Result<Vec<f64>, WorldModelError> {
        if feat_dim == 0 {
            return Err(WorldModelError::WorkerFault {
                detail: "gym observe feat_dim must be >= 1".to_owned(),
            });
        }
        let mut nearest_dx = 50.0_f64;
        let mut nearest_dy = 0.0_f64;
        let mut nearest_dist = 50.0_f64;
        let cy = self.pose.yaw_rad.cos();
        let sy = self.pose.yaw_rad.sin();
        for obs in &self.obstacles {
            let wx = obs.x_m - self.pose.x_m;
            let wy = obs.y_m - self.pose.y_m;
            // Express obstacle vector in ego body frame (+forward, +left).
            let bx = wx * cy + wy * sy;
            let by = -wx * sy + wy * cy;
            if bx >= -self.ego_radius_m {
                let d = (bx * bx + by * by).sqrt().max(0.0);
                if d < nearest_dist {
                    nearest_dist = d;
                    nearest_dx = bx;
                    nearest_dy = by;
                }
            }
        }
        let base_feats = [
            -self.pose.y_m / self.lane_half_width_m,
            wrap_angle(-self.pose.yaw_rad),
            (self.target_speed_mps - self.pose.speed_mps) / self.target_speed_mps.max(1.0),
            (50.0 - nearest_dist.min(50.0)) / 50.0,
            nearest_dy / (nearest_dx.abs().max(1.0)),
            self.pose.speed_mps / 30.0,
        ];
        Ok((0..feat_dim)
            .map(|i| base_feats[i % base_feats.len()])
            .collect())
    }

    fn baseline_command(&self) -> VehicleActionCmd {
        let steer = (-0.35 * self.pose.y_m - 0.8 * wrap_angle(self.pose.yaw_rad)).clamp(
            -self.kinematics.max_steer_rad,
            self.kinematics.max_steer_rad,
        );
        let speed_err = self.target_speed_mps - self.pose.speed_mps;
        let (throttle, brake) = if speed_err >= 0.0 {
            ((speed_err * 0.4).clamp(0.0, 1.0), 0.0)
        } else {
            (0.0, ((-speed_err) * 0.4).clamp(0.0, 1.0))
        };
        VehicleActionCmd {
            steer_rad: steer,
            throttle,
            brake,
        }
    }

    fn step_plant(&mut self, cmd: &VehicleActionCmd, dt_s: f64) -> Result<(), WorldModelError> {
        if !(cmd.steer_rad.is_finite()
            && cmd.throttle.is_finite()
            && cmd.brake.is_finite()
            && dt_s.is_finite()
            && dt_s > 0.0)
        {
            return Err(WorldModelError::WorkerFault {
                detail: "step_plant requires finite command and positive dt_s".to_owned(),
            });
        }
        let steer = cmd.steer_rad.clamp(
            -self.kinematics.max_steer_rad,
            self.kinematics.max_steer_rad,
        );
        let accel_raw = cmd.throttle.clamp(0.0, 1.0) * self.kinematics.max_accel_mps2
            - cmd.brake.clamp(0.0, 1.0) * self.kinematics.max_brake_mps2;
        let mu_accel_cap = self.mu * STANDARD_GRAVITY_MPS2;
        let accel = accel_raw.clamp(-mu_accel_cap, mu_accel_cap);
        let next_speed = (self.pose.speed_mps + accel * dt_s).max(0.0);
        let avg_speed = 0.5 * (self.pose.speed_mps + next_speed);
        let yaw_rate = (avg_speed / self.kinematics.wheelbase_m) * steer.tan();
        let mid_yaw = self.pose.yaw_rad + 0.5 * yaw_rate * dt_s;
        self.pose.x_m += avg_speed * mid_yaw.cos() * dt_s;
        self.pose.y_m += avg_speed * mid_yaw.sin() * dt_s;
        self.pose.yaw_rad = wrap_angle(self.pose.yaw_rad + yaw_rate * dt_s);
        self.pose.speed_mps = next_speed;
        self.pose.t_s += dt_s;
        self.update_collision_state();
        Ok(())
    }

    fn has_collided(&self) -> bool {
        self.collided
    }

    fn min_obstacle_clearance_m(&self) -> f64 {
        self.min_clearance_observed_m
    }
}

/// Configuration for a persistent headless WebGL2 / FrankenThreeD gym visual renderer subprocess
/// speaking newline-delimited JSON (`frob.wm.gym_render/1`) over stdin/stdout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisualRendererConfig {
    /// Fixed-allowlist launcher binary (`"node"`).
    pub program: String,
    /// Arguments passed to the launcher (e.g. `[capture.mjs, "serve-gym", browser, w, h]`).
    pub args: Vec<String>,
    /// Capture frame width in pixels.
    pub width: u32,
    /// Capture frame height in pixels.
    pub height: u32,
    /// Browser family (`"chromium"` or `"firefox"`).
    pub browser: String,
    /// Startup handshake deadline in milliseconds.
    pub startup_timeout_ms: u64,
    /// Per-tick render/capture deadline in milliseconds.
    pub tick_timeout_ms: u64,
    /// When true, request packed raw RGBA8 pixels (`include_rgba: true`) so `SubprocessWorldModel`
    /// receives real `[T, H, W, 3]` visual video frames instead of 2D feature vectors alone.
    pub capture_rgb: bool,
}

impl VisualRendererConfig {
    /// Build a configuration targeting `tools/wm_render/capture.mjs serve-gym`.
    #[must_use]
    pub fn for_capture_mjs(
        capture_script: impl Into<PathBuf>,
        browser: impl Into<String>,
        width: u32,
        height: u32,
    ) -> Self {
        let browser = browser.into();
        let w = width.max(16);
        let h = height.max(16);
        let script = capture_script.into();
        Self {
            program: "node".to_owned(),
            args: vec![
                script.to_string_lossy().into_owned(),
                "serve-gym".to_owned(),
                browser.clone(),
                w.to_string(),
                h.to_string(),
            ],
            width: w,
            height: h,
            browser,
            startup_timeout_ms: 15_000,
            tick_timeout_ms: 5_000,
            capture_rgb: true,
        }
    }

    #[must_use]
    pub fn with_capture_rgb(mut self, enabled: bool) -> Self {
        self.capture_rgb = enabled;
        self
    }
}

/// Persistent closed-loop visual simulator backing [`GymEnvironment`]: renders each robot pose
/// through headless WebGL2 (`capture.mjs serve-gym`), pools real framebuffer pixels into the
/// controller observation vector, and steps the physical Ackermann plant.
pub struct SubprocessVisualGym {
    pub plant: KinematicBicycleGym,
    pub renderer: String,
    pub browser: String,
    pub shader_hash: String,
    pub frame_width: u32,
    pub frame_height: u32,
    pub capture_rgb: bool,
    pub last_frame_digest: Option<String>,
    pub last_rgb_frame: Option<Vec<u8>>,
    child: Child,
    stdin: Option<ChildStdin>,
    lines_rx: Receiver<Result<String, WorldModelError>>,
    tick_timeout_ms: u64,
}

impl fmt::Debug for SubprocessVisualGym {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SubprocessVisualGym")
            .field("plant", &self.plant)
            .field("renderer", &self.renderer)
            .field("browser", &self.browser)
            .field("shader_hash", &self.shader_hash)
            .field("last_frame_digest", &self.last_frame_digest)
            .finish()
    }
}

impl Drop for SubprocessVisualGym {
    fn drop(&mut self) {
        if let Some(mut stdin) = self.stdin.take() {
            let _ = stdin.write_all(b"{\"cmd\":\"quit\"}\n");
            let _ = stdin.flush();
        }
        let deadline = Instant::now() + Duration::from_millis(500);
        loop {
            match self.child.try_wait() {
                Ok(Some(_)) => return,
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                _ => {
                    let _ = self.child.kill();
                    let _ = self.child.wait();
                    return;
                }
            }
        }
    }
}

fn recv_line_before(
    rx: &Receiver<Result<String, WorldModelError>>,
    timeout_ms: u64,
    phase: &str,
) -> Result<String, WorldModelError> {
    match rx.recv_timeout(Duration::from_millis(timeout_ms.max(50))) {
        Ok(res) => res,
        Err(_) => Err(WorldModelError::WorkerFault {
            detail: format!("visual gym subprocess stalled during {phase} past {timeout_ms} ms"),
        }),
    }
}

impl SubprocessVisualGym {
    /// Spawn a persistent visual renderer subprocess around `plant` and complete the
    /// `frob.wm.gym_render/1` ready handshake before running any rollout ticks.
    pub fn spawn(
        plant: KinematicBicycleGym,
        cfg: &VisualRendererConfig,
    ) -> Result<Self, WorldModelError> {
        let mut cmd = match cfg.program.as_str() {
            "node" => Command::new("node"),
            "python3" => Command::new("python3"),
            other => {
                return Err(WorldModelError::WorkerFault {
                    detail: format!(
                        "visual gym renderer executable `{other}` is not in allowlist (`node`, `python3`)"
                    ),
                });
            }
        };
        if cfg.args.is_empty() {
            return Err(WorldModelError::WorkerFault {
                detail: "VisualRendererConfig requires script path in args".to_owned(),
            });
        }
        let mut child = cmd
            .args(&cfg.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| WorldModelError::WorkerFault {
                detail: format!("failed to spawn visual gym renderer `{}`: {e}", cfg.program),
            })?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| WorldModelError::WorkerFault {
                detail: "visual gym renderer failed to attach stdin".to_owned(),
            })?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| WorldModelError::WorkerFault {
                detail: "visual gym renderer failed to attach stdout".to_owned(),
            })?;
        if let Some(stderr) = child.stderr.take() {
            // Drain bounded stderr concurrently so subprocess logs cannot block on pipe full.
            std::thread::spawn(move || {
                let mut sink = [0u8; 4096];
                let mut limited = stderr.take(256 * 1024);
                while let Ok(n) = limited.read(&mut sink) {
                    if n == 0 {
                        break;
                    }
                }
            });
        }

        let (tx, lines_rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                let mut line = String::new();
                match reader.read_line(&mut line) {
                    Ok(0) => {
                        let _ = tx.send(Err(WorldModelError::WorkerFault {
                            detail: "visual gym renderer exited unexpectedly (EOF)".to_owned(),
                        }));
                        break;
                    }
                    Ok(_) => {
                        if line.len() > 4 * 1024 * 1024 {
                            let _ = tx.send(Err(WorldModelError::WorkerFault {
                                detail: "visual gym renderer response line exceeds 4 MiB cap"
                                    .to_owned(),
                            }));
                            break;
                        }
                        if tx.send(Ok(line)).is_err() {
                            break;
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(Err(WorldModelError::WorkerFault {
                            detail: format!("visual gym renderer stdout read error: {e}"),
                        }));
                        break;
                    }
                }
            }
        });

        let ready_line = match recv_line_before(&lines_rx, cfg.startup_timeout_ms, "startup") {
            Ok(line) => line,
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(err);
            }
        };
        let admitted = admit(ready_line.trim().as_bytes(), &Limits::default()).map_err(|e| {
            WorldModelError::WorkerFault {
                detail: format!("malformed visual gym startup JSON: {e}"),
            }
        })?;
        let root = admitted.value();
        if root.get("ready").and_then(|v| v.as_bool()) != Some(true) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(WorldModelError::WorkerFault {
                detail: "visual gym subprocess did not emit ready=true handshake".to_owned(),
            });
        }
        let renderer = root
            .get("renderer")
            .and_then(|v| v.as_str())
            .unwrap_or("webgl2-plain")
            .to_owned();
        let browser = root
            .get("browser")
            .and_then(|v| v.as_str())
            .unwrap_or(&cfg.browser)
            .to_owned();
        let shader_hash = root
            .get("shader_hash")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown")
            .to_owned();

        Ok(Self {
            plant,
            renderer,
            browser,
            shader_hash,
            frame_width: cfg.width,
            frame_height: cfg.height,
            capture_rgb: cfg.capture_rgb,
            last_frame_digest: None,
            last_rgb_frame: None,
            child,
            stdin: Some(stdin),
            lines_rx,
            tick_timeout_ms: cfg.tick_timeout_ms,
        })
    }
}

fn decode_base64_bytes(input: &str) -> Result<Vec<u8>, WorldModelError> {
    let raw = input.as_bytes();
    if !raw.len().is_multiple_of(4) {
        return Err(WorldModelError::WorkerFault {
            detail: "invalid base64 length in visual gym rgba_b64".to_owned(),
        });
    }
    let val = |b: u8| -> Result<u8, WorldModelError> {
        match b {
            b'A'..=b'Z' => Ok(b - b'A'),
            b'a'..=b'z' => Ok(b - b'a' + 26),
            b'0'..=b'9' => Ok(b - b'0' + 52),
            b'+' => Ok(62),
            b'/' => Ok(63),
            _ => Err(WorldModelError::WorkerFault {
                detail: format!("invalid base64 byte 0x{b:02x} in visual gym rgba_b64"),
            }),
        }
    };
    let mut out = Vec::with_capacity((raw.len() / 4) * 3);
    for (idx, chunk) in raw.as_chunks::<4>().0.iter().enumerate() {
        let is_last = (idx + 1) * 4 == raw.len();
        let a = val(chunk[0])?;
        let b = val(chunk[1])?;
        if chunk[2] == b'=' {
            if !is_last || chunk[3] != b'=' {
                return Err(WorldModelError::WorkerFault {
                    detail: "misplaced `=` padding in visual gym rgba_b64".to_owned(),
                });
            }
            out.push((a << 2) | (b >> 4));
        } else if chunk[3] == b'=' {
            if !is_last {
                return Err(WorldModelError::WorkerFault {
                    detail: "misplaced `=` padding in visual gym rgba_b64".to_owned(),
                });
            }
            let c = val(chunk[2])?;
            out.push((a << 2) | (b >> 4));
            out.push((b << 4) | (c >> 2));
        } else {
            let c = val(chunk[2])?;
            let d = val(chunk[3])?;
            out.push((a << 2) | (b >> 4));
            out.push((b << 4) | (c >> 2));
            out.push((c << 6) | d);
        }
    }
    Ok(out)
}

fn rgba_to_packed_rgb(rgba: &[u8], width: u32, height: u32) -> Result<Vec<u8>, WorldModelError> {
    let pixel_count = (width as usize)
        .checked_mul(height as usize)
        .ok_or_else(|| WorldModelError::WorkerFault {
            detail: "visual gym frame pixel count overflow".to_owned(),
        })?;
    let expected_rgba = pixel_count
        .checked_mul(4)
        .ok_or_else(|| WorldModelError::WorkerFault {
            detail: "visual gym RGBA buffer size overflow".to_owned(),
        })?;
    if rgba.len() != expected_rgba {
        return Err(WorldModelError::WorkerFault {
            detail: format!(
                "visual gym rgba_b64 byte length {} does not match {width}x{height}x4={expected_rgba}",
                rgba.len()
            ),
        });
    }
    let mut rgb = Vec::with_capacity(pixel_count * 3);
    for px in rgba.as_chunks::<4>().0 {
        rgb.push(px[0]);
        rgb.push(px[1]);
        rgb.push(px[2]);
    }
    Ok(rgb)
}

impl GymEnvironment for SubprocessVisualGym {
    fn pose(&self) -> GymPose {
        self.plant.pose()
    }

    fn observe(&mut self, feat_dim: usize) -> Result<Vec<f64>, WorldModelError> {
        if feat_dim == 0 {
            return Err(WorldModelError::WorkerFault {
                detail: "visual gym observe feat_dim must be >= 1".to_owned(),
            });
        }
        let pose = self.plant.pose();
        let mut writer = CanonWriter::new();
        writer
            .value()
            .and_then(|v| {
                v.object(|o| {
                    o.str("cmd", "render")?;
                    o.object("factors", |fo| {
                        fo.f64_shortest("fog_density", 0.005)?;
                        fo.f64_shortest("sun_elevation", 35.0)?;
                        Ok(())
                    })?;
                    o.int53("feat_dim", feat_dim as i64)?;
                    if self.capture_rgb {
                        o.bool("include_rgba", true)?;
                    }
                    o.object("pose", |po| {
                        po.array("actors", |aa| {
                            for obs in &self.plant.obstacles {
                                aa.push_object(|ao| {
                                    ao.str("kind", "car")?;
                                    ao.f64_shortest("radius_m", obs.radius_m)?;
                                    ao.f64_shortest("x_m", obs.x_m)?;
                                    ao.f64_shortest("y_m", obs.y_m)?;
                                    Ok(())
                                })?;
                            }
                            Ok(())
                        })?;
                        po.f64_shortest("x_m", pose.x_m)?;
                        po.f64_shortest("y_m", pose.y_m)?;
                        po.f64_shortest("yaw_rad", pose.yaw_rad)?;
                        Ok(())
                    })?;
                    Ok(())
                })
            })
            .map_err(|e| WorldModelError::WorkerFault {
                detail: format!("failed encoding visual gym render request: {e}"),
            })?;
        let req = writer.finish().map_err(|e| WorldModelError::WorkerFault {
            detail: format!("failed finalizing visual gym render request: {e}"),
        })?;

        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| WorldModelError::WorkerFault {
                detail: "visual gym stdin already closed".to_owned(),
            })?;
        stdin
            .write_all(req.as_bytes())
            .and_then(|()| stdin.write_all(b"\n"))
            .and_then(|()| stdin.flush())
            .map_err(|e| WorldModelError::WorkerFault {
                detail: format!("failed writing visual gym render command: {e}"),
            })?;

        let resp_line = recv_line_before(&self.lines_rx, self.tick_timeout_ms, "tick-render")?;
        let admitted = admit(resp_line.trim().as_bytes(), &Limits::default()).map_err(|e| {
            WorldModelError::WorkerFault {
                detail: format!("malformed visual gym tick response JSON: {e}"),
            }
        })?;
        let root = admitted.value();
        if root.get("ok").and_then(|v| v.as_bool()) != Some(true) {
            let err_msg = root
                .get("error")
                .and_then(|v| v.as_str())
                .unwrap_or("renderer returned ok=false");
            return Err(WorldModelError::WorkerFault {
                detail: format!("visual gym renderer rejected tick: {err_msg}"),
            });
        }
        if let Some(digest) = root.get("frame_digest").and_then(|v| v.as_str()) {
            self.last_frame_digest = Some(digest.to_owned());
        }
        let arr = root
            .get("features")
            .and_then(|v| v.as_array())
            .ok_or_else(|| WorldModelError::WorkerFault {
                detail: "visual gym tick response missing `features` array".to_owned(),
            })?;
        let mut feats = Vec::with_capacity(feat_dim);
        for item in arr {
            let val = item
                .as_f64_lexeme()
                .map_err(|e| WorldModelError::WorkerFault {
                    detail: format!("invalid visual gym feature scalar: {e}"),
                })?
                .1;
            if !val.is_finite() {
                return Err(WorldModelError::WorkerFault {
                    detail: "visual gym renderer returned non-finite feature scalar".to_owned(),
                });
            }
            feats.push(val);
        }
        if feats.len() != feat_dim {
            return Err(WorldModelError::WorkerFault {
                detail: format!(
                    "visual gym returned {} features, expected {feat_dim}",
                    feats.len()
                ),
            });
        }
        if self.capture_rgb {
            let b64 = root
                .get("rgba_b64")
                .and_then(|v| v.as_str())
                .ok_or_else(|| WorldModelError::WorkerFault {
                    detail:
                        "visual gym capture_rgb=true requested rgba_b64, but renderer omitted it"
                            .to_owned(),
                })?;
            let rgba = decode_base64_bytes(b64)?;
            let rgb = rgba_to_packed_rgb(&rgba, self.frame_width, self.frame_height)?;
            self.last_rgb_frame = Some(rgb);
        } else {
            self.last_rgb_frame = None;
        }
        Ok(feats)
    }

    fn baseline_command(&self) -> VehicleActionCmd {
        self.plant.baseline_command()
    }

    fn step_plant(&mut self, cmd: &VehicleActionCmd, dt_s: f64) -> Result<(), WorldModelError> {
        self.plant.step_plant(cmd, dt_s)
    }

    fn has_collided(&self) -> bool {
        self.plant.has_collided()
    }

    fn min_obstacle_clearance_m(&self) -> f64 {
        self.plant.min_obstacle_clearance_m()
    }

    fn last_rgb_frame(&self) -> Option<(u32, u32, &[u8])> {
        self.last_rgb_frame
            .as_deref()
            .map(|rgb| (self.frame_width, self.frame_height, rgb))
    }
}

/// Metrics at one evaluation horizon `h` in `wm.dream-vs-referee` (`UWM-03`).
#[derive(Debug, Clone, PartialEq)]
pub struct HorizonMetric {
    pub horizon_s: f64,
    pub status: String,
    pub ade_m: Option<f64>,
    pub best_of_k_fde_m: Option<f64>,
    pub expected_fde_m: Option<f64>,
    pub heading_error_rad: Option<f64>,
    pub speed_error_mps: Option<f64>,
    pub friction_circle_excess_mps2: Option<f64>,
    pub feasibility_gap: Option<f64>,
}

/// Complete open-loop `dream-vs-referee` trust-horizon evaluation report (`UWM-03`).
#[derive(Debug, Clone, PartialEq)]
pub struct DreamVsRefereeReport {
    pub model_id: String,
    pub tolerance_m: f64,
    /// First-violation trust horizon `h*(tol_m)`: largest horizon whose best-of-K FDE <= `tol_m`
    /// and friction-circle excess == 0 before the first failing horizon.
    pub trust_horizon_s: f64,
    pub per_horizon: Vec<HorizonMetric>,
}

fn pool_window_features(window: &[Vec<f64>], dim: usize) -> Vec<f64> {
    let mut pooled = vec![0.0; dim];
    let wf = window.len() as f64;
    let denom = 0.5 * wf * (wf + 1.0);
    for (fi, row) in window.iter().enumerate() {
        let weight = (fi + 1) as f64 / denom;
        for j in 0..dim {
            pooled[j] += weight * row[j % row.len()];
        }
    }
    pooled
}

fn pool_backend_features(
    wm_out: &crate::backend::WorldModelOutput,
    taps_opt: Option<&crate::npy::LatentTapBundle>,
    window: &[Vec<f64>],
    dim: usize,
) -> Vec<f64> {
    if let Some(taps) = taps_opt {
        let mut sums = vec![0.0_f64; dim];
        let mut counts = vec![0usize; dim];
        for arr in taps.layers.values() {
            for (idx, &v) in arr.data.iter().enumerate() {
                if v.is_finite() {
                    let slot = idx % dim;
                    sums[slot] += v;
                    counts[slot] += 1;
                }
            }
        }
        if counts.iter().any(|&c| c > 0) {
            return sums
                .into_iter()
                .zip(counts)
                .map(|(s, c)| if c > 0 { s / (c as f64) } else { 0.0 })
                .collect();
        }
    }
    let mut pooled = pool_window_features(window, dim);
    if let Some(speed) = wm_out.speed_mps
        && speed.is_finite()
    {
        pooled[0] += speed * 0.05;
    }
    if let Some(risk) = wm_out.collision_risk
        && risk.is_finite()
    {
        pooled[1 % dim] += risk;
    }
    pooled
}

fn wrap_angle(a: f64) -> f64 {
    if !a.is_finite() {
        return 0.0;
    }
    let wrapped =
        (a + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI;
    if wrapped <= -std::f64::consts::PI {
        std::f64::consts::PI
    } else {
        wrapped
    }
}

fn nearest_idx_at_time(traj: &[TrajectoryPoint], target_t: f64) -> Option<usize> {
    if traj.is_empty() {
        return None;
    }
    let last_t = traj.last()?.t_s;
    if target_t > last_t + 1e-9 || target_t < traj[0].t_s - 1e-9 {
        return None;
    }
    let mut best_i = 0usize;
    let mut best_dt = (traj[0].t_s - target_t).abs();
    for (i, p) in traj.iter().enumerate() {
        let dt = (p.t_s - target_t).abs();
        if dt < best_dt {
            best_dt = dt;
            best_i = i;
        }
    }
    Some(best_i)
}

fn heading_and_speed_at(traj: &[TrajectoryPoint], idx: usize) -> (f64, f64) {
    if traj.len() < 2 {
        return (0.0, 0.0);
    }
    let (a, b) = if idx > 0 {
        (&traj[idx - 1], &traj[idx])
    } else {
        (&traj[0], &traj[1])
    };
    let dt = (b.t_s - a.t_s).abs().max(1e-9);
    let dx = b.x_m - a.x_m;
    let dy = b.y_m - a.y_m;
    (dy.atan2(dx), dx.hypot(dy) / dt)
}

fn candidate_to_points(cand: &CandidateTrajectory) -> Vec<TrajectoryPoint> {
    cand.waypoints
        .iter()
        .map(|w| TrajectoryPoint {
            x_m: w[0],
            y_m: w[1],
            t_s: w[2],
        })
        .collect()
}

/// Evaluate imagined candidate trajectories against an observed/referee ground-truth trajectory
/// across requested horizons `horizons_s`, computing ADE, best-of-K & expected FDE, heading/speed
/// error, Coulomb friction-circle excess, feasibility gap, and first-violation trust horizon.
pub fn evaluate_dream_vs_referee(
    model_id: &str,
    candidates: &[CandidateTrajectory],
    referee_traj: &[TrajectoryPoint],
    kinematics: &VehicleKinematics,
    mu: f64,
    horizons_s: &[f64],
    tol_m: f64,
) -> Result<DreamVsRefereeReport, WorldModelError> {
    if candidates.is_empty() {
        return Err(WorldModelError::PhysicsAuditInput {
            detail: "dream_vs_referee requires at least one candidate trajectory".to_owned(),
        });
    }
    if referee_traj.len() < 2 {
        return Err(WorldModelError::PhysicsAuditInput {
            detail: "dream_vs_referee requires referee trajectory with >= 2 points".to_owned(),
        });
    }
    if !tol_m.is_finite() || tol_m <= 0.0 || !mu.is_finite() || mu <= 0.0 {
        return Err(WorldModelError::PhysicsAuditInput {
            detail: "tol_m and mu must be finite and > 0".to_owned(),
        });
    }
    if horizons_s.iter().any(|h| !h.is_finite() || *h < 0.0) {
        return Err(WorldModelError::PhysicsAuditInput {
            detail: "horizons_s entries must be finite and >= 0".to_owned(),
        });
    }
    for pt in referee_traj {
        if !(pt.x_m.is_finite() && pt.y_m.is_finite() && pt.t_s.is_finite()) {
            return Err(WorldModelError::PhysicsAuditInput {
                detail: "referee_traj coordinates and timestamps must be finite".to_owned(),
            });
        }
    }
    if referee_traj.windows(2).any(|w| w[1].t_s < w[0].t_s) {
        return Err(WorldModelError::PhysicsAuditInput {
            detail: "referee_traj timestamps must be non-decreasing".to_owned(),
        });
    }
    for (ci, cand) in candidates.iter().enumerate() {
        if !cand.probability.is_finite() || cand.probability < 0.0 {
            return Err(WorldModelError::PhysicsAuditInput {
                detail: format!("candidate {ci} probability must be finite and >= 0"),
            });
        }
        for w in &cand.waypoints {
            if !(w[0].is_finite() && w[1].is_finite() && w[2].is_finite()) {
                return Err(WorldModelError::PhysicsAuditInput {
                    detail: format!("candidate {ci} waypoint contains non-finite values"),
                });
            }
        }
        if cand.waypoints.windows(2).any(|w| w[1][2] < w[0][2]) {
            return Err(WorldModelError::PhysicsAuditInput {
                detail: format!("candidate {ci} timestamps must be non-decreasing"),
            });
        }
    }

    let cand_pts: Vec<Vec<TrajectoryPoint>> = candidates.iter().map(candidate_to_points).collect();
    let mut sorted_h = horizons_s.to_vec();
    sorted_h.sort_by(|a, b| a.total_cmp(b));

    let mut per_horizon = Vec::with_capacity(sorted_h.len());
    let mut trust_horizon_s = 0.0_f64;
    let mut violated = false;

    for &h in &sorted_h {
        let Some(ref_idx) = nearest_idx_at_time(referee_traj, h) else {
            per_horizon.push(HorizonMetric {
                horizon_s: h,
                status: "not-predicted".to_owned(),
                ade_m: None,
                best_of_k_fde_m: None,
                expected_fde_m: None,
                heading_error_rad: None,
                speed_error_mps: None,
                friction_circle_excess_mps2: None,
                feasibility_gap: None,
            });
            violated = true;
            continue;
        };
        let ref_pt = referee_traj[ref_idx];
        let (ref_yaw, ref_speed) = heading_and_speed_at(referee_traj, ref_idx);

        let mut best_fde = f64::INFINITY;
        let mut best_cand_idx = 0usize;
        let mut best_pt_idx = 0usize;
        let mut weighted_fde_sum = 0.0;
        let mut covering_prob = 0.0;
        let mut unweighted_fde_sum = 0.0;
        let mut covering_count = 0usize;

        for (ci, pts) in cand_pts.iter().enumerate() {
            let Some(pi) = nearest_idx_at_time(pts, h) else {
                continue;
            };
            covering_count += 1;
            let cp = pts[pi];
            let dist = (cp.x_m - ref_pt.x_m).hypot(cp.y_m - ref_pt.y_m);
            let p = candidates[ci].probability;
            weighted_fde_sum += p * dist;
            covering_prob += p;
            unweighted_fde_sum += dist;
            if dist < best_fde {
                best_fde = dist;
                best_cand_idx = ci;
                best_pt_idx = pi;
            }
        }

        if covering_count == 0 {
            per_horizon.push(HorizonMetric {
                horizon_s: h,
                status: "not-predicted".to_owned(),
                ade_m: None,
                best_of_k_fde_m: None,
                expected_fde_m: None,
                heading_error_rad: None,
                speed_error_mps: None,
                friction_circle_excess_mps2: None,
                feasibility_gap: None,
            });
            violated = true;
            continue;
        }
        let exp_fde = if covering_prob > 1e-12 {
            weighted_fde_sum / covering_prob
        } else {
            unweighted_fde_sum / covering_count as f64
        };

        let best_pts = &cand_pts[best_cand_idx];
        let prefix: Vec<TrajectoryPoint> = best_pts
            .iter()
            .copied()
            .filter(|p| p.t_s <= h + 1e-9)
            .collect();
        let mut ade_sum = 0.0;
        let mut ade_n = 0usize;
        for pt in &prefix {
            if let Some(ri) = nearest_idx_at_time(referee_traj, pt.t_s) {
                let rp = referee_traj[ri];
                ade_sum += (pt.x_m - rp.x_m).hypot(pt.y_m - rp.y_m);
                ade_n += 1;
            }
        }
        let ade = if ade_n > 0 {
            ade_sum / ade_n as f64
        } else {
            best_fde
        };
        let (cand_yaw, cand_speed) = heading_and_speed_at(best_pts, best_pt_idx);
        let heading_err = wrap_angle(cand_yaw - ref_yaw).abs();
        let speed_err = (cand_speed - ref_speed).abs();

        let (friction_excess, feasibility_gap) = if prefix.len() >= 3 {
            let score = audit_trajectory(
                format!("h{h:.2}"),
                &prefix,
                kinematics,
                mu,
                STANDARD_GRAVITY_MPS2,
            )?;
            let gap = score.max_friction_violation_mps2 + score.max_curvature_violation_inv_m;
            (score.max_friction_violation_mps2, gap)
        } else {
            (0.0, 0.0)
        };
        if !(best_fde.is_finite()
            && exp_fde.is_finite()
            && ade.is_finite()
            && heading_err.is_finite()
            && speed_err.is_finite()
            && friction_excess.is_finite()
            && feasibility_gap.is_finite())
        {
            return Err(WorldModelError::PhysicsAuditInput {
                detail: format!(
                    "dream_vs_referee metrics overflowed finite floating-point range at horizon {h}s"
                ),
            });
        }

        let within_tol = best_fde <= tol_m && friction_excess <= 1e-6;
        if !violated && within_tol {
            trust_horizon_s = h;
        } else {
            violated = true;
        }

        per_horizon.push(HorizonMetric {
            horizon_s: h,
            status: "scored".to_owned(),
            ade_m: Some(ade),
            best_of_k_fde_m: Some(best_fde),
            expected_fde_m: Some(exp_fde),
            heading_error_rad: Some(heading_err),
            speed_error_mps: Some(speed_err),
            friction_circle_excess_mps2: Some(friction_excess),
            feasibility_gap: Some(feasibility_gap),
        });
    }

    Ok(DreamVsRefereeReport {
        model_id: model_id.to_owned(),
        tolerance_m: tol_m,
        trust_horizon_s,
        per_horizon,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use frob_weights::linalg::Matrix;
    use frob_weights::xray::Activation;

    #[test]
    fn ring_buffer_save_load_reproduces_bit_identical_stream_and_refuses_short_window() {
        let spec = FrameWindowSpec {
            num_frames: 4,
            fps_num: 10,
            fps_den: 1,
            width: 64,
            height: 64,
            pad_policy: PadPolicy::RefuseShort,
        };
        let mut rb = FrameRingBuffer::new(spec, 1).unwrap();
        rb.push_frame(vec![1.0, 2.0]).unwrap();
        assert_eq!(
            rb.extract_window().unwrap_err().refusal_code(),
            "FROB-REF-515"
        );
        for k in 2..=5 {
            rb.push_frame(vec![k as f64, (k * 2) as f64]).unwrap();
        }
        let saved = rb.save_state();
        let restored = FrameRingBuffer::load_state(&saved).unwrap();
        assert_eq!(rb, restored);
        assert_eq!(
            rb.extract_window().unwrap(),
            restored.extract_window().unwrap()
        );
    }

    #[test]
    fn controller_rollout_is_deterministic_and_enforces_shield() {
        let head = DenseLayer {
            name: "head".to_owned(),
            weight: Matrix::from_vec(3, 4, vec![2.0; 12]).unwrap(),
            bias: vec![5.0, 0.1, 0.0],
            activation: Activation::Linear,
        };
        let spec = FrameWindowSpec {
            num_frames: 2,
            fps_num: 10,
            fps_den: 1,
            width: 64,
            height: 64,
            pad_policy: PadPolicy::RepeatFirst,
        };
        let mut c1 = WorldModelController::new(
            "wm:0".to_owned(),
            "w:0".to_owned(),
            spec.clone(),
            1,
            head.clone(),
            ShieldLimits::default(),
        )
        .unwrap();
        let mut c2 = WorldModelController::new(
            "wm:0".to_owned(),
            "w:0".to_owned(),
            spec,
            1,
            head,
            ShieldLimits::default(),
        )
        .unwrap();
        let r1 = c1.run_rollout(20, 42, 0.1).unwrap();
        let r2 = c2.run_rollout(20, 42, 0.1).unwrap();
        assert_eq!(r1.command_stream_digest, r2.command_stream_digest);
        assert!(r1.shield_interventions > 0);
        assert!(!r1.execution_authorized);
    }

    #[test]
    fn dream_vs_referee_computes_exact_first_violation_trust_horizon() {
        let kin = VehicleKinematics::passenger_car();
        let ref_traj: Vec<TrajectoryPoint> = (0..=64)
            .map(|i| {
                let t = i as f64 * 0.1;
                TrajectoryPoint {
                    x_m: 10.0 * t,
                    y_m: 0.0,
                    t_s: t,
                }
            })
            .collect();
        let cand_wpts: Vec<[f64; 3]> = (0..=64)
            .map(|i| {
                let t = i as f64 * 0.1;
                [10.0 * t, 0.2 * t * t, t]
            })
            .collect();
        let cand = CandidateTrajectory {
            mode_index: 0,
            probability: 1.0,
            waypoints: cand_wpts,
        };
        let rep = evaluate_dream_vs_referee(
            "wm:test",
            &[cand],
            &ref_traj,
            &kin,
            0.85,
            &[0.5, 2.0, 4.0, 6.4],
            1.0,
        )
        .unwrap();
        assert!(
            (rep.trust_horizon_s - 2.0).abs() < 1e-9,
            "h*={}",
            rep.trust_horizon_s
        );
        assert!((rep.per_horizon[1].best_of_k_fde_m.unwrap() - 0.8).abs() < 1e-6);
    }

    #[test]
    fn load_state_rejects_zero_width_frames_and_excess_capacity_without_oom() {
        let spec = FrameWindowSpec {
            num_frames: 2,
            fps_num: 10,
            fps_den: 1,
            width: 64,
            height: 64,
            pad_policy: PadPolicy::RefuseShort,
        };
        let rb = FrameRingBuffer::new(spec, 1).unwrap();
        let mut crafted = rb.save_state();
        // Patch stored_frames = 1_000_000_000 with feat_width = 0 -> must reject cleanly, never OOM.
        crafted[57..65].copy_from_slice(&1_000_000_000u64.to_le_bytes());
        crafted[65..73].copy_from_slice(&0u64.to_le_bytes());
        assert_eq!(
            FrameRingBuffer::load_state(&crafted)
                .unwrap_err()
                .refusal_code(),
            "FROB-REF-512"
        );
        // Patch stored_frames = 1 with feat_width = 0 -> must reject cleanly, preventing step() % 0 panic.
        crafted[57..65].copy_from_slice(&1u64.to_le_bytes());
        assert_eq!(
            FrameRingBuffer::load_state(&crafted)
                .unwrap_err()
                .refusal_code(),
            "FROB-REF-512"
        );
    }

    #[test]
    fn controller_validates_shield_limits_and_refuses_non_finite_baseline() {
        let head = DenseLayer {
            name: "head".to_owned(),
            weight: Matrix::from_vec(3, 2, vec![0.1; 6]).unwrap(),
            bias: vec![0.0; 3],
            activation: Activation::Linear,
        };
        let spec = FrameWindowSpec {
            num_frames: 1,
            fps_num: 10,
            fps_den: 1,
            width: 64,
            height: 64,
            pad_policy: PadPolicy::RefuseShort,
        };
        let bad_shield = ShieldLimits {
            max_abs_steer_rad: -0.1,
            ..ShieldLimits::default()
        };
        assert_eq!(
            WorldModelController::new(
                "wm:0".to_owned(),
                "w:0".to_owned(),
                spec.clone(),
                1,
                head.clone(),
                bad_shield,
            )
            .unwrap_err()
            .refusal_code(),
            "FROB-REF-512"
        );

        let mut ctrl = WorldModelController::new(
            "wm:0".to_owned(),
            "w:0".to_owned(),
            spec,
            1,
            head,
            ShieldLimits::default(),
        )
        .unwrap();
        let err = ctrl
            .step(
                vec![1.0, 2.0],
                VehicleActionCmd {
                    steer_rad: f64::NAN,
                    throttle: 0.2,
                    brake: 0.0,
                },
            )
            .unwrap_err();
        assert_eq!(err.refusal_code(), "FROB-REF-513");
    }

    #[test]
    fn dream_vs_referee_normalizes_expected_fde_over_covering_candidates_and_rejects_nan() {
        let kin = VehicleKinematics::passenger_car();
        let ref_traj = vec![
            TrajectoryPoint {
                x_m: 0.0,
                y_m: 0.0,
                t_s: 0.0,
            },
            TrajectoryPoint {
                x_m: 10.0,
                y_m: 0.0,
                t_s: 1.0,
            },
            TrajectoryPoint {
                x_m: 20.0,
                y_m: 0.0,
                t_s: 2.0,
            },
        ];
        // Candidate 0 covers only up to t=1.0; Candidate 1 covers t=2.0 with exact 2.0m offset.
        let c_short = CandidateTrajectory {
            mode_index: 0,
            probability: 0.5,
            waypoints: vec![[0.0, 0.0, 0.0], [10.0, 0.0, 1.0]],
        };
        let c_long = CandidateTrajectory {
            mode_index: 1,
            probability: 0.5,
            waypoints: vec![[0.0, 0.0, 0.0], [10.0, 0.0, 1.0], [20.0, 2.0, 2.0]],
        };
        let rep = evaluate_dream_vs_referee(
            "wm:test",
            &[c_short, c_long],
            &ref_traj,
            &kin,
            0.85,
            &[1.0, 2.0],
            5.0,
        )
        .unwrap();
        // At h=2.0, only c_long covers h, so conditional expected FDE must be 2.0m (not 1.0m).
        assert!((rep.per_horizon[1].expected_fde_m.unwrap() - 2.0).abs() < 1e-12);

        let c_nan = CandidateTrajectory {
            mode_index: 0,
            probability: 1.0,
            waypoints: vec![[0.0, 0.0, 0.0], [f64::NAN, 0.0, 1.0]],
        };
        assert!(
            evaluate_dream_vs_referee("wm:test", &[c_nan], &ref_traj, &kin, 0.85, &[1.0], 1.0)
                .is_err()
        );
    }

    #[test]
    fn controller_enforces_tick_cap_bias_shape_steer_bound_and_checked_load_state() {
        let spec = FrameWindowSpec {
            num_frames: 2,
            fps_num: 10,
            fps_den: 1,
            width: 64,
            height: 64,
            pad_policy: PadPolicy::RepeatFirst,
        };
        let bad_bias_head = DenseLayer {
            name: "head".to_owned(),
            weight: Matrix::from_vec(3, 2, vec![0.1; 6]).unwrap(),
            bias: vec![0.0; 2],
            activation: Activation::Linear,
        };
        assert_eq!(
            WorldModelController::new(
                "wm:0".to_owned(),
                "w:0".to_owned(),
                spec.clone(),
                1,
                bad_bias_head,
                ShieldLimits::default(),
            )
            .unwrap_err()
            .refusal_code(),
            "FROB-REF-512"
        );

        let good_head = DenseLayer {
            name: "head".to_owned(),
            weight: Matrix::from_vec(3, 2, vec![0.1; 6]).unwrap(),
            bias: vec![0.0; 3],
            activation: Activation::Linear,
        };
        let singular_shield = ShieldLimits {
            max_abs_steer_rad: std::f64::consts::FRAC_PI_2,
            ..ShieldLimits::default()
        };
        assert_eq!(
            WorldModelController::new(
                "wm:0".to_owned(),
                "w:0".to_owned(),
                spec.clone(),
                1,
                good_head.clone(),
                singular_shield,
            )
            .unwrap_err()
            .refusal_code(),
            "FROB-REF-512"
        );

        let mut ctrl = WorldModelController::new(
            "wm:0".to_owned(),
            "w:0".to_owned(),
            spec,
            1,
            good_head,
            ShieldLimits::default(),
        )
        .unwrap();
        assert_eq!(
            ctrl.run_rollout(MAX_ROLLOUT_TICKS + 1, 0, 0.1)
                .unwrap_err()
                .refusal_code(),
            "FROB-REF-512"
        );

        // Overflowing `cursor + needed` in FrameRingBuffer::load_state must reject cleanly.
        let rb = FrameRingBuffer::new(
            FrameWindowSpec {
                num_frames: 1,
                fps_num: 10,
                fps_den: 1,
                width: 8,
                height: 8,
                pad_policy: PadPolicy::RefuseShort,
            },
            1,
        )
        .unwrap();
        let mut crafted = rb.save_state();
        crafted[57..65].copy_from_slice(&1u64.to_le_bytes());
        crafted[65..73].copy_from_slice(&(u64::MAX / 8).to_le_bytes());
        assert_eq!(
            FrameRingBuffer::load_state(&crafted)
                .unwrap_err()
                .refusal_code(),
            "FROB-REF-512"
        );

        // Overflowing num_frames * frame_stride must refuse in FrameRingBuffer::new.
        let overflow_spec = FrameWindowSpec {
            num_frames: usize::MAX / 2,
            fps_num: 10,
            fps_den: 1,
            width: 8,
            height: 8,
            pad_policy: PadPolicy::RefuseShort,
        };
        assert_eq!(
            FrameRingBuffer::new(overflow_spec, 4)
                .unwrap_err()
                .refusal_code(),
            "FROB-REF-512"
        );

        // Overflowing 1e308 coordinates in dream_vs_referee must return Err(PhysicsAuditInput),
        // never Ok with infinite FDE/speed metrics.
        let kin = VehicleKinematics::passenger_car();
        let huge_ref = vec![
            TrajectoryPoint {
                x_m: -1e308,
                y_m: 0.0,
                t_s: 0.0,
            },
            TrajectoryPoint {
                x_m: -1e308,
                y_m: 0.0,
                t_s: 1.0,
            },
        ];
        let huge_cand = CandidateTrajectory {
            mode_index: 0,
            probability: 1.0,
            waypoints: vec![[1e308, 0.0, 0.0], [1e308, 0.0, 1.0]],
        };
        assert_eq!(
            evaluate_dream_vs_referee("wm:0", &[huge_cand], &huge_ref, &kin, 0.85, &[1.0], 1.0)
                .unwrap_err()
                .refusal_code(),
            "FROB-REF-512"
        );
    }

    #[test]
    fn controller_with_backend_runs_inference_and_stays_deterministic() {
        use std::sync::Arc;

        use crate::backend::SyntheticMockWorldModel;
        use frob_weights::linalg::Matrix;
        use frob_weights::xray::Activation;

        let spec = FrameWindowSpec {
            num_frames: 4,
            fps_num: 10,
            fps_den: 1,
            width: 32,
            height: 32,
            pad_policy: PadPolicy::RepeatFirst,
        };
        let head = DenseLayer {
            name: "head".to_owned(),
            weight: Matrix::from_vec(3, 6, vec![0.3; 18]).unwrap(),
            bias: vec![0.0, 0.05, 0.0],
            activation: Activation::Linear,
        };
        let backend = Arc::new(SyntheticMockWorldModel::new(spec.clone(), 6));
        let mut ctrl_a = WorldModelController::new(
            "wm:mock".to_owned(),
            "w:head".to_owned(),
            spec.clone(),
            1,
            head.clone(),
            ShieldLimits::default(),
        )
        .unwrap()
        .with_backend(backend.clone(), vec!["block_mid".to_owned()], 7);
        let mut ctrl_b = WorldModelController::new(
            "wm:mock".to_owned(),
            "w:head".to_owned(),
            spec.clone(),
            1,
            head.clone(),
            ShieldLimits::default(),
        )
        .unwrap()
        .with_backend(backend, vec!["block_mid".to_owned()], 7);
        let mut ctrl_headless = WorldModelController::new(
            "wm:mock".to_owned(),
            "w:head".to_owned(),
            spec,
            1,
            head,
            ShieldLimits::default(),
        )
        .unwrap();

        let rep_a = ctrl_a.run_rollout(6, 7, 0.1).unwrap();
        let rep_b = ctrl_b.run_rollout(6, 7, 0.1).unwrap();
        let rep_headless = ctrl_headless.run_rollout(6, 7, 0.1).unwrap();
        assert_eq!(rep_a.command_stream_digest, rep_b.command_stream_digest);
        assert_eq!(rep_a.ticks_completed, 6);
        assert_ne!(
            rep_a.command_stream_digest, rep_headless.command_stream_digest,
            "attached WorldModelBackend taps must modulate rollout controls"
        );
    }

    #[test]
    fn closed_loop_gym_feeds_plant_state_and_passes_physics_audit() {
        use std::sync::Arc;

        use crate::backend::SyntheticMockWorldModel;
        use frob_weights::linalg::Matrix;
        use frob_weights::xray::Activation;

        let spec = FrameWindowSpec {
            num_frames: 4,
            fps_num: 10,
            fps_den: 1,
            width: 32,
            height: 32,
            pad_policy: PadPolicy::RepeatFirst,
        };
        let mut weights = vec![0.0; 3 * 6];
        weights[0] = 0.08;
        let head = DenseLayer {
            name: "head".to_owned(),
            weight: Matrix::from_vec(3, 6, weights).unwrap(),
            bias: vec![0.0; 3],
            activation: Activation::Linear,
        };
        let backend = Arc::new(SyntheticMockWorldModel::new(spec.clone(), 6));
        let kin = VehicleKinematics::zoo_ackermann();
        let make_ctrl = || {
            WorldModelController::new(
                "wm:mock".to_owned(),
                "w:head".to_owned(),
                spec.clone(),
                1,
                head.clone(),
                ShieldLimits::default(),
            )
            .unwrap()
            .with_backend(backend.clone(), vec!["block_mid".to_owned()], 11)
        };
        let make_env = |initial_y: f64| {
            KinematicBicycleGym::new(
                GymPose {
                    x_m: 0.0,
                    y_m: initial_y,
                    yaw_rad: 0.0,
                    speed_mps: 3.0,
                    t_s: 0.0,
                },
                kin,
                0.85,
                3.5,
                3.0,
                vec![GymObstacle {
                    x_m: 25.0,
                    y_m: 1.8,
                    radius_m: 0.6,
                }],
            )
            .unwrap()
        };

        let mut c1 = make_ctrl();
        let mut c2 = make_ctrl();
        let mut e1 = make_env(0.5);
        let mut e2 = make_env(0.5);
        let mut e_offset = make_env(-0.5);
        let mut c3 = make_ctrl();

        let rep1 = c1.run_gym_rollout(&mut e1, &kin, 0.85, 12, 0.1).unwrap();
        let rep2 = c2.run_gym_rollout(&mut e2, &kin, 0.85, 12, 0.1).unwrap();
        let rep_offset = c3
            .run_gym_rollout(&mut e_offset, &kin, 0.85, 12, 0.1)
            .unwrap();

        assert_eq!(
            rep1.rollout.command_stream_digest,
            rep2.rollout.command_stream_digest
        );
        assert_eq!(rep1.poses, rep2.poses);
        assert_eq!(rep1.poses.len(), 13);
        assert!(rep1.poses.last().unwrap().x_m > 3.0);
        assert!(!rep1.collision_occurred);
        assert!(rep1.physics_score.is_physically_lawful(1e-6));
        assert!(!rep1.physics_score.ackermann_infeasible);
        assert!(!rep1.physics_score.phantom_cornering);
        assert_ne!(
            rep1.rollout.command_stream_digest, rep_offset.rollout.command_stream_digest,
            "different gym plant states must produce different closed-loop observation streams"
        );
    }

    #[test]
    fn closed_loop_gym_flags_collision_with_in_lane_obstacle() {
        use frob_weights::linalg::Matrix;
        use frob_weights::xray::Activation;

        let spec = FrameWindowSpec {
            num_frames: 4,
            fps_num: 10,
            fps_den: 1,
            width: 32,
            height: 32,
            pad_policy: PadPolicy::RepeatFirst,
        };
        let head = DenseLayer {
            name: "head".to_owned(),
            weight: Matrix::from_vec(3, 6, vec![0.0; 18]).unwrap(),
            bias: vec![0.0; 3],
            activation: Activation::Linear,
        };
        let kin = VehicleKinematics::zoo_ackermann();
        let mut ctrl = WorldModelController::new(
            "wm:mock".to_owned(),
            "w:head".to_owned(),
            spec,
            1,
            head,
            ShieldLimits::default(),
        )
        .unwrap();
        let mut env = KinematicBicycleGym::new(
            GymPose {
                x_m: 0.0,
                y_m: 0.0,
                yaw_rad: 0.0,
                speed_mps: 3.0,
                t_s: 0.0,
            },
            kin,
            0.85,
            3.5,
            3.0,
            vec![GymObstacle {
                x_m: 2.0,
                y_m: 0.0,
                radius_m: 0.7,
            }],
        )
        .unwrap();

        let rep = ctrl.run_gym_rollout(&mut env, &kin, 0.85, 10, 0.1).unwrap();
        assert!(rep.collision_occurred);
    }

    #[test]
    fn subprocess_visual_gym_streams_observations_and_refuses_corrupt_frames() {
        use std::{env, fs};

        use frob_weights::linalg::Matrix;
        use frob_weights::xray::Activation;

        let root = env::temp_dir().join(format!("frob-visual-gym-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let mock_py = root.join("mock_serve_gym.py");
        fs::write(
            &mock_py,
            r#"import json, math, sys
sys.stdout.write(json.dumps({"ready": True, "renderer": "webgl2-mock", "browser": "test-chromium", "shader_hash": "sha256:00"}) + "\n")
sys.stdout.flush()
for raw in sys.stdin:
    line = raw.strip()
    if not line:
        continue
    msg = json.loads(line)
    if msg.get("cmd") == "quit":
        sys.stdout.write(json.dumps({"ok": True, "quit": True}) + "\n")
        sys.stdout.flush()
        break
    dim = int(msg.get("feat_dim", 6))
    pose = msg.get("pose") or {}
    x = float(pose.get("x_m", 0.0))
    y = float(pose.get("y_m", 0.0))
    feats = [math.sin(0.1 * x + i) * 0.25 + 0.5 + 0.05 * y for i in range(dim)]
    sys.stdout.write(json.dumps({"ok": True, "frame_digest": "deadbeef", "features": feats}) + "\n")
    sys.stdout.flush()
"#,
        )
        .unwrap();

        let kin = VehicleKinematics::zoo_ackermann();
        let plant = KinematicBicycleGym::new(
            GymPose {
                x_m: 0.0,
                y_m: 0.25,
                yaw_rad: -0.05,
                speed_mps: 3.0,
                t_s: 0.0,
            },
            kin,
            0.85,
            3.5,
            4.5,
            vec![GymObstacle {
                x_m: 25.0,
                y_m: 1.5,
                radius_m: 0.8,
            }],
        )
        .unwrap();
        let cfg = VisualRendererConfig {
            program: "python3".to_owned(),
            args: vec![mock_py.to_string_lossy().into_owned()],
            width: 160,
            height: 120,
            browser: "chromium".to_owned(),
            startup_timeout_ms: 10_000,
            tick_timeout_ms: 5_000,
            capture_rgb: false,
        };
        let mut env = SubprocessVisualGym::spawn(plant, &cfg).unwrap();
        assert_eq!(env.renderer, "webgl2-mock");

        let spec = FrameWindowSpec {
            num_frames: 4,
            fps_num: 10,
            fps_den: 1,
            width: 32,
            height: 32,
            pad_policy: PadPolicy::RepeatFirst,
        };
        let head = DenseLayer {
            name: "head".to_owned(),
            weight: Matrix::from_vec(3, 6, vec![0.02; 18]).unwrap(),
            bias: vec![0.0; 3],
            activation: Activation::Linear,
        };
        let mut ctrl = WorldModelController::new(
            "wm:mock".to_owned(),
            "w:head".to_owned(),
            spec,
            1,
            head,
            ShieldLimits::default(),
        )
        .unwrap();
        let rep = ctrl.run_gym_rollout(&mut env, &kin, 0.85, 8, 0.1).unwrap();
        assert_eq!(rep.rollout.ticks_completed, 8);
        assert_eq!(env.last_frame_digest.as_deref(), Some("deadbeef"));
        assert!(rep.physics_score.is_physically_lawful(1e-6));
        assert!(!rep.collision_occurred);
        assert!(rep.poses.last().unwrap().x_m > 2.0);
        drop(env);

        // Bad renderer returning ok=false must refuse with WorkerFault instead of falling back.
        let bad_py = root.join("bad_serve_gym.py");
        fs::write(
            &bad_py,
            r#"import json, sys
sys.stdout.write(json.dumps({"ready": True, "renderer": "webgl2-mock"}) + "\n")
sys.stdout.flush()
for raw in sys.stdin:
    line = raw.strip()
    if not line:
        continue
    msg = json.loads(line)
    if msg.get("cmd") == "quit":
        break
    sys.stdout.write(json.dumps({"ok": False, "error": "injected frame fault"}) + "\n")
    sys.stdout.flush()
"#,
        )
        .unwrap();
        let plant_bad = KinematicBicycleGym::new(
            GymPose {
                x_m: 0.0,
                y_m: 0.0,
                yaw_rad: 0.0,
                speed_mps: 3.0,
                t_s: 0.0,
            },
            kin,
            0.85,
            3.5,
            4.0,
            vec![],
        )
        .unwrap();
        let mut bad_env = SubprocessVisualGym::spawn(
            plant_bad,
            &VisualRendererConfig {
                program: "python3".to_owned(),
                args: vec![bad_py.to_string_lossy().into_owned()],
                width: 160,
                height: 120,
                browser: "chromium".to_owned(),
                startup_timeout_ms: 10_000,
                tick_timeout_ms: 5_000,
                capture_rgb: false,
            },
        )
        .unwrap();
        let err = bad_env.observe(6).unwrap_err();
        assert!(
            matches!(err, WorldModelError::WorkerFault { .. }),
            "expected WorkerFault, got {err:?}"
        );
        drop(bad_env);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn subprocess_visual_gym_streams_4d_rgb_video_to_worldmodel_worker() {
        use std::{env, fs};

        use frob_core::id::hash_blob;
        use frob_weights::WeightId;
        use frob_weights::linalg::Matrix;
        use frob_weights::xray::Activation;

        use crate::backend::{SubprocessWorkerConfig, SubprocessWorldModel};

        let root = env::temp_dir().join(format!("frob-visual-wm-rgb-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        let render_py = root.join("rgb_render.py");
        fs::write(
            &render_py,
            r#"import base64, json, sys
W, H = 16, 12
sys.stdout.write(json.dumps({"ready": True, "renderer": "webgl2-mock-rgb", "browser": "test-chromium", "shader_hash": "sha256:rgb"}) + "\n")
sys.stdout.flush()
for raw in sys.stdin:
    line = raw.strip()
    if not line:
        continue
    msg = json.loads(line)
    if msg.get("cmd") == "quit":
        sys.stdout.write(json.dumps({"ok": True, "quit": True}) + "\n")
        sys.stdout.flush()
        break
    x = int(abs(float((msg.get("pose") or {}).get("x_m", 0.0))) * 10) % 200
    rgba = bytearray([x & 0xFF, 64, 128, 255] * (W * H))
    b64 = base64.b64encode(bytes(rgba)).decode("ascii")
    dim = int(msg.get("feat_dim", 6))
    feats = [float((x + i) % 255) / 255.0 for i in range(dim)]
    resp = {"ok": True, "frame_digest": f"rgb-{x}", "features": feats}
    if msg.get("include_rgba"):
        resp["rgba_b64"] = b64
    sys.stdout.write(json.dumps(resp) + "\n")
    sys.stdout.flush()
"#,
        )
        .unwrap();

        let wm_py = root.join("rgb_wm_worker.py");
        fs::write(
            &wm_py,
            r#"import argparse, json, os, struct, sys
p = argparse.ArgumentParser()
p.add_argument("--serve", action="store_true")
p.add_argument("--scratch-dir", required=True)
args, _ = p.parse_known_args()
def read_frame():
    hdr = sys.stdin.buffer.read(4)
    if not hdr:
        return None
    n = struct.unpack("<I", hdr)[0]
    return json.loads(sys.stdin.buffer.read(n).decode("utf-8"))
def write_frame(obj):
    raw = json.dumps(obj).encode("utf-8")
    sys.stdout.buffer.write(struct.pack("<I", len(raw)) + raw)
    sys.stdout.buffer.flush()
def parse_npy_shape(path):
    with open(path, "rb") as f:
        magic = f.read(6)
        assert magic == b"\x93NUMPY"
        ver = f.read(2)
        hlen = struct.unpack("<H", f.read(2))[0] if ver[0] == 1 else struct.unpack("<I", f.read(4))[0]
        hdr = f.read(hlen).decode("ascii")
    return hdr
while True:
    req = read_frame()
    if req is None:
        break
    if req.get("job") == "shutdown":
        write_frame({"schema": "frob.wm.ipc/1", "job_id": req.get("job_id", "s"), "status": "ok"})
        break
    in_name = req["inputs"][0]["name"]
    hdr = parse_npy_shape(os.path.join(args.scratch_dir, in_name))
    assert "'shape': (4, 12, 16, 3)" in hdr, f"expected 4D RGB shape (4, 12, 16, 3), got {hdr}"
    write_frame({"schema": "frob.wm.ipc/1", "job_id": req.get("job_id", "j"), "status": "ok", "outputs": [], "speed_mps": 4.5, "collision_risk": 0.12})
"#,
        )
        .unwrap();

        let kin = VehicleKinematics::zoo_ackermann();
        let plant = KinematicBicycleGym::new(
            GymPose {
                x_m: 0.0,
                y_m: 0.0,
                yaw_rad: 0.0,
                speed_mps: 3.0,
                t_s: 0.0,
            },
            kin,
            0.85,
            3.5,
            4.5,
            vec![],
        )
        .unwrap();
        let mut env = SubprocessVisualGym::spawn(
            plant,
            &VisualRendererConfig {
                program: "python3".to_owned(),
                args: vec![render_py.to_string_lossy().into_owned()],
                width: 16,
                height: 12,
                browser: "chromium".to_owned(),
                startup_timeout_ms: 10_000,
                tick_timeout_ms: 5_000,
                capture_rgb: true,
            },
        )
        .unwrap();

        let spec = FrameWindowSpec {
            num_frames: 4,
            fps_num: 10,
            fps_den: 1,
            width: 16,
            height: 12,
            pad_policy: PadPolicy::RepeatFirst,
        };
        let wid = WeightId::from_hex_str(&hash_blob(b"rgb-test-wm").to_hex()).unwrap();
        let backend = Arc::new(
            SubprocessWorldModel::new(
                SubprocessWorkerConfig {
                    program: "python3".to_owned(),
                    args: vec![wm_py.to_string_lossy().into_owned(), "--serve".to_owned()],
                    watchdog_timeout_ms: 15_000,
                    verify_d2_tolerance: None,
                    model_weight_id: wid,
                    window_spec: spec.clone(),
                    scratch_dir: root.join("wm-scratch"),
                },
                root.join("wm-cache"),
            )
            .unwrap(),
        );
        let head = DenseLayer {
            name: "head".to_owned(),
            weight: Matrix::from_vec(3, 6, vec![0.0; 18]).unwrap(),
            bias: vec![0.0; 3],
            activation: Activation::Linear,
        };
        let mut ctrl = WorldModelController::new(
            "wm:rgb-test".to_owned(),
            "w:rgb-head".to_owned(),
            spec,
            1,
            head,
            ShieldLimits::default(),
        )
        .unwrap()
        .with_backend(backend, vec![], 7);

        let rep = ctrl.run_gym_rollout(&mut env, &kin, 0.85, 5, 0.1).unwrap();
        assert_eq!(rep.rollout.ticks_completed, 5);
        assert!(rep.physics_score.is_physically_lawful(1e-6));
        assert!(env.last_rgb_frame.is_some());
        drop(env);
        let _ = fs::remove_dir_all(&root);
    }
}
