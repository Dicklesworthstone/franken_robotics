#![deny(unsafe_code)]

//! Risk register (`registries/risks.toml`, schema `frob.risk/1`), its five loader rules,
//! completeness and cross-register checks, growth and retirement rules, severity tally
//! (including `X41-52` mutant `severity-tally-printed-rows-only`), exit review step
//! (`docs/delivery/exits/M<n>/risk-review.json`, schema `frob.riskreview/1`, and `N40-05`
//! attached-check contract), deterministic Markdown printout (`docs/delivery/risks.md`),
//! and CLI driver for `--example risks` (`N41-01`, §41.3–§41.5, §43.2).
//!
//! Determinism class D0; zero `unsafe`; library functions print nothing (rule L-7).

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fmt;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use frob_core::canon::{CanonError, Canonical, Value as CanonValue, to_canonical};
use frob_core::json::{Limits, admit};
use frob_core::registry::toml::{self, Fields, Table, Value};
use frob_core::testkit::registry as testkit_registry;

use crate::exit::open;
pub use crate::exit::open::Milestone;
use crate::reasons::HarnessReason;
use crate::register::{adr_exists, is_session_implementer};

/// All nine program milestones in canonical order (`M0`..`M8`).
pub const ALL_MILESTONES: [Milestone; 9] = [
    Milestone::M0,
    Milestone::M1,
    Milestone::M2,
    Milestone::M3,
    Milestone::M4,
    Milestone::M5,
    Milestone::M6,
    Milestone::M7,
    Milestone::M8,
];

/// Workspace-relative path of the risk register.
pub const RISKS_PATH: &str = "registries/risks.toml";

/// Expected top-level schema identifier for `registries/risks.toml`.
pub const RISKS_SCHEMA: &str = "frob.risk/1";

/// Workspace-relative path of the generated Markdown printout.
pub const RISKS_PRINTOUT_PATH: &str = "docs/delivery/risks.md";

/// Schema identifier of per-exit `risk-review.json` outputs.
pub const RISK_REVIEW_SCHEMA: &str = "frob.riskreview/1";

/// Schema identifier of optional reviewer readings input files (`risk-readings.toml`).
pub const RISK_READINGS_SCHEMA: &str = "frob.riskreadings/1";

/// Workspace-relative path of the negative-control registry (`BD-025`).
pub const CONTROLS_PATH: &str = "crates/frob-conformance/registry/controls.toml";

/// Exact total row count of the complete plan register (`RISK-01`..`RISK-59`, `K41-04`).
pub const EXPECTED_TOTAL_ROWS: usize = 59;

/// Exact printed row count before the four late foundation rows (`RISK-01`..`RISK-55`).
pub const PRINTED_ROWS_MAX_NUM: u32 = 55;

/// All six `N41-REF` harness refusal reasons owned by the risk loader.
pub const RISK_LOAD_REASONS: &[HarnessReason] = &[
    HarnessReason::RiskSeriesBroken,
    HarnessReason::RiskHopeMitigation,
    HarnessReason::RiskBareUpstream,
    HarnessReason::RiskDanglingRef,
    HarnessReason::RiskFieldInvalid,
    HarnessReason::RiskWithoutPlant,
];

/// Harness refusal reasons owned by the risk-review step.
pub const RISK_REVIEW_REASONS: &[HarnessReason] = &[
    HarnessReason::RiskNoReading,
    HarnessReason::RiskFiredNoOutcome,
    HarnessReason::ExitReviewImplements,
];

/// Exact expected severity totals across all 59 rows (`RISK-01`..`RISK-59`, `K41-04`).
pub const EXPECTED_SEVERITY_TOTALS: SeverityTally = SeverityTally {
    high: 28,
    medium: 29,
    low: 2,
};

/// Exact expected per-part severity tallies for Parts 1–4 (`N41-RISK1`..`N41-RISK4`).
pub const EXPECTED_PART_TALLIES: [SeverityTally; 4] = [
    SeverityTally {
        high: 7,
        medium: 6,
        low: 2,
    },
    SeverityTally {
        high: 10,
        medium: 5,
        low: 0,
    },
    SeverityTally {
        high: 4,
        medium: 11,
        low: 0,
    },
    SeverityTally {
        high: 7,
        medium: 7,
        low: 0,
    },
];

/// Canonical theme names for the four plan parts plus future extensions (`RISK-60+`).
pub const PART_THEMES: [&str; 5] = [
    "Foundations, toolchain, build and workspace",
    "Thesis, ten-fold and program",
    "Physics, numerics and device",
    "Evidence, evaluation, privacy and security",
    "Additional risks",
];

/// Transcribed 59-row `(id, first_readable)` table from §41.4 (`K41-05`).
///
/// Selection counts by milestone: M0=21, M1=9, M2=11, M3=15, M4=1, M5=2, M6..M8=0; sum=59.
pub const PLAN_FIRST_READABLE: &[(&str, Milestone)] = &[
    // M0 (21)
    ("RISK-01", Milestone::M0),
    ("RISK-02", Milestone::M0),
    ("RISK-03", Milestone::M0),
    ("RISK-04", Milestone::M0),
    ("RISK-07", Milestone::M0),
    ("RISK-08", Milestone::M0),
    ("RISK-10", Milestone::M0),
    ("RISK-18", Milestone::M0),
    ("RISK-20", Milestone::M0),
    ("RISK-21", Milestone::M0),
    ("RISK-22", Milestone::M0),
    ("RISK-23", Milestone::M0),
    ("RISK-24", Milestone::M0),
    ("RISK-25", Milestone::M0),
    ("RISK-36", Milestone::M0),
    ("RISK-48", Milestone::M0),
    ("RISK-53", Milestone::M0),
    ("RISK-54", Milestone::M0),
    ("RISK-55", Milestone::M0),
    ("RISK-56", Milestone::M0),
    ("RISK-57", Milestone::M0),
    // M1 (9)
    ("RISK-13", Milestone::M1),
    ("RISK-17", Milestone::M1),
    ("RISK-29", Milestone::M1),
    ("RISK-31", Milestone::M1),
    ("RISK-32", Milestone::M1),
    ("RISK-33", Milestone::M1),
    ("RISK-35", Milestone::M1),
    ("RISK-38", Milestone::M1),
    ("RISK-43", Milestone::M1),
    // M2 (11)
    ("RISK-05", Milestone::M2),
    ("RISK-06", Milestone::M2),
    ("RISK-09", Milestone::M2),
    ("RISK-11", Milestone::M2),
    ("RISK-12", Milestone::M2),
    ("RISK-30", Milestone::M2),
    ("RISK-39", Milestone::M2),
    ("RISK-40", Milestone::M2),
    ("RISK-45", Milestone::M2),
    ("RISK-46", Milestone::M2),
    ("RISK-58", Milestone::M2),
    // M3 (15)
    ("RISK-14", Milestone::M3),
    ("RISK-15", Milestone::M3),
    ("RISK-19", Milestone::M3),
    ("RISK-26", Milestone::M3),
    ("RISK-27", Milestone::M3),
    ("RISK-34", Milestone::M3),
    ("RISK-37", Milestone::M3),
    ("RISK-41", Milestone::M3),
    ("RISK-44", Milestone::M3),
    ("RISK-47", Milestone::M3),
    ("RISK-49", Milestone::M3),
    ("RISK-50", Milestone::M3),
    ("RISK-51", Milestone::M3),
    ("RISK-52", Milestone::M3),
    ("RISK-59", Milestone::M3),
    // M4 (1)
    ("RISK-28", Milestone::M4),
    // M5 (2)
    ("RISK-16", Milestone::M5),
    ("RISK-42", Milestone::M5),
];

/// Transcribed 59-row `(id, severity, part)` table from §41.3 / §41.5 and `N41-RISK1`..`N41-RISK4` (`K41-04`).
///
/// Totals: 28 High, 29 Medium, 2 Low.
/// Per part: Part 1 (7/6/2), Part 2 (10/5/0), Part 3 (4/11/0), Part 4 (7/7/0).
pub const PLAN_SEVERITIES: &[(&str, Severity, u8)] = &[
    // Part 1 (15 rows: 7 High, 6 Medium, 2 Low)
    ("RISK-01", Severity::High, 1),
    ("RISK-02", Severity::High, 1),
    ("RISK-03", Severity::High, 1),
    ("RISK-16", Severity::Low, 1),
    ("RISK-18", Severity::Medium, 1),
    ("RISK-19", Severity::Low, 1),
    ("RISK-20", Severity::Medium, 1),
    ("RISK-21", Severity::High, 1),
    ("RISK-22", Severity::High, 1),
    ("RISK-23", Severity::Medium, 1),
    ("RISK-24", Severity::High, 1),
    ("RISK-54", Severity::Medium, 1),
    ("RISK-55", Severity::Medium, 1),
    ("RISK-56", Severity::High, 1),
    ("RISK-57", Severity::Medium, 1),
    // Part 2 (15 rows: 10 High, 5 Medium, 0 Low)
    ("RISK-09", Severity::Medium, 2),
    ("RISK-10", Severity::High, 2),
    ("RISK-25", Severity::High, 2),
    ("RISK-26", Severity::High, 2),
    ("RISK-27", Severity::High, 2),
    ("RISK-28", Severity::High, 2),
    ("RISK-29", Severity::Medium, 2),
    ("RISK-30", Severity::High, 2),
    ("RISK-33", Severity::High, 2),
    ("RISK-43", Severity::Medium, 2),
    ("RISK-46", Severity::Medium, 2),
    ("RISK-51", Severity::High, 2),
    ("RISK-52", Severity::Medium, 2),
    ("RISK-53", Severity::High, 2),
    ("RISK-59", Severity::High, 2),
    // Part 3 (15 rows: 4 High, 11 Medium, 0 Low)
    ("RISK-04", Severity::Medium, 3),
    ("RISK-05", Severity::High, 3),
    ("RISK-06", Severity::Medium, 3),
    ("RISK-07", Severity::Medium, 3),
    ("RISK-08", Severity::Medium, 3),
    ("RISK-13", Severity::Medium, 3),
    ("RISK-31", Severity::High, 3),
    ("RISK-32", Severity::High, 3),
    ("RISK-40", Severity::Medium, 3),
    ("RISK-41", Severity::Medium, 3),
    ("RISK-42", Severity::Medium, 3),
    ("RISK-45", Severity::Medium, 3),
    ("RISK-47", Severity::Medium, 3),
    ("RISK-48", Severity::Medium, 3),
    ("RISK-58", Severity::High, 3),
    // Part 4 (14 rows: 7 High, 7 Medium, 0 Low)
    ("RISK-11", Severity::Medium, 4),
    ("RISK-12", Severity::High, 4),
    ("RISK-14", Severity::Medium, 4),
    ("RISK-15", Severity::Medium, 4),
    ("RISK-17", Severity::Medium, 4),
    ("RISK-34", Severity::High, 4),
    ("RISK-35", Severity::High, 4),
    ("RISK-36", Severity::High, 4),
    ("RISK-37", Severity::High, 4),
    ("RISK-38", Severity::High, 4),
    ("RISK-39", Severity::Medium, 4),
    ("RISK-44", Severity::High, 4),
    ("RISK-49", Severity::Medium, 4),
    ("RISK-50", Severity::Medium, 4),
];

// ============================================================================
// Core domain types
// ============================================================================

/// Closed severity set (`high | medium | low`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    High,
    Medium,
    Low,
}

impl Severity {
    /// Parse a closed severity string.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "high" => Some(Self::High),
            "medium" => Some(Self::Medium),
            "low" => Some(Self::Low),
            _ => None,
        }
    }

    /// Canonical lowercase string form.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::High => "high",
            Self::Medium => "medium",
            Self::Low => "low",
        }
    }

    /// Title-case display form used in Markdown printouts.
    #[must_use]
    pub const fn display_title(self) -> &'static str {
        match self {
            Self::High => "High",
            Self::Medium => "Medium",
            Self::Low => "Low",
        }
    }
}

impl fmt::Display for Severity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Closed status set (`open | retired`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RiskStatus {
    Open,
    Retired,
}

impl RiskStatus {
    /// Parse a closed status string.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "open" => Some(Self::Open),
            "retired" => Some(Self::Retired),
            _ => None,
        }
    }

    /// Canonical lowercase string form.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Retired => "retired",
        }
    }
}

impl fmt::Display for RiskStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Closed detector kind set (`check | gate | admission | ledger-query | review-listing`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DetectorKind {
    Check,
    Gate,
    Admission,
    LedgerQuery,
    ReviewListing,
}

impl DetectorKind {
    /// Parse a closed detector kind.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "check" => Some(Self::Check),
            "gate" => Some(Self::Gate),
            "admission" => Some(Self::Admission),
            "ledger-query" => Some(Self::LedgerQuery),
            "review-listing" => Some(Self::ReviewListing),
            _ => None,
        }
    }

    /// Canonical string form.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Check => "check",
            Self::Gate => "gate",
            Self::Admission => "admission",
            Self::LedgerQuery => "ledger-query",
            Self::ReviewListing => "review-listing",
        }
    }

    /// True when the detector can be evaluated mechanically before manual review.
    #[must_use]
    pub const fn is_mechanical(self) -> bool {
        !matches!(self, Self::ReviewListing)
    }
}

/// Detector record on a risk row (`detector = { kind = "...", ref = "..." }`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Detector {
    pub kind: DetectorKind,
    pub reference: String,
}

/// One admitted mitigation entry (rule 3: never a hope, never a bare upstream item).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mitigation {
    /// A mechanism backed by a named gate (`kind = "mechanism"`).
    Mechanism { text: String, gate: String },
    /// A pre-named fallback backed by a kill gate (`kind = "fallback"`).
    Fallback { text: String, kill_gate: String },
    /// An owner decision with a fail-closed default backed by an open question (`kind = "owner-default"`).
    OwnerDefault { text: String, open: String },
}

impl Mitigation {
    /// Canonical `kind` discriminant.
    #[must_use]
    pub const fn kind_str(&self) -> &'static str {
        match self {
            Self::Mechanism { .. } => "mechanism",
            Self::Fallback { .. } => "fallback",
            Self::OwnerDefault { .. } => "owner-default",
        }
    }

    /// Human description text.
    #[must_use]
    pub fn text(&self) -> &str {
        match self {
            Self::Mechanism { text, .. }
            | Self::Fallback { text, .. }
            | Self::OwnerDefault { text, .. } => text,
        }
    }

    /// Referenced gate, kill gate, or open question identifier.
    #[must_use]
    pub fn anchor_id(&self) -> &str {
        match self {
            Self::Mechanism { gate, .. } => gate,
            Self::Fallback { kill_gate, .. } => kill_gate,
            Self::OwnerDefault { open, .. } => open,
        }
    }
}

/// An upstream work item cited by a risk row; requires a non-empty `interim_posture`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpstreamItem {
    pub id: String,
    pub interim_posture: String,
}

/// Lifecycle state of a risk row's planted instance (`declared | runnable`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PlantState {
    Declared,
    Runnable,
}

impl PlantState {
    /// Parse a closed plant state string.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "declared" => Some(Self::Declared),
            "runnable" => Some(Self::Runnable),
            _ => None,
        }
    }

    /// Canonical string form.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Declared => "declared",
            Self::Runnable => "runnable",
        }
    }
}

