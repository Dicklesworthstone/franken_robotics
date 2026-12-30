//! The mission file `.ftask` (`frob.task/1`): what a robot has to do, where, and what counts as done.
//!
//! The file is JSON. `world`, `randomization` and `study` are read here, and the requirements with their operator and scale.
//! The sections `interface`, `clocks`, `terms`, `signals` and `reset` of the plan are refused until `BD-122` reads them.

pub mod template;
pub mod world;

use std::collections::BTreeSet;
use std::fmt;

use frob_core::canon::{CanonError, Canonical, Object, Value as CanonValue, to_canonical};
use frob_core::id::hash_blob;
use frob_core::json::{Json, Limits, Member, admit};

use crate::ast::{CompareOp, ReqExpr};
use crate::signal::{Kind, SIGNALS, Signal, find, nearest};
use crate::verdict::TaskId;
use crate::way::Way;
use world::WorldSpec;

/// Registered schema tag for `.ftask` files (`registries/formats.toml`).
pub const FTASK_SCHEMA: &str = "frob.task/1";
/// A file can authorise nothing, and says so.
const FLAGS: [&str; 3] = [
    "execution_authorized",
    "hardware_safety_signoff",
    "sim_to_real_certified",
];
const MEMBERS: [&str; 10] = [
    "name",
    "robot_family",
    "clock_num_hz",
    "clock_den_hz",
    "horizon_ticks",
    "ends",
    "requirements",
    "world",
    "randomization",
    "study",
];
/// Sections of the plan (section 24.4) that nothing reads yet.
const LATER: [&str; 5] = ["interface", "clocks", "terms", "signals", "reset"];
/// The longest horizon, in ticks of the requirements' clock.
const MOST_TICKS: u64 = 1 << 23;
const MOST_REQUIREMENTS: usize = 64;

/// Why a file is no mission.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskError {
    /// The member, for example `world.2.height` or `requirements.1.scale`.
    pub field: String,
    pub observed: String,
    pub required: String,
}

impl fmt::Display for TaskError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (field, observed, required) = (&self.field, &self.observed, &self.required);
        write!(f, "{field}: {observed}, needs {required}")
    }
}

impl std::error::Error for TaskError {}

pub(crate) type Result<T> = std::result::Result<T, TaskError>;

pub(crate) fn refuse<T>(
    field: &str,
    observed: impl ToString,
    required: impl ToString,
) -> Result<T> {
    Err(TaskError {
        field: field.into(),
        observed: observed.to_string(),
        required: required.to_string(),
    })
}

/// Rational clock specification (`num / den` Hz, strictly positive, `ADR-ARENA-06`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RationalClockHz {
    pub num: u64,
    pub den: u64,
}

/// Whether a requirement has to hold all the time or once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operator {
    Always,
    Eventually,
}

/// When a run is over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ends {
    /// As soon as every requirement that has to hold once has held. The others count up to then.
    AtTheGoal,
    AtTheHorizon,
}

/// One row: a signal, its bound, and the size of a margin that counts as one.
#[derive(Debug, Clone, PartialEq)]
pub struct Requirement {
    pub name: String,
    pub signal: usize,
    pub operator: Operator,
    pub op: CompareOp,
    /// In the unit that the signal is calculated in.
    pub bound: f64,
    pub scale: f64,
    /// It counts from the start up to this tick.
    pub window_ticks: u64,
}

/// What a study of many worlds should show.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Study {
    pub target_rate: Option<f64>,
    pub error_level: Option<f64>,
    pub worlds: Option<u64>,
}

/// A mission, every number checked.
#[derive(Debug, Clone, PartialEq)]
pub struct TaskSpec {
    pub name: String,
    /// Empty for any robot.
    pub robot_family: Vec<String>,
    /// Of the requirements.
    pub clock_hz: RationalClockHz,
    pub horizon_ticks: u64,
    pub ends: Ends,
    pub requirements: Vec<Requirement>,
    pub world: WorldSpec,
    pub study: Study,
}

