//! Performance-program pre-registered hypothesis register (`frob.perf.hypotheses/1`) and
//! incumbent event-trace context (`N36p1-02`, §36.9).
//!
//! Distinct from the ten-fold hypothesis verdict register
//! (`crates/frob-conformance/registry/hypotheses.toml`, `N00-10`). Entries here carry
//! `H-TIME-` or `H-COV-` identifiers, evidence class `Estimated`, and are enforced by three
//! numbered lint rules:
//! 1. Schema completeness & outcome validity (`recorded` only when `predicted` is `none`).
//! 2. Immutability vs merge base (`statement`, `predicted`, `measure`, `settled_by` never
//!    change; `outcome` and `measured` may transition once from `unmeasured`).
//! 3. Pre-registration order (`registered_at.seq < measurement.ledger_seq`; finding
//!    `hyp.registered-after-measurement` naming both positions).
//!
//! Determinism class D0; zero `unsafe`; prints nothing (rule L-7).

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::Path;

use frob_core::canon::{self, CanonError, Canonical, Value as CanonValue};
use frob_core::id::CanonicalBytes;
use frob_core::json::{self, Limits};
use frob_core::perf::units::ExactRational;
use frob_core::registry::toml::{self, Fields, Table, Value};

use crate::perf::coverage::{format_decimal, format_slash, parse_exact_rational};

/// Canonical path to the live performance hypothesis register (`N36p1-02`).
pub const PERF_HYPOTHESES_PATH: &str = "crates/frob-conformance/registry/hypotheses/perf.toml";

/// Canonical path to the hand-written Draft 2020-12 JSON Schema for `perf.toml`.
pub const PERF_HYPOTHESES_SCHEMA_PATH: &str = "schemas/registries/hypotheses_perf.schema.json";

/// Canonical path to the recorded incumbent trace context fixture (`N36p1-02`).
pub const INCUMBENT_TRACE_FIXTURE_PATH: &str =
    "crates/frob-conformance/fixtures/perf/incumbent-trace.json";

/// Schema identifier of `crates/frob-conformance/registry/hypotheses/perf.toml`.
pub const PERF_HYPOTHESES_SCHEMA: &str = "frob.perf.hypotheses/1";

/// Expected initial pre-registered entries (`N36p1-02`).
pub const EXPECTED_ENTRY_IDS: [&str; 6] = [
    "H-TIME-1", "H-TIME-2", "H-TIME-3", "H-TIME-4", "H-COV-1", "H-COV-2",
];

/// Finding code raised when a hypothesis entry is registered after its settling measurement.
pub const RULE_REGISTERED_AFTER_MEASUREMENT: &str = "hyp.registered-after-measurement";

/// Finding code raised when an existing entry's immutable prediction metadata is edited.
pub const RULE_PREDICTION_EDITED: &str = "hyp.prediction-edited";

/// Finding code raised when an entry with a prediction takes outcome `recorded`.
pub const RULE_RECORDED_WITH_PREDICTION: &str = "hyp.recorded-with-prediction";

/// Finding code raised when a settled entry is edited a second time or reverted.
pub const RULE_OUTCOME_REWRITTEN: &str = "hyp.outcome-rewritten";

/// Finding code raised when an entry omits required metadata or has an invalid state.
pub const RULE_INVALID_ENTRY: &str = "hyp.invalid-entry";

/// Load / parse error for [`PerfHypothesisRegister`] and [`IncumbentTrace`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HypothesisError {
    Io(String),
    Parse(String),
    Validation(String),
}

impl fmt::Display for HypothesisError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(msg) => write!(f, "I/O error: {msg}"),
            Self::Parse(msg) => write!(f, "parse error: {msg}"),
            Self::Validation(msg) => write!(f, "validation error: {msg}"),
        }
    }
}

impl std::error::Error for HypothesisError {}

/// What quantity a performance hypothesis predicts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PerfMeasure {
    StageShare,
    CoverageShare,
    RateRatio,
}

impl PerfMeasure {
    pub fn parse(raw: &str) -> Result<Self, HypothesisError> {
        match raw {
            "stage_share" => Ok(Self::StageShare),
            "coverage_share" => Ok(Self::CoverageShare),
            "rate_ratio" => Ok(Self::RateRatio),
            other => Err(HypothesisError::Validation(format!(
                "unknown measure `{other}`, expected stage_share | coverage_share | rate_ratio"
            ))),
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::StageShare => "stage_share",
            Self::CoverageShare => "coverage_share",
            Self::RateRatio => "rate_ratio",
        }
    }
}

/// Lifecycle outcome of a pre-registered performance hypothesis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HypothesisOutcome {
    Unmeasured,
    Confirmed,
    Refuted,
    Recorded,
}

impl HypothesisOutcome {
    pub fn parse(raw: &str) -> Result<Self, HypothesisError> {
        match raw {
            "unmeasured" => Ok(Self::Unmeasured),
            "confirmed" => Ok(Self::Confirmed),
            "refuted" => Ok(Self::Refuted),
            "recorded" => Ok(Self::Recorded),
            other => Err(HypothesisError::Validation(format!(
                "unknown outcome `{other}`, expected unmeasured | confirmed | refuted | recorded"
            ))),
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unmeasured => "unmeasured",
            Self::Confirmed => "confirmed",
            Self::Refuted => "refuted",
            Self::Recorded => "recorded",
        }
    }
}

