#![deny(unsafe_code)]

//! All-controls matrix measurement, crate-group checkpoint/resume, and
//! `GATE-GAUNT-01` G1 entry (`N38b-09`, §38.15, §38.11, §38.14, §40.1).
//!
//! Responsibilities:
//! - Deterministic milestone gate selection (`select_gates_for_milestone`):
//!   selects every gate with a `pass` part and every gate with a part due at
//!   or before `<milestone>`, and nothing else.
//! - Control × gate matrix construction (`build_matrix`, `compute_triple`):
//!   computes the measured triple `(pairs_caught, pairs_total,
//!   pass_rows_without_caught_control)` with `not-yet-due` pairs listed apart
//!   (counted in neither total) and `obligation` pairs listed apart (never
//!   counted as caught, never satisfying a `pass` gate).
//! - Strict D0 canonical JSON serialization and admission for both
//!   `frob.gauntlet.control-matrix/1` and `frob.gauntlet.control-checkpoint/1`
//!   exclusively through `frob_core::canon` and `frob_core::json::admit`.
//! - Crate-group partitioning and checkpoint/resume (`plan_crate_groups`,
//!   `run_crate_groups_with_checkpoint`) so runs exceeding the default E0
//!   machine envelope resume at the first unfinished group without re-running
//!   completed groups, and interrupted runs report reduced `pairs_total` with
//!   honest `coverage: k/n`, never rounded up.
//! - Matrix + receipt verification (`evaluate_matrix`,
//!   `verify_matrix_and_receipts`), including ritual-run rejection when either
//!   plant (`detach-control`, `noop-control`) was not caught, and hash
//!   verification of every named step-3 receipt (`reason=receipt-hash-mismatch`
//!   on any single-byte tamper).
//! - The `GATE-GAUNT-01` G1 tier entry (`ka:GATE-GAUNT-01@host`,
//!   `extend_g1_table`) together with standalone fallback callbacks for
//!   `NC-0001` and `NC-0543`.

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fmt;
use std::fs::{self, File};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use frob_core::canon::{self, CanonError, Canonical, CanonicalBytes, Value};
use frob_core::id::hash_blob;
use frob_core::json::{self, Json, Limits};
use frob_core::testkit::GateOutcome;
use frob_core::testkit::registry::{Control, ControlState, Controls};

use crate::control_runner::{
    ControlEval, ControlRunnerConfig, ControlStatus, run_controls_for_gate,
};
use crate::gates_v0::{GATES_PATH, GatePartStatus, GateRegistry, parse_milestone_num};
use crate::reasons::HarnessReason;
use crate::tiers::builtins::run_control_nc_0001;
use crate::tiers::receipt::{GauntletReceipt, ReceiptError, read_and_verify_receipt};
use crate::tiers::{
    Budget, ControlRunOutcome, ControlSpec, Ctx, DeviceAvailability, Entry, Measured, Milestone,
    Outcome, Site, TableError, Tier, TierTable,
};

/// Schema identifier for the persisted control × gate matrix artifact.
pub const CONTROL_MATRIX_SCHEMA: &str = "frob.gauntlet.control-matrix/1";

/// Schema identifier for crate-group checkpoint/resume state.
pub const CONTROL_CHECKPOINT_SCHEMA: &str = "frob.gauntlet.control-checkpoint/1";

/// Environment override pointing `ka:GATE-GAUNT-01@host` at a specific matrix file.
pub const MATRIX_ENV_PATH: &str = "FROB_CONTROL_MATRIX_PATH";

/// Environment flag requiring the matrix file to exist (fails instead of returning
/// `Obligation` when absent; set by `scripts/e2e/gauntlet_controls.sh` step 7).
pub const MATRIX_ENV_REQUIRE: &str = "FROB_CONTROL_MATRIX_REQUIRE";

/// Gate measured by this module.
pub const GATE_GAUNT_01: &str = "GATE-GAUNT-01";

/// G1 tier entry identifier for `GATE-GAUNT-01`.
pub const GATE_GAUNT_01_ENTRY_ID: &str = "ka:GATE-GAUNT-01@host";

/// Required step-6 plant names (must both be caught on every non-ritual run).
pub const PLANT_DETACH_CONTROL: &str = "detach-control";
pub const PLANT_NOOP_CONTROL: &str = "noop-control";

/// Maximum exact JSON integer representable in `frob_core::canon::int53`.
const INT53_MAX_U64: u64 = (1u64 << 53) - 1;

/// Workspace-relative default path of the milestone control matrix artifact:
/// `target/gauntlet/controls/<milestone>.json`.
#[must_use]
pub fn default_matrix_path(workspace_root: &Path, milestone: Milestone) -> PathBuf {
    workspace_root
        .join("target/gauntlet/controls")
        .join(format!("{milestone}.json"))
}

// ============================================================================
// Errors
// ============================================================================

/// Error returned when encoding, decoding, reading, or writing matrix artifacts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MatrixError {
    Io(String),
    Json(String),
    Canon(String),
    NonCanonical(String),
    InvalidField { field: String, detail: String },
}

impl fmt::Display for MatrixError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(m) => write!(f, "control matrix I/O error: {m}"),
            Self::Json(m) => write!(f, "control matrix JSON error: {m}"),
            Self::Canon(m) => write!(f, "control matrix canonicalization error: {m}"),
            Self::NonCanonical(m) => write!(f, "non-canonical control matrix: {m}"),
            Self::InvalidField { field, detail } => {
                write!(f, "invalid control matrix field `{field}`: {detail}")
            }
        }
    }
}

impl std::error::Error for MatrixError {}

// ============================================================================
// Step 1: Milestone gate selection
// ============================================================================

/// One gate selected by [`select_gates_for_milestone`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectedGate {
    pub id: String,
    pub status: GatePartStatus,
    pub due_milestone: String,
    pub tier: Vec<String>,
    pub controls: Vec<String>,
    pub is_pass: bool,
}

/// Deterministic report of Step-1 gate selection for a milestone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GateSelectionReport {
    pub milestone: Milestone,
    pub selected: Vec<SelectedGate>,
    pub gates_with_zero_controls: Vec<String>,
    pub pass_gates_with_zero_controls: Vec<String>,
}

impl GateSelectionReport {
    /// Sorted IDs of all selected gates.
    #[must_use]
    pub fn gate_ids(&self) -> Vec<String> {
        self.selected.iter().map(|g| g.id.clone()).collect()
    }

    /// Sorted IDs of selected gates that carry a `pass` part.
    #[must_use]
    pub fn pass_gate_ids(&self) -> Vec<String> {
        self.selected
            .iter()
            .filter(|g| g.is_pass)
            .map(|g| g.id.clone())
            .collect()
    }
}

/// Select every gate whose status is `pass` (any `[[gate.part]]` has `status = "pass"`)
/// and every gate with a part due at or before `milestone`, and nothing else.
///
/// Output lists are sorted lexicographically by gate ID (D0 row-order invariant).
#[must_use]
pub fn select_gates_for_milestone(
    gates: &GateRegistry,
    milestone: Milestone,
) -> GateSelectionReport {
    let m_num = u32::from(milestone.number());
    let mut selected = Vec::new();
    let mut gates_with_zero_controls = Vec::new();
    let mut pass_gates_with_zero_controls = Vec::new();

    for row in gates.all() {
        let parts = row.effective_parts();
        let is_pass = parts.iter().any(|p| p.status == GatePartStatus::Pass);
        let due_at_or_before = parts
            .iter()
            .any(|p| parse_milestone_num(&p.milestone).is_some_and(|n| n <= m_num));
        if !is_pass && !due_at_or_before {
            continue;
        }
        let earliest_due = parts
            .iter()
            .filter_map(|p| parse_milestone_num(&p.milestone).map(|n| (n, p.milestone.clone())))
            .min_by_key(|(n, _)| *n)
            .map_or_else(|| row.milestone.clone(), |(_, label)| label);

        if row.controls.is_empty() {
            gates_with_zero_controls.push(row.id.clone());
            if is_pass {
                pass_gates_with_zero_controls.push(row.id.clone());
            }
        }

        let mut sorted_controls = row.controls.clone();
        sorted_controls.sort();
        sorted_controls.dedup();

        selected.push(SelectedGate {
            id: row.id.clone(),
            status: if is_pass {
                GatePartStatus::Pass
            } else {
                row.derived_status()
            },
            due_milestone: earliest_due,
            tier: row.tier.clone(),
            controls: sorted_controls,
            is_pass,
        });
    }

    selected.sort_by(|a, b| a.id.cmp(&b.id));
    gates_with_zero_controls.sort();
    gates_with_zero_controls.dedup();
    pass_gates_with_zero_controls.sort();
    pass_gates_with_zero_controls.dedup();

    GateSelectionReport {
        milestone,
        selected,
        gates_with_zero_controls,
        pass_gates_with_zero_controls,
    }
}

/// Parse a `gates.toml` `tier` token (e.g. `"G0:host"`, `"G1:cuda"`, `"G2"`) into
/// `(Tier, Site)`. Returns `None` for `"unassigned"` or unrecognized tokens.
#[must_use]
pub fn parse_tier_spec(spec: &str) -> Option<(Tier, Site)> {
    let trimmed = spec.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("unassigned") {
        return None;
    }
    let (tier_tok, site_tok) = match trimmed.split_once(':') {
        Some((t, s)) => (t.trim(), s.trim()),
        None => (trimmed, "host"),
    };
    let tier = Tier::parse(tier_tok)?;
    let site = Site::parse(site_tok)?;
    Some((tier, site))
}

/// Classify a control's owning crate group from its `target` field (e.g.
/// `"frob-lie::tests::laws_c02::..."` -> `"frob-lie"`).
///
/// Placeholders or bare names without `::` default to `"frob-conformance"`.
#[must_use]
pub fn crate_group_for_target(target: &str) -> String {
    let trimmed = target.trim();
    let stripped = trimmed.strip_prefix("annex:").unwrap_or(trimmed);
    if let Some((head, _)) = stripped.split_once("::") {
        let head = head.trim();
        if !head.is_empty() {
            return head.replace('_', "-");
        }
    }
    "frob-conformance".to_owned()
}

