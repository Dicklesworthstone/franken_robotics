//! Switched stride-sequence cycle-product stability checker (`N22c-41`).

use frob_core::auth::NoAuthorization;

/// 2x2 real matrix in row-major order `[[m00, m01], [m10, m11]]`.
pub type Mat2 = [[f64; 2]; 2];

/// Stability assessment of an alternating 2-mode stride sequence `(A, B)`.
#[derive(Debug, Clone, PartialEq)]
pub struct StrideSequenceReport {
    pub rho_a: f64,
    pub rho_b: f64,
    pub rho_cycle_ab: f64,
    pub growth_per_stride: f64,
    pub stable_alternating_cycle: bool,
    pub no_auth: NoAuthorization,
}

/// Multiply two 2x2 matrices.
#[must_use]
pub fn mat2_mul(a: Mat2, b: Mat2) -> Mat2 {
    [
        [
            a[0][0] * b[0][0] + a[0][1] * b[1][0],
            a[0][0] * b[0][1] + a[0][1] * b[1][1],
        ],
        [
            a[1][0] * b[0][0] + a[1][1] * b[1][0],
            a[1][0] * b[0][1] + a[1][1] * b[1][1],
        ],
    ]
}

/// Exact spectral radius `max(|lambda_1|, |lambda_2|)` of a 2x2 real matrix.
#[must_use]
pub fn spectral_radius_2x2(m: Mat2) -> Option<f64> {
    if !m[0][0].is_finite() || !m[0][1].is_finite() || !m[1][0].is_finite() || !m[1][1].is_finite()
    {
        return None;
    }
    let tr = m[0][0] + m[1][1];
    let det = m[0][0] * m[1][1] - m[0][1] * m[1][0];
    // (a - d)^2 + 4*b*c == tr^2 - 4*det without catastrophic cancellation near repeated eigenvalues.
    let diff = m[0][0] - m[1][1];
    let disc = diff * diff + 4.0 * m[0][1] * m[1][0];
    if !tr.is_finite() || !det.is_finite() || !disc.is_finite() {
        return None;
    }
    if disc >= 0.0 {
        let s = disc.sqrt();
        let l1 = 0.5 * (tr + s);
        let l2 = 0.5 * (tr - s);
        let rho = l1.abs().max(l2.abs());
        rho.is_finite().then_some(rho)
    } else {
        // Complex conjugate pair: |lambda| = sqrt(det)
        let rho = det.max(0.0).sqrt();
        rho.is_finite().then_some(rho)
    }
}

/// Evaluate switched stride-sequence stability for modes `A` and `B`, explicitly evaluating
/// the alternating cycle product `A * B` (preventing `N22c-41:per_mode_multiplier_test`
/// where `rho(A) < 1` and `rho(B) < 1` mask an unstable cycle `rho(A * B) >= 1`).
#[must_use]
pub fn evaluate_alternating_sequence(a: Mat2, b: Mat2) -> Option<StrideSequenceReport> {
    let rho_a = spectral_radius_2x2(a)?;
    let rho_b = spectral_radius_2x2(b)?;
    let ab = mat2_mul(a, b);
    let rho_cycle_ab = spectral_radius_2x2(ab)?;
    let growth_per_stride = rho_cycle_ab.sqrt();
    let stable_alternating_cycle = rho_a < 1.0 && rho_b < 1.0 && rho_cycle_ab < 1.0;

    Some(StrideSequenceReport {
        rho_a,
        rho_b,
        rho_cycle_ab,
        growth_per_stride,
        stable_alternating_cycle,
        no_auth: NoAuthorization::VALUE,
    })
}
