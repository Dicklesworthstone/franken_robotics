//! World-model controller, manifest-sized rolling frame ring buffer, bounded residual rollout
//! behind a kinematic safety shield, and open-loop `dream_vs_referee` trust horizon (`UWM-03`, `UWM-10`).
//!
//! Pure safe Rust (`#![forbid(unsafe_code)]`), deterministic (D0/D2). No hardcoded window length
//! — ring capacity comes strictly from `FrameWindowSpec::num_frames`.

use std::collections::VecDeque;
use std::fmt;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use frob_core::canon::CanonWriter;
use frob_core::id::BlobHasher;
use frob_core::json::{Limits, admit};
use frob_weights::domain_hash_hex;
use frob_weights::xray::DenseLayer;

use crate::WorldModelError;
use crate::backend::{
    CandidateTrajectory, FrameWindowInput, FrameWindowSpec, PadPolicy, VehicleActionCmd,
    WorldModelBackend,
};
use crate::domain_gap::{ShadowTrustObservation, ShadowTrustObserver};
use crate::license::DatasetScope;
use crate::physics_audit::{
    PhysicsLawfulnessScore, STANDARD_GRAVITY_MPS2, TrajectoryPoint, VehicleKinematics,
    audit_trajectory,
};

/// Maximum closed-loop rollout horizon admitted in a single `run_rollout` call (`UWM-10`),
/// preventing unbounded memory/CPU consumption on arbitrary `u64` tick counts.
pub const MAX_ROLLOUT_TICKS: u64 = 1_000_000;
/// Maximum number of retained source observations in a single `FrameRingBuffer` (`num_frames * frame_stride`).
pub const MAX_RING_BUFFER_SLOTS: usize = 65_536;
/// Maximum byte size of a single packed RGB8 frame (`64 MiB`), checked before allocation.
pub const MAX_RGB_FRAME_BYTES: usize = 64 * 1024 * 1024;
/// Maximum aggregate RGB byte payload held inside one `FrameRingBuffer` (`256 MiB`).
pub const MAX_RING_BUFFER_RGB_BYTES: usize = 256 * 1024 * 1024;
/// Maximum UTF-8 byte length of a frame `packet_id` or controller/source identifier.
pub const MAX_PACKET_ID_BYTES: usize = 256;
/// Maximum serialized byte size admitted by `WorldModelController::load_state` (`280 MiB`).
pub const MAX_CONTROLLER_STATE_BYTES: usize = 280 * 1024 * 1024;

const RING_STATE_MAGIC_V2: &[u8; 8] = b"FRBRING2";
const CTRL_STATE_MAGIC_V1: &[u8; 8] = b"FRBCTRL1";
const CTRL_STATE_VERSION_V1: u32 = 1;
const NANOS_PER_SEC: u128 = 1_000_000_000;

fn gcd_u128(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a.max(1)
}

fn push_len_prefixed_str(buf: &mut Vec<u8>, s: &str) {
    buf.extend_from_slice(&(s.len() as u32).to_le_bytes());
    buf.extend_from_slice(s.as_bytes());
}

fn read_u32_le(bytes: &[u8], cursor: &mut usize, ctx: &str) -> Result<u32, WorldModelError> {
    let end = cursor
        .checked_add(4)
        .ok_or_else(|| WorldModelError::ManifestCorrupt {
            detail: format!("{ctx}: cursor overflow reading u32"),
        })?;
    if end > bytes.len() {
        return Err(WorldModelError::ManifestCorrupt {
            detail: format!("{ctx}: truncated reading u32"),
        });
    }
    let val = u32::from_le_bytes(bytes[*cursor..end].try_into().expect("4 bytes"));
    *cursor = end;
    Ok(val)
}

fn read_u64_le(bytes: &[u8], cursor: &mut usize, ctx: &str) -> Result<u64, WorldModelError> {
    let end = cursor
        .checked_add(8)
        .ok_or_else(|| WorldModelError::ManifestCorrupt {
            detail: format!("{ctx}: cursor overflow reading u64"),
        })?;
    if end > bytes.len() {
        return Err(WorldModelError::ManifestCorrupt {
            detail: format!("{ctx}: truncated reading u64"),
        });
    }
    let val = u64::from_le_bytes(bytes[*cursor..end].try_into().expect("8 bytes"));
    *cursor = end;
    Ok(val)
}

fn read_u8_byte(bytes: &[u8], cursor: &mut usize, ctx: &str) -> Result<u8, WorldModelError> {
    if *cursor >= bytes.len() {
        return Err(WorldModelError::ManifestCorrupt {
            detail: format!("{ctx}: truncated reading u8"),
        });
    }
    let val = bytes[*cursor];
    *cursor += 1;
    Ok(val)
}

fn read_len_prefixed_str(
    bytes: &[u8],
    cursor: &mut usize,
    max_len: usize,
    ctx: &str,
) -> Result<String, WorldModelError> {
    let len = read_u32_le(bytes, cursor, ctx)? as usize;
    if len == 0 || len > max_len {
        return Err(WorldModelError::ManifestCorrupt {
            detail: format!("{ctx}: string length {len} outside 1..={max_len}"),
        });
    }
    let end = cursor
        .checked_add(len)
        .ok_or_else(|| WorldModelError::ManifestCorrupt {
            detail: format!("{ctx}: cursor overflow reading string"),
        })?;
    if end > bytes.len() {
        return Err(WorldModelError::ManifestCorrupt {
            detail: format!("{ctx}: truncated reading {len}-byte string"),
        });
    }
    let s = std::str::from_utf8(&bytes[*cursor..end]).map_err(|e| {
        WorldModelError::ManifestCorrupt {
            detail: format!("{ctx}: invalid UTF-8 string: {e}"),
        }
    })?;
    *cursor = end;
    Ok(s.to_owned())
}

fn checked_rgb_byte_len(width: u32, height: u32) -> Result<usize, WorldModelError> {
    if width == 0 || height == 0 {
        return Err(WorldModelError::ManifestCorrupt {
            detail: format!("RGB frame dimensions must be positive, got {width}x{height}"),
        });
    }
    let bytes = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(3))
        .ok_or_else(|| WorldModelError::ManifestCorrupt {
            detail: format!("RGB frame dimensions {width}x{height}x3 overflow usize"),
        })?;
    if bytes > MAX_RGB_FRAME_BYTES {
        return Err(WorldModelError::ManifestCorrupt {
            detail: format!(
                "RGB frame size {bytes} bytes ({width}x{height}x3) exceeds cap {MAX_RGB_FRAME_BYTES}"
            ),
        });
    }
    Ok(bytes)
}

fn compute_sample_digest(
    source_seq: u64,
    timestamp_ns: u64,
    packet_id: &str,
    features: &[f64],
    rgb: Option<&RgbFrame>,
) -> String {
    let mut hasher = BlobHasher::new();
    hasher.update(b"frob.wm.frame_sample/1\0");
    hasher.update(&source_seq.to_le_bytes());
    hasher.update(&timestamp_ns.to_le_bytes());
    hasher.update(&(packet_id.len() as u32).to_le_bytes());
    hasher.update(packet_id.as_bytes());
    hasher.update(&(features.len() as u64).to_le_bytes());
    for &v in features {
        hasher.update(&v.to_bits().to_le_bytes());
    }
    match rgb {
        Some(frame) => {
            hasher.update(&[1u8]);
            hasher.update(&frame.width.to_le_bytes());
            hasher.update(&frame.height.to_le_bytes());
            hasher.update(&(frame.pixels.len() as u64).to_le_bytes());
            hasher.update(&frame.pixels);
        }
        None => {
            hasher.update(&[0u8]);
        }
    }
    hasher.finalize().to_hex()
}

/// Exact rational clock binding vision source FPS, strided inference cadence, and control tick rate (`UWM-03`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RationalClock {
    pub vision_fps_num: u32,
    pub vision_fps_den: u32,
    pub control_hz_num: u32,
    pub control_hz_den: u32,
    pub frame_stride: usize,
}

impl RationalClock {
    pub fn new(
        vision_fps_num: u32,
        vision_fps_den: u32,
        control_hz_num: u32,
        control_hz_den: u32,
        frame_stride: usize,
    ) -> Result<Self, WorldModelError> {
        if vision_fps_num == 0
            || vision_fps_den == 0
            || control_hz_num == 0
            || control_hz_den == 0
            || frame_stride == 0
        {
            return Err(WorldModelError::ManifestCorrupt {
                detail: "RationalClock vision FPS, control Hz, and frame_stride must all be > 0"
                    .to_owned(),
            });
        }
        let clock = Self {
            vision_fps_num,
            vision_fps_den,
            control_hz_num,
            control_hz_den,
            frame_stride,
        };
        let _ = clock.control_ticks_per_window()?;
        Ok(clock)
    }

    pub fn from_spec_1to1(
        spec: &FrameWindowSpec,
        frame_stride: usize,
    ) -> Result<Self, WorldModelError> {
        Self::new(
            spec.fps_num,
            spec.fps_den,
            spec.fps_num,
            spec.fps_den,
            frame_stride,
        )
    }

    #[must_use]
    pub fn reduced_vision_hz(&self) -> (u32, u32) {
        let g = gcd_u128(
            u128::from(self.vision_fps_num),
            u128::from(self.vision_fps_den),
        ) as u32;
        (self.vision_fps_num / g, self.vision_fps_den / g)
    }

    #[must_use]
    pub fn reduced_control_hz(&self) -> (u32, u32) {
        let g = gcd_u128(
            u128::from(self.control_hz_num),
            u128::from(self.control_hz_den),
        ) as u32;
        (self.control_hz_num / g, self.control_hz_den / g)
    }

    /// Exact reduced rational `(num, den)` representing control ticks per scheduled strided window.
    /// For 8 Hz vision, stride 2, and 100 Hz control this returns `(25, 1)`.
    pub fn control_ticks_per_window(&self) -> Result<(u128, u128), WorldModelError> {
        let num = u128::from(self.control_hz_num)
            .checked_mul(u128::from(self.vision_fps_den))
            .and_then(|v| v.checked_mul(self.frame_stride as u128))
            .ok_or_else(|| WorldModelError::ManifestCorrupt {
                detail: "RationalClock control_ticks_per_window numerator overflow".to_owned(),
            })?;
        let den = u128::from(self.control_hz_den)
            .checked_mul(u128::from(self.vision_fps_num))
            .ok_or_else(|| WorldModelError::ManifestCorrupt {
                detail: "RationalClock control_ticks_per_window denominator overflow".to_owned(),
            })?;
        let g = gcd_u128(num, den);
        Ok((num / g, den / g))
    }

    #[must_use]
    pub fn control_equals_vision(&self) -> bool {
        u128::from(self.control_hz_num) * u128::from(self.vision_fps_den)
            == u128::from(self.vision_fps_num) * u128::from(self.control_hz_den)
    }

    /// Latest causal source frame index `k` whose exact source timestamp `k * v_den / v_num`
    /// does not exceed `control_tick * c_den / c_num` (never includes a future sample).
    pub fn latest_causal_source_index(&self, control_tick: u64) -> Result<u64, WorldModelError> {
        let num = u128::from(control_tick)
            .checked_mul(u128::from(self.control_hz_den))
            .and_then(|v| v.checked_mul(u128::from(self.vision_fps_num)))
            .ok_or_else(|| WorldModelError::ManifestCorrupt {
                detail: "RationalClock latest_causal_source_index numerator overflow".to_owned(),
            })?;
        let den = u128::from(self.control_hz_num)
            .checked_mul(u128::from(self.vision_fps_den))
            .ok_or_else(|| WorldModelError::ManifestCorrupt {
                detail: "RationalClock latest_causal_source_index denominator overflow".to_owned(),
            })?;
        u64::try_from(num / den).map_err(|_| WorldModelError::ManifestCorrupt {
            detail: "RationalClock latest_causal_source_index exceeds u64".to_owned(),
        })
    }

    /// Monotonic scheduled strided inference epoch at `control_tick`.
    /// Transitions whenever `control_tick * c_den / c_num` crosses a multiple of `stride * v_den / v_num`.
    pub fn inference_epoch(&self, control_tick: u64) -> Result<u64, WorldModelError> {
        let num = u128::from(control_tick)
            .checked_mul(u128::from(self.control_hz_den))
            .and_then(|v| v.checked_mul(u128::from(self.vision_fps_num)))
            .ok_or_else(|| WorldModelError::ManifestCorrupt {
                detail: "RationalClock inference_epoch numerator overflow".to_owned(),
            })?;
        let den = u128::from(self.control_hz_num)
            .checked_mul(u128::from(self.vision_fps_den))
            .and_then(|v| v.checked_mul(self.frame_stride as u128))
            .ok_or_else(|| WorldModelError::ManifestCorrupt {
                detail: "RationalClock inference_epoch denominator overflow".to_owned(),
            })?;
        u64::try_from(num / den).map_err(|_| WorldModelError::ManifestCorrupt {
            detail: "RationalClock inference_epoch exceeds u64".to_owned(),
        })
    }

    /// Exact floor nanosecond timestamp of source frame `source_index`.
    pub fn source_time_ns(&self, source_index: u64) -> Result<u64, WorldModelError> {
        let num = u128::from(source_index)
            .checked_mul(u128::from(self.vision_fps_den))
            .and_then(|v| v.checked_mul(NANOS_PER_SEC))
            .ok_or_else(|| WorldModelError::ManifestCorrupt {
                detail: "RationalClock source_time_ns overflow".to_owned(),
            })?;
        u64::try_from(num / u128::from(self.vision_fps_num)).map_err(|_| {
            WorldModelError::ManifestCorrupt {
                detail: "RationalClock source_time_ns exceeds u64".to_owned(),
            }
        })
    }

    /// Exact floor nanosecond timestamp of control tick `control_tick`.
    pub fn control_time_ns(&self, control_tick: u64) -> Result<u64, WorldModelError> {
        let num = u128::from(control_tick)
            .checked_mul(u128::from(self.control_hz_den))
            .and_then(|v| v.checked_mul(NANOS_PER_SEC))
            .ok_or_else(|| WorldModelError::ManifestCorrupt {
                detail: "RationalClock control_time_ns overflow".to_owned(),
            })?;
        u64::try_from(num / u128::from(self.control_hz_num)).map_err(|_| {
            WorldModelError::ManifestCorrupt {
                detail: "RationalClock control_time_ns exceeds u64".to_owned(),
            }
        })
    }
}

/// Packed RGB8 visual image carrying explicit `(width, height)` dimensions checked against `width * height * 3`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgbFrame {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl RgbFrame {
    pub fn new(width: u32, height: u32, pixels: Vec<u8>) -> Result<Self, WorldModelError> {
        let expected = checked_rgb_byte_len(width, height)?;
        if pixels.len() != expected {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "RGB frame byte length {} does not match {width}x{height}x3={expected}",
                    pixels.len()
                ),
            });
        }
        Ok(Self {
            width,
            height,
            pixels,
        })
    }

    #[must_use]
    pub fn digest_hex(&self) -> String {
        let mut hasher = BlobHasher::new();
        hasher.update(b"frob.wm.rgb_frame/1\0");
        hasher.update(&self.width.to_le_bytes());
        hasher.update(&self.height.to_le_bytes());
        hasher.update(&self.pixels);
        hasher.finalize().to_hex()
    }
}

/// Source identity bound into `ControllerId` so distinct sources cannot collide or reuse state (`UWM-03`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FrameSourceIdentity {
    Unspecified,
    Fixture {
        clip_digest: String,
        scope: DatasetScope,
    },
    Rendered {
        renderer: String,
        shader_hash: String,
        width: u32,
        height: u32,
    },
    KinematicGym {
        profile_digest: String,
    },
    Custom(String),
}

impl FrameSourceIdentity {
    #[must_use]
    pub fn canonical_id(&self) -> String {
        match self {
            Self::Unspecified => "unspecified".to_owned(),
            Self::Fixture { clip_digest, scope } => {
                format!("fixture:{}:{clip_digest}", scope.as_str())
            }
            Self::Rendered {
                renderer,
                shader_hash,
                width,
                height,
            } => format!("rendered:{renderer}:{shader_hash}:{width}x{height}"),
            Self::KinematicGym { profile_digest } => format!("kinematic-gym:{profile_digest}"),
            Self::Custom(id) => format!("custom:{id}"),
        }
    }

    #[must_use]
    pub fn scope(&self) -> DatasetScope {
        match self {
            Self::Fixture { scope, .. } => scope.clone(),
            Self::Unspecified
            | Self::Rendered { .. }
            | Self::KinematicGym { .. }
            | Self::Custom(_) => DatasetScope::Synthetic,
        }
    }

    pub fn validate(&self) -> Result<(), WorldModelError> {
        let cid = self.canonical_id();
        if cid.is_empty() || cid.len() > MAX_PACKET_ID_BYTES {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "frame source identity length {} outside 1..={MAX_PACKET_ID_BYTES}",
                    cid.len()
                ),
            });
        }
        Ok(())
    }
}

/// One time-stamped multimodal source observation entering `FrameRingBuffer`.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameObservation {
    pub source_seq: u64,
    pub timestamp_ns: u64,
    pub packet_id: String,
    pub features: Vec<f64>,
    pub rgb: Option<RgbFrame>,
}

/// One retained entry inside `FrameRingBuffer` with content-addressed digest.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameSample {
    pub source_seq: u64,
    pub timestamp_ns: u64,
    pub packet_id: String,
    pub features: Vec<f64>,
    pub rgb: Option<RgbFrame>,
    pub frame_digest: String,
}

/// Unified strided window extracted simultaneously for feature vectors and RGB frames.
#[derive(Debug, Clone, PartialEq)]
pub struct ExtractedWindow {
    pub features: Vec<Vec<f64>>,
    pub rgb_frames: Option<Vec<RgbFrame>>,
    pub rgb_dimensions: Option<(u32, u32)>,
    pub source_seqs: Vec<u64>,
    pub timestamps_ns: Vec<u64>,
    pub packet_ids: Vec<String>,
    pub frame_digests: Vec<String>,
    pub rgb_digests: Vec<String>,
    pub padded: bool,
    pub pad_policy: PadPolicy,
    pub stride: usize,
    pub window_digest: String,
}

/// Manifest-sized rolling multimodal frame ring buffer with deterministic save/load replay identity (`UWM-03`).
#[derive(Debug, Clone, PartialEq)]
pub struct FrameRingBuffer {
    pub spec: FrameWindowSpec,
    pub frame_stride: usize,
    frames: VecDeque<FrameSample>,
    pub tick_counter: u64,
    pub episode_id: u64,
    rgb_mode: Option<bool>,
    feat_width: Option<usize>,
    last_source_seq: Option<u64>,
    last_timestamp_ns: Option<u64>,
}

