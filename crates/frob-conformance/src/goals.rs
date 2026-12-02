#![deny(unsafe_code)]

//! Program goal register (`N00-22`, §6.1, `GOAL-01`..`GOAL-43`), traceability validator,
//! pure deterministic status computation (`goals::status`), and README goal-status block
//! printer (`goals::print::goal_table`).
//!
//! Determinism class D0. Depends strictly on `std` and `frob-core` so both
//! `frob-conformance` and `xtask` (`check-generated`) compile the exact same module
//! without linking `frob-conformance` into `xtask`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use frob_core::json::{Limits, admit};
use frob_core::registry::toml::{self, Fields, Spanned, Table, Value};

/// Repository-relative path of the goal register (`N00-22`).
pub const GOALS_REGISTRY_PATH: &str = "registries/goals.toml";

/// Repository-relative path of the gate register (`N40-01`, `N40-03`).
pub const GATES_REGISTRY_PATH: &str = "registries/gates.toml";

/// Repository-relative path of the tracker export read by traceability checks.
pub const TRACKER_EXPORT_PATH: &str = ".beads/issues.jsonl";

/// Fallback directory of bead definition files when `.beads/issues.jsonl` is excluded from
/// remote sync closures (e.g. RCH offload workers).
pub const BEAD_DEFS_DIR: &str = "planning/fable/beads/defs";

/// Schema identifier of `registries/goals.toml`.
pub const GOALS_SCHEMA: &str = "frob.goals/1";

/// Schema identifier of `registries/gates.toml`.
pub const GATES_SCHEMA: &str = "frob.gates/1";

/// Start marker of the generated goal-status block in `README.md`.
pub const README_GOALS_BEGIN: &str = "<!-- goals:begin -->";

/// End marker of the generated goal-status block in `README.md`.
pub const README_GOALS_END: &str = "<!-- goals:end -->";

/// Goals that concede parity and the exact concession text each rendering must preserve
/// (`N00-22` step 4).
pub const PARITY_CONCESSION_GOALS: &[(&str, &str)] = &[
    (
        "GOAL-02",
        "at parity with published incumbent throughput on the same hardware",
    ),
    (
        "GOAL-06",
        "Generators for homes, kitchens, retail stores and warehouses exist elsewhere; none was found for manufacturing plants or commercial kitchens",
    ),
    (
        "GOAL-12",
        "This is parity with the best incumbent actuator models and is not claimed as new",
    ),
];

/// Structured error returned by goal-register parsing, traceability checks, or rendering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoalError {
    pub context: String,
    pub message: String,
}

impl GoalError {
    #[must_use]
    pub fn new(context: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            context: context.into(),
            message: message.into(),
        }
    }
}

impl fmt::Display for GoalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.context, self.message)
    }
}

impl std::error::Error for GoalError {}

/// Tier coverage parsed from a goal's `tier` label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TierMask {
    pub solid: bool,
    pub frontier: bool,
    pub moonshot: bool,
}

impl TierMask {
    /// Parse a canonical goal tier string (e.g. `"S"`, `"F"`, `"F and M"`,
    /// `"S within one topology, F across topologies"`, `"S core; F and M behind flags"`).
    pub fn parse(raw: &str) -> Result<Self, GoalError> {
        let mut solid = false;
        let mut frontier = false;
        let mut moonshot = false;
        for tok in raw.split(|c: char| !c.is_ascii_alphanumeric()) {
            match tok {
                "S" => solid = true,
                "F" => frontier = true,
                "M" => moonshot = true,
                _ => {}
            }
        }
        if !solid && !frontier && !moonshot {
            return Err(GoalError::new(
                "tier",
                format!("tier `{raw}` must name at least one of S, F, M"),
            ));
        }
        Ok(Self {
            solid,
            frontier,
            moonshot,
        })
    }

    /// True when the goal has a Solid tier in whole or in part.
    #[must_use]
    pub const fn includes_solid(self) -> bool {
        self.solid
    }

    /// True when the goal's tier is or includes Frontier (`F`) or Moonshot (`M`).
    #[must_use]
    pub const fn includes_frontier_or_moonshot(self) -> bool {
        self.frontier || self.moonshot
    }

    /// True when the goal is purely Frontier or Frontier-and-Moonshot (no Solid part).
    #[must_use]
    pub const fn is_purely_frontier_or_moonshot(self) -> bool {
        !self.solid && (self.frontier || self.moonshot)
    }
}

/// Summary tier counts over a [`GoalRegister`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TierCounts {
    pub total: usize,
    pub with_solid: usize,
    pub purely_frontier_or_moonshot: usize,
    pub includes_frontier_or_moonshot: usize,
}

/// One `[[goal]]` record from `registries/goals.toml` (`frob.goals/1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Goal {
    pub id: String,
    pub text: String,
    pub tier: String,
    pub subsystems: Vec<String>,
    pub gates: Vec<String>,
    pub scenarios: Vec<String>,
    pub bets: Vec<String>,
    pub first_milestone: String,
    pub withdrawn_by: Option<String>,
}

impl Goal {
    /// Parsed tier coverage for this goal.
    pub fn tier_mask(&self) -> Result<TierMask, GoalError> {
        TierMask::parse(&self.tier)
    }

    /// True when the goal has a Solid tier in whole or in part.
    #[must_use]
    pub fn includes_solid(&self) -> bool {
        self.tier_mask().is_ok_and(TierMask::includes_solid)
    }

    /// True when the goal's tier is or includes Frontier (`F`) or Moonshot (`M`).
    #[must_use]
    pub fn includes_frontier_or_moonshot(&self) -> bool {
        self.tier_mask()
            .is_ok_and(TierMask::includes_frontier_or_moonshot)
    }

    /// True when the goal is purely Frontier or Frontier-and-Moonshot.
    #[must_use]
    pub fn is_purely_frontier_or_moonshot(&self) -> bool {
        self.tier_mask()
            .is_ok_and(TierMask::is_purely_frontier_or_moonshot)
    }
}

/// Parsed `registries/goals.toml` register (`frob.goals/1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoalRegister {
    pub schema: String,
    pub goals: Vec<Goal>,
}

