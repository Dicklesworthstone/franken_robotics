//! Golden fixtures of the nine worked artifacts of Appendix L (`NJL-07`).
//!
//! A golden file that the program regenerates proves nothing, and a printed specimen cannot be
//! compared with real output, because its identities are abbreviated. Three layers keep the two
//! apart: the specimen as printed, entered once; the resolved file, which is the specimen with the
//! full identities of the map; and what the program produces, compared with the resolved file field
//! by field ([`fields`]). Facts that tie the nine artifacts together are in [`story`], and the rule
//! for who may fill in an identity is in [`bless`].
//!
//! Documents are read and written by the crates that own their formats, through [`READERS`]; no
//! parser of a registered format lives here (INV-WS-03).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::Path;

use frob_core::canon;
use frob_core::json::{self, Limits};
use frob_core::registry::toml::{self, Fields, Spanned, Table, Value};

use crate::e2e::sha256::sha256_hex;
use crate::exit::open::Milestone;

pub mod bless;
mod cli;
pub mod fields;
pub mod story;

pub use cli::run_cli;

/// Where the golden files of the nine artifacts live.
pub const GOLDEN_DIR: &str = "fixtures/golden/appendix-l";
pub const MANIFEST: &str = "MANIFEST.toml";
pub const IDENTITIES: &str = "IDENTITIES.toml";
pub const FIELDS: &str = "fields.toml";
pub const MANIFEST_SCHEMA: &str = "frob.golden-manifest/1";
pub const IDENTITIES_SCHEMA: &str = "frob.golden-identities/1";
/// Documents of the test tree. No golden file has this schema.
pub const TEST_SCHEMA: &str = "frob.golden-test/1";
pub const ARTIFACTS: [&str; 9] = ["L1", "L2", "L3", "L4", "L5", "L6", "L7", "L8", "L9"];

const ELLIPSIS: char = '…';

/// Read a document strictly and write its canonical form.
pub type Reader = fn(&[u8]) -> Result<Vec<u8>, String>;

/// The reader of every schema that a specimen or a resolved file may have. An artifact's Bead adds
/// the row of its format, and the function is the owner crate's.
pub const READERS: &[(&str, Reader)] = &[(TEST_SCHEMA, core_json)];

/// The canonical JSON of `frob-core` (`BD-005`).
fn core_json(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let admitted = json::admit(bytes, &Limits::default()).map_err(|e| e.to_string())?;
    let canonical = canon::write_json(admitted.value()).map_err(|e| e.to_string())?;
    Ok(canonical.as_bytes().to_vec())
}

/// Why a golden file, a map or a blessing is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoldenError {
    pub reason: &'static str,
    pub message: String,
}

impl GoldenError {
    pub(crate) fn new(reason: &'static str, message: impl fmt::Display) -> Self {
        Self {
            reason,
            message: message.to_string(),
        }
    }
}

impl fmt::Display for GoldenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.reason, self.message)
    }
}

impl std::error::Error for GoldenError {}

// ---------------------------------------------------------------------------
// The manifest
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layer {
    /// As printed; never regenerated and never edited.
    Specimen,
    /// The specimen with full identities; written by `resolve`.
    Resolved,
    /// Expected values that a test or a script reads.
    Expect,
    /// What a script hands to the program.
    Input,
    /// The field classes of the artifact.
    Fields,
}

impl Layer {
    pub const ALL: [Self; 5] = [
        Self::Specimen,
        Self::Resolved,
        Self::Expect,
        Self::Input,
        Self::Fields,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Specimen => "specimen",
            Self::Resolved => "resolved",
            Self::Expect => "expect",
            Self::Input => "input",
            Self::Fields => "fields",
        }
    }
}

/// One golden file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRow {
    pub artifact: String,
    pub layer: Layer,
    /// Relative to the golden directory, `L1/quad-tray.specimen.fbot.json`.
    pub path: String,
    pub schema: String,
    pub sha256: String,
    pub bead: String,
    pub milestone: Milestone,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    /// The comment above the first key, kept when the file is rewritten.
    header: String,
    pub files: Vec<FileRow>,
}

