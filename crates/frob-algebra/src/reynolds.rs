//! Reynolds isotypic projectors and runtime equivariance defect detection (`RCB-07B`, Lever M5).

use crate::dense::{AlgebraError, DenseMatrix};
use crate::group::GroupAction;

/// Default equivariance defect threshold (`delta_sym > 1e-11` triggers dense bypass).
pub const DEFAULT_SYMMETRY_TOL: f64 = 1e-11;

/// Execution mode chosen by the Reynolds equivariance gate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ReynoldsMode {
    /// Matrix satisfied equivariance (`delta_sym <= tol`); solved blockwise in isotypic basis.
    IsotypicReduced { delta_sym: f64, block_count: usize },
    /// Matrix violated equivariance (`delta_sym > tol`); transparently bypassed to dense solve.
    DenseBypass { delta_sym: f64 },
}

/// One orthogonal isotypic projector `P_chi` and its orthonormal column basis `Q_chi`.
#[derive(Debug, Clone, PartialEq)]
pub struct IsotypicProjector {
    pub irrep_name: String,
    pub projector: DenseMatrix,
    /// Orthonormal columns `Q` (`dim x rank`) spanning `im(P_chi)`.
    pub basis: DenseMatrix,
    pub subspace_dim: usize,
}

/// Compute exact runtime equivariance defect:
/// `delta_sym(M) = max_{g in G} ||M rho(g) - rho(g) M||_F / max(||M||_F, 1.0)`.
pub fn equivariance_defect(m: &DenseMatrix, action: &GroupAction) -> Result<f64, AlgebraError> {
    if m.rows() != action.dim || m.cols() != action.dim {
        let observed = if m.rows() != action.dim {
            m.rows()
        } else {
            m.cols()
        };
        return Err(AlgebraError::DimensionMismatch {
            expected: action.dim,
            observed,
        });
    }
    let m_norm = m.frobenius_norm();
    if !m_norm.is_finite() {
        return Ok(f64::NAN);
    }
    let denom = m_norm.max(1.0);
    let mut worst = 0.0_f64;
    for op in &action.ops {
        let rg = op.to_matrix();
        let lhs = m.matmul(&rg)?;
        let rhs = rg.matmul(m)?;
        let comm = lhs.sub(&rhs)?;
        let rel = comm.frobenius_norm() / denom;
        if !rel.is_finite() {
            return Ok(f64::NAN);
        }
        if rel > worst {
            worst = rel;
        }
    }
    Ok(worst)
}

/// Extract an orthonormal basis (modified Gram-Schmidt) for the column space of a symmetric projector.
fn orthonormal_basis_from_projector(p: &DenseMatrix, tol: f64) -> (DenseMatrix, usize) {
    let n = p.rows();
    let mut cols: Vec<Vec<f64>> = Vec::new();
    for j in 0..n {
        let mut v: Vec<f64> = (0..n).map(|i| p.get(i, j)).collect();
        for q in &cols {
            let dot: f64 = v.iter().zip(q.iter()).map(|(&a, &b)| a * b).sum();
            for (vi, &qi) in v.iter_mut().zip(q.iter()) {
                *vi -= dot * qi;
            }
        }
        let norm = v.iter().map(|&x| x * x).sum::<f64>().sqrt();
        if norm > tol {
            for vi in &mut v {
                *vi /= norm;
            }
            cols.push(v);
        }
    }
    let k = cols.len();
    let mut q = DenseMatrix::zeros(n, k);
    for (c, col) in cols.iter().enumerate() {
        for (r, &val) in col.iter().enumerate() {
            q.set(r, c, val);
        }
    }
    (q, k)
}

/// Construct orthogonal Reynolds projectors `P_chi = (1/|G|) sum_g chi(g) rho(g)` plus any
/// orthogonal complement block (for higher-dimensional irreps of non-abelian `D_n`), ensuring
/// `sum_k P_k == I` identically.
pub fn reynolds_projectors(action: &GroupAction) -> Result<Vec<IsotypicProjector>, AlgebraError> {
    let order = action.group.order()?;
    let inv_g = 1.0 / (order as f64);
    let chars = action.group.one_dim_characters()?;
    let mats: Vec<DenseMatrix> = action
        .ops
        .iter()
        .map(super::group::SignedPermOp::to_matrix)
        .collect();

    let mut out = Vec::new();
    let mut sum_p = DenseMatrix::zeros(action.dim, action.dim);
    for (name, chi) in chars {
        let mut p = DenseMatrix::zeros(action.dim, action.dim);
        for (&c_g, rg) in chi.iter().zip(mats.iter()) {
            p = p.add(&rg.scale(c_g * inv_g))?;
        }
        let (basis, subspace_dim) = orthonormal_basis_from_projector(&p, 1e-10);
        if subspace_dim > 0 {
            sum_p = sum_p.add(&p)?;
            out.push(IsotypicProjector {
                irrep_name: name.to_owned(),
                projector: p,
                basis,
                subspace_dim,
            });
        }
    }

    // Orthogonal complement block for any non-1D irreps (e.g. 2D irreps in D_n, n >= 3)
    let rem = DenseMatrix::identity(action.dim).sub(&sum_p)?;
    if rem.frobenius_norm() > 1e-10 {
        let (basis, subspace_dim) = orthonormal_basis_from_projector(&rem, 1e-10);
        if subspace_dim > 0 {
            out.push(IsotypicProjector {
                irrep_name: "complement_2d".to_owned(),
                projector: rem,
                basis,
                subspace_dim,
            });
        }
    }

    Ok(out)
}
