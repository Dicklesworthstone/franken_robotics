#![deny(unsafe_code)]

//! Incumbent capability register and prior-art detector (`N00-13`, §1 preamble, §1.1, §1.4,
//! `GATE-TENFOLD-01`).
//!
//! Loads `crates/frob-conformance/registry/incumbent_audit.toml` (`frob.incumbent-audit/1`),
//! verifies every `SRC-*` key against `registries/sources.toml`, enforces M0 re-audit status
//! and `figure-by-eye` uncertainty invariants, validates figure citations from differentiator
//! wordings / parity thresholds / Amdahl ledger (`N00-15`, `N00-18`), surfaces bound
//! identifiers on contradicted rows, and exposes [`prior_art::presented_as_new`].
//!
//! Determinism class D0; zero `unsafe`; zero stdout/stderr printing (rule L-7);
//! pure `std` over `frob_core::registry::toml` and `frob_core::registry::sources`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::Path;

use frob_core::registry::sources::SourceRegister;
use frob_core::registry::toml::{self, Fields, Spanned, TomlError, Value};

/// Required `schema` header of `incumbent_audit.toml`.
pub const INCUMBENT_AUDIT_SCHEMA: &str = "frob.incumbent-audit/1";

/// Workspace-relative path of the incumbent capability register.
pub const INCUMBENT_AUDIT_REL: &str = "crates/frob-conformance/registry/incumbent_audit.toml";

/// Novelty words that turn a prior-art topic mention into a novelty claim (`N00-13` step 4).
pub const NOVELTY_WORDS: &[&str] = &["first", "new", "novel", "only", "unlike"];

/// Required bound identifiers that must appear in at least one row's `binds` (`N00-13` AC 2).
pub const REQUIRED_BINDS: &[&str] = &[
    "N1", "N3", "N4", "N5", "N9", "N10", "N11", "N12", "BET-06", "BET-09", "BET-15", "BET-27",
];

/// How a documented incumbent fact or figure was obtained (`N00-13` step 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum HowRead {
    RawText,
    FigureByEye,
    Derived,
}

impl HowRead {
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "raw-text" => Some(Self::RawText),
            "figure-by-eye" => Some(Self::FigureByEye),
            "derived" => Some(Self::Derived),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RawText => "raw-text",
            Self::FigureByEye => "figure-by-eye",
            Self::Derived => "derived",
        }
    }
}

impl fmt::Display for HowRead {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Lifecycle status of an incumbent capability row (`N00-13` step 1 & `N00-14`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AuditStatus {
    Documented,
    ReproducedAtM0,
    ContradictedAtM0,
    NotExecutable,
}

impl AuditStatus {
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "documented" => Some(Self::Documented),
            "reproduced-at-M0" => Some(Self::ReproducedAtM0),
            "contradicted-at-M0" => Some(Self::ContradictedAtM0),
            "not-executable" => Some(Self::NotExecutable),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Documented => "documented",
            Self::ReproducedAtM0 => "reproduced-at-M0",
            Self::ContradictedAtM0 => "contradicted-at-M0",
            Self::NotExecutable => "not-executable",
        }
    }
}

impl fmt::Display for AuditStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One typed numerical figure attached to an incumbent capability row (`N00-13` step 1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditFigure {
    pub id: String,
    pub name: String,
    pub value: String,
    pub unit: String,
    pub hardware: String,
    pub source: String,
    pub how_read: HowRead,
    pub uncertainty: String,
}

/// One `[[incumbent_capability]]` row (`IA-01` .. `IA-21`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncumbentCapability {
    pub id: String,
    pub capability: String,
    pub documented: String,
    pub figures: Vec<AuditFigure>,
    pub sources: Vec<String>,
    pub versions: Vec<String>,
    pub how_read: HowRead,
    pub consequence: String,
    pub binds: Vec<String>,
    pub status: AuditStatus,
    pub m0_record: String,
    pub not_executable_reason: String,
}

