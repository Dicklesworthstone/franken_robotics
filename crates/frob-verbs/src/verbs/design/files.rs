//! Shared import and binding path for design.*, sim.run and the sill task.
use super::{Design, Geometry, HandlerFault, bad, refuse};
use crate::handlers::documents;
#[cfg(feature = "referee")]
use crate::handlers::sim_run::scene::fault;
use std::path::Path;

#[cfg(feature = "referee")]
use {
    frob_actuate::card::run::{EXTENSION, MOST_BYTES},
    frob_core::id::hash_blob,
    frob_design::{
        DesignError,
        document::{Import, Mapping},
    },
    frob_fsim::referee::{
        RefereeRefusalKind,
        scene::{
            SceneOptions,
            document::{Inspection, Source},
        },
    },
    std::collections::BTreeMap,
};

pub(in crate::handlers) struct Opened {
    pub design: Design,
    pub assumptions: Vec<String>,
    #[cfg(feature = "referee")]
    pub external: Option<External>,
    /// The card files that the design names and that lie beside it. Only a run minds a missing one.
    #[cfg(feature = "referee")]
    pub cards: BTreeMap<String, Vec<u8>>,
}

impl Opened {
    pub(super) fn current_loss(&self) -> Option<&[String]> {
        #[cfg(feature = "referee")]
        if let (Some(file), Some(recorded)) = (&self.external, self.design.source())
            && file.inspect.loss != recorded.loss
        {
            return Some(&file.inspect.loss);
        }
        None
    }

    pub(super) fn new(design: Design) -> Self {
        Self {
            design,
            assumptions: vec![],
            #[cfg(feature = "referee")]
            external: None,
            #[cfg(feature = "referee")]
            cards: BTreeMap::new(),
        }
    }

    #[cfg(feature = "referee")]
    fn with_cards(mut self, root: &documents::Project, name: &str, arg: &str) -> Self {
        let fields = self.design.fields();
        let named = ["motor_card", "gear", "battery"].map(|field| fields.get(field));
        let entries = named.into_iter().flatten().flat_map(|v| v.split(','));
        for entry in entries {
            let file = entry.split_once(':').map_or(entry, |(_, card)| card);
            if file.ends_with(EXTENSION)
                && let Ok(card) =
                    documents::bytes(root, &beside(name, file), arg, MOST_BYTES as u64)
            {
                self.cards.insert(file.to_owned(), card);
            }
        }
        self
    }
    pub(super) fn geometry(&self) -> Result<Geometry, HandlerFault> {
        #[cfg(feature = "referee")]
        if let Some(file) = &self.external {
            return Ok(file.inspect.geometry.clone());
        }
        Ok(self.design.compile(true).map_err(refuse)?.geometry())
    }
}

#[cfg(feature = "referee")]
pub(in crate::handlers) struct External {
    pub source: Source,
    pub assets: BTreeMap<String, Vec<u8>>,
    inspect: Inspection,
}

#[cfg(feature = "referee")]
type BlobReader<'a> = dyn Fn(&str, u64) -> Result<Vec<u8>, HandlerFault> + 'a;

/// Resolve a document through exactly one authority. Stored mesh names are
/// labels only. They must never trigger a read from the working directory.
#[cfg(feature = "referee")]
enum Files<'a> {
    Project(&'a documents::Project),
    Retained(&'a BlobReader<'a>),
}

#[cfg(feature = "referee")]
impl Files<'_> {
    fn include(&self, name: &str, arg: &str) -> Result<Option<String>, HandlerFault> {
        match self {
            Self::Project(root) => documents::include(root, name, arg),
            Self::Retained(_) => Err(bad(arg, "unresolved include", "fully expanded XML")),
        }
    }
}

/// The path of a file that lies beside the document `name`.
#[cfg(feature = "referee")]
fn beside(name: &str, file: &str) -> String {
    let folder = Path::new(name).parent().unwrap_or(Path::new(""));
    folder.join(file).to_string_lossy().into_owned()
}

#[cfg(feature = "referee")]
impl External {
    fn mapping(&self) -> Mapping {
        Mapping {
            contacts: self.inspect.contacts.clone(),
            links: self.inspect.links.clone(),
        }
    }
    fn hashes(&self) -> BTreeMap<String, String> {
        self.assets
            .iter()
            .map(|(name, data)| (name.clone(), hash_blob(data).to_string()))
            .collect()
    }