/// Classify a control's owning crate group.
#[must_use]
pub fn crate_group_for_control(control: &Control) -> String {
    crate_group_for_target(&control.target)
}

/// Partition selected gates and their controls into deterministic crate groups
/// for envelope-safe chunked execution and checkpoint/resume.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrateGroup {
    /// Owning crate name (e.g. `"frob-conformance"`, `"frob-lie"`).
    pub name: String,
    /// Distinct `(tier_target, gate_id)` executions owned by this group.
    pub tier_gates: Vec<(String, String)>,
    /// Distinct `(control_id, gate_id)` pairs due at or before the milestone in this group.
    pub pairs: Vec<(String, String)>,
}

/// Plan crate groups from selected gates, controls registry, milestone, and available devices.
///
/// Only runnable controls due `<= milestone` create runnable pairs. A `pass` gate is always
/// assigned to a crate group even if it has zero due runnable controls (under
/// `"frob-conformance"`), so a `pass` row with missing controls is never silently dropped.
#[must_use]
pub fn plan_crate_groups(
    selection: &GateSelectionReport,
    controls: &Controls,
    avail: DeviceAvailability,
) -> Vec<CrateGroup> {
    let m_num = u32::from(selection.milestone.number());
    let mut group_tiers: BTreeMap<String, BTreeSet<(String, String)>> = BTreeMap::new();
    let mut group_pairs: BTreeMap<String, BTreeSet<(String, String)>> = BTreeMap::new();

    for gate in &selection.selected {
        let mut gate_tier_targets: Vec<String> = Vec::new();
        for spec in &gate.tier {
            if let Some((tier, site)) = parse_tier_spec(spec)
                && (gate.is_pass || site.check_available(&avail).is_ok())
            {
                let target = tier.target_name().to_owned();
                if !gate_tier_targets.contains(&target) {
                    gate_tier_targets.push(target);
                }
            }
        }
        gate_tier_targets.sort();

        let mut assigned_any = false;
        for ctrl_id in &gate.controls {
            let Some(ctrl) = controls.get(ctrl_id) else {
                continue;
            };
            if ctrl.state != ControlState::Runnable {
                continue;
            }
            if let Some(due) = ctrl.due.as_deref()
                && parse_milestone_num(due).is_some_and(|dn| dn > m_num)
            {
                continue;
            }
            let group_name = crate_group_for_control(ctrl);
            group_pairs
                .entry(group_name.clone())
                .or_default()
                .insert((ctrl.id.clone(), gate.id.clone()));
            let tg_set = group_tiers.entry(group_name).or_default();
            for target in &gate_tier_targets {
                tg_set.insert((target.clone(), gate.id.clone()));
            }
            assigned_any = true;
        }

        if gate.is_pass && !assigned_any {
            let tg_set = group_tiers
                .entry("frob-conformance".to_owned())
                .or_default();
            for target in &gate_tier_targets {
                tg_set.insert((target.clone(), gate.id.clone()));
            }
            group_pairs
                .entry("frob-conformance".to_owned())
                .or_default();
        }
    }

    let mut all_names: BTreeSet<String> = BTreeSet::new();
    all_names.extend(group_tiers.keys().cloned());
    all_names.extend(group_pairs.keys().cloned());

    all_names
        .into_iter()
        .map(|name| CrateGroup {
            tier_gates: group_tiers
                .remove(&name)
                .unwrap_or_default()
                .into_iter()
                .collect(),
            pairs: group_pairs
                .remove(&name)
                .unwrap_or_default()
                .into_iter()
                .collect(),
            name,
        })
        .collect()
}

// ============================================================================
// Matrix & checkpoint data structures (strict D0 canonical JSON)
// ============================================================================

/// Outcome of one `(control_id, gate_id)` pair.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairOutcome {
    pub control_id: String,
    pub gate_id: String,
    pub outcome: ControlRunOutcome,
    pub due: Option<String>,
    pub crate_group: Option<String>,
    pub receipt: Option<String>,
    pub determinism: Option<String>,
    pub detail: Option<String>,
}

impl PairOutcome {
    /// Construct a runnable due pair outcome (`Caught`, `Missed`, `Stale`, etc.).
    #[must_use]
    pub fn new(
        control_id: impl Into<String>,
        gate_id: impl Into<String>,
        outcome: ControlRunOutcome,
    ) -> Self {
        Self {
            control_id: control_id.into(),
            gate_id: gate_id.into(),
            outcome,
            due: None,
            crate_group: None,
            receipt: None,
            determinism: None,
            detail: None,
        }
    }

    #[must_use]
    pub fn with_due(mut self, due: impl Into<String>) -> Self {
        self.due = Some(due.into());
        self
    }

    #[must_use]
    pub fn with_crate_group(mut self, group: impl Into<String>) -> Self {
        self.crate_group = Some(group.into());
        self
    }

    #[must_use]
    pub fn with_receipt(mut self, receipt: impl Into<String>) -> Self {
        self.receipt = Some(receipt.into());
        self
    }

    #[must_use]
    pub fn with_determinism(mut self, det: impl Into<String>) -> Self {
        self.determinism = Some(det.into());
        self
    }

    #[must_use]
    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }
}

impl Canonical for PairOutcome {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("control_id", &self.control_id)?;
            if let Some(ref cg) = self.crate_group {
                o.str("crate_group", cg)?;
            }
            if let Some(ref det) = self.detail {
                o.str("detail", det)?;
            }
            if let Some(ref dc) = self.determinism {
                o.str("determinism", dc)?;
            }
            if let Some(ref due) = self.due {
                o.str("due", due)?;
            }
            o.str("gate_id", &self.gate_id)?;
            o.str("outcome", self.outcome.as_str())?;
            if let Some(ref r) = self.receipt {
                o.str("receipt", r)?;
            }
            Ok(())
        })
    }
}

/// A `(control_id, gate_id)` pair whose control is due after the milestone under test.
/// Listed apart and counted in neither `pairs_caught` nor `pairs_total`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct NotYetDuePair {
    pub control_id: String,
    pub gate_id: String,
    pub due: String,
}

impl Canonical for NotYetDuePair {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("control_id", &self.control_id)?;
            o.str("due", &self.due)?;
            o.str("gate_id", &self.gate_id)?;
            Ok(())
        })
    }
}

/// A registered control not yet runnable (`state = "obligation"`).
/// Listed apart, never counted in `pairs_caught`, and never satisfies a `pass` gate.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ObligationPair {
    pub control_id: String,
    pub gate_id: String,
}

impl Canonical for ObligationPair {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("control_id", &self.control_id)?;
            o.str("gate_id", &self.gate_id)?;
            Ok(())
        })
    }
}

/// Reference to a step-3 Gauntlet tier receipt checked by `GATE-GAUNT-01`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ReceiptRef {
    pub path: String,
    pub blake3: String,
    pub tier: String,
    pub filter: String,
}

impl Canonical for ReceiptRef {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("blake3", &self.blake3)?;
            o.str("filter", &self.filter)?;
            o.str("path", &self.path)?;
            o.str("tier", &self.tier)?;
            Ok(())
        })
    }
}

/// Outcome of one step-6 self-check plant (`detach-control` or `noop-control`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlantCheckRecord {
    pub name: String,
    pub caught: bool,
    pub detail: Option<String>,
}

impl PlantCheckRecord {
    #[must_use]
    pub fn caught(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            caught: true,
            detail: None,
        }
    }

    #[must_use]
    pub fn uncaught(name: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            caught: false,
            detail: Some(detail.into()),
        }
    }
}

impl Canonical for PlantCheckRecord {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.bool("caught", self.caught)?;
            if let Some(ref det) = self.detail {
                o.str("detail", det)?;
            }
            o.str("name", &self.name)?;
            Ok(())
        })
    }
}

/// Default full pair of caught self-check plants for healthy runs and test fixtures.
#[must_use]
pub fn both_plants_caught() -> Vec<PlantCheckRecord> {
    vec![
        PlantCheckRecord::caught(PLANT_DETACH_CONTROL),
        PlantCheckRecord::caught(PLANT_NOOP_CONTROL),
    ]
}

/// Crate-group execution coverage (`completed / total`).
/// Never rounded up on an interrupted run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GroupCoverage {
    pub completed: u64,
    pub total: u64,
}

impl GroupCoverage {
    #[must_use]
    pub const fn full(groups: u64) -> Self {
        Self {
            completed: groups,
            total: groups,
        }
    }

    #[must_use]
    pub const fn is_complete(self) -> bool {
        self.total > 0 && self.completed == self.total
    }

    #[must_use]
    pub fn format_ratio(self) -> String {
        format!("{}/{}", self.completed, self.total)
    }
}

impl Canonical for GroupCoverage {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        let completed = u64_to_int53(self.completed)?;
        let total = u64_to_int53(self.total)?;
        w.object(|o| {
            o.int53("completed", completed)?;
            o.int53("total", total)?;
            Ok(())
        })
    }
}

/// The `GATE-GAUNT-01` measured triple:
/// `(pairs_caught, pairs_total, pass_rows_without_caught_control)`.
///
/// Threshold: `(total, total, 0)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MatrixTriple {
    pub pairs_caught: u64,
    pub pairs_total: u64,
    pub pass_rows_without_caught_control: u64,
}

impl MatrixTriple {
    #[must_use]
    pub const fn as_tuple(self) -> (u64, u64, u64) {
        (
            self.pairs_caught,
            self.pairs_total,
            self.pass_rows_without_caught_control,
        )
    }

