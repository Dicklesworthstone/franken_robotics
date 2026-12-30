//! Comparison of a produced document with the resolved layer, field by field (`NJL-07`).

use std::path::Path;

use frob_core::exact::{Budget, Rational};
use frob_core::registry::toml::{Fields, Table};

use super::{ELLIPSIS, GoldenError, IdentityMap, Layer, Tree, canonical, invalid, rows};
use crate::e2e::json::{self, JsonValue};

pub const FIELDS_SCHEMA: &str = "frob.golden-fields/1";

/// How a produced value is compared with the resolved one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Class {
    /// Equal: strings byte for byte, numbers and ratios after reduction.
    Exact,
    /// Equal to a full identity of the map.
    Identity,
    /// The same type, shape and unit, inside the stated range; the value is free.
    Structural,
    /// Not compared.
    Illustrative,
}

impl Class {
    pub const ALL: [Self; 4] = [
        Self::Exact,
        Self::Identity,
        Self::Structural,
        Self::Illustrative,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Exact => "exact",
            Self::Identity => "identity",
            Self::Structural => "structural",
            Self::Illustrative => "illustrative",
        }
    }
}

/// The class of one field and of everything below it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Rule {
    /// File name inside the artifact's directory.
    file: String,
    pointer: String,
    class: Class,
    min: Option<Rational>,
    max: Option<Rational>,
}

/// `L<n>/fields.toml`. A field that no rule covers is `exact`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldRules {
    rules: Vec<Rule>,
}

/// One field that does not agree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mismatch {
    pub pointer: String,
    pub class: Class,
    pub expected: String,
    pub observed: String,
}

/// What a comparison found. `compared` counts the leaves of the resolved file, class by class in the
/// order of [`Class::ALL`]; the last count is of leaves that were only listed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Comparison {
    pub compared: [usize; 4],
    pub mismatches: Vec<Mismatch>,
}

/// The value of `12`, `-0.42`, `1/7`, `0.05/2` or of a quantity such as `1/7 m`, and its unit.
pub(super) fn quantity(text: &str) -> Option<(Rational, &str)> {
    let (number, unit) = text.split_once(' ').unwrap_or((text, ""));
    let mut budget = Budget::new("golden field", "printed values", 4096);
    let mut parse = |s: &str| Rational::parse_design(s, &mut budget).ok();
    let value = match number.split_once('/') {
        Some((n, d)) => {
            let (n, d) = (parse(n)?, parse(d)?);
            n.divide(&d, &mut budget).ok()?
        }
        None => parse(number)?,
    };
    Some((value, unit))
}

impl FieldRules {
    pub fn parse(text: &str) -> Result<Self, GoldenError> {
        const REASON: &str = "fields-invalid";
        let mut rules: Vec<Rule> = Vec::new();
        for table in rows(text, FIELDS_SCHEMA, &["field"], REASON)?.remove(0) {
            let rule = Self::parse_rule(table)?;
            if rules
                .iter()
                .any(|r| r.file == rule.file && r.pointer == rule.pointer)
            {
                let message = format!("{} {} has two classes", rule.file, rule.pointer);
                return Err(GoldenError::new(REASON, message));
            }
            rules.push(rule);
        }
        Ok(Self { rules })
    }

    fn parse_rule(table: Table) -> Result<Rule, GoldenError> {
        const REASON: &str = "fields-invalid";
        let mut f = Fields::new(table, "field");
        let rule = (|| {
            let file = f.require_str("file").map_err(invalid(REASON))?;
            let pointer = f.require_str("pointer").map_err(invalid(REASON))?;
            let class = f.require_str("class").map_err(invalid(REASON))?;
            let bad = |what: &str| GoldenError::new(REASON, format!("{file} {pointer}: {what}"));
            let class = Class::ALL
                .into_iter()
                .find(|c| c.as_str() == class)
                .ok_or_else(|| bad(&format!("unknown class `{class}`")))?;
            if !pointer.is_empty() && !pointer.starts_with('/') {
                return Err(bad("no JSON pointer"));
            }
            let mut bound = |key: &str| match f.opt_str(key).map_err(invalid(REASON))? {
                Some(text) => match quantity(&text) {
                    Some((value, "")) if class == Class::Structural => Ok(Some(value)),
                    _ => Err(bad(&format!("`{key}` is no range of a structural number"))),
                },
                None => Ok(None),
            };
            let (min, max) = (bound("min")?, bound("max")?);
            Ok(Rule {
                file,
                pointer,
                class,
                min,
                max,
            })
        })()
        .map_err(|e| f.fail(e))?;
        f.finish().map_err(invalid(REASON))?;
        Ok(rule)
    }

    /// The rule that covers a field: the one with the longest pointer above it.
    fn covering(&self, file: &str, pointer: &str) -> Option<&Rule> {
        self.rules
            .iter()
            .filter(|r| r.file == file)
            .filter(|r| {
                pointer
                    .strip_prefix(r.pointer.as_str())
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
            })
            .max_by_key(|r| r.pointer.len())
    }

