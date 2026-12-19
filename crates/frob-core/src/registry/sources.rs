#![deny(unsafe_code)]

//! Source register loader (`registries/sources.toml`, `NAB-09`, Appendix H).
//!
//! Enforces schema `frob.sources/1`, reading-mark strength ordering (`P > S = F > R > M > U`),
//! merge rule with audit exception, append-only re-read digest integrity (`[history]`),
//! tombstone non-reuse, local-repo locator discipline (round-4 note #1), and fail-closed
//! `reread_before_gate` evaluation.
//!
//! Determinism class D0; zero `unsafe`; zero stdout/stderr printing (rule L-7); pure `std` +
//! `fs-blake3`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::Path;

use crate::canon::{self, CanonError, Canonical, Value as CanonValue};
use crate::registry::toml::{self, Fields, Spanned, Table, TomlError, Value};

/// Required `schema` header of `registries/sources.toml`.
pub const SOURCES_SCHEMA: &str = "frob.sources/1";

/// Exact closed field names of a `[[source]]` record (matches `sources.schema.json`).
pub const SOURCE_FIELDS: &[&str] = &[
    "id",
    "kind",
    "topic",
    "title",
    "locator",
    "repo",
    "role",
    "commit",
    "version",
    "read_on",
    "licence",
    "licence_verified",
    "unlocated",
    "locator_derived",
    "group",
    "context_only",
    "cited_in",
    "scripts_retained",
    "revisions",
    "cited_revision",
    "limits",
    "reading",
    "reread",
];

/// Raw reading mark recorded in `[[source.reading]]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadingMark {
    P,
    S,
    F,
    R,
    M,
    U,
}

impl ReadingMark {
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "P" => Some(Self::P),
            "S" => Some(Self::S),
            "F" => Some(Self::F),
            "R" => Some(Self::R),
            "M" => Some(Self::M),
            "U" => Some(Self::U),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::P => "P",
            Self::S => "S",
            Self::F => "F",
            Self::R => "R",
            Self::M => "M",
            Self::U => "U",
        }
    }

    /// Map raw mark to its effective mark (`F` is treated as `S`).
    #[must_use]
    pub const fn effective(self) -> EffectiveMark {
        match self {
            Self::P => EffectiveMark::P,
            Self::S | Self::F => EffectiveMark::S,
            Self::R => EffectiveMark::R,
            Self::M => EffectiveMark::M,
            Self::U => EffectiveMark::U,
        }
    }
}

/// Effective reading mark after folding `F` -> `S`, ordered strongest (`P`) to weakest (`U`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EffectiveMark {
    P,
    S,
    R,
    M,
    U,
}

impl EffectiveMark {
    /// All five effective marks in canonical strength order (strongest first).
    pub const ALL: &[Self] = &[Self::P, Self::S, Self::R, Self::M, Self::U];

    /// Strength rank: `0` is strongest (`P`), `4` is weakest (`U`).
    #[must_use]
    pub const fn weakness_rank(self) -> u8 {
        match self {
            Self::P => 0,
            Self::S => 1,
            Self::R => 2,
            Self::M => 3,
            Self::U => 4,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::P => "P",
            Self::S => "S",
            Self::R => "R",
            Self::M => "M",
            Self::U => "U",
        }
    }

    /// Return the weaker of `self` and `other`.
    #[must_use]
    pub const fn weaker(self, other: Self) -> Self {
        if self.weakness_rank() >= other.weakness_rank() {
            self
        } else {
            other
        }
    }
}

/// Convenience helper matching `NAB-09` step 2 (`F` is treated as `S`).
#[must_use]
pub const fn effective_mark(mark: ReadingMark) -> EffectiveMark {
    mark.effective()
}

/// Mark-merge rule (`NAB-09` step 4): returns the weaker of `a` and `b`,
/// except that when `covers` matches any entry in `audited_figures` it returns `P`.
#[must_use]
pub fn merge_marks(
    a: ReadingMark,
    b: ReadingMark,
    covers: &str,
    audited_figures: &[&str],
) -> EffectiveMark {
    let covers_lc = covers.to_lowercase();
    if audited_figures
        .iter()
        .any(|fig| !fig.trim().is_empty() && covers_lc.contains(&fig.trim().to_lowercase()))
    {
        return EffectiveMark::P;
    }
    a.effective().weaker(b.effective())
}

/// Closed source kind taxonomy (`NAB-09` step 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SourceKind {
    Local,
    Public,
    Reference,
    PlanCheck,
    Machine,
    PlanningRecord,
}

impl SourceKind {
    pub const ALL: &[Self] = &[
        Self::Local,
        Self::Public,
        Self::Reference,
        Self::PlanCheck,
        Self::Machine,
        Self::PlanningRecord,
    ];

    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "local" => Some(Self::Local),
            "public" => Some(Self::Public),
            "reference" => Some(Self::Reference),
            "plan-check" => Some(Self::PlanCheck),
            "machine" => Some(Self::Machine),
            "planning-record" => Some(Self::PlanningRecord),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Public => "public",
            Self::Reference => "reference",
            Self::PlanCheck => "plan-check",
            Self::Machine => "machine",
            Self::PlanningRecord => "planning-record",
        }
    }
}

