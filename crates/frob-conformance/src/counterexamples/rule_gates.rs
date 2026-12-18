#![deny(unsafe_code)]

//! Gate resolution map (`crates/frob-conformance/registry/rule_gates.toml`, `N38b-05`).
//!
//! Maps non-gate rule identifiers (`INV-…`, `PO-…`, `ADR-…`, `FROB-REF-…`, `C-nn`,
//! `D-nn`, `T-nn`, `BET-nn`, and subsections `§m.n` / `m.n`) to the existing gate
//! identifiers in `registries/gates.toml` that check or exercise them.
//!
//! Strictly uses `frob_core::registry::toml` (N34p2-01). Determinism class D0;
//! prints nothing (rule L-7); zero `unsafe`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::Path;

use frob_core::registry::toml::{self, Fields, Table, Value};

use crate::gates_v0::GateRegistry;

/// Workspace-relative path of the rule-to-gate resolution registry.
pub const RULE_GATES_PATH: &str = "crates/frob-conformance/registry/rule_gates.toml";

/// Expected top-level schema identifier for `registry/rule_gates.toml`.
pub const RULE_GATES_SCHEMA: &str = "frob.gauntlet.rule-gates/1";

/// Error returned when loading or parsing `registry/rule_gates.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleGatesError {
    pub file: String,
    pub row: Option<String>,
    pub message: String,
}

impl RuleGatesError {
    fn new(file: &str, row: Option<&str>, message: impl Into<String>) -> Self {
        Self {
            file: file.to_owned(),
            row: row.map(str::to_owned),
            message: message.into(),
        }
    }
}

impl fmt::Display for RuleGatesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.row {
            Some(r) => write!(f, "{}: rule `{r}`: {}", self.file, self.message),
            None => write!(f, "{}: {}", self.file, self.message),
        }
    }
}

impl std::error::Error for RuleGatesError {}

/// One rule -> gate resolution entry in `registry/rule_gates.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleGateEntry {
    pub id: String,
    pub gates: Vec<String>,
    pub source: String,
}

/// Loaded `registry/rule_gates.toml` table.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RuleGates {
    entries: BTreeMap<String, RuleGateEntry>,
}

impl RuleGates {
    /// Load `crates/frob-conformance/registry/rule_gates.toml` under `root`.
    /// Returns `(RuleGates::default(), false)` when the file does not exist yet.
    pub fn load(root: &Path) -> Result<(Self, bool), RuleGatesError> {
        let path = root.join(RULE_GATES_PATH);
        if !path.is_file() {
            return Ok((Self::default(), false));
        }
        let bytes = fs::read(&path)
            .map_err(|e| RuleGatesError::new(RULE_GATES_PATH, None, format!("read failed: {e}")))?;
        Ok((Self::parse_bytes(&bytes, RULE_GATES_PATH)?, true))
    }

    /// Parse `rule_gates.toml` from UTF-8 text.
    pub fn parse_str(input: &str, file: &str) -> Result<Self, RuleGatesError> {
        Self::parse_bytes(input.as_bytes(), file)
    }

    /// Parse `rule_gates.toml` from bytes via `frob_core::registry::toml`.
    pub fn parse_bytes(bytes: &[u8], file: &str) -> Result<Self, RuleGatesError> {
        let root =
            toml::parse(bytes).map_err(|e| RuleGatesError::new(file, None, e.to_string()))?;
        let mut top = Fields::new(root, "rule_gates");
        let schema = top
            .require_str("schema")
            .map_err(|e| RuleGatesError::new(file, None, e.to_string()))?;
        if schema != RULE_GATES_SCHEMA {
            return Err(top.fail(RuleGatesError::new(
                file,
                None,
                format!("expected schema `{RULE_GATES_SCHEMA}`, found `{schema}`"),
            )));
        }
        let items = top
            .opt_array("rule")
            .map_err(|e| RuleGatesError::new(file, None, e.to_string()))?
            .unwrap_or_default();
        top.finish()
            .map_err(|e| RuleGatesError::new(file, None, e.to_string()))?;

        let mut entries = BTreeMap::new();
        for (idx, sp) in items.into_iter().enumerate() {
            let tbl = match sp.value {
                Value::Table(t) => t,
                other => {
                    return Err(RuleGatesError::new(
                        file,
                        Some(&format!("rule[{idx}]")),
                        format!("expected table, found {}", other.type_name()),
                    ));
                }
            };
            let entry = parse_rule_entry(tbl, idx, file)?;
            if entries.contains_key(&entry.id) {
                return Err(RuleGatesError::new(
                    file,
                    Some(&entry.id),
                    format!("duplicate rule id `{}`", entry.id),
                ));
            }
            entries.insert(entry.id.clone(), entry);
        }
        Ok(Self { entries })
    }

