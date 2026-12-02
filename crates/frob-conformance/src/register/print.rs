//! Pure README honest-status table (BD-002, N38b-20, INV-GAUNT-06).
#![deny(unsafe_code)]

use std::collections::BTreeSet;
use std::fmt;

use frob_core::registry::toml::{self, Fields, Spanned, Value};

/// Error returned by status-table generation, README block verification, and
/// registry/schema validation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusTableError {
    pub context: String,
    pub message: String,
}

impl StatusTableError {
    #[must_use]
    pub fn new(context: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            context: context.into(),
            message: message.into(),
        }
    }
}

impl fmt::Display for StatusTableError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.context, self.message)
    }
}

impl std::error::Error for StatusTableError {}

/// The seven closed claim kinds of `frob.gates/1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ClaimKind {
    Proof,
    KnownAnswer,
    Parity,
    Fidelity,
    DesignComparison,
    Reality,
    Performance,
}

impl ClaimKind {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "proof" => Some(Self::Proof),
            "known-answer" => Some(Self::KnownAnswer),
            "parity" => Some(Self::Parity),
            "fidelity" => Some(Self::Fidelity),
            "design-comparison" => Some(Self::DesignComparison),
            "reality" => Some(Self::Reality),
            "performance" => Some(Self::Performance),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Proof => "proof",
            Self::KnownAnswer => "known-answer",
            Self::Parity => "parity",
            Self::Fidelity => "fidelity",
            Self::DesignComparison => "design-comparison",
            Self::Reality => "reality",
            Self::Performance => "performance",
        }
    }
}

/// The seven closed per-part status tokens of `frob.gates/1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PartStatus {
    NotRun,
    Pass,
    Fail,
    Killed,
    Blocked,
    NoClaim,
    Superseded,
}

impl PartStatus {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "not-run" => Some(Self::NotRun),
            "pass" => Some(Self::Pass),
            "fail" => Some(Self::Fail),
            "killed" => Some(Self::Killed),
            "blocked" => Some(Self::Blocked),
            "no-claim" => Some(Self::NoClaim),
            "superseded" => Some(Self::Superseded),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NotRun => "not-run",
            Self::Pass => "pass",
            Self::Fail => "fail",
            Self::Killed => "killed",
            Self::Blocked => "blocked",
            Self::NoClaim => "no-claim",
            Self::Superseded => "superseded",
        }
    }
}

/// Session attribution metadata recorded on a gate part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedMeta {
    pub date: String,
    pub session: String,
    /// Sorted, comma-joined session identifiers of all implementers.
    pub implemented_by: String,
}

/// One milestone-scoped part (`[[gate.part]]`) of a gate row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatePart {
    pub milestone: String,
    pub status: PartStatus,
    pub measured: String,
    pub evidence: Vec<String>,
    pub recorded: RecordedMeta,
    pub kill_gate: Option<String>,
    pub fallback: Option<String>,
    pub open_question: Option<String>,
    pub detail: Option<String>,
}

/// One gate entry (`[[gate]]`) of `registries/gates.toml` (schema `frob.gates/1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GateRow {
    pub id: String,
    pub claim: ClaimKind,
    pub claim_id: String,
    pub section: String,
    pub threshold: String,
    pub milestone: String,
    pub tier: Vec<String>,
    pub controls: Vec<String>,
    pub parts: Vec<GatePart>,
}

/// Parsed `registries/gates.toml` document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GateRegistry {
    pub schema: String,
    pub gates: Vec<GateRow>,
}

impl Default for GateRegistry {
    fn default() -> Self {
        Self {
            schema: "frob.gates/1".to_owned(),
            gates: Vec::new(),
        }
    }
}

fn milestone_rank(m: &str) -> Option<u8> {
    match m {
        "M0" => Some(0),
        "M1" => Some(1),
        "M2" => Some(2),
        "M3" => Some(3),
        "M4" => Some(4),
        "M5" => Some(5),
        "M6" => Some(6),
        "M7" => Some(7),
        "M8" => Some(8),
        _ => None,
    }
}

/// Validate and extract the strings of a TOML array for a registry reader.
pub fn extract_str_list(
    items: &[Spanned<Value>],
    key: &str,
    ctx: &str,
    non_empty_items: bool,
) -> Result<Vec<String>, StatusTableError> {
    let mut out = Vec::with_capacity(items.len());
    for (idx, sp) in items.iter().enumerate() {
        let Some(s) = sp.value.as_str() else {
            return Err(StatusTableError::new(
                ctx,
                format!(
                    "{key}[{idx}] at {}:{}: expected string, found {}",
                    sp.line,
                    sp.column,
                    sp.value.type_name()
                ),
            ));
        };
        if non_empty_items && s.trim().is_empty() {
            return Err(StatusTableError::new(
                ctx,
                format!("{key}[{idx}] must be a non-empty string"),
            ));
        }
        out.push(s.to_owned());
    }
    Ok(out)
}

