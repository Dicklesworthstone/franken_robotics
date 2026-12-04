//! Latent domain-gap and sim-to-real predictivity gate (`UWM-09`).
//!
//! Pure safe Rust (`#![forbid(unsafe_code)]`), deterministic (D0):
//! - Unbiased Gaussian-kernel MMD^2 with fixed or median-heuristic bandwidth `h` (verified against
//!   the exact Gaussian-shift known answer `(2/3)(1 - e^{-1/6}) = 0.1023455167`);
//! - L2-regularized logistic C2ST classifier effect size `e_c2st = max(0, 2*acc - 1)` (never negative);
//! - Spatial-token per-position MMD^2 (detects localized shifts hidden by global pooling);
//! - Exact Spearman rank correlation (`rho = 0.976190` for one adjacent swap of 8), Brier score,
//!   and Expected Calibration Error (ECE);
//! - Shrinkage Mahalanobis leave-one-out support classifier carrying `gate_scope = "in-support-only"`;
//! - Content-addressed `frob.wm.domain-gap.receipt/1` bound to `(model_weight_id, layers,
//!   render_source, scene_family)`.

use frob_weights::domain_hash_hex;
use frob_weights::linalg::{Matrix, jacobi_symmetric_eigen};

use crate::WorldModelError;

pub const DOMAIN_GAP_RECEIPT_SCHEMA: &str = "frob.wm.domain-gap.receipt/1";
pub const GATE_SCOPE_IN_SUPPORT_ONLY: &str = "in-support-only";

/// Shrinkage covariance & Mahalanobis support model (`support.json`).
#[derive(Debug, Clone, PartialEq)]
pub struct ShrinkageSupportModel {
    pub mean: Vec<f64>,
    /// Shrunk covariance `(1 - alpha) * S + alpha * (tr(S)/d) * I`.
    pub covariance: Matrix,
    pub inv_covariance: Matrix,
    pub shrinkage_alpha: f64,
    /// Leave-one-out Mahalanobis squared-distance threshold (in-support boundary).
    pub threshold_sq: f64,
}

/// Complete domain-gap evaluation report and receipt (`wm.probe-latent --mode domain-gap`).
#[derive(Debug, Clone, PartialEq)]
pub struct DomainGapReport {
    pub schema: String,
    pub gate_scope: String,
    pub model_weight_id: String,
    pub layers: Vec<String>,
    pub render_source: String,
    pub scene_family: String,
    pub bandwidth_h: f64,
    pub mmd2_unbiased: f64,
    pub mmd2_ref_real_vs_real: Option<f64>,
    pub equivalence_ratio: Option<f64>,
    pub c2st_raw_accuracy: f64,
    pub c2st_effect_size: f64,
    pub spatial_token_mmd2: Option<f64>,
    pub spearman_rho: Option<f64>,
    pub brier_score: Option<f64>,
    pub ece: Option<f64>,
    pub in_support_fraction: f64,
    pub passed: bool,
    pub receipt_digest: String,
}

fn sq_dist(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b.iter()).map(|(x, y)| (x - y) * (x - y)).sum()
}

/// Compute the median heuristic bandwidth `h` from pairwise Euclidean distances in `samples`.
pub fn median_heuristic_bandwidth(samples: &[Vec<f64>]) -> Result<f64, WorldModelError> {
    if samples.len() < 2 {
        return Err(WorldModelError::ProbeInput {
            detail: "median heuristic requires >= 2 samples".to_owned(),
        });
    }
    let d = samples[0].len();
    if d == 0 || samples.iter().any(|r| r.len() != d) {
        return Err(WorldModelError::ProbeInput {
            detail: "median heuristic samples must have non-zero uniform dimension".to_owned(),
        });
    }
    if samples.iter().any(|r| r.iter().any(|v| !v.is_finite())) {
        return Err(WorldModelError::ProbeInput {
            detail: "median heuristic samples must be finite".to_owned(),
        });
    }
    let cap = samples.len().min(256);
    let mut dists = Vec::new();
    for i in 0..cap {
        for j in (i + 1)..cap {
            let d2 = sq_dist(&samples[i], &samples[j]);
            if !d2.is_finite() {
                return Err(WorldModelError::ProbeInput {
                    detail: "pairwise squared distance overflowed finite range in median heuristic"
                        .to_owned(),
                });
            }
            if d2 > 0.0 {
                dists.push(d2.sqrt());
            }
        }
    }
    if dists.is_empty() {
        return Ok(1.0);
    }
    dists.sort_by(|a, b| a.total_cmp(b));
    let mid = dists.len() / 2;
    let med = if dists.len() % 2 == 1 {
        dists[mid]
    } else {
        0.5 * (dists[mid - 1] + dists[mid])
    };
    Ok(med.max(1e-6))
}

