//! What rolls and what drags when a robot moves (RC2-13).
//!
//! A wheel meets the floor along its whole tread, and an engine reports a point on each rim. Two such points hold the
//! wheel's axis exactly across its way, and a file that writes a quarter turn as 1.5708 has no axis like that. So a
//! wheel counts once, at the middle of its tread, and it may slip a little.
use super::lp::Failure;
use super::speed::pace;
use super::statics::{cross, dot};
use frob_core::mechanism::{Effort, Mechanism, Motion, Support};
use frob_core::model::{Point, add, sub};

/// A wheel that slips by less than this part of its speed still rolls: toe-in or camber of up to 1.7 degrees.
pub const SLIP: f64 = 0.03;

/// A wheel on the floor.
#[derive(Debug, Clone, PartialEq)]
pub struct Tread {
    pub link: usize,
    /// The joints that turn it over the floor: its own, or two hinges of a ball joint.
    pub joints: Vec<usize>,
    /// Straight below the hub, in the middle of its width.
    pub at: Point,
    pub radius: f64,
}

/// The joint that turns a link, with the others through the same point: the importer writes a ball joint as three
/// hinges, and only the last of them carries a mass.
fn hinges(m: &Mechanism, link: usize) -> Vec<usize> {
    let mut own = link;
    while m.links[own].motion == Motion::Rigid {
        match m.links[own].parent {
            Some(p) => own = p,
            None => return Vec::new(),
        }
    }
    let mut out = Vec::new();
    let mut next = Some(own);
    while let Some(j) = next {
        let l = &m.links[j];
        let same = |o: &usize| match (m.links[*o].motion, l.motion) {
            (Motion::Turn { at: a, .. }, Motion::Turn { at: b, .. }) => {
                let d = sub(a, b);
                l.mass_kg == 0. && l.name == m.links[*o].name && dot(d, d) < 1e-18
            }
            _ => false,
        };
        if !matches!(l.motion, Motion::Turn { .. }) || out.last().is_some_and(|o| !same(o)) {
            break;
        }
        out.push(j);
        next = l.parent;
    }
    out
}

/// The wheels of a robot, one entry for each radius on each link.
pub fn treads(m: &Mechanism) -> Vec<Tread> {
    let mut out: Vec<Tread> = Vec::new();
    for s in &m.supports {
        let Some(radius) = s.wheel_radius_m else {
            continue;
        };
        let alike = |link: usize, r: f64| link == s.link && (r - radius).abs() < 1e-3;
        if out.iter().any(|t| alike(t.link, t.radius)) {
            continue;
        }
        let mut joints = hinges(m, s.link);
        let Some(Motion::Turn { axis, at: hub }) = joints.first().map(|&j| m.links[j].motion)
        else {
            continue;
        };
        let at = if joints.len() > 1 {
            add(hub, [0., 0., -radius])
        } else {
            // Straight down, as far as the axis allows, from the middle of the points that touch.
            let down = [axis[0] * axis[2], axis[1] * axis[2], axis[2] * axis[2] - 1.];
            let long = dot(down, down).sqrt();
            if long < 1e-3 {
                continue; // it turns on the spot, like a turntable
            }
            let places: Vec<f64> = m
                .supports
                .iter()
                .filter(|o| o.wheel_radius_m.is_some_and(|r| alike(o.link, r)))
                .map(|o| dot(axis, sub(o.at, hub)))
                .collect();
            let middle = places.iter().sum::<f64>() / places.len() as f64;
            std::array::from_fn(|i| hub[i] + axis[i] * middle + down[i] / long * radius)
        };
        joints.retain(|&j| carried(m, j, at).is_some());
        out.push(Tread {
            link: s.link,
            joints,
            at,
            radius,
        });
    }
    out
}

/// How a point moves for a unit rate of a joint above it. `None` if it stays where it is.
fn carried(m: &Mechanism, joint: usize, at: Point) -> Option<Point> {
    let Motion::Turn { axis, at: hub } = m.links[joint].motion else {
        return None;
    };
    let way = cross(axis, sub(at, hub));
    (dot(way, way) > 1e-12).then_some(way)
}

/// Whether the robot can lift this support and set it down elsewhere: a foot on a driven leg.
fn steps(m: &Mechanism, s: &Support) -> bool {
    let drives = |j: usize| m.links[j].effort != Effort::Passive && m.carries(j, s.link);
    s.wheel_radius_m.is_none() && (0..m.links.len()).any(drives)
}

/// The same robot under way: dry friction no longer helps to hold the joints that turn its wheels. What it then costs is
/// left to the caller. Any other joint may stand still while the robot moves, and keeps its friction.
pub fn under_way(m: &Mechanism) -> Mechanism {
    let wheels: Vec<usize> = treads(m).into_iter().flat_map(|t| t.joints).collect();
    smooth(m, |j| wheels.contains(&j))
}