/// Validate every schema rule on one [`GateRow`] and all of its [`GatePart`]s.
pub fn validate_gate_row(gate: &GateRow) -> Result<(), StatusTableError> {
    let ctx = format!("gate `{}`", gate.id);
    if gate.id.trim().is_empty() {
        return Err(StatusTableError::new("gate", "gate id must be non-empty"));
    }
    if gate.claim_id.trim().is_empty() {
        return Err(StatusTableError::new(&ctx, "claim_id must be non-empty"));
    }
    if gate.section.trim().is_empty() {
        return Err(StatusTableError::new(&ctx, "section must be non-empty"));
    }
    if gate.threshold.trim().is_empty() {
        return Err(StatusTableError::new(&ctx, "threshold must be non-empty"));
    }
    if milestone_rank(&gate.milestone).is_none() {
        return Err(StatusTableError::new(
            &ctx,
            format!("invalid milestone `{}` (expected M0..=M8)", gate.milestone),
        ));
    }
    if gate.tier.is_empty() {
        return Err(StatusTableError::new(&ctx, "tier list must be non-empty"));
    }

    for (idx, part) in gate.parts.iter().enumerate() {
        let pctx = format!("gate `{}` part[{idx}] ({})", gate.id, part.milestone);
        if milestone_rank(&part.milestone).is_none() {
            return Err(StatusTableError::new(
                &pctx,
                format!(
                    "invalid part milestone `{}` (expected M0..=M8)",
                    part.milestone
                ),
            ));
        }

        match part.status {
            PartStatus::Pass => {
                if gate.controls.is_empty() {
                    return Err(StatusTableError::new(
                        &pctx,
                        format!(
                            "status `pass` on gate `{}` is invalid when `controls` is empty",
                            gate.id
                        ),
                    ));
                }
                if part.measured.trim().is_empty() {
                    return Err(StatusTableError::new(
                        &pctx,
                        format!(
                            "status `pass` on gate `{}` is invalid when `measured` is empty",
                            gate.id
                        ),
                    ));
                }
                if part.measured == gate.threshold {
                    return Err(StatusTableError::new(
                        &pctx,
                        "status `pass` requires an actual measurement; `measured` is byte-equal to `threshold`",
                    ));
                }
                let session = part.recorded.session.trim();
                if session.is_empty() {
                    return Err(StatusTableError::new(
                        &pctx,
                        format!(
                            "status `pass` on gate `{}` requires non-empty `recorded.session`",
                            gate.id
                        ),
                    ));
                }
                let self_certified = part
                    .recorded
                    .implemented_by
                    .split(',')
                    .map(str::trim)
                    .any(|imp| !imp.is_empty() && imp == session);
                if self_certified {
                    return Err(StatusTableError::new(
                        &pctx,
                        format!(
                            "self-certified pass refused for gate `{}`: recorded.session `{session}` appears in recorded.implemented_by `{}`",
                            gate.id, part.recorded.implemented_by
                        ),
                    ));
                }
            }
            PartStatus::Killed => {
                let has_pair = part
                    .kill_gate
                    .as_deref()
                    .is_some_and(|s| !s.trim().is_empty())
                    && part
                        .fallback
                        .as_deref()
                        .is_some_and(|s| !s.trim().is_empty());
                let has_detail = part.detail.as_deref().is_some_and(|s| !s.trim().is_empty());
                if !has_pair && !has_detail {
                    return Err(StatusTableError::new(
                        &pctx,
                        format!(
                            "status `killed` on gate `{}` must name the kill gate and fallback (via `kill_gate` + `fallback` or `detail`)",
                            gate.id
                        ),
                    ));
                }
            }
            PartStatus::Blocked => {
                let has_q = part
                    .open_question
                    .as_deref()
                    .is_some_and(|s| !s.trim().is_empty());
                let has_detail = part.detail.as_deref().is_some_and(|s| !s.trim().is_empty());
                if !has_q && !has_detail {
                    return Err(StatusTableError::new(
                        &pctx,
                        format!(
                            "status `blocked` on gate `{}` must name the blocking open question (via `open_question` or `detail`)",
                            gate.id
                        ),
                    ));
                }
            }
            PartStatus::NoClaim => {
                if gate.claim != ClaimKind::Reality {
                    return Err(StatusTableError::new(
                        &pctx,
                        format!(
                            "status `no-claim` on gate `{}` is valid only for `reality` gates, found `{}`",
                            gate.id,
                            gate.claim.as_str()
                        ),
                    ));
                }
            }
            PartStatus::NotRun | PartStatus::Fail | PartStatus::Superseded => {}
        }
    }
    Ok(())
}

