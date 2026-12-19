//! Finite symmetry groups (`C2`, `D2`, `Dn`) and signed permutation representations (`RCB-07B`).

use crate::dense::{AlgebraError, DenseMatrix};

pub mod context;
pub mod quad;

/// Supported finite robotics symmetry groups.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FiniteGroup {
    /// Bilateral left-right reflection `C_2 = {e, s}` (e.g., `cart-2wd`, `g1-29dof`).
    C2,
    /// Klein four-group `D_2 = C_2 x C_2 = {e, lr, fb, diag}` (e.g., `quadruped-12dof`).
    D2,
    /// Dihedral group in order `r^j`, then `r^j s`, for `0 <= j < n`, with
    /// `s r s = r^-1`. For `Dn(2)`, take `r=diag`, `s=lr`, giving
    /// `[e,diag,lr,fb]`, distinct from the historical Klein order above.
    Dn(usize),
}

/// A real character in operator order. Only the two-dimensional planes
/// have a frequency. Their labels distinguish inequivalent rotations.
#[derive(Debug, Clone, PartialEq)]
pub struct RealCharacter {
    pub name: String,
    pub frequency: Option<usize>,
    pub values: Vec<f64>,
}

// The compute-plane contract gives this dense path 64 MiB. Check products
// before allocation, including on platforms where usize is only 32 bits.
pub(crate) fn check_workspace(rows: usize, cols: usize, copies: usize) -> Result<(), AlgebraError> {
    rows.checked_mul(cols)
        .and_then(|count| count.checked_mul(copies))
        .filter(|&count| count <= (64 << 20) / size_of::<f64>())
        .map(|_| ())
        .ok_or_else(|| AlgebraError::InvalidRepresentation("dense workspace exceeds 64 MiB".into()))
}

impl FiniteGroup {
    /// Number of elements `|G|`.
    pub fn order(self) -> Result<usize, AlgebraError> {
        match self {
            Self::C2 => Ok(2),
            Self::D2 => Ok(4),
            Self::Dn(n) if n >= 2 => n.checked_mul(2).ok_or(AlgebraError::InvalidGroupOrder(n)),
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
            Self::Dn(n) => {
                let order = self.order()?;
                check_workspace(order, 1, if n.is_multiple_of(2) { 4 } else { 2 })?;
                let mut det = vec![1.0; order];
                det[n..].fill(-1.0);
                let mut rows = vec![("trivial", vec![1.0; order]), ("det", det)];
                if n.is_multiple_of(2) {
                    let mut alt: Vec<f64> = (0..order)
                        .map(|j| if j % 2 == 0 { 1.0 } else { -1.0 })
                        .collect();
                    rows.push(("alternating", alt.clone()));
                    for value in &mut alt[n..] {
                        *value = -*value;
                    }
                    rows.push(("alternating-det", alt));
                }
                Ok(rows)
            }
        }
    }

    /// All real irreducible characters, streaming one plane at a time.
    /// This includes modes absent from any particular representation.
    pub fn real_characters(self) -> Result<impl Iterator<Item = RealCharacter>, AlgebraError> {
        let linear = self
            .one_dim_characters()?
            .into_iter()
            .map(|(name, values)| RealCharacter {
                name: name.into(),
                frequency: None,
                values,
            });
        let n = match self {
            Self::Dn(n) => n,
            _ => 1,
        };
        let planes = (1..n.div_ceil(2)).map(move |k| {
            let mut values = vec![0.0; 2 * n];
            for (j, value) in values[..n].iter_mut().enumerate() {
                // Reduce before conversion and use the same angle at j and -j.
                let phase = ((k as u128 * j as u128) % n as u128) as usize;
                let angle = std::f64::consts::TAU * phase.min(n - phase) as f64 / n as f64;
                *value = 2.0 * angle.cos();
            }
            RealCharacter {
                name: format!("plane-{k}"),
                frequency: Some(k),
                values,
            }
        });
        Ok(linear.chain(planes))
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
        let op = Self { perm, signs };
        op.validate(op.perm.len())?;
        Ok(op)
    }

