//! How fast the joints must turn when the robot moves (RC2-13, finding d).
//!
//! What touches the floor stays where it is, so against the body it moves backwards as fast as the body moves
//! forwards. For a wheel that gives `v / r`, for a leg the smallest joint speeds that carry the foot back that
//! fast. One set of equations covers both. Nothing real points exactly where it should, so a foot or wheel may slip by
//! [`SLIP`] of the way, and slips only where nothing else helps.
use super::lp::{Failure, Solution, minimise};
use super::rolling::{SLIP, treads};
use super::statics::{cross, dot};
use frob_core::mechanism::{Effort, Mechanism, Motion};
use frob_core::model::{Point, sub};

/// The hardest joint of one leg or wheel, among those that state a speed or among the others.
#[derive(Debug, Clone, PartialEq)]
pub struct Pace {
    /// The link that touches the floor.
    pub support: usize,
    /// The driven joint that uses the largest share of its speed, and that speed (rad/s or m/s).
    pub joint: usize,
    pub speed: f64,
    /// Part of the stated speed; `None` where the design states none.
    pub share: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Ways {
    /// For each support that the joints above it carry backwards: the hardest joint with a stated speed, and the hardest
    /// of those without one.
    pub moves: Vec<Pace>,
    /// Links that no joints can carry straight back: they are dragged over the floor.
    pub drags: Vec<usize>,
}

/// The largest rate of a joint, by its place among the joints of one support.
struct Cap {
    joint: usize,
    most: f64,
    /// Whether the share of this joint counts. If not, it only stays below `most`.
    counts: bool,
}

/// Joint rates that carry all points back at unit speed, with the smallest largest share of the caps that count.
/// `None` if the points would slip too much. `push` has for each point its velocity for a unit rate of each joint.
fn rates(push: &[Vec<Point>], along: Point, caps: &[Cap]) -> Result<Option<Vec<f64>>, Failure> {
    // Unknowns: each joint's rate as two parts that are not negative, the largest share, the slip of each point both
    // ways along each axis, and slacks.
    let n = push.first().map_or(0, Vec::len);
    let share = 2 * n;
    let first_slip = share + 1;
    let first_slack = first_slip + 6 * push.len();
    let width = first_slack + 2 * caps.len();
    let mut rows = Vec::new();
    let mut rhs = Vec::new();
    for (p, joints) in push.iter().enumerate() {
        for i in 0..3 {
            let mut row = vec![0.; width];
            for (c, v) in joints.iter().enumerate() {
                row[2 * c] = v[i];
                row[2 * c + 1] = -v[i];
            }
            let slip = first_slip + 2 * (3 * p + i);
            row[slip] = 1.;
            row[slip + 1] = -1.;
            rows.push(row);
            rhs.push(-along[i]);
        }
    }
    let scale = caps.iter().map(|c| c.most).fold(f64::INFINITY, f64::min);
    for (k, cap) in caps.iter().enumerate() {
        for side in 0..2 {
            let mut row = vec![0.; width];
            row[2 * cap.joint + side] = 1.;
            row[2 * cap.joint + 1 - side] = -1.;
            row[first_slack + 2 * k + side] = 1.;
            if cap.counts {
                row[share] = -cap.most / scale;
            }
            rows.push(row);
            rhs.push(if cap.counts { 0. } else { cap.most });
        }
    }
    let mut cost = vec![0.; width];
    cost[share] = 1.;
    // Dear enough that nobody slips to spare a joint.
    cost[first_slip..first_slack].fill(1e3);
    let Solution::Optimal { x, .. } = minimise(&cost, &rows, &rhs)? else {
        return Err(Failure::Inexact); // standing still and slipping is always possible
    };
    let slips = x[first_slip..first_slack].iter().sum::<f64>();
    let few = slips <= SLIP * push.len() as f64;
    Ok(few.then(|| (0..n).map(|c| x[2 * c] - x[2 * c + 1]).collect()))
}

/// The body moves along `along` (unit length) with `speed_m_s`, and does not turn.
/// Joints that two supports share are counted for each alone, so the speeds are lower bounds.
pub fn pace(m: &Mechanism, along: Point, speed_m_s: f64) -> Result<Ways, Failure> {
    if speed_m_s.is_nan() || speed_m_s <= 0. {
        return Err(Failure::NotFinite);
    }
    let mut supports: Vec<usize> = m.supports.iter().map(|s| s.link).collect();
    supports.sort_unstable();
    supports.dedup();
    let wheels = treads(m);
    let mut out = Ways::default();
    for link in supports {
        let joints: Vec<usize> = (0..m.links.len())
            .filter(|&j| {
                matches!(
                    m.links[j].motion,
                    Motion::Turn { .. } | Motion::Slide { .. }
                ) && m.carries(j, link)
            })
            .collect();
        let on_wheels = wheels.iter().filter(|t| t.link == link).map(|t| t.at);
        let mut points: Vec<Point> = on_wheels.collect();
        if points.is_empty() {
            let of = m.supports.iter().filter(|s| s.link == link);
            points = of.map(|s| s.at).collect();
        }
        // Lengths in units of the longest lever, speeds in units of the body's speed over that lever.
        let reach = joints
            .iter()
            .flat_map(|&j| {
                points.iter().map(move |&p| match m.links[j].motion {
                    Motion::Turn { at, .. } => {
                        let d = sub(p, at);
                        dot(d, d).sqrt()
                    }
                    _ => 0.,
                })
            })
            .fold(1e-6, f64::max);
        let push: Vec<Vec<Point>> = points
            .iter()
            .map(|&p| {
                let by = |&j: &usize| match m.links[j].motion {
                    Motion::Turn { axis, at } => cross(axis, sub(p, at)).map(|x| x / reach),
                    Motion::Slide { axis } => axis,
                    Motion::Free | Motion::Rigid => [0.; 3],
                };
                joints.iter().map(by).collect()
            })
            .collect();
        // In these units a joint at the speed `most` has the rate `most * lever / v`.
        let unit = |j: usize| match m.links[j].motion {
            Motion::Turn { .. } => reach / speed_m_s,
            _ => 1. / speed_m_s,
        };
        // The drives that state a speed, by their place among the joints, and those that do not.
        let driven = |stated: bool| -> Vec<(usize, usize)> {
            let of = |j: &usize| {
                m.links[*j].effort != Effort::Passive && m.links[*j].speed.is_some() == stated
            };
            let all = joints.iter().copied().enumerate();
            all.filter(|(_, j)| of(j)).collect()
        };
        let (loud, silent) = (driven(true), driven(false));
        let hardest = |rate: &[f64], of: &[(usize, usize)]| -> Option<Pace> {
            let paces = of.iter().map(|&(k, j)| {
                let speed = rate[k].abs() / unit(j);
                Pace {
                    support: link,
                    joint: j,
                    speed,
                    share: m.links[j].speed.map(|most| speed / most),
                }
            });
            let size = |p: &Pace| p.share.unwrap_or(p.speed);
            paces.max_by(|a, b| size(a).total_cmp(&size(b)))
        };
        let caps = |of: &[(usize, usize)], stretch: f64, counts: bool| -> Vec<Cap> {
            let cap = |&(joint, j): &(usize, usize)| Cap {
                joint,
                most: m.links[j].speed.unwrap_or(1.) * unit(j) * stretch,
                counts,
            };
            of.iter().map(cap).collect()
        };
        // First what the stated speeds must give even if the other joints were as fast as they like.
        let Some(rate) = rates(&push, along, &caps(&loud, 1., true))? else {
            out.drags.push(link);
            continue;
        };
        let worst = hardest(&rate, &loud);
        // Then the least that the silent ones must reach while the stated ones do no more than that.
        let share = worst.as_ref().and_then(|p| p.share).unwrap_or(0.);
        out.moves.extend(worst);
        if !silent.is_empty() {
            let mut all = caps(&loud, share.max(1.) * (1. + 1e-6), false);
            all.extend(caps(&silent, 1., true));
            let rate = rates(&push, along, &all)?.ok_or(Failure::Inexact)?;
            out.moves.extend(hardest(&rate, &silent));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::super::statics::tests::{cart, legs};
    use super::*;

    const AHEAD: Point = [1., 0., 0.];

    fn moves(m: &Mechanism, along: Point, v: f64) -> Vec<Pace> {
        let ways = pace(m, along, v).unwrap();
        assert!(ways.drags.is_empty(), "{ways:?}");
        ways.moves
    }

    #[test]
    fn a_wheel_turns_with_the_speed_over_its_radius() {
        // 0.5 m/s on 60 mm: 8.3333 rad/s. Only the two driven wheels are listed.
        let mut m = cart(0.06, 1.2, 0.1);
        let found = moves(&m, AHEAD, 0.5);
        assert_eq!(found.len(), 2);
        assert!(
            found
                .iter()
                .all(|p| (p.speed - 0.5 / 0.06).abs() < 1e-9 && p.share.is_none())
        );
        m.links[1].speed = Some(10.);
        assert!((moves(&m, AHEAD, 0.5)[0].share.unwrap() - 0.833_333_333_3).abs() < 1e-9);
    }

    #[test]
    fn a_cart_cannot_move_sideways_and_every_wheel_says_so() {
        let ways = pace(&cart(0.06, 1.2, 0.1), [0., 1., 0.], 0.5).unwrap();
        assert_eq!((ways.moves, ways.drags), (vec![], vec![1, 2, 3, 4]));
    }

    #[test]
    fn one_wheel_that_drags_leaves_the_speeds_of_the_others() {
        let mut m = cart(0.06, 1.2, 0.1);
        if let Motion::Turn { axis, .. } = &mut m.links[4].motion {
            *axis = [1., 0., 0.];
        }
        let ways = pace(&m, AHEAD, 0.5).unwrap();
        assert_eq!(ways.drags, [4]);
        let joints: Vec<usize> = ways.moves.iter().map(|p| p.joint).collect();
        assert_eq!(joints, [1, 2]);
    }

    #[test]
    fn a_wheel_may_point_a_little_beside_the_way_and_not_far() {
        for (degrees, rolls) in [(0.5f64, true), (1.5, true), (2., false), (10., false)] {
            let mut m = cart(0.06, 1.2, 0.1);
            let (s, c) = degrees.to_radians().sin_cos();
            if let Motion::Turn { axis, .. } = &mut m.links[1].motion {
                *axis = [-s, c, 0.];
            }
            let ways = pace(&m, AHEAD, 0.5).unwrap();
            assert_eq!(ways.drags.is_empty(), rolls, "{degrees}: {ways:?}");
            if rolls {
                // It rolls along its own plane and slips sideways: v / (r cos).
                let want = 0.5 / 0.06;
                assert!((ways.moves[0].speed / want - 1.).abs() < 1e-3, "{ways:?}");
            }
        }
    }

    #[test]
    fn a_silent_joint_neither_hides_nor_blames_a_stated_one() {
        // Two hip joints in one place share the 2 rad/s of a leg, as below.
        let mut m = legs(Some(5.), 0., false);
        let mut twin = m.links[1].clone();
        twin.parent = Some(1);
        m.links.insert(2, twin);
        m.links[3].parent = Some(2);
        for l in &mut m.links[4..] {
            l.parent = l.parent.map(|p| if p == 0 { 0 } else { p + 1 });
        }
        for s in &mut m.supports {
            s.link += 1;
        }
        for l in &mut m.links {
            l.speed = Some(100.);
        }
        (m.links[1].speed, m.links[2].speed) = (Some(0.5), None);
        // The slow one does 0.5 rad/s and no more, so the silent one must reach 1.5.
        let found: Vec<Pace> = moves(&m, AHEAD, 0.6)
            .into_iter()
            .filter(|p| p.support == 3)
            .collect();
        let [stated, silent] = &found[..] else {
            panic!("{found:?}")
        };
        assert!(stated.share.unwrap() <= 1. + 1e-6, "{found:?}");
        assert_eq!((silent.share, silent.joint), (None, 2));
        assert!((silent.speed - 1.5).abs() < 1e-5, "{found:?}");
    }

    #[test]
    fn a_leg_moves_its_foot_with_the_only_pair_of_speeds_that_keeps_its_height() {
        // Hip at (0, 0.3), knee at (0.1, 0.15), foot at (0, 0), rates a and b about +y.
        // Velocity of a point d = (x, z) from an axis: rate * (z, -x).
        //   along x: a * (-0.3) + b * (-0.15) = -v        up: a * 0 + b * 0.1 = 0
        // so b = 0 and a = v / 0.3.
        let found = moves(&legs(Some(5.), 0., false), AHEAD, 0.6);
        assert_eq!(found.len(), 4);
        for p in &found {
            assert!((p.speed - 2.).abs() < 1e-9, "{p:?}");
            assert_eq!(p.support, p.joint + 1, "the hip does the work: {p:?}");
        }
        // With the foot 0.1 m ahead, right below the knee: up gives a * (-0.1) + b * 0 = 0, so a = 0 and
        // b = v / 0.15.
        let found = moves(&legs(Some(5.), 0.1, false), AHEAD, 0.6);
        for p in &found {
            assert!((p.speed - 4.).abs() < 1e-9, "{p:?}");
            assert_eq!(p.support, p.joint, "now the knee does: {p:?}");
        }
    }

    #[test]
    fn of_several_ways_the_one_that_spares_the_slowest_joint_is_taken() {
        // A third joint at the hip's place shares the hip's work: two joints with speeds 1 and 3 give 4 together.
        let mut m = legs(Some(5.), 0., false);
        let mut twin = m.links[1].clone();
        m.links[1].speed = Some(1.);
        twin.speed = Some(3.);
        twin.parent = Some(1);
        // Append it between the thigh and its shank by making it the thigh's child and the shank's parent.
        m.links.insert(2, twin);
        m.links[3].parent = Some(2);
        for l in &mut m.links[4..] {
            l.parent = l.parent.map(|p| if p == 0 { 0 } else { p + 1 });
        }
        for s in &mut m.supports {
            s.link += 1;
        }
        for l in &mut m.links {
            l.speed = l.speed.or(Some(100.));
        }
        // 2 rad/s are needed; shares are equal at 2 / 4.
        let first = &moves(&m, AHEAD, 0.6)[0];
        assert!((first.share.unwrap() - 0.5).abs() < 1e-9, "{first:?}");
    }
}
