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

use frob_core::canon::{CanonError, CanonWriter, CanonicalBytes};
use frob_weights::domain_hash_hex;
use frob_weights::linalg::{Matrix, jacobi_symmetric_eigen};

use crate::WorldModelError;
use crate::backend::VehicleActionCmd;
use crate::controller::{ControllerTickOutput, WorldModelController};

pub const DOMAIN_GAP_RECEIPT_SCHEMA: &str = "frob.wm.domain-gap.receipt/1";
pub const PAIRED_REPLAY_SCHEMA: &str = "frob.wm.paired-replay.receipt/1";
pub const SIM_TO_REAL_TRANSFER_SCHEMA: &str = "frob.wm.sim-to-real-transfer.receipt/1";
pub const SHADOW_TRUST_CARD_SCHEMA: &str = "frob.wm.shadow_trust_decision/1";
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

/// Shadow-mode trust posture recommended by [`ShadowTrustObserver`] (`AU-02b`, informing `OPEN-SHIELD-2`).
///
/// Purely diagnostic in shadow mode: never alters `ShieldLimits` or emitted [`VehicleActionCmd`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ShadowTrustAction {
    TrustPolicy,
    TightenToConservative,
    FallbackSafeStop,
}

impl ShadowTrustAction {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TrustPolicy => "trust_policy",
            Self::TightenToConservative => "tighten_to_conservative",
            Self::FallbackSafeStop => "fallback_safe_stop",
        }
    }
}

/// One step of shadow-mode calibrated trust observation alongside the legacy static 0.95
/// Mahalanobis quantile check (`AU-02b`).
#[derive(Debug, Clone, PartialEq)]
pub struct ShadowTrustObservation {
    pub step: u64,
    pub mahalanobis_sq: f64,
    pub legacy_in_support: bool,
    pub shadow_action: ShadowTrustAction,
    pub unconstrained_action: ShadowTrustAction,
    pub hysteresis_held: bool,
    pub disagreed_with_legacy: bool,
    pub fail_closed_reason: &'static str,
    pub e_value: f64,
    pub e_plus: f64,
    pub e_minus: f64,
    pub aci_alpha_t: f64,
    pub aci_covered: bool,
    pub bocpd_changepoint_prob: f64,
    pub expected_losses: [f64; 3],
    pub decision_margin: f64,
}

impl ShadowTrustObservation {
    /// Emit canonical D0 JSON (`frob.wm.shadow_trust_decision/1`) with all three authorization
    /// flags locked to `false` and `reality_scope = "no-claim"`.
    pub fn to_canonical_json(&self) -> Result<CanonicalBytes, CanonError> {
        let safe_f64 = |v: f64| if v.is_finite() { v } else { 1.0e300 };
        let mut w = CanonWriter::new();
        w.value()?.object(|o| {
            o.f64_shortest("aci_alpha_t", safe_f64(self.aci_alpha_t))?;
            o.bool("aci_covered", self.aci_covered)?;
            o.f64_shortest(
                "bocpd_changepoint_prob",
                safe_f64(self.bocpd_changepoint_prob),
            )?;
            o.f64_shortest("decision_margin", safe_f64(self.decision_margin))?;
            o.bool("disagreed_with_legacy", self.disagreed_with_legacy)?;
            o.f64_shortest("e_minus", safe_f64(self.e_minus))?;
            o.f64_shortest("e_plus", safe_f64(self.e_plus))?;
            o.f64_shortest("e_value", safe_f64(self.e_value))?;
            o.bool("execution_authorized", false)?;
            o.f64_shortest("expected_loss_fallback", safe_f64(self.expected_losses[2]))?;
            o.f64_shortest("expected_loss_tighten", safe_f64(self.expected_losses[1]))?;
            o.f64_shortest("expected_loss_trust", safe_f64(self.expected_losses[0]))?;
            o.str("fail_closed_reason", self.fail_closed_reason)?;
            o.bool("hardware_safety_signoff", false)?;
            o.bool("hysteresis_held", self.hysteresis_held)?;
            o.bool("legacy_in_support", self.legacy_in_support)?;
            o.f64_shortest("mahalanobis_sq", safe_f64(self.mahalanobis_sq))?;
            o.str("reality_scope", "no-claim")?;
            o.str("schema", SHADOW_TRUST_CARD_SCHEMA)?;
            o.str("shadow_action", self.shadow_action.as_str())?;
            o.bool("sim_to_real_certified", false)?;
            o.u64str("step", self.step)?;
            o.str("unconstrained_action", self.unconstrained_action.as_str())?;
            Ok(())
        })?;
        w.finish()
    }
}

/// Summary statistics emitted by [`ShadowTrustObserver`] to inform `OPEN-SHIELD-2`.
#[derive(Debug, Clone, PartialEq)]
pub struct ShadowCalibrationSummary {
    pub steps: u64,
    pub legacy_oos_count: u64,
    pub shadow_tighten_count: u64,
    pub shadow_fallback_count: u64,
    pub disagreement_count: u64,
    pub first_shadow_escalation_step: Option<u64>,
    pub first_legacy_oos_step: Option<u64>,
    pub shadow_lead_ticks: Option<i64>,
}

const SHADOW_BOCPD_R_MAX: usize = 64;

fn shadow_ln_gamma(z: f64) -> f64 {
    const COEFFS: [f64; 9] = [
        0.999_999_999_999_809_9,
        676.520_368_121_885_1,
        -1_259.139_216_722_402_8,
        771.323_428_777_653_1,
        -176.615_029_162_140_6,
        12.507_343_278_686_905,
        -0.138_571_095_265_720_12,
        9.984_369_578_019_572e-6,
        1.505_632_735_149_311_6e-7,
    ];
    let x = z - 1.0;
    let mut sum = COEFFS[0];
    for (idx, &c) in COEFFS.iter().enumerate().skip(1) {
        sum += c / (x + idx as f64);
    }
    let t = x + 7.5;
    0.5 * (2.0 * std::f64::consts::PI).ln() + (x + 0.5) * t.ln() - t + sum.ln()
}

fn shadow_student_t_pdf(x: f64, mu: f64, scale_sq: f64, df: f64) -> f64 {
    if !scale_sq.is_finite() || scale_sq <= 0.0 || !df.is_finite() || df <= 0.0 {
        return 0.0;
    }
    let diff = x - mu;
    let norm = shadow_ln_gamma(0.5 * (df + 1.0))
        - shadow_ln_gamma(0.5 * df)
        - 0.5 * (df * std::f64::consts::PI * scale_sq).ln();
    let kernel = -0.5 * (df + 1.0) * (1.0 + (diff * diff) / (df * scale_sq)).ln();
    let log_p = norm + kernel;
    if log_p < -700.0 {
        0.0
    } else {
        log_p.exp().max(0.0)
    }
}

