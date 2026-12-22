#![deny(unsafe_code)]

//! Stable identifier vocabulary, subsystem-to-crate map, append-only tombstone lint,
//! and citation resolver (`N00-03`, §0.3, §0.5, `INV-GAUNT-07`).
//!
//! Pure `std` + `frob_core`, determinism class D0 (every map, file walk, and violation
//! list is sorted), zero `unsafe`, prints nothing (rule L-7), never deletes files.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use frob_core::id::hash_blob;
use frob_core::registry::toml::{self, Spanned, Table, TomlError, Value};

pub const IDENTIFIERS_PATH: &str = "registries/identifiers.toml";
pub const IDENTIFIERS_SCHEMA: &str = "frob.identifiers/1";
pub const SUBSYSTEMS_PATH: &str = "registries/subsystems.toml";
pub const SUBSYSTEMS_SCHEMA: &str = "frob.subsystems/1";

/// Checked repository registries governed by the append-only and tombstone lint.
pub const CHECKED_REGISTRIES: &[&str] = &[
    "registries/gates.toml",
    "registries/refusals.toml",
    "crates/frob-conformance/registry/known_answers.toml",
    "crates/frob-conformance/registry/counterexamples.toml",
    "crates/frob-conformance/registry/controls.toml",
    "registries/formats.toml",
    "registries/verbs.toml",
];

/// Errors while loading registries or interacting with git.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdError {
    Io(String),
    Toml(String),
    Schema(String),
    GitUnavailable(String),
    GitFailed(String),
}

impl fmt::Display for IdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(m) => write!(f, "identifiers I/O error: {m}"),
            Self::Toml(m) => write!(f, "identifiers TOML error: {m}"),
            Self::Schema(m) => write!(f, "identifiers schema error: {m}"),
            Self::GitUnavailable(m) => write!(f, "identifiers git unavailable: {m}"),
            Self::GitFailed(m) => write!(f, "identifiers git error: {m}"),
        }
    }
}

impl std::error::Error for IdError {}

impl From<TomlError> for IdError {
    fn from(err: TomlError) -> Self {
        Self::Toml(err.to_string())
    }
}

/// Violation classes emitted by the `N00-03` lint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ViolationKind {
    Removed,
    Redefined,
    Reused,
    InvalidPattern,
    CrateDuplicate,
    CrateUnmapped,
    UnresolvedCitation,
}

impl ViolationKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Removed => "removed",
            Self::Redefined => "redefined",
            Self::Reused => "reused",
            Self::InvalidPattern => "invalid-pattern",
            Self::CrateDuplicate => "crate-duplicate",
            Self::CrateUnmapped => "crate-unmapped",
            Self::UnresolvedCitation => "unresolved-citation",
        }
    }
}

impl fmt::Display for ViolationKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One lint violation with deterministic ordering.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct IdViolation {
    pub kind: ViolationKind,
    pub id: String,
    pub location: String,
    pub message: String,
}

impl fmt::Display for IdViolation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}: {} [{}]: {}",
            self.location, self.id, self.kind, self.message
        )
    }
}

/// Warning emitted when a document or registry cites a tombstoned identifier.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct CitationWarning {
    pub file: String,
    pub line: usize,
    pub id: String,
    pub replaced_by: String,
}

impl fmt::Display for CitationWarning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}:{}: warning: tombstoned identifier `{}` cited (replaced_by: `{}`)",
            self.file, self.line, self.id, self.replaced_by
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeriesRow {
    pub prefix: String,
    pub meaning: String,
    pub registry: String,
    pub pattern: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TombstoneRow {
    pub id: String,
    pub retired: String,
    pub reason: String,
    pub replaced_by: String,
}

/// Parsed `registries/identifiers.toml` (`frob.identifiers/1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentifiersRegistry {
    pub schema: String,
    pub series: Vec<SeriesRow>,
    pub tombstones: BTreeMap<String, TombstoneRow>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChapterCodeUse {
    Gate,
    Open,
    Both,
}

impl ChapterCodeUse {
    fn parse(raw: &str, ctx: &str) -> Result<Self, IdError> {
        match raw {
            "gate" => Ok(Self::Gate),
            "open" => Ok(Self::Open),
            "both" => Ok(Self::Both),
            other => Err(IdError::Schema(format!(
                "{ctx}: invalid used_for `{other}` (expected gate|open|both)"
            ))),
        }
    }

    #[must_use]
    pub const fn for_gate(self) -> bool {
        matches!(self, Self::Gate | Self::Both)
    }

    #[must_use]
    pub const fn for_open(self) -> bool {
        matches!(self, Self::Open | Self::Both)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubsystemRow {
    pub name: String,
    pub context: String,
    pub crates: Vec<String>,
    pub gate_codes: Vec<String>,
    pub open_codes: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChapterCodeRow {
    pub code: String,
    pub chapter: String,
    pub used_for: ChapterCodeUse,
}

/// Parsed `registries/subsystems.toml` (`frob.subsystems/1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubsystemsRegistry {
    pub schema: String,
    pub no_subsystem: Vec<String>,
    pub admission_codes: Vec<String>,
    pub subsystems: Vec<SubsystemRow>,
    pub chapter_codes: Vec<ChapterCodeRow>,
}

/// Extracted identifier record with its defining-field digest and amendment flag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeriesRecord {
    pub id: String,
    pub registry_path: String,
    pub defining_digest: String,
    pub has_amendment: bool,
}

/// How git history was resolved for the append-only check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HistoryMode {
    /// Compared consecutive revisions or `HEAD -> working-tree`.
    Checked { pairs: Vec<(String, String)> },
    /// Single-commit repo with no parent commit and a clean working tree.
    SingleCommitSnapshot,
    /// Archive/export checkout without `.git` metadata.
    SnapshotNoGit(String),
}

/// Result of running the history-aware append-only check over a repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryCheckReport {
    pub mode: HistoryMode,
    pub violations: Vec<IdViolation>,
}

/// Citation scan results (violations plus tombstoned-citation warnings).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CitationReport {
    pub violations: Vec<IdViolation>,
    pub warnings: Vec<CitationWarning>,
    pub deferred_unregistered_count: usize,
}

struct Fields {
    map: BTreeMap<String, Spanned<Value>>,
    ctx: String,
}

impl Fields {
    fn new(tbl: Table, ctx: &str) -> Self {
        Self {
            map: tbl.into_inner(),
            ctx: ctx.to_owned(),
        }
    }

    fn require_str(&mut self, key: &str) -> Result<String, IdError> {
        let Some(sp) = self.map.remove(key) else {
            return Err(IdError::Schema(format!(
                "{}: missing required field `{key}`",
                self.ctx
            )));
        };
        match sp.value {
            Value::Str(s) => Ok(s),
            other => Err(IdError::Schema(format!(
                "{}.{key}:{}:{}: expected string, found {}",
                self.ctx,
                sp.line,
                sp.column,
                other.type_name()
            ))),
        }
    }

    fn require_non_empty_str(&mut self, key: &str) -> Result<String, IdError> {
        let s = self.require_str(key)?;
        if s.trim().is_empty() {
            return Err(IdError::Schema(format!(
                "{}.{key}: must not be empty",
                self.ctx
            )));
        }
        Ok(s)
    }

    fn require_str_array(&mut self, key: &str) -> Result<Vec<String>, IdError> {
        let Some(sp) = self.map.remove(key) else {
            return Err(IdError::Schema(format!(
                "{}: missing required array `{key}`",
                self.ctx
            )));
        };
        parse_str_array(sp, &format!("{}.{key}", self.ctx))
    }

