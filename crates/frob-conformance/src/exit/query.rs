#![deny(unsafe_code)]

//! Milestone exit query over the gate register (`N40-04`, §40.6, §40.1 rules 5/6/8, §38.13).
//!
//! Answers "may `Mn` exit?" mechanically as a pure function (determinism class D0) of:
//! - `registries/gates.toml` (read strictly via [`crate::register::validate::parse_register_bytes`]),
//! - `registries/milestones.toml` (read strictly via [`crate::register::milestones::MilestoneRegistry`]),
//! - `crates/frob-conformance/registry/controls.toml` (read strictly via `frob_core::testkit::registry::Controls`),
//! - `crates/frob-conformance/registry/pilots.toml` (read strictly via [`crate::pilots::load_register`]),
//! - optional `control_history.ndjson`, optional `VariantRecord` (`N40-33`/`N40-34`), and optional
//!   baseline register / commit ancestry checker.
//!
//! Determinism class D0; prints nothing (rule L-7); zero `unsafe`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use frob_core::id::{Blake3, hash_blob};
use frob_core::json::{self, Json, Limits};
use frob_core::registry::toml::{self, Fields, Table, Value};
use frob_core::testkit::registry::{Control, Controls};

use crate::bets::{BETS_REGISTRY_PATH, BetRegister};
use crate::control_runner::{CONTROL_HISTORY_PATH, ControlHistoryEntry, parse_history_ndjson};
use crate::gates_v0::GATES_PATH;
use crate::pilots::{PILOTS_PATH, PilotRegister, PilotResult, load_register};
use crate::register::bets::{
    BetDecisionContext, BetGateCitation, BetsExitSection, evaluate_bets_for_exit,
    snapshot_from_register_at,
};
use crate::register::kill::{
    AmendmentField, KillDecision, KillDueContext, KillDueStatus, KillMode, KillOutcome, ScopeKind,
    adr_exists, decisions_in_force_at, due_kill_gates, effective_decided_milestone,
    effective_fallback_text,
};
use crate::register::late::{
    LATE_CONVERGENCE_IDS, LATE_KILL_IDS, NEXAR_CONVERGENCE_IDS, resolve_neighbour_decided,
};
use crate::register::milestones::{MILESTONES_PATH, MilestoneId, MilestoneRegistry, MilestoneRow};
use crate::register::row::{Claim, Status, parse_milestone_ord};
use crate::register::validate::{
    COMPILED_RECURRING_GATES, GateRow, Kind, LATE_RECURRING_GATES, Part, Register,
    is_session_implementer, parse_register_bytes,
};

/// Schema identifier of `gate-report.json` (`N40-04` step 7).
pub const EXIT_REPORT_SCHEMA: &str = "frob.exitreport/1";

/// Schema identifier of a standalone variant record file (`N40-33`/`N40-34`).
pub const VARIANT_RECORD_SCHEMA: &str = "frob.exit-variant/1";

/// Known-answer admission gate load across `M0..=M8` (`N40-04` step 6, `N40-KA` R-11; sum = 41).
pub const EXPECTED_ADMISSION_LOAD: [usize; 9] = [23, 4, 2, 6, 0, 4, 2, 0, 0];

/// Known-answer convergence gate load across `M0..=M8` (`N40-04` step 6, `N40-KA` R-11; sum = 325).
pub const EXPECTED_CONVERGENCE_LOAD: [usize; 9] = [11, 60, 81, 81, 51, 26, 7, 0, 8];

/// Printed-table convergence load omitting the ten later parts of `N40-02` step 5 (sum = 315).
pub const EXPECTED_CONVERGENCE_PRINTED_TABLE: [usize; 9] = [11, 59, 80, 77, 49, 25, 7, 0, 7];

/// Known-answer compiled kill-decision load across `M0..=M8` (`N40-04` step 6, `N40-KA` R-12; sum = 113).
pub const EXPECTED_KILL_LOAD: [usize; 9] = [2, 4, 14, 28, 30, 18, 9, 0, 8];

/// Known-answer plan-time exit re-read counts across `M0..=M8` (`N40-04` step 6, `N40-KA` R-31; sum = 6).
pub const EXPECTED_EXIT_REREAD_COUNTS: [usize; 9] = [0, 0, 0, 3, 1, 0, 2, 0, 0];

/// The ten later convergence parts of `N40-02` step 5 counted in the 325 load table but omitted
/// from the plan's 315-part printed table.
pub const STEP5_LATER_PARTS: &[(&str, &[&str])] = &[
    ("GATE-MARROW-01", &["M1"]),
    ("GATE-HAB-01", &["M3"]),
    ("GATE-HAB-13", &["M3"]),
    ("GATE-ARENA-01", &["M3", "M4"]),
    ("GATE-LEMMA-03", &["M2", "M3", "M4", "M5", "M8"]),
];

/// Seven ten-fold program parts omitted by the gates-by-exit table where program rows govern.
pub const PROGRAM_OMITTED_PARTS: &[(&str, &str)] = &[
    ("GATE-TENFOLD-09", "M1"),
    ("GATE-TENFOLD-10", "M3"),
    ("GATE-TENFOLD-11", "M3"),
    ("GATE-TENFOLD-13", "M3"),
    ("GATE-TENFOLD-11", "M7"),
    ("GATE-TENFOLD-12", "M7"),
    ("GATE-TENFOLD-13", "M7"),
];

/// Post-plan Nexar kill identifiers outside the compiled plan tables.
pub const NEXAR_KILL_IDS: &[&str] = &["KILL-WM-NATIVE", "KILL-WSP-BRICK"];

/// Gates tied to no milestone (printed in a separate section at every exit from `M5` and never block).
pub const UNSCHEDULED_GATES: &[&str] = &["GATE-GROUND-10"];

/// Errors returned while loading inputs for an exit query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExitQueryError {
    Io(String),
    Parse(String),
    LoadError {
        reason: String,
        gate: Option<String>,
        detail: String,
    },
    InvalidMilestone(String),
}

impl fmt::Display for ExitQueryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(s) => write!(f, "exit query io error: {s}"),
            Self::Parse(s) => write!(f, "exit query parse error: {s}"),
            Self::LoadError {
                reason,
                gate,
                detail,
            } => match gate {
                Some(g) => write!(f, "reason={reason} {g}: {detail}"),
                None => write!(f, "reason={reason}: {detail}"),
            },
            Self::InvalidMilestone(m) => write!(f, "invalid milestone `{m}` (expected M0..=M8)"),
        }
    }
}

impl std::error::Error for ExitQueryError {}

/// Overall exit verdict (`N40-04` step 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ExitVerdict {
    ExitReady,
    NotReady,
}

impl ExitVerdict {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ExitReady => "exit-ready",
            Self::NotReady => "not-ready",
        }
    }
}

impl fmt::Display for ExitVerdict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One gate exclusion inside an active [`VariantRecord`] (`N40-33`/`N40-34`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct VariantGateEntry {
    pub gate_id: String,
    pub reason: String,
}

/// A variant ADR record permitting named `not-run` gates to be non-blocking at one milestone exit
/// (`N40-04` step 4, `N40-33`, `N40-34`). Never prints an excluded gate as `pass`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VariantRecord {
    pub id: String,
    pub name: String,
    pub milestone: String,
    pub adr: String,
    pub gates: Vec<VariantGateEntry>,
}

impl VariantRecord {
    /// Load a variant record TOML file (`schema = "frob.exit-variant/1"`).
    pub fn load(path: &Path) -> Result<Self, ExitQueryError> {
        let bytes = fs::read(path)
            .map_err(|e| ExitQueryError::Io(format!("read variant `{}`: {e}", path.display())))?;
        Self::parse_bytes(&bytes, &path.to_string_lossy())
    }

    /// Parse a variant record strictly via `frob_core::registry::toml`.
    pub fn parse_str(input: &str, file: &str) -> Result<Self, ExitQueryError> {
        Self::parse_bytes(input.as_bytes(), file)
    }

    pub fn parse_bytes(bytes: &[u8], file: &str) -> Result<Self, ExitQueryError> {
        let root = toml::parse(bytes).map_err(|e| ExitQueryError::Parse(format!("{file}: {e}")))?;
        let mut top = Fields::new(root, "variant");
        let err = |e: toml::TomlError| ExitQueryError::Parse(format!("{file}: {e}"));
        let schema = top.require_str("schema").map_err(err)?;
        if schema != VARIANT_RECORD_SCHEMA {
            return Err(top.fail(ExitQueryError::Parse(format!(
                "{file}: expected schema `{VARIANT_RECORD_SCHEMA}`, found `{schema}`"
            ))));
        }
        let id = top.require_str("id").map_err(err)?;
        let name = top.require_str("name").map_err(err)?;
        let milestone = top.require_str("milestone").map_err(err)?;
        if MilestoneId::parse(&milestone).is_none() {
            return Err(top.fail(ExitQueryError::InvalidMilestone(milestone)));
        }
        let adr = top.require_str("adr").map_err(err)?;
        if adr.trim().is_empty() {
            return Err(top.fail(ExitQueryError::Parse(format!(
                "{file}: variant `{id}` must cite a non-empty `adr`"
            ))));
        }
        let gate_arr = top.require_array("gate").map_err(err)?;
        top.finish().map_err(err)?;

        let mut gates = Vec::with_capacity(gate_arr.len());
        let mut seen = BTreeSet::new();
        for (idx, sp) in gate_arr.into_iter().enumerate() {
            let tbl = match sp.value {
                Value::Table(t) => t,
                other => {
                    return Err(ExitQueryError::Parse(format!(
                        "{file}: gate[{idx}] expected table, found {}",
                        other.type_name()
                    )));
                }
            };
            let entry = parse_variant_gate(tbl, idx, file)?;
            if !seen.insert(entry.gate_id.clone()) {
                return Err(ExitQueryError::Parse(format!(
                    "{file}: duplicate gate `{}` in variant `{id}`",
                    entry.gate_id
                )));
            }
            gates.push(entry);
        }
        gates.sort();
        Ok(Self {
            id,
            name,
            milestone,
            adr,
            gates,
        })
    }

    #[must_use]
    pub fn reason_for(&self, gate_id: &str) -> Option<&str> {
        self.gates
            .iter()
            .find(|g| g.gate_id == gate_id)
            .map(|g| g.reason.as_str())
    }
}

fn parse_variant_gate(
    tbl: Table,
    idx: usize,
    file: &str,
) -> Result<VariantGateEntry, ExitQueryError> {
    let mut f = Fields::new(tbl, format!("variant.gate[{idx}]"));
    let err = |e: toml::TomlError| ExitQueryError::Parse(format!("{file}: {e}"));
    let gate_id = f.require_str("id").map_err(err)?;
    let reason = f.require_str("reason").map_err(err)?;
    f.finish().map_err(err)?;
    if gate_id.trim().is_empty() || reason.trim().is_empty() {
        return Err(ExitQueryError::Parse(format!(
            "{file}: variant gate[{idx}] must have non-empty `id` and `reason`"
        )));
    }
    Ok(VariantGateEntry { gate_id, reason })
}

/// One due measured-gate part evaluated in an [`ExitReport`] (`N40-04` step 3 & 4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DuePartReport {
    pub gate_id: String,
    pub kind: Kind,
    pub claim: Option<Claim>,
    pub milestone: String,
    pub scope: Option<String>,
    pub threshold_brief: String,
    pub raw_status: Status,
    /// Human-readable status printed in Markdown and JSON (`pass`, `not run`, `partial`,
    /// `not run (variant: …)`, `pilot: <verdict>`, `killed: fallback adopted (…)`, `no-claim`, etc.).
    pub printed_status: String,
    pub measured: String,
    pub receipt_hash: String,
    pub receipt_commit: String,
    pub controls_registered: Vec<String>,
    pub controls_caught: Vec<String>,
    pub recording_session: String,
    pub implementing_session: String,
    pub evidence_resolves: bool,
    pub blocks: bool,
    pub blocking_reason: Option<String>,
    pub blocking_detail: Option<String>,
    pub is_recurring: bool,
    pub is_sibling_non_blocking: bool,
    pub is_pilot_part: bool,
    pub variant_reason: Option<String>,
    /// Reviewer disposition slot (`N40-05`): `None` for pilot parts (which take no disposition of the six).
    pub disposition_slot: Option<String>,
}

/// One due kill-gate decision evaluated in an [`ExitReport`] (`N40-04` step 2.3 & 4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DueKillReport {
    pub gate_id: String,
    pub mode: KillMode,
    pub effective_decided: String,
    pub scope_kind: Option<ScopeKind>,
    pub due_category: KillDueCategory,
    pub printed_status: String,
    pub outcomes: Vec<KillOutcome>,
    pub adrs: Vec<String>,
    pub receipts: Vec<String>,
    pub fallback_text: String,
    pub blocks: bool,
    pub blocking_reason: Option<String>,
    pub blocking_detail: Option<String>,
    pub disposition_slot: String,
}

