//! What names one episode: every input that changes its bits, and nothing else.

use super::CellError;
use frob_core::{
    addr,
    canon::{CanonError, Canonical, CanonicalBytes, Value, to_canonical},
    fork::WorldAddr,
    id::{Blake3, SchemaName, identity},
    json::{Json, Limits, admit},
    streams::{SCENE_FIELD, key},
};
use std::{fmt, str::FromStr};

/// Raise this number whenever the scene compiler, a rule of a controller or the content of the state digest changes.
/// Without that, the id of a stored cell would name another result.
pub const RUNNER_VERSION: u32 = 2;
pub const SCHEMA: &str = "frob.cell/1";
/// Stands where a cell has no controller, no mission, no battery, no winding or no earlier cell to start from.
pub const NONE: &str = "none";
/// The controller reads the state of the simulation, without the errors and the delay of sensors.
pub const IDEAL: &str = "ideal";
/// A constant pose names every joint that it sets.
const LONGEST_NAME: usize = 4096;

/// Whether a text can stand for a part of an address.
#[must_use]
pub fn is_name(text: &str) -> bool {
    (1..=LONGEST_NAME).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_graphic())
}

/// The name of a cell, made from its whole address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CellId(Blake3);

impl CellId {
    pub const PREFIX: &'static str = "cell:";

    #[must_use]
    pub const fn digest(&self) -> &Blake3 {
        &self.0
    }
}

impl fmt::Display for CellId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", Self::PREFIX, self.0)
    }
}

impl FromStr for CellId {
    type Err = CellError;

    fn from_str(s: &str) -> Result<Self, CellError> {
        s.strip_prefix(Self::PREFIX)
            .and_then(|hex| Blake3::from_hex(hex).ok())
            .map(Self)
            .ok_or_else(|| CellError::new("cell", s, "cell: and 64 lowercase hexadecimal digits"))
    }
}

/// A change that no document holds: one in the middle of a run, or one relative to a drawn value.
#[derive(Debug, Clone, PartialEq)]
pub struct Edit {
    /// The step before which it takes effect; 0 is the start.
    pub at_tick: u64,
    /// The quantity with its unit, for example `start_x_m` or `friction_times`.
    pub field: String,
    pub value: f64,
}

/// The address of one episode. The same address gives the same bits.
///
/// A design, a world, a mission or a controller stands here by the digest of its document. An edited document is another
/// document, so that a repair tried here and then written into the design finds the same cells again.
#[derive(Debug, Clone, PartialEq)]
pub struct Cell {
    pub design: String,
    pub world: String,
    /// `none`, `fixture:<name>`, `auto:<digest>` or `policy:<digest>`.
    pub controller: String,
    /// What is asked of the robot and which ranges are drawn from. Its name and the plan of its study stay out: they
    /// change no run.
    pub mission: String,
    pub sensing: String,
    /// `ideal`, or `motors:<digest>` of the cards of its motors, their gear and its battery.
    pub motors: String,
    /// `none`, or `charge:<share>` of the usable energy at the start.
    pub battery: String,
    /// `none` for ideal drives, or how warm the motors start: `cold`, `soaked:<degrees Celsius>`, or `steady` for what the
    /// job of the mission makes of them.
    pub winding: String,
    /// In the order of their steps, then of their fields.
    pub edits: Vec<Edit>,
    /// `none`, or the cell and the step from which this one goes on.
    pub start: String,
    pub address: WorldAddr,
    /// The horizon, in steps.
    pub ticks: u64,
    /// The step in seconds, as numerator and denominator. The profile states one too, but a run may use half of it.
    pub step: (u64, u64),
    /// Digest of the contact profile.
    pub profile: Blake3,
    pub engine: String,
    pub runner: u32,
}

impl Cell {
    /// A cell without controller, mission or edits, in which everything is new and charged.
    #[must_use]
    pub fn new(
        design: impl Into<String>,
        world: impl Into<String>,
        address: WorldAddr,
        (ticks, step): (u64, (u64, u64)),
        profile: Blake3,
        engine: impl Into<String>,
    ) -> Self {
        let common = gcd(step.0, step.1).max(1);
        Self {
            design: design.into(),
            world: world.into(),
            controller: NONE.into(),
            mission: NONE.into(),
            sensing: IDEAL.into(),
            motors: IDEAL.into(),
            battery: NONE.into(),
            winding: NONE.into(),
            edits: Vec::new(),
            start: NONE.into(),
            address,
            ticks,
            step: (step.0 / common, step.1 / common),
            profile,
            engine: engine.into(),
            runner: RUNNER_VERSION,
        }
    }