/// Opt-in shadow-mode trust observer over [`ShrinkageSupportModel`] (`AU-02b`, `OPEN-SHIELD-2`).
///
/// Mirrors the `frob-ground::drift::TrustDecisionCore` mathematics (two-sided ONS betting
/// rank-drift e-process with finite-sample slack `max(1/sqrt(n), 0.02)`, Gibbs-Candes ACI,
/// fixed-horizon `R_MAX=64` conjugate BOCPD, and 3-action expected-loss core with dwell
/// hysteresis) inside Layer 4 `frob-worldmodel` without introducing any upward crate-layer edge
/// and without ever altering emitted [`VehicleActionCmd`] or [`ShieldLimits`].
#[derive(Debug, Clone, PartialEq)]
pub struct ShadowTrustObserver {
    support: ShrinkageSupportModel,
    sorted_cal_d2: Vec<f64>,
    alpha_d: f64,
    slack: f64,
    e_plus: f64,
    e_minus: f64,
    lambda_plus: f64,
    lambda_minus: f64,
    ons_a_plus: f64,
    ons_a_minus: f64,
    alarmed: bool,
    aci_alpha_t: f64,
    aci_gamma: f64,
    bocpd_hazard: f64,
    bocpd_short_window: usize,
    mu0: f64,
    kappa0: f64,
    alpha0: f64,
    beta0: f64,
    run_probs: [f64; SHADOW_BOCPD_R_MAX],
    mu: [f64; SHADOW_BOCPD_R_MAX],
    kappa: [f64; SHADOW_BOCPD_R_MAX],
    alpha: [f64; SHADOW_BOCPD_R_MAX],
    beta: [f64; SHADOW_BOCPD_R_MAX],
    last_cp_prob: f64,
    current_action: ShadowTrustAction,
    deescalate_streak: u64,
    min_dwell_ticks: u64,
    steps: u64,
    legacy_oos_count: u64,
    shadow_tighten_count: u64,
    shadow_fallback_count: u64,
    disagreement_count: u64,
    first_shadow_escalation_step: Option<u64>,
    first_legacy_oos_step: Option<u64>,
}

impl ShadowTrustObserver {
    /// Fit a shadow-mode calibrated trust observer directly on reference in-support latents.
    pub fn fit(
        reference_latents: &[Vec<f64>],
        shrinkage_alpha: f64,
        alpha_d: f64,
    ) -> Result<Self, WorldModelError> {
        if !alpha_d.is_finite() || alpha_d <= 0.0 || alpha_d >= 1.0 {
            return Err(WorldModelError::ProbeInput {
                detail: "ShadowTrustObserver alpha_d must lie strictly in (0, 1)".to_owned(),
            });
        }
        let support = fit_shrinkage_support(reference_latents, shrinkage_alpha, 1.0 - alpha_d)?;
        let n = reference_latents.len();
        let loo_scale = ((n as f64) / ((n - 1) as f64)).powi(2);
        let mut sorted_cal_d2: Vec<f64> = reference_latents
            .iter()
            .map(|r| mahalanobis_sq(r, &support.mean, &support.inv_covariance) * loo_scale)
            .collect();
        sorted_cal_d2.sort_by(f64::total_cmp);

        let mean = sorted_cal_d2.iter().sum::<f64>() / (n as f64);
        let var = sorted_cal_d2
            .iter()
            .map(|&v| {
                let d = v - mean;
                d * d
            })
            .sum::<f64>()
            / ((n - 1) as f64);
        let slack = (1.0 / (n as f64).sqrt()).max(0.02).min(0.49);
        let init_lambda = 0.85 * (0.95 / (0.5 + slack));
        let mut run_probs = [0.0_f64; SHADOW_BOCPD_R_MAX];
        run_probs[0] = 1.0;

        Ok(Self {
            support,
            sorted_cal_d2,
            alpha_d,
            slack,
            e_plus: 1.0,
            e_minus: 1.0,
            lambda_plus: init_lambda,
            lambda_minus: init_lambda,
            ons_a_plus: 1.0,
            ons_a_minus: 1.0,
            alarmed: false,
            aci_alpha_t: alpha_d,
            aci_gamma: 0.05,
            bocpd_hazard: 0.02,
            bocpd_short_window: 8,
            mu0: mean,
            kappa0: 1.0,
            alpha0: 2.0,
            beta0: 2.0 * var.max(1e-6),
            run_probs,
            mu: [mean; SHADOW_BOCPD_R_MAX],
            kappa: [1.0; SHADOW_BOCPD_R_MAX],
            alpha: [2.0; SHADOW_BOCPD_R_MAX],
            beta: [2.0 * var.max(1e-6); SHADOW_BOCPD_R_MAX],
            last_cp_prob: 0.0,
            current_action: ShadowTrustAction::TrustPolicy,
            deescalate_streak: 0,
            min_dwell_ticks: 4,
            steps: 0,
            legacy_oos_count: 0,
            shadow_tighten_count: 0,
            shadow_fallback_count: 0,
            disagreement_count: 0,
            first_shadow_escalation_step: None,
            first_legacy_oos_step: None,
        })
    }

    #[must_use]
    pub const fn support_model(&self) -> &ShrinkageSupportModel {
        &self.support
    }

    #[must_use]
    pub fn summary(&self) -> ShadowCalibrationSummary {
        let shadow_lead_ticks = match (
            self.first_shadow_escalation_step,
            self.first_legacy_oos_step,
        ) {
            (Some(s), Some(l)) => Some((l as i64) - (s as i64)),
            _ => None,
        };
        ShadowCalibrationSummary {
            steps: self.steps,
            legacy_oos_count: self.legacy_oos_count,
            shadow_tighten_count: self.shadow_tighten_count,
            shadow_fallback_count: self.shadow_fallback_count,
            disagreement_count: self.disagreement_count,
            first_shadow_escalation_step: self.first_shadow_escalation_step,
            first_legacy_oos_step: self.first_legacy_oos_step,
            shadow_lead_ticks,
        }
    }

