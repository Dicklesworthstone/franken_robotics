#![deny(unsafe_code)]

//! Fresh-context milestone exit protocol runner, attached-checks engine (`scripts/exit/checks.toml`,
//! schema `frob.exitchecks/1`), exit record schema (`frob.exitrecord/1`), receipt-set member
//! verification, shared close-reason detection, and step-12 milestone timestamp derivation
//! (`N40-05`, `N40-09`, `N40-KA` R-14, `N40-CX` RC-03/RC-15/RC-16/RC-17/RC-18/RC-19/RC-62,
//! `GATE-GAUNT-01`, `GATE-GAUNT-10`, `GATE-GROUND-01`).
//!
//! Determinism class D0; zero `unsafe`; library functions print nothing (rule L-7); never writes
//! `registries/gates.toml`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::io::{BufRead, BufReader, Cursor, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use frob_core::id::hash_blob;
use frob_core::registry::ev_matrix::{EV_MATRIX_REL, load as load_ev_matrix};
use frob_core::registry::toml::{self, Table, Value as TomlValue};

use crate::doctrine::d6::moonshot_cap_status;
use crate::e2e::json::{JsonValue, obj};
use crate::exit::close_audit::normalize_close_reason;
use crate::exit::firewall::{
    FirewallEvalOptions, STACK_LOCK_PATH, evaluate_workspace_firewall, parse_campaign_runs_json,
};
use crate::exit::open::{self, DueReading, Milestone};
use crate::exit::risks;
use crate::gates_v0::GATES_PATH;
use crate::register::is_session_implementer;
use crate::register::milestones::{
    MILESTONES_PATH, MilestoneEvent, MilestoneId, MilestoneRegistry,
};
use crate::verbs::{
    RegistryDoc, load_registry as load_verbs_registry, parse_json_strict, to_canonical_json,
};

/// Repository-relative path of the verb registry used by step-3 MCP reachability checks (`N40-05` AC3).
pub const VERBS_REGISTRY_PATH: &str = "registries/verbs.toml";

/// Closed reason slug emitted when a demonstration passes through the CLI while an MCP-exposed
/// registry verb it invokes is unreachable through `frob-mcp` (`N40-05` AC3).
pub const REASON_DEMO_MCP_UNREACHABLE: &str = "demo-mcp-unreachable";

/// Schema identifier of `scripts/exit/checks.toml` (`N40-05` §5a).
pub const EXIT_CHECKS_SCHEMA: &str = "frob.exitchecks/1";

/// Schema identifier of the generated milestone exit record (`N40-05` AC12).
pub const EXIT_RECORD_SCHEMA: &str = "frob.exitrecord/1";

/// One of the five formal requirements of a milestone exit (`N40-05` §1, `N40-KA` R-14 / `KA-863`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExitRequirement {
    pub id: &'static str,
    pub summary: &'static str,
}

/// The five milestone exit requirements (`N40-05` §1), rendered into every exit record.
pub const EXIT_REQUIREMENTS: [ExitRequirement; 5] = [
    ExitRequirement {
        id: "gates-recorded",
        summary: "Every gate of the milestone has a recorded value (or ADR-backed kill fallback)",
    },
    ExitRequirement {
        id: "demos-cli-and-mcp",
        summary: "Every demonstration runs cleanly through `frob --json` and through `frob-mcp` where exposed",
    },
    ExitRequirement {
        id: "gate-gaunt-01",
        summary: "Every passing gate has a registered negative control that it catches (`GATE-GAUNT-01`)",
    },
    ExitRequirement {
        id: "reality-line",
        summary: "Every report prints its `reality:` line (`GATE-GROUND-01`, `no-claim` without dataset)",
    },
    ExitRequirement {
        id: "risks-and-open-read",
        summary: "The risk register has been read and due open questions are answered or defaulted",
    },
];

/// One of the twelve numbered steps of the milestone exit procedure (`N40-05` §3, `KA-863`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExitProcedureStep {
    pub step: u8,
    pub phase: &'static str,
    pub summary: &'static str,
}

/// The twelve numbered steps of the exit procedure (steps 1..=6 runner, steps 7..=12 reviewer),
/// rendered into every exit record.
pub const EXIT_PROCEDURE_STEPS: [ExitProcedureStep; 12] = [
    ExitProcedureStep {
        step: 1,
        phase: "runner",
        summary: "Start fresh-context session and refuse implementer self-certification",
    },
    ExitProcedureStep {
        step: 2,
        phase: "runner",
        summary: "Clone exit candidate commit into an empty directory and build on pinned toolchain",
    },
    ExitProcedureStep {
        step: 3,
        phase: "runner",
        summary: "Run every milestone demonstration through `frob --json` and `frob-mcp` where exposed",
    },
    ExitProcedureStep {
        step: 4,
        phase: "runner",
        summary: "Re-run recurring gates at the candidate commit and execute the full control sweep",
    },
    ExitProcedureStep {
        step: 5,
        phase: "runner",
        summary: "Regenerate gate report and README status table and run `firewall(Mn)`",
    },
    ExitProcedureStep {
        step: 6,
        phase: "runner",
        summary: "List kill decisions, shared close reasons, uncaught controls, and non-passing parts",
    },
    ExitProcedureStep {
        step: 7,
        phase: "reviewer",
        summary: "Read every due part receipt (or receipt-set members) and record one of the six dispositions",
    },
    ExitProcedureStep {
        step: 8,
        phase: "reviewer",
        summary: "Check due kill gates against registered triggers, amendments, and fallback ADRs",
    },
    ExitProcedureStep {
        step: 9,
        phase: "reviewer",
        summary: "Read the risk register and record outcomes for every fired signal (`risk-review`)",
    },
    ExitProcedureStep {
        step: 10,
        phase: "reviewer",
        summary: "Check due open questions and record answers or fail-closed default ADRs (`owner-calendar`)",
    },
    ExitProcedureStep {
        step: 11,
        phase: "reviewer",
        summary: "Verify at most four active Moonshot `[M]` items (`moonshot-cap`)",
    },
    ExitProcedureStep {
        step: 12,
        phase: "reviewer",
        summary: "Demonstrate exit line, apply stop-or-re-plan rule, record `started`/`exited`, write `EXIT.md`",
    },
];

/// Closed six-element enumeration of disposition kinds backing [`Disposition::parse`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DispositionKind {
    AcceptedPass,
    AcceptedKill,
    RecordedFailBlocks,
    NoClaim,
    NotRun,
    Rejected,
}

impl DispositionKind {
    /// All six disposition kinds in canonical protocol order (`N40-05` §3 step 7, `KA-863`).
    pub const ALL: [Self; 6] = [
        Self::AcceptedPass,
        Self::AcceptedKill,
        Self::RecordedFailBlocks,
        Self::NoClaim,
        Self::NotRun,
        Self::Rejected,
    ];

    #[must_use]
    pub const fn tag(self) -> &'static str {
        match self {
            Self::AcceptedPass => "accepted-pass",
            Self::AcceptedKill => "accepted-kill",
            Self::RecordedFailBlocks => "recorded-fail: blocks",
            Self::NoClaim => "no-claim",
            Self::NotRun => "not-run",
            Self::Rejected => "rejected",
        }
    }

    #[must_use]
    pub const fn sample_wire(self) -> &'static str {
        match self {
            Self::AcceptedPass => "accepted-pass",
            Self::AcceptedKill => "accepted-kill: worker-process",
            Self::RecordedFailBlocks => "recorded-fail: blocks",
            Self::NoClaim => "no-claim",
            Self::NotRun => "not-run: no-gpu variant",
            Self::Rejected => "rejected: receipt-set-member",
        }
    }
}

/// Exact known-answer counts derived directly from the live exit-protocol definitions (`KA-863`).
pub const EXIT_REQUIREMENTS_COUNT: usize = EXIT_REQUIREMENTS.len();
pub const EXIT_PROCEDURE_STEPS_COUNT: usize = EXIT_PROCEDURE_STEPS.len();
pub const EXIT_DISPOSITIONS_COUNT: usize = DispositionKind::ALL.len();

/// The four attached check identifiers required at every milestone exit (`N40-05` §5a).
pub const REQUIRED_ATTACHED_CHECKS: &[&str] =
    &["firewall", "risk-review", "owner-calendar", "moonshot-cap"];

/// Closed reason slug emitted when an attached check fails to run, exits non-zero,
/// or emits malformed/missing-`blocks` JSON (`N40-CX` RC-62).
pub const REASON_ATTACHED_CHECK_NOT_RUN: &str = "attached-check-not-run";

/// Closed reason slug emitted when a required attached check has no record in `checks.toml`.
pub const REASON_REQUIRED_CHECK_MISSING: &str = "required-check-missing";

/// Closed six-value disposition vocabulary for every non-pilot due gate part (`N40-05` §3 step 7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Disposition {
    AcceptedPass,
    AcceptedKill { fallback: String },
    RecordedFailBlocks,
    NoClaim,
    NotRun { variant_and_reason: String },
    Rejected { reason: String },
}

impl Disposition {
    /// All six disposition kinds, consulted directly by [`Disposition::parse`].
    pub const ALL: [DispositionKind; 6] = DispositionKind::ALL;

    #[must_use]
    pub const fn kind(&self) -> DispositionKind {
        match self {
            Self::AcceptedPass => DispositionKind::AcceptedPass,
            Self::AcceptedKill { .. } => DispositionKind::AcceptedKill,
            Self::RecordedFailBlocks => DispositionKind::RecordedFailBlocks,
            Self::NoClaim => DispositionKind::NoClaim,
            Self::NotRun { .. } => DispositionKind::NotRun,
            Self::Rejected { .. } => DispositionKind::Rejected,
        }
    }

    /// Parse strictly against [`Disposition::ALL`]; rejects `"ok"` and any malformed or empty
    /// parameter payload.
    pub fn parse(raw: &str) -> Result<Self, String> {
        let s = raw.trim();
        for &kind in &Self::ALL {
            match kind {
                DispositionKind::AcceptedPass if s == kind.tag() => {
                    return Ok(Self::AcceptedPass);
                }
                DispositionKind::RecordedFailBlocks if s == kind.tag() => {
                    return Ok(Self::RecordedFailBlocks);
                }
                DispositionKind::NoClaim if s == kind.tag() => {
                    return Ok(Self::NoClaim);
                }
                DispositionKind::AcceptedKill => {
                    if let Some(rest) = s.strip_prefix("accepted-kill:") {
                        let fb = rest.trim();
                        if fb.is_empty() {
                            return Err(
                                "`accepted-kill:` requires a non-empty fallback name".into()
                            );
                        }
                        return Ok(Self::AcceptedKill {
                            fallback: fb.to_owned(),
                        });
                    }
                }
                DispositionKind::NotRun => {
                    if let Some(rest) = s.strip_prefix("not-run:") {
                        let detail = rest.trim();
                        if detail.is_empty() {
                            return Err("`not-run:` requires a non-empty variant and reason".into());
                        }
                        return Ok(Self::NotRun {
                            variant_and_reason: detail.to_owned(),
                        });
                    }
                }
                DispositionKind::Rejected => {
                    if let Some(rest) = s.strip_prefix("rejected:") {
                        let reason = rest.trim();
                        if reason.is_empty() {
                            return Err("`rejected:` requires a non-empty reason".into());
                        }
                        return Ok(Self::Rejected {
                            reason: reason.to_owned(),
                        });
                    }
                }
                _ => {}
            }
        }
        Err(format!(
            "invalid disposition `{s}` (allowed: accepted-pass, accepted-kill: <fallback>, recorded-fail: blocks, no-claim, not-run: <variant and reason>, rejected: <reason>)"
        ))
    }

    #[must_use]
    pub fn as_wire_string(&self) -> String {
        match self {
            Self::AcceptedPass => "accepted-pass".into(),
            Self::AcceptedKill { fallback } => format!("accepted-kill: {fallback}"),
            Self::RecordedFailBlocks => "recorded-fail: blocks".into(),
            Self::NoClaim => "no-claim".into(),
            Self::NotRun { variant_and_reason } => format!("not-run: {variant_and_reason}"),
            Self::Rejected { reason } => format!("rejected: {reason}"),
        }
    }

    #[must_use]
    pub const fn blocks_exit(&self) -> bool {
        matches!(self, Self::RecordedFailBlocks | Self::Rejected { .. })
    }
}

/// Validate the live exit-protocol definition tables (`EXIT_REQUIREMENTS`,
/// `EXIT_PROCEDURE_STEPS`, `Disposition::ALL`) against `KA-863`'s structural invariants:
/// 5 distinct requirements, 12 consecutive steps (`1..=6` runner, `7..=12` reviewer), and
/// 6 distinct disposition kinds each round-tripping through [`Disposition::parse`] while `"ok"`
/// is rejected. Dropping any entry from any slice fails immediately.
pub fn verify_exit_protocol_tables(
    requirements: &[ExitRequirement],
    steps: &[ExitProcedureStep],
    dispositions: &[DispositionKind],
) -> Result<String, String> {
    if requirements.len() != 5 {
        return Err(format!(
            "exit protocol requirements count mismatch: observed {}, expected 5",
            requirements.len()
        ));
    }
    let mut req_ids = BTreeSet::new();
    for req in requirements {
        if req.id.trim().is_empty() || req.summary.trim().is_empty() {
            return Err("exit requirement entry has empty id or summary".into());
        }
        if !req_ids.insert(req.id) {
            return Err(format!("duplicate exit requirement id `{}`", req.id));
        }
    }

    if steps.len() != 12 {
        return Err(format!(
            "exit protocol procedure steps count mismatch: observed {}, expected 12",
            steps.len()
        ));
    }
    for (idx, st) in steps.iter().enumerate() {
        let expected_step = (idx + 1) as u8;
        if st.step != expected_step {
            return Err(format!(
                "exit procedure step index {idx}: observed step {}, expected {expected_step}",
                st.step
            ));
        }
        let expected_phase = if expected_step <= 6 {
            "runner"
        } else {
            "reviewer"
        };
        if st.phase != expected_phase || st.summary.trim().is_empty() {
            return Err(format!(
                "exit procedure step {}: expected phase `{expected_phase}` and non-empty summary",
                st.step
            ));
        }
    }

    if dispositions.len() != 6 {
        return Err(format!(
            "exit protocol dispositions count mismatch: observed {}, expected 6",
            dispositions.len()
        ));
    }
    let mut seen_disp = BTreeSet::new();
    for &kind in dispositions {
        if !seen_disp.insert(kind) {
            return Err(format!("duplicate disposition kind `{}`", kind.tag()));
        }
        let parsed = Disposition::parse(kind.sample_wire()).map_err(|e| {
            format!(
                "disposition kind `{}` failed Disposition::parse: {e}",
                kind.tag()
            )
        })?;
        if parsed.kind() != kind {
            return Err(format!(
                "disposition kind `{}` parsed as `{}`",
                kind.tag(),
                parsed.kind().tag()
            ));
        }
    }
    if Disposition::parse("ok").is_ok() {
        return Err("Disposition::parse unexpectedly accepted invalid token `ok`".into());
    }

    Ok(format!(
        "{} requirements, {} steps, {} dispositions",
        requirements.len(),
        steps.len(),
        dispositions.len()
    ))
}

impl fmt::Display for Disposition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.as_wire_string())
    }
}

// ---------------------------------------------------------------------------
// Attached checks table (`scripts/exit/checks.toml`, schema `frob.exitchecks/1`)
// ---------------------------------------------------------------------------

/// One `[[check]]` row in `scripts/exit/checks.toml` (`N40-05` §5a).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachedCheckEntry {
    pub id: String,
    pub owner: String,
    pub step: u8,
    pub command: String,
    pub since: Milestone,
    pub after: Option<String>,
}

/// Validated, topologically ordered attached-checks table (`scripts/exit/checks.toml`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChecksTable {
    pub schema: String,
    pub checks: Vec<AttachedCheckEntry>,
}

impl ChecksTable {
    /// Load and strictly validate `scripts/exit/checks.toml` from disk.
    pub fn load(path: &Path) -> Result<Self, String> {
        let bytes = fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
        Self::parse_bytes(&bytes)
    }

