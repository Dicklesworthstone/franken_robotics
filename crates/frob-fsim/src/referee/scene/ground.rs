//! What a robot stands on: a level plane, or the fixed bodies of a generated world (RC2-15).
//!
//! Both follow one rule. The ground's friction decides wherever a robot touches it, and each foot keeps its own
//! resistance to spinning and rolling.
use super::{
    ColliderShape, ContactDim, FLOOR_PRIORITY, ImportNote, Quat, RefereeRefusal,
    RefereeRefusalKind, RefereeScene, Se3, So3, SolverImp, SolverRef, Vec3, WorldGeom, WorldShape,
    finite, upstream,
};
use fs_contact::impedance::combine_contact_materials_with_policy;
use fs_geom::heightfield::{HeightFieldChart, HeightFieldExtent};
use fs_runtime::robotics_world::{ContactMaterial, ContactPairOverride};
use std::{collections::BTreeMap, sync::Arc};

/// The engine looks at every pair with a rule of its own in every step.
const MOST_PAIRS: usize = 20_000;

/// A fixed shape in world axes, in metres.
#[derive(Debug, Clone, PartialEq)]
pub enum FixedShape {
    /// Everything below this height.
    Below(f64),
    Box {
        centre: [f64; 3],
        /// Unit quaternion, scalar first.
        turn: [f64; 4],
        half: [f64; 3],
    },
    /// Everything within `radius` of the straight line between two points.
    Rod { ends: [[f64; 3]; 2], radius: f64 },
    /// Heights over `centre` on an even grid, row after row; a row runs along x. Solid from `depth` below `centre`.
    Grid {
        centre: [f64; 3],
        half: [f64; 2],
        columns: usize,
        heights: Vec<f64>,
        depth: f64,
    },
}

/// A fixed body and its Coulomb friction.
#[derive(Debug, Clone, PartialEq)]
pub struct FixedBody {
    pub shape: FixedShape,
    pub friction: f64,
}

/// A shape of the robot that can touch the ground.
struct Foot {
    id: usize,
    material: ContactMaterial,
}

/// The material of all ground with one friction, and the feet that need more than that material can say.
struct Surface {
    friction: f64,
    material: ContactMaterial,
    pairs: Vec<(usize, ContactPairOverride)>,
}

fn pose(centre: [f64; 3], turn: So3) -> Result<Se3, RefereeRefusal> {
    let [x, y, z] = centre;
    Se3::from_parts(turn, Vec3::new(x, y, z)).map_err(upstream)
}

fn turned([w, x, y, z]: [f64; 4]) -> Result<So3, RefereeRefusal> {
    So3::try_from_quat(Quat { w, x, y, z }).map_err(upstream)
}

impl FixedShape {
    fn placed(&self) -> Result<(Se3, WorldShape), RefereeRefusal> {
        let primitive = |shape| WorldShape::Primitive(shape);
        Ok(match self {
            Self::Below(z) => {
                finite("ground.z_m", &[*z])?;
                (
                    pose([0., 0., *z], So3::identity())?,
                    primitive(ColliderShape::Plane),
                )
            }
            Self::Box { centre, turn, half } => {
                finite("ground.box", &[&centre[..], turn, half].concat())?;
                let half_extents = *half;
                (
                    pose(*centre, turned(*turn)?)?,
                    primitive(ColliderShape::Box { half_extents }),
                )
            }
            Self::Rod { ends, radius } => {
                finite("ground.rod", &[&ends[0][..], &ends[1], &[*radius]].concat())?;
                let along = [0, 1, 2].map(|i| ends[1][i] - ends[0][i]);
                let length = along.iter().map(|v| v * v).sum::<f64>().sqrt();
                if length == 0. {
                    let field = "ground.rod";
                    return Err(RefereeRefusal::new(
                        RefereeRefusalKind::InvalidParameter { field },
                        "both ends of a rod are the same point",
                    ));
                }
                // The shortest turn of the z axis onto the rod. A rod that points down is the same rod upside down.
                let up = if along[2] < 0. { -1. } else { 1. };
                let [x, y, z] = along.map(|v| up * v / length);
                let norm = (2. + 2. * z).sqrt();
                let turn = [(1. + z) / norm, -y / norm, x / norm, 0.];
                (
                    pose(
                        [0, 1, 2].map(|i| f64::midpoint(ends[0][i], ends[1][i])),
                        turned(turn)?,
                    )?,
                    primitive(ColliderShape::Capsule {
                        radius: *radius,
                        half_length: length / 2.,
                    }),
                )
            }
            Self::Grid {
                centre,
                half: [x, y],
                columns,
                heights,
                depth,
            } => {
                let extent = HeightFieldExtent::new(*x, *y, 1., *depth);
                let rows = heights.len().checked_div(*columns).unwrap_or(0);
                let chart = HeightFieldChart::new(rows, *columns, extent, heights.clone());
                (
                    pose(*centre, So3::identity())?,
                    WorldShape::HeightField(Arc::new(chart.map_err(upstream)?)),
                )
            }
        })
    }
}

