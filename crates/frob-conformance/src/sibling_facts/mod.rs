#![deny(unsafe_code)]

//! Sibling fact registry (`frob.sibling-facts/1`), twelve probe kinds, pin-safe
//! read-only probe runner (`probe_all`), report (`frob.sibling-facts.report/1`),
//! `stale_fact` marking, posture review list, pin-move disposition audit, and
//! `examples/sibling_facts.rs` CLI entrypoint (`N33a-09`, §33 preamble, §33.2–§33.4,
//! §16.4, `ADR-SUITE-01`).
//!
//! Uses `frob_core::registry::toml` (`N34p2-01`) for strict registry and stack-lock
//! parsing, `frob_core::json` (`N34-17`) for receipt/admission JSON reads, and
//! `frob_core::canon` (`N34-18`) for canonical D0 JSON output. Never modifies any
//! sibling repository (`git --no-optional-locks` read-only subcommands only).

pub mod git;
pub mod probe;
pub mod regex;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use frob_core::canon::{self, CanonError, Canonical, CanonicalBytes, Value};
use frob_core::json::{self, Limits};
use frob_core::registry::toml::{self, Fields, Spanned, Value as TomlValue};

use crate::admission::{AdmissionRecord, AdmissionStatus, FactReread};
use git::{GitReadError, ReadSource, RepoReader};
use probe::{evaluate_behaviour, run_repo_probe};

/// Schema identifier for `crates/frob-conformance/registry/sibling_facts.toml`.
pub const SIBLING_FACTS_SCHEMA: &str = "frob.sibling-facts/1";

/// Schema identifier for the probe runner JSON report.
pub const SIBLING_FACTS_REPORT_SCHEMA: &str = "frob.sibling-facts.report/1";

/// Default path of the one sibling-fact registry relative to the repository root.
pub const DEFAULT_REGISTRY_REL: &str = "crates/frob-conformance/registry/sibling_facts.toml";

/// Default path of the stack lock relative to the repository root.
pub const DEFAULT_LOCK_REL: &str = "franken-stack.lock";

/// Pinned append-only seed table for the `N33a-09` suite rows: `(id, repo, kind, path)`.
/// Existing identifiers may never be deleted, renumbered, or reassigned to another fact.
pub const SUITE_SEED_ROWS: &[(&str, &str, &str, &str)] = &[
    (
        "SF-FSIM-001",
        "frankensim",
        "git-log-count",
        "crates/fs-mbd",
    ),
    (
        "SF-FSIM-002",
        "frankensim",
        "constant",
        "crates/fs-ports/src/component.rs",
    ),
    (
        "SF-FSIM-003",
        "frankensim",
        "lock-entry",
        "constellation.lock",
    ),
    ("SF-FSIM-004", "frankensim", "lock-entry", "Cargo.lock"),
    (
        "SF-FSIM-005",
        "frankensim",
        "attribute",
        "crates/fs-qty/src/lib.rs",
    ),
    (
        "SF-FSIM-006",
        "frankensim",
        "text-present",
        "crates/fs-la/build.rs",
    ),
    (
        "SF-FSIM-007",
        "frankensim",
        "constant",
        "crates/fs-contact/src/sustained/solve.rs",
    ),
    ("SF-FSIM-008", "frankensim", "closure", "crates"),
    ("SF-FSIM-009", "frankensim", "closure", "crates"),
    ("SF-FSIM-010", "frankensim", "lock-entry", "Cargo.lock"),
    ("SF-FSIM-011", "frankensim", "lock-entry", "Cargo.lock"),
    ("SF-FSIM-012", "frankensim", "lock-entry", "Cargo.lock"),
    ("SF-FSIM-013", "frankensim", "line-count", "crates/fs-mbd"),
    (
        "SF-FSIM-014",
        "frankensim",
        "line-count",
        "crates/fs-contact",
    ),
    (
        "SF-FSIM-015",
        "frankensim",
        "manifest-field",
        "crates/fs-control/Cargo.toml",
    ),
    (
        "SF-FSIM-016",
        "frankensim",
        "text-absent",
        "crates/fs-mbd/src",
    ),
    (
        "SF-FSIM-017",
        "frankensim",
        "manifest-field",
        "crates/fs-g1-train/Cargo.toml",
    ),
    ("SF-FSIM-018", "frankensim", "text-present", "Cargo.toml"),
    ("SF-FSIM-019", "frankensim", "closure", "crates"),
    ("SF-FSIM-020", "frankensim", "closure", "crates"),
    ("SF-FSIM-021", "frankensim", "closure", "crates"),
    ("SF-FSIM-022", "frankensim", "closure", "crates"),
    ("SF-FSIM-023", "frankensim", "closure", "crates"),
    ("SF-FSIM-024", "frankensim", "closure", "crates"),
    ("SF-FSIM-025", "frankensim", "closure", "crates"),
    (
        "SF-FSIM-026",
        "frankensim",
        "file-exists",
        "constellation.lock",
    ),
    ("SF-FSIM-027", "frankensim", "closure", "crates"),
    (
        "SF-FSIM-028",
        "frankensim",
        "constant",
        "crates/fs-contact/src/broad_phase.rs",
    ),
    ("SF-FSYM-001", "frankensympy", "text-present", "Cargo.toml"),
    (
        "SF-FT-001",
        "frankentorch",
        "symbol-exists",
        "crates/ft-core/src/lib.rs",
    ),
    ("SF-FNP-001", "franken_numpy", "text-present", "README.md"),
    (
        "SF-F3D-001",
        "franken_threed",
        "text-absent",
        "tools/ingest",
    ),
];

/// The closed twelve-kind vocabulary of sibling fact probes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FactKind {
    Constant,
    Attribute,
    LineCount,
    GitLogCount,
    FileExists,
    ManifestField,
    Closure,
    LockEntry,
    TextPresent,
    TextAbsent,
    SymbolExists,
    Behaviour,
}

