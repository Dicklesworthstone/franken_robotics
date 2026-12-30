//! Every number here comes from a formula in the comment beside it, worked by hand.
#![allow(clippy::print_stdout)] // a refusal of the exact solver is worth a look, and no failure
use super::*;
use crate::check::rolling::under_way;
use frob_core::mechanism::{Link, Support};

pub(crate) const G: f64 = 9.80665;

pub(crate) fn ground(slope_rad: f64, uphill_rad: f64, friction: f64) -> Ground {
    Ground {
        gravity_m_s2: G,
        slope_rad,
        uphill_rad,
        friction,
    }
}

pub(crate) fn link(
    name: &str,
    parent: Option<usize>,
    mass_kg: f64,
    center: Point,
    motion: Motion,
) -> Link {
    Link {
        name: name.into(),
        parent,
        mass_kg,
        center,
        inertia: [0.; 6],
        motion,
        effort: Effort::Passive,
        speed: None,
        friction: 0.,
        damping: 0.,
        rotor: 0.,
        stops: [false; 2],
    }
}

pub(crate) fn foot(link: usize, at: Point) -> Support {
    Support {
        link,
        at,
        normal: [0., 0., 1.],
        wheel_radius_m: None,
    }
}

/// A block on four points, `l` long and `w` wide, with its centre of mass at height `h`.
pub(crate) fn block(l: f64, w: f64, h: f64) -> Mechanism {
    Mechanism {
        links: vec![link("block", None, 3., [0., 0., h], Motion::Free)],
        supports: [(1., 1.), (1., -1.), (-1., 1.), (-1., -1.)]
            .map(|(s, t)| foot(0, [s * l / 2., t * w / 2., 0.]))
            .to_vec(),
        overlaps: vec![],
    }
}

/// A massless-wheeled cart: 10 kg, wheelbase 0.4 m, track 0.3 m. The first two wheels are driven.
pub(crate) fn cart(radius: f64, limit: f64, h: f64) -> Mechanism {
    let mut m = Mechanism {
        links: vec![link("chassis", None, 10., [0., 0., h], Motion::Free)],
        supports: vec![],
        overlaps: vec![],
    };
    for (i, (x, y)) in [(0.2, 0.15), (0.2, -0.15), (-0.2, 0.15), (-0.2, -0.15)]
        .into_iter()
        .enumerate()
    {
        let at = [x, y, radius];
        let axis = [0., 1., 0.];
        let mut wheel = link("wheel", Some(0), 0., at, Motion::Turn { axis, at });
        if i < 2 {
            wheel.effort = Effort::Limit(limit);
        }
        m.links.push(wheel);
        m.supports.push(Support {
            link: i + 1,
            at: [x, y, 0.],
            normal: [0., 0., 1.],
            wheel_radius_m: Some(radius),
        });
    }
    m
}

/// The cart with some of its wheels turned in at the front, or out if `by` is negative.
pub(crate) fn toed(limit: f64, wheels: &[usize], by: f64) -> Mechanism {
    let mut m = cart(0.06, limit, 0.1);
    for &i in wheels {
        let by = if i % 2 == 1 { by } else { -by };
        if let Motion::Turn { axis, .. } = &mut m.links[i].motion {
            *axis = [-by.sin(), by.cos(), 0.];
        }
    }
    m
}

#[test]
fn a_block_slips_when_the_slope_passes_its_friction_in_every_direction() {
    // Slips above atan(0.5) = 26.565 degrees. It would tip at atan(0.2 / 0.05) = 76 degrees.
    let m = block(0.4, 0.4, 0.05);
    for k in 0..12 {
        let dir = k as f64 * TAU / 12.;
        let edge = 0.5f64.atan();
        let at = |slope| stand(&m, &ground(slope, dir, 0.5)).unwrap();
        assert!(matches!(at(edge - 1e-3), Stand::Holds { .. }), "{dir}");
        assert_eq!(at(edge + 1e-3), Stand::Slips, "{dir}");
        let needed = friction_needed(&m, &ground(0.3, dir, 0.5), 2.).unwrap();
        // On a slope of 0.3 rad it needs tan(0.3) = 0.30934.
        assert!((needed.unwrap() - 0.3f64.tan()).abs() < 3e-4, "{needed:?}");
    }
}

