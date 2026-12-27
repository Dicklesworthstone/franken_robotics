//! Leak-free clip-grouped SVD/ridge latent physics prober (`UWM-02`, `wm.probe-latent`).
//!
//! Answers which physical quantities (speed, yaw rate, curvature, `a_x`, `a_y`, TTC, `mu`, mass)
//! are linearly decodable from each world-model latent layer, with:
//! - Strict clip-ID partition (`train_clips ∩ test_clips == ∅`) preventing temporal autocorrelation leakage.
//! - Train-only feature standardization (mean/std fit strictly on train clips).
//! - Exact `f64` thin-SVD ridge regression (`frob_weights::linalg::ridge_solve_svd`) over
//!   `alpha in {1e-2, 1e-1, 1, 10, 1e2, 1e3}`.
//! - Deterministic shuffled-target null control (`seed = 0x5EED_C7F1`).
//! - Tail Hypothesis T1 local yaw Procrustes equivariance check (`frob_weights::project::fit_procrustes_intertwiner`).
//!
//! Determinism D0; zero `unsafe`.

use std::collections::{BTreeMap, BTreeSet};

use frob_core::registry::toml;
use frob_weights::linalg::{Matrix, ridge_solve_svd, thin_svd};
use frob_weights::project::fit_procrustes_intertwiner;

use crate::WorldModelError;
use crate::license::{DatasetScope, ReleaseFacts};

/// Default ridge penalty grid (`UWM-02`).
pub const DEFAULT_RIDGE_ALPHAS: &[f64] = &[1e-2, 1e-1, 1.0, 10.0, 1e2, 1e3];

/// Deterministic null-control seed (`UWM-02`).
pub const SHUFFLE_CONTROL_SEED: u64 = 0x5EED_C7F1_u64;

/// One latent activation sample paired with a clip identifier and target scalar.
#[derive(Debug, Clone)]
pub struct ProbeSample {
    pub clip_id: String,
    pub latent: Vec<f64>,
    pub target: f64,
}

/// Output of `fit_clip_grouped_ridge` for one `(layer, physical_variable)` probe.
#[derive(Debug, Clone, PartialEq)]
pub struct LatentProbeReport {
    pub layer_name: String,
    pub variable_name: String,
    pub unit: String,
    pub train_clips: usize,
    pub test_clips: usize,
    pub train_samples: usize,
    pub test_samples: usize,
    pub best_alpha: f64,
    pub held_out_r2: f64,
    pub held_out_rmse: f64,
    pub shuffled_control_r2: f64,
    pub weights: Vec<f64>,
    pub intercept: f64,
}

/// Verdict for Tail Hypothesis T1 local yaw Procrustes equivariance (`UWM-02`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TailHypothesisVerdict {
    /// Residual < 5%: latent space exhibits clean local SO(2)/yaw linear equivariance.
    Promote,
    /// Residual in [5%, 25%]: partial/approximate equivariance; needs further evidence.
    Indeterminate,
    /// Residual > 25%: latent space is nonlinearly twisted; use `OutputReynolds`.
    Retire,
}

/// Result of testing Tail Hypothesis T1 across paired small-yaw camera renders.
#[derive(Debug, Clone, PartialEq)]
pub struct YawEquivarianceReport {
    pub layer_name: String,
    pub yaw_delta_deg: f64,
    pub normalized_residual: f64,
    pub verdict: TailHypothesisVerdict,
}

/// Verify strictly that no clip identifier appears in both train and test partitions.
pub fn verify_no_clip_leakage(
    train_clips: &BTreeSet<String>,
    test_clips: &BTreeSet<String>,
) -> Result<(), WorldModelError> {
    let overlap: Vec<&String> = train_clips.intersection(test_clips).collect();
    if !overlap.is_empty() {
        return Err(WorldModelError::ProbeLeakage {
            detail: format!(
                "clip leakage detected: {} clip(s) appear in both train and test (first: `{}`)",
                overlap.len(),
                overlap[0]
            ),
        });
    }
    Ok(())
}

