//! Offline actuator duty and thermal audit of a world meal shift (frob-kitchen-world-actuator-duty-audit-yhefu).
//!
//! The world has no motor, friction or thermal model. This replays each joint's logged configuration, velocity and
//! delivered torque (web/src/kitchen_actuator_duty_log.ts) through FrankenSim fs-control's drivetrain model
//! ([`DrivetrainSpec::step`] with [`DrivetrainCommand::JointTorque`], the joint's motion prescribed). That model
//! covers the PMSM current and its voltage-circle (back-EMF) envelope, Stribeck friction, transmission compliance,
//! and the lumped winding thermal node with derating. It reports per joint the current, copper heat, winding
//! temperature, envelope saturation and energy.
//!
//! Every preset is a class representative from fs-control (provenance `generic`). None was measured on the kitchen's
//! robots, and each joint's choice of preset is `assumed` (see [`preset_for`]).
//!
//! The two analytic tests always run. The audit itself (`audit_a_logged_shift`) is `#[ignore]`d: run it with
//! `DUTY_LOG_DIR=<dir> cargo test --release --test actuator_duty -- --ignored --nocapture`.

use std::collections::BTreeMap;

use fs_control::drivetrain::{DrivetrainCommand, DrivetrainSpec};

/// A joint's class-representative drivetrain: the fs-control preset's name, the preset, and why it was chosen.
fn preset_for(archetype: &str, joint: &str, effort_nm: f64) -> Option<(&'static str, DrivetrainSpec, &'static str)> {
    let has = |s: &str| joint.contains(s);
    let go2 = || DrivetrainSpec::unitree_go2_qdd_hip_class();
    let shoulder = || DrivetrainSpec::optimus_rotary_shoulder_class();
    let cyclo = || DrivetrainSpec::cycloidal_hip_class();
    match archetype {
        "g1" if has("knee") || has("hip_roll") =>
            Some(("unitree_g1_7520_22_class", DrivetrainSpec::unitree_g1_7520_22_class(), "the G1's 139 N m knee and hip-roll motor")),
        "g1" if has("hip") || joint == "waist_yaw_joint" =>
            Some(("unitree_g1_7520_14_class", DrivetrainSpec::unitree_g1_7520_14_class(), "the G1's 88 N m hip-pitch, hip-yaw and waist-yaw motor")),
        "g1" if effort_nm >= 20.0 =>
            Some(("unitree_go2_qdd_hip_class", go2(), "nearest class (45 N m) to the G1's 25-35 N m joints")),
        "optimus" if has("hip.pitch") || has("knee") || has("ankle") || has("hip.roll") =>
            Some(("cycloidal_hip_class", cyclo(), "largest rotary class (~215 N m); the URDF rates 180-400 N m")),
        "optimus" if effort_nm >= 100.0 =>
            Some(("optimus_rotary_shoulder_class", shoulder(), "Optimus rotary class for its 110-180 N m joints")),
        "optimus" if effort_nm >= 10.0 =>
            Some(("unitree_go2_qdd_hip_class", go2(), "nearest class (45 N m) to Optimus's 20 N m joints")),
        "quad-arm" | "arm-dog" =>
            Some(("unitree_go2_qdd_hip_class", go2(), "quadruped QDD class (45 N m) for the arm-dog's 30-48 N m joints")),
        _ => None,
    }
}

/// The continuous and peak output torques the preset's motor ratings give through its ideal ratio [N m].
fn ratings(spec: &DrivetrainSpec) -> (f64, f64) {
    let n = spec.transmission.ratio();
    let kt = spec.motor.torque_constant_nm_per_a;
    (kt * spec.motor.continuous_current_a * n, kt * spec.motor.peak_current_a * n)
}

#[derive(Debug, Default, Clone)]
struct JointDuty {
    steps: usize,
    time_s: f64,
    tau_sq_s: f64,
    peak_tau_nm: f64,
    over_continuous_s: f64,
    worst_window_rms_nm: f64,
    peak_current_a: f64,
    current_sq_s: f64,
    copper_j: f64,
    electrical_j: f64,
    mechanical_j: f64,
    max_temp_c: f64,
    derated_s: f64,
    voltage_limited_s: f64,
    clipped_s: f64,
    peak_motor_speed_rad_s: f64,
}

/// One joint's replay through its drivetrain, carrying the winding temperature across world rebuilds.
struct Replay {
    spec: DrivetrainSpec,
    continuous_nm: f64,
    state: Option<fs_control::drivetrain::DrivetrainState>,
    temp_k: Option<f64>,
    duty: JointDuty,
    /// The thermal time constant's window of (dt, τ²) for the worst-window RMS torque.
    window: std::collections::VecDeque<(f64, f64)>,
    window_s: f64,
    window_sq_s: f64,
}