    /// Parse and strictly validate `frob.exitchecks/1` TOML bytes.
    ///
    /// Enforces:
    /// - Unique non-empty `id`
    /// - `step` in `1..=12`
    /// - `since` in `M0..=M8`
    /// - `after` (when non-empty) names an existing check in the **same** step and introduces no cycle
    pub fn parse_bytes(bytes: &[u8]) -> Result<Self, String> {
        let doc = toml::parse(bytes).map_err(|e| format!("checks.toml parse error: {e}"))?;
        let schema = req_str(&doc, "schema", "checks.toml")?;
        if schema != EXIT_CHECKS_SCHEMA {
            return Err(format!(
                "unexpected checks.toml schema `{schema}`; expected `{EXIT_CHECKS_SCHEMA}`"
            ));
        }

        let mut raw_checks = Vec::new();
        let mut seen_ids = BTreeSet::new();
        if let Some(arr) = doc.get("check").and_then(TomlValue::as_array) {
            for (i, item) in arr.iter().enumerate() {
                let ctx = format!("check[{i}]");
                let tbl = item
                    .value
                    .as_table()
                    .ok_or_else(|| format!("{ctx} must be a table"))?;
                let id = req_str(tbl, "id", &ctx)?;
                if id.trim().is_empty() {
                    return Err(format!("{ctx}: `id` cannot be empty"));
                }
                if !seen_ids.insert(id.clone()) {
                    return Err(format!("duplicate attached check id `{id}`"));
                }
                let owner = req_str(tbl, "owner", &ctx)?;
                let step_i = req_int(tbl, "step", &ctx)?;
                if !(1..=12).contains(&step_i) {
                    return Err(format!(
                        "check `{id}`: `step` must be in 1..=12, got {step_i}"
                    ));
                }
                let command = req_str(tbl, "command", &ctx)?;
                if command.trim().is_empty() {
                    return Err(format!("check `{id}`: `command` cannot be empty"));
                }
                let since_raw = req_str(tbl, "since", &ctx)?;
                let since = parse_milestone(&since_raw)?;
                let after = tbl
                    .get("after")
                    .and_then(TomlValue::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                raw_checks.push(AttachedCheckEntry {
                    id,
                    owner,
                    step: step_i as u8,
                    command,
                    since,
                    after,
                });
            }
        }

        let ordered = validate_and_order_checks(raw_checks)?;
        Ok(Self {
            schema,
            checks: ordered,
        })
    }

    /// Return all checks active at milestone `exit` (`since <= exit`), in canonical stable order:
    /// step ascending, topological `after` order within step, then `id` ascending.
    #[must_use]
    pub fn checks_for_exit(&self, exit: Milestone) -> Vec<&AttachedCheckEntry> {
        self.checks.iter().filter(|c| c.since <= exit).collect()
    }
}

fn validate_and_order_checks(
    raw: Vec<AttachedCheckEntry>,
) -> Result<Vec<AttachedCheckEntry>, String> {
    let by_id: BTreeMap<String, AttachedCheckEntry> =
        raw.into_iter().map(|c| (c.id.clone(), c)).collect();

    // Validate every `after` reference exists and belongs to the same step.
    for c in by_id.values() {
        if let Some(ref dep) = c.after {
            if dep == &c.id {
                return Err(format!("check `{}` cannot list itself in `after`", c.id));
            }
            let Some(target) = by_id.get(dep) else {
                return Err(format!(
                    "check `{}` references unknown `after = \"{dep}\"`",
                    c.id
                ));
            };
            if target.step != c.step {
                return Err(format!(
                    "check `{}` (step {}) cannot reference `after = \"{dep}\"` in different step {}",
                    c.id, c.step, target.step
                ));
            }
        }
    }

    // Group by step and run deterministic Kahn topological sort (breaking ties by `id` ascending).
    let mut by_step: BTreeMap<u8, Vec<&AttachedCheckEntry>> = BTreeMap::new();
    for c in by_id.values() {
        by_step.entry(c.step).or_default().push(c);
    }

    let mut ordered = Vec::with_capacity(by_id.len());
    for (step, entries) in by_step {
        let mut indegree: BTreeMap<&str, usize> = BTreeMap::new();
        let mut dependents: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for e in &entries {
            indegree.insert(e.id.as_str(), usize::from(e.after.is_some()));
            if let Some(ref dep) = e.after {
                dependents
                    .entry(dep.as_str())
                    .or_default()
                    .push(e.id.as_str());
            }
        }

        let mut ready: BTreeSet<&str> = indegree
            .iter()
            .filter(|&(_, deg)| *deg == 0)
            .map(|(&id, _)| id)
            .collect();
        let mut step_out = Vec::with_capacity(entries.len());

        while let Some(&next_id) = ready.first() {
            ready.remove(next_id);
            step_out.push(by_id[next_id].clone());
            if let Some(children) = dependents.get(next_id) {
                for &ch in children {
                    if let Some(d) = indegree.get_mut(ch) {
                        *d = d.saturating_sub(1);
                        if *d == 0 {
                            ready.insert(ch);
                        }
                    }
                }
            }
        }

        if step_out.len() != entries.len() {
            return Err(format!(
                "attached checks table has an `after` dependency cycle in step {step}"
            ));
        }
        ordered.extend(step_out);
    }

    Ok(ordered)
}

// ---------------------------------------------------------------------------
// Attached check invocation contract (`{check, milestone, section, blocks, warnings}`)
// ---------------------------------------------------------------------------

/// One blocking finding returned by an attached exit check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckBlock {
    pub id: String,
    pub reason: String,
}

/// One non-blocking warning returned by an attached exit check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckWarning {
    pub id: String,
    pub text: String,
}

/// Parsed JSON output of a conforming attached check (`N40-05` §5a).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachedCheckPayload {
    pub check: String,
    pub milestone: String,
    pub section: String,
    pub blocks: Vec<CheckBlock>,
    pub warnings: Vec<CheckWarning>,
}

impl AttachedCheckPayload {
    /// Serialize as canonical D0 attached-check JSON `{blocks, check, milestone, section, warnings}`.
    pub fn to_canonical_json(&self) -> Result<String, String> {
        let val = obj(vec![
            ("check", JsonValue::String(self.check.clone())),
            ("milestone", JsonValue::String(self.milestone.clone())),
            ("section", JsonValue::String(self.section.clone())),
            (
                "blocks",
                JsonValue::Array(
                    self.blocks
                        .iter()
                        .map(|b| {
                            obj(vec![
                                ("id", JsonValue::String(b.id.clone())),
                                ("reason", JsonValue::String(b.reason.clone())),
                            ])
                        })
                        .collect(),
                ),
            ),
            (
                "warnings",
                JsonValue::Array(
                    self.warnings
                        .iter()
                        .map(|w| {
                            obj(vec![
                                ("id", JsonValue::String(w.id.clone())),
                                ("text", JsonValue::String(w.text.clone())),
                            ])
                        })
                        .collect(),
                ),
            ),
        ]);
        to_canonical_json(&val).map_err(|e| e.to_string())
    }

    /// Strictly parse attached-check stdout JSON; requires object with `blocks` array.
    pub fn parse_json(raw: &str, expected_check: &str) -> Result<Self, String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err("attached check produced empty stdout".into());
        }
        let val = parse_json_strict(trimmed.as_bytes())?;
        let Some(blocks_arr) = val.get("blocks").and_then(JsonValue::as_array) else {
            return Err("attached check JSON missing required `blocks` array".into());
        };
        let check = val
            .get("check")
            .and_then(JsonValue::as_str)
            .unwrap_or(expected_check)
            .to_owned();
        let milestone = val
            .get("milestone")
            .and_then(JsonValue::as_str)
            .unwrap_or("")
            .to_owned();
        let section = val
            .get("section")
            .and_then(JsonValue::as_str)
            .unwrap_or("")
            .to_owned();

        let mut blocks = Vec::with_capacity(blocks_arr.len());
        for (i, item) in blocks_arr.iter().enumerate() {
            let id = item
                .get("id")
                .and_then(JsonValue::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| format!("{check}-block-{i}"));
            let reason = item
                .get("reason")
                .or_else(|| item.get("detail"))
                .and_then(JsonValue::as_str)
                .map(str::to_owned)
                .or_else(|| item.as_str().map(str::to_owned))
                .ok_or_else(|| format!("blocks[{i}] missing string `reason`"))?;
            blocks.push(CheckBlock { id, reason });
        }

        let mut warnings = Vec::new();
        if let Some(warns_arr) = val.get("warnings").and_then(JsonValue::as_array) {
            for (i, item) in warns_arr.iter().enumerate() {
                let id = item
                    .get("id")
                    .and_then(JsonValue::as_str)
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("{check}-warn-{i}"));
                let text = item
                    .get("text")
                    .or_else(|| item.get("detail"))
                    .or_else(|| item.get("message"))
                    .and_then(JsonValue::as_str)
                    .map(str::to_owned)
                    .or_else(|| item.as_str().map(str::to_owned))
                    .unwrap_or_default();
                warnings.push(CheckWarning { id, text });
            }
        }

        Ok(Self {
            check,
            milestone,
            section,
            blocks,
            warnings,
        })
    }
}

/// Execution result of one attached check (`Ran` vs fail-closed `NotRun`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttachedCheckStatus {
    Ran(AttachedCheckPayload),
    NotRun { reason: String, detail: String },
}

/// Recorded execution summary for one attached check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachedCheckRun {
    pub id: String,
    pub owner: String,
    pub step: u8,
    pub status: AttachedCheckStatus,
}

impl AttachedCheckRun {
    /// Collect every blocking item propagated into the exit record (`(check_id, owner, id, reason)`).
    #[must_use]
    pub fn propagated_blocks(&self) -> Vec<ExitBlock> {
        match &self.status {
            AttachedCheckStatus::Ran(p) => p
                .blocks
                .iter()
                .map(|b| ExitBlock {
                    check_id: self.id.clone(),
                    owner: self.owner.clone(),
                    item_id: b.id.clone(),
                    reason: b.reason.clone(),
                })
                .collect(),
            AttachedCheckStatus::NotRun { reason, detail } => vec![ExitBlock {
                check_id: self.id.clone(),
                owner: self.owner.clone(),
                item_id: self.id.clone(),
                reason: format!("{reason}: {detail}"),
            }],
        }
    }
}

/// One blocking item propagated into the milestone exit verdict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExitBlock {
    pub check_id: String,
    pub owner: String,
    pub item_id: String,
    pub reason: String,
}

/// Execute a single attached check record `<command> <Mn> --root <dir> --json`.
///
/// Fail-closed contract (`N40-05` §5a, `N40-CX` RC-62): any absent command, non-zero exit,
/// empty output, or invalid/missing-`blocks` JSON returns `NotRun` (`attached-check-not-run`),
/// never a pass.
#[must_use]
pub fn execute_attached_check(
    root: &Path,
    milestone: Milestone,
    entry: &AttachedCheckEntry,
) -> AttachedCheckRun {
    let tokens: Vec<&str> = entry.command.split_whitespace().collect();
    let Some((first, rest)) = tokens.split_first() else {
        return AttachedCheckRun {
            id: entry.id.clone(),
            owner: entry.owner.clone(),
            step: entry.step,
            status: AttachedCheckStatus::NotRun {
                reason: REASON_ATTACHED_CHECK_NOT_RUN.into(),
                detail: "empty command".into(),
            },
        };
    };

    let resolved_prog: PathBuf = if first.contains('/') {
        let p = PathBuf::from(first);
        if p.is_absolute() { p } else { root.join(p) }
    } else {
        PathBuf::from(first)
    };

    if first.contains('/') && !resolved_prog.is_file() {
        return AttachedCheckRun {
            id: entry.id.clone(),
            owner: entry.owner.clone(),
            step: entry.step,
            status: AttachedCheckStatus::NotRun {
                reason: REASON_ATTACHED_CHECK_NOT_RUN.into(),
                detail: format!("command path `{}` does not exist", resolved_prog.display()),
            },
        };
    }

    let mut cmd = Command::new(&resolved_prog);
    cmd.current_dir(root);
    for tok in rest {
        cmd.arg(tok);
    }
    cmd.arg(milestone.as_str())
        .arg("--root")
        .arg(root)
        .arg("--json");

    let output = match cmd.output() {
        Ok(o) => o,
        Err(e) => {
            return AttachedCheckRun {
                id: entry.id.clone(),
                owner: entry.owner.clone(),
                step: entry.step,
                status: AttachedCheckStatus::NotRun {
                    reason: REASON_ATTACHED_CHECK_NOT_RUN.into(),
                    detail: format!("failed to spawn `{}`: {e}", entry.command),
                },
            };
        }
    };

    if !output.status.success() {
        let code = output
            .status
            .code()
            .map_or_else(|| "signal".into(), |c| c.to_string());
        let stderr_snip = String::from_utf8_lossy(&output.stderr);
        let detail = if stderr_snip.trim().is_empty() {
            format!("command `{}` exited {code} with no stderr", entry.command)
        } else {
            format!(
                "command `{}` exited {code}: {}",
                entry.command,
                stderr_snip.trim()
            )
        };
        return AttachedCheckRun {
            id: entry.id.clone(),
            owner: entry.owner.clone(),
            step: entry.step,
            status: AttachedCheckStatus::NotRun {
                reason: REASON_ATTACHED_CHECK_NOT_RUN.into(),
                detail,
            },
        };
    }

    let stdout = match String::from_utf8(output.stdout) {
        Ok(s) => s,
        Err(_) => {
            return AttachedCheckRun {
                id: entry.id.clone(),
                owner: entry.owner.clone(),
                step: entry.step,
                status: AttachedCheckStatus::NotRun {
                    reason: REASON_ATTACHED_CHECK_NOT_RUN.into(),
                    detail: "command stdout was not valid UTF-8".into(),
                },
            };
        }
    };

    match AttachedCheckPayload::parse_json(&stdout, &entry.id) {
        Ok(payload) => AttachedCheckRun {
            id: entry.id.clone(),
            owner: entry.owner.clone(),
            step: entry.step,
            status: AttachedCheckStatus::Ran(payload),
        },
        Err(err) => AttachedCheckRun {
            id: entry.id.clone(),
            owner: entry.owner.clone(),
            step: entry.step,
            status: AttachedCheckStatus::NotRun {
                reason: REASON_ATTACHED_CHECK_NOT_RUN.into(),
                detail: err,
            },
        },
    }
}

/// Run all attached checks due at `milestone` from `table` in stable order, and synthesize
/// fail-closed `NotRun` entries for any of the four required checks (`firewall`, `risk-review`,
/// `owner-calendar`, `moonshot-cap`) absent from the table.
#[must_use]
pub fn run_all_attached_checks(
    root: &Path,
    milestone: Milestone,
    table: &ChecksTable,
) -> Vec<AttachedCheckRun> {
    let active = table.checks_for_exit(milestone);
    let mut present_ids = BTreeSet::new();
    let mut runs = Vec::with_capacity(active.len() + REQUIRED_ATTACHED_CHECKS.len());

    for entry in active {
        present_ids.insert(entry.id.as_str());
        runs.push(execute_attached_check(root, milestone, entry));
    }

    for &req_id in REQUIRED_ATTACHED_CHECKS {
        if !present_ids.contains(req_id) {
            let (owner, step) = match req_id {
                "firewall" => ("N40-07", 5),
                "risk-review" => ("N41-01", 9),
                "owner-calendar" => ("N40-35", 10),
                "moonshot-cap" => ("N10a-02", 11),
                _ => ("N40-05", 5),
            };
            runs.push(AttachedCheckRun {
                id: req_id.to_owned(),
                owner: owner.to_owned(),
                step,
                status: AttachedCheckStatus::NotRun {
                    reason: REASON_REQUIRED_CHECK_MISSING.into(),
                    detail: format!(
                        "required attached check `{req_id}` has no active record in checks.toml for {}",
                        milestone.as_str()
                    ),
                },
            });
        }
    }

    runs
}

// ---------------------------------------------------------------------------
// Direct in-process evaluators for built-in attached checks (delegating to owners)
// ---------------------------------------------------------------------------

/// Step 11 (`moonshot-cap`, owner `N10a-02`): delegates directly to `doctrine::d6::moonshot_cap`.
pub fn eval_moonshot_cap_check(root: &Path, milestone: Milestone) -> AttachedCheckPayload {
    let ev_path = root.join(EV_MATRIX_REL);
    let ev = match load_ev_matrix(&ev_path) {
        Ok(m) => m,
        Err(e) => {
            return AttachedCheckPayload {
                check: "moonshot-cap".into(),
                milestone: milestone.as_str().into(),
                section: format!("Failed to load `{EV_MATRIX_REL}`: {e}"),
                blocks: vec![CheckBlock {
                    id: "moonshot-cap".into(),
                    reason: format!("failed to load `{EV_MATRIX_REL}`: {e}"),
                }],
                warnings: Vec::new(),
            };
        }
    };
    match moonshot_cap_status(&ev.moonshot_queue) {
        Ok(status) => AttachedCheckPayload {
            check: "moonshot-cap".into(),
            milestone: milestone.as_str().into(),
            section: format!(
                "Active Moonshot `[M]` items: {}/{} ({}).",
                status.active.len(),
                status.cap,
                if status.active.is_empty() {
                    "none".to_owned()
                } else {
                    status.active.join(", ")
                }
            ),
            blocks: Vec::new(),
            warnings: Vec::new(),
        },
        Err(exceeded) => AttachedCheckPayload {
            check: "moonshot-cap".into(),
            milestone: milestone.as_str().into(),
            section: format!(
                "Moonshot cap exceeded: {}/{} active items: {}.",
                exceeded.active.len(),
                exceeded.cap,
                exceeded.active.join(", ")
            ),
            blocks: vec![CheckBlock {
                id: "moonshot-cap".into(),
                reason: format!("{exceeded} [{}]", exceeded.active.join(", ")),
            }],
            warnings: Vec::new(),
        },
    }
}