/// The same robot in the middle of a stride, where the joints above its feet turn as well. A knee may still lean on a stop.
pub fn striding(m: &Mechanism) -> Mechanism {
    let strides = |j: usize| {
        m.supports
            .iter()
            .any(|s| steps(m, s) && m.carries(j, s.link))
    };
    smooth(&under_way(m), strides)
}

fn smooth(m: &Mechanism, turns: impl Fn(usize) -> bool) -> Mechanism {
    let mut out = m.clone();
    for (j, l) in out.links.iter_mut().enumerate() {
        if turns(j) {
            l.friction = 0.;
        }
    }
    out
}

/// Those of these links that touch the floor with a wheel. If no joint carries them straight back, the wheel stands askew.
pub fn askew(m: &Mechanism, drags: &[usize]) -> Vec<usize> {
    let wheel = |link: &usize| {
        m.supports
            .iter()
            .any(|s| s.link == *link && s.wheel_radius_m.is_some())
    };
    drags.iter().copied().filter(wheel).collect()
}

/// What changes for a robot that speeds up, beside the pull that it feels: the floor only brakes what is dragged, and
/// its wheels take torque of their own.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Moving {
    /// Supports, by index, that slide over the floor: no joint carries them straight back, and none lifts them.
    pub dragged: Vec<usize>,
    /// Links that slide on a wheel. How much that brakes depends on the path that the robot takes, so a robot with one of
    /// them is not worked out: it counts as dragged like a block, which can be too much.
    pub askew: Vec<usize>,
    /// Wheel joints, each with the torque that turns the wheel ever faster and the torque lost in the joint (N m).
    pub turning: Vec<(usize, f64, f64)>,
}

impl Moving {
    /// Under way along `heading` with this speed and acceleration. Legs swing at rates that depend on the gait, so what
    /// their joints lose is left out.
    pub fn along(
        m: &Mechanism,
        heading: f64,
        speed_m_s: f64,
        acceleration_m_s2: f64,
    ) -> Result<Self, Failure> {
        let way = [heading.cos(), heading.sin(), 0.];
        // What drags does so at any speed.
        let drags = pace(m, way, if speed_m_s > 0. { speed_m_s } else { 1. })?.drags;
        let of = |link: &usize| drags.contains(link);
        let mut out = Self {
            dragged: (m.supports.iter().enumerate())
                .filter(|(_, s)| of(&s.link) && !steps(m, s))
                .map(|(i, _)| i)
                .collect(),
            askew: askew(m, &drags),
            turning: Vec::new(),
        };
        for t in treads(m).iter().filter(|t| !of(&t.link)) {
            for &j in &t.joints {
                let Some(moved) = carried(m, j, t.at) else {
                    continue;
                };
                // The tread moves backwards as fast as the robot moves forwards.
                let per_metre = -dot(moved, way) / dot(moved, moved);
                let known = out.turning.iter().any(|&(k, ..)| k == j);
                if known || per_metre.abs() * t.radius < SLIP {
                    continue;
                }
                let l = &m.links[j];
                let faster = per_metre * acceleration_m_s2;
                let rubs = l.friction + l.damping * (per_metre * speed_m_s).abs();
                out.turning.push((
                    j,
                    inertia_about(m, j) * faster,
                    rubs * per_metre.signum() + l.rotor * faster,
                ));
            }
        }
        Ok(out)
    }
}

/// Inertia of all that a hinge turns, about its axis.
fn inertia_about(m: &Mechanism, joint: usize) -> f64 {
    let Motion::Turn { axis, at } = m.links[joint].motion else {
        return 0.;
    };
    let one = |l: usize| {
        let link = &m.links[l];
        let [xx, yy, zz, xy, xz, yz] = link.inertia;
        let [x, y, z] = axis;
        let own =
            xx * x * x + yy * y * y + zz * z * z + 2. * (xy * x * y + xz * x * z + yz * y * z);
        let off = cross(axis, sub(link.center, at));
        own + link.mass_kg * dot(off, off)
    };
    (0..m.links.len())
        .filter(|&l| m.carries(joint, l))
        .map(one)
        .sum()
}

#[cfg(test)]
mod tests {
    use super::super::statics::tests::{cart, legs, link, toed};
    use super::*;
    use std::f64::consts::PI;

    #[test]
    fn a_wheel_counts_once_in_the_middle_of_its_tread() {
        // Rims 30 mm apart, and an axis turned by what is left of a quarter turn written as 1.5708.
        let mut m = cart(0.06, 1., 0.1);
        let off = 3.7e-6f64;
        for l in &mut m.links[1..] {
            if let Motion::Turn { axis, .. } = &mut l.motion {
                *axis = [0., off.cos(), off.sin()];
            }
        }
        let rims = |s: &Support| {
            [-0.015, 0.015].map(|y| Support {
                at: [s.at[0], s.at[1] + y, s.at[2]],
                ..*s
            })
        };
        m.supports = m.supports.iter().flat_map(rims).collect();
        let found = treads(&m);
        assert_eq!(found.len(), 4);
        for (t, (x, y)) in
            found
                .iter()
                .zip([(0.2, 0.15), (0.2, -0.15), (-0.2, 0.15), (-0.2, -0.15)])
        {
            assert_eq!(t.joints, [t.link]);
            for (got, want) in t.at.into_iter().zip([x, y, 0.]) {
                assert!((got - want).abs() < 1e-6, "{t:?}");
            }
        }
        assert_eq!(treads(&legs(None, 0., false)), []);
    }

