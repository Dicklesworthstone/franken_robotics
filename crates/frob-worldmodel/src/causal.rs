//! Causal latent probing (`UWM-08`): exact LEACE linear concept erasure, matched same-rank
//! random-subspace control, and interchange intervention dose-response sweep.
//!
//! Pure safe Rust (`#![forbid(unsafe_code)]`), deterministic (D0), built on `frob-weights`
//! linear algebra (`Matrix`, `jacobi_symmetric_eigen`, `thin_svd`).

use frob_weights::linalg::{Matrix, jacobi_symmetric_eigen, thin_svd};

use crate::WorldModelError;
use crate::probe::solve_ridge_direct;

/// Result of fitting and applying exact LEACE linear concept erasure (Belrose et al., 2023).
#[derive(Debug, Clone, PartialEq)]
pub struct LeaceReport {
    /// Original linear probe R^2 predicting concept `Y` from latents `Z`.
    pub r2_before: f64,
    /// Post-LEACE linear probe R^2 predicting concept `Y` from erased latents `Z_leace` (should be ~0).
    pub r2_after_leace: f64,
    /// Max absolute cross-covariance `max |Cov(Z_leace, Y)|` (mathematical zero invariant).
    pub post_erasure_max_cov: f64,
    /// Matched same-rank random-subspace erasure R^2 (control — should stay much higher than LEACE).
    pub r2_after_random_control: f64,
    /// Erasure specificity gap: `r2_after_random_control - r2_after_leace`.
    pub causal_specificity_gap: f64,
    /// Relative Frobenius distortion `||Z_leace - Z||_F / ||Z||_F`.
    pub relative_distortion: f64,
    /// Erased concept rank.
    pub erased_rank: usize,
    /// Exact oblique LEACE projection matrix `P_leace` (`d x d`).
    pub projector: Matrix,
    /// Concept encoding direction `w_enc = Cov(Z, y) / Var(y)` (`d`) for interchange edits.
    pub encoding_direction: Vec<f64>,
}

/// One step in a dose-response interchange intervention sweep (`Z' = Z + delta * w_enc`).
#[derive(Debug, Clone, PartialEq)]
pub struct DoseResponsePoint {
    pub delta: f64,
    pub mean_head_output: f64,
    pub off_manifold_l2: f64,
}

/// Interchange measurements, independent of any erasure or random controls.
#[derive(Debug, Clone, PartialEq)]
pub struct InterchangeReport {
    pub dose_response: Vec<DoseResponsePoint>,
    pub observed_slope: f64,
}

/// Complete causal probing & dose-response report (`wm.probe-latent --mode causal`).
#[derive(Debug, Clone, PartialEq)]
pub struct CausalProbeReport {
    pub leace: LeaceReport,
    pub dose_response: Vec<DoseResponsePoint>,
    /// Fitted linear slope `d(head_output) / d(delta)` across the intervention sweep.
    pub observed_slope: f64,
    /// Expected lawful target slope (if supplied).
    pub target_slope: Option<f64>,
    /// True iff LEACE destroyed linear decodability, outperformed random-subspace control,
    /// and (when a target slope is supplied) matched the lawful sign & tolerance.
    pub causal_verdict_pass: bool,
}

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn rand_unit(state: &mut u64) -> f64 {
    let bits = splitmix64(state) >> 11;
    (bits as f64) * (1.0 / ((1u64 << 53) as f64))
}

fn rand_normal(state: &mut u64) -> f64 {
    let u1 = rand_unit(state).max(1e-12);
    let u2 = rand_unit(state);
    (-2.0 * u1.ln()).sqrt() * (std::f64::consts::TAU * u2).cos()
}

