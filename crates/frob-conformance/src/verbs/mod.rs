#![deny(unsafe_code)]

//! Verb registry conformance harness: independent registry reader, inverse MCP name map,
//! closed accepted-differences list, closed `LATE_ROWS` table, example identity substitution,
//! surface parity (`frob.verbs.parity/1`), E2E coverage (`frob.verbs.coverage/1`), and
//! canonical help-schema snapshot classification (`NJL-02`, `GATE-TETHER-02`, `INV-TETHER-01`,
//! `INV-TETHER-02`).
//!
//! Independence invariant (`NJL-02` AC10): this module and its children never import
//! `frob_verbs` or share code with `frob-verbs/build.rs` or `frob-verbs/src/registry/derive.rs`.
//! Determinism class D0; prints nothing in library code (rule L-7); zero `unsafe`.

pub mod coverage;
pub mod expect;
pub mod mcp_client;
pub mod parity;
pub mod snapshot;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::Path;

use frob_core::canon::{self, CanonError, Canonical, Value as CanonValue};
use frob_core::id::hash_blob;
use frob_core::json::{Json, Limits, admit};
use frob_core::registry::toml::{self, Table, Value as TomlValue};

use crate::e2e::json::JsonValue;

/// Expected `schema` value of `registries/verbs.toml`.
pub const VERBS_REGISTRY_SCHEMA: &str = "frob.verbs/1";

/// Base tools always listed in a task-cluster-focused MCP listing (registry verbs).
pub const BASE_MCP_TOOLS: &[&str] = &["session_focus", "job_wait", "job_cancel"];

/// The single MCP-only compatibility tool permitted outside the registry (`verb-invoke`).
pub const COMPAT_TOOL_NAME: &str = "verb_invoke";

/// Classification of an entry in the closed accepted-differences table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DiffClass {
    /// The single parity-gate exemption (`unknown-verb`).
    Exemption,
    /// A per-surface difference declared in advance by the registry or surface design.
    DeclaredDifference,
}

impl DiffClass {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Exemption => "exemption",
            Self::DeclaredDifference => "declared-difference",
        }
    }
}

/// One row of the closed accepted-differences list (`NJL-02`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AcceptedDifference {
    pub name: &'static str,
    pub class: DiffClass,
    pub what_differs: &'static str,
    pub reason: &'static str,
}

/// The closed parity-gate exemption list: **exactly one entry** (`unknown-verb`).
pub const EXEMPTIONS: &[AcceptedDifference] = &[AcceptedDifference {
    name: "unknown-verb",
    class: DiffClass::Exemption,
    what_differs: "CLI returns an envelope with FROB-REF-801 (exit 3); MCP returns JSON-RPC error -32602 (\"Unknown tool\") before any generated handler runs",
    reason: "The MCP transport rejects unknown tool names before a handler exists, so no envelope can be produced",
}];

/// The closed declared-differences list: **exactly three entries** (`INV-TETHER-01`).
pub const DECLARED_DIFFERENCES: &[AcceptedDifference] = &[
    AcceptedDifference {
        name: "wait-default",
        class: DiffClass::DeclaredDifference,
        what_differs: "A run verb waits to completion on CLI and 5,000 ms by default on MCP",
        reason: "Declared per surface in the verb row's `wait` field",
    },
    AcceptedDifference {
        name: "verb-invoke",
        class: DiffClass::DeclaredDifference,
        what_differs: "MCP-only compatibility tool `verb_invoke {verb, arguments}`",
        reason: "Supports MCP clients that never re-list tools; never registered as a verb",
    },
    AcceptedDifference {
        name: "session-focus-mcp",
        class: DiffClass::DeclaredDifference,
        what_differs: "The MCP handler of `session.focus` also edits the session's visible tool set",
        reason: "The one hand-written per-verb code path allowed by ADR-TETHER-01",
    },
];

/// Validate a difference tag against the closed accepted-differences list.
pub fn classify_accepted_diff(name: &str) -> Result<DiffClass, String> {
    if EXEMPTIONS.iter().any(|e| e.name == name) {
        return Ok(DiffClass::Exemption);
    }
    if DECLARED_DIFFERENCES.iter().any(|d| d.name == name) {
        return Ok(DiffClass::DeclaredDifference);
    }
    Err(format!(
        "unknown accepted-difference name `{name}` (only exemption `unknown-verb` and declared differences `wait-default`, `verb-invoke`, `session-focus-mcp` are allowed)"
    ))
}

/// One row of the closed `LATE_ROWS` table (`NJL-02`, `BD-137`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LateRow {
    pub verb: &'static str,
    pub first_milestone: &'static str,
    pub lands: &'static str,
    pub bead: &'static str,
    pub reason: &'static str,
}

