//! Exact context discovery for a centred chassis with bounded module sites.
//! This is the finite, constructor-backed case of N13-15. No approximate
//! mesh matching, link names, or family tag can supply a positive witness.

use std::collections::{BTreeMap, BTreeSet};

use frob_core::id::Blake3;
use frob_core::m1_contracts::ModelId;

use super::{AlgebraError, Breaker, SignedPermOp, invalid};
use crate::group::FiniteGroup;

fn order(group: FiniteGroup) -> Result<usize, AlgebraError> {
    let n = group.order()?;
    if n > 24 {
        return Err(invalid(
            "context discovery admits at most twelve radial sites",
        ));
    }
    Ok(n)
}

// Apply b, then a. These are indices in the *original* discovery table,
// including after restricting to a subgroup.
fn product(group: FiniteGroup, a: usize, b: usize) -> usize {
    match group {
        FiniteGroup::C2 | FiniteGroup::D2 => a ^ b,
        FiniteGroup::Dn(n) => {
            let j = if a < n { b % n } else { n - b % n };
            ((a / n) ^ (b / n)) * n + (a % n + j) % n
        }
    }
}

/// A checked subset. A subgroup by itself is **not** evidence of symmetry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subgroup {
    group: FiniteGroup,
    elements: Vec<usize>,
}

impl Subgroup {
    pub fn new(group: FiniteGroup, mut elements: Vec<usize>) -> Result<Self, AlgebraError> {
        let count = order(group)?;
        elements.sort_unstable();
        if elements.first() != Some(&0)
            || elements.iter().any(|&g| g >= count)
            || elements.windows(2).any(|p| p[0] == p[1])
        {
            return Err(invalid(
                "subgroup needs identity and distinct in-range elements",
            ));
        }
        for &g in &elements {
            let mut inverse = false;
            for &h in &elements {
                let gh = product(group, g, h);
                if !elements.contains(&gh) {
                    return Err(invalid("candidate subset is not closed"));
                }
                inverse |= gh == 0 && product(group, h, g) == 0;
            }
            if !inverse {
                return Err(invalid("missing inverse"));
            }
        }
        Ok(Self { group, elements })
    }

    #[must_use]
    pub const fn parent(&self) -> FiniteGroup {
        self.group
    }

    #[must_use]
    pub fn elements(&self) -> &[usize] {
        &self.elements
    }

    #[must_use]
    pub fn contains(&self, g: usize) -> bool {
        self.elements.contains(&g)
    }

    pub fn compose(&self, g: usize, h: usize) -> Result<usize, AlgebraError> {
        if !self.contains(g) || !self.contains(h) {
            return Err(invalid("element outside subgroup"));
        }
        Ok(product(self.group, g, h))
    }

    pub fn inverse(&self, g: usize) -> Result<usize, AlgebraError> {
        self.elements
            .iter()
            .copied()
            .find(|&h| self.compose(g, h) == Ok(0))
            .ok_or_else(|| invalid("unknown element"))
    }

    pub fn intersection(&self, other: &Self) -> Result<Self, AlgebraError> {
        if self.group != other.group {
            return Err(invalid("different parent actions"));
        }
        Self::new(
            self.group,
            self.elements
                .iter()
                .copied()
                .filter(|&g| other.contains(g))
                .collect(),
        )
    }

    pub fn restrict(&self, keep: impl Fn(usize) -> bool) -> Result<Self, AlgebraError> {
        Self::new(
            self.group,
            self.elements.iter().copied().filter(|&g| keep(g)).collect(),
        )
    }
}

/// A root-centred isometry R^turn S^mirror. S reverses y. The C2 and
/// Klein tables use the historical e, lr, fb, diag order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame {
    n: usize,
    turn: usize,
    mirror: bool,
}

