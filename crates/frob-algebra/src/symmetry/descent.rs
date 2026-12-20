//! Descend from one centre to its image along the undirected tree.
//! The authoring direction enters once, when transporting a coordinate.

use super::{
    Coordinate, Element, Error, ExactIsometry, Geometry, Mismatch, Result, Route, Screw,
    SignedPermOp, Source,
    geometry::*,
    tree::{Prepared, scalar},
};
use std::fmt::Debug;

fn unequal(path: String, a: impl Debug, b: impl Debug) -> Error {
    Error::Assertion(Mismatch {
        path,
        observed: format!("{a:?}"),
        required: format!("{b:?}"),
        size: None,
    })
}

struct Check<'a, 'b, F: Geometry> {
    f: &'a mut F,
    tree: &'a Prepared<'b, F::Element>,
    g: &'a ExactIsometry<F::Element>,
}

impl<T: Clone + PartialEq, F: Geometry<Element = T>> Check<'_, '_, F> {
    fn number(&mut self, path: impl FnOnce() -> String, a: &T, b: &T) -> Result<()> {
        let f = &mut *self.f;
        if !close(f, a, b, self.tree.tolerance.as_ref())? {
            let delta = f.sub(a, b)?;
            let size = absolute(f, &delta)?;
            return Err(Error::Assertion(Mismatch {
                path: path(),
                observed: scalar(f, a)?,
                required: scalar(f, b)?,
                size: Some(f.coefficients_of(&size)?),
            }));
        }
        Ok(())
    }

    fn body(&mut self, i: usize, j: usize) -> Result<()> {
        let tree = self.tree;
        let src = &tree.input.bodies[i];
        let dst = &tree.input.bodies[j];
        let (a, b) = (&src.cards, &dst.cards);
        for (label, x, y) in [
            ("region", a.region, b.region),
            ("fill", a.fill, b.fill),
            ("material", a.material, b.material),
            ("contact", a.contact, b.contact),
            ("interface", a.interface, b.interface),
        ] {
            if x != y {
                return Err(unequal(format!("bodies[{i}].{label}"), x, y));
            }
        }
        if src.axial != dst.axial {
            return Err(unequal(format!("bodies[{i}].axial"), src.axial, dst.axial));
        }
        let (a, b) = (&tree.bodies[i], &tree.bodies[j]);
        if a.directions.len() != b.directions.len() {
            return Err(unequal(
                format!("bodies[{i}].directions"),
                a.directions.len(),
                b.directions.len(),
            ));
        }
        for (k, (x, y)) in a.directions.iter().zip(&b.directions).enumerate() {
            let image = self.g.polar(self.f, x)?;
            for r in 0..3 {
                self.number(
                    || format!("bodies[{i}].directions[{k}][{r}]"),
                    &image[r],
                    &y[r],
                )?;
            }
        }
        if src.axial {
            let z = [self.f.zero(), self.f.zero(), self.f.one()];
            let from = tree.input.reference[i].polar(self.f, &z)?;
            let to = tree.input.reference[j].polar(self.f, &z)?;
            let image = self.g.polar(self.f, &from)?;
            let product = dot(self.f, &image, &to)?;
            let parallel = absolute(self.f, &product)?;
            self.number(|| format!("bodies[{i}].axis"), &parallel, &self.f.one())?;
        }
        let inertia = transform_inertia(self.f, self.g, &a.inertia)?;
        // Check the mass first so a changed mass is reported as such
        // even when the world frame gives it a non-zero first moment.
        for r in (0..4).rev() {
            for c in (0..=r).rev() {
                self.number(
                    || format!("bodies[{i}].inertia[{r}][{c}]"),
                    &inertia[r][c],
                    &b.inertia[r][c],
                )?;
            }
        }
        Ok(())
    }

    fn coordinate(
        &mut self,
        index: usize,
        a: &Coordinate<T>,
        b: &Coordinate<T>,
        epsilon: i8,
    ) -> Result<i8> {
        for (k, target) in b.limits.iter().enumerate() {
            let source = if epsilon < 0 { 1 - k } else { k };
            let bound = signed(self.f, &a.limits[source], epsilon)?;
            self.number(
                || format!("coordinates[{index}].limits[{source}]"),
                &bound,
                target,
            )?;
        }
        match (&a.drive, &b.drive) {
            (None, None) => Ok(epsilon),
            (Some(x), Some(y)) => {
                if x.kind != y.kind {
                    return Err(unequal(
                        format!("coordinates[{index}].transmission"),
                        x.kind,
                        y.kind,
                    ));
                }
                if x.actuator != y.actuator {
                    return Err(unequal(
                        format!("coordinates[{index}].actuator"),
                        x.actuator,
                        y.actuator,
                    ));
                }
                let from = signed(self.f, &x.ratio, x.orientation)?;
                let to = signed(self.f, &y.ratio, y.orientation)?;
                self.number(|| format!("coordinates[{index}].signed_ratio"), &from, &to)?;
                // ε R_from = R_to ε_motor, even if one motor's
                // reference convention has been reversed.
                Ok(epsilon * x.orientation * y.orientation)
            }
            _ => Err(unequal(
                format!("coordinates[{index}].active"),
                a.drive.is_some(),
                b.drive.is_some(),
            )),
        }
    }

