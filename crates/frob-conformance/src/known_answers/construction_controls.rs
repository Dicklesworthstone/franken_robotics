#![deny(unsafe_code)]

//! Audit of the 72 construction known-answer rows printed without a stated negative control
//! (`N38b-29`, `OPEN-GAUNT-3`, §38.16, §38.6, §38.11, Appendix M.9, Appendix M.37, §10,
//! `GATE-GAUNT-01`, `GATE-GAUNT-02`).
//!
//! Authority:
//! - Declarative owner table & 72-row alternate dispositions:
//!   `crates/frob-conformance/registry/construction_controls.toml`
//! - Plan-time 325-row list (`The constructions` = 72 rows):
//!   `crates/frob-conformance/registry/control_obligations_plan_time.toml`
//! - Live registries:
//!   `crates/frob-conformance/registry/known_answers.toml`,
//!   `crates/frob-conformance/registry/controls.toml`,
//!   `registries/gates.toml`
//!
//! Determinism class D0; zero `unsafe`; library functions print nothing (rule L-7).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::Path;

use frob_core::registry::toml::{self, Fields, Value as TomlValue};
use frob_core::testkit::registry::{Control, Controls, KnownAnswers, Row};

use crate::controls::{control_passes_loader_rule, kind_str};
use crate::gates_v0::GateRegistry;
use crate::known_answers::control_obligations::ControlObligationsPlanTime;
use crate::known_answers::ka_number;

/// Canonical workspace-relative path of the 72-row construction controls audit data file.
pub const CONSTRUCTION_CONTROLS_PATH: &str =
    "crates/frob-conformance/registry/construction_controls.toml";

/// Expected schema header of `construction_controls.toml`.
pub const CONSTRUCTION_CONTROLS_SCHEMA: &str = "frob.gauntlet.construction-controls/1";

/// Exact 27 plan-time `none stated` rows of C-01 to C-15 (`KA-039`..`KA-091`).
pub const CONSTRUCTION_PART1_ROWS: &[&str] = &[
    "KA-039", "KA-042", "KA-045", "KA-047", "KA-048", "KA-053", "KA-054", "KA-056", "KA-058",
    "KA-059", "KA-061", "KA-064", "KA-067", "KA-071", "KA-072", "KA-073", "KA-075", "KA-077",
    "KA-078", "KA-081", "KA-082", "KA-083", "KA-085", "KA-086", "KA-088", "KA-089", "KA-091",
];

/// Exact 45 plan-time `none stated` rows of C-16 to C-39 (`KA-093`..`KA-187`).
pub const CONSTRUCTION_PART2_3_ROWS: &[&str] = &[
    "KA-093", "KA-096", "KA-103", "KA-107", "KA-108", "KA-109", "KA-111", "KA-112", "KA-115",
    "KA-116", "KA-118", "KA-119", "KA-121", "KA-125", "KA-126", "KA-129", "KA-130", "KA-132",
    "KA-133", "KA-134", "KA-138", "KA-139", "KA-140", "KA-143", "KA-144", "KA-145", "KA-147",
    "KA-148", "KA-150", "KA-152", "KA-164", "KA-167", "KA-168", "KA-169", "KA-171", "KA-174",
    "KA-176", "KA-177", "KA-179", "KA-180", "KA-181", "KA-182", "KA-183", "KA-185", "KA-187",
];

/// The 5 rows in C-01..C-15 whose alternate coincides with the owner's registered control.
pub const COINCIDING_PART1_ROWS: &[&str] = &["KA-053", "KA-058", "KA-064", "KA-088", "KA-091"];

/// The 16 rows in C-16..C-39 whose alternate coincides with the specification bead's control.
pub const COINCIDING_PART2_3_ROWS: &[&str] = &[
    "KA-107", "KA-111", "KA-116", "KA-118", "KA-125", "KA-132", "KA-147", "KA-150", "KA-152",
    "KA-164", "KA-174", "KA-176", "KA-179", "KA-181", "KA-182", "KA-185",
];

/// Structured error returned when loading `construction_controls.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConstructionControlsError {
    pub check: String,
    pub message: String,
}

impl ConstructionControlsError {
    #[must_use]
    pub fn new(check: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            check: check.into(),
            message: message.into(),
        }
    }
}

impl fmt::Display for ConstructionControlsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "construction controls check `{}` failed: {}",
            self.check, self.message
        )
    }
}

impl std::error::Error for ConstructionControlsError {}

/// `[totals]` block of `construction_controls.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConstructionControlsTotals {
    pub rows: usize,
    pub part1_rows: usize,
    pub part2_3_rows: usize,
    pub coinciding_part1: usize,
    pub coinciding_part2_3: usize,
    pub differing_part1: usize,
    pub differing_part2_3: usize,
    pub differing_total: usize,
}

/// Disposition of a construction row's alternate control (`N38b-29` AC 2 & AC 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConstructionAlternateDisposition {
    SameAsOwner,
    Registered,
    Declined,
    Obligation,
    PendingOwner,
}

impl ConstructionAlternateDisposition {
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "same-as-owner" => Some(Self::SameAsOwner),
            "registered" => Some(Self::Registered),
            "declined" => Some(Self::Declined),
            "obligation" => Some(Self::Obligation),
            "pending-owner" => Some(Self::PendingOwner),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SameAsOwner => "same-as-owner",
            Self::Registered => "registered",
            Self::Declined => "declined",
            Self::Obligation => "obligation",
            Self::PendingOwner => "pending-owner",
        }
    }
}

/// One `[[row]]` entry in `construction_controls.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConstructionControlSpecRow {
    pub ka: String,
    pub part: String,
    pub construction: String,
    pub owner_bead: String,
    pub owner_milestone: String,
    pub owner_control: String,
    pub owner_defect_tokens: Vec<String>,
    pub owner_expected_nc_count: usize,
    pub alternate_kind: String,
    pub alternate_defect: String,
    pub coincides_with_owner: bool,
    pub disposition: ConstructionAlternateDisposition,
    pub alternate_nc: Option<String>,
    pub date: String,
    pub note: String,
}