    /// The same cell with these changes as well.
    #[must_use]
    pub fn with_edits(mut self, more: impl IntoIterator<Item = Edit>) -> Self {
        self.edits.extend(more);
        self.edits
            .sort_by(|a, b| (a.at_tick, &a.field).cmp(&(b.at_tick, &b.field)));
        self
    }

    fn names(&self) -> [(&'static str, &str); 10] {
        [
            ("design", &self.design),
            ("world", &self.world),
            ("controller", &self.controller),
            ("mission", &self.mission),
            ("sensing", &self.sensing),
            ("motors", &self.motors),
            ("battery", &self.battery),
            ("winding", &self.winding),
            ("start", &self.start),
            ("engine", &self.engine),
        ]
    }

    /// One episode has one spelling, and no part of it is left open.
    fn check(&self) -> Result<(), CellError> {
        for (field, name) in self.names() {
            if !is_name(name) {
                return Err(CellError::new(
                    field,
                    format!("{name:?}"),
                    format!("1 to {LONGEST_NAME} visible ASCII characters, or none"),
                ));
            }
        }
        let (num, den) = self.step;
        if num == 0 || den == 0 || gcd(num, den) != 1 {
            let required = "a positive fraction in lowest terms";
            return Err(CellError::new("step", format!("{num}/{den}"), required));
        }
        if self.ticks == 0 {
            return Err(CellError::new("ticks", "0", "at least one step"));
        }
        for (i, edit) in self.edits.iter().enumerate() {
            let place = format!("edits/{i}");
            if edit.field.is_empty() || !edit.value.is_finite() {
                let observed = format!("{:?} = {}", edit.field, edit.value);
                return Err(CellError::new(place, observed, "a name and a finite value"));
            }
            let after = |a: &Edit| (a.at_tick, &a.field) >= (edit.at_tick, &edit.field);
            if i > 0 && after(&self.edits[i - 1]) {
                let observed = format!("{} at step {}", edit.field, edit.at_tick);
                let required = "each field once per step, in the order of steps and fields";
                return Err(CellError::new(place, observed, required));
            }
        }
        Ok(())
    }

    pub fn canonical_bytes(&self) -> Result<CanonicalBytes, CellError> {
        self.check()?;
        to_canonical(self).map_err(|e| CellError::new("cell", e.to_string(), "canonical JSON"))
    }

    pub fn id(&self) -> Result<CellId, CellError> {
        let mut named = self.clone();
        if frob_core::planted!(crate::planted::CATALOG, "nc-2898") {
            named.step = (1, 1);
        }
        if frob_core::planted!(crate::planted::CATALOG, "nc-2899") {
            named.address.world = 0;
        }
        if frob_core::planted!(crate::planted::CATALOG, "nc-2900") {
            named.mission = NONE.into();
        }
        let schema = SchemaName::parse(SCHEMA)
            .map_err(|e| CellError::new("schema", e.to_string(), SCHEMA))?;
        Ok(CellId(identity(&schema, &named.canonical_bytes()?)))
    }

    /// Reads what [`Self::canonical_bytes`] wrote.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, CellError> {
        let admitted = admit(bytes, &Limits::default())
            .map_err(|e| CellError::new("cell", e.to_string(), "a JSON object"))?;
        let doc = admitted.value();
        let schema = string(doc, "schema")?;
        if schema != SCHEMA {
            return Err(CellError::new("schema", schema, SCHEMA));
        }
        let owned = |name| string(doc, name).map(str::to_owned);
        let step = string(doc, "step")?;
        let part = |s: &str| s.parse::<u64>().ok();
        let step = step
            .split_once('/')
            .and_then(|(num, den)| Some((part(num)?, part(den)?)))
            .ok_or_else(|| CellError::new("step", step, "<whole number>/<whole number>"))?;
        let list = member(doc, "edits")?
            .as_array()
            .ok_or_else(|| CellError::new("edits", "not a list", "a list"))?;
        let edits = list
            .iter()
            .map(|e| {
                Ok(Edit {
                    at_tick: whole(e, "at_tick")?,
                    field: string(e, "field")?.to_owned(),
                    value: number(e, "value")?,
                })
            })
            .collect::<Result<_, CellError>>()?;
        let place = member(doc, "address")?;
        let profile = string(doc, "profile")?;
        let runner = whole(doc, "runner")?;
        let cell = Self {
            design: owned("design")?,
            world: owned("world")?,
            controller: owned("controller")?,
            mission: owned("mission")?,
            sensing: owned("sensing")?,
            motors: owned("motors")?,
            battery: owned("battery")?,
            winding: owned("winding")?,
            edits,
            start: owned("start")?,
            address: WorldAddr::new(
                whole(place, "run_seed")?,
                whole(place, "world")?,
                whole(place, "episode")?,
            ),
            ticks: whole(doc, "ticks")?,
            step,
            profile: Blake3::from_hex(profile)
                .map_err(|_| CellError::new("profile", profile, "a BLAKE3 digest"))?,
            engine: owned("engine")?,
            runner: u32::try_from(runner)
                .map_err(|_| CellError::new("runner", runner.to_string(), "a small number"))?,
        };
        cell.check()?;
        Ok(cell)
    }
}