/// Which of the three kill-count columns a due kill decision belongs to (`N40-04` step 6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum KillDueCategory {
    /// Compiled plan-time decision point (part of the 113-sum load table).
    CompiledPlan,
    /// Late-subsection decision point (`N40-10`, part of the 26 late kill decisions).
    LateSubsection,
    /// Post-plan Nexar decision point (`KILL-WM-*`, `KILL-WSP-*`).
    PostPlanNexar,
    /// Re-read entry (`rolling` later exits, ten-fold kill rows, `exit`/`pilot-before-funding`
    /// explicit `reread`, deferred-to-exit, or `follows` entry).
    RereadEntry,
    /// Row entered by an `introduce` amendment (`N40-03`, counted in the third column).
    IntroducedRow,
}

impl KillDueCategory {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CompiledPlan => "plan",
            Self::LateSubsection => "late",
            Self::PostPlanNexar => "nexar",
            Self::RereadEntry => "reread",
            Self::IntroducedRow => "introduced",
        }
    }
}

/// One blocking item surfaced in `ExitReport::blocking`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct BlockingItem {
    pub gate_id: String,
    pub scope: String,
    pub reason: String,
    pub detail: String,
}

/// One gate tied to no milestone (`GATE-GROUND-10`), printed from `M5` onward and never blocking.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct UnscheduledGateEntry {
    pub gate_id: String,
    pub claim: Option<Claim>,
    pub threshold_brief: String,
    pub printed_status: String,
}

/// One gate excluded by an active variant ADR (`N40-33`/`N40-34`), printed in a conspicuous section.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct VariantExcludedEntry {
    pub gate_id: String,
    pub variant_name: String,
    pub adr: String,
    pub reason: String,
    pub printed_status: String,
}

/// Complete nine-exit load table (`N40-04` step 6, `N40-KA` R-11, R-12, R-13, R-31).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadTable {
    /// Compiled admission parts by exit `M0..=M8` (`[23, 4, 2, 6, 0, 4, 2, 0, 0]`, sum 41).
    pub admission: [usize; 9],
    /// Compiled convergence parts by exit `M0..=M8` (`[11, 60, 81, 81, 51, 26, 7, 0, 8]`, sum 325).
    pub convergence: [usize; 9],
    /// Compiled convergence parts excluding the ten `N40-02` step 5 later parts
    /// (`[11, 59, 80, 77, 49, 25, 7, 0, 7]`, sum 315).
    pub convergence_printed_table: [usize; 9],
    /// Compiled kill decisions by exit `M0..=M8` (`[2, 4, 14, 28, 30, 18, 9, 0, 8]`, sum 113).
    pub kill_plan: [usize; 9],
    /// Late-subsection convergence parts by exit (`N40-10`).
    pub late_convergence: [usize; 9],
    /// Late-subsection kill decisions by exit (`N40-10`).
    pub late_kill: [usize; 9],
    /// Post-plan Nexar convergence parts by exit (`GATE-WM-*`, `GATE-WSP-*`).
    pub nexar_convergence: [usize; 9],
    /// Post-plan Nexar kill decisions by exit (`KILL-WM-*`, `KILL-WSP-*`).
    pub nexar_kill: [usize; 9],
    /// Plan-time `exit`/`pilot-before-funding` re-read entries by exit (`[0, 0, 0, 3, 1, 0, 2, 0, 0]`).
    pub kill_exit_reread: [usize; 9],
    /// All kill re-read entries by exit (exit rereads + rolling later exits + ten-fold rows +
    /// deferred-to-exit rows).
    pub kill_all_reread: [usize; 9],
    /// Kill rows entered by an `introduce` amendment by exit (the third count column).
    pub kill_introduced: [usize; 9],
    /// Program gate parts by exit (from program rows directly).
    pub program: [usize; 9],
    /// Recurring gate parts due at each exit (`M0..=M8`).
    pub recurring_due: [usize; 9],
}

impl LoadTable {
    #[must_use]
    pub fn admission_sum(&self) -> usize {
        self.admission.iter().sum()
    }

    #[must_use]
    pub fn convergence_sum(&self) -> usize {
        self.convergence.iter().sum()
    }

    #[must_use]
    pub fn convergence_printed_sum(&self) -> usize {
        self.convergence_printed_table.iter().sum()
    }

    #[must_use]
    pub fn kill_plan_sum(&self) -> usize {
        self.kill_plan.iter().sum()
    }
}

/// One capability removed or printed limit at a milestone exit (fired fallback, active variant,
/// failed admission, written bet consequence, or open-question default; `N40-32` step 2.4 & step 3).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct CapabilityRemovedEntry {
    pub source: String,
    pub fallback: String,
    pub lost: String,
}

/// Complete deterministic exit report produced by [`query_exit_in_memory`] / [`query_exit_tree`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExitReport {
    pub schema: String,
    pub milestone: MilestoneId,
    pub milestone_name: String,
    pub commit: String,
    pub register_digest: String,
    pub verdict: ExitVerdict,
    pub exit_observable: String,
    pub stop_rule: String,
    pub demonstrations: Vec<String>,
    pub demonstrations_present: bool,
    pub due: Vec<DuePartReport>,
    pub kills: Vec<DueKillReport>,
    pub variants_excluded: Vec<VariantExcludedEntry>,
    pub capabilities_removed: Vec<CapabilityRemovedEntry>,
    pub unscheduled: Vec<UnscheduledGateEntry>,
    pub blocking: Vec<BlockingItem>,
    pub bets: Option<BetsExitSection>,
    pub never_failed_controls_count: usize,
    pub never_failed_control_ids: Vec<String>,
    pub shared_close_reasons_count: usize,
    pub shared_close_reasons: Vec<(String, Vec<String>)>,
    pub load_table: LoadTable,
}

impl ExitReport {
    #[must_use]
    pub fn is_exit_ready(&self) -> bool {
        self.verdict == ExitVerdict::ExitReady
    }

    #[must_use]
    pub fn has_blocking_reason(&self, reason: &str) -> bool {
        self.blocking.iter().any(|b| b.reason == reason)
    }

    #[must_use]
    pub fn passed_count(&self) -> usize {
        self.due
            .iter()
            .filter(|d| d.printed_status == "pass")
            .count()
    }
}

/// Options controlling [`query_exit_in_memory`] and [`query_exit_tree`].
#[derive(Debug, Clone, Default)]
pub struct ExitQueryOptions<'a> {
    /// Workspace or scratch root used for resolving receipts, ADR files, and pilots on disk.
    pub root: Option<&'a Path>,
    /// Exit candidate commit SHA (used for recurring-gate freshness and pilot commit ancestry).
    pub exit_commit: Option<String>,
    /// Optional active variant record (`N40-33`/`N40-34`).
    pub variant: Option<&'a VariantRecord>,
    /// Optional kill-gate funding-request context (`pilot-before-funding` rows).
    pub kill_due_ctx: KillDueContext,
    /// Optional baseline register for detecting `moved-later-without-adr` (`RC-14`) across revisions.
    pub baseline_register: Option<&'a Register>,
    /// Optional explicit set of live evidence/receipt hashes (for pure in-memory tests).
    pub live_evidence: Option<BTreeSet<String>>,
    /// Optional explicit set of existing ADR paths (for pure in-memory tests without disk ADRs).
    pub live_adrs: Option<BTreeSet<String>>,
    /// Optional explicit set of commit SHAs known to be ancestors of `exit_commit` (for in-memory
    /// pilot ancestry checks without invoking `git`).
    pub ancestor_commits: Option<BTreeSet<String>>,
    /// Optional mapping of `bead_id -> close_reason` used to count shared close reasons.
    pub bead_close_reasons: Option<BTreeMap<String, String>>,
    /// Optional explicit demonstration receipt resolution override.
    pub demonstration_receipts_present: Option<bool>,
    /// Optional additional capability-removal / printed-limit entries (e.g., open-question
    /// defaults, failed foundation admissions, written bet consequences; `N40-32`).
    pub capabilities_removed: Vec<CapabilityRemovedEntry>,
    /// Optional bet register (`N40-31`, loaded automatically by [`query_exit_tree`] when present).
    pub bets: Option<&'a BetRegister>,
    /// Optional gate-to-bet citations to verify against the generated reverse index (`N40-31` §3(c)).
    pub bet_citations: Vec<BetGateCitation>,
    /// Optional README text used for check (d) (`N40-31` §3(d), README bets table currency).
    pub readme_bets_text: Option<String>,
    /// Override whether check (d) compares against the 7-column `Exit state` table (`None` ->
    /// `true` from M1 onward, `false` at M0).
    pub readme_include_exit_state: Option<bool>,
    /// Whether identifier resolution check (b) also verifies base bet kill gates against the
    /// compiled kill ledgers (`true` in [`query_exit_tree`]).
    pub check_bet_ledgers: bool,
    /// Optional obligations burn-down report (`N38b-49`, loaded automatically by
    /// [`query_exit_tree`] when coverage inputs exist in `root`). At `M3..=M8`,
    /// [`crate::known_answers::coverage::check_zero_by_m3`] is enforced as a blocking check on
    /// `GATE-GAUNT-02`.
    pub obligations: Option<&'a crate::known_answers::coverage::ObligationsReport>,
}

/// Compute a permutation-invariant canonical BLAKE3 digest of `register` (D0).
#[must_use]
pub fn canonical_register_digest(register: &Register) -> Blake3 {
    let mut canonical = register.clone();
    canonical.retired_ids.sort();
    canonical.retired_ids.dedup();
    canonical.gates.sort_by(|a, b| a.id.cmp(&b.id));
    for g in &mut canonical.gates {
        g.parts.sort_by(|a, b| {
            (
                parse_milestone_ord(&a.milestone).unwrap_or(u32::MAX),
                a.scope.as_deref().unwrap_or(""),
            )
                .cmp(&(
                    parse_milestone_ord(&b.milestone).unwrap_or(u32::MAX),
                    b.scope.as_deref().unwrap_or(""),
                ))
        });
    }
    canonical
        .amendments
        .sort_by(|a, b| (a.date.as_str(), a.id.as_str()).cmp(&(b.date.as_str(), b.id.as_str())));
    canonical.fallback_exits.sort();
    let rendered = canonical.print_toml();
    hash_blob(rendered.as_bytes())
}

