#![deny(unsafe_code)]

//! Gate-register side of the 37 bets (`N40-31`, §40.5, §4, §43.12, `GATE-GAUNT-10`).
//!
//! Reads the single authoritative bet rows from `crates/frob-conformance/registry/bets.toml`
//! (`N00-28`, `crate::bets`) and keeps NO duplicate `[[bet]]` table in `registries/gates.toml`.
//!
//! Responsibilities:
//! - Compute the gate/kill-gate -> bets reverse index on load (never stored by hand).
//! - Derive each bet's exit state (`not-due`, `untested`, `held`, `falsified`,
//!   `partly-falsified`, `failed-short`, `open`, or per-class map) strictly from two inputs:
//!   `crate::bets::verdict_at` (`N00-28`) and recorded kill/ADR decisions (never computing a
//!   conflicting verdict from gate rows).
//! - Run exit checks (a) no `open` bet at exit (`RC-48`, `failed-bet-undecided`), (b) every
//!   deciding gate and kill gate resolves to `registries/gates.toml` and the kill ledgers,
//!   (c) every gate-to-bet citation resolves in the reverse index (`RC-47`,
//!   `bet-decider-not-listed`), and (d) the README bets table equals `N00-28`'s generator
//!   output with exit states (no second generator).
//! - Enforce negative control `RC-46` (`bet-held-on-not-run`) rejecting any declared `held`
//!   status when `verdict_at` is not `Verdict::Held`.
//!
//! Determinism class D0; zero `unsafe`; library functions print nothing (rule L-7).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;

use frob_core::registry::toml::{self, Value};

use crate::bets::{
    BASE_BET_COUNT, BETS_REGISTRY_PATH, BetRegister, BetRow, EXPECTED_DUE_COUNTS, FailedShortGate,
    GatePartRecord, GateRecord, GateSnapshot, GateStatus, KillRecord, NO_KILL_BET_IDS, Verdict,
    canonical_bet_adr_path, milestone_ord, render_readme_bets_table, split_readme_bets_block,
    status_report, verdict_at,
};
use crate::register::kill::{
    KillOutcome, adr_exists, decisions_in_force_at, effective_fallback_text,
};
use crate::register::ledger;
use crate::register::row::Status;
use crate::register::validate::{GateRow, Register};

/// Negative control `RC-46`: a bet declared `held` while a deciding gate is `not-run` or unverified.
pub const REASON_BET_HELD_ON_NOT_RUN: &str = "bet-held-on-not-run";

/// Negative control `RC-47`: a gate cited as deciding a bet that the bet's row does not list.
pub const REASON_BET_DECIDER_NOT_LISTED: &str = "bet-decider-not-listed";

/// Negative control `RC-48`: a bet with a failed deciding gate and no kill/consequence/ADR decision.
pub const REASON_FAILED_BET_UNDECIDED: &str = "failed-bet-undecided";

/// Identifier-resolution refusal when a bet names an unknown deciding gate.
pub const REASON_BET_DANGLING_GATE: &str = "bet-dangling-gate";

/// Identifier-resolution refusal when a bet names an unknown kill gate.
pub const REASON_BET_DANGLING_KILL: &str = "bet-dangling-kill";

/// Check (d) blocking reason when the README bets table drifts from `N00-28`'s generator.
pub const REASON_BET_README_DRIFT: &str = "bet-readme-drift";

/// Structural refusal when `registries/gates.toml` carries a forbidden `[[bet]]` table.
pub const REASON_BET_ROW_IN_GATES_TOML: &str = "bet-row-in-gates-toml";

/// Multi-kill bets for which a partial kill outcome (`partly-falsified`) is possible (`N40-31` §1).
pub const MULTI_KILL_BET_IDS: &[&str] = &[
    "BET-14", "BET-18", "BET-19", "BET-22", "BET-25", "BET-27", "BET-29", "BET-30", "BET-33",
    "BET-36",
];

/// Post-plan Nexar kill-gate identifiers that live in `registries/gates.toml` outside the 133
/// compiled plan ledger seeds.
pub const NEXAR_BET_KILL_IDS: &[&str] = &["KILL-WM-NATIVE", "KILL-WSP-BRICK"];

/// Complete set of kill-gate identifiers across all seven compiled fallback ledgers
/// (`register::ledger::{foundations, body, mind1, mind2, tenfold, record, late}`).
#[must_use]
pub fn all_ledger_kill_ids() -> BTreeSet<&'static str> {
    let mut ids = BTreeSet::new();
    for group in [
        ledger::foundations::SEEDS,
        ledger::body::SEEDS,
        ledger::mind1::SEEDS,
        ledger::mind2::SEEDS,
        ledger::tenfold::SEEDS,
        ledger::record::SEEDS,
        ledger::late::SEEDS,
    ] {
        for seed in group {
            ids.insert(seed.id);
        }
    }
    ids
}

/// Summary of the recorded decision state on one kill-gate row at an exit.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct KillDecisionSummary {
    pub id: String,
    pub fired: bool,
    pub explicit_not_fired: bool,
    pub fired_scopes: BTreeSet<String>,
    pub not_fired_scopes: BTreeSet<String>,
    pub fallback: String,
    pub adrs: Vec<String>,
}

/// Recorded decision and environment context for evaluating [`bet_status`].
#[derive(Debug, Clone, Default)]
pub struct BetDecisionContext<'a> {
    /// Workspace or scratch root used to check ADR files on disk (`docs/adr/bet-<nn>-<ms>.md`).
    pub root: Option<&'a Path>,
    /// Explicit set of ADR paths known to exist in memory (for pure unit tests without disk I/O).
    pub live_adrs: Option<BTreeSet<String>>,
    /// Per-kill-gate decision state at the queried exit.
    pub kill_decisions: BTreeMap<String, KillDecisionSummary>,
    /// Gates excluded at this exit by an active variant record (`gate_id -> variant reason`).
    pub variant_excluded_gates: BTreeMap<String, String>,
}

impl<'a> BetDecisionContext<'a> {
    /// Build a [`BetDecisionContext`] directly from a parsed [`Register`] at `exit_ms`.
    #[must_use]
    pub fn from_register(
        register: &Register,
        exit_ms: &str,
        root: Option<&'a Path>,
        live_adrs: Option<BTreeSet<String>>,
        variant_excluded_gates: BTreeMap<String, String>,
    ) -> Self {
        let mut kill_decisions = BTreeMap::new();
        for g in &register.gates {
            if !g.is_kill() {
                continue;
            }
            let in_force = decisions_in_force_at(g, register, exit_ms);
            let mut summary = KillDecisionSummary {
                id: g.id.clone(),
                fallback: g.kill.fallback.clone().unwrap_or_default(),
                ..KillDecisionSummary::default()
            };
            for (scope, dec) in in_force {
                if !dec.adr.trim().is_empty() && !summary.adrs.contains(&dec.adr) {
                    summary.adrs.push(dec.adr.clone());
                }
                let scope_name = scope.as_deref().map(str::trim).filter(|s| !s.is_empty());
                match dec.outcome {
                    KillOutcome::Fired => {
                        summary.fired = true;
                        summary.fallback = effective_fallback_text(g, dec);
                        if let Some(s) = scope_name {
                            summary.fired_scopes.insert(s.to_owned());
                            if let Some((_, tail)) = s.split_once(':') {
                                summary.fired_scopes.insert(tail.to_owned());
                            }
                        }
                    }
                    KillOutcome::NotFired => match scope_name {
                        None => summary.explicit_not_fired = true,
                        Some(s) => {
                            summary.not_fired_scopes.insert(s.to_owned());
                            if let Some((_, tail)) = s.split_once(':') {
                                summary.not_fired_scopes.insert(tail.to_owned());
                            }
                        }
                    },
                    KillOutcome::NotReached | KillOutcome::Deferred => {}
                }
            }
            if summary.fired {
                summary.explicit_not_fired = false;
            }
            kill_decisions.insert(g.id.clone(), summary);
        }
        Self {
            root,
            live_adrs,
            kill_decisions,
            variant_excluded_gates,
        }
    }

    /// Build a [`BetDecisionContext`] from a [`GateSnapshot`] (for fixtures driven directly by
    /// `GateSnapshot`), marking fired kills as `fired = true`.
    #[must_use]
    pub fn from_snapshot(snapshot: &GateSnapshot, root: Option<&'a Path>) -> Self {
        let mut kill_decisions = BTreeMap::new();
        for (id, k) in &snapshot.kills {
            kill_decisions.insert(
                id.clone(),
                KillDecisionSummary {
                    id: id.clone(),
                    fired: k.fired || !k.fired_scopes.is_empty(),
                    explicit_not_fired: false,
                    fired_scopes: k.fired_scopes.clone(),
                    not_fired_scopes: BTreeSet::new(),
                    fallback: k.fallback.clone(),
                    adrs: Vec::new(),
                },
            );
        }
        Self {
            root,
            live_adrs: None,
            kill_decisions,
            variant_excluded_gates: BTreeMap::new(),
        }
    }

    /// Mark a kill gate explicitly `not-fired` in a synthetic fixture.
    pub fn set_kill_not_fired(&mut self, kill_id: &str) {
        let entry = self
            .kill_decisions
            .entry(kill_id.to_owned())
            .or_insert_with(|| KillDecisionSummary {
                id: kill_id.to_owned(),
                ..KillDecisionSummary::default()
            });
        entry.fired = false;
        entry.explicit_not_fired = true;
    }

