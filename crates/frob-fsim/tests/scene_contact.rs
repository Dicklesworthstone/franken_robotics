//! `RefereeScene` against closed-form contact answers (RC2-01).
//!
//! Each physical check runs a second time with its cause removed or changed (`control_*` tests),
//! and must then miss the answer.

#![forbid(unsafe_code)]

use frob_fsim::referee::profile::ContactProfile;
use frob_fsim::referee::scene::{FrictionCone, RefereeScene, SceneOptions, SceneRobot};
use frob_fsim::referee::{Rational, RefereeRefusalKind};

const G: f64 = 9.81;
const H: Rational = Rational::from_raw(1, 500);

/// Load with the default profile, its friction cone replaced by `cone`.
fn load(xml: &str, cone: FrictionCone) -> RefereeScene {
    let options = SceneOptions {
        profile: ContactProfile {
            cone,
            ..ContactProfile::default_profile()
        },
        ..SceneOptions::default()
    };
    RefereeScene::from_mjcf(xml, &options).unwrap_or_else(|e| panic!("load: {e}\n{xml}"))
}

fn run(scene: &mut RefereeScene, control: &[f64], seconds: f64) {
    let h = H.to_f64().unwrap();
    for _ in 0..(seconds / h).round() as usize {
        scene
            .step(control, H)
            .unwrap_or_else(|e| panic!("step: {e}"));
    }
}

/// A 2 kg box, 0.2 x 0.2 x 0.1 m, on a plane.
fn box_xml(gravity: [f64; 3], mu: f64, z: f64, option: &str) -> String {
    format!(
        r#"<mujoco><option timestep="0.002" gravity="{} {} {}" {option}/>
        <worldbody>
          <geom name="floor" type="plane" size="0 0 1" friction="{mu} 0.005 0.0001"/>
          <body name="box" pos="0 0 {z}"><freejoint/>
            <geom type="box" size="0.1 0.1 0.05" mass="2" friction="{mu} 0.005 0.0001"/>
          </body>
        </worldbody></mujoco>"#,
        gravity[0], gravity[1], gravity[2]
    )
}

const LEVEL: [f64; 3] = [0.0, 0.0, -G];

fn slope(degrees: f64) -> [f64; 3] {
    let a = degrees.to_radians();
    [G * a.sin(), 0.0, -G * a.cos()]
}

/// Position of the box and force of the floor after dropping it from `z`.
fn dropped(z: f64) -> (f64, f64) {
    let mut s = load(&box_xml(LEVEL, 0.6, z, ""), FrictionCone::Elliptic);
    run(&mut s, &[], 2.0);
    (
        s.link_motion("box").unwrap().position_m[2],
        s.support_force_n()[2],
    )
}

#[test]
fn a_dropped_box_settles_on_the_plane_and_the_plane_carries_its_weight() {
    let (z, force) = dropped(0.08);
    // The contact is slightly soft, so the box rests a little below its half height.
    assert!(
        (0.0490..=0.0501).contains(&z),
        "rests at {z} m, half height 0.05 m"
    );
    assert!(
        (force / (2.0 * G) - 1.0).abs() < 1e-3,
        "floor carries {force} N of {} N",
        2.0 * G
    );
}

#[test]
fn control_without_gravity_the_plane_carries_nothing() {
    let mut s = load(&box_xml([0.0; 3], 0.6, 0.08, ""), FrictionCone::Elliptic);
    run(&mut s, &[], 2.0);
    assert!(s.support_force_n()[2].abs() < 1e-6);
    assert!((s.link_motion("box").unwrap().position_m[2] - 0.08).abs() < 1e-9);
}

/// Displacement down a 20 degree slope after `t` seconds, and the speed there.
///
/// The contact profile replaces every contact setting of the file (RC2-12), so the impratio of 100
/// that keeps a sticking box from creeping comes from the profile, not from `<option>`.
fn on_slope(mu: f64, t: f64) -> (f64, f64) {
    let options = SceneOptions {
        profile: ContactProfile::named("round-newton-impratio100").expect("a registry profile"),
        ..SceneOptions::default()
    };
    let xml = box_xml(slope(20.0), mu, 0.05, "");
    let mut s = RefereeScene::from_mjcf(&xml, &options).unwrap_or_else(|e| panic!("load: {e}"));
    run(&mut s, &[], t);
    let m = s.link_motion("box").unwrap();
    (m.position_m[0], m.linear_m_s[0])
}