/// Compute the complete nine-exit [`LoadTable`] over `register` (D0, invariant to row order).
#[must_use]
pub fn compute_load_table(register: &Register) -> LoadTable {
    let introduced_ids: BTreeSet<&str> = register
        .amendments
        .iter()
        .filter(|a| a.field == AmendmentField::Introduce)
        .map(|a| a.gate.as_str())
        .collect();

    let mut admission = [0usize; 9];
    let mut convergence = [0usize; 9];
    let mut convergence_printed_table = [0usize; 9];
    let mut kill_plan = [0usize; 9];
    let mut late_convergence = [0usize; 9];
    let mut late_kill = [0usize; 9];
    let mut nexar_convergence = [0usize; 9];
    let mut nexar_kill = [0usize; 9];
    let mut kill_exit_reread = [0usize; 9];
    let mut kill_all_reread = [0usize; 9];
    let mut kill_introduced = [0usize; 9];
    let mut program = [0usize; 9];
    let mut recurring_due = [0usize; 9];

    for g in &register.gates {
        let kind = g.effective_kind();
        let gid = g.id.as_str();

        // Recurring gate count across M0..=M8 from its first milestone onward.
        if g.recurring
            && !g.is_kill()
            && let Some(first_ord) = earliest_milestone_ord(g)
        {
            for slot in recurring_due.iter_mut().skip(first_ord as usize) {
                *slot += 1;
            }
        }

        match kind {
            Kind::Admission => {
                // Count all admission parts (including non-blocking sibling admission gates
                // such as INT-FJAX-01/M2, INT-FTUI-01/M3, INT-F3D-01/M3, INT-FDGR-01/M3+M5,
                // INT-FTX-01/M6) in the compiled admission load table; sibling non-blocking
                // semantics remain enforced by `query_exit_in_memory`.
                for p in &g.parts {
                    if let Some(ord) = parse_milestone_ord(&p.milestone) {
                        admission[ord as usize] += 1;
                    }
                }
            }
            Kind::Convergence => {
                if UNSCHEDULED_GATES.contains(&gid) {
                    continue;
                }
                if LATE_CONVERGENCE_IDS.contains(&gid) {
                    for p in &g.parts {
                        if let Some(ord) = parse_milestone_ord(&p.milestone) {
                            late_convergence[ord as usize] += 1;
                        }
                    }
                    continue;
                }
                if NEXAR_CONVERGENCE_IDS.contains(&gid) {
                    for p in &g.parts {
                        if let Some(ord) = parse_milestone_ord(&p.milestone) {
                            nexar_convergence[ord as usize] += 1;
                        }
                    }
                    continue;
                }
                // `GATE-GAUNT-01` recurs at every exit and is listed at none in the compiled
                // per-exit table (`register/rows.rs` / `N40-02`).
                if gid == "GATE-GAUNT-01" {
                    continue;
                }
                let later_ms: &[&str] = STEP5_LATER_PARTS
                    .iter()
                    .find(|(id, _)| *id == gid)
                    .map_or(&[], |(_, ms)| *ms);
                for p in &g.parts {
                    if let Some(ord) = parse_milestone_ord(&p.milestone) {
                        convergence[ord as usize] += 1;
                        if !later_ms.contains(&p.milestone.as_str()) {
                            convergence_printed_table[ord as usize] += 1;
                        }
                    }
                }
            }
            Kind::Program => {
                for p in &g.parts {
                    if let Some(ord) = parse_milestone_ord(&p.milestone) {
                        program[ord as usize] += 1;
                    }
                }
            }
            Kind::Kill => {
                let eff_dec = effective_decided_milestone(g, register)
                    .or_else(|| resolve_neighbour_decided(g, register));
                let is_intro = introduced_ids.contains(gid);
                let is_late = LATE_KILL_IDS.contains(&gid);
                let is_nexar = NEXAR_KILL_IDS.contains(&gid);
                let is_tenfold = gid.starts_with("KILL-TENFOLD-");

                if is_intro {
                    if let Some(ref dec) = eff_dec
                        && let Some(ord) = parse_milestone_ord(dec)
                    {
                        kill_introduced[ord as usize] += 1;
                    }
                    continue;
                }

                if is_nexar {
                    if let Some(ref dec) = eff_dec
                        && let Some(ord) = parse_milestone_ord(dec)
                    {
                        nexar_kill[ord as usize] += 1;
                    }
                    continue;
                }

                if is_late {
                    if let Some(ref dec) = eff_dec
                        && let Some(ord) = parse_milestone_ord(dec)
                    {
                        late_kill[ord as usize] += 1;
                    }
                    if g.kill.scope_kind == Some(ScopeKind::Clause) {
                        // `KILL-COUPLING`'s tray clause at M8 is counted in the late load table (`N40-10`).
                        for rr in &g.kill.reread {
                            if let Some(ord) = parse_milestone_ord(rr) {
                                late_kill[ord as usize] += 1;
                            }
                        }
                    } else {
                        // Explicit re-reads of late rows (KILL-LOOPELIM, KILL-LIMBKERNEL at M3)
                        // count in the plan-time exit re-read tally (`N40-04` step 6, `N40-KA` R-31).
                        for rr in &g.kill.reread {
                            if let Some(ord) = parse_milestone_ord(rr) {
                                kill_exit_reread[ord as usize] += 1;
                                kill_all_reread[ord as usize] += 1;
                            }
                        }
                    }
                    continue;
                }

                if is_tenfold {
                    // Ten-fold kill rows are counted apart as re-read / program-level entries (`N40-04` step 6).
                    if let Some(ref dec) = eff_dec
                        && let Some(ord) = parse_milestone_ord(dec)
                    {
                        kill_all_reread[ord as usize] += 1;
                    }
                    for rr in &g.kill.reread {
                        if let Some(ord) = parse_milestone_ord(rr) {
                            kill_all_reread[ord as usize] += 1;
                        }
                    }
                    continue;
                }

                // Compiled plan-time kill row: counted once at `decided`, plus KILL-MCP at M1
                // (the single second reading counted by the plan's 113-entry table).
                let dec_ord_opt = eff_dec.as_deref().and_then(parse_milestone_ord);
                if let Some(ord) = dec_ord_opt {
                    kill_plan[ord as usize] += 1;
                }
                if gid == "KILL-MCP" && g.kill.reread.iter().any(|r| r == "M1") {
                    kill_plan[1] += 1;
                }

                // Re-read entries for compiled rows:
                match g.kill.mode {
                    KillMode::Exit | KillMode::PilotBeforeFunding => {
                        for rr in &g.kill.reread {
                            if let Some(ord) = parse_milestone_ord(rr) {
                                kill_exit_reread[ord as usize] += 1;
                                kill_all_reread[ord as usize] += 1;
                            }
                        }
                    }
                    KillMode::Rolling => {
                        if g.kill.reread.is_empty() {
                            if let Some(d_ord) = dec_ord_opt {
                                for slot in kill_all_reread.iter_mut().skip((d_ord as usize) + 1) {
                                    *slot += 1;
                                }
                            }
                        } else {
                            for rr in &g.kill.reread {
                                if !(gid == "KILL-MCP" && rr == "M1")
                                    && let Some(ord) = parse_milestone_ord(rr)
                                {
                                    kill_all_reread[ord as usize] += 1;
                                }
                            }
                        }
                    }
                    KillMode::Standing => {
                        if let Some(d_ord) = dec_ord_opt {
                            for slot in kill_all_reread.iter_mut().skip((d_ord as usize) + 1) {
                                *slot += 1;
                            }
                        }
                    }
                }

                // Deferred-to-exit re-read entries from recorded `deferred` decisions.
                let mut seen_def = BTreeSet::new();
                for d in &g.kill.decisions {
                    if d.outcome == KillOutcome::Deferred
                        && let Some(ref target) = d.deferred_to
                        && seen_def.insert(target.clone())
                        && let Some(ord) = parse_milestone_ord(target)
                    {
                        kill_all_reread[ord as usize] += 1;
                    }
                }
            }
        }
    }

    LoadTable {
        admission,
        convergence,
        convergence_printed_table,
        kill_plan,
        late_convergence,
        late_kill,
        nexar_convergence,
        nexar_kill,
        kill_exit_reread,
        kill_all_reread,
        kill_introduced,
        program,
        recurring_due,
    }
}