impl Canonical for Cell {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("schema", SCHEMA)?;
            for (field, name) in self.names() {
                o.str(field, name)?;
            }
            o.member_term("address", &self.address)?;
            o.array("edits", |list| {
                for edit in &self.edits {
                    list.push_object(|o| {
                        o.u64str("at_tick", edit.at_tick)?;
                        o.str("field", &edit.field)?;
                        o.f64_shortest("value", edit.value)
                    })?;
                }
                Ok(())
            })?;
            o.u64str("ticks", self.ticks)?;
            o.str("step", &format!("{}/{}", self.step.0, self.step.1))?;
            o.str("profile", &self.profile.to_hex())?;
            o.u64str("runner", u64::from(self.runner))
        })
    }
}

/// Every design meets every world, all the designs of one world after each other: comparisons are paired, and a plan that
/// is cut short has whole pairs. Cell `i` holds design `i % designs.len()` in world `i / designs.len()`.
#[must_use]
pub fn cross(designs: &[Cell], worlds: &[(String, WorldAddr)]) -> Vec<Cell> {
    worlds
        .iter()
        .flat_map(|(world, address)| {
            designs.iter().map(|design| Cell {
                world: world.clone(),
                address: *address,
                ..design.clone()
            })
        })
        .collect()
}

/// How far a neighbour starts from the cell under study at most: in metres, in radians, and as a share of the friction.
const NEAR: [(&str, f64); 4] = [
    ("friction_times", 0.03),
    ("start_x_m", 0.01),
    ("start_y_m", 0.01),
    ("start_yaw_rad", 0.035),
];

/// The small changes that make neighbour `index` of a cell. They depend on the cell under study and not on what is being
/// tried on it, so that every repair of the cell meets the same neighbours. The world address stays that of the cell:
/// another seed would be another world.
pub fn neighbour(of: &CellId, index: u32) -> Result<Vec<Edit>, CellError> {
    let word = |i: usize| {
        let mut four = [0; 4];
        four.copy_from_slice(&of.0.as_bytes()[4 * i..4 * i + 4]);
        u32::from_le_bytes(four)
    };
    let place = addr::WorldAddr {
        run_seed: u64::from(word(0)) | u64::from(word(1)) << 32,
        namespace: word(2),
        world: index,
        episode: word(3),
        fork: word(4),
    };
    NEAR.iter()
        .map(|&(field, most)| {
            let draw = key::by_cell(place, SCENE_FIELD, 0, field)
                .map_err(|_| CellError::new(field, "no stream", "a named stream"))?;
            let share = 2. * f64::from(addr::uniform_f32(addr::block(draw)[0])) - 1.;
            let middle = if field.ends_with("_times") { 1. } else { 0. };
            Ok(Edit {
                at_tick: 0,
                field: field.into(),
                value: middle + most * share,
            })
        })
        .collect()
}

const fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

pub(super) fn member<'a, 'b>(v: &'a Json<'b>, name: &str) -> Result<&'a Json<'b>, CellError> {
    v.get(name)
        .map(|v| &**v)
        .ok_or_else(|| CellError::new(name, "missing", "a member of this name"))
}

pub(super) fn string<'a>(v: &'a Json<'_>, name: &str) -> Result<&'a str, CellError> {
    let wrong = || CellError::new(name, "not text", "a string");
    member(v, name)?.as_str().ok_or_else(wrong)
}

pub(super) fn whole(v: &Json<'_>, name: &str) -> Result<u64, CellError> {
    member(v, name)?
        .as_u64str()
        .map_err(|e| CellError::new(name, e.to_string(), "a whole number as text"))
}

pub(super) fn number(v: &Json<'_>, name: &str) -> Result<f64, CellError> {
    member(v, name)?
        .as_f64_lexeme()
        .map(|(_, value)| value)
        .map_err(|e| CellError::new(name, e.to_string(), "a number"))
}