/// Closed list of declared late verb rows whose handlers land after `first_milestone` (13 rows).
pub const LATE_ROWS: &[LateRow] = &[
    LateRow {
        verb: "session.open",
        first_milestone: "M0",
        lands: "M1",
        bead: "BD-138",
        reason: "Session verbs register at M0; handlers land in BD-138 at M1",
    },
    LateRow {
        verb: "session.show",
        first_milestone: "M0",
        lands: "M1",
        bead: "BD-138",
        reason: "Session verbs register at M0; handlers land in BD-138 at M1",
    },
    LateRow {
        verb: "session.focus",
        first_milestone: "M0",
        lands: "M1",
        bead: "BD-138",
        reason: "Session verbs register at M0; handlers land in BD-138 at M1",
    },
    LateRow {
        verb: "session.close",
        first_milestone: "M0",
        lands: "M1",
        bead: "BD-138",
        reason: "Session verbs register at M0; handlers land in BD-138 at M1",
    },
    LateRow {
        verb: "ground.ingest",
        first_milestone: "M1",
        lands: "M5",
        bead: "BD-387",
        reason: "Ground ingestion handler lands in BD-387 at M5",
    },
    LateRow {
        verb: "study.cancel",
        first_milestone: "M2",
        lands: "M3",
        bead: "N32a-13",
        reason: "Study cancellation handler lands in N32a-13 at M3",
    },
    LateRow {
        verb: "scene.retrofit",
        first_milestone: "M3",
        lands: "M4",
        bead: "BD-369/N19b-40",
        reason: "Scene retrofit handler lands in BD-369 and N19b-40 at M4",
    },
    LateRow {
        verb: "shield.budget",
        first_milestone: "M3",
        lands: "M4",
        bead: "BD-337",
        reason: "Shield budget handler lands in BD-337 at M4",
    },
    LateRow {
        verb: "shield.check",
        first_milestone: "M3",
        lands: "M4",
        bead: "BD-338",
        reason: "Shield check handler lands in BD-338 at M4",
    },
    LateRow {
        verb: "analyze.structure",
        first_milestone: "M4",
        lands: "M5",
        bead: "BD-401",
        reason: "Structural analysis handler lands in BD-401 at M5",
    },
    LateRow {
        verb: "foundry.size",
        first_milestone: "M4",
        lands: "M5",
        bead: "BD-401",
        reason: "Foundry sizing handler lands in BD-401 at M5",
    },
    LateRow {
        verb: "foundry.loads",
        first_milestone: "M4",
        lands: "M5",
        bead: "BD-400",
        reason: "Foundry load extraction handler lands in BD-400 at M5",
    },
    LateRow {
        verb: "ground.excite",
        first_milestone: "M4",
        lands: "M5",
        bead: "BD-390",
        reason: "Ground excitation handler lands in BD-390 at M5",
    },
];

/// Operational kind of a registry verb or action (independent copy from `frob-verbs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum VerbKind {
    Read,
    Run,
    Mutate,
    Admin,
}

impl VerbKind {
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "read" => Some(Self::Read),
            "run" => Some(Self::Run),
            "mutate" => Some(Self::Mutate),
            "admin" => Some(Self::Admin),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Run => "run",
            Self::Mutate => "mutate",
            Self::Admin => "admin",
        }
    }
}

impl fmt::Display for VerbKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Mechanism maturity tier (`S`, `F`, `M`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum VerbTier {
    S,
    F,
    M,
}

impl VerbTier {
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "S" => Some(Self::S),
            "F" => Some(Self::F),
            "M" => Some(Self::M),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::S => "S",
            Self::F => "F",
            Self::M => "M",
        }
    }
}

/// Per-surface wait default block declared on `run` rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitSpec {
    pub cli: String,
    pub mcp_ms: i64,
    pub mcp_max_ms: i64,
}

/// Multi-action sub-operation declared in `actions = [...]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionSpec {
    pub name: String,
    pub kind: VerbKind,
    pub capabilities: Vec<String>,
    pub paginated: bool,
    pub destructive: bool,
}

/// Path-parameter classification declared in `params = { ... }`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParamSpec {
    ArtifactInput(String),
    ArtifactRef(String),
    ArtifactIdentity(String),
    ForeignFile,
}

impl ParamSpec {
    pub fn parse(raw: &str) -> Result<Self, String> {
        if raw == "foreign-file" {
            return Ok(Self::ForeignFile);
        }
        if let Some(rest) = raw
            .strip_prefix("artifact-input<")
            .and_then(|s| s.strip_suffix('>'))
            && !rest.is_empty()
        {
            return Ok(Self::ArtifactInput(rest.to_owned()));
        }
        if let Some(rest) = raw
            .strip_prefix("artifact-ref<")
            .and_then(|s| s.strip_suffix('>'))
            && !rest.is_empty()
        {
            return Ok(Self::ArtifactRef(rest.to_owned()));
        }
        if let Some(rest) = raw
            .strip_prefix("artifact-identity<")
            .and_then(|s| s.strip_suffix('>'))
            && !rest.is_empty()
        {
            return Ok(Self::ArtifactIdentity(rest.to_owned()));
        }
        Err(format!("invalid param kind `{raw}`"))
    }
}

/// Optional `[[admission_check]]` table row (NJL-01 variation arm 16).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdmissionCheckSpec {
    pub name: String,
    pub verbs: Vec<String>,
    pub refusals: Vec<u16>,
}

/// Parsed `[[verb]]` entry from `registries/verbs.toml` (independent reader).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerbRow {
    pub name: String,
    pub cluster: String,
    pub kind: VerbKind,
    pub tier: VerbTier,
    pub capabilities: Vec<String>,
    pub input_schema: String,
    pub output_schema: String,
    pub refusals: Vec<u16>,
    pub idempotent: bool,
    pub cost_model: String,
    pub first_milestone: String,
    pub task_clusters: Vec<String>,
    pub examples: Vec<String>,
    pub purpose: String,
    pub use_when: String,
    pub owner: String,
    pub public: bool,
    pub paginated: bool,
    pub estimable: bool,
    pub destructive: bool,
    pub key_optional: bool,
    pub exports: bool,
    pub released: bool,
    pub schema_version: u32,
    pub wait: Option<WaitSpec>,
    pub actions: Vec<ActionSpec>,
    pub params: BTreeMap<String, ParamSpec>,
    // Forward-compatible optional variation fields (arms 6, 10-15); active only when present.
    pub needs_groups: Vec<String>,
    pub loop_override: bool,
    pub from_proposal: bool,
    pub machine: bool,
    pub machine_refusals: Vec<u16>,
    pub engines: Vec<String>,
    pub engine_refusals: Vec<u16>,
    pub memo: bool,
    pub reports: bool,
    pub artifact_reader: bool,
}

