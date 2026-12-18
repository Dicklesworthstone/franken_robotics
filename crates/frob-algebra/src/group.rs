//! Finite symmetry groups (`C2`, `D2`, `Dn`) and signed permutation representations (`RCB-07B`).

use crate::dense::{AlgebraError, DenseMatrix};

pub mod context;

/// Supported finite robotics symmetry groups.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FiniteGroup {
    /// Bilateral left-right reflection `C_2 = {e, s}` (e.g., `cart-2wd`, `g1-29dof`).
    C2,
    /// Klein four-group `D_2 = C_2 x C_2 = {e, lr, fb, diag}` (e.g., `quadruped-12dof`).
    D2,
    /// Dihedral symmetry group `D_n` of order `2n` (`n >= 2`).
    Dn(usize),
}

impl FiniteGroup {
    /// Number of elements `|G|`.
    pub fn order(self) -> Result<usize, AlgebraError> {
        match self {
            Self::C2 => Ok(2),
            Self::D2 => Ok(4),
            Self::Dn(n) if n >= 2 => Ok(2 * n),
            Self::Dn(n) => Err(AlgebraError::InvalidGroupOrder(n)),
        }
    }

    /// 1D irreducible characters `(name, chi(g) for g in 0..|G|)` for abelian groups (`C2`, `D2`)
    /// and the abelianized 1D irreps of `D_n`.
    pub fn one_dim_characters(self) -> Result<Vec<(&'static str, Vec<f64>)>, AlgebraError> {
        match self {
            Self::C2 => Ok(vec![
                ("trivial(+)", vec![1.0, 1.0]),
                ("sign(-)", vec![1.0, -1.0]),
            ]),
            Self::D2 => Ok(vec![
                ("++", vec![1.0, 1.0, 1.0, 1.0]),
                ("+-", vec![1.0, 1.0, -1.0, -1.0]),
                ("-+", vec![1.0, -1.0, 1.0, -1.0]),
                ("--", vec![1.0, -1.0, -1.0, 1.0]),
            ]),
            Self::Dn(n) if n >= 2 => {
                let mut trivial = vec![1.0; 2 * n];
                let mut det = Vec::with_capacity(2 * n);
                for _ in 0..n {
                    det.push(1.0);
                }
                for _ in 0..n {
                    det.push(-1.0);
                }
                trivial.truncate(2 * n);
                Ok(vec![("trivial", trivial), ("det", det)])
            }
            Self::Dn(n) => Err(AlgebraError::InvalidGroupOrder(n)),
        }
    }
}

/// One orthogonal signed-permutation operator `rho(g)` acting on `R^dim`:
/// `(rho(g) v)[perm[i]] = signs[i] * v[i]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedPermOp {
    pub perm: Vec<usize>,
    pub signs: Vec<i8>,
}

impl SignedPermOp {
    /// Validate and build a signed permutation operator.
    pub fn new(perm: Vec<usize>, signs: Vec<i8>) -> Result<Self, AlgebraError> {
        let dim = perm.len();
        if signs.len() != dim {
            return Err(AlgebraError::DimensionMismatch {
                expected: dim,
                observed: signs.len(),
            });
        }
        let mut seen = vec![false; dim];
        for &target in &perm {
            if target >= dim || seen[target] {
                return Err(AlgebraError::InvalidRepresentation(
                    "perm must be a bijection on 0..dim".to_owned(),
                ));
            }
            seen[target] = true;
        }
        if signs.iter().any(|&s| s != 1 && s != -1) {
            return Err(AlgebraError::InvalidRepresentation(
                "signs must be +1 or -1".to_owned(),
            ));
        }
        Ok(Self { perm, signs })
    }

    /// Identity operator on `R^dim`.
    #[must_use]
    pub fn identity(dim: usize) -> Self {
        Self {
            perm: (0..dim).collect(),
            signs: vec![1; dim],
        }
    }

    /// Materialize the `dim x dim` orthogonal representation matrix `rho(g)`.
    #[must_use]
    pub fn to_matrix(&self) -> DenseMatrix {
        let dim = self.perm.len();
        let mut m = DenseMatrix::zeros(dim, dim);
        for (i, (&dst, &sgn)) in self.perm.iter().zip(self.signs.iter()).enumerate() {
            m.set(dst, i, f64::from(sgn));
        }
        m
    }
}

/// Faithful representation `{rho(g) : g in G}` acting on `R^dim`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupAction {
    pub group: FiniteGroup,
    pub dim: usize,
    pub ops: Vec<SignedPermOp>,
}

impl GroupAction {
    /// Validate and construct a group representation of size `|G|`.
    pub fn new(
        group: FiniteGroup,
        dim: usize,
        ops: Vec<SignedPermOp>,
    ) -> Result<Self, AlgebraError> {
        let order = group.order()?;
        if ops.len() != order {
            return Err(AlgebraError::DimensionMismatch {
                expected: order,
                observed: ops.len(),
            });
        }
        for op in &ops {
            if op.perm.len() != dim {
                return Err(AlgebraError::DimensionMismatch {
                    expected: dim,
                    observed: op.perm.len(),
                });
            }
        }
        Ok(Self { group, dim, ops })
    }

    /// Standard bilateral `C_2` pair swap on `2 * k` coordinates (swapping `0..k` with `k..2k`).
    pub fn bilateral_c2(half_dim: usize) -> Result<Self, AlgebraError> {
        let dim = 2 * half_dim;
        let id = SignedPermOp::identity(dim);
        let mut swap_perm = Vec::with_capacity(dim);
        for i in 0..half_dim {
            swap_perm.push(half_dim + i);
        }
        for i in 0..half_dim {
            swap_perm.push(i);
        }
        let swap = SignedPermOp::new(swap_perm, vec![1; dim])?;
        Self::new(FiniteGroup::C2, dim, vec![id, swap])
    }

    /// Standard quadruped `D_2` (FL, FR, RL, RR) 4-quadrant action on `4 * k` coordinates.
    pub fn quadruped_d2(leg_dim: usize) -> Result<Self, AlgebraError> {
        let dim = 4 * leg_dim;
        let make_quad = |quad_map: [usize; 4]| -> Result<SignedPermOp, AlgebraError> {
            let mut perm = vec![0usize; dim];
            for (src_q, &dst_q) in quad_map.iter().enumerate() {
                for j in 0..leg_dim {
                    perm[src_q * leg_dim + j] = dst_q * leg_dim + j;
                }
            }
            SignedPermOp::new(perm, vec![1; dim])
        };
        let e = make_quad([0, 1, 2, 3])?;
        let lr = make_quad([1, 0, 3, 2])?;
        let fb = make_quad([2, 3, 0, 1])?;
        let diag = make_quad([3, 2, 1, 0])?;
        Self::new(FiniteGroup::D2, dim, vec![e, lr, fb, diag])
    }
}
