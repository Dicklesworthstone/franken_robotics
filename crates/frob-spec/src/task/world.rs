//! The `world` and `randomization` sections of a mission: where the robot has to do its job, and which values differ from
//! world to world.
//!
//! The ground is a recipe of the terrain generator, under the names and limits of its own parameters. A few general values
//! (`slope`, `slope_length`, `lip`) stand for the parameter of every segment that has one and states none.

use super::{Result, TaskError, refuse};
use crate::signal::nearest;
use crate::unit::{
    ACCELERATION, ANGLE, IMPULSE, LENGTH, MASS, POWER, SHARE as RATIO, SPEED, TEMPERATURE, TIME,
    Unit,
};
use frob_core::{
    addr::{WorldAddr, block},
    canon::{Array, CanonError, Object},
    json::{Json, Member},
    streams::{SCENE_FIELD, entity_of_name, key},
};
use frob_scene::terrain::{COMMON, Family, Parameter, TerrainError, World};
use std::collections::{BTreeMap, BTreeSet};

/// What does not belong to the ground: name, unit, and the largest value that makes sense. None is below zero.
const GENERAL: &[(&str, Unit, f64)] = &[
    ("payload", MASS, 1e4),
    ("distance", LENGTH, 1e9),
    ("duration", TIME, 1e9),
    ("speed", SPEED, 100.),
    ("acceleration", ACCELERATION, 100.),
    ("idle_power", POWER, 1e6),
    ("rolling_loss", RATIO, 1.),
];
/// General values of the ground: name, and the family and parameter that it stands for.
const OF_A_FAMILY: &[(&str, Family, &str)] = &[
    ("slope", Family::Slope, "slope"),
    ("slope_length", Family::Slope, "length"),
    ("lip", Family::Lip, "height"),
];
/// Ranges on the robot itself, as a batch of `sim run` has them. They need no nominal value: without a draw they are 1 or 0.
pub const ROBOT: &[(&str, f64)] = &[
    ("friction_scale", 1.),
    ("mass_scale", 1.),
    ("velocity_delta", 0.),
];
/// No winding outlives more.
pub const HOTTEST_C: f64 = 300.;
/// More ranges of the ground than this are checked one by one only, and not in all their combinations.
const CORNERS: usize = 6;

/// What a number is read and written as.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    General(Unit, f64),
    Ground(Parameter),
    Robot,
}

/// A stated number: in SI units, and in its canonical spelling.
#[derive(Debug, Clone, PartialEq)]
pub struct Value {
    pub si: f64,
    pub text: String,
    kind: Kind,
}

impl Kind {
    fn read(self, field: &str, value: &Json<'_>) -> Result<Value> {
        let Some(text) = value.as_str().or(value.as_num_lexeme()) else {
            return refuse(field, "something else", "a number with its unit");
        };
        let text = text.trim();
        match self {
            Self::Ground(p) => match p.read(text) {
                Ok(si) => Ok(self.value(si)),
                Err(e) => refuse(field, e.observed, e.required),
            },
            Self::General(unit, most) => match unit.read(text) {
                Some(si) if (0. ..=most).contains(&si) => Ok(self.value(si)),
                _ => {
                    let required = format!("{}, from 0 to {}", unit.describe(), unit.write(most));
                    refuse(field, text, required)
                }
            },
            Self::Robot => match RATIO.read(text) {
                Some(si) => Ok(self.value(si)),
                None => refuse(field, text, RATIO.describe()),
            },
        }
    }

    /// The end of a range. One that the ground cannot have keeps its text, for [`WorldSpec::check_ground`] to refuse.
    fn read_end(self, field: &str, value: &Json<'_>) -> Result<Value> {
        if let Self::Ground(p) = self
            && let Some(text) = value.as_str().or(value.as_num_lexeme()).map(str::trim)
            && let Some(si) = p.si(text)
            && p.read(text).is_err()
        {
            let text = text.into();
            return Ok(Value {
                si,
                text,
                kind: self,
            });
        }
        self.read(field, value)
    }