impl VerbRow {
    /// MCP tool name (`"."` and `"-"` mapped to `"_"`).
    #[must_use]
    pub fn mcp_tool_name(&self) -> String {
        verb_to_mcp_tool(&self.name)
    }

    /// CLI command words (split on `"."`).
    #[must_use]
    pub fn cli_path(&self) -> Vec<String> {
        verb_to_cli_path(&self.name)
    }

    /// Effective destructive flag (default is true for `admin` unless explicitly set false).
    #[must_use]
    pub const fn effective_destructive(&self) -> bool {
        self.kind as u8 == VerbKind::Admin as u8 && self.destructive
    }
}

/// Complete parsed `registries/verbs.toml` document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryDoc {
    pub schema: String,
    pub rows: Vec<VerbRow>,
    /// Names in the registry's task tables, including tasks with no members yet.
    pub declared_tasks: BTreeSet<String>,
    pub retired_names: BTreeSet<String>,
    pub admission_checks: Vec<AdmissionCheckSpec>,
    pub digest_hex: String,
}

impl RegistryDoc {
    /// Filter rows to a single cluster if specified (or all rows if `None`).
    #[must_use]
    pub fn rows_for_cluster(&self, cluster: Option<&str>) -> Vec<&VerbRow> {
        self.rows
            .iter()
            .filter(|r| cluster.is_none_or(|c| r.cluster == c))
            .collect()
    }

    /// Build the inverse MCP tool-name map (`tool_name -> verb_name`) over the selected rows.
    #[must_use]
    pub fn inverse_name_map(&self, cluster: Option<&str>) -> BTreeMap<String, String> {
        build_inverse_name_map_refs(&self.rows_for_cluster(cluster))
    }

    /// Lookup a verb row by exact name.
    #[must_use]
    pub fn find(&self, name: &str) -> Option<&VerbRow> {
        self.rows.iter().find(|r| r.name == name)
    }

    /// Admission check rows that guard `verb`.
    #[must_use]
    pub fn admission_checks_for(&self, verb: &str) -> Vec<&AdmissionCheckSpec> {
        self.admission_checks
            .iter()
            .filter(|c| c.verbs.iter().any(|v| v == verb))
            .collect()
    }
}

/// Map a registry verb name (`telemetry.inspect-pixel`) to its MCP tool name (`telemetry_inspect_pixel`).
#[must_use]
pub fn verb_to_mcp_tool(verb: &str) -> String {
    verb.chars()
        .map(|c| if c == '.' || c == '-' { '_' } else { c })
        .collect()
}

/// Map a registry verb name (`wm.audit-physics`) to CLI command path tokens (`["wm", "audit-physics"]`).
#[must_use]
pub fn verb_to_cli_path(verb: &str) -> Vec<String> {
    verb.split('.').map(str::to_owned).collect()
}

/// Build the inverse MCP name map (`mcp_tool -> verb_name`) strictly from registered rows.
#[must_use]
pub fn build_inverse_name_map(rows: &[VerbRow]) -> BTreeMap<String, String> {
    rows.iter()
        .map(|r| (verb_to_mcp_tool(&r.name), r.name.clone()))
        .collect()
}

/// Build the inverse MCP name map from borrowed rows.
#[must_use]
pub fn build_inverse_name_map_refs(rows: &[&VerbRow]) -> BTreeMap<String, String> {
    rows.iter()
        .map(|r| (verb_to_mcp_tool(&r.name), r.name.clone()))
        .collect()
}

/// Resolve an MCP tool name back to a registered verb name strictly through the inverse map.
#[must_use]
pub fn resolve_mcp_tool<'a>(inverse: &'a BTreeMap<String, String>, tool: &str) -> Option<&'a str> {
    inverse.get(tool).map(String::as_str)
}

/// Parse a milestone string `"M<n>"` into its numeric index `n`.
pub fn parse_milestone_num(m: &str) -> Result<u32, String> {
    let rest = m
        .strip_prefix('M')
        .ok_or_else(|| format!("invalid milestone `{m}` (expected `M<n>`)"))?;
    if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("invalid milestone `{m}` (expected `M<n>`)"));
    }
    rest.parse::<u32>()
        .map_err(|_| format!("milestone `{m}` out of range"))
}

