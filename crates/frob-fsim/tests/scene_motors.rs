//! Motors, gears and a battery in the place of ideal drives, and the account of the energy, against hand calculations
//! (RC2-16).
#![forbid(unsafe_code)]
#![allow(clippy::print_stdout)] // a failed test shows the whole account

use frob_fsim::motor::{
    AMBIENT_K, Battery, Brownout, Drivetrain, EnergyAccount, Line, MotorEvent, MotorSet, MotorStart,
};
use frob_fsim::referee::Rational;
use frob_fsim::referee::scene::{RefereeScene, SceneOptions};

const G: f64 = 9.81;
const H: Rational = Rational::from_raw(1, 500);
/// Most of the energy that a run moved that its account may miss.
const MISSING: f64 = 0.005;

fn motor() -> Drivetrain {
    Drivetrain {
        rotor_inertia_kg_m2: 1e-4,
        torque_constant_nm_a: 0.1,
        back_emf_v_s: 0.1,
        resistance_ohm: 0.05,
        resistance_at_k: AMBIENT_K,
        copper_per_k: 0.00393,
        magnet_per_k: 0.,
        inductance_q_h: 1e-4,
        inductance_d_h: 1e-4,
        pole_pairs: 14.,
        peak_current_a: 40.,
        continuous_current_a: 12.,
        current_loop_hz: 1500.,
        iron_nm: 0.01,
        eddy_nm_s: 2e-5,
        coulomb_nm: 0.01,
        breakaway_nm: 0.015,
        stribeck_rad_s: 2.,
        viscous_nm_s: 4e-5,
        ratio: 9.,
        stiffness_nm_rad: 10_000.,
        damping_nm_s: 1.5,
        half_backlash_rad: 0.,
        efficiency_forward: 0.95,
        efficiency_back: 0.93,
        thermal_k_w: 1.5,
        heat_capacity_j_k: 100.,
        derate_k: 368.15,
        hottest_k: 403.15,
        gear_heat_share: 0.25,
        supply_v: 48.,
    }
}

fn battery() -> Battery {
    Battery {
        empty_v: 21.,
        full_v: 29.4,
        resistance_ohm: 0.06,
        capacity_wh: 150.,
        cutoff_v: 20.,
        clamp_v: 30.,
        discharge_a: 40.,
        charge_a: 20.,
    }
}

fn load(option: &str, bodies: &str, drives: &str) -> RefereeScene {
    let xml = format!(
        r#"<mujoco><option timestep="0.002" cone="elliptic" {option}/><worldbody>{bodies}</worldbody>
          <actuator>{drives}</actuator></mujoco>"#
    );
    RefereeScene::from_mjcf(&xml, &SceneOptions::default())
        .unwrap_or_else(|e| panic!("load: {e}\n{xml}"))
}

/// Gives the listed joints the same motor, and the robot a battery that is half full.
fn equip(scene: &mut RefereeScene, joints: &[&str], motor: Drivetrain, battery: Option<Battery>) {
    let set = MotorSet {
        joints: joints.iter().map(|j| ((*j).to_owned(), motor)).collect(),
        battery,
        start: MotorStart {
            charge: 0.5,
            winding_k: Vec::new(),
        },
    };
    scene
        .attach_motors(&set)
        .unwrap_or_else(|e| panic!("motors: {e}"));
}

/// Runs for `seconds` with the inputs that `control` gives for the time at the start of each step.
fn run(scene: &mut RefereeScene, h: Rational, seconds: f64, control: impl Fn(f64) -> Vec<f64>) {
    let step = h.to_f64().unwrap();
    for i in 0..(seconds / step).round() as usize {
        scene
            .step(&control(i as f64 * step), h)
            .unwrap_or_else(|e| panic!("step {i}: {e}"));
    }
}

/// A sphere of 2 kg at the end of an arm of 0.4 m that turns up from the level at 0.
const ARM: &str = r#"<body name="arm"><joint name="lift" type="hinge" axis="0 -1 0"/>
    <geom type="sphere" size="0.05" pos="0.4 0 0" mass="2"/></body>"#;