fn text<'a>(field: &str, value: &'a Json<'_>) -> Result<&'a str> {
    match value.as_str().filter(|s| !s.trim().is_empty()) {
        Some(s) => Ok(s),
        None => refuse(field, "something else", "a text"),
    }
}

fn whole(field: &str, value: &Json<'_>, most: u64) -> Result<u64> {
    let read = value.as_int53().ok().and_then(|n| u64::try_from(n).ok());
    match read.filter(|n| (1..=most).contains(n)) {
        Some(n) => Ok(n),
        None => {
            let observed = value.as_num_lexeme().unwrap_or("something else");
            refuse(field, observed, format!("a whole number from 1 to {most}"))
        }
    }
}

fn members<'a, 'b>(field: &str, value: &'b Json<'a>) -> Result<&'b [Member<'a>]> {
    match value.as_object() {
        Some(list) => Ok(list),
        None => refuse(field, "something else", "an object"),
    }
}

impl Requirement {
    fn read(place: &str, value: &Json<'_>, horizon: u64) -> Result<Self> {
        const KNOWN: [&str; 7] = [
            "name",
            "channel",
            "operator",
            "comparator",
            "threshold",
            "scale",
            "window_ticks",
        ];
        for m in members(place, value)? {
            if !KNOWN.contains(&m.name.as_str()) {
                let near = nearest(&m.name, KNOWN.into_iter()).unwrap_or_default();
                let required = format!("a known member, such as {near}");
                return refuse(&format!("{place}.{}", m.name), "unknown", required);
            }
        }
        let must = |name: &str| match value.get(name) {
            Some(v) => Ok(&v.value),
            None => refuse(
                &format!("{place}.{name}"),
                "missing",
                "a value in every requirement",
            ),
        };
        let field = |name: &str| format!("{place}.{name}");
        let name = text(&field("name"), must("name")?)?.to_owned();
        let channel = text(&field("channel"), must("channel")?)?;
        let signal = match find(channel) {
            Ok(i) => i,
            Err(near) => {
                let required = format!("a signal of a run, such as {near}");
                return refuse(&field("channel"), channel, required);
            }
        };
        let operator = match value.get("operator").map(|v| v.value.as_str()) {
            None | Some(Some("always")) => Operator::Always,
            Some(Some("eventually")) => Operator::Eventually,
            Some(other) => {
                let observed = other.unwrap_or("something else");
                return refuse(&field("operator"), observed, "always or eventually");
            }
        };
        let op = match text(&field("comparator"), must("comparator")?)? {
            "<=" => CompareOp::Le,
            "<" => CompareOp::Lt,
            ">=" => CompareOp::Ge,
            ">" => CompareOp::Gt,
            other => return refuse(&field("comparator"), other, "<=, <, >= or >"),
        };
        let unit = SIGNALS[signal].unit;
        let number = |name: &str| {
            let value = must(name)?;
            let text = value.as_str().or(value.as_num_lexeme()).unwrap_or_default();
            match unit.read(text) {
                Some(v) => Ok(v),
                None => refuse(&field(name), text, unit.describe()),
            }
        };
        let (bound, scale) = (number("threshold")?, number("scale")?);
        if scale <= 0. {
            let required = format!("more than 0{}", unit.name());
            return refuse(&field("scale"), unit.write(scale), required);
        }
        let window_ticks = match value.get("window_ticks") {
            Some(v) => whole(&field("window_ticks"), &v.value, horizon)?,
            None => horizon,
        };
        Ok(Self {
            name,
            signal,
            operator,
            op,
            bound,
            scale,
            window_ticks,
        })
    }

