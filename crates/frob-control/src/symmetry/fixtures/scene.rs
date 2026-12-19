//! Read-only control contexts for the embedded D₂ fixtures. The body
//! geometry can remain fixed when calibration, payload or scene changes.

use super::{Error, design, leg_design};
use crate::symmetry::event::Landing;
use crate::symmetry::use_group::{Conditions, Gravity, Instant, Twist, UseGroup};
use frob_algebra::group::context::{Anchor, Channel, Direction, Placement, Support};
use frob_core::id::hash_blob;
use frob_core::proof::CanonicalEncoder;
use frob_core::qty::Ratio;
use frob_sense::symmetry::guard::{Current, Observed};

const PAYLOAD: &[u8] = include_bytes!("../../../../../fixtures/symmetry/quad-payload-left.fbot");
const LIDAR: &[u8] = include_bytes!("../../../../../fixtures/symmetry/quad-front-lidar.fbot");
const STAND: &[u8] = include_bytes!("../../../../../fixtures/symmetry/stand.ftask");
const TILTED: &[u8] = include_bytes!("../../../../../fixtures/symmetry/stand-tilt-10deg.ftask");
const SLOPE: &[u8] = include_bytes!("../../../../../fixtures/symmetry/tilt-10deg.fscene");
const STRIP: &[u8] = include_bytes!("../../../../../fixtures/symmetry/strip-left.fscene");

/// Named SI commands and optional measured conditions. Passing both
/// components by name avoids an implicit convention for twists.
#[derive(Debug, Default)]
pub struct Scene<'a> {
    pub name: Option<&'a str>,
    pub mode: Option<&'a str>,
    pub gravity: Option<&'a str>,
    pub slope: Option<&'a str>,
    pub twist_linear: Option<&'a str>,
    pub twist_angular: Option<&'a str>,
}

fn micros(raw: &str) -> Result<i64, Error> {
    let bad = Error::Invalid("expected decimal SI values on the micro-unit grid");
    let magnitude = raw.strip_prefix(['-', '+']).unwrap_or(raw);
    let (whole, part) = magnitude.split_once('.').unwrap_or((magnitude, ""));
    if whole.is_empty()
        || !whole
            .bytes()
            .chain(part.bytes())
            .all(|b| b.is_ascii_digit())
        || part.len() > 6
        || (part.is_empty() && magnitude.contains('.'))
    {
        return Err(bad);
    }
    let val = format!("{whole}{part:0<6}")
        .parse::<i64>()
        .map_err(|_| bad)?;
    Ok(if raw.starts_with('-') { -val } else { val })
}

fn components(input: &str) -> Result<[i64; 3], Error> {
    let mut fields = input.split_ascii_whitespace();
    let mut values = [0; 3];
    for v in &mut values {
        *v = micros(
            fields
                .next()
                .ok_or(Error::Invalid("missing vector component"))?,
        )?;
    }
    if fields.next().is_some() {
        return Err(Error::Invalid("unexpected vector component"));
    }
    Ok(values)
}

fn support(input: &str) -> Result<Vec<Support>, Error> {
    let mut mode = vec![
        Support {
            loaded: false,
            slipping: false,
            phase: 0
        };
        4
    ];
    if input == "flight" {
        return Ok(mode);
    }
    if input.trim().is_empty() {
        return Err(Error::Invalid("empty stance"));
    }
    for foot in input.split_ascii_whitespace() {
        let index = ["FL", "FR", "RL", "RR"]
            .iter()
            .position(|&f| f == foot)
            .ok_or(Error::Invalid("unknown stance role"))?;
        if mode[index].loaded {
            return Err(Error::Invalid("repeated stance role"));
        }
        mode[index].loaded = true;
    }
    Ok(mode)
}

fn slope(degrees: f64) -> Result<Gravity, Error> {
    if !(-90.0..=90.0).contains(&degrees) {
        return Err(Error::Invalid("side slope outside [-90,90] degrees"));
    }
    let (s, c) = degrees.to_radians().sin_cos();
    Ok(Gravity::measured([0., -s, -c].map(Ratio::new)))
}