    /// The nearest value that can be written.
    fn value(self, si: f64) -> Value {
        let (si, text) = match self {
            Self::Ground(p) => {
                let text = p.write(si);
                (p.si(&text).unwrap_or(si), text)
            }
            Self::General(unit, _) => (si, unit.write(si)),
            Self::Robot => (si, RATIO.write(si)),
        };
        Value {
            si,
            text,
            kind: self,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Distribution {
    Uniform,
    /// Every factor is as likely as its inverse.
    LogUniform,
}

/// One value that differs from world to world.
#[derive(Debug, Clone, PartialEq)]
pub struct Range {
    pub low: Value,
    pub high: Value,
    pub distribution: Distribution,
    pub stream: String,
}

impl Range {
    /// The value for a random word.
    fn at(&self, u: u32) -> f64 {
        let (low, high) = (self.low.si, self.high.si);
        if let (Distribution::Uniform, Kind::Ground(p)) = (self.distribution, self.low.kind) {
            return p.between(low, high, u);
        }
        let value = match self.distribution {
            Distribution::Uniform => {
                low + (high - low) * (f64::from(u) / (f64::from(u32::MAX) + 1.))
            }
            Distribution::LogUniform => {
                // (high / low)^u out of square roots, which every machine rounds alike.
                let (mut root, mut value) = (high / low, low);
                for bit in (0..32).rev() {
                    root = root.sqrt();
                    if u >> bit & 1 == 1 {
                        value *= root;
                    }
                }
                value
            }
        };
        value.clamp(low, high)
    }
}

/// Where a number of a mission comes from. Of two that go into one, the greater source counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Source {
    /// The terrain generator takes it, because the mission says nothing.
    Generator,
    Stated,
    /// The ends of a range.
    Range,
}

/// The least and the greatest that a value is in any world of a mission, in SI units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Span {
    pub low: f64,
    pub high: f64,
    pub source: Source,
}

/// Where the robot stands at the start. Never a place in the world, because designs differ in size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Place {
    /// The generator's own level floor before the first obstacle.
    Approach,
    /// This far from the foremost contact of the robot to the first obstacle; 0 is against it.
    Gap(f64),
    /// With all contacts on a segment, counted from 0.
    Segment(usize),
}

/// How warm the motors are at the start. A robot with ideal drives has nothing that could be warm.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Winding {
    /// As the air around them.
    Cold,
    /// All windings at this temperature in degrees Celsius.
    Soaked(f64),
    /// As the job leaves them after its `duration`, or in the end if it states none.
    Steady,
}

/// How the robot starts, and what it may do on the way.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Start {
    pub place: Place,
    /// At the speed of the mission, and not at rest.
    pub moving: bool,
    pub heading_rad: f64,
    pub may_turn: bool,
    pub may_back_up: bool,
    /// Its wheels, while the body stays where it is.
    pub may_spin: bool,
    /// From one obstacle to the next without a stop.
    pub may_roll_on: bool,
    /// Share of its usable energy that the battery holds.
    pub charge: f64,
    /// `None` is steady for a job that states a duration, and else cold.
    pub winding: Option<Winding>,
}

impl Default for Start {
    fn default() -> Self {
        Self {
            place: Place::Approach,
            moving: false,
            heading_rad: 0.,
            may_turn: true,
            may_back_up: true,
            may_spin: true,
            may_roll_on: true,
            charge: 1.,
            winding: None,
        }
    }
}

impl Start {
    /// # Errors
    /// A robot that has to stop between two obstacles: no controller does that yet.
    pub(crate) fn check_roll_on(&self) -> Result<()> {
        if self.may_roll_on {
            return Ok(());
        }
        let required = "true: no controller stops before each further axle yet";
        refuse("world.start.roll_on", "false", required)
    }
}

/// A push on the body, along the ground.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Push {
    pub impulse_n_s: f64,
    /// From straight ahead, to the left.
    pub direction_rad: f64,
    pub at_s: f64,
}

/// The two sections as an author wrote them, every value checked against its unit and limits.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WorldSpec {
    pub family: Option<Family>,
    /// Each with its family and own parameters. Only a course has them.
    segments: Vec<(Family, BTreeMap<String, Value>)>,
    values: BTreeMap<String, Value>,
    pub start: Start,
    /// Points relative to where the body starts, the first axis ahead. Empty for straight to the goal.
    pub path_m: Vec<[f64; 2]>,
    pub push: Option<Push>,
    pub ranges: BTreeMap<String, Range>,
}

/// The two sections with a number in place of every range.
#[derive(Debug, Clone, PartialEq)]
pub struct Drawn {
    family: Option<Family>,
    segments: Vec<(Family, BTreeMap<String, Value>)>,
    values: BTreeMap<String, Value>,
    /// Of the irregularities of the ground.
    pub seed: u64,
}

fn members<'a, 'b>(field: &str, value: &'b Json<'a>) -> Result<&'b [Member<'a>]> {
    match value.as_object() {
        Some(list) => Ok(list),
        None => refuse(field, "something else", "an object"),
    }
}