impl Frame {
    pub fn new(group: FiniteGroup, g: usize) -> Result<Self, AlgebraError> {
        if g >= order(group)? {
            return Err(invalid("unknown group element"));
        }
        let (n, turn, mirror) = match group {
            FiniteGroup::C2 | FiniteGroup::D2 => (2, g / 2, g == 1 || g == 2),
            FiniteGroup::Dn(n) => (n, g % n, g >= n),
        };
        Ok(Self { n, turn, mirror })
    }

    #[must_use]
    pub const fn determinant(self) -> i8 {
        if self.mirror { -1 } else { 1 }
    }

    /// Radial axes follow their spoke, so the rotation cancels between
    /// frames. A non-cardinal turn of root x/y has no signed-permutation
    /// representation. Disallow it rather than rounding to a nearby axis.
    pub(super) fn axis(self, i: usize, radial: bool, axial: bool) -> Option<(usize, i8)> {
        if i >= 3 {
            return None;
        }
        let mut sign = if axial { self.determinant() } else { 1 };
        if i == 1 {
            sign *= self.determinant();
        }
        if i == 2 || radial {
            return Some((i, sign));
        }
        if !(4 * self.turn).is_multiple_of(self.n) {
            return None;
        }
        match 4 * self.turn / self.n {
            0 => Some((i, sign)),
            1 => Some((1 - i, if i == 0 { sign } else { -sign })),
            2 => Some((i, -sign)),
            _ => Some((1 - i, if i == 0 { -sign } else { sign })),
        }
    }

    /// Transport a measured vector. The exact grid path below is used for
    /// discovery. This float path is for measured attitude and twist only.
    #[must_use]
    pub fn vector(self, [x, y, z]: [f64; 3], axial: bool) -> [f64; 3] {
        let (s, c) = if (4 * self.turn).is_multiple_of(self.n) {
            [(0., 1.), (1., 0.), (0., -1.), (-1., 0.)][4 * self.turn / self.n]
        } else {
            (std::f64::consts::TAU * self.turn as f64 / self.n as f64).sin_cos()
        };
        let y = y * f64::from(self.determinant());
        let sign = if axial {
            f64::from(self.determinant())
        } else {
            1.
        };
        [sign * (c * x - s * y), sign * (s * x + c * y), sign * z]
    }

    pub(super) fn anchor(self, at: Anchor) -> Option<Anchor> {
        match at {
            Anchor::Grid(v) => {
                let mut out = [0; 3];
                for (i, value) in v.into_iter().enumerate() {
                    if value == 0 {
                        continue;
                    }
                    let (j, sign) = self.axis(i, false, false)?;
                    out[j] = value.checked_mul(i64::from(sign))?;
                }
                Some(Anchor::Grid(out))
            }
            Anchor::Spoke {
                radius_um,
                index,
                z_um,
            } if index < self.n && radius_um > 0 => {
                let index = if self.mirror { self.n - index } else { index };
                Some(Anchor::Spoke {
                    radius_um,
                    index: (self.turn + index) % self.n,
                    z_um,
                })
            }
            Anchor::Spoke { .. } => None,
        }
    }

    /// Transport a declared site, including its facing direction. An
    /// unrepresentable image never certifies a match on the grid.
    #[must_use]
    pub fn placement(self, item: &Placement) -> Option<Placement> {
        let at = self.anchor(item.at)?;
        let facing = if let Some(d) = item.facing {
            if !matches!(d.sign, -1 | 1) {
                return None;
            }
            let (axis, sign) = self.axis(d.axis, at.radial(), false)?;
            Some(Direction {
                axis,
                sign: sign * d.sign,
            })
        } else {
            None
        };
        Some(Placement {
            at,
            facing,
            card: item.card,
        })
    }
}

/// Cartesian micrometres, or a constructor index on a finite ring. The
/// latter avoids storing rounded cosine and sine coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Anchor {
    Grid([i64; 3]),
    Spoke {
        radius_um: u64,
        index: usize,
        z_um: i64,
    },
}

