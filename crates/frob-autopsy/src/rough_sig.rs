//! Exact truncated Level-3 Rough-Path Signatures via Chen's identity (`RCB-18`, Lever M16).

use std::fmt;

/// Hard channel dimension ceiling (`d <= 6`, max 258 tensor components).
pub const MAX_ROUGH_DIM: usize = 6;

/// Deterministic validation errors for rough-path signatures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoughSigError {
    DimensionOutOfBounds {
        observed: usize,
        max: usize,
    },
    InsufficientPoints {
        observed: usize,
    },
    RaggedPath {
        point_idx: usize,
        expected: usize,
        observed: usize,
    },
    NonFiniteSample {
        point_idx: usize,
        channel: usize,
    },
    DimensionMismatch {
        left: usize,
        right: usize,
    },
}

impl fmt::Display for RoughSigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DimensionOutOfBounds { observed, max } => {
                write!(f, "rough-path dimension {observed} outside 1..={max}")
            }
            Self::InsufficientPoints { observed } => {
                write!(f, "rough-path requires >= 2 points (got {observed})")
            }
            Self::RaggedPath {
                point_idx,
                expected,
                observed,
            } => write!(
                f,
                "ragged trajectory at index {point_idx}: expected {expected} channels, got {observed}"
            ),
            Self::NonFiniteSample { point_idx, channel } => {
                write!(
                    f,
                    "non-finite sample at point {point_idx} channel {channel}"
                )
            }
            Self::DimensionMismatch { left, right } => {
                write!(f, "signature dimension mismatch: {left} vs {right}")
            }
        }
    }
}

impl std::error::Error for RoughSigError {}

/// Truncated Level-3 tensor algebra signature `(1, S^{(1)}, S^{(2)}, S^{(3)})`.
#[derive(Debug, Clone, PartialEq)]
pub struct RoughSignature {
    pub dim: usize,
    /// Level-1 increment vector `d`.
    pub s1: Vec<f64>,
    /// Level-2 iterated integral matrix `d x d` (row-major).
    pub s2: Vec<f64>,
    /// Level-3 iterated integral tensor `d x d x d` (row-major).
    pub s3: Vec<f64>,
}

impl RoughSignature {
    /// Identity signature for a zero-length path in `R^dim`.
    #[must_use]
    pub fn identity(dim: usize) -> Self {
        Self {
            dim,
            s1: vec![0.0; dim],
            s2: vec![0.0; dim * dim],
            s3: vec![0.0; dim * dim * dim],
        }
    }

    /// Exact Level-3 signature of a single linear segment `dx in R^dim`:
    /// `S^{(1)}_i = dx_i`, `S^{(2)}_{ij} = dx_i dx_j / 2!`, `S^{(3)}_{ijk} = dx_i dx_j dx_k / 3!`.
    #[must_use]
    pub fn from_segment(dx: &[f64]) -> Self {
        let d = dx.len();
        let s1 = dx.to_vec();
        let mut s2 = vec![0.0; d * d];
        let mut s3 = vec![0.0; d * d * d];
        for i in 0..d {
            for j in 0..d {
                let prod2 = dx[i] * dx[j];
                s2[i * d + j] = 0.5 * prod2;
                for k in 0..d {
                    s3[(i * d + j) * d + k] = (prod2 * dx[k]) / 6.0;
                }
            }
        }
        Self { dim: d, s1, s2, s3 }
    }

    /// Signed Lévy area `A_{ij} = 0.5 * (S^{(2)}_{ij} - S^{(2)}_{ji})`, capturing rotational
    /// phase lead/lag between channels `i` and `j`.
    #[must_use]
    pub fn levy_area(&self, i: usize, j: usize) -> f64 {
        let d = self.dim;
        if i >= d || j >= d || self.s2.len() != d.saturating_mul(d) {
            return f64::NAN;
        }
        let a = self.s2[i * d + j];
        let b = self.s2[j * d + i];
        let diff = a - b;
        if diff.is_finite() {
            0.5 * diff
        } else {
            0.5 * a - 0.5 * b
        }
    }

    /// Maximum absolute Lévy area across all channel pairs `(i < j)`.
    ///
    /// Propagates `NaN` if `self.s2` has wrong length or contains any non-finite entry.
    #[must_use]
    pub fn max_abs_levy_area(&self) -> f64 {
        let d = self.dim;
        if self.s2.len() != d.saturating_mul(d) || self.s2.iter().any(|v| !v.is_finite()) {
            return f64::NAN;
        }
        let mut worst = 0.0_f64;
        for i in 0..d {
            for j in (i + 1)..d {
                let area = self.levy_area(i, j).abs();
                if area.is_nan() {
                    return f64::NAN;
                }
                if area > worst {
                    worst = area;
                }
            }
        }
        worst
    }

    fn validate_shapes(&self) -> Result<(), RoughSigError> {
        let d = self.dim;
        let expected2 = d.saturating_mul(d);
        let expected3 = expected2.saturating_mul(d);
        if self.s1.len() != d {
            return Err(RoughSigError::DimensionMismatch {
                left: d,
                right: self.s1.len(),
            });
        }
        if self.s2.len() != expected2 {
            return Err(RoughSigError::DimensionMismatch {
                left: expected2,
                right: self.s2.len(),
            });
        }
        if self.s3.len() != expected3 {
            return Err(RoughSigError::DimensionMismatch {
                left: expected3,
                right: self.s3.len(),
            });
        }
        Ok(())
    }
}

