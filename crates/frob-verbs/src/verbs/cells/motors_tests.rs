//! Robots with motors and a battery as cells, and nothing that steers them. A cart stands on a slope, so its two front
//! wheels hold it and their windings warm up. A robot with four legs stands on the floor, and its knees carry it.
use super::{
    super::{
        Asked, profile,
        tests::{folder, mission},
    },
    *,
};
use frob_arena::cells::{Record, Status};
use frob_design::{Design, Family};
use frob_fsim::motor::{Flow, Line};
use std::{
    fs,
    ops::ControlFlow,
    path::{Path, PathBuf},
};

const JOB: &str =
    r#""channel":"winding.temperature","comparator":"<=","threshold":"150degC","scale":"100degC""#;

/// A folder with `cart.fbot`, whose driven wheels have this motor and this battery.
fn with_cart(motor: &str, battery: &str) -> PathBuf {
    with_robot(Family::Cart, "cart.fbot", &cards(motor, battery))
}

fn cards<'a>(motor: &'a str, battery: &'a str) -> [(&'a str, &'a str); 2] {
    [("motor_card", motor), ("battery", battery)]
}

fn with_robot(family: Family, name: &str, changes: &[(&str, &str)]) -> PathBuf {
    let dir = folder("");
    let robot = Design::new(family).unwrap();
    let robot = robot.edited(changes).unwrap().0;
    let robot = robot.canonical_bytes().unwrap();
    fs::write(dir.join(name), robot.as_bytes()).unwrap();
    dir
}

/// The cart on a slope of 10 degrees, with these members in its world besides.
fn on_the_slope(dir: &Path, start: &str, job: &str) -> (Lab, Cell) {
    let world = format!(
        r#""family":"slope","slope":"10deg","friction":"0.8","start":{{"segment":1{start}}}{job}"#
    );
    left_alone(dir, "cart.fbot", &world)
}

fn left_alone(dir: &Path, robot: &str, world: &str) -> (Lab, Cell) {
    fs::write(dir.join("m.ftask"), mission(world, JOB)).unwrap();
    let mut lab = Lab::new(dir);
    let asked = Asked {
        mission: Some("m.ftask".into()),
        controller: Some("none".into()),
        ..Asked::of(robot, 1, 0..1)
    };
    let mut cells = lab.add(&asked).unwrap();
    (lab, cells.pop().unwrap())
}

fn run(lab: &mut Lab, cell: &Cell) -> Record {
    lab.warm_up([cell], &|| false).unwrap();
    let mut watch = |_: u64, _: &mut _| ControlFlow::Continue(());
    lab.execute(cell, &|| false, &mut watch).unwrap().unwrap()
}

fn margin<'a>(record: &'a Record, name: &str) -> &'a frob_arena::cells::Margin {
    let mut rows = record.margins.iter();
    rows.find(|row| row.requirement == name).unwrap()
}

