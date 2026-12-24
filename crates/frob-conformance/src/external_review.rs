#![deny(unsafe_code)]

//! External review rounds on the specification and bead set (`N00-30`, §0.6, Appendix K.1, K.5).
//!
//! Parses and validates `docs/provenance/external_review.toml`
//! (`schema = "frob.external_review/1"`), paired with append-only summary rounds in
//! `docs/provenance/review_log.toml` (Rounds 25..=28 covering Rounds A, B, C, and D).
//!
//! Determinism class D0; zero `unsafe`; prints nothing (rule L-7); strict TOML parsing via
//! `frob_core::registry::toml` (zero floats).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::Path;

use frob_core::registry::toml::{self, Fields, Spanned, Table, TomlError, Value};

use crate::review_log::ReviewLog;

/// Schema identifier of `docs/provenance/external_review.toml`.
pub const EXTERNAL_REVIEW_SCHEMA: &str = "frob.external_review/1";

/// Repository-relative path to the structured external review records.
pub const EXTERNAL_REVIEW_TOML_PATH: &str = "docs/provenance/external_review.toml";

/// Mandatory round codes required by `N00-30` AC1.
pub const REQUIRED_ROUND_CODES: &[&str] = &["A", "B", "C"];

/// Violation rule identifiers emitted by `N00-30` validation checks.
pub const RULE_MATERIAL_DIGEST_MISSING: &str = "ext_review.material-digest-missing";
pub const RULE_MATERIAL_DIGEST_INVALID: &str = "ext_review.material-digest-invalid";
pub const RULE_DISPOSITION_MISSING: &str = "ext_review.disposition-missing";
pub const RULE_APPLIED_REF_MISSING: &str = "ext_review.applied-ref-missing";
pub const RULE_INDEPENDENCE_MISSING: &str = "ext_review.independence-missing";
pub const RULE_NEGATIVE_CONTROL_FAILED: &str = "ext_review.negative-control-failed";
pub const RULE_COUNTS_MISMATCH: &str = "ext_review.counts-mismatch";
pub const RULE_STOP_RULE_MISMATCH: &str = "ext_review.stop-rule-mismatch";
pub const RULE_REQUIRED_ROUND_MISSING: &str = "ext_review.required-round-missing";
pub const RULE_ROUND_LINK_INVALID: &str = "ext_review.round-link-invalid";

/// Errors encountered while loading or parsing `docs/provenance/external_review.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExternalReviewError {
    Io(String),
    Toml(String),
    Schema(String),
}

impl fmt::Display for ExternalReviewError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(msg) => write!(f, "external_review I/O error: {msg}"),
            Self::Toml(msg) => write!(f, "external_review TOML error: {msg}"),
            Self::Schema(msg) => write!(f, "external_review schema error: {msg}"),
        }
    }
}

impl std::error::Error for ExternalReviewError {}

impl From<TomlError> for ExternalReviewError {
    fn from(err: TomlError) -> Self {
        Self::Toml(err.to_string())
    }
}

/// One structural or policy violation in `external_review.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalReviewViolation {
    pub rule: &'static str,
    pub subject: String,
    pub message: String,
}

impl fmt::Display for ExternalReviewViolation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} [{}]: {}", self.rule, self.subject, self.message)
    }
}

impl std::error::Error for ExternalReviewViolation {}

/// Finding severity (`critical | major | minor`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ExternalSeverity {
    Critical,
    Major,
    Minor,
}

impl ExternalSeverity {
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "critical" => Some(Self::Critical),
            "major" => Some(Self::Major),
            "minor" => Some(Self::Minor),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Critical => "critical",
            Self::Major => "major",
            Self::Minor => "minor",
        }
    }
}

/// Finding disposition (`applied | rejected | deferred`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalDisposition {
    Applied,
    Rejected,
    Deferred,
}

impl ExternalDisposition {
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "applied" => Some(Self::Applied),
            "rejected" => Some(Self::Rejected),
            "deferred" => Some(Self::Deferred),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Applied => "applied",
            Self::Rejected => "rejected",
            Self::Deferred => "deferred",
        }
    }
}

/// Finding resolution status (`open | closed`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalFindingStatus {
    Open,
    Closed,
}

