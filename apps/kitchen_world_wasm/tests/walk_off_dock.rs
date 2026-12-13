//! A walk commanded while a docking step swings. The kitchen hands a world stance to a walk at once: Optimus, stepping
//! back to its place after the wash, was let go of it mid-step, its arm posture dropped and a walk to the washed tray
//! commanded in the same tick, and it ran off sideways over its swinging foot and fell (world shift seeds 112 and 123,
//! and the dry floor's meal segment seed 5). Chained straight onto the docking step, the walk's first step lifted the
//! docking step's stance foot 0.13 s after the landing, with no weight shift, its DCM still 13 cm out over the other
//! foot; the error grew with each step after. Started instead from the stand the docking step ends in, the walk shifts
//! its weight first, as every walk from a stand does.

use std::collections::BTreeMap;

use frob_kitchen_world::{CONTROL_DT, Controller, World, step_controlled};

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

fn settled(name: &str) -> (World, Controller) {
    let dir = env!("CARGO_MANIFEST_DIR");
    let mut w = World::new(H, [0.0, 0.0, -G]);
    w.add_floor(0.0, 0.8);
    let xml = std::fs::read_to_string(format!("{dir}/tests/fixtures/{name}.urdf")).expect("urdf");
    let json = std::fs::read_to_string(format!("{dir}/tests/fixtures/{name}.hulls.json")).expect("hulls");
    w.add_robot_urdf(name, &xml, &hulls(&json), [0.0, 0.0, 1.5], UP, 0.9).expect("import");
    w.place_on(name, 0.0, 0.001).expect("place");
    let mut c = Controller::new(&mut w, name).expect("controller");
    step_controlled(&mut w, std::slice::from_mut(&mut c), 0.5).expect("settle");
    (w, c)
}

/// Base position, yaw, and tilt [rad].
fn base(w: &mut World, id: &str) -> ([f64; 3], f64, f64) {
    let (q, _) = w.owner_state(id).expect("state");
    let (qw, qx, qy, qz) = (q[3], q[4], q[5], q[6]);
    let yaw = (2.0 * (qw * qz + qx * qy)).atan2(1.0 - 2.0 * (qy * qy + qz * qz));
    let zz = 1.0 - 2.0 * (qx * qx + qy * qy);
    ([q[0], q[1], q[2]], yaw, zz.clamp(-1.0, 1.0).acos())
}

/// The world's state as a digest (FNV-1a over the bits of every link pose and contact), as in tests/control.rs.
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

/// What a walk off a docking step did: whether a weight shift came before its first lift-off, the largest distance of
/// the DCM from its reference at its first four lift-offs [m], and when it fell (seconds after the command), if it did.
struct WalkOff {
    shifted_first: Option<bool>,
    worst_err: f64,
    lifts: usize,
    fell_at: Option<f64>,
}

