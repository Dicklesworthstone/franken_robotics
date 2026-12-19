//! Irreducibles as *common* coordinate systems for every channel orbit.
//! The phase of a ray is an integer number of 1/(4n) turns. In particular
//! a reflection's fixed line can have half the angle of its rotation.

use super::action::{Element, Presentation, Table};
use super::exact::{Field, MAX_PERIOD};
use super::{Result, SignedPermOp, invalid};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SchurType {
    Real,
    /// One pair of conjugate characters, with the positive frequency first.
    Complex,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Kind {
    Line { alternating: bool, odd: bool },
    Plane { k: usize, cyclic: bool },
    Tetrahedron { twist: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Irrep {
    pub kind: Kind,
    pub external_odd: bool,
    pub n: usize,
}

impl Irrep {
    pub fn list(shape: Presentation) -> Vec<Self> {
        let n = shape.period();
        let mut out = Vec::new();
        let tetra = shape == Presentation::Symmetric4;
        for external_odd in [false, true] {
            if external_odd && !shape.product() {
                continue;
            }
            let mut emit = |kind| {
                out.push(Self {
                    kind,
                    external_odd,
                    n,
                })
            };
            for alternating in [false, true] {
                if alternating && !n.is_multiple_of(2) {
                    continue;
                }
                for odd in [false, true] {
                    if !odd || shape.dihedral() || tetra {
                        emit(Kind::Line { alternating, odd });
                    }
                }
            }
            for k in 1..n.div_ceil(2) {
                emit(Kind::Plane {
                    k,
                    cyclic: !shape.dihedral() && !tetra,
                });
            }
            if tetra {
                emit(Kind::Tetrahedron { twist: false });
                emit(Kind::Tetrahedron { twist: true });
            }
        }
        out
    }

    pub fn name(self) -> String {
        let base = match self.kind {
            Kind::Line {
                alternating: false,
                odd: false,
            } => "trivial".to_owned(),
            Kind::Line {
                alternating: false,
                odd: true,
            } => "det".to_owned(),
            Kind::Line {
                alternating: true,
                odd: false,
            } => "alternating".to_owned(),
            Kind::Line {
                alternating: true,
                odd: true,
            } => "alternating-det".to_owned(),
            Kind::Plane { k, .. } => format!("plane-{k}"),
            Kind::Tetrahedron { twist: false } => "standard".to_owned(),
            Kind::Tetrahedron { twist: true } => "standard-sign".to_owned(),
        };
        if self.external_odd {
            format!("{base}-external-sign")
        } else {
            base
        }
    }

    pub fn dimension(self) -> usize {
        match self.kind {
            Kind::Line { .. } => 1,
            Kind::Plane { .. } => 2,
            Kind::Tetrahedron { .. } => 3,
        }
    }

    pub fn complex(self) -> bool {
        matches!(self.kind, Kind::Plane { cyclic: true, .. })
    }

    pub fn sign(self, g: Element) -> i8 {
        let neg = match self.kind {
            Kind::Line { alternating, odd } => {
                (alternating && g.rotation % 2 == 1) ^ (odd && g.reflection)
            }
            Kind::Tetrahedron { twist } => twist && g.reflection,
            Kind::Plane { .. } => false,
        };
        if neg ^ (g.flip && self.external_odd) {
            -1
        } else {
            1
        }
    }

    pub fn phase(self, g: Element, k: usize, sign: i8) -> usize {
        (4 * g.rotation * k + if self.sign(g) == sign { 0 } else { 2 * self.n }) % (4 * self.n)
    }

    // At most two nonzero terms, (exponent, integer coefficient).
    // For a complex pair this is the first character. Its conjugate
    // will have the same multiplicity in every real channel space.
    fn trace(self, g: Element) -> [(usize, i64); 2] {
        let sign = i64::from(self.sign(g));
        match self.kind {
            Kind::Line { .. } => [(0, sign), (0, 0)],
            Kind::Tetrahedron { .. } => {
                let tr: i64 = g
                    .axes
                    .iter()
                    .enumerate()
                    .filter(|&(i, a)| usize::from(a.unsigned_abs()) == i + 1)
                    .map(|(_, a)| i64::from(a.signum()))
                    .sum();
                [(0, sign * tr), (0, 0)]
            }
            Kind::Plane { .. } if g.reflection => [(0, 0); 2],
            Kind::Plane { k, cyclic } => {
                let a = 4 * (k * g.rotation % self.n);
                [
                    (a, sign),
                    (
                        (4 * self.n - a) % (4 * self.n),
                        if cyclic { 0 } else { sign },
                    ),
                ]
            }
        }
    }

    pub fn indicator(self, t: &Table, f: &mut Field) -> Result<SchurType> {
        let mut p = [0; MAX_PERIOD];
        for (i, row) in t.mul.iter().enumerate() {
            for (a, w) in self.trace(t.elements[row[i]]) {
                f.arithmetic.add(&mut p[a], w)?;
            }
        }
        match f.mean(p, t.elements.len())? {
            1 if !self.complex() => Ok(SchurType::Real),
            0 if self.complex() => Ok(SchurType::Complex),
            -1 => Err(super::AlgebraError::UnsupportedConstituent(format!(
                "quaternionic {}",
                self.name()
            ))),
            _ => Err(invalid("indicator and representation disagree")),
        }
    }

    pub fn multiplicity(self, t: &Table, ops: &[SignedPermOp], f: &mut Field) -> Result<usize> {
        let mut p = [0; MAX_PERIOD];
        for (&g, op) in t.elements.iter().zip(ops) {
            let character: i64 = op
                .perm
                .iter()
                .enumerate()
                .filter(|&(i, j)| i == *j)
                .map(|(i, _)| i64::from(op.signs[i]))
                .sum();
            for (a, w) in self.trace(g) {
                // Conjugate the irrep, leaving the signed trace real.
                let exponent = (4 * self.n - a) % (4 * self.n);
                f.arithmetic.add(&mut p[exponent], character * w)?;
            }
        }
        usize::try_from(f.mean(p, t.elements.len())?).map_err(|_| invalid("negative multiplicity"))
    }

    pub fn orthogonal_to(self, other: Self, t: &Table, f: &mut Field) -> Result<bool> {
        let mut p = [0; MAX_PERIOD];
        for &g in &t.elements {
            for (a, w) in self.trace(g) {
                for (b, v) in other.trace(g) {
                    f.arithmetic
                        .add(&mut p[(a + 4 * self.n - b) % (4 * self.n)], w * v)?;
                }
            }
        }
        Ok(f.mean(p, t.elements.len())? == i64::from(self == other))
    }
}
