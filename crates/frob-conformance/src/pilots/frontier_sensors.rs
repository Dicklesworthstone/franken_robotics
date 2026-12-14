#![deny(unsafe_code)]

//! Analytic fixtures and funding/falsifier rule tables for the three late Frontier
//! sensor models (`N20a-29`, `WP-74`, §20.6, §20.7, §19.3.1):
//!
//! 1. **Event camera** (`event-camera`): step edge of intensity ratio `rho = I_2 / I_1`
//!    sweeping across a pixel row at velocity `v` pixels/s with contrast threshold `C`.
//! 2. **Retroreflector saturation and bloom** (`retro-bloom`): retroreflective target of
//!    gain `G` at range `d` against lidar saturation threshold `S_sat` and angular bloom law.
//! 3. **Backscatter from optical volumes** (`volume-backscatter`): single-scattering
//!    two-way extinction range-gate return `S_b(s)` inside a homogeneous slab `(sigma, omega)`.
//!
//! Each model is funded only when a registered task names it; with no registered task,
//! the verdict is strictly [`FrontierSensorVerdict::Withdrawn`] with reason
//! [`NOT_DUE_REASON`] (`"not due: no registered task"`), never funded or falsified.
//!
//! Determinism class D0; zero `unsafe`; zero `.unwrap()`/`.expect()`/`panic!`;
//! library functions print nothing (rule L-7).

use crate::pilots::schema::PilotStatus;

/// Exact withdrawal reason required by §20.7 / `N20a-29` when no registered task names a model.
pub const NOT_DUE_REASON: &str = "not due: no registered task";

/// Maximum admissible added stage cost fraction under §20.7 (25%).
pub const FRONTIER_SENSOR_COST_LIMIT: f64 = 0.25;

/// The three Frontier sensor models covered by `N20a-29` (behind `N20a-30`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FrontierSensorModel {
    /// Asynchronous log-brightness change event stream (§20.7).
    EventCamera,
    /// Lidar retroreflector saturation and neighbour beam bloom (§20.6).
    RetroBloom,
    /// Single-scattering backscatter false near return from optical volumes (§20.6, §19.3.1).
    VolumeBackscatter,
}

impl FrontierSensorModel {
    /// All three models in canonical §20.7 order.
    pub const ALL: [Self; 3] = [Self::EventCamera, Self::RetroBloom, Self::VolumeBackscatter];

    /// Canonical slug used in protocol filenames `docs/pilots/sense-<slug>.md` and CLI filters.
    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::EventCamera => "event-camera",
            Self::RetroBloom => "retro-bloom",
            Self::VolumeBackscatter => "volume-backscatter",
        }
    }

    /// Mask-only fallback model shipped when the model is not due or its falsifier holds.
    #[must_use]
    pub const fn mask_only_fallback(self) -> &'static str {
        match self {
            Self::EventCamera => "per-pixel \"changed since last frame\" mask at frame instants",
            Self::RetroBloom => {
                "saturated flag on the target's own samples, no effect on neighbours"
            }
            Self::VolumeBackscatter => {
                "Solid extinction model: returns beyond threshold depth masked attenuated, never a false near point"
            }
        }
    }

    /// Expected protocol file path once a registering task freezes the protocol.
    #[must_use]
    pub const fn protocol_path(self) -> &'static str {
        match self {
            Self::EventCamera => "docs/pilots/sense-event-camera.md",
            Self::RetroBloom => "docs/pilots/sense-retro-bloom.md",
            Self::VolumeBackscatter => "docs/pilots/sense-volume-backscatter.md",
        }
    }
}

/// Evaluation mode for the event-camera step-edge fixture (supports negative control).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventCameraMode {
    /// Honest log-brightness quantization: `N = floor(|ln(rho)| / C)`.
    Honest,
    /// Planted negative control (`one-event-per-crossing`): fires 1 event per pixel
    /// crossing whenever `rho != 1.0`, ignoring contrast threshold `C`.
    OneEventPerCrossing,
}

/// Signed polarity of an event-camera spike.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventPolarity {
    /// Brightening (`I_2 > I_1`, `rho > 1`).
    Positive,
    /// Darkening (`I_2 < I_1`, `0 < rho < 1`).
    Negative,
}