impl ExternalFindingStatus {
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "open" => Some(Self::Open),
            "closed" => Some(Self::Closed),
            _ => None,
        }
    }
}

/// One planted error record in the pre-Round-B negative control of the process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlantedControlRecord {
    pub id: String,
    pub kind: String,
    pub source_path: String,
    pub detected_finding_id: String,
    pub caught: bool,
    pub summary: String,
}

/// Pre-Round-B negative control section (`[negative_control]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessNegativeControl {
    pub executed_before_round: String,
    pub reviewer_role: String,
    pub independence_statement: String,
    pub planted_count: u32,
    pub caught_count: u32,
    pub required_min_caught: u32,
    pub passed: bool,
    pub plants: Vec<PlantedControlRecord>,
}

/// Reviewed material file with its SHA-256 digest at `reviewed_commit`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaterialDigest {
    pub key: String,
    pub path: String,
    pub sha256: String,
    pub milestone: String,
    pub unit: String,
}

/// Severity counts declared on a round.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoundSeverityCounts {
    pub critical: u32,
    pub major: u32,
    pub minor: u32,
}

/// One external review finding (`[[round.finding]]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalFinding {
    pub id: String,
    pub severity: ExternalSeverity,
    pub location: String,
    pub bead: String,
    pub bead_status_at_review: String,
    pub statement: String,
    pub evidence: String,
    pub replacement: String,
    pub disposition: Option<ExternalDisposition>,
    pub disposition_ref: String,
    pub status: ExternalFindingStatus,
}

/// One external review round (`[[round]]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalRound {
    pub code: String,
    pub review_log_round: u32,
    pub date: String,
    pub title: String,
    pub reviewer_role: String,
    pub independence_statement: String,
    pub charter: Vec<String>,
    pub counts: RoundSeverityCounts,
    pub stop_rule_met: bool,
    pub materials: Vec<MaterialDigest>,
    pub findings: Vec<ExternalFinding>,
}

/// Complete parsed external review log (`docs/provenance/external_review.toml`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalReview {
    pub schema: String,
    pub bead: String,
    pub reviewed_commit: String,
    pub review_date: String,
    pub round_c_seed: u32,
    pub stop_rule_max_critical: u32,
    pub stop_rule_max_major: u32,
    pub same_family_limits_status: String,
    pub owner_proceed_decision: String,
    pub negative_control: ProcessNegativeControl,
    pub rounds: Vec<ExternalRound>,
}

impl ExternalReview {
    /// Load and parse `docs/provenance/external_review.toml` beneath `repo_root`.
    pub fn load(repo_root: &Path) -> Result<Self, ExternalReviewError> {
        let path = repo_root.join(EXTERNAL_REVIEW_TOML_PATH);
        let bytes = fs::read(&path).map_err(|e| {
            ExternalReviewError::Io(format!("failed to read `{}`: {e}", path.display()))
        })?;
        Self::from_bytes(&bytes)
    }

    /// Parse `external_review.toml` from raw UTF-8 bytes using `frob_core::registry::toml`.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, ExternalReviewError> {
        let root = toml::parse(bytes)?;
        let mut f = Fields::new(root, "external_review");

        let schema = require_non_empty(&mut f, "schema", "external_review")?;
        if schema != EXTERNAL_REVIEW_SCHEMA {
            return Err(ExternalReviewError::Schema(format!(
                "expected schema `{EXTERNAL_REVIEW_SCHEMA}`, found `{schema}`"
            )));
        }
        let bead = require_non_empty(&mut f, "bead", "external_review")?;
        let reviewed_commit = require_non_empty(&mut f, "reviewed_commit", "external_review")?;
        let review_date = require_non_empty(&mut f, "review_date", "external_review")?;
        let round_c_seed = require_u32(&mut f, "round_c_seed", "external_review")?;
        let stop_rule_max_critical =
            require_u32(&mut f, "stop_rule_max_critical", "external_review")?;
        let stop_rule_max_major = require_u32(&mut f, "stop_rule_max_major", "external_review")?;
        let same_family_limits_status =
            require_non_empty(&mut f, "same_family_limits_status", "external_review")?;
        let owner_proceed_decision = f.require_str("owner_proceed_decision")?;

        let nc_tbl = f.require_table("negative_control")?;
        let negative_control = parse_negative_control(nc_tbl)?;