/// Step 9 (`risks-complete`, owner `N41-01`): runs `risks::check_complete` and `risks::check_cross`.
pub fn eval_risks_complete_check(root: &Path, milestone: Milestone) -> AttachedCheckPayload {
    let opts = risks::LoadOptions {
        verify_gates: false,
        verify_beads: false,
        verify_controls: false,
        current_milestone: None,
        previous: None,
    };
    let reg = match risks::load_register_with_options(root, &opts) {
        Ok(r) => r,
        Err(e) => {
            return AttachedCheckPayload {
                check: "risks-complete".into(),
                milestone: milestone.as_str().into(),
                section: format!("Risk register failed validation: {e}"),
                blocks: vec![CheckBlock {
                    id: "risks-complete".into(),
                    reason: e.to_string(),
                }],
                warnings: Vec::new(),
            };
        }
    };
    let mut blocks = Vec::new();
    let mut lines = Vec::new();
    match risks::check_complete(&reg, risks::RISKS_PATH) {
        Ok(rep) => lines.push(format!(
            "Risk series complete: {} rows (open {}, retired {}, max RISK-{:02}).",
            rep.row_count, rep.open_count, rep.retired_count, rep.max_number
        )),
        Err(e) => {
            lines.push(format!("Completeness check failed: {e}"));
            blocks.push(CheckBlock {
                id: e.row.clone().unwrap_or_else(|| "risks-complete".into()),
                reason: e.to_string(),
            });
        }
    }
    match risks::check_cross(root, &reg, risks::RISKS_PATH) {
        Ok(cross) => lines.push(format!(
            "Cross-register check clean: {} rows, {} open refs verified.",
            cross.rows_checked, cross.open_refs_checked
        )),
        Err(e) => {
            lines.push(format!("Cross-register check failed: {e}"));
            blocks.push(CheckBlock {
                id: e.row.clone().unwrap_or_else(|| "risks-cross".into()),
                reason: e.to_string(),
            });
        }
    }
    AttachedCheckPayload {
        check: "risks-complete".into(),
        milestone: milestone.as_str().into(),
        section: lines.join("\n"),
        blocks,
        warnings: Vec::new(),
    }
}

/// Step 10 (`open-complete`, owner `N41-03`): runs `open::check_complete`.
pub fn eval_open_complete_check(root: &Path, milestone: Milestone) -> AttachedCheckPayload {
    let opts = open::LoadOptions {
        verify_records: false,
        verify_decision_beads: false,
        verify_lock: false,
        current_milestone: None,
        previous: None,
    };
    let reg = match open::load_register_with_options(root, &opts) {
        Ok(r) => r,
        Err(e) => {
            return AttachedCheckPayload {
                check: "open-complete".into(),
                milestone: milestone.as_str().into(),
                section: format!("Open-question register failed validation: {e}"),
                blocks: vec![CheckBlock {
                    id: "open-complete".into(),
                    reason: e.to_string(),
                }],
                warnings: Vec::new(),
            };
        }
    };
    match open::check_complete(&reg) {
        Ok(rep) => AttachedCheckPayload {
            check: "open-complete".into(),
            milestone: milestone.as_str().into(),
            section: format!(
                "Open-question register complete: {} total rows ({} subsystem/program + {} adopted).",
                rep.total, rep.subsystem_table_count, rep.adopted_count
            ),
            blocks: Vec::new(),
            warnings: Vec::new(),
        },
        Err(e) => AttachedCheckPayload {
            check: "open-complete".into(),
            milestone: milestone.as_str().into(),
            section: format!("Open-question completeness failed: {e}"),
            blocks: vec![CheckBlock {
                id: "open-complete".into(),
                reason: e.to_string(),
            }],
            warnings: Vec::new(),
        },
    }
}

/// Step 10 (`owner-calendar`, owner `N40-35` over `N41-03::due(Mn)`): reports every due open
/// question and blocks on any `Silent` question with neither an answer nor a default ADR.
pub fn eval_owner_calendar_check(root: &Path, milestone: Milestone) -> AttachedCheckPayload {
    let opts = open::LoadOptions {
        verify_records: false,
        verify_decision_beads: false,
        verify_lock: false,
        current_milestone: None,
        previous: None,
    };
    let reg = match open::load_register_with_options(root, &opts) {
        Ok(r) => r,
        Err(e) => {
            return AttachedCheckPayload {
                check: "owner-calendar".into(),
                milestone: milestone.as_str().into(),
                section: format!("Failed to load open-question register: {e}"),
                blocks: vec![CheckBlock {
                    id: "owner-calendar".into(),
                    reason: e.to_string(),
                }],
                warnings: Vec::new(),
            };
        }
    };
    let report = match open::due(root, &reg, milestone) {
        Ok(r) => r,
        Err(e) => {
            return AttachedCheckPayload {
                check: "owner-calendar".into(),
                milestone: milestone.as_str().into(),
                section: format!("Failed evaluating due open questions: {e}"),
                blocks: vec![CheckBlock {
                    id: "owner-calendar".into(),
                    reason: e.to_string(),
                }],
                warnings: Vec::new(),
            };
        }
    };

    let mut blocks = Vec::new();
    let mut lines = vec![format!(
        "Due open questions at {}: {} total ({} answered, {} defaulted, {} silent).",
        milestone.as_str(),
        report.entries.len(),
        report.answered_count,
        report.defaulted_count,
        report.silent_count
    )];
    for entry in &report.entries {
        match entry.reading {
            DueReading::Answered => {
                lines.push(format!(
                    "- `{}` (owner {}): answered ({})",
                    entry.id,
                    entry.owner,
                    entry.adr.as_deref().unwrap_or("recorded")
                ));
            }
            DueReading::Defaulted => {
                lines.push(format!(
                    "- `{}` (owner {}): defaulted ({}; removed capability: {})",
                    entry.id,
                    entry.owner,
                    entry.adr.as_deref().unwrap_or("default-adr"),
                    entry.removed_capability.as_deref().unwrap_or("none-stated")
                ));
            }
            DueReading::Silent => {
                lines.push(format!(
                    "- `{}` (owner {}, deadline {}): SILENT — blocks exit",
                    entry.id, entry.owner, entry.deadline
                ));
                blocks.push(CheckBlock {
                    id: entry.id.clone(),
                    reason: format!(
                        "due open question `{}` (deadline {}) has neither an answer nor a default ADR",
                        entry.id, entry.deadline
                    ),
                });
            }
        }
    }

    AttachedCheckPayload {
        check: "owner-calendar".into(),
        milestone: milestone.as_str().into(),
        section: lines.join("\n"),
        blocks,
        warnings: Vec::new(),
    }
}

/// Allowed external foundation packages by milestone for the dependency firewall (`N40-07`).
///
/// At M1 (the CPU-only first wedge), GPU foundations such as `cudarc` and `candle-metal-kernels`
/// are outside the firewall (`foundation-outside-firewall`).
#[must_use]
pub fn firewall_forbidden_packages_for_milestone(milestone: Milestone) -> &'static [&'static str] {
    match milestone {
        Milestone::M0 | Milestone::M1 => &["cudarc", "cuda-runtime", "metal", "objc2-metal"],
        _ => &[],
    }
}

/// Evaluate `firewall(Mn)` over a map `crate_name -> linked_dependencies` (`N40-07`, step 5).
///
/// Emits blocking `foundation-outside-firewall` findings whenever a crate links a package
/// outside `milestone`'s allowed foundation set (e.g. `cudarc` linked by an M1 crate).
#[must_use]
pub fn eval_firewall_over_graph(
    milestone: Milestone,
    crate_deps: &BTreeMap<String, Vec<String>>,
) -> AttachedCheckPayload {
    let forbidden = firewall_forbidden_packages_for_milestone(milestone);
    let mut blocks = Vec::new();
    let mut lines = vec![format!(
        "### Foundations (`firewall({})`)",
        milestone.as_str()
    )];

    for (crate_name, deps) in crate_deps {
        for dep in deps {
            if forbidden.contains(&dep.as_str()) {
                blocks.push(CheckBlock {
                    id: format!("{crate_name}:{dep}"),
                    reason: format!(
                        "foundation-outside-firewall: crate `{crate_name}` links `{dep}` which is outside {}'s foundation set",
                        milestone.as_str()
                    ),
                });
                lines.push(format!(
                    "- BLOCK `foundation-outside-firewall`: `{crate_name}` -> `{dep}`"
                ));
            }
        }
    }
    if blocks.is_empty() {
        lines.push(format!(
            "- Clean: {} workspace crate(s) inspected; zero out-of-firewall foundations linked.",
            crate_deps.len()
        ));
    }

    AttachedCheckPayload {
        check: "firewall".into(),
        milestone: milestone.as_str().into(),
        section: lines.join("\n"),
        blocks,
        warnings: Vec::new(),
    }
}

fn milestone_to_id(m: Milestone) -> MilestoneId {
    match m {
        Milestone::M0 => MilestoneId::M0,
        Milestone::M1 => MilestoneId::M1,
        Milestone::M2 => MilestoneId::M2,
        Milestone::M3 => MilestoneId::M3,
        Milestone::M4 => MilestoneId::M4,
        Milestone::M5 => MilestoneId::M5,
        Milestone::M6 => MilestoneId::M6,
        Milestone::M7 => MilestoneId::M7,
        Milestone::M8 => MilestoneId::M8,
    }
}

/// Evaluate `firewall(Mn)` over `root`: when `franken-stack.lock`, `registries/milestones.toml`,
/// and `registries/gates.toml` are present, runs the full six-step `N40-07` dependency firewall
/// (`exit::firewall::evaluate_workspace_firewall`); otherwise falls back to scanning workspace
/// `crates/*/Cargo.toml` manifests via [`eval_firewall_over_graph`].
#[must_use]
pub fn eval_firewall_workspace(root: &Path, milestone: Milestone) -> AttachedCheckPayload {
    if root.join(STACK_LOCK_PATH).is_file()
        && root.join(MILESTONES_PATH).is_file()
        && root.join(GATES_PATH).is_file()
    {
        let opts = FirewallEvalOptions::default();
        return match evaluate_workspace_firewall(
            root,
            milestone_to_id(milestone),
            None,
            None,
            &opts,
            false,
        ) {
            Ok(report) => report.to_attached_check_payload(),
            Err(err) => AttachedCheckPayload {
                check: "firewall".into(),
                milestone: milestone.as_str().into(),
                section: format!("Dependency firewall evaluation failed: {err}"),
                blocks: vec![CheckBlock {
                    id: "firewall".into(),
                    reason: err,
                }],
                warnings: Vec::new(),
            },
        };
    }

    let mut graph: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let crates_dir = root.join("crates");
    if let Ok(rd) = fs::read_dir(&crates_dir) {
        let mut dirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        dirs.sort();
        for dir in dirs {
            let mpath = dir.join("Cargo.toml");
            let Ok(text) = fs::read_to_string(&mpath) else {
                continue;
            };
            let crate_name = dir
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("unknown")
                .to_owned();
            let mut deps = Vec::new();
            let mut in_deps = false;
            for raw in text.lines() {
                let line = raw.split('#').next().unwrap_or("").trim();
                if line.starts_with('[') {
                    in_deps =
                        line == "[dependencies]" || line == "[target.'cfg(unix)'.dependencies]";
                    continue;
                }
                if in_deps && let Some((lhs, _)) = line.split_once('=') {
                    let pkg = lhs.trim();
                    if !pkg.is_empty() {
                        deps.push(pkg.to_owned());
                    }
                }
            }
            graph.insert(crate_name, deps);
        }
    }
    eval_firewall_over_graph(milestone, &graph)
}

// ---------------------------------------------------------------------------
// Core N40-05 Procedure Checks (Steps 1, 6, 7, 12) & Exit Record Validation
// ---------------------------------------------------------------------------

/// Step 1 (`RC-03`, `INV-GAUNT-05`): refuse a fresh-context review session if its identity
/// appears among due-row implementers or milestone bead authors.
pub fn check_reviewer_not_implementer(
    reviewer_session: &str,
    implementer_sessions: &[String],
) -> Result<(), String> {
    let trimmed = reviewer_session.trim();
    if trimmed.is_empty() {
        return Err("reviewer session identity must be non-empty (N40-05 step 1)".into());
    }
    let csv = implementer_sessions.join(",");
    if is_session_implementer(trimmed, &csv) {
        return Err(format!(
            "self-certified: reviewer session `{trimmed}` appears as an implementer of this milestone (RC-03)"
        ));
    }
    Ok(())
}

/// Step 6 (`RC-16`): detect beads whose normalized close reason is byte-equal across >= 2 beads.
#[must_use]
pub fn detect_shared_close_reasons(
    bead_reasons: &[(String, String)],
) -> Vec<(String, Vec<String>)> {
    let mut grouped: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (bead_id, raw_reason) in bead_reasons {
        let norm = normalize_close_reason(raw_reason);
        if norm.is_empty() {
            continue;
        }
        grouped.entry(norm).or_default().push(bead_id.clone());
    }
    grouped
        .into_iter()
        .filter_map(|(reason, mut ids)| {
            ids.sort();
            ids.dedup();
            if ids.len() >= 2 {
                Some((reason, ids))
            } else {
                None
            }
        })
        .collect()
}

/// Outcome of reading a gate part's receipt or multi-tier receipt set (`frob.gauntlet.receipt-set/1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReceiptCheckOutcome {
    /// Receipt (and every member of a receipt set) exists, hashes to its filename, and matches gate/part.
    Verified { member_count: usize },
    /// Missing, corrupted, or mismatched member -> disposition becomes `rejected: receipt-set-member`.
    RejectedMember {
        member: String,
        detail: String,
        disposition: Disposition,
    },
}

/// Step 7 (`N38b-19`, Round-4 Note #4): verify a part's receipt or multi-tier receipt set under
/// `receipts_dir` (`receipts/gates/`).
///
/// If the receipt JSON has `"schema": "frob.gauntlet.receipt-set/1"`, reads EVERY member in
/// `members[]`, verifying: (1) file `<hash>.json` exists under `receipts_dir`, (2) BLAKE3 of raw
/// bytes equals `<hash>`, and (3) member's `gate` and `part` (when present) match `expected_gate`
/// and `expected_part`. Any violation returns `RejectedMember` with `rejected: receipt-set-member`.
#[must_use]
pub fn verify_receipt_or_set(
    receipts_dir: &Path,
    receipt_hash: &str,
    expected_gate: &str,
    expected_part: &str,
) -> ReceiptCheckOutcome {
    let root_path = receipts_dir.join(format!("{receipt_hash}.json"));
    let Ok(raw) = fs::read(&root_path) else {
        return ReceiptCheckOutcome::RejectedMember {
            member: receipt_hash.to_owned(),
            detail: format!(
                "receipt `{}` absent from {}",
                receipt_hash,
                receipts_dir.display()
            ),
            disposition: Disposition::Rejected {
                reason: format!("receipt-set-member ({receipt_hash})"),
            },
        };
    };
    let actual_hash = hash_blob(&raw).to_hex();
    if actual_hash != receipt_hash {
        return ReceiptCheckOutcome::RejectedMember {
            member: receipt_hash.to_owned(),
            detail: format!("receipt `{receipt_hash}` hash mismatch: computed `{actual_hash}`"),
            disposition: Disposition::Rejected {
                reason: format!("receipt-set-member ({receipt_hash})"),
            },
        };
    }
    let Ok(doc) = parse_json_strict(&raw) else {
        return ReceiptCheckOutcome::RejectedMember {
            member: receipt_hash.to_owned(),
            detail: format!("receipt `{receipt_hash}` is not valid strict JSON"),
            disposition: Disposition::Rejected {
                reason: format!("receipt-set-member ({receipt_hash})"),
            },
        };
    };

    if doc.get("schema").and_then(JsonValue::as_str) != Some("frob.gauntlet.receipt-set/1") {
        if let Some(g) = doc.get("gate").and_then(JsonValue::as_str)
            && g != expected_gate
        {
            return ReceiptCheckOutcome::RejectedMember {
                member: receipt_hash.to_owned(),
                detail: format!("receipt gate `{g}` != expected `{expected_gate}`"),
                disposition: Disposition::Rejected {
                    reason: format!("receipt-set-member ({receipt_hash})"),
                },
            };
        }
        return ReceiptCheckOutcome::Verified { member_count: 1 };
    }

    let Some(members) = doc.get("members").and_then(JsonValue::as_array) else {
        return ReceiptCheckOutcome::RejectedMember {
            member: receipt_hash.to_owned(),
            detail: "receipt-set missing `members` array".into(),
            disposition: Disposition::Rejected {
                reason: format!("receipt-set-member ({receipt_hash})"),
            },
        };
    };
    if members.is_empty() {
        return ReceiptCheckOutcome::RejectedMember {
            member: receipt_hash.to_owned(),
            detail: "receipt-set has empty `members` array".into(),
            disposition: Disposition::Rejected {
                reason: format!("receipt-set-member ({receipt_hash})"),
            },
        };
    }

    for (idx, item) in members.iter().enumerate() {
        let Some(mhash) = item
            .as_str()
            .or_else(|| item.get("receipt").and_then(JsonValue::as_str))
            .or_else(|| item.get("hash").and_then(JsonValue::as_str))
        else {
            let label = format!("members[{idx}]");
            return ReceiptCheckOutcome::RejectedMember {
                member: label.clone(),
                detail: "receipt-set member entry missing hash string".into(),
                disposition: Disposition::Rejected {
                    reason: format!("receipt-set-member ({label})"),
                },
            };
        };
        let mpath = receipts_dir.join(format!("{mhash}.json"));
        let Ok(mraw) = fs::read(&mpath) else {
            return ReceiptCheckOutcome::RejectedMember {
                member: mhash.to_owned(),
                detail: format!(
                    "receipt-set member `{mhash}` absent from {}",
                    receipts_dir.display()
                ),
                disposition: Disposition::Rejected {
                    reason: format!("receipt-set-member ({mhash})"),
                },
            };
        };
        let mactual = hash_blob(&mraw).to_hex();
        if mactual != mhash {
            return ReceiptCheckOutcome::RejectedMember {
                member: mhash.to_owned(),
                detail: format!("receipt-set member `{mhash}` hashed to `{mactual}`"),
                disposition: Disposition::Rejected {
                    reason: format!("receipt-set-member ({mhash})"),
                },
            };
        }
        let Ok(mdoc) = parse_json_strict(&mraw) else {
            return ReceiptCheckOutcome::RejectedMember {
                member: mhash.to_owned(),
                detail: format!("receipt-set member `{mhash}` is invalid JSON"),
                disposition: Disposition::Rejected {
                    reason: format!("receipt-set-member ({mhash})"),
                },
            };
        };
        if let Some(mg) = mdoc.get("gate").and_then(JsonValue::as_str)
            && mg != expected_gate
        {
            return ReceiptCheckOutcome::RejectedMember {
                member: mhash.to_owned(),
                detail: format!("member `{mhash}` names gate `{mg}` instead of `{expected_gate}`"),
                disposition: Disposition::Rejected {
                    reason: format!("receipt-set-member ({mhash})"),
                },
            };
        }
        if let Some(mp) = mdoc.get("part").and_then(JsonValue::as_str)
            && mp != expected_part
        {
            return ReceiptCheckOutcome::RejectedMember {
                member: mhash.to_owned(),
                detail: format!("member `{mhash}` names part `{mp}` instead of `{expected_part}`"),
                disposition: Disposition::Rejected {
                    reason: format!("receipt-set-member ({mhash})"),
                },
            };
        }
    }

    ReceiptCheckOutcome::Verified {
        member_count: members.len(),
    }
}