fn invalid(reason: &'static str) -> impl Fn(toml::TomlError) -> GoldenError {
    move |e| GoldenError::new(reason, e)
}

fn header_of(text: &str) -> String {
    text.split_inclusive('\n')
        .take_while(|line| line.starts_with('#') || line.trim().is_empty())
        .collect()
}

/// The rows of `[[key]]`; a file without one holds none.
fn rows(
    text: &str,
    schema: &str,
    keys: &[&str],
    reason: &'static str,
) -> Result<Vec<Vec<Table>>, GoldenError> {
    let doc = toml::parse(text.as_bytes()).map_err(invalid(reason))?;
    let mut top = Fields::new(doc, "top");
    let found = top.require_str("schema").map_err(invalid(reason))?;
    if found != schema {
        let message = format!("schema is `{found}`, not `{schema}`");
        return Err(top.fail(GoldenError::new(reason, message)));
    }
    let mut out = Vec::with_capacity(keys.len());
    for key in keys {
        let mut tables = Vec::new();
        for row in top
            .opt_array(key)
            .map_err(invalid(reason))?
            .unwrap_or_default()
        {
            match row.value {
                Value::Table(t) => tables.push(t),
                other => {
                    let message = format!("`{key}` holds a {}", other.type_name());
                    return Err(top.fail(GoldenError::new(reason, message)));
                }
            }
        }
        out.push(tables);
    }
    top.finish().map_err(invalid(reason))?;
    Ok(out)
}

fn strings(items: Vec<Spanned<Value>>) -> Result<Vec<String>, String> {
    items
        .into_iter()
        .map(|item| match item.value {
            Value::Str(s) => Ok(s),
            other => Err(format!("a {} where a string belongs", other.type_name())),
        })
        .collect()
}

fn is_hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn quoted(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c if u32::from(c) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn quoted_list(items: &[String]) -> String {
    let items: Vec<String> = items.iter().map(|s| quoted(s)).collect();
    format!("[{}]", items.join(", "))
}

impl Manifest {
    pub fn parse(text: &str) -> Result<Self, GoldenError> {
        const REASON: &str = "manifest-invalid";
        let mut files: Vec<FileRow> = Vec::new();
        for table in rows(text, MANIFEST_SCHEMA, &["file"], REASON)?.remove(0) {
            let mut f = Fields::new(table, "file");
            let row = Self::parse_row(&mut f).map_err(|e| f.fail(e))?;
            f.finish().map_err(invalid(REASON))?;
            if files.iter().any(|known| known.path == row.path) {
                let message = format!("{} is listed twice", row.path);
                return Err(GoldenError::new(REASON, message));
            }
            files.push(row);
        }
        Ok(Self {
            header: header_of(text),
            files,
        })
    }

    fn parse_row(f: &mut Fields) -> Result<FileRow, GoldenError> {
        let mut text = |key: &str| {
            f.require_str(key)
                .map_err(|e| GoldenError::new("manifest-invalid", e))
        };
        let path = text("path")?;
        let bad = |what: String| GoldenError::new("manifest-invalid", format!("{path}: {what}"));
        let artifact = text("artifact")?;
        let layer = text("layer")?;
        let Some(layer) = Layer::ALL.into_iter().find(|l| l.as_str() == layer) else {
            return Err(bad(format!("unknown layer `{layer}`")));
        };
        let milestone = text("milestone")?;
        let Some(milestone) = Milestone::parse(&milestone) else {
            return Err(bad(format!("`{milestone}` is not a milestone")));
        };
        let row = FileRow {
            schema: text("schema")?,
            sha256: text("sha256")?,
            bead: text("bead")?,
            artifact,
            layer,
            milestone,
            path: path.clone(),
        };
        let inside = path.strip_prefix(&format!("{}/", row.artifact));
        if !ARTIFACTS.contains(&row.artifact.as_str())
            || inside.is_none_or(|p| p.split('/').any(|part| part.is_empty() || part == ".."))
        {
            return Err(bad(format!("not a file of artifact `{}`", row.artifact)));
        }
        // `.canonical.` files, traces and bundles are expectations or inputs, and the row says which.
        let name_says = [Layer::Specimen, Layer::Resolved, Layer::Expect]
            .into_iter()
            .find(|l| path.contains(&format!(".{}.", l.as_str())))
            .or_else(|| path.ends_with(FIELDS).then_some(Layer::Fields));
        let fits = match name_says {
            Some(named) => named == layer,
            None => matches!(layer, Layer::Expect | Layer::Input),
        };
        if !fits {
            let named = name_says.map_or("expect or input", Layer::as_str);
            return Err(bad(format!(
                "the row says {}, the name says {named}",
                layer.as_str()
            )));
        }
        if !is_hex(&row.sha256, 64) {
            return Err(bad(format!("`{}` is no SHA-256", row.sha256)));
        }
        Ok(row)
    }

    #[must_use]
    pub fn render(&self) -> String {
        let mut out = format!("{}schema = {}\n", self.header, quoted(MANIFEST_SCHEMA));
        for row in &self.files {
            out.push_str(&format!(
                "\n[[file]]\nartifact = {}\nlayer = {}\npath = {}\nschema = {}\nsha256 = {}\nbead = {}\nmilestone = {}\n",
                quoted(&row.artifact),
                quoted(row.layer.as_str()),
                quoted(&row.path),
                quoted(&row.schema),
                quoted(&row.sha256),
                quoted(&row.bead),
                quoted(row.milestone.as_str()),
            ));
        }
        out
    }

    /// Artifacts with at least one file.
    #[must_use]
    pub fn artifacts(&self) -> BTreeSet<&str> {
        self.files.iter().map(|f| f.artifact.as_str()).collect()
    }
}

// ---------------------------------------------------------------------------
// The identity map
// ---------------------------------------------------------------------------

/// Who confirmed an identity, at which commit, and the SHA-256 of the log that carries it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Blessed {
    pub by: String,
    pub commit: String,
    pub log: String,
}

