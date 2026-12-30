//! The families of ground, their parameters, and how each is laid.

use super::{
    GENERATOR, Result, TerrainError,
    floor::{Block, Floor, metres},
    quantity::{ANGLE, COUNT, LENGTH, Quantity, SHARE},
    rough::{Field, Spectrum, cosine},
};
use frob_core::{
    addr::{WorldAddr, block},
    canon::{CanonError, Object},
    streams::{SCENE_FIELD, entity_of_name, key},
};

/// A block of rubble stands in a square cell of this size. The largest block fits at any turn, moved from the middle by
/// [`JITTER`]: so blocks never touch, whatever their size.
const PITCH: i64 = 220_000;
const JITTER: i64 = 25_000;
/// A rough field and its border need this much.
const FIELD: i64 = 1_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    Flat,
    /// Up at an angle, level, and down again.
    Slope,
    /// A sill: an upright face, a level top, and down by a face or a ramp.
    Lip,
    /// Steps up.
    Stairs,
    /// A random surface with a stated spectrum.
    Rough,
    /// Blocks that stand on the floor without touching.
    Rubble,
    /// Trenches across the way.
    Gaps,
    /// Stretches with their own friction.
    Patches,
    /// Several of the others, one after another.
    Course,
}

/// One number that a family takes. Values are whole micrometres, millionths of a degree, millionths or counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Parameter {
    pub name: &'static str,
    quantity: Quantity,
    default: i64,
    least: i64,
    most: i64,
    pub what: &'static str,
}

impl Parameter {
    /// The value of a text like `170mm`, in SI units.
    ///
    /// # Errors
    /// Another unit, a finer number than the parameter has, or one outside its limits.
    pub fn read(&self, text: &str) -> Result<f64> {
        Ok(self.quantity.to_si(self.exact(text, "")?))
    }

    /// The value of a text whatever the limits are.
    #[must_use]
    pub fn si(&self, text: &str) -> Option<f64> {
        self.quantity.read(text).map(|v| self.quantity.to_si(v))
    }

    /// The least and the greatest value in SI units.
    #[must_use]
    pub fn limits(&self) -> [f64; 2] {
        [self.least, self.most].map(|v| self.quantity.to_si(v))
    }

    /// The value of a world that states none, in SI units.
    #[must_use]
    pub fn usual(&self) -> f64 {
        self.quantity.to_si(self.default)
    }

    /// The text of the nearest value that the parameter can have to one in SI units.
    #[must_use]
    pub fn write(&self, si: f64) -> String {
        let value = self.quantity.of_si(si).clamp(self.least, self.most);
        self.quantity.write(value)
    }

    /// The value for a random word, each one that the parameter can have between the two being as likely.
    #[must_use]
    pub fn between(&self, low: f64, high: f64, word: u32) -> f64 {
        let [low, high] = [low, high].map(|v| self.quantity.of_si(v));
        self.quantity.to_si(evenly(low, high, word))
    }

    fn exact(&self, text: &str, place: &str) -> Result<i64> {
        let read = self.quantity.read(text);
        read.filter(|v| (self.least..=self.most).contains(v))
            .ok_or_else(|| {
                let [least, most] = [self.least, self.most].map(|v| self.quantity.write(v));
                let kind = self.quantity.describe();
                let required = format!("{kind}, from {least} to {most} ({})", self.what);
                TerrainError::new(format!("{place}{}", self.name), text, required)
            })
    }
}

const MM: i64 = 1_000;
const M: i64 = 1_000_000;
const ONE: i64 = 1_000_000;

const fn length(
    name: &'static str,
    [default, least, most]: [i64; 3],
    what: &'static str,
) -> Parameter {
    parameter(name, LENGTH, [default, least, most], what)
}

const fn parameter(
    name: &'static str,
    quantity: Quantity,
    [default, least, most]: [i64; 3],
    what: &'static str,
) -> Parameter {
    Parameter {
        name,
        quantity,
        default,
        least,
        most,
        what,
    }
}

const EDGE: &str = "radius of every edge; on a sharp one a wheel climbs at any friction";
const COUNTS: [i64; 3] = [3, 1, 50];

