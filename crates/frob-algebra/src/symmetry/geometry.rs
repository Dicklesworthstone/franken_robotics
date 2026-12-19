//! Exact geometry shared by colouring, candidate generation and descent.

use super::{ArithmeticError, PseudoInertia, Rational, Screw, Vector};
use crate::field::{Coordinates, Cyclotomic, CyclotomicField, ExactIsometry};
use frob_core::exact::{Budget, linalg::Field};
use std::cmp::Ordering;

type R<T> = Result<T, ArithmeticError>;

/// Scalar operations needed in addition to the exact field kernel. In
/// particular, an ordering is needed for limit signs and tolerance tests,
/// not for sorting approximate eigenvalues.
pub trait Geometry: Coordinates {
    fn coefficients_of(&mut self, x: &Self::Element) -> R<Vec<Rational>>;
    fn lift(&mut self, x: &Rational) -> R<Self::Element>;
    fn ordering(&mut self, x: &Self::Element) -> R<Ordering>;
    fn peak(&self) -> usize;
}

impl Geometry for Budget {
    fn coefficients_of(&mut self, x: &Rational) -> R<Vec<Rational>> {
        self.admit(x)?;
        Ok(vec![x.clone()])
    }
    fn lift(&mut self, x: &Rational) -> R<Rational> {
        self.admit(x)?;
        Ok(x.clone())
    }
    fn ordering(&mut self, x: &Rational) -> R<Ordering> {
        self.admit(x)?;
        Ok(x.sign())
    }
    fn peak(&self) -> usize {
        self.peak_bits()
    }
}

impl<const M: u32> Geometry for CyclotomicField<M> {
    fn coefficients_of(&mut self, x: &Self::Element) -> R<Vec<Rational>> {
        self.coefficients(x)
    }
    fn lift(&mut self, x: &Rational) -> R<Cyclotomic<M>> {
        self.polynomial(std::slice::from_ref(x))
    }
    fn ordering(&mut self, x: &Self::Element) -> R<Ordering> {
        let real = self.real(x)?;
        self.real_sign(&real)
    }
    fn peak(&self) -> usize {
        self.budget().peak_bits()
    }
}

pub(super) fn three<T>(mut apply: impl FnMut(usize) -> R<T>) -> R<[T; 3]> {
    Ok([apply(0)?, apply(1)?, apply(2)?])
}

pub(super) fn sub<T, F: Field<Element = T>>(
    f: &mut F,
    a: &Vector<T>,
    b: &Vector<T>,
) -> R<Vector<T>> {
    three(|i| f.sub(&a[i], &b[i]))
}

pub(super) fn signed<T: Clone, F: Field<Element = T>>(f: &mut F, x: &T, sign: i8) -> R<T> {
    if sign == 1 {
        Ok(x.clone())
    } else {
        f.sub(&f.zero(), x)
    }
}

pub(super) fn absolute<T: Clone, F: Geometry<Element = T>>(f: &mut F, x: &T) -> R<T> {
    if f.ordering(x)?.is_lt() {
        f.sub(&f.zero(), x)
    } else {
        Ok(x.clone())
    }
}

pub(super) fn close<T: Clone + PartialEq, F: Geometry<Element = T>>(
    f: &mut F,
    a: &T,
    b: &T,
    tolerance: Option<&T>,
) -> R<bool> {
    if a == b {
        return Ok(true);
    }
    let Some(tol) = tolerance else {
        return Ok(false);
    };
    let delta = f.sub(a, b)?;
    let distance = absolute(f, &delta)?;
    let residual = f.sub(&distance, tol)?;
    Ok(!f.ordering(&residual)?.is_gt())
}

pub(super) fn aligned<T: Clone + PartialEq, F: Geometry<Element = T>>(
    f: &mut F,
    a: &Vector<T>,
    b: &Vector<T>,
    tol: Option<&T>,
) -> R<bool> {
    for (x, y) in a.iter().zip(b) {
        if !close(f, x, y, tol)? {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(super) fn cross<T, F: Field<Element = T>>(
    f: &mut F,
    a: &Vector<T>,
    b: &Vector<T>,
) -> R<Vector<T>> {
    three(|i| {
        let (j, k) = ((i + 1) % 3, (i + 2) % 3);
        let x = f.mul(&a[j], &b[k])?;
        let y = f.mul(&a[k], &b[j])?;
        f.sub(&x, &y)
    })
}

pub(super) fn dot<T, F: Field<Element = T>>(f: &mut F, a: &[T], b: &[T]) -> R<T> {
    let mut out = f.zero();
    for (x, y) in a.iter().zip(b) {
        let term = f.mul(x, y)?;
        out = f.add(&out, &term)?;
    }
    Ok(out)
}

/// Transform a twist with angular components first. Translation couples
/// the new angular velocity to the linear part about the new origin.
pub fn transform_screw<T: Clone + PartialEq, F: Coordinates<Element = T>>(
    f: &mut F,
    g: &ExactIsometry<T>,
    screw: &Screw<T>,
) -> R<Screw<T>> {
    let angular = g.axial(f, &screw.angular)?;
    let offset = cross(f, g.translation(), &angular)?;
    let v = g.polar(f, &screw.linear)?;
    Ok(Screw {
        angular,
        linear: three(|i| f.add(&v[i], &offset[i]))?,
    })
}

/// The dual transformation in moment, force order.
pub fn transform_wrench<T: Clone + PartialEq, F: Coordinates<Element = T>>(
    f: &mut F,
    g: &ExactIsometry<T>,
    moment: &Vector<T>,
    force: &Vector<T>,
) -> R<(Vector<T>, Vector<T>)> {
    let force = g.polar(f, force)?;
    let offset = cross(f, g.translation(), &force)?;
    let t = g.axial(f, moment)?;
    Ok((three(|i| f.add(&t[i], &offset[i]))?, force))
}

/// Pseudo-inertia transforms by G J Gᵀ, including both first-moment
/// terms and the mass times the outer product of the translation.
pub fn transform_inertia<T: Clone + PartialEq, F: Coordinates<Element = T>>(
    f: &mut F,
    g: &ExactIsometry<T>,
    p: &PseudoInertia<T>,
) -> R<PseudoInertia<T>> {
    let h = std::array::from_fn::<_, 4, _>(|i| {
        std::array::from_fn::<_, 4, _>(|j| match (i, j) {
            (3, 3) => f.one(),
            (3, _) => f.zero(),
            (_, 3) => g.translation()[i].clone(),
            _ => g.linear()[i][j].clone(),
        })
    });
    let mut left = p.clone();
    for (i, row) in left.iter_mut().enumerate() {
        for (j, x) in row.iter_mut().enumerate() {
            let col: [T; 4] = std::array::from_fn(|k| p[k][j].clone());
            *x = dot(f, &h[i], &col)?;
        }
    }
    let mut image = p.clone();
    for (i, row) in image.iter_mut().enumerate() {
        for (j, x) in row.iter_mut().enumerate() {
            *x = dot(f, &left[i], &h[j])?;
        }
    }
    Ok(image)
}