/// Planted negative-control binding on a risk row (`planted = { ... }`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlantedInstance {
    pub slug: String,
    pub text: String,
    pub due: Milestone,
    pub state: PlantState,
    pub control: Option<String>,
}

/// One validated `[[risk]]` record from `registries/risks.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RiskRow {
    pub id: String,
    pub number: u32,
    pub title: String,
    pub severity: Severity,
    pub owner: String,
    pub signal: String,
    pub detector: Detector,
    pub mitigation: Vec<Mitigation>,
    pub upstream: Vec<UpstreamItem>,
    pub detects: Vec<String>,
    pub beads: Vec<String>,
    pub planted: PlantedInstance,
    pub first_readable: Milestone,
    pub status: RiskStatus,
    pub retired_by: String,
    pub theme: Option<String>,
}

impl RiskRow {
    /// Theme bucket for the generated Markdown printout.
    #[must_use]
    pub fn effective_theme(&self) -> &str {
        if let Some(t) = self.theme.as_deref()
            && !t.trim().is_empty()
        {
            return t;
        }
        part_theme_for_risk(self.number)
    }

    /// Plan part (`1..=4`) for `RISK-01`..`RISK-59`, or `None` for `RISK-60+`.
    #[must_use]
    pub fn plan_part(&self) -> Option<u8> {
        plan_part_for_number(self.number)
    }
}

/// Parsed and validated risk register.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RiskRegister {
    pub schema: String,
    pub rows: Vec<RiskRow>,
    pub id_to_index: BTreeMap<String, usize>,
}

impl RiskRegister {
    /// Look up a row by `RISK-nn` identifier.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&RiskRow> {
        self.id_to_index.get(id).map(|&idx| &self.rows[idx])
    }

    /// Maximum numeric risk ID present, or `0` if empty.
    #[must_use]
    pub fn max_number(&self) -> u32 {
        self.rows.iter().map(|r| r.number).max().unwrap_or(0)
    }
}

/// Severity counts across a set of risk rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SeverityTally {
    pub high: usize,
    pub medium: usize,
    pub low: usize,
}

impl SeverityTally {
    /// Total rows counted.
    #[must_use]
    pub const fn total(self) -> usize {
        self.high + self.medium + self.low
    }

    fn bump(&mut self, sev: Severity) {
        match sev {
            Severity::High => self.high += 1,
            Severity::Medium => self.medium += 1,
            Severity::Low => self.low += 1,
        }
    }
}

impl Canonical for SeverityTally {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.int53("high", self.high as i64)?;
            o.int53("low", self.low as i64)?;
            o.int53("medium", self.medium as i64)?;
            o.int53("total", self.total() as i64)?;
            Ok(())
        })
    }
}

/// Typed load / validation error carrying the row identifier and `N41-REF` harness reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RiskLoadError {
    pub file: String,
    pub row: Option<String>,
    pub rule: u8,
    pub reason: HarnessReason,
    pub message: String,
}

impl RiskLoadError {
    #[must_use]
    pub fn new(
        file: impl Into<String>,
        row: Option<String>,
        rule: u8,
        reason: HarnessReason,
        message: impl Into<String>,
    ) -> Self {
        Self {
            file: file.into(),
            row,
            rule,
            reason,
            message: message.into(),
        }
    }
}

impl fmt::Display for RiskLoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.row {
            Some(row) => write!(
                f,
                "reason={}\n{} (rule {}, row {}): {}",
                self.reason.as_str(),
                self.file,
                self.rule,
                row,
                self.message
            ),
            None => write!(
                f,
                "reason={}\n{} (rule {}): {}",
                self.reason.as_str(),
                self.file,
                self.rule,
                self.message
            ),
        }
    }
}

impl std::error::Error for RiskLoadError {}

impl Canonical for RiskLoadError {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("file", &self.file)?;
            o.str("message", &self.message)?;
            o.bool("ok", false)?;
            o.str("reason", self.reason.as_str())?;
            match &self.row {
                Some(r) => o.str("row", r)?,
                None => o.null("row")?,
            }
            o.int53("rule", i64::from(self.rule))?;
            Ok(())
        })
    }
}

/// Loader configuration options.
#[derive(Debug, Clone)]
pub struct LoadOptions {
    /// Enforce rule 4 gate lookup against `registries/gates.toml`.
    pub verify_gates: bool,
    /// Enforce rule 4 bead key existence & non-superseded status against tracker export.
    pub verify_beads: bool,
    /// Enforce rule 5 `runnable` control registration against `controls.toml` when present.
    pub verify_controls: bool,
    /// Current milestone exit; if `Some(m)`, a `declared` plant with `due <= m` fails with
    /// `plant-declared-past-due`.
    pub current_milestone: Option<Milestone>,
    /// Optional previous register snapshot to enforce growth (next free number) and
    /// retirement (tombstoned rows never deleted or renumbered / reused).
    pub previous: Option<RiskRegister>,
}

impl Default for LoadOptions {
    fn default() -> Self {
        Self {
            verify_gates: true,
            verify_beads: true,
            verify_controls: true,
            current_milestone: None,
            previous: None,
        }
    }
}

// ============================================================================
// Identifier, severity, and first-readable helpers
// ============================================================================

/// Locate workspace root, honoring `FROB_RISKS_ROOT`, `FROB_REGISTRY_ROOT`, and
/// `FROB_CONFORMANCE_ROOT`.
#[must_use]
pub fn workspace_root() -> PathBuf {
    for var in [
        "FROB_RISKS_ROOT",
        "FROB_REGISTRY_ROOT",
        "FROB_CONFORMANCE_ROOT",
    ] {
        if let Some(ov) = env::var_os(var)
            && !ov.is_empty()
        {
            return PathBuf::from(ov);
        }
    }
    testkit_registry::root().unwrap_or_else(|_| PathBuf::from("."))
}

/// Parse a `RISK-nn` identifier (2+ ASCII digits, `>= 1`, canonical zero-padded width for `1..=99`).
#[must_use]
pub fn parse_risk_id(id: &str) -> Option<u32> {
    let rest = id.strip_prefix("RISK-")?;
    if rest.len() < 2 || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let num: u32 = rest.parse().ok()?;
    if num == 0 {
        return None;
    }
    let canonical = format_risk_id(num);
    if id != canonical {
        return None;
    }
    Some(num)
}

/// Format a risk number as `RISK-01`..`RISK-99`, `RISK-100`..
#[must_use]
pub fn format_risk_id(num: u32) -> String {
    format!("RISK-{num:02}")
}

/// Check syntactic validity of an `OPEN-<CODE>-<digits>` identifier (plain load rule 4).
///
/// Well-formed examples: `OPEN-SUITE-3`, `OPEN-NOPE-9`, `OPEN-PROG-1`.
/// Malformed examples: `OPEN_9`, `OPEN-`, `OPEN-foo-1`, `OPEN-SUITE-0`, `OPEN-SUITE-abc`.
#[must_use]
pub fn is_valid_open_id_syntax(id: &str) -> bool {
    let Some(rest) = id.strip_prefix("OPEN-") else {
        return false;
    };
    let Some((code, num_str)) = rest.rsplit_once('-') else {
        return false;
    };
    if code.is_empty()
        || !code
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        || !code.as_bytes()[0].is_ascii_uppercase()
    {
        return false;
    }
    if num_str.is_empty() || !num_str.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    num_str.parse::<u32>().is_ok_and(|n| n >= 1)
}

/// Check syntactic validity of an `NC-nnnn` negative-control identifier (4 digits).
#[must_use]
pub fn is_valid_nc_id(id: &str) -> bool {
    let Some(rest) = id.strip_prefix("NC-") else {
        return false;
    };
    rest.len() == 4 && rest.bytes().all(|b| b.is_ascii_digit())
}

/// Plan part number (`1..=4`) for `RISK-01`..`RISK-59`, or `None` for extensions (`RISK-60+`).
#[must_use]
pub fn plan_part_for_number(num: u32) -> Option<u8> {
    let target = format_risk_id(num);
    PLAN_SEVERITIES
        .iter()
        .find(|(id, _, _)| *id == target)
        .map(|(_, _, part)| *part)
}

/// Canonical theme label for a risk number.
#[must_use]
pub fn part_theme_for_risk(num: u32) -> &'static str {
    match plan_part_for_number(num) {
        Some(1) => PART_THEMES[0],
        Some(2) => PART_THEMES[1],
        Some(3) => PART_THEMES[2],
        Some(4) => PART_THEMES[3],
        _ => PART_THEMES[4],
    }
}

/// Tally `(id, severity)` pairs.
///
/// Under the `X41-52` control mutant (`gauntlet-mutations` + `severity-tally-printed-rows-only`),
/// drops rows with number `> 55` (the four late rows `RISK-56`..`RISK-59`: 3 High, 1 Medium),
/// yielding 25 High, 28 Medium, 2 Low instead of 28, 29, 2.
#[must_use]
pub fn tally_severities(pairs: &[(&str, Severity)]) -> SeverityTally {
    let mut out = SeverityTally::default();
    for &(id, sev) in pairs {
        #[cfg(all(
            feature = "gauntlet-mutations",
            feature = "severity-tally-printed-rows-only"
        ))]
        {
            if parse_risk_id(id).is_some_and(|n| n > PRINTED_ROWS_MAX_NUM) {
                continue;
            }
        }
        #[cfg(not(all(
            feature = "gauntlet-mutations",
            feature = "severity-tally-printed-rows-only"
        )))]
        let _ = id;
        out.bump(sev);
    }
    out
}

/// Tally severities across all rows in a loaded [`RiskRegister`].
#[must_use]
pub fn tally_register(reg: &RiskRegister) -> SeverityTally {
    let pairs: Vec<(&str, Severity)> = reg
        .rows
        .iter()
        .map(|r| (r.id.as_str(), r.severity))
        .collect();
    tally_severities(&pairs)
}

/// Compute per-part severity tallies for parts `1..=4` over `(id, severity, part)` tuples.
#[must_use]
pub fn tally_severities_by_part(entries: &[(&str, Severity, u8)]) -> [SeverityTally; 4] {
    let mut parts: [Vec<(&str, Severity)>; 4] = Default::default();
    for &(id, sev, part) in entries {
        if (1..=4).contains(&part) {
            parts[usize::from(part - 1)].push((id, sev));
        }
    }
    [
        tally_severities(&parts[0]),
        tally_severities(&parts[1]),
        tally_severities(&parts[2]),
        tally_severities(&parts[3]),
    ]
}

/// Group `(id, first_readable)` pairs by their first-readable milestone (`K41-05`).
#[must_use]
pub fn select_first_readable(pairs: &[(&str, Milestone)]) -> BTreeMap<Milestone, Vec<String>> {
    let mut map: BTreeMap<Milestone, Vec<String>> = BTreeMap::new();
    for m in ALL_MILESTONES {
        map.insert(m, Vec::new());
    }
    for &(id, m) in pairs {
        map.entry(m).or_default().push(id.to_owned());
    }
    for ids in map.values_mut() {
        ids.sort_by_key(|id| (parse_risk_id(id).unwrap_or(u32::MAX), id.clone()));
    }
    map
}

/// Group a loaded register's rows by their `first_readable` milestone.
#[must_use]
pub fn select_register_first_readable(reg: &RiskRegister) -> BTreeMap<Milestone, Vec<String>> {
    let pairs: Vec<(&str, Milestone)> = reg
        .rows
        .iter()
        .map(|r| (r.id.as_str(), r.first_readable))
        .collect();
    select_first_readable(&pairs)
}

/// Partition a register's rows for a milestone exit review.
#[derive(Debug, Clone)]
pub struct ExitSelection<'a> {
    /// Open rows with `first_readable <= exit` (selected for reading).
    pub readable: Vec<&'a RiskRow>,
    /// Open rows with `first_readable > exit` (recorded separately as `not-readable`).
    pub not_readable: Vec<&'a RiskRow>,
    /// Retired rows kept in the register (not selected for firing readings).
    pub retired: Vec<&'a RiskRow>,
}

/// Select rows for milestone exit `exit`.
#[must_use]
pub fn select_for_exit(reg: &RiskRegister, exit: Milestone) -> ExitSelection<'_> {
    let mut readable = Vec::new();
    let mut not_readable = Vec::new();
    let mut retired = Vec::new();
    for row in &reg.rows {
        match row.status {
            RiskStatus::Retired => retired.push(row),
            RiskStatus::Open => {
                if row.first_readable <= exit {
                    readable.push(row);
                } else {
                    not_readable.push(row);
                }
            }
        }
    }
    readable.sort_by_key(|r| r.number);
    not_readable.sort_by_key(|r| r.number);
    retired.sort_by_key(|r| r.number);
    ExitSelection {
        readable,
        not_readable,
        retired,
    }
}

// ============================================================================
// Loader (Rules 1..5 + growth/retirement)
// ============================================================================

/// Load and validate `registries/risks.toml` under `root` with default options.
pub fn load_register(root: &Path) -> Result<RiskRegister, RiskLoadError> {
    load_register_with_options(root, &LoadOptions::default())
}

/// Load and validate `registries/risks.toml` under `root` with custom [`LoadOptions`].
pub fn load_register_with_options(
    root: &Path,
    opts: &LoadOptions,
) -> Result<RiskRegister, RiskLoadError> {
    let path = root.join(RISKS_PATH);
    let bytes = fs::read(&path).map_err(|e| {
        RiskLoadError::new(
            RISKS_PATH,
            None,
            1,
            HarnessReason::RiskFieldInvalid,
            format!("failed to read `{}`: {e}", path.display()),
        )
    })?;
    parse_and_validate_bytes(&bytes, RISKS_PATH, Some(root), opts)
}

/// Parse and validate raw TOML bytes of a risk register.
pub fn parse_and_validate_bytes(
    bytes: &[u8],
    file: &str,
    root: Option<&Path>,
    opts: &LoadOptions,
) -> Result<RiskRegister, RiskLoadError> {
    let root_tbl = toml::parse(bytes).map_err(|e| {
        RiskLoadError::new(
            file,
            None,
            1,
            HarnessReason::RiskFieldInvalid,
            e.to_string(),
        )
    })?;
    let mut top = Fields::new(root_tbl, "risks");
    let schema = top.require_str("schema").map_err(|e| {
        RiskLoadError::new(
            file,
            None,
            1,
            HarnessReason::RiskFieldInvalid,
            e.to_string(),
        )
    })?;
    if schema != RISKS_SCHEMA {
        return Err(top.fail(RiskLoadError::new(
            file,
            None,
            1,
            HarnessReason::RiskFieldInvalid,
            format!("expected schema `{RISKS_SCHEMA}`, got `{schema}`"),
        )));
    }
    let raw_rows = top
        .opt_array("risk")
        .map_err(|e| {
            RiskLoadError::new(
                file,
                None,
                1,
                HarnessReason::RiskFieldInvalid,
                e.to_string(),
            )
        })?
        .unwrap_or_default();
    top.finish().map_err(|e| {
        RiskLoadError::new(
            file,
            None,
            1,
            HarnessReason::RiskFieldInvalid,
            e.to_string(),
        )
    })?;

    let known_gates = if opts.verify_gates {
        root.and_then(load_known_gate_ids)
    } else {
        None
    };
    let tracker_beads = if opts.verify_beads {
        root.and_then(load_tracker_bead_index)
    } else {
        None
    };
    let known_controls = if opts.verify_controls {
        root.and_then(load_known_control_ids)
    } else {
        None
    };

    let mut rows = Vec::with_capacity(raw_rows.len());
    let mut id_to_index = BTreeMap::new();

    for (idx, val) in raw_rows.into_iter().enumerate() {
        let Value::Table(tbl) = val.value else {
            return Err(RiskLoadError::new(
                file,
                Some(format!("risk[{idx}]")),
                1,
                HarnessReason::RiskFieldInvalid,
                "each `[[risk]]` entry must be a table",
            ));
        };
        let row = parse_and_validate_row(
            tbl,
            idx,
            file,
            known_gates.as_ref(),
            tracker_beads.as_ref(),
            known_controls.as_ref(),
            opts.current_milestone,
        )?;
        // Rule 1: unique RISK-nn identifiers.
        if id_to_index.insert(row.id.clone(), rows.len()).is_some() {
            return Err(RiskLoadError::new(
                file,
                Some(row.id.clone()),
                1,
                HarnessReason::RiskSeriesBroken,
                format!("duplicate risk identifier `{}`", row.id),
            ));
        }
        rows.push(row);
    }

    let reg = RiskRegister {
        schema,
        rows,
        id_to_index,
    };

    if let Some(prev) = &opts.previous {
        validate_growth_and_retirement(prev, &reg, file)?;
    }

    Ok(reg)
}