fn linear_r2_1d(
    features: &[Vec<f64>],
    targets: &[f64],
    ridge_alpha: f64,
) -> Result<f64, WorldModelError> {
    let n = features.len();
    if n < 2 || targets.len() != n {
        return Err(WorldModelError::ProbeInput {
            detail: "need >= 2 matched feature/target rows".to_owned(),
        });
    }
    let d = features[0].len();
    let mut x_mean = vec![0.0; d];
    for row in features {
        if row.len() != d {
            return Err(WorldModelError::ProbeInput {
                detail: "inconsistent feature width".to_owned(),
            });
        }
        for (j, &v) in row.iter().enumerate() {
            if !v.is_finite() {
                return Err(WorldModelError::ProbeInput {
                    detail: "non-finite latent value".to_owned(),
                });
            }
            x_mean[j] += v;
        }
    }
    for m in &mut x_mean {
        *m /= n as f64;
    }
    if targets.iter().any(|v| !v.is_finite()) {
        return Err(WorldModelError::ProbeInput {
            detail: "non-finite target value".to_owned(),
        });
    }
    let y_mean = targets.iter().sum::<f64>() / n as f64;
    if !y_mean.is_finite() || x_mean.iter().any(|m| !m.is_finite()) {
        return Err(WorldModelError::ProbeInput {
            detail: "feature or target mean overflowed finite range".to_owned(),
        });
    }
    let mut x_max_abs = 0.0_f64;
    for row in features {
        for (j, &v) in row.iter().enumerate() {
            let adx = (v - x_mean[j]).abs();
            if !adx.is_finite() {
                return Err(WorldModelError::ProbeInput {
                    detail: "centered feature overflowed finite range".to_owned(),
                });
            }
            if adx > x_max_abs {
                x_max_abs = adx;
            }
        }
    }
    if x_max_abs == 0.0 {
        return Ok(0.0);
    }
    let mut x_sq_scaled = 0.0;
    for row in features {
        for (j, &v) in row.iter().enumerate() {
            let s = (v - x_mean[j]) / x_max_abs;
            x_sq_scaled += s * s;
        }
    }
    let x_scale = x_max_abs * (x_sq_scaled / ((n * d).max(1) as f64)).sqrt();
    if !x_scale.is_finite() || x_scale == 0.0 {
        return Ok(0.0);
    }
    let mut y_max_abs = 0.0_f64;
    for &yt in targets {
        let ady = (yt - y_mean).abs();
        if !ady.is_finite() {
            return Err(WorldModelError::ProbeInput {
                detail: "centered target overflowed finite range".to_owned(),
            });
        }
        if ady > y_max_abs {
            y_max_abs = ady;
        }
    }
    if y_max_abs <= 1e-15 {
        return Ok(0.0);
    }
    let mut x = Matrix::zeros(n, d);
    let mut y_scaled = Vec::with_capacity(n);
    for i in 0..n {
        for j in 0..d {
            x.set(i, j, (features[i][j] - x_mean[j]) / x_scale);
        }
        y_scaled.push((targets[i] - y_mean) / y_max_abs);
    }
    let w = solve_ridge_direct(&x, &y_scaled, ridge_alpha)?;
    let mut ss_res = 0.0;
    let mut ss_tot = 0.0;
    for i in 0..n {
        let mut pred_scaled = 0.0;
        for j in 0..d {
            pred_scaled += ((features[i][j] - x_mean[j]) / x_scale) * w[j];
        }
        let err = y_scaled[i] - pred_scaled;
        ss_res += err * err;
        ss_tot += y_scaled[i] * y_scaled[i];
    }
    let r2 = if ss_tot <= 1e-30 {
        0.0
    } else {
        1.0 - ss_res / ss_tot
    };
    if !r2.is_finite() {
        return Err(WorldModelError::ProbeInput {
            detail: "linear_r2_1d produced non-finite R^2".to_owned(),
        });
    }
    Ok(r2)
}

/// Fit and evaluate exact LEACE erasure of scalar concept `targets` from latent representations
/// `latents`, contrasted against one deterministic same-rank random-subspace control.
pub fn run_leace_erasure(
    latents: &[Vec<f64>],
    targets: &[f64],
    seed: u64,
) -> Result<LeaceReport, WorldModelError> {
    run_leace_erasure_with_controls(latents, targets, seed, 1)
}

// Both interventions fit the same direction. Only erasure needs a dense latent covariance.
struct ConceptFit {
    mean_x: Vec<f64>,
    mean_y: f64,
    sigma_xy: Vec<f64>,
    var_y: f64,
    encoding_direction: Vec<f64>,
}