impl Anchor {
    pub(super) fn radial(self) -> bool {
        matches!(self, Self::Spoke { .. })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Direction {
    pub axis: usize,
    pub sign: i8,
}

/// Geometry with a canonical card for all remaining attributes. For a
/// sensor the card includes calibration, FOV, pattern, rate, clock and noise.
/// Only scalar/invariant card attributes may be hidden in the digest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Placement {
    pub at: Anchor,
    pub facing: Option<Direction>,
    pub card: Blake3,
}

/// Local revolute screw at a module. A spoke uses radial, tangential, z
/// axes. Limits are exact microradians, gear is the signed fixed ratio.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Joint {
    pub axis: Direction,
    pub limits: [i64; 2],
    pub gear: i32,
    pub motor_direction: i8,
    pub actuator_card: Blake3,
}

/// The module card identifies its canonical local shape, mass distribution,
/// materials, bus connection and contact law before live sole changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Module {
    pub at: Anchor,
    pub card: Blake3,
    pub joints: Vec<Joint>,
}

/// Candidate family for an axis-aligned or radial constructor. Only the
/// origin-centred, diagonal-inertia chassis and module layout represented
/// here are admitted. Imported arbitrary trees require separate discovery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BodyLayout {
    pub model: ModelId,
    pub candidates: FiniteGroup,
    pub chassis_moments: [u64; 3],
    pub sites: Vec<Module>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Images {
    pub sites: Vec<usize>,
    pub joints: SignedPermOp,
    pub motors: SignedPermOp,
}

/// Validated site and signed joint maps. This object cannot transform
/// policy inputs until the observations and live evidence have been checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MechGroup {
    pub(super) layout: BodyLayout,
    pub(super) elements: Subgroup,
    pub(super) images: Vec<Result<Images, Breaker>>,
}

impl MechGroup {
    #[must_use]
    pub const fn elements(&self) -> &Subgroup {
        &self.elements
    }
    #[must_use]
    pub const fn layout(&self) -> &BodyLayout {
        &self.layout
    }

    /// Signed joint coordinates and motors in the discovered mechanical
    /// order. These describe the chassis. Policy channels require the
    /// separate observation and task checks on `ObsGroup`.
    pub fn coordinate_images(
        &self,
        element: usize,
    ) -> Result<(&SignedPermOp, &SignedPermOp), AlgebraError> {
        let image = self
            .images
            .get(element)
            .and_then(|x| x.as_ref().ok())
            .ok_or_else(|| invalid("element outside the mechanical group"))?;
        Ok((&image.joints, &image.motors))
    }

    #[must_use]
    pub fn breaker(&self, g: usize) -> Option<Breaker> {
        self.images
            .get(g)
            .map_or(Some(Breaker::Geometry), |x| x.as_ref().err().copied())
    }
}

impl BodyLayout {
    pub fn discover(self) -> Result<MechGroup, AlgebraError> {
        let count = order(self.candidates)?;
        if self.sites.is_empty() || self.sites.len() > 1024 || self.chassis_moments.contains(&0) {
            return Err(invalid("invalid module count or chassis moments"));
        }
        let mut by_site = BTreeMap::new();
        let mut dim = 0;
        for (site, module) in self.sites.iter().enumerate() {
            if module.joints.is_empty()
                || module.joints.len() > 64
                || by_site.insert(module.at, (site, dim)).is_some()
            {
                return Err(invalid("empty, oversized or ambiguous module"));
            }
            dim += module.joints.len();
            for joint in &module.joints {
                if joint.gear == 0
                    || !matches!(joint.motor_direction, -1 | 1)
                    || !matches!(joint.axis.sign, -1 | 1)
                    || joint.axis.axis >= 3
                    || joint.limits[0] > joint.limits[1]
                {
                    return Err(invalid("invalid signed joint or transmission"));
                }
            }
        }
        if dim > 2048 {
            return Err(invalid("too many articulated coordinates"));
        }
        let images: Vec<_> = (0..count)
            .map(|g| {
                let frame = Frame::new(self.candidates, g).map_err(|_| Breaker::Geometry)?;
                self.match_sites(frame, &by_site, dim)
            })
            .collect();
        let elements = Subgroup::new(
            self.candidates,
            (0..count).filter(|&g| images[g].is_ok()).collect(),
        )?;
        for &g in elements.elements() {
            for &h in elements.elements() {
                let [a, b, c] = [g, h, elements.compose(g, h)?].map(|i| images[i].as_ref().ok());
                let (Some(a), Some(b), Some(c)) = (a, b, c) else {
                    return Err(invalid("missing site action"));
                };
                if b.sites
                    .iter()
                    .enumerate()
                    .any(|(i, &j)| a.sites[j] != c.sites[i])
                    || !composes(&a.joints, &b.joints, &c.joints)
                    || !composes(&a.motors, &b.motors, &c.motors)
                {
                    return Err(invalid("inconsistent mechanical product"));
                }
            }
        }
        Ok(MechGroup {
            layout: self,
            elements,
            images,
        })
    }