/// Exact unbiased Gaussian-kernel MMD^2 with kernel `k(x, y) = exp(-||x - y||^2 / (2 h^2))`.
pub fn unbiased_gaussian_mmd2(
    p: &[Vec<f64>],
    q: &[Vec<f64>],
    bandwidth_h: f64,
) -> Result<f64, WorldModelError> {
    let n = p.len();
    let m = q.len();
    if n < 2 || m < 2 {
        return Err(WorldModelError::ProbeInput {
            detail: "unbiased MMD^2 requires >= 2 samples per set".to_owned(),
        });
    }
    if !bandwidth_h.is_finite() || bandwidth_h <= 0.0 {
        return Err(WorldModelError::ProbeInput {
            detail: "bandwidth h must be finite and > 0".to_owned(),
        });
    }
    let d = p[0].len();
    if d == 0 || p.iter().any(|r| r.len() != d) || q.iter().any(|r| r.len() != d) {
        return Err(WorldModelError::ProbeInput {
            detail: "feature dimension mismatch in unbiased_gaussian_mmd2".to_owned(),
        });
    }
    if p.iter()
        .chain(q.iter())
        .any(|r| r.iter().any(|v| !v.is_finite()))
    {
        return Err(WorldModelError::ProbeInput {
            detail: "non-finite feature value in unbiased_gaussian_mmd2".to_owned(),
        });
    }
    let two_h2 = 2.0 * bandwidth_h * bandwidth_h;
    if !two_h2.is_finite() || two_h2 <= 0.0 {
        return Err(WorldModelError::ProbeInput {
            detail: "bandwidth h^2 underflowed or overflowed finite range".to_owned(),
        });
    }
    let inv_2h2 = 1.0 / two_h2;
    if !inv_2h2.is_finite() {
        return Err(WorldModelError::ProbeInput {
            detail: "1 / (2 h^2) overflowed finite range".to_owned(),
        });
    }
    let mut k_pp = 0.0;
    for i in 0..n {
        for j in (i + 1)..n {
            let d2 = sq_dist(&p[i], &p[j]);
            if !d2.is_finite() {
                return Err(WorldModelError::ProbeInput {
                    detail: "pairwise squared distance overflowed finite range".to_owned(),
                });
            }
            k_pp += (-d2 * inv_2h2).exp();
        }
    }
    let term_pp = (2.0 * k_pp) / ((n * (n - 1)) as f64);

    let mut k_qq = 0.0;
    for i in 0..m {
        for j in (i + 1)..m {
            let d2 = sq_dist(&q[i], &q[j]);
            if !d2.is_finite() {
                return Err(WorldModelError::ProbeInput {
                    detail: "pairwise squared distance overflowed finite range".to_owned(),
                });
            }
            k_qq += (-d2 * inv_2h2).exp();
        }
    }
    let term_qq = (2.0 * k_qq) / ((m * (m - 1)) as f64);

    let mut k_pq = 0.0;
    for pi in p {
        for qj in q {
            let d2 = sq_dist(pi, qj);
            if !d2.is_finite() {
                return Err(WorldModelError::ProbeInput {
                    detail: "pairwise squared distance overflowed finite range".to_owned(),
                });
            }
            k_pq += (-d2 * inv_2h2).exp();
        }
    }
    let term_pq = (2.0 * k_pq) / ((n * m) as f64);

    let mmd2 = term_pp + term_qq - term_pq;
    if !mmd2.is_finite() {
        return Err(WorldModelError::ProbeInput {
            detail: "unbiased MMD^2 produced non-finite value".to_owned(),
        });
    }
    Ok(mmd2)
}