/// Extraction method of a typed figure in `[[source.reading]].figures`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FigureHow {
    RawText,
    FigureByEye,
    Derived,
    Executed,
}

impl FigureHow {
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "raw-text" => Some(Self::RawText),
            "figure-by-eye" => Some(Self::FigureByEye),
            "derived" => Some(Self::Derived),
            "executed" => Some(Self::Executed),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RawText => "raw-text",
            Self::FigureByEye => "figure-by-eye",
            Self::Derived => "derived",
            Self::Executed => "executed",
        }
    }
}

/// Typed numerical figure recorded on a reading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceFigure {
    pub name: String,
    pub value: String,
    pub unit: String,
    pub hardware: String,
    pub how: FigureHow,
    pub uncertainty: String,
}

/// One revision entry on an archive `planning-record` (`SRC-REC-05`, `NAB-15`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveRevision {
    pub commit: String,
    pub bytes: u64,
    pub sha256: String,
    pub entries: u64,
}

/// Outcome of an append-only `[[source.reread]]` entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RereadResult {
    Confirmed,
    Corrected,
    NotFound,
    Changed,
}

impl RereadResult {
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "confirmed" => Some(Self::Confirmed),
            "corrected" => Some(Self::Corrected),
            "not-found" => Some(Self::NotFound),
            "changed" => Some(Self::Changed),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Confirmed => "confirmed",
            Self::Corrected => "corrected",
            Self::NotFound => "not-found",
            Self::Changed => "changed",
        }
    }
}

/// One append-only re-read record on a source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RereadEntry {
    pub date: String,
    pub session: String,
    pub at_version: String,
    pub result: RereadResult,
    pub note: String,
    pub record: String,
}

struct CanonicalReread<'a> {
    source_id: &'a str,
    entry: &'a RereadEntry,
}

impl Canonical for CanonicalReread<'_> {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("at_version", &self.entry.at_version)?;
            o.str("date", &self.entry.date)?;
            o.str("note", &self.entry.note)?;
            o.str("record", &self.entry.record)?;
            o.str("result", self.entry.result.as_str())?;
            o.str("session", &self.entry.session)?;
            o.str("source_id", self.source_id)?;
            Ok(())
        })
    }
}

/// Compute the deterministic D0 BLAKE3 hex digest of one `[[source.reread]]` entry
/// for `[history].reread_digests` (`NAB-09` step 1 & 3).
#[must_use]
pub fn reread_digest(source_id: &str, entry: &RereadEntry) -> String {
    let term = CanonicalReread { source_id, entry };
    let bytes = canon::to_canonical(&term).map_or_else(|_| Vec::new(), |b| b.into_bytes());
    let mut h = fs_blake3::Blake3::new();
    h.update(b"frob.sources.reread/1\0");
    h.update(&bytes);
    h.finalize().to_hex()
}

/// One reading attached to a source (`[[source.reading]]`), with derived citability flags.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reading {
    pub mark: ReadingMark,
    pub version: String,
    pub covers: String,
    pub supports: Vec<String>,
    pub figures: Vec<SourceFigure>,
    /// Derived: `F` folded to `S`.
    pub effective_mark: EffectiveMark,
    /// Derived: true iff this reading may be cited by a gate without a further reading.
    pub may_cite_without_reading: bool,
    /// Derived: logical negation of `may_cite_without_reading`.
    pub reread_before_gate: bool,
}

/// One validated `[[source]]` record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceRecord {
    pub id: String,
    pub kind: SourceKind,
    pub topic: String,
    pub title: String,
    pub locator: String,
    pub repo: String,
    pub role: String,
    pub commit: String,
    pub version: String,
    pub read_on: String,
    pub licence: String,
    pub licence_verified: bool,
    pub unlocated: bool,
    pub locator_derived: bool,
    pub group: String,
    pub context_only: bool,
    pub cited_in: Vec<String>,
    pub scripts_retained: bool,
    pub revisions: Vec<ArchiveRevision>,
    pub cited_revision: String,
    pub limits: Vec<String>,
    pub readings: Vec<Reading>,
    pub rereads: Vec<RereadEntry>,
    /// Derived: weakest effective mark over `readings`.
    pub weakest_mark: EffectiveMark,
}

impl SourceRecord {
    /// Find readings whose `covers` or figure names match `subject` (case-insensitive) and
    /// report whether at least one matching reading is citable without further reading.
    ///
    /// Returns `None` if no reading covers `subject`.
    #[must_use]
    pub fn reading_for_subject(&self, subject: &str) -> Option<&Reading> {
        let needle = subject.trim().to_lowercase();
        if needle.is_empty() {
            return None;
        }
        self.readings.iter().find(|r| {
            r.covers.to_lowercase().contains(&needle)
                || r.figures
                    .iter()
                    .any(|f| f.name.to_lowercase().contains(&needle))
        })
    }
}