/// Run the full milestone exit query purely in memory (`N40-04`, determinism class D0).
#[allow(clippy::too_many_arguments)]
pub fn query_exit_in_memory(
    milestone_str: &str,
    register: &Register,
    milestones: Option<&MilestoneRegistry>,
    controls: &Controls,
    control_history: &[ControlHistoryEntry],
    pilots: Option<&PilotRegister>,
    opts: &ExitQueryOptions<'_>,
) -> Result<ExitReport, ExitQueryError> {
    let milestone = MilestoneId::parse(milestone_str)
        .ok_or_else(|| ExitQueryError::InvalidMilestone(milestone_str.to_owned()))?;
    let exit_ord = milestone.index() as u32;
    let exit_ms = milestone.as_str();

    // Enforce load-time invariants that invalidate the register before querying:
    // specifically `no-claim` is only valid on a Reality gate (`no_claim_is_a_record`).
    for g in &register.gates {
        if g.is_kill() {
            continue;
        }
        for p in &g.parts {
            if p.status == Status::NoClaim && g.claim != Some(Claim::Reality) {
                return Err(ExitQueryError::LoadError {
                    reason: "no-claim-on-non-reality".to_owned(),
                    gate: Some(g.id.clone()),
                    detail: format!(
                        "`no-claim` is permitted only on `claim = \"reality\"` gates, found `{}`",
                        g.claim.map_or("none", Claim::as_str)
                    ),
                });
            }
        }
    }

    // Index controls and control-history catches by control ID.
    let ctrl_by_id: BTreeMap<&str, &Control> =
        controls.all().iter().map(|c| (c.id.as_str(), c)).collect();
    let mut ever_caught_controls: BTreeSet<&str> = BTreeSet::new();
    let mut history_caught_for: BTreeMap<(&str, &str), BTreeSet<&str>> = BTreeMap::new();
    for c in controls.all() {
        if c.last_seen.as_ref().is_some_and(|ls| ls.caught) {
            ever_caught_controls.insert(c.id.as_str());
        }
    }
    for h in control_history {
        if h.outcome.eq_ignore_ascii_case("caught") {
            ever_caught_controls.insert(h.id.as_str());
            history_caught_for
                .entry((h.gate.as_str(), h.session.as_str()))
                .or_default()
                .insert(h.id.as_str());
        }
    }

    let mut never_failed_control_ids: Vec<String> = controls
        .all()
        .iter()
        .filter(|c| !ever_caught_controls.contains(c.id.as_str()))
        .map(|c| c.id.clone())
        .collect();
    never_failed_control_ids.sort();
    let never_failed_controls_count = never_failed_control_ids.len();

    // Shared close reasons (failure signal when > 1 bead shares identical close reason).
    let shared_close_reasons = compute_shared_close_reasons(opts.bead_close_reasons.as_ref());
    let shared_close_reasons_count = shared_close_reasons.len();

    // Map each convergence/measured gate to the kill gates that read it.
    let mut readers_by_gate: BTreeMap<&str, Vec<&GateRow>> = BTreeMap::new();
    for g in &register.gates {
        if g.is_kill() {
            for target in &g.kill.reads {
                readers_by_gate.entry(target.as_str()).or_default().push(g);
            }
        }
    }

    let introduced_ids: BTreeSet<&str> = register
        .amendments
        .iter()
        .filter(|a| a.field == AmendmentField::Introduce)
        .map(|a| a.gate.as_str())
        .collect();

    // Baseline part milestones (for RC-14 `moved-later-without-adr` detection).
    let baseline_parts_at_exit: BTreeSet<&str> = opts
        .baseline_register
        .map(|base| {
            base.gates
                .iter()
                .filter(|g| !g.is_kill() && g.parts.iter().any(|p| p.milestone == exit_ms))
                .map(|g| g.id.as_str())
                .collect()
        })
        .unwrap_or_default();

    let active_variant = opts.variant.filter(|v| v.milestone == exit_ms);

    let mut due_parts: Vec<DuePartReport> = Vec::new();
    let mut variants_excluded: Vec<VariantExcludedEntry> = Vec::new();
    let mut unscheduled: Vec<UnscheduledGateEntry> = Vec::new();
    let mut blocking: Vec<BlockingItem> = Vec::new();

    // Sort gates deterministically by id before evaluation so output is 100% permutation-invariant.
    let mut sorted_gates: Vec<&GateRow> = register.gates.iter().collect();
    sorted_gates.sort_by(|a, b| a.id.cmp(&b.id));

    for g in &sorted_gates {
        if g.is_kill() {
            continue;
        }
        let gid = g.id.as_str();

        // Step 2.5: Gates tied to no milestone (`GATE-GROUND-10`) printed from M5 onward, never block.
        if UNSCHEDULED_GATES.contains(&gid) {
            if exit_ord >= 5 {
                let status_str = g
                    .parts
                    .last()
                    .map_or_else(|| "not run".to_owned(), Part::printed_status);
                unscheduled.push(UnscheduledGateEntry {
                    gate_id: g.id.clone(),
                    claim: g.claim,
                    threshold_brief: brief_threshold(g.threshold.as_deref()),
                    printed_status: status_str,
                });
            }
            continue;
        }

        // Check whether this gate had its `exit_ms` part moved to a later exit (with or without ADR).
        let moved_later_adr = find_milestone_move_amendment(register, gid, exit_ms, opts);
        let parts_at_exit: Vec<&Part> = g.parts.iter().filter(|p| p.milestone == exit_ms).collect();

        // Detect `moved-later-without-adr` (`RC-14`, blocking table row 13):
        // Case A: baseline had a part at `exit_ms`, current register dropped `exit_ms` (moving it later).
        // Case B: gate's own declared `milestone == Some(exit_ms)` and all parts sit strictly after `exit_ms`.
        let dropped_from_baseline =
            baseline_parts_at_exit.contains(gid) && parts_at_exit.is_empty();
        let moved_after_own_milestone = parts_at_exit.is_empty()
            && !g.parts.is_empty()
            && g.milestone.as_deref() == Some(exit_ms)
            && g.parts
                .iter()
                .all(|p| parse_milestone_ord(&p.milestone).is_some_and(|o| o > exit_ord));

        if dropped_from_baseline || moved_after_own_milestone {
            if moved_later_adr.is_some() {
                // Authorized by an ADR: not due at `exit_ms`!
                continue;
            }
            let detail = format!(
                "gate `{gid}` part due at `{exit_ms}` was moved to a later milestone without an authorizing ADR"
            );
            due_parts.push(DuePartReport {
                gate_id: g.id.clone(),
                kind: g.effective_kind(),
                claim: g.claim,
                milestone: exit_ms.to_owned(),
                scope: None,
                threshold_brief: brief_threshold(g.threshold.as_deref()),
                raw_status: Status::NotRun,
                printed_status: "not run".to_owned(),
                measured: String::new(),
                receipt_hash: String::new(),
                receipt_commit: String::new(),
                controls_registered: g.controls.clone(),
                controls_caught: Vec::new(),
                recording_session: String::new(),
                implementing_session: String::new(),
                evidence_resolves: false,
                blocks: true,
                blocking_reason: Some("moved-later-without-adr".to_owned()),
                blocking_detail: Some(detail.clone()),
                is_recurring: g.recurring,
                is_sibling_non_blocking: !g.blocks_exit,
                is_pilot_part: false,
                variant_reason: None,
                disposition_slot: Some(String::new()),
            });
            blocking.push(BlockingItem {
                gate_id: g.id.clone(),
                scope: String::new(),
                reason: "moved-later-without-adr".to_owned(),
                detail,
            });
            continue;
        }

        // Check whether a part originally due at an earlier milestone was moved TO `exit_ms` by an ADR
        // (and `g.parts` already carries the part at `exit_ms`, handled cleanly below).
        let is_recurring_due =
            g.recurring && earliest_milestone_ord(g).is_some_and(|first| exit_ord >= first);

        if !parts_at_exit.is_empty() {
            // Sort multiple parts at the same milestone deterministically by scope.
            let mut ordered = parts_at_exit;
            ordered.sort_by(|a, b| {
                a.scope
                    .as_deref()
                    .unwrap_or("")
                    .cmp(b.scope.as_deref().unwrap_or(""))
            });
            for part in ordered {
                let evaluated = evaluate_measured_part(
                    g,
                    Some(part),
                    exit_ms,
                    register,
                    &ctrl_by_id,
                    &history_caught_for,
                    &readers_by_gate,
                    pilots,
                    active_variant,
                    opts,
                );
                if let Some(ref v_reason) = evaluated.variant_reason
                    && let Some(v) = active_variant
                {
                    variants_excluded.push(VariantExcludedEntry {
                        gate_id: g.id.clone(),
                        variant_name: v.name.clone(),
                        adr: v.adr.clone(),
                        reason: v_reason.clone(),
                        printed_status: evaluated.printed_status.clone(),
                    });
                }
                if evaluated.blocks {
                    blocking.push(BlockingItem {
                        gate_id: evaluated.gate_id.clone(),
                        scope: evaluated.scope.clone().unwrap_or_default(),
                        reason: evaluated
                            .blocking_reason
                            .clone()
                            .unwrap_or_else(|| "not-run".to_owned()),
                        detail: evaluated.blocking_detail.clone().unwrap_or_default(),
                    });
                }
                due_parts.push(evaluated);
            }
        } else if is_recurring_due {
            // Recurring gate due at `exit_ms` with no explicit `exit_ms` part recorded yet.
            // Check latest recorded part to distinguish "stale at older commit" vs "never run".
            let latest_prior = g
                .parts
                .iter()
                .filter(|p| parse_milestone_ord(&p.milestone).is_some_and(|o| o <= exit_ord))
                .max_by_key(|p| parse_milestone_ord(&p.milestone).unwrap_or(0));

            let evaluated = evaluate_recurring_carryover(
                g,
                latest_prior,
                exit_ms,
                &ctrl_by_id,
                &history_caught_for,
                active_variant,
                opts,
            );
            if let Some(ref v_reason) = evaluated.variant_reason
                && let Some(v) = active_variant
            {
                variants_excluded.push(VariantExcludedEntry {
                    gate_id: g.id.clone(),
                    variant_name: v.name.clone(),
                    adr: v.adr.clone(),
                    reason: v_reason.clone(),
                    printed_status: evaluated.printed_status.clone(),
                });
            }
            if evaluated.blocks {
                blocking.push(BlockingItem {
                    gate_id: evaluated.gate_id.clone(),
                    scope: evaluated.scope.clone().unwrap_or_default(),
                    reason: evaluated
                        .blocking_reason
                        .clone()
                        .unwrap_or_else(|| "recurring-stale".to_owned()),
                    detail: evaluated.blocking_detail.clone().unwrap_or_default(),
                });
            }
            due_parts.push(evaluated);
        } else if g.parts.is_empty() && g.milestone.as_deref() == Some(exit_ms) {
            // Gate declares `milestone = Mn` with no `[[gate.part]]` yet.
            let evaluated = evaluate_measured_part(
                g,
                None,
                exit_ms,
                register,
                &ctrl_by_id,
                &history_caught_for,
                &readers_by_gate,
                pilots,
                active_variant,
                opts,
            );
            if let Some(ref v_reason) = evaluated.variant_reason
                && let Some(v) = active_variant
            {
                variants_excluded.push(VariantExcludedEntry {
                    gate_id: g.id.clone(),
                    variant_name: v.name.clone(),
                    adr: v.adr.clone(),
                    reason: v_reason.clone(),
                    printed_status: evaluated.printed_status.clone(),
                });
            }
            if evaluated.blocks {
                blocking.push(BlockingItem {
                    gate_id: evaluated.gate_id.clone(),
                    scope: String::new(),
                    reason: evaluated
                        .blocking_reason
                        .clone()
                        .unwrap_or_else(|| "not-run".to_owned()),
                    detail: evaluated.blocking_detail.clone().unwrap_or_default(),
                });
            }
            due_parts.push(evaluated);
        } else if g.milestone.as_deref() == Some(exit_ms)
            && g.parts.len() == 1
            && parse_milestone_ord(&g.parts[0].milestone).is_some_and(|o| o < exit_ord)
            && g.parts[0].status == Status::Pass
        {
            // Blocking table row 12: "A gate that passed before its milestone" -> satisfies `exit_ms`!
            let evaluated = evaluate_measured_part(
                g,
                Some(&g.parts[0]),
                exit_ms,
                register,
                &ctrl_by_id,
                &history_caught_for,
                &readers_by_gate,
                pilots,
                active_variant,
                opts,
            );
            if evaluated.blocks {
                blocking.push(BlockingItem {
                    gate_id: evaluated.gate_id.clone(),
                    scope: evaluated.scope.clone().unwrap_or_default(),
                    reason: evaluated
                        .blocking_reason
                        .clone()
                        .unwrap_or_else(|| "not-run".to_owned()),
                    detail: evaluated.blocking_detail.clone().unwrap_or_default(),
                });
            }
            due_parts.push(evaluated);
        }
    }

    // Step 2.3: Due kill-gate decisions via `register::kill::due_kill_gates`.
    let due_kills_raw = due_kill_gates(register, exit_ms, &opts.kill_due_ctx);
    let mut kills: Vec<DueKillReport> = Vec::with_capacity(due_kills_raw.len());
    for item in due_kills_raw {
        let Some(g) = register.get(&item.gate_id) else {
            continue;
        };
        let cat = classify_kill_due_category(g, exit_ms, &item.effective_decided, &introduced_ids);
        let entries_at_exit: Vec<&KillDecision> = g
            .kill
            .decisions
            .iter()
            .filter(|d| d.effective_exit(Some(&item.effective_decided)) == Some(exit_ms))
            .collect();
        let fallback_text = entries_at_exit
            .last()
            .map(|d| effective_fallback_text(g, d))
            .filter(|s| !s.trim().is_empty())
            .or_else(|| g.kill.fallback.clone())
            .unwrap_or_default();

        let (printed_status, outcomes, adrs, receipts, blocks, blocking_reason, blocking_detail) =
            match &item.status {
                KillDueStatus::DueWhenFundingRequested => (
                    "due when funding requested".to_owned(),
                    Vec::new(),
                    Vec::new(),
                    Vec::new(),
                    false,
                    None,
                    None,
                ),
                KillDueStatus::Deferred {
                    deferred_to,
                    reason,
                } => {
                    let adrs: Vec<String> = entries_at_exit
                        .iter()
                        .map(|d| d.adr.clone())
                        .filter(|s| !s.is_empty())
                        .collect();
                    let receipts: Vec<String> = entries_at_exit
                        .iter()
                        .flat_map(|d| d.receipts.iter().cloned())
                        .collect();
                    let adr_ok = !adrs.is_empty() && adrs.iter().all(|a| adr_resolves(a, opts));
                    if adr_ok {
                        (
                            format!("deferred to {deferred_to} ({reason})"),
                            vec![KillOutcome::Deferred],
                            adrs,
                            receipts,
                            false,
                            None,
                            None,
                        )
                    } else {
                        let detail = format!(
                            "kill gate `{}` deferred to `{deferred_to}` without an existing ADR",
                            g.id
                        );
                        (
                            format!("deferred to {deferred_to} (ADR missing)"),
                            vec![KillOutcome::Deferred],
                            adrs,
                            receipts,
                            true,
                            Some("fallback-without-adr".to_owned()),
                            Some(detail),
                        )
                    }
                }
                KillDueStatus::Missing => {
                    let detail = format!(
                        "kill decision `{}` due at `{exit_ms}` has no recorded outcome",
                        g.id
                    );
                    (
                        "not decided".to_owned(),
                        Vec::new(),
                        Vec::new(),
                        Vec::new(),
                        true,
                        Some("kill-decision-missing".to_owned()),
                        Some(detail),
                    )
                }
                KillDueStatus::Decided { outcomes, .. } => {
                    let adrs: Vec<String> = entries_at_exit
                        .iter()
                        .map(|d| d.adr.clone())
                        .filter(|s| !s.is_empty())
                        .collect();
                    let receipts: Vec<String> = entries_at_exit
                        .iter()
                        .flat_map(|d| d.receipts.iter().cloned())
                        .collect();
                    let missing_adr = entries_at_exit
                        .iter()
                        .any(|d| d.adr.trim().is_empty() || !adr_resolves(&d.adr, opts));
                    // RC-13: every kill decision (except `not-reached` where measurement was unreachable)
                    // must cite at least one resolving receipt!
                    let needs_receipt = entries_at_exit
                        .iter()
                        .any(|d| d.outcome != KillOutcome::NotReached);
                    let missing_receipt = needs_receipt
                        && (receipts.is_empty()
                            || receipts.iter().any(|r| !evidence_item_resolves(r, opts)));

                    let outcome_strs: Vec<&str> = outcomes.iter().map(|o| o.as_str()).collect();
                    let printed = if outcomes.contains(&KillOutcome::Fired) {
                        format!("fired (fallback: {})", brief_text(&fallback_text, 96))
                    } else {
                        outcome_strs.join(", ")
                    };

                    if missing_adr {
                        let detail =
                            format!("kill decision `{}` at `{exit_ms}` is missing its ADR", g.id);
                        (
                            printed,
                            outcomes.clone(),
                            adrs,
                            receipts,
                            true,
                            Some("fallback-without-adr".to_owned()),
                            Some(detail),
                        )
                    } else if missing_receipt {
                        let detail = format!(
                            "kill decision `{}` at `{exit_ms}` cites no resolving measurement receipt (RC-13)",
                            g.id
                        );
                        (
                            printed,
                            outcomes.clone(),
                            adrs,
                            receipts,
                            true,
                            Some("evidence-unresolved".to_owned()),
                            Some(detail),
                        )
                    } else {
                        (printed, outcomes.clone(), adrs, receipts, false, None, None)
                    }
                }
            };

        if blocks {
            blocking.push(BlockingItem {
                gate_id: g.id.clone(),
                scope: String::new(),
                reason: blocking_reason
                    .clone()
                    .unwrap_or_else(|| "kill-decision-missing".to_owned()),
                detail: blocking_detail.clone().unwrap_or_default(),
            });
        }

        kills.push(DueKillReport {
            gate_id: g.id.clone(),
            mode: item.mode,
            effective_decided: item.effective_decided,
            scope_kind: item.scope_kind,
            due_category: cat,
            printed_status,
            outcomes,
            adrs,
            receipts,
            fallback_text,
            blocks,
            blocking_reason,
            blocking_detail,
            disposition_slot: String::new(),
        });
    }

    // Collect capabilities removed from fired [[fallback_exit]] rows, active variants,
    // and caller-supplied default/consequence limits (`N40-32` step 2.4 & step 3).
    let mut capabilities_removed = opts.capabilities_removed.clone();
    for fb in &register.fallback_exits {
        let fb_ord = parse_milestone_ord(&fb.milestone);
        if fb_ord.is_some_and(|o| o > exit_ord) {
            continue;
        }
        let mut matched_source: Option<String> = None;
        for ref_id in &fb.kill_gates {
            if let Some(vid) = ref_id.strip_prefix("variant:") {
                if active_variant.is_some_and(|v| v.id == vid) {
                    matched_source = Some(ref_id.clone());
                    break;
                }
            } else if let Some(kg) = register.get(ref_id).filter(|g| g.is_kill()) {
                let in_force = decisions_in_force_at(kg, register, exit_ms);
                if in_force.values().any(|d| d.outcome == KillOutcome::Fired) {
                    matched_source = Some(kg.id.clone());
                    break;
                }
            }
        }
        if let Some(source) = matched_source {
            capabilities_removed.push(CapabilityRemovedEntry {
                source,
                fallback: fb.exit_with.clone(),
                lost: fb.lost.clone(),
            });
        }
    }
    capabilities_removed.sort();
    capabilities_removed.dedup();

    // Evaluate the "Bets" exit section and checks (a)-(d) when the bet register is provided
    // (`N40-31` §3 & §4).
    let bets_section = opts.bets.map(|bet_reg| {
        let gates_snap = snapshot_from_register_at(
            register,
            exit_ms,
            opts.root.unwrap_or(Path::new(".")),
            Some(bet_reg),
        );
        let mut variant_map = BTreeMap::new();
        if let Some(v) = active_variant {
            for vg in &v.gates {
                variant_map.insert(vg.gate_id.clone(), vg.reason.clone());
            }
        }
        let bet_ctx = BetDecisionContext::from_register(
            register,
            exit_ms,
            opts.root,
            opts.live_adrs.clone(),
            variant_map,
        );
        let include_exit_state = opts.readme_include_exit_state.unwrap_or(exit_ord >= 1);
        let readme_check = opts
            .readme_bets_text
            .as_deref()
            .map(|txt| (txt, include_exit_state));
        let sec = evaluate_bets_for_exit(
            bet_reg,
            register,
            &gates_snap,
            &bet_ctx,
            exit_ms,
            &opts.bet_citations,
            readme_check,
            opts.check_bet_ledgers,
        );
        for f in &sec.findings {
            blocking.push(BlockingItem {
                gate_id: f.bet_id.clone(),
                scope: f.gate_id.clone().unwrap_or_default(),
                reason: f.reason.clone(),
                detail: f.detail.clone(),
            });
        }
        sec
    });

    // Enforce `GATE-GAUNT-02` zero-by-M3 obligations rule (`N38b-49`) when an obligations report
    // is supplied (or loaded automatically by `query_exit_tree`). Rows due at M4 or later remain
    // allowed at M3 (`check_zero_by_m3` inspects `due_by_m3` only).
    if let Some(oblig_rep) = opts.obligations
        && let Some(tier_ms) = crate::tiers::Milestone::parse(exit_ms)
        && let Err(err) = crate::known_answers::coverage::check_zero_by_m3(oblig_rep, tier_ms)
    {
        blocking.push(BlockingItem {
            gate_id: "GATE-GAUNT-02".to_owned(),
            scope: String::new(),
            reason: "obligations-overdue-m3".to_owned(),
            detail: err.message,
        });
    }

    // Canonical deterministic sorts across all report collections (D0).
    due_parts.sort_by(|a, b| {
        (
            kind_sort_key(a.kind),
            a.gate_id.as_str(),
            a.scope.as_deref().unwrap_or(""),
        )
            .cmp(&(
                kind_sort_key(b.kind),
                b.gate_id.as_str(),
                b.scope.as_deref().unwrap_or(""),
            ))
    });
    kills.sort_by(|a, b| a.gate_id.cmp(&b.gate_id));
    variants_excluded.sort();
    unscheduled.sort();
    blocking.sort();
    blocking.dedup();

    let verdict = if blocking.is_empty() {
        ExitVerdict::ExitReady
    } else {
        ExitVerdict::NotReady
    };

    let ms_row: Option<&MilestoneRow> = milestones.map(|reg| reg.row(milestone));
    let milestone_name = ms_row.map_or_else(|| exit_ms.to_owned(), |r| r.name.clone());
    let exit_observable = ms_row.map_or_else(String::new, |r| r.exit_observable.clone());
    let stop_rule = ms_row.map_or_else(String::new, |r| r.stop_rule.clone());
    let demonstrations = ms_row.map_or_else(Vec::new, |r| r.demonstrates.clone());
    let demonstrations_present = opts
        .demonstration_receipts_present
        .unwrap_or_else(|| check_demonstration_receipts(&demonstrations, ms_row, opts));

    let load_table = compute_load_table(register);
    let register_digest = format!("blake3:{}", canonical_register_digest(register).to_hex());
    let commit = opts
        .exit_commit
        .clone()
        .unwrap_or_else(|| "HEAD".to_owned());

    Ok(ExitReport {
        schema: EXIT_REPORT_SCHEMA.to_owned(),
        milestone,
        milestone_name,
        commit,
        register_digest,
        verdict,
        exit_observable,
        stop_rule,
        demonstrations,
        demonstrations_present,
        due: due_parts,
        kills,
        variants_excluded,
        capabilities_removed,
        unscheduled,
        blocking,
        bets: bets_section,
        never_failed_controls_count,
        never_failed_control_ids,
        shared_close_reasons_count,
        shared_close_reasons,
        load_table,
    })
}