/// Optimus, its left arm held out as for the produce tray, is given a place `(ahead, left)` of where it stands. `lag`
/// seconds into its first docking step's swing the place is let go, the arm posture dropped, and a walk `(vx, vy)`
/// commanded; it walks 3 s.
fn walk_off(ahead: f64, left: f64, lag: f64, vx: f64, vy: f64) -> WalkOff {
    let name = "optimus";
    let (mut w, mut c) = settled(name);
    let arm = ["waist.pitch", "left.shoulder.pitch", "left.shoulder.roll", "left.shoulder.yaw", "left.elbow", "left.forearm.roll",
        "left.wrist.pitch", "left.wrist.yaw"];
    c.set_joint_posture(&arm, &[-0.050, 0.847, -0.070, -0.144, 0.695, 0.651, -0.691, 0.571]).expect("posture");
    step_controlled(&mut w, std::slice::from_mut(&mut c), 1.5).unwrap();
    let (p0, yaw0, _) = base(&mut w, name);
    let st0 = c.telemetry.station;
    c.set_stance_target(Some([st0[0] + ahead * yaw0.cos() - left * yaw0.sin(), st0[1] + ahead * yaw0.sin() + left * yaw0.cos(), yaw0]));
    let (mut t, mut commanded, mut lifted_at) = (0.0_f64, None::<f64>, None::<f64>);
    let (mut prev_swing, mut shift_seen) = (c.telemetry.swing, false);
    let mut out = WalkOff { shifted_first: None, worst_err: 0.0, lifts: 0, fell_at: None };
    while t < 12.0 {
        step_controlled(&mut w, std::slice::from_mut(&mut c), CONTROL_DT).unwrap();
        t += CONTROL_DT;
        let tl = &c.telemetry;
        shift_seen |= tl.step_t < 0.0;
        let lift = tl.swing >= 0 && prev_swing < 0;
        prev_swing = tl.swing;
        if lift && lifted_at.is_none() {
            lifted_at = Some(t);
        }
        let Some(t0) = commanded else {
            if lifted_at.is_some_and(|l| t >= l + lag - 1e-9) {
                c.set_stance_target(None);
                c.set_joint_posture(&arm, &[f64::NAN; 8]).expect("drop");
                c.set_base_command(vx, vy, 0.0);
                commanded = Some(t);
                shift_seen = false;
            }
            continue;
        };
        if lift && out.lifts < 4 {
            if out.lifts == 0 {
                out.shifted_first = Some(shift_seen);
            }
            out.lifts += 1;
            out.worst_err = out.worst_err.max((tl.dcm[0] - tl.dcm_ref[0]).hypot(tl.dcm[1] - tl.dcm_ref[1]));
        }
        let (p, _, tilt) = base(&mut w, name);
        if !(p[2] > 0.75 * p0[2] && tilt < 0.45) {
            out.fell_at = Some(t - t0);
            break;
        }
        if t - t0 > 3.0 {
            break;
        }
    }
    golden(&mut w, &format!("optimus walks off a docking step to ({ahead}, {left}), {lag} s in, at ({vx}, {vy})"));
    out
}

/// Before the walk started from the docking step's stand, Optimus fell in 19 of these 24 cases (a probe of 120 with and
/// without the arm, 39 of 60 with it), the DCM up to 83 cm from its reference by the fourth lift-off; it now falls in
/// none, within 1.3 cm of its reference at every one of those lift-offs.
#[test]
fn optimus_walks_off_a_docking_step_with_its_arm_let_down() {
    let mut fails = Vec::new();
    for &(ahead, left) in &[(0.0, 0.06), (0.0, -0.06), (-0.075, 0.03), (-0.075, -0.03)] {
        for &lag in &[0.0, 0.2] {
            for &(vx, vy) in &[(0.19, 0.10), (0.19, -0.10), (0.25, 0.0)] {
                let r = walk_off(ahead, left, lag, vx, vy);
                let case = format!("place ({ahead}, {left}), {lag} s into the docking step, walk ({vx}, {vy})");
                println!(
                    "{case}: first step shifted first {:?}, worst DCM error {:.1} cm over {} lift-offs{}",
                    r.shifted_first,
                    r.worst_err * 100.0,
                    r.lifts,
                    r.fell_at.map_or(String::new(), |f| format!(", FELL {f:.2} s after the command"))
                );
                if let Some(f) = r.fell_at {
                    fails.push(format!("{case}: fell {f:.2} s after the command"));
                } else if r.shifted_first != Some(true) {
                    fails.push(format!("{case}: the walk's first step lifted without a weight shift"));
                } else if r.lifts < 4 || r.worst_err > 0.03 {
                    fails.push(format!("{case}: DCM {:.1} cm off its reference over {} lift-offs", r.worst_err * 100.0, r.lifts));
                }
            }
        }
    }
    assert!(fails.is_empty(), "{} of 24 walks off a docking step failed:\n{}", fails.len(), fails.join("\n"));
}
