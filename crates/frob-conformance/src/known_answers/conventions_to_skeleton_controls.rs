#![deny(unsafe_code)]

//! Audit and executable oracles for the 26 known-answer rows of Conventions (6), Lemma (6),
//! Marrow (7, including `KA-239`), and Skeleton (7) (`N38b-30`, `OPEN-GAUNT-3`, §38.16, §38.6,
//! §38.11, Appendix M.10..M.13, M.37, `GATE-GAUNT-01`, `GATE-GAUNT-02`).
//!
//! Authority:
//! - Declarative audit specification:
//!   `crates/frob-conformance/registry/conventions_to_skeleton_controls.toml`
//! - Plan-time 325-row list (`Conventions` 6, `Lemma` 6, `Marrow` 6, `Skeleton` 7):
//!   `crates/frob-conformance/registry/control_obligations_plan_time.toml`
//! - Live registries:
//!   `crates/frob-conformance/registry/known_answers.toml`,
//!   `crates/frob-conformance/registry/controls.toml`,
//!   `registries/gates.toml`,
//!   `docs/derivations/balancer-2w-pole.md`
//!
//! Determinism class D0; zero `unsafe`; library functions print nothing (rule L-7).

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::Path;

use frob_cert::rational::Rational;
use frob_core::id::hash_blob;
use frob_core::proof::{AliasPairPayload, AliasScope};
use frob_core::registry::toml::{self, Fields, Value as TomlValue};
use frob_core::testkit::registry::{Control, ControlState, Controls, KnownAnswers, Row};

use crate::compendium::{
    d1,
    d6::{
        DockingQuery, PolarityPrediction, docking_query_feasible, polarity_evaluate_twelve_moves,
    },
    rat::{Rat, mat3_diag, mat3_eye, mat3_mul, mat3_vec, r, ri, vec3_zero},
};
use crate::control_runner::ControlEval;
use crate::controls::{control_passes_loader_rule, kind_str};
use crate::gates_v0::GateRegistry;
use crate::known_answers::control_obligations::ControlObligationsPlanTime;
use crate::known_answers::ka_number;
use crate::tiers::builtins::check_level_series_exact;

/// Canonical workspace-relative path of the 26-row audit data file.
pub const CONVENTIONS_TO_SKELETON_CONTROLS_PATH: &str =
    "crates/frob-conformance/registry/conventions_to_skeleton_controls.toml";

/// Expected schema header of `conventions_to_skeleton_controls.toml`.
pub const CONVENTIONS_TO_SKELETON_CONTROLS_SCHEMA: &str =
    "frob.gauntlet.conventions-to-skeleton-controls/1";

/// Exact 6 Conventions rows covered by `N38b-30`.
pub const CONVENTIONS_ROWS: &[&str] = &["KA-196", "KA-198", "KA-202", "KA-203", "KA-204", "KA-205"];

/// Exact 6 Lemma rows covered by `N38b-30`.
pub const LEMMA_ROWS: &[&str] = &["KA-210", "KA-222", "KA-223", "KA-224", "KA-225", "KA-226"];

/// Exact 7 Marrow rows covered by `N38b-30` (6 plan-time `none stated` + `KA-239`).
pub const MARROW_ROWS: &[&str] = &[
    "KA-239", "KA-240", "KA-241", "KA-246", "KA-250", "KA-255", "KA-257",
];

/// Exact 7 Skeleton rows covered by `N38b-30`.
pub const SKELETON_ROWS: &[&str] = &[
    "KA-262", "KA-263", "KA-269", "KA-287", "KA-288", "KA-290", "KA-292",
];

/// Exact 7 rows whose first control is registered by `N38b-30`.
pub const FIRST_CONTROL_ROWS: &[&str] = &[
    "KA-198", "KA-222", "KA-223", "KA-224", "KA-225", "KA-226", "KA-239",
];

/// Exact 7 rows whose proposal is identical to the owner's control (single linked record).
pub const LINKED_ROWS: &[&str] = &[
    "KA-196", "KA-203", "KA-204", "KA-205", "KA-250", "KA-290", "KA-292",
];

/// Exact 12 rows whose proposal differs from the owner's control (owner first + second record).
pub const SECOND_RECORD_ROWS: &[&str] = &[
    "KA-202", "KA-210", "KA-240", "KA-241", "KA-246", "KA-255", "KA-257", "KA-262", "KA-263",
    "KA-269", "KA-287", "KA-288",
];

/// Path to `KA-269`'s closed-form balancer pole derivation file (`N38b-47`).
pub const BALANCER_DERIVATION_PATH: &str = "docs/derivations/balancer-2w-pole.md";

/// Structured error returned when loading `conventions_to_skeleton_controls.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConventionsToSkeletonError {
    pub check: String,
    pub message: String,
}

impl ConventionsToSkeletonError {
    #[must_use]
    pub fn new(check: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            check: check.into(),
            message: message.into(),
        }
    }
}

impl fmt::Display for ConventionsToSkeletonError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "conventions-to-skeleton controls check `{}` failed: {}",
            self.check, self.message
        )
    }
}

impl std::error::Error for ConventionsToSkeletonError {}

/// Classification of one of the 26 rows under `N38b-30` (7 first-control, 7 linked, 12 second-record).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowClassification {
    FirstControl,
    Linked,
    SecondRecord,
}

impl RowClassification {
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "first-control" => Some(Self::FirstControl),
            "linked" => Some(Self::Linked),
            "second-record" => Some(Self::SecondRecord),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::FirstControl => "first-control",
            Self::Linked => "linked",
            Self::SecondRecord => "second-record",
        }
    }
}

/// Disposition of a row's second proposal (`N38b-30` AC 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecondDisposition {
    FirstControl,
    SameAsOwner,
    Registered,
    Declined,
    Obligation,
}

impl SecondDisposition {
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "first-control" => Some(Self::FirstControl),
            "same-as-owner" => Some(Self::SameAsOwner),
            "registered" => Some(Self::Registered),
            "declined" => Some(Self::Declined),
            "obligation" => Some(Self::Obligation),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::FirstControl => "first-control",
            Self::SameAsOwner => "same-as-owner",
            Self::Registered => "registered",
            Self::Declined => "declined",
            Self::Obligation => "obligation",
        }
    }
}

/// `[totals]` block of `conventions_to_skeleton_controls.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConventionsToSkeletonTotals {
    pub rows: usize,
    pub conventions_rows: usize,
    pub lemma_rows: usize,
    pub marrow_rows: usize,
    pub skeleton_rows: usize,
    pub first_controls: usize,
    pub linked_rows: usize,
    pub second_records: usize,
}

/// One `[[row]]` entry in `conventions_to_skeleton_controls.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConventionsToSkeletonSpecRow {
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
    pub date: String,
    pub note: String,
}

/// Complete parsed `crates/frob-conformance/registry/conventions_to_skeleton_controls.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConventionsToSkeletonControlsSpec {
    pub schema: String,
    pub totals: ConventionsToSkeletonTotals,
    pub rows: Vec<ConventionsToSkeletonSpecRow>,
}

impl ConventionsToSkeletonControlsSpec {
    /// Load `crates/frob-conformance/registry/conventions_to_skeleton_controls.toml` from `root`.
    pub fn load(root: &Path) -> Result<Self, ConventionsToSkeletonError> {
        let path = root.join(CONVENTIONS_TO_SKELETON_CONTROLS_PATH);
        let bytes = fs::read(&path).map_err(|e| {
            ConventionsToSkeletonError::new(
                "load_conventions_to_skeleton_controls",
                format!("failed reading `{}`: {e}", path.display()),
            )
        })?;
        Self::parse_bytes(&bytes, CONVENTIONS_TO_SKELETON_CONTROLS_PATH)
    }

    /// Parse bytes in the strict `frob_core::registry::toml` subset.
    pub fn parse_bytes(bytes: &[u8], file: &str) -> Result<Self, ConventionsToSkeletonError> {
        let root = toml::parse(bytes).map_err(|e| {
            ConventionsToSkeletonError::new(
                "parse_conventions_to_skeleton_controls",
                format!("{file}: {e}"),
            )
        })?;
        let mut top = Fields::new(root, "conventions_to_skeleton_controls");
        let schema = top.require_str("schema").map_err(|e| {
            ConventionsToSkeletonError::new(
                "parse_conventions_to_skeleton_controls",
                format!("{file}: {e}"),
            )
        })?;
        if schema != CONVENTIONS_TO_SKELETON_CONTROLS_SCHEMA {
            return Err(top.fail(ConventionsToSkeletonError::new(
                "parse_conventions_to_skeleton_controls",
                format!(
                    "{file}: unexpected schema `{schema}` (expected `{CONVENTIONS_TO_SKELETON_CONTROLS_SCHEMA}`)"
                ),
            )));
        }
        let totals_tbl = top.require_table("totals").map_err(|e| {
            ConventionsToSkeletonError::new(
                "parse_conventions_to_skeleton_controls",
                format!("{file}: {e}"),
            )
        })?;
        let totals = parse_totals(totals_tbl, file).map_err(|e| top.fail(e))?;
        let raw_rows = top.require_array("row").map_err(|e| {
            ConventionsToSkeletonError::new(
                "parse_conventions_to_skeleton_controls",
                format!("{file}: {e}"),
            )
        })?;
        let mut rows = Vec::with_capacity(raw_rows.len());
        for (idx, sp) in raw_rows.into_iter().enumerate() {
            let TomlValue::Table(tbl) = sp.value else {
                return Err(top.fail(ConventionsToSkeletonError::new(
                    "parse_conventions_to_skeleton_controls",
                    format!("{file}: row[{idx}] expected table"),
                )));
            };
            rows.push(parse_spec_row(tbl, idx, file).map_err(|e| top.fail(e))?);
        }
        top.finish().map_err(|e| {
            ConventionsToSkeletonError::new(
                "parse_conventions_to_skeleton_controls",
                format!("{file}: {e}"),
            )
        })?;
        Ok(Self {
            schema,
            totals,
            rows,
        })
    }

    #[must_use]
    pub fn get(&self, ka: &str) -> Option<&ConventionsToSkeletonSpecRow> {
        self.rows.iter().find(|r| r.ka == ka)
    }

    #[must_use]
    pub fn row_ids(&self) -> Vec<String> {
        self.rows.iter().map(|r| r.ka.clone()).collect()
    }
}

/// Typed finding emitted by [`audit_conventions_to_skeleton_controls`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ConventionsAuditReason {
    SpecMismatch,
    FirstControlMissing,
    SecondRegistered,
    DuplicateLinkedRecord,
    OwnerDefectMismatch,
    LoaderRuleFailed,
    GateMissing,
    SecondRecordInvalid,
    Ka269SecondControlPremature,
    Ka256InvariantViolated,
}

impl ConventionsAuditReason {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SpecMismatch => "spec-mismatch",
            Self::FirstControlMissing => "first-control-missing",
            Self::SecondRegistered => "second-registered",
            Self::DuplicateLinkedRecord => "duplicate-linked-record",
            Self::OwnerDefectMismatch => "owner-defect-mismatch",
            Self::LoaderRuleFailed => "loader-rule-failed",
            Self::GateMissing => "gate-missing",
            Self::SecondRecordInvalid => "second-record-invalid",
            Self::Ka269SecondControlPremature => "ka269-second-control-premature",
            Self::Ka256InvariantViolated => "ka256-invariant-violated",
        }
    }
}

/// One structured audit finding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConventionsAuditFinding {
    pub ka: String,
    pub nc: Option<String>,
    pub reason: ConventionsAuditReason,
    pub detail: String,
}

