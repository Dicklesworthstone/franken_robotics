//! `INT-FSIM-02` (`BD-032`): does `fs_ga::lie` move twists and wrenches the way this project writes them?
//!
//! A pose `a_from_b` acts as `x_a = R x_b + p`. A twist is (angular, linear), a wrench is (torque, force),
//! and their pairing is power, which must not depend on the frame:
//!
//! ```text
//! twist,  b to a:  (R w, R v + p x R w)        Ad
//! wrench, b to a:  (R t + p x R f, R f)        Ad to the minus transpose
//! ```
//!
//! A sign, a transpose or an inverse that is wrong here raises no error anywhere. The hand cases fix the
//! direction, the seeded cases the algebra, and the controls show that the fixtures would notice.

use frob_core::planted;
use fs_ga::{Mat6, Se3, So3, So3Tangent, Twist, Vec3, Wrench};

use crate::record::{Draw, Fact, Report, Source, Threshold, Worst, seed};

const LIE: Source = Source {
    path: "../frankensim/crates/fs-ga/src/lie.rs",
    text: include_str!("../../../../../frankensim/crates/fs-ga/src/lie.rs"),
};

const CASES: u32 = 1_000;
/// Hand cases, power and composition, relative to the size of what is compared.
const EXACT: f64 = 1.0e-12;
/// Analytic Jacobian against central differences.
const DIFFERENCED: f64 = 1.0e-7;
/// Step of the central differences: truncation is of order 1e-10 and rounding of order 1e-11.
const STEP: f64 = 1.0e-5;

/// A way of moving twists and wrenches from b to a.
#[derive(Clone, Copy)]
struct Maps {
    twist: fn(Se3, Twist) -> Twist,
    wrench: fn(Se3, Wrench) -> Wrench,
}

/// The adjoint and coadjoint matrices.
const MATRIX: Maps = Maps {
    twist: |g, xi| g.adjoint().apply_twist(xi),
    wrench: matrix_wrench,
};
/// The direct formulas that `fs-ga` offers beside the matrices.
const DIRECT: Maps = Maps {
    twist: |g, xi| xi.transform_by(&g),
    wrench: |g, w| w.transform_by(&g),
};
/// Both maps with `b_from_a` passed where `a_from_b` is meant.
const REVERSED: Maps = Maps {
    twist: |g, xi| inverse(g).adjoint().apply_twist(xi),
    wrench: reversed_wrench,
};
/// The twist moved correctly and the wrench with the reversed pose.
const REVERSED_WRENCH: Maps = Maps {
    twist: MATRIX.twist,
    wrench: reversed_wrench,
};

fn matrix_wrench(g: Se3, w: Wrench) -> Wrench {
    if planted!(frob_fsim::planted::CATALOG, "nc-2808") {
        return reversed_wrench(g, w);
    }
    if planted!(frob_fsim::planted::CATALOG, "nc-2809") {
        return twist_map_on_wrench(g, w);
    }
    g.coadjoint().apply_wrench(w)
}

fn reversed_wrench(g: Se3, w: Wrench) -> Wrench {
    inverse(g).coadjoint().apply_wrench(w)
}

/// Treats a wrench as if it were a twist, which loses the moment arm.
fn twist_map_on_wrench(g: Se3, w: Wrench) -> Wrench {
    let moved = g.adjoint().apply_twist(Twist::new(w.torque, w.force));
    Wrench::new(moved.angular, moved.linear)
}

fn inverse(g: Se3) -> Se3 {
    g.inverse().expect("a pose has an inverse")
}

fn vec3([x, y, z]: [f64; 3]) -> Vec3 {
    Vec3::new(x, y, z)
}

fn pose(rotation: [f64; 3], translation: [f64; 3]) -> Se3 {
    So3::exp(So3Tangent::new(vec3(rotation)))
        .and_then(|r| Se3::from_parts(r, vec3(translation)))
        .expect("the pose is inside the stated domain")
}

fn draw_pose(draw: &mut Draw) -> Se3 {
    let rotation = draw.in_ball(3.0);
    pose(rotation, draw.in_ball(10.0))
}

fn draw_twist(draw: &mut Draw) -> Twist {
    let [w, v] = [(); 2].map(|()| std::array::from_fn(|_| draw.within(5.0)));
    Twist::new(vec3(w), vec3(v))
}

fn draw_wrench(draw: &mut Draw) -> Wrench {
    let [t, f] = [(); 2].map(|()| std::array::from_fn(|_| draw.within(100.0)));
    Wrench::new(vec3(t), vec3(f))
}

fn norm(x: &[f64]) -> f64 {
    x.iter().map(|x| x * x).sum::<f64>().sqrt()
}