fn fit_concept(latents: &[Vec<f64>], targets: &[f64]) -> Result<ConceptFit, WorldModelError> {
    let n = latents.len();
    if n < 4 || targets.len() != n {
        return Err(WorldModelError::ProbeInput {
            detail: "LEACE requires >= 4 matched samples".to_owned(),
        });
    }
    let d = latents[0].len();
    if d < 2 {
        return Err(WorldModelError::ProbeInput {
            detail: "LEACE requires latent dimension >= 2".to_owned(),
        });
    }
    for row in latents {
        if row.len() != d || row.iter().any(|v| !v.is_finite()) {
            return Err(WorldModelError::ProbeInput {
                detail: "latents must be finite and uniform width".to_owned(),
            });
        }
    }
    if targets.iter().any(|v| !v.is_finite()) {
        return Err(WorldModelError::ProbeInput {
            detail: "targets must be finite".to_owned(),
        });
    }

    let mut mean_x = vec![0.0; d];
    let mut mean_y = 0.0;
    for i in 0..n {
        for j in 0..d {
            mean_x[j] += latents[i][j];
        }
        mean_y += targets[i];
    }
    for m in &mut mean_x {
        *m /= n as f64;
    }
    mean_y /= n as f64;

    let mut sigma_xy = vec![0.0; d];
    let mut var_y = 0.0;
    for i in 0..n {
        let dy = targets[i] - mean_y;
        var_y += dy * dy;
        for j in 0..d {
            sigma_xy[j] += (latents[i][j] - mean_x[j]) * dy;
        }
    }
    let inv_n = 1.0 / n as f64;
    var_y *= inv_n;
    if !var_y.is_finite() {
        return Err(WorldModelError::ProbeInput {
            detail: "LEACE covariance overflowed finite floating-point range".to_owned(),
        });
    }
    if var_y <= 1e-15 {
        return Err(WorldModelError::ProbeInput {
            detail: "target concept has zero variance".to_owned(),
        });
    }
    for xy in &mut sigma_xy {
        *xy *= inv_n;
        if !xy.is_finite() {
            return Err(WorldModelError::ProbeInput {
                detail: "LEACE cross-covariance overflowed finite floating-point range".to_owned(),
            });
        }
    }
    let encoding_direction: Vec<f64> = sigma_xy.iter().map(|&c| c / var_y).collect();
    if encoding_direction.iter().any(|v| !v.is_finite()) {
        return Err(WorldModelError::ProbeInput {
            detail: "LEACE encoding direction overflowed finite floating-point range".to_owned(),
        });
    }
    Ok(ConceptFit {
        mean_x,
        mean_y,
        sigma_xy,
        var_y,
        encoding_direction,
    })
}

/// The eraser materializes several width-by-width f64 arrays. Bound each one
/// independently of the much smaller input cache, including on 32-bit hosts.
pub fn check_leace_width(width: usize) -> Result<(), WorldModelError> {
    let bytes = width
        .checked_mul(width)
        .and_then(|n| n.checked_mul(size_of::<f64>()));
    if bytes.is_none_or(|n| n > crate::MAX_ARRAY_BYTES) {
        return Err(WorldModelError::InvalidArgument {
            field: "latents".to_owned(),
            detail: format!(
                "LEACE covariance for {width} channels exceeds the {} byte array limit",
                crate::MAX_ARRAY_BYTES
            ),
        });
    }
    Ok(())
}