/// Average unbiased Gaussian MMD^2 across per-position spatial tokens (`[sample][token][dim]`).
pub fn spatial_token_mmd2(
    p_tokens: &[Vec<Vec<f64>>],
    q_tokens: &[Vec<Vec<f64>>],
    bandwidth_h: f64,
) -> Result<f64, WorldModelError> {
    if p_tokens.len() < 2 || q_tokens.len() < 2 {
        return Err(WorldModelError::ProbeInput {
            detail: "spatial_token_mmd2 requires >= 2 samples per set".to_owned(),
        });
    }
    let num_tokens = p_tokens[0].len();
    if num_tokens == 0
        || p_tokens.iter().any(|s| s.len() != num_tokens)
        || q_tokens.iter().any(|s| s.len() != num_tokens)
    {
        return Err(WorldModelError::ProbeInput {
            detail: "inconsistent spatial token grid count".to_owned(),
        });
    }
    let mut sum = 0.0;
    for t in 0..num_tokens {
        let p_t: Vec<Vec<f64>> = p_tokens.iter().map(|s| s[t].clone()).collect();
        let q_t: Vec<Vec<f64>> = q_tokens.iter().map(|s| s[t].clone()).collect();
        sum += unbiased_gaussian_mmd2(&p_t, &q_t, bandwidth_h)?;
    }
    Ok(sum / num_tokens as f64)
}

/// L2-regularized logistic Classifier Two-Sample Test (C2ST).
///
/// Trains deterministically on the first half of `(p, q)` and evaluates on the held-out half,
/// returning `(raw_accuracy, e_c2st)` where `e_c2st = max(0.0, 2.0 * acc - 1.0) in [0, 1]`.
pub fn logistic_c2st(
    p: &[Vec<f64>],
    q: &[Vec<f64>],
    l2_lambda: f64,
) -> Result<(f64, f64), WorldModelError> {
    if p.len() < 4 || q.len() < 4 {
        return Err(WorldModelError::ProbeInput {
            detail: "C2ST requires >= 4 samples per set".to_owned(),
        });
    }
    if !l2_lambda.is_finite() || l2_lambda < 0.0 {
        return Err(WorldModelError::ProbeInput {
            detail: "l2_lambda must be finite and >= 0".to_owned(),
        });
    }
    let d = p[0].len();
    if d == 0 || p.iter().any(|r| r.len() != d) || q.iter().any(|r| r.len() != d) {
        return Err(WorldModelError::ProbeInput {
            detail: "feature dimension mismatch in logistic_c2st".to_owned(),
        });
    }
    if p.iter()
        .chain(q.iter())
        .any(|r| r.iter().any(|v| !v.is_finite()))
    {
        return Err(WorldModelError::ProbeInput {
            detail: "non-finite feature value in logistic_c2st".to_owned(),
        });
    }
    let split_p = p.len() / 2;
    let split_q = q.len() / 2;

    let mut train_x = Vec::with_capacity(split_p + split_q);
    let mut train_y = Vec::with_capacity(split_p + split_q);
    for row in &p[..split_p] {
        train_x.push(row.as_slice());
        train_y.push(0.0_f64);
    }
    for row in &q[..split_q] {
        train_x.push(row.as_slice());
        train_y.push(1.0_f64);
    }

    // Standardize using training statistics only.
    let n_tr = train_x.len() as f64;
    let mut mean = vec![0.0; d];
    let mut std = vec![0.0; d];
    for row in &train_x {
        for j in 0..d {
            mean[j] += row[j];
        }
    }
    for m in &mut mean {
        *m /= n_tr;
    }
    for row in &train_x {
        for j in 0..d {
            let diff = row[j] - mean[j];
            std[j] += diff * diff;
        }
    }
    for s in &mut std {
        if !s.is_finite() {
            return Err(WorldModelError::ProbeInput {
                detail: "feature variance overflowed finite range in logistic_c2st".to_owned(),
            });
        }
        *s = (*s / n_tr).sqrt().max(1e-6);
    }

    let mut w = vec![0.0; d];
    let mut b = 0.0_f64;
    let lr = 0.2;
    let lam = l2_lambda.max(1e-6);
    for _ in 0..160 {
        let mut gw = vec![0.0; d];
        let mut gb = 0.0;
        for (idx, row) in train_x.iter().enumerate() {
            let mut z = b;
            for j in 0..d {
                z += w[j] * ((row[j] - mean[j]) / std[j]);
            }
            let prob = 1.0 / (1.0 + (-z.clamp(-30.0, 30.0)).exp());
            let err = prob - train_y[idx];
            gb += err;
            for j in 0..d {
                gw[j] += err * ((row[j] - mean[j]) / std[j]);
            }
        }
        b -= lr * (gb / n_tr);
        // Proximal L2 shrinkage step is unconditionally stable for arbitrarily large `l2_lambda`
        // (explicit `w -= lr * (gw/n + lam * w)` diverges whenever `lr * lam > 2`).
        let shrink = 1.0 + lr * lam;
        for j in 0..d {
            w[j] = (w[j] - lr * (gw[j] / n_tr)) / shrink;
        }
    }
    if !b.is_finite() || w.iter().any(|v| !v.is_finite()) {
        return Err(WorldModelError::ProbeInput {
            detail: "logistic_c2st weights diverged to non-finite values".to_owned(),
        });
    }

    let mut correct = 0usize;
    let mut total = 0usize;
    for (slice, label) in [(&p[split_p..], 0.0_f64), (&q[split_q..], 1.0_f64)] {
        for row in slice {
            let mut z = b;
            for j in 0..d {
                z += w[j] * ((row[j] - mean[j]) / std[j]);
            }
            let pred = if z >= 0.0 { 1.0_f64 } else { 0.0_f64 };
            if (pred - label).abs() < 0.5 {
                correct += 1;
            }
            total += 1;
        }
    }
    let acc = correct as f64 / total.max(1) as f64;
    let effect = (2.0 * acc - 1.0).max(0.0);
    Ok((acc, effect))
}