/// Parse and validate `registries/gates.toml` using `frob-core::registry::toml`.
pub fn parse_gates_toml(bytes: &[u8]) -> Result<GateRegistry, StatusTableError> {
    let root =
        toml::parse(bytes).map_err(|e| StatusTableError::new("gates.toml", e.to_string()))?;
    let mut rf = Fields::new(root, "gates.toml");
    let schema = rf
        .require_str("schema")
        .map_err(|e| StatusTableError::new("gates.toml", e.to_string()))?;
    let raw_gates_arr = rf
        .opt_array("gate")
        .map_err(|e| StatusTableError::new("gates.toml", e.to_string()))?;
    // These extension tables are validated by the conformance register.
    for field in [
        "retired_ids",
        "amendment",
        "shared_fixture",
        "related_threshold",
        "fallback_exit",
        "variant",
    ] {
        let _ = rf
            .opt_array(field)
            .map_err(|e| StatusTableError::new("gates.toml", e.to_string()))?;
    }
    rf.finish()
        .map_err(|e| StatusTableError::new("gates.toml", e.to_string()))?;

    if schema != "frob.gates/1" {
        return Err(StatusTableError::new(
            "gates.toml",
            format!("unexpected schema `{schema}` (expected `frob.gates/1`)"),
        ));
    }
    let raw_gates = match raw_gates_arr {
        Some(items) => {
            let mut out = Vec::with_capacity(items.len());
            for (idx, sp) in items.into_iter().enumerate() {
                match sp.value {
                    Value::Table(t) => out.push(t),
                    other => {
                        return Err(StatusTableError::new(
                            "gates.toml",
                            format!(
                                "gate[{idx}] at {}:{}: expected table, found {}",
                                sp.line,
                                sp.column,
                                other.type_name()
                            ),
                        ));
                    }
                }
            }
            out
        }
        None => Vec::new(),
    };

    let mut seen_ids = BTreeSet::new();
    let mut gates = Vec::with_capacity(raw_gates.len());

    for (idx, gtbl) in raw_gates.into_iter().enumerate() {
        let ctx = format!("gates.toml:gate[{idx}]");
        let mut gf = Fields::new(gtbl, &ctx);
        let id = gf
            .require_str("id")
            .map_err(|e| StatusTableError::new(&ctx, e.to_string()))?;
        let section = gf
            .require_str("section")
            .map_err(|e| StatusTableError::new(&ctx, e.to_string()))?;
        let kind = gf
            .opt_str("kind")
            .map_err(|e| StatusTableError::new(&ctx, e.to_string()))?;
        if !seen_ids.insert(id.clone()) {
            return Err(gf.fail(StatusTableError::new(
                &ctx,
                format!("duplicate gate id `{id}`"),
            )));
        }
        for field in [
            "consumers",
            "sources",
            "recurring",
            "needs",
            "blocks_exit",
            "foundation",
            "first_needed",
            "trigger",
            "fallback",
            "decided",
            "mode",
            "reads",
            "decision",
            "reread",
            "scope_kind",
        ] {
            let _ = gf.take(field);
        }
        match kind.as_deref() {
            Some("kill") => {
                if id.trim().is_empty() || section.trim().is_empty() {
                    return Err(gf.fail(StatusTableError::new(
                        &ctx,
                        "kill row requires non-empty id and section",
                    )));
                }
                // Kill rows carry decisions, not claims, and have no status table row.
                let _ = gf.take("milestone");
                gf.finish()
                    .map_err(|e| StatusTableError::new(&ctx, e.to_string()))?;
                continue;
            }
            None | Some("admission" | "convergence" | "program") => {}
            Some(other) => {
                return Err(gf.fail(StatusTableError::new(
                    &ctx,
                    format!("unknown gate kind `{other}`"),
                )));
            }
        }
        let claim_s = gf
            .require_str("claim")
            .map_err(|e| StatusTableError::new(&ctx, e.to_string()))?;
        let claim_id = gf
            .require_str("claim_id")
            .map_err(|e| StatusTableError::new(&ctx, e.to_string()))?;
        let threshold = gf
            .require_str("threshold")
            .map_err(|e| StatusTableError::new(&ctx, e.to_string()))?;
        let milestone = gf
            .require_str("milestone")
            .map_err(|e| StatusTableError::new(&ctx, e.to_string()))?;
        let raw_tier = gf
            .require_array("tier")
            .map_err(|e| StatusTableError::new(&ctx, e.to_string()))?;
        let raw_controls = gf
            .require_array("controls")
            .map_err(|e| StatusTableError::new(&ctx, e.to_string()))?;
        let raw_parts_arr = gf
            .opt_array("part")
            .map_err(|e| StatusTableError::new(&ctx, e.to_string()))?;
        gf.finish()
            .map_err(|e| StatusTableError::new(&ctx, e.to_string()))?;

        let claim = ClaimKind::parse(&claim_s).ok_or_else(|| {
            StatusTableError::new(&ctx, format!("gate `{id}` has invalid claim `{claim_s}`"))
        })?;
        let tier = extract_str_list(&raw_tier, "tier", &ctx, true)?;
        let controls = extract_str_list(&raw_controls, "controls", &ctx, true)?;
        let raw_parts = match raw_parts_arr {
            Some(items) => {
                let mut out = Vec::with_capacity(items.len());
                for (pidx, sp) in items.into_iter().enumerate() {
                    match sp.value {
                        Value::Table(t) => out.push(t),
                        other => {
                            return Err(StatusTableError::new(
                                &ctx,
                                format!(
                                    "part[{pidx}] at {}:{}: expected table, found {}",
                                    sp.line,
                                    sp.column,
                                    other.type_name()
                                ),
                            ));
                        }
                    }
                }
                out
            }
            None => Vec::new(),
        };

        let mut parts = Vec::with_capacity(raw_parts.len());
        for (pidx, ptbl) in raw_parts.into_iter().enumerate() {
            let pctx = format!("gates.toml:gate[{id}].part[{pidx}]");
            let mut pf = Fields::new(ptbl, &pctx);
            let pmilestone = pf
                .require_str("milestone")
                .map_err(|e| StatusTableError::new(&pctx, e.to_string()))?;
            let status_s = pf
                .require_str("status")
                .map_err(|e| StatusTableError::new(&pctx, e.to_string()))?;
            let measured = pf
                .require_str("measured")
                .map_err(|e| StatusTableError::new(&pctx, e.to_string()))?;
            let raw_evidence = pf
                .require_array("evidence")
                .map_err(|e| StatusTableError::new(&pctx, e.to_string()))?;
            let rec_tbl = pf
                .require_table("recorded")
                .map_err(|e| StatusTableError::new(&pctx, e.to_string()))?;
            let kill_gate = pf
                .opt_str("kill_gate")
                .map_err(|e| StatusTableError::new(&pctx, e.to_string()))?;
            let fallback = pf
                .opt_str("fallback")
                .map_err(|e| StatusTableError::new(&pctx, e.to_string()))?;
            let open_question = pf
                .opt_str("open_question")
                .map_err(|e| StatusTableError::new(&pctx, e.to_string()))?;
            let detail = pf
                .opt_str("detail")
                .map_err(|e| StatusTableError::new(&pctx, e.to_string()))?;
            for field in [
                "scope",
                "commit",
                "command",
                "receipt",
                "fingerprint",
                "seed",
            ] {
                let _ = pf
                    .opt_str(field)
                    .map_err(|e| StatusTableError::new(&pctx, e.to_string()))?;
            }
            pf.finish()
                .map_err(|e| StatusTableError::new(&pctx, e.to_string()))?;

            let status = PartStatus::parse(&status_s).ok_or_else(|| {
                StatusTableError::new(
                    &pctx,
                    format!("gate `{id}` has invalid part status `{status_s}`"),
                )
            })?;
            let evidence = extract_str_list(&raw_evidence, "evidence", &pctx, true)?;

            let rctx = format!("{pctx}.recorded");
            let mut recf = Fields::new(rec_tbl, &rctx);
            let date = recf
                .require_str("date")
                .map_err(|e| StatusTableError::new(&rctx, e.to_string()))?;
            let session = recf
                .require_str("session")
                .map_err(|e| StatusTableError::new(&rctx, e.to_string()))?;
            let implemented_by = recf
                .require_str("implemented_by")
                .map_err(|e| StatusTableError::new(&rctx, e.to_string()))?;
            recf.finish()
                .map_err(|e| StatusTableError::new(&rctx, e.to_string()))?;

            parts.push(GatePart {
                milestone: pmilestone,
                status,
                measured,
                evidence,
                recorded: RecordedMeta {
                    date,
                    session,
                    implemented_by,
                },
                kill_gate,
                fallback,
                open_question,
                detail,
            });
        }

        let row = GateRow {
            id,
            claim,
            claim_id,
            section,
            threshold,
            milestone,
            tier,
            controls,
            parts,
        };
        validate_gate_row(&row)?;
        gates.push(row);
    }

    Ok(GateRegistry { schema, gates })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PrintedBucket {
    Open,
    Pass,
    Fail,
    Killed,
    Blocked,
    NoClaim,
    Superseded,
}

fn format_recorded(rec: &RecordedMeta) -> String {
    let d = rec.date.trim();
    let s = rec.session.trim();
    match (d.is_empty(), s.is_empty()) {
        (true, true) => "—".to_owned(),
        (false, false) => format!("{d} ({s})"),
        (false, true) => d.to_owned(),
        (true, false) => s.to_owned(),
    }
}

fn escape_md_cell(s: &str) -> String {
    s.replace('|', "\\|").replace('\n', " ").replace('\r', "")
}

fn pad_cell(s: &str, width: usize) -> String {
    let chars = s.chars().count();
    if chars >= width {
        s.to_owned()
    } else {
        let mut out = String::with_capacity(s.len() + (width - chars));
        out.push_str(s);
        for _ in 0..(width - chars) {
            out.push(' ');
        }
        out
    }
}

/// Fallible honest-status table generator (validates every gate before rendering).
///
/// Output is byte-deterministic (determinism class D0): rows sorted by `id`,
/// fixed deterministic column widths, `\n` line endings, and a trailing summary
/// line counting rows by printed status.
pub fn try_status_table(gates: &GateRegistry) -> Result<String, StatusTableError> {
    let mut seen_ids = BTreeSet::new();
    for g in &gates.gates {
        if !seen_ids.insert(g.id.as_str()) {
            return Err(StatusTableError::new(
                "status_table",
                format!("duplicate gate id `{}`", g.id),
            ));
        }
        validate_gate_row(g)?;
    }

    let mut ordered: Vec<&GateRow> = gates.gates.iter().collect();
    ordered.sort_by(|a, b| a.id.as_bytes().cmp(b.id.as_bytes()));

    let mut rows: Vec<[String; 6]> = Vec::with_capacity(ordered.len());
    let mut c_open = 0usize;
    let mut c_pass = 0usize;
    let mut c_fail = 0usize;
    let mut c_killed = 0usize;
    let mut c_blocked = 0usize;
    let mut c_no_claim = 0usize;
    let mut c_superseded = 0usize;

    for gate in ordered {
        let latest_part = gate
            .parts
            .iter()
            .enumerate()
            .max_by_key(|(idx, p)| (milestone_rank(&p.milestone).unwrap_or(0), *idx));

        let (milestone_cell, status_cell, measured_cell, recorded_cell, bucket) = match latest_part
        {
            None => (
                gate.milestone.clone(),
                "open".to_owned(),
                "—".to_owned(),
                "—".to_owned(),
                PrintedBucket::Open,
            ),
            Some((_, part)) => {
                let measured_trim = part.measured.trim();
                match part.status {
                    PartStatus::NotRun => (
                        part.milestone.clone(),
                        "open".to_owned(),
                        "—".to_owned(),
                        "—".to_owned(),
                        PrintedBucket::Open,
                    ),
                    PartStatus::Pass => {
                        if measured_trim.is_empty() {
                            return Err(StatusTableError::new(
                                "status_table",
                                format!(
                                    "gate `{}` has status `pass` with empty `measured`",
                                    gate.id
                                ),
                            ));
                        }
                        (
                            part.milestone.clone(),
                            "pass".to_owned(),
                            measured_trim.to_owned(),
                            format_recorded(&part.recorded),
                            PrintedBucket::Pass,
                        )
                    }
                    PartStatus::Fail => {
                        if measured_trim.is_empty() {
                            (
                                part.milestone.clone(),
                                "open".to_owned(),
                                "—".to_owned(),
                                "—".to_owned(),
                                PrintedBucket::Open,
                            )
                        } else {
                            (
                                part.milestone.clone(),
                                "fail".to_owned(),
                                measured_trim.to_owned(),
                                format_recorded(&part.recorded),
                                PrintedBucket::Fail,
                            )
                        }
                    }
                    PartStatus::Killed => {
                        let label = match (
                            part.kill_gate
                                .as_deref()
                                .map(str::trim)
                                .filter(|s| !s.is_empty()),
                            part.fallback
                                .as_deref()
                                .map(str::trim)
                                .filter(|s| !s.is_empty()),
                        ) {
                            (Some(kg), Some(fb)) => format!("killed ({kg}: {fb})"),
                            _ => {
                                let d = part.detail.as_deref().unwrap_or("").trim();
                                format!("killed ({d})")
                            }
                        };
                        let meas = if measured_trim.is_empty() {
                            "—".to_owned()
                        } else {
                            measured_trim.to_owned()
                        };
                        (
                            part.milestone.clone(),
                            label,
                            meas,
                            format_recorded(&part.recorded),
                            PrintedBucket::Killed,
                        )
                    }
                    PartStatus::Blocked => {
                        let blocker = part
                            .open_question
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .or_else(|| {
                                part.detail
                                    .as_deref()
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                            })
                            .unwrap_or("");
                        let meas = if measured_trim.is_empty() {
                            "—".to_owned()
                        } else {
                            measured_trim.to_owned()
                        };
                        (
                            part.milestone.clone(),
                            format!("blocked ({blocker})"),
                            meas,
                            format_recorded(&part.recorded),
                            PrintedBucket::Blocked,
                        )
                    }
                    PartStatus::NoClaim => {
                        let meas = if measured_trim.is_empty() {
                            "—".to_owned()
                        } else {
                            measured_trim.to_owned()
                        };
                        (
                            part.milestone.clone(),
                            "no-claim".to_owned(),
                            meas,
                            format_recorded(&part.recorded),
                            PrintedBucket::NoClaim,
                        )
                    }
                    PartStatus::Superseded => {
                        let meas = if measured_trim.is_empty() {
                            "—".to_owned()
                        } else {
                            measured_trim.to_owned()
                        };
                        (
                            part.milestone.clone(),
                            "superseded".to_owned(),
                            meas,
                            format_recorded(&part.recorded),
                            PrintedBucket::Superseded,
                        )
                    }
                }
            }
        };

        match bucket {
            PrintedBucket::Open => c_open += 1,
            PrintedBucket::Pass => c_pass += 1,
            PrintedBucket::Fail => c_fail += 1,
            PrintedBucket::Killed => c_killed += 1,
            PrintedBucket::Blocked => c_blocked += 1,
            PrintedBucket::NoClaim => c_no_claim += 1,
            PrintedBucket::Superseded => c_superseded += 1,
        }

        rows.push([
            escape_md_cell(&gate.id),
            escape_md_cell(gate.claim.as_str()),
            escape_md_cell(&milestone_cell),
            escape_md_cell(&status_cell),
            escape_md_cell(&measured_cell),
            escape_md_cell(&recorded_cell),
        ]);
    }

    let headers = [
        "Gate",
        "Claim",
        "Milestone",
        "Status",
        "Measured",
        "Recorded",
    ];
    let mut widths = [16usize, 17, 9, 10, 12, 12];
    for r in &rows {
        for i in 0..6 {
            let len = r[i].chars().count();
            if len > widths[i] {
                widths[i] = len;
            }
        }
    }

    let mut out = String::new();
    out.push('|');
    for i in 0..6 {
        out.push(' ');
        out.push_str(&pad_cell(headers[i], widths[i]));
        out.push_str(" |");
    }
    out.push('\n');

    out.push('|');
    for w in widths {
        out.push(' ');
        for _ in 0..w {
            out.push('-');
        }
        out.push_str(" |");
    }
    out.push('\n');

    for r in &rows {
        out.push('|');
        for i in 0..6 {
            out.push(' ');
            out.push_str(&pad_cell(&r[i], widths[i]));
            out.push_str(" |");
        }
        out.push('\n');
    }

    out.push('\n');
    out.push_str(&format!(
        "Summary: {} gates (open: {c_open}, pass: {c_pass}, fail: {c_fail}, killed: {c_killed}, blocked: {c_blocked}, no-claim: {c_no_claim}, superseded: {c_superseded})\n",
        rows.len()
    ));

    Ok(out)
}

/// Render the honest-status table from a [`GateRegistry`], returning a schema
/// error naming the offending gate row if any invariant is violated.
pub fn status_table(gates: &GateRegistry) -> Result<String, StatusTableError> {
    try_status_table(gates)
}

/// Parse `gates.toml` bytes and render the honest-status table.
pub fn readme_table(bytes: &[u8]) -> Result<String, StatusTableError> {
    let reg = parse_gates_toml(bytes)?;
    try_status_table(&reg)
}

// ---------------------------------------------------------------------------
// Printed gate register (`N40-02`, step 7): `docs/delivery/register/REGISTER.md`.
//
// A pure function of the bytes of `registries/gates.toml`, depending only on `std` and
// `frob-core` so that `xtask check-generated` can regenerate it (N40-01, step 5). Rows are
// grouped into the register's tables (admission, sibling admission, one convergence table per
// subsystem in chapter order, kill, program) and ordered inside each table by the table's
// identifier codes and then by identifier, so the printout does not depend on file order.
// ---------------------------------------------------------------------------

/// Repository-relative path of the printed gate register (`N40-02`).
pub const REGISTER_PRINTOUT_PATH: &str = "docs/delivery/register/REGISTER.md";

/// One `[[gate.part]]` as the printed register reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegisterPart {
    pub milestone: String,
    pub scope: Option<String>,
    pub status: PartStatus,
    pub measured: String,
    pub kill_gate: Option<String>,
    pub fallback: Option<String>,
    pub open_question: Option<String>,
    pub detail: Option<String>,
}

