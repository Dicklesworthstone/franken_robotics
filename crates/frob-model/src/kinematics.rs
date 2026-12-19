//! Screw coordinates, rooted tree and explicit closure edges for A-01.
//! A body pose is its displacement from home. Thus neither a change
//! of the chosen platform nor a shared branch duplicates a coordinate.

mod pose;

use frob_core::exact::{Budget, Error as Arithmetic, Rational as Q, linalg};
use frob_design::kinematics::{Design, Joint};
use pose::{Pose, cross};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

/// Spatial screw (angular xyz, linear xyz) in one world frame.
pub type Screw = [Q; 6];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    Topology(&'static str),
    JointClass(String),
    CoordinateCount,
    Unassembled(String),
    IrrationalPitch,
    Exact(Arithmetic),
}

impl From<Arithmetic> for Error {
    fn from(value: Arithmetic) -> Self {
        Self::Exact(value)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cycle {
    pub name: String,
    pub moving: bool,
    /// Joint indices on the two paths out of their last common ancestor.
    /// Endpoints agree at assembly. Closure is the final edge of limb 0.
    pub limbs: [Vec<usize>; 2],
}

#[derive(Debug)]
pub struct Graph<'a> {
    design: &'a Design,
    tree: Vec<usize>,
    cycles: Vec<Cycle>,
    offsets: Vec<usize>,
}

/// Check the declared joint against the actual span, independently of
/// the design reader. For the admitted vocabulary the angular rank,
/// pitch and bracket closure distinguish all nontrivial classes.
fn check_joint(j: &Joint, b: &mut Budget) -> Result<(), Error> {
    let (dimension, angular) = match j.class.as_str() {
        "fixed" => (0, 0),
        "R" | "H" => (1, 1),
        "P" => (1, 0),
        "C" => (2, 1),
        "E" => (3, 1),
        "S" => (3, 3),
        "free" => (6, 3),
        _ => return Err(Error::JointClass(j.name.clone())),
    };
    let invalid = || Error::JointClass(j.name.clone());
    if j.basis.len() != dimension || j.actuated > dimension {
        return Err(invalid());
    }
    if dimension == 0 {
        return Ok(());
    }
    let mut rows = Vec::new();
    let mut parts = Vec::new();
    for g in &j.basis {
        let [a, c, d, x, y, z] = Pose::identity().screw(g, b)?;
        let w = [a, c, d];
        let v = [x, y, z];
        if pose::dot(&w, &v, b)?.is_zero() == (j.class == "H") {
            return Err(invalid());
        }
        rows.push(w.iter().chain(&v).cloned().collect::<Vec<_>>());
        parts.push((w, v));
    }
    let directions = parts.iter().map(|(w, _)| w.to_vec()).collect::<Vec<_>>();
    if linalg::rank(b, &directions)? != angular || linalg::rank(b, &rows)? != dimension {
        return Err(invalid());
    }
    if (2..6).contains(&dimension) {
        for (i, (u, x)) in parts.iter().enumerate() {
            for (v, y) in &parts[..i] {
                let mut bracket = cross(u, v, b)?.to_vec();
                for (a, c) in cross(u, y, b)?.iter().zip(cross(v, x, b)?) {
                    bracket.push(a.minus(&c, b)?);
                }
                rows.push(bracket);
            }
        }
        if linalg::rank(b, &rows)? != dimension {
            return Err(invalid());
        }
    }
    Ok(())
}

impl<'a> Graph<'a> {
    /// The original tree checker keeps its no-cycle invariant. Only
    /// named chords may introduce a cycle in this separate graph.
    pub fn compile(design: &'a Design, b: &mut Budget) -> Result<Self, Error> {
        let mut names = BTreeMap::new();
        let mut offsets = vec![0];
        let mut width = 0;
        if design.joints.len() > 256 || design.closures.len() > 32 || design.samples.len() > 64 {
            return Err(Error::Topology("kinematic input limits"));
        }
        for (i, j) in design.joints.iter().enumerate() {
            if j.parent == j.child || names.insert(&j.name, i).is_some() {
                return Err(Error::Topology("self-edge or repeated joint"));
            }
            check_joint(j, b)?;
            width += j.basis.len();
            offsets.push(width);
        }
        if width > 256 {
            return Err(Error::CoordinateCount);
        }
        let mut chords = BTreeSet::new();
        let mut loops = BTreeSet::new();
        for c in &design.closures {
            let i = *names
                .get(&c.joint)
                .ok_or(Error::Topology("missing closure joint"))?;
            if !chords.insert(i) || !loops.insert(&c.name) {
                return Err(Error::Topology("duplicate closure"));
            }
        }
        let mut paths = BTreeMap::from([(&design.root, Vec::new())]);
        let mut tree = Vec::new();
        let mut remaining = (0..design.joints.len())
            .filter(|i| !chords.contains(i))
            .collect::<BTreeSet<_>>();
        while !remaining.is_empty() {
            let &i = remaining
                .iter()
                .find(|&&i| paths.contains_key(&design.joints[i].parent))
                .ok_or(Error::Topology("unreachable or cyclic tree"))?;
            let j = &design.joints[i];
            let mut path = paths[&j.parent].clone();
            path.push(i);
            if paths.insert(&j.child, path).is_some() {
                return Err(Error::Topology("two tree parents"));
            }
            tree.push(i);
            remaining.remove(&i);
        }
        let mut cycles = Vec::new();
        for c in &design.closures {
            let edge = names[&c.joint];
            let j = &design.joints[edge];
            let a = paths
                .get(&j.parent)
                .ok_or(Error::Topology("unknown closure parent"))?;
            let d = paths
                .get(&j.child)
                .ok_or(Error::Topology("unknown closure child"))?;
            let common = a.iter().zip(d).take_while(|(a, d)| a == d).count();
            let mut limb = a[common..].to_vec();
            limb.push(edge);
            cycles.push(Cycle {
                name: c.name.clone(),
                moving: c.moving,
                limbs: [limb, d[common..].to_vec()],
            });
        }
        Ok(Self {
            design,
            tree,
            cycles,
            offsets,
        })
    }