    /// Whether a rule names this field or one below it.
    fn at_or_below(&self, file: &str, pointer: &str) -> bool {
        self.rules.iter().filter(|r| r.file == file).any(|r| {
            r.pointer
                .strip_prefix(pointer)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        })
    }

    /// Every rule names a field of a file that is there, and an `identity` field holds an identity
    /// of the map. Files that `resolve` has not written yet are left out.
    pub(super) fn check(&self, tree: &Tree, dir: &Path, artifact: &str) -> Result<(), GoldenError> {
        for rule in &self.rules {
            let bad = |what: String| {
                let at = format!("{artifact}/{} {}", rule.file, rule.pointer);
                Err(GoldenError::new("fields-invalid", format!("{at}: {what}")))
            };
            let path = format!("{artifact}/{}", rule.file);
            let specimen = path.replacen(".resolved.", ".specimen.", 1);
            let listed = |p: &str| tree.manifest.files.iter().any(|f| f.path == p);
            if !listed(&path) {
                if path != specimen && listed(&specimen) {
                    continue;
                }
                return bad("no such golden file".to_owned());
            }
            let doc = document(tree, dir, &path)?;
            let Some(value) = doc.pointer(&rule.pointer) else {
                return bad("no such field".to_owned());
            };
            if rule.class == Class::Identity && !holds_identity(&tree.identities, value) {
                return bad("not a full identity of the map".to_owned());
            }
        }
        Ok(())
    }

    /// Compare a produced document with a golden file of the artifact.
    pub fn compare(
        &self,
        tree: &Tree,
        dir: &Path,
        artifact: &str,
        file: &str,
        produced: &[u8],
    ) -> Result<Comparison, GoldenError> {
        let path = format!("{artifact}/{file}");
        let expected = document(tree, dir, &path)?;
        let row = tree.manifest.files.iter().find(|f| f.path == path);
        let observed = match row {
            Some(row) if matches!(row.layer, Layer::Resolved | Layer::Specimen) => {
                parse(&path, &canonical(row, produced)?)?
            }
            _ => parse(&path, produced)?,
        };
        let mut walk = Walk {
            rules: self,
            file,
            identities: &tree.identities,
            out: Comparison::default(),
        };
        walk.value("", Some(&expected), Some(&observed));
        Ok(walk.out)
    }
}

/// A golden file as JSON. Files of a registered format go through their owner's reader first.
pub(super) fn document(tree: &Tree, dir: &Path, path: &str) -> Result<JsonValue, GoldenError> {
    let Some(row) = tree.manifest.files.iter().find(|f| f.path == path) else {
        let message = format!("{path} is not in the manifest");
        return Err(GoldenError::new("golden-missing", message));
    };
    let bytes = std::fs::read(dir.join(path))
        .map_err(|e| GoldenError::new("golden-missing", format!("{path}: {e}")))?;
    if matches!(row.layer, Layer::Resolved | Layer::Specimen) {
        parse(path, &canonical(row, &bytes)?)
    } else {
        parse(path, &bytes)
    }
}

fn parse(path: &str, bytes: &[u8]) -> Result<JsonValue, GoldenError> {
    let bad = |e: &dyn std::fmt::Display| GoldenError::new("not-readable", format!("{path}: {e}"));
    let text = std::str::from_utf8(bytes).map_err(|e| bad(&e))?;
    json::parse_strict(text).map_err(|e| bad(&e))
}

fn holds_identity(map: &IdentityMap, value: &JsonValue) -> bool {
    value
        .as_str()
        .is_some_and(|s| !s.is_empty() && map.rows.iter().any(|r| r.full == s))
}

struct Walk<'a> {
    rules: &'a FieldRules,
    file: &'a str,
    identities: &'a IdentityMap,
    out: Comparison,
}

/// A value in a message: scalars as printed, containers by their size.
pub(super) fn shown(value: Option<&JsonValue>) -> String {
    match value {
        None => "missing".to_owned(),
        Some(JsonValue::Null) => "null".to_owned(),
        Some(JsonValue::Bool(b)) => b.to_string(),
        Some(JsonValue::Number(n)) => n.clone(),
        Some(JsonValue::String(s)) => format!("\"{s}\""),
        Some(JsonValue::Array(a)) => format!("a list of {}", a.len()),
        Some(JsonValue::Object(o)) => format!("an object of {}", o.len()),
    }
}

