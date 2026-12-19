//! Deterministic elimination over an exact field. Pivots are the first
//! nonzero entries in source order. No tolerance changes the computed rank.
use super::{Budget, Error, Rational};
use std::cmp::Ordering;

/// Field implementations carry their arithmetic context and check that
/// each coefficient belongs to the same field and fits its declared size.
pub trait Field {
    type Element: Clone + PartialEq;
    fn zero(&self) -> Self::Element;
    fn one(&self) -> Self::Element;
    fn admit(&mut self, x: &Self::Element) -> Result<(), Error>;
    fn add(&mut self, a: &Self::Element, b: &Self::Element) -> Result<Self::Element, Error>;
    fn sub(&mut self, a: &Self::Element, b: &Self::Element) -> Result<Self::Element, Error>;
    fn mul(&mut self, a: &Self::Element, b: &Self::Element) -> Result<Self::Element, Error>;
    fn div(&mut self, a: &Self::Element, b: &Self::Element) -> Result<Self::Element, Error>;
}

pub trait OrderedField: Field {
    fn sign(&self, x: &Self::Element) -> Ordering;
}

impl Field for Budget {
    type Element = Rational;
    fn zero(&self) -> Rational {
        Rational::from(0)
    }
    fn one(&self) -> Rational {
        Rational::from(1)
    }
    fn admit(&mut self, x: &Rational) -> Result<(), Error> {
        Budget::admit(self, x)
    }
    fn add(&mut self, a: &Rational, b: &Rational) -> Result<Rational, Error> {
        a.plus(b, self)
    }
    fn sub(&mut self, a: &Rational, b: &Rational) -> Result<Rational, Error> {
        a.minus(b, self)
    }
    fn mul(&mut self, a: &Rational, b: &Rational) -> Result<Rational, Error> {
        a.times(b, self)
    }
    fn div(&mut self, a: &Rational, b: &Rational) -> Result<Rational, Error> {
        a.divide(b, self)
    }
}