    /// Observe one latent vector in pure shadow mode (zero actuation side effects).
    pub fn observe_latent(&mut self, step_key: &str, latent: &[f64]) -> ShadowTrustObservation {
        self.steps += 1;
        let legacy_in_support = self.support.is_in_support(latent);
        if !legacy_in_support {
            self.legacy_oos_count += 1;
            if self.first_legacy_oos_step.is_none() {
                self.first_legacy_oos_step = Some(self.steps);
            }
        }
        let d2 = mahalanobis_sq(latent, &self.support.mean, &self.support.inv_covariance);
        if !d2.is_finite() {
            self.current_action = ShadowTrustAction::FallbackSafeStop;
            self.deescalate_streak = 0;
            self.shadow_fallback_count += 1;
            if self.first_shadow_escalation_step.is_none() {
                self.first_shadow_escalation_step = Some(self.steps);
            }
            let disagreed = legacy_in_support;
            if disagreed {
                self.disagreement_count += 1;
            }
            return ShadowTrustObservation {
                step: self.steps,
                mahalanobis_sq: d2,
                legacy_in_support,
                shadow_action: ShadowTrustAction::FallbackSafeStop,
                unconstrained_action: ShadowTrustAction::FallbackSafeStop,
                hysteresis_held: false,
                disagreed_with_legacy: disagreed,
                fail_closed_reason: "non_finite_observation",
                e_value: 0.5 * (self.e_plus + self.e_minus),
                e_plus: self.e_plus,
                e_minus: self.e_minus,
                aci_alpha_t: self.aci_alpha_t.clamp(0.0, 1.0),
                aci_covered: false,
                bocpd_changepoint_prob: self.last_cp_prob,
                expected_losses: [20.0, 4.0, 0.2],
                decision_margin: 3.8,
            };
        }

        // 1. Address-keyed reproducible normalized rank + two-sided ONS betting e-process.
        let n = self.sorted_cal_d2.len();
        let less = self.sorted_cal_d2.partition_point(|&s| s < d2);
        let leq = self.sorted_cal_d2.partition_point(|&s| s <= d2);
        let ties = leq - less;
        let digest_hex = domain_hash_hex(
            "frob.wm.shadow_rank_tie/1",
            format!("{step_key}:{}", self.steps).as_bytes(),
        );
        let raw_u64 = u64::from_str_radix(&digest_hex[..16], 16).unwrap_or(0);
        let v = (((raw_u64 >> 11) as f64) + 0.5) / ((1u64 << 53) as f64);
        let u = (((less as f64) + v * ((ties + 1) as f64)) / ((n + 1) as f64)).clamp(0.0, 1.0);

        let lambda_cap = 0.95 / (0.5 + self.slack);
        let g_plus = u - 0.5 - self.slack;
        let g_minus = 0.5 - self.slack - u;
        let fp = (1.0 + self.lambda_plus * g_plus).max(1e-12);
        let fm = (1.0 + self.lambda_minus * g_minus).max(1e-12);
        self.e_plus = (self.e_plus * fp).min(1e300);
        self.e_minus = (self.e_minus * fm).min(1e300);
        const ONS_COEFF: f64 = 2.218_827_740_331_377;
        let zp = g_plus / fp;
        self.ons_a_plus += zp * zp;
        self.lambda_plus =
            (self.lambda_plus + ONS_COEFF * (zp / self.ons_a_plus)).clamp(0.0, lambda_cap);
        let zm = g_minus / fm;
        self.ons_a_minus += zm * zm;
        self.lambda_minus =
            (self.lambda_minus + ONS_COEFF * (zm / self.ons_a_minus)).clamp(0.0, lambda_cap);
        let e_val = 0.5 * (self.e_plus + self.e_minus);
        if e_val >= 1.0 / self.alpha_d {
            self.alarmed = true;
        }

        // 2. Adaptive Conformal Inference (Gibbs & Candes 2021).
        let aci_thresh = if self.aci_alpha_t <= 0.0 {
            f64::INFINITY
        } else if self.aci_alpha_t >= 1.0 {
            f64::NEG_INFINITY
        } else {
            let idx = (((n as f64) + 1.0) * (1.0 - self.aci_alpha_t)).ceil() as usize;
            if idx == 0 {
                self.sorted_cal_d2[0]
            } else if idx > n {
                f64::INFINITY
            } else {
                self.sorted_cal_d2[idx - 1]
            }
        };
        let aci_covered = d2 <= aci_thresh;
        let err = if aci_covered { 0.0 } else { 1.0 };
        self.aci_alpha_t += self.aci_gamma * (self.alpha_d - err);

        // 3. Bounded-window conjugate BOCPD (R_MAX = 64).
        let mut next_p = [0.0_f64; SHADOW_BOCPD_R_MAX];
        let mut next_mu = [self.mu0; SHADOW_BOCPD_R_MAX];
        let mut next_k = [self.kappa0; SHADOW_BOCPD_R_MAX];
        let mut next_a = [self.alpha0; SHADOW_BOCPD_R_MAX];
        let mut next_b = [self.beta0; SHADOW_BOCPD_R_MAX];
        let mut cp_mass = 0.0_f64;
        for r in 0..SHADOW_BOCPD_R_MAX {
            let pr = self.run_probs[r];
            if pr <= 0.0 {
                continue;
            }
            let df = 2.0 * self.alpha[r];
            let s2 = (self.beta[r] * (self.kappa[r] + 1.0)) / (self.alpha[r] * self.kappa[r]);
            let joint = pr * shadow_student_t_pdf(d2, self.mu[r], s2, df);
            cp_mass += joint * self.bocpd_hazard;
            let dst = (r + 1).min(SHADOW_BOCPD_R_MAX - 1);
            let kn = self.kappa[r] + 1.0;
            let mn = (self.kappa[r] * self.mu[r] + d2) / kn;
            let an = self.alpha[r] + 0.5;
            let diff = d2 - self.mu[r];
            let bn = self.beta[r] + (self.kappa[r] * diff * diff) / (2.0 * kn);
            let grow = joint * (1.0 - self.bocpd_hazard);
            if dst == SHADOW_BOCPD_R_MAX - 1 && next_p[dst] > 0.0 {
                let wo = next_p[dst];
                let wt = wo + grow;
                if wt > 0.0 {
                    next_mu[dst] = (wo * next_mu[dst] + grow * mn) / wt;
                    next_k[dst] = (wo * next_k[dst] + grow * kn) / wt;
                    next_a[dst] = (wo * next_a[dst] + grow * an) / wt;
                    next_b[dst] = (wo * next_b[dst] + grow * bn) / wt;
                }
                next_p[dst] = wt;
            } else {
                next_p[dst] = grow;
                next_mu[dst] = mn;
                next_k[dst] = kn;
                next_a[dst] = an;
                next_b[dst] = bn;
            }
        }
        next_p[0] = cp_mass;
        let tot: f64 = next_p.iter().sum();
        if tot > 0.0 && tot.is_finite() {
            for p in &mut next_p {
                *p /= tot;
            }
        } else {
            next_p = [0.0; SHADOW_BOCPD_R_MAX];
            next_p[0] = 1.0;
        }
        self.run_probs = next_p;
        self.mu = next_mu;
        self.kappa = next_k;
        self.alpha = next_a;
        self.beta = next_b;
        let cp_prob = if (self.steps as usize) <= self.bocpd_short_window {
            0.0
        } else {
            self.run_probs[..=self.bocpd_short_window]
                .iter()
                .sum::<f64>()
                .clamp(0.0, 1.0)
        };
        self.last_cp_prob = cp_prob;

        // 4. 3-action expected-loss selection + dwell hysteresis + fail-closed alarm override.
        let thresh_log = (1.0 / self.alpha_d).ln().max(1e-6);
        let e_risk = (e_val.max(1.0).ln() / thresh_log).clamp(0.0, 1.0);
        let aci_pressure = ((self.alpha_d - self.aci_alpha_t.clamp(0.0, 1.0))
            / self.alpha_d.max(1e-6))
        .clamp(0.0, 1.0);
        let p_ood = (0.55 * e_risk + 0.45 * cp_prob).clamp(0.0, 1.0);
        let p_drift = ((1.0 - p_ood) * (0.60 * aci_pressure + 0.40 * cp_prob)).clamp(0.0, 1.0);
        let p_nom = (1.0 - p_ood - p_drift).max(0.0);
        let psum = p_nom + p_drift + p_ood;
        let post = if psum > 0.0 {
            [p_nom / psum, p_drift / psum, p_ood / psum]
        } else {
            [0.0, 0.0, 1.0]
        };
        let losses = [
            0.0 * post[0] + 2.0 * post[1] + 20.0 * post[2],
            0.5 * post[0] + 0.3 * post[1] + 4.0 * post[2],
            3.0 * post[0] + 1.5 * post[1] + 0.2 * post[2],
        ];
        let actions = [
            ShadowTrustAction::TrustPolicy,
            ShadowTrustAction::TightenToConservative,
            ShadowTrustAction::FallbackSafeStop,
        ];
        let mut best = 0usize;
        for (i, &loss) in losses.iter().enumerate().skip(1) {
            if loss <= losses[best] {
                best = i;
            }
        }
        let mut runner = f64::INFINITY;
        for (i, &loss) in losses.iter().enumerate() {
            if i != best && loss < runner {
                runner = loss;
            }
        }
        let margin = (runner - losses[best]).max(0.0);
        let unconstrained = actions[best];

        let (final_action, hysteresis_held, fail_closed_reason) = if self.alarmed {
            self.current_action = ShadowTrustAction::FallbackSafeStop;
            self.deescalate_streak = 0;
            (
                ShadowTrustAction::FallbackSafeStop,
                false,
                "rank_drift_alarm",
            )
        } else if unconstrained >= self.current_action {
            self.current_action = unconstrained;
            self.deescalate_streak = 0;
            (unconstrained, false, "none")
        } else {
            self.deescalate_streak += 1;
            if self.deescalate_streak >= self.min_dwell_ticks {
                self.current_action = unconstrained;
                self.deescalate_streak = 0;
                (unconstrained, false, "none")
            } else {
                (self.current_action, true, "none")
            }
        };

        match final_action {
            ShadowTrustAction::TrustPolicy => {}
            ShadowTrustAction::TightenToConservative => {
                self.shadow_tighten_count += 1;
                if self.first_shadow_escalation_step.is_none() {
                    self.first_shadow_escalation_step = Some(self.steps);
                }
            }
            ShadowTrustAction::FallbackSafeStop => {
                self.shadow_fallback_count += 1;
                if self.first_shadow_escalation_step.is_none() {
                    self.first_shadow_escalation_step = Some(self.steps);
                }
            }
        }
        let shadow_trusts = final_action == ShadowTrustAction::TrustPolicy;
        let disagreed = shadow_trusts != legacy_in_support;
        if disagreed {
            self.disagreement_count += 1;
        }

        ShadowTrustObservation {
            step: self.steps,
            mahalanobis_sq: d2,
            legacy_in_support,
            shadow_action: final_action,
            unconstrained_action: unconstrained,
            hysteresis_held,
            disagreed_with_legacy: disagreed,
            fail_closed_reason,
            e_value: e_val,
            e_plus: self.e_plus,
            e_minus: self.e_minus,
            aci_alpha_t: self.aci_alpha_t.clamp(0.0, 1.0),
            aci_covered,
            bocpd_changepoint_prob: cp_prob,
            expected_losses: losses,
            decision_margin: margin,
        }
    }