/// Stable identifier of a `[[prior_art]]` record (e.g. `"PA-04"`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PriorArtId(pub String);

impl PriorArtId {
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for PriorArtId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// One `[[prior_art]]` record naming a topic already solved elsewhere (`N00-13` step 4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PriorArtRecord {
    pub id: String,
    pub topic: String,
    pub sources: Vec<String>,
    pub patterns: Vec<String>,
}

/// Counts of capability rows by [`AuditStatus`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StatusCounts {
    pub documented: usize,
    pub reproduced_at_m0: usize,
    pub contradicted_at_m0: usize,
    pub not_executable: usize,
}

impl StatusCounts {
    #[must_use]
    pub const fn total(self) -> usize {
        self.documented + self.reproduced_at_m0 + self.contradicted_at_m0 + self.not_executable
    }
}

/// Typed error code emitted by the incumbent audit loader.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuditErrorCode {
    Io,
    Schema,
    DuplicateId,
    StatusMissingM0Record,
    StatusUnexpectedM0Record,
    NotExecutableMissingReason,
    FigureByEyeMissingUncertainty,
}

impl AuditErrorCode {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Io => "ia.io",
            Self::Schema => "ia.schema",
            Self::DuplicateId => "ia.duplicate-id",
            Self::StatusMissingM0Record => "ia.status-missing-m0-record",
            Self::StatusUnexpectedM0Record => "ia.status-unexpected-m0-record",
            Self::NotExecutableMissingReason => "ia.not-executable-missing-reason",
            Self::FigureByEyeMissingUncertainty => "ia.figure-by-eye-missing-uncertainty",
        }
    }
}

/// Typed error returned by [`load`] and [`parse_str`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditError {
    pub code: AuditErrorCode,
    pub path: String,
    pub detail: String,
}

impl AuditError {
    fn new(code: AuditErrorCode, path: &str, detail: impl Into<String>) -> Self {
        Self {
            code,
            path: path.to_owned(),
            detail: detail.into(),
        }
    }

    fn schema(path: &str, detail: impl Into<String>) -> Self {
        Self::new(AuditErrorCode::Schema, path, detail)
    }

    #[must_use]
    pub const fn code_str(&self) -> &'static str {
        self.code.as_str()
    }
}

impl fmt::Display for AuditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}] {}: {}", self.code.as_str(), self.path, self.detail)
    }
}

impl std::error::Error for AuditError {}

/// Consistency finding produced when checking figure citations against the audit register.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsistencyFinding {
    pub caller: String,
    pub figure_id: String,
    pub detail: String,
}

/// Loaded, validated incumbent capability register (`frob.incumbent-audit/1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncumbentAudit {
    pub schema: String,
    pub capabilities: Vec<IncumbentCapability>,
    pub prior_art: Vec<PriorArtRecord>,
    by_id: BTreeMap<String, usize>,
    figure_index: BTreeMap<String, (usize, usize)>,
}

impl IncumbentAudit {
    /// Look up an incumbent capability row by exact ID (`"IA-01"` .. `"IA-21"`).
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&IncumbentCapability> {
        self.by_id.get(id).map(|&idx| &self.capabilities[idx])
    }

    /// Look up a `[[prior_art]]` record by exact ID (`"PA-01"` ..).
    #[must_use]
    pub fn prior_art_by_id(&self, id: &str) -> Option<&PriorArtRecord> {
        self.prior_art.iter().find(|rec| rec.id == id)
    }

    /// Resolve a cited figure identifier to its unique owning capability row and typed figure.
    pub fn resolve_figure(
        &self,
        figure_id: &str,
    ) -> Result<(&IncumbentCapability, &AuditFigure), String> {
        let Some(&(cap_idx, fig_idx)) = self.figure_index.get(figure_id) else {
            return Err(format!(
                "cited figure `{figure_id}` has no record in incumbent_audit.toml"
            ));
        };
        let cap = &self.capabilities[cap_idx];
        let fig = &cap.figures[fig_idx];
        Ok((cap, fig))
    }

