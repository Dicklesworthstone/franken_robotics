//! `INT-FSIM-03` (`BD-032`): are the accelerations of `fs_mbd::articulated` those of the equations of motion?
//!
//! The independent side is a planar arm with two joints about z, worked out in this file without any code of
//! `fs-mbd`: once in closed form and once by differentiating its energy. FrankenSim computes the same arm with
//! its articulated-body recursion.
//!
//! The airlock trait `RefereeDynamics` loads catalogue robots only, so the arm is given to the FrankenSim
//! routines directly. `fsim03_the_airlock_returns_the_routine` ties the trait to the routine tested here.

use frob_core::planted;
use frob_fsim::referee::{CatalogRobot, RefereeDynamics, RefereeState, new_referee_dynamics};
use fs_ad::{Dual, Real};
use fs_ga::{Mat3, Se3, So3, So3Tangent, Twist, Vec3, Wrench};
use fs_mbd::articulated::{
    ArticulatedModel, BaseState, FreeFloatingBaseState, JointKind, JointModel, Link,
    SpatialInertia, forward_dynamics, forward_kinematics, free_floating_forward_dynamics,
};
use fs_mbd::robot_models::unitree_g1_29dof;

use crate::record::{Draw, Fact, Report, Source, Threshold, Worst, seed};

macro_rules! source {
    ($path:literal) => {
        Source {
            path: concat!("../frankensim/crates/fs-mbd/", $path),
            text: include_str!(concat!("../../../../../frankensim/crates/fs-mbd/", $path)),
        }
    };
}
const ARTICULATED: Source = source!("src/articulated.rs");
const POINT_MOTION: Source = source!("src/articulated/point_motion.rs");
const DERIVATIVES: Source = source!("src/articulated/derivatives.rs");
const CONTACTS: Source = source!("src/articulated_contacts.rs");
const MANIFEST: Source = source!("Cargo.toml");

const CASES: u32 = 1_000;
const TOLERANCE: f64 = 1.0e-10;
/// The smallest disagreement that counts as caught.
const CAUGHT: f64 = 1.0e-6;
/// m/s^2, along the negative y axis of the arm's plane.
const G: f64 = 9.81;

/// The first link is `l1` metres long. The centre of mass of link k lies `c[k]` metres along it.
#[derive(Clone, Copy, Debug)]
struct Arm {
    l1: f64,
    c: [f64; 2],
    m: [f64; 2],
    /// About the centre of mass, about z, in kg m^2.
    i: [f64; 2],
}

/// Two uniform rods of 1 kg and 1 m.
const RODS: Arm = Arm {
    l1: 1.0,
    c: [0.5; 2],
    m: [1.0; 2],
    i: [1.0 / 12.0; 2],
};

/// The first angle is measured from the x axis, the second from the first link.
#[derive(Clone, Copy, Debug)]
struct State {
    q: [f64; 2],
    v: [f64; 2],
    tau: [f64; 2],
}

const HORIZONTAL_AT_REST: State = State {
    q: [0.0; 2],
    v: [0.0; 2],
    tau: [0.0; 2],
};
const HAND_CASE: [f64; 2] = [-9.0 * G / 7.0, 12.0 * G / 7.0];

/// The elbow at a right angle, both joints at 1 rad/s, and just enough torque in the first one to carry the
/// weight. Only the rates act: `M = [[5/3, 1/3], [1/3, 1/3]]` and `h = 1/2`, so `M a = (3/2, -1/2)`.
const RATES_ALONE: State = State {
    q: [0.0, std::f64::consts::FRAC_PI_2],
    v: [1.0; 2],
    tau: [1.5 * G, 0.0],
};
const RATES_ALONE_BY_HAND: [f64; 2] = [1.5, -3.0];

fn draw_arm(draw: &mut Draw) -> Arm {
    let l = [(); 2].map(|()| draw.between(0.2, 1.0));
    let m = [(); 2].map(|()| draw.between(0.5, 10.0));
    Arm {
        l1: l[0],
        c: l.map(|l| l * draw.between(0.2, 0.8)),
        m,
        i: [0, 1].map(|k| m[k] * l[k] * l[k] * draw.between(0.05, 0.15)),
    }
}

fn draw_state(draw: &mut Draw) -> State {
    let mut pair = |bound| [(); 2].map(|()| draw.within(bound));
    State {
        q: pair(std::f64::consts::PI),
        v: pair(5.0),
        tau: pair(20.0),
    }
}