/// Mean acceleration between 0.5 s and 1.0 s.
fn slope_acceleration(mu: f64) -> f64 {
    (on_slope(mu, 1.0).1 - on_slope(mu, 0.5).1) / 0.5
}

#[test]
fn a_box_holds_on_a_20_degree_slope_at_friction_one_half() {
    let (x, _) = on_slope(0.5, 2.0);
    assert!(x.abs() < 2e-3, "crept {x} m in 2 s");
}

#[test]
fn control_without_friction_it_slides_away() {
    let (x, _) = on_slope(0.0, 2.0);
    let free = 0.5 * G * 20f64.to_radians().sin() * 4.0;
    assert!(
        (x / free - 1.0).abs() < 0.02,
        "slid {x} m, free fall along the slope {free} m"
    );
}

#[test]
fn a_box_slides_with_the_closed_form_acceleration_at_friction_one_fifth() {
    let a = 20f64.to_radians();
    let expected = G * (a.sin() - 0.2 * a.cos());
    let got = slope_acceleration(0.2);
    assert!(
        (got / expected - 1.0).abs() < 0.02,
        "{got} m/s2, expected {expected}"
    );
}

/// Sliding distance and sideways bend, in degrees, of a box launched at 1 m/s along `degrees`.
fn launched(degrees: f64, cone: FrictionCone) -> (f64, f64) {
    const MU: f64 = 0.2;
    let a = degrees.to_radians();
    // Launch from the resting height, so that the floor carries the whole weight from the start.
    let z = dropped(0.05).0;
    let xml = box_xml(LEVEL, MU, 0.05, "").replace(
        "</mujoco>",
        &format!(
            r#"<keyframe><key name="go" qpos="0 0 {z} 1 0 0 0" qvel="{} {} 0 0 0 0"/></keyframe></mujoco>"#,
            a.cos(),
            a.sin()
        ),
    );
    let mut s = load(&xml, cone);
    s.apply_keyframe("go").unwrap();
    run(&mut s, &[], 1.5);
    let p = s.link_motion("box").unwrap().position_m;
    let distance = p[0].hypot(p[1]);
    (distance, p[1].atan2(p[0]).to_degrees() - degrees)
}

#[test]
fn sliding_distance_and_direction_do_not_depend_on_the_launch_angle() {
    let expected = 1.0 / (2.0 * 0.2 * G);
    for degrees in [0.0, 22.5, 45.0] {
        let (distance, bend) = launched(degrees, FrictionCone::Elliptic);
        assert!(
            (distance / expected - 1.0).abs() < 0.02 && bend.abs() < 0.5,
            "at {degrees} deg: {distance} m, expected {expected} m; bend {bend} deg"
        );
    }
}

#[test]
fn control_the_pyramidal_cone_misses_both() {
    let expected = 1.0 / (2.0 * 0.2 * G);
    let (_, bend) = launched(22.5, FrictionCone::Pyramidal);
    let (distance, _) = launched(45.0, FrictionCone::Pyramidal);
    assert!(bend.abs() > 5.0, "bend {bend} deg");
    assert!(
        distance / expected > 1.2,
        "{distance} m against {expected} m"
    );
}

const QUADRUPED: &str = include_str!("../assets/quadruped12.xml");

/// The robot in its `home` pose, and the control that holds it there.
fn quadruped() -> (RefereeScene, Vec<f64>) {
    let mut s = load(QUADRUPED, FrictionCone::Elliptic);
    s.apply_keyframe("home").unwrap();
    let hold = [0.0, 0.8, -1.6].repeat(4);
    assert_eq!(s.facts().controls.len(), hold.len());
    (s, hold)
}

#[test]
fn a_quadruped_stands_and_the_ground_carries_its_weight() {
    let (mut s, hold) = quadruped();
    run(&mut s, &hold, 1.0);
    let before = s.link_motion("trunk").unwrap().position_m[2];
    run(&mut s, &hold, 1.0);
    let after = s.link_motion("trunk").unwrap().position_m[2];
    let weight = s.facts().mass_kg * G;
    let force = s.support_force_n()[2];
    assert!(
        (force / weight - 1.0).abs() < 0.01,
        "{force} N of {weight} N"
    );
    assert!(
        (after - before).abs() < 1e-3,
        "trunk moved from {before} to {after} m"
    );
    assert!(after > 0.2, "trunk at {after} m: the robot fell");
}

