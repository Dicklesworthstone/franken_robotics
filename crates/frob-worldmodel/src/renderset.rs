//! Offline Render-Set Planning, Bounded Rawframe Import, Exact `f64` Degradation Chain,
//! and Verification Engine (`UWM-12`, schema `frob.wm.renderset/1`, `FROB-REF-519`).
//!
//! A render set is offline synthetic data — NEVER an observation, NEVER fed to physics,
//! sensors, controllers, or shields, and NEVER claiming photorealism (`ADR-WM-06`).
//!
//! Capabilities:
//! 1. **Deterministic planning (`plan_renderset`)**: exact `f64` kinematics & labels for the
//!    five canonical families (`cruise`, `turn` with `KA-266` `R = L / tan(delta)`, `brake`
//!    clamped at stop, `hazard` collinear & perpendicular TTC, and `static`), lateral-g
//!    feasibility filtering (`|a_y| <= 0.9 * g`), and single-factor minimal pairs (`physics`
//!    and `nuisance`).
//! 2. **Bounded raw RGBA8 reader (`decode_rawframe_bounded` / `decode_rawframe_sequence`)**:
//!    parses `frob.wm.rawframe/1` (JSON header `<= 4 KiB`, exact `width * height * 4` byte
//!    payload, monotonic `frame_index`, zero image-decoding crates).
//! 3. **Exact `f64` degradation chain (`degrade_frame_f64` / `degrade_clip_to_npy`)**:
//!    sub-frame motion-blur average -> Brown-Conrady radial distortion with analytical
//!    monotonicity validation (`FROB-REF-802`) and safeguarded Newton-bisection inverse
//!    (`|delta_r| <= 1e-12`) -> BLAKE3-keyed Poisson-Gaussian sensor noise -> single
//!    round-half-even to `0..=255`, written as exact `<f4` `(T, H, W, 3)` `.npy`.
//! 4. **Import & Verification (`import_renderset`, `check_renderset`)**: enforces all six
//!    ordered `FROB-REF-519` checks (`frame-count`, `label-misaligned`, `missing-identity`,
//!    `asset-licence`, `digest-mismatch`, `pair-noise-floor`), assigns `DatasetScope::Synthetic`,
//!    and joins all admitted asset licences into `WmMark`.
//!
//! Determinism D0; zero `unsafe`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use frob_core::json::{INT53_MAX, Json, Limits, admit};
use frob_core::registry::toml::{self, Fields, Value as TomlValue};
use frob_weights::{domain_hash, domain_hash_hex};

use crate::WorldModelError;
use crate::license::{DatasetScope, MAX_MANIFEST_BYTES, WmMark, WorldModelManifest};
use crate::npy::{MAX_ARRAY_BYTES, NpyArray, NpyDtype};
use crate::physics_audit::{STANDARD_GRAVITY_MPS2, TrajectoryPoint, menger_curvature};

/// Maximum `frob.wm.rawframe/1` JSON header length in bytes (`4 KiB`, `UWM-12` §3).
pub const MAX_RAWFRAME_HEADER_BYTES: usize = 4096;

/// Lateral acceleration feasibility cap as a fraction of standard gravity (`0.9 * g`, `UWM-12` §1).
pub const MAX_LATERAL_G_FRACTION: f64 = 0.9;

/// Safeguarded Newton-bisection stopping tolerance for Brown-Conrady radial inverse (`UWM-12` §5).
pub const DISTORTION_NEWTON_TOL: f64 = 1e-12;

/// Upper bound on total planned frames per render-set plan (prevents unbounded allocations).
const MAX_PLAN_FRAMES: usize = 500_000;

/// Renderer identity metadata required on every offline render set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RendererIdentity {
    pub browser: String,
    pub gpu_vendor: String,
    pub shader_hash: String,
    pub seed: u64,
    pub same_host: bool,
}

/// One frame + label alignment record in a render set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderFrameLabel {
    pub frame_index: usize,
    pub timestamp_ms: u64,
    pub frame_digest_hex: String,
}

/// Asset licence attestation row (`assets.toml`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderAssetRecord {
    pub asset_id: String,
    pub licence_admitted: bool,
}

/// Full asset licence entry used during render-set import so `WmMark` joins asset licence IDs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderAssetLicence {
    pub asset_id: String,
    pub licence_id: String,
    pub licence_admitted: bool,
}

impl RenderAssetLicence {
    #[must_use]
    pub fn to_record(&self) -> RenderAssetRecord {
        RenderAssetRecord {
            asset_id: self.asset_id.clone(),
            licence_admitted: self.licence_admitted,
        }
    }
}

/// Input record checked by [`check_renderset`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderSetRecord {
    pub plan_frame_count: usize,
    pub frames: Vec<RenderFrameLabel>,
    pub identity: RendererIdentity,
    pub assets: Vec<RenderAssetRecord>,
    pub declared_set_digest_hex: String,
    /// Optional paired base-frame re-render digests (`(first_hex, second_hex)`).
    pub pair_base_digests: Option<(String, String)>,
}

/// Verified receipt emitted when all six `FROB-REF-519` checks pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderSetCheckReceipt {
    pub frame_count: usize,
    pub computed_set_digest_hex: String,
    pub is_data_not_observation: bool,
}

/// Camera geometry and target model window facts (`camera.toml`, `UWM-12` §Scope).
#[derive(Debug, Clone, PartialEq)]
pub struct RenderCameraConfig {
    pub wheelbase_m: f64,
    pub ego_width_m: f64,
    pub corridor_margin_m: f64,
    pub fov_deg: f64,
    pub mount_pose_m: [f64; 3],
    pub width: u32,
    pub height: u32,
    pub fps_num: u32,
    pub fps_den: u32,
    pub num_frames: usize,
    pub frame_stride: usize,
}

impl RenderCameraConfig {
    /// Canonical `UWM-12` passenger-car camera configuration (`L = 2.70 m`, 256x144 CI size).
    #[must_use]
    pub const fn default_ci() -> Self {
        Self {
            wheelbase_m: 2.70,
            ego_width_m: 1.85,
            corridor_margin_m: 0.25,
            fov_deg: 70.0,
            mount_pose_m: [1.20, 0.0, 1.35],
            width: 256,
            height: 144,
            fps_num: 8,
            fps_den: 1,
            num_frames: 16,
            frame_stride: 1,
        }
    }

    /// Validate all camera parameters, refusing invalid values with `FROB-REF-802`.
    pub fn validate(&self) -> Result<(), WorldModelError> {
        if !self.wheelbase_m.is_finite() || self.wheelbase_m <= 0.0 {
            return Err(invalid_arg(
                "camera.wheelbase_m",
                "wheelbase_m must be finite and > 0",
            ));
        }
        if !self.ego_width_m.is_finite() || self.ego_width_m <= 0.0 {
            return Err(invalid_arg(
                "camera.ego_width_m",
                "ego_width_m must be finite and > 0",
            ));
        }
        if !self.corridor_margin_m.is_finite() || self.corridor_margin_m < 0.0 {
            return Err(invalid_arg(
                "camera.corridor_margin_m",
                "corridor_margin_m must be finite and >= 0",
            ));
        }
        if !self.fov_deg.is_finite() || self.fov_deg <= 0.0 || self.fov_deg >= 180.0 {
            return Err(invalid_arg(
                "camera.fov_deg",
                "fov_deg must be finite in (0, 180)",
            ));
        }
        if self.mount_pose_m.iter().any(|v| !v.is_finite()) {
            return Err(invalid_arg(
                "camera.mount_pose_m",
                "mount_pose_m coordinates must be finite",
            ));
        }
        if self.width == 0 || self.height == 0 {
            return Err(invalid_arg(
                "camera.dimensions",
                "width and height must be > 0",
            ));
        }
        if self.fps_num == 0 || self.fps_den == 0 {
            return Err(invalid_arg("camera.fps", "fps_num and fps_den must be > 0"));
        }
        if u128::from(self.fps_num) > u128::from(self.fps_den) * 1000 {
            return Err(invalid_arg(
                "camera.fps",
                "camera frame rate must be <= 1000 Hz so integer millisecond timestamps stay strictly monotonic",
            ));
        }
        if self.num_frames == 0 || self.frame_stride == 0 {
            return Err(invalid_arg(
                "camera.window",
                "num_frames and frame_stride must be > 0",
            ));
        }
        Ok(())
    }

    /// Verify that `camera.toml`'s model-window input facts match `manifest` (`UWM-12` §Scope).
    pub fn matches_model_manifest(
        &self,
        manifest: &WorldModelManifest,
    ) -> Result<(), WorldModelError> {
        self.validate()?;
        if self.width != manifest.frame_width {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "camera width {} != model manifest frame_width {}",
                    self.width, manifest.frame_width
                ),
            });
        }
        if self.height != manifest.frame_height {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "camera height {} != model manifest frame_height {}",
                    self.height, manifest.frame_height
                ),
            });
        }
        if self.fps_num != manifest.fps_num || self.fps_den != manifest.fps_den {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "camera fps {}/{} != model manifest fps {}/{}",
                    self.fps_num, self.fps_den, manifest.fps_num, manifest.fps_den
                ),
            });
        }
        if self.num_frames != manifest.num_frames {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "camera num_frames {} != model manifest num_frames {}",
                    self.num_frames, manifest.num_frames
                ),
            });
        }
        if let Some(m_stride) = manifest.release_facts.frame_stride
            && self.frame_stride != m_stride as usize
        {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "camera frame_stride {} != model manifest frame_stride {}",
                    self.frame_stride, m_stride
                ),
            });
        }
        Ok(())
    }

    /// Swept corridor half-width `w = ego_width / 2 + corridor_margin`.
    #[must_use]
    pub fn corridor_half_width_m(&self) -> f64 {
        0.5 * self.ego_width_m + self.corridor_margin_m
    }
}

/// Family parameter grids for offline render-set planning (`families.toml`, `UWM-12` §1).
#[derive(Debug, Clone, PartialEq)]
pub struct RenderFamiliesConfig {
    pub frames_per_clip: usize,
    pub cruise_speeds_mps: Vec<f64>,
    pub turn_speeds_mps: Vec<f64>,
    pub turn_steer_deg: Vec<f64>,
    pub brake_v0_mps: Vec<f64>,
    pub brake_ax_mps2: Vec<f64>,
    pub hazard_speeds_mps: Vec<f64>,
    pub hazard_ttcs_s: Vec<f64>,
    pub hazard_actor_speeds_mps: Vec<f64>,
    pub hazard_actor_radius_m: f64,
    pub static_speeds_mps: Vec<f64>,
}

impl RenderFamiliesConfig {
    /// Canonical full grid specified in `UWM-12` §1.
    #[must_use]
    pub fn canonical_default() -> Self {
        Self {
            frames_per_clip: 16,
            cruise_speeds_mps: (1..=20).map(|i| (i * 2) as f64).collect(),
            turn_speeds_mps: vec![5.0, 10.0, 15.0, 20.0],
            turn_steer_deg: vec![-15.0, -10.0, -5.0, 5.0, 10.0, 15.0],
            brake_v0_mps: vec![10.0, 15.0, 20.0, 25.0],
            brake_ax_mps2: vec![-2.0, -4.0, -6.0, -8.0],
            hazard_speeds_mps: vec![10.0, 15.0, 20.0],
            hazard_ttcs_s: vec![1.0, 2.0, 3.0, 4.0, 6.0],
            hazard_actor_speeds_mps: vec![0.0, 5.0],
            hazard_actor_radius_m: 0.5,
            static_speeds_mps: vec![5.0, 10.0, 20.0],
        }
    }

    /// Compact CI grid (2 base clips per family, 16 frames each).
    #[must_use]
    pub fn ci_mini() -> Self {
        Self {
            frames_per_clip: 16,
            cruise_speeds_mps: vec![10.0, 20.0],
            turn_speeds_mps: vec![10.0, 20.0],
            turn_steer_deg: vec![5.0],
            brake_v0_mps: vec![20.0],
            brake_ax_mps2: vec![-4.0, -5.0],
            hazard_speeds_mps: vec![15.0],
            hazard_ttcs_s: vec![2.0, 4.0],
            hazard_actor_speeds_mps: vec![0.0],
            hazard_actor_radius_m: 0.5,
            static_speeds_mps: vec![5.0, 10.0],
        }
    }

    pub fn validate(&self) -> Result<(), WorldModelError> {
        if self.frames_per_clip == 0 {
            return Err(invalid_arg(
                "families.frames_per_clip",
                "frames_per_clip must be >= 1",
            ));
        }
        if self
            .cruise_speeds_mps
            .iter()
            .any(|v| !v.is_finite() || *v <= 0.0)
        {
            return Err(invalid_arg(
                "families.cruise_speeds_mps",
                "all cruise speeds must be finite and > 0",
            ));
        }
        if self
            .turn_speeds_mps
            .iter()
            .any(|v| !v.is_finite() || *v <= 0.0)
        {
            return Err(invalid_arg(
                "families.turn_speeds_mps",
                "all turn speeds must be finite and > 0",
            ));
        }
        if self
            .turn_steer_deg
            .iter()
            .any(|d| !d.is_finite() || *d == 0.0 || d.abs() >= 89.0)
        {
            return Err(invalid_arg(
                "families.turn_steer_deg",
                "turn steer angles must be finite, non-zero, and |deg| < 89",
            ));
        }
        if self
            .brake_v0_mps
            .iter()
            .any(|v| !v.is_finite() || *v <= 0.0)
        {
            return Err(invalid_arg(
                "families.brake_v0_mps",
                "brake_v0_mps entries must be finite and > 0",
            ));
        }
        if self
            .brake_ax_mps2
            .iter()
            .any(|a| !a.is_finite() || *a >= 0.0)
        {
            return Err(invalid_arg(
                "families.brake_ax_mps2",
                "brake_ax_mps2 entries must be finite and < 0",
            ));
        }
        if self
            .hazard_speeds_mps
            .iter()
            .any(|v| !v.is_finite() || *v <= 0.0)
        {
            return Err(invalid_arg(
                "families.hazard_speeds_mps",
                "hazard_speeds_mps entries must be finite and > 0",
            ));
        }
        if self
            .hazard_ttcs_s
            .iter()
            .any(|t| !t.is_finite() || *t <= 0.0)
        {
            return Err(invalid_arg(
                "families.hazard_ttcs_s",
                "hazard_ttcs_s entries must be finite and > 0",
            ));
        }
        if self
            .hazard_actor_speeds_mps
            .iter()
            .any(|u| !u.is_finite() || *u < 0.0)
        {
            return Err(invalid_arg(
                "families.hazard_actor_speeds_mps",
                "hazard_actor_speeds_mps entries must be finite and >= 0",
            ));
        }
        if !self.hazard_actor_radius_m.is_finite() || self.hazard_actor_radius_m < 0.0 {
            return Err(invalid_arg(
                "families.hazard_actor_radius_m",
                "hazard_actor_radius_m must be finite and >= 0",
            ));
        }
        if self
            .static_speeds_mps
            .iter()
            .any(|v| !v.is_finite() || *v <= 0.0)
        {
            return Err(invalid_arg(
                "families.static_speeds_mps",
                "static_speeds_mps entries must be finite and > 0",
            ));
        }
        Ok(())
    }
}

/// Frozen scene factor values carried on every planned clip (`UWM-12` §2).
#[derive(Debug, Clone, PartialEq)]
pub struct SceneFactors {
    pub speed_scale: f64,
    pub brake_ax: Option<f64>,
    pub ttc: Option<f64>,
    pub sun_elevation: f64,
    pub fog_density: f64,
    pub surface_look: String,
    pub actor_skin: String,
}

impl Default for SceneFactors {
    fn default() -> Self {
        Self {
            speed_scale: 1.0,
            brake_ax: None,
            ttc: None,
            sun_elevation: 35.0,
            fog_density: 0.0,
            surface_look: "dry".to_owned(),
            actor_skin: "sedan_white".to_owned(),
        }
    }
}

impl SceneFactors {
    /// Return the exact list of frozen factor field names that differ from `other`.
    #[must_use]
    pub fn diff_fields(&self, other: &Self) -> Vec<&'static str> {
        let mut diffs = Vec::new();
        if self.speed_scale.to_bits() != other.speed_scale.to_bits() {
            diffs.push("speed_scale");
        }
        if opt_f64_bits(self.brake_ax) != opt_f64_bits(other.brake_ax) {
            diffs.push("brake_ax");
        }
        if opt_f64_bits(self.ttc) != opt_f64_bits(other.ttc) {
            diffs.push("ttc");
        }
        if self.sun_elevation.to_bits() != other.sun_elevation.to_bits() {
            diffs.push("sun_elevation");
        }
        if self.fog_density.to_bits() != other.fog_density.to_bits() {
            diffs.push("fog_density");
        }
        if self.surface_look != other.surface_look {
            diffs.push("surface_look");
        }
        if self.actor_skin != other.actor_skin {
            diffs.push("actor_skin");
        }
        diffs
    }
}

/// Moving or static road actor pose in a planned frame.
#[derive(Debug, Clone, PartialEq)]
pub struct ActorPose {
    pub actor_id: String,
    pub kind: String,
    pub x_m: f64,
    pub y_m: f64,
    pub vx_mps: f64,
    pub vy_mps: f64,
    pub radius_m: f64,
}

/// Exact `f64` kinematic & label record for frame `k` of a planned clip (`UWM-12` §1).
#[derive(Debug, Clone, PartialEq)]
pub struct PlannedFrameLabel {
    pub frame_index: usize,
    pub t_s: f64,
    pub timestamp_ms: u64,
    pub arc_length_m: f64,
    pub x_m: f64,
    pub y_m: f64,
    pub yaw_rad: f64,
    pub speed_mps: f64,
    pub yaw_rate_rad_s: f64,
    pub curvature_inv_m: f64,
    pub ax_mps2: f64,
    pub ay_mps2: f64,
    pub ttc_s: Option<f64>,
    pub actors: Vec<ActorPose>,
}

/// Planned clip specification with closed-form trajectory labels and frozen factors.
#[derive(Debug, Clone, PartialEq)]
pub struct PlannedClip {
    pub clip_id: String,
    pub family: String,
    pub turn_radius_m: Option<f64>,
    pub stop_distance_m: Option<f64>,
    pub stop_time_s: Option<f64>,
    pub factors: SceneFactors,
    pub frames: Vec<PlannedFrameLabel>,
}

/// Logged infeasible parameter combination omitted from the plan (`|a_y| > 0.9 * g`).
#[derive(Debug, Clone, PartialEq)]
pub struct InfeasibleCombination {
    pub family: String,
    pub speed_mps: f64,
    pub steer_deg: f64,
    pub lateral_accel_mps2: f64,
    pub limit_mps2: f64,
    pub reason: String,
}

/// Counterfactual pair category (`UWM-12` §2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairKind {
    Physics,
    Nuisance,
}

impl PairKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Physics => "physics",
            Self::Nuisance => "nuisance",
        }
    }
}

/// Counterfactual minimal pair `(base, variant)` differing in exactly one frozen field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MinimalPair {
    pub pair_id: String,
    pub kind: PairKind,
    pub base_clip_id: String,
    pub variant_clip_id: String,
    pub changed_field: String,
}

/// Complete deterministic render-set plan (`wm.render-set --mode plan`).
#[derive(Debug, Clone, PartialEq)]
pub struct RenderSetPlan {
    pub schema: String,
    pub seed: u64,
    pub camera: RenderCameraConfig,
    pub clips: Vec<PlannedClip>,
    pub infeasible: Vec<InfeasibleCombination>,
    pub pairs: Vec<MinimalPair>,
    pub total_frames: usize,
    pub plan_json: String,
    pub plan_digest_hex: String,
}

/// Header of a `frob.wm.rawframe/1` raw RGBA8 frame file (`UWM-12` §3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawFrameHeader {
    pub width: u32,
    pub height: u32,
    pub frame_index: usize,
    pub route: String,
    pub backend: String,
}

/// Decoded raw RGBA8 frame read with bounded zero-decoder framing (`frob.wm.rawframe/1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawFrame {
    pub header: RawFrameHeader,
    pub rgba8: Vec<u8>,
}

/// Optional exact-`f64` degradation chain parameters (`degrade.toml`, `UWM-12` §5).
#[derive(Debug, Clone, PartialEq)]
pub struct DegradeConfig {
    /// Number of sub-frame captures averaged per output frame (`1` = no motion blur).
    pub subframes: usize,
    /// Brown-Conrady quadratic radial distortion coefficient `k_1` (`0.0` = off).
    pub k1: f64,
    /// Brown-Conrady quartic radial distortion coefficient `k_2` (`0.0` = off).
    pub k2: f64,
    /// Poisson shot-noise standard deviation scale (`0.0` = off).
    pub noise_shot_std: f64,
    /// Gaussian read-noise standard deviation in `[0, 255]` units (`0.0` = off).
    pub noise_read_std: f64,
}

