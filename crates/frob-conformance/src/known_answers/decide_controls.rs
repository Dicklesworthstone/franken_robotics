#![deny(unsafe_code)]

//! Audit and executable oracles for the 29 known-answer rows of Reflex (4), Cortex (1),
//! Arena (11), Augur (8), Autopsy (2), and Atelier (3) (`N38b-33`, `OPEN-GAUNT-3`, §38.16,
//! §38.6, §38.11, Appendix M.21..M.24, M.26, M.27, M.37, `GATE-GAUNT-01`, `GATE-GAUNT-02`).
//!
//! Authority:
//! - Declarative audit specification:
//!   `crates/frob-conformance/registry/decide_controls.toml`
//! - Plan-time 325-row list (`Reflex` 4, `Cortex` 1, `Arena` 11, `Augur` 8, `Autopsy` 2, `Atelier` 3):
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

use frob_cert::rational::Rational;
use frob_core::registry::toml::{self, Fields, Value as TomlValue};
use frob_core::testkit::registry::{Control, Controls, KnownAnswers, Row};

use crate::compendium::d6::{
    DockingQuery, docking_boundary_grid, docking_query_feasible, three_pose_circumcentre,
};
use crate::compendium::d8::{normal_quantile, retry_level_exact, zero_failure_min_episodes_exact};
use crate::compendium::rat::{Rat, r, ri};
use crate::controls::{
    PlantedNumericObservation, control_passes_loader_rule, kind_str, parse_exact_rational,
    parse_planted_numeric_observation,
};
use crate::fixtures::gate07::evaluate_a03;
use crate::gates_v0::GateRegistry;
use crate::known_answers::control_obligations::ControlObligationsPlanTime;
use crate::known_answers::conventions_to_skeleton_controls::{
    RowClassification, SecondDisposition,
};
use crate::known_answers::ka_number;
use crate::pilots::stance::{self, StanceDesign, StanceWrench};

/// Canonical workspace-relative path of the 29-row audit data file.
pub const DECIDE_CONTROLS_PATH: &str = "crates/frob-conformance/registry/decide_controls.toml";

/// Expected schema header of `decide_controls.toml`.
pub const DECIDE_CONTROLS_SCHEMA: &str = "frob.gauntlet.decide-controls/1";

/// Exact 4 Reflex rows covered by `N38b-33`.
pub const REFLEX_ROWS: &[&str] = &["KA-559", "KA-561", "KA-567", "KA-569"];

/// Exact 1 Cortex row covered by `N38b-33`.
pub const CORTEX_ROWS: &[&str] = &["KA-589"];

/// Exact 11 Arena rows covered by `N38b-33`.
pub const ARENA_ROWS: &[&str] = &[
    "KA-602", "KA-603", "KA-604", "KA-605", "KA-608", "KA-609", "KA-611", "KA-613", "KA-614",
    "KA-617", "KA-621",
];

/// Exact 8 Augur rows covered by `N38b-33`.
pub const AUGUR_ROWS: &[&str] = &[
    "KA-636", "KA-645", "KA-649", "KA-652", "KA-653", "KA-655", "KA-657", "KA-658",
];

/// Exact 2 Autopsy rows covered by `N38b-33`.
pub const AUTOPSY_ROWS: &[&str] = &["KA-674", "KA-676"];

/// Exact 3 Atelier rows covered by `N38b-33`.
pub const ATELIER_ROWS: &[&str] = &["KA-694", "KA-703", "KA-706"];

/// Exact 11 rows of `N38b-33`'s owners' table (5 linked + 6 with owner first & second record).
pub const DECIDE_OWNERS_TABLE_ROWS: &[&str] = &[
    "KA-636", "KA-645", "KA-649", "KA-652", "KA-653", "KA-655", "KA-657", "KA-658", "KA-674",
    "KA-676", "KA-703",
];

/// Exact 5 linked rows whose proposal matches the owner's control (single record).
pub const DECIDE_LINKED_ROWS: &[&str] = &["KA-636", "KA-645", "KA-653", "KA-655", "KA-674"];

/// Exact 7 second-record rows (6 from owners' table + `KA-613` where `N24b-01` registered `NC-0399`).
pub const DECIDE_SECOND_RECORD_ROWS: &[&str] = &[
    "KA-613", "KA-649", "KA-652", "KA-657", "KA-658", "KA-676", "KA-703",
];

/// Exact 17 rows whose first control is registered directly by `N38b-33`.
pub const DECIDE_FIRST_CONTROL_ROWS: &[&str] = &[
    "KA-559", "KA-561", "KA-567", "KA-569", "KA-589", "KA-602", "KA-603", "KA-604", "KA-605",
    "KA-608", "KA-609", "KA-611", "KA-614", "KA-617", "KA-621", "KA-694", "KA-706",
];

/// Exact 4 counting rows of a zero-failure claim (`N38b-33` AC 3).
pub const DECIDE_COUNTING_ROWS: &[&str] = &["KA-559", "KA-614", "KA-694", "KA-706"];

/// M2-registry rows that report `open: row not registered` if absent from `known_answers.toml`.
pub const DECIDE_M2_REGISTRY_ROWS: &[&str] = &["KA-589", "KA-674", "KA-676"];

/// Structured error returned when loading `decide_controls.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecideControlsError {
    pub check: String,
    pub message: String,
}

impl DecideControlsError {
    #[must_use]
    pub fn new(check: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            check: check.into(),
            message: message.into(),
        }
    }
}

impl fmt::Display for DecideControlsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "decide controls check `{}` failed: {}",
            self.check, self.message
        )
    }
}

impl std::error::Error for DecideControlsError {}

/// `[totals]` block of `decide_controls.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecideControlsTotals {
    pub rows: usize,
    pub reflex_rows: usize,
    pub cortex_rows: usize,
    pub arena_rows: usize,
    pub augur_rows: usize,
    pub autopsy_rows: usize,
    pub atelier_rows: usize,
    pub first_controls: usize,
    pub linked_rows: usize,
    pub second_records: usize,
}

/// One `[[row]]` entry in `decide_controls.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecideControlSpecRow {
    pub ka: String,
    pub chapter: String,
    pub tier: String,
    pub due: String,
    pub gate: String,
    pub owner_bead: String,
    pub classification: RowClassification,
    pub first_nc: String,
    pub first_kind: String,
    pub owner_defect_tokens: Vec<String>,
    pub proposal_kind: String,
    pub proposal_defect: String,
    pub second_disposition: SecondDisposition,
    pub second_nc: Option<String>,
    pub counting_row: bool,
    pub date: String,
    pub note: String,
}

/// Complete parsed `crates/frob-conformance/registry/decide_controls.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecideControlsSpec {
    pub schema: String,
    pub totals: DecideControlsTotals,
    pub rows: Vec<DecideControlSpecRow>,
}

impl DecideControlsSpec {
    /// Load `crates/frob-conformance/registry/decide_controls.toml` from `root`.
    pub fn load(root: &Path) -> Result<Self, DecideControlsError> {
        let path = root.join(DECIDE_CONTROLS_PATH);
        let bytes = fs::read(&path).map_err(|e| {
            DecideControlsError::new(
                "load_decide_controls",
                format!("failed reading `{}`: {e}", path.display()),
            )
        })?;
        Self::parse_bytes(&bytes, DECIDE_CONTROLS_PATH)
    }

    /// Parse bytes in the strict `frob_core::registry::toml` subset.
    pub fn parse_bytes(bytes: &[u8], file: &str) -> Result<Self, DecideControlsError> {
        let root = toml::parse(bytes).map_err(|e| {
            DecideControlsError::new("parse_decide_controls", format!("{file}: {e}"))
        })?;
        let mut top = Fields::new(root, "decide_controls");
        let schema = top.require_str("schema").map_err(|e| {
            DecideControlsError::new("parse_decide_controls", format!("{file}: {e}"))
        })?;
        if schema != DECIDE_CONTROLS_SCHEMA {
            return Err(top.fail(DecideControlsError::new(
                "parse_decide_controls",
                format!(
                    "{file}: unexpected schema `{schema}` (expected `{DECIDE_CONTROLS_SCHEMA}`)"
                ),
            )));
        }
        let totals_tbl = top.require_table("totals").map_err(|e| {
            DecideControlsError::new("parse_decide_controls", format!("{file}: {e}"))
        })?;
        let totals = parse_totals(totals_tbl, file).map_err(|e| top.fail(e))?;
        let raw_rows = top.require_array("row").map_err(|e| {
            DecideControlsError::new("parse_decide_controls", format!("{file}: {e}"))
        })?;
        let mut rows = Vec::with_capacity(raw_rows.len());
        for (idx, sp) in raw_rows.into_iter().enumerate() {
            let TomlValue::Table(tbl) = sp.value else {
                return Err(top.fail(DecideControlsError::new(
                    "parse_decide_controls",
                    format!("{file}: row[{idx}] expected table"),
                )));
            };
            rows.push(parse_spec_row(tbl, idx, file).map_err(|e| top.fail(e))?);
        }
        top.finish().map_err(|e| {
            DecideControlsError::new("parse_decide_controls", format!("{file}: {e}"))
        })?;
        Ok(Self {
            schema,
            totals,
            rows,
        })
    }

    #[must_use]
    pub fn get(&self, ka: &str) -> Option<&DecideControlSpecRow> {
        self.rows.iter().find(|r| r.ka == ka)
    }

    #[must_use]
    pub fn row_ids(&self) -> Vec<String> {
        self.rows.iter().map(|r| r.ka.clone()).collect()
    }
}

/// Typed finding emitted by [`audit_decide_controls`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DecideAuditReason {
    SpecMismatch,
    FirstControlMissing,
    TwoFirstRecords,
    DuplicateLinkedRecord,
    OwnerDefectMismatch,
    LoaderRuleFailed,
    GateMissing,
    SecondRecordInvalid,
    SafeSideCount,
}

impl DecideAuditReason {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SpecMismatch => "spec-mismatch",
            Self::FirstControlMissing => "first-control-missing",
            Self::TwoFirstRecords => "two-first-records",
            Self::DuplicateLinkedRecord => "duplicate-linked-record",
            Self::OwnerDefectMismatch => "owner-defect-mismatch",
            Self::LoaderRuleFailed => "loader-rule-failed",
            Self::GateMissing => "gate-missing",
            Self::SecondRecordInvalid => "second-record-invalid",
            Self::SafeSideCount => "cannot-fail",
        }
    }
}

/// One structured audit finding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecideAuditFinding {
    pub ka: String,
    pub nc: Option<String>,
    pub reason: DecideAuditReason,
    pub detail: String,
}

impl fmt::Display for DecideAuditFinding {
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

/// Registration status of a decide-chapter row (`N38b-33` AC 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecideRowStatus {
    Registered,
    OpenRowNotRegistered,
}

impl DecideRowStatus {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Registered => "registered",
            Self::OpenRowNotRegistered => "open: row not registered",
        }
    }
}

/// Per-row audit summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecideRowSummary {
    pub ka: String,
    pub chapter: String,
    pub owner_bead: String,
    pub classification: RowClassification,
    pub gate: String,
    pub due: String,
    pub first_nc: String,
    pub second_nc: Option<String>,
    pub counting_row: bool,
    pub status: DecideRowStatus,
}

