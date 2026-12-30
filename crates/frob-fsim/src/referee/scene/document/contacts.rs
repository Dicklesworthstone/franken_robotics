//! Contact guesses use the engine's actual start transforms, including a
//! home keyframe when requested by the caller. Classify only the bottom 5 mm.
use super::super::{ColliderShape, JointKind, Vec3, WorldShape};
use super::{RefereeScene, Source};
use crate::model::{Contact, Geometry, Point, add};
use fs_io::mjcf::MjcfActuatorTarget;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone)]
pub struct Inspection {
    pub geometry: Geometry,
    pub links: BTreeSet<String>,
    pub contacts: BTreeMap<String, Contact>,
    pub loss: Vec<String>,
}

fn point(v: Vec3) -> Point {
    [v.x, v.y, v.z]
}

fn support(shape: &WorldShape, pose: fs_ga::Se3, axis: usize, sign: f64) -> Result<f64, String> {
    let mut u = [0.; 3];
    u[axis] = sign;
    Ok(farthest(shape, pose, u)?[axis])
}

/// The point of a shape in this pose that lies farthest along `u`.
pub fn farthest(shape: &WorldShape, pose: fs_ga::Se3, u: Point) -> Result<Point, String> {
    let dir = pose
        .inverse()
        .and_then(|p| p.transform_vector(Vec3::new(u[0], u[1], u[2])))
        .map_err(|e| format!("{e:?}"))?;
    let direction = point(dir);
    let project = |[x, y, z]: &Point| x * dir.x + y * dir.y + z * dir.z;
    let [x, y, z] = match shape {
        WorldShape::Primitive(s) | WorldShape::PrimitiveSdf(s) => s.support_local(direction),
        WorldShape::Hull(h) => Some(h.brute_force_support(point(dir)).1),
        WorldShape::HeightField(h) => {
            // The support is a grid vertex or a corner of the bottom slab.
            // Admitting the bounds here leaves actual contact pair support
            // to the referee, which reports narrow-phase failures by step.
            let a = h.local_aabb();
            let mut best = [
                if dir.x >= 0. { a.max.x } else { a.min.x },
                if dir.y >= 0. { a.max.y } else { a.min.y },
                a.min.z,
            ];
            if dir.z > 0. {
                for row in 0..h.nrow() {
                    for col in 0..h.ncol() {
                        let v = h.grid_point(row, col).ok_or("missing terrain vertex")?;
                        let next = [v.x, v.y, v.z];
                        if project(&next) > project(&best) {
                            best = next;
                        }
                    }
                }
            }
            Some(best)
        }
        WorldShape::TriangleMesh(m) => m
            .vertices()
            .iter()
            .max_by(|a, b| project(a).total_cmp(&project(b)))
            .copied(),
        _ => None,
    }
    .ok_or("unsupported moving shape in the start pose")?;
    let w = pose
        .transform_point(Vec3::new(x, y, z))
        .map_err(|e| format!("{e:?}"))?;
    Ok(point(w))
}

fn ancestor(
    mut i: usize,
    parents: &[Option<usize>],
    mut accepts: impl FnMut(usize) -> bool,
) -> bool {
    while let Some(p) = parents[i] {
        if accepts(p) {
            return true;
        }
        i = p;
    }
    false
}