impl Replay {
    fn new(spec: DrivetrainSpec) -> Self {
        let continuous_nm = ratings(&spec).0;
        Self { spec, continuous_nm, state: None, temp_k: None, duty: JointDuty { max_temp_c: f64::NEG_INFINITY,
            ..JointDuty::default() }, window: Default::default(), window_s: 0.0, window_sq_s: 0.0 }
    }

    /// A world rebuild: the mechanical state restarts from the logged motion, the winding keeps its heat.
    fn rebuild(&mut self) {
        self.temp_k = self.state.map(|s| s.winding_temp_k);
        self.state = None;
    }

    fn step(&mut self, dt: f64, q: f64, qd: f64, tau: f64) {
        if dt.is_nan() || dt <= 0.0 || ![q, qd, tau].iter().all(|x| x.is_finite()) {
            return;
        }
        let state = match self.state {
            Some(s) => s,
            None => {
                let mut s = self.spec.initial_state(q, qd).expect("initial state");
                if let Some(t) = self.temp_k {
                    s.winding_temp_k = t;
                }
                s
            }
        };
        let (next, r) = self.spec.step(&state, DrivetrainCommand::JointTorque(tau), q, qd, dt).expect("drivetrain step");
        self.state = Some(next);
        let d = &mut self.duty;
        d.steps += 1;
        d.time_s += dt;
        d.tau_sq_s += tau * tau * dt;
        d.peak_tau_nm = d.peak_tau_nm.max(tau.abs());
        if tau.abs() > self.continuous_nm {
            d.over_continuous_s += dt;
        }
        d.peak_current_a = d.peak_current_a.max(r.motor_current_a.abs());
        d.current_sq_s += r.motor_current_a * r.motor_current_a * dt;
        d.copper_j += r.copper_loss_j;
        d.electrical_j += r.electrical_input_j;
        d.mechanical_j += r.output_mechanical_work_j;
        d.max_temp_c = d.max_temp_c.max(next.winding_temp_k - 273.15);
        if r.thermal_derating_factor < 1.0 {
            d.derated_s += dt;
        }
        if r.voltage_limited {
            d.voltage_limited_s += dt;
        }
        if r.ratcheting_or_overload_clipped {
            d.clipped_s += dt;
        }
        d.peak_motor_speed_rad_s = d.peak_motor_speed_rad_s.max(next.motor_vel_rad_s.abs());
        let tau_th = self.spec.motor.r_th_k_per_w * self.spec.motor.c_th_j_per_k;
        self.window.push_back((dt, tau * tau));
        self.window_s += dt;
        self.window_sq_s += tau * tau * dt;
        while self.window_s > tau_th {
            let (w, sq) = self.window.pop_front().expect("window");
            self.window_s -= w;
            self.window_sq_s -= sq * w;
        }
        if self.window_s >= 0.999 * tau_th {
            d.worst_window_rms_nm = d.worst_window_rms_nm.max((self.window_sq_s.max(0.0) / self.window_s).sqrt());
        }
    }
}

/// The analytic first-order lag a stalled winding follows with temperature-independent resistance and flux:
/// T(t) = T_amb + R_th R I² (1 − e^(−t / (R_th C_th))), with I = τ / (N K_t) (`JointTorque` asks the motor for
/// τ / N, no efficiency, and this preset has no d-axis saliency).
#[test]
fn a_stalled_joint_heats_as_the_analytic_first_order_lag() {
    let mut spec = DrivetrainSpec::unitree_g1_qdd_knee_class();
    spec.motor.copper_alpha_per_k = 0.0;
    spec.motor.magnet_alpha_per_k = 0.0;
    // No torque-constant roll-off: with the preset's 140 A saturation knee, 11.5 A needs 0.34 % more current.
    spec.motor.magnetic_saturation_current_a = 1.0e9;
    let m = spec.motor;
    let (tau, n) = (15.0, spec.transmission.ratio());
    let current = tau / (n * m.torque_constant_nm_per_a);
    let power = m.phase_resistance_ohm * current * current;
    let tau_th = m.r_th_k_per_w * m.c_th_j_per_k;
    let mut replay = Replay::new(spec);
    let dt = 1.0 / 30.0;
    let mut t = 0.0;
    let mut worst_rel: f64 = 0.0;
    for k in 1..=30 * 900 {
        replay.step(dt, 0.4, 0.0, tau);
        t = k as f64 * dt;
        let analytic = m.t_amb_k + m.r_th_k_per_w * power * (1.0 - (-t / tau_th).exp());
        let got = replay.state.expect("state").winding_temp_k;
        let rise = analytic - m.t_amb_k;
        if rise > 1.0 {
            worst_rel = worst_rel.max((got - analytic).abs() / rise);
        }
    }
    let got_current = replay.state.expect("state").motor_current_a;
    println!("stall: I = {got_current:.6} A (analytic {current:.6}), P = {power:.4} W, tau_th = {tau_th} s, \
        T(900 s) = {:.4} K, worst relative rise error {worst_rel:.2e}", replay.state.expect("state").winding_temp_k);
    assert!((got_current - current).abs() <= 1e-3 * current, "{got_current} vs {current}");
    assert!(worst_rel < 1e-2, "temperature rise off the analytic lag by {worst_rel}");
    // Copper heat over the run: R I² t.
    assert!((replay.duty.copper_j - power * t).abs() <= 1e-2 * power * t, "{} vs {}", replay.duty.copper_j, power * t);
    // The thermal-window RMS torque of a constant torque is that torque.
    assert!((replay.duty.worst_window_rms_nm - tau).abs() < 1e-9);
}