impl Walk<'_> {
    fn value(&mut self, at: &str, want: Option<&JsonValue>, got: Option<&JsonValue>) {
        let rule = self.rules.covering(self.file, at);
        let class = rule.map_or(Class::Exact, |r| r.class);
        // A rule below this field narrows it, so the walk goes on also where one side has nothing.
        let inside = format!("{at}/");
        let mut rules = self.rules.rules.iter().filter(|r| r.file == self.file);
        let narrowed = rules.any(|r| r.pointer.starts_with(&inside));
        match (class, want, got) {
            (Class::Illustrative, ..) if !narrowed => {
                self.out.compared[Class::Illustrative as usize] += 1;
            }
            (_, Some(JsonValue::Object(want)), got)
                if narrowed || matches!(got, Some(JsonValue::Object(_))) =>
            {
                let got = match got {
                    Some(JsonValue::Object(members)) => members.as_slice(),
                    _ => &[],
                };
                for (name, value) in want {
                    let other = got.iter().find(|(n, _)| n == name).map(|(_, v)| v);
                    self.value(&below(at, name), Some(value), other);
                }
                for (name, value) in got {
                    if !want.iter().any(|(n, _)| n == name) {
                        self.value(&below(at, name), None, Some(value));
                    }
                }
            }
            (Class::Structural, Some(JsonValue::Array(want)), Some(JsonValue::Array(got))) => {
                // The length is free. An element has the shape of one that the golden file shows,
                // and lies in the range of the rule. A rule for one element holds for that element.
                for i in 0..want.len().max(got.len()) {
                    let at = below(at, &i.to_string());
                    if self.rules.at_or_below(self.file, &at) {
                        self.value(&at, want.get(i), got.get(i));
                    } else if let Some(value) = got.get(i) {
                        let known = want.is_empty() || want.iter().any(|w| same_shape(w, value));
                        let fits = known && in_range(rule, value);
                        self.leaf(&at, class, fits, want.first(), Some(value));
                    }
                }
            }
            (_, Some(JsonValue::Array(want)), got)
                if narrowed || matches!(got, Some(JsonValue::Array(_))) =>
            {
                let got = got.and_then(JsonValue::as_array).unwrap_or_default();
                for i in 0..want.len().max(got.len()) {
                    self.value(&below(at, &i.to_string()), want.get(i), got.get(i));
                }
            }
            (_, want, got) => {
                let agrees = match (want, got) {
                    _ if class == Class::Illustrative => true,
                    (Some(want), Some(got)) => match class {
                        Class::Exact | Class::Illustrative => same_value(want, got),
                        Class::Identity => want == got && holds_identity(self.identities, got),
                        Class::Structural => same_shape(want, got) && in_range(rule, got),
                    },
                    _ => false,
                };
                self.leaf(at, class, agrees, want, got);
            }
        }
    }

    fn leaf(
        &mut self,
        at: &str,
        class: Class,
        agrees: bool,
        want: Option<&JsonValue>,
        got: Option<&JsonValue>,
    ) {
        self.out.compared[class as usize] += 1;
        if !agrees {
            self.out.mismatches.push(Mismatch {
                pointer: at.to_owned(),
                class,
                expected: shown(want),
                observed: shown(got),
            });
        }
    }
}

fn below(at: &str, name: &str) -> String {
    format!("{at}/{}", name.replace('~', "~0").replace('/', "~1"))
}

/// The number that a JSON number, or a string holding a ratio of integers, stands for.
fn ratio(value: &JsonValue) -> Option<Rational> {
    match value {
        JsonValue::Number(n) => quantity(n).map(|(q, _)| q),
        JsonValue::String(s) => {
            let (n, d) = s.split_once('/')?;
            let integer = |s: &str| {
                let digits = s.strip_prefix('-').unwrap_or(s);
                !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
            };
            (integer(n) && integer(d))
                .then(|| quantity(s))?
                .map(|(q, _)| q)
        }
        _ => None,
    }
}

fn same_value(want: &JsonValue, got: &JsonValue) -> bool {
    want == got
        || (std::mem::discriminant(want) == std::mem::discriminant(got)
            && ratio(want).is_some_and(|w| ratio(got) == Some(w)))
}

/// The same type, the same members of an object and the same unit of a quantity.
fn same_shape(want: &JsonValue, got: &JsonValue) -> bool {
    match (want, got) {
        (JsonValue::Object(want), JsonValue::Object(got)) => {
            want.len() == got.len()
                && want.iter().all(|(name, w)| {
                    let other = got.iter().find(|(n, _)| n == name);
                    other.is_some_and(|(_, g)| same_shape(w, g))
                })
        }
        (JsonValue::Array(want), JsonValue::Array(got)) => {
            want.is_empty() || got.iter().all(|g| want.iter().any(|w| same_shape(w, g)))
        }
        (JsonValue::String(want), JsonValue::String(got)) => match quantity(want) {
            Some((_, unit)) => quantity(got).is_some_and(|(_, u)| u == unit),
            None => !got.is_empty() && !got.contains(ELLIPSIS),
        },
        _ => std::mem::discriminant(want) == std::mem::discriminant(got),
    }
}

fn in_range(rule: Option<&Rule>, got: &JsonValue) -> bool {
    let Some(rule) = rule.filter(|r| r.min.is_some() || r.max.is_some()) else {
        return true;
    };
    let number = match got {
        JsonValue::Number(s) | JsonValue::String(s) => quantity(s).map(|(q, _)| q),
        _ => None,
    };
    number.is_some_and(|q| {
        rule.min.as_ref().is_none_or(|min| q >= *min)
            && rule.max.as_ref().is_none_or(|max| q <= *max)
    })
}