impl DegradeConfig {
    /// Identity degradation config (every step off; exact byte identity).
    #[must_use]
    pub const fn identity() -> Self {
        Self {
            subframes: 1,
            k1: 0.0,
            k2: 0.0,
            noise_shot_std: 0.0,
            noise_read_std: 0.0,
        }
    }

    /// Validate parameters including Brown-Conrady monotonicity over `[0, r_max]`.
    pub fn validate(&self, r_max: f64) -> Result<(), WorldModelError> {
        if self.subframes == 0 {
            return Err(invalid_arg("degrade.subframes", "subframes must be >= 1"));
        }
        if !self.noise_shot_std.is_finite() || self.noise_shot_std < 0.0 {
            return Err(invalid_arg(
                "degrade.noise_shot_std",
                "noise_shot_std must be finite and >= 0",
            ));
        }
        if !self.noise_read_std.is_finite() || self.noise_read_std < 0.0 {
            return Err(invalid_arg(
                "degrade.noise_read_std",
                "noise_read_std must be finite and >= 0",
            ));
        }
        validate_brown_conrady_monotone(self.k1, self.k2, r_max)
    }
}

/// Measured reproducibility record carried on an imported render set (`UWM-12` §7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReproducibilityRecord {
    pub bytes_reproducible_same_host: bool,
    pub bytes_reproducible_cross_platform: Option<bool>,
    pub pose_identity_bytes: bool,
    pub browser: String,
    pub platform: String,
    pub route: String,
    pub f3d_revision: String,
}

/// Captured frames for one clip submitted to [`import_renderset`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedClipInput {
    pub clip_id: String,
    /// One list of `S` rawframe sub-frames per output frame `k`.
    pub frame_subframes: Vec<Vec<RawFrame>>,
    /// Frame timestamps in milliseconds (`len == frame_subframes.len()`).
    pub timestamps_ms: Vec<u64>,
}

/// Full input request for [`import_renderset`].
#[derive(Debug, Clone, PartialEq)]
pub struct RenderSetImportRequest {
    pub plan: RenderSetPlan,
    pub clips: Vec<ImportedClipInput>,
    pub identity: RendererIdentity,
    pub assets: Vec<RenderAssetLicence>,
    pub degrade: DegradeConfig,
    pub seed: u64,
    pub pair_base_digests: Option<(String, String)>,
    pub reproducibility: ReproducibilityRecord,
}

/// Output produced by [`import_renderset`] and written to disk under `out_dir`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedRenderSet {
    pub receipt: RenderSetCheckReceipt,
    pub scope: DatasetScope,
    pub mark: WmMark,
    pub reproducibility: ReproducibilityRecord,
    pub clip_npy_paths: BTreeMap<String, PathBuf>,
    pub manifest_json: String,
}

// ---------------------------------------------------------------------------
// Exact f64 closed-form kinematic helpers (UWM-12 §1, KA-266)
// ---------------------------------------------------------------------------

/// Compute exact arc length `s_k = (v * k) / f` in one fixed `f64` operation order (`UWM-12` §1/§7).
///
/// Because IEEE-754 multiplication by `2` changes only the exponent with zero mantissa rounding,
/// `exact_arc_length(2.0 * v, k, fps_num, fps_den) == exact_arc_length(v, 2 * k, fps_num, fps_den)`
/// bit-for-bit across all normal `f64` speeds.
#[must_use]
pub fn exact_arc_length(speed_mps: f64, frame_index: usize, fps_num: u32, fps_den: u32) -> f64 {
    let f = f64::from(fps_num) / f64::from(fps_den);
    (speed_mps * (frame_index as f64)) / f
}

/// Exact `KA-266` Ackermann turning radius `R = L / tan(delta)` (signed with `steer_deg`).
pub fn turn_radius_ka266(wheelbase_m: f64, steer_deg: f64) -> Result<f64, WorldModelError> {
    if !wheelbase_m.is_finite() || wheelbase_m <= 0.0 {
        return Err(invalid_arg(
            "wheelbase_m",
            "wheelbase_m must be finite and > 0",
        ));
    }
    if !steer_deg.is_finite() || steer_deg == 0.0 || steer_deg.abs() >= 89.0 {
        return Err(invalid_arg(
            "steer_deg",
            "steer_deg must be finite, non-zero, and |deg| < 89",
        ));
    }
    let tan_d = steer_deg.to_radians().tan();
    if !tan_d.is_finite() || tan_d == 0.0 {
        return Err(invalid_arg("steer_deg", "tan(steer_deg) is degenerate"));
    }
    let radius = wheelbase_m / tan_d;
    if !radius.is_finite() {
        return Err(invalid_arg("steer_deg", "turn radius overflowed f64"));
    }
    Ok(radius)
}

/// Exact closed-form braking stop `(stop_distance_m, stop_time_s)` from `v0 > 0` at `ax < 0`.
pub fn brake_stop_closed_form(v0_mps: f64, ax_mps2: f64) -> Result<(f64, f64), WorldModelError> {
    if !v0_mps.is_finite() || v0_mps <= 0.0 {
        return Err(invalid_arg("v0_mps", "v0_mps must be finite and > 0"));
    }
    if !ax_mps2.is_finite() || ax_mps2 >= 0.0 {
        return Err(invalid_arg("ax_mps2", "ax_mps2 must be finite and < 0"));
    }
    let decel = -ax_mps2;
    let stop_time_s = v0_mps / decel;
    let stop_distance_m = (v0_mps * v0_mps) / (2.0 * decel);
    if !stop_time_s.is_finite() || !stop_distance_m.is_finite() {
        return Err(invalid_arg(
            "brake_stop",
            "braking stop distance or time overflowed f64",
        ));
    }
    Ok((stop_distance_m, stop_time_s))
}

/// Exact constant-velocity TTC for collinear (`actor_cross_speed_mps == 0`) or perpendicular
/// crossing actors (`UWM-12` §1).
///
/// - Collinear (`u == 0`): actor stands at `x0 > 0` inside the corridor (`|y0| <= w + r_a`),
///   so `TTC = x0 / v`.
/// - Perpendicular (`u > 0`): actor enters the swept corridor at `t_enter = (|y0| - w - r_a) / u`;
///   when matched to ego arrival `x0 / v`, both equal TTC.
pub fn hazard_ttc_closed_form(
    ego_speed_mps: f64,
    x0_m: f64,
    y0_m: f64,
    actor_cross_speed_mps: f64,
    corridor_half_width_m: f64,
    actor_radius_m: f64,
) -> Result<f64, WorldModelError> {
    if !ego_speed_mps.is_finite() || ego_speed_mps <= 0.0 {
        return Err(invalid_arg(
            "ego_speed_mps",
            "ego_speed_mps must be finite and > 0",
        ));
    }
    if !x0_m.is_finite() || x0_m < 0.0 {
        return Err(invalid_arg("x0_m", "x0_m must be finite and >= 0"));
    }
    if !y0_m.is_finite()
        || !actor_cross_speed_mps.is_finite()
        || actor_cross_speed_mps < 0.0
        || !corridor_half_width_m.is_finite()
        || corridor_half_width_m <= 0.0
        || !actor_radius_m.is_finite()
        || actor_radius_m < 0.0
    {
        return Err(invalid_arg(
            "hazard_geometry",
            "hazard geometry parameters must be finite and non-negative",
        ));
    }
    let ego_arrival = x0_m / ego_speed_mps;
    if !ego_arrival.is_finite() {
        return Err(invalid_arg(
            "ego_speed_mps",
            "hazard ego arrival time overflowed f64",
        ));
    }
    if actor_cross_speed_mps == 0.0 {
        if y0_m.abs() > corridor_half_width_m + actor_radius_m {
            return Err(invalid_arg(
                "y0_m",
                "stationary actor lies outside the swept corridor",
            ));
        }
        return Ok(ego_arrival);
    }
    let clear_lat = (y0_m.abs() - corridor_half_width_m - actor_radius_m).max(0.0);
    let actor_enter = clear_lat / actor_cross_speed_mps;
    if !actor_enter.is_finite() {
        return Err(invalid_arg(
            "actor_cross_speed_mps",
            "hazard actor corridor entry time overflowed f64",
        ));
    }
    Ok(ego_arrival.max(actor_enter))
}

/// Construct a [`PlannedClip`] from a dynamic `sim.run` ego transcript (`ZOO-ackermann` M3
/// switch-over, `UWM-12` §9).
pub fn dynamic_ego_labels_from_transcript(
    clip_id: &str,
    waypoints: &[TrajectoryPoint],
    wheelbase_m: f64,
) -> Result<PlannedClip, WorldModelError> {
    if clip_id.trim().is_empty() {
        return Err(invalid_arg("clip_id", "clip_id must be non-empty"));
    }
    if waypoints.len() < 2 {
        return Err(invalid_arg(
            "waypoints",
            "dynamic ego transcript requires at least 2 waypoints",
        ));
    }
    if !wheelbase_m.is_finite() || wheelbase_m <= 0.0 {
        return Err(invalid_arg(
            "wheelbase_m",
            "wheelbase_m must be finite and > 0",
        ));
    }
    for (idx, pt) in waypoints.iter().enumerate() {
        if !(pt.x_m.is_finite() && pt.y_m.is_finite() && pt.t_s.is_finite()) {
            return Err(invalid_arg(
                "waypoints",
                &format!("non-finite waypoint at index {idx}"),
            ));
        }
        if idx > 0 && pt.t_s <= waypoints[idx - 1].t_s {
            return Err(invalid_arg(
                "waypoints",
                &format!("transcript timestamps must be strictly increasing at index {idx}"),
            ));
        }
    }

    let n = waypoints.len();
    let mut speeds = Vec::with_capacity(n);
    let mut yaws = Vec::with_capacity(n);
    let mut arc_s = Vec::with_capacity(n);
    let mut running_s = 0.0_f64;
    for i in 0..n {
        if i > 0 {
            let dx = waypoints[i].x_m - waypoints[i - 1].x_m;
            let dy = waypoints[i].y_m - waypoints[i - 1].y_m;
            let step = dx.hypot(dy);
            running_s += step;
            if !dx.is_finite() || !dy.is_finite() || !step.is_finite() || !running_s.is_finite() {
                return Err(invalid_arg(
                    "waypoints",
                    &format!("arc length overflowed f64 at index {i}"),
                ));
            }
        }
        arc_s.push(running_s);
        let (a, b) = if i + 1 < n {
            (waypoints[i], waypoints[i + 1])
        } else {
            (waypoints[i - 1], waypoints[i])
        };
        let dt = b.t_s - a.t_s;
        let dx = b.x_m - a.x_m;
        let dy = b.y_m - a.y_m;
        let speed = dx.hypot(dy) / dt;
        let yaw = dy.atan2(dx);
        if !dt.is_finite() || dt <= 0.0 || !speed.is_finite() || !yaw.is_finite() {
            return Err(invalid_arg(
                "waypoints",
                &format!("transcript kinematics overflowed f64 at index {i}"),
            ));
        }
        speeds.push(speed);
        yaws.push(yaw);
    }

    let mut frames = Vec::with_capacity(n);
    let t0 = waypoints[0].t_s;
    let mut prev_ts_ms: Option<u64> = None;
    for i in 0..n {
        let pt2 = |p: TrajectoryPoint| [p.x_m, p.y_m];
        let kappa = if i > 0 && i + 1 < n {
            menger_curvature(
                pt2(waypoints[i - 1]),
                pt2(waypoints[i]),
                pt2(waypoints[i + 1]),
            )
        } else if n >= 3 {
            if i == 0 {
                menger_curvature(pt2(waypoints[0]), pt2(waypoints[1]), pt2(waypoints[2]))
            } else {
                menger_curvature(
                    pt2(waypoints[n - 3]),
                    pt2(waypoints[n - 2]),
                    pt2(waypoints[n - 1]),
                )
            }
        } else {
            0.0
        };
        let ax = if i + 1 < n {
            (speeds[i + 1] - speeds[i]) / (waypoints[i + 1].t_s - waypoints[i].t_s)
        } else {
            (speeds[n - 1] - speeds[n - 2]) / (waypoints[n - 1].t_s - waypoints[n - 2].t_s)
        };
        let v = speeds[i];
        let ay = v * v * kappa;
        let yaw_rate = v * kappa;
        let rel_t = (waypoints[i].t_s - t0).max(0.0);
        if !(kappa.is_finite()
            && ax.is_finite()
            && ay.is_finite()
            && yaw_rate.is_finite()
            && rel_t.is_finite())
        {
            return Err(invalid_arg(
                "waypoints",
                &format!("derived dynamic label overflowed f64 at index {i}"),
            ));
        }
        let ts_ms_f64 = (rel_t * 1000.0).round_ties_even();
        if !ts_ms_f64.is_finite() || !(0.0..=9_007_199_254_740_991.0).contains(&ts_ms_f64) {
            return Err(invalid_arg(
                "waypoints",
                &format!("timestamp_ms out of exact integer range at index {i}"),
            ));
        }
        let ts_ms = ts_ms_f64 as u64;
        if let Some(prev) = prev_ts_ms
            && ts_ms <= prev
        {
            return Err(invalid_arg(
                "waypoints",
                &format!(
                    "transcript timestamps must be separated by at least 1 ms at index {i} (ts={ts_ms} <= prev={prev})"
                ),
            ));
        }
        prev_ts_ms = Some(ts_ms);
        frames.push(PlannedFrameLabel {
            frame_index: i,
            t_s: rel_t,
            timestamp_ms: ts_ms,
            arc_length_m: arc_s[i],
            x_m: waypoints[i].x_m,
            y_m: waypoints[i].y_m,
            yaw_rad: yaws[i],
            speed_mps: v,
            yaw_rate_rad_s: yaw_rate,
            curvature_inv_m: kappa,
            ax_mps2: ax,
            ay_mps2: ay,
            ttc_s: None,
            actors: Vec::new(),
        });
    }

    Ok(PlannedClip {
        clip_id: clip_id.to_owned(),
        family: "dynamic_ego".to_owned(),
        turn_radius_m: None,
        stop_distance_m: None,
        stop_time_s: None,
        factors: SceneFactors::default(),
        frames,
    })
}

// ---------------------------------------------------------------------------
// Deterministic Render-Set Planner (UWM-12 §1-§2)
// ---------------------------------------------------------------------------

/// Deterministically plan all five families, feasibility exclusions, and single-factor
/// minimal pairs (`UWM-12` §1-§2).
pub fn plan_renderset(
    families: &RenderFamiliesConfig,
    camera: &RenderCameraConfig,
    seed: u64,
) -> Result<RenderSetPlan, WorldModelError> {
    camera.validate()?;
    families.validate()?;

    let f_hz = f64::from(camera.fps_num) / f64::from(camera.fps_den);
    let n_frames = families.frames_per_clip;
    let lat_limit = MAX_LATERAL_G_FRACTION * STANDARD_GRAVITY_MPS2;
    let corridor_w = camera.corridor_half_width_m();

    let mut clips: Vec<PlannedClip> = Vec::new();
    let mut infeasible: Vec<InfeasibleCombination> = Vec::new();
    let mut pairs: Vec<MinimalPair> = Vec::new();

    // 1. cruise
    let mut first_cruise: Option<(String, f64)> = None;
    for (i, &v) in families.cruise_speeds_mps.iter().enumerate() {
        let clip_id = format!("cruise_{i:03}");
        if first_cruise.is_none() {
            first_cruise = Some((clip_id.clone(), v));
        }
        clips.push(build_cruise_clip(
            &clip_id,
            "cruise",
            v,
            n_frames,
            camera.fps_num,
            camera.fps_den,
            SceneFactors::default(),
        )?);
    }

    // 2. turn (KA-266 R = L / tan(delta); filter |a_y| > 0.9 * g)
    for (vi, &v) in families.turn_speeds_mps.iter().enumerate() {
        for (di, &delta_deg) in families.turn_steer_deg.iter().enumerate() {
            let r_signed = turn_radius_ka266(camera.wheelbase_m, delta_deg)?;
            let kappa = 1.0 / r_signed;
            let a_y = v * v * kappa;
            if !kappa.is_finite() || !a_y.is_finite() {
                return Err(invalid_arg(
                    "turn",
                    "turn curvature or lateral acceleration overflowed f64",
                ));
            }
            if a_y.abs() > lat_limit {
                infeasible.push(InfeasibleCombination {
                    family: "turn".to_owned(),
                    speed_mps: v,
                    steer_deg: delta_deg,
                    lateral_accel_mps2: a_y,
                    limit_mps2: lat_limit,
                    reason: format!(
                        "|a_y|={:.6} m/s^2 exceeds 0.9*g={:.6} m/s^2",
                        a_y.abs(),
                        lat_limit
                    ),
                });
                continue;
            }
            let clip_id = format!("turn_{vi:02}_{di:02}");
            let mut frames = Vec::with_capacity(n_frames);
            for k in 0..n_frames {
                let t_s = (k as f64) / f_hz;
                let s_k = exact_arc_length(v, k, camera.fps_num, camera.fps_den);
                let psi = s_k / r_signed;
                let x_m = r_signed * psi.sin();
                let y_m = r_signed * (1.0 - psi.cos());
                let yaw_rate = v / r_signed;
                if !(t_s.is_finite()
                    && s_k.is_finite()
                    && psi.is_finite()
                    && x_m.is_finite()
                    && y_m.is_finite()
                    && yaw_rate.is_finite())
                {
                    return Err(invalid_arg(
                        "turn",
                        &format!("turn frame {k} kinematics overflowed f64"),
                    ));
                }
                frames.push(PlannedFrameLabel {
                    frame_index: k,
                    t_s,
                    timestamp_ms: frame_timestamp_ms(k, camera.fps_num, camera.fps_den),
                    arc_length_m: s_k,
                    x_m,
                    y_m,
                    yaw_rad: psi,
                    speed_mps: v,
                    yaw_rate_rad_s: yaw_rate,
                    curvature_inv_m: kappa,
                    ax_mps2: 0.0,
                    ay_mps2: a_y,
                    ttc_s: None,
                    actors: Vec::new(),
                });
            }
            clips.push(PlannedClip {
                clip_id,
                family: "turn".to_owned(),
                turn_radius_m: Some(r_signed),
                stop_distance_m: None,
                stop_time_s: None,
                factors: SceneFactors::default(),
                frames,
            });
        }
    }

    // 3. brake (clamped at stop)
    let mut first_brake: Option<(String, f64, f64)> = None;
    for (vi, &v0) in families.brake_v0_mps.iter().enumerate() {
        for (ai, &ax) in families.brake_ax_mps2.iter().enumerate() {
            let clip_id = format!("brake_{vi:02}_{ai:02}");
            if first_brake.is_none() {
                first_brake = Some((clip_id.clone(), v0, ax));
            }
            clips.push(build_brake_clip(
                &clip_id,
                v0,
                ax,
                n_frames,
                camera.fps_num,
                camera.fps_den,
                SceneFactors {
                    brake_ax: Some(ax),
                    ..SceneFactors::default()
                },
            )?);
        }
    }

    // 4. hazard (collinear & perpendicular crossing actors with exact TTC)
    let mut first_hazard: Option<(String, f64, f64, f64)> = None;
    let actor_speeds = if families.hazard_actor_speeds_mps.is_empty() {
        vec![0.0]
    } else {
        families.hazard_actor_speeds_mps.clone()
    };
    for (vi, &v) in families.hazard_speeds_mps.iter().enumerate() {
        for (ti, &ttc) in families.hazard_ttcs_s.iter().enumerate() {
            for (ui, &u_actor) in actor_speeds.iter().enumerate() {
                let clip_id = format!("hazard_{vi:02}_{ti:02}_{ui:02}");
                if first_hazard.is_none() {
                    first_hazard = Some((clip_id.clone(), v, ttc, u_actor));
                }
                clips.push(build_hazard_clip(
                    &clip_id,
                    v,
                    ttc,
                    u_actor,
                    corridor_w,
                    families.hazard_actor_radius_m,
                    n_frames,
                    camera.fps_num,
                    camera.fps_den,
                    SceneFactors {
                        ttc: Some(ttc),
                        ..SceneFactors::default()
                    },
                )?);
            }
        }
    }

    // 5. static (no actor, no time input; used by stride/pose identity checks)
    for (i, &v) in families.static_speeds_mps.iter().enumerate() {
        let clip_id = format!("static_{i:03}");
        clips.push(build_cruise_clip(
            &clip_id,
            "static",
            v,
            n_frames,
            camera.fps_num,
            camera.fps_den,
            SceneFactors::default(),
        )?);
    }

    // 6. Minimal pairs (physics + nuisance; every pair differs in EXACTLY ONE frozen field).
    if let Some((base_id, base_v)) = first_cruise.clone() {
        let variant_id = format!("{base_id}__phys_speed_scale");
        let new_scale = 1.5;
        let scaled_v = base_v * new_scale;
        if !scaled_v.is_finite() {
            return Err(invalid_arg(
                "cruise_speeds_mps",
                "minimal pair speed_scale overflowed f64",
            ));
        }
        let variant_factors = SceneFactors {
            speed_scale: new_scale,
            ..SceneFactors::default()
        };
        clips.push(build_cruise_clip(
            &variant_id,
            "cruise",
            scaled_v,
            n_frames,
            camera.fps_num,
            camera.fps_den,
            variant_factors,
        )?);
        pairs.push(MinimalPair {
            pair_id: "pair_phys_speed_scale".to_owned(),
            kind: PairKind::Physics,
            base_clip_id: base_id,
            variant_clip_id: variant_id,
            changed_field: "speed_scale".to_owned(),
        });
    }

    if let Some((base_id, base_v0, base_ax)) = first_brake {
        let variant_id = format!("{base_id}__phys_brake_ax");
        let new_ax = base_ax * 0.75;
        let variant_factors = SceneFactors {
            brake_ax: Some(new_ax),
            ..SceneFactors::default()
        };
        clips.push(build_brake_clip(
            &variant_id,
            base_v0,
            new_ax,
            n_frames,
            camera.fps_num,
            camera.fps_den,
            variant_factors,
        )?);
        pairs.push(MinimalPair {
            pair_id: "pair_phys_brake_ax".to_owned(),
            kind: PairKind::Physics,
            base_clip_id: base_id,
            variant_clip_id: variant_id,
            changed_field: "brake_ax".to_owned(),
        });
    }

    if let Some((base_id, base_v, base_ttc, base_u)) = first_hazard {
        let variant_id = format!("{base_id}__phys_ttc");
        let new_ttc = base_ttc + 1.0;
        if !new_ttc.is_finite() {
            return Err(invalid_arg(
                "hazard_ttcs_s",
                "minimal pair ttc overflowed f64",
            ));
        }
        let variant_factors = SceneFactors {
            ttc: Some(new_ttc),
            ..SceneFactors::default()
        };
        clips.push(build_hazard_clip(
            &variant_id,
            base_v,
            new_ttc,
            base_u,
            corridor_w,
            families.hazard_actor_radius_m,
            n_frames,
            camera.fps_num,
            camera.fps_den,
            variant_factors,
        )?);
        pairs.push(MinimalPair {
            pair_id: "pair_phys_ttc".to_owned(),
            kind: PairKind::Physics,
            base_clip_id: base_id,
            variant_clip_id: variant_id,
            changed_field: "ttc".to_owned(),
        });
    }

    // Nuisance pairs (sun_elevation, fog_density, surface_look, actor_skin) — kinematics identical!
    if let Some(base_clip) = clips.first().cloned() {
        type NuisanceMutator = fn(&mut SceneFactors);
        let nuisance_specs: [(&str, NuisanceMutator); 4] = [
            ("sun_elevation", |f| f.sun_elevation = 10.0),
            ("fog_density", |f| f.fog_density = 0.04),
            ("surface_look", |f| f.surface_look = "wet".to_owned()),
            ("actor_skin", |f| f.actor_skin = "sedan_red".to_owned()),
        ];
        for (field, mutate) in nuisance_specs {
            let mut variant = base_clip.clone();
            variant.clip_id = format!("{}__nuis_{field}", base_clip.clip_id);
            mutate(&mut variant.factors);
            pairs.push(MinimalPair {
                pair_id: format!("pair_nuis_{field}"),
                kind: PairKind::Nuisance,
                base_clip_id: base_clip.clip_id.clone(),
                variant_clip_id: variant.clip_id.clone(),
                changed_field: field.to_owned(),
            });
            clips.push(variant);
        }
    }

    let total_frames: usize = clips
        .iter()
        .try_fold(0usize, |acc, c| acc.checked_add(c.frames.len()))
        .ok_or_else(|| invalid_arg("plan", "total planned frame count overflowed"))?;
    if total_frames == 0 {
        return Err(invalid_arg(
            "families",
            "plan produced zero feasible clips/frames",
        ));
    }
    if total_frames > MAX_PLAN_FRAMES {
        return Err(invalid_arg(
            "families",
            &format!("plan total_frames {total_frames} exceeds cap {MAX_PLAN_FRAMES}"),
        ));
    }

    let plan_json = encode_plan_json(seed, camera, &clips, &infeasible, &pairs, total_frames);
    let plan_digest_hex = domain_hash_hex("frob.wm.renderset.plan/1", plan_json.as_bytes());

    Ok(RenderSetPlan {
        schema: "frob.wm.renderset.plan/1".to_owned(),
        seed,
        camera: camera.clone(),
        clips,
        infeasible,
        pairs,
        total_frames,
        plan_json,
        plan_digest_hex,
    })
}