/// Status of an `[[unverified]]` statement (`NV-nn`, `NAB-14`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnverifiedStatus {
    Unverified,
    Measured,
    Read,
    Withdrawn,
}

impl UnverifiedStatus {
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "unverified" => Some(Self::Unverified),
            "measured" => Some(Self::Measured),
            "read" => Some(Self::Read),
            "withdrawn" => Some(Self::Withdrawn),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unverified => "unverified",
            Self::Measured => "measured",
            Self::Read => "read",
            Self::Withdrawn => "withdrawn",
        }
    }
}

/// One `[[unverified]]` record (`NV-nn`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnverifiedRecord {
    pub id: String,
    pub statement: String,
    pub why: String,
    pub measured_by: Vec<String>,
    pub status: UnverifiedStatus,
    pub record: String,
}

/// One `[[tombstone]]` record retiring a source id forever.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TombstoneRecord {
    pub id: String,
    pub reason: String,
}

/// External re-run status of a `plan-check` source supplied by `N38a-10` / `NAB-10`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanCheckStatus {
    NotRun,
    Reproduced,
    Differs,
}

/// Caller-supplied runtime context for derived citability rules (`NAB-09` step 2).
///
/// Defaults are fail-closed: no plan-check status (`NotRun`) and no stack-lock commits.
#[derive(Default)]
pub struct LoadOptions<'a> {
    pub plan_check_status: Option<&'a dyn Fn(&str) -> PlanCheckStatus>,
    pub stack_lock_commits: BTreeMap<String, String>,
}

/// Typed error code emitted by the source register loader (`NAB-09` step 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceErrorCode {
    Io,
    Schema,
    DuplicateId,
    NoReading,
    BadMark,
    UnlocatedWithoutFlag,
    LocalPathMissingRepo,
    UnverifiedStatusWithoutRecord,
    RereadEdited,
    IdReused,
}

impl SourceErrorCode {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Io => "src.io",
            Self::Schema => "src.schema",
            Self::DuplicateId => "src.duplicate-id",
            Self::NoReading => "src.no-reading",
            Self::BadMark => "src.bad-mark",
            Self::UnlocatedWithoutFlag => "src.unlocated-without-flag",
            Self::LocalPathMissingRepo => "src.local-path-missing-repo",
            Self::UnverifiedStatusWithoutRecord => "src.unverified-status-without-record",
            Self::RereadEdited => "src.reread-edited",
            Self::IdReused => "src.id-reused",
        }
    }
}

/// Typed error returned by [`load`], [`load_with_options`], [`parse_bytes`], and [`parse_str`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceRegistryError {
    pub code: SourceErrorCode,
    pub path: String,
    pub detail: String,
}

impl SourceRegistryError {
    fn new(code: SourceErrorCode, path: &str, detail: impl Into<String>) -> Self {
        Self {
            code,
            path: path.to_owned(),
            detail: detail.into(),
        }
    }

    fn schema(path: &str, detail: impl Into<String>) -> Self {
        Self::new(SourceErrorCode::Schema, path, detail)
    }

    #[must_use]
    pub const fn code_str(&self) -> &'static str {
        self.code.as_str()
    }
}

impl fmt::Display for SourceRegistryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}] {}: {}", self.code.as_str(), self.path, self.detail)
    }
}

impl std::error::Error for SourceRegistryError {}

/// Loaded, validated source register (`frob.sources/1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceRegister {
    pub read_on_default: String,
    pub local_root: String,
    pub sources: Vec<SourceRecord>,
    pub unverified: Vec<UnverifiedRecord>,
    pub tombstones: Vec<TombstoneRecord>,
    pub reread_digests: Vec<String>,
    by_id: BTreeMap<String, usize>,
}

impl SourceRegister {
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&SourceRecord> {
        self.by_id.get(id).map(|&i| &self.sources[i])
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.sources.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.sources.is_empty()
    }
}

fn is_valid_source_id(id: &str) -> bool {
    let Some(rest) = id.strip_prefix("SRC-") else {
        return false;
    };
    let Some((cat, num)) = rest.split_once('-') else {
        return false;
    };
    matches!(cat, "LOC" | "PUB" | "REF" | "CHK" | "MACH" | "REC")
        && num.len() >= 2
        && num.bytes().all(|b| b.is_ascii_digit())
}

fn is_valid_nv_id(id: &str) -> bool {
    let Some(num) = id.strip_prefix("NV-") else {
        return false;
    };
    num.len() >= 2 && num.bytes().all(|b| b.is_ascii_digit())
}

fn is_valid_iso_date(s: &str) -> bool {
    let b = s.as_bytes();
    if !(b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b[0..4].iter().all(u8::is_ascii_digit)
        && b[5..7].iter().all(u8::is_ascii_digit)
        && b[8..10].iter().all(u8::is_ascii_digit))
    {
        return false;
    }
    let Ok(year) = s[0..4].parse::<u32>() else {
        return false;
    };
    let Ok(month) = s[5..7].parse::<u32>() else {
        return false;
    };
    let Ok(day) = s[8..10].parse::<u32>() else {
        return false;
    };
    let leap = (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400);
    let max_day = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if leap {
                29
            } else {
                28
            }
        }
        _ => return false,
    };
    (1..=max_day).contains(&day)
}