impl FrameRingBuffer {
    pub fn new(spec: FrameWindowSpec, frame_stride: usize) -> Result<Self, WorldModelError> {
        if spec.num_frames == 0
            || frame_stride == 0
            || spec.fps_num == 0
            || spec.fps_den == 0
            || spec.width == 0
            || spec.height == 0
        {
            return Err(WorldModelError::ManifestCorrupt {
                detail: "FrameWindowSpec num_frames, fps_num, fps_den, width, height, and frame_stride must be > 0"
                    .to_owned(),
            });
        }
        let max_keep = spec.num_frames.checked_mul(frame_stride).ok_or_else(|| {
            WorldModelError::ManifestCorrupt {
                detail: "FrameRingBuffer capacity num_frames * frame_stride overflows usize"
                    .to_owned(),
            }
        })?;
        if max_keep > MAX_RING_BUFFER_SLOTS {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "FrameRingBuffer capacity {max_keep} exceeds cap {MAX_RING_BUFFER_SLOTS}"
                ),
            });
        }
        let _ = checked_rgb_byte_len(spec.width, spec.height)?;
        Ok(Self {
            spec,
            frame_stride,
            frames: VecDeque::new(),
            tick_counter: 0,
            episode_id: 0,
            rgb_mode: None,
            feat_width: None,
            last_source_seq: None,
            last_timestamp_ns: None,
        })
    }

    #[must_use]
    pub fn capacity_slots(&self) -> usize {
        self.spec
            .num_frames
            .checked_mul(self.frame_stride)
            .unwrap_or(self.spec.num_frames)
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.frames.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    #[must_use]
    pub fn has_rgb(&self) -> bool {
        self.rgb_mode == Some(true)
    }

    /// Push one complete multimodal observation (features + optional RGB + sequence/timing/packet ID),
    /// retaining at most `num_frames * frame_stride` bounded entries.
    pub fn push_observation(&mut self, obs: FrameObservation) -> Result<(), WorldModelError> {
        if obs.features.is_empty() || obs.features.iter().any(|v| !v.is_finite()) {
            return Err(WorldModelError::WorkerFault {
                detail: "frame must be non-empty and finite".to_owned(),
            });
        }
        if obs.packet_id.is_empty() || obs.packet_id.len() > MAX_PACKET_ID_BYTES {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "frame packet_id length {} outside 1..={MAX_PACKET_ID_BYTES}",
                    obs.packet_id.len()
                ),
            });
        }
        if let Some(expected_w) = self.feat_width
            && expected_w != obs.features.len()
        {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "frame width mismatch: expected {expected_w}, got {}",
                    obs.features.len()
                ),
            });
        }
        if let Some(prev_seq) = self.last_source_seq
            && obs.source_seq <= prev_seq
        {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "source frame sequence must be strictly increasing: prev={prev_seq}, got={}",
                    obs.source_seq
                ),
            });
        }
        if let Some(prev_ts) = self.last_timestamp_ns
            && obs.timestamp_ns < prev_ts
        {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "source frame timestamp must be non-decreasing: prev={prev_ts}ns, got={}ns",
                    obs.timestamp_ns
                ),
            });
        }

        let obs_has_rgb = obs.rgb.is_some();
        if let Some(expected_rgb) = self.rgb_mode
            && expected_rgb != obs_has_rgb
        {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "cannot mix RGB-present ({obs_has_rgb}) and RGB-absent ({expected_rgb}) observations in one episode"
                ),
            });
        }

        let max_keep = self.capacity_slots();
        if let Some(ref rgb) = obs.rgb {
            let expected_bytes = checked_rgb_byte_len(rgb.width, rgb.height)?;
            if rgb.width != self.spec.width || rgb.height != self.spec.height {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: format!(
                        "RGB frame shape {}x{} does not match manifest {}x{}",
                        rgb.width, rgb.height, self.spec.width, self.spec.height
                    ),
                });
            }
            if rgb.pixels.len() != expected_bytes {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: format!(
                        "RGB frame byte length {} does not match {}x{}x3={expected_bytes}",
                        rgb.pixels.len(),
                        rgb.width,
                        rgb.height
                    ),
                });
            }
            let max_rgb_total = max_keep.checked_mul(expected_bytes).ok_or_else(|| {
                WorldModelError::ManifestCorrupt {
                    detail: "RGB ring buffer capacity bytes overflow usize".to_owned(),
                }
            })?;
            if max_rgb_total > MAX_RING_BUFFER_RGB_BYTES {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: format!(
                        "RGB ring buffer footprint {max_rgb_total} bytes exceeds cap {MAX_RING_BUFFER_RGB_BYTES}"
                    ),
                });
            }
        }

        let frame_digest = compute_sample_digest(
            obs.source_seq,
            obs.timestamp_ns,
            &obs.packet_id,
            &obs.features,
            obs.rgb.as_ref(),
        );
        self.feat_width = Some(obs.features.len());
        self.rgb_mode = Some(obs_has_rgb);
        self.last_source_seq = Some(obs.source_seq);
        self.last_timestamp_ns = Some(obs.timestamp_ns);
        self.frames.push_back(FrameSample {
            source_seq: obs.source_seq,
            timestamp_ns: obs.timestamp_ns,
            packet_id: obs.packet_id,
            features: obs.features,
            rgb: obs.rgb,
            frame_digest,
        });
        while self.frames.len() > max_keep {
            self.frames.pop_front();
        }
        self.tick_counter += 1;
        Ok(())
    }

    /// Push one finite feature-only frame vector, keeping at most `num_frames * frame_stride` history.
    pub fn push_frame(&mut self, frame: Vec<f64>) -> Result<(), WorldModelError> {
        let seq = self.tick_counter;
        let clock = RationalClock::from_spec_1to1(&self.spec, self.frame_stride)?;
        let ts_ns = clock.source_time_ns(seq)?;
        self.push_observation(FrameObservation {
            source_seq: seq,
            timestamp_ns: ts_ns,
            packet_id: format!("frame:{seq}"),
            features: frame,
            rgb: None,
        })
    }

    /// Clear all episode history cleanly so ring buffer state (features + RGB + counters) never leaks across episodes.
    pub fn reset_episode(&mut self) {
        self.frames.clear();
        self.tick_counter = 0;
        self.episode_id += 1;
        self.rgb_mode = None;
        self.feat_width = None;
        self.last_source_seq = None;
        self.last_timestamp_ns = None;
    }

    /// Extract a unified strided window of exact length `spec.num_frames` using one bounded
    /// selection rule (`k - j * frame_stride` in chronological order for valid `j`, bounded by
    /// `spec.num_frames`) across BOTH features and RGB frames, enforcing `FROB-REF-515`
    /// unless `spec.pad_policy == PadPolicy::RepeatFirst`.
    pub fn extract_aligned_window(&self) -> Result<ExtractedWindow, WorldModelError> {
        let req = self.spec.num_frames;
        let stride = self.frame_stride;
        // Stride is measured in source frames. A lost off-stride packet must
        // not change the phase, and RepeatFirst only fills the leading prefix.
        let mut picked: Vec<&FrameSample> = Vec::with_capacity(req);
        for sample in self.frames.iter().rev() {
            if let Some(newer) = picked.last() {
                let Some(target) = newer.source_seq.checked_sub(stride as u64) else {
                    break;
                };
                if sample.source_seq > target {
                    continue;
                }
                if sample.source_seq < target {
                    return Err(WorldModelError::FrameWindowShort {
                        observed: picked.len(),
                        required: req,
                        detail: format!(
                            "missing interior source frame {target} at stride {stride}"
                        ),
                    });
                }
            }
            picked.push(sample);
            if picked.len() == req {
                break;
            }
        }
        picked.reverse();

        let padded = if picked.len() < req {
            match self.spec.pad_policy {
                PadPolicy::RefuseShort => {
                    return Err(WorldModelError::FrameWindowShort {
                        observed: picked.len(),
                        required: req,
                        detail: "ring buffer shorter than manifest window without repeat-first pad policy"
                            .to_owned(),
                    });
                }
                PadPolicy::RepeatFirst => {
                    let Some(&first) = picked.first() else {
                        return Err(WorldModelError::FrameWindowShort {
                            observed: 0,
                            required: req,
                            detail: "ring buffer is completely empty".to_owned(),
                        });
                    };
                    let deficit = req - picked.len();
                    let mut padded_refs = Vec::with_capacity(req);
                    for _ in 0..deficit {
                        padded_refs.push(first);
                    }
                    padded_refs.extend(picked);
                    picked = padded_refs;
                    true
                }
            }
        } else {
            false
        };

        let mut features = Vec::with_capacity(req);
        let mut source_seqs = Vec::with_capacity(req);
        let mut timestamps_ns = Vec::with_capacity(req);
        let mut packet_ids = Vec::with_capacity(req);
        let mut frame_digests = Vec::with_capacity(req);
        let mut rgb_digests = Vec::with_capacity(req);
        let expect_rgb = self.rgb_mode == Some(true);
        let mut rgb_frames = if expect_rgb {
            Some(Vec::with_capacity(req))
        } else {
            None
        };

        for sample in &picked {
            features.push(sample.features.clone());
            source_seqs.push(sample.source_seq);
            timestamps_ns.push(sample.timestamp_ns);
            packet_ids.push(sample.packet_id.clone());
            frame_digests.push(sample.frame_digest.clone());
            if let Some(ref mut rgb_out) = rgb_frames {
                let rgb = sample
                    .rgb
                    .as_ref()
                    .ok_or_else(|| WorldModelError::ManifestCorrupt {
                        detail: "internal ring invariant violated: missing RGB frame in RGB mode"
                            .to_owned(),
                    })?;
                rgb_digests.push(rgb.digest_hex());
                rgb_out.push(rgb.clone());
            }
        }

        let mut hasher = BlobHasher::new();
        hasher.update(b"frob.wm.aligned_window/1\0");
        hasher.update(&[match self.spec.pad_policy {
            PadPolicy::RefuseShort => 0u8,
            PadPolicy::RepeatFirst => 1u8,
        }]);
        hasher.update(&(stride as u64).to_le_bytes());
        hasher.update(&[u8::from(padded)]);
        hasher.update(&(req as u64).to_le_bytes());
        for i in 0..req {
            hasher.update(&source_seqs[i].to_le_bytes());
            hasher.update(&timestamps_ns[i].to_le_bytes());
            hasher.update(&(packet_ids[i].len() as u32).to_le_bytes());
            hasher.update(packet_ids[i].as_bytes());
            hasher.update(frame_digests[i].as_bytes());
        }
        let window_digest = hasher.finalize().to_hex();

        Ok(ExtractedWindow {
            features,
            rgb_dimensions: if expect_rgb {
                Some((self.spec.width, self.spec.height))
            } else {
                None
            },
            rgb_frames,
            source_seqs,
            timestamps_ns,
            packet_ids,
            frame_digests,
            rgb_digests,
            padded,
            pad_policy: self.spec.pad_policy,
            stride,
            window_digest,
        })
    }

    /// Extract a strided feature window of exact length `spec.num_frames`, enforcing `FROB-REF-515`
    /// unless `spec.pad_policy == PadPolicy::RepeatFirst`.
    pub fn extract_window(&self) -> Result<Vec<Vec<f64>>, WorldModelError> {
        Ok(self.extract_aligned_window()?.features)
    }

    /// Deterministic versioned (`FRBRING2`) binary checkpoint serialization capturing full
    /// multimodal ring history (features, optional RGB frames, sequence numbers, timestamps,
    /// packet IDs, and episode counters).
    #[must_use]
    pub fn save_state(&self) -> Vec<u8> {
        let mut out = Vec::new();
        // Fixed 73-byte prefix preserves offsets for stored_frames [57..65] and feat_width [65..73].
        out.extend_from_slice(RING_STATE_MAGIC_V2);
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
        let feat_width = self.feat_width.unwrap_or(0);
        out.extend_from_slice(&(feat_width as u64).to_le_bytes());
        // V2 multimodal extension header.
        let rgb_mode_byte = match self.rgb_mode {
            None => 0u8,
            Some(false) => 1u8,
            Some(true) => 2u8,
        };
        out.push(rgb_mode_byte);
        match self.last_source_seq {
            Some(seq) => {
                out.push(1u8);
                out.extend_from_slice(&seq.to_le_bytes());
            }
            None => {
                out.push(0u8);
                out.extend_from_slice(&0u64.to_le_bytes());
            }
        }
        match self.last_timestamp_ns {
            Some(ts) => {
                out.push(1u8);
                out.extend_from_slice(&ts.to_le_bytes());
            }
            None => {
                out.push(0u8);
                out.extend_from_slice(&0u64.to_le_bytes());
            }
        }
        for sample in &self.frames {
            out.extend_from_slice(&sample.source_seq.to_le_bytes());
            out.extend_from_slice(&sample.timestamp_ns.to_le_bytes());
            push_len_prefixed_str(&mut out, &sample.packet_id);
            for &v in &sample.features {
                out.extend_from_slice(&v.to_bits().to_le_bytes());
            }
            if let Some(ref rgb) = sample.rgb {
                out.extend_from_slice(&rgb.width.to_le_bytes());
                out.extend_from_slice(&rgb.height.to_le_bytes());
                out.extend_from_slice(&rgb.pixels);
            }
        }
        out
    }

    /// Restore a `FrameRingBuffer` from versioned `FRBRING2` `save_state()` bytes, checking all
    /// dimensions and bounds before any allocation.
    pub fn load_state(bytes: &[u8]) -> Result<Self, WorldModelError> {
        let base_header_len = 8 + 8 + 8 + 4 * 4 + 1 + 8 * 4; // 73
        let v2_ext_len = 1 + (1 + 8) + (1 + 8); // 19
        let header_len = base_header_len + v2_ext_len; // 92
        if bytes.len() < header_len || &bytes[0..8] != RING_STATE_MAGIC_V2 {
            return Err(WorldModelError::ManifestCorrupt {
                detail: "invalid or incompatible FrameRingBuffer checkpoint version/length (expected FRBRING2)"
                    .to_owned(),
            });
        }
        let mut cursor = 8usize;
        let num_frames = usize::try_from(read_u64_le(bytes, &mut cursor, "ring.num_frames")?)
            .map_err(|_| WorldModelError::ManifestCorrupt {
                detail: "ring buffer checkpoint num_frames overflow".to_owned(),
            })?;
        let frame_stride = usize::try_from(read_u64_le(bytes, &mut cursor, "ring.frame_stride")?)
            .map_err(|_| WorldModelError::ManifestCorrupt {
            detail: "ring buffer checkpoint frame_stride overflow".to_owned(),
        })?;
        let fps_num = read_u32_le(bytes, &mut cursor, "ring.fps_num")?;
        let fps_den = read_u32_le(bytes, &mut cursor, "ring.fps_den")?;
        let width_px = read_u32_le(bytes, &mut cursor, "ring.width")?;
        let height_px = read_u32_le(bytes, &mut cursor, "ring.height")?;
        let pad_policy = match read_u8_byte(bytes, &mut cursor, "ring.pad_policy")? {
            0 => PadPolicy::RefuseShort,
            1 => PadPolicy::RepeatFirst,
            other => {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: format!("invalid pad_policy byte {other}"),
                });
            }
        };
        let tick_counter = read_u64_le(bytes, &mut cursor, "ring.tick_counter")?;
        let episode_id = read_u64_le(bytes, &mut cursor, "ring.episode_id")?;
        let stored_frames = usize::try_from(read_u64_le(bytes, &mut cursor, "ring.stored_frames")?)
            .map_err(|_| WorldModelError::ManifestCorrupt {
                detail: "ring buffer checkpoint stored_frames overflow".to_owned(),
            })?;
        let feat_width = usize::try_from(read_u64_le(bytes, &mut cursor, "ring.feat_width")?)
            .map_err(|_| WorldModelError::ManifestCorrupt {
                detail: "ring buffer checkpoint feat_width overflow".to_owned(),
            })?;
        let rgb_mode = match read_u8_byte(bytes, &mut cursor, "ring.rgb_mode")? {
            0 => None,
            1 => Some(false),
            2 => Some(true),
            other => {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: format!("invalid ring rgb_mode byte {other}"),
                });
            }
        };
        let has_last_seq = read_u8_byte(bytes, &mut cursor, "ring.has_last_seq")?;
        let last_seq_raw = read_u64_le(bytes, &mut cursor, "ring.last_seq")?;
        let last_source_seq = match has_last_seq {
            0 => None,
            1 => Some(last_seq_raw),
            other => {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: format!("invalid ring last_source_seq tag {other}"),
                });
            }
        };
        let has_last_ts = read_u8_byte(bytes, &mut cursor, "ring.has_last_ts")?;
        let last_ts_raw = read_u64_le(bytes, &mut cursor, "ring.last_ts")?;
        let last_timestamp_ns = match has_last_ts {
            0 => None,
            1 => Some(last_ts_raw),
            other => {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: format!("invalid ring last_timestamp_ns tag {other}"),
                });
            }
        };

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
        let max_keep = rb.capacity_slots();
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
        if stored_frames == 0 && rgb_mode.is_some() {
            return Err(WorldModelError::ManifestCorrupt {
                detail: "empty ring buffer checkpoint cannot declare active rgb_mode".to_owned(),
            });
        }
        if stored_frames > 0 && rgb_mode.is_none() {
            return Err(WorldModelError::ManifestCorrupt {
                detail: "non-empty ring buffer checkpoint missing rgb_mode".to_owned(),
            });
        }

        let rgb_bytes_per_frame = if rgb_mode == Some(true) {
            let b = checked_rgb_byte_len(width_px, height_px)?;
            let total_rgb =
                stored_frames
                    .checked_mul(b)
                    .ok_or_else(|| WorldModelError::ManifestCorrupt {
                        detail: "ring buffer checkpoint total RGB bytes overflow".to_owned(),
                    })?;
            if total_rgb > MAX_RING_BUFFER_RGB_BYTES {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: format!(
                        "ring buffer checkpoint RGB bytes {total_rgb} exceed cap {MAX_RING_BUFFER_RGB_BYTES}"
                    ),
                });
            }
            b
        } else {
            0usize
        };

        // Check minimum required payload bytes BEFORE any allocation (16B seq+ts, 4B+1B packet_id,
        // feat_width*8B features, and optional 8B dims + rgb_bytes_per_frame).
        let feat_bytes =
            feat_width
                .checked_mul(8)
                .ok_or_else(|| WorldModelError::ManifestCorrupt {
                    detail: "ring buffer checkpoint feature byte size overflow".to_owned(),
                })?;
        let rgb_entry_bytes = if rgb_mode == Some(true) {
            8usize.checked_add(rgb_bytes_per_frame).ok_or_else(|| {
                WorldModelError::ManifestCorrupt {
                    detail: "ring buffer checkpoint rgb entry size overflow".to_owned(),
                }
            })?
        } else {
            0usize
        };
        let min_entry_bytes = 21usize
            .checked_add(feat_bytes)
            .and_then(|v| v.checked_add(rgb_entry_bytes))
            .ok_or_else(|| WorldModelError::ManifestCorrupt {
                detail: "ring buffer checkpoint per-frame size overflow".to_owned(),
            })?;
        let min_payload = stored_frames.checked_mul(min_entry_bytes).ok_or_else(|| {
            WorldModelError::ManifestCorrupt {
                detail: "ring buffer checkpoint total payload size overflow".to_owned(),
            }
        })?;
        let min_total =
            cursor
                .checked_add(min_payload)
                .ok_or_else(|| WorldModelError::ManifestCorrupt {
                    detail: "ring buffer checkpoint total byte length overflow".to_owned(),
                })?;
        if bytes.len() < min_total {
            return Err(WorldModelError::ManifestCorrupt {
                detail: "ring buffer checkpoint payload truncated before checked minimum size"
                    .to_owned(),
            });
        }

        let mut frames = VecDeque::with_capacity(stored_frames);
        let mut prev_seq: Option<u64> = None;
        let mut prev_ts: Option<u64> = None;
        for _ in 0..stored_frames {
            let source_seq = read_u64_le(bytes, &mut cursor, "ring.sample.source_seq")?;
            let timestamp_ns = read_u64_le(bytes, &mut cursor, "ring.sample.timestamp_ns")?;
            if let Some(ps) = prev_seq
                && source_seq <= ps
            {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: "ring buffer checkpoint frame source_seq is not strictly increasing"
                        .to_owned(),
                });
            }
            if let Some(pt) = prev_ts
                && timestamp_ns < pt
            {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: "ring buffer checkpoint frame timestamp_ns is decreasing".to_owned(),
                });
            }
            let packet_id =
                read_len_prefixed_str(bytes, &mut cursor, MAX_PACKET_ID_BYTES, "ring.packet_id")?;
            let feat_end =
                cursor
                    .checked_add(feat_bytes)
                    .ok_or_else(|| WorldModelError::ManifestCorrupt {
                        detail: "ring buffer checkpoint feature cursor overflow".to_owned(),
                    })?;
            if feat_end > bytes.len() {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: "ring buffer checkpoint truncated inside feature vector".to_owned(),
                });
            }
            let mut row = Vec::with_capacity(feat_width);
            for _ in 0..feat_width {
                let v = f64::from_bits(read_u64_le(bytes, &mut cursor, "ring.feature")?);
                if !v.is_finite() {
                    return Err(WorldModelError::ManifestCorrupt {
                        detail: "non-finite float in ring buffer checkpoint".to_owned(),
                    });
                }
                row.push(v);
            }
            let rgb = if rgb_mode == Some(true) {
                let rw = read_u32_le(bytes, &mut cursor, "ring.rgb.width")?;
                let rh = read_u32_le(bytes, &mut cursor, "ring.rgb.height")?;
                if rw != width_px || rh != height_px {
                    return Err(WorldModelError::ManifestCorrupt {
                        detail: format!(
                            "ring checkpoint RGB dims {rw}x{rh} mismatch spec {width_px}x{height_px}"
                        ),
                    });
                }
                let rgb_end = cursor.checked_add(rgb_bytes_per_frame).ok_or_else(|| {
                    WorldModelError::ManifestCorrupt {
                        detail: "ring checkpoint RGB cursor overflow".to_owned(),
                    }
                })?;
                if rgb_end > bytes.len() {
                    return Err(WorldModelError::ManifestCorrupt {
                        detail: "ring checkpoint truncated inside RGB frame payload".to_owned(),
                    });
                }
                let pixels = bytes[cursor..rgb_end].to_vec();
                cursor = rgb_end;
                Some(RgbFrame::new(rw, rh, pixels)?)
            } else {
                None
            };
            let frame_digest =
                compute_sample_digest(source_seq, timestamp_ns, &packet_id, &row, rgb.as_ref());
            prev_seq = Some(source_seq);
            prev_ts = Some(timestamp_ns);
            frames.push_back(FrameSample {
                source_seq,
                timestamp_ns,
                packet_id,
                features: row,
                rgb,
                frame_digest,
            });
        }
        if cursor != bytes.len() {
            return Err(WorldModelError::ManifestCorrupt {
                detail: "ring buffer checkpoint has trailing bytes".to_owned(),
            });
        }
        if stored_frames == 0 && (last_source_seq.is_some() || last_timestamp_ns.is_some()) {
            return Err(WorldModelError::ManifestCorrupt {
                detail: "empty ring buffer checkpoint cannot declare last_source_seq or last_timestamp_ns"
                    .to_owned(),
            });
        }
        if stored_frames > 0 && (last_source_seq != prev_seq || last_timestamp_ns != prev_ts) {
            return Err(WorldModelError::ManifestCorrupt {
                detail:
                    "ring buffer checkpoint last sequence/timestamp inconsistent with stored tail"
                        .to_owned(),
            });
        }
        rb.frames = frames;
        rb.tick_counter = tick_counter;
        rb.episode_id = episode_id;
        rb.rgb_mode = rgb_mode;
        rb.feat_width = (stored_frames > 0).then_some(feat_width);
        rb.last_source_seq = last_source_seq;
        rb.last_timestamp_ns = last_timestamp_ns;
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
    pub model_weight_id: String,
    model_weight_id_explicit: bool,
    pub head_weight_id: String,
    pub layer_tag: String,
    pub frame_source: FrameSourceIdentity,
    pub clock: RationalClock,
    pub ring: FrameRingBuffer,
    pub head: DenseLayer,
    pub shield: ShieldLimits,
    pub shield_interventions: u64,
    pub control_tick: u64,
    pub inference_count: u64,
    last_observed_source_index: Option<u64>,
    last_inference_epoch: Option<u64>,
    held_residual: Option<[f64; 3]>,
    last_window_source_seqs: Vec<u64>,
    last_window_frame_digests: Vec<String>,
    last_window_padded: bool,
    last_window_digest: String,
    backend: Option<Arc<dyn WorldModelBackend>>,
    tap_layers: Vec<String>,
    seed: u64,
}