/// Self-check a `LATE_ROWS` table against the parsed registry, current build milestone,
/// and the set of verbs reported implemented by the build.
///
/// Fails if any entry:
/// 1. Has `lands <= first_milestone` (or `lands <= row.first_milestone` when registered).
/// 2. Names a verb that is due at or before `build_milestone` (or reported implemented)
///    yet absent from `rows`.
/// 3. Is stale: `build_milestone >= lands` and the verb is listed implemented.
pub fn validate_late_rows(
    late_rows: &[LateRow],
    rows: &[VerbRow],
    build_milestone: &str,
    implemented: &BTreeSet<String>,
) -> Result<(), Vec<String>> {
    let build_m = parse_milestone_num(build_milestone).map_err(|e| vec![e])?;
    let by_name: BTreeMap<&str, &VerbRow> = rows.iter().map(|r| (r.name.as_str(), r)).collect();
    let mut errors = Vec::new();
    let mut seen = BTreeSet::new();

    for entry in late_rows {
        if !seen.insert(entry.verb) {
            errors.push(format!("LATE_ROWS duplicate entry for `{}`", entry.verb));
            continue;
        }
        let Ok(entry_first) = parse_milestone_num(entry.first_milestone) else {
            errors.push(format!(
                "LATE_ROWS `{}` has invalid first_milestone `{}`",
                entry.verb, entry.first_milestone
            ));
            continue;
        };
        let Ok(entry_lands) = parse_milestone_num(entry.lands) else {
            errors.push(format!(
                "LATE_ROWS `{}` has invalid lands milestone `{}`",
                entry.verb, entry.lands
            ));
            continue;
        };
        if entry_lands <= entry_first {
            errors.push(format!(
                "LATE_ROWS `{}` lands ({}) must be strictly later than first_milestone ({})",
                entry.verb, entry.lands, entry.first_milestone
            ));
        }

        if let Some(row) = by_name.get(entry.verb) {
            if let Ok(row_first) = parse_milestone_num(&row.first_milestone)
                && entry_lands <= row_first
            {
                errors.push(format!(
                    "LATE_ROWS `{}` lands ({}) is not later than registry first_milestone ({})",
                    entry.verb, entry.lands, row.first_milestone
                ));
            }
            if build_m >= entry_lands && implemented.contains(entry.verb) {
                errors.push(format!(
                    "LATE_ROWS `{}` is stale at {build_milestone}: listed implemented and lands={}",
                    entry.verb, entry.lands
                ));
            }
        } else if entry_first <= build_m || implemented.contains(entry.verb) {
            errors.push(format!(
                "LATE_ROWS `{}` is not registered in the verb registry (first_milestone={}, build={build_milestone})",
                entry.verb, entry.first_milestone
            ));
        }
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

/// Load and strictly parse `registries/verbs.toml` from disk.
pub fn load_registry(path: &Path) -> Result<RegistryDoc, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    parse_registry(&text)
}

/// Parse `registries/verbs.toml` strictly via `frob_core::registry::toml` (zero shared code
/// with `frob-verbs/build.rs`).
pub fn parse_registry(text: &str) -> Result<RegistryDoc, String> {
    let doc = toml::parse(text.as_bytes()).map_err(|e| format!("TOML parse error: {e}"))?;
    let schema = req_str(&doc, "schema", "root")?;
    if schema != VERBS_REGISTRY_SCHEMA {
        return Err(format!(
            "unexpected registry schema `{schema}`; expected `{VERBS_REGISTRY_SCHEMA}`"
        ));
    }

    let allowed_root = [
        "schema",
        "verb",
        "retired_name",
        "task_cluster",
        "counts",
        "addition",
        "admission_check",
        "loop_verb",
    ];
    for k in doc.keys() {
        if !allowed_root.contains(&k.as_str()) {
            return Err(format!("unknown top-level key `{k}` in verbs registry"));
        }
    }

    let mut declared_tasks = BTreeSet::new();
    if let Some(arr) = opt_array(&doc, "task_cluster", "root")? {
        for (i, item) in arr.iter().enumerate() {
            let ctx = format!("task_cluster[{i}]");
            let tbl = item
                .value
                .as_table()
                .ok_or_else(|| format!("{ctx} must be a table"))?;
            declared_tasks.insert(req_str(tbl, "name", &ctx)?);
        }
    }

    let mut retired_names = BTreeSet::new();
    if let Some(arr) = opt_array(&doc, "retired_name", "root")? {
        for (i, item) in arr.iter().enumerate() {
            let tbl = item
                .value
                .as_table()
                .ok_or_else(|| format!("retired_name[{i}] must be a table"))?;
            let name = req_str(tbl, "name", &format!("retired_name[{i}]"))?;
            retired_names.insert(name);
        }
    }

    let mut loop_verbs = BTreeSet::new();
    if let Some(arr) = opt_array(&doc, "loop_verb", "root")? {
        for (i, item) in arr.iter().enumerate() {
            let tbl = item
                .value
                .as_table()
                .ok_or_else(|| format!("loop_verb[{i}] must be a table"))?;
            let name = req_str(tbl, "verb", &format!("loop_verb[{i}]"))?;
            loop_verbs.insert(name);
        }
    }

    let mut admission_checks = Vec::new();
    if let Some(arr) = opt_array(&doc, "admission_check", "root")? {
        for (i, item) in arr.iter().enumerate() {
            let ctx = format!("admission_check[{i}]");
            let tbl = item
                .value
                .as_table()
                .ok_or_else(|| format!("{ctx} must be a table"))?;
            let name = req_str(tbl, "name", &ctx)?;
            let verbs = req_str_list(tbl, "verbs", &ctx)?;
            let raw_refs = opt_str_list(tbl, "refusals", &ctx)?.unwrap_or_default();
            let refusals = parse_refusal_codes(&raw_refs, &ctx)?;
            admission_checks.push(AdmissionCheckSpec {
                name,
                verbs,
                refusals,
            });
        }
    }

    let mut rows = Vec::new();
    let mut seen_names = BTreeSet::new();
    if let Some(arr) = opt_array(&doc, "verb", "root")? {
        for (i, item) in arr.iter().enumerate() {
            let ctx = format!("verb[{i}]");
            let tbl = item
                .value
                .as_table()
                .ok_or_else(|| format!("{ctx} must be a table"))?;
            let mut row = parse_verb_row(tbl, &ctx)?;
            if loop_verbs.contains(&row.name) {
                row.loop_override = true;
            }
            if !seen_names.insert(row.name.clone()) {
                return Err(format!("duplicate verb `{}` in registry", row.name));
            }
            rows.push(row);
        }
    }
    rows.sort_by(|a, b| a.name.as_bytes().cmp(b.name.as_bytes()));

    let digest_hex = hash_blob(text.as_bytes()).to_hex();
    Ok(RegistryDoc {
        schema,
        rows,
        declared_tasks,
        retired_names,
        admission_checks,
        digest_hex,
    })
}

fn parse_verb_row(tbl: &Table, ctx: &str) -> Result<VerbRow, String> {
    let name = req_str(tbl, "name", ctx)?;
    let vctx = format!("verb `{name}`");
    let cluster = req_str(tbl, "cluster", &vctx)?;
    let kind_raw = req_str(tbl, "kind", &vctx)?;
    let kind =
        VerbKind::parse(&kind_raw).ok_or_else(|| format!("{vctx}: invalid kind `{kind_raw}`"))?;
    let tier_raw = req_str(tbl, "tier", &vctx)?;
    let tier =
        VerbTier::parse(&tier_raw).ok_or_else(|| format!("{vctx}: invalid tier `{tier_raw}`"))?;
    let capabilities = req_str_list(tbl, "capabilities", &vctx)?;
    let input_schema = req_str(tbl, "input_schema", &vctx)?;
    let output_schema = req_str(tbl, "output_schema", &vctx)?;
    let raw_refusals = req_str_list(tbl, "refusals", &vctx)?;
    let refusals = parse_refusal_codes(&raw_refusals, &vctx)?;
    let idempotent = req_bool(tbl, "idempotent", &vctx)?;
    let cost_model = req_str(tbl, "cost_model", &vctx)?;
    let first_milestone = req_str(tbl, "first_milestone", &vctx)?;
    let _ = parse_milestone_num(&first_milestone)?;
    let task_clusters = req_str_list(tbl, "task_clusters", &vctx)?;
    let examples = req_str_list(tbl, "examples", &vctx)?;
    let purpose = req_str(tbl, "purpose", &vctx)?;
    let use_when = req_str(tbl, "use_when", &vctx)?;
    let owner = req_str(tbl, "owner", &vctx)?;

    let public = opt_bool(tbl, "public", &vctx)?.unwrap_or(false);
    let paginated = opt_bool(tbl, "paginated", &vctx)?.unwrap_or(false);
    let estimable = opt_bool(tbl, "estimable", &vctx)?.unwrap_or(false);
    let destructive = opt_bool(tbl, "destructive", &vctx)?.unwrap_or(kind == VerbKind::Admin);
    let key_optional = opt_bool(tbl, "key_optional", &vctx)?.unwrap_or(false);
    let exports = opt_bool(tbl, "exports", &vctx)?.unwrap_or(false);
    let released = opt_bool(tbl, "released", &vctx)?.unwrap_or(false);
    let schema_version = match tbl.get("schema_version") {
        Some(v) => {
            let n = v
                .as_int()
                .ok_or_else(|| format!("{vctx}: `schema_version` must be an integer"))?;
            u32::try_from(n)
                .map_err(|_| format!("{vctx}: `schema_version` must be a positive integer"))?
        }
        None => 1,
    };

    let wait = if let Some(wval) = tbl.get("wait") {
        let wt = wval
            .as_table()
            .ok_or_else(|| format!("{vctx}: `wait` must be a table"))?;
        Some(WaitSpec {
            cli: req_str(wt, "cli", &format!("{vctx}.wait"))?,
            mcp_ms: req_int(wt, "mcp_ms", &format!("{vctx}.wait"))?,
            mcp_max_ms: req_int(wt, "mcp_max_ms", &format!("{vctx}.wait"))?,
        })
    } else {
        None
    };

    let mut actions = Vec::new();
    if let Some(arr) = opt_array(tbl, "actions", &vctx)? {
        for (i, item) in arr.iter().enumerate() {
            let actx = format!("{vctx}.actions[{i}]");
            let at = item
                .value
                .as_table()
                .ok_or_else(|| format!("{actx} must be a table"))?;
            let aname = req_str(at, "name", &actx)?;
            let akind_raw = req_str(at, "kind", &actx)?;
            let akind = VerbKind::parse(&akind_raw)
                .ok_or_else(|| format!("{actx}: invalid kind `{akind_raw}`"))?;
            let acaps = req_str_list(at, "capabilities", &actx)?;
            let apag = opt_bool(at, "paginated", &actx)?.unwrap_or(false);
            let adest = opt_bool(at, "destructive", &actx)?.unwrap_or(akind == VerbKind::Admin);
            actions.push(ActionSpec {
                name: aname,
                kind: akind,
                capabilities: acaps,
                paginated: apag,
                destructive: adest,
            });
        }
    }
    actions.sort_by(|a, b| a.name.as_bytes().cmp(b.name.as_bytes()));

    let mut params = BTreeMap::new();
    if let Some(pval) = tbl.get("params") {
        let pt = pval
            .as_table()
            .ok_or_else(|| format!("{vctx}: `params` must be a table"))?;
        for (pk, pv) in pt.iter() {
            let raw = pv
                .value
                .as_str()
                .ok_or_else(|| format!("{vctx}.params.{pk} must be a string"))?;
            params.insert(pk.clone(), ParamSpec::parse(raw)?);
        }
    }

    let needs_groups = opt_str_list(tbl, "needs_groups", &vctx)?.unwrap_or_default();
    let loop_override = opt_bool(tbl, "loop_override", &vctx)?.unwrap_or(false);
    let from_proposal = opt_bool(tbl, "from_proposal", &vctx)?.unwrap_or(false);
    let machine = opt_bool(tbl, "machine", &vctx)?.unwrap_or(false);
    let machine_refusals = parse_refusal_codes(
        &opt_str_list(tbl, "machine_refusals", &vctx)?.unwrap_or_default(),
        &vctx,
    )?;
    let engines = opt_str_list(tbl, "engines", &vctx)?.unwrap_or_default();
    let engine_refusals = parse_refusal_codes(
        &opt_str_list(tbl, "engine_refusals", &vctx)?.unwrap_or_default(),
        &vctx,
    )?;
    let memo = opt_bool(tbl, "memo", &vctx)?.unwrap_or(false);
    let reports = opt_bool(tbl, "reports", &vctx)?.unwrap_or(false);
    let artifact_reader = opt_bool(tbl, "artifact_reader", &vctx)?.unwrap_or(false);

    Ok(VerbRow {
        name,
        cluster,
        kind,
        tier,
        capabilities,
        input_schema,
        output_schema,
        refusals,
        idempotent,
        cost_model,
        first_milestone,
        task_clusters,
        examples,
        purpose,
        use_when,
        owner,
        public,
        paginated,
        estimable,
        destructive,
        key_optional,
        exports,
        released,
        schema_version,
        wait,
        actions,
        params,
        needs_groups,
        loop_override,
        from_proposal,
        machine,
        machine_refusals,
        engines,
        engine_refusals,
        memo,
        reports,
        artifact_reader,
    })
}

fn parse_refusal_codes(raw: &[String], ctx: &str) -> Result<Vec<u16>, String> {
    let mut out = Vec::with_capacity(raw.len());
    for s in raw {
        let num = s
            .strip_prefix("FROB-REF-")
            .and_then(|n| n.parse::<u16>().ok())
            .ok_or_else(|| format!("{ctx}: invalid refusal code `{s}`"))?;
        out.push(num);
    }
    Ok(out)
}

fn req_str(tbl: &Table, key: &str, ctx: &str) -> Result<String, String> {
    tbl.get(key)
        .and_then(TomlValue::as_str)
        .map(str::to_owned)
        .ok_or_else(|| format!("{ctx}: missing or non-string required field `{key}`"))
}

fn req_bool(tbl: &Table, key: &str, ctx: &str) -> Result<bool, String> {
    tbl.get(key)
        .and_then(TomlValue::as_bool)
        .ok_or_else(|| format!("{ctx}: missing or non-bool required field `{key}`"))
}

fn opt_bool(tbl: &Table, key: &str, ctx: &str) -> Result<Option<bool>, String> {
    match tbl.get(key) {
        None => Ok(None),
        Some(v) => v
            .as_bool()
            .map(Some)
            .ok_or_else(|| format!("{ctx}: field `{key}` must be a boolean")),
    }
}

fn req_int(tbl: &Table, key: &str, ctx: &str) -> Result<i64, String> {
    tbl.get(key)
        .and_then(TomlValue::as_int)
        .ok_or_else(|| format!("{ctx}: missing or non-integer required field `{key}`"))
}

fn opt_array<'a>(
    tbl: &'a Table,
    key: &str,
    ctx: &str,
) -> Result<Option<&'a [toml::Spanned<TomlValue>]>, String> {
    match tbl.get(key) {
        None => Ok(None),
        Some(v) => v
            .as_array()
            .map(Some)
            .ok_or_else(|| format!("{ctx}: field `{key}` must be an array")),
    }
}