    #[must_use]
    pub fn cycles(&self) -> &[Cycle] {
        &self.cycles
    }
    #[must_use]
    pub fn coordinates(&self, joint: usize) -> Range<usize> {
        self.offsets[joint]..self.offsets[joint + 1]
    }
    #[must_use]
    pub fn width(&self) -> usize {
        self.offsets[self.design.joints.len()]
    }
    #[must_use]
    pub const fn design(&self) -> &'a Design {
        self.design
    }

    /// Require exact closure in SE(3), including the rotation and all
    /// translations. Never take the rank at an open pose.
    pub fn assemble(&self, q: &[Q], b: &mut Budget) -> Result<Vec<Screw>, Error> {
        self.assemble_at(q, &Q::from(0), b)
    }

    /// A positive tolerance is for independently labelled numeric
    /// evidence only. It bounds every entry of the displacement mismatch.
    pub fn assemble_at(&self, q: &[Q], tolerance: &Q, b: &mut Budget) -> Result<Vec<Screw>, Error> {
        if q.len() != self.width() || tolerance < &Q::from(0) {
            return Err(Error::CoordinateCount);
        }
        let mut poses = BTreeMap::from([(&self.design.root, Pose::identity())]);
        let mut screws = vec![std::array::from_fn(|_| Q::from(0)); self.width()];
        for i in self.tree.iter().copied().chain(
            self.cycles
                .iter()
                .filter_map(|c| c.limbs[0].last().copied()),
        ) {
            let j = &self.design.joints[i];
            let mut frame = poses[&j.parent].clone();
            for (g, k) in j.basis.iter().zip(self.coordinates(i)) {
                screws[k] = frame.screw(g, b)?;
                frame.advance(g, &q[k], b)?;
            }
            if let Some(existing) = poses.get(&j.child) {
                if !frame.agrees(existing, tolerance, b)? {
                    return Err(Error::Unassembled(j.name.clone()));
                }
            } else {
                poses.insert(&j.child, frame);
            }
        }
        Ok(screws)
    }
}
