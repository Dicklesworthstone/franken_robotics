#![deny(unsafe_code)]

//! Analytic moving-bar exposure-integration pilot (`N20a-25`, `PILOT-SENSE-01`,
//! §20.7, `KILL-EXPOSURE`).
//!
//! Compares the Solid midpoint depth-camera sampler against two- and four-sample
//! exposure integration with `mixed`-pixel masking over the frozen hazard-list
//! speed range (`0.05..=3.0` m/s in 12 logarithmic steps) and exposures
//! `{2, 8, 16}` ms, plus candidate-only ray-cost estimates for `N20a-27`.
//!
//! Determinism class D0; zero `unsafe`; zero `.unwrap()`/`.expect()`/`panic!`;
//! library functions print nothing (rule L-7).

use crate::pilots::schema::PilotStatus;

/// Canonical pilot identifier assigned in `crates/frob-conformance/registry/pilots.toml`.
pub const EXPOSURE_PILOT_ID: &str = "PILOT-SENSE-01";

/// Workspace-relative path to the frozen protocol and `KILL-EXPOSURE` decision rule.
pub const EXPOSURE_PROTOCOL_PATH: &str = "docs/pilots/sense-exposure-integration.md";

/// Kill gate decided from this pilot (`N20a-27`).
pub const EXPOSURE_KILL_GATE: &str = "KILL-EXPOSURE";

/// Maximum admissible added ray-stage fraction under `KILL-EXPOSURE` (25%).
pub const EXPOSURE_COST_LIMIT: f64 = 0.25;

/// Default pinhole focal length in pixels (`§20.7` worked fixture).
pub const DEFAULT_FOCAL_PX: f64 = 600.0;

/// Default camera row width in pixels (`N20a-25` cost fixture).
pub const DEFAULT_WIDTH_PX: usize = 640;

/// Default foreground moving-bar depth in metres.
pub const DEFAULT_Z1_M: f64 = 1.0;

/// Default background wall depth in metres.
pub const DEFAULT_Z2_M: f64 = 2.0;

/// Default foreground bar physical width in metres (projects to 150 px at `z1 = 1 m`).
pub const DEFAULT_BAR_WIDTH_M: f64 = 0.25;

/// Depth disagreement threshold above which a multi-sample pixel is masked `mixed` (m).
pub const DEFAULT_MIXED_THRESHOLD_M: f64 = 0.05;

/// Number of uniform sub-pixel phases averaged per `(speed, exposure)` cell.
pub const DEFAULT_PHASES: usize = 64;

/// Assumed depth noise scale `sigma_z` at `z1 = 1.0 m` (5 mm, `assumed`).
pub const DEFAULT_SIGMA_Z_M: f64 = 0.005;

/// Default exposure durations swept by the frozen protocol (milliseconds).
pub const DEFAULT_EXPOSURES_MS: [f64; 3] = [2.0, 8.0, 16.0];

/// Default minimum lateral speed from the hazard-list speed range (m/s).
pub const DEFAULT_SPEED_MIN_M_S: f64 = 0.05;

/// Default maximum lateral speed from the hazard-list speed range (m/s).
pub const DEFAULT_SPEED_MAX_M_S: f64 = 3.0;

/// Default number of logarithmically spaced speed steps.
pub const DEFAULT_SPEED_STEPS: usize = 12;

/// Geometry and optical parameters of the analytic moving-bar fixture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MovingBarFixture {
    /// Pinhole focal length in pixels (`f`).
    pub focal_px: f64,
    /// Image row width in pixels (`W`).
    pub width_px: usize,
    /// Foreground bar depth in metres (`z_1 < z_2`).
    pub z1_m: f64,
    /// Background wall depth in metres (`z_2`).
    pub z2_m: f64,
    /// Foreground bar physical width in metres (`w`).
    pub bar_width_m: f64,
    /// Sub-sample depth spread threshold for masking a pixel `mixed` (m).
    pub mixed_threshold_m: f64,
}