/// Deterministic clip-level train/test split (`test_fraction` in `(0, 1)`).
pub fn split_samples_by_clip(
    samples: &[ProbeSample],
    test_fraction: f64,
) -> Result<(Vec<ProbeSample>, Vec<ProbeSample>), WorldModelError> {
    if !(0.0 < test_fraction && test_fraction < 1.0) {
        return Err(WorldModelError::ProbeInput {
            detail: format!("test_fraction must be in (0, 1), got {test_fraction}"),
        });
    }
    let mut clip_ids: Vec<String> = samples
        .iter()
        .map(|s| s.clip_id.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    if clip_ids.len() < 2 {
        return Err(WorldModelError::ProbeInput {
            detail: format!(
                "clip-grouped split requires >= 2 distinct clips, got {}",
                clip_ids.len()
            ),
        });
    }
    // Deterministic permutation of sorted clip IDs via SplitMix64 hash.
    clip_ids.sort_by_key(|c| hash_str_u64(c));
    let n_test = ((clip_ids.len() as f64) * test_fraction).round() as usize;
    let n_test = n_test.clamp(1, clip_ids.len() - 1);
    let test_set: BTreeSet<String> = clip_ids[..n_test].iter().cloned().collect();
    let train_set: BTreeSet<String> = clip_ids[n_test..].iter().cloned().collect();
    verify_no_clip_leakage(&train_set, &test_set)?;

    let mut train = Vec::new();
    let mut test = Vec::new();
    for s in samples {
        if test_set.contains(&s.clip_id) {
            test.push(s.clone());
        } else {
            train.push(s.clone());
        }
    }
    Ok((train, test))
}

/// Direct exact SVD ridge solve wrapper on raw matrix `z` (`n x d`) and target `y` (`n`) (`UWM-02` known answer).
pub fn solve_ridge_direct(z: &Matrix, y: &[f64], alpha: f64) -> Result<Vec<f64>, WorldModelError> {
    ridge_solve_svd(z, y, alpha).map_err(|e| WorldModelError::ProbeInput {
        detail: format!("SVD ridge solve failed: {e}"),
    })
}

/// Fit a leak-free clip-grouped SVD ridge probe with train-only standardization and shuffled null control.
pub fn fit_clip_grouped_ridge(
    layer_name: impl Into<String>,
    variable_name: impl Into<String>,
    unit: impl Into<String>,
    train_samples: &[ProbeSample],
    test_samples: &[ProbeSample],
    alphas: &[f64],
) -> Result<LatentProbeReport, WorldModelError> {
    if train_samples.is_empty() || test_samples.is_empty() {
        return Err(WorldModelError::ProbeInput {
            detail: "train_samples and test_samples must both be non-empty".to_owned(),
        });
    }
    if alphas.is_empty() || alphas.iter().any(|a| !a.is_finite() || *a < 0.0) {
        return Err(WorldModelError::ProbeInput {
            detail: "alphas sweep must be non-empty with finite non-negative penalties".to_owned(),
        });
    }

    let train_clips: BTreeSet<String> = train_samples.iter().map(|s| s.clip_id.clone()).collect();
    let test_clips: BTreeSet<String> = test_samples.iter().map(|s| s.clip_id.clone()).collect();
    verify_no_clip_leakage(&train_clips, &test_clips)?;

    let d = train_samples[0].latent.len();
    if d == 0 {
        return Err(WorldModelError::ProbeInput {
            detail: "latent feature dimension must be > 0".to_owned(),
        });
    }
    for s in train_samples.iter().chain(test_samples.iter()) {
        if s.latent.len() != d {
            return Err(WorldModelError::ProbeInput {
                detail: format!(
                    "inconsistent latent dim: expected {d}, got {}",
                    s.latent.len()
                ),
            });
        }
        if !s.target.is_finite() || s.latent.iter().any(|v| !v.is_finite()) {
            return Err(WorldModelError::ProbeInput {
                detail: format!(
                    "non-finite latent feature or target in clip `{}`",
                    s.clip_id
                ),
            });
        }
    }

    // Internal clip-grouped validation split for alpha selection when >= 2 train clips exist.
    let best_alpha = if train_clips.len() >= 2 && alphas.len() > 1 {
        let (sub_tr, sub_val) = split_samples_by_clip(train_samples, 0.25)?;
        let mut best_a = alphas[0];
        let mut best_rmse = f64::INFINITY;
        for &alpha in alphas {
            let (w, b, mean, std) = fit_standardized_ridge(&sub_tr, d, alpha)?;
            let preds = predict_standardized(&sub_val, &w, b, &mean, &std);
            let rmse = compute_rmse(&sub_val, &preds);
            if rmse < best_rmse {
                best_rmse = rmse;
                best_a = alpha;
            }
        }
        best_a
    } else {
        alphas[0]
    };

    // Final fit on all train_samples using best_alpha; evaluate strictly on test_samples.
    let (w, intercept, mean, std) = fit_standardized_ridge(train_samples, d, best_alpha)?;
    let preds = predict_standardized(test_samples, &w, intercept, &mean, &std);
    let held_out_r2 = compute_r2(test_samples, &preds);
    let held_out_rmse = compute_rmse(test_samples, &preds);

    // Un-standardize back into raw latent coordinates so callers computing
    // `dot(report.weights, z) + report.intercept` obtain exact predictions:
    //   y_hat = y_mean + sum_j w[j] * (z[j] - mean[j]) / std[j]
    //         = (y_mean - sum_j (w[j]/std[j]) * mean[j]) + sum_j (w[j]/std[j]) * z[j].
    let mut raw_weights = Vec::with_capacity(d);
    let mut raw_intercept = intercept;
    for ((&wj, &m), &sd) in w.iter().zip(mean.iter()).zip(std.iter()) {
        let w_raw = wj / sd;
        raw_weights.push(w_raw);
        raw_intercept -= w_raw * m;
    }

    // Shuffled-target negative control (deterministic Fisher-Yates on train targets).
    let mut shuffled_train = train_samples.to_vec();
    let mut targets: Vec<f64> = shuffled_train.iter().map(|s| s.target).collect();
    shuffle_deterministic(&mut targets, SHUFFLE_CONTROL_SEED);
    for (s, t) in shuffled_train.iter_mut().zip(targets) {
        s.target = t;
    }
    let (sw, sb, smean, sstd) = fit_standardized_ridge(&shuffled_train, d, best_alpha)?;
    let spreds = predict_standardized(test_samples, &sw, sb, &smean, &sstd);
    let shuffled_control_r2 = compute_r2(test_samples, &spreds);
    if !(held_out_r2.is_finite()
        && held_out_rmse.is_finite()
        && shuffled_control_r2.is_finite()
        && raw_intercept.is_finite()
        && raw_weights.iter().all(|v| v.is_finite()))
    {
        return Err(WorldModelError::ProbeInput {
            detail: "clip-grouped ridge probe produced non-finite metric or coefficient".to_owned(),
        });
    }

    Ok(LatentProbeReport {
        layer_name: layer_name.into(),
        variable_name: variable_name.into(),
        unit: unit.into(),
        train_clips: train_clips.len(),
        test_clips: test_clips.len(),
        train_samples: train_samples.len(),
        test_samples: test_samples.len(),
        best_alpha,
        held_out_r2,
        held_out_rmse,
        shuffled_control_r2,
        weights: raw_weights,
        intercept: raw_intercept,
    })
}

/// Test Tail Hypothesis T1: fit orthogonal Procrustes operator `R_delta` mapping nominal latents
/// `z_nominal` to yaw-shifted latents `z_yawed` and score normalized residual.
pub fn evaluate_yaw_equivariance_t1(
    layer_name: impl Into<String>,
    yaw_delta_deg: f64,
    z_nominal: &Matrix,
    z_yawed: &Matrix,
) -> Result<YawEquivarianceReport, WorldModelError> {
    if !yaw_delta_deg.is_finite() {
        return Err(WorldModelError::ProbeInput {
            detail: "yaw_delta_deg must be finite".to_owned(),
        });
    }
    let intertwiner = fit_procrustes_intertwiner(z_nominal, z_yawed).map_err(|e| {
        WorldModelError::ProbeInput {
            detail: format!("Tail Hypothesis T1 Procrustes fit failed: {e}"),
        }
    })?;
    let residual = intertwiner.equivariance_defect;
    if !residual.is_finite() {
        return Err(WorldModelError::ProbeInput {
            detail: "Tail Hypothesis T1 Procrustes residual is non-finite".to_owned(),
        });
    }
    let verdict = if residual < 0.05 {
        TailHypothesisVerdict::Promote
    } else if residual <= 0.25 {
        TailHypothesisVerdict::Indeterminate
    } else {
        TailHypothesisVerdict::Retire
    };
    Ok(YawEquivarianceReport {
        layer_name: layer_name.into(),
        yaw_delta_deg,
        normalized_residual: residual,
        verdict,
    })
}

type StandardizedRidgeFit = (Vec<f64>, f64, Vec<f64>, Vec<f64>);

fn fit_standardized_ridge(
    train: &[ProbeSample],
    d: usize,
    alpha: f64,
) -> Result<StandardizedRidgeFit, WorldModelError> {
    let n = train.len();
    let nf = n as f64;
    let mut mean = vec![0.0; d];
    for s in train {
        for (m, &val) in mean.iter_mut().zip(s.latent.iter()) {
            *m += val;
        }
    }
    // A constant target must center to exactly zero, including a repeated 0.1.
    let (origin, scale, offset) = centered_coordinates(train.iter().map(|s| s.target));
    let y_mean = offset.mul_add(scale, origin);
    if !y_mean.is_finite() {
        return Err(WorldModelError::ProbeInput {
            detail: "probe target mean overflowed finite range".to_owned(),
        });
    }
    for m in &mut mean {
        *m /= nf;
        if !m.is_finite() {
            return Err(WorldModelError::ProbeInput {
                detail: "probe feature mean overflowed finite range".to_owned(),
            });
        }
    }

    // Scaled per-feature RMS so huge finite features (e.g. 1e200) never overflow `diff * diff`
    // into `sd = inf` and silently zero out standardized features.
    let mut max_abs = vec![0.0_f64; d];
    for s in train {
        for ((ma, &val), &m) in max_abs.iter_mut().zip(s.latent.iter()).zip(mean.iter()) {
            let ad = (val - m).abs();
            if !ad.is_finite() {
                return Err(WorldModelError::ProbeInput {
                    detail: "centered feature overflowed finite range".to_owned(),
                });
            }
            if ad > *ma {
                *ma = ad;
            }
        }
    }
    let mut std = vec![0.0; d];
    for s in train {
        for (((sd, &val), &m), &ma) in std
            .iter_mut()
            .zip(s.latent.iter())
            .zip(mean.iter())
            .zip(max_abs.iter())
        {
            if ma > 0.0 {
                let scaled = (val - m) / ma;
                *sd += scaled * scaled;
            }
        }
    }
    for (s, &ma) in std.iter_mut().zip(max_abs.iter()) {
        let sd = if ma > 0.0 { ma * (*s / nf).sqrt() } else { 0.0 };
        if !sd.is_finite() {
            return Err(WorldModelError::ProbeInput {
                detail: "probe feature std overflowed finite range".to_owned(),
            });
        }
        *s = if sd > 1e-12 { sd } else { 1.0 };
    }

    let mut x_data = Vec::with_capacity(n * d);
    let mut y_centered = Vec::with_capacity(n);
    let mut y_max_abs = 0.0_f64;
    for s in train {
        for ((&val, &m), &sd) in s.latent.iter().zip(mean.iter()).zip(std.iter()) {
            x_data.push((val - m) / sd);
        }
        let dy = s.target - y_mean;
        if !dy.is_finite() {
            return Err(WorldModelError::ProbeInput {
                detail: "centered target overflowed finite range".to_owned(),
            });
        }
        y_max_abs = y_max_abs.max(dy.abs());
        y_centered.push(dy);
    }
    let x_mat = Matrix::from_vec(n, d, x_data).map_err(|e| WorldModelError::ProbeInput {
        detail: format!("feature matrix build failed: {e}"),
    })?;
    let w = if y_max_abs > 1e100 {
        let y_scaled: Vec<f64> = y_centered.iter().map(|&dy| dy / y_max_abs).collect();
        let mut ws =
            ridge_solve_svd(&x_mat, &y_scaled, alpha).map_err(|e| WorldModelError::ProbeInput {
                detail: format!("SVD ridge fit failed: {e}"),
            })?;
        for coeff in &mut ws {
            *coeff *= y_max_abs;
        }
        ws
    } else {
        ridge_solve_svd(&x_mat, &y_centered, alpha).map_err(|e| WorldModelError::ProbeInput {
            detail: format!("SVD ridge fit failed: {e}"),
        })?
    };
    Ok((w, y_mean, mean, std))
}

fn predict_standardized(
    samples: &[ProbeSample],
    w: &[f64],
    intercept: f64,
    mean: &[f64],
    std: &[f64],
) -> Vec<f64> {
    samples
        .iter()
        .map(|s| {
            let mut pred = intercept;
            for (((&wj, &val), &m), &sd) in w
                .iter()
                .zip(s.latent.iter())
                .zip(mean.iter())
                .zip(std.iter())
            {
                pred += wj * ((val - m) / sd);
            }
            pred
        })
        .collect()
}

fn compute_rmse(samples: &[ProbeSample], preds: &[f64]) -> f64 {
    let mut max_err = 0.0_f64;
    for (s, &p) in samples.iter().zip(preds.iter()) {
        let e = (s.target - p).abs();
        if !e.is_finite() {
            return f64::INFINITY;
        }
        if e > max_err {
            max_err = e;
        }
    }
    if max_err == 0.0 {
        return 0.0;
    }
    let mut sum = 0.0;
    for (s, &p) in samples.iter().zip(preds.iter()) {
        let scaled = (s.target - p) / max_err;
        sum += scaled * scaled;
    }
    // Take the root before restoring units: the RMS can fit even when its square cannot.
    (sum / (samples.len().max(1) as f64)).sqrt() * max_err
}

fn compute_r2(samples: &[ProbeSample], preds: &[f64]) -> f64 {
    scaled_r2(samples.iter().map(|s| s.target), preds, false)
}

// Center and scale before computing the mean and squaring. A fixed tolerance
// on either sum of squares makes the score depend on the target's units.
fn scaled_r2(
    targets: impl ExactSizeIterator<Item = f64> + Clone,
    preds: &[f64],
    require_finite_sums: bool,
) -> f64 {
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    let mut max_error = 0.0_f64;
    for (y, &p) in targets.clone().zip(preds) {
        let error = (y - p).abs();
        if !error.is_finite() {
            return f64::NAN;
        }
        lo = lo.min(y);
        hi = hi.max(y);
        max_error = max_error.max(error);
    }
    let origin = lo.midpoint(hi);
    let scale = max_error.max(hi - origin).max(origin - lo);
    if scale == 0.0 {
        return 1.0;
    }
    let centered = |y: f64| (y - origin) / scale;
    let mean = targets.clone().map(centered).sum::<f64>() / targets.len() as f64;
    let mut ss_res = 0.0;
    let mut ss_tot = 0.0;
    for (y, &p) in targets.zip(preds) {
        let r = (y - p) / scale;
        let t = centered(y) - mean;
        ss_res += r * r;
        ss_tot += t * t;
    }
    // Bootstrap and temporal controls refuse overflowing raw sums. Ridge
    // reports already accept large targets when the scaled ratio is finite.
    if require_finite_sums && !(ss_res.max(ss_tot) * scale * scale).is_finite() {
        return f64::NAN;
    }
    if lo == hi {
        // Exact predictions on a constant target returned above.
        0.0
    } else if ss_tot == 0.0 {
        // The residual dwarfs a nonzero spread and the ratio cannot fit.
        f64::NAN
    } else {
        1.0 - (ss_res / ss_tot)
    }
}

fn hash_str_u64(s: &str) -> u64 {
    let mut h = 0xcbf29ce484222325_u64;
    for &b in s.as_bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn shuffle_deterministic<T>(items: &mut [T], seed: u64) {
    let mut state = seed.max(1);
    for i in (1..items.len()).rev() {
        // xorshift64*
        state ^= state >> 12;
        state ^= state << 25;
        state ^= state >> 27;
        let r = state.wrapping_mul(0x2545_F491_4F6C_DD1D);
        let j = (r as usize) % (i + 1);
        items.swap(i, j);
    }
}

/// Summary table mapping `layer -> variable -> R^2` for partner reports.
#[must_use]
pub fn summarize_r2_matrix(
    reports: &[LatentProbeReport],
) -> BTreeMap<String, BTreeMap<String, f64>> {
    let mut out: BTreeMap<String, BTreeMap<String, f64>> = BTreeMap::new();
    for r in reports {
        out.entry(r.layer_name.clone())
            .or_default()
            .insert(r.variable_name.clone(), r.held_out_r2);
    }
    out
}

// ===========================================================================
// UWM-02 Controls: Group Splits, Baselines, Paired/Simultaneous Bootstrap,
// Temporal Metamorphic, Noise Ceiling, Label Timing, Lineage Hygiene, Held-Out T1
// ===========================================================================

/// Grouping key for leak-free train/val/test partitioning (`UWM-02` §2d).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GroupSplitKey {
    Clip,
    #[default]
    Drive,
    Device,
    GeoCell,
}

impl GroupSplitKey {
    pub fn parse(raw: &str) -> Result<Self, WorldModelError> {
        match raw.trim() {
            "clip" => Ok(Self::Clip),
            "drive" => Ok(Self::Drive),
            "device" => Ok(Self::Device),
            "geo-cell" | "geo_cell" => Ok(Self::GeoCell),
            other => Err(WorldModelError::ProbeInput {
                detail: format!(
                    "unsupported split key `{other}`; expected clip|drive|device|geo-cell"
                ),
            }),
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Clip => "clip",
            Self::Drive => "drive",
            Self::Device => "device",
            Self::GeoCell => "geo-cell",
        }
    }
}

/// Probe sample carrying group identifiers (`clip`, `drive`, `device`, `geo-cell`) and example-clip provenance.
#[derive(Debug, Clone, PartialEq)]
pub struct GroupedProbeSample {
    pub clip_id: String,
    pub drive_id: String,
    pub device_id: String,
    pub geo_cell_id: String,
    pub is_released_example_clip: bool,
    pub latent: Vec<f64>,
    pub target: f64,
}

impl GroupedProbeSample {
    #[must_use]
    pub fn group_id(&self, key: GroupSplitKey) -> &str {
        match key {
            GroupSplitKey::Clip => &self.clip_id,
            GroupSplitKey::Drive => &self.drive_id,
            GroupSplitKey::Device => &self.device_id,
            GroupSplitKey::GeoCell => &self.geo_cell_id,
        }
    }

    #[must_use]
    pub fn to_probe_sample(&self, key: GroupSplitKey) -> ProbeSample {
        ProbeSample {
            clip_id: self.group_id(key).to_owned(),
            latent: self.latent.clone(),
            target: self.target,
        }
    }
}

/// Verify strictly that no group under `key` straddles train and test partitions (`FROB-REF-512`).
pub fn verify_no_group_leakage(
    train: &[GroupedProbeSample],
    test: &[GroupedProbeSample],
    key: GroupSplitKey,
) -> Result<(), WorldModelError> {
    let tr: BTreeSet<String> = train.iter().map(|s| s.group_id(key).to_owned()).collect();
    let te: BTreeSet<String> = test.iter().map(|s| s.group_id(key).to_owned()).collect();
    verify_no_clip_leakage(&tr, &te)
}

/// Deterministic group-level train/test split by `clip | drive | device | geo-cell`.
pub fn split_grouped_samples(
    samples: &[GroupedProbeSample],
    key: GroupSplitKey,
    test_fraction: f64,
) -> Result<(Vec<GroupedProbeSample>, Vec<GroupedProbeSample>), WorldModelError> {
    if !(0.0 < test_fraction && test_fraction < 1.0) {
        return Err(WorldModelError::ProbeInput {
            detail: format!("test_fraction must be in (0, 1), got {test_fraction}"),
        });
    }
    let mut group_ids: Vec<String> = samples
        .iter()
        .map(|s| s.group_id(key).to_owned())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    if group_ids.len() < 2 {
        return Err(WorldModelError::ProbeInput {
            detail: format!(
                "group split by `{}` requires >= 2 distinct groups, got {}",
                key.as_str(),
                group_ids.len()
            ),
        });
    }
    group_ids.sort_by_key(|g| hash_str_u64(g));
    let n_test = ((group_ids.len() as f64) * test_fraction).round() as usize;
    let n_test = n_test.clamp(1, group_ids.len() - 1);
    let test_set: BTreeSet<String> = group_ids[..n_test].iter().cloned().collect();
    let mut train = Vec::new();
    let mut test = Vec::new();
    for s in samples {
        if test_set.contains(s.group_id(key)) {
            test.push(s.clone());
        } else {
            train.push(s.clone());
        }
    }
    verify_no_group_leakage(&train, &test, key)?;
    Ok((train, test))
}

/// Fit a group-split SVD ridge probe enforcing zero leakage under `key` (`UWM-02` §2d).
pub fn fit_grouped_ridge(
    layer_name: impl Into<String>,
    variable_name: impl Into<String>,
    unit: impl Into<String>,
    train: &[GroupedProbeSample],
    test: &[GroupedProbeSample],
    key: GroupSplitKey,
    alphas: &[f64],
) -> Result<LatentProbeReport, WorldModelError> {
    verify_no_group_leakage(train, test, key)?;
    let tr: Vec<ProbeSample> = train.iter().map(|s| s.to_probe_sample(key)).collect();
    let te: Vec<ProbeSample> = test.iter().map(|s| s.to_probe_sample(key)).collect();
    fit_clip_grouped_ridge(layer_name, variable_name, unit, &tr, &te, alphas)
}

/// `static-pix` trivial baseline (`UWM-02` §2b): 32x18 grayscale thumbnail + 8-bin histogram per RGB channel.
///
/// Accepts RGB `[h * w * 3]` (values in `[0, 1]` or `[0, 255]`) or grayscale `[h * w]`.
pub fn extract_static_pix_features(
    frame: &[f64],
    width: usize,
    height: usize,
    channels: usize,
) -> Result<Vec<f64>, WorldModelError> {
    if width == 0 || height == 0 || !(channels == 1 || channels == 3) {
        return Err(WorldModelError::ProbeInput {
            detail: "static-pix requires positive width, height, and 1 or 3 channels".to_owned(),
        });
    }
    let expected = width
        .checked_mul(height)
        .and_then(|n| n.checked_mul(channels))
        .ok_or_else(|| WorldModelError::ProbeInput {
            detail: "frame dimensions overflow".to_owned(),
        })?;
    if frame.len() != expected || frame.iter().any(|v| !v.is_finite()) {
        return Err(WorldModelError::ProbeInput {
            detail: "static-pix frame length mismatch or non-finite pixel".to_owned(),
        });
    }
    let max_val = frame.iter().copied().fold(0.0_f64, f64::max);
    let scale = if max_val > 1.0 { 1.0 / 255.0 } else { 1.0 };

    const TW: usize = 32;
    const TH: usize = 18;
    let mut feats = Vec::with_capacity(TW * TH + 24);
    for ty in 0..TH {
        let sy = (ty * height) / TH;
        for tx in 0..TW {
            let sx = (tx * width) / TW;
            let idx = (sy * width + sx) * channels;
            let gray = if channels == 3 {
                (0.299 * frame[idx] + 0.587 * frame[idx + 1] + 0.114 * frame[idx + 2]) * scale
            } else {
                frame[idx] * scale
            };
            feats.push(gray);
        }
    }
    let mut hists = [[0.0_f64; 8]; 3];
    let n_px = (width * height) as f64;
    for p in 0..(width * height) {
        for c in 0..3 {
            let raw = if channels == 3 {
                frame[p * 3 + c]
            } else {
                frame[p]
            };
            let norm = (raw * scale).clamp(0.0, 1.0);
            let bin = ((norm * 8.0).floor() as usize).min(7);
            hists[c][bin] += 1.0 / n_px;
        }
    }
    for hist in &hists {
        feats.extend_from_slice(hist);
    }
    Ok(feats)
}

/// `static-wm` helper (`UWM-02` §2b): build a static window repeating `last_frame` `num_frames` times.
pub fn build_static_wm_window(
    last_frame: &[f64],
    num_frames: usize,
) -> Result<Vec<Vec<f64>>, WorldModelError> {
    if num_frames == 0 || last_frame.is_empty() {
        return Err(WorldModelError::ProbeInput {
            detail: "static-wm window requires non-empty frame and num_frames > 0".to_owned(),
        });
    }
    Ok(vec![last_frame.to_vec(); num_frames])
}

/// `diff` trivial baseline (`UWM-02` §2b): 8x8 grid mean absolute consecutive frame difference
/// (window mean across all consecutive pairs + last pair = 128 features; exact 0 for constant frames).
pub fn extract_frame_diff_features(
    frames_gray: &[Vec<f64>],
    width: usize,
    height: usize,
) -> Result<Vec<f64>, WorldModelError> {
    if frames_gray.len() < 2 || width == 0 || height == 0 {
        return Err(WorldModelError::ProbeInput {
            detail: "diff baseline requires >= 2 grayscale frames and positive width/height"
                .to_owned(),
        });
    }
    let expected = width
        .checked_mul(height)
        .ok_or_else(|| WorldModelError::ProbeInput {
            detail: "frame dimensions overflow".to_owned(),
        })?;
    for f in frames_gray {
        if f.len() != expected || f.iter().any(|v| !v.is_finite()) {
            return Err(WorldModelError::ProbeInput {
                detail: "diff baseline frame length mismatch or non-finite value".to_owned(),
            });
        }
    }
    const G: usize = 8;
    let mut win_mean = [0.0_f64; G * G];
    let mut last_pair = [0.0_f64; G * G];
    let n_pairs = frames_gray.len() - 1;
    for pair_idx in 0..n_pairs {
        let a = &frames_gray[pair_idx];
        let b = &frames_gray[pair_idx + 1];
        let mut cell_sum = [0.0_f64; G * G];
        let mut cell_cnt = [0usize; G * G];
        for y in 0..height {
            let gy = ((y * G) / height).min(G - 1);
            for x in 0..width {
                let gx = ((x * G) / width).min(G - 1);
                let cell = gy * G + gx;
                cell_sum[cell] += (b[y * width + x] - a[y * width + x]).abs();
                cell_cnt[cell] += 1;
            }
        }
        for c in 0..(G * G) {
            let val = if cell_cnt[c] > 0 {
                cell_sum[c] / (cell_cnt[c] as f64)
            } else {
                0.0
            };
            win_mean[c] += val / (n_pairs as f64);
            if pair_idx + 1 == n_pairs {
                last_pair[c] = val;
            }
        }
    }
    let mut out = Vec::with_capacity(G * G * 2);
    out.extend_from_slice(&win_mean);
    out.extend_from_slice(&last_pair);
    Ok(out)
}

/// Summary of the two-level pyramidal Lucas–Kanade `flow` baseline (`UWM-02` §2b).
#[derive(Debug, Clone, PartialEq)]
pub struct PyramidalFlowSummary {
    /// 8x8 grid mean `(u, v, |u|)` (192 features) followed by global affine `(tx, ty, div, curl)` (4 features).
    pub features: Vec<f64>,
    pub mean_u_px: f64,
    pub mean_v_px: f64,
    pub mean_mag_px: f64,
    pub affine_tx: f64,
    pub affine_ty: f64,
    pub affine_divergence: f64,
    pub affine_curl: f64,
}

fn bilinear_sample(img: &[f64], w: usize, h: usize, x: f64, y: f64) -> f64 {
    let xc = x.clamp(0.0, (w - 1) as f64);
    let yc = y.clamp(0.0, (h - 1) as f64);
    let x0 = xc.floor() as usize;
    let y0 = yc.floor() as usize;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let fx = xc - (x0 as f64);
    let fy = yc - (y0 as f64);
    let v00 = img[y0 * w + x0];
    let v10 = img[y0 * w + x1];
    let v01 = img[y1 * w + x0];
    let v11 = img[y1 * w + x1];
    (1.0 - fy) * ((1.0 - fx) * v00 + fx * v10) + fy * ((1.0 - fx) * v01 + fx * v11)
}

fn downsample_2x(img: &[f64], w: usize, h: usize) -> (Vec<f64>, usize, usize) {
    let cw = (w / 2).max(1);
    let ch = (h / 2).max(1);
    let mut out = vec![0.0_f64; cw * ch];
    for cy in 0..ch {
        let y0 = (cy * 2).min(h - 1);
        let y1 = (y0 + 1).min(h - 1);
        for cx in 0..cw {
            let x0 = (cx * 2).min(w - 1);
            let x1 = (x0 + 1).min(w - 1);
            out[cy * cw + cx] =
                0.25 * (img[y0 * w + x0] + img[y0 * w + x1] + img[y1 * w + x0] + img[y1 * w + x1]);
        }
    }
    (out, cw, ch)
}

#[allow(clippy::too_many_arguments)]
fn lk_refine_level(
    i0: &[f64],
    i1: &[f64],
    w: usize,
    h: usize,
    u_flow: &mut [f64],
    v_flow: &mut [f64],
    radius: isize,
    iters: usize,
) {
    // Central-difference spatial gradients on I0 (precomputed once per level).
    let mut gx0 = vec![0.0_f64; w * h];
    let mut gy0 = vec![0.0_f64; w * h];
    for y in 1..h.saturating_sub(1) {
        for x in 1..w.saturating_sub(1) {
            gx0[y * w + x] = 0.5 * (i0[y * w + (x + 1)] - i0[y * w + (x - 1)]);
            gy0[y * w + x] = 0.5 * (i0[(y + 1) * w + x] - i0[(y - 1) * w + x]);
        }
    }
    let margin = (radius as usize).max(2);
    if w <= 2 * margin || h <= 2 * margin {
        return;
    }
    for y in margin..(h - margin) {
        for x in margin..(w - margin) {
            let mut sxx = 0.0;
            let mut sxy = 0.0;
            let mut syy = 0.0;
            for dy in -radius..=radius {
                let yy = (y as isize + dy) as usize;
                for dx in -radius..=radius {
                    let xx = (x as isize + dx) as usize;
                    let ix = gx0[yy * w + xx];
                    let iy = gy0[yy * w + xx];
                    sxx += ix * ix;
                    sxy += ix * iy;
                    syy += iy * iy;
                }
            }
            let det = sxx * syy - sxy * sxy;
            if det <= 1e-10 {
                continue;
            }
            let mut u = u_flow[y * w + x];
            let mut v = v_flow[y * w + x];
            for _ in 0..iters {
                let mut b0 = 0.0;
                let mut b1 = 0.0;
                for dy in -radius..=radius {
                    let yy = (y as isize + dy) as usize;
                    for dx in -radius..=radius {
                        let xx = (x as isize + dx) as usize;
                        let ix = gx0[yy * w + xx];
                        let iy = gy0[yy * w + xx];
                        let warped = bilinear_sample(i1, w, h, (xx as f64) + u, (yy as f64) + v);
                        let it = warped - i0[yy * w + xx];
                        b0 -= ix * it;
                        b1 -= iy * it;
                    }
                }
                let du = (syy * b0 - sxy * b1) / det;
                let dv = (-sxy * b0 + sxx * b1) / det;
                if !du.is_finite() || !dv.is_finite() {
                    break;
                }
                u = (u + du).clamp(-((w / 2) as f64), (w / 2) as f64);
                v = (v + dv).clamp(-((h / 2) as f64), (h / 2) as f64);
                if du.abs() + dv.abs() < 1e-6 {
                    break;
                }
            }
            u_flow[y * w + x] = u;
            v_flow[y * w + x] = v;
        }
    }
}

fn solve_3x3_linear(a: [[f64; 3]; 3], b: [f64; 3]) -> [f64; 3] {
    let mut m = [
        [a[0][0], a[0][1], a[0][2], b[0]],
        [a[1][0], a[1][1], a[1][2], b[1]],
        [a[2][0], a[2][1], a[2][2], b[2]],
    ];
    for col in 0..3 {
        let mut piv = col;
        for row in (col + 1)..3 {
            if m[row][col].abs() > m[piv][col].abs() {
                piv = row;
            }
        }
        if m[piv][col].abs() < 1e-12 {
            return [0.0; 3];
        }
        m.swap(col, piv);
        let div = m[col][col];
        for item in m[col].iter_mut().skip(col) {
            *item /= div;
        }
        for row in 0..3 {
            if row != col {
                let factor = m[row][col];
                let pivot_row = m[col];
                for (item, &p_val) in m[row].iter_mut().zip(pivot_row.iter()).skip(col) {
                    *item -= factor * p_val;
                }
            }
        }
    }
    [m[0][3], m[1][3], m[2][3]]
}

/// Two-level pyramidal Lucas–Kanade `flow` trivial baseline (`UWM-02` §2b).
///
/// Computes coarse-to-fine optical flow between `frame_a` and `frame_b` (`width x height` grayscale),
/// returning 8x8 grid mean `(u, v, |u|)` + global affine flow `(tx, ty, divergence, curl)`.
pub fn extract_pyramidal_lk_flow(
    frame_a: &[f64],
    frame_b: &[f64],
    width: usize,
    height: usize,
) -> Result<PyramidalFlowSummary, WorldModelError> {
    if width < 16 || height < 16 {
        return Err(WorldModelError::ProbeInput {
            detail: "pyramidal LK flow requires frame size >= 16x16".to_owned(),
        });
    }
    let expected = width
        .checked_mul(height)
        .ok_or_else(|| WorldModelError::ProbeInput {
            detail: "frame dimensions overflow".to_owned(),
        })?;
    if frame_a.len() != expected
        || frame_b.len() != expected
        || frame_a.iter().any(|v| !v.is_finite())
        || frame_b.iter().any(|v| !v.is_finite())
    {
        return Err(WorldModelError::ProbeInput {
            detail: "pyramidal LK frame size mismatch or non-finite value".to_owned(),
        });
    }

    // Level 1 (coarse 2x downsampled)
    let (ca, cw, ch) = downsample_2x(frame_a, width, height);
    let (cb, _, _) = downsample_2x(frame_b, width, height);
    let mut cu = vec![0.0_f64; cw * ch];
    let mut cv = vec![0.0_f64; cw * ch];
    lk_refine_level(&ca, &cb, cw, ch, &mut cu, &mut cv, 2, 6);

    // Upsample 2x to Level 0 (fine) and refine
    let mut fu = vec![0.0_f64; width * height];
    let mut fv = vec![0.0_f64; width * height];
    for y in 0..height {
        let cy = (y / 2).min(ch - 1);
        for x in 0..width {
            let cx = (x / 2).min(cw - 1);
            fu[y * width + x] = 2.0 * cu[cy * cw + cx];
            fv[y * width + x] = 2.0 * cv[cy * cw + cx];
        }
    }
    lk_refine_level(frame_a, frame_b, width, height, &mut fu, &mut fv, 2, 6);

    // Restrict summary statistics to interior pixels avoiding boundary warp artifacts.
    let margin = 4usize.min(width / 4).min(height / 4);
    const G: usize = 8;
    let mut grid_u = [0.0_f64; G * G];
    let mut grid_v = [0.0_f64; G * G];
    let mut grid_m = [0.0_f64; G * G];
    let mut grid_cnt = [0usize; G * G];

    let xc = 0.5 * (width as f64);
    let yc = 0.5 * (height as f64);
    let mut ata = [[0.0_f64; 3]; 3];
    let mut atu = [0.0_f64; 3];
    let mut atv = [0.0_f64; 3];
    let mut sum_u = 0.0;
    let mut sum_v = 0.0;
    let mut sum_m = 0.0;
    let mut total_cnt = 0usize;

    for y in margin..(height - margin) {
        let gy = (((y - margin) * G) / (height - 2 * margin)).min(G - 1);
        for x in margin..(width - margin) {
            let gx = (((x - margin) * G) / (width - 2 * margin)).min(G - 1);
            let u = fu[y * width + x];
            let v = fv[y * width + x];
            let mag = u.hypot(v);
            let c = gy * G + gx;
            grid_u[c] += u;
            grid_v[c] += v;
            grid_m[c] += mag;
            grid_cnt[c] += 1;

            sum_u += u;
            sum_v += v;
            sum_m += mag;
            total_cnt += 1;

            let p = [1.0, (x as f64) - xc, (y as f64) - yc];
            for r in 0..3 {
                atu[r] += p[r] * u;
                atv[r] += p[r] * v;
                for k in 0..3 {
                    ata[r][k] += p[r] * p[k];
                }
            }
        }
    }

    let mut features = Vec::with_capacity(G * G * 3 + 4);
    for c in 0..(G * G) {
        let n = grid_cnt[c].max(1) as f64;
        features.push(grid_u[c] / n);
        features.push(grid_v[c] / n);
        features.push(grid_m[c] / n);
    }
    let cu_aff = solve_3x3_linear(ata, atu);
    let cv_aff = solve_3x3_linear(ata, atv);
    let affine_tx = cu_aff[0];
    let affine_ty = cv_aff[0];
    let affine_divergence = cu_aff[1] + cv_aff[2];
    let affine_curl = cv_aff[1] - cu_aff[2];
    features.extend_from_slice(&[affine_tx, affine_ty, affine_divergence, affine_curl]);

    let denom = total_cnt.max(1) as f64;
    Ok(PyramidalFlowSummary {
        features,
        mean_u_px: sum_u / denom,
        mean_v_px: sum_v / denom,
        mean_mag_px: sum_m / denom,
        affine_tx,
        affine_ty,
        affine_divergence,
        affine_curl,
    })
}

/// Paired group-bootstrap result for `Delta R^2 = R^2_layer - max_b R^2_baseline` (`UWM-02` §2b).
#[derive(Debug, Clone, PartialEq)]
pub struct PairedDeltaR2Interval {
    pub layer_r2: f64,
    pub best_baseline_name: String,
    pub best_baseline_r2: f64,
    pub delta_r2: f64,
    pub ci95_low: f64,
    pub ci95_high: f64,
    pub bootstrap_draws: usize,
    pub seed: u64,
}

fn r2_from_slice(y_true: &[f64], y_pred: &[f64]) -> f64 {
    scaled_r2(y_true.iter().copied(), y_pred, true)
}

struct SplitMix64(u64);
impl SplitMix64 {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn next_usize(&mut self, bound: usize) -> usize {
        if bound <= 1 {
            0
        } else {
            (self.next_u64() as usize) % bound
        }
    }
}

fn quantile_sorted(sorted: &[f64], q: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let pos = q.clamp(0.0, 1.0) * ((sorted.len() - 1) as f64);
    let lo = pos.floor() as usize;
    let hi = (lo + 1).min(sorted.len() - 1);
    let frac = pos - (lo as f64);
    sorted[lo] * (1.0 - frac) + sorted[hi] * frac
}

/// Paired group-bootstrap 95% CI for `Delta R^2 = R^2_layer - max_b R^2_b` (`UWM-02` §2b).
///
/// Groups are resampled with replacement; layer and every baseline are scored on the exact same resample.
pub fn paired_group_bootstrap_delta_r2(
    group_ids: &[String],
    y_true: &[f64],
    layer_pred: &[f64],
    baseline_preds: &BTreeMap<String, Vec<f64>>,
    n_boot: usize,
    seed: u64,
) -> Result<PairedDeltaR2Interval, WorldModelError> {
    let n = y_true.len();
    if n == 0
        || group_ids.len() != n
        || layer_pred.len() != n
        || baseline_preds.is_empty()
        || n_boot == 0
    {
        return Err(WorldModelError::ProbeInput {
            detail: "paired bootstrap requires non-empty aligned targets, groups, layer_pred, baselines, and n_boot > 0".to_owned(),
        });
    }
    if y_true.iter().any(|v| !v.is_finite()) || layer_pred.iter().any(|v| !v.is_finite()) {
        return Err(WorldModelError::ProbeInput {
            detail: "paired bootstrap requires finite y_true and layer_pred values".to_owned(),
        });
    }
    for (bname, bpred) in baseline_preds {
        if bpred.len() != n {
            return Err(WorldModelError::ProbeInput {
                detail: format!("baseline `{bname}` prediction length mismatch"),
            });
        }
        if bpred.iter().any(|v| !v.is_finite()) {
            return Err(WorldModelError::ProbeInput {
                detail: format!("baseline `{bname}` contains non-finite prediction"),
            });
        }
    }
    let layer_r2 = r2_from_slice(y_true, layer_pred);
    let mut best_baseline_name = String::new();
    let mut best_baseline_r2 = f64::NEG_INFINITY;
    for (bname, bpred) in baseline_preds {
        let r2 = r2_from_slice(y_true, bpred);
        if !r2.is_finite() {
            return Err(WorldModelError::ProbeInput {
                detail: format!(
                    "paired bootstrap baseline `{bname}` R^2 overflowed finite floating-point range"
                ),
            });
        }
        if r2 > best_baseline_r2 {
            best_baseline_r2 = r2;
            best_baseline_name = bname.clone();
        }
    }
    let delta_r2 = layer_r2 - best_baseline_r2;
    if !(layer_r2.is_finite() && best_baseline_r2.is_finite() && delta_r2.is_finite()) {
        return Err(WorldModelError::ProbeInput {
            detail: "paired bootstrap R^2 overflowed finite floating-point range".to_owned(),
        });
    }

    let mut by_group: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (idx, g) in group_ids.iter().enumerate() {
        by_group.entry(g.as_str()).or_default().push(idx);
    }
    let groups: Vec<Vec<usize>> = by_group.into_values().collect();
    let m = groups.len();
    let base_vecs: Vec<&[f64]> = baseline_preds.values().map(Vec::as_slice).collect();

    let mut rng = SplitMix64(seed);
    let mut draws = Vec::with_capacity(n_boot);
    let mut ry = Vec::with_capacity(n);
    let mut rl = Vec::with_capacity(n);
    let mut rb = Vec::with_capacity(n);

    for _ in 0..n_boot {
        ry.clear();
        rl.clear();
        let mut sampled_indices = Vec::with_capacity(n);
        for _ in 0..m {
            let g_idx = rng.next_usize(m);
            sampled_indices.extend_from_slice(&groups[g_idx]);
        }
        for &i in &sampled_indices {
            ry.push(y_true[i]);
            rl.push(layer_pred[i]);
        }
        let l_r2 = r2_from_slice(&ry, &rl);
        let mut max_b_r2 = f64::NEG_INFINITY;
        for bv in &base_vecs {
            rb.clear();
            for &i in &sampled_indices {
                rb.push(bv[i]);
            }
            let r2 = r2_from_slice(&ry, &rb);
            if !r2.is_finite() {
                return Err(WorldModelError::ProbeInput {
                    detail:
                        "paired bootstrap baseline draw R^2 overflowed finite floating-point range"
                            .to_owned(),
                });
            }
            if r2 > max_b_r2 {
                max_b_r2 = r2;
            }
        }
        let draw = l_r2 - max_b_r2;
        if !draw.is_finite() {
            return Err(WorldModelError::ProbeInput {
                detail: "paired bootstrap draw R^2 overflowed finite floating-point range"
                    .to_owned(),
            });
        }
        draws.push(draw);
    }
    draws.sort_by(f64::total_cmp);
    Ok(PairedDeltaR2Interval {
        layer_r2,
        best_baseline_name,
        best_baseline_r2,
        delta_r2,
        ci95_low: quantile_sorted(&draws, 0.025),
        ci95_high: quantile_sorted(&draws, 0.975),
        bootstrap_draws: n_boot,
        seed,
    })
}

/// One layer entry in a validation-chosen layer profile with both pointwise and simultaneous 95% intervals (`UWM-02` §2g).
#[derive(Debug, Clone, PartialEq)]
pub struct LayerProfileEntry {
    pub layer_name: String,
    pub val_r2: f64,
    pub test_r2: f64,
    pub test_delta_r2: f64,
    pub pointwise_ci95: (f64, f64),
    pub simultaneous_ci95: (f64, f64),
}

/// Validation-selected layer report (`l* = argmax_l R^2_val(l)`) plus full profile with simultaneous CIs.
#[derive(Debug, Clone, PartialEq)]
pub struct ValidatedLayerSelection {
    pub chosen_layer: String,
    pub chosen_val_r2: f64,
    pub chosen_test_r2: f64,
    pub chosen_test_delta_r2: f64,
    pub profile: Vec<LayerProfileEntry>,
}

/// Choose `l*` strictly on validation `R^2` (never test) and compute simultaneous 95% max-statistic intervals (`UWM-02` §2g).
#[allow(clippy::too_many_arguments)]
pub fn select_validation_layer_and_simultaneous_ci(
    layer_names: &[String],
    val_r2_by_layer: &[f64],
    test_group_ids: &[String],
    test_y_true: &[f64],
    test_preds_by_layer: &[Vec<f64>],
    test_baseline_preds: &BTreeMap<String, Vec<f64>>,
    n_boot: usize,
    seed: u64,
) -> Result<ValidatedLayerSelection, WorldModelError> {
    let l_count = layer_names.len();
    if l_count == 0
        || val_r2_by_layer.len() != l_count
        || test_preds_by_layer.len() != l_count
        || test_y_true.is_empty()
        || test_group_ids.len() != test_y_true.len()
        || test_baseline_preds.is_empty()
        || n_boot == 0
    {
        return Err(WorldModelError::ProbeInput {
            detail: "invalid layer profile inputs for validation selection".to_owned(),
        });
    }
    if val_r2_by_layer.iter().any(|v| !v.is_finite()) || test_y_true.iter().any(|v| !v.is_finite())
    {
        return Err(WorldModelError::ProbeInput {
            detail: "non-finite val_r2 or test_y_true in layer selection".to_owned(),
        });
    }
    let n_test = test_y_true.len();
    for (l_idx, lp) in test_preds_by_layer.iter().enumerate() {
        if lp.len() != n_test || lp.iter().any(|v| !v.is_finite()) {
            return Err(WorldModelError::ProbeInput {
                detail: format!(
                    "layer `{}` test predictions must have length {n_test} and be finite",
                    layer_names[l_idx]
                ),
            });
        }
    }
    for (bname, bp) in test_baseline_preds {
        if bp.len() != n_test || bp.iter().any(|v| !v.is_finite()) {
            return Err(WorldModelError::ProbeInput {
                detail: format!(
                    "baseline `{bname}` test predictions must have length {n_test} and be finite"
                ),
            });
        }
    }
    let mut best_idx = 0usize;
    let mut best_val = f64::NEG_INFINITY;
    for (i, &vr) in val_r2_by_layer.iter().enumerate() {
        if vr > best_val {
            best_val = vr;
            best_idx = i;
        }
    }

    let mut by_group: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (idx, g) in test_group_ids.iter().enumerate() {
        by_group.entry(g.as_str()).or_default().push(idx);
    }
    let groups: Vec<Vec<usize>> = by_group.into_values().collect();
    let m = groups.len();
    let base_vecs: Vec<&[f64]> = test_baseline_preds.values().map(Vec::as_slice).collect();

    let mut best_base_point = f64::NEG_INFINITY;
    for b in &base_vecs {
        let r2 = r2_from_slice(test_y_true, b);
        if !r2.is_finite() {
            return Err(WorldModelError::ProbeInput {
                detail: "layer selection baseline R^2 overflowed finite floating-point range"
                    .to_owned(),
            });
        }
        if r2 > best_base_point {
            best_base_point = r2;
        }
    }
    let test_r2_point: Vec<f64> = test_preds_by_layer
        .iter()
        .map(|p| r2_from_slice(test_y_true, p))
        .collect();
    let delta_point: Vec<f64> = test_r2_point.iter().map(|&r| r - best_base_point).collect();
    if !best_base_point.is_finite()
        || test_r2_point.iter().any(|r| !r.is_finite())
        || delta_point.iter().any(|d| !d.is_finite())
    {
        return Err(WorldModelError::ProbeInput {
            detail: "layer selection R^2 overflowed finite floating-point range".to_owned(),
        });
    }

    let mut rng = SplitMix64(seed);
    let mut boot_deltas: Vec<Vec<f64>> = vec![Vec::with_capacity(n_boot); l_count];
    let mut ry = Vec::with_capacity(test_y_true.len());
    let mut rp = Vec::with_capacity(test_y_true.len());

    for _ in 0..n_boot {
        let mut sampled = Vec::with_capacity(test_y_true.len());
        for _ in 0..m {
            sampled.extend_from_slice(&groups[rng.next_usize(m)]);
        }
        ry.clear();
        for &i in &sampled {
            ry.push(test_y_true[i]);
        }
        let mut max_b = f64::NEG_INFINITY;
        for bv in &base_vecs {
            rp.clear();
            for &i in &sampled {
                rp.push(bv[i]);
            }
            let r2 = r2_from_slice(&ry, &rp);
            if !r2.is_finite() {
                return Err(WorldModelError::ProbeInput {
                    detail: "layer selection baseline bootstrap draw R^2 overflowed finite range"
                        .to_owned(),
                });
            }
            if r2 > max_b {
                max_b = r2;
            }
        }
        for (l_idx, lp) in test_preds_by_layer.iter().enumerate() {
            rp.clear();
            for &i in &sampled {
                rp.push(lp[i]);
            }
            let draw = r2_from_slice(&ry, &rp) - max_b;
            if !draw.is_finite() {
                return Err(WorldModelError::ProbeInput {
                    detail: "layer selection bootstrap draw R^2 overflowed finite range".to_owned(),
                });
            }
            boot_deltas[l_idx].push(draw);
        }
    }

    // Keep both deviations and their RMS in the same bounded coordinates.
    // Even a finite score can overflow when squared in the original units.
    let mut max_stats = vec![0.0_f64; n_boot];
    let mut stds = Vec::with_capacity(l_count);
    let mut pw_cis = Vec::with_capacity(l_count);
    for draws in &boot_deltas {
        let (origin, scale, mean) = centered_coordinates(draws.iter().copied());
        let deviation = |d: f64| (d - origin) / scale - mean;
        let sum_sq = draws.iter().map(|&d| deviation(d).powi(2)).sum::<f64>();
        let sd = (sum_sq / n_boot as f64).sqrt();
        if sd > 0.0 {
            // Keep draw indices paired across layers until after studentization.
            for (mx, &d) in max_stats.iter_mut().zip(draws) {
                *mx = mx.max(deviation(d).abs() / sd);
            }
        }
        stds.push(sd * scale);
        let mut sorted = draws.clone();
        sorted.sort_by(f64::total_cmp);
        pw_cis.push((
            quantile_sorted(&sorted, 0.025),
            quantile_sorted(&sorted, 0.975),
        ));
    }

    max_stats.sort_by(f64::total_cmp);
    let crit = quantile_sorted(&max_stats, 0.95);

    let mut profile = Vec::with_capacity(l_count);
    for l_idx in 0..l_count {
        let half = crit * stds[l_idx];
        let sim_lo = (delta_point[l_idx] - half).min(pw_cis[l_idx].0);
        let sim_hi = (delta_point[l_idx] + half).max(pw_cis[l_idx].1);
        if !sim_lo.is_finite() || !sim_hi.is_finite() {
            return Err(WorldModelError::ProbeInput {
                detail: "layer selection simultaneous interval overflowed finite range".to_owned(),
            });
        }
        profile.push(LayerProfileEntry {
            layer_name: layer_names[l_idx].clone(),
            val_r2: val_r2_by_layer[l_idx],
            test_r2: test_r2_point[l_idx],
            test_delta_r2: delta_point[l_idx],
            pointwise_ci95: pw_cis[l_idx],
            simultaneous_ci95: (sim_lo, sim_hi),
        });
    }

    Ok(ValidatedLayerSelection {
        chosen_layer: layer_names[best_idx].clone(),
        chosen_val_r2: val_r2_by_layer[best_idx],
        chosen_test_r2: test_r2_point[best_idx],
        chosen_test_delta_r2: delta_point[best_idx],
        profile,
    })
}

/// Classification of the temporal metamorphic control (`UWM-02` §2c).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TemporalMetamorphicReading {
    Temporal,
    SceneContext,
    Mixed,
}