fn is_valid_local_role(s: &str) -> bool {
    matches!(
        s,
        "" | "linked-candidate" | "document" | "build-fact" | "defect-report" | "pattern"
    )
}

fn is_valid_reference_group(s: &str) -> bool {
    matches!(
        s,
        "" | "carried" | "mission-and-synthesis" | "numerics" | "scene-and-sensing" | "control"
    )
}

fn parse_str_array(
    items: Option<Vec<Spanned<Value>>>,
    field: &str,
    file: &str,
) -> Result<Vec<String>, SourceRegistryError> {
    let Some(items) = items else {
        return Ok(Vec::new());
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let Some(s) = item.value.as_str() else {
            return Err(SourceRegistryError::schema(
                file,
                format!(
                    "{}:{}: `{field}` array elements must be strings",
                    item.line, item.column
                ),
            ));
        };
        if s.trim().is_empty() {
            return Err(SourceRegistryError::schema(
                file,
                format!(
                    "{}:{}: `{field}` array elements must be non-empty",
                    item.line, item.column
                ),
            ));
        }
        out.push(s.to_owned());
    }
    Ok(out)
}

fn parse_revisions(
    items: Option<Vec<Spanned<Value>>>,
    file: &str,
    source_id: &str,
) -> Result<Vec<ArchiveRevision>, SourceRegistryError> {
    let Some(items) = items else {
        return Ok(Vec::new());
    };
    let mut out = Vec::with_capacity(items.len());
    for (idx, item) in items.into_iter().enumerate() {
        let Value::Table(tbl) = item.value else {
            return Err(SourceRegistryError::schema(
                file,
                format!("source `{source_id}`: revisions[{idx}] must be a table"),
            ));
        };
        let mut f = Fields::new(tbl, format!("{source_id}.revisions[{idx}]"));
        let commit = f
            .require_str("commit")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?;
        let bytes_i = f
            .require_int("bytes")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?;
        let sha256 = f
            .require_str("sha256")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?;
        let entries_i = f
            .opt_int("entries")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?
            .unwrap_or(0);
        f.finish()
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?;
        let bytes = u64::try_from(bytes_i).map_err(|_| {
            SourceRegistryError::schema(
                file,
                format!("source `{source_id}`: revisions[{idx}].bytes must be >= 0"),
            )
        })?;
        let entries = u64::try_from(entries_i).map_err(|_| {
            SourceRegistryError::schema(
                file,
                format!("source `{source_id}`: revisions[{idx}].entries must be >= 0"),
            )
        })?;
        if commit.trim().is_empty() || sha256.trim().is_empty() {
            return Err(SourceRegistryError::schema(
                file,
                format!(
                    "source `{source_id}`: revisions[{idx}] commit and sha256 must be non-empty"
                ),
            ));
        }
        out.push(ArchiveRevision {
            commit,
            bytes,
            sha256,
            entries,
        });
    }
    Ok(out)
}

fn parse_figures(
    items: Option<Vec<Spanned<Value>>>,
    file: &str,
    source_id: &str,
) -> Result<Vec<SourceFigure>, SourceRegistryError> {
    let Some(items) = items else {
        return Ok(Vec::new());
    };
    let mut out = Vec::with_capacity(items.len());
    for (idx, item) in items.into_iter().enumerate() {
        let Value::Table(tbl) = item.value else {
            return Err(SourceRegistryError::schema(
                file,
                format!("source `{source_id}`: figures[{idx}] must be a table"),
            ));
        };
        let mut f = Fields::new(tbl, format!("{source_id}.figures[{idx}]"));
        let name = f
            .require_str("name")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?;
        let value = f
            .require_str("value")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?;
        let unit = f
            .opt_str("unit")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?
            .unwrap_or_default();
        let hardware = f
            .opt_str("hardware")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?
            .unwrap_or_default();
        let how_str = f
            .require_str("how")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?;
        let uncertainty = f
            .opt_str("uncertainty")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?
            .unwrap_or_default();
        f.finish()
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?;
        let Some(how) = FigureHow::parse(&how_str) else {
            return Err(SourceRegistryError::schema(
                file,
                format!("source `{source_id}`: figures[{idx}] invalid `how = \"{how_str}\"`"),
            ));
        };
        if name.trim().is_empty() {
            return Err(SourceRegistryError::schema(
                file,
                format!("source `{source_id}`: figures[{idx}] name must be non-empty"),
            ));
        }
        out.push(SourceFigure {
            name,
            value,
            unit,
            hardware,
            how,
            uncertainty,
        });
    }
    Ok(out)
}