/// Load registries under `root` and run the milestone exit query (`N40-04`).
pub fn query_exit_tree(
    root: &Path,
    milestone_str: &str,
    opts: &ExitQueryOptions<'_>,
) -> Result<ExitReport, ExitQueryError> {
    let gates_bytes = fs::read(root.join(GATES_PATH))
        .map_err(|e| ExitQueryError::Io(format!("read {GATES_PATH}: {e}")))?;
    let register = parse_register_bytes(&gates_bytes, GATES_PATH).map_err(|vs| {
        let first = vs.first().map_or_else(
            || "parse_register_bytes failed".to_owned(),
            ToString::to_string,
        );
        ExitQueryError::Parse(first)
    })?;

    let milestones_path = root.join(MILESTONES_PATH);
    let milestones = if milestones_path.is_file() {
        Some(
            MilestoneRegistry::load(&milestones_path)
                .map_err(|e| ExitQueryError::Parse(e.to_string()))?,
        )
    } else {
        None
    };

    let (controls, _) = Controls::load(root).map_err(|e| ExitQueryError::Parse(e.to_string()))?;

    let history_path = root.join(CONTROL_HISTORY_PATH);
    let control_history = if history_path.is_file() {
        let raw = fs::read_to_string(&history_path)
            .map_err(|e| ExitQueryError::Io(format!("read {CONTROL_HISTORY_PATH}: {e}")))?;
        parse_history_ndjson(&raw, CONTROL_HISTORY_PATH).map_err(ExitQueryError::Parse)?
    } else {
        Vec::new()
    };

    let pilots_path = root.join(PILOTS_PATH);
    let pilots = if pilots_path.is_file() {
        Some(load_register(root).map_err(|e| ExitQueryError::Parse(e.to_string()))?)
    } else {
        None
    };

    let loaded_bets = if opts.bets.is_none() {
        let bets_path = root.join(BETS_REGISTRY_PATH);
        if bets_path.is_file() {
            Some(
                BetRegister::from_path(&bets_path)
                    .map_err(|e| ExitQueryError::Parse(e.to_string()))?,
            )
        } else {
            None
        }
    } else {
        None
    };

    let loaded_obligations = if opts.obligations.is_none()
        && crate::known_answers::coverage::has_obligations_inputs(root)
    {
        let rep = crate::known_answers::coverage::compute_obligations_report(root, milestone_str)
            .map_err(|e| ExitQueryError::Parse(format!("compute obligations report: {e}")))?;
        rep.check_coverage_reconciliation()
            .map_err(|e| ExitQueryError::Parse(format!("obligations reconciliation: {e}")))?;
        Some(rep)
    } else {
        None
    };

    let mut effective_opts = opts.clone();
    effective_opts.root = Some(root);
    if effective_opts.exit_commit.is_none() {
        effective_opts.exit_commit = detect_git_head(root);
    }
    if effective_opts.bets.is_none() {
        effective_opts.bets = loaded_bets.as_ref();
        effective_opts.check_bet_ledgers = true;
    }
    if effective_opts.obligations.is_none() {
        effective_opts.obligations = loaded_obligations.as_ref();
    }
    if effective_opts.bets.is_some()
        && effective_opts.readme_bets_text.is_none()
        && parse_milestone_ord(milestone_str).is_some_and(|o| o >= 1)
    {
        let readme_path = root.join("README.md");
        let txt = fs::read_to_string(&readme_path).map_err(|e| {
            ExitQueryError::Io(format!(
                "read `{}` required for `{milestone_str}` bets check (d) with live bet register: {e}",
                readme_path.display()
            ))
        })?;
        effective_opts.readme_bets_text = Some(txt);
    }
    // Defaults in force at this exit remove capabilities too (`N40-35`, check (b)).
    if let Some(exit) = crate::exit::open::Milestone::parse(milestone_str) {
        let removed = crate::exit::owner_input::capabilities_removed(root, exit)
            .map_err(|e| ExitQueryError::Parse(e.to_string()))?;
        effective_opts.capabilities_removed.extend(removed);
    }

    query_exit_in_memory(
        milestone_str,
        &register,
        milestones.as_ref(),
        &controls,
        &control_history,
        pilots.as_ref(),
        &effective_opts,
    )
}