    pub(crate) fn validate(&self, dim: usize) -> Result<(), AlgebraError> {
        for observed in [self.perm.len(), self.signs.len()] {
            if observed != dim {
                return Err(AlgebraError::DimensionMismatch {
                    expected: dim,
                    observed,
                });
            }
        }
        let mut seen = vec![false; dim];
        for &target in &self.perm {
            if target >= dim || seen[target] {
                return Err(AlgebraError::InvalidRepresentation(
                    "perm must be a bijection on 0..dim".to_owned(),
                ));
            }
            seen[target] = true;
        }
        if self.signs.iter().any(|&s| s != 1 && s != -1) {
            return Err(AlgebraError::InvalidRepresentation(
                "signs must be +1 or -1".to_owned(),
            ));
        }
        Ok(())
    }

    /// Identity operator on `R^dim`.
    #[must_use]
    pub fn identity(dim: usize) -> Self {
        Self {
            perm: (0..dim).collect(),
            signs: vec![1; dim],
        }
    }

    /// Validate a possibly hand-constructed operator before materializing it.
    pub fn try_to_matrix(&self) -> Result<DenseMatrix, AlgebraError> {
        let dim = self.perm.len();
        check_workspace(dim, dim, 1)?;
        self.validate(dim)?;
        Ok(self.to_matrix())
    }

    /// Materialize an already validated operator. For arbitrary struct
    /// literals use [`Self::try_to_matrix`] instead.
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

/// Signed representation acting on `R^dim`. A nontrivial kernel is allowed.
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
        let action = Self { group, dim, ops };
        action.validate()?;
        Ok(action)
    }

    /// Recheck public fields, including the homomorphism law. Left
    /// multiplication by every generator on *every* table entry suffices:
    /// iteration verifies the product for any word, including all relations.
    pub fn validate(&self) -> Result<(), AlgebraError> {
        let order = self.group.order()?;
        if self.ops.len() != order {
            return Err(AlgebraError::DimensionMismatch {
                expected: order,
                observed: self.ops.len(),
            });
        }
        check_workspace(self.dim, self.dim, 1)?;
        for op in &self.ops {
            op.validate(self.dim)?;
        }
        let e = &self.ops[0];
        if (0..self.dim).any(|i| e.perm[i] != i || e.signs[i] != 1) {
            return Err(AlgebraError::InvalidRepresentation(
                "operator zero must be identity".into(),
            ));
        }
        for h in 0..order {
            match self.group {
                FiniteGroup::C2 => self.check_product(1, h, h ^ 1)?,
                FiniteGroup::D2 => {
                    self.check_product(1, h, h ^ 1)?;
                    self.check_product(2, h, h ^ 2)?;
                }
                FiniteGroup::Dn(n) => {
                    let (flip, j) = (h / n, h % n);
                    self.check_product(1, h, flip * n + (j + 1) % n)?;
                    self.check_product(n, h, (1 - flip) * n + (n - j) % n)?;
                }
            }
        }
        Ok(())
    }

    fn check_product(&self, g: usize, h: usize, gh: usize) -> Result<(), AlgebraError> {
        let (left, right, product) = (&self.ops[g], &self.ops[h], &self.ops[gh]);
        for i in 0..self.dim {
            // Source-to-destination convention: apply h, then g.
            let j = right.perm[i];
            if left.perm[j] != product.perm[i] || right.signs[i] * left.signs[j] != product.signs[i]
            {
                return Err(AlgebraError::InvalidRepresentation(format!(
                    "product {g} * {h} != {gh} at source {i}"
                )));
            }
        }
        Ok(())
    }

    fn repeated_dim(count: usize, width: usize) -> Result<usize, AlgebraError> {
        let dim = count.checked_mul(width).ok_or_else(|| {
            AlgebraError::InvalidRepresentation("action dimension overflow".into())
        })?;
        check_workspace(dim, dim, 1)?;
        Ok(dim)
    }

    /// Standard bilateral `C_2` pair swap on `2 * k` coordinates (swapping `0..k` with `k..2k`).
    pub fn bilateral_c2(half_dim: usize) -> Result<Self, AlgebraError> {
        let dim = Self::repeated_dim(2, half_dim)?;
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
        let dim = Self::repeated_dim(4, leg_dim)?;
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
