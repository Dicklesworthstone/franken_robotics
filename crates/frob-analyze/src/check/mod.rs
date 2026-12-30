//! What is wrong with a robot before anything is simulated (RC2-13).
//!
//! The input is a [`Mechanism`]: links, joints and supports, with no family names. Each stage either decides
//! or says which number it lacks; an undecided stage is never a pass.
pub mod lip;
mod lp;
pub mod mission;
pub mod modes;
pub mod repair;
pub mod rolling;
pub mod speed;
pub mod statics;
pub mod step;
pub mod symmetry;

pub use lp::Failure;

use frob_core::mechanism::{Effort, Link, Mechanism, Motion};
use rolling::{Moving, askew, striding, treads, under_way};
use statics::{Base, Ground, Stand, base, friction_needed, hold, stand, tipping, uphill_headings};
use std::f64::consts::{PI, SQRT_2};

/// Friction beyond this is not a floor.
const MOST_FRICTION: f64 = 3.;

/// Where a threshold comes from. A finding prints it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum From {
    Mission,
    /// The hard end of a range that the mission states.
    Range,
    Default,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Given<T> {
    pub value: T,
    pub from: From,
}

impl<T> Given<T> {
    pub const fn default(value: T) -> Self {
        Self {
            value,
            from: From::Default,
        }
    }
    pub const fn mission(value: T) -> Self {
        Self {
            value,
            from: From::Mission,
        }
    }
}

/// What the robot is asked to do, each value at the hard end of its range.
#[derive(Debug, Clone, PartialEq)]
pub struct Site {
    pub gravity_m_s2: f64,
    pub friction: Given<f64>,
    /// The other end of a range of friction. The floor brakes most there what the robot drags.
    pub highest_friction: Option<Given<f64>>,
    pub slope_rad: Given<f64>,
    /// Asked for on the slope, forwards and backwards.
    pub acceleration_m_s2: Given<f64>,
    pub speed_m_s: Given<f64>,
    pub lip_height_m: Given<f64>,
    pub lip_edge_radius_m: Given<f64>,
    /// Lower lips on the way, each with an edge that is sharper than on all higher ones: height and edge radius. A small
    /// wheel may find one of them harder.
    pub sharper_lips: Vec<[Given<f64>; 2]>,
}

impl Default for Site {
    /// Indoors: a ramp of 1:12 (4.76 degrees, the steepest that building codes allow), a door sill of 10 mm
    /// with a 2 mm edge, rubber on a smooth floor at 0.7, and a slow walk of 0.5 m/s reached in a second.
    fn default() -> Self {
        Self {
            gravity_m_s2: 9.80665,
            friction: Given::default(0.7),
            highest_friction: None,
            slope_rad: Given::default(0.083_141_231_888_441_22),
            acceleration_m_s2: Given::default(0.5),
            speed_m_s: Given::default(0.5),
            lip_height_m: Given::default(0.01),
            lip_edge_radius_m: Given::default(0.002),
            sharper_lips: Vec::new(),
        }
    }
}

impl Site {
    /// Whether the robot is to go anywhere. If not, it need only stand.
    fn moves(&self) -> bool {
        self.speed_m_s.value > 0. || self.acceleration_m_s2.value > 0.
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Fails,
    Warns,
    /// Not decided, because a number is missing.
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stage {
    WellFormed,
    Standing,
    Strength,
    Speed,
    Obstacles,
    Control,
    Symmetry,
    Energy,
}

impl Stage {
    pub const ALL: [Self; 8] = [
        Self::WellFormed,
        Self::Standing,
        Self::Strength,
        Self::Speed,
        Self::Obstacles,
        Self::Control,
        Self::Symmetry,
        Self::Energy,
    ];
}

/// How a stage ended. A stage with an open question is never passed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Passed,
    Refused,
    Undecided,
    /// The robot is not well formed, so no later number would mean anything.
    NotRun,
}

/// The one finding about a robot that a [`Mechanism`] cannot stand for.
pub fn not_covered(reason: &str) -> Finding {
    let mut notes = Notes(Vec::new());
    let what = format!("this check does not cover the robot: {reason}");
    notes
        .add(Stage::WellFormed, Severity::Unknown, "not-covered", what)
        .missing = Some("a tree of links on a floor, with one drive for each joint".into());
    notes.0.remove(0)
}

/// The state of every stage after [`check`].
pub fn stages(found: &[Finding]) -> [(Stage, Status); 8] {
    let any = |stage, severity| {
        found
            .iter()
            .any(|f| f.stage == stage && f.severity == severity)
    };
    // Parts in the same place leave every other question open to an answer.
    let stopped = found.iter().any(|f| {
        f.stage == Stage::WellFormed && f.severity != Severity::Warns && f.code != "overlap"
    });
    Stage::ALL.map(|stage| {
        let status = if any(stage, Severity::Fails) {
            Status::Refused
        } else if stopped {
            Status::NotRun
        } else if any(stage, Severity::Unknown) {
            Status::Undecided
        } else {
            Status::Passed
        };
        (stage, status)
    })
}

/// What the robot has and what it needs, in one unit. It is enough while `has >= needs`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Margin {
    pub has: f64,
    pub needs: f64,
    pub unit: &'static str,
}