    /// Consistency check (`N00-13` step 3): every `(caller, figure_id)` cited by a differentiator
    /// wording, parity gate threshold, or Amdahl ledger must resolve to exactly one typed figure.
    #[must_use]
    pub fn check_figure_citations(&self, citations: &[(&str, &str)]) -> Vec<ConsistencyFinding> {
        let mut findings = Vec::new();
        for &(caller, figure_id) in citations {
            if let Err(detail) = self.resolve_figure(figure_id) {
                findings.push(ConsistencyFinding {
                    caller: caller.to_owned(),
                    figure_id: figure_id.to_owned(),
                    detail,
                });
            }
        }
        findings
    }

    /// Verify every source key referenced by `[[incumbent_capability]]`, its typed `figures`,
    /// and `[[prior_art]]` resolves in `registries/sources.toml`.
    pub fn verify_sources(&self, sources: &SourceRegister) -> Result<(), Vec<String>> {
        let mut missing = Vec::new();
        for cap in &self.capabilities {
            for sk in &cap.sources {
                if sources.get(sk).is_none() {
                    missing.push(format!("{}: unknown source key `{sk}`", cap.id));
                }
            }
            for fig in &cap.figures {
                if sources.get(&fig.source).is_none() {
                    missing.push(format!(
                        "{} figure `{}`: unknown source key `{}`",
                        cap.id, fig.id, fig.source
                    ));
                }
            }
        }
        for rec in &self.prior_art {
            for sk in &rec.sources {
                if sources.get(sk).is_none() {
                    missing.push(format!("{}: unknown source key `{sk}`", rec.id));
                }
            }
        }
        if missing.is_empty() {
            Ok(())
        } else {
            Err(missing)
        }
    }

    /// Return `(row_id, binds)` for every row whose status is [`AuditStatus::ContradictedAtM0`]
    /// (`N00-13` step 2: triggers review of every bound differentiator, bet, and parity target).
    #[must_use]
    pub fn review_targets_for_contradicted(&self) -> Vec<(&str, &[String])> {
        self.capabilities
            .iter()
            .filter(|c| c.status == AuditStatus::ContradictedAtM0)
            .map(|c| (c.id.as_str(), c.binds.as_slice()))
            .collect()
    }

    /// Return counts of capability rows grouped by [`AuditStatus`].
    #[must_use]
    pub fn status_counts(&self) -> StatusCounts {
        let mut counts = StatusCounts::default();
        for c in &self.capabilities {
            match c.status {
                AuditStatus::Documented => counts.documented += 1,
                AuditStatus::ReproducedAtM0 => counts.reproduced_at_m0 += 1,
                AuditStatus::ContradictedAtM0 => counts.contradicted_at_m0 += 1,
                AuditStatus::NotExecutable => counts.not_executable += 1,
            }
        }
        counts
    }

    /// Detect whether `sentence` presents a recorded prior-art topic as new (`N00-13` step 4):
    /// returns `Some(PriorArtId)` when `sentence` contains both a novelty word
    /// (`first`, `new`, `novel`, `only`, `unlike`) and any registered topic pattern.
    #[must_use]
    pub fn presented_as_new(&self, sentence: &str) -> Option<PriorArtId> {
        if !contains_novelty_word(sentence) {
            return None;
        }
        let lower = sentence.to_ascii_lowercase();
        for rec in &self.prior_art {
            if rec
                .patterns
                .iter()
                .any(|pat| !pat.is_empty() && lower.contains(&pat.to_ascii_lowercase()))
            {
                return Some(PriorArtId(rec.id.clone()));
            }
        }
        None
    }
}

/// Public prior-art detection entry point matching `N00-13` step 4 (`prior_art::presented_as_new`).
pub mod prior_art {
    use std::sync::OnceLock;