/// Complete parsed `crates/frob-conformance/registry/construction_controls.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConstructionControlsSpec {
    pub schema: String,
    pub totals: ConstructionControlsTotals,
    pub rows: Vec<ConstructionControlSpecRow>,
}

impl ConstructionControlsSpec {
    /// Load `crates/frob-conformance/registry/construction_controls.toml` from `root`.
    pub fn load(root: &Path) -> Result<Self, ConstructionControlsError> {
        let path = root.join(CONSTRUCTION_CONTROLS_PATH);
        let bytes = fs::read(&path).map_err(|e| {
            ConstructionControlsError::new(
                "load_construction_controls",
                format!("failed reading `{}`: {e}", path.display()),
            )
        })?;
        Self::parse_bytes(&bytes, CONSTRUCTION_CONTROLS_PATH)
    }

    /// Parse `construction_controls.toml` bytes in the strict `frob_core::registry::toml` subset.
    pub fn parse_bytes(bytes: &[u8], file: &str) -> Result<Self, ConstructionControlsError> {
        let root = toml::parse(bytes).map_err(|e| {
            ConstructionControlsError::new("parse_construction_controls", format!("{file}: {e}"))
        })?;
        let mut top = Fields::new(root, "construction_controls");
        let schema = top.require_str("schema").map_err(|e| {
            ConstructionControlsError::new("parse_construction_controls", format!("{file}: {e}"))
        })?;
        if schema != CONSTRUCTION_CONTROLS_SCHEMA {
            return Err(top.fail(ConstructionControlsError::new(
                "parse_construction_controls",
                format!(
                    "{file}: unexpected schema `{schema}` (expected `{CONSTRUCTION_CONTROLS_SCHEMA}`)"
                ),
            )));
        }

        let totals_tbl = top.require_table("totals").map_err(|e| {
            ConstructionControlsError::new("parse_construction_controls", format!("{file}: {e}"))
        })?;
        let totals = parse_totals(totals_tbl, file).map_err(|e| top.fail(e))?;

        let raw_rows = top.require_array("row").map_err(|e| {
            ConstructionControlsError::new("parse_construction_controls", format!("{file}: {e}"))
        })?;
        let mut rows = Vec::with_capacity(raw_rows.len());
        for (idx, sp) in raw_rows.into_iter().enumerate() {
            let TomlValue::Table(tbl) = sp.value else {
                return Err(top.fail(ConstructionControlsError::new(
                    "parse_construction_controls",
                    format!("{file}: row[{idx}] expected table"),
                )));
            };
            rows.push(parse_spec_row(tbl, idx, file).map_err(|e| top.fail(e))?);
        }

        top.finish().map_err(|e| {
            ConstructionControlsError::new("parse_construction_controls", format!("{file}: {e}"))
        })?;

        Ok(Self {
            schema,
            totals,
            rows,
        })
    }

    /// Look up one specification row by `KA-nnn`.
    #[must_use]
    pub fn get(&self, ka: &str) -> Option<&ConstructionControlSpecRow> {
        self.rows.iter().find(|r| r.ka == ka)
    }

    /// All 72 `KA-nnn` identifiers in file order.
    #[must_use]
    pub fn row_ids(&self) -> Vec<String> {
        self.rows.iter().map(|r| r.ka.clone()).collect()
    }
}

/// Typed finding emitted by [`audit_construction_controls`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ConstructionAuditReason {
    SpecMismatch,
    SecondRegistered,
    CoincidingAlternateDuplicate,
    OwnerDefectMismatch,
    LoaderRuleFailed,
    GateMissing,
    RegisteredFlagInconsistent,
    AlternateDispositionInvalid,
}

impl ConstructionAuditReason {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SpecMismatch => "spec-mismatch",
            Self::SecondRegistered => "second-registered",
            Self::CoincidingAlternateDuplicate => "coinciding-alternate",
            Self::OwnerDefectMismatch => "owner-defect-mismatch",
            Self::LoaderRuleFailed => "loader-rule-failed",
            Self::GateMissing => "gate-missing",
            Self::RegisteredFlagInconsistent => "registered-flag-inconsistent",
            Self::AlternateDispositionInvalid => "alternate-disposition-invalid",
        }
    }
}

/// One structured audit finding for a construction row or control record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConstructionAuditFinding {
    pub ka: String,
    pub nc: Option<String>,
    pub reason: ConstructionAuditReason,
    pub detail: String,
}

impl fmt::Display for ConstructionAuditFinding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.nc {
            Some(nc) => write!(
                f,
                "[{}] {} ({}): {}",
                self.reason.as_str(),
                self.ka,
                nc,
                self.detail
            ),
            None => write!(f, "[{}] {}: {}", self.reason.as_str(), self.ka, self.detail),
        }
    }
}

/// Per-row audit outcome returned by [`audit_construction_controls`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConstructionRowOutcome {
    /// Owner's registered NC record(s) are present, match the owner's table defect, and pass
    /// the control loader's rule.
    Registered {
        ka: String,
        owner_bead: String,
        owner_milestone: String,
        registered_ncs: Vec<String>,
        alternate_ncs: Vec<String>,
    },
    /// Owner has not yet landed an NC record in `controls.toml`; reported `open: owner <key>`.
    Open {
        ka: String,
        owner_bead: String,
        owner_milestone: String,
        due: String,
    },
}

impl ConstructionRowOutcome {
    #[must_use]
    pub fn ka(&self) -> &str {
        match self {
            Self::Registered { ka, .. } | Self::Open { ka, .. } => ka,
        }
    }