fn parse_and_validate_row(
    tbl: Table,
    idx: usize,
    file: &str,
    known_gates: Option<&BTreeSet<String>>,
    tracker_beads: Option<&TrackerBeadIndex>,
    known_controls: Option<&BTreeSet<String>>,
    current_milestone: Option<Milestone>,
) -> Result<RiskRow, RiskLoadError> {
    let raw_id_hint = tbl
        .get("id")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .unwrap_or_else(|| format!("risk[{idx}]"));
    let row_err = |rule: u8, reason: HarnessReason, msg: String| {
        RiskLoadError::new(file, Some(raw_id_hint.clone()), rule, reason, msg)
    };

    let mut f = Fields::new(tbl, "risk");
    let id = f
        .require_str("id")
        .map_err(|e| row_err(1, HarnessReason::RiskSeriesBroken, e.to_string()))?;
    let number = parse_risk_id(&id).ok_or_else(|| {
        row_err(
            1,
            HarnessReason::RiskSeriesBroken,
            format!("invalid risk identifier `{id}` (expected `RISK-nn`, e.g. `RISK-01`)"),
        )
    })?;

    let title = f
        .require_str("title")
        .map_err(|e| row_err(2, HarnessReason::RiskFieldInvalid, e.to_string()))?;
    let severity_raw = f
        .require_str("severity")
        .map_err(|e| row_err(2, HarnessReason::RiskFieldInvalid, e.to_string()))?;
    let owner = f
        .require_str("owner")
        .map_err(|e| row_err(2, HarnessReason::RiskFieldInvalid, e.to_string()))?;
    let signal = f
        .require_str("signal")
        .map_err(|e| row_err(2, HarnessReason::RiskFieldInvalid, e.to_string()))?;
    let detector_tbl = f
        .require_table("detector")
        .map_err(|e| row_err(2, HarnessReason::RiskFieldInvalid, e.to_string()))?;
    let mitigation_raw = f
        .opt_array("mitigation")
        .map_err(|e| row_err(3, HarnessReason::RiskHopeMitigation, e.to_string()))?;
    let upstream_raw = f
        .opt_array("upstream")
        .map_err(|e| row_err(3, HarnessReason::RiskBareUpstream, e.to_string()))?
        .unwrap_or_default();
    let detects_raw = f
        .require_array("detects")
        .map_err(|e| row_err(4, HarnessReason::RiskDanglingRef, e.to_string()))?;
    let beads_raw = f
        .require_array("beads")
        .map_err(|e| row_err(4, HarnessReason::RiskDanglingRef, e.to_string()))?;
    let planted_opt = f
        .opt_table("planted")
        .map_err(|e| row_err(5, HarnessReason::RiskWithoutPlant, e.to_string()))?;
    let first_readable_raw = f
        .require_str("first_readable")
        .map_err(|e| row_err(5, HarnessReason::RiskFieldInvalid, e.to_string()))?;
    let status_raw = f
        .require_str("status")
        .map_err(|e| row_err(2, HarnessReason::RiskFieldInvalid, e.to_string()))?;
    let retired_by = f
        .opt_str("retired_by")
        .map_err(|e| row_err(2, HarnessReason::RiskFieldInvalid, e.to_string()))?
        .unwrap_or_default();
    let theme = f
        .opt_str("theme")
        .map_err(|e| row_err(2, HarnessReason::RiskFieldInvalid, e.to_string()))?;
    f.finish()
        .map_err(|e| row_err(2, HarnessReason::RiskFieldInvalid, e.to_string()))?;

    // Rule 2: non-empty core prose fields & closed severity/status sets.
    if title.trim().is_empty() {
        return Err(row_err(
            2,
            HarnessReason::RiskFieldInvalid,
            "risk `title` must be non-empty".to_owned(),
        ));
    }
    if owner.trim().is_empty() {
        return Err(row_err(
            2,
            HarnessReason::RiskFieldInvalid,
            "risk `owner` must be non-empty".to_owned(),
        ));
    }
    if signal.trim().is_empty() {
        return Err(row_err(
            2,
            HarnessReason::RiskFieldInvalid,
            "risk `signal` must be non-empty".to_owned(),
        ));
    }

    let severity = Severity::parse(&severity_raw).ok_or_else(|| {
        row_err(
            2,
            HarnessReason::RiskFieldInvalid,
            format!("invalid severity `{severity_raw}` (expected high | medium | low)"),
        )
    })?;
    let status = RiskStatus::parse(&status_raw).ok_or_else(|| {
        row_err(
            2,
            HarnessReason::RiskFieldInvalid,
            format!("invalid status `{status_raw}` (expected open | retired)"),
        )
    })?;
    if status == RiskStatus::Retired && retired_by.trim().is_empty() {
        return Err(row_err(
            2,
            HarnessReason::RiskFieldInvalid,
            format!("retired risk `{id}` must name `retired_by` (the gate or ADR that retired it)"),
        ));
    }
    if status == RiskStatus::Open && !retired_by.trim().is_empty() {
        return Err(row_err(
            2,
            HarnessReason::RiskFieldInvalid,
            format!("open risk `{id}` must not set `retired_by` (`{retired_by}`)"),
        ));
    }

    // Detector table.
    let mut df = Fields::new(detector_tbl, "detector");
    let det_kind_raw = df
        .require_str("kind")
        .map_err(|e| row_err(2, HarnessReason::RiskFieldInvalid, e.to_string()))?;
    let det_ref = df
        .require_str("ref")
        .map_err(|e| row_err(2, HarnessReason::RiskFieldInvalid, e.to_string()))?;
    df.finish()
        .map_err(|e| row_err(2, HarnessReason::RiskFieldInvalid, e.to_string()))?;
    let det_kind = DetectorKind::parse(&det_kind_raw).ok_or_else(|| {
        row_err(
            2,
            HarnessReason::RiskFieldInvalid,
            format!(
                "invalid detector.kind `{det_kind_raw}` (expected check | gate | admission | ledger-query | review-listing)"
            ),
        )
    })?;
    if det_ref.trim().is_empty() {
        return Err(row_err(
            2,
            HarnessReason::RiskFieldInvalid,
            "detector.ref must be non-empty".to_owned(),
        ));
    }
    let detector = Detector {
        kind: det_kind,
        reference: det_ref,
    };

    // Rule 3: upstream entries each require non-empty `interim_posture`.
    let mut upstream = Vec::with_capacity(upstream_raw.len());
    for (u_idx, item) in upstream_raw.into_iter().enumerate() {
        match item.value {
            Value::Str(bare_id) => {
                return Err(row_err(
                    3,
                    HarnessReason::RiskBareUpstream,
                    format!(
                        "upstream[{u_idx}] (`{bare_id}`) is a bare string without `interim_posture`"
                    ),
                ));
            }
            Value::Table(utbl) => {
                let mut uf = Fields::new(utbl, "upstream");
                let u_id = match uf
                    .opt_str("id")
                    .map_err(|e| row_err(3, HarnessReason::RiskBareUpstream, e.to_string()))?
                {
                    Some(s) => s,
                    None => uf
                        .require_str("ref")
                        .map_err(|e| row_err(3, HarnessReason::RiskBareUpstream, e.to_string()))?,
                };
                let posture = uf
                    .opt_str("interim_posture")
                    .map_err(|e| row_err(3, HarnessReason::RiskBareUpstream, e.to_string()))?
                    .unwrap_or_default();
                uf.finish()
                    .map_err(|e| row_err(3, HarnessReason::RiskBareUpstream, e.to_string()))?;
                if u_id.trim().is_empty() {
                    return Err(row_err(
                        3,
                        HarnessReason::RiskBareUpstream,
                        format!("upstream[{u_idx}] must name a non-empty work item id"),
                    ));
                }
                if posture.trim().is_empty() {
                    return Err(row_err(
                        3,
                        HarnessReason::RiskBareUpstream,
                        format!(
                            "upstream work item `{u_id}` is missing a non-empty `interim_posture`"
                        ),
                    ));
                }
                upstream.push(UpstreamItem {
                    id: u_id,
                    interim_posture: posture,
                });
            }
            _ => {
                return Err(row_err(
                    3,
                    HarnessReason::RiskBareUpstream,
                    format!(
                        "upstream[{u_idx}] must be an inline table with `id` and `interim_posture`"
                    ),
                ));
            }
        }
    }

    // Rule 3: mitigations — non-empty, never a hope, never upstream-only.
    let mitigation_items = mitigation_raw.unwrap_or_default();
    if mitigation_items.is_empty() {
        if !upstream.is_empty() {
            return Err(row_err(
                3,
                HarnessReason::RiskBareUpstream,
                format!(
                    "risk `{id}` names upstream work item(s) without a mechanism, fallback, or owner-default mitigation"
                ),
            ));
        }
        return Err(row_err(
            3,
            HarnessReason::RiskHopeMitigation,
            format!("risk `{id}` has an empty `mitigation` list"),
        ));
    }

    let mut mitigation = Vec::with_capacity(mitigation_items.len());
    for (m_idx, item) in mitigation_items.into_iter().enumerate() {
        let Value::Table(mtbl) = item.value else {
            return Err(row_err(
                3,
                HarnessReason::RiskHopeMitigation,
                format!("mitigation[{m_idx}] must be an inline table"),
            ));
        };
        let mut mf = Fields::new(mtbl, "mitigation");
        let kind = mf
            .require_str("kind")
            .map_err(|e| row_err(3, HarnessReason::RiskHopeMitigation, e.to_string()))?;
        let text = mf
            .opt_str("text")
            .map_err(|e| row_err(3, HarnessReason::RiskHopeMitigation, e.to_string()))?
            .unwrap_or_default();
        match kind.as_str() {
            "mechanism" => {
                let gate = mf
                    .opt_str("gate")
                    .map_err(|e| row_err(3, HarnessReason::RiskHopeMitigation, e.to_string()))?
                    .unwrap_or_default();
                mf.finish()
                    .map_err(|e| row_err(3, HarnessReason::RiskHopeMitigation, e.to_string()))?;
                if text.trim().is_empty() || gate.trim().is_empty() {
                    return Err(row_err(
                        3,
                        HarnessReason::RiskHopeMitigation,
                        format!(
                            "mitigation[{m_idx}] of kind `mechanism` must provide non-empty `text` and `gate`"
                        ),
                    ));
                }
                mitigation.push(Mitigation::Mechanism { text, gate });
            }
            "fallback" => {
                let kg = match mf
                    .opt_str("kill_gate")
                    .map_err(|e| row_err(3, HarnessReason::RiskHopeMitigation, e.to_string()))?
                {
                    Some(s) => s,
                    None => mf
                        .opt_str("gate")
                        .map_err(|e| row_err(3, HarnessReason::RiskHopeMitigation, e.to_string()))?
                        .unwrap_or_default(),
                };
                mf.finish()
                    .map_err(|e| row_err(3, HarnessReason::RiskHopeMitigation, e.to_string()))?;
                if text.trim().is_empty() || kg.trim().is_empty() {
                    return Err(row_err(
                        3,
                        HarnessReason::RiskHopeMitigation,
                        format!(
                            "mitigation[{m_idx}] of kind `fallback` must provide non-empty `text` and `kill_gate` (or `gate`)"
                        ),
                    ));
                }
                mitigation.push(Mitigation::Fallback {
                    text,
                    kill_gate: kg,
                });
            }
            "owner-default" => {
                let open_id = mf
                    .opt_str("open")
                    .map_err(|e| row_err(3, HarnessReason::RiskHopeMitigation, e.to_string()))?
                    .unwrap_or_default();
                mf.finish()
                    .map_err(|e| row_err(3, HarnessReason::RiskHopeMitigation, e.to_string()))?;
                if text.trim().is_empty() || open_id.trim().is_empty() {
                    return Err(row_err(
                        3,
                        HarnessReason::RiskHopeMitigation,
                        format!(
                            "mitigation[{m_idx}] of kind `owner-default` must provide non-empty `text` and `open`"
                        ),
                    ));
                }
                // Rule 4 (plain load): every `open` identifier must be well formed.
                if !is_valid_open_id_syntax(&open_id) {
                    return Err(row_err(
                        4,
                        HarnessReason::RiskFieldInvalid,
                        format!(
                            "mitigation[{m_idx}] has malformed open-question identifier `{open_id}` (expected `OPEN-<CODE>-<n>`)"
                        ),
                    ));
                }
                mitigation.push(Mitigation::OwnerDefault {
                    text,
                    open: open_id,
                });
            }
            // Value-level rejections: `mf.fail` marks the table failed so its drop guard does not fire.
            "upstream" => {
                return Err(mf.fail(row_err(
                    3,
                    HarnessReason::RiskBareUpstream,
                    format!(
                        "mitigation[{m_idx}] has kind `upstream`; an upstream work item is never a mitigation by itself"
                    ),
                )));
            }
            other => {
                return Err(mf.fail(row_err(
                    3,
                    HarnessReason::RiskHopeMitigation,
                    format!(
                        "mitigation[{m_idx}] has forbidden kind `{other}` (expected mechanism | fallback | owner-default)"
                    ),
                )));
            }
        }
    }

    // Rule 4: `detects` identifiers (gate in registries/gates.toml or literal `review-listing`).
    let mut detects = Vec::with_capacity(detects_raw.len());
    if detects_raw.is_empty() {
        return Err(row_err(
            4,
            HarnessReason::RiskDanglingRef,
            format!("risk `{id}` must list at least one entry in `detects`"),
        ));
    }
    for (d_idx, item) in detects_raw.iter().enumerate() {
        let Some(d) = item.value.as_str() else {
            return Err(row_err(
                4,
                HarnessReason::RiskFieldInvalid,
                format!("detects[{d_idx}] must be a string"),
            ));
        };
        if d.trim().is_empty() {
            return Err(row_err(
                4,
                HarnessReason::RiskFieldInvalid,
                format!("detects[{d_idx}] must be non-empty"),
            ));
        }
        if d != "review-listing"
            && let Some(gates) = known_gates
            && !gates.contains(d)
        {
            return Err(row_err(
                4,
                HarnessReason::RiskDanglingRef,
                format!("detects identifier `{d}` does not exist in `registries/gates.toml`"),
            ));
        }
        detects.push(d.to_owned());
    }

    // Also validate mitigation gate / kill_gate references against `registries/gates.toml` when present.
    if let Some(gates) = known_gates {
        for m in &mitigation {
            match m {
                Mitigation::Mechanism { gate, .. } => {
                    if !gates.contains(gate) {
                        return Err(row_err(
                            4,
                            HarnessReason::RiskDanglingRef,
                            format!(
                                "mitigation mechanism gate `{gate}` does not exist in `registries/gates.toml`"
                            ),
                        ));
                    }
                }
                Mitigation::Fallback { kill_gate, .. } => {
                    if !gates.contains(kill_gate) {
                        return Err(row_err(
                            4,
                            HarnessReason::RiskDanglingRef,
                            format!(
                                "mitigation fallback kill_gate `{kill_gate}` does not exist in `registries/gates.toml`"
                            ),
                        ));
                    }
                }
                Mitigation::OwnerDefault { .. } => {}
            }
        }
    }

    // Rule 4: `beads` keys must exist in the tracker export and must not be superseded.
    let mut beads = Vec::with_capacity(beads_raw.len());
    for (b_idx, item) in beads_raw.iter().enumerate() {
        let Some(b) = item.value.as_str() else {
            return Err(row_err(
                4,
                HarnessReason::RiskFieldInvalid,
                format!("beads[{b_idx}] must be a string"),
            ));
        };
        if b.trim().is_empty() {
            return Err(row_err(
                4,
                HarnessReason::RiskFieldInvalid,
                format!("beads[{b_idx}] must be non-empty"),
            ));
        }
        if let Some(index) = tracker_beads {
            if index.superseded.contains(b) {
                return Err(row_err(
                    4,
                    HarnessReason::RiskDanglingRef,
                    format!("bead key `{b}` is superseded in the tracker export"),
                ));
            }
            if !index.live.contains(b) {
                return Err(row_err(
                    4,
                    HarnessReason::RiskDanglingRef,
                    format!("bead key `{b}` does not exist in the tracker export"),
                ));
            }
        }
        beads.push(b.to_owned());
    }

    // Rule 5: `first_readable` and required `planted` record.
    let first_readable = Milestone::parse(&first_readable_raw).ok_or_else(|| {
        row_err(
            5,
            HarnessReason::RiskFieldInvalid,
            format!("invalid first_readable milestone `{first_readable_raw}` (expected M0..M8)"),
        )
    })?;

    let Some(planted_tbl) = planted_opt else {
        return Err(row_err(
            5,
            HarnessReason::RiskWithoutPlant,
            format!("risk `{id}` is missing required `planted` record"),
        ));
    };
    let mut pf = Fields::new(planted_tbl, "planted");
    let slug = pf
        .require_str("slug")
        .map_err(|e| row_err(5, HarnessReason::RiskFieldInvalid, e.to_string()))?;
    let p_text = pf
        .require_str("text")
        .map_err(|e| row_err(5, HarnessReason::RiskFieldInvalid, e.to_string()))?;
    let due_raw = pf
        .require_str("due")
        .map_err(|e| row_err(5, HarnessReason::RiskFieldInvalid, e.to_string()))?;
    let p_state_raw = pf
        .require_str("state")
        .map_err(|e| row_err(5, HarnessReason::RiskFieldInvalid, e.to_string()))?;
    let control = pf
        .opt_str("control")
        .map_err(|e| row_err(5, HarnessReason::RiskFieldInvalid, e.to_string()))?
        .filter(|s| !s.trim().is_empty());
    pf.finish()
        .map_err(|e| row_err(5, HarnessReason::RiskFieldInvalid, e.to_string()))?;

    if slug.trim().is_empty() {
        return Err(row_err(
            5,
            HarnessReason::RiskFieldInvalid,
            "planted.slug must be non-empty".to_owned(),
        ));
    }
    if p_text.trim().is_empty() {
        return Err(row_err(
            5,
            HarnessReason::RiskFieldInvalid,
            "planted.text must be non-empty".to_owned(),
        ));
    }
    let due = Milestone::parse(&due_raw).ok_or_else(|| {
        row_err(
            5,
            HarnessReason::RiskFieldInvalid,
            format!("invalid planted.due milestone `{due_raw}` (expected M0..M8)"),
        )
    })?;
    if due < first_readable {
        return Err(row_err(
            5,
            HarnessReason::RiskFieldInvalid,
            format!(
                "planted.due (`{}`) is earlier than first_readable (`{}`)",
                due.as_str(),
                first_readable.as_str()
            ),
        ));
    }
    let p_state = PlantState::parse(&p_state_raw).ok_or_else(|| {
        row_err(
            5,
            HarnessReason::RiskFieldInvalid,
            format!("invalid planted.state `{p_state_raw}` (expected declared | runnable)"),
        )
    })?;
    match p_state {
        PlantState::Runnable => {
            let Some(ref ctrl) = control else {
                return Err(row_err(
                    5,
                    HarnessReason::RiskFieldInvalid,
                    format!("runnable plant `{slug}` must name a registered `NC-nnnn` control"),
                ));
            };
            if !is_valid_nc_id(ctrl) {
                return Err(row_err(
                    5,
                    HarnessReason::RiskFieldInvalid,
                    format!("planted.control `{ctrl}` must have form `NC-nnnn`"),
                ));
            }
            if let Some(controls) = known_controls
                && !controls.contains(ctrl)
            {
                return Err(row_err(
                    5,
                    HarnessReason::RiskDanglingRef,
                    format!(
                        "runnable plant control `{ctrl}` is not registered in `{CONTROLS_PATH}`"
                    ),
                ));
            }
        }
        PlantState::Declared => {
            if let Some(ref ctrl) = control
                && !is_valid_nc_id(ctrl)
            {
                return Err(row_err(
                    5,
                    HarnessReason::RiskFieldInvalid,
                    format!("planted.control `{ctrl}` must have form `NC-nnnn`"),
                ));
            }
            if let Some(m) = current_milestone
                && m >= due
            {
                return Err(row_err(
                    5,
                    HarnessReason::PlantDeclaredPastDue,
                    format!(
                        "plant `{slug}` is still `declared` at exit `{}` (due `{}`)",
                        m.as_str(),
                        due.as_str()
                    ),
                ));
            }
        }
    }

    Ok(RiskRow {
        id,
        number,
        title,
        severity,
        owner,
        signal,
        detector,
        mitigation,
        upstream,
        detects,
        beads,
        planted: PlantedInstance {
            slug,
            text: p_text,
            due,
            state: p_state,
            control,
        },
        first_readable,
        status,
        retired_by,
        theme,
    })
}