    /// Mark a kill gate explicitly `fired` with optional fallback text and ADR path.
    pub fn set_kill_fired(&mut self, kill_id: &str, fallback: Option<&str>, adr: Option<&str>) {
        let entry = self
            .kill_decisions
            .entry(kill_id.to_owned())
            .or_insert_with(|| KillDecisionSummary {
                id: kill_id.to_owned(),
                ..KillDecisionSummary::default()
            });
        entry.fired = true;
        entry.explicit_not_fired = false;
        if let Some(fb) = fallback {
            entry.fallback = fb.to_owned();
        }
        if let Some(a) = adr
            && !a.trim().is_empty()
            && !entry.adrs.iter().any(|x| x == a)
        {
            entry.adrs.push(a.to_owned());
        }
    }

    /// Resolve whether a bet decision ADR exists on disk or in `live_adrs`, returning the
    /// resolved workspace-relative path if present.
    #[must_use]
    pub fn resolve_bet_decision_adr(&self, bet: &BetRow, exit_ms: &str) -> Option<String> {
        let lower_path = canonical_bet_adr_path(&bet.id, exit_ms);
        let upper_ms_path = format!(
            "docs/adr/{}-{}.md",
            bet.id.to_ascii_lowercase(),
            exit_ms.to_ascii_uppercase()
        );
        let mut candidates = Vec::new();
        if !bet.decision_record.trim().is_empty() {
            candidates.push(bet.decision_record.trim().to_owned());
        }
        candidates.push(upper_ms_path);
        candidates.push(lower_path);

        for cand in candidates {
            if let Some(ref set) = self.live_adrs
                && set.contains(&cand)
            {
                return Some(cand);
            }
            if let Some(root) = self.root
                && adr_exists(root, &cand)
            {
                return Some(cand);
            }
        }
        None
    }
}

/// Convert a parsed [`Register`] into a [`GateSnapshot`] for [`verdict_at`] (`N00-28`).
#[must_use]
pub fn snapshot_from_register(register: &Register, exit_ms: &str) -> GateSnapshot {
    snapshot_from_register_at(
        register,
        exit_ms,
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .as_path(),
        None,
    )
}

/// Read only the cited local receipts below the same root as the gate register.
#[must_use]
pub fn snapshot_from_register_at(
    register: &Register,
    exit_ms: &str,
    root: &Path,
    bets: Option<&BetRegister>,
) -> GateSnapshot {
    let mut snap = GateSnapshot::default();
    for g in &register.gates {
        if g.is_kill() {
            let in_force = decisions_in_force_at(g, register, exit_ms);
            let mut fired = false;
            let mut fired_scopes = BTreeSet::new();
            let mut fallback = g.kill.fallback.clone().unwrap_or_default();
            for (scope, dec) in in_force {
                if dec.outcome == KillOutcome::Fired {
                    fallback = effective_fallback_text(g, dec);
                    match scope.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                        None => fired = true,
                        Some(s) => {
                            fired_scopes.insert(s.to_owned());
                            if let Some((_, tail)) = s.split_once(':') {
                                fired_scopes.insert(tail.to_owned());
                            }
                        }
                    }
                }
            }
            snap.kills.insert(
                g.id.clone(),
                KillRecord {
                    id: g.id.clone(),
                    trigger: g.kill.trigger.clone().unwrap_or_default(),
                    fallback,
                    milestone: g
                        .kill
                        .decided
                        .clone()
                        .or_else(|| g.kill.milestone.clone())
                        .unwrap_or_default(),
                    fired,
                    fired_scopes,
                },
            );
            continue;
        }

        let mut parts = Vec::with_capacity(g.parts.len());
        for p in &g.parts {
            parts.push(GatePartRecord {
                milestone: p.milestone.clone(),
                status: convert_row_status(p.status),
                measured: p.measured.clone(),
                recorded_date: p.recorded.date.clone(),
                recorded_session: p.recorded.session.clone(),
                implemented_by: p.recorded.implemented_by.clone(),
                receipt: p.receipt.clone(),
                ..GatePartRecord::default()
            });
        }
        let default_ms = g
            .parts
            .first()
            .map(|p| p.milestone.clone())
            .unwrap_or_else(|| "M0".to_owned());
        snap.gates.insert(
            g.id.clone(),
            GateRecord {
                id: g.id.clone(),
                claim: g.claim.map_or_else(String::new, |c| c.as_str().to_owned()),
                threshold: g.threshold.clone().unwrap_or_default(),
                milestone: default_ms,
                needs: g.needs.as_str().to_owned(),
                controls: g.controls.clone(),
                parts,
            },
        );
    }
    if let Some(bets) = bets {
        snap.resolve_receipts(root, bets);
    } else {
        match crate::bets::evidence::registry(root) {
            Ok(registry) => snap.resolve_receipts(root, &registry),
            Err(e) => {
                for (id, gate) in &mut snap.gates {
                    for part in &mut gate.parts {
                        part.evidence_error = Some(format!("{id}: {e}"));
                    }
                }
            }
        }
    }
    snap
}

fn convert_row_status(status: Status) -> GateStatus {
    match status {
        Status::NotRun => GateStatus::NotRun,
        Status::Pass => GateStatus::Pass,
        Status::Fail => GateStatus::Fail,
        Status::Killed => GateStatus::Killed,
        Status::Blocked => GateStatus::Blocked,
        Status::NoClaim => GateStatus::NoClaim,
        Status::Superseded => GateStatus::Superseded,
    }
}

/// The seven canonical exit states of a bet (`N40-31` §2), plus per-class map for `HeldInPart`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BetExitState {
    NotDue,
    Untested {
        reason: String,
    },
    Held {
        through: String,
    },
    Falsified {
        fallback: String,
        fired_kills: Vec<String>,
        adr: Option<String>,
    },
    PartlyFalsified {
        fired_kills: Vec<String>,
        not_fired_kills: Vec<String>,
        fallback: String,
    },
    FailedShort {
        gates: Vec<FailedShortGate>,
        adr_path: String,
    },
    Open {
        reason: String,
        detail: String,
    },
    PerClass {
        classes: BTreeMap<String, BetExitState>,
    },
}

impl BetExitState {
    /// Canonical machine-readable state tag matching `N40-31` §2.
    #[must_use]
    pub fn kind_str(&self) -> &'static str {
        match self {
            Self::NotDue => "not-due",
            Self::Untested { .. } => "untested",
            Self::Held { .. } => "held",
            Self::Falsified { .. } => "falsified",
            Self::PartlyFalsified { .. } => "partly-falsified",
            Self::FailedShort { .. } => "failed-short",
            Self::Open { .. } => "open",
            Self::PerClass { classes } => {
                if classes.values().any(Self::is_open) {
                    "open"
                } else if classes
                    .values()
                    .any(|s| matches!(s, Self::Falsified { .. } | Self::PartlyFalsified { .. }))
                    && classes
                        .values()
                        .any(|s| matches!(s, Self::Held { .. } | Self::Untested { .. }))
                {
                    "partly-falsified"
                } else if !classes.is_empty()
                    && classes
                        .values()
                        .all(|s| matches!(s, Self::Falsified { .. }))
                {
                    "falsified"
                } else if !classes.is_empty()
                    && classes.values().all(|s| matches!(s, Self::Held { .. }))
                {
                    "held"
                } else if classes
                    .values()
                    .any(|s| matches!(s, Self::FailedShort { .. }))
                {
                    "failed-short"
                } else {
                    "untested"
                }
            }
        }
    }

    /// True iff this exit state blocks the milestone exit (`N40-31` §2 & §3(a)).
    #[must_use]
    pub fn is_open(&self) -> bool {
        match self {
            Self::Open { .. } => true,
            Self::PerClass { classes } => classes.values().any(Self::is_open),
            _ => false,
        }
    }

    /// True iff this exit state is `held`.
    #[must_use]
    pub fn is_held(&self) -> bool {
        match self {
            Self::Held { .. } => true,
            Self::PerClass { classes } => {
                !classes.is_empty() && classes.values().all(Self::is_held)
            }
            _ => false,
        }
    }

    /// True iff this exit state is `falsified` or `partly-falsified`.
    #[must_use]
    pub fn is_falsified(&self) -> bool {
        match self {
            Self::Falsified { .. } | Self::PartlyFalsified { .. } => true,
            Self::PerClass { classes } => classes.values().any(Self::is_falsified),
            _ => false,
        }
    }

    /// Canonical printed string for the exit report `"Bets"` section and the README `Exit state`
    /// column (`N40-31` §2).
    #[must_use]
    pub fn display_string(&self) -> String {
        match self {
            Self::NotDue => "not-due".to_owned(),
            Self::Untested { reason } => {
                let r = reason.trim();
                if r.is_empty() {
                    "untested".to_owned()
                } else {
                    format!("untested: {r}")
                }
            }
            Self::Held { through } => {
                if through.trim().is_empty() {
                    "held".to_owned()
                } else {
                    format!("held ({through})")
                }
            }
            Self::Falsified {
                fallback,
                fired_kills,
                adr,
            } => {
                let mut extra = Vec::new();
                if !fired_kills.is_empty() {
                    extra.push(format!("kills: {}", fired_kills.join(", ")));
                }
                if !fallback.trim().is_empty() {
                    extra.push(format!("fallback: {}", fallback.trim()));
                }
                if let Some(a) = adr
                    && !a.trim().is_empty()
                {
                    extra.push(format!("adr: {}", a.trim()));
                }
                if extra.is_empty() {
                    "falsified".to_owned()
                } else {
                    format!("falsified ({})", extra.join("; "))
                }
            }
            Self::PartlyFalsified {
                fired_kills,
                not_fired_kills,
                fallback,
            } => {
                let mut parts = Vec::new();
                parts.push(format!("fired: {}", fired_kills.join(", ")));
                if !not_fired_kills.is_empty() {
                    parts.push(format!("not-fired: {}", not_fired_kills.join(", ")));
                }
                if !fallback.trim().is_empty() {
                    parts.push(format!("fallback: {}", fallback.trim()));
                }
                format!("partly-falsified ({})", parts.join("; "))
            }
            Self::FailedShort { gates, adr_path } => {
                if let Some(first) = gates.first() {
                    format!(
                        "failed-short: {} {} (gate threshold {}, falsifier {}) [{}]",
                        first.gate_id,
                        first.measured,
                        first.gate_threshold,
                        first.falsifier_threshold,
                        adr_path
                    )
                } else {
                    format!("failed-short [{adr_path}]")
                }
            }
            Self::Open { reason, detail } => {
                if detail.trim().is_empty() {
                    format!("open ({reason})")
                } else {
                    format!("open ({reason}: {})", detail.trim())
                }
            }
            Self::PerClass { classes } => {
                let rendered: Vec<String> = classes
                    .iter()
                    .map(|(k, v)| format!("{k}: {}", v.display_string()))
                    .collect();
                format!("{} [{}]", self.kind_str(), rendered.join("; "))
            }
        }
    }
}