    fn screw_image(
        &mut self,
        index: usize,
        s: &Screw<T>,
        basis: &[Screw<T>],
    ) -> Result<(usize, i8)> {
        let image = transform_screw(self.f, self.g, s)?;
        let mut found = None;
        for (l, target) in basis.iter().enumerate() {
            for sign in [1, -1] {
                let mut matches = true;
                for (x, y) in image
                    .angular
                    .iter()
                    .chain(&image.linear)
                    .zip(target.angular.iter().chain(&target.linear))
                {
                    let to = signed(self.f, y, sign)?;
                    if !close(self.f, x, &to, self.tree.tolerance.as_ref())? {
                        matches = false;
                        break;
                    }
                }
                if matches && found.replace((l, sign)).is_some() {
                    return Err(unequal(
                        format!("coordinates[{index}].screw"),
                        "ambiguous",
                        "unique signed basis vector",
                    ));
                }
            }
        }
        if let Some(m) = found {
            return Ok(m);
        }
        if let [target] = basis {
            // The nearest signed basis element has the larger dot
            // product. Do not report a sign flip as a large geometric
            // fault if only a small off-axis component differs.
            let angular = dot(self.f, &image.angular, &target.angular)?;
            let linear = dot(self.f, &image.linear, &target.linear)?;
            let product = self.f.add(&angular, &linear)?;
            let sign = if self.f.ordering(&product)?.is_lt() {
                -1
            } else {
                1
            };
            for (k, (x, y)) in image
                .angular
                .iter()
                .chain(&image.linear)
                .zip(target.angular.iter().chain(&target.linear))
                .enumerate()
            {
                let required = signed(self.f, y, sign)?;
                self.number(|| format!("coordinates[{index}].screw[{k}]"), x, &required)?;
            }
        }
        Err(unequal(
            format!("coordinates[{index}].screw"),
            "unmatched",
            "signed basis vector",
        ))
    }

    fn joint(&mut self, i: usize, j: usize, out: &mut Element<T>) -> Result<()> {
        let tree = self.tree;
        let (a, b) = (&tree.input.joints[i], &tree.input.joints[j]);
        let (src, dst) = (&tree.joints[i], &tree.joints[j]);
        if a.class != b.class {
            return Err(unequal(format!("joints[{i}].class"), a.class, b.class));
        }
        if src.screws.len() != dst.screws.len() {
            return Err(unequal(
                format!("joints[{i}].dimension"),
                src.screws.len(),
                dst.screws.len(),
            ));
        }
        let pitch = signed(self.f, &a.pitch, self.g.determinant())?;
        self.number(|| format!("joints[{i}].pitch"), &pitch, &b.pitch)?;
        let mount = self.g.point(self.f, &src.mount)?;
        for (k, (x, y)) in mount.iter().zip(&dst.mount).enumerate() {
            self.number(|| format!("joints[{i}].mount[{k}]"), x, y)?;
        }
        let role = if usize::from(out.bodies[a.child]) == b.child {
            1
        } else {
            -1
        };
        let mut used = vec![false; dst.screws.len()];
        for (k, s) in src.screws.iter().enumerate() {
            let index = src.offset + k;
            let (l, sign) = self.screw_image(index, s, &dst.screws)?;
            if std::mem::replace(&mut used[l], true) {
                return Err(unequal(
                    format!("coordinates[{index}].screw"),
                    "aliased",
                    "permutation",
                ));
            }
            let epsilon = role * sign;
            let motor = self.coordinate(index, &a.basis[k], &b.basis[l], epsilon)?;
            out.coordinates.perm[index] = dst.offset + l;
            out.coordinates.signs[index] = epsilon;
            out.motors.perm[index] = dst.offset + l;
            out.motors.signs[index] = motor;
        }
        Ok(())
    }