/// Evaluate one measured-gate part against all 14 rows of `N40-04` Step 4's blocking table.
#[allow(clippy::too_many_arguments)]
fn evaluate_measured_part(
    g: &GateRow,
    part_opt: Option<&Part>,
    exit_ms: &str,
    register: &Register,
    ctrl_by_id: &BTreeMap<&str, &Control>,
    history_caught_for: &BTreeMap<(&str, &str), BTreeSet<&str>>,
    readers_by_gate: &BTreeMap<&str, Vec<&GateRow>>,
    pilots: Option<&PilotRegister>,
    active_variant: Option<&VariantRecord>,
    opts: &ExitQueryOptions<'_>,
) -> DuePartReport {
    let scope = part_opt.and_then(|p| p.scope.clone());
    let threshold_brief = brief_threshold(g.threshold.as_deref());
    let raw_status = part_opt.map_or(Status::NotRun, |p| p.status);
    let measured = part_opt.map_or_else(String::new, |p| p.measured.clone());
    let receipt_hash = part_opt.map_or_else(String::new, |p| p.receipt.clone());
    let receipt_commit = part_opt.map_or_else(String::new, |p| p.commit.clone());
    let recording_session = part_opt.map_or_else(String::new, |p| p.recorded.session.clone());
    let implementing_session =
        part_opt.map_or_else(String::new, |p| p.recorded.implemented_by.clone());
    let controls_registered = g.controls.clone();

    // Row 14: Pilot part (`scope = "pilot: <id>"`) — reads `[[pilot.result]]` directly,
    // ignores `not-run` in `gates.toml`, NEVER prints `pass`, and takes no disposition slot!
    if let Some(pilot_id) = part_opt.and_then(Part::pilot_scope_id) {
        return evaluate_pilot_part(g, exit_ms, scope, threshold_brief, pilot_id, pilots, opts);
    }

    // Check which registered controls were caught in this run.
    let controls_caught =
        collect_caught_controls(g, part_opt, ctrl_by_id, history_caught_for, exit_ms);
    let evidence_resolves = check_part_evidence_resolves(g, part_opt, opts).is_ok();

    // Row 10: Sibling admission gate (`blocks_exit == false`) in ANY state -> never blocks, printed.
    if !g.blocks_exit {
        let printed = part_opt.map_or_else(|| "not run".to_owned(), Part::printed_status);
        return DuePartReport {
            gate_id: g.id.clone(),
            kind: g.effective_kind(),
            claim: g.claim,
            milestone: exit_ms.to_owned(),
            scope,
            threshold_brief,
            raw_status,
            printed_status: printed,
            measured,
            receipt_hash,
            receipt_commit,
            controls_registered,
            controls_caught,
            recording_session,
            implementing_session,
            evidence_resolves,
            blocks: false,
            blocking_reason: None,
            blocking_detail: None,
            is_recurring: g.recurring,
            is_sibling_non_blocking: true,
            is_pilot_part: false,
            variant_reason: None,
            disposition_slot: Some(String::new()),
        };
    }

    // Evaluate remaining rows of the blocking table by status.
    match raw_status {
        Status::Pass => {
            let part = part_opt.expect("Status::Pass requires a part");
            match verify_pass_conditions(g, part, exit_ms, &controls_caught, ctrl_by_id, opts) {
                Ok(()) => DuePartReport {
                    gate_id: g.id.clone(),
                    kind: g.effective_kind(),
                    claim: g.claim,
                    milestone: exit_ms.to_owned(),
                    scope,
                    threshold_brief,
                    raw_status,
                    printed_status: "pass".to_owned(),
                    measured,
                    receipt_hash,
                    receipt_commit,
                    controls_registered,
                    controls_caught,
                    recording_session,
                    implementing_session,
                    evidence_resolves: true,
                    blocks: false,
                    blocking_reason: None,
                    blocking_detail: None,
                    is_recurring: g.recurring,
                    is_sibling_non_blocking: false,
                    is_pilot_part: false,
                    variant_reason: None,
                    disposition_slot: Some(String::new()),
                },
                Err((reason, detail)) => {
                    // Row 2: A `pass` failing any condition is VOID and printed as `not run`!
                    DuePartReport {
                        gate_id: g.id.clone(),
                        kind: g.effective_kind(),
                        claim: g.claim,
                        milestone: exit_ms.to_owned(),
                        scope,
                        threshold_brief,
                        raw_status,
                        printed_status: "not run".to_owned(),
                        measured,
                        receipt_hash,
                        receipt_commit,
                        controls_registered,
                        controls_caught,
                        recording_session,
                        implementing_session,
                        evidence_resolves: reason != "evidence-unresolved"
                            && reason != "receipt-dirty-tree"
                            && reason != "wrong-receipt-class",
                        blocks: true,
                        blocking_reason: Some(reason),
                        blocking_detail: Some(detail),
                        is_recurring: g.recurring,
                        is_sibling_non_blocking: false,
                        is_pilot_part: false,
                        variant_reason: None,
                        disposition_slot: Some(String::new()),
                    }
                }
            }
        }
        Status::Killed => {
            // Row 3: `killed` with a kill decision `fired` and its ADR -> non-blocking, prints fallback.
            let fired =
                find_fired_kill_for_gate(g, part_opt, exit_ms, register, readers_by_gate, opts);
            match fired {
                Ok(fallback_name) => DuePartReport {
                    gate_id: g.id.clone(),
                    kind: g.effective_kind(),
                    claim: g.claim,
                    milestone: exit_ms.to_owned(),
                    scope,
                    threshold_brief,
                    raw_status,
                    printed_status: format!("killed: fallback adopted ({fallback_name})"),
                    measured,
                    receipt_hash,
                    receipt_commit,
                    controls_registered,
                    controls_caught,
                    recording_session,
                    implementing_session,
                    evidence_resolves,
                    blocks: false,
                    blocking_reason: None,
                    blocking_detail: None,
                    is_recurring: g.recurring,
                    is_sibling_non_blocking: false,
                    is_pilot_part: false,
                    variant_reason: None,
                    disposition_slot: Some(String::new()),
                },
                Err((reason, detail)) => DuePartReport {
                    gate_id: g.id.clone(),
                    kind: g.effective_kind(),
                    claim: g.claim,
                    milestone: exit_ms.to_owned(),
                    scope,
                    threshold_brief,
                    raw_status,
                    printed_status: part_opt
                        .map_or_else(|| "killed".to_owned(), Part::printed_status),
                    measured,
                    receipt_hash,
                    receipt_commit,
                    controls_registered,
                    controls_caught,
                    recording_session,
                    implementing_session,
                    evidence_resolves,
                    blocks: true,
                    blocking_reason: Some(reason),
                    blocking_detail: Some(detail),
                    is_recurring: g.recurring,
                    is_sibling_non_blocking: false,
                    is_pilot_part: false,
                    variant_reason: None,
                    disposition_slot: Some(String::new()),
                },
            }
        }
        Status::Fail => {
            // Rows 3, 4, 5, 6: if a reading kill gate ALREADY fired with a resolving ADR,
            // the fallback is the plan -> non-blocking and prints the fallback's name (N40-04 AC6)!
            let fired =
                find_fired_kill_for_gate(g, part_opt, exit_ms, register, readers_by_gate, opts);
            match fired {
                Ok(fallback_name) => DuePartReport {
                    gate_id: g.id.clone(),
                    kind: g.effective_kind(),
                    claim: g.claim,
                    milestone: exit_ms.to_owned(),
                    scope,
                    threshold_brief,
                    raw_status,
                    printed_status: format!("killed: fallback adopted ({fallback_name})"),
                    measured,
                    receipt_hash,
                    receipt_commit,
                    controls_registered,
                    controls_caught,
                    recording_session,
                    implementing_session,
                    evidence_resolves,
                    blocks: false,
                    blocking_reason: None,
                    blocking_detail: None,
                    is_recurring: g.recurring,
                    is_sibling_non_blocking: false,
                    is_pilot_part: false,
                    variant_reason: None,
                    disposition_slot: Some(String::new()),
                },
                Err((reason, detail))
                    if reason == "fallback-without-adr" || reason == "evidence-unresolved" =>
                {
                    DuePartReport {
                        gate_id: g.id.clone(),
                        kind: g.effective_kind(),
                        claim: g.claim,
                        milestone: exit_ms.to_owned(),
                        scope,
                        threshold_brief,
                        raw_status,
                        printed_status: "fail".to_owned(),
                        measured,
                        receipt_hash,
                        receipt_commit,
                        controls_registered,
                        controls_caught,
                        recording_session,
                        implementing_session,
                        evidence_resolves,
                        blocks: true,
                        blocking_reason: Some(reason),
                        blocking_detail: Some(detail),
                        is_recurring: g.recurring,
                        is_sibling_non_blocking: false,
                        is_pilot_part: false,
                        variant_reason: None,
                        disposition_slot: Some(String::new()),
                    }
                }
                Err(_) => {
                    let (printed, reason, detail) = classify_fail_against_kill_readers(
                        g,
                        exit_ms,
                        register,
                        readers_by_gate,
                        opts,
                    );
                    DuePartReport {
                        gate_id: g.id.clone(),
                        kind: g.effective_kind(),
                        claim: g.claim,
                        milestone: exit_ms.to_owned(),
                        scope,
                        threshold_brief,
                        raw_status,
                        printed_status: printed,
                        measured,
                        receipt_hash,
                        receipt_commit,
                        controls_registered,
                        controls_caught,
                        recording_session,
                        implementing_session,
                        evidence_resolves,
                        blocks: true,
                        blocking_reason: Some(reason),
                        blocking_detail: Some(detail),
                        is_recurring: g.recurring,
                        is_sibling_non_blocking: false,
                        is_pilot_part: false,
                        variant_reason: None,
                        disposition_slot: Some(String::new()),
                    }
                }
            }
        }
        Status::NotRun => {
            // Row 7: `not-run` blocks UNLESS an active variant record lists the gate with a reason.
            if let Some(v) = active_variant
                && let Some(v_reason) = v.reason_for(&g.id)
            {
                DuePartReport {
                    gate_id: g.id.clone(),
                    kind: g.effective_kind(),
                    claim: g.claim,
                    milestone: exit_ms.to_owned(),
                    scope,
                    threshold_brief,
                    raw_status,
                    printed_status: format!("not run (variant: {})", v.name),
                    measured,
                    receipt_hash,
                    receipt_commit,
                    controls_registered,
                    controls_caught,
                    recording_session,
                    implementing_session,
                    evidence_resolves: false,
                    blocks: false,
                    blocking_reason: None,
                    blocking_detail: None,
                    is_recurring: g.recurring,
                    is_sibling_non_blocking: false,
                    is_pilot_part: false,
                    variant_reason: Some(v_reason.to_owned()),
                    disposition_slot: Some(String::new()),
                }
            } else {
                DuePartReport {
                    gate_id: g.id.clone(),
                    kind: g.effective_kind(),
                    claim: g.claim,
                    milestone: exit_ms.to_owned(),
                    scope,
                    threshold_brief,
                    raw_status,
                    printed_status: "not run".to_owned(),
                    measured,
                    receipt_hash,
                    receipt_commit,
                    controls_registered,
                    controls_caught,
                    recording_session,
                    implementing_session,
                    evidence_resolves: false,
                    blocks: true,
                    blocking_reason: Some("not-run".to_owned()),
                    blocking_detail: Some(format!(
                        "gate `{}` part due at `{exit_ms}` has not been run",
                        g.id
                    )),
                    is_recurring: g.recurring,
                    is_sibling_non_blocking: false,
                    is_pilot_part: false,
                    variant_reason: None,
                    disposition_slot: Some(String::new()),
                }
            }
        }
        Status::Blocked => {
            // Row 8: `blocked` blocks until open question answered/defaulted by ADR or
            // late row `claim-reading` confirmed by amendment.
            let q = part_opt
                .and_then(|p| p.open_question.as_deref().or(p.detail.as_deref()))
                .unwrap_or("unresolved open question");
            DuePartReport {
                gate_id: g.id.clone(),
                kind: g.effective_kind(),
                claim: g.claim,
                milestone: exit_ms.to_owned(),
                scope,
                threshold_brief,
                raw_status,
                printed_status: format!("blocked: {q}"),
                measured,
                receipt_hash,
                receipt_commit,
                controls_registered,
                controls_caught,
                recording_session,
                implementing_session,
                evidence_resolves,
                blocks: true,
                blocking_reason: Some("blocked".to_owned()),
                blocking_detail: Some(format!("gate `{}` at `{exit_ms}` is blocked ({q})", g.id)),
                is_recurring: g.recurring,
                is_sibling_non_blocking: false,
                is_pilot_part: false,
                variant_reason: None,
                disposition_slot: Some(String::new()),
            }
        }
        Status::NoClaim => {
            // Row 9: `no-claim` on a Reality gate is a valid non-blocking record
            // (non-Reality `no-claim` was already rejected as a load error above).
            DuePartReport {
                gate_id: g.id.clone(),
                kind: g.effective_kind(),
                claim: g.claim,
                milestone: exit_ms.to_owned(),
                scope,
                threshold_brief,
                raw_status,
                printed_status: "no-claim".to_owned(),
                measured,
                receipt_hash,
                receipt_commit,
                controls_registered,
                controls_caught,
                recording_session,
                implementing_session,
                evidence_resolves,
                blocks: false,
                blocking_reason: None,
                blocking_detail: None,
                is_recurring: g.recurring,
                is_sibling_non_blocking: false,
                is_pilot_part: false,
                variant_reason: None,
                disposition_slot: Some(String::new()),
            }
        }
        Status::Superseded => {
            let succ = part_opt.and_then(|p| p.detail.as_deref()).unwrap_or("");
            let has_adr =
                !succ.trim().is_empty() && register.amendments.iter().any(|a| a.gate == g.id);
            let blocks = !has_adr;
            DuePartReport {
                gate_id: g.id.clone(),
                kind: g.effective_kind(),
                claim: g.claim,
                milestone: exit_ms.to_owned(),
                scope,
                threshold_brief,
                raw_status,
                printed_status: part_opt
                    .map_or_else(|| "superseded".to_owned(), Part::printed_status),
                measured,
                receipt_hash,
                receipt_commit,
                controls_registered,
                controls_caught,
                recording_session,
                implementing_session,
                evidence_resolves,
                blocks,
                blocking_reason: blocks.then(|| "superseded-without-adr".to_owned()),
                blocking_detail: blocks.then(|| {
                    format!(
                        "gate `{}` at `{exit_ms}` is superseded without a recorded amendment/ADR",
                        g.id
                    )
                }),
                is_recurring: g.recurring,
                is_sibling_non_blocking: false,
                is_pilot_part: false,
                variant_reason: None,
                disposition_slot: Some(String::new()),
            }
        }
    }
}