    fn opt_str_array(&mut self, key: &str) -> Result<Option<Vec<String>>, IdError> {
        let Some(sp) = self.map.remove(key) else {
            return Ok(None);
        };
        Ok(Some(parse_str_array(sp, &format!("{}.{key}", self.ctx))?))
    }

    fn require_table_array(&mut self, key: &str) -> Result<Vec<Table>, IdError> {
        let Some(sp) = self.map.remove(key) else {
            return Err(IdError::Schema(format!(
                "{}: missing required `[[{key}]]` array",
                self.ctx
            )));
        };
        parse_table_array(sp, &format!("{}.{key}", self.ctx))
    }

    fn opt_table_array(&mut self, key: &str) -> Result<Vec<Table>, IdError> {
        let Some(sp) = self.map.remove(key) else {
            return Ok(Vec::new());
        };
        parse_table_array(sp, &format!("{}.{key}", self.ctx))
    }

    fn finish(self) -> Result<(), IdError> {
        if let Some((k, sp)) = self.map.into_iter().next() {
            return Err(IdError::Schema(format!(
                "{}:{}:{}: unknown field `{k}`",
                self.ctx, sp.line, sp.column
            )));
        }
        Ok(())
    }
}

fn parse_str_array(sp: Spanned<Value>, ctx: &str) -> Result<Vec<String>, IdError> {
    let items = match sp.value {
        Value::Array(v) => v,
        other => {
            return Err(IdError::Schema(format!(
                "{ctx}:{}:{}: expected array, found {}",
                sp.line,
                sp.column,
                other.type_name()
            )));
        }
    };
    let mut out = Vec::with_capacity(items.len());
    for (idx, item) in items.into_iter().enumerate() {
        match item.value {
            Value::Str(s) if !s.trim().is_empty() => out.push(s),
            Value::Str(_) => {
                return Err(IdError::Schema(format!(
                    "{ctx}[{idx}]: array element must not be empty"
                )));
            }
            other => {
                return Err(IdError::Schema(format!(
                    "{ctx}[{idx}]:{}:{}: expected string, found {}",
                    item.line,
                    item.column,
                    other.type_name()
                )));
            }
        }
    }
    Ok(out)
}

fn parse_table_array(sp: Spanned<Value>, ctx: &str) -> Result<Vec<Table>, IdError> {
    let items = match sp.value {
        Value::Array(v) => v,
        other => {
            return Err(IdError::Schema(format!(
                "{ctx}:{}:{}: expected array of tables, found {}",
                sp.line,
                sp.column,
                other.type_name()
            )));
        }
    };
    let mut out = Vec::with_capacity(items.len());
    for (idx, item) in items.into_iter().enumerate() {
        match item.value {
            Value::Table(t) => out.push(t),
            other => {
                return Err(IdError::Schema(format!(
                    "{ctx}[{idx}]:{}:{}: expected table, found {}",
                    item.line,
                    item.column,
                    other.type_name()
                )));
            }
        }
    }
    Ok(out)
}

fn is_iso_date(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b[0..4].iter().all(u8::is_ascii_digit)
        && b[5..7].iter().all(u8::is_ascii_digit)
        && b[8..10].iter().all(u8::is_ascii_digit)
}

impl IdentifiersRegistry {
    /// Parse `registries/identifiers.toml` from UTF-8 bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, IdError> {
        let root = toml::parse(bytes)?;
        let mut f = Fields::new(root, IDENTIFIERS_PATH);
        let schema = f.require_non_empty_str("schema")?;
        if schema != IDENTIFIERS_SCHEMA {
            return Err(IdError::Schema(format!(
                "{IDENTIFIERS_PATH}: expected schema `{IDENTIFIERS_SCHEMA}`, got `{schema}`"
            )));
        }

        let raw_series = f.require_table_array("series")?;
        let raw_tombstones = f.opt_table_array("tombstone")?;
        f.finish()?;

        let mut series = Vec::with_capacity(raw_series.len());
        let mut seen_prefixes = BTreeSet::new();
        for (idx, tbl) in raw_series.into_iter().enumerate() {
            let mut rf = Fields::new(tbl, &format!("series[{idx}]"));
            let prefix = rf.require_non_empty_str("prefix")?;
            let meaning = rf.require_non_empty_str("meaning")?;
            let registry = rf.require_non_empty_str("registry")?;
            let pattern = rf.require_non_empty_str("pattern")?;
            rf.finish()?;
            if !seen_prefixes.insert(prefix.clone()) {
                return Err(IdError::Schema(format!(
                    "{IDENTIFIERS_PATH}: duplicate series prefix `{prefix}`"
                )));
            }
            series.push(SeriesRow {
                prefix,
                meaning,
                registry,
                pattern,
            });
        }

        let mut tombstones = BTreeMap::new();
        for (idx, tbl) in raw_tombstones.into_iter().enumerate() {
            let mut tf = Fields::new(tbl, &format!("tombstone[{idx}]"));
            let id = tf.require_non_empty_str("id")?;
            let retired = tf.require_non_empty_str("retired")?;
            if !is_iso_date(&retired) {
                return Err(IdError::Schema(format!(
                    "tombstone[{idx}].retired: expected YYYY-MM-DD, got `{retired}`"
                )));
            }
            let reason = tf.require_non_empty_str("reason")?;
            let replaced_by = tf.require_str("replaced_by")?;
            tf.finish()?;
            if tombstones.contains_key(&id) {
                return Err(IdError::Schema(format!(
                    "{IDENTIFIERS_PATH}: duplicate tombstone id `{id}`"
                )));
            }
            tombstones.insert(
                id.clone(),
                TombstoneRow {
                    id,
                    retired,
                    reason,
                    replaced_by,
                },
            );
        }

        Ok(Self {
            schema,
            series,
            tombstones,
        })
    }

    /// Load `registries/identifiers.toml` from `repo_root`.
    pub fn load(repo_root: &Path) -> Result<Self, IdError> {
        let p = repo_root.join(IDENTIFIERS_PATH);
        let bytes = fs::read(&p)
            .map_err(|e| IdError::Io(format!("failed to read `{}`: {e}", p.display())))?;
        Self::from_bytes(&bytes)
    }
}

impl SubsystemsRegistry {
    /// Parse `registries/subsystems.toml` from UTF-8 bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, IdError> {
        let root = toml::parse(bytes)?;
        let mut f = Fields::new(root, SUBSYSTEMS_PATH);
        let schema = f.require_non_empty_str("schema")?;
        if schema != SUBSYSTEMS_SCHEMA {
            return Err(IdError::Schema(format!(
                "{SUBSYSTEMS_PATH}: expected schema `{SUBSYSTEMS_SCHEMA}`, got `{schema}`"
            )));
        }
        let no_subsystem = f.require_str_array("no_subsystem")?;
        let admission_codes = f.require_str_array("admission_codes")?;
        let raw_subsystems = f.require_table_array("subsystem")?;
        let raw_chapter_codes = f.require_table_array("chapter_code")?;
        f.finish()?;

        let mut subsystems = Vec::with_capacity(raw_subsystems.len());
        let mut seen_names = BTreeSet::new();
        for (idx, tbl) in raw_subsystems.into_iter().enumerate() {
            let mut sf = Fields::new(tbl, &format!("subsystem[{idx}]"));
            let name = sf.require_non_empty_str("name")?;
            let context = sf.require_non_empty_str("context")?;
            let crates = sf.require_str_array("crates")?;
            let gate_codes = sf.require_str_array("gate_codes")?;
            let open_codes = sf.opt_str_array("open_codes")?;
            sf.finish()?;
            if !seen_names.insert(name.clone()) {
                return Err(IdError::Schema(format!(
                    "{SUBSYSTEMS_PATH}: duplicate subsystem `{name}`"
                )));
            }
            subsystems.push(SubsystemRow {
                name,
                context,
                crates,
                gate_codes,
                open_codes,
            });
        }