impl GoalRegister {
    /// Parse and structurally validate `registries/goals.toml` bytes.
    ///
    /// Rejects any unknown field (including a hand-typed `status` field), empty `gates`
    /// (naming the offending goal's `id`), duplicate goal identifiers, and malformed
    /// milestones or `withdrawn_by` paths.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, GoalError> {
        let root = toml::parse(bytes).map_err(|e| GoalError::new("goals.toml", e.to_string()))?;
        let mut rf = Fields::new(root, "goals.toml");
        let schema = rf
            .require_str("schema")
            .map_err(|e| GoalError::new("goals.toml", e.to_string()))?;
        let raw_goals = rf
            .require_array("goal")
            .map_err(|e| GoalError::new("goals.toml", e.to_string()))?;
        rf.finish()
            .map_err(|e| GoalError::new("goals.toml", e.to_string()))?;

        if schema != GOALS_SCHEMA {
            return Err(GoalError::new(
                "goals.toml",
                format!("unexpected schema `{schema}` (expected `{GOALS_SCHEMA}`)"),
            ));
        }

        let mut seen_ids = BTreeSet::new();
        let mut goals = Vec::with_capacity(raw_goals.len());
        for (idx, sp) in raw_goals.into_iter().enumerate() {
            let ctx = format!("goals.toml:goal[{idx}]");
            let Value::Table(tbl) = sp.value else {
                return Err(GoalError::new(
                    &ctx,
                    format!("expected table, found {}", sp.value.type_name()),
                ));
            };
            let mut gf = Fields::new(tbl, &ctx);
            let id = gf
                .require_str("id")
                .map_err(|e| GoalError::new(&ctx, e.to_string()))?;
            let id_ctx = if id.trim().is_empty() {
                ctx.clone()
            } else {
                format!("goal `{id}`")
            };
            let text = gf
                .require_str("text")
                .map_err(|e| GoalError::new(&id_ctx, e.to_string()))?;
            let tier = gf
                .require_str("tier")
                .map_err(|e| GoalError::new(&id_ctx, e.to_string()))?;
            let raw_subsystems = gf
                .require_array("subsystems")
                .map_err(|e| GoalError::new(&id_ctx, e.to_string()))?;
            let raw_gates = gf
                .require_array("gates")
                .map_err(|e| GoalError::new(&id_ctx, e.to_string()))?;
            let raw_scenarios = gf
                .require_array("scenarios")
                .map_err(|e| GoalError::new(&id_ctx, e.to_string()))?;
            let raw_bets = gf
                .require_array("bets")
                .map_err(|e| GoalError::new(&id_ctx, e.to_string()))?;
            let first_milestone = gf
                .require_str("first_milestone")
                .map_err(|e| GoalError::new(&id_ctx, e.to_string()))?;
            let withdrawn_by = gf
                .opt_str("withdrawn_by")
                .map_err(|e| GoalError::new(&id_ctx, e.to_string()))?;
            // Reject any unknown field — in particular a hand-typed `status` key.
            gf.finish()
                .map_err(|e| GoalError::new(&id_ctx, e.to_string()))?;

            if !is_valid_goal_id(&id) {
                return Err(GoalError::new(
                    &id_ctx,
                    format!("invalid goal id `{id}` (expected `GOAL-NN` with two digits)"),
                ));
            }
            if !seen_ids.insert(id.clone()) {
                return Err(GoalError::new(&id_ctx, format!("duplicate goal id `{id}`")));
            }
            if text.trim().is_empty() {
                return Err(GoalError::new(&id_ctx, "goal `text` must be non-empty"));
            }
            TierMask::parse(&tier).map_err(|e| GoalError::new(&id_ctx, e.message))?;
            if milestone_rank(&first_milestone).is_none() {
                return Err(GoalError::new(
                    &id_ctx,
                    format!("invalid `first_milestone` `{first_milestone}` (expected M0..=M8)"),
                ));
            }

            let subsystems = extract_str_list(&raw_subsystems, "subsystems", &id_ctx)?;
            if subsystems.is_empty() {
                return Err(GoalError::new(
                    &id_ctx,
                    format!("goal `{id}` must list at least one subsystem"),
                ));
            }
            let gates = extract_str_list(&raw_gates, "gates", &id_ctx)?;
            if gates.is_empty() {
                return Err(GoalError::new(
                    &id_ctx,
                    format!("goal `{id}` must list at least one gate"),
                ));
            }
            let scenarios = extract_str_list(&raw_scenarios, "scenarios", &id_ctx)?;
            for sc in &scenarios {
                if !sc.starts_with("NS-") {
                    return Err(GoalError::new(
                        &id_ctx,
                        format!("invalid scenario identifier `{sc}` (expected `NS-...`)"),
                    ));
                }
            }
            let bets = extract_str_list(&raw_bets, "bets", &id_ctx)?;
            for bet in &bets {
                if !bet.starts_with("BET-") {
                    return Err(GoalError::new(
                        &id_ctx,
                        format!("invalid bet identifier `{bet}` (expected `BET-...`)"),
                    ));
                }
            }
            if let Some(adr) = &withdrawn_by
                && (!adr.starts_with("docs/adr/") || adr.trim().len() <= "docs/adr/".len())
            {
                return Err(GoalError::new(
                    &id_ctx,
                    format!(
                        "`withdrawn_by` `{adr}` on goal `{id}` must name an ADR path under `docs/adr/`"
                    ),
                ));
            }

            goals.push(Goal {
                id,
                text,
                tier,
                subsystems,
                gates,
                scenarios,
                bets,
                first_milestone,
                withdrawn_by,
            });
        }

        Ok(Self { schema, goals })
    }

    /// Load and validate `registries/goals.toml` from disk.
    pub fn from_path(path: &Path) -> Result<Self, GoalError> {
        let bytes = fs::read(path)
            .map_err(|e| GoalError::new(path.display().to_string(), format!("read error: {e}")))?;
        Self::from_bytes(&bytes)
    }

    /// Look up one goal by identifier.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&Goal> {
        self.goals.iter().find(|g| g.id == id)
    }

    /// Count goals by tier category (`N00-22` acceptance criterion 1).
    #[must_use]
    pub fn tier_counts(&self) -> TierCounts {
        let mut counts = TierCounts {
            total: self.goals.len(),
            ..TierCounts::default()
        };
        for g in &self.goals {
            if g.includes_solid() {
                counts.with_solid += 1;
            }
            if g.is_purely_frontier_or_moonshot() {
                counts.purely_frontier_or_moonshot += 1;
            }
            if g.includes_frontier_or_moonshot() {
                counts.includes_frontier_or_moonshot += 1;
            }
        }
        counts
    }
}