    use super::{INCUMBENT_AUDIT_REL, IncumbentAudit, PriorArtId, parse_str};

    static EMBEDDED_AUDIT: OnceLock<IncumbentAudit> = OnceLock::new();

    fn embedded_register() -> &'static IncumbentAudit {
        EMBEDDED_AUDIT.get_or_init(|| {
            parse_str(
                include_str!("../registry/incumbent_audit.toml"),
                INCUMBENT_AUDIT_REL,
            )
            .expect("embedded crates/frob-conformance/registry/incumbent_audit.toml must parse")
        })
    }

    /// Returns `Some(PriorArtId)` if `sentence` mentions a topic recorded in `[[prior_art]]`
    /// together with a novelty word (`"first"`, `"new"`, `"novel"`, `"only"`, `"unlike"`).
    #[must_use]
    pub fn presented_as_new(sentence: &str) -> Option<PriorArtId> {
        embedded_register().presented_as_new(sentence)
    }
}

fn contains_novelty_word(sentence: &str) -> bool {
    sentence
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .any(|w| {
            let lower = w.to_ascii_lowercase();
            NOVELTY_WORDS.contains(&lower.as_str())
        })
}

/// Load and validate `incumbent_audit.toml` from disk.
pub fn load(path: &Path) -> Result<IncumbentAudit, AuditError> {
    let display = path.display().to_string();
    let text = fs::read_to_string(path)
        .map_err(|e| AuditError::new(AuditErrorCode::Io, &display, format!("read: {e}")))?;
    parse_str(&text, &display)
}

/// Parse and validate `frob.incumbent-audit/1` from UTF-8 TOML text.
pub fn parse_str(input: &str, file: &str) -> Result<IncumbentAudit, AuditError> {
    let root = toml::parse(input.as_bytes())
        .map_err(|e: TomlError| AuditError::schema(file, e.to_string()))?;
    let mut rf = Fields::new(root, "root");
    let schema = rf
        .require_str("schema")
        .map_err(|e| AuditError::schema(file, e.to_string()))?;
    if schema != INCUMBENT_AUDIT_SCHEMA {
        return Err(AuditError::schema(
            file,
            format!("expected schema `{INCUMBENT_AUDIT_SCHEMA}`, got `{schema}`"),
        ));
    }
    let raw_caps = rf
        .opt_array("incumbent_capability")
        .map_err(|e| AuditError::schema(file, e.to_string()))?
        .unwrap_or_default();
    let raw_prior = rf
        .opt_array("prior_art")
        .map_err(|e| AuditError::schema(file, e.to_string()))?
        .unwrap_or_default();
    rf.finish()
        .map_err(|e| AuditError::schema(file, e.to_string()))?;

    let mut capabilities = Vec::with_capacity(raw_caps.len());
    let mut by_id = BTreeMap::new();
    let mut figure_index = BTreeMap::new();

    for (idx, item) in raw_caps.into_iter().enumerate() {
        let label = format!("incumbent_capability[{idx}]");
        let Value::Table(tbl) = item.value else {
            return Err(AuditError::schema(file, format!("{label}: expected table")));
        };
        let cap = parse_capability(tbl, file, &label)?;
        if by_id.contains_key(&cap.id) {
            return Err(AuditError::new(
                AuditErrorCode::DuplicateId,
                file,
                format!("duplicate incumbent_capability id `{}`", cap.id),
            ));
        }
        let cap_idx = capabilities.len();
        for (fig_idx, fig) in cap.figures.iter().enumerate() {
            if figure_index
                .insert(fig.id.clone(), (cap_idx, fig_idx))
                .is_some()
            {
                return Err(AuditError::new(
                    AuditErrorCode::DuplicateId,
                    file,
                    format!(
                        "duplicate figure id `{}` across incumbent_audit.toml",
                        fig.id
                    ),
                ));
            }
        }
        by_id.insert(cap.id.clone(), cap_idx);
        capabilities.push(cap);
    }

    let mut prior_art = Vec::with_capacity(raw_prior.len());
    let mut seen_pa = BTreeSet::new();
    for (idx, item) in raw_prior.into_iter().enumerate() {
        let label = format!("prior_art[{idx}]");
        let Value::Table(tbl) = item.value else {
            return Err(AuditError::schema(file, format!("{label}: expected table")));
        };
        let rec = parse_prior_art(tbl, file, &label)?;
        if !seen_pa.insert(rec.id.clone()) {
            return Err(AuditError::new(
                AuditErrorCode::DuplicateId,
                file,
                format!("duplicate prior_art id `{}`", rec.id),
            ));
        }
        prior_art.push(rec);
    }

    Ok(IncumbentAudit {
        schema,
        capabilities,
        prior_art,
        by_id,
        figure_index,
    })
}