/// The decision fields of a kill row as the printed register reads them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegisterKill {
    pub trigger: String,
    pub fallback: String,
    pub decided: String,
    /// `outcome` of the last decision entry; `None` while the row is undecided.
    pub outcome: Option<String>,
}

/// One `[[gate]]` row as the printed register reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegisterRow {
    pub id: String,
    /// `admission`, `convergence`, `program` or `kill`: explicit, or inferred from the identifier.
    pub kind: String,
    /// `None` only on kill rows.
    pub claim: Option<ClaimKind>,
    pub section: String,
    pub consumers: Vec<String>,
    pub threshold: String,
    pub milestone: String,
    pub recurring: bool,
    pub import_lane: bool,
    pub blocks_exit: bool,
    pub parts: Vec<RegisterPart>,
    /// `Some` only on kill rows.
    pub kill: Option<RegisterKill>,
}

/// The rows of `registries/gates.toml`, in file order, as the printed register reads them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RegisterView {
    pub rows: Vec<RegisterRow>,
}

/// Convergence tables of the register in chapter order: title and the gate codes they hold.
const PRINT_CONVERGENCE_TABLES: &[(&str, &[&str])] = &[
    ("Lemma (§12)", &["LEMMA"]),
    ("Marrow (§13)", &["MARROW"]),
    ("Skeleton (§14)", &["SKEL"]),
    ("Sinew (§15)", &["SINEW"]),
    ("Kinesis and the fidelity ledger (§16)", &["KIN", "FID"]),
    ("Phylum (§17)", &["PHYLUM"]),
    ("Traction (§18)", &["TRAC"]),
    ("Habitat (§19)", &["HAB"]),
    ("Sensorium (§20)", &["SENS"]),
    (
        "Spark, numerics and the performance program (§21, §35, §36)",
        &["SPARK"],
    ),
    (
        "Reflex, with gaits and shields (§22)",
        &["REFLEX", "GAIT", "SHIELD"],
    ),
    ("Cortex (§23)", &["CORTEX"]),
    ("Arena and qualification (§24)", &["ARENA", "QUAL"]),
    ("Augur (§25)", &["AUGUR"]),
    ("Nemesis (§26)", &["NEMESIS"]),
    ("Autopsy (§27)", &["AUTOPSY"]),
    ("Atelier (§28)", &["ATEL"]),
    ("Chronicle (§29)", &["CHRON"]),
    ("Ground (§30)", &["GROUND"]),
    ("Foundry (§31)", &["FOUNDRY"]),
    ("Tether (§32)", &["TETHER"]),
    ("Safety, security and privacy (§37)", &["SAFE"]),
    ("Workspace (§34)", &["WS"]),
    ("Verification program (§38)", &["GAUNT"]),
];

