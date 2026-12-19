//! How much of the floor's friction the humanoids' feet use while they walk as the friction sweep's crossings walk
//! them, by how much of the robot's weight a foot carries, and which tasks of the whole-body QP ask for that shear
//! (frob-kitchen-g1-wet-floor-shear-qpjlz). The same for the twist (the floor's free yaw moment on a foot over the
//! friction a pure twist of it needs), and the crossings onto a wet floor of 0.28, where the G1 fell in all of them
//! until its plan's twist was bounded (`control.rs` `TWIST_MU`).
//!
//! The sweep (`tools/kitchen_demo/friction_sweep.ts`, crossings) walks a robot 2.6-3.0 m along the kitchen's aisle to a
//! dock in a wet zone at 0.24-0.30 m/s, steering for it, then turns it in place to face the dock. Here the same driver
//! walks the G1 and Optimus on the dry floor (μ 0.78), in the kitchen world's 4 ms substep (one per control period).
//! For every substep and every foot the floor loads with at least 5 % of the robot's weight (the world's own threshold
//! for a loaded foot), it reads the friction the foot uses, |f_t| / f_n (the world's contact forces on the foot's link,
//! summed), and what the controller planned for that foot. The shear probe (`Controller::set_shear_probe`) solves each
//! period's QP again with one kind of task asking for no acceleration of its own: the shear a foot loses then is that
//! task's.

use std::collections::BTreeMap;
use std::f64::consts::FRAC_PI_2;

use frob_kitchen_world::control::TaskKind;
use frob_kitchen_world::{CONTROL_DT, ContactRecord, Controller, FloorZone, World, step_controlled};

#[cfg(not(target_arch = "wasm32"))]
#[path = "foot_shear/yaw.rs"]
mod yaw;

#[cfg(all(feature = "stance-kernel", not(target_arch = "wasm32")))]
#[path = "foot_shear/kernel.rs"]
mod kernel;

const G: f64 = 9.80665;
/// The kitchen's dry floor (`world_fleet.ts` `FLOOR_MU`), which the robots' own colliders have too.
const DRY: f64 = 0.78;
/// The sink area's mean friction (Chang et al. 2004), where the sweep's G1 fell in 200 of 200 crossings.
const WET: f64 = 0.28;
/// The kitchen world's substep (`world_fleet.ts` `WORLD_SUBSTEP_S`).
const SUBSTEP: f64 = 0.004;
/// The world reads a foot's friction only while it carries this share of the robot's weight (`world.rs` `FOOT_LOADED`).
const LOADED: f64 = 0.05;
/// A foot's twist is read only while its contact points lie this far from its centre of pressure on average [m]: on
/// one point, or with all but one carrying nothing, its free moment is a rounding error over a lever of nothing.
const TWIST_ARM_M: f64 = 0.005;
/// Load bins [share of the robot's weight]: touchdown and lift-off, partly loaded, loaded stance.
const BINS: [(f64, f64, &str); 3] = [
    (LOADED, 0.2, "5-20 %"),
    (0.2, 0.6, "20-60 %"),
    (0.6, f64::INFINITY, "> 60 %"),
];
/// The sweep's driver (`friction_sweep.ts`, from the meal fleet's limits): its command period, how far its dock is,
/// steering gain and turn limit, how it slows near the point it walks for, and when it stops walking to turn.
const DT: f64 = 1.0 / 30.0;
const TO_DOCK_M: f64 = 2.8;
const YAW_GAIN: f64 = 1.2;
const TURN_RPS: f64 = 0.5;
const APPROACH_GAIN: f64 = 0.9;
const ARRIVED_M: f64 = 0.15;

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