#[test]
fn a_tall_block_tips_where_its_support_ends() {
    // Along x: atan(0.1 / 0.3). Along y: atan(0.05 / 0.3). Friction 5 keeps it from slipping first.
    let m = block(0.2, 0.1, 0.3);
    for (dir, half) in [(0., 0.1f64), (PI, 0.1), (PI / 2., 0.05), (-PI / 2., 0.05)] {
        let edge = (half / 0.3).atan();
        let exact = tipping_slope(&m, dir).unwrap();
        assert!((exact - edge).abs() < 1e-12, "{exact} {edge}");
        let at = |slope| stand(&m, &ground(slope, dir, 5.)).unwrap();
        assert!(matches!(at(edge - 1e-6), Stand::Holds { .. }));
        assert_eq!(at(edge + 1e-6), Stand::Tips);
    }
}

#[test]
fn a_robot_tips_over_the_feet_that_are_downhill() {
    // Feet of `legs`: front left 2, front right 4, rear left 6, rear right 8.
    let m = legs(None, 0., false);
    for (uphill, feet) in [
        (0., [6, 8]),
        (PI, [2, 4]),
        (PI / 2., [4, 8]),
        (-PI / 2., [2, 6]),
    ] {
        assert_eq!(tipping(&m, uphill).unwrap().1, feet, "uphill at {uphill}");
    }
}

#[test]
fn the_support_area_and_the_force_balance_give_the_same_tipping_slope() {
    // Two independent routes: the hull in the plane, and the linear program.
    let mut m = block(0.3, 0.2, 0.25);
    m.supports.pop();
    m.supports.push(foot(0, [-0.05, -0.18, 0.]));
    m.links[0].center = [0.03, 0.01, 0.25];
    for k in 0..16 {
        let dir = 0.1 + k as f64 * TAU / 16.;
        let edge = tipping_slope(&m, dir).unwrap();
        let tips = |s: f64| stand(&m, &ground(s, dir, 50.)).unwrap() == Stand::Tips;
        assert!(!tips(edge - 1e-6) && tips(edge + 1e-6), "{dir} {edge}");
    }
}

#[test]
fn a_cart_s_axle_torque_is_the_weight_s_pull_along_the_slope_times_the_radius() {
    // 10 kg on 0.2 rad: 98.0665 N * sin(0.2) * 0.06 m = 1.16897 Nm, half of it on each driven wheel.
    let each = 10. * G * 0.2f64.sin() * 0.06 / 2.;
    let m = cart(0.06, 1.2, 0.1);
    let Stand::Holds {
        worst_share,
        joints,
    } = stand(&m, &ground(0.2, 0., 0.7)).unwrap()
    else {
        panic!("must hold")
    };
    assert!((worst_share.unwrap() - each / 1.2).abs() < 1e-9);
    assert_eq!(joints.len(), 2);
    for j in &joints {
        assert!((j.torque.abs() - each).abs() < 1e-9, "{joints:?}");
    }
    // The same cart with a third of the torque is too weak by the same number.
    let Stand::Holds { worst_share, .. } =
        stand(&cart(0.06, 0.4, 0.1), &ground(0.2, 0., 0.7)).unwrap()
    else {
        panic!("weak is not the same as slipping")
    };
    assert!((worst_share.unwrap() - each / 0.4).abs() < 1e-9);
}

