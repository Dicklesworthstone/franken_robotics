//! Does the adopted engine obey known physics (RC2-12)?
//!
//! Each law runs small scenes through [`RefereeScene`] and compares one measured number with a closed
//! form anyone can derive. Allowances live in `registries/contact_profiles.toml`, beside the profiles
//! and the laws each profile fails.
//!
//! - `cargo test -p frob-fsim --test engine_truth` runs every law under the registry's default
//!   profile at its step, and checks that profile's `failing_laws` both ways.
//! - With `FROB_ENGINE_TRUTH_PROFILES=1` each law also runs under every profile at that profile's
//!   step and at the 0.5 ms of robots with motors, and every profile's `failing_laws` and
//!   `fine_failing_laws` are checked.
//! - With `FROB_ENGINE_TRUTH_FULL=1` each law also runs under every profile at 2, 1, 0.5 and
//!   0.25 ms, and every profile's two lists are checked.
//! - Every run prints one `engine-truth` line per law, profile and step.
//! - `control_*` tests plant a known defect (the pyramidal cone, a sharp edge, gravity 9.0, friction
//!   reported 10 % low) and require a law to catch it.
//!
//! The scenes give the engine its own contact geometry, and each closed form uses that geometry: a
//! box on a plane rests on its four corners, so the spinning box and the box-shaped belts are
//! expected to stop and turn as four-corner contacts do. A real belt loaded along its length turns
//! about twice as fast; that is a modelling choice of a scene, not a law of the engine.

#![forbid(unsafe_code)]
#![allow(clippy::print_stderr)] // each measurement prints one `engine-truth` line to the test log

use std::fmt::Write as _;

use frob_fsim::referee::Rational;
use frob_fsim::referee::profile::{ContactProfile, ContactProfiles, FINE_STEP, LawRow};
use frob_fsim::referee::scene::{FrictionCone, RefereeScene, SceneOptions};

const G: f64 = 9.81;
/// Steps of the full sweep: 2, 1, 0.5 and 0.25 ms.
const STEPS: [Rational; 4] = [
    Rational::from_raw(1, 500),
    Rational::from_raw(1, 1000),
    Rational::from_raw(1, 2000),
    Rational::from_raw(1, 4000),
];

// ---------------------------------------------------------------------------------------------
// Measures and verdicts
// ---------------------------------------------------------------------------------------------

/// One measured number against its closed form, in the unit of the law's registry row.
#[derive(Debug, Clone, Copy)]
struct Measure {
    law: &'static str,
    measured: f64,
    expected: f64,
}

fn row(law: &str) -> &'static LawRow {
    ContactProfiles::builtin()
        .law(law)
        .unwrap_or_else(|| panic!("law `{law}` has no row in the registry"))
}

/// Largest accepted difference: `%` is relative to the expected value, any other unit absolute.
fn allowed(row: &LawRow, expected: f64) -> f64 {
    if row.unit == "%" {
        row.allowance / 100.0 * expected.abs()
    } else {
        row.allowance
    }
}

impl Measure {
    fn passes(&self) -> bool {
        let row = row(self.law);
        (self.measured - self.expected).abs() <= allowed(row, self.expected)
    }

    fn line(&self, profile: &ContactProfile) -> String {
        let row = row(self.law);
        format!(
            "engine-truth law={} profile={} step={}/{} measured={:.6} expected={:.6} allowed={:.6} unit={} verdict={}",
            self.law,
            profile.name,
            profile.step.num(),
            profile.step.den(),
            self.measured,
            self.expected,
            allowed(row, self.expected),
            row.unit,
            if self.passes() { "pass" } else { "fail" }
        )
    }
}

/// What a law's scenes are given. Controls set one field wrong on purpose.
#[derive(Debug, Clone)]
struct Setup {
    profile: ContactProfile,
    /// Gravity the scenes get; every closed form uses [`G`].
    gravity: f64,
    /// Friction the scenes get, as a share of the friction every closed form uses.
    friction_scale: f64,
    /// Build lips with a sharp edge instead of the profile's edge radius.
    sharp_edges: bool,
}

impl Setup {
    fn true_to(profile: ContactProfile) -> Self {
        Self {
            profile,
            gravity: G,
            friction_scale: 1.0,
            sharp_edges: false,
        }
    }

    fn mu(&self, mu: f64) -> f64 {
        mu * self.friction_scale
    }

    fn edge_radius_m(&self) -> f64 {
        if self.sharp_edges {
            0.0
        } else {
            self.profile.min_edge_radius_m
        }
    }

    /// Gravity of a plane tilted by `degrees` about the y axis, downhill along +x.
    fn gravity_xml(&self, degrees: f64) -> String {
        let a = degrees.to_radians();
        format!("{} 0 {}", self.gravity * a.sin(), -self.gravity * a.cos())
    }
}

type Law = fn(&Setup) -> Vec<Measure>;

/// Every law family, by the registry's law ids it produces.
const FAMILIES: &[(&str, Law, &[&str])] = &[
    (
        "free motion",
        free_motion,
        &["free-fall", "projectile", "momentum", "pendulum-amplitude"],
    ),
    (
        "rest",
        rest,
        &["rest.weight", "rest.stack-force", "rest.stack-height"],
    ),
    (
        "sliding",
        sliding,
        &[
            "friction.stop-0",
            "friction.stop-22.5",
            "friction.stop-45",
            "friction.bend-22.5",
            "friction.lift-off",
        ],
    ),
    (
        "slope",
        slope,
        &["slope.slide", "slope.hold", "slope.creep"],
    ),
    ("spin", spin, &["spin.square", "spin.long"]),
    ("roll", roll, &["roll.cylinder"]),
    (
        "lip",
        lip,
        &["lip.front-0.4", "lip.front-0.7", "lip.front-1.0"],
    ),
    ("track", track, &["track.straight", "track.turn"]),
    (
        "joints",
        joints,
        &["joint.spring-period", "joint.spring-damping", "joint.gear"],
    ),
    ("impact", impact, &["impact.no-gain"]),
    ("balance", balance, &["balance.tip"]),
];

fn switched_on(name: &str) -> bool {
    std::env::var(name).is_ok_and(|v| v == "1")
}