/// Predicted range or context-only specification on an entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PredictedSpec {
    /// Closed exact rational interval `[low, high]`.
    Interval {
        low: ExactRational,
        high: ExactRational,
        low_raw: String,
        high_raw: String,
        note: Option<String>,
    },
    /// Exact lower-bounded interval `[low, high]` (e.g. `at least 0.10`).
    LowerBound {
        low: ExactRational,
        high: ExactRational,
        low_raw: String,
        high_raw: String,
        note: Option<String>,
    },
    /// No quantitative prediction for our system; records incumbent context only (`H-TIME-4`).
    None { context: String },
}

impl PredictedSpec {
    #[must_use]
    pub const fn is_none(&self) -> bool {
        matches!(self, Self::None { .. })
    }

    /// Compact human-readable interval summary for logs and reports.
    #[must_use]
    pub fn summary(&self) -> String {
        match self {
            Self::Interval {
                low_raw, high_raw, ..
            } => format!("[{low_raw}, {high_raw}]"),
            Self::LowerBound { low_raw, .. } => format!(">= {low_raw}"),
            Self::None { context } => format!("none ({context})"),
        }
    }
}

/// Which measurement and bead settle a hypothesis entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettledBy {
    pub measurement: String,
    pub bead: String,
}

/// Ledger sequence number and commit recording when an entry was registered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegisteredAt {
    pub seq: u64,
    pub commit: String,
}

/// One pre-registered hypothesis entry in `perf.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PerfHypothesisEntry {
    pub id: String,
    pub statement: String,
    pub predicted: PredictedSpec,
    pub measure: PerfMeasure,
    pub settled_by: SettledBy,
    pub registered_at: RegisteredAt,
    pub outcome: HypothesisOutcome,
    pub measured: String,
    pub evidence_class: String,
    pub consequence: String,
}

/// Parsed performance hypothesis register (`frob.perf.hypotheses/1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PerfHypothesisRegister {
    pub schema: String,
    pub entries: Vec<PerfHypothesisEntry>,
}

/// One settling measurement's recorded position in the ledger (used by lint rule 3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeasurementRecord {
    pub bead: String,
    pub ledger_seq: u64,
    pub label: String,
}

/// Lint finding produced by [`lint_register`], [`lint_against_base`], or [`lint_ledger_order`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HypothesisFinding {
    pub rule: &'static str,
    pub entry_id: String,
    pub detail: String,
}

impl fmt::Display for HypothesisFinding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}] {}: {}", self.rule, self.entry_id, self.detail)
    }
}

impl PerfHypothesisRegister {
    /// Load and strictly parse `perf.toml` from disk.
    pub fn load(path: &Path) -> Result<Self, HypothesisError> {
        let bytes = fs::read(path)
            .map_err(|e| HypothesisError::Io(format!("read {}: {e}", path.display())))?;
        Self::parse_bytes(&bytes)
    }

    /// Parse `perf.toml` strictly via `frob_core::registry::toml` (zero TOML floats).
    pub fn parse_bytes(bytes: &[u8]) -> Result<Self, HypothesisError> {
        let root = toml::parse(bytes).map_err(|e| HypothesisError::Parse(e.to_string()))?;
        let mut top = Fields::new(root, "<perf.toml>");
        let schema = match top.require_str("schema") {
            Ok(v) => v,
            Err(e) => return Err(HypothesisError::Parse(top.fail(e).to_string())),
        };
        if schema != PERF_HYPOTHESES_SCHEMA {
            let err = top.fail(HypothesisError::Validation(format!(
                "expected schema `{PERF_HYPOTHESES_SCHEMA}`, got `{schema}`"
            )));
            return Err(err);
        }
        let raw_entries = match top.require_array("entry") {
            Ok(v) => v,
            Err(e) => return Err(HypothesisError::Parse(top.fail(e).to_string())),
        };
        top.finish()
            .map_err(|e| HypothesisError::Parse(e.to_string()))?;

        let mut entries = Vec::with_capacity(raw_entries.len());
        let mut seen = BTreeSet::new();
        for (idx, sp) in raw_entries.into_iter().enumerate() {
            let Value::Table(tbl) = sp.value else {
                return Err(HypothesisError::Parse(format!(
                    "{}:{}: entry[{idx}] must be a table",
                    sp.line, sp.column
                )));
            };
            let entry = parse_entry(idx, tbl)?;
            if !seen.insert(entry.id.clone()) {
                return Err(HypothesisError::Validation(format!(
                    "duplicate hypothesis id `{}`",
                    entry.id
                )));
            }
            entries.push(entry);
        }
        if entries.is_empty() {
            return Err(HypothesisError::Validation(
                "register must contain at least one [[entry]]".to_owned(),
            ));
        }

        Ok(Self { schema, entries })
    }

    /// Parse `perf.toml` from UTF-8 text.
    pub fn parse_str(text: &str) -> Result<Self, HypothesisError> {
        Self::parse_bytes(text.as_bytes())
    }

    /// Look up an entry by identifier.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&PerfHypothesisEntry> {
        self.entries.iter().find(|e| e.id == id)
    }

    /// Render a canonical D0 JSON validation report including lint findings.
    pub fn report_canonical_json(
        &self,
        findings: &[HypothesisFinding],
    ) -> Result<CanonicalBytes, CanonError> {
        let rep = HypothesisReport {
            register: self,
            findings,
        };
        canon::to_canonical(&rep)
    }
}

struct HypothesisReport<'a> {
    register: &'a PerfHypothesisRegister,
    findings: &'a [HypothesisFinding],
}