/// The same robot from a URDF, with the MJCF's servos added by hand, stands at the same height.
#[test]
fn the_urdf_of_the_same_robot_stands_the_same_way() {
    let (mut mjcf, hold) = quadruped();
    let mut urdf = RefereeScene::from_urdf(
        include_str!("../assets/quadruped12.urdf"),
        &SceneOptions::default(),
    )
    .unwrap();
    urdf.add_ground(-0.3, 0.8).unwrap();
    for leg in ["FL", "FR", "RL", "RR"] {
        for joint in ["hip", "thigh", "calf"] {
            urdf.add_servo(&format!("{leg}_{joint}"), 100.0, 3.0, 30.0)
                .unwrap();
        }
    }
    assert_eq!(urdf.facts().controls, mjcf.facts().controls);
    let names = urdf.facts().controls.clone();
    let pose: Vec<_> = names
        .iter()
        .map(String::as_str)
        .zip(hold.iter().copied())
        .collect();
    urdf.start_at(&pose).unwrap();
    assert!((urdf.facts().mass_kg - mjcf.facts().mass_kg).abs() < 1e-12);
    run(&mut mjcf, &hold, 2.0);
    run(&mut urdf, &hold, 2.0);
    let a = mjcf.link_motion("trunk").unwrap().position_m[2];
    let b = urdf.link_motion("trunk").unwrap().position_m[2] + 0.3;
    assert!(
        (a - b).abs() < 1e-4,
        "MJCF trunk at {a} m, URDF trunk at {b} m"
    );
    let weight = urdf.facts().mass_kg * G;
    assert!((urdf.support_force_n()[2] / weight - 1.0).abs() < 0.01);
}

/// The G1 on a floor under its feet, with servos sized from its effort limits or with loose joints.
/// Returns the share of the weight on the floor, the pelvis drop in m and its tilt in degrees.
fn g1_after_two_seconds(servos: bool) -> (f64, f64, f64) {
    let (file, is_mjcf) = SceneRobot::G1.file();
    assert!(!is_mjcf);
    let mut s = RefereeScene::from_urdf(file, &SceneOptions::default()).unwrap();
    assert!(!s.has_fixed_shapes());
    let hold = if servos {
        s.add_effort_servos().unwrap()
    } else {
        Vec::new()
    };
    assert_eq!(hold, vec![0.0; if servos { 29 } else { 0 }]);
    let feet = s.lowest_point_m().unwrap().unwrap();
    s.add_ground(feet, 0.8).unwrap();
    assert!(s.has_fixed_shapes());
    let start = s.link_motion("pelvis").unwrap().position_m[2];
    run(&mut s, &hold, 1.5);
    let mut force = 0.0;
    for _ in 0..250 {
        run(&mut s, &hold, 0.002);
        force += s.support_force_n()[2] / 250.0;
    }
    let end = s.link_motion("pelvis").unwrap();
    let [_, x, y, _] = end.quat_wxyz;
    let tilt = (1.0 - 2.0 * (x * x + y * y)).clamp(-1.0, 1.0).acos();
    let share = force / (s.facts().mass_kg * G);
    (share, start - end.position_m[2], tilt.to_degrees())
}

#[test]
fn a_g1_stands_and_the_ground_carries_its_weight() {
    let (share, drop, tilt) = g1_after_two_seconds(true);
    assert!((share - 1.0).abs() < 0.01, "floor carries {share}");
    assert!(drop.abs() < 0.02, "pelvis dropped {drop} m");
    assert!(tilt < 5.0, "pelvis tilts {tilt} deg");
}

#[test]
fn control_a_g1_with_loose_joints_collapses() {
    let (_, drop, _) = g1_after_two_seconds(false);
    assert!(drop > 0.3, "pelvis dropped only {drop} m");
}

#[test]
fn a_servo_is_not_guessed_for_a_joint_without_an_effort_limit() {
    let urdf = include_str!("../assets/quadruped12.urdf").replacen("effort=\"30\"", "", 1);
    assert_ne!(urdf, include_str!("../assets/quadruped12.urdf"));
    let mut s = RefereeScene::from_urdf(&urdf, &SceneOptions::default()).unwrap();
    let refusal = s.add_effort_servos().unwrap_err();
    assert!(refusal.to_string().contains("FL_hip"), "{refusal}");
}

