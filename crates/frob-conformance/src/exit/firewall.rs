#![deny(unsafe_code)]

//! Dependency firewall at each milestone exit (`N40-07`, §43.2, §40.1 rule 7, §40.2, §33.6, §33.7).
//!
//! Applies the dependency firewall data of `N33b-01` (`franken-stack.lock`) and the per-use,
//! per-pin admission check of `N33a-07` (`stack::admission::never_inherited`) to a milestone's
//! actual resolved dependency graph and calendar (`registries/milestones.toml`):
//!
//! 1. By-milestone view (`firewall_view`): renders the nine-row firewall table directly from
//!    `franken-stack.lock` (`required_at`, `optional_at`, `firewall_cells`) and
//!    `registries/milestones.toml` (`needs_note`, `if_missing`), with no foundation lists stored
//!    in `registries/milestones.toml`.
//! 2. Admission parts per exit (`admission_parts_per_exit`): agrees with `registries/gates.toml`
//!    (`[23, 4, 2, 6, 0, 4, 2, 0, 0]`, sum 41).
//! 3. Six-step exit check (`evaluate_firewall_exit`):
//!    - Step 1: compute `U`, the sibling packages and `frob-fsim` airlock feature groups reachable
//!      from the milestone's targets (`cargo metadata --format-version 1`), including test targets.
//!    - Step 2: compute `A(Mn)` cumulatively from `franken-stack.lock`; emit
//!      `foundation-outside-firewall` naming the package/group and the pulling crate.
//!    - Step 3: delegate per-use and per-pin checks (`unadmitted-use`, `admission-stale`)
//!      exclusively to `N33a-07`'s `stack::admission::never_inherited` via
//!      `xtask check-stack --report never-inherited`. This module contains no second
//!      implementation of either check.
//!    - Step 4: milestone half of never-inherited (`admission-inherited`): verify at least one
//!      covering record returned by step 3 carries a pin (`sibling_rev` and `toolchain`) valid at
//!      a commit inside `first(u)` where `u` was actually enabled/present.
//!    - Step 5: missing foundations (`missing-foundation-without-route`): required foundations
//!      classed `missing` block unless their `if_missing.routes` kill ADR or variant record is on
//!      record; `fallback-adopted` needs its kill ADR only; optional foundations never block.
//!    - Step 6: M7 freeze-window audit (`pin-moved-during-freeze`): verify identical sibling pins
//!      and toolchain `T` across `[freeze].opened..=[freeze].closed` and verify every campaign
//!      run carries `[freeze].receipt`, listing voided runs otherwise.
//! 4. Exit report section (`render_foundations_section`): renders the `"Foundations"` section.
//!
//! Determinism class D0; zero `unsafe`; prints nothing (rule L-7); read-only on sibling checkouts;
//! never deletes files or directories (AGENTS.md Rule 6).

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use frob_core::id::hash_blob;
use frob_core::json::{self, Json, Limits};
use frob_core::registry::toml::{self, Table, Value as TomlValue};

use crate::e2e::json::{JsonValue, obj};
use crate::exit::query::{EXPECTED_ADMISSION_LOAD, VariantRecord, compute_load_table};
use crate::exit::review::{AttachedCheckPayload, CheckBlock, CheckWarning};
use crate::gates_v0::GATES_PATH;
use crate::register::milestones::{MILESTONES_PATH, MilestoneId, MilestoneRegistry};
use crate::register::row::parse_milestone_ord;
use crate::register::validate::{Kind, Register, parse_register_bytes};
use crate::verbs::to_canonical_json;

/// Schema identifier for the full structured exit-firewall JSON report.
pub const EXIT_FIREWALL_SCHEMA: &str = "frob.exit-firewall/1";

/// Schema expected from `xtask check-stack --report never-inherited --json`.
pub const DELEGATED_NEVER_INHERITED_SCHEMA: &str = "frob.check-stack.never-inherited/1";

/// Repository-relative path of `franken-stack.lock`.
pub const STACK_LOCK_PATH: &str = "franken-stack.lock";

/// Closed finding kinds produced by `firewall(Mn)`.
pub const KIND_OUTSIDE_FIREWALL: &str = "foundation-outside-firewall";
pub const KIND_ADMISSION_INHERITED: &str = "admission-inherited";
pub const KIND_MISSING_ROUTE: &str = "missing-foundation-without-route";
pub const KIND_PIN_MOVED_FREEZE: &str = "pin-moved-during-freeze";
pub const KIND_DIRTY_SIBLING: &str = "dirty-sibling-checkout";

/// The ten `frob-fsim` airlock feature groups (`N33a-11`).
pub const FSIM_AIRLOCK_GROUPS: &[&str] = &[
    "referee",
    "geometry",
    "ledger",
    "optimize",
    "stats",
    "spectral",
    "actuation",
    "structure",
    "multiphysics",
    "harness",
];

/// Canonical foundation display order and display names for the nine-row by-milestone view
/// (`N40-07` §1, matching Plan §43.2).
const VIEW_ORDER: &[(&str, &str)] = &[
    ("FD-FSIM", "FrankenSim"),
    ("FD-ASUP", "asupersync"),
    ("FD-FSQL", "FrankenSQLite"),
    ("FD-CUDA", "`cudarc`"),
    ("FD-FT", "FrankenTorch"),
    ("FD-FSYM", "FrankenSymPy"),
    ("FD-FLN", "franken_lean"),
    ("FD-FMCP", "fastmcp_rust"),
    ("FD-FNP", "franken_numpy"),
    ("FD-FSCI", "frankenscipy"),
    ("FD-FTUI", "frankentui"),
    ("FD-F3D", "franken_threed"),
    ("FD-FDGR", "Drone reconstruction"),
    ("FD-FTX", "franken_textiles"),
    ("FD-FFW", "franken_firmware"),
];

/// First milestone where each `frob-fsim` airlock group is allowed by the firewall table.
#[must_use]
pub fn airlock_group_first_milestone(group: &str) -> Option<MilestoneId> {
    match group {
        "referee" | "geometry" | "ledger" | "harness" => Some(MilestoneId::M0),
        "actuation" => Some(MilestoneId::M1),
        "optimize" | "stats" | "spectral" => Some(MilestoneId::M3),
        "structure" => Some(MilestoneId::M5),
        "multiphysics" => Some(MilestoneId::M6),
        _ => None,
    }
}

fn view_sort_key(fd: &str) -> (usize, &str) {
    let idx = VIEW_ORDER
        .iter()
        .position(|&(id, _)| id == fd)
        .unwrap_or(VIEW_ORDER.len());
    (idx, fd)
}

fn display_name_for<'a>(fd: &str, fallback_name: &'a str) -> &'a str {
    VIEW_ORDER
        .iter()
        .find(|&&(id, _)| id == fd)
        .map_or(fallback_name, |&(_, label)| label)
}

// ---------------------------------------------------------------------------
// Read-only projection of `franken-stack.lock` (`N33a-02`, `N33b-01`, `N33b-03`)
// ---------------------------------------------------------------------------

/// Hooked `[freeze]` record read from `franken-stack.lock` at M7 (`N33b-03`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FreezeRecord {
    pub campaign: String,
    pub receipt: String,
    pub opened: String,
    pub closed: String,
    pub reason: String,
}

/// Read-only projection of one `[[foundation]]` row in `franken-stack.lock`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundationLockRow {
    pub id: String,
    pub name: String,
    pub path: Option<String>,
    pub git_rev: Option<String>,
    pub version: Option<String>,
    pub features: Vec<String>,
    pub admission_gate: String,
    pub fallback: String,
    pub first_needed: Option<MilestoneId>,
    pub critical_path: bool,
    pub required_at: Vec<MilestoneId>,
    pub optional_at: Vec<MilestoneId>,
    pub firewall_cells: BTreeMap<MilestoneId, String>,
}

impl FoundationLockRow {
    /// True when this foundation is required at `milestone` (`N33b-01` semantics:
    /// explicit `required_at` membership, or non-parenthesized `M0` admission cell at `M0`).
    #[must_use]
    pub fn is_required_at(&self, milestone: MilestoneId) -> bool {
        if self.required_at.contains(&milestone) {
            return true;
        }
        if milestone == MilestoneId::M0
            && let Some(cell) = self.firewall_cells.get(&MilestoneId::M0)
        {
            let trimmed = cell.trim();
            return !trimmed.is_empty() && !(trimmed.starts_with('(') && trimmed.ends_with(')'));
        }
        false
    }

    /// True when this foundation is optional ("uses if admitted") at `milestone`.
    #[must_use]
    pub fn is_optional_at(&self, milestone: MilestoneId) -> bool {
        self.optional_at.contains(&milestone)
    }
}

/// Read-only projection of `franken-stack.lock` used by `N40-07`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackLockView {
    pub toolchain: String,
    pub raw_digest: String,
    pub foundations: Vec<FoundationLockRow>,
    pub freeze: Option<FreezeRecord>,
}

impl StackLockView {
    /// Load `franken-stack.lock` from disk.
    pub fn load(path: &Path) -> Result<Self, String> {
        let bytes = fs::read(path).map_err(|e| format!("read `{}`: {e}", path.display()))?;
        Self::parse_bytes(&bytes)
    }

    /// Parse `franken-stack.lock` strictly via `frob_core::registry::toml`.
    pub fn parse_bytes(bytes: &[u8]) -> Result<Self, String> {
        let root = toml::parse(bytes).map_err(|e| format!("parse franken-stack.lock: {e}"))?;
        let toolchain = root
            .get("toolchain")
            .and_then(TomlValue::as_str)
            .ok_or_else(|| "franken-stack.lock missing top-level `toolchain`".to_owned())?
            .to_owned();

        let freeze = root
            .get("freeze")
            .and_then(TomlValue::as_table)
            .map(parse_freeze_table)
            .transpose()?;

        let mut foundations = Vec::new();
        if let Some(arr) = root.get("foundation").and_then(TomlValue::as_array) {
            for (idx, sp) in arr.iter().enumerate() {
                let tbl = sp
                    .value
                    .as_table()
                    .ok_or_else(|| format!("foundation[{idx}] must be a table"))?;
                foundations.push(parse_foundation_row(tbl, idx)?);
            }
        }

        Ok(Self {
            toolchain,
            raw_digest: hash_blob(bytes).to_hex(),
            foundations,
            freeze,
        })
    }

    /// Look up a foundation row by `FD-*` identifier.
    #[must_use]
    pub fn foundation(&self, fd: &str) -> Option<&FoundationLockRow> {
        self.foundations.iter().find(|r| r.id == fd)
    }

    /// Deterministic BLAKE3 digest over `toolchain` and every foundation's `(id, git_rev, version)`
    /// in sorted order. Invariant to `[freeze].closed` being filled when closing a freeze window.
    #[must_use]
    pub fn pins_digest(&self) -> String {
        let mut buf = String::new();
        let _ = writeln!(buf, "toolchain={}", self.toolchain);
        let mut sorted: Vec<&FoundationLockRow> = self.foundations.iter().collect();
        sorted.sort_by(|a, b| a.id.cmp(&b.id));
        for f in sorted {
            let _ = writeln!(
                buf,
                "{}|rev={}|ver={}",
                f.id,
                f.git_rev.as_deref().unwrap_or(""),
                f.version.as_deref().unwrap_or("")
            );
        }
        hash_blob(buf.as_bytes()).to_hex()
    }
}

fn parse_freeze_table(tbl: &Table) -> Result<FreezeRecord, String> {
    let str_field = |k: &str| {
        tbl.get(k)
            .and_then(TomlValue::as_str)
            .map(str::to_owned)
            .unwrap_or_default()
    };
    Ok(FreezeRecord {
        campaign: str_field("campaign"),
        receipt: str_field("receipt"),
        opened: str_field("opened"),
        closed: str_field("closed"),
        reason: str_field("reason"),
    })
}

fn parse_milestone_list(tbl: &Table, key: &str, ctx: &str) -> Result<Vec<MilestoneId>, String> {
    let Some(arr) = tbl.get(key).and_then(TomlValue::as_array) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let s = item
            .value
            .as_str()
            .ok_or_else(|| format!("{ctx}.{key}: expected string milestone"))?;
        let m =
            MilestoneId::parse(s).ok_or_else(|| format!("{ctx}.{key}: invalid milestone `{s}`"))?;
        out.push(m);
    }
    Ok(out)
}

fn parse_foundation_row(tbl: &Table, idx: usize) -> Result<FoundationLockRow, String> {
    let id = tbl
        .get("id")
        .and_then(TomlValue::as_str)
        .ok_or_else(|| format!("foundation[{idx}] missing `id`"))?
        .to_owned();
    let name = tbl
        .get("name")
        .and_then(TomlValue::as_str)
        .ok_or_else(|| format!("foundation `{id}` missing `name`"))?
        .to_owned();
    let path = tbl
        .get("path")
        .and_then(TomlValue::as_str)
        .map(str::to_owned);
    let git_rev = tbl
        .get("git_rev")
        .and_then(TomlValue::as_str)
        .map(str::to_owned);
    let version = tbl
        .get("version")
        .and_then(TomlValue::as_str)
        .map(str::to_owned);
    let features = tbl
        .get("features")
        .and_then(TomlValue::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|sp| sp.value.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let admission_gate = tbl
        .get("admission_gate")
        .and_then(TomlValue::as_str)
        .unwrap_or("none")
        .to_owned();
    let fallback = tbl
        .get("fallback")
        .and_then(TomlValue::as_str)
        .unwrap_or("")
        .to_owned();
    let first_needed = tbl
        .get("first_needed")
        .and_then(TomlValue::as_str)
        .and_then(MilestoneId::parse);
    let critical_path = tbl
        .get("critical_path")
        .and_then(TomlValue::as_bool)
        .unwrap_or(false);
    let required_at = parse_milestone_list(tbl, "required_at", &id)?;
    let optional_at = parse_milestone_list(tbl, "optional_at", &id)?;

    let mut firewall_cells = BTreeMap::new();
    if let Some(cells) = tbl.get("firewall_cells").and_then(TomlValue::as_table) {
        for (k, v) in cells.iter() {
            if let Some(ms) = MilestoneId::parse(k)
                && let Some(txt) = v.value.as_str()
            {
                firewall_cells.insert(ms, txt.to_owned());
            }
        }
    }

    Ok(FoundationLockRow {
        id,
        name,
        path,
        git_rev,
        version,
        features,
        admission_gate,
        fallback,
        first_needed,
        critical_path,
        required_at,
        optional_at,
        firewall_cells,
    })
}

// ---------------------------------------------------------------------------
// Part 1: By-milestone view rendered from `franken-stack.lock` + `milestones.toml`
// ---------------------------------------------------------------------------

/// One foundation item rendered inside a milestone's `"Needs"` or `"Uses if admitted"` cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirewallViewEntry {
    pub fd: String,
    pub display_name: String,
    pub cell: String,
}

/// One row of the nine-row by-milestone dependency-firewall view (`N40-07` §1, `KA-866`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirewallViewRow {
    pub milestone: MilestoneId,
    pub needs: Vec<FirewallViewEntry>,
    pub needs_note: String,
    pub uses_if_admitted: Vec<FirewallViewEntry>,
    pub if_missing_text: String,
    pub if_missing_routes: Vec<String>,
}

impl FirewallViewRow {
    /// Render the `"Needs"` cell text from `needs` and `needs_note`.
    #[must_use]
    pub fn render_needs_cell(&self) -> String {
        let mut parts: Vec<String> = self
            .needs
            .iter()
            .map(|e| format_view_entry(e, false))
            .collect();
        if !self.needs_note.trim().is_empty() {
            parts.push(self.needs_note.trim().to_owned());
        }
        if parts.is_empty() {
            "—".to_owned()
        } else {
            parts.join(", ")
        }
    }

    /// Render the `"Uses if admitted"` cell text from `uses_if_admitted`.
    #[must_use]
    pub fn render_uses_if_admitted_cell(&self) -> String {
        if self.uses_if_admitted.is_empty() {
            "—".to_owned()
        } else {
            self.uses_if_admitted
                .iter()
                .map(|e| format_view_entry(e, true))
                .collect::<Vec<_>>()
                .join(", ")
        }
    }
}

fn strip_outer_parens(s: &str) -> &str {
    let t = s.trim();
    t.strip_prefix('(')
        .and_then(|inner| inner.strip_suffix(')'))
        .unwrap_or(t)
}

fn format_view_entry(entry: &FirewallViewEntry, is_optional: bool) -> String {
    let detail = if is_optional {
        strip_outer_parens(&entry.cell)
    } else {
        entry.cell.trim()
    };
    if detail.is_empty() {
        entry.display_name.clone()
    } else {
        format!("{} ({detail})", entry.display_name)
    }
}

/// Build the nine-row by-milestone dependency-firewall view purely from `franken-stack.lock`
/// (membership and cell text) and `registries/milestones.toml` (`needs_note` and `if_missing`).
///
/// Foundations with an empty `firewall_cells` map (pattern-only rows outside the 15-row table,
/// such as `FD-FJAX`, `FD-FKER`, `FD-FSS`) do not occupy cells in the printed table while still
/// participating in [`allowed_foundations`].
#[must_use]
pub fn firewall_view(lock: &StackLockView, milestones: &MilestoneRegistry) -> Vec<FirewallViewRow> {
    let mut rows = Vec::with_capacity(MilestoneId::ALL.len());
    for ms in MilestoneId::ALL {
        let mrow = milestones.row(ms);

        let mut req_rows: Vec<&FoundationLockRow> = lock
            .foundations
            .iter()
            .filter(|f| f.required_at.contains(&ms))
            .collect();
        req_rows.sort_by(|a, b| view_sort_key(&a.id).cmp(&view_sort_key(&b.id)));
        let needs = req_rows
            .into_iter()
            .map(|f| FirewallViewEntry {
                fd: f.id.clone(),
                display_name: display_name_for(&f.id, &f.name).to_owned(),
                cell: f.firewall_cells.get(&ms).cloned().unwrap_or_default(),
            })
            .collect();

        let mut opt_rows: Vec<&FoundationLockRow> = lock
            .foundations
            .iter()
            .filter(|f| f.optional_at.contains(&ms) && !f.firewall_cells.is_empty())
            .collect();
        opt_rows.sort_by(|a, b| view_sort_key(&a.id).cmp(&view_sort_key(&b.id)));
        let uses_if_admitted = opt_rows
            .into_iter()
            .map(|f| FirewallViewEntry {
                fd: f.id.clone(),
                display_name: display_name_for(&f.id, &f.name).to_owned(),
                cell: f.firewall_cells.get(&ms).cloned().unwrap_or_default(),
            })
            .collect();

        rows.push(FirewallViewRow {
            milestone: ms,
            needs,
            needs_note: mrow.needs_note.clone(),
            uses_if_admitted,
            if_missing_text: mrow.if_missing.text.clone(),
            if_missing_routes: mrow.if_missing.routes.clone(),
        });
    }
    rows
}

/// Render the nine-row by-milestone view as a deterministic Markdown table (`N40-07` §1).
#[must_use]
pub fn render_firewall_view_markdown(rows: &[FirewallViewRow]) -> String {
    let mut out = String::new();
    out.push_str("| M | Needs | Uses if admitted | If a foundation is missing |\n");
    out.push_str("|---|---|---|---|\n");
    for row in rows {
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} |",
            row.milestone.as_str(),
            row.render_needs_cell(),
            row.render_uses_if_admitted_cell(),
            row.if_missing_text.trim()
        );
    }
    out
}

// ---------------------------------------------------------------------------
// Part 2: Admission parts first needed per exit (`registries/gates.toml`)
// ---------------------------------------------------------------------------

/// Group every admission gate part in `registries/gates.toml` by the exit milestone at which it
/// is first due (`[23, 4, 2, 6, 0, 4, 2, 0, 0]`, sum 41; `N40-07` §2, `KA-867`).
#[must_use]
pub fn admission_parts_per_exit(register: &Register) -> [Vec<String>; 9] {
    let mut buckets: [Vec<String>; 9] = std::array::from_fn(|_| Vec::new());
    for g in &register.gates {
        if g.effective_kind() != Kind::Admission {
            continue;
        }
        if g.parts.is_empty() {
            if let Some(m) = g.milestone.as_deref().and_then(parse_milestone_ord) {
                buckets[m as usize].push(g.id.clone());
            }
        } else {
            for p in &g.parts {
                let ms_str = if p.milestone.trim().is_empty() {
                    g.milestone.as_deref().unwrap_or("")
                } else {
                    p.milestone.as_str()
                };
                if let Some(m) = parse_milestone_ord(ms_str) {
                    buckets[m as usize].push(g.id.clone());
                }
            }
        }
    }
    for b in &mut buckets {
        b.sort();
    }
    buckets
}

/// Verify that the per-exit admission part counts agree with `EXPECTED_ADMISSION_LOAD`
/// (`[23, 4, 2, 6, 0, 4, 2, 0, 0]`, sum 41) and with [`compute_load_table`].
pub fn validate_admission_parts_per_exit(register: &Register) -> Result<[Vec<String>; 9], String> {
    let buckets = admission_parts_per_exit(register);
    let counts: [usize; 9] = std::array::from_fn(|i| buckets[i].len());
    if counts != EXPECTED_ADMISSION_LOAD {
        return Err(format!(
            "admission parts per exit {counts:?} disagree with expected {EXPECTED_ADMISSION_LOAD:?}"
        ));
    }
    let lt = compute_load_table(register);
    if lt.admission != counts {
        return Err(format!(
            "admission parts per exit {counts:?} disagree with load table {:?}",
            lt.admission
        ));
    }
    Ok(buckets)
}

