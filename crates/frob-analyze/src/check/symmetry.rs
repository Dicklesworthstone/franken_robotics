//! Which part breaks the symmetry of a robot (RC2-13, finding g).
//!
//! A mirror or a half turn maps every link of a symmetric robot onto a link with the same mass, inertia, joint and
//! drive. A robot in which most links find such a partner and a few do not was probably meant to be symmetric.
use super::statics::{cross, dot};
use frob_core::mechanism::{Link, Mechanism, Motion, Turn};
use frob_core::model::{Point, sub};

pub const LEFT_RIGHT: Turn = [[1., 0., 0.], [0., -1., 0.], [0., 0., 1.]];
pub const FRONT_REAR: Turn = [[-1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
pub const HALF_TURN: Turn = [[-1., 0., 0.], [0., -1., 0.], [0., 0., 1.]];

/// Relative error of masses and lengths that still counts as equal.
const SAME: f64 = 1e-6;

#[derive(Debug, Clone, PartialEq)]
pub enum Match {
    Whole,
    /// Links without a partner, and pairs whose joint axes point against each other although others agree.
    Broken {
        alone: Vec<usize>,
        reversed: Vec<(usize, usize)>,
    },
    /// Fewer than half of the links have a partner.
    None,
}

fn near(a: Point, b: Point, size: f64) -> bool {
    let d = sub(a, b);
    dot(d, d).sqrt() <= SAME * size
}

/// Whether two links are the same thing in the same place; the sense of the axis may differ.
fn alike(a: &Link, b: &Link, reach: f64) -> bool {
    let joint = match (a.motion, b.motion) {
        (Motion::Turn { axis: x, at: p }, Motion::Turn { axis: y, at: q }) => {
            // The joint may be anywhere along its axis.
            let between = sub(p, q);
            let off: Point = std::array::from_fn(|i| between[i] - dot(between, x) * x[i]);
            dot(x, y).abs() > 1. - SAME && dot(off, off).sqrt() <= SAME * reach
        }
        (Motion::Slide { axis: x }, Motion::Slide { axis: y }) => dot(x, y).abs() > 1. - SAME,
        (x, y) => x == y,
    };
    let scale = a.mass_kg.max(b.mass_kg) * reach * reach;
    // A drive on an axis that points the other way pushes backwards where this one pushes forwards.
    let opposite = axis(a).zip(axis(b)).is_some_and(|(x, y)| dot(x, y) < 0.);
    let effort = if opposite {
        b.effort.reversed()
    } else {
        b.effort
    };
    joint
        && (a.mass_kg - b.mass_kg).abs() <= SAME * a.mass_kg.max(b.mass_kg)
        && near(a.center, b.center, reach)
        && a.effort == effort
        && a.speed == b.speed
        && (a.friction, a.damping, a.rotor) == (b.friction, b.damping, b.rotor)
        && a.inertia
            .iter()
            .zip(&b.inertia)
            .all(|(x, y)| (x - y).abs() <= SAME * scale)
}

fn axis(l: &Link) -> Option<Point> {
    match l.motion {
        Motion::Turn { axis, .. } | Motion::Slide { axis } => Some(axis),
        Motion::Free | Motion::Rigid => None,
    }
}

/// Compares the robot with its image, about the middle of its supports.
pub fn compare(m: &Mechanism, by: &Turn) -> Match {
    let middle = {
        let span = |k: usize| {
            let (low, high) = m
                .supports
                .iter()
                .map(|s| s.at[k])
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), x| {
                    (l.min(x), h.max(x))
                });
            (low + high) / 2.
        };
        if m.supports.is_empty() {
            return Match::None;
        }
        [span(0), span(1), 0.]
    };
    let mut centred = m.clone();
    for l in &mut centred.links {
        l.center = sub(l.center, middle);
        if let Motion::Turn { at, .. } = &mut l.motion {
            *at = sub(*at, middle);
        }
    }
    let image = centred.turned(by);
    let reach = centred
        .links
        .iter()
        .map(|l| dot(l.center, l.center).sqrt())
        .fold(1e-3, f64::max);
    let partner: Vec<Option<usize>> = image
        .links
        .iter()
        .map(|a| centred.links.iter().position(|b| alike(a, b, reach)))
        .collect();
    let alone: Vec<usize> = (0..partner.len())
        .filter(|&i| partner[i].is_none())
        .collect();
    if 2 * alone.len() > partner.len() {
        return Match::None;
    }
    // An axis across the robot has one natural sense, forwards. A left-right mirror keeps it, and the other two
    // images turn it round. For other axes only the majority of the pairs tells. If as many pairs do it one way as the
    // other, those with one sense of the axis on both sides count as right, since most robot files write it so.
    let forwards_stays = {
        let hand: f64 = (0..3).map(|i| cross(by[0], by[1])[i] * by[2][i]).sum();
        hand * by[1][1] > 0.
    };
    let pairs: Vec<(usize, usize, bool, usize, bool)> = partner
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            let (j, a, b) = (
                *p.as_ref()?,
                axis(&image.links[i])?,
                axis(&centred.links[(*p)?])?,
            );
            let main = (0..3).max_by(|&x, &y| a[x].abs().total_cmp(&a[y].abs()))?;
            let one_sense = axis(&centred.links[i])?[main] * b[main] > 0.;
            (i < j).then_some((i, j, dot(a, b) > 0., main, one_sense))
        })
        .collect();
    let reversed: Vec<(usize, usize)> = (0..3)
        .flat_map(|main| {
            let group: Vec<_> = pairs.iter().filter(|p| p.3 == main).collect();
            let agree = group.iter().filter(|p| p.2).count();
            let usual = if main == 1 {
                forwards_stays
            } else if 2 * agree == group.len() {
                group.iter().find(|p| p.4).is_none_or(|p| p.2)
            } else {
                2 * agree > group.len()
            };
            group
                .into_iter()
                .filter(move |p| p.2 != usual)
                .map(|p| (p.0, p.1))
                .collect::<Vec<_>>()
        })
        .collect();
    if alone.is_empty() && reversed.is_empty() {
        Match::Whole
    } else {
        Match::Broken { alone, reversed }
    }
}