fn flag(field: &str, value: &Json<'_>) -> Result<bool> {
    match value.as_bool() {
        Some(b) => Ok(b),
        None => refuse(field, "something else", "true or false"),
    }
}

/// The parameter of the ground with this name: of the family, or of any family if none is stated.
fn ground(family: Option<Family>, name: &str) -> Option<Parameter> {
    let own = family
        .as_ref()
        .map_or(&Family::ALL[..], std::slice::from_ref);
    own.iter()
        .flat_map(|f| f.parameters())
        .chain(COMMON)
        .find(|p| p.name == name)
        .copied()
}

/// What the generator takes for a parameter that nobody states.
fn usual(family: Family, name: &str) -> Option<Span> {
    let si = ground(Some(family), name)?.usual();
    Some(Span {
        low: si,
        high: si,
        source: Source::Generator,
    })
}

fn kind(family: Option<Family>, name: &str) -> Option<Kind> {
    if let Some(p) = ground(family, name) {
        return Some(Kind::Ground(p));
    }
    if let Some((_, of, own)) = OF_A_FAMILY.iter().find(|g| g.0 == name) {
        return ground(Some(*of), own).map(Kind::Ground);
    }
    let row = GENERAL.iter().find(|g| g.0 == name)?;
    Some(Kind::General(row.1, row.2))
}

fn unknown<T>(field: &str, name: &str, known: impl Iterator<Item = &'static str>) -> Result<T> {
    let near = nearest(name, known).unwrap_or_default();
    refuse(field, "unknown", format!("a known name, such as {near}"))
}

fn names(family: Option<Family>) -> impl Iterator<Item = &'static str> {
    let own = family.map_or(Family::ALL.to_vec(), |f| vec![f]);
    let own = own.into_iter().flat_map(|f| f.parameters());
    let general = GENERAL.iter().map(|g| g.0);
    let general = general.chain(OF_A_FAMILY.iter().map(|g| g.0));
    own.chain(COMMON).map(|p| p.name).chain(general)
}

fn family_of(field: &str, value: &Json<'_>) -> Result<Family> {
    let name = value.as_str().unwrap_or("not a name");
    Family::parse(name, field).or_else(|e| refuse(field, e.observed, e.required))
}

fn start_of(value: &Json<'_>, course: Option<usize>) -> Result<Start> {
    let mut start = Start::default();
    for m in members("world.start", value)? {
        let field = format!("world.start.{}", m.name);
        let value = &m.value.value;
        match m.name.as_str() {
            "gap" | "segment" if start.place != Place::Approach => {
                return refuse(&field, "a second place", "a gap or a segment");
            }
            "gap" => start.place = Place::Gap(Kind::General(LENGTH, 100.).read(&field, value)?.si),
            "segment" => {
                let most = course.unwrap_or(1);
                let n = value.as_int53().ok().and_then(|n| usize::try_from(n).ok());
                match n.filter(|n| (1..=most).contains(n)) {
                    Some(n) => start.place = Place::Segment(n - 1),
                    None => {
                        return refuse(
                            &field,
                            "no such segment",
                            format!("a whole number from 1 to {most}"),
                        );
                    }
                }
            }
            "moving" => start.moving = flag(&field, value)?,
            "heading" => start.heading_rad = angle(&field, value)?,
            "turn" => start.may_turn = flag(&field, value)?,
            "back_up" => start.may_back_up = flag(&field, value)?,
            "spin" => start.may_spin = flag(&field, value)?,
            "roll_on" => start.may_roll_on = flag(&field, value)?,
            "charge" => start.charge = Kind::General(RATIO, 1.).read(&field, value)?.si,
            "winding" => {
                start.winding = Some(match value.as_str() {
                    Some("cold") => Winding::Cold,
                    Some("steady") => Winding::Steady,
                    _ => {
                        let read = Kind::General(TEMPERATURE, HOTTEST_C).read(&field, value);
                        Winding::Soaked(
                            read.map_err(|e| TaskError {
                                required: format!("cold, steady, or {}", e.required),
                                ..e
                            })?
                            .si,
                        )
                    }
                });
            }
            name => {
                let known = [
                    "gap", "segment", "moving", "heading", "turn", "back_up", "spin", "roll_on",
                    "charge", "winding",
                ];
                return unknown(&field, name, known.into_iter());
            }
        }
    }
    Ok(start)
}

fn angle(field: &str, value: &Json<'_>) -> Result<f64> {
    let text = value.as_str().unwrap_or("something else");
    let read = ANGLE.read(text);
    match read.filter(|a| a.abs() <= std::f64::consts::PI) {
        Some(a) => Ok(a),
        None => refuse(field, text, "an angle from -180deg to 180deg"),
    }
}

