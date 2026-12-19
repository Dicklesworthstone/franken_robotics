//! Exact point-triple enumeration. The Gram filter removes impossible
//! triples *before* solving for either sign of their normals.

use super::{ExactIsometry, Geometry, Result, Vector, geometry::*, tree::Prepared};
use frob_core::exact::linalg::solve;
use std::{array::from_fn, collections::BTreeMap};

pub(super) struct Options<T> {
    pub transforms: Vec<ExactIsometry<T>>,
    pub count: usize,
    pub continuous_axis: Option<Vector<T>>,
}

impl<T: PartialEq> Options<T> {
    fn add(&mut self, g: ExactIsometry<T>) {
        if !self.transforms.contains(&g) {
            self.transforms.push(g)
        }
    }
}

struct Triple<T> {
    origin: Vector<T>,
    gram: [T; 3],
    axes: [Vector<T>; 3],
}

impl<T: Clone + PartialEq> Triple<T> {
    fn new<F: Geometry<Element = T>>(
        f: &mut F,
        a: &Vector<T>,
        b: &Vector<T>,
        c: &Vector<T>,
    ) -> Result<Self> {
        let u = sub(f, b, a)?;
        let v = sub(f, c, a)?;
        let w = cross(f, &u, &v)?;
        Ok(Self {
            origin: a.clone(),
            gram: [dot(f, &u, &u)?, dot(f, &u, &v)?, dot(f, &v, &v)?],
            axes: [u, v, w],
        })
    }

    fn base<F: Geometry<Element = T>>(f: &mut F, points: &[&Vector<T>]) -> Result<Option<Self>> {
        if points.len() < 3 {
            return Ok(None);
        }
        let a = points[0];
        let Some(&b) = points.iter().find(|&&b| b != a) else {
            return Ok(None);
        };
        for &c in points {
            let t = Self::new(f, a, b, c)?;
            if t.axes[2].iter().any(|v| *v != f.zero()) {
                return Ok(Some(t));
            }
        }
        Ok(None)
    }

    fn images<F: Geometry<Element = T>>(
        &self,
        f: &mut F,
        to: &[&Vector<T>],
        options: &mut Options<T>,
    ) -> Result<()> {
        let system = self.axes.each_ref().map(|a| a.to_vec());
        for (i, &a) in to.iter().enumerate() {
            for (j, &b) in to.iter().enumerate() {
                if i == j {
                    continue;
                }
                for (k, &c) in to.iter().enumerate() {
                    if i == k || j == k {
                        continue;
                    }
                    options.count += 2;
                    let target = Self::new(f, a, b, c)?;
                    if target.gram != self.gram {
                        continue;
                    }
                    let [u, v, n] = &target.axes;
                    for parity in [1, -1] {
                        let p = three(|row| {
                            let y = [u[row].clone(), v[row].clone(), signed(f, &n[row], parity)?];
                            let x = solve(f, &system, &y)?;
                            Ok(from_fn(|k| x[k].clone()))
                        })?;
                        // Construction checks the entire Gram of P, including
                        // exact determinant sign. Translation puts a₁ on b₁.
                        let zero = from_fn(|_| f.zero());
                        let mut g = ExactIsometry::new(f, p, zero)?;
                        let source = g.polar(f, &self.origin)?;
                        let shift = sub(f, a, &source)?;
                        g = ExactIsometry::new(f, g.linear().clone(), shift)?;
                        options.add(g);
                    }
                }
            }
        }
        Ok(())
    }
}

fn frame<T: Clone + PartialEq, F: Geometry<Element = T>>(
    f: &mut F,
    tree: &Prepared<'_, T>,
    node: usize,
) -> Result<ExactIsometry<T>> {
    let centre = tree.centres[0];
    let mut p = tree.input.principal_frame.clone();
    if node != centre {
        // A second centre has its own body axes. Transport the supplied
        // principal frame relative to the first body's pose.
        let inv = tree.input.reference[centre].inverse(f)?;
        let relative = tree.input.reference[node].compose(f, &inv)?;
        p = relative.compose(f, &p)?;
    }
    Ok(ExactIsometry::new(
        f,
        p.linear().clone(),
        tree.bodies[node].centre.clone(),
    )?)
}

fn signed_axes<T: Clone + PartialEq, F: Geometry<Element = T>>(
    f: &mut F,
    from: &ExactIsometry<T>,
    to: &ExactIsometry<T>,
    options: &mut Options<T>,
) -> Result<()> {
    let inverse = from.inverse(f)?;
    let minus = f.sub(&f.zero(), &f.one())?;
    for perm in [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ] {
        for bits in 0..8 {
            let matrix = from_fn(|i| {
                from_fn(|j| {
                    if j != perm[i] {
                        f.zero()
                    } else if bits & (1 << i) == 0 {
                        f.one()
                    } else {
                        minus.clone()
                    }
                })
            });
            let zero = from_fn(|_| f.zero());
            let g = ExactIsometry::new(f, matrix, zero)?;
            let action = to.compose(f, &g)?;
            options.count += 1;
            options.add(action.compose(f, &inverse)?);
        }
    }
    Ok(())
}