/// Exact Chen tensor product `Sig(X * Y) = Sig(X) \otimes Sig(Y)` truncated at Level 3.
pub fn chen_multiply(
    a: &RoughSignature,
    b: &RoughSignature,
) -> Result<RoughSignature, RoughSigError> {
    if a.dim != b.dim {
        return Err(RoughSigError::DimensionMismatch {
            left: a.dim,
            right: b.dim,
        });
    }
    a.validate_shapes()?;
    b.validate_shapes()?;
    let d = a.dim;
    let mut s1 = vec![0.0; d];
    let mut s2 = vec![0.0; d * d];
    let mut s3 = vec![0.0; d * d * d];

    for i in 0..d {
        s1[i] = a.s1[i] + b.s1[i];
    }
    for i in 0..d {
        for j in 0..d {
            let idx2 = i * d + j;
            s2[idx2] = a.s2[idx2] + a.s1[i] * b.s1[j] + b.s2[idx2];
        }
    }
    for i in 0..d {
        for j in 0..d {
            let ij = i * d + j;
            for k in 0..d {
                let jk = j * d + k;
                let ijk = ij * d + k;
                s3[ijk] = a.s3[ijk] + a.s2[ij] * b.s1[k] + a.s1[i] * b.s2[jk] + b.s3[ijk];
            }
        }
    }
    Ok(RoughSignature { dim: d, s1, s2, s3 })
}

/// Compute the truncated Level-3 Rough-Path Signature of a piecewise-linear path (`1 <= d <= 6`).
pub fn compute_level3_signature(path: &[Vec<f64>]) -> Result<RoughSignature, RoughSigError> {
    if path.len() < 2 {
        return Err(RoughSigError::InsufficientPoints {
            observed: path.len(),
        });
    }
    let d = path[0].len();
    if d == 0 || d > MAX_ROUGH_DIM {
        return Err(RoughSigError::DimensionOutOfBounds {
            observed: d,
            max: MAX_ROUGH_DIM,
        });
    }
    for (p_idx, pt) in path.iter().enumerate() {
        if pt.len() != d {
            return Err(RoughSigError::RaggedPath {
                point_idx: p_idx,
                expected: d,
                observed: pt.len(),
            });
        }
        for (c_idx, &v) in pt.iter().enumerate() {
            if !v.is_finite() {
                return Err(RoughSigError::NonFiniteSample {
                    point_idx: p_idx,
                    channel: c_idx,
                });
            }
        }
    }

    let mut acc = RoughSignature::identity(d);
    let mut dx = vec![0.0; d];
    for t in 1..path.len() {
        for c in 0..d {
            dx[c] = path[t][c] - path[t - 1][c];
            if !dx[c].is_finite() {
                return Err(RoughSigError::NonFiniteSample {
                    point_idx: t,
                    channel: c,
                });
            }
        }
        let seg = RoughSignature::from_segment(&dx);
        acc = chen_multiply(&acc, &seg)?;
        if acc.s1.iter().any(|v| !v.is_finite())
            || acc.s2.iter().any(|v| !v.is_finite())
            || acc.s3.iter().any(|v| !v.is_finite())
        {
            return Err(RoughSigError::NonFiniteSample {
                point_idx: t,
                channel: 0,
            });
        }
    }
    Ok(acc)
}

/// Euclidean L2 distance across Level-1, Level-2, and Level-3 signature coordinates.
pub fn signature_distance(a: &RoughSignature, b: &RoughSignature) -> Result<f64, RoughSigError> {
    if a.dim != b.dim {
        return Err(RoughSigError::DimensionMismatch {
            left: a.dim,
            right: b.dim,
        });
    }
    a.validate_shapes()?;
    b.validate_shapes()?;
    let diffs =
        a.s1.iter()
            .zip(b.s1.iter())
            .chain(a.s2.iter().zip(b.s2.iter()))
            .chain(a.s3.iter().zip(b.s3.iter()));
    let mut max_abs = 0.0_f64;
    let mut use_half_scale = false;
    let mut has_inf = false;
    for (&x, &y) in diffs.clone() {
        let d = x - y;
        if d.is_nan() {
            return Ok(f64::NAN);
        }
        if d.is_infinite() {
            let h = 0.5 * x - 0.5 * y;
            if h.is_nan() {
                return Ok(f64::NAN);
            }
            if h.is_infinite() {
                has_inf = true;
            } else {
                use_half_scale = true;
                max_abs = max_abs.max(h.abs());
            }
        } else if !use_half_scale {
            max_abs = max_abs.max(d.abs());
        }
    }
    if has_inf {
        return Ok(f64::INFINITY);
    }
    if use_half_scale {
        let mut max_half = 0.0_f64;
        for (&x, &y) in diffs.clone() {
            max_half = max_half.max((0.5 * x - 0.5 * y).abs());
        }
        if max_half == 0.0 {
            return Ok(0.0);
        }
        let scaled_sq: f64 = diffs
            .map(|(&x, &y)| {
                let d = (0.5 * x - 0.5 * y) / max_half;
                d * d
            })
            .sum();
        return Ok(2.0 * max_half * scaled_sq.sqrt());
    }
    if max_abs == 0.0 {
        return Ok(0.0);
    }
    let scaled_sq: f64 = diffs
        .map(|(&x, &y)| {
            let d = (x - y) / max_abs;
            d * d
        })
        .sum();
    Ok(max_abs * scaled_sq.sqrt())
}