/// Below the preset's base speed the voltage circle never binds; well above it, a held torque must be voltage-limited
/// (the back-EMF alone exceeds the bus).
#[test]
fn the_back_emf_envelope_binds_only_above_base_speed() {
    let spec = DrivetrainSpec::unitree_g1_qdd_knee_class();
    let n = spec.transmission.ratio();
    let base_motor_speed = spec.motor.bus_voltage_v / spec.motor.back_emf_v_s_per_rad;
    for (speed_fraction, expect_limited) in [(0.2, false), (2.0, true)] {
        let mut replay = Replay::new(spec);
        let qd = speed_fraction * base_motor_speed / n;
        let mut q = 0.0;
        let dt = 1.0 / 30.0;
        for _ in 0..90 {
            q += qd * dt;
            replay.step(dt, q, qd, 30.0);
        }
        let limited = replay.duty.voltage_limited_s > 0.0;
        println!("speed {speed_fraction} x base ({qd:.2} rad/s out): voltage-limited {:.3} s", replay.duty.voltage_limited_s);
        assert_eq!(limited, expect_limited, "speed fraction {speed_fraction}");
    }
}

/// The `"key":` value of a flat JSON object the logger wrote: a string or an array of strings or numbers.
fn json_field<'a>(json: &'a str, key: &str) -> &'a str {
    let at = json.find(&format!("\"{key}\":")).unwrap_or_else(|| panic!("{key} missing")) + key.len() + 3;
    let rest = &json[at..];
    let end = if rest.starts_with('[') { rest.find(']').expect("array end") + 1 }
        else if let Some(text) = rest.strip_prefix('"') { text.find('"').expect("string end") + 2 }
        else { rest.find([',', '}']).expect("value end") };
    &rest[..end]
}

fn json_strings(v: &str) -> Vec<String> {
    v.trim_matches(['[', ']']).split(',').filter(|s| !s.is_empty()).map(|s| s.trim().trim_matches('"').to_owned()).collect()
}

/// One robot's joints across its world builds, with each joint's replay (None without a class preset).
struct RobotLog {
    archetype: String,
    joints: Vec<String>,
    effort: Vec<f64>,
    replays: Vec<Option<Replay>>,
    presets: Vec<&'static str>,
    why: Vec<&'static str>,
}