fn push_of(value: &Json<'_>) -> Result<Push> {
    const KNOWN: [&str; 3] = ["impulse", "direction", "time"];
    for m in members("world.push", value)? {
        if !KNOWN.contains(&m.name.as_str()) {
            return unknown(
                &format!("world.push.{}", m.name),
                &m.name,
                KNOWN.into_iter(),
            );
        }
    }
    let must = |name: &str| match value.get(name) {
        Some(v) => Ok((format!("world.push.{name}"), &v.value)),
        None => refuse(
            &format!("world.push.{name}"),
            "missing",
            "all three values of a push",
        ),
    };
    let (field, impulse) = must("impulse")?;
    let impulse_n_s = Kind::General(IMPULSE, 1e4).read(&field, impulse)?.si;
    let (field, direction) = must("direction")?;
    let direction_rad = angle(&field, direction)?;
    let (field, time) = must("time")?;
    Ok(Push {
        impulse_n_s,
        direction_rad,
        at_s: Kind::General(TIME, 1e9).read(&field, time)?.si,
    })
}

fn path_of(value: &Json<'_>) -> Result<Vec<[f64; 2]>> {
    const FIELD: &str = "world.path";
    let wrong = |what: &str| {
        refuse(
            FIELD,
            what,
            "two or more different points in a row, each a pair of lengths such as [\"1m\", \"0m\"]",
        )
    };
    let mut points: Vec<[f64; 2]> = Vec::new();
    for point in value.as_array().unwrap_or_default() {
        let Some([x, y]) = point.value.as_array() else {
            return wrong("a point that is no pair");
        };
        let read = |v: &Json<'_>| LENGTH.read(v.as_str()?).filter(|v| v.abs() <= 1e6);
        let (Some(x), Some(y)) = (read(&x.value), read(&y.value)) else {
            return wrong("a point without lengths");
        };
        if points.last() == Some(&[x, y]) {
            return wrong("the same point twice in a row");
        }
        points.push([x, y]);
    }
    if points.len() < 2 {
        return wrong("fewer than two points");
    }
    Ok(points)
}

impl WorldSpec {
    /// Reads `world` and, if there is one, `randomization`.
    ///
    /// # Errors
    /// Names the first member that is unknown, has another unit, or lies outside its limits or its range.
    pub fn read(world: &Json<'_>, randomization: Option<&Json<'_>>) -> Result<Self> {
        let mut spec = Self::default();
        let list = members("world", world)?;
        let get = |name: &str| world.get(name).map(|v| &v.value);
        if let Some(value) = get("family") {
            spec.family = Some(family_of("world.family", value)?);
        }
        let is_course = spec.family == Some(Family::Course);
        if is_course {
            let segments = get("segments").and_then(Json::as_array).unwrap_or_default();
            for (i, segment) in segments.iter().enumerate() {
                let place = format!("world.{}", i + 1);
                let Some(value) = segment.value.get("family") else {
                    return refuse(
                        &format!("{place}.family"),
                        "missing",
                        "the family of the segment",
                    );
                };
                let family = family_of(&format!("{place}.family"), &value.value)?;
                let mut own = BTreeMap::new();
                for m in members(&place, &segment.value)? {
                    let field = format!("{place}.{}", m.name);
                    if m.name == "family" {
                        continue;
                    }
                    let Some(p) = family.parameters().iter().find(|p| p.name == m.name) else {
                        let known = family.parameters().iter().map(|p| p.name);
                        return unknown(&field, &m.name, known);
                    };
                    own.insert(
                        m.name.clone(),
                        Kind::Ground(*p).read(&field, &m.value.value)?,
                    );
                }
                spec.segments.push((family, own));
            }
            if spec.segments.is_empty() {
                return refuse("world.segments", "none", "a list, each with a family");
            }
        }
        for m in list {
            let field = format!("world.{}", m.name);
            let value = &m.value.value;
            match m.name.as_str() {
                "family" => {}
                "segments" if is_course => {}
                "segments" => return refuse(&field, "stated", "the family course"),
                "start" => {
                    spec.start = start_of(value, is_course.then_some(spec.segments.len()))?;
                }
                "path" => spec.path_m = path_of(value)?,
                "push" => spec.push = Some(push_of(value)?),
                name => {
                    let Some(kind) = kind(spec.family, name) else {
                        let known = ["family", "segments", "start", "path", "push"].into_iter();
                        return unknown(&field, name, names(spec.family).chain(known));
                    };
                    spec.values.insert(name.into(), kind.read(&field, value)?);
                }
            }
        }
        for (general, family, own) in OF_A_FAMILY {
            if spec.family == Some(*family)
                && general != own
                && spec.values.contains_key(*general)
                && spec.values.contains_key(*own)
            {
                let required = format!("one of `{general}` and `{own}`, which are the same here");
                return refuse(&format!("world.{general}"), "stated twice", required);
            }
        }
        spec.check_start()?;
        if let Some(value) = randomization {
            spec.read_ranges(value)?;
        }
        Ok(spec)
    }

