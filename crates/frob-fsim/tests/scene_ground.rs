//! The fixed bodies of generated worlds under a robot, against closed forms (RC2-15).
#![forbid(unsafe_code)]

use frob_fsim::referee::Rational;
use frob_fsim::referee::scene::{
    FLOOR_PRIORITY, FixedBody, FixedShape, RefereeScene, SceneOptions,
};

const G: f64 = 9.81;
const H: Rational = Rational::from_raw(1, 500);

fn load(body: &str, key: &str) -> RefereeScene {
    let xml = format!(
        r#"<mujoco><option timestep="0.002" cone="elliptic"/><worldbody>{body}</worldbody>{key}</mujoco>"#
    );
    RefereeScene::from_mjcf(&xml, &SceneOptions::default())
        .unwrap_or_else(|e| panic!("load: {e}\n{xml}"))
}

fn run(scene: &mut RefereeScene, seconds: f64) {
    let h = H.to_f64().unwrap();
    for _ in 0..(seconds / h).round() as usize {
        scene.step(&[], H).unwrap_or_else(|e| panic!("step: {e}"));
    }
}

/// Where a ball of 5 cm radius, held over (`x`, `y`) by a vertical slide, comes to rest on a slippery body.
fn rests(shape: &FixedShape, x: f64, y: f64) -> f64 {
    let ball = format!(
        r#"<body name="ball" pos="{x} {y} 0.5"><joint type="slide" axis="0 0 1" damping="2"/>
          <geom type="sphere" size="0.05" mass="1" friction="0 0 0"/></body>"#
    );
    let mut s = load(&ball, "");
    let far_below = FixedBody {
        shape: FixedShape::Below(-3.),
        friction: 0.,
    };
    let body = FixedBody {
        shape: shape.clone(),
        friction: 0.,
    };
    s.add_fixed(&[far_below, body], FLOOR_PRIORITY).unwrap();
    run(&mut s, 2.);
    s.link_motion("ball").unwrap().position_m[2]
}

#[test]
fn every_shape_lies_where_it_was_put() {
    // The ball touches a sloping surface beside its lowest point, so its centre is `lean` radii above it.
    let check = |name: &str, shape: &FixedShape, x: f64, y: f64, expected: f64| {
        let z = rests(shape, x, y);
        // A contact is slightly soft.
        assert!(
            (-1.5e-3..1e-4).contains(&(z - expected)),
            "{name}: the ball rests at {z} m instead of {expected} m"
        );
    };
    check("ground", &FixedShape::Below(-0.3), 4., -5., -0.25);

    let turn = 40_f64.to_radians();
    let (sin, cos) = turn.sin_cos();
    let beam = FixedShape::Box {
        centre: [1., 2., 0.1],
        turn: [(turn / 2.).cos(), 0., 0., (turn / 2.).sin()],
        half: [0.3, 0.05, 0.1],
    };
    check("box", &beam, 1. + 0.25 * cos, 2. + 0.25 * sin, 0.25);
    assert!(
        rests(&beam, 1. + 0.25 * cos, 2. - 0.25 * sin) < -2.9,
        "the box is turned the wrong way"
    );

    let ends = [[-0.3, -0.4, 0.1], [0.3, 0.4, 0.3]];
    let lean = 1.04_f64.sqrt();
    for ends in [ends, [ends[1], ends[0]]] {
        let rod = FixedShape::Rod { ends, radius: 0.05 };
        check("rod", &rod, 0.12, 0.16, 0.24 + 0.1 * lean);
    }

    // Rises by 2 cm to the next column and 3 cm to the next row.
    let grid = FixedShape::Grid {
        centre: [1., 2., 0.1],
        half: [0.2, 0.1],
        columns: 3,
        heights: vec![0., 0.02, 0.04, 0.03, 0.05, 0.07],
        depth: 0.2,
    };
    let lean = (1. + 0.1_f64.powi(2) + 0.15_f64.powi(2)).sqrt();
    let height = 0.1 + 1.5 * 0.02 + 0.75 * 0.03;
    check("grid", &grid, 1.1, 2.05, height + 0.05 * lean);
}

