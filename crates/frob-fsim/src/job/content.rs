//! What the blocks of a [`Job`](super::Job) contain (`N33c-12`).
//!
//! | Block | Content |
//! |---|---|
//! | `model`, `scene` | canonical JSON of a [`Setup`] |
//! | `initial_states` | for each world its positions, then its velocities |
//! | a control schedule | for each step one value per control input; a zero-step job has one row |
//!
//! States and controls are little-endian `f64`. All worlds of a job share its schedule.

use frob_core::canon::{CanonError, CanonWriter, Object};
use frob_core::json::{self, Json, Limits};

use super::{Block, wire};
use crate::referee::{CatalogRobot, RefereeRefusal, RefereeRefusalKind, RefereeState};

/// The robot of a job and what surrounds it.
#[derive(Debug, Clone, PartialEq)]
pub enum Setup {
    /// A robot of FrankenSim's catalogue in free fall. Its controls are joint efforts.
    Catalog(CatalogRobot),
    /// A robot file, stepped with contact.
    Scene {
        robot: RobotFile,
        ground: Option<Ground>,
        /// Name of a row in `registries/contact_profiles.toml`.
        profile: String,
        /// Drive every joint by a position servo sized from its effort limit. The controls are then
        /// joint positions. For files without actuators only.
        effort_servos: bool,
    },
}

/// The text of a robot file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RobotFile {
    Mjcf(String),
    Urdf {
        text: String,
        /// Attach the root link to the world by a free joint. MJCF states this itself.
        floating_base: bool,
    },
}

/// A horizontal floor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ground {
    pub z_m: f64,
    pub friction: f64,
}

impl Setup {
    /// The `model` and the `scene` block.
    ///
    /// # Errors
    ///
    /// A number of the ground is not finite.
    pub fn blocks(&self) -> Result<[Block; 2], RefereeRefusal> {
        let written = match self {
            Self::Catalog(robot) => [
                object(|o| o.str("catalog", robot.as_str())),
                object(|_| Ok(())),
            ],
            Self::Scene {
                robot,
                ground,
                profile,
                effort_servos,
            } => [
                object(|o| match robot {
                    RobotFile::Mjcf(text) => o.str("mjcf", text),
                    RobotFile::Urdf {
                        text,
                        floating_base,
                    } => {
                        o.bool("floating_base", *floating_base)?;
                        o.str("urdf", text)
                    }
                }),
                object(|o| {
                    o.bool("effort_servos", *effort_servos)?;
                    if let Some(ground) = ground {
                        o.object("ground", |g| {
                            g.f64_shortest("friction", ground.friction)?;
                            g.f64_shortest("z_m", ground.z_m)
                        })?;
                    }
                    o.str("profile", profile)
                }),
            ],
        };
        let [model, scene] = written;
        Ok([
            model.map_err(|e| bad("model", e))?,
            scene.map_err(|e| bad("scene", e))?,
        ])
    }

