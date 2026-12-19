//! Embedded fixture controllers. A fixture specifier is a catalogue name,
//! never an arbitrary filename. Every admitted setting contributes to the
//! canonical controller identity, including how random bits are shared.

pub(super) mod design;
mod latch;
mod scene;
pub use scene::Scene;

use super::Error;
use super::equivariance::{EquivarianceMode, StreamAddress};
use super::use_group::ControllerId;
pub use design::{latch_mirror, leg_design};
use frob_core::canon::{CanonError, Canonical, Value, to_canonical};
use frob_core::id::{Blake3, ModelId};
use frob_core::proof::CanonicalEncoder;
use frob_core::refusal::{Refusal, RefusalCode, Repair, RetryPolicy};
use frob_core::registry::toml::{Table, parse};
use frob_core::streams::ACTION_SAMPLING;
pub use latch::{LatchEvent, SearchReport, tied_search};

const SCHEMA: &str = "frob.controller.fixture/1";

const BUILTINS: [(&str, &[u8]); 4] = [
    (
        "latch-tied",
        include_bytes!("../../../../fixtures/controllers/latch-tied.toml"),
    ),
    (
        "latch-in-law",
        include_bytes!("../../../../fixtures/controllers/latch-in-law.toml"),
    ),
    (
        "patch-terrain",
        include_bytes!("../../../../fixtures/controllers/patch-terrain.toml"),
    ),
    (
        "patch-mech-tied",
        include_bytes!("../../../../fixtures/controllers/patch-mech-tied.toml"),
    ),
];

#[derive(Debug, Clone, PartialEq, Eq)]
enum Law {
    Tied(bool),
    Latch,
    Stance { terrain: bool },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Recipe {
    law: Law,
    mode: EquivarianceMode,
}

impl Recipe {
    fn kind(&self) -> &'static str {
        match self.law {
            Law::Tied(_) => "latch-pathwise",
            Law::Latch => "latch-in-law",
            Law::Stance { .. } => "stance-equivariant",
        }
    }
}

impl Canonical for Recipe {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.member("schema", |x| {
                x.str(SCHEMA);
                Ok(())
            })?;
            o.member("kind", |x| {
                x.str(self.kind());
                Ok(())
            })?;
            o.member_term("equivariance", &self.mode)?;
            match self.law {
                Law::Tied(c) => o.member("c", |x| x.int53(i64::from(c))),
                Law::Latch => Ok(()),
                Law::Stance { terrain } => o.member("terrain", |x| {
                    x.bool(terrain);
                    Ok(())
                }),
            }
        })
    }
}

/// Exact field counts below are intentional. A spelling error, extra
/// parameter, axis sign table or unaudited stream must not be ignored.
fn recipe(table: &Table) -> Option<Recipe> {
    if table.get("schema")?.as_str()? != SCHEMA {
        return None;
    }
    let (law, mode) = match table.get("kind")?.as_str()? {
        "latch-pathwise" if table.len() == 3 => {
            let closed = match table.get("c")?.as_int()? {
                0 => false,
                1 => true,
                _ => return None,
            };
            (Law::Tied(closed), EquivarianceMode::Pathwise)
        }
        "stance-equivariant" if table.len() == 3 => (
            Law::Stance {
                terrain: table.get("terrain")?.as_bool()?,
            },
            EquivarianceMode::Pathwise,
        ),
        "latch-in-law" if table.len() == 4 => {
            let draw = table.get("draw")?.as_table()?;
            if draw.len() != 4 || draw.get("stream")?.as_str()? != "action-sampling" {
                return None;
            }
            let draw = StreamAddress {
                stream: ACTION_SAMPLING,
                entity: draw.get("entity")?.as_int()?.try_into().ok()?,
                decision: draw.get("decision")?.as_int()?.try_into().ok()?,
                component: draw.get("component")?.as_int()?.try_into().ok()?,
            };
            if draw.entity != 0 {
                return None;
            }
            let shared_by = table
                .get("shared_by")?
                .as_array()?
                .iter()
                .map(|item| {
                    item.value
                        .as_array()?
                        .iter()
                        .map(|s| s.value.as_str().map(str::to_owned))
                        .collect::<Option<Vec<_>>>()
                })
                .collect::<Option<Vec<_>>>()?;
            if shared_by != [["latch_L", "latch_R"]] {
                return None;
            }
            (Law::Latch, EquivarianceMode::InLaw { draw, shared_by })
        }
        _ => return None,
    };
    Some(Recipe { law, mode })
}