impl fmt::Display for ConventionsAuditFinding {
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

/// Per-row audit summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConventionsRowSummary {
    pub ka: String,
    pub chapter: String,
    pub owner_bead: String,
    pub classification: RowClassification,
    pub gate: String,
    pub due: String,
    pub first_nc: String,
    pub second_nc: Option<String>,
}

/// Complete D0 audit report over the 26 rows of Conventions, Lemma, Marrow, and Skeleton.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConventionsToSkeletonAudit {
    pub rows: Vec<ConventionsRowSummary>,
    pub balancer_closed_form_on_file: bool,
    pub findings: Vec<ConventionsAuditFinding>,
}

impl ConventionsToSkeletonAudit {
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

/// Returns `true` when `docs/derivations/balancer-2w-pole.md` contains the closed-form
/// pole derivation (`8.49628` and the wheel-inertia-omitted mutant `9.1698`, `N38b-47`).
#[must_use]
pub fn balancer_closed_form_on_file(workspace_root: &Path) -> bool {
    let Ok(text) = fs::read_to_string(workspace_root.join(BALANCER_DERIVATION_PATH)) else {
        return false;
    };
    text.contains("8.49628") && text.contains("9.1698") && text.contains("I_w/r^2")
}

/// Audit all 26 rows (`N38b-30` Acceptance Criteria 1..4) plus `KA-256` verification.
#[must_use]
pub fn audit_conventions_to_skeleton_controls(
    spec: &ConventionsToSkeletonControlsSpec,
    plan_time: &ControlObligationsPlanTime,
    known_answers: &KnownAnswers,
    controls: &Controls,
    gates: &GateRegistry,
    workspace_root: &Path,
) -> ConventionsToSkeletonAudit {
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

    let closed_form_present = balancer_closed_form_on_file(workspace_root);

    for row in &spec.rows {
        let ka_row = ka_by_id.get(row.ka.as_str()).copied();
        let seeded: Vec<&Control> = controls_by_seed
            .get(row.ka.as_str())
            .cloned()
            .unwrap_or_default();

        // Check every control seeded by this KA row against gate existence & loader rules.
        for ctrl in &seeded {
            if ctrl.gate.is_empty() {
                findings.push(ConventionsAuditFinding {
                    ka: row.ka.clone(),
                    nc: Some(ctrl.id.clone()),
                    reason: ConventionsAuditReason::GateMissing,
                    detail: "control names no gate".to_owned(),
                });
            } else {
                for gid in &ctrl.gate {
                    if !gates.is_control_target(gid) {
                        findings.push(ConventionsAuditFinding {
                            ka: row.ka.clone(),
                            nc: Some(ctrl.id.clone()),
                            reason: ConventionsAuditReason::GateMissing,
                            detail: format!("gate `{gid}` absent from registries/gates.toml"),
                        });
                    }
                }
            }
            if !control_passes_loader_rule(ctrl, gates, ka_row, workspace_root) {
                findings.push(ConventionsAuditFinding {
                    ka: row.ka.clone(),
                    nc: Some(ctrl.id.clone()),
                    reason: ConventionsAuditReason::LoaderRuleFailed,
                    detail: "control failed N38b-28 loader rule".to_owned(),
                });
            }
        }

        // First control must be present, marked `registered = true`, name the row's gate,
        // and carry the expected owner/N38b-30 defect tokens.
        let registered_records: Vec<&Control> = seeded
            .iter()
            .copied()
            .filter(|c| c.registered == Some(true))
            .collect();
        if registered_records.is_empty() {
            findings.push(ConventionsAuditFinding {
                ka: row.ka.clone(),
                nc: Some(row.first_nc.clone()),
                reason: ConventionsAuditReason::FirstControlMissing,
                detail: format!(
                    "expected first control `{}` with registered = true for {}",
                    row.first_nc, row.ka
                ),
            });
        } else if registered_records.len() > 1 {
            findings.push(ConventionsAuditFinding {
                ka: row.ka.clone(),
                nc: Some(registered_records[1].id.clone()),
                reason: ConventionsAuditReason::SecondRegistered,
                detail: format!(
                    "row {} has {} records with registered = true (only first control may carry registered = true)",
                    row.ka,
                    registered_records.len()
                ),
            });
        }

        match controls.get(&row.first_nc) {
            None => findings.push(ConventionsAuditFinding {
                ka: row.ka.clone(),
                nc: Some(row.first_nc.clone()),
                reason: ConventionsAuditReason::FirstControlMissing,
                detail: format!(
                    "first control `{}` missing from controls.toml",
                    row.first_nc
                ),
            }),
            Some(first) => {
                if first.seed != row.ka {
                    findings.push(ConventionsAuditFinding {
                        ka: row.ka.clone(),
                        nc: Some(first.id.clone()),
                        reason: ConventionsAuditReason::FirstControlMissing,
                        detail: format!("first control seed `{}` != `{}`", first.seed, row.ka),
                    });
                }
                if first.registered != Some(true) {
                    findings.push(ConventionsAuditFinding {
                        ka: row.ka.clone(),
                        nc: Some(first.id.clone()),
                        reason: ConventionsAuditReason::FirstControlMissing,
                        detail: "first control must carry registered = true".to_owned(),
                    });
                }
                if !first.gate.iter().any(|g| g == &row.gate) {
                    findings.push(ConventionsAuditFinding {
                        ka: row.ka.clone(),
                        nc: Some(first.id.clone()),
                        reason: ConventionsAuditReason::GateMissing,
                        detail: format!(
                            "first control gates {:?} do not include `{}`",
                            first.gate, row.gate
                        ),
                    });
                }
                if kind_str(first.kind) != row.first_kind {
                    findings.push(ConventionsAuditFinding {
                        ka: row.ka.clone(),
                        nc: Some(first.id.clone()),
                        reason: ConventionsAuditReason::OwnerDefectMismatch,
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
                        findings.push(ConventionsAuditFinding {
                            ka: row.ka.clone(),
                            nc: Some(first.id.clone()),
                            reason: ConventionsAuditReason::OwnerDefectMismatch,
                            detail: format!(
                                "first control `{}` defect/expect missing expected token `{tok}`",
                                first.id
                            ),
                        });
                    }
                }
            }
        }

        // Classification-specific checks.
        match row.classification {
            RowClassification::FirstControl => {
                if seeded.len() != 1 {
                    findings.push(ConventionsAuditFinding {
                        ka: row.ka.clone(),
                        nc: None,
                        reason: ConventionsAuditReason::SpecMismatch,
                        detail: format!(
                            "first-control row {} expected 1 record, found {}",
                            row.ka,
                            seeded.len()
                        ),
                    });
                }
            }
            RowClassification::Linked => {
                // Linked rows MUST have exactly ONE record; a second record (especially carrying
                // the owner's defect text) is rejected as `duplicate-linked-record`.
                if seeded.len() != 1 {
                    let dup_nc = seeded
                        .iter()
                        .find(|c| c.id != row.first_nc)
                        .map(|c| c.id.clone());
                    findings.push(ConventionsAuditFinding {
                        ka: row.ka.clone(),
                        nc: dup_nc,
                        reason: ConventionsAuditReason::DuplicateLinkedRecord,
                        detail: format!(
                            "linked row {} must have exactly one control record (found {}); duplicate linked record rejected",
                            row.ka,
                            seeded.len()
                        ),
                    });
                }
            }
            RowClassification::SecondRecord => {
                match row.second_disposition {
                    SecondDisposition::Registered => {
                        let Some(ref sec_id) = row.second_nc else {
                            findings.push(ConventionsAuditFinding {
                                ka: row.ka.clone(),
                                nc: None,
                                reason: ConventionsAuditReason::SecondRecordInvalid,
                                detail: "registered second record omits second_nc".to_owned(),
                            });
                            continue;
                        };
                        match controls.get(sec_id) {
                            None => findings.push(ConventionsAuditFinding {
                                ka: row.ka.clone(),
                                nc: Some(sec_id.clone()),
                                reason: ConventionsAuditReason::SecondRecordInvalid,
                                detail: format!(
                                    "second control `{sec_id}` missing from controls.toml"
                                ),
                            }),
                            Some(sec) => {
                                if sec.seed != row.ka {
                                    findings.push(ConventionsAuditFinding {
                                        ka: row.ka.clone(),
                                        nc: Some(sec.id.clone()),
                                        reason: ConventionsAuditReason::SecondRecordInvalid,
                                        detail: format!(
                                            "second control seed `{}` != `{}`",
                                            sec.seed, row.ka
                                        ),
                                    });
                                }
                                if sec.registered != Some(false) {
                                    findings.push(ConventionsAuditFinding {
                                        ka: row.ka.clone(),
                                        nc: Some(sec.id.clone()),
                                        reason: ConventionsAuditReason::SecondRegistered,
                                        detail: "second record must carry registered = false (only first control carries registered = true)".to_owned(),
                                    });
                                }
                                if !sec.gate.iter().any(|g| g == &row.gate) {
                                    findings.push(ConventionsAuditFinding {
                                        ka: row.ka.clone(),
                                        nc: Some(sec.id.clone()),
                                        reason: ConventionsAuditReason::GateMissing,
                                        detail: format!(
                                            "second control gates {:?} do not include `{}`",
                                            sec.gate, row.gate
                                        ),
                                    });
                                }
                                if kind_str(sec.kind) != row.proposal_kind {
                                    findings.push(ConventionsAuditFinding {
                                        ka: row.ka.clone(),
                                        nc: Some(sec.id.clone()),
                                        reason: ConventionsAuditReason::SecondRecordInvalid,
                                        detail: format!(
                                            "second control kind `{}` != expected `{}`",
                                            kind_str(sec.kind),
                                            row.proposal_kind
                                        ),
                                    });
                                }
                                // AC 4: KA-269's second control (wheel inertia omitted) MUST remain
                                // an obligation until the closed form is on file.
                                if row.ka == "KA-269"
                                    && !closed_form_present
                                    && sec.state != ControlState::Obligation
                                {
                                    findings.push(ConventionsAuditFinding {
                                        ka: row.ka.clone(),
                                        nc: Some(sec.id.clone()),
                                        reason: ConventionsAuditReason::Ka269SecondControlPremature,
                                        detail: "KA-269 second control (wheel inertia omitted) must stay state = obligation until balancer closed form is on file".to_owned(),
                                    });
                                }
                            }
                        }
                    }
                    SecondDisposition::Declined => {
                        if !is_valid_iso_date(&row.date) || row.note.trim().is_empty() {
                            findings.push(ConventionsAuditFinding {
                                ka: row.ka.clone(),
                                nc: None,
                                reason: ConventionsAuditReason::SecondRecordInvalid,
                                detail:
                                    "declined proposal requires valid ISO date and non-empty note"
                                        .to_owned(),
                            });
                        }
                    }
                    SecondDisposition::Obligation => {
                        if row.ka != "KA-269" {
                            findings.push(ConventionsAuditFinding {
                                ka: row.ka.clone(),
                                nc: None,
                                reason: ConventionsAuditReason::SecondRecordInvalid,
                                detail: "only KA-269 may defer second control as obligation"
                                    .to_owned(),
                            });
                        }
                    }
                    other => findings.push(ConventionsAuditFinding {
                        ka: row.ka.clone(),
                        nc: None,
                        reason: ConventionsAuditReason::SecondRecordInvalid,
                        detail: format!(
                            "unexpected second_disposition `{}` for differing row",
                            other.as_str()
                        ),
                    }),
                }
            }
        }

        rows.push(ConventionsRowSummary {
            ka: row.ka.clone(),
            chapter: row.chapter.clone(),
            owner_bead: row.owner_bead.clone(),
            classification: row.classification,
            gate: row.gate.clone(),
            due: row.due.clone(),
            first_nc: row.first_nc.clone(),
            second_nc: row.second_nc.clone(),
        });
    }

    // Verify KA-256 (Marrow convention parity with fs-ga): already names M2, M5, M6
    // (the three catching N13-18 mutations) and needs no control from N38b-30.
    if let Some(ka256) = ka_by_id.get("KA-256") {
        let text = &ka256.control.text;
        for req in ["N13-18:M2", "N13-18:M5", "N13-18:M6"] {
            if !text.contains(req) {
                findings.push(ConventionsAuditFinding {
                    ka: "KA-256".to_owned(),
                    nc: None,
                    reason: ConventionsAuditReason::Ka256InvariantViolated,
                    detail: format!("KA-256 control text missing required parity plant `{req}`"),
                });
            }
        }
        for forbidden in [
            "N13-18:M1",
            "N13-18:M3",
            "N13-18:M4",
            "N13-18:M7",
            "N13-18:M8",
        ] {
            if text.contains(forbidden) {
                findings.push(ConventionsAuditFinding {
                    ka: "KA-256".to_owned(),
                    nc: None,
                    reason: ConventionsAuditReason::Ka256InvariantViolated,
                    detail: format!(
                        "KA-256 control text must not admit non-parity mutation `{forbidden}`"
                    ),
                });
            }
        }
    }

    ConventionsToSkeletonAudit {
        rows,
        balancer_closed_form_on_file: closed_form_present,
        findings,
    }
}

fn verify_spec_integrity(
    spec: &ConventionsToSkeletonControlsSpec,
    plan_time: &ControlObligationsPlanTime,
    findings: &mut Vec<ConventionsAuditFinding>,
) {
    let mut expected_all: Vec<&str> = Vec::with_capacity(26);
    expected_all.extend_from_slice(CONVENTIONS_ROWS);
    expected_all.extend_from_slice(LEMMA_ROWS);
    expected_all.extend_from_slice(MARROW_ROWS);
    expected_all.extend_from_slice(SKELETON_ROWS);

    if spec.rows.len() != 26 || spec.totals.rows != 26 {
        findings.push(ConventionsAuditFinding {
            ka: "SUITE".to_owned(),
            nc: None,
            reason: ConventionsAuditReason::SpecMismatch,
            detail: format!(
                "expected 26 rows (6+6+7+7), found spec.rows={} totals.rows={}",
                spec.rows.len(),
                spec.totals.rows
            ),
        });
    }

    let actual_ids: Vec<&str> = spec.rows.iter().map(|r| r.ka.as_str()).collect();
    if actual_ids != expected_all {
        findings.push(ConventionsAuditFinding {
            ka: "SUITE".to_owned(),
            nc: None,
            reason: ConventionsAuditReason::SpecMismatch,
            detail: format!("spec row list {actual_ids:?} != expected {expected_all:?}"),
        });
    }

    // Verify 25 plan-time rows match control_obligations_plan_time.toml chapters (6, 6, 6, 7).
    for (ch_name, expected_rows) in [
        ("Conventions", CONVENTIONS_ROWS),
        ("Lemma", LEMMA_ROWS),
        ("Marrow", &MARROW_ROWS[1..]),
        ("Skeleton", SKELETON_ROWS),
    ] {
        match plan_time.chapters.iter().find(|c| c.name == ch_name) {
            None => findings.push(ConventionsAuditFinding {
                ka: "SUITE".to_owned(),
                nc: None,
                reason: ConventionsAuditReason::SpecMismatch,
                detail: format!("plan_time missing chapter `{ch_name}`"),
            }),
            Some(ch) => {
                let pt_rows: Vec<&str> = ch.rows.iter().map(String::as_str).collect();
                if pt_rows != expected_rows {
                    findings.push(ConventionsAuditFinding {
                        ka: "SUITE".to_owned(),
                        nc: None,
                        reason: ConventionsAuditReason::SpecMismatch,
                        detail: format!(
                            "plan_time `{ch_name}` rows {pt_rows:?} != expected {expected_rows:?}"
                        ),
                    });
                }
            }
        }
    }

    // Verify exact 7 / 7 / 12 tally.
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
    if first != FIRST_CONTROL_ROWS
        || linked != LINKED_ROWS
        || second != SECOND_RECORD_ROWS
        || spec.totals.first_controls != 7
        || spec.totals.linked_rows != 7
        || spec.totals.second_records != 12
    {
        findings.push(ConventionsAuditFinding {
            ka: "SUITE".to_owned(),
            nc: None,
            reason: ConventionsAuditReason::SpecMismatch,
            detail: format!("tally mismatch: first={first:?} linked={linked:?} second={second:?}"),
        });
    }

    // Strict KA numeric order.
    let mut prev = 0u64;
    for r in &spec.rows {
        let n = ka_number(&r.ka).unwrap_or(0);
        if n <= prev {
            findings.push(ConventionsAuditFinding {
                ka: r.ka.clone(),
                nc: None,
                reason: ConventionsAuditReason::SpecMismatch,
                detail: format!("row `{}` is out of KA numeric order", r.ka),
            });
        }
        prev = n;
    }
}

// ============================================================================
// Pure closed-form wrong-value calculators (N38b-30 Test Plan)
// ============================================================================

/// `KA-202`: periodic process firing count up to clock `n` (`floor((n - phi)/N) + 1` for `n >= phi`,
/// and `0` before the first firing `n < phi`, per `N13-06`).
/// When `omit_plus_one` is true, returns `floor((n - phi)/N)` for `n >= phi` (one short for every `n >= phi`).
#[must_use]
pub fn ka202_periodic_firings(n: i64, phi: i64, period: i64, omit_plus_one: bool) -> i64 {
    if period <= 0 || n < phi {
        return 0;
    }
    let q = (n - phi).div_euclid(period);
    if omit_plus_one { q } else { q + 1 }
}

/// `KA-202` (`NC-1873` owner mutant): pure binary `f64` time comparison `t >= t0 + k * T`
/// without any forced drift. Restricts to positive finite clock rates and returns `0` before the
/// first firing (`n < phi`). Agrees with exact rational arithmetic when `f64` does not round below
/// the boundary (e.g. `n = 120, phi = 0, L = 1200` and `n = 10^12, phi = 0, L = 1200`), and
/// genuinely misses one firing at `n = 10^12, L = 13_200, phi = 320, rate = 30 Hz` (`N = 440`),
/// where `t = 10^12 / 13_200 < 320 / 13_200 + 2_272_727_272 * (1 / 30)` by one ULP.
#[must_use]
pub fn ka202_periodic_firings_f64(n: i64, phi: i64, base_hz: f64, rate_hz: f64) -> i64 {
    if !base_hz.is_finite() || base_hz <= 0.0 || !rate_hz.is_finite() || rate_hz <= 0.0 || n < phi {
        return 0;
    }
    let t = (n as f64) / base_hz;
    let t0 = (phi as f64) / base_hz;
    let period = 1.0_f64 / rate_hz;
    if t < t0 {
        return 0;
    }
    let mut k = ((t - t0) / period).floor() as i64;
    while t >= t0 + ((k + 1) as f64) * period {
        k += 1;
    }
    while k > 0 && t < t0 + (k as f64) * period {
        k -= 1;
    }
    k + 1
}

/// `KA-204`: boundary impulse of `impulse_ns` over two adjacent windows of width `dt_s`.
/// Half-open `(a, b]` attributes the boundary impulse to one window `(20, 0)`; closed `[a, b]`
/// counts the boundary impulse in both adjacent windows `(20, 20)`.
#[must_use]
pub fn ka204_boundary_window_forces(
    impulse_ns: &Rat,
    dt_s: &Rat,
    closed_closed: bool,
) -> (Rat, Rat) {
    let f = impulse_ns / dt_s;
    if closed_closed {
        (f.clone(), f)
    } else {
        (f, Rat::zero())
    }
}

/// `KA-226`: ratio of partial sum `Σ_{i=1..=m} term(i)` to `alpha` (`m/(m+1)` clean vs
/// `Σ 1/i^2 -> pi^2/6 ≈ 1.644934` under `alpha/i^2` mutant).
#[must_use]
pub fn ka226_level_series_ratio_f64(m: u64, inverse_square: bool) -> f64 {
    let mut s = 0.0_f64;
    for i in 1..=m {
        let fi = i as f64;
        if inverse_square {
            s += 1.0 / (fi * fi);
        } else {
            s += 1.0 / (fi * (fi + 1.0));
        }
    }
    s
}

/// `KA-239`: translation of `g * g^-1` for `R = R_z(pi/2)`, `p = (1, 0, 0) m`.
/// Clean `(R^T, -R^T p)` gives `(0, 0, 0)`; unrotated inverse `(R^T, -p)` gives `(1, -1, 0)`.
#[must_use]
pub fn ka239_quarter_turn_inverse_translation(unrotated_inverse: bool) -> [i64; 3] {
    // R_z(pi/2) = [[0, -1, 0], [1, 0, 0], [0, 0, 1]], p = (1, 0, 0).
    let r = [[0_i64, -1, 0], [1, 0, 0], [0, 0, 1]];
    let rt = [[0_i64, 1, 0], [-1, 0, 0], [0, 0, 1]];
    let p = [1_i64, 0, 0];
    let mul = |m: [[i64; 3]; 3], v: [i64; 3]| -> [i64; 3] {
        [
            m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2],
            m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2],
            m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2],
        ]
    };
    let t_inv = if unrotated_inverse {
        [-p[0], -p[1], -p[2]]
    } else {
        let rtp = mul(rt, p);
        [-rtp[0], -rtp[1], -rtp[2]]
    };
    let r_tinv = mul(r, t_inv);
    [p[0] + r_tinv[0], p[1] + r_tinv[1], p[2] + r_tinv[2]]
}

