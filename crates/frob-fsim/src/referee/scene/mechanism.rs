//! A robot from an MJCF or URDF file as a [`Mechanism`], for the check before simulation (RC2-13).
//!
//! The engine itself says where the robot touches the floor and where it touches itself: the robot is set on a
//! plane in its start pose for one step that is too short to move it.
use super::document::farthest;
use super::{ColliderShape, JointKind, Rational, RefereeScene, Vec3, WorldShape};
use crate::mechanism::{Effort, FLOOR_BAND_M, Link, Mechanism, Motion, Support};
use crate::model::{Point, sub};
use fs_io::mjcf::{MjcfActuator, MjcfActuatorKind, MjcfActuatorTarget};
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::{PI, TAU};

/// Links that reach this deep into each other are in the same place.
const OVERLAP_M: f64 = 0.0005;
/// A shape is a wheel if its least reach from the axle is at least this part of its largest: a mesh with ten corners
/// still rolls.
const ROUND: f64 = 0.95;
/// Directions in which the reach is taken.
const AROUND: usize = 24;
/// Corners of the polygon that stands for the rim of a cylinder on its end. The circle touches the middle of each side,
/// where a robot tips first, and no corner is more than 2 % outside of it.
const RIM: usize = 16;
/// A hinge that leans by less than this (rad) turns what it carries on the spot.
const UPRIGHT: f64 = 1e-3;
/// A joint this close to the end of its range (rad or m) rests against its stop.
const AT_STOP: f64 = 1e-3;

fn point(v: Vec3) -> Point {
    [v.x, v.y, v.z]
}

fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The part of `v` across the unit vector `axis`.
fn across(v: Point, axis: Point) -> Point {
    sub(v, axis.map(|x| x * dot(v, axis)))
}

/// Two unit vectors across a unit vector.
fn beside(axis: Point) -> [Point; 2] {
    let least = (0..3).min_by(|&i, &j| axis[i].abs().total_cmp(&axis[j].abs()));
    let mut u = [0.; 3];
    u[least.unwrap_or(0)] = 1.;
    let u = across(u, axis);
    let long = dot(u, u).sqrt();
    let u = u.map(|x| x / long);
    [u, point(vector(axis).cross(vector(u)))]
}

fn vector([x, y, z]: Point) -> Vec3 {
    Vec3::new(x, y, z)
}

/// Where a wheel meets the floor: straight below its axle, once for each place along it that touches, and its radius there.
///
/// An engine also names the corners of a flat side, before and behind the axle, and the rim that a tilted wheel holds a little
/// above the floor. In each place across the wheel its lowest corner counts, and the whole wheel has its smallest radius.
fn below_the_axle(
    (axis, hub, ball): (Point, Point, bool),
    touching: &[Point],
) -> (Vec<Point>, f64) {
    if ball {
        let low = touching.iter().map(|p| p[2]).fold(f64::INFINITY, f64::min);
        return (vec![[hub[0], hub[1], low]], hub[2] - low);
    }
    let down = across([0., 0., -1.], axis);
    let steep = dot(down, down).sqrt();
    let place = |at: Point| dot(axis, sub(at, hub));
    let reach = |along: f64| {
        let here = touching
            .iter()
            .filter(|p| (place(**p) - along).abs() < 1e-3);
        here.map(|p| (hub[2] + axis[2] * along - p[2]) / steep)
            .fold(0., f64::max)
    };
    let mut radius = f64::INFINITY;
    let below = |&at: &Point| -> Point {
        let along = place(at);
        let far = reach(along);
        radius = radius.min(far);
        std::array::from_fn(|i| hub[i] + axis[i] * along + down[i] / steep * far)
    };
    let points = touching.iter().map(below).collect();
    (points, radius)
}

/// The ends of a range as sizes, backwards and forwards. A range that begins above zero gives nothing backwards.
fn sizes([low, high]: [f64; 2]) -> [f64; 2] {
    [(-low).max(0.), high.max(0.)]
}

fn least(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0].min(b[0]), a[1].min(b[1])]
}

/// The largest efforts of one actuator at its joint, backwards and forwards. `None` if its entry states none.
fn at_most(a: &MjcfActuator) -> Option<[f64; 2]> {
    let gear = a.gear[0];
    let at_joint = |range: [f64; 2]| {
        let [back, forth] = sizes(range).map(|x| x * gear.abs());
        if gear < 0. {
            [forth, back]
        } else {
            [back, forth]
        }
    };
    let force = a.force_range.filter(|_| a.force_limited).map(at_joint);
    // A `motor` turns its control into force one to one.
    let control = a
        .ctrl_range
        .filter(|_| a.ctrl_limited && a.kind == MjcfActuatorKind::Motor)
        .map(at_joint);
    match (force, control) {
        (Some(f), Some(c)) => Some(least(f, c)),
        (f, c) => f.or(c),
    }
}