/// Run one family under the default profile, and under every profile at its own step and the fine one
/// (`FROB_ENGINE_TRUTH_PROFILES=1`) or at every step (`FROB_ENGINE_TRUTH_FULL=1`). Each profile's
/// `failing_laws` must be exactly the laws of this family it fails at its own step, and its
/// `fine_failing_laws` those at the fine step.
fn check_family(name: &str) {
    let (_, law, ids) = FAMILIES
        .iter()
        .find(|(n, ..)| *n == name)
        .unwrap_or_else(|| panic!("no family `{name}`"));
    let registry = ContactProfiles::builtin();
    let mut runs = vec![registry.default_row().profile.clone()];
    let (full, profiles) = (
        switched_on("FROB_ENGINE_TRUTH_FULL"),
        switched_on("FROB_ENGINE_TRUTH_PROFILES"),
    );
    if full || profiles {
        for row in &registry.profiles {
            let steps = if full {
                STEPS.to_vec()
            } else {
                vec![row.profile.step, FINE_STEP]
            };
            for step in steps {
                if step == row.profile.step && row.profile.name == registry.default {
                    continue;
                }
                let profile = ContactProfile {
                    step,
                    ..row.profile.clone()
                };
                runs.push(profile);
            }
        }
    }
    let mut wrong = String::new();
    for profile in runs {
        let measures = law(&Setup::true_to(profile.clone()));
        let produced: Vec<_> = measures.iter().map(|m| m.law).collect();
        assert_eq!(&produced, ids, "family `{name}` produced other laws");
        let row = registry.get(&profile.name);
        let row = row.expect("profiles come from the registry");
        let listed = if profile.step == row.profile.step {
            Some(&row.failing_laws)
        } else if profile.step == FINE_STEP {
            row.fine_failing_laws.as_ref()
        } else {
            None
        };
        for m in &measures {
            eprintln!("{}", m.line(&profile));
            let Some(listed) = listed else { continue };
            let expected_to_fail = listed.iter().any(|l| l == m.law);
            if m.passes() == expected_to_fail {
                let _ = writeln!(
                    wrong,
                    "{}: the registry says it {} under `{}`",
                    m.line(&profile),
                    if expected_to_fail { "fails" } else { "passes" },
                    profile.name
                );
            }
        }
    }
    assert!(wrong.is_empty(), "registry and battery disagree:\n{wrong}");
}

// ---------------------------------------------------------------------------------------------
// Running scenes
// ---------------------------------------------------------------------------------------------

struct Sim {
    scene: RefereeScene,
    h: Rational,
    dt: f64,
    time: f64,
}

impl Sim {
    fn load(xml: &str, setup: &Setup) -> Self {
        let options = SceneOptions {
            profile: setup.profile.clone(),
            ..SceneOptions::default()
        };
        let scene =
            RefereeScene::from_mjcf(xml, &options).unwrap_or_else(|e| panic!("load: {e}\n{xml}"));
        let h = setup.profile.step;
        Self {
            scene,
            h,
            dt: setup.profile.step_s(),
            time: 0.0,
        }
    }

    fn key(mut self, name: &str) -> Self {
        self.scene
            .apply_keyframe(name)
            .unwrap_or_else(|e| panic!("keyframe {name}: {e}"));
        self
    }

    fn step(&mut self, control: &[f64]) {
        self.scene
            .step(control, self.h)
            .unwrap_or_else(|e| panic!("step at {} s: {e}", self.time));
        self.time += self.dt;
    }

    /// Steps covering `seconds`, calling `each` after every one.
    fn run_with(&mut self, control: &[f64], seconds: f64, mut each: impl FnMut(&mut Self)) {
        for _ in 0..(seconds / self.dt).round() as usize {
            self.step(control);
            each(self);
        }
    }

    fn run(&mut self, control: &[f64], seconds: f64) {
        self.run_with(control, seconds, |_| ());
    }

    /// Step for up to `seconds`, stopping after the first step at which `done` is true.
    fn run_until(
        &mut self,
        control: &[f64],
        seconds: f64,
        mut done: impl FnMut(&mut Self) -> bool,
    ) {
        for _ in 0..(seconds / self.dt).round() as usize {
            self.step(control);
            if done(self) {
                return;
            }
        }
    }

    fn pos(&mut self, body: &str) -> [f64; 3] {
        self.motion(body).position_m
    }

    fn motion(&mut self, body: &str) -> frob_fsim::referee::scene::LinkMotion {
        self.scene
            .link_motion(body)
            .unwrap_or_else(|e| panic!("{body}: {e}"))
    }

    /// Tilt of a body's z axis from the world's, in degrees.
    fn tilt_deg(&mut self, body: &str) -> f64 {
        let [_, x, y, _] = self.motion(body).quat_wxyz;
        (1.0 - 2.0 * (x * x + y * y))
            .clamp(-1.0, 1.0)
            .acos()
            .to_degrees()
    }

    fn q(&self) -> Vec<f64> {
        self.scene.state().q
    }
}

/// A scene: `<option>` with the given gravity, a world body and optional actuators and keyframes.
fn mjcf(gravity: &str, world: &str, rest: &str) -> String {
    format!(
        r#"<mujoco><compiler angle="radian"/><option timestep="0.002" gravity="{gravity}"/>
        <worldbody>{world}</worldbody>{rest}</mujoco>"#
    )
}

