//! Read-only observations for the offline contact replay (RC2-27).
//! All shape dimensions and transformations come from the loaded solver model.

use super::{ColliderShape, JointKind, RefereeRefusal, RefereeScene, Se3, WorldShape, upstream};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub xyz: [f64; 3],
    pub wxyz: [f64; 4],
}

fn pose(value: &Se3) -> Pose {
    let p = value.translation();
    let q = *value.rotation().as_quat();
    Pose {
        xyz: [p.x, p.y, p.z],
        wxyz: [q.w, q.x, q.y, q.z],
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Geometry {
    Plane,
    Sphere(f64),
    Box([f64; 3]),
    Capsule {
        radius: f64,
        half_length: f64,
    },
    Cylinder {
        radius: f64,
        half_length: f64,
    },
    Ellipsoid([f64; 3]),
    Hull {
        vertices: Vec<[f64; 3]>,
        triangles: Vec<[u32; 3]>,
    },
    HeightField {
        rows: usize,
        cols: usize,
        points: Vec<[f64; 3]>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct SceneShape {
    /// Index in the exact same order as SceneFacts.link_names. None is fixed.
    pub link: Option<usize>,
    pub local: Pose,
    pub friction: [f64; 2],
    pub geometry: Geometry,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct JointReadings {
    /// Minimum signed distance to a stated joint limit, by unit.
    pub travel_m: Option<f64>,
    pub angle_rad: Option<f64>,
    /// Peak absolute applied generalized effort, by unit.
    pub torque_nm: Option<f64>,
    pub force_n: Option<f64>,
    pub limit_active: bool,
}

impl RefereeScene {
    /// Body-to-body edges for articulated links with no collision shape of their own.
    #[must_use]
    pub fn replay_parents(&self) -> Vec<Option<usize>> {
        self.scene
            .world
            .model()
            .links()
            .iter()
            .map(|link| link.parent())
            .collect()
    }

    /// Export exactly the shapes used in contact detection. Never replace
    /// unsupported geometries with proxy bounding boxes.
    pub fn replay_shapes(&self) -> Result<Vec<SceneShape>, RefereeRefusal> {
        const MAX_MESH_ITEMS: usize = 300_000;
        let world = &self.scene.world;
        let mut remaining = MAX_MESH_ITEMS;
        let mut shapes = Vec::with_capacity(world.geom_count());
        for id in 0..world.geom_count() {
            let g = world
                .geom(id)
                .ok_or_else(|| upstream("missing replay geometry"))?;
            if g.mocap_body.is_some() {
                return Err(upstream("kinematic mocap is not a fixed replay shape"));
            }
            let geometry = match &g.shape {
                WorldShape::Primitive(s) | WorldShape::PrimitiveSdf(s) => match *s {
                    ColliderShape::Plane => Geometry::Plane,
                    ColliderShape::Sphere { radius } => Geometry::Sphere(radius),
                    ColliderShape::Box { half_extents } => Geometry::Box(half_extents),
                    ColliderShape::Ellipsoid { radii } => Geometry::Ellipsoid(radii),
                    ColliderShape::Cylinder {
                        radius,
                        half_length,
                    } => Geometry::Cylinder {
                        radius,
                        half_length,
                    },
                    ColliderShape::Capsule {
                        radius,
                        half_length,
                    } => Geometry::Capsule {
                        radius,
                        half_length,
                    },
                },
                WorldShape::Hull(h) => {
                    remaining = remaining
                        .checked_sub(h.vertices().len())
                        .and_then(|n| n.checked_sub(h.triangles().len()))
                        .ok_or_else(|| upstream("replay hull exceeds the packet budget"))?;
                    Geometry::Hull {
                        vertices: h.vertices().to_vec(),
                        triangles: h.triangles().to_vec(),
                    }
                }
                WorldShape::HeightField(h) => {
                    let (rows, cols) = (h.nrow(), h.ncol());
                    let size = rows.saturating_mul(cols);
                    remaining = remaining
                        .checked_sub(size)
                        .ok_or_else(|| upstream("replay height field exceeds the packet budget"))?;
                    let mut points = Vec::with_capacity(size);
                    for row in 0..rows {
                        for col in 0..cols {
                            let missing = || upstream("height field sample missing");
                            points.push([
                                h.grid_x(col).ok_or_else(missing)?,
                                h.grid_y(row).ok_or_else(missing)?,
                                h.elevation_at_grid(row, col).ok_or_else(missing)?,
                            ]);
                        }
                    }
                    Geometry::HeightField { rows, cols, points }
                }
                _ => return Err(upstream(format!("unsupported replay shape at geom {id}"))),
            };
            let mu = world
                .geom_friction(id)
                .ok_or_else(|| upstream("material missing"))?;
            shapes.push(SceneShape {
                link: g.link,
                local: pose(&g.local_pose),
                friction: [mu[0], mu[1]],
                geometry,
            });
        }
        Ok(shapes)
    }

    /// One forward-kinematics pass fills the reusable buffer in link order.
    /// Each world transform is [x, y, z, qw, qx, qy, qz], in metres and a
    /// scalar-first unit quaternion. This includes the floating base transform.
    pub fn replay_poses(&mut self, out: &mut Vec<[f64; 7]>) -> Result<(), RefereeRefusal> {
        out.resize(self.facts.link_names.len(), [0.; 7]);
        self.scene
            .world
            .write_link_poses_flat_into(out.as_flattened_mut())
            .map_err(upstream)
    }

    /// Read measured efforts and limits. A missing channel remains absent.
    #[must_use]
    pub fn replay_joints(&self) -> JointReadings {
        let world = &self.scene.world;
        let model = world.model();
        let mut out = JointReadings {
            limit_active: world.last_joint_limit_forces().iter().any(|&v| v != 0.),
            ..JointReadings::default()
        };
        for (id, link) in model.links().iter().enumerate() {
            let joint = link.joint();
            if !joint.is_scalar() {
                continue;
            }
            let (margin, load) = if joint.kind() == JointKind::Prismatic {
                (&mut out.travel_m, &mut out.force_n)
            } else {
                (&mut out.angle_rad, &mut out.torque_nm)
            };
            if let (Some(range), Some(adr)) = (joint.limits(), model.qpos_adr(id)) {
                let q = world.qpos()[adr];
                let gap = (range.upper() - q).min(q - range.lower());
                if gap.is_finite() {
                    *margin = Some(margin.map_or(gap, |old| old.min(gap)));
                }
            }
            if let Some(&effort) = model
                .dof_adr(id)
                .and_then(|adr| world.last_qfrc_actuator().get(adr))
            {
                *load = Some(load.map_or(effort.abs(), |old| old.max(effort.abs())));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::referee::scene::{SceneOptions, SceneRobot};

    #[test]
    fn poses_and_shapes_follow_the_solved_body_order() {
        let (file, _) = SceneRobot::Quadruped12.file();
        let mut scene = RefereeScene::from_mjcf(file, &SceneOptions::default()).expect("robot");
        let before = scene.state_digest();
        let mut poses = Vec::new();
        scene.replay_poses(&mut poses).expect("all world poses");
        assert_eq!(scene.replay_parents().len(), poses.len());
        assert_eq!(scene.replay_parents()[0], None);
        assert_eq!(poses.len(), scene.facts().link_names.len());
        for (name, actual) in scene.facts().link_names.clone().iter().zip(poses.iter()) {
            let reference = scene.link_motion(name).expect("named world motion");
            assert_eq!(actual[..3], reference.position_m);
            assert_eq!(actual[3..], reference.quat_wxyz);
        }
        let shapes = scene.replay_shapes().expect("collision shapes");
        assert_eq!(shapes.len(), scene.facts().geoms as usize);
        assert!(shapes.iter().any(|s| s.link.is_none()));
        assert!(shapes.iter().any(|s| s.link.is_some()));
        assert!(
            shapes
                .iter()
                .filter_map(|s| s.link)
                .all(|i| i < poses.len())
        );
        assert_eq!(before, scene.state_digest());
    }
}