/// Solves `[[a, b], [b, d]] x = r`.
fn solve([a, b, d]: [f64; 3], r: [f64; 2]) -> [f64; 2] {
    let det = a * d - b * b;
    [(d * r[0] - b * r[1]) / det, (a * r[1] - b * r[0]) / det]
}

/// The equations of motion in closed form. `coupling` is 1; 0 drops the Coriolis and centrifugal terms.
fn closed_form(arm: &Arm, s: &State, coupling: f64) -> [f64; 2] {
    let (Arm { l1, c, m, i }, State { q, v, tau }) = (arm, s);
    let coupling = if planted!(frob_fsim::planted::CATALOG, "nc-2810") {
        0.0
    } else {
        coupling
    };
    let m22 = i[1] + m[1] * c[1] * c[1];
    let m12 = m22 + m[1] * l1 * c[1] * q[1].cos();
    let m11 = i[0] + m[0] * c[0] * c[0] + m[1] * l1 * l1 + 2.0 * m12 - m22;
    let h = coupling * m[1] * l1 * c[1] * q[1].sin();
    let g2 = m[1] * c[1] * G * (q[0] + q[1]).cos();
    let g1 = (m[0] * c[0] + m[1] * l1) * G * q[0].cos() + g2;
    solve(
        [m11, m12, m22],
        [
            tau[0] + h * (2.0 * v[0] * v[1] + v[1] * v[1]) - g1,
            tau[1] - h * v[0] * v[0] - g2,
        ],
    )
}

/// Kinetic minus potential energy.
fn lagrangian<T: Real>(arm: &Arm, q: [T; 2], v: [T; 2]) -> T {
    let k = T::from_f64;
    let (turn, spin) = (q[0] + q[1], v[0] + v[1]);
    let speed_squared = |x: T, y: T| x * x + y * y;
    // The centre of a link at distance c from its joint moves at c times its rate, across the link.
    let along = |r: f64, angle: T, rate: T| {
        (
            -(k(r) * angle.sin() * rate),
            k(r) * angle.cos() * rate,
            k(r) * angle.sin(),
        )
    };
    let (x1, y1, height1) = along(arm.c[0], q[0], v[0]);
    let (elbow_x, elbow_y, elbow_height) = along(arm.l1, q[0], v[0]);
    let (x2, y2, height2) = along(arm.c[1], turn, spin);
    let kinetic = k(0.5)
        * (k(arm.m[0]) * speed_squared(x1, y1)
            + k(arm.i[0]) * v[0] * v[0]
            + k(arm.m[1]) * speed_squared(elbow_x + x2, elbow_y + y2)
            + k(arm.i[1]) * spin * spin);
    let potential = k(G) * (k(arm.m[0]) * height1 + k(arm.m[1]) * (elbow_height + height2));
    kinetic - potential
}

/// The equations of motion from the energy: `d/dt dL/dv - dL/dq = tau`, with exact second derivatives.
fn from_energy(arm: &Arm, s: &State) -> [f64; 2] {
    let x = |k: usize| {
        let value = if k < 2 { s.q[k] } else { s.v[k - 2] };
        Dual::<Dual<f64, 4>, 4>::variable(Dual::variable(value, k), k)
    };
    let l = lagrangian(arm, [x(0), x(1)], [x(2), x(3)]);
    let second = |a: usize, b: usize| l.eps[a].eps[b];
    let right =
        |k: usize| s.tau[k] + l.eps[k].re - second(2 + k, 0) * s.v[0] - second(2 + k, 1) * s.v[1];
    solve(
        [second(2, 2), second(2, 3), second(3, 3)],
        [right(0), right(1)],
    )
}

fn vec3([x, y, z]: [f64; 3]) -> Vec3 {
    Vec3::new(x, y, z)
}

fn turned(rotation: [f64; 3], translation: [f64; 3]) -> Se3 {
    So3::exp(So3Tangent::new(vec3(rotation)))
        .and_then(|r| Se3::from_parts(r, vec3(translation)))
        .expect("the pose is finite")
}