    /// A start on a segment needs a slope there, and one before an obstacle needs an obstacle.
    fn check_start(&self) -> Result<()> {
        let of = |i: usize| self.segments.get(i).map(|s| s.0).or(self.family);
        match (self.start.place, self.family) {
            (Place::Segment(i), Some(_)) if of(i) != Some(Family::Slope) => {
                let observed = of(i).map_or("missing", Family::name);
                refuse("world.start.segment", observed, "a segment that is a slope")
            }
            (Place::Gap(_), Some(Family::Flat)) => {
                refuse("world.start.gap", "a flat floor", "ground with an obstacle")
            }
            _ => Ok(()),
        }
    }

    fn read_ranges(&mut self, value: &Json<'_>) -> Result<()> {
        let mut streams = BTreeSet::new();
        for m in members("randomization", value)? {
            let field = format!("randomization.{}", m.name);
            let robot = ROBOT.iter().find(|r| r.0 == m.name);
            let nominal = match robot {
                Some((_, neutral)) => Kind::Robot.value(*neutral),
                None => match self.value(&m.name) {
                    Some(v) => v.clone(),
                    None => {
                        return refuse(
                            &field,
                            "no such value in `world`",
                            "the name of a value that `world` states, such as friction or 2.height",
                        );
                    }
                },
            };
            // `sim run --task` has always taken a bare pair for the robot's own ranges.
            let (pair, parts) = match m.value.value.as_array() {
                Some(pair) if robot.is_some() => (Some(pair), &[][..]),
                _ => {
                    let parts = members(&field, &m.value.value)?;
                    let range = m.value.value.get("range");
                    (range.and_then(|r| r.value.as_array()), parts)
                }
            };
            let (mut distribution, mut stream) = (Distribution::Uniform, m.name.clone());
            for part in parts {
                let field = format!("{field}.{}", part.name);
                let text = part.value.value.as_str().unwrap_or("something else");
                match part.name.as_str() {
                    "range" => {}
                    "distribution" => {
                        distribution = match text {
                            "uniform" => Distribution::Uniform,
                            "log-uniform" => Distribution::LogUniform,
                            other => return refuse(&field, other, "uniform or log-uniform"),
                        };
                    }
                    "stream" if !text.is_empty() => stream = text.into(),
                    "stream" => return refuse(&field, "nothing", "a name"),
                    name => {
                        let known = ["range", "distribution", "stream"];
                        return unknown(&field, name, known.into_iter());
                    }
                }
            }
            let Some([low, high]) = pair else {
                return refuse(&format!("{field}.range"), "missing", "a pair [low, high]");
            };
            let low = nominal.kind.read_end(&field, &low.value)?;
            let high = nominal.kind.read_end(&field, &high.value)?;
            if !(low.si <= nominal.si && nominal.si <= high.si) {
                return refuse(
                    &field,
                    format!("{} to {}", low.text, high.text),
                    format!("a range that holds the nominal value {}", nominal.text),
                );
            }
            if distribution == Distribution::LogUniform && low.si <= 0. {
                return refuse(&field, low.text, "more than 0 for a log-uniform range");
            }
            if !streams.insert(stream.clone()) {
                return refuse(
                    &format!("{field}.stream"),
                    stream,
                    "a stream of its own, because two values of one stream always move together",
                );
            }
            let range = Range {
                low,
                high,
                distribution,
                stream,
            };
            self.ranges.insert(m.name.clone(), range);
        }
        Ok(())
    }

    /// A stated value by its name: `friction`, or `2.height` for the second segment of a course.
    #[must_use]
    pub fn value(&self, name: &str) -> Option<&Value> {
        find(&self.segments, &self.values, name)
    }

    /// The same in SI units.
    #[must_use]
    pub fn si(&self, name: &str) -> Option<f64> {
        self.value(name).map(|v| v.si)
    }

    /// All that a stated value can be, by its name: `friction`, or `2.height` for the second segment of a course.
    #[must_use]
    pub fn span(&self, name: &str) -> Option<Span> {
        let (low, high, source) = match self.ranges.get(name) {
            Some(range) => (range.low.si, range.high.si, Source::Range),
            None => {
                let si = self.si(name)?;
                (si, si, Source::Stated)
            }
        };
        Some(Span { low, high, source })
    }