fn req_str_list(tbl: &Table, key: &str, ctx: &str) -> Result<Vec<String>, String> {
    let arr = tbl
        .get(key)
        .and_then(TomlValue::as_array)
        .ok_or_else(|| format!("{ctx}: missing or non-array required field `{key}`"))?;
    let mut out = Vec::with_capacity(arr.len());
    for (i, item) in arr.iter().enumerate() {
        let s = item
            .value
            .as_str()
            .ok_or_else(|| format!("{ctx}.{key}[{i}] must be a string"))?;
        out.push(s.to_owned());
    }
    Ok(out)
}

fn opt_str_list(tbl: &Table, key: &str, ctx: &str) -> Result<Option<Vec<String>>, String> {
    let Some(arr) = opt_array(tbl, key, ctx)? else {
        return Ok(None);
    };
    let mut out = Vec::with_capacity(arr.len());
    for (i, item) in arr.iter().enumerate() {
        let s = item
            .value
            .as_str()
            .ok_or_else(|| format!("{ctx}.{key}[{i}] must be a string"))?;
        out.push(s.to_owned());
    }
    Ok(Some(out))
}

// ---------------------------------------------------------------------------
// Example identities (`fixtures/verbs/identities.toml`)
// ---------------------------------------------------------------------------

/// One row of `fixtures/verbs/identities.toml` mapping an abbreviated identity to its full digest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentityRow {
    pub abbrev: String,
    pub full: String,
    pub kind: String,
    pub source: String,
    pub milestone: String,
}