/// Growth & retirement check against a previous snapshot of `registries/risks.toml`.
///
/// - Every previously existing row (open or retired) must remain in the register (never deleted or renumbered).
/// - A previously retired row must remain retired and cannot have its number reused for a new risk.
/// - Every newly added row must take the next free sequential number (`prev_max + 1`, `prev_max + 2`, …).
pub fn validate_growth_and_retirement(
    prev: &RiskRegister,
    next: &RiskRegister,
    file: &str,
) -> Result<(), RiskLoadError> {
    for old in &prev.rows {
        let Some(cur) = next.get(&old.id) else {
            return Err(RiskLoadError::new(
                file,
                Some(old.id.clone()),
                1,
                HarnessReason::RiskSeriesBroken,
                format!(
                    "existing risk `{}` was removed or renumbered; retired and existing rows must stay in the register",
                    old.id
                ),
            ));
        };
        if old.status == RiskStatus::Retired && cur.status != RiskStatus::Retired {
            return Err(RiskLoadError::new(
                file,
                Some(old.id.clone()),
                1,
                HarnessReason::RiskSeriesBroken,
                format!("retired risk `{}` was reopened or reused", old.id),
            ));
        }
        if old.status == RiskStatus::Retired && cur.title != old.title {
            return Err(RiskLoadError::new(
                file,
                Some(old.id.clone()),
                1,
                HarnessReason::RiskSeriesBroken,
                format!(
                    "retired risk `{}` was overwritten with a different risk",
                    old.id
                ),
            ));
        }
    }

    let prev_max = prev.max_number();
    let mut new_nums: Vec<u32> = next
        .rows
        .iter()
        .filter(|r| prev.get(&r.id).is_none())
        .map(|r| r.number)
        .collect();
    new_nums.sort_unstable();
    for (expected, num) in (prev_max + 1..).zip(new_nums) {
        if num != expected {
            return Err(RiskLoadError::new(
                file,
                Some(format_risk_id(num)),
                1,
                HarnessReason::RiskSeriesBroken,
                format!(
                    "new risk `{}` does not take the next free number `{}`",
                    format_risk_id(num),
                    format_risk_id(expected)
                ),
            ));
        }
    }

    Ok(())
}

// ============================================================================
// Completeness check (Rule 1 `--complete`) and Cross-register check (Rule 4 `--cross`)
// ============================================================================

/// Summary returned by [`check_complete`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletenessReport {
    pub row_count: usize,
    pub open_count: usize,
    pub retired_count: usize,
    pub max_number: u32,
    pub severity_tally: SeverityTally,
}

/// Rule 1 completeness check (`risks check --complete`): verifies `RISK-01`..`RISK-<max>`
/// forms a contiguous series with no gap.
pub fn check_complete(reg: &RiskRegister, file: &str) -> Result<CompletenessReport, RiskLoadError> {
    if reg.rows.is_empty() {
        return Err(RiskLoadError::new(
            file,
            None,
            1,
            HarnessReason::RiskSeriesBroken,
            "risk register is empty; completeness check requires a contiguous RISK-01..RISK-nn series",
        ));
    }
    let present: BTreeSet<u32> = reg.rows.iter().map(|r| r.number).collect();
    let max_num = reg.max_number();
    let mut missing = Vec::new();
    for n in 1..=max_num {
        if !present.contains(&n) {
            missing.push(format_risk_id(n));
        }
    }
    if !missing.is_empty() {
        let first = missing[0].clone();
        return Err(RiskLoadError::new(
            file,
            Some(first.clone()),
            1,
            HarnessReason::RiskSeriesBroken,
            format!(
                "risk identifier series has {} gap(s) in RISK-01..{}: missing {}",
                missing.len(),
                format_risk_id(max_num),
                missing.join(", ")
            ),
        ));
    }
    let retired_count = reg
        .rows
        .iter()
        .filter(|r| r.status == RiskStatus::Retired)
        .count();
    Ok(CompletenessReport {
        row_count: reg.rows.len(),
        open_count: reg.rows.len() - retired_count,
        retired_count,
        max_number: max_num,
        severity_tally: tally_register(reg),
    })
}

/// Summary returned by [`check_cross`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrossCheckReport {
    pub rows_checked: usize,
    pub open_refs_checked: usize,
}

/// Rule 4 cross-register check (`risks check --cross`): reads `registries/open.toml`
/// through `N41-03`'s loader and verifies every `open` reference resolves to an existing
/// open-question row or alias.
pub fn check_cross(
    root: &Path,
    reg: &RiskRegister,
    file: &str,
) -> Result<CrossCheckReport, RiskLoadError> {
    let open_opts = open::LoadOptions {
        verify_records: false,
        verify_decision_beads: false,
        verify_lock: false,
        current_milestone: None,
        previous: None,
    };
    let open_reg = open::load_register_with_options(root, &open_opts).map_err(|e| {
        RiskLoadError::new(
            file,
            None,
            4,
            HarnessReason::RiskDanglingRef,
            format!(
                "failed to load `{}` for cross-register check: {e}",
                open::OPEN_PATH
            ),
        )
    })?;

    let mut open_refs_checked = 0usize;
    for row in &reg.rows {
        for m in &row.mitigation {
            if let Mitigation::OwnerDefault { open: open_id, .. } = m {
                open_refs_checked += 1;
                if open_reg.resolve(open_id).is_none() {
                    return Err(RiskLoadError::new(
                        file,
                        Some(row.id.clone()),
                        4,
                        HarnessReason::RiskDanglingRef,
                        format!(
                            "owner-default open question `{open_id}` does not exist in `{}`",
                            open::OPEN_PATH
                        ),
                    ));
                }
            }
        }
        if row.detector.reference.starts_with("OPEN-") {
            open_refs_checked += 1;
            if open_reg.resolve(&row.detector.reference).is_none() {
                return Err(RiskLoadError::new(
                    file,
                    Some(row.id.clone()),
                    4,
                    HarnessReason::RiskDanglingRef,
                    format!(
                        "detector open question `{}` does not exist in `{}`",
                        row.detector.reference,
                        open::OPEN_PATH
                    ),
                ));
            }
        }
    }

    Ok(CrossCheckReport {
        rows_checked: reg.rows.len(),
        open_refs_checked,
    })
}

// ============================================================================
// External registry helpers (gates, tracker beads, controls, ADRs)
// ============================================================================

fn load_known_gate_ids(root: &Path) -> Option<BTreeSet<String>> {
    let path = root.join("registries/gates.toml");
    if !path.is_file() {
        return None;
    }
    let bytes = fs::read(&path).ok()?;
    let tbl = toml::parse(&bytes).ok()?;
    let mut ids = BTreeSet::new();
    for key in ["gate", "kill"] {
        if let Some(arr) = tbl.get(key).and_then(Value::as_array) {
            for v in arr {
                if let Some(gt) = v.value.as_table()
                    && let Some(id) = gt.get("id").and_then(Value::as_str)
                {
                    ids.insert(id.to_owned());
                }
            }
        }
    }
    Some(ids)
}

#[derive(Debug, Default)]
struct TrackerBeadIndex {
    live: BTreeSet<String>,
    superseded: BTreeSet<String>,
}

fn load_tracker_bead_index(root: &Path) -> Option<TrackerBeadIndex> {
    let mut index = TrackerBeadIndex::default();
    let mut found_any = false;

    let issues_jsonl = root.join(".beads/issues.jsonl");
    if issues_jsonl.is_file()
        && let Ok(text) = fs::read_to_string(&issues_jsonl)
    {
        found_any = true;
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let id = extract_json_str_field(trimmed, "\"id\":\"");
            let title = extract_json_str_field(trimmed, "\"title\":\"");
            let status = extract_json_str_field(trimmed, "\"status\":\"");
            let superseded_by = extract_json_str_field(trimmed, "\"superseded_by\":\"");
            let is_superseded = status.as_deref() == Some("superseded")
                || superseded_by.as_deref().is_some_and(|s| !s.is_empty())
                || trimmed.contains("\"superseded\"");
            let key = title.as_deref().and_then(|t| {
                let rest = t.strip_prefix('[')?;
                let (k, _) = rest.split_once(']')?;
                (!k.is_empty()).then(|| k.to_owned())
            });
            for k in [id, key].into_iter().flatten() {
                if is_superseded {
                    index.superseded.insert(k);
                } else {
                    index.live.insert(k);
                }
            }
        }
    }

    let fixture_beads = root.join("registries/tracker_beads.txt");
    if fixture_beads.is_file()
        && let Ok(text) = fs::read_to_string(&fixture_beads)
    {
        found_any = true;
        for line in text.lines() {
            let t = line.trim();
            if t.is_empty() || t.starts_with('#') {
                continue;
            }
            if let Some(sup) = t.strip_prefix('!') {
                let k = sup.trim();
                if !k.is_empty() {
                    index.superseded.insert(k.to_owned());
                }
            } else {
                let mut parts = t.split_whitespace();
                if let Some(k) = parts.next() {
                    if parts.any(|p| p.eq_ignore_ascii_case("superseded")) {
                        index.superseded.insert(k.to_owned());
                    } else {
                        index.live.insert(k.to_owned());
                    }
                }
            }
        }
    }

    let superseded_file = root.join("registries/superseded_beads.txt");
    if superseded_file.is_file()
        && let Ok(text) = fs::read_to_string(&superseded_file)
    {
        found_any = true;
        for line in text.lines() {
            let t = line.trim();
            if !t.is_empty() && !t.starts_with('#') {
                index.superseded.insert(t.to_owned());
            }
        }
    }

    found_any.then_some(index)
}