/// One emitted event on the 1-D pixel row.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraEvent {
    /// Pixel index `k` (`0..n_pixels`).
    pub pixel: usize,
    /// Event timestamp `k / v` in seconds.
    pub time_s: f64,
    /// Event polarity (`Positive` for brightening, `Negative` for darkening).
    pub polarity: EventPolarity,
}

/// Parameters of the §20.7 analytic moving step-edge event-camera fixture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EventStepFixture {
    /// Intensity ratio `rho = I_2 / I_1` (`> 0`).
    pub rho: f64,
    /// Contrast threshold `C` in natural-log brightness units (`> 0`).
    pub contrast_threshold: f64,
    /// Number of pixels in the scanned row.
    pub row_pixels: usize,
    /// Edge sweep speed `v` in pixels per second (`> 0`).
    pub speed_px_per_s: f64,
}

impl Default for EventStepFixture {
    fn default() -> Self {
        Self {
            rho: 4.0,
            contrast_threshold: 0.2,
            row_pixels: 100,
            speed_px_per_s: 100.0,
        }
    }
}

/// Analytic event count per pixel for a step edge of intensity ratio `rho` and threshold `C`.
///
/// Honest mode: `N = floor(|ln(rho)| / C)` (0 when `rho <= 0`, `C <= 0`, or `|ln(rho)| < C`).
/// Negative-control mode (`OneEventPerCrossing`): returns `1` whenever `rho != 1.0`.
#[must_use]
pub fn event_count_per_pixel(rho: f64, contrast_threshold: f64, mode: EventCameraMode) -> usize {
    if !rho.is_finite()
        || rho <= 0.0
        || !contrast_threshold.is_finite()
        || contrast_threshold <= 0.0
    {
        return 0;
    }
    let delta_ln = rho.ln().abs();
    if delta_ln == 0.0 {
        return 0;
    }
    match mode {
        EventCameraMode::Honest => {
            let q = (delta_ln / contrast_threshold).floor();
            if q.is_finite() && q > 0.0 {
                q as usize
            } else {
                0
            }
        }
        EventCameraMode::OneEventPerCrossing => 1,
    }
}

/// Event polarity for intensity ratio `rho = I_2 / I_1`.
#[must_use]
pub fn event_polarity_for_ratio(rho: f64) -> Option<EventPolarity> {
    if !rho.is_finite() || rho <= 0.0 || rho == 1.0 {
        None
    } else if rho > 1.0 {
        Some(EventPolarity::Positive)
    } else {
        Some(EventPolarity::Negative)
    }
}

/// Simulate the full ordered event stream as the step edge sweeps across `fixture.row_pixels`.
#[must_use]
pub fn simulate_event_step_edge(
    fixture: &EventStepFixture,
    mode: EventCameraMode,
) -> Vec<CameraEvent> {
    if !fixture.speed_px_per_s.is_finite() || fixture.speed_px_per_s <= 0.0 {
        return Vec::new();
    }
    let count = event_count_per_pixel(fixture.rho, fixture.contrast_threshold, mode);
    let Some(polarity) = event_polarity_for_ratio(fixture.rho) else {
        return Vec::new();
    };
    if count == 0 {
        return Vec::new();
    }
    let mut events = Vec::with_capacity(fixture.row_pixels.saturating_mul(count));
    for k in 0..fixture.row_pixels {
        let time_s = (k as f64) / fixture.speed_px_per_s;
        for _ in 0..count {
            events.push(CameraEvent {
                pixel: k,
                time_s,
                polarity,
            });
        }
    }
    events
}

// ---------------------------------------------------------------------------
// 2. Retroreflector saturation and bloom fixture (§20.6)
// ---------------------------------------------------------------------------

/// Parameters of the §20.6 analytic retroreflector saturation & bloom fixture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RetroBloomFixture {
    /// Retroreflective gain `G` (> 0).
    pub gain: f64,
    /// Reference range `d_ref` in metres (> 0).
    pub d_ref_m: f64,
    /// Lidar return saturation threshold `S_sat` (> 0).
    pub s_sat: f64,
    /// Proposed bloom scale angle `theta_0` in radians (>= 0).
    pub theta_0_rad: f64,
    /// Maximum capped bloom angular radius in radians (>= 0).
    pub theta_cap_rad: f64,
}

impl Default for RetroBloomFixture {
    fn default() -> Self {
        Self {
            gain: 50.0,
            d_ref_m: 1.0,
            s_sat: 10.0,
            theta_0_rad: 0.01,
            theta_cap_rad: 0.15,
        }
    }
}