/// One abbreviation and what it stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    pub abbrev: String,
    pub kind: String,
    pub defined_by: String,
    pub used_by: Vec<String>,
    /// An abbreviation whose full identity has the same hexadecimal digest.
    pub same_digest_as: Option<String>,
    /// Empty until blessed.
    pub full: String,
    pub blessed: Blessed,
}

/// Kind of a row that stands for a whole string instead of an identity.
pub const PLACEHOLDER: &str = "placeholder";

impl Identity {
    #[must_use]
    pub fn is_placeholder(&self) -> bool {
        self.kind == PLACEHOLDER
    }

    /// What precedes the digits, `d:` or `split:b3:`.
    fn prefix(&self) -> Option<&str> {
        let body = self.abbrev.strip_suffix(ELLIPSIS)?;
        let at = body.rfind([':', '@'])? + 1;
        let (prefix, digits) = body.split_at(at);
        let clean = prefix
            .chars()
            .all(|c| c.is_ascii_graphic() && !matches!(c, '"' | '\\'));
        (clean && prefix.len() > 1 && (digits.is_empty() || is_hex(digits, 4))).then_some(prefix)
    }

    /// Whether `full` is an identity that this abbreviation can stand for.
    #[must_use]
    pub fn admits(&self, full: &str) -> bool {
        if self.is_placeholder() {
            return !full.is_empty() && !full.contains(ELLIPSIS);
        }
        self.prefix()
            .and_then(|prefix| full.strip_prefix(prefix))
            .is_some_and(|digest| is_hex(digest, 64))
    }

    /// A well-formed value that names nothing, for reading a specimen before it is blessed.
    fn stand_in(&self) -> String {
        match self.prefix() {
            Some(prefix) if !self.is_placeholder() => format!("{prefix}{}", "0".repeat(64)),
            _ => "placeholder".to_owned(),
        }
    }
}