        let raw_rounds = f.require_array("round")?;
        f.finish()?;

        let mut seen_ids = BTreeSet::new();
        let mut rounds = Vec::with_capacity(raw_rounds.len());
        for (idx, item) in raw_rounds.into_iter().enumerate() {
            let tbl = expect_table(item, &format!("round[{idx}]"))?;
            rounds.push(parse_round(tbl, idx, &mut seen_ids)?);
        }

        Ok(Self {
            schema,
            bead,
            reviewed_commit,
            review_date,
            round_c_seed,
            stop_rule_max_critical,
            stop_rule_max_major,
            same_family_limits_status,
            owner_proceed_decision,
            negative_control,
            rounds,
        })
    }

    /// Count all findings currently `open` with `severity == Critical`.
    #[must_use]
    pub fn open_critical_count(&self) -> usize {
        self.rounds
            .iter()
            .flat_map(|r| r.findings.iter())
            .filter(|f| {
                f.severity == ExternalSeverity::Critical && f.status == ExternalFindingStatus::Open
            })
            .count()
    }

    /// Return `true` iff `N00-30` is genuinely complete: all required rounds (`A`, `B`, `C`)
    /// are recorded with valid digests, independence statements, dispositions, and passed
    /// pre-Round-B negative control, **zero critical findings are open**, and the required
    /// rounds meet the stop rule (or an explicit owner proceed decision is recorded).
    #[must_use]
    pub fn review_complete(&self) -> bool {
        if !validate_external_review(self).is_empty() {
            return false;
        }
        if self.open_critical_count() > 0 {
            return false;
        }
        let required_stop_ok = REQUIRED_ROUND_CODES.iter().all(|req| {
            self.rounds
                .iter()
                .filter(|r| r.code == *req)
                .max_by_key(|r| r.review_log_round)
                .is_some_and(|r| r.stop_rule_met)
        });
        required_stop_ok || !self.owner_proceed_decision.trim().is_empty()
    }
}

/// Top-level helper matching `N00-30` test plan naming (`review_complete()`).
#[must_use]
pub fn review_complete(review: &ExternalReview) -> bool {
    review.review_complete()
}

/// Validate all structural invariants of `ExternalReview` (digests, dispositions,
/// applied change references, independence statements, negative control, and counts).
#[must_use]
pub fn validate_external_review(review: &ExternalReview) -> Vec<ExternalReviewViolation> {
    let mut out = Vec::new();
    out.extend(validate_material_digests(review));
    out.extend(validate_dispositions(review));
    out.extend(validate_independence(review));
    out.extend(validate_counts_and_control(review));
    out
}

/// Verify every round carries at least one valid 64-hex SHA-256 material digest.
#[must_use]
pub fn validate_material_digests(review: &ExternalReview) -> Vec<ExternalReviewViolation> {
    let mut out = Vec::new();
    for round in &review.rounds {
        if round.materials.is_empty() {
            out.push(ExternalReviewViolation {
                rule: RULE_MATERIAL_DIGEST_MISSING,
                subject: format!("round:{}", round.code),
                message: format!("round `{}` has no material digests", round.code),
            });
            continue;
        }
        for mat in &round.materials {
            if mat.path.trim().is_empty() || mat.sha256.trim().is_empty() {
                out.push(ExternalReviewViolation {
                    rule: RULE_MATERIAL_DIGEST_MISSING,
                    subject: format!("round:{}:{}", round.code, mat.key),
                    message: format!("material `{}` missing path or sha256 digest", mat.key),
                });
            } else if !is_sha256_hex(&mat.sha256) {
                out.push(ExternalReviewViolation {
                    rule: RULE_MATERIAL_DIGEST_INVALID,
                    subject: format!("round:{}:{}", round.code, mat.key),
                    message: format!(
                        "material `{}` sha256 `{}` is not 64 lowercase hex chars",
                        mat.key, mat.sha256
                    ),
                });
            }
        }
    }
    out
}

