//! Random robots, checked and then held on the mission's slope in the referee (RC2-13, acceptance item 4).
//!
//! The check decides from its own balance of forces. The simulation knows nothing of it: the same robot stands
//! on a floor under a tilted gravity, with servos that hold its pose and give at most the stated torque.
use frob_analyze::check::{
    Given, Severity, Site, check,
    statics::{Ground, Stand, stand, tipping_slope, uphill_headings},
};
use frob_design::{Design, Family};
use frob_fsim::{
    mechanism::{Effort, Mechanism},
    referee::{
        Rational,
        scene::{RefereeScene, SceneOptions},
    },
};

pub type Failed = Box<dyn std::error::Error + Send + Sync>;

/// The two hundred robots are the first of this seed.
pub const SEED: u64 = 0x5243_322d_3133;
/// Only a failure by more than this has to show in the simulation.
pub const CLEAR: f64 = 0.02;
const SECONDS: u64 = 5;
const STEPS_PER_S: u64 = 500;
/// A servo gives all it has at this error, so a pose that is held sags by less.
const FULL_EFFORT_AT_RAD: f64 = 0.05;
const DAMPING_TIME_S: f64 = 0.03;
/// The robot has let go of its pose when its body has moved or turned this much.
const MOVED_M: f64 = 0.1;
const TILTED_DEG: f64 = 10.;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Cart,
    /// The legged template. It states no torque, so only its tipping can be compared.
    Legs,
    /// The same legs as a MJCF file with motors, read by the import.
    Import,
}