/// One use of `bless`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlessingRecord {
    pub artifact: String,
    pub by: String,
    pub implemented_by: String,
    pub commit: String,
    pub log: String,
    /// Abbreviations that received a value.
    pub set: Vec<String>,
    /// Values that this blessing replaced, as `abbreviation = former identity`.
    pub replaced: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentityMap {
    header: String,
    pub rows: Vec<Identity>,
    pub blessings: Vec<BlessingRecord>,
}

impl IdentityMap {
    pub fn parse(text: &str) -> Result<Self, GoldenError> {
        const REASON: &str = "identity-map-invalid";
        let bad = |m: String| GoldenError::new(REASON, m);
        let mut tables = rows(text, IDENTITIES_SCHEMA, &["identity", "blessing"], REASON)?;
        let (blessings, identities) = (tables.remove(1), tables.remove(0));
        let mut out = Self {
            header: header_of(text),
            rows: Vec::with_capacity(identities.len()),
            blessings: Vec::with_capacity(blessings.len()),
        };
        for table in identities {
            let row = Self::parse_identity(table).map_err(bad)?;
            if let Some(known) = out.rows.iter().find(|r| r.abbrev == row.abbrev) {
                let message = format!(
                    "`{}` has the rows `{}` and `{}`",
                    row.abbrev, known.full, row.full
                );
                return Err(GoldenError::new("identity-second-value", message));
            }
            out.rows.push(row);
        }
        for table in blessings {
            out.blessings
                .push(Self::parse_blessing(table).map_err(bad)?);
        }
        out.check_rows()?;
        Ok(out)
    }

    fn parse_identity(table: Table) -> Result<Identity, String> {
        let mut f = Fields::new(table, "identity");
        let row = (|| {
            let used_by = f.require_array("used_by").map_err(|e| e.to_string())?;
            let blessed = f.require_table("blessed").map_err(|e| e.to_string())?;
            let mut b = Fields::new(blessed, "blessed");
            let blessed = Blessed {
                by: b.require_str("by").map_err(|e| e.to_string())?,
                commit: b.require_str("commit").map_err(|e| e.to_string())?,
                log: b.require_str("log").map_err(|e| e.to_string())?,
            };
            b.finish().map_err(|e| e.to_string())?;
            Ok::<_, String>(Identity {
                abbrev: f.require_str("abbrev").map_err(|e| e.to_string())?,
                kind: f.require_str("kind").map_err(|e| e.to_string())?,
                defined_by: f.require_str("defined_by").map_err(|e| e.to_string())?,
                used_by: strings(used_by)?,
                same_digest_as: f.opt_str("same_digest_as").map_err(|e| e.to_string())?,
                full: f.require_str("full").map_err(|e| e.to_string())?,
                blessed,
            })
        })()
        .map_err(|e| f.fail(e))?;
        f.finish().map_err(|e| e.to_string())?;
        Ok(row)
    }

    fn parse_blessing(table: Table) -> Result<BlessingRecord, String> {
        let mut f = Fields::new(table, "blessing");
        let row = (|| {
            let set = f.require_array("set").map_err(|e| e.to_string())?;
            let replaced = f.require_array("replaced").map_err(|e| e.to_string())?;
            Ok::<_, String>(BlessingRecord {
                artifact: f.require_str("artifact").map_err(|e| e.to_string())?,
                by: f.require_str("by").map_err(|e| e.to_string())?,
                implemented_by: f.require_str("implemented_by").map_err(|e| e.to_string())?,
                commit: f.require_str("commit").map_err(|e| e.to_string())?,
                log: f.require_str("log").map_err(|e| e.to_string())?,
                set: strings(set)?,
                replaced: strings(replaced)?,
            })
        })()
        .map_err(|e| f.fail(e))?;
        f.finish().map_err(|e| e.to_string())?;
        Ok(row)
    }