/// Write `plan.json` and `plan.b3` to `out_dir`, refusing symlinks on directory or files.
pub fn write_plan_to_dir(
    plan: &RenderSetPlan,
    out_dir: impl AsRef<Path>,
) -> Result<(), WorldModelError> {
    let dir = out_dir.as_ref();
    ensure_dir_no_symlink(dir, "create renderset plan dir")?;
    write_regular_no_symlink(
        &dir.join("plan.json"),
        plan.plan_json.as_bytes(),
        "write plan.json",
    )?;
    write_regular_no_symlink(
        &dir.join("plan.b3"),
        format!("b3:{}  plan.json\n", plan.plan_digest_hex).as_bytes(),
        "write plan.b3",
    )?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Bounded Rawframe Wire Codec (`frob.wm.rawframe/1`, zero image-decoder crate)
// ---------------------------------------------------------------------------

/// Encode a [`RawFrame`] into `frob.wm.rawframe/1` wire bytes (JSON header + `\n` + RGBA8 payload).
pub fn encode_rawframe(frame: &RawFrame) -> Result<Vec<u8>, WorldModelError> {
    if frame.header.width == 0 || frame.header.height == 0 {
        return Err(invalid_arg(
            "rawframe.dimensions",
            "width and height must be > 0",
        ));
    }
    let expected = (frame.header.width as usize)
        .checked_mul(frame.header.height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| invalid_arg("rawframe.dimensions", "RGBA8 byte size overflow"))?;
    if frame.rgba8.len() != expected {
        return Err(WorldModelError::RenderSetInvalid {
            reason: "frame-count",
            pointer: "/rawframe/payload_bytes".to_owned(),
            observed: format!("bytes={}", frame.rgba8.len()),
            required: format!("bytes={expected}"),
        });
    }
    let hdr = format!(
        "{{\"schema\":\"frob.wm.rawframe/1\",\"width\":{},\"height\":{},\"frame_index\":{},\"route\":{},\"backend\":{}}}\n",
        frame.header.width,
        frame.header.height,
        frame.header.frame_index,
        json_escape(&frame.header.route),
        json_escape(&frame.header.backend),
    );
    if hdr.len() > MAX_RAWFRAME_HEADER_BYTES {
        return Err(WorldModelError::ManifestCorrupt {
            detail: format!(
                "rawframe header length {} exceeds {} byte cap",
                hdr.len(),
                MAX_RAWFRAME_HEADER_BYTES
            ),
        });
    }
    let mut out = Vec::with_capacity(hdr.len() + frame.rgba8.len());
    out.extend_from_slice(hdr.as_bytes());
    out.extend_from_slice(&frame.rgba8);
    Ok(out)
}

/// Decode a single `frob.wm.rawframe/1` buffer with strict header (`<= 4 KiB`) and exact
/// `width * height * 4` byte-count enforcement (`UWM-12` §3).
pub fn decode_rawframe_bounded(bytes: &[u8]) -> Result<RawFrame, WorldModelError> {
    let search_cap = bytes.len().min(MAX_RAWFRAME_HEADER_BYTES);
    let nl_pos = bytes[..search_cap]
        .iter()
        .position(|&b| b == b'\n')
        .ok_or_else(|| WorldModelError::ManifestCorrupt {
            detail: format!(
                "rawframe header missing newline delimiter within {MAX_RAWFRAME_HEADER_BYTES} byte cap"
            ),
        })?;
    let hdr_bytes = &bytes[..nl_pos];
    if hdr_bytes.is_empty() || hdr_bytes.len() > MAX_RAWFRAME_HEADER_BYTES {
        return Err(WorldModelError::ManifestCorrupt {
            detail: format!(
                "rawframe header length {} outside 1..={MAX_RAWFRAME_HEADER_BYTES}",
                hdr_bytes.len()
            ),
        });
    }
    let admitted =
        admit(hdr_bytes, &Limits::default()).map_err(|e| WorldModelError::ManifestCorrupt {
            detail: format!("malformed frob.wm.rawframe/1 header JSON: {e}"),
        })?;
    let root = admitted.value();
    let schema = root.get("schema").and_then(|v| v.as_str()).ok_or_else(|| {
        WorldModelError::ManifestCorrupt {
            detail: "rawframe header missing `schema`".to_owned(),
        }
    })?;
    if schema != "frob.wm.rawframe/1" {
        return Err(WorldModelError::ManifestCorrupt {
            detail: format!("expected rawframe schema `frob.wm.rawframe/1`, got `{schema}`"),
        });
    }
    let width = json_req_u32(root, "width")?;
    let height = json_req_u32(root, "height")?;
    if width == 0 || height == 0 {
        return Err(WorldModelError::ManifestCorrupt {
            detail: "rawframe width and height must be > 0".to_owned(),
        });
    }
    let frame_index = json_req_usize(root, "frame_index")?;
    let route = root
        .get("route")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| WorldModelError::ManifestCorrupt {
            detail: "rawframe header missing non-empty `route`".to_owned(),
        })?
        .to_owned();
    let backend = root
        .get("backend")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| WorldModelError::ManifestCorrupt {
            detail: "rawframe header missing non-empty `backend`".to_owned(),
        })?
        .to_owned();

    // UWM-12 §3: an `f3d` set must NEVER hold a frame drawn by `source-fallback`.
    if route == "f3d" && backend == "source-fallback" {
        return Err(WorldModelError::RenderSetInvalid {
            reason: "missing-identity",
            pointer: "/rawframe/backend".to_owned(),
            observed: "route=f3d,backend=source-fallback".to_owned(),
            required: "f3d-webgpu backend (never silent source-fallback)".to_owned(),
        });
    }

    let expected_payload = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| WorldModelError::ManifestCorrupt {
            detail: "rawframe width * height * 4 overflow".to_owned(),
        })?;
    if expected_payload > MAX_ARRAY_BYTES {
        return Err(WorldModelError::ManifestCorrupt {
            detail: format!("rawframe payload {expected_payload} exceeds cap {MAX_ARRAY_BYTES}"),
        });
    }
    let payload = &bytes[nl_pos + 1..];
    if payload.len() != expected_payload {
        return Err(WorldModelError::ManifestCorrupt {
            detail: format!(
                "rawframe payload byte count {} != expected width*height*4 ({expected_payload})",
                payload.len()
            ),
        });
    }

    Ok(RawFrame {
        header: RawFrameHeader {
            width,
            height,
            frame_index,
            route,
            backend,
        },
        rgba8: payload.to_vec(),
    })
}

/// Decode a sequence of `frob.wm.rawframe/1` frames, verifying uniform `(width, height)` and
/// strictly contiguous `frame_index == 0, 1, ..., n-1`.
pub fn decode_rawframe_sequence(raw_frames: &[&[u8]]) -> Result<Vec<RawFrame>, WorldModelError> {
    if raw_frames.is_empty() {
        return Err(WorldModelError::RenderSetInvalid {
            reason: "frame-count",
            pointer: "/rawframes".to_owned(),
            observed: "frames=0".to_owned(),
            required: "frames>=1".to_owned(),
        });
    }
    let mut out = Vec::with_capacity(raw_frames.len());
    let mut dims: Option<(u32, u32)> = None;
    for (idx, bytes) in raw_frames.iter().enumerate() {
        let frame = decode_rawframe_bounded(bytes)?;
        if frame.header.frame_index != idx {
            return Err(WorldModelError::RenderSetInvalid {
                reason: "label-misaligned",
                pointer: format!("/rawframes/{idx}/frame_index"),
                observed: format!("index={}", frame.header.frame_index),
                required: format!("index={idx}"),
            });
        }
        if let Some((w, h)) = dims {
            if frame.header.width != w || frame.header.height != h {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: format!(
                        "rawframe[{idx}] dimensions {}x{} differ from sequence {}x{}",
                        frame.header.width, frame.header.height, w, h
                    ),
                });
            }
        } else {
            dims = Some((frame.header.width, frame.header.height));
        }
        out.push(frame);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Exact `f64` Degradation Chain (UWM-12 §5)
// ---------------------------------------------------------------------------

/// Brown-Conrady radial distortion forward polynomial `r_d = r * (1 + k1 * r^2 + k2 * r^4)`.
#[must_use]
pub fn brown_conrady_forward(r: f64, k1: f64, k2: f64) -> f64 {
    let r2 = r * r;
    r * (1.0 + k1 * r2 + k2 * r2 * r2)
}

/// Analytically verify that `d(r) = r * (1 + k1 * r^2 + k2 * r^4)` is strictly increasing on
/// `[0, r_max]`. Refuses non-monotone `(k1, k2)` with `FROB-REF-802` before any frame is read.
pub fn validate_brown_conrady_monotone(
    k1: f64,
    k2: f64,
    r_max: f64,
) -> Result<(), WorldModelError> {
    if !k1.is_finite() {
        return Err(invalid_arg("degrade.k1", "k1 must be finite"));
    }
    if !k2.is_finite() {
        return Err(invalid_arg("degrade.k2", "k2 must be finite"));
    }
    if !r_max.is_finite() || r_max <= 0.0 {
        return Err(invalid_arg("degrade.r_max", "r_max must be finite and > 0"));
    }
    // Derivative d'(r) = p(u) = 1 + 3*k1*u + 5*k2*u^2 for u = r^2 in [0, u_max].
    let u_max = r_max * r_max;
    if !u_max.is_finite() {
        return Err(invalid_arg("degrade.r_max", "r_max^2 overflowed f64"));
    }
    let p = |u: f64| 1.0 + 3.0 * (k1 * u) + 5.0 * ((k2 * u) * u);
    let mut min_deriv = p(u_max);
    if k2 > 0.0 {
        let u_star = -0.3 * (k1 / k2);
        if u_star.is_finite() && u_star > 0.0 && u_star < u_max {
            min_deriv = min_deriv.min(p(u_star));
        }
    }
    if !min_deriv.is_finite()
        || min_deriv <= 1e-9
        || !brown_conrady_forward(r_max, k1, k2).is_finite()
    {
        return Err(invalid_arg(
            "degrade.k1_k2",
            &format!(
                "Brown-Conrady polynomial is not strictly increasing on [0, {r_max:.6}] (k1={k1}, k2={k2}, min d'(r)={min_deriv:.6e})"
            ),
        ));
    }
    Ok(())
}

/// Invert `r_d = r * (1 + k1 * r^2 + k2 * r^4)` via safeguarded Newton-bisection (`|delta_r| <= 1e-12`).
pub fn brown_conrady_inverse(
    r_d: f64,
    k1: f64,
    k2: f64,
    r_max: f64,
) -> Result<f64, WorldModelError> {
    validate_brown_conrady_monotone(k1, k2, r_max)?;
    let d_max = brown_conrady_forward(r_max, k1, k2);
    brown_conrady_inverse_unchecked(r_d, k1, k2, r_max, d_max)
}

#[inline]
fn dd_two_sum(a: f64, b: f64) -> (f64, f64) {
    let s = a + b;
    let v = s - a;
    let e = (a - (s - v)) + (b - v);
    (s, e)
}

#[inline]
fn dd_two_prod(a: f64, b: f64) -> (f64, f64) {
    let p = a * b;
    let e = a.mul_add(b, -p);
    (p, e)
}

#[inline]
fn dd_add(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    let (s, e) = dd_two_sum(a.0, b.0);
    dd_two_sum(s, e + a.1 + b.1)
}

#[inline]
fn dd_mul(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    let (p, e) = dd_two_prod(a.0, b.0);
    dd_two_sum(p, e + a.0 * b.1 + a.1 * b.0)
}

/// Compensated double-double residual `r * (1 + k1 * r^2 + k2 * r^4) - r_d` eliminating
/// naive `f64` rounding plateaus when `d'(r)` is near-flat (`1e-9 .. 1e-4`).
#[inline]
fn brown_conrady_residual_dd(r: f64, k1: f64, k2: f64, r_d: f64) -> f64 {
    let r_dd = (r, 0.0);
    let r2 = dd_mul(r_dd, r_dd);
    let r4 = dd_mul(r2, r2);
    let t1 = dd_mul((k1, 0.0), r2);
    let t2 = dd_mul((k2, 0.0), r4);
    let poly = dd_add((1.0, 0.0), dd_add(t1, t2));
    let val = dd_mul(r_dd, poly);
    let res = dd_add(val, (-r_d, 0.0));
    let total = res.0 + res.1;
    if total.is_finite() {
        total
    } else {
        brown_conrady_forward(r, k1, k2) - r_d
    }
}

fn brown_conrady_inverse_unchecked(
    r_d: f64,
    k1: f64,
    k2: f64,
    r_max: f64,
    d_max: f64,
) -> Result<f64, WorldModelError> {
    if !r_d.is_finite() || r_d < 0.0 {
        return Err(invalid_arg(
            "r_d",
            "distorted radius r_d must be finite >= 0",
        ));
    }
    if r_d == 0.0 {
        return Ok(0.0);
    }
    if !d_max.is_finite() {
        return Err(invalid_arg(
            "degrade.k1_k2",
            "Brown-Conrady forward boundary overflowed f64",
        ));
    }
    if r_d >= d_max {
        if (r_d - d_max).abs() <= 1e-12 {
            return Ok(r_max);
        }
        return Err(invalid_arg(
            "r_d",
            &format!("distorted radius {r_d} exceeds monotone domain max {d_max}"),
        ));
    }

    let mut lo = 0.0_f64;
    let mut hi = r_max;
    let mut r = r_d.clamp(lo, hi);
    for iter in 0..128 {
        let fr = brown_conrady_residual_dd(r, k1, k2, r_d);
        if fr == 0.0 {
            return Ok(r);
        }
        if fr < 0.0 {
            lo = r;
        } else {
            hi = r;
        }
        if (hi - lo) <= DISTORTION_NEWTON_TOL {
            return Ok(0.5 * (lo + hi));
        }
        let r2 = r * r;
        let dfr = 1.0 + 3.0 * (k1 * r2) + 5.0 * ((k2 * r2) * r2);
        let newton = r - fr / dfr;
        let use_newton =
            (iter < 12 || iter % 2 == 0) && newton.is_finite() && newton > lo && newton < hi;
        let next = if use_newton { newton } else { 0.5 * (lo + hi) };
        let step = (next - r).abs();
        r = next;
        if use_newton && step <= DISTORTION_NEWTON_TOL {
            let fr_next = brown_conrady_residual_dd(r, k1, k2, r_d);
            if fr_next == 0.0 {
                return Ok(r);
            }
            if fr_next < 0.0 {
                lo = r;
                let probe = (r + DISTORTION_NEWTON_TOL).min(hi);
                if probe == hi || brown_conrady_residual_dd(probe, k1, k2, r_d) >= 0.0 {
                    return Ok(r);
                }
            } else {
                hi = r;
                let probe = (r - DISTORTION_NEWTON_TOL).max(lo);
                if probe == lo || brown_conrady_residual_dd(probe, k1, k2, r_d) <= 0.0 {
                    return Ok(r);
                }
            }
        }
    }
    Ok(0.5 * (lo + hi))
}

