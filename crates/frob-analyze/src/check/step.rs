//! Legs that carry more than their share, and a foot on a step (RC2-13, findings c and e).
use super::lp::Failure;
use super::statics::{Ground, Stand, cross, dot, hull, stand};
use frob_core::mechanism::{Mechanism, Motion, Support};
use frob_core::model::{Point, add, sub};

/// Links that stand on the floor without a wheel, each with its points.
pub fn feet(m: &Mechanism) -> Vec<usize> {
    let mut out: Vec<usize> = m
        .supports
        .iter()
        .filter(|s| s.wheel_radius_m.is_none())
        .map(|s| s.link)
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// How far the weight is beside the area or line on which these points stand, seen from above. Inside the area it
/// is minus the distance to the nearest edge.
fn beside(points: &[Point], weight: Point) -> f64 {
    let corners = hull(&points.iter().map(|p| [p[0], p[1]]).collect::<Vec<_>>());
    let n = corners.len();
    let mut inside = n >= 3;
    let mut least = f64::INFINITY;
    for (i, a) in corners.iter().enumerate() {
        let b = corners[(i + 1) % n];
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let (px, py) = (weight[0] - a[0], weight[1] - a[1]);
        inside &= dx * py - dy * px >= 0.;
        let long = dx * dx + dy * dy;
        let part = if long > 0. {
            ((px * dx + py * dy) / long).clamp(0., 1.)
        } else {
            0.
        };
        least = least.min((px - part * dx).hypot(py - part * dy));
    }
    if inside { -least } else { least }
}

/// Two halves of the feet carry the body in turn, as in a trot or a tripod gait. Of all ways to split the feet
/// this takes the one that keeps the weight nearest to both halves, and gives the half that needs more. What the
/// weight tips about the line of one half the other half brings back, so that moment is left out.
/// `None` if a half cannot hold the body even so.
pub fn half_of_the_feet(
    m: &Mechanism,
    ground: &Ground,
) -> Result<Option<(Vec<usize>, Stand)>, Failure> {
    let feet = feet(m);
    if !(2..=10).contains(&feet.len()) {
        return Ok(None);
    }
    let weight = m.center();
    let side = |mask: u32, up: u32| -> Vec<usize> {
        (0..feet.len())
            .filter(|i| mask >> i & 1 == up)
            .map(|i| feet[i])
            .collect()
    };
    let gap = |down: &[usize]| {
        let points: Vec<Point> = m
            .supports
            .iter()
            .filter(|s| down.contains(&s.link))
            .map(|s| s.at)
            .collect();
        beside(&points, weight)
    };
    // Of an even number the first foot is always in the first half, so that no split comes twice.
    let odd = feet.len() % 2 == 1;
    let mut splits: Vec<(f64, u32)> = (0u32..1 << feet.len())
        .filter(|mask| odd || mask & 1 == 1)
        .filter(|mask| mask.count_ones() as usize == feet.len().div_ceil(2))
        .map(|mask| (gap(&side(mask, 1)).max(gap(&side(mask, 0))), mask))
        .collect();
    let least = splits.iter().map(|s| s.0).fold(f64::INFINITY, f64::min);
    splits.retain(|s| s.0 <= least + 1e-6);
    let mut best: Option<(f64, Vec<usize>, Stand)> = None;
    'split: for (_, mask) in splits {
        let mut harder: Option<(f64, Vec<usize>, Stand)> = None;
        for down in [side(mask, 1), side(mask, 0)] {
            let mut lifted = m.clone();
            lifted
                .supports
                .retain(|s| s.wheel_radius_m.is_some() || down.contains(&s.link));
            let held = stand(&lifted, ground)?;
            let Stand::Holds { worst_share, .. } = &held else {
                continue 'split;
            };
            let share = worst_share.unwrap_or(0.);
            if harder.as_ref().is_none_or(|(s, _, _)| share > s + 1e-9) {
                harder = Some((share, down, held));
            }
        }
        if let Some(h) = harder
            && best.as_ref().is_none_or(|(s, _, _)| h.0 < s - 1e-9)
        {
            best = Some(h);
        }
    }
    Ok(best.map(|(_, down, held)| (down, held)))
}

