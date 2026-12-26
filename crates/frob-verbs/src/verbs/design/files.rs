//! Shared import and binding path for design.*, sim.run and the sill task.
use super::{Design, Geometry, HandlerFault, bad, refuse};
use crate::handlers::documents;
use std::path::Path;

#[cfg(feature = "referee")]
use {
    frob_core::id::hash_blob,
    frob_design::{
        DesignError,
        document::{Import, Mapping},
    },
    frob_fsim::referee::scene::{
        SceneOptions,
        document::{Inspection, Source},
    },
    std::collections::BTreeMap,
};

pub(in crate::handlers) struct Opened {
    pub design: Design,
    pub assumptions: Vec<String>,
    #[cfg(feature = "referee")]
    pub external: Option<External>,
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
        }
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
        root: &Path,
        arg: &str,
        name: &str,
        xml: &str,
        embedded: Option<&Import>,
    ) -> Result<Self, HandlerFault> {
        let relative = |file: &str| {
            Path::new(name)
                .parent()
                .unwrap_or(Path::new(""))
                .join(file)
                .to_string_lossy()
                .into_owned()
        };
        let mut problem = None;
        let source = Source::resolve(xml, |path| {
            if embedded.is_some() {
                return Err(format!("unresolved include {path} in design"));
            }
            documents::include(root, &relative(path), arg).map_err(|e| {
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
            let data = match expected {
                Some(id) => match documents::mesh_blob(root, name, arg, id, remaining)? {
                    Some(blob) => Ok(blob),
                    None => documents::bytes(root, &relative(path), arg, remaining),
                },
                None => documents::bytes(root, &relative(path), arg, remaining),
            }
            .map_err(|fault| match &fault {
                HandlerFault::Refused { code, .. } if code == "FROB-REF-734" => fault,
                _ => bad(
                    arg,
                    &format!("missing mesh {path}"),
                    "a readable mesh blob within the 32 MiB asset budget",
                ),
            })?;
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
            .map_err(|e| bad(arg, &e, "a robot the referee can load"))?;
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

pub(in crate::handlers) fn open(
    root: &Path,
    name: &str,
    arg: &str,
) -> Result<Opened, HandlerFault> {
    let text = documents::read(root, name, arg)?;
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
            let file = External::bind(root, arg, name, &text, None)?;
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
            });
        }
    }
    if !name.ends_with(".fbot") {
        return Err(bad(arg, name, "a .fbot, MJCF or URDF file"));
    }
    if !start.starts_with('{') {
        let (design, notes) = Design::migrate(&text).map_err(refuse)?;
        let mut loaded = Opened::new(design);
        loaded.assumptions = notes;
        return Ok(loaded);
    }
    #[cfg(feature = "referee")]
    {
        let mut external = None;
        let mut problem = None;
        let result = Design::read_with(text.as_bytes(), |file| {
            let robot = External::bind(root, arg, name, &file.source, Some(file)).map_err(|e| {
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
