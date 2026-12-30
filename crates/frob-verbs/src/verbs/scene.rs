//! Worlds to run robots in (RC2-15): `scene.gen` writes one, and a run with `--scene FILE.fscene` reads it.
#![allow(clippy::result_large_err)]

use super::documents;
use crate::{
    dispatch::{
        HandlerContext, HandlerTable, Preflight, ResolvedRequest, in_process::CheckedHandler,
    },
    envelope::{Cost, Envelope, EvidenceBlock, HandlerFault, JsonBody, Tree},
    operator::argument_fields,
};
use frob_core::{
    evidence::{
        ClaimKind, ClaimProduct, DetClass, FlagSet, InputRef, RealityScope, Scope, TierMeet,
    },
    id::hash_blob,
    refusal::Repair,
};
use frob_scene::terrain::{Family, TerrainError, World};
use std::{path::Path, sync::Arc, time::Instant};

/// How the name of a world file ends.
pub(super) const SUFFIX: &str = ".fscene";

pub(super) fn register(table: &mut HandlerTable) {
    table.register("scene.gen", Arc::new(CheckedHandler(prepare)));
}

pub(super) fn unmapped(e: impl ToString) -> HandlerFault {
    HandlerFault::Unmapped(e.to_string())
}

pub(super) fn text(x: impl ToString) -> Tree {
    Tree::Str(x.to_string())
}

pub(super) fn number(x: impl ToString) -> Tree {
    Tree::Num(x.to_string())
}

pub(super) fn object<const N: usize>(members: [(&str, Tree); N]) -> Tree {
    Tree::Obj(members.into_iter().map(|(k, v)| (k.into(), v)).collect())
}

pub(super) fn bad(argument: &str, observed: &str, required: &str) -> HandlerFault {
    let mut fields = argument_fields(argument, &format!("{argument} must be {required}"));
    fields.observed = observed.into();
    fields.required = required.into();
    HandlerFault::Refused {
        code: "FROB-REF-802".into(),
        fields,
    }
}

/// The refusal of `argument`, which states a recipe that gives no world.
fn refuse(argument: &str, e: &TerrainError) -> HandlerFault {
    let mut fields = argument_fields(argument, &e.to_string());
    fields.observed = format!("{}: {}", e.field, e.observed);
    fields.required.clone_from(&e.required);
    fields.repairs = vec![Repair::new(
        "Run frob scene gen --help for the families and their parameters.",
    )];
    HandlerFault::Refused {
        code: "FROB-REF-802".into(),
        fields,
    }
}

/// A world with its address and the text that it can be made from again.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Terrain {
    pub(super) world: World,
    id: String,
    recipe: String,
}

impl Terrain {
    pub(super) fn new(world: World) -> Result<Self, TerrainError> {
        Ok(Self {
            id: world.id()?.to_string(),
            recipe: world.canonical_bytes()?.as_str().to_owned(),
            world,
        })
    }

    #[cfg(feature = "referee")]
    pub(super) fn id(&self) -> &str {
        &self.id
    }

    /// What everybody who gets this world is told about it.
    pub(super) fn describe(&self) -> Vec<(String, Tree)> {
        let world = &self.world;
        let difficulty = world.difficulties().iter().map(|d| {
            object([
                ("family", text(d.family.name())),
                ("value", number(d.value)),
                ("unit", text(d.unit)),
                ("from_m", number(d.from_m)),
                ("to_m", number(d.to_m)),
            ])
        });
        let members = [
            ("scene_id", text(&self.id)),
            ("family", text(world.family().name())),
            ("seed", text(world.seed())),
            ("difficulty", Tree::Arr(difficulty.collect())),
            ("goal_m", number(world.goal_m())),
            ("friction", number(world.friction())),
            (
                "least_edge_radius_m",
                world
                    .edges_m()
                    .map_or(Tree::Null, |[least, _]| number(least)),
            ),
            ("bodies", number(world.solids().len())),
        ];
        members.map(|(k, v)| (k.to_owned(), v)).into()
    }
}

/// A family and what it is given.
type Segment<'a> = (Family, Vec<(&'a str, &'a str)>);

/// One segment of a course: a family, then its parameters, with spaces between them.
fn segment(words: &str) -> Result<Segment<'_>, HandlerFault> {
    let mut words = words.split_whitespace();
    let name = words.next().unwrap_or_default();
    let family = Family::parse(name, "family").map_err(|e| refuse("segment", &e))?;
    let set = words.map(|word| assignment("segment", word));
    Ok((family, set.collect::<Result<_, _>>()?))
}

pub(super) fn assignment<'a>(
    argument: &str,
    word: &'a str,
) -> Result<(&'a str, &'a str), HandlerFault> {
    word.split_once('=')
        .ok_or_else(|| bad(argument, word, "name=value, for example rise=170mm"))
}

/// The world that a request describes, and where it goes.
struct Made {
    terrain: Terrain,
    out: String,
    started: Instant,
}

impl Made {
    fn new(args: &Tree) -> Result<Self, HandlerFault> {
        let started = Instant::now();
        let string = |name| args.get(name).and_then(Tree::as_str);
        let list = |name| {
            let items = args.get(name).and_then(Tree::as_array).unwrap_or_default();
            items
                .iter()
                .map(|v| v.as_str().ok_or_else(|| bad(name, "not text", "text")))
                .collect::<Result<Vec<_>, _>>()
        };
        let out = string("out").unwrap_or_default();
        if !out.ends_with(SUFFIX) {
            return Err(bad("out", out, "a .fscene file"));
        }
        let family = Family::parse(string("family").unwrap_or_default(), "family")
            .map_err(|e| refuse("family", &e))?;
        let seed = string("seed").unwrap_or("0");
        let seed = seed
            .parse()
            .map_err(|_| bad("seed", seed, "a whole number below 2^64"))?;
        let set = list("set")?
            .into_iter()
            .map(|word| assignment("set", word))
            .collect::<Result<Vec<_>, _>>()?;
        let segments = list("segment")?
            .into_iter()
            .map(segment)
            .collect::<Result<Vec<_>, _>>()?;
        let world = World::new(family, seed, &set, &segments).map_err(|e| {
            let argument = if e.field.starts_with("segments") {
                "segment"
            } else {
                "set"
            };
            refuse(argument, &e)
        })?;
        Ok(Self {
            terrain: Terrain::new(world).map_err(unmapped)?,
            out: out.to_owned(),
            started,
        })
    }