/// Average `S >= 1` RGBA8 sub-frames into RGB `f64` pixels of length `H * W * 3` (`UWM-12` §5).
pub fn average_subframes_rgb_f64(subframes: &[&RawFrame]) -> Result<Vec<f64>, WorldModelError> {
    if subframes.is_empty() {
        return Err(invalid_arg(
            "subframes",
            "at least one sub-frame is required",
        ));
    }
    let w = subframes[0].header.width as usize;
    let h = subframes[0].header.height as usize;
    if w == 0 || h == 0 {
        return Err(invalid_arg(
            "rawframe.dimensions",
            "width and height must be > 0",
        ));
    }
    let expected_rgba = w
        .checked_mul(h)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| invalid_arg("subframes", "frame dimensions overflow"))?;
    for (idx, sf) in subframes.iter().enumerate() {
        if sf.header.width as usize != w
            || sf.header.height as usize != h
            || sf.rgba8.len() != expected_rgba
        {
            return Err(invalid_arg(
                "subframes",
                &format!("sub-frame {idx} dimensions or byte length mismatch"),
            ));
        }
    }
    let pixels = w * h;
    let mut rgb = vec![0.0_f64; pixels * 3];
    if subframes.len() == 1 {
        let src = &subframes[0].rgba8;
        for p in 0..pixels {
            rgb[p * 3] = f64::from(src[p * 4]);
            rgb[p * 3 + 1] = f64::from(src[p * 4 + 1]);
            rgb[p * 3 + 2] = f64::from(src[p * 4 + 2]);
        }
        return Ok(rgb);
    }
    let inv_s = 1.0 / (subframes.len() as f64);
    for sf in subframes {
        let src = &sf.rgba8;
        for p in 0..pixels {
            rgb[p * 3] += f64::from(src[p * 4]);
            rgb[p * 3 + 1] += f64::from(src[p * 4 + 1]);
            rgb[p * 3 + 2] += f64::from(src[p * 4 + 2]);
        }
    }
    for v in &mut rgb {
        *v *= inv_s;
    }
    Ok(rgb)
}

/// Run the exact `f64` degradation chain (sub-frame average -> Brown-Conrady distortion ->
/// BLAKE3-keyed Poisson-Gaussian noise -> single round-half-even to `0..=255`) for one frame.
///
/// With every step off (`DegradeConfig::identity()`), this is the exact byte identity.
pub fn degrade_frame_f64(
    subframes: &[&RawFrame],
    cfg: &DegradeConfig,
    seed: u64,
    clip_id: &str,
    frame_index: usize,
) -> Result<Vec<f64>, WorldModelError> {
    if subframes.is_empty() {
        return Err(invalid_arg("subframes", "subframes must be non-empty"));
    }
    let w = subframes[0].header.width as usize;
    let h = subframes[0].header.height as usize;
    if w == 0 || h == 0 {
        return Err(invalid_arg(
            "rawframe.dimensions",
            "width and height must be > 0",
        ));
    }
    let r_corner = image_max_normalized_radius(w, h);
    // Validate monotonicity BEFORE touching pixel data (`UWM-12` §5).
    cfg.validate(r_corner)?;
    if subframes.len() != cfg.subframes {
        return Err(invalid_arg(
            "degrade.subframes",
            &format!(
                "observed {} sub-frames, degrade config requires {}",
                subframes.len(),
                cfg.subframes
            ),
        ));
    }

    // 1. Sub-frame motion-blur average in f64.
    let mut rgb = average_subframes_rgb_f64(subframes)?;

    // 2. Brown-Conrady radial distortion + bilinear sampling in f64.
    if cfg.k1 != 0.0 || cfg.k2 != 0.0 {
        rgb = apply_radial_distortion_bilinear(&rgb, w, h, cfg.k1, cfg.k2, r_corner)?;
    }

    // 3. Keyed Poisson-Gaussian sensor noise in f64, key = BLAKE3(seed || clip_id || k).
    if cfg.noise_shot_std > 0.0 || cfg.noise_read_std > 0.0 {
        let mut rng = KeyedGaussianRng::new(seed, clip_id, frame_index);
        let shot_var_scale = cfg.noise_shot_std * cfg.noise_shot_std;
        let read_var = cfg.noise_read_std * cfg.noise_read_std;
        for val in &mut rgb {
            let sigma = (shot_var_scale * val.max(0.0) + read_var).sqrt();
            *val += sigma * rng.next_standard_normal();
        }
    }

    // 4. Single final round-half-even to integers in 0..=255.
    for val in &mut rgb {
        *val = val.clamp(0.0, 255.0).round_ties_even();
    }
    Ok(rgb)
}

/// Degrade a full clip into an exact `<f4` `(T, H, W, 3)` [`NpyArray`] holding `0..=255` integers.
pub fn degrade_clip_to_npy(
    frame_subframes: &[Vec<&RawFrame>],
    cfg: &DegradeConfig,
    seed: u64,
    clip_id: &str,
) -> Result<NpyArray, WorldModelError> {
    if frame_subframes.is_empty() || frame_subframes[0].is_empty() {
        return Err(WorldModelError::RenderSetInvalid {
            reason: "frame-count",
            pointer: "/renderset/frame_count".to_owned(),
            observed: "frames=0".to_owned(),
            required: "frames>=1".to_owned(),
        });
    }
    let w = frame_subframes[0][0].header.width as usize;
    let h = frame_subframes[0][0].header.height as usize;
    if w == 0 || h == 0 {
        return Err(invalid_arg(
            "rawframe.dimensions",
            "width and height must be > 0",
        ));
    }
    cfg.validate(image_max_normalized_radius(w, h))?;

    let t = frame_subframes.len();
    let total_elems = t
        .checked_mul(h)
        .and_then(|n| n.checked_mul(w))
        .and_then(|n| n.checked_mul(3))
        .ok_or_else(|| invalid_arg("clip", "clip tensor element count overflow"))?;
    let total_bytes = total_elems
        .checked_mul(NpyDtype::F32.elem_bytes())
        .ok_or_else(|| invalid_arg("clip", "clip tensor byte size overflow"))?;
    if total_bytes > MAX_ARRAY_BYTES {
        return Err(invalid_arg(
            "clip",
            &format!("clip .npy payload {total_bytes} exceeds cap {MAX_ARRAY_BYTES}"),
        ));
    }

    let mut data = Vec::with_capacity(total_elems);
    for (k, subframes) in frame_subframes.iter().enumerate() {
        let degraded = degrade_frame_f64(subframes, cfg, seed, clip_id, k)?;
        data.extend_from_slice(&degraded);
    }
    NpyArray::new(vec![t, h, w, 3], NpyDtype::F32, data)
}

// ---------------------------------------------------------------------------
// Render-Set Import & Verification (UWM-12 §5-§7, FROB-REF-519)
// ---------------------------------------------------------------------------

/// Compute the deterministic D0 domain-separated digest of a render set's frame digests.
#[must_use]
pub fn compute_renderset_digest(frames: &[RenderFrameLabel]) -> String {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&(frames.len() as u64).to_le_bytes());
    for f in frames {
        bytes.extend_from_slice(&(f.frame_index as u64).to_le_bytes());
        bytes.extend_from_slice(&f.timestamp_ms.to_le_bytes());
        bytes.extend_from_slice(f.frame_digest_hex.as_bytes());
        bytes.push(0);
    }
    domain_hash_hex("frob.wm.renderset/1", &bytes)
}

/// Run all six `FROB-REF-519` checks in exact `NWM-REF` precedence order.
pub fn check_renderset(record: &RenderSetRecord) -> Result<RenderSetCheckReceipt, WorldModelError> {
    // 1. frame-count
    if record.frames.len() != record.plan_frame_count || record.plan_frame_count == 0 {
        let required = if record.plan_frame_count == 0 {
            "frames>=1".to_owned()
        } else {
            format!("frames={}", record.plan_frame_count)
        };
        return Err(WorldModelError::RenderSetInvalid {
            reason: "frame-count",
            pointer: "/renderset/frame_count".to_owned(),
            observed: format!("frames={}", record.frames.len()),
            required,
        });
    }

    // 2. label-misaligned
    let mut prev_ts: Option<u64> = None;
    for (idx, frame) in record.frames.iter().enumerate() {
        if frame.frame_index != idx {
            return Err(WorldModelError::RenderSetInvalid {
                reason: "label-misaligned",
                pointer: format!("/renderset/frames/{idx}/frame_index"),
                observed: format!("index={}", frame.frame_index),
                required: format!("index={idx}"),
            });
        }
        if let Some(prev) = prev_ts
            && frame.timestamp_ms <= prev
        {
            return Err(WorldModelError::RenderSetInvalid {
                reason: "label-misaligned",
                pointer: format!("/renderset/frames/{idx}/timestamp_ms"),
                observed: format!("ts={}", frame.timestamp_ms),
                required: format!("ts>{prev}"),
            });
        }
        prev_ts = Some(frame.timestamp_ms);
    }

    // 3. missing-identity
    for (field, val) in [
        ("browser", record.identity.browser.as_str()),
        ("gpu_vendor", record.identity.gpu_vendor.as_str()),
        ("shader_hash", record.identity.shader_hash.as_str()),
    ] {
        if val.trim().is_empty() {
            return Err(WorldModelError::RenderSetInvalid {
                reason: "missing-identity",
                pointer: format!("/renderset/identity/{field}"),
                observed: "empty".to_owned(),
                required: "non-empty renderer identity field".to_owned(),
            });
        }
    }

    // 4. asset-licence
    for asset in &record.assets {
        if !asset.licence_admitted {
            return Err(WorldModelError::RenderSetInvalid {
                reason: "asset-licence",
                pointer: format!("/renderset/assets/{}", asset.asset_id),
                observed: "unadmitted".to_owned(),
                required: "admitted licence record in assets.toml".to_owned(),
            });
        }
    }

    // 5. digest-mismatch
    let computed = compute_renderset_digest(&record.frames);
    if computed != record.declared_set_digest_hex {
        return Err(WorldModelError::RenderSetInvalid {
            reason: "digest-mismatch",
            pointer: "/renderset/set_digest".to_owned(),
            observed: record.declared_set_digest_hex.clone(),
            required: computed,
        });
    }

    // 6. pair-noise-floor
    if let Some((first, second)) = &record.pair_base_digests
        && (!record.identity.same_host
            || first.trim().is_empty()
            || second.trim().is_empty()
            || first != second)
    {
        return Err(WorldModelError::RenderSetInvalid {
            reason: "pair-noise-floor",
            pointer: "/renderset/pair_noise_floor".to_owned(),
            observed: if !record.identity.same_host {
                "same_host=false".to_owned()
            } else if first.trim().is_empty() || second.trim().is_empty() {
                "empty-pair-digest".to_owned()
            } else {
                format!("{first}!={second}")
            },
            required: "same_host=true and non-empty byte-identical base-frame re-render".to_owned(),
        });
    }

    Ok(RenderSetCheckReceipt {
        frame_count: record.frames.len(),
        computed_set_digest_hex: computed,
        is_data_not_observation: true,
    })
}

/// Import captured raw frames against a render-set plan, apply the exact `f64` degradation chain,
/// enforce all six `FROB-REF-519` checks, compute the `DatasetScope::Synthetic` + joined asset
/// licence `WmMark`, and write `<out>/clips/*.npy`, `<out>/renderset.json`, and
/// `<out>/renderset.mark.json` symlink-safely.
pub fn import_renderset(
    req: &RenderSetImportRequest,
    out_dir: impl AsRef<Path>,
) -> Result<ImportedRenderSet, WorldModelError> {
    // Validate degradation config FIRST before touching any frame data (`UWM-12` §5).
    let r_corner = image_max_normalized_radius(
        req.plan.camera.width as usize,
        req.plan.camera.height as usize,
    );
    req.degrade.validate(r_corner)?;

    let mut clip_map: BTreeMap<&str, &ImportedClipInput> = BTreeMap::new();
    for c in &req.clips {
        if clip_map.insert(c.clip_id.as_str(), c).is_some() {
            return Err(WorldModelError::RenderSetInvalid {
                reason: "frame-count",
                pointer: format!("/renderset/clips/{}", c.clip_id),
                observed: format!("duplicate clip `{}`", c.clip_id),
                required: "unique clip_id per planned clip".to_owned(),
            });
        }
    }
    if clip_map.len() != req.plan.clips.len() {
        return Err(WorldModelError::RenderSetInvalid {
            reason: "frame-count",
            pointer: "/renderset/clips".to_owned(),
            observed: format!("clips={}", clip_map.len()),
            required: format!("clips={}", req.plan.clips.len()),
        });
    }

    // Ordered preflight checks across all clips BEFORE heavy per-pixel degradation
    // (`UWM-12` §6 check order: frame-count -> label-misaligned -> missing-identity ->
    // asset-licence -> [digest-mismatch in check_renderset] -> pair-noise-floor).
    let mut ordered_inputs: Vec<(&PlannedClip, &ImportedClipInput)> =
        Vec::with_capacity(req.plan.clips.len());
    // 1. frame-count (clip presence, frame counts, subframe counts)
    for planned in &req.plan.clips {
        let Some(input) = clip_map.get(planned.clip_id.as_str()).copied() else {
            return Err(WorldModelError::RenderSetInvalid {
                reason: "frame-count",
                pointer: format!("/renderset/clips/{}", planned.clip_id),
                observed: "missing clip frames".to_owned(),
                required: format!("frames={}", planned.frames.len()),
            });
        };
        if input.frame_subframes.len() != planned.frames.len() {
            return Err(WorldModelError::RenderSetInvalid {
                reason: "frame-count",
                pointer: format!("/renderset/clips/{}/frame_count", planned.clip_id),
                observed: format!("frames={}", input.frame_subframes.len()),
                required: format!("frames={}", planned.frames.len()),
            });
        }
        for (k, subframes) in input.frame_subframes.iter().enumerate() {
            if subframes.len() != req.degrade.subframes {
                return Err(WorldModelError::RenderSetInvalid {
                    reason: "frame-count",
                    pointer: format!("/renderset/clips/{}/frames/{k}/subframes", planned.clip_id),
                    observed: format!("subframes={}", subframes.len()),
                    required: format!("subframes={}", req.degrade.subframes),
                });
            }
        }
        ordered_inputs.push((planned, input));
    }

    // 2. label-misaligned (timestamps, monotonicity, frame indices, camera dimensions)
    for &(planned, input) in &ordered_inputs {
        if input.timestamps_ms.len() != planned.frames.len() {
            return Err(WorldModelError::RenderSetInvalid {
                reason: "label-misaligned",
                pointer: format!("/renderset/clips/{}/timestamps_ms", planned.clip_id),
                observed: format!("timestamps={}", input.timestamps_ms.len()),
                required: format!("timestamps={}", planned.frames.len()),
            });
        }
        let mut prev_clip_ts: Option<u64> = None;
        for (k, (subframes, &obs_ts)) in input
            .frame_subframes
            .iter()
            .zip(input.timestamps_ms.iter())
            .enumerate()
        {
            let expected_ts = planned.frames[k].timestamp_ms;
            if obs_ts != expected_ts {
                return Err(WorldModelError::RenderSetInvalid {
                    reason: "label-misaligned",
                    pointer: format!(
                        "/renderset/clips/{}/frames/{k}/timestamp_ms",
                        planned.clip_id
                    ),
                    observed: format!("ts={obs_ts}"),
                    required: format!("ts={expected_ts}"),
                });
            }
            if let Some(prev) = prev_clip_ts
                && obs_ts <= prev
            {
                return Err(WorldModelError::RenderSetInvalid {
                    reason: "label-misaligned",
                    pointer: format!(
                        "/renderset/clips/{}/frames/{k}/timestamp_ms",
                        planned.clip_id
                    ),
                    observed: format!("ts={obs_ts}"),
                    required: format!("ts>{prev}"),
                });
            }
            prev_clip_ts = Some(obs_ts);
            for sf in subframes {
                if sf.header.frame_index != k {
                    return Err(WorldModelError::RenderSetInvalid {
                        reason: "label-misaligned",
                        pointer: format!(
                            "/renderset/clips/{}/frames/{k}/frame_index",
                            planned.clip_id
                        ),
                        observed: format!("index={}", sf.header.frame_index),
                        required: format!("index={k}"),
                    });
                }
                if sf.header.width != req.plan.camera.width
                    || sf.header.height != req.plan.camera.height
                {
                    return Err(WorldModelError::ManifestCorrupt {
                        detail: format!(
                            "clip `{}` frame {k} size {}x{} != camera {}x{}",
                            planned.clip_id,
                            sf.header.width,
                            sf.header.height,
                            req.plan.camera.width,
                            req.plan.camera.height
                        ),
                    });
                }
            }
        }
    }

    // 3. missing-identity (renderer identity + refuse silent f3d source-fallback)
    if req.identity.browser.trim().is_empty()
        || req.identity.gpu_vendor.trim().is_empty()
        || req.identity.shader_hash.trim().is_empty()
    {
        return Err(WorldModelError::RenderSetInvalid {
            reason: "missing-identity",
            pointer: "/renderset/identity".to_owned(),
            observed: format!(
                "browser={:?},gpu_vendor={:?},shader_hash={:?}",
                req.identity.browser, req.identity.gpu_vendor, req.identity.shader_hash
            ),
            required: "non-empty browser, gpu_vendor, and shader_hash".to_owned(),
        });
    }
    for &(planned, input) in &ordered_inputs {
        for (k, subframes) in input.frame_subframes.iter().enumerate() {
            for sf in subframes {
                if sf.header.route == "f3d" && sf.header.backend == "source-fallback" {
                    return Err(WorldModelError::RenderSetInvalid {
                        reason: "missing-identity",
                        pointer: format!("/renderset/clips/{}/frames/{k}/backend", planned.clip_id),
                        observed: "route=f3d,backend=source-fallback".to_owned(),
                        required: "f3d-webgpu backend".to_owned(),
                    });
                }
            }
        }
    }

    // 4. asset-licence (preflight before pixel degradation)
    for asset in &req.assets {
        if !asset.licence_admitted {
            return Err(WorldModelError::RenderSetInvalid {
                reason: "asset-licence",
                pointer: format!("/renderset/assets/{}", asset.asset_id),
                observed: "unadmitted".to_owned(),
                required: "admitted licence record in assets.toml".to_owned(),
            });
        }
    }

    // 6. pair-noise-floor (preflight before pixel degradation; check 5 digest-mismatch cannot fire on fresh import)
    if let Some((first, second)) = &req.pair_base_digests
        && (!req.identity.same_host
            || first.trim().is_empty()
            || second.trim().is_empty()
            || first != second)
    {
        return Err(WorldModelError::RenderSetInvalid {
            reason: "pair-noise-floor",
            pointer: "/renderset/pair_noise_floor".to_owned(),
            observed: if !req.identity.same_host {
                "same_host=false".to_owned()
            } else if first.trim().is_empty() || second.trim().is_empty() {
                "empty-pair-digest".to_owned()
            } else {
                format!("{first}!={second}")
            },
            required: "same_host=true and non-empty byte-identical base-frame re-render".to_owned(),
        });
    }
    if !req.plan.pairs.is_empty() && !req.identity.same_host {
        return Err(WorldModelError::RenderSetInvalid {
            reason: "pair-noise-floor",
            pointer: "/renderset/pair_noise_floor".to_owned(),
            observed: "same_host=false".to_owned(),
            required: "same_host=true required when plan contains minimal pairs".to_owned(),
        });
    }

    let mut flat_frames: Vec<RenderFrameLabel> = Vec::with_capacity(req.plan.total_frames);
    let mut degraded_clips: Vec<(String, Vec<u8>)> = Vec::with_capacity(req.plan.clips.len());
    let mut running_idx = 0usize;
    let mut running_ts_base = 0u64;

    for &(planned, input) in &ordered_inputs {
        let sub_refs: Vec<Vec<&RawFrame>> = input
            .frame_subframes
            .iter()
            .map(|subframes| subframes.iter().collect())
            .collect();
        let npy_arr = degrade_clip_to_npy(&sub_refs, &req.degrade, req.seed, &planned.clip_id)?;
        let frame_stride = (req.plan.camera.height as usize) * (req.plan.camera.width as usize) * 3;
        for (k, &ts_ms) in input.timestamps_ms.iter().enumerate() {
            let start = k * frame_stride;
            let end = start + frame_stride;
            let mut fbytes = Vec::with_capacity(frame_stride * 4);
            for &v in &npy_arr.data[start..end] {
                fbytes.extend_from_slice(&(v as f32).to_le_bytes());
            }
            let fhex = domain_hash_hex("frob.wm.renderset.frame/1", &fbytes);
            let timestamp_ms = running_ts_base.checked_add(ts_ms).ok_or_else(|| {
                WorldModelError::ManifestCorrupt {
                    detail: format!(
                        "clip `{}` frame {k} cumulative timestamp_ms overflowed u64",
                        planned.clip_id
                    ),
                }
            })?;
            flat_frames.push(RenderFrameLabel {
                frame_index: running_idx,
                timestamp_ms,
                frame_digest_hex: fhex,
            });
            running_idx += 1;
        }
        let last_ts = input.timestamps_ms.last().copied().unwrap_or(0);
        running_ts_base = running_ts_base
            .checked_add(last_ts)
            .and_then(|v| v.checked_add(1))
            .ok_or_else(|| WorldModelError::ManifestCorrupt {
                detail: format!(
                    "clip `{}` cumulative timestamp base overflowed u64",
                    planned.clip_id
                ),
            })?;

        let npy_bytes = npy_arr.encode_npy()?;
        degraded_clips.push((planned.clip_id.clone(), npy_bytes));
    }

    let computed_digest = compute_renderset_digest(&flat_frames);
    let asset_records: Vec<RenderAssetRecord> = req
        .assets
        .iter()
        .map(RenderAssetLicence::to_record)
        .collect();
    let record = RenderSetRecord {
        plan_frame_count: req.plan.total_frames,
        frames: flat_frames.clone(),
        identity: req.identity.clone(),
        assets: asset_records,
        declared_set_digest_hex: computed_digest,
        pair_base_digests: req.pair_base_digests.clone(),
    };
    let receipt = check_renderset(&record)?;
    // UWM-12 §7: a set whose same_host flag is false may still be read as a plain dataset,
    // but its minimal pairs are refused with FROB-REF-519 (`pair-noise-floor`).
    if !req.plan.pairs.is_empty() && !req.identity.same_host {
        return Err(WorldModelError::RenderSetInvalid {
            reason: "pair-noise-floor",
            pointer: "/renderset/pair_noise_floor".to_owned(),
            observed: "same_host=false".to_owned(),
            required: "same_host=true required when plan contains minimal pairs".to_owned(),
        });
    }

    // Build Synthetic scope + joined asset licence WmMark (`UWM-12` §5).
    let scope = DatasetScope::Synthetic;
    let mut individual_marks: Vec<WmMark> = Vec::with_capacity(req.assets.len() + 1);
    individual_marks.push(WmMark::from_scope_and_licence(&scope, None));
    for asset in &req.assets {
        let lic = asset.licence_id.trim();
        if !lic.is_empty() {
            individual_marks.push(WmMark::from_scope_and_licence(&scope, Some(lic)));
        }
    }
    let mark_refs: Vec<&WmMark> = individual_marks.iter().collect();
    let mark = WmMark::join(&mark_refs);

    // Write clips/*.npy, renderset.json, and renderset.mark.json symlink-safely.
    let out = out_dir.as_ref();
    ensure_dir_no_symlink(out, "create renderset output dir")?;
    let clips_dir = out.join("clips");
    ensure_dir_no_symlink(&clips_dir, "create renderset clips dir")?;

    let mut clip_npy_paths = BTreeMap::new();
    for (clip_id, npy_bytes) in degraded_clips {
        validate_safe_clip_id(&clip_id)?;
        let npy_path = clips_dir.join(format!("{clip_id}.npy"));
        write_regular_no_symlink(&npy_path, &npy_bytes, &format!("write clip {clip_id}.npy"))?;
        clip_npy_paths.insert(clip_id, npy_path);
    }

    let manifest_json = encode_imported_manifest_json(
        &record,
        &req.plan.plan_digest_hex,
        &req.assets,
        &req.degrade,
        &req.reproducibility,
        &mark,
        &clip_npy_paths,
    );
    write_regular_no_symlink(
        &out.join("renderset.json"),
        manifest_json.as_bytes(),
        "write renderset.json",
    )?;
    let mark_json = mark.to_sidecar_json(&[
        req.plan.plan_digest_hex.clone(),
        receipt.computed_set_digest_hex.clone(),
    ])?;
    write_regular_no_symlink(
        &out.join("renderset.mark.json"),
        mark_json.as_bytes(),
        "write renderset.mark.json",
    )?;

    Ok(ImportedRenderSet {
        receipt,
        scope,
        mark,
        reproducibility: req.reproducibility.clone(),
        clip_npy_paths,
        manifest_json,
    })
}