impl RefereeScene {
    /// The robot of this scene in its present pose. The scene must hold the robot alone, without a world.
    ///
    /// # Errors
    /// Names the first thing of the file that a tree of links with one drive per joint cannot stand for.
    pub fn mechanism(mut self) -> Result<Mechanism, String> {
        if self.has_fixed_shapes() {
            return Err("the scene holds a world beside the robot".into());
        }
        let world = &self.scene.world;
        if world.equality_count() > 0 {
            return Err("equality constraints close a loop of links".into());
        }
        if world.tendon_count() > 0 {
            return Err("tendons couple several joints".into());
        }
        let dry_friction = world.config().enable_joint_frictionloss;
        let drives = self.drives()?;
        let mut links: Vec<Link> = Vec::new();
        let mut last = Vec::new(); // the index in `links` that carries the mass of an engine link
        for i in 0..self.facts.link_names.len() {
            let (pose, _, _) = self
                .scene
                .world
                .body_pose_and_twist(i)
                .map_err(|e| e.to_string())?;
            let link = &self.scene.world.model().links()[i];
            let (parent, body, joint) = (link.parent(), link.inertia(), link.joint());
            let name = self.facts.link_names[i].clone();
            let spring = joint.dynamics();
            if spring.stiffness() != 0. || spring.stiffness_poly() != [0.; 2] {
                return Err(format!("the joint of `{name}` has a spring"));
            }
            let place = |v: Vec3| {
                pose.transform_point(v)
                    .map(point)
                    .map_err(|e| format!("{e:?}"))
            };
            let turn = |v: Vec3| {
                pose.transform_vector(v)
                    .map(point)
                    .map_err(|e| format!("{e:?}"))
            };
            let friction = if dry_friction {
                spring.frictionloss()
            } else {
                0.
            };
            let (damping, rotor) = (spring.damping(), spring.effective_armature());
            let model = self.scene.world.model();
            let stops = joint
                .limits()
                .filter(|_| joint.is_scalar())
                .zip(model.qpos_adr(i).map(|at| self.scene.world.qpos()[at]))
                .map_or([false; 2], |(range, q)| {
                    [q - range.lower() <= AT_STOP, range.upper() - q <= AT_STOP]
                });
            let screw = joint.motion_subspace();
            let mut parent = parent.map(|p: usize| last[p]);
            let motion = match joint.kind() {
                JointKind::Free => Motion::Free,
                JointKind::Fixed if parent.is_none() => {
                    return Err(format!(
                        "`{name}` is fixed to the world, so the robot does not stand on a floor"
                    ));
                }
                JointKind::Fixed => Motion::Rigid,
                JointKind::Prismatic => Motion::Slide {
                    axis: turn(screw.linear)?,
                },
                JointKind::Revolute => {
                    // The point of the axis nearest to the link's origin.
                    let nearest = screw.angular.cross(screw.linear);
                    let square = dot(point(screw.angular), point(screw.angular));
                    let near =
                        Vec3::new(nearest.x / square, nearest.y / square, nearest.z / square);
                    Motion::Turn {
                        axis: turn(screw.angular)?,
                        at: place(near)?,
                    }
                }
                JointKind::Ball => {
                    // Three hinges through one point, of which the last carries the body.
                    let at = place(Vec3::new(0., 0., 0.))?;
                    for axis in [[1., 0., 0.], [0., 1., 0.]] {
                        links.push(Link {
                            name: name.clone(),
                            parent,
                            mass_kg: 0.,
                            center: at,
                            inertia: [0.; 6],
                            motion: Motion::Turn { axis, at },
                            effort: drives[i].0,
                            speed: drives[i].1,
                            friction,
                            damping,
                            rotor,
                            stops,
                        });
                        parent = Some(links.len() - 1);
                    }
                    Motion::Turn {
                        axis: [0., 0., 1.],
                        at,
                    }
                }
                JointKind::Helical => return Err(format!("the joint of `{name}` is a screw")),
            };
            let m = body.inertia_com().m;
            // R I R' by its columns: R applied to the rows of I R'.
            let half = [0, 1, 2].map(|row| Vec3::new(m[3 * row], m[3 * row + 1], m[3 * row + 2]));
            let mut rows = [[0.; 3]; 3];
            for (r, h) in rows.iter_mut().zip(half) {
                *r = turn(h)?;
            }
            let mut full = [[0.; 3]; 3];
            for (j, column) in full.iter_mut().enumerate() {
                *column = turn(Vec3::new(rows[0][j], rows[1][j], rows[2][j]))?;
            }
            links.push(Link {
                name,
                parent,
                mass_kg: body.mass(),
                center: place(body.center_of_mass())?,
                inertia: [
                    full[0][0], full[1][1], full[2][2], full[0][1], full[0][2], full[1][2],
                ],
                motion,
                effort: drives[i].0,
                speed: drives[i].1,
                friction,
                damping,
                rotor,
                stops,
            });
            last.push(links.len() - 1);
        }
        let mut found = Mechanism {
            links,
            supports: Vec::new(),
            overlaps: Vec::new(),
        };
        self.touch(&last, &mut found)?;
        Ok(found)
    }