/// Gate-part status tokens from `frob.gates/1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum GatePartStatus {
    NotRun,
    Pass,
    Fail,
    Killed,
    Blocked,
    NoClaim,
    Superseded,
}

impl GatePartStatus {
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

/// One `[[gate.part]]` snapshot inside [`GateEntry`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatePart {
    pub milestone: String,
    pub scope: Option<String>,
    pub status: GatePartStatus,
    pub detail: Option<String>,
    pub kill_gate: Option<String>,
    pub fallback: Option<String>,
}

/// One measured gate row (`admission`, `convergence`, or `program`) in [`Register`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GateEntry {
    pub id: String,
    pub milestone: String,
    pub parts: Vec<GatePart>,
}

impl GateEntry {
    /// Latest part by milestone rank (ties broken by last part in document order),
    /// matching `N38b-18` `GateBase::derived_status`.
    #[must_use]
    pub fn latest_part(&self) -> Option<&GatePart> {
        self.parts
            .iter()
            .enumerate()
            .max_by_key(|(idx, p)| (milestone_rank(&p.milestone).unwrap_or(0), *idx))
            .map(|(_, p)| p)
    }

    /// Earliest milestone among the gate's own `milestone` and all of its parts.
    #[must_use]
    pub fn earliest_milestone(&self) -> &str {
        let mut best = self.milestone.as_str();
        let mut best_rank = milestone_rank(best).unwrap_or(u8::MAX);
        for p in &self.parts {
            if let Some(r) = milestone_rank(&p.milestone)
                && r < best_rank
            {
                best = p.milestone.as_str();
                best_rank = r;
            }
        }
        best
    }
}

/// One `kind = "kill"` row in [`Register`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KillEntry {
    pub id: String,
    pub decided: Option<String>,
    pub reads: Vec<String>,
    pub fallback: String,
}

/// Pure `std` + `frob-core` snapshot of `registries/gates.toml` consumed by
/// [`status`] and traceability checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Register {
    pub schema: String,
    pub gates: BTreeMap<String, GateEntry>,
    pub kills: BTreeMap<String, KillEntry>,
    /// Map from gate identifier to sorted kill-row identifiers whose `reads` list names it.
    pub kill_readers: BTreeMap<String, Vec<String>>,
}

impl Register {
    /// Parse `registries/gates.toml` bytes into a deterministic [`Register`].
    ///
    /// Also applies any `[[gate.decision]]` entries with `outcome = "fired"` onto read
    /// gates whose parts currently have `status = "fail"`, transitioning them to `killed`
    /// with their kill gate and adopted fallback.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, GoalError> {
        let root = toml::parse(bytes).map_err(|e| GoalError::new("gates.toml", e.to_string()))?;
        let schema = match root.get("schema") {
            Some(val) => val
                .as_str()
                .ok_or_else(|| GoalError::new("gates.toml", "`schema` must be a string"))?
                .to_owned(),
            None => return Err(GoalError::new("gates.toml", "missing `schema`")),
        };
        if schema != GATES_SCHEMA {
            return Err(GoalError::new(
                "gates.toml",
                format!("unexpected schema `{schema}` (expected `{GATES_SCHEMA}`)"),
            ));
        }

        let raw_gates = match root.get("gate") {
            Some(val) => val
                .as_array()
                .ok_or_else(|| GoalError::new("gates.toml", "`gate` must be an array"))?,
            None => return Err(GoalError::new("gates.toml", "missing `[[gate]]` rows")),
        };

        let mut gates: BTreeMap<String, GateEntry> = BTreeMap::new();
        let mut kills: BTreeMap<String, KillEntry> = BTreeMap::new();
        let mut kill_readers_set: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut fired_propagations: Vec<(String, String, Vec<String>, Option<String>)> = Vec::new();

