//! Ground to test robots on, made from a family, its parameters and a seed (RC2-15).
//!
//! A world runs along x. Its floor is a line in the x-z plane that extends to both sides: level stretches, slopes and
//! upright faces. Rubble and rough fields lie on it. Everything is worked out in whole micrometres, so one recipe gives
//! the same world on every machine. Every edge that a robot can meet is rounded: on a sharp one the direction of a
//! contact is arbitrary, and a wheel climbs it at any friction. The floor ends, without a rounding, 5 m behind the start,
//! beside it and beyond the goal.
//!
//! The file of a world is its recipe with a digest of the result. Reading it makes the world again and compares.

mod family;
mod floor;
mod quantity;
mod rough;

pub use family::{COMMON, Family, Parameter};
pub use floor::{Geometry, Solid};

use family::{Values, read_values};
use floor::{Floor, metres};
use frob_core::{
    canon::{CanonError, Canonical, CanonicalBytes, Value, to_canonical},
    id::{Blake3, SceneId, SchemaName, hash_blob, identity},
    json::{Json, Limits, admit},
};

/// Any change of what a recipe gives needs a new number. A file of another generator is refused, never made differently.
pub const GENERATOR: &str = "frob.terrain/1";
pub const SCHEMA: &str = "frob.scene/1";
const FLAGS: [&str; 3] = [
    "execution_authorized",
    "hardware_safety_signoff",
    "sim_to_real_certified",
];
/// More of any of these would be a mistake rather than a world.
const MOST_SEGMENTS: usize = 64;
const MOST_BLOCKS: usize = 2_000;
const MOST_POINTS: usize = 1_000_000;

/// Why a recipe gives no world.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerrainError {
    /// The member or parameter, for example `rise` or `segments/1/rise`.
    pub field: String,
    pub observed: String,
    pub required: String,
}

impl TerrainError {
    fn new(
        field: impl Into<String>,
        observed: impl Into<String>,
        required: impl Into<String>,
    ) -> Self {
        Self {
            field: field.into(),
            observed: observed.into(),
            required: required.into(),
        }
    }
}

impl std::fmt::Display for TerrainError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (field, observed, required) = (&self.field, &self.observed, &self.required);
        write!(f, "{field}: {observed}, needs {required}")
    }
}

impl std::error::Error for TerrainError {}

type Result<T> = std::result::Result<T, TerrainError>;

/// One family with its parameters.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Segment {
    family: Family,
    values: Values,
}

/// How hard a segment is, in a unit of its family. Defined by its geometry, not by what robots do on it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Difficulty {
    pub family: Family,
    pub value: f64,
    pub unit: &'static str,
    /// Where the segment begins and ends, in metres ahead of the start.
    pub from_m: f64,
    pub to_m: f64,
}

/// A world: its recipe, and the floor that the recipe gives.
#[derive(Debug, Clone, PartialEq)]
pub struct World {
    family: Family,
    seed: u64,
    common: Values,
    segments: Vec<Segment>,
    floor: Floor,
    difficulties: Vec<Difficulty>,
}

impl World {
    /// `set` holds parameters as text with their unit, for example `("rise", "170mm")`. Only a course has `segments`, each
    /// with a family and its own parameters.
    pub fn new(
        family: Family,
        seed: u64,
        set: &[(&str, &str)],
        segments: &[(Family, Vec<(&str, &str)>)],
    ) -> Result<Self> {
        let course = family == Family::Course;
        if course == segments.is_empty() || segments.len() > MOST_SEGMENTS {
            return Err(TerrainError::new(
                "segments",
                segments.len().to_string(),
                if course {
                    format!("1 to {MOST_SEGMENTS} segments, each a family with its parameters")
                } else {
                    "none, because only the family course has segments".into()
                },
            ));
        }
        // A plain world is one segment, and its own parameters stand beside the common ones.
        let is_common = |name: &str| course || COMMON.iter().any(|p| p.name == name);
        let (common, own): (Vec<_>, Vec<_>) =
            set.iter().copied().partition(|(name, _)| is_common(name));
        let segments = if course {
            let mut list = Vec::with_capacity(segments.len());
            for (i, (family, own)) in segments.iter().enumerate() {
                if *family == Family::Course {
                    return Err(TerrainError::new(
                        format!("segments/{i}"),
                        "course",
                        "a family other than course",
                    ));
                }
                list.push(Segment {
                    family: *family,
                    values: read_values(family.parameters(), own, &format!("segments/{i}/"))?,
                });
            }
            list
        } else {
            vec![Segment {
                family,
                values: read_values(family.parameters(), &own, "")?,
            }]
        };
        let mut table = COMMON.to_vec();
        if course {
            table.extend(family.parameters());
        }
        Self::made(family, seed, read_values(&table, &common, "")?, segments)
    }

