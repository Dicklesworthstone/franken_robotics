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
    let noisy =
        Sensing { seed: 11, sigma_v: 0.05, sigma_w: 0.05, sigma_q: 0.002, sigma_qd: 0.05, sigma_f: 5.0, delay_s: 0.03 };
    let (a, b) = (walk_digest(Some(noisy)), walk_digest(Some(noisy)));
    let other = walk_digest(Some(Sensing { seed: 12, ..noisy }));
    println!("g1 walking 2 s with noise and 30 ms delay: digest {a:016x} and {b:016x}; seed 12 {other:016x}");
    assert_eq!(a, b);
    assert_ne!(a, walk_digest(None));
    assert_ne!(a, other);
}

// 250 ms is 62.5 control periods. Round cumulative boundaries, not each observation.
fn periods_at(quarter: usize) -> usize {
    (quarter as f64 * 0.25 / CONTROL_DT).round() as usize
}

#[derive(Default)]
struct Cell {
    fell: Option<f64>,
    error: Option<String>,
    qp_failures: usize,
    sensed_sq: f64,
    actual_sq: f64,
    samples: usize,
    covered: f64,
    quarter: usize,
    periods: usize,
    substeps: usize,
    control_s: f64,
    world_s: f64,
}

impl Cell {
    fn advance(&mut self, w: &mut World, c: &mut Controller) -> bool {
        let count = periods_at(self.quarter + 1) - self.periods;
        let (start, splits) = (w.time(), w.split_substeps());
        let result = run(w, c, count as f64 * CONTROL_DT);
        self.qp_failures = c.telemetry.qp_failures;
        match result {
            Ok((control, world)) => {
                assert!((w.time() - start - count as f64 * CONTROL_DT).abs() < 1e-9);
                self.control_s += control;
                self.world_s += world;
                self.quarter += 1;
                self.periods += count;
                // Each accepted binary split replaces one substep with two.
                self.substeps += count * (CONTROL_DT / H).ceil() as usize + (w.split_substeps() - splits);
                true
            }
            Err(e) => {
                self.error = Some(e);
                false
            }
        }
    }

    fn track(&mut self, sensed: f64, actual: f64, target: f64) {
        assert!(sensed.is_finite() && actual.is_finite());
        self.sensed_sq += (sensed - target).powi(2);
        self.actual_sq += (actual - target).powi(2);
        self.samples += 1;
    }

    fn report(&self) -> String {
        let rms = |sum: f64| {
            if self.samples == 0 { "n/a".to_owned() } else { format!("{:.4}", (sum / self.samples as f64).sqrt()) }
        };
        let mut text = format!(
            "fall_s={:?} error={:?} qp={} rms_com={} rms_base={} n={} travel_m={:.3}",
            self.fell,
            self.error,
            self.qp_failures,
            rms(self.sensed_sq),
            rms(self.actual_sq),
            self.samples,
            self.covered
        );
        if self.periods > 0 {
            text += &format!(
                " periods={} ctrl_us/period={:.2} world_us/period={:.2} substeps={} world_us/substep={:.2} total_us/substep={:.2}",
                self.periods,
                1e6 * self.control_s / self.periods as f64,
                1e6 * self.world_s / self.periods as f64,
                self.substeps,
                1e6 * self.world_s / self.substeps as f64,
                1e6 * (self.world_s + self.control_s) / self.substeps as f64
            );
        }
        text
    }
}