fn average_ranks(values: &[f64]) -> Vec<f64> {
    let n = values.len();
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&a, &b| values[a].total_cmp(&values[b]));
    let mut ranks = vec![0.0; n];
    let mut i = 0;
    while i < n {
        let mut j = i + 1;
        while j < n && (values[order[j]] - values[order[i]]).abs() <= 1e-12 {
            j += 1;
        }
        let avg = 0.5 * ((i + 1 + j) as f64);
        for &idx in &order[i..j] {
            ranks[idx] = avg;
        }
        i = j;
    }
    ranks
}

/// Exact Spearman rank correlation coefficient `rho` (handles ties via average ranks).
pub fn spearman_rank_correlation(x: &[f64], y: &[f64]) -> Result<f64, WorldModelError> {
    let n = x.len();
    if n < 2 || y.len() != n {
        return Err(WorldModelError::ProbeInput {
            detail: "Spearman correlation requires >= 2 paired values".to_owned(),
        });
    }
    if x.iter().any(|v| !v.is_finite()) || y.iter().any(|v| !v.is_finite()) {
        return Err(WorldModelError::ProbeInput {
            detail: "Spearman correlation inputs must be finite".to_owned(),
        });
    }
    let rx = average_ranks(x);
    let ry = average_ranks(y);
    let mx = rx.iter().sum::<f64>() / n as f64;
    let my = ry.iter().sum::<f64>() / n as f64;
    let mut num = 0.0;
    let mut dx2 = 0.0;
    let mut dy2 = 0.0;
    for i in 0..n {
        let ax = rx[i] - mx;
        let ay = ry[i] - my;
        num += ax * ay;
        dx2 += ax * ax;
        dy2 += ay * ay;
    }
    let denom = (dx2 * dy2).sqrt();
    if denom <= 1e-15 {
        Ok(0.0)
    } else {
        Ok((num / denom).clamp(-1.0, 1.0))
    }
}

/// Compute Brier score and Expected Calibration Error (ECE) over `num_bins` uniform bins in `[0, 1]`.
pub fn brier_and_ece(
    probs: &[f64],
    outcomes: &[f64],
    num_bins: usize,
) -> Result<(f64, f64), WorldModelError> {
    let n = probs.len();
    if n == 0 || outcomes.len() != n || num_bins == 0 {
        return Err(WorldModelError::ProbeInput {
            detail: "brier_and_ece requires non-empty paired probs/outcomes and num_bins > 0"
                .to_owned(),
        });
    }
    if probs
        .iter()
        .any(|v| !v.is_finite() || !(0.0..=1.0).contains(v))
        || outcomes
            .iter()
            .any(|v| !v.is_finite() || !(0.0..=1.0).contains(v))
    {
        return Err(WorldModelError::ProbeInput {
            detail: "brier_and_ece requires finite probs and outcomes in [0, 1]".to_owned(),
        });
    }
    let mut brier = 0.0;
    let mut bin_count = vec![0usize; num_bins];
    let mut bin_conf = vec![0.0; num_bins];
    let mut bin_acc = vec![0.0; num_bins];
    for i in 0..n {
        let p = probs[i].clamp(0.0, 1.0);
        let y = outcomes[i];
        brier += (p - y) * (p - y);
        let b = ((p * num_bins as f64).floor() as usize).min(num_bins - 1);
        bin_count[b] += 1;
        bin_conf[b] += p;
        bin_acc[b] += y;
    }
    let brier_score = brier / n as f64;
    let mut ece = 0.0;
    for b in 0..num_bins {
        if bin_count[b] > 0 {
            let w = bin_count[b] as f64 / n as f64;
            let avg_c = bin_conf[b] / bin_count[b] as f64;
            let avg_a = bin_acc[b] / bin_count[b] as f64;
            ece += w * (avg_c - avg_a).abs();
        }
    }
    if !brier_score.is_finite() || !ece.is_finite() {
        return Err(WorldModelError::ProbeInput {
            detail: "brier_and_ece produced non-finite calibration metric".to_owned(),
        });
    }
    Ok((brier_score, ece))
}