    #[must_use]
    pub const fn meets_threshold(self) -> bool {
        self.pairs_caught == self.pairs_total && self.pass_rows_without_caught_control == 0
    }
}

impl fmt::Display for MatrixTriple {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "({}, {}, {})",
            self.pairs_caught, self.pairs_total, self.pass_rows_without_caught_control
        )
    }
}

impl Canonical for MatrixTriple {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        let caught = u64_to_int53(self.pairs_caught)?;
        let total = u64_to_int53(self.pairs_total)?;
        let pass_missing = u64_to_int53(self.pass_rows_without_caught_control)?;
        w.object(|o| {
            o.int53("pairs_caught", caught)?;
            o.int53("pairs_total", total)?;
            o.int53("pass_rows_without_caught_control", pass_missing)?;
            Ok(())
        })
    }
}

/// Complete persisted control × gate matrix (`target/gauntlet/controls/<milestone>.json`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlMatrix {
    pub schema: String,
    pub milestone: Milestone,
    pub seed: u64,
    pub selected_gates: Vec<String>,
    pub pass_gates: Vec<String>,
    pub pairs: Vec<PairOutcome>,
    pub not_yet_due: Vec<NotYetDuePair>,
    pub obligations: Vec<ObligationPair>,
    pub receipts: Vec<ReceiptRef>,
    pub coverage: GroupCoverage,
    pub plants: Vec<PlantCheckRecord>,
    pub suspects_undisposed: u64,
    pub triple: MatrixTriple,
}

impl Canonical for ControlMatrix {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        let seed = u64_to_int53(self.seed)?;
        let suspects = u64_to_int53(self.suspects_undisposed)?;
        w.object(|o| {
            o.member_term("coverage", &self.coverage)?;
            o.str("milestone", self.milestone.as_str())?;
            o.array("not_yet_due", |a| {
                for item in &self.not_yet_due {
                    a.push_term(item)?;
                }
                Ok(())
            })?;
            o.array("obligations", |a| {
                for item in &self.obligations {
                    a.push_term(item)?;
                }
                Ok(())
            })?;
            o.array("pairs", |a| {
                for item in &self.pairs {
                    a.push_term(item)?;
                }
                Ok(())
            })?;
            o.array("pass_gates", |a| {
                for g in &self.pass_gates {
                    a.push_str(g);
                }
                Ok(())
            })?;
            o.array("plants", |a| {
                for p in &self.plants {
                    a.push_term(p)?;
                }
                Ok(())
            })?;
            o.array("receipts", |a| {
                for r in &self.receipts {
                    a.push_term(r)?;
                }
                Ok(())
            })?;
            o.str("schema", &self.schema)?;
            o.int53("seed", seed)?;
            o.array("selected_gates", |a| {
                for g in &self.selected_gates {
                    a.push_str(g);
                }
                Ok(())
            })?;
            o.int53("suspects_undisposed", suspects)?;
            o.member_term("triple", &self.triple)?;
            Ok(())
        })
    }
}

impl ControlMatrix {
    /// Encode to canonical JSON bytes via `frob_core::canon`.
    pub fn to_canonical_bytes(&self) -> Result<CanonicalBytes, MatrixError> {
        if self.schema != CONTROL_MATRIX_SCHEMA {
            return Err(MatrixError::InvalidField {
                field: "schema".to_owned(),
                detail: format!("expected `{CONTROL_MATRIX_SCHEMA}`, got `{}`", self.schema),
            });
        }
        canon::to_canonical(self).map_err(|e| MatrixError::Canon(e.to_string()))
    }

    /// BLAKE3 digest (64 lower-case hex) of canonical bytes.
    pub fn digest_hex(&self) -> Result<String, MatrixError> {
        let bytes = self.to_canonical_bytes()?;
        Ok(hash_blob(bytes.as_bytes()).to_hex())
    }

    /// Decode and strictly verify canonical JSON bytes into a [`ControlMatrix`].
    pub fn from_canonical_bytes(bytes: &[u8]) -> Result<Self, MatrixError> {
        let admitted =
            json::admit(bytes, &Limits::default()).map_err(|e| MatrixError::Json(e.to_string()))?;
        let matrix = decode_matrix_json(admitted.value())?;
        let canon_admitted = admitted
            .into_canonical()
            .map_err(|e| MatrixError::Canon(e.to_string()))?;
        if canon_admitted.as_bytes() != bytes {
            return Err(MatrixError::NonCanonical(
                "control matrix JSON is not in canonical byte form".to_owned(),
            ));
        }
        let reencoded = matrix.to_canonical_bytes()?;
        if reencoded.as_bytes() != bytes {
            return Err(MatrixError::NonCanonical(
                "re-serialized canonical control matrix bytes differ from input".to_owned(),
            ));
        }
        Ok(matrix)
    }

    /// Write atomically (temp + `sync_all` + `rename`; never deletes files).
    pub fn write_atomic(&self, path: &Path) -> Result<String, MatrixError> {
        let bytes = self.to_canonical_bytes()?;
        write_bytes_atomic(path, bytes.as_bytes())?;
        Ok(hash_blob(bytes.as_bytes()).to_hex())
    }

    /// Read and strictly decode a persisted canonical matrix file.
    pub fn read_verified(path: &Path) -> Result<Self, MatrixError> {
        let bytes = fs::read(path)
            .map_err(|e| MatrixError::Io(format!("read `{}`: {e}", path.display())))?;
        Self::from_canonical_bytes(&bytes)
    }
}

/// Checkpoint file written after every finished crate group so an interrupted
/// run resumes at the first unfinished group without re-running completed groups.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupCheckpoint {
    pub schema: String,
    pub milestone: Milestone,
    pub seed: u64,
    pub total_groups: u64,
    pub completed_groups: Vec<String>,
    pub pairs: Vec<PairOutcome>,
    pub not_yet_due: Vec<NotYetDuePair>,
    pub obligations: Vec<ObligationPair>,
    pub receipts: Vec<ReceiptRef>,
}

impl Canonical for GroupCheckpoint {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        let seed = u64_to_int53(self.seed)?;
        let total_groups = u64_to_int53(self.total_groups)?;
        w.object(|o| {
            o.array("completed_groups", |a| {
                for g in &self.completed_groups {
                    a.push_str(g);
                }
                Ok(())
            })?;
            o.str("milestone", self.milestone.as_str())?;
            o.array("not_yet_due", |a| {
                for item in &self.not_yet_due {
                    a.push_term(item)?;
                }
                Ok(())
            })?;
            o.array("obligations", |a| {
                for item in &self.obligations {
                    a.push_term(item)?;
                }
                Ok(())
            })?;
            o.array("pairs", |a| {
                for item in &self.pairs {
                    a.push_term(item)?;
                }
                Ok(())
            })?;
            o.array("receipts", |a| {
                for item in &self.receipts {
                    a.push_term(item)?;
                }
                Ok(())
            })?;
            o.str("schema", &self.schema)?;
            o.int53("seed", seed)?;
            o.int53("total_groups", total_groups)?;
            Ok(())
        })
    }
}

impl GroupCheckpoint {
    /// Start an empty checkpoint for `(milestone, seed, total_groups)`.
    #[must_use]
    pub fn new(milestone: Milestone, seed: u64, total_groups: u64) -> Self {
        Self {
            schema: CONTROL_CHECKPOINT_SCHEMA.to_owned(),
            milestone,
            seed,
            total_groups,
            completed_groups: Vec::new(),
            pairs: Vec::new(),
            not_yet_due: Vec::new(),
            obligations: Vec::new(),
            receipts: Vec::new(),
        }
    }

    #[must_use]
    pub fn coverage(&self) -> GroupCoverage {
        GroupCoverage {
            completed: u64::try_from(self.completed_groups.len()).unwrap_or(u64::MAX),
            total: self.total_groups,
        }
    }

    pub fn to_canonical_bytes(&self) -> Result<CanonicalBytes, MatrixError> {
        if self.schema != CONTROL_CHECKPOINT_SCHEMA {
            return Err(MatrixError::InvalidField {
                field: "schema".to_owned(),
                detail: format!(
                    "expected `{CONTROL_CHECKPOINT_SCHEMA}`, got `{}`",
                    self.schema
                ),
            });
        }
        canon::to_canonical(self).map_err(|e| MatrixError::Canon(e.to_string()))
    }

    pub fn from_canonical_bytes(bytes: &[u8]) -> Result<Self, MatrixError> {
        let admitted =
            json::admit(bytes, &Limits::default()).map_err(|e| MatrixError::Json(e.to_string()))?;
        let cp = decode_checkpoint_json(admitted.value())?;
        let canon_admitted = admitted
            .into_canonical()
            .map_err(|e| MatrixError::Canon(e.to_string()))?;
        if canon_admitted.as_bytes() != bytes {
            return Err(MatrixError::NonCanonical(
                "checkpoint JSON is not in canonical byte form".to_owned(),
            ));
        }
        let reencoded = cp.to_canonical_bytes()?;
        if reencoded.as_bytes() != bytes {
            return Err(MatrixError::NonCanonical(
                "re-serialized canonical checkpoint bytes differ from input".to_owned(),
            ));
        }
        Ok(cp)
    }

    pub fn write_atomic(&self, path: &Path) -> Result<(), MatrixError> {
        let bytes = self.to_canonical_bytes()?;
        write_bytes_atomic(path, bytes.as_bytes())
    }

    pub fn read_verified(path: &Path) -> Result<Self, MatrixError> {
        let bytes = fs::read(path)
            .map_err(|e| MatrixError::Io(format!("read `{}`: {e}", path.display())))?;
        Self::from_canonical_bytes(&bytes)
    }
}

// ============================================================================
// Step 4: Matrix construction & triple computation
// ============================================================================