impl FactKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Constant => "constant",
            Self::Attribute => "attribute",
            Self::LineCount => "line-count",
            Self::GitLogCount => "git-log-count",
            Self::FileExists => "file-exists",
            Self::ManifestField => "manifest-field",
            Self::Closure => "closure",
            Self::LockEntry => "lock-entry",
            Self::TextPresent => "text-present",
            Self::TextAbsent => "text-absent",
            Self::SymbolExists => "symbol-exists",
            Self::Behaviour => "behaviour",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw {
            "constant" => Ok(Self::Constant),
            "attribute" => Ok(Self::Attribute),
            "line-count" => Ok(Self::LineCount),
            "git-log-count" => Ok(Self::GitLogCount),
            "file-exists" => Ok(Self::FileExists),
            "manifest-field" => Ok(Self::ManifestField),
            "closure" => Ok(Self::Closure),
            "lock-entry" => Ok(Self::LockEntry),
            "text-present" => Ok(Self::TextPresent),
            "text-absent" => Ok(Self::TextAbsent),
            "symbol-exists" => Ok(Self::SymbolExists),
            "behaviour" => Ok(Self::Behaviour),
            other => Err(format!("unknown sibling fact kind `{other}`")),
        }
    }

    #[must_use]
    pub const fn allows_tolerance(self) -> bool {
        matches!(self, Self::LineCount | Self::Closure)
    }

    #[must_use]
    pub const fn requires_pattern(self) -> bool {
        matches!(
            self,
            Self::Constant
                | Self::Attribute
                | Self::ManifestField
                | Self::LockEntry
                | Self::TextPresent
                | Self::TextAbsent
                | Self::SymbolExists
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactLabel {
    Fact,
    FactToRecheck,
}

impl FactLabel {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Fact => "FACT",
            Self::FactToRecheck => "FACT-to-recheck",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw {
            "FACT" => Ok(Self::Fact),
            "FACT-to-recheck" => Ok(Self::FactToRecheck),
            other => Err(format!(
                "unknown fact label `{other}` (expected `FACT` or `FACT-to-recheck`)"
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineCountScope {
    Src,
    Crate,
}

impl LineCountScope {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw {
            "src" => Ok(Self::Src),
            "crate" | "whole" => Ok(Self::Crate),
            other => Err(format!("unknown line-count scope `{other}`")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClosureScope {
    Total,
    Other,
    Delta,
}

impl ClosureScope {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw {
            "total" => Ok(Self::Total),
            "other" => Ok(Self::Other),
            "delta" => Ok(Self::Delta),
            other => Err(format!("unknown closure scope `{other}`")),
        }
    }
}

/// Exact rational tolerance fraction `num / den` (zero floating-point rounding).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tolerance {
    pub num: u64,
    pub den: u64,
}

impl Tolerance {
    pub const DEFAULT_FIVE_PERCENT: Self = Self { num: 1, den: 20 };

    /// Parse exact decimal string (`"0.05"`, `"0.10"`) or fraction (`"1/10"`).
    pub fn parse(raw: &str) -> Result<Self, String> {
        let s = raw.trim();
        if s.is_empty() {
            return Err("tolerance cannot be empty".into());
        }
        let (num, den) = if let Some((a, b)) = s.split_once('/') {
            let n: u64 = a
                .trim()
                .parse()
                .map_err(|_| format!("invalid tolerance numerator `{raw}`"))?;
            let d: u64 = b
                .trim()
                .parse()
                .map_err(|_| format!("invalid tolerance denominator `{raw}`"))?;
            if d == 0 {
                return Err(format!("zero tolerance denominator `{raw}`"));
            }
            (n, d)
        } else if let Some((whole, frac)) = s.split_once('.') {
            if whole.is_empty()
                || frac.is_empty()
                || !whole.bytes().all(|b| b.is_ascii_digit())
                || !frac.bytes().all(|b| b.is_ascii_digit())
                || frac.len() > 9
            {
                return Err(format!("invalid decimal tolerance `{raw}`"));
            }
            let den = 10u64.pow(frac.len() as u32);
            let w: u64 = whole
                .parse()
                .map_err(|_| format!("invalid tolerance `{raw}`"))?;
            let f: u64 = frac
                .parse()
                .map_err(|_| format!("invalid tolerance `{raw}`"))?;
            let num = w
                .checked_mul(den)
                .and_then(|x| x.checked_add(f))
                .ok_or_else(|| format!("tolerance overflow `{raw}`"))?;
            (num, den)
        } else {
            return Err(format!(
                "tolerance `{raw}` must be a decimal (e.g. \"0.05\") or rational (\"1/20\")"
            ));
        };
        let g = gcd_u64(num, den);
        Ok(Self {
            num: num / g,
            den: den / g,
        })
    }

    #[must_use]
    pub fn canonical_string(self) -> String {
        format!("{}/{}", self.num, self.den)
    }
}

fn gcd_u64(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    if a == 0 { 1 } else { a }
}

/// The value as read at planning time (or the last recorded re-read).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadRecord {
    pub value: String,
    pub date: String,
    pub rev: String,
}

/// One row of `crates/frob-conformance/registry/sibling_facts.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FactRow {
    pub id: String,
    pub repo: String,
    pub kind: FactKind,
    pub path: String,
    pub pattern: Option<String>,
    pub read: ReadRecord,
    pub cited_by: Vec<String>,
    pub posture: String,
    pub sheet: String,
    pub extra_sheets: Vec<String>,
    pub label: FactLabel,
    pub consequence: String,
    pub tolerance: Option<Tolerance>,
    pub admission: Option<String>,
    pub line_scope: Option<LineCountScope>,
    pub closure_scope: Option<ClosureScope>,
    pub window_days: Option<u64>,
    pub crates: Vec<String>,
    pub base_crates: Vec<String>,
}

impl FactRow {
    #[must_use]
    pub fn belongs_to_sheet(&self, sheet: &str) -> bool {
        self.sheet == sheet || self.extra_sheets.iter().any(|s| s == sheet)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadError {
    Io(String),
    Parse(String),
    Validation(String),
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(s) => write!(f, "sibling facts IO error: {s}"),
            Self::Parse(s) => write!(f, "sibling facts TOML error: {s}"),
            Self::Validation(s) => write!(f, "sibling facts validation error: {s}"),
        }
    }
}

impl std::error::Error for LoadError {}

/// Loaded sibling-fact registry (`frob.sibling-facts/1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FactRegistry {
    pub schema: String,
    pub facts: Vec<FactRow>,
}

impl FactRegistry {
    pub fn load_file(path: &Path) -> Result<Self, LoadError> {
        let text = fs::read_to_string(path)
            .map_err(|e| LoadError::Io(format!("read `{}`: {e}", path.display())))?;
        Self::parse_str(&text)
    }

    pub fn parse_str(text: &str) -> Result<Self, LoadError> {
        let table = toml::parse(text.as_bytes()).map_err(|e| LoadError::Parse(e.to_string()))?;
        let mut root = Fields::new(table, "sibling_facts");
        let schema = root
            .require_str("schema")
            .map_err(|e| LoadError::Validation(e.to_string()))?;
        if schema != SIBLING_FACTS_SCHEMA {
            return Err(LoadError::Validation(
                root.fail(format!(
                    "expected schema `{SIBLING_FACTS_SCHEMA}`, got `{schema}`"
                ))
                .to_string(),
            ));
        }
        let fact_arr = root
            .require_array("fact")
            .map_err(|e| LoadError::Validation(e.to_string()))?;

        let mut facts = Vec::with_capacity(fact_arr.len());
        let mut seen_ids = BTreeSet::new();
        for (idx, item) in fact_arr.into_iter().enumerate() {
            let ctx = format!("fact[{idx}]");
            let TomlValue::Table(row_tbl) = item.value else {
                return Err(LoadError::Validation(
                    root.fail(format!("{ctx} must be a table")).to_string(),
                ));
            };
            let row = match parse_fact_row(row_tbl, &ctx) {
                Ok(r) => r,
                Err(err) => {
                    let _ = root.fail(err.to_string());
                    return Err(err);
                }
            };
            if !seen_ids.insert(row.id.clone()) {
                return Err(LoadError::Validation(
                    root.fail(format!("duplicate fact id `{}`", row.id))
                        .to_string(),
                ));
            }
            facts.push(row);
        }
        root.finish()
            .map_err(|e| LoadError::Validation(e.to_string()))?;
        Ok(Self { schema, facts })
    }

    #[must_use]
    pub fn get(&self, id: &str) -> Option<&FactRow> {
        self.facts.iter().find(|r| r.id == id)
    }

    #[must_use]
    pub fn facts_for_sheet(&self, sheet: Option<&str>) -> Vec<&FactRow> {
        match sheet {
            None => self.facts.iter().collect(),
            Some(s) => self
                .facts
                .iter()
                .filter(|r| r.belongs_to_sheet(s))
                .collect(),
        }
    }
}

fn parse_fact_row(tbl: toml::Table, ctx: &str) -> Result<FactRow, LoadError> {
    let mut f = Fields::new(tbl, ctx);
    let id = f
        .require_str("id")
        .map_err(|e| LoadError::Validation(e.to_string()))?;
    if !is_valid_fact_id(&id) {
        return Err(LoadError::Validation(
            f.fail(format!(
                "invalid fact id `{id}` (expected `SF-<REPO>-<nnn>`)"
            ))
            .to_string(),
        ));
    }
    let repo = f
        .require_str("repo")
        .map_err(|e| LoadError::Validation(e.to_string()))?
        .trim()
        .to_owned();
    if repo.is_empty() {
        return Err(LoadError::Validation(
            f.fail(format!("row `{id}` has empty `repo`")).to_string(),
        ));
    }
    let kind_raw = f
        .require_str("kind")
        .map_err(|e| LoadError::Validation(e.to_string()))?;
    let kind = match FactKind::parse(&kind_raw) {
        Ok(k) => k,
        Err(msg) => {
            return Err(LoadError::Validation(
                f.fail(format!("row `{id}`: {msg}")).to_string(),
            ));
        }
    };
    let path = f
        .require_str("path")
        .map_err(|e| LoadError::Validation(e.to_string()))?;
    let pattern = f
        .opt_str("pattern")
        .map_err(|e| LoadError::Validation(e.to_string()))?;
    if kind.requires_pattern() && pattern.as_deref().unwrap_or("").is_empty() {
        return Err(LoadError::Validation(
            f.fail(format!(
                "row `{id}` of kind `{}` requires non-empty `pattern`",
                kind.as_str()
            ))
            .to_string(),
        ));
    }

    let read_tbl = f
        .require_table("read")
        .map_err(|e| LoadError::Validation(e.to_string()))?;
    let read = match parse_read_record(read_tbl, &format!("{ctx}.read"), &id) {
        Ok(r) => r,
        Err(msg) => {
            return Err(LoadError::Validation(f.fail(msg).to_string()));
        }
    };

    let cited_arr = f
        .require_array("cited_by")
        .map_err(|e| LoadError::Validation(e.to_string()))?;
    let cited_by = match extract_str_vec(&cited_arr, "cited_by") {
        Ok(v) if !v.is_empty() => v,
        Ok(_) => {
            return Err(LoadError::Validation(
                f.fail(format!("row `{id}` must have non-empty `cited_by`"))
                    .to_string(),
            ));
        }
        Err(msg) => {
            return Err(LoadError::Validation(
                f.fail(format!("row `{id}`: {msg}")).to_string(),
            ));
        }
    };

    let posture = f
        .opt_str("posture")
        .map_err(|e| LoadError::Validation(e.to_string()))?
        .unwrap_or_default();
    let sheet = f
        .require_str("sheet")
        .map_err(|e| LoadError::Validation(e.to_string()))?
        .trim()
        .to_owned();
    if sheet.is_empty() {
        return Err(LoadError::Validation(
            f.fail(format!("row `{id}` has empty `sheet`")).to_string(),
        ));
    }
    let extra_sheets = match f
        .opt_array("extra_sheets")
        .map_err(|e| LoadError::Validation(e.to_string()))?
    {
        Some(arr) => match extract_str_vec(&arr, "extra_sheets") {
            Ok(v) => v,
            Err(msg) => {
                return Err(LoadError::Validation(
                    f.fail(format!("row `{id}`: {msg}")).to_string(),
                ));
            }
        },
        None => Vec::new(),
    };
    let label_raw = f
        .require_str("label")
        .map_err(|e| LoadError::Validation(e.to_string()))?;
    let label = match FactLabel::parse(&label_raw) {
        Ok(l) => l,
        Err(msg) => {
            return Err(LoadError::Validation(
                f.fail(format!("row `{id}`: {msg}")).to_string(),
            ));
        }
    };
    let consequence = f
        .require_str("consequence")
        .map_err(|e| LoadError::Validation(e.to_string()))?
        .trim()
        .to_owned();
    if consequence.is_empty() {
        return Err(LoadError::Validation(
            f.fail(format!(
                "row `{id}` (sheet `{sheet}`) has empty `consequence` (required on every row)"
            ))
            .to_string(),
        ));
    }

    let tolerance = match f
        .opt_str("tolerance")
        .map_err(|e| LoadError::Validation(e.to_string()))?
    {
        Some(raw) => {
            if !kind.allows_tolerance() {
                return Err(LoadError::Validation(
                    f.fail(format!(
                        "row `{id}` of kind `{}` may not declare `tolerance`",
                        kind.as_str()
                    ))
                    .to_string(),
                ));
            }
            match Tolerance::parse(&raw) {
                Ok(t) => Some(t),
                Err(msg) => {
                    return Err(LoadError::Validation(
                        f.fail(format!("row `{id}`: {msg}")).to_string(),
                    ));
                }
            }
        }
        None => None,
    };

    let admission = f
        .opt_str("admission")
        .map_err(|e| LoadError::Validation(e.to_string()))?;
    if kind == FactKind::Behaviour {
        if admission.as_deref().unwrap_or("").trim().is_empty() {
            return Err(LoadError::Validation(
                f.fail(format!(
                    "row `{id}` of kind `behaviour` requires non-empty `admission`"
                ))
                .to_string(),
            ));
        }
    } else if admission.is_some() {
        return Err(LoadError::Validation(
            f.fail(format!(
                "row `{id}` of kind `{}` may not set `admission`",
                kind.as_str()
            ))
            .to_string(),
        ));
    }

    let scope_raw = f
        .opt_str("scope")
        .map_err(|e| LoadError::Validation(e.to_string()))?;
    let (line_scope, closure_scope) = match (kind, scope_raw.as_deref()) {
        (FactKind::LineCount, Some(s)) => match LineCountScope::parse(s) {
            Ok(ls) => (Some(ls), None),
            Err(msg) => {
                return Err(LoadError::Validation(
                    f.fail(format!("row `{id}`: {msg}")).to_string(),
                ));
            }
        },
        (FactKind::Closure, Some(s)) => match ClosureScope::parse(s) {
            Ok(cs) => (None, Some(cs)),
            Err(msg) => {
                return Err(LoadError::Validation(
                    f.fail(format!("row `{id}`: {msg}")).to_string(),
                ));
            }
        },
        (_, Some(s)) => {
            return Err(LoadError::Validation(
                f.fail(format!(
                    "row `{id}` of kind `{}` does not accept `scope = \"{s}\"`",
                    kind.as_str()
                ))
                .to_string(),
            ));
        }
        (_, None) => (None, None),
    };

    let window_days = match f.take("window_days") {
        Some(sp) => match sp.value {
            TomlValue::Int(n) if n > 0 => Some(n as u64),
            _ => {
                return Err(LoadError::Validation(
                    f.fail(format!(
                        "row `{id}` `window_days` must be a positive integer"
                    ))
                    .to_string(),
                ));
            }
        },
        None => None,
    };

    let crates = match f
        .opt_array("crates")
        .map_err(|e| LoadError::Validation(e.to_string()))?
    {
        Some(arr) => match extract_str_vec(&arr, "crates") {
            Ok(v) => v,
            Err(msg) => {
                return Err(LoadError::Validation(
                    f.fail(format!("row `{id}`: {msg}")).to_string(),
                ));
            }
        },
        None => Vec::new(),
    };
    let base_crates = match f
        .opt_array("base_crates")
        .map_err(|e| LoadError::Validation(e.to_string()))?
    {
        Some(arr) => match extract_str_vec(&arr, "base_crates") {
            Ok(v) => v,
            Err(msg) => {
                return Err(LoadError::Validation(
                    f.fail(format!("row `{id}`: {msg}")).to_string(),
                ));
            }
        },
        None => Vec::new(),
    };

    f.finish()
        .map_err(|e| LoadError::Validation(e.to_string()))?;

    Ok(FactRow {
        id,
        repo,
        kind,
        path,
        pattern,
        read,
        cited_by,
        posture,
        sheet,
        extra_sheets,
        label,
        consequence,
        tolerance,
        admission,
        line_scope,
        closure_scope,
        window_days,
        crates,
        base_crates,
    })
}

fn parse_read_record(tbl: toml::Table, ctx: &str, id: &str) -> Result<ReadRecord, String> {
    let mut rf = Fields::new(tbl, ctx);
    let value = rf.require_str("value").map_err(|e| e.to_string())?;
    let date = rf.require_str("date").map_err(|e| e.to_string())?;
    let rev = rf.require_str("rev").map_err(|e| e.to_string())?;
    if !is_iso_date(&date) {
        return Err(rf
            .fail(format!("row `{id}` invalid read.date `{date}`"))
            .to_string());
    }
    if rev.trim().is_empty() {
        return Err(rf.fail(format!("row `{id}` empty read.rev")).to_string());
    }
    rf.finish().map_err(|e| e.to_string())?;
    Ok(ReadRecord { value, date, rev })
}

fn extract_str_vec(arr: &[Spanned<TomlValue>], field: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::with_capacity(arr.len());
    for (idx, item) in arr.iter().enumerate() {
        let Some(s) = item.value.as_str() else {
            return Err(format!("{field}[{idx}] must be a string"));
        };
        let t = s.trim();
        if t.is_empty() {
            return Err(format!("{field}[{idx}] cannot be empty"));
        }
        out.push(t.to_owned());
    }
    Ok(out)
}

/// Check `^SF-[A-Z0-9]+-[0-9]{3}$`.
#[must_use]
pub fn is_valid_fact_id(id: &str) -> bool {
    let Some(rest) = id.strip_prefix("SF-") else {
        return false;
    };
    let Some((repo_code, num)) = rest.rsplit_once('-') else {
        return false;
    };
    !repo_code.is_empty()
        && repo_code
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        && num.len() == 3
        && num.bytes().all(|b| b.is_ascii_digit())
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

/// Parse `(prefix, number)` from `SF-<REPO>-<nnn>`.
fn split_fact_id(id: &str) -> Option<(&str, u32)> {
    let (prefix, num) = id.rsplit_once('-')?;
    Some((prefix, num.parse().ok()?))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppendOnlyViolation {
    pub id: String,
    pub reason: String,
}

/// Verify that `current` preserves every identifier in `prior` without deletion,
/// renumbering, or reassignment to a different `(repo, kind, path)`.
pub fn verify_append_only(
    prior: &FactRegistry,
    current: &FactRegistry,
) -> Result<(), Vec<AppendOnlyViolation>> {
    let mut violations = Vec::new();
    let cur_by_id: BTreeMap<&str, &FactRow> =
        current.facts.iter().map(|r| (r.id.as_str(), r)).collect();

    let mut max_prior_by_prefix: BTreeMap<&str, u32> = BTreeMap::new();
    for old in &prior.facts {
        if let Some((pfx, n)) = split_fact_id(&old.id) {
            let entry = max_prior_by_prefix.entry(pfx).or_insert(0);
            if n > *entry {
                *entry = n;
            }
        }
        match cur_by_id.get(old.id.as_str()) {
            None => violations.push(AppendOnlyViolation {
                id: old.id.clone(),
                reason: "identifier removed or renumbered".into(),
            }),
            Some(new) => {
                if new.repo != old.repo || new.kind != old.kind || new.path != old.path {
                    violations.push(AppendOnlyViolation {
                        id: old.id.clone(),
                        reason: format!(
                            "identifier reassigned from ({}, {}, {}) to ({}, {}, {})",
                            old.repo,
                            old.kind.as_str(),
                            old.path,
                            new.repo,
                            new.kind.as_str(),
                            new.path
                        ),
                    });
                }
            }
        }
    }

    // Any newly appended row under an existing prefix must use a strictly higher number.
    let prior_ids: BTreeSet<&str> = prior.facts.iter().map(|r| r.id.as_str()).collect();
    for row in &current.facts {
        if prior_ids.contains(row.id.as_str()) {
            continue;
        }
        if let Some((pfx, n)) = split_fact_id(&row.id)
            && let Some(&max_old) = max_prior_by_prefix.get(pfx)
            && n <= max_old
        {
            violations.push(AppendOnlyViolation {
                id: row.id.clone(),
                reason: format!(
                    "new identifier `{}` back-fills or renumbers below prior max {pfx}-{max_old:03}",
                    row.id
                ),
            });
        }
    }

    if violations.is_empty() {
        Ok(())
    } else {
        Err(violations)
    }
}

/// Verify that `registry` preserves every committed `N33a-09` suite seed identifier.
pub fn validate_suite_seeds(registry: &FactRegistry) -> Result<(), Vec<AppendOnlyViolation>> {
    let mut violations = Vec::new();
    for &(id, repo, kind, path) in SUITE_SEED_ROWS {
        match registry.get(id) {
            None => violations.push(AppendOnlyViolation {
                id: id.into(),
                reason: "committed suite seed identifier missing or renumbered".into(),
            }),
            Some(row) => {
                if row.repo != repo || row.kind.as_str() != kind || row.path != path {
                    violations.push(AppendOnlyViolation {
                        id: id.into(),
                        reason: format!(
                            "seed `{id}` drifted from ({repo}, {kind}, {path}) to ({}, {}, {})",
                            row.repo,
                            row.kind.as_str(),
                            row.path
                        ),
                    });
                }
            }
        }
    }
    if violations.is_empty() {
        Ok(())
    } else {
        Err(violations)
    }
}

/// Pin information for one sibling repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoPin {
    pub fd: String,
    pub repo: String,
    pub dir: PathBuf,
    pub pin_rev: String,
}

/// Pin table passed to [`probe_all`], loaded from `franken-stack.lock` and/or a
/// `frob.stack-receipt/1` resolution receipt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeReceipt {
    pub pins: BTreeMap<String, RepoPin>,
}

impl ProbeReceipt {
    #[must_use]
    pub fn from_pins(pins: Vec<RepoPin>) -> Self {
        let mut map = BTreeMap::new();
        for p in pins {
            map.insert(p.repo.clone(), p);
        }
        Self { pins: map }
    }

    /// Build a `ProbeReceipt` from `franken-stack.lock` (`frob.stack-lock/1`), resolving
    /// relative sibling paths against the lockfile's parent directory.
    pub fn from_lock_file(lock_path: &Path) -> Result<Self, LoadError> {
        let text = fs::read_to_string(lock_path)
            .map_err(|e| LoadError::Io(format!("read lock `{}`: {e}", lock_path.display())))?;
        let base_dir = lock_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let tbl = toml::parse(text.as_bytes()).map_err(|e| LoadError::Parse(e.to_string()))?;
        let mut root = Fields::new(tbl, "franken-stack.lock");
        // The probe reads only the foundation rows. The other root keys of `frob.stack-lock/1`
        // (xtask's `stack::lock::TOP_LEVEL_KEYS`) are xtask's to validate; any key outside that
        // closed set is still refused by `finish`.
        for key in [
            "toolchain",
            "freeze",
            "json_library",
            "auditor",
            "exception",
        ] {
            let _ = root.take(key);
        }
        let foundations = root
            .require_array("foundation")
            .map_err(|e| LoadError::Validation(e.to_string()))?;

        let mut pins = BTreeMap::new();
        for item in foundations {
            let TomlValue::Table(ftbl) = item.value else {
                continue;
            };
            let Some(name) = ftbl.get("name").and_then(TomlValue::as_str) else {
                continue;
            };
            let Some(fd) = ftbl.get("id").and_then(TomlValue::as_str) else {
                continue;
            };
            let Some(git_rev) = ftbl.get("git_rev").and_then(TomlValue::as_str) else {
                continue;
            };
            let rel_path = ftbl
                .get("path")
                .and_then(TomlValue::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| format!("../{name}"));
            let dir = base_dir.join(rel_path);
            pins.insert(
                name.to_owned(),
                RepoPin {
                    fd: fd.to_owned(),
                    repo: name.to_owned(),
                    dir,
                    pin_rev: git_rev.to_owned(),
                },
            );
        }
        root.finish()
            .map_err(|e| LoadError::Validation(e.to_string()))?;
        Ok(Self { pins })
    }

    /// Overlay sibling revisions from a `frob.stack-receipt/1` JSON file onto paths from
    /// `franken-stack.lock`.
    pub fn from_receipt_and_lock(receipt_path: &Path, lock_path: &Path) -> Result<Self, LoadError> {
        let mut base = Self::from_lock_file(lock_path)?;
        let bytes = fs::read(receipt_path).map_err(|e| {
            LoadError::Io(format!("read receipt `{}`: {e}", receipt_path.display()))
        })?;
        let admitted = json::admit(&bytes, &Limits::default())
            .map_err(|e| LoadError::Parse(format!("parse receipt JSON: {e}")))?;
        let root = admitted.value();
        if root.as_object().is_none() {
            return Err(LoadError::Validation("receipt root must be object".into()));
        }
        let schema = root.get("schema").and_then(|v| v.as_str()).unwrap_or("");
        if schema != "frob.stack-receipt/1" {
            return Err(LoadError::Validation(format!(
                "expected receipt schema `frob.stack-receipt/1`, got `{schema}`"
            )));
        }
        let mut fd_to_repo: BTreeMap<String, String> = BTreeMap::new();
        for (repo, pin) in &base.pins {
            fd_to_repo.insert(pin.fd.clone(), repo.clone());
        }
        if let Some(sibs) = root.get("siblings").and_then(|v| v.as_array()) {
            for sib in sibs {
                if sib.as_object().is_none() {
                    continue;
                }
                let Some(fd) = sib.get("fd").and_then(|v| v.as_str()) else {
                    continue;
                };
                let Some(rev) = sib.get("rev").and_then(|v| v.as_str()) else {
                    continue;
                };
                if let Some(repo) = fd_to_repo.get(fd)
                    && let Some(pin) = base.pins.get_mut(repo)
                {
                    pin.pin_rev = rev.to_owned();
                }
            }
        }
        Ok(base)
    }
}

/// Latest status of the admission test named by a `behaviour` fact row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdmissionLinkStatus {
    NotRun,
    DefectPresent,
    DefectFixed,
}

impl AdmissionLinkStatus {
    #[must_use]
    pub fn from_admission_status(status: AdmissionStatus) -> Self {
        match status {
            AdmissionStatus::Pass => Self::DefectFixed,
            AdmissionStatus::Fail | AdmissionStatus::Killed => Self::DefectPresent,
            AdmissionStatus::NotRun => Self::NotRun,
        }
    }
}

/// Options controlling [`probe_all_with_options`].
#[derive(Debug, Clone, Default)]
pub struct ProbeOptions {
    pub sheet: Option<String>,
    pub admissions: BTreeMap<String, AdmissionLinkStatus>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeError {
    Load(LoadError),
    Git(GitReadError),
    MissingPin { repo: String },
    InvalidPattern(String),
}

impl fmt::Display for ProbeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Load(e) => write!(f, "{e}"),
            Self::Git(e) => write!(f, "{e}"),
            Self::MissingPin { repo } => {
                write!(f, "no pin recorded in receipt/lock for sibling `{repo}`")
            }
            Self::InvalidPattern(s) => write!(f, "invalid probe pattern: {s}"),
        }
    }
}

impl std::error::Error for ProbeError {}

impl From<LoadError> for ProbeError {
    fn from(e: LoadError) -> Self {
        Self::Load(e)
    }
}

impl From<GitReadError> for ProbeError {
    fn from(e: GitReadError) -> Self {
        Self::Git(e)
    }
}

/// Unified result vocabulary across every sheet (`N33a-09`, `N00-16`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactStatus {
    Unchanged,
    Changed,
    Moved,
    Unreadable,
    BehaviourNotRun,
    BehaviourDefectPresent,
    BehaviourDefectFixed,
}