/// Result of substituting abbreviated identities in one registry example command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubstitutedExample {
    pub example: String,
    pub resolved: String,
    pub substitutions: Vec<(String, String)>,
}

/// Failure substituting example identities for an implemented verb.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExampleIdentityError {
    Unresolved { verb: String, abbrev: String },
    MissingFreshJob { verb: String, abbrev: String },
    InvalidMilestone(String),
}

impl fmt::Display for ExampleIdentityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unresolved { verb, abbrev } => {
                write!(
                    f,
                    "example-unresolved: verb `{verb}` references abbreviation `{abbrev}` with no active row in fixtures/verbs/identities.toml"
                )
            }
            Self::MissingFreshJob { verb, abbrev } => {
                write!(
                    f,
                    "example-unresolved: verb `{verb}` references job abbreviation `{abbrev}` but no fresh job was submitted"
                )
            }
            Self::InvalidMilestone(m) => write!(f, "invalid milestone `{m}`"),
        }
    }
}

impl std::error::Error for ExampleIdentityError {}

/// Parse `fixtures/verbs/identities.toml` (strict `frob.verbs.identities/1`).
pub fn parse_identities_toml(text: &str) -> Result<Vec<IdentityRow>, String> {
    let doc =
        toml::parse(text.as_bytes()).map_err(|e| format!("identities TOML parse error: {e}"))?;
    let schema = req_str(&doc, "schema", "identities")?;
    if schema != "frob.verbs.identities/1" {
        return Err(format!(
            "unexpected identities schema `{schema}`; expected `frob.verbs.identities/1`"
        ));
    }
    let mut rows = Vec::new();
    let mut seen = BTreeSet::new();
    if let Some(arr) = opt_array(&doc, "identity", "identities")? {
        for (i, item) in arr.iter().enumerate() {
            let ctx = format!("identity[{i}]");
            let tbl = item
                .value
                .as_table()
                .ok_or_else(|| format!("{ctx} must be a table"))?;
            let abbrev = req_str(tbl, "abbrev", &ctx)?;
            let full = req_str(tbl, "full", &ctx)?;
            let kind = req_str(tbl, "kind", &ctx)?;
            let source = req_str(tbl, "source", &ctx)?;
            let milestone = req_str(tbl, "milestone", &ctx)?;
            let _ = parse_milestone_num(&milestone)?;
            if !seen.insert(abbrev.clone()) {
                return Err(format!("duplicate identity abbreviation `{abbrev}`"));
            }
            rows.push(IdentityRow {
                abbrev,
                full,
                kind,
                source,
                milestone,
            });
        }
    }
    Ok(rows)
}

