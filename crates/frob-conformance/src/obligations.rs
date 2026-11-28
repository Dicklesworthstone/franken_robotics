#![deny(unsafe_code)]

//! Proof-obligation registry (`crates/frob-conformance/registry/obligations.toml`,
//! schema `frob.gauntlet.obligations/1`, bead `N28cp2-01`).
//!
//! Shared across chapters (`PO-ATEL-*`, `PO-CHRON-*`, `PO-KIN-*`, `PO-CORTEX-*`,
//! `PO-FOUNDRY-*`, `PO-TETHER-*`, etc.). Determinism class D0, zero `unsafe`,
//! prints nothing (rule L-7), strict TOML parsing via `frob-core`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::Path;

use frob_core::canon::{self, CanonError, Canonical, Value as CanonValue};
use frob_core::registry::toml::{self, Fields, Table, TomlError, Value};

/// Schema identifier of `crates/frob-conformance/registry/obligations.toml`.
pub const OBLIGATIONS_SCHEMA: &str = "frob.gauntlet.obligations/1";

/// Repository-relative canonical path of the single shared obligations registry.
pub const OBLIGATIONS_PATH: &str = "crates/frob-conformance/registry/obligations.toml";

/// Allowed milestone identifiers (`M0` through `M8`).
pub const VALID_MILESTONES: [&str; 9] = ["M0", "M1", "M2", "M3", "M4", "M5", "M6", "M7", "M8"];

/// Closed set of allowed obligation statuses (`N28cp2-01`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ObligationStatus {
    Open,
    DerivationOnFile,
    Discharged,
    Failed,
}

impl ObligationStatus {
    /// Parse strictly from the closed set of four status strings.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "open" => Some(Self::Open),
            "derivation-on-file" => Some(Self::DerivationOnFile),
            "discharged" => Some(Self::Discharged),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }

    /// Canonical wire string for this status.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::DerivationOnFile => "derivation-on-file",
            Self::Discharged => "discharged",
            Self::Failed => "failed",
        }
    }
}

impl fmt::Display for ObligationStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One part of a multi-part `due` specification (`{ milestone, part }`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DuePart {
    pub milestone: String,
    pub part: String,
}

/// Due specification: either a single milestone string (`"M3"`) or parts (`[{ milestone, part }]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DueSpec {
    Single(String),
    Parts(Vec<DuePart>),
}

impl DueSpec {
    /// All milestones referenced by this `due` specification, in declaration order.
    #[must_use]
    pub fn milestones(&self) -> Vec<&str> {
        match self {
            Self::Single(m) => vec![m.as_str()],
            Self::Parts(parts) => parts.iter().map(|p| p.milestone.as_str()).collect(),
        }
    }

    /// True when the obligation is due in parts rather than at a single milestone.
    #[must_use]
    pub fn is_parts(&self) -> bool {
        matches!(self, Self::Parts(_))
    }

    /// True when `milestone` appears in this `due` specification.
    #[must_use]
    pub fn has_milestone(&self, milestone: &str) -> bool {
        self.milestones().contains(&milestone)
    }
}

/// One `[[obligation]]` row in `crates/frob-conformance/registry/obligations.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObligationRow {
    pub id: String,
    pub statement: String,
    pub mechanism: Vec<String>,
    pub derivation: String,
    pub discharge: String,
    pub due: DueSpec,
    pub status: ObligationStatus,
    pub record: String,
    pub claim_ids: Vec<String>,
    pub gate: String,
    pub recorded_by: String,
}

impl ObligationRow {
    /// True when `derivation` names a file path rather than `"none"`.
    #[must_use]
    pub fn has_derivation_path(&self) -> bool {
        self.derivation != "none"
    }
}

/// Errors encountered while reading or validating `obligations.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ObligationError {
    Io(String),
    Toml(String),
    Validation {
        row_id: Option<String>,
        field: Option<String>,
        message: String,
    },
}

impl ObligationError {
    fn validation(row_id: Option<String>, field: Option<&str>, message: impl Into<String>) -> Self {
        Self::Validation {
            row_id,
            field: field.map(str::to_owned),
            message: message.into(),
        }
    }
}