fn invalid(name: &str) -> Error {
    Error::Refused(Box::new(Refusal::new(
        RefusalCode::FrobRef802,
        "Unknown or malformed fixture controller",
        "/controller",
        name,
        "a registered fixture:<name> with frob.controller.fixture/1 and an available builder",
        "controller",
        RetryPolicy::AfterChange,
        vec![Repair::new("Choose a fixture registered for this task")],
    )))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fixture {
    recipe: Recipe,
    id: ControllerId,
    model_id: ModelId,
    task_digest: Blake3,
}

impl Fixture {
    fn build(recipe: Recipe) -> Result<Self, Error> {
        let mut out = CanonicalEncoder::new();
        out.str("frob.controller.fixture/1");
        let (model, task, scene) = if matches!(recipe.law, Law::Stance { .. }) {
            leg_design("quad-sym")?;
            let task = design::document(design::STRIP_TASK, "frob.task/1", "slippery-strip")?;
            let root = task.root();
            if root.get("design").and_then(|x| x.as_str()) != Some("quad-sym")
                || root.get("scene").and_then(|x| x.as_str()) != Some("slippery-strip")
                || root.get("horizon_ms").and_then(|x| x.as_int53().ok()) != Some(1000)
                || root.get("command_mm_s").and_then(|x| x.as_int53().ok()) != Some(950)
                || root
                    .get("success")
                    .and_then(|x| x.get("minimum_forward_um"))
                    .and_then(|x| x.as_int53().ok())
                    != Some(500_000)
            {
                return Err(Error::Invalid("unsupported strip task"));
            }
            (design::QUAD, design::STRIP_TASK, Some(design::SCENE))
        } else {
            latch_mirror()?;
            (design::RAIL, design::TASK, None)
        };
        let canonicalize = |bytes: &'static [u8]| {
            let doc = frob_core::json::admit(bytes, &Default::default())
                .map_err(|_| Error::Invalid("invalid fixture document"))?;
            frob_core::canon::write_json(doc.value())
                .map_err(|_| Error::Invalid("invalid fixture identity"))
        };
        let model = canonicalize(model)?;
        let model_hash = frob_core::m1_contracts::ModelId::from_canonical_bytes(model.as_bytes());
        let model_id = ModelId::from_digest(
            Blake3::from_hex(model_hash.as_str())
                .map_err(|_| Error::Invalid("invalid canonical model identity"))?,
        );
        out.tag(model.as_bytes());
        let mut task_id = CanonicalEncoder::new();
        task_id.str("frob.fixture.task/1");
        for bytes in std::iter::once(task).chain(scene) {
            let canonical = canonicalize(bytes)?;
            out.tag(canonical.as_bytes());
            task_id.tag(canonical.as_bytes());
        }
        let bytes =
            to_canonical(&recipe).map_err(|_| Error::Invalid("invalid controller identity"))?;
        out.tag(bytes.as_bytes());
        Ok(Self {
            recipe,
            id: ControllerId(out.finish_digest()),
            model_id,
            task_digest: task_id.finish_digest(),
        })
    }

    fn decode(name: &str, bytes: &[u8]) -> Result<Self, Error> {
        let recipe = parse(bytes)
            .ok()
            .as_ref()
            .and_then(recipe)
            .ok_or_else(|| invalid(name))?;
        Self::build(recipe)
    }

    pub fn load(spec: &str) -> Result<Self, Error> {
        let Some(name) = spec.strip_prefix("fixture:") else {
            return Err(invalid(spec));
        };
        let (_, bytes) = BUILTINS
            .iter()
            .find(|(n, _)| *n == name)
            .ok_or_else(|| invalid(spec))?;
        Self::decode(spec, bytes)
    }

    /// Resolve an embedded controller by its full content identity. No
    /// rollout, random draw or mutable last-run state is needed for show.
    pub fn lookup(id: &str) -> Result<Self, Error> {
        for (name, bytes) in BUILTINS {
            let fixture = Self::decode(name, bytes)?;
            if fixture.identity() == id {
                return Ok(fixture);
            }
        }
        Err(invalid(id))
    }

    #[must_use]
    pub const fn id(&self) -> ControllerId {
        self.id
    }
    #[must_use]
    pub const fn model_id(&self) -> ModelId {
        self.model_id
    }
    #[must_use]
    pub const fn task_digest(&self) -> Blake3 {
        self.task_digest
    }
    #[must_use]
    pub const fn task(&self) -> &'static str {
        if self.terrain().is_some() {
            "slippery-strip"
        } else {
            "two-latch"
        }
    }
    #[must_use]
    pub fn identity(&self) -> String {
        format!("c:{}", self.id.0.to_hex())
    }
    #[must_use]
    pub const fn mode(&self) -> &EquivarianceMode {
        &self.recipe.mode
    }
    #[must_use]
    pub const fn terrain(&self) -> Option<bool> {
        match self.recipe.law {
            Law::Stance { terrain } => Some(terrain),
            _ => None,
        }
    }
    #[must_use]
    pub const fn design(&self) -> &'static str {
        if self.terrain().is_some() {
            "quad-sym"
        } else {
            "two-latch"
        }
    }
}

impl Canonical for Fixture {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            for (name, value) in [
                ("controller_id", self.identity().as_str()),
                ("design", self.design()),
                ("class", self.recipe.kind()),
                ("standing", "synthetic"),
                ("group", if self.terrain().is_some() { "D2" } else { "C2" }),
            ] {
                o.member(name, |x| {
                    x.str(value);
                    Ok(())
                })?;
            }
            o.member_term("equivariance", self.mode())?;
            o.member_term("fixture", &self.recipe)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixture_controller_form() {
        let source = std::str::from_utf8(BUILTINS[1].1).unwrap();
        let from = |s: &str| Fixture::decode("fixture:latch-in-law", s.as_bytes());
        let base = from(source).unwrap();
        assert_eq!(
            from(&format!("# comment\n{source}")).unwrap().id(),
            base.id()
        );
        assert_ne!(
            from(&source.replace("component = 0", "component = 1"))
                .unwrap()
                .id(),
            base.id()
        );
        for bad in [
            source.replace(SCHEMA, "unknown"),
            source.replace("latch-in-law", "unknown"),
            source.replace("latch_R", "latch_L"),
            source.replace("action-sampling", "scene-field"),
            source.replace("entity = 0", "entity = 1"),
            format!("{source}\nsigns = [1,1]"),
        ] {
            let Err(Error::Refused(r)) = from(&bad) else {
                panic!("accepted invalid controller {bad}");
            };
            assert_eq!(r.code, RefusalCode::FrobRef802);
            assert_eq!(r.pointer, "/controller");
        }
    }
}