/// Return strength `S(d) = G * (d_ref / d)^2` at target range `d` [m].
#[must_use]
pub fn retro_return_strength(fixture: &RetroBloomFixture, range_m: f64) -> f64 {
    if !range_m.is_finite() || range_m <= 0.0 {
        return f64::INFINITY;
    }
    let ratio = fixture.d_ref_m / range_m;
    fixture.gain * ratio * ratio
}

/// Saturation threshold range `d_sat = d_ref * sqrt(G / S_sat)` [m].
///
/// The target saturates strictly for `d < d_sat` (`S > S_sat`).
#[must_use]
pub fn bloom_saturation_threshold_range_m(fixture: &RetroBloomFixture) -> f64 {
    if fixture.gain <= 0.0 || fixture.s_sat <= 0.0 || fixture.d_ref_m <= 0.0 {
        return 0.0;
    }
    fixture.d_ref_m * (fixture.gain / fixture.s_sat).sqrt()
}

/// Whether the retroreflector saturates at `range_m` (`S(range_m) > S_sat`).
#[must_use]
pub fn retro_is_saturated(fixture: &RetroBloomFixture, range_m: f64) -> bool {
    retro_return_strength(fixture, range_m) > fixture.s_sat
}

/// Proposed bloom angular radius `theta_b = min(theta_cap, theta_0 * sqrt(S/S_sat - 1))` [rad].
#[must_use]
pub fn bloom_angular_radius_rad(fixture: &RetroBloomFixture, range_m: f64) -> f64 {
    let s = retro_return_strength(fixture, range_m);
    if !s.is_finite() || s <= fixture.s_sat {
        return 0.0;
    }
    let excess = (s / fixture.s_sat) - 1.0;
    (fixture.theta_0_rad * excess.sqrt()).min(fixture.theta_cap_rad)
}

// ---------------------------------------------------------------------------
// 3. Backscatter from optical volumes fixture (§20.6, §19.3.1)
// ---------------------------------------------------------------------------

/// Evaluation mode for optical-volume backscatter (supports negative control).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackscatterMode {
    /// Honest two-way extinction: `exp(-2 * sigma * (s - s_0))`.
    TwoWayExtinction,
    /// Planted negative control (`one-way-extinction`): omits factor of 2 (`exp(-sigma * (s - s_0))`).
    OneWayExtinction,
}

/// Homogeneous optical-volume slab parameters (§20.6 worked case).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BackscatterSlabFixture {
    /// Extinction coefficient `sigma` [m^-1].
    pub sigma_inv_m: f64,
    /// Single-scattering backscatter albedo `omega` in `[0, 1]`.
    pub albedo_omega: f64,
    /// Range-gate thickness `Delta` [m].
    pub gate_delta_m: f64,
    /// Range `s_0` where the ray enters the slab [m].
    pub slab_entry_s0_m: f64,
    /// Slab thickness `L` [m] to the true wall behind the slab.
    pub slab_length_m: f64,
    /// Reference range `d_ref` [m].
    pub d_ref_m: f64,
    /// Sensor detection threshold `S_min` for declaring a surface return.
    pub s_min: f64,
}

impl Default for BackscatterSlabFixture {
    fn default() -> Self {
        Self {
            sigma_inv_m: 2.0,
            albedo_omega: 0.5,
            gate_delta_m: 0.1,
            slab_entry_s0_m: 1.0,
            slab_length_m: 2.0,
            d_ref_m: 1.0,
            s_min: 0.05,
        }
    }
}

/// Backscatter return strength `S_b(s)` from range gate `[s, s + Delta]` inside the slab.
///
/// Honest two-way formula: `omega * sigma * Delta * exp(-2 * sigma * (s - s_0)) * (d_ref / s)^2`.
/// Returns `0.0` outside `[s_0, s_0 + L]` or for non-positive range.
#[must_use]
pub fn backscatter_gate_strength(
    fixture: &BackscatterSlabFixture,
    range_s_m: f64,
    mode: BackscatterMode,
) -> f64 {
    if !range_s_m.is_finite()
        || range_s_m <= 0.0
        || range_s_m < fixture.slab_entry_s0_m
        || range_s_m > fixture.slab_entry_s0_m + fixture.slab_length_m
    {
        return 0.0;
    }
    let depth = range_s_m - fixture.slab_entry_s0_m;
    let ext_factor = match mode {
        BackscatterMode::TwoWayExtinction => 2.0,
        BackscatterMode::OneWayExtinction => 1.0,
    };
    let atten = (-ext_factor * fixture.sigma_inv_m * depth).exp();
    let inv_r2 = (fixture.d_ref_m / range_s_m) * (fixture.d_ref_m / range_s_m);
    fixture.albedo_omega * fixture.sigma_inv_m * fixture.gate_delta_m * atten * inv_r2
}