    /// The friction of the floor. `None` if the mission neither states it nor has a kind of ground.
    #[must_use]
    pub fn friction(&self) -> Option<Span> {
        self.span("friction")
            .or_else(|| usual(self.family?, "friction"))
    }

    /// All that a parameter of the ground can be, once for each stretch of this family on the way: its own value, else the
    /// general one, else that of the generator.
    ///
    /// Without a kind of ground there are no stretches, and what is stated counts. A general value also counts if no stretch
    /// has a use for it: whoever writes a slope of 5 degrees down means one.
    #[must_use]
    pub fn along(&self, family: Family, parameter: &str) -> Vec<Span> {
        let general = OF_A_FAMILY
            .iter()
            .find(|g| g.1 == family && g.2 == parameter)
            .map(|g| g.0);
        let of_all = || self.span(general?);
        let resolved = |own: Option<Span>| own.or_else(of_all).or_else(|| usual(family, parameter));
        let mut out = Vec::new();
        match self.family {
            Some(Family::Course) => {
                let stretches = self.segments.iter().enumerate();
                for (i, _) in stretches.filter(|(_, s)| s.0 == family) {
                    out.extend(resolved(self.span(&format!("{}.{parameter}", i + 1))));
                }
            }
            Some(own) if own == family => out.extend(resolved(self.span(parameter))),
            Some(_) => {}
            None => {
                out.extend(self.span(parameter));
                out.extend(of_all().filter(|_| general != Some(parameter)));
            }
        }
        if out.is_empty() {
            out.extend(of_all());
        }
        out
    }

    /// The stated values without any draw.
    #[must_use]
    pub fn nominal(&self) -> Drawn {
        Drawn {
            family: self.family,
            segments: self.segments.clone(),
            values: self.values.clone(),
            seed: 0,
        }
    }

    /// The values of one world. The same seed, world and stream always give the same number, whatever else is drawn.
    #[must_use]
    pub fn draw(&self, run_seed: u64, world: u32) -> Drawn {
        let mut drawn = self.nominal();
        let mut addr = WorldAddr::recorded(run_seed, world, 0);
        addr.namespace = entity_of_name(super::FTASK_SCHEMA, "randomization");
        let words = |stream: &str| {
            key::by_cell(addr, SCENE_FIELD, 0, stream)
                .map_or_else(|_| unreachable!("a scene field with a name"), block)
        };
        for (name, range) in &self.ranges {
            let value = range.low.kind.value(range.at(words(&range.stream)[0]));
            drawn.set(name, value);
        }
        // No author can name this stream: it is not the name of a value, and a stream of that name is another one.
        let [a, b, ..] = {
            addr.namespace = entity_of_name(super::FTASK_SCHEMA, "terrain");
            key::by_cell(addr, SCENE_FIELD, 0, "seed")
                .map_or_else(|_| unreachable!("a scene field with a name"), block)
        };
        drawn.seed = u64::from(a) << 32 | u64::from(b);
        drawn
    }

    /// How warm the motors are at the start, with the default written out.
    #[must_use]
    pub fn winding(&self) -> Winding {
        let usual = match self.si("duration") {
            Some(_) => Winding::Steady,
            None => Winding::Cold,
        };
        self.start.winding.unwrap_or(usual)
    }

    /// The kinds of ground that this world is made of: its own, or those of the stretches of a course.
    pub fn grounds(&self) -> impl Iterator<Item = Family> {
        let stretches = self.segments.iter().map(|(family, _)| *family);
        self.family.into_iter().chain(stretches)
    }

    /// What a run of `horizon_s` needs besides values that can be read. Returns the ground at the nominal ones.
    ///
    /// # Errors
    /// Names what is missing, or what is stated and no run can do yet.
    pub fn check_run(&self, horizon_s: f64) -> Result<World> {
        if self.start.moving {
            let required = "false, until a run can start at the speed of its mission";
            return refuse("world.start.moving", "true", required);
        }
        self.start.check_roll_on()?;
        if let Some(push) = self.push.filter(|p| p.at_s >= horizon_s) {
            let required = format!("less than the {horizon_s} s of the run");
            return refuse("world.push.time", format!("{} s", push.at_s), required);
        }
        // Every joint has a speed of its own, so one number per world would say too little.
        const SPEEDS: &str = "velocity_delta";
        let own = |r: &Range| r.distribution == Distribution::Uniform && r.stream == SPEEDS;
        if self.ranges.get(SPEEDS).is_some_and(|r| !own(r)) {
            let required = "a uniform range without a stream";
            return refuse("randomization.velocity_delta", "another one", required);
        }
        let ground = self.nominal().ground();
        ground.or_else(|e| refuse(&spelled(&e.field), e.observed, e.required))
    }