impl fmt::Display for ObligationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(msg) => write!(f, "obligations I/O error: {msg}"),
            Self::Toml(msg) => write!(f, "obligations TOML error: {msg}"),
            Self::Validation {
                row_id,
                field,
                message,
            } => match (row_id.as_deref(), field.as_deref()) {
                (Some(id), Some(fld)) => write!(f, "obligation `{id}` field `{fld}`: {message}"),
                (Some(id), None) => write!(f, "obligation `{id}`: {message}"),
                (None, Some(fld)) => write!(f, "obligations field `{fld}`: {message}"),
                (None, None) => write!(f, "obligations validation error: {message}"),
            },
        }
    }
}

impl std::error::Error for ObligationError {}

impl From<TomlError> for ObligationError {
    fn from(err: TomlError) -> Self {
        Self::Toml(err.to_string())
    }
}

/// Parsed and validated proof-obligation registry (`frob.gauntlet.obligations/1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObligationRegistry {
    pub schema: String,
    pub obligations: Vec<ObligationRow>,
}

impl ObligationRegistry {
    /// Parse and validate `obligations.toml` bytes. When `repo_root` is `Some`,
    /// verifies that every `derivation-on-file` or `discharged` row whose
    /// `derivation` is a path resolves to an existing file under `repo_root`.
    pub fn from_bytes_with_root(
        bytes: &[u8],
        repo_root: Option<&Path>,
    ) -> Result<Self, ObligationError> {
        let root = toml::parse(bytes)?;
        let mut fields = Fields::new(root, "obligations");

        let schema = fields.require_str("schema")?;
        if schema != OBLIGATIONS_SCHEMA {
            return Err(fields.fail(ObligationError::validation(
                None,
                Some("schema"),
                format!("expected `{OBLIGATIONS_SCHEMA}`, got `{schema}`"),
            )));
        }

        let raw_rows = fields.require_array("obligation")?;
        fields.finish()?;

        let mut obligations = Vec::with_capacity(raw_rows.len());
        let mut seen_ids = BTreeSet::new();

        for (idx, item) in raw_rows.into_iter().enumerate() {
            let tbl = match item.value {
                Value::Table(t) => t,
                other => {
                    return Err(ObligationError::validation(
                        None,
                        Some("obligation"),
                        format!(
                            "obligation[{idx}]:{}:{}: expected table, found {}",
                            item.line,
                            item.column,
                            other.type_name()
                        ),
                    ));
                }
            };
            let row = parse_obligation_row(tbl, idx, repo_root)?;
            if !seen_ids.insert(row.id.clone()) {
                return Err(ObligationError::validation(
                    Some(row.id.clone()),
                    Some("id"),
                    format!("duplicate obligation identifier `{}`", row.id),
                ));
            }
            obligations.push(row);
        }

        Ok(Self {
            schema,
            obligations,
        })
    }

    /// Parse and validate `obligations.toml` bytes without filesystem path resolution.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, ObligationError> {
        Self::from_bytes_with_root(bytes, None)
    }

    /// Load `crates/frob-conformance/registry/obligations.toml` from `repo_root`.
    pub fn load(repo_root: &Path) -> Result<Self, ObligationError> {
        let path = repo_root.join(OBLIGATIONS_PATH);
        let bytes = fs::read(&path).map_err(|e| {
            ObligationError::Io(format!("failed to read `{}`: {e}", path.display()))
        })?;
        Self::from_bytes_with_root(&bytes, Some(repo_root))
    }

    /// Load a registry from an explicit file path, resolving derivation paths relative
    /// to `repo_root` when provided.
    pub fn from_path(path: &Path, repo_root: Option<&Path>) -> Result<Self, ObligationError> {
        let bytes = fs::read(path).map_err(|e| {
            ObligationError::Io(format!("failed to read `{}`: {e}", path.display()))
        })?;
        Self::from_bytes_with_root(&bytes, repo_root)
    }

    /// Look up an obligation row by its exact identifier (e.g. `"PO-ATEL-01"`).
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&ObligationRow> {
        self.obligations.iter().find(|r| r.id == id)
    }

    /// Return `true` when `id` exists in this registry.
    #[must_use]
    pub fn contains(&self, id: &str) -> bool {
        self.get(id).is_some()
    }

    /// Resolve every obligation identifier cited by a decision-core record (`N28c-01`).
    /// Returns `Err(missing_ids)` when any cited identifier is absent.
    pub fn check_core_obligations(&self, cited_ids: &[&str]) -> Result<(), Vec<String>> {
        let missing: Vec<String> = cited_ids
            .iter()
            .filter(|id| !self.contains(id))
            .map(|id| (*id).to_owned())
            .collect();
        if missing.is_empty() {
            Ok(())
        } else {
            Err(missing)
        }
    }

    /// Filter obligation rows for a chapter number (e.g. `"28"` -> `PO-ATEL-`) or
    /// subsystem code (`"ATEL"` / `"PO-ATEL"`). Passing `None` returns all rows.
    #[must_use]
    pub fn rows_for_chapter(&self, chapter: Option<&str>) -> Vec<&ObligationRow> {
        let Some(raw) = chapter else {
            return self.obligations.iter().collect();
        };
        let prefix = chapter_to_prefix(raw);
        self.obligations
            .iter()
            .filter(|r| r.id.starts_with(&prefix))
            .collect()
    }
}