#[test]
fn sampling_counts_actual_world_substeps_and_keeps_errors_distinct_from_falls() {
    let (mut w, mut c) = settled("g1", None);
    let (start, splits) = (w.time(), w.split_substeps());
    let mut cell = Cell::default();
    for _ in 0..2 {
        assert!(cell.advance(&mut w, &mut c), "{:?}", cell.error);
    }
    assert!((w.time() - start - 0.5).abs() < 1e-9);
    assert_eq!(cell.periods, 125);
    assert_eq!(cell.substeps, 250 + w.split_substeps() - splits);
    assert_eq!(periods_at(16), 1000);
    assert!(cell.report().contains("rms_base=n/a"));
    cell.track(0.25, 0.5, 0.5);
    assert!(cell.report().contains("rms_com=0.2500 rms_base=0.0000"));
    cell.error = Some("incomplete".to_owned());
    assert!(cell.report().contains("fall_s=None error=Some"));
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
    let mut cell = Cell::default();
    let legs = [(0.3, 0.0, 15.0, 3.0), (0.0, 0.5, std::f64::consts::PI, 0.0), (0.0, 0.0, 3.0, 0.0)];
    for (leg, (vx, wz, secs, metres)) in legs.into_iter().enumerate() {
        c.set_base_command(vx, 0.0, wz);
        let mut lt = 0.0;
        while lt < secs - 1e-9 {
            if !cell.advance(&mut w, &mut c) {
                return cell;
            }
            lt += 0.25;
            let (z, tilt) = height_tilt(&mut w, name);
            if cell.fell.is_none() && (z < 0.75 * z0 || tilt > 0.45) {
                cell.fell = Some(cell.periods as f64 * CONTROL_DT);
            }
            let (q, v) = w.owner_state(name).expect("state");
            cell.covered = q[0] - q0[0];
            if leg == 0 && lt > 2.0 {
                cell.track(c.telemetry.com_vel[0], v[0], vx);
            }
            if leg == 0 && cell.covered >= metres {
                break;
            }
        }
    }
    cell
}

/// A sideways impulse on a G1 that has stood 2 s, then 4 s to recover: whether it stays up.
fn push(impulse: f64, sensing: Option<Sensing>) -> Cell {
    let (mut w, mut c) = settled("g1", sensing);
    run(&mut w, &mut c, 2.0).expect("stand");
    let (z0, _) = height_tilt(&mut w, "g1");
    let (q0, mut v) = w.owner_state("g1").expect("state");
    v[1] += impulse / c.mass;
    w.set_owner_velocity("g1", &v).expect("push");
    let mut cell = Cell::default();
    for _ in 0..16 {
        if !cell.advance(&mut w, &mut c) {
            break;
        }
        let (z, tilt) = height_tilt(&mut w, "g1");
        if cell.fell.is_none() && (z <= 0.75 * z0 || tilt >= 0.45) {
            cell.fell = Some(cell.periods as f64 * CONTROL_DT);
        }
        let (q, v) = w.owner_state("g1").expect("state");
        cell.covered = q[1] - q0[1];
        cell.track(c.telemetry.com_vel[1], v[1], 0.0);
    }
    cell
}

/// The sweep: base-velocity noise σ_v ∈ {0.02, 0.05, 0.1} m/s (and none) × delay τ ∈ {0, 10, 30} ms, every other
/// channel exact, over the walking course for the three robots and the G1's 10 and 20 N·s lateral pushes. Prints a
/// row per walk or push with falls, solver errors, QP failures, sensed and actual speed RMS, and timings per
/// control period and per accepted integration substep. Noise levels are assumed.
#[test]
fn sensing_noise_and_delay_sweep() {
    println!(
        "assumed noise, sigma_v m/s, delay ms, RMS m/s (sensed CoM and actual base): forward on course, lateral after push"
    );
    let mut incomplete = Vec::new();
    let mut log = |label: String, cell: Cell| {
        println!("{label} {}", cell.report());
        if cell.error.is_some() || cell.samples == 0 {
            incomplete.push(label);
        }
    };
    for name in ["g1", "optimus", "quad-arm"] {
        let off = course(name, None);
        log(format!("off {name}"), off);
    }
    for impulse in [10.0, 20.0] {
        log(format!("off g1 push {impulse} N s"), push(impulse, None));
    }
    let mut rows = 0;
    for sigma_v in [0.0, 0.02, 0.05, 0.1] {
        for delay_ms in [0.0, 10.0, 30.0] {
            let s = Sensing { seed: 2026, sigma_v, delay_s: delay_ms / 1000.0, ..Sensing::EXACT };
            let label = format!("sigma_v {sigma_v:.2} delay {delay_ms:2.0}");
            for name in ["g1", "optimus", "quad-arm"] {
                let cell = course(name, Some(s));
                if sigma_v == 0.0 && delay_ms == 0.0 {
                    assert!(
                        cell.fell.is_none() && cell.error.is_none(),
                        "{name} failed with exact sensing: {}",
                        cell.report()
                    );
                }
                log(format!("{label} {name}"), cell);
            }
            for impulse in [10.0, 20.0] {
                log(format!("{label} g1 push {impulse} N s"), push(impulse, Some(s)));
            }
            rows += 1;
        }
    }
    assert_eq!(rows, 12);
    assert!(incomplete.is_empty(), "incomplete sweep cells: {incomplete:?}");
}