impl FactStatus {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unchanged => "unchanged",
            Self::Changed => "changed",
            Self::Moved => "moved",
            Self::Unreadable => "unreadable",
            Self::BehaviourNotRun => "not-run",
            Self::BehaviourDefectPresent => "defect-present",
            Self::BehaviourDefectFixed => "defect-fixed",
        }
    }

    #[must_use]
    pub const fn triggers_stale_fact(self) -> bool {
        matches!(self, Self::Changed | Self::Moved)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbedRepoInfo {
    pub repo: String,
    pub fd: String,
    pub pin: String,
    pub head: String,
    pub dirty: bool,
    pub read_source: ReadSource,
}

impl Canonical for ProbedRepoInfo {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.bool("dirty", self.dirty)?;
            o.str("fd", &self.fd)?;
            o.str("head", &self.head)?;
            o.str("pin", &self.pin)?;
            o.str("read_source", self.read_source.as_str())?;
            o.str("repo", &self.repo)?;
            Ok(())
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FactProbeResult {
    pub id: String,
    pub repo: String,
    pub sheet: String,
    pub kind: FactKind,
    pub path: String,
    pub label: FactLabel,
    pub consequence: String,
    pub posture: String,
    pub cited_by: Vec<String>,
    pub pin: String,
    pub read_source: Option<ReadSource>,
    pub read_value: String,
    pub read_date: String,
    pub read_rev: String,
    pub observed: String,
    pub status: FactStatus,
    pub moved_to: Option<String>,
    pub admission: Option<String>,
    pub tolerance: Option<String>,
}

impl Canonical for FactProbeResult {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            match &self.admission {
                Some(a) => o.str("admission", a)?,
                None => o.null("admission")?,
            }
            o.array("cited_by", |a| {
                for c in &self.cited_by {
                    a.push_str(c);
                }
                Ok(())
            })?;
            o.str("consequence", &self.consequence)?;
            o.str("id", &self.id)?;
            o.str("kind", self.kind.as_str())?;
            o.str("label", self.label.as_str())?;
            match &self.moved_to {
                Some(p) => o.str("moved_to", p)?,
                None => o.null("moved_to")?,
            }
            o.str("observed", &self.observed)?;
            o.str("path", &self.path)?;
            o.str("pin", &self.pin)?;
            o.str("posture", &self.posture)?;
            o.str("read_date", &self.read_date)?;
            o.str("read_rev", &self.read_rev)?;
            match self.read_source {
                Some(rs) => o.str("read_source", rs.as_str())?,
                None => o.null("read_source")?,
            }
            o.str("read_value", &self.read_value)?;
            o.str("repo", &self.repo)?;
            o.str("sheet", &self.sheet)?;
            o.str("status", self.status.as_str())?;
            match &self.tolerance {
                Some(t) => o.str("tolerance", t)?,
                None => o.null("tolerance")?,
            }
            Ok(())
        })
    }
}