fn is_valid_ia_id(id: &str) -> bool {
    let Some(num) = id.strip_prefix("IA-") else {
        return false;
    };
    num.len() == 2 && num.bytes().all(|b| b.is_ascii_digit())
}

fn is_valid_pa_id(id: &str) -> bool {
    let Some(num) = id.strip_prefix("PA-") else {
        return false;
    };
    num.len() == 2 && num.bytes().all(|b| b.is_ascii_digit())
}

fn parse_str_array(
    items: Vec<Spanned<Value>>,
    field: &str,
    file: &str,
    owner: &str,
) -> Result<Vec<String>, AuditError> {
    let mut out = Vec::with_capacity(items.len());
    for (idx, item) in items.into_iter().enumerate() {
        let Some(s) = item.value.as_str() else {
            return Err(AuditError::schema(
                file,
                format!("{owner}.{field}[{idx}] must be a string"),
            ));
        };
        if s.trim().is_empty() {
            return Err(AuditError::schema(
                file,
                format!("{owner}.{field}[{idx}] must be non-empty"),
            ));
        }
        out.push(s.to_owned());
    }
    Ok(out)
}

fn parse_figures(
    items: Option<Vec<Spanned<Value>>>,
    file: &str,
    owner: &str,
) -> Result<Vec<AuditFigure>, AuditError> {
    let Some(items) = items else {
        return Ok(Vec::new());
    };
    let mut out = Vec::with_capacity(items.len());
    for (idx, item) in items.into_iter().enumerate() {
        let label = format!("{owner}.figures[{idx}]");
        let Value::Table(tbl) = item.value else {
            return Err(AuditError::schema(file, format!("{label}: expected table")));
        };
        let mut f = Fields::new(tbl, label.clone());
        let id = f
            .require_str("id")
            .map_err(|e| AuditError::schema(file, e.to_string()))?;
        let name = f
            .require_str("name")
            .map_err(|e| AuditError::schema(file, e.to_string()))?;
        let value = f
            .require_str("value")
            .map_err(|e| AuditError::schema(file, e.to_string()))?;
        let unit = f
            .require_str("unit")
            .map_err(|e| AuditError::schema(file, e.to_string()))?;
        let hardware = f
            .require_str("hardware")
            .map_err(|e| AuditError::schema(file, e.to_string()))?;
        let source = f
            .require_str("source")
            .map_err(|e| AuditError::schema(file, e.to_string()))?;
        let how_str = f
            .require_str("how_read")
            .map_err(|e| AuditError::schema(file, e.to_string()))?;
        let uncertainty = f
            .opt_str("uncertainty")
            .map_err(|e| AuditError::schema(file, e.to_string()))?
            .unwrap_or_default();
        f.finish()
            .map_err(|e| AuditError::schema(file, e.to_string()))?;

        if id.trim().is_empty()
            || name.trim().is_empty()
            || value.trim().is_empty()
            || unit.trim().is_empty()
            || hardware.trim().is_empty()
            || source.trim().is_empty()
        {
            return Err(AuditError::schema(
                file,
                format!("{label}: id, name, value, unit, hardware, and source must be non-empty"),
            ));
        }
        let Some(how_read) = HowRead::parse(&how_str) else {
            return Err(AuditError::schema(
                file,
                format!("{label}: invalid how_read `{how_str}`"),
            ));
        };
        if how_read == HowRead::FigureByEye && uncertainty.trim().is_empty() {
            return Err(AuditError::new(
                AuditErrorCode::FigureByEyeMissingUncertainty,
                file,
                format!("{label} (`{id}`): figure-by-eye requires non-empty `uncertainty`"),
            ));
        }
        out.push(AuditFigure {
            id,
            name,
            value,
            unit,
            hardware,
            source,
            how_read,
            uncertainty,
        });
    }
    Ok(out)
}

