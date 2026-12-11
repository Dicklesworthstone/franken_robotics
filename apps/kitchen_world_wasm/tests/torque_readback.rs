//! The torque each robot joint delivers in the world (`World::set_torque_readback`): the controller's feedforward plus
//! the PD servo the world runs inside its implicit integrator, which nothing clamps to the joint's rated effort.

use std::collections::BTreeMap;

use frob_kitchen_world::{CONTROL_DT, Controller, TorqueReadback, World, step_controlled};

const G: f64 = 9.80665;
const H: f64 = 0.002;
const UP: [f64; 4] = [1.0, 0.0, 0.0, 0.0];

/// Unitree's published G1 figures (unitree.com/g1, read 2026-12-11): "approx. 35 kg" with its battery, and a maximum
/// knee torque of 90 N·m (G1) or 120 N·m (G1 EDU). Reality status `published-anchor`.
const G1_SPEC_MASS_KG: f64 = 35.0;
const G1_SPEC_KNEE_NM: f64 = 90.0;
const G1_EDU_SPEC_KNEE_NM: f64 = 120.0;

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

fn add_robot(w: &mut World, id: &str, name: &str, q: [f64; 4]) {
    let dir = env!("CARGO_MANIFEST_DIR");
    let xml = std::fs::read_to_string(format!("{dir}/tests/fixtures/{name}.urdf")).expect("urdf");
    let json = std::fs::read_to_string(format!("{dir}/tests/fixtures/{name}.hulls.json")).expect("hulls");
    w.add_robot_urdf(id, &xml, &hulls(&json), [0.0, 0.0, 1.5], q, 0.9).expect("import");
    w.place_on(id, 0.0, 0.001).expect("place");
}

fn world() -> World {
    let mut w = World::new(H, [0.0, 0.0, -G]);
    w.add_floor(0.0, 0.8);
    w
}

fn settled(name: &str, readback: bool) -> (World, Controller) {
    let mut w = world();
    w.set_torque_readback(readback);
    add_robot(&mut w, name, name, UP);
    let mut c = Controller::new(&mut w, name).expect("controller");
    step_controlled(&mut w, std::slice::from_mut(&mut c), 0.5).expect("settle");
    (w, c)
}