impl Default for MovingBarFixture {
    fn default() -> Self {
        Self {
            focal_px: DEFAULT_FOCAL_PX,
            width_px: DEFAULT_WIDTH_PX,
            z1_m: DEFAULT_Z1_M,
            z2_m: DEFAULT_Z2_M,
            bar_width_m: DEFAULT_BAR_WIDTH_M,
            mixed_threshold_m: DEFAULT_MIXED_THRESHOLD_M,
        }
    }
}

impl MovingBarFixture {
    /// Projected bar width on the image row in pixels (`f * w / z_1`).
    #[must_use]
    pub fn bar_width_px(&self) -> f64 {
        self.focal_px * self.bar_width_m / self.z1_m
    }

    /// Closed-form edge sweep band width `B = f * v * t_exp / z_1` in pixels.
    #[must_use]
    pub fn band_width_px(&self, speed_m_s: f64, exposure_s: f64) -> f64 {
        band_width_px(self.focal_px, speed_m_s, exposure_s, self.z1_m)
    }

    fn bar_edges_px(&self, t_s: f64, exposure_s: f64, speed_m_s: f64, phase: f64) -> (f64, f64) {
        let v_px = self.focal_px * speed_m_s / self.z1_m;
        let center = (self.width_px as f64) * 0.5 + phase;
        let half_w = self.bar_width_px() * 0.5;
        let shift = v_px * (t_s - 0.5 * exposure_s);
        (center - half_w + shift, center + half_w + shift)
    }

    /// Analytic depth observed at pixel coordinate `u` and instant `t_s`.
    #[must_use]
    pub fn depth_at(&self, u: f64, t_s: f64, exposure_s: f64, speed_m_s: f64, phase: f64) -> f64 {
        let (u_left, u_right) = self.bar_edges_px(t_s, exposure_s, speed_m_s, phase);
        if u >= u_left && u < u_right {
            self.z1_m
        } else {
            self.z2_m
        }
    }

    /// Exact time-averaged depth `z_true(u)` over `[0, exposure_s]`.
    #[must_use]
    pub fn time_averaged_depth(&self, u: f64, exposure_s: f64, speed_m_s: f64, phase: f64) -> f64 {
        if speed_m_s == 0.0 || exposure_s <= 0.0 {
            return self.depth_at(u, 0.5 * exposure_s, exposure_s, speed_m_s, phase);
        }
        let v_px = self.focal_px * speed_m_s / self.z1_m;
        let (u_left_0, u_right_0) = self.bar_edges_px(0.0, exposure_s, speed_m_s, phase);
        let (t_a, t_b) = if v_px > 0.0 {
            ((u - u_right_0) / v_px, (u - u_left_0) / v_px)
        } else {
            ((u - u_left_0) / v_px, (u - u_right_0) / v_px)
        };
        let t_lo = t_a.clamp(0.0, exposure_s);
        let t_hi = t_b.clamp(0.0, exposure_s);
        let alpha = (t_hi - t_lo).max(0.0) / exposure_s;
        alpha * self.z1_m + (1.0 - alpha) * self.z2_m
    }
}

/// Sensor depth and static-mask noise scales used by the falsifier rule.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NoiseScales {
    /// Depth noise standard deviation `sigma_z` at `z_1` in metres (`assumed` until card lands).
    pub sigma_z_m: f64,
    /// Baseline fraction of masked pixels on a static (`v = 0`) two-edge scene (`assumed`).
    pub static_mask_baseline: f64,
    /// Sampling variation of the static masked-pixel fraction on one row (`sqrt(p(1-p)/W)`).
    pub static_mask_variation: f64,
    /// Provenance tag (`"assumed"` or `"measured"`).
    pub provenance: &'static str,
}

impl Default for NoiseScales {
    fn default() -> Self {
        let p = 2.0 / (DEFAULT_WIDTH_PX as f64);
        let sigma_mask = (p * (1.0 - p) / (DEFAULT_WIDTH_PX as f64)).sqrt();
        Self {
            sigma_z_m: DEFAULT_SIGMA_Z_M,
            static_mask_baseline: p,
            static_mask_variation: sigma_mask,
            provenance: "assumed",
        }
    }
}