fn largest_difference(got: [f64; 6], want: [f64; 6]) -> f64 {
    got.iter()
        .zip(want)
        .map(|(g, w)| (g - w).abs())
        .fold(0.0, f64::max)
}

/// The pose of the two hand cases: b's origin lies one metre along a's x axis, axes parallel.
fn one_metre() -> Se3 {
    pose([0.0; 3], [1.0, 0.0, 0.0])
}

/// F1. A force of 1 N along z at one metre along x has the moment p x f = (0, -1, 0) N m.
fn hand_wrench(maps: Maps) -> [f64; 6] {
    let w = Wrench::new(vec3([0.0; 3]), vec3([0.0, 0.0, 1.0]));
    (maps.wrench)(one_metre(), w).to_array()
}
const HAND_WRENCH: [f64; 6] = [0.0, -1.0, 0.0, 0.0, 0.0, 1.0];

/// F2. Turning about b's z axis carries a's origin, one metre along b's negative x axis, at (0, -1, 0) m/s.
fn hand_twist(maps: Maps) -> [f64; 6] {
    let xi = Twist::new(vec3([0.0, 0.0, 1.0]), vec3([0.0; 3]));
    (maps.twist)(one_metre(), xi).to_array()
}
const HAND_TWIST: [f64; 6] = [0.0, 0.0, 1.0, 0.0, -1.0, 0.0];

/// The change of power between the frames of `g`, relative to the size of its terms in frame a. Without that
/// scale, a power near zero would make any rounding look large.
fn power_error(maps: Maps, g: Se3, w_b: Wrench, xi_b: Twist) -> f64 {
    let (w_a, xi_a) = ((maps.wrench)(g, w_b), (maps.twist)(g, xi_b));
    let ([w, xi], change) = (
        [w_a.to_array(), xi_a.to_array()],
        w_a.pairing(xi_a) - w_b.pairing(xi_b),
    );
    change.abs() / (norm(&w[..3]) * norm(&xi[..3]) + norm(&w[3..]) * norm(&xi[3..]))
}

/// F3, over seeded poses, twists and wrenches.
fn power(maps: Maps) -> Worst {
    Worst::over(CASES, |case| {
        let draw = &mut Draw::new(3, case);
        let (g, xi, w) = (draw_pose(draw), draw_twist(draw), draw_wrench(draw));
        power_error(maps, g, w, xi)
    })
}

/// F3 again, at the edges of the domain.
fn boundary_poses() -> [Se3; 6] {
    use std::f64::consts::PI;
    [
        Se3::identity(),
        pose([PI, 0.0, 0.0], [1.0, 2.0, 3.0]),
        pose([0.0, PI, 0.0], [1.0, 2.0, 3.0]),
        pose([0.0, 0.0, PI], [1.0, 2.0, 3.0]),
        pose([1.0e-8, 0.0, 0.0], [1.0, 2.0, 3.0]),
        pose([0.0; 3], [30.0, 0.0, 0.0]),
    ]
}

/// F4. Moving by `g h` in one step or in two, for twists and wrenches, relative in each half.
fn composition(maps: Maps) -> Worst {
    let relative = |one: [f64; 6], two: [f64; 6]| {
        [0..3, 3..6]
            .map(|half| {
                let difference: Vec<f64> = half.clone().map(|i| one[i] - two[i]).collect();
                norm(&difference) / norm(&one[half])
            })
            .into_iter()
            .fold(0.0, f64::max)
    };
    Worst::over(CASES, |case| {
        let draw = &mut Draw::new(4, case);
        let (g, h) = (draw_pose(draw), draw_pose(draw));
        let (xi, w) = (draw_twist(draw), draw_wrench(draw));
        let gh = g.compose(h).expect("poses compose");
        let twist = relative(
            (maps.twist)(gh, xi).to_array(),
            (maps.twist)(g, (maps.twist)(h, xi)).to_array(),
        );
        let wrench = relative(
            (maps.wrench)(gh, w).to_array(),
            (maps.wrench)(g, (maps.wrench)(h, w)).to_array(),
        );
        twist.max(wrench)
    })
}

#[derive(Clone, Copy, Debug)]
enum Side {
    Left,
    Right,
}

