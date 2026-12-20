//! Algebraic preservation projectors (`UWSP-02`):
//! 1. Incremental Protected-Anchor Bank (`AnchorBank`) + Tikhonov Soft Null-Space Projector `P_lambda`
//!    with empirical leakage gate (`FROB-REF-505`).
//! 2. Dual Symmetry Projector: exact finite-group Reynolds averaging (`C2`, `C2xC2`),
//!    empirical mirror-paired Procrustes intertwiner `R_flip` (`FROB-REF-509`), and
//!    exact output-level paired Reynolds projection (`OutputReynolds`).

use std::sync::OnceLock;

use frob_core::id::{Blake3, BlobHasher};

use crate::WeightsError;
use crate::linalg::{
    Matrix, cholesky_lower, cholesky_solve_multi, jacobi_symmetric_eigen, thin_svd,
};

pub mod ackermann;
mod mirror;
pub use mirror::{MirrorFit, MirrorPairs, check_mirror_count, fit_mirror_intertwiner};

fn hash_scalar(hasher: &mut BlobHasher, value: f64) {
    // +0 and -0 are the same activation. Nonfinite inputs are refused at append.
    let canonical = if value == 0.0 { 0.0 } else { value };
    hasher.update(&canonical.to_le_bytes());
}

/// Incremental protected-anchor covariance accumulator (`C_0 = (1/N) sum z_j z_j^T`).
///
/// Appending every promoted patch's repaired MCW activations prevents later surgical
/// patches from overwriting earlier fixes (incremental anchor monotonicity).
#[derive(Debug)]
pub struct AnchorBank {
    pub dim: usize,
    pub sample_count: usize,
    /// Only projection and the legacy fingerprint need the dense second moment.
    gram_sum: OnceLock<Matrix>,
    /// Retained anchor vectors for empirical leakage checking (`FROB-REF-505`).
    samples: Vec<Vec<f64>>,
    /// Names of anchor batches accumulated so far.
    pub batch_labels: Vec<String>,
    /// Row counts in append order, including empty batches and repeated labels.
    batch_lengths: Vec<usize>,
}

// The cache is derived from the ordered rows. Observing covariance must neither
// change equality nor make a subsequent snapshot copy a quadratic allocation.
impl PartialEq for AnchorBank {
    fn eq(&self, other: &Self) -> bool {
        self.dim == other.dim
            && self.sample_count == other.sample_count
            && self.batch_labels == other.batch_labels
            && self.batch_lengths == other.batch_lengths
            && self.samples == other.samples
    }
}

impl Clone for AnchorBank {
    fn clone(&self) -> Self {
        Self {
            dim: self.dim,
            sample_count: self.sample_count,
            gram_sum: OnceLock::new(),
            samples: self.samples.clone(),
            batch_labels: self.batch_labels.clone(),
            batch_lengths: self.batch_lengths.clone(),
        }
    }
}

impl AnchorBank {
    pub fn new(dim: usize) -> Self {
        Self {
            dim,
            sample_count: 0,
            gram_sum: OnceLock::new(),
            samples: Vec::new(),
            batch_labels: Vec::new(),
            batch_lengths: Vec::new(),
        }
    }

    // Replay in append order so lazy and incremental construction use exactly
    // the same floating-point operations, including the legacy fingerprint.
    fn accumulate(gram: &mut Matrix, rows: &[Vec<f64>]) {
        for z in rows {
            for (i, &zi) in z.iter().enumerate() {
                for (j, &zj) in z.iter().enumerate() {
                    let prev = gram.get(i, j);
                    gram.set(i, j, prev + zi * zj);
                }
            }
        }
    }

    fn gram_sum(&self) -> &Matrix {
        self.gram_sum.get_or_init(|| {
            let mut gram = Matrix::zeros(self.dim, self.dim);
            Self::accumulate(&mut gram, &self.samples);
            gram
        })
    }

    /// Append a batch of anchor activation vectors (`N x dim`) to the protected bank.
    ///
    /// Atomic on error: validates every vector in `batch` before mutating the bank.
    pub fn push_batch(&mut self, label: &str, batch: &[Vec<f64>]) -> Result<(), WeightsError> {
        for z in batch {
            if z.len() != self.dim {
                return Err(WeightsError::ShapeMismatch {
                    context: format!("AnchorBank::push_batch({label})"),
                    expected: vec![self.dim],
                    observed: vec![z.len()],
                });
            }
            if z.iter().any(|x| !x.is_finite()) {
                return Err(WeightsError::NonFinite {
                    context: format!("AnchorBank::push_batch({label})"),
                });
            }
        }
        if let Some(gram) = self.gram_sum.get_mut() {
            Self::accumulate(gram, batch);
        }
        self.samples.extend_from_slice(batch);
        self.sample_count += batch.len();
        self.batch_labels.push(label.to_owned());
        self.batch_lengths.push(batch.len());
        Ok(())
    }

    #[must_use]
    pub fn samples(&self) -> &[Vec<f64>] {
        &self.samples
    }

    /// Sample count of each accumulated batch in append order (including empty batches).
    #[must_use]
    pub fn batch_lengths(&self) -> &[usize] {
        &self.batch_lengths
    }

    /// Ordered `(label, rows)` view over every accumulated batch in append order.
    #[must_use]
    pub fn batches(&self) -> Vec<(&str, &[Vec<f64>])> {
        let mut out = Vec::with_capacity(self.batch_labels.len());
        let mut offset = 0usize;
        for (label, &len) in self.batch_labels.iter().zip(self.batch_lengths.iter()) {
            let end = offset.saturating_add(len).min(self.samples.len());
            out.push((label.as_str(), &self.samples[offset..end]));
            offset = end;
        }
        out
    }

    /// Mean second-moment matrix `C_0 = (1/N) sum z_j z_j^T`.
    pub fn covariance(&self) -> Result<Matrix, WeightsError> {
        if self.sample_count == 0 {
            return Ok(Matrix::zeros(self.dim, self.dim));
        }
        Ok(self.gram_sum().scale(1.0 / (self.sample_count as f64)))
    }

    fn hash_header(&self, hasher: &mut BlobHasher) {
        hasher.update(&(self.dim as u64).to_le_bytes());
        hasher.update(&(self.sample_count as u64).to_le_bytes());
    }

    fn hash_labels(&self, hasher: &mut BlobHasher) {
        for label in &self.batch_labels {
            hasher.update(&(label.len() as u64).to_le_bytes());
            hasher.update(label.as_bytes());
        }
    }

    /// Reproduce the v1 summary for historical records. This identifies a Gram
    /// accumulator and labels only. It cannot attest to empirical leakage.
    #[must_use]
    pub fn legacy_covariance_digest_hex(&self) -> String {
        let mut hasher = BlobHasher::new();
        hasher.update(b"frob.anchor_bank/1\0");
        self.hash_header(&mut hasher);
        self.hash_labels(&mut hasher);
        for &value in &self.gram_sum().data {
            hash_scalar(&mut hasher, value);
        }
        hasher.finalize().to_hex()
    }

    /// Identity of the exact ordered inputs to empirical checks. After the domain
    /// and NUL come dimension, row count, counted length-prefixed UTF-8 labels,
    /// counted batch lengths, and row-major f64 samples. All counts and byte
    /// lengths are u64. All numbers are little-endian. Hashing streams directly
    /// from the bank, without a second sample matrix or dense Gram allocation.
    #[must_use]
    pub fn digest_hex(&self) -> String {
        self.sample_digest().to_hex()
    }

    pub(crate) fn sample_digest(&self) -> Blake3 {
        let mut hasher = BlobHasher::new();
        hasher.update(b"frob.anchor_bank/2\0");
        self.hash_header(&mut hasher);
        hasher.update(&(self.batch_labels.len() as u64).to_le_bytes());
        self.hash_labels(&mut hasher);
        hasher.update(&(self.batch_lengths.len() as u64).to_le_bytes());
        for &length in &self.batch_lengths {
            hasher.update(&(length as u64).to_le_bytes());
        }
        for &value in self.samples.iter().flatten() {
            hash_scalar(&mut hasher, value);
        }
        hasher.finalize()
    }

    /// Verify a rebuilt bank against a recorded sample identity (never a v1 summary).
    pub fn verify_digest(&self, expected: &str) -> Result<(), WeightsError> {
        let observed = self.digest_hex();
        if observed != expected {
            return Err(WeightsError::DigestMismatch {
                context: "frob.anchor_bank/2".to_owned(),
                expected: expected.to_owned(),
                observed,
            });
        }
        Ok(())
    }

    /// Check empirical linear leakage `max_j ||delta_w z_j||_2 <= max_leakage` (`FROB-REF-505`).
    pub fn check_linear_leakage(
        &self,
        delta_w: &Matrix,
        max_leakage: f64,
    ) -> Result<f64, WeightsError> {
        if delta_w.data.iter().any(|x| !x.is_finite()) {
            return Err(WeightsError::NonFinite {
                context: "AnchorBank::check_linear_leakage delta_w".to_owned(),
            });
        }
        self.check_leakage(max_leakage, |z| delta_w.mul_vec(z))
    }

    /// Check the same ordered samples for linear edits and nonlinear residuals.
    pub(crate) fn check_leakage(
        &self,
        max_leakage: f64,
        mut effect: impl FnMut(&[f64]) -> Result<Vec<f64>, WeightsError>,
    ) -> Result<f64, WeightsError> {
        if !max_leakage.is_finite() || max_leakage < 0.0 {
            return Err(WeightsError::NonFinite {
                context: "AnchorBank::check_leakage max_leakage".to_owned(),
            });
        }
        let mut worst = 0.0_f64;
        for z in &self.samples {
            // Squaring a nonzero normal value can silently turn it into zero.
            let norm = effect(z)?.into_iter().fold(0.0_f64, f64::hypot);
            if !norm.is_finite() {
                return Err(WeightsError::NonFinite {
                    context: "AnchorBank::check_leakage leakage norm".to_owned(),
                });
            }
            if norm > worst {
                worst = norm;
            }
        }
        if worst > max_leakage {
            return Err(WeightsError::AnchorLeakageExceeded {
                observed: worst,
                required: max_leakage,
            });
        }
        Ok(worst)
    }
}

