//! Independent tree realization of the existing constructor-backed grid.
//! The module card already commits to its geometry, mass and bus wiring.
//! Unit point measures at the mounts encode only the additional incidence
//! constraint. They are never supplied to a dynamics solver.

use super::{
    Base, BodyRec, Cards, Coordinate, Drive, ExactIsometry, JointRec, Rational, Screw, Source,
    SymmetryInput, geometry::cross,
};
use crate::{
    AlgebraError, FiniteGroup,
    group::context::{Anchor, BodyLayout, Frame, MechGroup},
};
use frob_core::{
    exact::{Budget, Int},
    id::{Blake3, hash_blob},
};
use std::{array::from_fn, collections::BTreeSet};

type Q = Rational;

fn invalid(reason: impl Into<String>) -> AlgebraError {
    AlgebraError::InvalidRepresentation(reason.into())
}

fn card(region: Blake3) -> Cards {
    Cards {
        region,
        fill: region,
        material: region,
        contact: region,
        interface: region,
    }
}

fn point() -> [[Q; 4]; 4] {
    from_fn(|i| from_fn(|j| Q::from(i64::from(i == 3 && j == 3))))
}

impl BodyLayout {
    fn skeleton(&self, f: &mut Budget) -> Result<SymmetryInput<Q>, AlgebraError> {
        let id = ExactIsometry::identity(f);
        let mut directions = vec![[0, 0, 1].map(Q::from)];
        match self.candidates {
            FiniteGroup::C2 => directions.push([1, 0, 0].map(Q::from)),
            FiniteGroup::D2 => {}
            FiniteGroup::Dn(_) => {
                return Err(invalid("radial mounts require the cyclotomic route"));
            }
        }
        let mut inertia = point();
        for (i, &m) in self.chassis_moments.iter().enumerate() {
            inertia[i][i] = Q::new(Int::from(m), Int::from(1_i64), f)
                .map_err(|_| invalid("invalid chassis moment"))?;
        }
        let mut bodies = vec![BodyRec {
            parent: None,
            cards: card(hash_blob(b"centred-chassis/1")),
            inertia,
            directions,
            axial: false,
        }];
        let mut reference = vec![id.clone()];
        let mut joints = vec![];
        let mut bus = BTreeSet::new();
        for site in &self.sites {
            let Anchor::Grid(p) = site.at else {
                return Err(invalid("expected a grid attachment"));
            };
            let world = p.map(Q::from);
            let pose = ExactIsometry::new(f, id.linear().clone(), world.clone())
                .map_err(|_| invalid("invalid module frame"))?;
            let mut parent = 0;
            for joint in &site.joints {
                let child = bodies.len();
                // Distinct coordinates are serial even when their axes
                // coincide. Never use parallel screws as one joint basis.
                let mount = if parent == 0 {
                    world.clone()
                } else {
                    [0, 0, 0].map(Q::from)
                };
                let angular = from_fn(|i| {
                    Q::from(if i == joint.axis.axis {
                        i64::from(joint.axis.sign)
                    } else {
                        0
                    })
                });
                let linear = cross(f, &mount, &angular)
                    .map_err(|_| invalid("grid twist exceeds arithmetic budget"))?;
                joints.push(JointRec {
                    child,
                    class: hash_blob(b"grid-revolute/1"),
                    pitch: Q::from(0),
                    mount,
                    basis: vec![Coordinate {
                        screw: Screw { angular, linear },
                        limits: joint.limits.map(Q::from),
                        drive: Some(Drive {
                            kind: hash_blob(b"grid-fixed-transmission/1"),
                            actuator: joint.actuator_card,
                            ratio: Q::from(i64::from(joint.gear)),
                            orientation: joint.motor_direction,
                        }),
                    }],
                });
                bodies.push(BodyRec {
                    parent: Some(parent),
                    cards: card(site.card),
                    inertia: point(),
                    directions: vec![],
                    axial: false,
                });
                bus.insert((parent, child));
                reference.push(pose.clone());
                parent = child;
            }
        }
        Ok(SymmetryInput {
            bodies,
            joints,
            reference,
            bus,
            constraints: BTreeSet::new(),
            principal_frame: id,
            constructors: vec![],
            base: Base::Fixed,
            source: Source::Exact,
        })
    }

    /// Cross-check the exact constructor action against full tree
    /// discovery before releasing it to observation and policy consumers.
    /// Both the chassis and the module cards remain the authority for
    /// physical data. Only the tree incidence is expanded here.
    pub fn discover_checked_grid(self) -> Result<MechGroup, AlgebraError> {
        let group = self.discover()?;
        let layout = group.layout();
        let mut f = Budget::default();
        let tree = layout.skeleton(&mut f)?;
        let exact = tree
            .discover(&mut f)
            .map_err(|e| invalid(format!("exact grid discovery failed: {e:?}")))?;
        for index in 0..layout.candidates.order()? {
            let frame = Frame::new(layout.candidates, index)?;
            let mut linear = tree.principal_frame.linear().clone();
            for col in 0..3 {
                let v = from_fn(|i| i64::from(i == col));
                let Some(image) = frame.grid_vector(v, false) else {
                    return Err(invalid("grid image is not an exact basis vector"));
                };
                for (row, c) in linear.iter_mut().zip(image) {
                    row[col] = Q::from(c)
                }
            }
            let transform = ExactIsometry::new(&mut f, linear, [0, 0, 0].map(Q::from))
                .map_err(|_| invalid("non-orthogonal grid action"))?;
            let image = exact.elements.iter().find(|e| e.transform == transform);
            if image.is_some() != group.elements().contains(index) {
                return Err(invalid("constructor and tree stabilizers disagree"));
            }
            let Some(image) = image else { continue };
            let (coords, motors) = group.coordinate_images(index)?;
            if &image.coordinates != coords || &image.motors != motors {
                return Err(invalid("constructor and tree coordinate actions disagree"));
            }
        }
        Ok(group)
    }
}
