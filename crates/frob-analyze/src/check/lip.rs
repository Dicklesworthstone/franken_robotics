//! The highest lip that a wheeled robot climbs slowly, one axle after the other (RC2-13, finding e).
//!
//! A wheel of radius r against a lip of height h with edge radius ρ touches it where the contact normal is
//! tilted by t from the vertical, with cos t = 1 - h / (r + ρ). It gets up if forces inside the friction
//! cones carry the whole robot with that wheel off the floor. For each axle the robot stands with the axles
//! ahead of it on top, so its load shifts and its nose points up. The chassis is stiff: with three axles, the one in
//! the middle leaves the floor when an outer one rises. At speed a wheel can cross higher lips.
use super::lp::Failure;
use super::rolling::Moving;
use super::statics::{Ground, Joints, balance, border};
use frob_core::mechanism::{Mechanism, Support, turned};
use frob_core::model::sub;

/// Wheels whose centres differ less than this part of their radius along the way share an axle.
const SAME_AXLE: f64 = 0.2;
/// Radii that differ less than this are the same, and a chassis cannot lie on two axles this close together.
const SAME_M: f64 = 1e-3;
/// Width of the last interval of the search.
const FINE_M: f64 = 1e-7;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lip {
    pub gravity_m_s2: f64,
    pub friction: f64,
    pub edge_radius_m: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Climb {
    pub height_m: f64,
    /// A wheel of the axle that stops first.
    pub link: usize,
}

struct Axle {
    along: f64,
    radius: f64,
    /// Supports on the wheels of this axle, with their wheel's centre height at rest.
    supports: Vec<usize>,
}

/// Front axle first, for a robot that drives along +x.
fn axles(m: &Mechanism) -> Vec<Axle> {
    let mut out: Vec<Axle> = Vec::new();
    for (i, s) in m.supports.iter().enumerate() {
        let Some(radius) = s.wheel_radius_m else {
            continue;
        };
        match out.iter_mut().find(|a| {
            let one_wheel = a.supports.iter().any(|&k| m.supports[k].link == s.link);
            (one_wheel || (a.along - s.at[0]).abs() < SAME_AXLE * radius)
                && (a.radius - radius).abs() < SAME_M
        }) {
            Some(a) => a.supports.push(i),
            None => out.push(Axle {
                along: s.at[0],
                radius,
                supports: vec![i],
            }),
        }
    }
    out.sort_by(|a, b| b.along.total_cmp(&a.along));
    out
}

/// How a stiff chassis lies on axles at these heights: height at x = 0 and slope, with the centre of mass
/// as low as it goes.
fn rest(points: &[(f64, f64)], center: f64) -> (f64, f64) {
    let mut best: Option<(f64, f64, f64)> = None;
    let mut consider = |a: f64, b: f64| {
        let clear = points.iter().all(|&(x, h)| a + b * x >= h - 1e-9);
        let height = a + b * center;
        if clear && best.is_none_or(|(low, _, _)| height < low - 1e-12) {
            best = Some((height, a, b));
        }
    };
    for (i, &(x, h)) in points.iter().enumerate() {
        for &(y, k) in &points[i + 1..] {
            if (x - y).abs() > SAME_M {
                let b = (h - k) / (x - y);
                consider(h - b * x, b);
            }
        }
    }
    let highest = points.iter().map(|p| p.1).fold(0., f64::max);
    best.map_or((highest, 0.), |(_, a, b)| (a, b))
}

/// The axles that carry the robot with axle `up` while that one rises, one entry for each way a stiff chassis can go:
/// it turns about one other axle on which it lies, and lifts the axles that are not beside that one.
fn carriers(axles: &[Axle], up: usize, lies_on: &[bool]) -> Vec<Vec<usize>> {
    let ahead = |i: usize, of: usize| axles[i].along - axles[of].along;
    let beside = |i: usize, of: usize| ahead(i, of).abs() <= SAME_M;
    let on: Vec<usize> = (0..axles.len())
        .filter(|&i| i != up && lies_on[i])
        .collect();
    let pivots: Vec<usize> = on.iter().copied().filter(|&o| !beside(up, o)).collect();
    if pivots.is_empty() {
        return vec![on];
    }
    pivots
        .into_iter()
        // It must not press another axle into the floor.
        .filter(|&o| {
            on.iter()
                .all(|&i| beside(i, o) || ahead(i, o) * ahead(up, o) > 0.)
        })
        .map(|o| on.iter().copied().filter(|&i| beside(i, o)).collect())
        .collect()
}

/// The robot at the moment when axle `up` has to leave the floor for a lip of height `h`, once for each set of axles
/// that can carry it then. `None` if this axle meets no lip. Nothing carries it over a lip above what the wheel can
/// touch from the side.
fn at_the_lip(
    m: &Mechanism,
    axles: &[Axle],
    up: usize,
    h: f64,
    rho: f64,
) -> Option<Vec<Mechanism>> {
    let heights: Vec<_> = axles
        .iter()
        .enumerate()
        .map(|(i, a)| (a.along, if i < up { h } else { 0. }))
        .collect();
    let (a, b) = rest(&heights, m.center()[0]);
    let left = h - (a + b * axles[up].along);
    if left <= 0. {
        return None;
    }
    let tilt = 1. - left / (axles[up].radius + rho);
    if tilt <= 0. {
        return Some(Vec::new());
    }
    let (sin_b, cos_b) = b.atan().sin_cos();
    let nose_up = [[cos_b, 0., -sin_b], [0., 1., 0.], [sin_b, 0., cos_b]];
    let mut turned_up = m.turned(&nose_up);
    turned_up.supports.clear();
    let lies_on: Vec<bool> = heights
        .iter()
        .map(|&(x, height)| a + b * x - height < 1e-9)
        .collect();
    let on = |carry: Vec<usize>| {
        let mut out = turned_up.clone();
        let edge = [-(1. - tilt * tilt).sqrt(), 0., tilt];
        let floor = carry.into_iter().map(|i| (i, [0., 0., 1.]));
        for (i, normal) in std::iter::once((up, edge)).chain(floor) {
            for &k in &axles[i].supports {
                let s = m.supports[k];
                let hub = turned(&nose_up, [s.at[0], s.at[1], s.at[2] + axles[i].radius]);
                out.supports.push(Support {
                    at: sub(hub, normal.map(|x| x * axles[i].radius)),
                    normal,
                    ..s
                });
            }
        }
        out
    };
    Some(carriers(axles, up, &lies_on).into_iter().map(on).collect())
}

/// The highest lip for grip alone, or with `limited` for the drives' torque as well. `None` without wheels.
pub fn climb(m: &Mechanism, lip: &Lip, limited: bool) -> Result<Option<Climb>, Failure> {
    let axles = axles(m);
    let Some(smallest) = axles.iter().map(|a| a.radius).reduce(f64::min) else {
        return Ok(None);
    };
    let ground = Ground {
        gravity_m_s2: lip.gravity_m_s2,
        slope_rad: 0.,
        uphill_rad: 0.,
        friction: lip.friction,
    };
    let joints = if limited {
        Joints::Limited
    } else {
        Joints::Held
    };
    let still = Moving::default(); // slowly
    // The first axle that a lip of this height stops.
    let stopped = |h: f64| -> Result<Option<usize>, Failure> {
        for up in 0..axles.len() {
            let Some(poses) = at_the_lip(m, &axles, up, h, lip.edge_radius_m) else {
                continue;
            };
            let mut gets_up = false;
            for pose in &poses {
                gets_up |= balance(pose, &ground, Some(lip.friction), joints, &still)?
                    .is_some_and(|(share, _)| !limited || share <= 1.);
            }
            if !gets_up {
                return Ok(Some(up));
            }
        }
        Ok(None)
    };
    let link = |axle: usize| m.supports[axles[axle].supports[0]].link;
    // No wheel gets onto a lip as high as its hub, so the upper end always fails.
    let mut stops = 0;
    let height_m = border(0., smallest + lip.edge_radius_m, FINE_M, |h| {
        let axle = stopped(h)?;
        if let Some(axle) = axle {
            stops = axle;
        }
        Ok(axle.is_none())
    })?;
    Ok(Some(Climb {
        height_m,
        link: link(stops),
    }))
}

#[cfg(test)]
mod tests {
    use super::super::statics::tests::{G, balancer, cart};
    use super::*;
    use frob_core::mechanism::Effort;

    fn lip(friction: f64) -> Lip {
        Lip {
            gravity_m_s2: G,
            friction,
            edge_radius_m: 0.,
        }
    }

    fn height(m: &Mechanism, lip: &Lip) -> f64 {
        climb(m, lip, false).unwrap().unwrap().height_m
    }

    /// The cart of the statics tests with these wheels driven, on a wheelbase of `long`.
    fn driven(which: [bool; 4], long: f64, center_height: f64) -> Mechanism {
        let mut m = cart(0.06, 1., center_height);
        for (i, on) in which.into_iter().enumerate() {
            m.links[i + 1].effort = if on {
                Effort::Limit(1.)
            } else {
                Effort::Passive
            };
        }
        let far = |x: f64| x / 0.4 * long;
        for l in &mut m.links {
            l.center[0] = far(l.center[0]);
            if let frob_core::mechanism::Motion::Turn { at, .. } = &mut l.motion {
                at[0] = far(at[0]);
            }
        }
        for s in &mut m.supports {
            s.at[0] = far(s.at[0]);
        }
        m
    }

    #[test]
    fn a_driven_axle_alone_climbs_until_its_contact_leaves_the_cone() {
        // r (1 - cos atan 0.7) = 100 mm * 0.18077, and an edge of 2 mm adds to the radius.
        let exact = |r: f64| r * (1. - 0.7f64.atan().cos());
        let single = balancer();
        assert!((height(&single, &lip(0.7)) - exact(0.1)).abs() < 1e-6);
        let round = Lip {
            edge_radius_m: 0.002,
            ..lip(0.7)
        };
        assert!((height(&single, &round) - exact(0.102)).abs() < 1e-6);
    }

    /// The expected heights and axles come from another method: two contact forces and the weight balance only
    /// if their lines meet in one point, which was searched for along the weight's line.
    #[test]
    fn two_axles_agree_with_the_three_force_theorem() {
        let (front, rear, all) = (
            [true, true, false, false],
            [false, false, true, true],
            [true; 4],
        );
        for (which, long, mm, link) in [
            // The pull of a driven front axle presses the free rear wheels against the lip.
            (front, 0.4, 8.389, 3),
            (front, 0.32, 7.873, 3),
            // Pushed from behind, the free front wheels go higher than the driven rear ones.
            (rear, 0.4, 10.846, 3),
            (rear, 0.32, 10.846, 3),
            // The contact moves ahead of the rear hub, so the rear axle carries more on a short wheelbase.
            (all, 0.4, 31.996, 3),
            (all, 0.32, 30.193, 3),
        ] {
            let found = climb(&driven(which, long, 0.06), &lip(0.7), false)
                .unwrap()
                .unwrap();
            assert!(
                (found.height_m * 1000. - mm).abs() < 0.01 && found.link == link,
                "{which:?} {long} {mm}: {found:?}"
            );
        }
    }

    #[test]
    fn the_middle_one_of_three_axles_leaves_the_floor_with_the_front_one() {
        // Axles at 0.2, 0 and -0.2. The heights come from a separate calculation in the plane: the weight, the force of
        // the edge and the force on one other axle must balance, and the chassis may press no axle into the floor.
        let six = |on: [bool; 3], ahead: f64| {
            let mut m = cart(0.06, 1., 0.06);
            for i in [1, 2] {
                let (mut wheel, mut touch) = (m.links[i].clone(), m.supports[i - 1]);
                wheel.center[0] = 0.;
                if let frob_core::mechanism::Motion::Turn { at, .. } = &mut wheel.motion {
                    at[0] = 0.;
                }
                touch.at[0] = 0.;
                touch.link = m.links.len();
                m.links.push(wheel);
                m.supports.push(touch);
            }
            // Links 1 and 2 in front, 5 and 6 in the middle, 3 and 4 behind.
            for (pair, on) in [[1, 2], [5, 6], [3, 4]].into_iter().zip(on) {
                for i in pair {
                    m.links[i].effort = if on {
                        Effort::Limit(1.)
                    } else {
                        Effort::Passive
                    };
                }
            }
            m.links[0].center[0] = ahead;
            m
        };
        for (on, ahead, mm) in [
            ([true, true, true], 0., 34.464),
            ([true, true, true], 0.05, 25.925),
            ([false, true, true], 0., 15.092),
            ([false, true, true], 0.05, 6.437),
            ([true, false, false], 0.05, 1.958),
            // The middle axle climbs alone with the weight straight above it, and nothing pushes.
            ([true, false, false], 0., 0.),
        ] {
            let found = height(&six(on, ahead), &lip(0.7)) * 1000.;
            assert!(
                (found - mm).abs() < 0.01,
                "{on:?} {ahead}: {found}, not {mm}"
            );
        }
    }

    #[test]
    fn a_wheel_a_little_behind_the_other_is_on_the_same_axle() {
        let lip = lip(0.7);
        let even = height(&driven([true, true, false, false], 0.4, 0.06), &lip);
        let mut m = driven([true, true, false, false], 0.4, 0.06);
        m.supports[1].at[0] -= 0.0011;
        if let frob_core::mechanism::Motion::Turn { at, .. } = &mut m.links[2].motion {
            at[0] -= 0.0011;
        }
        // The load moves by a thousandth of the wheelbase with it.
        let uneven = height(&m, &lip);
        assert!((uneven / even - 1.).abs() < 0.02, "{uneven} {even}");
        // A wide wheel that is toed in touches with two points that are not beside each other.
        let mut m = driven([true, true, false, false], 0.4, 0.06);
        let mut rim = m.supports[0];
        rim.at = [rim.at[0] - 0.02, rim.at[1] + 0.02, 0.];
        m.supports.push(rim);
        assert_eq!(axles(&m).len(), 2);
    }

    #[test]
    fn on_a_long_wheelbase_the_axles_only_push_and_pull_each_other() {
        // 40 m between the axles: the contact's shift no longer moves the load, up to 0.3 %.
        // Free front wheels, equal loads: tan t = 0.7.
        let m = driven([false, false, true, true], 40., 0.06);
        let equal = 0.06 * (1. - 0.7f64.atan().cos());
        assert!((height(&m, &lip(0.7)) / equal - 1.).abs() < 0.01);
        // All driven, equal loads: r (1 - cos(2 atan 0.7)) = 60 mm * 0.65772 = 39.46 mm.
        let both = 0.06 * (1. - (2. * 0.7f64.atan()).cos());
        let found = height(&driven([true; 4], 40., 0.06), &lip(0.7));
        assert!((found / both - 1.).abs() < 0.01, "{found} {both}");
    }

    #[test]
    fn weak_drives_lower_the_lip_and_strong_ones_do_not() {
        let mut m = driven([true, true, false, false], 0.4, 0.06);
        let set = |m: &mut Mechanism, most: f64| {
            for l in &mut m.links[1..3] {
                l.effort = Effort::Limit(most);
            }
        };
        let with = |m: &Mechanism| climb(m, &lip(0.7), true).unwrap().unwrap().height_m;
        set(&mut m, 100.);
        assert!((with(&m) - height(&m, &lip(0.7))).abs() < 1e-6);
        // Two wheels of 0.5 Nm pull with 1 / 0.06 = 16.667 N. The rear axle then carries
        // 49.033 + 16.667 * 0.0571 / 0.4 = 51.41 N, so tan t = 0.3242 and h = 60 mm * 0.04876 = 2.926 mm.
        set(&mut m, 0.5);
        assert!((with(&m) * 1000. - 2.926).abs() < 0.01, "{}", with(&m));
    }

    #[test]
    fn a_robot_without_wheels_has_no_lip() {
        let m = super::super::statics::tests::legs(None, 0., false);
        assert_eq!(climb(&m, &lip(0.7), false).unwrap(), None);
    }

    #[test]
    fn a_stiff_chassis_lies_on_the_axles_that_carry_its_mass() {
        // Three axles at 0.2, 0, -0.2. With the front one up, it lies on the front and the rear axle, or tips
        // back onto the middle and the rear if the mass is behind them.
        let (a, b) = rest(&[(0.2, 0.02), (0., 0.), (-0.2, 0.)], 0.05);
        assert!((a - 0.01).abs() < 1e-12 && (b - 0.05).abs() < 1e-12);
        let (a, b) = rest(&[(0.2, 0.02), (0., 0.02), (-0.2, 0.)], 0.05);
        assert!((a - 0.02).abs() < 1e-12 && b.abs() < 1e-12, "{a} {b}");
    }
}