fn parse_rereads(
    items: Option<Vec<Spanned<Value>>>,
    file: &str,
    source_id: &str,
) -> Result<Vec<RereadEntry>, SourceRegistryError> {
    let Some(items) = items else {
        return Ok(Vec::new());
    };
    let mut out = Vec::with_capacity(items.len());
    for (idx, item) in items.into_iter().enumerate() {
        let Value::Table(tbl) = item.value else {
            return Err(SourceRegistryError::schema(
                file,
                format!("source `{source_id}`: reread[{idx}] must be a table"),
            ));
        };
        let mut f = Fields::new(tbl, format!("{source_id}.reread[{idx}]"));
        let date = f
            .opt_str("date")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?
            .unwrap_or_default();
        let session = f
            .opt_str("session")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?
            .unwrap_or_default();
        let at_version = f
            .opt_str("at_version")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?
            .unwrap_or_default();
        let result_str = f
            .require_str("result")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?;
        let note = f
            .opt_str("note")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?
            .unwrap_or_default();
        let record = f
            .opt_str("record")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?
            .unwrap_or_default();
        f.finish()
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?;
        let Some(result) = RereadResult::parse(&result_str) else {
            return Err(SourceRegistryError::schema(
                file,
                format!("source `{source_id}`: reread[{idx}] invalid `result = \"{result_str}\"`"),
            ));
        };
        out.push(RereadEntry {
            date,
            session,
            at_version,
            result,
            note,
            record,
        });
    }
    Ok(out)
}

fn compute_may_cite(
    kind: SourceKind,
    id: &str,
    repo: &str,
    mark: ReadingMark,
    rereads: &[RereadEntry],
    opts: &LoadOptions<'_>,
) -> bool {
    match kind {
        SourceKind::PlanCheck => {
            let status = opts
                .plan_check_status
                .map_or(PlanCheckStatus::NotRun, |f| f(id));
            status == PlanCheckStatus::Reproduced
        }
        SourceKind::Local => {
            let Some(lock_commit) = opts.stack_lock_commits.get(repo).filter(|c| !c.is_empty())
            else {
                return false;
            };
            // Latest reread entry at the stack-lock commit decides whether the reading is confirmed.
            let latest_at_lock = rereads
                .iter()
                .rev()
                .find(|r| r.at_version.trim() == lock_commit.as_str());
            matches!(
                latest_at_lock.map(|r| r.result),
                Some(RereadResult::Confirmed)
            )
        }
        SourceKind::Public
        | SourceKind::Reference
        | SourceKind::Machine
        | SourceKind::PlanningRecord => {
            if let Some(last) = rereads.last() {
                match last.result {
                    RereadResult::Confirmed => {
                        mark == ReadingMark::P || !last.at_version.trim().is_empty()
                    }
                    RereadResult::Corrected | RereadResult::NotFound | RereadResult::Changed => {
                        false
                    }
                }
            } else {
                mark == ReadingMark::P
            }
        }
    }
}

fn parse_history(tbl: Option<Table>, file: &str) -> Result<Vec<String>, SourceRegistryError> {
    let Some(tbl) = tbl else {
        return Ok(Vec::new());
    };
    let mut f = Fields::new(tbl, "history");
    let raw = f
        .opt_array("reread_digests")
        .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?;
    f.finish()
        .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?;
    parse_str_array(raw, "history.reread_digests", file)
}

/// Load and validate `registries/sources.toml` with fail-closed defaults.
pub fn load(path: &Path) -> Result<SourceRegister, SourceRegistryError> {
    load_with_options(path, &LoadOptions::default())
}

/// Load and validate `registries/sources.toml` with caller-supplied ledger & stack-lock context.
pub fn load_with_options(
    path: &Path,
    opts: &LoadOptions<'_>,
) -> Result<SourceRegister, SourceRegistryError> {
    let display = path.display().to_string();
    let bytes = fs::read(path).map_err(|e| {
        SourceRegistryError::new(SourceErrorCode::Io, &display, format!("read: {e}"))
    })?;
    parse_bytes(&bytes, &display, opts)
}

/// Parse and validate `frob.sources/1` from UTF-8 TOML text.
pub fn parse_str(
    input: &str,
    file: &str,
    opts: &LoadOptions<'_>,
) -> Result<SourceRegister, SourceRegistryError> {
    parse_bytes(input.as_bytes(), file, opts)
}