/// Verify every finding carries a disposition and every `applied` finding carries a
/// non-empty tracker/commit change reference.
#[must_use]
pub fn validate_dispositions(review: &ExternalReview) -> Vec<ExternalReviewViolation> {
    let mut out = Vec::new();
    for round in &review.rounds {
        for fnd in &round.findings {
            match fnd.disposition {
                None => out.push(ExternalReviewViolation {
                    rule: RULE_DISPOSITION_MISSING,
                    subject: fnd.id.clone(),
                    message: format!("finding `{}` has no disposition", fnd.id),
                }),
                Some(ExternalDisposition::Applied) => {
                    if fnd.disposition_ref.trim().is_empty() {
                        out.push(ExternalReviewViolation {
                            rule: RULE_APPLIED_REF_MISSING,
                            subject: fnd.id.clone(),
                            message: format!(
                                "applied finding `{}` is missing tracker/commit change reference",
                                fnd.id
                            ),
                        });
                    }
                }
                Some(ExternalDisposition::Rejected | ExternalDisposition::Deferred) => {
                    if fnd.disposition_ref.trim().is_empty() {
                        out.push(ExternalReviewViolation {
                            rule: RULE_DISPOSITION_MISSING,
                            subject: fnd.id.clone(),
                            message: format!(
                                "finding `{}` ({}) is missing disposition_ref",
                                fnd.id,
                                fnd.disposition.map_or("", ExternalDisposition::as_str)
                            ),
                        });
                    }
                }
            }
        }
    }
    out
}

/// Verify every round's independence statement names who wrote the reviewed text and states
/// that the reviewer did not write it.
#[must_use]
pub fn validate_independence(review: &ExternalReview) -> Vec<ExternalReviewViolation> {
    let mut out = Vec::new();
    if !independence_statement_valid(&review.negative_control.independence_statement) {
        out.push(ExternalReviewViolation {
            rule: RULE_INDEPENDENCE_MISSING,
            subject: "negative_control".to_owned(),
            message: "negative_control independence statement must name author and deny reviewer authorship".to_owned(),
        });
    }
    for round in &review.rounds {
        if !independence_statement_valid(&round.independence_statement) {
            out.push(ExternalReviewViolation {
                rule: RULE_INDEPENDENCE_MISSING,
                subject: format!("round:{}", round.code),
                message: format!(
                    "round `{}` independence statement must name who wrote the reviewed text and that the reviewer did not",
                    round.code
                ),
            });
        }
    }
    out
}