fn load_known_control_ids(root: &Path) -> Option<BTreeSet<String>> {
    let path = root.join(CONTROLS_PATH);
    if !path.is_file() {
        return None;
    }
    let bytes = fs::read(&path).ok()?;
    let tbl = toml::parse(&bytes).ok()?;
    let mut ids = BTreeSet::new();
    if let Some(arr) = tbl.get("control").and_then(Value::as_array) {
        for v in arr {
            if let Some(ct) = v.value.as_table()
                && let Some(id) = ct.get("id").and_then(Value::as_str)
            {
                ids.insert(id.to_owned());
            }
        }
    }
    Some(ids)
}

fn extract_json_str_field(line: &str, needle: &str) -> Option<String> {
    let start = line.find(needle)? + needle.len();
    let rest = &line[start..];
    let mut out = String::new();
    let mut esc = false;
    for ch in rest.chars() {
        if esc {
            out.push(ch);
            esc = false;
        } else if ch == '\\' {
            esc = true;
        } else if ch == '"' {
            return Some(out);
        } else {
            out.push(ch);
        }
    }
    None
}

fn adr_file_exists(root: &Path, adr_ref: &str) -> bool {
    let trimmed = adr_ref.trim();
    if trimmed.is_empty() {
        return false;
    }
    if root.join(trimmed).is_file() {
        return true;
    }
    let with_md = if trimmed.ends_with(".md") {
        trimmed.to_owned()
    } else {
        format!("{trimmed}.md")
    };
    if root.join("docs/adr").join(&with_md).is_file() {
        return true;
    }
    if root.join("docs/adr/decisions").join(&with_md).is_file() {
        return true;
    }
    adr_exists(root, trimmed)
}

fn kill_gate_has_decision_record(root: &Path, kill_gate: &str, adr_ref: &str) -> bool {
    if !adr_file_exists(root, adr_ref) {
        return false;
    }
    let gates_path = root.join("registries/gates.toml");
    if let Ok(bytes) = fs::read(&gates_path)
        && let Ok(tbl) = toml::parse(&bytes)
    {
        for key in ["gate", "kill"] {
            if let Some(arr) = tbl.get(key).and_then(Value::as_array) {
                for v in arr {
                    if let Some(gt) = v.value.as_table()
                        && gt.get("id").and_then(Value::as_str) == Some(kill_gate)
                    {
                        let has_decisions = gt
                            .get("decisions")
                            .and_then(Value::as_array)
                            .is_some_and(|d| !d.is_empty());
                        let status_killed = gt
                            .get("status")
                            .and_then(Value::as_str)
                            .is_some_and(|s| s == "killed" || s == "decided");
                        let has_decision_adr = gt
                            .get("decision_adr")
                            .and_then(Value::as_str)
                            .is_some_and(|s| !s.trim().is_empty());
                        if has_decisions || status_killed || has_decision_adr {
                            return true;
                        }
                    }
                }
            }
        }
    }
    false
}

// ============================================================================
// Review step (`frob.riskreview/1`, attached check `risk-review`)
// ============================================================================

/// Fired reading for a selected open row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FiredReading {
    Yes,
    No,
    Missing,
}

impl FiredReading {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Yes => "yes",
            Self::No => "no",
            Self::Missing => "missing",
        }
    }
}

/// One of the three valid escalation outcomes for a `fired = yes` signal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FiredOutcome {
    /// A kill gate was decided with its decision record and ADR.
    KillGateDecided { kill_gate: String, adr: String },
    /// An ADR changes a mechanism or scope.
    Adr { adr: String },
    /// A written reason explaining why neither applies, naming concrete evidence.
    Reason { text: String, evidence: String },
}

impl FiredOutcome {
    #[must_use]
    pub const fn kind_str(&self) -> &'static str {
        match self {
            Self::KillGateDecided { .. } => "kill-gate-decided",
            Self::Adr { .. } => "adr",
            Self::Reason { .. } => "reason",
        }
    }

    #[must_use]
    pub fn summary(&self) -> String {
        match self {
            Self::KillGateDecided { kill_gate, adr } => {
                format!("kill-gate-decided: `{kill_gate}` (`{adr}`)")
            }
            Self::Adr { adr } => format!("adr: `{adr}`"),
            Self::Reason { text, evidence } => {
                if evidence.trim().is_empty() {
                    format!("reason: {text}")
                } else {
                    format!("reason: {text} (evidence: `{evidence}`)")
                }
            }
        }
    }
}

/// Reviewer-provided reading for one risk row (from `risk-readings.toml` or tests).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManualReading {
    /// `"yes" | "no" | "not-readable"`.
    pub fired: String,
    pub observed: String,
    pub artifact: String,
    pub outcome: Option<FiredOutcome>,
}

/// Inputs to [`review_exit`].
#[derive(Debug, Clone, Default)]
pub struct ReviewInput {
    pub commit: String,
    pub reviewer_session: String,
    pub milestone_implementers: Vec<String>,
    pub readings: BTreeMap<String, ManualReading>,
}

impl ReviewInput {
    /// Parse an optional `risk-readings.toml` file (schema `frob.riskreadings/1`).
    pub fn load_toml_file(path: &Path) -> Result<Self, RiskLoadError> {
        let bytes = fs::read(path).map_err(|e| {
            RiskLoadError::new(
                path.display().to_string(),
                None,
                1,
                HarnessReason::RiskFieldInvalid,
                format!("failed to read readings file: {e}"),
            )
        })?;
        let tbl = toml::parse(&bytes).map_err(|e| {
            RiskLoadError::new(
                path.display().to_string(),
                None,
                1,
                HarnessReason::RiskFieldInvalid,
                e.to_string(),
            )
        })?;
        let mut top = Fields::new(tbl, "risk_readings");
        let schema = top.require_str("schema").map_err(|e| {
            RiskLoadError::new(
                path.display().to_string(),
                None,
                1,
                HarnessReason::RiskFieldInvalid,
                e.to_string(),
            )
        })?;
        if schema != RISK_READINGS_SCHEMA {
            return Err(top.fail(RiskLoadError::new(
                path.display().to_string(),
                None,
                1,
                HarnessReason::RiskFieldInvalid,
                format!("expected schema `{RISK_READINGS_SCHEMA}`, got `{schema}`"),
            )));
        }
        let commit = top
            .opt_str("commit")
            .map_err(|e| {
                RiskLoadError::new(
                    path.display().to_string(),
                    None,
                    1,
                    HarnessReason::RiskFieldInvalid,
                    e.to_string(),
                )
            })?
            .unwrap_or_default();
        let reviewer_session = top
            .opt_str("reviewer_session")
            .map_err(|e| {
                RiskLoadError::new(
                    path.display().to_string(),
                    None,
                    1,
                    HarnessReason::RiskFieldInvalid,
                    e.to_string(),
                )
            })?
            .unwrap_or_default();
        let impls_raw = top
            .opt_array("implementers")
            .map_err(|e| {
                RiskLoadError::new(
                    path.display().to_string(),
                    None,
                    1,
                    HarnessReason::RiskFieldInvalid,
                    e.to_string(),
                )
            })?
            .unwrap_or_default();
        let mut milestone_implementers = Vec::new();
        for v in impls_raw {
            if let Some(s) = v.value.as_str() {
                milestone_implementers.push(s.to_owned());
            }
        }
        let rows_raw = top
            .opt_array("reading")
            .map_err(|e| {
                RiskLoadError::new(
                    path.display().to_string(),
                    None,
                    1,
                    HarnessReason::RiskFieldInvalid,
                    e.to_string(),
                )
            })?
            .unwrap_or_default();
        top.finish().map_err(|e| {
            RiskLoadError::new(
                path.display().to_string(),
                None,
                1,
                HarnessReason::RiskFieldInvalid,
                e.to_string(),
            )
        })?;

        let mut readings = BTreeMap::new();
        for v in rows_raw {
            let Value::Table(rtbl) = v.value else {
                continue;
            };
            let mut rf = Fields::new(rtbl, "reading");
            let id = rf.require_str("id").map_err(|e| {
                RiskLoadError::new(
                    path.display().to_string(),
                    None,
                    1,
                    HarnessReason::RiskFieldInvalid,
                    e.to_string(),
                )
            })?;
            let fired = rf.require_str("fired").map_err(|e| {
                RiskLoadError::new(
                    path.display().to_string(),
                    Some(id.clone()),
                    1,
                    HarnessReason::RiskFieldInvalid,
                    e.to_string(),
                )
            })?;
            let observed = rf
                .opt_str("observed")
                .map_err(|e| {
                    RiskLoadError::new(
                        path.display().to_string(),
                        Some(id.clone()),
                        1,
                        HarnessReason::RiskFieldInvalid,
                        e.to_string(),
                    )
                })?
                .unwrap_or_default();
            let artifact = rf
                .opt_str("artifact")
                .map_err(|e| {
                    RiskLoadError::new(
                        path.display().to_string(),
                        Some(id.clone()),
                        1,
                        HarnessReason::RiskFieldInvalid,
                        e.to_string(),
                    )
                })?
                .unwrap_or_default();
            let outcome_tbl = rf.opt_table("outcome").map_err(|e| {
                RiskLoadError::new(
                    path.display().to_string(),
                    Some(id.clone()),
                    1,
                    HarnessReason::RiskFieldInvalid,
                    e.to_string(),
                )
            })?;
            rf.finish().map_err(|e| {
                RiskLoadError::new(
                    path.display().to_string(),
                    Some(id.clone()),
                    1,
                    HarnessReason::RiskFieldInvalid,
                    e.to_string(),
                )
            })?;

            let outcome = if let Some(ot) = outcome_tbl {
                let mut of = Fields::new(ot, "outcome");
                let kind = of.require_str("kind").map_err(|e| {
                    RiskLoadError::new(
                        path.display().to_string(),
                        Some(id.clone()),
                        1,
                        HarnessReason::RiskFiredNoOutcome,
                        e.to_string(),
                    )
                })?;
                let parsed = match kind.as_str() {
                    "kill-gate-decided" => {
                        let kill_gate = of
                            .opt_str("kill_gate")
                            .map_err(|e| {
                                RiskLoadError::new(
                                    path.display().to_string(),
                                    Some(id.clone()),
                                    1,
                                    HarnessReason::RiskFiredNoOutcome,
                                    e.to_string(),
                                )
                            })?
                            .unwrap_or_default();
                        let adr = of
                            .opt_str("adr")
                            .map_err(|e| {
                                RiskLoadError::new(
                                    path.display().to_string(),
                                    Some(id.clone()),
                                    1,
                                    HarnessReason::RiskFiredNoOutcome,
                                    e.to_string(),
                                )
                            })?
                            .unwrap_or_default();
                        of.finish().map_err(|e| {
                            RiskLoadError::new(
                                path.display().to_string(),
                                Some(id.clone()),
                                1,
                                HarnessReason::RiskFiredNoOutcome,
                                e.to_string(),
                            )
                        })?;
                        FiredOutcome::KillGateDecided { kill_gate, adr }
                    }
                    "adr" => {
                        let adr = of
                            .opt_str("adr")
                            .map_err(|e| {
                                RiskLoadError::new(
                                    path.display().to_string(),
                                    Some(id.clone()),
                                    1,
                                    HarnessReason::RiskFiredNoOutcome,
                                    e.to_string(),
                                )
                            })?
                            .unwrap_or_default();
                        of.finish().map_err(|e| {
                            RiskLoadError::new(
                                path.display().to_string(),
                                Some(id.clone()),
                                1,
                                HarnessReason::RiskFiredNoOutcome,
                                e.to_string(),
                            )
                        })?;
                        FiredOutcome::Adr { adr }
                    }
                    "reason" => {
                        let text = of
                            .opt_str("text")
                            .map_err(|e| {
                                RiskLoadError::new(
                                    path.display().to_string(),
                                    Some(id.clone()),
                                    1,
                                    HarnessReason::RiskFiredNoOutcome,
                                    e.to_string(),
                                )
                            })?
                            .unwrap_or_default();
                        let evidence = of
                            .opt_str("evidence")
                            .map_err(|e| {
                                RiskLoadError::new(
                                    path.display().to_string(),
                                    Some(id.clone()),
                                    1,
                                    HarnessReason::RiskFiredNoOutcome,
                                    e.to_string(),
                                )
                            })?
                            .unwrap_or_default();
                        of.finish().map_err(|e| {
                            RiskLoadError::new(
                                path.display().to_string(),
                                Some(id.clone()),
                                1,
                                HarnessReason::RiskFiredNoOutcome,
                                e.to_string(),
                            )
                        })?;
                        FiredOutcome::Reason { text, evidence }
                    }
                    other => {
                        return Err(of.fail(RiskLoadError::new(
                            path.display().to_string(),
                            Some(id),
                            1,
                            HarnessReason::RiskFiredNoOutcome,
                            format!(
                                "invalid outcome.kind `{other}` (expected kill-gate-decided | adr | reason)"
                            ),
                        )));
                    }
                };
                Some(parsed)
            } else {
                None
            };

            readings.insert(
                id,
                ManualReading {
                    fired,
                    observed,
                    artifact,
                    outcome,
                },
            );
        }

        Ok(Self {
            commit,
            reviewer_session,
            milestone_implementers,
            readings,
        })
    }
}

/// One row's entry in `risk-review.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RiskReviewEntry {
    pub id: String,
    pub title: String,
    pub severity: Severity,
    pub signal: String,
    pub detector_kind: DetectorKind,
    pub detector_ref: String,
    pub fired: FiredReading,
    pub observed: String,
    pub artifact: String,
    pub outcome: Option<FiredOutcome>,
    pub prefilled: bool,
}

/// One row recorded as `not-readable` (separate from `fired = no`, `X41-12`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotReadableEntry {
    pub id: String,
    pub title: String,
    pub first_readable: Milestone,
}

/// One retired row recorded in the review record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetiredEntry {
    pub id: String,
    pub title: String,
    pub retired_by: String,
}

/// One blocking defect of the exit review (either `risk-no-reading` or `risk-fired-no-outcome`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewBlock {
    pub id: String,
    pub reason: HarnessReason,
    pub detail: String,
}