#[test]
fn a_shape_that_is_none_is_refused() {
    let ball = r#"<body><freejoint/><geom type="sphere" size="0.05" mass="1"/></body>"#;
    let refused = |shape: FixedShape, friction: f64| {
        let mut s = load(ball, "");
        s.add_fixed(&[FixedBody { shape, friction }], FLOOR_PRIORITY)
            .is_err()
    };
    let end = [0.1, 0.2, 0.3];
    let point = FixedShape::Rod {
        ends: [end, end],
        radius: 0.1,
    };
    let ragged = FixedShape::Grid {
        centre: [0.; 3],
        half: [1., 1.],
        columns: 3,
        heights: vec![0.; 7],
        depth: 0.1,
    };
    assert!(refused(point, 0.8));
    assert!(refused(ragged, 0.8));
    assert!(refused(FixedShape::Below(f64::NAN), 0.8));
    assert!(refused(FixedShape::Below(0.), -0.1));
    assert!(!refused(FixedShape::Below(0.), 0.8));
}

/// What is left of a spin of 60 rad/s about the vertical after 0.15 s.
fn spin(condim: u8, ground: impl Fn(&mut RefereeScene)) -> f64 {
    let ball = format!(
        r#"<body name="ball" pos="0 0 0.05"><freejoint/>
          <geom type="sphere" size="0.05" mass="1" condim="{condim}" friction="1 0.02 0.0001"/></body>"#
    );
    let key =
        r#"<keyframe><key name="spin" qpos="0 0 0.05 1 0 0 0" qvel="0 0 0 0 0 60"/></keyframe>"#;
    let mut s = load(&ball, key);
    ground(&mut s);
    s.apply_keyframe("spin").unwrap();
    run(&mut s, 0.15);
    s.link_motion("ball").unwrap().angular_rad_s[2]
}

/// The two kinds of floor treat a foot that resists spinning alike, and as its stated 2 cm of torsional friction say.
#[test]
fn a_foot_spins_down_the_same_way_on_every_level_ground() {
    let plane = |s: &mut RefereeScene| s.add_ground(0., 0.8).unwrap();
    let world = |s: &mut RefereeScene| {
        let below = FixedBody {
            shape: FixedShape::Below(-0.1),
            friction: 0.8,
        };
        let stage = FixedBody {
            shape: FixedShape::Box {
                centre: [0., 0., -0.05],
                turn: [1., 0., 0., 0.],
                half: [1., 1., 0.05],
            },
            friction: 0.8,
        };
        s.add_fixed(&[below, stage], s.ground_priority()).unwrap();
    };
    let (a, b) = (spin(6, plane), spin(6, world));
    assert!((a - b).abs() < 1e-6 * a, "{a} and {b} rad/s");
    // Torque 0.02 m * m g on an inertia of 2/5 m r².
    let expected = 60. - 0.15 * 0.02 * G / (0.4 * 0.05 * 0.05);
    assert!((a / expected - 1.).abs() < 0.05, "{a}, expected {expected}");
    // Without a torsional limit of its own the ball spins on.
    let free = spin(3, world);
    assert!(free > 59.9, "{free} rad/s");
}

