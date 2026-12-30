//! The baseline controllers against the referee: what a robot is called, how it is stepped, which side is which and how
//! large it is must not matter (RC2-14). Whole drives are in `scripts/e2e/control_synth.sh`.
//!
//! The test stands here and not in `frob-control`, because `crates/frob-fsim/contract.toml` lets this crate use the referee and
//! not that one.
#![cfg(feature = "referee")]

#[path = "control_baseline/plant.rs"]
#[allow(dead_code)] // the stairs belong to the examples
mod plant;

use frob_control::baseline::{
    Class, JointState, Plant, Sensed, Shift, Target, Timing, classify,
    course::{Course, Path},
    pilot::{self, No, Pilot},
};
use frob_design::{Design, Family};
use frob_fsim::{
    mechanism::{Mechanism, Motion},
    model::Point,
    referee::{
        Rational,
        scene::{RefereeScene, SceneOptions},
    },
};
use plant::{Simulated, Standing};

const G: f64 = 9.806_65;
const FRICTION: f64 = 0.8;
const FOUR: [(&str, &str); 2] = [("rear_left", "driven"), ("rear_right", "driven")];
const CASTERS: [(&str, &str); 2] = [("rear_left", "caster"), ("rear_right", "caster")];

fn design(family: Family, edits: &[(&str, &str)]) -> Design {
    Design::new(family).unwrap().edited(edits).unwrap().0
}

fn template(family: Family, edits: &[(&str, &str)]) -> Standing {
    plant::stand(&design(family, edits), FRICTION, None).unwrap()
}

/// A robot file on a level floor.
fn load(xml: &str, period_s: f64) -> Standing {
    let read = || RefereeScene::from_mjcf(xml, &SceneOptions::default()).unwrap();
    let m = read().mechanism().unwrap();
    let mut scene = read();
    let floor = scene.lowest_point_m().unwrap().unwrap();
    scene.add_ground(floor, FRICTION).unwrap();
    let step = Rational::new(1, (1. / scene.facts().step_s).round() as u64).unwrap();
    let sim = Simulated::new(scene, step).unwrap();
    let links: Vec<String> = m.links.iter().map(|l| l.name.clone()).collect();
    let inputs = sim.inputs(&links).unwrap();
    Standing {
        m,
        sim,
        inputs,
        timing: Timing {
            period_s,
            delay_s: 0.,
        },
    }
}

fn synthesize(s: &mut Standing) -> Result<(Class, Pilot), No> {
    pilot::synthesize(&s.m, &s.inputs, s.timing, G, FRICTION, &mut s.sim)
}

/// Two wheels on motors, `s` times as large and `s^3` times as heavy as the smallest one. Its mass centre is
/// `above * s` over the axle.
fn two_wheels(s: f64, above: f64) -> String {
    two_wheels_from(s, above, 0., false)
}

/// The same robot, written down from an origin that is `up` over its axle. With `joints_left` both wheels turn about a
/// point of the axle beside the left one, which changes nothing about how they turn.
fn two_wheels_from(s: f64, above: f64, up: f64, joints_left: bool) -> String {
    let (radius, side, mass, inertia) = (0.08 * s, 0.15 * s, s.powi(3), 0.03 * s.powi(5));
    let wheel = |name: &str, y: f64| {
        let half = 0.01 * s;
        let joint = if joints_left { side } else { y };
        format!(
            r#"<body name="{name}" pos="0 {joint} {}"><joint name="{name}" type="hinge" axis="0 1 0"/>
            <geom type="cylinder" fromto="0 {} 0 0 {} 0" size="{radius}" mass="{}"/></body>"#,
            -up,
            y - joint - half,
            y - joint + half,
            0.2 * mass
        )
    };
    format!(
        r#"<mujoco><option timestep="0.002"/><worldbody><body name="base" pos="0 0 {}"><freejoint/>
        <inertial pos="0 0 {}" mass="{}" diaginertia="{inertia} {inertia} {inertia}"/>{}{}</body></worldbody>
        <actuator><motor joint="left"/><motor joint="right"/></actuator></mujoco>"#,
        radius + up,
        above * s - up,
        4. * mass,
        wheel("left", side),
        wheel("right", -side)
    )
}