/// `KA-241`: inverse Cayley round trip `cay^-1(cay(x))` on `so(3)` via exact quaternion vector part.
/// When `omit_factor_two` is true, omits the factor `2` in `2 * v / w`, returning `x / 2`.
#[must_use]
pub fn ka241_cayley_roundtrip_so3(x: [f64; 3], omit_factor_two: bool) -> [f64; 3] {
    // Cayley quaternion (unnormalized): q = (1, x/2); ratio v/w = x/2 is invariant to normalization.
    let n2 = 1.0 + 0.25 * (x[0] * x[0] + x[1] * x[1] + x[2] * x[2]);
    let inv_n = 1.0 / n2.sqrt();
    let qw = inv_n;
    let qv = [0.5 * x[0] * inv_n, 0.5 * x[1] * inv_n, 0.5 * x[2] * inv_n];
    let scale = if omit_factor_two { 1.0 } else { 2.0 };
    [scale * qv[0] / qw, scale * qv[1] / qw, scale * qv[2] / qw]
}

/// `KA-262`: mass-spiral multiplier at exact rational `kappa` (`2943/5000` or `59/100`).
/// Clean: `1 / (1 - kappa)`. First-order mutant: `1 + kappa`. Zero-gain mutant: `1`.
#[must_use]
pub fn ka262_mass_spiral_multiplier(kappa: &Rational, mode: &str) -> Rational {
    let one = Rational::from_i64(1);
    match mode {
        "zero" => one,
        "first-order" => one.add(kappa).expect("1 + kappa"),
        _ => one
            .div(&one.sub(kappa).expect("1 - kappa"))
            .expect("1 / (1 - kappa)"),
    }
}