/// One due part entry inside an exit record (`frob.exitrecord/1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DuePartDisposition {
    pub gate_id: String,
    pub part_milestone: String,
    pub is_pilot_part: bool,
    pub pilot_verdict: Option<String>,
    pub receipt: String,
    pub disposition: Option<Disposition>,
}

/// Structured milestone exit record (`frob.exitrecord/1`, `N40-05` §4 & AC12).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExitRecord {
    pub schema: String,
    pub milestone: Milestone,
    pub commit: String,
    pub reviewer_session: String,
    pub implementer_sessions: Vec<String>,
    pub reality_line: String,
    pub gate_report_digest: String,
    pub due_parts: Vec<DuePartDisposition>,
    pub attached_checks: Vec<AttachedCheckRun>,
    pub shared_close_reasons: Vec<(String, Vec<String>)>,
    pub stop_rule_text: String,
    pub stop_rule_reading: String,
    pub beads_opened: Vec<String>,
}

impl ExitRecord {
    /// Validate all `N40-05` exit-record invariants and compute blocking findings.
    pub fn validate(&self) -> Result<(), Vec<String>> {
        let mut errors = Vec::new();
        if self.schema != EXIT_RECORD_SCHEMA {
            errors.push(format!(
                "invalid exit record schema `{}`; expected `{EXIT_RECORD_SCHEMA}`",
                self.schema
            ));
        }
        if let Err(e) =
            check_reviewer_not_implementer(&self.reviewer_session, &self.implementer_sessions)
        {
            errors.push(e);
        }
        if self.reality_line.trim().is_empty() {
            errors.push("missing `reality:` line (GATE-GROUND-01 / RC-18)".into());
        }
        if self.stop_rule_reading.trim().is_empty() {
            errors.push("empty `stop_rule_reading` field (N40-05 step 12)".into());
        }

        for part in &self.due_parts {
            if part.is_pilot_part {
                // Pilot parts carry no six-value disposition; they carry their pilot's verdict/receipt.
                if part.disposition.is_some() {
                    errors.push(format!(
                        "pilot part `{}` ({}) must not carry a gate disposition",
                        part.gate_id, part.part_milestone
                    ));
                }
                if part
                    .pilot_verdict
                    .as_deref()
                    .map(str::trim)
                    .unwrap_or("")
                    .is_empty()
                {
                    errors.push(format!(
                        "pilot part `{}` ({}) missing pilot verdict",
                        part.gate_id, part.part_milestone
                    ));
                }
            } else if part.disposition.is_none() {
                errors.push(format!(
                    "due part `{}` ({}) missing disposition",
                    part.gate_id, part.part_milestone
                ));
            }
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }

    /// Collect all blocking items across dispositions, shared close reasons, attached checks,
    /// and structural record errors.
    #[must_use]
    pub fn blocking_items(&self) -> Vec<ExitBlock> {
        let mut blocks = Vec::new();
        if let Err(errs) = self.validate() {
            for (i, e) in errs.into_iter().enumerate() {
                blocks.push(ExitBlock {
                    check_id: "exit-record".into(),
                    owner: "N40-05".into(),
                    item_id: format!("record-{i}"),
                    reason: e,
                });
            }
        }
        for part in &self.due_parts {
            if let Some(ref disp) = part.disposition
                && disp.blocks_exit()
            {
                blocks.push(ExitBlock {
                    check_id: "gate-disposition".into(),
                    owner: "N40-05".into(),
                    item_id: format!("{}@{}", part.gate_id, part.part_milestone),
                    reason: disp.as_wire_string(),
                });
            }
        }
        for (reason, ids) in &self.shared_close_reasons {
            blocks.push(ExitBlock {
                check_id: "close-reasons".into(),
                owner: "N40-05".into(),
                item_id: ids.join(","),
                reason: format!("shared close reason across {}: `{reason}`", ids.join(", ")),
            });
        }
        for run in &self.attached_checks {
            blocks.extend(run.propagated_blocks());
        }
        blocks
    }

    /// Verdict string per `N40-05` §4 (`"exited"` or `"not exited: <blocking list>"`).
    #[must_use]
    pub fn verdict(&self) -> String {
        let blocks = self.blocking_items();
        if blocks.is_empty() {
            "exited".into()
        } else {
            let summary: Vec<String> = blocks
                .iter()
                .map(|b| format!("{}[{}]/{}: {}", b.check_id, b.owner, b.item_id, b.reason))
                .collect();
            format!("not exited: {}", summary.join("; "))
        }
    }

    /// Render the canonical `frob.exitrecord/1` JSON document.
    pub fn to_canonical_json(&self) -> Result<String, String> {
        let blocks = self.blocking_items();
        let checks_run: Vec<JsonValue> = self
            .attached_checks
            .iter()
            .map(|c| JsonValue::String(c.id.clone()))
            .collect();
        let warnings: Vec<JsonValue> = self
            .attached_checks
            .iter()
            .flat_map(|c| match &c.status {
                AttachedCheckStatus::Ran(p) => p
                    .warnings
                    .iter()
                    .map(|w| {
                        obj(vec![
                            ("check", JsonValue::String(c.id.clone())),
                            ("id", JsonValue::String(w.id.clone())),
                            ("text", JsonValue::String(w.text.clone())),
                        ])
                    })
                    .collect::<Vec<_>>(),
                AttachedCheckStatus::NotRun { .. } => Vec::new(),
            })
            .collect();

        let val = obj(vec![
            ("schema", JsonValue::String(self.schema.clone())),
            (
                "milestone",
                JsonValue::String(self.milestone.as_str().into()),
            ),
            ("commit", JsonValue::String(self.commit.clone())),
            (
                "reviewer_session",
                JsonValue::String(self.reviewer_session.clone()),
            ),
            ("reality", JsonValue::String(self.reality_line.clone())),
            (
                "gate_report_digest",
                JsonValue::String(self.gate_report_digest.clone()),
            ),
            ("checks_run", JsonValue::Array(checks_run)),
            (
                "blocks",
                JsonValue::Array(
                    blocks
                        .iter()
                        .map(|b| {
                            obj(vec![
                                ("check", JsonValue::String(b.check_id.clone())),
                                ("owner", JsonValue::String(b.owner.clone())),
                                ("id", JsonValue::String(b.item_id.clone())),
                                ("reason", JsonValue::String(b.reason.clone())),
                            ])
                        })
                        .collect(),
                ),
            ),
            ("warnings", JsonValue::Array(warnings)),
            (
                "protocol",
                obj(vec![
                    (
                        "requirements",
                        JsonValue::Array(
                            EXIT_REQUIREMENTS
                                .iter()
                                .map(|r| JsonValue::String(r.id.into()))
                                .collect(),
                        ),
                    ),
                    (
                        "steps",
                        JsonValue::Array(
                            EXIT_PROCEDURE_STEPS
                                .iter()
                                .map(|s| JsonValue::String(format!("{}:{}", s.step, s.phase)))
                                .collect(),
                        ),
                    ),
                    (
                        "dispositions",
                        JsonValue::Array(
                            Disposition::ALL
                                .iter()
                                .map(|d| JsonValue::String(d.tag().into()))
                                .collect(),
                        ),
                    ),
                ]),
            ),
            (
                "stop_rule_reading",
                JsonValue::String(self.stop_rule_reading.clone()),
            ),
            ("verdict", JsonValue::String(self.verdict())),
        ]);
        to_canonical_json(&val).map_err(|e| e.to_string())
    }

    /// Render the Markdown `EXIT.md` skeleton carrying every attached check's section,
    /// warnings, stop rule, and verdict (`N40-05` §4).
    #[must_use]
    pub fn render_markdown(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!(
            "# Milestone {} Exit Record (`docs/delivery/exits/{}/EXIT.md`)\n\n",
            self.milestone.as_str(),
            self.milestone.as_str()
        ));
        out.push_str("## 1. Session and commit provenance\n\n");
        out.push_str(&format!("- Milestone: `{}`\n", self.milestone.as_str()));
        out.push_str(&format!("- Candidate commit: `{}`\n", self.commit));
        out.push_str(&format!(
            "- Fresh-context reviewer session: `{}`\n",
            self.reviewer_session
        ));
        out.push_str(&format!(
            "- Gate report digest: `{}`\n",
            self.gate_report_digest
        ));
        out.push_str(&format!("- Reality line: `{}`\n\n", self.reality_line));

        out.push_str("## 2. Attached checks run\n\n");
        let ids: Vec<&str> = self.attached_checks.iter().map(|c| c.id.as_str()).collect();
        out.push_str(&format!("- Checks run: {}\n\n", ids.join(", ")));
        for run in &self.attached_checks {
            out.push_str(&format!(
                "### `{}` (owner `{}`, step {})\n\n",
                run.id, run.owner, run.step
            ));
            match &run.status {
                AttachedCheckStatus::Ran(p) => {
                    if !p.section.is_empty() {
                        out.push_str(&p.section);
                        out.push_str("\n\n");
                    }
                    if !p.blocks.is_empty() {
                        out.push_str("**Blocks:**\n");
                        for b in &p.blocks {
                            out.push_str(&format!("- `{}`: {}\n", b.id, b.reason));
                        }
                        out.push('\n');
                    }
                }
                AttachedCheckStatus::NotRun { reason, detail } => {
                    out.push_str(&format!("**NOT RUN (`{reason}`):** {detail}\n\n"));
                }
            }
        }

        out.push_str("## 3. Warnings (non-blocking)\n\n");
        let mut any_warn = false;
        for run in &self.attached_checks {
            if let AttachedCheckStatus::Ran(p) = &run.status {
                for w in &p.warnings {
                    any_warn = true;
                    out.push_str(&format!("- `{}` / `{}`: {}\n", run.id, w.id, w.text));
                }
            }
        }
        if !any_warn {
            out.push_str("- none\n");
        }
        out.push('\n');

        out.push_str("## 4. Stop-or-re-plan rule reading\n\n");
        out.push_str(&format!("- Stop rule: {}\n", self.stop_rule_text));
        out.push_str(&format!("- Reading: {}\n\n", self.stop_rule_reading));

        out.push_str("## 5. Protocol checklist\n\n");
        out.push_str(&format!(
            "### Requirements ({})\n\n",
            EXIT_REQUIREMENTS.len()
        ));
        for req in &EXIT_REQUIREMENTS {
            out.push_str(&format!("- `{}`: {}\n", req.id, req.summary));
        }
        out.push_str(&format!(
            "\n### Procedure steps ({})\n\n",
            EXIT_PROCEDURE_STEPS.len()
        ));
        for st in &EXIT_PROCEDURE_STEPS {
            out.push_str(&format!("{}. [{}] {}\n", st.step, st.phase, st.summary));
        }
        out.push_str(&format!(
            "\n### Closed dispositions ({})\n\n",
            Disposition::ALL.len()
        ));
        let disp_tags: Vec<&str> = Disposition::ALL.iter().map(|d| d.tag()).collect();
        out.push_str(&format!("- {}\n\n", disp_tags.join(", ")));

        out.push_str("## 6. Verdict\n\n");
        out.push_str(&format!("- Verdict: `{}`\n", self.verdict()));
        out
    }
}

/// Step 3 (`N40-05` AC3): one recorded demonstration command execution across CLI and MCP.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DemoCommandRun {
    pub demo_id: String,
    pub command: String,
    pub cli_passed: bool,
    pub mcp_reachable: bool,
    pub mcp_error: Option<String>,
}

/// Step 3 (`N40-05` AC3): one blocking finding when a demonstration fails CLI execution or
/// passes through the CLI while its registry-exposed MCP tool is unreachable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DemoReachabilityFinding {
    pub demo_id: String,
    pub command: String,
    pub verb: String,
    pub mcp_tool: String,
    pub reason: String,
}

/// Extract the longest matching verb name registered in `registry` from a demonstration command
/// line (e.g. `"frob sim run g1 --json"` -> `Some("sim.run")`, `"frob doctor --json"` ->
/// `Some("doctor")`). Returns `None` for commands that do not invoke a registered verb.
#[must_use]
pub fn extract_verb_from_demo_command(command: &str, registry: &RegistryDoc) -> Option<String> {
    let mut iter = command.split_whitespace();
    let first = iter.next()?;
    let is_frob_bin = first == "frob" || first.ends_with("/frob");
    if !is_frob_bin {
        return None;
    }
    let mut positional = Vec::new();
    for tok in iter {
        if tok.starts_with('-') {
            break;
        }
        positional.push(tok);
        if positional.len() == 3 {
            break;
        }
    }
    for len in (1..=positional.len()).rev() {
        let candidate = positional[..len].join(".");
        if registry.find(&candidate).is_some() {
            return Some(candidate);
        }
    }
    None
}

/// Step 3 (`N40-05` AC3): verify that every demonstration command passes through the CLI and,
/// whenever `registries/verbs.toml` exposes the invoked verb to agents on MCP, is also
/// reachable through `frob-mcp`.
#[must_use]
pub fn check_demo_cli_and_mcp_reachability(
    registry: &RegistryDoc,
    runs: &[DemoCommandRun],
) -> Vec<DemoReachabilityFinding> {
    let mut findings = Vec::new();
    for run in runs {
        let resolved = extract_verb_from_demo_command(&run.command, registry);
        let (verb, mcp_tool) = match resolved.as_deref().and_then(|v| registry.find(v)) {
            Some(row) => (row.name.clone(), row.mcp_tool_name()),
            None => (String::new(), String::new()),
        };
        if !run.cli_passed {
            findings.push(DemoReachabilityFinding {
                demo_id: run.demo_id.clone(),
                command: run.command.clone(),
                verb: verb.clone(),
                mcp_tool: mcp_tool.clone(),
                reason: format!(
                    "demo-cli-failed: demonstration `{}` command `{}` failed on CLI",
                    run.demo_id, run.command
                ),
            });
            continue;
        }
        if !verb.is_empty() && !run.mcp_reachable {
            let detail = run
                .mcp_error
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| format!(" ({s})"))
                .unwrap_or_default();
            findings.push(DemoReachabilityFinding {
                demo_id: run.demo_id.clone(),
                command: run.command.clone(),
                verb: verb.clone(),
                mcp_tool: mcp_tool.clone(),
                reason: format!(
                    "{REASON_DEMO_MCP_UNREACHABLE}: demonstration `{}` command `{}` passed CLI but MCP tool `{mcp_tool}` for registry-exposed verb `{verb}` is unreachable{detail}",
                    run.demo_id, run.command
                ),
            });
        }
    }
    findings
}

/// Parse recorded step-3 demonstration runs from strict JSON (`[...]` or `{"runs": [...]}`).
/// Refuses empty run lists so a placeholder file can never silently pass step 3.
pub fn parse_demo_runs_json(bytes: &[u8]) -> Result<Vec<DemoCommandRun>, String> {
    let doc = parse_json_strict(bytes).map_err(|e| format!("parse demo runs JSON: {e}"))?;
    let items = if let Some(arr) = doc.as_array() {
        arr
    } else if let Some(arr) = doc.get("runs").and_then(JsonValue::as_array) {
        arr
    } else {
        return Err("demo runs JSON must be an array or an object with a `runs` array".into());
    };
    if items.is_empty() {
        return Err("demo runs record must list at least one demonstration command".into());
    }
    let mut out = Vec::with_capacity(items.len());
    for (idx, item) in items.iter().enumerate() {
        let demo_id = item
            .get("demo_id")
            .and_then(JsonValue::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("runs[{idx}] missing non-empty string `demo_id`"))?
            .to_owned();
        let command = item
            .get("command")
            .and_then(JsonValue::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("runs[{idx}] missing non-empty string `command`"))?
            .to_owned();
        let cli_passed = item
            .get("cli_passed")
            .and_then(JsonValue::as_bool)
            .ok_or_else(|| format!("runs[{idx}] missing boolean `cli_passed`"))?;
        let mcp_reachable = item
            .get("mcp_reachable")
            .and_then(JsonValue::as_bool)
            .ok_or_else(|| format!("runs[{idx}] missing boolean `mcp_reachable`"))?;
        let mcp_error = item
            .get("mcp_error")
            .and_then(JsonValue::as_str)
            .map(str::to_owned);
        out.push(DemoCommandRun {
            demo_id,
            command,
            cli_passed,
            mcp_reachable,
            mcp_error,
        });
    }
    Ok(out)
}