// ---------------------------------------------------------------------------
// Part 3, Step 1: Reachable uses `U` from `cargo metadata --format-version 1`
// ---------------------------------------------------------------------------

/// One foundation use target (matching `xtask::stack::admission::UseTarget`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FirewallUse {
    Crate { fd: String, crate_name: String },
    Group { fd: String, group: String },
    Tool { fd: String, tool: String },
}

impl FirewallUse {
    #[must_use]
    pub fn fd(&self) -> &str {
        match self {
            Self::Crate { fd, .. } | Self::Group { fd, .. } | Self::Tool { fd, .. } => fd,
        }
    }

    #[must_use]
    pub fn kind_str(&self) -> &'static str {
        match self {
            Self::Crate { .. } => "crate",
            Self::Group { .. } => "group",
            Self::Tool { .. } => "tool",
        }
    }

    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Self::Crate { crate_name, .. } => crate_name,
            Self::Group { group, .. } => group,
            Self::Tool { tool, .. } => tool,
        }
    }

    #[must_use]
    pub fn subject(&self) -> String {
        format!("{}:{}", self.fd(), self.name())
    }
}

/// Edge provenance recording which workspace crate (and whether via test/dev dependency) pulled
/// a foundation use into `U`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct UseEdge {
    pub pulling_crate: String,
    pub manifest_path: String,
    pub test_only: bool,
}

/// Parsed subset of `cargo metadata --format-version 1` JSON needed for `firewall(Mn)`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CargoMetadataGraph {
    pub packages: BTreeMap<String, MetadataPackage>,
    pub workspace_members: Vec<String>,
    pub resolve_nodes: BTreeMap<String, MetadataResolveNode>,
}

/// One package entry in `cargo metadata` JSON.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetadataPackage {
    pub id: String,
    pub name: String,
    pub manifest_path: String,
    pub is_workspace_member: bool,
}

/// One resolved dependency edge inside `resolve.nodes[].deps[]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetadataDepEdge {
    pub pkg_id: String,
    pub dev_only: bool,
}

/// One resolved node inside `cargo metadata` `resolve.nodes[]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetadataResolveNode {
    pub id: String,
    pub deps: Vec<MetadataDepEdge>,
    pub features: Vec<String>,
}

impl CargoMetadataGraph {
    /// Parse raw `cargo metadata --format-version 1` JSON bytes strictly via `frob_core::json`.
    pub fn parse_json_bytes(bytes: &[u8]) -> Result<Self, String> {
        let adm = json::admit(bytes, &Limits::default())
            .map_err(|e| format!("parse cargo metadata JSON: {e}"))?;
        let root = &adm.root().value;

        let mut workspace_members = Vec::new();
        let mut ws_set = BTreeSet::new();
        if let Some(arr) = root.get("workspace_members").and_then(|v| v.as_array()) {
            for item in arr {
                if let Some(id) = item.as_str() {
                    workspace_members.push(id.to_owned());
                    ws_set.insert(id.to_owned());
                }
            }
        }

        let mut packages = BTreeMap::new();
        let pkgs_arr = root
            .get("packages")
            .and_then(|v| v.as_array())
            .ok_or_else(|| "cargo metadata JSON missing `packages` array".to_owned())?;
        for (idx, sp) in pkgs_arr.iter().enumerate() {
            let id = sp
                .get("id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| format!("packages[{idx}] missing `id`"))?
                .to_owned();
            let name = sp
                .get("name")
                .and_then(|v| v.as_str())
                .ok_or_else(|| format!("packages[{idx}] missing `name`"))?
                .to_owned();
            let manifest_path = sp
                .get("manifest_path")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned();
            let is_workspace_member = ws_set.contains(&id);
            packages.insert(
                id.clone(),
                MetadataPackage {
                    id,
                    name,
                    manifest_path,
                    is_workspace_member,
                },
            );
        }

        let mut resolve_nodes = BTreeMap::new();
        if let Some(resolve) = root.get("resolve")
            && let Some(nodes) = resolve.get("nodes").and_then(|v| v.as_array())
        {
            for sp in nodes {
                let Some(id) = sp.get("id").and_then(|v| v.as_str()) else {
                    continue;
                };
                let mut deps = Vec::new();
                if let Some(dep_arr) = sp.get("deps").and_then(|v| v.as_array()) {
                    for d in dep_arr {
                        let Some(pkg_id) = d.get("pkg").and_then(|v| v.as_str()) else {
                            continue;
                        };
                        let dev_only = parse_dep_kinds_dev_only(d);
                        deps.push(MetadataDepEdge {
                            pkg_id: pkg_id.to_owned(),
                            dev_only,
                        });
                    }
                } else if let Some(dep_ids) = sp.get("dependencies").and_then(|v| v.as_array()) {
                    for d in dep_ids {
                        if let Some(pkg_id) = d.as_str() {
                            deps.push(MetadataDepEdge {
                                pkg_id: pkg_id.to_owned(),
                                dev_only: false,
                            });
                        }
                    }
                }
                let features = sp
                    .get("features")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|f| f.as_str().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default();
                resolve_nodes.insert(
                    id.to_owned(),
                    MetadataResolveNode {
                        id: id.to_owned(),
                        deps,
                        features,
                    },
                );
            }
        }

        Ok(Self {
            packages,
            workspace_members,
            resolve_nodes,
        })
    }

    /// Run `cargo metadata --format-version 1 --locked --offline` against `manifest_path`.
    pub fn load_from_cargo(manifest_path: &Path, all_features: bool) -> Result<Self, String> {
        let mut cmd = Command::new("cargo");
        cmd.args([
            "metadata",
            "--format-version",
            "1",
            "--locked",
            "--offline",
            "--manifest-path",
        ]);
        cmd.arg(manifest_path);
        if all_features {
            cmd.arg("--all-features");
        }
        let output = cmd
            .output()
            .map_err(|e| format!("spawn cargo metadata: {e}"))?;
        if !output.status.success() {
            return Err(format!(
                "cargo metadata failed (exit {:?}): {}",
                output.status.code(),
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        Self::parse_json_bytes(&output.stdout)
    }

    /// Lightweight fallback graph built strictly from workspace `crates/*/Cargo.toml` manifests
    /// when a synthetic scratch directory has no `Cargo.lock` for `cargo metadata --locked`.
    #[must_use]
    pub fn from_workspace_manifests(root: &Path) -> Self {
        let mut graph = Self::default();
        let crates_dir = root.join("crates");
        let Ok(rd) = fs::read_dir(&crates_dir) else {
            return graph;
        };
        let mut dirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        dirs.sort();
        for dir in dirs {
            let mpath = dir.join("Cargo.toml");
            let Ok(bytes) = fs::read(&mpath) else {
                continue;
            };
            let Ok(tbl) = toml::parse(&bytes) else {
                continue;
            };
            let crate_name = tbl
                .get("package")
                .and_then(TomlValue::as_table)
                .and_then(|p| p.get("name"))
                .and_then(TomlValue::as_str)
                .map(str::to_owned)
                .or_else(|| dir.file_name().and_then(|s| s.to_str()).map(str::to_owned))
                .unwrap_or_else(|| "unknown".to_owned());
            let ws_id = format!("ws:{crate_name}");
            let rel_manifest = mpath
                .strip_prefix(root)
                .unwrap_or(&mpath)
                .to_string_lossy()
                .replace('\\', "/");
            graph.workspace_members.push(ws_id.clone());
            graph.packages.insert(
                ws_id.clone(),
                MetadataPackage {
                    id: ws_id.clone(),
                    name: crate_name.clone(),
                    manifest_path: rel_manifest,
                    is_workspace_member: true,
                },
            );

            let mut deps = Vec::new();
            for (section, dev_only) in [("dependencies", false), ("dev-dependencies", true)] {
                if let Some(dtbl) = tbl.get(section).and_then(TomlValue::as_table) {
                    for (dep_key, sp) in dtbl.iter() {
                        let pkg_name = sp
                            .value
                            .as_table()
                            .and_then(|t| t.get("package"))
                            .and_then(TomlValue::as_str)
                            .unwrap_or(dep_key);
                        let is_opt = sp
                            .value
                            .as_table()
                            .and_then(|t| t.get("optional"))
                            .and_then(TomlValue::as_bool)
                            .unwrap_or(false);
                        if is_opt {
                            continue;
                        }
                        let dep_path = sp
                            .value
                            .as_table()
                            .and_then(|t| t.get("path"))
                            .and_then(TomlValue::as_str)
                            .unwrap_or("");
                        let dep_id = format!("dep:{pkg_name}");
                        graph
                            .packages
                            .entry(dep_id.clone())
                            .or_insert_with(|| MetadataPackage {
                                id: dep_id.clone(),
                                name: pkg_name.to_owned(),
                                manifest_path: dep_path.to_owned(),
                                is_workspace_member: false,
                            });
                        deps.push(MetadataDepEdge {
                            pkg_id: dep_id,
                            dev_only,
                        });
                    }
                }
            }

            let mut features = Vec::new();
            if crate_name == "frob-fsim"
                && let Some(ftbl) = tbl.get("features").and_then(TomlValue::as_table)
                && let Some(defaults) = ftbl.get("default").and_then(TomlValue::as_array)
            {
                for item in defaults {
                    if let Some(f) = item.value.as_str() {
                        features.push(f.to_owned());
                    }
                }
            }

            graph.resolve_nodes.insert(
                ws_id.clone(),
                MetadataResolveNode {
                    id: ws_id,
                    deps,
                    features,
                },
            );
        }
        graph
    }
}

fn parse_dep_kinds_dev_only(dep_json: &Json<'_>) -> bool {
    let Some(kinds) = dep_json.get("dep_kinds").and_then(|v| v.as_array()) else {
        return false;
    };
    if kinds.is_empty() {
        return false;
    }
    kinds
        .iter()
        .all(|k| k.get("kind").and_then(|v| v.as_str()) == Some("dev"))
}

/// Map a package's name and `manifest_path` to its foundation `FD-*` identifier in `lock`.
#[must_use]
pub fn classify_package_foundation(
    pkg_name: &str,
    manifest_path: &str,
    lock: &StackLockView,
) -> Option<String> {
    let norm_path = manifest_path.replace('\\', "/");

    // 1. Check foundation path prefixes (longest path first so `../asupersync/franken_kernel`
    //    beats `../asupersync`).
    let mut path_candidates: Vec<(&str, &str)> = lock
        .foundations
        .iter()
        .filter_map(|f| {
            let p = f.path.as_deref()?;
            let trimmed = p.trim_start_matches("../").trim_matches('/');
            if trimmed.is_empty() {
                None
            } else {
                Some((trimmed, f.id.as_str()))
            }
        })
        .collect();
    path_candidates.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.1.cmp(b.1)));
    for (dir_pat, fd) in path_candidates {
        let needle = format!("/{dir_pat}/");
        if norm_path.contains(&needle)
            || norm_path.starts_with(&format!("{dir_pat}/"))
            || norm_path.starts_with(&format!("../{dir_pat}/"))
            || norm_path.contains(&format!("../{dir_pat}/"))
        {
            return Some(fd.to_owned());
        }
    }

    // 2. Direct package name match against lock foundation names.
    for f in &lock.foundations {
        if f.name == pkg_name || f.name.replace('_', "-") == pkg_name {
            return Some(f.id.clone());
        }
    }

    // 3. Well-known sibling crate prefixes.
    let by_prefix: Option<&str> = if pkg_name == "cudarc" || pkg_name.starts_with("cudarc-") {
        Some("FD-CUDA")
    } else if pkg_name == "franken-kernel" || pkg_name == "franken-evidence" {
        Some("FD-FKER")
    } else if pkg_name == "asupersync" || pkg_name.starts_with("asupersync-") {
        Some("FD-ASUP")
    } else if pkg_name == "fsqlite" || pkg_name.starts_with("fsqlite-") {
        Some("FD-FSQL")
    } else if pkg_name.starts_with("fs-") {
        Some("FD-FSIM")
    } else if pkg_name.starts_with("ft-") || pkg_name == "frankentorch" {
        Some("FD-FT")
    } else if pkg_name.starts_with("fnp-") {
        Some("FD-FNP")
    } else if pkg_name.starts_with("fsci-") {
        Some("FD-FSCI")
    } else if pkg_name.starts_with("fsym-") {
        Some("FD-FSYM")
    } else if pkg_name == "fastmcp" || pkg_name.starts_with("fastmcp-") {
        Some("FD-FMCP")
    } else if pkg_name == "ftui" || pkg_name.starts_with("ftui-") {
        Some("FD-FTUI")
    } else if pkg_name.starts_with("f3d-") || pkg_name == "franken-threed" {
        Some("FD-F3D")
    } else if pkg_name.starts_with("fdgr-") {
        Some("FD-FDGR")
    } else if pkg_name.starts_with("fj-") || pkg_name == "frankenjax" {
        Some("FD-FJAX")
    } else if pkg_name.starts_with("fln-") || pkg_name == "franken-lean" {
        Some("FD-FLN")
    } else if pkg_name.starts_with("ftx-") {
        Some("FD-FTX")
    } else if pkg_name.starts_with("ffw-") {
        Some("FD-FFW")
    } else if pkg_name.starts_with("fss-") {
        Some("FD-FSS")
    } else {
        None
    };

    by_prefix
        .filter(|fd| lock.foundation(fd).is_some())
        .map(str::to_owned)
}

/// Extracted reachable foundation uses `U` along with pulling-crate provenance edges.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReachableUses {
    pub uses: BTreeMap<FirewallUse, BTreeSet<UseEdge>>,
    pub inspected_crates: BTreeSet<String>,
}

impl ReachableUses {
    /// Deterministic sorted list of uses `U`.
    #[must_use]
    pub fn sorted_uses(&self) -> Vec<FirewallUse> {
        self.uses.keys().cloned().collect()
    }

    /// Distinct foundation package names in `U`.
    #[must_use]
    pub fn package_names(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .uses
            .keys()
            .filter_map(|u| match u {
                FirewallUse::Crate { crate_name, .. } => Some(crate_name.clone()),
                _ => None,
            })
            .collect();
        out.sort();
        out.dedup();
        out
    }

    /// Distinct enabled airlock feature groups in `U`.
    #[must_use]
    pub fn group_names(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .uses
            .keys()
            .filter_map(|u| match u {
                FirewallUse::Group { group, .. } => Some(group.clone()),
                _ => None,
            })
            .collect();
        out.sort();
        out.dedup();
        out
    }
}

/// Step 1: compute `U`, the sibling packages and enabled `frob-fsim` airlock feature groups
/// reachable from `target_crates` (or all workspace members when `None`), including test targets.
#[must_use]
pub fn extract_reachable_uses(
    graph: &CargoMetadataGraph,
    target_crates: Option<&[String]>,
    lock: &StackLockView,
) -> ReachableUses {
    let mut out = ReachableUses::default();

    let start_ids: Vec<String> = match target_crates {
        Some(filter) => graph
            .workspace_members
            .iter()
            .filter(|id| {
                graph
                    .packages
                    .get(*id)
                    .is_some_and(|p| filter.iter().any(|name| name == &p.name))
            })
            .cloned()
            .collect(),
        None => graph.workspace_members.clone(),
    };

    // BFS across workspace members so we record every workspace crate reachable from the
    // milestone's targets (normal + dev/test edges) and every foundation package / airlock group
    // directly pulled by a reachable workspace member.
    let mut visited_ws: BTreeMap<String, bool> = BTreeMap::new();
    let mut queue: VecDeque<(String, bool)> = VecDeque::new();
    for id in start_ids {
        visited_ws.insert(id.clone(), false);
        queue.push_back((id, false));
    }

    while let Some((ws_id, reached_via_dev)) = queue.pop_front() {
        let Some(ws_pkg) = graph.packages.get(&ws_id) else {
            continue;
        };
        out.inspected_crates.insert(ws_pkg.name.clone());

        let Some(node) = graph.resolve_nodes.get(&ws_id) else {
            continue;
        };

        // If this workspace member is `frob-fsim`, record every enabled airlock feature group.
        if ws_pkg.name == "frob-fsim" {
            for feat in &node.features {
                if FSIM_AIRLOCK_GROUPS.contains(&feat.as_str()) {
                    out.uses
                        .entry(FirewallUse::Group {
                            fd: "FD-FSIM".to_owned(),
                            group: feat.clone(),
                        })
                        .or_default()
                        .insert(UseEdge {
                            pulling_crate: ws_pkg.name.clone(),
                            manifest_path: ws_pkg.manifest_path.clone(),
                            test_only: reached_via_dev,
                        });
                }
            }
        }

        for edge in &node.deps {
            let edge_dev = reached_via_dev || edge.dev_only;
            let Some(dep_pkg) = graph.packages.get(&edge.pkg_id) else {
                continue;
            };

            if dep_pkg.is_workspace_member {
                // If this workspace crate pulls `frob-fsim`, also attribute `frob-fsim`'s enabled
                // airlock groups to this pulling crate so test-only reaches are tracked accurately.
                if dep_pkg.name == "frob-fsim"
                    && let Some(fsim_node) = graph.resolve_nodes.get(&dep_pkg.id)
                {
                    for feat in &fsim_node.features {
                        if FSIM_AIRLOCK_GROUPS.contains(&feat.as_str()) {
                            out.uses
                                .entry(FirewallUse::Group {
                                    fd: "FD-FSIM".to_owned(),
                                    group: feat.clone(),
                                })
                                .or_default()
                                .insert(UseEdge {
                                    pulling_crate: ws_pkg.name.clone(),
                                    manifest_path: ws_pkg.manifest_path.clone(),
                                    test_only: edge_dev,
                                });
                        }
                    }
                }
                let should_visit = match visited_ws.get(&dep_pkg.id) {
                    None => true,
                    Some(&prev_dev) => prev_dev && !edge_dev,
                };
                if should_visit {
                    visited_ws.insert(dep_pkg.id.clone(), edge_dev);
                    queue.push_back((dep_pkg.id.clone(), edge_dev));
                }
                continue;
            }

            if let Some(fd) =
                classify_package_foundation(&dep_pkg.name, &dep_pkg.manifest_path, lock)
            {
                out.uses
                    .entry(FirewallUse::Crate {
                        fd,
                        crate_name: dep_pkg.name.clone(),
                    })
                    .or_default()
                    .insert(UseEdge {
                        pulling_crate: ws_pkg.name.clone(),
                        manifest_path: ws_pkg.manifest_path.clone(),
                        test_only: edge_dev,
                    });
            }
        }
    }

    out
}

/// Check that every present sibling checkout named in `lock` has a clean working tree
/// (read-only `git --no-optional-locks status --porcelain`; Considerations bullet 2).
pub fn check_siblings_clean(repo_root: &Path, lock: &StackLockView) -> Vec<String> {
    let mut dirty = Vec::new();
    for f in &lock.foundations {
        let Some(rel) = f.path.as_deref() else {
            continue;
        };
        let sib_dir = repo_root.join(rel);
        if !sib_dir.join(".git").exists() {
            continue;
        }
        let Ok(out) = Command::new("git")
            .arg("--no-optional-locks")
            .arg("-C")
            .arg(&sib_dir)
            .args(["status", "--porcelain"])
            .output()
        else {
            continue;
        };
        if out.status.success() && !String::from_utf8_lossy(&out.stdout).trim().is_empty() {
            dirty.push(format!("{} ({})", f.id, f.name));
        }
    }
    dirty.sort();
    dirty.dedup();
    dirty
}

// ---------------------------------------------------------------------------
// Part 3, Step 2: Cumulative allowed set `A(Mn)`
// ---------------------------------------------------------------------------

/// Cumulative allowed foundation set `A(Mn)`: every foundation whose `required_at` or
/// `optional_at` in `franken-stack.lock` names any milestone `<= Mn` (`N40-07` §3 step 2).
///
/// Monotonic: `A(M0) ⊆ A(M1) ⊆ A(M2) ⊆ ... ⊆ A(M8)`. At `M1`, `FD-CUDA` (`cudarc`) is absent;
/// at `M2`, `FD-CUDA` is present.
#[must_use]
pub fn allowed_foundations(lock: &StackLockView, milestone: MilestoneId) -> BTreeSet<String> {
    let mut allowed = BTreeSet::new();
    for f in &lock.foundations {
        let in_req = f.required_at.iter().any(|&m| m <= milestone);
        let in_opt = f.optional_at.iter().any(|&m| m <= milestone);
        if in_req || in_opt {
            allowed.insert(f.id.clone());
        }
    }
    allowed
}

/// Effective allowed foundation set during exit review of `milestone`: equals
/// [`allowed_foundations`] for `M1..=M8`, and at `M0` additionally permits foundations whose
/// admission gate is due at `M0` (`N40-07` §3 step 2: "M0 counts for every foundation whose
/// admission gate is due at M0").
#[must_use]
pub fn effective_allowed_for_exit(
    lock: &StackLockView,
    milestone: MilestoneId,
) -> BTreeSet<String> {
    let mut allowed = allowed_foundations(lock, milestone);
    if milestone == MilestoneId::M0 {
        for f in &lock.foundations {
            if f.is_required_at(MilestoneId::M0) {
                allowed.insert(f.id.clone());
            }
        }
    }
    allowed
}

// ---------------------------------------------------------------------------
// Part 3, Step 3: Strict delegation to `N33a-07` `stack::admission::never_inherited`
// ---------------------------------------------------------------------------

/// One finding forwarded verbatim from `N33a-07`'s `stack::admission::never_inherited`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DelegatedAdmissionFinding {
    pub rule: String,
    pub kind: String,
    pub subject: String,
    pub path: String,
    pub message: String,
    pub fd: Option<String>,
    pub fails: bool,
}