impl Margin {
    /// How far the need goes beyond what is there, as a part of what is there. Negative if there is room.
    /// Infinite if nothing is there: a robot whose weight is beside its feet tips at an angle below zero.
    pub fn short_by(&self) -> f64 {
        if self.has > 0. {
            self.needs / self.has - 1.
        } else {
            f64::INFINITY
        }
    }
    /// How far it is from enough, as a part of what it needs: negative while it is not enough. A flat floor
    /// needs an angle of zero, so angles count against one degree at least.
    pub fn slack(&self) -> f64 {
        let least = if self.unit == "deg" { 1. } else { 0. };
        (self.has - self.needs) / self.needs.max(least)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    pub stage: Stage,
    pub severity: Severity,
    pub code: &'static str,
    pub what: String,
    pub margin: Option<Margin>,
    /// The links it is about, as the model names them. The caller maps them to fields of the design.
    pub links: Vec<String>,
    /// For an undecided stage: the input that would decide it.
    pub missing: Option<String>,
    /// Which thresholds of the site it used, and where they come from.
    pub used: Vec<(&'static str, f64, From)>,
}

struct Notes(Vec<Finding>);

impl Notes {
    fn add(
        &mut self,
        stage: Stage,
        severity: Severity,
        code: &'static str,
        what: String,
    ) -> &mut Finding {
        self.0.push(Finding {
            stage,
            severity,
            code,
            what,
            margin: None,
            links: Vec::new(),
            missing: None,
            used: Vec::new(),
        });
        let last = self.0.len() - 1;
        &mut self.0[last]
    }
    /// A stage whose arithmetic failed has decided nothing.
    fn failed(&mut self, stage: Stage, e: Failure) {
        self.add(
            stage,
            Severity::Unknown,
            "not-computed",
            format!("this stage could not be computed: {e:?}"),
        )
        .missing =
            Some("a model whose masses and lengths differ by fewer orders of magnitude".into());
    }
}

/// How late a command acts: the time from a reading to its command, and the time between two commands.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Loop {
    pub delay_s: f64,
    pub period_s: f64,
}

/// All findings, the worst first, and within one severity in the order of the stages.
pub fn check(m: &Mechanism, site: &Site, control: Option<Loop>) -> Vec<Finding> {
    let mut notes = Notes(Vec::new());
    if well_formed(m, &mut notes) {
        overlapping(m, &mut notes);
        let stays = weight_stays(m, site, &mut notes);
        if stays {
            standing(m, site, &mut notes);
        }
        if driven(m, site, &mut notes) && site.moves() {
            if stays {
                legs(m, site, &mut notes);
            }
            pace(m, site, &mut notes);
        }
        if stays && site.moves() {
            obstacles(m, site, &mut notes);
        }
        if stays {
            balancing(m, site, control, &mut notes);
        }
        mirrors(m, &mut notes);
    }
    let mut found = notes.0;
    found.sort_by_key(|f| (f.severity, f.stage));
    found
}

/// Problems that make every later number meaningless. Returns whether the rest can be computed.
fn well_formed(m: &Mechanism, notes: &mut Notes) -> bool {
    let before = notes.0.len();
    let mut bad = |code, link: Option<usize>, what: String| {
        notes
            .add(Stage::WellFormed, Severity::Fails, code, what)
            .links = link.map(|i| m.links[i].name.clone()).into_iter().collect();
    };
    if m.links.is_empty() {
        bad("no-links", None, "the robot has no links".into());
    }
    for (i, l) in m.links.iter().enumerate() {
        let finite = l.center.iter().chain(&l.inertia).all(|x| x.is_finite());
        if !(finite && l.mass_kg.is_finite() && l.mass_kg >= 0.) {
            bad(
                "bad-mass",
                Some(i),
                format!("`{}` has a mass of {} kg", l.name, l.mass_kg),
            );
        }
        if l.parent.is_some_and(|p| p >= i) {
            bad(
                "unconnected",
                Some(i),
                format!("`{}` hangs from a link that comes after it", l.name),
            );
        }
        if l.parent.is_none() && i > 0 {
            bad(
                "unconnected",
                Some(i),
                format!("`{}` is not connected to `{}`", l.name, m.links[0].name),
            );
        }
        if let Motion::Turn { axis, .. } | Motion::Slide { axis } = l.motion {
            let long = statics::dot(axis, axis).sqrt();
            if long.is_nan() || (long - 1.).abs() >= 1e-6 {
                bad(
                    "bad-axis",
                    Some(i),
                    format!("the joint axis of `{}` has length {long}, not 1", l.name),
                );
            }
        }
        if let Some([back, forth]) = l.effort.most()
            && !(back >= 0. && forth >= 0. && back.max(forth) > 0. && (back + forth).is_finite())
        {
            let what = if back == forth {
                format!("the drive of `{}` has a limit of {forth}", l.name)
            } else {
                format!(
                    "the drive of `{}` has the limits {back} backwards and {forth} forwards",
                    l.name
                )
            };
            bad("no-torque", Some(i), what);
        }
    }
    if m.supports.is_empty() {
        bad(
            "no-support",
            None,
            "nothing of the robot touches the floor in its rest pose".into(),
        );
    }
    if m.mass_kg() == 0. && !m.links.is_empty() {
        bad("bad-mass", None, "the robot has no mass".into());
    }
    notes.0.len() == before
}

fn overlapping(m: &Mechanism, notes: &mut Notes) {
    if m.overlaps.is_empty() {
        return;
    }
    let name = |i: usize| m.links[i].name.as_str();
    let pairs: Vec<String> = m
        .overlaps
        .iter()
        .map(|&(a, b)| format!("`{}` and `{}`", name(a), name(b)))
        .collect();
    let mut links: Vec<String> = Vec::new();
    for &(a, b) in &m.overlaps {
        for i in [a, b] {
            if !links.iter().any(|l| l == name(i)) {
                links.push(name(i).into());
            }
        }
    }
    let what = format!(
        "in the start pose these parts are in the same place: {}",
        pairs.join(", ")
    );
    notes
        .add(Stage::WellFormed, Severity::Fails, "overlap", what)
        .links = links;
}

/// Whether the weight of the robot is where the start pose has it. A limb that swings leaves every question open that depends
/// on that.
fn weight_stays(m: &Mechanism, site: &Site, notes: &mut Notes) -> bool {
    let loose = statics::swinging(m);
    if loose.is_empty() {
        return true;
    }
    let names: Vec<String> = loose.iter().map(|&i| m.links[i].name.clone()).collect();
    let lip = site.moves() && site.lip_height_m.value > 0.;
    for (stage, asks) in [
        (Stage::Standing, "whether it stands"),
        (Stage::Strength, "what its drives must hold"),
        (Stage::Obstacles, "whether it gets over the lip"),
        (Stage::Control, "whether it stays up"),
    ] {
        if stage == Stage::Obstacles && !lip {
            continue;
        }
        let what = format!(
            "{asks} is open: no drive holds {}, so its weight does not stay where the start pose has it",
            names.join(", ")
        );
        let f = notes.add(stage, Severity::Unknown, "limb-swings", what);
        f.missing = Some("a run in simulation".into());
        f.links.clone_from(&names);
    }
    false
}

/// A question that a wheel leaves open which stands askew to the way.
fn not_decided(
    m: &Mechanism,
    askew: &[usize],
    stage: Stage,
    code: &'static str,
    question: &str,
    notes: &mut Notes,
) {
    let names: Vec<String> = askew.iter().map(|&i| m.links[i].name.clone()).collect();
    let what = format!(
        "{question} is open: {} stands askew to the way, and how much that brakes depends on the path the robot takes",
        names.join(", ")
    );
    let f = notes.add(stage, Severity::Unknown, code, what);
    f.missing = Some("a run in simulation".into());
    f.links = names;
}

fn degrees(rad: f64) -> f64 {
    rad.to_degrees()
}

/// "uphill forwards", "uphill to the left", for a heading from the robot's x axis.
fn toward(heading: f64) -> &'static str {
    const NAMES: [&str; 8] = [
        "facing uphill",
        "facing uphill to its right",
        "with its left side uphill",
        "facing downhill to its right",
        "facing downhill",
        "facing downhill to its left",
        "with its right side uphill",
        "facing uphill to its left",
    ];
    NAMES[(heading / (PI / 4.)).round().rem_euclid(8.) as usize % 8]
}