/// FNV-1a over the bits of every link pose and every contact, as `tests/control.rs` `golden` digests them.
fn digest(w: &mut World) -> u64 {
    let mut d: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |x: f64| {
        for b in x.to_bits().to_le_bytes() {
            d = (d ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
    };
    for x in w.link_poses().expect("poses") {
        eat(x);
    }
    for c in w.contacts() {
        c.point.iter().chain(&c.normal).chain(&c.force).for_each(|&x| eat(x));
        eat(c.distance);
    }
    d
}

/// Reading the torques back changes nothing in the motion: a G1 standing, then walking and turning, ends bit for bit
/// where it ends without the readback.
#[test]
fn reading_the_torques_back_changes_nothing() {
    let mut digests = Vec::new();
    for readback in [false, true] {
        let (mut w, mut c) = settled("g1", readback);
        c.set_base_command(0.3, 0.0, 0.2);
        step_controlled(&mut w, std::slice::from_mut(&mut c), 2.0).expect("walk");
        let taken = w.take_torques("g1").expect("torques");
        assert_eq!(taken.is_some(), readback, "a readback only while it is on");
        digests.push(digest(&mut w));
    }
    println!("g1 walking 2 s: digest {:016x} without the readback, {:016x} with it", digests[0], digests[1]);
    assert_eq!(digests[0], digests[1]);
}

/// A G1 standing still under its controller: at rest its joints carry what gravity puts on them less what the floor
/// takes, so each joint's delivered torque, averaged over a second, is its bias force less the contacts' generalized
/// force there (the standing-weight check, joint by joint); and the floor carries the robot's weight.
#[test]
fn a_standing_g1s_delivered_torques_balance_its_weight() {
    let (mut w, mut c) = settled("g1", true);
    step_controlled(&mut w, std::slice::from_mut(&mut c), 1.5).expect("stand");
    let names = w.owner_q_names("g1").expect("names");
    let _ = w.take_torques("g1").expect("torques");
    let periods = (1.0 / CONTROL_DT).round() as usize;
    let mut mean_tau = vec![0.0; names.len()];
    let mut mean_static = vec![0.0; names.len()];
    let mut root = [0.0; 6];
    let mut dofs = Vec::new();
    for _ in 0..periods {
        // The controller's telemetry reads the last substep the readback holds.
        let last = w.last_torques("g1").expect("on").clone();
        c.update(&mut w, CONTROL_DT).expect("control");
        let want = last.tau.iter().zip(&last.effort).filter(|(_, e)| **e > 0.0).map(|(t, e)| t.abs() / e).fold(0.0, f64::max);
        assert_eq!(c.telemetry.tau_real_max_ratio, want);
        w.step(CONTROL_DT).expect("step");
        let rb: TorqueReadback = w.take_torques("g1").expect("torques").expect("on");
        let (bias, contact) = w.owner_generalized_forces("g1").expect("forces");
        for k in 0..names.len() {
            mean_tau[k] += rb.tau[k] / periods as f64;
            mean_static[k] += (bias[rb.dof[k]] - contact[rb.dof[k]]) / periods as f64;
        }
        for (r, x) in root.iter_mut().enumerate() {
            *x += (bias[r] - contact[r]) / periods as f64;
        }
        dofs.clone_from(&rb.dof);
    }
    let mass = w.owner_mass("g1").expect("mass");
    println!("standing g1 ({mass:.2} kg): weight less floor over a second [N]: {:.3} (m g = {:.3})", root[2], mass * G);
    let mut worst: f64 = 0.0;
    let mut efforts = BTreeMap::new();
    let rb = w.last_torques("g1").expect("on").clone();
    for (k, name) in names.iter().enumerate() {
        let e = rb.effort[k];
        efforts.insert(name.clone(), e);
        let diff = mean_tau[k] - mean_static[k];
        println!("  {name:28} effort {e:6.1} N·m: delivered {:8.3}, gravity less floor {:8.3}, difference {diff:7.3} N·m",
            mean_tau[k], mean_static[k]);
        if e >= 3.0 {
            worst = worst.max(diff.abs() / e);
        }
    }
    let knees: Vec<f64> = names.iter().enumerate().filter(|(_, n)| n.contains("knee")).map(|(k, _)| mean_tau[k]).collect();
    println!("standing g1: knees {knees:?} N·m; worst difference {:.2} % of a joint's effort", 100.0 * worst);
    // The base's six rows: the floor holds the robot up (no net vertical or tipping load on the free joint).
    assert!(root[2].abs() < 0.02 * mass * G, "unbalanced vertical load {:.3} N on the base", root[2]);
    assert!(worst < 0.02, "a joint's delivered torque differs from its static load by {:.2} % of its effort", 100.0 * worst);
    assert_eq!(dofs.len(), names.len());
    assert_eq!(efforts["left_knee_joint"], 139.0);
}

/// A G1 lying on its back, its servos holding its posture (at four times each joint's effort per radian, the
/// controller's gain for the joints it holds by servo), its left elbow driven down until its forearm stops (on the floor
/// or at the elbow's own stop) and then commanded a radian past that: held there, the elbow's servo delivers
/// kp·(q_des − q), four times its rated 25 N·m, for as long as it is held (as a gripper's fingers closed on a handle
/// are). The readback says how much and for how long.
#[test]
fn a_servo_held_against_a_stop_past_its_effort_is_read_as_exceedance() {
    // Turned −90° about y: the body's forward axis points up, its head toward −x; its forearms rise from the elbows.
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let mut w = world();
    w.set_torque_readback(true);
    add_robot(&mut w, "g1", "g1", [s, 0.0, -s, 0.0]);
    let names = w.owner_q_names("g1").expect("names");
    let elbow = names.iter().position(|n| n == "left_elbow_joint").expect("elbow");
    let (q0, v0) = w.owner_state("g1").expect("state");
    let links = w.owner_links("g1").expect("links").start;
    let joints = w.joint_names("g1").expect("joints");
    let hand = links + joints.iter().position(|n| n.as_deref() == Some("left_wrist_yaw_joint")).expect("hand");
    // Which way the elbow lowers the hand.
    let hand_z = |w: &mut World, d: f64| {
        let mut q = q0.clone();
        q[7 + elbow] += d;
        w.set_owner_configuration("g1", &q).expect("pose");
        w.link_poses().expect("poses")[7 * hand + 2]
    };
    let down = if hand_z(&mut w, 0.3) < hand_z(&mut w, -0.3) { 1.0 } else { -1.0 };
    w.set_owner_configuration("g1", &q0).expect("pose");
    w.place_on("g1", 0.0, 0.001).expect("place");
    let effort: Vec<f64> = {
        w.step(H).expect("step");
        w.take_torques("g1").expect("torques").expect("on").effort
    };
    let mut kp = vec![0.0; v0.len()];
    let mut kd = vec![0.0; v0.len()];
    for k in 0..names.len() {
        kp[6 + k] = 4.0 * effort[k];
        kd[6 + k] = 0.15 * effort[k];
    }
    let (mut q_des, _) = w.owner_state("g1").expect("state");
    w.set_joint_targets("g1", &q_des, &kp, &kd).expect("servos");
    w.step(0.5).expect("settle");
    // Lower the forearm until it stops, then command the elbow a radian past where it stopped.
    q_des[7 + elbow] += down * 3.0;
    w.set_joint_targets("g1", &q_des, &kp, &kd).expect("servos");
    w.step(1.0).expect("lower");
    let (q_stop, _) = w.owner_state("g1").expect("state");
    q_des[7 + elbow] = q_stop[7 + elbow] + down * 1.0;
    w.set_joint_targets("g1", &q_des, &kp, &kd).expect("servos");
    w.step(1.0).expect("press");
    let _ = w.take_torques("g1").expect("torques");
    w.step(0.5).expect("press");
    let rb = w.take_torques("g1").expect("torques").expect("on");
    let (q1, v1) = w.owner_state("g1").expect("state");
    let err = q_des[7 + elbow] - q1[7 + elbow];
    let servo = kp[6 + elbow] * err - kd[6 + elbow] * v1[6 + elbow];
    println!("lying g1, left elbow held {err:.3} rad short of its target at {:.4} rad/s: the elbow delivers \
              {:.2} N·m (effort {:.0}), peak {:.2} N·m = {:.2} x effort, above it {:.3} of {:.3} s; servo kp·err − kd·v \
              {servo:.2} N·m", v1[6 + elbow], rb.tau[elbow], rb.effort[elbow], rb.peak_tau[elbow], rb.peak_ratio[elbow], rb.over_s[elbow],
        rb.span_s);
    assert!((err - 1.0).abs() < 0.05 && v1[6 + elbow].abs() < 1e-3, "the elbow is held still short of its target");
    assert!(rb.peak_ratio[elbow] > 1.5, "the hold reads as exceedance");
    assert!((rb.over_s[elbow] - rb.span_s).abs() < 1e-9, "above its effort the whole half second");
    assert!((rb.tau[elbow] - servo).abs() < 0.02 * servo.abs(), "held still, the torque is the servo's");
}

/// Each robot stands, walks three metres, turns ninety degrees and stops with the readback on: each joint's peak
/// delivered torque against its rated effort, the time above it and the energy. Then the G1's published anchors.
#[test]
fn delivered_torques_over_a_walking_course() {
    let mut g1_knee_peak = 0.0f64;
    for (name, vx) in [("g1", 0.3), ("optimus", 0.3), ("quad-arm", 0.3)] {
        let (mut w, mut c) = settled(name, true);
        let names = w.owner_q_names(name).expect("names");
        let (p0, _) = w.owner_state(name).expect("state");
        let mut peak = vec![0.0f64; names.len()];
        let mut ratio = vec![0.0f64; names.len()];
        let mut over = vec![0.0; names.len()];
        let mut energy = vec![0.0; names.len()];
        let mut effort = Vec::new();
        let mut span = 0.0;
        let mut eat = |rb: TorqueReadback| {
            for k in 0..rb.dof.len() {
                peak[k] = peak[k].max(rb.peak_tau[k]);
                ratio[k] = ratio[k].max(rb.peak_ratio[k]);
                over[k] += rb.over_s[k];
                energy[k] += rb.energy_j[k];
            }
            span += rb.span_s;
            effort.clone_from(&rb.effort);
        };
        step_controlled(&mut w, std::slice::from_mut(&mut c), 2.0).expect("stand");
        eat(w.take_torques(name).expect("torques").expect("on"));
        c.set_base_command(vx, 0.0, 0.0);
        for _ in 0..80 {
            step_controlled(&mut w, std::slice::from_mut(&mut c), 0.25).expect("walk");
            eat(w.take_torques(name).expect("torques").expect("on"));
            if w.owner_state(name).expect("state").0[0] - p0[0] >= 3.0 {
                break;
            }
        }
        c.set_base_command(0.0, 0.0, 0.5);
        step_controlled(&mut w, std::slice::from_mut(&mut c), std::f64::consts::PI).expect("turn");
        c.set_base_command(0.0, 0.0, 0.0);
        step_controlled(&mut w, std::slice::from_mut(&mut c), 3.0).expect("stop");
        eat(w.take_torques(name).expect("torques").expect("on"));
        let (p1, _) = w.owner_state(name).expect("state");
        println!("{name} course with the readback ({span:.2} s, base from [{:.2} {:.2}] to [{:.2} {:.2}]): joints by peak \
                  |torque| / effort", p0[0], p0[1], p1[0], p1[1]);
        let mut order: Vec<usize> = (0..names.len()).collect();
        order.sort_by(|&a, &b| ratio[b].total_cmp(&ratio[a]));
        for &k in &order {
            println!("  {:28} effort {:6.1} N·m: peak {:7.2} N·m = {:.3} x effort, above it {:.3} s, energy {:.2} J",
                names[k], effort[k], peak[k], ratio[k], over[k], energy[k]);
        }
        let exceeding: Vec<&String> = order.iter().filter(|&&k| ratio[k] > 1.0).map(|&k| &names[k]).collect();
        println!("{name}: {} joints delivered more than their rated effort: {exceeding:?}", exceeding.len());
        assert!(span > 5.0 && peak.iter().any(|&p| p > 0.0), "{name}: a readback over the course");
        if name == "g1" {
            g1_knee_peak = names.iter().enumerate().filter(|(_, n)| n.contains("knee")).map(|(k, _)| peak[k]).fold(0.0, f64::max);
            let mass = w.owner_mass(name).expect("mass");
            let knee_effort = names.iter().position(|n| n == "left_knee_joint").map(|k| effort[k]).expect("knee");
            println!("published-anchor G1 mass: kitchen URDF {mass:.2} kg against Unitree's approx. {G1_SPEC_MASS_KG} kg \
                      with battery (unitree.com/g1, read 2026-12-11): {:+.1} %", 100.0 * (mass / G1_SPEC_MASS_KG - 1.0));
            println!("published-anchor G1 knee torque: kitchen URDF effort {knee_effort:.0} N·m against Unitree's maximum \
                      {G1_SPEC_KNEE_NM} N·m (G1) and {G1_EDU_SPEC_KNEE_NM} N·m (G1 EDU) (unitree.com/g1, read 2026-12-11); \
                      peak delivered knee torque standing and walking this course {g1_knee_peak:.1} N·m ({})",
                if g1_knee_peak < G1_SPEC_KNEE_NM { "below 90 N·m: the anchor is recorded and nothing changes" }
                else { "at or above 90 N·m: the spec binds" });
            assert!((mass - 33.34).abs() < 0.01, "the kitchen G1 weighs {mass} kg");
            assert_eq!(knee_effort, 139.0);
        }
    }
    assert!(g1_knee_peak > 0.0);
}