/// Load `fixtures/verbs/identities.toml` if present, or return an empty table.
pub fn load_identities(path: &Path) -> Result<Vec<IdentityRow>, String> {
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let text = fs::read_to_string(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    parse_identities_toml(&text)
}

/// Known content-addressed identity prefixes that may appear abbreviated in registry examples.
const ABBREV_PREFIXES: &[&str] = &[
    "b3", "d", "r", "m", "w", "wm", "j", "s", "p", "e", "t", "c", "x", "sr",
];

fn is_abbreviated_identity(token: &str) -> Option<&str> {
    let (prefix, hex) = token.split_once(':')?;
    if !ABBREV_PREFIXES.contains(&prefix) {
        return None;
    }
    // Abbreviated hex digest: 4..=16 lowercase hex chars (full digest is 64 hex chars).
    if (4..=16).contains(&hex.len())
        && hex
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        Some(prefix)
    } else {
        None
    }
}

fn all_zero_identity(prefix: &str) -> String {
    format!("{prefix}:{}", "0".repeat(64))
}

/// Substitute abbreviated identities in `example` verbatim without altering any other byte.
///
/// - Active rows (`row.milestone <= build_milestone`) replace each matching abbreviation.
/// - `j:` abbreviations resolve to `fresh_job_id` when supplied.
/// - Unresolved abbreviations (or rows with `row.milestone > build_milestone`):
///   - When `verb_implemented` is `false`: replaced by `<prefix>:<64 zeros>` so schema
///     validation succeeds and reaches `FROB-REF-724`.
///   - When `verb_implemented` is `true`: fails with [`ExampleIdentityError::Unresolved`].
pub fn substitute_example_identities(
    verb: &str,
    example: &str,
    identities: &[IdentityRow],
    build_milestone: &str,
    verb_implemented: bool,
    fresh_job_id: Option<&str>,
) -> Result<SubstitutedExample, ExampleIdentityError> {
    let build_m =
        parse_milestone_num(build_milestone).map_err(ExampleIdentityError::InvalidMilestone)?;
    let mut active: BTreeMap<&str, &str> = BTreeMap::new();
    for row in identities {
        if let Ok(rm) = parse_milestone_num(&row.milestone)
            && rm <= build_m
        {
            active.insert(row.abbrev.as_str(), row.full.as_str());
        }
    }

    let mut out = String::with_capacity(example.len());
    let mut substitutions = Vec::new();
    let bytes = example.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        // Walk non-whitespace/non-delimiter runs while preserving exact whitespace/punctuation.
        if bytes[i].is_ascii_whitespace() || bytes[i] == b'=' || bytes[i] == b',' {
            out.push(bytes[i] as char);
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b','
        {
            i += 1;
        }
        let tok = &example[start..i];
        if let Some(prefix) = is_abbreviated_identity(tok) {
            if prefix == "j" {
                if let Some(job_id) = fresh_job_id {
                    out.push_str(job_id);
                    substitutions.push((tok.to_owned(), job_id.to_owned()));
                } else if !verb_implemented {
                    let zero = all_zero_identity(prefix);
                    out.push_str(&zero);
                    substitutions.push((tok.to_owned(), zero));
                } else {
                    return Err(ExampleIdentityError::MissingFreshJob {
                        verb: verb.to_owned(),
                        abbrev: tok.to_owned(),
                    });
                }
            } else if let Some(&full) = active.get(tok) {
                out.push_str(full);
                substitutions.push((tok.to_owned(), full.to_owned()));
            } else if !verb_implemented {
                let zero = all_zero_identity(prefix);
                out.push_str(&zero);
                substitutions.push((tok.to_owned(), zero));
            } else {
                return Err(ExampleIdentityError::Unresolved {
                    verb: verb.to_owned(),
                    abbrev: tok.to_owned(),
                });
            }
        } else {
            out.push_str(tok);
        }
    }

    Ok(SubstitutedExample {
        example: example.to_owned(),
        resolved: out,
        substitutions,
    })
}

/// Outcome of comparing `fixtures/verbs/identities.toml` against NJL-07's
/// `fixtures/golden/appendix-l/IDENTITIES.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdentityAgreement {
    /// Appendix L's `IDENTITIES.toml` has not landed yet (explicitly logged as skipped).
    SkippedMissingAppendixL,
    /// Every shared abbreviation maps to the exact same full identity.
    Agreed { shared_count: usize },
    /// One or more shared abbreviations disagree on their full identity.
    Disagreed(Vec<String>),
}