/// Foundation order of the admission tables (§40.2).
const PRINT_ADMISSION_CODES: &[&str] = &[
    "TOOLCHAIN",
    "FSIM",
    "ASUP",
    "FSQL",
    "FT",
    "CUDA",
    "FSYM",
    "FLN",
    "FMCP",
    "FNP",
    "FTUI",
    "F3D",
    "FDGR",
    "FJAX",
    "FTX",
];

/// Program-gate order (§40.5): the schedule gate, then the ten-fold gates.
const PRINT_PROGRAM_CODES: &[&str] = &["PROG", "TENFOLD"];

const GATE_TABLE_HEADER: &str = "| Gate | Claim | Earliest | Parts | Status | Threshold, in brief | Defined in |\n|---|---|---|---|---|---|---|\n";

fn view_str<'a>(
    tbl: &'a toml::Table,
    key: &str,
    ctx: &str,
) -> Result<Option<&'a str>, StatusTableError> {
    match tbl.get(key) {
        None => Ok(None),
        Some(Value::Str(s)) => Ok(Some(s.as_str())),
        Some(other) => Err(StatusTableError::new(
            ctx,
            format!("`{key}` expected string, found {}", other.type_name()),
        )),
    }
}

fn view_bool(tbl: &toml::Table, key: &str, ctx: &str) -> Result<Option<bool>, StatusTableError> {
    match tbl.get(key) {
        None => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(other) => Err(StatusTableError::new(
            ctx,
            format!("`{key}` expected boolean, found {}", other.type_name()),
        )),
    }
}

fn view_opt_string(
    tbl: &toml::Table,
    key: &str,
    ctx: &str,
) -> Result<Option<String>, StatusTableError> {
    Ok(view_str(tbl, key, ctx)?.map(str::to_owned))
}

fn inferred_kind(id: &str) -> &'static str {
    if id.starts_with("INT-") {
        "admission"
    } else if id.starts_with("KILL-") {
        "kill"
    } else if id.starts_with("PROG-") {
        "program"
    } else {
        "convergence"
    }
}

fn last_decision_outcome(decision: Option<&Value>) -> Option<String> {
    let tbl = match decision? {
        Value::Table(t) => t,
        Value::Array(items) => items.last()?.value.as_table()?,
        _ => return None,
    };
    tbl.get("outcome")
        .and_then(Value::as_str)
        .map(str::to_owned)
}

fn parse_view_part(
    psp: &Spanned<Value>,
    ctx: &str,
    pidx: usize,
) -> Result<RegisterPart, StatusTableError> {
    let pctx = format!("{ctx}.part[{pidx}]");
    let Value::Table(ptbl) = &psp.value else {
        return Err(StatusTableError::new(
            &pctx,
            format!("expected table, found {}", psp.value.type_name()),
        ));
    };
    let milestone = view_str(ptbl, "milestone", &pctx)?.unwrap_or("").to_owned();
    if milestone_rank(&milestone).is_none() {
        return Err(StatusTableError::new(
            &pctx,
            format!("invalid part milestone `{milestone}` (expected M0..=M8)"),
        ));
    }
    let status_raw = view_str(ptbl, "status", &pctx)?.unwrap_or("");
    let status = PartStatus::parse(status_raw).ok_or_else(|| {
        StatusTableError::new(&pctx, format!("invalid part status `{status_raw}`"))
    })?;
    Ok(RegisterPart {
        milestone,
        scope: view_opt_string(ptbl, "scope", &pctx)?,
        status,
        measured: view_str(ptbl, "measured", &pctx)?.unwrap_or("").to_owned(),
        kill_gate: view_opt_string(ptbl, "kill_gate", &pctx)?,
        fallback: view_opt_string(ptbl, "fallback", &pctx)?,
        open_question: view_opt_string(ptbl, "open_question", &pctx)?,
        detail: view_opt_string(ptbl, "detail", &pctx)?,
    })
}