/// Directory-driven render-set import used by `wm.render-set --mode import`.
///
/// Expects:
/// - `plan_path`: either a directory containing `plan.json` or a direct path to `plan.json`
/// - `frames_dir`: directory containing `capture_manifest.json` and relative `.rawframe` files
/// - `degrade_path`: optional path to `degrade.toml` / `degrade.json` (defaults to identity)
pub fn import_renderset_from_dir(
    plan_path: impl AsRef<Path>,
    frames_dir: impl AsRef<Path>,
    degrade_path: Option<&Path>,
    seed_override: Option<u64>,
    out_dir: impl AsRef<Path>,
) -> Result<ImportedRenderSet, WorldModelError> {
    let p_path = plan_path.as_ref();
    let p_meta = fs::symlink_metadata(p_path).map_err(|e| WorldModelError::Io {
        context: format!("stat plan {}", p_path.display()),
        detail: e.to_string(),
    })?;
    if p_meta.file_type().is_symlink() {
        return Err(invalid_arg(
            "plan",
            "plan path must be a regular file or directory, not a symlink",
        ));
    }
    let plan_file = if p_meta.file_type().is_dir() {
        p_path.join("plan.json")
    } else {
        p_path.to_path_buf()
    };
    let plan_bytes = read_bounded_regular(&plan_file, MAX_ARRAY_BYTES, "plan")?;
    let plan = parse_plan_json(&plan_bytes)?;

    let degrade = match degrade_path {
        Some(dp) => load_degrade_config(dp)?,
        None => DegradeConfig::identity(),
    };
    // Validate degradation BEFORE reading any frame payload (`UWM-12` §5).
    degrade.validate(image_max_normalized_radius(
        plan.camera.width as usize,
        plan.camera.height as usize,
    ))?;

    let fdir = frames_dir.as_ref();
    let cap_meta = fs::symlink_metadata(fdir).map_err(|e| WorldModelError::Io {
        context: format!("stat frames dir {}", fdir.display()),
        detail: e.to_string(),
    })?;
    if cap_meta.file_type().is_symlink() || !cap_meta.file_type().is_dir() {
        return Err(invalid_arg(
            "frames",
            "frames path must be a regular non-symlink directory",
        ));
    }
    let cap_bytes = read_bounded_regular(
        &fdir.join("capture_manifest.json"),
        MAX_MANIFEST_BYTES,
        "frames",
    )?;
    let cap_admitted =
        admit(&cap_bytes, &Limits::default()).map_err(|e| WorldModelError::ManifestCorrupt {
            detail: format!("malformed capture_manifest.json: {e}"),
        })?;
    let cap = cap_admitted.value();

    let id_node = match cap.get("identity") {
        None => None,
        Some(n) if n.is_null() => None,
        Some(n) if n.as_object().is_some() => Some(n),
        Some(_) => return Err(invalid_arg("capture_manifest.identity", "expected object")),
    };
    let opt_cap_str = |field: &str| -> Result<String, WorldModelError> {
        match id_node.and_then(|n| n.get(field)) {
            None => Ok(String::new()),
            Some(v) if v.is_null() => Ok(String::new()),
            Some(v) => v
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| invalid_arg(&format!("identity.{field}"), "expected string")),
        }
    };
    let identity = RendererIdentity {
        browser: opt_cap_str("browser")?,
        gpu_vendor: opt_cap_str("gpu_vendor")?,
        shader_hash: opt_cap_str("shader_hash")?,
        seed: match id_node.and_then(|n| n.get("seed")) {
            None => seed_override.unwrap_or(plan.seed),
            Some(v) if v.is_null() => seed_override.unwrap_or(plan.seed),
            Some(v) => json_val_u64(v, "identity.seed")?,
        },
        same_host: match id_node.and_then(|n| n.get("same_host")) {
            None => false,
            Some(v) if v.is_null() => false,
            Some(v) => v
                .as_bool()
                .ok_or_else(|| invalid_arg("identity.same_host", "expected boolean"))?,
        },
    };

    let mut assets = Vec::new();
    if let Some(a_node) = cap.get("assets").filter(|n| !n.is_null()) {
        let arr = a_node
            .as_array()
            .ok_or_else(|| invalid_arg("capture_manifest.assets", "expected array"))?;
        for item in arr {
            let asset_id = item
                .get("asset_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| invalid_arg("capture_manifest.assets", "missing string `asset_id`"))?
                .to_owned();
            let licence_id = match item.get("licence_id") {
                None => String::new(),
                Some(v) if v.is_null() => String::new(),
                Some(v) => v
                    .as_str()
                    .ok_or_else(|| {
                        invalid_arg("capture_manifest.assets", "`licence_id` must be a string")
                    })?
                    .to_owned(),
            };
            let licence_admitted = item
                .get("licence_admitted")
                .and_then(|v| v.as_bool())
                .ok_or_else(|| {
                    invalid_arg(
                        "capture_manifest.assets",
                        "missing boolean `licence_admitted`",
                    )
                })?;
            assets.push(RenderAssetLicence {
                asset_id,
                licence_id,
                licence_admitted,
            });
        }
    }

    let pair_base_digests = match cap.get("pair_base_digests") {
        None => None,
        Some(n) if n.is_null() => None,
        Some(n) => {
            let arr = n.as_array().ok_or_else(|| {
                invalid_arg(
                    "capture_manifest.pair_base_digests",
                    "expected 2-element array",
                )
            })?;
            if arr.len() != 2 {
                return Err(invalid_arg(
                    "capture_manifest.pair_base_digests",
                    "expected exactly 2 digest strings",
                ));
            }
            let a = arr[0]
                .as_str()
                .ok_or_else(|| invalid_arg("pair_base_digests[0]", "expected string"))?;
            let b = arr[1]
                .as_str()
                .ok_or_else(|| invalid_arg("pair_base_digests[1]", "expected string"))?;
            Some((a.to_owned(), b.to_owned()))
        }
    };

    let rep_node = match cap.get("reproducibility") {
        None => None,
        Some(n) if n.is_null() => None,
        Some(n) if n.as_object().is_some() => Some(n),
        Some(_) => {
            return Err(invalid_arg(
                "capture_manifest.reproducibility",
                "expected object",
            ));
        }
    };
    let opt_rep_bool = |field: &str, default: bool| -> Result<bool, WorldModelError> {
        match rep_node.and_then(|n| n.get(field)) {
            None => Ok(default),
            Some(v) if v.is_null() => Ok(default),
            Some(v) => v.as_bool().ok_or_else(|| {
                invalid_arg(&format!("reproducibility.{field}"), "expected boolean")
            }),
        }
    };
    let opt_rep_nullable_bool = |field: &str| -> Result<Option<bool>, WorldModelError> {
        match rep_node.and_then(|n| n.get(field)) {
            None => Ok(None),
            Some(v) if v.is_null() => Ok(None),
            Some(v) => v.as_bool().map(Some).ok_or_else(|| {
                invalid_arg(&format!("reproducibility.{field}"), "expected boolean")
            }),
        }
    };
    let opt_rep_str = |field: &str, default: &str| -> Result<String, WorldModelError> {
        match rep_node.and_then(|n| n.get(field)) {
            None => Ok(default.to_owned()),
            Some(v) if v.is_null() => Ok(default.to_owned()),
            Some(v) => v
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| invalid_arg(&format!("reproducibility.{field}"), "expected string")),
        }
    };
    let reproducibility = ReproducibilityRecord {
        bytes_reproducible_same_host: opt_rep_bool(
            "bytes_reproducible_same_host",
            identity.same_host,
        )?,
        bytes_reproducible_cross_platform: opt_rep_nullable_bool(
            "bytes_reproducible_cross_platform",
        )?,
        pose_identity_bytes: opt_rep_bool("pose_identity_bytes", false)?,
        browser: opt_rep_str("browser", &identity.browser)?,
        platform: opt_rep_str("platform", std::env::consts::OS)?,
        route: opt_rep_str("route", "plain")?,
        f3d_revision: opt_rep_str("f3d_revision", "none")?,
    };

    let clips_arr = cap
        .get("clips")
        .and_then(|v| v.as_array())
        .ok_or_else(|| invalid_arg("capture_manifest.clips", "missing `clips` array"))?;
    let mut clips = Vec::with_capacity(clips_arr.len());
    for c_item in clips_arr {
        let clip_id = c_item
            .get("clip_id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| invalid_arg("capture_manifest.clips", "clip missing `clip_id`"))?
            .to_owned();
        validate_safe_clip_id(&clip_id)?;
        let ts_arr = c_item
            .get("timestamps_ms")
            .and_then(|v| v.as_array())
            .ok_or_else(|| invalid_arg("capture_manifest.clips", "clip missing `timestamps_ms`"))?;
        let mut timestamps_ms = Vec::with_capacity(ts_arr.len());
        for t in ts_arr {
            timestamps_ms.push(json_val_u64(t, "timestamps_ms")?);
        }
        let frames_arr = c_item
            .get("frames")
            .and_then(|v| v.as_array())
            .ok_or_else(|| invalid_arg("capture_manifest.clips", "clip missing `frames`"))?;
        let mut frame_subframes = Vec::with_capacity(frames_arr.len());
        for f_entry in frames_arr {
            let paths: Vec<&str> = if let Some(single) = f_entry.as_str() {
                vec![single]
            } else if let Some(sub_arr) = f_entry.as_array() {
                let mut v = Vec::with_capacity(sub_arr.len());
                for s in sub_arr {
                    v.push(s.as_str().ok_or_else(|| {
                        invalid_arg("frames", "subframe entry must be path string")
                    })?);
                }
                v
            } else {
                return Err(invalid_arg(
                    "frames",
                    "each frame entry must be a relative path string or array of subframe paths",
                ));
            };
            let mut decoded_subs = Vec::with_capacity(paths.len());
            for rel in paths {
                let raw_bytes =
                    read_bounded_regular_under_dir(fdir, rel, MAX_ARRAY_BYTES, "rawframe")?;
                decoded_subs.push(decode_rawframe_bounded(&raw_bytes)?);
            }
            frame_subframes.push(decoded_subs);
        }
        clips.push(ImportedClipInput {
            clip_id,
            frame_subframes,
            timestamps_ms,
        });
    }

    let seed = seed_override.unwrap_or(identity.seed);
    let req = RenderSetImportRequest {
        plan,
        clips,
        identity,
        assets,
        degrade,
        seed,
        pair_base_digests,
        reproducibility,
    };
    import_renderset(&req, out_dir)
}

// ---------------------------------------------------------------------------
// Config Parsers (TOML + JSON)
// ---------------------------------------------------------------------------

/// Parse `camera.toml` strictly (decimal strings or ints per `frob_core::registry::toml`).
pub fn parse_camera_toml(bytes: &[u8]) -> Result<RenderCameraConfig, WorldModelError> {
    let root =
        toml::parse(bytes).map_err(|e| invalid_arg("camera", &format!("invalid TOML: {e}")))?;
    let mut f = Fields::new(root, "camera.toml");
    validate_toml_opt_schema(&mut f, "frob.wm.renderset.camera/1", "camera.schema")?;
    let wheelbase_m = toml_opt_f64(&mut f, "wheelbase_m", 2.70)?;
    let ego_width_m = toml_opt_f64(&mut f, "ego_width_m", 1.85)?;
    let corridor_margin_m = toml_opt_f64(&mut f, "corridor_margin_m", 0.25)?;
    let fov_deg = toml_opt_f64(&mut f, "fov_deg", 70.0)?;
    let mount_pose_m = match f.take("mount_pose_m") {
        None => [1.20, 0.0, 1.35],
        Some(sp) => {
            let v = toml_value_f64_vec(sp.value, "mount_pose_m").map_err(|e| f.fail(e))?;
            if v.len() != 3 {
                return Err(f.fail(invalid_arg("camera.mount_pose_m", "expected 3 coordinates")));
            }
            [v[0], v[1], v[2]]
        }
    };
    let width = toml_req_u32(&mut f, "width")?;
    let height = toml_req_u32(&mut f, "height")?;
    let fps_num = toml_req_u32(&mut f, "fps_num")?;
    let fps_den = toml_opt_u32(&mut f, "fps_den", 1)?;
    let num_frames = toml_req_usize(&mut f, "num_frames")?;
    let frame_stride = toml_opt_usize(&mut f, "frame_stride", 1)?;
    f.finish()
        .map_err(|e| invalid_arg("camera", &e.to_string()))?;
    let cfg = RenderCameraConfig {
        wheelbase_m,
        ego_width_m,
        corridor_margin_m,
        fov_deg,
        mount_pose_m,
        width,
        height,
        fps_num,
        fps_den,
        num_frames,
        frame_stride,
    };
    cfg.validate()?;
    Ok(cfg)
}

/// Parse `families.toml` strictly.
pub fn parse_families_toml(bytes: &[u8]) -> Result<RenderFamiliesConfig, WorldModelError> {
    let root =
        toml::parse(bytes).map_err(|e| invalid_arg("families", &format!("invalid TOML: {e}")))?;
    let mut f = Fields::new(root, "families.toml");
    validate_toml_opt_schema(&mut f, "frob.wm.renderset.families/1", "families.schema")?;
    let frames_per_clip = toml_opt_usize(&mut f, "frames_per_clip", 16)?;
    let cruise_speeds_mps = toml_opt_f64_vec(&mut f, "cruise_speeds_mps")?;
    let turn_speeds_mps = toml_opt_f64_vec(&mut f, "turn_speeds_mps")?;
    let turn_steer_deg = toml_opt_f64_vec(&mut f, "turn_steer_deg")?;
    let brake_v0_mps = toml_opt_f64_vec(&mut f, "brake_v0_mps")?;
    let brake_ax_mps2 = toml_opt_f64_vec(&mut f, "brake_ax_mps2")?;
    let hazard_speeds_mps = toml_opt_f64_vec(&mut f, "hazard_speeds_mps")?;
    let hazard_ttcs_s = toml_opt_f64_vec(&mut f, "hazard_ttcs_s")?;
    let hazard_actor_speeds_mps = match f.take("hazard_actor_speeds_mps") {
        None => vec![0.0],
        Some(sp) => {
            toml_value_f64_vec(sp.value, "hazard_actor_speeds_mps").map_err(|e| f.fail(e))?
        }
    };
    let hazard_actor_radius_m = toml_opt_f64(&mut f, "hazard_actor_radius_m", 0.5)?;
    let static_speeds_mps = toml_opt_f64_vec(&mut f, "static_speeds_mps")?;
    f.finish()
        .map_err(|e| invalid_arg("families", &e.to_string()))?;
    let cfg = RenderFamiliesConfig {
        frames_per_clip,
        cruise_speeds_mps,
        turn_speeds_mps,
        turn_steer_deg,
        brake_v0_mps,
        brake_ax_mps2,
        hazard_speeds_mps,
        hazard_ttcs_s,
        hazard_actor_speeds_mps,
        hazard_actor_radius_m,
        static_speeds_mps,
    };
    cfg.validate()?;
    Ok(cfg)
}

/// Parse `degrade.toml` strictly.
pub fn parse_degrade_toml(bytes: &[u8]) -> Result<DegradeConfig, WorldModelError> {
    let root =
        toml::parse(bytes).map_err(|e| invalid_arg("degrade", &format!("invalid TOML: {e}")))?;
    let mut f = Fields::new(root, "degrade.toml");
    validate_toml_opt_schema(&mut f, "frob.wm.renderset.degrade/1", "degrade.schema")?;
    let subframes = toml_opt_usize(&mut f, "subframes", 1)?;
    let k1 = toml_opt_f64(&mut f, "k1", 0.0)?;
    let k2 = toml_opt_f64(&mut f, "k2", 0.0)?;
    let noise_shot_std = toml_opt_f64(&mut f, "noise_shot_std", 0.0)?;
    let noise_read_std = toml_opt_f64(&mut f, "noise_read_std", 0.0)?;
    f.finish()
        .map_err(|e| invalid_arg("degrade", &e.to_string()))?;
    Ok(DegradeConfig {
        subframes,
        k1,
        k2,
        noise_shot_std,
        noise_read_std,
    })
}

