//! RC2-10. One authored term, with a template application or an embedded import.
//! A compiled model, edit log and file name are never inputs to the identity.
mod compile;
mod parameter;
mod view;
mod wire;

use frob_core::canon::{CanonicalBytes, to_canonical};
use frob_core::id::{DesignId, SchemaName, identity};
pub use frob_core::model::{
    Contact, Geometry, LEG_SERVO_KP, LEG_SERVO_KV, Robot, WHEEL_ROTOR_KG_M2_PER_N_M,
    WHEEL_SERVO_FULL_TORQUE_RAD_S,
};
use parameter::{Atom, Values, controls, identifier};
pub use parameter::{Kind, Parameter};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
pub use view::{Measures, svg};

type Result<T> = std::result::Result<T, DesignError>;
pub const SCHEMA: &str = "frob.design/1";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesignError {
    pub code: &'static str,
    pub field: String,
    pub observed: String,
    pub required: String,
}

impl DesignError {
    pub fn new(
        code: &'static str,
        field: &str,
        observed: impl ToString,
        required: impl ToString,
    ) -> Self {
        Self {
            code,
            field: field.chars().take(256).collect(),
            observed: observed.to_string().chars().take(512).collect(),
            required: required.to_string(),
        }
    }
    fn range(field: &str, observed: impl ToString, required: impl ToString) -> Self {
        Self::new("FROB-REF-111", field, observed, required)
    }
    fn shape(field: &str, observed: impl ToString, required: impl ToString) -> Self {
        Self::new("FROB-REF-103", field, observed, required)
    }
    fn unknown<'a>(field: &str, names: impl IntoIterator<Item = &'a str>) -> Self {
        let nearest = names
            .into_iter()
            .min_by_key(|s| distance(field, s))
            .unwrap_or("template");
        Self::shape(
            field,
            field,
            format!("a mapped parameter, nearest is {nearest}"),
        )
    }
}

impl fmt::Display for DesignError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} at {}: got {}, expected {}",
            self.code, self.field, self.observed, self.required
        )
    }
}
impl std::error::Error for DesignError {}

fn distance(a: &str, b: &str) -> usize {
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.bytes().take(128).enumerate() {
        let mut corner = i;
        previous[0] = i + 1;
        for (j, y) in b.bytes().enumerate() {
            let above = previous[j + 1];
            previous[j + 1] = (previous[j].min(above) + 1).min(corner + usize::from(x != y));
            corner = above;
        }
    }
    previous[b.len()]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    Cart,
    Balancer,
    Legged,
}

