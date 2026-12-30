//! `baseline_survey CLASS COUNT [FIRST [THREADS]]`: how many random robots of a class move as they should under the
//! baseline controller (RC2-14, acceptance items 1 to 5). One JSON line for each robot, then one for the class.
//!
//! - `balancer` stands up from a lean of 8 degrees and must be at rest within 0.2 m of its place after ten seconds.
//! - `cart` drives a figure of eight, with a mean error below 5 cm.
//! - `quadruped` walks 5 m ahead at 0.3 m/s.
//! - `template` is no draw: the cart with four driven wheels, the one with two and two casters, both on the figure of
//!   eight, and the robots with 4, 6 and 8 legs on the 5 m.
//! - `stairs` is none either: robot number `i` is the quadruped as it comes, before five stairs of `i + 1` cm.
//!
//! The drives of a drawn robot are strong enough to hold it: a balancer in the lean, a cart on a slope of 15 degrees.
//! What a drive that is too weak does belongs to `design check`.
#![allow(clippy::print_stdout)] // its output is what this program is for

#[path = "../tests/control_baseline/plant.rs"]
mod plant;

use frob_control::baseline::{
    Plant, Shift,
    course::{Course, Path},
    pilot::{self, No, Trial},
};
use frob_design::{Design, Family};
use std::sync::atomic::{AtomicU64, Ordering};

type Failed = Box<dyn std::error::Error + Send + Sync>;
const G: f64 = 9.806_65;
const FRICTION: f64 = 0.8;
const SEED: u64 = 0x5243_322d_3134;
/// First edge of the stairs.
const FIRST_M: f64 = 0.8;
const TEMPLATES: u64 = 5;

struct Random(u64);

impl Random {
    fn next(&mut self) -> f64 {
        // splitmix64
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    }
    /// Every factor between the ends is as likely as any other of the same ratio.
    fn between(&mut self, low: f64, high: f64) -> f64 {
        low * (high / low).powf(self.next())
    }
}

