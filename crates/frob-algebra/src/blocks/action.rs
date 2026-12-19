//! Dense local element numbers. A subgroup still refers to elements in
//! its parent's table, so never index a channel array with a parent id.

use super::{AlgebraError, ObsGroup, Result, SignedPermOp, invalid};
use crate::group::FiniteGroup;

/// Tables used by the offline rank check. Learning enters through an
/// observation group, never by claiming one of these presentations.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Presentation {
    Cyclic(usize),
    Dihedral(usize),
    CyclicTimesC2(usize),
    DihedralTimesC2(usize),
    Symmetric4,
    Quaternion8,
}

impl Presentation {
    pub fn gate_set() -> impl Iterator<Item = Self> {
        (1..=12)
            .flat_map(|n| {
                [
                    Self::Cyclic(n),
                    Self::Dihedral(n),
                    Self::CyclicTimesC2(n),
                    Self::DihedralTimesC2(n),
                ]
            })
            .chain([Self::Symmetric4])
    }

    pub fn order(self) -> Result<usize> {
        match self {
            Self::Quaternion8 => Err(AlgebraError::UnsupportedConstituent(
                "Q8 has a quaternionic constituent (indicator -1)".into(),
            )),
            Self::Symmetric4 => Ok(24),
            _ => {
                let n = self.period();
                if !(1..=12).contains(&n) {
                    return Err(AlgebraError::UnsupportedConstituent(format!(
                        "unsupported rotation order {n}"
                    )));
                }
                Ok(n * if self.dihedral() { 2 } else { 1 } * if self.product() { 2 } else { 1 })
            }
        }
    }

    pub(super) fn period(self) -> usize {
        match self {
            Self::Cyclic(n)
            | Self::Dihedral(n)
            | Self::CyclicTimesC2(n)
            | Self::DihedralTimesC2(n) => n,
            Self::Symmetric4 => 3, // action on the three partitions into pairs
            Self::Quaternion8 => 0,
        }
    }

    pub(super) fn dihedral(self) -> bool {
        matches!(self, Self::Dihedral(_) | Self::DihedralTimesC2(_))
    }