        let mut chapter_codes = Vec::with_capacity(raw_chapter_codes.len());
        let mut seen_ch = BTreeSet::new();
        for (idx, tbl) in raw_chapter_codes.into_iter().enumerate() {
            let ctx = format!("chapter_code[{idx}]");
            let mut cf = Fields::new(tbl, &ctx);
            let code = cf.require_non_empty_str("code")?;
            let chapter = cf.require_non_empty_str("chapter")?;
            let used_for_raw = cf.require_non_empty_str("used_for")?;
            let used_for = ChapterCodeUse::parse(&used_for_raw, &ctx)?;
            cf.finish()?;
            if !seen_ch.insert(code.clone()) {
                return Err(IdError::Schema(format!(
                    "{SUBSYSTEMS_PATH}: duplicate chapter code `{code}`"
                )));
            }
            chapter_codes.push(ChapterCodeRow {
                code,
                chapter,
                used_for,
            });
        }

        Ok(Self {
            schema,
            no_subsystem,
            admission_codes,
            subsystems,
            chapter_codes,
        })
    }

    /// Load `registries/subsystems.toml` from `repo_root`.
    pub fn load(repo_root: &Path) -> Result<Self, IdError> {
        let p = repo_root.join(SUBSYSTEMS_PATH);
        let bytes = fs::read(&p)
            .map_err(|e| IdError::Io(format!("failed to read `{}`: {e}", p.display())))?;
        Self::from_bytes(&bytes)
    }

    /// All valid `GATE-<CODE>-NN` / `GATE-PROG-SCHEDULE` codes (29 plan codes + `PROG` = 30).
    #[must_use]
    pub fn gate_codes(&self) -> BTreeSet<String> {
        let mut set = BTreeSet::new();
        for s in &self.subsystems {
            for c in &s.gate_codes {
                set.insert(c.clone());
            }
        }
        for ch in &self.chapter_codes {
            if ch.used_for.for_gate() {
                set.insert(ch.code.clone());
            }
        }
        set
    }

    /// All valid `OPEN-<CODE>-N` codes (31 in the plan: 25 subsystem open codes + 6 chapter codes).
    #[must_use]
    pub fn open_question_codes(&self) -> BTreeSet<String> {
        let mut set = BTreeSet::new();
        for s in &self.subsystems {
            let codes = s.open_codes.as_deref().unwrap_or(&s.gate_codes);
            for c in codes {
                set.insert(c.clone());
            }
        }
        for ch in &self.chapter_codes {
            if ch.used_for.for_open() {
                set.insert(ch.code.clone());
            }
        }
        set
    }

    /// All valid `INT-<FOUNDATION>-NN` foundation codes.
    #[must_use]
    pub fn admission_code_set(&self) -> BTreeSet<String> {
        self.admission_codes.iter().cloned().collect()
    }

    /// Validate that no crate appears in two subsystems (or both a subsystem and `no_subsystem`),
    /// returning a map from crate package name to owning subsystem (or `"<no-subsystem>"`).
    pub fn crate_ownership_map(&self) -> Result<BTreeMap<String, String>, Vec<IdViolation>> {
        let mut map: BTreeMap<String, String> = BTreeMap::new();
        let mut violations = Vec::new();

        for cr in &self.no_subsystem {
            let pkg = normalize_crate_key(cr);
            if let Some(prev) = map.insert(pkg.clone(), "<no-subsystem>".to_owned()) {
                violations.push(IdViolation {
                    kind: ViolationKind::CrateDuplicate,
                    id: pkg,
                    location: SUBSYSTEMS_PATH.to_owned(),
                    message: format!("crate appears in both `{prev}` and `no_subsystem`"),
                });
            }
        }

        for sub in &self.subsystems {
            for cr in &sub.crates {
                if cr.ends_with('/') {
                    continue;
                }
                let pkg = normalize_crate_key(cr);
                if let Some(prev) = map.insert(pkg.clone(), sub.name.clone()) {
                    violations.push(IdViolation {
                        kind: ViolationKind::CrateDuplicate,
                        id: pkg,
                        location: SUBSYSTEMS_PATH.to_owned(),
                        message: format!("crate appears in both `{prev}` and `{}`", sub.name),
                    });
                }
            }
        }

        if violations.is_empty() {
            Ok(map)
        } else {
            violations.sort();
            Err(violations)
        }
    }
}

fn normalize_crate_key(entry: &str) -> String {
    entry.rsplit('/').next().unwrap_or(entry).to_owned()
}