/// Severity rank for merging duplicate `(control_id, gate_id)` observations:
/// worst outcome always wins so a passing duplicate can never mask a failure.
const fn outcome_severity(outcome: ControlRunOutcome) -> u8 {
    match outcome {
        ControlRunOutcome::Stale => 4,
        ControlRunOutcome::Missed => 3,
        ControlRunOutcome::Obligation => 2,
        ControlRunOutcome::NotYetDue => 1,
        ControlRunOutcome::Caught => 0,
    }
}

/// Compute `(pairs_caught, pairs_total, pass_rows_without_caught_control)` from
/// normalized runnable pairs (`Caught`, `Missed`, `Stale`) and the sorted list of
/// selected `pass` gate IDs.
///
/// Rules:
/// - `pairs_total` counts due runnable pairs (`Caught`, `Missed`, `Stale`) only.
///   `NotYetDue` and `Obligation` pairs are listed apart and never inflate `pairs_caught`.
/// - A `pass` gate counts in `pass_rows_without_caught_control` iff it has zero
///   due runnable pairs (e.g., detached control or obligation-only) OR at least one
///   of its due runnable pairs is not `Caught` (`Missed` or `Stale`).
#[must_use]
pub fn compute_triple(pass_gates: &[String], runnable_pairs: &[PairOutcome]) -> MatrixTriple {
    let mut pairs_caught = 0u64;
    let mut pairs_total = 0u64;
    let mut by_gate: BTreeMap<&str, (u64, u64)> = BTreeMap::new();

    for p in runnable_pairs {
        if !matches!(
            p.outcome,
            ControlRunOutcome::Caught | ControlRunOutcome::Missed | ControlRunOutcome::Stale
        ) {
            continue;
        }
        pairs_total += 1;
        let entry = by_gate.entry(p.gate_id.as_str()).or_insert((0, 0));
        entry.1 += 1;
        if p.outcome == ControlRunOutcome::Caught {
            pairs_caught += 1;
            entry.0 += 1;
        }
    }

    let mut pass_without = 0u64;
    let unique_pass: BTreeSet<&str> = pass_gates.iter().map(String::as_str).collect();
    for gid in unique_pass {
        match by_gate.get(gid) {
            Some(&(caught, total)) if total > 0 && caught == total => {}
            _ => pass_without += 1,
        }
    }

    MatrixTriple {
        pairs_caught,
        pairs_total,
        pass_rows_without_caught_control: pass_without,
    }
}

/// Inputs for [`build_matrix`].
#[derive(Debug, Clone)]
pub struct MatrixBuildInput {
    pub milestone: Milestone,
    pub seed: u64,
    pub selected_gates: Vec<String>,
    pub pass_gates: Vec<String>,
    pub raw_pairs: Vec<PairOutcome>,
    pub extra_not_yet_due: Vec<NotYetDuePair>,
    pub extra_obligations: Vec<ObligationPair>,
    pub receipts: Vec<ReceiptRef>,
    pub coverage: GroupCoverage,
    pub plants: Vec<PlantCheckRecord>,
    pub suspects_undisposed: u64,
}

/// Build a canonical, deduplicated, deterministically sorted [`ControlMatrix`]
/// from raw step-3 outcomes, receipts, coverage, plants, and suspect counts.
///
/// Automatically partitions `NotYetDue` pairs into `matrix.not_yet_due` (counted
/// in neither `pairs_caught` nor `pairs_total`) and `Obligation` pairs into
/// `matrix.obligations` (never counted in `pairs_caught`).
#[must_use]
pub fn build_matrix(input: MatrixBuildInput) -> ControlMatrix {
    let mut selected_gates = input.selected_gates;
    selected_gates.sort();
    selected_gates.dedup();

    let mut pass_gates = input.pass_gates;
    pass_gates.sort();
    pass_gates.dedup();

    let mut runnable_map: BTreeMap<(String, String), PairOutcome> = BTreeMap::new();
    let mut not_yet_due_set: BTreeSet<NotYetDuePair> =
        input.extra_not_yet_due.into_iter().collect();
    let mut obligation_set: BTreeSet<ObligationPair> =
        input.extra_obligations.into_iter().collect();

    for p in input.raw_pairs {
        match p.outcome {
            ControlRunOutcome::NotYetDue => {
                let due = p
                    .due
                    .clone()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| "later".to_owned());
                not_yet_due_set.insert(NotYetDuePair {
                    control_id: p.control_id,
                    gate_id: p.gate_id,
                    due,
                });
            }
            ControlRunOutcome::Obligation => {
                obligation_set.insert(ObligationPair {
                    control_id: p.control_id,
                    gate_id: p.gate_id,
                });
            }
            ControlRunOutcome::Caught | ControlRunOutcome::Missed | ControlRunOutcome::Stale => {
                let key = (p.gate_id.clone(), p.control_id.clone());
                match runnable_map.get(&key) {
                    Some(prev) if outcome_severity(prev.outcome) > outcome_severity(p.outcome) => {}
                    _ => {
                        runnable_map.insert(key, p);
                    }
                }
            }
        }
    }

    let pairs: Vec<PairOutcome> = runnable_map.into_values().collect();
    let not_yet_due: Vec<NotYetDuePair> = not_yet_due_set.into_iter().collect();
    let obligations: Vec<ObligationPair> = obligation_set.into_iter().collect();

    let mut receipts = input.receipts;
    receipts.sort();
    receipts.dedup();

    let mut plants = input.plants;
    plants.sort_by(|a, b| a.name.cmp(&b.name));

    let triple = compute_triple(&pass_gates, &pairs);

    ControlMatrix {
        schema: CONTROL_MATRIX_SCHEMA.to_owned(),
        milestone: input.milestone,
        seed: input.seed,
        selected_gates,
        pass_gates,
        pairs,
        not_yet_due,
        obligations,
        receipts,
        coverage: input.coverage,
        plants,
        suspects_undisposed: input.suspects_undisposed,
        triple,
    }
}

/// Extract `(PairOutcome, ReceiptRef)` from a verified [`GauntletReceipt`] at `receipt_path`.
#[must_use]
pub fn pairs_from_receipt(
    receipt: &GauntletReceipt,
    receipt_path: &str,
    blake3: &str,
    controls: Option<&Controls>,
) -> (Vec<PairOutcome>, ReceiptRef) {
    let mut out = Vec::with_capacity(receipt.controls.len());
    for c in &receipt.controls {
        let ctrl = controls.and_then(|reg| reg.get(&c.id));
        let due = ctrl.and_then(|r| r.due.clone());
        let group = ctrl.map(crate_group_for_control);
        let mut pair = PairOutcome::new(c.id.clone(), c.gate.clone(), c.outcome)
            .with_receipt(receipt_path.to_owned());
        if let Some(d) = due {
            pair = pair.with_due(d);
        }
        if let Some(g) = group {
            pair = pair.with_crate_group(g);
        }
        out.push(pair);
    }
    let rref = ReceiptRef {
        path: receipt_path.to_owned(),
        blake3: blake3.to_owned(),
        tier: receipt.tier.target_name().to_owned(),
        filter: receipt.filter.clone(),
    };
    (out, rref)
}

// ============================================================================
// Step 3 / Envelope: Crate-group checkpoint & resume runner
// ============================================================================

/// Outputs produced by executing one crate group.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GroupOutput {
    pub pairs: Vec<PairOutcome>,
    pub not_yet_due: Vec<NotYetDuePair>,
    pub obligations: Vec<ObligationPair>,
    pub receipts: Vec<ReceiptRef>,
}

/// Result returned by [`run_crate_groups_with_checkpoint`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupRunResult {
    /// Crate groups executed in THIS invocation (excludes groups already completed in checkpoint).
    pub executed_this_run: Vec<String>,
    /// Honest coverage ratio (`completed / total`), never rounded up.
    pub coverage: GroupCoverage,
    /// Updated checkpoint persisted on disk.
    pub checkpoint: GroupCheckpoint,
}

/// Run crate groups with persistent checkpoint/resume at `checkpoint_path`.
///
/// - Groups already listed in `checkpoint.completed_groups` are skipped (never re-run).
/// - If `max_groups_this_run` is `Some(k)`, stops cleanly after executing `k` new groups,
///   persisting the checkpoint after each finished group.
/// - Returns honest reduced coverage (`completed / total`), never rounded up.
pub fn run_crate_groups_with_checkpoint<F>(
    checkpoint_path: &Path,
    milestone: Milestone,
    seed: u64,
    groups: &[CrateGroup],
    max_groups_this_run: Option<usize>,
    mut run_group: F,
) -> Result<GroupRunResult, MatrixError>
where
    F: FnMut(&CrateGroup) -> Result<GroupOutput, String>,
{
    let total_groups = u64::try_from(groups.len()).unwrap_or(u64::MAX);
    let mut checkpoint = if checkpoint_path.exists() {
        let existing = GroupCheckpoint::read_verified(checkpoint_path)?;
        if existing.milestone != milestone
            || existing.seed != seed
            || existing.total_groups != total_groups
        {
            return Err(MatrixError::InvalidField {
                field: "checkpoint".to_owned(),
                detail: format!(
                    "checkpoint mismatch: file has milestone={} seed={} total_groups={}, expected milestone={milestone} seed={seed} total_groups={total_groups}",
                    existing.milestone, existing.seed, existing.total_groups
                ),
            });
        }
        existing
    } else {
        GroupCheckpoint::new(milestone, seed, total_groups)
    };

    let mut done_set: BTreeSet<String> = checkpoint.completed_groups.iter().cloned().collect();
    let mut executed_this_run = Vec::new();

    for group in groups {
        if done_set.contains(&group.name) {
            continue;
        }
        if max_groups_this_run.is_some_and(|limit| executed_this_run.len() >= limit) {
            break;
        }
        let out = run_group(group).map_err(|msg| {
            MatrixError::Io(format!("crate group `{}` failed: {msg}", group.name))
        })?;
        checkpoint.pairs.extend(out.pairs);
        checkpoint.not_yet_due.extend(out.not_yet_due);
        checkpoint.obligations.extend(out.obligations);
        checkpoint.receipts.extend(out.receipts);
        checkpoint.completed_groups.push(group.name.clone());
        done_set.insert(group.name.clone());
        executed_this_run.push(group.name.clone());

        checkpoint.write_atomic(checkpoint_path)?;
    }

    let coverage = checkpoint.coverage();
    Ok(GroupRunResult {
        executed_this_run,
        coverage,
        checkpoint,
    })
}