    /// What drives each link's joint: the largest effort and speed, where the file states them.
    pub(super) fn drives(&self) -> Result<Vec<(Effort, Option<f64>)>, String> {
        let world = &self.scene.world;
        let mut out: Vec<(Effort, Option<f64>)> =
            vec![(Effort::Passive, None); self.facts.link_names.len()];
        if let Some(efforts) = &self.urdf_effort {
            for (&link, &most) in efforts {
                out[link] = (Effort::Limit(most), self.urdf_speed.get(&link).copied());
            }
        }
        for a in &self.scene.actuator_specs {
            if matches!(
                a.kind,
                MjcfActuatorKind::Damper | MjcfActuatorKind::Adhesion
            ) {
                continue; // neither moves a joint
            }
            let (MjcfActuatorTarget::Joint(name) | MjcfActuatorTarget::JointInParent(name)) =
                &a.target
            else {
                return Err(format!(
                    "the actuator {:?} does not drive one joint",
                    a.name
                ));
            };
            let Some(&link) = self.scene.joint_link_by_name.get(name) else {
                return Err(format!(
                    "the actuator {:?} drives the unknown joint `{name}`",
                    a.name
                ));
            };
            // Several actuators on one joint add up. One without a limit leaves the joint without one.
            let so_far = match out[link].0 {
                Effort::Passive => Some([0.; 2]),
                driven => driven.most(),
            };
            out[link].0 = match (so_far, at_most(a)) {
                (Some(sum), Some(f)) => Effort::up_to([sum[0] + f[0], sum[1] + f[1]]),
                _ => Effort::NotStated,
            };
        }
        for (link, (effort, _)) in out.iter_mut().enumerate() {
            if let Some(range) = world.joint_actuator_frc_range(link) {
                let most = sizes(range);
                *effort = match (*effort, effort.most()) {
                    (Effort::Passive, _) => Effort::Passive,
                    (_, Some(f)) => Effort::up_to(least(f, most)),
                    (_, None) => Effort::up_to(most),
                };
            }
        }
        if let Some(motors) = &self.motors {
            for (link, effort) in motors.limits() {
                out[link].0 = effort;
            }
        }
        Ok(out)
    }

    /// Sets the robot on a floor and reads what touches what.
    fn touch(&mut self, last: &[usize], found: &mut Mechanism) -> Result<(), String> {
        let Some(lowest) = self.lowest_point_m().map_err(|e| e.to_string())? else {
            return Ok(()); // no shapes at all: the check reports that nothing supports it
        };
        // What the engine's contacts leave open about each shape of the robot.
        let mut wheels = BTreeSet::new();
        let mut rings: Vec<(usize, Vec<Point>)> = Vec::new();
        for id in 0..self.scene.world.geom_count() {
            let Some(link) = self.scene.world.geom(id).and_then(|g| g.link) else {
                continue;
            };
            let kind = self.scene.world.model().links()[link].joint().kind();
            if self.rolls(id, last[link], kind, found)? {
                wheels.insert(id);
            }
            if let Some(ring) = self.end_on_the_floor(id, lowest)? {
                rings.push((id, ring));
            }
        }
        self.add_ground(lowest + FLOOR_BAND_M, 1.)
            .map_err(|e| e.to_string())?;
        let still = vec![0.; self.facts.controls.len()];
        let glance = Rational::new(1, 1_000_000).ok_or("a microsecond is no step")?;
        self.step(&still, glance).map_err(|e| e.to_string())?;
        let mut on_end = BTreeSet::new();
        let mut rolling: BTreeMap<usize, (usize, Vec<Point>)> = BTreeMap::new();
        for c in self.scene.world.last_contacts() {
            let link = |i: Option<usize>| i.map(|i| last[i]);
            match (link(c.link_a), link(c.link_b)) {
                (Some(a), Some(b)) => {
                    let pair = (a.min(b), a.max(b));
                    if c.distance_m < -OVERLAP_M && !found.overlaps.contains(&pair) {
                        found.overlaps.push(pair);
                    }
                }
                (Some(i), None) | (None, Some(i)) => {
                    let shape = if c.link_a.is_some() {
                        c.geom_a
                    } else {
                        c.geom_b
                    };
                    // The engine reports three points of a round end, and the robot stands on all of its rim.
                    if let Some((id, ring)) = rings.iter().find(|(id, _)| Some(*id) == shape) {
                        if on_end.insert(*id) {
                            found.supports.extend(ring.iter().map(|&at| Support {
                                link: i,
                                at,
                                normal: [0., 0., 1.],
                                wheel_radius_m: None,
                            }));
                        }
                        continue;
                    }
                    let [x, y, z] = c.position;
                    if let Some(id) = shape.filter(|id| wheels.contains(id)) {
                        let (_, touching) = rolling.entry(id).or_insert((i, Vec::new()));
                        // The engine puts a contact in the middle of the overlap.
                        touching.push([x, y, z + c.distance_m / 2.]);
                        continue;
                    }
                    found.supports.push(Support {
                        link: i,
                        at: [x, y, lowest],
                        normal: [0., 0., 1.],
                        wheel_radius_m: None,
                    });
                }
                (None, None) => {}
            }
        }
        for (link, touching) in rolling.into_values() {
            let turns = turns(&found.links, link).ok_or("a wheel turns about no axle")?;
            let (points, radius) = below_the_axle(turns, &touching);
            found.supports.extend(points.into_iter().map(|at| Support {
                link,
                at,
                normal: [0., 0., 1.],
                wheel_radius_m: Some(radius),
            }));
        }
        // The engine may report a corner once for each shape that shares it.
        let near = |a: &Support, b: &Support| {
            a.link == b.link && dot(sub(a.at, b.at), sub(a.at, b.at)).sqrt() < 1e-6
        };
        let all = std::mem::take(&mut found.supports);
        for s in all {
            if !found.supports.iter().any(|o| near(o, &s)) {
                found.supports.push(s);
            }
        }
        Ok(())
    }

