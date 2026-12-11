//! Noise and delay at the world controller's state reads (`Controller::set_sensing`): exact sensing moves bit for bit
//! as no sensing, noisy sensing is the same on every run, and a sweep of base-velocity noise and delay over the walking
//! course and the G1's lateral pushes.

use std::collections::BTreeMap;
use std::time::Instant;

use frob_kitchen_world::{CONTROL_DT, Controller, Sensing, World};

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

/// A robot settled 0.5 s on the floor under a controller that senses as `sensing` says from its first period.
fn settled(name: &str, sensing: Option<Sensing>) -> (World, Controller) {
    let dir = env!("CARGO_MANIFEST_DIR");
    let xml = std::fs::read_to_string(format!("{dir}/tests/fixtures/{name}.urdf")).expect("urdf");
    let json = std::fs::read_to_string(format!("{dir}/tests/fixtures/{name}.hulls.json")).expect("hulls");
    let mut w = World::new(H, [0.0, 0.0, -G]);
    w.add_floor(0.0, 0.8);
    w.add_robot_urdf(name, &xml, &hulls(&json), [0.0, 0.0, 1.5], UP, 0.9).expect("import");
    w.place_on(name, 0.0, 0.001).expect("place");
    let mut c = Controller::new(&mut w, name).expect("controller");
    c.set_sensing(sensing);
    run(&mut w, &mut c, 0.5).expect("settle");
    (w, c)
}

