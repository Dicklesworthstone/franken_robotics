//! Central idempotents and exact signed Reynolds averages.

use super::character::{RootSum, Sum, quotient};
use super::{Characters, Error, Field, Group, MAX_PERIOD, Result, SignedPermOp};
use std::collections::BTreeMap;
use std::sync::{
    Arc,
    atomic::{AtomicU32, Ordering},
};

/// Entries in each column are sparse on a single channel orbit. The
/// common denominator is the group order, including for zero projectors.
#[derive(Clone, Debug)]
pub struct Projector {
    columns: Vec<BTreeMap<usize, RootSum>>,
    order: usize,
    period: usize,
    peak: Arc<AtomicU32>,
}

// Diagnostics do not affect equality of the exact operators.
impl PartialEq for Projector {
    fn eq(&self, other: &Self) -> bool {
        self.compatible(other) && self.columns == other.columns
    }
}
impl Eq for Projector {}

impl Characters<'_> {
    pub fn projector(&self, action: &[SignedPermOp], row: usize) -> Result<Projector> {
        self.project(action, row, true)
    }

    #[cfg(feature = "testkit-projectors")]
    pub fn projector_without_conjugate(
        &self,
        action: &[SignedPermOp],
        row: usize,
    ) -> Result<Projector> {
        self.project(action, row, false)
    }

    fn project(&self, action: &[SignedPermOp], row: usize, conjugate: bool) -> Result<Projector> {
        let n = self.group.validate_action(action)?;
        let chi = self
            .rows
            .get(row)
            .ok_or_else(|| Error::Invalid("character index".into()))?;
        let mut f = self.field.clone();
        let mut columns = Vec::with_capacity(n);
        for j in 0..n {
            let mut by_row = BTreeMap::new();
            for (&k, op) in self.group.class_of.iter().zip(action) {
                let c = if conjugate {
                    self.group.classes[k].inverse
                } else {
                    k
                };
                let term = by_row.entry(op.perm[j]).or_insert([0; MAX_PERIOD]);
                chi.values[c].add_to(&mut f, term, i64::from(op.signs[j]) * chi.degree as i64)?;
            }
            let mut column = BTreeMap::new();
            for (i, sum) in by_row {
                let value = RootSum::reduce(&mut f, sum)?;
                if value.integer() != Some(0) {
                    column.insert(i, value);
                }
            }
            columns.push(column);
        }
        self.peak.fetch_max(f.arithmetic.peak(), Ordering::Relaxed);
        Ok(Projector {
            columns,
            order: self.group.order(),
            period: f.period(),
            peak: Arc::clone(&self.peak),
        })
    }
}

impl Projector {
    pub fn dimension(&self) -> usize {
        self.columns.len()
    }
    pub fn denominator(&self) -> usize {
        self.order
    }
    pub fn numerator(&self, i: usize, j: usize) -> Option<&RootSum> {
        self.columns.get(j)?.get(&i)
    }

    /// tr(ρ(g) P) times the common denominator. This distinguishes
    /// conjugate characters even when idempotence and rank cannot.
    pub fn trace_numerator(&self, op: &SignedPermOp) -> Result<RootSum> {
        op.validate(self.columns.len())?;
        let mut f = Field::new(self.period)?;
        let mut sum = [0; MAX_PERIOD];
        for (i, &j) in op.perm.iter().enumerate() {
            if let Some(x) = self.numerator(i, j) {
                x.add_to(&mut f, &mut sum, i64::from(op.signs[i]))?;
            }
        }
        let trace = RootSum::reduce(&mut f, sum)?;
        self.peak.fetch_max(f.arithmetic.peak(), Ordering::Relaxed);
        Ok(trace)
    }

    pub fn rank(&self) -> Result<usize> {
        let identity = SignedPermOp::identity(self.dimension());
        let trace = self.trace_numerator(&identity)?;
        let mut sum = [0; MAX_PERIOD];
        sum[..trace.coefficients().len()].copy_from_slice(trace.coefficients());
        usize::try_from(quotient(&sum, self.order as i64)?)
            .map_err(|_| Error::Inconsistent("negative projector trace"))
    }