    fn made(family: Family, seed: u64, common: Values, segments: Vec<Segment>) -> Result<Self> {
        let get = |name: &str| common.get(name);
        for (name, least, what) in [
            ("approach", get("body") / 2, "half of `body`"),
            ("runout", get("body"), "`body`"),
            ("width", get("body"), "`body`"),
        ] {
            if get(name) < least {
                return Err(TerrainError::new(
                    name,
                    quantity::LENGTH.write(get(name)),
                    format!("at least {what}, so that the robot has free ground there"),
                ));
            }
        }
        let mut floor = Floor::new(get("approach"), get("width"), get("friction"));
        let mut difficulties = Vec::with_capacity(segments.len());
        for (i, segment) in segments.iter().enumerate() {
            if i > 0 {
                floor.level(get("between"));
            }
            let from = floor.x();
            let place = |mut e: TerrainError| {
                let own = segment
                    .family
                    .parameters()
                    .iter()
                    .any(|p| p.name == e.field);
                if family == Family::Course && own {
                    e.field = format!("segments/{i}/{}", e.field);
                }
                e
            };
            let laid = segment.family.lay(&mut floor, &segment.values, seed, i);
            let (value, unit) = laid.map_err(place)?;
            let (blocks, points) = floor.size();
            if blocks > MOST_BLOCKS || points > MOST_POINTS {
                return Err(place(TerrainError::new(
                    "length",
                    format!("{blocks} blocks and {points} points of rough fields so far"),
                    format!("at most {MOST_BLOCKS} blocks and {MOST_POINTS} points in a world"),
                )));
            }
            difficulties.push(Difficulty {
                family: segment.family,
                value,
                unit,
                from_m: metres(from),
                to_m: metres(floor.x()),
            });
        }
        let goal = floor.x() + get("runout") / 2;
        floor.finish(get("runout"));
        // The rounded edge of a gap or of the last step is no level ground.
        let [level_to, level_from] = floor.free();
        let beside = get("body") / 2;
        for (name, short) in [
            ("approach", beside - level_to),
            ("runout", 2 * (level_from - (goal - beside))),
        ] {
            if short > 0 {
                let least = quantity::LENGTH.write(get(name) + short);
                return Err(TerrainError::new(
                    name,
                    quantity::LENGTH.write(get(name)),
                    format!(
                        "at least {least}, so that the robot stands clear of the rounded edge there"
                    ),
                ));
            }
        }
        Ok(Self {
            family,
            seed,
            common,
            segments,
            floor,
            difficulties,
        })
    }