/// Complete exit risk-review record (`frob.riskreview/1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RiskReviewRecord {
    pub schema: String,
    pub milestone: Milestone,
    pub commit: String,
    pub reviewer_session: String,
    pub entries: Vec<RiskReviewEntry>,
    pub not_readable: Vec<NotReadableEntry>,
    pub retired: Vec<RetiredEntry>,
    pub blocks: Vec<ReviewBlock>,
}

impl RiskReviewRecord {
    /// True when any selected row lacked a reading or any fired row lacked a valid outcome.
    #[must_use]
    pub fn is_blocked(&self) -> bool {
        !self.blocks.is_empty()
    }

    /// Count of selected rows that fired.
    #[must_use]
    pub fn fired_count(&self) -> usize {
        self.entries
            .iter()
            .filter(|e| e.fired == FiredReading::Yes)
            .count()
    }

    /// Count of selected rows that did not fire (`fired == No`, distinct from `not_readable`).
    #[must_use]
    pub fn not_fired_count(&self) -> usize {
        self.entries
            .iter()
            .filter(|e| e.fired == FiredReading::No)
            .count()
    }

    /// Count of selected rows missing a reading.
    #[must_use]
    pub fn missing_reading_count(&self) -> usize {
        self.entries
            .iter()
            .filter(|e| e.fired == FiredReading::Missing)
            .count()
    }

    /// Workspace-relative output path `docs/delivery/exits/M<n>/risk-review.json`.
    #[must_use]
    pub fn rel_path(&self) -> String {
        format!(
            "docs/delivery/exits/{}/risk-review.json",
            self.milestone.as_str()
        )
    }

    /// Render the Markdown section copied into `EXIT.md` (fired rows first, each with
    /// signal, observed value, outcome, and artifact link; `not-readable` rows listed separately).
    #[must_use]
    pub fn render_exit_section(&self) -> String {
        let mut s = String::new();
        s.push_str(&format!("## Risk Review ({})\n\n", self.milestone.as_str()));
        s.push_str(&format!(
            "- Commit: `{}`\n- Reviewer session: `{}`\n- Verdict: `{}`\n- Counts: readable={}, fired={}, not_fired={}, missing_reading={}, not_readable={}, retired={}\n\n",
            if self.commit.is_empty() { "unknown" } else { &self.commit },
            if self.reviewer_session.is_empty() { "unspecified" } else { &self.reviewer_session },
            if self.is_blocked() { "blocked (exit review defect)" } else { "clear" },
            self.entries.len(),
            self.fired_count(),
            self.not_fired_count(),
            self.missing_reading_count(),
            self.not_readable.len(),
            self.retired.len(),
        ));

        let fired: Vec<&RiskReviewEntry> = self
            .entries
            .iter()
            .filter(|e| e.fired == FiredReading::Yes)
            .collect();
        let other: Vec<&RiskReviewEntry> = self
            .entries
            .iter()
            .filter(|e| e.fired != FiredReading::Yes)
            .collect();

        s.push_str("### Fired signals\n\n");
        if fired.is_empty() {
            s.push_str("*None.*\n\n");
        } else {
            s.push_str("| Risk | Severity | Signal | Observed | Outcome | Artifact |\n");
            s.push_str("|---|---|---|---|---|---|\n");
            for e in fired {
                let outcome = e
                    .outcome
                    .as_ref()
                    .map_or_else(|| "**MISSING**".to_owned(), FiredOutcome::summary);
                let art = if e.artifact.is_empty() {
                    "—".to_owned()
                } else {
                    format!("`{}`", e.artifact)
                };
                s.push_str(&format!(
                    "| {} | {} | {} | {} | {} | {} |\n",
                    e.id,
                    e.severity.display_title(),
                    escape_md_cell(&e.signal),
                    escape_md_cell(&e.observed),
                    escape_md_cell(&outcome),
                    art,
                ));
            }
            s.push('\n');
        }

        s.push_str("### Readable non-fired and pending rows\n\n");
        if other.is_empty() {
            s.push_str("*None.*\n\n");
        } else {
            s.push_str("| Risk | Severity | Detector | Fired | Observed | Artifact |\n");
            s.push_str("|---|---|---|---|---|---|\n");
            for e in other {
                let art = if e.artifact.is_empty() {
                    "—".to_owned()
                } else {
                    format!("`{}`", e.artifact)
                };
                s.push_str(&format!(
                    "| {} | {} | `{}:{}` | `{}` | {} | {} |\n",
                    e.id,
                    e.severity.display_title(),
                    e.detector_kind.as_str(),
                    escape_md_cell(&e.detector_ref),
                    e.fired.as_str(),
                    escape_md_cell(&e.observed),
                    art,
                ));
            }
            s.push('\n');
        }

        s.push_str("### Not readable at this exit\n\n");
        if self.not_readable.is_empty() {
            s.push_str("*None.*\n\n");
        } else {
            s.push_str("| Risk | First readable | Title |\n");
            s.push_str("|---|---|---|\n");
            for nr in &self.not_readable {
                s.push_str(&format!(
                    "| {} | {} | {} |\n",
                    nr.id,
                    nr.first_readable.as_str(),
                    escape_md_cell(&nr.title),
                ));
            }
            s.push('\n');
        }

        if !self.retired.is_empty() {
            s.push_str("### Retired rows\n\n");
            s.push_str("| Risk | Retired by | Title |\n");
            s.push_str("|---|---|---|\n");
            for ret in &self.retired {
                s.push_str(&format!(
                    "| {} | `{}` | {} |\n",
                    ret.id,
                    escape_md_cell(&ret.retired_by),
                    escape_md_cell(&ret.title),
                ));
            }
            s.push('\n');
        }

        if !self.blocks.is_empty() {
            s.push_str("### Blocking review defects\n\n");
            for b in &self.blocks {
                s.push_str(&format!(
                    "- `{}` (`{}`): {}\n",
                    b.id,
                    b.reason.as_str(),
                    b.detail
                ));
            }
            s.push('\n');
        }

        s
    }
}

impl Canonical for FiredOutcome {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| match self {
            Self::KillGateDecided { kill_gate, adr } => {
                o.str("adr", adr)?;
                o.str("kill_gate", kill_gate)?;
                o.str("kind", "kill-gate-decided")?;
                Ok(())
            }
            Self::Adr { adr } => {
                o.str("adr", adr)?;
                o.str("kind", "adr")?;
                Ok(())
            }
            Self::Reason { text, evidence } => {
                o.str("evidence", evidence)?;
                o.str("kind", "reason")?;
                o.str("text", text)?;
                Ok(())
            }
        })
    }
}

impl Canonical for RiskReviewEntry {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("artifact", &self.artifact)?;
            o.str("detector_kind", self.detector_kind.as_str())?;
            o.str("detector_ref", &self.detector_ref)?;
            o.str("fired", self.fired.as_str())?;
            o.str("id", &self.id)?;
            o.str("observed", &self.observed)?;
            match &self.outcome {
                Some(oc) => o.member_term("outcome", oc)?,
                None => o.null("outcome")?,
            }
            o.bool("prefilled", self.prefilled)?;
            o.str("severity", self.severity.as_str())?;
            o.str("signal", &self.signal)?;
            o.str("title", &self.title)?;
            Ok(())
        })
    }
}

impl Canonical for NotReadableEntry {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("first_readable", self.first_readable.as_str())?;
            o.str("id", &self.id)?;
            o.str("reading", "not-readable")?;
            o.str("title", &self.title)?;
            Ok(())
        })
    }
}

impl Canonical for RetiredEntry {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("id", &self.id)?;
            o.str("retired_by", &self.retired_by)?;
            o.str("title", &self.title)?;
            Ok(())
        })
    }
}

impl Canonical for ReviewBlock {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("detail", &self.detail)?;
            o.str("id", &self.id)?;
            o.str("reason", self.reason.as_str())?;
            Ok(())
        })
    }
}

impl Canonical for RiskReviewRecord {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.bool("blocked", self.is_blocked())?;
            o.array("blocks", |a| {
                for b in &self.blocks {
                    a.push_term(b)?;
                }
                Ok(())
            })?;
            o.str("commit", &self.commit)?;
            o.object("counts", |c| {
                c.int53("fired", self.fired_count() as i64)?;
                c.int53("missing_reading", self.missing_reading_count() as i64)?;
                c.int53("not_fired", self.not_fired_count() as i64)?;
                c.int53("not_readable", self.not_readable.len() as i64)?;
                c.int53("readable", self.entries.len() as i64)?;
                c.int53("retired", self.retired.len() as i64)?;
                Ok(())
            })?;
            o.array("entries", |a| {
                for e in &self.entries {
                    a.push_term(e)?;
                }
                Ok(())
            })?;
            o.str("milestone", self.milestone.as_str())?;
            o.array("not_readable", |a| {
                for nr in &self.not_readable {
                    a.push_term(nr)?;
                }
                Ok(())
            })?;
            o.array("retired", |a| {
                for ret in &self.retired {
                    a.push_term(ret)?;
                }
                Ok(())
            })?;
            o.str("reviewer_session", &self.reviewer_session)?;
            o.str("schema", &self.schema)?;
            Ok(())
        })
    }
}

/// Evaluate the risk review step for milestone `milestone` under `root`.
///
/// Refuses (`Err`) when:
/// - `reviewer_session` appears in `milestone_implementers` (`exit-review-implements`, `X41-14`),
/// - an explicit reading attempts to record a `not-readable` row (`first_readable > milestone`)
///   as `fired = "no"` or `fired = "yes"` (`risk-field-invalid`, `X41-12`).
///
/// Otherwise returns `Ok(RiskReviewRecord)` with `blocks` populated for any selected row
/// lacking a reading (`risk-no-reading`) or any fired row lacking a valid outcome
/// (`risk-fired-no-outcome`).
pub fn review_exit(
    root: &Path,
    reg: &RiskRegister,
    milestone: Milestone,
    input: &ReviewInput,
) -> Result<RiskReviewRecord, RiskLoadError> {
    // Fresh-context reviewer check (X41-14).
    let implementers_csv = input.milestone_implementers.join(",");
    if !input.reviewer_session.trim().is_empty()
        && is_session_implementer(&input.reviewer_session, &implementers_csv)
    {
        return Err(RiskLoadError::new(
            RISKS_PATH,
            None,
            6,
            HarnessReason::ExitReviewImplements,
            format!(
                "reviewer session `{}` appears as an implementer of milestone `{}`",
                input.reviewer_session,
                milestone.as_str()
            ),
        ));
    }

    let sel = select_for_exit(reg, milestone);

    // Guard X41-12: a row with first_readable > milestone MUST NOT be recorded as `no` (or `yes`).
    for nr in &sel.not_readable {
        if let Some(m) = input.readings.get(&nr.id)
            && m.fired != "not-readable"
        {
            return Err(RiskLoadError::new(
                RISKS_PATH,
                Some(nr.id.clone()),
                3,
                HarnessReason::RiskFieldInvalid,
                format!(
                    "row `{}` is first readable at `{}` (after `{}`); recording it as `{}` is forbidden (must be `not-readable`)",
                    nr.id,
                    nr.first_readable.as_str(),
                    milestone.as_str(),
                    m.fired
                ),
            ));
        }
    }

    let mut entries = Vec::with_capacity(sel.readable.len());
    let mut blocks = Vec::new();

    for row in &sel.readable {
        // 1. Pre-fill mechanical detectors where artifacts exist under `root`.
        let prefill = evaluate_mechanical_detector(root, milestone, row);
        let manual = input.readings.get(&row.id);

        let (fired, observed, artifact, outcome, prefilled) = if let Some(m) = manual {
            let f = match m.fired.as_str() {
                "yes" => FiredReading::Yes,
                "no" => FiredReading::No,
                other => {
                    return Err(RiskLoadError::new(
                        RISKS_PATH,
                        Some(row.id.clone()),
                        2,
                        HarnessReason::RiskFieldInvalid,
                        format!(
                            "invalid reading `{other}` for readable row `{}` (expected yes | no)",
                            row.id
                        ),
                    ));
                }
            };
            let obs = if m.observed.is_empty() {
                prefill
                    .as_ref()
                    .map(|p| p.observed.clone())
                    .unwrap_or_default()
            } else {
                m.observed.clone()
            };
            let art = if m.artifact.is_empty() {
                prefill
                    .as_ref()
                    .map(|p| p.artifact.clone())
                    .unwrap_or_default()
            } else {
                m.artifact.clone()
            };
            (f, obs, art, m.outcome.clone(), prefill.is_some())
        } else if let Some(p) = prefill {
            (p.fired, p.observed, p.artifact, None, true)
        } else {
            (
                FiredReading::Missing,
                String::new(),
                String::new(),
                None,
                false,
            )
        };

        // Validate blocks for this selected row.
        match fired {
            FiredReading::Missing => {
                blocks.push(ReviewBlock {
                    id: row.id.clone(),
                    reason: HarnessReason::RiskNoReading,
                    detail: format!(
                        "selected row `{}` (detector `{}:{}`) has no reading at `{}`",
                        row.id,
                        row.detector.kind.as_str(),
                        row.detector.reference,
                        milestone.as_str()
                    ),
                });
            }
            FiredReading::No => {}
            FiredReading::Yes => match &outcome {
                None => {
                    blocks.push(ReviewBlock {
                        id: row.id.clone(),
                        reason: HarnessReason::RiskFiredNoOutcome,
                        detail: format!(
                            "fired row `{}` has no recorded outcome (kill-gate-decided, adr, or reason required)",
                            row.id
                        ),
                    });
                }
                Some(FiredOutcome::KillGateDecided { kill_gate, adr }) => {
                    if kill_gate.trim().is_empty()
                        || !kill_gate_has_decision_record(root, kill_gate, adr)
                    {
                        blocks.push(ReviewBlock {
                            id: row.id.clone(),
                            reason: HarnessReason::RiskFiredNoOutcome,
                            detail: format!(
                                "fired row `{}` outcome kill-gate-decided (`{kill_gate}`, `{adr}`) lacks a recorded kill-gate decision or existing ADR file",
                                row.id
                            ),
                        });
                    }
                }
                Some(FiredOutcome::Adr { adr }) => {
                    if !adr_file_exists(root, adr) {
                        blocks.push(ReviewBlock {
                            id: row.id.clone(),
                            reason: HarnessReason::RiskFiredNoOutcome,
                            detail: format!(
                                "fired row `{}` outcome ADR `{adr}` does not exist under workspace root",
                                row.id
                            ),
                        });
                    }
                }
                Some(FiredOutcome::Reason { text, evidence }) => {
                    if !is_valid_written_reason(text, evidence) {
                        blocks.push(ReviewBlock {
                            id: row.id.clone(),
                            reason: HarnessReason::RiskFiredNoOutcome,
                            detail: format!(
                                "fired row `{}` written reason must be a concrete sentence naming supporting evidence",
                                row.id
                            ),
                        });
                    }
                }
            },
        }

        entries.push(RiskReviewEntry {
            id: row.id.clone(),
            title: row.title.clone(),
            severity: row.severity,
            signal: row.signal.clone(),
            detector_kind: row.detector.kind,
            detector_ref: row.detector.reference.clone(),
            fired,
            observed,
            artifact,
            outcome,
            prefilled,
        });
    }

    let not_readable: Vec<NotReadableEntry> = sel
        .not_readable
        .iter()
        .map(|r| NotReadableEntry {
            id: r.id.clone(),
            title: r.title.clone(),
            first_readable: r.first_readable,
        })
        .collect();

    let retired: Vec<RetiredEntry> = sel
        .retired
        .iter()
        .map(|r| RetiredEntry {
            id: r.id.clone(),
            title: r.title.clone(),
            retired_by: r.retired_by.clone(),
        })
        .collect();

    Ok(RiskReviewRecord {
        schema: RISK_REVIEW_SCHEMA.to_owned(),
        milestone,
        commit: input.commit.clone(),
        reviewer_session: input.reviewer_session.clone(),
        entries,
        not_readable,
        retired,
        blocks,
    })
}