fn floor(mu: f64) -> String {
    format!(r#"<geom name="floor" type="plane" size="0 0 1" friction="{mu} 0 0"/>"#)
}

/// A free box named `box` with half sizes `half`, its centre at height `z`.
fn free_box(half: [f64; 3], mass: f64, mu: f64, z: f64) -> String {
    format!(
        r#"<body name="box" pos="0 0 {z}"><freejoint/>
          <geom type="box" size="{} {} {}" mass="{mass}" friction="{mu} 0 0"/></body>"#,
        half[0], half[1], half[2]
    )
}

/// Height at which a free box comes to rest on a level floor under this setup.
fn rest_height(setup: &Setup, half: [f64; 3], mass: f64, mu: f64) -> f64 {
    let xml = mjcf(
        &setup.gravity_xml(0.0),
        &(floor(mu) + &free_box(half, mass, mu, half[2] + 0.001)),
        "",
    );
    let mut sim = Sim::load(&xml, setup);
    sim.run(&[], 1.0);
    sim.pos("box")[2]
}

/// A box resting on a level floor, given a launch velocity by keyframe `go`.
fn launched_box(setup: &Setup, half: [f64; 3], mass: f64, mu: f64, qvel: [f64; 6]) -> Sim {
    let z = rest_height(setup, half, mass, mu);
    let key = format!(
        r#"<keyframe><key name="go" qpos="0 0 {z} 1 0 0 0" qvel="{}"/></keyframe>"#,
        join(&qvel)
    );
    let xml = mjcf(
        &setup.gravity_xml(0.0),
        &(floor(mu) + &free_box(half, mass, mu, z)),
        &key,
    );
    Sim::load(&xml, setup).key("go")
}

fn join(values: &[f64]) -> String {
    values
        .iter()
        .map(f64::to_string)
        .collect::<Vec<_>>()
        .join(" ")
}

// ---------------------------------------------------------------------------------------------
// Judges: numbers from trajectories (unit-tested below on hand-made ones)
// ---------------------------------------------------------------------------------------------

/// Least-squares slope of `ys` over `ts`.
fn slope_of(ts: &[f64], ys: &[f64]) -> f64 {
    let n = ts.len() as f64;
    let (mt, my) = (ts.iter().sum::<f64>() / n, ys.iter().sum::<f64>() / n);
    let num: f64 = ts.iter().zip(ys).map(|(t, y)| (t - mt) * (y - my)).sum();
    let den: f64 = ts.iter().map(|t| (t - mt) * (t - mt)).sum();
    num / den
}

/// Times at which `ys` crosses `level` going in `rising` direction, interpolated.
fn crossings(ts: &[f64], ys: &[f64], level: f64, rising: bool) -> Vec<f64> {
    let mut out = Vec::new();
    for i in 1..ys.len() {
        let (a, b) = (ys[i - 1] - level, ys[i] - level);
        let crossed = if rising {
            a < 0.0 && b >= 0.0
        } else {
            a > 0.0 && b <= 0.0
        };
        if crossed {
            out.push(ts[i - 1] + (ts[i] - ts[i - 1]) * a / (a - b));
        }
    }
    out
}

/// Mean period from the upward zero crossings.
fn period_of(ts: &[f64], ys: &[f64]) -> f64 {
    let up = crossings(ts, ys, 0.0, true);
    assert!(up.len() >= 2, "fewer than two periods");
    (up[up.len() - 1] - up[0]) / (up.len() - 1) as f64
}

/// Damping ratio from the logarithmic decrement of successive positive peaks.
fn damping_ratio_of(ys: &[f64]) -> f64 {
    let peaks: Vec<f64> = (1..ys.len() - 1)
        .filter(|&i| ys[i] > 0.0 && ys[i] >= ys[i - 1] && ys[i] > ys[i + 1])
        .map(|i| ys[i])
        .collect();
    assert!(peaks.len() >= 3, "fewer than three peaks");
    let n = (peaks.len() - 1) as f64;
    let delta = (peaks[0] / peaks[peaks.len() - 1]).ln() / n;
    delta / (4.0 * std::f64::consts::PI.powi(2) + delta * delta).sqrt()
}

/// Time to stop from the starting rate, by the mean deceleration between 80 % and 20 % of it.
fn stop_time_of(ts: &[f64], ws: &[f64]) -> f64 {
    let w0 = ws[0];
    let t80 = crossings(ts, ws, 0.8 * w0, false)[0];
    let t20 = crossings(ts, ws, 0.2 * w0, false)[0];
    let decel = 0.6 * w0 / (t20 - t80);
    w0 / decel
}

/// The threshold of a property that holds below it: the midpoint between the largest grid value
/// at which `held` is true and the next one. Outside the grid, half a spacing beyond its end.
fn threshold_of(grid: &[f64], held: &[bool]) -> f64 {
    let spacing = grid[1] - grid[0];
    match held.iter().rposition(|&h| h) {
        None => grid[0] - spacing / 2.0,
        Some(i) if i + 1 == grid.len() => grid[i] + spacing / 2.0,
        Some(i) => (grid[i] + grid[i + 1]) / 2.0,
    }
}

/// [`threshold_of`] found by bisection: `holds` runs at ceil(log2(n + 1)) grid values instead of
/// all n. It equals the full grid's answer when the property holds below a threshold and fails above
/// it, as climbing a lip and staying upright on a slope do.
fn threshold_by_bisection(grid: &[f64], mut holds: impl FnMut(f64) -> bool) -> f64 {
    let (mut lo, mut hi) = (0, grid.len());
    while lo < hi {
        let mid = (lo + hi) / 2;
        if holds(grid[mid]) {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    let held: Vec<bool> = (0..grid.len()).map(|i| i < lo).collect();
    threshold_of(grid, &held)
}

// ---------------------------------------------------------------------------------------------
// a. Free motion
// ---------------------------------------------------------------------------------------------

fn free_motion(s: &Setup) -> Vec<Measure> {
    // Free fall from rest for 1 s, no floor.
    let ball = r#"<body name="ball" pos="0 0 10"><freejoint/>
        <geom type="sphere" size="0.05" mass="1"/></body>"#;
    let mut sim = Sim::load(&mjcf(&s.gravity_xml(0.0), ball, ""), s);
    sim.run(&[], 1.0);
    let fall = Measure {
        law: "free-fall",
        measured: 10.0 - sim.pos("ball")[2],
        expected: 0.5 * G,
    };

    // Projectile at (3, 0, 4) m/s: back at its starting height after 2 vz / g, 2 vx vz / g away.
    let key = r#"<keyframe><key name="go" qpos="0 0 0 1 0 0 0" qvel="3 0 4 0 0 0"/></keyframe>"#;
    let ball0 = ball.replace(r#"pos="0 0 10""#, r#"pos="0 0 0""#);
    let mut sim = Sim::load(&mjcf(&s.gravity_xml(0.0), &ball0, key), s).key("go");
    let (mut last, mut range) = ([0.0; 3], f64::NAN);
    sim.run_with(&[], 1.5, |sim| {
        let p = sim.pos("ball");
        if range.is_nan() && last[2] > 0.0 && p[2] <= 0.0 {
            range = last[0] + (p[0] - last[0]) * last[2] / (last[2] - p[2]);
        }
        last = p;
    });
    let projectile = Measure {
        law: "projectile",
        measured: range,
        expected: 2.0 * 3.0 * 4.0 / G,
    };

    // Two bodies joined by a hinge, without gravity: the total linear momentum never changes.
    let pair = r#"<body name="a" pos="0 0 1"><freejoint/>
          <inertial pos="0 0 0" mass="2" diaginertia="0.02 0.03 0.04"/>
          <body name="b" pos="0.3 0 0"><joint name="j" type="hinge" axis="0 0.6 0.8"/>
            <inertial pos="0 0 0" mass="1" diaginertia="0.01 0.01 0.02"/></body></body>"#;
    let key = r#"<keyframe><key name="go" qpos="0 0 1 1 0 0 0 0" qvel="1 0.5 -0.2 0.3 -0.4 2 3"/></keyframe>"#;
    let mut sim = Sim::load(&mjcf("0 0 0", pair, key), s).key("go");
    let momentum = |sim: &mut Sim| {
        let (a, b) = (sim.motion("a").linear_m_s, sim.motion("b").linear_m_s);
        [0, 1, 2].map(|i| 2.0 * a[i] + b[i])
    };
    let p0 = momentum(&mut sim);
    sim.run(&[], 2.0);
    let p1 = momentum(&mut sim);
    let drift = (0..3).map(|i| (p1[i] - p0[i]).powi(2)).sum::<f64>().sqrt();
    let momentum = Measure {
        law: "momentum",
        measured: drift,
        expected: 0.0,
    };

    // A frictionless pendulum released at 1 rad swings back to 1 rad ten seconds later.
    let pendulum = r#"<body name="p" pos="0 0 2"><joint name="swing" type="hinge" axis="0 1 0"/>
          <inertial pos="0 0 -0.5" mass="1" diaginertia="1e-6 1e-6 1e-6"/></body>"#;
    let key = r#"<keyframe><key name="go" qpos="1"/></keyframe>"#;
    let mut sim = Sim::load(&mjcf(&s.gravity_xml(0.0), pendulum, key), s).key("go");
    sim.run(&[], 9.0);
    let mut amplitude = 0.0_f64;
    sim.run_with(&[], 1.0, |sim| amplitude = amplitude.max(sim.q()[0].abs()));
    let pendulum = Measure {
        law: "pendulum-amplitude",
        measured: amplitude,
        expected: 1.0,
    };
    vec![fall, projectile, momentum, pendulum]
}

// ---------------------------------------------------------------------------------------------
// b. Rest
// ---------------------------------------------------------------------------------------------

/// Floor force averaged over 0.2 s, after `settle` seconds.
fn settled_support(sim: &mut Sim, settle: f64) -> f64 {
    sim.run(&[], settle);
    let mut sum = 0.0;
    let n = (0.2 / sim.dt).round();
    sim.run_with(&[], 0.2, |sim| sum += sim.scene.support_force_n()[2]);
    sum / n
}

fn rest(s: &Setup) -> Vec<Measure> {
    let half = [0.1, 0.1, 0.05];
    let one = mjcf(
        &s.gravity_xml(0.0),
        &(floor(0.6) + &free_box(half, 2.0, 0.6, 0.051)),
        "",
    );
    let mut sim = Sim::load(&one, s);
    let weight = Measure {
        law: "rest.weight",
        measured: settled_support(&mut sim, 2.0),
        expected: 2.0 * G,
    };

    let mut world = floor(0.6);
    for (i, name) in ["low", "mid", "top"].iter().enumerate() {
        let z = 0.05 + 0.101 * i as f64 + 0.001;
        let _ = write!(
            world,
            r#"<body name="{name}" pos="0 0 {z}"><freejoint/>
              <geom type="box" size="0.1 0.1 0.05" mass="1" friction="0.6 0 0"/></body>"#
        );
    }
    let mut sim = Sim::load(&mjcf(&s.gravity_xml(0.0), &world, ""), s);
    let force = settled_support(&mut sim, 3.0);
    let top = sim.pos("top")[2];
    vec![
        weight,
        Measure {
            law: "rest.stack-force",
            measured: force,
            expected: 3.0 * G,
        },
        Measure {
            law: "rest.stack-height",
            measured: top,
            expected: 0.25,
        },
    ]
}

// ---------------------------------------------------------------------------------------------
// c. Friction
// ---------------------------------------------------------------------------------------------

/// A 2 kg box launched at 2 m/s along `degrees` on a floor with friction 0.8: distance in m, bend
/// of the path in degrees, and largest rise above the resting height in mm.
fn slide(s: &Setup, degrees: f64) -> (f64, f64, f64) {
    let half = [0.1, 0.1, 0.05];
    let a = degrees.to_radians();
    let mut sim = launched_box(
        s,
        half,
        2.0,
        s.mu(0.8),
        [2.0 * a.cos(), 2.0 * a.sin(), 0.0, 0.0, 0.0, 0.0],
    );
    let start = sim.pos("box");
    let mut rise = 0.0_f64;
    sim.run_with(&[], 0.8, |sim| {
        rise = rise.max(sim.pos("box")[2] - start[2])
    });
    let p = sim.pos("box");
    let (dx, dy) = (p[0] - start[0], p[1] - start[1]);
    (
        dx.hypot(dy),
        dy.atan2(dx).to_degrees() - degrees,
        rise * 1e3,
    )
}

fn sliding(s: &Setup) -> Vec<Measure> {
    let expected = 2.0_f64.powi(2) / (2.0 * 0.8 * G);
    let (d0, _, _) = slide(s, 0.0);
    let (d22, bend, _) = slide(s, 22.5);
    let (d45, _, rise) = slide(s, 45.0);
    let stop = |law, measured| Measure {
        law,
        measured,
        expected,
    };
    vec![
        stop("friction.stop-0", d0),
        stop("friction.stop-22.5", d22),
        stop("friction.stop-45", d45),
        Measure {
            law: "friction.bend-22.5",
            measured: bend,
            expected: 0.0,
        },
        Measure {
            law: "friction.lift-off",
            measured: rise,
            expected: 0.0,
        },
    ]
}

/// A box at rest on a slope of `degrees`, sampled every step for `seconds`: times and positions
/// along the slope.
fn on_slope(s: &Setup, degrees: f64, mu: f64, seconds: f64) -> (Vec<f64>, Vec<f64>, Vec<f64>) {
    let half = [0.1, 0.1, 0.05];
    let z = rest_height(s, half, 2.0, mu);
    let xml = mjcf(
        &s.gravity_xml(degrees),
        &(floor(mu) + &free_box(half, 2.0, mu, z)),
        "",
    );
    let mut sim = Sim::load(&xml, s);
    let (mut ts, mut xs, mut vs) = (Vec::new(), Vec::new(), Vec::new());
    sim.run_with(&[], seconds, |sim| {
        let m = sim.motion("box");
        ts.push(sim.time);
        xs.push(m.position_m[0]);
        vs.push(m.linear_m_s[0]);
    });
    (ts, xs, vs)
}

fn slope(s: &Setup) -> Vec<Measure> {
    // Sliding at 20 degrees with friction 0.2: a = g (sin - mu cos), fitted over 0.5 to 1 s.
    let (ts, _, vs) = on_slope(s, 20.0, s.mu(0.2), 1.0);
    let half = ts.len() / 2;
    let a = 20f64.to_radians();
    let slide = Measure {
        law: "slope.slide",
        measured: slope_of(&ts[half..], &vs[half..]),
        expected: G * (a.sin() - 0.2 * a.cos()),
    };
    // Holding at 95 % of the angle of friction 0.5: no more than the allowance in 2 s.
    let hold_deg = 0.95 * 0.5f64.atan().to_degrees();
    let (_, xs, _) = on_slope(s, hold_deg, s.mu(0.5), 2.0);
    let hold = Measure {
        law: "slope.hold",
        measured: (xs[xs.len() - 1] - xs[0]) * 1e3,
        expected: 0.0,
    };
    // Parked on 10 degrees with friction 0.8 for 10 s: creep speed over the last 5 s, in mm/s.
    let (ts, xs, _) = on_slope(s, 10.0, s.mu(0.8), 10.0);
    let half = ts.len() / 2;
    let creep = Measure {
        law: "slope.creep",
        measured: slope_of(&ts[half..], &xs[half..]) * 1e3,
        expected: 0.0,
    };
    vec![slide, hold, creep]
}

/// A 2 kg box of footprint `2 hx` by `2 hy`, spun about the vertical at 20 rad/s on friction 0.8.
/// Measured and expected time to stop; the expected one carries the weight on the four corners.
fn spin_stop(s: &Setup, hx: f64, hy: f64) -> (f64, f64) {
    let (mass, w0, mu) = (2.0, 20.0, 0.8);
    let mut sim = launched_box(
        s,
        [hx, hy, 0.025],
        mass,
        s.mu(mu),
        [0.0, 0.0, 0.0, 0.0, 0.0, w0],
    );
    let (mut ts, mut ws) = (vec![0.0], vec![w0]);
    sim.run_with(&[], 1.0, |sim| {
        ts.push(sim.time);
        ws.push(sim.motion("box").angular_rad_s[2]);
    });
    let inertia = mass * (4.0 * hx * hx + 4.0 * hy * hy) / 12.0;
    let corner = hx.hypot(hy);
    let expected = w0 * inertia / (mu * mass * G * corner);
    (stop_time_of(&ts, &ws), expected)
}

fn spin(s: &Setup) -> Vec<Measure> {
    let (square, square_expected) = spin_stop(s, 0.1, 0.1);
    let (long, long_expected) = spin_stop(s, 0.2, 0.05);
    vec![
        Measure {
            law: "spin.square",
            measured: square,
            expected: square_expected,
        },
        Measure {
            law: "spin.long",
            measured: long,
            expected: long_expected,
        },
    ]
}

// ---------------------------------------------------------------------------------------------
// d. Rolling and lips
// ---------------------------------------------------------------------------------------------

fn roll(s: &Setup) -> Vec<Measure> {
    // A solid cylinder rolls down 15 degrees at 2/3 g sin; friction 0.8 is far above tan/3.
    let mu = s.mu(0.8);
    let cylinder = format!(
        r#"<body name="c" pos="0 0 0.0505"><freejoint/>
          <geom type="cylinder" fromto="0 -0.05 0 0 0.05 0" size="0.05" mass="1" friction="{mu} 0 0"/></body>"#
    );
    let xml = mjcf(&s.gravity_xml(15.0), &(floor(mu) + &cylinder), "");
    let mut sim = Sim::load(&xml, s);
    sim.run(&[], 0.3);
    let (mut ts, mut vs) = (Vec::new(), Vec::new());
    sim.run_with(&[], 0.5, |sim| {
        ts.push(sim.time);
        vs.push(sim.motion("c").linear_m_s[0]);
    });
    vec![Measure {
        law: "roll.cylinder",
        measured: slope_of(&ts, &vs),
        expected: 2.0 / 3.0 * G * 15f64.to_radians().sin(),
    }]
}

/// Wheel radius of the lip cart.
const WHEEL_R: f64 = 0.06;

/// A cart with four 60 mm spherical wheels, the front pair driven slowly, the rear pair passive and
/// carrying no more load than the front, drives at a lip of height `h`. Whether its front axle got
/// on top within 3 s. The run stops once it has, since the verdict cannot change after that.
fn front_axle_climbs(s: &Setup, mu: f64, h: f64) -> bool {
    let r = WHEEL_R;
    let rho = s.edge_radius_m();
    let x_lip = 0.2 + r + 0.01;
    let wheel = |name: &str, x: f64, y: f64| {
        format!(
            r#"<body name="{name}" pos="{x} {y} 0"><joint name="{name}" type="hinge" axis="0 1 0"/>
              <geom type="sphere" size="{r}" mass="0.3" friction="{mu} 0 0"/></body>"#
        )
    };
    let mut world = floor(mu);
    let len = 1.0;
    if rho > 0.0 {
        let low = h - rho;
        let _ = write!(
            world,
            r#"<geom type="box" pos="{} 0 {}" size="{} 0.5 {}" friction="{mu} 0 0"/>
               <geom type="box" pos="{} 0 {}" size="{} 0.5 {}" friction="{mu} 0 0"/>
               <geom type="capsule" fromto="{} -0.5 {low} {} 0.5 {low}" size="{rho}" friction="{mu} 0 0"/>"#,
            x_lip + len / 2.0,
            low / 2.0,
            len / 2.0,
            low / 2.0,
            x_lip + rho + len / 2.0,
            h - rho / 2.0,
            len / 2.0,
            rho / 2.0,
            x_lip + rho,
            x_lip + rho,
        );
    } else {
        let _ = write!(
            world,
            r#"<geom type="box" pos="{} 0 {}" size="{} 0.5 {}" friction="{mu} 0 0"/>"#,
            x_lip + len / 2.0,
            h / 2.0,
            len / 2.0,
            h / 2.0
        );
    }
    let _ = write!(
        world,
        r#"<body name="cart" pos="0 0 {r}"><freejoint/>
            <geom type="box" size="0.25 0.125 0.02" mass="4" contype="0" conaffinity="0"/>
            {}{}{}{}</body>"#,
        wheel("fl", 0.2, 0.15),
        wheel("fr", 0.2, -0.15),
        wheel("rl", -0.2, 0.15),
        wheel("rr", -0.2, -0.15),
    );
    let drive = r#"<actuator>
        <velocity joint="fl" kv="20" forcelimited="true" forcerange="-5 5"/>
        <velocity joint="fr" kv="20" forcelimited="true" forcerange="-5 5"/></actuator>"#;
    let mut sim = Sim::load(&mjcf(&s.gravity_xml(0.0), &world, drive), s);
    let speed = 0.05 / r;
    let mut climbed = false;
    sim.run_until(&[speed, speed], 3.0, |sim| {
        climbed = sim.pos("fl")[2] > r + 0.75 * h;
        climbed
    });
    climbed
}

/// The lip laws: friction 0.4, 0.7 and 1.0.
const LIP_LAWS: [(f64, &str); 3] = [
    (0.4, "lip.front-0.4"),
    (0.7, "lip.front-0.7"),
    (1.0, "lip.front-1.0"),
];

fn lip(s: &Setup) -> Vec<Measure> {
    LIP_LAWS
        .iter()
        .map(|&(mu, law)| lip_law(s, mu, law))
        .collect()
}

fn lip_law(s: &Setup, mu: f64, law: &'static str) -> Measure {
    let rho = s.edge_radius_m();
    // The driven front wheel's contact force must stay vertical while the passive rear axle pushes
    // nothing, so it climbs while the edge normal is within atan(mu) of it.
    let expected = (WHEEL_R + rho) * (1.0 - mu.atan().cos());
    // Half-millimetre steps up to 3 mm either side, above the edge's own radius.
    let grid: Vec<f64> = (-6..=6)
        .map(|k| expected + 0.5e-3 * f64::from(k))
        .filter(|&h| h >= rho + 0.5e-3)
        .collect();
    Measure {
        law,
        measured: threshold_by_bisection(&grid, |h| front_axle_climbs(s, s.mu(mu), h)) * 1e3,
        expected: expected * 1e3,
    }
}

// ---------------------------------------------------------------------------------------------
// e. Tracks as moving surfaces
// ---------------------------------------------------------------------------------------------

/// Belt half length and half distance between belt centre lines; belt half width.
const BELT: (f64, f64, f64) = (0.3, 0.2, 0.02);

/// Turning rate at which the friction moments of the belts' bottom corners sum to zero, with equal
/// loads, for belt surface speeds `left` and `right` relative to the hull and belts of half width `b`.
fn corner_turn_rate(left: f64, right: f64, b: f64) -> f64 {
    let (l, w, _) = BELT;
    let mut corners = Vec::new();
    for (y0, s) in [(w, left), (-w, right)] {
        for x in [-l, l] {
            for y in [y0 - b, y0 + b] {
                corners.push((x, y, s));
            }
        }
    }
    let torque = |omega: f64| -> f64 {
        corners
            .iter()
            .map(|&(x, y, s)| {
                let (cx, cy) = (-omega * y + s, omega * x);
                let n = cx.hypot(cy);
                // Friction on the hull opposes the belt's velocity over the ground.
                let (fx, fy) = (-cx / n, -cy / n);
                x * fy - y * fx
            })
            .sum()
    };
    let (mut lo, mut hi) = (0.0, 10.0);
    for _ in 0..200 {
        let mid = 0.5 * (lo + hi);
        if torque(mid) > 0.0 {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}

/// A hull on two box-shaped belts whose surfaces move at `left` and `right` relative to it. Mean
/// forward speed and turning rate over the third second.
fn tracked(s: &Setup, left: f64, right: f64) -> (f64, f64) {
    let (l, w, b) = BELT;
    let mu = s.mu(0.8);
    let belt = |name: &str, y: f64, surface: f64| {
        format!(
            r#"<geom name="{name}" type="box" size="{l} {b} 0.02" pos="0 {y} 0" mass="1"
                 surfacevel="{surface} 0 0" friction="{mu} 0 0"/>"#
        )
    };
    let robot = format!(
        r#"<body name="robot" pos="0 0 0.0205"><freejoint/>
            <geom type="box" size="0.25 0.15 0.03" pos="0 0 0.05" mass="10" contype="0" conaffinity="0"/>
            {}{}</body>"#,
        belt("left", w, left),
        belt("right", -w, right)
    );
    let mut sim = Sim::load(&mjcf(&s.gravity_xml(0.0), &(floor(mu) + &robot), ""), s);
    sim.run(&[], 2.0);
    let (mut speed, mut rate, mut n) = (0.0, 0.0, 0.0);
    sim.run_with(&[], 1.0, |sim| {
        let m = sim.motion("robot");
        speed += m.linear_m_s[0];
        rate += m.angular_rad_s[2];
        n += 1.0;
    });
    (speed / n, rate / n)
}

fn track(s: &Setup) -> Vec<Measure> {
    let v = 0.3;
    // A belt surface moving backwards drives the hull forwards.
    let (speed, _) = tracked(s, -v, -v);
    let (_, rate) = tracked(s, v, -v);
    vec![
        Measure {
            law: "track.straight",
            measured: speed,
            expected: v,
        },
        Measure {
            law: "track.turn",
            measured: rate,
            expected: corner_turn_rate(v, -v, BELT.2),
        },
    ]
}

// ---------------------------------------------------------------------------------------------
// f. Joints
// ---------------------------------------------------------------------------------------------

/// A body on a hinge with stiffness 4 N m/rad and inertia 0.01 kg m2 about it, released at 0.2 rad
/// without gravity: times and angles over 3 s.
fn spring(s: &Setup, damping: f64) -> (Vec<f64>, Vec<f64>) {
    let body = format!(
        r#"<body name="b"><joint name="j" type="hinge" axis="0 0 1" stiffness="4" damping="{damping}"/>
          <inertial pos="0 0 0" mass="1" diaginertia="0.01 0.01 0.01"/></body>"#
    );
    let key = r#"<keyframe><key name="go" qpos="0.2"/></keyframe>"#;
    let mut sim = Sim::load(&mjcf("0 0 0", &body, key), s).key("go");
    let (mut ts, mut qs) = (vec![0.0], vec![0.2]);
    sim.run_with(&[], 3.0, |sim| {
        ts.push(sim.time);
        qs.push(sim.q()[0]);
    });
    (ts, qs)
}

fn joints(s: &Setup) -> Vec<Measure> {
    let (k, inertia) = (4.0_f64, 0.01_f64);
    let (ts, qs) = spring(s, 0.0);
    let period = Measure {
        law: "joint.spring-period",
        measured: period_of(&ts, &qs),
        expected: 2.0 * std::f64::consts::PI * (inertia / k).sqrt(),
    };
    let c = 0.04;
    let (_, qs) = spring(s, c);
    let damping = Measure {
        law: "joint.spring-damping",
        measured: damping_ratio_of(&qs),
        expected: c / (2.0 * (k * inertia).sqrt()),
    };
    // A motor with gear 10 at 0.1 N m drives inertia 0.01 plus armature 0.04: 20 rad/s2.
    let body = r#"<body name="b"><joint name="j" type="hinge" axis="0 0 1" armature="0.04"/>
          <inertial pos="0 0 0" mass="1" diaginertia="0.01 0.01 0.01"/></body>"#;
    let motor = r#"<actuator><motor joint="j" gear="10"/></actuator>"#;
    let mut sim = Sim::load(&mjcf("0 0 0", body, motor), s);
    let t = 0.2;
    sim.run(&[0.1], t);
    let gear = Measure {
        law: "joint.gear",
        measured: sim.scene.state().v[0] / t,
        expected: 10.0 * 0.1 / (0.01 + 0.04),
    };
    vec![period, damping, gear]
}

// ---------------------------------------------------------------------------------------------
// g. Impact
// ---------------------------------------------------------------------------------------------

fn impact(s: &Setup) -> Vec<Measure> {
    // Two balls, one dropped straight and one thrown down at the floor with spin and sideways speed.
    // Kinetic plus potential energy never rises above its start. The floor's contact spring stores
    // energy that this sum leaves out, so the sum can only fall short of the truth, never exceed it.
    let (m, r) = (1.0, 0.05);
    let mut gain = 0.0_f64;
    for qvel in ["0 0 0 0 0 0", "1.5 0 -1 0 10 0"] {
        let ball = format!(
            r#"<body name="ball" pos="0 0 0.5"><freejoint/>
              <geom type="sphere" size="{r}" mass="{m}" friction="0.8 0 0"/></body>"#
        );
        let key = format!(
            r#"<keyframe><key name="go" qpos="0 0 0.5 1 0 0 0" qvel="{qvel}"/></keyframe>"#
        );
        let xml = mjcf(&s.gravity_xml(0.0), &(floor(0.8) + &ball), &key);
        let mut sim = Sim::load(&xml, s).key("go");
        let energy = |sim: &mut Sim| {
            let b = sim.motion("ball");
            let v2: f64 = b.linear_m_s.iter().map(|x| x * x).sum();
            let w2: f64 = b.angular_rad_s.iter().map(|x| x * x).sum();
            0.5 * m * v2 + 0.5 * 0.4 * m * r * r * w2 + m * G * b.position_m[2]
        };
        let e0 = energy(&mut sim);
        sim.run_with(&[], 2.0, |sim| gain = gain.max(energy(sim) - e0));
    }
    vec![Measure {
        law: "impact.no-gain",
        measured: gain,
        expected: 0.0,
    }]
}

// ---------------------------------------------------------------------------------------------
// h. Balance
// ---------------------------------------------------------------------------------------------

fn balance(s: &Setup) -> Vec<Measure> {
    // A tall box, 0.1 by 0.1 by 0.3 m, with friction 1.5 so that it cannot slide, tips once the
    // slope passes atan(half width / height of the centre of mass).
    let half = [0.05_f64, 0.05, 0.15];
    let expected = (half[0] / half[2]).atan().to_degrees();
    let mu = s.mu(1.5);
    let z = rest_height(s, half, 1.0, mu);
    // Steps of 0.1 degree, so that the grid's own error (0.05) is small beside the allowance (0.37).
    let grid: Vec<f64> = (-15..=15).map(|k| expected + 0.1 * f64::from(k)).collect();
    let upright = |deg: f64| {
        let xml = mjcf(
            &s.gravity_xml(deg),
            &(floor(mu) + &free_box(half, 1.0, mu, z)),
            "",
        );
        let mut sim = Sim::load(&xml, s);
        sim.run(&[], 2.0);
        sim.tilt_deg("box") < 10.0
    };
    vec![Measure {
        law: "balance.tip",
        measured: threshold_by_bisection(&grid, upright),
        expected,
    }]
}

// ---------------------------------------------------------------------------------------------
// The battery
// ---------------------------------------------------------------------------------------------

#[test]
fn law_free_motion() {
    check_family("free motion");
}

#[test]
fn law_rest() {
    check_family("rest");
}

#[test]
fn law_sliding() {
    check_family("sliding");
}

#[test]
fn law_slope() {
    check_family("slope");
}

#[test]
fn law_spin() {
    check_family("spin");
}

#[test]
fn law_roll() {
    check_family("roll");
}

#[test]
fn law_lip() {
    check_family("lip");
}

#[test]
fn law_track() {
    check_family("track");
}

#[test]
fn law_joints() {
    check_family("joints");
}

#[test]
fn law_impact() {
    check_family("impact");
}

#[test]
fn law_balance() {
    check_family("balance");
}

#[test]
fn every_law_of_the_registry_is_measured_and_back() {
    let measured: std::collections::BTreeSet<&str> = FAMILIES
        .iter()
        .flat_map(|(_, _, ids)| ids.iter().copied())
        .collect();
    let listed: std::collections::BTreeSet<&str> = ContactProfiles::builtin()
        .laws
        .iter()
        .map(|l| l.id.as_str())
        .collect();
    assert_eq!(measured, listed);
}

// ---------------------------------------------------------------------------------------------
// Negative controls: each planted defect must fail its law
// ---------------------------------------------------------------------------------------------

/// The profile the negative controls run under. A control shows something only where its law
/// passes without the planted defect, so this is a profile that passes every law; `caught` checks
/// that it still does.
const CONTROL_PROFILE: &str = "round-pgs-noslip-stiff";

/// A negative control: `law` of `family` passes under [`CONTROL_PROFILE`], and fails once `plant`
/// has changed the setup.
fn caught(family: impl Fn(&Setup) -> Vec<Measure>, law: &str, plant: impl Fn(&mut Setup)) {
    let find = |measures: Vec<Measure>| {
        measures
            .into_iter()
            .find(|m| m.law == law)
            .unwrap_or_else(|| panic!("no measure of {law}"))
    };
    let honest =
        Setup::true_to(ContactProfile::named(CONTROL_PROFILE).expect("a registry profile"));
    let base = find(family(&honest));
    eprintln!("{}", base.line(&honest.profile));
    assert!(
        base.passes(),
        "the control shows nothing: {law} fails without the defect: {base:?}"
    );
    let mut planted = honest;
    plant(&mut planted);
    let m = find(family(&planted));
    eprintln!("{} (planted)", m.line(&planted.profile));
    assert!(!m.passes(), "the planted defect went unnoticed: {m:?}");
}

#[test]
fn control_the_pyramidal_cone_fails_the_45_degree_slide_and_the_turn() {
    let pyramidal = |s: &mut Setup| s.profile.cone = FrictionCone::Pyramidal;
    caught(sliding, "friction.stop-45", pyramidal);
    caught(track, "track.turn", pyramidal);
}

#[test]
#[ignore = "unmet (RC2-12, RC2-48): under round-pgs-noslip-stiff a sharp edge reads 13.10 mm against 10.85, inside the 3 mm allowance, as the rounded edge reads 13.96 against 11.21; the lip law cannot tell them apart"]
fn control_a_sharp_edge_fails_the_lip_law() {
    caught(
        |s| vec![lip_law(s, 0.7, "lip.front-0.7")],
        "lip.front-0.7",
        |s| s.sharp_edges = true,
    );
}

#[test]
fn control_gravity_9_fails_free_fall() {
    caught(free_motion, "free-fall", |s| s.gravity = 9.0);
}

#[test]
fn control_friction_reported_10_percent_low_fails_the_slope() {
    caught(slope, "slope.slide", |s| s.friction_scale = 0.9);
}

// ---------------------------------------------------------------------------------------------
// The judges on hand-made trajectories: a correct one passes, one 5 % off fails a 2 % allowance
// ---------------------------------------------------------------------------------------------

fn within_2_percent(measured: f64, expected: f64) -> bool {
    (measured / expected - 1.0).abs() <= 0.02
}

fn samples(seconds: f64, f: impl Fn(f64) -> f64) -> (Vec<f64>, Vec<f64>) {
    let ts: Vec<f64> = (0..=(seconds * 1000.0) as usize)
        .map(|i| i as f64 * 1e-3)
        .collect();
    let ys = ts.iter().map(|&t| f(t)).collect();
    (ts, ys)
}

#[test]
fn judge_slope_and_its_5_percent_error() {
    let (ts, vs) = samples(1.0, |t| 0.3 + 1.512 * t);
    assert!(within_2_percent(slope_of(&ts, &vs), 1.512));
    let (ts, vs) = samples(1.0, |t| 0.3 + 1.05 * 1.512 * t);
    assert!(!within_2_percent(slope_of(&ts, &vs), 1.512));
}

#[test]
fn judge_period_damping_and_their_5_percent_errors() {
    let (period, zeta) = (0.314_159, 0.1);
    let wave = |p: f64, z: f64| {
        move |t: f64| {
            let wd = 2.0 * std::f64::consts::PI / p;
            let wn = wd / (1.0 - z * z).sqrt();
            (-z * wn * t).exp() * (wd * t).cos()
        }
    };
    let (ts, ys) = samples(3.0, wave(period, 0.0));
    assert!(within_2_percent(period_of(&ts, &ys), period));
    let (ts, ys) = samples(3.0, wave(1.05 * period, 0.0));
    assert!(!within_2_percent(period_of(&ts, &ys), period));
    let (_, ys) = samples(3.0, wave(period, zeta));
    assert!(within_2_percent(damping_ratio_of(&ys), zeta));
    let (_, ys) = samples(3.0, wave(period, 1.05 * zeta));
    assert!(!within_2_percent(damping_ratio_of(&ys), zeta));
}

#[test]
fn judge_stop_time_and_its_5_percent_error() {
    let stop = 0.12;
    let (ts, ws) = samples(0.5, |t| (20.0 - 20.0 / stop * t).max(0.0));
    assert!(within_2_percent(stop_time_of(&ts, &ws), stop));
    let (ts, ws) = samples(0.5, |t| (20.0 - 20.0 / (1.05 * stop) * t).max(0.0));
    assert!(!within_2_percent(stop_time_of(&ts, &ws), stop));
}

#[test]
fn judge_threshold_on_and_off_the_grid() {
    let grid = [10.0, 11.0, 12.0, 13.0];
    assert_eq!(threshold_of(&grid, &[true, true, false, false]), 11.5);
    assert_eq!(threshold_of(&grid, &[false; 4]), 9.5);
    assert_eq!(threshold_of(&grid, &[true; 4]), 13.5);
}

#[test]
fn judge_bisection_agrees_with_the_whole_grid() {
    for n in [2_usize, 4, 13, 31] {
        let grid: Vec<f64> = (0..n).map(|i| 10.0 + i as f64).collect();
        let most = (usize::BITS - n.leading_zeros()) as usize;
        for cut in 0..=n {
            let held: Vec<bool> = (0..n).map(|i| i < cut).collect();
            let mut runs = 0;
            let found = threshold_by_bisection(&grid, |x| {
                runs += 1;
                x < grid.get(cut).copied().unwrap_or(f64::INFINITY)
            });
            assert_eq!(found, threshold_of(&grid, &held), "n {n} cut {cut}");
            assert!(runs <= most, "n {n} cut {cut}: {runs} runs, at most {most}");
        }
    }
}

#[test]
fn judge_the_corner_turn_rate_of_narrow_belts() {
    // With the corners on the centre lines the rate is w v / (l^2 + w^2) (RC2-12): 0.462 rad/s.
    let (l, w, _) = BELT;
    let narrow = w * 0.3 / (l * l + w * w);
    let got = corner_turn_rate(0.3, -0.3, 0.0);
    assert!((got / narrow - 1.0).abs() < 1e-9, "{got} against {narrow}");
    assert!((narrow - 0.4615).abs() < 1e-4);
}