/// Validate a single identifier against the `N00-03` series patterns and `subsystems` tables.
pub fn validate_identifier(id: &str, subsystems: &SubsystemsRegistry) -> Result<(), String> {
    if let Some(rest) = id.strip_prefix("GATE-") {
        if id == "GATE-PROG-SCHEDULE" {
            if subsystems.gate_codes().contains("PROG") {
                return Ok(());
            }
            return Err("GATE-PROG-SCHEDULE requires chapter code PROG for gates".to_owned());
        }
        let Some((code, num)) = rest.split_once('-') else {
            return Err(format!("gate `{id}` must match GATE-<CODE>-NN"));
        };
        if !is_all_upper(code) {
            return Err(format!("gate `{id}` has invalid subsystem code `{code}`"));
        }
        if !subsystems.gate_codes().contains(code) {
            return Err(format!(
                "gate code `{code}` in `{id}` is not registered for gates in {SUBSYSTEMS_PATH}"
            ));
        }
        if !is_exact_digits(num, 2) {
            return Err(format!(
                "gate `{id}` suffix `{num}` must be two digits (only GATE-PROG-SCHEDULE admits a name)"
            ));
        }
        return Ok(());
    }

    if let Some(rest) = id.strip_prefix("OPEN-") {
        let Some((code, num)) = rest.split_once('-') else {
            return Err(format!("open question `{id}` must match OPEN-<CODE>-N"));
        };
        if !is_all_upper(code) || !subsystems.open_question_codes().contains(code) {
            return Err(format!(
                "open-question code `{code}` in `{id}` is not registered for open questions in {SUBSYSTEMS_PATH}"
            ));
        }
        if num.is_empty() || !num.bytes().all(|b| b.is_ascii_digit()) {
            return Err(format!(
                "open question `{id}` suffix `{num}` must be decimal digits"
            ));
        }
        return Ok(());
    }

    if let Some(rest) = id.strip_prefix("INT-") {
        let Some((code, num)) = rest.split_once('-') else {
            return Err(format!(
                "admission gate `{id}` must match INT-<FOUNDATION>-NN"
            ));
        };
        if !subsystems.admission_code_set().contains(code) {
            return Err(format!(
                "admission gate foundation code `{code}` in `{id}` is not in admission_codes"
            ));
        }
        if !is_exact_digits(num, 2) {
            return Err(format!(
                "admission gate `{id}` suffix `{num}` must be two digits"
            ));
        }
        return Ok(());
    }

    if let Some(rest) = id.strip_prefix("KILL-") {
        if rest.is_empty()
            || !rest
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'-')
        {
            return Err(format!("kill gate `{id}` must match KILL-[A-Z0-9-]+"));
        }
        return Ok(());
    }

    if let Some(rest) = id.strip_prefix("NC-") {
        if !is_exact_digits(rest, 4) {
            return Err(format!(
                "negative control `{id}` must have exactly four digits (`NC-nnnn`)"
            ));
        }
        return Ok(());
    }

    if let Some(rest) = id.strip_prefix("DC-") {
        if !is_exact_digits(rest, 2) {
            return Err(format!(
                "decision core `{id}` must have exactly two digits (`DC-NN`)"
            ));
        }
        return Ok(());
    }

    if let Some(rest) = id.strip_prefix("FROB-REF-") {
        let bytes = rest.as_bytes();
        let valid = (bytes.len() == 3 || bytes.len() == 4)
            && matches!(bytes[0], b'1'..=b'9')
            && bytes.iter().all(u8::is_ascii_digit);
        if !valid {
            return Err(format!(
                "refusal code `{id}` must match FROB-REF-[1-9][0-9]{{2,3}} (ADR-NUM-refusal-8xx)"
            ));
        }
        return Ok(());
    }

    if let Some(rest) = id.strip_prefix("KA-") {
        let valid = is_exact_digits(rest, 3)
            || (rest.len() >= 4
                && matches!(rest.as_bytes()[0], b'1'..=b'9')
                && rest.bytes().all(|b| b.is_ascii_digit()));
        if !valid {
            return Err(format!(
                "known answer `{id}` must have three digits (`KA-nnn`) or four-plus digits without leading zero (`KA-1000+`)"
            ));
        }
        return Ok(());
    }

    if let Some(rest) = id.strip_prefix("CX-") {
        if !is_exact_digits(rest, 3) {
            return Err(format!(
                "counterexample `{id}` must have exactly three digits (`CX-nnn`)"
            ));
        }
        return Ok(());
    }

    if let Some(rest) = id.strip_prefix("FMT-") {
        if rest.is_empty()
            || !rest
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'-')
        {
            return Err(format!("format id `{id}` must match FMT-[A-Z0-9-]+"));
        }
        return Ok(());
    }

    if let Some(rest) = id.strip_prefix("FD-") {
        if rest.is_empty()
            || !rest
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        {
            return Err(format!("foundation id `{id}` must match FD-[A-Z0-9]+"));
        }
        return Ok(());
    }

    if let Some(rest) = id.strip_prefix("INV-").or_else(|| id.strip_prefix("PO-")) {
        let Some((code, num)) = rest.split_once('-') else {
            return Err(format!("identifier `{id}` must match <PREFIX>-<CODE>-NN"));
        };
        if !is_all_upper(code) || !is_exact_digits(num, 2) {
            return Err(format!(
                "identifier `{id}` must match <PREFIX>-[A-Z]+-[0-9]{{2}}"
            ));
        }
        return Ok(());
    }

    // Verb identifier (`cluster.verb` or root operator verb like `doctor`).
    if is_valid_verb_name(id) {
        return Ok(());
    }

    Err(format!("unrecognized or malformed identifier `{id}`"))
}

fn is_all_upper(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_uppercase())
}

fn is_exact_digits(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| b.is_ascii_digit())
}

fn is_valid_verb_name(s: &str) -> bool {
    if s.is_empty() {
        return false;
    }
    for seg in s.split('.') {
        let mut bytes = seg.bytes();
        let Some(first) = bytes.next() else {
            return false;
        };
        if !first.is_ascii_lowercase() {
            return false;
        }
        if !bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') {
            return false;
        }
    }
    true
}

/// Extract identifier records with defining-field digests from a checked registry file's bytes.
pub fn extract_registry_records(
    registry_path: &str,
    bytes: &[u8],
) -> Result<BTreeMap<String, SeriesRecord>, IdError> {
    let root = toml::parse(bytes)?;

    let (array_keys, id_key, defining_keys): (&[&str], &str, Option<&[&str]>) = match registry_path
    {
        "registries/gates.toml" => (
            &["gate"],
            "id",
            Some(&["claim", "claim_id", "section", "threshold", "milestone"]),
        ),
        "registries/refusals.toml" => (&["refusal"], "code", Some(&["meaning", "exit", "retry"])),
        "crates/frob-conformance/registry/known_answers.toml" => {
            (&["known_answer", "ka", "entry"], "id", None)
        }
        "crates/frob-conformance/registry/counterexamples.toml" => {
            (&["counterexample", "cx", "entry"], "id", None)
        }
        "crates/frob-conformance/registry/controls.toml" => (
            &["control"],
            "id",
            Some(&["seed", "gate", "kind", "target", "defect", "expect"]),
        ),
        "registries/formats.toml" => (
            &["format"],
            "id",
            Some(&["extension", "schema", "owner", "encoding"]),
        ),
        "registries/verbs.toml" => (
            &["verb"],
            "name",
            Some(&["cluster", "kind", "input_schema", "output_schema"]),
        ),
        other => {
            return Err(IdError::Schema(format!(
                "unsupported checked registry path `{other}`"
            )));
        }
    };

    let mut records = BTreeMap::new();
    for &arr_key in array_keys {
        let Some(val) = root.get(arr_key) else {
            continue;
        };
        let Value::Array(items) = val else {
            return Err(IdError::Schema(format!(
                "{registry_path}: `{arr_key}` must be an array of tables"
            )));
        };
        for item in items {
            let Value::Table(tbl) = &item.value else {
                continue;
            };
            let Some(Value::Str(id)) = tbl.get(id_key) else {
                continue;
            };
            if id.is_empty()
                && matches!(
                    registry_path,
                    "crates/frob-conformance/registry/known_answers.toml"
                        | "crates/frob-conformance/registry/counterexamples.toml"
                )
                && matches!(tbl.get("slug"), Some(Value::Str(s)) if !s.trim().is_empty())
            {
                // Unnumbered provisional-slug row (N38a-12 / N38b-05): exempt from
                // numbered-series pattern checks until its owning chapter block lands.
                continue;
            }
            let has_amendment = table_has_amendment(tbl);
            let row_keys = if registry_path == "registries/gates.toml" && claim_id_follows_row(tbl)
            {
                Some(GATE_KEYS_WITHOUT_CLAIM_ID)
            } else {
                defining_keys
            };
            let defining_digest = compute_defining_digest(tbl, id_key, row_keys);
            records.insert(
                id.clone(),
                SeriesRecord {
                    id: id.clone(),
                    registry_path: registry_path.to_owned(),
                    defining_digest,
                    has_amendment,
                },
            );
        }
    }
    Ok(records)
}

/// The defining fields of a gate whose `claim_id` follows from the row.
const GATE_KEYS_WITHOUT_CLAIM_ID: &[&str] = &["claim", "section", "threshold", "milestone"];

/// A gate's `claim_id` adds nothing to its definition when it is a placeholder (the gate's
/// own id), the invariant [`crate::register::claim_ids::DEFINING_RULES`] names for it, or the
/// `ClaimId` derived from the row (`RC2-08`). The claim, section, threshold and milestone then
/// define the gate, and filling in the derived id is not a redefinition. Any other value
/// binds the gate to a claim of its own and stays a defining field.
fn claim_id_follows_row(tbl: &Table) -> bool {
    use crate::register::claim_ids::{defining_rule, derive};
    let text = |key: &str| tbl.get(key).and_then(Value::as_str).unwrap_or_default();
    let (id, claim_id) = (text("id"), text("claim_id"));
    if claim_id.is_empty() {
        return false;
    }
    if claim_id == id || defining_rule(id) == Some(claim_id) {
        return true;
    }
    let tiers: Vec<&str> = tbl
        .get("tier")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(|t| t.value.as_str()).collect())
        .unwrap_or_default();
    derive(id, text("claim"), text("threshold"), &tiers).as_deref() == Ok(claim_id)
}