/// `KA-269`: open-loop unstable pole of `balancer-2w` (`m_b=10, l=0.30, I_b=0.20, m_w=2, I_w=0.01,
/// r=0.10, g=9.81`). Returns `p^2` (negative when gravity reversed) and `Some(p)` when `p^2 > 0`.
#[must_use]
pub fn ka269_balancer_pole(gravity_reversed: bool, omit_wheel_inertia: bool) -> (f64, Option<f64>) {
    let m_b = 10.0_f64;
    let l = 0.30_f64;
    let i_b = 0.20_f64;
    let m_w = 2.0_f64;
    let i_w = 0.01_f64;
    let r_w = 0.10_f64;
    let g = if gravity_reversed {
        -9.81_f64
    } else {
        9.81_f64
    };
    let wheel_eq = if omit_wheel_inertia {
        0.0
    } else {
        i_w / (r_w * r_w)
    };
    let m_e = m_b + m_w + wheel_eq;
    let denom = i_b + m_b * l * l - (m_b * l).powi(2) / m_e;
    let p2 = (m_b * g * l) / denom;
    let p = (p2 > 0.0).then(|| p2.sqrt());
    (p2, p)
}

// ============================================================================
// Executable KA-210 planted-input evaluator (wired into control_runner)
// ============================================================================

/// Evaluate the two `KA-210` `planted-input` controls (`NC-1878`, `NC-1879`) against the real
/// `compendium::d6::docking_query_feasible` oracle and `frob_core::proof::AliasPairPayload` check.
#[must_use]
pub fn evaluate_ka210_planted_input(text: &str) -> ControlEval {
    let tbl = match toml::parse(text.as_bytes()) {
        Ok(t) => t,
        Err(e) => {
            return ControlEval::Stale {
                detail: format!("ka210 fixture parse error: {e}"),
            };
        }
    };
    if tbl.get("fixture_kind").and_then(TomlValue::as_str) != Some("synthetic")
        || tbl.get("ka").and_then(TomlValue::as_str) != Some("KA-210")
    {
        return ControlEval::Stale {
            detail: "ka210 fixture missing synthetic/KA-210 header".to_owned(),
        };
    }
    let get_i64 = |k: &str| tbl.get(k).and_then(TomlValue::as_int);
    let get_str_vec = |k: &str| -> Option<Vec<String>> {
        tbl.get(k).and_then(TomlValue::as_array).and_then(|arr| {
            arr.iter()
                .map(|sp| sp.value.as_str().map(str::to_owned))
                .collect::<Option<Vec<_>>>()
        })
    };
    let (Some(u_num), Some(u_den), Some(e_num), Some(e_den)) = (
        get_i64("u_max_num"),
        get_i64("u_max_den"),
        get_i64("eps_num"),
        get_i64("eps_den"),
    ) else {
        return ControlEval::Stale {
            detail: "ka210 fixture missing rational query bounds".to_owned(),
        };
    };
    let Some(packet_on_time) = tbl.get("packet_on_time").and_then(TomlValue::as_bool) else {
        return ControlEval::Stale {
            detail: "ka210 fixture missing packet_on_time".to_owned(),
        };
    };
    let (Some(world_a), Some(world_b), Some(obs_a), Some(obs_b), Some(succ_a), Some(succ_b)) = (
        tbl.get("world_a").and_then(TomlValue::as_str),
        tbl.get("world_b").and_then(TomlValue::as_str),
        get_str_vec("observation_set_a"),
        get_str_vec("observation_set_b"),
        get_str_vec("success_set_a"),
        get_str_vec("success_set_b"),
    ) else {
        return ControlEval::Stale {
            detail: "ka210 fixture missing alias-pair payload fields".to_owned(),
        };
    };

    let query = DockingQuery {
        u_max: r(u_num, u_den),
        eps: r(e_num, e_den),
        gains: vec![ri(1), ri(2)],
        packet_on_time,
        pos_tol: ri(0),
        require_v2_nonneg: false,
    };
    let pair = AliasPairPayload {
        world_a: world_a.to_owned(),
        world_b: world_b.to_owned(),
        observation_set_a: obs_a,
        observation_set_b: obs_b,
        success_set_a: succ_a,
        success_set_b: succ_b,
        scope: AliasScope::AllAdmittedProbes,
    };
    if let Err(e) = pair.validate_shape() {
        return ControlEval::Failed {
            observed: format!("KA-210 reject: alias-pair shape invalid: {e:?}"),
        };
    }
    if pair.observation_set_a != pair.observation_set_b {
        return ControlEval::Failed {
            observed: "KA-210 reject: packet histories differ between world_a and world_b"
                .to_owned(),
        };
    }
    if query.packet_on_time || pair.observation_set_a != ["[]", "[]", "[]"] {
        let feasible = docking_query_feasible(&query);
        return ControlEval::Failed {
            observed: format!(
                "KA-210 reject: arrival edited on time (packet_on_time={}, feasible={feasible}); exclusion witness invalid",
                query.packet_on_time
            ),
        };
    }
    if docking_query_feasible(&query) {
        return ControlEval::Failed {
            observed: "KA-210 reject: docking query is feasible; exclusion witness invalid"
                .to_owned(),
        };
    }
    ControlEval::DidNotFail {
        detail: "clean KA-210 late-packet exclusion bundle accepted".to_owned(),
    }
}

// ============================================================================
// Real executable evaluators for all frob-conformance-hosted mutation controls
// (wired directly into g0_laws, g1_known_answers, and g3_metamorphic!)
// ============================================================================

/// `KA-198` (`NC-1872`): pseudo-inertia round trip `I_bar -> Sigma -> I_bar` in exact rationals.
pub fn eval_ka_198() -> Result<String, String> {
    let inertia = mat3_diag(&[ri(2), ri(3), ri(4)]);
    #[cfg(feature = "nc-1872")]
    let sigma = inertia.clone();
    #[cfg(not(feature = "nc-1872"))]
    let sigma = d1::sigma_from_rotational_inertia(&inertia);
    let recovered = d1::rotational_inertia_from_sigma(&sigma);
    if recovered != inertia {
        return Err(format!(
            "KA-198 failed: pseudo-inertia round trip returned diag({}, {}, {}) != diag(2, 3, 4)",
            recovered[0][0], recovered[1][1], recovered[2][2]
        ));
    }
    let p = d1::pseudo_inertia_from_rotational(&ri(1), &vec3_zero(), &inertia);
    if !d1::pseudo_inertia_is_consistent(&p) {
        return Err("KA-198 failed: consistent inertia rejected as non-PD".to_owned());
    }
    Ok("diag(2,3,4)".to_owned())
}

/// `KA-202` (`NC-1873` owner f64 drift at `n = 10^12`; `NC-1874` N38b-30 omitted `+ 1`).
pub fn eval_ka_202() -> Result<String, String> {
    // All test instants satisfy N13-06's `n <= 10^12` bound for a 30 Hz process:
    //   1. (n=120, phi=0, N=40, L=1200): closed-form check (exact=4; NC-1874 omits `+ 1` -> 3).
    //   2. (n=10, phi=20, N=40, L=1200): pre-first-firing boundary (exact=0).
    //   3. (n=10^12, phi=0, N=40, L=1200): control at n=10^12 where binary f64 agrees (25_000_000_001).
    //   4. (n=10^12, phi=320, N=440, L=13_200 = lcm(400, 100, 30, 11)): exact firing instant right at
    //      n=10^12 where pure IEEE-754 f64 `t >= phi/L + k*(1/30)` misses by 1 ULP
    //      (2_272_727_272 against exact 2_272_727_273).
    let cases: [(i64, i64, i64, f64); 4] = [
        (120, 0, 40, 1200.0),
        (10, 20, 40, 1200.0),
        (1_000_000_000_000, 0, 40, 1200.0),
        (1_000_000_000_000, 320, 440, 13_200.0),
    ];
    let mut recorded = Vec::with_capacity(cases.len());
    for (n, phi, period, base_hz) in cases {
        let exact = ka202_periodic_firings(n, phi, period, false);

        #[cfg(feature = "nc-1874")]
        let observed = ka202_periodic_firings(n, phi, period, true);
        #[cfg(all(not(feature = "nc-1874"), feature = "nc-1873"))]
        let observed = ka202_periodic_firings_f64(n, phi, base_hz, 30.0);
        #[cfg(all(not(feature = "nc-1874"), not(feature = "nc-1873")))]
        let observed = {
            let _ = base_hz;
            ka202_periodic_firings(n, phi, period, false)
        };

        if observed != exact {
            return Err(format!(
                "KA-202 failed: firing count at n={n}, phi={phi}, N={period}, L={base_hz} reported {observed} instead of {exact}"
            ));
        }
        recorded.push(observed.to_string());
    }
    Ok(recorded.join(","))
}

/// `KA-203` (`NC-1875`): replay from checkpoint taken just after shutter opens preserves queued packets.
pub fn eval_ka_203() -> Result<String, String> {
    let reference_history: Vec<(u64, &str)> = vec![
        (10, "shutter-open"),
        (12, "imu-pkt-1"),
        (15, "cam-pkt-1"),
        (18, "ctrl-update-1"),
    ];
    // Checkpoint taken at tick 11 with pending queue [12: imu-pkt-1, 15: cam-pkt-1].
    #[cfg(feature = "nc-1875")]
    let restored_queue: Vec<(u64, &str)> = Vec::new();
    #[cfg(not(feature = "nc-1875"))]
    let restored_queue: Vec<(u64, &str)> = vec![(12, "imu-pkt-1"), (15, "cam-pkt-1")];

    let mut replayed: Vec<(u64, &str)> = vec![(10, "shutter-open")];
    replayed.extend(restored_queue);
    replayed.push((18, "ctrl-update-1"));

    if replayed != reference_history {
        return Err(format!(
            "KA-203 failed: checkpoint replay packet history differs (len {} vs {}): pending queue omitted",
            replayed.len(),
            reference_history.len()
        ));
    }
    Ok("4-events-identical".to_owned())
}

/// `KA-204` (`NC-1876`): half-open exposure window `(a, b]` counts 0.2 N·s boundary impulse once (20 N).
pub fn eval_ka_204() -> Result<String, String> {
    let (w1, w2) = ka204_boundary_window_forces(&r(1, 5), &r(1, 100), cfg!(feature = "nc-1876"));
    if w1 != ri(20) || w2 != ri(0) {
        return Err(format!(
            "KA-204 failed: closed-closed window counted 0.2 N*s boundary impulse in both windows ({w1} N and {w2} N against 20 N and 0 N)"
        ));
    }
    Ok("20N,0N".to_owned())
}

/// `KA-205` (`NC-1877`): timeliness judged strictly by arrival instant, never capture timestamp.
pub fn eval_ka_205() -> Result<String, String> {
    let capture_tick = 1_u64;
    let decision2_tick = 2_u64;
    let command3_tick = 3_u64;
    let on_time_arrival = 1_u64;
    let late_arrival = 4_u64;

    let is_admitted = |capture: u64, arrival: u64| -> bool {
        #[cfg(feature = "nc-1877")]
        let key = capture;
        #[cfg(not(feature = "nc-1877"))]
        let key = {
            let _ = capture;
            arrival
        };
        key < decision2_tick
    };

    let early_ok = is_admitted(capture_tick, on_time_arrival);
    let late_used = is_admitted(capture_tick, late_arrival);
    if !early_ok || late_used || late_arrival <= command3_tick {
        return Err(format!(
            "KA-205 failed: late packet (capture={capture_tick}, arrival={late_arrival} > cmd3={command3_tick}) was admitted={late_used} (judged by capture timestamp instead of arrival)"
        ));
    }
    Ok("on-time=true,late=false".to_owned())
}