/// Whole control periods for `secs`, as `step_controlled` runs them; returns the controller's and the world's wall
/// time [s].
fn run(w: &mut World, c: &mut Controller, secs: f64) -> Result<(f64, f64), String> {
    let end = w.time() + secs;
    let (mut control, mut world) = (0.0, 0.0);
    while w.time() + 0.5 * CONTROL_DT < end {
        let t0 = Instant::now();
        c.update(w, CONTROL_DT).map_err(|e| e.0)?;
        let t1 = Instant::now();
        w.step(CONTROL_DT).map_err(|e| e.0)?;
        control += (t1 - t0).as_secs_f64();
        world += t1.elapsed().as_secs_f64();
    }
    Ok((control, world))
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

/// Base height and tilt (angle of the base's z axis from vertical) [m, rad].
fn height_tilt(w: &mut World, id: &str) -> (f64, f64) {
    let (q, _) = w.owner_state(id).expect("state");
    let (qx, qy) = (q[4], q[5]);
    (q[2], (1.0 - 2.0 * (qx * qx + qy * qy)).clamp(-1.0, 1.0).acos())
}

fn walk_digest(sensing: Option<Sensing>) -> u64 {
    let (mut w, mut c) = settled("g1", sensing);
    c.set_base_command(0.3, 0.0, 0.2);
    run(&mut w, &mut c, 2.0).expect("walk");
    digest(&mut w)
}

/// A controller that senses through the sensing path with no noise and no delay, computing the G1's dynamics itself,
/// moves it bit for bit as one that takes the world's (sensing off).
#[test]
fn exact_sensing_moves_bit_for_bit_as_no_sensing() {
    let (off, exact) = (walk_digest(None), walk_digest(Some(Sensing::EXACT)));
    println!("g1 walking 2 s: digest {off:016x} without sensing, {exact:016x} through exact sensing");
    assert_eq!(off, exact);
}

/// Noisy, delayed sensing gives the same motion on every run (its draws are keyed, not drawn from a clock), and a
/// different one from exact sensing.
#[test]
fn noisy_sensing_is_the_same_on_every_run() {
    let noisy = Sensing { seed: 11, sigma_v: 0.05, sigma_w: 0.05, sigma_q: 0.002, sigma_qd: 0.05, sigma_f: 5.0, delay_s: 0.03 };
    let (a, b) = (walk_digest(Some(noisy)), walk_digest(Some(noisy)));
    let other = walk_digest(Some(Sensing { seed: 12, ..noisy }));
    println!("g1 walking 2 s with noise and 30 ms delay: digest {a:016x} and {b:016x}; seed 12 {other:016x}");
    assert_eq!(a, b);
    assert_ne!(a, walk_digest(None));
    assert_ne!(a, other);
}

struct Cell {
    fell: Option<f64>,
    error: Option<String>,
    qp_failures: usize,
    speed_rms: f64,
    covered: f64,
    us_per_period: f64,
    world_us_per_period: f64,
}

/// Walk forward at 0.3 m/s until 3 m are covered (at most 15 s), turn ninety degrees at 0.5 rad/s, stop for 3 s,
/// watched every 0.25 s: when it fell (base below 75 % of its standing height or tilted past 0.45 rad), QP failures,
/// the RMS error of its forward centre-of-mass speed after the first 2 s, and the controller's and the world's time per
/// period (with sensing on, the world computes the robot's dynamics for its substep itself, which the controller
/// otherwise computes for both).
fn course(name: &str, sensing: Option<Sensing>) -> Cell {
    let (mut w, mut c) = settled(name, sensing);
    let (z0, _) = height_tilt(&mut w, name);
    let (q0, _) = w.owner_state(name).expect("state");
    let mut cell = Cell {
        fell: None, error: None, qp_failures: 0, speed_rms: 0.0, covered: 0.0, us_per_period: 0.0, world_us_per_period: 0.0,
    };
    let (mut spent, mut world, mut periods, mut t, mut errs) = (0.0, 0.0, 0usize, 0.0f64, Vec::new());
    let mut legs: Vec<(f64, f64, f64, f64)> = vec![(0.3, 0.0, 15.0, 3.0), (0.0, 0.5, std::f64::consts::PI, 0.0), (0.0, 0.0, 3.0, 0.0)];
    for (leg, (vx, wz, secs, metres)) in legs.drain(..).enumerate() {
        c.set_base_command(vx, 0.0, wz);
        let mut lt = 0.0;
        while lt < secs - 1e-9 {
            match run(&mut w, &mut c, 0.25) {
                Ok((s, ws)) => {
                    spent += s;
                    world += ws;
                }
                Err(e) => {
                    cell.error = Some(e);
                    cell.fell.get_or_insert(t);
                    break;
                }
            }
            periods += (0.25 / CONTROL_DT).round() as usize;
            lt += 0.25;
            t += 0.25;
            let (z, tilt) = height_tilt(&mut w, name);
            if cell.fell.is_none() && (z < 0.75 * z0 || tilt > 0.45) {
                cell.fell = Some(t);
            }
            if leg == 0 && lt > 2.0 {
                errs.push(c.telemetry.com_vel[0] - vx);
            }
            let (q, _) = w.owner_state(name).expect("state");
            if leg == 0 && q[0] - q0[0] >= metres {
                break;
            }
        }
        if cell.error.is_some() {
            break;
        }
    }
    let (q1, _) = w.owner_state(name).expect("state");
    cell.covered = q1[0] - q0[0];
    cell.qp_failures = c.telemetry.qp_failures;
    cell.speed_rms = (errs.iter().map(|e| e * e).sum::<f64>() / errs.len().max(1) as f64).sqrt();
    cell.us_per_period = 1e6 * spent / periods.max(1) as f64;
    cell.world_us_per_period = 1e6 * world / periods.max(1) as f64;
    cell
}

/// A sideways impulse on a G1 that has stood 2 s, then 4 s to recover: whether it stays up.
fn push(impulse: f64, sensing: Option<Sensing>) -> (bool, usize) {
    let (mut w, mut c) = settled("g1", sensing);
    run(&mut w, &mut c, 2.0).expect("stand");
    let (z0, _) = height_tilt(&mut w, "g1");
    let (_, mut v) = w.owner_state("g1").expect("state");
    v[1] += impulse / c.mass;
    w.set_owner_velocity("g1", &v).expect("push");
    let mut up = true;
    for _ in 0..16 {
        if run(&mut w, &mut c, 0.25).is_err() {
            up = false;
            break;
        }
        let (z, tilt) = height_tilt(&mut w, "g1");
        up &= z > 0.75 * z0 && tilt < 0.45;
    }
    (up, c.telemetry.qp_failures)
}

/// The sweep: base-velocity noise σ_v ∈ {0.02, 0.05, 0.1} m/s (and none) × delay τ ∈ {0, 10, 30} ms, every other
/// channel exact, over the walking course for the three robots and the G1's 10 and 20 N·s lateral pushes. Prints a
/// row per cell: falls, QP failures, speed tracking RMS, the controller's time per period. Noise levels `assumed`.
#[test]
fn sensing_noise_and_delay_sweep() {
    println!("sensing sweep (sigma_v m/s, delay ms): robot course fell / QP failures / forward-speed RMS m/s / covered m / \
              controller + world us per period; g1 pushes 10 and 20 N s upright");
    let mut baseline = BTreeMap::new();
    for name in ["g1", "optimus", "quad-arm"] {
        let off = course(name, None);
        println!("  {name:9} sensing off: fell {:?} err {:?} qp {} rms {:.3} covered {:.2} | {:.0} + {:.0} us", off.fell,
            off.error, off.qp_failures, off.speed_rms, off.covered, off.us_per_period, off.world_us_per_period);
        baseline.insert(name, off);
    }
    let pushes_off = (push(10.0, None), push(20.0, None));
    println!("  g1 pushes sensing off: 10 N s {:?}, 20 N s {:?}", pushes_off.0, pushes_off.1);
    let mut rows = 0;
    for sigma_v in [0.0, 0.02, 0.05, 0.1] {
        for delay_ms in [0.0, 10.0, 30.0] {
            let s = Sensing { seed: 2026, sigma_v, delay_s: delay_ms / 1000.0, ..Sensing::EXACT };
            let mut line = format!("  sigma_v {sigma_v:.2} delay {delay_ms:2.0}:");
            for name in ["g1", "optimus", "quad-arm"] {
                let cell = course(name, Some(s));
                line += &format!(" {name} {}/{}/{:.3}/{:.2}/{:.0}+{:.0}us",
                    cell.fell.map_or("-".into(), |t| format!("fell@{t:.2}s")), cell.qp_failures, cell.speed_rms, cell.covered,
                    cell.us_per_period, cell.world_us_per_period);
                if sigma_v == 0.0 && delay_ms == 0.0 {
                    assert!(cell.fell.is_none() && cell.error.is_none(), "{name} fell on the course with exact sensing");
                }
            }
            let (p10, p20) = (push(10.0, Some(s)), push(20.0, Some(s)));
            line += &format!(" | pushes 10 {} 20 {}", if p10.0 { "up" } else { "FELL" }, if p20.0 { "up" } else { "FELL" });
            println!("{line}");
            rows += 1;
        }
    }
    assert_eq!(rows, 12);
}