#[test]
fn a_robot_with_odd_names_is_what_it_is() {
    for (family, edits, class) in [
        (Family::Cart, &FOUR[..], "wheeled"),
        (Family::Cart, &CASTERS[..], "wheeled"),
        (Family::Balancer, &[], "balancing"),
        (Family::Legged, &[], "legged"),
        (Family::Legged, &[("legs", "6")], "legged"),
    ] {
        let plain = design(family, edits).compile(true).unwrap().mjcf().unwrap();
        let mut names: Vec<&str> = plain
            .split(" name=\"")
            .skip(1)
            .map(|rest| rest.split('"').next().unwrap())
            .collect();
        names.sort_unstable();
        names.dedup();
        assert!(names.len() > 4, "{names:?}");
        // The left wheel is called what a right one might be, and nothing says "wheel" or "leg" any more.
        let odd = names.iter().enumerate().fold(plain.clone(), |xml, (i, n)| {
            xml.replace(&format!("\"{n}\""), &format!("\"x{}\"", names.len() - i))
        });
        assert!(!names.iter().any(|n| odd.contains(&format!("\"{n}\""))));
        let look = |xml: &str| {
            let s = load(xml, 0.02);
            let class = classify(&s.m, &s.inputs).unwrap();
            (class.name(), class)
        };
        let ((name, a), (_, b)) = (look(&plain), look(&odd));
        assert_eq!(name, class);
        assert_eq!(a, b);
    }
}

fn gains(p: &Pilot) -> Vec<f64> {
    let Pilot::Balancing(c) = p else {
        panic!("two wheels balance")
    };
    let k = &c.regulator.gain;
    // Torque per state, in the robot's own units.
    let (l, t) = (c.scale.length_m, c.scale.time_s);
    let units = [l, 1., 1., l / t, 1. / t, 1. / t];
    (0..k.rows())
        .flat_map(|r| (0..units.len()).map(move |i| (r, i)))
        .map(|(r, i)| k.get(r, i) * units[i] / c.scale.torque_n_m)
        .collect()
}

/// Largest difference, as a part of the largest number.
fn apart(a: &[f64], b: &[f64]) -> f64 {
    assert_eq!(a.len(), b.len());
    let most = a.iter().chain(b).fold(0., |m: f64, x| m.max(x.abs()));
    let far = a
        .iter()
        .zip(b)
        .fold(0., |m: f64, (x, y)| m.max((x - y).abs()));
    assert!(most > 0. && far.is_finite());
    far / most
}

#[test]
fn half_the_step_gives_the_same_gains() {
    let mut whole = template(Family::Balancer, &[]);
    let step = Rational::new(1, (2. / whole.sim.step_s()).round() as u64).unwrap();
    let again = template(Family::Balancer, &[]);
    let mut half = Standing {
        sim: Simulated::new(again.sim.scene, step).unwrap(),
        ..template(Family::Balancer, &[])
    };
    assert_eq!(half.sim.step_s() * 2., whole.sim.step_s());
    let (a, b) = (
        synthesize(&mut whole).unwrap(),
        synthesize(&mut half).unwrap(),
    );
    let d = apart(&gains(&a.1), &gains(&b.1));
    assert!(d < 0.02, "the gains differ by {d}");
}

#[test]
fn a_robot_of_four_times_the_size_has_the_same_gains_in_its_own_units() {
    // Lengths times 4 and times twice as long: the same motion, so the same numbers.
    let mut small = load(&two_wheels(1., 0.25), 0.01);
    let mut large = load(&two_wheels(4., 0.25), 0.02);
    let (a, b) = (
        synthesize(&mut small).unwrap(),
        synthesize(&mut large).unwrap(),
    );
    let d = apart(&gains(&a.1), &gains(&b.1));
    assert!(d < 0.05, "the gains differ by {d}");
}