/// Write `docs/delivery/exits/M<n>/risk-review.json` in canonical JSON.
pub fn write_risk_review_json(
    root: &Path,
    rec: &RiskReviewRecord,
) -> Result<PathBuf, RiskLoadError> {
    let rel = rec.rel_path();
    let out_path = root.join(&rel);
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent).map_err(|e| {
            RiskLoadError::new(
                &rel,
                None,
                6,
                HarnessReason::RiskFieldInvalid,
                format!(
                    "failed to create exit directory `{}`: {e}",
                    parent.display()
                ),
            )
        })?;
    }
    let bytes = to_canonical(rec).map_err(|e| {
        RiskLoadError::new(
            &rel,
            None,
            6,
            HarnessReason::RiskFieldInvalid,
            format!("canonical encode error: {e}"),
        )
    })?;
    let payload = format!("{}\n", bytes.as_str());
    fs::write(&out_path, payload.as_bytes()).map_err(|e| {
        RiskLoadError::new(
            &rel,
            None,
            6,
            HarnessReason::RiskFieldInvalid,
            format!("failed to write `{}`: {e}", out_path.display()),
        )
    })?;
    Ok(out_path)
}

fn is_valid_written_reason(text: &str, evidence: &str) -> bool {
    let t = text.trim();
    if t.split_whitespace().count() < 3 {
        return false;
    }
    !evidence.trim().is_empty()
}

struct MechanicalPrefill {
    fired: FiredReading,
    observed: String,
    artifact: String,
}

fn evaluate_mechanical_detector(
    root: &Path,
    milestone: Milestone,
    row: &RiskRow,
) -> Option<MechanicalPrefill> {
    match row.detector.kind {
        DetectorKind::ReviewListing => None,
        DetectorKind::Gate => evaluate_gate_detector(root, &row.detector.reference),
        DetectorKind::Check => {
            evaluate_check_detector(root, milestone, &row.detector.reference, &row.planted.slug)
        }
        DetectorKind::Admission => evaluate_admission_detector(root, &row.detector.reference),
        DetectorKind::LedgerQuery => {
            evaluate_ledger_query_detector(root, milestone, &row.detector.reference)
        }
    }
}

fn evaluate_gate_detector(root: &Path, gate_id: &str) -> Option<MechanicalPrefill> {
    let path = root.join("registries/gates.toml");
    let bytes = fs::read(&path).ok()?;
    let tbl = toml::parse(&bytes).ok()?;
    for key in ["gate", "kill"] {
        let Some(arr) = tbl.get(key).and_then(Value::as_array) else {
            continue;
        };
        for v in arr {
            let Some(gt) = v.value.as_table() else {
                continue;
            };
            if gt.get("id").and_then(Value::as_str) != Some(gate_id) {
                continue;
            }
            if let Some(status) = gt.get("status").and_then(Value::as_str) {
                let fired = match status {
                    "failing" | "failed" | "killed" | "fired" => FiredReading::Yes,
                    "passing" | "passed" | "kept" => FiredReading::No,
                    _ => return None,
                };
                return Some(MechanicalPrefill {
                    fired,
                    observed: format!("gate `{gate_id}` status={status}"),
                    artifact: format!("registries/gates.toml#{gate_id}"),
                });
            }
        }
    }
    None
}

fn evaluate_check_detector(
    root: &Path,
    milestone: Milestone,
    check_ref: &str,
    slug: &str,
) -> Option<MechanicalPrefill> {
    let slug_key = check_ref.replace(' ', "_");
    let candidates = [
        format!(
            "docs/delivery/exits/{}/checks/{slug_key}.json",
            milestone.as_str()
        ),
        format!(
            "docs/delivery/exits/{}/checks/{slug}.json",
            milestone.as_str()
        ),
        format!("receipts/checks/{slug_key}.json"),
    ];
    for rel in candidates {
        let full = root.join(&rel);
        let Ok(bytes) = fs::read(&full) else {
            continue;
        };
        let Ok(doc) = admit(&bytes, &Limits::default()) else {
            continue;
        };
        let val = doc.value();
        let fired = if let Some(b) = val.get("fired").and_then(|v| v.as_bool()) {
            if b {
                FiredReading::Yes
            } else {
                FiredReading::No
            }
        } else if let Some(code) = val.get("exit_code").and_then(|v| v.as_int53().ok()) {
            if code != 0 {
                FiredReading::Yes
            } else {
                FiredReading::No
            }
        } else {
            continue;
        };
        let observed = val
            .get("observed")
            .and_then(|v| v.as_str())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("check `{check_ref}` fired={}", fired.as_str()));
        return Some(MechanicalPrefill {
            fired,
            observed,
            artifact: rel,
        });
    }
    None
}

fn evaluate_admission_detector(root: &Path, adm_ref: &str) -> Option<MechanicalPrefill> {
    let dir = root.join("receipts/admissions");
    if !dir.is_dir() {
        return None;
    }
    let mut stack = vec![dir];
    let mut files = Vec::new();
    while let Some(d) = stack.pop() {
        if let Ok(rd) = fs::read_dir(&d) {
            let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
            entries.sort();
            for p in entries {
                if p.is_dir() {
                    stack.push(p);
                } else if p.extension().and_then(|s| s.to_str()) == Some("json") {
                    files.push(p);
                }
            }
        }
    }
    files.sort();
    for f in files {
        let Ok(bytes) = fs::read(&f) else { continue };
        let Ok(doc) = admit(&bytes, &Limits::default()) else {
            continue;
        };
        let val = doc.value();
        let matches_id = val.get("gate").and_then(|v| v.as_str()) == Some(adm_ref)
            || val.get("id").and_then(|v| v.as_str()) == Some(adm_ref);
        if !matches_id {
            continue;
        }
        let status = val
            .get("status")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        let fired = match status {
            "fail" | "failed" | "refused" | "stale" => FiredReading::Yes,
            "pass" | "passed" | "admitted" => FiredReading::No,
            _ => continue,
        };
        let rel = f
            .strip_prefix(root)
            .unwrap_or(&f)
            .to_string_lossy()
            .replace('\\', "/");
        return Some(MechanicalPrefill {
            fired,
            observed: format!("admission `{adm_ref}` status={status}"),
            artifact: rel,
        });
    }
    None
}

fn evaluate_ledger_query_detector(
    root: &Path,
    milestone: Milestone,
    query_ref: &str,
) -> Option<MechanicalPrefill> {
    let rel = format!(
        "docs/delivery/exits/{}/ledger-queries.json",
        milestone.as_str()
    );
    let bytes = fs::read(root.join(&rel)).ok()?;
    let doc = admit(&bytes, &Limits::default()).ok()?;
    let entry = doc.value().get(query_ref)?;
    let fired_bool = entry.get("fired").and_then(|v| v.as_bool())?;
    let observed = entry
        .get("observed")
        .and_then(|v| v.as_str())
        .unwrap_or("ledger-query")
        .to_owned();
    Some(MechanicalPrefill {
        fired: if fired_bool {
            FiredReading::Yes
        } else {
            FiredReading::No
        },
        observed,
        artifact: format!("{rel}#{query_ref}"),
    })
}

// ============================================================================
// Deterministic Markdown printout (`docs/delivery/risks.md`)
// ============================================================================

/// Render `docs/delivery/risks.md` deterministically from `reg` (one table per theme;
/// retired rows remain in the file and in the printout with `retired_by`).
#[must_use]
pub fn render_risks_markdown(reg: &RiskRegister) -> String {
    let mut out = String::new();
    out.push_str("<!-- @generated from registries/risks.toml (frob.risk/1) by frob-conformance::exit::risks; do not edit by hand. -->\n\n");
    out.push_str("# FrankenRobotics Risk Register\n\n");
    out.push_str(
        "Generated from `registries/risks.toml` (`frob.risk/1`); do not edit by hand.\n\n",
    );

    let tally = tally_register(reg);
    let retired_count = reg
        .rows
        .iter()
        .filter(|r| r.status == RiskStatus::Retired)
        .count();
    let open_count = reg.rows.len() - retired_count;

    out.push_str("## Summary\n\n");
    out.push_str(&format!(
        "- Rows: {} (open={}, retired={})\n- Severity: High={}, Medium={}, Low={}\n\n",
        reg.rows.len(),
        open_count,
        retired_count,
        tally.high,
        tally.medium,
        tally.low,
    ));

    if reg.rows.is_empty() {
        out.push_str("*No risk rows registered yet (`N41-RISK1` through `N41-RISK4` populate the 59 rows).*\n");
        return out;
    }

    // Group by theme in canonical order, with any custom theme sorted alphabetically after.
    let mut by_theme: BTreeMap<(usize, String), Vec<&RiskRow>> = BTreeMap::new();
    for row in &reg.rows {
        let theme = row.effective_theme();
        let rank = PART_THEMES
            .iter()
            .position(|&t| t == theme)
            .unwrap_or(PART_THEMES.len());
        by_theme
            .entry((rank, theme.to_owned()))
            .or_default()
            .push(row);
    }

    for ((_, theme), mut rows) in by_theme {
        rows.sort_by_key(|r| r.number);
        out.push_str(&format!("## {theme}\n\n"));
        out.push_str(
            "| ID | Severity | Status | First readable | Owner | Risk | Detector | Detects | Plant | Retired by |\n",
        );
        out.push_str("|---|---|---|---|---|---|---|---|---|---|\n");
        for r in rows {
            let retired_cell = if r.retired_by.is_empty() {
                "—".to_owned()
            } else {
                format!("`{}`", escape_md_cell(&r.retired_by))
            };
            let plant_cell = match &r.planted.control {
                Some(ctrl) => format!(
                    "`{}` ({}, {}, `{}`)",
                    escape_md_cell(&r.planted.slug),
                    r.planted.due.as_str(),
                    r.planted.state.as_str(),
                    ctrl
                ),
                None => format!(
                    "`{}` ({}, {})",
                    escape_md_cell(&r.planted.slug),
                    r.planted.due.as_str(),
                    r.planted.state.as_str(),
                ),
            };
            let detects_cell = r
                .detects
                .iter()
                .map(|d| format!("`{}`", escape_md_cell(d)))
                .collect::<Vec<_>>()
                .join(", ");
            out.push_str(&format!(
                "| {} | {} | {} | {} | {} | {} | `{}:{}` | {} | {} | {} |\n",
                r.id,
                r.severity.display_title(),
                r.status.as_str(),
                r.first_readable.as_str(),
                escape_md_cell(&r.owner),
                escape_md_cell(&r.title),
                r.detector.kind.as_str(),
                escape_md_cell(&r.detector.reference),
                detects_cell,
                plant_cell,
                retired_cell,
            ));
        }
        out.push('\n');
    }

    out
}

/// Verify that `docs/delivery/risks.md` under `root` is byte-identical to
/// [`render_risks_markdown`].
pub fn check_printout_matches(root: &Path, opts: &LoadOptions) -> Result<(), RiskLoadError> {
    let reg = load_register_with_options(root, opts)?;
    let expected = render_risks_markdown(&reg);
    let path = root.join(RISKS_PRINTOUT_PATH);
    let actual = fs::read_to_string(&path).map_err(|e| {
        RiskLoadError::new(
            RISKS_PRINTOUT_PATH,
            None,
            1,
            HarnessReason::RiskFieldInvalid,
            format!("failed to read `{}`: {e}", path.display()),
        )
    })?;
    if actual != expected {
        return Err(RiskLoadError::new(
            RISKS_PRINTOUT_PATH,
            None,
            1,
            HarnessReason::RiskFieldInvalid,
            format!(
                "`{RISKS_PRINTOUT_PATH}` differs from generated output of `{RISKS_PATH}`; regenerate with `--example risks -- printout --write`"
            ),
        ));
    }
    Ok(())
}

/// Deterministic TOML serializer for a [`RiskRegister`] (strict `frob-core::registry::toml` subset).
#[must_use]
pub fn render_risks_toml(reg: &RiskRegister) -> String {
    let mut out = String::new();
    out.push_str(&format!("schema = {}\n", toml_quote(&reg.schema)));
    for row in &reg.rows {
        out.push_str("\n[[risk]]\n");
        out.push_str(&format!("id = {}\n", toml_quote(&row.id)));
        out.push_str(&format!("title = {}\n", toml_quote(&row.title)));
        out.push_str(&format!(
            "severity = {}\n",
            toml_quote(row.severity.as_str())
        ));
        out.push_str(&format!("owner = {}\n", toml_quote(&row.owner)));
        out.push_str(&format!("signal = {}\n", toml_quote(&row.signal)));
        out.push_str(&format!(
            "detector = {{ kind = {}, ref = {} }}\n",
            toml_quote(row.detector.kind.as_str()),
            toml_quote(&row.detector.reference)
        ));
        let mit_items: Vec<String> = row
            .mitigation
            .iter()
            .map(|m| match m {
                Mitigation::Mechanism { text, gate } => format!(
                    "{{ kind = \"mechanism\", text = {}, gate = {} }}",
                    toml_quote(text),
                    toml_quote(gate)
                ),
                Mitigation::Fallback { text, kill_gate } => format!(
                    "{{ kind = \"fallback\", text = {}, kill_gate = {} }}",
                    toml_quote(text),
                    toml_quote(kill_gate)
                ),
                Mitigation::OwnerDefault { text, open } => format!(
                    "{{ kind = \"owner-default\", open = {}, text = {} }}",
                    toml_quote(open),
                    toml_quote(text)
                ),
            })
            .collect();
        out.push_str(&format!("mitigation = [{}]\n", mit_items.join(", ")));
        let up_items: Vec<String> = row
            .upstream
            .iter()
            .map(|u| {
                format!(
                    "{{ id = {}, interim_posture = {} }}",
                    toml_quote(&u.id),
                    toml_quote(&u.interim_posture)
                )
            })
            .collect();
        out.push_str(&format!("upstream = [{}]\n", up_items.join(", ")));
        let det_items: Vec<String> = row.detects.iter().map(|d| toml_quote(d)).collect();
        out.push_str(&format!("detects = [{}]\n", det_items.join(", ")));
        let bead_items: Vec<String> = row.beads.iter().map(|b| toml_quote(b)).collect();
        out.push_str(&format!("beads = [{}]\n", bead_items.join(", ")));
        let planted_ctrl = match &row.planted.control {
            Some(c) => format!(", control = {}", toml_quote(c)),
            None => String::new(),
        };
        out.push_str(&format!(
            "planted = {{ slug = {}, text = {}, due = {}, state = {}{} }}\n",
            toml_quote(&row.planted.slug),
            toml_quote(&row.planted.text),
            toml_quote(row.planted.due.as_str()),
            toml_quote(row.planted.state.as_str()),
            planted_ctrl
        ));
        out.push_str(&format!(
            "first_readable = {}\n",
            toml_quote(row.first_readable.as_str())
        ));
        out.push_str(&format!("status = {}\n", toml_quote(row.status.as_str())));
        out.push_str(&format!("retired_by = {}\n", toml_quote(&row.retired_by)));
        if let Some(t) = &row.theme {
            out.push_str(&format!("theme = {}\n", toml_quote(t)));
        }
    }
    out
}