fn table_has_amendment(tbl: &Table) -> bool {
    for key in ["amendment", "amended", "amendment_note", "amendments"] {
        if let Some(val) = tbl.get(key) {
            match val {
                Value::Str(s) if !s.trim().is_empty() => return true,
                Value::Array(arr) if !arr.is_empty() => return true,
                Value::Table(t) if !t.is_empty() => return true,
                _ => {}
            }
        }
    }
    false
}

fn compute_defining_digest(tbl: &Table, id_key: &str, explicit_keys: Option<&[&str]>) -> String {
    let mut buf = String::new();
    match explicit_keys {
        Some(keys) => {
            let mut sorted: Vec<&str> = keys.to_vec();
            sorted.sort_unstable();
            for k in sorted {
                buf.push_str(k);
                buf.push('=');
                if let Some(val) = tbl.get(k) {
                    write_canonical_value(val, &mut buf);
                } else {
                    buf.push_str("<absent>");
                }
                buf.push('\n');
            }
        }
        None => {
            for (k, sp) in tbl.iter() {
                if k == id_key
                    || matches!(
                        k.as_str(),
                        "amendment" | "amended" | "amendment_note" | "amendments"
                    )
                {
                    continue;
                }
                buf.push_str(k);
                buf.push('=');
                match (k.as_str(), &sp.value) {
                    // `control.nc` lists the registered controls that realize the stated control. The
                    // seeder keeps it current, so it links the row to its controls and does not define it.
                    ("control", Value::Table(control)) => {
                        write_canonical_table(control, &["nc"], &mut buf);
                    }
                    (_, value) => write_canonical_value(value, &mut buf),
                }
                buf.push('\n');
            }
        }
    }
    hash_blob(buf.as_bytes()).to_hex()
}

fn write_canonical_value(v: &Value, out: &mut String) {
    match v {
        Value::Str(s) => {
            out.push('"');
            for ch in s.chars() {
                match ch {
                    '\\' => out.push_str("\\\\"),
                    '"' => out.push_str("\\\""),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    c => out.push(c),
                }
            }
            out.push('"');
        }
        Value::Int(i) => out.push_str(&i.to_string()),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Array(arr) => {
            out.push('[');
            for (idx, item) in arr.iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                write_canonical_value(&item.value, out);
            }
            out.push(']');
        }
        Value::Table(tbl) => write_canonical_table(tbl, &[], out),
    }
}

fn write_canonical_table(tbl: &Table, skip: &[&str], out: &mut String) {
    out.push('{');
    let kept = tbl.iter().filter(|(k, _)| !skip.contains(&k.as_str()));
    for (idx, (k, sp)) in kept.enumerate() {
        if idx > 0 {
            out.push(',');
        }
        out.push_str(k);
        out.push('=');
        write_canonical_value(&sp.value, out);
    }
    out.push('}');
}

/// Compare `base` and `current` identifier sets for one registry using `tombstones` and
/// `subsystems`. Enforces `removed`, `redefined`, `reused`, and pattern/code rules.
#[must_use]
pub fn diff_records(
    registry_path: &str,
    base: &BTreeMap<String, SeriesRecord>,
    current: &BTreeMap<String, SeriesRecord>,
    tombstones: &BTreeMap<String, TombstoneRow>,
    subsystems: &SubsystemsRegistry,
    compare_digests: bool,
) -> Vec<IdViolation> {
    let mut violations = Vec::new();

    for id in base.keys() {
        if !current.contains_key(id) && !tombstones.contains_key(id) {
            violations.push(IdViolation {
                kind: ViolationKind::Removed,
                id: id.clone(),
                location: registry_path.to_owned(),
                message: format!(
                    "identifier `{id}` was removed from `{registry_path}` without a tombstone in {IDENTIFIERS_PATH}"
                ),
            });
        }
    }

    for (id, cur_rec) in current {
        if let Err(msg) = validate_identifier(id, subsystems) {
            violations.push(IdViolation {
                kind: ViolationKind::InvalidPattern,
                id: id.clone(),
                location: registry_path.to_owned(),
                message: msg,
            });
        }
        if let Some(base_rec) = base.get(id) {
            if compare_digests
                && base_rec.defining_digest != cur_rec.defining_digest
                && !cur_rec.has_amendment
            {
                violations.push(IdViolation {
                    kind: ViolationKind::Redefined,
                    id: id.clone(),
                    location: registry_path.to_owned(),
                    message: format!(
                        "defining fields of `{id}` changed in `{registry_path}` without an amendment note"
                    ),
                });
            }
        } else if let Some(tomb) = tombstones.get(id) {
            violations.push(IdViolation {
                kind: ViolationKind::Reused,
                id: id.clone(),
                location: registry_path.to_owned(),
                message: format!(
                    "tombstoned identifier `{id}` (retired {}) was reintroduced in `{registry_path}`",
                    tomb.retired
                ),
            });
        }
    }

    violations.sort();
    violations
}