/// Fit and evaluate exact LEACE erasure of scalar concept `targets` from latent representations
/// `latents`, averaged against `random_controls` independent seeded random-subspace draws
/// (`0` disables random-subspace controls and reports `r2_after_random_control = 0.0`).
pub fn run_leace_erasure_with_controls(
    latents: &[Vec<f64>],
    targets: &[f64],
    seed: u64,
    random_controls: usize,
) -> Result<LeaceReport, WorldModelError> {
    check_leace_width(latents.first().map_or(0, Vec::len))?;
    let ConceptFit {
        mean_x,
        mean_y,
        sigma_xy,
        var_y,
        encoding_direction,
    } = fit_concept(latents, targets)?;
    let n = latents.len();
    let d = mean_x.len();
    let inv_n = 1.0 / n as f64;
    let mut sigma_xx = Matrix::zeros(d, d);
    let mut raw_frob_sq = 0.0;
    for row in latents {
        for j in 0..d {
            let dxj = row[j] - mean_x[j];
            raw_frob_sq += dxj * dxj;
            for k in j..d {
                let dxk = row[k] - mean_x[k];
                let cur = sigma_xx.get(j, k) + dxj * dxk;
                sigma_xx.set(j, k, cur);
                if j != k {
                    sigma_xx.set(k, j, cur);
                }
            }
        }
    }
    if !raw_frob_sq.is_finite() {
        return Err(WorldModelError::ProbeInput {
            detail: "LEACE covariance overflowed finite floating-point range".to_owned(),
        });
    }
    let mut max_diag = 0.0_f64;
    for j in 0..d {
        let diag = sigma_xx.get(j, j) * inv_n;
        if !diag.is_finite() {
            return Err(WorldModelError::ProbeInput {
                detail: "LEACE covariance diagonal overflowed finite floating-point range"
                    .to_owned(),
            });
        }
        max_diag = max_diag.max(diag.abs());
    }
    let reg = (1e-10 * max_diag).max(1e-24);
    for j in 0..d {
        for k in 0..d {
            let mut v = sigma_xx.get(j, k) * inv_n;
            if j == k {
                v += reg; // Scale-relative minimal regularization preserving exact erasure.
            }
            if !v.is_finite() {
                return Err(WorldModelError::ProbeInput {
                    detail: "LEACE covariance entry overflowed finite floating-point range"
                        .to_owned(),
                });
            }
            sigma_xx.set(j, k, v);
        }
    }

    // Eigendecompose symmetric PSD Sigma_XX = V diag(lambda) V^T.
    let eig = jacobi_symmetric_eigen(&sigma_xx).map_err(|e| WorldModelError::ProbeInput {
        detail: format!("LEACE eigen failed: {e}"),
    })?;
    let mut sqrt_s = Matrix::zeros(d, d);
    let mut inv_sqrt_s = Matrix::zeros(d, d);
    let eig_floor = (1e-12 * max_diag).max(1e-24);
    for a in 0..d {
        let lam = eig.values[a].max(eig_floor);
        let s = lam.sqrt();
        let inv_s = 1.0 / s;
        for i in 0..d {
            let vi = eig.vectors.get(i, a);
            for j in 0..d {
                let vj = eig.vectors.get(j, a);
                sqrt_s.set(i, j, sqrt_s.get(i, j) + s * vi * vj);
                inv_sqrt_s.set(i, j, inv_sqrt_s.get(i, j) + inv_s * vi * vj);
            }
        }
    }

    // Whitened cross-covariance M = Sigma_XX^{-1/2} Sigma_XY (d x 1).
    let mut m_mat = Matrix::zeros(d, 1);
    for i in 0..d {
        let mut acc = 0.0;
        for (j, &xy) in sigma_xy.iter().enumerate() {
            acc += inv_sqrt_s.get(i, j) * xy;
        }
        m_mat.set(i, 0, acc);
    }
    let svd = thin_svd(&m_mat).map_err(|e| WorldModelError::ProbeInput {
        detail: format!("LEACE SVD failed: {e}"),
    })?;
    let mut erased_rank = 0usize;
    let mut u_orth = Matrix::zeros(d, d);
    if !svd.s.is_empty() && svd.s[0] > 1e-12 * var_y.sqrt().max(1e-12) {
        erased_rank = 1;
        for i in 0..d {
            for j in 0..d {
                u_orth.set(i, j, svd.u.get(i, 0) * svd.u.get(j, 0));
            }
        }
    }

    // Oblique LEACE projector: P = I - Sigma_XX^{1/2} U U^T Sigma_XX^{-1/2}.
    let left = sqrt_s
        .matmul(&u_orth)
        .map_err(|e| WorldModelError::ProbeInput {
            detail: format!("LEACE matmul left: {e}"),
        })?;
    let oblique = left
        .matmul(&inv_sqrt_s)
        .map_err(|e| WorldModelError::ProbeInput {
            detail: format!("LEACE matmul right: {e}"),
        })?;
    let mut projector = Matrix::identity(d);
    for i in 0..d {
        for j in 0..d {
            projector.set(i, j, projector.get(i, j) - oblique.get(i, j));
        }
    }

    // Apply P_leace to centered latents: z' = mean_x + P (z - mean_x).
    let mut erased = Vec::with_capacity(n);
    let mut diff_sq = 0.0;
    for z in latents {
        let mut z_new = vec![0.0; d];
        for r in 0..d {
            let mut acc = mean_x[r];
            for c in 0..d {
                acc += projector.get(r, c) * (z[c] - mean_x[c]);
            }
            let delta = acc - z[r];
            diff_sq += delta * delta;
            z_new[r] = acc;
        }
        erased.push(z_new);
    }

    // Verify post-erasure cross-covariance Cov(Z_leace, Y).
    // Check finiteness before `.fold(0.0, f64::max)` so NaN cannot be swallowed to 0.0.
    let mut post_cov = vec![0.0; d];
    for i in 0..n {
        let dy = targets[i] - mean_y;
        for j in 0..d {
            post_cov[j] += (erased[i][j] - mean_x[j]) * dy;
        }
    }
    let mut post_erasure_max_cov = 0.0_f64;
    for &v in &post_cov {
        let cov = (v * inv_n).abs();
        if !cov.is_finite() {
            return Err(WorldModelError::ProbeInput {
                detail: "LEACE post-erasure cross-covariance overflowed finite range".to_owned(),
            });
        }
        if cov > post_erasure_max_cov {
            post_erasure_max_cov = cov;
        }
    }

    // Matched same-rank random-subspace orthogonal eraser control averaged over `random_controls`
    // deterministic draws (never cherry-picked; capped at 256 draws to stay bounded).
    let draws = random_controls.min(256);
    let r2_before = linear_r2_1d(latents, targets, 1e-6)?;
    let r2_after_leace = linear_r2_1d(&erased, targets, 1e-6)?;
    let r2_after_random_control = if draws == 0 {
        0.0
    } else {
        let mut rng = seed ^ 0x4C45_4143_455F_524E;
        let mut acc_r2 = 0.0_f64;
        for _ in 0..draws {
            let mut q_rand = vec![0.0; d];
            let mut q_norm_sq = 0.0;
            for v in &mut q_rand {
                *v = rand_normal(&mut rng);
                q_norm_sq += *v * *v;
            }
            let q_norm = q_norm_sq.sqrt().max(1e-12);
            for v in &mut q_rand {
                *v /= q_norm;
            }
            let mut rand_erased = Vec::with_capacity(n);
            for z in latents {
                let dot: f64 = (0..d).map(|j| q_rand[j] * (z[j] - mean_x[j])).sum();
                let mut z_r = vec![0.0; d];
                for j in 0..d {
                    z_r[j] = z[j] - dot * q_rand[j];
                }
                rand_erased.push(z_r);
            }
            acc_r2 += linear_r2_1d(&rand_erased, targets, 1e-6)?;
        }
        acc_r2 / draws as f64
    };
    let relative_distortion = if raw_frob_sq <= 1e-15 {
        0.0
    } else {
        (diff_sq / raw_frob_sq).sqrt()
    };
    if !(r2_before.is_finite()
        && r2_after_leace.is_finite()
        && post_erasure_max_cov.is_finite()
        && r2_after_random_control.is_finite()
        && relative_distortion.is_finite())
    {
        return Err(WorldModelError::ProbeInput {
            detail: "LEACE produced non-finite summary metric".to_owned(),
        });
    }

    Ok(LeaceReport {
        r2_before,
        r2_after_leace,
        post_erasure_max_cov,
        r2_after_random_control,
        causal_specificity_gap: r2_after_random_control - r2_after_leace,
        relative_distortion,
        erased_rank,
        projector,
        encoding_direction,
    })
}