// ============================================================================
// Verification & Evaluation (including receipt hash checks & ritual-run guard)
// ============================================================================

/// One typed blocking issue discovered when evaluating or verifying a [`ControlMatrix`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatrixIssue {
    pub reason: String,
    pub gate_id: Option<String>,
    pub control_id: Option<String>,
    pub detail: String,
}

impl fmt::Display for MatrixIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "reason={}", self.reason)?;
        if let Some(ref gid) = self.gate_id {
            write!(f, " gate={gid}")?;
        }
        if let Some(ref cid) = self.control_id {
            write!(f, " control={cid}")?;
        }
        write!(f, ": {}", self.detail)
    }
}

/// Complete verification verdict for a [`ControlMatrix`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatrixVerdict {
    pub ok: bool,
    pub recomputed_triple: MatrixTriple,
    pub issues: Vec<MatrixIssue>,
}

impl MatrixVerdict {
    #[must_use]
    pub fn format_issues(&self) -> String {
        self.issues
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("; ")
    }
}

/// Evaluate matrix invariants without touching the filesystem:
/// - Recomputes the triple and checks consistency against `matrix.triple`.
/// - Checks crate-group coverage (`coverage: k/n` must be complete `n/n`).
/// - Rejects any `stale` pair (`reason=stale`), any `missed` pair (`reason=missed`),
///   any `pass` gate without a caught runnable control (`reason=no-control`), and any
///   undisposed suspect (`reason=suspect-undisposed`).
/// - Enforces the ritual-run guard: BOTH `detach-control` and `noop-control` plants
///   must be recorded `caught = true`; otherwise rejects with `reason=ritual-run-rejected`
///   regardless of what the triple says.
#[must_use]
pub fn evaluate_matrix(matrix: &ControlMatrix) -> MatrixVerdict {
    let recomputed = compute_triple(&matrix.pass_gates, &matrix.pairs);
    let mut issues = Vec::new();

    if recomputed != matrix.triple {
        issues.push(MatrixIssue {
            reason: "triple-mismatch".to_owned(),
            gate_id: None,
            control_id: None,
            detail: format!(
                "persisted triple {} disagrees with recomputed triple {}",
                matrix.triple, recomputed
            ),
        });
    }

    if !matrix.coverage.is_complete() {
        issues.push(MatrixIssue {
            reason: "incomplete-coverage".to_owned(),
            gate_id: None,
            control_id: None,
            detail: format!(
                "interrupted/incomplete crate-group coverage: {}",
                matrix.coverage.format_ratio()
            ),
        });
    }

    let mut caught_by_gate: BTreeMap<&str, u64> = BTreeMap::new();
    let mut bad_by_gate: BTreeSet<&str> = BTreeSet::new();

    for p in &matrix.pairs {
        match p.outcome {
            ControlRunOutcome::Caught => {
                *caught_by_gate.entry(p.gate_id.as_str()).or_insert(0) += 1;
            }
            ControlRunOutcome::Missed => {
                bad_by_gate.insert(p.gate_id.as_str());
                issues.push(MatrixIssue {
                    reason: HarnessReason::Missed.as_str().to_owned(),
                    gate_id: Some(p.gate_id.clone()),
                    control_id: Some(p.control_id.clone()),
                    detail: p.detail.clone().unwrap_or_else(|| {
                        format!("control {} missed on {}", p.control_id, p.gate_id)
                    }),
                });
            }
            ControlRunOutcome::Stale => {
                bad_by_gate.insert(p.gate_id.as_str());
                issues.push(MatrixIssue {
                    reason: HarnessReason::Stale.as_str().to_owned(),
                    gate_id: Some(p.gate_id.clone()),
                    control_id: Some(p.control_id.clone()),
                    detail: p.detail.clone().unwrap_or_else(|| {
                        format!("control {} stale on {}", p.control_id, p.gate_id)
                    }),
                });
            }
            ControlRunOutcome::Obligation => {
                bad_by_gate.insert(p.gate_id.as_str());
                issues.push(MatrixIssue {
                    reason: HarnessReason::NoControl.as_str().to_owned(),
                    gate_id: Some(p.gate_id.clone()),
                    control_id: Some(p.control_id.clone()),
                    detail: format!(
                        "obligation {} appeared in runnable pairs for {}",
                        p.control_id, p.gate_id
                    ),
                });
            }
            ControlRunOutcome::NotYetDue => {
                issues.push(MatrixIssue {
                    reason: HarnessReason::NotYetDue.as_str().to_owned(),
                    gate_id: Some(p.gate_id.clone()),
                    control_id: Some(p.control_id.clone()),
                    detail: format!(
                        "not-yet-due {} appeared in runnable pairs for {}",
                        p.control_id, p.gate_id
                    ),
                });
            }
        }
    }

    let obligations_by_gate: BTreeMap<&str, Vec<&str>> = {
        let mut m: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for ob in &matrix.obligations {
            m.entry(ob.gate_id.as_str())
                .or_default()
                .push(ob.control_id.as_str());
        }
        m
    };

    for gid in &matrix.pass_gates {
        let caught_cnt = caught_by_gate.get(gid.as_str()).copied().unwrap_or(0);
        if caught_cnt == 0 && !bad_by_gate.contains(gid.as_str()) {
            let detail = match obligations_by_gate.get(gid.as_str()) {
                Some(obs) if !obs.is_empty() => format!(
                    "pass gate `{gid}` has no caught runnable control (only obligation(s): {})",
                    obs.join(", ")
                ),
                _ => format!("pass gate `{gid}` has zero caught negative controls"),
            };
            issues.push(MatrixIssue {
                reason: HarnessReason::NoControl.as_str().to_owned(),
                gate_id: Some(gid.clone()),
                control_id: None,
                detail,
            });
        }
    }

    if matrix.suspects_undisposed > 0 {
        issues.push(MatrixIssue {
            reason: HarnessReason::SuspectUndisposed.as_str().to_owned(),
            gate_id: Some(GATE_GAUNT_01.to_owned()),
            control_id: None,
            detail: format!(
                "{} undisposed suspect control(s) block milestone {}",
                matrix.suspects_undisposed, matrix.milestone
            ),
        });
    }

    // Ritual-run guard: both required self-check plants must be caught.
    for required_plant in [PLANT_DETACH_CONTROL, PLANT_NOOP_CONTROL] {
        match matrix.plants.iter().find(|p| p.name == required_plant) {
            Some(rec) if rec.caught => {}
            Some(rec) => {
                issues.push(MatrixIssue {
                    reason: "ritual-run-rejected".to_owned(),
                    gate_id: Some(GATE_GAUNT_01.to_owned()),
                    control_id: None,
                    detail: format!(
                        "plant `{required_plant}` was not caught{}",
                        rec.detail
                            .as_deref()
                            .map(|d| format!(" ({d})"))
                            .unwrap_or_default()
                    ),
                });
            }
            None => {
                issues.push(MatrixIssue {
                    reason: "ritual-run-rejected".to_owned(),
                    gate_id: Some(GATE_GAUNT_01.to_owned()),
                    control_id: None,
                    detail: format!("required plant `{required_plant}` was not executed/recorded"),
                });
            }
        }
    }

    let ok = issues.is_empty() && recomputed.meets_threshold();
    MatrixVerdict {
        ok,
        recomputed_triple: recomputed,
        issues,
    }
}

// The receipt cross-check cannot see a whole missing invocation. Recompute
// which pairs were due from the same registries used to plan that invocation.
fn check_coverage(
    root: &Path,
    matrix: &ControlMatrix,
    issues: &mut Vec<MatrixIssue>,
) -> Result<(), String> {
    let (controls, present) = Controls::load(root).map_err(|e| e.to_string())?;
    if !present {
        // Standalone tier tables have callbacks instead of workspace registries.
        let path = root.join(GATES_PATH);
        if path.try_exists().map_err(|e| e.to_string())? {
            return Err("missing negative-control registry".to_owned());
        }
        return Ok(());
    }
    let gates = GateRegistry::load(root).map_err(|e| e.to_string())?;
    let selection = select_gates_for_milestone(&gates, matrix.milestone);
    if matrix.selected_gates != selection.gate_ids()
        || matrix.pass_gates != selection.pass_gate_ids()
    {
        return Err("selected or passing gates differ from the milestone registry".to_owned());
    }
    let observed: BTreeSet<_> = matrix
        .pairs
        .iter()
        .map(|p| (p.control_id.as_str(), p.gate_id.as_str()))
        .collect();
    // Availability restricts tier targets, never the pairs a gate owes.
    for group in plan_crate_groups(&selection, &controls, DeviceAvailability::CPU_ONLY) {
        for (control, gate) in group.pairs {
            if !observed.contains(&(control.as_str(), gate.as_str())) {
                issues.push(MatrixIssue {
                    reason: "missing-due-pair".to_owned(),
                    gate_id: Some(gate),
                    control_id: Some(control),
                    detail: format!("no result for a runnable control in {}", group.name),
                });
            }
        }
    }
    Ok(())
}