const SERVO: &str = r#"<position name="lift" joint="lift" kp="240" kv="6"/>"#;
const TORQUE: &str = r#"<motor name="lift" joint="lift" gear="1"/>"#;

/// From `a` to `b` in 1.5 s without a jerk.
fn way(a: f64, b: f64, t: f64) -> f64 {
    let x = (t / 1.5).clamp(0., 1.);
    a + (b - a) * x * x * (3. - 2. * x)
}

/// What the bearings take from a rotor that turns at `w` for `h` seconds.
fn bearing(m: &Drivetrain, w: f64, h: f64) -> f64 {
    let slow = (-(w / m.stribeck_rad_s).powi(2)).exp();
    let dry = m.coulomb_nm + (m.breakaway_nm - m.coulomb_nm) * slow;
    (dry * w.abs() + m.viscous_nm_s * w * w) * h
}

/// Moves the arm from `a` to `b`. Gives the account, the end, and the friction of the bearings worked out by hand.
fn moved(a: f64, b: f64) -> (EnergyAccount, f64, f64) {
    let mut scene = load("", ARM, SERVO);
    scene.start_at(&[("lift", a)]).unwrap();
    equip(&mut scene, &["lift"], motor(), Some(battery()));
    let h = H.to_f64().unwrap();
    let mut rubbed = 0.;
    for i in 0..900 {
        let target = way(a, b, f64::from(i) * h);
        scene
            .step(&[target], H)
            .unwrap_or_else(|e| panic!("step {i}: {e}"));
        rubbed += bearing(&motor(), 9. * scene.state().v[0], h);
    }
    let account = scene.energy_account().unwrap().clone();
    println!(
        "{a} to {b} rad: residual {}, {account:#?}",
        account.residual()
    );
    (account, scene.state().q[0], rubbed)
}

fn near(x: f64, expected: f64, share: f64) -> bool {
    (x - expected).abs() <= share * expected.abs()
}

#[test]
fn a_lift_accounts_for_all_it_takes() {
    let (account, end, rubbed) = moved(-1.2, 1.2);
    assert!(
        account.residual().abs() < MISSING,
        "RC2-16 the account of the lift misses energy"
    );
    assert!((end - 1.2).abs() < 0.05, "the arm ends at {end} rad");
    let joint = &account.joints[0];
    let raised = 2. * G * 0.4 * (end.sin() - (-1.2_f64).sin());
    assert!(near(account.flow.get(Line::Potential), raised, 1e-6));
    assert!(near(joint.shaft_j, raised, 0.02), "{}", joint.shaft_j);
    assert!(joint.shaft_j > 0.3 * account.drawn_j());
    // Of what goes into the gear, 95 % come out.
    let gear = (1. / 0.95 - 1.) * joint.shaft_j;
    println!(
        "gear {} by hand {gear}, bearings {} by hand {rubbed}",
        joint.gear_j, joint.friction_j
    );
    assert!(
        near(joint.gear_j, gear, 0.1) && near(joint.friction_j, rubbed, 0.1),
        "RC2-16 the gear takes less than its efficiency says"
    );
    // The heat of the copper is that of the current that holds this load.
    assert!(joint.copper_j > 1. && joint.peak_current_a > 2. * G * 0.4 / 0.9);
    assert_eq!(account.doubt(), None);
}

#[test]
fn what_comes_down_gives_energy_back() {
    let (account, _, _) = moved(1.2, -1.2);
    assert!(
        account.residual().abs() < MISSING,
        "RC2-16 the account of the load that comes down misses energy"
    );
    let released = -account.flow.get(Line::Potential);
    let back = account.flow.get(Line::Battery);
    println!("{back} J of {released} J went back");
    assert!(back > 0.4 * released && back < 0.93 * released);
    let (charge, _) = account.battery.unwrap();
    assert!(charge > 0.5, "the battery is fuller than at the start");
}

