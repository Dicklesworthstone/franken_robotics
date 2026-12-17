//! Dependency firewall data validation, milestone classification, and report
//! generation (`N33b-01`, §33.7, §43.2).
//!
//! Reads only three tracked files (`franken-stack.lock`, `registries/gates.toml`,
//! and `receipts/admissions/` through [`crate::stack::admission::never_inherited`])
//! and runs no build graph. Determinism class D0, zero `unsafe`, prints nothing
//! (rule L-7), and delegates all admission staleness detection exclusively to
//! [`crate::stack::admission::never_inherited`] (`N33a-07`).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use frob_core::registry::toml::{self, Value as TomlValue};

use crate::cli::{CheckError, CheckOutcome};
use crate::report::{FactValue, Finding};
use crate::stack::admission::{self, UseTarget};
use crate::stack::lock::{self, Foundation, GateRef, LockError, LockHook, StackLock};
use crate::stack::posture::Milestone;
use crate::stack::verify::{RULE_LOCK_SCHEMA, bytes_to_lower_hex};

/// Schema tag emitted in `facts.schema` for `cargo xtask check-stack --report firewall`.
pub const FIREWALL_FACTS_SCHEMA: &str = "frob.check-stack.firewall/1";

/// Finding rule identifier owned exclusively by `check-stack` for dependency-firewall errors.
pub const RULE_FIREWALL: &str = "stack.firewall";

/// Frozen set of foundations required at M1 (`N33b-01` §3 item 4).
pub const FROZEN_M1_REQUIRED: &[&str] = &["FD-ASUP", "FD-FSIM", "FD-FSQL"];

/// Last five rows of the dependency-firewall table: never on any critical path (`N33b-01` §3 item 5).
pub const LAST_FIVE_NON_CRITICAL: &[&str] = &["FD-FTUI", "FD-F3D", "FD-FDGR", "FD-FTX", "FD-FFW"];

/// Canonical 15-row printing order and table labels of the §33.7 dependency firewall.
pub const FIREWALL_TABLE_ROWS: &[(&str, &str)] = &[
    ("FD-FSIM", "frankensim"),
    ("FD-ASUP", "asupersync"),
    ("FD-FSQL", "frankensqlite"),
    ("FD-FT", "frankentorch"),
    ("FD-CUDA", "cudarc"),
    ("FD-FSYM", "frankensympy"),
    ("FD-FLN", "franken_lean"),
    ("FD-FMCP", "fastmcp_rust"),
    ("FD-FNP", "franken_numpy"),
    ("FD-FSCI", "frankenscipy"),
    ("FD-FTUI", "frankentui"),
    ("FD-F3D", "franken_threed"),
    ("FD-FDGR", "drone reconstruction"),
    ("FD-FTX", "franken_textiles"),
    ("FD-FFW", "franken_firmware"),
];

/// Stack-lock extension hook (`N33a-03` [`LockHook`]) requiring every
/// `[[foundation]]` row to declare `required_at`, `optional_at`, and
/// `firewall_cells` (empty arrays/tables are allowed).
#[derive(Debug, Clone, Copy, Default)]
pub struct FirewallLockHook;

impl LockHook for FirewallLockHook {
    fn validate(&self, lock: &StackLock) -> Result<(), LockError> {
        for row in &lock.foundations {
            if row.required_at.is_none() {
                return Err(LockError::new(
                    1,
                    "missing-firewall-field",
                    row.id.as_str(),
                    "required_at",
                    "every foundation row must declare `required_at` (empty array allowed; N33b-01)",
                ));
            }
            if row.optional_at.is_none() {
                return Err(LockError::new(
                    1,
                    "missing-firewall-field",
                    row.id.as_str(),
                    "optional_at",
                    "every foundation row must declare `optional_at` (empty array allowed; N33b-01)",
                ));
            }
            if row.firewall_cells.is_none() {
                return Err(LockError::new(
                    1,
                    "missing-firewall-field",
                    row.id.as_str(),
                    "firewall_cells",
                    "every foundation row must declare `firewall_cells` (empty table allowed; N33b-01)",
                ));
            }
        }
        Ok(())
    }
}

/// Returns `true` when at least one foundation row carries any firewall key.
#[must_use]
pub fn any_row_has_firewall_fields(lock: &StackLock) -> bool {
    lock.foundations.iter().any(|row| {
        row.required_at.is_some() || row.optional_at.is_some() || row.firewall_cells.is_some()
    })
}

/// Classification of a required foundation at a reviewed milestone (`N33b-01` §3 item 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum RequiredClass {
    Admitted,
    FallbackAdopted,
    Missing,
}

impl RequiredClass {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Admitted => "admitted",
            Self::FallbackAdopted => "fallback-adopted",
            Self::Missing => "missing",
        }
    }
}

/// Classification of an optional foundation at a reviewed milestone (`N33b-01` §3 item 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum OptionalClass {
    Admitted,
    NotAdmitted,
}

impl OptionalClass {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Admitted => "admitted",
            Self::NotAdmitted => "not-admitted",
        }
    }

    #[must_use]
    pub const fn status_text(self) -> &'static str {
        match self {
            Self::Admitted => "admitted",
            Self::NotAdmitted => "used only if admitted: not admitted",
        }
    }
}

/// One classified required foundation entry for the milestone report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequiredEntry {
    pub id: String,
    pub name: String,
    pub admission_gate: String,
    pub cell: String,
    pub class: RequiredClass,
    pub kill_gate: Option<String>,
    pub fallback: String,
}

/// One classified optional foundation entry for the milestone report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionalEntry {
    pub id: String,
    pub name: String,
    pub admission_gate: String,
    pub cell: String,
    pub class: OptionalClass,
}

/// One M0 owed-admission entry (`N33b-01` AC7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct M0OwedAdmission {
    pub id: String,
    pub label: String,
    pub gate: String,
    pub detail: String,
    pub class: RequiredClass,
}