/// One entry in `report.stale_fact`: a gate cited by a `changed` or `moved` fact.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct StaleFactEntry {
    pub gate: String,
    pub fact_id: String,
    pub path: String,
    pub read_value: String,
    pub observed_value: String,
    pub status: String,
}

impl Canonical for StaleFactEntry {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("fact_id", &self.fact_id)?;
            o.str("gate", &self.gate)?;
            o.str("observed_value", &self.observed_value)?;
            o.str("path", &self.path)?;
            o.str("read_value", &self.read_value)?;
            o.str("status", &self.status)?;
            Ok(())
        })
    }
}

/// One entry in `report.postures_to_review`: an interim posture on a `changed`/`moved` fact.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct PostureReviewEntry {
    pub fact_id: String,
    pub repo: String,
    pub pin: String,
    pub status: String,
    pub posture: String,
    pub read_value: String,
    pub observed_value: String,
    pub note: String,
}

impl Canonical for PostureReviewEntry {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("fact_id", &self.fact_id)?;
            o.str("note", &self.note)?;
            o.str("observed_value", &self.observed_value)?;
            o.str("pin", &self.pin)?;
            o.str("posture", &self.posture)?;
            o.str("read_value", &self.read_value)?;
            o.str("repo", &self.repo)?;
            o.str("status", &self.status)?;
            Ok(())
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FactReportSummary {
    pub total: usize,
    pub unchanged: usize,
    pub changed: usize,
    pub moved: usize,
    pub unreadable: usize,
    pub behaviour_not_run: usize,
    pub behaviour_defect_present: usize,
    pub behaviour_defect_fixed: usize,
    pub stale_fact_count: usize,
    pub postures_to_review_count: usize,
}

impl Canonical for FactReportSummary {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.int53("behaviour_defect_fixed", self.behaviour_defect_fixed as i64)?;
            o.int53(
                "behaviour_defect_present",
                self.behaviour_defect_present as i64,
            )?;
            o.int53("behaviour_not_run", self.behaviour_not_run as i64)?;
            o.int53("changed", self.changed as i64)?;
            o.int53("moved", self.moved as i64)?;
            o.int53(
                "postures_to_review_count",
                self.postures_to_review_count as i64,
            )?;
            o.int53("stale_fact_count", self.stale_fact_count as i64)?;
            o.int53("total", self.total as i64)?;
            o.int53("unchanged", self.unchanged as i64)?;
            o.int53("unreadable", self.unreadable as i64)?;
            Ok(())
        })
    }
}