/// Read `registries/gates.toml` bytes into the view the printed register needs.
///
/// The reader is lenient about fields it does not print (the register's validator,
/// `register::validate`, is the check of the record); it refuses only what it cannot print:
/// a wrong schema, a row without an identifier, a duplicate identifier, an unknown kind, a
/// claim outside the seven, a milestone outside M0..M8 and an unknown part status.
pub fn parse_register_view(bytes: &[u8]) -> Result<RegisterView, StatusTableError> {
    let root =
        toml::parse(bytes).map_err(|e| StatusTableError::new("gates.toml", e.to_string()))?;
    match root.get("schema") {
        Some(Value::Str(s)) if s == "frob.gates/1" => {}
        Some(Value::Str(s)) => {
            return Err(StatusTableError::new(
                "gates.toml",
                format!("unexpected schema `{s}` (expected `frob.gates/1`)"),
            ));
        }
        _ => {
            return Err(StatusTableError::new(
                "gates.toml",
                "missing string `schema`",
            ));
        }
    }
    let items: &[Spanned<Value>] = match root.get("gate") {
        None => &[],
        Some(Value::Array(items)) => items,
        Some(other) => {
            return Err(StatusTableError::new(
                "gates.toml",
                format!(
                    "`gate` expected array of tables, found {}",
                    other.type_name()
                ),
            ));
        }
    };

    let mut seen = BTreeSet::new();
    let mut rows = Vec::with_capacity(items.len());
    for (idx, sp) in items.iter().enumerate() {
        let ictx = format!("gates.toml:gate[{idx}]");
        let Value::Table(tbl) = &sp.value else {
            return Err(StatusTableError::new(
                &ictx,
                format!("expected table, found {}", sp.value.type_name()),
            ));
        };
        let id = view_str(tbl, "id", &ictx)?
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| StatusTableError::new(&ictx, "missing non-empty `id`"))?
            .to_owned();
        if !seen.insert(id.clone()) {
            return Err(StatusTableError::new(
                &ictx,
                format!("duplicate gate id `{id}`"),
            ));
        }
        let ctx = format!("gates.toml:gate[{id}]");
        let kind = match view_str(tbl, "kind", &ctx)? {
            Some(k @ ("admission" | "convergence" | "program" | "kill")) => k.to_owned(),
            Some(other) => {
                return Err(StatusTableError::new(
                    &ctx,
                    format!("unknown gate kind `{other}`"),
                ));
            }
            None => inferred_kind(&id).to_owned(),
        };
        let section = view_str(tbl, "section", &ctx)?.unwrap_or("").to_owned();
        let consumers = match tbl.get("consumers") {
            None => Vec::new(),
            Some(Value::Array(citems)) => extract_str_list(citems, "consumers", &ctx, true)?,
            Some(other) => {
                return Err(StatusTableError::new(
                    &ctx,
                    format!(
                        "`consumers` expected array of strings, found {}",
                        other.type_name()
                    ),
                ));
            }
        };

        if kind == "kill" {
            let decided = match view_str(tbl, "decided", &ctx)? {
                Some(d) => d.to_owned(),
                None => view_str(tbl, "milestone", &ctx)?.unwrap_or("").to_owned(),
            };
            let kill = RegisterKill {
                trigger: view_str(tbl, "trigger", &ctx)?.unwrap_or("").to_owned(),
                fallback: view_str(tbl, "fallback", &ctx)?.unwrap_or("").to_owned(),
                decided: decided.clone(),
                outcome: last_decision_outcome(tbl.get("decision")),
            };
            rows.push(RegisterRow {
                id,
                kind,
                claim: None,
                section,
                consumers,
                threshold: String::new(),
                milestone: decided,
                recurring: false,
                import_lane: false,
                blocks_exit: true,
                parts: Vec::new(),
                kill: Some(kill),
            });
            continue;
        }

        let claim_raw = view_str(tbl, "claim", &ctx)?.unwrap_or("");
        let claim = ClaimKind::parse(claim_raw).ok_or_else(|| {
            StatusTableError::new(&ctx, format!("gate `{id}` has invalid claim `{claim_raw}`"))
        })?;
        let milestone = view_str(tbl, "milestone", &ctx)?.unwrap_or("").to_owned();
        if milestone_rank(&milestone).is_none() {
            return Err(StatusTableError::new(
                &ctx,
                format!("invalid milestone `{milestone}` (expected M0..=M8)"),
            ));
        }
        let parts = match tbl.get("part") {
            None => Vec::new(),
            Some(Value::Array(pitems)) => {
                let mut parts = Vec::with_capacity(pitems.len());
                for (pidx, psp) in pitems.iter().enumerate() {
                    parts.push(parse_view_part(psp, &ctx, pidx)?);
                }
                parts
            }
            Some(other) => {
                return Err(StatusTableError::new(
                    &ctx,
                    format!(
                        "`part` expected array of tables, found {}",
                        other.type_name()
                    ),
                ));
            }
        };
        rows.push(RegisterRow {
            id,
            kind,
            claim: Some(claim),
            section,
            consumers,
            threshold: view_str(tbl, "threshold", &ctx)?.unwrap_or("").to_owned(),
            milestone,
            recurring: view_bool(tbl, "recurring", &ctx)?.unwrap_or(false),
            import_lane: view_str(tbl, "needs", &ctx)? == Some("import-lane"),
            blocks_exit: view_bool(tbl, "blocks_exit", &ctx)?.unwrap_or(true),
            parts,
            kill: None,
        });
    }
    Ok(RegisterView { rows })
}

fn register_parts_count(rows: &[&RegisterRow]) -> usize {
    rows.iter().map(|r| r.parts.len()).sum()
}

fn non_empty_trim(s: Option<&str>) -> Option<&str> {
    s.map(str::trim).filter(|t| !t.is_empty())
}