    #[must_use]
    pub const fn signal(&self) -> &'static Signal {
        &SIGNALS[self.signal]
    }

    /// The same as a formula over the steps of a run, with this many to a tick. A signal of [`Kind::Interval`] has its first
    /// value after the first step.
    #[must_use]
    pub fn formula(&self, steps_per_tick: u64) -> ReqExpr {
        let start_tick = usize::from(self.signal().kind == Kind::Interval);
        let steps = self.window_ticks.saturating_mul(steps_per_tick);
        let end_tick = usize::try_from(steps).unwrap_or(usize::MAX);
        let inner = Box::new(ReqExpr::Atom {
            signal: self.signal().name.into(),
            op: self.op,
            bound: self.bound,
            scale: self.scale,
        });
        let always = if frob_core::planted!(crate::planted::CATALOG, "nc-2906") {
            self.operator == Operator::Eventually
        } else {
            self.operator == Operator::Always
        };
        if always {
            ReqExpr::Always {
                start_tick,
                end_tick,
                inner,
            }
        } else {
            ReqExpr::Eventually {
                start_tick,
                end_tick,
                inner,
            }
        }
    }

    /// The truth that this row has in every run, if it has one: such a row judges nothing.
    #[must_use]
    pub fn foregone(&self, horizon_s: f64) -> Option<bool> {
        let s = self.signal();
        let most = if s.name == "time" { horizon_s } else { s.most };
        let holds = |v: f64| match self.op {
            CompareOp::Le => v <= self.bound,
            CompareOp::Lt => v < self.bound,
            CompareOp::Ge => v >= self.bound,
            CompareOp::Gt => v > self.bound,
        };
        // An end without a limit lies on its side of every bound.
        match [holds(s.least), holds(most)] {
            [true, true] => Some(true),
            [false, false] => Some(false),
            _ => None,
        }
    }

    fn write(&self, o: &mut Object<'_>) -> std::result::Result<(), CanonError> {
        let unit = self.signal().unit;
        o.str("name", &self.name)?;
        o.str("channel", self.signal().name)?;
        o.str(
            "operator",
            match self.operator {
                Operator::Always => "always",
                Operator::Eventually => "eventually",
            },
        )?;
        o.str(
            "comparator",
            match self.op {
                CompareOp::Le => "<=",
                CompareOp::Lt => "<",
                CompareOp::Ge => ">=",
                CompareOp::Gt => ">",
            },
        )?;
        o.str("threshold", &unit.write(self.bound))?;
        o.str("scale", &unit.write(self.scale))?;
        o.int53("window_ticks", self.window_ticks as i64)
    }
}

fn study_of(value: &Json<'_>) -> Result<Study> {
    let mut study = Study::default();
    for m in members("study", value)? {
        let field = format!("study.{}", m.name);
        let value = &m.value.value;
        let share = || {
            let text = value.as_str().or(value.as_num_lexeme()).unwrap_or_default();
            match crate::unit::SHARE.read(text).filter(|v| *v > 0. && *v < 1.) {
                Some(v) => Ok(v),
                None => refuse(&field, text, "a share between 0 and 1"),
            }
        };
        match m.name.as_str() {
            "target_rate" => study.target_rate = Some(share()?),
            "error_level" => study.error_level = Some(share()?),
            "worlds" => study.worlds = Some(whole(&field, value, 1 << 20)?),
            _ => return refuse(&field, "unknown", "target_rate, error_level or worlds"),
        }
    }
    Ok(study)
}

/// Checks the header and that every member is known. Returns the document's object.
fn header<'a, 'b>(doc: &'b Json<'a>) -> Result<&'b [Member<'a>]> {
    let list = members("mission", doc)?;
    let schema = doc.get("schema").and_then(|s| s.value.as_str());
    if schema != Some(FTASK_SCHEMA) {
        return refuse("schema", schema.unwrap_or("missing"), FTASK_SCHEMA);
    }
    for flag in FLAGS {
        if doc.get(flag).and_then(|v| v.value.as_bool()) != Some(false) {
            return refuse(
                flag,
                "missing or not false",
                "false: a file cannot authorise anything",
            );
        }
    }
    for m in list {
        let name = m.name.as_str();
        if LATER.contains(&name) {
            return refuse(name, "stated", "a mission without it: nothing reads it yet");
        }
        if name != "schema" && !FLAGS.contains(&name) && !MEMBERS.contains(&name) {
            let near = nearest(name, MEMBERS.into_iter()).unwrap_or_default();
            let required = format!("a known member, such as {near}");
            return refuse(name, "unknown", required);
        }
    }
    Ok(list)
}