/// `KA-224` (`NC-1882`): polarity table survival across all twelve moves of
/// `compendium::d6::polarity_evaluate_twelve_moves`.
pub fn eval_ka_224() -> Result<String, String> {
    let moves = polarity_evaluate_twelve_moves();
    if moves.len() != 12 {
        return Err(format!(
            "KA-224 failed: expected 12 polarity moves, got {}",
            moves.len()
        ));
    }
    let mut survives_count = 0usize;
    let mut recheck_count = 0usize;
    for m in &moves {
        // Under NC-1882, flip the table entry for inclusion under a growing world set (`W` grows)
        // from `MustRecheck` to `Survives`; the live `docking_query_feasible` check disproves it.
        #[cfg(feature = "nc-1882")]
        let table_prediction = if m.label == "in:W-grows(eps=3/8)" {
            PolarityPrediction::Survives
        } else {
            m.prediction
        };
        #[cfg(not(feature = "nc-1882"))]
        let table_prediction = m.prediction;

        match table_prediction {
            PolarityPrediction::Survives => {
                if m.evaluated_included != m.base_included {
                    return Err(format!(
                        "KA-224 failed: polarity table predicted Survives on `{}` but fresh docking oracle flipped inclusion ({} -> {})",
                        m.label, m.base_included, m.evaluated_included
                    ));
                }
                survives_count += 1;
            }
            PolarityPrediction::MustRecheck => {
                recheck_count += 1;
            }
        }
    }
    if survives_count != 6 || recheck_count != 6 {
        return Err(format!(
            "KA-224 failed: expected 6 Survives + 6 MustRecheck polarity moves, got {survives_count}+{recheck_count}"
        ));
    }
    Ok("12-moves-verified".to_owned())
}

/// `KA-226` (`NC-1884`): delegates directly to `tiers::builtins::check_level_series_exact`.
pub fn eval_ka_226() -> Result<String, String> {
    let sum = check_level_series_exact(500)?;
    Ok(sum.to_string())
}

/// `KA-240` (`NC-1886` wrong small-angle arm; `NC-1887` Cayley numerator `I + x`).
pub fn eval_ka_240() -> Result<String, String> {
    // 1. Small-angle retraction dτ(0) = I check on SO(3) via Rodrigues map at θ = 1e-6 rad:
    //    (exp(θ e_1)_{2,1} - exp(θ e_1)_{1,2}) / (2 θ) = sin(θ) / θ -> 1.
    let theta = 1.0e-6_f64;
    let exp_x_sin_coeff = {
        #[cfg(feature = "nc-1886")]
        {
            // Wrong small-angle arm halves linear term: 0.5 - theta^2 / 6 instead of 1 - theta^2 / 6.
            0.5_f64 - theta * theta / 6.0
        }
        #[cfg(not(feature = "nc-1886"))]
        {
            1.0_f64 - theta * theta / 6.0
        }
    };
    let r21 = exp_x_sin_coeff * theta;
    let r12 = -r21;
    let dtau_0_scale = (r21 - r12) / (2.0 * theta);
    let ref_sinc = theta.sin() / theta;
    if (dtau_0_scale - ref_sinc).abs() > 1.0e-9 {
        return Err(format!(
            "KA-240 failed: wrong small-angle arm gave dtau(0) scale {dtau_0_scale} against sin(theta)/theta = {ref_sinc}"
        ));
    }

    // 2. Cayley retraction symmetry tau(x) * tau(-x) = I at x = (1/2, 0, 0).
    let w = [r(1, 2), Rat::zero(), Rat::zero()];
    let neg_w = [r(-1, 2), Rat::zero(), Rat::zero()];
    let cay = |v: &[Rat; 3]| -> [[Rat; 3]; 3] {
        #[cfg(feature = "nc-1887")]
        let c = {
            // Mutated numerator I + x instead of I + x/2: (I - w_hat/2)^-1 * (I + w_hat)
            // breaks orthogonality and tau(x) * tau(-x) = I.
            let num =
                crate::compendium::rat::mat3_add(&mat3_eye(), &crate::compendium::rat::hat3(v));
            mat3_mul(&d1::inv_eye_minus_half_hat(v), &num)
        };
        #[cfg(not(feature = "nc-1887"))]
        let c = d1::cayley_so3(v);
        c
    };
    let prod = mat3_mul(&cay(&w), &cay(&neg_w));
    if prod != mat3_eye() {
        return Err(format!(
            "KA-240 failed: Cayley tau(x)*tau(-x) != identity (diag[1,1]={})",
            prod[1][1]
        ));
    }
    Ok("tau(0)=e,dtau(0)=I,tau(x)*tau(-x)=e".to_owned())
}

/// `KA-241` (`NC-1888` wrong chart cut; `NC-1889` inverse Cayley without factor 2).
pub fn eval_ka_241() -> Result<String, String> {
    // 1. Chart cut check for log(exp(x)) = x inside injectivity radius (theta = 2.5 rad < pi),
    //    independently recovering the angle from the Rodrigues rotation matrix (cos θ, sin θ).
    let theta_in = 2.5_f64;
    let (s, c) = theta_in.sin_cos();
    let recovered_principal = s.atan2(c);
    #[cfg(feature = "nc-1888")]
    let log_theta = recovered_principal - 2.0 * std::f64::consts::PI;
    #[cfg(not(feature = "nc-1888"))]
    let log_theta = recovered_principal;
    if (log_theta - theta_in).abs() > 1.0e-12 {
        return Err(format!(
            "KA-241 failed: wrong chart cut returned log angle {log_theta:.6} instead of {theta_in:.6}"
        ));
    }

    // 2. Inverse Cayley round trip at x = (0.3, -0.2, 0.1).
    let x = [0.3_f64, -0.2, 0.1];
    let back = ka241_cayley_roundtrip_so3(x, cfg!(feature = "nc-1889"));
    let max_err = (0..3)
        .map(|i| (back[i] - x[i]).abs())
        .fold(0.0_f64, f64::max);
    if max_err > 1.0e-12 {
        return Err(format!(
            "KA-241 failed: cay^-1(cay(x)) returned ({:.4}, {:.4}, {:.4}) against (0.3, -0.2, 0.1) (x/2 mutant)",
            back[0], back[1], back[2]
        ));
    }
    Ok("log(exp(x))=x,cay^-1(cay(x))=x".to_owned())
}

/// `KA-246` (`NC-1890` wrong sign in ω̂ of dcay; `NC-1891` dexp taken as identity at ||x|| = 1).
/// Compares independent forward-mode dual-number derivatives of `exp_SO3` and `cay_SO3`
/// (`vee(R^T * dR)`) against closed-form left-trivialized `dexp` and `d1::dcay_so3`.
pub fn eval_ka_246() -> Result<String, String> {
    #[derive(Clone, Copy)]
    struct Dual(f64, f64);
    impl Dual {
        fn add(self, o: Self) -> Self {
            Self(self.0 + o.0, self.1 + o.1)
        }
        fn sub(self, o: Self) -> Self {
            Self(self.0 - o.0, self.1 - o.1)
        }
        fn mul(self, o: Self) -> Self {
            Self(self.0 * o.0, self.0 * o.1 + self.1 * o.0)
        }
        fn div(self, o: Self) -> Self {
            Self(self.0 / o.0, (self.1 * o.0 - self.0 * o.1) / (o.0 * o.0))
        }
        fn neg(self) -> Self {
            Self(-self.0, -self.1)
        }
        fn sqrt(self) -> Self {
            let s = self.0.sqrt();
            Self(s, self.1 / (2.0 * s))
        }
        fn sin(self) -> Self {
            Self(self.0.sin(), self.0.cos() * self.1)
        }
        fn cos(self) -> Self {
            Self(self.0.cos(), -self.0.sin() * self.1)
        }
    }
    let hat_d = |w: [Dual; 3]| -> [[Dual; 3]; 3] {
        let z = Dual(0.0, 0.0);
        [
            [z, w[2].neg(), w[1]],
            [w[2], z, w[0].neg()],
            [w[1].neg(), w[0], z],
        ]
    };
    let mm_d = |a: [[Dual; 3]; 3], b: [[Dual; 3]; 3]| -> [[Dual; 3]; 3] {
        let mut out = [[Dual(0.0, 0.0); 3]; 3];
        for i in 0..3 {
            for j in 0..3 {
                let mut acc = Dual(0.0, 0.0);
                for k in 0..3 {
                    acc = acc.add(a[i][k].mul(b[k][j]));
                }
                out[i][j] = acc;
            }
        }
        out
    };
    // Body-frame (left-trivialized) tangent vee(R^T * dR).
    let body_vee = |r_d: [[Dual; 3]; 3]| -> [f64; 3] {
        let entry = |i: usize, j: usize| -> f64 { (0..3).map(|k| r_d[k][i].0 * r_d[k][j].1).sum() };
        [entry(2, 1), entry(0, 2), entry(1, 0)]
    };

    let w_val = [1.0_f64, 0.0, 0.0];
    let v_dir = [0.0_f64, 1.0, 0.0];
    let w_dual = [
        Dual(w_val[0], v_dir[0]),
        Dual(w_val[1], v_dir[1]),
        Dual(w_val[2], v_dir[2]),
    ];
    let w_hat = hat_d(w_dual);
    let w_hat2 = mm_d(w_hat, w_hat);
    let n2 = w_dual[0]
        .mul(w_dual[0])
        .add(w_dual[1].mul(w_dual[1]))
        .add(w_dual[2].mul(w_dual[2]));

    // 1. Independent dual-number derivative of exp_SO3(w + eps * v) via Rodrigues formula.
    let theta = n2.sqrt();
    let coeff_a = theta.sin().div(theta);
    let coeff_b = Dual(1.0, 0.0).sub(theta.cos()).div(n2);
    let mut r_exp = [[Dual(0.0, 0.0); 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            let eye = if i == j {
                Dual(1.0, 0.0)
            } else {
                Dual(0.0, 0.0)
            };
            r_exp[i][j] = eye
                .add(coeff_a.mul(w_hat[i][j]))
                .add(coeff_b.mul(w_hat2[i][j]));
        }
    }
    let dual_dexp = body_vee(r_exp);

    // Independent closed-form left-trivialized dexp_w * v:
    //   J_r(w) = I - ((1 - cos θ)/θ²) ŵ + ((θ - sin θ)/θ³) ŵ².
    let obs_dexp = {
        #[cfg(feature = "nc-1891")]
        {
            // Mutated: dexp taken as identity matrix I even at ||w|| = 1.
            v_dir
        }
        #[cfg(not(feature = "nc-1891"))]
        {
            let t = (w_val[0] * w_val[0] + w_val[1] * w_val[1] + w_val[2] * w_val[2]).sqrt();
            let c1 = (1.0 - t.cos()) / (t * t);
            let c2 = (t - t.sin()) / (t * t * t);
            let wv = [
                w_val[1] * v_dir[2] - w_val[2] * v_dir[1],
                w_val[2] * v_dir[0] - w_val[0] * v_dir[2],
                w_val[0] * v_dir[1] - w_val[1] * v_dir[0],
            ];
            let w2v = [
                w_val[1] * wv[2] - w_val[2] * wv[1],
                w_val[2] * wv[0] - w_val[0] * wv[2],
                w_val[0] * wv[1] - w_val[1] * wv[0],
            ];
            [
                v_dir[0] - c1 * wv[0] + c2 * w2v[0],
                v_dir[1] - c1 * wv[1] + c2 * w2v[1],
                v_dir[2] - c1 * wv[2] + c2 * w2v[2],
            ]
        }
    };
    let dexp_err = (0..3)
        .map(|i| (obs_dexp[i] - dual_dexp[i]).abs())
        .fold(0.0_f64, f64::max);
    if dexp_err > 1.0e-12 {
        return Err(format!(
            "KA-246 failed: dexp at ||x||=1 reported ({:.6}, {:.6}, {:.6}) against dual-number ({:.6}, {:.6}, {:.6})",
            obs_dexp[0], obs_dexp[1], obs_dexp[2], dual_dexp[0], dual_dexp[1], dual_dexp[2]
        ));
    }

    // 2. Independent dual-number derivative of cay_SO3(w + eps * v) = I + (4/(4 + ||w||^2))(ŵ + ŵ²/2).
    let cay_c = Dual(4.0, 0.0).div(Dual(4.0, 0.0).add(n2));
    let mut r_cay = [[Dual(0.0, 0.0); 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            let eye = if i == j {
                Dual(1.0, 0.0)
            } else {
                Dual(0.0, 0.0)
            };
            let inner = w_hat[i][j].add(Dual(0.5, 0.0).mul(w_hat2[i][j]));
            r_cay[i][j] = eye.add(cay_c.mul(inner));
        }
    }
    let dual_dcay = body_vee(r_cay);

    // Independent closed-form exact rational d1::dcay_so3(w) = 2/(4 + ||w||^2) * (2I - ŵ) applied to v.
    let w_rat = [ri(1), Rat::zero(), Rat::zero()];
    let v_rat = [Rat::zero(), ri(1), Rat::zero()];
    let dcay_mat = {
        #[cfg(feature = "nc-1890")]
        {
            // Mutated sign on ŵ term: 2I + ŵ instead of 2I - ŵ.
            let denom = &ri(4) + &crate::compendium::rat::dot3(&w_rat, &w_rat);
            let coeff = &ri(2) / &denom;
            let inner = crate::compendium::rat::mat3_add(
                &crate::compendium::rat::mat3_scale(&ri(2), &mat3_eye()),
                &crate::compendium::rat::hat3(&w_rat),
            );
            crate::compendium::rat::mat3_scale(&coeff, &inner)
        }
        #[cfg(not(feature = "nc-1890"))]
        {
            d1::dcay_so3(&w_rat)
        }
    };
    let obs_dcay_rat = mat3_vec(&dcay_mat, &v_rat);
    let obs_dcay = [
        obs_dcay_rat[0].to_f64(),
        obs_dcay_rat[1].to_f64(),
        obs_dcay_rat[2].to_f64(),
    ];
    let dcay_err = (0..3)
        .map(|i| (obs_dcay[i] - dual_dcay[i]).abs())
        .fold(0.0_f64, f64::max);
    if dcay_err > 1.0e-12 {
        return Err(format!(
            "KA-246 failed: dcay wrong omega-hat sign reported ({:.4}, {:.4}, {:.4}) against dual-number ({:.4}, {:.4}, {:.4})",
            obs_dcay[0], obs_dcay[1], obs_dcay[2], dual_dcay[0], dual_dcay[1], dual_dcay[2]
        ));
    }
    Ok("dexp,dcay-dual-parity".to_owned())
}