    fn check_rows(&self) -> Result<(), GoldenError> {
        let bad = |row: &Identity, what: String| {
            GoldenError::new("identity-map-invalid", format!("`{}`: {what}", row.abbrev))
        };
        for row in &self.rows {
            let artifacts = row.used_by.iter().chain([&row.defined_by]);
            if let Some(a) = artifacts
                .into_iter()
                .find(|a| !ARTIFACTS.contains(&a.as_str()))
            {
                return Err(bad(row, format!("`{a}` is no artifact")));
            }
            let shaped = if row.is_placeholder() {
                row.abbrev.contains(ELLIPSIS)
            } else {
                row.prefix().is_some()
            };
            if !shaped {
                let message = format!("`{}` is no abbreviation", row.abbrev);
                return Err(GoldenError::new("abbreviation-pattern", message));
            }
            if row.full.is_empty() {
                if row.blessed != Blessed::default() {
                    return Err(bad(row, "blessed without an identity".to_owned()));
                }
                continue;
            }
            if !row.admits(&row.full) {
                return Err(bad(row, format!("cannot stand for `{}`", row.full)));
            }
            let recorded = self.blessings.iter().any(|b| {
                b.set.contains(&row.abbrev)
                    && (&b.by, &b.commit, &b.log)
                        == (&row.blessed.by, &row.blessed.commit, &row.blessed.log)
            });
            if !recorded {
                return Err(bad(row, "no blessing record sets its identity".to_owned()));
            }
            if let Some(other) = &row.same_digest_as {
                let digest =
                    |full: &str| full.get(full.len().saturating_sub(64)..).map(str::to_owned);
                let Some(other) = self.get(other) else {
                    return Err(bad(row, format!("`{other}` is not in the map")));
                };
                if !other.full.is_empty() && digest(&other.full) != digest(&row.full) {
                    let message = format!("its digest is not that of `{}`", other.abbrev);
                    return Err(GoldenError::new(
                        "identity-second-value",
                        format!("`{}`: {message}", row.abbrev),
                    ));
                }
            }
        }
        for b in &self.blessings {
            if bless::shares_session(&b.by, &b.implemented_by) {
                let message = format!("{} was blessed by {}, who implemented it", b.artifact, b.by);
                return Err(GoldenError::new("bless-self", message));
            }
        }
        Ok(())
    }

    #[must_use]
    pub fn get(&self, abbrev: &str) -> Option<&Identity> {
        self.rows.iter().find(|r| r.abbrev == abbrev)
    }

    #[must_use]
    pub fn render(&self) -> String {
        let mut out = format!("{}schema = {}\n", self.header, quoted(IDENTITIES_SCHEMA));
        for r in &self.rows {
            out.push_str(&format!(
                "\n[[identity]]\nabbrev = {}\nkind = {}\ndefined_by = {}\nused_by = {}\n",
                quoted(&r.abbrev),
                quoted(&r.kind),
                quoted(&r.defined_by),
                quoted_list(&r.used_by),
            ));
            if let Some(other) = &r.same_digest_as {
                out.push_str(&format!("same_digest_as = {}\n", quoted(other)));
            }
            out.push_str(&format!(
                "full = {}\nblessed = {{ by = {}, commit = {}, log = {} }}\n",
                quoted(&r.full),
                quoted(&r.blessed.by),
                quoted(&r.blessed.commit),
                quoted(&r.blessed.log),
            ));
        }
        for b in &self.blessings {
            out.push_str(&format!(
                "\n[[blessing]]\nartifact = {}\nby = {}\nimplemented_by = {}\ncommit = {}\nlog = {}\nset = {}\nreplaced = {}\n",
                quoted(&b.artifact),
                quoted(&b.by),
                quoted(&b.implemented_by),
                quoted(&b.commit),
                quoted(&b.log),
                quoted_list(&b.set),
                quoted_list(&b.replaced),
            ));
        }
        out
    }