/// Verify required rounds A/B/C exist, counts match findings, `stop_rule_met` follows from the
/// round's own counts, a repeated round follows its predecessor on changed text, and the
/// pre-Round-B negative control caught at least `required_min_caught` (minimum 2) of >= 3 planted
/// defects.
#[must_use]
pub fn validate_counts_and_control(review: &ExternalReview) -> Vec<ExternalReviewViolation> {
    let mut out = Vec::new();
    let nc = &review.negative_control;
    let actual_caught = nc.plants.iter().filter(|p| p.caught).count();
    if nc.executed_before_round != "B"
        || nc.planted_count < 3
        || nc.plants.len() != nc.planted_count as usize
        || actual_caught != nc.caught_count as usize
        || nc.required_min_caught < 2
        || nc.caught_count < nc.required_min_caught
        || !nc.passed
    {
        out.push(ExternalReviewViolation {
            rule: RULE_NEGATIVE_CONTROL_FAILED,
            subject: "negative_control".to_owned(),
            message: format!(
                "pre-Round-B negative control invalid or failed (caught {}/{}, required >= {})",
                nc.caught_count, nc.planted_count, nc.required_min_caught
            ),
        });
    }

    let mut seen_codes = BTreeSet::new();
    let mut seen_log_rounds = BTreeSet::new();
    let mut previous_by_code: BTreeMap<&str, &ExternalRound> = BTreeMap::new();
    for round in &review.rounds {
        seen_codes.insert(round.code.as_str());
        if !seen_log_rounds.insert(round.review_log_round) {
            out.push(ExternalReviewViolation {
                rule: RULE_ROUND_LINK_INVALID,
                subject: format!("round:{}", round.code),
                message: format!(
                    "round `{}` duplicates review_log_round {}",
                    round.code, round.review_log_round
                ),
            });
        }
        if let Some(previous) = previous_by_code.insert(round.code.as_str(), round) {
            let mut refuse = |why: String| {
                out.push(ExternalReviewViolation {
                    rule: RULE_ROUND_LINK_INVALID,
                    subject: format!("round:{}", round.code),
                    message: format!("repeated round `{}` {why}", round.code),
                });
            };
            if round.review_log_round <= previous.review_log_round {
                refuse(format!(
                    "review_log_round {} must exceed prior round {}",
                    round.review_log_round, previous.review_log_round
                ));
            }
            // A round is repeated because its text was corrected (step 7 of `N00-30`).
            if round
                .materials
                .iter()
                .all(|m| previous.materials.contains(m))
            {
                refuse("read no material that changed since its previous run".into());
            }
        }

        let mut c = 0u32;
        let mut m = 0u32;
        let mut n = 0u32;
        for fnd in &round.findings {
            match fnd.severity {
                ExternalSeverity::Critical => c += 1,
                ExternalSeverity::Major => m += 1,
                ExternalSeverity::Minor => n += 1,
            }
        }
        if round.counts.critical != c || round.counts.major != m || round.counts.minor != n {
            out.push(ExternalReviewViolation {
                rule: RULE_COUNTS_MISMATCH,
                subject: format!("round:{}", round.code),
                message: format!(
                    "round `{}` declared counts ({}/{}/{}) != actual ({c}/{m}/{n})",
                    round.code, round.counts.critical, round.counts.major, round.counts.minor
                ),
            });
        }
        // The rule is about what a full round found. Closing findings later does not change it.
        let expected_stop = c <= review.stop_rule_max_critical && m <= review.stop_rule_max_major;
        if round.stop_rule_met != expected_stop {
            out.push(ExternalReviewViolation {
                rule: RULE_STOP_RULE_MISMATCH,
                subject: format!("round:{}", round.code),
                message: format!(
                    "round `{}` stop_rule_met={} contradicts actual counts ({c} critical, {m} major; max {}/{})",
                    round.code,
                    round.stop_rule_met,
                    review.stop_rule_max_critical,
                    review.stop_rule_max_major
                ),
            });
        }
    }

    for req in REQUIRED_ROUND_CODES {
        if !seen_codes.contains(req) {
            out.push(ExternalReviewViolation {
                rule: RULE_REQUIRED_ROUND_MISSING,
                subject: format!("round:{req}"),
                message: format!("required external review round `{req}` is missing"),
            });
        }
    }
    out
}

/// Cross-check `external_review.toml` against `docs/provenance/review_log.toml` Rounds 25..28.
#[must_use]
pub fn validate_against_review_log(
    review: &ExternalReview,
    log: &ReviewLog,
) -> Vec<ExternalReviewViolation> {
    let mut out = Vec::new();
    let rounds_by_n: BTreeMap<u32, _> = log.rounds.iter().map(|r| (r.n, r)).collect();
    for er in &review.rounds {
        let Some(rl) = rounds_by_n.get(&er.review_log_round) else {
            out.push(ExternalReviewViolation {
                rule: RULE_ROUND_LINK_INVALID,
                subject: format!("round:{}", er.code),
                message: format!(
                    "review_log.toml missing linked round {} for external Round {}",
                    er.review_log_round, er.code
                ),
            });
            continue;
        };
        let want = format!(
            "{} critical, {} major, {} minor",
            er.counts.critical, er.counts.major, er.counts.minor
        );
        if !rl.findings.contains(&want) {
            out.push(ExternalReviewViolation {
                rule: RULE_ROUND_LINK_INVALID,
                subject: format!("round:{}", er.code),
                message: format!(
                    "review_log.toml round {} findings text missing exact tally `{want}`",
                    er.review_log_round
                ),
            });
        }
    }
    out
}

fn independence_statement_valid(stmt: &str) -> bool {
    let low = stmt.to_ascii_lowercase();
    let names_author =
        low.contains("authored by") || low.contains("written by") || low.contains("wrote");
    let denies_self = low.contains("wrote none")
        || low.contains("authored none")
        || low.contains("did not write")
        || low.contains("did not author")
        || low.contains("zero authorship");
    !stmt.trim().is_empty() && names_author && denies_self
}

fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn require_non_empty(f: &mut Fields, key: &str, ctx: &str) -> Result<String, ExternalReviewError> {
    let val = f.require_str(key)?;
    if val.trim().is_empty() {
        return Err(ExternalReviewError::Schema(format!(
            "{ctx}.{key} must not be empty"
        )));
    }
    Ok(val)
}

