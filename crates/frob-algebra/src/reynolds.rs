//! Reynolds isotypic projectors and runtime equivariance defect detection (`RCB-07B`, Lever M5).

use crate::dense::{AlgebraError, DenseMatrix};
use crate::group::{GroupAction, SignedPermOp, check_workspace};

/// Default equivariance defect threshold (`delta_sym > 1e-11` triggers dense bypass).
pub const DEFAULT_SYMMETRY_TOL: f64 = 1e-11;

/// Execution mode chosen by the Reynolds equivariance gate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ReynoldsMode {
    /// Matrix satisfied equivariance (`delta_sym <= tol`); solved blockwise in isotypic basis.
    IsotypicReduced { delta_sym: f64, block_count: usize },
    /// The equivariance or numerical checks did not license a reduced
    /// solve, or the caller explicitly selected the reference path.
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
    action.validate()?;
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
        // Frobenius norm is invariant under the orthogonal row
        // permutation. Evaluate (rho^T M rho - M) without dense rho.
        let mut rel = 0.0_f64;
        for (i, &row) in op.perm.iter().enumerate() {
            for (j, &col) in op.perm.iter().enumerate() {
                let left = f64::from(op.signs[i] * op.signs[j]) * m.get(row, col);
                let right = m.get(i, j);
                if left != right {
                    // Subtract first to preserve nearby values. Opposite
                    // large values can overflow even with a finite norm.
                    // hypot also preserves a tiny mismatch at tolerance 0.
                    let diff = left - right;
                    let scaled = if diff.is_finite() {
                        diff / denom
                    } else {
                        left / denom - right / denom
                    };
                    rel = rel.hypot(scaled);
                }
            }
        }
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
pub(crate) fn orthonormal_basis_from_projector(p: &DenseMatrix, tol: f64) -> (DenseMatrix, usize) {
    let n = p.rows();
    let mut cols: Vec<Vec<f64>> = Vec::new();
    for j in 0..n {
        let mut v: Vec<f64> = (0..n).map(|i| p.get(i, j)).collect();
        // Reorthogonalize before normalizing nearly dependent columns.
        for _ in 0..2 {
            for q in &cols {
                let dot: f64 = v.iter().zip(q.iter()).map(|(&a, &b)| a * b).sum();
                for (vi, &qi) in v.iter_mut().zip(q.iter()) {
                    *vi -= dot * qi;
                }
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

/// Construct the nonzero central projectors
/// `P_chi = (dim(chi)/|G|) sum_g chi(g^-1) rho(g)`. These real characters
/// are invariant under inversion. C2 and Klein labels are unchanged.
/// For Dn, the old `complement_2d` is split into alternating characters
/// (even n) and one `plane-k` per distinct nonzero frequency below n/2.
pub fn reynolds_projectors(action: &GroupAction) -> Result<Vec<IsotypicProjector>, AlgebraError> {
    let mut out = Vec::new();
    visit_projectors(action, |_, p| {
        out.push(p);
        Ok(())
    })?;
    Ok(out)
}

/// Real isotypic projectors on a rotation-only subgroup, with one
/// signed permutation per power of the generator, starting at identity.
/// Unlike the real-type dihedral planes, conjugate character pairs here
/// have a complex commutant. The pair's weights already sum χ and χ̄:
/// there is no further degree-two multiplier and no Schur factor reuse.
pub fn cyclic_projectors(ops: &[SignedPermOp]) -> Result<Vec<IsotypicProjector>, AlgebraError> {
    let n = ops.len();
    if !(3..=12).contains(&n) {
        return Err(AlgebraError::InvalidGroupOrder(n));
    }
    let dim = ops[0].perm.len();
    check_workspace(dim, dim, 3)?;
    for op in ops {
        if op.perm.len() != dim || op.signs.len() != dim {
            return Err(AlgebraError::InvalidRepresentation(
                "cyclic action dimensions differ".into(),
            ));
        }
        SignedPermOp::new(op.perm.clone(), op.signs.clone())?;
    }
    if ops[0] != SignedPermOp::identity(dim) {
        return Err(AlgebraError::InvalidRepresentation(
            "cyclic action requires identity first".into(),
        ));
    }
    let generator = &ops[1];
    for (j, op) in ops.iter().enumerate() {
        let next = &ops[(j + 1) % n];
        for (i, &r) in op.perm.iter().enumerate() {
            if next.perm[i] != generator.perm[r]
                || next.signs[i] != op.signs[i] * generator.signs[r]
            {
                return Err(AlgebraError::InvalidRepresentation(
                    "incorrect cyclic power or inverse sign".into(),
                ));
            }
        }
    }
    let mut out = Vec::new();
    let mut rank = 0;
    for k in 0..=n / 2 {
        check_workspace(dim, dim, out.len() + 3)?;
        let paired = k != 0 && 2 * k != n;
        let mut p = DenseMatrix::zeros(dim, dim);
        for (j, op) in ops.iter().enumerate() {
            let weight = if paired {
                let phase = k * j % n;
                2.0 * (std::f64::consts::TAU * phase.min(n - phase) as f64 / n as f64).cos()
            } else if k == 0 || j.is_multiple_of(2) {
                1.0
            } else {
                -1.0
            };
            for (i, &r) in op.perm.iter().enumerate() {
                p.set(r, i, p.get(r, i) + weight * f64::from(op.signs[i]));
            }
        }
        let p = p.scale(1.0 / n as f64);
        let trace = (0..dim).map(|i| p.get(i, i)).sum::<f64>();
        let (basis, subspace_dim) = orthonormal_basis_from_projector(&p, 1e-10);
        if (paired && !subspace_dim.is_multiple_of(2))
            || (trace - subspace_dim as f64).abs() > 1e-10 * dim as f64
        {
            return Err(AlgebraError::InvalidRepresentation(
                "unstable cyclic projector rank".into(),
            ));
        }
        if subspace_dim != 0 {
            rank += subspace_dim;
            let irrep_name = if paired {
                format!("pair-{k}")
            } else if k == 0 {
                "trivial".into()
            } else {
                "alternating".into()
            };
            out.push(IsotypicProjector {
                irrep_name,
                projector: p,
                basis,
                subspace_dim,
            });
        }
    }
    if rank != dim {
        return Err(AlgebraError::DimensionMismatch {
            expected: dim,
            observed: rank,
        });
    }
    Ok(out)
}

/// Keep the typed frequency available to solvers without changing the
/// public projector struct or making callers parse a display label.
pub(crate) fn visit_projectors(
    action: &GroupAction,
    mut visit: impl FnMut(Option<usize>, IsotypicProjector) -> Result<(), AlgebraError>,
) -> Result<(), AlgebraError> {
    action.validate()?;
    let dim = action.dim;
    if dim == 0 {
        return Ok(());
    }
    let mut rank = 0;
    let mut count = 0;
    for chi in action.group.real_characters()? {
        // Retained projectors plus bases and column workspace.
        check_workspace(dim, dim, count + 3)?;
        let degree = if chi.frequency.is_some() { 2 } else { 1 };
        let mut p = DenseMatrix::zeros(dim, dim);
        for (&weight, op) in chi.values.iter().zip(&action.ops) {
            if weight != 0.0 {
                for (i, &dst) in op.perm.iter().enumerate() {
                    p.set(dst, i, p.get(dst, i) + weight * f64::from(op.signs[i]));
                }
            }
        }
        let p = p.scale(degree as f64 / action.ops.len() as f64);
        let trace = (0..dim).map(|i| p.get(i, i)).sum::<f64>();
        let (basis, subspace_dim) = orthonormal_basis_from_projector(&p, 1e-10);
        if !subspace_dim.is_multiple_of(degree)
            || (trace - subspace_dim as f64).abs() > 1e-10 * dim as f64
        {
            return Err(AlgebraError::InvalidRepresentation(format!(
                "unstable projector rank for {}",
                chi.name
            )));
        }
        if subspace_dim != 0 {
            rank += subspace_dim;
            count += 1;
            visit(
                chi.frequency,
                IsotypicProjector {
                    irrep_name: chi.name,
                    projector: p,
                    basis,
                    subspace_dim,
                },
            )?;
        }
    }
    if rank != dim {
        return Err(AlgebraError::DimensionMismatch {
            expected: dim,
            observed: rank,
        });
    }
    Ok(())
}
