//! Block-diagonal isotypic linear solver with transparent dense bypass (`RCB-07B`, Lever M5).

use std::sync::OnceLock;

use crate::dense::{
    AlgebraError, DenseMatrix, PivotedLu, PreparedDense, check_original, finite_vector,
};
use crate::group::{FiniteGroup, GroupAction, SignedPermOp, check_workspace};
use crate::reynolds::{
    IsotypicProjector, ReynoldsMode, equivariance_defect, orthonormal_basis_from_projector,
    visit_projectors,
};

/// Result of solving `M x = b` through the Reynolds equivariance dispatcher.
#[derive(Debug, Clone, PartialEq)]
pub struct IsotypicBlockSolve {
    pub x: Vec<f64>,
    pub mode: ReynoldsMode,
    /// Legacy isotypic ranks, or the original dimension on dense bypass.
    /// A plane of rank 2m uses a single m by m numeric factor.
    pub block_dims: Vec<usize>,
}

/// Callers with an active KILL-MARROW-BLOCKS select the reference path.
/// The compute plane never reads mutable process or registry state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockPolicy {
    Checked,
    ReferenceOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DenseReason {
    ReferenceOnly,
    InvalidTolerance,
    Commutator,
    Basis,
    Reconstruction,
    Conditioning,
    Residual,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CheckedSolve {
    pub solution: IsotypicBlockSolve,
    pub backward_error: f64,
    pub fallback: Option<DenseReason>,
}

#[derive(Debug)]
struct Mode {
    plus: DenseMatrix,
    minus: Option<DenseMatrix>,
}

impl Mode {
    fn families(&self) -> impl Iterator<Item = &DenseMatrix> {
        std::iter::once(&self.plus).chain(self.minus.as_ref())
    }

    fn rank(&self) -> usize {
        self.plus.cols() * if self.minus.is_some() { 2 } else { 1 }
    }
}

// Apply a previously validated source-to-destination signed permutation
// to all columns. No dense group operator is materialized.
fn act(op: &SignedPermOp, q: &DenseMatrix) -> DenseMatrix {
    let mut out = DenseMatrix::zeros(q.rows(), q.cols());
    for (src, (&dst, &sign)) in op.perm.iter().zip(&op.signs).enumerate() {
        for j in 0..q.cols() {
            out.set(dst, j, f64::from(sign) * q.get(src, j));
        }
    }
    out
}

fn basis_error() -> AlgebraError {
    AlgebraError::InvalidRepresentation("unstable real mode alignment".into())
}

fn check_pair(
    action: &GroupAction,
    k: usize,
    plus: &DenseMatrix,
    minus: &DenseMatrix,
) -> Result<(), AlgebraError> {
    let FiniteGroup::Dn(n) = action.group else {
        return Err(basis_error());
    };
    let (s, c) = (std::f64::consts::TAU * k as f64 / n as f64).sin_cos();
    // These relations catch a channel permutation or sign error even if
    // a scalar test matrix happens to commute with the mispaired columns.
    for (q, partner, sine, sign) in [(plus, minus, s, 1.0), (minus, plus, -s, -1.0)] {
        let rotation = act(&action.ops[1], q);
        let reflection = act(&action.ops[n], q);
        for i in 0..q.rows() {
            for j in 0..q.cols() {
                let r = rotation.get(i, j) - c * q.get(i, j) - sine * partner.get(i, j);
                let t = reflection.get(i, j) - sign * q.get(i, j);
                if !r.is_finite() || !t.is_finite() || r.abs().max(t.abs()) > 1e-10 {
                    return Err(basis_error());
                }
            }
        }
    }
    Ok(())
}

fn align(
    action: &GroupAction,
    k: Option<usize>,
    p: IsotypicProjector,
) -> Result<Mode, AlgebraError> {
    let Some(k) = k else {
        return Ok(Mode {
            plus: p.basis,
            minus: None,
        });
    };
    let FiniteGroup::Dn(n) = action.group else {
        return Err(basis_error());
    };
    // On the k-plane P commutes with the reflection S. (I+S)P/2
    // selects one coordinate per copy, and J=(R-R^-1)/(2 sin theta)
    // sends it isometrically to its partner since SJS=-J and J^2=-I.
    let even = p
        .projector
        .add(&act(&action.ops[n], &p.projector))?
        .scale(0.5);
    let (plus, m) = orthonormal_basis_from_projector(&even, 1e-10);
    if m * 2 != p.subspace_dim {
        return Err(basis_error());
    }
    let sine = (std::f64::consts::TAU * k as f64 / n as f64).sin();
    let minus = act(&action.ops[1], &plus)
        .sub(&act(&action.ops[n - 1], &plus))?
        .scale(0.5 / sine);
    check_pair(action, k, &plus, &minus)?;
    Ok(Mode {
        plus,
        minus: Some(minus),
    })
}

fn modes(action: &GroupAction) -> Result<Vec<Mode>, AlgebraError> {
    check_workspace(action.dim, action.dim, 8)?;
    let mut modes = Vec::new();
    visit_projectors(action, |frequency, p| {
        modes.push(align(action, frequency, p)?);
        Ok(())
    })?;
    let families: Vec<_> = modes.iter().flat_map(Mode::families).collect();
    for (a, q) in families.iter().enumerate() {
        let transpose = q.transpose();
        for (b, r) in families[..=a].iter().enumerate() {
            let mut gram = transpose.matmul(r)?;
            if a == b {
                for i in 0..q.cols() {
                    gram.set(i, i, gram.get(i, i) - 1.0);
                }
            }
            let defect = gram.frobenius_norm();
            if !defect.is_finite() || defect > 1e-10 {
                return Err(basis_error());
            }
        }
    }
    Ok(modes)
}

/// Reuse a validated action's orthonormal basis across different matrices.
/// Its immutable borrow rules out replacing a sign, label or generator.
#[derive(Debug)]
pub struct PreparedAction<'g> {
    action: &'g GroupAction,
    modes: OnceLock<Result<Vec<Mode>, AlgebraError>>,
}