impl Canonical for HypothesisReport<'_> {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.array("entries", |arr| {
                for e in &self.register.entries {
                    arr.push_object(|eo| {
                        eo.str("consequence", &e.consequence)?;
                        eo.str("evidence_class", &e.evidence_class)?;
                        eo.str("id", &e.id)?;
                        eo.str("measure", e.measure.as_str())?;
                        eo.str("measured", &e.measured)?;
                        eo.str("outcome", e.outcome.as_str())?;
                        eo.str("predicted", &e.predicted.summary())?;
                        eo.str("registered_commit", &e.registered_at.commit)?;
                        eo.int53(
                            "registered_seq",
                            i64::try_from(e.registered_at.seq).unwrap_or(i64::MAX),
                        )?;
                        eo.str("settled_by_bead", &e.settled_by.bead)?;
                        eo.str("settled_by_measurement", &e.settled_by.measurement)?;
                        eo.str("statement", &e.statement)?;
                        Ok(())
                    })?;
                }
                Ok(())
            })?;
            o.int53(
                "entry_count",
                i64::try_from(self.register.entries.len()).unwrap_or(i64::MAX),
            )?;
            o.array("findings", |arr| {
                for f in self.findings {
                    arr.push_object(|fo| {
                        fo.str("detail", &f.detail)?;
                        fo.str("entry_id", &f.entry_id)?;
                        fo.str("rule", f.rule)?;
                        Ok(())
                    })?;
                }
                Ok(())
            })?;
            o.bool("ok", self.findings.is_empty())?;
            o.str("schema", "frob.perf.hypotheses.report/1")?;
            Ok(())
        })
    }
}

fn parse_entry(idx: usize, tbl: Table) -> Result<PerfHypothesisEntry, HypothesisError> {
    let ctx = format!("entry[{idx}]");
    let mut f = Fields::new(tbl, ctx.clone());

    let id = match f.require_str("id") {
        Ok(v) => v,
        Err(e) => return Err(HypothesisError::Parse(f.fail(e).to_string())),
    };
    if !is_valid_perf_hypothesis_id(&id) {
        return Err(f.fail(HypothesisError::Validation(format!(
            "{ctx}: id `{id}` must start with `H-TIME-` or `H-COV-` followed by a positive integer"
        ))));
    }
    let statement = match f.require_str("statement") {
        Ok(v) => v,
        Err(e) => return Err(HypothesisError::Parse(f.fail(e).to_string())),
    };
    let pred_tbl = match f.require_table("predicted") {
        Ok(v) => v,
        Err(e) => return Err(HypothesisError::Parse(f.fail(e).to_string())),
    };
    let predicted = match parse_predicted(&id, pred_tbl) {
        Ok(v) => v,
        Err(e) => return Err(f.fail(e)),
    };
    let measure_raw = match f.require_str("measure") {
        Ok(v) => v,
        Err(e) => return Err(HypothesisError::Parse(f.fail(e).to_string())),
    };
    let measure = match PerfMeasure::parse(&measure_raw) {
        Ok(v) => v,
        Err(e) => return Err(f.fail(e)),
    };
    let settled_tbl = match f.require_table("settled_by") {
        Ok(v) => v,
        Err(e) => return Err(HypothesisError::Parse(f.fail(e).to_string())),
    };
    let settled_by = match parse_settled_by(&id, settled_tbl) {
        Ok(v) => v,
        Err(e) => return Err(f.fail(e)),
    };
    let reg_tbl = match f.require_table("registered_at") {
        Ok(v) => v,
        Err(e) => return Err(HypothesisError::Parse(f.fail(e).to_string())),
    };
    let registered_at = match parse_registered_at(&id, reg_tbl) {
        Ok(v) => v,
        Err(e) => return Err(f.fail(e)),
    };
    let outcome_raw = match f.require_str("outcome") {
        Ok(v) => v,
        Err(e) => return Err(HypothesisError::Parse(f.fail(e).to_string())),
    };
    let outcome = match HypothesisOutcome::parse(&outcome_raw) {
        Ok(v) => v,
        Err(e) => return Err(f.fail(e)),
    };
    let measured = match f.require_str("measured") {
        Ok(v) => v,
        Err(e) => return Err(HypothesisError::Parse(f.fail(e).to_string())),
    };
    let evidence_class = match f.opt_str("evidence_class") {
        Ok(Some(v)) => v,
        Ok(None) => "Estimated".to_owned(),
        Err(e) => return Err(HypothesisError::Parse(f.fail(e).to_string())),
    };
    let consequence = match f.require_str("consequence") {
        Ok(v) => v,
        Err(e) => return Err(HypothesisError::Parse(f.fail(e).to_string())),
    };
    f.finish()
        .map_err(|e| HypothesisError::Parse(e.to_string()))?;

    Ok(PerfHypothesisEntry {
        id,
        statement,
        predicted,
        measure,
        settled_by,
        registered_at,
        outcome,
        measured,
        evidence_class,
        consequence,
    })
}