/// A battery that takes nothing back leaves it to the resistor on the bus.
#[test]
fn a_battery_that_cannot_be_charged_sends_the_energy_through_the_resistor() {
    let mut scene = load("", ARM, SERVO);
    scene.start_at(&[("lift", 1.2)]).unwrap();
    let closed = Battery {
        charge_a: 0.,
        ..battery()
    };
    equip(&mut scene, &["lift"], motor(), Some(closed));
    run(&mut scene, H, 1.8, |t| vec![way(1.2, -1.2, t)]);
    let account = scene.energy_account().unwrap();
    println!("{account:#?}");
    assert!(account.residual().abs() < MISSING);
    assert!(account.flow.get(Line::BrakeResistor) > 5.);
    assert!(account.flow.get(Line::Battery) < 1e-9);
}

#[test]
fn a_cart_that_climbs_pays_for_its_height() {
    let wheels = [
        ("a", 0.16, 0.17),
        ("b", 0.16, -0.17),
        ("c", -0.16, 0.17),
        ("d", -0.16, -0.17),
    ];
    let bodies: String = wheels
        .iter()
        .map(|(name, x, y)| {
            format!(
                r#"<body name="{name}" pos="{x} {y} 0"><joint name="{name}" type="hinge" axis="0 1 0"/>
                  <geom type="sphere" size="0.06" mass="0.25"/></body>"#
            )
        })
        .collect();
    let drives: String = wheels
        .iter()
        .map(|(name, ..)| {
            format!(
                r#"<velocity name="{name}" joint="{name}" kv="0.4" forcelimited="true" forcerange="-1.2 1.2"/>"#
            )
        })
        .collect();
    let cart = format!(
        r#"<body name="cart" pos="0 0 0.06"><freejoint/>
          <geom type="box" size="0.2 0.1 0.03" mass="5"/>{bodies}</body>"#
    );
    let mut scene = load("", &cart, &drives);
    scene.add_ground(0., 0.8).unwrap();
    let slope = 10_f64.to_radians();
    scene.slope([1., 0., 0.], slope).unwrap();
    let hub = Drivetrain {
        ratio: 1.,
        torque_constant_nm_a: 0.5,
        back_emf_v_s: 0.5,
        rotor_inertia_kg_m2: 5e-4,
        ..motor()
    };
    equip(&mut scene, &["a", "b", "c", "d"], hub, Some(battery()));
    run(&mut scene, H, 2., |_| vec![0.5 / 0.06; 4]);
    let at = scene.link_motion("cart").unwrap().position_m;
    let account = scene.energy_account().unwrap();
    println!("at {at:?}: residual {}, {account:#?}", account.residual());
    assert!(at[0] > 0.6 && at[0] < 1., "the cart is at {} m", at[0]);
    assert!(account.residual().abs() < MISSING);
    let raised = 6. * G * (at[0] * slope.sin() + (at[2] - 0.06) * slope.cos());
    assert!(near(account.flow.get(Line::Potential), raised, 1e-6));
    assert!(account.drawn_j() > raised);
    // The motors obey the limit of 1.2 Nm that the file states.
    let most = account.joints.iter().map(|j| j.peak_current_a);
    assert!(most.fold(0., f64::max) <= 1.2 / 0.5 + 1e-9);
}

/// A box with an arm whose motor holds it level.
const HELD: &str = r#"<body name="box" pos="0 0 0.35"><freejoint/>
    <geom type="box" size="0.1 0.1 0.05" mass="5"/>
    <body name="arm" pos="0 0 0.05"><joint name="lift" type="hinge" axis="0 -1 0"/>
      <geom type="sphere" size="0.03" pos="0.3 0 0" mass="0.5"/></body></body>"#;