/// Full verification performed by `ka:GATE-GAUNT-01@host`:
/// runs [`evaluate_matrix`], re-reads and BLAKE3-verifies every step-3 receipt in
/// `matrix.receipts` via [`read_and_verify_receipt`], and cross-checks pair outcomes
/// against the verified receipts so no matrix row can contradict its receipt.
#[must_use]
pub fn verify_matrix_and_receipts(workspace_root: &Path, matrix: &ControlMatrix) -> MatrixVerdict {
    let mut verdict = evaluate_matrix(matrix);
    if let Err(detail) = check_coverage(workspace_root, matrix, &mut verdict.issues) {
        verdict.issues.push(MatrixIssue {
            reason: "registry-mismatch".to_owned(),
            gate_id: Some(GATE_GAUNT_01.to_owned()),
            control_id: None,
            detail,
        });
    }
    if matrix.pairs.is_empty() {
        verdict.issues.push(MatrixIssue {
            reason: "receipt-missing".to_owned(),
            gate_id: Some(GATE_GAUNT_01.to_owned()),
            control_id: None,
            detail: "no runnable pair was measured".to_owned(),
        });
    }
    let mut verified_by_path: BTreeMap<String, GauntletReceipt> = BTreeMap::new();

    for rref in &matrix.receipts {
        let candidate = Path::new(&rref.path);
        let resolved = if candidate.is_absolute() {
            candidate.to_path_buf()
        } else {
            workspace_root.join(candidate)
        };
        match read_and_verify_receipt(&resolved) {
            Ok((receipt, actual_hash)) => {
                if actual_hash != rref.blake3 {
                    verdict.issues.push(MatrixIssue {
                        reason: HarnessReason::ReceiptHashMismatch.as_str().to_owned(),
                        gate_id: Some(GATE_GAUNT_01.to_owned()),
                        control_id: None,
                        detail: format!(
                            "receipt `{}` verified hash `{actual_hash}` does not match matrix blake3 `{}`",
                            rref.path, rref.blake3
                        ),
                    });
                } else if receipt.seed != matrix.seed
                    || receipt.tier.target_name() != rref.tier
                    || receipt.filter != rref.filter
                    || receipt.planted.is_some()
                {
                    verdict.issues.push(MatrixIssue {
                        reason: "receipt-identity-mismatch".to_owned(),
                        gate_id: Some(rref.filter.clone()),
                        control_id: None,
                        detail: format!(
                            "receipt `{}` has seed={} tier={} filter={} planted={:?}, expected parent seed={} tier={} filter={}",
                            rref.path, receipt.seed, receipt.tier.target_name(), receipt.filter,
                            receipt.planted, matrix.seed, rref.tier, rref.filter
                        ),
                    });
                } else {
                    verified_by_path.insert(rref.path.clone(), receipt);
                }
            }
            Err(ReceiptError::HashMismatch { expected, actual }) => {
                verdict.issues.push(MatrixIssue {
                    reason: HarnessReason::ReceiptHashMismatch.as_str().to_owned(),
                    gate_id: Some(GATE_GAUNT_01.to_owned()),
                    control_id: None,
                    detail: format!(
                        "receipt `{}` hash mismatch: filename expected `{expected}`, actual `{actual}`",
                        rref.path
                    ),
                });
            }
            Err(err) => {
                verdict.issues.push(MatrixIssue {
                    reason: "receipt-invalid".to_owned(),
                    gate_id: Some(GATE_GAUNT_01.to_owned()),
                    control_id: None,
                    detail: format!("receipt `{}` failed verification: {err}", rref.path),
                });
            }
        }
    }

    // Pure outcome aggregation accepts raw pairs. A measured gate needs
    // actual step-3 evidence for every pair in its denominator.
    for pair in &matrix.pairs {
        let Some(ref rpath) = pair.receipt else {
            verdict.issues.push(MatrixIssue {
                reason: "receipt-missing".to_owned(),
                gate_id: Some(pair.gate_id.clone()),
                control_id: Some(pair.control_id.clone()),
                detail: "runnable pair has no step-3 receipt".to_owned(),
            });
            continue;
        };
        let Some(receipt) = verified_by_path.get(rpath) else {
            if !matrix.receipts.iter().any(|r| &r.path == rpath) {
                verdict.issues.push(MatrixIssue {
                    reason: "receipt-missing".to_owned(),
                    gate_id: Some(pair.gate_id.clone()),
                    control_id: Some(pair.control_id.clone()),
                    detail: format!(
                        "pair ({}, {}) references receipt `{rpath}` not listed in matrix.receipts",
                        pair.control_id, pair.gate_id
                    ),
                });
            }
            continue;
        };
        match receipt
            .controls
            .iter()
            .find(|c| c.id == pair.control_id && c.gate == pair.gate_id)
        {
            Some(rc) if rc.outcome == pair.outcome => {}
            Some(rc) => {
                verdict.issues.push(MatrixIssue {
                    reason: "receipt-outcome-mismatch".to_owned(),
                    gate_id: Some(pair.gate_id.clone()),
                    control_id: Some(pair.control_id.clone()),
                    detail: format!(
                        "pair ({}, {}) claims `{}` but receipt `{rpath}` recorded `{}`",
                        pair.control_id, pair.gate_id, pair.outcome, rc.outcome
                    ),
                });
            }
            None => {
                verdict.issues.push(MatrixIssue {
                    reason: "receipt-pair-missing".to_owned(),
                    gate_id: Some(pair.gate_id.clone()),
                    control_id: Some(pair.control_id.clone()),
                    detail: format!(
                        "pair ({}, {}) is absent from receipt `{rpath}`",
                        pair.control_id, pair.gate_id
                    ),
                });
            }
        }
    }

    // Reverse cross-check: every due runnable control recorded in any verified
    // step-3 receipt must appear in `matrix.pairs` with at least as severe an
    // outcome (a matrix cannot omit or downgrade a control recorded by its receipt).
    let pair_index: BTreeMap<(&str, &str), ControlRunOutcome> = matrix
        .pairs
        .iter()
        .map(|p| ((p.control_id.as_str(), p.gate_id.as_str()), p.outcome))
        .collect();
    for (rpath, receipt) in &verified_by_path {
        for rc in &receipt.controls {
            if !matches!(
                rc.outcome,
                ControlRunOutcome::Caught | ControlRunOutcome::Missed | ControlRunOutcome::Stale
            ) {
                continue;
            }
            match pair_index.get(&(rc.id.as_str(), rc.gate.as_str())) {
                Some(&mat_out) if outcome_severity(mat_out) >= outcome_severity(rc.outcome) => {}
                Some(&mat_out) => {
                    verdict.issues.push(MatrixIssue {
                        reason: "receipt-outcome-mismatch".to_owned(),
                        gate_id: Some(rc.gate.clone()),
                        control_id: Some(rc.id.clone()),
                        detail: format!(
                            "receipt `{rpath}` recorded `{}` for ({}, {}) but matrix claims `{mat_out}`",
                            rc.outcome, rc.id, rc.gate
                        ),
                    });
                }
                None => {
                    verdict.issues.push(MatrixIssue {
                        reason: "receipt-pair-omitted".to_owned(),
                        gate_id: Some(rc.gate.clone()),
                        control_id: Some(rc.id.clone()),
                        detail: format!(
                            "receipt `{rpath}` recorded ({}, {}) = `{}` which was omitted from matrix.pairs",
                            rc.id, rc.gate, rc.outcome
                        ),
                    });
                }
            }
        }
    }

    verdict.ok = verdict.issues.is_empty() && verdict.recomputed_triple.meets_threshold();
    verdict
}

/// Compare two runs of the control matrix on the same machine according to the
/// `N38b-09` determinism rule:
/// - D0–D2 rows must match completely (including receipts and canonical fields).
/// - D3 rows (`determinism == Some("D3")`) compare `(control_id, gate_id, outcome)`
///   only, not receipt digests.
pub fn matrices_deterministic_equal(a: &ControlMatrix, b: &ControlMatrix) -> Result<(), String> {
    if a.milestone != b.milestone
        || a.seed != b.seed
        || a.selected_gates != b.selected_gates
        || a.pass_gates != b.pass_gates
        || a.triple != b.triple
        || a.coverage != b.coverage
        || a.not_yet_due != b.not_yet_due
        || a.obligations != b.obligations
        || a.plants != b.plants
        || a.suspects_undisposed != b.suspects_undisposed
    {
        return Err("matrix metadata, triple, coverage, plants, or lists diverged".to_owned());
    }
    if a.pairs.len() != b.pairs.len() {
        return Err(format!(
            "pair count diverged: {} vs {}",
            a.pairs.len(),
            b.pairs.len()
        ));
    }
    for (pa, pb) in a.pairs.iter().zip(b.pairs.iter()) {
        let is_d3 =
            pa.determinism.as_deref() == Some("D3") || pb.determinism.as_deref() == Some("D3");
        if is_d3 {
            if pa.control_id != pb.control_id
                || pa.gate_id != pb.gate_id
                || pa.outcome != pb.outcome
            {
                return Err(format!(
                    "D3 pair outcome diverged: ({}, {}, {}) vs ({}, {}, {})",
                    pa.control_id, pa.gate_id, pa.outcome, pb.control_id, pb.gate_id, pb.outcome
                ));
            }
        } else if pa != pb {
            return Err(format!(
                "D0-D2 pair diverged for ({}, {}): {pa:?} vs {pb:?}",
                pa.control_id, pa.gate_id
            ));
        }
    }
    Ok(())
}

// ============================================================================
// Step 7: GATE-GAUNT-01 G1 tier entry & standalone NC-0543 callback
// ============================================================================