/// Evaluate a recurring gate carried forward to `exit_ms` where no `[[gate.part]]` for `exit_ms`
/// has been recorded yet (Step 2.2: fresh ONLY if its receipt's commit is the exit candidate's commit).
fn evaluate_recurring_carryover(
    g: &GateRow,
    latest_prior: Option<&Part>,
    exit_ms: &str,
    ctrl_by_id: &BTreeMap<&str, &Control>,
    history_caught_for: &BTreeMap<(&str, &str), BTreeSet<&str>>,
    active_variant: Option<&VariantRecord>,
    opts: &ExitQueryOptions<'_>,
) -> DuePartReport {
    let threshold_brief = brief_threshold(g.threshold.as_deref());
    let controls_caught =
        collect_caught_controls(g, latest_prior, ctrl_by_id, history_caught_for, exit_ms);

    // If the latest recorded part was recorded at the EXACT exit candidate commit and passes all
    // pass conditions, it is fresh for this exit; otherwise an older commit is stale!
    if let Some(p) = latest_prior
        && p.status == Status::Pass
    {
        let commit_matches = opts
            .exit_commit
            .as_deref()
            .is_some_and(|c| !c.trim().is_empty() && p.commit.trim() == c.trim());
        if commit_matches
            && verify_pass_conditions(g, p, exit_ms, &controls_caught, ctrl_by_id, opts).is_ok()
        {
            return DuePartReport {
                gate_id: g.id.clone(),
                kind: g.effective_kind(),
                claim: g.claim,
                milestone: exit_ms.to_owned(),
                scope: Some(format!("recurring at {exit_ms}")),
                threshold_brief,
                raw_status: Status::Pass,
                printed_status: "pass".to_owned(),
                measured: p.measured.clone(),
                receipt_hash: p.receipt.clone(),
                receipt_commit: p.commit.clone(),
                controls_registered: g.controls.clone(),
                controls_caught,
                recording_session: p.recorded.session.clone(),
                implementing_session: p.recorded.implemented_by.clone(),
                evidence_resolves: true,
                blocks: false,
                blocking_reason: None,
                blocking_detail: None,
                is_recurring: true,
                is_sibling_non_blocking: false,
                is_pilot_part: false,
                variant_reason: None,
                disposition_slot: Some(String::new()),
            };
        }
        // Recorded at an older commit -> reported stale!
        let older_commit = if p.commit.trim().is_empty() {
            "none".to_owned()
        } else {
            p.commit.clone()
        };
        let detail = format!(
            "recurring gate `{}` at `{exit_ms}` was last recorded at older commit `{older_commit}` (exit candidate `{}`): stale",
            g.id,
            opts.exit_commit.as_deref().unwrap_or("HEAD")
        );
        return DuePartReport {
            gate_id: g.id.clone(),
            kind: g.effective_kind(),
            claim: g.claim,
            milestone: exit_ms.to_owned(),
            scope: Some(format!("recurring at {exit_ms}")),
            threshold_brief,
            raw_status: Status::NotRun,
            printed_status: "stale".to_owned(),
            measured: p.measured.clone(),
            receipt_hash: p.receipt.clone(),
            receipt_commit: p.commit.clone(),
            controls_registered: g.controls.clone(),
            controls_caught,
            recording_session: p.recorded.session.clone(),
            implementing_session: p.recorded.implemented_by.clone(),
            evidence_resolves: false,
            blocks: true,
            blocking_reason: Some("recurring-stale".to_owned()),
            blocking_detail: Some(detail),
            is_recurring: true,
            is_sibling_non_blocking: false,
            is_pilot_part: false,
            variant_reason: None,
            disposition_slot: Some(String::new()),
        };
    }

    if let Some(v) = active_variant
        && let Some(v_reason) = v.reason_for(&g.id)
    {
        return DuePartReport {
            gate_id: g.id.clone(),
            kind: g.effective_kind(),
            claim: g.claim,
            milestone: exit_ms.to_owned(),
            scope: Some(format!("recurring at {exit_ms}")),
            threshold_brief,
            raw_status: Status::NotRun,
            printed_status: format!("not run (variant: {})", v.name),
            measured: String::new(),
            receipt_hash: String::new(),
            receipt_commit: String::new(),
            controls_registered: g.controls.clone(),
            controls_caught: Vec::new(),
            recording_session: String::new(),
            implementing_session: String::new(),
            evidence_resolves: false,
            blocks: false,
            blocking_reason: None,
            blocking_detail: None,
            is_recurring: true,
            is_sibling_non_blocking: false,
            is_pilot_part: false,
            variant_reason: Some(v_reason.to_owned()),
            disposition_slot: Some(String::new()),
        };
    }

    DuePartReport {
        gate_id: g.id.clone(),
        kind: g.effective_kind(),
        claim: g.claim,
        milestone: exit_ms.to_owned(),
        scope: Some(format!("recurring at {exit_ms}")),
        threshold_brief,
        raw_status: Status::NotRun,
        printed_status: "not run".to_owned(),
        measured: String::new(),
        receipt_hash: String::new(),
        receipt_commit: String::new(),
        controls_registered: g.controls.clone(),
        controls_caught: Vec::new(),
        recording_session: String::new(),
        implementing_session: String::new(),
        evidence_resolves: false,
        blocks: true,
        blocking_reason: Some("not-run".to_owned()),
        blocking_detail: Some(format!(
            "recurring gate `{}` has no fresh run for `{exit_ms}`",
            g.id
        )),
        is_recurring: true,
        is_sibling_non_blocking: false,
        is_pilot_part: false,
        variant_reason: None,
        disposition_slot: Some(String::new()),
    }
}

/// Evaluate a pilot-scoped part (`scope = "pilot: <id>"`, blocking table row 14).
///
/// Ignores the part's `not-run` status in `gates.toml`; resolves directly against `pilots.toml`
/// and `receipts/pilots/`. Never prints `pass` and takes no reviewer disposition slot.
fn evaluate_pilot_part(
    g: &GateRow,
    exit_ms: &str,
    scope: Option<String>,
    threshold_brief: String,
    pilot_id: &str,
    pilots: Option<&PilotRegister>,
    opts: &ExitQueryOptions<'_>,
) -> DuePartReport {
    let resolved: Option<&PilotResult> = pilots.and_then(|reg| reg.get(pilot_id)).and_then(|rec| {
        rec.results.iter().rev().find(|res| {
            pilot_result_receipt_resolves(res, opts) && pilot_result_commit_is_ancestor(res, opts)
        })
    });

    if let Some(res) = resolved {
        DuePartReport {
            gate_id: g.id.clone(),
            kind: g.effective_kind(),
            claim: g.claim,
            milestone: exit_ms.to_owned(),
            scope,
            threshold_brief,
            raw_status: Status::NotRun,
            printed_status: format!("pilot: {}", res.verdict.as_str()),
            measured: format!("pilot {} ({})", pilot_id, res.verdict.as_str()),
            receipt_hash: res.receipt.clone(),
            receipt_commit: res.commit.clone().unwrap_or_default(),
            controls_registered: g.controls.clone(),
            controls_caught: Vec::new(),
            recording_session: String::new(),
            implementing_session: String::new(),
            evidence_resolves: true,
            blocks: false,
            blocking_reason: None,
            blocking_detail: None,
            is_recurring: g.recurring,
            is_sibling_non_blocking: false,
            is_pilot_part: true,
            variant_reason: None,
            disposition_slot: None,
        }
    } else {
        let detail = format!(
            "pilot part `{}` (scope `pilot: {pilot_id}`) has no [[pilot.result]] with a resolving receipt under `receipts/pilots/` and ancestor commit",
            g.id
        );
        DuePartReport {
            gate_id: g.id.clone(),
            kind: g.effective_kind(),
            claim: g.claim,
            milestone: exit_ms.to_owned(),
            scope,
            threshold_brief,
            raw_status: Status::NotRun,
            printed_status: "pilot: missing".to_owned(),
            measured: String::new(),
            receipt_hash: String::new(),
            receipt_commit: String::new(),
            controls_registered: g.controls.clone(),
            controls_caught: Vec::new(),
            recording_session: String::new(),
            implementing_session: String::new(),
            evidence_resolves: false,
            blocks: true,
            blocking_reason: Some("pilot-result-missing".to_owned()),
            blocking_detail: Some(detail),
            is_recurring: g.recurring,
            is_sibling_non_blocking: false,
            is_pilot_part: true,
            variant_reason: None,
            disposition_slot: None,
        }
    }
}

fn pilot_result_receipt_resolves(res: &PilotResult, opts: &ExitQueryOptions<'_>) -> bool {
    let raw = res.receipt.trim();
    if raw.is_empty() {
        return false;
    }
    if let Some(ref live) = opts.live_evidence
        && (live.contains(raw) || res.receipt_hash().is_some_and(|h| live.contains(h)))
    {
        return true;
    }
    if let Some(root) = opts.root
        && let Some(rel) = res.receipt_rel_path()
    {
        return root.join(rel).is_file();
    }
    false
}

fn pilot_result_commit_is_ancestor(res: &PilotResult, opts: &ExitQueryOptions<'_>) -> bool {
    let Some(res_commit) = res
        .commit
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        // When a pilot result omits `commit` (non-git synthetic test), allow only if neither
        // `exit_commit` nor `ancestor_commits` is enforced.
        return opts.exit_commit.is_none() && opts.ancestor_commits.is_none();
    };
    if let Some(ref anc) = opts.ancestor_commits {
        return anc.contains(res_commit);
    }
    let Some(exit_commit) = opts
        .exit_commit
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return true;
    };
    if res_commit == exit_commit {
        return true;
    }
    if let Some(root) = opts.root {
        return git_is_ancestor(root, res_commit, exit_commit);
    }
    false
}

/// Verify all pass preconditions for blocking table rows 1 & 2 (`RC-01`..`RC-05`, `RC-15`, recurring freshness).
fn verify_pass_conditions(
    g: &GateRow,
    part: &Part,
    exit_ms: &str,
    controls_caught: &[String],
    ctrl_by_id: &BTreeMap<&str, &Control>,
    opts: &ExitQueryOptions<'_>,
) -> Result<(), (String, String)> {
    // (1) RC-01: controls non-empty.
    if g.controls.is_empty() {
        return Err((
            "pass-without-control".to_owned(),
            format!(
                "gate `{}` pass has no registered negative controls (RC-01)",
                g.id
            ),
        ));
    }

    // (2) RC-02: every due runnable control caught in the same run.
    let exit_ord = parse_milestone_ord(exit_ms);
    let mut due_controls: Vec<&str> = Vec::new();
    for cid in &g.controls {
        let Some(ctrl) = ctrl_by_id.get(cid.as_str()) else {
            return Err((
                "control-not-caught".to_owned(),
                format!("gate `{}` references missing control `{cid}` (RC-02)", g.id),
            ));
        };
        let deferred = ctrl
            .due
            .as_deref()
            .and_then(parse_milestone_ord)
            .is_some_and(|dm| exit_ord.is_some_and(|em| dm > em));
        if !deferred && ctrl.state == frob_core::testkit::registry::ControlState::Runnable {
            due_controls.push(cid.as_str());
        }
    }
    if due_controls.is_empty() {
        return Err((
            "pass-without-control".to_owned(),
            format!(
                "gate `{}` has no due runnable negative control at `{exit_ms}` (RC-01)",
                g.id
            ),
        ));
    }
    // (2) RC-03: recording session != implementing session.
    // Check self-certification before per-session control catch so a self-certified pass
    // recorded under an implementing session reports `self-certified` directly.
    if part.recorded.session.trim().is_empty()
        || is_session_implementer(&part.recorded.session, &part.recorded.implemented_by)
    {
        return Err((
            "self-certified".to_owned(),
            format!(
                "gate `{}` pass recorded by implementing session `{}` (RC-03)",
                g.id, part.recorded.session
            ),
        ));
    }

    // (3) RC-02: every due runnable control was caught in the recording session.
    for cid in due_controls {
        if !controls_caught.iter().any(|c| c == cid) {
            return Err((
                "control-not-caught".to_owned(),
                format!(
                    "gate `{}` control `{cid}` was not caught in session `{}` (RC-02)",
                    g.id, part.recorded.session
                ),
            ));
        }
    }

    // (4) RC-05: measured non-empty and not byte-equal to threshold.
    let measured_t = part.measured.trim();
    if measured_t.is_empty() {
        return Err((
            "target-as-measurement".to_owned(),
            format!("gate `{}` pass has empty `measured` value (RC-05)", g.id),
        ));
    }
    if let Some(th) = g.threshold.as_deref()
        && !th.trim().is_empty()
        && measured_t == th.trim()
    {
        return Err((
            "target-as-measurement".to_owned(),
            format!(
                "gate `{}` `measured` is byte-equal to `threshold` (RC-05)",
                g.id
            ),
        ));
    }

    // (5) RC-04, RC-15, and receipt class verification.
    check_part_evidence_resolves(g, Some(part), opts)?;

    // (6) Recurring freshness: receipt commit must equal exit candidate commit.
    if g.recurring
        && let Some(exit_commit) = opts
            .exit_commit
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        && part.commit.trim() != exit_commit
    {
        return Err((
            "recurring-stale".to_owned(),
            format!(
                "recurring gate `{}` recorded at older commit `{}` != exit candidate `{exit_commit}`",
                g.id, part.commit
            ),
        ));
    }

    Ok(())
}

fn collect_caught_controls(
    g: &GateRow,
    part_opt: Option<&Part>,
    ctrl_by_id: &BTreeMap<&str, &Control>,
    history_caught_for: &BTreeMap<(&str, &str), BTreeSet<&str>>,
    _exit_ms: &str,
) -> Vec<String> {
    let Some(part) = part_opt else {
        return Vec::new();
    };
    let session = part.recorded.session.trim();
    let hist_set = history_caught_for.get(&(g.id.as_str(), session));
    let mut caught = Vec::new();
    for cid in &g.controls {
        let from_last_seen = ctrl_by_id
            .get(cid.as_str())
            .and_then(|c| c.last_seen.as_ref())
            .is_some_and(|ls| ls.caught && (session.is_empty() || ls.session.trim() == session));
        let from_hist = hist_set.is_some_and(|s| s.contains(cid.as_str()));
        if from_last_seen || from_hist {
            caught.push(cid.clone());
        }
    }
    caught.sort();
    caught.dedup();
    caught
}