fn turn_about(axis: Point, angle: f64, p: Point) -> Point {
    let (s, c) = angle.sin_cos();
    let (along, side) = (dot(axis, p) * (1. - c), cross(axis, p));
    std::array::from_fn(|i| p[i] * c + side[i] * s + axis[i] * along)
}

/// Turns or slides one joint with everything it carries.
fn move_joint(m: &mut Mechanism, joint: usize, by: f64) {
    let motion = m.links[joint].motion;
    let place = |p: Point| match motion {
        Motion::Turn { axis, at } => add(at, turn_about(axis, by, sub(p, at))),
        Motion::Slide { axis } => add(p, axis.map(|x| x * by)),
        Motion::Free | Motion::Rigid => p,
    };
    let turn = |v: Point| match motion {
        Motion::Turn { axis, .. } => turn_about(axis, by, v),
        _ => v,
    };
    if by != 0. {
        m.links[joint].stops = [false; 2]; // it has left them, or runs into them
    }
    let carried: Vec<bool> = (0..m.links.len()).map(|l| m.carries(joint, l)).collect();
    for (l, link) in m.links.iter_mut().enumerate() {
        if !carried[l] {
            continue;
        }
        link.center = place(link.center);
        // R I R^T, column by column.
        let [xx, yy, zz, xy, xz, yz] = link.inertia;
        let half = [[xx, xy, xz], [xy, yy, yz], [xz, yz, zz]].map(turn);
        let full: [Point; 3] = std::array::from_fn(|i| turn([half[0][i], half[1][i], half[2][i]]));
        link.inertia = [
            full[0][0], full[1][1], full[2][2], full[0][1], full[0][2], full[1][2],
        ];
        match &mut link.motion {
            Motion::Turn { axis, at } => {
                *axis = turn(*axis);
                *at = place(*at);
            }
            Motion::Slide { axis } => *axis = turn(*axis),
            Motion::Free | Motion::Rigid => {}
        }
    }
    for s in &mut m.supports {
        if carried[s.link] {
            s.at = place(s.at);
        }
    }
}

/// The robot with one foot `height_m` higher and everything else as it was. `None` if the leg cannot reach it.
/// The foot then presses with the middle of its points, because it need not lie flat.
pub fn foot_raised(m: &Mechanism, foot: usize, height_m: f64) -> Option<Mechanism> {
    // No joint of a leg that is stretched straight down moves its foot up at first, so such a leg starts a little bent.
    const BENT_RAD: f64 = 1e-3;
    raised(m, foot, height_m, 0.).or_else(|| raised(m, foot, height_m, BENT_RAD))
}