    fn match_sites(
        &self,
        frame: Frame,
        by_site: &BTreeMap<Anchor, (usize, usize)>,
        dim: usize,
    ) -> Result<Images, Breaker> {
        if self.chassis_moments[0] != self.chassis_moments[1]
            && !(2 * frame.turn).is_multiple_of(frame.n)
        {
            return Err(Breaker::Geometry);
        }
        let mut sites = Vec::with_capacity(self.sites.len());
        let mut perm = Vec::with_capacity(dim);
        let mut signs = Vec::with_capacity(dim);
        let mut motor_signs = Vec::with_capacity(dim);
        for module in &self.sites {
            let image = frame.anchor(module.at).ok_or(Breaker::Geometry)?;
            let &(index, offset) = by_site.get(&image).ok_or(Breaker::Geometry)?;
            let target = &self.sites[index];
            if target.card != module.card || target.joints.len() != module.joints.len() {
                return Err(Breaker::Geometry);
            }
            sites.push(index);
            for (j, (src, dst)) in module.joints.iter().zip(&target.joints).enumerate() {
                let (axis, sign) = frame
                    .axis(src.axis.axis, module.at.radial(), true)
                    .ok_or(Breaker::JointAxis)?;
                if axis != dst.axis.axis {
                    return Err(Breaker::JointAxis);
                }
                let epsilon = sign * src.axis.sign * dst.axis.sign;
                let [lo, hi] = src.limits;
                let limits = if epsilon == 1 {
                    [lo, hi]
                } else {
                    [
                        hi.checked_neg().ok_or(Breaker::JointLimits)?,
                        lo.checked_neg().ok_or(Breaker::JointLimits)?,
                    ]
                };
                if limits != dst.limits {
                    return Err(Breaker::JointLimits);
                }
                if src.actuator_card != dst.actuator_card
                    || i64::from(src.gear) * i64::from(src.motor_direction)
                        != i64::from(dst.gear) * i64::from(dst.motor_direction)
                {
                    return Err(Breaker::Transmission);
                }
                // rho_joint R = R rho_motor, including a compensated reversed gear.
                perm.push(offset + j);
                signs.push(epsilon);
                motor_signs.push(epsilon * src.motor_direction * dst.motor_direction);
            }
        }
        if sites.iter().collect::<BTreeSet<_>>().len() != sites.len() {
            return Err(Breaker::Geometry);
        }
        Ok(Images {
            sites,
            joints: SignedPermOp::new(perm.clone(), signs).map_err(|_| Breaker::JointAxis)?,
            motors: SignedPermOp::new(perm, motor_signs).map_err(|_| Breaker::Transmission)?,
        })
    }
}

pub(super) fn composes(g: &SignedPermOp, h: &SignedPermOp, gh: &SignedPermOp) -> bool {
    h.perm
        .iter()
        .enumerate()
        .all(|(i, &j)| g.perm[j] == gh.perm[i] && h.signs[i] * g.signs[j] == gh.signs[i])
}