    /// Canonical `open: owner <key>` label when open.
    #[must_use]
    pub fn open_label(&self) -> Option<String> {
        match self {
            Self::Open {
                owner_bead,
                owner_milestone,
                ..
            } => Some(format!("open: owner {owner_bead} ({owner_milestone})")),
            Self::Registered { .. } => None,
        }
    }
}

/// Deterministic D0 audit report over all 72 construction rows (`N38b-29`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConstructionControlsAudit {
    pub rows: Vec<ConstructionRowOutcome>,
    pub findings: Vec<ConstructionAuditFinding>,
}

impl ConstructionControlsAudit {
    #[must_use]
    pub fn is_ok(&self) -> bool {
        self.findings.is_empty()
    }

    #[must_use]
    pub fn registered_count(&self) -> usize {
        self.rows
            .iter()
            .filter(|r| matches!(r, ConstructionRowOutcome::Registered { .. }))
            .count()
    }

    #[must_use]
    pub fn open_count(&self) -> usize {
        self.rows
            .iter()
            .filter(|r| matches!(r, ConstructionRowOutcome::Open { .. }))
            .count()
    }

    #[must_use]
    pub fn row(&self, ka: &str) -> Option<&ConstructionRowOutcome> {
        self.rows.iter().find(|r| r.ka() == ka)
    }

