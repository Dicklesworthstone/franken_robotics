//! Missions to start from.

use super::{Result, TaskSpec, refuse};
use crate::signal::nearest;
use frob_core::canon::{CanonError, Canonical, Value as CanonValue, to_canonical};
use frob_core::json::{Json, Limits, admit};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Template {
    pub name: &'static str,
    pub what: &'static str,
    /// Without the header, which is the same for all.
    body: &'static str,
}

pub const TEMPLATES: [Template; 6] = [
    Template {
        name: "cross-lip",
        what: "drive or walk over a lip and stay upright",
        body: r#""clock_num_hz": 50, "horizon_ticks": 500,
"requirements": [
  {"name": "over", "channel": "goal.distance", "operator": "eventually", "comparator": "<=", "threshold": "0m", "scale": "100mm"},
  {"name": "upright", "channel": "body.tilt", "comparator": "<=", "threshold": "30deg", "scale": "10deg"}],
"world": {"family": "lip", "lip": "14mm", "friction": "0.8"}"#,
    },
    Template {
        name: "follow-path",
        what: "follow a path at a speed and stay near it",
        body: r#""clock_num_hz": 50, "horizon_ticks": 1500,
"requirements": [
  {"name": "arrived", "channel": "goal.distance", "operator": "eventually", "comparator": "<=", "threshold": "50mm", "scale": "100mm"},
  {"name": "near", "channel": "way.error", "comparator": "<=", "threshold": "100mm", "scale": "50mm"},
  {"name": "upright", "channel": "body.tilt", "comparator": "<=", "threshold": "30deg", "scale": "10deg"}],
"world": {"family": "flat", "length": "3m", "width": "4m", "friction": "0.8", "speed": "0.5m/s",
  "path": [["0m", "0m"], ["1.5m", "0m"], ["3m", "0.75m"]]}"#,
    },
    Template {
        name: "climb-stairs",
        what: "climb a flight of stairs",
        body: r#""clock_num_hz": 50, "horizon_ticks": 3000,
"requirements": [
  {"name": "on_top", "channel": "goal.distance", "operator": "eventually", "comparator": "<=", "threshold": "0m", "scale": "100mm"},
  {"name": "upright", "channel": "body.tilt", "comparator": "<=", "threshold": "45deg", "scale": "10deg"}],
"world": {"family": "stairs", "rise": "170mm", "going": "280mm", "count": "5", "friction": "0.8"}"#,
    },
    Template {
        name: "carry-payload",
        what: "carry a payload over a level floor without tilting it",
        body: r#""clock_num_hz": 50, "horizon_ticks": 1500,
"requirements": [
  {"name": "delivered", "channel": "goal.distance", "operator": "eventually", "comparator": "<=", "threshold": "0m", "scale": "100mm"},
  {"name": "level", "channel": "body.tilt", "comparator": "<=", "threshold": "5deg", "scale": "5deg"}],
"world": {"family": "flat", "length": "3m", "friction": "0.8", "payload": "2kg"}"#,
    },
    Template {
        name: "stand-on-slope",
        what: "stand still on a slope",
        body: r#""clock_num_hz": 50, "horizon_ticks": 500, "ends": "horizon",
"requirements": [
  {"name": "still", "channel": "body.moved", "comparator": "<=", "threshold": "20mm", "scale": "20mm"},
  {"name": "upright", "channel": "body.tilt", "comparator": "<=", "threshold": "30deg", "scale": "10deg"}],
"world": {"family": "slope", "slope": "10deg", "friction": "0.8", "start": {"segment": 1}}"#,
    },
    Template {
        name: "return-with-charge",
        what: "go out, come back, and have a fifth of the battery left after the whole job",
        body: r#""clock_num_hz": 50, "horizon_ticks": 3000,
"requirements": [
  {"name": "home", "channel": "goal.distance", "operator": "eventually", "comparator": "<=", "threshold": "100mm", "scale": "100mm"},
  {"name": "charge", "channel": "battery.charge", "comparator": ">=", "threshold": "20%", "scale": "10%"}],
"world": {"family": "flat", "length": "3m", "friction": "0.8", "speed": "0.5m/s", "distance": "1km", "duration": "1h",
  "path": [["0m", "0m"], ["3m", "0m"], ["0m", "0m"]]}"#,
    },
];

/// Finds a template by its name.
///
/// # Errors
/// An unknown name; the nearest one is named.
pub fn find(name: &str) -> Result<&'static Template> {
    match TEMPLATES.iter().find(|t| t.name == name) {
        Some(t) => Ok(t),
        None => {
            let names = TEMPLATES.iter().map(|t| t.name);
            let near = nearest(name, names).unwrap_or_default();
            refuse("template", name, format!("a template, such as {near}"))
        }
    }
}

/// A document with other values in its `world`.
struct With<'a> {
    document: &'a Json<'a>,
    set: &'a [(&'a str, &'a str)],
}

impl Canonical for With<'_> {
    fn write(&self, v: CanonValue<'_>) -> std::result::Result<(), CanonError> {
        v.object(|o| {
            for m in self.document.as_object().unwrap_or_default() {
                if m.name != "world" {
                    o.member_term(&m.name, &m.value.value)?;
                    continue;
                }
                o.object("world", |w| {
                    for m in m.value.value.as_object().unwrap_or_default() {
                        if !self.set.iter().any(|(name, _)| *name == m.name) {
                            w.member_term(&m.name, &m.value.value)?;
                        }
                    }
                    for (name, text) in self.set {
                        w.str(name, text)?;
                    }
                    Ok(())
                })?;
            }
            Ok(())
        })
    }
}

impl Template {
    /// The mission, with other values in its `world`: `("lip", "20mm")`.
    ///
    /// # Errors
    /// As [`TaskSpec::read`]; and a value that is set twice, or one that is no number.
    pub fn with(&self, set: &[(&str, &str)]) -> Result<TaskSpec> {
        for (i, (name, _)) in set.iter().enumerate() {
            let field = format!("world.{name}");
            if set[..i].iter().any(|(other, _)| other == name) {
                return refuse(&field, "set twice", "one value");
            }
            if ["family", "segments", "start", "path", "push"].contains(name) {
                return refuse(&field, "set", "a number; edit the file to change this");
            }
        }
        let text = format!(
            r#"{{"schema": "{}", "execution_authorized": false, "hardware_safety_signoff": false,
"sim_to_real_certified": false, "name": "{}", {}}}"#,
            super::FTASK_SCHEMA,
            self.name,
            self.body
        );
        let document = match admit(text.as_bytes(), &Limits::default()) {
            Ok(document) => document,
            Err(e) => return refuse("template", e, "a JSON document"),
        };
        let with = With {
            document: document.value(),
            set,
        };
        match to_canonical(&with) {
            Ok(bytes) => TaskSpec::read(bytes.as_bytes()),
            Err(e) => refuse("template", e, "values that can be written"),
        }
    }
}