/// Verify that every abbreviation listed in both `identities` and `appendix_l_path`
/// maps to the exact same full identity (`example_identities_agree`).
pub fn check_identities_agree_with_appendix_l(
    identities: &[IdentityRow],
    appendix_l_path: &Path,
) -> Result<IdentityAgreement, String> {
    if !appendix_l_path.is_file() {
        return Ok(IdentityAgreement::SkippedMissingAppendixL);
    }
    let text = fs::read_to_string(appendix_l_path)
        .map_err(|e| format!("read {}: {e}", appendix_l_path.display()))?;
    let appendix_map = parse_appendix_l_identities(&text)?;

    let mut shared = 0usize;
    let mut diffs = Vec::new();
    for row in identities {
        if let Some(app_full) = appendix_map.get(&row.abbrev) {
            shared += 1;
            if app_full != &row.full {
                diffs.push(format!(
                    "abbreviation `{}` disagrees: verbs/identities.toml has `{}` vs appendix-l/IDENTITIES.toml `{}`",
                    row.abbrev, row.full, app_full
                ));
            }
        }
    }
    if diffs.is_empty() {
        Ok(IdentityAgreement::Agreed {
            shared_count: shared,
        })
    } else {
        Ok(IdentityAgreement::Disagreed(diffs))
    }
}

/// Abbreviation without its ellipsis, as the examples of the registry write it, and the blessed
/// identity. A row that is not blessed yet says nothing and is left out.
fn parse_appendix_l_identities(text: &str) -> Result<BTreeMap<String, String>, String> {
    let doc = toml::parse(text.as_bytes())
        .map_err(|e| format!("appendix-l IDENTITIES.toml parse error: {e}"))?;
    let mut out = BTreeMap::new();
    // Accept either `[[identity]]` tables with `abbrev`+`full` or `[identities]` string table.
    if let Some(arr) = opt_array(&doc, "identity", "appendix-l")? {
        for (i, item) in arr.iter().enumerate() {
            let ctx = format!("appendix-l.identity[{i}]");
            let tbl = item
                .value
                .as_table()
                .ok_or_else(|| format!("{ctx} must be a table"))?;
            let abbrev = req_str(tbl, "abbrev", &ctx)?;
            let full = req_str(tbl, "full", &ctx)?;
            if !full.is_empty() {
                let abbrev = abbrev.strip_suffix('…').unwrap_or(&abbrev);
                out.insert(abbrev.to_owned(), full);
            }
        }
    }
    if let Some(tbl) = doc.get("identities").and_then(TomlValue::as_table) {
        for (k, v) in tbl.iter() {
            if let Some(s) = v.value.as_str() {
                out.insert(k.clone(), s.to_owned());
            }
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// D0 Canonical JSON helpers built on `frob_core::json` + `frob_core::canon`
// ---------------------------------------------------------------------------

/// Parse strict JSON bytes via `frob_core::json::admit` into an owned `JsonValue`.
pub fn parse_json_strict(bytes: &[u8]) -> Result<JsonValue, String> {
    let admitted = admit(bytes, &Limits::default()).map_err(|e| {
        format!(
            "strict JSON admission failed at `{}` (byte {}): {}",
            e.pointer, e.offset, e.message
        )
    })?;
    Ok(from_core_json(admitted.value()))
}

fn from_core_json(node: &Json<'_>) -> JsonValue {
    match node {
        Json::Null => JsonValue::Null,
        Json::Bool(b) => JsonValue::Bool(*b),
        Json::Num(n) => JsonValue::Number((*n).to_owned()),
        Json::Str(s) => JsonValue::String(s.clone()),
        Json::Arr(items) => {
            JsonValue::Array(items.iter().map(|i| from_core_json(&i.value)).collect())
        }
        Json::Obj(members) => JsonValue::Object(
            members
                .iter()
                .map(|m| (m.name.clone(), from_core_json(&m.value.value)))
                .collect(),
        ),
    }
}

struct CanonJson<'a>(&'a JsonValue);

impl Canonical for CanonJson<'_> {
    fn write(&self, out: CanonValue<'_>) -> Result<(), CanonError> {
        match self.0 {
            JsonValue::Null => {
                out.null();
                Ok(())
            }
            JsonValue::Bool(b) => {
                out.bool(*b);
                Ok(())
            }
            JsonValue::Number(lexeme) => out.term(&Json::Num(lexeme.as_str())),
            JsonValue::String(s) => {
                out.str(s);
                Ok(())
            }
            JsonValue::Array(items) => out.array(|a| {
                for item in items {
                    a.push_term(&CanonJson(item))?;
                }
                Ok(())
            }),
            JsonValue::Object(pairs) => out.object(|o| {
                for (k, v) in pairs {
                    o.member_term(k, &CanonJson(v))?;
                }
                Ok(())
            }),
        }
    }
}

/// Serialize a `JsonValue` to canonical D0 JSON (sorted keys by Unicode code point,
/// zero insignificant whitespace) using `frob_core::canon`.
pub fn to_canonical_json(value: &JsonValue) -> Result<String, CanonError> {
    Ok(canon::to_canonical(&CanonJson(value))?.as_str().to_owned())
}

/// Canonicalize raw JSON bytes via strict admission followed by D0 canonical serialization.
pub fn canonicalize_json_bytes(bytes: &[u8]) -> Result<String, String> {
    let parsed = parse_json_strict(bytes)?;
    to_canonical_json(&parsed).map_err(|e| format!("canonical JSON encoding failed: {e}"))
}
