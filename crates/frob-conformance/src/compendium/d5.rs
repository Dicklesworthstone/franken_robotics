//! Exact oracle library for Appendix D.5: Symmetry, similarity and counting (`N12-45`).
//!
//! Pure `std` + `crate::compendium::rat` (`D0` deterministic, zero `unsafe`, zero production
//! crate imports). All groups in scope have at most a few dozen elements, so every group,
//! subgroup-lattice, Burnside, wreath-product, max-plus, dimensional-rank, and Kleene oracle
//! runs by exhaustive enumeration in exact rational or integer arithmetic (with exact `ℚ(√3)`
//! used solely for the orthonormal change of basis in the `C₃` complex-type block row).

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::compendium::rat::{BigNat, Mat3, Rat, Vec3, cross3, mat3_vec, r, ri};

// ============================================================================
// Exact small dense matrices over Q
// ============================================================================

/// Dense exact-rational matrix (`rows × cols`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatQ {
    pub rows: usize,
    pub cols: usize,
    pub data: Vec<Vec<Rat>>,
}

impl MatQ {
    #[must_use]
    pub fn from_rows(data: Vec<Vec<Rat>>) -> Self {
        let rows = data.len();
        let cols = data.first().map_or(0, Vec::len);
        for row in &data {
            assert_eq!(row.len(), cols, "MatQ rows must have uniform length");
        }
        Self { rows, cols, data }
    }

    #[must_use]
    pub fn from_ints(ints: &[&[i64]]) -> Self {
        let data = ints
            .iter()
            .map(|row| row.iter().map(|&v| ri(v)).collect())
            .collect();
        Self::from_rows(data)
    }

    #[must_use]
    pub fn zero(rows: usize, cols: usize) -> Self {
        Self {
            rows,
            cols,
            data: vec![vec![Rat::zero(); cols]; rows],
        }
    }

    #[must_use]
    pub fn eye(n: usize) -> Self {
        let mut m = Self::zero(n, n);
        for (i, row) in m.data.iter_mut().enumerate().take(n) {
            row[i] = Rat::one();
        }
        m
    }

    #[must_use]
    pub fn add(&self, rhs: &Self) -> Self {
        assert_eq!((self.rows, self.cols), (rhs.rows, rhs.cols));
        let data = (0..self.rows)
            .map(|i| {
                (0..self.cols)
                    .map(|j| &self.data[i][j] + &rhs.data[i][j])
                    .collect()
            })
            .collect();
        Self {
            rows: self.rows,
            cols: self.cols,
            data,
        }
    }

    #[must_use]
    pub fn sub(&self, rhs: &Self) -> Self {
        assert_eq!((self.rows, self.cols), (rhs.rows, rhs.cols));
        let data = (0..self.rows)
            .map(|i| {
                (0..self.cols)
                    .map(|j| &self.data[i][j] - &rhs.data[i][j])
                    .collect()
            })
            .collect();
        Self {
            rows: self.rows,
            cols: self.cols,
            data,
        }
    }

    #[must_use]
    pub fn scale(&self, s: &Rat) -> Self {
        let data = (0..self.rows)
            .map(|i| (0..self.cols).map(|j| s * &self.data[i][j]).collect())
            .collect();
        Self {
            rows: self.rows,
            cols: self.cols,
            data,
        }
    }

    #[must_use]
    pub fn transpose(&self) -> Self {
        let data = (0..self.cols)
            .map(|j| (0..self.rows).map(|i| self.data[i][j].clone()).collect())
            .collect();
        Self {
            rows: self.cols,
            cols: self.rows,
            data,
        }
    }

    #[must_use]
    pub fn mul(&self, rhs: &Self) -> Self {
        assert_eq!(self.cols, rhs.rows, "MatQ multiply dimension mismatch");
        let mut out = Self::zero(self.rows, rhs.cols);
        for i in 0..self.rows {
            for j in 0..rhs.cols {
                let mut acc = Rat::zero();
                for k in 0..self.cols {
                    acc = &acc + &(&self.data[i][k] * &rhs.data[k][j]);
                }
                out.data[i][j] = acc;
            }
        }
        out
    }

    #[must_use]
    pub fn mul_vec(&self, v: &[Rat]) -> Vec<Rat> {
        assert_eq!(self.cols, v.len(), "MatQ * vec dimension mismatch");
        (0..self.rows)
            .map(|i| {
                let mut acc = Rat::zero();
                for (j, vj) in v.iter().enumerate() {
                    acc = &acc + &(&self.data[i][j] * vj);
                }
                acc
            })
            .collect()
    }

    #[must_use]
    pub fn trace(&self) -> Rat {
        assert_eq!(self.rows, self.cols, "trace requires square MatQ");
        let mut acc = Rat::zero();
        for (i, row) in self.data.iter().enumerate().take(self.rows) {
            acc = &acc + &row[i];
        }
        acc
    }

    #[must_use]
    pub fn is_zero(&self) -> bool {
        self.data.iter().all(|row| row.iter().all(Rat::is_zero))
    }

    /// Exact Gauss-Jordan inverse of a square rational matrix.
    #[must_use]
    pub fn inv(&self) -> Option<Self> {
        if self.rows != self.cols {
            return None;
        }
        let n = self.rows;
        let mut aug = vec![vec![Rat::zero(); 2 * n]; n];
        for i in 0..n {
            for j in 0..n {
                aug[i][j] = self.data[i][j].clone();
            }
            aug[i][n + i] = Rat::one();
        }
        for col in 0..n {
            let pivot_row = (col..n).find(|&row| !aug[row][col].is_zero())?;
            if pivot_row != col {
                aug.swap(pivot_row, col);
            }
            let piv = aug[col][col].clone();
            for entry in aug[col].iter_mut().skip(col) {
                *entry = &*entry / &piv;
            }
            for row in 0..n {
                if row == col || aug[row][col].is_zero() {
                    continue;
                }
                let factor = aug[row][col].clone();
                for c in col..(2 * n) {
                    let delta = &factor * &aug[col][c];
                    aug[row][c] = &aug[row][c] - &delta;
                }
            }
        }
        let data = (0..n).map(|i| aug[i][n..(2 * n)].to_vec()).collect();
        Some(Self {
            rows: n,
            cols: n,
            data,
        })
    }

    /// Exact reduced row-echelon form and pivot column indices over `ℚ`.
    #[must_use]
    pub fn rref(&self) -> (Self, Vec<usize>) {
        let mut m = self.data.clone();
        let mut pivots = Vec::new();
        let mut row = 0usize;
        for col in 0..self.cols {
            if row >= self.rows {
                break;
            }
            let Some(piv_row) = (row..self.rows).find(|&r_idx| !m[r_idx][col].is_zero()) else {
                continue;
            };
            if piv_row != row {
                m.swap(piv_row, row);
            }
            let piv = m[row][col].clone();
            for entry in m[row].iter_mut().skip(col) {
                *entry = &*entry / &piv;
            }
            for r_idx in 0..self.rows {
                if r_idx == row || m[r_idx][col].is_zero() {
                    continue;
                }
                let factor = m[r_idx][col].clone();
                for c in col..self.cols {
                    let delta = &factor * &m[row][c];
                    m[r_idx][c] = &m[r_idx][c] - &delta;
                }
            }
            pivots.push(col);
            row += 1;
        }
        (
            Self {
                rows: self.rows,
                cols: self.cols,
                data: m,
            },
            pivots,
        )
    }

    /// Exact rank over `ℚ`.
    #[must_use]
    pub fn rank(&self) -> usize {
        self.rref().1.len()
    }

    /// Exact basis for the right nullspace `{ x ∈ ℚ^cols : A·x = 0 }`.
    #[must_use]
    pub fn nullspace_basis(&self) -> Vec<Vec<Rat>> {
        let (rref, pivots) = self.rref();
        let pivot_set: BTreeSet<usize> = pivots.iter().copied().collect();
        let mut basis = Vec::new();
        for free_col in 0..self.cols {
            if pivot_set.contains(&free_col) {
                continue;
            }
            let mut v = vec![Rat::zero(); self.cols];
            v[free_col] = Rat::one();
            for (r_idx, &p_col) in pivots.iter().enumerate() {
                v[p_col] = -&rref.data[r_idx][free_col];
            }
            basis.push(v);
        }
        basis
    }
}

// ============================================================================
// Exact quadratic field Q(sqrt(3)) (used solely for Row 4 orthonormal basis)
// ============================================================================

/// Exact element `p + q·√3` in `ℚ(√3)` (`p, q ∈ ℚ`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QSqrt3 {
    pub p: Rat,
    pub q: Rat,
}

impl QSqrt3 {
    #[must_use]
    pub fn new(p: Rat, q: Rat) -> Self {
        Self { p, q }
    }

    #[must_use]
    pub fn from_rat(p: Rat) -> Self {
        Self { p, q: Rat::zero() }
    }

    #[must_use]
    pub fn zero() -> Self {
        Self::from_rat(Rat::zero())
    }

    #[must_use]
    pub fn one() -> Self {
        Self::from_rat(Rat::one())
    }