impl RefereeScene {
    /// Add a horizontal ground plane at height `z_m`. Its material is fixed when added.
    /// For a different friction, start a fresh scene: mixed soles may require explicit
    /// contact pairs whose coefficients a later edit to just the plane would not change.
    pub fn add_ground(&mut self, z_m: f64, friction: f64) -> Result<(), RefereeRefusal> {
        self.add_ground_with_priority(z_m, friction, FLOOR_PRIORITY)
    }

    /// Add a plane with a stated material priority. Equal priorities use the engine's mix rule.
    /// Like [`Self::add_ground`], changing friction requires a fresh scene.
    pub fn add_ground_with_priority(
        &mut self,
        z_m: f64,
        friction: f64,
        priority: i32,
    ) -> Result<(), RefereeRefusal> {
        let shape = FixedShape::Below(z_m);
        self.add_fixed(&[FixedBody { shape, friction }], priority)
    }

    /// The priority with which ground decides the friction under this robot: [`FLOOR_PRIORITY`], or one more than the
    /// highest that the robot's own shapes state.
    #[must_use]
    pub fn ground_priority(&self) -> i32 {
        let world = &self.scene.world;
        let own = (0..world.geom_count())
            .filter_map(|id| world.geom(id).filter(|g| g.link.is_some())?.material)
            .map(|m| m.priority);
        own.max()
            .map_or(FLOOR_PRIORITY, |p| FLOOR_PRIORITY.max(p.saturating_add(1)))
    }

    /// Add fixed bodies, all with this priority. After a refusal the scene may hold some of them: start a fresh one.
    pub fn add_fixed(&mut self, bodies: &[FixedBody], priority: i32) -> Result<(), RefereeRefusal> {
        let mut placed = Vec::with_capacity(bodies.len());
        for body in bodies {
            let (pose, shape) = body.shape.placed()?;
            finite("ground.friction", &[body.friction])?;
            if body.friction < 0.0 {
                return Err(RefereeRefusal::new(
                    RefereeRefusalKind::InvalidParameter {
                        field: "ground.friction",
                    },
                    format!(
                        "ground friction must be non-negative, got {}",
                        body.friction
                    ),
                ));
            }
            placed.push((pose, shape, body.friction));
        }
        let feet = self.feet();
        let mut surfaces: Vec<Surface> = Vec::new();
        let mut pairs = 0;
        for (pose, shape, friction) in placed {
            let known = surfaces.iter().position(|s| s.friction == friction);
            let index = match known {
                Some(index) => index,
                None => {
                    surfaces.push(self.surface(&feet, friction, priority)?);
                    surfaces.len() - 1
                }
            };
            let surface = &surfaces[index];
            pairs += surface.pairs.len();
            if pairs > MOST_PAIRS {
                return Err(RefereeRefusal::new(
                    RefereeRefusalKind::InvalidParameter { field: "ground" },
                    format!(
                        "the robot has {} shapes with contact settings of their own; with {} fixed bodies that takes more than {MOST_PAIRS} contact pairs",
                        surface.pairs.len(),
                        bodies.len()
                    ),
                ));
            }
            let world = &mut self.scene.world;
            let id = world
                .add_geom(
                    WorldGeom::new(None, pose, shape, friction).with_material(surface.material),
                )
                .map_err(upstream)?;
            for (foot, exact) in &surface.pairs {
                world
                    .add_pair_override(id, *foot, *exact)
                    .map_err(upstream)?;
            }
            self.ground_geoms.push(id);
            self.facts.geoms += 1;
        }
        self.note_lost_solimp(&feet, priority);
        Ok(())
    }

    /// Explicit pairs bypass collision masks, so a filtered shape must never get one.
    fn feet(&self) -> Vec<Foot> {
        let world = &self.scene.world;
        let plane = WorldGeom::new(
            None,
            Se3::identity(),
            WorldShape::Primitive(ColliderShape::Plane),
            0.0,
        );
        let mut feet = Vec::new();
        for id in 0..world.geom_count() {
            let Some(g) = world.geom(id) else { continue };
            if !g.enabled
                || g.link.is_none()
                || (g.contype & plane.conaffinity == 0 && plane.contype & g.conaffinity == 0)
            {
                continue;
            }
            let material = g.material.unwrap_or_else(|| {
                ContactMaterial::from_sliding_mu(g.friction_mu)
                    .with_condim(g.condim)
                    .with_margin_m(g.margin_m)
            });
            feet.push(Foot { id, material });
        }
        feet
    }

    /// A priority selects the whole material. Keep the profile's normal solve and retain
    /// spin and roll from the old equal-priority mix for each foot independently.
    fn slide(&self, friction: f64, priority: i32) -> ContactMaterial {
        ContactMaterial::from_sliding_mu(friction)
            .with_priority(priority)
            .with_condim(ContactDim::Slide3)
            .with_solref(SolverRef::Standard {
                timeconst_s: self.profile.contact_timeconst_s,
                dampratio: 1.0,
            })
            .with_solimp(SolverImp::default())
    }