#[test]
fn a_restored_run_ends_in_the_same_bits() {
    let (mut whole, hold) = quadruped();
    run(&mut whole, &hold, 0.5);
    let checkpoint = whole.checkpoint();
    let middle = whole.state_digest();
    run(&mut whole, &hold, 0.5);
    let end = whole.state_digest();

    whole.restore(&checkpoint).unwrap();
    assert_eq!(whole.state_digest(), middle);
    run(&mut whole, &hold, 0.5);
    assert_eq!(whole.state_digest(), end);

    let (mut second, _) = quadruped();
    run(&mut second, &hold, 0.5);
    second.restore(&checkpoint).unwrap();
    run(&mut second, &hold, 0.5);
    assert_eq!(
        second.state_digest(),
        end,
        "a second scene restored from the first one's checkpoint"
    );
}

#[test]
fn control_one_changed_target_changes_the_bits() {
    let (mut a, hold) = quadruped();
    let (mut b, mut other) = quadruped();
    other[5] += 1e-3;
    run(&mut a, &hold, 0.2);
    run(&mut b, &other, 0.2);
    assert_ne!(a.state_digest(), b.state_digest());
}

#[test]
fn every_step_closes_its_energy_balance() {
    let (mut s, hold) = quadruped();
    for _ in 0..500 {
        let e = s.step(&hold, H).unwrap().energy;
        let scale = e.stored_change.abs() + e.external_work.abs() + e.dissipated + 1e-6;
        assert!(e.residual.abs() < 1e-9 * scale.max(1.0), "{e:?}");
        assert!(e.dissipated >= 0.0, "{e:?}");
    }
}

/// Work of contacts, actuators and springs over a run (RC2-11), the highest point that the running sum of the springs'
/// reached, and the speed at the end.
fn work(xml: &str, control: &[f64], start_v: f64, steps: u32) -> ([f64; 3], f64, f64) {
    let mut s = load(xml, FrictionCone::Elliptic);
    let mut state = s.state();
    state.v[0] = start_v;
    s.start_from(&state).unwrap();
    let (mut sum, mut highest) = ([0.0; 3], 0.0_f64);
    for _ in 0..steps {
        let w = s.step(control, H).unwrap().work;
        for (sum, w) in sum.iter_mut().zip([w.contacts, w.actuators, w.springs]) {
            *sum += w;
        }
        highest = highest.max(sum[2]);
    }
    (sum, highest, s.state().v[0])
}

/// A 2 kg body that slides along x without weight or friction.
fn slider(joint: &str) -> String {
    format!(
        r#"<mujoco><option timestep="0.002" gravity="0 0 0"/>
        <worldbody><body name="body"><joint name="x" type="slide" axis="1 0 0" {joint}/>
          <geom type="box" size="0.1 0.1 0.05" mass="2"/></body></worldbody>
        <actuator><motor joint="x" gear="1"/></actuator></mujoco>"#
    )
}

