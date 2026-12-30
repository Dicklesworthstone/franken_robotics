//! What a mission does to a robot, against numbers worked out by hand. The robot is a box of 2 kg, 0.2 m long and wide and
//! 0.1 m high.
use super::{
    super::{
        Asked,
        tests::{folder, mission},
    },
    *,
};
use frob_fsim::referee::scene::SceneOptions;
use std::fs;

const STEP_S: f64 = 0.002;

/// The box on this mission, with nothing that drives it.
fn box_on(mission: &str) -> (Lab, Cell) {
    let dir = folder("");
    fs::write(dir.join("m.ftask"), mission).unwrap();
    let mut lab = Lab::new(&dir);
    let asked = Asked {
        mission: Some("m.ftask".into()),
        controller: Some("none".into()),
        ..Asked::of("slider.xml", 1, 0..1)
    };
    let mut cells = lab.add(&asked).unwrap();
    (lab, cells.pop().unwrap())
}

fn run((lab, cell): &(Lab, Cell)) -> Record {
    let done = lab.serve(cell, &|| false, &mut |_, _| ControlFlow::Continue(()));
    done.unwrap().unwrap()
}

#[test]
fn a_box_slides_off_a_smooth_slope_when_the_closed_form_says_so() {
    let slope = |friction: &str| {
        let world = format!(
            r#""family":"slope","slope":"10deg","friction":"{friction}","start":{{"segment":1}}"#
        );
        let it = r#""channel":"body.moved","comparator":"<=","threshold":"20mm","scale":"10mm""#;
        run(&box_on(&mission(&world, it)))
    };
    let held = slope("0.8");
    assert_eq!((held.status, held.failure), (Status::Completed, None));
    assert_eq!(held.ticks, 250);
    let margin = held.margins[0].margin.unwrap();
    assert!((1.9..=2.).contains(&margin), "{margin}");

    let slid = slope("0.1");
    assert_eq!(slid.status, Status::FailedTask);
    let (step, what) = slid.failure.unwrap();
    assert_eq!(what, "it");
    // It gains g (sin a - 0.1 cos a) along the slope, and the mission counts the level part of the way.
    let (sin, cos) = 10_f64.to_radians().sin_cos();
    let expected = (2. * 0.02 / (9.81 * (sin - 0.1 * cos) * cos)).sqrt() / STEP_S;
    let off = step as f64 / expected - 1.;
    assert!(off.abs() < 0.04, "step {step} and not {expected}");
    assert!(slid.margins[0].margin.unwrap() < 0.);
}

#[test]
fn a_push_acts_once_at_its_time_and_in_its_direction() {
    let world = r#""family":"flat","friction":"0.1","width":"4m",
"push":{"impulse":"2N s","direction":"90deg","time":"0.1s"}"#;
    let it = r#""channel":"body.speed","operator":"eventually","comparator":">=","threshold":"0.9m/s","scale":"1m/s""#;
    let on = box_on(&mission(world, it));
    let pushed = run(&on);
    // 2 N s on 2 kg make 1 m/s, of which friction takes 2 mm/s in the first step.
    let (step, over) = pushed.margins[0].decided.unwrap();
    assert_eq!(step, 51);
    assert!((over - 0.098).abs() < 2e-3, "{over}");

    let (lab, cell) = &on;
    let mut at = [0.; 3];
    let mut watch = |tick: u64, scene: &mut RefereeScene| {
        if tick == 100 {
            at = scene.link_motion("box").unwrap().position_m;
        }
        ControlFlow::Continue(())
    };
    lab.serve(cell, &|| false, &mut watch).unwrap();
    // To the left for 0.1 s, 5 mm less far for the friction.
    assert!(at[0].abs() < 1e-3, "{at:?}");
    assert!((at[1] - 0.0951).abs() < 2e-3, "{at:?}");
}