/// Complete deterministic evaluation of the dependency firewall for one milestone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirewallEvaluation {
    pub milestone: Milestone,
    pub stack_lock_digest: String,
    pub required_admitted: Vec<RequiredEntry>,
    pub required_fallback_adopted: Vec<RequiredEntry>,
    pub required_missing: Vec<RequiredEntry>,
    pub optional: Vec<OptionalEntry>,
    pub m0_owed_admissions: Vec<M0OwedAdmission>,
    pub table_markdown: String,
    pub rendered_report: String,
    pub stale_admissions_checked: usize,
    pub findings: Vec<Finding>,
    pub kinds: Vec<(String, Option<String>)>,
}

/// Minimal parsed gate projection from `registries/gates.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct GatePartRow {
    milestone: Option<Milestone>,
    status: String,
    kill_gate: Option<String>,
    fallback: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct GateRow {
    id: String,
    milestone: Option<Milestone>,
    parts: Vec<GatePartRow>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct GateFile {
    retired_ids: BTreeSet<String>,
    gates: BTreeMap<String, GateRow>,
}

fn parse_gates_file(bytes: &[u8]) -> Result<GateFile, String> {
    let root =
        toml::parse(bytes).map_err(|e| format!("failed parsing registries/gates.toml: {e}"))?;
    let mut retired_ids = BTreeSet::new();
    if let Some(TomlValue::Array(items)) = root.get("retired_ids") {
        for item in items {
            if let TomlValue::Str(s) = &item.value {
                retired_ids.insert(s.clone());
            }
        }
    }

    let mut gates = BTreeMap::new();
    if let Some(TomlValue::Array(gate_items)) = root.get("gate") {
        for item in gate_items {
            let TomlValue::Table(tbl) = &item.value else {
                continue;
            };
            let Some(id) = tbl.get("id").and_then(TomlValue::as_str) else {
                continue;
            };
            let gate_milestone = tbl
                .get("milestone")
                .and_then(TomlValue::as_str)
                .and_then(|s| Milestone::parse(s, id).ok());
            let mut parts = Vec::new();
            if let Some(TomlValue::Array(part_items)) = tbl.get("part") {
                for p in part_items {
                    let TomlValue::Table(ptbl) = &p.value else {
                        continue;
                    };
                    let pm = ptbl
                        .get("milestone")
                        .and_then(TomlValue::as_str)
                        .and_then(|s| Milestone::parse(s, id).ok());
                    let status = ptbl
                        .get("status")
                        .and_then(TomlValue::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_owned();
                    let kill_gate = ptbl
                        .get("kill_gate")
                        .and_then(TomlValue::as_str)
                        .map(|s| s.trim().to_owned())
                        .filter(|s| !s.is_empty());
                    let fallback = ptbl
                        .get("fallback")
                        .and_then(TomlValue::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_owned();
                    parts.push(GatePartRow {
                        milestone: pm,
                        status,
                        kill_gate,
                        fallback,
                    });
                }
            }
            gates.insert(
                id.to_owned(),
                GateRow {
                    id: id.to_owned(),
                    milestone: gate_milestone,
                    parts,
                },
            );
        }
    }

    Ok(GateFile { retired_ids, gates })
}

/// Infer the active milestone from `registries/gates.toml` (earliest `M0..=M8`
/// having any gate part whose status is neither `"pass"` nor `"no-claim"`,
/// defaulting to `M0`).
fn infer_current_milestone(gates: &GateFile) -> Milestone {
    let mut active: Option<Milestone> = None;
    for row in gates.gates.values() {
        for part in &row.parts {
            let st = part.status.as_str();
            if st == "pass" || st == "no-claim" {
                continue;
            }
            if let Some(m) = part.milestone.or(row.milestone) {
                active = Some(match active {
                    Some(cur) => cur.min(m),
                    None => m,
                });
            }
        }
    }
    active.unwrap_or(Milestone::M0)
}

/// Expand a [`GateRef`] (`INT-CUDA-01` or `INT-FSIM-01..18`) into sorted
/// concrete gate IDs, skipping retired IDs (such as `INT-FSIM-12`).
#[must_use]
pub fn expand_gate_ref(gate: &GateRef, retired: &BTreeSet<String>) -> Vec<String> {
    if gate.is_none() {
        return Vec::new();
    }
    let raw = gate.as_str();
    let Some((left, right)) = raw.split_once("..") else {
        return if retired.contains(raw) {
            Vec::new()
        } else {
            vec![raw.to_owned()]
        };
    };
    let Some((prefix, start_s)) = left.rsplit_once('-') else {
        return vec![raw.to_owned()];
    };
    let (Ok(start), Ok(end)) = (start_s.parse::<u32>(), right.parse::<u32>()) else {
        return vec![raw.to_owned()];
    };
    let width = start_s.len();
    let mut out = Vec::new();
    for n in start..=end {
        let id = format!("{prefix}-{n:0width$}");
        if !retired.contains(&id) {
            out.push(id);
        }
    }
    out
}

fn is_parenthesized_cell(cell: &str) -> bool {
    let trimmed = cell.trim();
    trimmed.starts_with('(') && trimmed.ends_with(')')
}

/// Returns `true` when `row` is required at `milestone` under the firewall
/// table rules (`M0` is implicit for every foundation whose `firewall_cells`
/// carries a non-parenthesized `M0` admission cell).
#[must_use]
pub fn is_required_at(row: &Foundation, milestone: Milestone) -> bool {
    if row
        .required_at
        .as_ref()
        .is_some_and(|ms| ms.contains(&milestone))
    {
        return true;
    }
    if milestone == Milestone::M0
        && let Some(cells) = &row.firewall_cells
        && let Some(cell) = cells.get(&Milestone::M0)
        && !cell.trim().is_empty()
        && !is_parenthesized_cell(cell)
    {
        return true;
    }
    false
}

/// Returns `true` when `row` is optional ("used if admitted") at `milestone`.
#[must_use]
pub fn is_optional_at(row: &Foundation, milestone: Milestone) -> bool {
    row.optional_at
        .as_ref()
        .is_some_and(|ms| ms.contains(&milestone))
}

fn effective_required_milestones(row: &Foundation) -> BTreeSet<Milestone> {
    let mut set = BTreeSet::new();
    if let Some(req) = &row.required_at {
        for &m in req {
            set.insert(m);
        }
    }
    if is_required_at(row, Milestone::M0) {
        set.insert(Milestone::M0);
    }
    set
}

fn extract_kill_gate_from_fallback(fallback: &str) -> Option<String> {
    let mut out = Vec::new();
    for tok in fallback.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-')) {
        if tok.starts_with("KILL-") && tok.len() > 5 {
            out.push(tok.to_owned());
        }
    }
    out.sort();
    out.dedup();
    if out.is_empty() {
        None
    } else {
        Some(out.join(", "))
    }
}

/// Classify a single gate row at milestone `M` based on its parts due at `<= M`
/// (falling back to all parts if none is explicitly marked `<= M`).
fn classify_gate_row(
    row: &GateRow,
    milestone: Milestone,
) -> (RequiredClass, Option<String>, String) {
    let mut relevant: Vec<&GatePartRow> = row
        .parts
        .iter()
        .filter(|p| {
            p.milestone
                .or(row.milestone)
                .is_some_and(|m| m <= milestone)
        })
        .collect();
    if relevant.is_empty() {
        relevant = row.parts.iter().collect();
    }
    if relevant.is_empty() {
        return (RequiredClass::Missing, None, String::new());
    }
    if relevant.iter().all(|p| p.status == "pass") {
        return (RequiredClass::Admitted, None, String::new());
    }
    for part in &relevant {
        let is_killed = part.status == "killed"
            || part.status == "killed: fallback adopted"
            || part.status.starts_with("killed:");
        if is_killed && !part.fallback.trim().is_empty() {
            return (
                RequiredClass::FallbackAdopted,
                part.kill_gate.clone(),
                part.fallback.clone(),
            );
        }
    }
    (RequiredClass::Missing, None, String::new())
}

/// Classify a foundation across all non-retired gate IDs named by its
/// `admission_gate` at milestone `M`.
fn classify_foundation(
    row: &Foundation,
    milestone: Milestone,
    gates: &GateFile,
) -> (RequiredClass, Option<String>, String) {
    let expanded = expand_gate_ref(&row.admission_gate, &gates.retired_ids);
    if expanded.is_empty() {
        return (
            RequiredClass::Missing,
            extract_kill_gate_from_fallback(&row.fallback),
            row.fallback.clone(),
        );
    }

    // Collect existing gate rows due at `<= milestone`; fall back to all matching rows.
    // Any non-retired gate ID absent from `registries/gates.toml` prevents `Admitted`.
    let all_present: Vec<&GateRow> = expanded
        .iter()
        .filter_map(|id| gates.gates.get(id))
        .collect();
    if all_present.is_empty() {
        return (
            RequiredClass::Missing,
            extract_kill_gate_from_fallback(&row.fallback),
            row.fallback.clone(),
        );
    }
    let has_missing_gate = all_present.len() < expanded.len();
    let mut due: Vec<&GateRow> = all_present
        .iter()
        .copied()
        .filter(|g| {
            g.parts
                .iter()
                .any(|p| p.milestone.or(g.milestone).is_some_and(|m| m <= milestone))
                || g.milestone.is_some_and(|m| m <= milestone)
        })
        .collect();
    if due.is_empty() {
        due = all_present;
    }

    let mut all_pass = !has_missing_gate;
    let mut adopted: Option<(Option<String>, String)> = None;
    for gate in &due {
        let (cls, kg, fb) = classify_gate_row(gate, milestone);
        match cls {
            RequiredClass::Admitted => {}
            RequiredClass::FallbackAdopted => {
                all_pass = false;
                if adopted.is_none() {
                    adopted = Some((kg, fb));
                }
            }
            RequiredClass::Missing => {
                all_pass = false;
            }
        }
    }

    if all_pass {
        (RequiredClass::Admitted, None, row.fallback.clone())
    } else if let Some((kg, fb)) = adopted {
        let kill_gate = kg.or_else(|| extract_kill_gate_from_fallback(&row.fallback));
        let fallback = if fb.is_empty() {
            row.fallback.clone()
        } else {
            fb
        };
        (RequiredClass::FallbackAdopted, kill_gate, fallback)
    } else {
        (
            RequiredClass::Missing,
            extract_kill_gate_from_fallback(&row.fallback),
            row.fallback.clone(),
        )
    }
}

/// Render the §33.7 dependency-firewall table in canonical 15-row order from
/// `franken-stack.lock` (invariant to foundation row ordering in the file).
#[must_use]
pub fn render_firewall_table(lock: &StackLock) -> String {
    let mut out = String::new();
    out.push_str("| Foundation | M0 | M1 | M2 | M3 | M4 | M5 | M6 | M7 | M8 |\n");
    out.push_str("|---|---|---|---|---|---|---|---|---|---|\n");

    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for &(id, label) in FIREWALL_TABLE_ROWS {
        if let Some(row) = lock.foundation(id) {
            seen.insert(row.id.as_str());
            let cells = row.firewall_cells.as_ref();
            if cells.is_none_or(BTreeMap::is_empty) {
                continue;
            }
            write_table_row(&mut out, label, cells);
        }
    }

    // Any additional non-empty firewall row not in the canonical 15-row order
    // is rendered deterministically sorted by foundation ID.
    let mut extras: Vec<&Foundation> = lock
        .foundations
        .iter()
        .filter(|r| !seen.contains(r.id.as_str()))
        .filter(|r| r.firewall_cells.as_ref().is_some_and(|c| !c.is_empty()))
        .collect();
    extras.sort_by(|a, b| a.id.cmp(&b.id));
    for row in extras {
        write_table_row(&mut out, &row.name, row.firewall_cells.as_ref());
    }

    out
}

fn write_table_row(out: &mut String, label: &str, cells: Option<&BTreeMap<Milestone, String>>) {
    let _ = write!(out, "| {label}");
    for m in Milestone::ALL {
        let cell = cells
            .and_then(|c| c.get(&m))
            .map(String::as_str)
            .unwrap_or("");
        let _ = write!(out, " | {cell}");
    }
    out.push_str(" |\n");
}

fn display_label_for(row: &Foundation) -> &str {
    FIREWALL_TABLE_ROWS
        .iter()
        .find(|&&(id, _)| id == row.id.as_str())
        .map_or(row.name.as_str(), |&(_, label)| label)
}

fn sort_key_for_id(id: &str) -> (usize, &str) {
    let pos = FIREWALL_TABLE_ROWS
        .iter()
        .position(|&(known, _)| known == id)
        .unwrap_or(FIREWALL_TABLE_ROWS.len());
    (pos, id)
}

fn collect_required_admission_targets(
    repo_root: &Path,
    required_fds: &BTreeSet<String>,
) -> Vec<UseTarget> {
    let (records, _) = admission::load_all_records(repo_root);
    let mut targets = BTreeSet::new();
    for stored in records {
        if !required_fds.contains(&stored.record.foundation) {
            continue;
        }
        let fd = &stored.record.foundation;
        for crate_name in &stored.record.covers.crates {
            targets.insert(UseTarget::Crate {
                fd: fd.clone(),
                crate_name: crate_name.clone(),
            });
        }
        for group in &stored.record.covers.groups {
            targets.insert(UseTarget::Group {
                fd: fd.clone(),
                group: group.clone(),
            });
        }
        if let Some(tool) = &stored.record.covers.tool {
            targets.insert(UseTarget::Tool {
                fd: fd.clone(),
                tool: tool.name.clone(),
            });
        }
    }
    targets.into_iter().collect()
}

fn render_human_firewall_report(eval: &FirewallEvaluation) -> String {
    let milestone = eval.milestone;
    let stack_lock_digest = eval.stack_lock_digest.as_str();
    let required_admitted = eval.required_admitted.as_slice();
    let required_fallback_adopted = eval.required_fallback_adopted.as_slice();
    let required_missing = eval.required_missing.as_slice();
    let optional = eval.optional.as_slice();
    let m0_owed = eval.m0_owed_admissions.as_slice();
    let table_markdown = eval.table_markdown.as_str();
    let mut out = String::new();
    let _ = writeln!(out, "Dependency Firewall Report ({milestone})");
    let _ = writeln!(out, "stack_lock_digest: {stack_lock_digest}");
    let _ = writeln!(
        out,
        "counts: required_admitted={} required_fallback_adopted={} required_missing={} optional_admitted={} optional_not_admitted={}",
        required_admitted.len(),
        required_fallback_adopted.len(),
        required_missing.len(),
        optional
            .iter()
            .filter(|o| o.class == OptionalClass::Admitted)
            .count(),
        optional
            .iter()
            .filter(|o| o.class == OptionalClass::NotAdmitted)
            .count(),
    );

    if milestone == Milestone::M0 && !m0_owed.is_empty() {
        let _ = writeln!(out, "\nM0 owed admissions ({}):", m0_owed.len());
        for item in m0_owed {
            let _ = writeln!(
                out,
                "  - {} ({}) [{}]: {} — {}",
                item.label,
                item.gate,
                item.class.as_str(),
                item.id,
                item.detail
            );
        }
    }

    let _ = writeln!(
        out,
        "\nRequired and admitted ({}):",
        required_admitted.len()
    );
    if required_admitted.is_empty() {
        out.push_str("  (none)\n");
    } else {
        for r in required_admitted {
            let _ = writeln!(
                out,
                "  - {} ({}, {}): {}",
                r.name, r.id, r.admission_gate, r.cell
            );
        }
    }

    let not_admitted_count = required_fallback_adopted.len() + required_missing.len();
    let _ = writeln!(out, "\nRequired and not admitted ({not_admitted_count}):");
    if not_admitted_count == 0 {
        out.push_str("  (none)\n");
    } else {
        for r in required_fallback_adopted
            .iter()
            .chain(required_missing.iter())
        {
            let kg = r.kill_gate.as_deref().unwrap_or("none");
            let _ = writeln!(
                out,
                "  - {} ({}, {}) [{}]: kill_gate={} | fallback={}",
                r.name,
                r.id,
                r.admission_gate,
                r.class.as_str(),
                kg,
                r.fallback
            );
        }
    }

    let _ = writeln!(out, "\nOptional ({}):", optional.len());
    if optional.is_empty() {
        out.push_str("  (none)\n");
    } else {
        for o in optional {
            let _ = writeln!(
                out,
                "  - {} ({}, {}): {} [{}]",
                o.name,
                o.id,
                o.admission_gate,
                o.class.status_text(),
                o.cell
            );
        }
    }

    out.push_str("\nDependency Firewall Table:\n");
    out.push_str(table_markdown);
    out
}

/// Evaluate the dependency firewall against `franken-stack.lock`,
/// `registries/gates.toml`, and `receipts/admissions/` (via
/// `stack::admission::never_inherited`).
pub fn evaluate_firewall(
    repo_root: &Path,
    milestone_override: Option<Milestone>,
) -> Result<FirewallEvaluation, CheckError> {
    let lock_path = repo_root.join("franken-stack.lock");
    let gates_path = repo_root.join("registries/gates.toml");

    let stack_lock = match lock::load_with_hooks(&lock_path, &[&FirewallLockHook]) {
        Ok(l) => l,
        Err(err) => {
            let finding = Finding {
                rule: RULE_LOCK_SCHEMA,
                subject: err.row.clone(),
                path: "franken-stack.lock".to_owned(),
                line: None,
                message: err.to_string(),
                repair: "fix franken-stack.lock so every foundation row carries valid required_at, optional_at, and firewall_cells".to_owned(),
            };
            let fd = if err.row == "<root>" {
                None
            } else {
                Some(err.row.clone())
            };
            let milestone = milestone_override.unwrap_or(Milestone::M0);
            return Ok(FirewallEvaluation {
                milestone,
                stack_lock_digest: String::new(),
                required_admitted: Vec::new(),
                required_fallback_adopted: Vec::new(),
                required_missing: Vec::new(),
                optional: Vec::new(),
                m0_owed_admissions: Vec::new(),
                table_markdown: String::new(),
                rendered_report: String::new(),
                stale_admissions_checked: 0,
                findings: vec![finding],
                kinds: vec![(err.kind.to_owned(), fd)],
            });
        }
    };

    let stack_lock_digest = bytes_to_lower_hex(&stack_lock.digest());
    let table_markdown = render_firewall_table(&stack_lock);

    let gates_bytes = match fs::read(&gates_path) {
        Ok(b) => b,
        Err(err) => {
            let finding = Finding {
                rule: RULE_FIREWALL,
                subject: "registries/gates.toml".to_owned(),
                path: "registries/gates.toml".to_owned(),
                line: None,
                message: format!("failed reading registries/gates.toml: {err}"),
                repair: "restore registries/gates.toml".to_owned(),
            };
            let milestone = milestone_override.unwrap_or(Milestone::M0);
            return Ok(FirewallEvaluation {
                milestone,
                stack_lock_digest,
                required_admitted: Vec::new(),
                required_fallback_adopted: Vec::new(),
                required_missing: Vec::new(),
                optional: Vec::new(),
                m0_owed_admissions: Vec::new(),
                table_markdown,
                rendered_report: String::new(),
                stale_admissions_checked: 0,
                findings: vec![finding],
                kinds: vec![("firewall.gates-parse".to_owned(), None)],
            });
        }
    };

    let gates = match parse_gates_file(&gates_bytes) {
        Ok(g) => g,
        Err(msg) => {
            let finding = Finding {
                rule: RULE_FIREWALL,
                subject: "registries/gates.toml".to_owned(),
                path: "registries/gates.toml".to_owned(),
                line: None,
                message: msg,
                repair: "fix registries/gates.toml syntax so it conforms to frob.gates/1"
                    .to_owned(),
            };
            let milestone = milestone_override.unwrap_or(Milestone::M0);
            return Ok(FirewallEvaluation {
                milestone,
                stack_lock_digest,
                required_admitted: Vec::new(),
                required_fallback_adopted: Vec::new(),
                required_missing: Vec::new(),
                optional: Vec::new(),
                m0_owed_admissions: Vec::new(),
                table_markdown,
                rendered_report: String::new(),
                stale_admissions_checked: 0,
                findings: vec![finding],
                kinds: vec![("firewall.gates-parse".to_owned(), None)],
            });
        }
    };

    let milestone = milestone_override.unwrap_or_else(|| infer_current_milestone(&gates));

    let mut findings: Vec<Finding> = Vec::new();
    let mut kinds: Vec<(String, Option<String>)> = Vec::new();

    // ------------------------------------------------------------------------
    // Check 1: Every required foundation names an admission gate present in
    // registries/gates.toml.
    // ------------------------------------------------------------------------
    for row in &stack_lock.foundations {
        let req_ms = effective_required_milestones(row);
        if req_ms.is_empty() {
            continue;
        }
        let expanded = expand_gate_ref(&row.admission_gate, &gates.retired_ids);
        if row.admission_gate.is_none() || expanded.is_empty() {
            findings.push(Finding {
                rule: RULE_FIREWALL,
                subject: row.id.as_str().to_owned(),
                path: "franken-stack.lock".to_owned(),
                line: None,
                message: format!(
                    "required foundation `{}` ({}) declares no admission gate (`{}`)",
                    row.id, row.name, row.admission_gate
                ),
                repair: format!(
                    "assign a valid INT-* admission_gate to `{}` in franken-stack.lock and register it in registries/gates.toml",
                    row.id
                ),
            });
            kinds.push((
                "firewall.missing-admission-gate".to_owned(),
                Some(row.id.as_str().to_owned()),
            ));
            continue;
        }
        let missing_gates: Vec<&str> = expanded
            .iter()
            .filter(|id| !gates.gates.contains_key(id.as_str()))
            .map(String::as_str)
            .collect();
        if !missing_gates.is_empty() {
            findings.push(Finding {
                rule: RULE_FIREWALL,
                subject: row.id.as_str().to_owned(),
                path: "registries/gates.toml".to_owned(),
                line: None,
                message: format!(
                    "required foundation `{}` ({}) references admission gate(s) absent from registries/gates.toml: {}",
                    row.id,
                    row.name,
                    missing_gates.join(", ")
                ),
                repair: format!(
                    "register {} in registries/gates.toml or correct admission_gate on `{}` in franken-stack.lock",
                    missing_gates.join(", "),
                    row.id
                ),
            });
            kinds.push((
                "firewall.missing-admission-gate".to_owned(),
                Some(row.id.as_str().to_owned()),
            ));
        }
    }

    // ------------------------------------------------------------------------
    // Check 4: Frozen M1 required set == {FD-FSIM, FD-ASUP, FD-FSQL}, and
    // critical_path == true agrees identically with M1 required_at.
    // ------------------------------------------------------------------------
    let expected_m1: BTreeSet<&str> = FROZEN_M1_REQUIRED.iter().copied().collect();
    let actual_m1: BTreeSet<&str> = stack_lock
        .foundations
        .iter()
        .filter(|r| {
            r.required_at
                .as_ref()
                .is_some_and(|ms| ms.contains(&Milestone::M1))
        })
        .map(|r| r.id.as_str())
        .collect();
    if actual_m1 != expected_m1 {
        let got: Vec<&str> = actual_m1.iter().copied().collect();
        let want: Vec<&str> = expected_m1.iter().copied().collect();
        findings.push(Finding {
            rule: RULE_FIREWALL,
            subject: "M1".to_owned(),
            path: "franken-stack.lock".to_owned(),
            line: None,
            message: format!(
                "M1 required foundations drifted from the frozen set: got [{}], expected [{}]",
                got.join(", "),
                want.join(", ")
            ),
            repair: "restore M1 required_at to exactly {FD-ASUP, FD-FSIM, FD-FSQL} (frankensim, asupersync, frankensqlite)".to_owned(),
        });
        kinds.push(("firewall.m1-required-set".to_owned(), None));
    }

    let critical_set: BTreeSet<&str> = stack_lock
        .foundations
        .iter()
        .filter(|r| r.critical_path)
        .map(|r| r.id.as_str())
        .collect();
    if critical_set != actual_m1 {
        let crit: Vec<&str> = critical_set.iter().copied().collect();
        let m1v: Vec<&str> = actual_m1.iter().copied().collect();
        findings.push(Finding {
            rule: RULE_FIREWALL,
            subject: "critical_path".to_owned(),
            path: "franken-stack.lock".to_owned(),
            line: None,
            message: format!(
                "critical_path=true rows [{}] disagree with M1 required_at rows [{}]",
                crit.join(", "),
                m1v.join(", ")
            ),
            repair: "keep critical_path = true identical to the M1 required_at set in franken-stack.lock".to_owned(),
        });
        kinds.push(("firewall.critical-path-mismatch".to_owned(), None));
    }

    // ------------------------------------------------------------------------
    // Check 5: Last five rows never required; parenthesized cells never marked
    // required; fastmcp_rust M7 stays optional.
    // ------------------------------------------------------------------------
    for &id in LAST_FIVE_NON_CRITICAL {
        if let Some(row) = stack_lock.foundation(id)
            && row.required_at.as_ref().is_some_and(|ms| !ms.is_empty())
        {
            findings.push(Finding {
                rule: RULE_FIREWALL,
                subject: row.id.as_str().to_owned(),
                path: "franken-stack.lock".to_owned(),
                line: None,
                message: format!(
                    "non-critical foundation `{}` ({}) must have empty required_at, found {:?}",
                    row.id,
                    row.name,
                    row.required_at.as_deref().unwrap_or(&[])
                ),
                repair: format!("set required_at = [] on `{}` in franken-stack.lock", row.id),
            });
            kinds.push((
                "firewall.last-five-required".to_owned(),
                Some(row.id.as_str().to_owned()),
            ));
        }
    }

    for row in &stack_lock.foundations {
        if let (Some(req), Some(cells)) = (&row.required_at, &row.firewall_cells) {
            for &m in req {
                if let Some(cell) = cells.get(&m)
                    && is_parenthesized_cell(cell)
                {
                    findings.push(Finding {
                        rule: RULE_FIREWALL,
                        subject: format!("{}:{}", row.id, m),
                        path: "franken-stack.lock".to_owned(),
                        line: None,
                        message: format!(
                            "parenthesized firewall cell `{cell}` at {m} for `{}` ({}) is marked required instead of optional",
                            row.id, row.name
                        ),
                        repair: format!(
                            "move `{m}` from required_at to optional_at on `{}` in franken-stack.lock",
                            row.id
                        ),
                    });
                    kinds.push((
                        "firewall.parenthesized-required".to_owned(),
                        Some(row.id.as_str().to_owned()),
                    ));
                }
            }
        }
    }

    if let Some(fmcp) = stack_lock.foundation("FD-FMCP")
        && fmcp
            .required_at
            .as_ref()
            .is_some_and(|ms| ms.contains(&Milestone::M7))
    {
        findings.push(Finding {
            rule: RULE_FIREWALL,
            subject: "FD-FMCP:M7".to_owned(),
            path: "franken-stack.lock".to_owned(),
            line: None,
            message: "fastmcp_rust (FD-FMCP) must list M7 in optional_at and never in required_at (N33b-01 / N40-07 DESIGN)".to_owned(),
            repair: "remove M7 from required_at and keep M7 in optional_at on FD-FMCP".to_owned(),
        });
        kinds.push((
            "firewall.parenthesized-required".to_owned(),
            Some("FD-FMCP".to_owned()),
        ));
    }

    // ------------------------------------------------------------------------
    // Check 2: Total classification at the reviewed milestone.
    // ------------------------------------------------------------------------
    let mut sorted_rows: Vec<&Foundation> = stack_lock.foundations.iter().collect();
    sorted_rows.sort_by(|a, b| sort_key_for_id(a.id.as_str()).cmp(&sort_key_for_id(b.id.as_str())));

    let mut required_admitted = Vec::new();
    let mut required_fallback_adopted = Vec::new();
    let mut required_missing = Vec::new();
    let mut optional = Vec::new();
    let mut required_fd_ids = BTreeSet::new();

    for row in &sorted_rows {
        let cell = row
            .firewall_cells
            .as_ref()
            .and_then(|c| c.get(&milestone))
            .cloned()
            .unwrap_or_default();

        if is_required_at(row, milestone) {
            required_fd_ids.insert(row.id.as_str().to_owned());
            let (class, kill_gate, fallback) = classify_foundation(row, milestone, &gates);
            let entry = RequiredEntry {
                id: row.id.as_str().to_owned(),
                name: display_label_for(row).to_owned(),
                admission_gate: row.admission_gate.as_str().to_owned(),
                cell,
                class,
                kill_gate,
                fallback,
            };
            match class {
                RequiredClass::Admitted => required_admitted.push(entry),
                RequiredClass::FallbackAdopted => required_fallback_adopted.push(entry),
                RequiredClass::Missing => required_missing.push(entry),
            }
        } else if is_optional_at(row, milestone) {
            let (raw_class, _, _) = classify_foundation(row, milestone, &gates);
            let class = if raw_class == RequiredClass::Admitted {
                OptionalClass::Admitted
            } else {
                OptionalClass::NotAdmitted
            };
            optional.push(OptionalEntry {
                id: row.id.as_str().to_owned(),
                name: display_label_for(row).to_owned(),
                admission_gate: row.admission_gate.as_str().to_owned(),
                cell,
                class,
            });
        }
    }

    // Populate M0 owed admissions list (AC7: toolchain + the 8 M0 foundations).
    let mut m0_owed_admissions = Vec::new();
    if milestone == Milestone::M0 {
        let tc_class = gates
            .gates
            .get("INT-TOOLCHAIN-01")
            .map_or(RequiredClass::Missing, |g| {
                classify_gate_row(g, Milestone::M0).0
            });
        m0_owed_admissions.push(M0OwedAdmission {
            id: "WORKSPACE".to_owned(),
            label: "toolchain".to_owned(),
            gate: "INT-TOOLCHAIN-01".to_owned(),
            detail: "choose and record the one workspace toolchain T".to_owned(),
            class: tc_class,
        });
        for entry in required_admitted
            .iter()
            .chain(required_fallback_adopted.iter())
            .chain(required_missing.iter())
        {
            let detail = match entry.id.as_str() {
                "FD-FSIM" => {
                    "path consumption, the file-by-file tests, the worker fallback (INT-FSIM-01..18)"
                        .to_owned()
                }
                "FD-FT" => "FrankenTorch's Metal gateway (admit (Metal))".to_owned(),
                _ => entry.cell.clone(),
            };
            m0_owed_admissions.push(M0OwedAdmission {
                id: entry.id.clone(),
                label: entry.name.clone(),
                gate: entry.admission_gate.clone(),
                detail,
                class: entry.class,
            });
        }
    }

    // ------------------------------------------------------------------------
    // Check 3: Stale admission check delegated exclusively to
    // `stack::admission::never_inherited` (N33a-07). Zero local pin/receipt
    // comparison is performed here.
    // ------------------------------------------------------------------------
    let mut stale_scope_fds = required_fd_ids;
    for row in &stack_lock.foundations {
        if row.required_at.as_ref().is_some_and(|ms| !ms.is_empty()) {
            stale_scope_fds.insert(row.id.as_str().to_owned());
        }
    }
    let targets = collect_required_admission_targets(repo_root, &stale_scope_fds);
    let stale_admissions_checked = targets.len();
    let ni_report = admission::never_inherited(repo_root, &stack_lock, Some(&targets))
        .map_err(|e| CheckError::Fault(format!("never_inherited failed: {e}")))?;
    for af in ni_report.findings {
        if af.kind == "admission-stale" {
            findings.push(Finding {
                rule: af.rule,
                subject: af.subject,
                path: af.path,
                line: None,
                message: af.message,
                repair: af.repair,
            });
            kinds.push((af.kind.to_owned(), af.fd));
        }
    }

    let mut eval = FirewallEvaluation {
        milestone,
        stack_lock_digest,
        required_admitted,
        required_fallback_adopted,
        required_missing,
        optional,
        m0_owed_admissions,
        table_markdown,
        rendered_report: String::new(),
        stale_admissions_checked,
        findings,
        kinds,
    };
    eval.rendered_report = render_human_firewall_report(&eval);
    Ok(eval)
}

fn required_entry_to_fact(e: &RequiredEntry) -> FactValue {
    let mut m = BTreeMap::new();
    m.insert("id".to_owned(), FactValue::str(&e.id));
    m.insert("name".to_owned(), FactValue::str(&e.name));
    m.insert(
        "admission_gate".to_owned(),
        FactValue::str(&e.admission_gate),
    );
    m.insert("cell".to_owned(), FactValue::str(&e.cell));
    m.insert("class".to_owned(), FactValue::str(e.class.as_str()));
    m.insert(
        "kill_gate".to_owned(),
        e.kill_gate
            .as_deref()
            .map_or(FactValue::Null, FactValue::str),
    );
    m.insert("fallback".to_owned(), FactValue::str(&e.fallback));
    FactValue::Object(m)
}

fn optional_entry_to_fact(e: &OptionalEntry) -> FactValue {
    let mut m = BTreeMap::new();
    m.insert("id".to_owned(), FactValue::str(&e.id));
    m.insert("name".to_owned(), FactValue::str(&e.name));
    m.insert(
        "admission_gate".to_owned(),
        FactValue::str(&e.admission_gate),
    );
    m.insert("cell".to_owned(), FactValue::str(&e.cell));
    m.insert("class".to_owned(), FactValue::str(e.class.as_str()));
    m.insert(
        "status_text".to_owned(),
        FactValue::str(e.class.status_text()),
    );
    FactValue::Object(m)
}

fn m0_owed_to_fact(e: &M0OwedAdmission) -> FactValue {
    let mut m = BTreeMap::new();
    m.insert("id".to_owned(), FactValue::str(&e.id));
    m.insert("label".to_owned(), FactValue::str(&e.label));
    m.insert("gate".to_owned(), FactValue::str(&e.gate));
    m.insert("detail".to_owned(), FactValue::str(&e.detail));
    m.insert("class".to_owned(), FactValue::str(e.class.as_str()));
    FactValue::Object(m)
}

/// Run `cargo xtask check-stack --report firewall [--milestone M<n>]`.
pub fn run_firewall_report(
    repo_root: &Path,
    milestone_override: Option<Milestone>,
) -> Result<CheckOutcome, CheckError> {
    let eval = evaluate_firewall(repo_root, milestone_override)?;

    let mut facts = BTreeMap::new();
    facts.insert("schema".to_owned(), FactValue::str(FIREWALL_FACTS_SCHEMA));
    facts.insert(
        "milestone".to_owned(),
        FactValue::str(eval.milestone.as_str()),
    );
    facts.insert(
        "stack_lock_digest".to_owned(),
        FactValue::str(&eval.stack_lock_digest),
    );
    facts.insert(
        "required_admitted_count".to_owned(),
        FactValue::int_usize(eval.required_admitted.len()),
    );
    facts.insert(
        "required_fallback_adopted_count".to_owned(),
        FactValue::int_usize(eval.required_fallback_adopted.len()),
    );
    facts.insert(
        "required_missing_count".to_owned(),
        FactValue::int_usize(eval.required_missing.len()),
    );
    let optional_admitted_count = eval
        .optional
        .iter()
        .filter(|o| o.class == OptionalClass::Admitted)
        .count();
    let optional_not_admitted_count = eval.optional.len() - optional_admitted_count;
    facts.insert(
        "optional_admitted_count".to_owned(),
        FactValue::int_usize(optional_admitted_count),
    );
    facts.insert(
        "optional_not_admitted_count".to_owned(),
        FactValue::int_usize(optional_not_admitted_count),
    );
    facts.insert(
        "required_admitted".to_owned(),
        FactValue::Array(
            eval.required_admitted
                .iter()
                .map(required_entry_to_fact)
                .collect(),
        ),
    );
    facts.insert(
        "required_fallback_adopted".to_owned(),
        FactValue::Array(
            eval.required_fallback_adopted
                .iter()
                .map(required_entry_to_fact)
                .collect(),
        ),
    );
    facts.insert(
        "required_missing".to_owned(),
        FactValue::Array(
            eval.required_missing
                .iter()
                .map(required_entry_to_fact)
                .collect(),
        ),
    );
    let not_admitted: Vec<FactValue> = eval
        .required_fallback_adopted
        .iter()
        .chain(eval.required_missing.iter())
        .map(required_entry_to_fact)
        .collect();
    facts.insert(
        "required_not_admitted".to_owned(),
        FactValue::Array(not_admitted),
    );
    facts.insert(
        "optional".to_owned(),
        FactValue::Array(eval.optional.iter().map(optional_entry_to_fact).collect()),
    );
    facts.insert(
        "m0_owed_admissions".to_owned(),
        FactValue::Array(
            eval.m0_owed_admissions
                .iter()
                .map(m0_owed_to_fact)
                .collect(),
        ),
    );
    facts.insert(
        "stale_admissions_checked".to_owned(),
        FactValue::int_usize(eval.stale_admissions_checked),
    );
    facts.insert(
        "table_markdown".to_owned(),
        FactValue::str(&eval.table_markdown),
    );
    facts.insert(
        "rendered_report".to_owned(),
        FactValue::str(&eval.rendered_report),
    );
    let kind_facts: Vec<FactValue> = eval
        .kinds
        .iter()
        .map(|(k, fd)| {
            let mut m = BTreeMap::new();
            m.insert("kind".to_owned(), FactValue::str(k));
            m.insert(
                "fd".to_owned(),
                fd.as_deref().map_or(FactValue::Null, FactValue::str),
            );
            FactValue::Object(m)
        })
        .collect();
    facts.insert("kinds".to_owned(), FactValue::Array(kind_facts));

    Ok(CheckOutcome {
        findings: eval.findings,
        facts,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn repo_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .expect("canonicalize repo root")
    }

    #[test]
    fn committed_lock_passes_firewall_hook_and_m0_evaluation() {
        let root = repo_root();
        let lock = lock::load_with_hooks(&root.join("franken-stack.lock"), &[&FirewallLockHook])
            .expect("committed franken-stack.lock passes FirewallLockHook");
        assert_eq!(lock.foundations.len(), 18);

        let eval = evaluate_firewall(&root, Some(Milestone::M0)).expect("evaluate M0 firewall");
        assert!(
            eval.findings.is_empty(),
            "expected zero findings on real tree at M0, got: {:?}",
            eval.findings
        );
        assert_eq!(eval.m0_owed_admissions.len(), 9);
        assert_eq!(eval.m0_owed_admissions[0].label, "toolchain");
    }

    #[test]
    fn firewall_hook_rejects_missing_optional_at() {
        let raw = "toolchain = \"nightly-2026-08-31\"\n\n\
            [[foundation]]\n\
            id = \"FD-FSIM\"\n\
            name = \"frankensim\"\n\
            posture = \"consume-path\"\n\
            path = \"../frankensim\"\n\
            git_rev = \"08e9195c6faea3363377b7fdfb6d6b07f5b552f3\"\n\
            confined_to = [\"frob-fsim\"]\n\
            admission_gate = \"INT-FSIM-01\"\n\
            fallback = \"KILL-FSIM\"\n\
            required_at = [\"M1\"]\n\
            firewall_cells = { M1 = \"referee\" }\n";
        let parsed = lock::parse_bytes(raw.as_bytes()).expect("core parse succeeds");
        let err = FirewallLockHook
            .validate(&parsed)
            .expect_err("hook must reject missing optional_at");
        assert_eq!(err.kind, "missing-firewall-field");
        assert_eq!(err.key, "optional_at");
    }

    #[test]
    fn classify_foundation_refuses_admitted_when_unretired_gate_missing() {
        let raw = "toolchain = \"nightly-2026-08-31\"\n\n\
            [[foundation]]\n\
            id = \"FD-ASUP\"\n\
            name = \"asupersync\"\n\
            posture = \"consume-path\"\n\
            path = \"../asupersync\"\n\
            git_rev = \"08e9195c6faea3363377b7fdfb6d6b07f5b552f3\"\n\
            confined_to = [\"frob-core\"]\n\
            admission_gate = \"INT-ASUP-01..02\"\n\
            fallback = \"KILL-ASUP\"\n\
            required_at = [\"M0\"]\n\
            optional_at = []\n\
            firewall_cells = { M0 = \"runtime\" }\n";
        let parsed = lock::parse_bytes(raw.as_bytes()).expect("parse lock");
        let row = &parsed.foundations[0];

        let mut gates = GateFile {
            retired_ids: BTreeSet::new(),
            gates: BTreeMap::from([(
                "INT-ASUP-01".to_owned(),
                GateRow {
                    id: "INT-ASUP-01".to_owned(),
                    milestone: Some(Milestone::M0),
                    parts: vec![GatePartRow {
                        milestone: Some(Milestone::M0),
                        status: "pass".to_owned(),
                        kill_gate: None,
                        fallback: String::new(),
                    }],
                },
            )]),
        };

        // INT-ASUP-02 is unretired and missing from gates.toml -> must NOT be Admitted.
        let (cls_missing, _, _) = classify_foundation(row, Milestone::M0, &gates);
        assert_eq!(cls_missing, RequiredClass::Missing);

        // Retiring INT-ASUP-02 makes INT-ASUP-01 the complete active gate set -> Admitted.
        gates.retired_ids.insert("INT-ASUP-02".to_owned());
        let (cls_admitted, _, _) = classify_foundation(row, Milestone::M0, &gates);
        assert_eq!(cls_admitted, RequiredClass::Admitted);
    }
}