/// Reads only the world of a mission, for a check that needs no run. Every known member passes.
///
/// # Errors
/// As [`TaskSpec::read`], but a file without requirements is one as well.
pub fn read_world(bytes: &[u8]) -> Result<WorldSpec> {
    let doc = match admit(bytes, &Limits::default()) {
        Ok(doc) => doc,
        Err(e) => return refuse("mission", e, "a JSON document"),
    };
    header(doc.value())?;
    let Some(world) = doc.value().get("world") else {
        return refuse("world", "missing", "what the robot meets");
    };
    let ranges = doc.value().get("randomization").map(|v| &v.value);
    let world = WorldSpec::read(&world.value, ranges)?;
    world.check_ground()?;
    Ok(world)
}

impl TaskSpec {
    /// Reads and checks a mission. The ground is built at the ends of every range, so that no world of a study is missing
    /// one.
    ///
    /// # Errors
    /// Names the first member that is unknown, missing, has another unit or lies outside its limits.
    pub fn read(bytes: &[u8]) -> Result<Self> {
        let world = read_world(bytes)?;
        let doc = match admit(bytes, &Limits::default()) {
            Ok(doc) => doc,
            Err(e) => return refuse("mission", e, "a JSON document"),
        };
        let must = |name: &str| match doc.value().get(name) {
            Some(v) => Ok(&v.value),
            None => refuse(
                name,
                "missing",
                "a value in every mission that judges a run",
            ),
        };
        let get = |name: &str| doc.value().get(name).map(|v| &v.value);
        let title = text("name", must("name")?)?.to_owned();
        let robot_family = match get("robot_family") {
            None => Vec::new(),
            Some(Json::Arr(list)) => list
                .iter()
                .map(|v| Ok(text("robot_family", &v.value)?.to_owned()))
                .collect::<Result<_>>()?,
            Some(one) => vec![text("robot_family", one)?.to_owned()],
        };
        let clock_hz = RationalClockHz {
            num: whole("clock_num_hz", must("clock_num_hz")?, 1_000_000)?,
            den: get("clock_den_hz").map_or(Ok(1), |v| whole("clock_den_hz", v, 1_000_000))?,
        };
        let horizon_ticks = whole("horizon_ticks", must("horizon_ticks")?, MOST_TICKS)?;
        let ends = match get("ends").map(Json::as_str) {
            None | Some(Some("goal")) => Ends::AtTheGoal,
            Some(Some("horizon")) => Ends::AtTheHorizon,
            Some(other) => {
                return refuse("ends", other.unwrap_or("something else"), "goal or horizon");
            }
        };
        let rows = must("requirements")?.as_array().unwrap_or_default();
        if rows.is_empty() || rows.len() > MOST_REQUIREMENTS {
            let required = format!("a list of 1 to {MOST_REQUIREMENTS} requirements");
            return refuse("requirements", rows.len(), required);
        }
        let mut requirements: Vec<Requirement> = Vec::with_capacity(rows.len());
        let mut seen = BTreeSet::new();
        for (i, row) in rows.iter().enumerate() {
            let place = format!("requirements.{}", i + 1);
            let r = Requirement::read(&place, &row.value, horizon_ticks)?;
            if !seen.insert(r.name.clone()) {
                return refuse(&format!("{place}.name"), r.name, "a name of its own");
            }
            requirements.push(r);
        }
        let study = get("study").map_or(Ok(Study::default()), study_of)?;
        for name in ["distance", "duration"] {
            if world.span(name).is_some_and(|span| span.low <= 0.) {
                return refuse(
                    &format!("world.{name}"),
                    "0",
                    "more than 0, or no such value",
                );
            }
        }
        // A robot that keeps the speed of its mission must be able to come far enough in time.
        if let (Some(duration), Some(distance)) = (world.si("duration"), world.si("distance"))
            && world.si("speed").is_none_or(|v| v * duration <= distance)
        {
            let needed = crate::unit::SPEED.write(distance / duration);
            let observed = world.value("speed").map_or("missing", |v| v.text.as_str());
            let required = format!("more than {needed}, which is `distance` over `duration`");
            return refuse("world.speed", observed, required);
        }
        Ok(Self {
            name: title,
            robot_family,
            clock_hz,
            horizon_ticks,
            ends,
            requirements,
            world,
            study,
        })
    }