#[test]
#[ignore = "needs DUTY_LOG_DIR, a world shift logged by web/src/kitchen_actuator_duty_log.ts"]
fn audit_a_logged_shift() {
    let dir = std::env::var("DUTY_LOG_DIR").expect("DUTY_LOG_DIR");
    let mut files: Vec<_> = std::fs::read_dir(&dir).expect("log dir").filter_map(|e| e.ok())
        .map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")).collect();
    // Robot id, then build number.
    files.sort_by_key(|p| {
        let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_owned();
        let (id, n) = stem.rsplit_once('.').unwrap_or((&stem, "0"));
        (id.to_owned(), n.parse::<u32>().unwrap_or(0))
    });
    let mut robots: BTreeMap<String, RobotLog> = BTreeMap::new();
    for meta_path in files {
        let meta = std::fs::read_to_string(&meta_path).expect("meta");
        let robot = json_field(&meta, "robot").trim_matches('"').to_owned();
        let archetype = json_field(&meta, "archetype").trim_matches('"').to_owned();
        let joints = json_strings(json_field(&meta, "joints"));
        let effort: Vec<f64> = json_strings(json_field(&meta, "effortNm")).iter().map(|s| s.parse().expect("effort")).collect();
        let entry = robots.entry(robot.clone()).or_insert_with(|| {
            let mut replays = Vec::new();
            let (mut names, mut why) = (Vec::new(), Vec::new());
            for (j, e) in joints.iter().zip(&effort) {
                match preset_for(&archetype, j, *e) {
                    Some((name, spec, reason)) => { replays.push(Some(Replay::new(spec))); names.push(name); why.push(reason); }
                    None => { replays.push(None); names.push("none"); why.push("no class preset; ratios only"); }
                }
            }
            RobotLog { archetype: archetype.clone(), joints: joints.clone(), effort: effort.clone(), replays, presets: names, why }
        });
        assert_eq!(entry.joints, joints, "{robot}: joints changed between builds");
        for r in entry.replays.iter_mut().flatten() {
            r.rebuild();
        }
        let bytes = std::fs::read(meta_path.with_extension("f32")).expect("rows");
        let width = 2 + 5 * joints.len();
        let rows = bytes.len() / (4 * width);
        let f = |i: usize| f32::from_le_bytes(bytes[4 * i..4 * i + 4].try_into().expect("4 bytes")) as f64;
        let replays = &mut entry.replays;
        std::thread::scope(|scope| {
            let chunk = replays.len().div_ceil(8).max(1);
            for (c, part) in replays.chunks_mut(chunk).enumerate() {
                let f = &f;
                scope.spawn(move || {
                    for (i, replay) in part.iter_mut().enumerate() {
                        let Some(replay) = replay.as_mut() else { continue };
                        let k = c * chunk + i;
                        for row in 0..rows {
                            let o = row * width;
                            let dt = f(o + 1);
                            let b = o + 2 + 5 * k;
                            replay.step(dt, f(b), f(b + 1), f(b + 2));
                        }
                    }
                });
            }
        });
        println!("replayed {} rows of {robot} ({archetype}) from {}", rows, meta_path.display());
    }
    // Ratios for every joint (from the rows) and the drivetrain replay where a preset applies, one JSON line each.
    for (robot, RobotLog { archetype, joints, effort, replays, presets: names, why }) in &robots {
        for (k, joint) in joints.iter().enumerate() {
            let Some(r) = &replays[k] else {
                println!("{{\"robot\":\"{robot}\",\"archetype\":\"{archetype}\",\"joint\":\"{joint}\",\"effortNm\":{},\"preset\":\"none\",\"why\":\"{}\"}}",
                    effort[k], why[k]);
                continue;
            };
            let d = &r.duty;
            let (cont, peak) = ratings(&r.spec);
            let rms = (d.tau_sq_s / d.time_s.max(1e-12)).sqrt();
            println!(
                "{{\"robot\":\"{robot}\",\"archetype\":\"{archetype}\",\"joint\":\"{joint}\",\"effortNm\":{},\"preset\":\"{}\",\
                \"presetProvenance\":\"generic\",\"mapping\":\"assumed: {}\",\"continuousNm\":{cont:.2},\"peakNm\":{peak:.2},\
                \"timeS\":{:.1},\"rmsNm\":{rms:.3},\"rmsOverContinuous\":{:.4},\"worstThermalWindowRmsNm\":{:.3},\
                \"worstWindowOverContinuous\":{:.4},\"peakTauNm\":{:.3},\"peakOverPresetPeak\":{:.4},\"peakOverEffort\":{:.4},\
                \"overContinuousS\":{:.2},\"peakCurrentA\":{:.3},\"rmsCurrentA\":{:.3},\"copperJ\":{:.1},\"electricalJ\":{:.1},\
                \"mechanicalJ\":{:.1},\"maxWindingC\":{:.2},\"deratedS\":{:.2},\"voltageLimitedS\":{:.2},\"clippedS\":{:.2},\
                \"peakMotorSpeedRadS\":{:.2}}}",
                effort[k], names[k], why[k], d.time_s, rms / cont, d.worst_window_rms_nm, d.worst_window_rms_nm / cont,
                d.peak_tau_nm, d.peak_tau_nm / peak, d.peak_tau_nm / effort[k].max(1e-12), d.over_continuous_s,
                d.peak_current_a, (d.current_sq_s / d.time_s.max(1e-12)).sqrt(), d.copper_j, d.electrical_j,
                d.mechanical_j, d.max_temp_c, d.derated_s, d.voltage_limited_s, d.clipped_s, d.peak_motor_speed_rad_s,
            );
        }
    }
}