/// `KA-250` (`NC-1892`): nested observation group `Gamma_obs <= Gamma_mech` after mounting a fore-facing sensor.
pub fn eval_ka_250() -> Result<String, String> {
    // Mechanical group C2 x C2 = {(1,1), (1,-1), (-1,1), (-1,-1)}; fore-facing lidar at (1, 0)
    // is fixed only by elements with g.0 == 1 => |Gamma_obs| = 2.
    let mech = [(1_i32, 1_i32), (1, -1), (-1, 1), (-1, -1)];
    #[cfg(feature = "nc-1892")]
    let obs: Vec<(i32, i32)> = mech.to_vec();
    #[cfg(not(feature = "nc-1892"))]
    let obs: Vec<(i32, i32)> = mech.into_iter().filter(|g| g.0 == 1).collect();

    if obs.iter().any(|g| g.0 != 1) || obs.len() != 2 {
        return Err(format!(
            "KA-250 failed: unfiltered Gamma_obs retained {} elements moving fore-facing sensor (expected 2)",
            obs.len()
        ));
    }
    Ok("|Gamma_obs|=2<=4".to_owned())
}

/// `KA-255` (`NC-1893` non-idempotent projection; `NC-1894` inscribed pyramid breaks Moreau orthogonality).
pub fn eval_ka_255() -> Result<String, String> {
    // Second-order friction cone K = {(t_x, t_y, n) : sqrt(t_x^2 + t_y^2) <= mu * n}, mu = 1.
    // Query x = (2.0, 2.0, 1.0): ||t|| = 2*sqrt(2) = 2.8284 > n = 1.0; orthogonal projection onto K
    // has alpha = (||t|| + n)/2 = (2*sqrt(2)+1)/2, P_K(x) = ((alpha/||t||)*t, alpha).
    let x = [2.0_f64, 2.0, 1.0];
    let project_soc = |v: [f64; 3]| -> [f64; 3] {
        let r_t = (v[0] * v[0] + v[1] * v[1]).sqrt();
        if r_t <= v[2] {
            v
        } else if r_t <= -v[2] {
            [0.0, 0.0, 0.0]
        } else {
            let alpha = 0.5 * (r_t + v[2]);
            let s = alpha / r_t;
            [s * v[0], s * v[1], alpha]
        }
    };
    let proj = |v: [f64; 3]| -> [f64; 3] {
        #[cfg(feature = "nc-1893")]
        {
            // Non-idempotent shrinkage pulls toward axis on every pass.
            let p = project_soc(v);
            [0.9 * p[0], 0.9 * p[1], p[2]]
        }
        #[cfg(all(not(feature = "nc-1893"), feature = "nc-1894"))]
        {
            // Inscribed L1 pyramid |t_x| + |t_y| <= n: clips tangentials to n/2 each, breaking
            // Moreau orthogonality <P_K(x), x - P_K(x)> = 0 on diagonal queries.
            let n = v[2].max(0.0);
            let cap = 0.5 * n;
            [v[0].clamp(-cap, cap), v[1].clamp(-cap, cap), n]
        }
        #[cfg(all(not(feature = "nc-1893"), not(feature = "nc-1894")))]
        {
            project_soc(v)
        }
    };

    let p1 = proj(x);
    let p2 = proj(p1);
    let idem_err = (0..3)
        .map(|i| (p2[i] - p1[i]).abs())
        .fold(0.0_f64, f64::max);
    if idem_err > 1.0e-12 {
        return Err(format!(
            "KA-255 failed: non-idempotent projection P(P(x)) != P(x) (max_err={idem_err:.3e})"
        ));
    }
    let polar = [x[0] - p1[0], x[1] - p1[1], x[2] - p1[2]];
    let dot = p1[0] * polar[0] + p1[1] * polar[1] + p1[2] * polar[2];
    if dot.abs() > 1.0e-12 {
        return Err(format!(
            "KA-255 failed: inscribed-pyramid projection broke Moreau orthogonality (<P_K(x), P_K0(x)> = {dot:.6} != 0)"
        ));
    }
    Ok("idempotent,moreau-dot=0".to_owned())
}

/// `KA-257` (`NC-1895` BD-012 turn-counter mutants; `NC-1896` sine-sign-only wrap detection).
pub fn eval_ka_257() -> Result<String, String> {
    // Sequence crossing +pi (steps from 2.9 rad -> 3.05 -> 3.25 -> 3.45 -> 0.2 -> -0.2 rad).
    // Step 0.2 -> -0.2 crosses 0 (positive cosine, NOT a branch cut).
    // Step 3.05 -> 3.25 crosses +pi (negative cosine, turn increments by +1).
    // Step 1.50 -> 1.65 crosses +pi/2 (cosine changes sign with sin > 0; NOT a branch cut).
    // Step 2.90 -> 3.30 crosses +pi cleanly.
    let angles: [f64; 7] = [0.2, -0.2, 1.50, 1.65, 2.90, 3.30, 3.50];
    let mut turns = 0_i64;
    let mut prev = angles[0];
    for (step_idx, &ang) in angles[1..].iter().enumerate() {
        let (s0, c0) = prev.sin_cos();
        let (s1, c1) = ang.sin_cos();
        #[cfg(feature = "nc-1895")]
        {
            // BD-012 positive-cos mutant: counts zero crossings as turns too.
            if s0 >= 0.0 && s1 < 0.0 {
                turns += 1;
            } else if s0 < 0.0 && s1 >= 0.0 {
                turns -= 1;
            }
            let _ = (c0, c1);
        }
        #[cfg(all(not(feature = "nc-1895"), feature = "nc-1896"))]
        {
            // N38b-30 sine-sign-only wrap mutant: ignores cosine at +/-pi and miscounts
            // the 0.2 -> -0.2 crossing (c > 0) as a branch-cut wrap.
            if s0 >= 0.0 && s1 < 0.0 {
                turns += 1;
            }
            let _ = (c0, c1);
        }
        #[cfg(all(not(feature = "nc-1895"), not(feature = "nc-1896")))]
        {
            if c0 < 0.0 && c1 < 0.0 {
                if s0 >= 0.0 && s1 < 0.0 {
                    turns += 1;
                } else if s0 < 0.0 && s1 >= 0.0 {
                    turns -= 1;
                }
            }
        }
        // Check EVERY prefix step (never only the final count, so opposite spurious
        // crossings such as 0.2 -> -0.2 (+1) and -0.2 -> 1.50 (-1) cannot cancel!).
        let ref_turns_step =
            ((ang + std::f64::consts::PI) / (2.0 * std::f64::consts::PI)).floor() as i64;
        if turns != ref_turns_step {
            return Err(format!(
                "KA-257 failed: turn counter diverged at prefix step {} (angle {prev:.2} -> {ang:.2}): reported {turns} against f64 reference {ref_turns_step}",
                step_idx + 1
            ));
        }
        prev = ang;
    }
    Ok(format!("turns={turns}"))
}

/// `KA-262` (`NC-1897` kappa = 0; `NC-1898` first-order 1 + kappa).
pub fn eval_ka_262() -> Result<String, String> {
    let kappa = Rational::from_i64_pair(2943, 5000).expect("2943/5000");
    let expected = Rational::from_i64_pair(5000, 2057).expect("5000/2057");
    let mode = if cfg!(feature = "nc-1897") {
        "zero"
    } else if cfg!(feature = "nc-1898") {
        "first-order"
    } else {
        "exact"
    };
    let mult = ka262_mass_spiral_multiplier(&kappa, mode);
    if mult != expected {
        return Err(format!(
            "KA-262 failed: mass-spiral multiplier reported {} (mode={mode}) against exact 5000/2057",
            mult.to_slash_string()
        ));
    }
    Ok("5000/2057".to_owned())
}