/// F5. The analytic Jacobian of the exponential against central differences, in the Frobenius norm.
fn jacobian(side: Side) -> Worst {
    Worst::over(CASES, |case| {
        let draw = &mut Draw::new(5, case);
        let x = Twist::new(vec3(draw.in_ball(3.0)), vec3(draw.in_ball(10.0)));
        let at_x = Se3::exp(x).expect("the exponential is defined");
        let analytic = match side {
            Side::Left => Se3::left_jacobian(x),
            Side::Right => Se3::right_jacobian(x),
        };
        let analytic = analytic.expect("the configuration is inside the stated domain");
        let (mut off, mut size) = (0.0, 0.0);
        for k in 0..6 {
            let unit: [f64; 6] = std::array::from_fn(|i| f64::from(u8::from(i == k)));
            let unit = Twist::new(
                vec3([unit[0], unit[1], unit[2]]),
                vec3([unit[3], unit[4], unit[5]]),
            );
            let moved = |h: f64| {
                let y = Se3::exp(x.plus(unit.scale(h))).expect("the exponential is defined");
                let difference = match side {
                    Side::Left => y.space_minus(at_x),
                    Side::Right => y.body_minus(at_x),
                };
                difference.expect("poses compose")
            };
            let numeric = moved(STEP).minus(moved(-STEP)).scale(0.5 / STEP).to_array();
            for (a, n) in analytic.apply(unit).to_array().iter().zip(numeric) {
                off += (a - n) * (a - n);
                size += a * a;
            }
        }
        (off / size).sqrt()
    })
}

/// How many of F1 to F4 notice the reversed pose. F3 moves only the wrench with it: with both maps reversed
/// the power is again the same in both frames.
fn fixtures_that_notice_a_reversed_pose() -> usize {
    [
        largest_difference(hand_wrench(REVERSED), HAND_WRENCH) > EXACT,
        largest_difference(hand_twist(REVERSED), HAND_TWIST) > EXACT,
        power(REVERSED_WRENCH).error > EXACT,
        composition(REVERSED).error > EXACT,
    ]
    .into_iter()
    .filter(|&noticed| noticed)
    .count()
}

fn check(what: &str, worst: Worst, bound: f64) {
    println!(
        "{what}: worst {:e} at case {} of seed {}",
        worst.error,
        worst.case,
        seed()
    );
    assert!(
        worst.error <= bound,
        "{what}: {:e} at case {} of seed {}, allowed {bound:e}",
        worst.error,
        worst.case,
        seed()
    );
}

#[test]
fn fsim02_hand_wrench_pushforward() {
    for maps in [MATRIX, DIRECT] {
        let got = hand_wrench(maps);
        let off = (got[1] - HAND_WRENCH[1]).abs();
        assert!(
            off <= EXACT,
            "the y torque of the hand wrench is off by {off:.3} N m: {got:?}"
        );
        assert_eq!(got, HAND_WRENCH);
    }
}

#[test]
fn fsim02_hand_twist_map() {
    for maps in [MATRIX, DIRECT] {
        assert_eq!(hand_twist(maps), HAND_TWIST);
    }
}

#[test]
fn fsim02_power_invariant_1000() {
    check("power, matrices", power(MATRIX), EXACT);
    check("power, direct formulas", power(DIRECT), EXACT);
}

#[test]
fn fsim02_boundary_set() {
    let draw = &mut Draw::new(30, 0);
    let (xi, w) = (draw_twist(draw), draw_wrench(draw));
    for (k, g) in boundary_poses().into_iter().enumerate() {
        for maps in [MATRIX, DIRECT] {
            let error = power_error(maps, g, w, xi);
            assert!(error <= EXACT, "boundary pose {k}: {error:e}");
        }
    }
}

/// Turning the world frame changes every coordinate and no power.
#[test]
fn fsim02_power_survives_a_turned_world() {
    let worst = Worst::over(CASES, |case| {
        let draw = &mut Draw::new(31, case);
        let turned = pose(draw.in_ball(3.0), [0.0; 3]);
        let g = turned.compose(draw_pose(draw)).expect("poses compose");
        let (xi, w) = (draw_twist(draw), draw_wrench(draw));
        power_error(MATRIX, g, w, xi)
    });
    check("power, turned world", worst, EXACT);
}

#[test]
fn fsim02_adjoint_composition() {
    check("composition, matrices", composition(MATRIX), EXACT);
    check("composition, direct formulas", composition(DIRECT), EXACT);
}

#[test]
fn fsim02_left_jacobian_fd_1000() {
    check("left Jacobian", jacobian(Side::Left), DIFFERENCED);
}

#[test]
fn fsim02_right_jacobian_fd_1000() {
    check("right Jacobian", jacobian(Side::Right), DIFFERENCED);
}

