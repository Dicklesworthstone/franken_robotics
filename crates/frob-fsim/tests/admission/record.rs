//! What a gate's test prints for the recorder: one line `<gate> <canonical JSON>` with the `measured` and
//! `facts_reread` fields of `cargo run -p frob-conformance --example admission -- record --input`.

use frob_core::canon::{self, CanonError, Canonical, Value};
use fs_rand::{Stream, StreamKey};

pub struct Report {
    /// The gate id in lower case, such as `int-fsim-02`.
    pub gate: &'static str,
    pub measured: Vec<Threshold>,
    pub facts: Vec<Fact>,
}

pub struct Threshold {
    pub name: &'static str,
    pub value: Number,
    pub relation: &'static str,
    pub threshold: Number,
    pub unit: &'static str,
}

impl Threshold {
    pub fn at_most(name: &'static str, value: f64, threshold: f64, unit: &'static str) -> Self {
        Self {
            name,
            value: Number::Real(value),
            relation: "<=",
            threshold: Number::Real(threshold),
            unit,
        }
    }

    pub fn count(
        name: &'static str,
        value: usize,
        relation: &'static str,
        threshold: i64,
        unit: &'static str,
    ) -> Self {
        Self {
            name,
            value: Number::Whole(i64::try_from(value).expect("a count")),
            relation,
            threshold: Number::Whole(threshold),
            unit,
        }
    }
}

#[derive(Clone, Copy)]
pub enum Number {
    Whole(i64),
    Real(f64),
}

/// Something read again at the pin, with the place in FrankenSim that shows it.
pub struct Fact {
    pub fact: &'static str,
    pub path: String,
    pub value: String,
}

/// A FrankenSim source file, included at compile time.
pub struct Source {
    pub path: &'static str,
    pub text: &'static str,
}

impl Source {
    /// `path:line` of the first line that starts with `start`, ignoring indentation.
    ///
    /// Panics when there is none: a fact whose place has moved must be read again by a person.
    pub fn at(&self, start: &str) -> String {
        let line = self
            .text
            .lines()
            .position(|line| line.trim_start().starts_with(start))
            .unwrap_or_else(|| panic!("no line starts with `{start}` in {}", self.path));
        format!("{}:{}", self.path, line + 1)
    }
}

/// `FROB_TEST_SEED`, or 0.
pub fn seed() -> u64 {
    std::env::var("FROB_TEST_SEED").map_or(0, |text| {
        text.parse()
            .expect("FROB_TEST_SEED is an unsigned decimal number")
    })
}

/// The random numbers of one case, so that any case can be repeated alone.
pub struct Draw(Stream);

impl Draw {
    pub fn new(fixture: u32, case: u32) -> Self {
        Self(
            StreamKey {
                seed: seed(),
                kernel: fixture,
                tile: case,
            }
            .stream(),
        )
    }

    /// Uniform in `[-bound, bound)`.
    pub fn within(&mut self, bound: f64) -> f64 {
        self.between(-bound, bound)
    }

    pub fn between(&mut self, low: f64, high: f64) -> f64 {
        low + (high - low) * self.0.next_f64()
    }

    /// A random direction with a length uniform in `[0, longest)`.
    pub fn in_ball(&mut self, longest: f64) -> [f64; 3] {
        let direction: [f64; 3] = std::array::from_fn(|_| self.0.next_normal());
        let length = self.between(0.0, longest);
        let norm = direction.iter().map(|x| x * x).sum::<f64>().sqrt();
        direction.map(|x| x * length / norm)
    }
}

/// The largest error over many cases, and the case that gave it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Worst {
    pub error: f64,
    pub case: u32,
}

impl Worst {
    /// An error that is not a number counts as the largest.
    pub fn over(cases: u32, error: impl Fn(u32) -> f64) -> Self {
        let mut worst = Self {
            error: 0.0,
            case: 0,
        };
        for case in 0..cases {
            let error = error(case);
            if error > worst.error || error.is_nan() {
                worst = Self { error, case };
            }
            if error.is_nan() {
                break;
            }
        }
        worst
    }
}

impl Report {
    pub fn print(&self) {
        let json = canon::to_canonical(self).expect("the report has only finite numbers");
        println!("{} {}", self.gate, json.as_str());
    }
}

impl Canonical for Number {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        match *self {
            Self::Whole(n) => w.int53(n),
            Self::Real(x) => w.f64_shortest(x),
        }
    }
}

impl Canonical for Threshold {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("name", self.name)?;
            o.str("relation", self.relation)?;
            o.member_term("threshold", &self.threshold)?;
            o.str("unit", self.unit)?;
            o.member_term("value", &self.value)
        })
    }
}

impl Canonical for Fact {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("fact", self.fact)?;
            o.str("path", &self.path)?;
            o.str("value", &self.value)
        })
    }
}

impl Canonical for Report {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.array("facts_reread", |a| {
                self.facts.iter().try_for_each(|f| a.push_term(f))
            })?;
            o.array("measured", |a| {
                self.measured.iter().try_for_each(|m| a.push_term(m))
            })
        })
    }
}