    /// Look up the gates mapped to a rule identifier (accepting optional leading `§`).
    #[must_use]
    pub fn get(&self, rule_id: &str) -> Option<&RuleGateEntry> {
        let key = rule_id.trim();
        if key.is_empty() {
            return None;
        }
        self.entries
            .get(key)
            .or_else(|| {
                key.strip_prefix('§')
                    .and_then(|bare| self.entries.get(bare))
            })
            .or_else(|| {
                if !key.starts_with('§') {
                    self.entries.get(&format!("§{key}"))
                } else {
                    None
                }
            })
    }

    /// All entries in canonical lexicographical order by rule identifier.
    pub fn iter(&self) -> impl Iterator<Item = &RuleGateEntry> {
        self.entries.values()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Insert or merge gates for a rule identifier.
    pub fn insert(&mut self, id: impl Into<String>, gates: Vec<String>, source: impl Into<String>) {
        let id = id.into();
        let source = source.into();
        let entry = self
            .entries
            .entry(id.clone())
            .or_insert_with(|| RuleGateEntry {
                id,
                gates: Vec::new(),
                source: source.clone(),
            });
        for g in gates {
            if !entry.gates.contains(&g) {
                entry.gates.push(g);
            }
        }
        entry.gates.sort();
        entry.gates.dedup();
    }

    /// Resolve a slice of rule identifiers (`GATE-…`, `KILL-…`, `INT-…`, `INV-…`, `PO-…`, `ADR-…`,
    /// `FROB-REF-…`, `C-nn`, `D-nn`, `T-nn`, `BET-nn`, or `§m.n` / `m.n`) to sorted,
    /// deduplicated gate identifiers that exist in `gates`.
    ///
    /// Never invents or falls back to an unrelated gate: returns empty when no rule resolves.
    #[must_use]
    pub fn resolve_rule_ids(&self, rule_ids: &[String], gates: &GateRegistry) -> Vec<String> {
        let mut resolved = BTreeSet::new();
        for raw in rule_ids {
            let rid = raw.trim();
            if rid.is_empty() {
                continue;
            }
            if gates.is_control_target(rid) {
                resolved.insert(rid.to_owned());
                continue;
            }
            if let Some(entry) = self.get(rid) {
                for gid in &entry.gates {
                    if gates.is_control_target(gid) {
                        resolved.insert(gid.clone());
                    }
                }
            }
        }
        resolved.into_iter().collect()
    }

    /// Derive the deterministic `rule_gates.toml` map from the workspace registries:
    /// - `registries/gates.toml` (`claim_id` and defining `section`)
    /// - `crates/frob-conformance/registry/constructions.toml` (`C-nn` -> `gates`)
    /// - `crates/frob-conformance/registry/bets.toml` (`BET-nn` -> `deciding_gates`)
    /// - `crates/frob-conformance/registry/obligations.toml` (`PO-…` -> `gate`)
    /// - `registries/decisions.toml` (`ADR-…` -> `enforcement` gates / claims)
    /// - `registries/refusals.toml` (`FROB-REF-nnn` -> gates in its `defined_in` section)
    /// - Doctrine rules (`D-02`, `D-06`, `D-10`, `D-17`, `D-18`, `D-19`) -> Gauntlet gates
    ///
    /// Every emitted gate is verified against `gates.get(gid).is_some()` so kill-only rows
    /// that `controls::validate` does not accept as control gates are never attached.
    #[must_use]
    pub fn derive_from_workspace(root: &Path, gates: &GateRegistry) -> Self {
        let mut map: BTreeMap<String, (BTreeSet<String>, BTreeSet<String>)> = BTreeMap::new();

        // 1. Direct claim_id and defining subsection from registries/gates.toml.
        let mut section_to_gates: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for g in gates.all() {
            let cid = g.claim_id.trim();
            // The content-addressed hygiene claim includes the original
            // invariant as a subject. Preserve that lookup on regeneration.
            if g.id == crate::parity::GATE
                && g.claim == "known-answer"
                && crate::parity::hygiene_id(&g.threshold).as_deref() == Ok(cid)
            {
                add_rule_gate(
                    &mut map,
                    gates,
                    crate::parity::RULE,
                    &g.id,
                    "gates.toml:claim_id",
                );
            } else if !cid.is_empty() && cid != g.id {
                add_rule_gate(&mut map, gates, cid, &g.id, "gates.toml:claim_id");
            }
            let sec = g.section.trim().trim_start_matches('§').trim();
            if !sec.is_empty() {
                section_to_gates
                    .entry(sec.to_owned())
                    .or_default()
                    .push(g.id.clone());
                add_rule_gate(
                    &mut map,
                    gates,
                    &format!("§{sec}"),
                    &g.id,
                    "gates.toml:section",
                );
            }
        }

        // 2. Constructions (`C-01`..`C-40`) from registry/constructions.toml.
        if let Ok(bytes) =
            fs::read(root.join("crates/frob-conformance/registry/constructions.toml"))
            && let Ok(tbl) = toml::parse(&bytes)
            && let Some(Value::Array(arr)) = tbl.get("construction")
        {
            for sp in arr {
                if let Value::Table(row) = &sp.value
                    && let Some(id) = row.get("id").and_then(Value::as_str)
                    && let Some(Value::Array(gs)) = row.get("gates")
                {
                    for gsp in gs {
                        if let Some(gid) = gsp.value.as_str() {
                            add_rule_gate(&mut map, gates, id, gid, "constructions.toml");
                        }
                    }
                }
            }
        }

        // 3. Bets (`BET-01`..`BET-39`) from registry/bets.toml.
        if let Ok(bytes) = fs::read(root.join("crates/frob-conformance/registry/bets.toml"))
            && let Ok(tbl) = toml::parse(&bytes)
            && let Some(Value::Array(arr)) = tbl.get("bet")
        {
            for sp in arr {
                if let Value::Table(row) = &sp.value
                    && let Some(id) = row.get("id").and_then(Value::as_str)
                {
                    for key in ["deciding_gates", "kill_gates"] {
                        if let Some(Value::Array(gs)) = row.get(key) {
                            for gsp in gs {
                                if let Some(gid) = gsp.value.as_str() {
                                    add_rule_gate(&mut map, gates, id, gid, "bets.toml");
                                }
                            }
                        }
                    }
                }
            }
        }

        // 4. Proof obligations (`PO-…`) from registry/obligations.toml.
        if let Ok(bytes) = fs::read(root.join("crates/frob-conformance/registry/obligations.toml"))
            && let Ok(tbl) = toml::parse(&bytes)
            && let Some(Value::Array(arr)) = tbl.get("obligation")
        {
            for sp in arr {
                if let Value::Table(row) = &sp.value
                    && let Some(id) = row.get("id").and_then(Value::as_str)
                    && let Some(gid) = row.get("gate").and_then(Value::as_str)
                {
                    add_rule_gate(&mut map, gates, id, gid, "obligations.toml");
                }
            }
        }

        // 5. Decisions (`ADR-…`) from registries/decisions.toml.
        if let Ok(bytes) = fs::read(root.join("registries/decisions.toml"))
            && let Ok(tbl) = toml::parse(&bytes)
            && let Some(Value::Array(arr)) = tbl.get("decision")
        {
            for sp in arr {
                if let Value::Table(row) = &sp.value
                    && let Some(id) = row.get("id").and_then(Value::as_str)
                    && let Some(Value::Array(enf)) = row.get("enforcement")
                {
                    for esp in enf {
                        if let Some(tok) = esp.value.as_str() {
                            if gates.get(tok).is_some() {
                                add_rule_gate(&mut map, gates, id, tok, "decisions.toml");
                            } else if let Some((gs, _)) = map.get(tok).cloned() {
                                for gid in gs {
                                    add_rule_gate(&mut map, gates, id, &gid, "decisions.toml");
                                }
                            }
                        }
                    }
                }
            }
        }

        // 6. Refusal codes (`FROB-REF-nnn`) from registries/refusals.toml via exact subsection.
        if let Ok(bytes) = fs::read(root.join("registries/refusals.toml"))
            && let Ok(tbl) = toml::parse(&bytes)
            && let Some(Value::Array(arr)) = tbl.get("refusal")
        {
            for sp in arr {
                if let Value::Table(row) = &sp.value
                    && let Some(code) = row.get("code").and_then(Value::as_str)
                    && let Some(def) = row.get("defined_in").and_then(Value::as_str)
                {
                    let sec = def.trim().trim_start_matches('§').trim();
                    if let Some(gs) = section_to_gates.get(sec) {
                        for gid in gs {
                            add_rule_gate(&mut map, gates, code, gid, "refusals.toml:defined_in");
                        }
                    }
                }
            }
        }

        // 7. Doctrine rules enforced by Gauntlet gates (`N10a-01`, `N10a-02`, `N09-KA`).
        let doctrine_mappings: &[(&str, &[&str])] = &[
            ("D-02", &["GATE-GAUNT-01"]),
            ("D-06", &["GATE-GAUNT-08"]),
            ("D-10", &["GATE-GAUNT-08"]),
            ("D-17", &["GATE-GAUNT-08", "GATE-GAUNT-09"]),
            ("D-18", &["GATE-GAUNT-08"]),
            ("D-19", &["GATE-GAUNT-08"]),
        ];
        for &(rule, gids) in doctrine_mappings {
            for &gid in gids {
                add_rule_gate(&mut map, gates, rule, gid, "doctrine");
            }
        }

        let mut entries = BTreeMap::new();
        for (id, (gs, srcs)) in map {
            if gs.is_empty() {
                continue;
            }
            let source = srcs.into_iter().collect::<Vec<_>>().join(", ");
            entries.insert(
                id.clone(),
                RuleGateEntry {
                    id,
                    gates: gs.into_iter().collect(),
                    source,
                },
            );
        }
        Self { entries }
    }

    /// Serialize `rule_gates.toml` deterministically (D0) inside the strict TOML subset.
    #[must_use]
    pub fn to_canonical_toml(&self) -> String {
        let mut out = String::new();
        out.push_str("# FrankenRobotics rule-to-gate resolution map (schema frob.gauntlet.rule-gates/1, N38b-05).\n");
        out.push_str(
            "# Maps non-gate rule identifiers to existing gates in registries/gates.toml.\n",
        );
        out.push_str(
            "# Generated deterministically; never silently attaches an unrelated gate.\n\n",
        );
        out.push_str(&format!("schema = \"{RULE_GATES_SCHEMA}\"\n"));
        for entry in self.entries.values() {
            out.push_str("\n[[rule]]\n");
            push_str_kv(&mut out, "id", &entry.id);
            out.push_str("gates = [");
            for (i, g) in entry.gates.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                push_escaped_str(&mut out, g);
            }
            out.push_str("]\n");
            push_str_kv(&mut out, "source", &entry.source);
        }
        out
    }
}