/// Complete report emitted by [`probe_all`] (`frob.sibling-facts.report/1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FactReport {
    pub schema: String,
    pub sheet_filter: Option<String>,
    pub repos: Vec<ProbedRepoInfo>,
    pub facts: Vec<FactProbeResult>,
    pub stale_fact: Vec<StaleFactEntry>,
    pub postures_to_review: Vec<PostureReviewEntry>,
    pub summary: FactReportSummary,
}

impl Canonical for FactReport {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.array("facts", |a| {
                for f in &self.facts {
                    a.push_term(f)?;
                }
                Ok(())
            })?;
            o.array("postures_to_review", |a| {
                for p in &self.postures_to_review {
                    a.push_term(p)?;
                }
                Ok(())
            })?;
            o.array("repos", |a| {
                for r in &self.repos {
                    a.push_term(r)?;
                }
                Ok(())
            })?;
            o.str("schema", &self.schema)?;
            match &self.sheet_filter {
                Some(s) => o.str("sheet_filter", s)?,
                None => o.null("sheet_filter")?,
            }
            o.array("stale_fact", |a| {
                for s in &self.stale_fact {
                    a.push_term(s)?;
                }
                Ok(())
            })?;
            o.member_term("summary", &self.summary)?;
            Ok(())
        })
    }
}