#[test]
fn only_the_driven_axle_brakes_so_a_cart_slips_earlier_than_a_block() {
    // The front axle carries W (cos/2 - sin h/L) uphill and must hold W sin:
    // tan = mu/2 / (1 + mu h/L), with mu 0.7, h 0.1, L 0.4: tan = 0.35 / 1.175 = 0.29787.
    let m = cart(0.06, 100., 0.1);
    let edge = (0.35f64 / 1.175).atan();
    let at = |slope, dir| stand(&m, &ground(slope, dir, 0.7)).unwrap();
    assert!(matches!(at(edge - 1e-3, 0.), Stand::Holds { .. }));
    assert_eq!(at(edge + 1e-3, 0.), Stand::Slips);
    // Facing downhill the load moves onto the driven axle: tan = 0.35 / 0.825 = 0.42424.
    let down = (0.35f64 / 0.825).atan();
    assert!(matches!(at(down - 1e-3, PI), Stand::Holds { .. }));
    assert_eq!(at(down + 1e-3, PI), Stand::Slips);
}

#[test]
fn a_cart_without_a_drive_rolls_away_on_any_slope_and_rests_on_the_flat() {
    let mut m = cart(0.06, 1., 0.1);
    for l in &mut m.links {
        l.effort = Effort::Passive;
    }
    assert_eq!(stand(&m, &ground(0.01, 0., 0.7)).unwrap(), Stand::RollsAway);
    assert!(matches!(
        stand(&m, &ground(0., 0., 0.7)).unwrap(),
        Stand::Holds {
            worst_share: None,
            ..
        }
    ));
    // Across the slope the wheels do not turn.
    assert!(matches!(
        stand(&m, &ground(0.2, PI / 2., 0.7)).unwrap(),
        Stand::Holds { .. }
    ));
}

/// Four massless two-link legs in the x-z plane under a 12 kg body: hip at height 0.3, knee 0.1 m ahead of it.
/// With `facing`, the rear knees point back instead, and so do the rear feet.
pub(crate) fn legs(limit: Option<f64>, foot_ahead: f64, facing: bool) -> Mechanism {
    let mut m = Mechanism {
        links: vec![link("body", None, 12., [0., 0., 0.3], Motion::Free)],
        supports: vec![],
        overlaps: vec![],
    };
    let axis = [0., 1., 0.];
    let effort = limit.map_or(Effort::NotStated, Effort::Limit);
    for (x, y) in [(0.2, 0.1), (0.2, -0.1), (-0.2, 0.1), (-0.2, -0.1)] {
        let way = if facing && x < 0. { -1. } else { 1. };
        let (hip, knee) = ([x, y, 0.3], [x + way * 0.1, y, 0.15]);
        let mut thigh = link("thigh", Some(0), 0., hip, Motion::Turn { axis, at: hip });
        thigh.effort = effort;
        let mut shank = link("shank", None, 0., knee, Motion::Turn { axis, at: knee });
        shank.parent = Some(m.links.len());
        shank.effort = effort;
        m.links.extend([thigh, shank]);
        m.supports
            .push(foot(m.links.len() - 1, [x + way * foot_ahead, y, 0.]));
    }
    m
}

#[test]
fn a_two_link_leg_carries_its_share_of_the_weight_at_the_knee() {
    // Feet below the hips on ice: each foot pushes straight up with 12 g / 4 = 29.42 N.
    // Knee: 29.42 * 0.1 m = 2.942 Nm. Hip: no lever, no torque.
    let m = legs(Some(5.), 0., false);
    let Stand::Holds {
        worst_share,
        joints,
    } = stand(&m, &ground(0., 0., 0.)).unwrap()
    else {
        panic!("must hold")
    };
    let knee = 12. * G / 4. * 0.1;
    assert!(
        (worst_share.unwrap() - knee / 5.).abs() < 1e-6,
        "{worst_share:?} {knee} {joints:?}"
    );
    for j in &joints {
        let want = if m.links[j.link].name == "shank" {
            knee
        } else {
            0.
        };
        assert!((j.torque.abs() - want).abs() < 1e-6, "{j:?}");
    }
}