/// One valid passing covering record returned oldest-first by `N33a-07`'s `never_inherited`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DelegatedCoveringRecord {
    pub gate: String,
    pub hash: String,
    pub repo_rev: String,
    pub sibling_rev: Option<String>,
    pub toolchain: String,
    pub date: String,
    pub status: String,
}

/// Result returned by [`NeverInheritedDelegate`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DelegatedNeverInherited {
    pub findings: Vec<DelegatedAdmissionFinding>,
    pub covering_records: BTreeMap<FirewallUse, Vec<DelegatedCoveringRecord>>,
}

/// Delegation boundary to `N33a-07`'s `xtask::stack::admission::never_inherited`.
///
/// `frob-conformance` holds zero local implementation of `unadmitted-use` or `admission-stale`;
/// every per-use and per-pin admission check crosses this boundary.
pub trait NeverInheritedDelegate {
    fn check_uses(
        &self,
        repo_root: &Path,
        uses: &[FirewallUse],
    ) -> Result<DelegatedNeverInherited, String>;
}

/// Production delegate invoking `xtask check-stack --root <root> --report never-inherited`.
#[derive(Debug, Clone, Default)]
pub struct XtaskNeverInheritedDelegate {
    pub xtask_bin: Option<PathBuf>,
}

static XTASK_BIN_CACHE: OnceLock<PathBuf> = OnceLock::new();
static USES_FILE_SEQ: AtomicU64 = AtomicU64::new(0);

pub(crate) fn find_existing_xtask_bin(bin_name: &str) -> Option<PathBuf> {
    if let Ok(explicit) = env::var("FROB_XTASK_BIN") {
        let p = PathBuf::from(explicit);
        if p.is_file() {
            return Some(p);
        }
    }
    xtask_near(&env::current_exe().ok()?, bin_name)
}

// Both target/<profile>/deps and the nightly build/<package>/<hash>/out
// layout must reach the same prebuilt binary. Never run Cargo in this lookup.
pub(crate) fn xtask_near(exe: &Path, bin_name: &str) -> Option<PathBuf> {
    exe.parent()?
        .ancestors()
        .take(6)
        .map(|dir| dir.join(bin_name))
        .find(|p| p.is_file())
}

fn resolve_xtask_binary(explicit: Option<&Path>, repo_root: &Path) -> Result<PathBuf, String> {
    if let Some(p) = explicit {
        return Ok(p.to_path_buf());
    }
    if let Some(cached) = XTASK_BIN_CACHE.get() {
        return Ok(cached.clone());
    }
    let bin_name = if cfg!(windows) { "xtask.exe" } else { "xtask" };
    if let Some(found) = find_existing_xtask_bin(bin_name) {
        let _ = XTASK_BIN_CACHE.set(found.clone());
        return Ok(found);
    }

    // Fallback: locate the workspace root Cargo.toml and build `xtask` offline once.
    let manifest = if repo_root.join("crates/xtask/Cargo.toml").is_file() {
        repo_root.join("Cargo.toml")
    } else {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.toml")
    };
    let output = Command::new("cargo")
        .args([
            "build",
            "--offline",
            "--quiet",
            "--message-format=json",
            "--manifest-path",
        ])
        .arg(&manifest)
        .args(["-p", "xtask", "--bin", "xtask"])
        .output()
        .map_err(|e| format!("spawn cargo build for xtask: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "building xtask binary failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    for line in output.stdout.split(|&b| b == b'\n') {
        if line.is_empty() {
            continue;
        }
        let Ok(adm) = json::admit(line, &Limits::default()) else {
            continue;
        };
        let doc = &adm.root().value;
        if doc.get("reason").and_then(|v| v.as_str()) == Some("compiler-artifact")
            && doc
                .get("target")
                .and_then(|t| t.get("name"))
                .and_then(|v| v.as_str())
                == Some("xtask")
            && let Some(path) = doc.get("executable").and_then(|v| v.as_str())
        {
            let pb = PathBuf::from(path);
            let _ = XTASK_BIN_CACHE.set(pb.clone());
            return Ok(pb);
        }
    }
    Err("cargo build did not emit an xtask executable artifact".to_owned())
}

impl NeverInheritedDelegate for XtaskNeverInheritedDelegate {
    fn check_uses(
        &self,
        repo_root: &Path,
        uses: &[FirewallUse],
    ) -> Result<DelegatedNeverInherited, String> {
        if uses.is_empty() {
            return Ok(DelegatedNeverInherited::default());
        }
        let xtask = resolve_xtask_binary(self.xtask_bin.as_deref(), repo_root)?;

        // Serialize `uses` into a unique temp file under `std::env::temp_dir()` (never deleted;
        // AGENTS.md Rule 6).
        let seq = USES_FILE_SEQ.fetch_add(1, Ordering::Relaxed);
        let uses_path = env::temp_dir().join(format!(
            "frob_firewall_uses_{}_{seq}.json",
            std::process::id()
        ));
        let uses_json = JsonValue::Array(
            uses.iter()
                .map(|u| {
                    obj(vec![
                        ("kind", JsonValue::String(u.kind_str().to_owned())),
                        ("fd", JsonValue::String(u.fd().to_owned())),
                        ("name", JsonValue::String(u.name().to_owned())),
                    ])
                })
                .collect(),
        );
        let serialized =
            to_canonical_json(&uses_json).map_err(|e| format!("encode uses JSON: {e}"))?;
        fs::write(&uses_path, serialized.as_bytes())
            .map_err(|e| format!("write `{}`: {e}", uses_path.display()))?;

        let output = Command::new(&xtask)
            .args([
                "check-stack",
                "--root",
                &repo_root.to_string_lossy(),
                "--report",
                "never-inherited",
                "--uses-file",
                &uses_path.to_string_lossy(),
                "--json",
            ])
            .output()
            .map_err(|e| format!("invoke `{}` check-stack: {e}", xtask.display()))?;

        // `xtask check-stack` exits 0 (clean) or 2 (findings present); both emit structured JSON.
        let code = output.status.code().unwrap_or(-1);
        if code != 0 && code != 2 {
            return Err(format!(
                "xtask check-stack --report never-inherited exited {code}: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }

        parse_delegated_never_inherited_json(&output.stdout)
    }
}

/// Parse `xtask check-stack --report never-inherited --json` stdout verbatim.
pub fn parse_delegated_never_inherited_json(
    bytes: &[u8],
) -> Result<DelegatedNeverInherited, String> {
    let adm = json::admit(bytes, &Limits::default())
        .map_err(|e| format!("parse delegated never-inherited JSON: {e}"))?;
    let doc = &adm.root().value;
    let facts = doc
        .get("facts")
        .ok_or_else(|| "delegated never-inherited JSON missing `facts`".to_owned())?;
    let schema = facts.get("schema").and_then(|v| v.as_str()).unwrap_or("");
    if schema != DELEGATED_NEVER_INHERITED_SCHEMA {
        return Err(format!(
            "unexpected delegated schema `{schema}` (expected `{DELEGATED_NEVER_INHERITED_SCHEMA}`)"
        ));
    }

    let mut findings = Vec::new();
    if let Some(arr) = facts.get("admission_findings").and_then(|v| v.as_array()) {
        for item in arr {
            findings.push(DelegatedAdmissionFinding {
                rule: item
                    .get("rule")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned(),
                kind: item
                    .get("kind")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned(),
                subject: item
                    .get("subject")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned(),
                path: item
                    .get("path")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned(),
                message: item
                    .get("message")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned(),
                fd: item.get("fd").and_then(|v| v.as_str()).map(str::to_owned),
                fails: item.get("fails").and_then(|v| v.as_bool()).unwrap_or(true),
            });
        }
    }

    let mut covering_records: BTreeMap<FirewallUse, Vec<DelegatedCoveringRecord>> = BTreeMap::new();
    if let Some(arr) = facts.get("covering_records").and_then(|v| v.as_array()) {
        for item in arr {
            let kind = item.get("kind").and_then(|v| v.as_str()).unwrap_or("");
            let fd = item
                .get("fd")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned();
            let name = item
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned();
            let use_key = match kind {
                "crate" => FirewallUse::Crate {
                    fd,
                    crate_name: name,
                },
                "group" => FirewallUse::Group { fd, group: name },
                "tool" => FirewallUse::Tool { fd, tool: name },
                _ => continue,
            };
            let mut recs = Vec::new();
            if let Some(rarr) = item.get("records").and_then(|v| v.as_array()) {
                for r in rarr {
                    recs.push(DelegatedCoveringRecord {
                        gate: r
                            .get("gate")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_owned(),
                        hash: r
                            .get("hash")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_owned(),
                        repo_rev: r
                            .get("repo_rev")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_owned(),
                        sibling_rev: r
                            .get("sibling_rev")
                            .and_then(|v| v.as_str())
                            .map(str::to_owned),
                        toolchain: r
                            .get("toolchain")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_owned(),
                        date: r
                            .get("date")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_owned(),
                        status: r
                            .get("status")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_owned(),
                    });
                }
            }
            covering_records.insert(use_key, recs);
        }
    }

    Ok(DelegatedNeverInherited {
        findings,
        covering_records,
    })
}

// ---------------------------------------------------------------------------
// Part 3, Steps 4 & 6: Read-only git history reader
// ---------------------------------------------------------------------------

/// Read-only git history abstraction used by Step 4 (`admission-inherited`) and Step 6
/// (`pin-moved-during-freeze`). Never mutates any repository.
pub trait RepoHistoryReader {
    /// Return commit unix timestamp in seconds for `rev`.
    fn commit_timestamp_secs(&self, rev: &str) -> Result<i64, String>;

    /// Return file contents of `rel_path` at commit `rev`, or `Ok(None)` if absent at `rev`.
    fn file_at_commit(&self, rev: &str, rel_path: &str) -> Result<Option<Vec<u8>>, String>;

    /// Return `true` when `ancestor` is an ancestor of (or equal to) `descendant`.
    fn is_ancestor(&self, ancestor: &str, descendant: &str) -> Result<bool, String>;

    /// Return commits in the inclusive range `opened..=closed` (oldest first).
    fn commits_in_window(&self, opened: &str, closed: &str) -> Result<Vec<String>, String>;
}

/// Live read-only git history reader invoking `git --no-optional-locks`.
#[derive(Debug, Clone)]
pub struct GitRepoHistory {
    pub repo_root: PathBuf,
}

impl GitRepoHistory {
    #[must_use]
    pub fn new(repo_root: impl Into<PathBuf>) -> Self {
        Self {
            repo_root: repo_root.into(),
        }
    }
}

impl RepoHistoryReader for GitRepoHistory {
    fn commit_timestamp_secs(&self, rev: &str) -> Result<i64, String> {
        let out = Command::new("git")
            .arg("--no-optional-locks")
            .arg("-C")
            .arg(&self.repo_root)
            .args(["show", "-s", "--format=%ct", rev])
            .output()
            .map_err(|e| format!("git show timestamp {rev}: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "git show timestamp `{rev}` failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        String::from_utf8_lossy(&out.stdout)
            .trim()
            .parse::<i64>()
            .map_err(|e| format!("parse commit timestamp for `{rev}`: {e}"))
    }

    fn file_at_commit(&self, rev: &str, rel_path: &str) -> Result<Option<Vec<u8>>, String> {
        let spec = format!("{rev}:{rel_path}");
        let out = Command::new("git")
            .arg("--no-optional-locks")
            .arg("-C")
            .arg(&self.repo_root)
            .args(["show", &spec])
            .output()
            .map_err(|e| format!("git show {spec}: {e}"))?;
        if out.status.success() {
            Ok(Some(out.stdout))
        } else {
            Ok(None)
        }
    }

    fn is_ancestor(&self, ancestor: &str, descendant: &str) -> Result<bool, String> {
        let out = Command::new("git")
            .arg("--no-optional-locks")
            .arg("-C")
            .arg(&self.repo_root)
            .args(["merge-base", "--is-ancestor", ancestor, descendant])
            .output()
            .map_err(|e| format!("git merge-base: {e}"))?;
        Ok(out.status.success())
    }

    fn commits_in_window(&self, opened: &str, closed: &str) -> Result<Vec<String>, String> {
        let mut commits = vec![opened.to_owned()];
        if opened == closed {
            return Ok(commits);
        }
        let range = format!("{opened}..{closed}");
        let out = Command::new("git")
            .arg("--no-optional-locks")
            .arg("-C")
            .arg(&self.repo_root)
            .args(["rev-list", "--reverse", &range])
            .output()
            .map_err(|e| format!("git rev-list {range}: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "git rev-list `{range}` failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let c = line.trim();
            if !c.is_empty() && !commits.iter().any(|existing| existing == c) {
                commits.push(c.to_owned());
            }
        }
        if !commits.iter().any(|existing| existing == closed) {
            commits.push(closed.to_owned());
        }
        Ok(commits)
    }
}

/// Compute `first(u)`: the earliest milestone across `milestone_graphs` whose targets (including
/// test/dev targets) reach `u` (`N40-07` §3 step 4, test `first_use_is_earliest_reach`).
#[must_use]
pub fn first_use_by_milestone(
    milestone_graphs: &BTreeMap<MilestoneId, ReachableUses>,
) -> BTreeMap<FirewallUse, MilestoneId> {
    let mut first: BTreeMap<FirewallUse, MilestoneId> = BTreeMap::new();
    for (&ms, reachable) in milestone_graphs {
        for u in reachable.uses.keys() {
            first.entry(u.clone()).or_insert(ms);
        }
    }
    first
}

/// Parse an optional `[<commit> ]<ISO-8601 UTC>` calendar stamp from `registries/milestones.toml`
/// into `(Option<commit>, unix_seconds)`.
fn parse_calendar_stamp(raw: &str) -> Option<(Option<String>, i64)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (commit, iso) = match trimmed.split_once(' ') {
        Some((lhs, rhs)) => (Some(lhs.trim().to_owned()), rhs.trim()),
        None => (None, trimmed),
    };
    let secs = parse_iso_utc_secs(iso)?;
    Some((commit, secs))
}

fn parse_iso_utc_secs(iso: &str) -> Option<i64> {
    let s = iso.trim();
    let (date_part, time_part) = match s.split_once('T') {
        Some((d, t)) => (d, t.trim_end_matches('Z')),
        None => (s, "00:00:00"),
    };
    let mut d_it = date_part.split('-');
    let year: i64 = d_it.next()?.parse().ok()?;
    let month: u32 = d_it.next()?.parse().ok()?;
    let day: u32 = d_it.next()?.parse().ok()?;
    if d_it.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let mut t_it = time_part.split(':');
    let hour: i64 = t_it.next()?.parse().ok()?;
    let min: i64 = t_it.next()?.parse().ok()?;
    let sec: i64 = t_it.next().map_or(Ok(0), str::parse).ok()?;
    if !(0..=23).contains(&hour) || !(0..=59).contains(&min) || !(0..=60).contains(&sec) {
        return None;
    }
    let days = days_from_civil(year, month, day);
    Some(days * 86_400 + hour * 3_600 + min * 60 + sec)
}

fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = year - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = (y - era * 400) as u64;
    let m = u64::from(month);
    let d = u64::from(day);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + (doe as i64) - 719_468
}

/// Return `true` when `u` was actually enabled/present at `repo_rev` according to tracked
/// manifests/lockfiles read via `history`.
fn use_exercised_at_commit(
    history: &dyn RepoHistoryReader,
    repo_rev: &str,
    u: &FirewallUse,
    lock_at_rev: &StackLockView,
) -> bool {
    match u {
        FirewallUse::Group { group, .. } => {
            if let Some(fsim_row) = lock_at_rev.foundation("FD-FSIM")
                && fsim_row.features.iter().any(|f| f == group)
            {
                return true;
            }
            if let Ok(Some(bytes)) = history.file_at_commit(repo_rev, "crates/frob-fsim/Cargo.toml")
                && let Ok(tbl) = toml::parse(&bytes)
                && let Some(defaults) = tbl
                    .get("features")
                    .and_then(TomlValue::as_table)
                    .and_then(|ft| ft.get("default"))
                    .and_then(TomlValue::as_array)
                && defaults
                    .iter()
                    .any(|sp| sp.value.as_str() == Some(group.as_str()))
            {
                return true;
            }
            // Also check workspace manifests declaring `frob-fsim` with `features = [..., group]`.
            if let Ok(Some(bytes)) = history.file_at_commit(repo_rev, "Cargo.toml")
                && let Ok(text) = String::from_utf8(bytes)
                && text.contains(&format!("\"{group}\""))
            {
                return true;
            }
            false
        }
        FirewallUse::Crate { crate_name, .. } => {
            for rel in [
                "Cargo.lock",
                "spark/Cargo.lock",
                "derive/Cargo.lock",
                "surface/Cargo.lock",
            ] {
                if let Ok(Some(bytes)) = history.file_at_commit(repo_rev, rel)
                    && cargo_lock_contains_package(&bytes, crate_name)
                {
                    return true;
                }
            }
            false
        }
        FirewallUse::Tool { .. } => true,
    }
}

fn cargo_lock_contains_package(bytes: &[u8], pkg_name: &str) -> bool {
    let Ok(tbl) = toml::parse(bytes) else {
        return false;
    };
    let Some(arr) = tbl.get("package").and_then(TomlValue::as_array) else {
        return false;
    };
    arr.iter().any(|sp| {
        sp.value
            .as_table()
            .and_then(|t| t.get("name"))
            .and_then(TomlValue::as_str)
            == Some(pkg_name)
    })
}

/// Evaluate Step 4 for a single use `u` whose covering records `records` came from Step 3.
/// Returns `Ok(&DelegatedCoveringRecord)` (the newest record satisfying `first(u)`) or `Err(reason)`
/// indicating `admission-inherited`.
fn verify_milestone_half<'a>(
    u: &FirewallUse,
    first_ms: MilestoneId,
    records: &'a [DelegatedCoveringRecord],
    milestones: &MilestoneRegistry,
    history: &dyn RepoHistoryReader,
) -> Result<&'a DelegatedCoveringRecord, String> {
    let first_row = milestones.row(first_ms);
    let first_start = parse_calendar_stamp(&first_row.started);

    // Collect exit boundaries of any milestone strictly preceding `first_ms`.
    let mut earlier_exits: Vec<(MilestoneId, Option<String>, i64)> = Vec::new();
    for m in MilestoneId::ALL {
        if m >= first_ms {
            break;
        }
        if let Some((commit, secs)) = parse_calendar_stamp(&milestones.row(m).exited) {
            earlier_exits.push((m, commit, secs));
        }
    }

    let mut reasons: Vec<String> = Vec::new();
    // Iterate newest-first so we prefer the most recent qualifying record.
    for rec in records.iter().rev() {
        // 1. Verify `repo_rev` is not inside an earlier milestone and is >= `first(u).started`.
        let commit_ts = history.commit_timestamp_secs(&rec.repo_rev).ok();
        let rec_date_ts = parse_iso_utc_secs(&rec.date);
        let eff_ts = commit_ts.or(rec_date_ts);

        let mut in_earlier_milestone = false;
        for (prev_m, prev_exit_commit, prev_exit_secs) in &earlier_exits {
            if let Some(prev_c) = prev_exit_commit
                && history.is_ancestor(&rec.repo_rev, prev_c).unwrap_or(false)
            {
                reasons.push(format!(
                    "record `{}` (repo_rev `{}`) lies at or before {} exit `{prev_c}`",
                    rec.hash, rec.repo_rev, prev_m
                ));
                in_earlier_milestone = true;
                break;
            }
            if let Some(ts) = eff_ts
                && ts <= *prev_exit_secs
            {
                reasons.push(format!(
                    "record `{}` predates {} exit while `{}` is first reached at {}",
                    rec.hash,
                    prev_m,
                    u.subject(),
                    first_ms
                ));
                in_earlier_milestone = true;
                break;
            }
        }
        if in_earlier_milestone {
            continue;
        }

        if let Some((start_commit, start_secs)) = &first_start {
            if let Some(sc) = start_commit
                && !history.is_ancestor(sc, &rec.repo_rev).unwrap_or(false)
            {
                reasons.push(format!(
                    "record `{}` (repo_rev `{}`) precedes {} start commit `{sc}`",
                    rec.hash, rec.repo_rev, first_ms
                ));
                continue;
            }
            if let Some(ts) = eff_ts
                && ts < *start_secs
            {
                reasons.push(format!(
                    "record `{}` timestamp precedes {} start `{}`",
                    rec.hash, first_ms, first_row.started
                ));
                continue;
            }
        }

        // 2. Verify record's `(sibling_rev, toolchain)` matches `franken-stack.lock` at `repo_rev`.
        let lock_bytes = match history.file_at_commit(&rec.repo_rev, STACK_LOCK_PATH) {
            Ok(Some(b)) => b,
            Ok(None) => {
                reasons.push(format!(
                    "record `{}` commit `{}` has no `{STACK_LOCK_PATH}`",
                    rec.hash, rec.repo_rev
                ));
                continue;
            }
            Err(e) => {
                reasons.push(format!("read lock at `{}`: {e}", rec.repo_rev));
                continue;
            }
        };
        let lock_at_rev = match StackLockView::parse_bytes(&lock_bytes) {
            Ok(l) => l,
            Err(e) => {
                reasons.push(format!("parse lock at `{}`: {e}", rec.repo_rev));
                continue;
            }
        };
        if !rec.toolchain.is_empty() && rec.toolchain != lock_at_rev.toolchain {
            reasons.push(format!(
                "record `{}` toolchain `{}` != lock toolchain `{}` at `{}`",
                rec.hash, rec.toolchain, lock_at_rev.toolchain, rec.repo_rev
            ));
            continue;
        }
        if let Some(frow) = lock_at_rev.foundation(u.fd())
            && let Some(expected_pin) = frow.git_rev.as_deref()
            && rec.sibling_rev.as_deref() != Some(expected_pin)
        {
            reasons.push(format!(
                "record `{}` sibling_rev `{}` != `{}` at `{}`",
                rec.hash,
                rec.sibling_rev.as_deref().unwrap_or("<null>"),
                expected_pin,
                rec.repo_rev
            ));
            continue;
        }

        // 3. Verify `u` was actually enabled/in use at `rec.repo_rev`.
        if !use_exercised_at_commit(history, &rec.repo_rev, u, &lock_at_rev) {
            reasons.push(format!(
                "record `{}` at `{}` did not have `{}` enabled/present",
                rec.hash,
                rec.repo_rev,
                u.subject()
            ));
            continue;
        }

        return Ok(rec);
    }

    Err(if reasons.is_empty() {
        format!(
            "no covering record for `{}` was recorded inside {} at its pin",
            u.subject(),
            first_ms
        )
    } else {
        reasons.join("; ")
    })
}

// ---------------------------------------------------------------------------
// Part 3, Step 5: Missing foundations and route verification
// ---------------------------------------------------------------------------

/// Classification of a required foundation at `Mn` (mirroring `N33b-01`).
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

/// Classification of an optional foundation at `Mn` (mirroring `N33b-01`).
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

/// One classified required foundation for the `"Foundations"` report section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequiredFoundationStatus {
    pub id: String,
    pub name: String,
    pub admission_gate: String,
    pub cell: String,
    pub class: RequiredClass,
    pub raw_gate_status: String,
    pub kill_gate: Option<String>,
    pub fallback: String,
    pub route_taken: Option<String>,
}

/// One classified optional foundation for the `"Foundations"` report section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionalFoundationStatus {
    pub id: String,
    pub name: String,
    pub admission_gate: String,
    pub cell: String,
    pub class: OptionalClass,
    pub raw_gate_status: String,
}

/// Non-blocking note recorded when an optional foundation's gate failed and names a kill route
/// (e.g. `INT-FTUI-01` failed at M3 -> `KILL-TUI` noted without blocking the exit itself).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionalRouteNote {
    pub fd: String,
    pub gate: String,
    pub route: String,
    pub adr_recorded: bool,
}

/// Lightweight gate status projection parsed from `registries/gates.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GateStatusSnapshot {
    pub retired_ids: BTreeSet<String>,
    pub gates: BTreeMap<String, GateStatusRow>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GateStatusRow {
    pub id: String,
    pub milestone: Option<MilestoneId>,
    pub parts: Vec<GatePartStatus>,
    pub decision_adrs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatePartStatus {
    pub milestone: Option<MilestoneId>,
    pub status: String,
    pub kill_gate: Option<String>,
    pub fallback: String,
}

impl GateStatusSnapshot {
    pub fn load(path: &Path) -> Result<Self, String> {
        let bytes = fs::read(path).map_err(|e| format!("read `{}`: {e}", path.display()))?;
        Self::parse_bytes(&bytes)
    }

    pub fn parse_bytes(bytes: &[u8]) -> Result<Self, String> {
        let root = toml::parse(bytes).map_err(|e| format!("parse registries/gates.toml: {e}"))?;
        let mut retired_ids = BTreeSet::new();
        if let Some(arr) = root.get("retired_ids").and_then(TomlValue::as_array) {
            for item in arr {
                if let Some(s) = item.value.as_str() {
                    retired_ids.insert(s.to_owned());
                }
            }
        }
        let mut gates = BTreeMap::new();
        if let Some(arr) = root.get("gate").and_then(TomlValue::as_array) {
            for item in arr {
                let Some(tbl) = item.value.as_table() else {
                    continue;
                };
                let Some(id) = tbl.get("id").and_then(TomlValue::as_str) else {
                    continue;
                };
                let milestone = tbl
                    .get("milestone")
                    .and_then(TomlValue::as_str)
                    .and_then(MilestoneId::parse);
                let mut parts = Vec::new();
                if let Some(parr) = tbl.get("part").and_then(TomlValue::as_array) {
                    for p in parr {
                        let Some(ptbl) = p.value.as_table() else {
                            continue;
                        };
                        parts.push(GatePartStatus {
                            milestone: ptbl
                                .get("milestone")
                                .and_then(TomlValue::as_str)
                                .and_then(MilestoneId::parse),
                            status: ptbl
                                .get("status")
                                .and_then(TomlValue::as_str)
                                .unwrap_or("")
                                .trim()
                                .to_owned(),
                            kill_gate: ptbl
                                .get("kill_gate")
                                .and_then(TomlValue::as_str)
                                .map(|s| s.trim().to_owned())
                                .filter(|s| !s.is_empty()),
                            fallback: ptbl
                                .get("fallback")
                                .and_then(TomlValue::as_str)
                                .unwrap_or("")
                                .trim()
                                .to_owned(),
                        });
                    }
                }
                let mut decision_adrs = Vec::new();
                if let Some(darr) = tbl.get("decision").and_then(TomlValue::as_array) {
                    for d in darr {
                        if let Some(adr) = d
                            .value
                            .as_table()
                            .and_then(|dt| dt.get("adr"))
                            .and_then(TomlValue::as_str)
                            && !adr.trim().is_empty()
                        {
                            decision_adrs.push(adr.trim().to_owned());
                        }
                    }
                }
                gates.insert(
                    id.to_owned(),
                    GateStatusRow {
                        id: id.to_owned(),
                        milestone,
                        parts,
                        decision_adrs,
                    },
                );
            }
        }
        Ok(Self { retired_ids, gates })
    }
}

fn expand_gate_ref(raw: &str, retired: &BTreeSet<String>) -> Vec<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "none" {
        return Vec::new();
    }
    let Some((left, right)) = trimmed.split_once("..") else {
        return if retired.contains(trimmed) {
            Vec::new()
        } else {
            vec![trimmed.to_owned()]
        };
    };
    let Some((prefix, start_s)) = left.rsplit_once('-') else {
        return vec![trimmed.to_owned()];
    };
    let (Ok(start), Ok(end)) = (start_s.parse::<u32>(), right.parse::<u32>()) else {
        return vec![trimmed.to_owned()];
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

fn extract_kill_gates_from_text(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for tok in text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-')) {
        if tok.starts_with("KILL-") && tok.len() > 5 {
            out.push(tok.to_owned());
        }
    }
    out.sort();
    out.dedup();
    out
}

fn classify_gate_row(
    row: &GateStatusRow,
    milestone: MilestoneId,
) -> (RequiredClass, String, Option<String>, String) {
    let mut relevant: Vec<&GatePartStatus> = row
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
        return (
            RequiredClass::Missing,
            "not-run".to_owned(),
            None,
            String::new(),
        );
    }
    if relevant.iter().all(|p| p.status == "pass") {
        return (
            RequiredClass::Admitted,
            "pass".to_owned(),
            None,
            String::new(),
        );
    }
    for part in &relevant {
        let is_killed = part.status == "killed"
            || part.status == "killed: fallback adopted"
            || part.status.starts_with("killed:");
        if is_killed && !part.fallback.trim().is_empty() {
            return (
                RequiredClass::FallbackAdopted,
                part.status.clone(),
                part.kill_gate.clone(),
                part.fallback.clone(),
            );
        }
    }
    let first_non_pass = relevant
        .iter()
        .find(|p| p.status != "pass")
        .map(|p| p.status.clone())
        .unwrap_or_else(|| "not-run".to_owned());
    (RequiredClass::Missing, first_non_pass, None, String::new())
}

fn classify_foundation(
    row: &FoundationLockRow,
    milestone: MilestoneId,
    gates: &GateStatusSnapshot,
) -> (RequiredClass, String, Option<String>, String) {
    let expanded = expand_gate_ref(&row.admission_gate, &gates.retired_ids);
    let fallback_kills = extract_kill_gates_from_text(&row.fallback);
    if expanded.is_empty() {
        return (
            RequiredClass::Missing,
            "none".to_owned(),
            fallback_kills.first().cloned(),
            row.fallback.clone(),
        );
    }

    let present: Vec<&GateStatusRow> = expanded
        .iter()
        .filter_map(|id| gates.gates.get(id))
        .collect();
    if present.is_empty() {
        return (
            RequiredClass::Missing,
            "missing-gate".to_owned(),
            fallback_kills.first().cloned(),
            row.fallback.clone(),
        );
    }
    let has_missing_gate = present.len() < expanded.len();
    let mut due: Vec<&GateStatusRow> = present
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
        due = present;
    }

    let mut all_pass = !has_missing_gate;
    let mut adopted: Option<(String, Option<String>, String)> = None;
    let mut non_pass_status: Option<String> = None;
    for gate in &due {
        let (cls, raw_st, kg, fb) = classify_gate_row(gate, milestone);
        match cls {
            RequiredClass::Admitted => {}
            RequiredClass::FallbackAdopted => {
                all_pass = false;
                if adopted.is_none() {
                    adopted = Some((raw_st, kg, fb));
                }
            }
            RequiredClass::Missing => {
                all_pass = false;
                if non_pass_status.is_none() {
                    non_pass_status = Some(raw_st);
                }
            }
        }
    }

    if all_pass {
        (
            RequiredClass::Admitted,
            "pass".to_owned(),
            None,
            row.fallback.clone(),
        )
    } else if let Some((raw_st, kg, fb)) = adopted {
        let kill_gate = kg.or_else(|| fallback_kills.first().cloned());
        let fallback = if fb.is_empty() {
            row.fallback.clone()
        } else {
            fb
        };
        (RequiredClass::FallbackAdopted, raw_st, kill_gate, fallback)
    } else {
        (
            RequiredClass::Missing,
            non_pass_status.unwrap_or_else(|| "not-run".to_owned()),
            fallback_kills.first().cloned(),
            row.fallback.clone(),
        )
    }
}