impl Family {
    pub const ALL: [Self; 3] = [Self::Cart, Self::Balancer, Self::Legged];
    pub const fn name(self) -> &'static str {
        match self {
            Self::Cart => "cart",
            Self::Balancer => "balancer",
            Self::Legged => "legged",
        }
    }
    pub fn parse(name: &str) -> Result<Self> {
        Self::ALL
            .into_iter()
            .find(|f| f.name() == name)
            .ok_or_else(|| DesignError::shape("template", name, "cart, balancer or legged"))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Import {
    pub format: String,
    pub source: String,
    pub meshes: BTreeMap<String, String>,
    pub loss: Vec<String>,
}

/// Source-derived defaults are reconstructed by the airlock on each read.
/// An untrusted file cannot claim that a contact or an editable link exists.
#[derive(Debug, Clone, Default)]
pub struct Mapping {
    pub contacts: BTreeMap<String, Contact>,
    pub links: BTreeSet<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Term {
    Use(Family),
    Import(Import),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Design {
    name: String,
    term: Term,
    values: Values,
    original: Values,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub field: String,
    pub before: Option<String>,
    pub after: Option<String>,
}

impl Design {
    pub fn new(family: Family) -> Result<Self> {
        let values = family
            .parameters()
            .map(|p| Ok((p.name.into(), p.admit(p.default)?)))
            .collect::<Result<Values>>()?;
        Ok(Self {
            name: family.name().into(),
            term: Term::Use(family),
            values,
            original: Values::new(),
        })
    }

    pub fn import(mut file: Import, mapping: &Mapping) -> Result<Self> {
        if !matches!(file.format.as_str(), "urdf" | "mjcf") || file.source.trim().is_empty() {
            return Err(DesignError::shape(
                "import",
                file.format,
                "a nonempty MJCF or URDF document",
            ));
        }
        file.loss.sort();
        file.loss.dedup();
        let mut original = controls()
            .map(|p| Ok((p.name.into(), p.admit(p.default)?)))
            .collect::<Result<Values>>()?;
        for link in &mapping.links {
            let role = mapping.contacts.get(link).map_or("none", |c| c.label());
            original.insert(format!("contact.{link}"), Atom::Symbol(role.into()));
        }
        Ok(Self {
            name: "imported".into(),
            term: Term::Import(file),
            values: original.clone(),
            original,
        })
    }

    pub fn family(&self) -> Option<Family> {
        match &self.term {
            Term::Use(f) => Some(*f),
            _ => None,
        }
    }

    pub fn source(&self) -> Option<&Import> {
        match &self.term {
            Term::Import(file) => Some(file),
            _ => None,
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn fields(&self) -> BTreeMap<String, String> {
        self.values
            .iter()
            .map(|(k, v)| (k.clone(), v.text()))
            .collect()
    }

    /// A quantity in SI units. `None` for a choice, a count, a component or an unknown name.
    pub fn number(&self, field: &str) -> Option<f64> {
        match self.values.get(field)? {
            atom @ Atom::Quantity(..) => Some(atom.scalar()),
            Atom::Count(_) | Atom::Symbol(_) => None,
        }
    }

    /// The fields a search over this design may change: all of a template's, or the controls of an import.
    pub fn parameters(&self) -> Vec<&'static Parameter> {
        match self.family() {
            Some(family) => family.parameters().collect(),
            None => controls().collect(),
        }
    }

    pub fn contacts(&self) -> Result<BTreeMap<String, Contact>> {
        if self.family().is_some() {
            return Ok(self.compile(false)?.contacts);
        }
        Ok(self
            .values
            .iter()
            .filter_map(|(k, v)| {
                let name = k.strip_prefix("contact.")?;
                let role = match v.text().as_str() {
                    "wheel" => Contact::Wheel,
                    "belt" => Contact::Belt,
                    "foot" => Contact::Foot,
                    "not covered" => Contact::NotCovered,
                    _ => return None,
                };
                Some((name.into(), role))
            })
            .collect())
    }

    fn parse_field(&self, name: &str, value: &str) -> Result<Atom> {
        if let Some(family) = self.family() {
            if let Some(p) = family.parameters().find(|p| p.name == name) {
                return p.admit(value);
            }
        } else if let Some(p) = controls().find(|p| p.name == name) {
            return p.admit(value);
        } else if name.starts_with("contact.") && self.original.contains_key(name) {
            if matches!(value, "wheel" | "foot" | "belt" | "not covered" | "none") {
                return Ok(Atom::Symbol(value.into()));
            }
            return Err(DesignError::range(
                name,
                value,
                "wheel, foot, belt, not covered or none",
            ));
        }
        Err(DesignError::unknown(
            name,
            self.values.keys().map(String::as_str),
        ))
    }

    /// Validate the whole edit together. A change in leg length and standing
    /// height need not pass through an impossible intermediate configuration.
    pub fn edited(&self, updates: &[(&str, &str)]) -> Result<(Self, Vec<Change>)> {
        let mut after = self.clone();
        let mut seen = BTreeSet::new();
        for &(raw, value) in updates {
            let field = raw
                .strip_prefix("/use/params/")
                .or_else(|| raw.strip_prefix("/import/edits/"))
                .unwrap_or(raw);
            if !seen.insert(field) {
                return Err(DesignError::shape(
                    field,
                    "duplicate assignment",
                    "a single value",
                ));
            }
            let atom = self.parse_field(field, value)?;
            after.values.insert(field.into(), atom);
        }
        if after.family().is_some() {
            after.compile(true)?;
        }
        let diff = self.diff(&after);
        Ok((after, diff))
    }

    pub fn diff(&self, other: &Self) -> Vec<Change> {
        let mut a = self.fields();
        let mut b = other.fields();
        for (d, fields) in [(self, &mut a), (other, &mut b)] {
            fields.insert("/name".into(), d.name.clone());
            if let Some(f) = d.family() {
                fields.insert("/use/template".into(), f.name().into());
            }
            if let Some(file) = d.source() {
                fields.insert(
                    "/import/source_digest".into(),
                    frob_core::id::hash_blob(file.source.as_bytes()).to_string(),
                );
                for (name, id) in &file.meshes {
                    fields.insert(format!("/import/meshes/{name}"), id.clone());
                }
            }
        }
        a.keys()
            .chain(b.keys())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .filter_map(|k| {
                let (before, after) = (a.get(k), b.get(k));
                (before != after).then(|| Change {
                    field: k.clone(),
                    before: before.cloned(),
                    after: after.cloned(),
                })
            })
            .collect()
    }

    pub fn canonical_bytes(&self) -> Result<CanonicalBytes> {
        to_canonical(self).map_err(|e| DesignError::shape("design", e, "canonical values"))
    }
    pub fn id(&self) -> Result<DesignId> {
        let schema =
            SchemaName::parse(SCHEMA).map_err(|e| DesignError::shape("schema", e, SCHEMA))?;
        Ok(DesignId::from_digest(identity(
            &schema,
            &self.canonical_bytes()?,
        )))
    }

    /// Include the rated payload for an unbound run only. A mission supplies
    /// its own load, with exactly the same mass for every design.
    pub fn compile(&self, rated: bool) -> Result<Robot> {
        let family = self.family().ok_or_else(|| {
            DesignError::shape("import", "external robot", "load its embedded source")
        })?;
        compile::build(family, &self.values, rated)
    }

    /// Read old flat files once, keeping decimal lexemes exact and recording
    /// each assumed default in the migration result, outside the term.
    pub fn migrate(text: &str) -> Result<(Self, Vec<String>)> {
        let legacy = crate::parse_fbot(text)
            .map_err(|e| DesignError::shape("file", e, "a valid flat .fbot file"))?;
        let family = match legacy.family.as_str() {
            "cart-2wd" | "cart-4wd" => Family::Cart,
            s => Family::parse(s)?,
        };
        let mut doc = Self::new(family)?;
        if !legacy.name.is_empty() {
            if !identifier(&legacy.name) {
                return Err(DesignError::shape("name", legacy.name, "an identifier"));
            }
            doc.name = legacy.name;
        }
        let mut notes = vec![format!(
            "flat .fbot family {} mapped to {}",
            legacy.family,
            family.name()
        )];
        let mut assignments = Vec::new();
        let mut provided = BTreeSet::new();
        for raw in text.lines() {
            let line = raw.split('#').next().unwrap_or_default();
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let key = match key.trim() {
                "chassis_mass" => {
                    notes.push("chassis_mass mapped to body_mass".into());
                    "body_mass"
                }
                x => x,
            };
            if !provided.insert(key) {
                return Err(DesignError::shape(key, "duplicate", "a single value"));
            }
            if !matches!(key, "name" | "family") {
                assignments.push((key, value.trim()));
            }
        }
        if legacy.family == "cart-4wd" {
            assignments.extend([("rear_left", "driven"), ("rear_right", "driven")]);
            provided.extend(["rear_left", "rear_right"]);
        }
        for p in family.parameters().filter(|p| !provided.contains(p.name)) {
            notes.push(format!("assumed {}={}", p.name, p.default));
        }
        Ok((doc.edited(&assignments)?.0, notes))
    }
}