/// Four-sample execution mode (honest integration vs. negative-control planted midpoint defect).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FourSampleMode {
    /// Honest four-sample integration at `t_exp * (j + 0.5) / 4`, `j = 0..4`.
    Honest,
    /// Negative control: all four sub-instants collapse to `t_exp / 2`.
    PlantedMidpoint,
}

/// Complete sweep configuration frozen in `docs/pilots/sense-exposure-integration.md`.
#[derive(Debug, Clone, PartialEq)]
pub struct ExposureSweepConfig {
    pub fixture: MovingBarFixture,
    pub noise: NoiseScales,
    pub speeds_m_s: Vec<f64>,
    pub exposures_ms: Vec<f64>,
    pub phases: usize,
}

impl Default for ExposureSweepConfig {
    fn default() -> Self {
        Self {
            fixture: MovingBarFixture::default(),
            noise: NoiseScales::default(),
            speeds_m_s: log_speed_grid(
                DEFAULT_SPEED_MIN_M_S,
                DEFAULT_SPEED_MAX_M_S,
                DEFAULT_SPEED_STEPS,
            ),
            exposures_ms: DEFAULT_EXPOSURES_MS.to_vec(),
            phases: DEFAULT_PHASES,
        }
    }
}

/// Phase-averaged comparison metrics for one `(speed, exposure)` cell.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CellMetrics {
    pub speed_m_s: f64,
    pub exposure_ms: f64,
    pub band_width_px: f64,
    pub expected_four_mixed_px: f64,
    pub midpoint_depth_error_m: f64,
    pub midpoint_mixed_px: f64,
    pub midpoint_mask_fraction: f64,
    pub four_sample_depth_error_m: f64,
    pub four_sample_mixed_px: f64,
    pub four_sample_mask_fraction: f64,
    pub two_sample_mixed_px: f64,
    pub depth_error_diff_m: f64,
    pub mask_fraction_diff: f64,
}

/// Candidate-only ray-count overhead estimate for one worst-case sweep `B_max`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CostEstimate {
    pub label: &'static str,
    pub width_px: usize,
    pub edges: usize,
    pub b_max_px: f64,
    pub b_max_ceil_px: usize,
    pub candidate_pixels: usize,
    pub candidate_fraction: f64,
    pub two_subinstant_extra_fraction: f64,
    pub four_subinstant_extra_fraction: f64,
}

/// Pilot falsifier verdict (`N20a-25` §4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PilotVerdict {
    /// Difference exceeds depth or mask noise somewhere in the range (`falsifier-rejected`).
    Build,
    /// Both depth and mask differences stay below noise everywhere (`falsifier-holds`).
    DoNotBuild,
}

impl PilotVerdict {
    /// Human-readable verdict string named by `N20a-25`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Build => "build",
            Self::DoNotBuild => "do not build",
        }
    }

    /// Corresponding `frob.gauntlet.pilot/1` status token.
    #[must_use]
    pub const fn register_status(self) -> PilotStatus {
        match self {
            Self::Build => PilotStatus::FalsifierRejected,
            Self::DoNotBuild => PilotStatus::FalsifierHolds,
        }
    }
}

/// Full deterministic output of running the `N20a-25` moving-bar pilot.
#[derive(Debug, Clone, PartialEq)]
pub struct ExposurePilotReport {
    pub config: ExposureSweepConfig,
    pub mode: FourSampleMode,
    pub worked_10ms: [CellMetrics; 3],
    pub cells: Vec<CellMetrics>,
    pub max_depth_error_diff_m: f64,
    pub max_mask_fraction_diff: f64,
    pub cells_exceeding_sigma_z: usize,
    pub cells_exceeding_sigma_mask: usize,
    pub worked_cost: CostEstimate,
    pub sweep_costs: Vec<CostEstimate>,
    pub verdict: PilotVerdict,
}

/// Exact closed-form sweep band width `B = f * v * t_exp / z_1` (pixels).
#[must_use]
pub fn band_width_px(focal_px: f64, speed_m_s: f64, exposure_s: f64, z1_m: f64) -> f64 {
    focal_px * speed_m_s * exposure_s / z1_m
}