    #[must_use]
    pub fn is_zero(&self) -> bool {
        self.p.is_zero() && self.q.is_zero()
    }

    #[must_use]
    pub fn neg(&self) -> Self {
        Self {
            p: -&self.p,
            q: -&self.q,
        }
    }

    #[must_use]
    pub fn add(&self, rhs: &Self) -> Self {
        Self {
            p: &self.p + &rhs.p,
            q: &self.q + &rhs.q,
        }
    }

    #[must_use]
    pub fn sub(&self, rhs: &Self) -> Self {
        Self {
            p: &self.p - &rhs.p,
            q: &self.q - &rhs.q,
        }
    }

    #[must_use]
    pub fn mul(&self, rhs: &Self) -> Self {
        let three = ri(3);
        let p = &(&self.p * &rhs.p) + &(&three * &(&self.q * &rhs.q));
        let q = &(&self.p * &rhs.q) + &(&self.q * &rhs.p);
        Self { p, q }
    }

    /// Exact multiplicative inverse `(p - q√3) / (p² - 3q²)`.
    #[must_use]
    pub fn inv(&self) -> Option<Self> {
        let norm = &(&self.p * &self.p) - &(&ri(3) * &(&self.q * &self.q));
        if norm.is_zero() {
            return None;
        }
        Some(Self {
            p: &self.p / &norm,
            q: &(-&self.q) / &norm,
        })
    }
}

/// 2×2 matrix over `ℚ(√3)`.
pub type Mat2Sqrt3 = [[QSqrt3; 2]; 2];

#[must_use]
pub fn mat2_sqrt3_mul(a: &Mat2Sqrt3, b: &Mat2Sqrt3) -> Mat2Sqrt3 {
    [
        [
            a[0][0].mul(&b[0][0]).add(&a[0][1].mul(&b[1][0])),
            a[0][0].mul(&b[0][1]).add(&a[0][1].mul(&b[1][1])),
        ],
        [
            a[1][0].mul(&b[0][0]).add(&a[1][1].mul(&b[1][0])),
            a[1][0].mul(&b[0][1]).add(&a[1][1].mul(&b[1][1])),
        ],
    ]
}

#[must_use]
pub fn mat2_sqrt3_inv(a: &Mat2Sqrt3) -> Option<Mat2Sqrt3> {
    let det = a[0][0].mul(&a[1][1]).sub(&a[0][1].mul(&a[1][0]));
    let inv_det = det.inv()?;
    Some([
        [a[1][1].mul(&inv_det), a[0][1].neg().mul(&inv_det)],
        [a[1][0].neg().mul(&inv_det), a[0][0].mul(&inv_det)],
    ])
}

// ============================================================================
// Exact small brute-force finite group engine (permutations)
// ============================================================================

/// Permutation on `{0, ..., degree - 1}`, mapping `i -> images[i]`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Perm {
    pub images: Vec<usize>,
}

impl Perm {
    #[must_use]
    pub fn new(images: Vec<usize>) -> Self {
        let n = images.len();
        let mut seen = vec![false; n];
        for &v in &images {
            assert!(v < n, "permutation image {v} out of range 0..{n}");
            assert!(!seen[v], "duplicate image {v} in permutation");
            seen[v] = true;
        }
        Self { images }
    }

    #[must_use]
    pub fn identity(degree: usize) -> Self {
        Self {
            images: (0..degree).collect(),
        }
    }

    #[must_use]
    pub fn degree(&self) -> usize {
        self.images.len()
    }

    #[must_use]
    pub fn apply(&self, i: usize) -> usize {
        self.images[i]
    }

    /// Composition `(self ∘ rhs)(i) = self(rhs(i))`.
    #[must_use]
    pub fn compose(&self, rhs: &Self) -> Self {
        assert_eq!(self.degree(), rhs.degree());
        Self {
            images: (0..self.degree())
                .map(|i| self.images[rhs.images[i]])
                .collect(),
        }
    }

    #[must_use]
    pub fn inverse(&self) -> Self {
        let mut inv = vec![0usize; self.degree()];
        for (i, &img) in self.images.iter().enumerate() {
            inv[img] = i;
        }
        Self { images: inv }
    }

    /// Number of disjoint cycles `c(g)` on `{0, ..., degree - 1}` (fixed points count as 1-cycles).
    #[must_use]
    pub fn cycle_count(&self) -> usize {
        let n = self.degree();
        let mut visited = vec![false; n];
        let mut count = 0usize;
        for start in 0..n {
            if visited[start] {
                continue;
            }
            count += 1;
            let mut cur = start;
            while !visited[cur] {
                visited[cur] = true;
                cur = self.images[cur];
            }
        }
        count
    }

    /// Disjoint cycles of `self` on `{0, ..., degree - 1}` (each cycle listed as `[i, g(i), ...]`).
    #[must_use]
    pub fn cycles(&self) -> Vec<Vec<usize>> {
        let n = self.degree();
        let mut visited = vec![false; n];
        let mut out = Vec::new();
        for start in 0..n {
            if visited[start] {
                continue;
            }
            let mut cyc = Vec::new();
            let mut cur = start;
            while !visited[cur] {
                visited[cur] = true;
                cyc.push(cur);
                cur = self.images[cur];
            }
            out.push(cyc);
        }
        out
    }

    /// Number of fixed points `{ i : g(i) = i }`.
    #[must_use]
    pub fn fixed_point_count(&self) -> usize {
        self.images
            .iter()
            .enumerate()
            .filter(|&(i, &img)| i == img)
            .count()
    }

    /// Exact `n × n` permutation matrix `P` with `(P·e_j)_i = δ_{i, g(j)}`.
    #[must_use]
    pub fn perm_matrix(&self) -> MatQ {
        let n = self.degree();
        let mut m = MatQ::zero(n, n);
        for j in 0..n {
            m.data[self.images[j]][j] = Rat::one();
        }
        m
    }
}

/// Finite permutation group with precomputed multiplication and inverse tables.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FiniteGroup {
    pub degree: usize,
    pub elements: Vec<Perm>,
    pub identity_idx: usize,
    pub mul_table: Vec<Vec<usize>>,
    pub inv_table: Vec<usize>,
}

impl FiniteGroup {
    /// Generate the finite permutation group `<generators>` by BFS closure.
    #[must_use]
    pub fn from_generators(degree: usize, generators: &[Perm]) -> Self {
        for g in generators {
            assert_eq!(g.degree(), degree, "generator degree mismatch");
        }
        let id = Perm::identity(degree);
        let mut index_of: BTreeMap<Perm, usize> = BTreeMap::new();
        let mut elements: Vec<Perm> = Vec::new();
        let mut queue: VecDeque<usize> = VecDeque::new();

        index_of.insert(id.clone(), 0);
        elements.push(id);
        queue.push_back(0);

        let mut gen_all: Vec<Perm> = Vec::new();
        for g in generators {
            gen_all.push(g.clone());
            gen_all.push(g.inverse());
        }

        while let Some(idx) = queue.pop_front() {
            let cur = elements[idx].clone();
            for g_perm in &gen_all {
                for cand in [cur.compose(g_perm), g_perm.compose(&cur)] {
                    if !index_of.contains_key(&cand) {
                        let new_idx = elements.len();
                        index_of.insert(cand.clone(), new_idx);
                        elements.push(cand);
                        queue.push_back(new_idx);
                    }
                }
            }
        }

        // Canonical sort (identity stays index 0 since identity is lex-least).
        elements.sort();
        let mut canon_idx: BTreeMap<Perm, usize> = BTreeMap::new();
        for (i, p) in elements.iter().enumerate() {
            canon_idx.insert(p.clone(), i);
        }
        let identity_idx = canon_idx[&Perm::identity(degree)];
        let order = elements.len();
        let mut mul_table = vec![vec![0usize; order]; order];
        let mut inv_table = vec![0usize; order];
        for i in 0..order {
            inv_table[i] = canon_idx[&elements[i].inverse()];
            for j in 0..order {
                mul_table[i][j] = canon_idx[&elements[i].compose(&elements[j])];
            }
        }
        Self {
            degree,
            elements,
            identity_idx,
            mul_table,
            inv_table,
        }
    }

    #[must_use]
    pub fn order(&self) -> usize {
        self.elements.len()
    }

    #[must_use]
    pub fn mul(&self, a: usize, b: usize) -> usize {
        self.mul_table[a][b]
    }

    #[must_use]
    pub fn inv(&self, a: usize) -> usize {
        self.inv_table[a]
    }

    /// Closure of `seed` under the group operation, returned as sorted element indices.
    #[must_use]
    pub fn subgroup_closure(&self, seed: &[usize]) -> Vec<usize> {
        let mut members: BTreeSet<usize> = BTreeSet::new();
        let mut queue: VecDeque<usize> = VecDeque::new();
        members.insert(self.identity_idx);
        queue.push_back(self.identity_idx);
        for &s in seed {
            if members.insert(s) {
                queue.push_back(s);
            }
        }
        while let Some(a) = queue.pop_front() {
            let current: Vec<usize> = members.iter().copied().collect();
            for b in current {
                for prod in [self.mul(a, b), self.mul(b, a)] {
                    if members.insert(prod) {
                        queue.push_back(prod);
                    }
                }
            }
        }
        members.into_iter().collect()
    }