impl Scene<'_> {
    /// Return the actual sequence of stabilizers, including every
    /// removed element and the witness computed by the controller guard.
    pub fn inspect(&self, name: &str, task: &str) -> Result<UseGroup, Error> {
        let base = leg_design("quad-sym")?;
        let mut observation = base.key().clone();
        match name {
            "quad-sym" => {}
            "quad-odd-soles" => {
                observation.soles = Some(Landing::load(name, "drop-landing")?.sole_ids().to_vec());
            }
            "quad-payload-left" | "quad-front-lidar" => {
                let bytes = if name == "quad-front-lidar" {
                    LIDAR
                } else {
                    PAYLOAD
                };
                let doc = design::document(bytes, "frob.design/1", name)?;
                let root = doc.root();
                if root.get("inherits").and_then(|x| x.as_str()) != Some("quad-sym") {
                    return Err(Error::Invalid("unknown base chassis"));
                }
                let at = Anchor::Grid(
                    root.get("at_um")
                        .and_then(|x| design::numbers(x))
                        .ok_or(Error::Invalid("missing fixture placement"))?,
                );
                let mut item = Placement {
                    at,
                    facing: None,
                    card: hash_blob(bytes),
                };
                if name == "quad-front-lidar" {
                    if root.get("facing").and_then(|v| design::numbers::<3>(v)) != Some([1, 0, 0])
                        || root
                            .get("field_of_view_deg")
                            .and_then(|v| v.as_int53().ok())
                            != Some(110)
                    {
                        return Err(Error::Invalid("unregistered lidar mount"));
                    }
                    item.facing = Some(Direction { axis: 0, sign: 1 });
                    observation.sensors.push(Channel::Reading(0));
                    observation.calibration = Some(vec![item]);
                } else {
                    if !root
                        .get("payload_g")
                        .and_then(|v| v.as_int53().ok())
                        .is_some_and(|g| g > 0)
                    {
                        return Err(Error::Invalid("expected positive payload"));
                    }
                    observation.payload = Some(vec![item]);
                }
            }
            _ => return Err(Error::Invalid("unknown quadruped fixture")),
        }
        let task_bytes = match task {
            "stand" => STAND,
            "stand-tilt-10deg" => TILTED,
            "slippery-strip" => design::STRIP_TASK,
            _ => return Err(Error::Invalid("unknown static task")),
        };
        let doc = design::document(task_bytes, "frob.task/1", task)?;
        let root = doc.root();
        let default_scene = root
            .get("scene")
            .and_then(|v| v.as_str())
            .ok_or(Error::Invalid("fixture has no scene"))?;
        let scene = self.name.unwrap_or(default_scene);
        let mut family = CanonicalEncoder::new();
        family.str("frob.static-scene/1");
        family.blake3(hash_blob(task_bytes));
        let mut patch = Vec::new();
        let mut gravity = Gravity::Exact([0, 0, -1]);
        match scene {
            "level" => family.str("level"),
            "tilt-10deg" => {
                let d = design::document(SLOPE, "frob.scene/1", scene)?;
                let deg = d
                    .root()
                    .get("cross_slope_deg")
                    .and_then(|v| v.as_int53().ok())
                    .ok_or(Error::Invalid("unregistered tilt"))?;
                gravity = slope(deg as f64)?;
                family.blake3(hash_blob(SLOPE));
            }
            "strip-left" | "slippery-strip" => {
                let bytes = if scene == "strip-left" {
                    STRIP
                } else {
                    design::SCENE
                };
                let d = design::document(bytes, "frob.scene/1", scene)?;
                let root = d.root();
                let position = if scene == "strip-left" {
                    root.get("material_um").and_then(|x| design::numbers(x))
                } else {
                    root.get("normal").and_then(|x| design::numbers(x))
                }
                .ok_or(Error::Invalid("strip has no directed placement"))?;
                patch.push(Placement {
                    at: Anchor::Grid(position),
                    facing: None,
                    card: hash_blob(bytes),
                });
                family.blake3(hash_blob(bytes));
            }
            _ => return Err(Error::Invalid("unknown static scene")),
        }
        match (self.gravity, self.slope) {
            (None, None) => {}
            (Some(_), Some(_)) => return Err(Error::Invalid("supply only gravity or slope")),
            _ if scene == "tilt-10deg" => {
                return Err(Error::Invalid("cannot override the tilted scene gravity"));
            }
            (Some(direction), None) => gravity = Gravity::Exact(components(direction)?),
            (None, Some(raw)) => gravity = slope(micros(raw)? as f64 * 1e-6)?,
        }
        let mode = self
            .mode
            .or_else(|| root.get("mode").and_then(|x| x.as_str()))
            .unwrap_or("FL FR RL RR");
        let current = Instant {
            conditions: Conditions {
                gravity,
                patch,
                twist: Twist {
                    linear: components(self.twist_linear.unwrap_or("0 0 0"))?,
                    angular: components(self.twist_angular.unwrap_or("0 0 0"))?,
                },
            },
            mode: support(mode)?,
        };
        let group = base.mechanical().clone().observe(observation)?;
        let observed = Observed::new(group, family.finish_digest());
        let read = Current {
            observation: observed.group().key(),
            family: observed.family(),
        };
        UseGroup::compute(&observed, read, &current)
    }
}
