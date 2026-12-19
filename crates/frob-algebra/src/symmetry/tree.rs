//! Normalize geometry into the reference frame and compute invariant,
//! child-order independent subtree colours. No origin-based inertia
//! coefficient participates in the colour.

use super::{
    Base, Blake3, BodyRec, Error, Geometry, JointRec, PseudoInertia, Result, Screw, Source,
    SymmetryInput, Vector, geometry::*,
};
use frob_core::{exact::linalg::determinant, id::hash_blob};
use std::{collections::VecDeque, fmt::Write as _};

type Edge = (usize, usize); // neighbour, joint

pub(super) struct Body<T> {
    pub inertia: PseudoInertia<T>,
    pub centre: Vector<T>,
    pub directions: Vec<Vector<T>>,
    label: Blake3,
}

pub(super) struct Joint<T> {
    pub mount: Vector<T>,
    pub screws: Vec<Screw<T>>,
    pub offset: usize,
    pub label: Blake3,
}

pub(super) struct Prepared<'a, T> {
    pub input: &'a SymmetryInput<T>,
    pub bodies: Vec<Body<T>>,
    pub joints: Vec<Joint<T>>,
    pub edges: Vec<Vec<Edge>>,
    pub centres: Vec<usize>,
    pub codes: Vec<Blake3>,
    pub canonical: Blake3,
    pub dimensions: usize,
    pub tolerance: Option<T>,
}

pub(super) fn scalar<F: Geometry>(f: &mut F, x: &F::Element) -> Result<String> {
    let mut key = String::from("[");
    for value in f.coefficients_of(x)? {
        write!(key, "{value},").expect("string writer");
    }
    key.push(']');
    Ok(key)
}

fn body<T: Clone + PartialEq, F: Geometry<Element = T>>(
    f: &mut F,
    data: &BodyRec<T>,
    pose: &crate::field::ExactIsometry<T>,
) -> Result<Body<T>> {
    let p = &data.inertia;
    for (i, row) in p.iter().enumerate() {
        for (j, x) in row.iter().enumerate() {
            f.real_coordinate(x)?;
            if *x != p[j][i] {
                return Err(Error::Invalid("asymmetric pseudo-inertia"));
            }
        }
    }
    let m = &p[3][3];
    if !f.ordering(m)?.is_gt() {
        return Err(Error::Invalid("nonpositive mass"));
    }
    let centre = three(|i| f.div(&p[i][3], m))?;
    // Σ_C = Σ - h hᵀ/m. Its three elementary symmetric functions
    // are rotation and translation invariants, including repeated roots.
    let central = three(|i| {
        three(|j| {
            let offset = f.mul(&centre[i], &p[3][j])?;
            f.sub(&p[i][j], &offset)
        })
    })?;
    let mut trace = f.zero();
    let mut second = f.zero();
    for (i, row) in central.iter().enumerate() {
        trace = f.add(&trace, &row[i])?;
        for j in 0..i {
            let d = f.mul(&row[i], &central[j][j])?;
            let e = f.mul(&row[j], &row[j])?;
            let minor = f.sub(&d, &e)?;
            second = f.add(&second, &minor)?;
        }
    }
    let third = determinant(f, &central.map(Vec::from))?;
    let mut label = String::from("body/");
    let c = &data.cards;
    for digest in [c.region, c.fill, c.material, c.contact, c.interface] {
        label.push_str(&digest.to_hex());
    }
    label.push(if data.axial { '1' } else { '0' });
    for x in [m, &trace, &second, &third] {
        if f.ordering(x)?.is_lt() {
            return Err(Error::Invalid("negative central second moment"));
        }
        label.push_str(&scalar(f, x)?);
    }
    let mut directions = Vec::new();
    for v in &data.directions {
        for x in v {
            f.real_coordinate(x)?
        }
        directions.push(pose.polar(f, v)?);
    }
    Ok(Body {
        inertia: transform_inertia(f, pose, p)?,
        centre: pose.point(f, &centre)?,
        directions,
        label: hash_blob(label.as_bytes()),
    })
}