    /// Exhaustive enumeration of all subgroups of `self` (each as sorted element indices).
    #[must_use]
    pub fn subgroups(&self) -> Vec<Vec<usize>> {
        let trivial = vec![self.identity_idx];
        let mut found: BTreeSet<Vec<usize>> = BTreeSet::new();
        let mut queue: VecDeque<Vec<usize>> = VecDeque::new();
        found.insert(trivial.clone());
        queue.push_back(trivial);

        while let Some(h) = queue.pop_front() {
            for g in 0..self.order() {
                if h.binary_search(&g).is_ok() {
                    continue;
                }
                let mut seed = h.clone();
                seed.push(g);
                let next = self.subgroup_closure(&seed);
                if found.insert(next.clone()) {
                    queue.push_back(next);
                }
            }
        }
        found.into_iter().collect()
    }

    /// Check whether `k` is a normal subgroup of `h` (`K ◁ H`).
    #[must_use]
    pub fn is_normal_subgroup(&self, h: &[usize], k: &[usize]) -> bool {
        if !k.iter().all(|x| h.binary_search(x).is_ok()) {
            return false;
        }
        for &a in h {
            let a_inv = self.inv(a);
            for &x in k {
                let conj = self.mul(self.mul(a, x), a_inv);
                if k.binary_search(&conj).is_err() {
                    return false;
                }
            }
        }
        true
    }

    /// Check whether `K ◁ H` and the quotient group `H / K` is cyclic.
    #[must_use]
    pub fn quotient_is_cyclic(&self, h: &[usize], k: &[usize]) -> bool {
        if !self.is_normal_subgroup(h, k) {
            return false;
        }
        assert!(!k.is_empty() && h.len().is_multiple_of(k.len()));
        let q = h.len() / k.len();
        if q <= 1 {
            return true;
        }
        // A finite group of order q is cyclic iff some element has coset order q.
        for &a in h {
            let mut pow = a;
            let mut ord = 1usize;
            while k.binary_search(&pow).is_err() {
                pow = self.mul(pow, a);
                ord += 1;
                if ord > q {
                    break;
                }
            }
            if ord == q {
                return true;
            }
        }
        false
    }

    /// Left regular representation matrices `ρ_reg(g)` (`|G| × |G|`) for every `g ∈ G`.
    #[must_use]
    pub fn regular_representation(&self) -> Vec<MatQ> {
        let n = self.order();
        (0..n)
            .map(|g| {
                let mut m = MatQ::zero(n, n);
                for h in 0..n {
                    m.data[self.mul(g, h)][h] = Rat::one();
                }
                m
            })
            .collect()
    }
}

// ============================================================================
// Standard small groups used across D.5 rows
// ============================================================================

/// Cyclic group `C₂` on 2 elements (swap `[1, 0]`).
#[must_use]
pub fn group_c2() -> FiniteGroup {
    FiniteGroup::from_generators(2, &[Perm::new(vec![1, 0])])
}

/// Cyclic group `C₃` on 3 elements (3-cycle `[1, 2, 0]`).
#[must_use]
pub fn group_c3() -> FiniteGroup {
    FiniteGroup::from_generators(3, &[Perm::new(vec![1, 2, 0])])
}

/// Dihedral group `D₃ ≅ S₃` of order 6 acting on 3 vertices.
#[must_use]
pub fn group_d3() -> FiniteGroup {
    FiniteGroup::from_generators(3, &[Perm::new(vec![1, 2, 0]), Perm::new(vec![0, 2, 1])])
}

/// Quadruped clock-network group `ℤ₄ × ℤ₂` of order 8 acting faithfully on 6 points
/// (`{0,1,2,3}` by the 4-cycle and `{4,5}` by the 2-cycle).
#[must_use]
pub fn group_z4_x_z2() -> FiniteGroup {
    let gen_z4 = Perm::new(vec![1, 2, 3, 0, 4, 5]);
    let gen_z2 = Perm::new(vec![0, 1, 2, 3, 5, 4]);
    FiniteGroup::from_generators(6, &[gen_z4, gen_z2])
}

/// Dihedral group `D₆` of order 12 acting on the 6 slots of a radial hexapod.
#[must_use]
pub fn group_d6_hexapod() -> FiniteGroup {
    let rot = Perm::new(vec![1, 2, 3, 4, 5, 0]);
    let refl = Perm::new(vec![5, 4, 3, 2, 1, 0]);
    FiniteGroup::from_generators(6, &[rot, refl])
}

/// Sagittal mirror subgroup `C₂` of order 2 on the 6 slots of a radial hexapod
/// (swapping left legs `{0,1,2}` with right legs `{5,4,3}`: 3 disjoint 2-cycles, 0 fixed).
#[must_use]
pub fn group_sagittal_mirror_hexapod() -> FiniteGroup {
    FiniteGroup::from_generators(6, &[Perm::new(vec![5, 4, 3, 2, 1, 0])])
}

/// Klein four-group `C₂ × C₂` of order 4 acting on 4 feet (`{0,1,2,3}`).
#[must_use]
pub fn group_c2_x_c2_feet() -> FiniteGroup {
    let lr = Perm::new(vec![1, 0, 3, 2]);
    let fb = Perm::new(vec![2, 3, 0, 1]);
    FiniteGroup::from_generators(4, &[lr, fb])
}

// ============================================================================
// Row 1: Equivariance of the dynamics
// ============================================================================

/// Parameters for the mirrored planar two-body exact-rational fixture.
///
/// The two bodies sit symmetrically across the sagittal mirror (`1 ↔ 2`), with optional
/// per-body payload masses `(payload_left, payload_right)`. When `payload_left == payload_right`
/// the dynamics and mass matrix commute with the swap mirror `ρ = [[0, 1], [1, 0]]`; a
/// one-sided payload breaks both `ρ·M(q)·ρᵀ = M(ρ·q)` and `f(ρ_X x, ρ_U u) = ρ_X f(x, u)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanarTwoBodyParams {
    pub base_mass: Rat,
    pub coupling_mass: Rat,
    pub payload_left: Rat,
    pub payload_right: Rat,
    pub k_spring: Rat,
    pub k_cross: Rat,
    pub damping: Rat,
    pub quad_drag: Rat,
    pub dt: Rat,
}

impl PlanarTwoBodyParams {
    #[must_use]
    pub fn symmetric() -> Self {
        Self {
            base_mass: ri(3),
            coupling_mass: r(1, 2),
            payload_left: Rat::zero(),
            payload_right: Rat::zero(),
            k_spring: ri(2),
            k_cross: r(1, 2),
            damping: r(1, 4),
            quad_drag: r(1, 5),
            dt: r(1, 10),
        }
    }

    #[must_use]
    pub fn with_one_sided_payload(payload_left: Rat) -> Self {
        let mut p = Self::symmetric();
        p.payload_left = payload_left;
        p
    }
}

/// State `x = [q₁, q₂, v₁, v₂]` of the mirrored planar two-body fixture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanarTwoBodyState {
    pub q: [Rat; 2],
    pub v: [Rat; 2],
}

/// Control `u = [u₁, u₂]` of the mirrored planar two-body fixture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanarTwoBodyControl {
    pub u: [Rat; 2],
}

/// Mirror action `ρ_q` swapping body 1 and body 2 on configuration `[q₁, q₂]`.
#[must_use]
pub fn mirror_q(q: &[Rat; 2]) -> [Rat; 2] {
    [q[1].clone(), q[0].clone()]
}

/// Mirror action `ρ_X` on state `[q₁, q₂, v₁, v₂]`.
#[must_use]
pub fn mirror_state(x: &PlanarTwoBodyState) -> PlanarTwoBodyState {
    PlanarTwoBodyState {
        q: mirror_q(&x.q),
        v: mirror_q(&x.v),
    }
}

/// Mirror action `ρ_U` on control `[u₁, u₂]`.
#[must_use]
pub fn mirror_control(u: &PlanarTwoBodyControl) -> PlanarTwoBodyControl {
    PlanarTwoBodyControl { u: mirror_q(&u.u) }
}

/// Configuration-dependent 2×2 exact-rational mass matrix `M(q)` for the planar two-body fixture.
#[must_use]
pub fn planar_two_body_mass_matrix(params: &PlanarTwoBodyParams, q: &[Rat; 2]) -> MatQ {
    let q0_sq = &q[0] * &q[0];
    let q1_sq = &q[1] * &q[1];
    let diff = &q[0] - &q[1];
    let diff_sq = &diff * &diff;

    let m00 = &(&params.base_mass + &params.payload_left) + &(&q0_sq / &(&Rat::one() + &q0_sq));
    let m11 = &(&params.base_mass + &params.payload_right) + &(&q1_sq / &(&Rat::one() + &q1_sq));
    let m01 = &params.coupling_mass / &(&Rat::one() + &diff_sq);

    MatQ::from_rows(vec![vec![m00, m01.clone()], vec![m01, m11]])
}

