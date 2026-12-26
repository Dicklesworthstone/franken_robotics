use super::{Atom, Design, DesignError, Family, Import, Mapping, Result, SCHEMA, Term, identifier};
use frob_core::canon::{CanonError, Canonical, Value};
use frob_core::id::hash_blob;
use frob_core::json::{Json, Limits, Member, admit};

const FLAGS: [&str; 3] = [
    "execution_authorized",
    "hardware_safety_signoff",
    "sim_to_real_certified",
];

impl Canonical for Design {
    fn write(&self, w: Value<'_>) -> std::result::Result<(), CanonError> {
        w.object(|obj| {
            obj.str("schema", SCHEMA)?;
            obj.str("name", &self.name)?;
            for flag in FLAGS {
                obj.bool(flag, false)?;
            }
            let (block, values) = match self.term {
                Term::Use(_) => ("use", "params"),
                Term::Import(_) => ("import", "edits"),
            };
            obj.object(block, |body| {
                match &self.term {
                    Term::Use(f) => body.str("template", f.name())?,
                    Term::Import(file) => {
                        body.str("format", &file.format)?;
                        body.str("source", &file.source)?;
                        body.str(
                            "source_digest",
                            &hash_blob(file.source.as_bytes()).to_string(),
                        )?;
                        body.array("loss", |a| {
                            for note in &file.loss {
                                a.push_str(note);
                            }
                            Ok(())
                        })?;
                        body.object("meshes", |o| {
                            for (file, id) in &file.meshes {
                                o.str(file, id)?;
                            }
                            Ok(())
                        })?;
                    }
                }
                body.object(values, |o| {
                    for (key, value) in &self.values {
                        if self.original.get(key) == Some(value) {
                            continue;
                        }
                        match value {
                            Atom::Count(n) => o.int53(key, i64::from(*n))?,
                            _ => o.str(key, &value.text())?,
                        }
                    }
                    Ok(())
                })
            })
        })
    }
}

fn fields<'a, 'b>(v: &'a Json<'b>, label: &str) -> Result<&'a [Member<'b>]> {
    v.as_object()
        .ok_or_else(|| DesignError::shape(label, "other JSON", "an object"))
}
fn allow(v: &Json<'_>, names: &[&str]) -> Result<()> {
    for m in fields(v, "design")? {
        if !names.contains(&m.name.as_str()) {
            return Err(DesignError::unknown(&m.name, names.iter().copied()));
        }
    }
    Ok(())
}
fn required<'a, 'b>(v: &'a Json<'b>, name: &str) -> Result<&'a Json<'b>> {
    v.get(name)
        .map(|v| &v.value)
        .ok_or_else(|| DesignError::shape(name, "absent", "a required field"))
}
fn text<'a>(v: &'a Json<'_>, name: &str) -> Result<&'a str> {
    required(v, name)?
        .as_str()
        .ok_or_else(|| DesignError::shape(name, "other JSON", "a string"))
}

impl Design {
    /// No implicit filesystem access. An import requires a loader that checks
    /// the named mesh blobs and contact mapping against the source. The loss
    /// report records the importer's findings at the time of authorship.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        Self::read_with(bytes, |_| {
            Err(DesignError::shape(
                "import",
                "no loader",
                "Design::read_with and a source inspector",
            ))
        })
    }

    pub fn read_with(
        bytes: &[u8],
        inspect: impl FnOnce(&Import) -> Result<Mapping>,
    ) -> Result<Self> {
        let limits = Limits {
            max_bytes: 16 * 1024 * 1024,
            max_string: 8 * 1024 * 1024,
            ..Limits::default()
        };
        let raw = admit(bytes, &limits)
            .map_err(|e| DesignError::shape(&e.pointer, &e, "unique keys and valid JSON"))?;
        let root = raw.value();
        allow(
            root,
            &[
                "schema", "name", "use", "import", FLAGS[0], FLAGS[1], FLAGS[2],
            ],
        )?;
        if text(root, "schema")? != SCHEMA {
            return Err(DesignError::new(
                "FROB-REF-125",
                "schema",
                text(root, "schema")?,
                SCHEMA,
            ));
        }
        for flag in FLAGS {
            if root.get(flag).and_then(|v| v.as_bool()) != Some(false) {
                return Err(DesignError::new(
                    "FROB-REF-816",
                    flag,
                    "missing or unsafe value",
                    "false",
                ));
            }
        }
        let name = text(root, "name")?;
        if !identifier(name) {
            return Err(DesignError::shape("name", name, "an identifier"));
        }
        let (mut design, parameters) = match (root.get("use"), root.get("import")) {
            (Some(body), None) => {
                allow(body, &["template", "params"])?;
                let family = Family::parse(text(body, "template")?)?;
                let params = required(body, "params")?;
                for p in family.parameters() {
                    required(params, p.name)?;
                }
                (Self::new(family)?, params)
            }
            (None, Some(body)) => {
                allow(
                    body,
                    &[
                        "source",
                        "source_digest",
                        "format",
                        "loss",
                        "edits",
                        "meshes",
                    ],
                )?;
                let source = text(body, "source")?;
                if text(body, "source_digest")? != hash_blob(source.as_bytes()).to_string() {
                    return Err(DesignError::shape(
                        "source_digest",
                        "inconsistent",
                        "the digest of the embedded source",
                    ));
                }
                let loss = required(body, "loss")?
                    .as_array()
                    .ok_or_else(|| DesignError::shape("loss", "other JSON", "an array"))?
                    .iter()
                    .map(|n| {
                        n.as_str()
                            .map(str::to_owned)
                            .ok_or_else(|| DesignError::shape("loss", "non-text", "a note"))
                    })
                    .collect::<Result<Vec<_>>>()?;
                let meshes = fields(required(body, "meshes")?, "meshes")?
                    .iter()
                    .map(|m| {
                        let hash = m.value.as_str().ok_or_else(|| {
                            DesignError::shape("mesh", "other JSON", "a blob digest")
                        })?;
                        frob_core::id::Blake3::from_hex(hash)
                            .map_err(|e| DesignError::shape(&m.name, e, "a mesh digest"))?;
                        Ok((m.name.clone(), hash.into()))
                    })
                    .collect::<Result<_>>()?;
                let file = Import {
                    source: source.into(),
                    format: text(body, "format")?.into(),
                    loss,
                    meshes,
                };
                let mapping = inspect(&file)?;
                (Self::import(file, &mapping)?, required(body, "edits")?)
            }
            _ => {
                return Err(DesignError::shape(
                    "design",
                    "ambiguous or absent form",
                    "exactly one of use or import",
                ));
            }
        };
        design.name = name.into();
        for field in fields(parameters, "parameters")? {
            let key = field.name.as_str();
            let raw = match &field.value.value {
                Json::Str(s) => s.as_str(),
                Json::Num(n) if matches!(design.values.get(key), Some(Atom::Count(_))) => *n,
                _ => {
                    return Err(DesignError::shape(
                        key,
                        "wrong type",
                        "a quantity with units, a label, or a small count",
                    ));
                }
            };
            let value = design.parse_field(key, raw)?;
            design.values.insert(key.into(), value);
        }
        if design.family().is_some() {
            design.compile(true)?;
        }
        Ok(design)
    }
}
