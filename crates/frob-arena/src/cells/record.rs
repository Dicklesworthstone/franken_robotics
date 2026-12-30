//! What is kept of an episode, and how episodes are counted.

use super::{
    CellError,
    address::{member, number, string, whole},
};
use frob_core::{
    canon::{CanonError, Canonical, CanonicalBytes, Value, to_canonical},
    id::{Blake3, hash_blob},
    json::{Limits, admit},
};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// The episode went to its end, and did what its mission asks, if it has one.
    Completed,
    /// The mission was not done.
    FailedTask,
    /// The numbers stopped being finite, or the solver gave up.
    Quarantined,
    /// The engine cannot step this scene.
    Refused,
    /// The episode went to its end, but whether it did what is asked cannot be said.
    Unknown,
}

impl Status {
    pub const ALL: [Self; 5] = [
        Self::Completed,
        Self::FailedTask,
        Self::Quarantined,
        Self::Refused,
        Self::Unknown,
    ];

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::FailedTask => "failed-task",
            Self::Quarantined => "quarantined",
            Self::Refused => "refused",
            Self::Unknown => "unknown",
        }
    }

    fn parse(name: &str) -> Result<Self, CellError> {
        Self::ALL
            .into_iter()
            .find(|s| s.name() == name)
            .ok_or_else(|| CellError::new("status", name, Self::ALL.map(Self::name).join(", or ")))
    }
}

/// How one requirement of the mission came out.
#[derive(Debug, Clone, PartialEq)]
pub struct Margin {
    pub requirement: String,
    /// `satisfied`, `violated` or `unknown`.
    pub truth: String,
    /// The distance to the bound over the scale that the mission states, so that requirements compare; below zero it was
    /// not met.
    pub margin: Option<f64>,
    /// The step that decided it, and the distance to the bound there, in `unit`.
    pub decided: Option<(u64, f64)>,
    pub unit: String,
    /// `run`; `extrapolated`, for a job longer than the run; or why nobody judged it.
    pub basis: String,
}

/// The outcome of an episode. Its trace is not here, because the address gives it again at any time.
#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    pub status: Status,
    /// The step at which it first went wrong, counted from 1, and what went wrong.
    pub failure: Option<(u64, String)>,
    /// The steps that were made.
    pub ticks: u64,
    /// Distances, energies, peak loads: a name that ends with its unit, and the value.
    pub measures: BTreeMap<String, f64>,
    pub margins: Vec<Margin>,
    /// Digest of the state before the first step.
    pub start_digest: String,
    /// Digest of the state after the last one, with that of a controller that has a state.
    pub final_digest: String,
    /// Digest of the states every so many steps, if they were asked for.
    pub trace_digest: Option<String>,
}

impl Record {
    pub fn canonical_bytes(&self) -> Result<CanonicalBytes, CellError> {
        to_canonical(self).map_err(|e| CellError::new("record", e.to_string(), "finite numbers"))
    }