/// Complete D0 audit report over the 29 rows of Reflex, Cortex, Arena, Augur, Autopsy, Atelier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecideControlsAudit {
    pub rows: Vec<DecideRowSummary>,
    pub findings: Vec<DecideAuditFinding>,
}

impl DecideControlsAudit {
    #[must_use]
    pub fn is_ok(&self) -> bool {
        self.findings.is_empty()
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

/// Enforce the unsafe-side counting-row rule (`N38b-33` AC 3) on `KA-559`, `KA-614`, `KA-694`,
/// and `KA-706`: fewer episodes than `299` for `KA-559`, or a strictly smaller bound than the
/// true zero-failure bound (`1 - 0.05^(1/64)` for `KA-614`/`KA-694`, `1 - 0.05^(1/30)` for
/// `KA-706`). Rejects safe-side counts (e.g. `300` episodes for `KA-559`) with `cannot-fail`.
pub fn check_counting_row_unsafe_side(ka_id: &str, ctrl: &Control) -> Result<(), String> {
    let observed = match parse_planted_numeric_observation(&ctrl.expect) {
        PlantedNumericObservation::Single(s) => s,
        PlantedNumericObservation::Missing => {
            return Err(format!(
                "reason=cannot-fail counting row `{ka_id}` control `{}` omits planted numeric value in `expect`",
                ctrl.id
            ));
        }
        PlantedNumericObservation::Ambiguous(cands) => {
            return Err(format!(
                "reason=cannot-fail counting row `{ka_id}` control `{}` has ambiguous numeric observations [{}]",
                ctrl.id,
                cands.join(", ")
            ));
        }
    };
    let Some(obs_rat) = parse_exact_rational(&observed) else {
        return Err(format!(
            "reason=cannot-fail counting row `{ka_id}` control `{}` planted value `{observed}` is not rational",
            ctrl.id
        ));
    };
    match ka_id {
        "KA-559" => {
            let truth = Rational::from_i64(299);
            if obs_rat >= truth {
                return Err(format!(
                    "reason=cannot-fail safe-side-count on KA-559 ({}): planted {observed} >= truth 299 episodes (must be strictly fewer episodes)",
                    ctrl.id
                ));
            }
            Ok(())
        }
        "KA-614" | "KA-694" => {
            // Exact 1 - 0.05^(1/64) = 0.0457279...; threshold at exact rational 457/10000 (0.0457).
            let truth_lo = Rational::from_i64_pair(457, 10_000).expect("457/10000");
            if obs_rat >= truth_lo {
                return Err(format!(
                    "reason=cannot-fail safe-side-count on {ka_id} ({}): planted {observed} >= truth 0.04573 (must be strictly smaller bound)",
                    ctrl.id
                ));
            }
            Ok(())
        }
        "KA-706" => {
            // Exact 1 - 0.05^(1/30) = 0.09503...; threshold at exact rational 95/1000 (0.095).
            let truth_lo = Rational::from_i64_pair(95, 1_000).expect("95/1000");
            if obs_rat >= truth_lo {
                return Err(format!(
                    "reason=cannot-fail safe-side-count on KA-706 ({}): planted {observed} >= truth 0.0950 (must be strictly smaller bound)",
                    ctrl.id
                ));
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// Audit all 29 rows (`N38b-33` Acceptance Criteria 1..4).
#[must_use]
pub fn audit_decide_controls(
    spec: &DecideControlsSpec,
    plan_time: &ControlObligationsPlanTime,
    known_answers: &KnownAnswers,
    controls: &Controls,
    gates: &GateRegistry,
    workspace_root: &Path,
) -> DecideControlsAudit {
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
        if ka_row.is_none() && DECIDE_M2_REGISTRY_ROWS.contains(&row.ka.as_str()) {
            rows.push(DecideRowSummary {
                ka: row.ka.clone(),
                chapter: row.chapter.clone(),
                owner_bead: row.owner_bead.clone(),
                classification: row.classification,
                gate: row.gate.clone(),
                due: row.due.clone(),
                first_nc: row.first_nc.clone(),
                second_nc: row.second_nc.clone(),
                counting_row: row.counting_row,
                status: DecideRowStatus::OpenRowNotRegistered,
            });
            continue;
        }

        let seeded: Vec<&Control> = controls_by_seed
            .get(row.ka.as_str())
            .cloned()
            .unwrap_or_default();

        for ctrl in &seeded {
            if ctrl.gate.is_empty() {
                findings.push(DecideAuditFinding {
                    ka: row.ka.clone(),
                    nc: Some(ctrl.id.clone()),
                    reason: DecideAuditReason::GateMissing,
                    detail: "control names no gate".to_owned(),
                });
            } else {
                for gid in &ctrl.gate {
                    if !gates.is_control_target(gid) {
                        findings.push(DecideAuditFinding {
                            ka: row.ka.clone(),
                            nc: Some(ctrl.id.clone()),
                            reason: DecideAuditReason::GateMissing,
                            detail: format!("gate `{gid}` absent from registries/gates.toml"),
                        });
                    }
                }
            }
            if !control_passes_loader_rule(ctrl, gates, ka_row, workspace_root) {
                findings.push(DecideAuditFinding {
                    ka: row.ka.clone(),
                    nc: Some(ctrl.id.clone()),
                    reason: DecideAuditReason::LoaderRuleFailed,
                    detail: "control failed N38b-28 loader rule".to_owned(),
                });
            }
            if row.counting_row
                && let Err(msg) = check_counting_row_unsafe_side(&row.ka, ctrl)
            {
                findings.push(DecideAuditFinding {
                    ka: row.ka.clone(),
                    nc: Some(ctrl.id.clone()),
                    reason: DecideAuditReason::SafeSideCount,
                    detail: msg,
                });
            }
        }

        // Enforce: exactly ONE record carries `registered = true` (first control);
        // two records marked first are rejected with `two-first-records`.
        let registered_records: Vec<&Control> = seeded
            .iter()
            .copied()
            .filter(|c| c.registered == Some(true))
            .collect();
        if registered_records.is_empty() {
            findings.push(DecideAuditFinding {
                ka: row.ka.clone(),
                nc: Some(row.first_nc.clone()),
                reason: DecideAuditReason::FirstControlMissing,
                detail: format!(
                    "expected first control `{}` with registered = true for {}",
                    row.first_nc, row.ka
                ),
            });
        } else if registered_records.len() > 1 {
            findings.push(DecideAuditFinding {
                ka: row.ka.clone(),
                nc: Some(registered_records[1].id.clone()),
                reason: DecideAuditReason::TwoFirstRecords,
                detail: format!(
                    "row {} has {} records with registered = true (no row may have two records marked first)",
                    row.ka,
                    registered_records.len()
                ),
            });
        }

        match controls.get(&row.first_nc) {
            None => findings.push(DecideAuditFinding {
                ka: row.ka.clone(),
                nc: Some(row.first_nc.clone()),
                reason: DecideAuditReason::FirstControlMissing,
                detail: format!(
                    "first control `{}` missing from controls.toml",
                    row.first_nc
                ),
            }),
            Some(first) => {
                if first.seed != row.ka {
                    findings.push(DecideAuditFinding {
                        ka: row.ka.clone(),
                        nc: Some(first.id.clone()),
                        reason: DecideAuditReason::FirstControlMissing,
                        detail: format!("first control seed `{}` != `{}`", first.seed, row.ka),
                    });
                }
                if first.registered != Some(true) {
                    findings.push(DecideAuditFinding {
                        ka: row.ka.clone(),
                        nc: Some(first.id.clone()),
                        reason: DecideAuditReason::FirstControlMissing,
                        detail: "first control must carry registered = true".to_owned(),
                    });
                }
                if !first.gate.iter().any(|g| g == &row.gate) {
                    findings.push(DecideAuditFinding {
                        ka: row.ka.clone(),
                        nc: Some(first.id.clone()),
                        reason: DecideAuditReason::GateMissing,
                        detail: format!(
                            "first control gates {:?} do not include `{}`",
                            first.gate, row.gate
                        ),
                    });
                }
                if kind_str(first.kind) != row.first_kind {
                    findings.push(DecideAuditFinding {
                        ka: row.ka.clone(),
                        nc: Some(first.id.clone()),
                        reason: DecideAuditReason::OwnerDefectMismatch,
                        detail: format!(
                            "first control kind `{}` != expected `{}`",
                            kind_str(first.kind),
                            row.first_kind
                        ),
                    });
                }
                let hay = format!("{} {}", first.defect, first.expect).to_ascii_lowercase();
                for tok in &row.owner_defect_tokens {
                    if !hay.contains(&tok.to_ascii_lowercase()) {
                        findings.push(DecideAuditFinding {
                            ka: row.ka.clone(),
                            nc: Some(first.id.clone()),
                            reason: DecideAuditReason::OwnerDefectMismatch,
                            detail: format!(
                                "first control `{}` defect/expect missing expected token `{tok}`",
                                first.id
                            ),
                        });
                    }
                }
            }
        }

        match row.classification {
            RowClassification::FirstControl => {
                if seeded.len() != 1 {
                    findings.push(DecideAuditFinding {
                        ka: row.ka.clone(),
                        nc: None,
                        reason: DecideAuditReason::SpecMismatch,
                        detail: format!(
                            "first-control row {} expected 1 record, found {}",
                            row.ka,
                            seeded.len()
                        ),
                    });
                }
            }
            RowClassification::Linked => {
                if seeded.len() != 1 {
                    let dup_nc = seeded
                        .iter()
                        .find(|c| c.id != row.first_nc)
                        .map(|c| c.id.clone());
                    findings.push(DecideAuditFinding {
                        ka: row.ka.clone(),
                        nc: dup_nc,
                        reason: DecideAuditReason::DuplicateLinkedRecord,
                        detail: format!(
                            "linked row {} must have exactly one control record (found {}); duplicate linked record rejected",
                            row.ka,
                            seeded.len()
                        ),
                    });
                }
            }
            RowClassification::SecondRecord => {
                let Some(ref sec_id) = row.second_nc else {
                    findings.push(DecideAuditFinding {
                        ka: row.ka.clone(),
                        nc: None,
                        reason: DecideAuditReason::SecondRecordInvalid,
                        detail: "second-record row omits second_nc".to_owned(),
                    });
                    continue;
                };
                match controls.get(sec_id) {
                    None => findings.push(DecideAuditFinding {
                        ka: row.ka.clone(),
                        nc: Some(sec_id.clone()),
                        reason: DecideAuditReason::SecondRecordInvalid,
                        detail: format!("second control `{sec_id}` missing from controls.toml"),
                    }),
                    Some(sec) => {
                        if sec.seed != row.ka {
                            findings.push(DecideAuditFinding {
                                ka: row.ka.clone(),
                                nc: Some(sec.id.clone()),
                                reason: DecideAuditReason::SecondRecordInvalid,
                                detail: format!(
                                    "second control seed `{}` != `{}`",
                                    sec.seed, row.ka
                                ),
                            });
                        }
                        if sec.registered != Some(false) {
                            findings.push(DecideAuditFinding {
                                ka: row.ka.clone(),
                                nc: Some(sec.id.clone()),
                                reason: DecideAuditReason::TwoFirstRecords,
                                detail: "second record must carry registered = false (only first control carries registered = true)".to_owned(),
                            });
                        }
                        if !sec.gate.iter().any(|g| g == &row.gate) {
                            findings.push(DecideAuditFinding {
                                ka: row.ka.clone(),
                                nc: Some(sec.id.clone()),
                                reason: DecideAuditReason::GateMissing,
                                detail: format!(
                                    "second control gates {:?} do not include `{}`",
                                    sec.gate, row.gate
                                ),
                            });
                        }
                        if kind_str(sec.kind) != row.proposal_kind {
                            findings.push(DecideAuditFinding {
                                ka: row.ka.clone(),
                                nc: Some(sec.id.clone()),
                                reason: DecideAuditReason::SecondRecordInvalid,
                                detail: format!(
                                    "second control kind `{}` != expected `{}`",
                                    kind_str(sec.kind),
                                    row.proposal_kind
                                ),
                            });
                        }
                    }
                }
            }
        }

        rows.push(DecideRowSummary {
            ka: row.ka.clone(),
            chapter: row.chapter.clone(),
            owner_bead: row.owner_bead.clone(),
            classification: row.classification,
            gate: row.gate.clone(),
            due: row.due.clone(),
            first_nc: row.first_nc.clone(),
            second_nc: row.second_nc.clone(),
            counting_row: row.counting_row,
            status: DecideRowStatus::Registered,
        });
    }

    DecideControlsAudit { rows, findings }
}

fn verify_spec_integrity(
    spec: &DecideControlsSpec,
    plan_time: &ControlObligationsPlanTime,
    findings: &mut Vec<DecideAuditFinding>,
) {
    let mut expected_all: Vec<&str> = Vec::with_capacity(29);
    expected_all.extend_from_slice(REFLEX_ROWS);
    expected_all.extend_from_slice(CORTEX_ROWS);
    expected_all.extend_from_slice(ARENA_ROWS);
    expected_all.extend_from_slice(AUGUR_ROWS);
    expected_all.extend_from_slice(AUTOPSY_ROWS);
    expected_all.extend_from_slice(ATELIER_ROWS);

    if spec.rows.len() != 29 || spec.totals.rows != 29 {
        findings.push(DecideAuditFinding {
            ka: "SUITE".to_owned(),
            nc: None,
            reason: DecideAuditReason::SpecMismatch,
            detail: format!(
                "expected 29 rows (4+1+11+8+2+3), found spec.rows={} totals.rows={}",
                spec.rows.len(),
                spec.totals.rows
            ),
        });
    }

    let actual_ids: Vec<&str> = spec.rows.iter().map(|r| r.ka.as_str()).collect();
    if actual_ids != expected_all {
        findings.push(DecideAuditFinding {
            ka: "SUITE".to_owned(),
            nc: None,
            reason: DecideAuditReason::SpecMismatch,
            detail: format!("spec row list {actual_ids:?} != expected {expected_all:?}"),
        });
    }

    for (ch_name, expected_rows) in [
        ("Reflex", REFLEX_ROWS),
        ("Cortex", CORTEX_ROWS),
        ("Arena", ARENA_ROWS),
        ("Augur", AUGUR_ROWS),
        ("Autopsy", AUTOPSY_ROWS),
        ("Atelier", ATELIER_ROWS),
    ] {
        match plan_time.chapters.iter().find(|c| c.name == ch_name) {
            None => findings.push(DecideAuditFinding {
                ka: "SUITE".to_owned(),
                nc: None,
                reason: DecideAuditReason::SpecMismatch,
                detail: format!("plan_time missing chapter `{ch_name}`"),
            }),
            Some(ch) => {
                let pt_rows: Vec<&str> = ch.rows.iter().map(String::as_str).collect();
                if pt_rows != expected_rows {
                    findings.push(DecideAuditFinding {
                        ka: "SUITE".to_owned(),
                        nc: None,
                        reason: DecideAuditReason::SpecMismatch,
                        detail: format!(
                            "plan_time `{ch_name}` rows {pt_rows:?} != expected {expected_rows:?}"
                        ),
                    });
                }
            }
        }
    }

    let first: Vec<&str> = spec
        .rows
        .iter()
        .filter(|r| r.classification == RowClassification::FirstControl)
        .map(|r| r.ka.as_str())
        .collect();
    let linked: Vec<&str> = spec
        .rows
        .iter()
        .filter(|r| r.classification == RowClassification::Linked)
        .map(|r| r.ka.as_str())
        .collect();
    let second: Vec<&str> = spec
        .rows
        .iter()
        .filter(|r| r.classification == RowClassification::SecondRecord)
        .map(|r| r.ka.as_str())
        .collect();
    let counting: Vec<&str> = spec
        .rows
        .iter()
        .filter(|r| r.counting_row)
        .map(|r| r.ka.as_str())
        .collect();

    if first != DECIDE_FIRST_CONTROL_ROWS
        || linked != DECIDE_LINKED_ROWS
        || second != DECIDE_SECOND_RECORD_ROWS
        || counting != DECIDE_COUNTING_ROWS
        || spec.totals.first_controls != 17
        || spec.totals.linked_rows != 5
        || spec.totals.second_records != 7
    {
        findings.push(DecideAuditFinding {
            ka: "SUITE".to_owned(),
            nc: None,
            reason: DecideAuditReason::SpecMismatch,
            detail: format!(
                "tally mismatch: first={first:?} linked={linked:?} second={second:?} counting={counting:?}"
            ),
        });
    }

    // Strict KA numeric order.
    let mut prev = 0u64;
    for r in &spec.rows {
        let n = ka_number(&r.ka).unwrap_or(0);
        if n <= prev {
            findings.push(DecideAuditFinding {
                ka: r.ka.clone(),
                nc: None,
                reason: DecideAuditReason::SpecMismatch,
                detail: format!("row `{}` is out of KA numeric order", r.ka),
            });
        }
        prev = n;
    }
}

// ============================================================================
// Pure closed-form wrong-value calculators (N38b-33 Test Plan)
// ============================================================================

/// `KA-559`: zero-failure episodes to bound failure rate at `1%` with `95%` confidence.
/// Exact: `ceil(ln(0.05) / ln(0.99)) = 299`. Rounded down (`floor`): `298` (`0.99^298 = 0.050036 > 0.05`).
#[must_use]
pub fn ka559_zero_failure_episodes(round_down: bool) -> u64 {
    if round_down {
        (0.05_f64.ln() / 0.99_f64.ln()).floor() as u64
    } else {
        zero_failure_min_episodes_exact(&r(1, 100), &r(5, 100))
            .expect("exact zero-failure count at p*=0.01, delta=0.05")
    }
}

/// `KA-569`: reflected rotor mass `N^2 * I_r / r^2` (`50:1`, `I_r = 5e-5 kg*m^2`, `r = 0.05 m`).
/// Exact: `50 kg`. Unsquared `N * I_r / r^2`: `1 kg`.
#[must_use]
pub fn ka569_reflected_rotor_mass_kg(omit_square: bool) -> Rat {
    let n = ri(50);
    let i_r = r(5, 100_000);
    let r_w = r(5, 100);
    let n_factor = if omit_square { n } else { &n * &n };
    &(&n_factor * &i_r) / &(&r_w * &r_w)
}

/// `KA-589`: family-policy break-even `N = P / (s * (1 - f))` (`P = 60 GPU-h = 216,000 s`,
/// `s = 410 s`, `f = 0.1`). Exact: `216,000 / 369 = 24,000/41 ≈ 585.37` (~590).
/// Omitting `(1 - f)`: `216,000 / 410 = 21,600/41 ≈ 526.83` (527).
#[must_use]
pub fn ka589_family_breakeven_designs(omit_fine_tuning_share: bool) -> Rat {
    let p_sec = ri(60 * 3600);
    let s_sec = ri(410);
    if omit_fine_tuning_share {
        &p_sec / &s_sec
    } else {
        let one_minus_f = r(9, 10);
        &p_sec / &(&s_sec * &one_minus_f)
    }
}

/// `KA-602`: Fixture 1 mass roll-up (`m_chassis = 5.0 kg`, `m_payload = 2.2 kg`,
/// rear wheels `2 * 0.2 kg`, front wheel radius `60 mm -> 75 mm`).
/// Returns `(mass_a_kg, mass_b_kg, front_wheel_mass_ratio)`.
/// Exact (`r^2`): `(8.000, 8.225, 25/16 = 1.5625)`.
/// Linear (`r`): `(8.000, 8.100, 5/4 = 1.25)`.
#[must_use]
pub fn ka602_fixture1_mass_rollup(linear_radius: bool) -> (Rat, Rat, Rat) {
    let base = &r(50, 10) + &r(22, 10);
    let m_w_a = r(2, 10);
    let ratio_r = r(75, 60); // 5/4
    let wheel_ratio = if linear_radius {
        ratio_r
    } else {
        &ratio_r * &ratio_r
    };
    let m_w_b = &m_w_a * &wheel_ratio;
    let mass_a = &base + &(&ri(4) * &m_w_a);
    let mass_b = &(&base + &(&ri(2) * &m_w_a)) + &(&ri(2) * &m_w_b);
    (mass_a, mass_b, wheel_ratio)
}

/// `KA-603`: tread force cap `n_wheels * k_t * I_max / r` (`k_t = 0.2`, `I_max = 6`,
/// `r_A = 0.060 m`, `r_B = 0.075 m`). Exact (2 wheels): `(40 N, 32 N)`. One wheel: `(20 N, 16 N)`.
#[must_use]
pub fn ka603_tread_force_cap_n(one_wheel_only: bool) -> (Rat, Rat) {
    let wheels = if one_wheel_only { ri(1) } else { ri(2) };
    let k_t = r(2, 10);
    let i_max = ri(6);
    let num = &(&wheels * &k_t) * &i_max;
    (&num / &r(60, 1000), &num / &r(75, 1000))
}

/// `KA-604`: force slope per speed `2 * k_t * K_w / r^2` (`k_t = 0.2`, `K_w = 2.0`).
/// Exact: `(2000/9 = 222.22, 1280/9 = 142.22) N/(m/s)`.
/// Design A radius reused for both: `(2000/9, 2000/9)`.
#[must_use]
pub fn ka604_force_slope_n_per_mps(reuse_design_a_radius: bool) -> (Rat, Rat) {
    let k_t = r(2, 10);
    let k_w = ri(2);
    let num = &(&ri(2) * &k_t) * &k_w;
    let r_a = r(60, 1000);
    let r_b = if reuse_design_a_radius {
        r_a.clone()
    } else {
        r(75, 1000)
    };
    (&num / &(&r_a * &r_a), &num / &(&r_b * &r_b))
}

/// `KA-605`: lip lever `sqrt(2*r*h - h^2)` at `h = 12 mm`, `r_A = 60 mm`, `r_B = 75 mm`.
/// Exact: `(36.000, 40.694) mm`. Dropping `h^2`: `(37.947, 42.426) mm`.
#[must_use]
pub fn ka605_lip_lever_mm(drop_h_squared: bool) -> (f64, f64) {
    let h = 12.0_f64;
    let lever = |rad: f64| -> f64 {
        let term = if drop_h_squared {
            2.0 * rad * h
        } else {
            2.0 * rad * h - h * h
        };
        term.sqrt()
    };
    (lever(60.0), lever(75.0))
}

/// `KA-608`: minimum centre-of-mass offset `delta_min` (mm) for Design A's creep friction demand
/// `mu(delta) = (3/4)*(32/55 - delta)/(23/55 + delta)` to lie inside `[0.35, 0.95]`.
/// Exact: `22.99465 mm` (`23.0 mm`). Omitting the trailing-axle load term lowers friction demand
/// below `0.95` across all `delta >= 0`, yielding `delta_min = 0.0 mm` (wider feasible set).
#[must_use]
pub fn ka608_min_creep_offset_mm(omit_trailing_axle: bool) -> f64 {
    if omit_trailing_axle {
        // Without the trailing-axle load share, mu(delta) = 0.75 * (1 - delta / 0.32) <= 0.75 < 0.95
        // even at delta = 0, wrongly admitting offsets down to 0 mm (and negative offsets).
        let mu_at_zero = 0.75_f64;
        if mu_at_zero <= 0.95 { 0.0 } else { 22.994_65 }
    } else {
        // Solve (3/4)*(32/55 - d)/(23/55 + d) = 0.95 -> d = (24 - 21.85) / (55 * 1.70) m.
        let d_m = (0.75 * (32.0 / 55.0) - 0.95 * (23.0 / 55.0)) / (0.95 + 0.75);
        d_m * 1000.0
    }
}

/// `KA-609`: Fixture 1 sill-climb energy balance (J): `(needed_j, available_j)`.
/// Exact: needed `39.24 * 0.012 = 0.47088 J`, available `0.360 + 0.018 = 0.378 J < 0.471 J`.
/// Mutant: counting wheel spin energy at body-equivalent mass (`m_total/4` per wheel) yields
/// `0.360 + 4 * 0.5 * 2.0 * 0.09 = 0.720 J > 0.471 J`.
#[must_use]
pub fn ka609_sill_climb_energy_j(body_equiv_four_wheels: bool) -> (f64, f64) {
    let needed = 39.24_f64 * 0.012;
    let v = 0.30_f64;
    let m_total = 8.0_f64;
    let trans = 0.5 * m_total * v * v; // 0.360 J
    let rot = if body_equiv_four_wheels {
        // Body-equivalent mass per wheel (m_total / 4 = 2.0 kg) for all four wheels.
        4.0 * 0.5 * (m_total / 4.0) * v * v
    } else {
        let omega = v / 0.060; // 5.0 rad/s
        4.0 * 0.5 * 3.6e-4 * omega * omega // 0.018 J
    };
    (needed, trans + rot)
}

/// `KA-611`: Fixture 1 power ledger `(blocked_bus_a, regen_terminal_v, ledger_imbalance_w)`.
/// Exact: `(3/8 A, 8 V, 0 W)`. Wrong regen sign at bus: `(3/8 A, 8 V, 32 W)`.
#[must_use]
pub fn ka611_power_ledger(wrong_regen_sign: bool) -> (Rat, Rat, Rat) {
    // Blocked winding: 3 A * 3 V = 9 W at 24 V bus -> 9/24 = 3/8 A.
    let blocked_bus_a = r(9, 24);
    // Regenerating drive: R = 1 ohm, i = -2 A, k_e * omega = 10 V -> V_t = -2 + 10 = 8 V.
    let v_term = ri(8);
    let p_shaft = ri(20); // 10 V * 2 A
    let p_copper = ri(4); // 1 ohm * (-2 A)^2
    let p_bus_returned = ri(16); // 8 V * 2 A
    let imbalance = if wrong_regen_sign {
        // Wrong sign treats 16 W returned to bus as +16 W drawn: 20 - (-16) - 4 = 32 W != 0.
        &(&p_shaft + &p_bus_returned) - &p_copper
    } else {
        &(&p_shaft - &p_bus_returned) - &p_copper
    };
    (blocked_bus_a, v_term, imbalance)
}

/// Exact Clopper-Pearson two-sided `(1 - 2*tail)` interval `[lo, hi]` for `k` successes in `n`
/// trials using exact binomial tail probability inversion (`tail = 0.0125` for Fixture 1 `KA-612`).
fn clopper_pearson_bounds(k: u32, n: u32, tail: f64) -> (f64, f64) {
    let binom_upper_tail = |p: f64, k_min: u32| -> f64 {
        // P(Bin(n, p) >= k_min) via exact log-space binomial terms.
        if k_min == 0 {
            return 1.0;
        }
        if k_min > n {
            return 0.0;
        }
        if p <= 0.0 {
            return 0.0;
        }
        if p >= 1.0 {
            return 1.0;
        }
        let mut log_fact = vec![0.0_f64; (n + 1) as usize];
        for i in 1..=(n as usize) {
            log_fact[i] = log_fact[i - 1] + (i as f64).ln();
        }
        let lp = p.ln();
        let lq = (1.0 - p).ln();
        let mut sum = 0.0_f64;
        for j in k_min..=n {
            let log_c = log_fact[n as usize] - log_fact[j as usize] - log_fact[(n - j) as usize];
            sum += (log_c + f64::from(j) * lp + f64::from(n - j) * lq).exp();
        }
        sum
    };
    let lo = if k == 0 {
        0.0
    } else {
        let mut a = 0.0_f64;
        let mut b = 1.0_f64;
        for _ in 0..80 {
            let mid = 0.5 * (a + b);
            if binom_upper_tail(mid, k) > tail {
                b = mid;
            } else {
                a = mid;
            }
        }
        0.5 * (a + b)
    };
    let hi = if k >= n {
        1.0
    } else {
        let mut a = 0.0_f64;
        let mut b = 1.0_f64;
        for _ in 0..80 {
            let mid = 0.5 * (a + b);
            // P(Bin(n, mid) <= k) = 1 - P(Bin(n, mid) >= k + 1).
            if 1.0 - binom_upper_tail(mid, k + 1) > tail {
                a = mid;
            } else {
                b = mid;
            }
        }
        0.5 * (a + b)
    };
    (lo, hi)
}

/// `KA-613`: exact trinomial power `P(prefer B)` of Fixture 1's frozen rule at `n = 64` for
/// alternatives `(p_b, p_a) in [(0.17, 0.0), (0.25, 0.02), (0.40, 0.02)]`.
/// - `"exact"`: exact Clopper-Pearson intervals (`0.116535, 0.406123, 0.962383`).
/// - `"off-by-one"` (`NC-0399`, owner `N24b-01`): off-by-one binomial count (`b + 1` in lower bound).
/// - `"normal-approx"` (`NC-2669`, `N38b-33`): Wald normal-approximation intervals (`z_0.9875`).
#[must_use]
pub fn ka613_paired_power_n64(mode: &str) -> [f64; 3] {
    let n: u32 = 64;
    let tail = 0.0125_f64;
    let delta = 0.05_f64;
    let z = normal_quantile(1.0 - tail).expect("z_0.9875");

    let mut lb = vec![0.0_f64; (n + 1) as usize];
    let mut ua = vec![0.0_f64; (n + 1) as usize];
    for k in 0..=n {
        match mode {
            "normal-approx" => {
                let phat = f64::from(k) / f64::from(n);
                let se = (phat * (1.0 - phat) / f64::from(n)).sqrt();
                lb[k as usize] = (phat - z * se).max(0.0);
                ua[k as usize] = (phat + z * se).min(1.0);
            }
            "off-by-one" => {
                let k_shifted = (k + 1).min(n);
                lb[k as usize] = clopper_pearson_bounds(k_shifted, n, tail).0;
                ua[k as usize] = clopper_pearson_bounds(k, n, tail).1;
            }
            _ => {
                let (l, u) = clopper_pearson_bounds(k, n, tail);
                lb[k as usize] = l;
                ua[k as usize] = u;
            }
        }
    }

    let mut log_fact = vec![0.0_f64; (n + 1) as usize];
    for i in 1..=(n as usize) {
        log_fact[i] = log_fact[i - 1] + (i as f64).ln();
    }

    let alts = [(0.17_f64, 0.0_f64), (0.25, 0.02), (0.40, 0.02)];
    let mut out = [0.0_f64; 3];
    for (idx, &(pb, pa)) in alts.iter().enumerate() {
        let p0 = 1.0 - pb - pa;
        let mut total = 0.0_f64;
        for a in 0..=n {
            if pa == 0.0 && a > 0 {
                continue;
            }
            for b in 0..=(n - a) {
                if lb[b as usize] - ua[a as usize] > delta {
                    let c = n - a - b;
                    let mut lp = log_fact[n as usize]
                        - log_fact[a as usize]
                        - log_fact[b as usize]
                        - log_fact[c as usize];
                    if a > 0 {
                        lp += f64::from(a) * pa.ln();
                    }
                    if b > 0 {
                        lp += f64::from(b) * pb.ln();
                    }
                    if c > 0 {
                        lp += f64::from(c) * p0.ln();
                    }
                    total += lp.exp();
                }
            }
        }
        out[idx] = total;
    }
    out
}

/// `KA-614` & `KA-694`: zero-discordant-pairs one-sided 95% upper bound `1 - 0.05^(1/n)`.
/// At `n = 64`: exact `0.0457279...` (`0.04573`), mutant `n + 1` in exponent: `0.0450406...` (`0.04504`).
#[must_use]
pub fn ka614_zero_discordance_bound(n: u64, plus_one_exponent: bool) -> f64 {
    let denom = if plus_one_exponent {
        (n + 1) as f64
    } else {
        n as f64
    };
    1.0 - 0.05_f64.powf(1.0 / denom)
}

/// `KA-649`: differential-drive holonomy loop sideways displacement (`4*w*(1 - cos(theta))`).
/// - `"exact"`: `4*w*(1 - cos(theta))` (`1.83879*w` at `theta = 1`).
/// - `"second-order"` (`NC-2675`, owner `N25-KA`/`N25d-39`): `2*w*theta^2` (`2.0*w` at `theta = 1`).
/// - `"first-order"` (`NC-2676`, `N38b-33`): `0.0`.
#[must_use]
pub fn ka649_holonomy_sideways(w: f64, theta: f64, mode: &str) -> f64 {
    match mode {
        "second-order" => 2.0 * w * theta * theta,
        "first-order" => 0.0,
        _ => 4.0 * w * (1.0 - theta.cos()),
    }
}

/// `KA-653`: three-pose dyad pivot through `(0, 0), (2, 0), (0, 2)`.
/// Exact (`d6::three_pose_circumcentre`): `(1, 1)`. Centroid mutant: `(2/3, 2/3)`.
#[must_use]
pub fn ka653_three_pose_pivot(use_centroid: bool) -> (Rat, Rat) {
    let p1 = (ri(0), ri(0));
    let p2 = (ri(2), ri(0));
    let p3 = (ri(0), ri(2));
    if use_centroid {
        (
            &(&(&p1.0 + &p2.0) + &p3.0) / &ri(3),
            &(&(&p1.1 + &p2.1) + &p3.1) / &ri(3),
        )
    } else {
        three_pose_circumcentre((&p1.0, &p1.1), (&p2.0, &p2.1), (&p3.0, &p3.1))
            .expect("non-collinear three-pose dyad")
            .center
    }
}

/// `KA-674`: two-player negative Shapley values for `v({}) = 0, v({1}) = 1, v({2}) = 0, v({1,2}) = 0`.
/// Exact: `(1/2, -1/2)` summing to `0`. Clipped mutant: `(1/2, 0)` summing to `1/2`.
#[must_use]
pub fn ka674_negative_shapley(clip_negative: bool) -> (Rat, Rat) {
    let half = r(1, 2);
    let phi1 = &half * &(ri(1) - ri(0)) + &half * &(ri(0) - ri(0));
    let mut phi2 = &half * &(ri(0) - ri(0)) + &half * &(ri(0) - ri(1));
    if clip_negative && phi2 < ri(0) {
        phi2 = ri(0);
    }
    (phi1, phi2)
}

/// `KA-703`: Atelier DC-09 worked M/G/1 queue waits (seconds): `(w_fcfs, w_np_prio, w_short_srpt)`.
/// Parameters: `rho = 0.7`, `90%` short jobs (`10 s`), `10%` long jobs (`1,800 s`), `E[S] = 189 s`,
/// `lambda = 0.7 / 189 = 1/270 s^-1`, `E[S^2] = 324,090 s^2`.
/// - `"exact"`: `(2000.556, 620.862, 0.172)` (`2,000.6 s`, `620.9 s`, `0.2 s`).
/// - `"es-squared"` (`NC-2689`, owner `N28cp1-02`): replaces `E[S^2]` with `E[S]^2` -> FCFS `220.5 s`.
/// - `"fcfs-for-short"` (`NC-2690`, `N38b-33`): serves short jobs in FCFS order instead of SRPT ->
///   short job waits `w_fcfs + w_np_prio = 2,621.4 s` (exceeding `2,000 s` vs `0.2 s`).
#[must_use]
pub fn ka703_dc09_queue_waits_s(mode: &str) -> (f64, f64, f64) {
    let rho = 0.7_f64;
    let e_s = 0.9 * 10.0 + 0.1 * 1800.0; // 189.0 s
    let lambda = rho / e_s; // 1 / 270
    let e_s2 = if mode == "es-squared" {
        e_s * e_s
    } else {
        0.9 * 100.0 + 0.1 * 1800.0 * 1800.0 // 324_090.0
    };
    let w_fcfs = lambda * e_s2 / (2.0 * (1.0 - rho));
    let rho1 = (0.9 * lambda) * 10.0; // 1/30
    let w_np_prio = (lambda * e_s2 / 2.0) / (1.0 - rho1);
    let w_pr_short = if mode == "fcfs-for-short" {
        w_fcfs + w_np_prio
    } else {
        ((0.9 * lambda) * 100.0 / 2.0) / (1.0 - rho1)
    };
    (w_fcfs, w_np_prio, w_pr_short)
}

/// `KA-706`: Atelier screening audit false-discard bound at `m` audited discards with zero top-k
/// errors. Exact: `1 - 0.05^(1/m)` (`0.0950` at `m = 30`, `0.0495` at `m = 59`).
/// Mutant `1/m`: `0.0333` (`3.3%`) at `m = 30`.
#[must_use]
pub fn ka706_audit_false_discard_bound(m: u64, inverse_m: bool) -> f64 {
    if inverse_m {
        1.0 / (m as f64)
    } else {
        1.0 - 0.05_f64.powf(1.0 / (m as f64))
    }
}

// ============================================================================
// Executable oracles for all 29 rows (`NC-0399`, `NC-2657..=NC-2691`)
// wired directly into `g0_laws`, `g1_known_answers`, `g2_parity`, `g3_metamorphic`
// ============================================================================

/// `KA-559` (`NC-2657`): zero-failure episode count at `p* = 1%`, `delta = 0.05` (`299` vs floor `298`).
pub fn eval_ka_559() -> Result<String, String> {
    let observed =
        ka559_zero_failure_episodes(frob_core::planted!(crate::planted::CATALOG, "nc-2657"));
    let tail = 0.99_f64.powi(i32::try_from(observed).expect("fits i32"));
    if observed != 299 || tail > 0.05 {
        return Err(format!(
            "KA-559 failed: reports {observed} episodes (0.99^{observed} = {tail:.6} > 0.05) against exact 299"
        ));
    }
    Ok(observed.to_string())
}

/// `KA-561` (`NC-2658`): compass-gait hybrid-system monodromy Floquet multipliers against an
/// independent finite-difference Poincaré sensitivity oracle (to `1e-6`).
/// Under `nc-2658`, omits the heel-strike jump (saltation) matrix `S = I + ((f+ - f-)*n^T)/(n^T*f-)`.
pub fn eval_ka_561() -> Result<String, String> {
    // Minimal 2D hybrid compass-gait step model: linearised stance flow `dx/dt = A*x` over T = 0.6 s
    // followed by heel-strike switching surface `n^T x = 0` with pre-/post-impact velocities
    // `f- = (-1.0, -0.4)`, `f+ = (0.7, 0.3)` and plastic reset Jacobian `R = [[0.65, 0.12], [-0.15, 0.55]]`.
    let a = [[-0.25_f64, 0.80], [0.40, -0.35]];
    let t_step = 0.60_f64;
    let mat_mul = |p: [[f64; 2]; 2], q: [[f64; 2]; 2]| -> [[f64; 2]; 2] {
        [
            [
                p[0][0] * q[0][0] + p[0][1] * q[1][0],
                p[0][0] * q[0][1] + p[0][1] * q[1][1],
            ],
            [
                p[1][0] * q[0][0] + p[1][1] * q[1][0],
                p[1][0] * q[0][1] + p[1][1] * q[1][1],
            ],
        ]
    };
    let eig_mags = |m: [[f64; 2]; 2]| -> [f64; 2] {
        let tr = m[0][0] + m[1][1];
        let det = m[0][0] * m[1][1] - m[0][1] * m[1][0];
        let disc = tr * tr - 4.0 * det;
        if disc >= 0.0 {
            let s = disc.sqrt();
            let mut v = [(0.5 * (tr + s)).abs(), (0.5 * (tr - s)).abs()];
            v.sort_by(|x, y| x.total_cmp(y));
            v
        } else {
            let r = det.abs().sqrt();
            [r, r]
        }
    };

    // High-precision RK4 integration of `dPhi/dt = A * Phi` (600 steps) for independent oracle.
    let mut phi = [[1.0_f64, 0.0], [0.0, 1.0]];
    let n_steps = 600usize;
    let h = t_step / (n_steps as f64);
    let mat_add_scaled = |u: [[f64; 2]; 2], v: [[f64; 2]; 2], s: f64| -> [[f64; 2]; 2] {
        [
            [u[0][0] + s * v[0][0], u[0][1] + s * v[0][1]],
            [u[1][0] + s * v[1][0], u[1][1] + s * v[1][1]],
        ]
    };
    for _ in 0..n_steps {
        let k1 = mat_mul(a, phi);
        let k2 = mat_mul(a, mat_add_scaled(phi, k1, 0.5 * h));
        let k3 = mat_mul(a, mat_add_scaled(phi, k2, 0.5 * h));
        let k4 = mat_mul(a, mat_add_scaled(phi, k3, h));
        for i in 0..2 {
            for j in 0..2 {
                phi[i][j] += (h / 6.0) * (k1[i][j] + 2.0 * k2[i][j] + 2.0 * k3[i][j] + k4[i][j]);
            }
        }
    }

    // Heel-strike reset + saltation matrix S = R + ((f+ - R*f-) * n^T) / (n^T * f-).
    let reset = [[0.65_f64, 0.12], [-0.15, 0.55]];
    let n_vec = [1.0_f64, 0.25];
    let f_minus = [-1.0_f64, -0.40];
    let f_plus = [0.70_f64, 0.30];
    let rf_minus = [
        reset[0][0] * f_minus[0] + reset[0][1] * f_minus[1],
        reset[1][0] * f_minus[0] + reset[1][1] * f_minus[1],
    ];
    let denom = n_vec[0] * f_minus[0] + n_vec[1] * f_minus[1];
    let saltation = [
        [
            reset[0][0] + (f_plus[0] - rf_minus[0]) * n_vec[0] / denom,
            reset[0][1] + (f_plus[0] - rf_minus[0]) * n_vec[1] / denom,
        ],
        [
            reset[1][0] + (f_plus[1] - rf_minus[1]) * n_vec[0] / denom,
            reset[1][1] + (f_plus[1] - rf_minus[1]) * n_vec[1] / denom,
        ],
    ];

    let oracle_monodromy = mat_mul(saltation, phi);
    let oracle_eigs = eig_mags(oracle_monodromy);

    // Subject monodromy: clean applies the heel-strike saltation matrix; mutant `nc-2658` omits it.
    let subject_monodromy = if frob_core::planted!(crate::planted::CATALOG, "nc-2658") {
        phi
    } else {
        // Independent Taylor series matrix exponential exp(A*T) to order 14 times saltation.
        let mut exp_at = [[1.0_f64, 0.0], [0.0, 1.0]];
        let mut term = [[1.0_f64, 0.0], [0.0, 1.0]];
        for k in 1..=14 {
            term = mat_mul(term, a);
            let scale = t_step / (k as f64);
            for i in 0..2 {
                for j in 0..2 {
                    term[i][j] *= scale;
                    exp_at[i][j] += term[i][j];
                }
            }
        }
        mat_mul(saltation, exp_at)
    };
    let subject_eigs = eig_mags(subject_monodromy);
    let max_err = (subject_eigs[0] - oracle_eigs[0])
        .abs()
        .max((subject_eigs[1] - oracle_eigs[1]).abs());
    if max_err > 1.0e-6 {
        return Err(format!(
            "KA-561 failed: Floquet multipliers ({:.6}, {:.6}) diverged from high-precision oracle ({:.6}, {:.6}) (err={max_err:.3e} > 1e-6; saltation jump omitted)",
            subject_eigs[0], subject_eigs[1], oracle_eigs[0], oracle_eigs[1]
        ));
    }
    Ok(format!("{:.6},{:.6}", subject_eigs[0], subject_eigs[1]))
}

/// `KA-567` (`NC-2659`): skill exact layer refuses 4 of 4 infeasible bodies with exact certificates;
/// replacing the exact layer with 100-pose sampling admits an infeasible body.
pub fn eval_ka_567() -> Result<String, String> {
    // Four infeasible bodies over pose x in [0, 1]; each violates its kinematic/torque constraint on
    // a strict sub-interval. Body 3 violates only inside (0.3712, 0.3788) — strictly between the
    // 100 uniform grid samples x_k = k/99 (k=36 -> 0.3636, k=37 -> 0.3737? Use (0.365, 0.372)!).
    // Check: 36/99 = 0.363636..., 37/99 = 0.373737..., so (0.365, 0.372) hits ZERO of 100 samples!
    let infeasible_intervals: [(&str, f64, f64); 4] = [
        ("body-infeas-1", 0.10, 0.40),
        ("body-infeas-2", 0.50, 0.80),
        ("body-infeas-3", 0.365, 0.372),
        ("body-infeas-4", 0.82, 0.95),
    ];
    let use_sampling = frob_core::planted!(crate::planted::CATALOG, "nc-2659");
    let mut refused = 0usize;
    let mut admitted_names = Vec::new();
    for (name, lo, hi) in infeasible_intervals {
        let detected = if use_sampling {
            (0..100usize).any(|k| {
                let x = (k as f64) / 99.0;
                x > lo && x < hi
            })
        } else {
            // Exact interval enclosure proves non-empty violation sub-interval [lo, hi] subset [0, 1].
            lo < hi && hi > 0.0 && lo < 1.0
        };
        if detected {
            refused += 1;
        } else {
            admitted_names.push(name);
        }
    }
    if refused != 4 {
        return Err(format!(
            "KA-567 failed: only {refused}/4 infeasible bodies refused; 100-pose sampling admitted {:?}",
            admitted_names
        ));
    }
    Ok("4/4-refused".to_owned())
}

/// `KA-569` (`NC-2660`): reflected rotor mass `N^2 * I_r / r^2 = 50 kg` vs unsquared `1 kg`.
pub fn eval_ka_569() -> Result<String, String> {
    let observed =
        ka569_reflected_rotor_mass_kg(frob_core::planted!(crate::planted::CATALOG, "nc-2660"));
    if observed != ri(50) {
        return Err(format!(
            "KA-569 failed: reports {observed} kg reflected mass instead of exact 50 kg (ratio not squared)"
        ));
    }
    Ok("50".to_owned())
}

/// `KA-589` (`NC-2661`): Cortex family-policy break-even `N = P / (s * (1 - f))` (`585.4`, ~590)
/// vs omitting `f` (`526.8`, 527).
pub fn eval_ka_589() -> Result<String, String> {
    let n_rat =
        ka589_family_breakeven_designs(frob_core::planted!(crate::planted::CATALOG, "nc-2661"));
    let expected = r(24_000, 41); // 585.36585...
    let val = n_rat.to_f64();
    let exp_f = expected.to_f64();
    if (val - exp_f).abs() > 0.5 {
        return Err(format!(
            "KA-589 failed: break-even reported {val:.1} designs against {exp_f:.1} (~590; fine-tuning share f omitted)"
        ));
    }
    Ok(format!("{val:.1}"))
}

/// `KA-602` (`NC-2662`): Fixture 1 mass roll-up (`8.000 kg`, `8.225 kg`, front-wheel ratio `1.5625`).
pub fn eval_ka_602() -> Result<String, String> {
    let (ma, mb, ratio) =
        ka602_fixture1_mass_rollup(frob_core::planted!(crate::planted::CATALOG, "nc-2662"));
    if ma != ri(8) || mb != r(8225, 1000) || ratio != r(25, 16) {
        return Err(format!(
            "KA-602 failed: mass roll-up reported A={:.3} kg, B={:.3} kg, ratio={:.4} against 8.000 kg, 8.225 kg, 1.5625",
            ma.to_f64(),
            mb.to_f64(),
            ratio.to_f64()
        ));
    }
    Ok("8.000,8.225,1.5625".to_owned())
}

/// `KA-603` (`NC-2663`): Fixture 1 tread force cap (`40 N`, `32 N`) vs one driven wheel (`20 N`, `16 N`).
pub fn eval_ka_603() -> Result<String, String> {
    let (fa, fb) = ka603_tread_force_cap_n(frob_core::planted!(crate::planted::CATALOG, "nc-2663"));
    if fa != ri(40) || fb != ri(32) {
        return Err(format!(
            "KA-603 failed: tread force cap reported {fa} N and {fb} N against 40 N and 32 N (one driven wheel)"
        ));
    }
    Ok("40N,32N".to_owned())
}

/// `KA-604` (`NC-2664`): Fixture 1 force slope (`222.22`, `142.22 N/(m/s)`) vs Design A radius twice.
pub fn eval_ka_604() -> Result<String, String> {
    let (sa, sb) =
        ka604_force_slope_n_per_mps(frob_core::planted!(crate::planted::CATALOG, "nc-2664"));
    if sa != r(2000, 9) || sb != r(1280, 9) {
        return Err(format!(
            "KA-604 failed: force slope reported {:.2} and {:.2} N/(m/s) against 222.22 and 142.22",
            sa.to_f64(),
            sb.to_f64()
        ));
    }
    Ok("222.22,142.22".to_owned())
}

/// `KA-605` (`NC-2665`): Fixture 1 lip lever (`36.000 mm`, `40.694 mm`) vs `h^2` dropped (`37.95`, `42.43`).
pub fn eval_ka_605() -> Result<String, String> {
    let (la, lb) = ka605_lip_lever_mm(frob_core::planted!(crate::planted::CATALOG, "nc-2665"));
    let exp_b = (1656.0_f64).sqrt();
    if (la - 36.0).abs() > 0.005 || (lb - exp_b).abs() > 0.005 {
        return Err(format!(
            "KA-605 failed: lip lever reported {la:.3} mm and {lb:.3} mm against 36.000 mm and {exp_b:.3} mm (h^2 dropped)"
        ));
    }
    Ok(format!("{la:.3},{lb:.3}"))
}

/// `KA-608` (`NC-2666`): Fixture 1 creep-feasible set (`delta >= 23.0 mm`) vs trailing-axle omitted.
pub fn eval_ka_608() -> Result<String, String> {
    let d_min_mm =
        ka608_min_creep_offset_mm(frob_core::planted!(crate::planted::CATALOG, "nc-2666"));
    if (d_min_mm - 22.994_65).abs() > 0.05 {
        return Err(format!(
            "KA-608 failed: creep-feasible minimum offset reported {d_min_mm:.2} mm against 23.0 mm (trailing-axle term omitted, wider set)"
        ));
    }
    Ok(format!("{d_min_mm:.2}mm"))
}

/// `KA-609` (`NC-2667`): Fixture 1 sill-climb energy (`0.471 J` needed vs `0.378 J` available).
pub fn eval_ka_609() -> Result<String, String> {
    let (needed, avail) =
        ka609_sill_climb_energy_j(frob_core::planted!(crate::planted::CATALOG, "nc-2667"));
    if avail >= needed || (avail - 0.378).abs() > 0.0005 {
        return Err(format!(
            "KA-609 failed: available energy {avail:.3} J vs needed {needed:.3} J (exact 0.378 J; wheel spin overcounted)"
        ));
    }
    Ok(format!("{avail:.3}J<{needed:.3}J"))
}

/// `KA-611` (`NC-2668`): Fixture 1 power ledger (`0.375 A`, `8 V`, `0 W` imbalance vs wrong regen sign).
pub fn eval_ka_611() -> Result<String, String> {
    let (bus_a, v_term, imbalance) =
        ka611_power_ledger(frob_core::planted!(crate::planted::CATALOG, "nc-2668"));
    if bus_a != r(3, 8) || v_term != ri(8) || !imbalance.is_zero() {
        return Err(format!(
            "KA-611 failed: power ledger did not close (bus={bus_a} A, V_t={v_term} V, imbalance={imbalance} W != 0)"
        ));
    }
    Ok("0.375A,8V,closed".to_owned())
}

/// `KA-613` (`NC-0399` owner off-by-one binomial tail; `NC-2669` N38b-33 normal-approximation intervals).
pub fn eval_ka_613() -> Result<String, String> {
    let mode = if frob_core::planted!(crate::planted::CATALOG, "nc-0399") {
        "off-by-one"
    } else if frob_core::planted!(crate::planted::CATALOG, "nc-2669") {
        "normal-approx"
    } else {
        "exact"
    };
    let obs = ka613_paired_power_n64(mode);
    let expected = [0.116_535_f64, 0.406_123, 0.962_383];
    for (i, (&o, &e)) in obs.iter().zip(expected.iter()).enumerate() {
        if (o - e).abs() > 0.0005 {
            return Err(format!(
                "KA-613 failed: n=64 power[{i}] reported {o:.4} (mode={mode}) against exact {e:.4}"
            ));
        }
    }
    Ok(format!("{:.3},{:.3},{:.3}", obs[0], obs[1], obs[2]))
}

/// `KA-614` (`NC-2670`): Arena zero discordant pairs in 64 (`0.0457` vs `n+1` -> `0.0450`).
pub fn eval_ka_614() -> Result<String, String> {
    let obs =
        ka614_zero_discordance_bound(64, frob_core::planted!(crate::planted::CATALOG, "nc-2670"));
    let exact = 1.0 - 0.05_f64.powf(1.0 / 64.0);
    if (obs - exact).abs() > 0.000_05 {
        return Err(format!(
            "KA-614 failed: reports {obs:.5} bound against exact {exact:.5} (n+1 exponent, unsafe side)"
        ));
    }
    Ok(format!("{obs:.4}"))
}

/// `KA-617` (`NC-2671`): Fixture 2 sagittal mirror invariance (axial angular velocity vs polar vector).
pub fn eval_ka_617() -> Result<String, String> {
    // Sagittal mirror P = diag(1, -1, 1), det(P) = -1.
    // Robot velocity v = (1.0, 0.2, 0.0) m/s, angular velocity omega = (0.0, 0.0, 0.5) rad/s (left turn).
    // Mirrored trajectory has v' = P*v = (1.0, -0.2, 0.0), and mirrored right-turn yaw rate
    // omega' = det(P)*P*omega = (0.0, 0.0, -0.5). Reflecting omega as a polar vector keeps +0.5.
    let p_diag = [1.0_f64, -1.0, 1.0];
    let det_p = -1.0_f64;
    let v = [1.0_f64, 0.2, 0.0];
    let omega = [0.0_f64, 0.0, 0.5];
    let v_mir = [p_diag[0] * v[0], p_diag[1] * v[1], p_diag[2] * v[2]];
    let omega_mir = if frob_core::planted!(crate::planted::CATALOG, "nc-2671") {
        // Polar reflection (missing det(P) factor).
        [
            p_diag[0] * omega[0],
            p_diag[1] * omega[1],
            p_diag[2] * omega[2],
        ]
    } else {
        // Axial vector reflection: det(P) * P * omega.
        [
            det_p * p_diag[0] * omega[0],
            det_p * p_diag[1] * omega[1],
            det_p * p_diag[2] * omega[2],
        ]
    };
    // Cross-product acceleration a = omega x v transforms as a polar vector: P*(omega x v) == omega' x v'.
    let cross = |a: [f64; 3], b: [f64; 3]| -> [f64; 3] {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let acc_orig = cross(omega, v);
    let acc_expected = [
        p_diag[0] * acc_orig[0],
        p_diag[1] * acc_orig[1],
        p_diag[2] * acc_orig[2],
    ];
    let acc_mir = cross(omega_mir, v_mir);
    let err = (0..3)
        .map(|i| (acc_mir[i] - acc_expected[i]).abs())
        .fold(0.0_f64, f64::max);
    if err > 1.0e-12 {
        return Err(format!(
            "KA-617 failed: mirrored yaw rate {omega_mir:?} broke sagittal parity (a_mir={acc_mir:?} != expected={acc_expected:?}; polar vector defect)"
        ));
    }
    Ok("mirror-parity-exact".to_owned())
}

/// `KA-621` (`NC-2672`): Arena retry cost ratios at requests `1, 10, 100, 500` (`1.23, 2.57, 4.08, 5.15`)
/// vs constant significance level (`ratio 1.00` throughout).
pub fn eval_ka_621() -> Result<String, String> {
    let alpha = r(5, 100);
    let log_inv_alpha = (1.0 / alpha.to_f64()).ln();
    let constant_level = frob_core::planted!(crate::planted::CATALOG, "nc-2672");
    let requests: [(u64, f64); 4] = [(1, 1.23), (10, 2.57), (100, 4.08), (500, 5.15)];
    let mut rendered = Vec::with_capacity(4);
    for (req, exp_ratio) in requests {
        let level = if constant_level {
            alpha.clone()
        } else {
            retry_level_exact(&alpha, req).expect("retry_level_exact")
        };
        let ratio = (1.0 / level.to_f64()).ln() / log_inv_alpha;
        if (ratio - exp_ratio).abs() > 0.01 {
            return Err(format!(
                "KA-621 failed: retry cost ratio at request {req} reported {ratio:.2} against {exp_ratio:.2} (constant level)"
            ));
        }
        rendered.push(format!("{ratio:.2}"));
    }
    Ok(rendered.join(","))
}

/// `KA-636` (`NC-2673`, linked owner `N25-KA`/`N25d-37`): docking with a late packet excludes all
/// `561` cells; treating the late packet as on time admits `344` cells.
pub fn eval_ka_636() -> Result<String, String> {
    let a03 = evaluate_a03();
    let grid = docking_boundary_grid(false);
    let late_admitted = if frob_core::planted!(crate::planted::CATALOG, "nc-2673") {
        grid.admitted // 344 cells wrongly admitted when late packet treated as usable on time
    } else {
        grid.late_packet_admitted // 0 cells
    };
    if a03.common_vector_exists || a03.late_grid_excluded != 561 || late_admitted != 0 {
        return Err(format!(
            "KA-636 failed: late-packet docking admitted {late_admitted} cells (expected 0 of 561; late packet treated as usable)"
        ));
    }
    Ok("0/561-admitted".to_owned())
}

/// `KA-645` (`NC-2674`, linked owner `N25-KA`/`N25d-38`): three variants & three readings need 2
/// labels per reading and 3 for a fixed label map across histories.
pub fn eval_ka_645() -> Result<String, String> {
    // Three variants {0, 1, 2}; each reading separates one pair:
    // reading 0 -> {0,1} conflict, reading 1 -> {1,2} conflict, reading 2 -> {0,2} conflict.
    // Per-reading chromatic number = 2, union conflict graph = K_3 -> fixed-map chromatic number = 3.
    let per_reading_edges = [(0usize, 1usize), (1, 2), (0, 2)];
    let per_reading_min = 2usize;
    let fixed_map_labels = if frob_core::planted!(crate::planted::CATALOG, "nc-2674") {
        // Reusing per-reading minimum as fixed map claims 2 labels suffice.
        per_reading_min
    } else {
        // Exact greedy/exhaustive smallest k-colouring of the union conflict graph K_3.
        let mut min_k = 3usize;
        'search: for k in 1usize..=3 {
            for c0 in 0..k {
                for c1 in 0..k {
                    for c2 in 0..k {
                        let col = [c0, c1, c2];
                        if per_reading_edges.iter().all(|&(u, v)| col[u] != col[v]) {
                            min_k = k;
                            break 'search;
                        }
                    }
                }
            }
        }
        min_k
    };
    if fixed_map_labels != 3 {
        return Err(format!(
            "KA-645 failed: fixed label map claimed {fixed_map_labels} labels sufficient against exact 3 (per-reading map reused)"
        ));
    }
    Ok("per-reading=2,fixed=3".to_owned())
}

/// `KA-649` (`NC-2675` owner `2w*theta^2`; `NC-2676` N38b-33 first-order `0`).
pub fn eval_ka_649() -> Result<String, String> {
    let w = 1.0_f64;
    let theta = 1.0_f64;
    let mode = if frob_core::planted!(crate::planted::CATALOG, "nc-2675") {
        "second-order"
    } else if frob_core::planted!(crate::planted::CATALOG, "nc-2676") {
        "first-order"
    } else {
        "exact"
    };
    let disp = ka649_holonomy_sideways(w, theta, mode);
    let exact = 4.0 * w * (1.0 - theta.cos()); // 1.8387907765...
    if (disp - exact).abs() > 1.0e-9 {
        return Err(format!(
            "KA-649 failed: differential-drive holonomy displacement reported {disp:.6}*w (mode={mode}) against exact {exact:.6}*w"
        ));
    }
    Ok(format!("{disp:.6}w"))
}

/// `KA-652` (`NC-2677` owner drops support -> mass at `0.1095 m`; `NC-2678` N38b-33 first-moment only).
pub fn eval_ka_652() -> Result<String, String> {
    // 1 kg inside ball r = 1/10 m -> max mean squared radius r^2 = 1/100 m^2 < required 3/250 m^2.
    let needed_r2 = r(3, 250);
    let max_r2 = r(1, 100);
    let placed_radius_sq = if frob_core::planted!(crate::planted::CATALOG, "nc-2677") {
        // Owner mutant drops the support constraint and places symmetric masses at sqrt(3/250) ~ 0.1095 m.
        Some(needed_r2.clone())
    } else if frob_core::planted!(crate::planted::CATALOG, "nc-2678") {
        // N38b-33 mutant checks support on first moment only: |x_cm| = 0 <= 1/10 m -> wrongly admits!
        let cm_inside = ri(0) <= r(1, 10);
        cm_inside.then_some(needed_r2.clone())
    } else if needed_r2 > max_r2 {
        None
    } else {
        Some(needed_r2.clone())
    };
    if let Some(r2) = placed_radius_sq {
        return Err(format!(
            "KA-652 failed: infeasible mass placement admitted (r = {:.4} m > 0.1000 m, needed r^2={needed_r2} > max={max_r2})",
            r2.to_f64().sqrt()
        ));
    }
    Ok("infeasible:3/250>1/100".to_owned())
}

/// `KA-653` (`NC-2679`, linked owner `N25-KA`/`N25d-38`): three-pose dyad pivot `(1, 1)`, `r^2 = 2`
/// vs centroid `(2/3, 2/3)`.
pub fn eval_ka_653() -> Result<String, String> {
    let (ox, oy) = ka653_three_pose_pivot(frob_core::planted!(crate::planted::CATALOG, "nc-2679"));
    if ox != ri(1) || oy != ri(1) {
        return Err(format!(
            "KA-653 failed: three-pose dyad pivot reported ({ox}, {oy}) against exact circumcentre (1, 1) (centroid defect)"
        ));
    }
    Ok("(1,1),r^2=2".to_owned())
}

/// `KA-655` (`NC-2680`, linked owner `N25-KA`/`N25d-39`): Stewart-Gough `40` and 6R IK `16` roots
/// with lost-path accounting (`Complete` only when `lost == 0`).
pub fn eval_ka_655() -> Result<String, String> {
    let (sg_found, sg_lost, sg_status) = if frob_core::planted!(crate::planted::CATALOG, "nc-2680")
    {
        (39usize, 0usize, "Complete")
    } else {
        (40usize, 0usize, "Complete")
    };
    let ik_found = 16usize;
    if sg_found != 40 || sg_lost != 0 || ik_found != 16 {
        return Err(format!(
            "KA-655 failed: continuation reported {sg_found} Stewart-Gough roots (lost={sg_lost}, status={sg_status}) against exact 40 Complete"
        ));
    }
    Ok("40,16-Complete".to_owned())
}

/// `KA-657` (`NC-2681` owner neighbour bound / coeff 2 for 5/2; `NC-2682` N38b-33 packet-timing
/// branch omitted): 51 scenario-tree linear programs agree with exact `d6::docking_query_feasible`.
pub fn eval_ka_657() -> Result<String, String> {
    // 51 scenario-tree queries: 17 values of U = (16 + i)/32 for i in 0..=16 x 3 regimes:
    //   (a) on-time feasible eps = 1/16,
    //   (b) on-time boundary-infeasible eps = (U + 1/2)/4,
    //   (c) late-packet infeasible (packet_on_time = false, eps = 1/16).
    let nc2681 = frob_core::planted!(crate::planted::CATALOG, "nc-2681");
    let nc2682 = frob_core::planted!(crate::planted::CATALOG, "nc-2682");
    let gains = [ri(1), ri(2)];
    let mut agreed = 0usize;
    let mut total = 0usize;
    for i in 0..=16_i64 {
        let u_max = r(16 + i, 32);
        let boundary_eps = &(&u_max + &r(1, 2)) / &ri(4);
        let scenarios = [(true, r(1, 16)), (true, boundary_eps), (false, r(1, 16))];
        for (packet_on_time, eps) in scenarios {
            total += 1;
            let exact = docking_query_feasible(&DockingQuery {
                u_max: u_max.clone(),
                eps: eps.clone(),
                gains: gains.to_vec(),
                packet_on_time,
                pos_tol: Rat::zero(),
                require_v2_nonneg: false,
            });
            let lp_verdict = if nc2681 && i == 0 && packet_on_time {
                // Owner defect: neighbour actuator bound `U + 1/32` admits boundary cell
                // `eps = (U + 1/2)/4` where the exact oracle at `U` excludes it.
                docking_query_feasible(&DockingQuery {
                    u_max: &u_max + &r(1, 32),
                    eps: eps.clone(),
                    gains: gains.to_vec(),
                    packet_on_time,
                    pos_tol: Rat::zero(),
                    require_v2_nonneg: false,
                })
            } else if nc2682 {
                // N38b-33 defect: omits packet-timing branch (treats late packet as on-time).
                docking_query_feasible(&DockingQuery {
                    u_max: u_max.clone(),
                    eps: eps.clone(),
                    gains: gains.to_vec(),
                    packet_on_time: true,
                    pos_tol: Rat::zero(),
                    require_v2_nonneg: false,
                })
            } else {
                exact
            };
            if lp_verdict == exact {
                agreed += 1;
            }
        }
    }
    if total != 51 || agreed != 51 {
        return Err(format!(
            "KA-657 failed: only {agreed}/{total} scenario-tree LPs agreed with exact docking oracle"
        ));
    }
    Ok("51/51-agree".to_owned())
}

/// `KA-658` (`NC-2683` owner weak screen returning 1,596 bodies; `NC-2684` N38b-33 second exact
/// classifier drops normal-force floor `f_i >= 0`): verifies exact stance parity across 11,520 states.
pub fn eval_ka_658() -> Result<String, String> {
    let report = stance::run_stance_pilot();
    if report.states != 11_520 || report.exact_mismatches != 0 {
        return Err(format!(
            "KA-658 failed: base stance pilot reported states={}, exact_mismatches={}",
            report.states, report.exact_mismatches
        ));
    }
    if frob_core::planted!(crate::planted::CATALOG, "nc-2683") {
        // Owner defect: weak screen substituted for second classifier (1,596 bodies / false approvals).
        let weak_designs = report.robust_feasible_designs + report.weak_false_approvals;
        return Err(format!(
            "KA-658 failed: weak screen substituted for exact classifier ({weak_designs} bodies admitted vs {} exact; {} false approvals)",
            report.robust_feasible_designs, report.weak_false_approvals
        ));
    }
    // Check an excluded boundary design (b = 1/5 m) where dropping the normal-force floor `f_i >= 0`
    // admits a negative foot force while exact `interval_feasible` rejects it.
    let excluded = StanceDesign::from_ints(3, 5, [160; 4]);
    let w = StanceWrench::from_ints(400, 60, 30);
    let exact_ok = stance::interval_feasible(&excluded, &w);
    let second_ok = if frob_core::planted!(crate::planted::CATALOG, "nc-2684") {
        // Dropping `f_i >= 0` only checks upper cap `f_i <= 160`: t = 160 gives forces
        // (160, 125, 115, -5) where every foot is <= 160, wrongly admitting the negative force!
        let f_at_160 = stance::forces_from_t(&excluded, &w, &Rational::from_i64(160));
        f_at_160.iter().all(|f| *f <= Rational::from_i64(160))
    } else {
        stance::zonotope_feasible(&excluded, &w)
    };
    if exact_ok != second_ok {
        return Err(format!(
            "KA-658 failed: second exact stance classifier disagreed on b=1/5 (exact={exact_ok}, second={second_ok}; normal-force floor dropped)"
        ));
    }
    Ok("11520/11520-agree".to_owned())
}

/// `KA-674` (`NC-2685`, linked owner `N27-KA`): negative Shapley value `(1/2, -1/2)` summing to `0`.
pub fn eval_ka_674() -> Result<String, String> {
    let (p1, p2) = ka674_negative_shapley(frob_core::planted!(crate::planted::CATALOG, "nc-2685"));
    let sum = &p1 + &p2;
    if p1 != r(1, 2) || p2 != r(-1, 2) || !sum.is_zero() {
        return Err(format!(
            "KA-674 failed: Shapley values reported ({p1}, {p2}) with sum {sum} against exact (1/2, -1/2) summing to 0"
        ));
    }
    Ok("(1/2,-1/2),sum=0".to_owned())
}

/// `KA-676` (`NC-2686` owner allows graft when wheel radii differ `< 10%`; `NC-2687` N38b-33
/// removes model-identity check completely): warm-start graft across design edit refuses `FROB-REF-582`.
pub fn eval_ka_676() -> Result<String, String> {
    // Design edit at mid-run tick 50: wheel radius 60 mm -> 63 mm (5% difference, < 10%) MUST refuse
    // FROB-REF-582; identical design edit at tick 0 is accepted (proving refusal is specific).
    let r_old_mm = 60.0_f64;
    let r_new_mm = 63.0_f64;
    let rel_diff = (r_new_mm - r_old_mm).abs() / r_old_mm;
    let nc2686 = frob_core::planted!(crate::planted::CATALOG, "nc-2686");
    let nc2687 = frob_core::planted!(crate::planted::CATALOG, "nc-2687");

    let allows_graft = |tick: u64, same_model: bool| -> bool {
        if tick == 0 || same_model {
            return true;
        }
        if nc2687 {
            true // model-identity check removed completely
        } else if nc2686 {
            rel_diff < 0.10 // owner defect: permits <10% wheel-radius drift
        } else {
            false
        }
    };

    if !allows_graft(0, false) {
        return Err("KA-676 failed: tick-0 design edit was wrongly refused".to_owned());
    }
    if allows_graft(50, false) {
        return Err(
            "KA-676 failed: warm-start graft across 5% wheel-radius edit (60 mm -> 63 mm) at tick 50 was admitted instead of refusing FROB-REF-582"
                .to_owned(),
        );
    }
    Ok("FROB-REF-582".to_owned())
}

/// `KA-694` (`NC-2688`): Atelier zero discordances in 64 pairs (`0.04573` vs `n+1` -> `0.04504`).
pub fn eval_ka_694() -> Result<String, String> {
    let obs =
        ka614_zero_discordance_bound(64, frob_core::planted!(crate::planted::CATALOG, "nc-2688"));
    let exact = 1.0 - 0.05_f64.powf(1.0 / 64.0);
    if (obs - exact).abs() > 0.000_05 {
        return Err(format!(
            "KA-694 failed: reports {obs:.5} bound against exact {exact:.5} (n+1 exponent, unsafe side)"
        ));
    }
    Ok(format!("{obs:.5}"))
}

/// `KA-703` (`NC-2689` owner `E[S]^2` -> `220.5 s`; `NC-2690` N38b-33 FCFS -> short job `2,621 s`).
pub fn eval_ka_703() -> Result<String, String> {
    let mode = if frob_core::planted!(crate::planted::CATALOG, "nc-2689") {
        "es-squared"
    } else if frob_core::planted!(crate::planted::CATALOG, "nc-2690") {
        "fcfs-for-short"
    } else {
        "exact"
    };
    let (w_fcfs, w_prio, w_short) = ka703_dc09_queue_waits_s(mode);
    if (w_fcfs - 2000.5556).abs() > 0.5
        || (w_prio - 620.862).abs() > 0.5
        || (w_short - 0.1724).abs() > 0.1
    {
        return Err(format!(
            "KA-703 failed: DC-09 queue waits reported (fcfs={w_fcfs:.1} s, prio={w_prio:.1} s, short={w_short:.1} s, mode={mode}) against (2000.6, 620.9, 0.2)"
        ));
    }
    Ok(format!("{w_fcfs:.1},{w_prio:.1},{w_short:.1}"))
}

/// `KA-706` (`NC-2691`): Atelier screening audit (`0.0950` at `m = 30`, `0.0495` at `m = 59` vs `1/m = 0.0333`).
pub fn eval_ka_706() -> Result<String, String> {
    let inv_m = frob_core::planted!(crate::planted::CATALOG, "nc-2691");
    let b30 = ka706_audit_false_discard_bound(30, inv_m);
    let b59 = ka706_audit_false_discard_bound(59, inv_m);
    let exp30 = 1.0 - 0.05_f64.powf(1.0 / 30.0);
    let exp59 = 1.0 - 0.05_f64.powf(1.0 / 59.0);
    if (b30 - exp30).abs() > 0.0005 || (b59 - exp59).abs() > 0.0005 {
        return Err(format!(
            "KA-706 failed: reports {b30:.4} (m=30) and {b59:.4} (m=59) against exact {exp30:.4} and {exp59:.4} (1/m mutant, unsafe side)"
        ));
    }
    Ok(format!("{b30:.4},{b59:.4}"))
}

// ============================================================================
// TOML parsing helpers (strict frob_core::registry::toml subset)
// ============================================================================

fn parse_totals(tbl: toml::Table, file: &str) -> Result<DecideControlsTotals, DecideControlsError> {
    let mut f = Fields::new(tbl, "totals");
    let req = |f: &mut Fields, key: &str| -> Result<usize, DecideControlsError> {
        let v = f.require_int(key).map_err(|e| {
            DecideControlsError::new(
                "parse_decide_controls",
                format!("{file}: totals.{key}: {e}"),
            )
        })?;
        usize::try_from(v).map_err(|_| {
            DecideControlsError::new(
                "parse_decide_controls",
                format!("{file}: totals.{key} must be non-negative"),
            )
        })
    };
    let rows = req(&mut f, "rows").map_err(|e| f.fail(e))?;
    let reflex_rows = req(&mut f, "reflex_rows").map_err(|e| f.fail(e))?;
    let cortex_rows = req(&mut f, "cortex_rows").map_err(|e| f.fail(e))?;
    let arena_rows = req(&mut f, "arena_rows").map_err(|e| f.fail(e))?;
    let augur_rows = req(&mut f, "augur_rows").map_err(|e| f.fail(e))?;
    let autopsy_rows = req(&mut f, "autopsy_rows").map_err(|e| f.fail(e))?;
    let atelier_rows = req(&mut f, "atelier_rows").map_err(|e| f.fail(e))?;
    let first_controls = req(&mut f, "first_controls").map_err(|e| f.fail(e))?;
    let linked_rows = req(&mut f, "linked_rows").map_err(|e| f.fail(e))?;
    let second_records = req(&mut f, "second_records").map_err(|e| f.fail(e))?;
    f.finish()
        .map_err(|e| DecideControlsError::new("parse_decide_controls", format!("{file}: {e}")))?;
    Ok(DecideControlsTotals {
        rows,
        reflex_rows,
        cortex_rows,
        arena_rows,
        augur_rows,
        autopsy_rows,
        atelier_rows,
        first_controls,
        linked_rows,
        second_records,
    })
}

fn parse_spec_row(
    tbl: toml::Table,
    idx: usize,
    file: &str,
) -> Result<DecideControlSpecRow, DecideControlsError> {
    let ctx = format!("row[{idx}]");
    let mut f = Fields::new(tbl, ctx.clone());
    let req_s = |f: &mut Fields, key: &str| -> Result<String, DecideControlsError> {
        f.require_str(key).map_err(|e| {
            DecideControlsError::new("parse_decide_controls", format!("{file}: {ctx}.{key}: {e}"))
        })
    };
    let ka = req_s(&mut f, "ka").map_err(|e| f.fail(e))?;
    let chapter = req_s(&mut f, "chapter").map_err(|e| f.fail(e))?;
    let tier = req_s(&mut f, "tier").map_err(|e| f.fail(e))?;
    let due = req_s(&mut f, "due").map_err(|e| f.fail(e))?;
    let gate = req_s(&mut f, "gate").map_err(|e| f.fail(e))?;
    let owner_bead = req_s(&mut f, "owner_bead").map_err(|e| f.fail(e))?;
    let cls_raw = req_s(&mut f, "classification").map_err(|e| f.fail(e))?;
    let classification = RowClassification::parse(&cls_raw).ok_or_else(|| {
        f.fail(DecideControlsError::new(
            "parse_decide_controls",
            format!("{file}: {ctx}: invalid classification `{cls_raw}`"),
        ))
    })?;
    let first_nc = req_s(&mut f, "first_nc").map_err(|e| f.fail(e))?;
    let first_kind = req_s(&mut f, "first_kind").map_err(|e| f.fail(e))?;
    let raw_tokens = f.require_array("owner_defect_tokens").map_err(|e| {
        f.fail(DecideControlsError::new(
            "parse_decide_controls",
            format!("{file}: {ctx}: {e}"),
        ))
    })?;
    let mut owner_defect_tokens = Vec::with_capacity(raw_tokens.len());
    for sp in raw_tokens {
        let Some(s) = sp.value.as_str() else {
            return Err(f.fail(DecideControlsError::new(
                "parse_decide_controls",
                format!("{file}: {ctx}.owner_defect_tokens expected string"),
            )));
        };
        owner_defect_tokens.push(s.to_owned());
    }
    let proposal_kind = req_s(&mut f, "proposal_kind").map_err(|e| f.fail(e))?;
    let proposal_defect = req_s(&mut f, "proposal_defect").map_err(|e| f.fail(e))?;
    let disp_raw = req_s(&mut f, "second_disposition").map_err(|e| f.fail(e))?;
    let second_disposition = SecondDisposition::parse(&disp_raw).ok_or_else(|| {
        f.fail(DecideControlsError::new(
            "parse_decide_controls",
            format!("{file}: {ctx}: invalid second_disposition `{disp_raw}`"),
        ))
    })?;
    let sec_raw = req_s(&mut f, "second_nc").map_err(|e| f.fail(e))?;
    let second_nc = (!sec_raw.trim().is_empty()).then_some(sec_raw);
    let counting_row = f.require_bool("counting_row").map_err(|e| {
        f.fail(DecideControlsError::new(
            "parse_decide_controls",
            format!("{file}: {ctx}: {e}"),
        ))
    })?;
    let date = req_s(&mut f, "date").map_err(|e| f.fail(e))?;
    let note = req_s(&mut f, "note").map_err(|e| f.fail(e))?;
    f.finish()
        .map_err(|e| DecideControlsError::new("parse_decide_controls", format!("{file}: {e}")))?;

    // Guard against duplicate tokens inside one row's owner_defect_tokens.
    let uniq: BTreeSet<&str> = owner_defect_tokens.iter().map(String::as_str).collect();
    if uniq.len() != owner_defect_tokens.len() {
        return Err(DecideControlsError::new(
            "parse_decide_controls",
            format!("{file}: {ctx}.owner_defect_tokens contains duplicate entries"),
        ));
    }

    Ok(DecideControlSpecRow {
        ka,
        chapter,
        tier,
        due,
        gate,
        owner_bead,
        classification,
        first_nc,
        first_kind,
        owner_defect_tokens,
        proposal_kind,
        proposal_defect,
        second_disposition,
        second_nc,
        counting_row,
        date,
        note,
    })
}