/// Run full causal probe: LEACE erasure + interchange intervention dose-response sweep on a
/// linear action-head weight vector `head_weights` (`d`) + `head_bias`.
#[allow(clippy::too_many_arguments)]
pub fn run_causal_probe(
    latents: &[Vec<f64>],
    targets: &[f64],
    head_weights: &[f64],
    head_bias: f64,
    deltas: &[f64],
    target_slope: Option<f64>,
    slope_tolerance: f64,
    seed: u64,
) -> Result<CausalProbeReport, WorldModelError> {
    run_causal_probe_with_controls(
        latents,
        targets,
        head_weights,
        head_bias,
        deltas,
        target_slope,
        slope_tolerance,
        seed,
        1,
    )
}

/// Mean and centered sum of squares for an identifiable interchange sweep.
/// A fixed absolute variance cutoff would depend on the caller's dose units.
pub fn dose_moments(deltas: &[f64]) -> Result<(f64, f64), WorldModelError> {
    if deltas.iter().any(|v| !v.is_finite()) || !deltas.windows(2).any(|pair| pair[0] != pair[1]) {
        return Err(WorldModelError::ProbeInput {
            detail: "dose-response sweep requires at least two distinct finite deltas".to_owned(),
        });
    }
    let mean = deltas.iter().sum::<f64>() / deltas.len() as f64;
    let sum_sq = deltas
        .iter()
        .map(|delta| {
            let d = delta - mean;
            d * d
        })
        .sum::<f64>();
    if !sum_sq.is_finite() || sum_sq <= 0.0 {
        return Err(WorldModelError::ProbeInput {
            detail: "dose-response variance must be positive and finite".to_owned(),
        });
    }
    Ok((mean, sum_sq))
}