#[cfg(test)]
mod tests {
    use super::super::statics::tests::{cart, legs};
    use super::*;
    use frob_core::mechanism::Effort;

    #[test]
    fn a_cart_is_mirrored_left_to_right_and_only_its_drives_differ_front_to_rear() {
        let m = cart(0.06, 1.2, 0.1);
        assert_eq!(compare(&m, &LEFT_RIGHT), Match::Whole);
        // The two front wheels are driven, the rear ones are not.
        assert_eq!(compare(&m, &FRONT_REAR), Match::None);
        let mut all = m.clone();
        for l in &mut all.links[1..] {
            l.effort = Effort::Limit(1.2);
        }
        assert_eq!(compare(&all, &FRONT_REAR), Match::Whole);
        assert_eq!(compare(&all, &HALF_TURN), Match::Whole);
    }

    #[test]
    fn the_part_that_breaks_the_mirror_is_named() {
        let mut heavy = legs(Some(5.), 0., false);
        assert_eq!(compare(&heavy, &LEFT_RIGHT), Match::Whole);
        heavy.links[4].mass_kg = 0.3;
        assert_eq!(
            compare(&heavy, &LEFT_RIGHT),
            Match::Broken {
                alone: vec![2, 4],
                reversed: vec![]
            }
        );
    }

    #[test]
    fn a_wheel_or_a_knee_that_turns_the_wrong_way_is_found_with_its_partner() {
        let mut m = cart(0.06, 1.2, 0.1);
        if let Motion::Turn { axis, .. } = &mut m.links[2].motion {
            axis[1] = -1.;
        }
        assert_eq!(
            compare(&m, &LEFT_RIGHT),
            Match::Broken {
                alone: vec![],
                reversed: vec![(1, 2)]
            }
        );
    }

    #[test]
    fn hips_that_all_swing_out_by_one_convention_are_no_fault() {
        // Hip axes along x with one sense for all four legs: a mirror reverses the sense of every pair alike.
        let mut m = legs(Some(5.), 0., false);
        for i in [1, 3, 5, 7] {
            if let Motion::Turn { axis, .. } = &mut m.links[i].motion {
                *axis = [1., 0., 0.];
            }
        }
        assert_eq!(compare(&m, &LEFT_RIGHT), Match::Whole);
        // One of them turned round. The other pair is not to blame, whichever leg it is.
        for (i, pair) in [(1, (1, 3)), (3, (1, 3)), (5, (5, 7)), (7, (5, 7))] {
            let mut one = m.clone();
            if let Motion::Turn { axis, .. } = &mut one.links[i].motion {
                axis[0] = -1.;
            }
            let reversed = vec![pair];
            let alone = vec![];
            assert_eq!(
                compare(&one, &LEFT_RIGHT),
                Match::Broken { alone, reversed }
            );
        }
    }
}