    fn bind(
        files: &Files<'_>,
        arg: &str,
        name: &str,
        xml: &str,
        embedded: Option<&Import>,
    ) -> Result<Self, HandlerFault> {
        let relative = |file: &str| beside(name, file);
        let mut problem = None;
        let source = Source::resolve(xml, |path| {
            if embedded.is_some() {
                return Err(format!("unresolved include {path} in design"));
            }
            files.include(&relative(path), arg).map_err(|e| {
                problem = Some(e);
                format!("unreadable include {path}")
            })
        })
        .map_err(|e| {
            problem.unwrap_or_else(|| bad(arg, &e, "valid XML with bounded, relative includes"))
        })?;
        if let Some(file) = embedded
            && (file.format != source.format || file.meshes.keys().ne(source.meshes.iter()))
        {
            return Err(bad(
                arg,
                "format or mesh list differs from source",
                "the source format and exactly its referenced assets",
            ));
        }
        let mut assets = BTreeMap::new();
        let mut remaining = documents::MAX_MESH_BYTES;
        for path in &source.meshes {
            let expected = embedded.and_then(|file| file.meshes.get(path));
            let data = match files {
                Files::Retained(read) => {
                    let id = expected
                        .ok_or_else(|| bad(arg, "unbound mesh", "a retained mesh digest"))?;
                    read(id, remaining)?
                }
                Files::Project(root) => match expected {
                    Some(id) => match documents::mesh_blob(root, name, arg, id, remaining)? {
                        Some(blob) => Ok(blob),
                        None => documents::bytes(root, &relative(path), arg, remaining),
                    },
                    None => documents::bytes(root, &relative(path), arg, remaining),
                }
                .map_err(|fault| match &fault {
                    HandlerFault::Refused { code, .. } if code == "FROB-REF-734" => fault,
                    _ => missing_mesh(arg, path),
                })?,
            };
            if data.len() as u64 > remaining {
                return Err(missing_mesh(arg, path));
            }
            if let Some(id) = expected
                && hash_blob(&data).to_string() != *id
            {
                return Err(bad(
                    arg,
                    &format!("mesh {path} differs from {id}"),
                    "the original mesh blob",
                ));
            }
            remaining -= data.len() as u64;
            assets.insert(path.clone(), data);
        }
        // Inspect the source before choosing a world or applying a run's
        // solver settings. Inspection excludes profile overrides from loss.
        let mut scene = source
            .load(false, &assets, &SceneOptions::default())
            .map_err(|e| match e.kind {
                RefereeRefusalKind::Capacity { .. } => fault(arg, &e),
                _ => bad(arg, &e.reason, "a robot the referee can load"),
            })?;
        let inspect = source
            .inspect(&mut scene)
            .map_err(|e| bad(arg, &e, "an inspectable initial pose"))?;
        Ok(Self {
            source,
            assets,
            inspect,
        })
    }
}

#[cfg(feature = "referee")]
fn missing_mesh(arg: &str, path: &str) -> HandlerFault {
    bad(
        arg,
        &format!("missing mesh {path}"),
        "a readable mesh blob within the 32 MiB asset budget",
    )
}

#[cfg(feature = "referee")]
pub(in crate::handlers) fn supplied(
    root: &documents::Project,
    name: &str,
    arg: &str,
    text: &str,
) -> Result<Opened, HandlerFault> {
    let opened = open_text(Files::Project(root), name, arg, text)?;
    Ok(opened.with_cards(root, name, arg))
}

#[cfg(feature = "referee")]
pub(in crate::handlers) fn retained(
    bytes: &[u8],
    read: &BlobReader<'_>,
) -> Result<Opened, HandlerFault> {
    let text =
        std::str::from_utf8(bytes).map_err(|_| bad("run", "non-UTF-8", "a stored design"))?;
    if !text.starts_with('{') {
        return Err(bad("run", "non-document", "a stored design"));
    }
    let file = open_text(Files::Retained(read), "retained.fbot", "run", text)?;
    if file.design.canonical_bytes().map_err(refuse)?.as_bytes() != bytes {
        return Err(bad(
            "run",
            "noncanonical design",
            "the recorded canonical bytes",
        ));
    }
    Ok(file)
}

pub(in crate::handlers) fn open(
    root: &Path,
    name: &str,
    arg: &str,
) -> Result<Opened, HandlerFault> {
    let project = documents::project(root, arg)?;
    let text = documents::read_from(&project, name, arg)?;
    #[cfg(feature = "referee")]
    return supplied(&project, name, arg, &text);
    #[cfg(not(feature = "referee"))]
    open_text(name, arg, &text)
}

fn open_text(
    #[cfg(feature = "referee")] files: Files<'_>,
    name: &str,
    arg: &str,
    text: &str,
) -> Result<Opened, HandlerFault> {
    let start = text.trim_start();
    if start.starts_with('<')
        || name.ends_with(".xml")
        || name.ends_with(".mjcf")
        || name.ends_with(".urdf")
    {
        #[cfg(not(feature = "referee"))]
        return Err(super::not_linked(arg, "referee"));
        #[cfg(feature = "referee")]
        {
            let file = External::bind(&files, arg, name, text, None)?;
            let design = Design::import(
                Import {
                    source: file.source.text.clone(),
                    format: file.source.format.into(),
                    meshes: file.hashes(),
                    loss: file.inspect.loss.clone(),
                },
                &file.mapping(),
            )
            .map_err(refuse)?;
            return Ok(Opened {
                design,
                assumptions: vec![],
                external: Some(file),
                cards: BTreeMap::new(),
            });
        }
    }
    if !name.ends_with(".fbot") {
        return Err(bad(arg, name, "a .fbot, MJCF or URDF file"));
    }
    if !start.starts_with('{') {
        let (design, notes) = Design::migrate(text).map_err(refuse)?;
        let mut loaded = Opened::new(design);
        loaded.assumptions = notes;
        return Ok(loaded);
    }
    #[cfg(feature = "referee")]
    {
        let mut external = None;
        let mut problem = None;
        let result = Design::read_with(text.as_bytes(), |file| {
            let robot =
                External::bind(&files, arg, name, &file.source, Some(file)).map_err(|e| {
                    problem = Some(e);
                    DesignError::new(
                        "FROB-REF-103",
                        "import",
                        "unbound",
                        "the original source and assets",
                    )
                })?;
            let mapping = robot.mapping();
            external = Some(robot);
            Ok(mapping)
        });
        let design = result.map_err(|err| problem.unwrap_or_else(|| refuse(err)))?;
        Ok(Opened {
            design,
            assumptions: vec![],
            external,
            cards: BTreeMap::new(),
        })
    }
    #[cfg(not(feature = "referee"))]
    {
        let doc = Design::from_bytes(text.as_bytes()).map_err(|err| {
            if err.field == "import" && err.observed == "no loader" {
                super::not_linked(arg, "referee")
            } else {
                refuse(err)
            }
        })?;
        Ok(Opened::new(doc))
    }
}