impl<'g> PreparedAction<'g> {
    pub fn new(action: &'g GroupAction) -> Result<Self, AlgebraError> {
        action.validate()?;
        Ok(Self {
            action,
            modes: OnceLock::new(),
        })
    }

    pub fn prepare<'a>(
        &'a self,
        m: &'a DenseMatrix,
        tol: f64,
    ) -> Result<PreparedSolve<'a>, AlgebraError> {
        self.prepare_with_policy(m, tol, BlockPolicy::Checked)
    }

    pub fn prepare_with_policy<'a>(
        &'a self,
        m: &'a DenseMatrix,
        tol: f64,
        policy: BlockPolicy,
    ) -> Result<PreparedSolve<'a>, AlgebraError> {
        let delta_sym = equivariance_defect(m, self.action)?;
        let norm = m.frobenius_norm();
        let reduction = if policy == BlockPolicy::ReferenceOnly {
            Err(DenseReason::ReferenceOnly)
        } else if !tol.is_finite() || tol < 0.0 {
            Err(DenseReason::InvalidTolerance)
        } else if !delta_sym.is_finite() || delta_sym > tol {
            Err(DenseReason::Commutator)
        } else {
            self.modes
                .get_or_init(|| modes(self.action))
                .as_ref()
                .map_err(|_| DenseReason::Basis)
                .and_then(|basis| reduce(m, norm, basis))
        };
        let prepared = PreparedSolve {
            m,
            norm,
            delta_sym,
            reduction,
            dense: OnceLock::new(),
        };
        if prepared.reduction.is_err() {
            prepared.dense()?;
        }
        Ok(prepared)
    }
}

#[derive(Debug)]
struct Factor<'a> {
    mode: &'a Mode,
    lu: PivotedLu,
}

fn reduce<'a>(
    m: &DenseMatrix,
    norm: f64,
    modes: &'a [Mode],
) -> Result<Vec<Factor<'a>>, DenseReason> {
    if m.rows() != 0 && norm == 0.0 {
        return Err(DenseReason::Conditioning);
    }
    let mut factors = Vec::with_capacity(modes.len());
    let mut inverse = 0.0_f64;
    let mut defect = 0.0_f64;
    for mode in modes {
        let mismatch = |_| DenseReason::Reconstruction;
        let image = m.matmul(&mode.plus).map_err(mismatch)?;
        let block = mode.plus.transpose().matmul(&image).map_err(mismatch)?;
        // In a complete orthogonal basis M Q_i = Q_i A verifies all
        // off-diagonal zeros AND equality of both diagonal copies of A.
        let residual = |q: &DenseMatrix, actual: &DenseMatrix| -> Result<f64, DenseReason> {
            let projected = q.matmul(&block).map_err(mismatch)?;
            Ok(actual.sub(&projected).map_err(mismatch)?.frobenius_norm() / norm)
        };
        defect = defect.hypot(residual(&mode.plus, &image)?);
        if let Some(minus) = &mode.minus {
            defect = defect.hypot(residual(minus, &m.matmul(minus).map_err(mismatch)?)?);
        }
        if !defect.is_finite() || defect > 1e-10 {
            return Err(DenseReason::Reconstruction);
        }
        let lu = PivotedLu::factor(block).map_err(|_| DenseReason::Conditioning)?;
        let inv = lu.inverse_norm().map_err(|_| DenseReason::Conditioning)?;
        for _ in mode.families() {
            inverse = inverse.hypot(inv);
        }
        factors.push(Factor { mode, lu });
    }
    let condition = norm * inverse;
    if !condition.is_finite() || condition > 1e10 || condition * defect > 1e-9 {
        return Err(DenseReason::Conditioning);
    }
    Ok(factors)
}

/// One immutable f64 matrix and its checked factorization. Only the RHS
/// varies. At most one additional dense factorization is kept for fallback.
#[derive(Debug)]
pub struct PreparedSolve<'a> {
    m: &'a DenseMatrix,
    norm: f64,
    delta_sym: f64,
    reduction: Result<Vec<Factor<'a>>, DenseReason>,
    dense: OnceLock<Result<PreparedDense<'a>, AlgebraError>>,
}

