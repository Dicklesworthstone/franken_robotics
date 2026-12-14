//! Algebraic preservation projectors (`UWSP-02`):
//! 1. Incremental Protected-Anchor Bank (`AnchorBank`) + Tikhonov Soft Null-Space Projector `P_lambda`
//!    with empirical leakage gate (`FROB-REF-505`).
//! 2. Dual Symmetry Projector: exact finite-group Reynolds averaging (`C2`, `C2xC2`),
//!    empirical mirror-paired Procrustes intertwiner `R_flip` (`FROB-REF-509`), and
//!    exact output-level paired Reynolds projection (`OutputReynolds`).

use std::sync::OnceLock;

use frob_core::id::{Blake3, BlobHasher};

use crate::WeightsError;
use crate::linalg::{Matrix, jacobi_symmetric_eigen, thin_svd};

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
            } else {
                lambda / (mu + lambda)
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
    if let Some((fit_pairs, latent_dim)) = spec.procrustes_fit_pairs
        && fit_pairs < latent_dim
    {
        return Err(WeightsError::SymmetrizationUnsupported {
            reason: "underdetermined",
            pointer: "/symmetry/intertwiner_defect".to_owned(),
            observed: format!("fit_pairs={fit_pairs},latent_dim={latent_dim}"),
            required: format!("fit_pairs>={latent_dim}"),
        });
    }
    // 5. defect-over-tolerance
    if let Some((defect, max_defect)) = spec.held_out_defect {
        if !defect.is_finite() || !max_defect.is_finite() || max_defect < 0.0 {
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

/// Fit the empirical orthogonal Procrustes mirror intertwiner `R_flip` mapping `Z -> Z_flip`
/// (`Z` and `Z_flip` are `N x d` row-stacked paired visual latents).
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
                || intertwiner.equivariance_defect > *max_defect
            {
                return Err(WeightsError::SymmetryIntertwinerDefect {
                    observed: intertwiner.equivariance_defect,
                    required: *max_defect,
                });
            }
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
            let (avg, _) = apply_symmetry_projection(delta_w, &SymmetryMode::ExactGroup(group))?;
            Ok((avg, intertwiner.equivariance_defect))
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
    let unflipped = rho_out_flip.transpose().mul_vec(out_flip)?;
    Ok(out_orig
        .iter()
        .zip(unflipped.iter())
        .map(|(a, b)| 0.5 * (a + b))
        .collect())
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
}