/// Map a chapter number or subsystem code to its `PO-<CHAPTER>-` prefix.
#[must_use]
pub fn chapter_to_prefix(chapter: &str) -> String {
    let trimmed = chapter.trim();
    let upper = trimmed.to_ascii_uppercase();
    match upper.as_str() {
        "12" => "PO-LEMMA-".to_owned(),
        "16" => "PO-KIN-".to_owned(),
        "19" => "PO-HAB-".to_owned(),
        "21" => "PO-SPARK-".to_owned(),
        "23" => "PO-CORTEX-".to_owned(),
        "28" => "PO-ATEL-".to_owned(),
        "29" => "PO-CHRON-".to_owned(),
        "31" => "PO-FOUNDRY-".to_owned(),
        "32" => "PO-TETHER-".to_owned(),
        "38" => "PO-GAUNT-".to_owned(),
        other => {
            if other.starts_with("PO-") {
                if other.ends_with('-') {
                    other.to_owned()
                } else {
                    format!("{other}-")
                }
            } else {
                format!("PO-{other}-")
            }
        }
    }
}

/// Check whether `id` matches `PO-[A-Z]+-[0-9]{2}`.
#[must_use]
pub fn is_valid_obligation_id(id: &str) -> bool {
    let Some(rest) = id.strip_prefix("PO-") else {
        return false;
    };
    let Some((chapter, num)) = rest.split_once('-') else {
        return false;
    };
    !chapter.is_empty()
        && chapter.bytes().all(|b| b.is_ascii_uppercase())
        && num.len() == 2
        && num.bytes().all(|b| b.is_ascii_digit())
}

/// Check whether `m` is one of `M0` through `M8`.
#[must_use]
pub fn is_valid_milestone(m: &str) -> bool {
    VALID_MILESTONES.contains(&m)
}

/// Check whether `gate` is a well-formed gate identifier (`GATE-<SUBSYS>-NN` or `GATE-PROG-SCHEDULE`).
#[must_use]
pub fn is_valid_gate_id(gate: &str) -> bool {
    if gate == "GATE-PROG-SCHEDULE" {
        return true;
    }
    let Some(rest) = gate.strip_prefix("GATE-") else {
        return false;
    };
    let Some((subsys, num)) = rest.rsplit_once('-') else {
        return false;
    };
    !subsys.is_empty()
        && subsys
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        && num.len() == 2
        && num.bytes().all(|b| b.is_ascii_digit())
}

fn is_safe_rel_path(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.starts_with('\\')
        && !path.contains("..")
        && !path.contains(':')
}