    /// Builds the ground at the nominal values and at the ends of all ranges, so that no world of a study is missing one.
    ///
    /// # Errors
    /// The value that the generator cannot build and, for a range, the nearest end that it can.
    pub fn check_ground(&self) -> Result<()> {
        let nominal = self.nominal();
        // Without a family there is no ground to build, only limits to keep.
        let build = |at: &Drawn| match self.family {
            Some(_) => at.ground().map(|_| ()),
            None => Ok(()),
        };
        if let Err(e) = build(&nominal) {
            return refuse(&spelled(&e.field), e.observed, e.required);
        }
        let mut ranges = Vec::new();
        for (name, range) in &self.ranges {
            if let Kind::Ground(p) = range.low.kind {
                ranges.push((name, range, p));
            }
        }
        for (name, range, p) in &ranges {
            let good = nominal.value(name).map_or(range.low.si, |v| v.si);
            for end in [&range.low, &range.high] {
                let builds = |si: f64| {
                    let mut at = nominal.clone();
                    at.set(name, end.kind.value(si));
                    build(&at)
                };
                let [least, most] = p.limits();
                let why = match builds(end.si) {
                    Err(e) => e.required,
                    Ok(()) if (least..=most).contains(&end.si) => continue,
                    Ok(()) => p.what.into(),
                };
                // Halve the distance as long as the two ends differ.
                let (mut good, mut bad) = (good, end.si.clamp(least, most));
                if builds(bad).is_ok() {
                    good = bad;
                }
                for _ in 0..64 {
                    let middle = (good + bad) / 2.;
                    if builds(middle).is_ok() {
                        good = middle;
                    } else {
                        bad = middle;
                    }
                }
                let allowed = end.kind.value(good);
                let side = if end.si < allowed.si { "least" } else { "most" };
                let required = format!("at {side} {} ({why})", allowed.text);
                return refuse(&format!("randomization.{name}"), &end.text, required);
            }
        }
        if ranges.len() > CORNERS {
            return Ok(());
        }
        for corner in 0..1_usize << ranges.len() {
            let mut at = nominal.clone();
            let mut told = Vec::new();
            for (i, (name, range, _)) in ranges.iter().enumerate() {
                let end = [&range.low, &range.high][corner >> i & 1];
                at.set(name, end.clone());
                told.push(format!("{name}={}", end.text));
            }
            if let Err(e) = build(&at) {
                return refuse(
                    "randomization",
                    told.join(", "),
                    format!(
                        "ranges whose ends can all be built together: {} needs {}",
                        spelled(&e.field),
                        e.required
                    ),
                );
            }
        }
        Ok(())
    }

    pub(super) fn write(&self, o: &mut Object<'_>) -> std::result::Result<(), CanonError> {
        o.object("world", |w| {
            if let Some(family) = self.family {
                w.str("family", family.name())?;
            }
            for (name, value) in &self.values {
                w.str(name, &value.text)?;
            }
            if !self.segments.is_empty() {
                w.array("segments", |a: &mut Array<'_>| {
                    for (family, own) in &self.segments {
                        a.push_object(|s| {
                            s.str("family", family.name())?;
                            for (name, value) in own {
                                s.str(name, &value.text)?;
                            }
                            Ok(())
                        })?;
                    }
                    Ok(())
                })?;
            }
            if self.start != Start::default() {
                w.object("start", |s| {
                    match self.start.place {
                        Place::Approach => {}
                        Place::Gap(m) => s.str("gap", &LENGTH.write(m))?,
                        Place::Segment(i) => s.int53("segment", i as i64 + 1)?,
                    }
                    s.bool("moving", self.start.moving)?;
                    s.str("heading", &ANGLE.write(self.start.heading_rad))?;
                    s.bool("turn", self.start.may_turn)?;
                    s.bool("back_up", self.start.may_back_up)?;
                    s.bool("spin", self.start.may_spin)?;
                    s.bool("roll_on", self.start.may_roll_on)?;
                    s.str("charge", &RATIO.write(self.start.charge))?;
                    match self.start.winding {
                        None => Ok(()),
                        Some(Winding::Cold) => s.str("winding", "cold"),
                        Some(Winding::Steady) => s.str("winding", "steady"),
                        Some(Winding::Soaked(c)) => s.str("winding", &TEMPERATURE.write(c)),
                    }
                })?;
            }
            if let Some(push) = self.push {
                w.object("push", |p| {
                    p.str("impulse", &IMPULSE.write(push.impulse_n_s))?;
                    p.str("direction", &ANGLE.write(push.direction_rad))?;
                    p.str("time", &TIME.write(push.at_s))
                })?;
            }
            if !self.path_m.is_empty() {
                w.array("path", |a| {
                    for [x, y] in &self.path_m {
                        a.push_array(|p| {
                            p.push_str(&LENGTH.write(*x));
                            p.push_str(&LENGTH.write(*y));
                            Ok(())
                        })?;
                    }
                    Ok(())
                })?;
            }
            Ok(())
        })?;
        if self.ranges.is_empty() {
            return Ok(());
        }
        o.object("randomization", |r| {
            for (name, range) in &self.ranges {
                r.object(name, |x| {
                    x.array("range", |a| {
                        a.push_str(&range.low.text);
                        a.push_str(&range.high.text);
                        Ok(())
                    })?;
                    let distribution = match range.distribution {
                        Distribution::Uniform => "uniform",
                        Distribution::LogUniform => "log-uniform",
                    };
                    x.str("distribution", distribution)?;
                    x.str("stream", &range.stream)
                })?;
            }
            Ok(())
        })
    }
}

