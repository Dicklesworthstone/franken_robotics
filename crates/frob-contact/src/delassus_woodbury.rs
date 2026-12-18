//! Exact Sherman-Morrison-Woodbury rank-1 inverse update for active-set Delassus matrices (`RCB-07B`).

use std::fmt;

use frob_algebra::{AlgebraError, DenseMatrix};

/// Errors during active-set Delassus updates.
#[derive(Debug, Clone, PartialEq)]
pub enum WoodburyError {
    Algebra(AlgebraError),
    SingularUpdate { denom: f64 },
}

impl fmt::Display for WoodburyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Algebra(e) => write!(f, "Delassus algebra error: {e}"),
            Self::SingularUpdate { denom } => {
                write!(f, "singular Sherman-Morrison denominator: {denom:e}")
            }
        }
    }
}

impl std::error::Error for WoodburyError {}

/// Given `a_inv = A^{-1}` (`n x n`), compute `(A + u v^T)^{-1}` via the exact
/// Sherman-Morrison-Woodbury identity:
/// `(A + u v^T)^{-1} = A^{-1} - (A^{-1} u v^T A^{-1}) / (1 + v^T A^{-1} u)`.
pub fn woodbury_rank1_update(
    a_inv: &DenseMatrix,
    u: &[f64],
    v: &[f64],
) -> Result<DenseMatrix, WoodburyError> {
    let n = a_inv.rows();
    if a_inv.cols() != n || u.len() != n || v.len() != n {
        return Err(WoodburyError::Algebra(AlgebraError::DimensionMismatch {
            expected: n,
            observed: u.len().min(v.len()),
        }));
    }
    let ainv_u = a_inv.matvec(u).map_err(WoodburyError::Algebra)?;
    let vt_ainv = a_inv
        .transpose()
        .matvec(v)
        .map_err(WoodburyError::Algebra)?;
    let v_ainv_u: f64 = v.iter().zip(ainv_u.iter()).map(|(&vi, &ui)| vi * ui).sum();
    let denom = 1.0 + v_ainv_u;
    if !denom.is_finite() || denom.abs() < 1e-14 {
        return Err(WoodburyError::SingularUpdate { denom });
    }
    let mut out = a_inv.clone();
    for (i, &au_i) in ainv_u.iter().enumerate() {
        for (j, &va_j) in vt_ainv.iter().enumerate() {
            let delta = (au_i * va_j) / denom;
            out.set(i, j, out.get(i, j) - delta);
        }
    }
    Ok(out)
}