/// Run full causal probe with configurable number of random-subspace control draws (`UWM-08`).
#[allow(clippy::too_many_arguments)]
pub fn run_causal_probe_with_controls(
    latents: &[Vec<f64>],
    targets: &[f64],
    head_weights: &[f64],
    head_bias: f64,
    deltas: &[f64],
    target_slope: Option<f64>,
    slope_tolerance: f64,
    seed: u64,
    random_controls: usize,
) -> Result<CausalProbeReport, WorldModelError> {
    let moments = dose_moments(deltas)?;
    if !slope_tolerance.is_finite() || slope_tolerance < 0.0 {
        return Err(WorldModelError::ProbeInput {
            detail: "slope_tolerance must be finite and >= 0".to_owned(),
        });
    }
    if let Some(expected) = target_slope
        && !expected.is_finite()
    {
        return Err(WorldModelError::ProbeInput {
            detail: "target_slope must be finite when provided".to_owned(),
        });
    }
    let leace = run_leace_erasure_with_controls(latents, targets, seed, random_controls)?;
    let InterchangeReport {
        dose_response,
        observed_slope,
    } = interchange_sweep(
        latents,
        &leace.encoding_direction,
        head_weights,
        head_bias,
        deltas,
        moments,
    )?;
    let slope_ok = match target_slope {
        Some(expected) => (observed_slope - expected).abs() <= slope_tolerance,
        None => true,
    };
    let causal_verdict_pass = leace.r2_before > 0.5
        && leace.r2_after_leace < 1e-3
        && leace.post_erasure_max_cov < 1e-6
        && leace.causal_specificity_gap > 0.25
        && slope_ok;

    Ok(CausalProbeReport {
        leace,
        dose_response,
        observed_slope,
        target_slope,
        causal_verdict_pass,
    })
}

/// Fit a concept direction and measure the head response without building an eraser.
pub fn run_interchange_probe(
    latents: &[Vec<f64>],
    targets: &[f64],
    head_weights: &[f64],
    head_bias: f64,
    deltas: &[f64],
) -> Result<InterchangeReport, WorldModelError> {
    let moments = dose_moments(deltas)?;
    let fit = fit_concept(latents, targets)?;
    interchange_sweep(
        latents,
        &fit.encoding_direction,
        head_weights,
        head_bias,
        deltas,
        moments,
    )
}