impl<'a> PreparedSolve<'a> {
    fn dense(&self) -> Result<&PreparedDense<'a>, AlgebraError> {
        self.dense
            .get_or_init(|| PreparedDense::new(self.m))
            .as_ref()
            .map_err(Clone::clone)
    }

    /// Sizes of the actual stored factors. Includes the dense backup
    /// only after its first use, including a per-RHS numerical fallback.
    #[must_use]
    pub fn factor_dims(&self) -> Vec<usize> {
        let mut dims = Vec::new();
        if let Ok(factors) = &self.reduction {
            dims.extend(factors.iter().map(|f| f.mode.plus.cols()));
        }
        if matches!(self.dense.get(), Some(Ok(_))) {
            dims.push(self.m.rows());
        }
        dims
    }

    fn reduced(&self, b: &[f64], factors: &[Factor<'_>]) -> Result<(Vec<f64>, f64), AlgebraError> {
        let mut x = vec![0.0; self.m.rows()];
        for factor in factors {
            for q in factor.mode.families() {
                let mut rhs = vec![0.0; q.cols()];
                for (i, &v) in b.iter().enumerate() {
                    for (j, r) in rhs.iter_mut().enumerate() {
                        *r += q.get(i, j) * v;
                    }
                }
                let y = factor.lu.solve(&rhs)?;
                for (i, xi) in x.iter_mut().enumerate() {
                    for (j, &v) in y.iter().enumerate() {
                        *xi += q.get(i, j) * v;
                    }
                }
            }
        }
        let error = check_original(self.m, self.norm, &x, b)?;
        Ok((x, error))
    }

    pub fn solve(&self, b: &[f64]) -> Result<CheckedSolve, AlgebraError> {
        finite_vector(b, self.m.rows())?;
        let delta_sym = self.delta_sym;
        let reason = match &self.reduction {
            Err(reason) => *reason,
            Ok(factors) => match self.reduced(b, factors) {
                Ok((x, backward_error)) => {
                    return Ok(CheckedSolve {
                        solution: IsotypicBlockSolve {
                            x,
                            mode: ReynoldsMode::IsotypicReduced {
                                delta_sym,
                                block_count: factors.len(),
                            },
                            block_dims: factors.iter().map(|factor| factor.mode.rank()).collect(),
                        },
                        backward_error,
                        fallback: None,
                    });
                }
                Err(_) => DenseReason::Residual,
            },
        };
        let (x, backward_error) = self.dense()?.checked(b)?;
        Ok(CheckedSolve {
            solution: IsotypicBlockSolve {
                x,
                mode: ReynoldsMode::DenseBypass { delta_sym },
                block_dims: vec![self.m.rows()],
            },
            backward_error,
            fallback: Some(reason),
        })
    }
}

/// Solve one system through the same preparation and residual checks as
/// repeated calls. Use [`PreparedAction`] to retain bases or factors.
pub fn solve_isotypic_or_bypass(
    m: &DenseMatrix,
    b: &[f64],
    action: &GroupAction,
    tol: f64,
) -> Result<IsotypicBlockSolve, AlgebraError> {
    let prepared = PreparedAction::new(action)?;
    if b.len() != action.dim {
        return Err(AlgebraError::DimensionMismatch {
            expected: action.dim,
            observed: b.len(),
        });
    }
    Ok(prepared.prepare(m, tol)?.solve(b)?.solution)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swapping_two_sine_channels_preserves_orthogonality_but_breaks_rotation() {
        let d = 12;
        let ops = (0..12)
            .map(|g| {
                let perm = (0..d)
                    .map(|i| {
                        let site = if g < 6 { i / 2 } else { 6 - i / 2 };
                        ((site + g) % 6) * 2 + i % 2
                    })
                    .collect();
                SignedPermOp::new(perm, vec![1; d]).unwrap()
            })
            .collect();
        let action = GroupAction::new(FiniteGroup::Dn(6), d, ops).unwrap();
        let basis = modes(&action).unwrap();
        let first = basis.iter().find(|mode| mode.minus.is_some()).unwrap();
        let mut wrong = first.minus.clone().unwrap();
        check_pair(&action, 1, &first.plus, &wrong).unwrap();
        for i in 0..d {
            let x = wrong.get(i, 0);
            wrong.set(i, 0, wrong.get(i, 1));
            wrong.set(i, 1, x);
        }
        let gram = wrong.transpose().matmul(&wrong).unwrap();
        assert!(
            gram.sub(&DenseMatrix::identity(2))
                .unwrap()
                .frobenius_norm()
                < 1e-12
        );
        assert!(check_pair(&action, 1, &first.plus, &wrong).is_err());
        let mut m = DenseMatrix::identity(d);
        for i in (1..d).step_by(2) {
            m.set(i, i, 2.0);
        }
        let mut altered = basis;
        altered
            .iter_mut()
            .find(|mode| mode.minus.is_some())
            .unwrap()
            .minus = Some(wrong);
        assert!(matches!(
            reduce(&m, m.frobenius_norm(), &altered),
            Err(DenseReason::Reconstruction)
        ));
    }
}