fn check_part_evidence_resolves(
    g: &GateRow,
    part_opt: Option<&Part>,
    opts: &ExitQueryOptions<'_>,
) -> Result<(), (String, String)> {
    let Some(part) = part_opt else {
        return Err((
            "evidence-unresolved".to_owned(),
            format!("gate `{}` has no recorded part", g.id),
        ));
    };

    let mut items: Vec<&str> = Vec::new();
    if !part.receipt.trim().is_empty() {
        items.push(part.receipt.trim());
    }
    for ev in &part.evidence {
        let t = ev.trim();
        if !t.is_empty() && !items.contains(&t) {
            items.push(t);
        }
    }
    if items.is_empty() {
        return Err((
            "evidence-unresolved".to_owned(),
            format!("gate `{}` cites no receipt or evidence hash (RC-04)", g.id),
        ));
    }

    for item in items {
        if !evidence_item_resolves(item, opts) {
            return Err((
                "evidence-unresolved".to_owned(),
                format!("gate `{}` evidence `{item}` does not resolve (RC-04)", g.id),
            ));
        }
        // Inspect on-disk JSON receipt if present (dirty-tree RC-15 + receipt-class verification).
        if let Some(path) = resolve_evidence_file_path(item, opts)
            && let Ok(bytes) = fs::read(&path)
        {
            // Verify BLAKE3 digest when addressed as `blake3:<64-hex>` under `receipts/gates/`.
            if let Some(hex) = item.strip_prefix("blake3:")
                && Blake3::from_hex(hex).is_ok()
            {
                let actual = hash_blob(&bytes).to_hex();
                if actual != hex {
                    return Err((
                        "evidence-unresolved".to_owned(),
                        format!(
                            "gate `{}` receipt `{item}` digest mismatch (actual `blake3:{actual}`)",
                            g.id
                        ),
                    ));
                }
            }
            if let Ok(doc) = json::admit(&bytes, &Limits::default()) {
                let root = doc.value();
                if matches!(root.get("dirty").map(|s| &s.value), Some(Json::Bool(true)))
                    || matches!(
                        root.get("dirty_tree").map(|s| &s.value),
                        Some(Json::Bool(true))
                    )
                {
                    return Err((
                        "receipt-dirty-tree".to_owned(),
                        format!(
                            "gate `{}` receipt `{item}` came from a dirty tree (RC-15)",
                            g.id
                        ),
                    ));
                }
                if let Some(rc) = root
                    .get("receipt_class")
                    .or_else(|| root.get("claim"))
                    .and_then(|s| s.value.as_str())
                    && let Some(expected_claim) = g.claim
                {
                    let rc_t = rc.trim();
                    if !rc_t.is_empty() && rc_t != expected_claim.as_str() {
                        return Err((
                            "wrong-receipt-class".to_owned(),
                            format!(
                                "gate `{}` expects claim `{}` but receipt `{item}` carries class `{rc_t}`",
                                g.id,
                                expected_claim.as_str()
                            ),
                        ));
                    }
                }
            }
        }
    }
    Ok(())
}

fn evidence_item_resolves(item: &str, opts: &ExitQueryOptions<'_>) -> bool {
    let trimmed = item.trim();
    if trimmed.is_empty() {
        return false;
    }
    if let Some(ref live) = opts.live_evidence
        && (live.contains(trimmed)
            || trimmed
                .strip_prefix("blake3:")
                .is_some_and(|h| live.contains(h)))
    {
        return true;
    }
    resolve_evidence_file_path(trimmed, opts).is_some()
}

fn resolve_evidence_file_path(item: &str, opts: &ExitQueryOptions<'_>) -> Option<PathBuf> {
    let root = opts.root?;
    let trimmed = item.trim();
    if let Some(hex) = trimmed.strip_prefix("blake3:")
        && Blake3::from_hex(hex).is_ok()
    {
        for dir in ["receipts/gates", "receipts/pilots", "receipts"] {
            let p = root.join(dir).join(format!("{hex}.json"));
            if p.is_file() {
                return Some(p);
            }
        }
    }
    let direct = root.join(trimmed);
    if direct.is_file() {
        return Some(direct);
    }
    None
}

fn adr_resolves(adr: &str, opts: &ExitQueryOptions<'_>) -> bool {
    let trimmed = adr.trim();
    if trimmed.is_empty() {
        return false;
    }
    if let Some(ref live) = opts.live_adrs
        && live.contains(trimmed)
    {
        return true;
    }
    if let Some(root) = opts.root {
        return adr_exists(root, trimmed);
    }
    // Pure in-memory mode with no root and no explicit `live_adrs`: accept well-formed `docs/adr/…` or `ADR-…`.
    trimmed.starts_with("docs/adr/") || trimmed.starts_with("ADR-")
}

/// Find a fired kill decision + valid ADR backing a `killed` gate part (row 3).
fn find_fired_kill_for_gate(
    g: &GateRow,
    part_opt: Option<&Part>,
    exit_ms: &str,
    register: &Register,
    readers_by_gate: &BTreeMap<&str, Vec<&GateRow>>,
    opts: &ExitQueryOptions<'_>,
) -> Result<String, (String, String)> {
    let mut candidates: Vec<&GateRow> = Vec::new();
    if let Some(kg_id) = part_opt.and_then(|p| p.kill_gate.as_deref())
        && let Some(kg) = register.get(kg_id)
    {
        candidates.push(kg);
    }
    if let Some(readers) = readers_by_gate.get(g.id.as_str()) {
        for r in readers {
            if !candidates.iter().any(|c| c.id == r.id) {
                candidates.push(r);
            }
        }
    }

    for kg in candidates {
        let in_force = decisions_in_force_at(kg, register, exit_ms);
        for d in in_force.values() {
            if d.outcome == KillOutcome::Fired {
                if !adr_resolves(&d.adr, opts) {
                    return Err((
                        "fallback-without-adr".to_owned(),
                        format!(
                            "killed gate `{}` names fired kill `{}` whose ADR `{}` does not resolve",
                            g.id, kg.id, d.adr
                        ),
                    ));
                }
                if d.receipts.is_empty()
                    || d.receipts.iter().any(|r| !evidence_item_resolves(r, opts))
                {
                    return Err((
                        "evidence-unresolved".to_owned(),
                        format!(
                            "kill decision `{}` for gate `{}` at `{exit_ms}` cites no resolving measurement receipt (RC-13)",
                            kg.id, g.id
                        ),
                    ));
                }
                let fb = d
                    .fallback_form
                    .clone()
                    .or_else(|| part_opt.and_then(|p| p.fallback.clone()))
                    .unwrap_or_else(|| {
                        let eff = effective_fallback_text(kg, d);
                        if eff.trim().is_empty() {
                            kg.id.clone()
                        } else {
                            eff
                        }
                    });
                return Ok(fb);
            }
        }
    }

    Err((
        "killed-without-decision".to_owned(),
        format!(
            "gate `{}` is marked `killed` at `{exit_ms}` without a fired kill decision and ADR",
            g.id
        ),
    ))
}

/// Classify a `fail` status on a convergence gate against kill gates reading it (rows 4, 5, 6).
fn classify_fail_against_kill_readers(
    g: &GateRow,
    exit_ms: &str,
    register: &Register,
    readers_by_gate: &BTreeMap<&str, Vec<&GateRow>>,
    _opts: &ExitQueryOptions<'_>,
) -> (String, String, String) {
    let Some(readers) = readers_by_gate.get(g.id.as_str()) else {
        // Row 6: `fail` on a convergence gate that no kill gate reads.
        return (
            "fail".to_owned(),
            "gate-failed".to_owned(),
            format!("gate `{}` failed at `{exit_ms}`", g.id),
        );
    };

    let mut any_not_fired = false;
    let mut reader_names = Vec::new();
    for kg in readers {
        reader_names.push(kg.id.as_str());
        let in_force = decisions_in_force_at(kg, register, exit_ms);
        if in_force
            .values()
            .any(|d| d.outcome == KillOutcome::NotFired)
        {
            any_not_fired = true;
        }
    }

    if any_not_fired {
        // Row 5: measurement lies in the gap between gate threshold and kill trigger ->
        // printed `partial`, blocks (rule 6: neither pass nor fallback adopted).
        (
            "partial".to_owned(),
            "gap-fail-partial".to_owned(),
            format!(
                "gate `{}` failed at `{exit_ms}` while kill gate(s) [{}] recorded `not-fired` (partial: repair or move part by ADR)",
                g.id,
                reader_names.join(", ")
            ),
        )
    } else {
        // Row 4: convergence gate read by kill gate(s), decision not yet recorded.
        (
            "fail".to_owned(),
            "kill-decision-missing".to_owned(),
            format!(
                "gate `{}` failed at `{exit_ms}` and is read by [{}]: record the kill decision",
                g.id,
                reader_names.join(", ")
            ),
        )
    }
}

fn find_milestone_move_amendment<'a>(
    register: &'a Register,
    gate_id: &str,
    from_ms: &str,
    opts: &ExitQueryOptions<'_>,
) -> Option<&'a crate::register::kill::Amendment> {
    let from_ord = parse_milestone_ord(from_ms)?;
    register.amendments.iter().find(|a| {
        if a.gate != gate_id
            || a.field != AmendmentField::Decided
            || a.old.trim() != from_ms
            || !parse_milestone_ord(a.new.trim()).is_some_and(|to_ord| to_ord > from_ord)
        {
            return false;
        }
        if adr_resolves(&a.id, opts) || adr_resolves(&a.reason, opts) {
            return true;
        }
        // Check any explicit `docs/adr/...` or `ADR-...` reference token inside `a.reason`.
        a.reason
            .split(|c: char| c.is_ascii_whitespace() || matches!(c, '(' | ')' | ',' | ';' | '`'))
            .map(|tok| tok.trim_end_matches('.'))
            .filter(|tok| tok.starts_with("docs/adr/") || tok.starts_with("ADR-"))
            .any(|tok| adr_resolves(tok, opts))
    })
}

fn classify_kill_due_category(
    g: &GateRow,
    exit_ms: &str,
    effective_decided: &str,
    introduced_ids: &BTreeSet<&str>,
) -> KillDueCategory {
    let gid = g.id.as_str();
    if introduced_ids.contains(gid) {
        return KillDueCategory::IntroducedRow;
    }
    if NEXAR_KILL_IDS.contains(&gid) {
        return KillDueCategory::PostPlanNexar;
    }
    if gid.starts_with("KILL-TENFOLD-") {
        return KillDueCategory::RereadEntry;
    }
    if LATE_KILL_IDS.contains(&gid) {
        if exit_ms == effective_decided
            || (g.kill.scope_kind == Some(ScopeKind::Clause)
                && g.kill.reread.iter().any(|r| r == exit_ms))
        {
            return KillDueCategory::LateSubsection;
        }
        return KillDueCategory::RereadEntry;
    }
    if exit_ms == effective_decided || (gid == "KILL-MCP" && exit_ms == "M1") {
        return KillDueCategory::CompiledPlan;
    }
    KillDueCategory::RereadEntry
}

fn earliest_milestone_ord(g: &GateRow) -> Option<u32> {
    let from_field = g.milestone.as_deref().and_then(parse_milestone_ord);
    let from_parts = g
        .parts
        .iter()
        .filter_map(|p| parse_milestone_ord(&p.milestone))
        .min();
    match (from_field, from_parts) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }
}

fn kind_sort_key(kind: Kind) -> u8 {
    match kind {
        Kind::Admission => 0,
        Kind::Convergence => 1,
        Kind::Program => 2,
        Kind::Kill => 3,
    }
}

fn brief_threshold(threshold: Option<&str>) -> String {
    brief_text(threshold.unwrap_or(""), 120)
}

fn brief_text(s: &str, max_chars: usize) -> String {
    let collapsed: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = collapsed.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

fn compute_shared_close_reasons(
    reasons: Option<&BTreeMap<String, String>>,
) -> Vec<(String, Vec<String>)> {
    let Some(map) = reasons else {
        return Vec::new();
    };
    let mut by_reason: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (bead, reason) in map {
        let norm = reason.trim();
        if !norm.is_empty() {
            by_reason
                .entry(norm.to_owned())
                .or_default()
                .push(bead.clone());
        }
    }
    let mut shared = Vec::new();
    for (reason, mut beads) in by_reason {
        if beads.len() > 1 {
            beads.sort();
            shared.push((reason, beads));
        }
    }
    shared
}

fn check_demonstration_receipts(
    demonstrations: &[String],
    ms_row: Option<&MilestoneRow>,
    opts: &ExitQueryOptions<'_>,
) -> bool {
    if demonstrations.is_empty() {
        return false;
    }
    if let Some(row) = ms_row
        && !row.exit_record.trim().is_empty()
        && let Some(root) = opts.root
        && root.join(row.exit_record.trim()).is_file()
    {
        return true;
    }
    demonstrations
        .iter()
        .all(|d| evidence_item_resolves(d, opts))
}

fn detect_git_head(root: &Path) -> Option<String> {
    let out = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(root)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let sha = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (!sha.is_empty()).then_some(sha)
}

fn git_is_ancestor(root: &Path, ancestor: &str, descendant: &str) -> bool {
    Command::new("git")
        .args(["merge-base", "--is-ancestor", ancestor, descendant])
        .current_dir(root)
        .status()
        .is_ok_and(|s| s.success())
}

/// All nine recurring gate identifiers (four compiled + five late).
#[must_use]
pub fn all_recurring_gate_ids() -> Vec<&'static str> {
    let mut out = Vec::with_capacity(COMPILED_RECURRING_GATES.len() + LATE_RECURRING_GATES.len());
    out.extend_from_slice(COMPILED_RECURRING_GATES);
    out.extend_from_slice(LATE_RECURRING_GATES);
    out
}