/// Exact-rational symplectic-Euler step `x_{k+1} = f(x_k, u_k)` for the planar two-body fixture.
#[must_use]
pub fn planar_two_body_step(
    params: &PlanarTwoBodyParams,
    x: &PlanarTwoBodyState,
    u: &PlanarTwoBodyControl,
) -> PlanarTwoBodyState {
    let m = planar_two_body_mass_matrix(params, &x.q);
    let m_inv = m
        .inv()
        .expect("planar two-body mass matrix must be invertible");

    let diff = &x.q[0] - &x.q[1];
    let tau0 = &(&(&(&u.u[0] - &(&params.k_spring * &x.q[0])) - &(&params.k_cross * &diff))
        - &(&params.damping * &x.v[0]))
        - &(&params.quad_drag * &(&x.q[0] * &(&x.v[0] * &x.v[0])));
    let tau1 = &(&(&(&u.u[1] - &(&params.k_spring * &x.q[1])) + &(&params.k_cross * &diff))
        - &(&params.damping * &x.v[1]))
        - &(&params.quad_drag * &(&x.q[1] * &(&x.v[1] * &x.v[1])));

    let acc = m_inv.mul_vec(&[tau0, tau1]);
    let v_next = [
        &x.v[0] + &(&params.dt * &acc[0]),
        &x.v[1] + &(&params.dt * &acc[1]),
    ];
    let q_next = [
        &x.q[0] + &(&params.dt * &v_next[0]),
        &x.q[1] + &(&params.dt * &v_next[1]),
    ];
    PlanarTwoBodyState {
        q: q_next,
        v: v_next,
    }
}

/// Sagittal reflection matrix `P = diag(1, −1, 1)` (`det(P) = −1`).
#[must_use]
pub fn sagittal_reflection_p() -> Mat3 {
    [
        [Rat::one(), Rat::zero(), Rat::zero()],
        [Rat::zero(), -Rat::one(), Rat::zero()],
        [Rat::zero(), Rat::zero(), Rat::one()],
    ]
}

/// Correct axial-vector (pseudovector) image under an improper reflection `P` (`det P = −1`):
/// `a ↦ −P·a`.
#[must_use]
pub fn axial_image_under_reflection(p: &Mat3, axis: &Vec3) -> Vec3 {
    let pa = mat3_vec(p, axis);
    [-&pa[0], -&pa[1], -&pa[2]]
}

/// Negative-control parity table 1: flips all three axes (`a ↦ −a`).
#[must_use]
pub fn wrong_parity_flip_all(axis: &Vec3) -> Vec3 {
    [-&axis[0], -&axis[1], -&axis[2]]
}

/// Negative-control parity table 2: flips none of the axes (`a ↦ a`).
#[must_use]
pub fn wrong_parity_flip_none(axis: &Vec3) -> Vec3 {
    axis.clone()
}

/// Check cross-product equivariance `(P·u) × (P·v) == axial_map(u × v)` for a candidate axial rule.
#[must_use]
pub fn check_axial_cross_equivariance(
    p: &Mat3,
    u: &Vec3,
    v: &Vec3,
    axial_map: impl Fn(&Vec3) -> Vec3,
) -> bool {
    let pu = mat3_vec(p, u);
    let pv = mat3_vec(p, v);
    cross3(&pu, &pv) == axial_map(&cross3(u, v))
}

// ============================================================================
// Row 2: Reynolds projection
// ============================================================================

/// Exact Reynolds projection `W ↦ |Γ|⁻¹ · Σ_g ρ_out(g) · W · ρ_in(g)⁻¹`.
#[must_use]
pub fn reynolds_project(rho_out: &[MatQ], rho_in: &[MatQ], w: &MatQ) -> MatQ {
    assert!(!rho_out.is_empty(), "group representation must be nonempty");
    assert_eq!(
        rho_out.len(),
        rho_in.len(),
        "rho_out and rho_in must have equal group order"
    );
    let mut sum = MatQ::zero(w.rows, w.cols);
    for (g_out, g_in) in rho_out.iter().zip(rho_in.iter()) {
        let g_in_inv = g_in
            .inv()
            .expect("group representation matrix must be invertible");
        let term = g_out.mul(w).mul(&g_in_inv);
        sum = sum.add(&term);
    }
    let inv_order = Rat::new(
        1,
        i64::try_from(rho_out.len()).expect("group order fits i64"),
    );
    sum.scale(&inv_order)
}

/// Negative control for Reynolds projection: averages with `ρ_in(g)` instead of `ρ_in(g)⁻¹`.
#[must_use]
pub fn reynolds_project_no_inverse(rho_out: &[MatQ], rho_in: &[MatQ], w: &MatQ) -> MatQ {
    assert!(!rho_out.is_empty());
    assert_eq!(rho_out.len(), rho_in.len());
    let mut sum = MatQ::zero(w.rows, w.cols);
    for (g_out, g_in) in rho_out.iter().zip(rho_in.iter()) {
        let term = g_out.mul(w).mul(g_in);
        sum = sum.add(&term);
    }
    let inv_order = Rat::new(
        1,
        i64::try_from(rho_out.len()).expect("group order fits i64"),
    );
    sum.scale(&inv_order)
}

/// Check exact linear equivariance: `ρ_out(g) · W == W · ρ_in(g)` for every `g ∈ Γ`.
#[must_use]
pub fn is_equivariant_matrix(rho_out: &[MatQ], rho_in: &[MatQ], w: &MatQ) -> bool {
    assert_eq!(rho_out.len(), rho_in.len());
    rho_out
        .iter()
        .zip(rho_in.iter())
        .all(|(g_out, g_in)| g_out.mul(w) == w.mul(g_in))
}

// ============================================================================
// Row 3: Isotypic projector and character orthogonality
// ============================================================================

/// Exact isotypic projector `P_χ = (d_χ / |Γ|) · Σ_g χ(g⁻¹) · ρ(g)` for a rational-valued
/// irreducible character `χ` (note `χ(g)* = χ(g⁻¹)` on any finite group).
#[must_use]
pub fn isotypic_projector(group: &FiniteGroup, rho: &[MatQ], chi: &[Rat], degree_d: usize) -> MatQ {
    let order = group.order();
    assert_eq!(rho.len(), order);
    assert_eq!(chi.len(), order);
    assert!(degree_d >= 1);
    let dim = rho[0].rows;
    let mut sum = MatQ::zero(dim, dim);
    for g in 0..order {
        let chi_conj = &chi[group.inv(g)];
        sum = sum.add(&rho[g].scale(chi_conj));
    }
    let coeff = Rat::new(
        i64::try_from(degree_d).expect("degree fits i64"),
        i64::try_from(order).expect("order fits i64"),
    );
    sum.scale(&coeff)
}

/// Negative control for isotypic projector: omits the degree factor `d_χ`.
#[must_use]
pub fn isotypic_projector_omit_degree(group: &FiniteGroup, rho: &[MatQ], chi: &[Rat]) -> MatQ {
    isotypic_projector(group, rho, chi, 1)
}

/// Unnormalized character inner sum `Σ_{g ∈ Γ} χ₁(g) · χ₂(g⁻¹)` (equals `|Γ| · δ_{χ₁, χ₂}`
/// for irreducible characters).
#[must_use]
pub fn character_orthogonality_sum(group: &FiniteGroup, chi1: &[Rat], chi2: &[Rat]) -> Rat {
    let order = group.order();
    assert_eq!(chi1.len(), order);
    assert_eq!(chi2.len(), order);
    let mut acc = Rat::zero();
    for g in 0..order {
        acc = &acc + &(&chi1[g] * &chi2[group.inv(g)]);
    }
    acc
}

/// Rational irreducible character table of `D₃` (`|D₃| = 6`): `(name, degree, values)`.
/// Values align with `group.elements` in canonical order (`triv`, `sign`, `std`).
#[must_use]
pub fn d3_irreducible_characters(group: &FiniteGroup) -> Vec<(&'static str, usize, Vec<Rat>)> {
    assert_eq!(group.order(), 6);
    assert_eq!(group.degree, 3);
    let mut triv = Vec::with_capacity(6);
    let mut sign = Vec::with_capacity(6);
    let mut std_irrep = Vec::with_capacity(6);
    for p in &group.elements {
        triv.push(Rat::one());
        let cyc = p.cycle_count();
        // On S_3: identity has 3 cycles (even, fix 3), 2-cycles have 2 cycles (odd, fix 1),
        // 3-cycles have 1 cycle (even, fix 0).
        let is_even = (3 - cyc) % 2 == 0;
        sign.push(if is_even { Rat::one() } else { -Rat::one() });
        let fix = p.fixed_point_count() as i64;
        std_irrep.push(ri(fix - 1));
    }
    vec![
        ("trivial", 1, triv),
        ("sign", 1, sign),
        ("standard_2d", 2, std_irrep),
    ]
}

// ============================================================================
// Row 4: Complex-type block for C_3 in lattice and orthonormal Q(sqrt(3)) bases
// ============================================================================