/// Exact phase-averaged expected `mixed` pixel count across both edges for `J` sub-instants:
/// `2 * B * (J - 1) / J` (for `J = 4`: `2 * B * 3/4`; for `J = 2`: `2 * B * 1/2`).
#[must_use]
pub fn expected_mixed_count(band_px: f64, sub_instants: usize) -> f64 {
    if sub_instants <= 1 {
        return 0.0;
    }
    2.0 * band_px * ((sub_instants - 1) as f64 / (sub_instants as f64))
}

/// Construct `steps` logarithmically spaced speeds from `min_m_s` to `max_m_s` inclusive.
#[must_use]
pub fn log_speed_grid(min_m_s: f64, max_m_s: f64, steps: usize) -> Vec<f64> {
    if steps == 0 {
        return Vec::new();
    }
    if steps == 1 {
        return vec![min_m_s];
    }
    let ratio = max_m_s / min_m_s;
    let denom = (steps - 1) as f64;
    (0..steps)
        .map(|i| min_m_s * ratio.powf((i as f64) / denom))
        .collect()
}

/// Compute candidate-only ray cost overhead for `edges` depth discontinuities with max sweep `b_max_px`.
#[must_use]
pub fn candidate_cost_estimate(
    label: &'static str,
    width_px: usize,
    edges: usize,
    b_max_px: f64,
) -> CostEstimate {
    let b_ceil = b_max_px.ceil().max(0.0) as usize;
    let raw_candidates = edges.saturating_mul(2usize.saturating_mul(b_ceil).saturating_add(1));
    let candidate_pixels = raw_candidates.min(width_px);
    let candidate_fraction = if width_px == 0 {
        0.0
    } else {
        (candidate_pixels as f64) / (width_px as f64)
    };
    CostEstimate {
        label,
        width_px,
        edges,
        b_max_px,
        b_max_ceil_px: b_ceil,
        candidate_pixels,
        candidate_fraction,
        two_subinstant_extra_fraction: 2.0 * candidate_fraction,
        four_subinstant_extra_fraction: 4.0 * candidate_fraction,
    }
}

/// Evaluate one `(speed_m_s, exposure_ms)` cell averaged over `phases` uniform sub-pixel phases.
#[must_use]
pub fn sample_cell(
    fixture: &MovingBarFixture,
    speed_m_s: f64,
    exposure_ms: f64,
    phases: usize,
    mode: FourSampleMode,
) -> CellMetrics {
    let exposure_s = exposure_ms * 1.0e-3;
    let n_phases = phases.max(1);
    let width = fixture.width_px.max(1);
    let width_f = width as f64;

    let mut mid_err_sum = 0.0;
    let mut four_err_sum = 0.0;
    let mut four_mixed_sum = 0.0;
    let mut two_mixed_sum = 0.0;

    for k in 0..n_phases {
        let phase = ((k as f64) + 0.5) / (n_phases as f64);
        let mut mid_err_row = 0.0;
        let mut four_err_row = 0.0;
        let mut four_valid_px = 0usize;
        let mut four_mixed_px = 0usize;
        let mut two_mixed_px = 0usize;

        for i in 0..width {
            let u = (i as f64) + 0.5;
            let z_true = fixture.time_averaged_depth(u, exposure_s, speed_m_s, phase);
            let z_mid = fixture.depth_at(u, 0.5 * exposure_s, exposure_s, speed_m_s, phase);
            mid_err_row += (z_mid - z_true).abs();

            // J = 4 sub-instant sampler (or planted midpoint negative control).
            let mut z_min = f64::INFINITY;
            let mut z_max = f64::NEG_INFINITY;
            let mut z_sum = 0.0;
            for j in 0..4usize {
                let t_j = match mode {
                    FourSampleMode::Honest => exposure_s * ((j as f64) + 0.5) / 4.0,
                    FourSampleMode::PlantedMidpoint => 0.5 * exposure_s,
                };
                let z_j = fixture.depth_at(u, t_j, exposure_s, speed_m_s, phase);
                if z_j < z_min {
                    z_min = z_j;
                }
                if z_j > z_max {
                    z_max = z_j;
                }
                z_sum += z_j;
            }
            if (z_max - z_min) > fixture.mixed_threshold_m {
                four_mixed_px += 1;
            } else {
                four_valid_px += 1;
                four_err_row += ((z_sum * 0.25) - z_true).abs();
            }

            // J = 2 sub-instant sampler (recorded for reference alongside J = 4).
            let z2_0 = fixture.depth_at(u, exposure_s * 0.25, exposure_s, speed_m_s, phase);
            let z2_1 = fixture.depth_at(u, exposure_s * 0.75, exposure_s, speed_m_s, phase);
            if (z2_0 - z2_1).abs() > fixture.mixed_threshold_m {
                two_mixed_px += 1;
            }
        }

        mid_err_sum += mid_err_row / width_f;
        if four_valid_px > 0 {
            four_err_sum += four_err_row / (four_valid_px as f64);
        }
        four_mixed_sum += four_mixed_px as f64;
        two_mixed_sum += two_mixed_px as f64;
    }

    let phases_f = n_phases as f64;
    let mid_err = mid_err_sum / phases_f;
    let four_err = four_err_sum / phases_f;
    let four_mixed = four_mixed_sum / phases_f;
    let two_mixed = two_mixed_sum / phases_f;
    let four_mask_frac = four_mixed / width_f;
    let band = fixture.band_width_px(speed_m_s, exposure_s);

    CellMetrics {
        speed_m_s,
        exposure_ms,
        band_width_px: band,
        expected_four_mixed_px: expected_mixed_count(band, 4),
        midpoint_depth_error_m: mid_err,
        midpoint_mixed_px: 0.0,
        midpoint_mask_fraction: 0.0,
        four_sample_depth_error_m: four_err,
        four_sample_mixed_px: four_mixed,
        four_sample_mask_fraction: four_mask_frac,
        two_sample_mixed_px: two_mixed,
        depth_error_diff_m: (mid_err - four_err).abs(),
        mask_fraction_diff: four_mask_frac.abs(),
    }
}

