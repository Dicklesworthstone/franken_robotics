//! Independent T-11 arithmetic. Coordinates are (angular, linear).
//! Every operation goes through the offline auditor's rational and work
//! limits. No in-tree classifier or producer arithmetic is linked here.

use super::{Budget, Check, P, Rational as Q, Screw, fail};

impl Budget<'_> {
    fn combine(
        &mut self,
        x: &Q,
        y: &Q,
        op: fn(&Q, &Q) -> Result<Q, crate::bigint::ArithError>,
    ) -> Check<Q> {
        self.charge(1, P)?;
        self.arithmetic_surcharge(x, y, P)?;
        self.coefficient(op(x, y), P)
    }

    fn product(&mut self, x: &Q, y: &Q) -> Check<Q> {
        self.combine(x, y, Q::mul)
    }

    fn difference(&mut self, x: &Q, y: &Q) -> Check<Q> {
        self.combine(x, y, Q::sub)
    }

    pub(super) fn dot(&mut self, a: &[Q], b: &[Q]) -> Check<Q> {
        let mut sum = Q::zero();
        for (x, y) in a.iter().zip(b) {
            let term = self.product(x, y)?;
            sum = self.combine(&sum, &term, Q::add)?;
        }
        Ok(sum)
    }

    fn cross(&mut self, a: &[Q], b: &[Q]) -> Check<[Q; 3]> {
        let mut out = std::array::from_fn(|_| Q::zero());
        for (i, value) in out.iter_mut().enumerate() {
            let (j, k) = ((i + 1) % 3, (i + 2) % 3);
            let left = self.product(&a[j], &b[k])?;
            let right = self.product(&a[k], &b[j])?;
            *value = self.difference(&left, &right)?;
        }
        Ok(out)
    }

    pub(super) fn bracket(&mut self, a: &Screw, b: &Screw) -> Check<Screw> {
        let w = self.cross(a, b)?;
        let left = self.cross(a, &b[3..])?;
        let right = self.cross(b, &a[3..])?;
        let mut result = std::array::from_fn(|_| Q::zero());
        for (i, component) in w.into_iter().enumerate() {
            result[i] = component;
            result[i + 3] = self.difference(&left[i], &right[i])?;
        }
        Ok(result)
    }

    pub(super) fn structure(&mut self, basis: &[Screw], i: usize, j: usize, c: &[Q]) -> Check<()> {
        let bracket = self.bracket(&basis[i], &basis[j])?;
        for (axis, actual) in bracket.iter().enumerate() {
            let mut sum = Q::zero();
            for (coefficient, screw) in c.iter().zip(basis) {
                let term = self.product(coefficient, &screw[axis])?;
                sum = self.combine(&sum, &term, Q::add)?;
            }
            if &sum != actual {
                return Err(fail(
                    "proof.payload.constants",
                    format!(
                        "bracket[{i},{j}][{axis}] = {}, structure constants give {}",
                        actual.to_slash_string(),
                        sum.to_slash_string()
                    ),
                ));
            }
        }
        Ok(())
    }

    // Eliminate in a fixed row order. Scaling a row by a nonzero pivot
    // preserves its span, so the audit never needs a rank tolerance.
    pub(super) fn rank(&mut self, mut basis: Vec<Screw>, coordinates: usize) -> Check<usize> {
        let mut row = 0;
        for col in 0..coordinates {
            let Some(next) = (row..basis.len()).find(|&i| !basis[i][col].is_zero()) else {
                continue;
            };
            basis.swap(row, next);
            let Some((pivot, rest)) = basis[row..].split_first_mut() else {
                return Err(fail(P, "missing pivot row"));
            };
            for vector in rest {
                if vector[col].is_zero() {
                    continue;
                }
                let multiplier = vector[col].clone();
                for k in col..coordinates {
                    let a = self.product(&pivot[col], &vector[k])?;
                    let b = self.product(&multiplier, &pivot[k])?;
                    vector[k] = self.difference(&a, &b)?;
                }
            }
            row += 1;
        }
        Ok(row)
    }

    pub(super) fn class(
        &mut self,
        basis: &[Screw],
        rotations: usize,
        direction: &[Q; 3],
        point: &[Q; 3],
        pitch: &Q,
    ) -> Check<&'static str> {
        let d = basis.len();
        if self.rank(basis.to_vec(), 6)? != d {
            return Err(fail(
                "proof.payload.screws",
                "dependent basis or redundant extension",
            ));
        }
        let r = self.rank(basis.to_vec(), 3)?;
        if r != rotations {
            return Err(fail(
                "proof.payload.angular_rows",
                "angular witness does not span all angular components",
            ));
        }
        let name = match (d, r) {
            (0, 0) => "identity",
            (1, 0) => "line-translation",
            (1, 1) if pitch.is_zero() => "rotation",
            (1, 1) => "helical",
            (2, 0) => "planar-translation",
            (2, 1) => "cylindrical",
            (3, 0) => "spatial-translation",
            (3, 1) if pitch.is_zero() => "planar-gliding",
            (3, 1) => "translating-screw",
            (3, 3) => "spherical",
            (4, 1) => "schoenflies",
            (6, 3) => "se3",
            _ => {
                return Err(fail(
                    P,
                    "impossible dimension or angular rank for a closed algebra",
                ));
            }
        };
        if !matches!((d, r), (1 | 3, 1)) && !pitch.is_zero() {
            return Err(fail(
                "proof.payload.pitch",
                "this class has no pitch parameter",
            ));
        }
        let zero = |x: &[Q]| x.iter().all(Q::is_zero);
        let needs_axis = r == 1 || (r == 0 && matches!(d, 1 | 2));
        if needs_axis == zero(direction) {
            return Err(fail(
                "proof.payload.direction",
                "missing or extraneous axis witness",
            ));
        }
        if !matches!((d, r), (1 | 2, 1) | (3, 3)) && !zero(point) {
            return Err(fail(
                "proof.payload.point",
                "point is outside this normal form",
            ));
        }
        if !self.dot(direction, point)?.is_zero() {
            return Err(fail(
                "proof.payload.point",
                "axis representative is not closest to the origin",
            ));
        }
        for (index, s) in basis.iter().enumerate() {
            let (w, v) = s.split_at(3);
            if r == 1 && !zero(&self.cross(direction, w)?) {
                return Err(fail(
                    "proof.payload.direction",
                    format!("axis does not contain angular part of screw {index}"),
                ));
            }
            let agrees = match (d, r) {
                (1, 0) => zero(&self.cross(direction, v)?),
                (2, 0) => self.dot(direction, v)?.is_zero(),
                (1 | 2, 1) | (3, 3) => {
                    // An axis through c has v=c×ω+pω, modulo free
                    // translation along the axis for a cylindrical pair.
                    let offset = self.cross(point, w)?;
                    let mut diff: [Q; 3] = std::array::from_fn(|_| Q::zero());
                    for k in 0..3 {
                        let axial = self.product(pitch, &w[k])?;
                        let expected = self.combine(&offset[k], &axial, Q::add)?;
                        diff[k] = self.difference(&v[k], &expected)?;
                    }
                    if d == 2 {
                        zero(&self.cross(direction, &diff)?)
                    } else {
                        zero(&diff)
                    }
                }
                (3, 1) => {
                    // The translation plane is perpendicular to the axis.
                    // Test every generator, including pure translations.
                    let axial = self.dot(direction, v)?;
                    let angular = self.dot(direction, w)?;
                    axial == self.product(pitch, &angular)?
                }
                _ => true,
            };
            if !agrees {
                return Err(fail(
                    P,
                    format!("screw {index} contradicts the proposed {name} normal form"),
                ));
            }
        }
        Ok(name)
    }
}