/// Integer lattice generator `M = [[0, −1], [1, −1]]` (`M³ = I`) for `C₃` acting on `ℝ²`.
#[must_use]
pub fn c3_lattice_generator() -> MatQ {
    MatQ::from_ints(&[&[0, -1], &[1, -1]])
}

/// Representation `[I, M, M²]` of `C₃` in the integer lattice basis.
#[must_use]
pub fn c3_lattice_representation() -> Vec<MatQ> {
    let i = MatQ::eye(2);
    let m = c3_lattice_generator();
    let m2 = m.mul(&m);
    vec![i, m, m2]
}

/// Commutant element `a·I + b·M = [[a, −b], [b, a − b]]` in the lattice basis.
#[must_use]
pub fn c3_commutant_lattice_matrix(a: &Rat, b: &Rat) -> MatQ {
    MatQ::from_rows(vec![vec![a.clone(), -b], vec![b.clone(), a - b]])
}

/// Exact determinant `a² − a·b + b²` of `a·I + b·M` (strictly positive for `(a, b) ≠ (0, 0)`).
#[must_use]
pub fn c3_commutant_det(a: &Rat, b: &Rat) -> Rat {
    let m = c3_commutant_lattice_matrix(a, b);
    &(&m.data[0][0] * &m.data[1][1]) - &(&m.data[0][1] * &m.data[1][0])
}

/// Exact orthonormal change-of-basis matrix `T = [[1, −½], [0, √3/2]]` over `ℚ(√3)`.
#[must_use]
pub fn c3_orthonormal_basis_t() -> Mat2Sqrt3 {
    [
        [QSqrt3::one(), QSqrt3::from_rat(r(-1, 2))],
        [QSqrt3::zero(), QSqrt3::new(Rat::zero(), r(1, 2))],
    ]
}

/// Conjugate `T · (a·I + b·M) · T⁻¹` in exact `ℚ(√3)`, yielding the real complex-type block
/// `[[a − b/2, −(√3/2)·b], [(√3/2)·b, a − b/2]]`.
#[must_use]
pub fn c3_commutant_orthonormal_block(a: &Rat, b: &Rat) -> Mat2Sqrt3 {
    let lat = c3_commutant_lattice_matrix(a, b);
    let lat_ext: Mat2Sqrt3 = [
        [
            QSqrt3::from_rat(lat.data[0][0].clone()),
            QSqrt3::from_rat(lat.data[0][1].clone()),
        ],
        [
            QSqrt3::from_rat(lat.data[1][0].clone()),
            QSqrt3::from_rat(lat.data[1][1].clone()),
        ],
    ];
    let t = c3_orthonormal_basis_t();
    let t_inv = mat2_sqrt3_inv(&t).expect("T is invertible over Q(sqrt(3))");
    mat2_sqrt3_mul(&mat2_sqrt3_mul(&t, &lat_ext), &t_inv)
}

/// Check whether a 2×2 matrix over `ℚ` already has the `[[α, −β], [β, α]]` block form.
#[must_use]
pub fn is_complex_block_form_q(m: &MatQ) -> bool {
    m.rows == 2 && m.cols == 2 && m.data[0][0] == m.data[1][1] && m.data[0][1] == -&m.data[1][0]
}

/// Check whether a 2×2 matrix over `ℚ(√3)` has the `[[α, −β], [β, α]]` block form.
#[must_use]
pub fn is_complex_block_form_sqrt3(m: &Mat2Sqrt3) -> bool {
    m[0][0] == m[1][1] && m[0][1] == m[1][0].neg()
}

/// Negative control: scalar-block projection `W ↦ (tr(W)/2)·I` (forces `b = 0`).
#[must_use]
pub fn c3_scalar_only_projection(w: &MatQ) -> MatQ {
    assert_eq!((w.rows, w.cols), (2, 2));
    let avg = &w.trace() * &r(1, 2);
    MatQ::eye(2).scale(&avg)
}

// ============================================================================
// Row 5: H/K theorem (admissible spatiotemporal gait symmetry pairs)
// ============================================================================

/// An admissible `(H, K)` subgroup pair with `K ◁ H <= G` and `H / K` cyclic.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct HkPair {
    pub h: Vec<usize>,
    pub k: Vec<usize>,
}

/// Exhaustively enumerate all admissible `(H, K)` pairs with `K ◁ H <= G` and `H / K` cyclic.
#[must_use]
pub fn enumerate_hk_pairs(group: &FiniteGroup) -> Vec<HkPair> {
    let subs = group.subgroups();
    let mut pairs = Vec::new();
    for h in &subs {
        for k in &subs {
            if group.quotient_is_cyclic(h, k) {
                pairs.push(HkPair {
                    h: h.clone(),
                    k: k.clone(),
                });
            }
        }
    }
    pairs.sort();
    pairs
}

/// Negative control: enumerate all normal pairs `K ◁ H <= G` WITHOUT requiring `H / K` cyclic.
#[must_use]
pub fn enumerate_normal_pairs_unfiltered(group: &FiniteGroup) -> Vec<HkPair> {
    let subs = group.subgroups();
    let mut pairs = Vec::new();
    for h in &subs {
        for k in &subs {
            if group.is_normal_subgroup(h, k) {
                pairs.push(HkPair {
                    h: h.clone(),
                    k: k.clone(),
                });
            }
        }
    }
    pairs.sort();
    pairs
}

// ============================================================================
// Row 6: Max-plus eigenproblem (A ⊗ x = λ ⊗ x, λ = maximum cycle mean)
// ============================================================================

/// Exact max-plus matrix (`None` represents `−∞`, `Some(r)` represents finite rational `r`).
pub type MaxPlusMat = Vec<Vec<Option<Rat>>>;

/// Max-plus addition `a ⊕ b = max(a, b)` with `−∞` as identity.
#[must_use]
pub fn maxplus_add(a: &Option<Rat>, b: &Option<Rat>) -> Option<Rat> {
    match (a, b) {
        (None, x) | (x, None) => x.clone(),
        (Some(x), Some(y)) => Some(if x >= y { x.clone() } else { y.clone() }),
    }
}

/// Max-plus multiplication `a ⊗ b = a + b` with `−∞` absorbing.
#[must_use]
pub fn maxplus_mul(a: &Option<Rat>, b: &Option<Rat>) -> Option<Rat> {
    match (a, b) {
        (Some(x), Some(y)) => Some(x + y),
        _ => None,
    }
}

/// Max-plus matrix-vector product `(A ⊗ x)_i = max_j (A_{ij} + x_j)`.
#[must_use]
pub fn maxplus_mat_vec(a: &MaxPlusMat, x: &[Option<Rat>]) -> Vec<Option<Rat>> {
    let n = a.len();
    assert_eq!(x.len(), n);
    (0..n)
        .map(|i| {
            let mut acc: Option<Rat> = None;
            for (j, xj) in x.iter().enumerate() {
                let term = maxplus_mul(&a[i][j], xj);
                acc = maxplus_add(&acc, &term);
            }
            acc
        })
        .collect()
}

/// Max-plus matrix multiplication `(A ⊗ B)_{ij} = max_k (A_{ik} + B_{kj})`.
#[must_use]
pub fn maxplus_mat_mul(a: &MaxPlusMat, b: &MaxPlusMat) -> MaxPlusMat {
    let n = a.len();
    assert_eq!(b.len(), n);
    let mut out = vec![vec![None; n]; n];
    for i in 0..n {
        for j in 0..n {
            let mut acc: Option<Rat> = None;
            for k in 0..n {
                acc = maxplus_add(&acc, &maxplus_mul(&a[i][k], &b[k][j]));
            }
            out[i][j] = acc;
        }
    }
    out
}

/// Add a constant rational shift `c` to every finite entry of a max-plus matrix.
#[must_use]
pub fn maxplus_shift_entries(a: &MaxPlusMat, shift: &Rat) -> MaxPlusMat {
    a.iter()
        .map(|row| {
            row.iter()
                .map(|entry| entry.as_ref().map(|v| v + shift))
                .collect()
        })
        .collect()
}

/// Check whether a max-plus matrix is irreducible (strongly connected directed graph of finite entries).
#[must_use]
pub fn maxplus_is_irreducible(a: &MaxPlusMat) -> bool {
    let n = a.len();
    if n == 0 {
        return false;
    }
    for start in 0..n {
        let mut seen = vec![false; n];
        let mut queue = VecDeque::new();
        seen[start] = true;
        queue.push_back(start);
        while let Some(u) = queue.pop_front() {
            for v in 0..n {
                if a[u][v].is_some() && !seen[v] {
                    seen[v] = true;
                    queue.push_back(v);
                }
            }
        }
        if !seen.into_iter().all(|s| s) {
            return false;
        }
    }
    true
}