/// Evaluate the frozen `N20a-25` falsifier over a sweep table against `noise`.
///
/// Returns `PilotVerdict::DoNotBuild` (`falsifier-holds`) iff EVERY cell has
/// `depth_error_diff_m < noise.sigma_z_m` AND `mask_fraction_diff < noise.static_mask_variation`.
#[must_use]
pub fn evaluate_falsifier(cells: &[CellMetrics], noise: &NoiseScales) -> PilotVerdict {
    let any_exceeds = cells.iter().any(|c| {
        c.depth_error_diff_m >= noise.sigma_z_m
            || c.mask_fraction_diff >= noise.static_mask_variation
    });
    if any_exceeds {
        PilotVerdict::Build
    } else {
        PilotVerdict::DoNotBuild
    }
}

/// Execute the full frozen moving-bar exposure pilot (`N20a-25`).
#[must_use]
pub fn run_pilot(config: &ExposureSweepConfig, mode: FourSampleMode) -> ExposurePilotReport {
    let worked_10ms = [
        sample_cell(&config.fixture, 0.1, 10.0, config.phases, mode),
        sample_cell(&config.fixture, 1.0, 10.0, config.phases, mode),
        sample_cell(&config.fixture, 3.0, 10.0, config.phases, mode),
    ];

    let mut cells = Vec::with_capacity(config.exposures_ms.len() * config.speeds_m_s.len());
    let mut max_depth_diff = 0.0_f64;
    let mut max_mask_diff = 0.0_f64;
    let mut exceed_z = 0usize;
    let mut exceed_mask = 0usize;

    for &exp_ms in &config.exposures_ms {
        for &v in &config.speeds_m_s {
            let cell = sample_cell(&config.fixture, v, exp_ms, config.phases, mode);
            if cell.depth_error_diff_m > max_depth_diff {
                max_depth_diff = cell.depth_error_diff_m;
            }
            if cell.mask_fraction_diff > max_mask_diff {
                max_mask_diff = cell.mask_fraction_diff;
            }
            if cell.depth_error_diff_m >= config.noise.sigma_z_m {
                exceed_z += 1;
            }
            if cell.mask_fraction_diff >= config.noise.static_mask_variation {
                exceed_mask += 1;
            }
            cells.push(cell);
        }
    }

    let worked_cost = candidate_cost_estimate(
        "worked_10ms_v3_b18",
        config.fixture.width_px,
        2,
        config.fixture.band_width_px(3.0, 0.010),
    );

    let v_max = config.speeds_m_s.iter().copied().fold(0.0_f64, f64::max);
    let labels = ["sweep_2ms_vmax", "sweep_8ms_vmax", "sweep_16ms_vmax"];
    let mut sweep_costs = Vec::with_capacity(config.exposures_ms.len());
    for (idx, &exp_ms) in config.exposures_ms.iter().enumerate() {
        let label = labels.get(idx).copied().unwrap_or("sweep_exposure_vmax");
        let b_max = config.fixture.band_width_px(v_max, exp_ms * 1.0e-3);
        sweep_costs.push(candidate_cost_estimate(
            label,
            config.fixture.width_px,
            2,
            b_max,
        ));
    }

    let verdict = evaluate_falsifier(&cells, &config.noise);

    ExposurePilotReport {
        config: config.clone(),
        mode,
        worked_10ms,
        cells,
        max_depth_error_diff_m: max_depth_diff,
        max_mask_fraction_diff: max_mask_diff,
        cells_exceeding_sigma_z: exceed_z,
        cells_exceeding_sigma_mask: exceed_mask,
        worked_cost,
        sweep_costs,
        verdict,
    }
}