/// Step 3 (`N40-05` AC3): load `root/registries/verbs.toml` and evaluate demonstration CLI and
/// MCP reachability as an attached check payload whose blocks propagate into the exit verdict.
#[must_use]
pub fn eval_demo_step3_check(
    root: &Path,
    milestone: Milestone,
    runs: &[DemoCommandRun],
) -> AttachedCheckPayload {
    let verbs_path = root.join(VERBS_REGISTRY_PATH);
    let registry = match load_verbs_registry(&verbs_path) {
        Ok(reg) => reg,
        Err(e) => {
            return AttachedCheckPayload {
                check: "demo-step3".into(),
                milestone: milestone.as_str().into(),
                section: format!("Failed to load `{VERBS_REGISTRY_PATH}`: {e}"),
                blocks: vec![CheckBlock {
                    id: "demo-step3".into(),
                    reason: format!("failed to load `{VERBS_REGISTRY_PATH}`: {e}"),
                }],
                warnings: Vec::new(),
            };
        }
    };
    let findings = check_demo_cli_and_mcp_reachability(&registry, runs);
    let mut blocks = Vec::with_capacity(findings.len());
    let mut lines = vec![format!(
        "Step-3 demonstrations at {}: {} command(s) checked, {} finding(s).",
        milestone.as_str(),
        runs.len(),
        findings.len()
    )];
    for f in findings {
        let item_id = if f.verb.is_empty() {
            f.demo_id.clone()
        } else {
            format!("{}:{}", f.demo_id, f.verb)
        };
        lines.push(format!("- BLOCK `{item_id}`: {}", f.reason));
        blocks.push(CheckBlock {
            id: item_id,
            reason: f.reason,
        });
    }
    AttachedCheckPayload {
        check: "demo-step3".into(),
        milestone: milestone.as_str().into(),
        section: lines.join("\n"),
        blocks,
        warnings: Vec::new(),
    }
}

/// Format Unix epoch seconds as strict UTC ISO-8601 (`YYYY-MM-DDTHH:MM:SSZ`, D0 deterministic).
#[must_use]
pub fn format_unix_utc_iso8601(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let sod = secs.rem_euclid(86_400);
    let hour = sod / 3_600;
    let minute = (sod % 3_600) / 60;
    let second = sod % 60;

    // Howard Hinnant's civil-from-days algorithm (proleptic Gregorian calendar).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Streaming reader variant of [`find_first_in_progress_bead_in_jsonl`]. Pre-filters lines
/// containing `"in_progress"` before invoking the strict JSON parser so large `.beads/issues.jsonl`
/// snapshots (~77 MiB) are scanned in O(1) working memory without loading the full blob.
pub fn find_first_in_progress_bead_in_reader<R: BufRead>(
    mut reader: R,
    milestone: MilestoneId,
) -> Result<Option<String>, String> {
    let want_label = milestone.as_str().to_ascii_lowercase();
    let mut matched = Vec::new();
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader
            .read_line(&mut line)
            .map_err(|e| format!("read .beads/issues.jsonl stream: {e}"))?;
        if n == 0 {
            break;
        }
        if !line.contains("\"in_progress\"") {
            continue;
        }
        let trimmed = line.trim();
        let Ok(doc) = parse_json_strict(trimmed.as_bytes()) else {
            continue;
        };
        if doc.get("status").and_then(JsonValue::as_str) != Some("in_progress") {
            continue;
        }
        let has_label = doc
            .get("labels")
            .and_then(JsonValue::as_array)
            .is_some_and(|arr| {
                arr.iter().any(|v| {
                    v.as_str()
                        .is_some_and(|s| s.eq_ignore_ascii_case(&want_label))
                })
            });
        if has_label && let Some(id) = doc.get("id").and_then(JsonValue::as_str) {
            matched.push(id.to_owned());
        }
    }
    matched.sort();
    Ok(matched.into_iter().next())
}

/// Find the deterministically first bead ID in a `.beads/issues.jsonl` snapshot whose `status`
/// is `"in_progress"` and whose `labels` array carries the lowercase milestone tag (`"m0"`..`"m8"`).
#[must_use]
pub fn find_first_in_progress_bead_in_jsonl(jsonl: &str, milestone: MilestoneId) -> Option<String> {
    find_first_in_progress_bead_in_reader(Cursor::new(jsonl.as_bytes()), milestone)
        .ok()
        .flatten()
}

/// Step 12 (`N40-05` Round-4 Note #1, slice S-29): derive a milestone's `started` event from the
/// earliest git commit of `.beads/issues.jsonl` in which a bead labelled `m<n>` has status
/// `in_progress`, together with that commit's UTC committer timestamp.
///
/// Cost: scans commits touching `.beads/issues.jsonl` in chronological order (`--reverse`) and
/// stops at the first matching commit. Each commit's blob is streamed line-by-line from
/// `git show` with a `"in_progress"` substring pre-filter (O(1) RAM, never buffering the full
/// ~77 MiB snapshot); a milestone that has never had an `in_progress` bead scans every commit of
/// `.beads/issues.jsonl` linearly.
pub fn derive_milestone_started_from_git(
    repo_root: &Path,
    milestone: MilestoneId,
) -> Result<Option<MilestoneEvent>, String> {
    let log_out = Command::new("git")
        .current_dir(repo_root)
        .args([
            "log",
            "--reverse",
            "--format=%H %ct",
            "--",
            ".beads/issues.jsonl",
        ])
        .output()
        .map_err(|e| format!("run git log for .beads/issues.jsonl: {e}"))?;
    if !log_out.status.success() {
        return Err(format!(
            "git log .beads/issues.jsonl failed: {}",
            String::from_utf8_lossy(&log_out.stderr).trim()
        ));
    }
    let stdout = String::from_utf8_lossy(&log_out.stdout);
    for line in stdout.lines() {
        let mut parts = line.split_whitespace();
        let Some(commit) = parts.next() else {
            continue;
        };
        let Some(epoch_raw) = parts.next() else {
            continue;
        };
        let Ok(epoch_secs) = epoch_raw.parse::<i64>() else {
            continue;
        };
        let mut child = Command::new("git")
            .current_dir(repo_root)
            .args(["show", &format!("{commit}:.beads/issues.jsonl")])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("spawn git show {commit}:.beads/issues.jsonl: {e}"))?;
        let found = if let Some(pipe) = child.stdout.take() {
            find_first_in_progress_bead_in_reader(BufReader::new(pipe), milestone)?
        } else {
            None
        };
        let status = child
            .wait()
            .map_err(|e| format!("wait git show {commit}:.beads/issues.jsonl: {e}"))?;
        if !status.success() {
            continue;
        }
        if let Some(bead) = found {
            return Ok(Some(MilestoneEvent::InProgress {
                milestone,
                bead,
                commit: commit.to_owned(),
                utc_ts: format_unix_utc_iso8601(epoch_secs),
            }));
        }
    }
    Ok(None)
}

/// Surgically update `started`, `exited`, and `exit_record` for `milestone` in raw
/// `registries/milestones.toml` text while preserving all comments and other rows verbatim.
pub fn update_milestone_times_toml(
    raw_toml: &str,
    milestone: MilestoneId,
    started: &str,
    exited: &str,
    exit_record: &str,
) -> Result<String, String> {
    let target_id_line = format!("id = \"{}\"", milestone.as_str());
    let mut in_target = false;
    let mut saw_target = false;
    let mut replaced_started = false;
    let mut replaced_exited = false;
    let mut replaced_exit_record = false;
    let mut out = String::with_capacity(raw_toml.len() + 128);

    for line in raw_toml.lines() {
        let trimmed = line.trim();
        if trimmed == "[[milestone]]" || trimmed == "[[amendment]]" {
            in_target = false;
        } else if trimmed == target_id_line {
            in_target = true;
            saw_target = true;
        }

        if in_target && trimmed.starts_with("started =") {
            out.push_str(&format!("started = \"{started}\"\n"));
            replaced_started = true;
        } else if in_target && trimmed.starts_with("exited =") {
            out.push_str(&format!("exited = \"{exited}\"\n"));
            replaced_exited = true;
        } else if in_target && trimmed.starts_with("exit_record =") {
            out.push_str(&format!("exit_record = \"{exit_record}\"\n"));
            replaced_exit_record = true;
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }

    if !saw_target {
        return Err(format!(
            "milestone `{}` not found in milestones.toml",
            milestone.as_str()
        ));
    }
    if !(replaced_started && replaced_exited && replaced_exit_record) {
        return Err(format!(
            "milestone `{}` missing expected started/exited/exit_record fields",
            milestone.as_str()
        ));
    }
    Ok(out)
}

/// Step 12 (`N40-05` Round-4 Note #1, `N40-06`): write `started`, `exited`, and `exit_record`
/// for `milestone` into `milestones_toml_path`, validating the candidate registry with
/// `MilestoneRegistry::times_supported` (`RC-21`) before writing a single byte to disk.
pub fn apply_step12_milestone_times(
    milestones_toml_path: &Path,
    milestone: MilestoneId,
    started_event: &MilestoneEvent,
    exit_event: &MilestoneEvent,
) -> Result<MilestoneRegistry, String> {
    let (s_commit, s_ts) = match started_event {
        MilestoneEvent::InProgress {
            milestone: ev_m,
            commit,
            utc_ts,
            ..
        } if *ev_m == milestone => (commit.as_str(), utc_ts.as_str()),
        _ => {
            return Err(format!(
                "started_event must be MilestoneEvent::InProgress for `{milestone}`"
            ));
        }
    };
    let (e_path, e_commit, e_ts) = match exit_event {
        MilestoneEvent::ExitRecord {
            milestone: ev_m,
            path,
            commit,
            utc_ts,
        } if *ev_m == milestone => (path.as_str(), commit.as_str(), utc_ts.as_str()),
        _ => {
            return Err(format!(
                "exit_event must be MilestoneEvent::ExitRecord for `{milestone}`"
            ));
        }
    };

    let raw = fs::read_to_string(milestones_toml_path)
        .map_err(|e| format!("read `{}`: {e}", milestones_toml_path.display()))?;
    let started_val = format!("{s_commit} {s_ts}");
    let exited_val = format!("{e_commit} {e_ts}");
    let updated = update_milestone_times_toml(&raw, milestone, &started_val, &exited_val, e_path)?;
    let reg = MilestoneRegistry::parse_bytes(updated.as_bytes())
        .map_err(|e| format!("updated milestones.toml failed parse: {e}"))?;
    let events = [started_event.clone(), exit_event.clone()];
    reg.times_supported(milestone, &events)
        .map_err(|e| format!("step-12 milestone timestamp unsupported: {e}"))?;
    fs::write(milestones_toml_path, updated.as_bytes())
        .map_err(|e| format!("write `{}`: {e}", milestones_toml_path.display()))?;
    Ok(reg)
}

/// Step 12 (`N40-05` Round-4 Note #1, `N40-06`): verify a candidate milestone row's `started`
/// and `exited` timestamps against recorded tracker and exit-record events via
/// `MilestoneRegistry::times_supported`.
pub fn verify_step12_milestone_times(
    milestones_toml_path: &Path,
    milestone: MilestoneId,
    events: &[MilestoneEvent],
) -> Result<(), String> {
    let reg = MilestoneRegistry::load(milestones_toml_path)
        .map_err(|e| format!("load milestones registry: {e}"))?;
    reg.times_supported(milestone, events)
        .map_err(|e| format!("step-12 milestone timestamp unsupported: {e}"))
}

// ---------------------------------------------------------------------------
// CLI entrypoint for `examples/exit_review.rs` (invoked by `scripts/exit/review.sh`)
// ---------------------------------------------------------------------------

pub fn run_cli<W1: Write, W2: Write>(
    args: &[String],
    out: &mut W1,
    err: &mut W2,
) -> Result<(), u8> {
    let Some(sub) = args.first().map(String::as_str) else {
        let _ = writeln!(
            err,
            "usage: exit_review <run|check-demo-step3|check-moonshot-cap|check-risks-complete|check-open-complete|check-firewall|firewall-report|check-owner-calendar|step12-times|hash-blake3> <M0..M8|path> [--root <dir>] [--reviewer <session>] [--implementers <csv>] [--checks <path>] [--out-dir <dir>] [--runs <path>] [--reality <line>] [--metadata <path>] [--target-crates <csv>] [--campaign-runs <path>] [--exit-commit <sha>] [--exit-ts <utc>] [--exit-record <path>] [--milestones <path>] [--dry-run] [--skip-delegate] [--skip-missing-route] [--json]"
        );
        return Err(2);
    };
    if sub == "hash-blake3" {
        let Some(p) = args.get(1) else {
            let _ = writeln!(err, "exit_review hash-blake3: missing <path>");
            return Err(2);
        };
        return match fs::read(p) {
            Ok(bytes) => {
                let _ = writeln!(out, "{}", hash_blob(&bytes).to_hex());
                Ok(())
            }
            Err(e) => {
                let _ = writeln!(err, "exit_review hash-blake3 `{p}`: {e}");
                Err(2)
            }
        };
    }
    let Some(ms_raw) = args.get(1) else {
        let _ = writeln!(err, "exit_review {sub}: missing milestone <M0..M8>");
        return Err(2);
    };
    let milestone = match parse_milestone(ms_raw) {
        Ok(m) => m,
        Err(e) => {
            let _ = writeln!(err, "exit_review: {e}");
            return Err(2);
        }
    };

    let mut root = PathBuf::from(".");
    let mut reviewer = std::env::var("FROB_SESSION").unwrap_or_else(|_| "fresh-reviewer".into());
    let mut implementers: Vec<String> = Vec::new();
    let mut checks_path: Option<PathBuf> = None;
    let mut out_dir: Option<PathBuf> = None;
    let mut demo_runs_path: Option<PathBuf> = None;
    let mut reality_line: String = "reality: no-claim".into();
    let mut metadata_path: Option<PathBuf> = None;
    let mut target_crates: Option<Vec<String>> = None;
    let mut campaign_runs_path: Option<PathBuf> = None;
    let mut exit_commit: Option<String> = None;
    let mut exit_ts: Option<String> = None;
    let mut exit_record_rel: Option<String> = None;
    let mut milestones_path: Option<PathBuf> = None;
    let mut dry_run = false;
    let mut skip_delegate = false;
    let mut skip_missing_route = false;
    let mut json_mode = false;
    let mut i = 2usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    let _ = writeln!(err, "--root requires a path");
                    return Err(2);
                };
                root = PathBuf::from(v);
            }
            "--reviewer" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    let _ = writeln!(err, "--reviewer requires a session id");
                    return Err(2);
                };
                reviewer = v.clone();
            }
            "--implementers" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    let _ = writeln!(err, "--implementers requires a comma-separated list");
                    return Err(2);
                };
                implementers = v
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect();
            }
            "--checks" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    let _ = writeln!(err, "--checks requires a path");
                    return Err(2);
                };
                checks_path = Some(PathBuf::from(v));
            }
            "--out-dir" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    let _ = writeln!(err, "--out-dir requires a directory");
                    return Err(2);
                };
                out_dir = Some(PathBuf::from(v));
            }
            "--runs" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    let _ = writeln!(err, "--runs requires a JSON file path");
                    return Err(2);
                };
                demo_runs_path = Some(PathBuf::from(v));
            }
            "--reality" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    let _ = writeln!(err, "--reality requires a value");
                    return Err(2);
                };
                reality_line = v.clone();
            }
            "--metadata" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    let _ = writeln!(err, "--metadata requires a JSON file path");
                    return Err(2);
                };
                metadata_path = Some(PathBuf::from(v));
            }
            "--target-crates" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    let _ = writeln!(err, "--target-crates requires a comma-separated list");
                    return Err(2);
                };
                target_crates = Some(
                    v.split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .collect(),
                );
            }
            "--campaign-runs" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    let _ = writeln!(err, "--campaign-runs requires a JSON file path");
                    return Err(2);
                };
                campaign_runs_path = Some(PathBuf::from(v));
            }
            "--exit-commit" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    let _ = writeln!(err, "--exit-commit requires a commit hash");
                    return Err(2);
                };
                exit_commit = Some(v.clone());
            }
            "--exit-ts" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    let _ = writeln!(err, "--exit-ts requires a UTC ISO-8601 timestamp");
                    return Err(2);
                };
                exit_ts = Some(v.clone());
            }
            "--exit-record" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    let _ = writeln!(err, "--exit-record requires a repo-relative path");
                    return Err(2);
                };
                exit_record_rel = Some(v.clone());
            }
            "--milestones" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    let _ = writeln!(err, "--milestones requires a path");
                    return Err(2);
                };
                milestones_path = Some(PathBuf::from(v));
            }
            "--dry-run" => dry_run = true,
            "--skip-delegate" => skip_delegate = true,
            "--skip-missing-route" => skip_missing_route = true,
            "--json" => json_mode = true,
            other => {
                let _ = writeln!(err, "exit_review: unknown option `{other}`");
                return Err(2);
            }
        }
        i += 1;
    }

    match sub {
        "check-demo-step3" => {
            let runs_file = demo_runs_path
                .or_else(|| {
                    std::env::var_os("FROB_DEMO_STEP3_RUNS")
                        .filter(|v| !v.is_empty())
                        .map(PathBuf::from)
                })
                .unwrap_or_else(|| {
                    root.join("target/exit")
                        .join(milestone.as_str())
                        .join("demo_runs.json")
                });
            let bytes = match fs::read(&runs_file) {
                Ok(b) => b,
                Err(e) => {
                    let _ = writeln!(
                        err,
                        "check-demo-step3: missing demonstration run record `{}` ({e}); reporting not-run",
                        runs_file.display()
                    );
                    return Err(3);
                }
            };
            let runs = match parse_demo_runs_json(&bytes) {
                Ok(r) => r,
                Err(e) => {
                    let _ = writeln!(
                        err,
                        "check-demo-step3: invalid demonstration run record `{}`: {e}",
                        runs_file.display()
                    );
                    return Err(3);
                }
            };
            emit_payload(&eval_demo_step3_check(&root, milestone, &runs), out, err)
        }
        "check-moonshot-cap" => emit_payload(&eval_moonshot_cap_check(&root, milestone), out, err),
        "check-risks-complete" => {
            emit_payload(&eval_risks_complete_check(&root, milestone), out, err)
        }
        "check-open-complete" => {
            emit_payload(&eval_open_complete_check(&root, milestone), out, err)
        }
        "check-firewall" => emit_payload(&eval_firewall_workspace(&root, milestone), out, err),
        "firewall-report" => {
            let mut opts = FirewallEvalOptions {
                skip_missing_foundation_step: skip_missing_route,
                ..FirewallEvalOptions::default()
            };
            if let Some(ref cp) = campaign_runs_path {
                let bytes = match fs::read(cp) {
                    Ok(b) => b,
                    Err(e) => {
                        let _ = writeln!(err, "read --campaign-runs `{}`: {e}", cp.display());
                        return Err(2);
                    }
                };
                match parse_campaign_runs_json(&bytes) {
                    Ok(runs) => opts.campaign_runs = runs,
                    Err(e) => {
                        let _ = writeln!(err, "parse --campaign-runs: {e}");
                        return Err(2);
                    }
                }
            }
            match evaluate_workspace_firewall(
                &root,
                milestone_to_id(milestone),
                metadata_path.as_deref(),
                target_crates.as_deref(),
                &opts,
                skip_delegate,
            ) {
                Ok(report) => {
                    if json_mode {
                        match report.to_canonical_json() {
                            Ok(j) => {
                                let _ = writeln!(out, "{j}");
                            }
                            Err(e) => {
                                let _ = writeln!(err, "encode firewall report JSON: {e}");
                                return Err(9);
                            }
                        }
                    } else {
                        let _ = write!(
                            out,
                            "{}",
                            crate::exit::firewall::render_foundations_section(&report)
                        );
                    }
                    if report.passed() { Ok(()) } else { Err(3) }
                }
                Err(e) => {
                    let _ = writeln!(err, "firewall-report: {e}");
                    Err(3)
                }
            }
        }
        "check-owner-calendar" => {
            emit_payload(&eval_owner_calendar_check(&root, milestone), out, err)
        }
        "step12-times" => {
            let ms_id = milestone_to_id(milestone);
            let started_ev = match derive_milestone_started_from_git(&root, ms_id) {
                Ok(Some(ev)) => ev,
                Ok(None) => {
                    let _ = writeln!(
                        err,
                        "step12-times: no .beads/issues.jsonl commit found with `{}` in_progress",
                        ms_id.as_str()
                    );
                    return Err(3);
                }
                Err(e) => {
                    let _ = writeln!(err, "step12-times: {e}");
                    return Err(3);
                }
            };
            let Some(ec) = exit_commit else {
                let _ = writeln!(err, "step12-times: --exit-commit <sha> is required");
                return Err(2);
            };
            let Some(ets) = exit_ts else {
                let _ = writeln!(err, "step12-times: --exit-ts <utc> is required");
                return Err(2);
            };
            let erel = exit_record_rel
                .unwrap_or_else(|| format!("docs/delivery/exits/{}/EXIT.md", ms_id.as_str()));
            let exit_ev = MilestoneEvent::ExitRecord {
                milestone: ms_id,
                path: erel.clone(),
                commit: ec.clone(),
                utc_ts: ets.clone(),
            };
            let ms_file = milestones_path.unwrap_or_else(|| root.join(MILESTONES_PATH));
            let MilestoneEvent::InProgress {
                bead: s_bead,
                commit: s_commit,
                utc_ts: s_ts,
                ..
            } = &started_ev
            else {
                let _ = writeln!(err, "step12-times: derived event was not InProgress");
                return Err(3);
            };
            let (s_commit, s_ts, s_bead) = (s_commit.clone(), s_ts.clone(), s_bead.clone());
            if dry_run {
                let raw = match fs::read_to_string(&ms_file) {
                    Ok(s) => s,
                    Err(e) => {
                        let _ = writeln!(err, "step12-times: read `{}`: {e}", ms_file.display());
                        return Err(3);
                    }
                };
                let started_val = format!("{s_commit} {s_ts}");
                let exited_val = format!("{ec} {ets}");
                let updated = match update_milestone_times_toml(
                    &raw,
                    ms_id,
                    &started_val,
                    &exited_val,
                    &erel,
                ) {
                    Ok(u) => u,
                    Err(e) => {
                        let _ = writeln!(err, "step12-times: {e}");
                        return Err(3);
                    }
                };
                let reg = match MilestoneRegistry::parse_bytes(updated.as_bytes()) {
                    Ok(r) => r,
                    Err(e) => {
                        let _ = writeln!(err, "step12-times: parse updated milestones: {e}");
                        return Err(3);
                    }
                };
                if let Err(e) = reg.times_supported(ms_id, &[started_ev, exit_ev]) {
                    let _ = writeln!(err, "step12-times: {e}");
                    return Err(3);
                }
            } else if let Err(e) =
                apply_step12_milestone_times(&ms_file, ms_id, &started_ev, &exit_ev)
            {
                let _ = writeln!(err, "step12-times: {e}");
                return Err(3);
            }
            if json_mode {
                let val = obj(vec![
                    ("milestone", JsonValue::String(ms_id.as_str().into())),
                    ("started_bead", JsonValue::String(s_bead)),
                    ("started", JsonValue::String(format!("{s_commit} {s_ts}"))),
                    ("exited", JsonValue::String(format!("{ec} {ets}"))),
                    ("exit_record", JsonValue::String(erel)),
                    ("dry_run", JsonValue::Bool(dry_run)),
                ]);
                match to_canonical_json(&val) {
                    Ok(j) => {
                        let _ = writeln!(out, "{j}");
                    }
                    Err(e) => {
                        let _ = writeln!(err, "encode step12-times JSON: {e}");
                        return Err(9);
                    }
                }
            } else {
                let _ = writeln!(
                    out,
                    "milestone={} started=\"{s_commit} {s_ts}\" (bead {s_bead}) exited=\"{ec} {ets}\" exit_record=\"{erel}\"",
                    ms_id.as_str()
                );
            }
            Ok(())
        }
        "run" => {
            if let Err(e) = check_reviewer_not_implementer(&reviewer, &implementers) {
                let _ = writeln!(err, "exit_review: {e}");
                return Err(3);
            }
            let checks_file = checks_path.unwrap_or_else(|| root.join("scripts/exit/checks.toml"));
            let table = match ChecksTable::load(&checks_file) {
                Ok(t) => t,
                Err(e) => {
                    let _ = writeln!(err, "exit_review: failed to load checks table: {e}");
                    return Err(3);
                }
            };
            let attached = run_all_attached_checks(&root, milestone, &table);
            let commit = Command::new("git")
                .current_dir(&root)
                .args(["rev-parse", "HEAD"])
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
                .unwrap_or_else(|| "unknown".into());
            let record = ExitRecord {
                schema: EXIT_RECORD_SCHEMA.into(),
                milestone,
                commit,
                reviewer_session: reviewer,
                implementer_sessions: implementers,
                reality_line,
                gate_report_digest: format!("blake3:{}", "0".repeat(64)),
                due_parts: Vec::new(),
                attached_checks: attached,
                shared_close_reasons: Vec::new(),
                stop_rule_text: "see registries/milestones.toml".into(),
                stop_rule_reading: "pending fresh-context reviewer reading".into(),
                beads_opened: Vec::new(),
            };
            let md = record.render_markdown();
            let json = record.to_canonical_json().map_err(|e| {
                let _ = writeln!(err, "encode exit record: {e}");
                9u8
            })?;
            if let Some(ref dir) = out_dir {
                let _ = fs::create_dir_all(dir);
                let _ = fs::write(dir.join("EXIT.md"), &md);
                let _ = fs::write(dir.join("exit_record.json"), format!("{json}\n"));
            }
            if json_mode {
                let _ = writeln!(out, "{json}");
            } else {
                let _ = write!(out, "{md}");
            }
            if record.blocking_items().is_empty() {
                Ok(())
            } else {
                Err(3)
            }
        }
        other => {
            let _ = writeln!(err, "exit_review: unknown subcommand `{other}`");
            Err(2)
        }
    }
}