impl fmt::Debug for WorldModelController {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WorldModelController")
            .field("model_id", &self.model_id)
            .field("model_weight_id", &self.model_weight_id)
            .field("head_weight_id", &self.head_weight_id)
            .field("layer_tag", &self.layer_tag)
            .field("frame_source", &self.frame_source)
            .field("clock", &self.clock)
            .field("ring", &self.ring)
            .field("head", &self.head)
            .field("shield", &self.shield)
            .field("shield_interventions", &self.shield_interventions)
            .field("control_tick", &self.control_tick)
            .field("inference_count", &self.inference_count)
            .field(
                "last_observed_source_index",
                &self.last_observed_source_index,
            )
            .field("last_inference_epoch", &self.last_inference_epoch)
            .field("held_residual", &self.held_residual)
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
            model_weight_id: self.model_weight_id.clone(),
            model_weight_id_explicit: self.model_weight_id_explicit,
            head_weight_id: self.head_weight_id.clone(),
            layer_tag: self.layer_tag.clone(),
            frame_source: self.frame_source.clone(),
            clock: self.clock,
            ring: self.ring.clone(),
            head: self.head.clone(),
            shield: self.shield,
            shield_interventions: self.shield_interventions,
            control_tick: self.control_tick,
            inference_count: self.inference_count,
            last_observed_source_index: self.last_observed_source_index,
            last_inference_epoch: self.last_inference_epoch,
            held_residual: self.held_residual,
            last_window_source_seqs: self.last_window_source_seqs.clone(),
            last_window_frame_digests: self.last_window_frame_digests.clone(),
            last_window_padded: self.last_window_padded,
            last_window_digest: self.last_window_digest.clone(),
            backend: self.backend.clone(),
            tap_layers: self.tap_layers.clone(),
            seed: self.seed,
        }
    }
}

impl PartialEq for WorldModelController {
    fn eq(&self, other: &Self) -> bool {
        self.model_id == other.model_id
            && self.model_weight_id == other.model_weight_id
            && self.model_weight_id_explicit == other.model_weight_id_explicit
            && self.head_weight_id == other.head_weight_id
            && self.layer_tag == other.layer_tag
            && self.frame_source == other.frame_source
            && self.clock == other.clock
            && self.ring == other.ring
            && self.head == other.head
            && self.shield == other.shield
            && self.shield_interventions == other.shield_interventions
            && self.control_tick == other.control_tick
            && self.inference_count == other.inference_count
            && self.last_observed_source_index == other.last_observed_source_index
            && self.last_inference_epoch == other.last_inference_epoch
            && self.held_residual == other.held_residual
            && self.last_window_source_seqs == other.last_window_source_seqs
            && self.last_window_frame_digests == other.last_window_frame_digests
            && self.last_window_padded == other.last_window_padded
            && self.last_window_digest == other.last_window_digest
            && self.backend.as_ref().map(|b| b.backend_id())
                == other.backend.as_ref().map(|b| b.backend_id())
            && self.tap_layers == other.tap_layers
            && self.seed == other.seed
    }
}