    /// Read the two blocks. They are accepted only as [`Self::blocks`] writes them, so an unknown
    /// member or another spelling is refused.
    ///
    /// # Errors
    ///
    /// The blocks are not a setup.
    pub fn from_blocks(model: &Block, scene: &Block) -> Result<Self, RefereeRefusal> {
        let limits = Limits {
            max_bytes: wire::MAX_FRAME_BYTES as usize,
            max_string: wire::MAX_FRAME_BYTES as usize,
            ..Limits::default()
        };
        let read = |field, block| json::admit(block, &limits).map_err(|e| bad(field, e));
        let model_json = read("model", model)?;
        let scene_json = read("scene", scene)?;
        let (m, s) = (model_json.value(), scene_json.value());

        let text = |name| m.get(name).and_then(|n| n.value.as_str());
        let setup = if let Some(robot) = text("catalog") {
            Self::Catalog(
                [CatalogRobot::G1]
                    .into_iter()
                    .find(|r| r.as_str() == robot)
                    .ok_or_else(|| {
                        RefereeRefusal::new(
                            RefereeRefusalKind::UnknownName {
                                what: "catalog robot",
                            },
                            format!("the catalog has no robot `{robot}`"),
                        )
                    })?,
            )
        } else {
            let robot = match (text("mjcf"), text("urdf")) {
                (Some(text), None) => RobotFile::Mjcf(text.to_owned()),
                (None, Some(text)) => RobotFile::Urdf {
                    text: text.to_owned(),
                    floating_base: flag("model", m, "floating_base")?,
                },
                _ => return Err(bad("model", "names neither one robot nor one robot file")),
            };
            Self::Scene {
                robot,
                ground: match s.get("ground") {
                    Some(ground) => Some(Ground {
                        z_m: float(&ground.value, "z_m")?,
                        friction: float(&ground.value, "friction")?,
                    }),
                    None => None,
                },
                profile: s
                    .get("profile")
                    .and_then(|n| n.value.as_str())
                    .ok_or_else(|| bad("scene", "names no contact profile"))?
                    .to_owned(),
                effort_servos: flag("scene", s, "effort_servos")?,
            }
        };

        let [model_again, scene_again] = setup.blocks()?;
        for (field, written, again) in
            [("model", model, model_again), ("scene", scene, scene_again)]
        {
            if *written != again {
                let at = written.iter().zip(again.iter()).take_while(|(a, b)| a == b);
                return Err(bad(
                    field,
                    format!("not the canonical form (byte {})", at.count()),
                ));
            }
        }
        Ok(setup)
    }
}

/// Numbers as a block.
#[must_use]
pub fn numbers<'a>(values: impl IntoIterator<Item = &'a f64>) -> Block {
    let mut bytes = Vec::new();
    write_numbers(&mut bytes, values);
    Block(bytes)
}

pub(crate) fn write_numbers<'a>(to: &mut Vec<u8>, values: impl IntoIterator<Item = &'a f64>) {
    for x in values {
        to.extend_from_slice(&x.to_le_bytes());
    }
}

/// The states of the worlds of a job as its `initial_states` block.
#[must_use]
pub fn states(worlds: &[RefereeState]) -> Block {
    numbers(worlds.iter().flat_map(|s| s.q.iter().chain(&s.v)))
}

#[cfg(feature = "referee")]
pub(crate) fn read_numbers(field: &'static str, block: &Block) -> Result<Vec<f64>, RefereeRefusal> {
    let (values, rest) = block.as_chunks::<8>();
    if !rest.is_empty() {
        return Err(bad(
            field,
            format!("{} bytes are not a whole number of f64", block.len()),
        ));
    }
    Ok(values
        .iter()
        .map(|&bytes| f64::from_le_bytes(bytes))
        .collect())
}

pub(crate) fn bad(field: &'static str, why: impl std::fmt::Display) -> RefereeRefusal {
    RefereeRefusal::new(
        RefereeRefusalKind::InvalidParameter { field },
        format!("`{field}` of the job: {why}"),
    )
}

fn object(
    members: impl FnOnce(&mut Object<'_>) -> Result<(), CanonError>,
) -> Result<Block, CanonError> {
    let mut writer = CanonWriter::new();
    writer.value()?.object(members)?;
    Ok(Block(writer.finish()?.as_bytes().to_vec()))
}

fn flag(block: &'static str, from: &Json<'_>, name: &str) -> Result<bool, RefereeRefusal> {
    from.get(name)
        .and_then(|n| n.value.as_bool())
        .ok_or_else(|| bad(block, format!("`{name}` is not true or false")))
}

fn float(from: &Json<'_>, name: &str) -> Result<f64, RefereeRefusal> {
    let node = from
        .get(name)
        .ok_or_else(|| bad("scene", format!("the ground has no `{name}`")))?;
    let (_, value) = node.value.as_f64_lexeme().map_err(|e| bad("scene", e))?;
    Ok(value)
}