/// Tikhonov Soft Null-Space Projector `P_lambda = I - U diag(mu_i / (mu_i + lambda)) U^T`.
#[derive(Debug, Clone, PartialEq)]
pub struct TikhonovProjector {
    pub matrix: Matrix,
    pub eigenvalues: Vec<f64>,
    pub lambda: f64,
    pub spectral_floor: f64,
}

impl TikhonovProjector {
    /// Compute `P_lambda` from `AnchorBank` with damping `lambda >= 0.0`.
    ///
    /// When `lambda == 0.0`, reduces exactly to the hard orthogonal null-space projector
    /// `U_perp U_perp^T` (zeroing modes with `mu_i > hard_zero_tol`).
    pub fn from_anchor_bank(
        bank: &AnchorBank,
        lambda: f64,
        hard_zero_tol: f64,
    ) -> Result<Self, WeightsError> {
        let cov = bank.covariance()?;
        Self::from_covariance(&cov, lambda, hard_zero_tol)
    }

    /// Compute `P_lambda` directly from a symmetric covariance matrix `C_0`.
    pub fn from_covariance(
        cov: &Matrix,
        lambda: f64,
        hard_zero_tol: f64,
    ) -> Result<Self, WeightsError> {
        if !lambda.is_finite() || lambda < 0.0 || !hard_zero_tol.is_finite() || hard_zero_tol < 0.0
        {
            return Err(WeightsError::NonFinite {
                context: "TikhonovProjector lambda/hard_zero_tol".to_owned(),
            });
        }
        let eig = jacobi_symmetric_eigen(cov)?;
        let n = eig.values.len();
        let clamped: Vec<f64> = eig.values.iter().map(|&v| v.max(0.0)).collect();
        let spectral_floor = clamped.last().copied().unwrap_or(0.0);

        // P_lambda = U diag(w_i) U^T where w_i = lambda / (mu_i + lambda), or 1 if mu_i <= tol when lambda == 0.
        let mut p = Matrix::zeros(n, n);
        for k in 0..n {
            let mu = clamped[k];
            let weight = if lambda == 0.0 {
                if mu > hard_zero_tol { 0.0 } else { 1.0 }
            } else if (mu + lambda).is_finite() {
                lambda / (mu + lambda)
            } else if mu >= lambda {
                let r = lambda / mu;
                r / (1.0 + r)
            } else {
                1.0 / (1.0 + mu / lambda)
            };
            if weight == 0.0 {
                continue;
            }
            for i in 0..n {
                let uik = eig.vectors.get(i, k);
                for j in 0..n {
                    let prev = p.get(i, j);
                    p.set(i, j, prev + weight * uik * eig.vectors.get(j, k));
                }
            }
        }
        Ok(Self {
            matrix: p,
            eigenvalues: clamped,
            lambda,
            spectral_floor,
        })
    }

    /// Project a linear weight delta `delta_w (m x d)` as `delta_w_safe = delta_w * P_lambda`.
    pub fn project(&self, delta_w: &Matrix) -> Result<Matrix, WeightsError> {
        let projected = delta_w.matmul(&self.matrix)?;
        if projected.data.iter().any(|x| !x.is_finite()) {
            return Err(WeightsError::NonFinite {
                context: "TikhonovProjector::project projected delta".to_owned(),
            });
        }
        Ok(projected)
    }

    /// Project a linear weight delta `delta_w (m x d)` as `delta_w_safe = delta_w * P_lambda`,
    /// then check empirical linear leakage `max_j ||delta_w_safe z_j||_2 <= max_leakage` (`FROB-REF-505`).
    pub fn project_and_check(
        &self,
        delta_w: &Matrix,
        bank: &AnchorBank,
        max_leakage: f64,
    ) -> Result<(Matrix, f64), WeightsError> {
        let projected = self.project(delta_w)?;
        let worst = bank.check_linear_leakage(&projected, max_leakage)?;
        Ok((projected, worst))
    }
}

/// Default condition-number threshold above which [`DualWoodburyProjector`] switches from
/// direct dual Cholesky `L L^T = Z Z^T + N * lambda * I_N` to condition-preserving dual
/// thin SVD (without squaring the condition number or allocating `d x d`).
pub const DEFAULT_DUAL_WOODBURY_CONDITION_LIMIT: f64 = 1e10;

/// Backend chosen by [`DualWoodburyProjector`] based on `(N, d, lambda, kappa)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectorBackend {
    /// No anchor samples (`N == 0`): exact identity projection.
    EmptyIdentity,
    /// Exact dual Woodbury Cholesky `Delta W - ((Delta W Z^T)(Z Z^T + N lambda I)^{-1}) Z`
    /// (`O(N^2 d + N^3)` time, `O(N^2 + N d)` memory, zero `d x d` allocation).
    DualWoodburyCholesky,
    /// Exact dual thin SVD on `Z^T (d x N)` when `lambda == 0` or `kappa > limit` or
    /// Cholesky fails (`O(N^2 d)` per sweep, zero `d x d` allocation, preserves condition number).
    DualSvdFallback,
    /// Dense primal `d x d` Tikhonov eigendecomposition when `N >= d` (primal is smaller/equal).
    DensePrimalFallback,
}

#[derive(Debug, Clone, PartialEq)]
enum DualProjectorInner {
    EmptyIdentity,
    DualWoodburyCholesky { z: Matrix, chol_l: Matrix },
    DualSvd { vt: Matrix, alpha: Vec<f64> },
    DensePrimal(TikhonovProjector),
}

/// Exact Dual Woodbury Tikhonov Null-Space Projector (`AU-01a`, `UWSP-02`).
///
/// Exploits the exact matrix identity
/// `P_lambda = lambda (C_0 + lambda I_d)^{-1} = I_d - Z^T (Z Z^T + N lambda I_N)^{-1} Z`
/// (with `C_0 = (1/N) Z^T Z`) so projecting a linear delta `Delta W (m x d)` runs in
/// `O(N^2 d + N^3 + m N d)` time and `O(N^2 + N d)` memory without ever materializing a
/// `d x d` covariance or projector matrix when `N < d`.
#[derive(Debug, Clone, PartialEq)]
pub struct DualWoodburyProjector {
    pub dim: usize,
    pub sample_count: usize,
    pub lambda: f64,
    pub hard_zero_tol: f64,
    backend: ProjectorBackend,
    condition_bound: f64,
    inner: DualProjectorInner,
}

impl DualWoodburyProjector {
    /// Construct an exact dual projector from `bank` using [`DEFAULT_DUAL_WOODBURY_CONDITION_LIMIT`].
    ///
    /// Never materializes `bank.gram_sum` when `bank.sample_count < bank.dim`.
    pub fn from_anchor_bank(
        bank: &AnchorBank,
        lambda: f64,
        hard_zero_tol: f64,
    ) -> Result<Self, WeightsError> {
        Self::from_anchor_bank_with_condition_limit(
            bank,
            lambda,
            hard_zero_tol,
            DEFAULT_DUAL_WOODBURY_CONDITION_LIMIT,
        )
    }

    /// Construct an exact dual projector with an explicit condition-number fallback threshold.
    pub fn from_anchor_bank_with_condition_limit(
        bank: &AnchorBank,
        lambda: f64,
        hard_zero_tol: f64,
        max_condition_bound: f64,
    ) -> Result<Self, WeightsError> {
        if !lambda.is_finite()
            || lambda < 0.0
            || !hard_zero_tol.is_finite()
            || hard_zero_tol < 0.0
            || !max_condition_bound.is_finite()
            || max_condition_bound < 1.0
        {
            return Err(WeightsError::NonFinite {
                context: "DualWoodburyProjector params".to_owned(),
            });
        }
        let n = bank.sample_count;
        let d = bank.dim;
        if n == 0 || d == 0 {
            return Ok(Self {
                dim: d,
                sample_count: n,
                lambda,
                hard_zero_tol,
                backend: ProjectorBackend::EmptyIdentity,
                condition_bound: 1.0,
                inner: DualProjectorInner::EmptyIdentity,
            });
        }
        if n >= d {
            let dense = TikhonovProjector::from_anchor_bank(bank, lambda, hard_zero_tol)?;
            let cond = if lambda > 0.0 {
                let mu_max = dense.eigenvalues.first().copied().unwrap_or(0.0);
                let mu_min = dense.eigenvalues.last().copied().unwrap_or(0.0);
                (mu_max + lambda) / (mu_min + lambda)
            } else {
                f64::INFINITY
            };
            return Ok(Self {
                dim: d,
                sample_count: n,
                lambda,
                hard_zero_tol,
                backend: ProjectorBackend::DensePrimalFallback,
                condition_bound: cond,
                inner: DualProjectorInner::DensePrimal(dense),
            });
        }
        Self::from_wide_rows(
            d,
            bank.samples(),
            n as f64,
            lambda,
            hard_zero_tol,
            max_condition_bound,
        )
    }