    /// Replace every abbreviation in `text` and report which ones it holds.
    ///
    /// A placeholder replaces a whole string only; a bare `…` would otherwise swallow each
    /// abbreviation that the map lacks.
    fn substitute(
        &self,
        text: &str,
        is_json: bool,
        value: impl Fn(&Identity) -> String,
    ) -> Result<(String, BTreeSet<String>), GoldenError> {
        let write = |row: &Identity| {
            let escaped = quoted(&value(row));
            let inner = &escaped[1..escaped.len() - 1];
            if is_json || inner == value(row) {
                Ok(inner.to_owned())
            } else {
                let message = format!("`{}` needs escapes that only JSON has", row.abbrev);
                Err(GoldenError::new("identity-map-invalid", message))
            }
        };
        let mut used = BTreeSet::new();
        let mut text = text.to_owned();
        let mut whole: Vec<&Identity> = self.rows.iter().filter(|r| r.is_placeholder()).collect();
        whole.sort_by_key(|r| std::cmp::Reverse(r.abbrev.len()));
        for row in whole {
            let pattern = format!("\"{}\"", row.abbrev);
            if text.contains(&pattern) {
                text = text.replace(&pattern, &format!("\"{}\"", write(row)?));
                used.insert(row.abbrev.clone());
            }
        }
        let mut out = String::with_capacity(text.len());
        let mut rest = text.as_str();
        while let Some(at) = rest.find(ELLIPSIS) {
            let (head, tail) = rest.split_at(at + ELLIPSIS.len_utf8());
            let ends_here = |r: &&Identity| {
                head.strip_suffix(r.abbrev.as_str()).is_some_and(|before| {
                    // `b3:60d3…` inside `split:b3:60d3…` is not an identity of its own.
                    !before.ends_with(|c: char| c.is_alphanumeric() || c == ':')
                })
            };
            let row = self
                .rows
                .iter()
                .filter(|r| !r.is_placeholder())
                .filter(ends_here)
                .max_by_key(|r| r.abbrev.len());
            let Some(row) = row else {
                let from = head.rfind(['"', ' ', '\n']).map_or(0, |i| i + 1);
                let message = format!("`{}` is not in the identity map", &head[from..]);
                return Err(GoldenError::new("abbreviation-unknown", message));
            };
            out.push_str(&head[..head.len() - row.abbrev.len()]);
            out.push_str(&write(row)?);
            used.insert(row.abbrev.clone());
            rest = tail;
        }
        out.push_str(rest);
        Ok((out, used))
    }
}

// ---------------------------------------------------------------------------
// The tree
// ---------------------------------------------------------------------------

/// The manifest and the map of one golden directory.
#[derive(Debug, Clone)]
pub struct Tree {
    pub manifest: Manifest,
    pub identities: IdentityMap,
}

fn read_text(dir: &Path, rel: &str) -> Result<String, GoldenError> {
    fs::read_to_string(dir.join(rel))
        .map_err(|e| GoldenError::new("golden-missing", format!("{rel}: {e}")))
}

/// Replace a file in one step, so that a reader never sees half of it.
fn write_text(dir: &Path, rel: &str, text: &str) -> Result<(), GoldenError> {
    let target = dir.join(rel);
    let part = dir.join(format!("{rel}.part"));
    fs::write(&part, text)
        .and_then(|()| fs::rename(&part, &target))
        .map_err(|e| GoldenError::new("io", format!("{rel}: {e}")))
}

/// Run the owner's reader on a document and check the schema that it names.
fn canonical(row: &FileRow, bytes: &[u8]) -> Result<Vec<u8>, GoldenError> {
    let Some((_, reader)) = READERS.iter().find(|(schema, _)| *schema == row.schema) else {
        let message = format!(
            "{}: no owner's reader is linked for `{}`",
            row.path, row.schema
        );
        return Err(GoldenError::new("reader-missing", message));
    };
    reader(bytes).map_err(|e| GoldenError::new("not-readable", format!("{}: {e}", row.path)))
}

/// What is wrong with one file or with the map.
pub type Finding = (String, GoldenError);

impl Tree {
    pub fn load(dir: &Path) -> Result<Self, GoldenError> {
        Ok(Self {
            manifest: Manifest::parse(&read_text(dir, MANIFEST)?)?,
            identities: IdentityMap::parse(&read_text(dir, IDENTITIES)?)?,
        })
    }

    fn rows<'a>(&'a self, artifact: Option<&'a str>) -> impl Iterator<Item = &'a FileRow> {
        self.manifest
            .files
            .iter()
            .filter(move |f| artifact.is_none_or(|a| a == f.artifact))
    }