/// Known kill-gate associations for foundations whose fallback prose omits the `KILL-*` slug
/// or whose optional gate maps to a kill gate in `if_missing.routes`.
fn kill_routes_for_foundation(
    fd: &str,
    row: &FoundationLockRow,
    explicit_kill: Option<&str>,
    milestone_routes: &[String],
) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(kg) = explicit_kill {
        out.push(kg.to_owned());
    }
    for kg in extract_kill_gates_from_text(&row.fallback) {
        if !out.contains(&kg) {
            out.push(kg);
        }
    }
    let known: &[&str] = match fd {
        "FD-FSIM" => &["KILL-FSIM"],
        "FD-FMCP" => &["KILL-MCP"],
        "FD-FT" => &["KILL-METAL"],
        "FD-FSYM" => &["KILL-KIR", "KILL-LEMMA", "KILL-SYNTH-LINKAGE"],
        "FD-FLN" => &["KILL-LEMMA", "KILL-REFLECT"],
        "FD-FTUI" => &["KILL-TUI"],
        "FD-FDGR" => &["KILL-INGEST"],
        _ => &[],
    };
    for &k in known {
        if milestone_routes.iter().any(|r| r == k) && !out.iter().any(|x| x == k) {
            out.push(k.to_owned());
        }
    }
    out
}

/// Return `true` when `variant_route` (e.g. `variant:no-gpu`) applies to `fd` at `milestone`.
fn variant_route_covers_foundation(variant_route: &str, fd: &str, milestone: MilestoneId) -> bool {
    match variant_route {
        "variant:no-gpu" | "variant:m2-no-gpu" => {
            milestone == MilestoneId::M2 && matches!(fd, "FD-CUDA" | "FD-FT")
        }
        other => other.starts_with("variant:"),
    }
}

/// Check whether a kill decision ADR for `kill_id` exists on disk under `repo_root` or in
/// `gates`' recorded decisions.
fn find_recorded_kill_adr(
    repo_root: &Path,
    kill_id: &str,
    milestone: MilestoneId,
    gates: &GateStatusSnapshot,
) -> Option<String> {
    if let Some(row) = gates.gates.get(kill_id) {
        for adr in &row.decision_adrs {
            if repo_root.join(adr).is_file() {
                return Some(adr.clone());
            }
        }
    }
    let ms = milestone.as_str();
    let direct_candidates = [
        format!("docs/adr/ADR-{kill_id}-{ms}.md"),
        format!("docs/adr/ADR-{kill_id}.md"),
    ];
    for rel in direct_candidates {
        if repo_root.join(&rel).is_file() {
            return Some(rel);
        }
    }
    // Also accept `docs/adr/ADR-{kill_id}-{ms}-*.md` (e.g. `-fired.md` / `-reread.md`).
    let adr_dir = repo_root.join("docs/adr");
    let prefix = format!("ADR-{kill_id}-{ms}-");
    if let Ok(rd) = fs::read_dir(&adr_dir) {
        let mut names: Vec<String> = rd
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| n.starts_with(&prefix) && n.ends_with(".md"))
            .collect();
        names.sort();
        if let Some(first) = names.into_iter().next() {
            return Some(format!("docs/adr/{first}"));
        }
    }
    None
}