    /// Build a dual projector from arbitrary row vectors `rows` (`r x dim`, `r < dim`)
    /// representing `C_0 = (1 / sample_weight_denom) * Z^T Z`.
    pub(crate) fn from_wide_rows(
        dim: usize,
        rows: &[Vec<f64>],
        sample_weight_denom: f64,
        lambda: f64,
        hard_zero_tol: f64,
        max_condition_bound: f64,
    ) -> Result<Self, WeightsError> {
        if !sample_weight_denom.is_finite() || sample_weight_denom <= 0.0 {
            return Err(WeightsError::NonFinite {
                context: "DualWoodburyProjector sample_weight_denom".to_owned(),
            });
        }
        let n = rows.len();
        if n == 0 || dim == 0 {
            return Ok(Self {
                dim,
                sample_count: n,
                lambda,
                hard_zero_tol,
                backend: ProjectorBackend::EmptyIdentity,
                condition_bound: 1.0,
                inner: DualProjectorInner::EmptyIdentity,
            });
        }
        let mut z_data = Vec::with_capacity(n.saturating_mul(dim));
        let mut frob_sq = 0.0_f64;
        let mut max_abs = 0.0_f64;
        for row in rows {
            if row.len() != dim {
                return Err(WeightsError::ShapeMismatch {
                    context: "DualWoodburyProjector::from_wide_rows".to_owned(),
                    expected: vec![dim],
                    observed: vec![row.len()],
                });
            }
            for &v in row {
                if !v.is_finite() {
                    return Err(WeightsError::NonFinite {
                        context: "DualWoodburyProjector row element".to_owned(),
                    });
                }
                max_abs = max_abs.max(v.abs());
                frob_sq += v * v;
                z_data.push(v);
            }
        }
        let z = Matrix::from_vec(n, dim, z_data)?;

        // Exact rigorous spectral upper bound on kappa(Z Z^T + denom * lambda * I_N):
        // since Z Z^T >= 0, every eigenvalue lies in [denom * lambda, ||Z||_F^2 + denom * lambda].
        // Guard normal equations Z Z^T against extreme element/shift scales where squaring
        // would underflow to 0 or overflow to +inf; those route to condition-preserving DualSvd.
        let shift = sample_weight_denom * lambda;
        let normal_eq_safe = (max_abs == 0.0 || (1e-100..=1e100).contains(&max_abs))
            && (1e-200..=1e200).contains(&shift);
        let condition_bound = if shift > 0.0 && shift.is_finite() {
            if frob_sq.is_finite() && (max_abs == 0.0 || frob_sq > 0.0) {
                (frob_sq + shift) / shift
            } else {
                let frob = z.data.iter().copied().fold(0.0_f64, f64::hypot);
                let ratio = frob / shift.sqrt();
                1.0 + ratio * ratio
            }
        } else {
            f64::INFINITY
        };

        if lambda > 0.0
            && shift > 0.0
            && normal_eq_safe
            && condition_bound.is_finite()
            && condition_bound <= max_condition_bound
        {
            // Form symmetric N x N dual matrix A = Z Z^T + denom * lambda * I_N.
            let mut dual_a = Matrix::zeros(n, n);
            for i in 0..n {
                let row_i = &z.data[i * dim..(i + 1) * dim];
                for j in i..n {
                    let row_j = &z.data[j * dim..(j + 1) * dim];
                    let mut dot = 0.0_f64;
                    for k in 0..dim {
                        dot += row_i[k] * row_j[k];
                    }
                    let val = if i == j { dot + shift } else { dot };
                    dual_a.set(i, j, val);
                    dual_a.set(j, i, val);
                }
            }
            if let Ok(chol_l) = cholesky_lower(&dual_a) {
                return Ok(Self {
                    dim,
                    sample_count: n,
                    lambda,
                    hard_zero_tol,
                    backend: ProjectorBackend::DualWoodburyCholesky,
                    condition_bound,
                    inner: DualProjectorInner::DualWoodburyCholesky { z, chol_l },
                });
            }
        }

        // Exact condition-preserving dual SVD path (zero d x d allocation, works for lambda == 0
        // and arbitrarily ill-conditioned Z).
        let svd = thin_svd(&z)?;
        let mut alpha = Vec::with_capacity(svd.s.len());
        let denom_sqrt = sample_weight_denom.sqrt();
        for &sigma in &svd.s {
            let mu = (sigma * sigma) / sample_weight_denom;
            let weight = if sigma == 0.0 {
                0.0
            } else if lambda == 0.0 {
                if mu.is_finite() && mu > 0.0 {
                    if mu > hard_zero_tol { 1.0 } else { 0.0 }
                } else if mu.is_infinite() || (sigma / denom_sqrt) > hard_zero_tol.sqrt() {
                    1.0
                } else {
                    0.0
                }
            } else if mu > 0.0 && (mu + lambda).is_finite() {
                mu / (mu + lambda)
            } else {
                // Overflow- and underflow-safe exact form:
                // mu / (mu + lambda) = 1 / (1 + (sqrt(lambda) * sqrt(denom) / sigma)^2).
                let ratio = (lambda.sqrt() / sigma) * denom_sqrt;
                if ratio.is_infinite() {
                    0.0
                } else {
                    1.0 / (1.0 + ratio * ratio)
                }
            };
            alpha.push(weight);
        }
        Ok(Self {
            dim,
            sample_count: n,
            lambda,
            hard_zero_tol,
            backend: ProjectorBackend::DualSvdFallback,
            condition_bound,
            inner: DualProjectorInner::DualSvd { vt: svd.vt, alpha },
        })
    }

    #[must_use]
    pub const fn backend(&self) -> ProjectorBackend {
        self.backend
    }

    #[must_use]
    pub const fn condition_bound(&self) -> f64 {
        self.condition_bound
    }

    /// Project a linear weight delta `delta_w (m x d)` as `delta_w_safe = delta_w * P_lambda`.
    pub fn project(&self, delta_w: &Matrix) -> Result<Matrix, WeightsError> {
        if delta_w.cols != self.dim {
            return Err(WeightsError::ShapeMismatch {
                context: "DualWoodburyProjector::project".to_owned(),
                expected: vec![delta_w.rows, self.dim],
                observed: vec![delta_w.rows, delta_w.cols],
            });
        }
        if delta_w.data.iter().any(|x| !x.is_finite()) {
            return Err(WeightsError::NonFinite {
                context: "DualWoodburyProjector::project delta_w".to_owned(),
            });
        }
        let projected = match &self.inner {
            DualProjectorInner::EmptyIdentity => delta_w.clone(),
            DualProjectorInner::DensePrimal(dense) => dense.project(delta_w)?,
            DualProjectorInner::DualWoodburyCholesky { z, chol_l } => {
                // B = Z * delta_w^T  (N x m)
                let m = delta_w.rows;
                let n = z.rows;
                let d = self.dim;
                let mut rhs = Matrix::zeros(n, m);
                for i in 0..n {
                    let z_row = &z.data[i * d..(i + 1) * d];
                    for r in 0..m {
                        let dw_row = &delta_w.data[r * d..(r + 1) * d];
                        let mut dot = 0.0_f64;
                        for k in 0..d {
                            dot += z_row[k] * dw_row[k];
                        }
                        rhs.set(i, r, dot);
                    }
                }
                // Solve (Z Z^T + N lambda I) X = B  -> X (N x m)
                let x = cholesky_solve_multi(chol_l, &rhs)?;
                // delta_w_safe = delta_w - X^T * Z  (m x d)
                let mut out = delta_w.clone();
                for r in 0..m {
                    let out_row = &mut out.data[r * d..(r + 1) * d];
                    for i in 0..n {
                        let coeff = x.get(i, r);
                        if coeff == 0.0 {
                            continue;
                        }
                        let z_row = &z.data[i * d..(i + 1) * d];
                        for k in 0..d {
                            out_row[k] -= coeff * z_row[k];
                        }
                    }
                }
                out
            }
            DualProjectorInner::DualSvd { vt, alpha } => {
                // delta_w_safe = delta_w - ((delta_w * V) * diag(alpha)) * V^T
                let m = delta_w.rows;
                let k_rank = alpha.len();
                let d = self.dim;
                let mut out = delta_w.clone();
                for r in 0..m {
                    let dw_row = &delta_w.data[r * d..(r + 1) * d];
                    let out_row = &mut out.data[r * d..(r + 1) * d];
                    for j in 0..k_rank {
                        let a_j = alpha[j];
                        if a_j == 0.0 {
                            continue;
                        }
                        let v_row = &vt.data[j * d..(j + 1) * d];
                        let mut dot = 0.0_f64;
                        for c in 0..d {
                            dot += dw_row[c] * v_row[c];
                        }
                        let scale = a_j * dot;
                        for c in 0..d {
                            out_row[c] -= scale * v_row[c];
                        }
                    }
                }
                out
            }
        };
        if projected.data.iter().any(|x| !x.is_finite()) {
            return Err(WeightsError::NonFinite {
                context: "DualWoodburyProjector::project output".to_owned(),
            });
        }
        Ok(projected)
    }

    /// Project `delta_w` and verify empirical linear leakage (`FROB-REF-505`).
    pub fn project_and_check(
        &self,
        delta_w: &Matrix,
        bank: &AnchorBank,
        max_leakage: f64,
    ) -> Result<(Matrix, f64), WeightsError> {
        let projected = self.project(delta_w)?;
        let worst = bank.check_linear_leakage(&projected, max_leakage)?;
        Ok((projected, worst))
    }
}

/// Result of projecting a weight delta through [`FrequentDirectionsSketch`] with an exact
/// tracked spectral residual certificate and automatic exact-projector fallback (`AU-01b`).
#[derive(Debug, Clone, PartialEq)]
pub struct CertifiedSketchProjection {
    pub projected: Matrix,
    /// Measured worst-case empirical linear leakage `max_j ||projected * z_j||_2` on `bank`.
    pub observed_leakage: f64,
    /// Exact deterministic covariance spectral residual bound `delta_shrunk = (1/N) sum sigma_ell^2`
    /// satisfying `0 <= C_0 - C_sketch <= delta_shrunk * I_d`.
    pub spectral_error_bound: f64,
    /// Conservative leakage-uncertainty envelope `sqrt(delta_shrunk) * ||delta_w||_F * max_j ||z_j||_2`
    /// (`0.0` when `fell_back_to_exact == true`).
    pub certified_leakage_uncertainty: f64,
    /// True if the sketch uncertainty exceeded 10% of `max_leakage` and projection automatically
    /// fell back to exact [`DualWoodburyProjector`].
    pub fell_back_to_exact: bool,
}

/// Deterministic streaming Frequent-Directions covariance sketch (Liberty 2013; Ghashami et al. 2016)
/// with exact tracked spectral-norm residual bound (`AU-01b`).
///
/// Maintains at most `2 * sketch_rows` rows of width `dim` in `O(sketch_rows^2 * dim)` time per
/// compression step without ever allocating a `dim x dim` covariance matrix. At every point in the
/// stream, the sketched covariance `C_sketch = (1 / N) B^T B` satisfies the exact PSD inequality:
/// `0 <= C_0 - C_sketch <= spectral_error_bound() * I_d`.
#[derive(Debug, Clone, PartialEq)]
pub struct FrequentDirectionsSketch {
    dim: usize,
    sketch_rows: usize,
    buffer: Vec<Vec<f64>>,
    total_samples: usize,
    cumulative_shrink_sq: f64,
    row_digest: Blake3,
}