    /// The way of the body from its start: the stated path, or straight ahead to a goal this far away.
    #[must_use]
    pub fn way(&self, goal_m: f64) -> Option<Way> {
        if self.world.path_m.is_empty() {
            Way::straight(goal_m)
        } else {
            Way::new(self.world.path_m.clone())
        }
    }

    /// Whether the robot is sent on its way. If no value and no requirement asks for that, it is told to stand.
    #[must_use]
    pub fn goes(&self) -> bool {
        const ASKS: [&str; 3] = ["way.gone", "way.error", "goal.distance"];
        let values = ["speed", "distance"].iter();
        !self.world.path_m.is_empty()
            || values.into_iter().any(|v| self.world.value(v).is_some())
            || self.requirements.iter().any(|r| {
                let at_least = matches!(r.op, CompareOp::Ge | CompareOp::Gt);
                ASKS.contains(&r.signal().name) || r.signal().name == "body.moved" && at_least
            })
    }

    /// The length of a run.
    #[must_use]
    pub fn horizon_s(&self) -> f64 {
        self.horizon_ticks as f64 * self.clock_hz.den as f64 / self.clock_hz.num as f64
    }

    /// Encode canonical JSON bytes and derive the content-addressed [`TaskId`].
    pub fn canonical_bytes(&self) -> std::result::Result<Vec<u8>, CanonError> {
        to_canonical(self).map(|cb| cb.as_bytes().to_vec())
    }

    /// Derive the deterministic content-addressed [`TaskId`] (`t:<64 hex>`).
    pub fn task_id(&self) -> std::result::Result<TaskId, CanonError> {
        Ok(TaskId::from_digest(hash_blob(&self.canonical_bytes()?)))
    }

    /// What a run of this mission depends on. Its name and its study change no run.
    #[must_use]
    pub fn bare(&self) -> Self {
        Self {
            name: "run".into(),
            study: Study::default(),
            ..self.clone()
        }
    }

    /// The identity of [`Self::bare`].
    pub fn run_id(&self) -> std::result::Result<TaskId, CanonError> {
        self.bare().task_id()
    }
}

impl Canonical for TaskSpec {
    fn write(&self, v: CanonValue<'_>) -> std::result::Result<(), CanonError> {
        v.object(|o| {
            o.str("schema", FTASK_SCHEMA)?;
            for flag in FLAGS {
                o.bool(flag, false)?;
            }
            o.str("name", &self.name)?;
            if !self.robot_family.is_empty() {
                o.array("robot_family", |a| {
                    for family in &self.robot_family {
                        a.push_str(family);
                    }
                    Ok(())
                })?;
            }
            o.int53("clock_num_hz", self.clock_hz.num as i64)?;
            o.int53("clock_den_hz", self.clock_hz.den as i64)?;
            o.int53("horizon_ticks", self.horizon_ticks as i64)?;
            o.str(
                "ends",
                match self.ends {
                    Ends::AtTheGoal => "goal",
                    Ends::AtTheHorizon => "horizon",
                },
            )?;
            o.array("requirements", |a| {
                for r in &self.requirements {
                    a.push_object(|o| r.write(o))?;
                }
                Ok(())
            })?;
            self.world.write(o)?;
            if self.study == Study::default() {
                return Ok(());
            }
            o.object("study", |s| {
                let share = |v: f64| crate::unit::SHARE.write(v);
                if let Some(rate) = self.study.target_rate {
                    s.str("target_rate", &share(rate))?;
                }
                if let Some(level) = self.study.error_level {
                    s.str("error_level", &share(level))?;
                }
                if let Some(worlds) = self.study.worlds {
                    s.int53("worlds", worlds as i64)?;
                }
                Ok(())
            })
        })
    }
}