type Fields = Vec<(&'static str, String)>;

/// Four digits are what a drawing states.
fn with(value: f64, unit: &str) -> String {
    format!("{value:.4}{unit}")
}

fn draw(class: &str, index: u64) -> Fields {
    let mut r = Random(SEED ^ index.wrapping_mul(0xd1b5_4a32_d192_ed03));
    match class {
        "stairs" => vec![],
        "template" if index < 2 => {
            let rear = if index == 0 { "driven" } else { "caster" };
            vec![("rear_left", rear.into()), ("rear_right", rear.into())]
        }
        "template" => vec![("legs", (2 * index).to_string())],
        "balancer" => {
            let mass = r.between(1., 50.);
            let radius = r.between(0.04, 0.2);
            // The mass sits above the axle, at most a metre over the floor.
            let height = radius + r.between(0.06, 0.8);
            let lean = mass * G * (height - radius) * 8_f64.to_radians().sin() / 2.;
            vec![
                ("body_mass", with(mass, "kg")),
                ("wheel_radius", with(radius, "m")),
                ("wheel_mass", with(mass * r.between(0.02, 0.08), "kg")),
                ("com_height", with(height, "m")),
                ("track", with(height * r.between(0.4, 1.2) + 0.1, "m")),
                ("axle_torque", with(lean * r.between(2., 6.), "Nm")),
            ]
        }
        "cart" => {
            let mass = r.between(1., 50.);
            let radius = r.between(0.04, 0.12);
            let base = r.between(3., 6.) * radius;
            let climb = mass * G * 15_f64.to_radians().sin() * radius / 2.;
            let mut fields = vec![
                ("body_mass", with(mass, "kg")),
                ("wheel_radius", with(radius, "m")),
                ("wheelbase", with(base, "m")),
                ("track", with(base * r.between(0.6, 1.1), "m")),
                ("axle_torque", with(climb * r.between(2., 6.), "Nm")),
            ];
            let rear = if r.next() < 0.5 { "driven" } else { "caster" };
            fields.push(("rear_left", rear.into()));
            fields.push(("rear_right", rear.into()));
            if rear == "caster" {
                fields.push(("caster_radius", with(0.6 * radius, "m")));
                fields.push(("caster_trail", with(0.35 * radius, "m")));
            }
            fields
        }
        _ => {
            let thigh = r.between(0.12, 0.3);
            let shank = thigh * r.between(0.85, 1.2);
            vec![
                ("thigh", with(thigh, "m")),
                ("shank", with(shank, "m")),
                ("hip_spacing", with(thigh * r.between(1.5, 2.4), "m")),
                ("hip_width", with(thigh * r.between(1., 1.7), "m")),
                (
                    "standing_height",
                    with((thigh + shank) * (0.8 + 0.12 * r.next()), "m"),
                ),
                ("body_mass", with(r.between(3., 15.), "kg")),
            ]
        }
    }
}

struct Row {
    fields: Fields,
    /// `None` if no such robot can be built.
    result: Option<Result<(Trial, f64, bool), String>>,
}

fn drive(class: &str, index: u64, fields: &Fields) -> Option<Result<(Trial, f64, bool), String>> {
    let class = match class {
        "template" if index < 2 => "cart",
        other => other,
    };
    let rise = (class == "stairs").then_some(0.01 * (index + 1) as f64);
    let family = match class {
        "balancer" => Family::Balancer,
        "cart" => Family::Cart,
        _ => Family::Legged,
    };
    let edits: Vec<(&str, &str)> = fields.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let design = Design::new(family).ok()?.edited(&edits).ok()?.0;
    let mut robot = plant::stand(&design, FRICTION, rise.map(|r| (r, FIRST_M))).ok()?;
    let how = (robot.inputs.as_slice(), robot.timing);
    let made = pilot::synthesize(&robot.m, how.0, how.1, G, FRICTION, &mut robot.sim);
    let mut pilot = match made {
        Ok((_, pilot)) => pilot,
        Err(No::NotSynthesizable { reason, .. } | No::Failed { reason }) => {
            return Some(Err(format!("no controller: {reason}")));
        }
    };
    if let (pilot::Pilot::Walking(c), Some(rise), Some(foot)) =
        (&mut pilot, rise, design.number("foot_radius"))
    {
        c.know(plant::known(rise, FIRST_M, foot));
    }
    let trial = (|| {
        let lean = if class == "balancer" { 8_f64 } else { 0. };
        let start = pilot.start(lean.to_radians());
        robot.sim.place(&start, &Shift::default())?;
        let here = robot.sim.sense()?;
        let usual = pilot.usual_speed(G);
        let length = pilot.length_m();
        let (course, rest_s) = match class {
            "balancer" => (pilot.ahead(&here, 0., usual, G), 9.5),
            "cart" => {
                let radius_m = (2. * length).max(0.5);
                let (from, heading) = pilot.place(&here);
                let path = Path::Eight {
                    from,
                    heading,
                    radius_m,
                };
                let whole = Course {
                    path,
                    length_m: Path::eight_length(radius_m),
                    ..pilot.ahead(&here, 0., usual, G)
                };
                (whole, 3.)
            }
            "stairs" => {
                let whole = FIRST_M + f64::from(plant::STEPS) * plant::GOING_M + 0.6;
                (pilot.ahead(&here, whole, usual, G), 3.)
            }
            _ => (pilot.ahead(&here, 5., 0.3, G), 3.),
        };
        let watch = |_, _: &_, _: &_| true;
        let t = pilot::run(
            &mut pilot,
            &mut robot.sim,
            how,
            &course,
            (&start, rest_s),
            watch,
        )?;
        let good = !t.fell
            && match class {
                "balancer" => t.end_error_m < 0.2 && t.end_speed_m_s < 0.05,
                "cart" => t.mean_error_m < 0.05 && t.arrived(length, G),
                _ => t.arrived(length, G),
            };
        Ok((t, length, good))
    })();
    Some(trial)
}

/// The share and its 95 % interval after Wilson.
fn share(good: u64, all: u64) -> [f64; 3] {
    let (n, p, z) = (all as f64, good as f64 / all as f64, 1.959_964);
    let middle = (p + z * z / (2. * n)) / (1. + z * z / n);
    let half = z / (1. + z * z / n) * (p * (1. - p) / n + z * z / (4. * n * n)).sqrt();
    [p, middle - half, middle + half]
}

fn json(index: u64, row: &Row) -> String {
    let fields: Vec<String> = row
        .fields
        .iter()
        .map(|(k, v)| format!("\"{k}\":\"{v}\""))
        .collect();
    let result = match &row.result {
        None => "\"built\":false".to_owned(),
        Some(Err(reason)) => format!("\"built\":true,\"good\":false,\"reason\":{reason:?}"),
        Some(Ok((t, length, good))) => format!(
            "\"built\":true,\"good\":{good},\"length_m\":{length:.4},\"fell\":{},\"seconds\":{:.2},\"gone_m\":{:.3},\
             \"mean_error_m\":{:.4},\"most_error_m\":{:.4},\"end_error_m\":{:.4},\"end_speed_m_s\":{:.4},\"worst_tilt_deg\":{:.2}",
            t.fell,
            t.seconds,
            t.gone_m,
            t.mean_error_m,
            t.most_error_m,
            t.end_error_m,
            t.end_speed_m_s,
            t.worst_tilt_rad.to_degrees()
        ),
    };
    format!(
        "{{\"index\":{index},\"fields\":{{{}}},{result}}}",
        fields.join(",")
    )
}

fn main() -> Result<(), Failed> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let class = args.first().map_or("", String::as_str);
    if !["balancer", "cart", "quadruped", "template", "stairs"].contains(&class) {
        return Err("a class: balancer, cart, quadruped, template or stairs".into());
    }
    let number = |i: usize, usual: u64| args.get(i).map_or(Ok(usual), |a| a.parse::<u64>());
    let (mut count, first, threads) = (number(1, 200)?, number(2, 0)?, number(3, 4)?);
    if class == "template" {
        count = count.min(TEMPLATES.saturating_sub(first));
    }
    if !(1..=8).contains(&threads) {
        return Err("1 to 8 threads".into());
    }
    let next = AtomicU64::new(first);
    let mut rows: Vec<(u64, Row)> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                scope.spawn(|| {
                    let mut mine = Vec::new();
                    loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        if index >= first + count {
                            return mine;
                        }
                        let fields = draw(class, index);
                        let result = drive(class, index, &fields);
                        mine.push((index, Row { fields, result }));
                    }
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|w| w.join().expect("a worker panicked"))
            .collect()
    });
    rows.sort_by_key(|(index, _)| *index);
    for (index, row) in &rows {
        println!("{}", json(*index, row));
    }
    let built = rows.iter().filter(|(_, r)| r.result.is_some()).count() as u64;
    let good = rows
        .iter()
        .filter(|(_, r)| matches!(r.result, Some(Ok((_, _, true)))))
        .count() as u64;
    if built == 0 {
        return Err("none of the drawn robots can be built".into());
    }
    let [p, low, high] = share(good, built);
    println!(
        "{{\"class\":\"{class}\",\"drawn\":{},\"built\":{built},\"good\":{good},\"share\":{p:.4},\"low\":{low:.4},\"high\":{high:.4}}}",
        rows.len()
    );
    Ok(())
}