        for (idx, sp) in raw_gates.iter().enumerate() {
            let ctx = format!("gates.toml:gate[{idx}]");
            let Some(tbl) = sp.value.as_table() else {
                return Err(GoalError::new(
                    &ctx,
                    format!("expected table, found {}", sp.value.type_name()),
                ));
            };
            let id = table_req_str(tbl, "id", &ctx)?;
            let gctx = format!("gate `{id}`");
            let kind = table_opt_str(tbl, "kind", &gctx)?;

            if kind.as_deref() == Some("kill") {
                let decided = table_opt_str(tbl, "decided", &gctx)?;
                let fallback = table_opt_str(tbl, "fallback", &gctx)?.unwrap_or_default();
                let reads = table_opt_str_list(tbl, "reads", &gctx)?;
                for r in &reads {
                    kill_readers_set
                        .entry(r.clone())
                        .or_default()
                        .insert(id.clone());
                }

                // Collect latest fired decisions per scope (supports both `[[gate.decision]]`
                // arrays and single inline `decision = { ... }` tables such as KILL-WM-NATIVE).
                if let Some(dec_val) = tbl.get("decision") {
                    let mut dec_tables: Vec<&Table> = Vec::new();
                    match dec_val {
                        Value::Table(dtbl) => dec_tables.push(dtbl),
                        Value::Array(decs) => {
                            for (d_idx, dsp) in decs.iter().enumerate() {
                                let dctx = format!("{gctx}:decision[{d_idx}]");
                                let Some(dtbl) = dsp.value.as_table() else {
                                    return Err(GoalError::new(&dctx, "expected decision table"));
                                };
                                dec_tables.push(dtbl);
                            }
                        }
                        other => {
                            return Err(GoalError::new(
                                &gctx,
                                format!(
                                    "`decision` must be a table or array of tables, found {}",
                                    other.type_name()
                                ),
                            ));
                        }
                    }
                    let mut latest_by_scope: BTreeMap<Option<String>, (String, String)> =
                        BTreeMap::new();
                    for (d_idx, dtbl) in dec_tables.into_iter().enumerate() {
                        let dctx = format!("{gctx}:decision[{d_idx}]");
                        let outcome = table_opt_str(dtbl, "outcome", &dctx)?.unwrap_or_default();
                        let scope = table_opt_str(dtbl, "scope", &dctx)?;
                        let fb_override = table_opt_str(dtbl, "fallback", &dctx)?;
                        let eff_fb = fb_override
                            .filter(|s| !s.trim().is_empty())
                            .unwrap_or_else(|| fallback.clone());
                        latest_by_scope.insert(scope, (outcome, eff_fb));
                    }
                    for (scope, (outcome, eff_fb)) in latest_by_scope {
                        if outcome == "fired" {
                            fired_propagations.push((id.clone(), eff_fb, reads.clone(), scope));
                        }
                    }
                }

                kills.insert(
                    id.clone(),
                    KillEntry {
                        id,
                        decided,
                        reads,
                        fallback,
                    },
                );
                continue;
            }

            let milestone = table_req_str(tbl, "milestone", &gctx)?;
            if milestone_rank(&milestone).is_none() {
                return Err(GoalError::new(
                    &gctx,
                    format!("invalid milestone `{milestone}` (expected M0..=M8)"),
                ));
            }

            let mut parts = Vec::new();
            if let Some(part_val) = tbl.get("part") {
                let raw_parts = part_val
                    .as_array()
                    .ok_or_else(|| GoalError::new(&gctx, "`part` must be an array of tables"))?;
                for (p_idx, psp) in raw_parts.iter().enumerate() {
                    let pctx = format!("{gctx}:part[{p_idx}]");
                    let Some(ptbl) = psp.value.as_table() else {
                        return Err(GoalError::new(&pctx, "expected part table"));
                    };
                    let pm = table_req_str(ptbl, "milestone", &pctx)?;
                    if milestone_rank(&pm).is_none() {
                        return Err(GoalError::new(
                            &pctx,
                            format!("invalid part milestone `{pm}` (expected M0..=M8)"),
                        ));
                    }
                    let status_raw = table_req_str(ptbl, "status", &pctx)?;
                    let status = GatePartStatus::parse(&status_raw).ok_or_else(|| {
                        GoalError::new(&pctx, format!("unknown part status `{status_raw}`"))
                    })?;
                    let scope = table_opt_str(ptbl, "scope", &pctx)?;
                    let detail = table_opt_str(ptbl, "detail", &pctx)?;
                    let kill_gate = table_opt_str(ptbl, "kill_gate", &pctx)?;
                    let fallback = table_opt_str(ptbl, "fallback", &pctx)?;
                    parts.push(GatePart {
                        milestone: pm,
                        scope,
                        status,
                        detail,
                        kill_gate,
                        fallback,
                    });
                }
            }

            gates.insert(
                id.clone(),
                GateEntry {
                    id,
                    milestone,
                    parts,
                },
            );
        }

        // Propagate fired kill decisions to failed read gates.
        for (kill_id, fb, reads, scope) in fired_propagations {
            let detail = match &scope {
                Some(sc) => format!("{kill_id} [{sc}]: {fb}"),
                None => format!("{kill_id}: {fb}"),
            };
            for read_id in &reads {
                if let Some(gate) = gates.get_mut(read_id) {
                    for part in &mut gate.parts {
                        if part.status == GatePartStatus::Fail {
                            let scope_matches = match (&scope, &part.scope) {
                                (Some(ks), Some(ps)) => ps == ks || ps.contains(ks.as_str()),
                                _ => true,
                            };
                            if scope_matches {
                                part.status = GatePartStatus::Killed;
                                part.kill_gate = Some(kill_id.clone());
                                part.fallback = Some(fb.clone());
                                part.detail = Some(detail.clone());
                            }
                        }
                    }
                }
            }
        }

        let kill_readers = kill_readers_set
            .into_iter()
            .map(|(k, v)| (k, v.into_iter().collect()))
            .collect();

        Ok(Self {
            schema,
            gates,
            kills,
            kill_readers,
        })
    }

    /// Load `registries/gates.toml` from disk.
    pub fn from_path(path: &Path) -> Result<Self, GoalError> {
        let bytes = fs::read(path)
            .map_err(|e| GoalError::new(path.display().to_string(), format!("read error: {e}")))?;
        Self::from_bytes(&bytes)
    }

    /// True if `gate_id` exists in the register (either measured or kill row).
    #[must_use]
    pub fn contains_gate(&self, gate_id: &str) -> bool {
        self.gates.contains_key(gate_id) || self.kills.contains_key(gate_id)
    }

    /// Kill rows whose `reads` array names `gate_id`.
    #[must_use]
    pub fn kill_readers_for(&self, gate_id: &str) -> &[String] {
        self.kill_readers.get(gate_id).map_or(&[], Vec::as_slice)
    }

    /// Update the latest part of `gate_id` in memory (for unit tests and synthetic scenarios).
    ///
    /// Returns `true` if `gate_id` existed as a measured gate.
    pub fn set_latest_part_status(
        &mut self,
        gate_id: &str,
        status: GatePartStatus,
        detail: Option<&str>,
    ) -> bool {
        let Some(gate) = self.gates.get_mut(gate_id) else {
            return false;
        };
        if let Some((idx, _)) = gate
            .parts
            .iter()
            .enumerate()
            .max_by_key(|(idx, p)| (milestone_rank(&p.milestone).unwrap_or(0), *idx))
        {
            let part = &mut gate.parts[idx];
            part.status = status;
            part.detail = detail.map(str::to_owned);
            part.kill_gate = None;
            part.fallback = None;
        } else {
            gate.parts.push(GatePart {
                milestone: gate.milestone.clone(),
                scope: None,
                status,
                detail: detail.map(str::to_owned),
                kill_gate: None,
                fallback: None,
            });
        }
        true
    }

    /// Remove all kill-row `reads` references to `gate_id` in memory (for negative tests).
    pub fn remove_kill_readers_for(&mut self, gate_id: &str) {
        self.kill_readers.remove(gate_id);
        for kill in self.kills.values_mut() {
            kill.reads.retain(|r| r != gate_id);
        }
    }
}

/// Computed status of a goal (`N00-22` step 3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GoalStatus {
    /// At least one listed gate is not yet `pass` or `killed` (including `not-run`, `fail`,
    /// `blocked`, `no-claim`, missing, or cyclic `superseded`).
    Open,
    /// Every listed gate resolved to `pass`.
    Met,
    /// Every listed gate resolved to `pass` or `killed`, and at least one resolved to `killed`.
    MetByFallback { kill_gate: String, fallback: String },
    /// Goal was explicitly withdrawn by an ADR under `docs/adr/`.
    Withdrawn { adr: String },
}