fn emit_payload<W1: Write, W2: Write>(
    payload: &AttachedCheckPayload,
    out: &mut W1,
    err: &mut W2,
) -> Result<(), u8> {
    match payload.to_canonical_json() {
        Ok(j) => {
            let _ = writeln!(out, "{j}");
            Ok(())
        }
        Err(e) => {
            let _ = writeln!(err, "encode attached check JSON: {e}");
            Err(9)
        }
    }
}

fn parse_milestone(raw: &str) -> Result<Milestone, String> {
    match raw {
        "M0" => Ok(Milestone::M0),
        "M1" => Ok(Milestone::M1),
        "M2" => Ok(Milestone::M2),
        "M3" => Ok(Milestone::M3),
        "M4" => Ok(Milestone::M4),
        "M5" => Ok(Milestone::M5),
        "M6" => Ok(Milestone::M6),
        "M7" => Ok(Milestone::M7),
        "M8" => Ok(Milestone::M8),
        _ => Err(format!("invalid milestone `{raw}` (expected M0..M8)")),
    }
}

fn req_str(tbl: &Table, key: &str, ctx: &str) -> Result<String, String> {
    tbl.get(key)
        .and_then(TomlValue::as_str)
        .map(str::to_owned)
        .ok_or_else(|| format!("{ctx}: missing or non-string required field `{key}`"))
}

fn req_int(tbl: &Table, key: &str, ctx: &str) -> Result<i64, String> {
    tbl.get(key)
        .and_then(TomlValue::as_int)
        .ok_or_else(|| format!("{ctx}: missing or non-integer required field `{key}`"))
}