#[test]
fn a_drop_shows_what_the_time_step_makes() {
    let shares = [500, 2000].map(|per_second| {
        let mut scene = load("", HELD, SERVO);
        scene.add_ground(0., 0.8).unwrap();
        equip(&mut scene, &["lift"], motor(), Some(battery()));
        run(&mut scene, Rational::from_raw(1, per_second), 0.6, |_| {
            vec![0.]
        });
        let account = scene.energy_account().unwrap();
        println!(
            "1/{per_second} s: residual {}, {account:#?}",
            account.residual()
        );
        assert!(account.residual().abs() < MISSING, "{per_second}");
        // Both fall 0.3 m, and the contact takes that.
        let fall = 5.5 * G * 0.3;
        assert!(near(-account.flow.get(Line::Potential), fall, 0.03));
        assert!(near(account.flow.get(Line::Contact), fall, 0.1));
        account.integration().abs()
    });
    println!("the time step makes or takes {shares:?} of the energy");
    assert!(shares[0] < 0.015 && shares[1] < 0.5 * shares[0]);
}

/// Winding that follows a stalled motor quickly: 2 J/K behind 1.5 K/W are 3 s.
fn quick() -> Drivetrain {
    Drivetrain {
        resistance_ohm: 0.2,
        heat_capacity_j_k: 2.,
        ..motor()
    }
}

/// A body that no motor moves noticeably.
const ROCK: &str = r#"<body name="rock"><joint name="lift" type="hinge" axis="0 -1 0"/>
    <inertial pos="0 0 0" mass="1" diaginertia="1e5 1e5 1e5"/></body>"#;