/// The torque of a joint in the stand that is hardest on it.
struct Demand {
    size: f64,
    joint: usize,
    torque: f64,
    heading: f64,
    friction: Given<f64>,
}

/// The strongest demands over all headings: among the drives with a stated limit by its share, and among the others by the
/// torque itself.
#[derive(Default)]
struct Demands {
    stated: Option<Demand>,
    silent: Option<Demand>,
}

impl Demands {
    fn take(&mut self, joints: &[statics::Joint], heading: f64, friction: Given<f64>) {
        for j in joints {
            let (place, size) = match j.share {
                Some(share) => (&mut self.stated, share),
                None => (&mut self.silent, j.torque.abs()),
            };
            if place.as_ref().is_none_or(|d| size > d.size) {
                *place = Some(Demand {
                    size,
                    joint: j.link,
                    torque: j.torque,
                    heading,
                    friction,
                });
            }
        }
    }
}

/// Whether a drive moves anything that the robot stands on.
fn pushes(m: &Mechanism) -> bool {
    let moves = |j: usize| {
        m.links[j].effort != Effort::Passive && m.supports.iter().any(|s| m.carries(j, s.link))
    };
    (0..m.links.len()).any(moves)
}

/// A robot that is asked to move needs a drive that can do it. Returns whether it has one.
fn driven(m: &Mechanism, site: &Site, notes: &mut Notes) -> bool {
    let (speed, acceleration) = (site.speed_m_s, site.acceleration_m_s2);
    let has = pushes(m);
    if !has && site.moves() {
        let what = if m.links.iter().any(|l| l.effort != Effort::Passive) {
            "no drive of it moves anything that touches the floor"
        } else {
            "it has no drive"
        };
        let f = notes.add(
            Stage::Strength,
            Severity::Fails,
            "no-drive",
            format!("{what}, and the mission has it move at {} m/s", speed.value),
        );
        f.links = loose(m);
        f.used = vec![
            ("speed_m_s", speed.value, speed.from),
            ("acceleration_m_s2", acceleration.value, acceleration.from),
        ];
    }
    has
}