fn require_u32(f: &mut Fields, key: &str, ctx: &str) -> Result<u32, ExternalReviewError> {
    let raw = f.require_int(key)?;
    u32::try_from(raw).map_err(|_| {
        ExternalReviewError::Schema(format!("{ctx}.{key} ({raw}) must be a non-negative u32"))
    })
}

fn expect_table(item: Spanned<Value>, ctx: &str) -> Result<Table, ExternalReviewError> {
    match item.value {
        Value::Table(t) => Ok(t),
        other => Err(ExternalReviewError::Schema(format!(
            "{ctx} expected table, got {:?}",
            other.type_name()
        ))),
    }
}

fn parse_string_list(
    items: Vec<Spanned<Value>>,
    ctx: &str,
) -> Result<Vec<String>, ExternalReviewError> {
    let mut out = Vec::with_capacity(items.len());
    for (idx, sp) in items.into_iter().enumerate() {
        match sp.value {
            Value::Str(s) if !s.trim().is_empty() => out.push(s),
            Value::Str(_) => {
                return Err(ExternalReviewError::Schema(format!(
                    "{ctx}[{idx}] must not be empty"
                )));
            }
            other => {
                return Err(ExternalReviewError::Schema(format!(
                    "{ctx}[{idx}] expected string, got {:?}",
                    other.type_name()
                )));
            }
        }
    }
    Ok(out)
}

fn parse_negative_control(tbl: Table) -> Result<ProcessNegativeControl, ExternalReviewError> {
    let ctx = "negative_control";
    let mut f = Fields::new(tbl, ctx);
    let executed_before_round = require_non_empty(&mut f, "executed_before_round", ctx)?;
    let reviewer_role = require_non_empty(&mut f, "reviewer_role", ctx)?;
    let independence_statement = f.require_str("independence_statement")?;
    let planted_count = require_u32(&mut f, "planted_count", ctx)?;
    let caught_count = require_u32(&mut f, "caught_count", ctx)?;
    let required_min_caught = require_u32(&mut f, "required_min_caught", ctx)?;
    let passed = f.require_bool("passed")?;
    let raw_plants = f.opt_array("plant")?.unwrap_or_default();
    f.finish()?;

    let mut plants = Vec::with_capacity(raw_plants.len());
    for (idx, item) in raw_plants.into_iter().enumerate() {
        let ptbl = expect_table(item, &format!("{ctx}.plant[{idx}]"))?;
        let pctx = format!("{ctx}.plant[{idx}]");
        let mut pf = Fields::new(ptbl, &pctx);
        let id = require_non_empty(&mut pf, "id", &pctx)?;
        let kind = require_non_empty(&mut pf, "kind", &pctx)?;
        let source_path = require_non_empty(&mut pf, "source_path", &pctx)?;
        let detected_finding_id = pf.require_str("detected_finding_id")?;
        let caught = pf.require_bool("caught")?;
        let summary = require_non_empty(&mut pf, "summary", &pctx)?;
        pf.finish()?;
        plants.push(PlantedControlRecord {
            id,
            kind,
            source_path,
            detected_finding_id,
            caught,
            summary,
        });
    }

    Ok(ProcessNegativeControl {
        executed_before_round,
        reviewer_role,
        independence_statement,
        planted_count,
        caught_count,
        required_min_caught,
        passed,
        plants,
    })
}

fn parse_counts(tbl: Table, ctx: &str) -> Result<RoundSeverityCounts, ExternalReviewError> {
    let mut f = Fields::new(tbl, ctx);
    let critical = require_u32(&mut f, "critical", ctx)?;
    let major = require_u32(&mut f, "major", ctx)?;
    let minor = require_u32(&mut f, "minor", ctx)?;
    f.finish()?;
    Ok(RoundSeverityCounts {
        critical,
        major,
        minor,
    })
}

fn parse_material(tbl: Table, ctx: &str) -> Result<MaterialDigest, ExternalReviewError> {
    let mut f = Fields::new(tbl, ctx);
    let key = require_non_empty(&mut f, "key", ctx)?;
    let path = f.require_str("path")?;
    let sha256 = f.require_str("sha256")?;
    let milestone = f.require_str("milestone")?;
    let unit = f.require_str("unit")?;
    f.finish()?;
    Ok(MaterialDigest {
        key,
        path,
        sha256,
        milestone,
        unit,
    })
}