/// `name` standing at the origin heading `yaw` on the dry floor, its controller made and settled for half a second.
fn robot(name: &str, yaw: f64) -> (World, Controller) {
    let mut w = World::new(SUBSTEP, [0.0, 0.0, -G]);
    w.add_floor(0.0, DRY);
    let dir = format!("{}/tests/fixtures", env!("CARGO_MANIFEST_DIR"));
    let urdf = std::fs::read_to_string(format!("{dir}/{name}.urdf")).expect("urdf");
    let hulls = hulls(&std::fs::read_to_string(format!("{dir}/{name}.hulls.json")).expect("hulls"));
    let q = [(0.5 * yaw).cos(), 0.0, 0.0, (0.5 * yaw).sin()];
    w.add_robot_urdf(name, &urdf, &hulls, [0.0, 0.0, 1.5], q, DRY)
        .expect("robot");
    w.place_on(name, 0.0, 0.001).expect("place");
    let mut c = Controller::new(&mut w, name).expect("controller");
    step_controlled(&mut w, std::slice::from_mut(&mut c), 0.5).expect("settle");
    (w, c)
}

fn wrap(a: f64) -> f64 {
    a.sin().atan2(a.cos())
}

/// Base position and yaw.
fn base(w: &mut World, id: &str) -> ([f64; 3], f64) {
    let (q, _) = w.owner_state(id).expect("state");
    let (qw, qx, qy, qz) = (q[3], q[4], q[5], q[6]);
    (
        [q[0], q[1], q[2]],
        (2.0 * (qw * qz + qx * qy)).atan2(1.0 - 2.0 * (qy * qy + qz * qz)),
    )
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Phase {
    Approach,
    Turn,
}

/// One loaded foot in one substep: its load as a share of the robot's weight, the friction it used, the robot's (both
/// feet's shear over both feet's load), and the friction it would use under the shear the QP planned for it, and under
/// the shear planned with each kind of task asking for nothing (NaN where that solve failed). Planned shear is taken
/// over the load the foot actually carried: the plan often unloads a foot faster than the floor lets it go, and planned
/// shear over planned load then reads in the thousands. The twist is the same for the floor's free yaw moment on the
/// foot (about its centre of pressure), over Σ f_n·r of its contact points (the friction a pure twist of that moment
/// needs).
#[derive(Clone, Debug)]
struct Sample {
    phase: Phase,
    load: f64,
    used: f64,
    robot_used: f64,
    /// The floor's friction under the foot's sole centre.
    mu: f64,
    plan_used: f64,
    plan_shear_share: f64,
    plan_load_share: f64,
    without: [f64; TaskKind::ALL.len()],
    twist: f64,
    plan_twist: f64,
    twist_without: [f64; TaskKind::ALL.len()],
    /// The world saw the foot's points slide across the floor (`FootFloor::slide_s`).
    slid: bool,
}

/// Planned shear [N] over the foot's actual load [N].
fn shear_over(plan: &[f64], load: f64) -> f64 {
    plan[0].hypot(plan[1]) / load
}

fn ratio(f: [f64; 3]) -> f64 {
    if f[2] > 0.0 { f[0].hypot(f[1]) / f[2] } else { f64::NAN }
}

/// The floor's free yaw moment on a link (about its centre of pressure) [N·m], from the world's contact records of the
/// last substep, and Σ f_n·r over its floor contacts (r their distances from that centre) [N·m].
fn floor_twist(w: &World, link: usize) -> (f64, f64) {
    let g = link as i64;
    let on = |r: &&ContactRecord| (r.link_b == g && r.link_a < 0) || (r.link_a == g && r.link_b < 0);
    let (mut fz, mut cop) = (0.0, [0.0; 2]);
    for r in w.contacts().iter().filter(on) {
        fz += r.force[0].abs();
        cop = [
            cop[0] + r.force[0].abs() * r.point[0],
            cop[1] + r.force[0].abs() * r.point[1],
        ];
    }
    if fz <= 0.0 {
        return (0.0, 0.0);
    }
    let cop = [cop[0] / fz, cop[1] / fz];
    let (mut mz, mut lever) = (0.0, 0.0);
    for r in w.contacts().iter().filter(on) {
        let sign = if r.link_b == g { 1.0 } else { -1.0 };
        let ft = [0, 1].map(|k| sign * (r.force[1] * r.tangent1[k] + r.force[2] * r.tangent2[k]));
        let d = [r.point[0] - cop[0], r.point[1] - cop[1]];
        mz += d[0] * ft[1] - d[1] * ft[0];
        lever += r.force[0].abs() * d[0].hypot(d[1]);
    }
    (mz, lever)
}

/// Walk one crossing's approach and turn on the dry floor: `speed` [m/s], set off heading `yaw0` off the line to the
/// dock and `across` [m] to its side. Every loaded foot of every substep, whether the robot stayed up, and a digest of
/// its motion (FNV-1a over every period's link poses).
fn crossing(name: &str, speed: f64, yaw0: f64, across: f64, probe: bool) -> (Vec<Sample>, bool, u64) {
    let r = crossing_on(name, speed, yaw0, across, probe, None);
    (r.samples, r.up, r.digest)
}

/// A walk: every loaded foot of every substep, whether the robot stayed up, a digest of its motion, and when it ended
/// [s] and in which phase.
struct Run {
    samples: Vec<Sample>,
    up: bool,
    digest: u64,
    end: (f64, Phase),
}

/// [`crossing`], with a wet zone of friction `wet` (when given) over the last 1.2 m to the dock and the turn, its edge
/// the kitchen zones' (`floor_zones.ts`: from the dry floor 0.35 m outside it to `wet` 0.2 m inside).
fn crossing_on(name: &str, speed: f64, yaw0: f64, across: f64, probe: bool, wet: Option<f64>) -> Run {
    crossing_with(name, speed, yaw0, across, probe, wet, true)
}

/// [`crossing_on`], with the twist box on or off ([`Controller::set_twist_box`]).
fn crossing_with(
    name: &str,
    speed: f64,
    yaw0: f64,
    across: f64,
    probe: bool,
    wet: Option<f64>,
    twist_box: bool,
) -> Run {
    let (mut w, mut c) = robot(name, yaw0);
    c.set_shear_probe(probe);
    c.set_twist_box(twist_box);
    let zone = wet.map(|mu| FloorZone {
        bounds: [TO_DOCK_M - 1.4, -1.5, TO_DOCK_M + 1.5, 1.5],
        mu,
        outer: 0.35,
        width: 0.55,
        smooth: false,
    });
    if let Some(z) = zone {
        w.set_floor_zones(&[z]).expect("zone");
    }
    let target = [TO_DOCK_M, -across];
    let range = w.owner_links(name).expect("links");
    let weight = c.mass * G;
    let z0 = base(&mut w, name).0[2];
    let mut forces = Vec::new();
    let mut out = Vec::new();
    let mut digest: u64 = 0xcbf2_9ce4_8422_2325;
    let mut phase = Phase::Approach;
    let (mut t, mut next_cmd, mut up) = (0.0, 0.0, true);
    let mut done_t = f64::INFINITY;
    w.set_slip_readback(true);
    while t < 40.0 && t < done_t {
        let (_, yaw) = base(&mut w, name);
        if t >= next_cmd {
            next_cmd += DT;
            let [x, y] = c.telemetry.station;
            let turn = |to: f64| (YAW_GAIN * wrap(to - yaw)).clamp(-TURN_RPS, TURN_RPS);
            if phase == Phase::Approach {
                let d = (target[0] - x).hypot(target[1] - y);
                let err = wrap((target[1] - y).atan2(target[0] - x) - yaw);
                if d < ARRIVED_M {
                    phase = Phase::Turn;
                } else {
                    let v = if err.abs() > 0.8 {
                        0.0
                    } else {
                        speed.min(APPROACH_GAIN * d) * err.cos()
                    };
                    c.set_base_command(v, 0.0, turn(yaw + err));
                }
            }
            if phase == Phase::Turn {
                c.set_base_command(0.0, 0.0, turn(FRAC_PI_2));
                if wrap(FRAC_PI_2 - yaw).abs() < 0.15 && done_t.is_infinite() {
                    // Stand a second after the turn, as the dock's first moments do.
                    done_t = t + 1.0;
                }
            }
        }
        step_controlled(&mut w, std::slice::from_mut(&mut c), CONTROL_DT).expect("step");
        t += CONTROL_DT;
        for x in w.link_poses().expect("poses") {
            for b in x.to_bits().to_le_bytes() {
                digest = (digest ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
            }
        }
        up &= base(&mut w, name).0[2] > 0.6 * z0;
        if !up {
            break;
        }
        w.link_contact_forces_into(&mut forces).expect("forces");
        let tl = &c.telemetry;
        let feet: Vec<[f64; 3]> = c.feet.iter().map(|f| forces[range.start + f.link]).collect();
        let total = feet
            .iter()
            .fold([0.0; 3], |a, f| [a[0] + f[0], a[1] + f[1], a[2] + f[2]]);
        let plan_total = tl
            .foot_force_plan
            .iter()
            .fold([0.0; 3], |a, f| [a[0] + f[0], a[1] + f[1], a[2] + f[2]]);
        for (i, f) in feet.iter().enumerate() {
            let slide = w.take_foot_floor(range.start + c.feet[i].link);
            if f[2] < LOADED * weight || tl.foot_force_plan.len() != feet.len() {
                continue;
            }
            let plan = tl.foot_force_plan[i];
            let (mz, lever) = floor_twist(&w, range.start + c.feet[i].link);
            let lever = if lever > TWIST_ARM_M * f[2] { lever } else { f64::NAN };
            let mut without = [f64::NAN; TaskKind::ALL.len()];
            let mut twist_without = [f64::NAN; TaskKind::ALL.len()];
            for (k, slot) in tl.foot_force_probe.iter().enumerate() {
                if let Some(fp) = slot.get(i) {
                    without[k] = shear_over(fp, f[2]);
                    twist_without[k] = fp[3].abs() / lever;
                }
            }
            let shear_total = plan_total[0].hypot(plan_total[1]);
            out.push(Sample {
                phase,
                load: f[2] / weight,
                used: ratio(*f),
                robot_used: ratio(total),
                mu: zone.map_or(DRY, |z| z.mu_at(tl.feet_pos[i][0], tl.feet_pos[i][1], DRY)),
                plan_used: shear_over(&plan, f[2]),
                plan_shear_share: if shear_total > 1e-9 {
                    plan[0].hypot(plan[1]) / shear_total
                } else {
                    f64::NAN
                },
                plan_load_share: if plan_total[2] > 0.0 {
                    plan[2] / plan_total[2]
                } else {
                    f64::NAN
                },
                without,
                twist: mz.abs() / lever,
                plan_twist: plan[3].abs() / lever,
                twist_without,
                slid: slide.slide_s > 0.0,
            });
        }
    }
    Run {
        samples: out,
        up,
        digest,
        end: (t, phase),
    }
}

fn quantile(v: &mut [f64], q: f64) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    v.sort_by(f64::total_cmp);
    v[((v.len() - 1) as f64 * q).round() as usize]
}

fn mean(v: &[f64]) -> f64 {
    let ok: Vec<f64> = v.iter().copied().filter(|x| x.is_finite()).collect();
    if ok.is_empty() {
        f64::NAN
    } else {
        ok.iter().sum::<f64>() / ok.len() as f64
    }
}

/// One row of the table: a bin's samples. Returns (samples, p95 of the friction used, share over the wet floor's 0.28).
fn row(name: &str, phase: Phase, label: &str, s: &[&Sample]) -> (usize, f64, f64) {
    let mut used: Vec<f64> = s.iter().map(|x| x.used).collect();
    let over = |lim: f64| s.iter().filter(|x| x.used > lim).count() as f64 / s.len().max(1) as f64;
    let mut plan: Vec<f64> = s.iter().map(|x| x.plan_used).filter(|x| x.is_finite()).collect();
    let mut robot: Vec<f64> = s.iter().map(|x| x.robot_used).collect();
    let (m, p50, p95, p99, max) = (
        mean(&used),
        quantile(&mut used, 0.5),
        quantile(&mut used, 0.95),
        quantile(&mut used, 0.99),
        quantile(&mut used, 1.0),
    );
    let (shear_share, load_share) = (
        mean(&s.iter().map(|x| x.plan_shear_share).collect::<Vec<_>>()),
        mean(&s.iter().map(|x| x.plan_load_share).collect::<Vec<_>>()),
    );
    // What each kind of task adds to the planned friction use: the plan's, less the plan's with that task
    // asking nothing.
    let added: Vec<String> = TaskKind::ALL
        .iter()
        .enumerate()
        .map(|(k, kind)| {
            (
                kind,
                mean(&s.iter().map(|x| x.plan_used - x.without[k]).collect::<Vec<_>>()),
            )
        })
        .filter(|(_, a)| a.is_finite() && a.abs() >= 0.005)
        .map(|(kind, a)| format!("{kind:?} {a:+.3}"))
        .collect();
    println!(
        "{name:8} {:8} {label:8} n {:6}  used mean {m:.3} p50 {p50:.3} p95 {p95:.3} p99 {p99:.3} max {max:.3}  >0.224 {:5.1} % >0.28 {:5.1} %  \
         robot {:.3} (p95 {:.3})  planned shear/load {:.3} (p95 {:.3})  plan's shear share {shear_share:.2} on load share {load_share:.2}  \
         by task: {}",
        format!("{phase:?}"),
        s.len(),
        100.0 * over(0.8 * WET),
        100.0 * over(WET),
        mean(&robot),
        quantile(&mut robot, 0.95),
        mean(&plan),
        quantile(&mut plan, 0.95),
        added.join(", ")
    );
    // The same for the twist, and how often the world saw the foot slide.
    let mut twist: Vec<f64> = s.iter().map(|x| x.twist).filter(|x| x.is_finite()).collect();
    let mut plan_twist: Vec<f64> = s.iter().map(|x| x.plan_twist).filter(|x| x.is_finite()).collect();
    let twist_over = s.iter().filter(|x| x.twist > WET).count() as f64 / s.len().max(1) as f64;
    let slid = s.iter().filter(|x| x.slid).count() as f64 / s.len().max(1) as f64;
    let added: Vec<String> = TaskKind::ALL
        .iter()
        .enumerate()
        .map(|(k, kind)| {
            (
                kind,
                mean(&s.iter().map(|x| x.plan_twist - x.twist_without[k]).collect::<Vec<_>>()),
            )
        })
        .filter(|(_, a)| a.is_finite() && a.abs() >= 0.005)
        .map(|(kind, a)| format!("{kind:?} {a:+.3}"))
        .collect();
    println!(
        "{name:8} {:8} {label:8} twist mean {:.3} p95 {:.3} max {:.3} >0.28 {:5.1} %  planned {:.3} (p95 {:.3})  slid {:5.1} %  \
         by task: {}",
        format!("{phase:?}"),
        mean(&twist),
        quantile(&mut twist, 0.95),
        quantile(&mut twist, 1.0),
        100.0 * twist_over,
        mean(&plan_twist),
        quantile(&mut plan_twist, 0.95),
        100.0 * slid,
        added.join(", ")
    );
    (s.len(), p95, over(WET))
}

/// The crossings' commands: their speeds (0.8-1.0 of 0.3 m/s) and the headings and offsets they set off with.
const CASES: [(f64, f64, f64); 4] = [
    (0.24, -0.25, 0.1),
    (0.27, 0.0, 0.0),
    (0.30, 0.25, -0.1),
    (0.30, -0.1, 0.05),
];

/// The table for one robot, every case pooled: per phase and load bin, the friction its feet used, the robot's, the
/// plan's, and what each kind of task added to the plan's. Returns, per phase and bin, (samples, p95 used, share
/// over 0.28).
fn table(name: &str) -> BTreeMap<(Phase, usize), (usize, f64, f64)> {
    let mut all = Vec::new();
    for (speed, yaw0, across) in CASES {
        let (s, up, _) = crossing(name, speed, yaw0, across, true);
        assert!(
            up,
            "{name} fell on the dry floor at {speed} m/s, set off {yaw0} rad off"
        );
        all.extend(s);
    }
    let mut out = BTreeMap::new();
    for phase in [Phase::Approach, Phase::Turn] {
        for (b, &(lo, hi, label)) in BINS.iter().enumerate() {
            let s: Vec<&Sample> = all
                .iter()
                .filter(|x| x.phase == phase && x.load >= lo && x.load < hi)
                .collect();
            out.insert((phase, b), row(name, phase, label, &s));
        }
    }
    out
}

/// The shear probe solves the QP again in a workspace of its own and sends nothing to the world: the walk is the same
/// bit for bit with it on.
#[test]
fn the_shear_probe_leaves_the_walk_bit_for_bit() {
    let (_, up0, plain) = crossing("g1", 0.3, 0.25, -0.1, false);
    let (s, up1, probed) = crossing("g1", 0.3, 0.25, -0.1, true);
    println!(
        "g1 crossing at 0.3 m/s: digest {plain:016x} without the probe, {probed:016x} with it ({} loaded-foot substeps)",
        s.len()
    );
    assert!(up0 && up1);
    assert_eq!(plain, probed);
    assert!(
        s.iter().any(|x| x.without.iter().all(|u| u.is_finite())),
        "no probe solve succeeded"
    );
}

/// The crossings' commands on a wet floor: more of them, a speed in 0.24-0.30 m/s and a heading and offset to set off
/// with, as the sweep's seeds draw them.
fn wet_cases() -> Vec<(f64, f64, f64)> {
    (0..12)
        .map(|k| {
            let u = |a: u64| ((k as u64 * 2_654_435_761 + a * 40_503) % 1000) as f64 / 1000.0;
            (0.3 * (0.8 + 0.2 * u(1)), 0.6 * (u(2) - 0.5), 0.3 * (u(3) - 0.5))
        })
        .collect()
}

/// The crossings on a wet floor of `mu`: how many falls, in which phase, and how the feet in the wet zone used its
/// friction (by load bin: the share of substeps a foot was at the floor's limit, 0.95 μ or more).
fn wet_crossings(name: &str, mu: f64) -> usize {
    wet_crossings_with(name, mu, true)
}

/// [`wet_crossings`], with the twist box on or off.
fn wet_crossings_with(name: &str, mu: f64, twist_box: bool) -> usize {
    let mut fell = 0;
    let mut wet: Vec<Sample> = Vec::new();
    for (speed, yaw0, across) in wet_cases() {
        let r = crossing_with(name, speed, yaw0, across, false, Some(mu), twist_box);
        println!(
            "{name} on {mu}: {speed:.3} m/s, set off {yaw0:+.3} rad, {across:+.3} m: {} at {:.2} s ({:?})",
            if r.up { "up" } else { "FELL" },
            r.end.0,
            r.end.1
        );
        fell += usize::from(!r.up);
        wet.extend(r.samples.into_iter().filter(|s| s.mu < mu + 0.01));
    }
    for phase in [Phase::Approach, Phase::Turn] {
        for &(lo, hi, label) in &BINS {
            let s: Vec<&Sample> = wet
                .iter()
                .filter(|x| x.phase == phase && x.load >= lo && x.load < hi)
                .collect();
            let share = |n: usize| 100.0 * n as f64 / s.len().max(1) as f64;
            let at_limit = s.iter().filter(|x| x.used >= 0.95 * x.mu).count();
            let planned_over = s.iter().filter(|x| x.plan_used > x.mu).count();
            let twist_over = s.iter().filter(|x| x.twist >= 0.95 * x.mu).count();
            let planned_twist_over = s.iter().filter(|x| x.plan_twist > x.mu).count();
            let slid = s.iter().filter(|x| x.slid).count();
            println!(
                "{name} on {mu}, {phase:?} {label:8}: {} substeps in the wet, at its limit {:5.1} %, planned over it {:5.1} %; \
                twist at it {:5.1} %, planned over it {:5.1} %; slid {:5.1} %",
                s.len(),
                share(at_limit),
                share(planned_over),
                share(twist_over),
                share(planned_twist_over),
                share(slid)
            );
        }
    }
    println!("{name} on {mu}: fell in {fell} of {} crossings", wet_cases().len());
    fell
}

/// The G1 crossing into a wet zone of the sink area's mean friction, natively: the falls, and the feet at the floor's
/// limit by load. Its loaded foot spun on the wet floor and it fell in all 12 crossings, before docking, until its
/// planned twist was bounded.
#[test]
fn g1_crossings_onto_a_wet_floor_of_0_28() {
    assert_eq!(wet_crossings("g1", WET), 0, "the G1 fell on the wet floor");
}

/// Optimus, the same.
#[test]
fn optimus_crossings_onto_a_wet_floor_of_0_28() {
    assert_eq!(wet_crossings("optimus", WET), 0, "Optimus fell on the wet floor");
}

/// Optimus without the twist box, as the kitchen page runs it: its feet need no bound on their twist to cross.
#[test]
fn optimus_crossings_onto_a_wet_floor_of_0_28_without_the_twist_box() {
    assert_eq!(
        wet_crossings_with("optimus", WET, false),
        0,
        "Optimus fell on the wet floor"
    );
}

/// A trace of one G1 crossing onto the wet floor, every period from 0.5 m before the zone to the fall: the step, each
/// foot's load share, friction used and planned, and how far the DCM is off its reference.
#[test]
#[ignore = "a trace, for reading"]
fn dbg_trace_a_wet_g1_crossing() {
    let case: usize = std::env::var("CASE").ok().and_then(|s| s.parse().ok()).unwrap_or(0);
    let from_x: f64 = std::env::var("FROM_X").ok().and_then(|s| s.parse().ok()).unwrap_or(1.0);
    let (speed, yaw0, across) = wet_cases()[case];
    let name = "g1";
    let (mut w, mut c) = robot(name, yaw0);
    let zone = FloorZone {
        bounds: [TO_DOCK_M - 1.4, -1.5, TO_DOCK_M + 1.5, 1.5],
        mu: WET,
        outer: 0.35,
        width: 0.55,
        smooth: false,
    };
    w.set_floor_zones(&[zone]).expect("zone");
    let target = [TO_DOCK_M, -across];
    let range = w.owner_links(name).expect("links");
    let weight = c.mass * G;
    let z0 = base(&mut w, name).0[2];
    let mut forces = Vec::new();
    let (mut t, mut next_cmd) = (0.0, 0.0);
    let mut last_feet: Vec<[f64; 3]> = Vec::new();
    let mut last_yaw: Vec<f64> = Vec::new();
    while t < 20.0 {
        let (p, yaw) = base(&mut w, name);
        if t >= next_cmd {
            next_cmd += DT;
            let [x, y] = c.telemetry.station;
            let d = (target[0] - x).hypot(target[1] - y);
            let err = wrap((target[1] - y).atan2(target[0] - x) - yaw);
            let v = if err.abs() > 0.8 {
                0.0
            } else {
                speed.min(APPROACH_GAIN * d) * err.cos()
            };
            c.set_base_command(v, 0.0, (YAW_GAIN * err).clamp(-TURN_RPS, TURN_RPS));
        }
        step_controlled(&mut w, std::slice::from_mut(&mut c), CONTROL_DT).expect("step");
        t += CONTROL_DT;
        if p[2] < 0.6 * z0 {
            println!("fell at {t:.3}");
            break;
        }
        w.link_contact_forces_into(&mut forces).expect("forces");
        let tl = &c.telemetry;
        let feet: Vec<[f64; 3]> = c.feet.iter().map(|f| forces[range.start + f.link]).collect();
        let vel: Vec<f64> = tl
            .feet_pos
            .iter()
            .enumerate()
            .map(|(i, q)| {
                last_feet
                    .get(i)
                    .map_or(0.0, |l| (q[0] - l[0]).hypot(q[1] - l[1]) / CONTROL_DT)
            })
            .collect();
        last_feet.clone_from(&tl.feet_pos);
        if p[0] < from_x {
            continue;
        }
        let poses = w.link_poses().expect("poses");
        let yaw_of = |g: usize| {
            let q = &poses[7 * g + 3..7 * g + 7];
            (2.0 * (q[0] * q[3] + q[1] * q[2])).atan2(1.0 - 2.0 * (q[2] * q[2] + q[3] * q[3]))
        };
        let yaws: Vec<f64> = c.feet.iter().map(|f| yaw_of(range.start + f.link)).collect();
        let yaw_rate: Vec<f64> = yaws
            .iter()
            .enumerate()
            .map(|(i, y)| last_yaw.get(i).map_or(0.0, |l| wrap(y - l) / CONTROL_DT))
            .collect();
        last_yaw.clone_from(&yaws);
        // The floor's moment on each foot about its sole centre and the plan's [N·m], over Σ f_n·r.
        let foot = |i: usize| {
            let (f, pl) = (feet[i], tl.foot_force_plan.get(i).copied().unwrap_or([0.0; 4]));
            let (mz, lever) = floor_twist(&w, range.start + c.feet[i].link);
            format!(
                "{}{} load {:.2}/{:.2} used {:.2}/{:.2} ft [{:+5.0} {:+5.0}]/[{:+5.0} {:+5.0}] v {:.2} wz {:+5.2} \
                mz {:+5.1}/{:+5.1} twist {:.2}/{:.2} mu {:.2}",
                if tl.stance[i] { "S" } else { "-" },
                i,
                f[2] / weight,
                pl[2] / weight,
                ratio(f),
                shear_over(&pl, f[2].max(1e-9)),
                f[0],
                f[1],
                pl[0],
                pl[1],
                vel[i],
                yaw_rate[i],
                mz,
                pl[3],
                mz.abs() / lever,
                pl[3].abs() / lever,
                zone.mu_at(tl.feet_pos[i][0], tl.feet_pos[i][1], DRY)
            )
        };
        println!(
            "t {t:6.3} x {:.3} step {:+.3} sw {:2} dcm err [{:+.3} {:+.3}] vrp-raw [{:+.3} {:+.3}] acc [{:+.2} {:+.2}] | {} | {} | {}",
            p[0],
            tl.step_t,
            tl.swing,
            tl.dcm[0] - tl.dcm_ref[0],
            tl.dcm[1] - tl.dcm_ref[1],
            tl.vrp_raw[0] - tl.vrp[0],
            tl.vrp_raw[1] - tl.vrp[1],
            tl.com_acc_des[0],
            tl.com_acc_des[1],
            foot(0),
            foot(1),
            tl.qp_status
        );
    }
}

/// The G1's table.
#[test]
fn g1_friction_use_by_load_walking_the_crossings_on_the_dry_floor() {
    table("g1");
}

/// Optimus's, at the same commands.
#[test]
fn optimus_friction_use_by_load_walking_the_crossings_on_the_dry_floor() {
    table("optimus");
}