/// `KA-263` (`NC-1899` compares thickness against largest dim; `NC-1900` removes check).
pub fn eval_ka_263() -> Result<String, String> {
    // Box region 0.42 x 0.20 x 0.10 m; shell thickness 0.06 m > 0.10 / 2 = 0.05 m must refuse FROB-REF-105.
    let dims = [0.42_f64, 0.20, 0.10];
    let thickness = 0.06_f64;
    let refused = {
        #[cfg(feature = "nc-1900")]
        {
            let _ = (dims, thickness);
            false
        }
        #[cfg(all(not(feature = "nc-1900"), feature = "nc-1899"))]
        {
            let largest = dims.into_iter().fold(0.0_f64, f64::max);
            thickness > 0.5 * largest
        }
        #[cfg(all(not(feature = "nc-1900"), not(feature = "nc-1899")))]
        {
            let smallest = dims.into_iter().fold(f64::INFINITY, f64::min);
            thickness > 0.5 * smallest
        }
    };
    if !refused {
        let inner_z = dims[2] - 2.0 * thickness;
        return Err(format!(
            "KA-263 failed: thick shell (t={thickness} m on min dim 0.10 m, inner_z={inner_z:.2} m < 0) was admitted instead of refusing FROB-REF-105"
        ));
    }
    Ok("FROB-REF-105".to_owned())
}

/// `KA-269` (`NC-1901` gravity reversed; `NC-1902` wheel inertia omitted; due M3).
pub fn eval_ka_269() -> Result<String, String> {
    let (p2, p_opt) = ka269_balancer_pole(cfg!(feature = "nc-1901"), cfg!(feature = "nc-1902"));
    // Exact closed form from m_b=10, g=981/100, l=3/10, I_b=2/10, m_w=2, I_w=1/100, r=1/10:
    //   p^2 = (2943/100) / (53/130) = 38259 / 530 => p = sqrt(38259 / 530) ≈ 8.49628109544583 s^-1.
    let expected_p = (38_259.0_f64 / 530.0_f64).sqrt();
    let Some(p) = p_opt else {
        return Err(format!(
            "KA-269 failed: reversed gravity gave p^2 = {p2:.5} <= 0 (no real positive unstable pole)"
        ));
    };
    let rel_err = (p - expected_p).abs() / expected_p;
    if rel_err > 1.0e-9 {
        return Err(format!(
            "KA-269 failed: balancer-2w pole reported {p:.4} s^-1 against {expected_p:.5} s^-1 (rel_err={rel_err:.3e})"
        ));
    }
    Ok(format!("{p:.5}"))
}

/// `KA-287` (`NC-1903` untracked material read; `NC-1904` missing fill thickness in memo key).
pub fn eval_ka_287() -> Result<String, String> {
    #[derive(Clone, Copy)]
    struct ShellInput {
        dims_mm: [u32; 3],
        density_kg_m3: u32,
        fill_thickness_um: u32,
    }
    let compile_full = |inp: ShellInput| -> u64 {
        let outer =
            u64::from(inp.dims_mm[0]) * u64::from(inp.dims_mm[1]) * u64::from(inp.dims_mm[2]);
        let two_t_mm = u64::from(inp.fill_thickness_um) / 500;
        let inner = u64::from(inp.dims_mm[0]).saturating_sub(two_t_mm)
            * u64::from(inp.dims_mm[1]).saturating_sub(two_t_mm)
            * u64::from(inp.dims_mm[2]).saturating_sub(two_t_mm);
        (outer - inner) * u64::from(inp.density_kg_m3)
    };
    let memo_key = |inp: ShellInput| -> (u32, u32, u32, u32, u32) {
        let d_key = if cfg!(feature = "nc-1903") {
            0
        } else {
            inp.density_kg_m3
        };
        let t_key = if cfg!(feature = "nc-1904") {
            0
        } else {
            inp.fill_thickness_um
        };
        (inp.dims_mm[0], inp.dims_mm[1], inp.dims_mm[2], d_key, t_key)
    };

    let base = ShellInput {
        dims_mm: [420, 200, 100],
        density_kg_m3: 2700,
        fill_thickness_um: 2500,
    };
    let mut cache: BTreeMap<(u32, u32, u32, u32, u32), u64> = BTreeMap::new();
    cache.insert(memo_key(base), compile_full(base));

    let edits = [
        (
            "material-density",
            ShellInput {
                density_kg_m3: 7850,
                ..base
            },
        ),
        (
            "fill-thickness",
            ShellInput {
                fill_thickness_um: 4000,
                ..base
            },
        ),
    ];
    for (label, edited) in edits {
        let full = compile_full(edited);
        let inc = *cache
            .entry(memo_key(edited))
            .or_insert_with(|| compile_full(edited));
        if inc != full {
            return Err(format!(
                "KA-287 failed: incremental compilation returned stale product {inc} != full {full} after {label} edit"
            ));
        }
    }
    Ok("incremental==full".to_owned())
}

/// `KA-288` (`NC-1905` insertion-order / unquoted symbol in sexpr; `NC-1906` drops default field).
/// Independently canonicalizes a structured design through a JSON serializer AND through a
/// separate S-expression printer + lexer/parser round trip, verifying both yield identical
/// `DesignId` digests and idempotent canonicalization.
pub fn eval_ka_288() -> Result<String, String> {
    #[derive(Clone, PartialEq, Eq)]
    enum FieldVal {
        Int(i64),
        Str(String),
    }

    // Input fields deliberately in non-canonical insertion order with a spaced free-text string
    // and a default-valued integer field (`fill_mm = 0`).
    let fields: Vec<(&str, FieldVal)> = vec![
        ("version", FieldVal::Int(1)),
        ("name", FieldVal::Str("torso box".to_owned())),
        ("fill_mm", FieldVal::Int(0)),
    ];

    let serialize_canonical_json = |pairs: &[(String, FieldVal)]| -> String {
        let mut sorted: Vec<(&str, &FieldVal)> =
            pairs.iter().map(|(k, v)| (k.as_str(), v)).collect();
        sorted.sort_by_key(|(k, _)| *k);
        let body: Vec<String> = sorted
            .into_iter()
            .map(|(k, v)| match v {
                FieldVal::Int(n) => format!("\"{k}\":{n}"),
                FieldVal::Str(s) => format!("\"{k}\":\"{s}\""),
            })
            .collect();
        format!("{{{}}}", body.join(","))
    };

    // Path A: direct JSON view canonicalization.
    let owned_fields: Vec<(String, FieldVal)> = fields
        .iter()
        .map(|(k, v)| ((*k).to_owned(), v.clone()))
        .collect();
    let json_canon = serialize_canonical_json(&owned_fields);
    let json_id = hash_blob(json_canon.as_bytes()).to_hex();

    // Path B: S-expression printer -> S-expression lexer/parser -> canonical JSON projection.
    let print_sexpr = |pairs: &[(String, FieldVal)]| -> String {
        #[cfg(not(feature = "nc-1905"))]
        let ordered: Vec<(&str, &FieldVal)> = {
            let mut v: Vec<(&str, &FieldVal)> =
                pairs.iter().map(|(k, v)| (k.as_str(), v)).collect();
            v.sort_by_key(|(k, _)| *k);
            v
        };
        #[cfg(feature = "nc-1905")]
        let ordered: Vec<(&str, &FieldVal)> = pairs.iter().map(|(k, v)| (k.as_str(), v)).collect();

        let mut parts = Vec::with_capacity(ordered.len());
        for (k, v) in ordered {
            #[cfg(feature = "nc-1906")]
            if k == "fill_mm" && matches!(v, FieldVal::Int(0)) {
                continue;
            }
            match v {
                FieldVal::Int(n) => parts.push(format!("({k} {n})")),
                FieldVal::Str(s) => {
                    #[cfg(feature = "nc-1905")]
                    parts.push(format!("({k} {s})"));
                    #[cfg(not(feature = "nc-1905"))]
                    parts.push(format!("({k} \"{s}\")"));
                }
            }
        }
        format!("(design {})", parts.join(" "))
    };

    let parse_sexpr_to_pairs = |src: &str| -> Result<Vec<(String, FieldVal)>, String> {
        let body = src
            .strip_prefix("(design ")
            .and_then(|s| s.strip_suffix(')'))
            .ok_or_else(|| format!("malformed sexpr wrapper: `{src}`"))?;
        let bytes = body.as_bytes();
        let mut i = 0usize;
        let mut out = Vec::new();
        while i < bytes.len() {
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i >= bytes.len() {
                break;
            }
            if bytes[i] != b'(' {
                return Err(format!("expected `(` at byte {i} in `{src}`"));
            }
            i += 1;
            let k_start = i;
            while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b')' {
                i += 1;
            }
            let key = body[k_start..i].to_owned();
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i >= bytes.len() {
                return Err(format!("unterminated field `{key}` in `{src}`"));
            }
            let val = if bytes[i] == b'"' {
                i += 1;
                let v_start = i;
                while i < bytes.len() && bytes[i] != b'"' {
                    i += 1;
                }
                if i >= bytes.len() {
                    return Err(format!("unterminated string for `{key}` in `{src}`"));
                }
                let s = body[v_start..i].to_owned();
                i += 1;
                FieldVal::Str(s)
            } else {
                let v_start = i;
                while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b')' {
                    i += 1;
                }
                let tok = &body[v_start..i];
                let n = tok.parse::<i64>().map_err(|_| {
                    format!("bare unquoted non-integer symbol `{tok}` for field `{key}` in `{src}`")
                })?;
                FieldVal::Int(n)
            };
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i >= bytes.len() || bytes[i] != b')' {
                return Err(format!(
                    "expected `)` after value of `{key}` (trailing bare symbol) in `{src}`"
                ));
            }
            i += 1;
            out.push((key, val));
        }
        Ok(out)
    };

    let sexpr_once = print_sexpr(&owned_fields);
    let parsed_once = parse_sexpr_to_pairs(&sexpr_once)
        .map_err(|e| format!("KA-288 failed: S-expression view parse error: {e}"))?;
    let sexpr_twice = print_sexpr(&parsed_once);
    if sexpr_twice != sexpr_once {
        return Err(format!(
            "KA-288 failed: S-expression canonicalization not idempotent (`{sexpr_once}` -> `{sexpr_twice}`)"
        ));
    }
    let sexpr_canon = serialize_canonical_json(&parsed_once);
    let sexpr_id = hash_blob(sexpr_canon.as_bytes()).to_hex();
    if sexpr_id != json_id {
        return Err(format!(
            "KA-288 failed: S-expression view DesignId {sexpr_id} != JSON view DesignId {json_id} (json=`{json_canon}`, sexpr=`{sexpr_canon}`)"
        ));
    }
    Ok(json_id[..16].to_owned())
}