fn continuous<T: Clone + PartialEq, F: Geometry<Element = T>>(
    f: &mut F,
    tree: &Prepared<'_, T>,
) -> Result<Option<Vector<T>>> {
    if tree.input.bodies.iter().any(|b| !b.axial) {
        return Ok(None);
    }
    // Local z is the declared revolution axis. Repeated eigenvalues
    // need not give it the last column of the principal frame.
    let root = tree.centres[0];
    let frame = ExactIsometry::new(
        f,
        tree.input.reference[root].linear().clone(),
        tree.bodies[root].centre.clone(),
    )?;
    // A vector fixed by a quarter turn lies on the axis. A *symmetric*
    // second moment fixed by it has isotropic transverse block and no
    // cross terms. Together with the axisymmetric region certificates
    // these conditions imply invariance for every angle, pointwise.
    let z = f.zero();
    let one = f.one();
    let minus = f.sub(&z, &one)?;
    let zero = from_fn(|_| f.zero());
    let turn = ExactIsometry::new(
        f,
        [
            [z.clone(), minus, z.clone()],
            [one.clone(), z.clone(), z.clone()],
            [z.clone(), z.clone(), one.clone()],
        ],
        zero,
    )?;
    let inverse = frame.inverse(f)?;
    let quarter = frame.compose(f, &turn)?.compose(f, &inverse)?;
    let axis = [z.clone(), z, one];
    for (b, pose) in tree.bodies.iter().zip(&tree.input.reference) {
        let direction = pose.polar(f, &axis)?;
        if quarter.polar(f, &direction)? != direction
            || transform_inertia(f, &quarter, &b.inertia)? != b.inertia
        {
            return Ok(None);
        }
        for d in &b.directions {
            if quarter.polar(f, d)? != *d {
                return Ok(None);
            }
        }
    }
    for j in &tree.joints {
        if quarter.point(f, &j.mount)? != j.mount {
            return Ok(None);
        }
        for screw in &j.screws {
            if transform_screw(f, &quarter, screw)? != *screw {
                return Ok(None);
            }
        }
    }
    Ok(Some(frame.polar(f, &axis)?))
}

pub(super) fn enumerate<T: Clone + PartialEq, F: Geometry<Element = T>>(
    f: &mut F,
    tree: &Prepared<'_, T>,
) -> Result<Options<T>> {
    let centre = tree.centres[0];
    let principal = frame(f, tree, centre)?;
    let mut options = Options {
        transforms: vec![ExactIsometry::identity(f)],
        count: 0,
        continuous_axis: continuous(f, tree)?,
    };
    for constructor in &tree.input.constructors {
        options.add(constructor.transform.clone())
    }
    if options.continuous_axis.is_some() {
        return Ok(options);
    }
    // The largest suitable colour class supplies the source triple.
    // If colours split, also try the rigid principal axes as diagnostic
    // witnesses so e.g. a broken card is reported at its own field.
    let mut classes = BTreeMap::new();
    for &(child, j) in &tree.edges[centre] {
        classes
            .entry((tree.joints[j].label, tree.codes[child]))
            .or_insert_with(Vec::new)
            .push(&tree.joints[j].mount);
    }
    let split = classes.len() > 1;
    let mut classes = classes.into_iter().collect::<Vec<_>>();
    classes.sort_by_key(|(_, points)| std::cmp::Reverse(points.len()));
    let mut triple = None;
    for (key, points) in &classes {
        if let Some(base) = Triple::base(f, points)? {
            triple = Some((key, base));
            break;
        }
    }
    for &node in &tree.centres {
        if let Some((key, base)) = &triple {
            let images = tree.edges[node]
                .iter()
                .filter(|&&(i, j)| (tree.joints[j].label, tree.codes[i]) == **key)
                .map(|&(_, j)| &tree.joints[j].mount)
                .collect::<Vec<_>>();
            base.images(f, &images, &mut options)?;
        }
        if triple.is_none() || split || tree.tolerance.is_some() {
            let image = frame(f, tree, node)?;
            if triple.is_none() {
                // Without a triple the search depends on the supplied
                // axes. Never certify a truncated search from a false
                // principal-frame assertion.
                let local = image.inverse(f)?;
                let centred = transform_inertia(f, &local, &tree.bodies[node].inertia)?;
                for (i, row) in centred[..3].iter().enumerate() {
                    for x in &row[..i] {
                        let zero = f.zero();
                        if !close(f, x, &zero, tree.tolerance.as_ref())? {
                            return Err(super::Error::Invalid(
                                "principal axes do not diagonalize the central inertia",
                            ));
                        }
                    }
                }
            }
            signed_axes(f, &principal, &image, &mut options)?;
        }
    }
    Ok(options)
}