/// The two Jacobians differ, so a swap of sides would not go unnoticed.
#[test]
fn fsim02_the_two_sides_are_different() {
    let x = Twist::new(vec3([0.3, -0.2, 0.5]), vec3([1.0, 2.0, -1.0]));
    let [left, right]: [Mat6; 2] = [Se3::left_jacobian(x), Se3::right_jacobian(x)].map(|j| {
        j.expect("the configuration is inside the stated domain")
            .matrix
    });
    let apart = |a: Mat6, b: Mat6| {
        a.m.iter()
            .zip(b.m)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f64::max)
    };
    assert!(apart(left, right) > 0.1);
    let at_minus_x = Se3::left_jacobian(x.scale(-1.0)).expect("inside the domain");
    assert!(apart(right, at_minus_x.matrix) <= EXACT);
}

#[test]
fn fsim02_reversed_adjoint_fails_three() {
    assert_eq!(hand_wrench(REVERSED)[1], 1.0, "torque about y");
    assert_eq!(hand_twist(REVERSED)[4], 1.0, "velocity along y");
    assert_eq!(fixtures_that_notice_a_reversed_pose(), 4);
}

#[test]
fn fsim02_twist_map_on_wrench_fails() {
    let maps = Maps {
        wrench: twist_map_on_wrench,
        ..MATRIX
    };
    assert_eq!(hand_wrench(maps)[1], 0.0, "the moment arm is lost");
    assert!(power(maps).error > EXACT);
}

#[test]
fn fsim02_argument_order_recorded() {
    let [first, second] = [[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]].map(vec3);
    let twist = Twist::new(first, second);
    assert_eq!((twist.angular, twist.linear), (first, second));
    let wrench = Wrench::new(first, second);
    assert_eq!((wrench.torque, wrench.force), (first, second));
}

/// Prints the gate's record. The other tests of this file judge the same numbers one by one.
#[test]
fn fsim02_report() {
    let [matrix, direct] = [MATRIX, DIRECT].map(|maps| (power(maps), composition(maps)));
    let [left, right] = [Side::Left, Side::Right].map(jacobian);
    let larger = |a: Worst, b: Worst| if a.error >= b.error { a } else { b };
    let place = |what: &str, w: Worst| format!("{what}: {:e} at case {}", w.error, w.case);
    let far = Twist::new(vec3([0.0; 3]), vec3([1_000.0, 0.0, 0.0]));
    let hand = |maps| {
        largest_difference(hand_wrench(maps), HAND_WRENCH)
            .max(largest_difference(hand_twist(maps), HAND_TWIST))
    };
    Report {
        gate: "int-fsim-02",
        measured: vec![
            Threshold::at_most(
                "hand_case_err_max",
                hand(MATRIX).max(hand(DIRECT)),
                EXACT,
                "1",
            ),
            Threshold::at_most(
                "power_rel_err_max",
                larger(matrix.0, direct.0).error,
                EXACT,
                "1",
            ),
            Threshold::at_most(
                "composition_rel_err_max",
                larger(matrix.1, direct.1).error,
                EXACT,
                "1",
            ),
            Threshold::at_most(
                "jacobian_rel_err_max",
                larger(left, right).error,
                DIFFERENCED,
                "1",
            ),
            Threshold::count(
                "reversed_adjoint_failures",
                fixtures_that_notice_a_reversed_pose(),
                ">=",
                3,
                "fixtures",
            ),
        ],
        facts: vec![
            Fact {
                fact: "fs-ga Twist::new takes (angular, linear)",
                path: LIE.at("pub const fn new(angular: Vec3, linear: Vec3)"),
                value: "confirmed".into(),
            },
            Fact {
                fact: "fs-ga Wrench::new takes (torque, force)",
                path: LIE.at("pub const fn new(torque: Vec3, force: Vec3)"),
                value: "confirmed".into(),
            },
            Fact {
                fact: "fs-ga Se3::left_jacobian refuses an ad norm above 32",
                path: LIE.at("pub fn left_jacobian(twist: Twist)"),
                value: match Se3::left_jacobian(far) {
                    Ok(_) => "changed: a translation of 1000 m is accepted".into(),
                    Err(e) => format!("confirmed at 1000 m: {e}"),
                },
            },
            Fact {
                fact: "worst cases, matrices",
                path: LIE.at("pub fn adjoint(self)"),
                value: [place("power", matrix.0), place("composition", matrix.1)].join("; "),
            },
            Fact {
                fact: "worst cases, direct formulas",
                path: LIE.at("pub fn transform_by(self, pose: &Se3)"),
                value: [place("power", direct.0), place("composition", direct.1)].join("; "),
            },
            Fact {
                fact: "worst cases, Jacobians",
                path: LIE.at("pub fn left_jacobian(twist: Twist)"),
                value: [place("left", left), place("right", right)].join("; "),
            },
        ],
    }
    .print();
}