fn parse_capability(
    tbl: toml::Table,
    file: &str,
    fallback_label: &str,
) -> Result<IncumbentCapability, AuditError> {
    let mut f = Fields::new(tbl, fallback_label);
    let id = f
        .require_str("id")
        .map_err(|e| AuditError::schema(file, e.to_string()))?;
    if !is_valid_ia_id(&id) {
        return Err(AuditError::schema(
            file,
            format!("invalid incumbent_capability id `{id}` (expected `IA-nn`)"),
        ));
    }
    let capability = f
        .require_str("capability")
        .map_err(|e| AuditError::schema(file, e.to_string()))?;
    let documented = f
        .require_str("documented")
        .map_err(|e| AuditError::schema(file, e.to_string()))?;
    let raw_figures = f
        .opt_array("figures")
        .map_err(|e| AuditError::schema(file, e.to_string()))?;
    let raw_sources = f
        .require_array("sources")
        .map_err(|e| AuditError::schema(file, e.to_string()))?;
    let raw_versions = f
        .require_array("versions")
        .map_err(|e| AuditError::schema(file, e.to_string()))?;
    let how_str = f
        .require_str("how_read")
        .map_err(|e| AuditError::schema(file, e.to_string()))?;
    let consequence = f
        .require_str("consequence")
        .map_err(|e| AuditError::schema(file, e.to_string()))?;
    let raw_binds = f
        .require_array("binds")
        .map_err(|e| AuditError::schema(file, e.to_string()))?;
    let status_str = f
        .require_str("status")
        .map_err(|e| AuditError::schema(file, e.to_string()))?;
    let m0_record = f
        .opt_str("m0_record")
        .map_err(|e| AuditError::schema(file, e.to_string()))?
        .unwrap_or_default();
    let not_executable_reason = f
        .opt_str("not_executable_reason")
        .map_err(|e| AuditError::schema(file, e.to_string()))?
        .unwrap_or_default();
    f.finish()
        .map_err(|e| AuditError::schema(file, e.to_string()))?;

    if capability.trim().is_empty() || documented.trim().is_empty() || consequence.trim().is_empty()
    {
        return Err(AuditError::schema(
            file,
            format!("{id}: capability, documented, and consequence must be non-empty"),
        ));
    }
    let sources = parse_str_array(raw_sources, "sources", file, &id)?;
    if sources.is_empty() {
        return Err(AuditError::schema(
            file,
            format!("{id}: sources must be non-empty"),
        ));
    }
    let versions = parse_str_array(raw_versions, "versions", file, &id)?;
    if versions.is_empty() {
        return Err(AuditError::schema(
            file,
            format!("{id}: versions must be non-empty"),
        ));
    }
    let binds = parse_str_array(raw_binds, "binds", file, &id)?;
    if binds.is_empty() {
        return Err(AuditError::schema(
            file,
            format!("{id}: binds must be non-empty"),
        ));
    }
    let Some(how_read) = HowRead::parse(&how_str) else {
        return Err(AuditError::schema(
            file,
            format!("{id}: invalid how_read `{how_str}`"),
        ));
    };
    let Some(status) = AuditStatus::parse(&status_str) else {
        return Err(AuditError::schema(
            file,
            format!("{id}: invalid status `{status_str}`"),
        ));
    };
    let figures = parse_figures(raw_figures, file, &id)?;

    if how_read == HowRead::FigureByEye
        && !figures
            .iter()
            .any(|fg| fg.how_read == HowRead::FigureByEye && !fg.uncertainty.trim().is_empty())
    {
        return Err(AuditError::new(
            AuditErrorCode::FigureByEyeMissingUncertainty,
            file,
            format!(
                "{id}: row with how_read = \"figure-by-eye\" must carry at least one figure-by-eye figure with stated uncertainty"
            ),
        ));
    }

    // Status <-> m0_record / not_executable_reason enforcement (`N00-13` AC 3).
    match status {
        AuditStatus::Documented => {
            if !m0_record.trim().is_empty() {
                return Err(AuditError::new(
                    AuditErrorCode::StatusUnexpectedM0Record,
                    file,
                    format!("{id}: status `documented` must not carry an `m0_record`"),
                ));
            }
        }
        AuditStatus::ReproducedAtM0 | AuditStatus::ContradictedAtM0 => {
            if m0_record.trim().is_empty() {
                return Err(AuditError::new(
                    AuditErrorCode::StatusMissingM0Record,
                    file,
                    format!("{id}: status `{status}` requires a non-empty `m0_record`"),
                ));
            }
        }
        AuditStatus::NotExecutable => {
            if m0_record.trim().is_empty() {
                return Err(AuditError::new(
                    AuditErrorCode::StatusMissingM0Record,
                    file,
                    format!("{id}: status `not-executable` requires a non-empty `m0_record`"),
                ));
            }
            if not_executable_reason.trim().is_empty() {
                return Err(AuditError::new(
                    AuditErrorCode::NotExecutableMissingReason,
                    file,
                    format!(
                        "{id}: status `not-executable` requires a non-empty `not_executable_reason`"
                    ),
                ));
            }
        }
    }

    Ok(IncumbentCapability {
        id,
        capability,
        documented,
        figures,
        sources,
        versions,
        how_read,
        consequence,
        binds,
        status,
        m0_record,
        not_executable_reason,
    })
}