#[test]
fn the_work_of_a_run_is_booked_to_what_did_it() {
    let (n, h) = (500, H.to_f64().unwrap());
    let near = |a: f64, b: f64| (a - b).abs() < 1e-9;

    // A motor with 3 N: v = a·h·i after step i, and each step moves by h·v. The integration loses ½·m·(a·h)² a step.
    let ([contacts, actuators, springs], _, v) = work(&slider(""), &[3.0], 0.0, n);
    let (steps, a) = (f64::from(n), 3.0 / 2.0);
    let way = a * h * h * steps * (steps + 1.0) / 2.0;
    assert!(near(v, a * h * steps), "{v}");
    assert!(contacts == 0.0 && near(actuators, 3.0 * way), "{actuators}");
    assert!(
        near(springs, -0.5 * 2.0 * (a * h).powi(2) * steps),
        "{springs}"
    );
    assert!(near(actuators + springs, 0.5 * 2.0 * v * v));

    // A damper alone takes what the body had.
    let ([contacts, actuators, springs], highest, v) =
        work(&slider(r#"damping="4""#), &[0.0], 1.0, n);
    assert!(contacts == 0.0 && actuators == 0.0 && highest == 0.0);
    assert!((0.0..0.2).contains(&v), "{v}");
    assert!(near(springs, 0.5 * 2.0 * (v * v - 1.0)), "{springs}");

    // A spring that starts 0.1 m from its rest swings for five periods and hands its energy back. A step uses the new
    // speed with the old force, which keeps not E but E - h·k·x·v/2, so E swings by at most the share c = h·w/2.
    let xml = slider(r#"stiffness="2000" springref="0.1""#);
    let ([contacts, actuators, springs], highest, _) = work(&xml, &[0.0], 0.0, n);
    assert!(contacts == 0.0 && actuators == 0.0);
    let (stored, c) = (0.5 * 2000.0 * 0.01, h * (2000.0_f64 / 2.0).sqrt() / 2.0);
    let (least, most) = (-stored * c / (1.0 + c), stored * c / (1.0 - c));
    assert!(
        highest <= most && (least..=most).contains(&springs),
        "{springs} and at most {highest} of {stored} J, allowed {least} to {most}"
    );

    // A box that slides to rest: friction takes its kinetic energy.
    let xml = box_xml(LEVEL, 0.4, 0.05, "");
    let ([contacts, actuators, springs], _, v) = work(&xml, &[], 1.0, n);
    assert!(actuators == 0.0 && v.abs() < 0.01, "{v}");
    assert!(
        (contacts + springs + 1.0).abs() < 0.02,
        "{contacts} {springs}"
    );
    assert!(contacts < -0.95, "{contacts}");
}

#[test]
fn refusals_name_what_is_wrong_and_leave_the_state_alone() {
    let import = |xml: &str| {
        RefereeScene::from_mjcf(xml, &SceneOptions::default())
            .err()
            .unwrap_or_else(|| panic!("accepted {xml}"))
    };
    assert_eq!(
        import("<mujoco><worldbody>").kind,
        RefereeRefusalKind::Import { format: "mjcf" }
    );
    let unknown = import(&QUADRUPED.replacen("joint=\"FL_hip\"", "joint=\"no_such_joint\"", 1));
    assert!(
        unknown.reason.contains("no_such_joint"),
        "{}",
        unknown.reason
    );

    let (mut s, mut hold) = quadruped();
    let digest = s.state_digest();
    hold[3] = f64::NAN;
    assert_eq!(
        s.step(&hold, H).unwrap_err().kind,
        RefereeRefusalKind::NonFinite {
            field: "control",
            index: 3
        }
    );
    assert_eq!(
        s.step(&hold[..11], H).unwrap_err().kind,
        RefereeRefusalKind::LengthMismatch {
            field: "control",
            expected: 12,
            actual: 11
        }
    );
    hold[3] = 0.0;
    assert_eq!(
        s.step(&hold, Rational::from_raw(0, 1)).unwrap_err().kind,
        RefereeRefusalKind::InvalidStep
    );
    assert_eq!(
        s.start_at(&[("FL_calf", 0.0)]).unwrap_err().kind,
        RefereeRefusalKind::InvalidParameter { field: "start_at" },
        "0 rad is outside the calf's range"
    );
    assert_eq!(
        s.start_at(&[("no_such_joint", 0.0)]).unwrap_err().kind,
        RefereeRefusalKind::UnknownName { what: "joint" }
    );
    assert_eq!(s.state_digest(), digest);
}

#[test]
fn the_cone_is_stated_and_the_override_is_reported() {
    let plain = load(&box_xml(LEVEL, 0.6, 0.05, ""), FrictionCone::Elliptic);
    assert_eq!(plain.facts().cone, FrictionCone::Elliptic);
    assert!(
        plain
            .import_notes()
            .iter()
            .any(|n| n.kind == "cone-override")
    );
    let named = load(
        &box_xml(LEVEL, 0.6, 0.05, r#"cone="elliptic""#),
        FrictionCone::Elliptic,
    );
    assert!(
        named
            .import_notes()
            .iter()
            .all(|n| n.kind != "cone-override")
    );
}

/// The body starts away from the origin and turned, so a pose or velocity taken relative to that
/// start would come out wrong in every component.
#[test]
fn a_keyframe_states_the_world_pose_and_velocity_of_a_floating_body() {
    let xml = r#"<mujoco><option gravity="0 0 0" cone="elliptic"/>
      <worldbody>
        <body name="box" pos="0.3 -0.2 0.5" quat="0.8 0 0.6 0"><freejoint/>
          <geom type="box" size="0.1 0.1 0.05" mass="2"/>
        </body>
      </worldbody>
      <keyframe>
        <key name="stated" qpos="1 2 3 0.5 0.5 0.5 0.5" qvel="0.1 0.2 0.3 0 0 0"/>
        <key name="empty"/>
      </keyframe></mujoco>"#;
    let mut s = load(xml, FrictionCone::Elliptic);
    let near = |a: &[f64], b: &[f64]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-12);

    s.apply_keyframe("stated").unwrap();
    let m = s.link_motion("box").unwrap();
    assert!(near(&m.position_m, &[1.0, 2.0, 3.0]), "{m:?}");
    assert!(near(&m.quat_wxyz, &[0.5; 4]), "{m:?}");
    assert!(near(&m.linear_m_s, &[0.1, 0.2, 0.3]), "{m:?}");

    s.apply_keyframe("empty").unwrap();
    let m = s.link_motion("box").unwrap();
    assert!(near(&m.position_m, &[0.3, -0.2, 0.5]), "{m:?}");
    assert!(near(&m.quat_wxyz, &[0.8, 0.0, 0.6, 0.0]), "{m:?}");
}

/// Two height fields cannot collide in this engine. It steps on without their contact, so the
/// upper body would fall through the lower one with no error.
#[test]
fn a_pair_the_engine_cannot_collide_is_refused_not_skipped() {
    let xml = r#"<mujoco><option timestep="0.002" cone="elliptic"/>
      <asset>
        <hfield name="a" nrow="3" ncol="3" size="1 1 0.1 0.1" elevation="0 0 0 0 1 0 0 0 0"/>
      </asset>
      <worldbody>
        <geom name="ground" type="hfield" hfield="a"/>
        <body name="lid" pos="0 0 0.3"><freejoint/>
          <inertial pos="0 0 0" mass="1" diaginertia="0.1 0.1 0.1"/>
          <geom type="hfield" hfield="a"/>
        </body>
      </worldbody></mujoco>"#;
    let mut s = load(xml, FrictionCone::Elliptic);
    let start = s.checkpoint();
    let first_refusal = |s: &mut RefereeScene| {
        (0..1000)
            .find_map(|step| Some((step, s.step(&[], H).err()?)))
            .expect("1000 steps without a refusal")
    };
    let (step, refusal) = first_refusal(&mut s);
    assert!(
        matches!(refusal.kind, RefereeRefusalKind::ContactPair { refused } if refused > 0),
        "{refusal:?}"
    );
    assert_eq!(
        s.step(&[], H).unwrap_err(),
        refusal,
        "the scene must stay refused"
    );
    let refused = s.checkpoint();
    s.restore(&start).unwrap();
    assert_eq!(
        first_refusal(&mut s),
        (step, refusal.clone()),
        "a clean checkpoint repeats the whole run"
    );
    s.restore(&start).unwrap();
    s.restore(&refused).unwrap();
    assert_eq!(
        s.step(&[], H).unwrap_err(),
        refusal,
        "a checkpoint of a refused scene does not make it whole"
    );
}

fn override_box_xml(
    gravity: [f64; 3],
    mu: f64,
    z: f64,
    option_attrs: &str,
    override_flag: Option<&str>,
    geom_extra: &str,
) -> String {
    let attrs = if option_attrs.is_empty() {
        String::new()
    } else {
        format!(" {option_attrs}")
    };
    let option = match override_flag {
        Some(flag) => format!(
            r#"<option timestep="0.002" gravity="{} {} {}"{attrs}><flag override="{flag}"/></option>"#,
            gravity[0], gravity[1], gravity[2]
        ),
        None => format!(
            r#"<option timestep="0.002" gravity="{} {} {}"{attrs}/>"#,
            gravity[0], gravity[1], gravity[2]
        ),
    };
    format!(
        r#"<mujoco>{option}
        <worldbody>
          <geom name="floor" type="plane" size="0 0 1" friction="{mu} 0.005 0.0001"{geom_extra}/>
          <body name="box" pos="0 0 {z}"><freejoint/>
            <geom type="box" size="0.1 0.1 0.05" mass="2" friction="{mu} 0.005 0.0001"{geom_extra}/>
          </body>
        </worldbody></mujoco>"#
    )
}

#[test]
fn dormant_mjcf_contact_overrides_stay_inactive_while_enabled_ones_apply() {
    let options = SceneOptions {
        profile: ContactProfile::named("round-newton-impratio100").expect("a registry profile"),
        ..SceneOptions::default()
    };
    let load_profile = |xml: &str| {
        RefereeScene::from_mjcf(xml, &options).unwrap_or_else(|e| panic!("load: {e}\n{xml}"))
    };
    let run_case = |xml: &str, seconds: f64| {
        let mut s = load_profile(xml);
        run(&mut s, &[], seconds);
        s
    };

    // Friction: on a 20 deg slope at geom mu = 0.5, the box holds. Dormant o_friction = 0
    // (flag absent or disabled) must match plain bit-for-bit; explicit enable must slide freely.
    let mut plain_slope = run_case(&override_box_xml(slope(20.0), 0.5, 0.05, "", None, ""), 0.5);
    let plain_slope_x = plain_slope.link_motion("box").unwrap().position_m[0];
    assert!(plain_slope_x.abs() < 2e-3, "plain crept {plain_slope_x} m");
    for (label, attrs, flag) in [
        ("absent o_friction", r#"o_friction="0 0 0 0 0""#, None),
        (
            "disabled o_friction",
            r#"o_friction="0 0 0 0 0""#,
            Some("disable"),
        ),
        (
            "absent all dormant",
            r#"o_friction="0 0 0 0 0" o_margin="0.03" o_solimp="0.2 0.25 0.001 0.5 2""#,
            None,
        ),
        (
            "disabled all dormant",
            r#"o_friction="0 0 0 0 0" o_margin="0.03" o_solimp="0.2 0.25 0.001 0.5 2""#,
            Some("disable"),
        ),
    ] {
        let scene = run_case(
            &override_box_xml(slope(20.0), 0.5, 0.05, attrs, flag, ""),
            0.5,
        );
        assert_eq!(scene.state_digest(), plain_slope.state_digest(), "{label}");
        assert_eq!(scene.contacts(), plain_slope.contacts(), "{label}");
    }
    let mut enabled_friction = run_case(
        &override_box_xml(
            slope(20.0),
            0.5,
            0.05,
            r#"o_friction="0 0 0 0 0""#,
            Some("enable"),
            "",
        ),
        0.5,
    );
    let slid_x = enabled_friction.link_motion("box").unwrap().position_m[0];
    assert_ne!(enabled_friction.state_digest(), plain_slope.state_digest());
    assert!(
        slid_x > 0.35,
        "enabled o_friction=0 slid only {slid_x} m on a 20 deg slope"
    );

    // Margin: starting 10 mm above the floor (z = 0.06), no contact occurs on step 1 without
    // active o_margin; enabled o_margin = 0.03 contacts immediately and settles ~30 mm higher.
    let mut plain_margin = load_profile(&override_box_xml(LEVEL, 0.6, 0.06, "", None, ""));
    let plain_step1 = plain_margin.step(&[], H).unwrap();
    assert_eq!(plain_step1.contacts, 0);
    assert!(plain_margin.contacts().is_empty());
    assert!(plain_margin.support_force_n()[2].abs() < 1e-12);
    let plain_step1_digest = plain_margin.state_digest();
    for _ in 0..249 {
        plain_margin.step(&[], H).unwrap();
    }
    let plain_margin_z = plain_margin.link_motion("box").unwrap().position_m[2];

    for (label, flag) in [
        ("absent o_margin", None),
        ("disabled o_margin", Some("disable")),
    ] {
        let mut s = load_profile(&override_box_xml(
            LEVEL,
            0.6,
            0.06,
            r#"o_margin="0.03""#,
            flag,
            "",
        ));
        let step1 = s.step(&[], H).unwrap();
        assert_eq!(step1.contacts, 0, "{label} step 1");
        assert!(s.contacts().is_empty(), "{label} step 1");
        assert_eq!(s.state_digest(), plain_step1_digest, "{label} step 1");
        for _ in 0..249 {
            s.step(&[], H).unwrap();
        }
        assert_eq!(s.state_digest(), plain_margin.state_digest(), "{label}");
        assert_eq!(s.contacts(), plain_margin.contacts(), "{label}");
    }
    let mut enabled_margin = load_profile(&override_box_xml(
        LEVEL,
        0.6,
        0.06,
        r#"o_margin="0.03""#,
        Some("enable"),
        "",
    ));
    let enabled_step1 = enabled_margin.step(&[], H).unwrap();
    assert!(
        enabled_step1.contacts > 0,
        "enabled o_margin must contact on step 1"
    );
    assert!(!enabled_margin.contacts().is_empty());
    assert!(enabled_margin.support_force_n()[2] > 0.0);
    assert_ne!(enabled_margin.state_digest(), plain_step1_digest);
    for _ in 0..249 {
        enabled_margin.step(&[], H).unwrap();
    }
    let enabled_margin_z = enabled_margin.link_motion("box").unwrap().position_m[2];
    assert!(
        enabled_margin_z - plain_margin_z > 0.025,
        "enabled o_margin settled at {enabled_margin_z} m vs plain {plain_margin_z} m"
    );

    // Impedance: softer o_solimp sinks ~4.3 mm vs ~0.47 mm for default solimp.
    let mut plain_imp = run_case(&override_box_xml(LEVEL, 0.6, 0.05, "", None, ""), 0.5);
    let plain_imp_z = plain_imp.link_motion("box").unwrap().position_m[2];
    for (label, flag) in [
        ("absent o_solimp", None),
        ("disabled o_solimp", Some("disable")),
    ] {
        let s = run_case(
            &override_box_xml(
                LEVEL,
                0.6,
                0.05,
                r#"o_solimp="0.2 0.25 0.001 0.5 2""#,
                flag,
                "",
            ),
            0.5,
        );
        assert_eq!(s.state_digest(), plain_imp.state_digest(), "{label}");
        assert_eq!(s.contacts(), plain_imp.contacts(), "{label}");
    }
    let mut enabled_imp = run_case(
        &override_box_xml(
            LEVEL,
            0.6,
            0.05,
            r#"o_solimp="0.2 0.25 0.001 0.5 2""#,
            Some("enable"),
            "",
        ),
        0.5,
    );
    let enabled_imp_z = enabled_imp.link_motion("box").unwrap().position_m[2];
    assert_ne!(enabled_imp.state_digest(), plain_imp.state_digest());
    assert!(
        plain_imp_z - enabled_imp_z > 0.002,
        "enabled o_solimp rested at {enabled_imp_z} m vs plain {plain_imp_z} m"
    );
}

#[test]
fn contact_profile_solref_overrides_file_in_every_override_branch() {
    let soft = SceneOptions {
        profile: ContactProfile::named("round-newton-impratio100").expect("a registry profile"),
        ..SceneOptions::default()
    };
    let stiff = SceneOptions {
        profile: ContactProfile::named("round-newton-impratio100-stiff")
            .expect("a registry profile"),
        ..SceneOptions::default()
    };
    let run_with = |xml: &str, options: &SceneOptions| {
        let mut s =
            RefereeScene::from_mjcf(xml, options).unwrap_or_else(|e| panic!("load: {e}\n{xml}"));
        run(&mut s, &[], 0.5);
        s
    };

    let dormant = r#"o_friction="0 0 0 0 0" o_margin="0.03" o_solimp="0.2 0.25 0.001 0.5 2""#;
    let active = r#"o_friction="0.4 0.4 0.005 0.0001 0.0001" o_margin="0.03" o_solimp="0.2 0.25 0.001 0.5 2""#;

    let mut plain_soft_digest = String::new();
    let mut plain_stiff_digest = String::new();
    for (label, attrs, flag, surface_z) in [
        ("plain", "", None, 0.05),
        ("absent", dormant, None, 0.05),
        ("disabled", dormant, Some("disable"), 0.05),
        ("enabled", active, Some("enable"), 0.08),
    ] {
        let base_xml = override_box_xml(LEVEL, 0.6, surface_z, attrs, flag, "");
        let file_solref_attrs = if attrs.is_empty() {
            r#"o_solref="0.1 1""#.to_owned()
        } else {
            format!(r#"{attrs} o_solref="0.1 1""#)
        };
        let solref_xml = override_box_xml(
            LEVEL,
            0.6,
            surface_z,
            &file_solref_attrs,
            flag,
            r#" solref="0.1 1""#,
        );

        let mut base_soft = run_with(&base_xml, &soft);
        let with_file_solref = run_with(&solref_xml, &soft);
        assert_eq!(
            with_file_solref.state_digest(),
            base_soft.state_digest(),
            "{label}: profile solref must replace file geom solref and o_solref"
        );
        if flag == Some("enable") {
            assert!(
                with_file_solref
                    .import_notes()
                    .iter()
                    .any(|n| n.kind == "profile-override" && n.item == "option.o_solref"),
                "enabled file o_solref override must be reported in import_notes"
            );
        }

        let mut base_stiff = run_with(&base_xml, &stiff);
        assert_ne!(
            base_stiff.state_digest(),
            base_soft.state_digest(),
            "{label}: stiffer profile solref must change the trajectory"
        );
        let soft_sink = surface_z - base_soft.link_motion("box").unwrap().position_m[2];
        let stiff_sink = surface_z - base_stiff.link_motion("box").unwrap().position_m[2];
        assert!(
            soft_sink > 0.0 && stiff_sink > 0.0 && stiff_sink < soft_sink * 0.5,
            "{label}: soft sink {soft_sink} m vs stiff sink {stiff_sink} m"
        );

        if label == "plain" {
            plain_soft_digest = base_soft.state_digest();
            plain_stiff_digest = base_stiff.state_digest();
        } else if flag != Some("enable") {
            assert_eq!(base_soft.state_digest(), plain_soft_digest, "{label} soft");
            assert_eq!(
                base_stiff.state_digest(),
                plain_stiff_digest,
                "{label} stiff"
            );
        }
    }
}