impl fmt::Display for BetExitState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.display_string())
    }
}

/// Complete exit-state record for one bet row (`N40-31` §4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BetExitRowReport {
    pub bet_id: String,
    pub bet_name: String,
    pub due_at_exit: bool,
    pub deciding_gates: Vec<String>,
    pub kill_gates: Vec<String>,
    pub verdict_kind: String,
    pub verdict_display: String,
    pub exit_state: BetExitState,
    pub exit_state_display: String,
    pub blocks: bool,
    pub blocking_reason: Option<String>,
}

/// Structured finding returned by `N40-31` exit checks and negative controls (`RC-46`..`RC-48`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct BetExitFinding {
    pub bet_id: String,
    pub gate_id: Option<String>,
    pub reason: String,
    pub detail: String,
}

impl fmt::Display for BetExitFinding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.gate_id {
            Some(g) => write!(
                f,
                "reason={} [{} / {}]: {}",
                self.reason, self.bet_id, g, self.detail
            ),
            None => write!(
                f,
                "reason={} [{}]: {}",
                self.reason, self.bet_id, self.detail
            ),
        }
    }
}

/// One citation of a gate as deciding a bet, checked against the generated reverse index
/// (`N40-31` §3(c), `RC-47`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct BetGateCitation {
    pub source: String,
    pub bet_id: String,
    pub gate_id: String,
}

/// Complete `"Bets"` section attached to [`crate::exit::ExitReport`] (`N40-31` §4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BetsExitSection {
    pub milestone: String,
    pub bet_register_digest: String,
    /// Due counts across `M0..=M8` over the 37 base bets (`[2, 3, 7, 20, 14, 3, 1, 2, 1]`).
    pub due_counts: [usize; 9],
    /// Due bets at this exit (including rolling `BET-04` at later exits while open).
    pub due_bets: Vec<BetExitRowReport>,
    /// Exit state string for every bet in `bets.toml` (`bet_id -> display_string`), fed into
    /// `N00-28`'s README table generator.
    pub all_exit_states: BTreeMap<String, String>,
    /// Generated reverse index (`gate_or_kill_id -> sorted BET-* IDs`), stored nowhere by hand.
    pub reverse_index: BTreeMap<String, Vec<String>>,
    /// Any blocking findings from checks (a)–(d).
    pub findings: Vec<BetExitFinding>,
}

/// Compute the reverse index mapping every deciding gate and every kill gate to the sorted,
/// deduplicated list of bets whose rows name it (`N40-31` §1 & §3(c)).
#[must_use]
pub fn build_reverse_index(bets: &BetRegister) -> BTreeMap<String, Vec<String>> {
    let mut index: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for bet in &bets.bets {
        for gid in &bet.deciding_gates {
            index.entry(gid.clone()).or_default().insert(bet.id.clone());
        }
        for kid in &bet.kill_gates {
            index.entry(kid.clone()).or_default().insert(bet.id.clone());
        }
    }
    index
        .into_iter()
        .map(|(k, v)| (k, v.into_iter().collect()))
        .collect()
}

/// Compute the nine-exit due count array `[M0..=M8]` across the 37 base bets (`N40-31` §1,
/// `N40-KA` R-27: `[2, 3, 7, 20, 14, 3, 1, 2, 1]`).
#[must_use]
pub fn due_counts_by_milestone(bets: &BetRegister) -> [usize; 9] {
    let mut out = [0usize; 9];
    for (idx, &(ms, _)) in EXPECTED_DUE_COUNTS.iter().enumerate() {
        out[idx] = bets.due_at(ms).len();
    }
    out
}

/// Check that `registries/gates.toml` holds NO `[[bet]]` table and no `BET-*` gate row
/// (`N40-31` AC2).
pub fn check_no_bet_table_in_gates_toml(gates_bytes: &[u8]) -> Result<(), BetExitFinding> {
    let root = toml::parse(gates_bytes).map_err(|e| BetExitFinding {
        bet_id: "register".to_owned(),
        gate_id: None,
        reason: REASON_BET_ROW_IN_GATES_TOML.to_owned(),
        detail: format!("failed parsing registries/gates.toml: {e}"),
    })?;
    if root.contains_key("bet") || root.contains_key("bets") {
        return Err(BetExitFinding {
            bet_id: "register".to_owned(),
            gate_id: None,
            reason: REASON_BET_ROW_IN_GATES_TOML.to_owned(),
            detail: "registries/gates.toml must hold no `[[bet]]` record; bet rows live exclusively in crates/frob-conformance/registry/bets.toml".to_owned(),
        });
    }
    if let Some(gates) = root.get("gate").and_then(Value::as_array) {
        for sp in gates {
            if let Some(id) = sp
                .value
                .as_table()
                .and_then(|t| t.get("id"))
                .and_then(Value::as_str)
                && id.starts_with("BET-")
            {
                return Err(BetExitFinding {
                    bet_id: id.to_owned(),
                    gate_id: Some(id.to_owned()),
                    reason: REASON_BET_ROW_IN_GATES_TOML.to_owned(),
                    detail: format!(
                        "registries/gates.toml contains forbidden bet row `{id}` inside `[[gate]]`"
                    ),
                });
            }
        }
    }
    Ok(())
}

/// Check (b): every deciding gate named in `bets` resolves to a non-kill row in `register`,
/// and every kill gate resolves to a `kind = "kill"` row in `register` (and, when
/// `check_ledgers` is true, to the compiled kill ledgers for all 37 base bets).
#[must_use]
pub fn check_all_identifiers_resolve(
    bets: &BetRegister,
    register: &Register,
    check_ledgers: bool,
) -> Vec<BetExitFinding> {
    let mut findings = Vec::new();
    let ledger_kills = check_ledgers.then(all_ledger_kill_ids);

    for bet in &bets.bets {
        for gid in &bet.deciding_gates {
            let found = register.get(gid).is_some_and(|g| !g.is_kill());
            if !found {
                findings.push(BetExitFinding {
                    bet_id: bet.id.clone(),
                    gate_id: Some(gid.clone()),
                    reason: REASON_BET_DANGLING_GATE.to_owned(),
                    detail: format!(
                        "bet `{}` deciding gate `{gid}` does not exist as a measured gate in registries/gates.toml",
                        bet.id
                    ),
                });
            }
        }
        for kid in &bet.kill_gates {
            let in_register = register.get(kid).is_some_and(GateRow::is_kill);
            let in_ledger = ledger_kills
                .as_ref()
                .is_none_or(|set| set.contains(kid.as_str()) || !bet.is_base_plan_bet());
            if !in_register || !in_ledger {
                let where_missing = match (in_register, in_ledger) {
                    (false, false) => "neither registries/gates.toml nor the kill ledgers",
                    (false, true) => "registries/gates.toml",
                    (true, false) => "the compiled kill ledgers",
                    (true, true) => unreachable!(),
                };
                findings.push(BetExitFinding {
                    bet_id: bet.id.clone(),
                    gate_id: Some(kid.clone()),
                    reason: REASON_BET_DANGLING_KILL.to_owned(),
                    detail: format!(
                        "bet `{}` kill gate `{kid}` does not resolve in {where_missing}",
                        bet.id
                    ),
                });
            }
        }
    }
    findings
}

/// Check (c) (`RC-47`, `bet-decider-not-listed`): verify that a citation naming `gate_id` as
/// deciding `bet_id` appears in the generated `reverse_index`.
pub fn check_bet_citation(
    reverse_index: &BTreeMap<String, Vec<String>>,
    citation: &BetGateCitation,
) -> Result<(), BetExitFinding> {
    let listed = reverse_index
        .get(&citation.gate_id)
        .is_some_and(|bets| bets.iter().any(|b| b == &citation.bet_id));
    if listed {
        Ok(())
    } else {
        Err(BetExitFinding {
            bet_id: citation.bet_id.clone(),
            gate_id: Some(citation.gate_id.clone()),
            reason: REASON_BET_DECIDER_NOT_LISTED.to_owned(),
            detail: format!(
                "{} cites `{}` as deciding `{}` which is not listed on `{}`'s row in {BETS_REGISTRY_PATH}",
                citation.source, citation.gate_id, citation.bet_id, citation.bet_id
            ),
        })
    }
}