impl Source {
    pub fn inspect(&self, scene: &mut RefereeScene) -> Result<Inspection, String> {
        let mut loss = self.fixed.clone();
        loss.extend(
            scene
                .import_notes()
                .iter()
                // These describe the selected solver for this run. They
                // remain in the scene's notes for sim.run to report.
                .filter(|n| !matches!(n.kind, "cone-override" | "profile-override"))
                .map(|n| format!("{} {}: {}", n.kind, n.item, n.detail)),
        );
        let mut geometry = Geometry {
            mass_kg: scene.facts().mass_kg,
            ..Geometry::default()
        };
        let names = scene.facts().link_names.clone();
        let engine = &mut scene.scene;
        let mut driven = BTreeSet::new();
        if let Some(effort) = &scene.urdf_effort {
            driven.extend(effort.keys().copied());
        }
        for actuator in &engine.actuator_specs {
            match &actuator.target {
                MjcfActuatorTarget::Joint(j) | MjcfActuatorTarget::JointInParent(j) => {
                    if let Some(&link) = engine.joint_link_by_name.get(j) {
                        driven.insert(link);
                    }
                }
                MjcfActuatorTarget::Body(name) => {
                    if let Some(&link) = engine.link_index_by_name.get(name) {
                        driven.insert(link);
                    }
                }
                _ => loss.push(format!(
                    "indirect actuator {:?} has no single drive joint",
                    actuator.name
                )),
            }
        }
        let mut parents = Vec::new();
        for i in 0..names.len() {
            let link = &engine.world.model().links()[i];
            parents.push(link.parent());
            let body = link.inertia();
            let (pose, _, _) = engine
                .world
                .body_pose_and_twist(i)
                .map_err(|e| e.to_string())?;
            let center = pose
                .transform_point(body.center_of_mass())
                .map_err(|e| format!("{e:?}"))?;
            geometry.com = add(geometry.com, point(center).map(|x| x * body.mass()));
        }
        if !geometry.mass_kg.is_finite() || geometry.mass_kg <= 0. {
            return Err("robot has no positive moving mass".into());
        }
        geometry.com = geometry.com.map(|x| x / geometry.mass_kg);
        let mut candidates = Vec::new();
        let mut lowest = f64::INFINITY;
        for id in 0..engine.world.geom_count() {
            let Some(g) = engine.world.geom(id) else {
                continue;
            };
            let Some(link) = g.link else { continue };
            let belt = !g.surface_vel.is_zero();
            let round = matches!(
                g.shape,
                WorldShape::Primitive(
                    ColliderShape::Sphere { .. }
                        | ColliderShape::Capsule { .. }
                        | ColliderShape::Cylinder { .. }
                ) | WorldShape::PrimitiveSdf(
                    ColliderShape::Sphere { .. }
                        | ColliderShape::Capsule { .. }
                        | ColliderShape::Cylinder { .. }
                )
            );
            let joint = engine.world.model().links()[link].joint();
            let screw = joint.motion_subspace();
            let motion = screw.linear + screw.angular.cross(g.local_pose.translation());
            let wheel = round
                && matches!(joint.kind(), JointKind::Revolute)
                && point(motion).iter().all(|x| x.abs() <= 1e-6);
            let shape = g.shape.clone();
            let pose = engine.world.geom_pose(id).map_err(|e| e.to_string())?;
            let mut a = [0.; 3];
            let mut b = [0.; 3];
            for j in 0..3 {
                a[j] = support(&shape, pose, j, -1.)?;
                b[j] = support(&shape, pose, j, 1.)?;
            }
            lowest = lowest.min(a[2]);
            geometry.bounds.push((names[link].clone(), a, b));
            let center = pose.translation();
            candidates.push((link, a[2], [center.x, center.y], belt, wheel));
        }
        let mut roles = BTreeMap::new();
        for (i, z, xy, belt, wheel) in candidates {
            if z > lowest + 0.005 {
                continue;
            }
            geometry.footprint.push(xy);
            let below_drive = ancestor(i, &parents, |p| driven.contains(&p));
            let role = if belt {
                Contact::Belt
            } else if wheel {
                if below_drive {
                    Contact::NotCovered
                } else if driven.contains(&i) {
                    Contact::Wheel
                } else {
                    continue;
                }
            } else if driven.contains(&i) || below_drive {
                Contact::Foot
            } else {
                continue;
            };
            // Prefer explicit belts and unsupported steering over a sole on
            // the same link. This must not depend on declaration order.
            let rank = |r: Contact| match r {
                Contact::Belt => 3,
                Contact::NotCovered => 2,
                Contact::Wheel => 1,
                Contact::Foot => 0,
            };
            let slot = roles.entry(i).or_insert(role);
            if rank(*slot) < rank(role) {
                *slot = role;
            }
        }
        let contacts = roles
            .iter()
            .filter_map(|(&i, &role)| {
                if role == Contact::Foot
                    && ancestor(i, &parents, |p| roles.get(&p) == Some(&Contact::Foot))
                {
                    return None;
                }
                Some((names[i].clone(), role))
            })
            .collect();
        loss.push("driven contacts guessed from shapes within 5 mm of the lowest point".into());
        loss.sort();
        loss.dedup();
        Ok(Inspection {
            geometry,
            links: names.into_iter().collect(),
            contacts,
            loss,
        })
    }
}