impl GoalStatus {
    /// Canonical human-readable status string (`open`, `met`, `met-by-fallback(<kill>)`,
    /// or `withdrawn(<ADR>)`).
    #[must_use]
    pub fn label(&self) -> String {
        match self {
            Self::Open => "open".to_owned(),
            Self::Met => "met".to_owned(),
            Self::MetByFallback { kill_gate, .. } => format!("met-by-fallback({kill_gate})"),
            Self::Withdrawn { adr } => format!("withdrawn({adr})"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ResolvedGate {
    Pass,
    Killed { kill_gate: String, fallback: String },
    Open,
}

/// Compute a goal's status purely from its definition and the gate register (D0, `N00-22` step 3).
///
/// Rules:
/// - `Withdrawn { adr }` when `goal.withdrawn_by` is set.
/// - Each listed gate is read by its derived status (`N38b-18`: status of its latest part),
///   reading through `superseded` to the successor gate named in the part's `detail`.
/// - `Met` when every listed gate resolves to `pass`.
/// - `MetByFallback { kill_gate, fallback }` when every listed gate resolves to `pass` or
///   `killed` and at least one resolves to `killed`.
/// - `Open` otherwise (e.g. one gate `killed` and another `not-run` stays `Open`).
#[must_use]
pub fn status(goal: &Goal, register: &Register) -> GoalStatus {
    if let Some(adr) = &goal.withdrawn_by {
        return GoalStatus::Withdrawn { adr: adr.clone() };
    }
    if goal.gates.is_empty() {
        return GoalStatus::Open;
    }

    let mut killed_hits: Vec<(String, String)> = Vec::new();
    for gate_id in &goal.gates {
        match resolve_gate(gate_id, register) {
            ResolvedGate::Pass => {}
            ResolvedGate::Killed {
                kill_gate,
                fallback,
            } => killed_hits.push((kill_gate, fallback)),
            ResolvedGate::Open => return GoalStatus::Open,
        }
    }

    if killed_hits.is_empty() {
        GoalStatus::Met
    } else if killed_hits.len() == 1 {
        let (kill_gate, fallback) = killed_hits.into_iter().next().unwrap_or_default();
        GoalStatus::MetByFallback {
            kill_gate,
            fallback,
        }
    } else {
        let mut kill_gates = Vec::with_capacity(killed_hits.len());
        let mut fallbacks = Vec::with_capacity(killed_hits.len());
        for (kg, fb) in killed_hits {
            if !kill_gates.contains(&kg) {
                kill_gates.push(kg);
            }
            if !fb.is_empty() && !fallbacks.contains(&fb) {
                fallbacks.push(fb);
            }
        }
        GoalStatus::MetByFallback {
            kill_gate: kill_gates.join(", "),
            fallback: fallbacks.join("; "),
        }
    }
}

fn resolve_gate(start_gate_id: &str, register: &Register) -> ResolvedGate {
    let mut current = start_gate_id.to_owned();
    let mut visited = BTreeSet::new();

    while visited.insert(current.clone()) {
        let Some(entry) = register.gates.get(&current) else {
            return ResolvedGate::Open;
        };
        let Some(part) = entry.latest_part() else {
            return ResolvedGate::Open;
        };
        match part.status {
            GatePartStatus::Pass => return ResolvedGate::Pass,
            GatePartStatus::Killed => {
                let (kill_gate, fallback) = extract_kill_and_fallback(&current, part, register);
                return ResolvedGate::Killed {
                    kill_gate,
                    fallback,
                };
            }
            GatePartStatus::Superseded => {
                let Some(next) = part.detail.as_deref().and_then(extract_successor_gate_id) else {
                    return ResolvedGate::Open;
                };
                current = next;
            }
            GatePartStatus::NotRun
            | GatePartStatus::Fail
            | GatePartStatus::Blocked
            | GatePartStatus::NoClaim => return ResolvedGate::Open,
        }
    }

    ResolvedGate::Open
}

fn extract_successor_gate_id(detail: &str) -> Option<String> {
    for raw_tok in detail.split_whitespace() {
        let tok = raw_tok.trim_matches(|c: char| {
            matches!(c, ',' | '.' | ';' | ':' | '(' | ')' | '[' | ']' | '`' | '"')
        });
        if (tok.starts_with("GATE-") || tok.starts_with("INT-") || tok.starts_with("KILL-"))
            && tok.len() > 5
            && tok
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'-')
        {
            return Some(tok.to_owned());
        }
    }
    None
}

fn extract_kill_and_fallback(
    gate_id: &str,
    part: &GatePart,
    register: &Register,
) -> (String, String) {
    let mut kill_gate = part
        .kill_gate
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let mut fallback = part
        .fallback
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    if let Some(detail) = part.detail.as_deref().map(str::trim)
        && !detail.is_empty()
    {
        if kill_gate.is_none() {
            for raw_tok in detail.split_whitespace() {
                let tok = raw_tok.trim_matches(|c: char| {
                    matches!(c, ',' | '.' | ';' | ':' | '(' | ')' | '[' | ']' | '`' | '"')
                });
                if tok.starts_with("KILL-")
                    && tok.len() > 5
                    && tok
                        .bytes()
                        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'-')
                {
                    kill_gate = Some(tok.to_owned());
                    break;
                }
            }
        }
        if fallback.is_none() {
            if let Some((_, rhs)) = detail.split_once(':') {
                let rhs = rhs.trim();
                if !rhs.is_empty() {
                    fallback = Some(rhs.to_owned());
                }
            } else if kill_gate.as_deref() != Some(detail) {
                fallback = Some(detail.to_owned());
            }
        }
    }

    if kill_gate.is_none()
        && let Some(first_reader) = register.kill_readers_for(gate_id).first()
    {
        kill_gate = Some(first_reader.clone());
    }

    if fallback.is_none()
        && let Some(kg) = kill_gate.as_deref()
        && let Some(kill_row) = register.kills.get(kg)
        && !kill_row.fallback.trim().is_empty()
    {
        fallback = Some(kill_row.fallback.trim().to_owned());
    }

    (
        kill_gate.unwrap_or_else(|| "KILL-UNKNOWN".to_owned()),
        fallback.unwrap_or_else(|| "fallback adopted".to_owned()),
    )
}

/// Summary counts across all computed goal statuses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct GoalStatusCounts {
    pub total: usize,
    pub open: usize,
    pub met: usize,
    pub met_by_fallback: usize,
    pub withdrawn: usize,
}

/// Compute aggregate status counts over a [`GoalRegister`].
#[must_use]
pub fn status_counts(goals: &GoalRegister, register: &Register) -> GoalStatusCounts {
    let mut counts = GoalStatusCounts {
        total: goals.goals.len(),
        ..GoalStatusCounts::default()
    };
    for g in &goals.goals {
        match status(g, register) {
            GoalStatus::Open => counts.open += 1,
            GoalStatus::Met => counts.met += 1,
            GoalStatus::MetByFallback { .. } => counts.met_by_fallback += 1,
            GoalStatus::Withdrawn { .. } => counts.withdrawn += 1,
        }
    }
    counts
}

/// Validate all gate, milestone, kill-reader, and ADR traceability rules (`N00-22` step 2).
pub fn validate_against_register(
    goals: &GoalRegister,
    register: &Register,
    repo_root: &Path,
) -> Result<(), Vec<GoalError>> {
    let mut errors = Vec::new();

    for goal in &goals.goals {
        let ctx = format!("goal `{}`", goal.id);
        if goal.gates.is_empty() {
            errors.push(GoalError::new(
                &ctx,
                format!("goal `{}` has no gates listed", goal.id),
            ));
            continue;
        }

        let Some(goal_ms_rank) = milestone_rank(&goal.first_milestone) else {
            errors.push(GoalError::new(
                &ctx,
                format!(
                    "goal `{}` has invalid `first_milestone` `{}`",
                    goal.id, goal.first_milestone
                ),
            ));
            continue;
        };

        let mut has_kill_reader = false;
        for gate_id in &goal.gates {
            let Some(gate) = register.gates.get(gate_id) else {
                errors.push(GoalError::new(
                    &ctx,
                    format!(
                        "goal `{}` lists gate `{gate_id}` which does not exist in `registries/gates.toml`",
                        goal.id
                    ),
                ));
                continue;
            };

            let earliest = gate.earliest_milestone();
            if let Some(gate_rank) = milestone_rank(earliest)
                && gate_rank < goal_ms_rank
            {
                errors.push(GoalError::new(
                    &ctx,
                    format!(
                        "goal `{}` has `first_milestone = {}` but gate `{gate_id}` is scheduled earlier at `{earliest}`",
                        goal.id, goal.first_milestone
                    ),
                ));
            }

            if !register.kill_readers_for(gate_id).is_empty() {
                has_kill_reader = true;
            }
        }

        if goal.includes_frontier_or_moonshot() && !has_kill_reader {
            errors.push(GoalError::new(
                &ctx,
                format!(
                    "goal `{}` (tier `{}`) includes F or M but none of its gates {:?} is named in `reads` of a `kind = \"kill\"` row in `registries/gates.toml`",
                    goal.id, goal.tier, goal.gates
                ),
            ));
        }

        if let Some(adr) = &goal.withdrawn_by {
            let abs = repo_root.join(adr);
            if !abs.is_file() {
                errors.push(GoalError::new(
                    &ctx,
                    format!(
                        "goal `{}` has `withdrawn_by = \"{adr}\"` but file does not exist",
                        goal.id
                    ),
                ));
            }
        }
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

/// Count how many open or closed beads in a JSONL tracker export name each `GOAL-NN`
/// identifier in their `plan_refs`, `body`, `description`, `title`, or `external_ref`.
pub fn count_goal_mentions_in_jsonl(jsonl: &str) -> Result<BTreeMap<String, usize>, GoalError> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let limits = Limits::default();

    for (line_idx, raw_line) in jsonl.lines().enumerate() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let line_ctx = format!("tracker_export:line {}", line_idx + 1);
        let admitted = admit(trimmed.as_bytes(), &limits)
            .map_err(|e| GoalError::new(&line_ctx, format!("invalid JSON: {e}")))?;
        let root = admitted.value();

        // Only count open/active or closed beads; ignore tombstones/deleted/cancelled records.
        if let Some(st) = root.get("status").and_then(|v| v.as_str())
            && matches!(st, "deleted" | "tombstone" | "cancelled")
        {
            continue;
        }

        let mut mentioned = BTreeSet::new();
        for key in ["title", "description", "body", "external_ref"] {
            if let Some(s) = root.get(key).and_then(|v| v.as_str()) {
                collect_goal_ids(s, &mut mentioned);
            }
        }
        if let Some(pr) = root.get("plan_refs") {
            if let Some(arr) = pr.as_array() {
                for item in arr {
                    if let Some(s) = item.as_str() {
                        collect_goal_ids(s, &mut mentioned);
                    }
                }
            } else if let Some(s) = pr.as_str() {
                collect_goal_ids(s, &mut mentioned);
            }
        }
        for gid in mentioned {
            *counts.entry(gid).or_insert(0) += 1;
        }
    }

    Ok(counts)
}

/// Validate that every goal in `goals` is mentioned by at least one open or closed bead
/// in `tracker_jsonl`. Returns the map of goal ID to mentioning bead count on success.
pub fn validate_bead_traceability(
    goals: &GoalRegister,
    tracker_jsonl: &str,
) -> Result<BTreeMap<String, usize>, Vec<GoalError>> {
    let counts = count_goal_mentions_in_jsonl(tracker_jsonl).map_err(|e| vec![e])?;
    check_bead_mention_counts(goals, counts)
}

/// Validate bead traceability against the repository's `.beads/issues.jsonl` export,
/// falling back to `planning/fable/beads/defs/**/*.md` when `.beads/issues.jsonl` is
/// absent (for example in remote RCH offload checkouts that omit `.beads/`).
pub fn validate_bead_traceability_from_repo(
    goals: &GoalRegister,
    repo_root: &Path,
) -> Result<BTreeMap<String, usize>, Vec<GoalError>> {
    let jsonl_path = repo_root.join(TRACKER_EXPORT_PATH);
    let counts = if jsonl_path.is_file() {
        let raw = fs::read_to_string(&jsonl_path).map_err(|e| {
            vec![GoalError::new(
                TRACKER_EXPORT_PATH,
                format!("failed reading tracker export: {e}"),
            )]
        })?;
        count_goal_mentions_in_jsonl(&raw).map_err(|e| vec![e])?
    } else {
        let defs_root = repo_root.join(BEAD_DEFS_DIR);
        if !defs_root.is_dir() {
            return Err(vec![GoalError::new(
                TRACKER_EXPORT_PATH,
                format!(
                    "neither `{TRACKER_EXPORT_PATH}` nor `{BEAD_DEFS_DIR}` exists under {}",
                    repo_root.display()
                ),
            )]);
        }
        count_goal_mentions_in_defs_dir(&defs_root).map_err(|e| vec![e])?
    };

    check_bead_mention_counts(goals, counts)
}

fn check_bead_mention_counts(
    goals: &GoalRegister,
    mut counts: BTreeMap<String, usize>,
) -> Result<BTreeMap<String, usize>, Vec<GoalError>> {
    let mut errors = Vec::new();
    for goal in &goals.goals {
        let count = *counts.entry(goal.id.clone()).or_insert(0);
        if count == 0 {
            errors.push(GoalError::new(
                format!("goal `{}`", goal.id),
                format!(
                    "goal `{}` is not named in `plan_refs` or body of any open or closed bead",
                    goal.id
                ),
            ));
        }
    }
    if errors.is_empty() {
        Ok(counts)
    } else {
        Err(errors)
    }
}

fn count_goal_mentions_in_defs_dir(defs_root: &Path) -> Result<BTreeMap<String, usize>, GoalError> {
    let mut files = Vec::new();
    collect_markdown_files(defs_root, &mut files)?;
    files.sort();
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for path in files {
        let text = fs::read_to_string(&path).map_err(|e| {
            GoalError::new(
                path.display().to_string(),
                format!("failed reading bead def: {e}"),
            )
        })?;
        let mut mentioned = BTreeSet::new();
        collect_goal_ids(&text, &mut mentioned);
        for gid in mentioned {
            *counts.entry(gid).or_insert(0) += 1;
        }
    }
    Ok(counts)
}

fn collect_markdown_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), GoalError> {
    let entries = fs::read_dir(dir).map_err(|e| {
        GoalError::new(
            dir.display().to_string(),
            format!("failed reading dir: {e}"),
        )
    })?;
    for entry in entries {
        let entry = entry.map_err(|e| {
            GoalError::new(dir.display().to_string(), format!("dir entry error: {e}"))
        })?;
        let path = entry.path();
        if path.is_dir() {
            collect_markdown_files(&path, out)?;
        } else if path.extension().and_then(|e| e.to_str()) == Some("md") {
            out.push(path);
        }
    }
    Ok(())
}