fn toml_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn escape_md_cell(s: &str) -> String {
    s.replace('|', "\\|").replace('\n', " ")
}

// ============================================================================
// CLI driver (`crates/frob-conformance/examples/risks.rs`)
// ============================================================================

struct CheckSuccessJson<'a> {
    rows_checked: usize,
    complete: bool,
    cross: bool,
    open_refs_checked: usize,
    tally: SeverityTally,
    errors: &'a [RiskLoadError],
}

impl Canonical for CheckSuccessJson<'_> {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.bool("complete", self.complete)?;
            o.bool("cross", self.cross)?;
            o.array("errors", |a| {
                for e in self.errors {
                    a.push_term(e)?;
                }
                Ok(())
            })?;
            o.bool("ok", self.errors.is_empty())?;
            o.int53("open_refs_checked", self.open_refs_checked as i64)?;
            o.int53("rows_checked", self.rows_checked as i64)?;
            o.member_term("severity_tally", &self.tally)?;
            Ok(())
        })
    }
}

struct AttachedReviewJson<'a> {
    rec: &'a RiskReviewRecord,
    section: &'a str,
    review_path: &'a str,
}

impl Canonical for AttachedReviewJson<'_> {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.bool("blocked", self.rec.is_blocked())?;
            o.array("blocks", |a| {
                for b in &self.rec.blocks {
                    a.push_term(b)?;
                }
                Ok(())
            })?;
            o.str("check", "risk-review")?;
            o.object("counts", |c| {
                c.int53("fired", self.rec.fired_count() as i64)?;
                c.int53("missing_reading", self.rec.missing_reading_count() as i64)?;
                c.int53("not_fired", self.rec.not_fired_count() as i64)?;
                c.int53("not_readable", self.rec.not_readable.len() as i64)?;
                c.int53("readable", self.rec.entries.len() as i64)?;
                c.int53("retired", self.rec.retired.len() as i64)?;
                Ok(())
            })?;
            o.str("milestone", self.rec.milestone.as_str())?;
            o.str("review_path", self.review_path)?;
            o.str("section", self.section)?;
            o.array("warnings", |_| Ok(()))?;
            Ok(())
        })
    }
}

struct PrintoutJson<'a> {
    ok: bool,
    path: &'a str,
    wrote: bool,
}

impl Canonical for PrintoutJson<'_> {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.bool("ok", self.ok)?;
            o.str("path", self.path)?;
            o.bool("wrote", self.wrote)?;
            Ok(())
        })
    }
}

fn write_json_line<W: Write, T: Canonical>(out: &mut W, value: &T) -> Result<(), u8> {
    let bytes = to_canonical(value).map_err(|_| 1u8)?;
    writeln!(out, "{}", bytes.as_str()).map_err(|_| 1u8)?;
    Ok(())
}

fn print_usage<W: Write>(err: &mut W) {
    let _ = writeln!(
        err,
        "usage: risks <check|review|printout|plants> [options]\n\
         \n\
         subcommands:\n\
         \x20 check [--complete] [--cross] [--root <dir>] [--json]\n\
         \x20 review <M0..M8> [--root <dir>] [--reviewer <session>] [--commit <sha>] [--implementers <csv>] [--readings <path>] [--no-write] [--json]\n\
         \x20 printout [--write | --check] [--root <dir>] [--json]\n\
         \x20 plants --exit <M0..M8> [--id RISK-nn] [--root <dir>] [--all] [--json]  (bound by N41-32/N41-37)"
    );
}

/// Dispatch the `risks` example CLI (`crates/frob-conformance/examples/risks.rs`).
///
/// Subcommands:
/// - `check [--complete] [--cross] [--root <dir>] [--json]`: exits 0 on pass, 1 on failure.
/// - `review <Mn> [--root <dir>] ... [--json]`: attached-check contract (exits 0 whenever it ran,
///   blocks listed in JSON; exits 3 if refused/unrunnable).
/// - `printout [--write | --check] [--root <dir>] [--json]`: regenerates or compares `docs/delivery/risks.md`.
/// - `plants ...`: reserved dispatch slot for `N41-32` / `N41-37` (exits 3 until bound).
pub fn run_cli<W1: Write, W2: Write>(
    args: &[String],
    stdout: &mut W1,
    stderr: &mut W2,
) -> Result<(), u8> {
    let Some((subcmd, rest)) = args.split_first() else {
        print_usage(stderr);
        return Err(2);
    };

    match subcmd.as_str() {
        "check" => run_cli_check(rest, stdout, stderr),
        "review" => run_cli_review(rest, stdout, stderr),
        "printout" => run_cli_printout(rest, stdout, stderr),
        "plants" => {
            let _ = writeln!(
                stderr,
                "reason={}\nrisks plants subcommand is bound by N41-32 (and --all by N41-37)",
                HarnessReason::PlantNotRun.as_str()
            );
            Err(3)
        }
        "-h" | "--help" | "help" => {
            print_usage(stdout);
            Ok(())
        }
        _ => {
            print_usage(stderr);
            Err(2)
        }
    }
}

fn run_cli_check<W1: Write, W2: Write>(
    args: &[String],
    stdout: &mut W1,
    stderr: &mut W2,
) -> Result<(), u8> {
    let mut complete = false;
    let mut cross = false;
    let mut json = false;
    let mut root: Option<PathBuf> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--complete" => complete = true,
            "--cross" => cross = true,
            "--json" => json = true,
            "--root" => {
                i += 1;
                let Some(p) = args.get(i) else {
                    print_usage(stderr);
                    return Err(2);
                };
                root = Some(PathBuf::from(p));
            }
            _ => {
                print_usage(stderr);
                return Err(2);
            }
        }
        i += 1;
    }

    let root_dir = root.unwrap_or_else(workspace_root);
    let opts = LoadOptions::default();

    let reg = match load_register_with_options(&root_dir, &opts) {
        Ok(r) => r,
        Err(e) => {
            if json {
                let errs = [e.clone()];
                let payload = CheckSuccessJson {
                    rows_checked: 0,
                    complete,
                    cross,
                    open_refs_checked: 0,
                    tally: SeverityTally::default(),
                    errors: &errs,
                };
                let _ = write_json_line(stdout, &payload);
            } else {
                let _ = writeln!(stderr, "{e}");
            }
            return Err(1);
        }
    };

    let mut errors = Vec::new();
    let mut open_refs_checked = 0usize;

    if complete && let Err(e) = check_complete(&reg, RISKS_PATH) {
        errors.push(e);
    }
    if cross {
        match check_cross(&root_dir, &reg, RISKS_PATH) {
            Ok(rep) => open_refs_checked = rep.open_refs_checked,
            Err(e) => errors.push(e),
        }
    }

    let tally = tally_register(&reg);
    let ok = errors.is_empty();
    if json {
        let payload = CheckSuccessJson {
            rows_checked: reg.rows.len(),
            complete,
            cross,
            open_refs_checked,
            tally,
            errors: &errors,
        };
        write_json_line(stdout, &payload)?;
    } else if ok {
        let _ = writeln!(
            stdout,
            "ok: {} rows checked (high={}, medium={}, low={})",
            reg.rows.len(),
            tally.high,
            tally.medium,
            tally.low
        );
    } else {
        for e in &errors {
            let _ = writeln!(stderr, "{e}");
        }
    }

    if ok { Ok(()) } else { Err(1) }
}

fn run_cli_review<W1: Write, W2: Write>(
    args: &[String],
    stdout: &mut W1,
    stderr: &mut W2,
) -> Result<(), u8> {
    let mut milestone: Option<Milestone> = None;
    let mut root: Option<PathBuf> = None;
    let mut reviewer: Option<String> = None;
    let mut commit: Option<String> = None;
    let mut implementers: Option<String> = None;
    let mut readings_path: Option<PathBuf> = None;
    let mut no_write = false;
    let mut json = false;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                let Some(p) = args.get(i) else {
                    print_usage(stderr);
                    return Err(2);
                };
                root = Some(PathBuf::from(p));
            }
            "--reviewer" => {
                i += 1;
                let Some(s) = args.get(i) else {
                    print_usage(stderr);
                    return Err(2);
                };
                reviewer = Some(s.clone());
            }
            "--commit" => {
                i += 1;
                let Some(s) = args.get(i) else {
                    print_usage(stderr);
                    return Err(2);
                };
                commit = Some(s.clone());
            }
            "--implementers" => {
                i += 1;
                let Some(s) = args.get(i) else {
                    print_usage(stderr);
                    return Err(2);
                };
                implementers = Some(s.clone());
            }
            "--readings" => {
                i += 1;
                let Some(p) = args.get(i) else {
                    print_usage(stderr);
                    return Err(2);
                };
                readings_path = Some(PathBuf::from(p));
            }
            "--no-write" => no_write = true,
            "--json" => json = true,
            tok if milestone.is_none() && !tok.starts_with('-') => {
                milestone = Milestone::parse(tok);
                if milestone.is_none() {
                    let _ = writeln!(stderr, "invalid milestone `{tok}` (expected M0..M8)");
                    return Err(2);
                }
            }
            _ => {
                print_usage(stderr);
                return Err(2);
            }
        }
        i += 1;
    }

    let Some(m) = milestone else {
        print_usage(stderr);
        return Err(2);
    };

    let root_dir = root.unwrap_or_else(workspace_root);
    let reg = match load_register(&root_dir) {
        Ok(r) => r,
        Err(e) => {
            if json {
                let _ = write_json_line(stdout, &e);
            }
            let _ = writeln!(stderr, "{e}");
            return Err(3);
        }
    };

    // Load optional readings file (explicit --readings or default docs/delivery/exits/<Mn>/risk-readings.toml).
    let default_readings = root_dir.join(format!(
        "docs/delivery/exits/{}/risk-readings.toml",
        m.as_str()
    ));
    let mut input = if let Some(p) = readings_path {
        match ReviewInput::load_toml_file(&p) {
            Ok(ri) => ri,
            Err(e) => {
                if json {
                    let _ = write_json_line(stdout, &e);
                }
                let _ = writeln!(stderr, "{e}");
                return Err(3);
            }
        }
    } else if default_readings.is_file() {
        match ReviewInput::load_toml_file(&default_readings) {
            Ok(ri) => ri,
            Err(e) => {
                if json {
                    let _ = write_json_line(stdout, &e);
                }
                let _ = writeln!(stderr, "{e}");
                return Err(3);
            }
        }
    } else {
        ReviewInput::default()
    };

    // Optional implementers.txt under exit dir.
    let impls_file = root_dir.join(format!(
        "docs/delivery/exits/{}/implementers.txt",
        m.as_str()
    ));
    if impls_file.is_file()
        && let Ok(text) = fs::read_to_string(&impls_file)
    {
        for line in text.lines() {
            let t = line.trim();
            if !t.is_empty() && !t.starts_with('#') {
                input.milestone_implementers.push(t.to_owned());
            }
        }
    }
    if let Some(r) = reviewer {
        input.reviewer_session = r;
    }
    if let Some(c) = commit {
        input.commit = c;
    }
    if let Some(csv) = implementers {
        for part in csv.split(',') {
            let t = part.trim();
            if !t.is_empty() {
                input.milestone_implementers.push(t.to_owned());
            }
        }
    }

    let rec = match review_exit(&root_dir, &reg, m, &input) {
        Ok(r) => r,
        Err(e) => {
            if json {
                let _ = write_json_line(stdout, &e);
            }
            let _ = writeln!(stderr, "{e}");
            return Err(3);
        }
    };

    let review_rel = rec.rel_path();
    if !no_write && let Err(e) = write_risk_review_json(&root_dir, &rec) {
        if json {
            let _ = write_json_line(stdout, &e);
        }
        let _ = writeln!(stderr, "{e}");
        return Err(3);
    }

    let section = rec.render_exit_section();
    if json {
        let attached = AttachedReviewJson {
            rec: &rec,
            section: &section,
            review_path: &review_rel,
        };
        write_json_line(stdout, &attached)?;
    } else {
        let _ = write!(stdout, "{section}");
    }
    // Attached-check contract (N40-05 §5a): exit 0 whenever the check ran.
    Ok(())
}

fn run_cli_printout<W1: Write, W2: Write>(
    args: &[String],
    stdout: &mut W1,
    stderr: &mut W2,
) -> Result<(), u8> {
    let mut write_mode = false;
    let mut check_mode = false;
    let mut json = false;
    let mut root: Option<PathBuf> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--write" => write_mode = true,
            "--check" => check_mode = true,
            "--json" => json = true,
            "--root" => {
                i += 1;
                let Some(p) = args.get(i) else {
                    print_usage(stderr);
                    return Err(2);
                };
                root = Some(PathBuf::from(p));
            }
            _ => {
                print_usage(stderr);
                return Err(2);
            }
        }
        i += 1;
    }
    if write_mode && check_mode {
        print_usage(stderr);
        return Err(2);
    }

    let root_dir = root.unwrap_or_else(workspace_root);
    let opts = LoadOptions::default();

    if check_mode {
        match check_printout_matches(&root_dir, &opts) {
            Ok(()) => {
                if json {
                    write_json_line(
                        stdout,
                        &PrintoutJson {
                            ok: true,
                            path: RISKS_PRINTOUT_PATH,
                            wrote: false,
                        },
                    )?;
                } else {
                    let _ = writeln!(stdout, "ok: {RISKS_PRINTOUT_PATH} matches {RISKS_PATH}");
                }
                return Ok(());
            }
            Err(e) => {
                if json {
                    let _ = write_json_line(stdout, &e);
                } else {
                    let _ = writeln!(stderr, "{e}");
                }
                return Err(1);
            }
        }
    }

    let reg = match load_register_with_options(&root_dir, &opts) {
        Ok(r) => r,
        Err(e) => {
            if json {
                let _ = write_json_line(stdout, &e);
            } else {
                let _ = writeln!(stderr, "{e}");
            }
            return Err(1);
        }
    };
    let md = render_risks_markdown(&reg);
    if write_mode {
        let out_path = root_dir.join(RISKS_PRINTOUT_PATH);
        if let Some(parent) = out_path.parent()
            && let Err(e) = fs::create_dir_all(parent)
        {
            let _ = writeln!(stderr, "failed to create `{}`: {e}", parent.display());
            return Err(1);
        }
        if let Err(e) = fs::write(&out_path, md.as_bytes()) {
            let _ = writeln!(stderr, "failed to write `{}`: {e}", out_path.display());
            return Err(1);
        }
        if json {
            write_json_line(
                stdout,
                &PrintoutJson {
                    ok: true,
                    path: RISKS_PRINTOUT_PATH,
                    wrote: true,
                },
            )?;
        } else {
            let _ = writeln!(stdout, "wrote {RISKS_PRINTOUT_PATH}");
        }
        Ok(())
    } else {
        let _ = write!(stdout, "{md}");
        Ok(())
    }
}
