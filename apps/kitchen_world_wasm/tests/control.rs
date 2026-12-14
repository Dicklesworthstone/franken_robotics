//! Whole-body control on the FrankenSim world: standing, a push, walking, trotting, carrying. The robots move because
//! their feet push on the floor; nothing poses a base.

use std::collections::BTreeMap;
use std::time::Instant;

use fs_contact::multiccd::ColliderShape;
use frob_kitchen_world::{CONTROL_DT, Controller, HandTarget, Shape, World, box_inertia, step_controlled};

#[cfg(not(target_arch = "wasm32"))]
#[path = "control/load_transport.rs"]
mod load_transport;

const G: f64 = 9.80665;
const H: f64 = 0.002;
const UP: [f64; 4] = [1.0, 0.0, 0.0, 0.0];

fn hulls(json: &str) -> BTreeMap<String, Vec<[f64; 3]>> {
    let mut out = BTreeMap::new();
    let mut rest = json.trim();
    while let Some(start) = rest.find('"') {
        let after = &rest[start + 1..];
        let end = after.find('"').expect("name end");
        let name = after[..end].to_owned();
        let body = &after[end..];
        let open = body.find("[[").expect("points");
        let close = body.find("]]").expect("points end");
        let pts = body[open + 2..close]
            .split("],[")
            .map(|t| {
                let v: Vec<f64> = t.split(',').map(|x| x.trim().parse().expect("number")).collect();
                [v[0], v[1], v[2]]
            })
            .collect();
        out.insert(name, pts);
        rest = &body[close + 2..];
    }
    out
}

fn add_robot(w: &mut World, id: &str, name: &str, x: f64, y: f64) {
    let dir = env!("CARGO_MANIFEST_DIR");
    let xml = std::fs::read_to_string(format!("{dir}/tests/fixtures/{name}.urdf")).expect("urdf");
    // Spot's colliders are boxes and foot spheres: it has no hulls.
    let json = if name == "spot" {
        String::new()
    } else {
        std::fs::read_to_string(format!("{dir}/tests/fixtures/{name}.hulls.json")).expect("hulls")
    };
    w.add_robot_urdf(id, &xml, &hulls(&json), [x, y, 1.5], UP, 0.9).expect("import");
    if name == "spot" {
        spot_home(w, id);
    }
    w.place_on(id, 0.0, 0.001).expect("place");
}

/// Menagerie's `home` pose, legs bent and arm stowed (`SPOT_HOME` in web/src/kitchen/spot_body.ts, in the world's angles:
/// its knees are at their zero), and its `<exclude>`s: the body never collides with an upper leg.
#[allow(clippy::approx_constant)]
fn spot_home(w: &mut World, id: &str) {
    for leg in ["fore.left", "fore.right", "hind.left", "hind.right"] {
        w.exclude_self_contacts(id, &["base", &format!("{leg}.thigh")]).expect("exclude");
    }
    let names = w.owner_q_names(id).expect("names");
    let (mut q, _) = w.owner_state(id).expect("state");
    for (k, name) in names.iter().enumerate() {
        q[7 + k] = match name.as_str() {
            n if n.ends_with(".thigh") => -1.04,
            "arm.shoulder.pitch" => 3.14,
            "arm.elbow.pitch" => -3.06,
            _ => 0.0,
        };
    }
    w.set_owner_configuration(id, &q).expect("home pose");
}

fn world() -> World {
    // `WORLD_H` overrides the substep, to try the suite at another (the browser's choice is measured against it).
    let h: f64 = std::env::var("WORLD_H").ok().and_then(|s| s.parse().ok()).unwrap_or(H);
    let mut w = World::new(h, [0.0, 0.0, -G]);
    w.add_floor(0.0, 0.8);
    w
}