/// Render a deterministic (D0) JSON receipt for `receipts/pilots/<blake3>.json`.
#[must_use]
pub fn render_receipt_json(report: &ExposurePilotReport, protocol_blake3: &str) -> String {
    let mut out = String::with_capacity(8192);
    out.push_str("{\n");
    out.push_str("  \"schema\": \"frob.pilot.receipt/1\",\n");
    out.push_str(&format!("  \"pilot_id\": \"{EXPOSURE_PILOT_ID}\",\n"));
    out.push_str("  \"bead\": \"N20a-25\",\n");
    out.push_str("  \"work_package\": \"WP-49\",\n");
    out.push_str(&format!("  \"kill_gate\": \"{EXPOSURE_KILL_GATE}\",\n"));
    out.push_str(&format!(
        "  \"protocol_path\": \"{EXPOSURE_PROTOCOL_PATH}\",\n"
    ));
    out.push_str(&format!("  \"protocol_blake3\": \"{protocol_blake3}\",\n"));
    out.push_str("  \"site\": \"host\",\n");
    out.push_str(&format!(
        "  \"verdict\": \"{}\",\n",
        report.verdict.as_str()
    ));
    out.push_str(&format!(
        "  \"register_status\": \"{}\",\n",
        report.verdict.register_status().as_str()
    ));
    out.push_str("  \"fixture\": {\n");
    out.push_str(&format!(
        "    \"focal_px\": {:.6},\n",
        report.config.fixture.focal_px
    ));
    out.push_str(&format!(
        "    \"width_px\": {},\n",
        report.config.fixture.width_px
    ));
    out.push_str(&format!(
        "    \"z1_m\": {:.6},\n",
        report.config.fixture.z1_m
    ));
    out.push_str(&format!(
        "    \"z2_m\": {:.6},\n",
        report.config.fixture.z2_m
    ));
    out.push_str(&format!(
        "    \"bar_width_m\": {:.6},\n",
        report.config.fixture.bar_width_m
    ));
    out.push_str(&format!(
        "    \"mixed_threshold_m\": {:.6},\n",
        report.config.fixture.mixed_threshold_m
    ));
    out.push_str(&format!("    \"phases\": {}\n", report.config.phases));
    out.push_str("  },\n");
    out.push_str("  \"noise_scales\": {\n");
    out.push_str(&format!(
        "    \"provenance\": \"{}\",\n",
        report.config.noise.provenance
    ));
    out.push_str(&format!(
        "    \"sigma_z_m\": {:.6},\n",
        report.config.noise.sigma_z_m
    ));
    out.push_str(&format!(
        "    \"static_mask_baseline\": {:.6},\n",
        report.config.noise.static_mask_baseline
    ));
    out.push_str(&format!(
        "    \"static_mask_variation\": {:.6}\n",
        report.config.noise.static_mask_variation
    ));
    out.push_str("  },\n");
    out.push_str("  \"summary\": {\n");
    out.push_str(&format!("    \"cell_count\": {},\n", report.cells.len()));
    out.push_str(&format!(
        "    \"max_depth_error_diff_m\": {:.6},\n",
        report.max_depth_error_diff_m
    ));
    out.push_str(&format!(
        "    \"max_mask_fraction_diff\": {:.6},\n",
        report.max_mask_fraction_diff
    ));
    out.push_str(&format!(
        "    \"cells_exceeding_sigma_z\": {},\n",
        report.cells_exceeding_sigma_z
    ));
    out.push_str(&format!(
        "    \"cells_exceeding_sigma_mask\": {},\n",
        report.cells_exceeding_sigma_mask
    ));
    out.push_str(&format!("    \"cost_limit\": {EXPOSURE_COST_LIMIT:.6}\n"));
    out.push_str("  },\n");

    out.push_str("  \"worked_10ms\": [\n");
    for (idx, c) in report.worked_10ms.iter().enumerate() {
        push_cell_json(&mut out, c, idx + 1 < report.worked_10ms.len());
    }
    out.push_str("  ],\n");

    out.push_str("  \"cost_estimates\": [\n");
    let total_costs = 1 + report.sweep_costs.len();
    push_cost_json(&mut out, &report.worked_cost, total_costs > 1);
    for (idx, c) in report.sweep_costs.iter().enumerate() {
        push_cost_json(&mut out, c, idx + 2 < total_costs);
    }
    out.push_str("  ],\n");

    out.push_str("  \"sweep\": [\n");
    for (idx, c) in report.cells.iter().enumerate() {
        push_cell_json(&mut out, c, idx + 1 < report.cells.len());
    }
    out.push_str("  ]\n");
    out.push_str("}\n");
    out
}