/// Printed label of one part (the vocabulary of the README status table).
fn register_part_label(part: &RegisterPart) -> String {
    let measured = part.measured.trim();
    match part.status {
        PartStatus::NotRun => "open".to_owned(),
        PartStatus::Pass => "pass".to_owned(),
        PartStatus::Fail if measured.is_empty() => "open".to_owned(),
        PartStatus::Fail => "fail".to_owned(),
        PartStatus::Killed => match (
            non_empty_trim(part.kill_gate.as_deref()),
            non_empty_trim(part.fallback.as_deref()),
        ) {
            (Some(kg), Some(fb)) => format!("killed ({kg}: {fb})"),
            _ => format!("killed ({})", part.detail.as_deref().unwrap_or("").trim()),
        },
        PartStatus::Blocked => {
            let blocker = non_empty_trim(part.open_question.as_deref())
                .or_else(|| non_empty_trim(part.detail.as_deref()))
                .unwrap_or("");
            format!("blocked ({blocker})")
        }
        PartStatus::NoClaim => "no-claim".to_owned(),
        PartStatus::Superseded => "superseded".to_owned(),
    }
}

/// Status bucket of one part, for the summary counts.
fn register_part_bucket(part: &RegisterPart) -> usize {
    match part.status {
        PartStatus::NotRun => 0,
        PartStatus::Pass => 1,
        PartStatus::Fail if part.measured.trim().is_empty() => 0,
        PartStatus::Fail => 2,
        PartStatus::Killed => 3,
        PartStatus::Blocked => 4,
        PartStatus::NoClaim => 5,
        PartStatus::Superseded => 6,
    }
}

const REGISTER_BUCKETS: [&str; 7] = [
    "open",
    "pass",
    "fail",
    "killed",
    "blocked",
    "no-claim",
    "superseded",
];

/// The latest part of a gate: highest milestone, last in file order among equals.
fn latest_register_part(row: &RegisterRow) -> Option<&RegisterPart> {
    row.parts
        .iter()
        .enumerate()
        .max_by_key(|(idx, p)| (milestone_rank(&p.milestone).unwrap_or(0), *idx))
        .map(|(_, p)| p)
}

fn gate_code(id: &str) -> &str {
    id.split('-').nth(1).unwrap_or("")
}

fn ordered_rows<'a>(rows: &[&'a RegisterRow], codes: &[&str]) -> Vec<&'a RegisterRow> {
    let mut out = rows.to_vec();
    out.sort_by(|a, b| {
        let ra = codes
            .iter()
            .position(|c| *c == gate_code(&a.id))
            .unwrap_or(codes.len());
        let rb = codes
            .iter()
            .position(|c| *c == gate_code(&b.id))
            .unwrap_or(codes.len());
        ra.cmp(&rb)
            .then_with(|| a.id.as_bytes().cmp(b.id.as_bytes()))
    });
    out
}

fn push_gate_table(out: &mut String, rows: &[&RegisterRow]) {
    if rows.is_empty() {
        out.push_str("No rows.\n");
        return;
    }
    out.push_str(GATE_TABLE_HEADER);
    for row in rows {
        let mut earliest = row.milestone.clone();
        if row.recurring {
            earliest.push_str(" (recurring: due again at every later exit)");
        }
        if row.import_lane {
            earliest.push_str(" (import lane: due at no exit)");
        }
        let parts = if row.parts.is_empty() {
            "—".to_owned()
        } else {
            row.parts
                .iter()
                .map(|p| match non_empty_trim(p.scope.as_deref()) {
                    Some(scope) => format!("{} ({scope}): {}", p.milestone, register_part_label(p)),
                    None => format!("{}: {}", p.milestone, register_part_label(p)),
                })
                .collect::<Vec<_>>()
                .join("<br>")
        };
        let status =
            latest_register_part(row).map_or_else(|| "open".to_owned(), register_part_label);
        let claim = row.claim.map_or("—", ClaimKind::as_str);
        let defined_in = if row.consumers.is_empty() {
            format!("§{}", row.section)
        } else {
            let comps = row
                .consumers
                .iter()
                .map(|c| {
                    if c.as_bytes().first().is_some_and(u8::is_ascii_digit) {
                        format!("§{c}")
                    } else {
                        c.clone()
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            format!("§{} (complement: {comps})", row.section)
        };
        out.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} | {} |\n",
            escape_md_cell(&row.id),
            escape_md_cell(claim),
            escape_md_cell(&earliest),
            escape_md_cell(&parts),
            escape_md_cell(&status),
            escape_md_cell(&row.threshold),
            escape_md_cell(&defined_in),
        ));
    }
}