/// Prints the world's state as a digest (FNV-1a over the bits of every link pose and of every contact): a speed change
/// that claims to be exact must leave each test's `golden` line unchanged (compare the lines of two runs of the suite).
fn golden(w: &mut World, what: &str) {
    let mut digest: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |x: f64| {
        for b in x.to_bits().to_le_bytes() {
            digest = (digest ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
    };
    for x in w.link_poses().expect("poses") {
        eat(x);
    }
    let n = w.contacts().len();
    for c in w.contacts() {
        c.point.iter().chain(&c.normal).chain(&c.force).for_each(|&x| eat(x));
        eat(c.distance);
    }
    println!("golden {what}: {digest:016x} ({n} contacts at {:.3} s)", w.time());
}

/// Base position, yaw, and tilt (angle of the base's z axis from vertical) [rad].
fn base(w: &mut World, id: &str) -> ([f64; 3], f64, f64) {
    let (q, _) = w.owner_state(id).expect("state");
    let (qw, qx, qy, qz) = (q[3], q[4], q[5], q[6]);
    let yaw = (2.0 * (qw * qz + qx * qy)).atan2(1.0 - 2.0 * (qy * qy + qz * qz));
    // z axis of the base in the world: third column of R.
    let zz = 1.0 - 2.0 * (qx * qx + qy * qy);
    ([q[0], q[1], q[2]], yaw, zz.clamp(-1.0, 1.0).acos())
}

fn settled(name: &str) -> (World, Controller) {
    let mut w = world();
    add_robot(&mut w, name, name, 0.0, 0.0);
    let mut c = Controller::new(&mut w, name).expect("controller");
    step_controlled(&mut w, std::slice::from_mut(&mut c), 0.5).expect("settle");
    (w, c)
}

fn trace(w: &mut World, c: &Controller, t: f64) {
    let (p, yaw, tilt) = base(w, &c.id);
    let tl = &c.telemetry;
    println!(
        "  t {t:5.2} base [{:7.3} {:7.3} {:6.3}] yaw {:6.1}° tilt {:5.1}° com v [{:6.3} {:6.3}] dcm-ref [{:6.3} {:6.3}] stance {:?} steps {} qp fail {}/{} iters {} slip {:.1} mm splits {}",
        p[0], p[1], p[2], yaw.to_degrees(), tilt.to_degrees(), tl.com_vel[0], tl.com_vel[1],
        tl.dcm[0] - tl.dcm_ref[0], tl.dcm[1] - tl.dcm_ref[1], tl.stance, tl.steps_taken, tl.qp_failures, tl.qp_solves,
        tl.qp_iterations, tl.max_slip * 1e3, w.split_substeps()
    );
    if let Some((ph, foot, at, aim, by_contact)) = tl.touchdown {
        println!(
            "      last touchdown: foot {foot} at phase {ph:.3} s ({}), landed [{:.3} {:.3} {:.3}], aimed [{:.3} {:.3}]; feet {:?}, swing {} phase {:.2}",
            if by_contact { "contact" } else { "timed out" }, at[0], at[1], at[2], aim[0], aim[1],
            tl.feet_pos.iter().map(|p| [(p[0] * 1e3).round() / 1e3, (p[1] * 1e3).round() / 1e3, (p[2] * 1e3).round() / 1e3]).collect::<Vec<_>>(),
            tl.swing, tl.step_t
        );
    }
}

/// Hold a load of `kg` in hand `side`, as the kitchen's world fleet holds one (`world_fleet.ts` `payload`): its weight
/// hangs from the hand link in the world, and the controller balances it. Told to the controller alone, the load is one
/// it leans against that is not there.
fn hold(w: &mut World, c: &mut Controller, side: usize, kg: f64) {
    let hand = c.hand_link_name(side).expect("hand");
    w.set_link_load(&c.id, &hand, [0.0; 3], kg).expect("load");
    c.set_payload(side, kg);
}

fn upright(w: &mut World, id: &str, z0: f64) -> bool {
    let (p, _, tilt) = base(w, id);
    p[2] > 0.75 * z0 && tilt < 0.45
}

/// Contacts of the world's last substep between a left and a right leg link (hip, knee, ankle, toe) of one robot that
/// bear on one another (over 0.5 N: the world also reports pairs within its contact margin, at no force), as (link, link,
/// normal force [N]). The world names links `owner/link`: compared whole, no link starts with "left", and a check that
/// did so never fired.
fn legs_meeting(w: &World, names: &[String]) -> Vec<(String, String, f64)> {
    w.contacts()
        .iter()
        .filter(|r| r.link_a >= 0 && r.link_b >= 0 && r.force[0].abs() > 0.5)
        .filter_map(|r| {
            let (a, b) = (&names[r.link_a as usize], &names[r.link_b as usize]);
            legs_meet(a, b).then(|| (a.clone(), b.clone(), r.force[0]))
        })
        .collect()
}

/// Whether two `owner/link` names are a left and a right leg link of the same robot.
fn legs_meet(a: &str, b: &str) -> bool {
    fn split(n: &str) -> (&str, &str) {
        n.split_once('/').unwrap_or(("", n))
    }
    let leg = |l: &str| ["hip", "knee", "ankle", "toe"].iter().any(|k| l.contains(k));
    let ((oa, la), (ob, lb)) = (split(a), split(b));
    oa == ob && leg(la) && leg(lb) && la.starts_with("left") != lb.starts_with("left")
}

#[test]
fn legs_meet_reads_owner_qualified_link_names() {
    assert!(legs_meet("optimus/left.ankle.roll", "optimus/right.ankle.roll"));
    assert!(legs_meet("optimus/right.knee", "optimus/left.hip.pitch"));
    assert!(legs_meet("g1/left_knee_link", "g1/right_ankle_roll_link"));
    // Same side, an arm, or two robots: not legs meeting.
    assert!(!legs_meet("optimus/left.knee", "optimus/left.hip.pitch"));
    assert!(!legs_meet("optimus/left.elbow", "optimus/right.knee"));
    assert!(!legs_meet("optimus/left.knee", "g1/right_knee_link"));
}

/// Two seconds of standing after the controller takes over: base drift, height change, tilt, QP failures.
fn stand(name: &str) -> (World, Controller, f64) {
    let (mut w, mut c) = settled(name);
    let (p0, _, _) = base(&mut w, name);
    for k in 0..4 {
        step_controlled(&mut w, std::slice::from_mut(&mut c), 0.5).unwrap();
        trace(&mut w, &c, 0.5 * f64::from(k + 1));
    }
    let (p1, _, tilt1) = base(&mut w, name);
    let drift = ((p1[0] - p0[0]).powi(2) + (p1[1] - p0[1]).powi(2)).sqrt();
    // Balance is judged on the centre of mass, not the base: a humanoid bending its knees moves its pelvis a few
    // centimetres over feet that stay put.
    let t = &c.telemetry;
    let dcm_err = ((t.dcm[0] - t.dcm_ref[0]).powi(2) + (t.dcm[1] - t.dcm_ref[1]).powi(2)).sqrt();
    let speed = (t.com_vel[0].powi(2) + t.com_vel[1].powi(2)).sqrt();
    println!(
        "{name} standing 2 s: base drift {:.2} mm, height {:.4} -> {:.4} m, tilt {:.2}°, DCM {:.1} mm from the support centre, CoM speed {:.1} mm/s, max foot slip {:.1} mm, QP failures {}",
        drift * 1e3, p0[2], p1[2], tilt1.to_degrees(), dcm_err * 1e3, speed * 1e3, t.max_slip * 1e3, t.qp_failures
    );
    assert!(upright(&mut w, name, p0[2]), "{name} fell standing");
    assert!(dcm_err < 0.03 && speed < 0.01, "{name} not settled: DCM error {dcm_err} m, CoM speed {speed} m/s");
    assert!(drift < 0.06, "{name} base drifted {drift} m standing");
    assert!(t.max_slip < 0.005, "{name} feet slipped {} m", t.max_slip);
    assert_eq!(t.qp_failures, 0, "{name}: QP failures standing");
    (w, c, p0[2])
}

#[test]
fn the_three_robots_stand_balanced_under_whole_body_control() {
    for name in ["g1", "optimus", "quad-arm"] {
        stand(name);
    }
}

/// A robot's joint angles by name, read from the world (root free joint first, then one angle per scalar joint).
fn joint_angles(w: &mut World, id: &str) -> BTreeMap<String, f64> {
    let names = w.owner_q_names(id).expect("names");
    let (q, _) = w.owner_state(id).expect("state");
    names.into_iter().enumerate().map(|(k, n)| (n, q[7 + k])).collect()
}

/// The kitchen's task layer moves an arm by naming joint angles; the robot's own torques must get it there while it
/// keeps standing, and hand the joints back to its posture when released.
#[test]
fn a_commanded_arm_posture_is_tracked_by_a_standing_robot() {
    for (name, joints, target) in [
        ("g1", ["left_shoulder_pitch_joint", "left_elbow_joint", "right_shoulder_roll_joint"], [-0.9, 1.1, -0.45]),
        ("optimus", ["left.shoulder.pitch", "left.elbow", "right.shoulder.roll"], [-0.9, 1.1, -0.4]),
    ] {
        let (mut w, mut c) = settled(name);
        let (p0, _, _) = base(&mut w, name);
        let z0 = p0[2];
        let before = joint_angles(&mut w, name);
        let steps0 = c.telemetry.steps_taken;
        let knee = if name == "g1" { "left_knee_joint" } else { "left.knee" };
        assert!(c.set_joint_posture(&[knee], &[0.3]).is_err(), "{name}: a leg joint must stay the gait's");
        assert!(c.set_joint_posture(&["no.such.joint"], &[0.3]).is_err(), "{name}: an unknown joint must be refused");
        c.set_joint_posture(&joints, &target).expect("posture");
        step_controlled(&mut w, std::slice::from_mut(&mut c), 1.5).unwrap();
        let held = joint_angles(&mut w, name);
        let (p1, _, tilt) = base(&mut w, name);
        let drift = ((p1[0] - p0[0]).powi(2) + (p1[1] - p0[1]).powi(2)).sqrt();
        for (j, t) in joints.iter().zip(target) {
            let err = (held[*j] - t).abs();
            println!("{name} {j}: {:.3} -> {:.3} rad (target {t:.3}, error {:.1} mrad)", before[*j], held[*j], err * 1e3);
            assert!(err < 0.03, "{name} {j} reached {:.3} rad, target {t}", held[*j]);
        }
        println!("{name} with the arm raised: base drift {:.1} mm, tilt {:.2}°, QP failures {}", drift * 1e3,
            tilt.to_degrees(), c.telemetry.qp_failures);
        // Balanced on the feet where they were (no step, no slip). The body holds its place over them and the centre of
        // mass goes where the arm puts it (within the feet); what drift there is, is the settling a standing robot shows
        // with its arms still (10-15 mm), plus a little. Centring the centre of mass instead slid the body back 39-47 mm.
        assert!(upright(&mut w, name, z0) && drift < 0.035, "{name} drifted {:.1} mm moving the arm", drift * 1e3);
        assert_eq!(c.telemetry.steps_taken, steps0, "{name} stepped to balance the arm");
        assert!(c.telemetry.max_slip < 0.005, "{name}: feet slipped {:.1} mm", c.telemetry.max_slip * 1e3);
        assert_eq!(c.telemetry.qp_failures, 0, "{name}: QP failed while tracking the arm");
        c.set_joint_posture(&joints, &[f64::NAN; 3]).expect("release");
        step_controlled(&mut w, std::slice::from_mut(&mut c), 1.5).unwrap();
        let back = joint_angles(&mut w, name);
        for j in joints {
            assert!((back[j] - before[j]).abs() < 0.1, "{name} {j} did not return: {:.3} vs {:.3}", back[j], before[j]);
        }
        assert!(upright(&mut w, name, z0), "{name} fell after the arm was released");
    }
}

/// What became of a pushed G1.
struct PushOutcome {
    upright: bool,
    steps: usize,
    /// When it was last seen stepping after the push, and whether it was standing still at the end [s].
    settled_after: f64,
    standing: bool,
    tilt_deg: f64,
    excursion: f64,
}

/// A sideways impulse on a G1 that has stood `2 s + extra` (every link gains the same velocity, the base's free joint
/// carrying it), then four seconds to recover, watched every 20 ms.
fn push_trial(impulse: f64, extra: f64) -> PushOutcome {
    let (mut w, mut c, z0) = stand("g1");
    if extra > 0.0 {
        step_controlled(&mut w, std::slice::from_mut(&mut c), extra).unwrap();
    }
    let (p1, _, _) = base(&mut w, "g1");
    let (_, mut v) = w.owner_state("g1").unwrap();
    v[1] += impulse / c.mass;
    w.set_owner_velocity("g1", &v).unwrap();
    let start = c.telemetry.steps_taken;
    let mut max_dev: f64 = 0.0;
    let mut settled_after = 0.0;
    let mut worst_tilt: f64 = 0.0;
    for k in 0..200 {
        step_controlled(&mut w, std::slice::from_mut(&mut c), 0.02).unwrap();
        let t = 0.02 * f64::from(k + 1);
        if k % 25 == 24 {
            trace(&mut w, &c, t);
        }
        let (p, _, tilt) = base(&mut w, "g1");
        max_dev = max_dev.max((p[1] - p1[1]).abs());
        worst_tilt = worst_tilt.max(tilt);
        if !c.is_standing() {
            settled_after = t;
        }
    }
    let upright = upright(&mut w, "g1", z0);
    let (_, _, tilt) = base(&mut w, "g1");
    let out = PushOutcome {
        upright,
        steps: c.telemetry.steps_taken - start,
        settled_after,
        standing: c.is_standing(),
        tilt_deg: tilt.to_degrees(),
        excursion: max_dev,
    };
    println!(
        "g1 push {impulse} N·s (Δv {:.2} m/s) after {:.2} s standing: upright {}, steps {}, standing again after {:.2} s ({}), largest lateral excursion {:.3} m, final tilt {:.1}° (worst {:.1}°)",
        impulse / c.mass, 2.0 + extra, out.upright, out.steps, out.settled_after, if out.standing { "still" } else { "still stepping" },
        out.excursion, out.tilt_deg, worst_tilt.to_degrees()
    );
    golden(&mut w, &format!("g1 push {impulse} after {extra}"));
    out
}

fn push_g1(impulse: f64) -> bool {
    push_trial(impulse, 0.0).upright
}

/// Diagnostic: which sideways pushes the G1 survives, and with how many steps (`DBG_PUSHES="22 24 26"`).
#[test]
#[ignore]
fn dbg_push_sweep() {
    let list = std::env::var("DBG_PUSHES").unwrap_or_else(|_| "20 22 24 26 28 30".into());
    for imp in list.split_whitespace().filter_map(|s| s.parse::<f64>().ok()) {
        push_trial(imp, 0.0);
    }
}

#[test]
fn the_g1_rides_out_a_10_ns_lateral_push() {
    assert!(push_g1(10.0), "g1 fell after a 10 N·s push");
}

#[test]
fn the_g1_rides_out_a_20_ns_lateral_push() {
    assert!(push_g1(20.0), "g1 fell after a 20 N·s push");
}

// Not met, and by this analysis out of the G1's reach. 40 N·s on its 33.3 kg is Δv = 1.20 m/s sideways; with the knees
// bent (ω = √(g/z) ≈ 3.95 rad/s) the capture point lands 0.30 m out, against the outer foot's edge at 0.157 m.
// - Stepping out with the loaded outer foot means unloading it first, with the VRP on the other foot. By the end of a
//   0.29 s swing the DCM is about 1.5 m out; the leg reaches about 0.7 m.
// - Crossing over with the unloaded foot, VRP held at the outer edge, needs a landing 0.61 m out. Hip adduction stops at
//   -0.52 rad, about +0.18 m.
// - Swinging the torso cannot shift the CMP the missing 0.1 m: that needs about 32 N·m held for 0.3 s.
// The 20 N·s push (capture offset 0.15 m) is ridden out without a step. 40 N·s suits a robot of 65–70 kg (Δv 0.6 m/s).
#[test]
#[ignore = "beyond the G1's capture region: 1.2 m/s sideways puts the capture point 0.30 m out (see the analysis above)"]
fn the_g1_catches_a_40_ns_lateral_push() {
    assert!(push_g1(40.0), "g1 fell after a 40 N·s push");
}

/// Walk forward at `vx` until 3 m are covered, turn 90° on the spot, stop.
fn walk_course(name: &str, vx: f64, wz: f64, budget_s: f64) {
    let (mut w, mut c) = settled(name);
    let (p0, yaw0, _) = base(&mut w, name);
    let mut t = 0.0_f64;
    let wall = Instant::now();
    c.set_base_command(vx, 0.0, 0.0);
    let mut speeds = Vec::new();
    let mut x2 = p0[0];
    while t < budget_s {
        step_controlled(&mut w, std::slice::from_mut(&mut c), 0.25).unwrap();
        t += 0.25;
        if (t * 4.0).round() as usize % 4 == 0 {
            trace(&mut w, &c, t);
        }
        if !upright(&mut w, name, p0[2]) {
            trace(&mut w, &c, t);
            panic!("{name} fell while walking at t = {t:.2} s");
        }
        let (p, _, _) = base(&mut w, name);
        if t > 2.0 {
            speeds.push(c.telemetry.com_vel[0]);
        }
        if (t - 2.0).abs() < 1e-9 {
            x2 = p[0];
        }
        if p[0] - p0[0] >= 3.0 {
            break;
        }
    }
    let (p1, _, _) = base(&mut w, name);
    let t_walk = t;
    let mean_v = speeds.iter().sum::<f64>() / speeds.len().max(1) as f64;
    let rms = (speeds.iter().map(|s| (s - vx).powi(2)).sum::<f64>() / speeds.len().max(1) as f64).sqrt();
    // Walking speed once under way: distance after the first 2 s over the time it took.
    let speed = (p1[0] - x2) / (t_walk - 2.0);
    println!("{name} walked {:.3} m forward, {:.3} m sideways in {t_walk:.2} s: speed after 2 s {speed:.3} m/s (command {vx}), mean CoM speed sample {mean_v:.3} m/s, rms speed error {rms:.3} m/s",
        p1[0] - p0[0], p1[1] - p0[1]);
    assert!(p1[0] - p0[0] >= 3.0, "{name} covered only {:.2} m", p1[0] - p0[0]);
    assert!(speed <= 1.05 * vx && speed >= 0.85 * vx, "{name} walked at {speed:.3} m/s for a {vx} m/s command");
    c.set_base_command(0.0, 0.0, wz);
    let mut turn_t = 0.0_f64;
    loop {
        step_controlled(&mut w, std::slice::from_mut(&mut c), 0.25).unwrap();
        turn_t += 0.25;
        let (_, yaw, _) = base(&mut w, name);
        if (turn_t * 4.0).round() as usize % 4 == 0 {
            trace(&mut w, &c, t + turn_t);
        }
        assert!(upright(&mut w, name, p0[2]), "{name} fell while turning");
        let turned = (yaw - yaw0).rem_euclid(std::f64::consts::TAU);
        if turned >= std::f64::consts::FRAC_PI_2 - 0.02 || turn_t > 12.0 {
            println!("{name} turned {:.1}° in {turn_t:.2} s", turned.to_degrees());
            assert!(turned >= std::f64::consts::FRAC_PI_2 - 0.05, "{name} turned only {:.1}°", turned.to_degrees());
            break;
        }
    }
    c.set_base_command(0.0, 0.0, 0.0);
    let mut stop_t = 0.0_f64;
    while stop_t < 6.0 {
        step_controlled(&mut w, std::slice::from_mut(&mut c), 0.25).unwrap();
        stop_t += 0.25;
        trace(&mut w, &c, t + turn_t + stop_t);
        if c.is_standing() && stop_t > 1.0 {
            break;
        }
    }
    let (p2, yaw2, tilt2) = base(&mut w, name);
    let sim = t + turn_t + stop_t + 0.5;
    println!(
        "{name} course: stopped {} after {stop_t:.2} s at [{:.3} {:.3}] heading {:.1}°, tilt {:.1}°, steps {}, max planted-foot slip {:.1} mm, QP failures {}/{}; {:.2} s wall per simulated s",
        if c.is_standing() { "standing" } else { "still stepping" }, p2[0], p2[1], yaw2.to_degrees(), tilt2.to_degrees(),
        c.telemetry.steps_taken, c.telemetry.max_slip * 1e3, c.telemetry.qp_failures, c.telemetry.qp_solves,
        wall.elapsed().as_secs_f64() / sim
    );
    golden(&mut w, &format!("{name} course {vx} {wz}"));
    assert!(upright(&mut w, name, p0[2]), "{name} fell stopping");
    assert!(c.is_standing(), "{name} did not stop");
}

/// The kitchen's fleet controller asks for forward speed and turning together, and more than a robot can do: the G1
/// was sent (1.65 m/s, 0, -1.95 rad/s) on its way out of a corner. The controller holds the request to its envelope,
/// and the robot walks the curve on its feet.
fn walk_curve(name: &str) {
    let (mut w, mut c) = settled(name);
    let (p0, yaw0, _) = base(&mut w, name);
    let ([fwd, _, _, yaw_max], _) = c.envelope();
    // A request beyond every limit, turning right, then a sharp reversal of the turn.
    c.set_base_command(1.65, 0.4, -1.95);
    let mut t = 0.0_f64;
    let mut last = p0;
    let mut travelled = 0.0;
    // Once the gait is under way (after 2 s), the base's progress along its own heading against the forward speed it
    // followed: the path's length alone counts a robot that covers it backwards or crabwise.
    let (mut ahead, mut asked) = (0.0, 0.0);
    while t < 10.0 {
        if (t - 5.0).abs() < 1e-9 {
            c.set_base_command(1.2, 0.0, 1.95);
        }
        step_controlled(&mut w, std::slice::from_mut(&mut c), 0.25).unwrap();
        t += 0.25;
        let followed = c.base_command();
        assert!(followed[0] <= fwd + 1e-9 && followed[2].abs() <= yaw_max + 1e-9, "{name} followed {followed:?}");
        if !upright(&mut w, name, p0[2]) {
            trace(&mut w, &c, t);
            panic!("{name} fell walking the curve at t = {t:.2} s");
        }
        let (p, yaw, _) = base(&mut w, name);
        travelled += ((p[0] - last[0]).powi(2) + (p[1] - last[1]).powi(2)).sqrt();
        if t > 2.0 {
            ahead += (p[0] - last[0]) * yaw.cos() + (p[1] - last[1]) * yaw.sin();
            asked += followed[0] * 0.25;
        }
        last = p;
    }
    let (_, yaw1, _) = base(&mut w, name);
    println!("{name} walked a curve: {travelled:.2} m in 10 s, {ahead:.2} m ahead of {asked:.2} m followed, net turn {:.1}°, steps {}, QP failures {}/{}, slip {:.1} mm",
        (yaw1 - yaw0).to_degrees(), c.telemetry.steps_taken, c.telemetry.qp_failures, c.telemetry.qp_solves, c.telemetry.max_slip * 1e3);
    assert!(travelled > 1.0, "{name} walked only {travelled:.2} m");
    assert!(ahead > 0.5 * asked, "{name} went {ahead:.2} m ahead where it followed {asked:.2} m");
    assert_eq!(c.telemetry.qp_failures, 0, "{name}: QP failures on the curve");
}

/// A meal dock is a few centimetres; the arm-dog's trot cannot steer that finely, so it is given the place to stand
/// and steps its feet onto footholds about it.
#[test]
fn the_quad_arm_steps_onto_a_place_to_stand() {
    steps_onto_places("quad-arm");
}

/// The arm-dog crawls onto a place turned far from its heading, carrying in its folded arm. Every foothold laid at once,
/// turned 1.1 rad its swinging fore left foot came down across the fore right, their shanks met and it fell (world shift
/// seeds 118 and 124, the macaroni carried onto the pasta station turned 1.2 rad); so each crawl turns it 0.6 rad at
/// most. None of its links may bear on another, and it stands on its place, square to it.
#[test]
fn the_quad_arm_crawls_round_onto_a_place_turned_far() {
    let name = "quad-arm";
    // Its arm as it carried the macaroni (seed 124, world step 7150).
    let arm = [
        "arm.shoulder.yaw",
        "arm.shoulder.pitch",
        "arm.elbow.pitch",
        "arm.elbow.roll",
        "arm.wrist.pitch",
        "arm.wrist.roll",
        "arm.jaw",
    ];
    let carry = [0.102, 2.151, -1.881, 0.0, -0.27, 0.0, 0.226];
    let wrap = |a: f64| {
        (a + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI
    };
    for (dyaw, kg) in [(-1.2, 1.15), (1.2, 1.15), (-1.1, 0.0), (1.6, 0.0)] {
        let (mut w, mut c) = settled(name);
        let links = w.owner_links(name).expect("links");
        let names = w.link_names().expect("names");
        c.set_joint_posture(&arm, &carry).expect("posture");
        if kg > 0.0 {
            hold(&mut w, &mut c, 0, kg);
        }
        step_controlled(&mut w, std::slice::from_mut(&mut c), 2.0).unwrap();
        let (p0, yaw0, _) = base(&mut w, name);
        let st0 = c.telemetry.station;
        let target = [st0[0] + 0.05, st0[1], yaw0 + dyaw];
        c.set_stance_target(Some(target));
        let mut t = 0.0;
        while t < 25.0 {
            step_controlled(&mut w, std::slice::from_mut(&mut c), CONTROL_DT).unwrap();
            t += CONTROL_DT;
            let own = |l: i64| usize::try_from(l).is_ok_and(|l| links.contains(&l));
            let touching = w
                .contacts()
                .iter()
                .find(|k| own(k.link_a) && own(k.link_b) && k.force[0].abs() > 0.5)
                .map(|k| (k.link_a, k.link_b, k.force[0]));
            if let Some((a, b, n)) = touching {
                let (a, b) = (&names[a as usize], &names[b as usize]);
                panic!(
                    "{name} turning {dyaw} rad onto its place: {a} bore on {b} ({n:.1} N) at {t:.2} s"
                );
            }
            assert!(
                upright(&mut w, name, p0[2]),
                "{name} fell turning {dyaw} rad onto its place, {t:.2} s in"
            );
        }
        let (_, yaw, _) = base(&mut w, name);
        let st = c.telemetry.station;
        let off = (st[0] - target[0]).hypot(st[1] - target[1]);
        println!(
            "{name} turned {dyaw} rad onto its place carrying {kg} kg: standing {:.1} mm off, \
             heading {:.1} mrad off, steps {}",
            off * 1e3,
            wrap(yaw - target[2]) * 1e3,
            c.telemetry.steps_taken
        );
        let what = format!("{name} turned {dyaw} rad onto its place carrying {kg} kg");
        golden(&mut w, &what);
        assert!(off < 0.012, "standing {:.1} mm off its place", off * 1e3);
        let heading = wrap(yaw - target[2]);
        assert!(heading.abs() < 0.05, "heading {heading:.3} rad off");
    }
}

#[test]
fn spot_steps_onto_a_place_to_stand() {
    steps_onto_places("spot");
}

#[test]
fn spot_stands_balanced_under_whole_body_control() {
    stand("spot");
}

#[test]
fn spot_trots_three_metres_and_turns() {
    walk_course("spot", 0.3, 0.6, 30.0);
}

#[test]
fn spot_backs_away_while_turning() {
    back_and_turn("spot");
}

#[test]
fn spot_trots_a_curve_it_was_asked_to_overdrive() {
    walk_curve("spot");
}

/// Above `turning` (0.25 rad/s), the quadruped trot's shortfall integral fades so curves cannot overdrive a reversal.
/// With exact instantaneous spherical foot contact tracking, Spot's QP-planned and world contact forces match without
/// the 25 N lever-arm shortfall from a fixed link-local sphere pole, so Spot holds its forward speed through the turn.
#[test]
fn spot_holds_forward_speed_while_turning_across_the_integral_threshold() {
    for wz in [0.35_f64, 0.50_f64] {
        let (mut w, mut c) = settled("spot");
        let (p0, _, _) = base(&mut w, "spot");
        c.set_base_command(0.15, 0.0, wz);
        let (mut v_fwd_sum, mut f_plan_sum, mut f_world_sum, mut n) = (0.0, 0.0, 0.0, 0.0);
        let mut t = 0.0;
        while t < 6.0 - 1e-9 {
            step_controlled(&mut w, std::slice::from_mut(&mut c), CONTROL_DT).unwrap();
            t += CONTROL_DT;
            assert!(upright(&mut w, "spot", p0[2]), "spot fell turning at {wz} rad/s at t={t:.2}");
            if t > 2.0 {
                let (_, yaw, _) = base(&mut w, "spot");
                let (cy, sy) = (yaw.cos(), yaw.sin());
                let tl = &c.telemetry;
                v_fwd_sum += tl.com_vel[0] * cy + tl.com_vel[1] * sy;
                f_plan_sum += tl.force_plan[0] * cy + tl.force_plan[1] * sy;
                f_world_sum += tl.force_world[0] * cy + tl.force_world[1] * sy;
                n += 1.0;
            }
        }
        let (v_fwd, f_plan, f_world) = (v_fwd_sum / n, f_plan_sum / n, f_world_sum / n);
        println!(
            "spot turning at {wz:.2} rad/s (cmd 0.15 m/s): v_fwd {v_fwd:.3} m/s, F_fwd plan {f_plan:+.2} N vs world {f_world:+.2} N, QP failures {}",
            c.telemetry.qp_failures
        );
        golden(&mut w, &format!("spot turning at {wz:.2}"));
        assert!(v_fwd > 0.12, "spot made only {v_fwd:.3} m/s forward while turning at {wz} rad/s");
        assert!(
            (f_plan - f_world).abs() < 3.0,
            "spot planned vs world forward force mismatch {:.2} N (plan {f_plan:+.2}, world {f_world:+.2})",
            (f_plan - f_world).abs()
        );
        assert_eq!(c.telemetry.qp_failures, 0, "spot QP failures turning at {wz} rad/s");
    }
}

/// Spot reaches forward from its stowed home pose and holds its body still while the jaw would close.
#[test]
fn spot_holds_its_body_still_while_its_arm_works() {
    let name = "spot";
    let joints = ["arm.shoulder.yaw", "arm.shoulder.pitch", "arm.elbow.pitch", "arm.wrist.pitch"];
    let reach = [-0.10, 0.85, -1.19, 0.37];
    let (mut w, mut c) = settled(name);
    step_controlled(&mut w, std::slice::from_mut(&mut c), 1.0).unwrap();
    let rest = joint_angles(&mut w, name);
    let (p0, _, _) = base(&mut w, name);
    let from: Vec<f64> = joints.iter().map(|j| rest[*j]).collect();
    let steps0 = c.telemetry.steps_taken;
    let d3 = |a: [f64; 3], b: [f64; 3]| ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
    let (mut max_off, mut t) = (0.0f64, 0.0f64);
    // Unfolding from Menagerie's stowed shoulder (3.14 rad) to 0.85 rad takes ~1.5 s within the 2 rad/s posture rate.
    let dur = 1.5;
    while t < dur - 1e-9 {
        t += 0.02;
        let s: f64 = (t / dur).min(1.0);
        let s = s * s * (3.0 - 2.0 * s);
        let q: Vec<f64> = from.iter().zip(reach).map(|(a, b)| a + s * (b - a)).collect();
        c.set_joint_posture(&joints, &q).expect("posture");
        step_controlled(&mut w, std::slice::from_mut(&mut c), 0.02).unwrap();
        max_off = max_off.max(d3(base(&mut w, name).0, p0));
    }
    let (p_stop, _, _) = base(&mut w, name);
    step_controlled(&mut w, std::slice::from_mut(&mut c), 0.6).unwrap();
    let (p_closed, _, _) = base(&mut w, name);
    step_controlled(&mut w, std::slice::from_mut(&mut c), 1.0).unwrap();
    let (p_end, _, tilt) = base(&mut w, name);
    let held = joint_angles(&mut w, name);
    println!(
        "{name} reaching: body moved up to {:.1} mm while the arm moved, {:.1} mm while the jaw would close, {:.1} mm from start; tilt {:.2}°, steps {}, QP failures {}",
        max_off * 1e3, d3(p_closed, p_stop) * 1e3, d3(p_end, p0) * 1e3, tilt.to_degrees(), c.telemetry.steps_taken - steps0, c.telemetry.qp_failures
    );
    for (j, target) in joints.iter().zip(reach) {
        assert!((held[*j] - target).abs() < 0.03, "{name} {j} reached {:.3} rad, target {target}", held[*j]);
    }
    golden(&mut w, "spot holds its body while its arm works");
    assert!(upright(&mut w, name, p0[2]), "{name} fell reaching");
    assert_eq!(c.telemetry.steps_taken, steps0, "{name} stepped while its arm worked");
    assert!(d3(p_closed, p_stop) < 0.0015, "{name}: body moved {:.1} mm after the arm stopped", d3(p_closed, p_stop) * 1e3);
    assert!(max_off < 0.005, "{name}: body moved {:.1} mm while reaching", max_off * 1e3);
    assert_eq!(c.telemetry.qp_failures, 0);
}

/// Spot carries the 0.6 kg stock base in its folded arm, backing out and turning away at its full turn rate.
#[test]
fn spot_turns_away_carrying_the_stock_base() {
    let name = "spot";
    let (mut w, mut c) = settled(name);
    let (p0, _, _) = base(&mut w, name);
    c.set_joint_posture(&["arm.shoulder.yaw", "arm.shoulder.pitch", "arm.elbow.pitch", "arm.wrist.pitch"], &[-0.015, 2.09, -2.08, -0.004])
        .expect("posture");
    hold(&mut w, &mut c, 0, 0.6);
    step_controlled(&mut w, std::slice::from_mut(&mut c), 1.5).unwrap();
    let mut worst_tilt = 0.0f64;
    let mut t = 0.0;
    while t < 8.0 {
        if t < 2.0 { c.set_base_command(-0.13, 0.0, 0.0) } else { c.set_base_command(0.075, 0.0, -0.5) }
        step_controlled(&mut w, std::slice::from_mut(&mut c), 0.1).unwrap();
        t += 0.1;
        let (_, _, tilt) = base(&mut w, name);
        worst_tilt = worst_tilt.max(tilt);
        assert!(upright(&mut w, name, p0[2]), "{name} fell backing out and turning away with 0.6 kg at {t:.1} s");
    }
    println!(
        "{name} backing out and turning away with 0.6 kg: worst tilt {:.1}°, steps {}, QP failures {}",
        worst_tilt.to_degrees(), c.telemetry.steps_taken, c.telemetry.qp_failures
    );
    golden(&mut w, "spot turns away with the stock base");
    assert!(worst_tilt < 0.2, "{name} tilted {:.1}°", worst_tilt.to_degrees());
    assert_eq!(c.telemetry.qp_failures, 0);
}

fn steps_onto_places(name: &str) {
    // The last is the meal's clearing of a shelf: 27 cm straight back carrying the stock base (0.6 kg) in the folded arm.
    for (dx, dy, dyaw) in [(0.05, 0.03, 0.1), (-0.12, 0.08, -0.25), (0.2, -0.1, 0.0), (-0.27, 0.0, 0.0)] {
        let (mut w, mut c) = settled(name);
        if dx < -0.2 {
            c.set_joint_posture(&["arm.shoulder.yaw", "arm.shoulder.pitch", "arm.elbow.pitch", "arm.wrist.pitch"],
                &[-0.015, 2.09, -2.08, -0.004]).expect("posture");
            hold(&mut w, &mut c, 0, 0.6);
            step_controlled(&mut w, std::slice::from_mut(&mut c), 1.0).unwrap();
        }
        let (p0, yaw0, z0) = base(&mut w, name);
        // Nose to tail (fore left to hind left foot), as it stands before it moves.
        let span = |p: &[[f64; 3]]| ((p[0][0] - p[2][0]).powi(2) + (p[0][1] - p[2][1]).powi(2)).sqrt();
        let span0 = span(&c.telemetry.feet_pos);
        // A place to stand is where the body rests over the feet (`station`), as a figure's root stands at its dock.
        let st0 = c.telemetry.station;
        let target = [st0[0] + dx, st0[1] + dy, yaw0 + dyaw];
        c.set_stance_target(Some(target));
        // A crawl takes about 1.3 s a foot (its weight shift, then the swing): two passes round four feet for the
        // farthest of these places.
        let mut t = 0.0;
        while t < 10.0 {
            step_controlled(&mut w, std::slice::from_mut(&mut c), 0.25).unwrap();
            t += 0.25;
            if std::env::var("TRACE_STANCE").is_ok() {
                trace(&mut w, &c, t);
                println!("      feet {:?} plan {:?} target {target:?}",
                    c.telemetry.feet_pos.iter().map(|p| [(p[0] * 1e3).round() / 1e3, (p[1] * 1e3).round() / 1e3]).collect::<Vec<_>>(),
                    c.telemetry.plan);
            }
            if !upright(&mut w, name, p0[2]) {
                trace(&mut w, &c, t);
                panic!("{name} fell stepping to ({dx}, {dy}, {dyaw}) at t = {t:.2} s");
            }
        }
        let st = c.telemetry.station;
        let (_, yaw, tilt) = base(&mut w, name);
        let off = ((st[0] - target[0]).powi(2) + (st[1] - target[1]).powi(2)).sqrt();
        // And it stands on its own stance, not stretched: nose to tail as when it began.
        let stretch = (span(&c.telemetry.feet_pos) - span0).abs();
        println!("{name} to ({dx}, {dy}, {dyaw}): stance {:.1} mm off its own length", stretch * 1e3);
        assert!(stretch < 0.03, "stance stretched {:.1} mm", stretch * 1e3);
        println!("{name} to ({dx}, {dy}, {dyaw}): standing {:.1} mm off, heading {:.1} mrad off, tilt {:.1}°, standing {}, steps {}, QP failures {}",
            off * 1e3, (yaw - target[2]) * 1e3, tilt.to_degrees(), c.is_standing(), c.telemetry.steps_taken, c.telemetry.qp_failures);
        golden(&mut w, &format!("{name} to ({dx}, {dy}, {dyaw})"));
        let _ = z0;
        assert!(off < 0.01, "standing {:.1} mm from the place", off * 1e3);
        assert!((yaw - target[2]).abs() < 0.05, "heading {:.3} rad off", yaw - target[2]);
        assert!(c.is_standing(), "still stepping");
        assert_eq!(c.telemetry.qp_failures, 0);
    }
}

/// Docking, the fleet backs a robot away while it turns. It must go backward: a robot drifting forward under a backward
/// command once read as too slow, and the speed feedback drove it further forward until it fell.
fn back_and_turn(name: &str) {
    let (mut w, mut c) = settled(name);
    let (p0, yaw0, _) = base(&mut w, name);
    c.set_base_command(-0.2, 0.0, -1.95);
    let mut t = 0.0_f64;
    while t < 4.0 {
        step_controlled(&mut w, std::slice::from_mut(&mut c), 0.25).unwrap();
        t += 0.25;
        if !upright(&mut w, name, p0[2]) {
            trace(&mut w, &c, t);
            panic!("{name} fell backing while turning at t = {t:.2} s");
        }
    }
    let (p1, yaw1, _) = base(&mut w, name);
    // Displacement along the starting heading: backing turns the heading, so compare with the mean heading.
    let mid = yaw0 + 0.5 * (yaw1 - yaw0);
    let along = (p1[0] - p0[0]) * mid.cos() + (p1[1] - p0[1]) * mid.sin();
    println!("{name} backed {along:.3} m along its heading while turning {:.1}°, QP failures {}",
        (yaw1 - yaw0).to_degrees(), c.telemetry.qp_failures);
    assert!(along < -0.15, "{name} moved {along:.3} m along its heading under a backward command");
    assert_eq!(c.telemetry.qp_failures, 0, "{name}: QP failures backing");
}

#[test]
fn the_g1_backs_away_while_turning() {
    back_and_turn("g1");
}

#[test]
fn optimus_backs_away_while_turning() {
    back_and_turn("optimus");
}

#[test]
fn the_quad_arm_backs_away_while_turning() {
    back_and_turn("quad-arm");
}

#[test]
fn the_g1_walks_a_curve_it_was_asked_to_overdrive() {
    walk_curve("g1");
}

#[test]
fn optimus_walks_a_curve_it_was_asked_to_overdrive() {
    walk_curve("optimus");
}

#[test]
fn the_quad_arm_trots_a_curve_it_was_asked_to_overdrive() {
    walk_curve("quad-arm");
}

#[test]
fn the_g1_walks_three_metres_turns_ninety_degrees_and_stops() {
    walk_course("g1", 0.3, 0.5, 30.0);
}

#[test]
fn optimus_walks_three_metres_turns_ninety_degrees_and_stops() {
    walk_course("optimus", 0.3, 0.5, 30.0);
}

#[test]
fn the_quad_arm_trots_three_metres_and_turns() {
    walk_course("quad-arm", 0.3, 0.6, 30.0);
}

#[test]
fn the_g1_reaches_for_a_pan_and_lifts_it_off_a_counter() {
    pan_scene(false);
}

#[test]
fn the_g1_carries_the_pan_a_metre() {
    pan_scene(true);
}

/// A 2 kg pan on a counter at the G1's left: reach (wrist within 2 cm of the grip), weld, lift it clear; with
/// `walk_with_it`, walk 1 m holding it and stop.
fn pan_scene(walk_with_it: bool) {
    let mut w = world();
    add_robot(&mut w, "g1", "g1", 0.0, 0.0);
    // A counter to the robot's left front (near edge 0.35 m to the side), its top 0.75 m up; a 2 kg pan on it.
    w.add_static_box([0.30, 0.15, 0.375], [0.25, 0.50, 0.375], UP, 0.5).unwrap();
    let hp = [0.12, 0.08, 0.02];
    w.add_prop("pan", 2.0, [0.0; 3], box_inertia(2.0, hp), Shape::Prim(ColliderShape::Box { half_extents: hp }),
        [0.25, 0.43, 0.75 + 0.021], UP, 0.4).unwrap();
    let mut c = Controller::new(&mut w, "g1").unwrap();
    step_controlled(&mut w, std::slice::from_mut(&mut c), 0.5).unwrap();
    let (p0, _, _) = base(&mut w, "g1");
    // The G1's wrist frame is the pelvis frame at the zero pose, hand hanging down: keep that orientation.
    let down = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
    // Wrist over the pan's near half, the hand reaching down to it.
    let grip = [0.25, 0.40, 0.89];
    c.set_hand_target(0, Some(HandTarget { p: grip, r: down, base_frame: false })).unwrap();
    let mut reached = f64::INFINITY;
    for k in 0..12 {
        step_controlled(&mut w, std::slice::from_mut(&mut c), 0.25).unwrap();
        let hp = c.hand_position(&mut w, 0).unwrap();
        reached = ((hp[0] - grip[0]).powi(2) + (hp[1] - grip[1]).powi(2) + (hp[2] - grip[2]).powi(2)).sqrt();
        if k % 2 == 1 {
            trace(&mut w, &c, 0.5 + 0.25 * f64::from(k + 1));
            println!("    hand at [{:.3} {:.3} {:.3}], {:.1} mm from the grip", hp[0], hp[1], hp[2], reached * 1e3);
        }
        assert!(upright(&mut w, "g1", p0[2]), "g1 fell reaching");
    }
    assert!(reached < 0.02, "hand {reached} m from the grip");
    let link = c.hand_link_name(0).unwrap();
    w.grasp("g1", &link, "pan", true).unwrap();
    c.set_payload(0, 2.0);
    // Lift, then carry it in front of the chest while walking 1 m.
    let carry = [0.30, 0.18, 0.95];
    c.set_hand_target(0, Some(HandTarget { p: carry, r: down, base_frame: true })).unwrap();
    step_controlled(&mut w, std::slice::from_mut(&mut c), 1.5).unwrap();
    let pan_lift = w.owner_state("pan").unwrap().0[2];
    println!("pan lifted to {pan_lift:.3} m (it sat at 0.771 m)");
    assert!(pan_lift > 0.80, "the pan was not lifted");
    assert!(upright(&mut w, "g1", p0[2]), "g1 fell lifting the pan");
    if !walk_with_it {
        return;
    }
    c.set_base_command(0.25, 0.0, 0.0);
    let (b0, _, _) = base(&mut w, "g1");
    let mut t = 0.0_f64;
    while t < 12.0 {
        step_controlled(&mut w, std::slice::from_mut(&mut c), 0.25).unwrap();
        t += 0.25;
        trace(&mut w, &c, t);
        assert!(upright(&mut w, "g1", p0[2]), "g1 fell carrying the pan at t {t}");
        if base(&mut w, "g1").0[0] - b0[0] >= 1.0 {
            break;
        }
    }
    c.set_base_command(0.0, 0.0, 0.0);
    for k in 0..8 {
        step_controlled(&mut w, std::slice::from_mut(&mut c), 0.25).unwrap();
        trace(&mut w, &c, t + 0.25 * f64::from(k + 1));
    }
    let (b1, _, tilt) = base(&mut w, "g1");
    let pan = w.owner_state("pan").unwrap().0;
    println!("g1 carried the pan {:.3} m in {t:.2} s; pan now at [{:.3} {:.3} {:.3}] (held {:.3} m above the counter top), tilt {:.1}°, QP failures {}",
        b1[0] - b0[0], pan[0], pan[1], pan[2], pan[2] - 0.75, tilt.to_degrees(), c.telemetry.qp_failures);
    golden(&mut w, &format!("g1 pan scene, walking with it {walk_with_it}"));
    assert!(b1[0] - b0[0] >= 1.0, "carried only {:.2} m", b1[0] - b0[0]);
    assert!(pan[2] > 0.8, "pan dropped to {}", pan[2]);
}

/// Profiling only (`--ignored`): the three robots walking curves for `BENCH_S` seconds (default 20), timed in the
/// controllers' and the world's parts, for a sampler to attribute.
#[test]
#[ignore]
fn bench_three_robots_walking() {
    let h: f64 = std::env::var("BENCH_H").ok().and_then(|s| s.parse().ok()).unwrap_or(H);
    let mut w = World::new(h, [0.0, 0.0, -G]);
    w.add_floor(0.0, 0.8);
    add_robot(&mut w, "g1", "g1", -2.0, 0.0);
    add_robot(&mut w, "optimus", "optimus", 0.0, 2.0);
    add_robot(&mut w, "quad-arm", "quad-arm", 2.0, 0.0);
    let mut cs: Vec<Controller> = ["g1", "optimus", "quad-arm"].iter().map(|id| Controller::new(&mut w, id).unwrap()).collect();
    step_controlled(&mut w, &mut cs, 0.5).unwrap();
    for c in cs.iter_mut() {
        c.set_base_command(0.3, 0.0, 0.25);
    }
    let secs: f64 = std::env::var("BENCH_S").ok().and_then(|s| s.parse().ok()).unwrap_or(20.0);
    let (mut ctl, mut phys) = (0.0, 0.0);
    for _ in 0..(secs / CONTROL_DT).round() as usize {
        let t0 = Instant::now();
        for c in cs.iter_mut() {
            c.update(&mut w, CONTROL_DT).unwrap();
        }
        let t1 = Instant::now();
        w.step(CONTROL_DT).unwrap();
        ctl += (t1 - t0).as_secs_f64();
        phys += t1.elapsed().as_secs_f64();
    }
    let fallen: Vec<&str> = ["g1", "optimus", "quad-arm"].into_iter().filter(|id| base(&mut w, id).0[2] < 0.3).collect();
    println!("bench: {secs} s (substep {h}) of three robots walking curves: controllers {:.3} s/s, world {:.3} s/s, contacts now {}, narrow {:?}, fallen {fallen:?}",
        ctl / secs, phys / secs, w.contacts().len(), w.narrow_counts());
}

#[test]
fn three_controlled_robots_cost() {
    let mut w = world();
    add_robot(&mut w, "g1", "g1", -1.5, 0.0);
    add_robot(&mut w, "optimus", "optimus", 0.0, 0.0);
    add_robot(&mut w, "quad-arm", "quad-arm", 1.5, 0.0);
    let mut cs: Vec<Controller> = ["g1", "optimus", "quad-arm"].iter().map(|id| Controller::new(&mut w, id).unwrap()).collect();
    step_controlled(&mut w, &mut cs, 0.5).unwrap();
    // The same loop as `step_controlled`, timed in its two parts: the three controllers, and the world's step. Every
    // period's link poses also go into a digest (FNV-1a over their bits): a world-step optimisation that claims to be
    // exact must leave it unchanged.
    let mut digest: u64 = 0xcbf2_9ce4_8422_2325;
    let mut run = |w: &mut World, cs: &mut [Controller], secs: f64| -> (f64, f64) {
        let (mut ctl, mut phys) = (0.0, 0.0);
        let periods = (secs / CONTROL_DT).round() as usize;
        for _ in 0..periods {
            let t0 = Instant::now();
            for c in cs.iter_mut() {
                c.update(w, CONTROL_DT).unwrap();
            }
            let t1 = Instant::now();
            w.step(CONTROL_DT).unwrap();
            ctl += (t1 - t0).as_secs_f64();
            phys += t1.elapsed().as_secs_f64();
            for x in w.link_poses().unwrap() {
                for b in x.to_bits().to_le_bytes() {
                    digest = (digest ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
                }
            }
        }
        (ctl / secs, phys / secs)
    };
    let (sc, sp) = run(&mut w, &mut cs, 1.0);
    for c in &mut cs {
        c.set_base_command(0.25, 0.0, 0.0);
    }
    let (wc, wp) = run(&mut w, &mut cs, 2.0);
    println!(
        "three controlled robots, wall time per simulated second: standing {:.3} s ({sc:.3} controllers, {sp:.3} world), walking {:.3} s ({wc:.3} controllers, {wp:.3} world)",
        sc + sp, wc + wp
    );
    let per_period_us = 1e6 * wc * CONTROL_DT / cs.len() as f64;
    println!("one controller period, walking: {per_period_us:.0} µs per robot");
    let (q, _) = w.owner_state("g1").unwrap();
    println!("trajectory digest {digest:016x}, g1 base at [{:.9}, {:.9}, {:.9}]", q[0], q[1], q[2]);
    let [run, proved, skipped, apart] = w.narrow_counts();
    println!(
        "moving-pair narrow phase: {run} contact queries, {proved} separations proven, {skipped} skipped on a proof, {apart} with shape spheres apart"
    );
}

/// The kitchen's fixture twins as the page's world fleet hands them to the world (`world_fleet.ts`): every fixture's
/// boxes `[min x, y, z, max x, y, z]` from `web/static/kitchen/world/fixture_twins.json`, each numbered with its
/// fixture's place in the file as its group.
fn fixture_twins() -> (Vec<[f64; 6]>, Vec<u32>) {
    let dir = env!("CARGO_MANIFEST_DIR");
    let json = std::fs::read_to_string(format!("{dir}/../../web/static/kitchen/world/fixture_twins.json"))
        .expect("fixture twins");
    let (mut boxes, mut groups) = (Vec::new(), Vec::new());
    for (g, part) in json.split("\"boxes\":[").skip(1).enumerate() {
        let list = &part[..part.find(']').expect("boxes end")];
        let v: Vec<f64> =
            list.split(',').filter(|x| !x.trim().is_empty()).map(|x| x.trim().parse().expect("number")).collect();
        let (sextets, rest) = v.as_chunks::<6>();
        assert!(rest.is_empty(), "fixture {g}: {} box values", v.len());
        boxes.extend_from_slice(sextets);
        groups.extend(std::iter::repeat_n(u32::try_from(g).expect("group"), sextets.len()));
    }
    (boxes, groups)
}

/// The page's world shift in its kitchen (`world_fleet.ts` `sync`, `lie_fleet.ts` `stepWorld`): the floor, the 93
/// fixtures' 21,505 twin boxes and the room's four walls, with the page's friction; G1 along the first prep table (at
/// its right hand), Optimus along the speed racks (at its left), the arm-dog along the packing shelves (at its right).
/// They settle under control for 0.5 s and walk forward and back along their fixtures for `secs`, stepped as
/// `step_controlled` steps them; returns the world, the controllers' and the world's wall time [s], and a digest of every
/// period's contacts (FNV-1a over their bits, as `golden` takes them).
fn kitchen_shift(h: f64, secs: f64) -> (World, f64, f64, u64) {
    const FLOOR_MU: f64 = 0.78;
    const FIXTURE_MU: f64 = 0.5;
    let mut w = World::new(h, [0.0, 0.0, -G]);
    w.add_floor(0.0, FLOOR_MU);
    let (boxes, groups) = fixture_twins();
    assert_eq!(w.add_static_boxes(&boxes, &groups, FIXTURE_MU).unwrap(), 21_505);
    let (width, depth, t, height) = (15.24, 19.507, 0.2, 2.4);
    for (lo, hi) in [
        ([-t, -t, 0.0], [width + t, 0.0, height]),
        ([-t, depth, 0.0], [width + t, depth + t, height]),
        ([-t, 0.0, 0.0], [0.0, depth, height]),
        ([width, 0.0, 0.0], [width + t, depth, height]),
    ] {
        let half = [0, 1, 2].map(|k| f64::max(0.001, (hi[k] - lo[k]) / 2.0));
        let c = [0, 1, 2].map(|k| (hi[k] + lo[k]) / 2.0);
        w.add_static_box(half, c, UP, FIXTURE_MU).unwrap();
    }
    let robots = [("g1", 1.6, 12.72, 0.0), ("optimus", 9.02, 3.0, std::f64::consts::FRAC_PI_2), ("quad-arm", 11.3, 3.33, 0.0)];
    let dir = env!("CARGO_MANIFEST_DIR");
    for &(name, x, y, yaw) in &robots {
        let xml = std::fs::read_to_string(format!("{dir}/tests/fixtures/{name}.urdf")).expect("urdf");
        let json = std::fs::read_to_string(format!("{dir}/tests/fixtures/{name}.hulls.json")).expect("hulls");
        w.add_robot_urdf(name, &xml, &hulls(&json), [x, y, 1.5], [(yaw / 2.0).cos(), 0.0, 0.0, (yaw / 2.0).sin()], FLOOR_MU)
            .expect("import");
        // A hand's palm and fingers do not collide with one another (`world_fleet.ts` `handLinks`).
        let links: Vec<&str> = xml.split("<link name=\"").skip(1).filter_map(|s| s.split('"').next()).collect();
        for side in ["left", "right"] {
            let (wrist, hand_prefix) = (format!("{side}.wrist.yaw"), format!("{side}.hand."));
            let hand: Vec<&str> = links.iter().copied().filter(|n| *n == wrist || n.starts_with(&hand_prefix)).collect();
            if hand.len() > 1 {
                w.exclude_self_contacts(name, &hand).unwrap();
            }
        }
        w.place_on(name, 0.0, 0.001).expect("place");
    }
    let mut cs: Vec<Controller> = robots.iter().map(|r| Controller::new(&mut w, r.0).unwrap()).collect();
    step_controlled(&mut w, &mut cs, 0.5).unwrap();
    let (mut ctl, mut phys) = (0.0, 0.0);
    let mut digest: u64 = 0xcbf2_9ce4_8422_2325;
    // Forward and back along its fixture, turning every 4 s (1000 periods), at the speed the controllers follow backwards
    // too: each robot stays beside its fixture however long the shift runs.
    let periods = (secs / CONTROL_DT).round() as usize;
    for k in 0..periods {
        if k % 1000 == 0 {
            let v = if (k / 1000) % 2 == 0 { 0.15 } else { -0.15 };
            for c in cs.iter_mut() {
                c.set_base_command(v, 0.0, 0.0);
            }
        }
        let t0 = Instant::now();
        for c in cs.iter_mut() {
            c.update(&mut w, CONTROL_DT).unwrap();
        }
        let t1 = Instant::now();
        w.step(CONTROL_DT).unwrap();
        ctl += (t1 - t0).as_secs_f64();
        phys += t1.elapsed().as_secs_f64();
        for c in w.contacts() {
            for x in c.point.iter().chain(&c.normal).chain(&c.force).chain(std::iter::once(&c.distance)) {
                for b in x.to_bits().to_le_bytes() {
                    digest = (digest ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
                }
            }
        }
    }
    (w, ctl, phys, digest)
}

/// Profiling only (`--ignored`): the page's world shift in its kitchen (`kitchen_shift`) for `BENCH_S` seconds (default
/// 20) at the page's substep (`BENCH_H`, default 4 ms), timed in the controllers' and the world's parts. The kitchen's
/// twenty thousand fixture boxes are the static narrow phase the bare-floor bench never meets.
#[test]
#[ignore]
fn bench_three_robots_in_the_kitchen() {
    let h: f64 = std::env::var("BENCH_H").ok().and_then(|s| s.parse().ok()).unwrap_or(0.004);
    let secs: f64 = std::env::var("BENCH_S").ok().and_then(|s| s.parse().ok()).unwrap_or(20.0);
    let (mut w, ctl, phys, contacts) = kitchen_shift(h, secs);
    let at: Vec<String> = ["g1", "optimus", "quad-arm"]
        .into_iter()
        .map(|id| {
            let (p, yaw, tilt) = base(&mut w, id);
            format!("{id} [{:.2} {:.2} {:.2}] yaw {:.0}° tilt {:.0}°", p[0], p[1], p[2], yaw.to_degrees(), tilt.to_degrees())
        })
        .collect();
    // Contacts with a fixture rather than the floor: the static side (-1), not the floor's normal at the floor.
    let fixture = w.contacts().iter().filter(|c| c.link_a < 0 && (c.normal != [0.0, 0.0, 1.0] || c.point[2] > 0.1)).count();
    println!("kitchen bench: {secs} s (substep {h}) of three robots walking along fixtures: controllers {:.4} s/s, world {:.4} s/s, contacts now {} ({fixture} with fixtures), narrow {:?}, static {:?}, errors {:?}; {}",
        ctl / secs, phys / secs, w.contacts().len(), w.narrow_counts(), w.static_counts(), w.narrowphase_errors().0, at.join(", "));
    golden(&mut w, &format!("kitchen bench {secs} s"));
    println!("golden kitchen bench {secs} s, every period's contacts: {contacts:016x}");
}

/// The static narrow phase on the kitchen's own fixtures, for the goldens: eight seconds of the page's world shift in
/// its kitchen (`kitchen_shift`), robots walking along fixtures (from about 6.6 s the arm-dog's right legs come within
/// the contact margin of the packing shelves' front).
#[test]
fn three_robots_walk_along_the_kitchen_fixtures() {
    let (mut w, _, _, contacts) = kitchen_shift(0.004, 8.0);
    println!("kitchen: narrow {:?}, static {:?}", w.narrow_counts(), w.static_counts());
    golden(&mut w, "three robots along the kitchen fixtures");
    println!("golden three robots along the kitchen fixtures, every period's contacts: {contacts:016x}");
}

/// Diagnostic: 1.2 s of standing, period by period (`cargo test --test control -- --ignored dbg_g1_trace`).
#[test]
#[ignore]
fn dbg_g1_trace() {
    let mut w = world();
    add_robot(&mut w, "g1", "g1", 0.0, 0.0);
    let mut c = Controller::new(&mut w, "g1").unwrap();
    println!("feet {:?}", c.feet.iter().map(|f| (f.link, f.points.clone(), f.center)).collect::<Vec<_>>());
    println!("mass {}", c.mass);
    for k in 0..60 {
        let r = step_controlled(&mut w, std::slice::from_mut(&mut c), 0.02);
        let (q, v) = w.owner_state("g1").unwrap();
        let vmax = v.iter().skip(6).fold(0.0f64, |a, b| a.max(b.abs()));
        let n = w.contacts().len();
        let fmax = w.contacts().iter().fold(0.0f64, |a, cc| a.max(cc.force[0].abs()));
        let qd: f64 = q.iter().zip(c.q_nominal()).skip(7).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
        trace(&mut w, &c, 0.02 * f64::from(k + 1));
        println!("    fz {:?} contacts {n} fmax {fmax:.1} joint vmax {vmax:.3} max posture err {qd:.3} tau max {:.1}", c.telemetry.foot_fz, c.last_tau_max());
        if let Err(e) = r {
            println!("ERROR {e:?}");
            for cc in w.contacts() {
                println!("   contact a {} b {} p {:?} n {:?} d {:.4} f {:?}", cc.link_a, cc.link_b, cc.point, cc.normal, cc.distance, cc.force);
            }
            break;
        }
    }
}

/// Diagnostic: walking at `DBG_VX` (default 0.3 m/s) for `DBG_SECS` (default 4 s), every 20 ms: step phase, base
/// height, roll, pitch, yaw, CoM, DCM error, the VRP asked for and the one clamped to the support, each foot's sole
/// centre, floor force and planned contact points, the QP status, and every touchdown (when, where, aimed where, by
/// force or by timeout). `DBG_ROBOT=optimus cargo test --test control -- --ignored dbg_walk_trace --nocapture`.
#[test]
#[ignore]
fn dbg_walk_trace() {
    let name = std::env::var("DBG_ROBOT").unwrap_or_else(|_| "g1".into());
    let vx: f64 = std::env::var("DBG_VX").ok().and_then(|s| s.parse().ok()).unwrap_or(0.3);
    let secs: f64 = std::env::var("DBG_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(4.0);
    // Then turn on the spot at `DBG_WZ` for `DBG_TURN_SECS`, then stand for `DBG_STOP_SECS`.
    let env = |k: &str| -> f64 { std::env::var(k).ok().and_then(|s| s.parse().ok()).unwrap_or(0.0) };
    let (wz, turn_secs, stop_secs) = (env("DBG_WZ"), env("DBG_TURN_SECS"), env("DBG_STOP_SECS"));
    let (mut w, mut c) = settled(&name);
    c.set_base_command(vx, 0.0, 0.0);
    // `DBG_PUSH` [N·s]: a sideways impulse at the start, as `push_trial` gives it (after 1.5 s more standing).
    let push = env("DBG_PUSH");
    if push != 0.0 {
        step_controlled(&mut w, std::slice::from_mut(&mut c), 1.5).unwrap();
        let (_, mut v) = w.owner_state(&name).unwrap();
        v[1] += push / c.mass;
        w.set_owner_velocity(&name, &v).unwrap();
    }
    let mut last_td = None;
    let n = ((secs + turn_secs + stop_secs) / 0.02).round() as usize;
    for k in 0..n {
        let now = 0.02 * k as f64;
        if turn_secs > 0.0 && (now - secs).abs() < 0.01 {
            println!("      --- command: turn {wz} rad/s");
            c.set_base_command(0.0, 0.0, wz);
        }
        if stop_secs > 0.0 && (now - secs - turn_secs).abs() < 0.01 {
            println!("      --- command: stop");
            c.set_base_command(0.0, 0.0, 0.0);
        }
        step_controlled(&mut w, std::slice::from_mut(&mut c), 0.02).unwrap();
        let t = &c.telemetry;
        let (q, _) = w.owner_state(&name).unwrap();
        let (qw, qx, qy, qz) = (q[3], q[4], q[5], q[6]);
        let roll = (2.0 * (qw * qx + qy * qz)).atan2(1.0 - 2.0 * (qx * qx + qy * qy));
        let pitch = (2.0 * (qw * qy - qz * qx)).clamp(-1.0, 1.0).asin();
        let yaw = (2.0 * (qw * qz + qx * qy)).atan2(1.0 - 2.0 * (qy * qy + qz * qz));
        if t.touchdown.map(|d| (d.0, d.1)) != last_td {
            if let Some((ph, foot, at, aim, by_force)) = t.touchdown {
                println!(
                    "      touchdown foot {foot} at phase {ph:.3} s ({}): landed [{:.3} {:.3} {:.3}], aimed [{:.3} {:.3}], miss {:.1} mm",
                    if by_force { "floor carried it" } else { "swing timed out" }, at[0], at[1], at[2], aim[0], aim[1],
                    ((at[0] - aim[0]).powi(2) + (at[1] - aim[1]).powi(2)).sqrt() * 1e3
                );
            }
            last_td = t.touchdown.map(|d| (d.0, d.1));
        }
        let feet: Vec<String> = (0..t.feet_pos.len())
            .map(|i| {
                format!("[{:.3} {:.3} {:.3} {:4.0}N {}]", t.feet_pos[i][0], t.feet_pos[i][1], t.feet_pos[i][2],
                    t.foot_fz.get(i).copied().unwrap_or(0.0), t.contact_points.get(i).copied().unwrap_or(0))
            })
            .collect();
        println!(
            "{:5.2} ph {:5.2} sw {:2} z {:.3} r {:5.1} p {:5.1} y {:5.1} com [{:6.3} {:6.3}] v [{:6.3} {:6.3}] dcm err [{:6.3} {:6.3}] vrp [{:6.3} {:6.3}]->[{:6.3} {:6.3}] feet {} {} f{}",
            0.02 * (k + 1) as f64, t.step_t, t.swing, q[2], roll.to_degrees(), pitch.to_degrees(), yaw.to_degrees(),
            t.com[0], t.com[1], t.com_vel[0], t.com_vel[1], t.dcm[0] - t.dcm_ref[0], t.dcm[1] - t.dcm_ref[1],
            t.vrp_raw[0], t.vrp_raw[1], t.vrp[0], t.vrp[1], feet.join(" "), t.qp_status, t.qp_failures
        );
        if !t.plan.is_empty() {
            println!(
                "      aim {}",
                t.plan.iter().map(|a| format!("[{:.3} {:.3}]", a[0], a[1])).collect::<Vec<_>>().join(" ")
            );
        }
        if roll.abs() > 0.6 || pitch.abs() > 0.6 {
            break;
        }
    }
}

/// Diagnostic: the joints whose acceleration in the world departs most from the QP's plan, each control period.
#[test]
#[ignore]
fn dbg_qdd_mismatch() {
    let name = std::env::var("DBG_ROBOT").unwrap_or_else(|_| "g1".into());
    let mut w = world();
    add_robot(&mut w, &name, &name, 0.0, 0.0);
    let mut c = Controller::new(&mut w, &name).unwrap();
    let names = w.joint_names(&name).unwrap();
    for k in 0..60 {
        let (_, v0) = w.owner_state(&name).unwrap();
        step_controlled(&mut w, std::slice::from_mut(&mut c), 0.004).unwrap();
        let (_, v1) = w.owner_state(&name).unwrap();
        let plan = &c.telemetry.qdd_plan;
        let mut d: Vec<(f64, usize)> = (0..v0.len()).map(|i| (((v1[i] - v0[i]) / 0.004 - plan[i]).abs(), i)).collect();
        d.sort_by(|a, b| b.0.total_cmp(&a.0));
        if k % 5 == 0 {
            let joint = |i: usize| -> String {
                if i < 6 { format!("base{i}") } else { names.iter().flatten().nth(i - 5).cloned().unwrap_or_default() }
            };
            println!("{:5.3} worst qdd error: {}", 0.004 * f64::from(k + 1),
                d.iter().take(5).map(|(e, i)| format!("{}={:.2} (plan {:.2})", joint(*i), e, plan[*i])).collect::<Vec<_>>().join(", "));
        }
    }
}

/// Diagnosis (ignored): the arm-dog trotting slowly forward with its arm at zero (held out level) or stowed over the
/// body (`STOW=1`, the figure's rest angles), the speed command in `VX` (default 0.08). Prints the centre of mass
/// velocity, the acceleration asked for, the QP's own and the planned and measured contact forces, averaged over 2-4 s.
#[test]
#[ignore]
fn dbg_quad_trot_arm_pose() {
    let mut w = world();
    add_robot(&mut w, "quad-arm", "quad-arm", 0.0, 0.0);
    if std::env::var("STOW").is_ok() {
        let names = w.owner_q_names("quad-arm").unwrap();
        let (mut q, _) = w.owner_state("quad-arm").unwrap();
        for (k, n) in names.iter().enumerate() {
            let a = match n.as_str() {
                "arm.shoulder.pitch" => 2.1,
                "arm.elbow.pitch" => -2.5,
                "arm.wrist.pitch" => 0.4,
                _ => continue,
            };
            q[7 + k] = a;
        }
        w.set_owner_configuration("quad-arm", &q).unwrap();
        w.place_on("quad-arm", 0.0, 0.001).unwrap();
    }
    let mut c = Controller::new(&mut w, "quad-arm").expect("controller");
    step_controlled(&mut w, std::slice::from_mut(&mut c), 0.5).unwrap();
    let vx: f64 = std::env::var("VX").ok().and_then(|s| s.parse().ok()).unwrap_or(0.08);
    c.set_base_command(vx, 0.0, 0.0);
    let mut sums = [0.0; 6];
    let mut n = 0.0;
    let mut t = 0.0;
    // Floor force x on the feet planned in stance and on those swinging, and on every other link [N], 2-4 s means.
    let mut by = [0.0; 3];
    let mut at_limit: BTreeMap<usize, usize> = BTreeMap::new();
    // Planned CoM acceleration (J q̈ + J̇ v) against what followed (the change in CoM velocity over the period).
    let (mut planned, mut followed, mut jdot, mut v_prev) = (0.0, 0.0, 0.0, c.telemetry.com_vel[0]);
    let range = w.owner_links("quad-arm").unwrap();
    let foot_links: Vec<usize> = c.feet.iter().map(|f| range.start + f.link).collect();
    while t < 4.0 - 1e-9 {
        step_controlled(&mut w, std::slice::from_mut(&mut c), CONTROL_DT).unwrap();
        t += CONTROL_DT;
        let forces = w.link_contact_forces().unwrap();
        let tl = &c.telemetry;
        if t > 2.0 {
            planned += tl.com_acc_qp[0] + tl.com_jdot_v[0];
            jdot += tl.com_jdot_v[0];
            followed += (tl.com_vel[0] - v_prev) / CONTROL_DT;
            for &d in &tl.tau_at_limit {
                *at_limit.entry(d).or_default() += 1;
            }
            for (li, f) in forces.iter().enumerate().take(range.end).skip(range.start) {
                match foot_links.iter().position(|&l| l == li) {
                    Some(j) if tl.stance.get(j).copied().unwrap_or(true) => by[0] += f[0],
                    Some(_) => by[1] += f[0],
                    None => by[2] += f[0],
                }
            }
            for (k, v) in [tl.com_vel[0], tl.com_acc_des[0], tl.com_acc_qp[0], tl.force_plan[0], tl.force_world[0], tl.com[0] - tl.feet_pos.iter().map(|p| p[0]).sum::<f64>() / 4.0].into_iter().enumerate() {
                sums[k] += v;
            }
            n += 1.0;
        }
        v_prev = tl.com_vel[0];
        if (t / 0.1).fract() < CONTROL_DT / 0.1 && std::env::var("TRACE").is_ok() {
            println!("t {t:.2} vx {:.3} acc des {:.2} qp {:.2} force plan {:.1} world {:.1} stance {:?}", tl.com_vel[0],
                tl.com_acc_des[0], tl.com_acc_qp[0], tl.force_plan[0], tl.force_world[0], tl.stance);
        }
    }
    let m: Vec<f64> = sums.iter().map(|s| s / n).collect();
    println!("  floor force x: stance feet {:.2} N, swinging feet {:.2} N, other links {:.2} N", by[0] / n, by[1] / n, by[2] / n);
    println!("  CoM acceleration x: planned (J q̈ + J̇ v) {:.3}, of which J̇ v {:.3}; followed {:.3} m/s²", planned / n, jdot / n,
        followed / n);
    let names = w.owner_q_names("quad-arm").unwrap();
    let sat: Vec<String> = at_limit.iter().map(|(&d, &k)| format!("{} {:.0} %", names.get(d.wrapping_sub(6)).cloned().unwrap_or(format!("dof {d}")), 100.0 * k as f64 / n)).collect();
    println!("  torque at its limit, share of periods: {sat:?}");
    println!("{} vx {vx}: mean 2-4 s: CoM vx {:.3}, acc asked {:.3}, QP acc {:.3}, contact force x planned {:.2} N, measured {:.2} N, CoM ahead of feet middle {:.1} mm",
        if std::env::var("STOW").is_ok() { "stowed" } else { "zero" }, m[0], m[1], m[2], m[3], m[4], m[5] * 1e3);
}

/// The meal closes a hand on a bar it reached with the arm while the body stood still: a pelvis still moving after the arm
/// has stopped carries the closing fingers into whatever is beside the bar. A standing humanoid reaches forward over a
/// second, as the meal's arm does, then holds; its pelvis must stay over the feet where it stood, and be still once the
/// arm is.
#[test]
fn a_standing_humanoid_holds_its_pelvis_still_while_reaching() {
    for (name, joints, reach) in [
        ("g1", ["left_shoulder_pitch_joint", "left_elbow_joint", "left_shoulder_yaw_joint"], [-1.3, 0.2, 0.5]),
        // Optimus's is the meal's reach to the cold shelf's tray bar (its figure's angles are its URDF's).
        ("optimus", ["left.shoulder.pitch", "left.elbow", "left.shoulder.yaw"], [1.17, 0.03, 0.87]),
    ] {
        let (mut w, mut c) = settled(name);
        step_controlled(&mut w, std::slice::from_mut(&mut c), 1.0).unwrap();
        let rest = joint_angles(&mut w, name);
        let (p0, _, _) = base(&mut w, name);
        let from: Vec<f64> = joints.iter().map(|j| rest[*j]).collect();
        let (mut max_off, mut max_dz, mut t) = (0.0f64, 0.0f64, 0.0f64);
        // A smooth one-second reach, as the meal's servo slews a work grip.
        while t < 1.0 - 1e-9 {
            t += 0.02;
            let s: f64 = t.min(1.0);
            let s = s * s * (3.0 - 2.0 * s);
            let q: Vec<f64> = from.iter().zip(reach).map(|(a, b)| a + s * (b - a)).collect();
            c.set_joint_posture(&joints, &q).expect("posture");
            step_controlled(&mut w, std::slice::from_mut(&mut c), 0.02).unwrap();
            let (p, _, _) = base(&mut w, name);
            max_off = max_off.max(((p[0] - p0[0]).powi(2) + (p[1] - p0[1]).powi(2)).sqrt());
            max_dz = max_dz.max((p[2] - p0[2]).abs());
        }
        // The arm is still from here: the 0.6 s a hand takes to close, then a second more.
        let (p_stop, _, _) = base(&mut w, name);
        if std::env::var("TRACE_PELVIS").is_ok() {
            for k in 0..20 {
                step_controlled(&mut w, std::slice::from_mut(&mut c), 0.05).unwrap();
                let (p, _, _) = base(&mut w, name);
                let com = c.telemetry.com;
                let mid = c.telemetry.feet_pos.iter().fold([0.0; 2], |a, f| [a[0] + f[0] / 2.0, a[1] + f[1] / 2.0]);
                println!("  {name} +{:.2} s pelvis {:+.1} {:+.1} mm, com-mid {:+.1} {:+.1} mm, feet mid {:+.2} {:+.2} mm, dcm-ref {:+.1} {:+.1} mm",
                    0.05 * (k + 1) as f64, (p[0] - p0[0]) * 1e3, (p[1] - p0[1]) * 1e3, (com[0] - mid[0]) * 1e3,
                    (com[1] - mid[1]) * 1e3, mid[0] * 1e3, mid[1] * 1e3,
                    (c.telemetry.dcm[0] - c.telemetry.dcm_ref[0]) * 1e3, (c.telemetry.dcm[1] - c.telemetry.dcm_ref[1]) * 1e3);
                let names = w.owner_q_names(name).unwrap();
                let lim: Vec<String> = c.telemetry.tau_at_limit.iter().map(|&d| names.get(d.wrapping_sub(6)).cloned().unwrap_or(format!("dof {d}"))).collect();
                println!("     com acc asked {:+.3} {:+.3}, qp {:+.3} {:+.3}; at torque limit {lim:?}", c.telemetry.com_acc_des[0],
                    c.telemetry.com_acc_des[1], c.telemetry.com_acc_qp[0], c.telemetry.com_acc_qp[1]);
            }
        }
        step_controlled(&mut w, std::slice::from_mut(&mut c), 0.6).unwrap();
        let (p_closed, _, _) = base(&mut w, name);
        step_controlled(&mut w, std::slice::from_mut(&mut c), 1.0).unwrap();
        let (p_end, _, tilt) = base(&mut w, name);
        let d = |a: [f64; 3], b: [f64; 3]| ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt();
        let closing = d(p_closed, p_stop);
        let sank = p0[2] - p_end[2];
        println!("{name} reaching: pelvis height moved up to {:.1} mm, {:.1} mm lower at the end", max_dz * 1e3, sank * 1e3);
        println!("{name} reaching: pelvis moved up to {:.1} mm while the arm moved, {:.1} mm while the hand would close, \
            {:.1} mm from where it stood at the end; tilt {:.2}°, steps {}, QP failures {}",
            max_off * 1e3, closing * 1e3, d(p_end, p0) * 1e3, tilt.to_degrees(), c.telemetry.steps_taken, c.telemetry.qp_failures);
        golden(&mut w, &format!("{name} reaches with its pelvis held"));
        assert!(upright(&mut w, name, p0[2]), "{name} fell reaching");
        assert_eq!(c.telemetry.steps_taken, 0, "{name} stepped to balance its reach");
        // Before the pelvis was held: 5.6 mm (G1) and 6.5 mm (Optimus) after the arm stopped, 7-10 mm while it moved.
        // It holds where it rests over its feet, which a standing robot sways about by a few millimetres.
        assert!(closing < 0.0005, "{name}: pelvis moved {:.1} mm after the arm stopped", closing * 1e3);
        assert!(max_off < 0.004, "{name}: pelvis moved {:.1} mm while reaching", max_off * 1e3);
        assert!(d(p_end, p0) < 0.004, "{name}: pelvis settled {:.1} mm from where it stood", d(p_end, p0) * 1e3);
        // Its height held too: left to the centre of mass, the body sank 16-17 mm under the raised arm.
        assert!(max_dz < 0.003, "{name}: pelvis height moved {:.1} mm", max_dz * 1e3);
        assert_eq!(c.telemetry.qp_failures, 0);
    }
}

/// The arm-dog reaches for the stock base on a shelf as the meal's arm does (one smooth second to the meal's angles), then
/// holds: its body must stay where it stands, in height too, and it must not step. Holding its centre of mass instead, it
/// bobbed 4 cm and slid 2 cm against the arm, and a fast swing read as drift set it trotting at its dock.
#[test]
fn the_arm_dog_holds_its_body_still_while_its_arm_works() {
    let name = "quad-arm";
    let joints = ["arm.shoulder.yaw", "arm.shoulder.pitch", "arm.elbow.pitch", "arm.wrist.pitch"];
    let reach = [-0.10, 0.85, -1.19, 0.37];
    let (mut w, mut c) = settled(name);
    step_controlled(&mut w, std::slice::from_mut(&mut c), 1.0).unwrap();
    let rest = joint_angles(&mut w, name);
    let (p0, _, _) = base(&mut w, name);
    let from: Vec<f64> = joints.iter().map(|j| rest[*j]).collect();
    let steps0 = c.telemetry.steps_taken;
    let d3 = |a: [f64; 3], b: [f64; 3]| ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
    let (mut max_off, mut t) = (0.0f64, 0.0f64);
    while t < 1.0 - 1e-9 {
        t += 0.02;
        let s: f64 = t.min(1.0);
        let s = s * s * (3.0 - 2.0 * s);
        let q: Vec<f64> = from.iter().zip(reach).map(|(a, b)| a + s * (b - a)).collect();
        c.set_joint_posture(&joints, &q).expect("posture");
        step_controlled(&mut w, std::slice::from_mut(&mut c), 0.02).unwrap();
        max_off = max_off.max(d3(base(&mut w, name).0, p0));
        if std::env::var("TRACE_PELVIS").is_ok() && (t * 50.0).round() as i64 % 5 == 0 {
            let p = base(&mut w, name).0;
            let names = w.owner_q_names(name).unwrap();
            let lim: Vec<String> = c.telemetry.tau_at_limit.iter().map(|&d| names.get(d.wrapping_sub(6)).cloned().unwrap_or(format!("dof {d}"))).collect();
            println!("  {name} {t:.2} s body {:+.1} {:+.1} {:+.1} mm, com acc asked {:+.2} {:+.2} {:+.2} qp {:+.2} {:+.2} {:+.2}, limits {lim:?}",
                (p[0] - p0[0]) * 1e3, (p[1] - p0[1]) * 1e3, (p[2] - p0[2]) * 1e3, c.telemetry.com_acc_des[0], c.telemetry.com_acc_des[1],
                c.telemetry.com_acc_des[2], c.telemetry.com_acc_qp[0], c.telemetry.com_acc_qp[1], c.telemetry.com_acc_qp[2]);
        }
    }
    let (p_stop, _, _) = base(&mut w, name);
    step_controlled(&mut w, std::slice::from_mut(&mut c), 0.6).unwrap();
    let (p_closed, _, _) = base(&mut w, name);
    step_controlled(&mut w, std::slice::from_mut(&mut c), 1.0).unwrap();
    let (p_end, _, tilt) = base(&mut w, name);
    let held = joint_angles(&mut w, name);
    println!("{name} reaching: body moved up to {:.1} mm while the arm moved, {:.1} mm while the jaw would close, {:.1} mm \
        from where it stood at the end; tilt {:.2}°, steps {}, QP failures {}", max_off * 1e3, d3(p_closed, p_stop) * 1e3,
        d3(p_end, p0) * 1e3, tilt.to_degrees(), c.telemetry.steps_taken - steps0, c.telemetry.qp_failures);
    for (j, t) in joints.iter().zip(reach) {
        assert!((held[*j] - t).abs() < 0.03, "{name} {j} reached {:.3} rad, target {t}", held[*j]);
    }
    golden(&mut w, &format!("{name} holds its body while its arm works"));
    assert!(upright(&mut w, name, p0[2]), "{name} fell reaching");
    assert_eq!(c.telemetry.steps_taken, steps0, "{name} stepped while its arm worked");
    // Held only as firmly as the arm's own tracking, its body sank 1 cm under the arm while the shoulder was at its torque
    // limit (dropping the body eased the shoulder); held first, the arm lags instead, as a real one would.
    assert!(d3(p_closed, p_stop) < 0.0015, "{name}: body moved {:.1} mm after the arm stopped", d3(p_closed, p_stop) * 1e3);
    assert!(max_off < 0.005, "{name}: body moved {:.1} mm while reaching", max_off * 1e3);
    assert_eq!(c.telemetry.qp_failures, 0);
}

/// The arm-dog carries the stock base (0.6 kg) out of the pantry in its folded arm, backing out and then turning away at
/// its full turning rate while creeping forward, as the meal shift has it do: it must stay on its feet.
#[test]
fn the_arm_dog_turns_away_carrying_the_stock_base() {
    let name = "quad-arm";
    let (mut w, mut c) = settled(name);
    let (p0, _, _) = base(&mut w, name);
    // The pot held in the folded arm over the body, as the meal carries it; backed out of the pantry, then turned away.
    c.set_joint_posture(&["arm.shoulder.yaw", "arm.shoulder.pitch", "arm.elbow.pitch", "arm.wrist.pitch"], &[-0.015, 2.09, -2.08, -0.004])
        .expect("posture");
    hold(&mut w, &mut c, 0, 0.6);
    step_controlled(&mut w, std::slice::from_mut(&mut c), 1.5).unwrap();
    let mut worst_tilt = 0.0f64;
    let mut t = 0.0;
    while t < 8.0 {
        if t < 2.0 { c.set_base_command(-0.13, 0.0, 0.0) } else { c.set_base_command(0.075, 0.0, -0.5) }
        step_controlled(&mut w, std::slice::from_mut(&mut c), 0.1).unwrap();
        t += 0.1;
        let (p, _, tilt) = base(&mut w, name);
        worst_tilt = worst_tilt.max(tilt);
        if std::env::var("TRACE_CARRY").is_ok() {
            println!("  {t:.1} s base {:+.3} {:+.3} {:.3} tilt {:.1}°", p[0], p[1], p[2], tilt.to_degrees());
        }
        assert!(upright(&mut w, name, p0[2]), "{name} fell backing out and turning away with the load at {t:.1} s");
    }
    println!("{name} backing out and turning away with 0.6 kg: worst tilt {:.1}°, steps {}, QP failures {}", worst_tilt.to_degrees(),
        c.telemetry.steps_taken, c.telemetry.qp_failures);
    golden(&mut w, "arm-dog turns away with the stock base");
    assert!(worst_tilt < 0.2, "{name} tilted {:.1}°", worst_tilt.to_degrees());
}

/// The meal takes the arm-dog's place to stand away and sets it trotting off whenever its next task comes, which may be
/// in the middle of a crawl step, a foot in the air: carrying the stock base, it must stay on its feet whenever that is.
#[test]
fn the_arm_dog_trots_off_from_any_moment_of_a_crawl() {
    let name = "quad-arm";
    let mut worst = (0.0f64, 0.0f64);
    for k in 0..24 {
        let cut = 0.3 + 0.15 * f64::from(k);
        let (mut w, mut c) = settled(name);
        c.set_joint_posture(&["arm.shoulder.yaw", "arm.shoulder.pitch", "arm.elbow.pitch", "arm.wrist.pitch"], &[-0.015, 2.09, -2.08, -0.004])
            .expect("posture");
        hold(&mut w, &mut c, 0, 0.6);
        step_controlled(&mut w, std::slice::from_mut(&mut c), 1.0).unwrap();
        let (p0, yaw0, _) = base(&mut w, name);
        let st0 = c.telemetry.station;
        // 30 cm back: the farthest the fleet hands it a place to crawl onto (lie_fleet's QUAD_STANCE_REACH_M).
        let back = [-yaw0.cos() * 0.3, -yaw0.sin() * 0.3];
        c.set_stance_target(Some([st0[0] + back[0], st0[1] + back[1], yaw0]));
        step_controlled(&mut w, std::slice::from_mut(&mut c), cut).unwrap();
        c.set_stance_target(None);
        let mut t = 0.0;
        while t < 4.0 {
            c.set_base_command(0.06, 0.0, -0.5);
            step_controlled(&mut w, std::slice::from_mut(&mut c), 0.05).unwrap();
            t += 0.05;
            let (_, _, tilt) = base(&mut w, name);
            if tilt > worst.0 {
                worst = (tilt, cut);
            }
            if std::env::var("TRACE_CUT").is_ok_and(|v| v.parse::<i32>().ok() == Some(k)) {
                trace(&mut w, &c, t);
            }
            assert!(upright(&mut w, name, p0[2]), "{name} fell trotting off a crawl cut at {cut:.2} s, {t:.2} s later");
        }
    }
    println!("{name} trotting off a crawl: worst tilt {:.1}° (cut at {:.2} s)", worst.0.to_degrees(), worst.1);
    assert!(worst.0 < 0.25, "{name} tilted {:.1}°", worst.0.to_degrees());
}

/// The meal ends the arm-dog's walk by giving it a place to stand, which may come at any moment of its trot, a diagonal
/// pair in the air: that pair must land before the crawl onto the place begins. Counted as planted up to 61 mm off the
/// floor, the pair held nothing up; in the meal shift (2026-12-12, seed 108) the body dropped 12 cm, one foot came down
/// 30 cm outside its own place with its leg stretched straight, and when that foot was lifted at last the robot sprang off
/// the floor and fell. Here it walks and turns as the meal's last leg to a dock does.
#[test]
fn the_arm_dog_crawls_onto_a_place_given_at_any_moment_of_its_trot() {
    let name = "quad-arm";
    let (mut hover, mut drop, mut knee) = ((0.0f64, 0.0f64), (0.0f64, 0.0f64), (-9.0f64, 0.0f64));
    let mut fell = Vec::new();
    for k in 0..24 {
        let cut = 1.5 + 0.025 * f64::from(k);
        let (mut w, mut c) = settled(name);
        let (p0, _, _) = base(&mut w, name);
        let sole = c.telemetry.feet_pos.iter().map(|p| p[2]).fold(f64::MAX, f64::min);
        c.set_base_command(0.14, -0.1, 0.45);
        step_controlled(&mut w, std::slice::from_mut(&mut c), cut).unwrap();
        let (_, yaw, _) = base(&mut w, name);
        let st = c.telemetry.station;
        let (s, co) = yaw.sin_cos();
        // 20 cm off, ahead and to the right, 15° round: the meal's, in seed 108.
        c.set_base_command(0.0, 0.0, 0.0);
        c.set_stance_target(Some([st[0] + 0.164 * co + 0.121 * s, st[1] + 0.164 * s - 0.121 * co, yaw + 0.27]));
        let mut up = true;
        for n in 0..1750 {
            step_controlled(&mut w, std::slice::from_mut(&mut c), 0.004).unwrap();
            let tl = &c.telemetry;
            for (i, p) in tl.feet_pos.iter().enumerate() {
                if tl.stance.get(i).copied().unwrap_or(false) && p[2] - sole > hover.0 {
                    hover = (p[2] - sole, cut);
                }
            }
            if n % 25 == 24 {
                let (p, _, tilt) = base(&mut w, name);
                if p0[2] - p[2] > drop.0 {
                    drop = (p0[2] - p[2], cut);
                }
                for (joint, q) in joint_angles(&mut w, name) {
                    if joint.ends_with("shank") && q > knee.0 {
                        knee = (q, cut);
                    }
                }
                if up && !upright(&mut w, name, p0[2]) {
                    up = false;
                    fell.push(format!("cut at {cut:.3} s: {:.2} s later, tilt {:.0}°", 0.004 * f64::from(n + 1), tilt.to_degrees()));
                }
            }
        }
    }
    println!("{name} given a place mid-trot, 24 moments: a planted foot up to {:.0} mm off the floor (cut {:.3} s), body down {:.0} mm \
        (cut {:.3} s), straightest knee {:.2} rad (cut {:.3} s), fell {}: {fell:?}",
        hover.0 * 1e3, hover.1, drop.0 * 1e3, drop.1, knee.0, knee.1, fell.len());
    assert!(fell.is_empty(), "{name} fell crawling onto its place: {fell:?}");
    assert!(hover.0 < 0.015, "{name} stood on a foot {:.0} mm off the floor (cut at {:.3} s)", hover.0 * 1e3, hover.1);
    assert!(knee.0 < -0.2, "{name} stretched a leg straight, knee at {:.2} rad (cut at {:.3} s)", knee.0, knee.1);
}

/// Walking, a foot is counted as planted only once it is down. The swing's height still pushed up after its time was up, so
/// every trot step of the arm-dog timed out with two feet 6 cm in the air, counted as planted there, and they slammed down.
#[test]
fn a_walking_robot_stands_only_on_feet_that_are_down() {
    let mut bad = Vec::new();
    for name in ["g1", "optimus", "quad-arm"] {
        for cmd in [[0.3, 0.0, 0.0], [-0.2, 0.0, 0.0], [0.14, -0.1, 0.45]] {
            let (mut w, mut c) = settled(name);
            let (p0, _, _) = base(&mut w, name);
            let sole = c.telemetry.feet_pos.iter().map(|p| p[2]).fold(f64::MAX, f64::min);
            c.set_base_command(cmd[0], cmd[1], cmd[2]);
            let (mut hover, mut slam) = (0.0f64, 0.0f64);
            for _ in 0..1250 {
                step_controlled(&mut w, std::slice::from_mut(&mut c), 0.004).unwrap();
                let tl = &c.telemetry;
                for (i, p) in tl.feet_pos.iter().enumerate() {
                    if tl.stance.get(i).copied().unwrap_or(false) {
                        hover = hover.max(p[2] - sole);
                    }
                    slam = slam.max(tl.foot_fz[i]);
                }
            }
            println!("{name} walking {cmd:?}: a planted foot up to {:.0} mm off the floor, hardest footfall {:.2} of its weight, \
                steps {}, QP failures {}", hover * 1e3, slam / (c.mass * G), c.telemetry.steps_taken, c.telemetry.qp_failures);
            if !upright(&mut w, name, p0[2]) {
                bad.push(format!("{name} fell walking {cmd:?}"));
            } else if hover >= 0.02 {
                bad.push(format!("{name} stood on a foot {:.0} mm off the floor, walking {cmd:?}", hover * 1e3));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// Told to stop, the arm-dog stands within 3 s, from any walk and part of a step, and stays standing. On the spot its trot
/// sways faster than the 0.05 m/s it once had to slow to, and it trotted on and on, drifting half a metre.
#[test]
fn the_arm_dog_stands_soon_after_a_walk() {
    let name = "quad-arm";
    let (mut worst, mut far) = (0.0f64, 0.0f64);
    for cmd in [[0.3, 0.0, 0.0], [-0.2, 0.0, 0.0], [0.14, -0.1, 0.45], [0.1, 0.0, 0.0], [0.0, 0.1, 0.0], [0.0, 0.0, 0.6],
        [0.3, 0.0, -0.4], [0.2, -0.1, 0.0]]
    {
        for k in 0..4 {
            let (mut w, mut c) = settled(name);
            let (p0, _, _) = base(&mut w, name);
            c.set_base_command(cmd[0], cmd[1], cmd[2]);
            step_controlled(&mut w, std::slice::from_mut(&mut c), 3.0 + 0.14 * f64::from(k)).unwrap();
            c.set_base_command(0.0, 0.0, 0.0);
            let (a, _, _) = base(&mut w, name);
            let mut t = 0.0;
            while t < 3.0 && !(c.is_standing() && t > 0.5) {
                step_controlled(&mut w, std::slice::from_mut(&mut c), 0.02).unwrap();
                t += 0.02;
            }
            let (b, _, _) = base(&mut w, name);
            assert!(c.is_standing(), "{name} still trotting {t:.2} s after walking {cmd:?}");
            step_controlled(&mut w, std::slice::from_mut(&mut c), 1.0).unwrap();
            assert!(c.is_standing() && upright(&mut w, name, p0[2]), "{name} did not stay standing after walking {cmd:?}");
            worst = worst.max(t);
            far = far.max((b[0] - a[0]).hypot(b[1] - a[1]));
        }
    }
    println!("{name} told to stop after 32 walks: standing within {worst:.2} s, {far:.2} m on at most");
}

/// Carrying the stock base in its folded arm, the arm-dog is driven anywhere in its envelope, all of it at once (the
/// meal asked 0.4 m/s ahead, 0.25 aside and 0.93 rad/s together, saturated to its envelope), and stopped and
/// started again as the meal's contact gate refuses and accepts its steps: it must stay on its feet throughout.
#[test]
fn the_arm_dog_carries_the_stock_base_through_its_whole_envelope() {
    let name = "quad-arm";
    let mut worst = (0.0f64, [0.0; 3]);
    for &(vx, vy, wz) in &[(0.4, 0.25, 0.93), (0.4, -0.25, -0.93), (0.4, 0.25, -0.93), (-0.2, 0.25, 0.93), (0.3, 0.1, 0.0), (0.0, 0.25, 0.93)] {
        let (mut w, mut c) = settled(name);
        c.set_joint_posture(&["arm.shoulder.yaw", "arm.shoulder.pitch", "arm.elbow.pitch", "arm.wrist.pitch"], &[-0.024, 1.988, -1.85, -0.138])
            .expect("posture");
        hold(&mut w, &mut c, 0, 0.6);
        step_controlled(&mut w, std::slice::from_mut(&mut c), 1.0).unwrap();
        let (p0, _, _) = base(&mut w, name);
        let mut t = 0.0_f64;
        while t < 6.0 {
            // Refused for a third of a second in every second, as the gate does.
            let go = (t % 1.0) < 0.67;
            if go { c.set_base_command(vx, vy, wz) } else { c.set_base_command(0.0, 0.0, 0.0) }
            step_controlled(&mut w, std::slice::from_mut(&mut c), 0.05).unwrap();
            t += 0.05;
            let (_, _, tilt) = base(&mut w, name);
            if tilt > worst.0 {
                worst = (tilt, [vx, vy, wz]);
            }
            if std::env::var("TRACE_ENVELOPE").is_ok() && (t * 20.0).round() as i64 % 5 == 0 {
                trace(&mut w, &c, t);
            }
            assert!(upright(&mut w, name, p0[2]), "{name} fell carrying the stock base at ({vx}, {vy}, {wz}), {t:.2} s in");
        }
    }
    println!("{name} carrying the stock base through its envelope: worst tilt {:.1}° at {:?}", worst.0.to_degrees(), worst.1);
    assert!(worst.0 < 0.2, "{name} tilted {:.1}°", worst.0.to_degrees());
}

/// As the meal drives it carrying the stock base: commands anywhere in the envelope changing every few tenths of a
/// second, the gate refusing and accepting them as often, and the folded arm re-posed between the carry poses the meal
/// uses as it goes (a fixed sequence, the same every run).
#[test]
fn the_arm_dog_carries_the_stock_base_as_the_meal_drives_it() {
    let name = "quad-arm";
    let poses = [[-0.024, 1.988, -1.85, -0.138], [0.041, 2.173, -2.033, -0.14], [0.008, 2.067, -1.889, -0.178], [-0.033, 2.023, -1.769, -0.254]];
    let mut worst = (0.0f64, 0usize, 0.0f64);
    let sequences: u64 = std::env::var("DRIVE_SEQUENCES").ok().and_then(|v| v.parse().ok()).unwrap_or(6);
    for seed in 0..sequences {
        let (mut w, mut c) = settled(name);
        let set_pose = |c: &mut Controller, k: usize| {
            c.set_joint_posture(&["arm.shoulder.yaw", "arm.shoulder.pitch", "arm.elbow.pitch", "arm.wrist.pitch"], &poses[k % 4]).expect("posture");
        };
        set_pose(&mut c, 0);
        hold(&mut w, &mut c, 0, 0.6);
        step_controlled(&mut w, std::slice::from_mut(&mut c), 1.0).unwrap();
        let (p0, _, _) = base(&mut w, name);
        let mut rng = 0x9e37_79b9_7f4a_7c15_u64 ^ (seed.wrapping_mul(0x2545_f491_4f6c_dd1d));
        let mut next = move || {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            (rng >> 11) as f64 / (1u64 << 53) as f64
        };
        let mut t = 0.0_f64;
        let mut cmd = [0.0; 3];
        let mut go = true;
        while t < 10.0 {
            let tick = (t / 0.05).round() as u64;
            if tick % 6 == 0 {
                cmd = [0.4 * next() - 0.1, 0.5 * next() - 0.25, 1.86 * next() - 0.93];
            }
            if tick % 4 == 0 {
                go = next() < 0.6;
            }
            if tick % 14 == 0 {
                set_pose(&mut c, (next() * 4.0) as usize);
            }
            if go { c.set_base_command(cmd[0], cmd[1], cmd[2]) } else { c.set_base_command(0.0, 0.0, 0.0) }
            step_controlled(&mut w, std::slice::from_mut(&mut c), 0.05).unwrap();
            t += 0.05;
            let (_, _, tilt) = base(&mut w, name);
            if tilt > worst.0 {
                worst = (tilt, seed as usize, t);
            }
            if std::env::var("TRACE_DRIVE").is_ok_and(|v| v.parse::<u64>().ok() == Some(seed)) && tick % 3 == 0 {
                trace(&mut w, &c, t);
            }
            assert!(upright(&mut w, name, p0[2]), "{name} fell carrying the stock base as driven (sequence {seed}), {t:.2} s in");
        }
    }
    println!("{name} carrying the stock base as the meal drives it: worst tilt {:.1}° (sequence {} at {:.2} s)", worst.0.to_degrees(), worst.1, worst.2);
    assert!(worst.0 < 0.25, "{name} tilted {:.1}°", worst.0.to_degrees());
}

/// Probe (ignored, open): empty-handed after the stock base, the meal lowers the arm-dog's arm along its back on the way
/// to its next pickup (shoulder 1.29 to -0.12 rad, elbow folded down at -1.36), the trot under it ahead at 0.2-0.3 m/s
/// with small corrections. The trot does not carry it reliably: the arm's 8 kg 10 cm back and low on the body, it runs
/// away sideways or slides to a stop and tips. Measured (2026-12-10): sequences 0-3 hold (worst tilt 3.6°, the body up
/// 21 mm), sequence 4 falls 3.8 s in (`LOWERED_SEQUENCES=16`). Feet kept under the hips (they brake every step), the base
/// held at its height, and the elbow's touches of the body excluded each moved the fall and none removed it. The
/// kitchen's fleet keeps an empty arm stowed while it walks instead (`worldArmPosture` in web/src/kitchen/lie_fleet.ts,
/// and its test in kitchen_world_fleet.test.ts).
#[test]
#[ignore = "open: the trot cannot carry the arm lowered along its back; the fleet stows an empty arm while walking"]
fn probe_arm_dog_trots_with_its_empty_arm_lowered_along_its_back() {
    let sequences = std::env::var("LOWERED_SEQUENCES").ok().and_then(|v| v.parse().ok()).unwrap_or(4);
    lowered_arm_drive(&[0.2, 0.3], 0.05, 0.2, sequences);
}

/// Probe (ignored, open): the same with commands anywhere in the envelope (aside to 0.1 m/s, turning to 0.4 rad/s, ahead
/// from rest). Measured (2026-12-10): sequence 1 falls 4.25 s in.
#[test]
#[ignore = "open: the trot cannot carry the arm lowered along its back; the fleet stows an empty arm while walking"]
fn probe_arm_dog_lowered_arm_full_envelope() {
    lowered_arm_drive(&[0.0, 0.3], 0.1, 0.4, 4);
}

/// Trot under commands drawn every 0.3 s (ahead within `ahead`, aside to `side`, turning to `turn`) while the arm lowers
/// along the back over 8 s and stays there, for 12 s, `sequences` fixed sequences.
fn lowered_arm_drive(ahead: &[f64; 2], side: f64, turn: f64, sequences: u64) {
    let name = "quad-arm";
    let joints = ["arm.shoulder.yaw", "arm.shoulder.pitch", "arm.elbow.pitch", "arm.elbow.roll", "arm.wrist.pitch", "arm.wrist.roll"];
    let mut worst = (0.0f64, 0.0f64);
    for seed in 0..sequences {
        let (mut w, mut c) = settled(name);
        let (p0, _, _) = base(&mut w, name);
        let mut rng = 0x2545_f491_4f6c_dd1d_u64 ^ seed.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let mut next = move || {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            (rng >> 11) as f64 / (1u64 << 53) as f64
        };
        let mut t = 0.0_f64;
        let mut cmd = [0.0; 3];
        while t < 12.0 {
            let tick = (t / 0.05).round() as u64;
            // The arm comes down from carrying over the first 8 s, as the meal lowered it.
            let s = (t / 8.0).min(1.0);
            let q = [-0.008 - 0.103 * s, 1.289 - 1.41 * s, -1.402 + 0.041 * s, 0.028 * s, 0.113 - 0.212 * s, -0.006 * s];
            c.set_joint_posture(&joints, &q).expect("posture");
            if tick % 6 == 0 {
                cmd = [ahead[0] + (ahead[1] - ahead[0]) * next(), side * (2.0 * next() - 1.0), turn * (2.0 * next() - 1.0)];
            }
            c.set_base_command(cmd[0], cmd[1], cmd[2]);
            step_controlled(&mut w, std::slice::from_mut(&mut c), 0.05).unwrap();
            t += 0.05;
            let (p, _, tilt) = base(&mut w, name);
            worst.0 = worst.0.max(tilt);
            worst.1 = worst.1.max(p[2] - p0[2]);
            if std::env::var("TRACE_LOWERED").is_ok_and(|v| v.parse::<u64>().ok() == Some(seed)) && tick % 10 == 0 {
                trace(&mut w, &c, t);
            }
            assert!(upright(&mut w, name, p0[2]), "{name} fell trotting with its arm lowered (sequence {seed}), {t:.2} s in");
        }
    }
    println!("{name} trotting with its empty arm lowered (ahead {ahead:?}, aside {side}, turning {turn}): worst tilt {:.1}°, \
        body up to {:.1} mm above its standing height", worst.0.to_degrees(), worst.1 * 1e3);
    assert!(worst.0 < 0.25, "{name} tilted {:.1}°", worst.0.to_degrees());
    assert!(worst.1 < 0.03, "{name}'s body rose {:.1} mm", worst.1 * 1e3);
}

/// Optimus carries the produce tray (2.13 kg) out of the cooler in its left hand, pinched as the meal holds it, and the
/// meal walks it out sidestepping and turning both ways (on the phone: ahead 0.067 m/s, aside ±0.06, turning ±0.19 rad/s
/// and reversing within a second), its contact gate stopping and starting it: it must stay upright, its legs never
/// meeting (on the phone its left hip and knee met its right ones and it fell carrying the tray).
#[test]
fn optimus_carries_the_produce_tray_sidestepping_and_turning() {
    let sequences: u64 = std::env::var("CARRY_SEQUENCES").ok().and_then(|v| v.parse().ok()).unwrap_or(6);
    let draw = |next: &mut dyn FnMut() -> f64| [0.067, 0.06 * (2.0 * next() - 1.0), 0.25 * (2.0 * next() - 1.0)];
    tray_carry("sidestepping and turning", sequences, 4, &draw);
}

/// The same carry over the whole envelope the meal may command a walking robot in the world (`lie_fleet.ts`: ahead up to
/// 0.3 m/s, back to 0.066, aside ±0.14, turning ±0.5 rad/s), its gate stopping and starting it every tenth of a second
/// (as it does on the phone, its readings of the world a few ticks late). On the phone Optimus carried the tray out of
/// the cooler and fell turning on the spot with it; here, stopped mid-sidestep with its body still moving, it stood, its
/// DCM was driven out past its left foot (its pelvis held toward an earlier stand's place: that hold was kept through
/// walks), and its hips met under it (908 N).
#[test]
fn optimus_carries_the_produce_tray_over_the_whole_envelope() {
    let sequences: u64 = std::env::var("CARRY_SEQUENCES").ok().and_then(|v| v.parse().ok()).unwrap_or(10);
    let draw = |next: &mut dyn FnMut() -> f64| {
        let ahead = if next() < 0.5 { -0.066 + 0.132 * next() } else { 0.3 * next() };
        [ahead, 0.14 * (2.0 * next() - 1.0), 0.5 * (2.0 * next() - 1.0)]
    };
    tray_carry("over the whole envelope", sequences, 2, &draw);
}

/// Optimus holding the produce tray (2.13 kg) in its left hand in the cooler carry pose, driven for 10 s per sequence by
/// commands from `draw` (redrawn every 0.3 s), and paused 30 % of the time as the meal's contact gate pauses it (decided
/// every `gate_ticks` twentieths of a second).
fn tray_carry(what: &str, sequences: u64, gate_ticks: u64, draw: &dyn Fn(&mut dyn FnMut() -> f64) -> [f64; 3]) {
    let name = "optimus";
    let arm = ["waist.pitch", "left.shoulder.pitch", "left.shoulder.roll", "left.shoulder.yaw", "left.elbow", "left.forearm.roll",
        "left.wrist.pitch", "left.wrist.yaw"];
    let pose = [-0.050, 0.847, -0.070, -0.144, 0.695, 0.651, -0.691, 0.571];
    let mut worst = (0.0f64, 0usize);
    for seed in 0..sequences {
        let (mut w, mut c) = settled(name);
        c.set_joint_posture(&arm, &pose).expect("posture");
        hold(&mut w, &mut c, 0, 2.13);
        step_controlled(&mut w, std::slice::from_mut(&mut c), 1.5).unwrap();
        let (p0, _, _) = base(&mut w, name);
        let names = w.link_names().unwrap();
        let mut rng = 0x9e37_79b9_7f4a_7c15_u64 ^ seed.wrapping_mul(0x2545_f491_4f6c_dd1d);
        let mut next = move || {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            (rng >> 11) as f64 / (1u64 << 53) as f64
        };
        let (mut t, mut cmd, mut go) = (0.0_f64, [0.0; 3], true);
        while t < 10.0 {
            let tick = (t / 0.05).round() as u64;
            if tick.is_multiple_of(6) {
                cmd = draw(&mut next);
            }
            if tick.is_multiple_of(gate_ticks) {
                go = next() < 0.7;
            }
            if go { c.set_base_command(cmd[0], cmd[1], cmd[2]) } else { c.set_base_command(0.0, 0.0, 0.0) }
            step_controlled(&mut w, std::slice::from_mut(&mut c), 0.05).unwrap();
            t += 0.05;
            let (_, _, tilt) = base(&mut w, name);
            worst.0 = worst.0.max(tilt);
            for (a, b, n) in legs_meeting(&w, &names) {
                worst.1 += 1;
                println!("  sequence {seed} at {t:.2} s: {a} meets {b}, {n:.1} N");
            }
            assert!(upright(&mut w, name, p0[2]), "{name} fell carrying the tray (sequence {seed}), {t:.2} s in");
        }
        golden(&mut w, &format!("{name} carries the tray {what}, sequence {seed}"));
    }
    println!("{name} carrying the produce tray {what}: worst tilt {:.1}°, leg contacts {}", worst.0.to_degrees(), worst.1);
    assert!(worst.0 < 0.2, "{name} tilted {:.1}°", worst.0.to_degrees());
    assert_eq!(worst.1, 0, "{name}'s legs met");
}

/// Optimus with the produce tray in its left hand (the cooler carry pose, 2.13 kg, its weight on the hand in the world)
/// steps onto a place near it, as the meal's by the sink (10 cm ahead and 4.5 cm left) and others about it, and stands
/// there within the meal's 8 mm. In the world shift, once the tray came off the cooler shelf, Optimus docked at the sink,
/// its ankles then knees met, and it fell with the tray. Each docking step starts from a stand, and the pelvis's hold
/// while an arm works was kept from one stand to the next: every stand pulled the body back toward where the first had
/// been. Before that was fixed, one place here ended 32 mm off still stepping (and with the tray told to the controller
/// alone, not in the world, 144 mm); without the tray (`DOCK_NO_TRAY=1`) every place is reached within 0.5 mm.
#[test]
fn optimus_docks_with_the_produce_tray() {
    let name = "optimus";
    let arm = ["waist.pitch", "left.shoulder.pitch", "left.shoulder.roll", "left.shoulder.yaw", "left.elbow", "left.forearm.roll",
        "left.wrist.pitch", "left.wrist.yaw"];
    let pose = [-0.050, 0.847, -0.070, -0.144, 0.695, 0.651, -0.691, 0.571];
    let mut worst = (0.0f64, 0usize, 0.0f64);
    for &(ahead, left) in &[(0.10, 0.045), (0.10, -0.045), (-0.08, 0.045), (0.05, 0.08), (0.0, 0.10), (0.0, -0.10), (-0.05, -0.08)] {
        let (mut w, mut c) = settled(name);
        if std::env::var("DOCK_NO_TRAY").is_err() {
            c.set_joint_posture(&arm, &pose).expect("posture");
            hold(&mut w, &mut c, 0, 2.13);
        }
        step_controlled(&mut w, std::slice::from_mut(&mut c), 1.5).unwrap();
        let (p0, yaw0, _) = base(&mut w, name);
        let st0 = c.telemetry.station;
        let target = [st0[0] + ahead * yaw0.cos() - left * yaw0.sin(), st0[1] + ahead * yaw0.sin() + left * yaw0.cos(), yaw0];
        c.set_stance_target(Some(target));
        let names = w.link_names().unwrap();
        let mut t = 0.0_f64;
        while t < 6.0 {
            step_controlled(&mut w, std::slice::from_mut(&mut c), 0.05).unwrap();
            t += 0.05;
            let (_, _, tilt) = base(&mut w, name);
            worst.0 = worst.0.max(tilt);
            if std::env::var("TRACE_DOCK").is_ok_and(|v| v == format!("{ahead},{left}")) && (t * 20.0).round() as i64 % 4 == 0 {
                trace(&mut w, &c, t);
                let st = c.telemetry.station;
                println!("      station [{:.3} {:.3}] target [{:.3} {:.3}] dock_why {:?}", st[0], st[1], target[0], target[1], c.telemetry.dock_why);
            }
            for (a, b, n) in legs_meeting(&w, &names) {
                worst.1 += 1;
                println!("  ({ahead}, {left}) at {t:.2} s: {a} meets {b}, {n:.1} N");
            }
            assert!(upright(&mut w, name, p0[2]), "{name} fell docking with the tray to ({ahead}, {left}), {t:.2} s in");
        }
        let st = c.telemetry.station;
        let off = (st[0] - target[0]).hypot(st[1] - target[1]);
        worst.2 = worst.2.max(off);
        println!("{name} docking with the tray to ({ahead}, {left}): {:.1} mm off, standing {}, steps {}", off * 1e3, c.is_standing(),
            c.telemetry.steps_taken);
        golden(&mut w, &format!("{name} docks with the tray to ({ahead}, {left})"));
        assert!(c.is_standing(), "{name} still stepping at ({ahead}, {left})");
    }
    println!("{name} docking with the produce tray: worst tilt {:.1}°, leg contacts {}, worst {:.1} mm off", worst.0.to_degrees(), worst.1,
        worst.2 * 1e3);
    assert!(worst.0 < 0.2, "{name} tilted {:.1}°", worst.0.to_degrees());
    assert_eq!(worst.1, 0, "{name}'s legs met");
    assert!(worst.2 < 0.008, "{name} stood {:.1} mm off its place", worst.2 * 1e3);
}

/// The same tray, its place moved by less than an arm's working tolerance (a foot counts as on its foothold within
/// 2 cm while an arm works, so a planted foot's creep under a reaching arm does not re-dock it): Optimus, its feet on
/// a place (docked without the arm, to 6 mm), takes the tray, and its place moves 10-12 mm. The new place is still
/// docked to within 8 mm: until the feet first stand on a place's footholds, they are docked to 6 mm whatever the
/// arms do. And each docking step lands on its foothold: planned about the bare feet, the tray's centre of mass (5 cm
/// ahead of them) read as a 14 cm DCM error at touchdown and moved each re-docking foothold 2-3 cm ahead of the place,
/// where the feet never settled. The last case gives the 12 mm in three moves of 4 mm, a second apart, each within the
/// docking tolerance of the one before: small moves add up, and are docked as the large one is.
#[test]
fn optimus_with_the_tray_docks_a_place_moved_inside_its_arm_tolerance() {
    let name = "optimus";
    let arm = ["waist.pitch", "left.shoulder.pitch", "left.shoulder.roll", "left.shoulder.yaw", "left.elbow", "left.forearm.roll",
        "left.wrist.pitch", "left.wrist.yaw"];
    let pose = [-0.050, 0.847, -0.070, -0.144, 0.695, 0.651, -0.691, 0.571];
    let mut worst = (0.0f64, 0usize, 0.0f64);
    for &(ahead, left, moves) in &[(0.012, 0.0, 1), (0.0, -0.012, 1), (-0.010, 0.008, 1), (0.012, 0.0, 3)] {
        let (mut w, mut c) = settled(name);
        let (_, yaw0, _) = base(&mut w, name);
        let st0 = c.telemetry.station;
        c.set_stance_target(Some([st0[0], st0[1], yaw0]));
        step_controlled(&mut w, std::slice::from_mut(&mut c), 3.0).unwrap();
        assert!(c.is_standing(), "{name} still stepping onto its first place");
        c.set_joint_posture(&arm, &pose).expect("posture");
        hold(&mut w, &mut c, 0, 2.13);
        step_controlled(&mut w, std::slice::from_mut(&mut c), 1.5).unwrap();
        let (p0, _, _) = base(&mut w, name);
        let place = |k: usize| {
            let (a, l) = (ahead * k as f64 / moves as f64, left * k as f64 / moves as f64);
            [st0[0] + a * yaw0.cos() - l * yaw0.sin(), st0[1] + a * yaw0.sin() + l * yaw0.cos(), yaw0]
        };
        let target = place(moves);
        let names = w.link_names().unwrap();
        for period in 0..120 + 20 * (moves - 1) {
            if period % 20 == 0 && period / 20 < moves {
                c.set_stance_target(Some(place(period / 20 + 1)));
            }
            step_controlled(&mut w, std::slice::from_mut(&mut c), 0.05).unwrap();
            let t = 0.05 * (period + 1) as f64;
            let (_, _, tilt) = base(&mut w, name);
            worst.0 = worst.0.max(tilt);
            for (a, b, n) in legs_meeting(&w, &names) {
                worst.1 += 1;
                println!("  ({ahead}, {left}) at {t:.2} s: {a} meets {b}, {n:.1} N");
            }
            assert!(upright(&mut w, name, p0[2]), "{name} fell docking with the tray to ({ahead}, {left}), {t:.2} s in");
        }
        let st = c.telemetry.station;
        let off = (st[0] - target[0]).hypot(st[1] - target[1]);
        worst.2 = worst.2.max(off);
        println!("{name} with the tray to its place moved ({ahead}, {left}) in {moves}: {:.1} mm off, standing {}, steps {}",
            off * 1e3, c.is_standing(), c.telemetry.steps_taken);
        assert!(c.is_standing(), "{name} still stepping at ({ahead}, {left})");
    }
    println!("{name} with the tray, places moved inside its arm tolerance: worst tilt {:.1}°, leg contacts {}, worst {:.1} mm off",
        worst.0.to_degrees(), worst.1, worst.2 * 1e3);
    assert!(worst.0 < 0.2, "{name} tilted {:.1}°", worst.0.to_degrees());
    assert_eq!(worst.1, 0, "{name}'s legs met");
    assert!(worst.2 < 0.008, "{name} stood {:.1} mm off its place", worst.2 * 1e3);
}

/// Docked off a walk, as at the end of a route: `name` walks 0.25 m/s for 2 to 2.5 s, is told to stop, and is given a
/// place 5 to 13 cm from where it stands, in any direction and turned by up to 0.25 rad (drawn from `case`). Returns how
/// far off the place it stands 12 s later [m], whether it is standing, and the steps that took; panics if it falls.
fn dock_off_a_walk(name: &str, tray: bool, case: u64) -> (f64, bool, usize) {
    // SplitMix64: the same draws for a case whatever robot or controller runs it.
    let draw = |k: u64| {
        let mut x = (case + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ (k + 1).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((x ^ (x >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    };
    let (mut w, mut c) = settled(name);
    if tray {
        c.set_joint_posture(&["waist.pitch", "left.shoulder.pitch", "left.shoulder.roll", "left.shoulder.yaw", "left.elbow",
            "left.forearm.roll", "left.wrist.pitch", "left.wrist.yaw"], &[-0.050, 0.847, -0.070, -0.144, 0.695, 0.651, -0.691, 0.571])
            .expect("posture");
        hold(&mut w, &mut c, 0, 2.13);
        step_controlled(&mut w, std::slice::from_mut(&mut c), 1.5).unwrap();
    }
    let (p0, _, _) = base(&mut w, name);
    c.set_base_command(0.25, 0.0, 0.0);
    step_controlled(&mut w, std::slice::from_mut(&mut c), 2.0 + 0.5 * draw(0)).unwrap();
    let ((_, yaw, _), at) = (base(&mut w, name), c.telemetry.station);
    let (d, a) = (0.05 + 0.08 * draw(1), std::f64::consts::TAU * draw(2));
    let target = [at[0] + d * a.cos(), at[1] + d * a.sin(), yaw + 0.5 * (draw(3) - 0.5)];
    c.set_base_command(0.0, 0.0, 0.0);
    c.set_stance_target(Some(target));
    let steps = c.telemetry.steps_taken;
    for k in 0..240 {
        step_controlled(&mut w, std::slice::from_mut(&mut c), 0.05).unwrap();
        assert!(upright(&mut w, name, p0[2]), "{name} (tray {tray}) case {case} fell {:.2} s into its dock", 0.05 * (k + 1) as f64);
    }
    let st = c.telemetry.station;
    ((st[0] - target[0]).hypot(st[1] - target[1]), c.is_standing(), c.telemetry.steps_taken - steps)
}

/// Every one of `cases` docks within the meal's 8 mm.
fn docks_off_a_walk(name: &str, tray: bool, cases: impl IntoIterator<Item = u64>) {
    let mut missed = Vec::new();
    let mut worst = 0.0f64;
    let mut n = 0;
    for case in cases {
        n += 1;
        let (off, standing, steps) = dock_off_a_walk(name, tray, case);
        println!("{name} (tray {tray}) docked off a walk, case {case}: {:.1} mm off, standing {standing}, steps {steps}", off * 1e3);
        worst = worst.max(off);
        if off > 0.008 || !standing {
            missed.push((case, (off * 1e4).round() / 10.0));
        }
    }
    println!("{name} (tray {tray}) docked off a walk: {} of {n} missed, worst {:.1} mm off", missed.len(), worst * 1e3);
    assert!(missed.is_empty(), "{name} (tray {tray}) missed its place, (case, mm): {missed:?}");
}

/// The G1 with empty hands. Its first docking step lands up to 8 mm short, and for a while the step after it was the same
/// foot's again, six times over, with the other foot left 19 cm from its foothold: 4 of these 12 stood 33 to 66 mm off.
#[test]
fn the_g1_docks_off_a_walk() {
    docks_off_a_walk("g1", false, 0..12);
}

/// Optimus with empty hands.
#[test]
fn optimus_docks_off_a_walk() {
    docks_off_a_walk("optimus", false, 0..12);
}

/// Optimus with the produce tray. In cases 16 and 24 its walk stopped with the left sole rolled onto its heel and the
/// right on one front corner, and that foot turned 36° about the corner; leaning back for a docking step, Optimus fell.
#[test]
fn optimus_docks_off_a_walk_with_the_produce_tray() {
    docks_off_a_walk("optimus", true, (0..12).chain([16, 24]));
}

/// Optimus with its left arm straight out in front, empty, as it backs off from the sink it has just put a tray in: its
/// centre of mass is 9 to 10 cm ahead of its pelvis, near its toes. The two arm poses are the ones in which it fell in the
/// meal (world shifts 103 and 116), given its next place 12 cm behind it. Docked as it stood, on one sole at a time, it fell
/// here in 5 of these 8 and ended 25 cm off in another, one of them a place only 1 cm away.
#[test]
fn optimus_docks_with_an_arm_held_out() {
    let names = ["waist.yaw", "waist.pitch", "left.shoulder.pitch", "left.shoulder.roll", "left.shoulder.yaw", "left.elbow",
        "left.forearm.roll", "left.wrist.pitch", "left.wrist.yaw"];
    let poses = [("shift 103", [-0.007, -0.219, 1.477, 0.092, 1.274, 0.106, -0.758, -0.322, 0.085]),
        ("shift 116", [0.156, -0.220, 1.483, 0.072, 0.461, 0.079, 0.391, -0.582, 0.166])];
    // Behind it [m], to its left [m], turned by [rad].
    let places = [(0.12, 0.0, 0.0), (0.01, 0.0, 0.0), (0.12, 0.0, 0.15), (-0.10, 0.0, 0.0)];
    let name = "optimus";
    let mut missed = Vec::new();
    for (which, pose) in poses {
        for (back, left, turn) in places {
            let (mut w, mut c) = settled(name);
            let start = joint_angles(&mut w, name);
            for k in 1..=100 {
                let u = k as f64 / 100.0;
                let now: Vec<f64> =
                    names.iter().zip(pose).map(|(n, q)| start[*n] + (q - start[*n]) * u * u * (3.0 - 2.0 * u)).collect();
                c.set_joint_posture(&names, &now).expect("posture");
                step_controlled(&mut w, std::slice::from_mut(&mut c), 0.02).unwrap();
            }
            step_controlled(&mut w, std::slice::from_mut(&mut c), 1.0).unwrap();
            let (p0, yaw, _) = base(&mut w, name);
            let com = c.telemetry.com;
            let ahead = (com[0] - p0[0]) * yaw.cos() + (com[1] - p0[1]) * yaw.sin();
            assert!(ahead > 0.08, "{which}: the arm carries the centre of mass only {:.0} mm ahead", ahead * 1e3);
            let at = c.telemetry.station;
            let target = [at[0] - back * yaw.cos() - left * yaw.sin(), at[1] - back * yaw.sin() + left * yaw.cos(), yaw + turn];
            c.set_stance_target(Some(target));
            let mut up = true;
            for _ in 0..240 {
                step_controlled(&mut w, std::slice::from_mut(&mut c), 0.05).unwrap();
                up = upright(&mut w, name, p0[2]);
                if !up {
                    break;
                }
            }
            let st = c.telemetry.station;
            let off = (st[0] - target[0]).hypot(st[1] - target[1]);
            println!("{name}, arm out as in {which}, centre of mass {:.0} mm ahead, a place {back} m behind turned {turn}: {} {:.1} mm off",
                ahead * 1e3, if up { "upright" } else { "FELL" }, off * 1e3);
            if !up || off > 0.008 || !c.is_standing() {
                missed.push((which, back, turn, up, (off * 1e4).round() / 10.0));
            }
        }
    }
    assert!(missed.is_empty(), "missed its place, (pose, behind, turn, upright, mm): {missed:?}");
}

/// A meal dock wants a humanoid's feet within 8 mm of a place; walking stops wherever its last step lands (1-2 cm off).
/// Given the place, each foot steps onto its own foothold beside it, and once there the robot rises from its walking
/// crouch toward its figure's height (the meal's reaches are fitted at that height).
#[test]
fn the_humanoids_step_onto_a_place_to_stand() {
    for name in ["g1", "optimus"] {
        for (dx, dy, dyaw) in [(0.012, -0.009, 0.02), (-0.05, 0.04, -0.1), (0.1, 0.0, 0.0)] {
            let (mut w, mut c) = settled(name);
            let (p0, yaw0, _) = base(&mut w, name);
            let walking_height = c.telemetry.com[2];
            // A place to stand is where the pelvis rests over the feet (`station`), as a figure's root stands at its dock.
            let st0 = c.telemetry.station;
            let target = [st0[0] + dx, st0[1] + dy, yaw0 + dyaw];
            c.set_stance_target(Some(target));
            let mut t = 0.0;
            while t < 8.0 {
                step_controlled(&mut w, std::slice::from_mut(&mut c), 0.25).unwrap();
                t += 0.25;
                if !upright(&mut w, name, p0[2]) {
                    trace(&mut w, &c, t);
                    panic!("{name} fell stepping to ({dx}, {dy}, {dyaw}) at t = {t:.2} s");
                }
            }
            let st = c.telemetry.station;
            let (_, yaw, tilt) = base(&mut w, name);
            let off = ((st[0] - target[0]).powi(2) + (st[1] - target[1]).powi(2)).sqrt();
            // And the pelvis is there, over its feet as it rests.
            let (p, _, _) = base(&mut w, name);
            let pelvis_off = ((p[0] - target[0]).powi(2) + (p[1] - target[1]).powi(2)).sqrt();
            let rise = c.telemetry.com[2] - walking_height;
            println!("{name} to ({dx}, {dy}, {dyaw}): standing {:.1} mm off (pelvis {:.1} mm), heading {:.1} mrad off, tilt {:.1}°, standing {}, steps {}, risen {:.1} mm, QP failures {}",
                off * 1e3, pelvis_off * 1e3, (yaw - target[2]) * 1e3, tilt.to_degrees(), c.is_standing(), c.telemetry.steps_taken, rise * 1e3,
                c.telemetry.qp_failures);
            assert!(off < 0.008, "{name}: standing {:.1} mm from the place", off * 1e3);
            assert!(pelvis_off < 0.012, "{name}: pelvis {:.1} mm from the place", pelvis_off * 1e3);
            assert!(rise > 0.02, "{name}: risen only {:.1} mm on its place", rise * 1e3);
            assert!((yaw - target[2]).abs() < 0.05, "{name}: heading {:.3} rad off", yaw - target[2]);
            assert!(c.is_standing(), "{name}: still stepping");
            assert_eq!(c.telemetry.qp_failures, 0);
        }
    }
}