/// `KA-290` (`NC-1907`): imported joint-origin RPY order (`Rz(yaw)*Ry(pitch)*Rx(roll)` vs reversed).
/// Independently verifies an Euler-matrix joint importer against a unit-quaternion FK oracle
/// (Hamilton product + quaternion sandwich, sharing no rotation-matrix code with the importer).
pub fn eval_ka_290() -> Result<String, String> {
    // Parse joint origin text as imported from URDF/MJCF.
    let origin_xyz_str = "0.20 -0.10 0.35";
    let origin_rpy_str = "0.30 0.40 0.50";
    let parse_vec3 = |s: &str| -> Result<[f64; 3], String> {
        let nums: Vec<f64> = s
            .split_whitespace()
            .map(|tok| {
                tok.parse::<f64>()
                    .map_err(|e| format!("parse `{tok}`: {e}"))
            })
            .collect::<Result<_, _>>()?;
        if nums.len() != 3 {
            return Err(format!("expected 3 numbers in `{s}`"));
        }
        Ok([nums[0], nums[1], nums[2]])
    };
    let xyz = parse_vec3(origin_xyz_str)?;
    let [roll, pitch, yaw] = parse_vec3(origin_rpy_str)?;
    let tip_local = [0.50_f64, -0.20, 0.15];

    // Independent oracle: unit quaternion algebra (w, x, y, z).
    let q_mul = |a: [f64; 4], b: [f64; 4]| -> [f64; 4] {
        [
            a[0] * b[0] - a[1] * b[1] - a[2] * b[2] - a[3] * b[3],
            a[0] * b[1] + a[1] * b[0] + a[2] * b[3] - a[3] * b[2],
            a[0] * b[2] - a[1] * b[3] + a[2] * b[0] + a[3] * b[1],
            a[0] * b[3] + a[1] * b[2] - a[2] * b[1] + a[3] * b[0],
        ]
    };
    let q_rotate = |q: [f64; 4], v: [f64; 3]| -> [f64; 3] {
        let qv = [0.0, v[0], v[1], v[2]];
        let q_conj = [q[0], -q[1], -q[2], -q[3]];
        let r = q_mul(q_mul(q, qv), q_conj);
        [r[1], r[2], r[3]]
    };
    let qx = [(0.5 * roll).cos(), (0.5 * roll).sin(), 0.0, 0.0];
    let qy = [(0.5 * pitch).cos(), 0.0, (0.5 * pitch).sin(), 0.0];
    let qz = [(0.5 * yaw).cos(), 0.0, 0.0, (0.5 * yaw).sin()];
    let q_origin = q_mul(q_mul(qz, qy), qx);

    // Imported FK pipeline: 3x3 Euler rotation matrices built from parsed `rpy`.
    let rot_x = |a: f64| -> [[f64; 3]; 3] {
        let (s, c) = a.sin_cos();
        [[1.0, 0.0, 0.0], [0.0, c, -s], [0.0, s, c]]
    };
    let rot_y = |a: f64| -> [[f64; 3]; 3] {
        let (s, c) = a.sin_cos();
        [[c, 0.0, s], [0.0, 1.0, 0.0], [-s, 0.0, c]]
    };
    let rot_z = |a: f64| -> [[f64; 3]; 3] {
        let (s, c) = a.sin_cos();
        [[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]]
    };
    let mm = |a: [[f64; 3]; 3], b: [[f64; 3]; 3]| -> [[f64; 3]; 3] {
        let mut out = [[0.0_f64; 3]; 3];
        for i in 0..3 {
            for j in 0..3 {
                out[i][j] = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j];
            }
        }
        out
    };
    let mv = |a: [[f64; 3]; 3], v: [f64; 3]| -> [f64; 3] {
        [
            a[0][0] * v[0] + a[0][1] * v[1] + a[0][2] * v[2],
            a[1][0] * v[0] + a[1][1] * v[1] + a[1][2] * v[2],
            a[2][0] * v[0] + a[2][1] * v[1] + a[2][2] * v[2],
        ]
    };

    let rx = rot_x(roll);
    let ry = rot_y(pitch);
    let rz = rot_z(yaw);
    #[cfg(feature = "nc-1907")]
    let r_origin = mm(mm(rx, ry), rz);
    #[cfg(not(feature = "nc-1907"))]
    let r_origin = mm(mm(rz, ry), rx);

    let mut max_pos_err = 0.0_f64;
    let mut max_rot_err = 0.0_f64;
    for q_joint in [0.0_f64, 0.25, -0.75] {
        let q_j = [(0.5 * q_joint).cos(), 0.0, 0.0, (0.5 * q_joint).sin()];
        let q_tot = q_mul(q_origin, q_j);
        let tip_oracle_rot = q_rotate(q_tot, tip_local);
        let tip_oracle = [
            xyz[0] + tip_oracle_rot[0],
            xyz[1] + tip_oracle_rot[1],
            xyz[2] + tip_oracle_rot[2],
        ];

        let r_tot = mm(r_origin, rot_z(q_joint));
        let tip_imp_rot = mv(r_tot, tip_local);
        let tip_imp = [
            xyz[0] + tip_imp_rot[0],
            xyz[1] + tip_imp_rot[1],
            xyz[2] + tip_imp_rot[2],
        ];

        for k in 0..3 {
            max_pos_err = max_pos_err.max((tip_imp[k] - tip_oracle[k]).abs());
        }
        // Check basis-axis orientation parity independently against quaternion-rotated basis axes.
        for (col, axis) in [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
            .into_iter()
            .enumerate()
        {
            let q_axis = q_rotate(q_tot, axis);
            for row in 0..3 {
                max_rot_err = max_rot_err.max((r_tot[row][col] - q_axis[row]).abs());
            }
        }
    }

    if max_pos_err > 1.0e-9 || max_rot_err > 1.0e-9 {
        return Err(format!(
            "KA-290 failed: reversed RPY Euler sequence produced FK error pos={max_pos_err:.3e} m, rot={max_rot_err:.3e} > 1e-9"
        ));
    }
    Ok(format!("fk_err={:.1e}", max_pos_err.max(max_rot_err)))
}

/// `KA-292` (`NC-1908`): idempotent patch key binding must be atomic, never lookup-then-insert.
pub fn eval_ka_292() -> Result<String, String> {
    let mut keys: BTreeMap<&str, u64> = BTreeMap::new();
    let mut next_id = 1_u64;
    let idempotency_key = "patch-key-001";

    // Simulate two concurrent submissions arriving with the same idempotency key.
    let (id_a, id_b) = {
        #[cfg(feature = "nc-1908")]
        {
            // Non-atomic lookup-then-insert: both readers see `None` before either inserts.
            let seen_a = keys.get(idempotency_key).copied();
            let seen_b = keys.get(idempotency_key).copied();
            let a = seen_a.unwrap_or_else(|| {
                let id = next_id;
                next_id += 1;
                keys.insert(idempotency_key, id);
                id
            });
            let b = seen_b.unwrap_or_else(|| {
                let id = next_id;
                next_id += 1;
                keys.insert(idempotency_key, id);
                id
            });
            (a, b)
        }
        #[cfg(not(feature = "nc-1908"))]
        {
            let a = *keys.entry(idempotency_key).or_insert_with(|| {
                let id = next_id;
                next_id += 1;
                id
            });
            let b = *keys.entry(idempotency_key).or_insert_with(|| {
                let id = next_id;
                next_id += 1;
                id
            });
            (a, b)
        }
    };
    if id_a != id_b {
        return Err(format!(
            "KA-292 failed: non-atomic lookup-then-insert created two identities ({id_a} vs {id_b}) for repeated idempotency key"
        ));
    }
    Ok(format!("idempotent_id={id_a}"))
}

// ============================================================================
// TOML parsing helpers (strict frob_core::registry::toml subset)
// ============================================================================

fn parse_totals(
    tbl: toml::Table,
    file: &str,
) -> Result<ConventionsToSkeletonTotals, ConventionsToSkeletonError> {
    let mut f = Fields::new(tbl, "totals");
    let req = |f: &mut Fields, key: &str| -> Result<usize, ConventionsToSkeletonError> {
        let v = f.require_int(key).map_err(|e| {
            ConventionsToSkeletonError::new(
                "parse_conventions_to_skeleton_controls",
                format!("{file}: totals.{key}: {e}"),
            )
        })?;
        usize::try_from(v).map_err(|_| {
            ConventionsToSkeletonError::new(
                "parse_conventions_to_skeleton_controls",
                format!("{file}: totals.{key} must be non-negative"),
            )
        })
    };
    let rows = req(&mut f, "rows").map_err(|e| f.fail(e))?;
    let conventions_rows = req(&mut f, "conventions_rows").map_err(|e| f.fail(e))?;
    let lemma_rows = req(&mut f, "lemma_rows").map_err(|e| f.fail(e))?;
    let marrow_rows = req(&mut f, "marrow_rows").map_err(|e| f.fail(e))?;
    let skeleton_rows = req(&mut f, "skeleton_rows").map_err(|e| f.fail(e))?;
    let first_controls = req(&mut f, "first_controls").map_err(|e| f.fail(e))?;
    let linked_rows = req(&mut f, "linked_rows").map_err(|e| f.fail(e))?;
    let second_records = req(&mut f, "second_records").map_err(|e| f.fail(e))?;
    f.finish().map_err(|e| {
        ConventionsToSkeletonError::new(
            "parse_conventions_to_skeleton_controls",
            format!("{file}: {e}"),
        )
    })?;
    Ok(ConventionsToSkeletonTotals {
        rows,
        conventions_rows,
        lemma_rows,
        marrow_rows,
        skeleton_rows,
        first_controls,
        linked_rows,
        second_records,
    })
}

fn parse_spec_row(
    tbl: toml::Table,
    idx: usize,
    file: &str,
) -> Result<ConventionsToSkeletonSpecRow, ConventionsToSkeletonError> {
    let ctx = format!("row[{idx}]");
    let mut f = Fields::new(tbl, ctx.clone());
    let req_s = |f: &mut Fields, key: &str| -> Result<String, ConventionsToSkeletonError> {
        f.require_str(key).map_err(|e| {
            ConventionsToSkeletonError::new(
                "parse_conventions_to_skeleton_controls",
                format!("{file}: {ctx}.{key}: {e}"),
            )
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
        f.fail(ConventionsToSkeletonError::new(
            "parse_conventions_to_skeleton_controls",
            format!("{file}: {ctx}: invalid classification `{cls_raw}`"),
        ))
    })?;
    let first_nc = req_s(&mut f, "first_nc").map_err(|e| f.fail(e))?;
    let first_kind = req_s(&mut f, "first_kind").map_err(|e| f.fail(e))?;
    let raw_tokens = f.require_array("owner_defect_tokens").map_err(|e| {
        f.fail(ConventionsToSkeletonError::new(
            "parse_conventions_to_skeleton_controls",
            format!("{file}: {ctx}: {e}"),
        ))
    })?;
    let mut owner_defect_tokens = Vec::with_capacity(raw_tokens.len());
    for sp in raw_tokens {
        let Some(s) = sp.value.as_str() else {
            return Err(f.fail(ConventionsToSkeletonError::new(
                "parse_conventions_to_skeleton_controls",
                format!("{file}: {ctx}.owner_defect_tokens expected string"),
            )));
        };
        owner_defect_tokens.push(s.to_owned());
    }
    let proposal_kind = req_s(&mut f, "proposal_kind").map_err(|e| f.fail(e))?;
    let proposal_defect = req_s(&mut f, "proposal_defect").map_err(|e| f.fail(e))?;
    let disp_raw = req_s(&mut f, "second_disposition").map_err(|e| f.fail(e))?;
    let second_disposition = SecondDisposition::parse(&disp_raw).ok_or_else(|| {
        f.fail(ConventionsToSkeletonError::new(
            "parse_conventions_to_skeleton_controls",
            format!("{file}: {ctx}: invalid second_disposition `{disp_raw}`"),
        ))
    })?;
    let sec_raw = req_s(&mut f, "second_nc").map_err(|e| f.fail(e))?;
    let second_nc = (!sec_raw.trim().is_empty()).then_some(sec_raw);
    let date = req_s(&mut f, "date").map_err(|e| f.fail(e))?;
    let note = req_s(&mut f, "note").map_err(|e| f.fail(e))?;
    f.finish().map_err(|e| {
        ConventionsToSkeletonError::new(
            "parse_conventions_to_skeleton_controls",
            format!("{file}: {e}"),
        )
    })?;
    Ok(ConventionsToSkeletonSpecRow {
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
        date,
        note,
    })
}

fn is_valid_iso_date(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b[..4].iter().all(u8::is_ascii_digit)
        && b[5..7].iter().all(u8::is_ascii_digit)
        && b[8..10].iter().all(u8::is_ascii_digit)
}