#[test]
fn it_does_not_matter_from_where_the_robot_is_written_down() {
    let make = |up, joints_left| {
        let mut s = load(&two_wheels_from(1., 0.25, up, joints_left), 0.01);
        let (_, p) = synthesize(&mut s).unwrap();
        (s, p)
    };
    let (_, plain) = make(0., false);
    let (mut s, high) = make(0.3, false);
    let (_, left) = make(0., true);
    for (name, other) in [
        ("an origin over the axle", &high),
        ("joints at one end", &left),
    ] {
        let d = apart(&gains(&plain), &gains(other));
        assert!(
            d < 1e-3,
            "RC2-14 {name} changes the gains by the part {d} of the largest"
        );
    }
    // However far it leans, its wheels stay where they stand.
    s.sim.place(&high.start(0.), &Shift::default()).unwrap();
    let at = s.sim.scene.link_motion("left").unwrap().position_m;
    s.sim.place(&high.start(0.4), &Shift::default()).unwrap();
    let to = s.sim.scene.link_motion("left").unwrap().position_m;
    for i in 0..3 {
        assert!(
            (at[i] - to[i]).abs() < 1e-9,
            "RC2-14 a lean lifts the wheels: {at:?} {to:?}"
        );
    }
}

#[test]
fn a_mass_below_the_axle_hangs_there_and_is_not_turned_over() {
    let mut s = load(&two_wheels(1., -0.05), 0.02);
    let (class, mut p) = synthesize(&mut s).unwrap();
    assert_eq!(class.name(), "balancing");
    let Pilot::Balancing(c) = &p else {
        panic!("two wheels balance")
    };
    assert!(
        c.lean_rad.abs() < 1e-9,
        "RC2-14 a hanging robot is to stand on its head: {} rad",
        c.lean_rad
    );
    // Let go from the side it swings back, and the controller keeps it in its place.
    let start = p.start(0.3);
    s.sim.place(&start, &Shift::default()).unwrap();
    let stay = p.ahead(&s.sim.sense().unwrap(), 0., 1., G);
    let how = (s.inputs.as_slice(), s.timing);
    let see = |_: f64, _: &Sensed, _: &Target| true;
    let t = pilot::run(&mut p, &mut s.sim, how, &stay, (&start, 5.), see).unwrap();
    assert!(!t.fell && t.end_error_m < 0.02, "{t:?}");
}

#[test]
fn a_delay_of_ten_periods_is_no_reason_to_give_up() {
    let mut s = load(&two_wheels(1., 0.25), 0.002);
    s.timing.delay_s = 0.02;
    synthesize(&mut s).unwrap();
    // A time that no run could keep is one.
    s.timing.period_s = 0.003;
    let made = synthesize(&mut s);
    let Err(No::NotSynthesizable { reason, .. }) = made else {
        panic!("{made:?}")
    };
    assert!(reason.contains("control period of 3 ms"), "{reason}");
}

#[test]
fn a_light_balancer_on_speed_servos_gets_a_controller_with_half_a_period_of_delay() {
    // Its wheels turn as commanded within a period, so their speed and the drive that still waits are the same number.
    let light = [
        ("body_mass", "1kg"),
        ("com_height", "150mm"),
        ("wheel_radius", "35mm"),
        ("control_delay", "10ms"),
    ];
    let (class, _) = synthesize(&mut template(Family::Balancer, &light)).unwrap();
    assert_eq!(class.name(), "balancing");
}

#[test]
fn an_axle_through_the_mass_centre_cannot_balance_and_the_motion_is_named() {
    let made = synthesize(&mut load(&two_wheels(1., 0.), 0.02));
    let Err(No::NotSynthesizable {
        reason,
        mode: Some(mode),
    }) = made
    else {
        panic!("{made:?}")
    };
    // The wheels turn the body one way and roll the robot the other way: one motion of both together stays, in places
    // or in speeds.
    let both = |tilt, way| mode.contains(tilt) && mode.contains(way);
    assert!(
        both("tilt ", "distance ") || both("tilt rate ", "speed "),
        "{mode}"
    );
    assert!(reason.contains(&mode));
}

/// What a mirror that swaps left and right makes of a position or a velocity, and of a turn.
fn flip(p: Point) -> Point {
    [p[0], -p[1], p[2]]
}

fn flip_turn(p: Point) -> Point {
    [-p[0], p[1], -p[2]]
}