/// How far a box of friction 1 slides at 2 m/s on a stretch of friction 0.2.
fn slides(priority: Option<i32>, ground: impl Fn(&RefereeScene) -> i32) -> f64 {
    let stated = priority.map_or(String::new(), |p| format!(r#"priority="{p}""#));
    let body = format!(
        r#"<body name="box" pos="0 0 0.05"><freejoint/>
          <geom type="box" size="0.1 0.1 0.05" mass="2" friction="1 0.005 0.0001" {stated}/></body>"#
    );
    let key =
        r#"<keyframe><key name="go" qpos="0 0 0.0495 1 0 0 0" qvel="2 0 0 0 0 0"/></keyframe>"#;
    let mut s = load(&body, key);
    let priority = ground(&s);
    let patch = FixedBody {
        shape: FixedShape::Below(0.),
        friction: 0.2,
    };
    s.add_fixed(&[patch], priority).unwrap();
    s.apply_keyframe("go").unwrap();
    run(&mut s, 1.5);
    s.link_motion("box").unwrap().position_m[0]
}

#[test]
fn the_ground_decides_over_a_robot_that_states_a_priority() {
    let expected = 2. * 2. / (2. * 0.2 * G);
    for stated in [None, Some(0), Some(2)] {
        let way = slides(stated, RefereeScene::ground_priority);
        assert!(
            (way / expected - 1.).abs() < 0.03,
            "priority {stated:?}: {way} m, expected {expected} m"
        );
    }
    // The priority of a plain floor would leave the decision to the robot.
    let way = slides(Some(2), |_| FLOOR_PRIORITY);
    assert!(way < 0.3 * expected, "{way} m");
}

#[test]
fn reach_follows_the_pose() {
    let body = r#"<body pos="1 2 3" quat="0.9238795325112867 0 0 0.3826834323650898"><freejoint/>
      <geom type="box" size="0.1 0.1 0.05" mass="2"/></body>"#;
    let mut s = load(body, "");
    let mut reach = |direction| s.reach_m(direction).unwrap().unwrap();
    assert!((reach([1., 0., 0.]) - (1. + 0.02_f64.sqrt())).abs() < 1e-9);
    assert!((reach([0., -1., 0.]) - (0.02_f64.sqrt() - 2.)).abs() < 1e-9);
    assert!((s.lowest_point_m().unwrap().unwrap() - 2.95).abs() < 1e-9);
}

/// Every foot with a torsional friction of its own needs a pair with every body.
#[test]
fn too_many_contact_pairs_are_refused_by_number() {
    let feet: String = (0..100)
        .map(|i| {
            format!(
                r#"<geom type="sphere" size="0.01" pos="{i} 0 0" mass="1" condim="6" friction="1 {} 0.0001"/>"#,
                0.01 + 0.001 * f64::from(i)
            )
        })
        .collect();
    let mut s = load(&format!("<body><freejoint/>{feet}</body>"), "");
    let step = |i: i32| FixedBody {
        shape: FixedShape::Below(-f64::from(i)),
        friction: 0.8,
    };
    let bodies: Vec<_> = (1..=250).map(step).collect();
    let refusal = s.add_fixed(&bodies, FLOOR_PRIORITY).unwrap_err();
    assert!(
        refusal.to_string().contains("20000 contact pairs"),
        "{refusal}"
    );
}

/// A level floor, and on it a block with an upright face at x = 1 m.
fn lip(height: f64) -> [FixedBody; 2] {
    let block = FixedShape::Box {
        centre: [2., 0., height / 2.],
        turn: [1., 0., 0., 0.],
        half: [1., 1., height / 2.],
    };
    [FixedShape::Below(0.), block].map(|shape| FixedBody {
        shape,
        friction: 0.8,
    })
}

#[test]
fn a_robot_starts_a_stated_gap_before_what_it_touches_first() {
    let ball = r#"<body name="it" pos="0.2 0.1 0.06"><freejoint/><geom type="sphere" size="0.06" mass="1"/></body>"#;
    let crate_ = r#"<body name="it" pos="0.2 0.1 0.05"><freejoint/><geom type="box" size="0.1 0.1 0.05" mass="2"/></body>"#;
    // A ball of 60 mm meets the edge of a 20 mm step while its centre is still before it. Without a step only the place
    // counts where it stands on the floor.
    let before = (0.06_f64.powi(2) - 0.04_f64.powi(2)).sqrt();
    for (robot, ground, touching) in [
        (ball, &lip(0.02)[..], 1. - before),
        (crate_, &lip(0.02)[..], 0.9),
        (ball, &lip(0.02)[..1], 1.),
    ] {
        for gap in [0., 0.05] {
            let mut s = load(robot, "");
            s.add_fixed(ground, FLOOR_PRIORITY).unwrap();
            let by = s.drive_up_to(1., gap).unwrap();
            let at = s.link_motion("it").unwrap().position_m;
            assert!((at[0] - (touching - gap)).abs() < 2e-4, "{at:?}, {gap}");
            assert!((by - (at[0] - 0.2)).abs() < 1e-9, "{by}");
            assert!((at[1] - 0.1).abs() < 1e-9, "{at:?}");
        }
    }
    let mut above = load(&ball.replace("0.06\">", "0.5\">"), "");
    above.add_fixed(&lip(0.02), FLOOR_PRIORITY).unwrap();
    assert!(above.drive_up_to(1., 0.).is_err());
}

#[test]
fn a_robot_stands_on_a_rise_leaning_or_upright() {
    let body = r#"<body name="it" pos="0.2 0.1 3"><freejoint/><geom type="box" size="0.1 0.1 0.05" mass="2"/></body>"#;
    let angle = 20_f64.to_radians();
    let (sin, cos) = angle.sin_cos();
    // Distance of the centre from the plane, across it: half its height, and upright the reach of its lower edge.
    for (upright, out) in [(false, 0.05), (true, 0.1 * sin + 0.05 * cos)] {
        let mut s = load(body, "");
        s.stand_on_rise([1., -0.5, 0.2], angle, upright).unwrap();
        let at = s.link_motion("it").unwrap();
        for (is, expected) in at.position_m.iter().zip([1., -0.5, 0.2 + out / cos]) {
            assert!((is - expected).abs() < 1e-9, "{:?}", at.position_m);
        }
        // Its nose goes up with the plane.
        let lean = if upright { 0. } else { -angle / 2. };
        assert!((at.quat_wxyz[2] - lean.sin()).abs() < 1e-9, "{at:?}");
    }
}

#[test]
fn a_push_goes_through_the_centre_of_mass_and_leaves_the_pose() {
    let key = r#"<keyframe><key name="go" qpos="1 2 3 0 0 0 1" qvel="0.5 0 0 0 0 0"/></keyframe>"#;
    let body = r#"<body name="it"><freejoint/><geom type="sphere" size="0.05" pos="0.1 0 0" mass="1"/>
          <geom type="sphere" size="0.05" pos="-0.1 0.2 0" mass="3"/></body>"#;
    let mut s = load(body, key);
    s.apply_keyframe("go").unwrap();
    let before = s.state();
    s.push([2., -4., 8.]).unwrap();
    let after = s.link_motion("it").unwrap();
    assert_eq!(s.state().q, before.q);
    for (is, expected) in after.linear_m_s.iter().zip([1., -1., 2.]) {
        assert!((is - expected).abs() < 1e-9, "{after:?}");
    }
    assert!(
        after.angular_rad_s.iter().all(|w| w.abs() < 1e-9),
        "{after:?}"
    );

    // What hangs on a joint takes its share of the impulse and stays behind.
    let hangs = r#"<body name="it"><freejoint/><geom type="sphere" size="0.05" mass="3"/><body name="arm">
          <joint type="hinge" axis="0 1 0"/><geom type="sphere" size="0.05" pos="0 0 -0.3" mass="1"/></body></body>"#;
    let mut s = load(hangs, "");
    s.push([2., 0., 0.]).unwrap();
    let base = s.link_motion("it").unwrap().linear_m_s[0];
    let turn = s.link_motion("arm").unwrap().angular_rad_s[1];
    let end = base - 0.3 * turn;
    assert!((3. * base + end - 2.).abs() < 1e-9, "{base} and {end} m/s");
    assert!(end < 0.1 * base, "{base} and {end} m/s");
}

#[test]
fn the_effort_of_a_joint_is_a_share_of_its_stated_limit() {
    let arm = r#"<body><joint name="a" type="hinge" axis="0 0 1"/><geom type="sphere" size="0.05" pos="0.2 0 0" mass="1"/>
          <body pos="0.4 0 0"><joint name="b" type="hinge" axis="0 0 1"/>
          <geom type="sphere" size="0.05" pos="0.2 0 0" mass="1"/></body></body>"#;
    let motors = |limit: &str| {
        format!(
            r#"<actuator><motor joint="a" forcerange="-8 8"/><motor joint="b" {limit}/></actuator>"#
        )
    };
    let mut s = load(arm, &motors(r#"forcerange="-2 2""#));
    let limits = s.effort_limits().unwrap().unwrap();
    for (effort, share) in [([2., -1.], 0.5), ([-6., 1.], 0.75), ([0., 5.], 1.)] {
        s.step(&effort, H).unwrap();
        let is = s.effort_share(&limits);
        assert!((is - share).abs() < 1e-9, "{effort:?}: {is}");
    }
    // Nobody can say how near an unlimited joint is to its limit.
    assert_eq!(load(arm, &motors("")).effort_limits(), Ok(None));
    assert_eq!(load(arm, "").effort_limits(), Ok(None));
}