fn parse_predicted(id: &str, tbl: Table) -> Result<PredictedSpec, HypothesisError> {
    let mut f = Fields::new(tbl, format!("{id}.predicted"));
    let kind = match f.require_str("kind") {
        Ok(v) => v,
        Err(e) => return Err(HypothesisError::Parse(f.fail(e).to_string())),
    };
    match kind.as_str() {
        "interval" | "lower_bound" => {
            let low_raw = match f.require_str("low") {
                Ok(v) => v,
                Err(e) => return Err(HypothesisError::Parse(f.fail(e).to_string())),
            };
            let high_raw = match f.require_str("high") {
                Ok(v) => v,
                Err(e) => return Err(HypothesisError::Parse(f.fail(e).to_string())),
            };
            let note = match f.opt_str("note") {
                Ok(v) => v,
                Err(e) => return Err(HypothesisError::Parse(f.fail(e).to_string())),
            };
            f.finish()
                .map_err(|e| HypothesisError::Parse(e.to_string()))?;
            let low = parse_exact_rational("predicted.low", &low_raw)
                .map_err(|e| HypothesisError::Validation(format!("{id}: {e}")))?;
            let high = parse_exact_rational("predicted.high", &high_raw)
                .map_err(|e| HypothesisError::Validation(format!("{id}: {e}")))?;
            if low > high {
                return Err(HypothesisError::Validation(format!(
                    "{id}: predicted interval low ({low_raw}) > high ({high_raw})"
                )));
            }
            if kind == "interval" {
                Ok(PredictedSpec::Interval {
                    low,
                    high,
                    low_raw,
                    high_raw,
                    note,
                })
            } else {
                Ok(PredictedSpec::LowerBound {
                    low,
                    high,
                    low_raw,
                    high_raw,
                    note,
                })
            }
        }
        "none" => {
            let context = match f.require_str("context") {
                Ok(v) => v,
                Err(e) => return Err(HypothesisError::Parse(f.fail(e).to_string())),
            };
            f.finish()
                .map_err(|e| HypothesisError::Parse(e.to_string()))?;
            if context.trim().is_empty() {
                return Err(HypothesisError::Validation(format!(
                    "{id}: predicted kind `none` requires non-empty `context`"
                )));
            }
            Ok(PredictedSpec::None { context })
        }
        other => Err(f.fail(HypothesisError::Validation(format!(
            "{id}: unknown predicted kind `{other}`, expected interval | lower_bound | none"
        )))),
    }
}

fn parse_settled_by(id: &str, tbl: Table) -> Result<SettledBy, HypothesisError> {
    let mut f = Fields::new(tbl, format!("{id}.settled_by"));
    let measurement = match f.require_str("measurement") {
        Ok(v) => v,
        Err(e) => return Err(HypothesisError::Parse(f.fail(e).to_string())),
    };
    let bead = match f.require_str("bead") {
        Ok(v) => v,
        Err(e) => return Err(HypothesisError::Parse(f.fail(e).to_string())),
    };
    f.finish()
        .map_err(|e| HypothesisError::Parse(e.to_string()))?;
    Ok(SettledBy { measurement, bead })
}

fn parse_registered_at(id: &str, tbl: Table) -> Result<RegisteredAt, HypothesisError> {
    let mut f = Fields::new(tbl, format!("{id}.registered_at"));
    let seq_raw = match f.require_int("seq") {
        Ok(v) => v,
        Err(e) => return Err(HypothesisError::Parse(f.fail(e).to_string())),
    };
    let commit = match f.require_str("commit") {
        Ok(v) => v,
        Err(e) => return Err(HypothesisError::Parse(f.fail(e).to_string())),
    };
    f.finish()
        .map_err(|e| HypothesisError::Parse(e.to_string()))?;
    let seq = u64::try_from(seq_raw).map_err(|_| {
        HypothesisError::Validation(format!("{id}: registered_at.seq must be >= 1"))
    })?;
    if seq == 0 {
        return Err(HypothesisError::Validation(format!(
            "{id}: registered_at.seq must be >= 1"
        )));
    }
    Ok(RegisteredAt { seq, commit })
}

fn is_valid_perf_hypothesis_id(id: &str) -> bool {
    let rest = id
        .strip_prefix("H-TIME-")
        .or_else(|| id.strip_prefix("H-COV-"));
    match rest {
        Some(digits) if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) => {
            !digits.starts_with('0')
        }
        _ => false,
    }
}

/// Lint rule 1: check every entry for required non-empty fields, `Estimated` evidence class,
/// and valid `outcome` (`recorded` is allowed ONLY when `predicted` is `none`).
#[must_use]
pub fn lint_register(reg: &PerfHypothesisRegister) -> Vec<HypothesisFinding> {
    let mut findings = Vec::new();
    for entry in &reg.entries {
        if entry.statement.trim().is_empty() {
            findings.push(HypothesisFinding {
                rule: RULE_INVALID_ENTRY,
                entry_id: entry.id.clone(),
                detail: "statement must not be empty".to_owned(),
            });
        }
        if entry.settled_by.measurement.trim().is_empty() || entry.settled_by.bead.trim().is_empty()
        {
            findings.push(HypothesisFinding {
                rule: RULE_INVALID_ENTRY,
                entry_id: entry.id.clone(),
                detail: "settled_by measurement and bead must not be empty".to_owned(),
            });
        }
        if entry.registered_at.commit.trim().len() < 7 {
            findings.push(HypothesisFinding {
                rule: RULE_INVALID_ENTRY,
                entry_id: entry.id.clone(),
                detail: "registered_at.commit must be a commit sha (>= 7 chars)".to_owned(),
            });
        }
        if entry.consequence.trim().is_empty() {
            findings.push(HypothesisFinding {
                rule: RULE_INVALID_ENTRY,
                entry_id: entry.id.clone(),
                detail: "consequence must not be empty".to_owned(),
            });
        }
        if entry.evidence_class != "Estimated" {
            findings.push(HypothesisFinding {
                rule: RULE_INVALID_ENTRY,
                entry_id: entry.id.clone(),
                detail: format!(
                    "pre-registered prediction must carry evidence_class `Estimated`, got `{}`",
                    entry.evidence_class
                ),
            });
        }
        if entry.outcome == HypothesisOutcome::Recorded && !entry.predicted.is_none() {
            findings.push(HypothesisFinding {
                rule: RULE_RECORDED_WITH_PREDICTION,
                entry_id: entry.id.clone(),
                detail: format!(
                    "outcome `recorded` is only permitted when `predicted` is `none`, \
                     but `{}` declares prediction {}",
                    entry.id,
                    entry.predicted.summary()
                ),
            });
        }
        if matches!(
            entry.outcome,
            HypothesisOutcome::Confirmed | HypothesisOutcome::Refuted
        ) && entry.predicted.is_none()
        {
            findings.push(HypothesisFinding {
                rule: RULE_INVALID_ENTRY,
                entry_id: entry.id.clone(),
                detail: format!(
                    "entry `{}` has `predicted = none` and cannot take outcome `{}` (use `recorded`)",
                    entry.id,
                    entry.outcome.as_str()
                ),
            });
        }
        if entry.outcome == HypothesisOutcome::Unmeasured && !entry.measured.trim().is_empty() {
            findings.push(HypothesisFinding {
                rule: RULE_INVALID_ENTRY,
                entry_id: entry.id.clone(),
                detail: "unmeasured entry must have empty `measured` field".to_owned(),
            });
        }
        if entry.outcome != HypothesisOutcome::Unmeasured && entry.measured.trim().is_empty() {
            findings.push(HypothesisFinding {
                rule: RULE_INVALID_ENTRY,
                entry_id: entry.id.clone(),
                detail: format!(
                    "settled outcome `{}` requires a non-empty `measured` value",
                    entry.outcome.as_str()
                ),
            });
        }
    }
    findings
}