/// Run the history-aware append-only check over `repo_root`.
///
/// Base selection (`N00-03` step 2a):
/// - If `since_rev` (`FROB_IDS_SINCE`) is `Some(rev)`, checks every consecutive commit pair
///   from `rev` to `HEAD`, plus `HEAD -> WORKTREE` if any checked registry has uncommitted edits.
/// - Otherwise compares `HEAD -> WORKTREE` when any checked registry (or `identifiers.toml`)
///   has uncommitted edits, else `HEAD~1 -> HEAD`.
/// - On archive checkouts without `.git`, returns `Ok(HistoryCheckReport { mode: SnapshotNoGit(_), .. })`
///   after validating all current identifiers and tombstone non-overlap.
pub fn check_repo_history(
    repo_root: &Path,
    since_rev: Option<&str>,
    subsystems: &SubsystemsRegistry,
) -> Result<HistoryCheckReport, IdError> {
    let cur_ids = IdentifiersRegistry::load(repo_root)?;
    let mut violations = Vec::new();

    // Always validate current snapshot records against patterns and tombstones.
    let mut cur_map: BTreeMap<String, BTreeMap<String, SeriesRecord>> = BTreeMap::new();
    for &reg_path in CHECKED_REGISTRIES {
        let abs = repo_root.join(reg_path);
        if !abs.is_file() {
            continue;
        }
        let bytes = fs::read(&abs)
            .map_err(|e| IdError::Io(format!("failed to read `{}`: {e}", abs.display())))?;
        let recs = extract_registry_records(reg_path, &bytes)?;
        for id in recs.keys() {
            if let Err(msg) = validate_identifier(id, subsystems) {
                violations.push(IdViolation {
                    kind: ViolationKind::InvalidPattern,
                    id: id.clone(),
                    location: reg_path.to_owned(),
                    message: msg,
                });
            }
            if let Some(tomb) = cur_ids.tombstones.get(id) {
                violations.push(IdViolation {
                    kind: ViolationKind::Reused,
                    id: id.clone(),
                    location: reg_path.to_owned(),
                    message: format!(
                        "tombstoned identifier `{id}` (retired {}) is present in `{reg_path}`",
                        tomb.retired
                    ),
                });
            }
        }
        cur_map.insert(reg_path.to_owned(), recs);
    }

    // Check git repository root explicitly (no silent fail-open).
    let top = Command::new("git")
        .current_dir(repo_root)
        .args(["--no-optional-locks", "rev-parse", "--show-toplevel"])
        .output()
        .map_err(|e| IdError::GitUnavailable(format!("cannot spawn git: {e}")))?;
    if !top.status.success() {
        let stderr = String::from_utf8_lossy(&top.stderr).trim().to_owned();
        violations.sort();
        violations.dedup();
        return Ok(HistoryCheckReport {
            mode: HistoryMode::SnapshotNoGit(format!(
                "`{}` is not a git repository ({stderr})",
                repo_root.display()
            )),
            violations,
        });
    }
    let top_str = String::from_utf8_lossy(&top.stdout).trim().to_owned();
    let canon_root = fs::canonicalize(repo_root).unwrap_or_else(|_| repo_root.to_path_buf());
    let canon_top = fs::canonicalize(&top_str).unwrap_or_else(|_| PathBuf::from(&top_str));
    if canon_top != canon_root {
        violations.sort();
        violations.dedup();
        return Ok(HistoryCheckReport {
            mode: HistoryMode::SnapshotNoGit(format!(
                "`{}` is not a git repository root (ancestor at `{top_str}`)",
                repo_root.display()
            )),
            violations,
        });
    }

    let head_ok = git_output(repo_root, &["rev-parse", "--verify", "--quiet", "HEAD"])?;
    if !head_ok.status.success() {
        return Err(IdError::GitFailed(
            "repository has no HEAD commit".to_owned(),
        ));
    }

    let dirty = worktree_has_registry_changes(repo_root)?;
    let mut pairs: Vec<(String, String)> = Vec::new();

    if let Some(since) = since_rev {
        let verify_since = git_output(repo_root, &["rev-parse", "--verify", "--quiet", since])?;
        if !verify_since.status.success() {
            return Err(IdError::GitFailed(format!(
                "FROB_IDS_SINCE revision `{since}` does not resolve in repository"
            )));
        }
        let rev_list = git_output(
            repo_root,
            &["rev-list", "--reverse", &format!("{since}..HEAD")],
        )?;
        if !rev_list.status.success() {
            return Err(IdError::GitFailed(format!(
                "git rev-list {since}..HEAD failed: {}",
                String::from_utf8_lossy(&rev_list.stderr).trim()
            )));
        }
        let mut prev = String::from_utf8_lossy(&verify_since.stdout)
            .trim()
            .to_owned();
        for line in String::from_utf8_lossy(&rev_list.stdout).lines() {
            let commit = line.trim();
            if commit.is_empty() {
                continue;
            }
            pairs.push((prev, commit.to_owned()));
            prev = commit.to_owned();
        }
        if dirty {
            pairs.push(("HEAD".to_owned(), "WORKTREE".to_owned()));
        }
    } else if dirty {
        pairs.push(("HEAD".to_owned(), "WORKTREE".to_owned()));
    } else {
        let parent_ok = git_output(repo_root, &["rev-parse", "--verify", "--quiet", "HEAD~1"])?;
        if !parent_ok.status.success() {
            violations.sort();
            violations.dedup();
            return Ok(HistoryCheckReport {
                mode: HistoryMode::SingleCommitSnapshot,
                violations,
            });
        }
        pairs.push(("HEAD~1".to_owned(), "HEAD".to_owned()));
    }

    for (base_rev, new_rev) in &pairs {
        let new_tombstones = if new_rev == "WORKTREE" {
            cur_ids.tombstones.clone()
        } else {
            match load_file_from_git(repo_root, new_rev, IDENTIFIERS_PATH)? {
                Some(bytes) => IdentifiersRegistry::from_bytes(&bytes)?.tombstones,
                None => cur_ids.tombstones.clone(),
            }
        };

        for &reg_path in CHECKED_REGISTRIES {
            let base_recs = match load_file_from_git(repo_root, base_rev, reg_path)? {
                Some(bytes) => extract_registry_records(reg_path, &bytes)?,
                None => BTreeMap::new(),
            };
            let new_recs = if new_rev == "WORKTREE" {
                cur_map.get(reg_path).cloned().unwrap_or_default()
            } else {
                match load_file_from_git(repo_root, new_rev, reg_path)? {
                    Some(bytes) => extract_registry_records(reg_path, &bytes)?,
                    None => BTreeMap::new(),
                }
            };
            violations.extend(diff_records(
                reg_path,
                &base_recs,
                &new_recs,
                &new_tombstones,
                subsystems,
                true,
            ));
        }
    }

    violations.sort();
    violations.dedup();
    Ok(HistoryCheckReport {
        mode: HistoryMode::Checked { pairs },
        violations,
    })
}

fn git_output(repo_root: &Path, args: &[&str]) -> Result<std::process::Output, IdError> {
    let mut cmd = Command::new("git");
    cmd.current_dir(repo_root).arg("--no-optional-locks");
    cmd.args(args);
    cmd.output()
        .map_err(|e| IdError::GitFailed(format!("git {args:?} spawn failed: {e}")))
}