impl OrderedField for Budget {
    fn sign(&self, x: &Rational) -> Ordering {
        x.sign()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reduction<T> {
    pub rows: Vec<Vec<T>>,
    pub pivots: Vec<usize>,
}

fn validate<F: Field>(field: &mut F, matrix: &[Vec<F::Element>]) -> Result<usize, Error> {
    let columns = matrix.first().map_or(0, Vec::len);
    for row in matrix {
        if row.len() != columns {
            return Err(Error::InvalidShape);
        }
        for x in row {
            field.admit(x)?;
        }
    }
    Ok(columns)
}

fn eliminate<F: Field>(
    field: &mut F,
    mut rows: Vec<Vec<F::Element>>,
    columns: usize,
    mut determinant: Option<&mut F::Element>,
) -> Result<Reduction<F::Element>, Error> {
    let zero = field.zero();
    let mut pivots = Vec::new();
    for col in 0..columns {
        let r = pivots.len();
        let Some(p) = (r..rows.len()).find(|&i| rows[i][col] != zero) else {
            if let Some(d) = determinant.as_deref_mut() {
                *d = zero.clone();
                break;
            }
            continue;
        };
        rows.swap(r, p);
        let pivot = rows[r][col].clone();
        if let Some(d) = determinant.as_deref_mut() {
            let prod = field.mul(d, &pivot)?;
            *d = if r == p {
                prod
            } else {
                field.sub(&zero, &prod)?
            };
        }
        for x in &mut rows[r][col..] {
            *x = field.div(x, &pivot)?;
        }
        let pivot_row = rows[r][col..].to_vec();
        for (i, row) in rows.iter_mut().enumerate() {
            if i == r || row[col] == zero {
                continue;
            }
            let scale = row[col].clone();
            for (x, q) in row[col..].iter_mut().zip(&pivot_row) {
                let sub = field.mul(&scale, q)?;
                *x = field.sub(x, &sub)?;
            }
        }
        pivots.push(col);
    }
    Ok(Reduction { rows, pivots })
}

pub fn rref<F: Field>(
    field: &mut F,
    matrix: &[Vec<F::Element>],
) -> Result<Reduction<F::Element>, Error> {
    let n = validate(field, matrix)?;
    eliminate(field, matrix.to_vec(), n, None)
}
pub fn rank<F: Field>(field: &mut F, matrix: &[Vec<F::Element>]) -> Result<usize, Error> {
    Ok(rref(field, matrix)?.pivots.len())
}

/// Basis vectors in increasing order of the corresponding free column.
pub fn nullspace<F: Field>(
    field: &mut F,
    matrix: &[Vec<F::Element>],
) -> Result<Vec<Vec<F::Element>>, Error> {
    let reduced = rref(field, matrix)?;
    let n = matrix.first().map_or(0, Vec::len);
    let mut basis = Vec::with_capacity(n - reduced.pivots.len());
    let zero = field.zero();
    for free in 0..n {
        if reduced.pivots.binary_search(&free).is_ok() {
            continue;
        }
        let mut v = vec![zero.clone(); n];
        v[free] = field.one();
        for (row, &p) in reduced.rows.iter().zip(&reduced.pivots) {
            v[p] = field.sub(&zero, &row[free])?;
        }
        basis.push(v);
    }
    Ok(basis)
}

/// Solve a square system with a unique solution by reducing [A | b].
pub fn solve<F: Field>(
    field: &mut F,
    matrix: &[Vec<F::Element>],
    rhs: &[F::Element],
) -> Result<Vec<F::Element>, Error> {
    let n = validate(field, matrix)?;
    if matrix.len() != n || rhs.len() != n {
        return Err(Error::InvalidShape);
    }
    let mut augmented = matrix.to_vec();
    for (row, y) in augmented.iter_mut().zip(rhs) {
        field.admit(y)?;
        row.push(y.clone());
    }
    let reduced = eliminate(field, augmented, n, None)?;
    if reduced.pivots.len() != n {
        return Err(Error::Singular);
    }
    Ok(reduced
        .rows
        .into_iter()
        .map(|mut row| row.swap_remove(n))
        .collect())
}

pub fn determinant<F: Field>(
    field: &mut F,
    matrix: &[Vec<F::Element>],
) -> Result<F::Element, Error> {
    let n = validate(field, matrix)?;
    if matrix.len() != n {
        return Err(Error::InvalidShape);
    }
    let mut d = field.one();
    field.admit(&d)?;
    eliminate(field, matrix.to_vec(), n, Some(&mut d))?;
    Ok(d)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ldlt<T> {
    pub lower: Vec<Vec<T>>,
    pub diagonal: Vec<T>,
    pub signs: Vec<Ordering>,
}

/// Unpivoted symmetric LDLᵀ. A zero diagonal is admissible exactly when
/// the reduced column below it vanishes. Otherwise a block pivot would
/// be needed, so the routine refuses to invent a scalar pivot sign.
pub fn ldlt<F: OrderedField>(
    field: &mut F,
    matrix: &[Vec<F::Element>],
) -> Result<Ldlt<F::Element>, Error> {
    let n = validate(field, matrix)?;
    if n != matrix.len() {
        return Err(Error::InvalidShape);
    }
    if matrix
        .iter()
        .enumerate()
        .any(|(i, row)| (0..i).any(|j| row[j] != matrix[j][i]))
    {
        return Err(Error::NotSymmetric);
    }
    let zero = field.zero();
    let mut lower = vec![vec![zero.clone(); n]; n];
    let mut diagonal = Vec::with_capacity(n);
    let mut signs = Vec::with_capacity(n);
    for j in 0..n {
        lower[j][j] = field.one();
        for i in j..n {
            let mut residual = matrix[i][j].clone();
            for (k, d) in diagonal.iter().take(j).enumerate() {
                let left = field.mul(&lower[i][k], d)?;
                let term = field.mul(&left, &lower[j][k])?;
                residual = field.sub(&residual, &term)?;
            }
            if i == j {
                signs.push(field.sign(&residual));
                diagonal.push(residual);
            } else if diagonal[j] != zero {
                lower[i][j] = field.div(&residual, &diagonal[j])?;
            } else if residual != zero {
                return Err(Error::ZeroPivot(j));
            }
        }
    }
    Ok(Ldlt {
        lower,
        diagonal,
        signs,
    })
}