/// Exact max-plus eigenvalue `λ` = maximum cycle mean over all elementary directed cycles.
#[must_use]
pub fn maxplus_eigenvalue(a: &MaxPlusMat) -> Option<Rat> {
    let n = a.len();
    let mut best: Option<Rat> = None;

    fn dfs(
        a: &MaxPlusMat,
        start: usize,
        cur: usize,
        visited: &mut [bool],
        weight: &Rat,
        len: usize,
        best: &mut Option<Rat>,
    ) {
        let n = a.len();
        for next in start..n {
            let Some(w) = &a[cur][next] else {
                continue;
            };
            let new_w = weight + w;
            let new_len = len + 1;
            if next == start {
                let mean = &new_w / &ri(i64::try_from(new_len).expect("cycle len fits i64"));
                if best.as_ref().is_none_or(|b| mean > *b) {
                    *best = Some(mean);
                }
            } else if !visited[next] {
                visited[next] = true;
                dfs(a, start, next, visited, &new_w, new_len, best);
                visited[next] = false;
            }
        }
    }

    for start in 0..n {
        let mut visited = vec![false; n];
        visited[start] = true;
        dfs(a, start, start, &mut visited, &Rat::zero(), 0, &mut best);
    }
    best
}

/// Construct an exact finite max-plus eigenvector `x` satisfying `A ⊗ x = λ ⊗ x`
/// from the Kleene star `B*` of `B = A − λ` at a critical-cycle column.
#[must_use]
pub fn maxplus_eigenvector(a: &MaxPlusMat) -> Option<(Rat, Vec<Rat>)> {
    let n = a.len();
    let lambda = maxplus_eigenvalue(a)?;
    let b = maxplus_shift_entries(a, &(-&lambda));

    // Compute B^+ = B ⊕ B^2 ⊕ ... ⊕ B^n.
    let mut b_pow = b.clone();
    let mut b_plus = b.clone();
    for _ in 1..n {
        b_pow = maxplus_mat_mul(&b_pow, &b);
        for i in 0..n {
            for j in 0..n {
                b_plus[i][j] = maxplus_add(&b_plus[i][j], &b_pow[i][j]);
            }
        }
    }
    // Critical vertex c has B^+_{cc} == 0.
    let crit = (0..n).find(|&c| b_plus[c][c].as_ref().is_some_and(Rat::is_zero))?;
    // Column crit of B* = I ⊕ B^+, shifted so x[0] = 0 when finite.
    let mut raw = Vec::with_capacity(n);
    for (i, row) in b_plus.iter().enumerate().take(n) {
        let diag = if i == crit { Some(Rat::zero()) } else { None };
        let entry = maxplus_add(&diag, &row[crit])?;
        raw.push(entry);
    }
    let anchor = raw[0].clone();
    let norm = raw.into_iter().map(|v| &v - &anchor).collect();
    Some((lambda, norm))
}

/// Verify `A ⊗ x == λ ⊗ x` exactly.
#[must_use]
pub fn maxplus_verify_eigenpair(a: &MaxPlusMat, lambda: &Rat, x: &[Rat]) -> bool {
    let x_opt: Vec<Option<Rat>> = x.iter().cloned().map(Some).collect();
    let lhs = maxplus_mat_vec(a, &x_opt);
    let rhs: Vec<Option<Rat>> = x.iter().map(|v| Some(v + lambda)).collect();
    lhs == rhs
}

/// Negative control: naively take the maximum finite entry of `A` as `λ`.
#[must_use]
pub fn maxplus_wrong_max_entry(a: &MaxPlusMat) -> Option<Rat> {
    a.iter()
        .flat_map(|row| row.iter())
        .filter_map(|e| e.as_ref())
        .max()
        .cloned()
}

/// Exact 4-leg quadruped trot max-plus schedule matrix (Lopes et al.) for legs
/// `[FL, HR, FR, HL]` (diagonal pair A = `{FL, HR}`, diagonal pair B = `{FR, HL}`),
/// with stance duration `tau_g`, swing duration `tau_f`, and inter-pair clearance `tau_delta`.
///
/// Each diagonal lifts off after both its own minimum stance and the
/// overlap after the other touchdown. It then spends `tau_f` in flight.
/// The stride period is `max(tau_g + tau_f, 2·(tau_f + tau_delta))`.
#[must_use]
pub fn maxplus_trot_schedule_matrix(tau_g: &Rat, tau_f: &Rat, tau_delta: &Rat) -> MaxPlusMat {
    let self_cycle = tau_g + tau_f;
    let half_alt = tau_f + tau_delta;
    let two_alt = &half_alt + &half_alt;
    let b_from_a = &self_cycle + &half_alt;
    let b_from_b = if self_cycle >= two_alt {
        self_cycle.clone()
    } else {
        two_alt
    };

    // Pairs: A = {0, 1}, B = {2, 3}.
    vec![
        vec![
            Some(self_cycle.clone()),
            Some(self_cycle.clone()),
            Some(half_alt.clone()),
            Some(half_alt.clone()),
        ],
        vec![
            Some(self_cycle.clone()),
            Some(self_cycle),
            Some(half_alt.clone()),
            Some(half_alt),
        ],
        vec![
            Some(b_from_a.clone()),
            Some(b_from_a.clone()),
            Some(b_from_b.clone()),
            Some(b_from_b.clone()),
        ],
        vec![
            Some(b_from_a.clone()),
            Some(b_from_a),
            Some(b_from_b.clone()),
            Some(b_from_b),
        ],
    ]
}

// ============================================================================
// Row 7: Similarity rescaling (Buckingham Π via exact rational rank n - r)
// ============================================================================

/// Fundamental MLT dimensional exponent vector `[a, b, c]` for `M^a · L^b · T^c`.
pub type DimVec = [Rat; 3];

/// Exact Buckingham-Π count `n − r`, where `r` is the exact rational rank of the `3 × n`
/// MLT exponent matrix.
#[must_use]
pub fn dimensionless_group_count(dims: &[DimVec]) -> usize {
    let n = dims.len();
    if n == 0 {
        return 0;
    }
    let mat = exponent_matrix(dims);
    let r = mat.rank();
    n - r
}

/// Build the `3 × n` exact rational exponent matrix from a slice of MLT vectors.
#[must_use]
pub fn exponent_matrix(dims: &[DimVec]) -> MatQ {
    let n = dims.len();
    let mut rows = vec![vec![Rat::zero(); n]; 3];
    for (j, d) in dims.iter().enumerate() {
        rows[0][j] = d[0].clone();
        rows[1][j] = d[1].clone();
        rows[2][j] = d[2].clone();
    }
    MatQ::from_rows(rows)
}

/// Exact rational basis of the dimensionless-group exponent space `ker(D)`.
#[must_use]
pub fn dimensionless_group_basis(dims: &[DimVec]) -> Vec<Vec<Rat>> {
    if dims.is_empty() {
        return Vec::new();
    }
    exponent_matrix(dims).nullspace_basis()
}

/// Exact rational power `base^exp` for integer exponent `exp` (positive, zero, or negative).
#[must_use]
pub fn rat_pow_i32(base: &Rat, exp: i32) -> Rat {
    if exp == 0 {
        return Rat::one();
    }
    let mag = exp.unsigned_abs();
    let p = base.powu(mag);
    if exp < 0 { &Rat::one() / &p } else { p }
}

/// Scale a quantity of integer MLT dimension `(a, b, c)` under `(α_M, α_L, α_T)`:
/// `α_M^a · α_L^b · α_T^c`.
#[must_use]
pub fn scale_factor_mlt(alpha_m: &Rat, alpha_l: &Rat, alpha_t: &Rat, dim: [i32; 3]) -> Rat {
    let sm = rat_pow_i32(alpha_m, dim[0]);
    let sl = rat_pow_i32(alpha_l, dim[1]);
    let st = rat_pow_i32(alpha_t, dim[2]);
    &(&sm * &sl) * &st
}

/// Six canonical derived scales from `(m₀, ℓ₀, g)` (requiring `√(g·ℓ₀)` and `t₀ = √(ℓ₀/g)`
/// exact in `ℚ`, e.g. rational-square inputs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanonicalDerivedScales {
    pub mass: Rat,
    pub length: Rat,
    pub time: Rat,
    pub force: Rat,
    pub torque: Rat,
    pub power: Rat,
    pub stiffness: Rat,
    pub linear_momentum: Rat,
    pub angular_momentum: Rat,
}

/// Compute canonical scales `m₀, ℓ₀, t₀ = √(ℓ₀/g)` and all six derived scales exactly over `ℚ`.
/// Returns `None` if `ℓ₀/g` or `g·ℓ₀` is not a rational square.
#[must_use]
pub fn canonical_derived_scales(m0: &Rat, l0: &Rat, g: &Rat) -> Option<CanonicalDerivedScales> {
    assert!(m0.is_pos() && l0.is_pos() && g.is_pos());
    let t0 = (l0 / g).exact_sqrt()?;
    let v0 = (g * l0).exact_sqrt()?; // sqrt(g * l0)
    let force = m0 * g;
    let torque = &force * l0;
    let power = &force * &v0;
    let stiffness = &force / l0;
    let linear_momentum = m0 * &v0;
    let angular_momentum = &(m0 * l0) * &v0;
    Some(CanonicalDerivedScales {
        mass: m0.clone(),
        length: l0.clone(),
        time: t0,
        force,
        torque,
        power,
        stiffness,
        linear_momentum,
        angular_momentum,
    })
}