fn worktree_has_registry_changes(repo_root: &Path) -> Result<bool, IdError> {
    let mut args = vec![
        "status",
        "--porcelain",
        "--",
        IDENTIFIERS_PATH,
        SUBSYSTEMS_PATH,
    ];
    args.extend_from_slice(CHECKED_REGISTRIES);
    let out = git_output(repo_root, &args)?;
    if !out.status.success() {
        return Err(IdError::GitFailed(format!(
            "git status failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(!String::from_utf8_lossy(&out.stdout).trim().is_empty())
}

fn load_file_from_git(
    repo_root: &Path,
    rev: &str,
    rel_path: &str,
) -> Result<Option<Vec<u8>>, IdError> {
    let ls = git_output(repo_root, &["ls-tree", "--name-only", rev, "--", rel_path])?;
    if !ls.status.success() {
        return Err(IdError::GitFailed(format!(
            "git ls-tree {rev} -- {rel_path} failed: {}",
            String::from_utf8_lossy(&ls.stderr).trim()
        )));
    }
    if String::from_utf8_lossy(&ls.stdout).trim().is_empty() {
        return Ok(None);
    }
    let spec = format!("{rev}:{rel_path}");
    let show = git_output(repo_root, &["show", &spec])?;
    if !show.status.success() {
        return Err(IdError::GitFailed(format!(
            "git show {spec} failed: {}",
            String::from_utf8_lossy(&show.stderr).trim()
        )));
    }
    Ok(Some(show.stdout))
}

/// Check that every workspace member crate in `repo_root/Cargo.toml` maps to exactly one
/// subsystem in `subsystems` (or `no_subsystem`).
pub fn check_workspace_crate_map(
    repo_root: &Path,
    subsystems: &SubsystemsRegistry,
) -> Result<Vec<IdViolation>, IdError> {
    let mut violations = Vec::new();
    let ownership = match subsystems.crate_ownership_map() {
        Ok(m) => m,
        Err(dups) => {
            violations.extend(dups);
            BTreeMap::new()
        }
    };

    let member_crates = discover_workspace_member_crates(repo_root)?;
    if !ownership.is_empty() {
        for (crate_name, manifest_rel) in member_crates {
            if !ownership.contains_key(&crate_name) {
                violations.push(IdViolation {
                    kind: ViolationKind::CrateUnmapped,
                    id: crate_name.clone(),
                    location: manifest_rel,
                    message: format!(
                        "workspace crate `{crate_name}` is missing from {SUBSYSTEMS_PATH}"
                    ),
                });
            }
        }
    }
    violations.sort();
    Ok(violations)
}

/// Discover `(package_name, manifest_rel_path)` pairs for every workspace member in root `Cargo.toml`.
pub fn discover_workspace_member_crates(
    repo_root: &Path,
) -> Result<Vec<(String, String)>, IdError> {
    let cargo_path = repo_root.join("Cargo.toml");
    let raw = fs::read_to_string(&cargo_path)
        .map_err(|e| IdError::Io(format!("failed to read `{}`: {e}", cargo_path.display())))?;
    let members = parse_workspace_members(&raw);
    let temp_dir = std::env::temp_dir();
    let canon_root = fs::canonicalize(repo_root).unwrap_or_else(|_| repo_root.to_path_buf());
    let skip_tmp = {
        let canon_td = fs::canonicalize(&temp_dir).unwrap_or_else(|_| temp_dir.clone());
        if canon_td.starts_with(&canon_root) && canon_td != canon_root {
            Some(canon_td)
        } else {
            None
        }
    };

    let mut out = Vec::new();
    for entry in members {
        if let Some(prefix) = entry.strip_suffix("/*") {
            let parent = repo_root.join(prefix);
            let Ok(rd) = fs::read_dir(&parent) else {
                continue;
            };
            let mut subdirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
            subdirs.sort();
            for sub in subdirs {
                let name = sub.file_name().and_then(|s| s.to_str()).unwrap_or("");
                if !sub.is_dir() || name.starts_with('.') || name == "target" {
                    continue;
                }
                if let Some(ref skip) = skip_tmp
                    && (sub == *skip || fs::canonicalize(&sub).map(|c| c == *skip).unwrap_or(false))
                {
                    continue;
                }
                let mf = sub.join("Cargo.toml");
                if mf.is_file() {
                    let pkg = parse_package_name(&mf)?;
                    let rel = mf
                        .strip_prefix(repo_root)
                        .unwrap_or(&mf)
                        .to_string_lossy()
                        .replace('\\', "/");
                    out.push((pkg, rel));
                }
            }
        } else {
            let mf = repo_root.join(&entry).join("Cargo.toml");
            if mf.is_file() {
                let pkg = parse_package_name(&mf)?;
                let rel = mf
                    .strip_prefix(repo_root)
                    .unwrap_or(&mf)
                    .to_string_lossy()
                    .replace('\\', "/");
                out.push((pkg, rel));
            }
        }
    }
    out.sort();
    Ok(out)
}

fn parse_workspace_members(cargo_toml: &str) -> Vec<String> {
    let mut in_workspace = false;
    let mut in_members = false;
    let mut out = Vec::new();
    for raw_line in cargo_toml.lines() {
        let line = strip_toml_comment(raw_line).trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && !in_members {
            in_workspace = line == "[workspace]";
            continue;
        }
        if !in_workspace {
            continue;
        }
        if !in_members {
            if let Some(rest) = line.strip_prefix("members") {
                let rest = rest.trim_start();
                if let Some(after_eq) = rest.strip_prefix('=') {
                    let rhs = after_eq.trim();
                    if let Some(inside) = rhs.strip_prefix('[') {
                        in_members = true;
                        collect_quoted_strings(inside, &mut out);
                        if inside.contains(']') {
                            in_members = false;
                        }
                    }
                }
            }
        } else {
            collect_quoted_strings(line, &mut out);
            if line.contains(']') {
                in_members = false;
            }
        }
    }
    out
}

fn parse_package_name(manifest: &Path) -> Result<String, IdError> {
    let raw = fs::read_to_string(manifest)
        .map_err(|e| IdError::Io(format!("failed to read `{}`: {e}", manifest.display())))?;
    let mut in_package = false;
    for raw_line in raw.lines() {
        let line = strip_toml_comment(raw_line).trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') {
            in_package = line == "[package]";
            continue;
        }
        if in_package
            && let Some(rest) = line.strip_prefix("name")
            && let Some(after_eq) = rest.trim_start().strip_prefix('=')
        {
            let mut vals = Vec::new();
            collect_quoted_strings(after_eq, &mut vals);
            if let Some(name) = vals.into_iter().next() {
                return Ok(name);
            }
        }
    }
    Err(IdError::Schema(format!(
        "`{}` missing [package] name",
        manifest.display()
    )))
}

fn strip_toml_comment(line: &str) -> &str {
    let mut in_str = false;
    let mut esc = false;
    for (i, ch) in line.char_indices() {
        if esc {
            esc = false;
            continue;
        }
        if in_str {
            if ch == '\\' {
                esc = true;
            } else if ch == '"' {
                in_str = false;
            }
        } else if ch == '"' {
            in_str = true;
        } else if ch == '#' {
            return &line[..i];
        }
    }
    line
}

fn collect_quoted_strings(text: &str, out: &mut Vec<String>) {
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '"' {
            let mut buf = String::new();
            while let Some(nc) = chars.next() {
                if nc == '"' {
                    break;
                }
                if nc == '\\'
                    && let Some(e) = chars.next()
                {
                    buf.push(e);
                    continue;
                }
                buf.push(nc);
            }
            if !buf.is_empty() {
                out.push(buf);
            }
        }
    }
}

/// Which citation families must resolve strictly against repository registries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CitationStrictness {
    /// Every cited `GATE-`, `INT-`, `FROB-REF-`, `NC-`, `FMT-`, `KA-`, `CX-`, `FD-`
    /// token MUST resolve in its registry or tombstone list.
    AllSeries,
    /// Strict resolution on M0-complete series (`FMT-`, `NC-`, `FD-`) plus strict pattern
    /// and subsystem-code validation across all series; forward M1+ gate/refusal/KA/CX
    /// citations not yet entered in M0 seed registries are counted honestly in
    /// `deferred_unregistered_count`.
    M0SeedRepos,
}

/// Scan `docs/`, `crates/*/CONTRACT.md`, and `registries/` for identifier citations.
///
/// Always skips hidden/dot directories (`.git`, `.rch-tmp`, ...), `target/`, and
/// `std::env::temp_dir()` whenever it resolves to a proper subdirectory of `repo_root`.
pub fn scan_citations(
    repo_root: &Path,
    ids_reg: &IdentifiersRegistry,
    subsystems: &SubsystemsRegistry,
    strictness: CitationStrictness,
) -> Result<CitationReport, IdError> {
    let registered = load_registered_id_sets(repo_root)?;
    let files = collect_citation_scan_files(repo_root);
    let mut violations = Vec::new();
    let mut warnings = Vec::new();
    let mut deferred_unregistered_count = 0usize;

    for (rel, abs) in files {
        // `registries/identifiers.toml` defines series syntax patterns and retired
        // tombstones (validated strictly by `IdentifiersRegistry::load`), not
        // document citations.
        if rel == IDENTIFIERS_PATH {
            continue;
        }
        let Ok(content) = fs::read_to_string(&abs) else {
            continue;
        };

        for (idx, raw_line) in content.lines().enumerate() {
            let lineno = idx + 1;
            let trimmed = raw_line.trim();
            // Skip pure TOML comment lines in registry files (prose notes like held requests).
            if rel.ends_with(".toml") && trimmed.starts_with('#') {
                continue;
            }

            for token in extract_candidate_tokens(raw_line) {
                let Some(series_key) = classify_citation_token(token) else {
                    continue;
                };

                // Skip template/placeholder tokens containing lowercase or generic `NN`/`nnn`/`SUBSYS`.
                if is_placeholder_token(token) {
                    continue;
                }

                // 1. Tombstone check always produces a warning with `replaced_by`.
                if let Some(tomb) = ids_reg.tombstones.get(token) {
                    warnings.push(CitationWarning {
                        file: rel.clone(),
                        line: lineno,
                        id: token.to_owned(),
                        replaced_by: tomb.replaced_by.clone(),
                    });
                    continue;
                }

                // 2. Pattern & subsystem/chapter code validation always runs.
                if let Err(msg) = validate_identifier(token, subsystems) {
                    violations.push(IdViolation {
                        kind: ViolationKind::InvalidPattern,
                        id: token.to_owned(),
                        location: format!("{rel}:{lineno}"),
                        message: msg,
                    });
                    continue;
                }

                // 3. Registry resolution check.
                let must_resolve = match strictness {
                    CitationStrictness::AllSeries => true,
                    CitationStrictness::M0SeedRepos => {
                        matches!(series_key, "FMT" | "NC" | "FD")
                    }
                };

                let is_registered = registered
                    .get(series_key)
                    .is_some_and(|set| set.contains(token));
                if !is_registered {
                    if must_resolve {
                        violations.push(IdViolation {
                            kind: ViolationKind::UnresolvedCitation,
                            id: token.to_owned(),
                            location: format!("{rel}:{lineno}"),
                            message: format!(
                                "unresolved citation `{token}` at {rel}:{lineno} (not in registry or tombstones)"
                            ),
                        });
                    } else {
                        deferred_unregistered_count += 1;
                    }
                }
            }
        }
    }

    violations.sort();
    violations.dedup();
    warnings.sort();
    warnings.dedup();
    Ok(CitationReport {
        violations,
        warnings,
        deferred_unregistered_count,
    })
}

fn load_registered_id_sets(
    repo_root: &Path,
) -> Result<BTreeMap<&'static str, BTreeSet<String>>, IdError> {
    let mut sets: BTreeMap<&'static str, BTreeSet<String>> = BTreeMap::new();
    for key in [
        "GATE", "INT", "KILL", "FROB-REF", "NC", "FMT", "KA", "CX", "FD",
    ] {
        sets.insert(key, BTreeSet::new());
    }

    for &reg_path in CHECKED_REGISTRIES {
        let abs = repo_root.join(reg_path);
        if !abs.is_file() {
            continue;
        }
        let bytes = fs::read(&abs)
            .map_err(|e| IdError::Io(format!("failed to read `{}`: {e}", abs.display())))?;
        let recs = extract_registry_records(reg_path, &bytes)?;
        for id in recs.into_keys() {
            if let Some(series_key) = classify_citation_token(&id)
                && let Some(set) = sets.get_mut(series_key)
            {
                set.insert(id);
            }
        }
    }

    // Foundation IDs from franken-stack.lock (`FD-*`).
    let lock_path = repo_root.join("franken-stack.lock");
    if lock_path.is_file() {
        let bytes = fs::read(&lock_path)
            .map_err(|e| IdError::Io(format!("failed to read `{}`: {e}", lock_path.display())))?;
        if let Ok(root) = toml::parse(&bytes)
            && let Some(Value::Array(items)) = root.get("foundation")
        {
            for item in items {
                if let Value::Table(tbl) = &item.value
                    && let Some(Value::Str(id)) = tbl.get("id")
                    && let Some(set) = sets.get_mut("FD")
                {
                    set.insert(id.clone());
                }
            }
        }
    }

    Ok(sets)
}