fn joint<T: Clone + PartialEq, F: Geometry<Element = T>>(
    f: &mut F,
    data: &JointRec<T>,
    pose: &crate::field::ExactIsometry<T>,
    offset: usize,
) -> Result<Joint<T>> {
    if data.basis.len() > 6 {
        return Err(Error::Invalid("joint has more than six coordinates"));
    }
    f.real_coordinate(&data.pitch)?;
    for x in &data.mount {
        f.real_coordinate(x)?
    }
    let pitch = absolute(f, &data.pitch)?;
    let mut label = format!("joint/{}{}", data.class.to_hex(), scalar(f, &pitch)?);
    let mut keys = Vec::new();
    let mut screws = Vec::new();
    let mut basis = Vec::new();
    for coord in &data.basis {
        let s = &coord.screw;
        let row = s
            .angular
            .iter()
            .chain(&s.linear)
            .cloned()
            .collect::<Vec<_>>();
        for x in row.iter().chain(&coord.limits) {
            f.real_coordinate(x)?
        }
        basis.push(row);
        screws.push(transform_screw(f, pose, s)?);
        let width = f.sub(&coord.limits[1], &coord.limits[0])?;
        if f.ordering(&width)?.is_lt() {
            return Err(Error::Invalid("reversed joint limits"));
        }
        let mut key = scalar(f, &width)?;
        if let Some(d) = &coord.drive {
            f.real_coordinate(&d.ratio)?;
            if !matches!(d.orientation, -1 | 1) || d.ratio == f.zero() {
                return Err(Error::Invalid("invalid signed drive"));
            }
            let ratio = absolute(f, &d.ratio)?;
            key.push_str(&scalar(f, &ratio)?);
            key.push_str(&d.kind.to_hex());
            key.push_str(&d.actuator.to_hex());
        }
        keys.push(hash_blob(key.as_bytes()));
    }
    if !basis.is_empty() && frob_core::exact::linalg::rank(f, &basis)? != basis.len() {
        return Err(Error::Invalid("dependent screw basis"));
    }
    keys.sort_unstable();
    for key in keys {
        label.push_str(&key.to_hex());
    }
    Ok(Joint {
        mount: pose.point(f, &data.mount)?,
        screws,
        offset,
        label: hash_blob(label.as_bytes()),
    })
}

fn centres(edges: &[Vec<Edge>]) -> Vec<usize> {
    let mut degree = edges.iter().map(Vec::len).collect::<Vec<_>>();
    let mut frontier = (0..edges.len())
        .filter(|&i| degree[i] <= 1)
        .collect::<VecDeque<_>>();
    let mut remaining = edges.len();
    while remaining > 2 {
        let count = frontier.len();
        remaining -= count;
        for _ in 0..count {
            let leaf = frontier.pop_front().expect("leaf queue");
            degree[leaf] = 0;
            for &(i, _) in &edges[leaf] {
                if degree[i] > 0 {
                    degree[i] -= 1;
                    if degree[i] == 1 {
                        frontier.push_back(i)
                    }
                }
            }
        }
    }
    let mut centre = Vec::from(frontier);
    centre.sort_unstable();
    centre
}

fn branch(label: Blake3, mut keys: Vec<(Blake3, Blake3)>) -> Blake3 {
    keys.sort_unstable();
    let mut bytes = label.as_bytes().to_vec();
    for (edge, child) in keys {
        bytes.extend_from_slice(edge.as_bytes());
        bytes.extend_from_slice(child.as_bytes());
    }
    hash_blob(&bytes)
}