fn standing(m: &Mechanism, site: &Site, notes: &mut Notes) {
    let on = |slope_rad: f64, uphill_rad: f64| Ground {
        gravity_m_s2: site.gravity_m_s2,
        slope_rad,
        uphill_rad,
        friction: site.friction.value,
    };
    let slope = site.slope_rad.value;
    let used = [
        ("slope_rad", slope, site.slope_rad.from),
        ("friction", site.friction.value, site.friction.from),
    ];
    let headings = uphill_headings(m);
    let shape = base(m);

    // Tipping: the exact angle from the support area; a balancing robot only tips across its line.
    let tips = headings
        .iter()
        .filter_map(|&h| tipping(m, h).map(|(s, over)| (s, h, over)))
        .min_by(|a, b| a.0.total_cmp(&b.0));
    if let Some((angle, heading, over)) = tips
        && angle < slope
    {
        let f = notes.add(
            Stage::Standing,
            Severity::Fails,
            "tips-over",
            if angle < 0. {
                format!(
                    "it falls over on a flat floor: its weight lies {:.1} degrees beyond the edge of what it stands on",
                    degrees(-angle)
                )
            } else {
                format!(
                    "it tips over {} on a slope of {:.1} degrees; the mission has {:.1}",
                    toward(heading),
                    degrees(angle),
                    degrees(slope)
                )
            },
        );
        f.margin = Some(Margin {
            has: degrees(angle),
            needs: degrees(slope),
            unit: "deg",
        });
        f.links = over.iter().map(|&i| m.links[i].name.clone()).collect();
        f.used = used[..1].to_vec();
    }

    // Everything else at rest, over all headings, and then under way.
    let mut worst = Demands::default();
    let mut slips: Option<(f64, f64)> = None;
    let mut rolls = None;
    let ask = |ground: Ground,
               heading: f64,
               worst: &mut Demands,
               slips: &mut Option<(f64, f64)>,
               rolls: &mut Option<f64>|
     -> Result<(), Failure> {
        match stand(m, &ground)? {
            Stand::Tips => {
                if shape != Some(Base::Stands) {
                    slips.get_or_insert((f64::INFINITY, heading));
                }
            }
            Stand::RollsAway => {
                rolls.get_or_insert(heading);
            }
            Stand::Slips => {
                let needs = friction_needed(m, &ground, MOST_FRICTION)?.unwrap_or(f64::INFINITY);
                if slips.is_none_or(|(n, _)| needs > n) {
                    *slips = Some((needs, heading));
                }
            }
            Stand::Holds { joints, .. } => worst.take(&joints, heading, site.friction),
        }
        Ok(())
    };
    for &h in &headings {
        if let Err(e) = ask(on(slope, h), h, &mut worst, &mut slips, &mut rolls) {
            notes.failed(Stage::Standing, e);
            return;
        }
    }
    if let Some((needs, heading)) = slips {
        let f = notes.add(
            Stage::Standing,
            Severity::Fails,
            "slips",
            if needs.is_finite() {
                format!(
                    "it slides down the slope {}: that needs a friction of {needs:.2}, the floor has {:.2}",
                    toward(heading),
                    site.friction.value
                )
            } else {
                format!("no friction up to {MOST_FRICTION} holds it {}", toward(heading))
            },
        );
        f.margin = needs.is_finite().then_some(Margin {
            has: site.friction.value,
            needs,
            unit: "",
        });
        f.links = loose(m);
        f.used = used.to_vec();
    }
    if let Some(heading) = rolls {
        let f = notes.add(
            Stage::Standing,
            Severity::Fails,
            "rolls-away",
            format!(
                "no drive holds it {}: joints without a drive let it go",
                toward(heading)
            ),
        );
        f.used = used[..1].to_vec();
        f.links = loose(m);
    }
    strength(m, site, notes, worst);
}

/// The joints without a drive, which neither hold nor push. If there is none, everything the robot stands on.
fn loose(m: &Mechanism) -> Vec<String> {
    let moves = |l: &Link| matches!(l.motion, Motion::Turn { .. } | Motion::Slide { .. });
    let mut at: Vec<usize> = (0..m.links.len())
        .filter(|&i| m.links[i].effort == Effort::Passive && moves(&m.links[i]))
        .collect();
    if at.is_empty() {
        at = m.supports.iter().map(|s| s.link).collect();
        at.sort_unstable();
        at.dedup();
    }
    at.into_iter().map(|i| m.links[i].name.clone()).collect()
}