    fn centre(&mut self) -> Result<usize> {
        let tree = self.tree;
        let from = tree.centres[0];
        if tree.centres.len() == 1 {
            return Ok(from);
        }
        let target = self.g.point(self.f, &tree.bodies[from].centre)?;
        let mut found = None;
        for &i in &tree.centres {
            if aligned(
                self.f,
                &target,
                &tree.bodies[i].centre,
                tree.tolerance.as_ref(),
            )? && found.replace(i).is_some()
            {
                return Err(unequal("centre".into(), "ambiguous", "unique image"));
            }
        }
        found.ok_or_else(|| unequal("centre".into(), "unmatched", "image of centre"))
    }

    fn edge(
        &mut self,
        from: usize,
        to: usize,
        source: usize,
        used: &[bool],
    ) -> Result<(usize, usize)> {
        let tree = self.tree;
        let marker = self.g.point(self.f, &tree.joints[source].mount)?;
        let centre = self.g.point(self.f, &tree.bodies[from].centre)?;
        let mut best = None;
        let mut tied = false;
        for &(node, j) in &tree.edges[to] {
            if used[node] {
                continue;
            }
            let mount = aligned(
                self.f,
                &marker,
                &tree.joints[j].mount,
                tree.tolerance.as_ref(),
            )?;
            let location = aligned(
                self.f,
                &centre,
                &tree.bodies[node].centre,
                tree.tolerance.as_ref(),
            )?;
            let score = (
                mount,
                location,
                tree.codes[from] == tree.codes[node],
                tree.joints[source].label == tree.joints[j].label,
            );
            if best.is_none_or(|(s, _, _)| score > s) {
                best = Some((score, node, j));
                tied = false;
            } else if best.is_some_and(|(s, _, _)| score == s) {
                tied = true
            }
        }
        if tied {
            return Err(unequal(
                format!("joints[{source}].mount"),
                "ambiguous",
                "unique image",
            ));
        }
        best.map(|(_, a, b)| (a, b)).ok_or_else(|| {
            unequal(
                format!("joints[{source}].mount"),
                "missing",
                "adjacent endpoint",
            )
        })
    }
}

fn pair(a: u16, b: u16) -> (usize, usize) {
    (usize::from(a.min(b)), usize::from(a.max(b)))
}

pub(super) fn verify<T: Clone + PartialEq, F: Geometry<Element = T>>(
    f: &mut F,
    tree: &Prepared<'_, T>,
    g: ExactIsometry<T>,
) -> Result<Element<T>> {
    let input = tree.input;
    let mut out = Element {
        transform: g,
        bodies: vec![u16::MAX; tree.bodies.len()],
        joints: vec![u16::MAX; tree.joints.len()],
        coordinates: SignedPermOp::identity(tree.dimensions),
        motors: SignedPermOp::identity(tree.dimensions),
        route: match &input.source {
            Source::Exact => Route::ExactField,
            Source::Imported { tolerance } => Route::Tolerance(tolerance.clone()),
        },
    };
    let transform = out.transform.clone();
    let mut check = Check {
        f,
        tree,
        g: &transform,
    };
    let identity = transform == ExactIsometry::identity(check.f);
    let first = tree.centres[0];
    let target = if identity { first } else { check.centre()? };
    let mut queue = vec![first];
    let mut used = vec![false; tree.bodies.len()];
    out.bodies[first] = target as u16;
    used[target] = true;
    let mut cursor = 0;
    while cursor < queue.len() {
        let i = queue[cursor];
        let j = usize::from(out.bodies[i]);
        let src = &tree.edges[i];
        let dst = &tree.edges[j];
        if src.len() != dst.len() {
            return Err(unequal(format!("bodies[{i}].degree"), src.len(), dst.len()));
        }
        for &(child, index) in src {
            if out.bodies[child] != u16::MAX {
                continue;
            }
            let (node, edge) = if identity {
                (child, index)
            } else {
                check.edge(child, j, index, &used)?
            };
            out.bodies[child] = node as u16;
            out.joints[index] = edge as u16;
            used[node] = true;
            queue.push(child);
        }
        cursor += 1;
    }
    // Deterministic first mismatch in the caller's numbering, even if
    // the descent started from a virtual root at the middle joint.
    for (i, &j) in out.bodies.iter().enumerate() {
        check.body(i, usize::from(j))?
    }
    for i in 0..out.joints.len() {
        check.joint(i, usize::from(out.joints[i]), &mut out)?
    }
    for &(i, j) in &input.bus {
        let edge = pair(out.bodies[i], out.bodies[j]);
        if !input.bus.contains(&edge) {
            return Err(unequal("bus".into(), edge, (i, j)));
        }
    }
    for &(i, j, label) in &input.constraints {
        let (a, b) = pair(out.bodies[i], out.bodies[j]);
        if !input.constraints.contains(&(a, b, label)) {
            return Err(unequal("constraints".into(), (a, b, label), (i, j, label)));
        }
    }
    Ok(out)
}