fn collect_goal_ids(text: &str, out: &mut BTreeSet<String>) {
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i + 7 <= bytes.len() {
        if &bytes[i..i + 5] == b"GOAL-"
            && bytes[i + 5].is_ascii_digit()
            && bytes[i + 6].is_ascii_digit()
        {
            let before_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
            let after_ok = i + 7 == bytes.len()
                || !(bytes[i + 7].is_ascii_alphanumeric() || bytes[i + 7] == b'-');
            if before_ok && after_ok {
                out.insert(text[i..i + 7].to_owned());
                i += 7;
                continue;
            }
        }
        i += 1;
    }
}

/// Deterministic D0 Markdown printer and README marker helpers (`N00-22` steps 3 & 4).
pub mod print {
    use super::{
        GoalError, GoalRegister, GoalStatus, PARITY_CONCESSION_GOALS, README_GOALS_BEGIN,
        README_GOALS_END, Register, status, status_counts,
    };

    /// Render the README goal-status block inner contents (without outer markers)
    /// deterministically from `goals` and `register`.
    ///
    /// - Goals whose status is `met-by-fallback(<kill gate>)` print under the fallback's
    ///   name (`Fallback (<kill gate>): <fallback>`).
    /// - Active/met/withdrawn goals keep their full goal text verbatim (preserving parity
    ///   concession sentences on `GOAL-02`, `GOAL-06`, and `GOAL-12`).
    #[must_use]
    pub fn goal_table(goals: &GoalRegister, register: &Register) -> String {
        let mut out = String::new();
        out.push_str("| Goal | Tier | Subsystems | Gates | Status | Text / Active Fallback |\n");
        out.push_str("|---|---|---|---|---|---|\n");

        for goal in &goals.goals {
            let st = status(goal, register);
            let subsystems = escape_md_cell(&goal.subsystems.join(", "));
            let gates = goal
                .gates
                .iter()
                .map(|g| format!("`{g}`"))
                .collect::<Vec<_>>()
                .join(", ");
            let (status_cell, body_cell) = match &st {
                GoalStatus::Open => ("open".to_owned(), escape_md_cell(&goal.text)),
                GoalStatus::Met => ("met".to_owned(), escape_md_cell(&goal.text)),
                GoalStatus::MetByFallback {
                    kill_gate,
                    fallback,
                } => (
                    format!("met-by-fallback(`{kill_gate}`)"),
                    escape_md_cell(&format!("Fallback ({kill_gate}): {fallback}")),
                ),
                GoalStatus::Withdrawn { adr } => {
                    (format!("withdrawn(`{adr}`)"), escape_md_cell(&goal.text))
                }
            };
            out.push_str(&format!(
                "| `{}` | {} | {} | {} | {} | {} |\n",
                goal.id,
                escape_md_cell(&goal.tier),
                subsystems,
                gates,
                status_cell,
                body_cell
            ));
        }

        let counts = status_counts(goals, register);
        out.push('\n');
        out.push_str(&format!(
            "Goals summary: {} goals (open: {}, met: {}, met-by-fallback: {}, withdrawn: {})\n",
            counts.total, counts.open, counts.met, counts.met_by_fallback, counts.withdrawn
        ));
        out
    }