/// Render the printed gate register (`docs/delivery/register/REGISTER.md`) from the view.
///
/// Byte-deterministic (D0): `\n` line endings, fixed table order, rows ordered inside each
/// table by identifier code and identifier, so reordering rows in the file changes nothing.
#[must_use]
pub fn print_register(register: &RegisterView) -> String {
    let kill: Vec<&RegisterRow> = register.rows.iter().filter(|r| r.kind == "kill").collect();
    let gates: Vec<&RegisterRow> = register.rows.iter().filter(|r| r.kind != "kill").collect();
    let admission: Vec<&RegisterRow> = gates
        .iter()
        .copied()
        .filter(|r| r.kind == "admission" && r.blocks_exit)
        .collect();
    let siblings: Vec<&RegisterRow> = gates
        .iter()
        .copied()
        .filter(|r| r.kind == "admission" && !r.blocks_exit)
        .collect();
    let convergence: Vec<&RegisterRow> = gates
        .iter()
        .copied()
        .filter(|r| r.kind == "convergence")
        .collect();
    let program: Vec<&RegisterRow> = gates
        .iter()
        .copied()
        .filter(|r| r.kind == "program")
        .collect();

    let admission = ordered_rows(&admission, PRINT_ADMISSION_CODES);
    let siblings = ordered_rows(&siblings, PRINT_ADMISSION_CODES);
    let mut chapter_tables: Vec<(&str, Vec<&RegisterRow>)> = Vec::new();
    for &(title, codes) in PRINT_CONVERGENCE_TABLES {
        let members: Vec<&RegisterRow> = convergence
            .iter()
            .copied()
            .filter(|r| codes.contains(&gate_code(&r.id)))
            .collect();
        chapter_tables.push((title, ordered_rows(&members, codes)));
    }
    let other: Vec<&RegisterRow> = convergence
        .iter()
        .copied()
        .filter(|r| {
            !PRINT_CONVERGENCE_TABLES
                .iter()
                .any(|&(_, codes)| codes.contains(&gate_code(&r.id)))
        })
        .collect();
    let other = ordered_rows(&other, &[]);
    let program = ordered_rows(&program, PRINT_PROGRAM_CODES);
    let mut kill_rows = kill;
    kill_rows.sort_by(|a, b| a.id.as_bytes().cmp(b.id.as_bytes()));

    // Printout order of every non-kill gate (the order of the per-exit lists).
    let mut printed: Vec<&RegisterRow> = Vec::new();
    printed.extend(admission.iter().copied());
    printed.extend(siblings.iter().copied());
    for (_, members) in &chapter_tables {
        printed.extend(members.iter().copied());
    }
    printed.extend(other.iter().copied());
    printed.extend(program.iter().copied());

    let mut out = String::new();
    out.push_str("<!-- @generated by `cargo xtask check-generated` (generator gate-register-printout) from registries/gates.toml; do not edit -->\n");
    out.push_str("# FrankenRobotics gate register\n\n");
    out.push_str("Generated from `registries/gates.toml` (schema `frob.gates/1`) by `register::print::print_register`. Do not edit by hand: change the register and run `cargo xtask check-generated --write`.\n\n");
    out.push_str("Every threshold is a TARGET brief: the full criterion is the defining bead's, and a clause the brief omits is not waived. A gate's status is that of its latest part (`open`: nothing recorded yet). A recurring gate is due again at every exit after its first part. A sibling admission gate and an import-lane gate are never in an exit's due set.\n\n");

    // Summary.
    let all_admission: Vec<&RegisterRow> = gates
        .iter()
        .copied()
        .filter(|r| r.kind == "admission")
        .collect();
    out.push_str("## Summary\n\n| Kind | Gates | Parts |\n|---|---|---|\n");
    out.push_str(&format!(
        "| Admission | {} | {} |\n",
        all_admission.len(),
        register_parts_count(&all_admission)
    ));
    out.push_str(&format!(
        "| Convergence | {} | {} |\n",
        convergence.len(),
        register_parts_count(&convergence)
    ));
    out.push_str(&format!(
        "| Program | {} | {} |\n",
        program.len(),
        register_parts_count(&program)
    ));
    out.push_str(&format!("| Kill | {} | 0 |\n", kill_rows.len()));
    out.push_str(&format!(
        "| All | {} | {} |\n\n",
        register.rows.len(),
        register_parts_count(&gates)
    ));
    let mut buckets = [0usize; 7];
    for row in &gates {
        let b = latest_register_part(row).map_or(0, register_part_bucket);
        buckets[b] += 1;
    }
    let status_line = REGISTER_BUCKETS
        .iter()
        .zip(buckets)
        .map(|(name, n)| format!("{name} {n}"))
        .collect::<Vec<_>>()
        .join(", ");
    out.push_str(&format!("Gate statuses: {status_line}.\n\n"));

    out.push_str("## Admission gates (§40.2)\n\n");
    push_gate_table(&mut out, &admission);
    out.push_str("\n## Sibling admission gates (§33.15)\n\n");
    out.push_str("Foundations off every critical path: each gate is also the pilot of its item, and none blocks a milestone exit.\n\n");
    push_gate_table(&mut out, &siblings);

    out.push_str("\n## Convergence gates by subsystem (§40.3)\n");
    for (title, members) in &chapter_tables {
        out.push_str(&format!("\n### {title}\n\n"));
        push_gate_table(&mut out, members);
    }
    if !other.is_empty() {
        out.push_str("\n### Other convergence gates\n\n");
        push_gate_table(&mut out, &other);
    }

    out.push_str("\n## Kill gates (§40.4)\n\n");
    if kill_rows.is_empty() {
        out.push_str("No kill rows are entered yet.\n");
    } else {
        out.push_str("| Kill gate | Trigger | Fallback | Decided | Decision in force | Defined in |\n|---|---|---|---|---|---|\n");
        for row in &kill_rows {
            let Some(k) = row.kill.as_ref() else {
                continue;
            };
            let decision = k.outcome.as_deref().unwrap_or("not decided");
            out.push_str(&format!(
                "| {} | {} | {} | {} | {} | §{} |\n",
                escape_md_cell(&row.id),
                escape_md_cell(&k.trigger),
                escape_md_cell(&k.fallback),
                escape_md_cell(&k.decided),
                escape_md_cell(decision),
                escape_md_cell(&row.section),
            ));
        }
    }

    out.push_str("\n## Program gates (§40.5)\n\n");
    out.push_str("GATE-PROG-SCHEDULE is the schedule gate (BET-12).\n\n");
    push_gate_table(&mut out, &program);

    out.push_str("\n## Gates by exit (§40.6)\n\n");
    out.push_str("| Exit | Admission parts | Convergence parts | Program parts | All parts |\n|---|---|---|---|---|\n");
    let mut per_exit: Vec<Vec<&RegisterRow>> = vec![Vec::new(); 9];
    let mut totals = [0usize; 4];
    for (m, exit_rows) in (0u8..9).zip(per_exit.iter_mut()) {
        let mut counts = [0usize; 3];
        for row in printed.iter().copied() {
            let n = row
                .parts
                .iter()
                .filter(|p| milestone_rank(&p.milestone) == Some(m))
                .count();
            if n == 0 {
                continue;
            }
            let slot = match row.kind.as_str() {
                "admission" => 0,
                "convergence" => 1,
                _ => 2,
            };
            counts[slot] += n;
            exit_rows.push(row);
        }
        let all = counts[0] + counts[1] + counts[2];
        totals[0] += counts[0];
        totals[1] += counts[1];
        totals[2] += counts[2];
        totals[3] += all;
        out.push_str(&format!(
            "| M{m} | {} | {} | {} | {all} |\n",
            counts[0], counts[1], counts[2]
        ));
    }
    out.push_str(&format!(
        "| All | {} | {} | {} | {} |\n",
        totals[0], totals[1], totals[2], totals[3]
    ));
    for (m, exit_rows) in per_exit.iter().enumerate() {
        out.push_str(&format!("\n### M{m}\n\n"));
        if exit_rows.is_empty() {
            out.push_str("No parts.\n");
            continue;
        }
        let names = exit_rows
            .iter()
            .map(|r| {
                if r.blocks_exit {
                    r.id.clone()
                } else {
                    format!("{} (does not block)", r.id)
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        out.push_str(&names);
        out.push('\n');
    }
    out
}

/// Parse `registries/gates.toml` bytes and render the printed gate register.
pub fn print_register_bytes(bytes: &[u8]) -> Result<String, StatusTableError> {
    Ok(print_register(&parse_register_view(bytes)?))
}

/// First line at which `actual` differs from `expected`: 1-based line number and both lines
/// (`None` past the end of a text). `None` when the texts are byte-identical.
#[must_use]
pub fn first_differing_line(
    expected: &str,
    actual: &str,
) -> Option<(usize, Option<String>, Option<String>)> {
    if expected == actual {
        return None;
    }
    let el: Vec<&str> = expected.split('\n').collect();
    let al: Vec<&str> = actual.split('\n').collect();
    let n = el.len().max(al.len());
    for i in 0..n {
        let e = el.get(i).copied();
        let a = al.get(i).copied();
        if e != a {
            return Some((i + 1, e.map(str::to_owned), a.map(str::to_owned)));
        }
    }
    // Unreachable for different texts split on the same separator; report the end.
    Some((n, None, None))
}