    #[test]
    fn a_ball_joint_rolls_about_two_of_its_three_hinges() {
        let hub = [0.1, 0., 0.02];
        let mut m = cart(0.06, 1., 0.1);
        let first = m.links.len();
        for (i, axis) in [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]]
            .into_iter()
            .enumerate()
        {
            let parent = if i == 0 { 0 } else { first + i - 1 };
            let mass = if i == 2 { 0.1 } else { 0. };
            let turn = Motion::Turn { axis, at: hub };
            m.links.push(link("ball", Some(parent), mass, hub, turn));
        }
        m.supports.push(Support {
            link: first + 2,
            at: [0.1, 0., 0.],
            normal: [0., 0., 1.],
            wheel_radius_m: Some(0.02),
        });
        let t = treads(&m).pop().unwrap();
        assert_eq!(t.joints, [first + 1, first]);
        assert_eq!(t.at, [0.1, 0., 0.]);
        // Forwards it turns about y alone: at 0.5 m/s and 2 m/s² by 100 rad/s² with its inertia.
        m.links[first + 2].inertia = [1e-5, 1e-5, 1e-5, 0., 0., 0.];
        let way = Moving::along(&m, 0., 0.5, 2.).unwrap();
        assert!(way.dragged.is_empty(), "{way:?}");
        let (joint, faster, lost) = *way.turning.last().unwrap();
        assert_eq!((joint, lost), (first + 1, 0.));
        assert!((faster - 1e-3).abs() < 1e-12, "{way:?}");
    }

    #[test]
    fn a_wheel_takes_its_spin_inertia_its_friction_and_its_damping() {
        // Radius 0.06 m, 0.5 m/s, 1.2 m/s²: 8.3333 rad/s and 20 rad/s².
        // I = 0.0018 + 0.0002 for the rotor; friction 0.03 + 0.012 * 8.3333 = 0.13 N m.
        let mut m = cart(0.06, 1., 0.1);
        for l in &mut m.links[1..] {
            l.mass_kg = 1.;
            l.inertia = [0.001, 0.0018, 0.001, 0., 0., 0.];
            (l.rotor, l.friction, l.damping) = (0.0002, 0.03, 0.012);
        }
        for (heading, sign) in [(0., 1.), (PI, -1.)] {
            let way = Moving::along(&m, heading, 0.5, 1.2).unwrap();
            assert_eq!(way.turning.len(), 4);
            for &(_, faster, lost) in &way.turning {
                assert!((faster - sign * 0.036).abs() < 1e-12, "{way:?}");
                assert!((lost - sign * 0.134).abs() < 1e-12, "{way:?}");
            }
        }
    }

    #[test]
    fn a_skid_is_dragged_and_a_foot_on_a_leg_is_not() {
        let mut m = cart(0.06, 1., 0.1);
        m.supports
            .push(super::super::statics::tests::foot(0, [-0.3, 0., 0.]));
        let dragged = Moving::along(&m, 0., 0.5, 0.5).unwrap().dragged;
        assert_eq!(dragged, [4]);
        let walker = legs(Some(5.), 0., false);
        let way = Moving::along(&walker, 0., 0.5, 0.5).unwrap();
        assert_eq!(way, Moving::default());
    }

    #[test]
    fn a_wheel_that_stands_askew_is_named_and_one_that_is_nearly_straight_is_not() {
        let cases: [(f64, &[usize]); 3] = [(1.5, &[]), (2., &[3, 4]), (90., &[3, 4])];
        for (by, askew) in cases {
            let m = toed(1., &[3, 4], by.to_radians());
            for heading in [0., PI] {
                let way = Moving::along(&m, heading, 0.5, 0.5).unwrap();
                assert_eq!(way.askew, askew, "{by}: {way:?}");
            }
        }
        // A skid is dragged and is no wheel.
        let mut m = cart(0.06, 1., 0.1);
        m.supports
            .push(super::super::statics::tests::foot(0, [-0.3, 0., 0.]));
        assert!(Moving::along(&m, 0., 0.5, 0.5).unwrap().askew.is_empty());
    }

    #[test]
    fn only_a_stride_turns_the_joints_of_a_leg() {
        let mut m = legs(Some(5.), 0., false);
        for l in &mut m.links[1..] {
            l.friction = 0.5;
        }
        let left = |m: &Mechanism| m.links.iter().filter(|l| l.friction > 0.).count();
        assert_eq!((left(&under_way(&m)), left(&striding(&m))), (8, 0));
    }
}
