//! A rigid displacement from the common home frame. With rational
//! tangent-half-angle coordinates this needs no trigonometric rounding.
use super::{Error, Screw};
use frob_core::exact::{Budget, Rational as Q};
use frob_design::kinematics::{Generator, Vector};

pub(super) fn zero() -> Vector {
    std::array::from_fn(|_| Q::from(0))
}

fn vector(mut entry: impl FnMut(usize) -> Result<Q, Error>) -> Result<Vector, Error> {
    Ok([entry(0)?, entry(1)?, entry(2)?])
}

fn add(x: &Vector, y: &Vector, b: &mut Budget) -> Result<Vector, Error> {
    vector(|i| Ok(x[i].plus(&y[i], b)?))
}

fn sub(x: &Vector, y: &Vector, b: &mut Budget) -> Result<Vector, Error> {
    vector(|i| Ok(x[i].minus(&y[i], b)?))
}

fn scaled(x: &Vector, k: &Q, b: &mut Budget) -> Result<Vector, Error> {
    vector(|i| Ok(x[i].times(k, b)?))
}

pub(super) fn dot(x: &Vector, y: &Vector, b: &mut Budget) -> Result<Q, Error> {
    let mut s = Q::from(0);
    for (a, c) in x.iter().zip(y) {
        s = s.plus(&a.times(c, b)?, b)?;
    }
    Ok(s)
}

pub(super) fn cross(x: &Vector, y: &Vector, b: &mut Budget) -> Result<Vector, Error> {
    vector(|i| {
        let j = (i + 1) % 3;
        let k = (i + 2) % 3;
        Ok(x[j].times(&y[k], b)?.minus(&x[k].times(&y[j], b)?, b)?)
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Pose {
    // Columns of a rotation matrix, ordered x,y,z.
    columns: [Vector; 3],
    origin: Vector,
}

impl Pose {
    pub(super) fn agrees(
        &self,
        other: &Self,
        tolerance: &Q,
        b: &mut Budget,
    ) -> Result<bool, Error> {
        if tolerance.is_zero() {
            return Ok(self == other);
        }
        let coords = |p: &Self| -> Vec<Q> {
            p.columns
                .iter()
                .flatten()
                .chain(&p.origin)
                .cloned()
                .collect()
        };
        for (x, y) in coords(self).iter().zip(coords(other)) {
            if &x.minus(&y, b)? > tolerance || &y.minus(x, b)? > tolerance {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub(super) fn identity() -> Self {
        Self {
            columns: std::array::from_fn(|i| std::array::from_fn(|j| Q::from(i64::from(i == j)))),
            origin: zero(),
        }
    }

    fn rotate(&self, x: &Vector, b: &mut Budget) -> Result<Vector, Error> {
        let mut y = zero();
        for (axis, k) in self.columns.iter().zip(x) {
            if !k.is_zero() {
                y = add(&y, &scaled(axis, k, b)?, b)?;
            }
        }
        Ok(y)
    }

    /// Apply Ad_g in angular-then-linear order. The moment at the
    /// world origin includes the translation of the parent frame.
    pub(super) fn screw(&self, g: &Generator, b: &mut Budget) -> Result<Screw, Error> {
        let (w, v) = match g {
            Generator::Translation(axis) => (zero(), self.rotate(axis, b)?),
            Generator::Rotation { axis, point, pitch } => {
                let w = self.rotate(axis, b)?;
                let p = add(&self.origin, &self.rotate(point, b)?, b)?;
                let v = add(&cross(&p, &w, b)?, &scaled(&w, pitch, b)?, b)?;
                (w, v)
            }
        };
        let [a, c, d] = w;
        let [x, y, z] = v;
        Ok([a, c, d, x, y, z])
    }

    /// Compose on the right with this elementary displacement.
    /// For a non-unit direction u, k = tan(theta/2)/|u|. A nonzero
    /// pitch additionally needs theta itself, generally irrational.
    pub(super) fn advance(&mut self, g: &Generator, k: &Q, b: &mut Budget) -> Result<(), Error> {
        if k.is_zero() {
            return Ok(());
        }
        match g {
            Generator::Translation(axis) => {
                self.origin = add(&self.origin, &scaled(&self.rotate(axis, b)?, k, b)?, b)?;
            }
            Generator::Rotation { axis, point, pitch } => {
                if !pitch.is_zero() {
                    return Err(Error::IrrationalPitch);
                }
                // R' = R (I + 2k/(1+k² u.u) ([u] + k [u]²)).
                let k2 = k.times(k, b)?;
                let d = Q::from(1).plus(&k2.times(&dot(axis, axis, b)?, b)?, b)?;
                let scale = Q::from(2).times(k, b)?.divide(&d, b)?;
                let mut inc = Self::identity();
                for col in &mut inc.columns {
                    let a = cross(axis, col, b)?;
                    let c = cross(axis, &a, b)?;
                    *col = add(
                        col,
                        &scaled(&add(&a, &scaled(&c, k, b)?, b)?, &scale, b)?,
                        b,
                    )?;
                }
                let offset = sub(point, &inc.rotate(point, b)?, b)?;
                self.origin = add(&self.origin, &self.rotate(&offset, b)?, b)?;
                for col in &mut inc.columns {
                    *col = self.rotate(col, b)?;
                }
                self.columns = inc.columns;
            }
        }
        Ok(())
    }
}