/// Every world has these.
pub const COMMON: &[Parameter] = &[
    length(
        "approach",
        [M, 100 * MM, 10 * M],
        "level floor from the start to the first obstacle",
    ),
    length(
        "body",
        [600 * MM, 100 * MM, 5 * M],
        "size of the robot that start and goal have free ground for",
    ),
    parameter(
        "friction",
        SHARE,
        [800_000, 10_000, 3 * ONE],
        "friction of the floor",
    ),
    length(
        "runout",
        [2 * M, 100 * MM, 20 * M],
        "level floor behind the last obstacle, with the goal in its middle",
    ),
    length(
        "width",
        [2 * M, 220 * MM, 10 * M],
        "of the part of the floor that carries rubble or a rough field",
    ),
];

impl Family {
    pub const ALL: [Self; 9] = [
        Self::Flat,
        Self::Slope,
        Self::Lip,
        Self::Stairs,
        Self::Rough,
        Self::Rubble,
        Self::Gaps,
        Self::Patches,
        Self::Course,
    ];

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Flat => "flat",
            Self::Slope => "slope",
            Self::Lip => "lip",
            Self::Stairs => "stairs",
            Self::Rough => "rough",
            Self::Rubble => "rubble",
            Self::Gaps => "gaps",
            Self::Patches => "patches",
            Self::Course => "course",
        }
    }

    /// `field` names the place in the recipe for the message.
    pub fn parse(name: &str, field: &str) -> Result<Self> {
        Self::ALL
            .into_iter()
            .find(|f| f.name() == name)
            .ok_or_else(|| {
                let names = Self::ALL.map(Self::name).join(", ");
                let more = if matches!(name, "soil" | "sand" | "mud" | "gravel") {
                    "; soft ground is not modelled"
                } else {
                    ""
                };
                TerrainError::new(field, name, format!("one of {names}{more}"))
            })
    }

    /// Those that it has beside [`COMMON`].
    #[must_use]
    pub const fn parameters(self) -> &'static [Parameter] {
        match self {
            Self::Flat => {
                const {
                    &[length(
                        "length",
                        [2 * M, 10 * MM, 20 * M],
                        "of this stretch",
                    )]
                }
            }
            Self::Slope => {
                const {
                    &[
                        length("edge_radius", [2 * MM, 100, 50 * MM], EDGE),
                        length(
                            "length",
                            [2 * M, 100 * MM, 20 * M],
                            "of the way up, measured level; the way down is as long",
                        ),
                        parameter(
                            "slope",
                            ANGLE,
                            [10 * ONE, ONE / 10, 45 * ONE],
                            "angle of the way up and of the way down",
                        ),
                        length(
                            "top",
                            [M, 100 * MM, 20 * M],
                            "level stretch between the two",
                        ),
                    ]
                }
            }
            Self::Lip => {
                const {
                    &[
                        length("edge_radius", [2 * MM, 100, 50 * MM], EDGE),
                        length("height", [20 * MM, 200, 500 * MM], "of the lip"),
                        length("length", [100 * MM, 10 * MM, 20 * M], "of its level top"),
                        length(
                            "ramp_length",
                            [0, 0, 20 * M],
                            "of a ramp down behind it, measured level; 0 is an upright face",
                        ),
                    ]
                }
            }
            Self::Stairs => {
                const {
                    &[
                        parameter("count", COUNT, [5, 1, 50], "of the steps"),
                        length(
                            "going",
                            [280 * MM, 50 * MM, M],
                            "from one step to the next, measured level",
                        ),
                        length(
                            "going_spread",
                            [5 * MM, 0, 200 * MM],
                            "by which a going is longer or shorter at most",
                        ),
                        length("nosing_radius", [2 * MM, 100, 50 * MM], EDGE),
                        length("rise", [170 * MM, 5 * MM, 400 * MM], "of a step"),
                        length(
                            "rise_spread",
                            [3 * MM, 0, 100 * MM],
                            "by which a rise is higher or lower at most",
                        ),
                    ]
                }
            }
            Self::Rough => {
                const {
                    &[
                        length("length", [3 * M, FIELD, 20 * M], "of the field"),
                        length("longest", [M, 100 * MM, 5 * M], "its longest wave"),
                        length(
                            "rms",
                            [10 * MM, 100, 50 * MM],
                            "root mean square of its height",
                        ),
                        length("shortest", [100 * MM, 60 * MM, 5 * M], "its shortest wave"),
                        parameter(
                            "waviness",
                            COUNT,
                            [2, 0, 4],
                            "power of its spectrum: w in n^-w, with n waves to the metre",
                        ),
                    ]
                }
            }
            Self::Rubble => {
                const {
                    &[
                        length("edge_radius", [2 * MM, 100, 50 * MM], EDGE),
                        length(
                            "height",
                            [40 * MM, MM, 200 * MM],
                            "of the highest possible block; the lowest has half of it",
                        ),
                        length("length", [3 * M, PITCH, 20 * M], "of the field"),
                        parameter(
                            "share",
                            SHARE,
                            [600_000, 0, ONE],
                            "of the places, 220 mm apart, that have a block",
                        ),
                        length(
                            "size",
                            [100 * MM, 10 * MM, 120 * MM],
                            "greatest length and width of a block; the least is 0.6 of it",
                        ),
                    ]
                }
            }
            Self::Gaps => {
                const {
                    &[
                        parameter("count", COUNT, COUNTS, "of the gaps"),
                        length("depth", [100 * MM, MM, M], "of a gap"),
                        length("edge_radius", [2 * MM, 100, 50 * MM], EDGE),
                        length("gap", [100 * MM, 5 * MM, M], "width of a gap along the way"),
                        length(
                            "gap_spread",
                            [20 * MM, 0, 500 * MM],
                            "by which a gap is wider or narrower at most",
                        ),
                        length(
                            "spacing",
                            [600 * MM, 100 * MM, 5 * M],
                            "level floor between two gaps",
                        ),
                    ]
                }
            }
            Self::Patches => {
                const {
                    &[
                        parameter("count", COUNT, COUNTS, "of the patches"),
                        length("patch_length", [M, 50 * MM, 20 * M], "of a patch"),
                        parameter(
                            "patch_friction",
                            SHARE,
                            [300_000, 10_000, 3 * ONE],
                            "friction of a patch",
                        ),
                        parameter(
                            "patch_spread",
                            SHARE,
                            [100_000, 0, ONE],
                            "by which the friction of a patch is higher or lower at most",
                        ),
                        length(
                            "spacing",
                            [500 * MM, 50 * MM, 5 * M],
                            "floor between two patches",
                        ),
                    ]
                }
            }
            Self::Course => {
                const {
                    &[length(
                        "between",
                        [M, 100 * MM, 20 * M],
                        "level floor between two segments",
                    )]
                }
            }
        }
    }

    /// Lays one segment, and gives its difficulty with the unit. `position` is its place in the course.
    pub(super) fn lay(
        self,
        floor: &mut Floor,
        values: &Values,
        seed: u64,
        position: usize,
    ) -> Result<(f64, &'static str)> {
        let v = |name: &str| values.get(name);
        let draws = Draws::new(seed, self, position);
        Ok(match self {
            // `World::new` lays the segments of a course.
            Self::Course => (0., "m"),
            Self::Flat => {
                floor.level(v("length"));
                (0., "m")
            }
            Self::Slope => {
                let turns = metres(v("slope")) / 360.;
                let tangent = cosine(turns - 0.25) / cosine(turns);
                let rise = (v("length") as f64 * tangent).round() as i64;
                floor.slope(v("length"), rise, v("edge_radius"));
                floor.level(v("top"));
                floor.slope(v("length"), -rise, v("edge_radius"));
                (metres(v("slope")), "deg")
            }
            Self::Lip => {
                let (edge, height, ramp) = (v("edge_radius"), v("height"), v("ramp_length"));
                values.below("edge_radius", height, "`height`")?;
                values.below("edge_radius", v("length") / 2, "half of `length`")?;
                // A steeper ramp than its top is long would come out of the front.
                let least = height.max(height * height / v("length"));
                if ramp != 0 && ramp < least {
                    return Err(values.wrong(
                        "ramp_length",
                        format!("0, or at least {}", LENGTH.write(least)),
                    ));
                }
                floor.step(height, edge);
                floor.level(v("length"));
                if ramp == 0 {
                    floor.step(-height, edge);
                } else {
                    floor.slope(ramp, -height, edge);
                }
                (metres(height), "m")
            }
            Self::Stairs => {
                let nosing = "nosing_radius";
                values.below(nosing, v("rise") - v("rise_spread"), "the lowest rise")?;
                let shortest = v("going") - v("going_spread");
                values.below(nosing, shortest / 2, "half of the shortest going")?;
                let mut highest = 0;
                for i in 0..v("count") as u32 {
                    if i > 0 {
                        floor.level(v("going") + draws.around("going", i, v("going_spread")));
                    }
                    let rise = v("rise") + draws.around("rise", i, v("rise_spread"));
                    floor.step(rise, v(nosing));
                    highest = highest.max(rise);
                }
                (metres(highest), "m")
            }
            Self::Rough => {
                let spectrum = Spectrum {
                    rms: v("rms"),
                    longest: v("longest"),
                    shortest: v("shortest"),
                    waviness: v("waviness"),
                };
                if spectrum.shortest >= spectrum.longest {
                    return Err(values.wrong("shortest", "shorter than `longest`"));
                }
                if floor.width() < FIELD {
                    return Err(TerrainError::new(
                        "width",
                        LENGTH.write(floor.width()),
                        format!("at least {} for a rough field", LENGTH.write(FIELD)),
                    ));
                }
                let part = |name: &str, i| f64::from(draws.word(name, i)) / 4_294_967_296.;
                let field = Field::new(v("length"), floor.width(), &spectrum, part);
                if field.is_sharp() {
                    return Err(values.wrong(
                        "rms",
                        "lower, or `shortest` longer: this field folds down as sharply as the edge of a box",
                    ));
                }
                floor.field(v("length"), field);
                (metres(spectrum.rms), "m")
            }
            Self::Rubble => {
                let edge = v("edge_radius");
                values.below("edge_radius", v("height") / 2, "half of `height`")?;
                values.below("edge_radius", v("size") * 3 / 10, "0.3 of `size`")?;
                let beside = (floor.width() / PITCH - 1) / 2;
                let pairs = floor.width() / PITCH / 2;
                let mut highest = 0;
                for column in 0..v("length") / PITCH {
                    // Every other column is moved to the side by half a cell, like bricks. In straight rows, wheels that run
                    // between two of them would cross the whole field on level ground.
                    let (rows, aside) = if column % 2 == 0 {
                        (-beside..=beside, 0)
                    } else {
                        (-pairs..=pairs - 1, PITCH / 2)
                    };
                    for row in rows {
                        // The same place keeps its block when the field gets longer or wider.
                        let place = ((column << 8) | (row + 128)) as u32;
                        if !draws.happens("place", place, v("share")) {
                            continue;
                        }
                        let draws = if frob_core::planted!(crate::planted::CATALOG, "nc-2897") {
                            Draws::new(seed ^ v("size") as u64, self, position)
                        } else {
                            draws
                        };
                        let half =
                            |name| draws.between(name, place, v("size") * 3 / 10, v("size") / 2);
                        let height = draws.between("height", place, v("height") / 2, v("height"));
                        floor.block(Block {
                            x: floor.x()
                                + column * PITCH
                                + PITCH / 2
                                + draws.around("x", place, JITTER),
                            y: row * PITCH + aside + draws.around("y", place, JITTER),
                            half: [half("length"), half("width")],
                            height,
                            turn: draws.between("turn", place, 0, 90 * ONE),
                            edge,
                        });
                        highest = highest.max(height);
                    }
                }
                floor.level(v("length"));
                (metres(highest), "m")
            }
            Self::Gaps => {
                let (depth, edge) = (v("depth"), v("edge_radius"));
                values.below("edge_radius", depth, "`depth`")?;
                values.below("gap_spread", v("gap"), "`gap`")?;
                let mut widest = 0;
                for i in 0..v("count") as u32 {
                    if i > 0 {
                        floor.level(v("spacing"));
                    }
                    let gap = v("gap") + draws.around("gap", i, v("gap_spread"));
                    floor.step(-depth, edge);
                    floor.level(gap);
                    floor.step(depth, edge);
                    widest = widest.max(gap);
                }
                (metres(widest), "m")
            }
            Self::Patches => {
                let least = v("patch_friction") - v("patch_spread");
                if least < 10_000 {
                    return Err(values.wrong("patch_spread", "`patch_friction` less 0.01 at most"));
                }
                let mut lowest = i64::MAX;
                for i in 0..v("count") as u32 {
                    if i > 0 {
                        floor.level(v("spacing"));
                    }
                    let friction =
                        v("patch_friction") + draws.around("friction", i, v("patch_spread"));
                    floor.patch(v("patch_length"), friction);
                    lowest = lowest.min(friction);
                }
                (1. / metres(lowest), "1/friction")
            }
        })
    }
}