    pub(super) fn product(self) -> bool {
        matches!(self, Self::CyclicTimesC2(_) | Self::DihedralTimesC2(_))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Element {
    pub rotation: usize,
    pub reflection: bool,
    pub flip: bool,
    // Image of each axis, signed and one-based. Only used for S4.
    pub axes: [i8; 3],
}

impl Element {
    fn compose(self, rhs: Self, n: usize) -> Self {
        let r = if self.reflection {
            n - rhs.rotation
        } else {
            rhs.rotation
        };
        Self {
            rotation: (self.rotation + r) % n,
            reflection: self.reflection ^ rhs.reflection,
            flip: self.flip ^ rhs.flip,
            axes: rhs
                .axes
                .map(|a| a.signum() * self.axes[usize::from(a.unsigned_abs()) - 1]),
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct Table {
    #[cfg(feature = "frontier-blocks")]
    pub shape: Presentation,
    pub elements: Vec<Element>,
    pub mul: Vec<Vec<usize>>,
    pub generators: Vec<usize>,
}

impl Table {
    pub fn canonical(shape: Presentation) -> Result<Self> {
        let size = shape.order()?;
        let n = shape.period();
        let mut elements = Vec::with_capacity(size);
        for i in 0..size {
            let rotation = i % n;
            let reflection =
                (shape.dihedral() || shape == Presentation::Symmetric4) && i / n % 2 == 1;
            // The 24 signed axis maps with sign product +1 permute
            // (+++),(+--),(-+-),(--+), the vertices of a tetrahedron.
            // Modulo the Klein four flips, their action is D3.
            let axes = if shape == Presentation::Symmetric4 {
                let signs = [[1, 1, 1], [1, -1, -1], [-1, 1, -1], [-1, -1, 1]][i / 6];
                std::array::from_fn(|j| {
                    let to = (rotation + if reflection { 3 - j } else { j }) % 3;
                    signs[j] * (to + 1) as i8
                })
            } else {
                [1, 2, 3]
            };
            elements.push(Element {
                rotation,
                reflection,
                flip: shape.product() && i >= size / 2,
                axes,
            });
        }
        let mut mul = vec![vec![0; size]; size];
        for (a, &x) in elements.iter().enumerate() {
            for (b, &y) in elements.iter().enumerate() {
                mul[a][b] = elements
                    .iter()
                    .position(|&z| z == x.compose(y, n))
                    .ok_or_else(|| invalid("presentation is not closed"))?;
            }
        }
        // Derive a generating set by closure, including the n=1 cases.
        let mut reached = vec![0];
        let mut generators = vec![];
        for i in 1..size {
            if !reached.contains(&i) {
                generators.push(i);
                let mut start = 0;
                while start < reached.len() {
                    for &g in &generators {
                        let next = mul[g][reached[start]];
                        if !reached.contains(&next) {
                            reached.push(next);
                        }
                    }
                    start += 1;
                }
            }
        }
        Ok(Self {
            #[cfg(feature = "frontier-blocks")]
            shape,
            elements,
            mul,
            generators,
        })
    }

    pub fn observed(obs: &ObsGroup) -> Result<Self> {
        let group = obs.elements();
        let ids = group.elements();
        let shape = match group.parent() {
            FiniteGroup::C2 | FiniteGroup::D2 => match ids.len() {
                1 | 2 => Presentation::Cyclic(ids.len()),
                4 => Presentation::CyclicTimesC2(2),
                _ => return Err(invalid("invalid bilateral subgroup")),
            },
            FiniteGroup::Dn(n) => {
                let r = ids.partition_point(|&g| g < n);
                if r == ids.len() {
                    Presentation::Cyclic(r)
                } else {
                    Presentation::Dihedral(r)
                }
            }
        };
        let table = Self::canonical(shape)?;
        if table.elements.len() != ids.len() {
            return Err(invalid("invalid subgroup order"));
        }
        // Sorted rotations are powers of the least positive rotation.
        // The first surviving mirror starts their other coset.
        for (a, &g) in ids.iter().enumerate() {
            for (b, &h) in ids.iter().enumerate() {
                if ids[table.mul[a][b]] != group.compose(g, h)? {
                    return Err(invalid(
                        "subgroup ordering disagrees with parent multiplication",
                    ));
                }
            }
        }
        Ok(table)
    }

    pub fn validate(&self, ops: &[SignedPermOp]) -> Result<usize> {
        if ops.len() != self.elements.len() {
            return Err(invalid("need one operator per group element"));
        }
        let dim = ops[0].perm.len();
        if !(1..=1024).contains(&dim) {
            return Err(invalid("channel dimension must be in 1..=1024"));
        }
        for op in ops {
            op.validate(dim)?;
        }
        if ops[0] != SignedPermOp::identity(dim) {
            return Err(invalid("non-identity at index zero"));
        }
        // Checking every generator times every element suffices by induction.
        for &g in &self.generators {
            for (h, b) in ops.iter().enumerate() {
                let a = &ops[g];
                let ab = &ops[self.mul[g][h]];
                for i in 0..dim {
                    if ab.perm[i] != a.perm[b.perm[i]]
                        || ab.signs[i] != a.signs[b.perm[i]] * b.signs[i]
                    {
                        return Err(invalid("signed maps violate a generator product"));
                    }
                }
            }
        }
        Ok(dim)
    }

    pub fn regular(&self, copies: usize) -> Result<Vec<SignedPermOp>> {
        let n = self.elements.len();
        let dim = copies
            .checked_mul(n)
            .filter(|&d| (1..=1024).contains(&d))
            .ok_or_else(|| invalid("regular channel count must be in 1..=1024"))?;
        self.mul
            .iter()
            .map(|row| {
                let perm = (0..dim).map(|i| i / n * n + row[i % n]).collect();
                SignedPermOp::new(perm, vec![1; dim])
            })
            .collect()
    }
}

/// Left regular representations, copy-major in the observation group's
/// element order. Every row is unsigned so pointwise nonlinearities commute.
pub fn regular(obs: &ObsGroup, copies: usize) -> Result<Vec<SignedPermOp>> {
    Table::observed(obs)?.regular(copies)
}