fn raised(m: &Mechanism, foot: usize, height_m: f64, bent_rad: f64) -> Option<Mechanism> {
    let points: Vec<Point> = m
        .supports
        .iter()
        .filter(|s| s.link == foot)
        .map(|s| s.at)
        .collect();
    let middle: Point =
        std::array::from_fn(|i| points.iter().map(|p| p[i]).sum::<f64>() / points.len() as f64);
    let normal = m.supports.iter().find(|s| s.link == foot)?.normal;
    let mut pose = m.clone();
    pose.supports.retain(|s| s.link != foot);
    pose.supports.push(Support {
        link: foot,
        at: middle,
        normal,
        wheel_radius_m: None,
    });
    let last = pose.supports.len() - 1;
    let joints: Vec<usize> = (0..m.links.len())
        .filter(|&j| {
            matches!(
                m.links[j].motion,
                Motion::Turn { .. } | Motion::Slide { .. }
            ) && m.carries(j, foot)
        })
        .collect();
    let size = {
        let d = sub(middle, m.center());
        dot(d, d).sqrt().max(1e-3)
    };
    let goal = add(middle, [0., 0., height_m]);
    if bent_rad != 0. {
        for &j in &joints {
            if let Motion::Turn { .. } = pose.links[j].motion {
                let away = if pose.links[j].stops[1] { -1. } else { 1. };
                move_joint(&mut pose, j, away * bent_rad);
            }
        }
    }
    // Damped least squares in small steps along the way up, so that the knee keeps its side.
    const STAGES: usize = 20;
    for stage in 1..=STAGES {
        let part = stage as f64 / STAGES as f64;
        let aim: Point = std::array::from_fn(|i| middle[i] + part * (goal[i] - middle[i]));
        for _ in 0..30 {
            let at = pose.supports[last].at;
            let miss = sub(aim, at);
            if dot(miss, miss).sqrt() < 1e-9 * size {
                break;
            }
            let columns: Vec<Point> = joints
                .iter()
                .map(|&j| match pose.links[j].motion {
                    Motion::Turn { axis, at: pin } => cross(axis, sub(at, pin)),
                    Motion::Slide { axis } => axis,
                    Motion::Free | Motion::Rigid => [0.; 3],
                })
                .collect();
            // (J J^T + d^2) y = miss, step = J^T y
            let mut a = [[0.; 3]; 3];
            for (r, row) in a.iter_mut().enumerate() {
                for (c, v) in row.iter_mut().enumerate() {
                    *v = columns.iter().map(|k| k[r] * k[c]).sum();
                }
                row[r] += 1e-8 * size * size;
            }
            let y = solve3(a, miss)?;
            for (&j, k) in joints.iter().zip(&columns) {
                move_joint(&mut pose, j, dot(*k, y).clamp(-0.3, 0.3));
            }
        }
    }
    let miss = sub(goal, pose.supports[last].at);
    (dot(miss, miss).sqrt() < 1e-6 * size).then_some(pose)
}

fn solve3(a: [Point; 3], b: Point) -> Option<Point> {
    let det = dot(a[0], cross(a[1], a[2]));
    if det == 0. || !det.is_finite() {
        return None;
    }
    // Symmetric, so its rows are its columns.
    Some([
        dot(b, cross(a[1], a[2])) / det,
        dot(a[0], cross(b, a[2])) / det,
        dot(a[0], cross(a[1], b)) / det,
    ])
}

#[cfg(test)]
mod tests {
    use super::super::statics::tests::{G, ground, legs};
    use super::*;

    #[test]
    fn two_diagonal_legs_carry_twice_what_four_do() {
        // On ice, feet under the hips: 12 g / 2 * 0.1 m at the knee instead of 12 g / 4 * 0.1 m.
        let m = legs(Some(5.), 0., false);
        let (down, held) = half_of_the_feet(&m, &ground(0., 0., 0.)).unwrap().unwrap();
        // Feet on 2, 4, 6, 8: front left with rear right, or the other pair.
        assert!(down == [2, 8] || down == [4, 6], "{down:?}");
        let Stand::Holds { worst_share, .. } = held else {
            panic!()
        };
        assert!(
            (worst_share.unwrap() - 12. * G / 2. * 0.1 / 5.).abs() < 1e-6,
            "{worst_share:?}"
        );
    }

    #[test]
    fn a_weight_beside_the_diagonals_still_trots_on_the_diagonals() {
        // 50 mm ahead of the middle, both diagonals pass within 0.05 * sin(atan(0.1 / 0.2)) = 22 mm of it, and
        // the front and the rear pair within 150 and 250 mm.
        let mut m = legs(Some(5.), 0., false);
        m.links[0].center[0] = 0.05;
        let (down, _) = half_of_the_feet(&m, &ground(0., 0., 0.7)).unwrap().unwrap();
        assert!(down == [2, 8] || down == [4, 6], "{down:?}");
        let d = beside(&[[0.2, 0.1, 0.], [-0.2, -0.1, 0.]], [0.05, 0., 0.]);
        assert!((d - 0.05 * (0.5f64).atan().sin()).abs() < 1e-12, "{d}");
    }