/// For each input the one on the other side, and the sign that the mirror gives its joint.
fn other_side(m: &Mechanism, s: &Standing) -> Vec<(usize, f64)> {
    let axis = |link: usize| match m.links[link].motion {
        Motion::Turn { axis, .. } => axis,
        other => panic!("{other:?}"),
    };
    let swapped = |n: &str| match n.contains("left") {
        true => n.replace("left", "right"),
        false => n.replace("right", "left"),
    };
    s.inputs
        .iter()
        .map(|i| {
            let name = swapped(&m.links[i.link].name);
            let twin = s
                .inputs
                .iter()
                .position(|o| m.links[o.link].name == name)
                .unwrap_or_else(|| panic!("no `{name}`"));
            let (a, b) = (flip_turn(axis(i.link)), axis(s.inputs[twin].link));
            (twin, a.iter().zip(b).map(|(x, y)| x * y).sum::<f64>())
        })
        .collect()
}

#[test]
fn a_mirrored_robot_gets_mirrored_commands() {
    for (family, edits) in [
        (Family::Balancer, &[][..]),
        (Family::Cart, &FOUR[..]),
        (Family::Legged, &[][..]),
    ] {
        let mut s = template(family, edits);
        let twins = other_side(&s.m, &s);
        assert!(twins.iter().all(|t| (t.1.abs() - 1.).abs() < 1e-12));
        let rest = s.sim.sense().unwrap();
        let (_, pilot) = synthesize(&mut s).unwrap();
        // Off its place by a little in every way. The legged one stands: which pair lifts first is no matter of sides.
        let small = 1e-3;
        let (a, b) = (small / 2., -small);
        let turn = [1., a, b, 1.5 * small];
        let size = turn.iter().map(|x| x * x).sum::<f64>().sqrt();
        let now = Sensed {
            position: std::array::from_fn(|i| rest.position[i] + small * [1., -2., 0.5][i]),
            quat_wxyz: turn.map(|x| x / size),
            velocity: [small, 2. * small, -small],
            spin: [2. * small, -small, 3. * small],
            joints: rest
                .joints
                .iter()
                .enumerate()
                .map(|(i, j)| JointState {
                    at: j.at + small * (i as f64 - 1.3),
                    rate: small * (2. - i as f64),
                })
                .collect(),
        };
        let mut joints = vec![JointState::default(); now.joints.len()];
        for (j, &(twin, sign)) in now.joints.iter().zip(&twins) {
            joints[twin] = JointState {
                at: sign * j.at,
                rate: sign * j.rate,
            };
        }
        let [w, x, y, z] = now.quat_wxyz;
        let mirrored = Sensed {
            position: flip(now.position),
            quat_wxyz: [w, -x, y, -z],
            velocity: flip(now.velocity),
            spin: flip_turn(now.spin),
            joints,
        };
        let (at, heading) = pilot.place(&rest);
        assert!(at[1].abs() < 1e-9 && heading.abs() < 1e-9);
        let moving = !matches!(pilot, Pilot::Walking(_));
        let target = Target {
            at: [at[0] + 2. * small, 3. * small],
            heading: 4. * small,
            speed: if moving { 0.2 } else { 0. },
            turn_rate: if moving { 0.1 } else { 0. },
        };
        let other = Target {
            at: [target.at[0], -target.at[1]],
            heading: -target.heading,
            turn_rate: -target.turn_rate,
            ..target
        };
        let one = pilot.clone().command(&now, &target);
        let two = pilot.clone().command(&mirrored, &other);
        let expected: Vec<f64> = twins.iter().map(|&(twin, sign)| sign * two[twin]).collect();
        // The two sides must differ in the first place, or the mirror has nothing to show.
        assert!(apart(&one, &two) > 1e-3, "{family:?}: {one:?}");
        let d = apart(&one, &expected);
        assert!(d < 1e-6, "{family:?}: {d}\n{one:?}\n{expected:?}");
    }
}

#[test]
fn heavy_carts_on_four_driven_wheels_can_turn() {
    // To turn they drag their wheels sideways, which takes most of the torque of these motors.
    let heavy = [
        ("rear_left", "driven"),
        ("rear_right", "driven"),
        ("body_mass", "29kg"),
        ("wheel_radius", "59mm"),
        ("wheelbase", "185mm"),
        ("track", "151mm"),
        ("axle_torque", "9.2Nm"),
    ];
    let loaded = [
        ("rear_left", "driven"),
        ("rear_right", "driven"),
        ("body_mass", "7kg"),
    ];
    for (edits, track, base) in [(&heavy[..], 0.151, 0.185), (&loaded[..], 0.24, 0.32)] {
        let (_, made) = synthesize(&mut template(Family::Cart, edits)).unwrap();
        let Pilot::Rolling(c) = made else {
            panic!("a cart rolls")
        };
        // Where the friction of four equally loaded wheels that slip has no moment left. No cart turns faster.
        let most = f64::powi(track, 2) / f64::hypot(track, base).powi(2);
        let of = c.turn_ratio;
        assert!((0.1..1.1 * most).contains(&of), "{edits:?}: {of} of {most}");
    }
}