/// Parse `assets.toml` (`frob.wm.renderset.assets/1`) into licence records strictly.
pub fn parse_assets_toml(bytes: &[u8]) -> Result<Vec<RenderAssetLicence>, WorldModelError> {
    let root =
        toml::parse(bytes).map_err(|e| invalid_arg("assets", &format!("invalid TOML: {e}")))?;
    let mut f = Fields::new(root, "assets.toml");
    validate_toml_opt_schema(&mut f, "frob.wm.renderset.assets/1", "assets.schema")?;
    let arr = match f.take("asset") {
        None => Vec::new(),
        Some(sp) => {
            let TomlValue::Array(items) = sp.value else {
                return Err(f.fail(invalid_arg("assets.asset", "expected [[asset]] array")));
            };
            items
        }
    };
    f.finish()
        .map_err(|e| invalid_arg("assets", &e.to_string()))?;
    let mut out = Vec::with_capacity(arr.len());
    let mut seen_ids = BTreeSet::new();
    for (idx, sp) in arr.into_iter().enumerate() {
        let TomlValue::Table(tbl) = sp.value else {
            return Err(invalid_arg(
                &format!("assets.asset[{idx}]"),
                "expected table",
            ));
        };
        let mut af = Fields::new(tbl, format!("assets.asset[{idx}]"));
        let asset_id = af
            .require_str("asset_id")
            .map_err(|e| invalid_arg("assets.asset_id", &e.to_string()))?;
        if asset_id.trim().is_empty() || !seen_ids.insert(asset_id.clone()) {
            return Err(af.fail(invalid_arg(
                "assets.asset_id",
                &format!("empty or duplicate asset_id `{asset_id}`"),
            )));
        }
        let licence_id = af
            .require_str("licence_id")
            .map_err(|e| invalid_arg("assets.licence_id", &e.to_string()))?;
        let licence_admitted = af
            .require_bool("licence_admitted")
            .map_err(|e| invalid_arg("assets.licence_admitted", &e.to_string()))?;
        for opt_str_field in ["kind", "source", "notes"] {
            if let Some(opt_sp) = af.take(opt_str_field)
                && !matches!(opt_sp.value, TomlValue::Str(_))
            {
                return Err(af.fail(invalid_arg(
                    &format!("assets.{opt_str_field}"),
                    "expected string",
                )));
            }
        }
        af.finish()
            .map_err(|e| invalid_arg("assets", &e.to_string()))?;
        out.push(RenderAssetLicence {
            asset_id,
            licence_id,
            licence_admitted,
        });
    }
    Ok(out)
}

/// Load asset licence records from `assets.toml` (bounded, non-symlink).
pub fn load_assets_config(
    path: impl AsRef<Path>,
) -> Result<Vec<RenderAssetLicence>, WorldModelError> {
    let bytes = read_bounded_regular(path.as_ref(), MAX_MANIFEST_BYTES, "assets")?;
    parse_assets_toml(&bytes)
}

/// Load a camera config from a TOML or JSON file (bounded, non-symlink).
pub fn load_camera_config(path: impl AsRef<Path>) -> Result<RenderCameraConfig, WorldModelError> {
    let bytes = read_bounded_regular(path.as_ref(), MAX_MANIFEST_BYTES, "camera")?;
    if bytes.iter().find(|b| !b.is_ascii_whitespace()) == Some(&b'{') {
        parse_camera_json(&bytes)
    } else {
        parse_camera_toml(&bytes)
    }
}

/// Load a families config from a TOML or JSON file (bounded, non-symlink).
pub fn load_families_config(
    path: impl AsRef<Path>,
) -> Result<RenderFamiliesConfig, WorldModelError> {
    let bytes = read_bounded_regular(path.as_ref(), MAX_MANIFEST_BYTES, "families")?;
    if bytes.iter().find(|b| !b.is_ascii_whitespace()) == Some(&b'{') {
        parse_families_json(&bytes)
    } else {
        parse_families_toml(&bytes)
    }
}

/// Load a degradation config from a TOML or JSON file (bounded, non-symlink).
pub fn load_degrade_config(path: impl AsRef<Path>) -> Result<DegradeConfig, WorldModelError> {
    let bytes = read_bounded_regular(path.as_ref(), MAX_MANIFEST_BYTES, "degrade")?;
    if bytes.iter().find(|b| !b.is_ascii_whitespace()) == Some(&b'{') {
        parse_degrade_json(&bytes)
    } else {
        parse_degrade_toml(&bytes)
    }
}

// ---------------------------------------------------------------------------
// Internal helpers
// ---------------------------------------------------------------------------

fn invalid_arg(field: &str, detail: &str) -> WorldModelError {
    WorldModelError::InvalidArgument {
        field: field.to_owned(),
        detail: detail.to_owned(),
    }
}

fn opt_f64_bits(v: Option<f64>) -> Option<u64> {
    v.map(f64::to_bits)
}

fn frame_timestamp_ms(k: usize, fps_num: u32, fps_den: u32) -> u64 {
    let num = (k as u128)
        .saturating_mul(u128::from(fps_den))
        .saturating_mul(1000);
    let den = u128::from(fps_num);
    // Exact integer nearest-ms with round-half-to-even avoids float drift on integer FPS.
    let q = num / den;
    let r = num % den;
    let two_r = r.saturating_mul(2);
    let rounded = if two_r > den || (two_r == den && (q & 1) == 1) {
        q + 1
    } else {
        q
    };
    u64::try_from(rounded).unwrap_or(u64::MAX)
}

fn build_cruise_clip(
    clip_id: &str,
    family: &str,
    v: f64,
    n_frames: usize,
    fps_num: u32,
    fps_den: u32,
    factors: SceneFactors,
) -> Result<PlannedClip, WorldModelError> {
    let f_hz = f64::from(fps_num) / f64::from(fps_den);
    let mut frames = Vec::with_capacity(n_frames);
    for k in 0..n_frames {
        let t_s = (k as f64) / f_hz;
        let s_k = exact_arc_length(v, k, fps_num, fps_den);
        if !t_s.is_finite() || !s_k.is_finite() {
            return Err(invalid_arg(
                family,
                &format!("clip `{clip_id}` frame {k} kinematics overflowed f64"),
            ));
        }
        frames.push(PlannedFrameLabel {
            frame_index: k,
            t_s,
            timestamp_ms: frame_timestamp_ms(k, fps_num, fps_den),
            arc_length_m: s_k,
            x_m: s_k,
            y_m: 0.0,
            yaw_rad: 0.0,
            speed_mps: v,
            yaw_rate_rad_s: 0.0,
            curvature_inv_m: 0.0,
            ax_mps2: 0.0,
            ay_mps2: 0.0,
            ttc_s: None,
            actors: Vec::new(),
        });
    }
    Ok(PlannedClip {
        clip_id: clip_id.to_owned(),
        family: family.to_owned(),
        turn_radius_m: None,
        stop_distance_m: None,
        stop_time_s: None,
        factors,
        frames,
    })
}

fn build_brake_clip(
    clip_id: &str,
    v0: f64,
    ax: f64,
    n_frames: usize,
    fps_num: u32,
    fps_den: u32,
    factors: SceneFactors,
) -> Result<PlannedClip, WorldModelError> {
    let (d_stop, t_stop) = brake_stop_closed_form(v0, ax)?;
    let f_hz = f64::from(fps_num) / f64::from(fps_den);
    let mut frames = Vec::with_capacity(n_frames);
    for k in 0..n_frames {
        let t_s = (k as f64) / f_hz;
        let (x_m, v_k, ax_k) = if t_s < t_stop {
            let v_now = (v0 + ax * t_s).max(0.0);
            let x_now = v0 * t_s + 0.5 * ax * t_s * t_s;
            (x_now, v_now, ax)
        } else {
            (d_stop, 0.0, 0.0)
        };
        if !(t_s.is_finite() && x_m.is_finite() && v_k.is_finite() && ax_k.is_finite()) {
            return Err(invalid_arg(
                "brake",
                &format!("clip `{clip_id}` frame {k} kinematics overflowed f64"),
            ));
        }
        frames.push(PlannedFrameLabel {
            frame_index: k,
            t_s,
            timestamp_ms: frame_timestamp_ms(k, fps_num, fps_den),
            arc_length_m: x_m,
            x_m,
            y_m: 0.0,
            yaw_rad: 0.0,
            speed_mps: v_k,
            yaw_rate_rad_s: 0.0,
            curvature_inv_m: 0.0,
            ax_mps2: ax_k,
            ay_mps2: 0.0,
            ttc_s: None,
            actors: Vec::new(),
        });
    }
    Ok(PlannedClip {
        clip_id: clip_id.to_owned(),
        family: "brake".to_owned(),
        turn_radius_m: None,
        stop_distance_m: Some(d_stop),
        stop_time_s: Some(t_stop),
        factors,
        frames,
    })
}

#[allow(clippy::too_many_arguments)]
fn build_hazard_clip(
    clip_id: &str,
    v: f64,
    ttc_s: f64,
    u_actor: f64,
    corridor_w: f64,
    actor_radius_m: f64,
    n_frames: usize,
    fps_num: u32,
    fps_den: u32,
    factors: SceneFactors,
) -> Result<PlannedClip, WorldModelError> {
    let f_hz = f64::from(fps_num) / f64::from(fps_den);
    let x_cross = v * ttc_s;
    let (y0, vy, kind) = if u_actor == 0.0 {
        (0.0, 0.0, "car")
    } else {
        (
            corridor_w + actor_radius_m + u_actor * ttc_s,
            -u_actor,
            "pedestrian",
        )
    };
    if !(x_cross.is_finite() && y0.is_finite() && vy.is_finite()) {
        return Err(invalid_arg(
            "hazard",
            &format!("clip `{clip_id}` hazard placement overflowed f64"),
        ));
    }
    let mut frames = Vec::with_capacity(n_frames);
    for k in 0..n_frames {
        let t_s = (k as f64) / f_hz;
        let s_k = exact_arc_length(v, k, fps_num, fps_den);
        let actor_y = y0 + vy * t_s;
        let remaining_ttc = (ttc_s - t_s).max(0.0);
        if !(t_s.is_finite() && s_k.is_finite() && actor_y.is_finite() && remaining_ttc.is_finite())
        {
            return Err(invalid_arg(
                "hazard",
                &format!("clip `{clip_id}` frame {k} kinematics overflowed f64"),
            ));
        }
        let actor = ActorPose {
            actor_id: "hazard_actor_0".to_owned(),
            kind: kind.to_owned(),
            x_m: x_cross,
            y_m: actor_y,
            vx_mps: 0.0,
            vy_mps: vy,
            radius_m: actor_radius_m,
        };
        frames.push(PlannedFrameLabel {
            frame_index: k,
            t_s,
            timestamp_ms: frame_timestamp_ms(k, fps_num, fps_den),
            arc_length_m: s_k,
            x_m: s_k,
            y_m: 0.0,
            yaw_rad: 0.0,
            speed_mps: v,
            yaw_rate_rad_s: 0.0,
            curvature_inv_m: 0.0,
            ax_mps2: 0.0,
            ay_mps2: 0.0,
            ttc_s: Some(remaining_ttc),
            actors: vec![actor],
        });
    }
    Ok(PlannedClip {
        clip_id: clip_id.to_owned(),
        family: "hazard".to_owned(),
        turn_radius_m: None,
        stop_distance_m: None,
        stop_time_s: None,
        factors,
        frames,
    })
}

fn image_max_normalized_radius(width: usize, height: usize) -> f64 {
    let cx = 0.5 * (width.saturating_sub(1) as f64);
    let cy = 0.5 * (height.saturating_sub(1) as f64);
    let scale = 0.5 * (width.max(height).max(1) as f64);
    (cx / scale).hypot(cy / scale).max(1.0)
}

fn apply_radial_distortion_bilinear(
    src_rgb: &[f64],
    width: usize,
    height: usize,
    k1: f64,
    k2: f64,
    r_corner: f64,
) -> Result<Vec<f64>, WorldModelError> {
    validate_brown_conrady_monotone(k1, k2, r_corner)?;
    let cx = 0.5 * (width.saturating_sub(1) as f64);
    let cy = 0.5 * (height.saturating_sub(1) as f64);
    let scale = 0.5 * (width.max(height).max(1) as f64);
    let d_max = brown_conrady_forward(r_corner, k1, k2);
    let mut dst = vec![0.0_f64; width * height * 3];

    for iy in 0..height {
        let yn = (iy as f64 - cy) / scale;
        for ix in 0..width {
            let xn = (ix as f64 - cx) / scale;
            let r_d = xn.hypot(yn);
            let (sx, sy) = if r_d == 0.0 {
                (cx, cy)
            } else {
                let r_d_clamped = r_d.min(d_max);
                let r_u = brown_conrady_inverse_unchecked(r_d_clamped, k1, k2, r_corner, d_max)?;
                let ratio = r_u / r_d;
                (cx + (xn * ratio) * scale, cy + (yn * ratio) * scale)
            };
            let clamped_x = sx.clamp(0.0, width.saturating_sub(1) as f64);
            let clamped_y = sy.clamp(0.0, height.saturating_sub(1) as f64);
            let x0 = clamped_x.floor() as usize;
            let y0 = clamped_y.floor() as usize;
            let x1 = (x0 + 1).min(width - 1);
            let y1 = (y0 + 1).min(height - 1);
            let tx = clamped_x - x0 as f64;
            let ty = clamped_y - y0 as f64;

            let i00 = (y0 * width + x0) * 3;
            let i10 = (y0 * width + x1) * 3;
            let i01 = (y1 * width + x0) * 3;
            let i11 = (y1 * width + x1) * 3;
            let out_i = (iy * width + ix) * 3;
            for c in 0..3 {
                let top = src_rgb[i00 + c] * (1.0 - tx) + src_rgb[i10 + c] * tx;
                let bot = src_rgb[i01 + c] * (1.0 - tx) + src_rgb[i11 + c] * tx;
                dst[out_i + c] = top * (1.0 - ty) + bot * ty;
            }
        }
    }
    Ok(dst)
}

/// Deterministic BLAKE3-keyed Gaussian PRNG keyed by `BLAKE3(seed || clip_id || k)`.
struct KeyedGaussianRng {
    state: u64,
    spare: Option<f64>,
}

