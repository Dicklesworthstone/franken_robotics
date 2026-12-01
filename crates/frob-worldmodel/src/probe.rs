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

use frob_weights::linalg::{Matrix, ridge_solve_svd};
use frob_weights::project::fit_procrustes_intertwiner;

use crate::WorldModelError;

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
        let mut best_mse = f64::INFINITY;
        for &alpha in alphas {
            let (w, b, mean, std) = fit_standardized_ridge(&sub_tr, d, alpha)?;
            let preds = predict_standardized(&sub_val, &w, b, &mean, &std);
            let mse = compute_mse(&sub_val, &preds);
            if mse < best_mse {
                best_mse = mse;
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
    let held_out_rmse = compute_mse(test_samples, &preds).sqrt();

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
    let mut y_mean = 0.0;
    for s in train {
        y_mean += s.target;
        for (m, &val) in mean.iter_mut().zip(s.latent.iter()) {
            *m += val;
        }
    }
    y_mean /= nf;
    for m in &mut mean {
        *m /= nf;
    }

    let mut std = vec![0.0; d];
    for s in train {
        for ((sd, &val), &m) in std.iter_mut().zip(s.latent.iter()).zip(mean.iter()) {
            let diff = val - m;
            *sd += diff * diff;
        }
    }
    for s in &mut std {
        let sd = (*s / nf).sqrt();
        *s = if sd > 1e-12 { sd } else { 1.0 };
    }

    let mut x_data = Vec::with_capacity(n * d);
    let mut y_centered = Vec::with_capacity(n);
    for s in train {
        for ((&val, &m), &sd) in s.latent.iter().zip(mean.iter()).zip(std.iter()) {
            x_data.push((val - m) / sd);
        }
        y_centered.push(s.target - y_mean);
    }
    let x_mat = Matrix::from_vec(n, d, x_data).map_err(|e| WorldModelError::ProbeInput {
        detail: format!("feature matrix build failed: {e}"),
    })?;
    let w =
        ridge_solve_svd(&x_mat, &y_centered, alpha).map_err(|e| WorldModelError::ProbeInput {
            detail: format!("SVD ridge fit failed: {e}"),
        })?;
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

fn compute_mse(samples: &[ProbeSample], preds: &[f64]) -> f64 {
    let mut sum = 0.0;
    for (s, &p) in samples.iter().zip(preds.iter()) {
        let e = s.target - p;
        sum += e * e;
    }
    sum / (samples.len().max(1) as f64)
}

fn compute_r2(samples: &[ProbeSample], preds: &[f64]) -> f64 {
    let nf = samples.len().max(1) as f64;
    let y_mean = samples.iter().map(|s| s.target).sum::<f64>() / nf;
    let mut ss_res = 0.0;
    let mut ss_tot = 0.0;
    for (s, &p) in samples.iter().zip(preds.iter()) {
        let r = s.target - p;
        let t = s.target - y_mean;
        ss_res += r * r;
        ss_tot += t * t;
    }
    if ss_tot <= 1e-15 {
        if ss_res <= 1e-15 { 1.0 } else { 0.0 }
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