#[test]
fn a_box_that_is_told_to_stand_may_not_back_up_either() {
    let pushed = |start: &str| {
        let world = format!(
            r#""family":"flat","friction":"0.1","push":{{"impulse":"2N s","direction":"180deg","time":"0.1s"}}{start}"#
        );
        let it = r#""channel":"body.tilt","comparator":"<=","threshold":"30deg","scale":"10deg""#;
        run(&box_on(&mission(&world, it)))
    };
    let free = pushed("");
    assert_eq!((free.status, free.failure), (Status::Completed, None));
    let bound = pushed(r#","start":{"back_up":false}"#);
    assert_eq!(bound.status, Status::FailedTask);
    let (step, what) = bound.failure.unwrap();
    assert_eq!(what, "start-rule:back_up");
    // It gets 1 m/s, which friction brakes by 0.981 m/s², and 50 mm are gone after 51.3 ms.
    assert!((75..=77).contains(&step), "step {step}");
}

#[test]
fn a_box_starts_where_its_mission_says() {
    let set_out = |world: &str| {
        let it = r#""channel":"time","comparator":"<=","threshold":"0.1s","scale":"1s""#;
        let (lab, cell) = box_on(&mission(world, it));
        match lab.set_out(&cell, Trip::Own, &MotorStart::default()) {
            Ok(out) => (out.input, out.eye),
            Err(Unfit::World(why)) => panic!("{why}"),
            Err(Unfit::Fault(fault)) => panic!("{fault:?}"),
        }
    };
    let ends = |input: &mut BatchInput<Sent>| match ends(&mut input.scene) {
        Ok(ends) => ends,
        Err(_) => panic!("a box has ends"),
    };
    let out = |input: &mut BatchInput<Sent>, v: [f64; 3]| {
        let [w, x, y, z] = input.scene.link_motion("box").unwrap().quat_wxyz;
        into_body([w, -x, -y, -z], v)
    };
    let near = |a: f64, b: f64| assert!((a - b).abs() < 2e-3, "{a} and not {b}");

    // The world goes level for 1 m before anything stands in the way.
    let (mut input, _) = set_out(r#""family":"flat","friction":"0.8""#);
    near(ends(&mut input)[1], 0.1);
    let gap = r#""family":"lip","lip":"20mm","friction":"0.8","start":{"gap":"50mm"}"#;
    let (mut input, _) = set_out(gap);
    near(ends(&mut input)[1], 0.95);
    let touching = gap.replace("50mm", "0mm");
    near(ends(&mut set_out(&touching).0)[1], 1.);

    // The slope is 2 m long, and the box lies flat on its middle.
    let slope = r#""family":"slope","slope":"10deg","friction":"0.8","start":{"segment":1}"#;
    let (mut input, eye) = set_out(slope);
    let [back, front] = ends(&mut input);
    near(back.midpoint(front), 2.);
    let (sin, cos) = 10_f64.to_radians().sin_cos();
    let up = out(&mut input, UP);
    near(up[0], -sin);
    near(up[2], cos);
    // The file has the middle of the box at height 0, which is 50 mm over the floor.
    near(eye.from[2] + 0.05, tan_height(1., sin / cos, cos));

    let aside = r#""family":"flat","friction":"0.8","start":{"heading":"30deg"}"#;
    let (mut input, mut eye) = set_out(aside);
    let ahead = out(&mut input, AHEAD);
    near(ahead[0], 30_f64.to_radians().cos());
    near(ahead[1], 0.5);
    // Its own turn counts from there.
    let signals = eye.named(&mut input.scene, 0).unwrap();
    let turn = signals
        .iter()
        .find(|(name, _)| *name == "body.turn")
        .unwrap();
    assert!(turn.1.as_ref().unwrap().value < 1e-9);
}

/// Height of the middle of the box over a slope that has risen for `along` metres.
fn tan_height(along: f64, tan: f64, cos: f64) -> f64 {
    along * tan + 0.05 / cos
}

/// A box that nothing holds goes straight on, so every signal of its movement is known.
#[test]
fn the_signals_of_a_free_box_are_those_of_its_motion() {
    let xml = r#"<mujoco><option timestep="0.002" gravity="0 0 0"/><worldbody><body name="box"><freejoint/>
<geom type="box" size="0.1 0.1 0.05" mass="2"/></body></worldbody></mujoco>"#;
    let mut scene = RefereeScene::from_mjcf(xml, &SceneOptions::default()).unwrap();
    let (state, still) = (scene.state(), [0.; 3]);
    let rates = ([1., 0.5, 0.25], [0., 0., 0.5], &[][..]);
    scene
        .start_near(&state, &[], (still, still, &[]), rates)
        .unwrap();
    let mut eye = Eye {
        base: "box".into(),
        up: UP,
        ahead: AHEAD,
        point: still,
        from: still,
        start: [0.; 2],
        way: Way::straight(2.),
        loads: None,
        motors: false,
        step_s: STEP_S,
        last: None,
        left: [None; 2],
    };
    let before = eye.named(&mut scene, 0).unwrap();
    let of = |signals: &[(&str, Option<Sample>)], name: &str| {
        signals.iter().find(|signal| signal.0 == name).unwrap().1
    };
    assert_eq!(of(&before, "way.gone").unwrap().value, 0.);
    assert!(of(&before, "contact.count").is_none());
    for (signal, known) in SIGNALS.iter().zip(&before) {
        assert_eq!(signal.name, known.0);
    }
    let mut after = before;
    for tick in 1..=100 {
        scene.step(&[], Rational::from_raw(1, 500)).unwrap();
        after = eye.named(&mut scene, tick).unwrap();
    }
    let speed = 1.25_f64.sqrt();
    // The name, its value after 0.2 s, and how far it can have been from that since the last step.
    for (name, value, change) in [
        ("time", 0.2, STEP_S),
        ("body.rise", 0.05, 0.25 * STEP_S),
        ("body.tilt", 0., 0.5 * STEP_S),
        ("body.turn", 0.1, 0.5 * STEP_S),
        ("body.speed", speed, 0.),
        ("body.turn_rate", 0.5, 0.),
        ("body.moved", 0.2 * speed, speed * STEP_S),
        ("way.gone", 0.2, speed * STEP_S),
        ("way.error", 0.1, speed * STEP_S),
        ("goal.distance", 1.8, speed * STEP_S),
        ("contact.count", 0., 0.),
        ("contact.slip", 0., 0.),
    ] {
        let sample = of(&after, name).unwrap();
        assert!((sample.value - value).abs() < 1e-6, "{name}: {sample:?}");
        assert!((sample.change - change).abs() < 1e-5, "{name}: {sample:?}");
    }
    for name in [
        "joint.load",
        "body.clearance",
        "bus.voltage",
        "battery.charge",
    ] {
        assert!(of(&after, name).is_none(), "{name}");
    }
}

#[test]
fn a_course_goes_on_beyond_its_goal_and_the_laws_follow_the_ground() {
    let way = Way::new(vec![[0., 0.], [1., 0.], [1., 2.]]).unwrap();
    assert_eq!(beyond(&way), [[0., 0.], [1., 0.], [1., 2.1]]);

    let it = r#""channel":"time","comparator":"<=","threshold":"0.1s","scale":"1s""#;
    let needs = |world: &str| {
        let spec = TaskSpec::read(mission(world, it).as_bytes()).unwrap();
        Mission::new(&spec).unwrap().laws
    };
    assert!(needs(r#""family":"flat""#).is_empty());
    assert_eq!(needs(r#""family":"lip""#), sill::LAWS);
    let course =
        r#""family":"course","segments":[{"family":"slope"},{"family":"stairs"},{"family":"lip"}]"#;
    let slope = ["slope.slide", "slope.hold", "slope.creep"];
    assert_eq!(needs(course), [&slope[..], &sill::LAWS[..]].concat());
}