fn strength(m: &Mechanism, site: &Site, notes: &mut Notes, parked: Demands) {
    let slope = site.slope_rad.value;
    // Speeding up feels like a steeper slope under a stronger pull.
    let climb = |uphill_rad: f64, friction: f64| {
        let (along, down) = (
            site.gravity_m_s2 * slope.sin() + site.acceleration_m_s2.value,
            site.gravity_m_s2 * slope.cos(),
        );
        Ground {
            gravity_m_s2: along.hypot(down),
            slope_rad: along.atan2(down),
            uphill_rad,
            friction,
        }
    };
    let acceleration = site.acceleration_m_s2;
    let used = |friction: Given<f64>| {
        [
            ("slope_rad", slope, site.slope_rad.from),
            ("friction", friction.value, friction.from),
            ("acceleration_m_s2", acceleration.value, acceleration.from),
        ]
    };
    let mut moving = Demands::default();
    let turning = under_way(m);
    for heading in [0., PI].into_iter().filter(|_| site.moves() && pushes(m)) {
        let way = match Moving::along(m, heading, site.speed_m_s.value, acceleration.value) {
            Err(e) => {
                notes.failed(Stage::Strength, e);
                break;
            }
            Ok(way) => way,
        };
        if !way.askew.is_empty() {
            let question = "whether its drives can speed it up on the slope";
            not_decided(
                m,
                &way.askew,
                Stage::Strength,
                "climb-not-decided",
                question,
                notes,
            );
            break;
        }
        // More friction only helps a robot that drags nothing.
        let rough = site.highest_friction.filter(|_| !way.dragged.is_empty());
        let mut warned = false;
        for friction in std::iter::once(site.friction).chain(rough) {
            let held = if way.dragged.len() < m.supports.len() {
                hold(&turning, &climb(heading, friction.value), &way)
            } else {
                Ok(Stand::RollsAway) // nothing that it stands on can push it
            };
            let fallen = match held {
                Err(e) => {
                    notes.failed(Stage::Strength, e);
                    break;
                }
                Ok(Stand::Holds { joints, .. }) => {
                    moving.take(&joints, heading, friction);
                    continue;
                }
                Ok(fallen) => fallen,
            };
            // Without grip at the smooth end it may still be too weak at the rough one. One warning is enough.
            if std::mem::replace(&mut warned, true) {
                continue;
            }
            let (code, why) = match fallen {
                Stand::Tips => ("tips-to-climb", "it tips over when it speeds up"),
                Stand::RollsAway => ("no-drive-to-climb", "no drive of it can speed it up"),
                _ => ("no-grip-to-climb", "it has no grip to speed up"),
            };
            let edge = tipping(m, heading).filter(|_| code == "tips-to-climb");
            let links = edge.map_or_else(
                || loose(m),
                |(_, over)| over.iter().map(|&i| m.links[i].name.clone()).collect(),
            );
            let f = notes.add(
                Stage::Strength,
                Severity::Warns,
                code,
                format!(
                    "{} {why} at {} m/s² on the slope",
                    toward(heading),
                    site.acceleration_m_s2.value
                ),
            );
            f.links = links;
            f.used = used(friction).to_vec();
        }
    }
    // Standing asks nothing about the acceleration.
    for (demands, code, doing, counts) in [
        (parked, "too-weak-to-stand", "to stand on the slope", 2),
        (moving, "too-weak-to-climb", "to speed up on the slope", 3),
    ] {
        if let Some(d) = demands.stated.filter(|d| d.size > 1.) {
            let link = &m.links[d.joint];
            let [back, forth] = link.effort.most().unwrap_or_default();
            let most = if d.torque < 0. { back } else { forth };
            let f = notes.add(
                Stage::Strength,
                Severity::Fails,
                code,
                format!(
                    "the drive of `{}` needs {:.3} {} {doing} {}; it has {most}",
                    link.name,
                    d.torque.abs(),
                    unit(link.motion),
                    toward(d.heading)
                ),
            );
            f.margin = Some(Margin {
                has: most,
                needs: d.torque.abs(),
                unit: unit(link.motion),
            });
            f.links = vec![link.name.clone()];
            f.used = used(d.friction)[..counts].to_vec();
        }
        if let Some(d) = demands.silent {
            let link = &m.links[d.joint];
            let f = notes.add(
                Stage::Strength,
                Severity::Unknown,
                "torque-not-stated",
                format!(
                    "`{}` needs at least {:.3} {} {doing} {}, and its design states no limit",
                    link.name,
                    d.torque.abs(),
                    unit(link.motion),
                    toward(d.heading)
                ),
            );
            f.missing = Some("the peak torque of its motor and gear".into());
            let silent = m.links.iter().filter(|l| l.effort == Effort::NotStated);
            f.links = silent.map(|l| l.name.clone()).collect();
            f.used = used(d.friction)[..counts].to_vec();
        }
    }
}

