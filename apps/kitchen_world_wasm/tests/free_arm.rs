//! A humanoid's free arm while its other arm works. Optimus, its left arm held out over the sink and its waist pitched
//! (the wash's posture, every joint the kitchen commanded), docks a step onto a place nearby: the QP held its free right
//! arm toward its posture only lightly and spent it on the step's balance, and in the 30 Hz wash it swung 0.46 rad
//! forward and 0.37 rad across in 0.23 s, until its upper arm (a link the world does not collide with the torso it hangs
//! from) entered its chest. Its swing is now bounded (`FREE_ARM_SWING` in `src/control.rs`, 0.25 rad).

use std::collections::BTreeMap;

use frob_kitchen_world::{CONTROL_DT, Controller, World, step_controlled};

const G: f64 = 9.80665;
const H: f64 = 0.002;
const UP: [f64; 4] = [1.0, 0.0, 0.0, 0.0];
/// The bound, and what the world's tracking of the plan adds to it [rad].
const SWING: f64 = 0.25;
const TOLERANCE: f64 = 0.03;

/// The posture the kitchen held Optimus in as it docked after the wash (world angles, tick 4854 of the 30 Hz wash).
const WASH_POSTURE: [(&str, f64); 20] = [
    ("waist.yaw", 0.000),
    ("waist.pitch", -0.220),
    ("left.shoulder.pitch", 0.688),
    ("left.shoulder.roll", -0.050),
    ("left.shoulder.yaw", 0.469),
    ("left.elbow", 1.173),
    ("left.forearm.roll", 0.551),
    ("left.wrist.pitch", -0.988),
    ("left.wrist.yaw", -0.016),
    ("left.hand.index.mcp", -0.335),
    ("left.hand.index.pip", -0.385),
    ("left.hand.middle.mcp", -0.900),
    ("left.hand.middle.pip", -1.035),
    ("left.hand.ring.mcp", -0.900),
    ("left.hand.ring.pip", -1.035),
    ("left.hand.little.mcp", -0.900),
    ("left.hand.little.pip", -1.035),
    ("left.hand.thumb.cmc", -0.412),
    ("left.hand.thumb.mcp", -0.242),
    ("left.hand.thumb.ip", -0.291),
];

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
                let v: Vec<f64> = t
                    .split(',')
                    .map(|x| x.trim().parse().expect("number"))
                    .collect();
                [v[0], v[1], v[2]]
            })
            .collect();
        out.insert(name, pts);
        rest = &body[close + 2..];
    }
    out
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
        c.point
            .iter()
            .chain(&c.normal)
            .chain(&c.force)
            .for_each(|&x| eat(x));
        eat(c.distance);
    }
    println!(
        "golden {what}: {digest:016x} ({n} contacts at {:.3} s)",
        w.time()
    );
}

/// Optimus in the wash's posture, walking at `walk` m/s for a second first (or from a stand, at 0), is given a place
/// `(ahead, left)` of where it stands and docks onto it for 6 s. The free right arm's largest departure from where it
/// hung when its controller was made [rad], that joint, and when it fell, if it did.
fn dock(ahead: f64, left: f64, walk: f64) -> (f64, String, Option<f64>) {
    let name = "optimus";
    let dir = env!("CARGO_MANIFEST_DIR");
    let mut w = World::new(H, [0.0, 0.0, -G]);
    w.add_floor(0.0, 0.8);
    let xml = std::fs::read_to_string(format!("{dir}/tests/fixtures/{name}.urdf")).expect("urdf");
    let json =
        std::fs::read_to_string(format!("{dir}/tests/fixtures/{name}.hulls.json")).expect("hulls");
    w.add_robot_urdf(name, &xml, &hulls(&json), [0.0, 0.0, 1.5], UP, 0.9)
        .expect("import");
    w.place_on(name, 0.0, 0.001).expect("place");
    // One name per joint, in the order of the configuration after the floating base's 7 entries.
    let names = w.owner_q_names(name).expect("names");
    let (hung, _) = w.owner_state(name).expect("state");
    let free: Vec<usize> = (0..names.len())
        .filter(|&i| {
            names[i].starts_with("right.")
                && ["shoulder", "elbow", "forearm", "wrist"]
                    .iter()
                    .any(|p| names[i].contains(p))
        })
        .collect();
    assert!(free.len() >= 4, "right arm joints: {free:?}");
    let mut c = Controller::new(&mut w, name).expect("controller");
    step_controlled(&mut w, std::slice::from_mut(&mut c), 0.5).expect("settle");
    let (joints, angles): (Vec<&str>, Vec<f64>) = WASH_POSTURE.iter().copied().unzip();
    c.set_joint_posture(&joints, &angles).expect("posture");
    step_controlled(&mut w, std::slice::from_mut(&mut c), 1.5).expect("pose");
    if walk > 0.0 {
        c.set_base_command(walk, 0.0, 0.0);
        step_controlled(&mut w, std::slice::from_mut(&mut c), 1.0).expect("walk");
        c.set_base_command(0.0, 0.0, 0.0);
    }
    let (p0, yaw0, _) = base(&mut w, name);
    let st = c.telemetry.station;
    c.set_stance_target(Some([
        st[0] + ahead * yaw0.cos() - left * yaw0.sin(),
        st[1] + ahead * yaw0.sin() + left * yaw0.cos(),
        yaw0,
    ]));
    let (mut t, mut worst, mut worst_joint, mut fell) = (0.0, 0.0_f64, String::new(), None);
    while t < 6.0 {
        step_controlled(&mut w, std::slice::from_mut(&mut c), CONTROL_DT).expect("step");
        t += CONTROL_DT;
        let (q, _) = w.owner_state(name).expect("state");
        for &i in &free {
            let off = (q[7 + i] - hung[7 + i]).abs();
            if off > worst {
                worst = off;
                worst_joint.clone_from(&names[i]);
            }
        }
        let (p, _, tilt) = base(&mut w, name);
        if !(p[2] > 0.75 * p0[2] && tilt < 0.45) {
            fell = Some(t);
            break;
        }
    }
    golden(
        &mut w,
        &format!(
            "optimus docks to ({ahead}, {left}) after walking at {walk} m/s, its left arm out"
        ),
    );
    (worst, worst_joint, fell)
}

/// Docking onto places 8 to 15 cm off, from a stand and straight off a walk, Optimus's free arm stays within the bound
/// and it does not fall.
#[test]
fn optimus_docks_with_one_arm_at_work_and_its_free_arm_by_its_side() {
    let mut fails = Vec::new();
    for &walk in &[0.0, 0.2] {
        for &(ahead, left) in &[
            (-0.15, 0.0),
            (-0.10, 0.08),
            (-0.10, -0.08),
            (0.12, 0.0),
            (0.08, 0.10),
            (0.08, -0.10),
            (0.0, 0.15),
            (0.0, -0.15),
        ] {
            let (worst, joint, fell) = dock(ahead, left, walk);
            let case = format!("place ({ahead}, {left}) after walking at {walk} m/s");
            println!(
                "{case}: free arm at most {worst:.3} rad from where it hung ({joint}){}",
                fell.map_or(String::new(), |f| format!(", FELL at {f:.2} s"))
            );
            if let Some(f) = fell {
                fails.push(format!("{case}: fell at {f:.2} s"));
            } else if worst > SWING + TOLERANCE {
                fails.push(format!(
                    "{case}: free arm {worst:.3} rad from where it hung ({joint})"
                ));
            }
        }
    }
    assert!(
        fails.is_empty(),
        "{} of 16 dockings failed:\n{}",
        fails.len(),
        fails.join("\n")
    );
}