/// Batch check (c) over a slice of citations.
#[must_use]
pub fn check_bet_citations(
    reverse_index: &BTreeMap<String, Vec<String>>,
    citations: &[BetGateCitation],
) -> Vec<BetExitFinding> {
    let mut findings = Vec::new();
    for c in citations {
        if let Err(f) = check_bet_citation(reverse_index, c) {
            findings.push(f);
        }
    }
    findings
}

/// Check whether `bet` has at least one deciding gate with a part due at or before `exit_ms`.
#[must_use]
pub fn has_due_deciding_part(bet: &BetRow, gates: &GateSnapshot, exit_ms: &str) -> bool {
    let Some(cap) = milestone_ord(exit_ms) else {
        return false;
    };
    for gid in &bet.deciding_gates {
        let Some(g) = gates.gates.get(gid) else {
            continue;
        };
        if !g.parts.is_empty() {
            if g.parts
                .iter()
                .any(|p| milestone_ord(&p.milestone).is_some_and(|o| o <= cap))
            {
                return true;
            }
        } else if milestone_ord(&g.milestone).is_some_and(|o| o <= cap) {
            return true;
        }
    }
    // Also honor the bet row's own `milestones` list if a deciding gate is due at `exit_ms`.
    bet.milestones
        .iter()
        .filter_map(|m| milestone_ord(m))
        .any(|o| o <= cap)
}

/// Core exit-state function (`N40-31` §2):
/// `bet_status(bet, gates, ctx, exit_ms) -> BetExitRowReport`.
///
/// Calls `crate::bets::verdict_at(bet, gates, Some(exit_ms))` as its SOLE verdict computation
/// over gate rows, and combines that verdict with recorded kill decisions and bet ADRs in `ctx`.
#[must_use]
pub fn bet_status(
    bet: &BetRow,
    gates: &GateSnapshot,
    ctx: &BetDecisionContext<'_>,
    exit_ms: &str,
) -> BetExitRowReport {
    let v = verdict_at(bet, gates, Some(exit_ms));
    let due_here = is_bet_due_at_exit(bet, exit_ms, ctx);
    let state = map_verdict_to_exit_state(bet, &v, gates, ctx, exit_ms, None);
    let blocks = state.is_open();
    let blocking_reason = blocks.then(|| REASON_FAILED_BET_UNDECIDED.to_owned());
    let exit_state_display = state.display_string();
    BetExitRowReport {
        bet_id: bet.id.clone(),
        bet_name: bet.name.clone(),
        due_at_exit: due_here,
        deciding_gates: bet.deciding_gates.clone(),
        kill_gates: bet.kill_gates.clone(),
        verdict_kind: v.kind_str().to_owned(),
        verdict_display: v.display_string(),
        exit_state: state,
        exit_state_display,
        blocks,
        blocking_reason,
    }
}

/// Convenience wrapper evaluating [`bet_status`] directly against a parsed [`Register`].
#[must_use]
pub fn bet_status_from_register(
    bet: &BetRow,
    register: &Register,
    exit_ms: &str,
    root: Option<&Path>,
    live_adrs: Option<BTreeSet<String>>,
    variant_excluded_gates: BTreeMap<String, String>,
) -> BetExitRowReport {
    let snap = match root {
        Some(path) => snapshot_from_register_at(register, exit_ms, path, None),
        None => snapshot_from_register(register, exit_ms),
    };
    let ctx = BetDecisionContext::from_register(
        register,
        exit_ms,
        root,
        live_adrs,
        variant_excluded_gates,
    );
    bet_status(bet, &snap, &ctx, exit_ms)
}

/// True iff `bet` is due for decision/review at `exit_ms` (its `milestones` include `exit_ms`,
/// or `bet.rolling` is true, its earliest milestone <= `exit_ms`, and its kill gate has not yet
/// fired — e.g. `BET-04` while `KILL-FSIM` is rolling).
#[must_use]
pub fn is_bet_due_at_exit(bet: &BetRow, exit_ms: &str, ctx: &BetDecisionContext<'_>) -> bool {
    if bet.milestones.iter().any(|m| m == exit_ms) {
        return true;
    }
    if bet.rolling
        && let Some(cur) = milestone_ord(exit_ms)
        && bet
            .milestones
            .iter()
            .filter_map(|m| milestone_ord(m))
            .min()
            .is_some_and(|first| cur >= first)
    {
        let already_fired = bet
            .kill_gates
            .iter()
            .any(|k| ctx.kill_decisions.get(k).is_some_and(|d| d.fired));
        return !already_fired;
    }
    false
}

fn map_verdict_to_exit_state(
    bet: &BetRow,
    verdict: &Verdict,
    gates: &GateSnapshot,
    ctx: &BetDecisionContext<'_>,
    exit_ms: &str,
    class_scope: Option<&str>,
) -> BetExitState {
    // Gather recorded kill-gate outcomes for this bet (respecting optional class scope).
    let mut fired_kills = Vec::new();
    let mut explicit_not_fired = Vec::new();
    let mut fired_fallback: Option<String> = None;
    let mut fired_adr: Option<String> = None;

    for kid in &bet.kill_gates {
        let dec = ctx.kill_decisions.get(kid);
        let snap_k = gates.kills.get(kid);
        let is_fired = match class_scope {
            Some(sc) => {
                dec.is_some_and(|d| d.fired || d.fired_scopes.contains(sc))
                    || snap_k.is_some_and(|k| k.fired || k.fired_scopes.contains(sc))
            }
            None => {
                dec.is_some_and(|d| d.fired || !d.fired_scopes.is_empty())
                    || snap_k.is_some_and(|k| k.fired || !k.fired_scopes.is_empty())
            }
        };
        if is_fired {
            fired_kills.push(kid.clone());
            if fired_fallback.is_none() {
                let fb = dec
                    .map(|d| d.fallback.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| {
                        snap_k
                            .map(|k| k.fallback.as_str())
                            .filter(|s| !s.trim().is_empty())
                    });
                if let Some(f) = fb {
                    fired_fallback = Some(f.to_owned());
                }
            }
            if fired_adr.is_none()
                && let Some(a) = dec.and_then(|d| d.adrs.first())
            {
                fired_adr = Some(a.clone());
            }
        } else {
            let is_not_fired = match class_scope {
                Some(sc) => {
                    dec.is_some_and(|d| d.explicit_not_fired || d.not_fired_scopes.contains(sc))
                }
                None => dec.is_some_and(|d| d.explicit_not_fired || !d.not_fired_scopes.is_empty()),
            };
            if is_not_fired {
                explicit_not_fired.push(kid.clone());
            }
        }
    }

    match verdict {
        Verdict::Held { through } => {
            if !fired_kills.is_empty() {
                // Defensive consistency: a fired kill gate prevents `held`.
                let fb = fired_fallback.unwrap_or_else(|| bet.fallback_summary().to_owned());
                if !explicit_not_fired.is_empty() {
                    BetExitState::PartlyFalsified {
                        fired_kills,
                        not_fired_kills: explicit_not_fired,
                        fallback: fb,
                    }
                } else {
                    BetExitState::Falsified {
                        fallback: fb,
                        fired_kills,
                        adr: fired_adr,
                    }
                }
            } else {
                BetExitState::Held {
                    through: through.clone(),
                }
            }
        }

        Verdict::Untested { reason } => {
            if !has_due_deciding_part(bet, gates, exit_ms) {
                return BetExitState::NotDue;
            }
            // Attach variant exclusion reason if any deciding gate was excluded by a variant.
            let variant_reasons: Vec<String> = bet
                .deciding_gates
                .iter()
                .filter_map(|gid| {
                    ctx.variant_excluded_gates
                        .get(gid)
                        .map(|r| format!("{gid}: {r}"))
                })
                .collect();
            let eff_reason = if !reason.trim().is_empty() {
                reason.trim().to_owned()
            } else if !variant_reasons.is_empty() {
                format!("variant excluded ({})", variant_reasons.join("; "))
            } else {
                "deciding gate not-run".to_owned()
            };
            BetExitState::Untested { reason: eff_reason }
        }

        Verdict::Falsified {
            fallback_in_force, ..
        } => {
            if !fired_kills.is_empty() {
                let fb = fired_fallback
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| {
                        (!fallback_in_force.trim().is_empty()).then(|| fallback_in_force.clone())
                    })
                    .unwrap_or_else(|| bet.fallback_summary().to_owned());
                if bet.kill_gates.len() > 1 && !explicit_not_fired.is_empty() {
                    BetExitState::PartlyFalsified {
                        fired_kills,
                        not_fired_kills: explicit_not_fired,
                        fallback: fb,
                    }
                } else {
                    BetExitState::Falsified {
                        fallback: fb,
                        fired_kills,
                        adr: fired_adr,
                    }
                }
            } else if bet.kill_gates.is_empty() {
                // No-kill bet (`BET-08`, `BET-10`, `BET-12`, `BET-21`): written consequence must
                // be applied by an on-file decision ADR before the exit passes.
                if let Some(adr_path) = ctx.resolve_bet_decision_adr(bet, exit_ms) {
                    let fb = if !bet.no_kill_consequence.trim().is_empty() {
                        bet.no_kill_consequence.clone()
                    } else {
                        bet.fallback_summary().to_owned()
                    };
                    BetExitState::Falsified {
                        fallback: fb,
                        fired_kills: Vec::new(),
                        adr: Some(adr_path),
                    }
                } else {
                    BetExitState::Open {
                        reason: REASON_FAILED_BET_UNDECIDED.to_owned(),
                        detail: format!(
                            "no-kill bet `{}` is Falsified without written-consequence ADR on record",
                            bet.id
                        ),
                    }
                }
            } else {
                // Falsified bet with kill gate(s), none of which has fired yet -> `open` (blocks).
                BetExitState::Open {
                    reason: REASON_FAILED_BET_UNDECIDED.to_owned(),
                    detail: format!(
                        "bet `{}` is Falsified with kill gate(s) [{}] undecided",
                        bet.id,
                        bet.kill_gates.join(", ")
                    ),
                }
            }
        }

        Verdict::GateFailedShort { gates: short_gates } => {
            if let Some(adr_path) = ctx.resolve_bet_decision_adr(bet, exit_ms) {
                BetExitState::FailedShort {
                    gates: short_gates.clone(),
                    adr_path,
                }
            } else {
                let gate_ids: Vec<&str> = short_gates.iter().map(|g| g.gate_id.as_str()).collect();
                BetExitState::Open {
                    reason: REASON_FAILED_BET_UNDECIDED.to_owned(),
                    detail: format!(
                        "bet `{}` gate(s) [{}] failed short of falsifier without decision ADR `{}`",
                        bet.id,
                        gate_ids.join(", "),
                        canonical_bet_adr_path(&bet.id, exit_ms)
                    ),
                }
            }
        }

        Verdict::HeldInPart { classes } => {
            // If this is a multi-kill bet with explicit partial kill decisions at top level,
            // map each class through the table.
            let mut mapped = BTreeMap::new();
            for (cname, cverdict) in classes {
                mapped.insert(
                    cname.clone(),
                    map_verdict_to_exit_state(bet, cverdict, gates, ctx, exit_ms, Some(cname)),
                );
            }
            BetExitState::PerClass { classes: mapped }
        }
    }
}