// Bind the certificate to the ordered stream, independent of batch boundaries.
// Only the numerical rows enter the sketch, not the bank's batch labels.
fn extend_sketch_digest(previous: Blake3, row: &[f64]) -> Blake3 {
    let mut hash = BlobHasher::new();
    hash.update(b"frob.sketch.row/1\0");
    hash.update(previous.as_bytes());
    for &value in row {
        hash_scalar(&mut hash, value);
    }
    hash.finalize()
}

impl FrequentDirectionsSketch {
    /// Create a new empty Frequent-Directions sketch of width `dim` and target rank `sketch_rows >= 2`.
    pub fn new(dim: usize, sketch_rows: usize) -> Result<Self, WeightsError> {
        if dim == 0 || sketch_rows < 2 {
            return Err(WeightsError::ShapeMismatch {
                context: "FrequentDirectionsSketch::new requires dim >= 1 and sketch_rows >= 2"
                    .to_owned(),
                expected: vec![1, 2],
                observed: vec![dim, sketch_rows],
            });
        }
        Ok(Self {
            dim,
            sketch_rows,
            buffer: Vec::with_capacity(sketch_rows.saturating_mul(2)),
            total_samples: 0,
            cumulative_shrink_sq: 0.0,
            row_digest: Blake3::from_bytes([0; 32]),
        })
    }

    /// Build a Frequent-Directions sketch directly from all samples currently in `bank`.
    pub fn from_anchor_bank(bank: &AnchorBank, sketch_rows: usize) -> Result<Self, WeightsError> {
        let mut sketch = Self::new(bank.dim, sketch_rows)?;
        sketch.push_batch(bank.samples())?;
        Ok(sketch)
    }

    #[must_use]
    pub const fn dim(&self) -> usize {
        self.dim
    }

    #[must_use]
    pub const fn sketch_rows(&self) -> usize {
        self.sketch_rows
    }

    #[must_use]
    pub const fn total_samples(&self) -> usize {
        self.total_samples
    }

    #[must_use]
    pub fn buffered_rows(&self) -> &[Vec<f64>] {
        &self.buffer
    }

    /// Exact tracked covariance spectral residual bound `delta_shrunk = cumulative_shrink_sq / N`.
    #[must_use]
    pub fn spectral_error_bound(&self) -> f64 {
        if self.total_samples == 0 {
            0.0
        } else {
            self.cumulative_shrink_sq / (self.total_samples as f64)
        }
    }

    /// Atomically validate and stream a batch of activation vectors into the sketch.
    pub fn push_batch(&mut self, rows: &[Vec<f64>]) -> Result<(), WeightsError> {
        for row in rows {
            if row.len() != self.dim {
                return Err(WeightsError::ShapeMismatch {
                    context: "FrequentDirectionsSketch::push_batch".to_owned(),
                    expected: vec![self.dim],
                    observed: vec![row.len()],
                });
            }
            if row.iter().any(|x| !x.is_finite()) {
                return Err(WeightsError::NonFinite {
                    context: "FrequentDirectionsSketch::push_batch".to_owned(),
                });
            }
        }
        let trigger = self.sketch_rows.saturating_mul(2);
        // A failed factorization must not leave a partial stream or certificate.
        let before = (rows.len() >= trigger - self.buffer.len()).then(|| self.clone());
        for row in rows {
            self.buffer.push(row.clone());
            self.total_samples += 1;
            self.row_digest = extend_sketch_digest(self.row_digest, row);
            if self.buffer.len() >= trigger
                && let Err(error) = self.compress()
            {
                if let Some(snapshot) = before {
                    *self = snapshot;
                }
                return Err(error);
            }
        }
        Ok(())
    }

    /// Compress buffered rows down to at most `sketch_rows` via deterministic thin SVD and
    /// exact singular-value shrinkage `s'_i = sqrt(max(s_i^2 - s_ell^2, 0))`.
    pub fn compress(&mut self) -> Result<(), WeightsError> {
        if self.buffer.len() <= self.sketch_rows {
            return Ok(());
        }
        let r = self.buffer.len();
        let d = self.dim;
        let mut flat = Vec::with_capacity(r.saturating_mul(d));
        for row in &self.buffer {
            flat.extend_from_slice(row);
        }
        let mat = Matrix::from_vec(r, d, flat)?;
        let svd = thin_svd(&mat)?;
        let k = svd.s.len();

        // Singular values are descending. The ell-th (one-based) is itself
        // shrunk to zero, even when the input has exactly ell columns.
        let keep = k.min(self.sketch_rows - 1);
        let cutoff = svd.s.get(self.sketch_rows - 1).copied().unwrap_or(0.0);
        let delta_sq = cutoff * cutoff;
        let cumulative = self.cumulative_shrink_sq + delta_sq;
        if !cumulative.is_finite() || svd.s.iter().any(|s| !(s * s).is_finite()) {
            return Err(WeightsError::NonFinite {
                context: "FrequentDirectionsSketch::compress squared singular values".to_owned(),
            });
        }

        let mut next = Vec::with_capacity(self.sketch_rows.saturating_mul(2));
        for i in 0..keep {
            let sq = (svd.s[i] * svd.s[i] - delta_sq).max(0.0);
            let s_new = sq.sqrt();
            if s_new == 0.0 {
                continue;
            }
            let v_row = &svd.vt.data[i * d..(i + 1) * d];
            let scaled: Vec<f64> = v_row.iter().map(|&v| s_new * v).collect();
            next.push(scaled);
        }
        self.cumulative_shrink_sq = cumulative;
        self.buffer = next;
        Ok(())
    }

    /// Materialize the sketched covariance `(1 / N) B^T B` (`dim x dim`, primarily for
    /// small-dimension diagnostics and PSD residual proofs).
    pub fn covariance_matrix(&self) -> Result<Matrix, WeightsError> {
        let mut cov = Matrix::zeros(self.dim, self.dim);
        if self.total_samples == 0 {
            return Ok(cov);
        }
        let inv_n = 1.0 / (self.total_samples as f64);
        for row in &self.buffer {
            for i in 0..self.dim {
                let ri = row[i] * inv_n;
                if ri == 0.0 {
                    continue;
                }
                for j in 0..self.dim {
                    let next = cov.get(i, j) + ri * row[j];
                    if !next.is_finite() {
                        return Err(WeightsError::NonFinite {
                            context: "FrequentDirectionsSketch::covariance_matrix".to_owned(),
                        });
                    }
                    cov.set(i, j, next);
                }
            }
        }
        Ok(cov)
    }

    /// Project `delta_w (m x dim)` using the compact Frequent-Directions sketch with certified
    /// leakage-uncertainty gating: if `sqrt(delta_shrunk) * ||delta_w||_F * max_j ||z_j||_2`
    /// exceeds 10% of `max_leakage`, automatically falls back to exact [`DualWoodburyProjector`].
    pub fn project_certified(
        &self,
        delta_w: &Matrix,
        bank: &AnchorBank,
        lambda: f64,
        hard_zero_tol: f64,
        max_leakage: f64,
    ) -> Result<CertifiedSketchProjection, WeightsError> {
        if delta_w.cols != self.dim || bank.dim != self.dim {
            return Err(WeightsError::ShapeMismatch {
                context: "FrequentDirectionsSketch::project_certified".to_owned(),
                expected: vec![self.dim, self.dim],
                observed: vec![delta_w.cols, bank.dim],
            });
        }
        if !lambda.is_finite()
            || lambda < 0.0
            || !hard_zero_tol.is_finite()
            || hard_zero_tol < 0.0
            || !max_leakage.is_finite()
            || max_leakage < 0.0
            || delta_w.data.iter().any(|x| !x.is_finite())
        {
            return Err(WeightsError::NonFinite {
                context: "FrequentDirectionsSketch::project_certified params".to_owned(),
            });
        }

        let mut observed = Blake3::from_bytes([0; 32]);
        let mut max_anchor_norm = 0.0_f64;
        for row in bank.samples() {
            observed = extend_sketch_digest(observed, row);
            max_anchor_norm = max_anchor_norm.max(row.iter().copied().fold(0.0_f64, f64::hypot));
        }
        if self.row_digest != observed {
            return Err(WeightsError::DigestMismatch {
                context: "FrequentDirectionsSketch protected rows".to_owned(),
                expected: self.row_digest.to_hex(),
                observed: observed.to_hex(),
            });
        }
        // Finish the partial block for projection, without changing how later
        // pushes are grouped if the caller keeps streaming.
        let mut compact;
        let sketch = if self.buffer.len() > self.sketch_rows {
            compact = self.clone();
            compact.compress()?;
            &compact
        } else {
            self
        };
        let spectral_error_bound = sketch.spectral_error_bound();
        let delta_frob = delta_w.frobenius_norm();
        let uncertainty = spectral_error_bound.sqrt() * delta_frob * max_anchor_norm;
        if !uncertainty.is_finite() {
            return Err(WeightsError::NonFinite {
                context: "FrequentDirectionsSketch::project_certified uncertainty".to_owned(),
            });
        }

        let exceeds_slack = if max_leakage > 0.0 {
            uncertainty > 0.10 * max_leakage
        } else {
            spectral_error_bound > 0.0
        };

        if exceeds_slack || self.total_samples == 0 {
            let exact = DualWoodburyProjector::from_anchor_bank(bank, lambda, hard_zero_tol)?;
            let (projected, observed_leakage) =
                exact.project_and_check(delta_w, bank, max_leakage)?;
            return Ok(CertifiedSketchProjection {
                projected,
                observed_leakage,
                spectral_error_bound,
                certified_leakage_uncertainty: 0.0,
                fell_back_to_exact: exceeds_slack,
            });
        }

        let projected = if sketch.buffer.is_empty() {
            delta_w.clone()
        } else if sketch.buffer.len() < self.dim {
            let dual = DualWoodburyProjector::from_wide_rows(
                self.dim,
                &sketch.buffer,
                self.total_samples as f64,
                lambda,
                hard_zero_tol,
                DEFAULT_DUAL_WOODBURY_CONDITION_LIMIT,
            )?;
            dual.project(delta_w)?
        } else {
            let cov = sketch.covariance_matrix()?;
            let dense = TikhonovProjector::from_covariance(&cov, lambda, hard_zero_tol)?;
            dense.project(delta_w)?
        };
        let observed_leakage = bank.check_linear_leakage(&projected, max_leakage)?;
        Ok(CertifiedSketchProjection {
            projected,
            observed_leakage,
            spectral_error_bound,
            certified_leakage_uncertainty: uncertainty,
            fell_back_to_exact: false,
        })
    }
}