/// Lint rule 2: compare `current` against a merge-base snapshot `base`.
///
/// For every entry in `base`:
/// - The entry may not be removed.
/// - `statement`, `predicted`, `measure`, `settled_by`, `registered_at`, and `consequence`
///   must be identical (`hyp.prediction-edited`).
/// - Only `outcome` and `measured` may change, and only once, from `unmeasured` to a settled
///   outcome (`hyp.outcome-rewritten`).
#[must_use]
pub fn lint_against_base(
    base: &PerfHypothesisRegister,
    current: &PerfHypothesisRegister,
) -> Vec<HypothesisFinding> {
    let mut findings = Vec::new();
    let cur_by_id: BTreeMap<&str, &PerfHypothesisEntry> =
        current.entries.iter().map(|e| (e.id.as_str(), e)).collect();

    for old in &base.entries {
        let Some(new) = cur_by_id.get(old.id.as_str()).copied() else {
            findings.push(HypothesisFinding {
                rule: RULE_PREDICTION_EDITED,
                entry_id: old.id.clone(),
                detail: format!("existing entry `{}` was removed from the register", old.id),
            });
            continue;
        };
        if old.statement != new.statement {
            findings.push(HypothesisFinding {
                rule: RULE_PREDICTION_EDITED,
                entry_id: old.id.clone(),
                detail: format!(
                    "statement changed from `{}` to `{}`",
                    old.statement, new.statement
                ),
            });
        }
        if old.predicted != new.predicted {
            findings.push(HypothesisFinding {
                rule: RULE_PREDICTION_EDITED,
                entry_id: old.id.clone(),
                detail: format!(
                    "predicted interval changed from `{}` to `{}` (predictions are immutable)",
                    old.predicted.summary(),
                    new.predicted.summary()
                ),
            });
        }
        if old.measure != new.measure {
            findings.push(HypothesisFinding {
                rule: RULE_PREDICTION_EDITED,
                entry_id: old.id.clone(),
                detail: format!(
                    "measure changed from `{}` to `{}`",
                    old.measure.as_str(),
                    new.measure.as_str()
                ),
            });
        }
        if old.settled_by != new.settled_by {
            findings.push(HypothesisFinding {
                rule: RULE_PREDICTION_EDITED,
                entry_id: old.id.clone(),
                detail: format!(
                    "settled_by changed from ({}, {}) to ({}, {})",
                    old.settled_by.bead,
                    old.settled_by.measurement,
                    new.settled_by.bead,
                    new.settled_by.measurement
                ),
            });
        }
        if old.registered_at != new.registered_at {
            findings.push(HypothesisFinding {
                rule: RULE_PREDICTION_EDITED,
                entry_id: old.id.clone(),
                detail: format!(
                    "registered_at changed from (seq={}, commit={}) to (seq={}, commit={})",
                    old.registered_at.seq,
                    old.registered_at.commit,
                    new.registered_at.seq,
                    new.registered_at.commit
                ),
            });
        }
        if old.consequence != new.consequence {
            findings.push(HypothesisFinding {
                rule: RULE_PREDICTION_EDITED,
                entry_id: old.id.clone(),
                detail: "consequence text was modified after registration".to_owned(),
            });
        }
        if old.outcome != HypothesisOutcome::Unmeasured
            && (old.outcome != new.outcome || old.measured != new.measured)
        {
            findings.push(HypothesisFinding {
                rule: RULE_OUTCOME_REWRITTEN,
                entry_id: old.id.clone(),
                detail: format!(
                    "already-settled entry `{}` changed from ({}, `{}`) to ({}, `{}`)",
                    old.id,
                    old.outcome.as_str(),
                    old.measured,
                    new.outcome.as_str(),
                    new.measured
                ),
            });
        }
    }
    findings
}