impl Kind {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Cart => "cart",
            Self::Legs => "legs",
            Self::Import => "import",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Row {
    pub index: u64,
    pub kind: Kind,
    pub edits: String,
    pub friction: f64,
    pub slope_rad: f64,
    /// The heading that the check calls the hardest. The simulation uses this one.
    pub uphill_rad: f64,
    /// Every finding of the severity *fails*.
    pub codes: Vec<&'static str>,
    /// The worse of too little torque and tipping, and how much is missing: infinitely much where nothing is there.
    pub short: Option<(&'static str, f64)>,
    /// When the pose was lost, or `None` if it held to the end.
    pub lost_at_s: Option<f64>,
    pub moved_m: f64,
    pub tilted_deg: f64,
}

impl Row {
    /// Failed by torque or tipping by more than the margin that must show.
    pub fn clear(&self) -> bool {
        self.short.is_some_and(|(_, by)| by > CLEAR)
    }

    pub fn json(&self) -> String {
        let codes: Vec<String> = self.codes.iter().map(|c| format!("\"{c}\"")).collect();
        let (code, by) = match self.short {
            // JSON has no infinity: nothing at all is there to compare the need with.
            Some((code, by)) if by.is_infinite() => (format!("\"{code}\""), "null".into()),
            Some((code, by)) => (format!("\"{code}\""), format!("{by:.6}")),
            None => ("null".into(), "null".into()),
        };
        format!(
            "{{\"index\":{},\"kind\":\"{}\",\"edits\":\"{}\",\"friction\":{:.3},\"slope_deg\":{:.3},\"uphill_deg\":{:.3},\
             \"fails\":[{}],\"code\":{code},\"short_by\":{by},\"clear\":{},\"lost_at_s\":{},\"moved_m\":{:.6},\
             \"tilted_deg\":{:.4}}}",
            self.index,
            self.kind.name(),
            self.edits,
            self.friction,
            self.slope_rad.to_degrees(),
            self.uphill_rad.to_degrees(),
            codes.join(","),
            self.clear(),
            self.lost_at_s.map_or("null".into(), |t| format!("{t:.3}")),
            self.moved_m,
            self.tilted_deg,
        )
    }
}

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        // splitmix64
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn whole(&mut self, lo: u64, hi: u64) -> u64 {
        lo + self.next() % (hi - lo + 1)
    }
    fn real(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn mm(&mut self, lo: u64, hi: u64) -> String {
        format!("{}mm", self.whole(lo, hi))
    }
}

fn draw(random: &mut Random, kind: Kind) -> Vec<(&'static str, String)> {
    let mut fields = vec![("rated_payload", format!("{}g", random.whole(0, 8000)))];
    if kind == Kind::Cart {
        fields.extend([
            ("payload_x", random.mm(0, 120)),
            ("payload_y", random.mm(0, 60)),
            ("body_mass", format!("{}g", random.whole(800, 12_000))),
            ("track", random.mm(170, 400)),
            ("wheelbase", random.mm(290, 540)),
            ("wheel_radius", random.mm(30, 100)),
        ]);
        if random.whole(0, 1) == 1 {
            fields.extend([
                ("rear_left", "driven".into()),
                ("rear_right", "driven".into()),
            ]);
        }
    } else {
        fields.extend([
            ("legs", (2 * random.whole(2, 3)).to_string()),
            ("payload_x", random.mm(0, 80)),
            ("payload_y", random.mm(0, 60)),
            ("body_mass", format!("{}g", random.whole(3000, 15_000))),
            ("hip_spacing", random.mm(275, 420)),
            ("hip_width", random.mm(165, 300)),
            ("standing_height", random.mm(300, 380)),
            ("foot_radius", random.mm(20, 40)),
        ]);
    }
    fields
}

fn edited(base: &Design, edits: &[(&'static str, String)]) -> Option<Design> {
    let edits: Vec<(&str, &str)> = edits.iter().map(|(k, v)| (*k, v.as_str())).collect();
    base.edited(&edits).ok().map(|(design, _)| design)
}

/// The heading and the share of the hardest joint when the robot stands on the slope.
fn hardest(m: &Mechanism, site: &Site) -> Result<Option<(f64, f64)>, Failed> {
    let mut worst: Option<(f64, f64)> = None;
    for uphill_rad in uphill_headings(m) {
        let ground = Ground {
            gravity_m_s2: site.gravity_m_s2,
            slope_rad: site.slope_rad.value,
            uphill_rad,
            friction: site.friction.value,
        };
        let held = stand(m, &ground).map_err(|e| format!("{e:?}"))?;
        if let Stand::Holds {
            worst_share: Some(share),
            ..
        } = held
            && worst.is_none_or(|(_, w)| share > w)
        {
            worst = Some((uphill_rad, share));
        }
    }
    Ok(worst)
}

fn with_limit(m: &Mechanism, limit: f64) -> Mechanism {
    let mut m = m.clone();
    for l in &mut m.links {
        if l.effort != Effort::Passive {
            l.effort = Effort::Limit(limit);
        }
    }
    m
}

/// The file without its own drives: the servos below take their place.
fn undriven(mjcf: &str) -> Result<String, Failed> {
    let (head, rest) = mjcf.split_once("<actuator>").ok_or("no drives")?;
    let (_, tail) = rest
        .split_once("</actuator>")
        .ok_or("no end of the drives")?;
    Ok(format!("{head}{tail}"))
}

/// A motor for every drive: the torque limit stands once in the force range and once in the control range
/// behind a gear, so that the import has to read both.
fn with_motors(mjcf: &str, drives: &[String], limit: f64) -> Result<String, Failed> {
    let motors: Vec<String> = drives
        .iter()
        .enumerate()
        .map(|(i, joint)| {
            if i % 2 == 0 {
                format!(r#"<motor name="{joint}" joint="{joint}" gear="1" forcelimited="true" forcerange="-{limit} {limit}"/>"#)
            } else {
                let turn = limit / 8.;
                format!(r#"<motor name="{joint}" joint="{joint}" gear="8" ctrllimited="true" ctrlrange="-{turn} {turn}"/>"#)
            }
        })
        .collect();
    let bare = undriven(mjcf)?;
    let end = bare.rfind("</mujoco>").ok_or("no end of the file")?;
    Ok(format!(
        "{}<actuator>{}</actuator>{}",
        &bare[..end],
        motors.concat(),
        &bare[end..]
    ))
}

/// Draws one robot, checks it, and holds it on the slope.
pub fn row(seed: u64, index: u64) -> Result<Row, Failed> {
    let kind = [
        Kind::Cart,
        Kind::Import,
        Kind::Cart,
        Kind::Import,
        Kind::Legs,
    ][(index % 5) as usize];
    let mut random = Random(seed ^ index.wrapping_mul(0xd134_2543_de82_ef95));
    let family = if kind == Kind::Cart {
        Family::Cart
    } else {
        Family::Legged
    };
    let base = Design::new(family)?;
    // A template refuses parts in the same place, so some draws are no robots.
    let (mut edits, mut design) = (0..200)
        .find_map(|_| {
            let edits = draw(&mut random, kind);
            edited(&base, &edits).map(|design| (edits, design))
        })
        .ok_or("no robot in 200 draws")?;
    let site = Site {
        slope_rad: Given::mission(random.real(3., 32.).to_radians()),
        friction: Given::mission(random.real(0.7, 1.2)),
        ..Site::default()
    };

    // Torques around what it needs, so that both answers occur and many are close.
    let first = design.compile(true)?.mechanism();
    let need = hardest(&with_limit(&first, 1.), &site)?.map_or(1., |(_, share)| share);
    let limit = (need * random.real(0.5, 1.8)).max(0.02);
    let limit = (limit * 1000.).round() / 1000.;
    if kind == Kind::Cart {
        edits.push(("axle_torque", format!("{limit}Nm")));
        design = edited(&base, &edits).ok_or("the torque was refused")?;
    }
    let robot = design.compile(true)?;
    let mjcf = robot.mjcf()?;
    let drives: Vec<String> = first
        .links
        .iter()
        .filter(|l| l.effort != Effort::Passive)
        .map(|l| l.name.clone())
        .collect();
    let mechanism = if kind == Kind::Import {
        let file = with_motors(&mjcf, &drives, limit)?;
        RefereeScene::from_mjcf(&file, &SceneOptions::default())
            .map_err(|e| e.to_string())?
            .mechanism()?
    } else {
        robot.mechanism()
    };

    let found = check(&mechanism, &site, None);
    let fails: Vec<_> = found
        .iter()
        .filter(|f| f.severity == Severity::Fails)
        .collect();
    let short = fails
        .iter()
        .filter(|f| matches!(f.code, "tips-over" | "too-weak-to-stand"))
        .filter_map(|f| Some((f.code, f.margin?.short_by())))
        .max_by(|a, b| a.1.total_cmp(&b.1));
    let tips = uphill_headings(&mechanism)
        .into_iter()
        .filter_map(|h| Some((h, tipping_slope(&mechanism, h)?)))
        .min_by(|a, b| a.1.total_cmp(&b.1));
    let weak = hardest(&mechanism, &site)?;
    let uphill_rad = match short {
        Some(("tips-over", _)) => tips.map(|(h, _)| h),
        _ => weak.map(|(h, _)| h).or(tips.map(|(h, _)| h)),
    }
    .unwrap_or(0.);

    // Template legs have no limit. Their servos must not be what gives way, so they get twenty times the need.
    let most = |l: &frob_fsim::mechanism::Link| match l.effort {
        Effort::Limit(most) => most,
        _ => (20. * need).max(20.),
    };
    let servos: Vec<(String, f64)> = mechanism
        .links
        .iter()
        .filter(|l| l.effort != Effort::Passive)
        .map(|l| (l.name.clone(), most(l)))
        .collect();
    let (lost_at_s, moved_m, tilted_deg) = hold(&undriven(&mjcf)?, &site, uphill_rad, &servos)?;
    Ok(Row {
        index,
        kind,
        edits: edits
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(" "),
        friction: site.friction.value,
        slope_rad: site.slope_rad.value,
        uphill_rad,
        codes: fails.iter().map(|f| f.code).collect(),
        short,
        lost_at_s,
        moved_m,
        tilted_deg,
    })
}

/// Holds the rest pose on a slope for five seconds. Returns when it was lost and the largest motion of the body.
fn hold(
    mjcf: &str,
    site: &Site,
    uphill_rad: f64,
    servos: &[(String, f64)],
) -> Result<(Option<f64>, f64, f64), Failed> {
    let (g, slope) = (site.gravity_m_s2, site.slope_rad.value);
    let pull = [
        -g * slope.sin() * uphill_rad.cos(),
        -g * slope.sin() * uphill_rad.sin(),
        -g * slope.cos(),
    ];
    let tilted = mjcf.replacen(
        r#"<option timestep="0.002"/>"#,
        &format!(
            r#"<option timestep="0.002" gravity="{} {} {}"/>"#,
            pull[0], pull[1], pull[2]
        ),
        1,
    );
    if tilted == mjcf {
        return Err("the file has no option line to tilt".into());
    }
    let mut scene =
        RefereeScene::from_mjcf(&tilted, &SceneOptions::default()).map_err(|e| e.to_string())?;
    let read = scene.facts().gravity_m_s2;
    if read.iter().zip(pull).any(|(a, b)| (a - b).abs() > 1e-9) {
        return Err(format!("gravity is {read:?}, not {pull:?}").into());
    }
    let floor = scene
        .lowest_point_m()
        .map_err(|e| e.to_string())?
        .ok_or("no shapes")?;
    scene
        .add_ground(floor, site.friction.value)
        .map_err(|e| e.to_string())?;
    for (joint, most) in servos {
        let kp = most / FULL_EFFORT_AT_RAD;
        scene
            .add_servo(joint, kp, kp * DAMPING_TIME_S, *most)
            .map_err(|e| e.to_string())?;
    }
    let body = scene.facts().link_names.first().ok_or("no links")?.clone();
    let targets = vec![0.; servos.len()];
    let start = scene.link_motion(&body).map_err(|e| e.to_string())?;
    let step = Rational::new(1, STEPS_PER_S).ok_or("no step")?;
    let (mut moved, mut turned) = (0f64, 0f64);
    for k in 1..=SECONDS * STEPS_PER_S {
        scene.step(&targets, step).map_err(|e| e.to_string())?;
        let now = scene.link_motion(&body).map_err(|e| e.to_string())?;
        let away: f64 = (0..3)
            .map(|i| (now.position_m[i] - start.position_m[i]).powi(2))
            .sum();
        let same: f64 = now
            .quat_wxyz
            .iter()
            .zip(start.quat_wxyz)
            .map(|(a, b)| a * b)
            .sum();
        moved = moved.max(away.sqrt());
        turned = turned.max((2. * same.abs().min(1.).acos()).to_degrees());
        if moved > MOVED_M || turned > TILTED_DEG {
            return Ok((Some(k as f64 / STEPS_PER_S as f64), moved, turned));
        }
    }
    Ok((None, moved, turned))
}