    fn write(&self, verb: &str, root: &Path) -> Result<Envelope, HandlerFault> {
        let recipe = self.terrain.recipe.as_bytes();
        documents::publish(root, &self.out, recipe, None)?;
        let mut members = self.terrain.describe();
        members.extend([
            (
                "document".to_owned(),
                Tree::parse(recipe).map_err(unmapped)?,
            ),
            ("out_path".to_owned(), text(&self.out)),
        ]);
        answer(verb, members, false, self.started)
    }
}

/// The envelope of an answer that nothing was simulated for.
pub(super) fn answer(
    verb: &str,
    members: Vec<(String, Tree)>,
    findings: bool,
    started: Instant,
) -> Result<Envelope, HandlerFault> {
    let body = Tree::Obj(members);
    let digest = hash_blob(body.to_canonical().map_err(unmapped)?.as_bytes());
    let product = ClaimProduct::estimated(
        ClaimKind::DesignComparison,
        InputRef::new(digest, "/result"),
        Scope::default(),
        TierMeet::Static,
        DetClass::D0Exact,
        RealityScope::NoClaim,
        FlagSet::new(),
    );
    let evidence =
        EvidenceBlock::from_claim_product(&product, &format!("m:{digest}")).map_err(unmapped)?;
    let mut cost = Cost::ZERO;
    cost.wall_ms = started.elapsed().as_millis() as u64;
    let body = JsonBody::from_term(&body).map_err(unmapped)?;
    let complete = if findings {
        Envelope::completed_with_findings
    } else {
        Envelope::completed
    };
    complete(verb, body, evidence, cost).map_err(unmapped)
}

/// The whole world is worked out here, so that a recipe that gives none is refused before the run is admitted.
fn prepare(req: &ResolvedRequest, _: &HandlerContext<'_>) -> Result<Preflight, HandlerFault> {
    let made = Made::new(&req.args)?;
    Ok(Preflight::Prepared(Box::new(move |cx, req, _, _| {
        cx.checkpoint().map_err(unmapped)?;
        made.write(&req.verb, Path::new("."))
    })))
}

#[cfg(feature = "referee")]
mod placed {
    //! The same world as bodies of the referee.
    use super::{Path, SUFFIX, Terrain, Tree, World, bad, documents, refuse};
    use crate::envelope::HandlerFault;
    use frob_fsim::referee::scene::{FixedBody, FixedShape};
    use frob_scene::terrain::Geometry;

    impl Terrain {
        /// Reads a world file below `root`.
        pub(in crate::handlers) fn read(root: &Path, path: &str) -> Result<Self, HandlerFault> {
            if !path.ends_with(SUFFIX) {
                let required = "flat, flat:<friction> or a .fscene file that frob scene gen wrote";
                return Err(bad("scene", path, required));
            }
            let recipe = documents::read_from(&documents::project(root, "scene")?, path, "scene")?;
            Self::from_recipe(&recipe)
        }

        /// The world that a run's manifest or a file states.
        pub(in crate::handlers) fn from_recipe(recipe: &str) -> Result<Self, HandlerFault> {
            World::from_bytes(recipe.as_bytes())
                .and_then(Self::new)
                .map_err(|e| refuse("scene", &e))
        }

        pub(in crate::handlers) fn recipe(&self) -> &str {
            &self.recipe
        }

        /// Everything solid, with the start of the world at `at` and every friction multiplied by `scale`.
        pub(in crate::handlers) fn bodies(&self, at: [f64; 3], scale: f64) -> Vec<FixedBody> {
            let place = |p: [f64; 3]| [0, 1, 2].map(|i| at[i] + p[i]);
            let solids = self.world.solids().into_iter();
            solids
                .map(|solid| FixedBody {
                    friction: scale * solid.friction,
                    shape: match solid.geometry {
                        Geometry::Below(z) => FixedShape::Below(at[2] + z),
                        Geometry::Box { centre, turn, half } => FixedShape::Box {
                            centre: place(centre),
                            turn,
                            half,
                        },
                        Geometry::Rod { ends, radius } => FixedShape::Rod {
                            ends: ends.map(place),
                            radius,
                        },
                        Geometry::Grid {
                            centre,
                            half,
                            columns,
                            heights,
                            depth,
                        } => FixedShape::Grid {
                            centre: place(centre),
                            half,
                            columns,
                            heights,
                            depth,
                        },
                    },
                })
                .collect()
        }

        /// What the answer of a run says about its world: where it was put and which priority its contacts have.
        pub(in crate::handlers) fn placed(&self, at: [f64; 3], priority: i32) -> Tree {
            let mut members = self.describe();
            let origin = at.map(|v| Tree::Num(v.to_string()));
            members.extend([
                ("origin_m".to_owned(), Tree::Arr(origin.into())),
                ("priority".to_owned(), Tree::Num(priority.to_string())),
            ]);
            Tree::Obj(members)
        }
    }
}

#[cfg(test)]
#[path = "scene_tests.rs"]
mod tests;