fn push_cell_json(out: &mut String, c: &CellMetrics, comma: bool) {
    out.push_str(&format!(
        "    {{\"speed_m_s\": {:.6}, \"exposure_ms\": {:.3}, \"band_width_px\": {:.6}, \"expected_four_mixed_px\": {:.6}, \"midpoint_depth_error_m\": {:.6}, \"midpoint_mask_fraction\": {:.6}, \"four_sample_depth_error_m\": {:.6}, \"four_sample_mixed_px\": {:.6}, \"four_sample_mask_fraction\": {:.6}, \"two_sample_mixed_px\": {:.6}, \"depth_error_diff_m\": {:.6}, \"mask_fraction_diff\": {:.6}}}{}\n",
        c.speed_m_s,
        c.exposure_ms,
        c.band_width_px,
        c.expected_four_mixed_px,
        c.midpoint_depth_error_m,
        c.midpoint_mask_fraction,
        c.four_sample_depth_error_m,
        c.four_sample_mixed_px,
        c.four_sample_mask_fraction,
        c.two_sample_mixed_px,
        c.depth_error_diff_m,
        c.mask_fraction_diff,
        if comma { "," } else { "" }
    ));
}

fn push_cost_json(out: &mut String, c: &CostEstimate, comma: bool) {
    out.push_str(&format!(
        "    {{\"label\": \"{}\", \"width_px\": {}, \"edges\": {}, \"b_max_px\": {:.6}, \"b_max_ceil_px\": {}, \"candidate_pixels\": {}, \"candidate_fraction\": {:.6}, \"two_subinstant_extra_fraction\": {:.6}, \"four_subinstant_extra_fraction\": {:.6}}}{}\n",
        c.label,
        c.width_px,
        c.edges,
        c.b_max_px,
        c.b_max_ceil_px,
        c.candidate_pixels,
        c.candidate_fraction,
        c.two_subinstant_extra_fraction,
        c.four_subinstant_extra_fraction,
        if comma { "," } else { "" }
    ));
}