/// Lint rule 3: verify that every entry's `registered_at.seq` strictly precedes the earliest
/// recorded ledger position of its settling measurement (`settled_by.bead`).
///
/// Emits `hyp.registered-after-measurement` naming both ledger positions whenever
/// `entry.registered_at.seq >= first_measurement.ledger_seq`.
#[must_use]
pub fn lint_ledger_order(
    reg: &PerfHypothesisRegister,
    measurements: &[MeasurementRecord],
) -> Vec<HypothesisFinding> {
    let mut earliest_by_bead: BTreeMap<&str, &MeasurementRecord> = BTreeMap::new();
    for m in measurements {
        earliest_by_bead
            .entry(m.bead.as_str())
            .and_modify(|cur| {
                if m.ledger_seq < cur.ledger_seq {
                    *cur = m;
                }
            })
            .or_insert(m);
    }

    let mut findings = Vec::new();
    for entry in &reg.entries {
        if let Some(first_m) = earliest_by_bead.get(entry.settled_by.bead.as_str())
            && entry.registered_at.seq >= first_m.ledger_seq
        {
            findings.push(HypothesisFinding {
                rule: RULE_REGISTERED_AFTER_MEASUREMENT,
                entry_id: entry.id.clone(),
                detail: format!(
                    "entry `{}` registered at ledger seq {} is not earlier than settling \
                     measurement `{}` ({}) at ledger seq {}",
                    entry.id,
                    entry.registered_at.seq,
                    first_m.label,
                    first_m.bead,
                    first_m.ledger_seq
                ),
            });
        }
    }
    findings
}

/// Parse a JSON list of [`MeasurementRecord`]s (`{"measurements": [{"bead": ..., "ledger_seq": ..., "label": ...}]}`).
pub fn parse_measurement_records_json(
    bytes: &[u8],
) -> Result<Vec<MeasurementRecord>, HypothesisError> {
    let admitted = json::admit(bytes, &Limits::default())
        .map_err(|e| HypothesisError::Parse(format!("parse measurements JSON: {e}")))?;
    let root = admitted.value();
    let arr = root
        .get("measurements")
        .and_then(|v| v.as_array())
        .ok_or_else(|| {
            HypothesisError::Parse("measurements JSON must have array field `measurements`".into())
        })?;
    let mut out = Vec::with_capacity(arr.len());
    for (idx, item) in arr.iter().enumerate() {
        let bead = item.get("bead").and_then(|v| v.as_str()).ok_or_else(|| {
            HypothesisError::Parse(format!("measurements[{idx}] missing string `bead`"))
        })?;
        let seq_i64 = item
            .get("ledger_seq")
            .and_then(|v| v.as_int53().ok())
            .ok_or_else(|| {
                HypothesisError::Parse(format!("measurements[{idx}] missing integer `ledger_seq`"))
            })?;
        let ledger_seq = u64::try_from(seq_i64).map_err(|_| {
            HypothesisError::Validation(format!(
                "measurements[{idx}].ledger_seq must be non-negative"
            ))
        })?;
        let label = item.get("label").and_then(|v| v.as_str()).unwrap_or(bead);
        out.push(MeasurementRecord {
            bead: bead.to_owned(),
            ledger_seq,
            label: label.to_owned(),
        });
    }
    Ok(out)
}

/// One stage row of the recorded incumbent humanoid event trace (`N36p1-02`, §36.9).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncumbentStage {
    pub name: String,
    pub share: ExactRational,
    pub printed_ns: u64,
    pub exact_ns: ExactRational,
    pub rounded_ns_1dp: String,
}

/// Recorded incumbent humanoid world-step event trace stored as pre-measurement context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncumbentTrace {
    pub workload: String,
    pub source_status: String,
    pub total_ns: u64,
    pub stages: Vec<IncumbentStage>,
    pub unattributed_share: ExactRational,
    pub unattributed_exact_ns: ExactRational,
    pub unattributed_rounded_ns_1dp: String,
    pub manipulation_total_ns: u64,
    pub manipulation_solve_share: ExactRational,
    pub manipulation_collision_share: ExactRational,
}

impl IncumbentTrace {
    /// Load and validate `crates/frob-conformance/fixtures/perf/incumbent-trace.json`.
    pub fn load(path: &Path) -> Result<Self, HypothesisError> {
        let bytes = fs::read(path)
            .map_err(|e| HypothesisError::Io(format!("read {}: {e}", path.display())))?;
        Self::from_json_bytes(&bytes)
    }