fn collect_citation_scan_files(repo_root: &Path) -> Vec<(String, PathBuf)> {
    let temp_dir = std::env::temp_dir();
    let canon_root = fs::canonicalize(repo_root).unwrap_or_else(|_| repo_root.to_path_buf());
    let skip_tmp = {
        let canon_td = fs::canonicalize(&temp_dir).unwrap_or_else(|_| temp_dir.clone());
        if canon_td.starts_with(&canon_root) && canon_td != canon_root {
            Some(canon_td)
        } else {
            None
        }
    };

    let mut out = Vec::new();
    for dir_name in ["docs", "registries"] {
        let dir = repo_root.join(dir_name);
        if dir.is_dir() {
            walk_scan_dir(repo_root, &dir, skip_tmp.as_deref(), &mut out);
        }
    }

    // Also include `crates/*/CONTRACT.md`.
    let crates_dir = repo_root.join("crates");
    if let Ok(rd) = fs::read_dir(&crates_dir) {
        let mut subdirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        subdirs.sort();
        for sub in subdirs {
            let name = sub.file_name().and_then(|s| s.to_str()).unwrap_or("");
            if !sub.is_dir() || name.starts_with('.') || name == "target" {
                continue;
            }
            let contract = sub.join("CONTRACT.md");
            if contract.is_file() {
                let rel = contract
                    .strip_prefix(repo_root)
                    .unwrap_or(&contract)
                    .to_string_lossy()
                    .replace('\\', "/");
                out.push((rel, contract));
            }
        }
    }

    out.sort();
    out
}

fn walk_scan_dir(
    root: &Path,
    dir: &Path,
    skip_tmp: Option<&Path>,
    out: &mut Vec<(String, PathBuf)>,
) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
        let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if path.is_dir() {
            if name.starts_with('.') || matches!(name, "target" | "planning" | "toml-test") {
                continue;
            }
            if let Some(skip) = skip_tmp
                && (path == skip || fs::canonicalize(&path).map(|c| c == skip).unwrap_or(false))
            {
                continue;
            }
            walk_scan_dir(root, &path, skip_tmp, out);
        } else if path.is_file() && (name.ends_with(".md") || name.ends_with(".toml")) {
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            out.push((rel, path));
        }
    }
}

fn extract_candidate_tokens(line: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let bytes = line.as_bytes();
    let mut i = 0usize;
    let mut in_angle = false;
    while i < bytes.len() {
        if bytes[i] == b'<' {
            in_angle = true;
            i += 1;
            continue;
        }
        if bytes[i] == b'>' {
            in_angle = false;
            i += 1;
            continue;
        }
        if is_token_byte(bytes[i]) {
            let start = i;
            while i < bytes.len() && is_token_byte(bytes[i]) {
                i += 1;
            }
            if !in_angle {
                let tok = line[start..i].trim_matches('-');
                if !tok.is_empty() {
                    out.push(tok);
                }
            }
        } else {
            i += 1;
        }
    }
    out
}

fn is_token_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'-'
}

fn classify_citation_token(token: &str) -> Option<&'static str> {
    if token.starts_with("GATE-") && token.len() > 5 {
        Some("GATE")
    } else if token.starts_with("FROB-REF-") && token.len() > 9 {
        Some("FROB-REF")
    } else if token.starts_with("NC-")
        && token.len() > 3
        && token[3..].bytes().all(|b| b.is_ascii_digit())
    {
        Some("NC")
    } else if token.starts_with("FMT-") && token.len() > 4 {
        Some("FMT")
    } else if token.starts_with("KA-")
        && token.len() > 3
        && token[3..].bytes().all(|b| b.is_ascii_digit())
    {
        Some("KA")
    } else if token.starts_with("CX-")
        && token.len() > 3
        && token[3..].bytes().all(|b| b.is_ascii_digit())
    {
        Some("CX")
    } else if token.starts_with("FD-")
        && token.len() > 3
        && token[3..]
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
    {
        Some("FD")
    } else {
        None
    }
}

fn is_placeholder_token(token: &str) -> bool {
    if token.bytes().any(|b| b.is_ascii_lowercase()) {
        return true;
    }
    matches!(
        token,
        "GATE-SUBSYS-NN"
            | "GATE-CODE-NN"
            | "GATE-X-NN"
            | "GATE-GAUNT-NN"
            | "FMT-NAME"
            | "FROB-REF-NNN"
            | "FD-NAME"
    ) || token.ends_with("-NN")
        || token.ends_with("-NNN")
        || token.ends_with("-NNNN")
}