fn parse_string_array(
    fields: &mut Fields,
    key: &str,
    row_id: &str,
    allow_empty: bool,
) -> Result<Vec<String>, ObligationError> {
    let raw = fields.require_array(key)?;
    if !allow_empty && raw.is_empty() {
        return Err(fields.fail(ObligationError::validation(
            Some(row_id.to_owned()),
            Some(key),
            format!("`{key}` array must not be empty"),
        )));
    }
    let mut out = Vec::with_capacity(raw.len());
    for (i, sp) in raw.into_iter().enumerate() {
        match sp.value {
            Value::Str(s) if !s.trim().is_empty() => out.push(s),
            Value::Str(_) => {
                return Err(fields.fail(ObligationError::validation(
                    Some(row_id.to_owned()),
                    Some(key),
                    format!("`{key}[{i}]` must be non-empty"),
                )));
            }
            other => {
                return Err(fields.fail(ObligationError::validation(
                    Some(row_id.to_owned()),
                    Some(key),
                    format!("`{key}[{i}]` expected string, found {}", other.type_name()),
                )));
            }
        }
    }
    Ok(out)
}

fn parse_due_spec(fields: &mut Fields, row_id: &str) -> Result<DueSpec, ObligationError> {
    let Some(sp) = fields.take("due") else {
        return Err(fields.fail(ObligationError::validation(
            Some(row_id.to_owned()),
            Some("due"),
            "missing required field `due`",
        )));
    };
    match sp.value {
        Value::Str(m) => {
            if !is_valid_milestone(&m) {
                return Err(fields.fail(ObligationError::validation(
                    Some(row_id.to_owned()),
                    Some("due"),
                    format!("invalid milestone `{m}` (expected one of M0..M8)"),
                )));
            }
            Ok(DueSpec::Single(m))
        }
        Value::Array(items) => {
            if items.is_empty() {
                return Err(fields.fail(ObligationError::validation(
                    Some(row_id.to_owned()),
                    Some("due"),
                    "`due` parts array must not be empty",
                )));
            }
            let mut parts = Vec::with_capacity(items.len());
            for (pidx, item) in items.into_iter().enumerate() {
                let tbl = match item.value {
                    Value::Table(t) => t,
                    other => {
                        return Err(fields.fail(ObligationError::validation(
                            Some(row_id.to_owned()),
                            Some("due"),
                            format!(
                                "`due[{pidx}]` expected inline table {{ milestone, part }}, found {}",
                                other.type_name()
                            ),
                        )));
                    }
                };
                let mut pf = Fields::new(tbl, format!("{row_id}.due[{pidx}]"));
                let milestone = match pf.require_str("milestone") {
                    Ok(m) => m,
                    Err(e) => return Err(fields.fail(ObligationError::from(e))),
                };
                if !is_valid_milestone(&milestone) {
                    let err = ObligationError::validation(
                        Some(row_id.to_owned()),
                        Some("due"),
                        format!(
                            "`due[{pidx}].milestone` invalid milestone `{milestone}` (expected M0..M8)"
                        ),
                    );
                    let _ = pf.fail(());
                    return Err(fields.fail(err));
                }
                let part = match pf.require_str("part") {
                    Ok(p) => p,
                    Err(e) => return Err(fields.fail(ObligationError::from(e))),
                };
                if part.trim().is_empty() {
                    let err = ObligationError::validation(
                        Some(row_id.to_owned()),
                        Some("due"),
                        format!("`due[{pidx}].part` must be non-empty"),
                    );
                    let _ = pf.fail(());
                    return Err(fields.fail(err));
                }
                if let Err(e) = pf.finish() {
                    return Err(fields.fail(ObligationError::from(e)));
                }
                parts.push(DuePart { milestone, part });
            }
            Ok(DueSpec::Parts(parts))
        }
        other => Err(fields.fail(ObligationError::validation(
            Some(row_id.to_owned()),
            Some("due"),
            format!(
                "`due` expected milestone string or array of {{ milestone, part }}, found {}",
                other.type_name()
            ),
        ))),
    }
}

fn require_str_named(
    fields: &mut Fields,
    key: &str,
    row_id: &str,
    allow_empty: bool,
) -> Result<String, ObligationError> {
    let val = match fields.require_str(key) {
        Ok(s) => s,
        Err(err) => {
            return Err(ObligationError::validation(
                Some(row_id.to_owned()),
                Some(key),
                err.to_string(),
            ));
        }
    };
    if !allow_empty && val.trim().is_empty() {
        return Err(fields.fail(ObligationError::validation(
            Some(row_id.to_owned()),
            Some(key),
            format!("`{key}` must be non-empty"),
        )));
    }
    Ok(val)
}