/// Standalone `NC-0543` (`noop-control`) negative-control callback for
/// `GATE-GAUNT-01`, mirroring `control_runner`'s `evaluate_noop_control_plant`
/// so minimal scratch tables without `controls.toml` still exercise the real check.
pub fn run_control_nc_0543(ctx: &mut Ctx) -> ControlRunOutcome {
    const FIXTURE_REL: &str = "fixtures/gauntlet/own_gaunt01_noop_control.toml";
    const FALLBACK_FIXTURE: &str = "# synthetic\n\
# Planted negative-control fixture for GATE-GAUNT-01 (N38b-23, §38.15).\n\
\n\
[cases.NC-0543]\n\
defect = \"control mutation replaced by a no-op that leaves gate check passing\"\n\
plant = \"noop-control\"\n\
expect = \"missed: control runner reports control survived (not caught)\"\n";
    const PROBE_CONTROLS: &str = r#"schema = "frob.gauntlet.controls/1"

[[control]]
id = "NC-0001"
seed = "GATE-GAUNT-01"
gate = ["GATE-GAUNT-01"]
kind = "planted-input"
target = "frob-conformance::control_runner::probe_noop"
defect = "no-op control probe"
expect = "fails with no-control"
fixture = "fixtures/gauntlet/own_gaunt01_noop_control.toml"
due = "M0"
state = "runnable"
"#;
    let Ok(probe_controls) = Controls::parse_str(PROBE_CONTROLS, "nc-0543-probe") else {
        return ControlRunOutcome::Stale;
    };
    let probe_root = if ctx.workspace_root.join(FIXTURE_REL).is_file() {
        ctx.workspace_root.clone()
    } else {
        let fallback_root = ctx.workspace_root.join(".nc0543-probe");
        let fx_path = fallback_root.join(FIXTURE_REL);
        if !fx_path.is_file() {
            let Some(parent) = fx_path.parent() else {
                return ControlRunOutcome::Stale;
            };
            if fs::create_dir_all(parent).is_err() || fs::write(&fx_path, FALLBACK_FIXTURE).is_err()
            {
                return ControlRunOutcome::Stale;
            }
        }
        fallback_root
    };
    let mut cfg = ControlRunnerConfig::new(probe_root, ctx.milestone);
    cfg.evidence_dir = None;
    let verdict = run_controls_for_gate(GATE_GAUNT_01, true, &probe_controls, &cfg, |_c, _cfg| {
        ControlEval::DidNotFail {
            detail: "planted no-op control left gate check passing".to_owned(),
        }
    });
    let missed = verdict
        .lines
        .iter()
        .any(|line| line.status == ControlStatus::Missed);
    let gate_refused = *verdict.gate_line.outcome() == GateOutcome::Fail;
    if missed && gate_refused {
        ControlRunOutcome::Caught
    } else {
        ControlRunOutcome::Missed
    }
}

/// G1 known-answer entry (`ka:GATE-GAUNT-01@host`) implementing `N38b-09` step 7:
/// reads `target/gauntlet/controls/<milestone>.json` (or `FROB_CONTROL_MATRIX_PATH`),
/// re-reads and hash-verifies every named step-3 receipt, recomputes the triple,
/// checks coverage, suspects, and self-check plants, and passes ONLY at threshold
/// `(total, total, 0)`.
///
/// When the default matrix path does not exist yet on a fresh checkout (and neither
/// `FROB_CONTROL_MATRIX_PATH` nor `FROB_CONTROL_MATRIX_REQUIRE=1` is set), returns
/// `Outcome::Obligation` so plain `cargo test -p frob-conformance` does not fail
/// while `GATE-GAUNT-01` remains strictly `not-eligible` (never fake-passing).
pub fn run_gate_gaunt_01_host(ctx: &mut Ctx) -> Outcome {
    let explicit_path = env::var_os(MATRIX_ENV_PATH)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let require_present = explicit_path.is_some()
        || env::var(MATRIX_ENV_REQUIRE)
            .is_ok_and(|v| matches!(v.trim(), "1" | "true" | "yes" | "TRUE"));
    let matrix_path =
        explicit_path.unwrap_or_else(|| default_matrix_path(&ctx.workspace_root, ctx.milestone));

    if !matrix_path.exists() {
        if require_present {
            return Outcome::fail(format!(
                "reason=control-matrix-missing: `{}` does not exist",
                matrix_path.display()
            ));
        }
        return Outcome::Obligation {
            reason: format!(
                "control matrix `{}` not generated yet; run scripts/e2e/gauntlet_controls.sh {}",
                matrix_path.display(),
                ctx.milestone
            ),
        };
    }

    let matrix = match ControlMatrix::read_verified(&matrix_path) {
        Ok(m) => m,
        Err(err) => {
            return Outcome::fail(format!(
                "reason=control-matrix-invalid: `{}`: {err}",
                matrix_path.display()
            ));
        }
    };

    if matrix.milestone != ctx.milestone {
        return Outcome::fail(format!(
            "reason=milestone-mismatch: matrix `{}` records milestone {} but run requested {}",
            matrix_path.display(),
            matrix.milestone,
            ctx.milestone
        ));
    }

    if matrix.seed != ctx.seed {
        return Outcome::fail(format!(
            "reason=seed-mismatch: matrix records seed {} but run requested {}",
            matrix.seed, ctx.seed
        ));
    }

    let verdict = verify_matrix_and_receipts(&ctx.workspace_root, &matrix);
    if verdict.ok {
        let t = verdict.recomputed_triple;
        Outcome::pass(Measured::exact(
            "control_matrix_triple",
            t.to_string(),
            "pairs",
            format!("== ({}, {}, 0)", t.pairs_total, t.pairs_total),
        ))
    } else {
        Outcome::fail(format!(
            "GATE-GAUNT-01 triple={} threshold=({}, {}, 0): {}",
            verdict.recomputed_triple,
            verdict.recomputed_triple.pairs_total,
            verdict.recomputed_triple.pairs_total,
            verdict.format_issues()
        ))
    }
}

/// Register the `GATE-GAUNT-01` G1 matrix entry (`ka:GATE-GAUNT-01@host`) and
/// standalone callbacks for both of `GATE-GAUNT-01`'s own controls (`NC-0001`,
/// `NC-0543`) on a G1 [`TierTable`].
pub fn extend_g1_table(base: TierTable) -> Result<TierTable, TableError> {
    let mut entries = base.entries().to_vec();
    entries.push(Entry {
        id: GATE_GAUNT_01_ENTRY_ID,
        tier: Tier::G1KnownAnswers,
        site: Site::Host,
        gates: &[GATE_GAUNT_01],
        controls: &["NC-0001", "NC-0543"],
        milestone: Milestone::M0,
        budget: Budget::DEFAULT,
        target_count: None,
        run: run_gate_gaunt_01_host,
    });

    let mut controls = base.controls().to_vec();
    if !controls
        .iter()
        .any(|c| c.id == "NC-0001" && c.gate == GATE_GAUNT_01)
    {
        controls.push(ControlSpec {
            id: "NC-0001",
            gate: GATE_GAUNT_01,
            run: run_control_nc_0001,
        });
    }
    if !controls
        .iter()
        .any(|c| c.id == "NC-0543" && c.gate == GATE_GAUNT_01)
    {
        controls.push(ControlSpec {
            id: "NC-0543",
            gate: GATE_GAUNT_01,
            run: run_control_nc_0543,
        });
    }

    TierTable::new(base.tier(), &entries)?
        .with_controls(&controls)
        .with_extensions(base.extensions())
}

// ============================================================================
// Private JSON decoding & atomic write helpers
// ============================================================================

fn write_bytes_atomic(path: &Path, bytes: &[u8]) -> Result<(), MatrixError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|e| MatrixError::Io(format!("create_dir_all `{}`: {e}", parent.display())))?;
    }
    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let fname = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("control_matrix");
    let tmp = path.with_file_name(format!(".{fname}-{}-{seq}.tmp", std::process::id()));
    let mut f = File::create(&tmp)
        .map_err(|e| MatrixError::Io(format!("create temp `{}`: {e}", tmp.display())))?;
    f.write_all(bytes)
        .and_then(|()| f.sync_all())
        .map_err(|e| MatrixError::Io(format!("write/sync temp `{}`: {e}", tmp.display())))?;
    drop(f);
    fs::rename(&tmp, path).map_err(|e| {
        MatrixError::Io(format!(
            "rename `{}` -> `{}`: {e}",
            tmp.display(),
            path.display()
        ))
    })
}

fn decode_matrix_json(val: &Json<'_>) -> Result<ControlMatrix, MatrixError> {
    const TOP_KEYS: &[&str] = &[
        "coverage",
        "milestone",
        "not_yet_due",
        "obligations",
        "pairs",
        "pass_gates",
        "plants",
        "receipts",
        "schema",
        "seed",
        "selected_gates",
        "suspects_undisposed",
        "triple",
    ];
    check_allowed_keys(val, "<root>", TOP_KEYS)?;

    let schema = req_str(val, "schema")?;
    if schema != CONTROL_MATRIX_SCHEMA {
        return Err(MatrixError::InvalidField {
            field: "schema".to_owned(),
            detail: format!("expected `{CONTROL_MATRIX_SCHEMA}`, got `{schema}`"),
        });
    }
    let ms_raw = req_str(val, "milestone")?;
    let milestone = Milestone::parse(&ms_raw).ok_or_else(|| MatrixError::InvalidField {
        field: "milestone".to_owned(),
        detail: format!("unknown milestone `{ms_raw}`"),
    })?;
    let seed = req_u64(val, "seed")?;
    let selected_gates = req_str_array(val, "selected_gates")?;
    let pass_gates = req_str_array(val, "pass_gates")?;
    let pairs = decode_pairs_array(val, "pairs")?;
    let not_yet_due = decode_not_yet_due_array(val, "not_yet_due")?;
    let obligations = decode_obligations_array(val, "obligations")?;
    let receipts = decode_receipts_array(val, "receipts")?;
    let coverage = decode_coverage(val, "coverage")?;
    let plants = decode_plants_array(val, "plants")?;
    let suspects_undisposed = req_u64(val, "suspects_undisposed")?;
    let triple = decode_triple(val, "triple")?;

    Ok(ControlMatrix {
        schema,
        milestone,
        seed,
        selected_gates,
        pass_gates,
        pairs,
        not_yet_due,
        obligations,
        receipts,
        coverage,
        plants,
        suspects_undisposed,
        triple,
    })
}