/// A gate whose newest admission record still carries an older fact value than the
/// current probe report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaleGateFinding {
    pub gate: String,
    pub fact_id: String,
    pub recorded_value: Option<String>,
    pub observed_value: String,
}

impl FactReport {
    /// Canonical D0 JSON bytes (`frob.sibling-facts.report/1`).
    pub fn to_canonical_bytes(&self) -> Result<CanonicalBytes, CanonError> {
        canon::to_canonical(self)
    }

    /// Return the `facts_reread` subset for a gate's admission record (`N33a-07` / `N33a-09`).
    #[must_use]
    pub fn facts_reread_for_gate(&self, gate: &str) -> Vec<FactReread> {
        let mut out: Vec<FactReread> = self
            .facts
            .iter()
            .filter(|f| f.cited_by.iter().any(|g| g == gate))
            .map(|f| FactReread {
                fact: f.id.clone(),
                path: f.path.clone(),
                value: f.observed.clone(),
            })
            .collect();
        out.sort_by(|a, b| a.fact.cmp(&b.fact));
        out
    }

    /// Compare this report's `stale_fact` entries against admission records (`N33a-28`).
    #[must_use]
    pub fn compare_against_admission_records(
        &self,
        records: &[AdmissionRecord],
    ) -> Vec<StaleGateFinding> {
        let mut newest_by_gate: BTreeMap<&str, &AdmissionRecord> = BTreeMap::new();
        for rec in records {
            newest_by_gate.insert(rec.gate.as_str(), rec);
        }
        let mut findings = Vec::new();
        for sf in &self.stale_fact {
            if let Some(rec) = newest_by_gate.get(sf.gate.as_str()) {
                let recorded = rec
                    .facts_reread
                    .iter()
                    .find(|fr| fr.fact == sf.fact_id)
                    .map(|fr| fr.value.clone());
                if recorded.as_deref() != Some(sf.observed_value.as_str()) {
                    findings.push(StaleGateFinding {
                        gate: sf.gate.clone(),
                        fact_id: sf.fact_id.clone(),
                        recorded_value: recorded,
                        observed_value: sf.observed_value.clone(),
                    });
                }
            }
        }
        findings
    }
}

/// Probe every row in the default committed registry against `receipt`.
pub fn probe_all(receipt: &ProbeReceipt) -> Result<FactReport, ProbeError> {
    let reg_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("registry/sibling_facts.toml");
    let registry = FactRegistry::load_file(&reg_path)?;
    probe_all_with_options(&registry, receipt, &ProbeOptions::default())
}