    /// Parse an incumbent trace JSON object using exact rationals for all stage shares.
    pub fn from_json_bytes(bytes: &[u8]) -> Result<Self, HypothesisError> {
        let admitted = json::admit(bytes, &Limits::default())
            .map_err(|e| HypothesisError::Parse(format!("parse incumbent trace JSON: {e}")))?;
        let root = admitted.value();
        if root.as_object().is_none() {
            return Err(HypothesisError::Parse(
                "incumbent trace root must be JSON object".to_owned(),
            ));
        }
        let workload = root
            .get("workload")
            .and_then(|v| v.as_str())
            .ok_or_else(|| HypothesisError::Parse("missing `workload`".to_owned()))?
            .to_owned();
        let source_status = root
            .get("source_status")
            .and_then(|v| v.as_str())
            .ok_or_else(|| HypothesisError::Parse("missing `source_status`".to_owned()))?
            .to_owned();
        let total_ns_i64 = root
            .get("total_ns")
            .and_then(|v| v.as_int53().ok())
            .ok_or_else(|| HypothesisError::Parse("missing integer `total_ns`".to_owned()))?;
        let total_ns = u64::try_from(total_ns_i64)
            .map_err(|_| HypothesisError::Validation("total_ns must be >= 0".to_owned()))?;

        let raw_stages = root
            .get("stages")
            .and_then(|v| v.as_array())
            .ok_or_else(|| HypothesisError::Parse("missing array `stages`".to_owned()))?;

        let mut stages = Vec::with_capacity(raw_stages.len());
        let mut attributed_sum = ExactRational::from_u64(0);
        for (idx, st) in raw_stages.iter().enumerate() {
            let name = st
                .get("name")
                .and_then(|v| v.as_str())
                .ok_or_else(|| {
                    HypothesisError::Parse(format!("stages[{idx}] missing string `name`"))
                })?
                .to_owned();
            let share_str = st.get("share").and_then(|v| v.as_str()).ok_or_else(|| {
                HypothesisError::Parse(format!("stages[{idx}] missing string `share`"))
            })?;
            let printed_i64 = st
                .get("printed_ns")
                .and_then(|v| v.as_int53().ok())
                .ok_or_else(|| {
                    HypothesisError::Parse(format!("stages[{idx}] missing integer `printed_ns`"))
                })?;
            let printed_ns = u64::try_from(printed_i64).map_err(|_| {
                HypothesisError::Validation(format!("stages[{idx}].printed_ns must be >= 0"))
            })?;
            let share = parse_exact_rational("stage.share", share_str)
                .map_err(|e| HypothesisError::Validation(e.to_string()))?;
            let exact_ns = share
                .checked_mul_ratio(u128::from(total_ns), 1)
                .map_err(|e| HypothesisError::Validation(e.to_string()))?;
            let rounded_ns_1dp = format_decimal(exact_ns, 1);
            attributed_sum = add_exact(attributed_sum, share)?;
            stages.push(IncumbentStage {
                name,
                share,
                printed_ns,
                exact_ns,
                rounded_ns_1dp,
            });
        }

        let unattr_str = root
            .get("unattributed_share")
            .and_then(|v| v.as_str())
            .ok_or_else(|| HypothesisError::Parse("missing `unattributed_share`".to_owned()))?;
        let unattributed_share = parse_exact_rational("unattributed_share", unattr_str)
            .map_err(|e| HypothesisError::Validation(e.to_string()))?;
        let total_share = add_exact(attributed_sum, unattributed_share)?;
        if total_share != ExactRational::from_u64(1) {
            return Err(HypothesisError::Validation(format!(
                "incumbent stage shares + unattributed_share must equal 1, got {}",
                format_slash(total_share)
            )));
        }
        let unattributed_exact_ns = unattributed_share
            .checked_mul_ratio(u128::from(total_ns), 1)
            .map_err(|e| HypothesisError::Validation(e.to_string()))?;
        let unattributed_rounded_ns_1dp = format_decimal(unattributed_exact_ns, 1);

        let manip = root
            .get("manipulation_context")
            .ok_or_else(|| HypothesisError::Parse("missing `manipulation_context`".to_owned()))?;
        let manip_total_i64 = manip
            .get("total_ns")
            .and_then(|v| v.as_int53().ok())
            .ok_or_else(|| {
                HypothesisError::Parse("missing `manipulation_context.total_ns`".to_owned())
            })?;
        let manipulation_total_ns = u64::try_from(manip_total_i64).map_err(|_| {
            HypothesisError::Validation("manipulation_context.total_ns must be >= 0".to_owned())
        })?;
        let manipulation_solve_share = parse_exact_rational(
            "manipulation_context.solve_share",
            manip
                .get("solve_share")
                .and_then(|v| v.as_str())
                .ok_or_else(|| {
                    HypothesisError::Parse("missing `manipulation_context.solve_share`".to_owned())
                })?,
        )
        .map_err(|e| HypothesisError::Validation(e.to_string()))?;
        let manipulation_collision_share = parse_exact_rational(
            "manipulation_context.collision_share",
            manip
                .get("collision_share")
                .and_then(|v| v.as_str())
                .ok_or_else(|| {
                    HypothesisError::Parse(
                        "missing `manipulation_context.collision_share`".to_owned(),
                    )
                })?,
        )
        .map_err(|e| HypothesisError::Validation(e.to_string()))?;

        Ok(Self {
            workload,
            source_status,
            total_ns,
            stages,
            unattributed_share,
            unattributed_exact_ns,
            unattributed_rounded_ns_1dp,
            manipulation_total_ns,
            manipulation_solve_share,
            manipulation_collision_share,
        })
    }

    /// Human-readable summary line naming each stage and explicitly printing the remainder
    /// as `unattributed`.
    #[must_use]
    pub fn format_summary(&self) -> String {
        let mut parts: Vec<String> = self
            .stages
            .iter()
            .map(|s| format!("{}={} ns", s.name, s.rounded_ns_1dp))
            .collect();
        parts.push(format!(
            "unattributed={} ({} ns)",
            format_decimal(self.unattributed_share, 2),
            self.unattributed_rounded_ns_1dp
        ));
        format!(
            "{} ({} ns): {}",
            self.workload,
            self.total_ns,
            parts.join(", ")
        )
    }
}