/// More than its share for a leg: half of the feet carry the body, or one foot is on the step.
fn legs(m: &Mechanism, site: &Site, notes: &mut Notes) {
    // What no drive moves is a skid or a sliding caster.
    let driven = |foot: usize| {
        let mut joints = 0..m.links.len();
        joints.any(|j| m.links[j].effort != Effort::Passive && m.carries(j, foot))
    };
    let feet: Vec<usize> = step::feet(m).into_iter().filter(|&f| driven(f)).collect();
    if feet.len() < 2 {
        return;
    }
    let m = &striding(m);
    let floor = Ground {
        gravity_m_s2: site.gravity_m_s2,
        slope_rad: 0.,
        uphill_rad: 0.,
        friction: site.friction.value,
    };
    let grip = ("friction", site.friction.value, site.friction.from);
    let name = |i: usize| format!("`{}`", m.links[i].name);
    match step::half_of_the_feet(m, &floor) {
        Err(e) => return notes.failed(Stage::Strength, e),
        Ok(None) => {
            notes
                .add(
                    Stage::Strength,
                    Severity::Unknown,
                    "half-the-feet-not-decided",
                    "no half of its feet holds it in this pose: its weight is beside them".into(),
                )
                .missing = Some("a pose with the weight over half of the feet".into());
        }
        Ok(Some((down, held))) => {
            let on: Vec<String> = down.iter().map(|&i| name(i)).collect();
            let doing = format!("while only {} stand", on.join(", "));
            too_weak(
                m,
                &held,
                "too-weak-on-half-the-feet",
                &doing,
                &[grip],
                notes,
            );
        }
    }
    let height = site.lip_height_m;
    let used = [grip, ("lip_height_m", height.value, height.from)];
    let mut worst: Option<(f64, usize, Stand)> = None;
    let mut short = Vec::new();
    for &foot in &feet {
        let Some(pose) = step::foot_raised(m, foot, height.value) else {
            short.push(foot);
            continue;
        };
        match stand(&pose, &floor) {
            Err(e) => return notes.failed(Stage::Strength, e),
            Ok(held) => {
                if let Stand::Holds {
                    worst_share: Some(s),
                    ..
                } = held
                    && worst.as_ref().is_none_or(|(w, _, _)| s > *w)
                {
                    worst = Some((s, foot, held));
                }
            }
        }
    }
    if !short.is_empty() {
        let feet: Vec<String> = short.iter().map(|&i| name(i)).collect();
        let f = notes.add(
            Stage::Obstacles,
            Severity::Warns,
            "step-out-of-reach",
            format!(
                "{} cannot stand {:.0} mm higher while the body stays where it is",
                feet.join(", "),
                height.value * 1000.
            ),
        );
        f.links = short.iter().map(|&i| m.links[i].name.clone()).collect();
        f.used = used[1..].to_vec();
    }
    if let Some((_, foot, held)) = worst {
        let doing = format!(
            "with {} on a step of {:.0} mm",
            name(foot),
            height.value * 1000.
        );
        too_weak(m, &held, "too-weak-on-the-step", &doing, &used, notes);
    }
}