fn parse_obligation_row(
    tbl: Table,
    idx: usize,
    repo_root: Option<&Path>,
) -> Result<ObligationRow, ObligationError> {
    let ctx = format!("obligation[{idx}]");
    let mut f = Fields::new(tbl, &ctx);

    let id = require_str_named(&mut f, "id", &ctx, false)?;
    if !is_valid_obligation_id(&id) {
        return Err(f.fail(ObligationError::validation(
            Some(id.clone()),
            Some("id"),
            format!("identifier `{id}` does not match `PO-[A-Z]+-[0-9]{{2}}`"),
        )));
    }

    let statement = require_str_named(&mut f, "statement", &id, false)?;
    let mechanism = parse_string_array(&mut f, "mechanism", &id, false)?;
    let derivation = require_str_named(&mut f, "derivation", &id, false)?;
    if derivation != "none" && !is_safe_rel_path(&derivation) {
        return Err(f.fail(ObligationError::validation(
            Some(id.clone()),
            Some("derivation"),
            format!("derivation `{derivation}` must be `none` or a repository-relative path"),
        )));
    }

    let discharge = require_str_named(&mut f, "discharge", &id, false)?;
    let due = parse_due_spec(&mut f, &id)?;

    let status_raw = require_str_named(&mut f, "status", &id, false)?;
    let Some(status) = ObligationStatus::parse(&status_raw) else {
        return Err(f.fail(ObligationError::validation(
            Some(id.clone()),
            Some("status"),
            format!(
                "invalid status `{status_raw}` (expected one of open, derivation-on-file, discharged, failed)"
            ),
        )));
    };

    let record = require_str_named(&mut f, "record", &id, false)?;
    if record != "none" && !is_safe_rel_path(&record) {
        return Err(f.fail(ObligationError::validation(
            Some(id.clone()),
            Some("record"),
            format!("record `{record}` must be `none` or a repository-relative path"),
        )));
    }

    let claim_ids = parse_string_array(&mut f, "claim_ids", &id, true)?;
    let gate = require_str_named(&mut f, "gate", &id, true)?;
    if !gate.is_empty() && !is_valid_gate_id(&gate) {
        return Err(f.fail(ObligationError::validation(
            Some(id.clone()),
            Some("gate"),
            format!("invalid gate identifier `{gate}`"),
        )));
    }

    let recorded_by = require_str_named(&mut f, "recorded_by", &id, true)?;
    f.finish()?;

    if status == ObligationStatus::Discharged && claim_ids.is_empty() {
        return Err(ObligationError::validation(
            Some(id),
            Some("claim_ids"),
            "discharged obligation requires at least one claim identifier",
        ));
    }

    if matches!(
        status,
        ObligationStatus::DerivationOnFile | ObligationStatus::Discharged
    ) && derivation != "none"
        && let Some(root) = repo_root
        && !root.join(&derivation).is_file()
    {
        return Err(ObligationError::validation(
            Some(id),
            Some("derivation"),
            format!("derivation file `{derivation}` does not exist under repository root"),
        ));
    }

    Ok(ObligationRow {
        id,
        statement,
        mechanism,
        derivation,
        discharge,
        due,
        status,
        record,
        claim_ids,
        gate,
        recorded_by,
    })
}

/// Source scan forbidding any second obligations file outside
/// `crates/frob-conformance/registry/obligations.toml` (e.g. `registries/obligations.toml`).
///
/// Ignores hidden/dot directories (`.git`, `.rch-tmp`, `.beads`, ...), build/scratch
/// directories (`target`, `planning`, `toml-test`), and `std::env::temp_dir()` when the
/// active temp directory sits inside `repo_root` (as on RCH workers using `.rch-tmp`).
#[must_use]
pub fn find_duplicate_obligation_files(repo_root: &Path) -> Vec<String> {
    let temp_dir = std::env::temp_dir();
    find_duplicate_obligation_files_excluding(repo_root, Some(&temp_dir))
}