impl KeyedGaussianRng {
    fn new(seed: u64, clip_id: &str, frame_index: usize) -> Self {
        let mut msg = Vec::with_capacity(8 + clip_id.len() + 1 + 8);
        msg.extend_from_slice(&seed.to_le_bytes());
        msg.extend_from_slice(clip_id.as_bytes());
        msg.push(0);
        msg.extend_from_slice(&(frame_index as u64).to_le_bytes());
        let key = domain_hash("frob.wm.renderset.noise/1", &msg);
        let kb = key.as_bytes();
        let mut s = u64::from_le_bytes(kb[0..8].try_into().expect("8 bytes"));
        s ^= u64::from_le_bytes(kb[8..16].try_into().expect("8 bytes")).rotate_left(17);
        s ^= u64::from_le_bytes(kb[16..24].try_into().expect("8 bytes")).rotate_left(33);
        s ^= u64::from_le_bytes(kb[24..32].try_into().expect("8 bytes")).rotate_left(49);
        Self {
            state: s,
            spare: None,
        }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn next_open01(&mut self) -> f64 {
        // Map 53 random bits into (0, 1) strictly excluding 0.0 so ln(u1) is always finite.
        let top53 = self.next_u64() >> 11;
        ((top53 as f64) + 0.5) / ((1u64 << 53) as f64)
    }

    fn next_standard_normal(&mut self) -> f64 {
        if let Some(z) = self.spare.take() {
            return z;
        }
        let u1 = self.next_open01();
        let u2 = self.next_open01();
        let r = (-2.0 * u1.ln()).sqrt();
        let theta = std::f64::consts::TAU * u2;
        self.spare = Some(r * theta.sin());
        r * theta.cos()
    }
}

fn validate_safe_clip_id(clip_id: &str) -> Result<(), WorldModelError> {
    if clip_id.is_empty()
        || clip_id == "."
        || clip_id.contains("..")
        || clip_id.contains('/')
        || clip_id.contains('\\')
        || clip_id
            .bytes()
            .any(|b| !(b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.')))
    {
        return Err(invalid_arg(
            "clip_id",
            &format!("unsafe clip_id `{clip_id}`"),
        ));
    }
    Ok(())
}

fn validate_safe_rel_path(rel: &str) -> Result<(), WorldModelError> {
    if rel.is_empty() || rel.starts_with('/') || rel.starts_with('\\') || rel.contains('\\') {
        return Err(invalid_arg(
            "frames",
            &format!("unsafe relative path `{rel}`"),
        ));
    }
    for comp in Path::new(rel).components() {
        if !matches!(comp, std::path::Component::Normal(_)) {
            return Err(invalid_arg("frames", &format!("path traversal in `{rel}`")));
        }
    }
    Ok(())
}

fn read_bounded_regular_under_dir(
    root: &Path,
    rel: &str,
    cap: usize,
    field: &str,
) -> Result<Vec<u8>, WorldModelError> {
    validate_safe_rel_path(rel)?;
    let comps: Vec<_> = Path::new(rel).components().collect();
    if comps.is_empty() {
        return Err(invalid_arg(field, &format!("unsafe relative path `{rel}`")));
    }
    let mut cur = root.to_path_buf();
    for (idx, comp) in comps.iter().enumerate() {
        cur.push(comp);
        if idx + 1 < comps.len() {
            let meta = fs::symlink_metadata(&cur).map_err(|e| WorldModelError::Io {
                context: format!("stat {field} dir {}", cur.display()),
                detail: e.to_string(),
            })?;
            if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                return Err(invalid_arg(
                    field,
                    &format!(
                        "`{}` must be a regular non-symlink directory",
                        cur.display()
                    ),
                ));
            }
        }
    }
    read_bounded_regular(&cur, cap, field)
}

fn read_bounded_regular(path: &Path, cap: usize, field: &str) -> Result<Vec<u8>, WorldModelError> {
    let meta = fs::symlink_metadata(path).map_err(|e| WorldModelError::Io {
        context: format!("stat {field} {}", path.display()),
        detail: e.to_string(),
    })?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err(invalid_arg(
            field,
            &format!("`{}` must be a regular non-symlink file", path.display()),
        ));
    }
    if meta.len() > cap as u64 {
        return Err(invalid_arg(
            field,
            &format!("`{}` exceeds {cap} byte cap", path.display()),
        ));
    }
    let file = fs::File::open(path).map_err(|e| WorldModelError::Io {
        context: format!("open {field} {}", path.display()),
        detail: e.to_string(),
    })?;
    let mut out = Vec::with_capacity(meta.len() as usize);
    file.take(cap as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|e| WorldModelError::Io {
            context: format!("read {field} {}", path.display()),
            detail: e.to_string(),
        })?;
    if out.len() > cap {
        return Err(invalid_arg(
            field,
            &format!("`{}` grew past {cap} byte cap", path.display()),
        ));
    }
    Ok(out)
}

fn ensure_dir_no_symlink(dir: &Path, context: &str) -> Result<(), WorldModelError> {
    if let Ok(meta) = fs::symlink_metadata(dir)
        && (meta.file_type().is_symlink() || !meta.file_type().is_dir())
    {
        return Err(WorldModelError::Io {
            context: context.to_owned(),
            detail: format!("refusing symlink or non-directory `{}`", dir.display()),
        });
    }
    fs::create_dir_all(dir).map_err(|e| WorldModelError::Io {
        context: context.to_owned(),
        detail: e.to_string(),
    })
}

fn write_regular_no_symlink(
    path: &Path,
    bytes: &[u8],
    context: &str,
) -> Result<(), WorldModelError> {
    if let Ok(meta) = fs::symlink_metadata(path)
        && (meta.file_type().is_symlink() || !meta.file_type().is_file())
    {
        return Err(WorldModelError::Io {
            context: context.to_owned(),
            detail: format!(
                "refusing to overwrite symlink or non-regular path `{}`",
                path.display()
            ),
        });
    }
    fs::write(path, bytes).map_err(|e| WorldModelError::Io {
        context: context.to_owned(),
        detail: e.to_string(),
    })
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn fmt_f64_json(v: f64) -> String {
    if !v.is_finite() {
        return "null".to_owned();
    }
    let clean = if v == 0.0 { 0.0 } else { v };
    format!("{clean:.12}")
}

fn fmt_opt_f64_json(v: Option<f64>) -> String {
    match v {
        Some(x) => fmt_f64_json(x),
        None => "null".to_owned(),
    }
}

fn fmt_u64_json(v: u64) -> String {
    if v <= INT53_MAX as u64 {
        v.to_string()
    } else {
        format!("\"{v}\"")
    }
}

fn encode_plan_json(
    seed: u64,
    camera: &RenderCameraConfig,
    clips: &[PlannedClip],
    infeasible: &[InfeasibleCombination],
    pairs: &[MinimalPair],
    total_frames: usize,
) -> String {
    let mut s = String::with_capacity(1024 + clips.len() * 256);
    s.push_str("{\"schema\":\"frob.wm.renderset.plan/1\"");
    s.push_str(&format!(",\"seed\":{}", fmt_u64_json(seed)));
    s.push_str(&format!(",\"total_frames\":{total_frames}"));
    s.push_str(&format!(
        ",\"camera\":{{\"wheelbase_m\":{},\"ego_width_m\":{},\"corridor_margin_m\":{},\"fov_deg\":{},\"mount_pose_m\":[{},{},{}],\"width\":{},\"height\":{},\"fps_num\":{},\"fps_den\":{},\"num_frames\":{},\"frame_stride\":{}}}",
        fmt_f64_json(camera.wheelbase_m),
        fmt_f64_json(camera.ego_width_m),
        fmt_f64_json(camera.corridor_margin_m),
        fmt_f64_json(camera.fov_deg),
        fmt_f64_json(camera.mount_pose_m[0]),
        fmt_f64_json(camera.mount_pose_m[1]),
        fmt_f64_json(camera.mount_pose_m[2]),
        camera.width,
        camera.height,
        camera.fps_num,
        camera.fps_den,
        camera.num_frames,
        camera.frame_stride,
    ));
    s.push_str(",\"clips\":[");
    for (ci, clip) in clips.iter().enumerate() {
        if ci > 0 {
            s.push(',');
        }
        s.push_str(&format!(
            "{{\"clip_id\":{},\"family\":{},\"turn_radius_m\":{},\"stop_distance_m\":{},\"stop_time_s\":{},\"factors\":{{\"speed_scale\":{},\"brake_ax\":{},\"ttc\":{},\"sun_elevation\":{},\"fog_density\":{},\"surface_look\":{},\"actor_skin\":{}}},\"frames\":[",
            json_escape(&clip.clip_id),
            json_escape(&clip.family),
            fmt_opt_f64_json(clip.turn_radius_m),
            fmt_opt_f64_json(clip.stop_distance_m),
            fmt_opt_f64_json(clip.stop_time_s),
            fmt_f64_json(clip.factors.speed_scale),
            fmt_opt_f64_json(clip.factors.brake_ax),
            fmt_opt_f64_json(clip.factors.ttc),
            fmt_f64_json(clip.factors.sun_elevation),
            fmt_f64_json(clip.factors.fog_density),
            json_escape(&clip.factors.surface_look),
            json_escape(&clip.factors.actor_skin),
        ));
        for (fi, fr) in clip.frames.iter().enumerate() {
            if fi > 0 {
                s.push(',');
            }
            s.push_str(&format!(
                "{{\"frame_index\":{},\"t_s\":{},\"timestamp_ms\":{},\"arc_length_m\":{},\"x_m\":{},\"y_m\":{},\"yaw_rad\":{},\"speed_mps\":{},\"yaw_rate_rad_s\":{},\"curvature_inv_m\":{},\"ax_mps2\":{},\"ay_mps2\":{},\"ttc_s\":{},\"actors\":[",
                fr.frame_index,
                fmt_f64_json(fr.t_s),
                fmt_u64_json(fr.timestamp_ms),
                fmt_f64_json(fr.arc_length_m),
                fmt_f64_json(fr.x_m),
                fmt_f64_json(fr.y_m),
                fmt_f64_json(fr.yaw_rad),
                fmt_f64_json(fr.speed_mps),
                fmt_f64_json(fr.yaw_rate_rad_s),
                fmt_f64_json(fr.curvature_inv_m),
                fmt_f64_json(fr.ax_mps2),
                fmt_f64_json(fr.ay_mps2),
                fmt_opt_f64_json(fr.ttc_s),
            ));
            for (ai, a) in fr.actors.iter().enumerate() {
                if ai > 0 {
                    s.push(',');
                }
                s.push_str(&format!(
                    "{{\"actor_id\":{},\"kind\":{},\"x_m\":{},\"y_m\":{},\"vx_mps\":{},\"vy_mps\":{},\"radius_m\":{}}}",
                    json_escape(&a.actor_id),
                    json_escape(&a.kind),
                    fmt_f64_json(a.x_m),
                    fmt_f64_json(a.y_m),
                    fmt_f64_json(a.vx_mps),
                    fmt_f64_json(a.vy_mps),
                    fmt_f64_json(a.radius_m),
                ));
            }
            s.push_str("]}");
        }
        s.push_str("]}");
    }
    s.push_str("],\"infeasible\":[");
    for (ii, inf) in infeasible.iter().enumerate() {
        if ii > 0 {
            s.push(',');
        }
        s.push_str(&format!(
            "{{\"family\":{},\"speed_mps\":{},\"steer_deg\":{},\"lateral_accel_mps2\":{},\"limit_mps2\":{},\"reason\":{}}}",
            json_escape(&inf.family),
            fmt_f64_json(inf.speed_mps),
            fmt_f64_json(inf.steer_deg),
            fmt_f64_json(inf.lateral_accel_mps2),
            fmt_f64_json(inf.limit_mps2),
            json_escape(&inf.reason),
        ));
    }
    s.push_str("],\"pairs\":[");
    for (pi, p) in pairs.iter().enumerate() {
        if pi > 0 {
            s.push(',');
        }
        s.push_str(&format!(
            "{{\"pair_id\":{},\"kind\":{},\"base_clip_id\":{},\"variant_clip_id\":{},\"changed_field\":{}}}",
            json_escape(&p.pair_id),
            json_escape(p.kind.as_str()),
            json_escape(&p.base_clip_id),
            json_escape(&p.variant_clip_id),
            json_escape(&p.changed_field),
        ));
    }
    s.push_str("]}");
    s
}

fn encode_imported_manifest_json(
    record: &RenderSetRecord,
    plan_digest_hex: &str,
    assets: &[RenderAssetLicence],
    degrade: &DegradeConfig,
    repro: &ReproducibilityRecord,
    mark: &WmMark,
    clip_npy_paths: &BTreeMap<String, PathBuf>,
) -> String {
    let mut s = String::with_capacity(1024 + record.frames.len() * 128);
    s.push_str("{\"schema\":\"frob.wm.renderset/1\"");
    s.push_str(",\"dataset_scope\":\"synthetic\"");
    s.push_str(",\"is_data_not_observation\":true");
    s.push_str(",\"execution_authorized\":false");
    s.push_str(",\"hardware_safety_signoff\":false");
    s.push_str(",\"sim_to_real_certified\":false");
    s.push_str(&format!(
        ",\"plan_digest_hex\":{}",
        json_escape(plan_digest_hex)
    ));
    s.push_str(&format!(
        ",\"plan_frame_count\":{}",
        record.plan_frame_count
    ));
    s.push_str(&format!(
        ",\"declared_set_digest_hex\":{}",
        json_escape(&record.declared_set_digest_hex)
    ));
    s.push_str(&format!(
        ",\"identity\":{{\"browser\":{},\"gpu_vendor\":{},\"shader_hash\":{},\"seed\":{},\"same_host\":{}}}",
        json_escape(&record.identity.browser),
        json_escape(&record.identity.gpu_vendor),
        json_escape(&record.identity.shader_hash),
        fmt_u64_json(record.identity.seed),
        record.identity.same_host,
    ));
    s.push_str(&format!(
        ",\"degrade\":{{\"subframes\":{},\"k1\":{},\"k2\":{},\"noise_shot_std\":{},\"noise_read_std\":{}}}",
        degrade.subframes,
        fmt_f64_json(degrade.k1),
        fmt_f64_json(degrade.k2),
        fmt_f64_json(degrade.noise_shot_std),
        fmt_f64_json(degrade.noise_read_std),
    ));
    let cross = match repro.bytes_reproducible_cross_platform {
        Some(true) => "true",
        Some(false) => "false",
        None => "null",
    };
    s.push_str(&format!(
        ",\"reproducibility\":{{\"bytes_reproducible_same_host\":{},\"bytes_reproducible_cross_platform\":{cross},\"pose_identity_bytes\":{},\"browser\":{},\"platform\":{},\"route\":{},\"f3d_revision\":{}}}",
        repro.bytes_reproducible_same_host,
        repro.pose_identity_bytes,
        json_escape(&repro.browser),
        json_escape(&repro.platform),
        json_escape(&repro.route),
        json_escape(&repro.f3d_revision),
    ));
    let licences: BTreeSet<&str> = mark.licences.iter().map(String::as_str).collect();
    s.push_str(",\"joined_licences\":[");
    for (i, lic) in licences.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        s.push_str(&json_escape(lic));
    }
    s.push_str("],\"assets\":[");
    for (i, a) in assets.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        s.push_str(&format!(
            "{{\"asset_id\":{},\"licence_id\":{},\"licence_admitted\":{}}}",
            json_escape(&a.asset_id),
            json_escape(&a.licence_id),
            a.licence_admitted,
        ));
    }
    s.push_str("],\"clip_files\":{");
    for (i, cid) in clip_npy_paths.keys().enumerate() {
        if i > 0 {
            s.push(',');
        }
        s.push_str(&format!(
            "{}:{}",
            json_escape(cid),
            json_escape(&format!("clips/{cid}.npy"))
        ));
    }
    s.push('}');
    if let Some((a, b)) = &record.pair_base_digests {
        s.push_str(&format!(
            ",\"pair_base_digests\":[{},{}]",
            json_escape(a),
            json_escape(b)
        ));
    }
    s.push_str(",\"frames\":[");
    for (i, fr) in record.frames.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        s.push_str(&format!(
            "{{\"frame_index\":{},\"timestamp_ms\":{},\"frame_digest_hex\":{}}}",
            fr.frame_index,
            fmt_u64_json(fr.timestamp_ms),
            json_escape(&fr.frame_digest_hex),
        ));
    }
    s.push_str("]}");
    s
}

fn parse_plan_json(bytes: &[u8]) -> Result<RenderSetPlan, WorldModelError> {
    let admitted =
        admit(bytes, &Limits::default()).map_err(|e| WorldModelError::ManifestCorrupt {
            detail: format!("malformed plan.json: {e}"),
        })?;
    let root = admitted.value();
    let schema = root.get("schema").and_then(|v| v.as_str()).ok_or_else(|| {
        WorldModelError::ManifestCorrupt {
            detail: "plan.json missing `schema`".to_owned(),
        }
    })?;
    if schema != "frob.wm.renderset.plan/1" {
        return Err(WorldModelError::ManifestCorrupt {
            detail: format!("unexpected plan schema `{schema}`"),
        });
    }
    let seed = json_req_u64(root, "seed")?;
    let declared_total_frames = match root.get("total_frames") {
        None => None,
        Some(v) if v.is_null() => None,
        Some(v) => Some(json_val_usize(v, "plan.total_frames")?),
    };
    let cam_node = root
        .get("camera")
        .ok_or_else(|| WorldModelError::ManifestCorrupt {
            detail: "plan.json missing `camera`".to_owned(),
        })?;
    let camera = parse_camera_node(cam_node)?;

    let clips_arr = root
        .get("clips")
        .and_then(|v| v.as_array())
        .ok_or_else(|| WorldModelError::ManifestCorrupt {
            detail: "plan.json missing `clips` array".to_owned(),
        })?;
    let mut clips = Vec::with_capacity(clips_arr.len());
    let mut clip_ids: BTreeSet<String> = BTreeSet::new();
    let mut total_frames = 0usize;
    for c in clips_arr {
        let clip_id = c
            .get("clip_id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| WorldModelError::ManifestCorrupt {
                detail: "plan clip missing `clip_id`".to_owned(),
            })?
            .to_owned();
        validate_safe_clip_id(&clip_id)?;
        if !clip_ids.insert(clip_id.clone()) {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!("plan.json contains duplicate clip_id `{clip_id}`"),
            });
        }
        let family = match c.get("family") {
            None => "cruise".to_owned(),
            Some(v) if v.is_null() => "cruise".to_owned(),
            Some(v) => v
                .as_str()
                .ok_or_else(|| WorldModelError::ManifestCorrupt {
                    detail: format!("plan clip `{clip_id}` has non-string `family`"),
                })?
                .to_owned(),
        };
        let factors = match c.get("factors") {
            None => SceneFactors::default(),
            Some(v) if v.is_null() => SceneFactors::default(),
            Some(v) => {
                if v.as_object().is_none() {
                    return Err(WorldModelError::ManifestCorrupt {
                        detail: format!("plan clip `{clip_id}` `factors` must be an object"),
                    });
                }
                let def = SceneFactors::default();
                let surface_look = match v.get("surface_look") {
                    None => def.surface_look,
                    Some(s) if s.is_null() => def.surface_look,
                    Some(s) => s
                        .as_str()
                        .ok_or_else(|| WorldModelError::ManifestCorrupt {
                            detail: format!("plan clip `{clip_id}` non-string `surface_look`"),
                        })?
                        .to_owned(),
                };
                let actor_skin = match v.get("actor_skin") {
                    None => def.actor_skin,
                    Some(s) if s.is_null() => def.actor_skin,
                    Some(s) => s
                        .as_str()
                        .ok_or_else(|| WorldModelError::ManifestCorrupt {
                            detail: format!("plan clip `{clip_id}` non-string `actor_skin`"),
                        })?
                        .to_owned(),
                };
                SceneFactors {
                    speed_scale: json_opt_f64(v, "speed_scale", def.speed_scale)?,
                    brake_ax: json_nullable_f64(v, "brake_ax")?,
                    ttc: json_nullable_f64(v, "ttc")?,
                    sun_elevation: json_opt_f64(v, "sun_elevation", def.sun_elevation)?,
                    fog_density: json_opt_f64(v, "fog_density", def.fog_density)?,
                    surface_look,
                    actor_skin,
                }
            }
        };
        let f_arr = c.get("frames").and_then(|v| v.as_array()).ok_or_else(|| {
            WorldModelError::ManifestCorrupt {
                detail: format!("plan clip `{clip_id}` missing `frames`"),
            }
        })?;
        if f_arr.is_empty() {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!("plan clip `{clip_id}` has empty `frames`"),
            });
        }
        let mut frames = Vec::with_capacity(f_arr.len());
        let mut prev_ts: Option<u64> = None;
        for (expected_idx, fr) in f_arr.iter().enumerate() {
            let frame_index = json_req_usize(fr, "frame_index")?;
            if frame_index != expected_idx {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: format!(
                        "plan clip `{clip_id}` frame_index {frame_index} != expected {expected_idx}"
                    ),
                });
            }
            let timestamp_ms = json_req_u64(fr, "timestamp_ms")?;
            if let Some(prev) = prev_ts
                && timestamp_ms <= prev
            {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: format!(
                        "plan clip `{clip_id}` frame {expected_idx} timestamp_ms {timestamp_ms} <= prev {prev}"
                    ),
                });
            }
            prev_ts = Some(timestamp_ms);
            let t_s = json_opt_f64(fr, "t_s", 0.0)?;
            let mut actors = Vec::new();
            if let Some(a_node) = fr.get("actors").filter(|n| !n.is_null()) {
                let a_arr = a_node
                    .as_array()
                    .ok_or_else(|| WorldModelError::ManifestCorrupt {
                        detail: format!(
                            "plan clip `{clip_id}` frame {expected_idx} `actors` must be array"
                        ),
                    })?;
                for a in a_arr {
                    let actor_id = a
                        .get("actor_id")
                        .and_then(|v| v.as_str())
                        .ok_or_else(|| WorldModelError::ManifestCorrupt {
                            detail: format!("plan clip `{clip_id}` actor missing `actor_id`"),
                        })?
                        .to_owned();
                    let kind = a
                        .get("kind")
                        .and_then(|v| v.as_str())
                        .ok_or_else(|| WorldModelError::ManifestCorrupt {
                            detail: format!("plan clip `{clip_id}` actor missing `kind`"),
                        })?
                        .to_owned();
                    actors.push(ActorPose {
                        actor_id,
                        kind,
                        x_m: json_opt_f64(a, "x_m", 0.0)?,
                        y_m: json_opt_f64(a, "y_m", 0.0)?,
                        vx_mps: json_opt_f64(a, "vx_mps", 0.0)?,
                        vy_mps: json_opt_f64(a, "vy_mps", 0.0)?,
                        radius_m: json_opt_f64(a, "radius_m", 0.0)?,
                    });
                }
            }
            frames.push(PlannedFrameLabel {
                frame_index,
                t_s,
                timestamp_ms,
                arc_length_m: json_opt_f64(fr, "arc_length_m", 0.0)?,
                x_m: json_opt_f64(fr, "x_m", 0.0)?,
                y_m: json_opt_f64(fr, "y_m", 0.0)?,
                yaw_rad: json_opt_f64(fr, "yaw_rad", 0.0)?,
                speed_mps: json_opt_f64(fr, "speed_mps", 0.0)?,
                yaw_rate_rad_s: json_opt_f64(fr, "yaw_rate_rad_s", 0.0)?,
                curvature_inv_m: json_opt_f64(fr, "curvature_inv_m", 0.0)?,
                ax_mps2: json_opt_f64(fr, "ax_mps2", 0.0)?,
                ay_mps2: json_opt_f64(fr, "ay_mps2", 0.0)?,
                ttc_s: json_nullable_f64(fr, "ttc_s")?,
                actors,
            });
        }
        total_frames = total_frames.checked_add(frames.len()).ok_or_else(|| {
            WorldModelError::ManifestCorrupt {
                detail: "plan.json total_frames overflowed usize".to_owned(),
            }
        })?;
        clips.push(PlannedClip {
            clip_id,
            family,
            turn_radius_m: json_nullable_f64(c, "turn_radius_m")?,
            stop_distance_m: json_nullable_f64(c, "stop_distance_m")?,
            stop_time_s: json_nullable_f64(c, "stop_time_s")?,
            factors,
            frames,
        });
    }
    if total_frames == 0 || total_frames > MAX_PLAN_FRAMES {
        return Err(WorldModelError::ManifestCorrupt {
            detail: format!("plan.json total_frames {total_frames} outside 1..={MAX_PLAN_FRAMES}"),
        });
    }
    if let Some(decl) = declared_total_frames
        && decl != total_frames
    {
        return Err(WorldModelError::ManifestCorrupt {
            detail: format!(
                "plan.json declared total_frames={decl} does not match summed frames={total_frames}"
            ),
        });
    }

    let mut infeasible = Vec::new();
    if let Some(inf_node) = root.get("infeasible").filter(|n| !n.is_null()) {
        let inf_arr = inf_node
            .as_array()
            .ok_or_else(|| WorldModelError::ManifestCorrupt {
                detail: "plan.json `infeasible` must be an array".to_owned(),
            })?;
        for item in inf_arr {
            infeasible.push(InfeasibleCombination {
                family: item
                    .get("family")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| WorldModelError::ManifestCorrupt {
                        detail: "plan.json infeasible entry missing `family`".to_owned(),
                    })?
                    .to_owned(),
                speed_mps: json_opt_f64(item, "speed_mps", 0.0)?,
                steer_deg: json_opt_f64(item, "steer_deg", 0.0)?,
                lateral_accel_mps2: json_opt_f64(item, "lateral_accel_mps2", 0.0)?,
                limit_mps2: json_opt_f64(item, "limit_mps2", 0.0)?,
                reason: item
                    .get("reason")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| WorldModelError::ManifestCorrupt {
                        detail: "plan.json infeasible entry missing `reason`".to_owned(),
                    })?
                    .to_owned(),
            });
        }
    }

    let mut pairs = Vec::new();
    if let Some(p_node) = root.get("pairs").filter(|n| !n.is_null()) {
        let p_arr = p_node
            .as_array()
            .ok_or_else(|| WorldModelError::ManifestCorrupt {
                detail: "plan.json `pairs` must be an array".to_owned(),
            })?;
        for item in p_arr {
            let pair_id = item
                .get("pair_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| WorldModelError::ManifestCorrupt {
                    detail: "plan.json pair entry missing `pair_id`".to_owned(),
                })?
                .to_owned();
            let kind_str = item.get("kind").and_then(|v| v.as_str()).ok_or_else(|| {
                WorldModelError::ManifestCorrupt {
                    detail: format!("plan.json pair `{pair_id}` missing `kind`"),
                }
            })?;
            let kind = match kind_str {
                "physics" => PairKind::Physics,
                "nuisance" => PairKind::Nuisance,
                other => {
                    return Err(WorldModelError::ManifestCorrupt {
                        detail: format!("plan.json pair `{pair_id}` has unknown kind `{other}`"),
                    });
                }
            };
            let base_clip_id = item
                .get("base_clip_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| WorldModelError::ManifestCorrupt {
                    detail: format!("plan.json pair `{pair_id}` missing `base_clip_id`"),
                })?
                .to_owned();
            let variant_clip_id = item
                .get("variant_clip_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| WorldModelError::ManifestCorrupt {
                    detail: format!("plan.json pair `{pair_id}` missing `variant_clip_id`"),
                })?
                .to_owned();
            if !clip_ids.contains(&base_clip_id) || !clip_ids.contains(&variant_clip_id) {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: format!(
                        "plan.json pair `{pair_id}` references unknown clip (`{base_clip_id}` -> `{variant_clip_id}`)"
                    ),
                });
            }
            let changed_field = item
                .get("changed_field")
                .and_then(|v| v.as_str())
                .ok_or_else(|| WorldModelError::ManifestCorrupt {
                    detail: format!("plan.json pair `{pair_id}` missing `changed_field`"),
                })?
                .to_owned();
            pairs.push(MinimalPair {
                pair_id,
                kind,
                base_clip_id,
                variant_clip_id,
                changed_field,
            });
        }
    }

    let plan_json =
        String::from_utf8(bytes.to_vec()).map_err(|e| WorldModelError::ManifestCorrupt {
            detail: format!("plan.json non-utf8: {e}"),
        })?;
    let plan_digest_hex = domain_hash_hex("frob.wm.renderset.plan/1", plan_json.as_bytes());
    Ok(RenderSetPlan {
        schema: "frob.wm.renderset.plan/1".to_owned(),
        seed,
        camera,
        clips,
        infeasible,
        pairs,
        total_frames,
        plan_json,
        plan_digest_hex,
    })
}

