//! An orbit is induced from its stabilizer's sign character. Frobenius
//! reciprocity gives one aligned copy per independent stabilizer direction.
//! Extending a seed u to row g.i by sign(g,i) D(g)u uses the SAME irrep
//! matrix D for every orbit on both sides. This avoids choosing unrelated
//! orientations by numerically diagonalizing repeated eigenvalues.

use super::action::{Element, Table};
use super::character::{Irrep, Kind};
use super::{Result, SignedPermOp, invalid};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Direction {
    Axis([i8; 3]),
    Ray(usize),
}

impl Direction {
    fn image(self, ir: Irrep, g: Element, s: i8) -> Self {
        match (self, ir.kind) {
            (Self::Ray(t), Kind::Plane { k, .. }) => {
                let m = 4 * ir.n;
                let u = if g.reflection { m - t } else { t };
                Self::Ray((u + ir.phase(g, k, s)) % m)
            }
            (Self::Axis(v), Kind::Line { .. }) => Self::Axis([v[0] * ir.sign(g) * s, 0, 0]),
            (Self::Axis(v), Kind::Tetrahedron { .. }) => {
                let mut w = [0; 3];
                for (&x, a) in v.iter().zip(g.axes) {
                    w[usize::from(a.unsigned_abs()) - 1] = x * a.signum() * ir.sign(g) * s;
                }
                Self::Axis(w)
            }
            _ => unreachable!("basis and irrep use the same coordinate type"),
        }
    }

    fn norm_sq(self) -> usize {
        match self {
            Self::Axis(v) => v.iter().filter(|&&x| x != 0).count(),
            Self::Ray(_) => 1,
        }
    }

    pub fn coordinates(self, circle: &Circle) -> [f64; 3] {
        match self {
            Self::Ray(t) => [circle.cos(t), circle.sin(t), 0.],
            Self::Axis(v) => v.map(f64::from),
        }
    }

    pub fn pairing(self, rhs: Self, imaginary: bool, circle: &Circle) -> f64 {
        match (self, rhs) {
            (Self::Axis(x), Self::Axis(y)) => f64::from(x[0] * y[0] + x[1] * y[1] + x[2] * y[2]),
            (Self::Ray(a), Self::Ray(b)) => {
                let t = (a + circle.period() - b) % circle.period();
                if imaginary {
                    circle.sin(t)
                } else {
                    circle.cos(t)
                }
            }
            _ => unreachable!("a block pairs only copies of the same irrep"),
        }
    }
}

// Only the final expansion evaluates trigonometric functions. Use one
// value for a phase and its mirror, including exact zeros at quarter turns.
#[derive(Clone, Debug)]
pub(super) struct Circle(Vec<f64>);

impl Circle {
    pub fn new(n: usize) -> Self {
        let quadrant: Vec<_> = (0..=n)
            .map(|i| {
                if i == n {
                    0.
                } else {
                    (std::f64::consts::FRAC_PI_2 * (i as f64 / n as f64)).cos()
                }
            })
            .collect();
        Self(
            (0..4 * n)
                .map(|i| {
                    let t = i.min(4 * n - i);
                    if t <= n {
                        quadrant[t]
                    } else {
                        -quadrant[2 * n - t]
                    }
                })
                .collect(),
        )
    }
    fn period(&self) -> usize {
        self.0.len()
    }
    fn cos(&self, t: usize) -> f64 {
        self.0[t]
    }
    fn sin(&self, t: usize) -> f64 {
        self.0[(t + 3 * self.period() / 4) % self.period()]
    }
}

#[derive(Clone, Debug)]
pub(super) struct CopyBasis {
    pub rows: Vec<(usize, Direction)>,
    pub scale: f64,
}

fn directions(ir: Irrep, h: &[(Element, i8)]) -> Vec<Direction> {
    if let Kind::Line { .. } = ir.kind {
        return h
            .iter()
            .all(|&(g, s)| ir.sign(g) == s)
            .then_some(Direction::Axis([1, 0, 0]))
            .into_iter()
            .collect();
    }
    if let Kind::Plane { k, cyclic } = ir.kind {
        // A stabilizing rotation must be the identity after the sign.
        // A stabilizing reflection fixes the ray at half its phase.
        let pivot = h.iter().find(|(g, _)| g.reflection);
        let candidates = if let Some(&(g, s)) = pivot {
            vec![ir.phase(g, k, s) / 2]
        } else if cyclic {
            // The perpendicular has already been counted via J.
            vec![0]
        } else {
            vec![0, ir.n]
        };
        return candidates
            .into_iter()
            .map(Direction::Ray)
            .filter(|&u| h.iter().all(|&(g, s)| u.image(ir, g, s) == u))
            .collect();
    }
    // On integral axes the fixed set has one vector per sign-consistent
    // orbit, with disjoint support. This includes both 3D irreps of S4.
    let mut seen = [false; 3];
    let mut result = vec![];
    for j in 0..ir.dimension() {
        if seen[j] {
            continue;
        }
        let mut seed = [0; 3];
        let mut ok = true;
        for &(g, s) in h {
            let target = usize::from(g.axes[j].unsigned_abs()) - 1;
            let sign = g.axes[j].signum() * ir.sign(g) * s;
            seen[target] = true;
            ok &= seed[target] == 0 || seed[target] == sign;
            seed[target] = sign;
        }
        if ok {
            result.push(Direction::Axis(seed));
        }
    }
    result
}

pub(super) fn copies(ir: Irrep, t: &Table, ops: &[SignedPermOp]) -> Result<Vec<CopyBasis>> {
    let dim = ops[0].perm.len();
    let mut visited = vec![false; dim];
    let mut values = vec![None; dim];
    let mut out = vec![];
    for i in 0..dim {
        if visited[i] {
            continue;
        }
        let mut stabilizer = Vec::new();
        for (&g, op) in t.elements.iter().zip(ops) {
            let j = op.perm[i];
            visited[j] = true;
            if i == j {
                stabilizer.push((g, op.signs[i]));
            }
        }
        for u in directions(ir, &stabilizer) {
            let mut rows = vec![];
            for (&g, op) in t.elements.iter().zip(ops) {
                let j = op.perm[i];
                let v = u.image(ir, g, op.signs[i]);
                if let Some(other) = values[j] {
                    if other != v {
                        return Err(invalid("stabilizer gave inconsistent signed rows"));
                    }
                } else {
                    rows.push((j, v));
                    values[j] = Some(v);
                }
            }
            check_alignment(ir, t, ops, &rows, &values)?;
            for &(j, _) in &rows {
                values[j] = None;
            }
            // Schur orthogonality: T^t T is symmetric, hence scalar even
            // for complex type. Its trace is |orbit| times ||u||^2.
            let scale = (ir.dimension() as f64 / (rows.len() * u.norm_sq()) as f64).sqrt();
            out.push(CopyBasis { rows, scale });
        }
    }
    Ok(out)
}

fn check_alignment(
    ir: Irrep,
    t: &Table,
    ops: &[SignedPermOp],
    rows: &[(usize, Direction)],
    values: &[Option<Direction>],
) -> Result<()> {
    for &k in &t.generators {
        let op = &ops[k];
        for &(i, v) in rows {
            if values[op.perm[i]] != Some(v.image(ir, t.elements[k], op.signs[i])) {
                return Err(invalid("misaligned transfer element"));
            }
        }
    }
    Ok(())
}