    /// Pure bytes-to-Markdown entry point used by `xtask check-generated` and conformance tests.
    pub fn goal_table_bytes(goals_bytes: &[u8], gates_bytes: &[u8]) -> Result<String, GoalError> {
        let goals = GoalRegister::from_bytes(goals_bytes)?;
        let register = Register::from_bytes(gates_bytes)?;
        Ok(goal_table(&goals, &register))
    }

    /// Verify that parity-conceding goals (`GOAL-02`, `GOAL-06`, `GOAL-12`) retain their
    /// concession sentence in `rendered` whenever they are not withdrawn or killed.
    pub fn check_parity_concessions(
        rendered: &str,
        goals: &GoalRegister,
        register: &Register,
    ) -> Result<(), Vec<String>> {
        let mut failures = Vec::new();
        for &(goal_id, concession) in PARITY_CONCESSION_GOALS {
            let Some(goal) = goals.get(goal_id) else {
                failures.push(format!("missing parity-concession goal `{goal_id}`"));
                continue;
            };
            if matches!(
                status(goal, register),
                GoalStatus::Withdrawn { .. } | GoalStatus::MetByFallback { .. }
            ) {
                continue;
            }
            let prefix = format!("| `{goal_id}` |");
            let Some(line) = rendered.lines().find(|l| l.starts_with(&prefix)) else {
                failures.push(format!("rendered table missing row for `{goal_id}`"));
                continue;
            };
            if !line.contains(concession) {
                failures.push(format!(
                    "goal `{goal_id}` rendering dropped required parity concession `{concession}`"
                ));
            }
        }
        if failures.is_empty() {
            Ok(())
        } else {
            Err(failures)
        }
    }