/// A warning if the hardest joint of a stand is beyond its limit. Limits that nobody stated are reported once,
/// by the stand on the slope.
fn too_weak(
    m: &Mechanism,
    held: &Stand,
    code: &'static str,
    doing: &str,
    used: &[(&'static str, f64, From)],
    notes: &mut Notes,
) {
    let Stand::Holds { joints, .. } = held else {
        return;
    };
    let hardest = joints
        .iter()
        .filter_map(|j| Some((j.share?, j)))
        .max_by(|a, b| a.0.total_cmp(&b.0));
    if let Some((share, j)) = hardest
        && share > 1.
    {
        let link = &m.links[j.link];
        let (unit, torque) = (unit(link.motion), j.torque.abs());
        let has = torque / share;
        let what = format!(
            "the drive of `{}` needs {torque:.3} {unit} {doing}; it has {has:.3}",
            link.name
        );
        let f = notes.add(Stage::Strength, Severity::Warns, code, what);
        f.margin = Some(Margin {
            has,
            needs: torque,
            unit,
        });
        f.links = vec![link.name.clone()];
        f.used = used.to_vec();
    }
}

fn pace(m: &Mechanism, site: &Site, notes: &mut Notes) {
    let v = site.speed_m_s;
    if v.value == 0. {
        return; // it need not move
    }
    let used = vec![("speed_m_s", v.value, v.from)];
    let speed::Ways {
        moves: paces,
        drags,
    } = match speed::pace(m, [1., 0., 0.], v.value) {
        Err(e) => return notes.failed(Stage::Speed, e),
        Ok(ways) => ways,
    };
    if !drags.is_empty() {
        let names: Vec<String> = drags.iter().map(|&i| m.links[i].name.clone()).collect();
        let what = format!(
            "its joints cannot carry {} straight back, so it drags over the floor when the robot moves forwards",
            names.join(", ")
        );
        let f = notes.add(Stage::Speed, Severity::Warns, "drags", what);
        f.links = names;
    }
    let driven = |link: &usize| {
        (0..m.links.len()).any(|j| m.links[j].effort != Effort::Passive && m.carries(j, *link))
    };
    let askew: Vec<usize> = askew(m, &drags).into_iter().filter(driven).collect();
    if !askew.is_empty() {
        let question = "how fast its wheels must turn";
        not_decided(
            m,
            &askew,
            Stage::Speed,
            "speed-not-decided",
            question,
            notes,
        );
    }
    let per_second = |motion| match motion {
        Motion::Slide { .. } => "m/s",
        _ => "rad/s",
    };
    let stated = paces
        .iter()
        .filter_map(|p| Some((p.share?, p)))
        .max_by(|a, b| a.0.total_cmp(&b.0));
    if let Some((share, p)) = stated
        && share > 1.
    {
        let link = &m.links[p.joint];
        let (unit, has) = (per_second(link.motion), p.speed / share);
        let what = format!(
            "`{}` must turn at {:.2} {unit} to move at {} m/s; it reaches {has:.2}",
            link.name, p.speed, v.value
        );
        // A drive that is too slow brakes, and the others may still push the robot on.
        let slow = |link: usize| {
            let own = paces.iter().filter(|q| q.support == link);
            own.filter_map(|q| q.share).any(|share| share > 1.)
        };
        let severity = if askew.is_empty() && paces.iter().all(|p| slow(p.support)) {
            Severity::Fails
        } else {
            Severity::Warns
        };
        let f = notes.add(Stage::Speed, severity, "too-slow", what);
        f.margin = Some(Margin {
            has,
            needs: p.speed,
            unit,
        });
        f.links = vec![link.name.clone()];
        f.used = used.clone();
    }
    let silent: Vec<&speed::Pace> = paces.iter().filter(|p| p.share.is_none()).collect();
    if let Some(p) = silent.iter().max_by(|a, b| a.speed.total_cmp(&b.speed)) {
        let link = &m.links[p.joint];
        let what = format!(
            "`{}` must turn at {:.2} {} to move at {} m/s, and its design states no speed",
            link.name,
            p.speed,
            per_second(link.motion),
            v.value
        );
        let f = notes.add(Stage::Speed, Severity::Unknown, "speed-not-stated", what);
        f.missing = Some("the no-load speed of its motor and gear".into());
        f.links = silent
            .iter()
            .map(|p| m.links[p.joint].name.clone())
            .collect();
        f.used = used;
    }
}

fn unit(motion: Motion) -> &'static str {
    match motion {
        Motion::Slide { .. } => "N",
        _ => "Nm",
    }
}

/// Joints without a drive between a wheel and the body that let the wheel go up and down, as a rocker does. The upright
/// hinge of a caster does not.
fn rockers(m: &Mechanism) -> Vec<usize> {
    let wheels = treads(m);
    let above = |j: usize| {
        wheels
            .iter()
            .any(|t| m.carries(j, t.link) && !t.joints.contains(&j))
    };
    let lifts = |motion: Motion| match motion {
        Motion::Turn { axis, .. } => axis[0].hypot(axis[1]) > 1e-3,
        Motion::Slide { axis } => axis[2].abs() > 1e-3,
        Motion::Free | Motion::Rigid => false,
    };
    (0..m.links.len())
        .filter(|&j| m.links[j].effort == Effort::Passive && lifts(m.links[j].motion) && above(j))
        .collect()
}

/// Of the lips that the mission has, the one that leaves the least room.
struct Tightest {
    room_m: f64,
    climb: lip::Climb,
    way: &'static str,
    limited: bool,
    asked: [Given<f64>; 2],
}

fn obstacles(m: &Mechanism, site: &Site, notes: &mut Notes) {
    if site.lip_height_m.value == 0. {
        return; // the highest one, so there is none
    }
    let feet = step::feet(m);
    if !feet.is_empty() && m.supports.iter().any(|s| s.wheel_radius_m.is_some()) {
        let names: Vec<String> = feet.iter().map(|&i| m.links[i].name.clone()).collect();
        let what = format!(
            "whether it gets over a lip of {:.1} mm is open: {} touches the floor beside the wheels and does not roll",
            site.lip_height_m.value * 1000.,
            names.join(", ")
        );
        let f = notes.add(Stage::Obstacles, Severity::Unknown, "lip-not-decided", what);
        f.missing = Some("a run over the lip in simulation".into());
        f.links = names;
        return;
    }
    let loose = rockers(m);
    if !loose.is_empty() {
        let names: Vec<String> = loose.iter().map(|&i| m.links[i].name.clone()).collect();
        let what = format!(
            "whether it gets over a lip of {:.1} mm is open: {} lets wheels go up and down on their own",
            site.lip_height_m.value * 1000.,
            names.join(", ")
        );
        let f = notes.add(Stage::Obstacles, Severity::Unknown, "lip-not-decided", what);
        f.missing = Some("a run over the lip in simulation".into());
        f.links = names;
        return;
    }
    let forward = under_way(m);
    let backward = forward.turned(&[[-1., 0., 0.], [0., -1., 0.], [0., 0., 1.]]);
    let mut worst: Option<Tightest> = None;
    let highest = [site.lip_height_m, site.lip_edge_radius_m];
    for asked in std::iter::once(&highest).chain(&site.sharper_lips) {
        let [height, edge] = asked;
        let lip = lip::Lip {
            gravity_m_s2: site.gravity_m_s2,
            friction: site.friction.value,
            edge_radius_m: edge.value,
        };
        for (robot, way) in [(&forward, "forwards"), (&backward, "backwards")] {
            for limited in [false, true] {
                match lip::climb(robot, &lip, limited) {
                    Err(e) => return notes.failed(Stage::Obstacles, e),
                    Ok(None) => return,
                    Ok(Some(climb)) => {
                        let room_m = climb.height_m - height.value;
                        if worst.as_ref().is_none_or(|w| room_m < w.room_m - 1e-6) {
                            worst = Some(Tightest {
                                room_m,
                                climb,
                                way,
                                limited,
                                asked: *asked,
                            });
                        }
                    }
                }
            }
        }
    }
    let Some(Tightest {
        room_m,
        climb,
        way,
        limited,
        asked: [height, edge],
    }) = worst
    else {
        return;
    };
    if room_m < 0. {
        let name = m.links[climb.link].name.clone();
        let f = notes.add(
            Stage::Obstacles,
            Severity::Warns,
            "lip-too-high",
            format!(
                "going {way} and slowly, it climbs a lip of {:.1} mm before `{name}` stops it{}; the mission has {:.1} mm. With a run-up it can cross more",
                climb.height_m * 1000.,
                if limited { " for want of torque" } else { "" },
                height.value * 1000.
            ),
        );
        f.margin = Some(Margin {
            has: climb.height_m * 1000.,
            needs: height.value * 1000.,
            unit: "mm",
        });
        f.links = vec![name];
        f.used = vec![
            ("lip_height_m", height.value, height.from),
            ("lip_edge_radius_m", edge.value, edge.from),
            ("friction", site.friction.value, site.friction.from),
        ];
    }
}

fn balancing(m: &Mechanism, site: &Site, control: Option<Loop>, notes: &mut Notes) {
    let falls = match modes::falls(m, site.gravity_m_s2) {
        Err(e) => return notes.failed(Stage::Control, e),
        Ok(falls) => falls,
    };
    // One finding for the fastest fall that nothing can catch, or else for the fastest one.
    let Some(fall) = falls.iter().find(|f| f.drives.is_empty()).or(falls.first()) else {
        return;
    };
    let tau = fall.time_constant_s;
    let rolling: Vec<usize> = treads(m).into_iter().flat_map(|t| t.joints).collect();
    let others: Vec<String> = (0..m.links.len())
        .filter(|i| m.links[*i].effort != Effort::Passive && !rolling.contains(i))
        .map(|i| m.links[i].name.clone())
        .collect();
    if fall.drives.is_empty() && !others.is_empty() {
        // Ankles, hips and arms can catch a fall too, within limits that this check does not know.
        let what = format!(
            "it falls over with a time constant of {tau:.3} s, and no wheel can push against that. Whether {} can is open",
            others.join(", ")
        );
        let f = notes.add(
            Stage::Control,
            Severity::Unknown,
            "balance-not-decided",
            what,
        );
        f.missing = Some("a controller for this robot, tried in simulation".into());
        f.links = others;
        return;
    }
    if fall.drives.is_empty() {
        notes.add(
            Stage::Control,
            Severity::Fails,
            "cannot-balance",
            format!("it falls over with a time constant of {tau:.3} s, and no drive can push against that"),
        );
        return;
    }
    let links = fall
        .drives
        .iter()
        .map(|&i| m.links[i].name.clone())
        .collect();
    let Some(control) = control else {
        let f = notes.add(
            Stage::Control,
            Severity::Unknown,
            "delay-not-stated",
            format!("it balances only while its control acts well within {tau:.3} s, and the design states no delay"),
        );
        f.missing = Some("the control period and the control delay".into());
        f.links = links;
        return;
    };
    // A command holds for one period, so on average it is half a period older than its delay.
    let late = control.delay_s + control.period_s / 2.;
    // A law on the angle and its rate holds a fall of this time constant up to a delay of sqrt(2) times as much,
    // and with ever smaller room for its gains: near rest its gain on the angle must exceed w^2 and stay below
    // w^2 + s^2 (1 - (w h)^2 / 2) for a slow swing s, with w = 1 / tau and the delay h. From a third on we warn.
    let (severity, most) = if late >= tau * SQRT_2 {
        (Severity::Fails, tau * SQRT_2)
    } else if late > tau / 3. {
        (Severity::Warns, tau / 3.)
    } else {
        return;
    };
    let f = notes.add(
        Stage::Control,
        severity,
        "too-late-to-balance",
        format!(
            "without control it falls with a time constant of {:.0} ms; its commands act {:.0} ms late, and {} {:.0} ms",
            tau * 1000.,
            late * 1000.,
            if severity == Severity::Fails {
                "a law on its angle and rate can hold it only below"
            } else {
                "it has ample room only below"
            },
            most * 1000.
        ),
    );
    f.margin = Some(Margin {
        has: most * 1000.,
        needs: late * 1000.,
        unit: "ms",
    });
    f.links = links;
}

fn mirrors(m: &Mechanism, notes: &mut Notes) {
    use symmetry::{LEFT_RIGHT, Match, compare};
    let Match::Broken { alone, reversed } = compare(m, &LEFT_RIGHT) else {
        return;
    };
    let name = |i: usize| m.links[i].name.as_str();
    if !reversed.is_empty() {
        let pairs: Vec<String> = reversed
            .iter()
            .map(|&(a, b)| format!("`{}` or `{}`", name(a), name(b)))
            .collect();
        notes
            .add(
                Stage::Symmetry,
                Severity::Warns,
                "axis-reversed",
                format!(
                    "the axis of {} seems to be reversed: they do not answer the same command as a left and a right joint should",
                    pairs.join(", ")
                ),
            )
            .links = reversed
            .iter()
            .flat_map(|&(a, b)| [name(a).to_owned(), name(b).to_owned()])
            .collect();
    }
    if !alone.is_empty() {
        let names: Vec<String> = alone.iter().map(|&i| name(i).to_owned()).collect();
        let what = format!("left and right differ in {}", names.join(", "));
        notes
            .add(Stage::Symmetry, Severity::Warns, "not-mirrored", what)
            .links = names;
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