fn colours<T>(
    bodies: &[Body<T>],
    joints: &[Joint<T>],
    edges: &[Vec<Edge>],
    centres: &[usize],
) -> (Vec<Blake3>, Blake3) {
    let mut order = centres.to_vec();
    let mut level = vec![usize::MAX; bodies.len()];
    for &root in centres {
        level[root] = 0
    }
    let mut cursor = 0;
    while cursor < order.len() {
        let node = order[cursor];
        for &(i, _) in &edges[node] {
            if level[i] == usize::MAX {
                level[i] = level[node] + 1;
                order.push(i);
            }
        }
        cursor += 1;
    }
    let mut codes = bodies.iter().map(|b| b.label).collect::<Vec<_>>();
    for &node in order.iter().rev() {
        let keys = edges[node]
            .iter()
            .filter(|&&(i, _)| level[i] > level[node])
            .map(|&(i, j)| (joints[j].label, codes[i]))
            .collect();
        codes[node] = branch(bodies[node].label, keys);
    }
    let root = centres[0];
    let canonical = if let [a, b] = centres {
        let (_, joint) = edges[*a]
            .iter()
            .find(|(i, _)| i == b)
            .expect("adjacent centres");
        let tag = hash_blob(b"central-joint");
        branch(
            joints[*joint].label,
            vec![(tag, codes[*a]), (tag, codes[*b])],
        )
    } else {
        codes[root]
    };
    (codes, canonical)
}

impl<'a, T: Clone + PartialEq> Prepared<'a, T> {
    pub fn new<F: Geometry<Element = T>>(input: &'a SymmetryInput<T>, f: &mut F) -> Result<Self> {
        let n = input.bodies.len();
        if n == 0
            || n > usize::from(u16::MAX)
            || input.reference.len() != n
            || input.joints.len() != n - 1
            || input.bus.iter().any(|&(a, b)| a >= b || b >= n)
            || input.constraints.iter().any(|&(a, b, _)| a >= b || b >= n)
            || input.reference.iter().any(|p| p.determinant() != 1)
        {
            return Err(Error::Invalid("invalid body tree or reference frames"));
        }
        let tolerance = match &input.source {
            Source::Exact => None,
            Source::Imported { tolerance } if tolerance.sign().is_gt() => Some(f.lift(tolerance)?),
            _ => return Err(Error::Invalid("import requires a positive tolerance")),
        };
        let mut bodies = Vec::with_capacity(n);
        for (b, p) in input.bodies.iter().zip(&input.reference) {
            bodies.push(body(f, b, p)?);
        }
        let mut edges = vec![Vec::new(); n];
        let mut joints = Vec::new();
        let mut has_parent = vec![false; n];
        let mut dimensions = 0;
        for (k, j) in input.joints.iter().enumerate() {
            let parent = input
                .bodies
                .get(j.child)
                .and_then(|b| b.parent)
                .ok_or(Error::Invalid("invalid joint child"))?;
            if parent >= n || parent == j.child || std::mem::replace(&mut has_parent[j.child], true)
            {
                return Err(Error::Invalid("invalid joint parent or duplicate edge"));
            }
            edges[parent].push((j.child, k));
            edges[j.child].push((parent, k));
            joints.push(joint(f, j, &input.reference[parent], dimensions)?);
            dimensions += j.basis.len();
        }
        let root = has_parent
            .iter()
            .position(|v| !*v)
            .ok_or(Error::Invalid("missing root"))?;
        if input.bodies[root].parent.is_some() {
            return Err(Error::Invalid("root has a parent"));
        }
        let mut visited = vec![false; n];
        let mut queue = vec![root];
        while let Some(i) = queue.pop() {
            if !std::mem::replace(&mut visited[i], true) {
                queue.extend(edges[i].iter().map(|&(j, _)| j));
            }
        }
        if visited.contains(&false) {
            return Err(Error::Invalid("disconnected or cyclic tree"));
        }
        let centres = if input.base == Base::Fixed {
            vec![root]
        } else {
            centres(&edges)
        };
        let (codes, canonical) = colours(&bodies, &joints, &edges, &centres);
        Ok(Self {
            input,
            bodies,
            joints,
            edges,
            centres,
            codes,
            canonical,
            dimensions,
            tolerance,
        })
    }
}