    /// Whether a shape is round about the joint that turns it, and so rolls.
    fn rolls(
        &mut self,
        id: usize,
        link: usize,
        kind: JointKind,
        found: &Mechanism,
    ) -> Result<bool, String> {
        let Motion::Turn { axis, at: hub } = found.links[link].motion else {
            return Ok(false);
        };
        let pose = self.scene.world.geom_pose(id).map_err(|e| e.to_string())?;
        let Some(shape) = self.scene.world.geom(id).map(|g| g.shape.clone()) else {
            return Ok(false);
        };
        // A ball rolls about every axis through its middle.
        let about: Vec<Point> = if kind == JointKind::Ball {
            vec![[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]]
        } else {
            let lean = across([0., 0., 1.], axis);
            if dot(lean, lean) < UPRIGHT * UPRIGHT {
                return Ok(false);
            }
            vec![axis]
        };
        for axis in about {
            let [u, v] = beside(axis);
            let (mut near, mut far) = (f64::INFINITY, 0f64);
            for k in 0..AROUND {
                let (s, c) = (k as f64 * TAU / AROUND as f64).sin_cos();
                let way = std::array::from_fn(|i| c * u[i] + s * v[i]);
                let Ok(point) = farthest(&shape, pose, way) else {
                    return Ok(false); // a kind of shape whose outline the engine does not give
                };
                let reach = dot(sub(point, hub), way);
                (near, far) = (near.min(reach), far.max(reach));
            }
            if near < ROUND * far {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Corners around the rim of a cylinder that stands on its end on the floor.
    fn end_on_the_floor(&mut self, id: usize, lowest: f64) -> Result<Option<Vec<Point>>, String> {
        let shape = self.scene.world.geom(id).map(|g| g.shape.clone());
        let Some(
            WorldShape::Primitive(ColliderShape::Cylinder {
                radius,
                half_length,
            })
            | WorldShape::PrimitiveSdf(ColliderShape::Cylinder {
                radius,
                half_length,
            }),
        ) = shape
        else {
            return Ok(None);
        };
        let pose = self.scene.world.geom_pose(id).map_err(|e| e.to_string())?;
        let radius = radius / (PI / RIM as f64).cos();
        for end in [-half_length, half_length] {
            let rim = (0..RIM)
                .map(|k| {
                    let (s, c) = (k as f64 * TAU / RIM as f64).sin_cos();
                    let at = Vec3::new(radius * c, radius * s, end);
                    pose.transform_point(at).map(point)
                })
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| format!("{e:?}"))?;
            if rim.iter().all(|at| at[2] <= lowest + FLOOR_BAND_M) {
                let on = |at: Point| [at[0], at[1], lowest];
                return Ok(Some(rim.into_iter().map(on).collect()));
            }
        }
        Ok(None)
    }
}

/// The axis and the hub of the joint of a link, and whether it is a ball joint, whose last hinge carries the body.
fn turns(links: &[Link], link: usize) -> Option<(Point, Point, bool)> {
    let own = &links[link];
    let Motion::Turn { axis, at } = own.motion else {
        return None;
    };
    let above = own.parent.map(|p| &links[p]);
    let ball = above.is_some_and(|l| {
        l.mass_kg == 0.
            && l.name == own.name
            && matches!(l.motion, Motion::Turn { at: pin, .. } if pin == at)
    });
    Some((axis, at, ball))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::add;
    use crate::referee::scene::SceneOptions;

    fn read(robot: &str) -> Result<Mechanism, String> {
        let xml = format!("<mujoco><option timestep=\"0.002\"/>{robot}</mujoco>");
        let mut scene =
            RefereeScene::from_mjcf(&xml, &SceneOptions::default()).map_err(|e| e.to_string())?;
        if scene.keyframes().any(|k| k == "home") {
            scene.apply_keyframe("home").map_err(|e| e.to_string())?;
        }
        scene.mechanism()
    }

    fn close(a: &[f64], b: &[f64]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-5)
    }

    /// A box with one driven wheel on its left and a passive one on its right, turned a quarter about z.
    const CART: &str = r#"<worldbody><body name="box" pos="0 0 0.1" quat="0.7071067811865476 0 0 0.7071067811865476">
        <freejoint/><geom type="box" size="0.2 0.1 0.03" mass="4"/>
        <body name="left" pos="0 0.13 -0.04"><joint name="l" type="hinge" axis="0 1 0"/>
          <geom type="cylinder" fromto="0 -0.01 0 0 0.01 0" size="0.06" mass="0.5"/></body>
        <body name="right" pos="0 -0.13 -0.04"><joint name="r" type="hinge" axis="0 1 0"/>
          <geom type="cylinder" fromto="0 -0.01 0 0 0.01 0" size="0.06" mass="0.5"/></body>
        <body name="skid" pos="0.15 0 -0.07"><geom type="sphere" size="0.03" mass="0.1"/></body>
      </body></worldbody>
      <actuator><motor joint="l" gear="3" ctrllimited="true" ctrlrange="-0.5 0.4"/></actuator>"#;

    #[test]
    fn dry_friction_is_read_unless_the_file_switches_it_off() {
        let rough = CART.replace(r#"name="r" "#, r#"name="r" frictionloss="0.3" "#);
        let friction = |robot: &str| -> Vec<f64> {
            let m = read(robot).unwrap();
            m.links.iter().map(|l| l.friction).collect()
        };
        assert_eq!(friction(&rough), [0., 0., 0.3]);
        let off = format!(r#"<option><flag frictionloss="disable"/></option>{rough}"#);
        assert_eq!(friction(&off), [0.; 3]);
    }

    #[test]
    fn a_file_gives_links_axes_drives_and_floor_points_in_the_pose() {
        let m = read(CART).unwrap();
        let names: Vec<_> = m.links.iter().map(|l| l.name.as_str()).collect();
        // The engine joins a body without a joint to the one it hangs from.
        assert_eq!(names, ["box", "left", "right"]);
        assert_eq!(m.links[0].motion, Motion::Free);
        assert!((m.links[0].mass_kg - 4.1).abs() < 1e-9);
        // The left wheel lies at (-0.13, 0, 0.06) after the quarter turn, and its axis points along -x.
        let Motion::Turn { axis, at } = m.links[1].motion else {
            panic!("{:?}", m.links[1]);
        };
        assert!(
            close(&axis, &[-1., 0., 0.]) && close(&across(at, axis), &[0., 0., 0.06]),
            "{axis:?} {at:?}"
        );
        assert!(close(&m.links[1].center, &[-0.13, 0., 0.06]));
        // A cylinder: m r²/2 about its axis, m (3 r² + h²)/12 across it.
        let (along, across_it) = (0.5 * 0.0036 / 2., 0.5 * (3. * 0.0036 + 0.0004) / 12.);
        for (i, want) in [along, across_it, across_it, 0., 0., 0.]
            .into_iter()
            .enumerate()
        {
            assert!(
                (m.links[1].inertia[i] - want).abs() < 1e-9,
                "{:?}",
                m.links[1].inertia
            );
        }
        // Both ends of the control range, through the gear.
        assert_eq!(m.links[1].effort, Effort::Sides([0.5 * 3., 0.4 * 3.]));
        assert!(m.links.iter().all(|l| l.friction == 0.));
        assert_eq!(m.links[2].effort, Effort::Passive);
        assert_eq!(m.overlaps, []);
        for (link, radius) in [(1, Some(0.06)), (2, Some(0.06)), (0, None)] {
            let on: Vec<_> = m.supports.iter().filter(|s| s.link == link).collect();
            assert!(!on.is_empty(), "link {link}");
            for s in on {
                assert!((s.at[2]).abs() < 1e-6 && s.normal == [0., 0., 1.]);
                assert_eq!(s.wheel_radius_m.is_some(), radius.is_some());
                assert!(
                    s.wheel_radius_m
                        .zip(radius)
                        .is_none_or(|(a, b)| (a - b).abs() < 1e-5)
                );
            }
        }
        // Both rims of a wheel touch, 0.02 m apart along its axis.
        let rims: Vec<f64> = m
            .supports
            .iter()
            .filter(|s| s.link == 1)
            .map(|s| s.at[0])
            .collect();
        let (low, high) = (
            rims.iter().copied().fold(f64::MAX, f64::min),
            rims.iter().copied().fold(f64::MIN, f64::max),
        );
        assert!(close(&[low, high], &[-0.14, -0.12]), "{rims:?}");
    }

    #[test]
    fn a_turned_box_has_the_turned_inertia() {
        let m = read(
            r#"<worldbody><body name="box" pos="0 0 0.1" quat="0.9238795325112867 0 0 0.3826834323650898"><freejoint/>
            <geom type="box" size="0.2 0.1 0.03" mass="3"/></body></worldbody>"#,
        )
        .unwrap();
        // About its own axes m/3 (b² + c²); turned by 45 degrees about z the first two mix.
        let (x, y, z) = (0.01 + 0.0009, 0.04 + 0.0009, 0.04 + 0.01);
        let want = [(x + y) / 2., (x + y) / 2., z, (x - y) / 2., 0., 0.];
        for (got, want) in m.links[0].inertia.into_iter().zip(want) {
            assert!((got - want).abs() < 1e-9, "{:?}", m.links[0].inertia);
        }
        // The four lower corners, at 45 degrees.
        assert_eq!(m.supports.len(), 4, "{:?}", m.supports);
        let far = m.supports.iter().map(|s| s.at[0]).fold(f64::MIN, f64::max);
        assert!((far - 0.3 / 2f64.sqrt()).abs() < 1e-6, "{far}");
    }

    /// A body on one ball foot, with a servo of the given text on its hinge.
    fn leg(joint: &str, actuator: &str) -> String {
        format!(
            r#"<worldbody><body name="body" pos="0 0 0.3"><freejoint/><geom type="box" size="0.1 0.1 0.02" mass="2"/>
            <body name="leg" pos="0 0 -0.1"><joint name="hip" type="hinge" axis="0 1 0" {joint}/>
            <geom type="capsule" fromto="0 0 0 0 0 -0.15" size="0.02" mass="0.3"/></body></body></worldbody>
            <actuator>{actuator}</actuator>"#
        )
    }

    #[test]
    fn a_drive_without_a_limit_is_not_stated_and_the_smallest_stated_one_holds() {
        let effort = |joint: &str, act: &str| read(&leg(joint, act)).unwrap().links[1].effort;
        let servo = r#"<position joint="hip" kp="50"/>"#;
        assert_eq!(effort("", servo), Effort::NotStated);
        assert_eq!(effort("", ""), Effort::Passive);
        let limited =
            r#"<position joint="hip" kp="50" gear="2" forcelimited="true" forcerange="-7 7"/>"#;
        assert_eq!(effort("", limited), Effort::Limit(14.));
        // The joint's own clamp is lower than the actuator's, or the only one there is.
        let clamp = r#"actuatorfrclimited="true" actuatorfrcrange="-5 5""#;
        assert_eq!(effort(clamp, limited), Effort::Limit(5.));
        assert_eq!(effort(clamp, servo), Effort::Limit(5.));
        // Two motors on one joint add up; a control range means a force only for a `motor`.
        let two = r#"<motor joint="hip" ctrllimited="true" ctrlrange="-3 3"/><motor joint="hip" ctrllimited="true" ctrlrange="-4 4"/>"#;
        assert_eq!(effort("", two), Effort::Limit(7.));
        let angle = r#"<position joint="hip" kp="50" ctrllimited="true" ctrlrange="-1 1"/>"#;
        assert_eq!(effort("", angle), Effort::NotStated);
        // A drive that only pushes one way, a gear that turns it round, and a clamp that is tighter on one side.
        let push = |gear: &str| {
            format!(r#"<motor joint="hip" gear="{gear}" ctrllimited="true" ctrlrange="0 1"/>"#)
        };
        assert_eq!(effort("", &push("4")), Effort::Sides([0., 4.]));
        assert_eq!(effort("", &push("-4")), Effort::Sides([4., 0.]));
        let clamp = r#"actuatorfrclimited="true" actuatorfrcrange="-2 9""#;
        assert_eq!(effort(clamp, limited), Effort::Sides([2., 9.]));
    }

    #[test]
    fn damping_rotor_inertia_and_the_stops_of_the_pose_are_read() {
        // The hinge begins at 0, which is the upper end of its range.
        let joint =
            r#"damping="0.2" armature="0.01" limited="true" range="-70 0" frictionloss="0.1""#;
        let hip = read(&leg(joint, "")).unwrap().links[1].clone();
        assert_eq!((hip.damping, hip.rotor, hip.friction), (0.2, 0.01, 0.1));
        assert_eq!(hip.stops, [false, true]);
        let free = r#"limited="true" range="-70 70""#;
        assert_eq!(read(&leg(free, "")).unwrap().links[1].stops, [false; 2]);
        assert_eq!(read(&leg("", "")).unwrap().links[1].stops, [false; 2]);
    }

    /// A body on a hinge or ball joint at (0, 0, 0.1) that carries the given shapes.
    fn on_a_joint(joint: &str, shapes: &str) -> Mechanism {
        read(&format!(
            r#"<worldbody><body name="body" pos="0 0 0.2"><freejoint/><geom type="box" size="0.1 0.1 0.02" mass="2"/>
            <body name="part" pos="0 0 -0.1"><joint name="j" {joint}/>{shapes}</body></body></worldbody>"#
        ))
        .unwrap()
    }

    #[test]
    fn a_wheel_is_what_touches_the_floor_and_is_round_about_its_joint() {
        let hinge = r#"type="hinge" axis="0 1 0""#;
        let radii = |joint: &str, shapes: &str| -> Vec<Option<f64>> {
            let m = on_a_joint(joint, shapes);
            assert!(!m.supports.is_empty());
            m.supports.iter().map(|s| s.wheel_radius_m).collect()
        };
        let rolls = |found: Vec<Option<f64>>, radius: f64| {
            let near = |r: &Option<f64>| r.is_some_and(|r| (r - radius).abs() < 1e-5);
            assert!(found.iter().all(near), "{found:?} {radius}");
        };
        let disc = r#"<geom type="cylinder" fromto="0 -0.01 0 0 0.01 0" size="0.06" mass="0.3"/>"#;
        rolls(radii(hinge, disc), 0.06);
        // A box in the same place does not roll, nor does a disc whose axle is off its middle.
        let block = r#"<geom type="box" size="0.06 0.01 0.06" mass="0.3"/>"#;
        assert!(radii(hinge, block).iter().all(Option::is_none));
        assert!(
            radii(
                hinge,
                &disc.replace("0 -0.01 0 0 0.01 0", "0.03 -0.01 0 0.03 0.01 0")
            )
            .iter()
            .all(Option::is_none)
        );
        // A small disc on the axle does not make a wheel of the foot below it.
        let foot = r#"<geom type="cylinder" fromto="0 -0.01 0 0 0.01 0" size="0.03" mass="0.1"/>
            <geom type="sphere" pos="0 0 -0.05" size="0.02" mass="0.1"/>"#;
        assert!(radii(hinge, foot).iter().all(Option::is_none));
        // The ball of a caster rolls every way, and a ball beside its joint is a foot.
        let ball = r#"<geom type="sphere" size="0.05" mass="0.1"/>"#;
        rolls(radii(r#"type="ball""#, ball), 0.05);
        let beside = r#"<geom type="sphere" pos="0 0 -0.05" size="0.05" mass="0.1"/>"#;
        assert!(radii(r#"type="ball""#, beside).iter().all(Option::is_none));
    }

    #[test]
    fn a_cylinder_on_its_end_stands_on_its_whole_rim() {
        let m = read(
            r#"<worldbody><body name="can" pos="0 0 0.2"><freejoint/>
            <geom type="cylinder" size="0.1 0.2" mass="2"/></body></worldbody>"#,
        )
        .unwrap();
        assert_eq!(m.supports.len(), RIM);
        // It reaches 0.1 in every direction and 0.1 / cos(180/16 degrees) at most, where three points reach only 0.05.
        for k in 0..36 {
            let (s, c) = (k as f64 * TAU / 36.).sin_cos();
            let reach = m.supports.iter().map(|p| c * p.at[0] + s * p.at[1]);
            let reach = reach.fold(0., f64::max);
            assert!((0.1 - 1e-9..0.102).contains(&reach), "{k}: {reach}");
        }
    }

    #[test]
    fn a_wheel_with_flat_sides_stands_below_its_axle_and_not_on_a_flat() {
        // 32 sides with a flat one down, 11.8 mm long: the engine names its four corners.
        let corner = |k: usize, y: f64| {
            let (s, c) = ((k as f64 + 0.5) * TAU / 32.).sin_cos();
            format!("{} {y} {} ", 0.06 * s, -0.06 * c)
        };
        let tread: String = (0..32)
            .flat_map(|k| [corner(k, -0.01), corner(k, 0.01)])
            .collect();
        // Even corners lie at -10 mm and odd ones at +10 mm: two triangles for each side, and a fan for each end.
        let sides = (0..32).flat_map(|k| {
            let (a, b) = (2 * k, 2 * ((k + 1) % 32));
            [[a, a + 1, b + 1], [a, b + 1, b]]
        });
        let ends = (1..31).flat_map(|k| [[0, 2 * k, 2 * k + 2], [1, 2 * k + 3, 2 * k + 1]]);
        let faces: String = sides
            .chain(ends)
            .map(|[a, b, c]| format!("{a} {b} {c} "))
            .collect();
        let wheel = |name: &str, y: f64| {
            format!(
                r#"<body name="{name}" pos="0 {y} -0.04"><joint type="hinge" axis="0 1 0"/>
                <geom type="mesh" mesh="tread" mass="0.3"/></body>"#
            )
        };
        let m = read(&format!(
            r#"<asset><mesh name="tread" vertex="{tread}" face="{faces}"/></asset><worldbody><body name="body" pos="0 0 0.1">
            <freejoint/><geom type="box" size="0.05 0.1 0.03" mass="2"/>{}{}</body></worldbody>"#,
            wheel("left", 0.15),
            wheel("right", -0.15)
        ))
        .unwrap();
        let mut across: Vec<f64> = m.supports.iter().map(|s| s.at[1]).collect();
        across.sort_by(f64::total_cmp);
        assert!(
            close(&across, &[-0.16, -0.14, 0.14, 0.16]),
            "{:?}",
            m.supports
        );
        let radius = 0.06 * (PI / 32.).cos();
        for s in &m.supports {
            assert!(close(&[s.at[0], s.at[2]], &[0., 0.06 - radius]), "{s:?}");
            assert!((s.wheel_radius_m.unwrap() - radius).abs() < 1e-5, "{s:?}");
        }
    }

    #[test]
    fn a_tilted_wheel_has_the_radius_of_the_rim_that_carries_it() {
        // 50 mm wide and tilted by 5 degrees, so that one rim is 4.4 mm above the floor.
        let (s, c) = 5f64.to_radians().sin_cos();
        let (axis, hub) = ([0., c, s], [0.1, 0.2, 0.06 * c + 0.025 * s]);
        let rim = |along: f64| add(hub, [0., along * c + 0.06 * s, along * s - 0.06 * c]);
        let (points, radius) = below_the_axle((axis, hub, false), &[rim(-0.025), rim(0.025)]);
        assert!((radius - 0.06).abs() < 1e-12, "{radius}");
        for (at, along) in points.iter().zip([-0.025, 0.025]) {
            let from_hub = sub(*at, hub);
            assert!((dot(from_hub, axis) - along).abs() < 1e-12, "{at:?}");
            assert!(close(at, &rim(along)), "{at:?}");
        }
        // Corners before and behind the axle are one place.
        let flat = [[0.106, 0.2, 0.], [0.094, 0.2, 0.]];
        let level = ([0., 1., 0.], [0.1, 0.2, 0.06], false);
        let (points, radius) = below_the_axle(level, &flat);
        assert!(close(&points[0], &points[1]) && close(&points[0], &[0.1, 0.2, 0.]));
        assert!((radius - 0.06).abs() < 1e-12);
        // Rolled on a little, the flat side has one corner higher than the other, and the lower one counts for both.
        let rolled = [[0.106, 0.2, 0.002], [0.094, 0.2, 0.]];
        let (points, radius) = below_the_axle(level, &rolled);
        assert!(close(&points[0], &[0.1, 0.2, 0.]) && close(&points[1], &points[0]));
        assert!((radius - 0.06).abs() < 1e-12);

        let wheel = format!(
            r#"<geom type="cylinder" fromto="0 {} {} 0 {} {}" size="0.06" mass="0.3"/>"#,
            -0.025 * c,
            -0.025 * s,
            0.025 * c,
            0.025 * s
        );
        let m = on_a_joint(&format!(r#"type="hinge" axis="0 {c} {s}""#), &wheel);
        assert!(!m.supports.is_empty());
        for s in &m.supports {
            assert!((s.wheel_radius_m.unwrap() - 0.06).abs() < 1e-4, "{s:?}");
        }
    }

    #[test]
    fn a_ball_on_an_upright_hinge_turns_on_the_spot() {
        let ball = r#"<geom type="sphere" size="0.05" mass="0.1"/>"#;
        let on = |axis: &str| on_a_joint(&format!(r#"type="hinge" axis="{axis}""#), ball);
        let swivel = on("0 0 1");
        assert!(!swivel.supports.is_empty());
        assert!(swivel.supports.iter().all(|s| s.wheel_radius_m.is_none()));
        // On a hinge that leans by 30 degrees it rolls on a circle of half its radius.
        let leans = on("0.5 0 0.8660254037844386");
        assert!(!leans.supports.is_empty());
        for s in &leans.supports {
            assert!((s.wheel_radius_m.unwrap() - 0.025).abs() < 1e-5, "{s:?}");
            assert!(close(&s.at, &[0., 0., 0.05]), "{s:?}");
        }
        // By 2 degrees: 0.05 sin 2° = 1.745 mm, straight below the ball, however close to upright the hinge is.
        let (sin, cos) = 2f64.to_radians().sin_cos();
        let nearly = on(&format!("{sin} 0 {cos}"));
        assert!(!nearly.supports.is_empty());
        for s in &nearly.supports {
            assert!(
                (s.wheel_radius_m.unwrap() - 0.05 * sin).abs() < 1e-5,
                "{s:?}"
            );
            assert!(close(&s.at, &[0., 0., 0.05]), "{s:?}");
        }
    }

    #[test]
    fn a_urdf_states_effort_and_speed_per_joint() {
        let urdf = r#"<robot name="r"><link name="base"><inertial><mass value="2"/>
              <inertia ixx="0.01" iyy="0.01" izz="0.01" ixy="0" ixz="0" iyz="0"/></inertial>
              <collision><geometry><box size="0.2 0.2 0.04"/></geometry></collision></link>
            <link name="wheel"><inertial><mass value="0.5"/>
              <inertia ixx="0.001" iyy="0.001" izz="0.001" ixy="0" ixz="0" iyz="0"/></inertial>
              <collision><geometry><sphere radius="0.05"/></geometry></collision></link>
            <joint name="hub" type="KIND"><parent link="base"/><child link="wheel"/><origin xyz="0 0 -0.08"/>
              <axis xyz="0 1 0"/><limit lower="-1" upper="1" effort="3" velocity="12"/></joint></robot>"#;
        for kind in ["revolute", "continuous"] {
            let scene =
                RefereeScene::from_urdf(&urdf.replace("KIND", kind), &SceneOptions::default())
                    .unwrap();
            let m = scene.mechanism().unwrap();
            let wheel = m.links.iter().find(|l| l.name == "wheel").unwrap();
            assert_eq!(
                (wheel.effort, wheel.speed),
                (Effort::Limit(3.), Some(12.)),
                "{kind}"
            );
            assert!(
                m.supports
                    .iter()
                    .all(|s| s.wheel_radius_m.is_some_and(|r| (r - 0.05).abs() < 1e-5))
            );
        }
    }

    #[test]
    fn parts_in_the_same_place_are_named_and_neighbours_at_a_joint_are_not() {
        let arm = |name: &str, y: f64| {
            format!(
                r#"<body name="{name}" pos="0 {y} -0.05"><joint type="hinge" axis="0 1 0"/>
                <geom type="capsule" fromto="0 0 0 0 0 -0.2" size="0.03" mass="0.2"/></body>"#
            )
        };
        let robot = |gap: f64| {
            format!(
                r#"<worldbody><body name="body" pos="0 0 0.3"><freejoint/><geom type="box" size="0.1 0.1 0.05" mass="2"/>
                {}{}</body></worldbody>"#,
                arm("a", gap / 2.),
                arm("b", -gap / 2.)
            )
        };
        assert_eq!(read(&robot(0.05)).unwrap().overlaps, [(1, 2)]);
        assert_eq!(read(&robot(0.07)).unwrap().overlaps, []);
    }

    #[test]
    fn the_pose_is_the_home_keyframe_and_a_ball_joint_is_three_hinges() {
        let home = leg("", "")
            + r#"<keyframe><key name="home" qpos="0 0 0.3 1 0 0 0 1.5707963267948966"/></keyframe>"#;
        let m = read(&home).unwrap();
        // The leg lies along -x now, so its middle is 0.075 m before the hip and at the hip's height.
        let from_hip = sub(m.links[1].center, add(m.links[0].center, [0., 0., -0.1]));
        assert!(close(&from_hip, &[-0.075, 0., 0.]), "{from_hip:?}");

        let ball = leg("", "").replace(r#"type="hinge" axis="0 1 0""#, r#"type="ball""#);
        let m = read(&ball).unwrap();
        assert_eq!(m.links.len(), 4);
        assert_eq!(
            m.links.iter().map(|l| l.parent).collect::<Vec<_>>(),
            [None, Some(0), Some(1), Some(2)]
        );
        assert!(
            m.links[1..]
                .iter()
                .all(|l| l.name == "leg" && matches!(l.motion, Motion::Turn { .. }))
        );
        assert!(m.supports.iter().all(|s| s.link == 3));
    }

    #[test]
    fn what_a_tree_of_driven_joints_cannot_stand_for_is_an_error() {
        let refused = |robot: String| read(&robot).unwrap_err();
        assert!(refused(leg(r#"stiffness="5""#, "")).contains("spring"));
        let closed = leg("", "") + r#"<equality><connect body1="leg" anchor="0 0 0"/></equality>"#;
        assert!(refused(closed).contains("loop"));
        let floor = leg("", "").replace(
            "<worldbody>",
            r#"<worldbody><geom type="plane" size="1 1 1"/>"#,
        );
        assert!(refused(floor).contains("world"));
        let bolted = leg("", "").replace("<freejoint/>", "");
        assert!(refused(bolted).contains("fixed to the world"));
    }
}