fn add_rule_gate(
    map: &mut BTreeMap<String, (BTreeSet<String>, BTreeSet<String>)>,
    gates: &GateRegistry,
    rule: &str,
    gid: &str,
    src: &str,
) {
    let rule = rule.trim();
    let gid = gid.trim();
    if rule.is_empty() || gid.is_empty() || gates.get(gid).is_none() || rule == gid {
        return;
    }
    let entry = map.entry(rule.to_owned()).or_default();
    entry.0.insert(gid.to_owned());
    entry.1.insert(src.to_owned());
}

fn parse_rule_entry(tbl: Table, idx: usize, file: &str) -> Result<RuleGateEntry, RuleGatesError> {
    let label = tbl
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map_or_else(|| format!("rule[{idx}]"), str::to_owned);
    let mut f = Fields::new(tbl, format!("rule[{label}]"));
    let err = |e: toml::TomlError| RuleGatesError::new(file, Some(&label), e.to_string());

    let id = f.require_str("id").map_err(err)?;
    if id.trim().is_empty() {
        return Err(f.fail(RuleGatesError::new(
            file,
            Some(&label),
            "`id` must be non-empty",
        )));
    }
    let raw_gates = f.require_array("gates").map_err(err)?;
    let mut gates = Vec::with_capacity(raw_gates.len());
    for sp in raw_gates {
        match sp.value {
            Value::Str(s) => gates.push(s),
            other => {
                return Err(f.fail(RuleGatesError::new(
                    file,
                    Some(&id),
                    format!(
                        "`gates` element expected string, found {}",
                        other.type_name()
                    ),
                )));
            }
        }
    }
    let source = f.opt_str("source").map_err(err)?.unwrap_or_default();
    f.finish().map_err(err)?;
    Ok(RuleGateEntry { id, gates, source })
}

fn push_str_kv(out: &mut String, key: &str, val: &str) {
    out.push_str(key);
    out.push_str(" = ");
    push_escaped_str(out, val);
    out.push('\n');
}

fn push_escaped_str(out: &mut String, val: &str) {
    out.push('"');
    for ch in val.chars() {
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
}