    fn surface(
        &self,
        feet: &[Foot],
        friction: f64,
        priority: i32,
    ) -> Result<Surface, RefereeRefusal> {
        let policy = self.scene.world.config().contact_mix_policy();
        let slide = self.slide(friction, priority);
        let mix = |foot: &ContactMaterial, ground: &ContactMaterial| {
            combine_contact_materials_with_policy(foot, ground, None, policy).map_err(upstream)
        };
        let mut material = slide;
        let mut wanted = Vec::with_capacity(feet.len());
        for foot in feet {
            let mut pair = mix(&foot.material, &slide)?;
            if foot.material.priority < priority {
                let old = mix(&foot.material, &slide.with_priority(0))?;
                pair.condim = old.condim;
                if matches!(old.condim, ContactDim::Spin4 | ContactDim::Roll6) {
                    pair.friction[2..].copy_from_slice(&old.friction[2..]);
                }
                pair.adhesion_n = old.adhesion_n;
            }
            if pair.condim as usize > material.condim as usize {
                material.condim = pair.condim;
                material.friction[2..].copy_from_slice(&pair.friction[2..]);
            }
            wanted.push(pair);
        }
        let mut pairs = Vec::new();
        for (foot, pair) in feet.iter().zip(wanted) {
            // Homogeneous feet use the ground directly. Don't transfer a six-dimensional
            // foot's drag to a three-dimensional foot or a different six-dimensional foot.
            if mix(&foot.material, &material)? != pair {
                let exact = ContactPairOverride {
                    condim: pair.condim,
                    friction: pair.friction,
                    solref: pair.solref,
                    solref_friction: pair.solref_friction,
                    solimp: pair.solimp,
                    margin_m: pair.margin_m,
                    gap_m: pair.gap_m,
                    adhesion_n: pair.adhesion_n,
                };
                pairs.push((foot.id, exact));
            }
        }
        Ok(Surface {
            friction,
            material,
            pairs,
        })
    }

    fn note_lost_solimp(&mut self, feet: &[Foot], priority: i32) {
        let kept = SolverImp::default();
        let names: BTreeMap<_, _> = self
            .scene
            .geom_id_by_name
            .iter()
            .map(|(name, id)| (*id, name))
            .collect();
        let values = |imp: SolverImp| {
            format!(
                "{} {} {} {} {}",
                imp.dmin, imp.dmax, imp.width_m, imp.midpoint, imp.power
            )
        };
        for foot in feet {
            let (shape, imp) = (foot.id, foot.material.solimp);
            if foot.material.priority >= priority || imp == kept {
                continue;
            }
            let item = names
                .get(&shape)
                .map_or_else(|| format!("geom[{shape}]"), |s| s.to_string());
            self.notes.push(ImportNote {
                kind: "floor-solimp",
                item,
                detail: format!(
                    "floor priority {priority} replaces geom[{shape}] solimp [{}] with [{}] at floor contacts",
                    values(imp),
                    values(kept)
                ),
            });
        }
    }

    /// How far everything that moves reaches in a direction of world axes, in its present pose. `None` if nothing that
    /// moves has a shape.
    pub fn reach_m(&mut self, direction: [f64; 3]) -> Result<Option<f64>, RefereeRefusal> {
        let [dx, dy, dz] = direction;
        let mut most: Option<f64> = None;
        for id in 0..self.scene.world.geom_count() {
            let Some(geom) = self.scene.world.geom(id).filter(|g| g.link.is_some()) else {
                continue;
            };
            let shape = geom.shape.clone();
            let pose = self.scene.world.geom_pose(id).map_err(upstream)?;
            let local = pose
                .inverse()
                .and_then(|p| p.transform_vector(Vec3::new(dx, dy, dz)))
                .map_err(upstream)?;
            let local = [local.x, local.y, local.z];
            let point = match &shape {
                WorldShape::Primitive(s) => s.support_local(local),
                WorldShape::Hull(h) => Some(h.brute_force_support(local).1),
                _ => None,
            };
            let Some([x, y, z]) = point else {
                return Err(RefereeRefusal::new(
                    RefereeRefusalKind::InvalidParameter { field: "scene" },
                    format!(
                        "shape {id} is neither a solid primitive nor a convex hull, so how far it reaches is unknown"
                    ),
                ));
            };
            let p = pose.transform_point(Vec3::new(x, y, z)).map_err(upstream)?;
            let far = dx * p.x + dy * p.y + dz * p.z;
            most = Some(most.map_or(far, |m| m.max(far)));
        }
        Ok(most)
    }

    /// Height of the lowest point of everything that moves, in its present pose. `None` if nothing
    /// that moves has a shape.
    pub fn lowest_point_m(&mut self) -> Result<Option<f64>, RefereeRefusal> {
        // Taken from zero, a depth of zero gives a height of plain zero, without a sign.
        Ok(self.reach_m([0.0, 0.0, -1.0])?.map(|depth| 0.0 - depth))
    }
}