fn parse_prior_art(
    tbl: toml::Table,
    file: &str,
    fallback_label: &str,
) -> Result<PriorArtRecord, AuditError> {
    let mut f = Fields::new(tbl, fallback_label);
    let id = f
        .require_str("id")
        .map_err(|e| AuditError::schema(file, e.to_string()))?;
    if !is_valid_pa_id(&id) {
        return Err(AuditError::schema(
            file,
            format!("invalid prior_art id `{id}` (expected `PA-nn`)"),
        ));
    }
    let topic = f
        .require_str("topic")
        .map_err(|e| AuditError::schema(file, e.to_string()))?;
    let raw_sources = f
        .require_array("sources")
        .map_err(|e| AuditError::schema(file, e.to_string()))?;
    let raw_patterns = f
        .require_array("patterns")
        .map_err(|e| AuditError::schema(file, e.to_string()))?;
    f.finish()
        .map_err(|e| AuditError::schema(file, e.to_string()))?;

    if topic.trim().is_empty() {
        return Err(AuditError::schema(
            file,
            format!("{id}: topic must be non-empty"),
        ));
    }
    let sources = parse_str_array(raw_sources, "sources", file, &id)?;
    let patterns = parse_str_array(raw_patterns, "patterns", file, &id)?;
    if sources.is_empty() || patterns.is_empty() {
        return Err(AuditError::schema(
            file,
            format!("{id}: sources and patterns must be non-empty"),
        ));
    }
    Ok(PriorArtRecord {
        id,
        topic,
        sources,
        patterns,
    })
}