/// The whole speed is asked for at once, which the servos of strong motors answer with their full torque.
#[test]
fn carts_with_strong_motors_drive_off() {
    for (torque, friction, speed) in [("4.8Nm", 0.3, 0.2), ("12Nm", 0.3, 0.6), ("12Nm", 0.8, 0.3)] {
        let edits = [&CASTERS[..], &[("axle_torque", torque)]].concat();
        let mut s = plant::stand(&design(Family::Cart, &edits), friction, None).unwrap();
        let Class::Wheeled(rolling) = classify(&s.m, &s.inputs).unwrap() else {
            panic!("a cart rolls")
        };
        let mut command = vec![0.; s.inputs.len()];
        for w in &rolling.driven {
            command[w.input] = w.sense * speed / w.radius_m;
        }
        let from = s.sim.sense().unwrap().position;
        s.sim.hold(&command, 1000).unwrap();
        let to = s.sim.sense().unwrap().position;
        let share = (to[0] - from[0]).hypot(to[1] - from[1]) / (2. * speed);
        assert!(
            (0.8..1.).contains(&share),
            "RC2-14 a cart with {torque} on friction {friction} drives {share} of the way at {speed} m/s"
        );
    }
}

#[test]
fn a_cart_with_two_casters_turns_as_its_wheels_ask() {
    let mut s = template(Family::Cart, &CASTERS);
    let (_, made) = synthesize(&mut s).unwrap();
    let Pilot::Rolling(c) = made else {
        panic!("a cart rolls")
    };
    assert!((c.turn_ratio - 1.).abs() < 0.2, "{}", c.turn_ratio);
}

#[test]
fn a_cart_with_the_casters_of_the_template_keeps_to_a_circle() {
    let mut s = template(Family::Cart, &CASTERS);
    let (_, mut p) = synthesize(&mut s).unwrap();
    let start = p.start(0.);
    s.sim.place(&start, &Shift::default()).unwrap();
    let here = s.sim.sense().unwrap();
    let (from, heading) = p.place(&here);
    let radius_m = 0.5;
    let course = Course {
        path: Path::Eight {
            from,
            heading,
            radius_m,
        },
        length_m: Path::eight_length(radius_m) / 2.,
        ..p.ahead(&here, 0., p.usual_speed(G), G)
    };
    let how = (s.inputs.as_slice(), s.timing);
    let t = pilot::run(&mut p, &mut s.sim, how, &course, (&start, 1.), |_, _, _| {
        true
    })
    .unwrap();
    // The same limit as for the whole figure of eight in `scripts/e2e/control_synth.sh`.
    assert!(
        !t.fell && t.mean_error_m < 0.05,
        "RC2-14 its casters steer the cart and not its drives\n{t:?}"
    );
}

#[test]
fn a_balancer_gets_up_and_goes_back_to_its_place() {
    let mut s = template(Family::Balancer, &[]);
    let (_, mut p) = synthesize(&mut s).unwrap();
    let start = p.start(8_f64.to_radians());
    s.sim.place(&start, &Shift::default()).unwrap();
    // Its place is half a metre behind it, against the lean.
    let mut course = p.ahead(&s.sim.sense().unwrap(), 0., 1., G);
    let Path::Line { from, .. } = &mut course.path else {
        panic!("straight ahead is a line")
    };
    from[0] -= 0.5;
    let how = (s.inputs.as_slice(), s.timing);
    let t = pilot::run(
        &mut p,
        &mut s.sim,
        how,
        &course,
        (&start, 9.5),
        |_, _, _| true,
    )
    .unwrap();
    assert!(
        !t.fell,
        "RC2-14 the balancer falls from a lean of 8 degrees\n{t:?}"
    );
    assert!(
        t.end_error_m < 0.05 && t.end_speed_m_s < 0.02,
        "RC2-14 the balancer does not go back to its place\n{t:?}"
    );
}