/// Exact group action pair `(rho_in(g), rho_out(g))` for finite-group Reynolds averaging.
#[derive(Debug, Clone, PartialEq)]
pub struct GroupElementAction {
    pub name: String,
    /// Input representation `rho_in(g)` (`d x d`, orthogonal).
    pub rho_in: Matrix,
    /// Output representation `rho_out(g)` (`m x m`, orthogonal, so `rho_out^{-1} = rho_out^T`).
    pub rho_out: Matrix,
}

/// Empirical mirror-paired Procrustes intertwiner `R_flip = argmin_{R^T R = I} ||Z R^T - Z_flip||_F`.
#[derive(Debug, Clone, PartialEq)]
pub struct ProcrustesIntertwiner {
    pub r_flip: Matrix,
    /// Normalized equivariance defect `||Z R^T - Z_flip||_F / ||Z_flip||_F`.
    pub equivariance_defect: f64,
    /// Involution defect `||R^2 - I||_F / sqrt(d)`.
    pub involution_defect: f64,
}

/// Symmetry enforcement strategy for `frob-weights` (`UWSP-02`).
#[derive(Debug, Clone, PartialEq)]
pub enum SymmetryMode {
    /// Exact finite-group Reynolds averaging over known `Marrow` coordinates (`C2`, `C2xC2`).
    ExactGroup(Vec<GroupElementAction>),
    /// Latent-space Reynolds averaging using an empirical Procrustes intertwiner `R_flip`,
    /// refusing with `FROB-REF-509` if `intertwiner.equivariance_defect > max_defect`.
    EmpiricalProcrustes {
        intertwiner: ProcrustesIntertwiner,
        rho_out_flip: Matrix,
        max_defect: f64,
    },
    /// Exact output-level paired Reynolds projection `f_sym(I) = 0.5 * (f(I) + rho_out^T f(I_flip))`
    /// that guarantees exact morphological equivariance on any non-equivariant pretrained backbone
    /// whose head channels are symmetry-admissible (`NWSP-REF` `FROB-REF-509`).
    OutputReynolds { rho_out_flip: Matrix },
}

/// Chirality declaration for a single head input or output channel (`NWSP-REF` `FROB-REF-509`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelChirality {
    /// Channel has no chirality declaration (refused with `undeclared-channel`).
    Undeclared,
    /// Channel is chiral (e.g. monocular camera pixels outside `Gamma_obs` without `rho` relabeling).
    Chiral,
    /// Channel transforms equivariantly/antisymmetrically under a declared `rho`.
    Admissible,
}

/// Channel descriptor audited by [`check_symmetry_admissibility`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelDeclaration {
    pub name: String,
    pub chirality: ChannelChirality,
    pub relabeled_by_rho: bool,
}

/// Admissibility context checked in strict `NWSP-REF` precedence order before any symmetrization:
/// 1. `undeclared-channel`
/// 2. `chiral-channel`
/// 3. `signed-representation-on-relu-layer`
/// 4. `underdetermined`
/// 5. `defect-over-tolerance`
#[derive(Debug, Clone, PartialEq)]
pub struct SymmetryAdmissibility {
    pub channels: Vec<ChannelDeclaration>,
    pub signed_representation: bool,
    pub relu_hidden_layer: bool,
    pub procrustes_fit_pairs: Option<(usize, usize)>,
    pub held_out_defect: Option<(f64, f64)>,
}

/// Check `FROB-REF-509` symmetry admissibility in exact `NWSP-REF` precedence order.
pub fn check_symmetry_admissibility(spec: &SymmetryAdmissibility) -> Result<(), WeightsError> {
    // 1. undeclared-channel
    for ch in &spec.channels {
        if ch.chirality == ChannelChirality::Undeclared {
            return Err(WeightsError::SymmetrizationUnsupported {
                reason: "undeclared-channel",
                pointer: format!("/symmetry/channels/{}", ch.name),
                observed: "undeclared".to_owned(),
                required: "declared chirality for every input and output channel".to_owned(),
            });
        }
    }
    // 2. chiral-channel (checked before signed-relu, underdetermined, and defect)
    for ch in &spec.channels {
        if ch.chirality == ChannelChirality::Chiral && !ch.relabeled_by_rho {
            return Err(WeightsError::SymmetrizationUnsupported {
                reason: "chiral-channel",
                pointer: format!("/symmetry/channels/{}", ch.name),
                observed: "chiral".to_owned(),
                required: "mirror image in Gamma_obs or declared rho relabeling".to_owned(),
            });
        }
    }
    // 3. signed-representation-on-relu-layer
    if spec.signed_representation && spec.relu_hidden_layer {
        return Err(WeightsError::SymmetrizationUnsupported {
            reason: "signed-representation-on-relu-layer",
            pointer: "/symmetry/intertwiner_defect".to_owned(),
            observed: "signed-representation-on-relu".to_owned(),
            required: "permutation representation on ReLU or odd activation".to_owned(),
        });
    }
    // 4. underdetermined
    if let Some((fit_pairs, latent_dim)) = spec.procrustes_fit_pairs {
        check_mirror_count(fit_pairs, latent_dim)?;
    }
    // 5. defect-over-tolerance
    if let Some((defect, max_defect)) = spec.held_out_defect {
        if !defect.is_finite() || defect < 0.0 || !max_defect.is_finite() || max_defect < 0.0 {
            return Err(WeightsError::NonFinite {
                context: "check_symmetry_admissibility held_out_defect".to_owned(),
            });
        }
        if defect > max_defect {
            return Err(WeightsError::SymmetrizationUnsupported {
                reason: "defect-over-tolerance",
                pointer: "/symmetry/intertwiner_defect".to_owned(),
                observed: format!("defect={defect:.4}"),
                required: format!("<={max_defect:.4}"),
            });
        }
    }
    Ok(())
}

/// Build the standard Ackermann `C2` sagittal mirror group (`[identity, flip]`) for
/// signed diagonal input signs `in_signs` and output signs `out_signs` (`KA-270`).
///
/// For Ackermann outputs `[steer_rad, throttle, brake]`, `out_signs = [-1.0, 1.0, 1.0]`.
pub fn ackermann_c2_group(in_signs: &[f64], out_signs: &[f64]) -> Vec<GroupElementAction> {
    let d = in_signs.len();
    let m = out_signs.len();
    let mut flip_in = Matrix::zeros(d, d);
    for (i, &s) in in_signs.iter().enumerate() {
        flip_in.set(i, i, s);
    }
    let mut flip_out = Matrix::zeros(m, m);
    for (i, &s) in out_signs.iter().enumerate() {
        flip_out.set(i, i, s);
    }
    vec![
        GroupElementAction {
            name: "id".to_owned(),
            rho_in: Matrix::identity(d),
            rho_out: Matrix::identity(m),
        },
        GroupElementAction {
            name: "sagittal_mirror".to_owned(),
            rho_in: flip_in,
            rho_out: flip_out,
        },
    ]
}

/// Unconstrained orthogonal fit for probes such as yaw. This may return a rotation.
/// Use [`fit_mirror_intertwiner`] for a mirror with a held-out score.
pub fn fit_procrustes_intertwiner(
    z: &Matrix,
    z_flip: &Matrix,
) -> Result<ProcrustesIntertwiner, WeightsError> {
    if z.rows != z_flip.rows || z.cols != z_flip.cols || z.rows == 0 || z.cols == 0 {
        return Err(WeightsError::ShapeMismatch {
            context: "fit_procrustes_intertwiner".to_owned(),
            expected: vec![z.rows, z.cols],
            observed: vec![z_flip.rows, z_flip.cols],
        });
    }
    if z.data.iter().any(|x| !x.is_finite()) || z_flip.data.iter().any(|x| !x.is_finite()) {
        return Err(WeightsError::NonFinite {
            context: "fit_procrustes_intertwiner".to_owned(),
        });
    }
    // Cross-covariance M = Z_flip^T Z (d x d); optimal orthogonal R satisfies R z_i ≈ z_flip_i -> R = U V^T.
    let m_mat = z_flip.transpose().matmul(z)?;
    let svd = thin_svd(&m_mat)?;
    let r_flip = svd.u.matmul(&svd.vt)?;

    let mapped = z.matmul(&r_flip.transpose())?;
    let residual = mapped.sub(z_flip)?;
    let res_norm = residual.frobenius_norm();
    let denom = z_flip.frobenius_norm();
    let equivariance_defect = if denom > 0.0 {
        res_norm / denom
    } else if res_norm == 0.0 {
        0.0
    } else {
        1.0
    };

    let r_sq = r_flip.matmul(&r_flip)?;
    let eye = Matrix::identity(z.cols);
    let inv_diff = r_sq.sub(&eye)?;
    let involution_defect = inv_diff.frobenius_norm() / (z.cols as f64).sqrt();

    Ok(ProcrustesIntertwiner {
        r_flip,
        equivariance_defect,
        involution_defect,
    })
}