#[test]
fn a_stalled_motor_warms_as_worked_out_and_then_gives_up_current() {
    let hold = |torque: f64, seconds: f64| {
        let mut scene = load(r#"gravity="0 0 0""#, ROCK, TORQUE);
        equip(&mut scene, &["lift"], quick(), None);
        run(&mut scene, H, seconds, |_| vec![torque]);
        scene.energy_account().unwrap().clone()
    };
    // 9 Nm behind a gear of 9 and 0.1 Nm/A are 10 A.
    let account = hold(9., 6.);
    let joint = &account.joints[0];
    let expected = quick().warmed(AMBIENT_K, 100., Some(6.));
    println!("{} K, by hand {expected} K", joint.winding_k);
    assert!(
        near(joint.square_a2_s, 600., 0.005),
        "{}",
        joint.square_a2_s
    );
    assert!(near(
        joint.winding_k - AMBIENT_K,
        expected - AMBIENT_K,
        0.02
    ));
    assert!(near(
        account.heat_stored_j,
        2. * (expected - AMBIENT_K),
        0.02
    ));
    assert!(account.residual().abs() < MISSING);
    assert!(account.events.is_empty(), "{:?}", account.events);

    // The largest current of 40 A brings the winding to 95 °C, from where on it falls to nothing at 130 °C.
    let account = hold(36., 12.);
    let joint = &account.joints[0];
    let at = |event: fn(&MotorEvent) -> bool| account.events.iter().find(|(_, e)| event(e));
    let (tick, _) =
        at(|e| matches!(e, MotorEvent::Derated { .. })).expect("the motor gives up current");
    let reached = (1..6000).find(|&tick| {
        let after = quick().warmed(AMBIENT_K, 1600., Some(f64::from(tick) / 500.));
        after >= quick().derate_k
    });
    let reached = f64::from(reached.unwrap());
    println!("derated at step {tick}, by hand {reached}");
    assert!((*tick as f64 - reached).abs() <= 1. + 0.02 * reached);
    // It settles where the current that is left makes just the heat that the motor sheds.
    let left = |t: f64| 40. * (403.15 - t) / 35.;
    let (mut low, mut high) = (368.15, 403.15);
    for _ in 0..60 {
        let middle = (low + high) / 2.;
        let heat = left(middle).powi(2) * 0.2 * (1. + 0.00393 * (middle - AMBIENT_K));
        if AMBIENT_K + 1.5 * heat > middle {
            low = middle;
        } else {
            high = middle;
        }
    }
    println!("settles at {} K, by hand {low} K", joint.winding_k);
    assert!(near(joint.winding_k - AMBIENT_K, low - AMBIENT_K, 0.02));
    assert!(joint.hottest_k < quick().hottest_k);
    assert!(at(|e| matches!(e, MotorEvent::TooHot { .. })).is_none());
}

#[test]
fn six_joints_at_once_ask_too_much_of_a_weak_battery() {
    let names = ["a", "b", "c", "d", "e", "f"];
    let bodies = names.map(|name| {
        format!(
            r#"<body name="{name}"><joint name="{name}" type="hinge" axis="0 0 1"/>
              <inertial pos="0 0 0" mass="1" diaginertia="0.5 0.5 0.5"/></body>"#
        )
    });
    let drives = names.map(|name| format!(r#"<motor name="{name}" joint="{name}" gear="1"/>"#));
    let weak = Battery {
        discharge_a: 12.,
        ..battery()
    };
    // Each joint gets 27 Nm for 40 ms, which are 30 A in its winding and some 180 W from the bus.
    let start = |apart: f64| {
        let mut scene = load(r#"gravity="0 0 0""#, &bodies.concat(), &drives.concat());
        let strong = Drivetrain {
            resistance_ohm: 0.2,
            ..motor()
        };
        equip(&mut scene, &names, strong, Some(weak));
        run(&mut scene, H, 0.4, |t| {
            let on = |i: usize| (0. ..0.04).contains(&(t - apart * i as f64 + 1e-9));
            (0..6).map(|i| if on(i) { 27. } else { 0. }).collect()
        });
        scene.energy_account().unwrap().clone()
    };
    let brownouts = |account: &EnergyAccount| -> Vec<(u64, MotorEvent)> {
        let events = account.events.iter();
        let is = |(_, e): &&(u64, MotorEvent)| matches!(e, MotorEvent::Brownout { .. });
        events.filter(is).cloned().collect()
    };
    let together = start(0.);
    println!("together: {together:#?}");
    let found = brownouts(&together);
    let [
        (
            tick,
            MotorEvent::Brownout {
                why,
                bus_v,
                current_a,
            },
        ),
    ] = &found[..]
    else {
        panic!("{found:?}");
    };
    assert!(*tick <= 5, "the battery gives up at step {tick}");
    assert_eq!(*why, Brownout::Current);
    assert!(near(*current_a, 12., 0.01), "{current_a} A");
    assert!(*bus_v > 21. && *bus_v < 25.2, "{bus_v} V");
    assert!(together.residual().abs() < MISSING);

    let apart = start(0.05);
    println!("apart: {apart:#?}");
    assert_eq!(brownouts(&apart), []);
    assert!(apart.battery.unwrap().1 > 21.);
    assert!(apart.residual().abs() < MISSING);
}

#[test]
fn motors_without_losses_move_the_arm_like_plain_torques() {
    let ideal = Drivetrain {
        rotor_inertia_kg_m2: 1e-5,
        resistance_ohm: 1e-3,
        copper_per_k: 0.,
        current_loop_hz: 0.,
        iron_nm: 0.,
        eddy_nm_s: 0.,
        coulomb_nm: 0.,
        breakaway_nm: 0.,
        viscous_nm_s: 0.,
        stiffness_nm_rad: 100_000.,
        damping_nm_s: 5.,
        efficiency_forward: 1.,
        efficiency_back: 1.,
        ..motor()
    };
    let stiff = Battery {
        resistance_ohm: 1e-6,
        capacity_wh: 1e5,
        discharge_a: 1e5,
        charge_a: 1e5,
        ..battery()
    };
    // The joint of the plain run carries the inertia of the rotor behind its gear.
    let plain = ARM.replace(r#"name="lift""#, r#"name="lift" armature="0.00081""#);
    let fine = Rational::from_raw(1, 2000);
    let torque = |t: f64| vec![6. * (std::f64::consts::TAU * t).sin()];
    let mut scenes = [load("", &plain, TORQUE), load("", ARM, TORQUE)];
    for scene in &mut scenes {
        scene.start_at(&[("lift", -1.5)]).unwrap();
    }
    equip(&mut scenes[1], &["lift"], ideal, Some(stiff));
    let (mut apart, mut turned) = (0_f64, 0_f64);
    for i in 0..2000 {
        let torque = torque(f64::from(i) / 2000.);
        for scene in &mut scenes {
            scene.step(&torque, fine).unwrap();
        }
        let [a, b] = [0, 1].map(|i| scenes[i].state().q[0]);
        apart = apart.max((a - b).abs());
        turned = turned.max((a + 1.5).abs());
    }
    println!("{apart} rad apart after turning by {turned} rad");
    assert!(turned > 0.5 && apart < 1e-3 * turned);
    let account = scenes[1].energy_account().unwrap();
    assert!(account.residual().abs() < MISSING, "{account:#?}");
}

/// What the file says about the rotor of its ideal drive no longer counts once a motor with its own rotor is there.
#[test]
fn a_motor_replaces_the_rotor_of_the_file() {
    let end = |bodies: &str| {
        let mut scene = load("", bodies, SERVO);
        equip(&mut scene, &["lift"], motor(), Some(battery()));
        run(&mut scene, H, 0.3, |_| vec![0.5]);
        scene.state().q[0]
    };
    let heavy = ARM.replace(r#"name="lift""#, r#"name="lift" armature="0.3""#);
    let (plain, with) = (end(ARM), end(&heavy));
    assert!(plain > 0.1, "{plain}");
    assert!((plain - with).abs() < 1e-9, "{plain} {with}");
}

#[test]
fn a_push_leaves_the_motors_as_they_are() {
    let mut scene = load("", HELD, SERVO);
    equip(&mut scene, &["lift"], quick(), Some(battery()));
    run(&mut scene, H, 0.5, |_| vec![0.3]);
    let before = scene.motor_reading().unwrap();
    assert!(before.winding_k > AMBIENT_K);
    scene.push([1., 0., 2.]).unwrap();
    assert_eq!(scene.motor_reading().unwrap(), before);
    run(&mut scene, H, 0.5, |_| vec![0.3]);
    let account = scene.energy_account().unwrap();
    println!("residual {}, {account:#?}", account.residual());
    assert!(account.residual().abs() < MISSING);
    assert!(
        account.flow.get(Line::Outside).abs() > 0.1,
        "the push does work"
    );
}

/// The work of a blow is its impulse times the mean speed of the point that it hits, whatever turns behind that point.
#[test]
fn a_push_gives_the_work_of_a_blow() {
    const LEGS: &str = r#"<body name="box"><freejoint/>
        <geom type="box" size="0.1 0.1 0.05" mass="5"/>
        <body name="thigh" pos="0 0 0.05"><joint name="hip" type="hinge" axis="0 -1 0"/>
          <geom type="sphere" size="0.03" pos="0.3 0 0" mass="0.5"/>
          <body name="shank" pos="0.3 0 0"><joint name="knee" type="hinge" axis="0 -1 0"/>
            <geom type="sphere" size="0.03" pos="0.2 0 0.1" mass="0.3"/></body></body></body>"#;
    let drives = SERVO.replace("lift", "hip") + &SERVO.replace("lift", "knee");
    // Behind a gear of 9 this rotor weighs more than the leg.
    let heavy = Drivetrain {
        rotor_inertia_kg_m2: 1e-3,
        ..quick()
    };
    let hit = |motors: bool| {
        let mut scene = load(r#"gravity="0 0 0""#, LEGS, &drives);
        if motors {
            equip(&mut scene, &["hip", "knee"], heavy, Some(battery()));
        }
        let impulse = [1., 0., 2.];
        scene.push(impulse).unwrap();
        let v = scene.link_motion("box").unwrap().linear_m_s;
        let work: f64 = impulse.iter().zip(v).map(|(p, v)| p * v / 2.).sum();
        (scene, work)
    };
    let (mut scene, work) = hit(true);
    run(&mut scene, H, 0.002, |_| vec![0., 0.]);
    let given = -scene.energy_account().unwrap().flow.get(Line::Outside);
    assert!(near(given, work, 1e-6), "{given} J for {work} J");
    let (_, light) = hit(false);
    assert!(
        work < 0.99 * light,
        "the rotors take part: {work} J and {light} J"
    );
}

#[test]
fn a_run_goes_on_from_its_middle_and_starts_again_cold() {
    let mut scene = load("", ARM, SERVO);
    equip(&mut scene, &["lift"], quick(), Some(battery()));
    let go = |scene: &mut RefereeScene| {
        run(scene, H, 0.6, |t| vec![0.4 * (5. * t).sin()]);
        (
            scene.state_digest(),
            scene.energy_account().unwrap().clone(),
        )
    };
    let first = go(&mut scene);
    let middle = scene.checkpoint();
    let through = go(&mut scene);
    assert!(through.1.joints[0].winding_k > first.1.joints[0].winding_k);
    scene.restore(&middle).unwrap();
    assert_eq!(scene.state_digest(), first.0);
    assert_eq!(go(&mut scene), through);

    // Another robot in the same state, whose motors were never warm, would go on differently.
    scene.start_at(&[]).unwrap();
    let account = scene.energy_account().unwrap();
    assert_eq!((account.seconds, account.battery.unwrap().0), (0., 0.5));
    assert_eq!(account.joints[0].winding_k, AMBIENT_K);
    assert_eq!(go(&mut scene), first);
}

#[test]
fn the_digest_covers_windings_and_battery() {
    let digest = |charge: f64, winding_k: f64| {
        let mut scene = load("", ARM, SERVO);
        let set = MotorSet {
            joints: vec![("lift".into(), motor())],
            battery: Some(battery()),
            start: MotorStart {
                charge,
                winding_k: vec![winding_k],
            },
        };
        scene.attach_motors(&set).unwrap();
        scene.state_digest()
    };
    let cold = digest(1., AMBIENT_K);
    assert!(cold == digest(1., AMBIENT_K));
    assert!(
        cold != digest(1., AMBIENT_K + 20.),
        "RC2-16 the digest says nothing about the windings"
    );
    assert!(cold != digest(0.5, AMBIENT_K), "nothing about the battery");
    assert!(cold != load("", ARM, SERVO).state_digest());
}

#[test]
fn motors_go_only_where_one_drive_turns_a_joint() {
    let refusal = |bodies: &str, drives: &str, joints: &[&str], winding_k: Vec<f64>| {
        let mut scene = load("", bodies, drives);
        let set = MotorSet {
            joints: joints.iter().map(|j| ((*j).to_owned(), motor())).collect(),
            battery: None,
            start: MotorStart {
                charge: 1.,
                winding_k,
            },
        };
        let refused = scene.attach_motors(&set).expect_err("a refusal");
        assert!(scene.energy_account().is_none());
        refused.to_string()
    };
    let has = |text: String, part: &str| assert!(text.contains(part), "{text}");
    has(refusal(ARM, SERVO, &[], vec![]), "0 motors");
    has(
        refusal(ARM, SERVO, &["lift"], vec![300., 300.]),
        "2 temperatures",
    );
    has(refusal(ARM, SERVO, &["drop"], vec![]), "drop");
    has(refusal(ARM, SERVO, &["lift", "lift"], vec![]), "two motors");
    has(refusal(ARM, "", &["lift"], vec![]), "exactly one drive");
    let both = format!(
        "{SERVO}{}",
        TORQUE.replace(r#"name="lift""#, r#"name="more""#)
    );
    has(refusal(ARM, &both, &["lift"], vec![]), "exactly one drive");
    let slide = ARM.replace("hinge", "slide");
    has(refusal(&slide, SERVO, &["lift"], vec![]), "slides");

    let mut scene = load("", ARM, SERVO);
    assert_eq!(scene.driven_joints().unwrap(), ["lift"]);
    equip(&mut scene, &["lift"], motor(), None);
    let again = scene.motor_set().unwrap().clone();
    has(
        scene.attach_motors(&again).unwrap_err().to_string(),
        "already",
    );
}