/// Negative control `RC-46` (`bet-held-on-not-run`): audit a declared exit state for `bet`
/// against the authoritative [`verdict_at`] + [`bet_status`]. Refuses any declaration of `held`
/// when the verdict is not `Verdict::Held` (for example, a deciding gate is `not-run` or passed
/// without a caught control).
pub fn audit_declared_bet_status(
    bet: &BetRow,
    declared_state: &str,
    gates: &GateSnapshot,
    ctx: &BetDecisionContext<'_>,
    exit_ms: &str,
) -> Result<(), BetExitFinding> {
    let normalized = declared_state.trim().to_ascii_lowercase();
    let computed = bet_status(bet, gates, ctx, exit_ms);
    if normalized == "held" && !computed.exit_state.is_held() {
        let not_run_gates: Vec<String> = bet
            .deciding_gates
            .iter()
            .filter(|gid| {
                gates
                    .gates
                    .get(*gid)
                    .is_none_or(|g| g.status_at(Some(exit_ms)) != GateStatus::Pass)
            })
            .cloned()
            .collect();
        return Err(BetExitFinding {
            bet_id: bet.id.clone(),
            gate_id: not_run_gates.first().cloned(),
            reason: REASON_BET_HELD_ON_NOT_RUN.to_owned(),
            detail: format!(
                "bet `{}` declared `held` at `{exit_ms}` while verdict is `{}` (computed exit state `{}`; non-passing deciders: [{}])",
                bet.id,
                computed.verdict_display,
                computed.exit_state_display,
                not_run_gates.join(", ")
            ),
        });
    }
    Ok(())
}

/// Check (d) (`readme_table_current`): verify that the README's `<!-- bets:begin -->` ..
/// `<!-- bets:end -->` table equals `N00-28`'s [`render_readme_bets_table`] output for
/// `(bets, gates, exit_ms, exit_states)`. Never adds a second generator.
///
/// Returns `Ok(())` when byte-identical; returns `Err(findings)` naming each bet whose row was
/// edited by hand (or `"README.md"` if header/summary/markers differ).
pub fn check_readme_bets_table(
    readme_text: &str,
    bets: &BetRegister,
    gates: &GateSnapshot,
    exit_ms: &str,
    exit_states: &BTreeMap<String, String>,
    include_exit_state: bool,
) -> Result<(), Vec<BetExitFinding>> {
    let (_, actual_inner, _, _) = match split_readme_bets_block(readme_text) {
        Ok(parts) => parts,
        Err(msg) => {
            return Err(vec![BetExitFinding {
                bet_id: "README.md".to_owned(),
                gate_id: None,
                reason: REASON_BET_README_DRIFT.to_owned(),
                detail: msg,
            }]);
        }
    };

    let rep = status_report(
        bets,
        gates,
        Some(exit_ms),
        include_exit_state.then_some(exit_states),
    );
    let expected_inner = render_readme_bets_table(&rep, include_exit_state);
    if actual_inner == expected_inner {
        return Ok(());
    }

    let mut findings = Vec::new();
    let act_lines: Vec<&str> = actual_inner.lines().collect();
    let exp_lines: Vec<&str> = expected_inner.lines().collect();
    let max_len = act_lines.len().max(exp_lines.len());
    for i in 0..max_len {
        let a = act_lines.get(i).copied().unwrap_or("");
        let e = exp_lines.get(i).copied().unwrap_or("");
        if a != e {
            let bet_id = extract_bet_id_from_md_row(a)
                .or_else(|| extract_bet_id_from_md_row(e))
                .unwrap_or_else(|| "README.md".to_owned());
            findings.push(BetExitFinding {
                bet_id: bet_id.clone(),
                gate_id: None,
                reason: REASON_BET_README_DRIFT.to_owned(),
                detail: format!(
                    "README bets table line {} for `{bet_id}` differs from N00-28 generator output (actual: `{a}`, expected: `{e}`)",
                    i + 1
                ),
            });
        }
    }
    Err(findings)
}

fn extract_bet_id_from_md_row(line: &str) -> Option<String> {
    let trimmed = line.trim();
    let rest = trimmed.strip_prefix('|')?.trim_start();
    let cell = rest.split('|').next()?.trim();
    let unquoted = cell.trim_matches('`').trim();
    unquoted.starts_with("BET-").then(|| unquoted.to_owned())
}

/// Evaluate the complete `"Bets"` exit section and checks (a)–(d) (`N40-31` §3 & §4).
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn evaluate_bets_for_exit(
    bets: &BetRegister,
    register: &Register,
    gates_snapshot: &GateSnapshot,
    ctx: &BetDecisionContext<'_>,
    exit_ms: &str,
    citations: &[BetGateCitation],
    readme_check: Option<(&str, bool)>,
    check_ledgers: bool,
) -> BetsExitSection {
    let reverse_index = build_reverse_index(bets);
    let due_counts = due_counts_by_milestone(bets);
    let mut findings = Vec::new();

    // Check (b): all deciding gates and kill gates resolve.
    findings.extend(check_all_identifiers_resolve(bets, register, check_ledgers));

    // Check (c): every gate-to-bet citation resolves in the reverse index.
    findings.extend(check_bet_citations(&reverse_index, citations));

    // Compute exit state for every bet row; collect due bets and check (a) no `open` bet at exit.
    let mut due_bets = Vec::new();
    let mut all_exit_states = BTreeMap::new();
    for bet in &bets.bets {
        let row_rep = bet_status(bet, gates_snapshot, ctx, exit_ms);
        all_exit_states.insert(bet.id.clone(), row_rep.exit_state_display.clone());
        if row_rep.due_at_exit {
            if row_rep.blocks {
                findings.push(BetExitFinding {
                    bet_id: bet.id.clone(),
                    gate_id: bet.deciding_gates.first().cloned(),
                    reason: REASON_FAILED_BET_UNDECIDED.to_owned(),
                    detail: row_rep.exit_state_display.clone(),
                });
            }
            due_bets.push(row_rep);
        }
    }

    // Check (d): README bets table currency (when README text is provided).
    if let Some((readme_text, include_exit_state)) = readme_check
        && let Err(drift) = check_readme_bets_table(
            readme_text,
            bets,
            gates_snapshot,
            exit_ms,
            &all_exit_states,
            include_exit_state,
        )
    {
        findings.extend(drift);
    }

    findings.sort();
    findings.dedup();

    let bet_register_digest = bets.canonical_digest().unwrap_or_else(|_| {
        "b3:0000000000000000000000000000000000000000000000000000000000000000".to_owned()
    });

    BetsExitSection {
        milestone: exit_ms.to_owned(),
        bet_register_digest,
        due_counts,
        due_bets,
        all_exit_states,
        reverse_index,
        findings,
    }
}

/// Structural invariant helper asserting the 37 base bets and 4 no-kill bets (`N40-31` AC1 & AC3).
#[must_use]
pub fn base_and_no_kill_summary(bets: &BetRegister) -> (usize, Vec<String>) {
    let base = bets.base_37_bets();
    let no_kill: Vec<String> = base
        .iter()
        .filter(|b| b.kill_gates.is_empty())
        .map(|b| b.id.clone())
        .collect();
    (base.len(), no_kill)
}

/// Verify that the 37 base bets have `BASE_BET_COUNT == 37` and exactly `NO_KILL_BET_IDS`
/// (`BET-08`, `BET-10`, `BET-12`, `BET-21`) have no kill gate and carry a non-empty written
/// consequence.
pub fn check_base_bet_invariants(bets: &BetRegister) -> Result<(), String> {
    let (base_count, no_kill) = base_and_no_kill_summary(bets);
    if base_count != BASE_BET_COUNT {
        return Err(format!(
            "expected {BASE_BET_COUNT} base bets, found {base_count}"
        ));
    }
    let expected_no_kill: Vec<String> = NO_KILL_BET_IDS.iter().map(|s| (*s).to_owned()).collect();
    if no_kill != expected_no_kill {
        return Err(format!(
            "expected no-kill bets {expected_no_kill:?}, found {no_kill:?}"
        ));
    }
    for id in &no_kill {
        let row = bets
            .get(id)
            .ok_or_else(|| format!("missing no-kill bet `{id}`"))?;
        if row.no_kill_consequence.trim().is_empty() {
            return Err(format!(
                "no-kill bet `{id}` has empty `no_kill_consequence`"
            ));
        }
    }
    Ok(())
}