impl TemporalMetamorphicReading {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Temporal => "temporal",
            Self::SceneContext => "scene-context",
            Self::Mixed => "mixed",
        }
    }
}

/// Output of the temporal metamorphic control (`W1` vs `W2` stride 2x vs `W_sh` shuffled order).
#[derive(Debug, Clone, PartialEq)]
pub struct TemporalMetamorphicReport {
    pub calibration_a: f64,
    pub calibration_b: f64,
    pub rho_stride: f64,
    pub shuffle_drop: f64,
    pub r2_w1: f64,
    pub r2_w_sh: f64,
    pub eligible_stride_clips: usize,
    pub reading: TemporalMetamorphicReading,
}

// For a nonempty finite series, return an origin, scale, and mean in
// coordinates (x - origin) / scale. Constants have exactly zero offset.
fn centered_coordinates(values: impl ExactSizeIterator<Item = f64> + Clone) -> (f64, f64, f64) {
    let n = values.len() as f64;
    let lo = values.clone().fold(f64::INFINITY, f64::min);
    let hi = values.clone().fold(f64::NEG_INFINITY, f64::max);
    let origin = lo.midpoint(hi);
    // Keep even subnormal differences visible when squaring.
    let scale = (hi - origin).max(origin - lo).max(f64::MIN_POSITIVE);
    let mean = values.map(|v| (v - origin) / scale).sum::<f64>() / n;
    (origin, scale, mean)
}