/// Apply Dual Symmetry Projection to a weight delta `delta_w (m x d)`.
///
/// Returns `(projected_delta, equivariance_defect)`. Refuses with `FROB-REF-509` if
/// `EmpiricalProcrustes` exceeds `max_defect`.
pub fn apply_symmetry_projection(
    delta_w: &Matrix,
    mode: &SymmetryMode,
) -> Result<(Matrix, f64), WeightsError> {
    if delta_w.data.iter().any(|x| !x.is_finite()) {
        return Err(WeightsError::NonFinite {
            context: "apply_symmetry_projection delta_w".to_owned(),
        });
    }
    match mode {
        SymmetryMode::ExactGroup(elements) => {
            if elements.is_empty() {
                return Ok((delta_w.clone(), 0.0));
            }
            let mut acc = Matrix::zeros(delta_w.rows, delta_w.cols);
            for g in elements {
                if g.rho_in.data.iter().any(|x| !x.is_finite())
                    || g.rho_out.data.iter().any(|x| !x.is_finite())
                {
                    return Err(WeightsError::NonFinite {
                        context: format!("apply_symmetry_projection group element `{}`", g.name),
                    });
                }
                // rho_out(g)^T * delta_w * rho_in(g)
                let term = g.rho_out.transpose().matmul(delta_w)?.matmul(&g.rho_in)?;
                acc = acc.add(&term)?;
            }
            let avg = acc.scale(1.0 / (elements.len() as f64));
            let mut max_def = 0.0_f64;
            for g in elements {
                let lhs = g.rho_out.matmul(&avg)?;
                let rhs = avg.matmul(&g.rho_in)?;
                let d = lhs.sub(&rhs)?.frobenius_norm();
                if d > max_def {
                    max_def = d;
                }
            }
            Ok((avg, max_def))
        }
        SymmetryMode::EmpiricalProcrustes {
            intertwiner,
            rho_out_flip,
            max_defect,
        } => {
            if !max_defect.is_finite() || *max_defect < 0.0 {
                return Err(WeightsError::NonFinite {
                    context: "apply_symmetry_projection max_defect".to_owned(),
                });
            }
            if !intertwiner.equivariance_defect.is_finite()
                || intertwiner.equivariance_defect < 0.0
                || intertwiner.equivariance_defect > *max_defect
            {
                return Err(WeightsError::SymmetryIntertwinerDefect {
                    observed: intertwiner.equivariance_defect,
                    required: *max_defect,
                });
            }
            mirror::check_action(&intertwiner.r_flip, delta_w.cols)?;
            mirror::check_action(rho_out_flip, delta_w.rows)?;
            let group = vec![
                GroupElementAction {
                    name: "id".to_owned(),
                    rho_in: Matrix::identity(delta_w.cols),
                    rho_out: Matrix::identity(delta_w.rows),
                },
                GroupElementAction {
                    name: "empirical_flip".to_owned(),
                    rho_in: intertwiner.r_flip.clone(),
                    rho_out: rho_out_flip.clone(),
                },
            ];
            let (avg, defect) =
                apply_symmetry_projection(delta_w, &SymmetryMode::ExactGroup(group))?;
            if !defect.is_finite() || avg.data.iter().any(|v| !v.is_finite()) {
                return Err(WeightsError::NonFinite {
                    context: "empirical mirror projection".into(),
                });
            }
            Ok((avg, defect.max(intertwiner.equivariance_defect)))
        }
        SymmetryMode::OutputReynolds { .. } => {
            // Output-level paired Reynolds projection leaves raw weights uncorrupted and enforces
            // exact equivariance at evaluation time via `eval_output_reynolds`.
            Ok((delta_w.clone(), 0.0))
        }
    }
}