/// Scaling ratio of mass (`λ³`), static joint torque (`λ⁴`), and the motor torque group
/// `τ_max / (m₀·g·ℓ₀)` (`1/λ`) under constant-density geometric scaling by `λ` with fixed
/// gravity and volume-scaled motor torque (`τ_max ∝ λ³`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConstantDensityTorqueScaling {
    pub mass_ratio: Rat,
    pub static_torque_ratio: Rat,
    pub motor_torque_ratio: Rat,
    pub torque_group_ratio: Rat,
}

#[must_use]
pub fn constant_density_torque_scaling(lambda: &Rat) -> ConstantDensityTorqueScaling {
    assert!(lambda.is_pos());
    let l2 = lambda * lambda;
    let l3 = &l2 * lambda;
    let l4 = &l3 * lambda;
    // With alpha_M = lambda^3, alpha_L = lambda, alpha_T^2 = lambda (fixed gravity):
    // static torque dimension M^1 L^2 T^-2 scales by alpha_M * alpha_L^2 / alpha_T^2 = lambda^4.
    let torque_group_ratio = &l3 / &l4;
    ConstantDensityTorqueScaling {
        mass_ratio: l3.clone(),
        static_torque_ratio: l4,
        motor_torque_ratio: l3,
        torque_group_ratio,
    }
}

/// Exact delay-group scaling ratio `(t_d / t₀)' / (t_d / t₀) = λ^(−½)` for fixed latency `t_d`
/// and gravity-fixing scaling `α_L = λ, α_T = √λ` (returns `None` if `λ` is not a rational square).
#[must_use]
pub fn delay_group_scaling_ratio(lambda: &Rat) -> Option<Rat> {
    if !lambda.is_pos() {
        return None;
    }
    let sqrt_l = lambda.exact_sqrt()?;
    Some(&Rat::one() / &sqrt_l)
}

/// Squared delay-group scaling ratio `((t_d / t₀)' / (t_d / t₀))² = 1 / λ` (always exact in `ℚ`).
#[must_use]
pub fn delay_group_scaling_ratio_squared(lambda: &Rat) -> Rat {
    assert!(lambda.is_pos());
    &Rat::one() / lambda
}

/// Verdict comparing two designs' named dimensionless groups.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SimilarityVerdict {
    pub similar: bool,
    pub differing_groups: Vec<String>,
}

/// Exact full-similarity check: every declared dimensionless group must match.
#[must_use]
pub fn check_full_similarity(a: &[(&str, Rat)], b: &[(&str, Rat)]) -> SimilarityVerdict {
    assert_eq!(a.len(), b.len(), "dimensionless group lists must align");
    let mut differing = Vec::new();
    for ((name_a, val_a), (name_b, val_b)) in a.iter().zip(b.iter()) {
        assert_eq!(name_a, name_b, "group names must align");
        if val_a != val_b {
            differing.push((*name_a).to_owned());
        }
    }
    SimilarityVerdict {
        similar: differing.is_empty(),
        differing_groups: differing,
    }
}

/// Negative control: check only geometric groups (ignoring dynamic/delay groups).
#[must_use]
pub fn check_geometric_similarity_only(a: &[(&str, bool, Rat)], b: &[(&str, bool, Rat)]) -> bool {
    assert_eq!(a.len(), b.len());
    a.iter()
        .zip(b.iter())
        .filter(|((_, is_geom, _), _)| *is_geom)
        .all(|((_, _, va), (_, _, vb))| va == vb)
}

// ============================================================================
// Row 8: Burnside counting
// ============================================================================

/// Exact Burnside orbit count `|Γ|⁻¹ · Σ_{g ∈ Γ} k^{c(g)}` using arbitrary-precision integers.
#[must_use]
pub fn burnside_orbit_count(group: &FiniteGroup, k: u64) -> u128 {
    assert!(group.order() > 0);
    let k_big = BigNat::from_u64(k);
    let mut sum = BigNat::zero();
    for g in &group.elements {
        let c = g.cycle_count();
        let mut pow = BigNat::one();
        for _ in 0..c {
            pow = pow.mul_nat(&k_big);
        }
        sum = sum.add_nat(&pow);
    }
    let ord = BigNat::from_u64(u64::try_from(group.order()).expect("order fits u64"));
    let (quot, rem) = sum.div_rem(&ord);
    assert!(rem.is_zero(), "Burnside sum must be divisible by |Γ|");
    quot.to_decimal()
        .parse::<u128>()
        .expect("orbit count fits u128")
}

/// Brute-force orbit count over all `k^degree` assignments by computing canonical
/// lexicographically least orbit representatives.
#[must_use]
pub fn brute_force_orbit_count(group: &FiniteGroup, k: usize) -> usize {
    let d = group.degree;
    let total = k
        .checked_pow(u32::try_from(d).expect("degree fits u32"))
        .expect("k^d fits usize");
    let mut reps: BTreeSet<Vec<usize>> = BTreeSet::new();
    let mut assign = vec![0usize; d];
    for idx in 0..total {
        let mut tmp = idx;
        for slot in &mut assign {
            *slot = tmp % k;
            tmp /= k;
        }
        reps.insert(canonical_orbit_representative(group, &assign));
    }
    reps.len()
}

/// Lexicographically least assignment in the `Γ`-orbit of `assign`.
/// Action: `(g · a)[i] = a[g⁻¹(i)]`.
#[must_use]
pub fn canonical_orbit_representative(group: &FiniteGroup, assign: &[usize]) -> Vec<usize> {
    assert_eq!(assign.len(), group.degree);
    group
        .elements
        .iter()
        .map(|g| {
            let inv = g.inverse();
            (0..group.degree)
                .map(|i| assign[inv.apply(i)])
                .collect::<Vec<_>>()
        })
        .min()
        .expect("group is nonempty")
}

// ============================================================================
// Row 9: Wreath product K ≀ H = K^|X| ⋊ H
// ============================================================================

/// Element `(k₀, ..., k_{m-1}; h)` of the wreath product `K ≀ H`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct WreathElement {
    pub local: Vec<usize>,
    pub hub: usize,
}

/// Exact wreath product `K ≀ H` with `H` acting on `m = h_group.degree` slots and `K` acting on
/// each slot's `o = k_group.degree` internal mounting orientations.
#[derive(Debug, Clone)]
pub struct WreathGroup {
    pub k_group: FiniteGroup,
    pub h_group: FiniteGroup,
    pub elements: Vec<WreathElement>,
}

impl WreathGroup {
    /// Construct the full wreath product `K ≀ H` of order `|K|^|X| · |H|`.
    #[must_use]
    pub fn new(k_group: FiniteGroup, h_group: FiniteGroup) -> Self {
        let m = h_group.degree;
        let k_ord = k_group.order();
        let h_ord = h_group.order();
        let local_count = k_ord
            .checked_pow(u32::try_from(m).expect("slot count fits u32"))
            .expect("|K|^|X| fits usize");
        let mut elements = Vec::with_capacity(local_count * h_ord);
        for hub in 0..h_ord {
            for idx in 0..local_count {
                let mut tmp = idx;
                let mut local = vec![0usize; m];
                for slot in &mut local {
                    *slot = tmp % k_ord;
                    tmp /= k_ord;
                }
                elements.push(WreathElement { local, hub });
            }
        }
        Self {
            k_group,
            h_group,
            elements,
        }
    }

    /// Negative control: direct product `K × H` (order `|K|·|H|`, applying the SAME `k ∈ K`
    /// simultaneously to every slot).
    #[must_use]
    pub fn direct_product_subgroup(k_group: FiniteGroup, h_group: FiniteGroup) -> Self {
        let m = h_group.degree;
        let mut elements = Vec::with_capacity(k_group.order() * h_group.order());
        for hub in 0..h_group.order() {
            for k_idx in 0..k_group.order() {
                elements.push(WreathElement {
                    local: vec![k_idx; m],
                    hub,
                });
            }
        }
        Self {
            k_group,
            h_group,
            elements,
        }
    }

    #[must_use]
    pub fn order(&self) -> usize {
        self.elements.len()
    }

    /// Group product `(k'; h') · (k; h) = (i ↦ k'_i · k_{h'⁻¹(i)}; h' · h)`.
    #[must_use]
    pub fn compose(&self, lhs: &WreathElement, rhs: &WreathElement) -> WreathElement {
        let m = self.h_group.degree;
        let h_lhs_inv = &self.h_group.elements[self.h_group.inv(lhs.hub)];
        let local = (0..m)
            .map(|i| {
                self.k_group
                    .mul(lhs.local[i], rhs.local[h_lhs_inv.apply(i)])
            })
            .collect();
        let hub = self.h_group.mul(lhs.hub, rhs.hub);
        WreathElement { local, hub }
    }