/// Fit shrinkage covariance Mahalanobis support model (`(1 - alpha) S + alpha * (tr(S)/d) I`)
/// and compute leave-one-out support threshold at quantile `quantile` (default `0.95`).
pub fn fit_shrinkage_support(
    real_samples: &[Vec<f64>],
    shrinkage_alpha: f64,
    quantile: f64,
) -> Result<ShrinkageSupportModel, WorldModelError> {
    let n = real_samples.len();
    if n < 4 {
        return Err(WorldModelError::ProbeInput {
            detail: "shrinkage support requires >= 4 reference samples".to_owned(),
        });
    }
    if !shrinkage_alpha.is_finite() || !quantile.is_finite() {
        return Err(WorldModelError::ProbeInput {
            detail: "shrinkage_alpha and quantile must be finite".to_owned(),
        });
    }
    let d = real_samples[0].len();
    if d == 0 || real_samples.iter().any(|r| r.len() != d) {
        return Err(WorldModelError::ProbeInput {
            detail: "shrinkage support samples must have non-zero uniform dimension".to_owned(),
        });
    }
    if real_samples
        .iter()
        .any(|r| r.iter().any(|v| !v.is_finite()))
    {
        return Err(WorldModelError::ProbeInput {
            detail: "shrinkage support samples must be finite".to_owned(),
        });
    }
    let alpha = shrinkage_alpha.clamp(1e-4, 1.0);
    let mut mean = vec![0.0; d];
    for row in real_samples {
        for j in 0..d {
            mean[j] += row[j];
        }
    }
    for m in &mut mean {
        *m /= n as f64;
    }

    let mut cov = Matrix::zeros(d, d);
    for row in real_samples {
        for i in 0..d {
            let di = row[i] - mean[i];
            for j in i..d {
                let dj = row[j] - mean[j];
                let v = cov.get(i, j) + di * dj;
                cov.set(i, j, v);
                if i != j {
                    cov.set(j, i, v);
                }
            }
        }
    }
    let denom = (n - 1) as f64;
    let mut trace = 0.0;
    for i in 0..d {
        for j in 0..d {
            let entry = cov.get(i, j) / denom;
            if !entry.is_finite() {
                return Err(WorldModelError::ProbeInput {
                    detail: "shrinkage support covariance overflowed finite range".to_owned(),
                });
            }
            cov.set(i, j, entry);
        }
        trace += cov.get(i, i);
    }
    if !trace.is_finite() {
        return Err(WorldModelError::ProbeInput {
            detail: "shrinkage support covariance trace overflowed finite range".to_owned(),
        });
    }
    let mu_diag = (trace / d as f64).max(1e-6);
    for i in 0..d {
        for j in 0..d {
            let shrunk = (1.0 - alpha) * cov.get(i, j) + if i == j { alpha * mu_diag } else { 0.0 };
            cov.set(i, j, shrunk);
        }
    }

    let eig = jacobi_symmetric_eigen(&cov).map_err(|e| WorldModelError::ProbeInput {
        detail: format!("support eigen failed: {e}"),
    })?;
    let mut inv_cov = Matrix::zeros(d, d);
    for a in 0..d {
        let inv_l = 1.0 / eig.values[a].max(1e-9);
        for i in 0..d {
            let vi = eig.vectors.get(i, a);
            for j in 0..d {
                inv_cov.set(i, j, inv_cov.get(i, j) + inv_l * vi * eig.vectors.get(j, a));
            }
        }
    }

    // Leave-one-out approximate Mahalanobis squared distances via leverage correction.
    let mut d2_vals = Vec::with_capacity(n);
    for row in real_samples {
        let raw = mahalanobis_sq(row, &mean, &inv_cov);
        // LOO scaling factor (n / (n - 1))^2 for finite-sample conservatism.
        let loo = raw * ((n as f64) / ((n - 1) as f64)).powi(2);
        d2_vals.push(loo);
    }
    d2_vals.sort_by(|a, b| a.total_cmp(b));
    let q_idx = (((d2_vals.len() - 1) as f64) * quantile.clamp(0.5, 1.0)).ceil() as usize;
    let threshold_sq = d2_vals[q_idx.min(d2_vals.len() - 1)];

    Ok(ShrinkageSupportModel {
        mean,
        covariance: cov,
        inv_covariance: inv_cov,
        shrinkage_alpha: alpha,
        threshold_sq,
    })
}