/// Exact output-level paired Reynolds symmetrization:
/// `f_sym(I) = 0.5 * (f(I) + rho_out(flip)^T * f(I_flip))`.
pub fn eval_output_reynolds(
    out_orig: &[f64],
    out_flip: &[f64],
    rho_out_flip: &Matrix,
) -> Result<Vec<f64>, WeightsError> {
    if out_orig.len() != out_flip.len()
        || rho_out_flip.rows != out_orig.len()
        || rho_out_flip.cols != out_orig.len()
    {
        return Err(WeightsError::ShapeMismatch {
            context: "eval_output_reynolds".to_owned(),
            expected: vec![out_orig.len(), out_orig.len()],
            observed: vec![
                out_orig.len(),
                out_flip.len(),
                rho_out_flip.rows,
                rho_out_flip.cols,
            ],
        });
    }
    if out_orig.iter().any(|x| !x.is_finite())
        || out_flip.iter().any(|x| !x.is_finite())
        || rho_out_flip.data.iter().any(|x| !x.is_finite())
    {
        return Err(WeightsError::NonFinite {
            context: "eval_output_reynolds".to_owned(),
        });
    }
    mirror::check_action(rho_out_flip, out_orig.len())?;
    let unflipped = rho_out_flip.transpose().mul_vec(out_flip)?;
    let projected: Vec<_> = out_orig
        .iter()
        .zip(unflipped.iter())
        .map(|(a, b)| a.midpoint(*b))
        .collect();
    if projected.iter().any(|v| !v.is_finite()) {
        return Err(WeightsError::NonFinite {
            context: "eval_output_reynolds projected action".into(),
        });
    }
    Ok(projected)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scalar_bank(values: &[f64]) -> AnchorBank {
        let mut bank = AnchorBank::new(1);
        let rows = values.iter().map(|&x| vec![x]).collect::<Vec<_>>();
        bank.push_batch("initial", &rows).unwrap();
        bank
    }

    #[test]
    fn sample_store_and_leakage_skip_dense_gram() {
        use crate::store::{parse_anchor_bank_bytes, serialize_anchor_bank_json};

        // A 4096-wide activation is 32 KiB. A single eager Gram would be 128 MiB.
        let mut bank = AnchorBank::new(4096);
        let mut sample = vec![0.0; bank.dim];
        sample[4095] = 7.0;
        bank.push_batch("initial", &[sample]).unwrap();
        bank.push_batch("empty", &[]).unwrap();
        let json = serialize_anchor_bank_json(&bank).unwrap();
        let restored = parse_anchor_bank_bytes(json.as_bytes(), false).unwrap();
        assert_eq!(restored, bank);
        restored.verify_digest(&bank.digest_hex()).unwrap();
        let mut delta = Matrix::zeros(1, bank.dim);
        delta.set(0, 4095, 1.0 / 1024.0);
        assert_eq!(
            restored.check_linear_leakage(&delta, 1.0).unwrap(),
            7.0 / 1024.0
        );
        assert!(bank.gram_sum.get().is_none());
        assert!(restored.gram_sum.get().is_none());
    }

    #[test]
    fn deferred_gram_matches_incremental_updates_and_survives_failed_append() {
        let mut warm = AnchorBank::new(2);
        warm.push_batch("a", &[vec![1.0, 2.0]]).unwrap();
        let before = warm.digest_hex();
        assert_eq!(warm.covariance().unwrap().data, [1.0, 2.0, 2.0, 4.0]);
        let storage = warm.gram_sum().data.as_ptr();
        let mut cold = warm.clone();
        assert_eq!(cold, warm);
        assert!(cold.gram_sum.get().is_none());
        warm.verify_digest(&before).unwrap();
        assert!(
            warm.push_batch("bad", &[vec![5.0, 2.0], vec![0.0]])
                .is_err()
        );
        assert_eq!(warm, cold);
        for bank in [&mut warm, &mut cold] {
            bank.push_batch("b", &[vec![3.0, -4.0], vec![-2.0, 0.5]])
                .unwrap();
        }
        assert_eq!(warm.gram_sum().data.as_ptr(), storage);
        assert_eq!(warm.gram_sum().data, [14.0, -11.0, -11.0, 20.25]);
        assert!(cold.gram_sum.get().is_none());
        assert_eq!(
            warm.legacy_covariance_digest_hex(),
            cold.legacy_covariance_digest_hex()
        );
        assert_eq!(warm.covariance(), cold.covariance());
        assert_eq!(warm.digest_hex(), cold.digest_hex());
    }

    #[test]
    fn equal_gram_opposite_leakage() {
        let a = scalar_bank(&[1.0, 8.0]);
        let b = scalar_bank(&[4.0, 7.0]);
        assert_eq!(a.gram_sum(), b.gram_sum());
        assert_eq!(a.gram_sum().data, [65.0]);
        assert_eq!(
            a.legacy_covariance_digest_hex(),
            b.legacy_covariance_digest_hex()
        );
        assert_ne!(a.digest_hex(), b.digest_hex());
        let projector = TikhonovProjector::from_anchor_bank(&a, 32.5, 0.0).unwrap();
        assert_eq!(
            projector,
            TikhonovProjector::from_anchor_bank(&b, 32.5, 0.0).unwrap()
        );
        let raw = Matrix::from_vec(1, 1, vec![1.0 / 512.0]).unwrap();
        let limit = 15.0 / 2048.0;
        let (projected, leakage) = projector.project_and_check(&raw, &b, limit).unwrap();
        assert_eq!(projected.data, [1.0 / 1024.0]);
        assert_eq!(leakage, 7.0 / 1024.0);
        assert_eq!(
            projector.project_and_check(&raw, &a, limit),
            Err(WeightsError::AnchorLeakageExceeded {
                observed: 8.0 / 1024.0,
                required: limit,
            })
        );
    }

    #[test]
    fn batch_boundary_identity() {
        let rows = [vec![1.0], vec![8.0]];
        let split = |at: usize| {
            let mut bank = AnchorBank::new(1);
            bank.push_batch("repeat", &rows[..at]).unwrap();
            bank.push_batch("repeat", &rows[at..]).unwrap();
            bank
        };
        let bank = split(1);
        for other in [split(0), split(2)] {
            assert_eq!(bank.samples(), other.samples());
            assert_eq!(bank.batch_labels, other.batch_labels);
            assert_ne!(bank.digest_hex(), other.digest_hex());
        }
        assert_ne!(
            scalar_bank(&[1.0, 8.0]).digest_hex(),
            scalar_bank(&[8.0, 1.0]).digest_hex()
        );
    }

    #[test]
    fn signed_zero_roundtrip() {
        let positive = scalar_bank(&[0.0, 1.0]);
        let negative = scalar_bank(&[-0.0, 1.0]);
        negative.verify_digest(&positive.digest_hex()).unwrap();
        // The next finite value squares to zero. It must still change the sample identity.
        let tiny = scalar_bank(&[f64::from_bits(1), 1.0]);
        assert_eq!(tiny.gram_sum(), positive.gram_sum());
        assert_ne!(tiny.digest_hex(), positive.digest_hex());
    }

    #[test]
    fn failed_append_preserves_identity() {
        let original = scalar_bank(&[1.0, 8.0]);
        for bad in [
            vec![],
            vec![f64::NAN],
            vec![f64::INFINITY],
            vec![f64::NEG_INFINITY],
        ] {
            let mut bank = original.clone();
            assert!(bank.push_batch("invalid", &[vec![3.0], bad]).is_err());
            assert_eq!(bank, original);
            bank.verify_digest(&original.digest_hex()).unwrap();
        }
    }

    #[test]
    fn anchor_bank_push_batch_is_atomic_on_mid_batch_error() {
        let mut bank = AnchorBank::new(2);
        bank.push_batch("good", &[vec![1.0, 2.0]]).unwrap();
        let digest_before = bank.digest_hex();
        let err = bank
            .push_batch("partial-bad", &[vec![3.0, 4.0], vec![f64::NAN, 1.0]])
            .unwrap_err();
        assert!(matches!(err, WeightsError::NonFinite { .. }));
        assert_eq!(bank.sample_count, 1);
        assert_eq!(bank.samples().len(), 1);
        assert_eq!(bank.batch_labels, vec!["good".to_owned()]);
        assert_eq!(bank.digest_hex(), digest_before);
    }

    #[test]
    fn fit_procrustes_intertwiner_flags_zero_flipped_latents_against_nonzero_input() {
        let z = Matrix::from_vec(2, 2, vec![1.0, 2.0, 3.0, 4.0]).unwrap();
        let z_zero = Matrix::zeros(2, 2);
        let inter = fit_procrustes_intertwiner(&z, &z_zero).unwrap();
        assert_eq!(inter.equivariance_defect, 1.0);

        let inter_both_zero = fit_procrustes_intertwiner(&z_zero, &z_zero).unwrap();
        assert_eq!(inter_both_zero.equivariance_defect, 0.0);
    }

    #[test]
    fn apply_symmetry_projection_refuses_non_finite_delta_w() {
        let bad = Matrix {
            rows: 2,
            cols: 2,
            data: vec![f64::NAN, 0.0, 0.0, 1.0],
        };
        let group = ackermann_c2_group(&[-1.0, 1.0], &[-1.0, 1.0]);
        assert!(apply_symmetry_projection(&bad, &SymmetryMode::ExactGroup(group)).is_err());
    }

    fn det_vec(seed: u64, len: usize) -> Vec<f64> {
        let mut s = seed ^ 0x9e37_79b9_7f4a_7c15;
        let mut out = Vec::with_capacity(len);
        for _ in 0..len {
            s = s
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let bits = ((s >> 11) as f64) / ((1u64 << 53) as f64);
            out.push(bits * 2.0 - 1.0);
        }
        out
    }

    #[test]
    fn dual_woodbury_matches_dense_primal_across_shapes_ranks_and_lambdas() {
        for &(d, n) in &[(4, 1), (8, 3), (16, 6), (32, 12), (24, 24)] {
            let mut bank = AnchorBank::new(d);
            let mut rows: Vec<Vec<f64>> = Vec::with_capacity(n);
            for i in 0..n {
                // Inject duplicate/rank-deficient row when n >= 6 to stress rank deficiency.
                if n >= 6 && i == n - 1 {
                    rows.push(rows[0].clone());
                } else {
                    rows.push(det_vec(1000 + (d as u64) * 31 + i as u64, d));
                }
            }
            bank.push_batch("synth", &rows).unwrap();
            let dw_rows = 3usize;
            let dw = Matrix::from_vec(dw_rows, d, det_vec(9001 + d as u64, dw_rows * d)).unwrap();

            for &lambda in &[0.0, 1e-6, 1.0, 1e3] {
                let dual = DualWoodburyProjector::from_anchor_bank(&bank, lambda, 1e-12).unwrap();
                let primal = TikhonovProjector::from_anchor_bank(&bank, lambda, 1e-12).unwrap();
                let y_dual = dual.project(&dw).unwrap();
                let y_primal = primal.project(&dw).unwrap();
                let diff = y_dual.sub(&y_primal).unwrap().frobenius_norm();
                let scale = 1.0 + dw.frobenius_norm();
                // Rank-deficient Cholesky normal equations at lambda=1e-6 have O(kappa * eps) ~ 1e-10.
                let tol = if dual.backend() == ProjectorBackend::DualWoodburyCholesky {
                    1e-9 * scale
                } else {
                    1e-11 * scale
                };
                assert!(
                    diff <= tol,
                    "d={d} n={n} lambda={lambda} backend={:?} diff={diff} scale={scale} tol={tol}",
                    dual.backend()
                );
                if lambda > 0.0 {
                    // Verify the exact defining equation: (Delta W * P_lambda)(C_0 + lambda I) = lambda * Delta W.
                    let cov = bank.covariance().unwrap();
                    let lhs = y_dual
                        .matmul(&cov.add(&Matrix::identity(d).scale(lambda)).unwrap())
                        .unwrap();
                    let rhs = dw.scale(lambda);
                    let eq_err = lhs.sub(&rhs).unwrap().frobenius_norm();
                    assert!(
                        eq_err <= 1e-11 * (1.0 + cov.frobenius_norm() + lambda) * scale,
                        "d={d} n={n} lambda={lambda} defining-equation residual={eq_err}"
                    );
                }
                if n < d {
                    if lambda == 0.0 {
                        assert_eq!(dual.backend(), ProjectorBackend::DualSvdFallback);
                    } else if dual.condition_bound() <= DEFAULT_DUAL_WOODBURY_CONDITION_LIMIT {
                        assert_eq!(dual.backend(), ProjectorBackend::DualWoodburyCholesky);
                    }
                } else {
                    assert_eq!(dual.backend(), ProjectorBackend::DensePrimalFallback);
                }
            }
        }
    }

    #[test]
    fn dual_woodbury_scales_to_1408_and_4096_without_materializing_dense_gram() {
        for &d in &[1408usize, 4096usize] {
            let n = 32usize;
            let mut bank = AnchorBank::new(d);
            let rows: Vec<Vec<f64>> = (0..n)
                .map(|i| det_vec(42_000 + d as u64 + i as u64, d))
                .collect();
            bank.push_batch("vjepa_anchors", &rows).unwrap();
            assert!(bank.gram_sum.get().is_none());

            let dual = DualWoodburyProjector::from_anchor_bank(&bank, 1e-3, 1e-12).unwrap();
            assert_eq!(dual.backend(), ProjectorBackend::DualWoodburyCholesky);
            assert!(
                bank.gram_sum.get().is_none(),
                "DualWoodburyProjector must NEVER materialize dense d x d gram_sum for d={d}"
            );

            let dw = Matrix::from_vec(4, d, det_vec(77_777 + d as u64, 4 * d)).unwrap();
            let raw_leak = bank.check_linear_leakage(&dw, f64::MAX).unwrap();
            let (proj, leak) = dual.project_and_check(&dw, &bank, 1e-1).unwrap();
            assert!(
                leak < raw_leak * 1e-3,
                "d={d}: projected leakage {leak} must collapse relative to raw {raw_leak}"
            );
            // Bitwise D2 determinism on repeated runs.
            let proj2 = dual.project(&dw).unwrap();
            assert_eq!(proj.data, proj2.data);
            assert!(bank.gram_sum.get().is_none());
        }
    }

    #[test]
    fn dual_woodbury_condition_guard_falls_back_to_svd_and_preserves_accuracy() {
        let d = 16usize;
        let mut bank = AnchorBank::new(d);
        let rows = vec![
            det_vec(11, d),
            det_vec(22, d),
            det_vec(33, d),
            det_vec(44, d),
        ];
        bank.push_batch("ill", &rows).unwrap();

        let dw = Matrix::from_vec(2, d, det_vec(55, 2 * d)).unwrap();

        // 1. Extreme damping lambda=1e-13 forces condition_bound >> 1e10 -> DualSvdFallback.
        //    Unlike dense Jacobi on rank-deficient C_0 (whose 1e-16 null-space noise distorts
        //    lambda/(mu+lambda) by ~1e-3), DualSvdFallback solves the defining system to ~1e-14!
        let dual_tiny = DualWoodburyProjector::from_anchor_bank(&bank, 1e-13, 1e-12).unwrap();
        assert_eq!(dual_tiny.backend(), ProjectorBackend::DualSvdFallback);
        assert!(bank.gram_sum.get().is_none());
        let y_tiny = dual_tiny.project(&dw).unwrap();
        let cov = bank.covariance().unwrap();
        let lhs = y_tiny
            .matmul(&cov.add(&Matrix::identity(d).scale(1e-13)).unwrap())
            .unwrap();
        let eq_err = lhs.sub(&dw.scale(1e-13)).unwrap().frobenius_norm();
        assert!(
            eq_err <= 1e-13 * (1.0 + cov.frobenius_norm()) * (1.0 + dw.frobenius_norm()),
            "DualSvdFallback defining-equation error at lambda=1e-13 was {eq_err}"
        );

        // 2. Explicit tight condition threshold forces DualSvdFallback at well-resolved lambda=1e-4
        //    and matches dense TikhonovProjector to <= 1e-12.
        let dual_forced =
            DualWoodburyProjector::from_anchor_bank_with_condition_limit(&bank, 1e-4, 1e-12, 10.0)
                .unwrap();
        assert_eq!(dual_forced.backend(), ProjectorBackend::DualSvdFallback);
        let primal = TikhonovProjector::from_anchor_bank(&bank, 1e-4, 1e-12).unwrap();
        let diff = dual_forced
            .project(&dw)
            .unwrap()
            .sub(&primal.project(&dw).unwrap())
            .unwrap()
            .frobenius_norm();
        assert!(diff <= 1e-12 * (1.0 + dw.frobenius_norm()), "diff={diff}");

        // 3. Empty bank dispatches to EmptyIdentity and leaves delta unchanged.
        let empty = AnchorBank::new(d);
        let id_proj = DualWoodburyProjector::from_anchor_bank(&empty, 1e-3, 1e-12).unwrap();
        assert_eq!(id_proj.backend(), ProjectorBackend::EmptyIdentity);
        assert_eq!(id_proj.project(&dw).unwrap(), dw);
    }

    #[test]
    fn frequent_directions_shrinks_at_ell_and_binds_the_ordered_stream() {
        // sigma = (3, 2), ell = 2. The old ell+1 lookup left both rows
        // unchanged and claimed zero residual on this stream.
        let rows = vec![vec![3.0, 0.0], vec![0.0, 2.0], vec![0.0; 2], vec![0.0; 2]];
        let mut bank = AnchorBank::new(2);
        bank.push_batch("all", &rows).unwrap();
        let mut sketch = FrequentDirectionsSketch::new(2, 2).unwrap();
        sketch.push_batch(&rows[..3]).unwrap();
        let mut prefix = AnchorBank::new(2);
        prefix.push_batch("prefix", &rows[..3]).unwrap();
        let delta = Matrix::identity(2);
        let cert = sketch
            .project_certified(&delta, &prefix, 0.01, 1e-12, 1.0)
            .unwrap();
        assert!(cert.fell_back_to_exact);
        assert_eq!(cert.spectral_error_bound, 4.0 / 3.0);
        assert_eq!(sketch.buffered_rows(), &rows[..3]);
        sketch.push_batch(&rows[3..]).unwrap();
        let direct = FrequentDirectionsSketch::from_anchor_bank(&bank, 2).unwrap();
        assert_eq!(sketch, direct);
        assert_eq!(sketch.buffered_rows().len(), 1);
        assert_eq!(sketch.spectral_error_bound(), 1.0);
        let covariance = sketch.covariance_matrix().unwrap();
        assert!((covariance.get(0, 0) - 1.25).abs() < 1e-14);
        assert_eq!(covariance.get(1, 1), 0.0);
        let mut other = AnchorBank::new(2);
        other.push_batch("all", &vec![vec![3.0, 0.0]; 4]).unwrap();
        for wrong in [&prefix, &other] {
            assert!(matches!(
                sketch.project_certified(&delta, wrong, 0.01, 1e-12, 100.0),
                Err(WeightsError::DigestMismatch { .. })
            ));
        }
        let huge = vec![f64::MAX, 0.0];
        assert!(
            sketch
                .push_batch(&[huge, vec![0.0; 2], vec![0.0; 2]])
                .is_err()
        );
        assert_eq!(sketch, direct);
    }

    #[test]
    fn frequent_directions_satisfies_exact_psd_residual_bound_and_low_rank_exactness() {
        check_sketch_residual(120, 24, 6);
        check_sketch_residual(200, 32, 8);
    }

    fn check_sketch_residual(n: usize, d: usize, ell: usize) {
        // Case 1: Full-rank stream -> verify exact Loewner inequality
        // 0 <= eig(C_0 - C_sketch) <= spectral_error_bound() for ALL eigenvalues!
        let mut bank = AnchorBank::new(d);
        let rows: Vec<Vec<f64>> = (0..n).map(|i| det_vec(50_000 + i as u64, d)).collect();
        bank.push_batch("stream", &rows).unwrap();

        let mut sketch = FrequentDirectionsSketch::from_anchor_bank(&bank, ell).unwrap();
        sketch.compress().unwrap();
        assert!(sketch.buffered_rows().len() <= ell);
        let c0 = bank.covariance().unwrap();
        let cs = sketch.covariance_matrix().unwrap();
        let residual = c0.sub(&cs).unwrap();
        let eig = jacobi_symmetric_eigen(&residual).unwrap();
        let bound = sketch.spectral_error_bound();
        assert!(bound > 0.0);
        for &ev in &eig.values {
            assert!(
                ev >= -1e-11,
                "C_0 - C_sketch must be PSD; got negative eigenvalue {ev}"
            );
            assert!(
                ev <= bound + 1e-11,
                "C_0 - C_sketch eigenvalue {ev} exceeded certified bound {bound}"
            );
        }
        // Trace bound check: delta_shrunk <= ||Z||_F^2 / (N * ell).
        let frob_sq: f64 = rows.iter().flatten().map(|v| v * v).sum();
        assert!(bound <= frob_sq / ((n * ell) as f64) + 1e-11);

        // Case 2: true low-rank stream (rank 4 < ell).
        let basis: Vec<Vec<f64>> = (0..4).map(|b| det_vec(60_000 + b as u64, d)).collect();
        let mut low_rank_rows = Vec::with_capacity(n);
        for i in 0..n {
            let coeffs = det_vec(70_000 + i as u64, 4);
            let mut v = vec![0.0; d];
            for k in 0..4 {
                for j in 0..d {
                    v[j] += coeffs[k] * basis[k][j];
                }
            }
            low_rank_rows.push(v);
        }
        let mut low_bank = AnchorBank::new(d);
        low_bank.push_batch("low_rank", &low_rank_rows).unwrap();
        let low_sketch = FrequentDirectionsSketch::from_anchor_bank(&low_bank, ell).unwrap();
        assert!(
            low_sketch.spectral_error_bound() <= 1e-14,
            "low-rank stream should have ~0 shrink bound, got {}",
            low_sketch.spectral_error_bound()
        );
        let dw = Matrix::from_vec(2, d, det_vec(80_000, 2 * d)).unwrap();
        let cert = low_sketch
            .project_certified(&dw, &low_bank, 1e-3, 1e-12, 1.0)
            .unwrap();
        assert!(!cert.fell_back_to_exact);
        let exact = TikhonovProjector::from_anchor_bank(&low_bank, 1e-3, 1e-12)
            .unwrap()
            .project(&dw)
            .unwrap();
        let diff = cert.projected.sub(&exact).unwrap().frobenius_norm();
        assert!(diff <= 1e-11, "diff={diff}");
        let mut streamed = FrequentDirectionsSketch::new(d, ell).unwrap();
        for batch in low_rank_rows.chunks(11) {
            streamed.push_batch(batch).unwrap();
        }
        let again = streamed
            .project_certified(&dw, &low_bank, 1e-3, 1e-12, 1.0)
            .unwrap();
        assert_eq!(cert, again);
        assert!(
            cert.projected
                .data
                .iter()
                .zip(&again.projected.data)
                .all(|(a, b)| a.to_bits() == b.to_bits())
        );
    }

    #[test]
    fn frequent_directions_certified_fallback_triggers_when_residual_exceeds_slack() {
        let d = 16usize;
        let n = 64usize;
        let mut bank = AnchorBank::new(d);
        let rows: Vec<Vec<f64>> = (0..n).map(|i| det_vec(91_000 + i as u64, d)).collect();
        bank.push_batch("isotropic", &rows).unwrap();

        let sketch = FrequentDirectionsSketch::from_anchor_bank(&bank, 3).unwrap();
        assert!(sketch.spectral_error_bound() > 0.0);

        let dw = Matrix::from_vec(2, d, det_vec(92_000, 2 * d)).unwrap();
        // Tight leakage limit forces uncertainty > 10% * max_leakage -> automatic exact fallback!
        let cert = sketch
            .project_certified(&dw, &bank, 1e-5, 1e-12, 1e-2)
            .unwrap();
        assert!(cert.fell_back_to_exact);
        assert_eq!(cert.certified_leakage_uncertainty, 0.0);
        assert!(cert.observed_leakage <= 1e-2);

        // Bitwise D2 determinism on repeated runs.
        let cert2 = sketch
            .project_certified(&dw, &bank, 1e-5, 1e-12, 1e-2)
            .unwrap();
        assert_eq!(cert.projected.data, cert2.projected.data);
        assert_eq!(cert.observed_leakage, cert2.observed_leakage);
    }

    #[test]
    fn dual_svd_and_tikhonov_handle_extreme_scales_without_nan_or_overflow() {
        // 1. DualSvdFallback with sigma ~ 1e200 (sigma^2 overflows to +inf):
        //    must project out the anchor direction cleanly instead of producing NaN.
        let mut huge_bank = AnchorBank::new(4);
        huge_bank
            .push_batch("huge", &[vec![1e200, 0.0, 0.0, 0.0]])
            .unwrap();
        let proj = DualWoodburyProjector::from_anchor_bank(&huge_bank, 1.0, 1e-12).unwrap();
        assert_eq!(proj.backend(), ProjectorBackend::DualSvdFallback);
        let dw = Matrix::from_vec(1, 4, vec![5.0, 2.0, -3.0, 1.0]).unwrap();
        let out = proj.project(&dw).unwrap();
        assert!(out.data.iter().all(|x| x.is_finite()));
        assert!(out.get(0, 0).abs() < 1e-12);
        assert!((out.get(0, 1) - 2.0).abs() < 1e-12);
        assert!((out.get(0, 2) + 3.0).abs() < 1e-12);
        assert!((out.get(0, 3) - 1.0).abs() < 1e-12);

        // 2. DualSvdFallback with tiny sigma = 1e-160 and matching lambda = 1e-320:
        //    mu = 1e-320 == lambda -> weight must be 0.5, not underflowed 0.0.
        let mut tiny_bank = AnchorBank::new(2);
        tiny_bank.push_batch("tiny", &[vec![1e-160, 0.0]]).unwrap();
        let tiny_proj = DualWoodburyProjector::from_anchor_bank(&tiny_bank, 1e-320, 0.0).unwrap();
        assert_eq!(tiny_proj.backend(), ProjectorBackend::DualSvdFallback);
        let tiny_out = tiny_proj
            .project(&Matrix::from_vec(1, 2, vec![4.0, 7.0]).unwrap())
            .unwrap();
        assert!((tiny_out.get(0, 0) - 2.0).abs() < 1e-9);
        assert!((tiny_out.get(0, 1) - 7.0).abs() < 1e-12);

        // 3. TikhonovProjector::from_covariance with mu = 1e308, lambda = 1e308:
        //    mu + lambda overflows f64::MAX, yet lambda / (mu + lambda) must equal 0.5.
        let cov = Matrix::from_vec(2, 2, vec![1e308, 0.0, 0.0, 0.0]).unwrap();
        let tik = TikhonovProjector::from_covariance(&cov, 1e308, 0.0).unwrap();
        assert!((tik.matrix.get(0, 0) - 0.5).abs() < 1e-12);
        assert!((tik.matrix.get(1, 1) - 1.0).abs() < 1e-12);

        // 4. FrequentDirectionsSketch::covariance_matrix must fail closed on overflow
        //    instead of returning Ok(Matrix) containing +inf.
        let mut huge_sketch = FrequentDirectionsSketch::new(2, 2).unwrap();
        huge_sketch.push_batch(&[vec![1e200, 0.0]]).unwrap();
        assert!(matches!(
            huge_sketch.covariance_matrix(),
            Err(WeightsError::NonFinite { .. })
        ));
    }
}