#[test]
fn feet_that_stick_push_against_each_other_and_relieve_the_knee() {
    // A foot force (h, v) gives the knee 0.1 v - 0.15 h and the hip 0.3 h. Equal shares are the least:
    // 0.3 h = 0.1 v - 0.15 h, so h = v / 4.5 and the share falls from 0.1 v to v / 15: a third less.
    // The front feet push one way and the rear feet the other, so this needs knees that face apart.
    let v = 12. * G / 4.;
    let share = |facing| match stand(&legs(Some(5.), 0., facing), &ground(0., 0., 0.8)).unwrap() {
        Stand::Holds { worst_share, .. } => worst_share.unwrap(),
        other => panic!("{other:?}"),
    };
    assert!((share(true) - v / 15. / 5.).abs() < 1e-6);
    // With all knees the same way, what helps the front hurts the rear.
    assert!((share(false) - 0.1 * v / 5.).abs() < 1e-6);
}

#[test]
fn friction_too_small_to_compute_with_is_an_error_or_right_but_never_wrong() {
    // Without its own check the solver answered 0.450 here, for a share that is 0.588.
    let knee = 12. * G / 4. * 0.1 / 5.;
    for mu in [1e-12, 1e-10, 1e-9, 1.1e-9, 3e-9, 1e-8, 1e-6] {
        match stand(&legs(Some(5.), 0., false), &ground(0., 0., mu)) {
            Ok(Stand::Holds { worst_share, .. }) => {
                assert!(
                    (worst_share.unwrap() - knee).abs() < 1e-5,
                    "{mu} {worst_share:?}"
                );
            }
            Err(Failure::Inexact) => println!("{mu}: refused"),
            other => panic!("{mu}: {other:?}"),
        }
    }
}

#[test]
fn a_drive_without_a_stated_limit_reports_its_torque_and_no_share() {
    let Stand::Holds {
        worst_share,
        joints,
    } = stand(&legs(None, 0., false), &ground(0., 0., 0.8)).unwrap()
    else {
        panic!("must hold")
    };
    assert_eq!(worst_share, None);
    assert!(joints.len() == 8 && joints.iter().all(|j| j.share.is_none()));
}

/// Two driven wheels of radius 0.1 on one line and an 8 kg body 0.4 m above the axle.
pub(crate) fn balancer() -> Mechanism {
    let mut m = Mechanism {
        links: vec![link("body", None, 8., [0., 0., 0.5], Motion::Free)],
        supports: vec![],
        overlaps: vec![],
    };
    for y in [0.2, -0.2] {
        let at = [0., y, 0.1];
        let axis = [0., 1., 0.];
        let mut wheel = link("wheel", Some(0), 0., at, Motion::Turn { axis, at });
        wheel.effort = Effort::Limit(2.);
        m.links.push(wheel);
        m.supports.push(Support {
            wheel_radius_m: Some(0.1),
            ..foot(m.links.len() - 1, [0., y, 0.])
        });
    }
    m
}

#[test]
fn dry_friction_holds_a_joint_at_rest_and_not_one_that_moves() {
    // 10 kg on wheels of radius 0.06 m: 10 g sin(0.1) * 0.06 m = 0.58742 Nm between four wheels.
    let on = ground(0.1, 0., 0.7);
    let all = 10. * G * 0.1f64.sin() * 0.06;
    let rough = |limit: Option<f64>, friction: f64| {
        let mut m = cart(0.06, limit.unwrap_or(1.), 0.1);
        for l in &mut m.links[1..] {
            l.friction = friction;
            if limit.is_none() {
                l.effort = Effort::Passive;
            }
        }
        m
    };
    let still = rough(None, all / 4. * 1.01);
    assert!(matches!(stand(&still, &on).unwrap(), Stand::Holds { .. }));
    assert_eq!(stand(&under_way(&still), &on).unwrap(), Stand::RollsAway);
    let too_smooth = rough(None, all / 4. * 0.99);
    assert_eq!(stand(&too_smooth, &on).unwrap(), Stand::RollsAway);
    // With drives of 1.2 Nm on two wheels, friction of 0.05 Nm in all four leaves them the rest.
    let share = |m: &Mechanism| match stand(m, &on).unwrap() {
        Stand::Holds { worst_share, .. } => worst_share.unwrap(),
        other => panic!("{other:?}"),
    };
    let driven = rough(Some(1.2), 0.05);
    assert!((share(&driven) - (all - 0.2) / 2.4).abs() < 1e-9);
    assert!((share(&under_way(&driven)) - all / 2.4).abs() < 1e-9);
}