    #[must_use]
    pub fn format_findings(&self) -> String {
        self.findings
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// Audit all 72 construction rows against `plan_time`, live `known_answers`, `controls`, and
/// `gates` (`N38b-29` Acceptance Criteria 1, 2, 3, and 5).
#[must_use]
pub fn audit_construction_controls(
    spec: &ConstructionControlsSpec,
    plan_time: &ControlObligationsPlanTime,
    known_answers: &KnownAnswers,
    controls: &Controls,
    gates: &GateRegistry,
    workspace_root: &Path,
) -> ConstructionControlsAudit {
    let mut findings = Vec::new();
    let mut rows = Vec::with_capacity(spec.rows.len());

    verify_spec_integrity(spec, plan_time, &mut findings);

    let ka_by_id: BTreeMap<&str, &Row> = known_answers
        .all()
        .iter()
        .filter(|r| !r.id.is_empty())
        .map(|r| (r.id.as_str(), r))
        .collect();

    let mut controls_by_seed: BTreeMap<&str, Vec<&Control>> = BTreeMap::new();
    for ctrl in controls.all() {
        controls_by_seed
            .entry(ctrl.seed.as_str())
            .or_default()
            .push(ctrl);
    }

    for row in &spec.rows {
        let ka_row = ka_by_id.get(row.ka.as_str()).copied();
        let seeded: Vec<&Control> = controls_by_seed
            .get(row.ka.as_str())
            .cloned()
            .unwrap_or_default();

        // Check disposition integrity (AC 2 & AC 5).
        verify_row_disposition(row, controls, gates, workspace_root, &mut findings);

        // Rule: every record with seed in the 72 must name at least one valid gate in gates.toml
        // and pass the loader rule.
        for ctrl in &seeded {
            if ctrl.gate.is_empty() {
                findings.push(ConstructionAuditFinding {
                    ka: row.ka.clone(),
                    nc: Some(ctrl.id.clone()),
                    reason: ConstructionAuditReason::GateMissing,
                    detail: "control names no gate".to_owned(),
                });
            } else {
                for gid in &ctrl.gate {
                    if !gates.is_control_target(gid) {
                        findings.push(ConstructionAuditFinding {
                            ka: row.ka.clone(),
                            nc: Some(ctrl.id.clone()),
                            reason: ConstructionAuditReason::GateMissing,
                            detail: format!("gate `{gid}` not present in registries/gates.toml"),
                        });
                    }
                }
            }
            if !control_passes_loader_rule(ctrl, gates, ka_row, workspace_root) {
                findings.push(ConstructionAuditFinding {
                    ka: row.ka.clone(),
                    nc: Some(ctrl.id.clone()),
                    reason: ConstructionAuditReason::LoaderRuleFailed,
                    detail: format!(
                        "control `{}` for {} failed control loader rule",
                        ctrl.id, row.ka
                    ),
                });
            }
        }

        // Duplicate / coinciding-alternate check across all controls sharing this seed.
        check_duplicate_and_coinciding(row, &seeded, &mut findings);

        // Resolve owner's registered NC records vs alternates and enforce the `registered` mark.
        let ka_nc_ids: BTreeSet<&str> = ka_row
            .map(|r| r.control.nc.iter().map(String::as_str).collect())
            .unwrap_or_default();

        let explicit_registered: Vec<&Control> = seeded
            .iter()
            .copied()
            .filter(|c| c.registered == Some(true))
            .collect();

        // Determine the owner's registered controls:
        // - Records listed in `ka_row.control.nc` that have `seed == row.ka` are the owner's
        //   registered controls.
        // - If `ka_row.control.nc` has no matching seeded controls yet, explicit `registered = true`
        //   records (if present) claim the slot.
        let mut owner_ncs: Vec<&Control> = seeded
            .iter()
            .copied()
            .filter(|c| ka_nc_ids.contains(c.id.as_str()))
            .collect();

        if owner_ncs.is_empty() && !explicit_registered.is_empty() {
            owner_ncs = explicit_registered.clone();
        }

        let owner_id_set: BTreeSet<&str> = owner_ncs.iter().map(|c| c.id.as_str()).collect();

        // Check explicit `registered` mark consistency:
        // 1. Any control NOT in `owner_ncs` carrying `registered = Some(true)` is a
        //    `second-registered` violation (an alternate claiming the owner's registered mark).
        for ctrl in &seeded {
            if !owner_id_set.contains(ctrl.id.as_str()) && ctrl.registered == Some(true) {
                findings.push(ConstructionAuditFinding {
                    ka: row.ka.clone(),
                    nc: Some(ctrl.id.clone()),
                    reason: ConstructionAuditReason::SecondRegistered,
                    detail: format!(
                        "alternate `{}` carries `registered = true` beside owner record(s) {:?}",
                        ctrl.id,
                        owner_ncs.iter().map(|c| c.id.as_str()).collect::<Vec<_>>()
                    ),
                });
            }
            if owner_id_set.contains(ctrl.id.as_str()) && ctrl.registered == Some(false) {
                findings.push(ConstructionAuditFinding {
                    ka: row.ka.clone(),
                    nc: Some(ctrl.id.clone()),
                    reason: ConstructionAuditReason::RegisteredFlagInconsistent,
                    detail: format!(
                        "owner control `{}` cannot carry `registered = false`",
                        ctrl.id
                    ),
                });
            }
        }

        // 2. Even if `ka_row.control.nc` was cleared or edited to list extra controls, having
        //    more explicitly `registered = true` records than `owner_expected_nc_count` is a
        //    `second-registered` violation.
        if explicit_registered.len() > row.owner_expected_nc_count {
            let ids: Vec<&str> = explicit_registered.iter().map(|c| c.id.as_str()).collect();
            findings.push(ConstructionAuditFinding {
                ka: row.ka.clone(),
                nc: explicit_registered.last().map(|c| c.id.clone()),
                reason: ConstructionAuditReason::SecondRegistered,
                detail: format!(
                    "{} has {} records marked `registered = true` ({:?}), exceeding owner count {}",
                    row.ka,
                    explicit_registered.len(),
                    ids,
                    row.owner_expected_nc_count
                ),
            });
        }

        if owner_ncs.is_empty() {
            let due = ka_row
                .map(|r| r.due.clone())
                .unwrap_or_else(|| row.owner_milestone.clone());
            rows.push(ConstructionRowOutcome::Open {
                ka: row.ka.clone(),
                owner_bead: row.owner_bead.clone(),
                owner_milestone: row.owner_milestone.clone(),
                due,
            });
            continue;
        }

        // Verify the owner's registered record(s) collectively carry the owner's defect text.
        let combined_defect = owner_ncs
            .iter()
            .map(|c| c.defect.as_str())
            .collect::<Vec<_>>()
            .join(" | ")
            .to_ascii_lowercase();
        let missing_tokens: Vec<&str> = row
            .owner_defect_tokens
            .iter()
            .map(String::as_str)
            .filter(|tok| !combined_defect.contains(&tok.to_ascii_lowercase()))
            .collect();
        if !missing_tokens.is_empty() {
            findings.push(ConstructionAuditFinding {
                ka: row.ka.clone(),
                nc: owner_ncs.first().map(|c| c.id.clone()),
                reason: ConstructionAuditReason::OwnerDefectMismatch,
                detail: format!(
                    "registered control(s) {:?} defect `{}` missing owner token(s) {:?} (expected owner control: `{}`)",
                    owner_ncs.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(),
                    combined_defect,
                    missing_tokens,
                    row.owner_control
                ),
            });
        }

        let alternate_ncs: Vec<String> = seeded
            .iter()
            .filter(|c| !owner_id_set.contains(c.id.as_str()))
            .map(|c| c.id.clone())
            .collect();

        rows.push(ConstructionRowOutcome::Registered {
            ka: row.ka.clone(),
            owner_bead: row.owner_bead.clone(),
            owner_milestone: row.owner_milestone.clone(),
            registered_ncs: owner_ncs.iter().map(|c| c.id.clone()).collect(),
            alternate_ncs,
        });
    }

    ConstructionControlsAudit { rows, findings }
}

fn verify_spec_integrity(
    spec: &ConstructionControlsSpec,
    plan_time: &ControlObligationsPlanTime,
    findings: &mut Vec<ConstructionAuditFinding>,
) {
    let expected_part1: BTreeSet<&str> = CONSTRUCTION_PART1_ROWS.iter().copied().collect();
    let expected_part2_3: BTreeSet<&str> = CONSTRUCTION_PART2_3_ROWS.iter().copied().collect();
    let expected_all: BTreeSet<&str> = expected_part1.union(&expected_part2_3).copied().collect();
    let expected_coinc_1: BTreeSet<&str> = COINCIDING_PART1_ROWS.iter().copied().collect();
    let expected_coinc_2_3: BTreeSet<&str> = COINCIDING_PART2_3_ROWS.iter().copied().collect();

    if spec.totals.rows != 72
        || spec.totals.part1_rows != 27
        || spec.totals.part2_3_rows != 45
        || spec.totals.coinciding_part1 != 5
        || spec.totals.coinciding_part2_3 != 16
        || spec.totals.differing_part1 != 22
        || spec.totals.differing_part2_3 != 29
        || spec.totals.differing_total != 51
    {
        findings.push(ConstructionAuditFinding {
            ka: "TOTALS".to_owned(),
            nc: None,
            reason: ConstructionAuditReason::SpecMismatch,
            detail: format!("unexpected totals block: {:?}", spec.totals),
        });
    }

    let mut seen = BTreeSet::new();
    let mut actual_part1 = BTreeSet::new();
    let mut actual_part2_3 = BTreeSet::new();
    let mut actual_coinc_1 = BTreeSet::new();
    let mut actual_coinc_2_3 = BTreeSet::new();
    let mut actual_diff_1 = 0usize;
    let mut actual_diff_2_3 = 0usize;

    for row in &spec.rows {
        if !seen.insert(row.ka.as_str()) {
            findings.push(ConstructionAuditFinding {
                ka: row.ka.clone(),
                nc: None,
                reason: ConstructionAuditReason::SpecMismatch,
                detail: format!("duplicate row `{}` in construction_controls.toml", row.ka),
            });
        }
        match row.part.as_str() {
            "C-01..C-15" => {
                actual_part1.insert(row.ka.as_str());
                if row.coincides_with_owner {
                    actual_coinc_1.insert(row.ka.as_str());
                } else {
                    actual_diff_1 += 1;
                }
            }
            "C-16..C-39" => {
                actual_part2_3.insert(row.ka.as_str());
                if row.coincides_with_owner {
                    actual_coinc_2_3.insert(row.ka.as_str());
                } else {
                    actual_diff_2_3 += 1;
                }
            }
            other => findings.push(ConstructionAuditFinding {
                ka: row.ka.clone(),
                nc: None,
                reason: ConstructionAuditReason::SpecMismatch,
                detail: format!("unexpected part `{other}`"),
            }),
        }
    }

    if actual_part1 != expected_part1 {
        findings.push(ConstructionAuditFinding {
            ka: "C-01..C-15".to_owned(),
            nc: None,
            reason: ConstructionAuditReason::SpecMismatch,
            detail: format!("part1 set mismatch (len {} vs 27)", actual_part1.len()),
        });
    }
    if actual_part2_3 != expected_part2_3 {
        findings.push(ConstructionAuditFinding {
            ka: "C-16..C-39".to_owned(),
            nc: None,
            reason: ConstructionAuditReason::SpecMismatch,
            detail: format!("part2_3 set mismatch (len {} vs 45)", actual_part2_3.len()),
        });
    }
    if actual_coinc_1 != expected_coinc_1 || actual_coinc_2_3 != expected_coinc_2_3 {
        findings.push(ConstructionAuditFinding {
            ka: "COINCIDING".to_owned(),
            nc: None,
            reason: ConstructionAuditReason::SpecMismatch,
            detail: format!(
                "coinciding sets mismatch: part1={} part2_3={}",
                actual_coinc_1.len(),
                actual_coinc_2_3.len()
            ),
        });
    }
    if actual_diff_1 != 22 || actual_diff_2_3 != 29 {
        findings.push(ConstructionAuditFinding {
            ka: "DIFFERING".to_owned(),
            nc: None,
            reason: ConstructionAuditReason::SpecMismatch,
            detail: format!(
                "differing counts mismatch: part1={actual_diff_1} (expected 22), part2_3={actual_diff_2_3} (expected 29)"
            ),
        });
    }

    // Cross-check exact set equality with `control_obligations_plan_time.toml` (`The constructions`).
    if let Some(ch) = plan_time
        .chapters
        .iter()
        .find(|c| c.name == "The constructions")
    {
        let pt_set: BTreeSet<&str> = ch.rows.iter().map(String::as_str).collect();
        if pt_set != expected_all || seen != pt_set {
            findings.push(ConstructionAuditFinding {
                ka: "PLAN-TIME".to_owned(),
                nc: None,
                reason: ConstructionAuditReason::SpecMismatch,
                detail: "construction_controls.toml row set disagrees with control_obligations_plan_time.toml".to_owned(),
            });
        }
    } else {
        findings.push(ConstructionAuditFinding {
            ka: "PLAN-TIME".to_owned(),
            nc: None,
            reason: ConstructionAuditReason::SpecMismatch,
            detail: "missing `The constructions` chapter in control_obligations_plan_time.toml"
                .to_owned(),
        });
    }
}

fn verify_row_disposition(
    row: &ConstructionControlSpecRow,
    controls: &Controls,
    gates: &GateRegistry,
    workspace_root: &Path,
    findings: &mut Vec<ConstructionAuditFinding>,
) {
    if !is_valid_iso_date(&row.date) {
        findings.push(ConstructionAuditFinding {
            ka: row.ka.clone(),
            nc: row.alternate_nc.clone(),
            reason: ConstructionAuditReason::AlternateDispositionInvalid,
            detail: format!("invalid ISO date `{}`", row.date),
        });
    }
    if row.note.trim().is_empty() {
        findings.push(ConstructionAuditFinding {
            ka: row.ka.clone(),
            nc: row.alternate_nc.clone(),
            reason: ConstructionAuditReason::AlternateDispositionInvalid,
            detail: "disposition note must not be empty".to_owned(),
        });
    }
    if row.coincides_with_owner {
        if row.disposition != ConstructionAlternateDisposition::SameAsOwner {
            findings.push(ConstructionAuditFinding {
                ka: row.ka.clone(),
                nc: row.alternate_nc.clone(),
                reason: ConstructionAuditReason::AlternateDispositionInvalid,
                detail: format!(
                    "coinciding alternate must carry disposition `same-as-owner`, got `{}`",
                    row.disposition.as_str()
                ),
            });
        }
        if row.alternate_nc.is_some() {
            findings.push(ConstructionAuditFinding {
                ka: row.ka.clone(),
                nc: row.alternate_nc.clone(),
                reason: ConstructionAuditReason::CoincidingAlternateDuplicate,
                detail: "coinciding alternate must not register a second `alternate_nc`".to_owned(),
            });
        }
        return;
    }

    if row.disposition == ConstructionAlternateDisposition::SameAsOwner {
        findings.push(ConstructionAuditFinding {
            ka: row.ka.clone(),
            nc: row.alternate_nc.clone(),
            reason: ConstructionAuditReason::AlternateDispositionInvalid,
            detail: "differing alternate cannot carry `same-as-owner`".to_owned(),
        });
        return;
    }

    if row.disposition == ConstructionAlternateDisposition::Registered {
        let Some(ref nc_id) = row.alternate_nc else {
            findings.push(ConstructionAuditFinding {
                ka: row.ka.clone(),
                nc: None,
                reason: ConstructionAuditReason::AlternateDispositionInvalid,
                detail: "registered alternate must name `alternate_nc`".to_owned(),
            });
            return;
        };
        match controls.get(nc_id) {
            None => findings.push(ConstructionAuditFinding {
                ka: row.ka.clone(),
                nc: Some(nc_id.clone()),
                reason: ConstructionAuditReason::AlternateDispositionInvalid,
                detail: format!("registered alternate `{nc_id}` missing from controls.toml"),
            }),
            Some(ctrl) => {
                if ctrl.seed != row.ka {
                    findings.push(ConstructionAuditFinding {
                        ka: row.ka.clone(),
                        nc: Some(nc_id.clone()),
                        reason: ConstructionAuditReason::AlternateDispositionInvalid,
                        detail: format!("alternate `{nc_id}` seed `{}` != `{}`", ctrl.seed, row.ka),
                    });
                }
                if kind_str(ctrl.kind) != row.alternate_kind {
                    findings.push(ConstructionAuditFinding {
                        ka: row.ka.clone(),
                        nc: Some(nc_id.clone()),
                        reason: ConstructionAuditReason::AlternateDispositionInvalid,
                        detail: format!(
                            "alternate `{nc_id}` kind `{}` != `{}`",
                            kind_str(ctrl.kind),
                            row.alternate_kind
                        ),
                    });
                }
                if ctrl.registered == Some(true) {
                    findings.push(ConstructionAuditFinding {
                        ka: row.ka.clone(),
                        nc: Some(nc_id.clone()),
                        reason: ConstructionAuditReason::SecondRegistered,
                        detail: format!(
                            "registered alternate `{nc_id}` must never carry `registered = true`"
                        ),
                    });
                }
                if !control_passes_loader_rule(ctrl, gates, None, workspace_root) {
                    findings.push(ConstructionAuditFinding {
                        ka: row.ka.clone(),
                        nc: Some(nc_id.clone()),
                        reason: ConstructionAuditReason::LoaderRuleFailed,
                        detail: format!("registered alternate `{nc_id}` failed loader rule"),
                    });
                }
            }
        }
    }
}

fn normalize_defect_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_space = true;
    for ch in s.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    out.trim().to_owned()
}

fn check_duplicate_and_coinciding(
    row: &ConstructionControlSpecRow,
    seeded: &[&Control],
    findings: &mut Vec<ConstructionAuditFinding>,
) {
    let mut seen_defects: BTreeMap<String, &str> = BTreeMap::new();
    for ctrl in seeded {
        let norm = normalize_defect_text(&ctrl.defect);
        if let Some(first_id) = seen_defects.insert(norm, ctrl.id.as_str()) {
            findings.push(ConstructionAuditFinding {
                ka: row.ka.clone(),
                nc: Some(ctrl.id.clone()),
                reason: ConstructionAuditReason::CoincidingAlternateDuplicate,
                detail: format!(
                    "duplicate defect on {}: `{}` duplicates `{first_id}`",
                    row.ka, ctrl.id
                ),
            });
        }
    }

    // For a coinciding-alternate row, registering a second control whose defect text matches the
    // owner's defect tokens (even with rephrased prose) is rejected as a coinciding duplicate.
    if row.coincides_with_owner && seeded.len() > row.owner_expected_nc_count {
        let mut owner_token_matches: Vec<&str> = Vec::new();
        for ctrl in seeded {
            let lower = ctrl.defect.to_ascii_lowercase();
            let matches_owner = !row.owner_defect_tokens.is_empty()
                && row
                    .owner_defect_tokens
                    .iter()
                    .all(|tok| lower.contains(&tok.to_ascii_lowercase()));
            let alt_norm = normalize_defect_text(&row.alternate_defect);
            let ctrl_norm = normalize_defect_text(&ctrl.defect);
            let matches_alt = !alt_norm.is_empty()
                && (ctrl_norm == alt_norm
                    || ctrl_norm.contains(&alt_norm)
                    || alt_norm.contains(&ctrl_norm));
            if matches_owner || matches_alt {
                owner_token_matches.push(ctrl.id.as_str());
            }
        }
        if owner_token_matches.len() > row.owner_expected_nc_count {
            findings.push(ConstructionAuditFinding {
                ka: row.ka.clone(),
                nc: owner_token_matches.last().map(|s| (*s).to_owned()),
                reason: ConstructionAuditReason::CoincidingAlternateDuplicate,
                detail: format!(
                    "coinciding alternate on {} registered as duplicate record(s) {:?}",
                    row.ka, owner_token_matches
                ),
            });
        }
    }
}

// ============================================================================
// Exact closed-form evaluators for `alternate_values_outside_tolerance` (N38b-29)
// ============================================================================

/// KA-096: Burnside orbit count of four feet × three states under the 4-element symmetry group
/// `C₂ × C₂` (27) versus the alternate quotient by all 24 permutations `S₄` (15), computed by
/// explicit enumeration of all `3⁴ = 81` assignments.
#[must_use]
pub fn ka096_contact_strata_counts() -> (usize, usize) {
    // 4 feet (FL=0, FR=1, RL=2, RR=3), 3 states each -> 81 assignments.
    let mut assignments = Vec::with_capacity(81);
    for a in 0..3u8 {
        for b in 0..3u8 {
            for c in 0..3u8 {
                for d in 0..3u8 {
                    assignments.push([a, b, c, d]);
                }
            }
        }
    }
    // True group: C_2 x C_2 = {id, (01)(23), (02)(13), (03)(12)} (order 4).
    let c2xc2: &[[usize; 4]] = &[[0, 1, 2, 3], [1, 0, 3, 2], [2, 3, 0, 1], [3, 2, 1, 0]];
    let true_orbits = count_orbits(&assignments, c2xc2);

    // Alternate group: S_4 (all 24 permutations of 4 feet).
    let mut s4 = Vec::with_capacity(24);
    for p0 in 0..4 {
        for p1 in 0..4 {
            if p1 == p0 {
                continue;
            }
            for p2 in 0..4 {
                if p2 == p0 || p2 == p1 {
                    continue;
                }
                let p3 = 6 - p0 - p1 - p2;
                s4.push([p0, p1, p2, p3]);
            }
        }
    }
    let alt_orbits = count_orbits(&assignments, &s4);
    (true_orbits, alt_orbits)
}

fn count_orbits<const N: usize>(assignments: &[[u8; N]], perms: &[[usize; N]]) -> usize {
    let mut canon_set = BTreeSet::new();
    for a in assignments {
        let best = perms
            .iter()
            .map(|p| {
                let mut img = [0u8; N];
                for i in 0..N {
                    img[i] = a[p[i]];
                }
                img
            })
            .min()
            .expect("non-empty permutation group");
        canon_set.insert(best);
    }
    canon_set.len()
}

/// KA-125: Orbit count of 6 hexagon slots with 3 types under full dihedral group `D₆` (92)
/// versus rotations only `C₆` (130), verified by explicit enumeration of all `3⁶ = 729` states.
#[must_use]
pub fn ka125_hexagon_orbit_counts() -> (usize, usize) {
    let mut assignments = Vec::with_capacity(729);
    for code in 0..729usize {
        let mut x = code;
        let mut arr = [0u8; 6];
        for slot in &mut arr {
            *slot = (x % 3) as u8;
            x /= 3;
        }
        assignments.push(arr);
    }
    let mut c6 = Vec::with_capacity(6);
    for r in 0..6 {
        let mut p = [0usize; 6];
        for (i, slot) in p.iter_mut().enumerate() {
            *slot = (i + r) % 6;
        }
        c6.push(p);
    }
    let mut d6 = c6.clone();
    for r in 0..6 {
        let mut p = [0usize; 6];
        for (i, slot) in p.iter_mut().enumerate() {
            *slot = (6 + r - i) % 6;
        }
        d6.push(p);
    }
    (
        count_orbits(&assignments, &d6),
        count_orbits(&assignments, &c6),
    )
}

/// KA-126: Wreath product `C₂ ≀ C₂` (order 8) on 2 hubs × `(k=3 types, 2 orientations)` (36 raw
/// assignments): returns `(true_wreath = 6, alt_no_hub_swap = 9, alt_port_breaking_flips = 21)`
/// by explicit enumeration of all 36 assignments.
#[must_use]
pub fn ka126_wreath_orbit_counts(k: u8) -> (usize, usize, usize) {
    let mut states = Vec::with_capacity(usize::from(k) * usize::from(k) * 4);
    for t1 in 0..k {
        for o1 in 0..2u8 {
            for t2 in 0..k {
                for o2 in 0..2u8 {
                    states.push((t1, o1, t2, o2));
                }
            }
        }
    }
    let apply = |st: (u8, u8, u8, u8), swap: bool, f1: u8, f2: u8| -> (u8, u8, u8, u8) {
        let (t1, o1, t2, o2) = st;
        if swap {
            (t2, o2 ^ f1, t1, o1 ^ f2)
        } else {
            (t1, o1 ^ f1, t2, o2 ^ f2)
        }
    };
    let count_for = |elems: &[(bool, u8, u8)]| -> usize {
        let mut reps = BTreeSet::new();
        for &st in &states {
            let best = elems
                .iter()
                .map(|&(s, f1, f2)| apply(st, s, f1, f2))
                .min()
                .expect("non-empty group");
            reps.insert(best);
        }
        reps.len()
    };

    let wreath: Vec<(bool, u8, u8)> = [false, true]
        .into_iter()
        .flat_map(|s| {
            [0u8, 1]
                .into_iter()
                .flat_map(move |f1| [0u8, 1].into_iter().map(move |f2| (s, f1, f2)))
        })
        .collect();
    let no_swap: Vec<(bool, u8, u8)> = wreath.iter().copied().filter(|&(s, _, _)| !s).collect();
    let swap_only = vec![(false, 0, 0), (true, 0, 0)];

    (
        count_for(&wreath),
        count_for(&no_swap),
        count_for(&swap_only),
    )
}

/// KA-140: Multilevel splitting coefficient of variation `sqrt(L*(1 - p0)/(p0*N))` vs alternate
/// with `L` omitted (`sqrt((1 - p0)/(p0*N))`).
#[must_use]
pub fn ka140_splitting_cv(levels: f64, p0: f64, particles: f64, include_levels: bool) -> f64 {
    let l = if include_levels { levels } else { 1.0 };
    (l * (1.0 - p0) / (p0 * particles)).sqrt()
}

/// KA-171: Cost-optimal statistical tolerance allocation for two equal-sensitivity components
/// with cost weights `(k1, k2)` and stack budget `t_stack`: returns `(t1, t2)` for true
/// cube-root scaling (`t_i ∝ k_i^(1/3)`) vs equal-tolerance alternate (`t1 = t2`).
#[must_use]
pub fn ka171_tolerance_allocation(k1: f64, k2: f64, t_stack: f64, equal_alt: bool) -> (f64, f64) {
    if equal_alt {
        let t = t_stack / 2.0_f64.sqrt();
        (t, t)
    } else {
        let w1 = k1.cbrt();
        let w2 = k2.cbrt();
        let scale = t_stack / (w1 * w1 + w2 * w2).sqrt();
        (w1 * scale, w2 * scale)
    }
}

// ============================================================================
// Strict TOML parsing helpers
// ============================================================================

fn require_nonneg_usize(
    fields: &mut Fields,
    key: &str,
    ctx: &str,
    file: &str,
) -> Result<usize, ConstructionControlsError> {
    let raw = fields.require_int(key).map_err(|e| {
        ConstructionControlsError::new("parse_construction_controls", format!("{file}: {ctx}: {e}"))
    })?;
    usize::try_from(raw).map_err(|_| {
        ConstructionControlsError::new(
            "parse_construction_controls",
            format!("{file}: {ctx}.{key} must be non-negative, got {raw}"),
        )
    })
}

fn parse_totals(
    tbl: toml::Table,
    file: &str,
) -> Result<ConstructionControlsTotals, ConstructionControlsError> {
    let mut f = Fields::new(tbl, "totals");
    let rows = require_nonneg_usize(&mut f, "rows", "totals", file).map_err(|e| f.fail(e))?;
    let part1_rows =
        require_nonneg_usize(&mut f, "part1_rows", "totals", file).map_err(|e| f.fail(e))?;
    let part2_3_rows =
        require_nonneg_usize(&mut f, "part2_3_rows", "totals", file).map_err(|e| f.fail(e))?;
    let coinciding_part1 =
        require_nonneg_usize(&mut f, "coinciding_part1", "totals", file).map_err(|e| f.fail(e))?;
    let coinciding_part2_3 = require_nonneg_usize(&mut f, "coinciding_part2_3", "totals", file)
        .map_err(|e| f.fail(e))?;
    let differing_part1 =
        require_nonneg_usize(&mut f, "differing_part1", "totals", file).map_err(|e| f.fail(e))?;
    let differing_part2_3 =
        require_nonneg_usize(&mut f, "differing_part2_3", "totals", file).map_err(|e| f.fail(e))?;
    let differing_total =
        require_nonneg_usize(&mut f, "differing_total", "totals", file).map_err(|e| f.fail(e))?;
    f.finish().map_err(|e| {
        ConstructionControlsError::new("parse_construction_controls", format!("{file}: {e}"))
    })?;
    Ok(ConstructionControlsTotals {
        rows,
        part1_rows,
        part2_3_rows,
        coinciding_part1,
        coinciding_part2_3,
        differing_part1,
        differing_part2_3,
        differing_total,
    })
}

fn parse_spec_row(
    tbl: toml::Table,
    idx: usize,
    file: &str,
) -> Result<ConstructionControlSpecRow, ConstructionControlsError> {
    let ctx = format!("row[{idx}]");
    let mut f = Fields::new(tbl, ctx.clone());
    let ka = f.require_str("ka").map_err(|e| {
        ConstructionControlsError::new("parse_construction_controls", format!("{file}: {e}"))
    })?;
    if ka_number(&ka).is_none() {
        return Err(f.fail(ConstructionControlsError::new(
            "parse_construction_controls",
            format!("{file}: {ctx}.ka invalid KA id `{ka}`"),
        )));
    }
    let part = f.require_str("part").map_err(|e| {
        ConstructionControlsError::new("parse_construction_controls", format!("{file}: {e}"))
    })?;
    let construction = f.require_str("construction").map_err(|e| {
        ConstructionControlsError::new("parse_construction_controls", format!("{file}: {e}"))
    })?;
    let owner_bead = f.require_str("owner_bead").map_err(|e| {
        ConstructionControlsError::new("parse_construction_controls", format!("{file}: {e}"))
    })?;
    let owner_milestone = f.require_str("owner_milestone").map_err(|e| {
        ConstructionControlsError::new("parse_construction_controls", format!("{file}: {e}"))
    })?;
    let owner_control = f.require_str("owner_control").map_err(|e| {
        ConstructionControlsError::new("parse_construction_controls", format!("{file}: {e}"))
    })?;
    let raw_tokens = f.require_array("owner_defect_tokens").map_err(|e| {
        ConstructionControlsError::new("parse_construction_controls", format!("{file}: {e}"))
    })?;
    let mut owner_defect_tokens = Vec::with_capacity(raw_tokens.len());
    for (tidx, sp) in raw_tokens.into_iter().enumerate() {
        let TomlValue::Str(s) = sp.value else {
            return Err(f.fail(ConstructionControlsError::new(
                "parse_construction_controls",
                format!("{file}: {ctx}.owner_defect_tokens[{tidx}] expected string"),
            )));
        };
        owner_defect_tokens.push(s);
    }
    let owner_expected_nc_count =
        require_nonneg_usize(&mut f, "owner_expected_nc_count", &ctx, file)
            .map_err(|e| f.fail(e))?;
    let alternate_kind = f.require_str("alternate_kind").map_err(|e| {
        ConstructionControlsError::new("parse_construction_controls", format!("{file}: {e}"))
    })?;
    let alternate_defect = f.require_str("alternate_defect").map_err(|e| {
        ConstructionControlsError::new("parse_construction_controls", format!("{file}: {e}"))
    })?;
    let coincides_with_owner = f.require_bool("coincides_with_owner").map_err(|e| {
        ConstructionControlsError::new("parse_construction_controls", format!("{file}: {e}"))
    })?;
    let disp_raw = f.require_str("disposition").map_err(|e| {
        ConstructionControlsError::new("parse_construction_controls", format!("{file}: {e}"))
    })?;
    let Some(disposition) = ConstructionAlternateDisposition::parse(&disp_raw) else {
        return Err(f.fail(ConstructionControlsError::new(
            "parse_construction_controls",
            format!("{file}: {ctx}.disposition unknown value `{disp_raw}`"),
        )));
    };
    let alternate_nc = f.opt_str("alternate_nc").map_err(|e| {
        ConstructionControlsError::new("parse_construction_controls", format!("{file}: {e}"))
    })?;
    let date = f.require_str("date").map_err(|e| {
        ConstructionControlsError::new("parse_construction_controls", format!("{file}: {e}"))
    })?;
    let note = f.require_str("note").map_err(|e| {
        ConstructionControlsError::new("parse_construction_controls", format!("{file}: {e}"))
    })?;
    f.finish().map_err(|e| {
        ConstructionControlsError::new("parse_construction_controls", format!("{file}: {e}"))
    })?;
    Ok(ConstructionControlSpecRow {
        ka,
        part,
        construction,
        owner_bead,
        owner_milestone,
        owner_control,
        owner_defect_tokens,
        owner_expected_nc_count,
        alternate_kind,
        alternate_defect,
        coincides_with_owner,
        disposition,
        alternate_nc,
        date,
        note,
    })
}

fn is_valid_iso_date(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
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
    (2020..=2100).contains(&year) && (1..=12).contains(&month) && (1..=31).contains(&day)
}
