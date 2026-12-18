//! Block-diagonal isotypic linear solver with transparent dense bypass (`RCB-07B`, Lever M5).

use crate::dense::{AlgebraError, DenseMatrix, solve_dense};
use crate::group::GroupAction;
use crate::reynolds::{ReynoldsMode, equivariance_defect, reynolds_projectors};

/// Result of solving `M x = b` through the Reynolds equivariance dispatcher.
#[derive(Debug, Clone, PartialEq)]
pub struct IsotypicBlockSolve {
    pub x: Vec<f64>,
    pub mode: ReynoldsMode,
    pub block_dims: Vec<usize>,
}

/// Solve `M x = b` using Reynolds isotypic block decomposition when `delta_sym(M) <= tol`;
/// automatically bypass to exact dense Gaussian elimination when `delta_sym(M) > tol`.
pub fn solve_isotypic_or_bypass(
    m: &DenseMatrix,
    b: &[f64],
    action: &GroupAction,
    tol: f64,
) -> Result<IsotypicBlockSolve, AlgebraError> {
    let delta_sym = equivariance_defect(m, action)?;
    if b.len() != action.dim {
        return Err(AlgebraError::DimensionMismatch {
            expected: action.dim,
            observed: b.len(),
        });
    }
    if !tol.is_finite() || tol < 0.0 || !delta_sym.is_finite() || delta_sym > tol {
        let x = solve_dense(m, b)?;
        return Ok(IsotypicBlockSolve {
            x,
            mode: ReynoldsMode::DenseBypass { delta_sym },
            block_dims: vec![m.rows()],
        });
    }

    let projectors = reynolds_projectors(action)?;
    let mut x = vec![0.0; action.dim];
    let mut block_dims = Vec::with_capacity(projectors.len());

    for proj in &projectors {
        let qt = proj.basis.transpose();
        let m_block = qt.matmul(m)?.matmul(&proj.basis)?;
        let b_block = qt.matvec(b)?;
        let y_block = solve_dense(&m_block, &b_block)?;
        let contrib = proj.basis.matvec(&y_block)?;
        for (xi, &ci) in x.iter_mut().zip(contrib.iter()) {
            *xi += ci;
        }
        block_dims.push(proj.subspace_dim);
    }

    Ok(IsotypicBlockSolve {
        x,
        mode: ReynoldsMode::IsotypicReduced {
            delta_sym,
            block_count: block_dims.len(),
        },
        block_dims,
    })
}