#[test]
fn an_address_says_how_full_and_how_warm_a_run_starts() {
    let dir = with_cart("hub-motor", "li-ion-24v");
    let (lab, cell) = on_the_slope(&dir, r#","charge":"40%","winding":"80degC""#, "");
    assert!(cell.motors.starts_with("motors:"), "{}", cell.motors);
    assert_eq!(cell.battery, "charge:0.4");
    assert_eq!(cell.winding, "soaked:80");
    lab.check_motors(&cell).unwrap();
    let (start, steady) = stated(&cell).unwrap();
    assert_eq!((start.charge, steady), (0.4, false));
    assert_eq!(start.winding_k, [ZERO_CELSIUS_K + 80.]);

    // A mission states the start, so that an address which says something else is none of its cells.
    let wrong = |battery: &str, winding: &str| {
        let cell = Cell {
            battery: battery.into(),
            winding: winding.into(),
            ..cell.clone()
        };
        match lab.check_motors(&cell) {
            Err(HandlerFault::Refused { fields, .. }) => fields.observed,
            other => panic!("{battery} {winding}: {other:?}"),
        }
    };
    assert_eq!(wrong("charge:1", "soaked:80"), "battery charge:1");
    assert_eq!(wrong("charge:0.4", "cold"), "winding cold");
    // One start has one spelling.
    for battery in ["charge:0.40", "charge:1.5", "charge:-0", "full"] {
        assert_eq!(wrong(battery, "soaked:80"), format!("battery {battery}"));
    }
    for winding in ["soaked:80.0", "soaked:301", "warm"] {
        assert_eq!(wrong("charge:0.4", winding), format!("winding {winding}"));
    }
}

#[test]
fn a_cell_without_a_mission_starts_full_and_cold_unless_its_address_says_more() {
    let dir = with_cart("hub-motor", "li-ion-24v");
    let mut lab = Lab::new(&dir);
    let asked = Asked {
        scene: Some("flat:0.8".into()),
        seconds: Some("0.02".into()),
        task: Some(NONE.into()),
        ..Asked::of("cart.fbot", 1, 0..1)
    };
    let cell = lab.add(&asked).unwrap().pop().unwrap();
    assert_eq!((cell.step, cell.ticks), ((1, 2000), 40));
    let half = Asked {
        half_step: true,
        ..asked.clone()
    };
    let half = lab.add(&half).unwrap().pop().unwrap();
    assert_eq!((half.step, half.ticks), ((1, 4000), 80));
    assert_eq!((&*cell.battery, &*cell.winding), ("charge:1", "cold"));
    let cold = run(&mut lab, &cell);
    let warm = Cell {
        battery: "charge:0.5".into(),
        winding: "soaked:80".into(),
        ..cell.clone()
    };
    lab.check_motors(&warm).unwrap();
    let warm = run(&mut lab, &warm);
    let of = |record: &Record, name: &str| record.measures[&format!("motors.{name}")];
    assert!((of(&cold, "charge") - 1.).abs() < 1e-3);
    assert!((of(&warm, "charge") - 0.5).abs() < 1e-3);
    let hottest = "hottest_k/front_left";
    assert!((of(&cold, hottest) - AMBIENT_K).abs() < 0.1);
    assert!((of(&warm, hottest) - ZERO_CELSIUS_K - 80.).abs() < 0.1);
    assert_ne!(cold.start_digest, warm.start_digest);

    // No job makes it steady, and a robot does not change its motors.
    for wrong in [
        Cell {
            winding: STEADY.into(),
            ..cell.clone()
        },
        Cell {
            motors: "motors:0".into(),
            ..cell.clone()
        },
        Cell {
            battery: NONE.into(),
            ..cell.clone()
        },
    ] {
        assert!(lab.check_motors(&wrong).is_err(), "{wrong:?}");
    }
}

#[test]
fn robots_that_are_compared_run_in_the_same_steps_under_one_profile_that_passes_there() {
    let dir = with_cart("hub-motor", "li-ion-24v");
    let ideal = Design::new(Family::Cart).unwrap();
    let ideal = ideal.canonical_bytes().unwrap();
    fs::write(dir.join("ideal.fbot"), ideal.as_bytes()).unwrap();
    let world = r#""family":"lip","lip":"5mm","friction":"0.8""#;
    let (mut lab, cell) = left_alone(&dir, "cart.fbot", world);
    let names = |cell: &Cell| profile(&cell.profile).unwrap().profile.name.clone();
    assert_eq!((cell.step, &*names(&cell)), ((1, 2000), "round-pgs-noslip"));

    let mut ideal = |longest_step_s| {
        let asked = Asked {
            mission: Some("m.ftask".into()),
            controller: Some("none".into()),
            longest_step_s,
            ..Asked::of("ideal.fbot", 1, 0..1)
        };
        lab.add(&asked).unwrap().pop().unwrap()
    };
    let alone = ideal(f64::INFINITY);
    assert_eq!(
        (alone.step, &*names(&alone)),
        ((1, 500), "round-pgs-noslip-stiff")
    );
    let robots = ["ideal.fbot", "cart.fbot"].map(str::to_owned);
    let longest_s = Lab::new(&dir).longest_step_s(&robots).unwrap();
    let beside = ideal(longest_s);
    assert_eq!((beside.step, beside.profile), (cell.step, cell.profile));
}

#[test]
fn a_long_job_starts_as_warm_as_the_motors_get_in_it() {
    let dir = with_cart("hub-motor", "li-ion-24v");
    let hour = r#","duration":"1h""#;
    let (mut lab, cold) = on_the_slope(&dir, r#","winding":"cold""#, hour);
    let cold = run(&mut lab, &cold);
    assert_eq!(cold.status, Status::Completed, "{cold:?}");

    let (mut lab, steady) = on_the_slope(&dir, "", hour);
    assert_eq!(steady.winding, STEADY);
    let robot = lab.robot_of(&steady).unwrap();
    let cards = robot.motors.as_ref().unwrap();
    let wheels = ["front_left", "front_right"].map(str::to_owned);
    let motors = cards.on(&wheels).unwrap().set.joints;
    let expected = motors.iter().map(|(joint, motor)| {
        let of = |name: &str| cold.measures[&format!("motors.{name}")];
        let mean = of(&format!("square_a2_s/{joint}")) / of("seconds");
        motor.warmed(AMBIENT_K, mean, Some(3600.))
    });
    let expected = expected.fold(0., f64::max);
    let warm = run(&mut lab, &steady);
    let start = warm.measures["motors.start_k"];
    assert!(
        (start - expected).abs() < 1e-9,
        "{start} and not {expected}"
    );
    assert!(start > AMBIENT_K + 0.1, "the motors hold the cart: {start}");
    assert!(warm.measures["motors.hottest_k/front_left"] >= start - 0.1);

    // The hour is judged from the battery, and the shares agree with the account.
    let energy = margin(&warm, "job.energy");
    assert_eq!(energy.basis, "extrapolated");
    let of = |name: &str| warm.measures[&format!("motors.{name}")];
    let need = -of("battery_j") / of("seconds") * 3600.;
    let usable = 150. * 3600.;
    let margin = energy.margin.unwrap();
    assert!((margin - (1. - need / usable)).abs() < 1e-9, "{margin}");
}

#[test]
fn a_robot_that_waits_takes_what_it_takes_to_stand() {
    let dir = with_robot(Family::Legged, "quad.fbot", &cards("qdd-m", "li-ion-24v"));
    let world = r#""family":"flat","friction":"0.8","start":{"winding":"cold"},
"distance":"10m","duration":"1h","speed":"0.5m/s""#;
    let (mut lab, cell) = left_alone(&dir, "quad.fbot", world);
    let second = mission::second(&cell).unwrap();
    assert_eq!(lab.steps_before(&cell).unwrap(), 2 * second);
    let record = run(&mut lab, &cell);
    let stands = record.measures["motors.standing_w"];
    let of = |name: &str| record.measures[&format!("motors.{name}")];
    // Nothing steers it, so that its run is the same rest.
    let whole = -of("battery_j") / of("seconds");
    assert!(
        stands > 0. && (stands / whole - 1.).abs() < 0.3,
        "{stands} W and {whole} W"
    );
}

#[test]
fn nothing_is_said_about_a_battery_that_is_not_there() {
    let account = |lost: f64| {
        let mut flow = Flow::default();
        flow.add(Line::Battery, -100.);
        flow.add(Line::Copper, 100. - lost);
        EnergyAccount {
            seconds: 1.,
            flow,
            moved_j: 100.,
            heat_stored_j: 0.,
            joints: Vec::new(),
            ideal: Vec::new(),
            battery: None,
            events: Vec::new(),
        }
    };
    let warm = Warm::default();
    let say = |account: Option<&EnergyAccount>| supply((account, None), None, &warm, 50.);
    assert_eq!(say(None), Supply::Unknown(BATTERY));
    assert_eq!(say(Some(&account(0.))), Supply::Unknown(BATTERY));
    let ideal = EnergyAccount {
        ideal: vec!["knee".into()],
        ..account(0.)
    };
    assert_eq!(say(Some(&ideal)), Supply::Unknown(BATTERY));
    // RC2-16: a hole of 2 % in the account takes its word.
    let torn = say(Some(&account(2.)));
    assert_eq!(
        torn,
        Supply::Doubtful(ADDS_UP),
        "RC2-16 an account with a hole is believed"
    );
    // Nor is the account at the goal, or a start that a run with a hole has measured.
    let (whole, hole) = (account(0.), account(2.));
    let at_goal = supply((Some(&whole), Some(&hole)), None, &warm, 50.);
    let doubt = Warm {
        doubt: true,
        ..Warm::default()
    };
    let after = supply((Some(&whole), None), None, &doubt, 50.);
    assert_eq!([at_goal, after], [Supply::Doubtful(ADDS_UP); 2]);
}

#[test]
fn what_an_account_misses_counts_as_drawn() {
    let flow = |lines: &[(Line, f64)]| {
        let mut flow = Flow::default();
        lines
            .iter()
            .for_each(|(line, joules)| flow.add(*line, *joules));
        flow
    };
    let before = flow(&[
        (Line::Battery, -10.),
        (Line::Copper, 9.),
        (Line::Kinetic, 1.),
    ]);
    let at_most = |more: &[(Line, f64)]| {
        let mut now = before;
        more.iter()
            .for_each(|(line, joules)| now.add(*line, *joules));
        drawn_at_most(&before, &now)
    };
    // It adds up: 5 J came from the battery, whether the motion kept some of it or gave some.
    assert_eq!(at_most(&[(Line::Battery, -5.), (Line::Copper, 5.)]), 5.);
    let slower = [
        (Line::Battery, -5.),
        (Line::Copper, 6.),
        (Line::Kinetic, -1.),
    ];
    assert_eq!(at_most(&slower), 5.);
    // The time step or a contact made 2 J, or nobody knows where they came from.
    for source in [Line::Integration, Line::Contact] {
        let made = [(Line::Battery, -5.), (Line::Copper, 7.), (source, -2.)];
        assert_eq!(at_most(&made), 7., "{source:?}");
    }
    assert_eq!(at_most(&[(Line::Battery, -5.), (Line::Copper, 7.)]), 7.);
    // What got lost was drawn all the same.
    assert_eq!(at_most(&[(Line::Battery, -5.), (Line::Copper, 3.)]), 5.);
}

/// One wheel has a motor, the other an ideal drive, and nobody knows what that one draws from the battery.
#[test]
fn a_battery_for_some_of_the_joints_leaves_the_job_open() {
    let dir = with_cart("front_left:hub-motor", "li-ion-24v");
    let world = r#""family":"flat","friction":"0.8","start":{"winding":"cold"},"duration":"1h""#;
    let it = r#""channel":"body.moved","comparator":"<=","threshold":"1m","scale":"1m""#;
    fs::write(dir.join("m.ftask"), mission(world, it)).unwrap();
    let mut lab = Lab::new(&dir);
    let asked = Asked {
        mission: Some("m.ftask".into()),
        controller: Some("none".into()),
        ..Asked::of("cart.fbot", 1, 0..1)
    };
    let cell = lab.add(&asked).unwrap().pop().unwrap();
    let record = run(&mut lab, &cell);
    assert_eq!(margin(&record, "it").truth, "satisfied");
    let energy = margin(&record, "job.energy");
    assert_eq!(energy.truth, "unknown");
    assert!(energy.basis.contains("every driven joint"), "{energy:?}");
    assert_eq!(record.status, Status::Unknown);
}

/// The same cart on the same way, once until it is there and once until the horizon: it stands at the goal for the rest,
/// and its job takes neither more time nor more energy for that.
#[test]
fn a_cart_that_waits_at_its_goal_needs_no_more_for_its_job() {
    // With two driven wheels it could not keep its heading.
    let driven = [("rear_left", "driven"), ("rear_right", "driven")];
    let changes = [&cards("hub-motor", "li-ion-24v")[..], &driven].concat();
    let dir = with_robot(Family::Cart, "cart.fbot", &changes);
    let world = r#""family":"flat","friction":"0.8","start":{"winding":"cold"},
"speed":"0.5m/s","distance":"100m","duration":"1h""#;
    let it = r#""channel":"goal.distance","operator":"eventually","comparator":"<=","threshold":"0mm","scale":"1m""#;
    // The goal is 4 m away, a little over 9 s at this speed. The horizon is at 15 s.
    let stays = mission(world, it).replace(r#""horizon_ticks":25"#, r#""horizon_ticks":750"#);
    let [there, stays] = [
        stays.replace(r#""ends":"horizon""#, r#""ends":"goal""#),
        stays,
    ]
    .map(|text| {
        fs::write(dir.join("m.ftask"), text).unwrap();
        let mut lab = Lab::new(&dir);
        let asked = Asked {
            mission: Some("m.ftask".into()),
            controller: Some("auto".into()),
            ..Asked::of("cart.fbot", 1, 0..1)
        };
        let mut cells = lab.add(&asked).unwrap();
        lab.settle(&mut cells, None, true).unwrap();
        run(&mut lab, &cells[0])
    });
    assert!(
        there.ticks + 500 < stays.ticks,
        "{} {}",
        there.ticks,
        stays.ticks
    );
    for name in ["job.time", "job.energy"] {
        let [a, b] = [&there, &stays].map(|record| margin(record, name).margin);
        assert!(a.is_some() && a == b, "{name}: {a:?} and {b:?}");
    }
}