#[must_use]
pub fn mahalanobis_sq(x: &[f64], mean: &[f64], inv_cov: &Matrix) -> f64 {
    let d = mean.len();
    if x.len() != d || inv_cov.rows != d || inv_cov.cols != d {
        return f64::INFINITY;
    }
    if x.iter().any(|v| !v.is_finite()) {
        return f64::INFINITY;
    }
    let mut sum = 0.0;
    for i in 0..d {
        let di = x[i] - mean[i];
        let mut row_acc = 0.0;
        for j in 0..d {
            row_acc += inv_cov.get(i, j) * (x[j] - mean[j]);
        }
        sum += di * row_acc;
    }
    if !sum.is_finite() {
        f64::INFINITY
    } else {
        sum.max(0.0)
    }
}

impl ShrinkageSupportModel {
    #[must_use]
    pub fn is_in_support(&self, x: &[f64]) -> bool {
        if x.len() != self.mean.len() || x.iter().any(|v| !v.is_finite()) {
            return false;
        }
        let d2 = mahalanobis_sq(x, &self.mean, &self.inv_covariance);
        d2.is_finite() && d2 <= self.threshold_sq
    }
}

/// Evaluate the full latent domain-gap & predictivity gate and emit a bound receipt.
#[allow(clippy::too_many_arguments)]
pub fn evaluate_domain_gap(
    model_weight_id: &str,
    layers: &[String],
    render_source: &str,
    scene_family: &str,
    real_latents: &[Vec<f64>],
    render_latents: &[Vec<f64>],
    real_ref_split: Option<&[Vec<f64>]>,
    bandwidth_h_override: Option<f64>,
    equivalence_delta: f64,
    ranking_real: Option<&[f64]>,
    ranking_render: Option<&[f64]>,
) -> Result<DomainGapReport, WorldModelError> {
    if !equivalence_delta.is_finite() || equivalence_delta < 0.0 {
        return Err(WorldModelError::ProbeInput {
            detail: "equivalence_delta must be finite and >= 0".to_owned(),
        });
    }
    let h = match bandwidth_h_override {
        Some(v) => v,
        None => median_heuristic_bandwidth(real_latents)?,
    };
    let mmd2_unbiased = unbiased_gaussian_mmd2(real_latents, render_latents, h)?;
    let (c2st_raw_accuracy, c2st_effect_size) = logistic_c2st(real_latents, render_latents, 0.1)?;

    let mmd2_ref = match real_ref_split {
        Some(other_real) if other_real.len() >= 2 => {
            Some(unbiased_gaussian_mmd2(real_latents, other_real, h)?.max(1e-6))
        }
        _ => None,
    };
    let equivalence_ratio = mmd2_ref.map(|d_ref| mmd2_unbiased.max(0.0) / d_ref);
    let spearman_rho = match (ranking_real, ranking_render) {
        (None, None) => None,
        (Some(r), Some(s)) if r.len() >= 2 && r.len() == s.len() => {
            Some(spearman_rank_correlation(r, s)?)
        }
        _ => {
            return Err(WorldModelError::ProbeInput {
                detail: "ranking_real and ranking_render must both be provided with matching length >= 2".to_owned(),
            });
        }
    };

    let support = fit_shrinkage_support(real_latents, 0.15, 0.95)?;
    let in_count = render_latents
        .iter()
        .filter(|x| support.is_in_support(x))
        .count();
    let in_support_fraction = in_count as f64 / render_latents.len().max(1) as f64;

    let equiv_ok =
        equivalence_ratio.map_or(mmd2_unbiased <= 0.15, |r| r <= 1.0 + equivalence_delta);
    let rank_ok = spearman_rho.is_none_or(|rho| rho >= 0.7);
    let passed = equiv_ok && rank_ok;

    let preimage = format!(
        "{DOMAIN_GAP_RECEIPT_SCHEMA}|{model_weight_id}|{}|{render_source}|{scene_family}|{h:.9}|{mmd2_unbiased:.9}|{c2st_effect_size:.9}|{passed}",
        layers.join(",")
    );
    let receipt_digest = domain_hash_hex(DOMAIN_GAP_RECEIPT_SCHEMA, preimage.as_bytes());

    Ok(DomainGapReport {
        schema: DOMAIN_GAP_RECEIPT_SCHEMA.to_owned(),
        gate_scope: GATE_SCOPE_IN_SUPPORT_ONLY.to_owned(),
        model_weight_id: model_weight_id.to_owned(),
        layers: layers.to_vec(),
        render_source: render_source.to_owned(),
        scene_family: scene_family.to_owned(),
        bandwidth_h: h,
        mmd2_unbiased,
        mmd2_ref_real_vs_real: mmd2_ref,
        equivalence_ratio,
        c2st_raw_accuracy,
        c2st_effect_size,
        spatial_token_mmd2: None,
        spearman_rho,
        brier_score: None,
        ece: None,
        in_support_fraction,
        passed,
        receipt_digest,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn splitmix64(state: &mut u64) -> u64 {
        *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = *state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn rand_norm(state: &mut u64) -> f64 {
        let u1 = ((splitmix64(state) >> 11) as f64 / ((1u64 << 53) as f64)).max(1e-12);
        let u2 = (splitmix64(state) >> 11) as f64 / ((1u64 << 53) as f64);
        (-2.0 * u1.ln()).sqrt() * (std::f64::consts::TAU * u2).cos()
    }

    #[test]
    fn unbiased_mmd2_reproduces_exact_gaussian_shift_known_answer() {
        // UWM-09 known answer: d=2, sigma=h=1, Delta=(1,0) -> (2/3)(1 - exp(-1/6)) = 0.1023455167.
        let expected = (2.0 / 3.0) * (1.0 - (-1.0_f64 / 6.0).exp());
        let mut rng = 1u64;
        let n = 600;
        let p: Vec<Vec<f64>> = (0..n)
            .map(|_| vec![rand_norm(&mut rng), rand_norm(&mut rng)])
            .collect();
        let q: Vec<Vec<f64>> = (0..n)
            .map(|_| vec![1.0 + rand_norm(&mut rng), rand_norm(&mut rng)])
            .collect();
        let mmd2 = unbiased_gaussian_mmd2(&p, &q, 1.0).expect("mmd2");
        assert!(
            (mmd2 - expected).abs() < 0.025,
            "mmd2={mmd2} expected={expected}"
        );
    }

    #[test]
    fn spearman_reproduces_adjacent_swap_of_eight_known_answer() {
        // UWM-09 known answer: one adjacent swap of 8 -> 1 - 6*2 / (8*63) = 41/42 = 0.976190476...
        let a = vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0];
        let b = vec![1.0, 2.0, 4.0, 3.0, 5.0, 6.0, 7.0, 8.0];
        let rho = spearman_rank_correlation(&a, &b).expect("spearman");
        assert!((rho - 41.0 / 42.0).abs() < 1e-12, "rho={rho}");
    }

    #[test]
    fn spatial_token_shift_detected_when_pooled_mean_cancels_it() {
        let mut p_tok = Vec::new();
        let mut q_tok = Vec::new();
        for i in 0..16 {
            let base = (i as f64) * 0.05;
            p_tok.push(vec![vec![base, 0.0], vec![base, 0.0]]);
            // Shift token 0 by +2 and token 1 by -2 so the pooled mean is identical!
            q_tok.push(vec![vec![base + 2.0, 0.0], vec![base - 2.0, 0.0]]);
        }
        let p_pool: Vec<Vec<f64>> = p_tok
            .iter()
            .map(|s| vec![0.5 * (s[0][0] + s[1][0]), 0.0])
            .collect();
        let q_pool: Vec<Vec<f64>> = q_tok
            .iter()
            .map(|s| vec![0.5 * (s[0][0] + s[1][0]), 0.0])
            .collect();
        let mmd_pool = unbiased_gaussian_mmd2(&p_pool, &q_pool, 1.0).unwrap();
        let mmd_self = unbiased_gaussian_mmd2(&p_pool, &p_pool, 1.0).unwrap();
        let mmd_spatial = spatial_token_mmd2(&p_tok, &q_tok, 1.0).unwrap();
        // Pooled representations are identical, so the U-statistic matches the exact
        // self-MMD_u^2(P, P) = -(2/n)(1 - k_off) <= 0 while spatial tokens catch the shift.
        assert!(
            mmd_pool <= 0.0 && (mmd_pool - mmd_self).abs() < 1e-15,
            "pooled should cancel identically to self-MMD^2: mmd_pool={mmd_pool} mmd_self={mmd_self}"
        );
        assert!(
            mmd_spatial > 0.5,
            "spatial must catch localized shift: {mmd_spatial}"
        );
    }

    #[test]
    fn shrinkage_support_classifies_in_and_out_of_support_points() {
        let mut rng = 99u64;
        let real: Vec<Vec<f64>> = (0..40)
            .map(|_| vec![rand_norm(&mut rng), rand_norm(&mut rng)])
            .collect();
        let support = fit_shrinkage_support(&real, 0.15, 0.95).unwrap();
        assert!(support.is_in_support(&[0.0, 0.0]));
        assert!(!support.is_in_support(&[10.0, 10.0]));
        // Critical regression: NaN/Inf inputs must NEVER pass as in-support (`NaN.max(0.0) == 0.0` trap).
        assert!(!support.is_in_support(&[f64::NAN, 0.0]));
        assert!(!support.is_in_support(&[f64::INFINITY, 0.0]));
        assert!(
            mahalanobis_sq(&[f64::NAN, 0.0], &support.mean, &support.inv_covariance).is_infinite()
        );

        // Ragged/non-finite inputs must return Err(ProbeInput), never panic.
        let ragged = vec![vec![1.0, 2.0], vec![1.0], vec![1.0, 2.0], vec![1.0, 2.0]];
        assert!(fit_shrinkage_support(&ragged, 0.15, 0.95).is_err());
        assert!(logistic_c2st(&ragged, &real[..4], 0.1).is_err());

        // Extreme bandwidth underflow (1e-200) and overflowing pairwise distances (1e200) must
        // refuse with Err(ProbeInput) rather than returning Ok(NaN).
        let tiny_p = vec![vec![0.0, 0.0], vec![0.0, 0.0]];
        let tiny_q = vec![vec![0.0, 0.0], vec![1.0, 0.0]];
        assert!(unbiased_gaussian_mmd2(&tiny_p, &tiny_q, 1e-200).is_err());
        let huge_p = vec![vec![1e200, 0.0], vec![-1e200, 0.0]];
        let huge_q = vec![vec![0.0, 1e200], vec![0.0, -1e200]];
        assert!(unbiased_gaussian_mmd2(&huge_p, &huge_q, 1.0).is_err());

        // Mismatched or one-sided ranking vectors must refuse instead of silently passing rank_ok.
        assert!(
            evaluate_domain_gap(
                "m",
                &["pool".to_owned()],
                "threejs",
                "cruise",
                &real[..8],
                &real[8..16],
                None,
                Some(1.0),
                0.5,
                Some(&[1.0, 2.0, 3.0]),
                Some(&[1.0, 2.0]),
            )
            .is_err()
        );
        assert!(
            evaluate_domain_gap(
                "m",
                &["pool".to_owned()],
                "threejs",
                "cruise",
                &real[..8],
                &real[8..16],
                None,
                Some(1.0),
                0.5,
                Some(&[1.0, 2.0, 3.0]),
                None,
            )
            .is_err()
        );

        // Overflowing 1e200 samples must refuse in support & C2ST, and out-of-range outcomes in Brier/ECE.
        let huge_rows = vec![
            vec![1e200, 0.0],
            vec![-1e200, 0.0],
            vec![0.0, 1e200],
            vec![0.0, -1e200],
        ];
        assert!(fit_shrinkage_support(&huge_rows, 0.15, 0.95).is_err());
        assert!(logistic_c2st(&huge_rows, &real[..4], 0.1).is_err());
        assert!(brier_and_ece(&[0.5, 0.5], &[1.5, 0.0], 10).is_err());
        assert!(brier_and_ece(&[-0.1, 0.5], &[0.0, 1.0], 10).is_err());
        assert!(brier_and_ece(&[1.2, 0.5], &[0.0, 1.0], 10).is_err());

        // median_heuristic_bandwidth must reject ragged, non-finite, and overflowing samples.
        assert!(median_heuristic_bandwidth(&ragged).is_err());
        assert!(median_heuristic_bandwidth(&[vec![f64::NAN, 0.0], vec![0.0, 0.0]]).is_err());
        assert!(median_heuristic_bandwidth(&huge_rows).is_err());

        // Proximal L2 step in logistic_c2st must remain stable and separable even at large lambda=100.
        let shifted: Vec<Vec<f64>> = real.iter().map(|r| vec![r[0] + 6.0, r[1] - 4.0]).collect();
        let (acc, eff) = logistic_c2st(&real, &shifted, 100.0).expect("stable at high l2_lambda");
        assert!(
            acc.is_finite() && eff.is_finite() && acc > 0.9,
            "acc={acc} eff={eff}"
        );
    }
}