/// Attenuated true wall return `S_wall * exp(-2 * sigma * L)` (or one-way in mutant mode).
#[must_use]
pub fn backscatter_wall_return(
    fixture: &BackscatterSlabFixture,
    s_wall: f64,
    mode: BackscatterMode,
) -> f64 {
    let ext_factor = match mode {
        BackscatterMode::TwoWayExtinction => 2.0,
        BackscatterMode::OneWayExtinction => 1.0,
    };
    s_wall * (-ext_factor * fixture.sigma_inv_m * fixture.slab_length_m).exp()
}

/// First gate range `s >= s_0` (step `Delta`) where `S_b(s) >= S_min`, or `None` if no false near return occurs.
#[must_use]
pub fn first_false_near_return_m(
    fixture: &BackscatterSlabFixture,
    mode: BackscatterMode,
) -> Option<f64> {
    if !fixture.gate_delta_m.is_finite()
        || fixture.gate_delta_m <= 0.0
        || !fixture.slab_length_m.is_finite()
        || fixture.slab_length_m < 0.0
    {
        return None;
    }
    let steps = ((fixture.slab_length_m / fixture.gate_delta_m) + 1.0e-12).floor() as usize;
    for i in 0..=steps {
        let s = fixture.slab_entry_s0_m + (i as f64) * fixture.gate_delta_m;
        if backscatter_gate_strength(fixture, s, mode) >= fixture.s_min {
            return Some(s);
        }
    }
    None
}

// ---------------------------------------------------------------------------
// 4. Funding & Falsifier Rule Tables (§20.7, N20a-29 steps 1–5)
// ---------------------------------------------------------------------------

