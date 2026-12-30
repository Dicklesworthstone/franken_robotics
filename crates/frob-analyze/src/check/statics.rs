//! Can a robot stand still on a slope, and how much torque does that take (RC2-13, findings b and c)?
//!
//! Four questions, each a weaker demand than the next, so that the first "no" names the cause:
//! with every joint locked and enough grip, does it tip; with the joints as they are, does it roll away;
//! with the floor's friction, does it slip; and with the drives' limits, is it strong enough?
//! Contact forces are free to push against each other. The friction cone is a polygon around the round cone,
//! so "no" is certain, and "yes" can be too friendly by at most 2 % of the friction coefficient.
use super::lp::{Failure, Solution, minimise};
use super::rolling::Moving;
use frob_core::mechanism::{Effort, Mechanism, Motion, Support};
use frob_core::model::{Point, add, sub};
use std::f64::consts::{PI, TAU};

/// Sides of the friction polygon. 1/cos(pi/16) = 1.0196.
const SIDES: usize = 16;
/// Supports closer to a line than this do not hold a robot upright across it.
pub(super) const NARROW_M: f64 = 1e-3;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ground {
    pub gravity_m_s2: f64,
    pub slope_rad: f64,
    /// Direction of the climb in the robot's frame, from its x axis.
    pub uphill_rad: f64,
    pub friction: f64,
}

impl Ground {
    /// Gravity as the robot feels it: the floor stays flat, and the pull tilts.
    fn pull(&self) -> Point {
        let (s, c) = self.slope_rad.sin_cos();
        let (v, u) = self.uphill_rad.sin_cos();
        [-s * u, -s * v, -c].map(|x| x * self.gravity_m_s2)
    }
}