// Least-squares intercept and slope on aligned finite pairs. Both the
// temporal calibration and sensor reliability use cov(x,y) / var(x).
// None means that x is constant, for which the two controls differ.
fn control_regression(
    x: &[f64],
    y: &[f64],
    context: &str,
) -> Result<Option<(f64, f64)>, WorldModelError> {
    let (x0, sx, mx) = centered_coordinates(x.iter().copied());
    let (y0, sy, my) = centered_coordinates(y.iter().copied());
    let mut sxx = 0.0;
    let mut sxy = 0.0;
    for (&xi, &yi) in x.iter().zip(y) {
        let dx = (xi - x0) / sx - mx;
        let dy = (yi - y0) / sy - my;
        sxx += dx * dx;
        sxy += dx * dy;
    }
    // Retain the controls' overflow refusal in the original units.
    if !(sxx * sx * sx).is_finite() || !(sxy * sx * sy).is_finite() {
        return Err(WorldModelError::ProbeInput {
            detail: format!("{context} variance or covariance overflowed finite range"),
        });
    }
    if sxx == 0.0 {
        return Ok(None);
    }
    let normalized_slope = sxy / sxx;
    let units = sy / sx;
    let slope = if units.is_finite() {
        normalized_slope * units
    } else {
        // A large scale ratio can still describe a flat response.
        normalized_slope * sy / sx
    };
    let intercept = (-slope).mul_add(x0, y0) + (my - normalized_slope * mx) * sy;
    if !intercept.is_finite() || !slope.is_finite() {
        return Err(WorldModelError::ProbeInput {
            detail: format!("{context} coefficients overflowed finite range"),
        });
    }
    Ok(Some((intercept, slope)))
}

/// Evaluate temporal metamorphic control (`UWM-02` §2c).
///
/// Calibrates `v_tilde = a + b * v_hat` on `(val_pred_w1, val_true)`, computes
/// `rho_stride = median(v_tilde(W2) / v_tilde(W1))` over held-out clips with `|v| > value_floor`
/// and `2 * |v|` within `train_abs_max`, and computes `shuffle_drop = 1 - R^2(W_sh) / R^2(W1)`.
#[allow(clippy::too_many_arguments)]
pub fn evaluate_temporal_metamorphic(
    val_true: &[f64],
    val_pred_w1: &[f64],
    test_true: &[f64],
    test_pred_w1: &[f64],
    test_pred_w2: &[f64],
    test_pred_w_sh: &[f64],
    value_floor: f64,
    train_abs_max: f64,
    stride_band: (f64, f64),
    min_shuffle_drop: f64,
) -> Result<TemporalMetamorphicReport, WorldModelError> {
    let nv = val_true.len();
    let nt = test_true.len();
    if nv < 2
        || val_pred_w1.len() != nv
        || nt < 2
        || test_pred_w1.len() != nt
        || test_pred_w2.len() != nt
        || test_pred_w_sh.len() != nt
    {
        return Err(WorldModelError::ProbeInput {
            detail:
                "temporal metamorphic control requires aligned val/test predictions (>= 2 samples)"
                    .to_owned(),
        });
    }
    if !value_floor.is_finite()
        || !train_abs_max.is_finite()
        || !stride_band.0.is_finite()
        || !stride_band.1.is_finite()
        || stride_band.0 > stride_band.1
        || !min_shuffle_drop.is_finite()
        || val_true.iter().any(|v| !v.is_finite())
        || val_pred_w1.iter().any(|v| !v.is_finite())
        || test_true.iter().any(|v| !v.is_finite())
        || test_pred_w1.iter().any(|v| !v.is_finite())
        || test_pred_w2.iter().any(|v| !v.is_finite())
        || test_pred_w_sh.iter().any(|v| !v.is_finite())
    {
        return Err(WorldModelError::ProbeInput {
            detail: "temporal metamorphic control inputs must be finite with stride_band.0 <= stride_band.1".to_owned(),
        });
    }
    // Ordinary least-squares calibration v_tilde = a + b * v_hat on validation groups.
    let (cal_a, cal_b) =
        control_regression(val_pred_w1, val_true, "temporal metamorphic calibration")?
            .unwrap_or((0.0, 1.0));

    let mut ratios = Vec::new();
    for i in 0..nt {
        let v = test_true[i].abs();
        if v > value_floor && 2.0 * v <= train_abs_max {
            let t1 = cal_a + cal_b * test_pred_w1[i];
            let t2 = cal_a + cal_b * test_pred_w2[i];
            if t1.is_finite() && t1 != 0.0 && t2.is_finite() {
                let ratio = t2 / t1;
                if ratio.is_finite() {
                    ratios.push(ratio);
                }
            }
        }
    }
    if ratios.is_empty() {
        return Err(WorldModelError::ProbeInput {
            detail: "no eligible held-out clips satisfy |v| > floor and 2|v| <= train_abs_max"
                .to_owned(),
        });
    }
    ratios.sort_by(f64::total_cmp);
    let rho_stride = quantile_sorted(&ratios, 0.5);

    let r2_w1 = r2_from_slice(test_true, test_pred_w1);
    let r2_w_sh = r2_from_slice(test_true, test_pred_w_sh);
    // Only a positive unperturbed R^2 has a meaningful fractional shuffle drop;
    // negative or zero baseline R^2 can never be classified as `Temporal`.
    let shuffle_drop = if r2_w1 > 1e-12 {
        1.0 - (r2_w_sh / r2_w1)
    } else {
        0.0
    };
    if !(rho_stride.is_finite()
        && r2_w1.is_finite()
        && r2_w_sh.is_finite()
        && shuffle_drop.is_finite())
    {
        return Err(WorldModelError::ProbeInput {
            detail: "temporal metamorphic metrics overflowed finite floating-point range"
                .to_owned(),
        });
    }

    let reading = if r2_w1 > 1e-12
        && rho_stride >= stride_band.0
        && rho_stride <= stride_band.1
        && shuffle_drop >= min_shuffle_drop
    {
        TemporalMetamorphicReading::Temporal
    } else if (rho_stride - 1.0).abs() < 0.15 && shuffle_drop < 0.10 {
        TemporalMetamorphicReading::SceneContext
    } else {
        TemporalMetamorphicReading::Mixed
    };

    Ok(TemporalMetamorphicReport {
        calibration_a: cal_a,
        calibration_b: cal_b,
        rho_stride,
        shuffle_drop,
        r2_w1,
        r2_w_sh,
        eligible_stride_clips: ratios.len(),
        reading,
    })
}

/// Noise ceiling reliability result per stratum (`UWM-02` §2e).
#[derive(Debug, Clone, PartialEq)]
pub enum NoiseCeilingResult {
    Valid {
        stratum: String,
        reliability_r2_ceiling: f64,
        n_samples: usize,
    },
    CeilingInvalid {
        stratum: String,
        reason: String,
    },
}

/// Estimate reliability noise ceiling `cov(y_a, y_b) / var(y_a)` from two independent sensors (`UWM-02` §2e).
///
/// Marks strata whose sensor noise correlates with scene flags (`urban_canyon`, `tunnel`, `low_gps_quality`)
/// as [`NoiseCeilingResult::CeilingInvalid`].
pub fn estimate_noise_ceiling(
    stratum: impl Into<String>,
    sensor_a: &[f64],
    sensor_b: &[f64],
    scene_noise_correlated: bool,
    invalid_reason: Option<&str>,
) -> Result<NoiseCeilingResult, WorldModelError> {
    let stratum = stratum.into();
    if scene_noise_correlated {
        return Ok(NoiseCeilingResult::CeilingInvalid {
            stratum,
            reason: invalid_reason
                .unwrap_or("sensor error correlates with scene stratum")
                .to_owned(),
        });
    }
    if sensor_a.len() < 2 || sensor_a.len() != sensor_b.len() {
        return Err(WorldModelError::ProbeInput {
            detail: "noise ceiling requires >= 2 paired sensor readings".to_owned(),
        });
    }
    if sensor_a.iter().chain(sensor_b).any(|v| !v.is_finite()) {
        return Err(WorldModelError::ProbeInput {
            detail: "non-finite sensor reading in noise ceiling".to_owned(),
        });
    }
    let Some((_, slope)) = control_regression(sensor_a, sensor_b, "noise ceiling")? else {
        return Ok(NoiseCeilingResult::CeilingInvalid {
            stratum,
            reason: "zero sensor variance".to_owned(),
        });
    };
    let rel = slope.clamp(0.0, 1.0);
    Ok(NoiseCeilingResult::Valid {
        stratum,
        reliability_r2_ceiling: rel,
        n_samples: sensor_a.len(),
    })
}

/// Label timing mode declared in targets metadata (`UWM-02` §2f).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabelTiming {
    WindowMean,
    LastFrame,
}

/// Interpolation mode declared in targets metadata (`UWM-02` §2f).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabelInterpolation {
    Linear,
    Nearest,
}

/// Target label alignment contract required by `UWM-02` §2f (missing `timing` -> `FROB-REF-512`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LabelTimingSpec {
    pub timing: LabelTiming,
    pub interpolation: LabelInterpolation,
    pub source_rate_hz: f64,
}

impl LabelTimingSpec {
    pub fn parse(
        timing_opt: Option<&str>,
        interp_opt: Option<&str>,
        source_rate_hz: f64,
    ) -> Result<Self, WorldModelError> {
        let timing = match timing_opt {
            Some("window-mean") => LabelTiming::WindowMean,
            Some("last-frame") => LabelTiming::LastFrame,
            Some(other) => {
                return Err(WorldModelError::ProbeInput {
                    detail: format!(
                        "invalid label timing `{other}` at /targets/timing; expected window-mean|last-frame"
                    ),
                });
            }
            None => {
                return Err(WorldModelError::ProbeInput {
                    detail: "missing required `timing` declaration at /targets/timing".to_owned(),
                });
            }
        };
        let interpolation = match interp_opt {
            Some("linear") => LabelInterpolation::Linear,
            Some("nearest") => LabelInterpolation::Nearest,
            Some(other) => {
                return Err(WorldModelError::ProbeInput {
                    detail: format!(
                        "invalid interpolation `{other}` at /targets/interpolation; expected linear|nearest"
                    ),
                });
            }
            None => {
                return Err(WorldModelError::ProbeInput {
                    detail:
                        "missing required `interpolation` declaration at /targets/interpolation"
                            .to_owned(),
                });
            }
        };
        if !source_rate_hz.is_finite() || source_rate_hz <= 0.0 {
            return Err(WorldModelError::ProbeInput {
                detail: "source_rate_hz must be finite and > 0".to_owned(),
            });
        }
        Ok(Self {
            timing,
            interpolation,
            source_rate_hz,
        })
    }
}

// Compute both time shares directly: subtracting the longer share from
// one would lose a short pulse next to a much longer interval.
fn time_shares(start: f64, split: f64, end: f64) -> (f64, f64) {
    let (a, t, b) = if (end - start).is_finite() {
        (start, split, end)
    } else {
        (0.5 * start, 0.5 * split, 0.5 * end)
    };
    ((t - a) / (b - a), (b - t) / (b - a))
}

fn blend_labels(left: f64, right: f64, (w0, w1): (f64, f64)) -> f64 {
    if w0 == w1 {
        return left.midpoint(right);
    }
    let (base, other, weight) = if w0 < w1 {
        (right, left, w0)
    } else {
        (left, right, w1)
    };
    let delta = other - base;
    if delta.is_finite() {
        delta.mul_add(weight, base)
    } else {
        // Opposite signs. The convex sum fits even though the difference does not.
        base * (1.0 - weight) + other * weight
    }
}

