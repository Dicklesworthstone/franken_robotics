//! Real orthogonal isometries over the rational and cyclotomic kernels.
//! The constructor alone establishes orthogonality and determinant sign.

use super::{Budget, Cyclotomic, CyclotomicField, Error, Field};
use frob_core::exact::linalg::determinant;
use std::array::from_fn;

pub trait Coordinates: Field {
    fn real_coordinate(&mut self, x: &Self::Element) -> Result<(), Error>;
}

impl Coordinates for Budget {
    fn real_coordinate(&mut self, x: &Self::Element) -> Result<(), Error> {
        self.admit(x)
    }
}

impl<const M: u32> Coordinates for CyclotomicField<M> {
    fn real_coordinate(&mut self, x: &Self::Element) -> Result<(), Error> {
        if self.is_real(x)? {
            Ok(())
        } else {
            Err(Error::NonRepresentable)
        }
    }
}

pub type Matrix<T> = [[T; 3]; 3];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExactIsometry<T> {
    p: Matrix<T>,
    t: [T; 3],
    det: i8,
}

fn negate<T, F: Field<Element = T>>(f: &mut F, x: &T) -> Result<T, Error> {
    f.sub(&f.zero(), x)
}

fn dot<T, F: Field<Element = T>>(f: &mut F, a: &[T; 3], b: &[T; 3]) -> Result<T, Error> {
    let mut sum = f.zero();
    for (x, y) in a.iter().zip(b) {
        let term = f.mul(x, y)?;
        sum = f.add(&sum, &term)?;
    }
    Ok(sum)
}

fn transpose<T: Clone>(p: &Matrix<T>) -> Matrix<T> {
    from_fn(|i| from_fn(|j| p[j][i].clone()))
}

impl<T: Clone + PartialEq> ExactIsometry<T> {
    pub fn identity<F: Coordinates<Element = T>>(f: &F) -> Self {
        Self {
            p: from_fn(|i| from_fn(|j| if i == j { f.one() } else { f.zero() })),
            t: from_fn(|_| f.zero()),
            det: 1,
        }
    }

    /// Check PᵀP exactly. No conjugation is used for the real coordinates.
    pub fn is_orthogonal<F: Coordinates<Element = T>>(
        f: &mut F,
        p: &Matrix<T>,
    ) -> Result<bool, Error> {
        for x in p.iter().flatten() {
            f.real_coordinate(x)?
        }
        let columns = transpose(p);
        for (i, a) in columns.iter().enumerate() {
            for (j, b) in columns[..=i].iter().enumerate() {
                let expected = if i == j { f.one() } else { f.zero() };
                if dot(f, a, b)? != expected {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    pub fn new<F: Coordinates<Element = T>>(
        f: &mut F,
        p: Matrix<T>,
        t: [T; 3],
    ) -> Result<Self, Error> {
        for x in &t {
            f.real_coordinate(x)?
        }
        if !Self::is_orthogonal(f, &p)? {
            return Err(Error::InvalidShape);
        }
        let rows = p.each_ref().map(|row| row.to_vec());
        let value = determinant(f, &rows)?;
        let one = f.one();
        let det = if value == one {
            1
        } else if value == negate(f, &one)? {
            -1
        } else {
            return Err(Error::InvalidShape);
        };
        Ok(Self { p, t, det })
    }

    #[must_use]
    pub fn linear(&self) -> &Matrix<T> {
        &self.p
    }
    #[must_use]
    pub fn translation(&self) -> &[T; 3] {
        &self.t
    }
    #[must_use]
    pub fn determinant(&self) -> i8 {
        self.det
    }

    pub fn polar<F: Coordinates<Element = T>>(
        &self,
        f: &mut F,
        x: &[T; 3],
    ) -> Result<[T; 3], Error> {
        for a in x {
            f.real_coordinate(a)?
        }
        Ok([
            dot(f, &self.p[0], x)?,
            dot(f, &self.p[1], x)?,
            dot(f, &self.p[2], x)?,
        ])
    }

    pub fn axial<F: Coordinates<Element = T>>(
        &self,
        f: &mut F,
        x: &[T; 3],
    ) -> Result<[T; 3], Error> {
        let mut v = self.polar(f, x)?;
        if self.det < 0 {
            for a in &mut v {
                *a = negate(f, a)?
            }
        }
        Ok(v)
    }

    pub fn point<F: Coordinates<Element = T>>(
        &self,
        f: &mut F,
        x: &[T; 3],
    ) -> Result<[T; 3], Error> {
        let mut v = self.polar(f, x)?;
        for (a, b) in v.iter_mut().zip(&self.t) {
            *a = f.add(a, b)?
        }
        Ok(v)
    }

    /// Apply rhs first. Products of orthogonal matrices are orthogonal.
    pub fn compose<F: Coordinates<Element = T>>(
        &self,
        f: &mut F,
        rhs: &Self,
    ) -> Result<Self, Error> {
        let mut p = self.p.clone();
        let cols = transpose(&rhs.p);
        for (row, a) in p.iter_mut().zip(&self.p) {
            for (x, b) in row.iter_mut().zip(&cols) {
                *x = dot(f, a, b)?
            }
        }
        Ok(Self {
            p,
            t: self.point(f, &rhs.t)?,
            det: self.det * rhs.det,
        })
    }

    pub fn inverse<F: Coordinates<Element = T>>(&self, f: &mut F) -> Result<Self, Error> {
        let mut result = Self {
            p: transpose(&self.p),
            t: self.t.clone(),
            det: self.det,
        };
        result.t = result.polar(f, &self.t)?;
        for x in &mut result.t {
            *x = negate(f, x)?
        }
        Ok(result)
    }
}

impl<const M: u32> CyclotomicField<M> {
    fn rotation(&mut self, n: u32, axis: usize) -> Result<Matrix<Cyclotomic<M>>, Error> {
        let (c, s) = self.trig(n)?;
        let (i, j) = ((axis + 1) % 3, (axis + 2) % 3);
        let mut p = ExactIsometry::identity(self).p;
        p[i][i] = c.clone();
        p[j][j] = c;
        p[i][j] = negate(self, &s)?;
        p[j][i] = s;
        Ok(p)
    }

    pub fn rotation_x(&mut self, n: u32) -> Result<Matrix<Cyclotomic<M>>, Error> {
        self.rotation(n, 0)
    }
    pub fn rotation_y(&mut self, n: u32) -> Result<Matrix<Cyclotomic<M>>, Error> {
        self.rotation(n, 1)
    }
    pub fn rotation_z(&mut self, n: u32) -> Result<Matrix<Cyclotomic<M>>, Error> {
        self.rotation(n, 2)
    }
}