/// Probe `registry` (optionally filtered to one `sheet`) against `receipt`.
pub fn probe_all_with_options(
    registry: &FactRegistry,
    receipt: &ProbeReceipt,
    opts: &ProbeOptions,
) -> Result<FactReport, ProbeError> {
    let selected = registry.facts_for_sheet(opts.sheet.as_deref());

    // Open each needed non-behaviour sibling repo once in deterministic name order.
    let mut needed_repos: BTreeSet<&str> = BTreeSet::new();
    for row in &selected {
        if row.kind != FactKind::Behaviour {
            needed_repos.insert(row.repo.as_str());
        }
    }

    let mut readers: BTreeMap<String, RepoReader> = BTreeMap::new();
    let mut repos_info: Vec<ProbedRepoInfo> = Vec::new();
    for repo_name in needed_repos {
        let Some(pin) = receipt.pins.get(repo_name) else {
            return Err(ProbeError::MissingPin {
                repo: repo_name.to_owned(),
            });
        };
        let reader = RepoReader::open(&pin.repo, &pin.fd, &pin.dir, &pin.pin_rev)?;
        repos_info.push(ProbedRepoInfo {
            repo: reader.repo.clone(),
            fd: reader.fd.clone(),
            pin: reader.pin_rev.clone(),
            head: reader.head_rev.clone(),
            dirty: reader.dirty,
            read_source: reader.read_source,
        });
        readers.insert(repo_name.to_owned(), reader);
    }

    let mut facts = Vec::with_capacity(selected.len());
    let mut stale_fact = Vec::new();
    let mut postures_to_review = Vec::new();
    let mut summary = FactReportSummary::default();

    for row in selected {
        let (outcome, pin, read_source) = if row.kind == FactKind::Behaviour {
            let pin_rev = receipt
                .pins
                .get(&row.repo)
                .map(|p| p.pin_rev.clone())
                .unwrap_or_else(|| row.read.rev.clone());
            (evaluate_behaviour(row, &opts.admissions), pin_rev, None)
        } else {
            let reader = &readers[&row.repo];
            let outcome = run_repo_probe(row, reader)?;
            (outcome, reader.pin_rev.clone(), Some(reader.read_source))
        };

        summary.total += 1;
        match outcome.status {
            FactStatus::Unchanged => summary.unchanged += 1,
            FactStatus::Changed => summary.changed += 1,
            FactStatus::Moved => summary.moved += 1,
            FactStatus::Unreadable => summary.unreadable += 1,
            FactStatus::BehaviourNotRun => summary.behaviour_not_run += 1,
            FactStatus::BehaviourDefectPresent => summary.behaviour_defect_present += 1,
            FactStatus::BehaviourDefectFixed => summary.behaviour_defect_fixed += 1,
        }

        if outcome.status.triggers_stale_fact() {
            for gate in &row.cited_by {
                stale_fact.push(StaleFactEntry {
                    gate: gate.clone(),
                    fact_id: row.id.clone(),
                    path: row.path.clone(),
                    read_value: row.read.value.clone(),
                    observed_value: outcome.observed.clone(),
                    status: outcome.status.as_str().to_owned(),
                });
            }
            if !row.posture.trim().is_empty() {
                let short_pin = &pin[..pin.len().min(12)];
                let note = format!(
                    "fact {} at {short_pin} (read `{}` -> observed `{}`); review posture, do not silently drop",
                    outcome.status.as_str(),
                    row.read.value,
                    outcome.observed
                );
                postures_to_review.push(PostureReviewEntry {
                    fact_id: row.id.clone(),
                    repo: row.repo.clone(),
                    pin: pin.clone(),
                    status: outcome.status.as_str().to_owned(),
                    posture: row.posture.clone(),
                    read_value: row.read.value.clone(),
                    observed_value: outcome.observed.clone(),
                    note,
                });
            }
        }

        facts.push(FactProbeResult {
            id: row.id.clone(),
            repo: row.repo.clone(),
            sheet: row.sheet.clone(),
            kind: row.kind,
            path: row.path.clone(),
            label: row.label,
            consequence: row.consequence.clone(),
            posture: row.posture.clone(),
            cited_by: row.cited_by.clone(),
            pin,
            read_source,
            read_value: row.read.value.clone(),
            read_date: row.read.date.clone(),
            read_rev: row.read.rev.clone(),
            observed: outcome.observed,
            status: outcome.status,
            moved_to: outcome.moved_to,
            admission: row.admission.clone(),
            tolerance: row.tolerance.map(Tolerance::canonical_string),
        });
    }

    stale_fact.sort();
    postures_to_review.sort();
    summary.stale_fact_count = stale_fact.len();
    summary.postures_to_review_count = postures_to_review.len();

    Ok(FactReport {
        schema: SIBLING_FACTS_REPORT_SCHEMA.to_owned(),
        sheet_filter: opts.sheet.clone(),
        repos: repos_info,
        facts,
        stale_fact,
        postures_to_review,
        summary,
    })
}

/// Allowed dispositions for a changed/moved fact during a compatibility-train pin move.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DispositionKind {
    DesignUnaffected,
    DesignUpdated,
    FallbackAdopted,
}

impl DispositionKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DesignUnaffected => "design-unaffected",
            Self::DesignUpdated => "design-updated",
            Self::FallbackAdopted => "fallback-adopted",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinMoveDisposition {
    pub fact_id: String,
    pub kind: DispositionKind,
    pub reference: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinMoveChange {
    pub fact_id: String,
    pub before_observed: String,
    pub after_observed: String,
    pub after_status: FactStatus,
    pub consequence: String,
    pub affected_beads: Vec<String>,
    pub disposition: Option<PinMoveDisposition>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinMoveAudit {
    pub complete: bool,
    pub changes: Vec<PinMoveChange>,
    pub missing_dispositions: Vec<String>,
}

/// Audit a pin move between `before` and `after` probe reports (`N33a-09`, rule 4).
/// A pin move is complete iff every fact that changed or moved between `before` and
/// `after` carries a valid recorded disposition with a non-empty reference.
#[must_use]
pub fn audit_pin_move(
    before: &FactReport,
    after: &FactReport,
    dispositions: &[PinMoveDisposition],
) -> PinMoveAudit {
    let before_map: BTreeMap<&str, &FactProbeResult> =
        before.facts.iter().map(|f| (f.id.as_str(), f)).collect();
    let disp_map: BTreeMap<&str, &PinMoveDisposition> = dispositions
        .iter()
        .filter(|d| !d.reference.trim().is_empty())
        .map(|d| (d.fact_id.as_str(), d))
        .collect();

    let mut changes = Vec::new();
    let mut missing_dispositions = Vec::new();

    for after_row in &after.facts {
        let before_obs = before_map
            .get(after_row.id.as_str())
            .map(|b| b.observed.as_str())
            .unwrap_or("");
        let moved_or_changed = after_row.status.triggers_stale_fact()
            || (before_map.contains_key(after_row.id.as_str()) && before_obs != after_row.observed);
        if !moved_or_changed {
            continue;
        }
        let disp = disp_map.get(after_row.id.as_str()).copied().cloned();
        if disp.is_none() {
            missing_dispositions.push(after_row.id.clone());
        }
        changes.push(PinMoveChange {
            fact_id: after_row.id.clone(),
            before_observed: before_obs.to_owned(),
            after_observed: after_row.observed.clone(),
            after_status: after_row.status,
            consequence: after_row.consequence.clone(),
            affected_beads: extract_consequence_refs(&after_row.consequence),
            disposition: disp,
        });
    }

    missing_dispositions.sort();
    PinMoveAudit {
        complete: missing_dispositions.is_empty(),
        changes,
        missing_dispositions,
    }
}

/// Extract stable bead/bet/gate/ADR keys mentioned in a `consequence` string
/// (e.g., `N33a-14`, `BET-34`, `BD-031`, `INT-FSIM-04`, `KILL-FSIM`, `ADR-SUITE-01`).
#[must_use]
pub fn extract_consequence_refs(text: &str) -> Vec<String> {
    let mut refs = BTreeSet::new();
    for raw_tok in text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-')) {
        let tok = raw_tok.trim_matches('-');
        if is_consequence_ref(tok) {
            refs.insert(tok.to_owned());
        }
    }
    refs.into_iter().collect()
}

fn is_consequence_ref(tok: &str) -> bool {
    if tok.len() < 5 || !tok.contains('-') {
        return false;
    }
    if let Some(rest) = tok.strip_prefix("BET-")
        && !rest.is_empty()
        && rest.bytes().all(|b| b.is_ascii_digit())
    {
        return true;
    }
    if let Some(rest) = tok.strip_prefix("BD-")
        && !rest.is_empty()
        && rest.bytes().all(|b| b.is_ascii_digit())
    {
        return true;
    }
    for pfx in ["INT-", "KILL-", "GATE-", "ADR-"] {
        if let Some(rest) = tok.strip_prefix(pfx)
            && !rest.is_empty()
            && rest
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'-')
        {
            return true;
        }
    }
    // Bead keys like N33a-14, N00-16, N33a-08, N00p1-13
    if let Some(rest) = tok.strip_prefix('N')
        && let Some((chap, num)) = rest.split_once('-')
        && !chap.is_empty()
        && chap.as_bytes()[0].is_ascii_digit()
        && chap
            .bytes()
            .all(|b| b.is_ascii_digit() || b.is_ascii_lowercase())
        && !num.is_empty()
        && num.bytes().all(|b| b.is_ascii_digit())
    {
        return true;
    }
    false
}