    /// Locate `<!-- goals:begin -->` and `<!-- goals:end -->` markers in `readme`.
    /// Each marker must occupy its own line.
    ///
    /// Returns `(before_including_begin_newline, inner_block, end_marker_and_after, first_inner_line_1based)`.
    pub fn split_readme_goals_block(readme: &str) -> Result<(&str, &str, &str, usize), GoalError> {
        let begin_matches: Vec<usize> = readme
            .match_indices(README_GOALS_BEGIN)
            .map(|(i, _)| i)
            .collect();
        if begin_matches.len() != 1 {
            return Err(GoalError::new(
                "README.md",
                format!(
                    "expected exactly one `{README_GOALS_BEGIN}` marker, found {}",
                    begin_matches.len()
                ),
            ));
        }
        let end_matches: Vec<usize> = readme
            .match_indices(README_GOALS_END)
            .map(|(i, _)| i)
            .collect();
        if end_matches.len() != 1 {
            return Err(GoalError::new(
                "README.md",
                format!(
                    "expected exactly one `{README_GOALS_END}` marker, found {}",
                    end_matches.len()
                ),
            ));
        }

        let b_pos = begin_matches[0];
        let e_pos = end_matches[0];
        if e_pos <= b_pos {
            return Err(GoalError::new(
                "README.md",
                format!("`{README_GOALS_END}` appears before `{README_GOALS_BEGIN}`"),
            ));
        }

        let after_begin = b_pos + README_GOALS_BEGIN.len();
        let inner_start = if readme[after_begin..].starts_with('\n') {
            after_begin + 1
        } else if readme[after_begin..].starts_with("\r\n") {
            after_begin + 2
        } else {
            return Err(GoalError::new(
                "README.md",
                format!("`{README_GOALS_BEGIN}` must be followed by a newline"),
            ));
        };

        if e_pos < inner_start {
            return Err(GoalError::new(
                "README.md",
                format!("`{README_GOALS_END}` must be on a line after `{README_GOALS_BEGIN}`"),
            ));
        }

        let after_end = &readme[e_pos + README_GOALS_END.len()..];
        if (b_pos != 0 && !readme[..b_pos].ends_with('\n'))
            || !readme[..e_pos].ends_with('\n')
            || !(after_end.is_empty()
                || after_end.starts_with('\n')
                || after_end.starts_with("\r\n"))
        {
            return Err(GoalError::new(
                "README.md",
                "each goals marker must be on its own line",
            ));
        }

        let before = &readme[..inner_start];
        let inner = &readme[inner_start..e_pos];
        let after = &readme[e_pos..];
        let first_inner_line = before.bytes().filter(|&b| b == b'\n').count() + 1;
        Ok((before, inner, after, first_inner_line))
    }

    fn escape_md_cell(raw: &str) -> String {
        raw.replace('|', "\\|").replace('\n', " ")
    }
}

/// Convert `M0`..`M8` to its numeric rank (`0..=8`).
#[must_use]
pub fn milestone_rank(raw: &str) -> Option<u8> {
    let rest = raw.strip_prefix('M')?;
    if rest.len() != 1 {
        return None;
    }
    let digit = rest.as_bytes()[0];
    if (b'0'..=b'8').contains(&digit) {
        Some(digit - b'0')
    } else {
        None
    }
}

fn is_valid_goal_id(id: &str) -> bool {
    let Some(rest) = id.strip_prefix("GOAL-") else {
        return false;
    };
    if rest.len() != 2 || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    rest != "00"
}

fn extract_str_list(
    raw: &[Spanned<Value>],
    field: &str,
    ctx: &str,
) -> Result<Vec<String>, GoalError> {
    let mut out = Vec::with_capacity(raw.len());
    for (idx, item) in raw.iter().enumerate() {
        let Some(s) = item.value.as_str() else {
            return Err(GoalError::new(
                ctx,
                format!(
                    "`{field}[{idx}]` must be a string, found {}",
                    item.value.type_name()
                ),
            ));
        };
        if s.trim().is_empty() {
            return Err(GoalError::new(
                ctx,
                format!("`{field}[{idx}]` must be non-empty"),
            ));
        }
        out.push(s.to_owned());
    }
    Ok(out)
}

fn table_req_str(tbl: &Table, key: &str, ctx: &str) -> Result<String, GoalError> {
    let Some(val) = tbl.get(key) else {
        return Err(GoalError::new(ctx, format!("missing required key `{key}`")));
    };
    val.as_str()
        .map(str::to_owned)
        .ok_or_else(|| GoalError::new(ctx, format!("`{key}` must be a string")))
}

fn table_opt_str(tbl: &Table, key: &str, ctx: &str) -> Result<Option<String>, GoalError> {
    let Some(val) = tbl.get(key) else {
        return Ok(None);
    };
    val.as_str()
        .map(|s| Some(s.to_owned()))
        .ok_or_else(|| GoalError::new(ctx, format!("`{key}` must be a string")))
}

fn table_opt_str_list(tbl: &Table, key: &str, ctx: &str) -> Result<Vec<String>, GoalError> {
    let Some(val) = tbl.get(key) else {
        return Ok(Vec::new());
    };
    let arr = val
        .as_array()
        .ok_or_else(|| GoalError::new(ctx, format!("`{key}` must be an array")))?;
    extract_str_list(arr, key, ctx)
}