// ============================================================================
// Unit tests (`cargo test -p frob-conformance register::bets::`)
// ============================================================================

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::fs;
    use std::path::PathBuf;

    use frob_core::testkit::registry::Controls;

    use crate::bets::{
        BASE_BET_COUNT, BETS_REGISTRY_PATH, BetRegister, ClassObservation, EXPECTED_DUE_COUNTS,
        GATES_REGISTRY_PATH, GatePartRecord, GateSnapshot, GateStatus, NO_KILL_BET_IDS,
        TenfoldStratumVerdict, Verdict, render_readme_bets_table, status_report, verdict_at,
    };
    use crate::exit::{ExitQueryOptions, query_exit_in_memory, render_markdown};
    use crate::register::bets::{
        BetDecisionContext, BetGateCitation, REASON_BET_DECIDER_NOT_LISTED,
        REASON_BET_HELD_ON_NOT_RUN, REASON_BET_README_DRIFT, REASON_BET_ROW_IN_GATES_TOML,
        REASON_FAILED_BET_UNDECIDED, audit_declared_bet_status, bet_status, build_reverse_index,
        check_all_identifiers_resolve, check_base_bet_invariants, check_bet_citation,
        check_no_bet_table_in_gates_toml, check_readme_bets_table, due_counts_by_milestone,
        evaluate_bets_for_exit,
    };
    use crate::register::validate::parse_register_bytes;

    fn repo_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .expect("locate workspace root")
            .to_path_buf()
    }

    fn load_live_bets_and_gates() -> (BetRegister, GateSnapshot, Vec<u8>) {
        let root = repo_root();
        let bets = BetRegister::from_path(&root.join(BETS_REGISTRY_PATH))
            .expect("load crates/frob-conformance/registry/bets.toml");
        let gates_bytes =
            fs::read(root.join(GATES_REGISTRY_PATH)).expect("read registries/gates.toml");
        let snap = GateSnapshot::from_bytes(&gates_bytes).expect("parse GateSnapshot");
        (bets, snap, gates_bytes)
    }

    #[allow(clippy::too_many_arguments)]
    fn set_part(
        snap: &mut GateSnapshot,
        gate_id: &str,
        milestone: &str,
        status: GateStatus,
        controls: Vec<&str>,
        controls_caught: Option<bool>,
        measured: &str,
        measured_values: &[(&str, &str)],
    ) {
        let g = snap
            .gates
            .get_mut(gate_id)
            .unwrap_or_else(|| panic!("gate `{gate_id}` missing from snapshot"));
        g.controls = controls.into_iter().map(ToOwned::to_owned).collect();
        let mut mv = BTreeMap::new();
        for &(k, v) in measured_values {
            mv.insert(k.to_owned(), v.to_owned());
        }
        g.parts = vec![GatePartRecord {
            milestone: milestone.to_owned(),
            status,
            measured: measured.to_owned(),
            recorded_date: "2026-12-16".to_owned(),
            recorded_session: "session:verifier".to_owned(),
            implemented_by: "session:implementer".to_owned(),
            controls_caught,
            measured_values: mv,
            ..GatePartRecord::default()
        }];
    }

    #[test]
    fn thirty_seven_rows() {
        let (bets, _, _) = load_live_bets_and_gates();
        assert_eq!(bets.base_37_bets().len(), BASE_BET_COUNT);
        assert_eq!(BASE_BET_COUNT, 37);
        check_base_bet_invariants(&bets).expect("base bet invariants");
    }

    #[test]
    fn four_without_kill_gate() {
        let (bets, _, _) = load_live_bets_and_gates();
        let no_kill: Vec<&str> = bets
            .base_37_bets()
            .into_iter()
            .filter(|b| b.kill_gates.is_empty())
            .map(|b| b.id.as_str())
            .collect();
        assert_eq!(no_kill, NO_KILL_BET_IDS);
        assert_eq!(no_kill, vec!["BET-08", "BET-10", "BET-12", "BET-21"]);
        for id in no_kill {
            let row = bets.get(id).expect("bet exists");
            assert!(
                !row.no_kill_consequence.trim().is_empty(),
                "{id} must state a written no_kill_consequence"
            );
        }
    }

    #[test]
    fn no_bet_record_in_gate_register() {
        let (_, _, gates_bytes) = load_live_bets_and_gates();
        check_no_bet_table_in_gates_toml(&gates_bytes)
            .expect("registries/gates.toml must hold no [[bet]] table");

        // Negative control: adding a `[[bet]]` table to gates.toml is rejected.
        let mut mutated = String::from_utf8(gates_bytes).expect("utf-8 gates.toml");
        mutated.push_str("\n[[bet]]\nid = \"BET-99\"\n");
        let err = check_no_bet_table_in_gates_toml(mutated.as_bytes())
            .expect_err("forbidden [[bet]] record in gates.toml must fail");
        assert_eq!(err.reason, REASON_BET_ROW_IN_GATES_TOML);
    }

    #[test]
    fn reverse_index_generated() {
        let (bets, _, _) = load_live_bets_and_gates();
        let rev = build_reverse_index(&bets);
        assert_eq!(
            rev.get("GATE-SPARK-04").map(Vec::as_slice),
            Some(&["BET-09".to_owned()][..])
        );
        assert_eq!(
            rev.get("KILL-METAL").map(Vec::as_slice),
            Some(&["BET-09".to_owned()][..])
        );
        assert!(
            rev.get("GATE-TENFOLD-06").is_some_and(
                |v| v.contains(&"BET-13".to_owned()) && v.contains(&"BET-14".to_owned())
            )
        );
        // Valid citation passes check (c).
        check_bet_citation(
            &rev,
            &BetGateCitation {
                source: "report".to_owned(),
                bet_id: "BET-09".to_owned(),
                gate_id: "GATE-SPARK-04".to_owned(),
            },
        )
        .expect("listed decider passes");

        // RC-47 negative control: unlisted gate citation fails with `bet-decider-not-listed`.
        let err = check_bet_citation(
            &rev,
            &BetGateCitation {
                source: "bead:BET-09".to_owned(),
                bet_id: "BET-09".to_owned(),
                gate_id: "GATE-SPARK-01".to_owned(),
            },
        )
        .expect_err("unlisted decider must fail RC-47");
        assert_eq!(err.reason, REASON_BET_DECIDER_NOT_LISTED);
    }

    #[test]
    fn all_identifiers_resolve() {
        let (bets, _, gates_bytes) = load_live_bets_and_gates();
        let register =
            parse_register_bytes(&gates_bytes, GATES_REGISTRY_PATH).expect("parse Register");
        let findings = check_all_identifiers_resolve(&bets, &register, true);
        assert!(
            findings.is_empty(),
            "expected 0 dangling identifiers, got: {findings:#?}"
        );
    }

    #[test]
    fn status_held() {
        let (bets, mut snap, _) = load_live_bets_and_gates();
        let bet09 = bets.get("BET-09").expect("BET-09");
        set_part(
            &mut snap,
            "GATE-SPARK-04",
            "M2",
            GateStatus::Pass,
            vec!["NC-0100"],
            Some(true),
            "0.42",
            &[("metal_throughput_ratio_vs_4090", "0.42")],
        );
        let mut ctx = BetDecisionContext::from_snapshot(&snap, None);
        ctx.set_kill_not_fired("KILL-METAL");

        assert!(matches!(
            verdict_at(bet09, &snap, Some("M2")),
            Verdict::Held { .. }
        ));
        let rep = bet_status(bet09, &snap, &ctx, "M2");
        assert_eq!(rep.exit_state.kind_str(), "held");
        assert!(rep.exit_state.is_held());
        assert!(!rep.blocks);
    }

    #[test]
    fn status_falsified() {
        let (bets, mut snap, _) = load_live_bets_and_gates();
        let bet09 = bets.get("BET-09").expect("BET-09");
        snap.kills.get_mut("KILL-METAL").expect("KILL-METAL").fired = true;
        let mut ctx = BetDecisionContext::from_snapshot(&snap, None);
        ctx.set_kill_fired(
            "KILL-METAL",
            Some("Metal becomes a development and replay tier"),
            Some("docs/adr/ADR-KILL-METAL-M2.md"),
        );

        assert!(matches!(
            verdict_at(bet09, &snap, Some("M2")),
            Verdict::Falsified { .. }
        ));
        let rep = bet_status(bet09, &snap, &ctx, "M2");
        assert_eq!(rep.exit_state.kind_str(), "falsified");
        assert!(
            rep.exit_state_display
                .contains("Metal becomes a development and replay tier"),
            "expected fallback text in display: {}",
            rep.exit_state_display
        );
        assert!(!rep.blocks);
    }

    #[test]
    fn status_partly() {
        let (bets, mut snap, _) = load_live_bets_and_gates();
        let bet29 = bets.get("BET-29").expect("BET-29");
        snap.kills
            .get_mut("KILL-TOPOPT")
            .expect("KILL-TOPOPT")
            .fired = true;
        let mut ctx = BetDecisionContext::from_snapshot(&snap, None);
        ctx.set_kill_fired(
            "KILL-TOPOPT",
            Some("Beam-rung sizing supplies mass and inertia feedback"),
            Some("docs/adr/ADR-KILL-TOPOPT-M5.md"),
        );
        ctx.set_kill_not_fired("KILL-TOLERANCE");
        ctx.set_kill_not_fired("KILL-PACKET");

        let rep = bet_status(bet29, &snap, &ctx, "M5");
        assert_eq!(rep.exit_state.kind_str(), "partly-falsified");
        assert!(rep.exit_state_display.contains("KILL-TOPOPT"));
        assert!(rep.exit_state_display.contains("KILL-TOLERANCE"));
        assert!(rep.exit_state_display.contains("KILL-PACKET"));
        assert!(!rep.blocks);
    }

    #[test]
    fn status_untested_under_variant() {
        let (bets, snap, _) = load_live_bets_and_gates();
        let bet15 = bets.get("BET-15").expect("BET-15");
        let mut ctx = BetDecisionContext::from_snapshot(&snap, None);
        ctx.variant_excluded_gates.insert(
            "GATE-CORTEX-11".to_owned(),
            "no-family-policy variant (no compute envelope)".to_owned(),
        );

        let rep = bet_status(bet15, &snap, &ctx, "M4");
        assert_eq!(rep.exit_state.kind_str(), "untested");
        assert!(
            rep.exit_state_display.contains("no-family-policy"),
            "expected variant reason, got: {}",
            rep.exit_state_display
        );
        assert!(!rep.blocks);
    }

    #[test]
    fn status_open_blocks() {
        let (bets, mut snap, _) = load_live_bets_and_gates();
        let bet06 = bets.get("BET-06").expect("BET-06");
        set_part(
            &mut snap,
            "GATE-REFLEX-02",
            "M3",
            GateStatus::Fail,
            vec!["NC-0200"],
            Some(true),
            "0.72",
            &[],
        );
        snap.gates.get_mut("GATE-REFLEX-02").unwrap().parts[0]
            .class_observations
            .insert(
                "quadruped".to_owned(),
                ClassObservation {
                    measured_values: BTreeMap::from([(
                        "baseline_traverse_fraction".to_owned(),
                        "0.72".to_owned(),
                    )]),
                    ..Default::default()
                },
            );
        let ctx = BetDecisionContext::from_snapshot(&snap, None);
        assert!(matches!(
            verdict_at(bet06, &snap, Some("M3")),
            Verdict::HeldInPart { classes } if classes["quadruped"].is_falsified()
        ));
        let rep = bet_status(bet06, &snap, &ctx, "M3");
        assert_eq!(rep.exit_state.kind_str(), "open");
        assert!(rep.blocks);
        assert_eq!(
            rep.blocking_reason.as_deref(),
            Some(REASON_FAILED_BET_UNDECIDED)
        );
    }

    #[test]
    fn status_failed_short() {
        let (bets, mut snap, _) = load_live_bets_and_gates();
        let bet18 = bets.get("BET-18").expect("BET-18");

        // All other deciding gates of BET-18 pass with caught controls; GATE-PHYLUM-03 fails
        // short at 0.62 (below gate threshold 0.70, above falsifier threshold 0.50).
        set_part(
            &mut snap,
            "GATE-PHYLUM-02",
            "M2",
            GateStatus::Pass,
            vec!["NC-0301"],
            Some(true),
            "0",
            &[("mixed_cohort_digest_mismatches", "0")],
        );
        set_part(
            &mut snap,
            "GATE-SPARK-10",
            "M2",
            GateStatus::Pass,
            vec!["NC-0302"],
            Some(true),
            "4",
            &[("bucket_count_required", "4")],
        );
        set_part(
            &mut snap,
            "GATE-PHYLUM-03",
            "M2",
            GateStatus::Fail,
            vec!["NC-0303"],
            Some(true),
            "0.62",
            &[
                ("incumbent_loss_both_metrics_flag", "0"),
                ("mixed_batch_ratio", "0.62"),
            ],
        );

        let mut ctx = BetDecisionContext::from_snapshot(&snap, None);
        ctx.set_kill_not_fired("KILL-PHYLUM");

        let v1 = verdict_at(bet18, &snap, Some("M2"));
        assert!(
            matches!(v1, Verdict::GateFailedShort { .. }),
            "expected GateFailedShort at 0.62, got {v1:?}"
        );

        // Without docs/adr/bet-18-M2.md -> `open` and blocking.
        let rep_open = bet_status(bet18, &snap, &ctx, "M2");
        assert_eq!(rep_open.exit_state.kind_str(), "open");
        assert!(rep_open.blocks);

        // With docs/adr/bet-18-M2.md on file -> `failed-short`, non-blocking, printed with
        // 0.62 against 0.70 and 0.50 plus the ADR path.
        let mut adrs = BTreeSet::new();
        adrs.insert("docs/adr/bet-18-M2.md".to_owned());
        ctx.live_adrs = Some(adrs);
        let rep_short = bet_status(bet18, &snap, &ctx, "M2");
        assert_eq!(rep_short.exit_state.kind_str(), "failed-short");
        assert!(!rep_short.blocks);
        assert!(
            rep_short.exit_state_display.contains("0.62")
                && rep_short.exit_state_display.contains("0.70")
                && rep_short.exit_state_display.contains("0.50")
                && rep_short
                    .exit_state_display
                    .contains("docs/adr/bet-18-M2.md"),
            "unexpected failed-short display: {}",
            rep_short.exit_state_display
        );

        // Later reading of 0.48 crosses clause (c) (< 0.50) -> verdict Falsified; with
        // KILL-PHYLUM fired -> state `falsified`.
        set_part(
            &mut snap,
            "GATE-PHYLUM-03",
            "M2",
            GateStatus::Fail,
            vec!["NC-0303"],
            Some(true),
            "0.48",
            &[
                ("incumbent_loss_both_metrics_flag", "0"),
                ("mixed_batch_ratio", "0.48"),
            ],
        );
        snap.kills
            .get_mut("KILL-PHYLUM")
            .expect("KILL-PHYLUM")
            .fired = true;
        ctx.set_kill_fired(
            "KILL-PHYLUM",
            Some("Per-family templates become the engine"),
            Some("docs/adr/ADR-KILL-PHYLUM-M2.md"),
        );

        let v2 = verdict_at(bet18, &snap, Some("M2"));
        assert!(
            matches!(v2, Verdict::Falsified { .. }),
            "expected Falsified at 0.48, got {v2:?}"
        );
        let rep_falsified = bet_status(bet18, &snap, &ctx, "M2");
        assert_eq!(rep_falsified.exit_state.kind_str(), "falsified");
        assert!(!rep_falsified.blocks);
    }

    #[test]
    fn bet13_exit_state() {
        let (bets, mut snap, _) = load_live_bets_and_gates();
        let bet13 = bets.get("BET-13").expect("BET-13");
        let mut class_obs = BTreeMap::new();
        for stratum in ["wheeled", "legged-quad", "legged-biped"] {
            let mut mv = BTreeMap::new();
            mv.insert("tenfold_ratio".to_owned(), "6".to_owned());
            class_obs.insert(
                stratum.to_owned(),
                ClassObservation {
                    status: Some(GateStatus::Pass),
                    controls_caught: Some(true),
                    measured_values: mv,
                    tenfold_verdict: Some(TenfoldStratumVerdict::Measured),
                    advantage_not_established: false,
                    fired_kill_gates: Vec::new(),
                },
            );
        }
        let g = snap
            .gates
            .get_mut("GATE-TENFOLD-06")
            .expect("GATE-TENFOLD-06");
        g.controls = vec!["NC-0400".to_owned()];
        g.parts = vec![GatePartRecord {
            milestone: "M3".to_owned(),
            status: GateStatus::Pass,
            measured: "ratio=6".to_owned(),
            recorded_date: "2026-12-16".to_owned(),
            recorded_session: "session:verifier".to_owned(),
            implemented_by: "session:implementer".to_owned(),
            controls_caught: Some(true),
            class_observations: class_obs,
            ..GatePartRecord::default()
        }];
        let ctx = BetDecisionContext::from_snapshot(&snap, None);
        let rep = bet_status(bet13, &snap, &ctx, "M3");
        assert!(!rep.exit_state.is_held(), "ratio 6 must not be held");
        assert!(
            !rep.exit_state.is_falsified(),
            "ratio 6 must not be falsified"
        );
        assert_eq!(rep.exit_state.kind_str(), "untested");
        assert!(!rep.blocks);
    }

    #[test]
    fn bet13_receipt_without_the_tournament_report_cannot_count_zero() {
        let (bets, _, bytes) = load_live_bets_and_gates();
        let mut register = parse_register_bytes(&bytes, GATES_REGISTRY_PATH).expect("load gates");
        let gate = register
            .get_mut("GATE-TENFOLD-07")
            .expect("sealed tournament");
        let part = &mut gate.parts[0];
        part.status = crate::register::row::Status::Pass;
        part.measured = "report digest only".to_owned();
        part.receipt = "synthetic-receipt".to_owned();
        let snap = super::snapshot_from_register(&register, "M7");
        let v = verdict_at(bets.get("BET-13").expect("BET-13"), &snap, Some("M7"));
        assert!(
            matches!(&v, Verdict::Untested { reason } if reason.contains("GATE-TENFOLD-07")),
            "{v:?}"
        );
    }

    #[test]
    fn exit_state_follows_verdict() {
        let (bets, snap_base, _) = load_live_bets_and_gates();

        // 1. `not-due`: BET-11 (due M5) evaluated at M0.
        let bet11 = bets.get("BET-11").expect("BET-11");
        let ctx0 = BetDecisionContext::from_snapshot(&snap_base, None);
        let r_not_due = bet_status(bet11, &snap_base, &ctx0, "M0");
        assert!(matches!(
            verdict_at(bet11, &snap_base, Some("M0")),
            Verdict::Untested { .. }
        ));
        assert_eq!(r_not_due.exit_state.kind_str(), "not-due");

        // 2. `untested`: BET-09 at M2 with GATE-SPARK-04 not-run.
        let bet09 = bets.get("BET-09").expect("BET-09");
        let r_untested = bet_status(bet09, &snap_base, &ctx0, "M2");
        assert_eq!(r_untested.exit_state.kind_str(), "untested");

        // 3. `held`: BET-09 pass with caught control and KILL-METAL not-fired.
        let mut snap_held = snap_base.clone();
        set_part(
            &mut snap_held,
            "GATE-SPARK-04",
            "M2",
            GateStatus::Pass,
            vec!["NC-0100"],
            Some(true),
            "0.40",
            &[("metal_throughput_ratio_vs_4090", "0.40")],
        );
        let mut ctx_held = BetDecisionContext::from_snapshot(&snap_held, None);
        ctx_held.set_kill_not_fired("KILL-METAL");
        assert_eq!(
            bet_status(bet09, &snap_held, &ctx_held, "M2")
                .exit_state
                .kind_str(),
            "held"
        );

        // 4. `falsified`: KILL-METAL fired.
        let mut snap_f = snap_base.clone();
        snap_f
            .kills
            .get_mut("KILL-METAL")
            .expect("KILL-METAL")
            .fired = true;
        let ctx_f = BetDecisionContext::from_snapshot(&snap_f, None);
        assert_eq!(
            bet_status(bet09, &snap_f, &ctx_f, "M2")
                .exit_state
                .kind_str(),
            "falsified"
        );

        // 5. `partly-falsified`: BET-29 with KILL-TOPOPT fired and others not-fired.
        let bet29 = bets.get("BET-29").expect("BET-29");
        let mut snap_p = snap_base.clone();
        snap_p
            .kills
            .get_mut("KILL-TOPOPT")
            .expect("KILL-TOPOPT")
            .fired = true;
        let mut ctx_p = BetDecisionContext::from_snapshot(&snap_p, None);
        ctx_p.set_kill_not_fired("KILL-TOLERANCE");
        ctx_p.set_kill_not_fired("KILL-PACKET");
        assert_eq!(
            bet_status(bet29, &snap_p, &ctx_p, "M5")
                .exit_state
                .kind_str(),
            "partly-falsified"
        );

        // 6. `failed-short`: BET-18 at 0.62 with ADR present.
        let bet18 = bets.get("BET-18").expect("BET-18");
        let mut snap_fs = snap_base.clone();
        set_part(
            &mut snap_fs,
            "GATE-PHYLUM-02",
            "M2",
            GateStatus::Pass,
            vec!["NC-0301"],
            Some(true),
            "0",
            &[("mixed_cohort_digest_mismatches", "0")],
        );
        set_part(
            &mut snap_fs,
            "GATE-SPARK-10",
            "M2",
            GateStatus::Pass,
            vec!["NC-0302"],
            Some(true),
            "4",
            &[("bucket_count_required", "4")],
        );
        set_part(
            &mut snap_fs,
            "GATE-PHYLUM-03",
            "M2",
            GateStatus::Fail,
            vec!["NC-0303"],
            Some(true),
            "0.62",
            &[
                ("incumbent_loss_both_metrics_flag", "0"),
                ("mixed_batch_ratio", "0.62"),
            ],
        );
        let mut ctx_fs = BetDecisionContext::from_snapshot(&snap_fs, None);
        let mut adrs = BTreeSet::new();
        adrs.insert("docs/adr/bet-18-m2.md".to_owned());
        ctx_fs.live_adrs = Some(adrs);
        assert_eq!(
            bet_status(bet18, &snap_fs, &ctx_fs, "M2")
                .exit_state
                .kind_str(),
            "failed-short"
        );

        // 7a. Earlier-rule difference #1: deciding gate `fail` crossing falsifier with NO kill
        //     decision -> verdict `Falsified`, exit state `open` (never silently `falsified`).
        let mut snap_open = snap_base.clone();
        set_part(
            &mut snap_open,
            "GATE-SPARK-04",
            "M2",
            GateStatus::Fail,
            vec!["NC-0100"],
            Some(true),
            "0.18",
            &[("metal_throughput_ratio_vs_4090", "0.18")],
        );
        let ctx_open = BetDecisionContext::from_snapshot(&snap_open, None);
        assert!(matches!(
            verdict_at(bet09, &snap_open, Some("M2")),
            Verdict::Falsified { .. }
        ));
        let r_open = bet_status(bet09, &snap_open, &ctx_open, "M2");
        assert_eq!(r_open.exit_state.kind_str(), "open");
        assert!(r_open.blocks);

        // 7b. Earlier-rule difference #2: gate `pass` with `controls = []` -> verdict NOT Held,
        //     exit state `untested` (never `held`), and RC-46 refuses a declared `held`.
        let mut snap_no_ctrl = snap_base.clone();
        set_part(
            &mut snap_no_ctrl,
            "GATE-SPARK-04",
            "M2",
            GateStatus::Pass,
            vec![],
            None,
            "0.42",
            &[("metal_throughput_ratio_vs_4090", "0.42")],
        );
        let ctx_no_ctrl = BetDecisionContext::from_snapshot(&snap_no_ctrl, None);
        let v_nc = verdict_at(bet09, &snap_no_ctrl, Some("M2"));
        assert!(!v_nc.is_held(), "pass with controls=[] must never be Held");
        let r_nc = bet_status(bet09, &snap_no_ctrl, &ctx_no_ctrl, "M2");
        assert_eq!(r_nc.exit_state.kind_str(), "untested");
        assert!(!r_nc.exit_state.is_held());

        // RC-46 negative control on not-run deciding gate.
        let rc46 = audit_declared_bet_status(bet09, "held", &snap_base, &ctx0, "M2")
            .expect_err("declaring held on not-run decider must fail RC-46");
        assert_eq!(rc46.reason, REASON_BET_HELD_ON_NOT_RUN);
    }

    #[test]
    fn due_by_milestone() {
        let (bets, _, _) = load_live_bets_and_gates();
        let counts = due_counts_by_milestone(&bets);
        assert_eq!(counts, [2, 3, 7, 20, 14, 3, 1, 2, 1]);
        for (idx, &(ms, expected)) in EXPECTED_DUE_COUNTS.iter().enumerate() {
            assert_eq!(
                counts[idx], expected,
                "mismatch at {ms}: observed {}, expected {expected}",
                counts[idx]
            );
        }
    }

    #[test]
    fn readme_table_current() {
        let (bets, snap, gates_bytes) = load_live_bets_and_gates();
        let register =
            parse_register_bytes(&gates_bytes, GATES_REGISTRY_PATH).expect("parse Register");
        let ctx = BetDecisionContext::from_snapshot(&snap, None);
        let section = evaluate_bets_for_exit(&bets, &register, &snap, &ctx, "M1", &[], None, true);
        let status_rep = status_report(&bets, &snap, Some("M1"), Some(&section.all_exit_states));
        let generated_table = render_readme_bets_table(&status_rep, true);
        let readme_ok =
            format!("# Title\n\n<!-- bets:begin -->\n{generated_table}<!-- bets:end -->\n");

        check_readme_bets_table(
            &readme_ok,
            &bets,
            &snap,
            "M1",
            &section.all_exit_states,
            true,
        )
        .expect("freshly generated README bets table must pass check (d)");

        // Hand-edit BET-12's exit state -> blocking item of "Bets" section naming BET-12.
        let mut readme_edited = readme_ok.clone();
        let cur_b12 = section
            .all_exit_states
            .get("BET-12")
            .expect("BET-12 in all_exit_states");
        let needle = format!("| `BET-12` | Narrow purity | Untested | {cur_b12} |");
        let replacement = "| `BET-12` | Narrow purity | Untested | held (M1) |";
        assert!(
            readme_edited.contains(&needle),
            "expected BET-12 row `{needle}` in generated table:\n{generated_table}"
        );
        readme_edited = readme_edited.replacen(&needle, replacement, 1);

        let drift_section = evaluate_bets_for_exit(
            &bets,
            &register,
            &snap,
            &ctx,
            "M1",
            &[],
            Some((&readme_edited, true)),
            true,
        );
        assert!(
            drift_section
                .findings
                .iter()
                .any(|f| f.reason == REASON_BET_README_DRIFT && f.bet_id == "BET-12"),
            "expected bet-readme-drift naming BET-12, got: {:?}",
            drift_section.findings
        );

        // Also verify ExitReport integration renders the "Bets" section and blocks on open bet / drift.
        let ctrls = Controls::default();
        let opts = ExitQueryOptions {
            bets: Some(&bets),
            readme_bets_text: Some(readme_edited),
            readme_include_exit_state: Some(true),
            ..ExitQueryOptions::default()
        };
        let exit_rep = query_exit_in_memory("M1", &register, None, &ctrls, &[], None, &opts)
            .expect("query_exit_in_memory M1 with bets");
        assert!(exit_rep.bets.is_some());
        assert!(exit_rep.has_blocking_reason(REASON_BET_README_DRIFT));
        let md = render_markdown(&exit_rep);
        assert!(md.contains("## Bets\n"));
        assert!(md.contains("GATE-SPARK-04"));
    }
}