fn parse_finding(
    tbl: Table,
    ctx: &str,
    seen_ids: &mut BTreeSet<String>,
) -> Result<ExternalFinding, ExternalReviewError> {
    let mut f = Fields::new(tbl, ctx);
    let id = require_non_empty(&mut f, "id", ctx)?;
    if !seen_ids.insert(id.clone()) {
        return Err(ExternalReviewError::Schema(format!(
            "{ctx}.id duplicate finding id `{id}`"
        )));
    }
    let sev_raw = require_non_empty(&mut f, "severity", ctx)?;
    let Some(severity) = ExternalSeverity::parse(&sev_raw) else {
        return Err(ExternalReviewError::Schema(format!(
            "{ctx}.severity unknown severity `{sev_raw}`"
        )));
    };
    let location = require_non_empty(&mut f, "location", ctx)?;
    let bead = require_non_empty(&mut f, "bead", ctx)?;
    let bead_status_at_review = f.require_str("bead_status_at_review")?;
    let statement = require_non_empty(&mut f, "statement", ctx)?;
    let evidence = require_non_empty(&mut f, "evidence", ctx)?;
    let replacement = require_non_empty(&mut f, "replacement", ctx)?;
    let disp_raw = f.require_str("disposition")?;
    let disposition = if disp_raw.trim().is_empty() {
        None
    } else {
        Some(ExternalDisposition::parse(&disp_raw).ok_or_else(|| {
            ExternalReviewError::Schema(format!("{ctx}.disposition unknown `{disp_raw}`"))
        })?)
    };
    let disposition_ref = f.require_str("disposition_ref")?;
    let status_raw = require_non_empty(&mut f, "status", ctx)?;
    let Some(status) = ExternalFindingStatus::parse(&status_raw) else {
        return Err(ExternalReviewError::Schema(format!(
            "{ctx}.status unknown status `{status_raw}`"
        )));
    };
    f.finish()?;
    Ok(ExternalFinding {
        id,
        severity,
        location,
        bead,
        bead_status_at_review,
        statement,
        evidence,
        replacement,
        disposition,
        disposition_ref,
        status,
    })
}

fn parse_round(
    tbl: Table,
    idx: usize,
    seen_ids: &mut BTreeSet<String>,
) -> Result<ExternalRound, ExternalReviewError> {
    let ctx = format!("round[{idx}]");
    let mut f = Fields::new(tbl, &ctx);
    let code = require_non_empty(&mut f, "code", &ctx)?;
    let review_log_round = require_u32(&mut f, "review_log_round", &ctx)?;
    let date = require_non_empty(&mut f, "date", &ctx)?;
    let title = require_non_empty(&mut f, "title", &ctx)?;
    let reviewer_role = require_non_empty(&mut f, "reviewer_role", &ctx)?;
    let independence_statement = f.require_str("independence_statement")?;
    let charter = parse_string_list(f.require_array("charter")?, &format!("{ctx}.charter"))?;
    let counts = parse_counts(f.require_table("counts")?, &format!("{ctx}.counts"))?;
    let stop_rule_met = f.require_bool("stop_rule_met")?;
    let raw_materials = f.opt_array("material")?.unwrap_or_default();
    let raw_findings = f.opt_array("finding")?.unwrap_or_default();
    f.finish()?;

    let mut materials = Vec::with_capacity(raw_materials.len());
    for (m_idx, item) in raw_materials.into_iter().enumerate() {
        let mtbl = expect_table(item, &format!("{ctx}.material[{m_idx}]"))?;
        materials.push(parse_material(mtbl, &format!("{ctx}.material[{m_idx}]"))?);
    }

    let mut findings = Vec::with_capacity(raw_findings.len());
    for (f_idx, item) in raw_findings.into_iter().enumerate() {
        let ftbl = expect_table(item, &format!("{ctx}.finding[{f_idx}]"))?;
        findings.push(parse_finding(
            ftbl,
            &format!("{ctx}.finding[{f_idx}]"),
            seen_ids,
        )?);
    }

    Ok(ExternalRound {
        code,
        review_log_round,
        date,
        title,
        reviewer_role,
        independence_statement,
        charter,
        counts,
        stop_rule_met,
        materials,
        findings,
    })
}