fn worst(held: Stand) -> f64 {
    match held {
        Stand::Holds { worst_share, .. } => worst_share.unwrap(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_drive_that_is_weaker_one_way_counts_with_the_end_it_uses() {
    // 10 kg on 0.2 rad ask for 0.58449 Nm of each driven wheel, forwards about +y when it faces uphill.
    let each = 10. * G * 0.2f64.sin() * 0.06 / 2.;
    let mut m = cart(0.06, 1., 0.1);
    for l in &mut m.links[1..3] {
        l.effort = Effort::Sides([2., 1.]);
    }
    let up = stand(&m, &ground(0.2, 0., 0.7)).unwrap();
    let down = stand(&m, &ground(0.2, PI, 0.7)).unwrap();
    assert!((worst(up) - each).abs() < 1e-9 && (worst(down) - each / 2.).abs() < 1e-9);
    // A drive that only pushes forwards parks uphill and lets the robot go downhill.
    for l in &mut m.links[1..3] {
        l.effort = Effort::Sides([0., 1.]);
    }
    assert!((worst(stand(&m, &ground(0.2, 0., 0.7)).unwrap()) - each).abs() < 1e-9);
    assert_eq!(stand(&m, &ground(0.2, PI, 0.7)).unwrap(), Stand::RollsAway);
}

#[test]
fn a_silent_drive_is_asked_for_what_the_stated_ones_leave() {
    // The four-legged robot on ice: 2.942 Nm at each knee. Three knees and all hips state 5 Nm, one knee nothing.
    let mut m = legs(Some(5.), 0., false);
    m.links[2].effort = Effort::NotStated;
    let knee = 12. * G / 4. * 0.1;
    let Stand::Holds {
        worst_share,
        joints,
    } = stand(&m, &ground(0., 0., 0.)).unwrap()
    else {
        panic!("must hold")
    };
    assert!((worst_share.unwrap() - knee / 5.).abs() < 1e-6);
    let silent: Vec<&Joint> = joints.iter().filter(|j| j.share.is_none()).collect();
    assert!(silent.len() == 1 && silent[0].link == 2);
    // Its diagonal partner takes over what it leaves, and the other two carry more, up to their 5 Nm.
    let least = 2. * knee - 5.;
    assert!((silent[0].torque.abs() - least).abs() < 1e-4, "{silent:?}");
    // A cart with 0.3 Nm on one wheel and a silent drive on the other, which must give the rest.
    let all = 10. * G * 0.2f64.sin() * 0.06;
    let mut m = cart(0.06, 0.3, 0.1);
    m.links[2].effort = Effort::NotStated;
    let Stand::Holds {
        worst_share,
        joints,
    } = stand(&m, &ground(0.2, 0., 0.7)).unwrap()
    else {
        panic!("must hold")
    };
    // The silent one could do it all: the other wheels keep the cart from turning.
    assert!(worst_share.unwrap() < 1e-6, "{worst_share:?}");
    let of = |link: usize| joints.iter().find(|j| j.link == link).unwrap().torque.abs();
    assert!((of(2) - (all - 0.3)).abs() < 1e-5, "{joints:?}");
}

#[test]
fn a_limb_that_hangs_loose_does_not_let_the_robot_go() {
    // An arm without a drive hangs ahead of the shoulder and touches nothing.
    let mut m = legs(Some(5.), 0., false);
    let at = [0.2, 0., 0.35];
    let axis = [0., 1., 0.];
    let arm = link(
        "arm",
        Some(0),
        0.5,
        [0.3, 0., 0.35],
        Motion::Turn { axis, at },
    );
    m.links.push(arm);
    let flat = ground(0., 0., 0.8);
    assert!(matches!(stand(&m, &flat).unwrap(), Stand::Holds { .. }));
    // With a drive it is held: 0.5 g * 0.1 m = 0.4903 Nm.
    m.links[9].effort = Effort::NotStated;
    let Stand::Holds { joints, .. } = stand(&m, &flat).unwrap() else {
        panic!("must hold")
    };
    let of = joints.iter().find(|j| j.link == 9).unwrap();
    assert!((of.torque + 0.5 * G * 0.1).abs() < 1e-6, "{of:?}");
}

#[test]
fn a_knee_at_its_stop_needs_no_drive_and_one_beside_it_does() {
    // The weight bends the knees one way only. The stop on that side carries it.
    let on = ground(0., 0., 0.);
    let with = |stops: [bool; 2]| {
        let mut m = legs(Some(5.), 0., false);
        for l in m.links.iter_mut().filter(|l| l.name == "shank") {
            l.effort = Effort::Passive;
            l.stops = stops;
        }
        stand(&m, &on).unwrap()
    };
    assert_eq!(with([false; 2]), Stand::RollsAway);
    // The foot is behind the knee, so the floor turns the shank forwards about +y, against the upper stop.
    assert_eq!(with([true, false]), Stand::RollsAway);
    assert!(matches!(with([false, true]), Stand::Holds { .. }));
}

#[test]
fn what_is_dragged_and_what_turns_cost_the_drives_torque() {
    // A cart on two driven wheels at x = 0 and a skid at x = -0.4; 10 kg at x = -0.1, so the skid carries a quarter
    // on the flat. At 0.5 m/s² it carries N = m (0.1 g + a h) / 0.4, from the moments about the wheels' contact.
    let mut m = cart(0.06, 1., 0.1);
    m.links.truncate(3);
    m.supports.truncate(2);
    for (l, s) in m.links[1..].iter_mut().zip(&mut m.supports) {
        l.center[0] = 0.;
        s.at[0] = 0.;
        if let Motion::Turn { at, .. } = &mut l.motion {
            at[0] = 0.;
        }
    }
    m.links[0].center[0] = -0.1;
    m.supports.push(foot(0, [-0.4, 0., 0.]));
    let (mu, a, h) = (0.3, 0.5, 0.1);
    let on = Ground {
        gravity_m_s2: G.hypot(a),
        slope_rad: a.atan2(G),
        uphill_rad: 0.,
        friction: mu,
    };
    let way = Moving::along(&m, 0., 0.5, a).unwrap();
    let skid = 10. * (G * 0.1 + a * h) / 0.4;
    // The skid's own drag acts at the floor, where the moments are taken, and shifts no load.
    let each = (10. * a + mu * skid) * 0.06 / 2.;
    let found = worst(hold(&under_way(&m), &on, &way).unwrap());
    assert!((found - each).abs() < 1e-6, "{found} {each}");
}

#[test]
fn a_limb_swings_if_nothing_drives_it_and_its_weight_is_beside_its_joint() {
    let on = |axis: Point, center: Point| {
        let mut m = cart(0.06, 1., 0.1);
        let at = [0., 0., 0.2];
        m.links.push(link(
            "limb",
            Some(0),
            0.5,
            center,
            Motion::Turn { axis, at },
        ));
        m
    };
    let (across, up) = ([0., 1., 0.], [0., 0., 1.]);
    assert!(swinging(&cart(0.06, 1., 0.1)).is_empty());
    assert_eq!(swinging(&on(across, [0.1, 0., 0.2])), [5]);
    assert_eq!(swinging(&on(across, [0., 0., 0.5])), [5]);
    // A fan turns about its own middle.
    assert!(swinging(&on(across, [0., 0.3, 0.2])).is_empty());
    assert!(swinging(&on(up, [0., 0., 0.5])).is_empty());
    let mut held = on(across, [0.1, 0., 0.2]);
    held.links[5].effort = Effort::NotStated;
    assert!(swinging(&held).is_empty());
    // The weight may be on a further link.
    let mut far = on(across, [0., 0., 0.2]);
    far.links
        .push(link("load", Some(5), 1., [0.2, 0., 0.2], Motion::Rigid));
    assert_eq!(swinging(&far), [5]);
}

#[test]
fn a_balancer_leans_into_the_slope_instead_of_tipping() {
    let m = balancer();
    let Some(Base::Balances([x, y, _])) = base(&m) else {
        panic!("two wheels on one line")
    };
    assert!(x.abs() < 1e-12 && (y.abs() - 1.).abs() < 1e-12);
    // It holds 8 g sin(0.1) * 0.1 m = 0.78323 Nm with two wheels, whatever its lean.
    let Stand::Holds { worst_share, .. } = stand(&m, &ground(0.1, 0., 0.7)).unwrap() else {
        panic!("must hold")
    };
    let each = 8. * G * 0.1f64.sin() * 0.1 / 2.;
    assert!((worst_share.unwrap() - each / 2.).abs() < 1e-9);
    // Sideways nothing helps: atan(0.2 / 0.5) is the end.
    let edge = 0.4f64.atan();
    let at = |s| stand(&m, &ground(s, PI / 2., 5.)).unwrap();
    assert!(matches!(at(edge - 1e-6), Stand::Holds { .. }));
    assert_eq!(at(edge + 1e-6), Stand::Tips);
}

#[test]
fn torques_grow_with_the_fourth_power_of_the_size() {
    // Lengths times s at one density: masses times s^3, torques times s^4, slopes and shares of friction unchanged.
    let small = legs(None, 0.03, false);
    let mut big = small.clone();
    let s = 1.7;
    let grow = |p: Point| p.map(|x| x * s);
    for l in &mut big.links {
        l.mass_kg *= s * s * s;
        l.center = grow(l.center);
        if let Motion::Turn { at, .. } = &mut l.motion {
            *at = grow(*at);
        }
    }
    for p in &mut big.supports {
        p.at = grow(p.at);
    }
    let least = |m: &Mechanism| {
        let mut m = m.clone();
        for l in &mut m.links {
            if l.effort == Effort::NotStated {
                l.effort = Effort::Limit(1.);
            }
        }
        match stand(&m, &ground(0.2, 0.4, 0.8)).unwrap() {
            Stand::Holds {
                worst_share: Some(x),
                ..
            } => x,
            other => panic!("{other:?}"),
        }
    };
    let ratio = least(&big) / least(&small);
    assert!((ratio / s.powi(4) - 1.).abs() < 1e-6, "{ratio}");
    assert_eq!(
        tipping_slope(&small, 0.4).map(|x| (x * 1e9).round()),
        tipping_slope(&big, 0.4).map(|x| (x * 1e9).round())
    );
}

#[test]
fn a_mirrored_robot_gets_mirrored_torques() {
    let m = legs(Some(5.), 0.04, false);
    let mut twin = m.clone();
    for l in &mut twin.links {
        l.center[0] *= -1.;
        if let Motion::Turn { at, axis } = &mut l.motion {
            at[0] *= -1.;
            axis[1] *= -1.;
        }
    }
    for p in &mut twin.supports {
        p.at[0] *= -1.;
    }
    let share = |m: &Mechanism, dir: f64| match stand(m, &ground(0.25, dir, 0.8)).unwrap() {
        Stand::Holds { worst_share, .. } => worst_share.unwrap(),
        other => panic!("{other:?}"),
    };
    // Uphill along +x for one is uphill along -x for the other.
    assert!((share(&m, 0.) - share(&twin, PI)).abs() < 1e-9);
    assert!(
        (share(&m, 0.) - share(&m, PI)).abs() > 1e-3,
        "the case must have a front and a back"
    );
}

#[test]
fn a_robot_that_touches_nothing_is_refused() {
    let mut m = block(0.2, 0.2, 0.1);
    m.supports.clear();
    assert_eq!(base(&m), None);
    assert!(stand(&m, &ground(0., 0., 0.7)).is_err());
}