    fn resolved_row(&self, specimen: &FileRow) -> Option<&FileRow> {
        let path = resolved_path(&specimen.path);
        self.manifest.files.iter().find(|f| f.path == path)
    }

    /// Check the files of one artifact or of all nine. The facts of the story are apart, in
    /// [`story::evaluate`].
    #[must_use]
    pub fn check(&self, dir: &Path, artifact: Option<&str>) -> Vec<Finding> {
        let mut found: Vec<Finding> = Vec::new();
        let mut uses: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        let mut unread: BTreeSet<&str> = BTreeSet::new();
        for row in self.rows(artifact) {
            if let Err(e) = self.check_file(dir, row, &mut uses) {
                if row.layer == Layer::Specimen && e.reason != "resolved-stale" {
                    unread.insert(row.artifact.as_str());
                }
                found.push((row.path.clone(), e));
            }
        }
        for name in unlisted(dir, artifact, &self.manifest) {
            let e = GoldenError::new("golden-unlisted", "the manifest has no row for it");
            found.push((name, e));
        }
        // A row names exactly the artifacts, apart from the defining one, whose printed text holds the
        // abbreviation. An artifact with a specimen that could not be read says nothing about that.
        let mut present = self.manifest.artifacts();
        present.retain(|a| !unread.contains(a));
        for row in &self.identities.rows {
            let mut holds = uses.get(row.abbrev.as_str()).cloned().unwrap_or_default();
            holds.retain(|a| !unread.contains(a) && *a != row.defined_by);
            let says: BTreeSet<&str> = row
                .used_by
                .iter()
                .map(String::as_str)
                .filter(|a| present.contains(a) && *a != row.defined_by)
                .filter(|a| artifact.is_none_or(|only| only == *a))
                .collect();
            if holds != says {
                let message = format!(
                    "`{}` is in {holds:?}, and the map says {says:?}",
                    row.abbrev
                );
                found.push((
                    IDENTITIES.to_owned(),
                    GoldenError::new("identity-map-invalid", message),
                ));
            }
        }
        found
    }