    #[test]
    fn six_legs_go_in_two_tripods() {
        let mut m = legs(Some(5.), 0., false);
        // A third pair of legs in the middle: copies of the first pair, moved back by 0.2 m.
        for i in 1..=4 {
            let mut l = m.links[i].clone();
            l.center[0] -= 0.2;
            if let Motion::Turn { at, .. } = &mut l.motion {
                at[0] -= 0.2;
            }
            l.parent = l.parent.map(|p| if p == 0 { 0 } else { p + 8 });
            m.links.push(l);
        }
        for (link, y) in [(10, 0.1), (12, -0.1)] {
            let mut s = m.supports[0];
            (s.link, s.at) = (link, [0., y, 0.]);
            m.supports.push(s);
        }
        // Feet: front left 2, front right 4, rear left 6, rear right 8, middle left 10, middle right 12.
        let (down, held) = half_of_the_feet(&m, &ground(0., 0., 0.)).unwrap().unwrap();
        assert!(down == [2, 6, 12] || down == [4, 8, 10], "{down:?}");
        // Forces on a tripod: front a, rear a, middle b with 2 a = b (moment about x) and 2 a + b = W, so the
        // middle leg carries half of the weight on its own.
        let Stand::Holds { worst_share, .. } = held else {
            panic!()
        };
        assert!(
            (worst_share.unwrap() - 12. * G / 2. * 0.1 / 5.).abs() < 1e-6,
            "{worst_share:?}"
        );
    }

    #[test]
    fn one_foot_of_two_does_not_hold_a_body_between_them() {
        let mut m = legs(Some(5.), 0., false);
        // Only the front pair, each foot with an area of its own.
        m.links.truncate(5);
        m.links[0].center = [0.2, 0., 0.3];
        m.supports = [(2, 0.1), (4, -0.1)]
            .into_iter()
            .flat_map(|(link, y)| {
                [(0.03, 0.02), (0.03, -0.02), (-0.03, 0.02), (-0.03, -0.02)].map(|(dx, dy)| {
                    Support {
                        link,
                        at: [0.2 + dx, y + dy, 0.],
                        normal: [0., 0., 1.],
                        wheel_radius_m: None,
                    }
                })
            })
            .collect();
        assert_eq!(half_of_the_feet(&m, &ground(0., 0., 0.7)).unwrap(), None);
    }

    #[test]
    fn a_raised_foot_stands_over_its_old_place_and_the_leg_keeps_its_lengths() {
        let m = legs(Some(5.), 0., false);
        let up = foot_raised(&m, 2, 0.05).unwrap();
        let at = up.supports.last().unwrap().at;
        assert!(
            (at[0] - 0.2).abs() < 1e-7 && (at[2] - 0.05).abs() < 1e-7,
            "{at:?}"
        );
        let pin = |m: &Mechanism, l: usize| match m.links[l].motion {
            Motion::Turn { at, .. } => at,
            _ => panic!(),
        };
        let long = |a: Point, b: Point| {
            let d = sub(a, b);
            dot(d, d).sqrt()
        };
        // Both parts of the leg are sqrt(0.1^2 + 0.15^2) long, before and after.
        let part = 0.1f64.hypot(0.15);
        assert!((long(pin(&up, 1), pin(&up, 2)) - part).abs() < 1e-12);
        assert!((long(pin(&up, 2), at) - part).abs() < 1e-12);
        assert!(pin(&up, 2)[0] > 0.2, "the knee stays in front");
        // The other legs have not moved.
        assert_eq!(up.links[3..], m.links[3..]);
        // An isosceles leg: hip and foot 0.25 apart, knee off their line by sqrt(part^2 - 0.125^2).
        assert!((pin(&up, 2)[0] - 0.2 - (part * part - 0.125 * 0.125).sqrt()).abs() < 1e-7);
    }