/// The parameters of a segment or of the world, in the order of their names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Values(Vec<(Parameter, i64)>);

impl Values {
    pub fn get(&self, name: &str) -> i64 {
        let value = self.0.iter().find(|(p, _)| p.name == name);
        value.map_or_else(|| unreachable!("parameter {name}"), |v| v.1)
    }

    /// Refuses the value of `name` for what it would have to be.
    fn wrong(&self, name: &'static str, required: impl Into<String>) -> TerrainError {
        let (p, value) = self.0.iter().find(|(p, _)| p.name == name).map_or_else(
            || unreachable!("parameter {name}"),
            |(p, value)| (p, *value),
        );
        TerrainError::new(name, p.quantity.write(value), required)
    }

    fn below(&self, name: &'static str, limit: i64, what: &str) -> Result<()> {
        if self.get(name) < limit {
            return Ok(());
        }
        let limit = LENGTH.write(limit.max(0));
        Err(self.wrong(name, format!("less than {limit}, which is {what}")))
    }

    pub fn write(&self, o: &mut Object<'_>) -> std::result::Result<(), CanonError> {
        for (p, value) in &self.0 {
            o.str(p.name, &p.quantity.write(*value))?;
        }
        Ok(())
    }
}

/// Reads what is stated and takes the defaults for the rest. `place` stands before the name in a message.
pub fn read_values(table: &[Parameter], set: &[(&str, &str)], place: &str) -> Result<Values> {
    let mut values: Vec<_> = table.iter().map(|p| (*p, None)).collect();
    for (name, text) in set {
        let field = format!("{place}{name}");
        let Some((p, value)) = values.iter_mut().find(|(p, _)| p.name == *name) else {
            // Only a segment has a place, and what all worlds have belongs to its course.
            let common = if place.is_empty() { COMMON } else { &[] };
            let mut names: Vec<_> = table.iter().chain(common).map(|p| p.name).collect();
            names.sort_unstable();
            names.dedup();
            return Err(TerrainError::new(
                field,
                "unknown parameter",
                format!("one of {}", names.join(", ")),
            ));
        };
        if value.is_some() {
            return Err(TerrainError::new(field, "stated twice", "one value"));
        }
        *value = Some(p.exact(text, place)?);
    }
    let mut values: Vec<_> = values
        .into_iter()
        .map(|(p, value)| (p, value.unwrap_or(p.default)))
        .collect();
    values.sort_unstable_by_key(|(p, _)| p.name);
    Ok(Values(values))
}