/// `segments/1/rise` of the generator is `world.2.rise` in a mission.
fn spelled(field: &str) -> String {
    let mut parts = field.split('/');
    if let (Some("segments"), Some(i), Some(name)) = (parts.next(), parts.next(), parts.next())
        && let Ok(i) = i.parse::<usize>()
    {
        return format!("world.{}.{name}", i + 1);
    }
    format!("world.{field}")
}

fn find<'a>(
    segments: &'a [(Family, BTreeMap<String, Value>)],
    values: &'a BTreeMap<String, Value>,
    name: &str,
) -> Option<&'a Value> {
    match name.split_once('.') {
        Some((i, own)) => {
            let i = i.parse::<usize>().ok()?.checked_sub(1)?;
            segments.get(i)?.1.get(own)
        }
        None => values.get(name),
    }
}

impl Drawn {
    #[must_use]
    pub fn value(&self, name: &str) -> Option<&Value> {
        find(&self.segments, &self.values, name)
    }

    /// The same in SI units.
    #[must_use]
    pub fn si(&self, name: &str) -> Option<f64> {
        self.value(name).map(|v| v.si)
    }

    /// Replaces or adds a value. A name such as `2.height` that no segment has changes nothing; `read_ranges` lets none pass.
    fn set(&mut self, name: &str, value: Value) {
        let place = match name.split_once('.') {
            Some((i, own)) => {
                let segment = i.parse::<usize>().ok().and_then(|i| i.checked_sub(1));
                let segment = segment.and_then(|i| self.segments.get_mut(i));
                segment.map(|s| (&mut s.1, own))
            }
            None => Some((&mut self.values, name)),
        };
        if let Some((map, name)) = place {
            map.insert(name.into(), value);
        }
    }

    /// The world that these values describe.
    ///
    /// # Errors
    /// No family, or values that the generator cannot build together. The field is spelled as the generator spells it.
    pub fn ground(&self) -> std::result::Result<World, TerrainError> {
        let Some(family) = self.family else {
            return Err(TerrainError {
                field: "family".into(),
                observed: "missing".into(),
                required: "the kind of ground, because a run needs one".into(),
            });
        };
        let general = |of: Family| {
            OF_A_FAMILY.iter().filter_map(move |(general, f, own)| {
                let value = self.values.get(*general).filter(|_| *f == of)?;
                Some((*own, value.text.as_str()))
            })
        };
        let segments: Vec<_> = self
            .segments
            .iter()
            .map(|(family, own)| {
                let mut set: Vec<_> = own
                    .iter()
                    .map(|(n, v)| (n.as_str(), v.text.as_str()))
                    .collect();
                set.extend(general(*family).filter(|(name, _)| !own.contains_key(*name)));
                (*family, set)
            })
            .collect();
        let mut set: Vec<_> = self
            .values
            .iter()
            .filter(|(n, _)| ground(Some(family), n).is_some())
            .map(|(n, v)| (n.as_str(), v.text.as_str()))
            .collect();
        for (name, text) in general(family) {
            if !set.iter().any(|(n, _)| *n == name) {
                set.push((name, text));
            }
        }
        World::new(family, self.seed, &set, &segments)
    }
}