/// Last-frame value or time mean of the piecewise interpolant (`UWM-02` §2f).
/// Outside the sampled range, extend the first and last values constantly.
pub fn compute_window_label(
    times_s: &[f64],
    values: &[f64],
    window_start_s: f64,
    window_end_s: f64,
    spec: LabelTimingSpec,
) -> Result<f64, WorldModelError> {
    if times_s.is_empty()
        || times_s.len() != values.len()
        || !window_start_s.is_finite()
        || !window_end_s.is_finite()
        || window_end_s < window_start_s
        || times_s.iter().any(|t| !t.is_finite())
        || values.iter().any(|v| !v.is_finite())
        || times_s.windows(2).any(|w| w[1] < w[0])
    {
        return Err(WorldModelError::ProbeInput {
            detail: "invalid, non-finite, or unsorted time series / window bounds for label timing"
                .to_owned(),
        });
    }
    let start = window_start_s;
    let end = window_end_s;
    let last = times_s.len() - 1;
    if end <= times_s[0] {
        return Ok(values[0]);
    }
    if spec.timing == LabelTiming::LastFrame || start == end {
        if end >= times_s[last] {
            return Ok(values[last]);
        }
        let hi = times_s.partition_point(|&t| t < end);
        let lo = hi - 1;
        let (left, right) = (times_s[lo], times_s[hi]);
        return Ok(match spec.interpolation {
            LabelInterpolation::Linear => {
                blend_labels(values[hi], values[lo], time_shares(left, end, right))
            }
            LabelInterpolation::Nearest => {
                let mid = left.midpoint(right);
                if end < mid || (end == mid && end - left <= right - end) {
                    values[lo]
                } else {
                    values[hi]
                }
            }
        });
    }

    // Keep the running time mean, not an area that can overflow. Initially
    // this accounts for any window prefix before the first timestamp.
    let mut mean = values[0];
    for (times, pair) in times_s.windows(2).zip(values.windows(2)) {
        let (left, right) = (times[0], times[1]);
        let (a, b) = (left.max(start), right.min(end));
        if a >= b {
            continue;
        }
        let (y0, y1) = (pair[0], pair[1]);
        let segment = match spec.interpolation {
            LabelInterpolation::Linear => {
                // The fraction elapsed is the weight on the right label.
                let at = |t| blend_labels(y1, y0, time_shares(left, t, right));
                at(a).midpoint(at(b))
            }
            LabelInterpolation::Nearest => {
                let mid = left.midpoint(right);
                if mid < a {
                    y1
                } else if mid > b {
                    y0
                } else {
                    // Recover a half-tick lost when the midpoint rounds to
                    // a representable timestamp, e.g. for adjacent samples.
                    let residual = (right - mid) - (mid - left);
                    let correction = 0.5 * (residual / (b - a));
                    let (w0, w1) = time_shares(a, mid, b);
                    // The true switch may be just outside the clipped window.
                    let weights = ((w0 + correction).max(0.0), (w1 - correction).max(0.0));
                    blend_labels(y0, y1, weights)
                }
            }
        };
        mean = blend_labels(mean, segment, time_shares(start, a, b));
    }
    if end > times_s[last] {
        let a = times_s[last].max(start);
        mean = blend_labels(mean, values[last], time_shares(start, a, end));
    }
    Ok(mean)
}

/// Refuse synthetic-only targets (`mu`, `mass`, `hidden_mass`, `ttc`) on real (`public`/`private:*`) clip sets (`UWM-02` §2h).
pub fn validate_target_for_scope(
    target_name: &str,
    scope: &DatasetScope,
) -> Result<(), WorldModelError> {
    let low = target_name.trim().to_ascii_lowercase();
    let synthetic_only = matches!(
        low.as_str(),
        "mu" | "friction" | "road_friction" | "mass" | "hidden_mass" | "ttc" | "time_to_collision"
    );
    if synthetic_only && !matches!(scope, DatasetScope::Synthetic) {
        return Err(WorldModelError::ProbeInput {
            detail: format!(
                "synthetic-only target `{target_name}` refused on `{}` dataset at /targets/{target_name}",
                scope.as_str()
            ),
        });
    }
    Ok(())
}

/// Outcome of the random-init backbone control (`UWM-02` §2a).
#[derive(Debug, Clone, PartialEq)]
pub enum RandomInitControlOutcome {
    Unavailable { reason: String },
    Evaluated(LatentProbeReport),
}

/// Enforce `worker.supports_random_init` presence in manifest (`FROB-REF-512` if absent) and evaluate random-init control (`UWM-02` §2a).
#[allow(clippy::too_many_arguments)]
pub fn evaluate_random_init_control(
    facts: &ReleaseFacts,
    layer_name: &str,
    variable_name: &str,
    unit: &str,
    random_train: &[GroupedProbeSample],
    random_test: &[GroupedProbeSample],
    key: GroupSplitKey,
    alphas: &[f64],
) -> Result<RandomInitControlOutcome, WorldModelError> {
    let _ = facts.require("worker.supports_random_init")?;
    if !facts.supports_random_init.unwrap_or(false) {
        return Ok(RandomInitControlOutcome::Unavailable {
            reason: "random-init control unavailable: manifest worker.supports_random_init = false"
                .to_owned(),
        });
    }
    let rep = fit_grouped_ridge(
        layer_name,
        variable_name,
        unit,
        random_train,
        random_test,
        key,
        alphas,
    )?;
    Ok(RandomInitControlOutcome::Evaluated(rep))
}

/// Lineage & held-out hygiene verdict for a probe run (`UWM-02` §2).
#[derive(Debug, Clone, PartialEq)]
pub struct LineageHygieneOutcome {
    pub notes: Vec<String>,
    pub eligible_heldout_samples: Vec<GroupedProbeSample>,
    pub status: String,
}

/// Apply manifest lineage notes (`head-supervised: decodability is not emergent`) and fail-closed
/// example-clip exclusion (`not-run: no-held-out-clips` when zero held-out clips remain) (`UWM-02` §2).
pub fn apply_lineage_and_heldout_hygiene(
    facts: &ReleaseFacts,
    variable_name: &str,
    samples: &[GroupedProbeSample],
) -> Result<LineageHygieneOutcome, WorldModelError> {
    let _ = facts.require("lineage.backbone_cotrained_with_heads")?;
    let _ = facts.require("lineage.example_clips_in_training")?;

    let mut notes = Vec::new();
    let var_low = variable_name.to_ascii_lowercase();
    let head_match = facts.cotrained_heads.iter().any(|h| {
        let hl = h.to_ascii_lowercase();
        hl == var_low
            || (var_low == "v" && hl.contains("speed"))
            || (var_low == "speed" && hl.contains("speed"))
            || (var_low == "psi_dot" && (hl.contains("pose") || hl.contains("trajectory")))
    });
    if facts.backbone_cotrained_fail_closed() || head_match {
        notes.push(format!(
            "{variable_name}: head-supervised: decodability is not emergent"
        ));
    }

    let exclude_examples = facts.example_clips_excluded_from_heldout();
    let eligible: Vec<GroupedProbeSample> = if exclude_examples {
        samples
            .iter()
            .filter(|s| !s.is_released_example_clip)
            .cloned()
            .collect()
    } else {
        samples.to_vec()
    };

    let status = if eligible.is_empty() {
        "not-run: no-held-out-clips".to_owned()
    } else {
        "ready".to_owned()
    };
    Ok(LineageHygieneOutcome {
        notes,
        eligible_heldout_samples: eligible,
        status,
    })
}

/// Held-out Tail Hypothesis T1 Procrustes equivariance report (`UWM-02` §1).
#[derive(Debug, Clone, PartialEq)]
pub struct HeldOutYawEquivarianceReport {
    pub layer_name: String,
    pub yaw_delta_deg: f64,
    pub projected_rank_k: usize,
    pub unprojected_train_residual: f64,
    pub unprojected_held_out_residual: f64,
    pub normalized_residual: f64,
    pub verdict: TailHypothesisVerdict,
}

fn t1_held_out_residual(error: &Matrix, reference: &Matrix) -> Result<f64, WorldModelError> {
    let overflow = || WorldModelError::ProbeInput {
        detail: "T1 held-out equivariance norm or residual overflowed".to_owned(),
    };
    let error_norm = error.frobenius_norm();
    let reference_norm = reference.frobenius_norm();
    // A finite error divided by an overflowing reference would falsely score zero.
    if !error_norm.is_finite() || !reference_norm.is_finite() {
        return Err(overflow());
    }
    if reference_norm == 0.0 {
        // Same zero-reference convention as fit_procrustes_intertwiner.
        return Ok(if error_norm == 0.0 { 0.0 } else { 1.0 });
    }
    let ratio = if (error_norm.is_subnormal() || reference_norm.is_subnormal())
        && error_norm.max(reference_norm) <= 1.0
    {
        // Lift even the smallest subnormal by 2^52 before rounding either norm.
        let scale = f64::EPSILON.recip();
        error.scale(scale).frobenius_norm() / reference.scale(scale).frobenius_norm()
    } else {
        error_norm / reference_norm
    };
    ratio.is_finite().then_some(ratio).ok_or_else(overflow)
}

/// Held-out Tail Hypothesis T1 yaw Procrustes evaluation (`UWM-02` §1).
///
/// Projects onto the top `k <= max(1, N_train / 10)` principal directions computed strictly on
/// train groups, fits orthogonal Procrustes `R_delta` strictly on train groups, and scores the
/// normalized equivariance residual strictly on held-out groups (preventing `N < d` interpolation).
pub fn evaluate_yaw_equivariance_t1_heldout(
    layer_name: impl Into<String>,
    yaw_delta_deg: f64,
    z_nom_train: &Matrix,
    z_yaw_train: &Matrix,
    z_nom_test: &Matrix,
    z_yaw_test: &Matrix,
) -> Result<HeldOutYawEquivarianceReport, WorldModelError> {
    if !yaw_delta_deg.is_finite() {
        return Err(WorldModelError::ProbeInput {
            detail: "yaw_delta_deg must be finite".to_owned(),
        });
    }
    let d = z_nom_train.rows;
    let n_train = z_nom_train.cols;
    let n_test = z_nom_test.cols;
    if d == 0
        || n_train == 0
        || n_test == 0
        || z_yaw_train.rows != d
        || z_yaw_train.cols != n_train
        || z_nom_test.rows != d
        || z_yaw_test.rows != d
        || z_yaw_test.cols != n_test
    {
        return Err(WorldModelError::ProbeInput {
            detail: "T1 held-out matrices must share latent dim d and matching train/test counts"
                .to_owned(),
        });
    }

    if z_nom_test.data.iter().any(|v| !v.is_finite())
        || z_yaw_test.data.iter().any(|v| !v.is_finite())
    {
        return Err(WorldModelError::ProbeInput {
            detail: "T1 held-out test matrices must be finite".to_owned(),
        });
    }

    // 1. Diagnostic unprojected fit on train (logged only, NEVER used for verdict).
    // `fit_procrustes_intertwiner` expects N x d row-stacked matrices and returns d x d `r_flip`
    // such that `r_flip * z_col ≈ z_yaw_col`.
    let z_nom_train_row = z_nom_train.transpose();
    let z_yaw_train_row = z_yaw_train.transpose();
    let unproj_fit =
        fit_procrustes_intertwiner(&z_nom_train_row, &z_yaw_train_row).map_err(|e| {
            WorldModelError::ProbeInput {
                detail: format!("unprojected T1 Procrustes failed: {e}"),
            }
        })?;
    let unproj_train_res = unproj_fit.equivariance_defect;
    let unproj_pred_te =
        unproj_fit
            .r_flip
            .matmul(z_nom_test)
            .map_err(|e| WorldModelError::ProbeInput {
                detail: format!("unprojected T1 test matmul failed: {e}"),
            })?;
    let unproj_diff_te =
        unproj_pred_te
            .sub(z_yaw_test)
            .map_err(|e| WorldModelError::ProbeInput {
                detail: format!("unprojected T1 test diff failed: {e}"),
            })?;
    let unproj_test_res = t1_held_out_residual(&unproj_diff_te, z_yaw_test)?;

    // 2. Train-only PCA projection onto top k <= max(1, N_train / 10) directions.
    let svd = thin_svd(z_nom_train).map_err(|e| WorldModelError::ProbeInput {
        detail: format!("T1 train PCA SVD failed: {e}"),
    })?;
    let k = (n_train / 10).clamp(1, d.min(svd.u.cols));
    let mut uk_data = Vec::with_capacity(d * k);
    for r in 0..d {
        for c in 0..k {
            uk_data.push(svd.u.get(r, c));
        }
    }
    let uk = Matrix::from_vec(d, k, uk_data).map_err(|e| WorldModelError::ProbeInput {
        detail: format!("T1 projection matrix build failed: {e}"),
    })?;
    let uk_t = uk.transpose();
    let p_nom_tr = uk_t
        .matmul(z_nom_train)
        .map_err(|e| WorldModelError::ProbeInput {
            detail: e.to_string(),
        })?;
    let p_yaw_tr = uk_t
        .matmul(z_yaw_train)
        .map_err(|e| WorldModelError::ProbeInput {
            detail: e.to_string(),
        })?;
    let p_nom_te = uk_t
        .matmul(z_nom_test)
        .map_err(|e| WorldModelError::ProbeInput {
            detail: e.to_string(),
        })?;
    let p_yaw_te = uk_t
        .matmul(z_yaw_test)
        .map_err(|e| WorldModelError::ProbeInput {
            detail: e.to_string(),
        })?;

    let p_nom_tr_row = p_nom_tr.transpose();
    let p_yaw_tr_row = p_yaw_tr.transpose();
    let proj_fit = fit_procrustes_intertwiner(&p_nom_tr_row, &p_yaw_tr_row).map_err(|e| {
        WorldModelError::ProbeInput {
            detail: format!("projected T1 Procrustes failed: {e}"),
        }
    })?;
    let pred_te = proj_fit
        .r_flip
        .matmul(&p_nom_te)
        .map_err(|e| WorldModelError::ProbeInput {
            detail: e.to_string(),
        })?;
    let diff_te = pred_te
        .sub(&p_yaw_te)
        .map_err(|e| WorldModelError::ProbeInput {
            detail: e.to_string(),
        })?;
    let held_out_res = t1_held_out_residual(&diff_te, &p_yaw_te)?;
    if !unproj_train_res.is_finite() {
        return Err(WorldModelError::ProbeInput {
            detail: "T1 held-out equivariance residual overflowed to non-finite value".to_owned(),
        });
    }

    let verdict = if held_out_res < 0.05 {
        TailHypothesisVerdict::Promote
    } else if held_out_res <= 0.25 {
        TailHypothesisVerdict::Indeterminate
    } else {
        TailHypothesisVerdict::Retire
    };

    Ok(HeldOutYawEquivarianceReport {
        layer_name: layer_name.into(),
        yaw_delta_deg,
        projected_rank_k: k,
        unprojected_train_residual: unproj_train_res,
        unprojected_held_out_residual: unproj_test_res,
        normalized_residual: held_out_res,
        verdict,
    })
}

/// Parsed frozen protocol settings from `docs/pilots/PILOT-WMPROBE-01.md` (`UWM-02` §3).
#[derive(Debug, Clone, PartialEq)]
pub struct FrozenProbeProtocol {
    pub pilot_id: String,
    pub protocol_blake3: String,
    pub split_by: GroupSplitKey,
    pub label_timing: LabelTiming,
    pub interpolation: LabelInterpolation,
    pub alphas: Vec<f64>,
    pub bootstrap_b: usize,
    pub bootstrap_seed: u64,
    pub shuffle_seed: u64,
    pub stride_band: (f64, f64),
    pub min_shuffle_drop: f64,
}