/// Check whether a variant record named by `variant_route` (e.g. `variant:no-gpu`) is on record
/// either in `extra_variants` or on disk under `registries/variants/` or `docs/delivery/exits/`.
fn find_recorded_variant(
    repo_root: &Path,
    variant_route: &str,
    milestone: MilestoneId,
    extra_variants: &[VariantRecord],
) -> Option<String> {
    let short = variant_route
        .strip_prefix("variant:")
        .unwrap_or(variant_route);
    let ms_lower = milestone.as_str().to_ascii_lowercase();
    let expected_ids = [short.to_owned(), format!("{ms_lower}-{short}")];

    for v in extra_variants {
        if v.milestone == milestone.as_str() && expected_ids.iter().any(|e| e == &v.id) {
            return Some(format!("variant:{} ({})", v.id, v.adr));
        }
    }

    let file_candidates = [
        format!("registries/variants/{short}.toml"),
        format!("registries/variants/{ms_lower}-{short}.toml"),
        format!(
            "docs/delivery/exits/{}/variant-{short}.toml",
            milestone.as_str()
        ),
    ];
    for rel in file_candidates {
        let p = repo_root.join(&rel);
        if p.is_file()
            && let Ok(v) = VariantRecord::load(&p)
            && v.milestone == milestone.as_str()
        {
            return Some(format!("variant:{} ({rel})", v.id));
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Part 3, Step 6: M7 Freeze window audit (`pin-moved-during-freeze`)
// ---------------------------------------------------------------------------

/// One tournament campaign run record inspected by Step 6 at M7.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CampaignRunRecord {
    pub run_id: String,
    pub commit: String,
    pub stack_receipt: String,
}

/// Parse campaign run records from a JSON array `[{"run_id":"...","commit":"...","stack_receipt":"..."}]`.
pub fn parse_campaign_runs_json(bytes: &[u8]) -> Result<Vec<CampaignRunRecord>, String> {
    let adm = json::admit(bytes, &Limits::default())
        .map_err(|e| format!("parse campaign runs JSON: {e}"))?;
    let arr = adm
        .root()
        .value
        .as_array()
        .ok_or_else(|| "campaign runs JSON root must be an array".to_owned())?;
    let mut out = Vec::with_capacity(arr.len());
    for (idx, item) in arr.iter().enumerate() {
        let run_id = item
            .get("run_id")
            .or_else(|| item.get("id"))
            .and_then(|v| v.as_str())
            .ok_or_else(|| format!("campaign_runs[{idx}] missing `run_id`"))?
            .to_owned();
        let commit = item
            .get("commit")
            .or_else(|| item.get("repo_rev"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_owned();
        let stack_receipt = item
            .get("stack_receipt")
            .or_else(|| item.get("receipt"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_owned();
        out.push(CampaignRunRecord {
            run_id,
            commit,
            stack_receipt,
        });
    }
    Ok(out)
}

/// Load campaign run records from `receipts/campaigns/<campaign>/*.json` if present.
#[must_use]
pub fn load_campaign_runs(repo_root: &Path, campaign: &str) -> Vec<CampaignRunRecord> {
    let mut out = Vec::new();
    let dirs = [
        repo_root.join("receipts/campaigns").join(campaign),
        repo_root.join("receipts/tenfold").join(campaign),
    ];
    for dir in dirs {
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        let mut paths: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("json"))
            .collect();
        paths.sort();
        for p in paths {
            let Ok(bytes) = fs::read(&p) else {
                continue;
            };
            let Ok(adm) = json::admit(&bytes, &Limits::default()) else {
                continue;
            };
            let doc = &adm.root().value;
            let run_id = doc
                .get("run_id")
                .or_else(|| doc.get("id"))
                .and_then(|v| v.as_str())
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    p.file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("unknown")
                        .to_owned()
                });
            let commit = doc
                .get("commit")
                .or_else(|| doc.get("repo_rev"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned();
            let stack_receipt = doc
                .get("stack_receipt")
                .or_else(|| doc.get("receipt"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned();
            out.push(CampaignRunRecord {
                run_id,
                commit,
                stack_receipt,
            });
        }
    }
    out
}

fn normalize_receipt(raw: &str) -> &str {
    let trimmed = raw.trim();
    trimmed.strip_prefix("sr:").unwrap_or(trimmed)
}

fn diff_lock_pins(a: &StackLockView, b: &StackLockView) -> Vec<String> {
    let mut diffs = Vec::new();
    if a.toolchain != b.toolchain {
        diffs.push(format!("toolchain: `{}` -> `{}`", a.toolchain, b.toolchain));
    }
    let a_map: BTreeMap<&str, (&Option<String>, &Option<String>)> = a
        .foundations
        .iter()
        .map(|f| (f.id.as_str(), (&f.git_rev, &f.version)))
        .collect();
    let b_map: BTreeMap<&str, (&Option<String>, &Option<String>)> = b
        .foundations
        .iter()
        .map(|f| (f.id.as_str(), (&f.git_rev, &f.version)))
        .collect();
    let mut all_ids: BTreeSet<&str> = BTreeSet::new();
    all_ids.extend(a_map.keys().copied());
    all_ids.extend(b_map.keys().copied());
    for id in all_ids {
        match (a_map.get(id), b_map.get(id)) {
            (Some((ra, va)), Some((rb, vb))) => {
                if ra != rb {
                    diffs.push(format!(
                        "{id} git_rev: `{}` -> `{}`",
                        ra.as_deref().unwrap_or("<none>"),
                        rb.as_deref().unwrap_or("<none>")
                    ));
                }
                if va != vb {
                    diffs.push(format!(
                        "{id} version: `{}` -> `{}`",
                        va.as_deref().unwrap_or("<none>"),
                        vb.as_deref().unwrap_or("<none>")
                    ));
                }
            }
            (Some(_), None) => diffs.push(format!("{id}: removed during freeze")),
            (None, Some(_)) => diffs.push(format!("{id}: added during freeze")),
            (None, None) => {}
        }
    }
    diffs
}

/// Audit the M7 `[freeze]` window (`N40-07` §3 step 6, `N33b-03`).
fn audit_m7_freeze_window(
    lock: &StackLockView,
    history: &dyn RepoHistoryReader,
    campaign_runs: &[CampaignRunRecord],
) -> Vec<FirewallFinding> {
    let Some(freeze) = &lock.freeze else {
        return vec![FirewallFinding {
            kind: KIND_PIN_MOVED_FREEZE.to_owned(),
            subject: "M7:freeze".to_owned(),
            package: None,
            pulling_crate: None,
            manifest_path: Some(STACK_LOCK_PATH.to_owned()),
            message: "M7 exit requires a `[freeze]` record in `franken-stack.lock`".to_owned(),
            voided_runs: campaign_runs.iter().map(|r| r.run_id.clone()).collect(),
            blocking: true,
        }];
    };

    if freeze.opened.trim().is_empty() || freeze.closed.trim().is_empty() {
        return vec![FirewallFinding {
            kind: KIND_PIN_MOVED_FREEZE.to_owned(),
            subject: format!("freeze:{}", freeze.campaign),
            package: None,
            pulling_crate: None,
            manifest_path: Some(STACK_LOCK_PATH.to_owned()),
            message: format!(
                "freeze window `{}` is missing `opened` (`{}`) or `closed` (`{}`) commit",
                freeze.campaign, freeze.opened, freeze.closed
            ),
            voided_runs: campaign_runs.iter().map(|r| r.run_id.clone()).collect(),
            blocking: true,
        }];
    }

    let opened_bytes = match history.file_at_commit(&freeze.opened, STACK_LOCK_PATH) {
        Ok(Some(b)) => b,
        Ok(None) => {
            return vec![FirewallFinding {
                kind: KIND_PIN_MOVED_FREEZE.to_owned(),
                subject: format!("freeze:{}", freeze.campaign),
                package: None,
                pulling_crate: None,
                manifest_path: Some(STACK_LOCK_PATH.to_owned()),
                message: format!(
                    "`{STACK_LOCK_PATH}` absent at `[freeze].opened` commit `{}`",
                    freeze.opened
                ),
                voided_runs: campaign_runs.iter().map(|r| r.run_id.clone()).collect(),
                blocking: true,
            }];
        }
        Err(e) => {
            return vec![FirewallFinding {
                kind: KIND_PIN_MOVED_FREEZE.to_owned(),
                subject: format!("freeze:{}", freeze.campaign),
                package: None,
                pulling_crate: None,
                manifest_path: Some(STACK_LOCK_PATH.to_owned()),
                message: format!("failed reading `{STACK_LOCK_PATH}` at `[freeze].opened`: {e}"),
                voided_runs: campaign_runs.iter().map(|r| r.run_id.clone()).collect(),
                blocking: true,
            }];
        }
    };
    let opened_lock = match StackLockView::parse_bytes(&opened_bytes) {
        Ok(l) => l,
        Err(e) => {
            return vec![FirewallFinding {
                kind: KIND_PIN_MOVED_FREEZE.to_owned(),
                subject: format!("freeze:{}", freeze.campaign),
                package: None,
                pulling_crate: None,
                manifest_path: Some(STACK_LOCK_PATH.to_owned()),
                message: format!("failed parsing lock at `[freeze].opened`: {e}"),
                voided_runs: campaign_runs.iter().map(|r| r.run_id.clone()).collect(),
                blocking: true,
            }];
        }
    };

    let closed_bytes = match history.file_at_commit(&freeze.closed, STACK_LOCK_PATH) {
        Ok(Some(b)) => b,
        Ok(None) => {
            return vec![FirewallFinding {
                kind: KIND_PIN_MOVED_FREEZE.to_owned(),
                subject: format!("freeze:{}", freeze.campaign),
                package: None,
                pulling_crate: None,
                manifest_path: Some(STACK_LOCK_PATH.to_owned()),
                message: format!(
                    "`{STACK_LOCK_PATH}` absent at `[freeze].closed` commit `{}`",
                    freeze.closed
                ),
                voided_runs: campaign_runs.iter().map(|r| r.run_id.clone()).collect(),
                blocking: true,
            }];
        }
        Err(e) => {
            return vec![FirewallFinding {
                kind: KIND_PIN_MOVED_FREEZE.to_owned(),
                subject: format!("freeze:{}", freeze.campaign),
                package: None,
                pulling_crate: None,
                manifest_path: Some(STACK_LOCK_PATH.to_owned()),
                message: format!("failed reading `{STACK_LOCK_PATH}` at `[freeze].closed`: {e}"),
                voided_runs: campaign_runs.iter().map(|r| r.run_id.clone()).collect(),
                blocking: true,
            }];
        }
    };
    let closed_lock = match StackLockView::parse_bytes(&closed_bytes) {
        Ok(l) => l,
        Err(e) => {
            return vec![FirewallFinding {
                kind: KIND_PIN_MOVED_FREEZE.to_owned(),
                subject: format!("freeze:{}", freeze.campaign),
                package: None,
                pulling_crate: None,
                manifest_path: Some(STACK_LOCK_PATH.to_owned()),
                message: format!("failed parsing lock at `[freeze].closed`: {e}"),
                voided_runs: campaign_runs.iter().map(|r| r.run_id.clone()).collect(),
                blocking: true,
            }];
        }
    };

    let mut pin_changes = Vec::new();
    let opened_digest = opened_lock.pins_digest();
    if closed_lock.pins_digest() != opened_digest {
        pin_changes.extend(diff_lock_pins(&opened_lock, &closed_lock));
    }

    // Also inspect intermediate commits in `opened..=closed` so a move-and-revert is caught.
    let window_commits = history
        .commits_in_window(&freeze.opened, &freeze.closed)
        .unwrap_or_else(|_| vec![freeze.opened.clone(), freeze.closed.clone()]);
    let window_commit_set: BTreeSet<&str> = window_commits.iter().map(String::as_str).collect();
    if pin_changes.is_empty() {
        for commit in &window_commits {
            if commit == &freeze.opened || commit == &freeze.closed {
                continue;
            }
            if let Ok(Some(mid_bytes)) = history.file_at_commit(commit, STACK_LOCK_PATH)
                && let Ok(mid_lock) = StackLockView::parse_bytes(&mid_bytes)
                && mid_lock.pins_digest() != opened_digest
            {
                let mut mid_diffs = diff_lock_pins(&opened_lock, &mid_lock);
                for d in &mut mid_diffs {
                    *d = format!("{d} (at commit `{commit}`)");
                }
                pin_changes.extend(mid_diffs);
            }
        }
    }

    let expected_receipt = normalize_receipt(&freeze.receipt);
    let mut bad_receipt_runs = Vec::new();
    let mut all_window_runs = Vec::new();
    for run in campaign_runs {
        let in_window = run.commit.is_empty() || window_commit_set.contains(run.commit.as_str());
        if in_window {
            all_window_runs.push(run.run_id.clone());
        }
        if normalize_receipt(&run.stack_receipt) != expected_receipt {
            bad_receipt_runs.push(run.run_id.clone());
        }
    }
    all_window_runs.sort();
    all_window_runs.dedup();
    bad_receipt_runs.sort();
    bad_receipt_runs.dedup();

    let mut findings = Vec::new();
    if !pin_changes.is_empty() {
        let mut voided = all_window_runs;
        for r in &bad_receipt_runs {
            if !voided.contains(r) {
                voided.push(r.clone());
            }
        }
        voided.sort();
        findings.push(FirewallFinding {
            kind: KIND_PIN_MOVED_FREEZE.to_owned(),
            subject: format!("freeze:{}", freeze.campaign),
            package: None,
            pulling_crate: None,
            manifest_path: Some(STACK_LOCK_PATH.to_owned()),
            message: format!(
                "pin-moved-during-freeze in campaign `{}` ({}..={}): {}; voided runs: [{}]",
                freeze.campaign,
                freeze.opened,
                freeze.closed,
                pin_changes.join("; "),
                voided.join(", ")
            ),
            voided_runs: voided,
            blocking: true,
        });
    } else if !bad_receipt_runs.is_empty() {
        findings.push(FirewallFinding {
            kind: KIND_PIN_MOVED_FREEZE.to_owned(),
            subject: format!("freeze:{}", freeze.campaign),
            package: None,
            pulling_crate: None,
            manifest_path: Some(STACK_LOCK_PATH.to_owned()),
            message: format!(
                "pin-moved-during-freeze in campaign `{}`: runs [{}] do not carry frozen receipt `{expected_receipt}`",
                freeze.campaign,
                bad_receipt_runs.join(", ")
            ),
            voided_runs: bad_receipt_runs,
            blocking: true,
        });
    }

    findings
}

// ---------------------------------------------------------------------------
// Full Six-Step Exit Evaluator & Part 4 Output
// ---------------------------------------------------------------------------

/// One finding produced by `evaluate_firewall_exit`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirewallFinding {
    pub kind: String,
    pub subject: String,
    pub package: Option<String>,
    pub pulling_crate: Option<String>,
    pub manifest_path: Option<String>,
    pub message: String,
    pub voided_runs: Vec<String>,
    pub blocking: bool,
}

/// Per-foundation summary row for the `"Foundations"` exit report section (`N40-07` §4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PerFoundationSummary {
    pub id: String,
    pub name: String,
    pub first_use: String,
    pub admission_gate: String,
    pub record_pin: String,
    pub verdict: String,
}

/// Complete deterministic output of `firewall(Mn)` (`N40-07` §3–§4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirewallExitReport {
    pub schema: String,
    pub milestone: MilestoneId,
    pub lock_digest: String,
    pub u_packages: Vec<String>,
    pub u_groups: Vec<String>,
    pub a_foundations: Vec<String>,
    pub required_admitted: Vec<RequiredFoundationStatus>,
    pub required_fallback_adopted: Vec<RequiredFoundationStatus>,
    pub required_missing: Vec<RequiredFoundationStatus>,
    pub optional: Vec<OptionalFoundationStatus>,
    pub optional_routes_noted: Vec<OptionalRouteNote>,
    pub per_foundation: Vec<PerFoundationSummary>,
    pub routes_taken: Vec<String>,
    pub findings: Vec<FirewallFinding>,
}

impl FirewallExitReport {
    /// Return every blocking finding emitted across Steps 1–6.
    #[must_use]
    pub fn blocking_findings(&self) -> Vec<&FirewallFinding> {
        self.findings.iter().filter(|f| f.blocking).collect()
    }

    /// True when zero blocking findings were emitted.
    #[must_use]
    pub fn passed(&self) -> bool {
        self.findings.iter().all(|f| !f.blocking)
    }

    /// Convert to `N40-05` §5a [`AttachedCheckPayload`] (`check = "firewall"`).
    #[must_use]
    pub fn to_attached_check_payload(&self) -> AttachedCheckPayload {
        let blocks = self
            .blocking_findings()
            .into_iter()
            .map(|f| CheckBlock {
                id: format!("{}:{}", f.kind, f.subject),
                reason: format!("{}: {}", f.kind, f.message),
            })
            .collect();
        let warnings = self
            .optional_routes_noted
            .iter()
            .map(|n| CheckWarning {
                id: format!("{}:{}", n.fd, n.gate),
                text: format!(
                    "optional foundation `{}` ({}) failed; route `{}` required (recorded={}), non-blocking",
                    n.fd, n.gate, n.route, n.adr_recorded
                ),
            })
            .collect();
        AttachedCheckPayload {
            check: "firewall".to_owned(),
            milestone: self.milestone.as_str().to_owned(),
            section: render_foundations_section(self),
            blocks,
            warnings,
        }
    }

    /// Serialize the complete `frob.exit-firewall/1` structured report to canonical JSON.
    pub fn to_canonical_json(&self) -> Result<String, String> {
        let val = obj(vec![
            ("schema", JsonValue::String(self.schema.clone())),
            (
                "milestone",
                JsonValue::String(self.milestone.as_str().to_owned()),
            ),
            ("lock_digest", JsonValue::String(self.lock_digest.clone())),
            ("passed", JsonValue::Bool(self.passed())),
            (
                "u_packages",
                JsonValue::Array(
                    self.u_packages
                        .iter()
                        .cloned()
                        .map(JsonValue::String)
                        .collect(),
                ),
            ),
            (
                "u_groups",
                JsonValue::Array(
                    self.u_groups
                        .iter()
                        .cloned()
                        .map(JsonValue::String)
                        .collect(),
                ),
            ),
            (
                "a_foundations",
                JsonValue::Array(
                    self.a_foundations
                        .iter()
                        .cloned()
                        .map(JsonValue::String)
                        .collect(),
                ),
            ),
            (
                "routes_taken",
                JsonValue::Array(
                    self.routes_taken
                        .iter()
                        .cloned()
                        .map(JsonValue::String)
                        .collect(),
                ),
            ),
            (
                "optional_routes_noted",
                JsonValue::Array(
                    self.optional_routes_noted
                        .iter()
                        .map(|n| {
                            obj(vec![
                                ("fd", JsonValue::String(n.fd.clone())),
                                ("gate", JsonValue::String(n.gate.clone())),
                                ("route", JsonValue::String(n.route.clone())),
                                ("adr_recorded", JsonValue::Bool(n.adr_recorded)),
                            ])
                        })
                        .collect(),
                ),
            ),
            (
                "findings",
                JsonValue::Array(
                    self.findings
                        .iter()
                        .map(|f| {
                            obj(vec![
                                ("kind", JsonValue::String(f.kind.clone())),
                                ("subject", JsonValue::String(f.subject.clone())),
                                (
                                    "package",
                                    f.package.clone().map_or(JsonValue::Null, JsonValue::String),
                                ),
                                (
                                    "pulling_crate",
                                    f.pulling_crate
                                        .clone()
                                        .map_or(JsonValue::Null, JsonValue::String),
                                ),
                                (
                                    "manifest_path",
                                    f.manifest_path
                                        .clone()
                                        .map_or(JsonValue::Null, JsonValue::String),
                                ),
                                ("message", JsonValue::String(f.message.clone())),
                                (
                                    "voided_runs",
                                    JsonValue::Array(
                                        f.voided_runs
                                            .iter()
                                            .cloned()
                                            .map(JsonValue::String)
                                            .collect(),
                                    ),
                                ),
                                ("blocking", JsonValue::Bool(f.blocking)),
                            ])
                        })
                        .collect(),
                ),
            ),
            (
                "foundations_section",
                JsonValue::String(render_foundations_section(self)),
            ),
        ]);
        to_canonical_json(&val).map_err(|e| e.to_string())
    }
}

/// Optional inputs controlling [`evaluate_firewall_exit`].
#[derive(Debug, Clone, Default)]
pub struct FirewallEvalOptions {
    /// Per-milestone reachable uses up to `milestone`, used to compute `first(u)` in Step 4.
    /// When empty, `first(u)` defaults to `milestone` for every `u` in `current_uses`.
    pub milestone_uses: BTreeMap<MilestoneId, ReachableUses>,
    /// Explicit variant records supplied in memory (in addition to `registries/variants/*.toml`).
    pub variants: Vec<VariantRecord>,
    /// Explicit campaign run records for Step 6 at M7 (in addition to `receipts/campaigns/`).
    pub campaign_runs: Vec<CampaignRunRecord>,
    /// When `true`, check sibling checkouts under `repo_root` and refuse dirty siblings.
    pub check_dirty_siblings: bool,
    /// When `true`, skip Step 5 missing-foundation checks (for focused unit/graph tests).
    pub skip_missing_foundation_step: bool,
}

/// Execute all six steps of `firewall(Mn)` (`N40-07` §3).
#[allow(clippy::too_many_arguments)]
pub fn evaluate_firewall_exit(
    repo_root: &Path,
    milestone: MilestoneId,
    lock: &StackLockView,
    milestones: &MilestoneRegistry,
    gates: &GateStatusSnapshot,
    current_uses: &ReachableUses,
    delegate: &dyn NeverInheritedDelegate,
    history: &dyn RepoHistoryReader,
    opts: &FirewallEvalOptions,
) -> Result<FirewallExitReport, String> {
    let mut findings: Vec<FirewallFinding> = Vec::new();

    // Dirty sibling check (Considerations bullet 2): refuse evaluation on a dirty sibling.
    if opts.check_dirty_siblings {
        for dirty in check_siblings_clean(repo_root, lock) {
            findings.push(FirewallFinding {
                kind: KIND_DIRTY_SIBLING.to_owned(),
                subject: dirty.clone(),
                package: None,
                pulling_crate: None,
                manifest_path: Some(STACK_LOCK_PATH.to_owned()),
                message: format!(
                    "dirty sibling checkout `{dirty}`: firewall refuses evaluation on a dirty sibling"
                ),
                voided_runs: Vec::new(),
                blocking: true,
            });
        }
    }

    // Step 2: compute A(Mn) and fail on any u in U not in A.
    let allowed = effective_allowed_for_exit(lock, milestone);
    let a_foundations: Vec<String> = allowed.iter().cloned().collect();
    for (u, edges) in &current_uses.uses {
        let outside_fd = !allowed.contains(u.fd());
        let outside_group = match u {
            FirewallUse::Group { group, .. } => airlock_group_first_milestone(group)
                .is_some_and(|first_allowed| milestone < first_allowed),
            _ => false,
        };
        if outside_fd || outside_group {
            for edge in edges {
                findings.push(FirewallFinding {
                    kind: KIND_OUTSIDE_FIREWALL.to_owned(),
                    subject: format!("{}->{}", edge.pulling_crate, u.name()),
                    package: Some(u.name().to_owned()),
                    pulling_crate: Some(edge.pulling_crate.clone()),
                    manifest_path: (!edge.manifest_path.is_empty())
                        .then(|| edge.manifest_path.clone()),
                    message: format!(
                        "crate `{}` links `{}` ({}) which is outside {}'s allowed foundation set",
                        edge.pulling_crate,
                        u.name(),
                        u.fd(),
                        milestone.as_str()
                    ),
                    voided_runs: Vec::new(),
                    blocking: true,
                });
            }
        }
    }

    // Step 3: delegate per-use and per-pin checks (`unadmitted-use`, `admission-stale`)
    // exclusively to `N33a-07`'s `stack::admission::never_inherited`.
    let sorted_u = current_uses.sorted_uses();
    let delegated = delegate.check_uses(repo_root, &sorted_u)?;
    for df in &delegated.findings {
        findings.push(FirewallFinding {
            kind: df.kind.clone(),
            subject: df.subject.clone(),
            package: Some(df.subject.clone()),
            pulling_crate: None,
            manifest_path: (!df.path.is_empty()).then(|| df.path.clone()),
            message: df.message.clone(),
            voided_runs: Vec::new(),
            blocking: df.fails,
        });
    }

    // Step 4: milestone half of never-inherited (`admission-inherited`).
    let mut combined_ms_uses = opts.milestone_uses.clone();
    combined_ms_uses
        .entry(milestone)
        .or_insert_with(|| current_uses.clone());
    let first_map = first_use_by_milestone(&combined_ms_uses);
    let mut verified_pin_by_fd: BTreeMap<String, String> = BTreeMap::new();

    for u in &sorted_u {
        let Some(covering) = delegated.covering_records.get(u) else {
            continue;
        };
        if covering.is_empty() {
            // Already reported as `unadmitted-use` by Step 3 (`N33a-07`).
            continue;
        }
        let first_ms = first_map.get(u).copied().unwrap_or(milestone);
        match verify_milestone_half(u, first_ms, covering, milestones, history) {
            Ok(rec) => {
                if let Some(pin) = &rec.sibling_rev {
                    verified_pin_by_fd.insert(u.fd().to_owned(), pin.clone());
                }
            }
            Err(detail) => {
                findings.push(FirewallFinding {
                    kind: KIND_ADMISSION_INHERITED.to_owned(),
                    subject: u.subject(),
                    package: Some(u.name().to_owned()),
                    pulling_crate: current_uses
                        .uses
                        .get(u)
                        .and_then(|es| es.iter().next())
                        .map(|e| e.pulling_crate.clone()),
                    manifest_path: current_uses
                        .uses
                        .get(u)
                        .and_then(|es| es.iter().next())
                        .and_then(|e| {
                            (!e.manifest_path.is_empty()).then(|| e.manifest_path.clone())
                        }),
                    message: format!(
                        "use `{}` first reached at {} has no covering record at a {} pin: {detail}",
                        u.subject(),
                        first_ms,
                        first_ms
                    ),
                    voided_runs: Vec::new(),
                    blocking: true,
                });
            }
        }
    }

    // Step 5: missing foundations and route verification.
    let mrow = milestones.row(milestone);
    let milestone_routes = &mrow.if_missing.routes;
    let mut required_admitted = Vec::new();
    let mut required_fallback_adopted = Vec::new();
    let mut required_missing = Vec::new();
    let mut optional = Vec::new();
    let mut optional_routes_noted = Vec::new();
    let mut routes_taken = Vec::new();

    let mut ordered_fds: Vec<&FoundationLockRow> = lock.foundations.iter().collect();
    ordered_fds.sort_by(|a, b| view_sort_key(&a.id).cmp(&view_sort_key(&b.id)));

    for row in ordered_fds {
        let cell = row
            .firewall_cells
            .get(&milestone)
            .cloned()
            .unwrap_or_default();
        if row.is_required_at(milestone) {
            let (class, raw_st, kill_gate, fallback) = classify_foundation(row, milestone, gates);
            let mut route_taken: Option<String> = None;

            if !opts.skip_missing_foundation_step {
                match class {
                    RequiredClass::Admitted => {}
                    RequiredClass::FallbackAdopted => {
                        // Needs its kill ADR and nothing more.
                        let candidate_kills = kill_routes_for_foundation(
                            &row.id,
                            row,
                            kill_gate.as_deref(),
                            milestone_routes,
                        );
                        for kg in &candidate_kills {
                            if let Some(adr) =
                                find_recorded_kill_adr(repo_root, kg, milestone, gates)
                            {
                                route_taken = Some(format!("{kg} ({adr})"));
                                break;
                            }
                        }
                        if let Some(ref rt) = route_taken {
                            if !routes_taken.contains(rt) {
                                routes_taken.push(rt.clone());
                            }
                        } else {
                            findings.push(FirewallFinding {
                                kind: KIND_MISSING_ROUTE.to_owned(),
                                subject: row.id.clone(),
                                package: Some(row.name.clone()),
                                pulling_crate: None,
                                manifest_path: Some(GATES_PATH.to_owned()),
                                message: format!(
                                    "required foundation `{}` ({}) is `fallback-adopted` at {} without a recorded kill ADR (expected one of {:?})",
                                    row.id, row.name, milestone, candidate_kills
                                ),
                                voided_runs: Vec::new(),
                                blocking: true,
                            });
                        }
                    }
                    RequiredClass::Missing => {
                        // Requires either an applicable recorded kill ADR or a recorded variant
                        // from `if_missing.routes` (e.g. `variant:no-gpu` at M2).
                        let candidate_kills = kill_routes_for_foundation(
                            &row.id,
                            row,
                            kill_gate.as_deref(),
                            milestone_routes,
                        );
                        for kg in &candidate_kills {
                            if let Some(adr) =
                                find_recorded_kill_adr(repo_root, kg, milestone, gates)
                            {
                                route_taken = Some(format!("{kg} ({adr})"));
                                break;
                            }
                        }
                        if route_taken.is_none() {
                            for route in milestone_routes {
                                if route.starts_with("variant:")
                                    && variant_route_covers_foundation(route, &row.id, milestone)
                                    && let Some(found) = find_recorded_variant(
                                        repo_root,
                                        route,
                                        milestone,
                                        &opts.variants,
                                    )
                                {
                                    route_taken = Some(found);
                                    break;
                                }
                            }
                        }

                        if let Some(ref rt) = route_taken {
                            if !routes_taken.contains(rt) {
                                routes_taken.push(rt.clone());
                            }
                        } else {
                            findings.push(FirewallFinding {
                                kind: KIND_MISSING_ROUTE.to_owned(),
                                subject: row.id.clone(),
                                package: Some(row.name.clone()),
                                pulling_crate: None,
                                manifest_path: Some(GATES_PATH.to_owned()),
                                message: format!(
                                    "required foundation `{}` ({}) gate `{}` is `{raw_st}` at {} with no recorded route from {:?}",
                                    row.id,
                                    row.name,
                                    row.admission_gate,
                                    milestone,
                                    milestone_routes
                                ),
                                voided_runs: Vec::new(),
                                blocking: true,
                            });
                        }
                    }
                }
            }

            let entry = RequiredFoundationStatus {
                id: row.id.clone(),
                name: row.name.clone(),
                admission_gate: row.admission_gate.clone(),
                cell,
                class,
                raw_gate_status: raw_st,
                kill_gate,
                fallback,
                route_taken,
            };
            match class {
                RequiredClass::Admitted => required_admitted.push(entry),
                RequiredClass::FallbackAdopted => required_fallback_adopted.push(entry),
                RequiredClass::Missing => required_missing.push(entry),
            }
        } else if row.is_optional_at(milestone) {
            let (cls, raw_st, kill_gate, _) = classify_foundation(row, milestone, gates);
            let opt_class = if cls == RequiredClass::Admitted {
                OptionalClass::Admitted
            } else {
                OptionalClass::NotAdmitted
            };
            if opt_class == OptionalClass::NotAdmitted {
                let candidate_kills = kill_routes_for_foundation(
                    &row.id,
                    row,
                    kill_gate.as_deref(),
                    milestone_routes,
                );
                for kg in candidate_kills {
                    let adr_recorded =
                        find_recorded_kill_adr(repo_root, &kg, milestone, gates).is_some();
                    optional_routes_noted.push(OptionalRouteNote {
                        fd: row.id.clone(),
                        gate: row.admission_gate.clone(),
                        route: kg,
                        adr_recorded,
                    });
                }
            }
            optional.push(OptionalFoundationStatus {
                id: row.id.clone(),
                name: row.name.clone(),
                admission_gate: row.admission_gate.clone(),
                cell,
                class: opt_class,
                raw_gate_status: raw_st,
            });
        }
    }

    // Step 6: M7 freeze-window audit (runs at M7 only).
    if milestone == MilestoneId::M7 {
        let mut runs = opts.campaign_runs.clone();
        if let Some(ref freeze) = lock.freeze
            && !freeze.campaign.is_empty()
        {
            for r in load_campaign_runs(repo_root, &freeze.campaign) {
                if !runs.iter().any(|existing| existing.run_id == r.run_id) {
                    runs.push(r);
                }
            }
        }
        findings.extend(audit_m7_freeze_window(lock, history, &runs));
    }

    // Per-foundation summary table for Part 4 output.
    let mut per_foundation = Vec::new();
    let mut fd_first_use: BTreeMap<String, MilestoneId> = BTreeMap::new();
    for (u, &ms) in &first_map {
        fd_first_use
            .entry(u.fd().to_owned())
            .and_modify(|cur| {
                if ms < *cur {
                    *cur = ms;
                }
            })
            .or_insert(ms);
    }
    for row in &lock.foundations {
        let relevant = row.is_required_at(milestone)
            || row.is_optional_at(milestone)
            || fd_first_use.contains_key(&row.id);
        if !relevant {
            continue;
        }
        let first_use = fd_first_use
            .get(&row.id)
            .map(|m| m.as_str().to_owned())
            .or_else(|| row.first_needed.map(|m| m.as_str().to_owned()))
            .unwrap_or_else(|| "—".to_owned());
        let record_pin = verified_pin_by_fd
            .get(&row.id)
            .cloned()
            .or_else(|| row.git_rev.clone())
            .or_else(|| row.version.clone())
            .unwrap_or_else(|| "—".to_owned());
        let has_blocking = findings.iter().any(|f| {
            f.blocking && (f.subject == row.id || f.subject.starts_with(&format!("{}:", row.id)))
        });
        let verdict = if has_blocking {
            "blocks".to_owned()
        } else if let Some(req) = required_admitted.iter().find(|r| r.id == row.id) {
            req.class.as_str().to_owned()
        } else if let Some(req) = required_fallback_adopted
            .iter()
            .chain(required_missing.iter())
            .find(|r| r.id == row.id)
        {
            match &req.route_taken {
                Some(rt) => format!("{} (route: {rt})", req.class.as_str()),
                None => req.class.as_str().to_owned(),
            }
        } else if let Some(opt) = optional.iter().find(|o| o.id == row.id) {
            format!("optional ({})", opt.class.as_str())
        } else {
            "clean".to_owned()
        };
        per_foundation.push(PerFoundationSummary {
            id: row.id.clone(),
            name: row.name.clone(),
            first_use,
            admission_gate: row.admission_gate.clone(),
            record_pin,
            verdict,
        });
    }
    per_foundation.sort_by(|a, b| view_sort_key(&a.id).cmp(&view_sort_key(&b.id)));

    Ok(FirewallExitReport {
        schema: EXIT_FIREWALL_SCHEMA.to_owned(),
        milestone,
        lock_digest: lock.raw_digest.clone(),
        u_packages: current_uses.package_names(),
        u_groups: current_uses.group_names(),
        a_foundations,
        required_admitted,
        required_fallback_adopted,
        required_missing,
        optional,
        optional_routes_noted,
        per_foundation,
        routes_taken,
        findings,
    })
}

// ---------------------------------------------------------------------------
// Part 4: Render `"Foundations"` section for the milestone exit report
// ---------------------------------------------------------------------------

/// Render the `"Foundations"` section of the milestone exit report (`N40-07` §4).
#[must_use]
pub fn render_foundations_section(report: &FirewallExitReport) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "## Foundations (`firewall({})`)\n", report.milestone);
    let _ = writeln!(
        out,
        "- Lock digest: `{}`\n- Reachable uses `U`: {} package(s), {} airlock group(s)\n- Allowed set `A({})`: {} foundation(s)\n",
        report.lock_digest,
        report.u_packages.len(),
        report.u_groups.len(),
        report.milestone,
        report.a_foundations.len()
    );

    let _ = writeln!(
        out,
        "### Required and admitted ({})\n",
        report.required_admitted.len()
    );
    if report.required_admitted.is_empty() {
        out.push_str("- none\n\n");
    } else {
        for r in &report.required_admitted {
            let _ = writeln!(
                out,
                "- `{}` ({}, {}): {}",
                r.id, r.name, r.admission_gate, r.cell
            );
        }
        out.push('\n');
    }

    let not_admitted_len = report.required_fallback_adopted.len() + report.required_missing.len();
    let _ = writeln!(out, "### Required and not admitted ({not_admitted_len})\n");
    if not_admitted_len == 0 {
        out.push_str("- none\n\n");
    } else {
        for r in report
            .required_fallback_adopted
            .iter()
            .chain(report.required_missing.iter())
        {
            let route_note = r.route_taken.as_deref().unwrap_or("none on record");
            let _ = writeln!(
                out,
                "- `{}` ({}, {}) [{} / {}]: route={route_note}; fallback={}",
                r.id,
                r.name,
                r.admission_gate,
                r.class.as_str(),
                r.raw_gate_status,
                r.fallback
            );
        }
        out.push('\n');
    }

    let _ = writeln!(out, "### Optional ({})\n", report.optional.len());
    if report.optional.is_empty() {
        out.push_str("- none\n\n");
    } else {
        for o in &report.optional {
            let _ = writeln!(
                out,
                "- `{}` ({}, {}): {} [{}]",
                o.id,
                o.name,
                o.admission_gate,
                o.class.status_text(),
                o.cell
            );
        }
        out.push('\n');
    }

    out.push_str("### Per-foundation status\n\n");
    out.push_str("| Foundation | First use | Admission gate | Record pin | Verdict |\n");
    out.push_str("|---|---|---|---|---|\n");
    for pf in &report.per_foundation {
        let short_pin =
            if pf.record_pin.len() > 12 && pf.record_pin.bytes().all(|b| b.is_ascii_hexdigit()) {
                &pf.record_pin[..12]
            } else {
                pf.record_pin.as_str()
            };
        let _ = writeln!(
            out,
            "| {} (`{}`) | {} | {} | `{}` | {} |",
            pf.name, pf.id, pf.first_use, pf.admission_gate, short_pin, pf.verdict
        );
    }
    out.push('\n');

    out.push_str("### Missing-foundation routes taken\n\n");
    if report.routes_taken.is_empty() {
        out.push_str("- none\n\n");
    } else {
        for rt in &report.routes_taken {
            let _ = writeln!(out, "- {rt}");
        }
        out.push('\n');
    }

    if !report.optional_routes_noted.is_empty() {
        out.push_str("### Optional sibling gate routes (non-blocking)\n\n");
        for note in &report.optional_routes_noted {
            let _ = writeln!(
                out,
                "- `{}` ({}): route `{}` (recorded={})",
                note.fd, note.gate, note.route, note.adr_recorded
            );
        }
        out.push('\n');
    }

    out.push_str("### Findings\n\n");
    if report.findings.is_empty() {
        out.push_str("- none\n");
    } else {
        for f in &report.findings {
            let sev = if f.blocking { "BLOCK" } else { "NOTE" };
            let _ = writeln!(out, "- {sev} `{}` (`{}`): {}", f.kind, f.subject, f.message);
        }
    }
    out
}

/// High-level workspace evaluation helper invoked by `exit_review check-firewall` /
/// `scripts/exit/firewall.sh` (`N40-05` §5a step 5, `N40-07`).
pub fn evaluate_workspace_firewall(
    root: &Path,
    milestone: MilestoneId,
    metadata_override: Option<&Path>,
    target_crates: Option<&[String]>,
    opts: &FirewallEvalOptions,
    skip_delegate: bool,
) -> Result<FirewallExitReport, String> {
    let lock = StackLockView::load(&root.join(STACK_LOCK_PATH))?;
    let milestones = MilestoneRegistry::load(&root.join(MILESTONES_PATH))
        .map_err(|e| format!("load `{MILESTONES_PATH}`: {e}"))?;
    let gates = GateStatusSnapshot::load(&root.join(GATES_PATH))?;

    let graph = match metadata_override {
        Some(path) => {
            let bytes =
                fs::read(path).map_err(|e| format!("read metadata `{}`: {e}", path.display()))?;
            CargoMetadataGraph::parse_json_bytes(&bytes)?
        }
        None => {
            let manifest = root.join("Cargo.toml");
            if manifest.is_file() && root.join("Cargo.lock").is_file() {
                CargoMetadataGraph::load_from_cargo(&manifest, false)
                    .unwrap_or_else(|_| CargoMetadataGraph::from_workspace_manifests(root))
            } else {
                CargoMetadataGraph::from_workspace_manifests(root)
            }
        }
    };
    let current_uses = extract_reachable_uses(&graph, target_crates, &lock);
    let history = GitRepoHistory::new(root);

    if skip_delegate {
        struct NoopDelegate;
        impl NeverInheritedDelegate for NoopDelegate {
            fn check_uses(
                &self,
                _repo_root: &Path,
                _uses: &[FirewallUse],
            ) -> Result<DelegatedNeverInherited, String> {
                Ok(DelegatedNeverInherited::default())
            }
        }
        evaluate_firewall_exit(
            root,
            milestone,
            &lock,
            &milestones,
            &gates,
            &current_uses,
            &NoopDelegate,
            &history,
            opts,
        )
    } else {
        let delegate = XtaskNeverInheritedDelegate::default();
        evaluate_firewall_exit(
            root,
            milestone,
            &lock,
            &milestones,
            &gates,
            &current_uses,
            &delegate,
            &history,
            opts,
        )
    }
}

/// Convenience helper loading `registries/gates.toml` via the full register parser and validating
/// `admission_parts_per_exit` (`N40-07` §2).
pub fn load_and_validate_admission_parts(root: &Path) -> Result<[Vec<String>; 9], String> {
    let bytes = fs::read(root.join(GATES_PATH)).map_err(|e| format!("read `{GATES_PATH}`: {e}"))?;
    let reg = parse_register_bytes(&bytes, GATES_PATH).map_err(|vs| {
        let summary = vs
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("; ");
        format!("parse `{GATES_PATH}`: {summary}")
    })?;
    validate_admission_parts_per_exit(&reg)
}

// ---------------------------------------------------------------------------
// Unit tests (`cargo test -p frob-conformance exit::firewall::`)
// Never deletes files or directories (AGENTS.md Rule 6).
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    use crate::admission::{
        ADMISSION_SCHEMA, AdmissionCovers, AdmissionRecord, AdmissionStatus, ControlResult,
        HostInfo, MeasureNum, MeasureRelation, MeasuredEntry, RecordedBy,
    };
    use frob_core::canon::to_canonical;

    static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

    fn repo_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("crates/")
            .parent()
            .expect("repo root")
            .to_path_buf()
    }

    fn fresh_dir(tag: &str) -> PathBuf {
        let n = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = env::temp_dir().join(format!(
            "frob_exit_firewall_{tag}_{}_{}",
            std::process::id(),
            n
        ));
        fs::create_dir_all(&dir).expect("create scratch dir");
        dir
    }

    fn committed_lock() -> StackLockView {
        StackLockView::load(&repo_root().join(STACK_LOCK_PATH)).expect("load franken-stack.lock")
    }

    fn committed_milestones() -> MilestoneRegistry {
        MilestoneRegistry::load(&repo_root().join(MILESTONES_PATH))
            .expect("load registries/milestones.toml")
    }

    fn committed_gates() -> GateStatusSnapshot {
        GateStatusSnapshot::load(&repo_root().join(GATES_PATH)).expect("load registries/gates.toml")
    }

    /// In-memory delegate for focused unit tests that isolate Steps 2, 4, 5, or 6.
    struct MockDelegate {
        response: DelegatedNeverInherited,
    }

    impl NeverInheritedDelegate for MockDelegate {
        fn check_uses(
            &self,
            _repo_root: &Path,
            _uses: &[FirewallUse],
        ) -> Result<DelegatedNeverInherited, String> {
            Ok(self.response.clone())
        }
    }

    /// In-memory git history reader for deterministic D0 unit tests.
    struct MemoryHistory {
        timestamps: BTreeMap<String, i64>,
        files: BTreeMap<(String, String), Vec<u8>>,
        order: Vec<String>,
    }

    impl MemoryHistory {
        fn new(order: Vec<&str>) -> Self {
            Self {
                timestamps: BTreeMap::new(),
                files: BTreeMap::new(),
                order: order.into_iter().map(str::to_owned).collect(),
            }
        }

        fn set_commit(&mut self, rev: &str, ts_iso: &str) {
            let secs = parse_iso_utc_secs(ts_iso).expect("valid iso ts");
            self.timestamps.insert(rev.to_owned(), secs);
        }

        fn set_file(&mut self, rev: &str, rel_path: &str, content: &str) {
            self.files.insert(
                (rev.to_owned(), rel_path.to_owned()),
                content.as_bytes().to_vec(),
            );
        }
    }

    impl RepoHistoryReader for MemoryHistory {
        fn commit_timestamp_secs(&self, rev: &str) -> Result<i64, String> {
            self.timestamps
                .get(rev)
                .copied()
                .ok_or_else(|| format!("unknown commit `{rev}`"))
        }

        fn file_at_commit(&self, rev: &str, rel_path: &str) -> Result<Option<Vec<u8>>, String> {
            Ok(self
                .files
                .get(&(rev.to_owned(), rel_path.to_owned()))
                .cloned())
        }

        fn is_ancestor(&self, ancestor: &str, descendant: &str) -> Result<bool, String> {
            let Some(a) = self.order.iter().position(|r| r == ancestor) else {
                return Ok(false);
            };
            let Some(b) = self.order.iter().position(|r| r == descendant) else {
                return Ok(false);
            };
            Ok(a <= b)
        }

        fn commits_in_window(&self, opened: &str, closed: &str) -> Result<Vec<String>, String> {
            let a = self
                .order
                .iter()
                .position(|r| r == opened)
                .ok_or_else(|| format!("opened `{opened}` not in history"))?;
            let b = self
                .order
                .iter()
                .position(|r| r == closed)
                .ok_or_else(|| format!("closed `{closed}` not in history"))?;
            if a > b {
                return Err("opened after closed".to_owned());
            }
            Ok(self.order[a..=b].to_vec())
        }
    }

    /// Run git inside a synthetic test directory without `-c` CLI flags (uses `GIT_CONFIG_COUNT`).
    fn git_synthetic(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_CONFIG_COUNT", "2")
            .env("GIT_CONFIG_KEY_0", "commit.gpgsign")
            .env("GIT_CONFIG_VALUE_0", "false")
            .env("GIT_CONFIG_KEY_1", "core.autocrlf")
            .env("GIT_CONFIG_VALUE_1", "false")
            .env("GIT_AUTHOR_NAME", "synthetic")
            .env("GIT_AUTHOR_EMAIL", "synthetic@example.com")
            .env("GIT_AUTHOR_DATE", "2026-11-24T00:00:00Z")
            .env("GIT_COMMITTER_NAME", "synthetic")
            .env("GIT_COMMITTER_EMAIL", "synthetic@example.com")
            .env("GIT_COMMITTER_DATE", "2026-11-24T00:00:00Z")
            .output()
            .expect("spawn synthetic git");
        assert!(
            out.status.success(),
            "synthetic git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    fn write_m2_no_gpu_variant_file(root: &Path) {
        let dir = root.join("registries/variants");
        fs::create_dir_all(&dir).expect("mkdir variants");
        fs::write(
            dir.join("m2-no-gpu.toml"),
            r#"schema = "frob.exit-variant/1"
id = "m2-no-gpu"
name = "M2 no-GPU variant"
milestone = "M2"
adr = "docs/adr/ADR-OPEN-SPARK-1-NO-GPU.md"

[[gate]]
id = "GATE-SPARK-03"
reason = "CUDA throughput rows: no admitted, ratified device"
"#,
        )
        .expect("write m2-no-gpu variant");
    }

    #[test]
    fn view_equals_table() {
        let lock = committed_lock();
        let milestones = committed_milestones();
        milestones
            .validate_firewall_fields()
            .expect("all 9 milestones carry valid needs_note and if_missing");

        // Confirm registries/milestones.toml holds zero foundation-list keys.
        let raw_ms =
            fs::read_to_string(repo_root().join(MILESTONES_PATH)).expect("read milestones.toml");
        for forbidden in ["required_at", "optional_at", "foundations ="] {
            assert!(
                !raw_ms.contains(forbidden),
                "registries/milestones.toml must not store foundation membership (`{forbidden}`)"
            );
        }

        let rows = firewall_view(&lock, &milestones);
        assert_eq!(rows.len(), 9, "must render all 9 milestones M0..=M8");

        type ExpectedViewRow<'a> = (
            MilestoneId,
            &'a [&'a str],
            &'a [&'a str],
            &'a str,
            &'a [&'a str],
        );
        let expected: &[ExpectedViewRow<'_>] = &[
            (
                MilestoneId::M0,
                &[],
                &[],
                "A failed admission is the result, and its fallback is decided here",
                &["KILL-FSIM", "KILL-MCP"],
            ),
            (
                MilestoneId::M1,
                &["FD-FSIM", "FD-ASUP", "FD-FSQL"],
                &["FD-FSYM", "FD-FMCP", "FD-FNP", "FD-FSCI"],
                "CLI only; no kernel certificates. The mission slice is unaffected, because `frob-verify` uses the standard library alone",
                &["KILL-FSIM", "KILL-MCP"],
            ),
            (
                MilestoneId::M2,
                &[
                    "FD-FSIM", "FD-ASUP", "FD-CUDA", "FD-FT", "FD-FSYM", "FD-FNP",
                ],
                &[],
                "The no-GPU variant of M2; KILL-KIR; KILL-METAL",
                &["variant:no-gpu", "KILL-KIR", "KILL-METAL"],
            ),
            (
                MilestoneId::M3,
                &["FD-FSIM", "FD-ASUP", "FD-FSQL", "FD-FMCP"],
                &["FD-FNP", "FD-FTUI", "FD-F3D", "FD-FDGR"],
                "Local implementations against the same known answers; KILL-MCP; KILL-TUI; plain Three.js",
                &["KILL-MCP", "KILL-TUI"],
            ),
            (
                MilestoneId::M4,
                &["FD-FSIM", "FD-FT", "FD-FSYM", "FD-FMCP"],
                &[],
                "The numerical lane of KILL-SYNTH-LINKAGE; policies are exchanged in the native checkpoint format only",
                &["KILL-SYNTH-LINKAGE"],
            ),
            (
                MilestoneId::M5,
                &["FD-FSIM", "FD-FSYM", "FD-FLN"],
                &["FD-FDGR"],
                "KILL-LEMMA; KILL-REFLECT; KILL-INGEST; the Foundry kill gates",
                &["KILL-LEMMA", "KILL-REFLECT", "KILL-INGEST"],
            ),
            (
                MilestoneId::M6,
                &["FD-FSIM"],
                &["FD-FTX"],
                "The epic is not funded",
                &["epic:unfunded"],
            ),
            (
                MilestoneId::M7,
                &[],
                &["FD-FMCP"],
                "A pin move or a toolchain train voids the runs it spans",
                &["freeze:void-spanning-runs"],
            ),
            (
                MilestoneId::M8,
                &[],
                &["FD-FFW"],
                "The epic is not funded",
                &["epic:unfunded"],
            ),
        ];

        for (row, &(exp_ms, exp_needs, exp_opt, exp_if_missing, exp_routes)) in
            rows.iter().zip(expected.iter())
        {
            assert_eq!(row.milestone, exp_ms);
            let actual_needs: Vec<&str> = row.needs.iter().map(|e| e.fd.as_str()).collect();
            let actual_opt: Vec<&str> =
                row.uses_if_admitted.iter().map(|e| e.fd.as_str()).collect();
            assert_eq!(
                actual_needs.as_slice(),
                exp_needs,
                "needs mismatch at {exp_ms}"
            );
            assert_eq!(
                actual_opt.as_slice(),
                exp_opt,
                "uses_if_admitted mismatch at {exp_ms}"
            );
            assert_eq!(row.if_missing_text, exp_if_missing);
            let actual_routes: Vec<&str> =
                row.if_missing_routes.iter().map(String::as_str).collect();
            assert_eq!(actual_routes.as_slice(), exp_routes);
        }

        // Verify M0 and M7 notes, and fastmcp_rust at M7 renders under "Uses if admitted".
        assert!(rows[0].needs_note.contains("Nothing is relied on"));
        assert!(rows[0].needs_note.contains("FD-FMCP-01"));
        assert!(rows[0].needs_note.contains("FD-ASUP-01"));
        assert_eq!(
            rows[7].needs_note,
            "Every pin and T frozen for the length of the tournament"
        );
        for idx in [1, 2, 3, 4, 5, 6, 8] {
            assert!(
                rows[idx].needs_note.is_empty(),
                "M{idx} needs_note must be empty"
            );
        }

        let md = render_firewall_view_markdown(&rows);
        let lines: Vec<&str> = md.lines().collect();
        assert_eq!(lines.len(), 11, "header + separator + 9 milestone rows");
        assert!(lines[9].starts_with("| M7 | Every pin and T frozen"));
        assert!(lines[9].contains("| fastmcp_rust (rival access) |"));
        assert!(lines[10].starts_with("| M8 | — | franken_firmware (pattern [M]) |"));
    }

    #[test]
    fn allowed_set_is_cumulative() {
        let lock = committed_lock();
        let mut prev = BTreeSet::new();
        for ms in MilestoneId::ALL {
            let cur = allowed_foundations(&lock, ms);
            assert!(
                prev.is_subset(&cur),
                "allowed_foundations must be cumulative at {ms}: prev={prev:?}, cur={cur:?}"
            );
            prev = cur;
        }
        let a0 = allowed_foundations(&lock, MilestoneId::M0);
        let a1 = allowed_foundations(&lock, MilestoneId::M1);
        let a2 = allowed_foundations(&lock, MilestoneId::M2);
        assert!(a0.is_subset(&a1));
        assert!(a1.is_subset(&a2));
        assert!(!a1.contains("FD-CUDA"), "cudarc must not be in A(M1)");
        assert!(a2.contains("FD-CUDA"), "cudarc must be in A(M2)");
    }

    #[test]
    fn allowed_set_read_from_lock() {
        let mut lock = committed_lock();
        let milestones = committed_milestones();

        // Baseline: FD-FTUI is only optional at M3, not M4, and not in A(M1).
        let base_a1 = allowed_foundations(&lock, MilestoneId::M1);
        let base_view = firewall_view(&lock, &milestones);
        assert!(!base_a1.contains("FD-FTUI"));
        assert!(
            !base_view[MilestoneId::M1.index()]
                .uses_if_admitted
                .iter()
                .any(|e| e.fd == "FD-FTUI")
        );

        // Mutate ONLY `optional_at` on `FD-FTUI` in the lock (zero edit to milestones.toml).
        let ftui = lock
            .foundations
            .iter_mut()
            .find(|f| f.id == "FD-FTUI")
            .expect("FD-FTUI present");
        ftui.optional_at.push(MilestoneId::M1);

        let updated_a1 = allowed_foundations(&lock, MilestoneId::M1);
        let updated_view = firewall_view(&lock, &milestones);
        assert!(
            updated_a1.contains("FD-FTUI"),
            "changing optional_at in lock must update A(M1)"
        );
        assert!(
            updated_view[MilestoneId::M1.index()]
                .uses_if_admitted
                .iter()
                .any(|e| e.fd == "FD-FTUI"),
            "changing optional_at in lock must update the rendered view with no milestone edit"
        );
    }

    #[test]
    fn outside_firewall_detected() {
        let lock = committed_lock();
        let milestones = committed_milestones();
        let gates = committed_gates();
        let root = fresh_dir("outside_fw");

        // Synthetic `cargo metadata --format-version 1` graph where an M1 crate (`frob-sim`)
        // pulls `cudarc`.
        let metadata_json = r#"{
            "packages": [
                {
                    "id": "ws:frob-sim",
                    "name": "frob-sim",
                    "manifest_path": "crates/frob-sim/Cargo.toml"
                },
                {
                    "id": "ext:cudarc",
                    "name": "cudarc",
                    "manifest_path": "/vendor/cudarc/Cargo.toml"
                }
            ],
            "workspace_members": ["ws:frob-sim"],
            "resolve": {
                "nodes": [
                    {
                        "id": "ws:frob-sim",
                        "deps": [
                            { "pkg": "ext:cudarc", "dep_kinds": [ { "kind": null } ] }
                        ],
                        "features": []
                    }
                ]
            }
        }"#;
        let graph =
            CargoMetadataGraph::parse_json_bytes(metadata_json.as_bytes()).expect("parse metadata");
        let uses = extract_reachable_uses(&graph, None, &lock);

        let delegate = MockDelegate {
            response: DelegatedNeverInherited::default(),
        };
        let history = MemoryHistory::new(vec![]);
        let opts = FirewallEvalOptions {
            skip_missing_foundation_step: true,
            ..FirewallEvalOptions::default()
        };

        let report_m1 = evaluate_firewall_exit(
            &root,
            MilestoneId::M1,
            &lock,
            &milestones,
            &gates,
            &uses,
            &delegate,
            &history,
            &opts,
        )
        .expect("eval M1");
        assert!(
            report_m1.findings.iter().any(|f| {
                f.kind == KIND_OUTSIDE_FIREWALL
                    && f.package.as_deref() == Some("cudarc")
                    && f.pulling_crate.as_deref() == Some("frob-sim")
                    && f.blocking
            }),
            "M1 crate linking cudarc must fail foundation-outside-firewall naming the edge: {:?}",
            report_m1.findings
        );

        // At M2, `cudarc` IS in A(M2) -> zero `foundation-outside-firewall` findings.
        let report_m2 = evaluate_firewall_exit(
            &root,
            MilestoneId::M2,
            &lock,
            &milestones,
            &gates,
            &uses,
            &delegate,
            &history,
            &opts,
        )
        .expect("eval M2");
        assert!(
            !report_m2
                .findings
                .iter()
                .any(|f| f.kind == KIND_OUTSIDE_FIREWALL),
            "cudarc is allowed at M2: {:?}",
            report_m2.findings
        );
    }

    #[test]
    fn never_inherited() {
        let lock = committed_lock();
        let mut milestones = committed_milestones();
        let gates = committed_gates();
        let root = fresh_dir("never_inherited");

        let m0_commit = "1111111111111111111111111111111111111111";
        let m3_commit = "3333333333333333333333333333333333333333";
        let fsim_pin_m0 = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let fsim_pin_m3 = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

        milestones.milestones[MilestoneId::M0.index()].started =
            format!("{m0_commit} 2026-11-24T00:00Z");
        milestones.milestones[MilestoneId::M0.index()].exited =
            format!("{m0_commit} 2026-12-01T00:00Z");
        milestones.milestones[MilestoneId::M3.index()].started =
            format!("{m3_commit} 2027-02-01T00:00Z");

        let lock_m0 = format!(
            "toolchain = \"nightly-2026-08-31\"\n\n\
             [[foundation]]\nid = \"FD-FSIM\"\nname = \"frankensim\"\n\
             git_rev = \"{fsim_pin_m0}\"\nfeatures = [\"referee\"]\n\
             required_at = [\"M1\", \"M3\"]\noptional_at = []\n\
             firewall_cells = {{ M1 = \"referee\", M3 = \"statistics\" }}\n"
        );
        let lock_m3 = format!(
            "toolchain = \"nightly-2026-08-31\"\n\n\
             [[foundation]]\nid = \"FD-FSIM\"\nname = \"frankensim\"\n\
             git_rev = \"{fsim_pin_m3}\"\nfeatures = [\"referee\", \"stats\"]\n\
             required_at = [\"M1\", \"M3\"]\noptional_at = []\n\
             firewall_cells = {{ M1 = \"referee\", M3 = \"statistics\" }}\n"
        );

        let mut history = MemoryHistory::new(vec![m0_commit, m3_commit]);
        history.set_commit(m0_commit, "2026-11-25T00:00:00Z");
        history.set_commit(m3_commit, "2027-02-05T00:00:00Z");
        history.set_file(m0_commit, STACK_LOCK_PATH, &lock_m0);
        history.set_file(
            m0_commit,
            "crates/frob-fsim/Cargo.toml",
            "[features]\ndefault = [\"referee\"]\n",
        );
        history.set_file(m3_commit, STACK_LOCK_PATH, &lock_m3);
        history.set_file(
            m3_commit,
            "crates/frob-fsim/Cargo.toml",
            "[features]\ndefault = [\"referee\", \"stats\"]\n",
        );

        let stats_use = FirewallUse::Group {
            fd: "FD-FSIM".to_owned(),
            group: "stats".to_owned(),
        };
        let mut uses_m3 = ReachableUses::default();
        uses_m3
            .uses
            .entry(stats_use.clone())
            .or_default()
            .insert(UseEdge {
                pulling_crate: "frob-arena".to_owned(),
                manifest_path: "crates/frob-arena/Cargo.toml".to_owned(),
                test_only: false,
            });

        let mut ms_uses = BTreeMap::new();
        ms_uses.insert(MilestoneId::M0, ReachableUses::default());
        ms_uses.insert(MilestoneId::M3, uses_m3.clone());
        let opts = FirewallEvalOptions {
            milestone_uses: ms_uses,
            skip_missing_foundation_step: true,
            ..FirewallEvalOptions::default()
        };

        // Case 1: Only an M0-pinned record exists -> fails `admission-inherited`.
        let mut cov_m0 = BTreeMap::new();
        cov_m0.insert(
            stats_use.clone(),
            vec![DelegatedCoveringRecord {
                gate: "INT-FSIM-14".to_owned(),
                hash: "1".repeat(64),
                repo_rev: m0_commit.to_owned(),
                sibling_rev: Some(fsim_pin_m0.to_owned()),
                toolchain: "nightly-2026-08-31".to_owned(),
                date: "2026-11-25T00:00:00Z".to_owned(),
                status: "pass".to_owned(),
            }],
        );
        let del_m0 = MockDelegate {
            response: DelegatedNeverInherited {
                findings: Vec::new(),
                covering_records: cov_m0,
            },
        };
        let rep_fail = evaluate_firewall_exit(
            &root,
            MilestoneId::M3,
            &lock,
            &milestones,
            &gates,
            &uses_m3,
            &del_m0,
            &history,
            &opts,
        )
        .expect("eval inherited");
        assert!(
            rep_fail
                .findings
                .iter()
                .any(|f| f.kind == KIND_ADMISSION_INHERITED && f.subject == "FD-FSIM:stats"),
            "M0 record for M3 group `stats` must fail `admission-inherited`: {:?}",
            rep_fail.findings
        );

        // Case 2: Record pinned at an M3 commit with `stats` enabled -> passes.
        let mut cov_m3 = BTreeMap::new();
        cov_m3.insert(
            stats_use,
            vec![DelegatedCoveringRecord {
                gate: "INT-FSIM-14".to_owned(),
                hash: "3".repeat(64),
                repo_rev: m3_commit.to_owned(),
                sibling_rev: Some(fsim_pin_m3.to_owned()),
                toolchain: "nightly-2026-08-31".to_owned(),
                date: "2027-02-05T00:00:00Z".to_owned(),
                status: "pass".to_owned(),
            }],
        );
        let del_m3 = MockDelegate {
            response: DelegatedNeverInherited {
                findings: Vec::new(),
                covering_records: cov_m3,
            },
        };
        let rep_pass = evaluate_firewall_exit(
            &root,
            MilestoneId::M3,
            &lock,
            &milestones,
            &gates,
            &uses_m3,
            &del_m3,
            &history,
            &opts,
        )
        .expect("eval fresh M3");
        assert!(
            rep_pass.blocking_findings().is_empty(),
            "M3 record at M3 pin must pass: {:?}",
            rep_pass.findings
        );
    }

    #[test]
    fn per_use_findings_are_delegated() {
        // Static guard: production code in `exit/firewall.rs` contains no second implementation
        // of `unadmitted-use` or `admission-stale` and never scans `receipts/admissions`.
        let src =
            fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/exit/firewall.rs"))
                .expect("read firewall.rs");
        let prod = src.split("#[cfg(test)]").next().unwrap_or(&src);
        let code_only: String = prod
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        for forbidden in ["unadmitted-use", "admission-stale", "receipts/admissions"] {
            assert!(
                !code_only.contains(forbidden),
                "production code of exit/firewall.rs must delegate `{forbidden}` exclusively to N33a-07"
            );
        }

        // Live delegation round-trip through the real `xtask check-stack --report never-inherited`
        // binary (executing `xtask::stack::admission::never_inherited` directly).
        let base = fresh_dir("delegated_live");
        let sib = base.join("frankensim");
        fs::create_dir_all(sib.join("crates/fs-uq/src")).expect("mkdir sib");
        git_synthetic(&sib, &["init", "-q", "-b", "main"]);
        fs::write(
            sib.join("crates/fs-uq/Cargo.toml"),
            "[package]\nname = \"fs-uq\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )
        .expect("sib manifest");
        fs::write(
            sib.join("crates/fs-uq/src/lib.rs"),
            "pub const X: u32 = 1;\n",
        )
        .expect("sib lib");
        git_synthetic(&sib, &["add", "."]);
        git_synthetic(&sib, &["commit", "-q", "-m", "sib init"]);
        let sib_rev_1 = git_synthetic(&sib, &["rev-parse", "HEAD"]);

        let repo = base.join("repo");
        fs::create_dir_all(repo.join("crates/frob-fsim/src")).expect("mkdir repo");
        fs::create_dir_all(repo.join(".cargo")).expect("mkdir .cargo");
        fs::create_dir_all(repo.join("registries")).expect("mkdir registries");
        fs::create_dir_all(repo.join("receipts/outputs")).expect("mkdir outputs");
        fs::create_dir_all(repo.join("receipts/admissions/INT-FSIM-14")).expect("mkdir adm");
        git_synthetic(&repo, &["init", "-q", "-b", "main"]);
        fs::write(
            repo.join("rust-toolchain.toml"),
            "[toolchain]\nchannel = \"nightly-2026-08-31\"\n",
        )
        .expect("toolchain");
        fs::write(
            repo.join(".cargo/config.toml"),
            "[env]\nFRANKENSIM_DEPGRAPH_SALT = \"synthetic-v1\"\n",
        )
        .expect("cargo config");
        fs::write(
            repo.join("registries/lifts.toml"),
            "schema = \"frob.lifts/1\"\n",
        )
        .expect("lifts");
        fs::write(
            repo.join("Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = [\"crates/frob-fsim\"]\n",
        )
        .expect("ws cargo");
        fs::write(
            repo.join("crates/frob-fsim/Cargo.toml"),
            "[package]\nname = \"frob-fsim\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
             [dependencies]\nfs-uq = { path = \"../../../frankensim/crates/fs-uq\" }\n\n\
             [features]\ndefault = [\"referee\", \"stats\"]\nreferee = []\nstats = []\n",
        )
        .expect("fsim cargo");
        fs::write(
            repo.join("crates/frob-fsim/src/lib.rs"),
            "pub use fs_uq::X;\n",
        )
        .expect("lib");
        fs::write(
            repo.join("Cargo.lock"),
            "# This file is automatically @generated by Cargo.\nversion = 4\n\n\
             [[package]]\nname = \"frob-fsim\"\nversion = \"0.1.0\"\ndependencies = [\"fs-uq\"]\n\n\
             [[package]]\nname = \"fs-uq\"\nversion = \"0.1.0\"\n",
        )
        .expect("Cargo.lock");
        let lock_v1 = format!(
            "toolchain = \"nightly-2026-08-31\"\n\n\
             [[foundation]]\nid = \"FD-FSIM\"\nname = \"frankensim\"\nposture = \"consume-path\"\n\
             path = \"../frankensim\"\ngit_rev = \"{sib_rev_1}\"\ntoolchain = \"nightly-2026-08-31\"\n\
             features = [\"referee\", \"stats\"]\n\
             build_env = {{ FRANKENSIM_DEPGRAPH_SALT = \"synthetic-v1\" }}\n\
             confined_to = [\"frob-fsim\"]\nadmission_gate = \"INT-FSIM-01..18\"\n\
             fallback = \"KILL-FSIM\"\nfirst_needed = \"M0\"\nrequired_at = [\"M1\", \"M3\"]\n\
             optional_at = []\nfirewall_cells = {{ M1 = \"referee\", M3 = \"stats\" }}\n"
        );
        fs::write(repo.join(STACK_LOCK_PATH), &lock_v1).expect("write lock");
        git_synthetic(&repo, &["add", "."]);
        git_synthetic(&repo, &["commit", "-q", "-m", "repo init"]);
        let repo_rev = git_synthetic(&repo, &["rev-parse", "HEAD"]);

        let xtask = resolve_xtask_binary(None, &repo_root()).expect("resolve xtask binary");
        let wr = Command::new(&xtask)
            .args([
                "check-stack",
                "--root",
                &repo.to_string_lossy(),
                "--write-receipt",
                "--json",
            ])
            .output()
            .expect("xtask write-receipt");
        assert!(
            wr.status.success(),
            "xtask --write-receipt failed: {}",
            String::from_utf8_lossy(&wr.stderr)
        );
        let sr_hash = fs::read_to_string(repo.join("receipts/HEAD"))
            .expect("read HEAD")
            .trim()
            .to_owned();

        let delegate = XtaskNeverInheritedDelegate {
            xtask_bin: Some(xtask),
        };
        let stats_use = FirewallUse::Group {
            fd: "FD-FSIM".to_owned(),
            group: "stats".to_owned(),
        };
        let mut uses = ReachableUses::default();
        uses.uses.entry(stats_use).or_default().insert(UseEdge {
            pulling_crate: "frob-fsim".to_owned(),
            manifest_path: "crates/frob-fsim/Cargo.toml".to_owned(),
            test_only: false,
        });

        let lock_view_1 = StackLockView::load(&repo.join(STACK_LOCK_PATH)).expect("lock view 1");
        let milestones = committed_milestones();
        let gates = committed_gates();
        let history = GitRepoHistory::new(&repo);
        let opts = FirewallEvalOptions {
            skip_missing_foundation_step: true,
            ..FirewallEvalOptions::default()
        };

        // Case A: no admission record -> delegated `unadmitted-use` from N33a-07.
        let rep_unadmitted = evaluate_firewall_exit(
            &repo,
            MilestoneId::M3,
            &lock_view_1,
            &milestones,
            &gates,
            &uses,
            &delegate,
            &history,
            &opts,
        )
        .expect("eval unadmitted");
        assert!(
            rep_unadmitted
                .findings
                .iter()
                .any(|f| f.kind == "unadmitted-use" && f.subject == "FD-FSIM:stats"),
            "expected delegated unadmitted-use from N33a-07: {:?}",
            rep_unadmitted.findings
        );

        // Store a valid passing INT-FSIM-14 admission record covering `stats` at `sib_rev_1`.
        let out_body = b"INT-FSIM-14 stats ok\n";
        let out_hash = hash_blob(out_body).to_hex();
        fs::write(
            repo.join(format!("receipts/outputs/{out_hash}.txt")),
            out_body,
        )
        .expect("write output blob");
        let rec = AdmissionRecord {
            schema: ADMISSION_SCHEMA.to_owned(),
            gate: "INT-FSIM-14".to_owned(),
            foundation: "FD-FSIM".to_owned(),
            covers: AdmissionCovers {
                crates: Vec::new(),
                groups: vec!["stats".to_owned()],
                tool: None,
            },
            repo_rev,
            workspace: "core".to_owned(),
            stack_receipt: format!("sr:{sr_hash}"),
            sibling_rev: Some(sib_rev_1.clone()),
            toolchain: "nightly-2026-08-31".to_owned(),
            harness_receipt: None,
            command: vec!["cargo".to_owned(), "test".to_owned()],
            exit: 0,
            output_hash: out_hash,
            output_excerpt: "INT-FSIM-14 stats ok\n".to_owned(),
            measured: vec![MeasuredEntry {
                name: "stats_ok".to_owned(),
                value: Some(MeasureNum::Int(1)),
                unit: "count".to_owned(),
                threshold: MeasureNum::Int(1),
                relation: MeasureRelation::Ge,
            }],
            controls: vec![ControlResult {
                id: "NC-SYNTH-14".to_owned(),
                caught: true,
            }],
            facts_reread: Vec::new(),
            status: AdmissionStatus::Pass,
            host: HostInfo {
                class: "trj".to_owned(),
                fingerprint: None,
            },
            recorded: RecordedBy {
                date: "2026-11-24T00:00:00Z".to_owned(),
                session: "session:reviewer".to_owned(),
                implemented_by: "session:author".to_owned(),
            },
        };
        let canon = to_canonical(&rec).expect("canonical admission record");
        let rec_hash = hash_blob(canon.as_bytes()).to_hex();
        fs::write(
            repo.join(format!("receipts/admissions/INT-FSIM-14/{rec_hash}.json")),
            canon.as_bytes(),
        )
        .expect("write admission record");

        // Case B: at the pinned commit `sib_rev_1`, N33a-07 reports zero findings for `stats`.
        let rep_admitted = evaluate_firewall_exit(
            &repo,
            MilestoneId::M3,
            &lock_view_1,
            &milestones,
            &gates,
            &uses,
            &delegate,
            &history,
            &opts,
        )
        .expect("eval admitted");
        assert!(
            rep_admitted.blocking_findings().is_empty(),
            "covered use at current pin must pass cleanly via N33a-07: {:?}",
            rep_admitted.findings
        );

        // Case C: move FD-FSIM pin in franken-stack.lock -> delegated `admission-stale` from N33a-07.
        let sib_rev_2 = "e".repeat(40);
        fs::write(
            repo.join(STACK_LOCK_PATH),
            lock_v1.replace(&sib_rev_1, &sib_rev_2),
        )
        .expect("move pin");
        let lock_view_2 = StackLockView::load(&repo.join(STACK_LOCK_PATH)).expect("lock view 2");
        let rep_stale = evaluate_firewall_exit(
            &repo,
            MilestoneId::M3,
            &lock_view_2,
            &milestones,
            &gates,
            &uses,
            &delegate,
            &history,
            &opts,
        )
        .expect("eval stale");
        assert!(
            rep_stale
                .findings
                .iter()
                .any(|f| f.kind == "admission-stale" && f.subject == "FD-FSIM:stats"),
            "expected delegated admission-stale from N33a-07: {:?}",
            rep_stale.findings
        );
    }

    #[test]
    fn first_use_is_earliest_reach() {
        let lock = committed_lock();

        // At M2, ONLY a dev-dependency (test target) of `frob-conformance` reaches `frob-fsim`
        // with feature group `spectral`. At M3, a normal dependency of `frob-analyze` reaches it.
        let m2_meta = r#"{
            "packages": [
                { "id": "ws:frob-conformance", "name": "frob-conformance", "manifest_path": "crates/frob-conformance/Cargo.toml" },
                { "id": "ws:frob-fsim", "name": "frob-fsim", "manifest_path": "crates/frob-fsim/Cargo.toml" }
            ],
            "workspace_members": ["ws:frob-conformance", "ws:frob-fsim"],
            "resolve": {
                "nodes": [
                    {
                        "id": "ws:frob-conformance",
                        "deps": [
                            { "pkg": "ws:frob-fsim", "dep_kinds": [ { "kind": "dev" } ] }
                        ],
                        "features": []
                    },
                    {
                        "id": "ws:frob-fsim",
                        "deps": [],
                        "features": ["spectral"]
                    }
                ]
            }
        }"#;
        let m3_meta = r#"{
            "packages": [
                { "id": "ws:frob-analyze", "name": "frob-analyze", "manifest_path": "crates/frob-analyze/Cargo.toml" },
                { "id": "ws:frob-fsim", "name": "frob-fsim", "manifest_path": "crates/frob-fsim/Cargo.toml" }
            ],
            "workspace_members": ["ws:frob-analyze", "ws:frob-fsim"],
            "resolve": {
                "nodes": [
                    {
                        "id": "ws:frob-analyze",
                        "deps": [
                            { "pkg": "ws:frob-fsim", "dep_kinds": [ { "kind": null } ] }
                        ],
                        "features": []
                    },
                    {
                        "id": "ws:frob-fsim",
                        "deps": [],
                        "features": ["spectral"]
                    }
                ]
            }
        }"#;

        let g2 = CargoMetadataGraph::parse_json_bytes(m2_meta.as_bytes()).expect("m2 meta");
        let g3 = CargoMetadataGraph::parse_json_bytes(m3_meta.as_bytes()).expect("m3 meta");

        // Restrict M2 targets to `frob-conformance` (reaches `frob-fsim` via dev/test edge ONLY).
        let u2 = extract_reachable_uses(&g2, Some(&["frob-conformance".to_owned()]), &lock);
        let u3 = extract_reachable_uses(&g3, Some(&["frob-analyze".to_owned()]), &lock);

        let spectral = FirewallUse::Group {
            fd: "FD-FSIM".to_owned(),
            group: "spectral".to_owned(),
        };
        let edges_m2 = u2
            .uses
            .get(&spectral)
            .expect("spectral reached at M2 via dev dep");
        assert!(
            edges_m2
                .iter()
                .any(|e| e.pulling_crate == "frob-conformance" && e.test_only),
            "expected dev/test edge at M2: {edges_m2:?}"
        );

        let mut by_ms = BTreeMap::new();
        by_ms.insert(MilestoneId::M2, u2);
        by_ms.insert(MilestoneId::M3, u3);
        let first = first_use_by_milestone(&by_ms);
        assert_eq!(
            first.get(&spectral),
            Some(&MilestoneId::M2),
            "group reached at M2 by a test target only must still have first(u) == M2"
        );
    }

    type GateOverride<'a> = (&'a str, &'a str, &'a str, Option<&'a str>, Option<&'a str>);

    fn synthetic_gates_with_overrides(overrides: &[GateOverride<'_>]) -> GateStatusSnapshot {
        let mut out =
            String::from("schema = \"frob.gates/1\"\nretired_ids = [\"INT-FSIM-12\"]\n\n");
        let all_ids = [
            "INT-TOOLCHAIN-01",
            "INT-FSIM-01",
            "INT-FSIM-02",
            "INT-FSIM-03",
            "INT-FSIM-04",
            "INT-FSIM-05",
            "INT-FSIM-06",
            "INT-FSIM-07",
            "INT-FSIM-08",
            "INT-FSIM-09",
            "INT-FSIM-10",
            "INT-FSIM-11",
            "INT-FSIM-13",
            "INT-FSIM-14",
            "INT-FSIM-15",
            "INT-FSIM-16",
            "INT-FSIM-17",
            "INT-FSIM-18",
            "INT-ASUP-01",
            "INT-ASUP-02",
            "INT-FSQL-01",
            "INT-FSQL-02",
            "INT-FT-01",
            "INT-FT-02",
            "INT-CUDA-01",
            "INT-FNP-01",
            "INT-FNP-02",
            "INT-FSYM-01",
            "INT-FSYM-02",
            "INT-FLN-01",
            "INT-FLN-02",
            "INT-FMCP-01",
            "INT-FTUI-01",
            "INT-F3D-01",
            "INT-FDGR-01",
            "INT-FJAX-01",
            "INT-FTX-01",
        ];
        for id in all_ids {
            let (ms, st, kg, fb) = overrides
                .iter()
                .find(|&&(oid, ..)| oid == id)
                .map_or(("M0", "pass", None, None), |&(_, m, s, k, f)| (m, s, k, f));
            let _ = writeln!(out, "[[gate]]\nid = \"{id}\"\nmilestone = \"{ms}\"");
            let _ = writeln!(
                out,
                "[[gate.part]]\nmilestone = \"{ms}\"\nstatus = \"{st}\""
            );
            if let Some(k) = kg {
                let _ = writeln!(out, "kill_gate = \"{k}\"");
            }
            if let Some(f) = fb {
                let _ = writeln!(out, "fallback = \"{f}\"");
            }
            out.push('\n');
        }
        GateStatusSnapshot::parse_bytes(out.as_bytes()).expect("parse synthetic gates")
    }

    #[test]
    fn missing_route_required() {
        let lock = committed_lock();
        let milestones = committed_milestones();
        let delegate = MockDelegate {
            response: DelegatedNeverInherited::default(),
        };
        let history = MemoryHistory::new(vec![]);
        let empty_uses = ReachableUses::default();

        // Subcase 1: `fail`, `not run`, and `blocked` for INT-CUDA-01 & INT-FT-01 at M2 without
        // a variant record all block with `missing-foundation-without-route`, and all pass once
        // the `m2-no-gpu` variant record is on record.
        for bad_status in ["fail", "not run", "blocked"] {
            let gates = synthetic_gates_with_overrides(&[
                ("INT-CUDA-01", "M0", bad_status, None, None),
                ("INT-FT-01", "M0", bad_status, None, None),
            ]);
            let root_no_route = fresh_dir(&format!("m2_no_route_{}", bad_status.replace(' ', "_")));
            let rep_blocked = evaluate_firewall_exit(
                &root_no_route,
                MilestoneId::M2,
                &lock,
                &milestones,
                &gates,
                &empty_uses,
                &delegate,
                &history,
                &FirewallEvalOptions::default(),
            )
            .expect("eval blocked");
            assert!(
                rep_blocked
                    .findings
                    .iter()
                    .any(|f| f.kind == KIND_MISSING_ROUTE && f.subject == "FD-CUDA"),
                "status `{bad_status}` must block FD-CUDA: {:?}",
                rep_blocked.findings
            );
            assert!(
                rep_blocked
                    .findings
                    .iter()
                    .any(|f| f.kind == KIND_MISSING_ROUTE && f.subject == "FD-FT"),
                "status `{bad_status}` must block FD-FT: {:?}",
                rep_blocked.findings
            );

            // Add the M2 no-GPU variant record -> block clears.
            write_m2_no_gpu_variant_file(&root_no_route);
            let rep_clear = evaluate_firewall_exit(
                &root_no_route,
                MilestoneId::M2,
                &lock,
                &milestones,
                &gates,
                &empty_uses,
                &delegate,
                &history,
                &FirewallEvalOptions::default(),
            )
            .expect("eval clear with variant");
            assert!(
                rep_clear.blocking_findings().is_empty(),
                "status `{bad_status}` with no-GPU variant must pass: {:?}",
                rep_clear.findings
            );
            assert!(
                rep_clear
                    .routes_taken
                    .iter()
                    .any(|r| r.contains("m2-no-gpu")),
                "routes_taken should list m2-no-gpu: {:?}",
                rep_clear.routes_taken
            );
        }

        // Subcase 2: `killed: fallback adopted` with its kill ADR passes WITHOUT any variant record.
        let root_killed = fresh_dir("m2_killed_adr");
        fs::create_dir_all(root_killed.join("docs/adr")).expect("mkdir adr");
        fs::write(
            root_killed.join("docs/adr/ADR-KILL-METAL-M2.md"),
            "# ADR-KILL-METAL-M2\n",
        )
        .expect("write kill adr");
        let gates_killed = synthetic_gates_with_overrides(&[(
            "INT-FT-01",
            "M0",
            "killed: fallback adopted",
            Some("KILL-METAL"),
            Some("CPU trainer on batch-cpu; CUDA trains"),
        )]);
        let rep_killed = evaluate_firewall_exit(
            &root_killed,
            MilestoneId::M2,
            &lock,
            &milestones,
            &gates_killed,
            &empty_uses,
            &delegate,
            &history,
            &FirewallEvalOptions::default(),
        )
        .expect("eval killed");
        assert!(
            rep_killed.blocking_findings().is_empty(),
            "killed: fallback adopted with kill ADR must pass without a variant record: {:?}",
            rep_killed.findings
        );
        assert!(
            rep_killed
                .required_fallback_adopted
                .iter()
                .any(|r| r.id == "FD-FT"),
            "FD-FT should be classed fallback-adopted"
        );
    }

    #[test]
    fn optional_never_blocks() {
        let lock = committed_lock();
        let milestones = committed_milestones();
        let gates = synthetic_gates_with_overrides(&[("INT-FNP-01", "M0", "fail", None, None)]);
        let root = fresh_dir("opt_never_blocks");
        let delegate = MockDelegate {
            response: DelegatedNeverInherited::default(),
        };
        let history = MemoryHistory::new(vec![]);

        let rep = evaluate_firewall_exit(
            &root,
            MilestoneId::M1,
            &lock,
            &milestones,
            &gates,
            &ReachableUses::default(),
            &delegate,
            &history,
            &FirewallEvalOptions::default(),
        )
        .expect("eval M1 optional fail");
        assert!(
            rep.blocking_findings().is_empty(),
            "optional FD-FNP failure at M1 must never block: {:?}",
            rep.findings
        );
        assert!(
            rep.optional.iter().any(|o| {
                o.id == "FD-FNP"
                    && o.class == OptionalClass::NotAdmitted
                    && o.raw_gate_status == "fail"
            }),
            "FD-FNP must be reported as optional not-admitted (fail): {:?}",
            rep.optional
        );
    }

    #[test]
    fn sibling_gates_listed_not_blocking() {
        let lock = committed_lock();
        let milestones = committed_milestones();
        let gates = synthetic_gates_with_overrides(&[("INT-FTUI-01", "M3", "fail", None, None)]);
        let root = fresh_dir("sibling_gates_m3");
        let delegate = MockDelegate {
            response: DelegatedNeverInherited::default(),
        };
        let history = MemoryHistory::new(vec![]);

        let rep = evaluate_firewall_exit(
            &root,
            MilestoneId::M3,
            &lock,
            &milestones,
            &gates,
            &ReachableUses::default(),
            &delegate,
            &history,
            &FirewallEvalOptions::default(),
        )
        .expect("eval M3 ftui fail");

        assert!(
            rep.blocking_findings().is_empty(),
            "failed optional INT-FTUI-01 at M3 must not block the exit itself: {:?}",
            rep.findings
        );
        assert!(
            rep.optional_routes_noted
                .iter()
                .any(|n| n.fd == "FD-FTUI" && n.gate == "INT-FTUI-01" && n.route == "KILL-TUI"),
            "failed INT-FTUI-01 at M3 must note route KILL-TUI: {:?}",
            rep.optional_routes_noted
        );
    }

    #[test]
    fn freeze_window() {
        let milestones = committed_milestones();
        let gates = synthetic_gates_with_overrides(&[]);
        let root = fresh_dir("freeze_m7");
        let delegate = MockDelegate {
            response: DelegatedNeverInherited::default(),
        };

        let c_open = "1111111111111111111111111111111111111111";
        let c_mid = "2222222222222222222222222222222222222222";
        let c_close = "3333333333333333333333333333333333333333";
        let frozen_receipt = "f".repeat(64);
        let pin_a = "a".repeat(40);
        let pin_b = "b".repeat(40);

        let lock_text = |fsim_pin: &str, closed: &str| -> String {
            format!(
                "toolchain = \"nightly-2026-08-31\"\n\n\
                 [freeze]\n\
                 campaign = \"tenfold-m7\"\n\
                 receipt = \"{frozen_receipt}\"\n\
                 opened = \"{c_open}\"\n\
                 closed = \"{closed}\"\n\
                 reason = \"M7 ten-fold tournament freeze\"\n\n\
                 [[foundation]]\n\
                 id = \"FD-FSIM\"\n\
                 name = \"frankensim\"\n\
                 git_rev = \"{fsim_pin}\"\n\
                 admission_gate = \"INT-FSIM-01\"\n\
                 fallback = \"KILL-FSIM\"\n\
                 required_at = [\"M1\"]\n\
                 optional_at = []\n\
                 firewall_cells = {{ M7 = \"frozen pin\" }}\n"
            )
        };

        let runs = vec![
            CampaignRunRecord {
                run_id: "run-01-open".to_owned(),
                commit: c_open.to_owned(),
                stack_receipt: format!("sr:{frozen_receipt}"),
            },
            CampaignRunRecord {
                run_id: "run-02-mid".to_owned(),
                commit: c_mid.to_owned(),
                stack_receipt: format!("sr:{frozen_receipt}"),
            },
            CampaignRunRecord {
                run_id: "run-03-close".to_owned(),
                commit: c_close.to_owned(),
                stack_receipt: format!("sr:{frozen_receipt}"),
            },
        ];

        // Case 1: equal lock pins across window + all runs on frozen receipt -> pass.
        let lock_clean = StackLockView::parse_bytes(lock_text(&pin_a, c_close).as_bytes())
            .expect("parse clean freeze lock");
        let mut hist_clean = MemoryHistory::new(vec![c_open, c_mid, c_close]);
        hist_clean.set_file(c_open, STACK_LOCK_PATH, &lock_text(&pin_a, ""));
        hist_clean.set_file(c_mid, STACK_LOCK_PATH, &lock_text(&pin_a, ""));
        hist_clean.set_file(c_close, STACK_LOCK_PATH, &lock_text(&pin_a, c_close));

        let opts = FirewallEvalOptions {
            campaign_runs: runs,
            ..FirewallEvalOptions::default()
        };
        let rep_pass = evaluate_firewall_exit(
            &root,
            MilestoneId::M7,
            &lock_clean,
            &milestones,
            &gates,
            &ReachableUses::default(),
            &delegate,
            &hist_clean,
            &opts,
        )
        .expect("eval clean M7 freeze");
        assert!(
            rep_pass.blocking_findings().is_empty(),
            "clean M7 freeze window must pass: {:?}",
            rep_pass.findings
        );

        // Case 2: one sibling commit changed between `opened` and `closed` -> fail with all
        // voided run identifiers listed.
        let lock_moved = StackLockView::parse_bytes(lock_text(&pin_b, c_close).as_bytes())
            .expect("parse moved freeze lock");
        let mut hist_moved = MemoryHistory::new(vec![c_open, c_mid, c_close]);
        hist_moved.set_file(c_open, STACK_LOCK_PATH, &lock_text(&pin_a, ""));
        hist_moved.set_file(c_mid, STACK_LOCK_PATH, &lock_text(&pin_b, ""));
        hist_moved.set_file(c_close, STACK_LOCK_PATH, &lock_text(&pin_b, c_close));

        let rep_fail = evaluate_firewall_exit(
            &root,
            MilestoneId::M7,
            &lock_moved,
            &milestones,
            &gates,
            &ReachableUses::default(),
            &delegate,
            &hist_moved,
            &opts,
        )
        .expect("eval moved M7 freeze");
        let freeze_finding = rep_fail
            .findings
            .iter()
            .find(|f| f.kind == KIND_PIN_MOVED_FREEZE)
            .expect("expected pin-moved-during-freeze finding");
        assert!(freeze_finding.blocking);
        assert_eq!(
            freeze_finding.voided_runs,
            vec![
                "run-01-open".to_owned(),
                "run-02-mid".to_owned(),
                "run-03-close".to_owned()
            ]
        );
    }

    #[test]
    fn admission_parts_match_register() {
        let buckets = load_and_validate_admission_parts(&repo_root())
            .expect("live gates.toml admission parts must match [23,4,2,6,0,4,2,0,0]");
        let counts: [usize; 9] = std::array::from_fn(|i| buckets[i].len());
        assert_eq!(counts, [23, 4, 2, 6, 0, 4, 2, 0, 0]);
        assert_eq!(counts.iter().sum::<usize>(), 41);
        assert!(buckets[0].contains(&"INT-TOOLCHAIN-01".to_owned()));
        assert!(buckets[0].contains(&"INT-CUDA-01".to_owned()));
        assert!(buckets[3].contains(&"INT-FSIM-14".to_owned()));
        assert!(buckets[6].contains(&"INT-FTX-01".to_owned()));
    }
}