    /// Reads a file. If its digest is not that of the world made here, somebody has changed the file.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let admitted = admit(bytes, &Limits::default())
            .map_err(|e| TerrainError::new("scene", e.to_string(), "a JSON object"))?;
        let doc = admitted.value();
        let members = [
            "family",
            "generator",
            "parameters",
            "schema",
            "seed",
            "segments",
            "shapes_digest",
        ];
        allow(doc, "", &[&members[..], &FLAGS].concat())?;
        for (name, required) in [("schema", SCHEMA), ("generator", GENERATOR)] {
            let found = string(doc, name)?;
            if found != required {
                return Err(TerrainError::new(name, found, required));
            }
        }
        for flag in FLAGS {
            if doc.get(flag).and_then(|v| v.as_bool()) != Some(false) {
                return Err(TerrainError::new(flag, "not false", "false"));
            }
        }
        let family = Family::parse(string(doc, "family")?, "family")?;
        let seed = string(doc, "seed")?;
        let seed = seed
            .parse()
            .map_err(|_| TerrainError::new("seed", seed, "a whole number below 2^64"))?;
        let mut set = parameters(doc, "")?;
        let list = doc
            .get("segments")
            .and_then(|v| v.as_array())
            .ok_or_else(|| TerrainError::new("segments", "missing", "a list"))?;
        let mut segments = Vec::with_capacity(list.len());
        for (i, one) in list.iter().enumerate() {
            let place = format!("segments/{i}/");
            allow(one, &place, &["family", "parameters"])?;
            segments.push((
                Family::parse(string(one, "family")?, &format!("{place}family"))?,
                parameters(one, &place)?,
            ));
        }
        if family != Family::Course {
            match &mut segments[..] {
                [(the_same, own)] if *the_same == family => set.append(own),
                _ => {
                    return Err(TerrainError::new(
                        "segments",
                        format!("{} segments", segments.len()),
                        format!("one segment of the family {}", family.name()),
                    ));
                }
            }
            segments.clear();
        }
        let world = Self::new(family, seed, &set, &segments)?;
        let (recorded, made) = (
            string(doc, "shapes_digest")?,
            world.shapes_digest().to_hex(),
        );
        if recorded != made {
            return Err(TerrainError::new(
                "shapes_digest",
                recorded,
                format!("{made}, the digest of the world that this recipe gives"),
            ));
        }
        Ok(world)
    }

    pub fn canonical_bytes(&self) -> Result<CanonicalBytes> {
        to_canonical(self).map_err(|e| TerrainError::new("scene", e.to_string(), "canonical JSON"))
    }

    pub fn id(&self) -> Result<SceneId> {
        let schema = SchemaName::parse(SCHEMA)
            .map_err(|e| TerrainError::new("schema", e.to_string(), SCHEMA))?;
        let bytes = self.canonical_bytes()?;
        Ok(SceneId::from_digest(identity(&schema, &bytes)))
    }

    /// Of everything that is solid in this world, in whole micrometres and millionths.
    #[must_use]
    pub fn shapes_digest(&self) -> Blake3 {
        hash_blob(&self.floor.bytes())
    }

    /// Everything solid, in metres, with the robot's start at the origin and the way ahead along x.
    #[must_use]
    pub fn solids(&self) -> Vec<Solid> {
        self.floor.solids()
    }

    /// Where the floor changes its height, and its height from there on. `None` if there is more to know: a slope, a
    /// rough field or rubble.
    #[must_use]
    pub fn steps(&self) -> Option<Vec<(f64, f64)>> {
        self.floor.steps()
    }

    /// The two ends of the part of a slope that goes up, each as its place along x and its height. `None` if the segment is
    /// not a slope.
    #[must_use]
    pub fn way_up(&self, segment: usize) -> Option<[[f64; 2]; 2]> {
        let of = self.difficulties.get(segment)?;
        let from = (of.from_m * 1e6).round() as i64;
        let slope = of.family == Family::Slope;
        slope.then(|| self.floor.rise_from(from)).flatten()
    }

    /// The smallest and the greatest radius of an edge that a robot can meet, `None` if there is no edge.
    #[must_use]
    pub fn edges_m(&self) -> Option<[f64; 2]> {
        self.floor.edges().map(|radii| radii.map(metres))
    }

    #[must_use]
    pub const fn family(&self) -> Family {
        self.family
    }

    #[must_use]
    pub const fn seed(&self) -> u64 {
        self.seed
    }

    /// Of the floor beside everything that states its own.
    #[must_use]
    pub fn friction(&self) -> f64 {
        metres(self.common.get("friction"))
    }

    /// One for every segment, in their order along the way.
    #[must_use]
    pub fn difficulties(&self) -> &[Difficulty] {
        &self.difficulties
    }

    /// The level floor ahead of the start, up to the first obstacle.
    #[must_use]
    pub fn approach_m(&self) -> f64 {
        metres(self.common.get("approach"))
    }

    /// The way from the start to the middle of the free ground behind the last segment.
    #[must_use]
    pub fn goal_m(&self) -> f64 {
        let last = self.difficulties.last().map_or(0., |d| d.to_m);
        last + metres(self.common.get("runout")) / 2.
    }
}

impl Canonical for World {
    fn write(&self, w: Value<'_>) -> std::result::Result<(), CanonError> {
        w.object(|o| {
            o.str("schema", SCHEMA)?;
            o.str("generator", GENERATOR)?;
            o.str("family", self.family.name())?;
            o.str("seed", &self.seed.to_string())?;
            o.object("parameters", |o| self.common.write(o))?;
            o.array("segments", |list| {
                for segment in &self.segments {
                    list.push_object(|o| {
                        o.str("family", segment.family.name())?;
                        o.object("parameters", |o| segment.values.write(o))
                    })?;
                }
                Ok(())
            })?;
            o.str("shapes_digest", &self.shapes_digest().to_hex())?;
            for flag in FLAGS {
                o.bool(flag, false)?;
            }
            Ok(())
        })
    }
}

fn allow(v: &Json<'_>, place: &str, names: &[&str]) -> Result<()> {
    let members = v
        .as_object()
        .ok_or_else(|| TerrainError::new(format!("{place}scene"), "not an object", "an object"))?;
    let unknown = members.iter().find(|m| !names.contains(&m.name.as_str()));
    unknown.map_or(Ok(()), |m| {
        let field = format!("{place}{}", m.name);
        let required = format!("only {}", names.join(", "));
        Err(TerrainError::new(field, "unknown member", required))
    })
}

fn string<'a>(v: &'a Json<'_>, name: &str) -> Result<&'a str> {
    v.get(name)
        .and_then(|v| v.as_str())
        .ok_or_else(|| TerrainError::new(name, "missing", "a string"))
}

/// The member `parameters`, as pairs of name and value.
fn parameters<'a>(v: &'a Json<'_>, place: &str) -> Result<Vec<(&'a str, &'a str)>> {
    let wrong = || {
        let field = format!("{place}parameters");
        TerrainError::new(field, "missing or not text", "an object of strings")
    };
    let members = v.get("parameters").and_then(|v| v.as_object());
    members
        .ok_or_else(wrong)?
        .iter()
        .map(|m| Ok((m.name.as_str(), m.value.as_str().ok_or_else(wrong)?)))
        .collect()
}