    /// Equality of ρ(g) P ρ(g)⁻¹ and P. The signed action permutes the
    /// entries bijectively, so checking the nonzero support suffices.
    pub fn commutes_with(&self, op: &SignedPermOp) -> Result<bool> {
        op.validate(self.dimension())?;
        for (j, column) in self.columns.iter().enumerate() {
            for (&i, x) in column {
                let Some(y) = self.numerator(op.perm[i], op.perm[j]) else {
                    return Ok(false);
                };
                let sign = i64::from(op.signs[i] * op.signs[j]);
                if x.coefficients().len() != y.coefficients().len()
                    || x.coefficients()
                        .iter()
                        .zip(y.coefficients())
                        .any(|(&a, &b)| a != sign * b)
                {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    /// Apply the matrix to the actual C_n eigenvector w_k = z^(-jk).
    /// A conjugate swap is invisible to a rank or idempotence check.
    #[cfg(feature = "testkit-projectors")]
    pub fn fixes_fourier_mode(&self, j: usize) -> Result<bool> {
        let n = self.period;
        if self.dimension() != n || j >= n {
            return Err(Error::Invalid(
                "Fourier mode outside the natural cyclic action".into(),
            ));
        }
        let mut f = Field::new(n)?;
        let mut image = vec![[0; MAX_PERIOD]; n];
        for (k, column) in self.columns.iter().enumerate() {
            for (&i, x) in column {
                for (l, &a) in x.coefficients().iter().enumerate() {
                    f.arithmetic
                        .add(&mut image[i][(l + n - j * k % n) % n], a)?;
                }
            }
        }
        let mut equal = true;
        for (i, row) in image.iter_mut().enumerate() {
            f.arithmetic
                .add(&mut row[(n - j * i % n) % n], -(self.order as i64))?;
            f.reduce(row)?;
            equal &= *row == [0; MAX_PERIOD];
        }
        self.peak.fetch_max(f.arithmetic.peak(), Ordering::Relaxed);
        Ok(equal)
    }

    fn compatible(&self, other: &Self) -> bool {
        self.order == other.order
            && self.period == other.period
            && self.dimension() == other.dimension()
    }

    /// Test P Q = R with no divisions. None denotes a zero product.
    pub fn product_is(&self, b: &Self, expected: Option<&Self>) -> Result<bool> {
        if !self.compatible(b) || expected.is_some_and(|x| !self.compatible(x)) {
            return Err(Error::Invalid("incompatible projectors".into()));
        }
        let mut f = Field::new(self.period)?;
        for (j, column) in b.columns.iter().enumerate() {
            let mut values: BTreeMap<usize, Sum> = BTreeMap::new();
            for (&k, y) in column {
                for (&i, x) in &self.columns[k] {
                    x.product_into(y, &mut f, values.entry(i).or_insert([0; MAX_PERIOD]), 1)?;
                }
            }
            if let Some(c) = expected {
                for (&i, z) in &c.columns[j] {
                    z.add_to(
                        &mut f,
                        values.entry(i).or_insert([0; MAX_PERIOD]),
                        -(self.order as i64),
                    )?;
                }
            }
            for mut v in values.into_values() {
                f.reduce(&mut v)?;
                if v != [0; MAX_PERIOD] {
                    self.peak.fetch_max(f.arithmetic.peak(), Ordering::Relaxed);
                    return Ok(false);
                }
            }
        }
        self.peak.fetch_max(f.arithmetic.peak(), Ordering::Relaxed);
        Ok(true)
    }

    pub fn partition(projectors: &[Self]) -> Result<bool> {
        let p = projectors
            .first()
            .ok_or_else(|| Error::Invalid("empty projector list".into()))?;
        if !projectors.iter().all(|x| x.compatible(p)) {
            return Err(Error::Invalid("incompatible projectors".into()));
        }
        let mut f = Field::new(p.period)?;
        for j in 0..p.dimension() {
            let mut values: BTreeMap<usize, Sum> = BTreeMap::new();
            for q in projectors {
                for (&i, x) in &q.columns[j] {
                    x.add_to(&mut f, values.entry(i).or_insert([0; MAX_PERIOD]), 1)?;
                }
            }
            f.arithmetic.add(
                &mut values.entry(j).or_insert([0; MAX_PERIOD])[0],
                -(p.order as i64),
            )?;
            if values.values().any(|v| *v != [0; MAX_PERIOD]) {
                p.peak.fetch_max(f.arithmetic.peak(), Ordering::Relaxed);
                return Ok(false);
            }
        }
        p.peak.fetch_max(f.arithmetic.peak(), Ordering::Relaxed);
        Ok(true)
    }
}

/// Common-denominator, row-major rational matrix. Canonical reduction
/// gives a direct idempotence and invariance comparison.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RationalMatrix {
    rows: usize,
    cols: usize,
    numerators: Vec<i64>,
    denominator: i64,
}

fn budget() -> Error {
    Error::Budget {
        expression: "rational Reynolds numerator or denominator",
        bits: 64,
        limit: 63,
    }
}

fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

impl RationalMatrix {
    pub fn new(
        rows: usize,
        cols: usize,
        mut numerators: Vec<i64>,
        denominator: i64,
    ) -> Result<Self> {
        super::check_dim(rows)?;
        super::check_dim(cols)?;
        if denominator <= 0 || numerators.len() != rows * cols {
            return Err(Error::Invalid(
                "invalid rational matrix dimensions or denominator".into(),
            ));
        }
        let factor = numerators
            .iter()
            .fold(denominator as u64, |g, x| gcd(g, x.unsigned_abs())) as i64;
        for x in &mut numerators {
            *x /= factor;
            if *x == i64::MIN {
                return Err(budget());
            }
        }
        Ok(Self {
            rows,
            cols,
            numerators,
            denominator: denominator / factor,
        })
    }

    pub fn denominator(&self) -> i64 {
        self.denominator
    }
    pub fn numerators(&self) -> &[i64] {
        &self.numerators
    }
    pub fn shape(&self) -> (usize, usize) {
        (self.rows, self.cols)
    }
}

impl Group {
    /// Average B(g) W A(g)^T over all group elements. In particular
    /// a sign-reversing stabilizer contributes zero on its whole orbit.
    pub fn reynolds(
        &self,
        input: &[SignedPermOp],
        output: &[SignedPermOp],
        w: &RationalMatrix,
    ) -> Result<RationalMatrix> {
        let cols = self.validate_action(input)?;
        let rows = self.validate_action(output)?;
        if w.shape() != (rows, cols) {
            return Err(Error::Invalid("wrong Reynolds source shape".into()));
        }
        let den = w
            .denominator
            .checked_mul(self.order() as i64)
            .ok_or_else(budget)?;
        let mut numerators = vec![0_i64; rows * cols];
        for (a, b) in input.iter().zip(output) {
            for i in 0..rows {
                for j in 0..cols {
                    let idx = b.perm[i] * cols + a.perm[j];
                    let v = w.numerators[i * cols + j] * i64::from(b.signs[i] * a.signs[j]);
                    numerators[idx] = numerators[idx]
                        .checked_add(v)
                        .filter(|&x| x != i64::MIN)
                        .ok_or_else(budget)?;
                }
            }
        }
        RationalMatrix::new(rows, cols, numerators, den)
    }

    /// Integer basis of Fix(H), for a subgroup H given by any generating
    /// list of element indices. A path with incompatible signs forces the
    /// entire connected component to zero.
    pub fn fixed_subspace(
        &self,
        action: &[SignedPermOp],
        generators: &[usize],
    ) -> Result<Vec<Vec<i8>>> {
        let dim = self.validate_action(action)?;
        if generators.iter().any(|&g| g >= self.order()) {
            return Err(Error::Invalid("invalid subgroup element".into()));
        }
        let mut used = vec![false; dim];
        let mut basis = Vec::new();
        for root in 0..dim {
            if used[root] {
                continue;
            }
            let mut vector = vec![0; dim];
            vector[root] = 1;
            used[root] = true;
            let mut work = vec![root];
            let mut conflict = false;
            while let Some(i) = work.pop() {
                for &g in generators {
                    let j = action[g].perm[i];
                    let x = vector[i] * action[g].signs[i];
                    if vector[j] == 0 {
                        vector[j] = x;
                        used[j] = true;
                        work.push(j);
                    } else if vector[j] != x {
                        conflict = true;
                    }
                }
            }
            if !conflict {
                basis.push(vector);
            }
        }
        Ok(basis)
    }
}