/// Like [`find_duplicate_obligation_files`], additionally skipping `extra_temp_dir` whenever
/// it resolves to a proper subdirectory of `repo_root`.
#[must_use]
pub fn find_duplicate_obligation_files_excluding(
    repo_root: &Path,
    extra_temp_dir: Option<&Path>,
) -> Vec<String> {
    let canon_root = fs::canonicalize(repo_root).unwrap_or_else(|_| repo_root.to_path_buf());
    let skip_subdir = extra_temp_dir.and_then(|td| {
        let canon_td = fs::canonicalize(td).unwrap_or_else(|_| td.to_path_buf());
        if canon_td.starts_with(&canon_root) && canon_td != canon_root {
            Some(canon_td)
        } else {
            None
        }
    });
    let mut found = Vec::new();
    walk_for_obligations(repo_root, repo_root, skip_subdir.as_deref(), &mut found);
    found.sort();
    found
}

fn walk_for_obligations(
    root: &Path,
    dir: &Path,
    skip_subdir: Option<&Path>,
    out: &mut Vec<String>,
) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
        let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if path.is_dir() {
            if name.starts_with('.') || matches!(name, "target" | "planning" | "toml-test") {
                continue;
            }
            if let Some(skip) = skip_subdir
                && (path == skip || fs::canonicalize(&path).map(|c| c == skip).unwrap_or(false))
            {
                continue;
            }
            walk_for_obligations(root, &path, skip_subdir, out);
        } else if path.is_file() && name.ends_with(".toml") {
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            if rel == OBLIGATIONS_PATH {
                continue;
            }
            let lower = name.to_ascii_lowercase();
            if lower == "obligations.toml"
                || lower.starts_with("obligations_")
                || lower.starts_with("obligations-")
            {
                out.push(rel);
            }
        }
    }
}

/// Exact acceptance-bound recomputations and Atelier pinned-row verification (`N28cp2-01`).
pub mod bounds {
    use super::ObligationRegistry;

    /// Exact smallest integer `c` such that `P(Binomial(n, p_num / p_den) > c) <= alpha_num / alpha_den`.
    ///
    /// Computes probabilities stably around the mode in `f64` (log-free ratio recurrence from
    /// the mode outward, normalized to sum 1.0, then summed strictly from the right tail `k = n`
    /// downward). Deterministic D0.
    #[must_use]
    pub fn binomial_upper_crit(
        n: u32,
        p_num: u64,
        p_den: u64,
        alpha_num: u64,
        alpha_den: u64,
    ) -> u32 {
        let p = p_num as f64 / p_den as f64;
        let q = 1.0 - p;
        let alpha = alpha_num as f64 / alpha_den as f64;
        let n_usize = n as usize;
        let mode = (((n as f64 + 1.0) * p).floor() as usize).min(n_usize);

        let mut weights = vec![0.0f64; n_usize + 1];
        weights[mode] = 1.0;

        // Walk right from mode to n.
        let ratio_pq = p / q;
        let mut w = 1.0f64;
        for k in mode..n_usize {
            w *= ((n_usize - k) as f64 / (k + 1) as f64) * ratio_pq;
            weights[k + 1] = w;
            if w == 0.0 {
                break;
            }
        }

        // Walk left from mode down to 0.
        let ratio_qp = q / p;
        let mut w_left = 1.0f64;
        for k in (1..=mode).rev() {
            w_left *= (k as f64 / (n_usize - k + 1) as f64) * ratio_qp;
            weights[k - 1] = w_left;
            if w_left == 0.0 {
                break;
            }
        }

        // Sum outward from smaller tails inward for numerical stability.
        let mut total = 0.0f64;
        for &val in &weights {
            total += val;
        }

        // Find smallest c such that P(X > c) <= alpha by accumulating tail from k = n downward.
        let mut tail = 0.0f64;
        for c in (0..=n_usize).rev() {
            // `tail` currently equals P(X > c).
            let p_gt_c = tail / total;
            let next_tail = tail + weights[c];
            let p_ge_c = next_tail / total;
            if p_gt_c <= alpha && (c == 0 || p_ge_c > alpha) {
                return c as u32;
            }
            tail = next_tail;
        }
        0
    }