/// A link of the arm: the moments of inertia across z do not matter here, but must be physical.
fn inertia(mass: f64, com: f64, about_z: f64) -> SpatialInertia {
    let mut i = Mat3::zero();
    i.m[0] = 0.6 * about_z;
    i.m[4] = 0.6 * about_z;
    i.m[8] = about_z;
    SpatialInertia::new(mass, vec3([com, 0.0, 0.0]), i).expect("the inertia is physical")
}

/// The arm's two links, the first one on link `parent`.
fn links(arm: &Arm, parent: Option<usize>) -> [Link; 2] {
    let joint = || JointModel::revolute(vec3([0.0, 0.0, 1.0]), None).expect("z is an axis");
    let second = if planted!(frob_fsim::planted::CATALOG, "nc-2811") {
        WITHOUT_SECOND_INERTIA
    } else {
        arm.i[1]
    };
    [
        Link::new(
            "upper",
            parent,
            Se3::identity(),
            joint(),
            inertia(arm.m[0], arm.c[0], arm.i[0]),
        ),
        Link::new(
            "lower",
            Some(parent.map_or(0, |p| p + 1)),
            turned([0.0; 3], [arm.l1, 0.0, 0.0]),
            joint(),
            inertia(arm.m[1], arm.c[1], second),
        ),
    ]
}
/// FrankenSim refuses an inertia of zero, so "left out" is a value too small to matter.
const WITHOUT_SECOND_INERTIA: f64 = 1.0e-12;

fn model(arm: &Arm) -> ArticulatedModel {
    ArticulatedModel::new(links(arm, None).into()).expect("the arm is a valid tree")
}

/// Joint accelerations by FrankenSim, with the arm's base at `world` and gravity turned with it.
fn sibling_at(world: Se3, arm: &Arm, s: &State) -> [f64; 2] {
    let gravity = world
        .transform_vector(vec3([0.0, -G, 0.0]))
        .expect("gravity is finite");
    let out = forward_dynamics(
        &model(arm),
        BaseState::stationary(world),
        &s.q,
        &s.v,
        &s.tau,
        gravity,
        &[Wrench::default(); 2],
    )
    .unwrap_or_else(|e| panic!("FrankenSim refused {arm:?} {s:?}: {e}"));
    out.generalized_acceleration.try_into().expect("two joints")
}

fn sibling(arm: &Arm, s: &State) -> [f64; 2] {
    sibling_at(Se3::identity(), arm, s)
}

/// The largest difference of one joint, relative to the accelerations once they exceed 1 rad/s^2.
fn apart(got: [f64; 2], want: [f64; 2]) -> f64 {
    let size = want[0].hypot(want[1]).max(1.0);
    (got[0] - want[0]).abs().max((got[1] - want[1]).abs()) / size
}