fn decode_checkpoint_json(val: &Json<'_>) -> Result<GroupCheckpoint, MatrixError> {
    const TOP_KEYS: &[&str] = &[
        "completed_groups",
        "milestone",
        "not_yet_due",
        "obligations",
        "pairs",
        "receipts",
        "schema",
        "seed",
        "total_groups",
    ];
    check_allowed_keys(val, "<root>", TOP_KEYS)?;

    let schema = req_str(val, "schema")?;
    if schema != CONTROL_CHECKPOINT_SCHEMA {
        return Err(MatrixError::InvalidField {
            field: "schema".to_owned(),
            detail: format!("expected `{CONTROL_CHECKPOINT_SCHEMA}`, got `{schema}`"),
        });
    }
    let ms_raw = req_str(val, "milestone")?;
    let milestone = Milestone::parse(&ms_raw).ok_or_else(|| MatrixError::InvalidField {
        field: "milestone".to_owned(),
        detail: format!("unknown milestone `{ms_raw}`"),
    })?;
    let seed = req_u64(val, "seed")?;
    let total_groups = req_u64(val, "total_groups")?;
    let completed_groups = req_str_array(val, "completed_groups")?;
    let pairs = decode_pairs_array(val, "pairs")?;
    let not_yet_due = decode_not_yet_due_array(val, "not_yet_due")?;
    let obligations = decode_obligations_array(val, "obligations")?;
    let receipts = decode_receipts_array(val, "receipts")?;

    Ok(GroupCheckpoint {
        schema,
        milestone,
        seed,
        total_groups,
        completed_groups,
        pairs,
        not_yet_due,
        obligations,
        receipts,
    })
}

fn decode_pairs_array(val: &Json<'_>, key: &str) -> Result<Vec<PairOutcome>, MatrixError> {
    let arr = req_array(val, key)?;
    let mut out = Vec::with_capacity(arr.len());
    for (idx, item) in arr.iter().enumerate() {
        let label = format!("{key}[{idx}]");
        check_allowed_keys(
            item,
            &label,
            &[
                "control_id",
                "crate_group",
                "detail",
                "determinism",
                "due",
                "gate_id",
                "outcome",
                "receipt",
            ],
        )?;
        let control_id = req_str(item, "control_id")?;
        let gate_id = req_str(item, "gate_id")?;
        let out_raw = req_str(item, "outcome")?;
        let outcome =
            ControlRunOutcome::parse(&out_raw).ok_or_else(|| MatrixError::InvalidField {
                field: format!("{label}.outcome"),
                detail: format!("unknown outcome `{out_raw}`"),
            })?;
        out.push(PairOutcome {
            control_id,
            gate_id,
            outcome,
            due: opt_str(item, "due")?,
            crate_group: opt_str(item, "crate_group")?,
            receipt: opt_str(item, "receipt")?,
            determinism: opt_str(item, "determinism")?,
            detail: opt_str(item, "detail")?,
        });
    }
    Ok(out)
}

fn decode_not_yet_due_array(val: &Json<'_>, key: &str) -> Result<Vec<NotYetDuePair>, MatrixError> {
    let arr = req_array(val, key)?;
    let mut out = Vec::with_capacity(arr.len());
    for (idx, item) in arr.iter().enumerate() {
        let label = format!("{key}[{idx}]");
        check_allowed_keys(item, &label, &["control_id", "due", "gate_id"])?;
        out.push(NotYetDuePair {
            control_id: req_str(item, "control_id")?,
            gate_id: req_str(item, "gate_id")?,
            due: req_str(item, "due")?,
        });
    }
    Ok(out)
}

fn decode_obligations_array(val: &Json<'_>, key: &str) -> Result<Vec<ObligationPair>, MatrixError> {
    let arr = req_array(val, key)?;
    let mut out = Vec::with_capacity(arr.len());
    for (idx, item) in arr.iter().enumerate() {
        let label = format!("{key}[{idx}]");
        check_allowed_keys(item, &label, &["control_id", "gate_id"])?;
        out.push(ObligationPair {
            control_id: req_str(item, "control_id")?,
            gate_id: req_str(item, "gate_id")?,
        });
    }
    Ok(out)
}

fn decode_receipts_array(val: &Json<'_>, key: &str) -> Result<Vec<ReceiptRef>, MatrixError> {
    let arr = req_array(val, key)?;
    let mut out = Vec::with_capacity(arr.len());
    for (idx, item) in arr.iter().enumerate() {
        let label = format!("{key}[{idx}]");
        check_allowed_keys(item, &label, &["blake3", "filter", "path", "tier"])?;
        out.push(ReceiptRef {
            path: req_str(item, "path")?,
            blake3: req_str(item, "blake3")?,
            tier: req_str(item, "tier")?,
            filter: req_str(item, "filter")?,
        });
    }
    Ok(out)
}

fn decode_coverage(val: &Json<'_>, key: &str) -> Result<GroupCoverage, MatrixError> {
    let obj = val.get(key).ok_or_else(|| MatrixError::InvalidField {
        field: key.to_owned(),
        detail: "missing required object field".to_owned(),
    })?;
    check_allowed_keys(obj, key, &["completed", "total"])?;
    Ok(GroupCoverage {
        completed: req_u64(obj, "completed")?,
        total: req_u64(obj, "total")?,
    })
}

fn decode_plants_array(val: &Json<'_>, key: &str) -> Result<Vec<PlantCheckRecord>, MatrixError> {
    let arr = req_array(val, key)?;
    let mut out = Vec::with_capacity(arr.len());
    for (idx, item) in arr.iter().enumerate() {
        let label = format!("{key}[{idx}]");
        check_allowed_keys(item, &label, &["caught", "detail", "name"])?;
        out.push(PlantCheckRecord {
            name: req_str(item, "name")?,
            caught: req_bool(item, "caught")?,
            detail: opt_str(item, "detail")?,
        });
    }
    Ok(out)
}

fn decode_triple(val: &Json<'_>, key: &str) -> Result<MatrixTriple, MatrixError> {
    let obj = val.get(key).ok_or_else(|| MatrixError::InvalidField {
        field: key.to_owned(),
        detail: "missing required object field".to_owned(),
    })?;
    check_allowed_keys(
        obj,
        key,
        &[
            "pairs_caught",
            "pairs_total",
            "pass_rows_without_caught_control",
        ],
    )?;
    Ok(MatrixTriple {
        pairs_caught: req_u64(obj, "pairs_caught")?,
        pairs_total: req_u64(obj, "pairs_total")?,
        pass_rows_without_caught_control: req_u64(obj, "pass_rows_without_caught_control")?,
    })
}

fn check_allowed_keys(val: &Json<'_>, parent: &str, allowed: &[&str]) -> Result<(), MatrixError> {
    let obj = val.as_object().ok_or_else(|| MatrixError::InvalidField {
        field: parent.to_owned(),
        detail: "expected JSON object".to_owned(),
    })?;
    for m in obj {
        if !allowed.contains(&m.name.as_str()) {
            return Err(MatrixError::InvalidField {
                field: format!("{parent}.{}", m.name),
                detail: "unknown field".to_owned(),
            });
        }
    }
    Ok(())
}

fn req_array<'a, 'b>(val: &'b Json<'a>, key: &str) -> Result<&'b [json::Spanned<'a>], MatrixError> {
    val.get(key)
        .and_then(|v| v.as_array())
        .ok_or_else(|| MatrixError::InvalidField {
            field: key.to_owned(),
            detail: "missing or non-array field".to_owned(),
        })
}

fn req_str_array(val: &Json<'_>, key: &str) -> Result<Vec<String>, MatrixError> {
    let arr = req_array(val, key)?;
    let mut out = Vec::with_capacity(arr.len());
    for (idx, item) in arr.iter().enumerate() {
        let s = item.as_str().ok_or_else(|| MatrixError::InvalidField {
            field: format!("{key}[{idx}]"),
            detail: "expected string element".to_owned(),
        })?;
        out.push(s.to_owned());
    }
    Ok(out)
}

fn req_str(val: &Json<'_>, key: &str) -> Result<String, MatrixError> {
    val.get(key)
        .and_then(|v| v.as_str())
        .map(str::to_owned)
        .ok_or_else(|| MatrixError::InvalidField {
            field: key.to_owned(),
            detail: "missing or non-string required field".to_owned(),
        })
}

fn opt_str(val: &Json<'_>, key: &str) -> Result<Option<String>, MatrixError> {
    match val.get(key) {
        None => Ok(None),
        Some(v) => {
            v.as_str()
                .map(|s| Some(s.to_owned()))
                .ok_or_else(|| MatrixError::InvalidField {
                    field: key.to_owned(),
                    detail: "must be string when present".to_owned(),
                })
        }
    }
}

fn req_bool(val: &Json<'_>, key: &str) -> Result<bool, MatrixError> {
    val.get(key)
        .and_then(|v| v.as_bool())
        .ok_or_else(|| MatrixError::InvalidField {
            field: key.to_owned(),
            detail: "missing or non-boolean required field".to_owned(),
        })
}

fn req_u64(val: &Json<'_>, key: &str) -> Result<u64, MatrixError> {
    let v = val.get(key).ok_or_else(|| MatrixError::InvalidField {
        field: key.to_owned(),
        detail: "missing required integer field".to_owned(),
    })?;
    let i = v.as_int53().map_err(|e| MatrixError::InvalidField {
        field: key.to_owned(),
        detail: format!("invalid integer: {e}"),
    })?;
    u64::try_from(i).map_err(|_| MatrixError::InvalidField {
        field: key.to_owned(),
        detail: format!("expected non-negative integer, got {i}"),
    })
}

fn u64_to_int53(v: u64) -> Result<i64, CanonError> {
    if v > INT53_MAX_U64 {
        return Err(CanonError::Int53OutOfRange { value: i64::MAX });
    }
    Ok(v as i64)
}