    fn check_file<'a>(
        &'a self,
        dir: &Path,
        row: &'a FileRow,
        uses: &mut BTreeMap<&'a str, BTreeSet<&'a str>>,
    ) -> Result<(), GoldenError> {
        let bytes = fs::read(dir.join(&row.path))
            .map_err(|e| GoldenError::new("golden-missing", format!("{}: {e}", row.path)))?;
        let actual = sha256_hex(&bytes);
        if actual != row.sha256 {
            let message = format!("{} has SHA-256 {actual}, not {}", row.path, row.sha256);
            return Err(GoldenError::new("golden-changed", message));
        }
        match row.layer {
            Layer::Specimen => {
                let text = utf8(row, &bytes)?;
                let is_json = is_json(&row.path);
                let (lenient, used) =
                    self.identities
                        .substitute(text, is_json, Identity::stand_in)?;
                canonical(row, lenient.as_bytes())?;
                let blessed = used.iter().all(|a| {
                    let known = self.identities.get(a);
                    known.is_some_and(|r| !r.full.is_empty())
                });
                for abbrev in &used {
                    if let Some(known) = self.identities.get(abbrev) {
                        uses.entry(known.abbrev.as_str())
                            .or_default()
                            .insert(row.artifact.as_str());
                    }
                }
                if blessed {
                    let (want, _) = self
                        .identities
                        .substitute(text, is_json, |r| r.full.clone())?;
                    let path = resolved_path(&row.path);
                    if self.resolved_row(row).is_none() || read_text(dir, &path)? != want {
                        let message = format!("{path} is not what `resolve` writes");
                        return Err(GoldenError::new("resolved-stale", message));
                    }
                }
                Ok(())
            }
            Layer::Resolved => {
                if let Some(at) = utf8(row, &bytes)?.find(ELLIPSIS) {
                    let message = format!("{} is abbreviated at byte {at}", row.path);
                    return Err(GoldenError::new("resolved-abbreviated", message));
                }
                let first = canonical(row, &bytes)?;
                if canonical(row, &first)? == first {
                    Ok(())
                } else {
                    let message = format!("{}: its canonical form is not canonical", row.path);
                    Err(GoldenError::new("round-trip", message))
                }
            }
            Layer::Fields => fields::FieldRules::parse(utf8(row, &bytes)?)
                .and_then(|rules| rules.check(self, dir, &row.artifact)),
            Layer::Expect | Layer::Input => Ok(()),
        }
    }

    /// Write the resolved layer from the specimens and the map, and the hashes of what it wrote into
    /// the manifest. Nothing is written while an identity that is needed is empty.
    pub fn resolve(
        &mut self,
        dir: &Path,
        artifact: Option<&str>,
    ) -> Result<Vec<String>, GoldenError> {
        let mut empty = BTreeSet::new();
        let mut out = Vec::new();
        for row in self.rows(artifact).filter(|f| f.layer == Layer::Specimen) {
            let bytes = fs::read(dir.join(&row.path))
                .map_err(|e| GoldenError::new("golden-missing", format!("{}: {e}", row.path)))?;
            if sha256_hex(&bytes) != row.sha256 {
                let message = format!("{} is not the file of the manifest", row.path);
                return Err(GoldenError::new("golden-changed", message));
            }
            let (text, used) =
                self.identities
                    .substitute(utf8(row, &bytes)?, is_json(&row.path), |r| r.full.clone())?;
            empty.extend(used.into_iter().filter(|a| {
                let known = self.identities.get(a);
                known.is_none_or(|r| r.full.is_empty())
            }));
            out.push((row.clone(), text));
        }
        if !empty.is_empty() {
            let message = format!("not blessed yet: {}", Vec::from_iter(empty).join(" "));
            return Err(GoldenError::new("identity-empty", message));
        }
        let mut written = Vec::with_capacity(out.len());
        for (specimen, text) in &out {
            canonical(specimen, text.as_bytes())?;
            written.push(resolved_path(&specimen.path));
        }
        for ((specimen, text), path) in out.into_iter().zip(&written) {
            write_text(dir, path, &text)?;
            let row = FileRow {
                layer: Layer::Resolved,
                sha256: sha256_hex(text.as_bytes()),
                path: path.clone(),
                ..specimen.clone()
            };
            let files = &mut self.manifest.files;
            if let Some(known) = files.iter_mut().find(|f| f.path == *path) {
                *known = row;
            } else {
                let at = files.iter().position(|f| f.path == specimen.path);
                files.insert(at.map_or(files.len(), |i| i + 1), row);
            }
        }
        write_text(dir, MANIFEST, &self.manifest.render())?;
        Ok(written)
    }
}

fn utf8<'a>(row: &FileRow, bytes: &'a [u8]) -> Result<&'a str, GoldenError> {
    std::str::from_utf8(bytes)
        .map_err(|e| GoldenError::new("not-readable", format!("{}: {e}", row.path)))
}

fn is_json(path: &str) -> bool {
    path.ends_with(".json")
}

fn resolved_path(specimen: &str) -> String {
    specimen.replacen(".specimen.", ".resolved.", 1)
}

/// Files of the golden directory that the manifest does not list.
fn unlisted(dir: &Path, artifact: Option<&str>, manifest: &Manifest) -> Vec<String> {
    let listed: BTreeSet<&str> = manifest.files.iter().map(|f| f.path.as_str()).collect();
    let mut found = Vec::new();
    let mut open: Vec<String> = match artifact {
        Some(a) => vec![a.to_owned()],
        None => vec![String::new()],
    };
    while let Some(rel) = open.pop() {
        let Ok(entries) = fs::read_dir(dir.join(&rel)) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = if rel.is_empty() {
                name
            } else {
                format!("{rel}/{name}")
            };
            if entry.path().is_dir() {
                open.push(path);
            } else if !listed.contains(path.as_str()) && path != MANIFEST && path != IDENTITIES {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}