/// Parse and validate `frob.sources/1` from raw TOML bytes.
pub fn parse_bytes(
    bytes: &[u8],
    file: &str,
    opts: &LoadOptions<'_>,
) -> Result<SourceRegister, SourceRegistryError> {
    let root = toml::parse(bytes)
        .map_err(|e: TomlError| SourceRegistryError::schema(file, e.to_string()))?;
    let mut rf = Fields::new(root, "root");
    let schema = rf
        .require_str("schema")
        .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?;
    let read_on_default = rf
        .require_str("read_on_default")
        .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?;
    let local_root = rf
        .require_str("local_root")
        .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?;
    let raw_sources = rf
        .opt_array("source")
        .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?
        .unwrap_or_default();
    let raw_unverified = rf
        .opt_array("unverified")
        .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?
        .unwrap_or_default();
    let raw_tombstones = rf
        .opt_array("tombstone")
        .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?
        .unwrap_or_default();
    let raw_history = rf
        .opt_table("history")
        .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?;
    rf.finish()
        .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?;

    if schema != SOURCES_SCHEMA {
        return Err(SourceRegistryError::schema(
            file,
            format!("expected schema `{SOURCES_SCHEMA}`, got `{schema}`"),
        ));
    }
    if !is_valid_iso_date(&read_on_default) {
        return Err(SourceRegistryError::schema(
            file,
            format!("invalid `read_on_default` date `{read_on_default}`"),
        ));
    }
    if local_root.trim().is_empty() {
        return Err(SourceRegistryError::schema(
            file,
            "`local_root` must be non-empty",
        ));
    }

    let reread_digests = parse_history(raw_history, file)?;

    // Parse tombstones first so reused retired ids are caught cleanly.
    let mut tombstones = Vec::with_capacity(raw_tombstones.len());
    let mut tombstone_ids = BTreeSet::new();
    for (idx, item) in raw_tombstones.into_iter().enumerate() {
        let Value::Table(tbl) = item.value else {
            return Err(SourceRegistryError::schema(
                file,
                format!("tombstone[{idx}] must be a table"),
            ));
        };
        let mut f = Fields::new(tbl, format!("tombstone[{idx}]"));
        let id = f
            .require_str("id")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?;
        let reason = f
            .require_str("reason")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?;
        f.finish()
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?;
        if !is_valid_source_id(&id) {
            return Err(SourceRegistryError::schema(
                file,
                format!("tombstone[{idx}]: invalid source id `{id}`"),
            ));
        }
        if reason.trim().is_empty() {
            return Err(SourceRegistryError::schema(
                file,
                format!("tombstone `{id}`: `reason` must be non-empty"),
            ));
        }
        if !tombstone_ids.insert(id.clone()) {
            return Err(SourceRegistryError::new(
                SourceErrorCode::DuplicateId,
                file,
                format!("duplicate tombstone id `{id}`"),
            ));
        }
        tombstones.push(TombstoneRecord { id, reason });
    }

    let mut sources = Vec::with_capacity(raw_sources.len());
    let mut by_id = BTreeMap::new();
    let mut computed_reread_digests = Vec::new();

    for (idx, item) in raw_sources.into_iter().enumerate() {
        let Value::Table(tbl) = item.value else {
            return Err(SourceRegistryError::schema(
                file,
                format!("source[{idx}] must be a table"),
            ));
        };
        let mut f = Fields::new(tbl, format!("source[{idx}]"));
        let id = f
            .require_str("id")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?;
        let kind_str = f
            .require_str("kind")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?;
        let topic = f
            .require_str("topic")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?;
        let title = f
            .require_str("title")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?;
        let locator = f
            .opt_str("locator")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?
            .unwrap_or_default();
        let repo = f
            .opt_str("repo")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?
            .unwrap_or_default();
        let role = f
            .opt_str("role")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?
            .unwrap_or_default();
        let commit = f
            .opt_str("commit")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?
            .unwrap_or_default();
        let version = f
            .opt_str("version")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?
            .unwrap_or_default();
        let read_on = f
            .opt_str("read_on")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| read_on_default.clone());
        let licence = f
            .opt_str("licence")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?
            .unwrap_or_else(|| "unknown".to_owned());
        let licence_verified = f
            .opt_bool("licence_verified")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?
            .unwrap_or(false);
        let unlocated = f
            .opt_bool("unlocated")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?
            .unwrap_or(false);
        let locator_derived = f
            .opt_bool("locator_derived")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?
            .unwrap_or(false);
        let group = f
            .opt_str("group")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?
            .unwrap_or_default();
        let context_only = f
            .opt_bool("context_only")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?
            .unwrap_or(false);
        let cited_in_raw = f
            .opt_array("cited_in")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?;
        let scripts_retained = f
            .opt_bool("scripts_retained")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?
            .unwrap_or(true);
        let revisions_raw = f
            .opt_array("revisions")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?;
        let cited_revision = f
            .opt_str("cited_revision")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?
            .unwrap_or_default();
        let limits_raw = f
            .opt_array("limits")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?;
        let reading_raw = f
            .opt_array("reading")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?;
        let reread_raw = f
            .opt_array("reread")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?;
        f.finish()
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?;

        if !is_valid_source_id(&id) {
            return Err(SourceRegistryError::schema(
                file,
                format!("source[{idx}]: invalid source id `{id}`"),
            ));
        }
        if tombstone_ids.contains(&id) {
            return Err(SourceRegistryError::new(
                SourceErrorCode::IdReused,
                file,
                format!("source id `{id}` is retired in [[tombstone]] and cannot be reused"),
            ));
        }
        if by_id.insert(id.clone(), idx).is_some() {
            return Err(SourceRegistryError::new(
                SourceErrorCode::DuplicateId,
                file,
                format!("duplicate source id `{id}`"),
            ));
        }
        let Some(kind) = SourceKind::parse(&kind_str) else {
            return Err(SourceRegistryError::schema(
                file,
                format!("source `{id}`: unknown kind `{kind_str}`"),
            ));
        };
        if topic.trim().is_empty() || title.trim().is_empty() {
            return Err(SourceRegistryError::schema(
                file,
                format!("source `{id}`: `topic` and `title` must be non-empty"),
            ));
        }
        if !is_valid_iso_date(&read_on) {
            return Err(SourceRegistryError::schema(
                file,
                format!(
                    "source `{id}`: `read_on` must be a valid YYYY-MM-DD date, got `{read_on}`"
                ),
            ));
        }
        if locator.trim().is_empty() && !unlocated {
            return Err(SourceRegistryError::new(
                SourceErrorCode::UnlocatedWithoutFlag,
                file,
                format!("source `{id}` has empty `locator` with `unlocated = false`"),
            ));
        }
        // Round-4 review note #1: local source with empty `repo` is refused unless `locator` starts with `~/`.
        if kind == SourceKind::Local && repo.trim().is_empty() && !locator.starts_with("~/") {
            return Err(SourceRegistryError::new(
                SourceErrorCode::LocalPathMissingRepo,
                file,
                format!(
                    "local source `{id}` has empty `repo` and locator `{locator}` does not start with `~/`"
                ),
            ));
        }
        if !role.is_empty() && (kind != SourceKind::Local || !is_valid_local_role(&role)) {
            return Err(SourceRegistryError::schema(
                file,
                format!(
                    "source `{id}`: invalid `role = \"{role}\"` for kind `{}`",
                    kind.as_str()
                ),
            ));
        }
        if !group.is_empty() && (kind != SourceKind::Reference || !is_valid_reference_group(&group))
        {
            return Err(SourceRegistryError::schema(
                file,
                format!(
                    "source `{id}`: invalid `group = \"{group}\"` for kind `{}`",
                    kind.as_str()
                ),
            ));
        }

        let cited_in = parse_str_array(cited_in_raw, "cited_in", file)?;
        let revisions = parse_revisions(revisions_raw, file, &id)?;
        let limits = parse_str_array(limits_raw, "limits", file)?;
        let rereads = parse_rereads(reread_raw, file, &id)?;

        for rr in &rereads {
            computed_reread_digests.push(reread_digest(&id, rr));
        }

        let Some(reading_items) = reading_raw else {
            return Err(SourceRegistryError::new(
                SourceErrorCode::NoReading,
                file,
                format!("source `{id}` has no `[[source.reading]]` entries"),
            ));
        };
        if reading_items.is_empty() {
            return Err(SourceRegistryError::new(
                SourceErrorCode::NoReading,
                file,
                format!("source `{id}` has empty `[[source.reading]]`"),
            ));
        }

        let mut readings = Vec::with_capacity(reading_items.len());
        let mut weakest = EffectiveMark::P;
        for (ridx, ritem) in reading_items.into_iter().enumerate() {
            let Value::Table(rtbl) = ritem.value else {
                return Err(SourceRegistryError::schema(
                    file,
                    format!("source `{id}`: reading[{ridx}] must be a table"),
                ));
            };
            let mut rfld = Fields::new(rtbl, format!("{id}.reading[{ridx}]"));
            let mark_str = rfld
                .require_str("mark")
                .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?;
            let reading_version = rfld
                .opt_str("version")
                .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?
                .unwrap_or_default();
            let covers = rfld
                .require_str("covers")
                .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?;
            let supports_raw = rfld
                .opt_array("supports")
                .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?;
            let figures_raw = rfld
                .opt_array("figures")
                .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?;
            rfld.finish()
                .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?;

            let Some(mark) = ReadingMark::parse(&mark_str) else {
                return Err(SourceRegistryError::new(
                    SourceErrorCode::BadMark,
                    file,
                    format!("source `{id}` reading[{ridx}]: unknown mark `{mark_str}`"),
                ));
            };
            if covers.trim().is_empty() {
                return Err(SourceRegistryError::schema(
                    file,
                    format!("source `{id}` reading[{ridx}]: `covers` must be non-empty"),
                ));
            }
            let supports = parse_str_array(supports_raw, "supports", file)?;
            let figures = parse_figures(figures_raw, file, &id)?;
            let eff = mark.effective();
            weakest = weakest.weaker(eff);
            let may_cite = compute_may_cite(kind, &id, &repo, mark, &rereads, opts);
            readings.push(Reading {
                mark,
                version: reading_version,
                covers,
                supports,
                figures,
                effective_mark: eff,
                may_cite_without_reading: may_cite,
                reread_before_gate: !may_cite,
            });
        }

        sources.push(SourceRecord {
            id,
            kind,
            topic,
            title,
            locator,
            repo,
            role,
            commit,
            version,
            read_on,
            licence,
            licence_verified,
            unlocated,
            locator_derived,
            group,
            context_only,
            cited_in,
            scripts_retained,
            revisions,
            cited_revision,
            limits,
            readings,
            rereads,
            weakest_mark: weakest,
        });
    }

    // Verify append-only `[history].reread_digests` matches every reread entry in file order.
    if computed_reread_digests != reread_digests {
        return Err(SourceRegistryError::new(
            SourceErrorCode::RereadEdited,
            file,
            format!(
                "[history].reread_digests mismatch: expected {} digest(s) matching reread entries, found {}",
                computed_reread_digests.len(),
                reread_digests.len()
            ),
        ));
    }

    // Parse `[[unverified]]` (`NV-nn`).
    let mut unverified = Vec::with_capacity(raw_unverified.len());
    let mut unverified_ids = BTreeSet::new();
    for (idx, item) in raw_unverified.into_iter().enumerate() {
        let Value::Table(tbl) = item.value else {
            return Err(SourceRegistryError::schema(
                file,
                format!("unverified[{idx}] must be a table"),
            ));
        };
        let mut f = Fields::new(tbl, format!("unverified[{idx}]"));
        let id = f
            .require_str("id")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?;
        let statement = f
            .require_str("statement")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?;
        let why = f
            .require_str("why")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?;
        let measured_by_raw = f
            .opt_array("measured_by")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?;
        let status_str = f
            .require_str("status")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?;
        let record = f
            .opt_str("record")
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?
            .unwrap_or_default();
        f.finish()
            .map_err(|e| SourceRegistryError::schema(file, e.to_string()))?;

        if !is_valid_nv_id(&id) {
            return Err(SourceRegistryError::schema(
                file,
                format!("unverified[{idx}]: invalid id `{id}`"),
            ));
        }
        if !unverified_ids.insert(id.clone()) {
            return Err(SourceRegistryError::new(
                SourceErrorCode::DuplicateId,
                file,
                format!("duplicate unverified id `{id}`"),
            ));
        }
        if statement.trim().is_empty() || why.trim().is_empty() {
            return Err(SourceRegistryError::schema(
                file,
                format!("unverified `{id}`: `statement` and `why` must be non-empty"),
            ));
        }
        let Some(status) = UnverifiedStatus::parse(&status_str) else {
            return Err(SourceRegistryError::schema(
                file,
                format!("unverified `{id}`: unknown status `{status_str}`"),
            ));
        };
        if status != UnverifiedStatus::Unverified && record.trim().is_empty() {
            return Err(SourceRegistryError::new(
                SourceErrorCode::UnverifiedStatusWithoutRecord,
                file,
                format!(
                    "unverified `{id}` has status `{}` without a non-empty `record`",
                    status.as_str()
                ),
            ));
        }
        let measured_by = parse_str_array(measured_by_raw, "measured_by", file)?;
        unverified.push(UnverifiedRecord {
            id,
            statement,
            why,
            measured_by,
            status,
            record,
        });
    }

    Ok(SourceRegister {
        read_on_default,
        local_root,
        sources,
        unverified,
        tombstones,
        reread_digests,
        by_id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_date_validation_rejects_impossible_calendar_dates_and_bad_source_read_on() {
        assert!(is_valid_iso_date("2026-11-21"));
        assert!(is_valid_iso_date("2024-02-29"));
        assert!(is_valid_iso_date("2000-02-29"));
        for bad in [
            "2026-00-10",
            "2026-13-01",
            "2026-02-29",
            "1900-02-29",
            "2026-04-31",
            "2026-11-00",
        ] {
            assert!(!is_valid_iso_date(bad), "expected `{bad}` to be rejected");
        }

        let bad_row = concat!(
            "schema = \"frob.sources/1\"\n",
            "read_on_default = \"2026-11-21\"\n",
            "local_root = \"/Users/test/projects\"\n",
            "[[source]]\n",
            "id = \"SRC-PUB-01\"\n",
            "kind = \"public\"\n",
            "topic = \"demo\"\n",
            "title = \"Demo\"\n",
            "locator = \"https://example.org/demo\"\n",
            "version = \"1.0\"\n",
            "read_on = \"2026-02-30\"\n",
            "licence = \"n/a\"\n",
            "[[source.reading]]\n",
            "mark = \"P\"\n",
            "version = \"1.0\"\n",
            "covers = \"torque limit\"\n",
        );
        let opts = LoadOptions {
            plan_check_status: None,
            stack_lock_commits: BTreeMap::new(),
        };
        let err = parse_bytes(bad_row.as_bytes(), "sources.toml", &opts)
            .expect_err("impossible per-source read_on must be rejected");
        assert_eq!(err.code, SourceErrorCode::Schema);
        assert!(err.detail.contains("read_on"));

        let good_row = bad_row.replace("2026-02-30", "2026-11-21");
        let reg = parse_bytes(good_row.as_bytes(), "sources.toml", &opts).expect("valid register");
        let rec = reg.get("SRC-PUB-01").expect("SRC-PUB-01 present");
        assert!(rec.reading_for_subject("torque").is_some());
        assert!(rec.reading_for_subject("").is_none());
        assert!(rec.reading_for_subject("   ").is_none());
    }
}