/// Pilot verdict in `frob.gauntlet.pilot/1` vocabulary for a Frontier sensor model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FrontierSensorVerdict {
    /// No registered task names this model by M6 exit -> record is `withdrawn` with [`NOT_DUE_REASON`].
    Withdrawn { reason: &'static str },
    /// Registered task exists, falsifier was rejected, and cost <= 25% -> model may be funded.
    FalsifierRejected,
    /// Registered task exists, but falsifier holds or cost > 25% -> mask-only fallback ships.
    FalsifierHolds { reason: &'static str },
}

impl FrontierSensorVerdict {
    /// Corresponding `PilotStatus` in `pilots.toml`.
    #[must_use]
    pub const fn pilot_status(&self) -> PilotStatus {
        match self {
            Self::Withdrawn { .. } => PilotStatus::Withdrawn,
            Self::FalsifierRejected => PilotStatus::FalsifierRejected,
            Self::FalsifierHolds { .. } => PilotStatus::FalsifierHolds,
        }
    }
}

/// Inputs to the event-camera falsifier rule (`N20a-29` step 1).
#[derive(Debug, Clone, PartialEq)]
pub struct EventCameraDecisionInput {
    /// Registered task ID naming event cameras (`None` -> not due).
    pub registering_task: Option<String>,
    /// Edge position RMSE [px] reconstructed from events between two frames.
    pub event_edge_error_px: f64,
    /// Edge position RMSE [px] from linear interpolation of frames alone.
    pub frame_interp_error_px: f64,
    /// Estimated added fraction of the ray stage (`<= 0.25` required).
    pub added_cost_fraction: f64,
}

/// Evaluate the event-camera funding rule (`N20a-29` steps 1 & 5).
#[must_use]
pub fn decide_event_camera(input: &EventCameraDecisionInput) -> FrontierSensorVerdict {
    if input
        .registering_task
        .as_deref()
        .is_none_or(|t| t.trim().is_empty())
    {
        return FrontierSensorVerdict::Withdrawn {
            reason: NOT_DUE_REASON,
        };
    }
    if !input.added_cost_fraction.is_finite()
        || input.added_cost_fraction > FRONTIER_SENSOR_COST_LIMIT
    {
        return FrontierSensorVerdict::FalsifierHolds {
            reason: "estimated added cost exceeds 25% of ray stage",
        };
    }
    if !input.event_edge_error_px.is_finite()
        || !input.frame_interp_error_px.is_finite()
        || input.event_edge_error_px >= input.frame_interp_error_px
    {
        return FrontierSensorVerdict::FalsifierHolds {
            reason: "event reconstruction no more accurate than frame linear interpolation",
        };
    }
    FrontierSensorVerdict::FalsifierRejected
}

/// Inputs to the retroreflector bloom falsifier rule (`N20a-29` step 2).
#[derive(Debug, Clone, PartialEq)]
pub struct RetroBloomDecisionInput {
    /// Registered task ID naming retroreflector bloom (`None` -> not due).
    pub registering_task: Option<String>,
    /// Whether a measured or datasheet card supplies bloom extent (required; all-`assumed` cannot run).
    pub has_measured_or_datasheet_card: bool,
    /// Maximum bloom angular radius across the task's ranges [rad].
    pub max_bloom_radius_rad: f64,
    /// Lidar beam spacing [rad].
    pub beam_spacing_rad: f64,
    /// Estimated added fraction of the ray stage (`<= 0.25` required).
    pub added_cost_fraction: f64,
}

/// Evaluate the retroreflector-bloom funding rule (`N20a-29` steps 2 & 5).
#[must_use]
pub fn decide_retro_bloom(input: &RetroBloomDecisionInput) -> FrontierSensorVerdict {
    if input
        .registering_task
        .as_deref()
        .is_none_or(|t| t.trim().is_empty())
    {
        return FrontierSensorVerdict::Withdrawn {
            reason: NOT_DUE_REASON,
        };
    }
    if !input.has_measured_or_datasheet_card {
        return FrontierSensorVerdict::FalsifierHolds {
            reason: "no measured or datasheet card supplies bloom extent",
        };
    }
    if !input.added_cost_fraction.is_finite()
        || input.added_cost_fraction > FRONTIER_SENSOR_COST_LIMIT
    {
        return FrontierSensorVerdict::FalsifierHolds {
            reason: "estimated added cost exceeds 25% of ray stage",
        };
    }
    if !input.max_bloom_radius_rad.is_finite()
        || !input.beam_spacing_rad.is_finite()
        || input.beam_spacing_rad <= 0.0
        || input.max_bloom_radius_rad < input.beam_spacing_rad
    {
        return FrontierSensorVerdict::FalsifierHolds {
            reason: "bloom region smaller than one beam spacing",
        };
    }
    FrontierSensorVerdict::FalsifierRejected
}

/// Inputs to the optical-volume backscatter falsifier rule (`N20a-29` step 3).
#[derive(Debug, Clone, PartialEq)]
pub struct VolumeBackscatterDecisionInput {
    /// Registered task ID naming optical-volume backscatter (`None` -> not due).
    pub registering_task: Option<String>,
    /// Maximum backscatter gate return `max S_b` across optical volumes in the task's scenes.
    pub max_gate_return: f64,
    /// Detection threshold `S_min` for a false near return.
    pub s_min: f64,
    /// Estimated added fraction of the ray stage (`<= 0.25` required).
    pub added_cost_fraction: f64,
}

/// Evaluate the optical-volume backscatter funding rule (`N20a-29` steps 3 & 5).
#[must_use]
pub fn decide_volume_backscatter(input: &VolumeBackscatterDecisionInput) -> FrontierSensorVerdict {
    if input
        .registering_task
        .as_deref()
        .is_none_or(|t| t.trim().is_empty())
    {
        return FrontierSensorVerdict::Withdrawn {
            reason: NOT_DUE_REASON,
        };
    }
    if !input.added_cost_fraction.is_finite()
        || input.added_cost_fraction > FRONTIER_SENSOR_COST_LIMIT
    {
        return FrontierSensorVerdict::FalsifierHolds {
            reason: "estimated added cost exceeds 25% of ray stage",
        };
    }
    if !input.max_gate_return.is_finite()
        || !input.s_min.is_finite()
        || input.max_gate_return < input.s_min
    {
        return FrontierSensorVerdict::FalsifierHolds {
            reason: "backscatter return stays below S_min at every gate",
        };
    }
    FrontierSensorVerdict::FalsifierRejected
}