// ---------------------------------------------------------------------------
// Unit tests (`cargo test -p frob-conformance exit::review::`)
// Never deletes files or directories (AGENTS.md Rule 6).
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    fn scratch(tag: &str) -> PathBuf {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "frob_exit_review_{tag}_{}_{}",
            std::process::id(),
            n
        ));
        fs::create_dir_all(&dir).expect("create scratch dir");
        dir
    }

    fn repo_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("crates/")
            .parent()
            .expect("repo root")
            .to_path_buf()
    }

    fn write_exec_script(path: &Path, body: &str) {
        if let Some(p) = path.parent() {
            fs::create_dir_all(p).expect("mkdir script parent");
        }
        fs::write(path, body).expect("write script");
        let mut perms = fs::metadata(path).expect("metadata").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(path, perms).expect("chmod +x");
    }

    #[test]
    fn disposition_closed_set() {
        assert_eq!(
            Disposition::parse("accepted-pass").expect("accepted-pass"),
            Disposition::AcceptedPass
        );
        assert_eq!(
            Disposition::parse("accepted-kill: worker-process").expect("accepted-kill"),
            Disposition::AcceptedKill {
                fallback: "worker-process".into()
            }
        );
        assert_eq!(
            Disposition::parse("recorded-fail: blocks").expect("recorded-fail"),
            Disposition::RecordedFailBlocks
        );
        assert_eq!(
            Disposition::parse("no-claim").expect("no-claim"),
            Disposition::NoClaim
        );
        assert_eq!(
            Disposition::parse("not-run: no-gpu variant").expect("not-run"),
            Disposition::NotRun {
                variant_and_reason: "no-gpu variant".into()
            }
        );
        assert_eq!(
            Disposition::parse("rejected: receipt-set-member").expect("rejected"),
            Disposition::Rejected {
                reason: "receipt-set-member".into()
            }
        );
        assert!(Disposition::parse("ok").is_err());
        assert!(Disposition::parse("accepted-kill:").is_err());
        assert!(Disposition::parse("rejected:").is_err());
    }

    #[test]
    fn every_due_part_has_disposition() {
        let mut parts = Vec::new();
        for i in 0..10 {
            parts.push(DuePartDisposition {
                gate_id: format!("GATE-TEST-{i:02}"),
                part_milestone: "M0".into(),
                is_pilot_part: false,
                pilot_verdict: None,
                receipt: "0".repeat(64),
                disposition: Some(Disposition::AcceptedPass),
            });
        }
        // 11th part: a pilot part (needs no disposition, carries pilot verdict).
        parts.push(DuePartDisposition {
            gate_id: "GATE-PILOT-01".into(),
            part_milestone: "M0".into(),
            is_pilot_part: true,
            pilot_verdict: Some("pass (PILOT-C-01)".into()),
            receipt: "1".repeat(64),
            disposition: None,
        });

        let mut rec = ExitRecord {
            schema: EXIT_RECORD_SCHEMA.into(),
            milestone: Milestone::M0,
            commit: "abc123".into(),
            reviewer_session: "session:fresh".into(),
            implementer_sessions: vec!["session:impl".into()],
            reality_line: "reality: no-claim".into(),
            gate_report_digest: format!("blake3:{}", "0".repeat(64)),
            due_parts: parts,
            attached_checks: vec![],
            shared_close_reasons: vec![],
            stop_rule_text: "stop if broken".into(),
            stop_rule_reading: "no trigger met".into(),
            beads_opened: vec![],
        };
        assert!(
            rec.validate().is_ok(),
            "all 10 non-pilot + 1 pilot part valid"
        );

        // Remove disposition from part 4 -> invalid, naming GATE-TEST-04.
        rec.due_parts[4].disposition = None;
        let errs = rec.validate().expect_err("missing disposition must fail");
        assert!(errs.iter().any(|e| e.contains("GATE-TEST-04")));
    }

    #[test]
    fn receipt_set_members_read() {
        let dir = scratch("receipt_set");
        let mut member_hashes = Vec::new();
        for tier in ["G0", "G1", "G5"] {
            let body = format!(
                "{{\"schema\":\"frob.gauntlet.receipt/1\",\"gate\":\"GATE-GAUNT-01\",\"part\":\"M0\",\"tier\":\"{tier}\"}}"
            );
            let h = hash_blob(body.as_bytes()).to_hex();
            fs::write(dir.join(format!("{h}.json")), body.as_bytes()).expect("write member");
            member_hashes.push(h);
        }
        let set_body = format!(
            "{{\"schema\":\"frob.gauntlet.receipt-set/1\",\"gate\":\"GATE-GAUNT-01\",\"part\":\"M0\",\"members\":[\"{}\",\"{}\",\"{}\"]}}",
            member_hashes[0], member_hashes[1], member_hashes[2]
        );
        let set_hash = hash_blob(set_body.as_bytes()).to_hex();
        fs::write(dir.join(format!("{set_hash}.json")), set_body.as_bytes()).expect("write set");

        // All 3 present -> verified.
        assert_eq!(
            verify_receipt_or_set(&dir, &set_hash, "GATE-GAUNT-01", "M0"),
            ReceiptCheckOutcome::Verified { member_count: 3 }
        );

        // Scratch dir with only 2 of the 3 members -> rejected: receipt-set-member naming missing member.
        let dir2 = scratch("receipt_set_missing");
        for h in &member_hashes[..2] {
            let bytes = fs::read(dir.join(format!("{h}.json"))).expect("read");
            fs::write(dir2.join(format!("{h}.json")), bytes).expect("copy");
        }
        fs::write(dir2.join(format!("{set_hash}.json")), set_body.as_bytes()).expect("write set2");
        match verify_receipt_or_set(&dir2, &set_hash, "GATE-GAUNT-01", "M0") {
            ReceiptCheckOutcome::RejectedMember {
                member,
                disposition,
                ..
            } => {
                assert_eq!(member, member_hashes[2]);
                assert!(
                    disposition
                        .as_wire_string()
                        .starts_with("rejected: receipt-set-member")
                );
            }
            other => panic!("expected RejectedMember, got {other:?}"),
        }
    }

    #[test]
    fn shared_close_reason_detected() {
        let reasons = vec![
            (
                "frob-a".to_owned(),
                "unit-test: cargo test -p frob-core passed 12/12".to_owned(),
            ),
            (
                "frob-b".to_owned(),
                "unit-test: cargo test -p frob-core passed 12/12".to_owned(),
            ),
            // N38b-03's normalizer maps crate names to `<id>` and pass counts to `<path>`: the
            // same template with another crate and count is still shared ...
            (
                "frob-d".to_owned(),
                "unit-test: cargo test -p frob-lie passed 8/8".to_owned(),
            ),
            // ... and only a reason that differs in substance stays distinct.
            (
                "frob-c".to_owned(),
                "e2e: scripts/e2e/marrow_laws.sh passed".to_owned(),
            ),
        ];
        let shared = detect_shared_close_reasons(&reasons);
        assert_eq!(shared.len(), 1);
        assert_eq!(
            shared[0].1,
            vec![
                "frob-a".to_owned(),
                "frob-b".to_owned(),
                "frob-d".to_owned()
            ]
        );
    }

    #[test]
    fn called_check_block_propagates() {
        let root = repo_root();

        // Case 1: Moonshot cap — 4 active clean vs 5 active blocked via real `moonshot_cap`.
        let ev_clean = eval_moonshot_cap_check(&root, Milestone::M0);
        assert!(ev_clean.blocks.is_empty(), "live ev_matrix should be <= 4");
        let dir_five = scratch("five_moonshots");
        let raw_ev = fs::read_to_string(root.join(EV_MATRIX_REL)).expect("read ev_matrix");
        let mut flipped = 0usize;
        let mut out_ev = String::new();
        for line in raw_ev.lines() {
            if flipped < 5 && line.trim() == r#"state = "queued""# {
                out_ev.push_str("state = \"active\"\n");
                flipped += 1;
            } else if flipped > 0 && flipped <= 5 && line.trim() == r#"adr = """# {
                out_ev.push_str("adr = \"ADR-TEST-MQ\"\n");
            } else {
                out_ev.push_str(line);
                out_ev.push('\n');
            }
        }
        fs::create_dir_all(dir_five.join("registries")).expect("mkdir");
        fs::write(dir_five.join(EV_MATRIX_REL), out_ev).expect("write 5-active");
        let ev_five = eval_moonshot_cap_check(&dir_five, Milestone::M0);
        assert!(!ev_five.blocks.is_empty(), "5 active moonshots must block");

        // Case 2: Fired risk signal without outcome blocks; with valid outcome does not.
        let rreg = risks::load_register_with_options(
            &root,
            &risks::LoadOptions {
                verify_gates: false,
                verify_beads: false,
                verify_controls: false,
                current_milestone: None,
                previous: None,
            },
        )
        .expect("load risks");
        let mut readings = BTreeMap::new();
        let first_m0_risk = risks::select_for_exit(&rreg, Milestone::M0)
            .readable
            .first()
            .expect("M0 readable risk")
            .id
            .clone();
        readings.insert(
            first_m0_risk.clone(),
            risks::ManualReading {
                fired: "yes".into(),
                observed: "signal fired in test".into(),
                artifact: "receipt:test".into(),
                outcome: None,
            },
        );
        let fired_no_outcome = risks::review_exit(
            &root,
            &rreg,
            Milestone::M0,
            &risks::ReviewInput {
                commit: "abc".into(),
                reviewer_session: "session:fresh".into(),
                milestone_implementers: vec!["session:impl".into()],
                readings: readings.clone(),
            },
        )
        .expect("review_exit fired");
        assert!(
            fired_no_outcome
                .blocks
                .iter()
                .any(|b| b.id == first_m0_risk),
            "fired risk without outcome must block"
        );
        readings.get_mut(&first_m0_risk).unwrap().outcome = Some(risks::FiredOutcome::Reason {
            text: "Mitigated by bounded fallback".into(),
            evidence: "docs/adr/ADR-WS-01.md".into(),
        });
        let fired_with_outcome = risks::review_exit(
            &root,
            &rreg,
            Milestone::M0,
            &risks::ReviewInput {
                commit: "abc".into(),
                reviewer_session: "session:fresh".into(),
                milestone_implementers: vec!["session:impl".into()],
                readings,
            },
        )
        .expect("review_exit mitigated");
        assert!(
            !fired_with_outcome
                .blocks
                .iter()
                .any(|b| b.id == first_m0_risk),
            "fired risk with valid written reason must unblock that row"
        );

        // Case 3: Dependency firewall — planted `cudarc` in M1 crate -> foundation-outside-firewall.
        let mut graph = BTreeMap::new();
        graph.insert("frob-core".into(), vec!["blake3".into()]);
        assert!(
            eval_firewall_over_graph(Milestone::M1, &graph)
                .blocks
                .is_empty()
        );
        graph.insert("frob-sim".into(), vec!["cudarc".into()]);
        let fw = eval_firewall_over_graph(Milestone::M1, &graph);
        assert!(fw.blocks.iter().any(
            |b| b.reason.contains("foundation-outside-firewall") && b.reason.contains("cudarc")
        ));

        // Case 4: Owner-calendar check propagates silent due open-question block through runner,
        // and lists a defaulted question with its removed capability without blocking.
        let dir_cal = scratch("owner_calendar_prop");
        let script_path = dir_cal.join("scripts/exit/cal.sh");
        write_exec_script(
            &script_path,
            "#!/usr/bin/env bash\nprintf '{\"check\":\"owner-calendar\",\"milestone\":\"M0\",\"section\":\"1 silent\",\"blocks\":[{\"id\":\"OPEN-TEST-1\",\"reason\":\"silent at M0\"}],\"warnings\":[]}\\n'\n",
        );
        let entry = AttachedCheckEntry {
            id: "owner-calendar".into(),
            owner: "N40-35".into(),
            step: 10,
            command: "scripts/exit/cal.sh".into(),
            since: Milestone::M0,
            after: None,
        };
        let run = execute_attached_check(&dir_cal, Milestone::M0, &entry);
        let blocks = run.propagated_blocks();
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].item_id, "OPEN-TEST-1");
        assert_eq!(blocks[0].owner, "N40-35");

        // Real eval_owner_calendar_check: silent M0 OPEN-SPARK-2 blocks; once defaulted with an
        // ADR naming the removed capability, OPEN-SPARK-2 no longer blocks and lists the removal.
        let dir_cal_real = scratch("owner_calendar_real_default");
        fs::create_dir_all(dir_cal_real.join("registries")).expect("mkdir registries");
        fs::create_dir_all(dir_cal_real.join("docs/adr")).expect("mkdir docs/adr");
        for adr_entry in fs::read_dir(root.join("docs/adr")).expect("read docs/adr") {
            let p = adr_entry.expect("adr entry").path();
            if p.is_file()
                && let Some(name) = p.file_name()
            {
                let _ = fs::copy(&p, dir_cal_real.join("docs/adr").join(name));
            }
        }
        let open_raw = fs::read_to_string(root.join(open::OPEN_PATH)).expect("read open.toml");
        fs::write(dir_cal_real.join(open::OPEN_PATH), &open_raw).expect("write open.toml");
        let cal_silent = eval_owner_calendar_check(&dir_cal_real, Milestone::M0);
        assert!(
            cal_silent.blocks.iter().any(|b| b.id == "OPEN-SPARK-2"),
            "silent OPEN-SPARK-2 at M0 must block owner-calendar"
        );

        let default_adr_rel = "docs/adr/ADR-DEFAULT-OPEN-SPARK-2-M0.md";
        fs::write(
            dir_cal_real.join(default_adr_rel),
            "# ADR-DEFAULT-OPEN-SPARK-2-M0\n\n- **Capability or claim removed:** above-E0 compute envelope campaigns\n",
        )
        .expect("write default adr");
        let marker = "id = \"OPEN-SPARK-2\"";
        let pos = open_raw.find(marker).expect("OPEN-SPARK-2 present");
        let next_row = open_raw[pos..]
            .find("\n[[open]]")
            .map_or(open_raw.len(), |off| pos + off);
        let row_slice = &open_raw[pos..next_row];
        let patched_row = row_slice
            .replacen("status = \"open\"", "status = \"defaulted\"", 1)
            .replacen("adr = \"\"", &format!("adr = \"{default_adr_rel}\""), 1);
        assert_ne!(patched_row, row_slice, "OPEN-SPARK-2 row must be patched");
        let patched_open = format!(
            "{}{}{}",
            &open_raw[..pos],
            patched_row,
            &open_raw[next_row..]
        );
        fs::write(dir_cal_real.join(open::OPEN_PATH), patched_open).expect("write defaulted open");
        let cal_defaulted = eval_owner_calendar_check(&dir_cal_real, Milestone::M0);
        assert!(
            !cal_defaulted.blocks.iter().any(|b| b.id == "OPEN-SPARK-2"),
            "defaulted OPEN-SPARK-2 must not block owner-calendar"
        );
        assert!(
            cal_defaulted.section.contains("OPEN-SPARK-2")
                && cal_defaulted
                    .section
                    .contains("above-E0 compute envelope campaigns"),
            "defaulted OPEN-SPARK-2 must list removed capability in section: {}",
            cal_defaulted.section
        );
    }

    #[test]
    fn called_check_missing_is_not_run() {
        let dir = scratch("missing_check");
        // Missing script on disk -> NotRun (`attached-check-not-run`), verdict `not exited`.
        let missing_entry = AttachedCheckEntry {
            id: "risk-review".into(),
            owner: "N41-01".into(),
            step: 9,
            command: "scripts/exit/risk-review.sh".into(),
            since: Milestone::M0,
            after: None,
        };
        let run = execute_attached_check(&dir, Milestone::M0, &missing_entry);
        assert!(matches!(
            run.status,
            AttachedCheckStatus::NotRun { ref reason, .. } if reason == REASON_ATTACHED_CHECK_NOT_RUN
        ));

        // Missing `owner-calendar` record in checks.toml -> synthesized NotRun (`required-check-missing`).
        let partial = ChecksTable::parse_bytes(
            br#"
schema = "frob.exitchecks/1"
[[check]]
id = "firewall"
owner = "N40-07"
step = 5
command = "scripts/exit/firewall.sh"
since = "M0"
"#,
        )
        .expect("parse partial table");
        let runs = run_all_attached_checks(&dir, Milestone::M0, &partial);
        assert!(runs.iter().any(|r| {
            r.id == "owner-calendar"
                && matches!(
                    r.status,
                    AttachedCheckStatus::NotRun { ref reason, .. } if reason == REASON_REQUIRED_CHECK_MISSING
                )
        }));
    }

    #[test]
    fn attached_check_contract() {
        let dir = scratch("attached_contract");
        let warn_sh = dir.join("scripts/exit/warn_only.sh");
        write_exec_script(
            &warn_sh,
            "#!/usr/bin/env bash\nprintf '{\"check\":\"synth-warn\",\"milestone\":\"M1\",\"section\":\"Synthetic section\",\"blocks\":[],\"warnings\":[{\"id\":\"W-1\",\"text\":\"non-blocking advisory\"}]}\\n'\n",
        );
        let nonzero_silent = dir.join("scripts/exit/rc62_nonzero.sh");
        write_exec_script(&nonzero_silent, "#!/usr/bin/env bash\nexit 1\n");
        let missing_blocks = dir.join("scripts/exit/bad_json.sh");
        write_exec_script(
            &missing_blocks,
            "#!/usr/bin/env bash\nprintf '{\"check\":\"bad\",\"milestone\":\"M0\",\"section\":\"ok\"}\\n'\n",
        );

        let table = ChecksTable::parse_bytes(
            br#"
schema = "frob.exitchecks/1"

[[check]]
id = "synth-m1"
owner = "TEST"
step = 6
command = "scripts/exit/warn_only.sh"
since = "M1"
"#,
        )
        .expect("parse");

        // `since = "M1"` is not run at M0 and IS run at M1.
        assert!(table.checks_for_exit(Milestone::M0).is_empty());
        assert_eq!(table.checks_for_exit(Milestone::M1).len(), 1);

        let ok_run = execute_attached_check(&dir, Milestone::M1, &table.checks[0]);
        assert!(ok_run.propagated_blocks().is_empty());
        assert!(matches!(
            ok_run.status,
            AttachedCheckStatus::Ran(ref p) if p.section == "Synthetic section" && p.warnings.len() == 1
        ));

        // Negative control RC-62: non-zero exit with empty output MUST be `NotRun` (`attached-check-not-run`).
        let rc62_run = execute_attached_check(
            &dir,
            Milestone::M0,
            &AttachedCheckEntry {
                id: "rc62".into(),
                owner: "N40-CX".into(),
                step: 6,
                command: "scripts/exit/rc62_nonzero.sh".into(),
                since: Milestone::M0,
                after: None,
            },
        );
        assert!(matches!(
            rc62_run.status,
            AttachedCheckStatus::NotRun { ref reason, .. } if reason == REASON_ATTACHED_CHECK_NOT_RUN
        ));
        assert!(!rc62_run.propagated_blocks().is_empty());

        // Malformed JSON missing `blocks` array MUST be `NotRun`.
        let bad_run = execute_attached_check(
            &dir,
            Milestone::M0,
            &AttachedCheckEntry {
                id: "bad-json".into(),
                owner: "TEST".into(),
                step: 6,
                command: "scripts/exit/bad_json.sh".into(),
                since: Milestone::M0,
                after: None,
            },
        );
        assert!(matches!(bad_run.status, AttachedCheckStatus::NotRun { .. }));
    }

    #[test]
    fn attached_checks_order_is_stable() {
        let toml = br#"
schema = "frob.exitchecks/1"

[[check]]
id = "aaa"
owner = "TEST"
step = 9
command = "scripts/exit/aaa.sh"
since = "M0"
after = "risk-review"

[[check]]
id = "risk-review"
owner = "N41-01"
step = 9
command = "scripts/exit/risk-review.sh"
since = "M0"

[[check]]
id = "firewall"
owner = "N40-07"
step = 5
command = "scripts/exit/firewall.sh"
since = "M0"
"#;
        let t1 = ChecksTable::parse_bytes(toml).expect("parse 1");
        let t2 = ChecksTable::parse_bytes(toml).expect("parse 2");
        let ids1: Vec<&str> = t1.checks.iter().map(|c| c.id.as_str()).collect();
        let ids2: Vec<&str> = t2.checks.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids1, vec!["firewall", "risk-review", "aaa"]);
        assert_eq!(ids1, ids2);

        // Cross-step `after` must fail table load.
        let cross_step = br#"
schema = "frob.exitchecks/1"
[[check]]
id = "a"
owner = "T"
step = 5
command = "x"
since = "M0"
[[check]]
id = "b"
owner = "T"
step = 9
command = "y"
since = "M0"
after = "a"
"#;
        assert!(ChecksTable::parse_bytes(cross_step).is_err());

        // Cycle in `after` must fail table load.
        let cyclic = br#"