/// A1, over seeded arms and states.
fn arm_against_energy() -> Worst {
    Worst::over(CASES, |case| {
        let draw = &mut Draw::new(1, case);
        let (arm, s) = (draw_arm(draw), draw_state(draw));
        apart(sibling(&arm, &s), closed_form(&arm, &s, 1.0))
    })
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn norm(a: [f64; 3]) -> f64 {
    a.iter().map(|x| x * x).sum::<f64>().sqrt()
}

/// The acceleration of a point at `r` from an origin that accelerates at `a0`. `centripetal` is 1; 0 drops
/// that term. All vectors are in world axes.
fn point_formula(
    a0: [f64; 3],
    w: [f64; 3],
    alpha: [f64; 3],
    r: [f64; 3],
    centripetal: f64,
) -> [f64; 3] {
    let centripetal = if planted!(frob_fsim::planted::CATALOG, "nc-2812") {
        0.0
    } else {
        centripetal
    };
    let (turning, inward) = (cross(alpha, r), cross(w, cross(w, r)));
    std::array::from_fn(|k| a0[k] + turning[k] + centripetal * inward[k])
}

/// The acceleration of a point of the arm by FrankenSim.
fn sibling_point(
    model: &ArticulatedModel,
    s: (&[f64], &[f64], &[f64]),
    gravity: Vec3,
    link: usize,
    at: [f64; 3],
) -> [f64; 3] {
    let base = BaseState::stationary(Se3::identity());
    let wrenches = vec![Wrench::default(); model.link_count()];
    let kinematics = forward_kinematics(model, base, s.0, s.1).expect("the state is valid");
    let point = forward_dynamics(model, base, s.0, s.1, s.2, gravity, &wrenches)
        .and_then(|out| out.prepare_point_motion(&kinematics, link, gravity))
        .and_then(|link| link.point_motion(vec3(at)))
        .expect("the state is valid");
    let a = point.point_acceleration_world;
    [a.x, a.y, a.z]
}

/// A2 by hand: one rod turning about its end at 2 rad/s. 1 N m on 1/3 kg m^2 makes 3 rad/s^2, and the point
/// half a metre out accelerates at (-w^2 r, alpha r, 0).
const POINT_HAND_CASE: [f64; 3] = [-2.0, 1.5, 0.0];

fn point_hand_case() -> [f64; 3] {
    let [rod, _] = links(&RODS, None);
    let model = ArticulatedModel::new(vec![rod]).expect("one link is a valid tree");
    sibling_point(
        &model,
        (&[0.0], &[2.0], &[1.0]),
        Vec3::default(),
        0,
        [0.5, 0.0, 0.0],
    )
}

fn point_hand_error(got: [f64; 3]) -> f64 {
    norm(std::array::from_fn(|k| got[k] - POINT_HAND_CASE[k])) / norm(POINT_HAND_CASE)
}

/// A2, a sensor anywhere on the second link. The motion of the link comes from this file's own arm.
fn sensor_on_the_second_link() -> Worst {
    Worst::over(CASES, |case| {
        let draw = &mut Draw::new(2, case);
        let (arm, s) = (draw_arm(draw), draw_state(draw));
        let at = draw.in_ball(0.5);
        let a = closed_form(&arm, &s, 1.0);
        let (sin1, cos1) = s.q[0].sin_cos();
        let elbow = [
            -arm.l1 * (cos1 * s.v[0] * s.v[0] + sin1 * a[0]),
            -arm.l1 * (sin1 * s.v[0] * s.v[0] - cos1 * a[0]),
            0.0,
        ];
        let w = [0.0, 0.0, s.v[0] + s.v[1]];
        let alpha = [0.0, 0.0, a[0] + a[1]];
        let (sin, cos) = (s.q[0] + s.q[1]).sin_cos();
        let r = [cos * at[0] - sin * at[1], sin * at[0] + cos * at[1], at[2]];
        let want = point_formula(elbow, w, alpha, r, 1.0);
        let got = sibling_point(
            &model(&arm),
            (&s.q, &s.v, &s.tau),
            vec3([0.0, -G, 0.0]),
            1,
            at,
        );
        let size = norm(elbow) + (norm(alpha) + norm(w) * norm(w)) * norm(r);
        norm(std::array::from_fn(|k| got[k] - want[k])) / size.max(1.0)
    })
}

/// A3. How far the centre of mass of a freely moving tree is from falling at `gravity`, in m/s^2.
fn com_error(
    model: &ArticulatedModel,
    base: FreeFloatingBaseState,
    s: (&[f64], &[f64], &[f64]),
    gravity: Vec3,
) -> f64 {
    let wrenches = vec![Wrench::default(); model.link_count()];
    let out = free_floating_forward_dynamics(model, base, s.0, s.1, s.2, gravity, &wrenches)
        .expect("the state is valid");
    let prescribed = BaseState::prescribed(base.world_from_base, base.twist_body, Twist::zero());
    let kinematics = forward_kinematics(model, prescribed, s.0, s.1).expect("the state is valid");
    let (mut force, mut mass) = (Vec3::default(), 0.0);
    for (k, link) in model.links().iter().enumerate() {
        let inertia = link.inertia();
        let com = out
            .prepare_point_motion(&kinematics, k)
            .and_then(|link| link.point_motion(inertia.center_of_mass()))
            .expect("the state is valid");
        force = force + com.point_acceleration_world.scale(inertia.mass());
        mass += inertia.mass();
    }
    let off = force.scale(1.0 / mass) - gravity;
    norm([off.x, off.y, off.z])
}

fn draw_base(draw: &mut Draw) -> FreeFloatingBaseState {
    let pose = turned(draw.in_ball(3.0), draw.in_ball(3.0));
    let twist = Twist::new(vec3(draw.in_ball(3.0)), vec3(draw.in_ball(3.0)));
    FreeFloatingBaseState::new(pose, twist)
}

/// The arm on a freely floating body, moving and with torque in its joints.
fn floating_arm() -> Worst {
    Worst::over(CASES, |case| {
        let draw = &mut Draw::new(6, case);
        let (arm, s) = (draw_arm(draw), draw_state(draw));
        let body = inertia(draw.between(1.0, 20.0), 0.1, draw.between(0.05, 0.5));
        let body = Link::new("body", None, Se3::identity(), JointModel::FIXED, body);
        let [upper, lower] = links(&arm, Some(0));
        let model = ArticulatedModel::new(vec![body, upper, lower]).expect("a valid tree");
        com_error(
            &model,
            draw_base(draw),
            (&s.q, &s.v, &s.tau),
            vec3([0.0, -G, 0.0]),
        )
    })
}

/// The G1 of the catalogue in the same way.
fn floating_g1() -> Worst {
    let g1 = unitree_g1_29dof().expect("the G1 catalogue model builds");
    let joints = g1.model().dof_count();
    Worst::over(100, |case| {
        let draw = &mut Draw::new(7, case);
        let mut each = |bound: f64| (0..joints).map(|_| draw.within(bound)).collect::<Vec<_>>();
        // 0.05 rad is inside every joint limit.
        let (q, v, tau) = (each(0.05), each(1.0), each(5.0));
        com_error(
            g1.model(),
            draw_base(draw),
            (&q, &v, &tau),
            vec3([0.0, 0.0, -G]),
        )
    })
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
fn fsim03_two_rods_from_horizontal() {
    let want = [-12.612_857_142_857_143, 16.817_142_857_142_86];
    assert!(apart(HAND_CASE, want) < 1.0e-15);
    let got = sibling(&RODS, &HORIZONTAL_AT_REST);
    println!(
        "released from horizontal: {:.3} rad/s^2 at the first joint",
        got[0]
    );
    assert!(
        apart(got, HAND_CASE) <= TOLERANCE,
        "{got:?}, by hand {HAND_CASE:?}"
    );
}

#[test]
fn fsim03_two_rods_moved_by_their_rates() {
    for (what, got) in [
        ("FrankenSim", sibling(&RODS, &RATES_ALONE)),
        ("the closed form", closed_form(&RODS, &RATES_ALONE, 1.0)),
        ("the energy", from_energy(&RODS, &RATES_ALONE)),
    ] {
        let off = (got[0] - RATES_ALONE_BY_HAND[0]).abs();
        assert!(
            off <= TOLERANCE,
            "{what} is off by {off:.3} rad/s^2 at the first joint: {got:?}"
        );
        assert!(
            apart(got, RATES_ALONE_BY_HAND) <= TOLERANCE,
            "{what}: {got:?}"
        );
    }
}

#[test]
fn fsim03_arm_vs_energy_1000() {
    check("two-joint arm", arm_against_energy(), TOLERANCE);
}

#[test]
fn fsim03_energy_closed_form_equals_dual_derivative() {
    let worst = Worst::over(CASES, |case| {
        let draw = &mut Draw::new(1, case);
        let (arm, s) = (draw_arm(draw), draw_state(draw));
        apart(closed_form(&arm, &s, 1.0), from_energy(&arm, &s))
    });
    check("closed form against the energy", worst, TOLERANCE);
}

#[test]
fn fsim03_point_motion_hand_case() {
    let formula = point_formula(
        [0.0; 3],
        [0.0, 0.0, 2.0],
        [0.0, 0.0, 3.0],
        [0.5, 0.0, 0.0],
        1.0,
    );
    let off = (formula[0] - POINT_HAND_CASE[0]).abs();
    assert!(
        off <= TOLERANCE,
        "the point is off by {off:.3} m/s^2 along x: {formula:?}"
    );
    assert_eq!(formula, POINT_HAND_CASE);
    let got = point_hand_case();
    assert!(
        point_hand_error(got) <= TOLERANCE,
        "{got:?}, by hand {POINT_HAND_CASE:?}"
    );
}

#[test]
fn fsim03_point_motion_1000() {
    check(
        "sensor on the second link",
        sensor_on_the_second_link(),
        TOLERANCE,
    );
}

#[test]
fn fsim03_floating_base_com_falls_at_g() {
    check(
        "centre of mass of the floating arm, m/s^2",
        floating_arm(),
        TOLERANCE,
    );
    check("centre of mass of the G1, m/s^2", floating_g1(), TOLERANCE);
}

/// Turning the world, gravity included, changes no joint acceleration.
#[test]
fn fsim03_a_turned_world_changes_nothing() {
    let worst = Worst::over(CASES, |case| {
        let draw = &mut Draw::new(8, case);
        let (arm, s) = (draw_arm(draw), draw_state(draw));
        let world = turned(draw.in_ball(3.0), draw.in_ball(3.0));
        apart(sibling_at(world, &arm, &s), sibling(&arm, &s))
    });
    check("arm in a turned world", worst, TOLERANCE);
}

/// An arm four times as long, at half the speed and with four times the torque, accelerates a quarter as fast.
#[test]
fn fsim03_a_longer_arm_is_slower() {
    let worst = Worst::over(CASES, |case| {
        let draw = &mut Draw::new(9, case);
        let (arm, s) = (draw_arm(draw), draw_state(draw));
        let long = Arm {
            l1: 4.0 * arm.l1,
            c: arm.c.map(|c| 4.0 * c),
            m: arm.m,
            i: arm.i.map(|i| 16.0 * i),
        };
        let slow = State {
            q: s.q,
            v: s.v.map(|v| v / 2.0),
            tau: s.tau.map(|t| 4.0 * t),
        };
        apart(sibling(&long, &slow).map(|a| 4.0 * a), sibling(&arm, &s))
    });
    check("arm four times as long", worst, TOLERANCE);
}

#[test]
fn fsim03_dropped_coriolis_caught() {
    for case in 0..CASES {
        let draw = &mut Draw::new(1, case);
        let (arm, s) = (draw_arm(draw), draw_state(draw));
        let off = apart(sibling(&arm, &s), closed_form(&arm, &s, 0.0));
        assert!(
            off > CAUGHT,
            "case {case} of seed {}: only {off:e} apart",
            seed()
        );
    }
}

#[test]
fn fsim03_missing_inertia_caught() {
    let light = Arm {
        i: [RODS.i[0], WITHOUT_SECOND_INERTIA],
        ..RODS
    };
    let off = apart(sibling(&light, &HORIZONTAL_AT_REST), HAND_CASE);
    assert!(off > 0.1, "only {off:e} apart");
}

#[test]
fn fsim03_dropped_centripetal_caught() {
    let wrong = point_formula(
        [0.0; 3],
        [0.0, 0.0, 2.0],
        [0.0, 0.0, 3.0],
        [0.5, 0.0, 0.0],
        0.0,
    );
    assert_eq!(wrong, [0.0, 1.5, 0.0]);
    assert!(point_hand_error(wrong) > 0.1);
}

/// `RefereeDynamics` answers with exactly what the FrankenSim routine returns for the same state.
#[test]
fn fsim03_the_airlock_returns_the_routine() {
    let airlock = new_referee_dynamics().expect("the referee group is compiled in");
    let model = airlock
        .catalog_model(CatalogRobot::G1)
        .expect("the G1 loads");
    let g1 = unitree_g1_29dof().expect("the G1 catalogue model builds");
    let joints = g1.model().dof_count();
    let gravity = vec3([0.0, 0.0, -9.806_65]);
    let wrenches = vec![Wrench::default(); g1.model().link_count()];
    for case in 0..20 {
        let draw = &mut Draw::new(10, case);
        let base = FreeFloatingBaseState {
            world_from_base: Se3::identity(),
            ..draw_base(draw)
        };
        let mut each = |bound: f64| (0..joints).map(|_| draw.within(bound)).collect::<Vec<_>>();
        let (q, v, tau) = (each(0.05), each(1.0), each(5.0));
        let want =
            free_floating_forward_dynamics(g1.model(), base, &q, &v, &tau, gravity, &wrenches)
                .expect("the state is valid");
        let state = RefereeState {
            q: [&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0][..], &q].concat(),
            v: [&base.twist_body.to_array()[..], &v].concat(),
        };
        let got = airlock
            .forward_dynamics(&model, &state, &tau)
            .expect("the state is valid");
        let want = [
            &want.base_spatial_acceleration_body.to_array()[..],
            &want.generalized_acceleration,
        ]
        .concat();
        assert_eq!(got, want, "case {case} of seed {}", seed());
    }
}

/// Every kind there is. A new one stops this file from compiling, so that the fact is read again.
fn joint_kinds() -> [&'static str; 6] {
    [
        JointKind::Fixed,
        JointKind::Revolute,
        JointKind::Prismatic,
        JointKind::Helical,
        JointKind::Ball,
        JointKind::Free,
    ]
    .map(|kind| match kind {
        JointKind::Fixed => "fixed",
        JointKind::Revolute => "revolute",
        JointKind::Prismatic => "prismatic",
        JointKind::Helical => "helical",
        JointKind::Ball => "ball",
        JointKind::Free => "free",
    })
}

/// What the Bead was told about `fs-mbd`, read again. A place that has moved panics in `Source::at`.
fn facts() -> Vec<Fact> {
    let differentiates = ["fs-ad ", "fs-ad=", "fs-adjoint"]
        .iter()
        .any(|name| MANIFEST.text.contains(name));
    let batched = ARTICULATED.text.to_lowercase().contains("batch");
    let state = |changed: bool, now: &str| {
        let word = if changed { "changed" } else { "confirmed" };
        format!("{word}: {now}")
    };
    vec![
        Fact {
            fact: "fs-mbd articulated dynamics is plain f64, not generic over a scalar",
            // The generic form would continue with `<`, and this line would not be found.
            path: ARTICULATED.at("pub fn forward_dynamics("),
            value: state(false, "f64 in and out"),
        },
        Fact {
            fact: "fs-mbd emits no adjoints of the articulated dynamics",
            path: DERIVATIVES.at("pub fn transition_fd("),
            value: state(
                differentiates,
                "finite differences and an exact velocity Jacobian exist, a reverse sweep does not",
            ),
        },
        Fact {
            fact: "the contact step of fs-mbd receives its contacts from the caller",
            path: CONTACTS.at("contacts: &[ArticulatedNormalContact],"),
            value: state(
                false,
                "resolve_articulated_contacts takes them; fs-runtime, the referee's scene engine, finds its own",
            ),
        },
        Fact {
            fact: "fs-mbd articulated dynamics has no batched environments",
            path: ARTICULATED.at("pub struct ArticulatedModel {"),
            value: state(batched, "one model and one state per call"),
        },
        Fact {
            fact: "fs-mbd joint kinds are fixed, revolute, prismatic and helical",
            path: ARTICULATED.at("pub enum JointKind {"),
            value: state(joint_kinds().len() != 4, &joint_kinds().join(", ")),
        },
    ]
}

#[test]
fn fsim03_facts_recorded() {
    let facts = facts();
    assert_eq!(facts.len(), 5);
    for f in &facts {
        println!("{} ({}): {}", f.fact, f.path, f.value);
        assert!(f.value.starts_with("confirmed: ") || f.value.starts_with("changed: "));
    }
}

/// Prints the gate's record. The other tests of this file judge the same numbers one by one.
#[test]
fn fsim03_report() {
    let (arm, sensor) = (arm_against_energy(), sensor_on_the_second_link());
    let (floating, g1) = (floating_arm(), floating_g1());
    let place = |w: Worst| format!("{:e} at case {}", w.error, w.case);
    let mut facts = facts();
    facts.extend([
        Fact {
            fact: "worst case, two-joint arm",
            path: ARTICULATED.at("pub fn forward_dynamics("),
            value: place(arm),
        },
        Fact {
            fact: "worst case, sensor on the second link",
            path: POINT_MOTION.at("pub fn point_motion("),
            value: place(sensor),
        },
        Fact {
            fact: "worst cases, centre of mass in free fall",
            path: ARTICULATED.at("pub fn free_floating_forward_dynamics("),
            value: format!("arm: {}; G1: {}", place(floating), place(g1)),
        },
    ]);
    Report {
        gate: "int-fsim-03",
        measured: vec![
            Threshold::at_most(
                "hand_case_err_max",
                apart(sibling(&RODS, &HORIZONTAL_AT_REST), HAND_CASE)
                    .max(apart(sibling(&RODS, &RATES_ALONE), RATES_ALONE_BY_HAND))
                    .max(point_hand_error(point_hand_case())),
                TOLERANCE,
                "1",
            ),
            Threshold::at_most("arm_accel_err_max", arm.error, TOLERANCE, "1"),
            Threshold::at_most("point_accel_err_max", sensor.error, TOLERANCE, "1"),
            Threshold::at_most(
                "com_accel_err_max",
                floating.error.max(g1.error),
                TOLERANCE,
                "m/s^2",
            ),
        ],
        facts,
    }
    .print();
}