fn interchange_sweep(
    latents: &[Vec<f64>],
    direction: &[f64],
    head_weights: &[f64],
    head_bias: f64,
    deltas: &[f64],
    (mean_d, den): (f64, f64),
) -> Result<InterchangeReport, WorldModelError> {
    let d = direction.len();
    if head_weights.len() != d
        || head_weights.iter().any(|v| !v.is_finite())
        || !head_bias.is_finite()
    {
        return Err(WorldModelError::ProbeInput {
            detail: format!("head_weights must be finite of width {d}"),
        });
    }
    let dir_max = direction.iter().fold(0.0_f64, |acc, v| acc.max(v.abs()));
    let dir_norm = if dir_max == 0.0 {
        0.0
    } else {
        dir_max
            * direction
                .iter()
                .map(|v| {
                    let s = v / dir_max;
                    s * s
                })
                .sum::<f64>()
                .sqrt()
    };
    if !dir_norm.is_finite() {
        return Err(WorldModelError::ProbeInput {
            detail: "LEACE encoding direction norm overflowed finite range".to_owned(),
        });
    }
    let mut dose_response = Vec::with_capacity(deltas.len());
    for &delta in deltas {
        let mut out_sum = 0.0;
        for row in latents {
            let mut val = head_bias;
            for j in 0..d {
                let z_int = row[j] + delta * direction[j];
                val += head_weights[j] * z_int;
            }
            out_sum += val;
        }
        let mean_out = out_sum / latents.len() as f64;
        let off_l2 = delta.abs() * dir_norm;
        if !mean_out.is_finite() || !off_l2.is_finite() {
            return Err(WorldModelError::ProbeInput {
                detail: "causal dose-response overflowed finite floating-point range".to_owned(),
            });
        }
        dose_response.push(DoseResponsePoint {
            delta,
            mean_head_output: mean_out,
            off_manifold_l2: off_l2,
        });
    }

    // Ordinary least-squares slope of mean_head_output vs delta.
    let m = dose_response.len() as f64;
    let mean_o = dose_response
        .iter()
        .map(|p| p.mean_head_output)
        .sum::<f64>()
        / m;
    if !mean_o.is_finite() {
        return Err(WorldModelError::ProbeInput {
            detail: "causal dose-response mean overflowed finite floating-point range".to_owned(),
        });
    }
    let mut num = 0.0;
    for p in &dose_response {
        let dd = p.delta - mean_d;
        num += dd * (p.mean_head_output - mean_o);
    }
    if !num.is_finite() {
        return Err(WorldModelError::ProbeInput {
            detail: "causal dose-response slope regression overflowed finite range".to_owned(),
        });
    }
    let observed_slope = num / den;
    if !observed_slope.is_finite() {
        return Err(WorldModelError::ProbeInput {
            detail: "causal dose-response observed slope is non-finite".to_owned(),
        });
    }

    Ok(InterchangeReport {
        dose_response,
        observed_slope,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flat_dose_axis_is_not_a_flat_response() {
        let y = [-2.0, -1.0, 1.0, 2.0];
        let z: Vec<_> = y.iter().map(|&v| vec![v, 0.0]).collect();
        let sweep = |deltas: &[f64]| run_interchange_probe(&z, &y, &[1.0, 0.0], 0.0, deltas);
        for doses in [
            &[][..],
            &[0.0],
            &[1.0, 1.0],
            &[0.1, 0.1, 0.1],
            &[0.0, 1e-200],
            &[0.0, f64::INFINITY],
        ] {
            assert!(matches!(
                sweep(doses),
                Err(WorldModelError::ProbeInput { .. })
            ));
            assert!(matches!(
                run_causal_probe(&z, &y, &[1.0, 0.0], 0.0, doses, Some(0.0), 0.01, 9),
                Err(WorldModelError::ProbeInput { .. })
            ));
        }
        for scale in [1.0, 1e-9] {
            let doses = [-scale, 0.0, 0.0, scale];
            let slope = sweep(&doses).unwrap().observed_slope;
            assert!((slope - 1.0).abs() < 1e-6, "scale={scale} slope={slope}");
            let flat = run_interchange_probe(&z, &y, &[0.0, 1.0], 4.0, &doses).unwrap();
            assert_eq!(flat.observed_slope, 0.0);
        }
    }

    #[test]
    fn only_erasure_needs_the_quadratic_workspace() {
        let limit = (crate::MAX_ARRAY_BYTES / size_of::<f64>()).isqrt();
        assert!(check_leace_width(limit).is_ok());
        assert!(check_leace_width(limit + 1).is_err());
        assert!(check_leace_width(usize::MAX).is_err());
        // The rejected erasure input has constant labels so even a missing
        // width guard cannot cause an oversized test allocation.
        let y = [-2.0, -1.0, 1.0, 2.0];
        let mut z = vec![vec![0.0; limit + 1]; y.len()];
        for (row, &value) in z.iter_mut().zip(&y) {
            row[0] = value;
        }
        assert!(matches!(
            run_leace_erasure(&z, &[0.0; 4], 1),
            Err(WorldModelError::InvalidArgument { field, .. }) if field == "latents"
        ));
        let mut weights = vec![0.0; limit + 1];
        weights[0] = 1.0;
        let report = run_interchange_probe(&z, &y, &weights, 0.0, &[-1.0, 1.0]).unwrap();
        assert_eq!(report.observed_slope, 1.0);
    }

    #[test]
    fn interchange_needs_only_the_concept_direction_and_a_finite_response() {
        // A finite dose response exists even when the latent covariance would overflow.
        let y = [-2.0, -1.0, 1.0, 2.0];
        let z: Vec<_> = y.iter().map(|&v| vec![1e160 * v, 0.0]).collect();
        assert!(run_leace_erasure(&z, &y, 1).is_err());
        let sweep = run_interchange_probe(&z, &y, &[1e-160, 0.0], 2.0, &[-1.0, 0.0, 1.0]).unwrap();
        assert!((sweep.observed_slope - 1.0).abs() < 1e-12);
        assert_eq!(sweep.dose_response.len(), 3);
        for point in sweep.dose_response {
            assert!((point.mean_head_output - (2.0 + point.delta)).abs() < 1e-12);
            assert!(point.off_manifold_l2.is_finite());
        }
        assert!(run_interchange_probe(&z, &y, &[1.0], 0.0, &[0.0, 1.0]).is_err());
        assert!(run_interchange_probe(&z, &y, &[1.0, 0.0], 0.0, &[0.0, f64::NAN]).is_err());
    }

    #[test]
    fn leace_destroys_linear_decodability_and_beats_random_subspace_control() {
        // Construct 64 samples in R^8 where dim 0+1 strongly encode speed `v`, while dims 2..7 are independent.
        let mut rng = 42u64;
        let mut latents = Vec::new();
        let mut speed = Vec::new();
        for i in 0..64 {
            let v = -5.0 + 10.0 * (i as f64 / 63.0);
            let mut z = vec![0.0; 8];
            z[0] = 0.8 * v + 0.1 * rand_normal(&mut rng);
            z[1] = -0.4 * v + 0.1 * rand_normal(&mut rng);
            for slot in z.iter_mut().skip(2) {
                *slot = rand_normal(&mut rng);
            }
            latents.push(z);
            speed.push(v);
        }

        // Action head responds linearly to speed via dims 0 and 1 (slope = 0.8*(-0.5) + (-0.4)*(0.25) = -0.5).
        let head_w = vec![-0.5, 0.25, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
        let report = run_causal_probe(
            &latents,
            &speed,
            &head_w,
            0.0,
            &[-2.0, -1.0, 0.0, 1.0, 2.0],
            Some(-0.5),
            0.08,
            7,
        )
        .expect("causal probe");

        assert!(
            report.leace.r2_before > 0.95,
            "r2_before={}",
            report.leace.r2_before
        );
        assert!(
            report.leace.r2_after_leace.abs() < 1e-6,
            "r2_after_leace={}",
            report.leace.r2_after_leace
        );
        assert!(
            report.leace.post_erasure_max_cov < 1e-8,
            "post_cov={}",
            report.leace.post_erasure_max_cov
        );
        assert!(
            report.leace.r2_after_random_control > 0.7,
            "random control R^2={}",
            report.leace.r2_after_random_control
        );
        assert!(
            (report.observed_slope - (-0.5)).abs() < 0.08,
            "observed_slope={}",
            report.observed_slope
        );
        assert!(report.causal_verdict_pass);
    }

    #[test]
    fn causal_probe_rejects_non_finite_target_slope_and_handles_small_scale_latents() {
        let mut rng = 123u64;
        let mut latents = Vec::new();
        let mut speed = Vec::new();
        for i in 0..48 {
            let v = -1.0 + 2.0 * (i as f64 / 47.0);
            let mut z = vec![0.0; 4];
            z[0] = 1e-6 * v + 1e-8 * rand_normal(&mut rng);
            z[1] = -5e-7 * v + 1e-8 * rand_normal(&mut rng);
            z[2] = 1e-6 * rand_normal(&mut rng);
            z[3] = 1e-6 * rand_normal(&mut rng);
            latents.push(z);
            speed.push(v);
        }
        let head_w = vec![1e6, 0.0, 0.0, 0.0];
        assert!(
            run_causal_probe(
                &latents,
                &speed,
                &head_w,
                0.0,
                &[-1.0, 1.0],
                Some(f64::NAN),
                0.1,
                9,
            )
            .is_err()
        );
        let leace = run_leace_erasure(&latents, &speed, 9).expect("small-scale LEACE");
        assert!(leace.r2_before > 0.95, "r2_before={}", leace.r2_before);
        assert!(
            leace.r2_after_leace.abs() < 1e-5,
            "r2_after_leace={}",
            leace.r2_after_leace
        );

        // Multi-draw random-subspace controls (K=4) and K=0 behave cleanly; overflowing finite
        // coordinates (1e200) must return Err(ProbeInput), never NaN.
        let multi = run_leace_erasure_with_controls(&latents, &speed, 9, 4).expect("K=4 LEACE");
        assert!(multi.r2_after_random_control > 0.5);
        let zero_ctrl = run_leace_erasure_with_controls(&latents, &speed, 9, 0).expect("K=0 LEACE");
        assert_eq!(zero_ctrl.r2_after_random_control, 0.0);

        let huge = vec![
            vec![1e200, -1e200],
            vec![-1e200, 1e200],
            vec![1e200, 1e200],
            vec![-1e200, -1e200],
        ];
        let huge_y = vec![1.0, 2.0, 3.0, 4.0];
        assert!(run_leace_erasure(&huge, &huge_y, 7).is_err());

        // linear_r2_1d is strictly scale-invariant even at 1e200 targets/features (never NaN).
        let huge_lin_x = vec![
            vec![1e200, 0.0],
            vec![2e200, 1e199],
            vec![3e200, -1e199],
            vec![4e200, 0.0],
        ];
        let huge_lin_y = vec![1e200, 2e200, 3e200, 4e200];
        let r2_huge = linear_r2_1d(&huge_lin_x, &huge_lin_y, 1e-6).expect("scaled huge R^2");
        assert!(r2_huge.is_finite() && r2_huge > 0.99, "r2_huge={r2_huge}");

        // Extreme deltas whose OLS denominator overflows f64 to +Inf must fail closed rather
        // than returning observed_slope = 0.0 or NaN.
        let err_delta = run_causal_probe(
            &latents,
            &speed,
            &[0.0, 0.0, 0.0, 0.0],
            0.0,
            &[-1e200, 1e200],
            Some(0.0),
            0.1,
            9,
        )
        .expect_err("overflowing dose-response delta variance must fail closed");
        assert!(matches!(err_delta, WorldModelError::ProbeInput { .. }));
    }
}