    /// Exact binomial coefficient `C(n, 2) = n * (n - 1) / 2`.
    #[must_use]
    pub const fn choose_2(n: u64) -> u64 {
        n * (n - 1) / 2
    }

    /// Exact 5th percentile of `Beta(38, 2)`, the unique root in `(0, 1)` of
    /// `39 * x^38 - 38 * x^39 = 0.05` (equals `0.8840478512...`, rounding to `0.8840`).
    #[must_use]
    pub fn beta_38_2_fifth_percentile() -> f64 {
        let mut lo = 0.0f64;
        let mut hi = 1.0f64;
        for _ in 0..100 {
            let mid = 0.5 * (lo + hi);
            let x38 = mid.powi(38);
            let cdf = 39.0 * x38 - 38.0 * x38 * mid;
            if cdf < 0.05 {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        0.5 * (lo + hi)
    }

    /// Verify all ten `PO-ATEL-01`..`PO-ATEL-10` identifiers exist in `reg` and every
    /// tabulated numerical acceptance bound matches exact recomputation (`N28cp2-01`).
    pub fn verify_atelier_inventory_and_bounds(
        reg: &ObligationRegistry,
    ) -> Result<(), Vec<String>> {
        let mut errors = Vec::new();
        for i in 1..=10u32 {
            let id = format!("PO-ATEL-{i:02}");
            if !reg.contains(&id) {
                errors.push(format!("missing required Atelier obligation `{id}`"));
            }
        }

        let c_alpha_plus = binomial_upper_crit(10_000, 1, 100, 1, 1_000);
        let c_alpha_minus = binomial_upper_crit(10_000, 5, 100, 1, 1_000);
        let c_race = binomial_upper_crit(512, 5, 100, 1, 1_000);
        let pairs_64 = choose_2(66);
        let pairs_86 = choose_2(88);
        let beta_q05 = beta_38_2_fifth_percentile();
        let beta_q05_str = format!("{beta_q05:.4}");

        if let Some(r1) = reg.get("PO-ATEL-01") {
            let needle_plus = format!("at most {c_alpha_plus} of 10^4");
            let needle_minus = format!("at most {c_alpha_minus} of 10^4");
            if !r1.discharge.contains(&needle_plus) {
                errors.push(format!(
                    "PO-ATEL-01 discharge missing recomputed alpha+ bound `{needle_plus}`"
                ));
            }
            if !r1.discharge.contains(&needle_minus) {
                errors.push(format!(
                    "PO-ATEL-01 discharge missing recomputed alpha- bound `{needle_minus}`"
                ));
            }
        }

        if let Some(r2) = reg.get("PO-ATEL-02") {
            let p64_fmt = format_commas(pairs_64);
            let p86_fmt = format_commas(pairs_86);
            if !r2.discharge.contains(&p64_fmt) {
                errors.push(format!(
                    "PO-ATEL-02 discharge missing recomputed C(66,2) = `{p64_fmt}`"
                ));
            }
            if !r2.discharge.contains(&p86_fmt) {
                errors.push(format!(
                    "PO-ATEL-02 discharge missing recomputed C(88,2) = `{p86_fmt}`"
                ));
            }
        }

        if let Some(r3) = reg.get("PO-ATEL-03")
            && !r3.discharge.contains(&beta_q05_str)
        {
            errors.push(format!(
                "PO-ATEL-03 discharge missing recomputed Beta(38,2) 5th percentile `{beta_q05_str}`"
            ));
        }

        if let Some(r4) = reg.get("PO-ATEL-04") {
            let needle_race = format!("at most {c_race} of 512");
            if !r4.discharge.contains(&needle_race) {
                errors.push(format!(
                    "PO-ATEL-04 discharge missing recomputed race bound `{needle_race}`"
                ));
            }
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }

    fn format_commas(n: u64) -> String {
        let s = n.to_string();
        let bytes = s.as_bytes();
        let mut out = String::with_capacity(s.len() + s.len() / 3);
        for (idx, &b) in bytes.iter().enumerate() {
            if idx > 0 && (bytes.len() - idx).is_multiple_of(3) {
                out.push(',');
            }
            out.push(b as char);
        }
        out
    }
}

/// Deterministic D0 canonical JSON report for `registry_report obligations` (`N28cp2-01`).
pub struct ObligationsReport<'a> {
    pub schema: &'a str,
    pub chapter: Option<&'a str>,
    pub rows: Vec<&'a ObligationRow>,
}

impl<'a> ObligationsReport<'a> {
    /// Construct a report from `reg`, optionally filtered to `chapter`.
    #[must_use]
    pub fn from_registry(reg: &'a ObligationRegistry, chapter: Option<&'a str>) -> Self {
        Self {
            schema: &reg.schema,
            chapter,
            rows: reg.rows_for_chapter(chapter),
        }
    }

    /// Render canonical D0 JSON bytes via `frob_core::canon`.
    pub fn to_canonical_json(&self) -> Result<String, CanonError> {
        let bytes = canon::to_canonical(self)?;
        Ok(bytes.as_str().to_owned())
    }
}

impl Canonical for ObligationsReport<'_> {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        let mut open = 0i64;
        let mut derivation_on_file = 0i64;
        let mut discharged = 0i64;
        let mut failed = 0i64;
        let mut due_in_parts = 0i64;
        let mut derivation_paths = 0i64;
        let mut by_due: BTreeMap<&str, i64> = BTreeMap::new();

        for row in &self.rows {
            match row.status {
                ObligationStatus::Open => open += 1,
                ObligationStatus::DerivationOnFile => derivation_on_file += 1,
                ObligationStatus::Discharged => discharged += 1,
                ObligationStatus::Failed => failed += 1,
            }
            if row.due.is_parts() {
                due_in_parts += 1;
            }
            if row.has_derivation_path() {
                derivation_paths += 1;
            }
            for m in row.due.milestones() {
                *by_due.entry(m).or_insert(0) += 1;
            }
        }

        w.object(|o| {
            o.str("chapter", self.chapter.unwrap_or("all"))?;
            o.object("counts", |co| {
                co.object("by_due", |do_| {
                    for (m, cnt) in &by_due {
                        do_.int53(m, *cnt)?;
                    }
                    Ok(())
                })?;
                co.object("by_status", |so| {
                    so.int53("derivation_on_file", derivation_on_file)?;
                    so.int53("discharged", discharged)?;
                    so.int53("failed", failed)?;
                    so.int53("open", open)?;
                    Ok(())
                })?;
                co.int53("derivation_paths", derivation_paths)?;
                co.int53("due_in_parts", due_in_parts)?;
                co.int53("total", self.rows.len() as i64)?;
                Ok(())
            })?;
            o.bool("ok", true)?;
            o.array("rows", |arr| {
                for row in &self.rows {
                    arr.push_object(|ro| {
                        ro.array("claim_ids", |ca| {
                            for cid in &row.claim_ids {
                                ca.push_str(cid);
                            }
                            Ok(())
                        })?;
                        ro.str("derivation", &row.derivation)?;
                        ro.str("discharge", &row.discharge)?;
                        match &row.due {
                            DueSpec::Single(m) => ro.str("due", m)?,
                            DueSpec::Parts(parts) => ro.array("due", |da| {
                                for p in parts {
                                    da.push_object(|po| {
                                        po.str("milestone", &p.milestone)?;
                                        po.str("part", &p.part)?;
                                        Ok(())
                                    })?;
                                }
                                Ok(())
                            })?,
                        }
                        ro.str("gate", &row.gate)?;
                        ro.str("id", &row.id)?;
                        ro.array("mechanism", |ma| {
                            for m in &row.mechanism {
                                ma.push_str(m);
                            }
                            Ok(())
                        })?;
                        ro.str("record", &row.record)?;
                        ro.str("recorded_by", &row.recorded_by)?;
                        ro.str("statement", &row.statement)?;
                        ro.str("status", row.status.as_str())?;
                        Ok(())
                    })?;
                }
                Ok(())
            })?;
            o.str("schema", self.schema)?;
            Ok(())
        })
    }
}