fn add_exact(a: ExactRational, b: ExactRational) -> Result<ExactRational, HypothesisError> {
    let lhs = a.num().checked_mul(b.den()).ok_or_else(|| {
        HypothesisError::Validation("exact rational addition overflow".to_owned())
    })?;
    let rhs = b.num().checked_mul(a.den()).ok_or_else(|| {
        HypothesisError::Validation("exact rational addition overflow".to_owned())
    })?;
    let num = lhs.checked_add(rhs).ok_or_else(|| {
        HypothesisError::Validation("exact rational addition overflow".to_owned())
    })?;
    let den = a.den().checked_mul(b.den()).ok_or_else(|| {
        HypothesisError::Validation("exact rational addition overflow".to_owned())
    })?;
    ExactRational::new(num, den).map_err(|e| HypothesisError::Validation(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn repo_root() -> PathBuf {
        frob_core::testkit::registry::root().expect("locate repo root")
    }

    /// Incumbent humanoid trace shares: 0.47, 0.15, 0.20, 0.04, 0.04 of 262 ns ->
    /// 123.1, 39.3, 52.4, 10.5, 10.5 ns; remainder 0.10 printed as unattributed.
    #[test]
    fn incumbent_trace_shares() {
        let trace = IncumbentTrace::load(&repo_root().join(INCUMBENT_TRACE_FIXTURE_PATH))
            .expect("load incumbent-trace.json");
        assert_eq!(trace.total_ns, 262);
        assert_eq!(trace.stages.len(), 5);

        let expected = [
            ("constraint_solve", 123u64, "123.1"),
            ("constraint_construction", 39u64, "39.3"),
            ("kinematics_and_smooth_dynamics", 52u64, "52.4"),
            ("collision", 10u64, "10.5"),
            ("integration", 10u64, "10.5"),
        ];
        for (stage, (exp_name, exp_printed, exp_1dp)) in trace.stages.iter().zip(expected) {
            assert_eq!(stage.name, exp_name);
            assert_eq!(stage.printed_ns, exp_printed);
            assert_eq!(stage.rounded_ns_1dp, exp_1dp);
        }
        assert_eq!(
            trace.unattributed_share,
            ExactRational::new(1, 10).expect("0.10")
        );
        assert_eq!(trace.unattributed_rounded_ns_1dp, "26.2");
        let summary = trace.format_summary();
        assert!(
            summary.contains("unattributed=0.10 (26.2 ns)"),
            "remainder must be printed as unattributed, got: {summary}"
        );
    }

    /// Entry registered at ledger position 120 with its profile record at 100 -> rejected
    /// (`hyp.registered-after-measurement` naming both 120 and 100); at 80 -> accepted.
    #[test]
    fn registered_before_measured() {
        let base_reg = PerfHypothesisRegister::load(&repo_root().join(PERF_HYPOTHESES_PATH))
            .expect("load live perf.toml");
        let measurement = vec![MeasurementRecord {
            bead: "N21a-27".to_owned(),
            ledger_seq: 100,
            label: "M2 step profile".to_owned(),
        }];

        let mut late_reg = base_reg.clone();
        late_reg.entries[0].registered_at.seq = 120;
        let findings = lint_ledger_order(&late_reg, &measurement);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].rule, RULE_REGISTERED_AFTER_MEASUREMENT);
        assert_eq!(findings[0].entry_id, "H-TIME-1");
        assert!(findings[0].detail.contains("120"));
        assert!(findings[0].detail.contains("100"));

        let mut early_reg = base_reg;
        early_reg.entries[0].registered_at.seq = 80;
        let ok_findings = lint_ledger_order(&early_reg, &measurement);
        assert!(
            ok_findings.is_empty(),
            "entry registered at 80 before measurement at 100 must pass, got: {ok_findings:?}"
        );
    }

    /// Changing H-TIME-1's interval from [0.40, 0.60] to [0.35, 0.60] against the merge base
    /// is rejected (`hyp.prediction-edited`).
    #[test]
    fn prediction_is_immutable() {
        let raw = fs::read_to_string(repo_root().join(PERF_HYPOTHESES_PATH))
            .expect("read live perf.toml");
        let base = PerfHypothesisRegister::parse_str(&raw).expect("parse base");
        let edited_raw = raw.replacen("low = \"0.40\"", "low = \"0.35\"", 1);
        assert_ne!(edited_raw, raw, "replacement must change H-TIME-1");
        let edited = PerfHypothesisRegister::parse_str(&edited_raw).expect("parse edited");

        let findings = lint_against_base(&base, &edited);
        assert!(
            findings
                .iter()
                .any(|f| f.rule == RULE_PREDICTION_EDITED && f.entry_id == "H-TIME-1"),
            "widening H-TIME-1 interval must be rejected, got: {findings:?}"
        );
    }

    /// H-TIME-4 (`predicted = none`) may take `outcome = "recorded"`; H-TIME-1 (which carries
    /// a prediction interval) may not (`hyp.recorded-with-prediction`).
    #[test]
    fn recorded_only_without_prediction() {
        let base = PerfHypothesisRegister::load(&repo_root().join(PERF_HYPOTHESES_PATH))
            .expect("load live perf.toml");

        let mut ok_reg = base.clone();
        let h4 = ok_reg
            .entries
            .iter_mut()
            .find(|e| e.id == "H-TIME-4")
            .expect("H-TIME-4 present");
        h4.outcome = HypothesisOutcome::Recorded;
        h4.measured = "0.28".to_owned();
        let ok_findings = lint_register(&ok_reg);
        assert!(
            ok_findings.is_empty(),
            "H-TIME-4 taking `recorded` must pass, got: {ok_findings:?}"
        );
        assert!(
            lint_against_base(&base, &ok_reg).is_empty(),
            "transitioning H-TIME-4 once from unmeasured to recorded must pass base lint"
        );

        let mut bad_reg = base;
        let h1 = bad_reg
            .entries
            .iter_mut()
            .find(|e| e.id == "H-TIME-1")
            .expect("H-TIME-1 present");
        h1.outcome = HypothesisOutcome::Recorded;
        h1.measured = "0.48".to_owned();
        let bad_findings = lint_register(&bad_reg);
        assert!(
            bad_findings
                .iter()
                .any(|f| f.rule == RULE_RECORDED_WITH_PREDICTION && f.entry_id == "H-TIME-1"),
            "H-TIME-1 taking `recorded` must fail lint, got: {bad_findings:?}"
        );
    }
}