    #[test]
    fn a_leg_that_is_stretched_straight_down_bends_its_knee() {
        let mut m = legs(Some(5.), 0., false);
        m.links[2].center[0] = 0.2;
        if let Motion::Turn { at, .. } = &mut m.links[2].motion {
            at[0] = 0.2;
        }
        let knee = |m: &Mechanism| match m.links[2].motion {
            Motion::Turn { at, .. } => at[0] - 0.2,
            _ => panic!(),
        };
        // Hip and foot are 0.29 apart then, and the knee is sqrt(0.15^2 - 0.145^2) beside their line.
        let beside = (0.15f64 * 0.15 - 0.145 * 0.145).sqrt();
        let up = foot_raised(&m, 2, 0.01).unwrap();
        let at = up.supports.last().unwrap().at;
        assert!(
            (at[0] - 0.2).abs() < 1e-6 && (at[2] - 0.01).abs() < 1e-6,
            "{at:?}"
        );
        assert!((knee(&up).abs() - beside).abs() < 1e-5, "{}", knee(&up));
        // A knee at its upper stop bends the other way than one at its lower stop, and the thigh goes against it.
        let side = |knee_at_upper: bool| {
            let mut m = m.clone();
            m.links[1].stops = [knee_at_upper, !knee_at_upper];
            m.links[2].stops = [!knee_at_upper, knee_at_upper];
            knee(&foot_raised(&m, 2, 0.01).unwrap())
        };
        let (upper, lower) = (side(true), side(false));
        assert!(
            (upper + lower).abs() < 1e-5 && (upper.abs() - beside).abs() < 1e-5,
            "{upper} {lower}"
        );
    }

    #[test]
    fn five_feet_are_split_the_same_way_in_every_order() {
        // A regular pentagon of 0.3 m under a weight at (50, 20) mm: the best two halves pass it within 39 mm.
        let corner = |k: usize| {
            let turn = std::f64::consts::FRAC_PI_2 + k as f64 * std::f64::consts::TAU / 5.;
            [0.3 * turn.cos(), 0.3 * turn.sin(), 0.]
        };
        let mut seen = Vec::new();
        for first in 0..5 {
            let mut m = legs(Some(5.), 0., false);
            m.links.truncate(1);
            m.links[0].center = [0.05, 0.02, 0.3];
            m.supports.clear();
            for k in 0..5 {
                let mut l = m.links[0].clone();
                (l.parent, l.mass_kg, l.center, l.motion) =
                    (Some(0), 0., corner((k + first) % 5), Motion::Rigid);
                m.links.push(l);
                m.supports.push(Support {
                    link: k + 1,
                    at: corner((k + first) % 5),
                    normal: [0., 0., 1.],
                    wheel_radius_m: None,
                });
            }
            let (down, _) = half_of_the_feet(&m, &ground(0., 0., 0.7)).unwrap().unwrap();
            let mut corners: Vec<usize> = down.iter().map(|i| (i - 1 + first) % 5).collect();
            corners.sort_unstable();
            seen.push(corners);
        }
        assert!(seen.iter().all(|s| *s == [1, 2, 4]), "{seen:?}");
    }

    #[test]
    fn a_step_higher_than_the_leg_is_out_of_reach() {
        // Hip at 0.3 with two parts of 0.18: the foot reaches from 0 to 0.36 below the hip and above it, but
        // not 0.7 up.
        assert!(foot_raised(&legs(Some(5.), 0., false), 2, 0.7).is_none());
    }

    #[test]
    fn turning_a_link_turns_its_inertia() {
        // A rod along x, turned by a quarter about y, is a rod along z.
        let mut m = legs(Some(5.), 0., false);
        m.links[2].inertia = [0., 1., 1., 0., 0., 0.];
        move_joint(&mut m, 2, std::f64::consts::FRAC_PI_2);
        for (got, want) in m.links[2].inertia.iter().zip([1., 1., 0., 0., 0., 0.]) {
            assert!((got - want).abs() < 1e-12, "{:?}", m.links[2].inertia);
        }
    }
}
