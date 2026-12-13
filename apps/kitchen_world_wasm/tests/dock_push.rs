//! A docking step whose weight shift runs its DCM out past the stance foot. In two world shifts (seeds 118 and 124),
//! Optimus, its produce tray held out in its left hand, was handed a place 8 cm to its left; its first docking
//! step's weight shift carried the DCM onto the right foot and past it (the world's centre of pressure stayed 2-5 cm
//! inside the edge the VRP was sent to), and the left foot lifted with the DCM already beyond the right sole. A docking
//! step keeps its foothold on its own side, so the left foot could not catch it; the right foot's catch came after the
//! landing, 0.33 m out at 0.65 m/s, and it fell. Here the overshoot is a sideways impulse during the weight shift.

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

fn settled(name: &str) -> (World, Controller) {
    let dir = env!("CARGO_MANIFEST_DIR");
    let mut w = World::new(H, [0.0, 0.0, -G]);
    w.add_floor(0.0, 0.8);
    let xml = std::fs::read_to_string(format!("{dir}/tests/fixtures/{name}.urdf")).expect("urdf");
    let json =
        std::fs::read_to_string(format!("{dir}/tests/fixtures/{name}.hulls.json")).expect("hulls");
    w.add_robot_urdf(name, &xml, &hulls(&json), [0.0, 0.0, 1.5], UP, 0.9)
        .expect("import");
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

/// What became of a pushed docking step: at the first lift-off after the push, how far the DCM lay beyond the stance
/// sole's outer edge (negative: inside it) [m]; whether a catch step (its DCM reference the DCM itself) followed within
/// 0.1 s of that lift-off; how many steps were taken; and when it fell (seconds after the push), if it did.
struct Pushed {
    outer_at_lift: Option<f64>,
    caught: bool,
    steps: usize,
    fell_at: Option<f64>,
    worst_lat: f64,
}

/// Optimus, its left arm held out as for the produce tray, is given a place `left` of where it stands. `at` seconds
/// into its first docking step's weight shift, every link gains `dv` m/s to its right; it then has 5 s.
fn pushed_dock(left: f64, at: f64, dv: f64) -> Pushed {
    pushed_dock_to(left, at, dv, false)
}

/// As [`pushed_dock`], pushed `dv` forward instead of to the right when `forward`. `outer_at_lift` is then how far the
/// DCM lay ahead of the stance sole's toe edge.
fn pushed_dock_to(left: f64, at: f64, dv: f64, forward: bool) -> Pushed {
    let name = "optimus";
    let (mut w, mut c) = settled(name);
    let arm = [
        "waist.pitch",
        "left.shoulder.pitch",
        "left.shoulder.roll",
        "left.shoulder.yaw",
        "left.elbow",
        "left.forearm.roll",
        "left.wrist.pitch",
        "left.wrist.yaw",
    ];
    c.set_joint_posture(
        &arm,
        &[-0.050, 0.847, -0.070, -0.144, 0.695, 0.651, -0.691, 0.571],
    )
    .expect("posture");
    step_controlled(&mut w, std::slice::from_mut(&mut c), 1.5).unwrap();
    let (p0, yaw0, _) = base(&mut w, name);
    let st0 = c.telemetry.station;
    let left_dir = [-yaw0.sin(), yaw0.cos()];
    c.set_stance_target(Some([
        st0[0] + left * left_dir[0],
        st0[1] + left * left_dir[1],
        yaw0,
    ]));
    let steps0 = c.telemetry.steps_taken;
    let (mut t, mut shift_at, mut pushed_at) = (0.0_f64, None::<f64>, None::<f64>);
    let mut prev_t = 0.0_f64;
    let mut lift_at = None::<f64>;
    let mut out = Pushed {
        outer_at_lift: None,
        caught: false,
        steps: 0,
        fell_at: None,
        worst_lat: 0.0,
    };
    while t < 12.0 {
        step_controlled(&mut w, std::slice::from_mut(&mut c), CONTROL_DT).unwrap();
        t += CONTROL_DT;
        let tl = &c.telemetry;
        // (The telemetry names the swinging foot only from lift-off: through the weight shift `swing` is −1.)
        if shift_at.is_none() && tl.step_t < 0.0 {
            shift_at = Some(t);
        }
        if pushed_at.is_none() && shift_at.is_some_and(|s| t >= s + at - 1e-9) {
            let (_, mut v) = w.owner_state(name).unwrap();
            let push = if forward {
                [left_dir[1], -left_dir[0]]
            } else {
                [-left_dir[0], -left_dir[1]]
            };
            v[0] += dv * push[0];
            v[1] += dv * push[1];
            w.set_owner_velocity(name, &v).unwrap();
            pushed_at = Some(t);
            prev_t = c.telemetry.step_t;
            continue;
        }
        let Some(t0) = pushed_at else { continue };
        let tl = &c.telemetry;
        // The first lift-off after the push: the step's phase time crossing zero.
        if lift_at.is_none() && tl.swing >= 0 && prev_t < 0.0 && tl.step_t >= 0.0 {
            lift_at = Some(t);
            let s = 1 - tl.swing as usize;
            let side = if tl.swing == 0 { 1.0 } else { -1.0 };
            let f = tl.feet_pos[s];
            let lat = (tl.dcm[0] - f[0]) * left_dir[0] + (tl.dcm[1] - f[1]) * left_dir[1];
            let ahead = (tl.dcm[0] - f[0]) * left_dir[1] - (tl.dcm[1] - f[1]) * left_dir[0];
            out.outer_at_lift = Some(if forward {
                ahead - c.feet[s].half_length
            } else {
                -side * lat - c.feet[s].half_width
            });
        }
        if lift_at.is_some_and(|l| t <= l + 0.1 + 1e-9) && tl.swing >= 0 && tl.step_t >= 0.0 {
            out.caught |= (tl.dcm[0] - tl.dcm_ref[0]).hypot(tl.dcm[1] - tl.dcm_ref[1]) < 1e-9;
        }
        prev_t = tl.step_t;
        let (p, _, tilt) = base(&mut w, name);
        let moved = if forward {
            (p[0] - p0[0]) * left_dir[1] - (p[1] - p0[1]) * left_dir[0]
        } else {
            -((p[0] - p0[0]) * left_dir[0] + (p[1] - p0[1]) * left_dir[1])
        };
        out.worst_lat = out.worst_lat.max(moved);
        if !(p[2] > 0.75 * p0[2] && tilt < 0.45) {
            out.fell_at = Some(t - t0);
            break;
        }
        if t - t0 > 5.0 {
            break;
        }
    }
    out.steps = c.telemetry.steps_taken - steps0;
    out
}

/// Pushed 0.2 s into the weight shift at 0.30 and 0.35 m/s, the DCM is past what the right sole can hold when the
/// left foot would lift. Lifting it regardless, Optimus was carried 0.70 m, and at 0.35 m/s 1.45 m and fell. With the
/// step turned into a catch step at lift-off it stays upright, within 0.3 m (0.19 and 0.21 m).
#[test]
fn optimus_catches_a_docking_step_pushed_past_its_stance_foot() {
    let mut fails = Vec::new();
    for &dv in &[0.30, 0.35] {
        let r = pushed_dock(0.08, 0.2, dv);
        let case = format!("pushed {dv:.2} m/s 0.2 s into the weight shift");
        println!(
            "{case}: DCM beyond the stance sole at lift-off {}, caught {}, steps {}, lateral {:.2} m{}",
            r.outer_at_lift
                .map_or("-".to_owned(), |o| format!("{:+.1} cm", o * 100.0)),
            r.caught,
            r.steps,
            r.worst_lat,
            r.fell_at
                .map_or(String::new(), |f| format!(", FELL {f:.2} s after the push"))
        );
        if let Some(f) = r.fell_at {
            fails.push(format!("{case}: fell {f:.2} s after the push"));
        } else if r.worst_lat > 0.3 {
            fails.push(format!(
                "{case}: carried {:.2} m (caught at lift-off: {})",
                r.worst_lat, r.caught
            ));
        }
    }
    assert!(fails.is_empty(), "{}", fails.join("\n"));
}

/// The sweep that found the cases above (`cargo test --release --test dock_push dbg_ -- --ignored --nocapture`).
#[test]
#[ignore = "a probe, not a check"]
fn dbg_pushed_dock_sweep() {
    for &at in &[0.0, 0.1, 0.2, 0.3] {
        for &dv in &[0.1, 0.15, 0.2, 0.25, 0.3, 0.35] {
            let r = pushed_dock(0.08, at, dv);
            println!(
                "at {at:.2} s, {dv:.2} m/s: DCM beyond the stance sole at lift-off {}, caught {}, steps {}, lateral {:.2} m{}",
                r.outer_at_lift
                    .map_or("-".to_owned(), |o| format!("{:+.1} cm", o * 100.0)),
                r.caught,
                r.steps,
                r.worst_lat,
                r.fell_at
                    .map_or(String::new(), |f| format!(", FELL {f:.2} s after the push"))
            );
        }
    }
}

/// The forward sweep (`cargo test --release --test dock_push dbg_ -- --ignored --nocapture`): pushed ahead during the
/// weight shift, as Optimus's DCM ran past its toes at the counter in world shift seed 119.
#[test]
#[ignore = "a probe, not a check"]
fn dbg_pushed_dock_forward_sweep() {
    for &at in &[0.0, 0.1, 0.2, 0.3] {
        for &dv in &[0.1, 0.15, 0.2, 0.25, 0.3, 0.35] {
            let r = pushed_dock_to(0.08, at, dv, true);
            println!(
                "fwd at {at:.2} s, {dv:.2} m/s: DCM beyond the stance toe at lift-off {}, caught {}, steps {}, ahead {:.2} m{}",
                r.outer_at_lift
                    .map_or("-".to_owned(), |o| format!("{:+.1} cm", o * 100.0)),
                r.caught,
                r.steps,
                r.worst_lat,
                r.fell_at
                    .map_or(String::new(), |f| format!(", FELL {f:.2} s after the push"))
            );
        }
    }
}