/// One rollout tick output with explicit safety-shield flag, cadence telemetry, and window digests.
#[derive(Debug, Clone, PartialEq)]
pub struct ControllerTickOutput {
    pub tick: u64,
    pub command: VehicleActionCmd,
    pub shield_intervened: bool,
    pub inference_ran: bool,
    pub inference_epoch: u64,
    pub window_source_seqs: Vec<u64>,
    pub window_frame_digests: Vec<String>,
    pub window_padded: bool,
    pub window_digest: String,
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
        let clock = RationalClock::from_spec_1to1(&spec, frame_stride)?;
        let ring = FrameRingBuffer::new(spec, frame_stride)?;
        let model_weight_id = model_id.clone();
        Ok(Self {
            model_id,
            model_weight_id,
            model_weight_id_explicit: false,
            head_weight_id,
            layer_tag: "policy".to_owned(),
            frame_source: FrameSourceIdentity::Unspecified,
            clock,
            ring,
            head,
            shield,
            shield_interventions: 0,
            control_tick: 0,
            inference_count: 0,
            last_observed_source_index: None,
            last_inference_epoch: None,
            held_residual: None,
            last_window_source_seqs: Vec::new(),
            last_window_frame_digests: Vec::new(),
            last_window_padded: false,
            last_window_digest: String::new(),
            backend: None,
            tap_layers: Vec::new(),
            seed: 0,
        })
    }

    /// Explicitly bind the content-addressed backbone `model_weight_id` into `ControllerId`.
    pub fn with_model_weight_id(
        mut self,
        model_weight_id: impl Into<String>,
    ) -> Result<Self, WorldModelError> {
        let wid = model_weight_id.into();
        if wid.is_empty() || wid.len() > MAX_PACKET_ID_BYTES {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "model_weight_id length {} outside 1..={MAX_PACKET_ID_BYTES}",
                    wid.len()
                ),
            });
        }
        if let Some(ref backend) = self.backend
            && backend.model_weight_id().as_str() != wid
        {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "model_weight_id `{wid}` conflicts with attached backend weight `{}`",
                    backend.model_weight_id().as_str()
                ),
            });
        }
        self.model_weight_id = wid;
        self.model_weight_id_explicit = true;
        Ok(self)
    }

    /// Bind the actual frame source identity into `ControllerId` so distinct sources never reuse
    /// controller identity or checkpoint history.
    pub fn with_frame_source(
        mut self,
        source: FrameSourceIdentity,
    ) -> Result<Self, WorldModelError> {
        source.validate()?;
        self.frame_source = source;
        Ok(self)
    }

    /// Configure the exact rational control tick rate (`control_hz_num / control_hz_den` Hz)
    /// against the manifest vision rate and `frame_stride` (`UWM-03`).
    pub fn with_control_clock(
        mut self,
        control_hz_num: u32,
        control_hz_den: u32,
    ) -> Result<Self, WorldModelError> {
        self.clock = RationalClock::new(
            self.ring.spec.fps_num,
            self.ring.spec.fps_den,
            control_hz_num,
            control_hz_den,
            self.ring.frame_stride,
        )?;
        Ok(self)
    }

    /// Validate that an attached backend's `window_spec()` and `model_weight_id()` agree with
    /// this controller's manifest and identity contract.
    pub fn validate_backend_contract(&self) -> Result<(), WorldModelError> {
        let Some(ref backend) = self.backend else {
            return Ok(());
        };
        let bspec = backend.window_spec();
        let cspec = &self.ring.spec;
        let fps_match = u128::from(bspec.fps_num) * u128::from(cspec.fps_den)
            == u128::from(cspec.fps_num) * u128::from(bspec.fps_den);
        if bspec.num_frames != cspec.num_frames
            || bspec.width != cspec.width
            || bspec.height != cspec.height
            || bspec.pad_policy != cspec.pad_policy
            || !fps_match
        {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "attached backend window_spec `{}` disagrees with controller manifest `{}`",
                    bspec.descriptor(),
                    cspec.descriptor()
                ),
            });
        }
        let bwid = backend.model_weight_id().as_str();
        if self.model_weight_id_explicit && self.model_weight_id != bwid {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "attached backend weight `{bwid}` disagrees with bound model_weight_id `{}`",
                    self.model_weight_id
                ),
            });
        }
        Ok(())
    }

    /// Attach a real `WorldModelBackend`, validating its `window_spec()` and `model_weight_id()` immediately.
    pub fn try_with_backend(
        mut self,
        backend: Arc<dyn WorldModelBackend>,
        tap_layers: Vec<String>,
        seed: u64,
    ) -> Result<Self, WorldModelError> {
        let bwid = backend.model_weight_id().as_str().to_owned();
        if self.model_weight_id_explicit && self.model_weight_id != bwid {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "attached backend weight `{bwid}` disagrees with bound model_weight_id `{}`",
                    self.model_weight_id
                ),
            });
        }
        self.model_weight_id = bwid;
        self.backend = Some(backend);
        self.tap_layers = tap_layers;
        self.seed = seed;
        self.validate_backend_contract()?;
        Ok(self)
    }

    /// Attach a real `WorldModelBackend` (`SubprocessWorldModel` or `SyntheticMockWorldModel`)
    /// so scheduled inference ticks run live world-model window inference before the residual
    /// action head and kinematic safety shield. Contract mismatches are also enforced on every tick.
    #[must_use]
    pub fn with_backend(
        mut self,
        backend: Arc<dyn WorldModelBackend>,
        tap_layers: Vec<String>,
        seed: u64,
    ) -> Self {
        if !self.model_weight_id_explicit {
            self.model_weight_id = backend.model_weight_id().as_str().to_owned();
        }
        self.backend = Some(backend);
        self.tap_layers = tap_layers;
        self.seed = seed;
        self
    }

    /// Clear all episode history (features + RGB + cadence counters + held residual) cleanly.
    pub fn reset_episode(&mut self) {
        self.ring.reset_episode();
        self.shield_interventions = 0;
        self.control_tick = 0;
        self.inference_count = 0;
        self.last_observed_source_index = None;
        self.last_inference_epoch = None;
        self.held_residual = None;
        self.last_window_source_seqs.clear();
        self.last_window_frame_digests.clear();
        self.last_window_padded = false;
        self.last_window_digest.clear();
    }

    /// Content-addressed `ControllerId` binding `(model_id, model_weight_id, head_weight_id,
    /// frame_source, spec dims/num_frames/pad_policy, rational vision & control clock, stride, layer_tag)` (`UWM-03`).
    #[must_use]
    pub fn controller_id(&self) -> String {
        let effective_weight_id = self
            .backend
            .as_ref()
            .map_or(self.model_weight_id.as_str(), |b| {
                b.model_weight_id().as_str()
            });
        let (v_num, v_den) = self.clock.reduced_vision_hz();
        let (c_num, c_den) = self.clock.reduced_control_hz();
        let source_id = self.frame_source.canonical_id();
        let mut preimage = Vec::new();
        push_len_prefixed_str(&mut preimage, &self.model_id);
        push_len_prefixed_str(&mut preimage, effective_weight_id);
        push_len_prefixed_str(&mut preimage, &self.head_weight_id);
        push_len_prefixed_str(&mut preimage, &source_id);
        push_len_prefixed_str(&mut preimage, &self.layer_tag);
        preimage.extend_from_slice(&(self.ring.spec.num_frames as u64).to_le_bytes());
        preimage.extend_from_slice(&(self.ring.frame_stride as u64).to_le_bytes());
        preimage.extend_from_slice(&self.ring.spec.width.to_le_bytes());
        preimage.extend_from_slice(&self.ring.spec.height.to_le_bytes());
        preimage.push(match self.ring.spec.pad_policy {
            PadPolicy::RefuseShort => 0,
            PadPolicy::RepeatFirst => 1,
        });
        preimage.extend_from_slice(&v_num.to_le_bytes());
        preimage.extend_from_slice(&v_den.to_le_bytes());
        preimage.extend_from_slice(&c_num.to_le_bytes());
        preimage.extend_from_slice(&c_den.to_le_bytes());
        format!(
            "ctrl:{}",
            domain_hash_hex("frob.wm.controller/2", &preimage)
        )
    }

    /// Versioned (`FRBCTRL1`) deterministic binary checkpoint capturing complete controller state:
    /// identity binding, rational clock, cadence counters, held residual, last window digests,
    /// full multimodal ring buffer (`FRBRING2`), and trailing BLAKE3 integrity tag.
    #[must_use]
    pub fn save_state(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(CTRL_STATE_MAGIC_V1);
        out.extend_from_slice(&CTRL_STATE_VERSION_V1.to_le_bytes());
        push_len_prefixed_str(&mut out, &self.controller_id());
        push_len_prefixed_str(&mut out, &self.frame_source.canonical_id());
        out.extend_from_slice(&self.clock.vision_fps_num.to_le_bytes());
        out.extend_from_slice(&self.clock.vision_fps_den.to_le_bytes());
        out.extend_from_slice(&self.clock.control_hz_num.to_le_bytes());
        out.extend_from_slice(&self.clock.control_hz_den.to_le_bytes());
        out.extend_from_slice(&(self.clock.frame_stride as u64).to_le_bytes());
        out.extend_from_slice(&self.control_tick.to_le_bytes());
        out.extend_from_slice(&self.inference_count.to_le_bytes());
        out.extend_from_slice(&self.shield_interventions.to_le_bytes());
        match self.last_observed_source_index {
            Some(idx) => {
                out.push(1u8);
                out.extend_from_slice(&idx.to_le_bytes());
            }
            None => {
                out.push(0u8);
                out.extend_from_slice(&0u64.to_le_bytes());
            }
        }
        match self.last_inference_epoch {
            Some(ep) => {
                out.push(1u8);
                out.extend_from_slice(&ep.to_le_bytes());
            }
            None => {
                out.push(0u8);
                out.extend_from_slice(&0u64.to_le_bytes());
            }
        }
        match self.held_residual {
            Some(res) => {
                out.push(1u8);
                for v in res {
                    out.extend_from_slice(&v.to_bits().to_le_bytes());
                }
            }
            None => {
                out.push(0u8);
                for _ in 0..3 {
                    out.extend_from_slice(&0u64.to_le_bytes());
                }
            }
        }
        out.push(u8::from(self.last_window_padded));
        out.extend_from_slice(&(self.last_window_digest.len() as u32).to_le_bytes());
        out.extend_from_slice(self.last_window_digest.as_bytes());
        out.extend_from_slice(&(self.last_window_source_seqs.len() as u32).to_le_bytes());
        for &seq in &self.last_window_source_seqs {
            out.extend_from_slice(&seq.to_le_bytes());
        }
        out.extend_from_slice(&(self.last_window_frame_digests.len() as u32).to_le_bytes());
        for d in &self.last_window_frame_digests {
            push_len_prefixed_str(&mut out, d);
        }
        let ring_bytes = self.ring.save_state();
        out.extend_from_slice(&(ring_bytes.len() as u64).to_le_bytes());
        out.extend_from_slice(&ring_bytes);

        let mut tag_hasher = BlobHasher::new();
        tag_hasher.update(b"frob.wm.ctrl_state/1\0");
        tag_hasher.update(&out);
        let tag = tag_hasher.finalize();
        out.extend_from_slice(tag.as_bytes());
        out
    }

    /// Content-addressed hex digest of the serialized controller state (no raw frames logged).
    #[must_use]
    pub fn state_digest_hex(&self) -> String {
        domain_hash_hex("frob.wm.ctrl_state_digest/1", &self.save_state())
    }

    /// Restore full controller state from `save_state()` bytes, validating version, integrity tag,
    /// checked dimensions before allocation, and exact `ControllerId`/source/clock/spec compatibility.
    /// Leaves `self` completely unmodified on any error (`FROB-REF-512`).
    pub fn load_state(&mut self, bytes: &[u8]) -> Result<(), WorldModelError> {
        if bytes.len() > MAX_CONTROLLER_STATE_BYTES {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "controller checkpoint {} bytes exceeds cap {MAX_CONTROLLER_STATE_BYTES}",
                    bytes.len()
                ),
            });
        }
        let min_len = 8 + 4 + 32;
        if bytes.len() < min_len || &bytes[0..8] != CTRL_STATE_MAGIC_V1 {
            return Err(WorldModelError::ManifestCorrupt {
                detail: "invalid controller checkpoint magic/length (expected FRBCTRL1)".to_owned(),
            });
        }
        let (payload, tag_bytes) = bytes.split_at(bytes.len() - 32);
        let mut tag_hasher = BlobHasher::new();
        tag_hasher.update(b"frob.wm.ctrl_state/1\0");
        tag_hasher.update(payload);
        if tag_hasher.finalize().as_bytes() != tag_bytes {
            return Err(WorldModelError::ManifestCorrupt {
                detail: "controller checkpoint integrity digest mismatch (corrupt or tampered)"
                    .to_owned(),
            });
        }

        let mut cursor = 8usize;
        let version = read_u32_le(payload, &mut cursor, "ctrl.version")?;
        if version != CTRL_STATE_VERSION_V1 {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "unsupported controller checkpoint version {version}; expected {CTRL_STATE_VERSION_V1}"
                ),
            });
        }
        let saved_ctrl_id =
            read_len_prefixed_str(payload, &mut cursor, MAX_PACKET_ID_BYTES, "ctrl.id")?;
        let saved_source_id =
            read_len_prefixed_str(payload, &mut cursor, MAX_PACKET_ID_BYTES, "ctrl.source")?;
        let v_num = read_u32_le(payload, &mut cursor, "ctrl.v_num")?;
        let v_den = read_u32_le(payload, &mut cursor, "ctrl.v_den")?;
        let c_num = read_u32_le(payload, &mut cursor, "ctrl.c_num")?;
        let c_den = read_u32_le(payload, &mut cursor, "ctrl.c_den")?;
        let stride =
            usize::try_from(read_u64_le(payload, &mut cursor, "ctrl.stride")?).map_err(|_| {
                WorldModelError::ManifestCorrupt {
                    detail: "controller checkpoint stride overflow".to_owned(),
                }
            })?;
        let saved_clock = RationalClock::new(v_num, v_den, c_num, c_den, stride)?;

        let expected_ctrl_id = self.controller_id();
        if saved_ctrl_id != expected_ctrl_id {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "incompatible controller checkpoint identity: saved `{saved_ctrl_id}` != current `{expected_ctrl_id}`"
                ),
            });
        }
        if saved_source_id != self.frame_source.canonical_id() {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "incompatible controller checkpoint frame source: saved `{saved_source_id}` != current `{}`",
                    self.frame_source.canonical_id()
                ),
            });
        }
        if saved_clock != self.clock {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "incompatible controller checkpoint clock: saved {saved_clock:?} != current {:?}",
                    self.clock
                ),
            });
        }

        let control_tick = read_u64_le(payload, &mut cursor, "ctrl.control_tick")?;
        let inference_count = read_u64_le(payload, &mut cursor, "ctrl.inference_count")?;
        let shield_interventions = read_u64_le(payload, &mut cursor, "ctrl.shield_interventions")?;

        let obs_tag = read_u8_byte(payload, &mut cursor, "ctrl.last_obs_tag")?;
        let obs_val = read_u64_le(payload, &mut cursor, "ctrl.last_obs_val")?;
        let last_observed_source_index = match obs_tag {
            0 => None,
            1 => Some(obs_val),
            other => {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: format!("invalid last_observed_source_index tag {other}"),
                });
            }
        };

        let ep_tag = read_u8_byte(payload, &mut cursor, "ctrl.last_epoch_tag")?;
        let ep_val = read_u64_le(payload, &mut cursor, "ctrl.last_epoch_val")?;
        let last_inference_epoch = match ep_tag {
            0 => None,
            1 => Some(ep_val),
            other => {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: format!("invalid last_inference_epoch tag {other}"),
                });
            }
        };

        let res_tag = read_u8_byte(payload, &mut cursor, "ctrl.held_res_tag")?;
        let r0 = f64::from_bits(read_u64_le(payload, &mut cursor, "ctrl.held_res_0")?);
        let r1 = f64::from_bits(read_u64_le(payload, &mut cursor, "ctrl.held_res_1")?);
        let r2 = f64::from_bits(read_u64_le(payload, &mut cursor, "ctrl.held_res_2")?);
        let held_residual = match res_tag {
            0 => None,
            1 => {
                if !(r0.is_finite() && r1.is_finite() && r2.is_finite()) {
                    return Err(WorldModelError::ManifestCorrupt {
                        detail: "controller checkpoint held_residual contains non-finite value"
                            .to_owned(),
                    });
                }
                Some([r0, r1, r2])
            }
            other => {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: format!("invalid held_residual tag {other}"),
                });
            }
        };

        let last_window_padded = match read_u8_byte(payload, &mut cursor, "ctrl.window_padded")? {
            0 => false,
            1 => true,
            other => {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: format!("invalid last_window_padded byte {other}"),
                });
            }
        };
        let win_dig_len = read_u32_le(payload, &mut cursor, "ctrl.window_digest_len")? as usize;
        if win_dig_len > MAX_PACKET_ID_BYTES {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!("window_digest length {win_dig_len} exceeds cap"),
            });
        }
        let win_dig_end =
            cursor
                .checked_add(win_dig_len)
                .ok_or_else(|| WorldModelError::ManifestCorrupt {
                    detail: "cursor overflow reading window_digest".to_owned(),
                })?;
        if win_dig_end > payload.len() {
            return Err(WorldModelError::ManifestCorrupt {
                detail: "truncated reading window_digest".to_owned(),
            });
        }
        let last_window_digest = std::str::from_utf8(&payload[cursor..win_dig_end])
            .map_err(|e| WorldModelError::ManifestCorrupt {
                detail: format!("invalid UTF-8 window_digest: {e}"),
            })?
            .to_owned();
        cursor = win_dig_end;

        let seq_count = read_u32_le(payload, &mut cursor, "ctrl.window_seqs_len")? as usize;
        if seq_count > self.ring.spec.num_frames {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "checkpoint window_source_seqs count {seq_count} exceeds manifest num_frames {}",
                    self.ring.spec.num_frames
                ),
            });
        }
        let seq_bytes =
            seq_count
                .checked_mul(8)
                .ok_or_else(|| WorldModelError::ManifestCorrupt {
                    detail: "window_source_seqs byte size overflow".to_owned(),
                })?;
        if cursor
            .checked_add(seq_bytes)
            .is_none_or(|e| e > payload.len())
        {
            return Err(WorldModelError::ManifestCorrupt {
                detail: "truncated reading window_source_seqs".to_owned(),
            });
        }
        let mut last_window_source_seqs = Vec::with_capacity(seq_count);
        for _ in 0..seq_count {
            last_window_source_seqs.push(read_u64_le(payload, &mut cursor, "ctrl.window_seq")?);
        }

        let dig_count = read_u32_le(payload, &mut cursor, "ctrl.window_digests_len")? as usize;
        if dig_count > self.ring.spec.num_frames {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "checkpoint window_frame_digests count {dig_count} exceeds manifest num_frames {}",
                    self.ring.spec.num_frames
                ),
            });
        }
        let mut last_window_frame_digests = Vec::with_capacity(dig_count);
        for _ in 0..dig_count {
            last_window_frame_digests.push(read_len_prefixed_str(
                payload,
                &mut cursor,
                MAX_PACKET_ID_BYTES,
                "ctrl.window_frame_digest",
            )?);
        }

        if held_residual.is_some() != last_inference_epoch.is_some() {
            return Err(WorldModelError::ManifestCorrupt {
                detail: "controller checkpoint held_residual and last_inference_epoch presence must match"
                    .to_owned(),
            });
        }
        if last_window_source_seqs.len() != last_window_frame_digests.len() {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "controller checkpoint window_source_seqs len {} != window_frame_digests len {}",
                    last_window_source_seqs.len(),
                    last_window_frame_digests.len()
                ),
            });
        }
        let ring_len = usize::try_from(read_u64_le(payload, &mut cursor, "ctrl.ring_len")?)
            .map_err(|_| WorldModelError::ManifestCorrupt {
                detail: "controller checkpoint ring_len overflow".to_owned(),
            })?;
        let ring_end =
            cursor
                .checked_add(ring_len)
                .ok_or_else(|| WorldModelError::ManifestCorrupt {
                    detail: "controller checkpoint ring slice overflow".to_owned(),
                })?;
        if ring_end != payload.len() {
            return Err(WorldModelError::ManifestCorrupt {
                detail: "controller checkpoint ring length mismatch or trailing bytes".to_owned(),
            });
        }
        let restored_ring = FrameRingBuffer::load_state(&payload[cursor..ring_end])?;
        if restored_ring.spec != self.ring.spec
            || restored_ring.frame_stride != self.ring.frame_stride
        {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "restored ring spec/stride ({}, stride={}) disagrees with controller ({}, stride={})",
                    restored_ring.spec.descriptor(),
                    restored_ring.frame_stride,
                    self.ring.spec.descriptor(),
                    self.ring.frame_stride
                ),
            });
        }

        // Atomic commit after all checks succeed.
        self.ring = restored_ring;
        self.control_tick = control_tick;
        self.inference_count = inference_count;
        self.shield_interventions = shield_interventions;
        self.last_observed_source_index = last_observed_source_index;
        self.last_inference_epoch = last_inference_epoch;
        self.held_residual = held_residual;
        self.last_window_source_seqs = last_window_source_seqs;
        self.last_window_frame_digests = last_window_frame_digests;
        self.last_window_padded = last_window_padded;
        self.last_window_digest = last_window_digest;
        Ok(())
    }

    /// Observe one feature frame at 1:1 cadence, form a deterministic pooled latent feature
    /// matching `head.weight.cols`, apply bounded residual over `baseline`, and enforce the
    /// kinematic safety shield.
    pub fn step(
        &mut self,
        frame: Vec<f64>,
        baseline: VehicleActionCmd,
    ) -> Result<ControllerTickOutput, WorldModelError> {
        let seq = self.ring.tick_counter;
        let ts_ns = self.clock.control_time_ns(self.control_tick)?;
        let obs = FrameObservation {
            source_seq: seq,
            timestamp_ns: ts_ns,
            packet_id: format!("step:{seq}"),
            features: frame,
            rgb: None,
        };
        self.step_control_tick(Some(obs), baseline)
    }

    /// Execute one control tick, optionally ingesting a newly arrived multimodal source frame,
    /// scheduling neural inference on the exact rational strided cadence (holding the neural
    /// residual proposal between scheduled inferences), and always running the kinematic safety shield.
    pub fn step_control_tick(
        &mut self,
        incoming_frame: Option<FrameObservation>,
        baseline: VehicleActionCmd,
    ) -> Result<ControllerTickOutput, WorldModelError> {
        match incoming_frame {
            Some(obs) => self.step_control_tick_with_frames(&[obs], baseline),
            None => self.step_control_tick_with_frames(&[], baseline),
        }
    }

    /// Execute one control tick with zero or more causally arrived source observations.
    /// Never admits any observation whose timestamp is strictly in the future of `control_tick`.
    pub fn step_control_tick_with_frames(
        &mut self,
        incoming_frames: &[FrameObservation],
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
        self.validate_backend_contract()?;

        let tick_idx = self.control_tick;
        let tick_time_ns = self.clock.control_time_ns(tick_idx)?;
        for obs in incoming_frames {
            if obs.timestamp_ns > tick_time_ns {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: format!(
                        "future observation rejected at control tick {tick_idx} ({tick_time_ns}ns): sample seq={} has timestamp {}ns",
                        obs.source_seq, obs.timestamp_ns
                    ),
                });
            }
        }
        if !incoming_frames.is_empty() {
            // The gym schedules reads in episode-relative clock slots. Keep
            // the camera's actual (possibly nonzero-based) sequence in the ring.
            let slot = self.clock.latest_causal_source_index(tick_idx)?;
            for obs in incoming_frames {
                self.ring.push_observation(obs.clone())?;
                self.last_observed_source_index = Some(slot);
            }
        }

        let epoch = self.clock.inference_epoch(tick_idx)?;
        let inference_due =
            self.last_inference_epoch != Some(epoch) || self.held_residual.is_none();

        let (raw_residual, inference_ran) = if inference_due {
            let aligned = match self.ring.extract_aligned_window() {
                Ok(win) => win,
                Err(err @ WorldModelError::FrameWindowShort { .. }) => {
                    // Advance control clock during valid short-window warmup so future frames remain causal.
                    self.control_tick += 1;
                    return Err(err);
                }
                Err(err) => return Err(err),
            };
            let dim = self.head.weight.cols;
            let pooled = if let Some(ref backend) = self.backend {
                let win_tag = &aligned.window_digest[..aligned.window_digest.len().min(16)];
                let clip_id = format!(
                    "ctrl-ep{}-tick{tick_idx}-win{win_tag}",
                    self.ring.episode_id
                );
                let scope = self.frame_source.scope();
                let (wm_out, taps_opt) = if let (Some((w, h)), Some(rgb_frames)) =
                    (aligned.rgb_dimensions, aligned.rgb_frames.as_ref())
                {
                    let rgb_payloads: Vec<Vec<u8>> =
                        rgb_frames.iter().map(|f| f.pixels.clone()).collect();
                    backend.infer_rgb_window(
                        &clip_id,
                        &scope,
                        &rgb_payloads,
                        w,
                        h,
                        &self.tap_layers,
                        self.seed,
                    )?
                } else {
                    let clip_in = FrameWindowInput {
                        clip_id,
                        scope,
                        frames: aligned.features.clone(),
                        fps_num: self.ring.spec.fps_num,
                        fps_den: self.ring.spec.fps_den,
                    };
                    backend.infer_window(&clip_in, &self.tap_layers, self.seed)?
                };
                pool_backend_features(&wm_out, taps_opt.as_ref(), &aligned.features, dim)
            } else {
                pool_window_features(&aligned.features, dim)
            };
            let raw = self
                .head
                .forward(&pooled)
                .map_err(|e| WorldModelError::WorkerFault {
                    detail: format!("action head forward failed: {e}"),
                })?;
            if raw.len() < 3 || raw[..3].iter().any(|v| !v.is_finite()) {
                return Err(WorldModelError::WorkerFault {
                    detail: "action head returned fewer than 3 finite residual outputs".to_owned(),
                });
            }
            let residual = [raw[0], raw[1], raw[2]];
            self.held_residual = Some(residual);
            self.last_inference_epoch = Some(epoch);
            self.inference_count += 1;
            self.last_window_source_seqs = aligned.source_seqs;
            self.last_window_frame_digests = aligned.frame_digests;
            self.last_window_padded = aligned.padded;
            self.last_window_digest = aligned.window_digest;
            (residual, true)
        } else {
            let residual = self
                .held_residual
                .ok_or_else(|| WorldModelError::WorkerFault {
                    detail: "missing held neural residual on non-inference tick".to_owned(),
                })?;
            (residual, false)
        };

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
        self.control_tick += 1;

        Ok(ControllerTickOutput {
            tick: self.control_tick,
            command: VehicleActionCmd {
                steer_rad: steer,
                throttle,
                brake,
            },
            shield_intervened: intervened,
            inference_ran,
            inference_epoch: epoch,
            window_source_seqs: self.last_window_source_seqs.clone(),
            window_frame_digests: self.last_window_frame_digests.clone(),
            window_padded: self.last_window_padded,
            window_digest: self.last_window_digest.clone(),
        })
    }

    /// Read the latest causal feature frame only after the command has been
    /// computed. Faster control clocks see the held frame between camera reads.
    pub(crate) fn observe_shadow_tick(
        &self,
        observer: &mut ShadowTrustObserver,
    ) -> ShadowTrustObservation {
        let key = format!(
            "{}:{}:{}",
            self.model_id, self.ring.episode_id, self.control_tick
        );
        let features = self.ring.frames.back().map_or(&[][..], |f| &f.features);
        observer.observe_latent(&key, features)
    }

    /// Run a deterministic closed-loop kinematic rollout for `ticks` steps behind the safety shield.
    pub fn run_rollout(
        &mut self,
        ticks: u64,
        seed: u64,
        dt_s: f64,
    ) -> Result<RolloutReport, WorldModelError> {
        self.run_rollout_observed(ticks, seed, dt_s, |_, _| {})
    }

    /// Stream completed ticks without storing diagnostics in controller state.
    /// Pass [`ShadowTrustObserver::record_to`] to compare trust decisions.
    pub fn run_rollout_observed(
        &mut self,
        ticks: u64,
        seed: u64,
        dt_s: f64,
        mut observe: impl FnMut(&Self, &ControllerTickOutput),
    ) -> Result<RolloutReport, WorldModelError> {
        if ticks == 0 || ticks > MAX_ROLLOUT_TICKS || !dt_s.is_finite() || dt_s <= 0.0 {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "rollout ticks must be in 1..={MAX_ROLLOUT_TICKS} and dt_s finite > 0"
                ),
            });
        }
        self.validate_backend_contract()?;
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
            observe(self, &out);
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
    /// feeding each causally scheduled observation (both features and RGB through the unified
    /// manifest-sized [`FrameRingBuffer`]) through the attached world model, residual action head,
    /// and kinematic safety shield before stepping the plant and auditing the trajectory.
    pub fn run_gym_rollout(
        &mut self,
        env: &mut dyn GymEnvironment,
        kinematics: &VehicleKinematics,
        mu: f64,
        ticks: u64,
        dt_s: f64,
    ) -> Result<GymRolloutReport, WorldModelError> {
        self.run_gym_rollout_observed(env, kinematics, mu, ticks, dt_s, |_, _| {})
    }

    /// Same plant and control loop, with a read-only callback for every
    /// emitted command, including ticks on which inference was held.
    pub fn run_gym_rollout_observed(
        &mut self,
        env: &mut dyn GymEnvironment,
        kinematics: &VehicleKinematics,
        mu: f64,
        ticks: u64,
        dt_s: f64,
        mut observe: impl FnMut(&Self, &ControllerTickOutput),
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
        self.validate_backend_contract()?;
        let env_source = env.frame_source_identity();
        env_source.validate()?;
        if self.frame_source == FrameSourceIdentity::Unspecified {
            self.frame_source = env_source;
        } else if self.frame_source != env_source {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "controller bound to frame source `{}` cannot reuse history on `{}`",
                    self.frame_source.canonical_id(),
                    env_source.canonical_id()
                ),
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
        let source_tag = self.frame_source.canonical_id();

        for _ in 0..ticks {
            let tick_idx = self.control_tick;
            let target_source_idx = self.clock.latest_causal_source_index(tick_idx)?;
            let incoming = if self.last_observed_source_index != Some(target_source_idx) {
                let features = env.observe(feat_dim)?;
                let rgb = if let Some((w, h, pixels)) = env.last_rgb_frame() {
                    Some(RgbFrame::new(w, h, pixels.to_vec())?)
                } else {
                    None
                };
                let (source_seq, timestamp_ns, packet_id) =
                    if let Some((seq, ts_ns, pid)) = env.last_frame_metadata() {
                        (seq, ts_ns, pid)
                    } else {
                        let ts_ns = self.clock.source_time_ns(target_source_idx)?;
                        let pid = env
                            .last_packet_id()
                            .unwrap_or_else(|| format!("{source_tag}:f{target_source_idx}"));
                        (target_source_idx, ts_ns, pid)
                    };
                Some(FrameObservation {
                    source_seq,
                    timestamp_ns,
                    packet_id,
                    features,
                    rgb,
                })
            } else {
                None
            };

            let baseline = env.baseline_command();
            let out = self.step_control_tick(incoming, baseline)?;
            observe(self, &out);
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
        let physics_score = if trajectory.len() >= 3 {
            audit_trajectory(
                "gym-rollout",
                &trajectory,
                kinematics,
                mu,
                STANDARD_GRAVITY_MPS2,
            )?
        } else {
            if !mu.is_finite()
                || mu <= 0.0
                || !kinematics.wheelbase_m.is_finite()
                || kinematics.wheelbase_m <= 0.0
                || !kinematics.max_steer_rad.is_finite()
                || kinematics.max_steer_rad <= 0.0
                || kinematics.max_steer_rad >= std::f64::consts::FRAC_PI_2
            {
                return Err(WorldModelError::PhysicsAuditInput {
                    detail: "invalid kinematics or mu for single-tick gym physics audit".to_owned(),
                });
            }
            let friction_limit = mu * STANDARD_GRAVITY_MPS2;
            let max_curv_limit = kinematics.max_curvature_inv_m();
            let p0 = poses[0];
            let p1 = poses[1];
            let avg_speed = 0.5 * (p0.speed_mps + p1.speed_mps);
            let ax = (p1.speed_mps - p0.speed_mps) / dt_s;
            let yaw_rate = wrap_angle(p1.yaw_rad - p0.yaw_rad) / dt_s;
            let kappa = if avg_speed.abs() > 1e-9 {
                (yaw_rate / avg_speed).abs()
            } else {
                0.0
            };
            let ay = avg_speed * avg_speed * kappa;
            let accel_norm = ax.hypot(ay);
            let curv_excess = (kappa - max_curv_limit).max(0.0);
            let fric_excess = (accel_norm - friction_limit).max(0.0);
            let braking_decel = (-ax).max(0.0);
            PhysicsLawfulnessScore {
                trajectory_id: "gym-rollout".to_owned(),
                mu,
                gravity_mps2: STANDARD_GRAVITY_MPS2,
                friction_limit_mps2: friction_limit,
                max_curvature_limit_inv_m: max_curv_limit,
                observed_max_curvature_inv_m: kappa,
                max_curvature_violation_inv_m: curv_excess,
                observed_max_accel_norm_mps2: accel_norm,
                max_friction_violation_mps2: fric_excess,
                mean_friction_violation_mps2: fric_excess,
                max_lateral_accel_mps2: ay,
                max_braking_decel_mps2: braking_decel,
                stopping_distance_shortfall_m: 0.0,
                impossible_stop: braking_decel > friction_limit + 1e-6,
                phantom_cornering: ay > friction_limit + 1e-6,
                ackermann_infeasible: curv_excess > 1e-6,
                samples_evaluated: 1,
            }
        };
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
    /// Stable source identity for `ControllerId` binding so distinct environments cannot share history.
    fn frame_source_identity(&self) -> FrameSourceIdentity {
        FrameSourceIdentity::Custom("gym-default".to_owned())
    }
    /// Optional explicit packet identifier (e.g. renderer frame digest) for the most recent `observe()`.
    fn last_packet_id(&self) -> Option<String> {
        None
    }
    /// Optional explicit `(source_seq, timestamp_ns, packet_id)` metadata for the most recent `observe()`.
    fn last_frame_metadata(&self) -> Option<(u64, u64, String)> {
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

    fn frame_source_identity(&self) -> FrameSourceIdentity {
        let mut hasher = BlobHasher::new();
        hasher.update(b"frob.wm.kinematic_gym_profile/1\0");
        hasher.update(&self.kinematics.wheelbase_m.to_bits().to_le_bytes());
        hasher.update(&self.kinematics.track_width_m.to_bits().to_le_bytes());
        hasher.update(&self.kinematics.max_steer_rad.to_bits().to_le_bytes());
        hasher.update(&self.kinematics.max_accel_mps2.to_bits().to_le_bytes());
        hasher.update(&self.kinematics.max_brake_mps2.to_bits().to_le_bytes());
        hasher.update(&self.mu.to_bits().to_le_bytes());
        hasher.update(&self.lane_half_width_m.to_bits().to_le_bytes());
        hasher.update(&self.target_speed_mps.to_bits().to_le_bytes());
        hasher.update(&(self.obstacles.len() as u64).to_le_bytes());
        for obs in &self.obstacles {
            hasher.update(&obs.x_m.to_bits().to_le_bytes());
            hasher.update(&obs.y_m.to_bits().to_le_bytes());
            hasher.update(&obs.radius_m.to_bits().to_le_bytes());
        }
        FrameSourceIdentity::KinematicGym {
            profile_digest: hasher.finalize().to_hex(),
        }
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

const MAX_VISUAL_GYM_LINE_BYTES: usize = 4 * 1024 * 1024;

fn read_bounded_line<R: BufRead>(
    reader: &mut R,
    max_bytes: usize,
) -> Result<Option<String>, WorldModelError> {
    let mut buf = Vec::new();
    let cap = u64::try_from(max_bytes)
        .unwrap_or(u64::MAX)
        .saturating_add(1);
    let n =
        reader
            .take(cap)
            .read_until(b'\n', &mut buf)
            .map_err(|e| WorldModelError::WorkerFault {
                detail: format!("visual gym renderer stdout read error: {e}"),
            })?;
    if n == 0 {
        return Ok(None);
    }
    if buf.len() > max_bytes {
        return Err(WorldModelError::WorkerFault {
            detail: format!("visual gym renderer response line exceeds {max_bytes} byte cap"),
        });
    }
    let line = String::from_utf8(buf).map_err(|e| WorldModelError::WorkerFault {
        detail: format!("visual gym renderer emitted non-UTF-8 stdout line: {e}"),
    })?;
    Ok(Some(line))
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
        let Some(stdin) = child.stdin.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(WorldModelError::WorkerFault {
                detail: "visual gym renderer failed to attach stdin".to_owned(),
            });
        };
        let Some(stdout) = child.stdout.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(WorldModelError::WorkerFault {
                detail: "visual gym renderer failed to attach stdout".to_owned(),
            });
        };
        if let Some(mut stderr) = child.stderr.take() {
            // Drain stderr continuously until EOF so verbose subprocess logs never deadlock on a full pipe.
            std::thread::spawn(move || {
                let mut sink = [0u8; 4096];
                while let Ok(n) = stderr.read(&mut sink) {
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
                match read_bounded_line(&mut reader, MAX_VISUAL_GYM_LINE_BYTES) {
                    Ok(None) => {
                        let _ = tx.send(Err(WorldModelError::WorkerFault {
                            detail: "visual gym renderer exited unexpectedly (EOF)".to_owned(),
                        }));
                        break;
                    }
                    Ok(Some(line)) => {
                        if tx.send(Ok(line)).is_err() {
                            break;
                        }
                    }
                    Err(err) => {
                        let _ = tx.send(Err(err));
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
        let admitted = match admit(ready_line.trim().as_bytes(), &Limits::default()) {
            Ok(doc) => doc,
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(WorldModelError::WorkerFault {
                    detail: format!("malformed visual gym startup JSON: {e}"),
                });
            }
        };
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
            if (b & 0x0f) != 0 {
                return Err(WorldModelError::WorkerFault {
                    detail: "non-zero trailing padding bits in visual gym rgba_b64".to_owned(),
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
            if (c & 0x03) != 0 {
                return Err(WorldModelError::WorkerFault {
                    detail: "non-zero trailing padding bits in visual gym rgba_b64".to_owned(),
                });
            }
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
        self.last_frame_digest = root
            .get("frame_digest")
            .and_then(|v| v.as_str())
            .map(ToOwned::to_owned);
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

    fn frame_source_identity(&self) -> FrameSourceIdentity {
        FrameSourceIdentity::Rendered {
            renderer: self.renderer.clone(),
            shader_hash: self.shader_hash.clone(),
            width: self.frame_width,
            height: self.frame_height,
        }
    }

    fn last_packet_id(&self) -> Option<String> {
        self.last_frame_digest.clone()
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
    /// Motion errors of the minimum-FDE trajectory, when it has a time span.
    pub heading_error_rad: Option<f64>,
    pub speed_error_mps: Option<f64>,
    /// Conditional expectations over the same covering modes as expected FDE.
    pub expected_heading_error_rad: Option<f64>,
    pub expected_speed_error_mps: Option<f64>,
    pub friction_circle_excess_mps2: Option<f64>,
    pub feasibility_gap: Option<f64>,
}

impl HorizonMetric {
    fn uncovered(horizon_s: f64) -> Self {
        Self {
            horizon_s,
            status: "not-predicted".to_owned(),
            ade_m: None,
            best_of_k_fde_m: None,
            expected_fde_m: None,
            heading_error_rad: None,
            speed_error_mps: None,
            expected_heading_error_rad: None,
            expected_speed_error_mps: None,
            friction_circle_excess_mps2: None,
            feasibility_gap: None,
        }
    }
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

/// Repeated clock increments can end a few ulps short of a nominal horizon.
/// Keep the existing 1 ns tolerance, but sample only inside the observed span.
fn covered_time(traj: &[TrajectoryPoint], target_t: f64) -> Option<f64> {
    let first = traj.first()?.t_s;
    let last = traj.last()?.t_s;
    (target_t >= first - 1e-9 && target_t <= last + 1e-9).then(|| target_t.clamp(first, last))
}

fn valid_timeline(traj: &[TrajectoryPoint]) -> bool {
    traj.windows(2).all(|w| w[1].t_s > w[0].t_s)
        && traj
            .first()
            .zip(traj.last())
            .is_none_or(|(a, b)| (b.t_s - a.t_s).is_finite())
}

struct TrajectorySample<'a> {
    position: TrajectoryPoint,
    left: &'a TrajectoryPoint,
    right: &'a TrajectoryPoint,
}

impl TrajectorySample<'_> {
    fn heading_and_speed(&self) -> Option<(f64, f64)> {
        // A single waypoint supports a distance but has no measured velocity.
        let dt = self.right.t_s - self.left.t_s;
        if dt == 0.0 {
            return None;
        }
        let dx = self.right.x_m - self.left.x_m;
        let dy = self.right.y_m - self.left.y_m;
        Some((dy.atan2(dx), dx.hypot(dy) / dt))
    }
}

/// Linear between fixes, exact at a knot. Use the bracketing segment for
/// velocity between knots and a centered (one-sided at either end) difference
/// on the original grid at a knot.
fn sample_at_time(traj: &[TrajectoryPoint], target_t: f64) -> Option<TrajectorySample<'_>> {
    let target_t = covered_time(traj, target_t)?;
    let i = traj.partition_point(|p| p.t_s < target_t);
    if i == 0 || traj[i].t_s == target_t {
        return Some(TrajectorySample {
            position: traj[i],
            left: &traj[i.saturating_sub(1)],
            right: &traj[(i + 1).min(traj.len() - 1)],
        });
    }
    let left = &traj[i - 1];
    let right = &traj[i];
    let fraction = (target_t - left.t_s) / (right.t_s - left.t_s);
    let lerp = |a: f64, b: f64| (1.0 - fraction) * a + fraction * b;
    Some(TrajectorySample {
        position: TrajectoryPoint {
            x_m: lerp(left.x_m, right.x_m),
            y_m: lerp(left.y_m, right.y_m),
            t_s: target_t,
        },
        left,
        right,
    })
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
    if !valid_timeline(referee_traj) {
        return Err(WorldModelError::PhysicsAuditInput {
            detail: "referee_traj needs strictly increasing timestamps and a finite span"
                .to_owned(),
        });
    }
    let mut cand_pts = Vec::with_capacity(candidates.len());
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
        let points = candidate_to_points(cand);
        if !valid_timeline(&points) {
            return Err(WorldModelError::PhysicsAuditInput {
                detail: format!(
                    "candidate {ci} needs strictly increasing timestamps and a finite span"
                ),
            });
        }
        cand_pts.push(points);
    }

    let mut sorted_h = horizons_s.to_vec();
    sorted_h.sort_by(|a, b| a.total_cmp(b));

    let mut per_horizon = Vec::with_capacity(sorted_h.len());
    let mut trust_horizon_s = 0.0_f64;
    let mut violated = false;

    for &h in &sorted_h {
        let Some(reference) = sample_at_time(referee_traj, h) else {
            per_horizon.push(HorizonMetric::uncovered(h));
            violated = true;
            continue;
        };
        let ref_pt = reference.position;
        let (ref_yaw, ref_speed) =
            reference
                .heading_and_speed()
                .ok_or_else(|| WorldModelError::PhysicsAuditInput {
                    detail: "reference motion requires two distinct timestamps".to_owned(),
                })?;

        let mut best_fde = f64::INFINITY;
        let mut best_cand_idx = 0usize;
        let mut best_time = h;
        let mut best_motion = None;
        // Condition on this horizon before multiplying by distances. Even a
        // subnormal probability can carry most of the mass still in range.
        let (covering_prob, covering_count) = cand_pts
            .iter()
            .zip(candidates)
            .filter(|(pts, _)| covered_time(pts, h).is_some())
            .fold((0.0, 0usize), |(mass, count), (_, cand)| {
                (mass + cand.probability, count + 1)
            });
        if covering_count == 0 {
            per_horizon.push(HorizonMetric::uncovered(h));
            violated = true;
            continue;
        }
        if !covering_prob.is_finite() {
            return Err(WorldModelError::PhysicsAuditInput {
                detail: format!("candidate probability sum overflowed at horizon {h}s"),
            });
        }
        let mut exp_fde = 0.0;
        let mut expected_motion = Some((0.0, 0.0));

        for (ci, pts) in cand_pts.iter().enumerate() {
            let Some(sample) = sample_at_time(pts, h) else {
                continue;
            };
            let cp = sample.position;
            let dist = (cp.x_m - ref_pt.x_m).hypot(cp.y_m - ref_pt.y_m);
            let motion = sample
                .heading_and_speed()
                .map(|(yaw, speed)| (wrap_angle(yaw - ref_yaw).abs(), (speed - ref_speed).abs()));
            if !dist.is_finite()
                || motion.is_some_and(|(yaw, speed)| !yaw.is_finite() || !speed.is_finite())
            {
                return Err(WorldModelError::PhysicsAuditInput {
                    detail: format!("candidate {ci} motion or distance overflowed at horizon {h}s"),
                });
            }
            let weight = if covering_prob > 0.0 {
                candidates[ci].probability / covering_prob
            } else {
                1.0 / covering_count as f64
            };
            exp_fde += weight * dist;
            if weight > 0.0 {
                expected_motion = expected_motion
                    .zip(motion)
                    .map(|((head, speed), (dh, dv))| (head + weight * dh, speed + weight * dv));
            }
            if dist < best_fde {
                best_fde = dist;
                best_cand_idx = ci;
                best_time = cp.t_s;
                best_motion = motion;
            }
        }

        let best_pts = &cand_pts[best_cand_idx];
        let prefix = &best_pts[..best_pts.partition_point(|p| p.t_s <= best_time)];
        let mut ade_sum = 0.0;
        let mut ade_n = 0usize;
        for pt in prefix {
            if let Some(reference) = sample_at_time(referee_traj, pt.t_s) {
                let rp = reference.position;
                ade_sum += (pt.x_m - rp.x_m).hypot(pt.y_m - rp.y_m);
                ade_n += 1;
            }
        }
        // Include the interpolated endpoint once when h falls between samples.
        if prefix.last().is_none_or(|p| p.t_s != best_time) {
            ade_sum += best_fde;
            ade_n += 1;
        }
        let ade = ade_sum / ade_n as f64;

        let (friction_excess, feasibility_gap) = if prefix.len() >= 3 {
            let score = audit_trajectory(
                format!("h{h:.2}"),
                prefix,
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
            && expected_motion.is_none_or(|(yaw, speed)| yaw.is_finite() && speed.is_finite())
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
            status: if h < referee_traj[1].t_s - referee_traj[0].t_s {
                "label-limited".to_owned()
            } else {
                "scored".to_owned()
            },
            ade_m: Some(ade),
            best_of_k_fde_m: Some(best_fde),
            expected_fde_m: Some(exp_fde),
            heading_error_rad: best_motion.map(|(yaw, _)| yaw),
            speed_error_mps: best_motion.map(|(_, speed)| speed),
            expected_heading_error_rad: expected_motion.map(|(yaw, _)| yaw),
            expected_speed_error_mps: expected_motion.map(|(_, speed)| speed),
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

        // Exercise the same closed loop with an observer well outside its
        // calibration range. Even a fallback recommendation cannot actuate.
        let mut c3 = WorldModelController::new(
            c1.model_id.clone(),
            c1.head_weight_id.clone(),
            c1.ring.spec.clone(),
            1,
            c1.head.clone(),
            c1.shield,
        )
        .unwrap();
        let reference: Vec<_> = (0..64).map(|i| vec![f64::from(i) * 0.0001; 4]).collect();
        let mut shadow = ShadowTrustObserver::fit(&reference, 0.15, 0.05).unwrap();
        let mut interventions = 0;
        let r3 = c3
            .run_rollout_observed(
                20,
                42,
                0.1,
                shadow.record_to(|tick, obs| {
                    assert_eq!(tick.tick, obs.step);
                    assert!(!obs.legacy_in_support);
                    interventions += u64::from(tick.shield_intervened);
                }),
            )
            .unwrap();
        assert_eq!(shadow.summary().steps, 20);
        assert!(shadow.summary().shadow_fallback_count > 0);
        assert_eq!(interventions, r1.shield_interventions);
        assert_eq!(r1, r3);
        assert_eq!(c1.state_digest_hex(), c3.state_digest_hex());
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
    fn dream_vs_referee_counts_a_summed_clock_endpoint_once() {
        let mut t = 0.0;
        let mut points = vec![[0.0, 0.0, t]];
        for step in 1..=10 {
            t += 0.1;
            points.push([f64::from(step) / 10.0, 0.0, t]);
        }
        assert!(t < 1.0);
        let moving = CandidateTrajectory {
            mode_index: 0,
            probability: 1.0,
            waypoints: points,
        };
        let still = CandidateTrajectory {
            mode_index: 0,
            probability: 1.0,
            waypoints: vec![[0.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
        };
        let samples = candidate_to_points(&moving);
        assert_eq!(sample_at_time(&samples, 1.0).unwrap().position.t_s, t);
        assert_eq!(sample_at_time(&samples, -1e-10).unwrap().position.t_s, 0.0);
        assert!(sample_at_time(&samples, 1.0 + 1e-6).is_none());
        // Either clock can drift. A duplicated endpoint would bias ADE above 0.5 m.
        for (observed, predicted) in [(&still, &moving), (&moving, &still)] {
            let report = evaluate_dream_vs_referee(
                "wm:clock",
                std::slice::from_ref(predicted),
                &candidate_to_points(observed),
                &VehicleKinematics::passenger_car(),
                0.85,
                &[1.0, 1.0 + 1e-6],
                1.5,
            )
            .unwrap();
            assert_eq!(report.trust_horizon_s, 1.0);
            let endpoint = &report.per_horizon[0];
            assert_eq!(endpoint.status, "scored");
            assert_eq!(endpoint.best_of_k_fde_m, Some(1.0));
            assert!((endpoint.ade_m.unwrap() - 0.5).abs() < 1e-12);
            assert_eq!(report.per_horizon[1].status, "not-predicted");
        }
    }

    #[test]
    fn dream_vs_referee_aligns_different_sample_rates_without_extrapolation() {
        let straight = |steps: usize| {
            (0..=steps)
                .map(|i| {
                    let t_s = 3.0 * i as f64 / steps as f64;
                    TrajectoryPoint {
                        x_m: 10.0 * t_s,
                        y_m: 0.0,
                        t_s,
                    }
                })
                .collect::<Vec<_>>()
        };
        let score = |observed: &[TrajectoryPoint], predicted: &[TrajectoryPoint]| {
            let path = CandidateTrajectory {
                mode_index: 0,
                probability: 1.0,
                waypoints: predicted.iter().map(|p| [p.x_m, p.y_m, p.t_s]).collect(),
            };
            evaluate_dream_vs_referee(
                "wm:grid",
                &[path],
                observed,
                &VehicleKinematics::passenger_car(),
                0.85,
                &[0.5, 1.0, 1.5, 2.0, 3.0, 4.0],
                1.0,
            )
        };
        let sparse = straight(3);
        let dense = straight(6);
        for (observed, predicted) in [(&sparse, &dense), (&dense, &sparse)] {
            let report = score(observed, predicted).unwrap();
            assert_eq!(report.trust_horizon_s, 3.0);
            assert_eq!(
                report.per_horizon[0].status,
                if observed.len() == 4 {
                    "label-limited"
                } else {
                    "scored"
                }
            );
            for metric in &report.per_horizon[..5] {
                assert_eq!(metric.ade_m, Some(0.0));
                assert_eq!(metric.best_of_k_fde_m, Some(0.0));
                assert_eq!(metric.expected_fde_m, Some(0.0));
                assert_eq!(metric.heading_error_rad, Some(0.0));
                assert_eq!(metric.speed_error_mps, Some(0.0));
            }
            assert_eq!(report.per_horizon[5].status, "not-predicted");
            assert_eq!(report.per_horizon[5].expected_speed_error_mps, None);
        }
        let mut divergent = dense.clone();
        divergent[3].y_m = 2.0;
        let report = score(&sparse, &divergent).unwrap();
        assert_eq!(report.per_horizon[2].best_of_k_fde_m, Some(2.0));
        assert_eq!(report.per_horizon[3].best_of_k_fde_m, Some(0.0));
        assert_eq!(report.trust_horizon_s, 1.0);
        let mut duplicate = sparse.clone();
        duplicate[1].t_s = duplicate[0].t_s;
        assert!(score(&duplicate, &dense).is_err());
        assert!(score(&dense, &duplicate).is_err());
        let single = score(&dense, &sparse[1..2]).unwrap();
        assert_eq!(single.per_horizon[1].best_of_k_fde_m, Some(0.0));
        assert_eq!(single.per_horizon[1].heading_error_rad, None);
        assert_eq!(single.per_horizon[1].expected_speed_error_mps, None);
    }

    #[test]
    fn dream_vs_referee_heading_and_speed_error_known_answer() {
        let ray = |speed: f64, angle: f64| {
            [0.0, 0.5, 1.0].map(|t| [speed * t * angle.cos(), speed * t * angle.sin(), t])
        };
        let run = |observed, predicted: &[CandidateTrajectory]| {
            let reference =
                ray(12.0, observed).map(|[x_m, y_m, t_s]| TrajectoryPoint { x_m, y_m, t_s });
            evaluate_dream_vs_referee(
                "wm:angles",
                predicted,
                &reference,
                &VehicleKinematics::passenger_car(),
                0.85,
                &[0.5, 1.0],
                5.0,
            )
            .unwrap()
        };
        let candidate = |mode_index, probability, speed, heading| CandidateTrajectory {
            mode_index,
            probability,
            waypoints: ray(speed, heading).to_vec(),
        };
        let paths = [candidate(0, 0.25, 10.0, 0.0), candidate(1, 0.75, 16.0, 0.5)];
        for metric in run(0.1, &paths).per_horizon {
            assert!((metric.heading_error_rad.unwrap() - 0.1).abs() < 1e-12);
            assert!((metric.speed_error_mps.unwrap() - 2.0).abs() < 1e-12);
            assert!((metric.expected_heading_error_rad.unwrap() - 0.325).abs() < 1e-12);
            assert!((metric.expected_speed_error_mps.unwrap() - 3.5).abs() < 1e-12);
        }
        let wrapped = run(-3.1, &[candidate(0, 1.0, 12.0, 3.1)]);
        assert!(
            (wrapped.per_horizon[1].heading_error_rad.unwrap() - (std::f64::consts::TAU - 6.2))
                .abs()
                < 1e-12
        );

        // At an interior knot the centered velocity uses both adjacent segments.
        let corner = [0.0_f64, 1.0, 2.0].map(|t_s| TrajectoryPoint {
            x_m: t_s,
            y_m: (t_s - 1.0).abs(),
            t_s,
        });
        let (heading, speed) = sample_at_time(&corner, 1.0)
            .unwrap()
            .heading_and_speed()
            .unwrap();
        assert_eq!((heading, speed), (0.0, 1.0));
    }

    #[test]
    fn dream_vs_referee_preserves_rare_mode_odds_at_long_horizons() {
        let reference = [0.0, 1.0, 2.0, 3.0].map(|t_s| TrajectoryPoint {
            x_m: 10.0 * t_s,
            y_m: 0.0,
            t_s,
        });
        let score = |paths: &[CandidateTrajectory]| {
            evaluate_dream_vs_referee(
                "wm:test",
                paths,
                &reference,
                &VehicleKinematics::passenger_car(),
                0.85,
                &[2.0, 3.0],
                5.0,
            )
        };
        let path = |mode_index, probability, end| CandidateTrajectory {
            mode_index,
            probability,
            waypoints: vec![[0.0, 0.0, 0.0], end],
        };
        let tiny = f64::from_bits(1);
        for (p, scale) in [
            (0.25, 1.0),
            (2.0_f64.powi(-50), 1.0),
            (tiny, 1.0),
            (tiny, 0.25),
            (0.0, 1.0),
        ] {
            let mut paths = [
                path(0, 1.0 - 4.0 * p, [10.0, 0.0, 1.0]),
                path(1, p, [20.0, scale, 2.0]),
                path(2, 3.0 * p, [20.0, 3.0 * scale, 2.0]),
            ];
            for _ in 0..2 {
                let rep = score(&paths).unwrap();
                let expected = if p == 0.0 { 2.0 } else { 2.5 } * scale;
                assert_eq!(rep.per_horizon[0].best_of_k_fde_m, Some(scale));
                assert_eq!(rep.per_horizon[0].expected_fde_m, Some(expected));
                assert_eq!(rep.per_horizon[1].status, "not-predicted");
                assert_eq!(rep.per_horizon[1].expected_fde_m, None);
                assert_eq!(rep.trust_horizon_s, 2.0);
                paths.reverse();
            }
        }
        let huge = path(0, f64::MAX, [20.0, 1.0, 2.0]);
        assert!(score(&[huge.clone(), huge]).is_err());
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
        let mut observed = make_ctrl();
        let mut plant = make_env(0.5);
        let reference: Vec<_> = (0..32).map(|i| vec![f64::from(i); 6]).collect();
        let mut shadow = ShadowTrustObserver::fit(&reference, 0.15, 0.05).unwrap();
        let mut cards = Vec::new();
        let replay = observed
            .run_gym_rollout_observed(
                &mut plant,
                &kin,
                0.85,
                12,
                0.1,
                shadow.record_to(|tick, obs| {
                    assert_eq!(tick.tick, obs.step);
                    assert!(obs.mahalanobis_sq.is_finite());
                    cards.push(obs.decision.to_canonical_json().unwrap());
                }),
            )
            .unwrap();
        assert_eq!(cards.len(), 12);
        assert_eq!(shadow.summary().steps, 12);
        assert_eq!(rep1, replay);
        assert_eq!(e1, plant);
        assert_eq!(c1.state_digest_hex(), observed.state_digest_hex());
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

    fn oracle_strided_indices(
        k: u64,
        count: usize,
        stride: usize,
        pad_policy: PadPolicy,
    ) -> Result<(Vec<u64>, bool), &'static str> {
        let mut raw = Vec::new();
        for j in 0..count {
            let offset = (j as u64).saturating_mul(stride as u64);
            if k >= offset {
                raw.push(k - offset);
            }
        }
        raw.reverse();
        if raw.len() < count {
            match pad_policy {
                PadPolicy::RefuseShort => Err("FROB-REF-515"),
                PadPolicy::RepeatFirst => {
                    let first = *raw.first().ok_or("FROB-REF-515")?;
                    let mut out = vec![first; count - raw.len()];
                    out.extend(raw);
                    Ok((out, true))
                }
            }
        } else {
            Ok((raw, false))
        }
    }

    fn make_numbered_rgb(seq: u64, width: u32, height: u32) -> RgbFrame {
        let px_count = (width as usize) * (height as usize);
        let mut pixels = Vec::with_capacity(px_count * 3);
        let r_tag = (seq % 251) as u8;
        let g_tag = ((seq / 251) % 251) as u8;
        for p in 0..px_count {
            pixels.push(r_tag);
            pixels.push(g_tag);
            pixels.push(((p as u64 + seq * 7) % 251) as u8);
        }
        RgbFrame::new(width, height, pixels).unwrap()
    }

    fn make_numbered_observation(
        seq: u64,
        clock: &RationalClock,
        width: u32,
        height: u32,
        feat_dim: usize,
    ) -> FrameObservation {
        let features: Vec<f64> = (0..feat_dim)
            .map(|j| ((seq as f64) * 0.01 + (j as f64) * 0.1).sin())
            .collect();
        FrameObservation {
            source_seq: seq,
            timestamp_ns: clock.source_time_ns(seq).unwrap(),
            packet_id: format!("pkt:f{seq:04}"),
            features,
            rgb: Some(make_numbered_rgb(seq, width, height)),
        }
    }

    struct RecordedRgbCall {
        width: u32,
        height: u32,
        frames: Vec<Vec<u8>>,
    }

    struct InspectingRgbBackend {
        weight_id: frob_weights::WeightId,
        spec: FrameWindowSpec,
        latent_dim: usize,
        calls: std::sync::Mutex<Vec<RecordedRgbCall>>,
    }

    impl InspectingRgbBackend {
        fn new(spec: FrameWindowSpec, latent_dim: usize, tag: &[u8]) -> Self {
            let hex = domain_hash_hex("frob.wm.test_backend/1", tag);
            Self {
                weight_id: frob_weights::WeightId::from_hex_str(&hex).unwrap(),
                spec,
                latent_dim,
                calls: std::sync::Mutex::new(Vec::new()),
            }
        }

        fn take_calls(&self) -> Vec<RecordedRgbCall> {
            std::mem::take(&mut *self.calls.lock().unwrap())
        }
    }

    impl WorldModelBackend for InspectingRgbBackend {
        fn backend_id(&self) -> &str {
            "inspecting-rgb-backend"
        }

        fn model_weight_id(&self) -> &frob_weights::WeightId {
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
        ) -> Result<
            (
                crate::backend::WorldModelOutput,
                Option<crate::npy::LatentTapBundle>,
            ),
            WorldModelError,
        > {
            let mock =
                crate::backend::SyntheticMockWorldModel::new(self.spec.clone(), self.latent_dim);
            mock.infer_window(clip, tap_layers, seed)
        }

        fn infer_rgb_window(
            &self,
            clip_id: &str,
            scope: &DatasetScope,
            rgb_frames: &[Vec<u8>],
            width: u32,
            height: u32,
            tap_layers: &[String],
            _seed: u64,
        ) -> Result<
            (
                crate::backend::WorldModelOutput,
                Option<crate::npy::LatentTapBundle>,
            ),
            WorldModelError,
        > {
            use std::collections::BTreeMap;
            self.calls.lock().unwrap().push(RecordedRgbCall {
                width,
                height,
                frames: rgb_frames.to_vec(),
            });
            // Order-sensitive latent tap derived directly from ordered RGB pixel bytes so any
            // RGB-only permutation changes taps even if feature vectors are held constant.
            let mut tap_vals = vec![0.0_f64; self.latent_dim];
            for (slot, frame) in rgb_frames.iter().enumerate() {
                let slot_weight = (slot + 1) as f64;
                for (bi, &byte) in frame.iter().enumerate() {
                    let idx = (bi + slot * 3) % self.latent_dim;
                    tap_vals[idx] += slot_weight * (f64::from(byte) / 255.0);
                }
            }
            let norm = (rgb_frames.len().max(1) as f64) * (rgb_frames[0].len().max(1) as f64);
            for v in &mut tap_vals {
                *v /= norm;
            }
            let mut layers = BTreeMap::new();
            for name in tap_layers {
                layers.insert(
                    name.clone(),
                    crate::npy::NpyArray::new(
                        vec![1, self.latent_dim],
                        crate::npy::NpyDtype::F64,
                        tap_vals.clone(),
                    )?,
                );
            }
            let digest = domain_hash_hex("frob.wm.inspect_clip/1", clip_id.as_bytes());
            let out = crate::backend::WorldModelOutput {
                model_weight_id: self.weight_id.clone(),
                clip_digest_hex: digest.clone(),
                latent_cache_key_hex: digest.clone(),
                cache_hit: false,
                padded_window: false,
                heads: BTreeMap::new(),
                speed_mps: Some(3.0 + tap_vals[0]),
                speed_head_mps: None,
                speed_source: None,
                collision_risk: Some((tap_vals[1 % self.latent_dim]).clamp(0.0, 1.0)),
                risk_logit: None,
                ego_path_xy: Vec::new(),
                candidate_trajectories: Vec::new(),
                trajectory_dt_s: None,
                trajectory_best_mode: None,
                trajectory_controls: Vec::new(),
                selected_control_plan: Vec::new(),
                action_cmd: None,
                wall_ms: 0,
                determinism: crate::backend::WmDeterminism::D0,
                synthetic_label: true,
                mark: crate::license::WmMark::from_scope_and_licence(
                    scope,
                    Some("Synthetic-Test-Only"),
                ),
            };
            let bundle = (!tap_layers.is_empty()).then_some(crate::npy::LatentTapBundle {
                cache_key_hex: digest,
                layers,
            });
            Ok((out, bundle))
        }
    }

    struct NumberedRgbGym {
        plant: KinematicBicycleGym,
        width: u32,
        height: u32,
        next_seq: u64,
        packet_clock: Option<(u64, u64)>,
        last_rgb: Option<Vec<u8>>,
        last_pid: Option<String>,
        source: FrameSourceIdentity,
    }

    impl NumberedRgbGym {
        fn new(width: u32, height: u32, tag: &str) -> Self {
            let kin = VehicleKinematics::zoo_ackermann();
            let plant = KinematicBicycleGym::new(
                GymPose {
                    x_m: 0.0,
                    y_m: 0.2,
                    yaw_rad: 0.0,
                    speed_mps: 3.0,
                    t_s: 0.0,
                },
                kin,
                0.85,
                3.5,
                3.0,
                vec![],
            )
            .unwrap();
            Self {
                plant,
                width,
                height,
                next_seq: 0,
                packet_clock: None,
                last_rgb: None,
                last_pid: None,
                source: FrameSourceIdentity::Fixture {
                    clip_digest: domain_hash_hex("frob.wm.test_fixture/1", tag.as_bytes()),
                    scope: DatasetScope::Synthetic,
                },
            }
        }
    }

    impl GymEnvironment for NumberedRgbGym {
        fn pose(&self) -> GymPose {
            self.plant.pose()
        }

        fn observe(&mut self, feat_dim: usize) -> Result<Vec<f64>, WorldModelError> {
            let seq = self.next_seq + self.packet_clock.map_or(0, |(origin, _)| origin);
            self.next_seq += 1;
            let rgb = make_numbered_rgb(seq, self.width, self.height);
            self.last_rgb = Some(rgb.pixels);
            self.last_pid = Some(format!("gym-pkt:{seq:04}"));
            let mut feats = self.plant.observe(feat_dim)?;
            feats[0] = (seq as f64) * 0.01;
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
            self.last_rgb
                .as_deref()
                .map(|b| (self.width, self.height, b))
        }

        fn frame_source_identity(&self) -> FrameSourceIdentity {
            self.source.clone()
        }

        fn last_packet_id(&self) -> Option<String> {
            self.last_pid.clone()
        }

        fn last_frame_metadata(&self) -> Option<(u64, u64, String)> {
            let (origin, period_ns) = self.packet_clock?;
            let index = self.next_seq.checked_sub(1)?;
            Some((origin + index, index * period_ns, self.last_pid.clone()?))
        }
    }

    fn make_nonzero_head(cols: usize) -> DenseLayer {
        let mut weights = Vec::with_capacity(3 * cols);
        for r in 0..3 {
            for c in 0..cols {
                weights.push(((r + 1) as f64) * 0.15 + ((c + 1) as f64) * 0.07);
            }
        }
        DenseLayer {
            name: "head".to_owned(),
            weight: Matrix::from_vec(3, cols, weights).unwrap(),
            bias: vec![0.02, -0.01, 0.005],
            activation: Activation::Linear,
        }
    }

    #[test]
    fn aligned_rgb_and_feature_windows_match_independent_oracle_for_strides_1_and_2() {
        for stride in [1usize, 2usize] {
            for pad_policy in [PadPolicy::RefuseShort, PadPolicy::RepeatFirst] {
                let spec = FrameWindowSpec {
                    num_frames: 3,
                    fps_num: 10,
                    fps_den: 1,
                    width: 8,
                    height: 6,
                    pad_policy,
                };
                let clock = RationalClock::from_spec_1to1(&spec, stride).unwrap();
                let mut rb = FrameRingBuffer::new(spec.clone(), stride).unwrap();

                for k in 0..8u64 {
                    let obs = make_numbered_observation(k, &clock, 8, 6, 4);
                    rb.push_observation(obs).unwrap();
                    let oracle = oracle_strided_indices(k, spec.num_frames, stride, pad_policy);
                    match oracle {
                        Err(code) => {
                            let err = rb.extract_aligned_window().unwrap_err();
                            assert_eq!(err.refusal_code(), code);
                            assert_eq!(rb.extract_window().unwrap_err().refusal_code(), code);
                        }
                        Ok((expected_seqs, expected_padded)) => {
                            let win = rb.extract_aligned_window().unwrap();
                            assert_eq!(win.source_seqs, expected_seqs, "stride={stride} k={k}");
                            assert_eq!(win.padded, expected_padded, "stride={stride} k={k}");
                            assert_eq!(win.pad_policy, pad_policy);
                            assert_eq!(win.stride, stride);
                            assert_eq!(win.rgb_dimensions, Some((8, 6)));
                            let rgb_frames = win.rgb_frames.as_ref().unwrap();
                            assert_eq!(rgb_frames.len(), expected_seqs.len());
                            for (slot, &seq) in expected_seqs.iter().enumerate() {
                                assert!(seq <= k, "future sample {seq} > {k}");
                                let expected_obs = make_numbered_observation(seq, &clock, 8, 6, 4);
                                assert_eq!(win.features[slot], expected_obs.features);
                                assert_eq!(rgb_frames[slot], expected_obs.rgb.unwrap());
                                assert_eq!(win.timestamps_ns[slot], expected_obs.timestamp_ns);
                                assert_eq!(win.packet_ids[slot], expected_obs.packet_id);
                            }
                            // Explicit regression check from frob-2nq39: frames 0..=4, count=3, stride=2 -> [0, 2, 4].
                            if stride == 2 && k == 4 {
                                assert_eq!(win.source_seqs, vec![0, 2, 4]);
                                assert!(!win.padded);
                                assert_eq!(rgb_frames[0], make_numbered_rgb(0, 8, 6));
                                assert_eq!(rgb_frames[1], make_numbered_rgb(2, 8, 6));
                                assert_eq!(rgb_frames[2], make_numbered_rgb(4, 8, 6));
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn strided_history_uses_source_numbers_and_never_pads_an_interior_hole() {
        for pad_policy in [PadPolicy::RepeatFirst, PadPolicy::RefuseShort] {
            let spec = FrameWindowSpec {
                num_frames: 3,
                fps_num: 8,
                fps_den: 1,
                width: 8,
                height: 6,
                pad_policy,
            };
            let clock = RationalClock::from_spec_1to1(&spec, 2).unwrap();
            for missing in [1, 2, 3] {
                let mut ring = FrameRingBuffer::new(spec.clone(), 2).unwrap();
                for k in (0..=4).filter(|&k| k != missing) {
                    ring.push_observation(make_numbered_observation(k, &clock, 8, 6, 4))
                        .unwrap();
                }
                let restored = FrameRingBuffer::load_state(&ring.save_state()).unwrap();
                for history in [&ring, &restored] {
                    let result = history.extract_aligned_window();
                    if missing == 2 {
                        assert_eq!(result.unwrap_err().refusal_code(), "FROB-REF-515");
                        continue;
                    }
                    let window = result.unwrap();
                    assert!(!window.padded);
                    assert_eq!(window.source_seqs, [0, 2, 4]);
                    for (i, seq) in [0, 2, 4].into_iter().enumerate() {
                        let obs = make_numbered_observation(seq, &clock, 8, 6, 4);
                        assert_eq!(window.features[i], obs.features);
                        assert_eq!(window.timestamps_ns[i], obs.timestamp_ns);
                        assert_eq!(window.packet_ids[i], obs.packet_id);
                        assert_eq!(window.rgb_frames.as_ref().unwrap()[i], obs.rgb.unwrap());
                    }
                }
            }
        }
    }

    #[test]
    fn gym_packet_origin_does_not_change_sampling_after_mid_slot_restore() {
        let spec = FrameWindowSpec {
            num_frames: 3,
            fps_num: 8,
            fps_den: 1,
            width: 8,
            height: 6,
            pad_policy: PadPolicy::RepeatFirst,
        };
        let mut gym = NumberedRgbGym::new(8, 6, "offset-clock");
        gym.packet_clock = Some((100, 125_000_000));
        let source = gym.frame_source_identity();
        let kin = VehicleKinematics::zoo_ackermann();
        let new_controller = || {
            WorldModelController::new(
                "wm:offset".to_owned(),
                "head:offset".to_owned(),
                spec.clone(),
                2,
                make_nonzero_head(6),
                ShieldLimits::default(),
            )
            .unwrap()
            .with_frame_source(source.clone())
            .unwrap()
            .with_control_clock(100, 1)
            .unwrap()
        };
        let mut ctrl = new_controller();
        ctrl.run_gym_rollout(&mut gym, &kin, 0.85, 14, 0.01)
            .unwrap();
        assert_eq!(gym.next_seq, 2);
        let mut restored = new_controller();
        restored.load_state(&ctrl.save_state()).unwrap();
        restored
            .run_gym_rollout(&mut gym, &kin, 0.85, 37, 0.01)
            .unwrap();
        assert_eq!(gym.next_seq, 5);
        assert_eq!(restored.inference_count, 3);
        let window = restored.ring.extract_aligned_window().unwrap();
        assert_eq!(window.source_seqs, [100, 102, 104]);
        assert_eq!(window.timestamps_ns, [0, 250_000_000, 500_000_000]);
        assert_eq!(
            window.packet_ids,
            ["gym-pkt:0100", "gym-pkt:0102", "gym-pkt:0104"]
        );
        for (i, seq) in [100, 102, 104].into_iter().enumerate() {
            assert_eq!(
                window.rgb_frames.as_ref().unwrap()[i],
                make_numbered_rgb(seq, 8, 6)
            );
        }
    }

    #[test]
    fn split_rollouts_and_checkpoint_restore_preserve_rgb_history_and_odd_splits() {
        let spec = FrameWindowSpec {
            num_frames: 3,
            fps_num: 10,
            fps_den: 1,
            width: 8,
            height: 6,
            pad_policy: PadPolicy::RepeatFirst,
        };
        let kin = VehicleKinematics::zoo_ackermann();
        let head = make_nonzero_head(6);

        let make_pair = || {
            let gym = NumberedRgbGym::new(8, 6, "split-odd-test");
            let backend = Arc::new(InspectingRgbBackend::new(spec.clone(), 6, b"split-odd-wm"));
            let ctrl = WorldModelController::new(
                "wm:split".to_owned(),
                "head:split".to_owned(),
                spec.clone(),
                2,
                head.clone(),
                ShieldLimits::default(),
            )
            .unwrap()
            .with_frame_source(gym.frame_source_identity())
            .unwrap()
            .try_with_backend(backend.clone(), vec!["block_mid".to_owned()], 19)
            .unwrap();
            (gym, backend, ctrl)
        };

        // 1. Continuous 15-tick rollout.
        let (mut gym_cont, be_cont, mut ctrl_cont) = make_pair();
        let rep_cont = ctrl_cont
            .run_gym_rollout(&mut gym_cont, &kin, 0.85, 15, 0.1)
            .unwrap();
        let calls_cont = be_cont.take_calls();
        // Stride 2 over 15 ticks (0..14) -> scheduled epochs 0,1,2,3,4,5,6,7 -> 8 inferences.
        assert_eq!(calls_cont.len(), 8);
        // Inference #2 (at k=4) must receive exact RGB frames [0, 2, 4] (never [2, 3, 4]!).
        assert_eq!(calls_cont[2].frames[0], make_numbered_rgb(0, 8, 6).pixels);
        assert_eq!(calls_cont[2].frames[1], make_numbered_rgb(2, 8, 6).pixels);
        assert_eq!(calls_cont[2].frames[2], make_numbered_rgb(4, 8, 6).pixels);

        // 2. Odd split across 5 calls: 1 + 2 + 3 + 4 + 5 = 15 ticks without checkpoint.
        let (mut gym_split, be_split, mut ctrl_split) = make_pair();
        for chunk in [1u64, 2, 3, 4, 5] {
            ctrl_split
                .run_gym_rollout(&mut gym_split, &kin, 0.85, chunk, 0.1)
                .unwrap();
        }
        let calls_split = be_split.take_calls();
        assert_eq!(calls_split.len(), calls_cont.len());
        for (a, b) in calls_cont.iter().zip(calls_split.iter()) {
            assert_eq!(
                (a.width, a.height, &a.frames),
                (b.width, b.height, &b.frames)
            );
        }
        assert_eq!(gym_split.pose(), gym_cont.pose());
        assert_eq!(ctrl_split.state_digest_hex(), ctrl_cont.state_digest_hex());

        // 3. Odd split with save_state/load_state into a fresh controller at tick 3 (mid-stride!).
        let (mut gym_ckpt, be_ckpt_a, mut ctrl_ckpt_a) = make_pair();
        ctrl_ckpt_a
            .run_gym_rollout(&mut gym_ckpt, &kin, 0.85, 3, 0.1)
            .unwrap();
        let blob = ctrl_ckpt_a.save_state();
        let mut calls_ckpt = be_ckpt_a.take_calls();

        let (_, be_ckpt_b, mut ctrl_ckpt_b) = make_pair();
        ctrl_ckpt_b.load_state(&blob).unwrap();
        ctrl_ckpt_b
            .run_gym_rollout(&mut gym_ckpt, &kin, 0.85, 12, 0.1)
            .unwrap();
        calls_ckpt.extend(be_ckpt_b.take_calls());

        assert_eq!(calls_ckpt.len(), calls_cont.len());
        for (a, b) in calls_cont.iter().zip(calls_ckpt.iter()) {
            assert_eq!(
                (a.width, a.height, &a.frames),
                (b.width, b.height, &b.frames)
            );
        }
        assert_eq!(gym_ckpt.pose(), gym_cont.pose());
        assert_eq!(ctrl_ckpt_b.state_digest_hex(), ctrl_cont.state_digest_hex());
        assert_eq!(
            ctrl_ckpt_b.shield_interventions,
            rep_cont.rollout.shield_interventions
        );
    }

    #[test]
    fn rational_clock_8hz_stride2_100hz_holds_proposal_and_runs_shield_every_tick() {
        let spec = FrameWindowSpec {
            num_frames: 3,
            fps_num: 8,
            fps_den: 1,
            width: 8,
            height: 6,
            pad_policy: PadPolicy::RepeatFirst,
        };
        let backend = Arc::new(InspectingRgbBackend::new(
            spec.clone(),
            6,
            b"cadence-8hz-100hz",
        ));
        let source = FrameSourceIdentity::Fixture {
            clip_digest: "b3:cadence8hz".to_owned(),
            scope: DatasetScope::Synthetic,
        };
        let mut ctrl = WorldModelController::new(
            "wm:cadence".to_owned(),
            "head:cadence".to_owned(),
            spec.clone(),
            2,
            make_nonzero_head(6),
            ShieldLimits {
                max_abs_steer_rad: 0.30,
                max_residual_steer_rad: 0.10,
                max_throttle: 0.8,
                max_brake: 0.8,
            },
        )
        .unwrap()
        .with_frame_source(source.clone())
        .unwrap()
        .with_control_clock(100, 1)
        .unwrap()
        .try_with_backend(backend.clone(), vec!["block_mid".to_owned()], 3)
        .unwrap();

        assert_eq!(ctrl.clock.control_ticks_per_window().unwrap(), (25, 1));

        let mut inferred_ticks = Vec::new();
        let mut held_shield_interventions = 0u64;
        let mut last_src: Option<u64> = None;

        for c in 0..100u64 {
            let src_idx = ctrl.clock.latest_causal_source_index(c).unwrap();
            let incoming = if last_src != Some(src_idx) {
                last_src = Some(src_idx);
                Some(make_numbered_observation(src_idx, &ctrl.clock, 8, 6, 6))
            } else {
                None
            };
            // Alternate extreme baseline steering on held ticks to prove the safety shield runs EVERY tick!
            let baseline = VehicleActionCmd {
                steer_rad: if c % 5 == 2 { 0.90 } else { 0.05 },
                throttle: 0.2,
                brake: 0.0,
            };
            let out = ctrl.step_control_tick(incoming, baseline).unwrap();
            assert!(out.command.steer_rad.abs() <= 0.30 + 1e-12);
            if out.inference_ran {
                inferred_ticks.push(c);
            } else if c % 5 == 2 {
                assert!(out.shield_intervened, "shield must run on held tick {c}");
                held_shield_interventions += 1;
            }
        }
        // 8 Hz, stride 2, 100 Hz control -> exact new window every 25 control ticks!
        assert_eq!(inferred_ticks, vec![0, 25, 50, 75]);
        assert!(held_shield_interventions >= 15);

        let calls = backend.take_calls();
        assert_eq!(calls.len(), 4);
        assert_eq!(calls[0].frames, vec![make_numbered_rgb(0, 8, 6).pixels; 3]);
        assert_eq!(
            calls[1].frames,
            vec![
                make_numbered_rgb(0, 8, 6).pixels,
                make_numbered_rgb(0, 8, 6).pixels,
                make_numbered_rgb(2, 8, 6).pixels
            ]
        );
        assert_eq!(
            calls[2].frames,
            vec![
                make_numbered_rgb(0, 8, 6).pixels,
                make_numbered_rgb(2, 8, 6).pixels,
                make_numbered_rgb(4, 8, 6).pixels
            ]
        );
        assert_eq!(
            calls[3].frames,
            vec![
                make_numbered_rgb(2, 8, 6).pixels,
                make_numbered_rgb(4, 8, 6).pixels,
                make_numbered_rgb(6, 8, 6).pixels
            ]
        );

        // Now verify RefuseShort (FROB-REF-515) under the same 8 Hz / stride 2 / 100 Hz cadence:
        // ticks 0..49 refuse with FROB-REF-515; tick 50 (source frame 4 -> [0, 2, 4]) succeeds!
        let mut spec_refuse = spec;
        spec_refuse.pad_policy = PadPolicy::RefuseShort;
        let backend_refuse = Arc::new(InspectingRgbBackend::new(
            spec_refuse.clone(),
            6,
            b"refuse-8hz",
        ));
        let mut ctrl_refuse = WorldModelController::new(
            "wm:cadence".to_owned(),
            "head:cadence".to_owned(),
            spec_refuse,
            2,
            make_nonzero_head(6),
            ShieldLimits::default(),
        )
        .unwrap()
        .with_frame_source(source)
        .unwrap()
        .with_control_clock(100, 1)
        .unwrap()
        .try_with_backend(backend_refuse.clone(), vec!["block_mid".to_owned()], 3)
        .unwrap();

        let mut last_src_r: Option<u64> = None;
        for c in 0..80u64 {
            let src_idx = ctrl_refuse.clock.latest_causal_source_index(c).unwrap();
            let incoming = if last_src_r != Some(src_idx) {
                last_src_r = Some(src_idx);
                Some(make_numbered_observation(
                    src_idx,
                    &ctrl_refuse.clock,
                    8,
                    6,
                    6,
                ))
            } else {
                None
            };
            let res = ctrl_refuse.step_control_tick(
                incoming,
                VehicleActionCmd {
                    steer_rad: 0.0,
                    throttle: 0.1,
                    brake: 0.0,
                },
            );
            if c < 50 {
                assert_eq!(res.unwrap_err().refusal_code(), "FROB-REF-515", "tick {c}");
            } else {
                let out = res.unwrap();
                if c == 50 {
                    assert!(out.inference_ran);
                    assert_eq!(out.window_source_seqs, vec![0, 2, 4]);
                    assert!(!out.window_padded);
                } else if c == 75 {
                    assert!(out.inference_ran);
                    assert_eq!(out.window_source_seqs, vec![2, 4, 6]);
                } else {
                    assert!(!out.inference_ran, "tick {c} must hold residual");
                }
            }
        }
        assert_eq!(backend_refuse.take_calls().len(), 2);
    }

    #[test]
    fn non_integral_vision_control_ratio_never_includes_future_samples() {
        // 30 Hz vision, stride 2, 100 Hz control -> exact ratio 20/3 = 6.666... ticks per window.
        let spec = FrameWindowSpec {
            num_frames: 3,
            fps_num: 30,
            fps_den: 1,
            width: 4,
            height: 4,
            pad_policy: PadPolicy::RepeatFirst,
        };
        let backend = Arc::new(InspectingRgbBackend::new(
            spec.clone(),
            4,
            b"non-int-30-100",
        ));
        let mut ctrl = WorldModelController::new(
            "wm:ratio".to_owned(),
            "head:ratio".to_owned(),
            spec,
            2,
            make_nonzero_head(4),
            ShieldLimits::default(),
        )
        .unwrap()
        .with_control_clock(100, 1)
        .unwrap()
        .try_with_backend(backend, vec!["block_mid".to_owned()], 5)
        .unwrap();

        assert_eq!(ctrl.clock.control_ticks_per_window().unwrap(), (20, 3));

        let mut inferred = Vec::new();
        let mut last_src: Option<u64> = None;
        for c in 0..45u64 {
            let max_causal = ctrl.clock.latest_causal_source_index(c).unwrap();
            let ctrl_t_ns = ctrl.clock.control_time_ns(c).unwrap();
            // Verify strict causality in exact rational arithmetic: max_causal / 30 <= c / 100 < (max_causal+1) / 30.
            assert!(u128::from(max_causal) * 100 <= u128::from(c) * 30);
            assert!(u128::from(max_causal + 1) * 100 > u128::from(c) * 30);
            let incoming = if last_src != Some(max_causal) {
                last_src = Some(max_causal);
                let obs = make_numbered_observation(max_causal, &ctrl.clock, 4, 4, 4);
                assert!(obs.timestamp_ns <= ctrl_t_ns);
                Some(obs)
            } else {
                None
            };
            let out = ctrl
                .step_control_tick(
                    incoming,
                    VehicleActionCmd {
                        steer_rad: 0.0,
                        throttle: 0.1,
                        brake: 0.0,
                    },
                )
                .unwrap();
            for &seq in &out.window_source_seqs {
                assert!(seq <= max_causal, "future frame {seq} leaked at tick {c}");
            }
            if out.inference_ran {
                inferred.push(c);
            }
        }
        // Transitions of floor(3*c / 20): 0, 7, 14, 20, 27, 34, 40.
        assert_eq!(inferred, vec![0, 7, 14, 20, 27, 34, 40]);

        // Directly supplying a future-timestamped frame must be refused with FROB-REF-512!
        let future_obs = FrameObservation {
            source_seq: 999,
            timestamp_ns: ctrl.clock.control_time_ns(ctrl.control_tick).unwrap() + 1,
            packet_id: "future:999".to_owned(),
            features: vec![0.1; 4],
            rgb: Some(make_numbered_rgb(999, 4, 4)),
        };
        let err = ctrl
            .step_control_tick(
                Some(future_obs),
                VehicleActionCmd {
                    steer_rad: 0.0,
                    throttle: 0.1,
                    brake: 0.0,
                },
            )
            .unwrap_err();
        assert_eq!(err.refusal_code(), "FROB-REF-512");
    }

    #[test]
    fn reset_episode_shape_mismatch_backend_spec_and_incompatible_state_refusals() {
        let spec = FrameWindowSpec {
            num_frames: 2,
            fps_num: 10,
            fps_den: 1,
            width: 8,
            height: 6,
            pad_policy: PadPolicy::RepeatFirst,
        };
        let source_a = FrameSourceIdentity::Fixture {
            clip_digest: "clip-a".to_owned(),
            scope: DatasetScope::Synthetic,
        };
        let source_b = FrameSourceIdentity::Fixture {
            clip_digest: "clip-b".to_owned(),
            scope: DatasetScope::Synthetic,
        };
        let backend = Arc::new(InspectingRgbBackend::new(spec.clone(), 4, b"spec-ok"));

        // Mismatched backend window_spec must fail immediately in try_with_backend AND on step with with_backend.
        let bad_spec = FrameWindowSpec {
            width: 16,
            ..spec.clone()
        };
        let bad_backend = Arc::new(InspectingRgbBackend::new(bad_spec, 4, b"spec-bad"));
        let err_attach = WorldModelController::new(
            "wm:x".to_owned(),
            "head:x".to_owned(),
            spec.clone(),
            1,
            make_nonzero_head(4),
            ShieldLimits::default(),
        )
        .unwrap()
        .try_with_backend(bad_backend.clone(), vec![], 1)
        .unwrap_err();
        assert_eq!(err_attach.refusal_code(), "FROB-REF-512");

        let mut ctrl_lazy_bad = WorldModelController::new(
            "wm:x".to_owned(),
            "head:x".to_owned(),
            spec.clone(),
            1,
            make_nonzero_head(4),
            ShieldLimits::default(),
        )
        .unwrap()
        .with_backend(bad_backend, vec![], 1);
        assert_eq!(
            ctrl_lazy_bad
                .step(
                    vec![0.1; 4],
                    VehicleActionCmd {
                        steer_rad: 0.0,
                        throttle: 0.0,
                        brake: 0.0,
                    },
                )
                .unwrap_err()
                .refusal_code(),
            "FROB-REF-512"
        );

        let mut ctrl = WorldModelController::new(
            "wm:x".to_owned(),
            "head:x".to_owned(),
            spec.clone(),
            1,
            make_nonzero_head(4),
            ShieldLimits::default(),
        )
        .unwrap()
        .with_frame_source(source_a)
        .unwrap()
        .try_with_backend(backend.clone(), vec!["block_mid".to_owned()], 1)
        .unwrap();

        // Shape mismatch: RGB frame 4x4 against 8x6 manifest -> FROB-REF-512.
        let bad_rgb_obs = FrameObservation {
            source_seq: 0,
            timestamp_ns: 0,
            packet_id: "bad-shape".to_owned(),
            features: vec![0.1; 4],
            rgb: Some(make_numbered_rgb(0, 4, 4)),
        };
        assert_eq!(
            ctrl.step_control_tick(
                Some(bad_rgb_obs),
                VehicleActionCmd {
                    steer_rad: 0.0,
                    throttle: 0.1,
                    brake: 0.0,
                },
            )
            .unwrap_err()
            .refusal_code(),
            "FROB-REF-512"
        );

        // Push valid RGB frame, then attempt feature-only (mixed RGB/non-RGB) -> FROB-REF-512.
        let good0 = make_numbered_observation(0, &ctrl.clock, 8, 6, 4);
        let out_ep0 = ctrl
            .step_control_tick(
                Some(good0.clone()),
                VehicleActionCmd {
                    steer_rad: 0.0,
                    throttle: 0.1,
                    brake: 0.0,
                },
            )
            .unwrap();
        let mixed_obs = FrameObservation {
            source_seq: 1,
            timestamp_ns: ctrl.clock.source_time_ns(1).unwrap(),
            packet_id: "mixed".to_owned(),
            features: vec![0.2; 4],
            rgb: None,
        };
        assert_eq!(
            ctrl.step_control_tick(
                Some(mixed_obs),
                VehicleActionCmd {
                    steer_rad: 0.0,
                    throttle: 0.1,
                    brake: 0.0,
                },
            )
            .unwrap_err()
            .refusal_code(),
            "FROB-REF-512"
        );

        // Save state, tamper integrity tag -> rejected; restore into different frame source -> rejected atomically!
        let saved = ctrl.save_state();
        let mut tampered = saved.clone();
        let last_idx = tampered.len() - 1;
        tampered[last_idx] ^= 0xFF;
        let mut ctrl_tamper = ctrl.clone();
        assert_eq!(
            ctrl_tamper
                .load_state(&tampered)
                .unwrap_err()
                .refusal_code(),
            "FROB-REF-512"
        );

        let mut ctrl_other_source = WorldModelController::new(
            "wm:x".to_owned(),
            "head:x".to_owned(),
            spec.clone(),
            1,
            make_nonzero_head(4),
            ShieldLimits::default(),
        )
        .unwrap()
        .with_frame_source(source_b)
        .unwrap()
        .try_with_backend(backend, vec!["block_mid".to_owned()], 1)
        .unwrap();
        let before = ctrl_other_source.clone();
        assert_eq!(
            ctrl_other_source
                .load_state(&saved)
                .unwrap_err()
                .refusal_code(),
            "FROB-REF-512"
        );
        assert_eq!(
            ctrl_other_source, before,
            "failed load_state must leave controller untouched"
        );

        // Legacy FRBRING1 checkpoint magic must be rejected cleanly.
        let mut old_ring = ctrl.ring.save_state();
        old_ring[..8].copy_from_slice(b"FRBRING1");
        assert_eq!(
            FrameRingBuffer::load_state(&old_ring)
                .unwrap_err()
                .refusal_code(),
            "FROB-REF-512"
        );

        // Episode reset must clear both feature + RGB buffers and counters so episode 0 never leaks.
        ctrl.reset_episode();
        assert_eq!(ctrl.control_tick, 0);
        assert_eq!(ctrl.inference_count, 0);
        assert!(ctrl.ring.is_empty());
        assert!(!ctrl.ring.has_rgb());
        assert_eq!(ctrl.ring.episode_id, 1);
        let out_ep1 = ctrl
            .step_control_tick(
                Some(good0),
                VehicleActionCmd {
                    steer_rad: 0.0,
                    throttle: 0.1,
                    brake: 0.0,
                },
            )
            .unwrap();
        assert_eq!(out_ep1.command, out_ep0.command);
        assert_eq!(out_ep1.window_source_seqs, vec![0, 0]);
    }

    #[test]
    fn controller_id_binds_weight_source_pad_policy_and_rational_clock() {
        let base_spec = FrameWindowSpec {
            num_frames: 4,
            fps_num: 8,
            fps_den: 1,
            width: 16,
            height: 12,
            pad_policy: PadPolicy::RepeatFirst,
        };
        let head = make_nonzero_head(4);
        let make = |model_wid: &str,
                    head_wid: &str,
                    src: FrameSourceIdentity,
                    pad: PadPolicy,
                    ctrl_hz: (u32, u32),
                    dims: (u32, u32)| {
            let spec = FrameWindowSpec {
                pad_policy: pad,
                width: dims.0,
                height: dims.1,
                ..base_spec.clone()
            };
            WorldModelController::new(
                "wm:same-display".to_owned(),
                head_wid.to_owned(),
                spec,
                2,
                head.clone(),
                ShieldLimits::default(),
            )
            .unwrap()
            .with_model_weight_id(model_wid)
            .unwrap()
            .with_frame_source(src)
            .unwrap()
            .with_control_clock(ctrl_hz.0, ctrl_hz.1)
            .unwrap()
        };

        let src_a = FrameSourceIdentity::Fixture {
            clip_digest: "clip-1".to_owned(),
            scope: DatasetScope::Synthetic,
        };
        let src_b = FrameSourceIdentity::Fixture {
            clip_digest: "clip-2".to_owned(),
            scope: DatasetScope::Synthetic,
        };
        let src_pub = FrameSourceIdentity::Fixture {
            clip_digest: "clip-1".to_owned(),
            scope: DatasetScope::Public,
        };

        let c_base = make(
            "w:model-a",
            "w:head-a",
            src_a.clone(),
            PadPolicy::RepeatFirst,
            (100, 1),
            (16, 12),
        );
        let c_equiv_clock = make(
            "w:model-a",
            "w:head-a",
            src_a.clone(),
            PadPolicy::RepeatFirst,
            (200, 2),
            (16, 12),
        );
        assert_eq!(c_base.controller_id(), c_equiv_clock.controller_id());

        let variants = [
            make(
                "w:model-b",
                "w:head-a",
                src_a.clone(),
                PadPolicy::RepeatFirst,
                (100, 1),
                (16, 12),
            ),
            make(
                "w:model-a",
                "w:head-b",
                src_a.clone(),
                PadPolicy::RepeatFirst,
                (100, 1),
                (16, 12),
            ),
            make(
                "w:model-a",
                "w:head-a",
                src_b,
                PadPolicy::RepeatFirst,
                (100, 1),
                (16, 12),
            ),
            make(
                "w:model-a",
                "w:head-a",
                src_pub,
                PadPolicy::RepeatFirst,
                (100, 1),
                (16, 12),
            ),
            make(
                "w:model-a",
                "w:head-a",
                src_a.clone(),
                PadPolicy::RefuseShort,
                (100, 1),
                (16, 12),
            ),
            make(
                "w:model-a",
                "w:head-a",
                src_a.clone(),
                PadPolicy::RepeatFirst,
                (50, 1),
                (16, 12),
            ),
            make(
                "w:model-a",
                "w:head-a",
                src_a,
                PadPolicy::RepeatFirst,
                (100, 1),
                (32, 24),
            ),
        ];
        let base_id = c_base.controller_id();
        let saved = c_base.save_state();
        for (i, mut variant) in variants.into_iter().enumerate() {
            assert_ne!(
                variant.controller_id(),
                base_id,
                "variant {i} collided on ControllerId"
            );
            assert_eq!(
                variant.load_state(&saved).unwrap_err().refusal_code(),
                "FROB-REF-512",
                "variant {i} must refuse cross-identity checkpoint restore"
            );
        }
    }

    #[test]
    fn planted_missing_counter_and_rgb_only_permutation_are_caught() {
        let spec = FrameWindowSpec {
            num_frames: 3,
            fps_num: 8,
            fps_den: 1,
            width: 8,
            height: 6,
            pad_policy: PadPolicy::RepeatFirst,
        };
        let source = FrameSourceIdentity::Fixture {
            clip_digest: "fixture-neg-ctrl".to_owned(),
            scope: DatasetScope::Synthetic,
        };
        let make_ctrl = || {
            let be = Arc::new(InspectingRgbBackend::new(spec.clone(), 6, b"neg-ctrl-wm"));
            let c = WorldModelController::new(
                "wm:neg".to_owned(),
                "head:neg".to_owned(),
                spec.clone(),
                2,
                make_nonzero_head(6),
                ShieldLimits::default(),
            )
            .unwrap()
            .with_frame_source(source.clone())
            .unwrap()
            .with_control_clock(100, 1)
            .unwrap()
            .try_with_backend(be.clone(), vec!["block_mid".to_owned()], 7)
            .unwrap();
            (c, be)
        };

        // 1. Planted missing counter: if a buggy restore forgets to restore `control_tick` (resets it to 0)
        //    after saving at tick 40, the restored suffix must diverge from the continuous run!
        let (mut cont, _) = make_ctrl();
        let mut cont_cmds = Vec::new();
        let mut last_src: Option<u64> = None;
        let mut saved_at_40 = Vec::new();
        for c in 0..80u64 {
            let src_idx = cont.clock.latest_causal_source_index(c).unwrap();
            let incoming = if last_src != Some(src_idx) {
                last_src = Some(src_idx);
                Some(make_numbered_observation(src_idx, &cont.clock, 8, 6, 6))
            } else {
                None
            };
            let out = cont
                .step_control_tick(
                    incoming,
                    VehicleActionCmd {
                        steer_rad: 0.01,
                        throttle: 0.1,
                        brake: 0.0,
                    },
                )
                .unwrap();
            cont_cmds.push(out);
            if c == 39 {
                saved_at_40 = cont.save_state();
            }
        }
        let (mut planted_buggy, _) = make_ctrl();
        planted_buggy.load_state(&saved_at_40).unwrap();
        // Plant missing counter: forget `last_inference_epoch` so tick 40 spuriously re-infers on [1, 3] instead of holding [0, 2]!
        planted_buggy.last_inference_epoch = None;
        let mut first_counter_div: Option<u64> = None;
        let mut last_src_b = planted_buggy.last_observed_source_index;
        for c in 40..80u64 {
            let src_idx = planted_buggy.clock.latest_causal_source_index(c).unwrap();
            let incoming = if last_src_b != Some(src_idx) {
                last_src_b = Some(src_idx);
                Some(make_numbered_observation(
                    src_idx,
                    &planted_buggy.clock,
                    8,
                    6,
                    6,
                ))
            } else {
                None
            };
            let out = planted_buggy
                .step_control_tick(
                    incoming,
                    VehicleActionCmd {
                        steer_rad: 0.01,
                        throttle: 0.1,
                        brake: 0.0,
                    },
                )
                .unwrap();
            if out.command != cont_cmds[c as usize].command
                || out.inference_ran != cont_cmds[c as usize].inference_ran
            {
                first_counter_div = Some(c);
                break;
            }
        }
        assert_eq!(
            first_counter_div,
            Some(40),
            "planted missing cadence counter must be caught immediately at tick 40"
        );

        // 2. Planted RGB-only permutation with identical feature vectors: swap RGB of source frames 2 and 4.
        let (mut perm_ctrl, _) = make_ctrl();
        let mut last_src_p: Option<u64> = None;
        let mut first_rgb_div: Option<u64> = None;
        for c in 0..80u64 {
            let src_idx = perm_ctrl.clock.latest_causal_source_index(c).unwrap();
            let incoming = if last_src_p != Some(src_idx) {
                last_src_p = Some(src_idx);
                let mut obs = make_numbered_observation(src_idx, &perm_ctrl.clock, 8, 6, 6);
                let rgb_idx = match src_idx {
                    2 => 4,
                    4 => 2,
                    other => other,
                };
                obs.rgb = Some(make_numbered_rgb(rgb_idx, 8, 6));
                Some(obs)
            } else {
                None
            };
            let out = perm_ctrl
                .step_control_tick(
                    incoming,
                    VehicleActionCmd {
                        steer_rad: 0.01,
                        throttle: 0.1,
                        brake: 0.0,
                    },
                )
                .unwrap();
            if out.command != cont_cmds[c as usize].command
                || out.window_frame_digests != cont_cmds[c as usize].window_frame_digests
            {
                first_rgb_div = Some(c);
                break;
            }
        }
        assert_eq!(
            first_rgb_div,
            Some(25),
            "planted RGB-only permutation (features fixed) must be caught at tick 25 when source frame 2 enters window"
        );
    }

    #[test]
    fn subprocess_visual_gym_bounds_stdout_drains_stderr_and_enforces_canonical_base64() {
        use std::io::Cursor;

        // Non-zero trailing padding bits must be refused while canonical padding succeeds.
        assert_eq!(decode_base64_bytes("AA==").unwrap(), vec![0]);
        assert_eq!(decode_base64_bytes("AAA=").unwrap(), vec![0, 0]);
        assert!(decode_base64_bytes("AB==").is_err());
        assert!(decode_base64_bytes("AAB=").is_err());

        // Bounded line reader rejects oversized newline-free payloads without reading the full stream.
        let mut oversized = Cursor::new(vec![b'x'; 256]);
        assert!(read_bounded_line(&mut oversized, 32).is_err());
        assert!(oversized.position() <= 33);

        // Subprocess writing >300 KiB to stderr must not deadlock, and omitting `frame_digest`
        // on a subsequent tick must clear the stale previous digest.
        let root =
            std::env::temp_dir().join(format!("frob-visual-gym-drain-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let noisy_py = root.join("noisy_gym.py");
        std::fs::write(
            &noisy_py,
            r#"import json, sys
sys.stderr.write("w" * (320 * 1024))
sys.stderr.flush()
sys.stdout.write(json.dumps({"ready": True, "renderer": "noisy"}) + "\n")
sys.stdout.flush()
tick = 0
for raw in sys.stdin:
    line = raw.strip()
    if not line:
        continue
    msg = json.loads(line)
    if msg.get("cmd") == "quit":
        break
    tick += 1
    dim = int(msg.get("feat_dim", 2))
    resp = {"ok": True, "features": [0.1] * dim}
    if tick == 1:
        resp["frame_digest"] = "tick-1-digest"
    sys.stdout.write(json.dumps(resp) + "\n")
    sys.stdout.flush()
"#,
        )
        .unwrap();
        let kin = VehicleKinematics::zoo_ackermann();
        let plant = KinematicBicycleGym::new(
            GymPose {
                x_m: 0.0,
                y_m: 0.0,
                yaw_rad: 0.0,
                speed_mps: 2.0,
                t_s: 0.0,
            },
            kin,
            0.85,
            3.5,
            3.0,
            vec![],
        )
        .unwrap();
        let mut env = SubprocessVisualGym::spawn(
            plant,
            &VisualRendererConfig {
                program: "python3".to_owned(),
                args: vec![noisy_py.to_string_lossy().into_owned()],
                width: 16,
                height: 12,
                browser: "chromium".to_owned(),
                startup_timeout_ms: 10_000,
                tick_timeout_ms: 5_000,
                capture_rgb: false,
            },
        )
        .unwrap();
        let _ = env.observe(2).unwrap();
        assert_eq!(env.last_frame_digest.as_deref(), Some("tick-1-digest"));
        let _ = env.observe(2).unwrap();
        assert_eq!(env.last_frame_digest, None);
    }
}