/// One line per fact that `check` does not accept: anything but a value read at the pin equal to
/// the recorded one. A behaviour row passes when its admission outcome is the recorded value.
#[must_use]
pub fn check_failures(report: &FactReport) -> Vec<String> {
    report
        .facts
        .iter()
        .filter(|f| match f.kind {
            FactKind::Behaviour => f.observed.trim() != f.read_value.trim(),
            _ => f.status != FactStatus::Unchanged,
        })
        .map(|f| {
            let pin = &f.pin[..f.pin.len().min(12)];
            format!(
                "{} {} ({} `{}`): recorded `{}` at {}, read `{}` at {pin}",
                f.id,
                f.status.as_str(),
                f.repo,
                f.path,
                f.read_value,
                f.read_rev,
                f.observed
            )
        })
        .collect()
}

/// Default path of the admission records directory relative to the repository root.
pub const DEFAULT_ADMISSIONS_DIR_REL: &str = "receipts/admissions";

/// Load the latest admission link status per gate from `dir` (`receipts/admissions/<gate>/*.json`).
///
/// Missing `dir` yields an empty map so scratch trees without recorded admissions default to
/// `not-run`. Within a gate, records are ordered deterministically by `(recorded.date, file_name)`
/// so the latest record wins.
pub fn load_admissions_from_dir(
    dir: &Path,
) -> Result<BTreeMap<String, AdmissionLinkStatus>, String> {
    if !dir.exists() {
        return Ok(BTreeMap::new());
    }
    let mut json_files: Vec<PathBuf> = Vec::new();
    let entries =
        fs::read_dir(dir).map_err(|e| format!("read admissions dir `{}`: {e}", dir.display()))?;
    for entry in entries {
        let path = entry
            .map_err(|e| format!("read admissions dir entry in `{}`: {e}", dir.display()))?
            .path();
        if path.is_dir() {
            let sub_entries = fs::read_dir(&path)
                .map_err(|e| format!("read admission gate dir `{}`: {e}", path.display()))?;
            for sub in sub_entries {
                let sp = sub
                    .map_err(|e| format!("read admission entry in `{}`: {e}", path.display()))?
                    .path();
                if sp.is_file() && sp.extension().and_then(|s| s.to_str()) == Some("json") {
                    json_files.push(sp);
                }
            }
        } else if path.is_file() && path.extension().and_then(|s| s.to_str()) == Some("json") {
            json_files.push(path);
        }
    }
    json_files.sort();

    let mut latest_by_gate: BTreeMap<String, (String, String, AdmissionLinkStatus)> =
        BTreeMap::new();
    for path in json_files {
        let bytes = fs::read(&path)
            .map_err(|e| format!("read admission record `{}`: {e}", path.display()))?;
        let rec = AdmissionRecord::from_json_bytes(&bytes)
            .map_err(|e| format!("parse admission record `{}`: {e}", path.display()))?;
        let fname = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_owned();
        let status = AdmissionLinkStatus::from_admission_status(rec.status);
        let key = (rec.recorded.date.clone(), fname);
        let replace = latest_by_gate
            .get(&rec.gate)
            .is_none_or(|(prev_date, prev_name, _)| (&key.0, &key.1) >= (prev_date, prev_name));
        if replace {
            latest_by_gate.insert(rec.gate, (key.0, key.1, status));
        }
    }

    Ok(latest_by_gate
        .into_iter()
        .map(|(gate, (_, _, status))| (gate, status))
        .collect())
}

/// Thin CLI driver for `crates/frob-conformance/examples/sibling_facts.rs`:
/// `sibling_facts report|check [--sheet <name>] [--lock <path>] [--receipt <path>] [--registry <path>] [--admissions-dir <path>]`
/// `report` prints one `frob.sibling-facts.report/1` JSON object on stdout and exits 0 even when
/// facts are `changed` or `moved`; it exits non-zero only on usage, load, or unknown-pin errors.
/// `check` prints the same object when every fact reads at the pin as recorded, and otherwise
/// exits 1 naming each other fact with both values ([`check_failures`]).
pub fn run_cli<I, S>(args: I) -> Result<String, (i32, String)>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let argv: Vec<String> = args.into_iter().map(|s| s.as_ref().to_owned()).collect();
    let check = match argv.first().map(String::as_str) {
        Some("report") => false,
        Some("check") => true,
        _ => {
            return Err((
                3,
                "usage: sibling_facts report|check [--sheet <name>] [--lock <path>] [--receipt <path>] [--registry <path>] [--admissions-dir <path>]"
                    .into(),
            ));
        }
    };

    let mut sheet: Option<String> = None;
    let mut lock_path: Option<PathBuf> = None;
    let mut receipt_path: Option<PathBuf> = None;
    let mut registry_path: Option<PathBuf> = None;
    let mut admissions_dir: Option<PathBuf> = None;

    let mut i = 1usize;
    while i < argv.len() {
        match argv[i].as_str() {
            "--sheet" => {
                let Some(val) = argv.get(i + 1) else {
                    return Err((3, "--sheet requires a value".into()));
                };
                sheet = Some(val.clone());
                i += 2;
            }
            "--lock" => {
                let Some(val) = argv.get(i + 1) else {
                    return Err((3, "--lock requires a path".into()));
                };
                lock_path = Some(PathBuf::from(val));
                i += 2;
            }
            "--receipt" => {
                let Some(val) = argv.get(i + 1) else {
                    return Err((3, "--receipt requires a path".into()));
                };
                receipt_path = Some(PathBuf::from(val));
                i += 2;
            }
            "--registry" => {
                let Some(val) = argv.get(i + 1) else {
                    return Err((3, "--registry requires a path".into()));
                };
                registry_path = Some(PathBuf::from(val));
                i += 2;
            }
            "--admissions-dir" => {
                let Some(val) = argv.get(i + 1) else {
                    return Err((3, "--admissions-dir requires a path".into()));
                };
                admissions_dir = Some(PathBuf::from(val));
                i += 2;
            }
            other => {
                return Err((3, format!("unknown option `{other}`")));
            }
        }
    }

    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap_or_else(|| Path::new("."));
    let reg_path = registry_path.unwrap_or_else(|| repo_root.join(DEFAULT_REGISTRY_REL));
    let lock = lock_path.unwrap_or_else(|| repo_root.join(DEFAULT_LOCK_REL));
    let adm_dir = admissions_dir.unwrap_or_else(|| repo_root.join(DEFAULT_ADMISSIONS_DIR_REL));

    let registry = FactRegistry::load_file(&reg_path).map_err(|e| (3, e.to_string()))?;
    let receipt = match receipt_path {
        Some(rp) => {
            ProbeReceipt::from_receipt_and_lock(&rp, &lock).map_err(|e| (3, e.to_string()))?
        }
        None => ProbeReceipt::from_lock_file(&lock).map_err(|e| (3, e.to_string()))?,
    };
    let admissions = load_admissions_from_dir(&adm_dir).map_err(|e| (3, e))?;
    let opts = ProbeOptions { sheet, admissions };
    let report =
        probe_all_with_options(&registry, &receipt, &opts).map_err(|e| (3, e.to_string()))?;
    if check {
        let failures = check_failures(&report);
        if !failures.is_empty() {
            return Err((
                1,
                format!(
                    "{} of {} facts do not read at the pin as recorded:\n{}",
                    failures.len(),
                    report.facts.len(),
                    failures.join("\n")
                ),
            ));
        }
    }
    let bytes = report
        .to_canonical_bytes()
        .map_err(|e| (2, format!("canonical JSON write error: {e}")))?;
    let json_text = String::from_utf8(bytes.into_bytes())
        .map_err(|e| (2, format!("UTF-8 encode error: {e}")))?;
    Ok(json_text)
}