/// Parse the frozen TOML settings block from a Markdown protocol document and compute its BLAKE3 digest.
pub fn parse_frozen_probe_protocol(bytes: &[u8]) -> Result<FrozenProbeProtocol, WorldModelError> {
    let digest = frob_core::id::hash_blob(bytes).to_hex();
    let text = std::str::from_utf8(bytes).map_err(|e| WorldModelError::ManifestCorrupt {
        detail: format!("protocol file is not UTF-8: {e}"),
    })?;
    let normalized = text.replace("\r\n", "\n");
    let start_marker = "```toml\n";
    let start = normalized
        .find(start_marker)
        .ok_or_else(|| WorldModelError::ManifestCorrupt {
            detail: "protocol file missing fenced ```toml block".to_owned(),
        })?
        + start_marker.len();
    let end =
        normalized[start..]
            .find("\n```")
            .ok_or_else(|| WorldModelError::ManifestCorrupt {
                detail: "protocol file unterminated ```toml block".to_owned(),
            })?
            + start;
    let tbl = toml::parse(&normalized.as_bytes()[start..end]).map_err(|e| {
        WorldModelError::ManifestCorrupt {
            detail: format!("invalid protocol TOML block: {e}"),
        }
    })?;
    let get_str = |k: &str| -> Result<String, WorldModelError> {
        match tbl.get(k) {
            Some(toml::Value::Str(s)) => Ok(s.clone()),
            _ => Err(WorldModelError::ManifestCorrupt {
                detail: format!("protocol missing string `{k}`"),
            }),
        }
    };
    let get_int = |k: &str| -> Result<i64, WorldModelError> {
        match tbl.get(k) {
            Some(toml::Value::Int(i)) => Ok(*i),
            _ => Err(WorldModelError::ManifestCorrupt {
                detail: format!("protocol missing integer `{k}`"),
            }),
        }
    };
    let get_dec = |k: &str| -> Result<f64, WorldModelError> {
        let s = get_str(k)?;
        let parsed = s
            .parse::<f64>()
            .map_err(|e| WorldModelError::ManifestCorrupt {
                detail: format!("protocol invalid decimal `{k}`: {e}"),
            })?;
        if !parsed.is_finite() {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!("protocol decimal `{k}` must be finite"),
            });
        }
        Ok(parsed)
    };

    let schema = get_str("schema")?;
    if schema != "frob.wm.probe-protocol/1" {
        return Err(WorldModelError::ManifestCorrupt {
            detail: format!("expected protocol schema `frob.wm.probe-protocol/1`, got `{schema}`"),
        });
    }
    let pilot_id = get_str("pilot_id")?;
    let split_by = GroupSplitKey::parse(&get_str("split_by")?)?;
    let timing_spec = LabelTimingSpec::parse(
        Some(&get_str("label_timing")?),
        Some(&get_str("interpolation")?),
        1.0,
    )?;
    let alphas_raw = match tbl.get("alphas") {
        Some(toml::Value::Array(arr)) => arr,
        _ => {
            return Err(WorldModelError::ManifestCorrupt {
                detail: "protocol missing `alphas` array".to_owned(),
            });
        }
    };
    let mut alphas = Vec::with_capacity(alphas_raw.len());
    for sp in alphas_raw {
        let a = match &sp.value {
            toml::Value::Str(s) => {
                s.parse::<f64>()
                    .map_err(|e| WorldModelError::ManifestCorrupt {
                        detail: format!("invalid alpha `{s}`: {e}"),
                    })?
            }
            toml::Value::Int(i) => *i as f64,
            _ => {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: "protocol `alphas` must be decimal strings or ints".to_owned(),
                });
            }
        };
        if !a.is_finite() || a <= 0.0 {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!("protocol alpha must be finite and > 0, got {a}"),
            });
        }
        alphas.push(a);
    }
    if alphas.is_empty() {
        return Err(WorldModelError::ManifestCorrupt {
            detail: "protocol `alphas` array cannot be empty".to_owned(),
        });
    }
    let bootstrap_b =
        usize::try_from(get_int("bootstrap_b")?).map_err(|_| WorldModelError::ManifestCorrupt {
            detail: "invalid bootstrap_b".to_owned(),
        })?;
    if bootstrap_b == 0 {
        return Err(WorldModelError::ManifestCorrupt {
            detail: "protocol `bootstrap_b` must be >= 1".to_owned(),
        });
    }
    let bootstrap_seed = u64::try_from(get_int("bootstrap_seed")?).map_err(|_| {
        WorldModelError::ManifestCorrupt {
            detail: "invalid bootstrap_seed".to_owned(),
        }
    })?;
    let shuffle_seed =
        u64::try_from(get_int("shuffle_seed")?).map_err(|_| WorldModelError::ManifestCorrupt {
            detail: "invalid shuffle_seed".to_owned(),
        })?;
    let stride_lo = get_dec("stride_ratio_min")?;
    let stride_hi = get_dec("stride_ratio_max")?;
    if stride_lo <= 0.0 || stride_lo > stride_hi {
        return Err(WorldModelError::ManifestCorrupt {
            detail: format!("invalid protocol stride band [{stride_lo}, {stride_hi}]"),
        });
    }
    let min_shuffle_drop = get_dec("shuffle_drop_min")?;
    if !(0.0..=1.0).contains(&min_shuffle_drop) {
        return Err(WorldModelError::ManifestCorrupt {
            detail: format!("protocol shuffle_drop_min must be in [0, 1], got {min_shuffle_drop}"),
        });
    }

    Ok(FrozenProbeProtocol {
        pilot_id,
        protocol_blake3: format!("blake3:{digest}"),
        split_by,
        label_timing: timing_spec.timing,
        interpolation: timing_spec.interpolation,
        alphas,
        bootstrap_b,
        bootstrap_seed,
        shuffle_seed,
        stride_band: (stride_lo, stride_hi),
        min_shuffle_drop,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_ridge_preserves_small_errors_and_validation_order() {
        let pair = |clip: &str, amplitude: f64| {
            [-1.0, 1.0].map(|x| ProbeSample {
                clip_id: clip.to_owned(),
                latent: vec![x],
                target: amplitude * x,
            })
        };
        let tiny = 2.0_f64.powi(-600);
        let train = pair("train", 0.0);
        for u in [1.0, tiny, f64::MIN_POSITIVE, f64::from_bits(1)] {
            let test = pair("test", u);
            let report = fit_clip_grouped_ridge("pool", "v", "m/s", &train, &test, &[1.0]).unwrap();
            assert_eq!(report.held_out_r2, 0.0);
            assert_eq!(report.shuffled_control_r2, 0.0);
            assert_eq!(report.held_out_rmse, u);
        }

        // Each clip is a complete line. Both validation MSEs round to zero,
        // but only the unpenalized fit recovers its slope.
        let train = [pair("a", tiny), pair("b", tiny)].concat();
        let test = pair("test", tiny);
        let report =
            fit_clip_grouped_ridge("pool", "v", "m/s", &train, &test, &[2.0, 0.0]).unwrap();
        assert_eq!(report.best_alpha, 0.0);
        assert!(report.held_out_rmse < tiny * 1e-12);
    }

    #[test]
    fn probe_ridge_constant_target_stays_exact_in_both_controls() {
        let samples = |clip: &str, target| {
            [-1.0, 0.0, 1.0].map(|x| ProbeSample {
                clip_id: clip.to_owned(),
                latent: vec![x],
                target,
            })
        };
        let train = samples("train", 0.1);
        for (value, score) in [(0.1, 1.0), (0.1_f64.next_up(), 0.0)] {
            let test = samples("test", value);
            let fit =
                fit_clip_grouped_ridge("pool", "speed", "m/s", &train, &test, &[1.0]).unwrap();
            assert_eq!(fit.intercept, 0.1);
            assert_eq!(fit.weights, [0.0]);
            assert_eq!(fit.held_out_rmse, value - 0.1);
            assert_eq!(fit.held_out_r2, score);
            assert_eq!(fit.shuffled_control_r2, score);
        }
    }

    #[test]
    fn probe_report_weights_and_intercept_predict_in_raw_latent_coordinates() {
        // Non-zero-mean, non-unit-scale latents: y = 3.5 + 0.25 * z0 - 0.5 * z1.
        let mut train = Vec::new();
        for c in 0..8 {
            for k in 0..4 {
                let z0 = 100.0 + 20.0 * (c as f64) + 3.0 * (k as f64);
                let z1 = -50.0 + 7.0 * (k as f64) - 2.0 * (c as f64);
                let target = 3.5 + 0.25 * z0 - 0.5 * z1;
                train.push(ProbeSample {
                    clip_id: format!("train-{c}"),
                    latent: vec![z0, z1],
                    target,
                });
            }
        }
        let mut test = Vec::new();
        for c in 0..3 {
            for k in 0..3 {
                let z0 = 115.0 + 18.0 * (c as f64) + 5.0 * (k as f64);
                let z1 = -40.0 + 4.0 * (k as f64) - 3.0 * (c as f64);
                let target = 3.5 + 0.25 * z0 - 0.5 * z1;
                test.push(ProbeSample {
                    clip_id: format!("test-{c}"),
                    latent: vec![z0, z1],
                    target,
                });
            }
        }
        let report =
            fit_clip_grouped_ridge("enc/0", "speed_mps", "m/s", &train, &test, &[1e-6]).unwrap();
        assert!(report.held_out_r2 > 0.9999);
        for s in &test {
            let raw_pred: f64 = report.intercept
                + report
                    .weights
                    .iter()
                    .zip(s.latent.iter())
                    .map(|(w, z)| w * z)
                    .sum::<f64>();
            assert!(
                (raw_pred - s.target).abs() < 1e-3,
                "raw coordinate prediction {raw_pred} diverged from target {} (weights={:?}, intercept={})",
                s.target,
                report.weights,
                report.intercept
            );
        }
    }

    #[test]
    fn probe_clip_group_split_prevents_temporal_leakage() {
        let mut samples = Vec::new();
        for c in 0..16 {
            for k in 0..4 {
                let x = (c as f64) * 0.5 + (k as f64) * 0.05;
                samples.push(ProbeSample {
                    clip_id: format!("clip-{c:02}"),
                    latent: vec![x, x * 0.5 + 1.0],
                    target: 2.0 * x + 1.0,
                });
            }
        }
        let (train, test) = split_samples_by_clip(&samples, 0.25).unwrap();
        let tr: BTreeSet<String> = train.iter().map(|s| s.clip_id.clone()).collect();
        let te: BTreeSet<String> = test.iter().map(|s| s.clip_id.clone()).collect();
        assert!(tr.is_disjoint(&te));
        let mut leaked = test.clone();
        leaked[0].clip_id = train[0].clip_id.clone();
        let err = fit_clip_grouped_ridge("l0", "v", "m/s", &train, &leaked, DEFAULT_RIDGE_ALPHAS)
            .unwrap_err();
        assert_eq!(err.refusal_code(), "FROB-REF-512");
        assert!(matches!(err, WorldModelError::ProbeLeakage { .. }));
    }

    #[test]
    fn probe_group_split_by_drive_device_geocell() {
        let mut samples = Vec::new();
        for d in 0..8 {
            for c in 0..2 {
                let x = (d as f64) + 0.1 * (c as f64);
                samples.push(GroupedProbeSample {
                    clip_id: format!("d{d}-c{c}"),
                    drive_id: format!("drive-{d}"),
                    device_id: format!("dev-{}", d % 4),
                    geo_cell_id: format!("cell-{}", d % 4),
                    is_released_example_clip: false,
                    latent: vec![x, x * 0.3],
                    target: 1.5 * x + 2.0,
                });
            }
        }
        for key in [
            GroupSplitKey::Drive,
            GroupSplitKey::Device,
            GroupSplitKey::GeoCell,
        ] {
            let (tr, te) = split_grouped_samples(&samples, key, 0.25).unwrap();
            let tr_g: BTreeSet<&str> = tr.iter().map(|s| s.group_id(key)).collect();
            let te_g: BTreeSet<&str> = te.iter().map(|s| s.group_id(key)).collect();
            assert!(tr_g.is_disjoint(&te_g), "leakage for key {key:?}");
            // Planted shared group refused with FROB-REF-512.
            let mut bad_te = te.clone();
            bad_te[0] = tr[0].clone();
            let err = fit_grouped_ridge("l0", "v", "m/s", &tr, &bad_te, key, DEFAULT_RIDGE_ALPHAS)
                .unwrap_err();
            assert_eq!(err.refusal_code(), "FROB-REF-512");
        }
    }

    #[test]
    fn probe_shuffled_target_control_stays_near_zero() {
        let mut samples = Vec::new();
        for c in 0..50 {
            for k in 0..4 {
                let x0 = ((c as f64) * 0.3 - 7.0) + (k as f64) * 0.04;
                let x1 = ((c as f64) * 0.9).sin() + (k as f64) * 0.05;
                samples.push(ProbeSample {
                    clip_id: format!("clip-{c:03}"),
                    latent: vec![x0, x1, x0 * 0.2 - x1 * 0.3],
                    target: 4.0 * x0 - 2.0 * x1 + 5.0,
                });
            }
        }
        assert_eq!(samples.len(), 200);
        let (tr, te) = split_samples_by_clip(&samples, 0.25).unwrap();
        let rep = fit_clip_grouped_ridge("l0", "v", "m/s", &tr, &te, DEFAULT_RIDGE_ALPHAS).unwrap();
        assert!(rep.held_out_r2 > 0.99);
        assert!(
            rep.shuffled_control_r2 <= 0.05,
            "shuffled_control_r2={}",
            rep.shuffled_control_r2
        );
    }

    #[test]
    fn probe_random_init_control_requires_manifest_field_512() {
        let mut samples = Vec::new();
        for d in 0..10 {
            let x = d as f64;
            samples.push(GroupedProbeSample {
                clip_id: format!("c{d}"),
                drive_id: format!("d{d}"),
                device_id: format!("dev{d}"),
                geo_cell_id: format!("g{d}"),
                is_released_example_clip: false,
                latent: vec![x, x * 0.5 + 1.0],
                target: 2.0 * x + 1.0,
            });
        }
        let (tr, te) = split_grouped_samples(&samples, GroupSplitKey::Drive, 0.3).unwrap();

        // 1) Absent worker.supports_random_init -> FROB-REF-512.
        let empty = ReleaseFacts::default();
        let err = evaluate_random_init_control(
            &empty,
            "l0",
            "v",
            "m/s",
            &tr,
            &te,
            GroupSplitKey::Drive,
            DEFAULT_RIDGE_ALPHAS,
        )
        .unwrap_err();
        assert_eq!(err.refusal_code(), "FROB-REF-512");

        // 2) false -> Unavailable.
        let mut f_false = ReleaseFacts {
            supports_random_init: Some(false),
            ..ReleaseFacts::default()
        };
        f_false.facts.insert(
            "worker.supports_random_init".to_owned(),
            crate::license::FactValue::Bool(false),
        );
        let out_false = evaluate_random_init_control(
            &f_false,
            "l0",
            "v",
            "m/s",
            &tr,
            &te,
            GroupSplitKey::Drive,
            DEFAULT_RIDGE_ALPHAS,
        )
        .unwrap();
        assert!(matches!(
            out_false,
            RandomInitControlOutcome::Unavailable { .. }
        ));

        // 3) true -> Evaluated through the same split.
        let mut f_true = ReleaseFacts {
            supports_random_init: Some(true),
            ..ReleaseFacts::default()
        };
        f_true.facts.insert(
            "worker.supports_random_init".to_owned(),
            crate::license::FactValue::Bool(true),
        );
        let out_true = evaluate_random_init_control(
            &f_true,
            "l0",
            "v",
            "m/s",
            &tr,
            &te,
            GroupSplitKey::Drive,
            DEFAULT_RIDGE_ALPHAS,
        )
        .unwrap();
        assert!(matches!(out_true, RandomInitControlOutcome::Evaluated(_)));
    }

    #[test]
    fn probe_baselines_known_answers() {
        // 1) Constant frames give `diff` features identically 0.0.
        let w = 32usize;
        let h = 24usize;
        let const_frame = vec![0.42_f64; w * h];
        let diff_zero = extract_frame_diff_features(
            &[const_frame.clone(), const_frame.clone(), const_frame],
            w,
            h,
        )
        .unwrap();
        assert_eq!(diff_zero.len(), 128);
        assert!(diff_zero.iter().all(|&v| v == 0.0));

        // 2) Smooth texture translated by +2.0 px/frame gives LK flow u = 2.0 +/- 0.05, |div| < 1e-3, |curl| < 1e-3.
        // Note: I1(x + u, y) = I0(x, y) <=> I1(x, y) = I0(x - 2.0, y).
        let fw = 64usize;
        let fh = 48usize;
        let tex = |x: f64, y: f64| -> f64 {
            0.5 + 0.25
                * (2.0 * std::f64::consts::PI * x / 24.0).sin()
                * (2.0 * std::f64::consts::PI * y / 20.0).cos()
                + 0.2 * (2.0 * std::f64::consts::PI * (x + 0.7 * y) / 18.0).cos()
        };
        let mut fa = Vec::with_capacity(fw * fh);
        let mut fb = Vec::with_capacity(fw * fh);
        for y in 0..fh {
            for x in 0..fw {
                fa.push(tex(x as f64, y as f64));
                fb.push(tex((x as f64) - 2.0, y as f64));
            }
        }
        let flow = extract_pyramidal_lk_flow(&fa, &fb, fw, fh).unwrap();
        assert!(
            (flow.mean_u_px - 2.0).abs() <= 0.05,
            "mean_u_px={}",
            flow.mean_u_px
        );
        assert!(flow.mean_v_px.abs() <= 0.05, "mean_v_px={}", flow.mean_v_px);
        assert!(
            flow.affine_divergence.abs() < 1e-3,
            "div={}",
            flow.affine_divergence
        );
        assert!(flow.affine_curl.abs() < 1e-3, "curl={}", flow.affine_curl);

        // 3) Static window gives identical `static-wm` latents for every repeat.
        let static_win = build_static_wm_window(&[0.2, 0.4, 0.6, 0.8], 16).unwrap();
        let backend = crate::backend::SyntheticMockWorldModel::new(
            crate::backend::FrameWindowSpec::nexar_default(),
            8,
        );
        let clip = crate::backend::FrameWindowInput {
            clip_id: "static-01".to_owned(),
            scope: DatasetScope::Synthetic,
            frames: static_win,
            fps_num: 8,
            fps_den: 1,
        };
        let (_, b1) = crate::backend::WorldModelBackend::infer_window(
            &backend,
            &clip,
            &["pool".to_owned()],
            42,
        )
        .unwrap();
        let (_, b2) = crate::backend::WorldModelBackend::infer_window(
            &backend,
            &clip,
            &["pool".to_owned()],
            42,
        )
        .unwrap();
        assert_eq!(
            b1.unwrap().layers["pool"].data,
            b2.unwrap().layers["pool"].data
        );

        // 4) static-pix feature dimension = 32*18 + 24 = 600.
        let sp = extract_static_pix_features(&fa, fw, fh, 1).unwrap();
        assert_eq!(sp.len(), 600);
    }

    #[test]
    fn probe_delta_r2_paired_bootstrap_interval() {
        // True signal y = s1 + s2 where Var(s1) = 0.5, Var(s2) = 0.3, Var(noise) = 0.2 ->
        // best baseline predicts s1 (R^2 ~ 0.5), layer predicts s1 + s2 (R^2 ~ 0.8), planted Delta R^2 ~ 0.3.
        let mut rng = SplitMix64(12345);
        let mut normal = || -> f64 {
            let mut s = 0.0;
            for _ in 0..12 {
                s += (rng.next_u64() as f64) / (u64::MAX as f64);
            }
            s - 6.0
        };
        let mut groups = Vec::new();
        let mut y_true = Vec::new();
        let mut base_pred = Vec::new();
        let mut layer_pred = Vec::new();
        for g in 0..80 {
            for _ in 0..4 {
                let s1 = (0.5_f64).sqrt() * normal();
                let s2 = (0.3_f64).sqrt() * normal();
                let eps = (0.2_f64).sqrt() * normal();
                let y = s1 + s2 + eps;
                groups.push(format!("g{g:02}"));
                y_true.push(y);
                base_pred.push(s1);
                layer_pred.push(s1 + s2);
            }
        }
        let mut bases = BTreeMap::new();
        bases.insert("flow".to_owned(), base_pred);
        let ci1 = paired_group_bootstrap_delta_r2(&groups, &y_true, &layer_pred, &bases, 2000, 42)
            .unwrap();
        let ci2 = paired_group_bootstrap_delta_r2(&groups, &y_true, &layer_pred, &bases, 2000, 42)
            .unwrap();
        assert_eq!(ci1, ci2, "same seed must produce identical interval");
        assert!(
            ci1.ci95_low <= 0.30 && 0.30 <= ci1.ci95_high,
            "planted Delta R^2 0.30 not in [{}, {}]",
            ci1.ci95_low,
            ci1.ci95_high
        );
    }

    #[test]
    fn probe_grouped_intervals_preserve_small_target_variation() {
        let groups = ["a", "a", "b", "b"].map(str::to_owned);
        let bases = BTreeMap::from([("mean".to_owned(), vec![0.0; 4])]);
        // Both groups have mean zero. In every resample the reversed layer
        // has four times the error sum of squares of the mean predictor.
        for u in [
            1.0,
            2.0_f64.powi(-30),
            2.0_f64.powi(-600),
            f64::from_bits(1),
        ] {
            let y = [u, -u, -u, u];
            let reversed = y.map(|v| -v);
            let ci =
                paired_group_bootstrap_delta_r2(&groups, &y, &reversed, &bases, 41, 42).unwrap();
            assert_eq!(ci.layer_r2, -3.0);
            assert_eq!(ci.best_baseline_r2, 0.0);
            assert_eq!(ci.delta_r2, -3.0);
            assert_eq!((ci.ci95_low, ci.ci95_high), (-3.0, -3.0));
            let selection = select_validation_layer_and_simultaneous_ci(
                &["reversed".to_owned(), "perfect".to_owned()],
                &[0.5, 0.25],
                &groups,
                &y,
                &[reversed.to_vec(), y.to_vec()],
                &bases,
                41,
                42,
            )
            .unwrap();
            assert_eq!(selection.chosen_test_r2, -3.0);
            assert_eq!(selection.chosen_test_delta_r2, -3.0);
            assert_eq!(selection.profile[0].pointwise_ci95, (-3.0, -3.0));
            assert_eq!(selection.profile[0].simultaneous_ci95, (-3.0, -3.0));
            assert_eq!(selection.profile[1].simultaneous_ci95, (1.0, 1.0));
            assert_eq!(r2_from_slice(&[u; 4], &[u; 4]), 1.0);
            assert_eq!(r2_from_slice(&[u; 4], &[0.0; 4]), 0.0);
        }
        // The mean of adjacent floats is not representable in the original units.
        let next = 1.0 + f64::EPSILON;
        assert_eq!(r2_from_slice(&[1.0, next], &[next, 1.0]), -3.0);
        assert!(!r2_from_slice(&[0.0, f64::from_bits(1)], &[1.0; 2]).is_finite());
    }

    #[test]
    fn probe_simultaneous_limits_keep_finite_extreme_deltas() {
        let groups = ["a", "a", "b", "b"].map(str::to_owned);
        let bases = BTreeMap::from([("zero".to_owned(), vec![0.0; 4])]);
        // Seed 42 gives 9 aa, 23 mixed and 9 bb draws. In units of 1/u²
        // the first layer scores -1, -2/5 and -1/4. The other layer's
        // scores are 3/4, 9/10 and 15/16, with the same standardized offsets.
        for u in [2.0_f64.powi(-260), 2.0_f64.powi(-510)] {
            let selection = select_validation_layer_and_simultaneous_ci(
                &["chosen".to_owned(), "other".to_owned()],
                &[0.5, 0.25],
                &groups,
                &[u, -u, 2.0 * u, -2.0 * u],
                &[vec![1.0; 4], vec![0.5 * u, -0.5 * u, 1.5 * u, -1.5 * u]],
                &bases,
                41,
                42,
            )
            .unwrap();
            assert_eq!(selection.chosen_layer, "chosen");
            let (lo, hi) = selection.profile[0].simultaneous_ci95;
            assert!((lo * u * u + 1.0).abs() < 1e-14);
            assert!((hi * u * u - 83.0 / 820.0).abs() < 1e-14);
            let (lo, hi) = selection.profile[1].simultaneous_ci95;
            assert_eq!(lo, 0.75);
            assert!((hi - 3363.0 / 3280.0).abs() < 1e-14);
        }

        // The same three relative deviations near a perfect fit have an
        // RMS below 1e-12. They still contribute to the max statistic.
        let y = [1.0, -1.0, 2.0, -2.0];
        let shift = 2.0_f64.powi(-21);
        let small = select_validation_layer_and_simultaneous_ci(
            &["near".to_owned()],
            &[0.5],
            &groups,
            &y,
            &[y.map(|v| v - shift).to_vec()],
            &bases,
            41,
            42,
        )
        .unwrap();
        let near = &small.profile[0];
        assert!(near.simultaneous_ci95.1 > near.pointwise_ci95.1);

        // Every individual delta fits, but subtracting the simultaneous
        // half-width from the mixed draw would be below -f64::MAX.
        let u = 2.0_f64.powi(-512);
        let overflow = select_validation_layer_and_simultaneous_ci(
            &["one".to_owned()],
            &[0.5],
            &groups,
            &[u, -u, u / 4.0, -u / 4.0],
            &[vec![0.875, 0.875, 0.0, 0.0]],
            &bases,
            41,
            42,
        );
        assert!(matches!(
            overflow,
            Err(WorldModelError::ProbeInput { detail }) if detail.contains("simultaneous interval")
        ));
    }

    #[test]
    fn probe_temporal_reversed_predictions_stay_negative_across_units() {
        let val = [1.0, 2.0, 3.0, 4.0];
        let u = 2.0_f64.powi(-30);
        for unit in [u, 1.0, 1024.0] {
            let lo = unit * (1.0 - u);
            let hi = unit * (1.0 + u);
            let w1 = [hi, lo, hi, lo];
            let report = evaluate_temporal_metamorphic(
                &val,
                &val,
                &[lo, hi, lo, hi],
                &w1,
                &w1.map(|p| 2.0 * p),
                &[0.0; 4],
                0.5 * unit,
                3.0 * unit,
                (1.5, 2.5),
                0.5,
            )
            .unwrap();
            assert_eq!(report.eligible_stride_clips, 4);
            assert_eq!(report.rho_stride, 2.0);
            assert_eq!(report.r2_w1, -3.0);
            assert_eq!(report.shuffle_drop, 0.0);
            assert_eq!(report.reading, TemporalMetamorphicReading::Mixed);
        }
        let report = evaluate_temporal_metamorphic(
            &val,
            &val,
            &[u, -u],
            &[u, 0.0],
            &[2.0 * u, 1.0],
            &[0.0; 2],
            0.5 * u,
            3.0 * u,
            (1.5, 2.5),
            0.5,
        )
        .unwrap();
        assert_eq!(report.eligible_stride_clips, 1);
        assert_eq!(report.rho_stride, 2.0);
    }

    #[test]
    fn probe_temporal_metamorphic_classifies_temporal_vs_context() {
        let val_true: Vec<f64> = (1..=20).map(|i| i as f64).collect();
        // Ridge shrinkage example: uncalibrated prediction = 2.0 + 0.8 * v.
        let val_pred: Vec<f64> = val_true.iter().map(|&v| 2.0 + 0.8 * v).collect();
        let test_true: Vec<f64> = (3..=10).map(|i| i as f64).collect();
        let test_w1: Vec<f64> = test_true.iter().map(|&v| 2.0 + 0.8 * v).collect();
        // Temporal backend: stride 2 doubles displacement -> 2.0 + 0.8 * (2*v); shuffle destroys temporal order.
        let test_w2_temp: Vec<f64> = test_true.iter().map(|&v| 2.0 + 0.8 * (2.0 * v)).collect();
        let test_sh_temp: Vec<f64> = test_true.iter().rev().map(|&v| 2.0 + 0.8 * v).collect();

        let rep_temp = evaluate_temporal_metamorphic(
            &val_true,
            &val_pred,
            &test_true,
            &test_w1,
            &test_w2_temp,
            &test_sh_temp,
            2.0,
            20.0,
            (1.5, 2.5),
            0.5,
        )
        .unwrap();
        assert_eq!(rep_temp.reading, TemporalMetamorphicReading::Temporal);
        assert!(
            (rep_temp.rho_stride - 2.0).abs() < 1e-9,
            "rho_stride={}",
            rep_temp.rho_stride
        );
        assert!(
            rep_temp.shuffle_drop >= 0.9,
            "shuffle_drop={}",
            rep_temp.shuffle_drop
        );

        // Scene-context backend: static appearance ignores stride and frame permutation.
        let rep_ctx = evaluate_temporal_metamorphic(
            &val_true,
            &val_pred,
            &test_true,
            &test_w1,
            &test_w1,
            &test_w1,
            2.0,
            20.0,
            (1.5, 2.5),
            0.5,
        )
        .unwrap();
        assert_eq!(rep_ctx.reading, TemporalMetamorphicReading::SceneContext);
        assert!((rep_ctx.rho_stride - 1.0).abs() < 1e-9);
        assert!(rep_ctx.shuffle_drop.abs() < 1e-9);
    }

    #[test]
    fn probe_temporal_calibration_preserves_small_validation_spreads() {
        let u = 2.0_f64.powi(-30);
        for unit in [1.0, 1024.0] {
            let offsets = [u, -u, u, -u];
            let truth = offsets.map(|d| (2.0 + 2.0 * d) * unit);
            let pred = offsets.map(|d| (2.0 + d) * unit);
            let w1 = [2.0, 2.25, 2.5, 2.75].map(|v| v * unit);
            let evaluate = |validation: &[f64]| {
                evaluate_temporal_metamorphic(
                    &truth,
                    validation,
                    &w1,
                    &w1,
                    &w1.map(|p| 2.0 * p),
                    &[0.0; 4],
                    unit,
                    10.0 * unit,
                    (1.5, 2.5),
                    0.5,
                )
                .unwrap()
            };
            // The calibrated velocity is 2 * prediction - 2 * unit.
            // The middle two ratios are 8/3 and 14/5.
            let report = evaluate(&pred);
            assert_eq!(report.calibration_a, -2.0 * unit);
            assert_eq!(report.calibration_b, 2.0);
            assert!((report.rho_stride - 41.0 / 15.0).abs() < 1e-12);
            assert_eq!(report.reading, TemporalMetamorphicReading::Mixed);

            let flat = evaluate(&[2.0 * unit; 4]);
            assert_eq!((flat.calibration_a, flat.calibration_b), (0.0, 1.0));
            assert_eq!(flat.rho_stride, 2.0);
        }
    }

    #[test]
    fn probe_noise_ceiling_distinguishes_constant_and_small_signals() {
        // The balanced sensor example has covariance 4u² and variance 5u².
        for u in [2.0_f64.powi(-30), 2.0_f64.powi(-600), f64::from_bits(1)] {
            let a = [-3.0, -3.0, -1.0, -1.0, 1.0, 1.0, 3.0, 3.0].map(|v| v * u);
            let b = [-3.0, -1.0, -3.0, -1.0, 1.0, 3.0, 1.0, 3.0].map(|v| v * u);
            let NoiseCeilingResult::Valid {
                reliability_r2_ceiling,
                n_samples,
                ..
            } = estimate_noise_ceiling("road", &a, &b, false, None).unwrap()
            else {
                panic!("nonzero variation at scale {u}");
            };
            assert!((reliability_r2_ceiling - 0.8).abs() < 1e-12);
            assert_eq!(n_samples, 8);
        }
        let flat = [1_000_000_000.1; 7];
        assert!(matches!(
            estimate_noise_ceiling("road", &flat, &flat, false, None).unwrap(),
            NoiseCeilingResult::CeilingInvalid { reason, .. } if reason == "zero sensor variance"
        ));
        assert!(matches!(
            estimate_noise_ceiling("tunnel", &flat, &flat, true, Some("GPS lost")).unwrap(),
            NoiseCeilingResult::CeilingInvalid { reason, .. } if reason == "GPS lost"
        ));
        assert!(
            estimate_noise_ceiling("road", &[0.0, 1.0], &[0.0, f64::NAN], false, None).is_err()
        );
    }

    #[test]
    fn probe_noise_ceiling_reliability_known_answer() {
        // Exact balanced construction with Var(y)=4, Var(eps_a)=Var(eps_b)=1, Cov(y,eps)=Cov(eps_a,eps_b)=0:
        // y in {-2, +2} x eps_a in {-1, +1} x eps_b in {-1, +1} (8 points).
        let mut sa = Vec::new();
        let mut sb = Vec::new();
        for &y in &[-2.0_f64, 2.0] {
            for &ea in &[-1.0_f64, 1.0] {
                for &eb in &[-1.0_f64, 1.0] {
                    sa.push(y + ea);
                    sb.push(y + eb);
                }
            }
        }
        let res = estimate_noise_ceiling("open-highway", &sa, &sb, false, None).unwrap();
        match res {
            NoiseCeilingResult::Valid {
                reliability_r2_ceiling,
                ..
            } => assert!(
                (reliability_r2_ceiling - 0.8).abs() < 1e-12,
                "got {reliability_r2_ceiling}"
            ),
            other => panic!("expected Valid noise ceiling, got {other:?}"),
        }

        let inv = estimate_noise_ceiling(
            "urban-canyon",
            &sa,
            &sb,
            true,
            Some("GPS multipath correlates with urban canyon"),
        )
        .unwrap();
        assert!(matches!(inv, NoiseCeilingResult::CeilingInvalid { .. }));
    }

    #[test]
    fn probe_label_timing_window_mean_vs_last_frame() {
        // 1 Hz linear speed ramp from 10 to 12 m/s over 2 s.
        let times = [0.0, 1.0, 2.0];
        let speeds = [10.0, 11.0, 12.0];
        let spec_last = LabelTimingSpec::parse(Some("last-frame"), Some("linear"), 1.0).unwrap();
        let spec_mean = LabelTimingSpec::parse(Some("window-mean"), Some("linear"), 1.0).unwrap();
        let v_last = compute_window_label(&times, &speeds, 0.0, 2.0, spec_last).unwrap();
        let v_mean = compute_window_label(&times, &speeds, 0.0, 2.0, spec_mean).unwrap();
        assert!((v_last - 12.0).abs() < 1e-12, "last-frame={v_last}");
        assert!((v_mean - 11.0).abs() < 1e-12, "window-mean={v_mean}");

        // Missing `timing` refused with FROB-REF-512.
        let err = LabelTimingSpec::parse(None, Some("linear"), 1.0).unwrap_err();
        assert_eq!(err.refusal_code(), "FROB-REF-512");
    }

    #[test]
    fn probe_label_nearest_integrates_irregular_and_clipped_intervals() {
        let spec = LabelTimingSpec::parse(Some("window-mean"), Some("nearest"), 1.0).unwrap();
        let mean = |a, b| compute_window_label(&[0., 1., 3.], &[1., 2., 5.], a, b, spec).unwrap();
        // Changes are at 0.5 and 2. Values extend constantly beyond the samples.
        assert!((mean(0., 3.) - 17. / 6.).abs() < 1e-14);
        assert!((mean(0.25, 2.25) - 2.25).abs() < 1e-14);
        assert!((mean(-1., 4.) - 2.9).abs() < 1e-14);
        assert_eq!(mean(-3., -1.), 1.);
        assert_eq!(mean(4., 5.), 5.);
        assert_eq!(mean(0.5, 0.5), 1.);
        let last = LabelTimingSpec::parse(Some("last-frame"), Some("nearest"), 1.0).unwrap();
        let tie = compute_window_label(&[0., 2.], &[3., 9.], 0., 1., last).unwrap();
        assert_eq!(tie, 3.);

        // The entire nonzero interval lies between two of the old 256 midpoints.
        let width = 1. / 1024.;
        let times = [0., 0.5 - width, 0.5, 0.5 + width, 1.];
        let pulse = compute_window_label(&times, &[0., 0., 1., 0., 0.], 0., 1., spec).unwrap();
        assert!((pulse - width).abs() < 1e-16, "{pulse}");
        let base = 4_503_599_627_370_496.;
        let adjacent = [base, base + 3.];
        let tail = compute_window_label(&adjacent, &[0., 4.], base + 2., base + 3., spec).unwrap();
        assert_eq!(tail, 4.);
    }

    #[test]
    fn probe_label_linear_clips_ramps_and_preserves_short_windows() {
        let spec = LabelTimingSpec::parse(Some("window-mean"), Some("linear"), 1.0).unwrap();
        let times = [0., 1., 3.];
        let values = [0., 4., 0.];
        // On [0.5, 2], the ramp passes through 2, 4, 2.
        let mean = |a, b| compute_window_label(&times, &values, a, b, spec).unwrap();
        assert_eq!(mean(0.5, 2.), 3.);
        assert_eq!(mean(-1., 5.), 1.);
        let dt = f64::EPSILON;
        let ramp = |a, b| compute_window_label(&[0., dt], &[0., 4.], a, b, spec).unwrap();
        assert_eq!(ramp(0., dt), 2.);
        assert_eq!(ramp(0., dt / 2.), 1.);
        assert_eq!(ramp(dt / 2., dt / 2.), 2.);
        let last = LabelTimingSpec::parse(Some("last-frame"), Some("linear"), 1.0).unwrap();
        let middle = compute_window_label(&[0., dt], &[0., 4.], 0., dt / 2., last).unwrap();
        assert_eq!(middle, 2.);
    }

    #[test]
    fn probe_label_means_stay_finite_and_preserve_time_offsets() {
        for interpolation in ["nearest", "linear"] {
            let spec =
                LabelTimingSpec::parse(Some("window-mean"), Some(interpolation), 1.0).unwrap();
            let mean = |times: &[f64], values: &[f64], a, b| {
                compute_window_label(times, values, a, b, spec).unwrap()
            };
            let huge = f64::MAX;
            assert_eq!(mean(&[1.], &[huge], -2., 8.), huge);
            assert_eq!(mean(&[0., 1., 2.], &[huge; 3], 0., 2.), huge);
            assert_eq!(mean(&[-huge, huge], &[-huge, huge], -huge, huge), 0.);
            // Adjacent representable timestamps have no representable midpoint.
            let offset = 4_503_599_627_370_496.;
            let times = [offset, offset + 1.];
            assert_eq!(mean(&times, &[2., 6.], offset, offset + 1.), 4.);
            let tiny = f64::EPSILON / 4.;
            assert_eq!(mean(&[0., tiny, 1.], &[2., 0., 0.], 0., 1.), tiny);
        }
    }

    #[test]
    fn probe_layer_chosen_on_validation_not_test() {
        let layers = vec![
            "layer.0".to_owned(),
            "layer.1".to_owned(),
            "layer.2".to_owned(),
            "layer.3".to_owned(),
        ];
        // Validation prefers layer.1 (0.91), whereas test happens to score layer.3 slightly higher.
        let val_r2 = vec![0.40, 0.91, 0.72, 0.65];
        let mut groups = Vec::new();
        let mut y = Vec::new();
        let mut p0 = Vec::new();
        let mut p1 = Vec::new();
        let mut p2 = Vec::new();
        let mut p3 = Vec::new();
        let mut b0 = Vec::new();
        for g in 0..40 {
            let v = (g as f64) * 0.5 - 10.0;
            let sign = if g % 2 == 0 { 1.0 } else { -1.0 };
            groups.push(format!("g{g:02}"));
            y.push(v);
            b0.push(0.4 * v + 1.5 * sign);
            p0.push(0.5 * v + 1.2 * sign);
            p1.push(0.85 * v + 0.5 * sign);
            p2.push(0.78 * v + 0.7 * sign);
            p3.push(0.95 * v + 0.2 * sign);
        }
        let mut bases = BTreeMap::new();
        bases.insert("static-pix".to_owned(), b0);
        let sel = select_validation_layer_and_simultaneous_ci(
            &layers,
            &val_r2,
            &groups,
            &y,
            &[p0, p1, p2, p3],
            &bases,
            1000,
            42,
        )
        .unwrap();
        assert_eq!(sel.chosen_layer, "layer.1");
        // Simultaneous 95% intervals must be at least as wide as pointwise 95% intervals on every layer.
        for entry in &sel.profile {
            let pw_w = entry.pointwise_ci95.1 - entry.pointwise_ci95.0;
            let sim_w = entry.simultaneous_ci95.1 - entry.simultaneous_ci95.0;
            assert!(
                sim_w >= pw_w - 1e-12,
                "layer {}: sim_w={sim_w} < pw_w={pw_w}",
                entry.layer_name
            );
        }
    }

    #[test]
    fn probe_synthetic_only_targets_refused_on_real_set_512() {
        let err = validate_target_for_scope("mu", &DatasetScope::Public).unwrap_err();
        assert_eq!(err.refusal_code(), "FROB-REF-512");
        assert!(err.to_string().contains("/targets/mu"));
        assert!(
            validate_target_for_scope("ttc", &DatasetScope::Private("dashcam".to_owned())).is_err()
        );
        assert!(validate_target_for_scope("mu", &DatasetScope::Synthetic).is_ok());
        assert!(validate_target_for_scope("v", &DatasetScope::Public).is_ok());
    }

    #[test]
    fn probe_lineage_notes_and_heldout_exclusion() {
        let mut rf = ReleaseFacts {
            backbone_cotrained_with_heads: Some(crate::license::TriState::Unknown),
            example_clips_in_training: Some(crate::license::TriState::Yes),
            ..ReleaseFacts::default()
        };
        rf.facts.insert(
            "lineage.backbone_cotrained_with_heads".to_owned(),
            crate::license::FactValue::Str("unknown".to_owned()),
        );
        rf.facts.insert(
            "lineage.example_clips_in_training".to_owned(),
            crate::license::FactValue::Str("yes".to_owned()),
        );

        let only_examples = vec![GroupedProbeSample {
            clip_id: "ex-0".to_owned(),
            drive_id: "d0".to_owned(),
            device_id: "dev0".to_owned(),
            geo_cell_id: "g0".to_owned(),
            is_released_example_clip: true,
            latent: vec![1.0, 2.0],
            target: 5.0,
        }];
        let out = apply_lineage_and_heldout_hygiene(&rf, "v", &only_examples).unwrap();
        assert!(out.notes.iter().any(|n| n.contains("head-supervised")));
        assert!(out.eligible_heldout_samples.is_empty());
        assert_eq!(out.status, "not-run: no-held-out-clips");

        // Also check example_clips_in_training = "unknown" is fail-closed.
        rf.example_clips_in_training = Some(crate::license::TriState::Unknown);
        let out_unk = apply_lineage_and_heldout_hygiene(&rf, "v", &only_examples).unwrap();
        assert!(out_unk.eligible_heldout_samples.is_empty());
        assert_eq!(out_unk.status, "not-run: no-held-out-clips");
    }

    #[test]
    fn probe_t1_heldout_procrustes_not_overfit() {
        // 1) Overfit trap: N = 40 < d = 64 independent random Gaussian pairs.
        let d = 64usize;
        let n_tr = 40usize;
        let n_te = 40usize;
        let mut rng = SplitMix64(999);
        let mut rand_mat = |rows: usize, cols: usize| -> Matrix {
            let mut data = Vec::with_capacity(rows * cols);
            for _ in 0..(rows * cols) {
                let mut s = 0.0;
                for _ in 0..6 {
                    s += (rng.next_u64() as f64) / (u64::MAX as f64);
                }
                data.push(s - 3.0);
            }
            Matrix::from_vec(rows, cols, data).unwrap()
        };
        let z_nom_tr = rand_mat(d, n_tr);
        let z_yaw_tr = rand_mat(d, n_tr);
        let z_nom_te = rand_mat(d, n_te);
        let z_yaw_te = rand_mat(d, n_te);

        let rep = evaluate_yaw_equivariance_t1_heldout(
            "pool", 5.0, &z_nom_tr, &z_yaw_tr, &z_nom_te, &z_yaw_te,
        )
        .unwrap();
        assert!(
            rep.projected_rank_k <= n_tr / 10,
            "k={} > N_train/10",
            rep.projected_rank_k
        );
        assert!(
            rep.unprojected_train_residual < 0.5 * rep.unprojected_held_out_residual,
            "expected overfit train residual ({}) < 0.5 * held-out ({})",
            rep.unprojected_train_residual,
            rep.unprojected_held_out_residual
        );
        assert!(
            rep.normalized_residual > 0.25,
            "held-out residual={}",
            rep.normalized_residual
        );
        assert_eq!(rep.verdict, TailHypothesisVerdict::Retire);

        // 2) Planted exact SO(2) rotation on 2D latents (N_train = 40 -> k = 2 = d) reads Promote.
        let theta = 5.0_f64.to_radians();
        let (c, s) = (theta.cos(), theta.sin());
        let r_true = Matrix::from_vec(2, 2, vec![c, -s, s, c]).unwrap();
        let p_nom_tr = rand_mat(2, 40);
        let p_yaw_tr = r_true.matmul(&p_nom_tr).unwrap();
        let p_nom_te = rand_mat(2, 20);
        let p_yaw_te = r_true.matmul(&p_nom_te).unwrap();
        let rep_ok = evaluate_yaw_equivariance_t1_heldout(
            "pool", 5.0, &p_nom_tr, &p_yaw_tr, &p_nom_te, &p_yaw_te,
        )
        .unwrap();
        assert_eq!(rep_ok.verdict, TailHypothesisVerdict::Promote);
        assert!(rep_ok.normalized_residual < 1e-10);

        // 3) Non-finite Matrix input, non-finite yaw_delta_deg, and overflowing held-out test
        // matrices must be refused instead of returning a NaN verdict.
        assert!(Matrix::from_vec(2, 2, vec![1.0, f64::NAN, 0.0, 1.0]).is_err());
        let ok_te = Matrix::from_vec(2, 2, vec![1.0, 0.0, 0.0, 1.0]).unwrap();
        assert!(
            evaluate_yaw_equivariance_t1_heldout(
                "pool",
                f64::NAN,
                &p_nom_tr,
                &p_yaw_tr,
                &ok_te,
                &ok_te
            )
            .is_err()
        );
        // Squaring these entries would overflow, but the full norm is finite.
        let large_te = Matrix::from_vec(2, 2, vec![1e200, 0.0, 0.0, 1e200]).unwrap();
        let large = evaluate_yaw_equivariance_t1_heldout(
            "pool", 5.0, &p_nom_tr, &p_yaw_tr, &ok_te, &large_te,
        )
        .unwrap();
        assert!((large.normalized_residual - 1.0).abs() < 1e-12);
        assert!((large.unprojected_held_out_residual - 1.0).abs() < 1e-12);
        assert_eq!(large.verdict, TailHypothesisVerdict::Retire);
        let huge_te = Matrix::from_vec(2, 2, vec![f64::MAX, 0.0, 0.0, f64::MAX]).unwrap();
        assert!(
            evaluate_yaw_equivariance_t1_heldout(
                "pool", 5.0, &p_nom_tr, &p_yaw_tr, &ok_te, &huge_te
            )
            .is_err()
        );
    }

    #[test]
    fn probe_t1_heldout_relative_error_is_scale_independent() {
        // Identity fit, one latent direction. Nominal values half the yawed
        // values must retire at every scale, including two subnormal entries.
        let train = Matrix::from_vec(1, 10, vec![1.0; 10]).unwrap();
        let evaluate = |nominal: f64, yawed: f64| {
            let nominal = Matrix::from_vec(1, 2, vec![nominal; 2]).unwrap();
            let yawed = Matrix::from_vec(1, 2, vec![yawed; 2]).unwrap();
            evaluate_yaw_equivariance_t1_heldout("pool", 5.0, &train, &train, &nominal, &yawed)
        };
        for scale in [f64::from_bits(2), 1e-200, 1e-20, 1.0, 1e200] {
            let report = evaluate(0.5 * scale, scale).unwrap();
            assert_eq!(report.projected_rank_k, 1);
            assert!((report.normalized_residual - 0.5).abs() < 1e-12);
            assert!((report.unprojected_held_out_residual - 0.5).abs() < 1e-12);
            assert_eq!(report.verdict, TailHypothesisVerdict::Retire);
            assert_eq!(
                evaluate(scale, scale).unwrap().verdict,
                TailHypothesisVerdict::Promote
            );
        }
        assert_eq!(evaluate(0.0, 0.0).unwrap().normalized_residual, 0.0);
        assert_eq!(evaluate(1e-200, 0.0).unwrap().normalized_residual, 1.0);
        assert!(evaluate(f64::MAX * 0.5, f64::MAX).is_err());
        assert!(evaluate(f64::MAX, 1.0).is_err());
        assert!(evaluate(1e200, 1e-200).is_err());
    }

    #[test]
    fn probe_metamorphic_negative_r2_never_classifies_temporal_and_layer_mismatch_rejected() {
        // Negative baseline R^2 (worse than mean) must NEVER classify as Temporal even if stride=2.
        let val_y = vec![1.0, 2.0, 3.0, 4.0];
        let test_y = vec![1.0, 2.0, 3.0, 4.0];
        let bad_w1 = vec![10.0, -5.0, 20.0, -10.0];
        let bad_w2 = vec![20.0, -10.0, 40.0, -20.0];
        let bad_sh = vec![2.5, 2.5, 2.5, 2.5];
        let rep = evaluate_temporal_metamorphic(
            &val_y,
            &val_y,
            &test_y,
            &bad_w1,
            &bad_w2,
            &bad_sh,
            0.5,
            100.0,
            (1.5, 2.5),
            0.5,
        )
        .unwrap();
        assert!(rep.r2_w1 < 0.0);
        assert_ne!(rep.reading, TemporalMetamorphicReading::Temporal);

        // Mismatched layer prediction length returns Err instead of panicking.
        let mut bases = BTreeMap::new();
        bases.insert("b0".to_owned(), vec![1.0, 2.0]);
        assert!(
            select_validation_layer_and_simultaneous_ci(
                &["l0".to_owned()],
                &[0.5],
                &["g0".to_owned(), "g1".to_owned()],
                &[1.0, 2.0],
                &[vec![1.0]], // wrong length!
                &bases,
                50,
                42,
            )
            .is_err()
        );

        // Unsorted / non-finite time series refused in compute_window_label.
        let tspec = LabelTimingSpec::parse(Some("window-mean"), Some("linear"), 10.0).unwrap();
        assert!(compute_window_label(&[1.0, 0.0], &[1.0, 2.0], 0.0, 1.0, tspec).is_err());
        assert!(compute_window_label(&[0.0, 1.0], &[1.0, f64::NAN], 0.0, 1.0, tspec).is_err());

        // Overflowing 1e200 readings refused cleanly in estimate_noise_ceiling and paired bootstrap.
        assert!(
            estimate_noise_ceiling("s", &[1e200, -1e200], &[1e200, -1e200], false, None).is_err()
        );
        let mut huge_base = BTreeMap::new();
        huge_base.insert("b0".to_owned(), vec![-1e200, 1e200]);
        assert!(
            paired_group_bootstrap_delta_r2(
                &["g0".to_owned(), "g1".to_owned()],
                &[1e200, -1e200],
                &[1e200, -1e200],
                &huge_base,
                16,
                7,
            )
            .is_err()
        );

        // Huge finite features (1e200) must stay standardized accurately instead of collapsing
        // `sd = inf` and silently zeroing the feature matrix.
        let tr_huge = vec![
            ProbeSample {
                clip_id: "c0".to_owned(),
                latent: vec![1e200, 0.0],
                target: 1.0,
            },
            ProbeSample {
                clip_id: "c1".to_owned(),
                latent: vec![2e200, 1e198],
                target: 2.0,
            },
            ProbeSample {
                clip_id: "c2".to_owned(),
                latent: vec![3e200, -1e198],
                target: 3.0,
            },
            ProbeSample {
                clip_id: "c3".to_owned(),
                latent: vec![4e200, 0.0],
                target: 4.0,
            },
        ];
        let te_huge = vec![
            ProbeSample {
                clip_id: "c4".to_owned(),
                latent: vec![5e200, 0.0],
                target: 5.0,
            },
            ProbeSample {
                clip_id: "c5".to_owned(),
                latent: vec![6e200, 0.0],
                target: 6.0,
            },
        ];
        let rep_huge =
            fit_clip_grouped_ridge("pool", "speed", "m/s", &tr_huge, &te_huge, &[1e-4]).unwrap();
        assert!(
            rep_huge.held_out_r2.is_finite() && rep_huge.held_out_r2 > 0.99,
            "r2={}",
            rep_huge.held_out_r2
        );
    }

    #[test]
    fn bootstrap_and_temporal_metamorphic_reject_non_finite_baseline_or_calibration() {
        // One finite baseline + one overflowing baseline (`1e200`) must return Err, not
        // silently drop the NaN baseline during `r2 > best_baseline_r2` / `f64::max`.
        let mut mixed_base = BTreeMap::new();
        mixed_base.insert("a_good".to_owned(), vec![1.0, 2.0, 3.0, 4.0]);
        mixed_base.insert("b_overflow".to_owned(), vec![1e200, -1e200, 1e200, -1e200]);
        let groups = vec![
            "g0".to_owned(),
            "g1".to_owned(),
            "g2".to_owned(),
            "g3".to_owned(),
        ];
        let y_true = vec![1.0, 2.0, 3.0, 4.0];
        let layer_pred = vec![1.0, 2.0, 3.0, 4.0];
        assert!(
            paired_group_bootstrap_delta_r2(&groups, &y_true, &layer_pred, &mixed_base, 16, 1)
                .is_err(),
            "overflowing baseline must not be silently ignored alongside a finite baseline"
        );
        assert!(
            select_validation_layer_and_simultaneous_ci(
                &["l0".to_owned()],
                &[0.9],
                &groups,
                &y_true,
                &[layer_pred],
                &mixed_base,
                16,
                1,
            )
            .is_err(),
            "layer selection must not silently ignore an overflowing baseline"
        );

        // Overflowing validation calibration (`1e200`) must return Err, not NaN calibration_b.
        assert!(
            evaluate_temporal_metamorphic(
                &[5.0, 10.0],
                &[1e200, -1e200],
                &[5.0, 10.0],
                &[5.0, 10.0],
                &[10.0, 20.0],
                &[7.5, 7.5],
                1.0,
                30.0,
                (1.5, 2.5),
                0.3,
            )
            .is_err()
        );
    }
}