/// How the supports hold the robot up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Base {
    /// They span an area.
    Stands,
    /// They lie on one line, with this direction: two wheels side by side. Control keeps it up.
    Balances(Point),
    /// They are one point.
    Poised,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Joint {
    pub link: usize,
    pub torque: f64,
    /// Part of the stated limit; none if the design states no limit.
    pub share: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Stand {
    /// Joint efforts for the contact forces whose worst share is lowest. Above 1 the drives are too weak.
    ///
    /// A drive without a stated limit has no share. Its effort is the least that will do while the others stay within
    /// their limits, or within the worst share if that is above 1.
    Holds {
        worst_share: Option<f64>,
        joints: Vec<Joint>,
    },
    Tips,
    /// A joint without a drive cannot be held at any friction.
    RollsAway,
    Slips,
}

pub(super) fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub(super) fn cross(a: Point, b: Point) -> Point {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// Convex hull in the floor plane, counter-clockwise, without points on its edges.
pub(super) fn hull(points: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let mut p = points.to_vec();
    p.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    p.dedup();
    if p.len() < 3 {
        return p;
    }
    let turn = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| {
        (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
    };
    let chain = |points: &mut dyn Iterator<Item = [f64; 2]>| {
        let mut out: Vec<[f64; 2]> = Vec::new();
        for q in points {
            while out.len() >= 2 && turn(out[out.len() - 2], out[out.len() - 1], q) <= 0. {
                out.pop();
            }
            out.push(q);
        }
        out.pop();
        out
    };
    let mut lower = chain(&mut p.iter().copied());
    lower.extend(chain(&mut p.iter().rev().copied()));
    lower
}

/// The supports' shape on the floor. `None` if nothing touches it.
pub fn base(m: &Mechanism) -> Option<Base> {
    let points: Vec<_> = m.supports.iter().map(|s| [s.at[0], s.at[1]]).collect();
    let first = *points.first()?;
    let far = |from: [f64; 2]| {
        points
            .iter()
            .copied()
            .max_by(|a, b| {
                let d = |p: &[f64; 2]| (p[0] - from[0]).hypot(p[1] - from[1]);
                d(a).total_cmp(&d(b))
            })
            .unwrap_or(from)
    };
    let a = far(first);
    let b = far(a);
    let length = (b[0] - a[0]).hypot(b[1] - a[1]);
    if length < NARROW_M {
        return Some(Base::Poised);
    }
    let along = [(b[0] - a[0]) / length, (b[1] - a[1]) / length];
    let off = |p: &[f64; 2]| along[0] * (p[1] - a[1]) - along[1] * (p[0] - a[0]);
    let (low, high) = points
        .iter()
        .map(off)
        .fold((0f64, 0f64), |(l, h), d| (l.min(d), h.max(d)));
    Some(if high - low < NARROW_M {
        Base::Balances([along[0], along[1], 0.])
    } else {
        Base::Stands
    })
}

/// The steepest climb in direction `uphill_rad` before the locked robot tips over, from its support area.
/// `None` where the supports span no area, or where it never tips that way.
pub fn tipping_slope(m: &Mechanism, uphill_rad: f64) -> Option<f64> {
    tipping(m, uphill_rad).map(|(slope, _)| slope)
}

/// [`tipping_slope`] with the links that the robot then stands on, those along the edge it tips over.
///
/// Below zero the weight lies beyond that edge and the robot falls on a flat floor, whichever way it faces.
/// The angle is then the one straight across the edge.
pub fn tipping(m: &Mechanism, uphill_rad: f64) -> Option<(f64, Vec<usize>)> {
    if base(m)? != Base::Stands {
        return None;
    }
    let c = m.center();
    let floor = m.supports.iter().map(|s| s.at[2]).sum::<f64>() / m.supports.len() as f64;
    let height = c[2] - floor;
    let corners = hull(
        &m.supports
            .iter()
            .map(|s| [s.at[0], s.at[1]])
            .collect::<Vec<_>>(),
    );
    let down = [-uphill_rad.cos(), -uphill_rad.sin()];
    let mut least = (f64::INFINITY, [0.; 2], [0.; 2]);
    for (i, a) in corners.iter().enumerate() {
        let b = corners[(i + 1) % corners.len()];
        let edge = [b[0] - a[0], b[1] - a[1]];
        let length = edge[0].hypot(edge[1]);
        let outward = [edge[1] / length, -edge[0] / length];
        let room = outward[0] * (a[0] - c[0]) + outward[1] * (a[1] - c[1]);
        let toward = outward[0] * down[0] + outward[1] * down[1];
        if toward <= 1e-12 {
            continue;
        }
        let tilt = room / height / if room < 0. { 1. } else { toward };
        if tilt < least.0 {
            least = (tilt, *a, outward);
        }
    }
    let (slope, on, outward) = least;
    let along = |s: &&Support| {
        (outward[0] * (s.at[0] - on[0]) + outward[1] * (s.at[1] - on[1])).abs() < 1e-6
    };
    let mut over: Vec<usize> = m.supports.iter().filter(along).map(|s| s.link).collect();
    over.sort_unstable();
    over.dedup();
    slope.is_finite().then(|| (slope.atan(), over))
}

/// Eight headings, and those that point straight across an edge of the support area, where a robot tips first.
pub fn uphill_headings(m: &Mechanism) -> Vec<f64> {
    let mut out: Vec<f64> = (0..8).map(|k| f64::from(k) * PI / 4.).collect();
    if base(m) == Some(Base::Stands) {
        let corners = hull(
            &m.supports
                .iter()
                .map(|s| [s.at[0], s.at[1]])
                .collect::<Vec<_>>(),
        );
        for (i, a) in corners.iter().enumerate() {
            let b = corners[(i + 1) % corners.len()];
            // The outward normal points downhill.
            let up = (a[0] - b[0]).atan2(b[1] - a[1]) + PI;
            let up = up.rem_euclid(TAU);
            if out
                .iter()
                .all(|h| (h - up).sin().abs() > 1e-9 || (h - up).cos() < 0.)
            {
                out.push(up);
            }
        }
    }
    out
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Joints {
    Locked,
    /// Drives as strong as they need to be.
    Held,
    /// The worst share of a stated limit is as low as it can be.
    Limited,
    /// The stated drives stay within this many times their limits, and the largest effort of the others is as low as
    /// it can be.
    Silent(f64),
}

/// Links on a joint without a drive that touch nothing and whose weight is not on that joint: they swing or slide away from
/// where the start pose has them, and take the robot's centre of mass along.
pub fn swinging(m: &Mechanism) -> Vec<usize> {
    let loose = |i: &usize| {
        let own = &m.links[*i];
        if own.effort != Effort::Passive || m.supports.iter().any(|s| m.carries(*i, s.link)) {
            return false;
        }
        let (mut mass, mut sum) = (0., [0.; 3]);
        for l in (0..m.links.len()).filter(|&l| m.carries(*i, l)) {
            mass += m.links[l].mass_kg;
            sum = add(sum, m.links[l].center.map(|x| x * m.links[l].mass_kg));
        }
        match own.motion {
            Motion::Slide { .. } => mass > 0.,
            Motion::Turn { axis, at } if mass > 0. => {
                let arm = cross(axis, sub(sum.map(|x| x / mass), at));
                dot(arm, arm).sqrt() > NARROW_M
            }
            _ => false,
        }
    };
    (0..m.links.len()).filter(loose).collect()
}

/// The largest efforts of a drive backwards and forwards, where the robot states them.
fn limits(m: &Mechanism, joint: usize) -> Option<[f64; 2]> {
    let most = m.links[joint].effort.most()?;
    // Defect: a drive is taken for half as strong as it is.
    if frob_core::planted!(crate::planted::CATALOG, "nc-2894") {
        return Some(most.map(|x| x / 2.));
    }
    Some(most)
}

/// Contact forces and joint efforts that keep the robot at rest, or `None` if there are none.
/// For a robot under way pass [`under_way`](super::rolling::under_way), whose turning joints have no friction to lean on,
/// and what changes.
pub(super) fn balance(
    m: &Mechanism,
    ground: &Ground,
    friction: Option<f64>,
    joints: Joints,
    under_way: &Moving,
) -> Result<Option<(f64, Vec<Joint>)>, Failure> {
    let pull = ground.pull();
    let com = m.center();
    let weight = m.mass_kg() * ground.gravity_m_s2;
    let reach = m
        .supports
        .iter()
        .map(|s| {
            let d = sub(s.at, com);
            dot(d, d).sqrt()
        })
        .fold(0., f64::max);
    if !(weight > 0. && reach > 0.) {
        return Err(Failure::Shape);
    }
    // Each column is one direction a support can push in. Every such force has a normal part of one weight.
    let (up, right) = {
        let (v, u) = ground.uphill_rad.sin_cos();
        ([u, v, 0.], [v, -u, 0.])
    };
    let directions = |normal: Point| -> Vec<Point> {
        // Two directions in the contact plane, the first one up the slope as far as the plane allows.
        let flat = |a: Point| {
            let inside: Point = std::array::from_fn(|i| a[i] - dot(a, normal) * normal[i]);
            let long = dot(inside, inside).sqrt();
            (long > 1e-6).then(|| inside.map(|x| x / long))
        };
        let along = flat(up).or_else(|| flat(right)).unwrap_or(up);
        let across = cross(normal, along);
        let mix = |n: f64, a: f64, b: f64| -> Point {
            std::array::from_fn(|i| n * normal[i] + a * along[i] + b * across[i])
        };
        match friction {
            Some(mu) => {
                let wide = mu / (PI / SIDES as f64).cos();
                (0..SIDES)
                    .map(|k| {
                        // A side of the polygon, not a corner, faces up and down the slope.
                        let a = (k as f64 + 0.5) * TAU / SIDES as f64;
                        mix(1., wide * a.cos(), wide * a.sin())
                    })
                    .collect()
            }
            None => vec![
                mix(1., 0., 0.),
                mix(0., 1., 0.),
                mix(0., -1., 0.),
                mix(0., 0., 1.),
                mix(0., 0., -1.),
            ],
        }
    };
    let pushes: Vec<(usize, Point, Point)> = m
        .supports
        .iter()
        .enumerate()
        .flat_map(|(i, s)| {
            let ways = if under_way.dragged.contains(&i) {
                // The floor brakes it against the way of the robot.
                let brakes = |k: usize| s.normal[k] - ground.friction * up[k];
                vec![std::array::from_fn(brakes)]
            } else {
                directions(s.normal)
            };
            ways.into_iter().map(move |d| (s.link, s.at, d))
        })
        .collect();
    let mut rows: Vec<Vec<f64>> = Vec::new();
    let mut rhs = Vec::new();
    // Forces, in weights.
    for axis in 0..3 {
        rows.push(pushes.iter().map(|(_, _, d)| d[axis]).collect());
        rhs.push(-pull[axis] / ground.gravity_m_s2);
    }
    // Moments about the centre of mass, in weights times reach. A robot that balances on a line or a point
    // settles the moments across it by leaning, so they are no condition on the contact forces.
    let axes: Vec<Point> = match base(m).ok_or(Failure::Shape)? {
        Base::Stands => vec![[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
        Base::Balances([x, y, _]) => vec![[-y, x, 0.], [0., 0., 1.]],
        Base::Poised => vec![[0., 0., 1.]],
    };
    // Torque about `axis` that turns the wheels ever faster that hang from `joint`, in weights times reach.
    let spun = |axis: Point, joint: usize| -> f64 {
        let wheels = under_way.turning.iter();
        let one = |&(j, faster, _): &(usize, f64, f64)| match m.links[j].motion {
            Motion::Turn { axis: own, .. } if m.carries(joint, j) => dot(axis, own) * faster,
            _ => 0.,
        };
        wheels.map(one).sum::<f64>() / (weight * reach)
    };
    for axis in axes {
        rows.push(
            pushes
                .iter()
                .map(|(_, at, d)| dot(axis, cross(sub(*at, com), *d)) / reach)
                .collect(),
        );
        // Nothing but the floor turns the wheels ever faster.
        rhs.push(spun(axis, 0));
    }
    let moving: Vec<usize> = if joints == Joints::Locked {
        Vec::new()
    } else {
        // What hangs from a joint without a drive and touches nothing asks for nothing there. Whether its weight stays where
        // it is, is for [`swinging`] to say.
        let counts = |i: usize| {
            m.links[i].effort != Effort::Passive || m.supports.iter().any(|s| m.carries(i, s.link))
        };
        (0..m.links.len())
            .filter(|&i| {
                matches!(
                    m.links[i].motion,
                    Motion::Turn { .. } | Motion::Slide { .. }
                ) && counts(i)
            })
            .collect()
    };
    // One equation per joint: what hangs from it, what the floor does to that, and the drive.
    for &j in &moving {
        let part = |link: usize, at: Point, force: Point| {
            if !m.carries(j, link) {
                return 0.;
            }
            match m.links[j].motion {
                Motion::Turn { axis, at: pivot } => dot(axis, cross(sub(at, pivot), force)) / reach,
                Motion::Slide { axis } => dot(axis, force),
                Motion::Free | Motion::Rigid => 0.,
            }
        };
        // Defect: the floor turns the last joint the wrong way, and the weight of its link does not.
        let turned =
            Some(&j) == moving.last() && frob_core::planted!(crate::planted::CATALOG, "nc-2895");
        let way = if turned { -1. } else { 1. };
        rows.push(
            pushes
                .iter()
                .map(|&(l, at, d)| way * part(l, at, d))
                .collect(),
        );
        let hangs = (0..m.links.len())
            .map(|l| {
                let load = pull.map(|x| x * m.links[l].mass_kg / weight);
                part(l, m.links[l].center, load)
            })
            .sum::<f64>();
        let faster = match m.links[j].motion {
            Motion::Turn { axis, .. } => spun(axis, j),
            _ => 0.,
        };
        let own = under_way.turning.iter().filter(|t| t.0 == j);
        let lost = own.map(|t| t.2).sum::<f64>() / (weight * reach);
        rhs.push(faster + lost - hangs);
    }
    let first_joint_row = rows.len() - moving.len();
    let scale = |j: usize| match m.links[j].motion {
        Motion::Slide { .. } => weight,
        _ => weight * reach,
    };
    // Drive efforts in both directions, and the share that the most loaded drive uses.
    let driven: Vec<usize> = moving
        .iter()
        .copied()
        .filter(|&j| m.links[j].effort != Effort::Passive)
        .collect();
    // Each with the largest efforts, and whether its share counts. One that does not count stays below them.
    let caps: Vec<(usize, [f64; 2], bool)> = driven
        .iter()
        .enumerate()
        .filter_map(|(k, &j)| {
            let most = limits(m, j).map(|most| most.map(|x| x / scale(j)));
            match (joints, most) {
                (Joints::Limited, Some(most)) => Some((k, most, true)),
                (Joints::Silent(times), Some(most)) => Some((k, most.map(|x| x * times), false)),
                (Joints::Silent(_), None) => Some((k, [1.; 2], true)),
                _ => None,
            }
        })
        .collect();
    // Dry friction takes part of the load off a joint at rest, whether it has a drive or not.
    let rubbing: Vec<(usize, f64)> = moving
        .iter()
        .enumerate()
        .filter(|&(_, &j)| m.links[j].friction > 0.)
        .map(|(row, &j)| (first_joint_row + row, m.links[j].friction / scale(j)))
        .collect();
    let (drives, share) = (pushes.len(), pushes.len() + 2 * driven.len());
    let first_rub = share + 1 + caps.len();
    let first_stop = first_rub + 3 * rubbing.len();
    let width = first_stop + 2 * moving.len();
    for r in &mut rows {
        r.resize(width, 0.);
    }
    for (k, &j) in driven.iter().enumerate() {
        let row = first_joint_row + moving.iter().position(|&i| i == j).ok_or(Failure::Shape)?;
        // A drive that gives nothing one way has no effort that way, however much is asked.
        let [back, forth] = m.links[j].effort.most().unwrap_or([1.; 2]);
        rows[row][drives + 2 * k] = f64::from(u8::from(forth > 0.));
        rows[row][drives + 2 * k + 1] = -f64::from(u8::from(back > 0.));
    }
    for (row, &j) in moving.iter().enumerate() {
        let [low, high] = m.links[j].stops;
        rows[first_joint_row + row][first_stop + 2 * row] = f64::from(u8::from(low));
        rows[first_joint_row + row][first_stop + 2 * row + 1] = -f64::from(u8::from(high));
    }
    for (slack, &(k, [back, forth], counts)) in caps.iter().enumerate() {
        let strongest = back.max(forth);
        if !(back >= 0. && forth >= 0. && strongest > 0. && strongest.is_finite()) {
            return Err(Failure::NotFinite);
        }
        let per = |most: f64| if most > 0. { 1. / most } else { 0. };
        // effort / limit + slack = share
        let mut r = vec![0.; width];
        r[drives + 2 * k] = per(forth);
        r[drives + 2 * k + 1] = per(back);
        r[share + 1 + slack] = 1.;
        if counts {
            r[share] = -1.;
        }
        // Large coefficients of a weak drive would drown the tolerance.
        let by = per(forth).max(per(back)).max(1.);
        rows.push(r.into_iter().map(|v| v / by).collect());
        rhs.push(if counts { 0. } else { 1. / by });
    }
    for (k, &(row, most)) in rubbing.iter().enumerate() {
        if !most.is_finite() {
            return Err(Failure::NotFinite);
        }
        let at = first_rub + 3 * k;
        rows[row][at] = 1.;
        rows[row][at + 1] = -1.;
        // |friction| + slack = its most
        let by = most.max(1.);
        let mut r = vec![0.; width];
        r[at..at + 3].fill(1. / by);
        rows.push(r);
        rhs.push(most / by);
    }
    let mut cost = vec![0.; width];
    cost[share] = 1.;
    let Solution::Optimal { x, value } = minimise(&cost, &rows, &rhs)? else {
        return Ok(None);
    };
    let found = driven
        .iter()
        .enumerate()
        .map(|(k, &j)| {
            let torque = (x[drives + 2 * k] - x[drives + 2 * k + 1]) * scale(j);
            let of = |[back, forth]: [f64; 2]| if torque < 0. { back } else { forth };
            let share = |most: f64| {
                if torque == 0. {
                    0.
                } else {
                    torque.abs() / most
                }
            };
            Joint {
                link: j,
                torque,
                share: limits(m, j).map(|most| share(of(most))),
            }
        })
        .collect();
    Ok(Some((value, found)))
}

/// Whether and how the robot stays at rest.
pub fn stand(m: &Mechanism, ground: &Ground) -> Result<Stand, Failure> {
    hold(m, ground, &Moving::default())
}

/// [`stand`] for a robot under way, seen from the robot. Pass it as [`under_way`](super::rolling::under_way).
pub fn hold(m: &Mechanism, ground: &Ground, under_way: &Moving) -> Result<Stand, Failure> {
    let grip = Some(ground.friction);
    if balance(m, ground, None, Joints::Locked, under_way)?.is_none() {
        return Ok(Stand::Tips);
    }
    if balance(m, ground, None, Joints::Held, under_way)?.is_none() {
        return Ok(Stand::RollsAway);
    }
    let Some((worst, mut joints)) = balance(m, ground, grip, Joints::Limited, under_way)? else {
        return Ok(Stand::Slips);
    };
    let limited = joints.iter().any(|j| j.share.is_some());
    if joints.iter().any(|j| j.share.is_none()) {
        let times = worst.max(1.) * (1. + 1e-6);
        let (_, least) =
            balance(m, ground, grip, Joints::Silent(times), under_way)?.ok_or(Failure::Inexact)?;
        for (j, l) in joints.iter_mut().zip(least) {
            if j.share.is_none() {
                *j = l;
            }
        }
    }
    Ok(Stand::Holds {
        worst_share: limited.then_some(worst),
        joints,
    })
}

/// Halves the interval from a value that holds to one that does not until it is `fine` wide, and returns the
/// last value that holds. Right at the border rounding can spoil an answer; there the search ends early.
pub(super) fn border(
    mut holds: f64,
    mut fails: f64,
    fine: f64,
    mut ask: impl FnMut(f64) -> Result<bool, Failure>,
) -> Result<f64, Failure> {
    let near = (fails - holds).abs() * 1e-3;
    while (fails - holds).abs() > fine {
        let middle = (holds + fails) / 2.;
        match ask(middle) {
            Ok(true) => holds = middle,
            Ok(false) => fails = middle,
            Err(Failure::Inexact) if (fails - holds).abs() <= near => break,
            Err(e) => return Err(e),
        }
    }
    Ok(holds)
}

/// The least friction that holds the robot, to one part in ten thousand; `None` above `most`.
pub fn friction_needed(m: &Mechanism, ground: &Ground, most: f64) -> Result<Option<f64>, Failure> {
    let still = Moving::default();
    let holds = |mu: f64| Ok(balance(m, ground, Some(mu), Joints::Held, &still)?.is_some());
    if !holds(most)? {
        return Ok(None);
    }
    if holds(0.)? {
        return Ok(Some(0.));
    }
    border(most, 0., 1e-4 * most, holds).map(Some)
}

#[cfg(test)]
#[path = "statics_tests.rs"]
pub(super) mod tests;