/// A whole number from `low` to `high`, each as likely.
fn evenly(low: i64, high: i64, word: u32) -> i64 {
    let choices = i128::from(high - low) + 1;
    low + ((i128::from(word) * choices) >> 32) as i64
}

/// The random numbers of one segment. No size ever enters the address of a draw: a staircase that gets one millimetre
/// higher keeps its irregularities, and a block that gets smaller stays where it is.
#[derive(Clone, Copy)]
struct Draws(WorldAddr);

impl Draws {
    fn new(seed: u64, family: Family, position: usize) -> Self {
        let mut world = WorldAddr::recorded(seed, position as u32, 0);
        world.namespace = entity_of_name(GENERATOR, family.name());
        Self(world)
    }

    fn word(&self, quantity: &str, index: u32) -> u32 {
        key::by_cell(self.0, SCENE_FIELD, index, quantity).map_or_else(
            |_| unreachable!("a scene field with a name"),
            |a| block(a)[0],
        )
    }

    /// Even over the whole numbers from `low` to `high`.
    fn between(&self, quantity: &str, index: u32, low: i64, high: i64) -> i64 {
        evenly(low, high, self.word(quantity, index))
    }

    fn around(&self, quantity: &str, index: u32, most: i64) -> i64 {
        self.between(quantity, index, -most, most)
    }

    /// With a probability in millionths. What happens at one probability happens at every higher one.
    fn happens(&self, quantity: &str, index: u32, share: i64) -> bool {
        self.between(quantity, index, 0, ONE - 1) < share
    }
}