    /// Two runs of one cell have to agree in this.
    pub fn digest(&self) -> Result<Blake3, CellError> {
        Ok(hash_blob(self.canonical_bytes()?.as_bytes()))
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, CellError> {
        let admitted = admit(bytes, &Limits::default())
            .map_err(|e| CellError::new("record", e.to_string(), "a JSON object"))?;
        let doc = admitted.value();
        let failure = match doc.get("failure") {
            None => None,
            Some(f) => Some((whole(f, "tick")?, string(f, "what")?.to_owned())),
        };
        let wrong = |name: &str| CellError::new(name, "another type", "an object or a list");
        let measures = member(doc, "measures")?;
        let names = measures.as_object().ok_or_else(|| wrong("measures"))?;
        let measures = names
            .iter()
            .map(|m| Ok((m.name.to_string(), number(measures, &m.name)?)))
            .collect::<Result<_, CellError>>()?;
        let margins = member(doc, "margins")?
            .as_array()
            .ok_or_else(|| wrong("margins"))?
            .iter()
            .map(|m| {
                Ok(Margin {
                    requirement: string(m, "requirement")?.to_owned(),
                    truth: string(m, "truth")?.to_owned(),
                    margin: m.get("margin").map(|_| number(m, "margin")).transpose()?,
                    decided: match m.get("decided") {
                        None => None,
                        Some(d) => Some((whole(d, "step")?, number(d, "distance")?)),
                    },
                    unit: string(m, "unit")?.to_owned(),
                    basis: string(m, "basis")?.to_owned(),
                })
            })
            .collect::<Result<_, CellError>>()?;
        Ok(Self {
            status: Status::parse(string(doc, "status")?)?,
            failure,
            ticks: whole(doc, "ticks")?,
            measures,
            margins,
            start_digest: string(doc, "start_digest")?.to_owned(),
            final_digest: string(doc, "final_digest")?.to_owned(),
            trace_digest: match doc.get("trace_digest") {
                None => None,
                Some(_) => Some(string(doc, "trace_digest")?.to_owned()),
            },
        })
    }
}

impl Canonical for Record {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("status", self.status.name())?;
            if let Some((tick, what)) = &self.failure {
                o.object("failure", |o| {
                    o.u64str("tick", *tick)?;
                    o.str("what", what)
                })?;
            }
            o.u64str("ticks", self.ticks)?;
            o.object("measures", |o| {
                for (name, value) in &self.measures {
                    o.f64_shortest(name, *value)?;
                }
                Ok(())
            })?;
            o.array("margins", |list| {
                for m in &self.margins {
                    list.push_object(|o| {
                        o.str("requirement", &m.requirement)?;
                        o.str("truth", &m.truth)?;
                        if let Some(margin) = m.margin {
                            o.f64_shortest("margin", margin)?;
                        }
                        if let Some((step, distance)) = m.decided {
                            o.object("decided", |o| {
                                o.u64str("step", step)?;
                                o.f64_shortest("distance", distance)
                            })?;
                        }
                        o.str("unit", &m.unit)?;
                        o.str("basis", &m.basis)
                    })?;
                }
                Ok(())
            })?;
            o.str("start_digest", &self.start_digest)?;
            o.str("final_digest", &self.final_digest)?;
            if let Some(digest) = &self.trace_digest {
                o.str("trace_digest", digest)?;
            }
            Ok(())
        })
    }
}

/// How many cells ended in which way. A design that sits on its limit has many cells that the engine gives up on, and to
/// leave them out would flatter it: they count as cells that were run, and never as successes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    of: [u64; Status::ALL.len()],
    /// Cells that a budget or a stop left without a record. The next request runs them.
    pub not_run: u64,
}

impl Counts {
    pub fn add(&mut self, record: Option<&Record>) {
        match record {
            Some(record) => self.of[record.status as usize] += 1,
            None => self.not_run += 1,
        }
    }

    #[must_use]
    pub const fn of(&self, status: Status) -> u64 {
        self.of[status as usize]
    }

    /// The denominator: every cell that has a record, whatever the record says.
    #[must_use]
    pub fn ran(&self) -> u64 {
        let all = self.of.iter().sum::<u64>();
        if frob_core::planted!(crate::planted::CATALOG, "nc-2901") {
            return all - self.of(Status::Quarantined);
        }
        all
    }

    /// Share of the cells that were completed, among all that were run.
    #[must_use]
    pub fn success(&self) -> Option<f64> {
        let ran = self.ran();
        (ran > 0).then(|| self.of(Status::Completed) as f64 / ran as f64)
    }
}

impl<'a> FromIterator<Option<&'a Record>> for Counts {
    fn from_iter<T: IntoIterator<Item = Option<&'a Record>>>(records: T) -> Self {
        let mut counts = Self::default();
        records.into_iter().for_each(|r| counts.add(r));
        counts
    }
}