schema = "frob.exitchecks/1"
[[check]]
id = "a"
owner = "T"
step = 9
command = "x"
since = "M0"
after = "b"
[[check]]
id = "b"
owner = "T"
step = 9
command = "y"
since = "M0"
after = "a"
"#;
        assert!(ChecksTable::parse_bytes(cyclic).is_err());
    }

    #[test]
    fn completeness_checks_block() {
        let root = repo_root();

        // Scratch risk register missing RISK-07 blocks through `risks-complete`.
        let dir_risk = scratch("missing_risk07");
        fs::create_dir_all(dir_risk.join("registries")).expect("mkdir");
        let raw_risks = fs::read_to_string(root.join(risks::RISKS_PATH)).expect("read risks.toml");
        let marker = "id = \"RISK-07\"";
        let pos = raw_risks.find(marker).expect("RISK-07 present");
        let block_start = raw_risks[..pos].rfind("[[risk]]").expect("block start");
        let block_end = raw_risks[pos..]
            .find("\n[[risk]]")
            .map_or(raw_risks.len(), |off| pos + off);
        let stripped_risks = format!("{}{}", &raw_risks[..block_start], &raw_risks[block_end..]);
        fs::write(dir_risk.join(risks::RISKS_PATH), stripped_risks).expect("write risks");
        let rcheck = eval_risks_complete_check(&dir_risk, Milestone::M0);
        assert!(
            !rcheck.blocks.is_empty(),
            "missing RISK-07 must block risks-complete"
        );

        // Scratch open-question register with one row removed blocks through `open-complete`.
        let dir_open = scratch("short_open");
        fs::create_dir_all(dir_open.join("registries")).expect("mkdir");
        let raw_open = fs::read_to_string(root.join(open::OPEN_PATH)).expect("read open.toml");
        let last_row = raw_open.rfind("[[open]]").expect("last [[open]]");
        fs::write(dir_open.join(open::OPEN_PATH), &raw_open[..last_row]).expect("write open");
        let ocheck = eval_open_complete_check(&dir_open, Milestone::M0);
        assert!(
            !ocheck.blocks.is_empty(),
            "open register 1 row short must block open-complete"
        );
    }

    #[test]
    fn reviewer_not_implementer() {
        assert!(
            check_reviewer_not_implementer(
                "session:fresh-1",
                &["session:impl-a".into(), "session:impl-b".into()]
            )
            .is_ok()
        );
        let err = check_reviewer_not_implementer(
            "session:impl-b",
            &["session:impl-a".into(), "session:impl-b".into()],
        )
        .expect_err("implementer session must be refused");
        assert!(err.contains("self-certified"));
    }

    #[test]
    fn stop_rule_recorded() {
        let rec = ExitRecord {
            schema: EXIT_RECORD_SCHEMA.into(),
            milestone: Milestone::M0,
            commit: "abc".into(),
            reviewer_session: "session:fresh".into(),
            implementer_sessions: vec![],
            reality_line: "reality: no-claim".into(),
            gate_report_digest: format!("blake3:{}", "0".repeat(64)),
            due_parts: vec![],
            attached_checks: vec![],
            shared_close_reasons: vec![],
            stop_rule_text: "stop if broken".into(),
            stop_rule_reading: "   ".into(),
            beads_opened: vec![],
        };
        let errs = rec
            .validate()
            .expect_err("empty stop_rule_reading must fail");
        assert!(errs.iter().any(|e| e.contains("stop_rule_reading")));

        // RC-18 / GATE-GROUND-01 via real CLI `run --reality ""`: refuses with exit 3.
        let dir = scratch("rc18_missing_reality");
        let pass_sh = dir.join("scripts/exit/pass.sh");
        write_exec_script(
            &pass_sh,
            "#!/usr/bin/env bash\nprintf '{\"check\":\"pass\",\"milestone\":\"M0\",\"section\":\"ok\",\"blocks\":[],\"warnings\":[]}\\n'\n",
        );
        let checks = dir.join("scripts/exit/checks.toml");
        fs::write(
            &checks,
            r#"schema = "frob.exitchecks/1"
[[check]]
id = "firewall"
owner = "N40-07"
step = 5
command = "scripts/exit/pass.sh"
since = "M0"
[[check]]
id = "risk-review"
owner = "N41-01"
step = 9
command = "scripts/exit/pass.sh"
since = "M0"
[[check]]
id = "owner-calendar"
owner = "N40-35"
step = 10
command = "scripts/exit/pass.sh"
since = "M0"
[[check]]
id = "moonshot-cap"
owner = "N10a-02"
step = 11
command = "scripts/exit/pass.sh"
since = "M0"
"#,
        )
        .expect("write checks.toml");
        let args = vec![
            "run".into(),
            "M0".into(),
            "--root".into(),
            dir.display().to_string(),
            "--reviewer".into(),
            "session:fresh".into(),
            "--checks".into(),
            checks.display().to_string(),
            "--reality".into(),
            String::new(),
            "--json".into(),
        ];
        let mut out_buf = Vec::new();
        let mut err_buf = Vec::new();
        assert_eq!(
            run_cli(&args, &mut out_buf, &mut err_buf),
            Err(3),
            "empty --reality line must fail exit_review run with RC-18 / GATE-GROUND-01"
        );
        let out_text = String::from_utf8(out_buf).expect("utf8");
        assert!(
            out_text.contains("GATE-GROUND-01") && out_text.contains("RC-18"),
            "expected GATE-GROUND-01 / RC-18 block in exit_review JSON, got: {out_text}"
        );
    }

    #[test]
    fn step12_milestone_times_supported() {
        let root = repo_root();
        verify_step12_milestone_times(
            &root.join("registries/milestones.toml"),
            MilestoneId::M0,
            &[],
        )
        .expect("empty started/exited on committed milestones.toml passes");
    }

    #[test]
    fn demo_cli_without_mcp_fails_step3() {
        let root = repo_root();
        let registry =
            load_verbs_registry(&root.join(VERBS_REGISTRY_PATH)).expect("load verbs.toml");

        // 1. CLI passes and MCP reachable -> clean.
        let ok_runs = vec![DemoCommandRun {
            demo_id: "ns-01".into(),
            command: "frob sim run g1 --tier referee --key demo --json".into(),
            cli_passed: true,
            mcp_reachable: true,
            mcp_error: None,
        }];
        assert!(
            check_demo_cli_and_mcp_reachability(&registry, &ok_runs).is_empty(),
            "CLI+MCP reachable demo must pass step 3"
        );
        let ok_payload = eval_demo_step3_check(&root, Milestone::M0, &ok_runs);
        assert!(ok_payload.blocks.is_empty());

        // 2. AC3: CLI passes, registry exposes `sim.run` (`sim_run`), MCP unreachable -> FAILS.
        let cli_only_runs = vec![DemoCommandRun {
            demo_id: "ns-01".into(),
            command: "frob sim run g1 --tier referee --key demo --json".into(),
            cli_passed: true,
            mcp_reachable: false,
            mcp_error: Some("tool sim_run missing from tools/list".into()),
        }];
        let findings = check_demo_cli_and_mcp_reachability(&registry, &cli_only_runs);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].verb, "sim.run");
        assert_eq!(findings[0].mcp_tool, "sim_run");
        assert!(findings[0].reason.contains(REASON_DEMO_MCP_UNREACHABLE));

        // Propagates into ExitRecord verdict as `not exited`.
        let step3_payload = eval_demo_step3_check(&root, Milestone::M0, &cli_only_runs);
        let rec = ExitRecord {
            schema: EXIT_RECORD_SCHEMA.into(),
            milestone: Milestone::M0,
            commit: "abc".into(),
            reviewer_session: "session:fresh".into(),
            implementer_sessions: vec![],
            reality_line: "reality: no-claim".into(),
            gate_report_digest: format!("blake3:{}", "0".repeat(64)),
            due_parts: vec![],
            attached_checks: vec![AttachedCheckRun {
                id: "demo-step3".into(),
                owner: "N40-05".into(),
                step: 3,
                status: AttachedCheckStatus::Ran(step3_payload),
            }],
            shared_close_reasons: vec![],
            stop_rule_text: "stop if broken".into(),
            stop_rule_reading: "no trigger met".into(),
            beads_opened: vec![],
        };
        assert!(
            rec.verdict().starts_with("not exited:")
                && rec.verdict().contains(REASON_DEMO_MCP_UNREACHABLE),
            "CLI-only demo for MCP-exposed verb must force `not exited`, got: {}",
            rec.verdict()
        );

        // 3. Non-registry helper command does not spuriously demand MCP exposure.
        let helper_runs = vec![DemoCommandRun {
            demo_id: "helper-01".into(),
            command: "scripts/demo/helper.sh --check".into(),
            cli_passed: true,
            mcp_reachable: false,
            mcp_error: None,
        }];
        assert!(check_demo_cli_and_mcp_reachability(&registry, &helper_runs).is_empty());

        // 4. CLI failure fails step 3 regardless of MCP reachability.
        let cli_fail = vec![DemoCommandRun {
            demo_id: "ns-01".into(),
            command: "frob doctor --json".into(),
            cli_passed: false,
            mcp_reachable: true,
            mcp_error: None,
        }];
        let fail_findings = check_demo_cli_and_mcp_reachability(&registry, &cli_fail);
        assert_eq!(fail_findings.len(), 1);
        assert!(fail_findings[0].reason.contains("demo-cli-failed"));

        // 5. Real CLI subcommand `check-demo-step3`: missing run record -> non-zero (`not-run`),
        //    clean record -> empty blocks, unreachable MCP record -> `demo-mcp-unreachable` block.
        let dir_cli = scratch("demo_step3_cli");
        let missing_args = vec![
            "check-demo-step3".into(),
            "M0".into(),
            "--root".into(),
            root.display().to_string(),
            "--runs".into(),
            dir_cli.join("absent.json").display().to_string(),
            "--json".into(),
        ];
        let mut out_buf = Vec::new();
        let mut err_buf = Vec::new();
        assert_eq!(
            run_cli(&missing_args, &mut out_buf, &mut err_buf),
            Err(3),
            "missing demonstration run record must exit non-zero (not-run, never a pass)"
        );

        let ok_file = dir_cli.join("ok_runs.json");
        fs::write(
            &ok_file,
            r#"[{"demo_id":"ns-01","command":"frob sim run g1 --tier referee --key demo --json","cli_passed":true,"mcp_reachable":true}]"#,
        )
        .expect("write ok_runs.json");
        let ok_args = vec![
            "check-demo-step3".into(),
            "M0".into(),
            "--root".into(),
            root.display().to_string(),
            "--runs".into(),
            ok_file.display().to_string(),
            "--json".into(),
        ];
        out_buf.clear();
        err_buf.clear();
        assert!(
            run_cli(&ok_args, &mut out_buf, &mut err_buf).is_ok(),
            "clean demo runs record must succeed"
        );
        let ok_parsed = AttachedCheckPayload::parse_json(
            std::str::from_utf8(&out_buf).expect("utf8"),
            "demo-step3",
        )
        .expect("parse clean payload");
        assert!(ok_parsed.blocks.is_empty());

        let bad_file = dir_cli.join("bad_runs.json");
        fs::write(
            &bad_file,
            r#"[{"demo_id":"ns-01","command":"frob sim run g1 --tier referee --key demo --json","cli_passed":true,"mcp_reachable":false,"mcp_error":"tool sim_run missing"}]"#,
        )
        .expect("write bad_runs.json");
        let bad_args = vec![
            "check-demo-step3".into(),
            "M0".into(),
            "--root".into(),
            root.display().to_string(),
            "--runs".into(),
            bad_file.display().to_string(),
            "--json".into(),
        ];
        out_buf.clear();
        err_buf.clear();
        assert!(
            run_cli(&bad_args, &mut out_buf, &mut err_buf).is_ok(),
            "attached check exits 0 and reports block when demo MCP is unreachable"
        );
        let bad_parsed = AttachedCheckPayload::parse_json(
            std::str::from_utf8(&out_buf).expect("utf8"),
            "demo-step3",
        )
        .expect("parse blocking payload");
        assert!(
            bad_parsed
                .blocks
                .iter()
                .any(|b| b.id == "ns-01:sim.run" && b.reason.contains(REASON_DEMO_MCP_UNREACHABLE)),
            "expected demo-mcp-unreachable block for ns-01:sim.run, got: {:?}",
            bad_parsed.blocks
        );

        // 6. Verify real protocol checklist tables pass `verify_exit_protocol_tables` and dropping
        //    any entry from requirements, steps, or Disposition::ALL fails.
        assert!(
            verify_exit_protocol_tables(
                &EXIT_REQUIREMENTS,
                &EXIT_PROCEDURE_STEPS,
                &Disposition::ALL
            )
            .is_ok()
        );
        assert!(
            verify_exit_protocol_tables(
                &EXIT_REQUIREMENTS[..4],
                &EXIT_PROCEDURE_STEPS,
                &Disposition::ALL
            )
            .is_err()
        );
        assert!(
            verify_exit_protocol_tables(
                &EXIT_REQUIREMENTS,
                &EXIT_PROCEDURE_STEPS[..11],
                &Disposition::ALL
            )
            .is_err()
        );
        assert!(
            verify_exit_protocol_tables(
                &EXIT_REQUIREMENTS,
                &EXIT_PROCEDURE_STEPS,
                &Disposition::ALL[..5]
            )
            .is_err()
        );
    }

    #[test]
    fn step12_derives_and_writes_supported_milestone_times() {
        assert_eq!(format_unix_utc_iso8601(0), "1970-01-01T00:00:00Z");
        assert_eq!(
            format_unix_utc_iso8601(1_766_400_000),
            "2025-12-22T10:40:00Z"
        );

        let root = repo_root();
        let dir = scratch("step12_git_times");
        fs::create_dir_all(dir.join(".beads")).expect("mkdir .beads");
        fs::create_dir_all(dir.join("registries")).expect("mkdir registries");
        fs::create_dir_all(dir.join("docs/delivery/exits/M0")).expect("mkdir exits/M0");
        fs::copy(root.join(MILESTONES_PATH), dir.join(MILESTONES_PATH)).expect("copy milestones");

        let git = |args: &[&str], date: &str| -> String {
            let out = Command::new("git")
                .current_dir(&dir)
                .env("GIT_AUTHOR_NAME", "Test")
                .env("GIT_AUTHOR_EMAIL", "test@example.com")
                .env("GIT_COMMITTER_NAME", "Test")
                .env("GIT_COMMITTER_EMAIL", "test@example.com")
                .env("GIT_AUTHOR_DATE", date)
                .env("GIT_COMMITTER_DATE", date)
                .args(["-c", "commit.gpgsign=false"])
                .args(args)
                .output()
                .expect("run git");
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).trim().to_owned()
        };

        git(&["init", "-q", "-b", "main"], "2026-11-24T00:00:00Z");

        // Commit 1: m0 bead still open (must NOT be selected as started).
        fs::write(
            dir.join(".beads/issues.jsonl"),
            "{\"id\":\"frob-m0-a\",\"status\":\"open\",\"labels\":[\"m0\"]}\n",
        )
        .expect("write c1");
        git(
            &["add", ".beads/issues.jsonl", "registries/milestones.toml"],
            "2026-11-24T01:00:00Z",
        );
        git(&["commit", "-q", "-m", "open m0"], "2026-11-24T01:00:00Z");

        // Commit 2: first commit where an m0 bead moves to in_progress -> MUST be selected.
        fs::write(
            dir.join(".beads/issues.jsonl"),
            "{\"id\":\"frob-m0-a\",\"status\":\"in_progress\",\"labels\":[\"m0\"]}\n",
        )
        .expect("write c2");
        git(&["add", ".beads/issues.jsonl"], "2026-11-25T12:30:00Z");
        git(&["commit", "-q", "-m", "start m0"], "2026-11-25T12:30:00Z");
        let start_sha = git(&["rev-parse", "HEAD"], "2026-11-25T12:30:00Z");

        // Commit 3: later in_progress bead + EXIT.md record.
        fs::write(
            dir.join(".beads/issues.jsonl"),
            "{\"id\":\"frob-m0-a\",\"status\":\"closed\",\"labels\":[\"m0\"]}\n{\"id\":\"frob-m0-b\",\"status\":\"in_progress\",\"labels\":[\"m0\"]}\n",
        )
        .expect("write c3");
        fs::write(
            dir.join("docs/delivery/exits/M0/EXIT.md"),
            "# M0 Exit Record\n",
        )
        .expect("write exit md");
        git(
            &[
                "add",
                ".beads/issues.jsonl",
                "docs/delivery/exits/M0/EXIT.md",
            ],
            "2026-12-08T18:00:00Z",
        );
        git(&["commit", "-q", "-m", "m0 exit"], "2026-12-08T18:00:00Z");
        let exit_sha = git(&["rev-parse", "HEAD"], "2026-12-08T18:00:00Z");

        let started_ev = derive_milestone_started_from_git(&dir, MilestoneId::M0)
            .expect("derive started")
            .expect("started event found");
        assert_eq!(
            started_ev,
            MilestoneEvent::InProgress {
                milestone: MilestoneId::M0,
                bead: "frob-m0-a".into(),
                commit: start_sha.clone(),
                utc_ts: "2026-11-25T12:30:00Z".into(),
            }
        );

        let exit_ev = MilestoneEvent::ExitRecord {
            milestone: MilestoneId::M0,
            path: "docs/delivery/exits/M0/EXIT.md".into(),
            commit: exit_sha.clone(),
            utc_ts: "2026-12-08T18:00:00Z".into(),
        };

        let ms_file = dir.join(MILESTONES_PATH);
        let updated_reg =
            apply_step12_milestone_times(&ms_file, MilestoneId::M0, &started_ev, &exit_ev)
                .expect("apply_step12_milestone_times must succeed and pass times_supported");
        assert_eq!(
            updated_reg.row(MilestoneId::M0).started,
            format!("{start_sha} 2026-11-25T12:30:00Z")
        );
        assert_eq!(
            updated_reg.row(MilestoneId::M0).exited,
            format!("{exit_sha} 2026-12-08T18:00:00Z")
        );
        assert_eq!(
            updated_reg.row(MilestoneId::M0).exit_record,
            "docs/delivery/exits/M0/EXIT.md"
        );
        verify_step12_milestone_times(&ms_file, MilestoneId::M0, &[started_ev.clone(), exit_ev])
            .expect("persisted milestones.toml passes times_supported");

        // Negative control (RC-21): unsupported timestamp must be rejected by times_supported.
        let fake_exit = MilestoneEvent::ExitRecord {
            milestone: MilestoneId::M0,
            path: "docs/delivery/exits/M0/EXIT.md".into(),
            commit: exit_sha,
            utc_ts: "2026-12-09T00:00:00Z".into(),
        };
        let err =
            verify_step12_milestone_times(&ms_file, MilestoneId::M0, &[started_ev, fake_exit])
                .expect_err("mismatched exit timestamp must fail times_supported");
        assert!(
            err.contains("exit-time-unsupported"),
            "expected exit-time-unsupported, got: {err}"
        );
    }

    #[test]
    fn register_agreement_attached_at_m1_step5() {
        let root = repo_root();
        let table = ChecksTable::load(&root.join("scripts/exit/checks.toml"))
            .expect("committed scripts/exit/checks.toml must parse cleanly");
        let reg_ag = table
            .checks
            .iter()
            .find(|c| c.id == "register-agreement")
            .expect("register-agreement row present in checks.toml");
        assert_eq!(reg_ag.owner, "N40-09");
        assert_eq!(reg_ag.step, 5);
        assert_eq!(reg_ag.since, Milestone::M1);
        assert_eq!(reg_ag.command, "scripts/exit/register-agreement.sh");

        // Present in M1 exit check list, absent from M0 exit check list.
        assert!(
            !table
                .checks_for_exit(Milestone::M0)
                .iter()
                .any(|c| c.id == "register-agreement")
        );
        assert!(
            table
                .checks_for_exit(Milestone::M1)
                .iter()
                .any(|c| c.id == "register-agreement")
        );
    }
}