fn parse_camera_json(bytes: &[u8]) -> Result<RenderCameraConfig, WorldModelError> {
    let admitted = admit(bytes, &Limits::default())
        .map_err(|e| invalid_arg("camera", &format!("invalid JSON: {e}")))?;
    validate_json_opt_schema(
        admitted.value(),
        "frob.wm.renderset.camera/1",
        "camera.schema",
    )?;
    parse_camera_node(admitted.value())
}

fn parse_camera_node(node: &Json<'_>) -> Result<RenderCameraConfig, WorldModelError> {
    let mount_pose_m = match node.get("mount_pose_m") {
        None => [1.20, 0.0, 1.35],
        Some(n) if n.is_null() => [1.20, 0.0, 1.35],
        Some(n) => {
            let v = json_f64_vec(n, "camera.mount_pose_m")?;
            if v.len() != 3 {
                return Err(invalid_arg("camera.mount_pose_m", "expected 3 coordinates"));
            }
            [v[0], v[1], v[2]]
        }
    };
    let cfg = RenderCameraConfig {
        wheelbase_m: json_opt_f64(node, "wheelbase_m", 2.70)?,
        ego_width_m: json_opt_f64(node, "ego_width_m", 1.85)?,
        corridor_margin_m: json_opt_f64(node, "corridor_margin_m", 0.25)?,
        fov_deg: json_opt_f64(node, "fov_deg", 70.0)?,
        mount_pose_m,
        width: json_req_u32(node, "width")?,
        height: json_req_u32(node, "height")?,
        fps_num: json_req_u32(node, "fps_num")?,
        fps_den: match node.get("fps_den") {
            None => 1,
            Some(v) if v.is_null() => 1,
            Some(v) => json_val_u32(v, "fps_den")?,
        },
        num_frames: json_req_usize(node, "num_frames")?,
        frame_stride: match node.get("frame_stride") {
            None => 1,
            Some(v) if v.is_null() => 1,
            Some(v) => json_val_usize(v, "frame_stride")?,
        },
    };
    cfg.validate()?;
    Ok(cfg)
}

fn parse_families_json(bytes: &[u8]) -> Result<RenderFamiliesConfig, WorldModelError> {
    let admitted = admit(bytes, &Limits::default())
        .map_err(|e| invalid_arg("families", &format!("invalid JSON: {e}")))?;
    let root = admitted.value();
    validate_json_opt_schema(root, "frob.wm.renderset.families/1", "families.schema")?;
    let cfg = RenderFamiliesConfig {
        frames_per_clip: match root.get("frames_per_clip") {
            None => 16,
            Some(v) if v.is_null() => 16,
            Some(v) => json_val_usize(v, "frames_per_clip")?,
        },
        cruise_speeds_mps: json_opt_f64_vec(root, "cruise_speeds_mps")?,
        turn_speeds_mps: json_opt_f64_vec(root, "turn_speeds_mps")?,
        turn_steer_deg: json_opt_f64_vec(root, "turn_steer_deg")?,
        brake_v0_mps: json_opt_f64_vec(root, "brake_v0_mps")?,
        brake_ax_mps2: json_opt_f64_vec(root, "brake_ax_mps2")?,
        hazard_speeds_mps: json_opt_f64_vec(root, "hazard_speeds_mps")?,
        hazard_ttcs_s: json_opt_f64_vec(root, "hazard_ttcs_s")?,
        hazard_actor_speeds_mps: match root.get("hazard_actor_speeds_mps") {
            None => vec![0.0],
            Some(v) if v.is_null() => vec![0.0],
            Some(v) => json_f64_vec(v, "hazard_actor_speeds_mps")?,
        },
        hazard_actor_radius_m: json_opt_f64(root, "hazard_actor_radius_m", 0.5)?,
        static_speeds_mps: json_opt_f64_vec(root, "static_speeds_mps")?,
    };
    cfg.validate()?;
    Ok(cfg)
}

fn parse_degrade_json(bytes: &[u8]) -> Result<DegradeConfig, WorldModelError> {
    let admitted = admit(bytes, &Limits::default())
        .map_err(|e| invalid_arg("degrade", &format!("invalid JSON: {e}")))?;
    let root = admitted.value();
    validate_json_opt_schema(root, "frob.wm.renderset.degrade/1", "degrade.schema")?;
    Ok(DegradeConfig {
        subframes: match root.get("subframes") {
            None => 1,
            Some(v) if v.is_null() => 1,
            Some(v) => json_val_usize(v, "degrade.subframes")?,
        },
        k1: json_opt_f64(root, "k1", 0.0)?,
        k2: json_opt_f64(root, "k2", 0.0)?,
        noise_shot_std: json_opt_f64(root, "noise_shot_std", 0.0)?,
        noise_read_std: json_opt_f64(root, "noise_read_std", 0.0)?,
    })
}

fn validate_toml_opt_schema(
    f: &mut Fields,
    expected: &str,
    field: &str,
) -> Result<(), WorldModelError> {
    if let Some(sp) = f.take("schema") {
        let TomlValue::Str(s) = sp.value else {
            return Err(f.fail(invalid_arg(field, "schema must be a string")));
        };
        if s != expected {
            return Err(f.fail(invalid_arg(
                field,
                &format!("expected schema `{expected}`, got `{s}`"),
            )));
        }
    }
    Ok(())
}

fn validate_json_opt_schema(
    node: &Json<'_>,
    expected: &str,
    field: &str,
) -> Result<(), WorldModelError> {
    if let Some(v) = node.get("schema").filter(|n| !n.is_null()) {
        let s = v
            .as_str()
            .ok_or_else(|| invalid_arg(field, "schema must be a string"))?;
        if s != expected {
            return Err(invalid_arg(
                field,
                &format!("expected schema `{expected}`, got `{s}`"),
            ));
        }
    }
    Ok(())
}

fn json_val_u64(v: &Json<'_>, field: &str) -> Result<u64, WorldModelError> {
    if let Ok(i) = v.as_int53()
        && let Ok(u) = u64::try_from(i)
    {
        return Ok(u);
    }
    if let Ok(u) = v.as_u64str() {
        return Ok(u);
    }
    Err(invalid_arg(field, "expected non-negative integer"))
}

fn json_req_u64(node: &Json<'_>, field: &str) -> Result<u64, WorldModelError> {
    let v = node
        .get(field)
        .ok_or_else(|| invalid_arg(field, "missing integer field"))?;
    json_val_u64(v, field)
}

fn json_val_u32(v: &Json<'_>, field: &str) -> Result<u32, WorldModelError> {
    let u = json_val_u64(v, field)?;
    u32::try_from(u).map_err(|_| invalid_arg(field, "integer exceeds u32 range"))
}

fn json_req_u32(node: &Json<'_>, field: &str) -> Result<u32, WorldModelError> {
    let v = node
        .get(field)
        .ok_or_else(|| invalid_arg(field, "missing u32 field"))?;
    json_val_u32(v, field)
}

fn json_val_usize(v: &Json<'_>, field: &str) -> Result<usize, WorldModelError> {
    let u = json_val_u64(v, field)?;
    usize::try_from(u).map_err(|_| invalid_arg(field, "integer exceeds usize range"))
}

fn json_req_usize(node: &Json<'_>, field: &str) -> Result<usize, WorldModelError> {
    let v = node
        .get(field)
        .ok_or_else(|| invalid_arg(field, "missing usize field"))?;
    json_val_usize(v, field)
}

fn json_val_f64(v: &Json<'_>, field: &str) -> Result<f64, WorldModelError> {
    let (_, val) = v
        .as_f64_lexeme()
        .map_err(|_| invalid_arg(field, "expected finite number"))?;
    if !val.is_finite() {
        return Err(invalid_arg(field, "expected finite number"));
    }
    Ok(val)
}

fn json_opt_f64(node: &Json<'_>, field: &str, default: f64) -> Result<f64, WorldModelError> {
    match node.get(field) {
        None => Ok(default),
        Some(v) if v.is_null() => Ok(default),
        Some(v) => json_val_f64(v, field),
    }
}

fn json_nullable_f64(node: &Json<'_>, field: &str) -> Result<Option<f64>, WorldModelError> {
    match node.get(field) {
        None => Ok(None),
        Some(v) if v.is_null() => Ok(None),
        Some(v) => Ok(Some(json_val_f64(v, field)?)),
    }
}

fn json_f64_vec(node: &Json<'_>, field: &str) -> Result<Vec<f64>, WorldModelError> {
    let arr = node
        .as_array()
        .ok_or_else(|| invalid_arg(field, "expected number array"))?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        out.push(json_val_f64(item, field)?);
    }
    Ok(out)
}

fn json_opt_f64_vec(node: &Json<'_>, field: &str) -> Result<Vec<f64>, WorldModelError> {
    match node.get(field) {
        None => Ok(Vec::new()),
        Some(v) if v.is_null() => Ok(Vec::new()),
        Some(v) => json_f64_vec(v, field),
    }
}

fn toml_value_to_f64(v: TomlValue, field: &str) -> Result<f64, WorldModelError> {
    match v {
        TomlValue::Int(i) => Ok(i as f64),
        TomlValue::Str(s) => {
            let parsed = s
                .parse::<f64>()
                .map_err(|e| invalid_arg(field, &format!("invalid decimal `{s}`: {e}")))?;
            if !parsed.is_finite() {
                return Err(invalid_arg(field, &format!("non-finite decimal `{s}`")));
            }
            Ok(parsed)
        }
        other => Err(invalid_arg(
            field,
            &format!(
                "expected integer or decimal string, got {}",
                other.type_name()
            ),
        )),
    }
}

fn toml_value_f64_vec(v: TomlValue, field: &str) -> Result<Vec<f64>, WorldModelError> {
    let TomlValue::Array(items) = v else {
        return Err(invalid_arg(field, "expected array"));
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        out.push(toml_value_to_f64(item.value, field)?);
    }
    Ok(out)
}

fn toml_opt_f64(f: &mut Fields, key: &str, default: f64) -> Result<f64, WorldModelError> {
    match f.take(key) {
        None => Ok(default),
        Some(sp) => toml_value_to_f64(sp.value, key).map_err(|e| f.fail(e)),
    }
}

fn toml_opt_f64_vec(f: &mut Fields, key: &str) -> Result<Vec<f64>, WorldModelError> {
    match f.take(key) {
        None => Ok(Vec::new()),
        Some(sp) => toml_value_f64_vec(sp.value, key).map_err(|e| f.fail(e)),
    }
}

fn toml_req_u32(f: &mut Fields, key: &str) -> Result<u32, WorldModelError> {
    let raw = f
        .require_int(key)
        .map_err(|e| invalid_arg(key, &e.to_string()))?;
    u32::try_from(raw).map_err(|_| f.fail(invalid_arg(key, "must be a non-negative u32")))
}

fn toml_opt_u32(f: &mut Fields, key: &str, default: u32) -> Result<u32, WorldModelError> {
    match f.take(key) {
        None => Ok(default),
        Some(sp) => match sp.value {
            TomlValue::Int(i) => {
                u32::try_from(i).map_err(|_| f.fail(invalid_arg(key, "must be a non-negative u32")))
            }
            other => Err(f.fail(invalid_arg(
                key,
                &format!("expected integer, got {}", other.type_name()),
            ))),
        },
    }
}

fn toml_req_usize(f: &mut Fields, key: &str) -> Result<usize, WorldModelError> {
    let raw = f
        .require_int(key)
        .map_err(|e| invalid_arg(key, &e.to_string()))?;
    usize::try_from(raw).map_err(|_| f.fail(invalid_arg(key, "must be a non-negative usize")))
}

fn toml_opt_usize(f: &mut Fields, key: &str, default: usize) -> Result<usize, WorldModelError> {
    match f.take(key) {
        None => Ok(default),
        Some(sp) => match sp.value {
            TomlValue::Int(i) => usize::try_from(i)
                .map_err(|_| f.fail(invalid_arg(key, "must be a non-negative usize"))),
            other => Err(f.fail(invalid_arg(
                key,
                &format!("expected integer, got {}", other.type_name()),
            ))),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_plan_frame_count_reports_ge_1_and_empty_pair_digests_refuse() {
        let empty = RenderSetRecord {
            plan_frame_count: 0,
            frames: Vec::new(),
            identity: RendererIdentity {
                browser: "chromium-130".to_owned(),
                gpu_vendor: "apple-m5".to_owned(),
                shader_hash: "cc".repeat(32),
                seed: 1,
                same_host: true,
            },
            assets: Vec::new(),
            declared_set_digest_hex: String::new(),
            pair_base_digests: None,
        };
        let err = check_renderset(&empty).unwrap_err();
        assert!(matches!(
            err,
            WorldModelError::RenderSetInvalid {
                reason: "frame-count",
                ref observed,
                ref required,
                ..
            } if observed == "frames=0" && required == "frames>=1"
        ));

        let frames = vec![RenderFrameLabel {
            frame_index: 0,
            timestamp_ms: 0,
            frame_digest_hex: "aa".repeat(32),
        }];
        let digest = compute_renderset_digest(&frames);
        let empty_pair = RenderSetRecord {
            plan_frame_count: 1,
            frames,
            identity: empty.identity,
            assets: Vec::new(),
            declared_set_digest_hex: digest,
            pair_base_digests: Some((String::new(), String::new())),
        };
        let err_pair = check_renderset(&empty_pair).unwrap_err();
        assert!(matches!(
            err_pair,
            WorldModelError::RenderSetInvalid {
                reason: "pair-noise-floor",
                ref observed,
                ..
            } if observed == "empty-pair-digest"
        ));
    }

    #[test]
    fn brown_conrady_rejects_overflowing_k2_and_meets_inverse_tolerance_at_small_slope() {
        // 10 * k2 overflows f64 while 5 * k2 stays finite: d'(1) = 4e307 > 0, yet d'(0.5477) = -9e306 < 0.
        let err = validate_brown_conrady_monotone(-2.0e307, 2.0e307, 1.0).unwrap_err();
        assert_eq!(err.refusal_code(), "FROB-REF-802");

        // Small-slope strictly monotone barrel lens (min d'(r) = 3e-4 at r = 1.0): forward f64
        // quantization floor 0.5*ULP/d'(r) < 2e-13, so round-trip must meet |r_est - r_true| <= 1e-12.
        let k1_mid = -1.0 / 3.0 + 1.0e-4;
        let k2 = 0.0;
        let r_max = 1.0;
        validate_brown_conrady_monotone(k1_mid, k2, r_max).expect("strictly monotone");
        for &r_true in &[0.999_99_f64, 0.999_999_f64, 0.999_5_f64] {
            let r_d = brown_conrady_forward(r_true, k1_mid, k2);
            let r_est = brown_conrady_inverse(r_d, k1_mid, k2, r_max).expect("inverse");
            assert!(
                (r_est - r_true).abs() <= DISTORTION_NEWTON_TOL,
                "expected |{r_est} - {r_true}| <= {DISTORTION_NEWTON_TOL}, got {:.3e}",
                (r_est - r_true).abs()
            );
        }

        // Near-flat strictly monotone barrel lens: min d'(r) = 3e-6 at r = 1.0 (well above 1e-9).
        // Compensated inversion must solve the exact polynomial equation `d(r) = r_d` to within
        // `|delta_r| <= DISTORTION_NEWTON_TOL` (1e-12), while round-trip error vs `r_true` is
        // bounded by `DISTORTION_NEWTON_TOL` plus the unavoidable 53-bit `r_d` quantization floor
        // `f64::EPSILON * r_d / d'(r_true)` (~5.2e-12 at r = 0.999999 where d'(r) = 5e-6).
        let k1 = -1.0 / 3.0 + 1.0e-6;
        validate_brown_conrady_monotone(k1, k2, r_max).expect("strictly monotone");
        for &r_true in &[0.999_99_f64, 0.999_999_f64, 0.999_5_f64] {
            let r_d = brown_conrady_forward(r_true, k1, k2);
            let r_est = brown_conrady_inverse(r_d, k1, k2, r_max).expect("inverse");
            let dprime_est = 1.0 + 3.0 * k1 * r_est * r_est;
            let eq_err_r = brown_conrady_residual_dd(r_est, k1, k2, r_d).abs() / dprime_est;
            assert!(
                eq_err_r <= DISTORTION_NEWTON_TOL,
                "expected equation root error <= {DISTORTION_NEWTON_TOL}, got {eq_err_r:.3e} at r_true={r_true}"
            );
            let dprime_true = 1.0 + 3.0 * k1 * r_true * r_true;
            let roundtrip_bound = DISTORTION_NEWTON_TOL + (f64::EPSILON * r_d) / dprime_true;
            assert!(
                (r_est - r_true).abs() <= roundtrip_bound,
                "expected |{r_est} - {r_true}| <= {roundtrip_bound:.3e}, got {:.3e}",
                (r_est - r_true).abs()
            );
        }
    }

    #[test]
    fn clip_id_rejects_dot_plan_roundtrips_high_u64_seed_and_blocks_dir_symlink() {
        assert!(validate_safe_clip_id(".").is_err());
        assert!(validate_safe_clip_id("..").is_err());
        assert!(validate_safe_clip_id("clip_01.a").is_ok());

        // Plan JSON must round-trip u64 seeds above INT53_MAX (2^53 - 1).
        let fam = RenderFamiliesConfig::ci_mini();
        let cam = RenderCameraConfig::default_ci();
        let high_seed = u64::MAX - 41;
        let plan = plan_renderset(&fam, &cam, high_seed).expect("plan with high u64 seed");
        let parsed = parse_plan_json(plan.plan_json.as_bytes()).expect("parse high u64 seed plan");
        assert_eq!(parsed.seed, high_seed);
        assert_eq!(parsed.plan_digest_hex, plan.plan_digest_hex);

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            use std::sync::atomic::{AtomicU64, Ordering};

            static SEQ: AtomicU64 = AtomicU64::new(0);
            let n = SEQ.fetch_add(1, Ordering::Relaxed);
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.subsec_nanos());
            let base = std::env::temp_dir().join(format!(
                "frob-rs-symlink-{}-{nanos}-{n}",
                std::process::id()
            ));
            let fdir = base.join("frames");
            let outside = base.join("outside");
            fs::create_dir_all(&fdir).unwrap();
            fs::create_dir_all(&outside).unwrap();
            fs::write(outside.join("secret.rawframe"), b"secret").unwrap();
            symlink(&outside, fdir.join("escape")).unwrap();

            let err =
                read_bounded_regular_under_dir(&fdir, "escape/secret.rawframe", 1024, "rawframe")
                    .expect_err("intermediate directory symlink must be refused");
            assert_eq!(err.refusal_code(), "FROB-REF-802");
        }
    }
}