    /// Action on an assignment `a: slot -> (module_type, orientation)`.
    #[must_use]
    pub fn act_on_assignment(
        &self,
        g: &WreathElement,
        assign: &[(usize, usize)],
    ) -> Vec<(usize, usize)> {
        let m = self.h_group.degree;
        assert_eq!(assign.len(), m);
        let h_inv = &self.h_group.elements[self.h_group.inv(g.hub)];
        (0..m)
            .map(|i| {
                let src = h_inv.apply(i);
                let (mtype, ori) = assign[src];
                let new_ori = self.k_group.elements[g.local[i]].apply(ori);
                (mtype, new_ori)
            })
            .collect()
    }

    /// Exact Burnside orbit count for `k_types` module types in `o = |orientations|` orientations
    /// over `m = |X|` slots.
    #[must_use]
    pub fn orbit_count(&self, k_types: u64) -> u128 {
        let mut sum = BigNat::zero();
        let k_big = BigNat::from_u64(k_types);
        for g in &self.elements {
            let h_perm = &self.h_group.elements[g.hub];
            let mut fixed = BigNat::one();
            for cyc in h_perm.cycles() {
                // Monodromy around cycle i_0 -> i_1 -> ... -> i_{L-1} -> i_0:
                // ori_{i_0} = (k_{i_0} ∘ k_{i_{L-1}} ∘ ... ∘ k_{i_1})(ori_{i_0}).
                let mut mono = self.k_group.identity_idx;
                for &slot in cyc.iter().skip(1) {
                    mono = self.k_group.mul(g.local[slot], mono);
                }
                mono = self.k_group.mul(g.local[cyc[0]], mono);
                let fix_oris = self.k_group.elements[mono].fixed_point_count() as u64;
                if fix_oris == 0 {
                    fixed = BigNat::zero();
                    break;
                }
                fixed = fixed.mul_nat(&k_big).mul_nat(&BigNat::from_u64(fix_oris));
            }
            sum = sum.add_nat(&fixed);
        }
        let ord = BigNat::from_u64(u64::try_from(self.order()).expect("order fits u64"));
        let (quot, rem) = sum.div_rem(&ord);
        assert!(
            rem.is_zero(),
            "wreath Burnside sum must be divisible by |G|"
        );
        quot.to_decimal()
            .parse::<u128>()
            .expect("wreath orbit count fits u128")
    }

    /// Exhaustive brute-force orbit count over all `(k_types · o)^m` raw assignments.
    #[must_use]
    pub fn brute_force_orbit_count(&self, k_types: usize) -> usize {
        let m = self.h_group.degree;
        let o = self.k_group.degree;
        let per_slot = k_types * o;
        let total = per_slot
            .checked_pow(u32::try_from(m).expect("m fits u32"))
            .expect("(k*o)^m fits usize");
        let mut reps: BTreeSet<Vec<(usize, usize)>> = BTreeSet::new();
        for idx in 0..total {
            let mut tmp = idx;
            let mut assign = Vec::with_capacity(m);
            for _ in 0..m {
                let code = tmp % per_slot;
                tmp /= per_slot;
                assign.push((code / o, code % o));
            }
            let rep = self
                .elements
                .iter()
                .map(|g| self.act_on_assignment(g, &assign))
                .min()
                .expect("wreath group nonempty");
            reps.insert(rep);
        }
        reps.len()
    }
}

/// Exact order `|K|^|X| · |H|` of the wreath product `K ≀ H`.
#[must_use]
pub fn wreath_product_order(k_order: usize, h_order: usize, slots: usize) -> usize {
    k_order
        .checked_pow(u32::try_from(slots).expect("slots fits u32"))
        .and_then(|p| p.checked_mul(h_order))
        .expect("|K|^|X| * |H| fits usize")
}

/// Port-invariance admission check for `K ≀ H`: `K` must preserve module port invariants
/// and `H` must preserve decorated hub ports before the wreath product is admitted.
#[must_use]
pub fn wreath_ports_admissible(
    k_group: &FiniteGroup,
    module_port_invariants: &[usize],
    h_group: &FiniteGroup,
    hub_port_decorations: &[usize],
) -> bool {
    let k_ok = module_port_invariants.len() == k_group.degree
        && k_group.elements.iter().all(|g| {
            (0..k_group.degree)
                .all(|i| module_port_invariants[g.apply(i)] == module_port_invariants[i])
        });
    let h_ok = hub_port_decorations.len() == h_group.degree
        && h_group.elements.iter().all(|g| {
            (0..h_group.degree).all(|i| hub_port_decorations[g.apply(i)] == hub_port_decorations[i])
        });
    k_ok && h_ok
}

/// Compendium D.5 Row 9 primary oracle: orbit count under `K ≀ H` for `k_types` module types.
#[must_use]
pub fn wreath_product_orbit_count(
    k_group: &FiniteGroup,
    h_group: &FiniteGroup,
    k_types: u64,
) -> u128 {
    WreathGroup::new(k_group.clone(), h_group.clone()).orbit_count(k_types)
}

// ============================================================================
// Row 10: Kleene iteration on a finite product of chains
// ============================================================================

/// Outcome trace of Kleene iteration `x₀ = ⊥, x_{k+1} = f(x_k)` on a finite product of chains.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KleeneTrace {
    pub iterates: Vec<Vec<usize>>,
    pub fixed_point: Option<Vec<usize>>,
    pub non_decreasing: bool,
    pub steps_to_converge: Option<usize>,
    pub height_sum: usize,
}

/// Componentwise partial order `a ≤ b` on a product of finite chains.
#[must_use]
pub fn chain_le(a: &[usize], b: &[usize]) -> bool {
    a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| x <= y)
}

/// Exhaustively check monotonicity of `f` on `∏_i {0, ..., heights[i]}` via every covering edge.
#[must_use]
pub fn is_monotone_chain_product(heights: &[usize], f: impl Fn(&[usize]) -> Vec<usize>) -> bool {
    let d = heights.len();
    let total: usize = heights.iter().map(|&h| h + 1).product();
    let mut x = vec![0usize; d];
    for idx in 0..total {
        let mut tmp = idx;
        for i in 0..d {
            let base = heights[i] + 1;
            x[i] = tmp % base;
            tmp /= base;
        }
        let fx = f(&x);
        assert_eq!(fx.len(), d);
        for i in 0..d {
            if x[i] < heights[i] {
                let mut y = x.clone();
                y[i] += 1;
                let fy = f(&y);
                if !chain_le(&fx, &fy) {
                    return false;
                }
            }
        }
    }
    true
}

/// Run Kleene iteration `x₀ = ⊥, x_{k+1} = f(x_k)` on `∏_i {0, ..., heights[i]}`.
///
/// Stops on the first fixed point `f(x_k) == x_k`, or once an already-seen iterate repeats
/// (oscillation) or `height_sum + 2` steps have elapsed.
#[must_use]
pub fn kleene_lfp_chain_product(
    heights: &[usize],
    f: impl Fn(&[usize]) -> Vec<usize>,
) -> KleeneTrace {
    let d = heights.len();
    let height_sum: usize = heights.iter().sum();
    let mut cur = vec![0usize; d];
    let mut iterates = vec![cur.clone()];
    let mut seen: BTreeSet<Vec<usize>> = BTreeSet::new();
    seen.insert(cur.clone());
    let mut non_decreasing = true;

    for step in 0..=(height_sum + 2) {
        let next = f(&cur);
        assert_eq!(next.len(), d, "Kleene map output dimension mismatch");
        for (i, (&val, &h)) in next.iter().zip(heights.iter()).enumerate() {
            assert!(
                val <= h,
                "coordinate {i} value {val} exceeds chain height {h}"
            );
        }
        if !chain_le(&cur, &next) {
            non_decreasing = false;
        }
        if next == cur {
            return KleeneTrace {
                iterates,
                fixed_point: Some(cur),
                non_decreasing,
                steps_to_converge: Some(step),
                height_sum,
            };
        }
        iterates.push(next.clone());
        if !seen.insert(next.clone()) {
            // Entered a cycle of length >= 2 (oscillation).
            return KleeneTrace {
                iterates,
                fixed_point: None,
                non_decreasing,
                steps_to_converge: None,
                height_sum,
            };
        }
        cur = next;
    }

    KleeneTrace {
        iterates,
        fixed_point: None,
        non_decreasing,
        steps_to_converge: None,
        height_sum,
    }
}

/// Exhaustively find the least fixed point of `f` on `∏_i {0, ..., heights[i]}` by visiting
/// every element of the lattice. Returns `None` if no fixed point or no least fixed point exists.
#[must_use]
pub fn brute_force_lfp_chain_product(
    heights: &[usize],
    f: impl Fn(&[usize]) -> Vec<usize>,
) -> Option<Vec<usize>> {
    let d = heights.len();
    let total: usize = heights.iter().map(|&h| h + 1).product();
    let mut fixed_points = Vec::new();
    let mut x = vec![0usize; d];
    for idx in 0..total {
        let mut tmp = idx;
        for i in 0..d {
            let base = heights[i] + 1;
            x[i] = tmp % base;
            tmp /= base;
        }
        if f(&x) == x {
            fixed_points.push(x.clone());
        }
    }
    if fixed_points.is_empty() {
        return None;
    }
    fixed_points
        .iter()
        .find(|cand| fixed_points.iter().all(|other| chain_le(cand, other)))
        .cloned()
}