    /// Execute one [`WorldModelController::step`] untouched and record a shadow trust decision
    /// on the incoming latent frame. Guaranteed bit-identical to calling `controller.step` alone.
    pub fn observe_controller_step(
        &mut self,
        controller: &mut WorldModelController,
        frame: Vec<f64>,
        baseline: VehicleActionCmd,
    ) -> Result<(ControllerTickOutput, ShadowTrustObservation), WorldModelError> {
        let step_key = format!("{}:{}", controller.model_id, controller.control_tick);
        let obs = self.observe_latent(&step_key, &frame);
        let out = controller.step(frame, baseline)?;
        Ok((out, obs))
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

/// One synchronized frame along a trajectory recorded on a real robot and replayed in simulation.
#[derive(Debug, Clone, PartialEq)]
pub struct PairedTrajectoryFrame {
    pub timestamp_s: f64,
    /// Shared ground-truth robot speed at this trajectory timestamp (m/s).
    pub sensor_speed_mps: f64,
    /// Video speed-head prediction (`speed_head_mps`).
    pub speed_head_mps: f64,
    pub risk_logit: f64,
    pub collision_risk: f64,
    pub selected_mode: usize,
    /// Selected-mode longitudinal acceleration from `trajectory_controls[best_mode]` (m/s^2).
    pub control_accel_mps2: f64,
    /// Selected-mode path curvature from `trajectory_controls[best_mode]` (1/m).
    pub control_kappa_inv_m: f64,
    /// Internal world-model representation at `layer` (e.g. `pool` or transformer block).
    pub latent: Vec<f64>,
}

/// Paired real-vs-sim trajectory replay audit receipt comparing BADAS internal representations,
/// video speed-head bias, selected `trajectory_controls` `(a, kappa)`, and risk predictions.
#[derive(Debug, Clone, PartialEq)]
pub struct PairedReplayAuditReport {
    pub schema: String,
    pub model_weight_id: String,
    pub layer: String,
    pub scene_family: String,
    pub num_frames: usize,
    pub bandwidth_h: f64,
    pub mean_latent_cosine: f64,
    pub mean_latent_l2: f64,
    pub mmd2_unbiased: f64,
    pub c2st_raw_accuracy: f64,
    pub c2st_effect_size: f64,
    pub real_speed_head_mae_mps: f64,
    pub sim_speed_head_mae_mps: f64,
    pub speed_head_bias_sim_minus_real_mps: f64,
    pub accel_mae_mps2: f64,
    pub kappa_mae_inv_m: f64,
    pub mode_agreement_rate: f64,
    pub risk_logit_spearman: f64,
    pub risk_prob_mae: f64,
    pub risk_brier_sim_vs_real: f64,
    pub receipt_digest: String,
}

fn cosine_similarity_vec(a: &[f64], b: &[f64]) -> f64 {
    let scale_a = a.iter().fold(0.0_f64, |acc, &v| acc.max(v.abs()));
    let scale_b = b.iter().fold(0.0_f64, |acc, &v| acc.max(v.abs()));
    if scale_a <= 1e-300 && scale_b <= 1e-300 {
        return 1.0;
    }
    if scale_a <= 1e-300 || scale_b <= 1e-300 {
        return 0.0;
    }
    let mut dot = 0.0;
    let mut na = 0.0;
    let mut nb = 0.0;
    for (&x, &y) in a.iter().zip(b.iter()) {
        let sx = x / scale_a;
        let sy = y / scale_b;
        dot += sx * sy;
        na += sx * sx;
        nb += sy * sy;
    }
    let denom = (na * nb).sqrt();
    if !denom.is_finite() || denom <= 1e-18 {
        0.0
    } else {
        (dot / denom).clamp(-1.0, 1.0)
    }
}

/// Compare BADAS predictions and internal representations across a real-robot recording and a
/// matched simulation replay of the exact same trajectory (`UWM-09` paired replay protocol).
pub fn compare_paired_trajectory_replay(
    model_weight_id: &str,
    layer: &str,
    scene_family: &str,
    real_frames: &[PairedTrajectoryFrame],
    sim_frames: &[PairedTrajectoryFrame],
    bandwidth_h_override: Option<f64>,
) -> Result<PairedReplayAuditReport, WorldModelError> {
    if model_weight_id.is_empty() || layer.is_empty() || scene_family.is_empty() {
        return Err(WorldModelError::ProbeInput {
            detail: "model_weight_id, layer, and scene_family must be non-empty".to_owned(),
        });
    }
    let n = real_frames.len();
    if n < 4 || sim_frames.len() != n {
        return Err(WorldModelError::ProbeInput {
            detail: "paired trajectory replay requires matching real/sim slices of length >= 4"
                .to_owned(),
        });
    }
    let dim = real_frames[0].latent.len();
    if dim == 0 {
        return Err(WorldModelError::ProbeInput {
            detail: "paired trajectory replay latents must be non-empty".to_owned(),
        });
    }

    let mut real_latents = Vec::with_capacity(n);
    let mut sim_latents = Vec::with_capacity(n);
    let mut real_logits = Vec::with_capacity(n);
    let mut sim_logits = Vec::with_capacity(n);

    let mut cos_sum = 0.0;
    let mut l2_sum = 0.0;
    let mut real_speed_err = 0.0;
    let mut sim_speed_err = 0.0;
    let mut speed_bias = 0.0;
    let mut accel_err = 0.0;
    let mut kappa_err = 0.0;
    let mut mode_matches = 0usize;
    let mut risk_mae_sum = 0.0;
    let mut risk_mse_sum = 0.0;

    for (idx, (r, s)) in real_frames.iter().zip(sim_frames.iter()).enumerate() {
        let scalars_ok = [
            r.timestamp_s,
            r.sensor_speed_mps,
            r.speed_head_mps,
            r.risk_logit,
            r.collision_risk,
            r.control_accel_mps2,
            r.control_kappa_inv_m,
            s.timestamp_s,
            s.sensor_speed_mps,
            s.speed_head_mps,
            s.risk_logit,
            s.collision_risk,
            s.control_accel_mps2,
            s.control_kappa_inv_m,
        ]
        .iter()
        .all(|v| v.is_finite());
        if !scalars_ok
            || r.sensor_speed_mps < 0.0
            || s.sensor_speed_mps < 0.0
            || !(0.0..=1.0).contains(&r.collision_risk)
            || !(0.0..=1.0).contains(&s.collision_risk)
        {
            return Err(WorldModelError::ProbeInput {
                detail: format!("invalid scalar field at paired replay frame {idx}"),
            });
        }
        if (r.timestamp_s - s.timestamp_s).abs() > 0.05
            || (r.sensor_speed_mps - s.sensor_speed_mps).abs() > 0.05
        {
            return Err(WorldModelError::ProbeInput {
                detail: format!(
                    "desynchronized real/sim trajectory at frame {idx}: dt={:.4}s dv={:.4}m/s",
                    (r.timestamp_s - s.timestamp_s).abs(),
                    (r.sensor_speed_mps - s.sensor_speed_mps).abs()
                ),
            });
        }
        if r.latent.len() != dim
            || s.latent.len() != dim
            || r.latent.iter().any(|v| !v.is_finite())
            || s.latent.iter().any(|v| !v.is_finite())
        {
            return Err(WorldModelError::ProbeInput {
                detail: format!("invalid or mismatched latent vector at paired replay frame {idx}"),
            });
        }

        let d2 = sq_dist(&r.latent, &s.latent);
        if !d2.is_finite() {
            return Err(WorldModelError::ProbeInput {
                detail: "paired latent distance overflowed finite range".to_owned(),
            });
        }
        cos_sum += cosine_similarity_vec(&r.latent, &s.latent);
        l2_sum += d2.sqrt();
        real_speed_err += (r.speed_head_mps - r.sensor_speed_mps).abs();
        sim_speed_err += (s.speed_head_mps - s.sensor_speed_mps).abs();
        speed_bias += s.speed_head_mps - r.speed_head_mps;
        accel_err += (s.control_accel_mps2 - r.control_accel_mps2).abs();
        kappa_err += (s.control_kappa_inv_m - r.control_kappa_inv_m).abs();
        if s.selected_mode == r.selected_mode {
            mode_matches += 1;
        }
        let dr = s.collision_risk - r.collision_risk;
        risk_mae_sum += dr.abs();
        risk_mse_sum += dr * dr;

        real_latents.push(r.latent.clone());
        sim_latents.push(s.latent.clone());
        real_logits.push(r.risk_logit);
        sim_logits.push(s.risk_logit);
    }

    let h = match bandwidth_h_override {
        Some(v) => v,
        None => median_heuristic_bandwidth(&real_latents)?,
    };
    let mmd2_unbiased = unbiased_gaussian_mmd2(&real_latents, &sim_latents, h)?;
    let (c2st_raw_accuracy, c2st_effect_size) = logistic_c2st(&real_latents, &sim_latents, 0.1)?;
    let risk_logit_spearman = if real_logits
        .iter()
        .zip(&sim_logits)
        .all(|(a, b)| (a - b).abs() <= 1e-12)
        && real_logits.windows(2).all(|w| (w[0] - w[1]).abs() <= 1e-12)
    {
        1.0
    } else {
        spearman_rank_correlation(&real_logits, &sim_logits)?
    };

    let nf = n as f64;
    let mean_latent_cosine = cos_sum / nf;
    let mean_latent_l2 = l2_sum / nf;
    let real_speed_head_mae_mps = real_speed_err / nf;
    let sim_speed_head_mae_mps = sim_speed_err / nf;
    let speed_head_bias_sim_minus_real_mps = speed_bias / nf;
    let accel_mae_mps2 = accel_err / nf;
    let kappa_mae_inv_m = kappa_err / nf;
    let mode_agreement_rate = mode_matches as f64 / nf;
    let risk_prob_mae = risk_mae_sum / nf;
    let risk_brier_sim_vs_real = risk_mse_sum / nf;
    if ![
        mean_latent_cosine,
        mean_latent_l2,
        mmd2_unbiased,
        c2st_raw_accuracy,
        c2st_effect_size,
        real_speed_head_mae_mps,
        sim_speed_head_mae_mps,
        speed_head_bias_sim_minus_real_mps,
        accel_mae_mps2,
        kappa_mae_inv_m,
        mode_agreement_rate,
        risk_logit_spearman,
        risk_prob_mae,
        risk_brier_sim_vs_real,
    ]
    .iter()
    .all(|v| v.is_finite())
    {
        return Err(WorldModelError::ProbeInput {
            detail: "paired trajectory replay metrics overflowed finite range".to_owned(),
        });
    }

    let preimage = format!(
        "{PAIRED_REPLAY_SCHEMA}|{model_weight_id}|{layer}|{scene_family}|{n}|{h:.9}|{mean_latent_cosine:.9}|{mmd2_unbiased:.9}|{c2st_effect_size:.9}|{accel_mae_mps2:.9}|{kappa_mae_inv_m:.9}|{risk_logit_spearman:.9}"
    );
    let receipt_digest = domain_hash_hex(PAIRED_REPLAY_SCHEMA, preimage.as_bytes());

    Ok(PairedReplayAuditReport {
        schema: PAIRED_REPLAY_SCHEMA.to_owned(),
        model_weight_id: model_weight_id.to_owned(),
        layer: layer.to_owned(),
        scene_family: scene_family.to_owned(),
        num_frames: n,
        bandwidth_h: h,
        mean_latent_cosine,
        mean_latent_l2,
        mmd2_unbiased,
        c2st_raw_accuracy,
        c2st_effect_size,
        real_speed_head_mae_mps,
        sim_speed_head_mae_mps,
        speed_head_bias_sim_minus_real_mps,
        accel_mae_mps2,
        kappa_mae_inv_m,
        mode_agreement_rate,
        risk_logit_spearman,
        risk_prob_mae,
        risk_brier_sim_vs_real,
        receipt_digest,
    })
}

/// One candidate checkpoint evaluated on both simulation replay and real-robot replay.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelTransferCandidate {
    pub model_id: String,
    /// Higher-is-better score measured in simulation closed-loop / replay evaluation.
    pub sim_score: f64,
    /// Higher-is-better score measured on the matched real-robot evaluation.
    pub real_score: f64,
}

/// Audit receipt verifying whether model improvements measured in simulation rank-transfer
/// to real-robot performance (Spearman rho, Kendall tau-b, top-1 real regret, baseline gain).
#[derive(Debug, Clone, PartialEq)]
pub struct SimToRealTransferReport {
    pub schema: String,
    pub benchmark_name: String,
    pub num_models: usize,
    pub spearman_rho: f64,
    pub kendall_tau: f64,
    pub sim_best_model_id: String,
    pub real_best_model_id: String,
    pub sim_best_real_regret: f64,
    pub baseline_to_sim_best_real_gain: Option<f64>,
    pub transfer_validated: bool,
    pub receipt_digest: String,
}

/// Exact Kendall's tau-b rank correlation coefficient (tie-adjusted).
pub fn kendall_tau_b(x: &[f64], y: &[f64]) -> Result<f64, WorldModelError> {
    let n = x.len();
    if n < 2 || y.len() != n {
        return Err(WorldModelError::ProbeInput {
            detail: "Kendall tau-b requires >= 2 paired values".to_owned(),
        });
    }
    if x.iter().any(|v| !v.is_finite()) || y.iter().any(|v| !v.is_finite()) {
        return Err(WorldModelError::ProbeInput {
            detail: "Kendall tau-b inputs must be finite".to_owned(),
        });
    }
    let mut concordant = 0_i64;
    let mut discordant = 0_i64;
    let mut ties_x = 0_i64;
    let mut ties_y = 0_i64;
    for i in 0..n {
        for j in (i + 1)..n {
            let dx = x[i] - x[j];
            let dy = y[i] - y[j];
            let tx = dx.abs() <= 1e-12;
            let ty = dy.abs() <= 1e-12;
            match (tx, ty) {
                (true, true) => {}
                (true, false) => ties_x += 1,
                (false, true) => ties_y += 1,
                (false, false) => {
                    if (dx > 0.0) == (dy > 0.0) {
                        concordant += 1;
                    } else {
                        discordant += 1;
                    }
                }
            }
        }
    }
    // Symmetric Kendall tau-b denominator: (n_0 - n_2) * (n_0 - n_1) = (C + D + T_x) * (C + D + T_y).
    let n_x = (concordant + discordant + ties_x) as f64;
    let n_y = (concordant + discordant + ties_y) as f64;
    let denom = (n_x * n_y).sqrt();
    if denom <= 1e-15 {
        Ok(0.0)
    } else {
        Ok(((concordant - discordant) as f64 / denom).clamp(-1.0, 1.0))
    }
}

/// Evaluate whether improvements measured across candidate checkpoints in simulation actually
/// translate to better real-robot performance.
pub fn evaluate_sim_to_real_transfer(
    benchmark_name: &str,
    candidates: &[ModelTransferCandidate],
    baseline_model_id: Option<&str>,
    max_top1_regret: f64,
) -> Result<SimToRealTransferReport, WorldModelError> {
    if benchmark_name.is_empty() {
        return Err(WorldModelError::ProbeInput {
            detail: "benchmark_name must be non-empty".to_owned(),
        });
    }
    if candidates.len() < 3 {
        return Err(WorldModelError::ProbeInput {
            detail: "sim-to-real transfer audit requires >= 3 candidate models".to_owned(),
        });
    }
    if !max_top1_regret.is_finite() || max_top1_regret < 0.0 {
        return Err(WorldModelError::ProbeInput {
            detail: "max_top1_regret must be finite and >= 0".to_owned(),
        });
    }
    let mut seen_ids = std::collections::BTreeSet::new();
    for c in candidates {
        if c.model_id.is_empty()
            || !seen_ids.insert(c.model_id.as_str())
            || !c.sim_score.is_finite()
            || !c.real_score.is_finite()
        {
            return Err(WorldModelError::ProbeInput {
                detail: "candidates must have unique non-empty model_ids and finite scores"
                    .to_owned(),
            });
        }
    }
    let sim_scores: Vec<f64> = candidates.iter().map(|c| c.sim_score).collect();
    let real_scores: Vec<f64> = candidates.iter().map(|c| c.real_score).collect();
    let spearman_rho = spearman_rank_correlation(&sim_scores, &real_scores)?;
    let kendall_tau = kendall_tau_b(&sim_scores, &real_scores)?;

    let sim_best = candidates
        .iter()
        .max_by(|a, b| {
            a.sim_score
                .total_cmp(&b.sim_score)
                .then_with(|| b.model_id.cmp(&a.model_id))
        })
        .expect("len >= 3");
    let real_best = candidates
        .iter()
        .max_by(|a, b| {
            a.real_score
                .total_cmp(&b.real_score)
                .then_with(|| b.model_id.cmp(&a.model_id))
        })
        .expect("len >= 3");
    let sim_best_real_regret = (real_best.real_score - sim_best.real_score).max(0.0);
    if !sim_best_real_regret.is_finite() {
        return Err(WorldModelError::ProbeInput {
            detail: "sim_best_real_regret overflowed finite range".to_owned(),
        });
    }

    let baseline_to_sim_best_real_gain = match baseline_model_id {
        None => None,
        Some(base_id) => {
            let base = candidates
                .iter()
                .find(|c| c.model_id == base_id)
                .ok_or_else(|| WorldModelError::ProbeInput {
                    detail: format!("baseline model `{base_id}` not found in candidates"),
                })?;
            let gain = sim_best.real_score - base.real_score;
            if !gain.is_finite() {
                return Err(WorldModelError::ProbeInput {
                    detail: "baseline_to_sim_best_real_gain overflowed finite range".to_owned(),
                });
            }
            Some(gain)
        }
    };

    let transfer_validated = spearman_rho >= 0.7
        && kendall_tau >= 0.5
        && sim_best_real_regret <= max_top1_regret
        && baseline_to_sim_best_real_gain.is_none_or(|g| g >= 0.0);

    let preimage = format!(
        "{SIM_TO_REAL_TRANSFER_SCHEMA}|{benchmark_name}|{}|{spearman_rho:.9}|{kendall_tau:.9}|{}|{}|{sim_best_real_regret:.9}|{transfer_validated}",
        candidates.len(),
        sim_best.model_id,
        real_best.model_id
    );
    let receipt_digest = domain_hash_hex(SIM_TO_REAL_TRANSFER_SCHEMA, preimage.as_bytes());

    Ok(SimToRealTransferReport {
        schema: SIM_TO_REAL_TRANSFER_SCHEMA.to_owned(),
        benchmark_name: benchmark_name.to_owned(),
        num_models: candidates.len(),
        spearman_rho,
        kendall_tau,
        sim_best_model_id: sim_best.model_id.clone(),
        real_best_model_id: real_best.model_id.clone(),
        sim_best_real_regret,
        baseline_to_sim_best_real_gain,
        transfer_validated,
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

    #[test]
    fn paired_trajectory_replay_detects_identical_vs_shifted_sim_and_desync() {
        let real: Vec<PairedTrajectoryFrame> = (0..12)
            .map(|i| {
                let t = i as f64 * 0.125;
                let v = 0.5 + 0.05 * i as f64;
                PairedTrajectoryFrame {
                    timestamp_s: t,
                    sensor_speed_mps: v,
                    speed_head_mps: v + 0.04,
                    risk_logit: -2.0 + 0.25 * i as f64,
                    collision_risk: 1.0 / (1.0 + (2.0 - 0.25 * i as f64).exp()),
                    selected_mode: i % 3,
                    control_accel_mps2: -0.2 + 0.05 * i as f64,
                    control_kappa_inv_m: 0.1 * (i as f64 - 5.0),
                    latent: vec![1.0 + 0.1 * i as f64, -0.5 + 0.05 * i as f64, 0.2, 0.8],
                }
            })
            .collect();

        // 1. Identical replay -> exact cosine=1, L2=0, control MAE=0, mode agreement=1, Spearman=1.
        let same = compare_paired_trajectory_replay(
            "badas3-3.10.0",
            "pool",
            "commissary_kitchen",
            &real,
            &real,
            Some(1.0),
        )
        .expect("identical replay");
        assert!((same.mean_latent_cosine - 1.0).abs() < 1e-12);
        assert!(same.mean_latent_l2.abs() < 1e-12);
        assert!(same.accel_mae_mps2.abs() < 1e-12);
        assert!(same.kappa_mae_inv_m.abs() < 1e-12);
        assert!((same.mode_agreement_rate - 1.0).abs() < 1e-12);
        assert!((same.risk_logit_spearman - 1.0).abs() < 1e-12);
        assert!(same.speed_head_bias_sim_minus_real_mps.abs() < 1e-12);

        // 2. Domain-shifted simulation replay: shifted latents, +0.40 m/s speed-head bias,
        //    control mismatch, and altered selected modes.
        let shifted: Vec<PairedTrajectoryFrame> = real
            .iter()
            .enumerate()
            .map(|(i, f)| PairedTrajectoryFrame {
                timestamp_s: f.timestamp_s,
                sensor_speed_mps: f.sensor_speed_mps,
                speed_head_mps: f.speed_head_mps + 0.40,
                risk_logit: f.risk_logit - 0.5,
                collision_risk: (f.collision_risk * 0.7).clamp(0.0, 1.0),
                selected_mode: if i % 2 == 0 {
                    f.selected_mode
                } else {
                    (f.selected_mode + 1) % 6
                },
                control_accel_mps2: f.control_accel_mps2 + 0.30,
                control_kappa_inv_m: f.control_kappa_inv_m - 0.15,
                latent: vec![
                    f.latent[0] + 4.0,
                    f.latent[1] - 3.0,
                    f.latent[2] + 2.0,
                    f.latent[3],
                ],
            })
            .collect();
        let drift = compare_paired_trajectory_replay(
            "badas3-3.10.0",
            "pool",
            "commissary_kitchen",
            &real,
            &shifted,
            Some(1.0),
        )
        .expect("shifted replay");
        assert!(drift.mean_latent_l2 > 5.0);
        assert!(drift.mmd2_unbiased > 0.5);
        assert!(drift.c2st_effect_size > 0.7);
        assert!((drift.speed_head_bias_sim_minus_real_mps - 0.40).abs() < 1e-12);
        assert!((drift.accel_mae_mps2 - 0.30).abs() < 1e-12);
        assert!((drift.kappa_mae_inv_m - 0.15).abs() < 1e-12);
        assert!((drift.mode_agreement_rate - 0.5).abs() < 1e-12);

        // 3. Desynchronized trajectory (timestamp offset 0.5 s) must refuse cleanly.
        let mut bad_time = real.clone();
        bad_time[3].timestamp_s += 0.5;
        assert!(
            compare_paired_trajectory_replay(
                "badas3-3.10.0",
                "pool",
                "commissary_kitchen",
                &real,
                &bad_time,
                Some(1.0),
            )
            .is_err()
        );
    }

    #[test]
    fn sim_to_real_transfer_validates_monotone_gains_and_rejects_sim_overfit() {
        let good = vec![
            ModelTransferCandidate {
                model_id: "badas3-pretrained".to_owned(),
                sim_score: 0.62,
                real_score: 0.58,
            },
            ModelTransferCandidate {
                model_id: "badas3-ft-10k-sim".to_owned(),
                sim_score: 0.74,
                real_score: 0.70,
            },
            ModelTransferCandidate {
                model_id: "badas3-ft-50k-se2".to_owned(),
                sim_score: 0.85,
                real_score: 0.81,
            },
            ModelTransferCandidate {
                model_id: "badas3-ft-100k-cf-se2".to_owned(),
                sim_score: 0.91,
                real_score: 0.88,
            },
        ];
        let pass = evaluate_sim_to_real_transfer(
            "kitchen-replay-v1",
            &good,
            Some("badas3-pretrained"),
            0.03,
        )
        .expect("good transfer");
        assert!((pass.spearman_rho - 1.0).abs() < 1e-12);
        assert!((pass.kendall_tau - 1.0).abs() < 1e-12);
        assert_eq!(pass.sim_best_model_id, "badas3-ft-100k-cf-se2");
        assert_eq!(pass.real_best_model_id, "badas3-ft-100k-cf-se2");
        assert!(pass.sim_best_real_regret.abs() < 1e-12);
        assert!((pass.baseline_to_sim_best_real_gain.unwrap() - 0.30).abs() < 1e-12);
        assert!(pass.transfer_validated);

        // Overfit to synthetic textures: sim score rises while real score collapses!
        let overfit = vec![
            ModelTransferCandidate {
                model_id: "badas3-pretrained".to_owned(),
                sim_score: 0.60,
                real_score: 0.75,
            },
            ModelTransferCandidate {
                model_id: "sim-overfit-1".to_owned(),
                sim_score: 0.82,
                real_score: 0.62,
            },
            ModelTransferCandidate {
                model_id: "sim-overfit-2".to_owned(),
                sim_score: 0.96,
                real_score: 0.45,
            },
        ];
        let fail = evaluate_sim_to_real_transfer(
            "kitchen-replay-v1",
            &overfit,
            Some("badas3-pretrained"),
            0.03,
        )
        .expect("overfit transfer");
        assert!(fail.spearman_rho < 0.0);
        assert!(fail.kendall_tau < 0.0);
        assert!(fail.baseline_to_sim_best_real_gain.unwrap() < 0.0);
        assert!(!fail.transfer_validated);

        // Exact Kendall tau-b known answers:
        // 1. One adjacent swap of 4 items: 6 pairs (5 concordant, 1 discordant) => 4/6 = 2/3.
        let tau_swap = kendall_tau_b(&[1.0, 2.0, 3.0, 4.0], &[1.0, 3.0, 2.0, 4.0]).unwrap();
        assert!((tau_swap - (2.0 / 3.0)).abs() < 1e-12, "tau={tau_swap}");
        // 2. With a tie in x: pairs=(0,1):tie_x, (0,2):C, (0,3):C, (1,2):C, (1,3):C, (2,3):D
        //    C=4, D=1, T_x=1, T_y=0 -> (4 - 1) / sqrt(6 * 5) = 3 / sqrt(30).
        let tau_tie = kendall_tau_b(&[1.0, 1.0, 2.0, 3.0], &[1.0, 2.0, 4.0, 3.0]).unwrap();
        assert!(
            (tau_tie - 3.0 / 30.0_f64.sqrt()).abs() < 1e-12,
            "tau_tie={tau_tie}"
        );
        // 3. Cosine similarity stays exact (no overflow/NaN) even at 1e200 and 1e-200 scale.
        assert!((cosine_similarity_vec(&[1e200, 1e200], &[1e200, 1e200]) - 1.0).abs() < 1e-12);
        assert!((cosine_similarity_vec(&[1e-200, 0.0], &[0.0, 1e-200])).abs() < 1e-12);
    }

    #[test]
    fn shadow_trust_observer_preserves_bit_identical_controller_actuation_and_detects_shift() {
        use crate::backend::FrameWindowSpec;
        use crate::controller::{ShieldLimits, WorldModelController};
        use frob_weights::xray::{Activation, DenseLayer};

        // Build deterministic 32-sample in-support reference latents (dim = 4).
        let mut ref_latents = Vec::with_capacity(32);
        for i in 0..32usize {
            let a = (i as f64) * 0.13;
            ref_latents.push(vec![
                0.2 * a.sin(),
                0.2 * a.cos(),
                0.15 * (2.0 * a).sin(),
                0.15 * (2.0 * a).cos(),
            ]);
        }
        let mut shadow = ShadowTrustObserver::fit(&ref_latents, 0.15, 0.05).unwrap();

        let mk_ctrl = || {
            let head = DenseLayer {
                name: "shadow_test_head".to_owned(),
                weight: Matrix::from_vec(3, 4, vec![0.05; 12]).unwrap(),
                bias: vec![0.0, 0.0, 0.0],
                activation: Activation::Linear,
            };
            WorldModelController::new(
                "wm-shadow-test".to_owned(),
                "w:0000000000000000000000000000000000000000000000000000000000000001".to_owned(),
                FrameWindowSpec::nexar_default(),
                1,
                head,
                ShieldLimits::default(),
            )
            .unwrap()
        };
        let mut ctrl_plain = mk_ctrl();
        let mut ctrl_shadow = mk_ctrl();
        let baseline = VehicleActionCmd {
            steer_rad: 0.02,
            throttle: 0.3,
            brake: 0.0,
        };

        // 1. Nominal steps: bit-identical controller output and ShadowTrustAction::TrustPolicy.
        for t in 0..16usize {
            let frame = ref_latents[t % ref_latents.len()].clone();
            let plain_out = ctrl_plain.step(frame.clone(), baseline).unwrap();
            let (shadow_out, obs) = shadow
                .observe_controller_step(&mut ctrl_shadow, frame, baseline)
                .unwrap();
            assert_eq!(
                plain_out.command.steer_rad.to_bits(),
                shadow_out.command.steer_rad.to_bits()
            );
            assert_eq!(
                plain_out.command.throttle.to_bits(),
                shadow_out.command.throttle.to_bits()
            );
            assert_eq!(
                plain_out.command.brake.to_bits(),
                shadow_out.command.brake.to_bits()
            );
            assert_eq!(plain_out.shield_intervened, shadow_out.shield_intervened);
            assert_eq!(obs.shadow_action, ShadowTrustAction::TrustPolicy);
            let json = obs.to_canonical_json().unwrap();
            let s = std::str::from_utf8(json.as_bytes()).unwrap();
            assert!(s.contains("\"execution_authorized\":false"));
            assert!(s.contains("\"reality_scope\":\"no-claim\""));
        }

        // 2. Inject sustained domain shift: controller actuation remains bit-identical to plain,
        //    while shadow observer escalates cleanly to FallbackSafeStop.
        let mut escalated = false;
        for t in 0..25usize {
            let shifted = vec![4.0 + 0.05 * (t as f64), -3.5, 2.8, -2.5];
            let plain_out = ctrl_plain.step(shifted.clone(), baseline).unwrap();
            let (shadow_out, obs) = shadow
                .observe_controller_step(&mut ctrl_shadow, shifted, baseline)
                .unwrap();
            assert_eq!(
                plain_out.command.steer_rad.to_bits(),
                shadow_out.command.steer_rad.to_bits()
            );
            assert_eq!(
                plain_out.command.throttle.to_bits(),
                shadow_out.command.throttle.to_bits()
            );
            assert_eq!(
                plain_out.command.brake.to_bits(),
                shadow_out.command.brake.to_bits()
            );
            if obs.shadow_action == ShadowTrustAction::FallbackSafeStop {
                escalated = true;
            }
        }
        assert!(
            escalated,
            "shadow observer must escalate on sustained domain shift"
        );
        let summary = shadow.summary();
        assert_eq!(summary.steps, 41);
        assert!(summary.first_shadow_escalation_step.is_some());
    }
}