#[test]
fn a_robot_goes_where_its_base_looks() {
    let written = |family, edits: &[(&str, &str)]| {
        design(family, edits).compile(true).unwrap().mjcf().unwrap()
    };
    let legged = written(Family::Legged, &[]);
    let cart = written(Family::Cart, &FOUR);
    let two = two_wheels(1., 0.25);
    for (xml, period_s, degrees) in [
        (&cart, 0.02, 90_f64),
        (&two, 0.01, 90.),
        (&cart, 0.02, 180.),
        (&two, 0.01, -90.),
        (&legged, 0.02, 180.),
        (&legged, 0.02, -90.),
    ] {
        // The first body is the base. It is turned about the vertical before anything looks at the robot.
        let angle = degrees.to_radians();
        let (y, x) = (angle / 2.).sin_cos();
        let turned = format!(r#"<body quat="{x} 0 0 {y}" name="#);
        let mut s = load(&xml.replacen("<body name=", &turned, 1), period_s);
        let (class, mut p) = synthesize(&mut s).unwrap();
        let start = p.start(0.);
        s.sim.place(&start, &Shift::default()).unwrap();
        let rest = s.sim.sense().unwrap();
        let (from, heading) = p.place(&rest);
        let (ahead, aside) = (angle.cos(), angle.sin());
        let off = heading.cos() * ahead + heading.sin() * aside;
        assert!(
            off > 1. - 1e-9,
            "RC2-14 a {} robot turned by {degrees} degrees looks along {heading} rad",
            class.name()
        );
        let course = p.ahead(&rest, 0.5, p.usual_speed(G), G);
        let how = (s.inputs.as_slice(), s.timing);
        let see = |_: f64, _: &Sensed, _: &Target| true;
        let t = pilot::run(&mut p, &mut s.sim, how, &course, (&start, 2.), see).unwrap();
        let (to, _) = p.place(&s.sim.sense().unwrap());
        assert!(
            !t.fell
                && (to[0] - from[0] - 0.5 * ahead).abs() < 0.03
                && (to[1] - from[1] - 0.5 * aside).abs() < 0.03,
            "RC2-14 a {} robot turned by {degrees} degrees does not go where it looks\n{from:?} {to:?} {t:?}",
            class.name()
        );
    }
}

/// A mission sets a robot down where it starts, which is not where its file had it.
#[test]
fn a_walker_sets_off_from_where_it_stands() {
    let mut s = template(Family::Legged, &[]);
    let (_, mut p) = synthesize(&mut s).unwrap();
    let start = Shift {
        base: [1.5, -0.8, 0.],
        turn: [0., 0., 0.9],
        joints: vec![0.; s.inputs.len()],
    };
    s.sim.place(&start, &Shift::default()).unwrap();
    let course = p.ahead(&s.sim.sense().unwrap(), 0.3, p.usual_speed(G), G);
    let how = (s.inputs.as_slice(), s.timing);
    let see = |_: f64, _: &Sensed, _: &Target| true;
    let t = pilot::run(&mut p, &mut s.sim, how, &course, (&start, 2.), see).unwrap();
    assert!(
        !t.fell && t.end_error_m < 0.05,
        "RC2-14 a walker that is set down elsewhere falls\n{t:?}"
    );
}

#[test]
fn a_cart_beside_its_line_goes_back_to_it() {
    let mut s = template(Family::Cart, &FOUR);
    let (_, mut p) = synthesize(&mut s).unwrap();
    let start = p.start(0.);
    s.sim.place(&start, &Shift::default()).unwrap();
    let speed = p.usual_speed(G);
    let mut course = p.ahead(&s.sim.sense().unwrap(), 1.5, speed, G);
    let Path::Line { from, .. } = &mut course.path else {
        panic!("straight ahead is a line")
    };
    from[1] += 0.1;
    let how = (s.inputs.as_slice(), s.timing);
    let t = pilot::run(&mut p, &mut s.sim, how, &course, (&start, 1.), |_, _, _| {
        true
    })
    .unwrap();
    assert!(
        !t.fell && t.end_error_m < 0.02,
        "RC2-14 the cart does not go back to its line\n{t:?}"
    );
}
