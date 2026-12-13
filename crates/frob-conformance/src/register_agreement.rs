#![deny(unsafe_code)]

//! Gate-register vs chapter-declaration agreement lint with recorded discrepancies
//! (`N40-09`, `N40-KA` R-21, `N40-CX` RC-28..RC-32, §40.7, `GATE-GAUNT-10`).
//!
//! Where a chapter and `registries/gates.toml` differ, the register governs. This module
//! reads every crate's `[[gate]]` blocks exclusively through
//! [`frob_core::contract::read_gate_decls`] (never parsing `[[gate]]` itself and never
//! reading `registries/gate_declarations.toml`), joins them with `registries/gates.toml`,
//! validates the five agreement rules, enforces the 25 recorded discrepancy resolutions
//! (`6 + 4 + 1 + 11 + 3`), and checks that every milestone epic's acceptance list is a
//! subset of the register's due set for that exit.
//!
//! Determinism class D0; zero `unsafe`; zero stdout/stderr prints (rule L-7).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use frob_core::canon::{CanonError, Canonical, CanonicalBytes, Value as CanonValue, to_canonical};
use frob_core::contract::{
    ClaimKind, GateDecl, GateDeclError, GateDeclErrorKind, GateRole, KillMode as DeclKillMode,
    read_gate_decls,
};
use frob_core::proof::num::Ratio;
use frob_core::registry::toml::{self, Table, Value as TomlValue};

use crate::identifiers::SubsystemsRegistry;
use crate::reasons::workspace_root;
use crate::register::kill::KillMode as RegKillMode;
use crate::register::milestones::MilestoneId;
use crate::register::row::Claim as RegClaim;
use crate::register::validate::{GateRow, Register, parse_register_bytes};

/// Attached exit-review check identifier (`N40-05` §5a, M1 exit runner step 5).
pub const ATTACHED_CHECK_ID: &str = "register-agreement";

/// Repository-relative path to the 25 recorded discrepancy resolutions (`N40-KA` R-21).
pub const RESOLVED_DISCREPANCIES_PATH: &str =
    "crates/frob-conformance/registry/resolved_discrepancies.toml";

/// Schema identifier of `resolved_discrepancies.toml`.
pub const RESOLVED_DISCREPANCIES_SCHEMA: &str = "frob.register.resolved/1";

/// Expected total count of recorded resolved discrepancies (`6 + 4 + 1 + 11 + 3 = 25`, `R-21`).
pub const EXPECTED_RESOLVED_TOTAL: usize = 25;

/// Expected per-group counts of recorded resolved discrepancies (`R-21`).
pub const EXPECTED_GROUP_COUNTS: &[(ResolvedGroup, usize)] = &[
    (ResolvedGroup::KillTwoChapters, 6),
    (ResolvedGroup::AdmissionTwice, 4),
    (ResolvedGroup::KillMcp, 1),
    (ResolvedGroup::MilestoneSkeleton, 11),
    (ResolvedGroup::MilestoneLists, 3),
];

/// Reason slug for `N40-CX` RC-28: owner claim outside or differing from register claim.
pub const REASON_OWNER_CLAIM_METHOD: &str = "owner-claim-method";
/// Reason slug for `N40-CX` RC-29: owner part milestone or kill decision milestone differs.
pub const REASON_OWNER_MILESTONE_DIFFERS: &str = "owner-milestone-differs";
/// Reason slug for `N40-CX` RC-30: owner trigger text or threshold number differs from register.
pub const REASON_OWNER_TRIGGER_DIFFERS: &str = "owner-trigger-differs";
/// Reason slug for `N40-CX` RC-31: register row due at reviewed exit has no owner declaration.
pub const REASON_ROW_WITHOUT_OWNER: &str = "row-without-owner";
/// Reason slug for `N40-CX` RC-32: consumer promotes a recorded diagnostic clause to a trigger.
pub const REASON_CONSUMER_DIAGNOSTIC_AS_TRIGGER: &str = "consumer-diagnostic-as-trigger";
/// Reason slug for an unlisted consumer divergence from the owner/register.
pub const REASON_CONSUMER_DIVERGES: &str = "consumer-diverges";
/// Reason slug when a register row has two or more owner declarations (forbidden at any time).
pub const REASON_DUPLICATE_OWNER: &str = "duplicate-owner";
/// Reason slug when an owner kill fallback text disagrees with the register fallback.
pub const REASON_OWNER_FALLBACK_DIFFERS: &str = "owner-fallback-differs";
/// Reason slug when an owner declares a gate ID absent from `registries/gates.toml`.
pub const REASON_UNKNOWN_GATE_DECL: &str = "unknown-gate-decl";
/// Reason slug when a milestone epic acceptance list names a gate not due at that exit in the register.
pub const REASON_EPIC_NOT_IN_REGISTER: &str = "epic-id-not-in-register";
/// Reason slug when `declarations_read` differs from the raw `[[gate]]` block count across `contract.toml` files.
pub const REASON_RAW_GATE_COUNT_MISMATCH: &str = "raw-gate-count-mismatch";

/// One of the five recorded-discrepancy groups (`N40-KA` R-21).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ResolvedGroup {
    KillTwoChapters,
    AdmissionTwice,
    KillMcp,
    MilestoneSkeleton,
    MilestoneLists,
}

impl ResolvedGroup {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::KillTwoChapters => "kill-two-chapters",
            Self::AdmissionTwice => "admission-twice",
            Self::KillMcp => "kill-mcp",
            Self::MilestoneSkeleton => "milestone-skeleton",
            Self::MilestoneLists => "milestone-lists",
        }
    }

    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "kill-two-chapters" => Some(Self::KillTwoChapters),
            "admission-twice" => Some(Self::AdmissionTwice),
            "kill-mcp" => Some(Self::KillMcp),
            "milestone-skeleton" => Some(Self::MilestoneSkeleton),
            "milestone-lists" => Some(Self::MilestoneLists),
            _ => None,
        }
    }
}

impl fmt::Display for ResolvedGroup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One `[[resolved]]` discrepancy record loaded from `resolved_discrepancies.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedDiscrepancy {
    pub id: String,
    pub group: ResolvedGroup,
    pub gates: Vec<String>,
    pub owner_chapter: String,
    pub owner_crate: String,
    pub consumer_chapter: String,
    pub consumer_crate: String,
    pub owner_statement: String,
    pub other_statement: String,
    pub resolution: String,
    pub diagnostic_clauses: Vec<String>,
}

/// Validated registry of the 25 recorded discrepancies (`N40-KA` R-21).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedRegistry {
    pub records: Vec<ResolvedDiscrepancy>,
}

impl ResolvedRegistry {
    /// Load and validate `crates/frob-conformance/registry/resolved_discrepancies.toml`.
    pub fn load(path: &Path) -> Result<Self, String> {
        let bytes = fs::read(path).map_err(|err| format!("read {}: {err}", path.display()))?;
        Self::parse_bytes(&bytes, &path.display().to_string())
    }

    /// Parse and validate `resolved_discrepancies.toml` strictly via `frob_core::registry::toml`.
    pub fn parse_bytes(bytes: &[u8], source: &str) -> Result<Self, String> {
        let doc = toml::parse(bytes).map_err(|err| format!("{source}: {err}"))?;
        for key in doc.keys() {
            if key != "schema" && key != "resolved" {
                return Err(format!("{source}: unknown top-level key `{key}`"));
            }
        }
        let schema = doc
            .get("schema")
            .and_then(TomlValue::as_str)
            .ok_or_else(|| format!("{source}: missing `schema`"))?;
        if schema != RESOLVED_DISCREPANCIES_SCHEMA {
            return Err(format!(
                "{source}: unexpected schema `{schema}`, expected `{RESOLVED_DISCREPANCIES_SCHEMA}`"
            ));
        }

        let Some(arr) = doc.get("resolved") else {
            return Err(format!("{source}: missing `[[resolved]]` array of tables"));
        };
        let TomlValue::Array(items) = arr else {
            return Err(format!("{source}: `resolved` must be an array of tables"));
        };

        let mut records = Vec::with_capacity(items.len());
        let mut seen_ids = BTreeSet::new();
        for (idx, item) in items.iter().enumerate() {
            let TomlValue::Table(fields) = &item.value else {
                return Err(format!(
                    "{source}: resolved[{idx}] at line {} must be a table",
                    item.line
                ));
            };
            let rec = parse_resolved_row(fields, source, idx, item.line)?;
            if !seen_ids.insert(rec.id.clone()) {
                return Err(format!(
                    "{source}: duplicate resolved record id `{}`",
                    rec.id
                ));
            }
            records.push(rec);
        }

        let mut counts: BTreeMap<ResolvedGroup, usize> = BTreeMap::new();
        for rec in &records {
            *counts.entry(rec.group).or_insert(0) += 1;
        }
        for &(group, expected) in EXPECTED_GROUP_COUNTS {
            let actual = counts.get(&group).copied().unwrap_or(0);
            if actual != expected {
                return Err(format!(
                    "{source}: group `{group}` has {actual} records, expected {expected}"
                ));
            }
        }
        if records.len() != EXPECTED_RESOLVED_TOTAL {
            return Err(format!(
                "{source}: expected {EXPECTED_RESOLVED_TOTAL} resolved records, got {}",
                records.len()
            ));
        }

        Ok(Self { records })
    }

    /// Count of resolved records in a specific group.
    #[must_use]
    pub fn group_count(&self, group: ResolvedGroup) -> usize {
        self.records.iter().filter(|r| r.group == group).count()
    }

    /// Find all resolved records naming `gate_id`.
    #[must_use]
    pub fn records_for_gate(&self, gate_id: &str) -> Vec<&ResolvedDiscrepancy> {
        self.records
            .iter()
            .filter(|r| r.gates.iter().any(|g| g == gate_id))
            .collect()
    }
}

fn parse_resolved_row(
    fields: &Table,
    source: &str,
    idx: usize,
    line: u32,
) -> Result<ResolvedDiscrepancy, String> {
    const ALLOWED: &[&str] = &[
        "id",
        "group",
        "gates",
        "owner_chapter",
        "owner_crate",
        "consumer_chapter",
        "consumer_crate",
        "owner_statement",
        "other_statement",
        "resolution",
        "diagnostic_clauses",
    ];
    for key in fields.keys() {
        if !ALLOWED.contains(&key.as_str()) {
            return Err(format!(
                "{source}:{line}: resolved[{idx}] contains unknown key `{key}`"
            ));
        }
    }
    let req_str = |k: &str| -> Result<String, String> {
        fields
            .get(k)
            .and_then(TomlValue::as_str)
            .map(ToOwned::to_owned)
            .ok_or_else(|| format!("{source}:{line}: resolved[{idx}] missing string `{k}`"))
    };
    let req_str_array = |k: &str| -> Result<Vec<String>, String> {
        let Some(val) = fields.get(k) else {
            return Err(format!("{source}:{line}: resolved[{idx}] missing `{k}`"));
        };
        let TomlValue::Array(items) = val else {
            return Err(format!(
                "{source}:{line}: resolved[{idx}].{k} must be an array"
            ));
        };
        let mut out = Vec::with_capacity(items.len());
        for elem in items {
            let TomlValue::Str(s) = &elem.value else {
                return Err(format!(
                    "{source}:{line}: resolved[{idx}].{k} elements must be strings"
                ));
            };
            out.push(s.clone());
        }
        Ok(out)
    };

    let id = req_str("id")?;
    let group_raw = req_str("group")?;
    let group = ResolvedGroup::parse(&group_raw)
        .ok_or_else(|| format!("{source}:{line}: resolved[{idx}] unknown group `{group_raw}`"))?;
    let gates = req_str_array("gates")?;
    if gates.is_empty() {
        return Err(format!(
            "{source}:{line}: resolved[{idx}] (`{id}`) must name at least one gate"
        ));
    }
    let owner_chapter = req_str("owner_chapter")?;
    let owner_crate = req_str("owner_crate")?;
    let consumer_chapter = req_str("consumer_chapter")?;
    let consumer_crate = req_str("consumer_crate")?;
    let owner_statement = req_str("owner_statement")?;
    let other_statement = req_str("other_statement")?;
    let resolution = req_str("resolution")?;
    let diagnostic_clauses = req_str_array("diagnostic_clauses")?;

    Ok(ResolvedDiscrepancy {
        id,
        group,
        gates,
        owner_chapter,
        owner_crate,
        consumer_chapter,
        consumer_crate,
        owner_statement,
        other_statement,
        resolution,
        diagnostic_clauses,
    })
}

// ---------------------------------------------------------------------------
// Crate declaration collection (strictly via frob_core::contract::read_gate_decls)
// ---------------------------------------------------------------------------

/// One `[[gate]]` declaration paired with its owning crate name and repo-relative file path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrateGateDecl {
    pub crate_name: String,
    pub contract_path: String,
    pub decl: GateDecl,
}

/// Collection result from scanning `contract.toml` files across the workspace.
#[derive(Debug, Clone, Default)]
pub struct CollectedDecls {
    pub decls: Vec<CrateGateDecl>,
    pub existing_crates: BTreeSet<String>,
    pub parse_findings: Vec<AgreementFinding>,
    pub contract_files_scanned: usize,
}

/// Discover every crate's `contract.toml` under `repo_root` (never reading
/// `registries/gate_declarations.toml`) and load all `[[gate]]` blocks strictly through
/// [`frob_core::contract::read_gate_decls`].
pub fn collect_crate_gate_decls(repo_root: &Path) -> Result<CollectedDecls, String> {
    let mut out = CollectedDecls::default();
    let mut contract_files: Vec<(String, String, PathBuf)> = Vec::new();

    for parent_dir in ["crates", "spark", "surface", "derive", "bindings"] {
        let dir = repo_root.join(parent_dir);
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        let mut child_dirs: Vec<PathBuf> = entries
            .filter_map(|e| e.ok().map(|x| x.path()))
            .filter(|p| p.is_dir())
            .collect();
        child_dirs.sort();
        for crate_dir in child_dirs {
            if !crate_dir.join("Cargo.toml").is_file() {
                continue;
            }
            let Some(name) = crate_dir.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            out.existing_crates.insert(name.to_owned());
            let contract_path = crate_dir.join("contract.toml");
            if contract_path.is_file() {
                let rel = format!("{parent_dir}/{name}/contract.toml");
                contract_files.push((name.to_owned(), rel, contract_path));
            }
        }
    }
    contract_files.sort_by(|a, b| a.1.cmp(&b.1));
    out.contract_files_scanned = contract_files.len();

    for (crate_name, rel_path, abs_path) in contract_files {
        match read_gate_decls(&abs_path) {
            Ok(decls) => {
                for decl in decls {
                    out.decls.push(CrateGateDecl {
                        crate_name: crate_name.clone(),
                        contract_path: rel_path.clone(),
                        decl,
                    });
                }
            }
            Err(err) => {
                out.parse_findings
                    .push(map_decl_error_to_finding(&crate_name, &rel_path, &err));
            }
        }
    }

    Ok(out)
}

fn map_decl_error_to_finding(
    crate_name: &str,
    rel_path: &str,
    err: &GateDeclError,
) -> AgreementFinding {
    let is_claim_err = err.kind == GateDeclErrorKind::Schema
        && (err.message.contains("claim") || err.message.contains("ClaimKind"));
    let reason = if is_claim_err {
        REASON_OWNER_CLAIM_METHOD
    } else {
        "contract.gate-decl-schema"
    };
    AgreementFinding {
        reason: reason.to_owned(),
        gate_id: err
            .gate_id
            .clone()
            .unwrap_or_else(|| format!("<{crate_name}>")),
        crate_name: crate_name.to_owned(),
        contract_path: rel_path.to_owned(),
        field: if is_claim_err {
            "claim".to_owned()
        } else {
            "schema".to_owned()
        },
        declared: err.message.clone(),
        register: "valid register claim / [[gate]] schema".to_owned(),
        criterion: None,
        line: Some(err.line),
    }
}

/// Count raw `[[gate]]` headers across `crates/*/contract.toml` (and annex `contract.toml` files)
/// as an independent sanity cross-check against `declarations_read` (`N40-09` E2E check).
pub fn count_raw_gate_blocks(repo_root: &Path) -> Result<usize, String> {
    let mut total = 0usize;
    for parent_dir in ["crates", "spark", "surface", "derive", "bindings"] {
        let dir = repo_root.join(parent_dir);
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if !p.is_dir() || !p.join("Cargo.toml").is_file() {
                continue;
            }
            let c = p.join("contract.toml");
            if !c.is_file() {
                continue;
            }
            let text =
                fs::read_to_string(&c).map_err(|err| format!("read {}: {err}", c.display()))?;
            for line in text.lines() {
                if line.trim() == "[[gate]]" {
                    total += 1;
                }
            }
        }
    }
    Ok(total)
}

// ---------------------------------------------------------------------------
// Findings, pending notices, epic additions, and report
// ---------------------------------------------------------------------------

/// One agreement violation emitted by [`check_agreement`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct AgreementFinding {
    pub reason: String,
    pub gate_id: String,
    pub crate_name: String,
    pub contract_path: String,
    pub field: String,
    pub declared: String,
    pub register: String,
    pub criterion: Option<String>,
    pub line: Option<u32>,
}

/// One pending gate row whose owning crate has not yet landed or whose first milestone
/// is after the reviewed exit (`pending: <crate>`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct PendingRow {
    pub gate_id: String,
    pub expected_crate: String,
    pub first_milestone: String,
}

/// One register row due at an exit that is absent from the milestone epic acceptance list
/// (added to the exit report with note `"register governs"`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct RegisterGovernsAddition {
    pub exit: MilestoneId,
    pub gate_id: String,
    pub note: String,
}

/// Options controlling [`check_agreement`].
#[derive(Debug, Clone, Default)]
pub struct AgreementOptions {
    /// When `Some(exit)`, every register row whose first part (or kill `decided` milestone)
    /// is `<= exit` MUST have an owner declaration (`row-without-owner`, `RC-31`).
    /// When `None`, undeclared rows are reported `pending: <crate>` while every declared row
    /// and every duplicate owner is strictly checked.
    pub reviewed_exit: Option<MilestoneId>,
    /// Optional milestone epic acceptance lists (`M0`..`M8`) checked for subset inclusion
    /// inside each exit's register due set.
    pub epic_listings: Option<BTreeMap<MilestoneId, BTreeSet<String>>>,
}

/// Complete deterministic D0 agreement report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgreementReport {
    pub rows_compared: usize,
    pub declarations_read: usize,
    pub owners_read: usize,
    pub consumers_read: usize,
    pub kill_blocks_read: usize,
    pub findings: Vec<AgreementFinding>,
    pub pending: Vec<PendingRow>,
    pub resolved: Vec<ResolvedDiscrepancy>,
    pub epic_additions: Vec<RegisterGovernsAddition>,
}

impl AgreementReport {
    /// True iff zero agreement violations were found.
    #[must_use]
    pub fn ok(&self) -> bool {
        self.findings.is_empty()
    }

    /// Count of resolved rows in each of the five `R-21` groups.
    #[must_use]
    pub fn resolved_group_counts(&self) -> BTreeMap<&'static str, usize> {
        let mut counts = BTreeMap::new();
        for &(group, _) in EXPECTED_GROUP_COUNTS {
            let n = self.resolved.iter().filter(|r| r.group == group).count();
            counts.insert(group.as_str(), n);
        }
        counts
    }

    /// Render deterministic canonical JSON (`frob.register.agreement/1`).
    pub fn to_canonical_json(&self) -> Result<CanonicalBytes, CanonError> {
        to_canonical(self)
    }

    /// Record a raw `[[gate]]` block count mismatch as a blocking finding (used when
    /// `--check-raw-count` detects skipped/uncounted declarations in attached-check mode).
    pub fn record_raw_gate_count_mismatch(&mut self, raw_count: usize) {
        self.findings.push(AgreementFinding {
            reason: REASON_RAW_GATE_COUNT_MISMATCH.to_owned(),
            gate_id: "<raw-gate-count>".to_owned(),
            crate_name: "<workspace>".to_owned(),
            contract_path: "crates/*/contract.toml".to_owned(),
            field: "declarations_read".to_owned(),
            declared: self.declarations_read.to_string(),
            register: format!("{raw_count} raw [[gate]] blocks"),
            criterion: None,
            line: None,
        });
        self.findings.sort();
        self.findings.dedup();
    }

    /// Render the Markdown section carried by an `N40-05` §5a exit record for `milestone`.
    #[must_use]
    pub fn render_exit_section(
        &self,
        milestone: MilestoneId,
        raw_gate_blocks: Option<usize>,
    ) -> String {
        let mut s = String::new();
        s.push_str(&format!(
            "## Register Agreement ({})\n\n",
            milestone.as_str()
        ));
        let verdict = if self.findings.is_empty() {
            "clear".to_owned()
        } else {
            format!("blocked ({} findings)", self.findings.len())
        };
        s.push_str(&format!("- Verdict: `{verdict}`\n"));
        s.push_str(&format!(
            "- Counts: rows_compared={}, declarations_read={} (owners={}, consumers={}, kill_blocks={}), pending={}, resolved={}, findings={}",
            self.rows_compared,
            self.declarations_read,
            self.owners_read,
            self.consumers_read,
            self.kill_blocks_read,
            self.pending.len(),
            self.resolved.len(),
            self.findings.len(),
        ));
        if let Some(raw) = raw_gate_blocks {
            s.push_str(&format!(", raw_gate_blocks={raw}"));
        }
        s.push_str("\n\n");

        s.push_str("### Blocking findings\n\n");
        if self.findings.is_empty() {
            s.push_str("*None.*\n\n");
        } else {
            s.push_str("| Gate | Reason | Crate | Field | Declared | Register | Criterion |\n");
            s.push_str("|---|---|---|---|---|---|---|\n");
            for f in &self.findings {
                let crit = f
                    .criterion
                    .as_deref()
                    .map(escape_md_cell)
                    .unwrap_or_else(|| "—".to_owned());
                s.push_str(&format!(
                    "| {} | {} | {} | {} | {} | {} | {} |\n",
                    escape_md_cell(&f.gate_id),
                    escape_md_cell(&f.reason),
                    escape_md_cell(&f.crate_name),
                    escape_md_cell(&f.field),
                    escape_md_cell(&f.declared),
                    escape_md_cell(&f.register),
                    crit,
                ));
            }
            s.push('\n');
        }

        let milestone_additions: Vec<&RegisterGovernsAddition> = self
            .epic_additions
            .iter()
            .filter(|a| a.exit == milestone)
            .collect();
        s.push_str(&format!(
            "### Register-governs additions ({})\n\n",
            milestone.as_str()
        ));
        if milestone_additions.is_empty() {
            s.push_str("*None.*\n\n");
        } else {
            for add in milestone_additions {
                s.push_str(&format!("- `{}`: {}\n", add.gate_id, add.note));
            }
            s.push('\n');
        }

        s.push_str("### Pending rows\n\n");
        if self.pending.is_empty() {
            s.push_str("*None.*\n\n");
        } else {
            for p in &self.pending {
                s.push_str(&format!(
                    "- pending: {} ({}, first_milestone={})\n",
                    p.expected_crate, p.gate_id, p.first_milestone
                ));
            }
            s.push('\n');
        }

        s.push_str(&format!(
            "### Recorded resolved discrepancies ({})\n\n",
            self.resolved.len()
        ));
        if self.resolved.is_empty() {
            s.push_str("*None.*\n");
        } else {
            s.push_str("| ID | Group | Gates | Resolution |\n");
            s.push_str("|---|---|---|---|\n");
            for rec in &self.resolved {
                s.push_str(&format!(
                    "| {} | {} | {} | {} |\n",
                    escape_md_cell(&rec.id),
                    rec.group,
                    escape_md_cell(&rec.gates.join(", ")),
                    escape_md_cell(&rec.resolution),
                ));
            }
        }
        s
    }

    /// Build the `N40-05` §5a attached-check JSON report (`{check, milestone, section, blocks, warnings}`)
    /// for `milestone`.
    #[must_use]
    pub fn to_exit_check(
        &self,
        milestone: MilestoneId,
        raw_gate_blocks: Option<usize>,
    ) -> ExitCheckReport {
        let blocks = self
            .findings
            .iter()
            .map(|f| {
                let mut detail = format!(
                    "{} ({}{}): field `{}` declared={:?} register={:?}",
                    f.crate_name,
                    f.contract_path,
                    f.line.map_or_else(String::new, |ln| format!(":{ln}")),
                    f.field,
                    f.declared,
                    f.register,
                );
                if let Some(crit) = &f.criterion {
                    detail.push_str(&format!(" | criterion={crit:?}"));
                }
                ExitCheckBlock {
                    id: f.gate_id.clone(),
                    reason: f.reason.clone(),
                    detail,
                }
            })
            .collect();

        let section = self.render_exit_section(milestone, raw_gate_blocks);
        ExitCheckReport {
            check: ATTACHED_CHECK_ID.to_owned(),
            milestone,
            section,
            blocks,
            warnings: Vec::new(),
            rows_compared: self.rows_compared,
            declarations_read: self.declarations_read,
            owners_read: self.owners_read,
            consumers_read: self.consumers_read,
            kill_blocks_read: self.kill_blocks_read,
            pending_count: self.pending.len(),
            resolved_count: self.resolved.len(),
            findings_count: self.findings.len(),
            raw_gate_blocks,
            resolved_groups: self
                .resolved_group_counts()
                .into_iter()
                .map(|(k, v)| (k.to_owned(), v))
                .collect(),
        }
    }

    /// Render a concise human-readable report printing every resolved discrepancy,
    /// pending row count, and finding.
    #[must_use]
    pub fn render_human(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!(
            "register-agreement: ok={} rows_compared={} declarations_read={} (owners={} consumers={} kill_blocks={}) pending={} resolved={} findings={}\n",
            self.ok(),
            self.rows_compared,
            self.declarations_read,
            self.owners_read,
            self.consumers_read,
            self.kill_blocks_read,
            self.pending.len(),
            self.resolved.len(),
            self.findings.len()
        ));
        for rec in &self.resolved {
            out.push_str(&format!(
                "  resolved [{}] ({}) {}: {}\n",
                rec.id,
                rec.group,
                rec.gates.join(", "),
                rec.resolution
            ));
        }
        for p in &self.pending {
            out.push_str(&format!(
                "  pending: {} ({}, first_milestone={})\n",
                p.expected_crate, p.gate_id, p.first_milestone
            ));
        }
        for add in &self.epic_additions {
            out.push_str(&format!(
                "  epic-addition [{}] {}: {}\n",
                add.exit, add.gate_id, add.note
            ));
        }
        for f in &self.findings {
            out.push_str(&format!(
                "  FAIL [{}] {} ({} @ {}): field `{}` declared={:?} register={:?}",
                f.reason, f.gate_id, f.crate_name, f.contract_path, f.field, f.declared, f.register
            ));
            if let Some(crit) = &f.criterion {
                out.push_str(&format!(" | criterion={crit:?}"));
            }
            out.push('\n');
        }
        out
    }
}

impl Canonical for AgreementReport {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.int53("consumers_read", self.consumers_read as i64)?;
            o.int53("declarations_read", self.declarations_read as i64)?;
            o.array("epic_additions", |a| {
                for add in &self.epic_additions {
                    a.push_object(|ao| {
                        ao.str("exit", add.exit.as_str())?;
                        ao.str("gate_id", &add.gate_id)?;
                        ao.str("note", &add.note)?;
                        Ok(())
                    })?;
                }
                Ok(())
            })?;
            o.array("findings", |a| {
                for f in &self.findings {
                    a.push_object(|fo| {
                        fo.str("contract_path", &f.contract_path)?;
                        fo.str("crate", &f.crate_name)?;
                        match &f.criterion {
                            Some(c) => fo.str("criterion", c)?,
                            None => fo.null("criterion")?,
                        }
                        fo.str("declared", &f.declared)?;
                        fo.str("field", &f.field)?;
                        fo.str("gate_id", &f.gate_id)?;
                        match f.line {
                            Some(ln) => fo.int53("line", i64::from(ln))?,
                            None => fo.null("line")?,
                        }
                        fo.str("reason", &f.reason)?;
                        fo.str("register", &f.register)?;
                        Ok(())
                    })?;
                }
                Ok(())
            })?;
            o.int53("kill_blocks_read", self.kill_blocks_read as i64)?;
            o.bool("ok", self.ok())?;
            o.int53("owners_read", self.owners_read as i64)?;
            o.array("pending", |a| {
                for p in &self.pending {
                    a.push_object(|po| {
                        po.str("expected_crate", &p.expected_crate)?;
                        po.str("first_milestone", &p.first_milestone)?;
                        po.str("gate_id", &p.gate_id)?;
                        Ok(())
                    })?;
                }
                Ok(())
            })?;
            o.int53("pending_count", self.pending.len() as i64)?;
            o.array("resolved", |a| {
                for r in &self.resolved {
                    a.push_object(|ro| {
                        ro.array("gates", |ga| {
                            for g in &r.gates {
                                ga.push_str(g);
                            }
                            Ok(())
                        })?;
                        ro.str("group", r.group.as_str())?;
                        ro.str("id", &r.id)?;
                        ro.str("owner_chapter", &r.owner_chapter)?;
                        ro.str("owner_crate", &r.owner_crate)?;
                        ro.str("resolution", &r.resolution)?;
                        Ok(())
                    })?;
                }
                Ok(())
            })?;
            o.int53("resolved_count", self.resolved.len() as i64)?;
            o.object("resolved_groups", |go| {
                for (k, v) in self.resolved_group_counts() {
                    go.int53(k, v as i64)?;
                }
                Ok(())
            })?;
            o.int53("rows_compared", self.rows_compared as i64)?;
            o.str("schema", "frob.register.agreement/1")?;
            Ok(())
        })
    }
}

/// One blocking finding emitted inside `ExitCheckReport::blocks` (`N40-05` §5a `{id, reason}` plus `detail`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExitCheckBlock {
    pub id: String,
    pub reason: String,
    pub detail: String,
}

impl Canonical for ExitCheckBlock {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("detail", &self.detail)?;
            o.str("id", &self.id)?;
            o.str("reason", &self.reason)?;
            Ok(())
        })
    }
}

/// One non-blocking warning emitted inside `ExitCheckReport::warnings` (`N40-05` §5a `{id, text}`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExitCheckWarning {
    pub id: String,
    pub text: String,
}

impl Canonical for ExitCheckWarning {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("id", &self.id)?;
            o.str("text", &self.text)?;
            Ok(())
        })
    }
}

/// Attached exit-review check payload conforming to `N40-05` §5a
/// (`{check, milestone, section, blocks: [{id, reason, detail}], warnings: [{id, text}]}`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExitCheckReport {
    pub check: String,
    pub milestone: MilestoneId,
    pub section: String,
    pub blocks: Vec<ExitCheckBlock>,
    pub warnings: Vec<ExitCheckWarning>,
    pub rows_compared: usize,
    pub declarations_read: usize,
    pub owners_read: usize,
    pub consumers_read: usize,
    pub kill_blocks_read: usize,
    pub pending_count: usize,
    pub resolved_count: usize,
    pub findings_count: usize,
    pub raw_gate_blocks: Option<usize>,
    pub resolved_groups: BTreeMap<String, usize>,
}

impl ExitCheckReport {
    /// True iff one or more agreement findings block the reviewed exit.
    #[must_use]
    pub fn is_blocked(&self) -> bool {
        !self.blocks.is_empty()
    }

    /// Render deterministic canonical JSON for `N40-05` §5a exit-runner consumption.
    pub fn to_canonical_json(&self) -> Result<CanonicalBytes, CanonError> {
        to_canonical(self)
    }
}

impl Canonical for ExitCheckReport {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.bool("blocked", self.is_blocked())?;
            o.array("blocks", |a| {
                for b in &self.blocks {
                    a.push_term(b)?;
                }
                Ok(())
            })?;
            o.str("check", &self.check)?;
            o.object("counts", |c| {
                c.int53("consumers_read", self.consumers_read as i64)?;
                c.int53("declarations_read", self.declarations_read as i64)?;
                c.int53("findings", self.findings_count as i64)?;
                c.int53("kill_blocks_read", self.kill_blocks_read as i64)?;
                c.int53("owners_read", self.owners_read as i64)?;
                c.int53("pending", self.pending_count as i64)?;
                if let Some(raw) = self.raw_gate_blocks {
                    c.int53("raw_gate_blocks", raw as i64)?;
                }
                c.int53("resolved", self.resolved_count as i64)?;
                c.int53("rows_compared", self.rows_compared as i64)?;
                Ok(())
            })?;
            o.str("milestone", self.milestone.as_str())?;
            o.object("resolved_groups", |go| {
                for (k, v) in &self.resolved_groups {
                    go.int53(k, *v as i64)?;
                }
                Ok(())
            })?;
            o.str("section", &self.section)?;
            o.array("warnings", |a| {
                for warn in &self.warnings {
                    a.push_term(warn)?;
                }
                Ok(())
            })?;
            Ok(())
        })
    }
}

fn escape_md_cell(s: &str) -> String {
    s.replace('|', "\\|").replace('\r', "").replace('\n', " ")
}

const CLI_USAGE: &str = "\
usage:
  register_agreement [--root <dir>] [--gates <path>] [--subsystems <path>] [--resolved <path>] \\
                     [--exit <M0..M8>] [--epic-listings <path>] [--check-raw-count] [--json]
  register_agreement [exit-check] <M0..M8> [--root <dir>] [--gates <path>] [--subsystems <path>] \\
                     [--resolved <path>] [--epic-listings <path>] [--check-raw-count] [--json]";

/// CLI entry point for `--example register_agreement` and `scripts/exit/register-agreement.sh`.
///
/// Supports two modes without breaking standalone callers:
/// - **Standalone lint** (no `exit-check` subcommand and no positional `<Mn>`): emits
///   `frob.register.agreement/1` JSON (`findings`/`ok`) or human report; exits `0` on pass,
///   `2` on agreement findings (or raw-count mismatch), and `3` on usage/I/O/parse error.
/// - **Attached exit-review check** (`N40-05` §5a, invoked via `exit-check <Mn> ...` or
///   positional `<Mn> ...`): emits `{check, milestone, section, blocks, warnings}` canonical
///   JSON with `--json` (or Markdown `section` without `--json`) and exits `0` whenever the
///   check ran (findings are reported in `blocks[]`; non-zero means usage/I/O/parse error).
///
/// Writes only to caller-supplied streams (rule L-7).
pub fn run_cli<W1: Write, W2: Write>(
    args: &[String],
    stdout: &mut W1,
    stderr: &mut W2,
) -> Result<(), u8> {
    let mut root: Option<PathBuf> = None;
    let mut gates_path: Option<PathBuf> = None;
    let mut subsystems_path: Option<PathBuf> = None;
    let mut resolved_path: Option<PathBuf> = None;
    let mut epic_path: Option<PathBuf> = None;
    let mut reviewed_exit: Option<MilestoneId> = None;
    let mut check_raw_count = false;
    let mut json_mode = false;
    let mut attached_mode = false;
    let mut explicit_exit_check = false;

    let mut i = 0usize;
    if let Some(first) = args.first() {
        if first == "exit-check" {
            attached_mode = true;
            explicit_exit_check = true;
            i = 1;
        } else if first == "-h" || first == "--help" {
            let _ = writeln!(stdout, "{CLI_USAGE}");
            return Ok(());
        }
    }
    let usage_exit: u8 = if explicit_exit_check { 2 } else { 3 };

    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                let _ = writeln!(stdout, "{CLI_USAGE}");
                return Ok(());
            }
            "--root" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    let _ = writeln!(stderr, "register_agreement: --root requires a path");
                    return Err(usage_exit);
                };
                root = Some(PathBuf::from(v));
            }
            "--gates" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    let _ = writeln!(stderr, "register_agreement: --gates requires a path");
                    return Err(usage_exit);
                };
                gates_path = Some(PathBuf::from(v));
            }
            "--subsystems" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    let _ = writeln!(stderr, "register_agreement: --subsystems requires a path");
                    return Err(usage_exit);
                };
                subsystems_path = Some(PathBuf::from(v));
            }
            "--resolved" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    let _ = writeln!(stderr, "register_agreement: --resolved requires a path");
                    return Err(usage_exit);
                };
                resolved_path = Some(PathBuf::from(v));
            }
            "--epic-listings" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    let _ = writeln!(
                        stderr,
                        "register_agreement: --epic-listings requires a path"
                    );
                    return Err(usage_exit);
                };
                epic_path = Some(PathBuf::from(v));
            }
            "--exit" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    let _ = writeln!(
                        stderr,
                        "register_agreement: --exit requires a milestone M0..M8"
                    );
                    return Err(usage_exit);
                };
                if reviewed_exit.is_some() {
                    let _ = writeln!(
                        stderr,
                        "register_agreement: milestone specified more than once (`{v}`)"
                    );
                    return Err(usage_exit);
                }
                match MilestoneId::parse(v) {
                    Some(ms) => reviewed_exit = Some(ms),
                    None => {
                        let _ = writeln!(
                            stderr,
                            "register_agreement: unknown milestone `{v}` (expected M0..M8)"
                        );
                        return Err(usage_exit);
                    }
                }
            }
            "--check-raw-count" => check_raw_count = true,
            "--json" => json_mode = true,
            tok if !tok.starts_with('-') => {
                if reviewed_exit.is_some() {
                    let _ = writeln!(
                        stderr,
                        "register_agreement: unexpected positional argument `{tok}` (milestone already specified)"
                    );
                    return Err(usage_exit);
                }
                match MilestoneId::parse(tok) {
                    Some(ms) => {
                        reviewed_exit = Some(ms);
                        attached_mode = true;
                    }
                    None => {
                        let _ = writeln!(
                            stderr,
                            "register_agreement: unknown argument `{tok}` (expected milestone M0..M8)"
                        );
                        return Err(usage_exit);
                    }
                }
            }
            other => {
                let _ = writeln!(stderr, "register_agreement: unknown argument `{other}`");
                return Err(usage_exit);
            }
        }
        i += 1;
    }

    if attached_mode && reviewed_exit.is_none() {
        let _ = writeln!(
            stderr,
            "register_agreement exit-check: missing required milestone <M0..M8>\n{CLI_USAGE}"
        );
        return Err(2);
    }

    let repo_root = root.unwrap_or_else(workspace_root);
    let gates_file = gates_path.unwrap_or_else(|| repo_root.join("registries/gates.toml"));
    let sub_file = subsystems_path.unwrap_or_else(|| repo_root.join("registries/subsystems.toml"));
    let res_file = resolved_path.unwrap_or_else(|| repo_root.join(RESOLVED_DISCREPANCIES_PATH));

    let gates_bytes = match fs::read(&gates_file) {
        Ok(b) => b,
        Err(err) => {
            let _ = writeln!(
                stderr,
                "register_agreement: read {}: {err}",
                gates_file.display()
            );
            return Err(3);
        }
    };
    let register = match parse_register_bytes(&gates_bytes, &gates_file.display().to_string()) {
        Ok(r) => r,
        Err(errs) => {
            let _ = writeln!(
                stderr,
                "register_agreement: parse {}: {errs:?}",
                gates_file.display()
            );
            return Err(3);
        }
    };
    let sub_bytes = match fs::read(&sub_file) {
        Ok(b) => b,
        Err(err) => {
            let _ = writeln!(
                stderr,
                "register_agreement: read {}: {err}",
                sub_file.display()
            );
            return Err(3);
        }
    };
    let subsystems = match SubsystemsRegistry::from_bytes(&sub_bytes) {
        Ok(s) => s,
        Err(err) => {
            let _ = writeln!(
                stderr,
                "register_agreement: load {}: {err}",
                sub_file.display()
            );
            return Err(3);
        }
    };
    let resolved = match ResolvedRegistry::load(&res_file) {
        Ok(r) => r,
        Err(err) => {
            let _ = writeln!(
                stderr,
                "register_agreement: load {}: {err}",
                res_file.display()
            );
            return Err(3);
        }
    };
    let collected = match collect_crate_gate_decls(&repo_root) {
        Ok(c) => c,
        Err(err) => {
            let _ = writeln!(stderr, "register_agreement: collect decls: {err}");
            return Err(3);
        }
    };

    let epic_listings = match epic_path {
        Some(path) => match fs::read_to_string(&path).and_then(|txt| {
            parse_exit_listings(&txt).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
        }) {
            Ok(map) => Some(map),
            Err(err) => {
                let _ = writeln!(
                    stderr,
                    "register_agreement: load epic listings {}: {err}",
                    path.display()
                );
                return Err(3);
            }
        },
        None => {
            let default_epic =
                repo_root.join("crates/frob-conformance/tests/fixtures/register/exit_listings.txt");
            if default_epic.is_file() {
                match fs::read_to_string(&default_epic).and_then(|txt| {
                    parse_exit_listings(&txt)
                        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
                }) {
                    Ok(map) => Some(map),
                    Err(err) => {
                        let _ = writeln!(
                            stderr,
                            "register_agreement: load {}: {err}",
                            default_epic.display()
                        );
                        return Err(3);
                    }
                }
            } else {
                None
            }
        }
    };

    let raw_gate_blocks = if check_raw_count {
        match count_raw_gate_blocks(&repo_root) {
            Ok(n) => Some(n),
            Err(err) => {
                let _ = writeln!(stderr, "register_agreement: count raw blocks: {err}");
                return Err(3);
            }
        }
    } else {
        None
    };

    if !attached_mode
        && let Some(raw_count) = raw_gate_blocks
        && collected.parse_findings.is_empty()
        && raw_count != collected.decls.len()
    {
        let _ = writeln!(
            stderr,
            "register_agreement: declarations_read ({}) != raw [[gate]] count ({raw_count})",
            collected.decls.len()
        );
        return Err(2);
    }

    let options = AgreementOptions {
        reviewed_exit,
        epic_listings,
    };
    let mut report = check_agreement(&register, &subsystems, &resolved, &collected, &options);

    if attached_mode {
        if let Some(raw_count) = raw_gate_blocks
            && collected.parse_findings.is_empty()
            && raw_count != report.declarations_read
        {
            report.record_raw_gate_count_mismatch(raw_count);
        }
        let Some(milestone) = reviewed_exit else {
            let _ = writeln!(
                stderr,
                "register_agreement exit-check: missing required milestone <M0..M8>\n{CLI_USAGE}"
            );
            return Err(2);
        };
        let exit_check = report.to_exit_check(milestone, raw_gate_blocks);
        if json_mode {
            match exit_check.to_canonical_json() {
                Ok(bytes) => {
                    if writeln!(stdout, "{}", bytes.as_str()).is_err() {
                        return Err(3);
                    }
                }
                Err(err) => {
                    let _ = writeln!(stderr, "register_agreement: canonical json error: {err}");
                    return Err(3);
                }
            }
        } else if write!(stdout, "{}", exit_check.section).is_err() {
            return Err(3);
        }
        // Attached-check contract (N40-05 §5a): exit 0 whenever the check ran.
        return Ok(());
    }

    if json_mode {
        match report.to_canonical_json() {
            Ok(bytes) => {
                if writeln!(stdout, "{}", bytes.as_str()).is_err() {
                    return Err(3);
                }
            }
            Err(err) => {
                let _ = writeln!(stderr, "register_agreement: canonical json error: {err}");
                return Err(3);
            }
        }
    } else if writeln!(stdout, "{}", report.render_human()).is_err() {
        return Err(3);
    }

    if report.ok() { Ok(()) } else { Err(2) }
}

// ---------------------------------------------------------------------------
// Core agreement check
// ---------------------------------------------------------------------------

/// Run all five `N40-09` agreement checks joining `decls` against `register`.
#[must_use]
pub fn check_agreement(
    register: &Register,
    subsystems: &SubsystemsRegistry,
    resolved: &ResolvedRegistry,
    collected: &CollectedDecls,
    options: &AgreementOptions,
) -> AgreementReport {
    let mut findings = collected.parse_findings.clone();
    let mut pending = Vec::new();
    let mut epic_additions = Vec::new();

    // Index register rows by gate ID.
    let reg_by_id: BTreeMap<&str, &GateRow> = register
        .gates
        .iter()
        .map(|row| (row.id.as_str(), row))
        .collect();

    // Group crate declarations by gate ID (preserving sorted deterministic order by crate/line).
    let mut decls_by_gate: BTreeMap<&str, Vec<&CrateGateDecl>> = BTreeMap::new();
    let mut owners_read = 0usize;
    let mut consumers_read = 0usize;
    let mut kill_blocks_read = 0usize;
    for d in &collected.decls {
        if d.decl.is_owner() {
            owners_read += 1;
        } else {
            consumers_read += 1;
        }
        if d.decl.is_kill_block() {
            kill_blocks_read += 1;
        }
        decls_by_gate.entry(d.decl.id.as_str()).or_default().push(d);
    }
    for list in decls_by_gate.values_mut() {
        list.sort_by(|a, b| {
            a.crate_name
                .cmp(&b.crate_name)
                .then_with(|| a.decl.line.cmp(&b.decl.line))
        });
    }

    // Reject declarations whose gate ID does not exist in `registries/gates.toml`.
    for d in &collected.decls {
        if !reg_by_id.contains_key(d.decl.id.as_str()) {
            findings.push(AgreementFinding {
                reason: REASON_UNKNOWN_GATE_DECL.to_owned(),
                gate_id: d.decl.id.clone(),
                crate_name: d.crate_name.clone(),
                contract_path: d.contract_path.clone(),
                field: "id".to_owned(),
                declared: d.decl.id.clone(),
                register: "<absent from registries/gates.toml>".to_owned(),
                criterion: d.decl.chapter.criterion.clone(),
                line: Some(d.decl.line),
            });
        }
    }

    // Checks 1, 2, 3 across every register row.
    for row in &register.gates {
        let gate_decls = decls_by_gate
            .get(row.id.as_str())
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let owners: Vec<&CrateGateDecl> = gate_decls
            .iter()
            .copied()
            .filter(|d| d.decl.role == GateRole::Owner)
            .collect();
        let consumers: Vec<&CrateGateDecl> = gate_decls
            .iter()
            .copied()
            .filter(|d| d.decl.role == GateRole::Consumer)
            .collect();

        let expected_crate = expected_owner_crate(row, subsystems);
        let first_ms = first_milestone_of_row(row);

        // Check 1: Owner multiplicity (two owners always fail; zero owners fails from reviewed exit).
        if owners.len() > 1 {
            let crates_joined: Vec<&str> = owners.iter().map(|o| o.crate_name.as_str()).collect();
            for dup in &owners[1..] {
                findings.push(AgreementFinding {
                    reason: REASON_DUPLICATE_OWNER.to_owned(),
                    gate_id: row.id.clone(),
                    crate_name: dup.crate_name.clone(),
                    contract_path: dup.contract_path.clone(),
                    field: "role".to_owned(),
                    declared: format!("owners: {}", crates_joined.join(", ")),
                    register: "exactly one owner per gate".to_owned(),
                    criterion: dup.decl.chapter.criterion.clone(),
                    line: Some(dup.decl.line),
                });
            }
        } else if owners.is_empty() {
            let due_now = options.reviewed_exit.is_some_and(|exit| {
                first_ms
                    .and_then(MilestoneId::parse)
                    .is_some_and(|m| m <= exit)
            });
            let crate_exists = collected.existing_crates.contains(&expected_crate);
            if due_now {
                findings.push(AgreementFinding {
                    reason: REASON_ROW_WITHOUT_OWNER.to_owned(),
                    gate_id: row.id.clone(),
                    crate_name: expected_crate.clone(),
                    contract_path: format!("crates/{expected_crate}/contract.toml"),
                    field: "owner".to_owned(),
                    declared: "<missing owner declaration>".to_owned(),
                    register: format!(
                        "due by {} (first milestone {})",
                        options.reviewed_exit.map_or("?", MilestoneId::as_str),
                        first_ms.unwrap_or("none")
                    ),
                    criterion: None,
                    line: None,
                });
            } else if !crate_exists || options.reviewed_exit.is_none() || first_ms.is_some() {
                pending.push(PendingRow {
                    gate_id: row.id.clone(),
                    expected_crate: expected_crate.clone(),
                    first_milestone: first_ms.unwrap_or("none").to_owned(),
                });
            }
        }

        // Check 2: Every owner declaration agrees with the register row.
        for owner in &owners {
            check_owner_against_register(row, owner, &mut findings);
        }

        // Check 3: Every consumer declaration restates only (never changes trigger/fallback/claim/milestones;
        // diagnostic-as-trigger is always refused as RC-32).
        let primary_owner = owners.first().copied();
        for consumer in &consumers {
            check_consumer_against_owner_and_register(
                row,
                primary_owner,
                consumer,
                resolved,
                &mut findings,
            );
        }
    }

    // Check 4: Milestone epic acceptance lists subset of register due sets.
    if let Some(epics) = &options.epic_listings {
        check_epics_against_register(register, epics, &mut findings, &mut epic_additions);
    }

    findings.sort();
    findings.dedup();
    pending.sort();
    epic_additions.sort();

    AgreementReport {
        rows_compared: register.gates.len(),
        declarations_read: collected.decls.len(),
        owners_read,
        consumers_read,
        kill_blocks_read,
        findings,
        pending,
        resolved: resolved.records.clone(),
        epic_additions,
    }
}

fn check_owner_against_register(
    row: &GateRow,
    owner: &CrateGateDecl,
    findings: &mut Vec<AgreementFinding>,
) {
    let decl = &owner.decl;
    let criterion = decl.chapter.criterion.clone();

    if row.is_kill() {
        // Kill row: compare trigger, fallback, decided, mode, reads.
        if let (Some(decl_trig), Some(reg_trig)) = (&decl.trigger, &row.kill.trigger)
            && !texts_agree(decl_trig, reg_trig)
        {
            findings.push(AgreementFinding {
                reason: REASON_OWNER_TRIGGER_DIFFERS.to_owned(),
                gate_id: row.id.clone(),
                crate_name: owner.crate_name.clone(),
                contract_path: owner.contract_path.clone(),
                field: "trigger".to_owned(),
                declared: decl_trig.clone(),
                register: reg_trig.clone(),
                criterion: criterion.clone(),
                line: Some(decl.line),
            });
        }
        if let (Some(decl_fb), Some(reg_fb)) = (&decl.fallback, &row.kill.fallback)
            && !texts_agree(decl_fb, reg_fb)
        {
            findings.push(AgreementFinding {
                reason: REASON_OWNER_FALLBACK_DIFFERS.to_owned(),
                gate_id: row.id.clone(),
                crate_name: owner.crate_name.clone(),
                contract_path: owner.contract_path.clone(),
                field: "fallback".to_owned(),
                declared: decl_fb.clone(),
                register: reg_fb.clone(),
                criterion: criterion.clone(),
                line: Some(decl.line),
            });
        }
        if let (Some(decl_dec), Some(reg_dec)) = (&decl.decided, &row.kill.decided)
            && decl_dec.trim() != reg_dec.trim()
        {
            findings.push(AgreementFinding {
                reason: REASON_OWNER_MILESTONE_DIFFERS.to_owned(),
                gate_id: row.id.clone(),
                crate_name: owner.crate_name.clone(),
                contract_path: owner.contract_path.clone(),
                field: "decided".to_owned(),
                declared: decl_dec.clone(),
                register: reg_dec.clone(),
                criterion: criterion.clone(),
                line: Some(decl.line),
            });
        }
        if let Some(decl_mode) = decl.mode
            && !kill_modes_equal(decl_mode, row.kill.mode)
        {
            findings.push(AgreementFinding {
                reason: REASON_OWNER_TRIGGER_DIFFERS.to_owned(),
                gate_id: row.id.clone(),
                crate_name: owner.crate_name.clone(),
                contract_path: owner.contract_path.clone(),
                field: "mode".to_owned(),
                declared: decl_mode.as_str().to_owned(),
                register: row.kill.mode.as_str().to_owned(),
                criterion,
                line: Some(decl.line),
            });
        }
        return;
    }

    // Measured row: compare claim, milestone_parts, and threshold_numbers.
    if let Some(reg_claim) = row.claim {
        match decl.claim {
            Some(decl_claim) if claims_equal(decl_claim, reg_claim) => {}
            Some(decl_claim) => {
                findings.push(AgreementFinding {
                    reason: REASON_OWNER_CLAIM_METHOD.to_owned(),
                    gate_id: row.id.clone(),
                    crate_name: owner.crate_name.clone(),
                    contract_path: owner.contract_path.clone(),
                    field: "claim".to_owned(),
                    declared: decl_claim.as_str().to_owned(),
                    register: reg_claim.as_str().to_owned(),
                    criterion: criterion.clone(),
                    line: Some(decl.line),
                });
            }
            None => {
                findings.push(AgreementFinding {
                    reason: REASON_OWNER_CLAIM_METHOD.to_owned(),
                    gate_id: row.id.clone(),
                    crate_name: owner.crate_name.clone(),
                    contract_path: owner.contract_path.clone(),
                    field: "claim".to_owned(),
                    declared: "<missing>".to_owned(),
                    register: reg_claim.as_str().to_owned(),
                    criterion: criterion.clone(),
                    line: Some(decl.line),
                });
            }
        }
    }

    let reg_milestones = row_part_milestones(row);
    let decl_milestones = decl_part_milestones(decl);
    if !reg_milestones.is_empty() && decl_milestones != reg_milestones {
        findings.push(AgreementFinding {
            reason: REASON_OWNER_MILESTONE_DIFFERS.to_owned(),
            gate_id: row.id.clone(),
            crate_name: owner.crate_name.clone(),
            contract_path: owner.contract_path.clone(),
            field: "milestone_parts".to_owned(),
            declared: decl_milestones.join(", "),
            register: reg_milestones.join(", "),
            criterion: criterion.clone(),
            line: Some(decl.line),
        });
    }

    if let Some(brief) = &row.threshold {
        let missing = missing_brief_numbers(brief, &decl.threshold_numbers);
        if !missing.is_empty() {
            findings.push(AgreementFinding {
                reason: REASON_OWNER_TRIGGER_DIFFERS.to_owned(),
                gate_id: row.id.clone(),
                crate_name: owner.crate_name.clone(),
                contract_path: owner.contract_path.clone(),
                field: "threshold_numbers".to_owned(),
                declared: format!("[{}]", decl.threshold_numbers.join(", ")),
                register: format!("missing register brief numbers: {}", missing.join(", ")),
                criterion,
                line: Some(decl.line),
            });
        }
    }
}

fn check_consumer_against_owner_and_register(
    row: &GateRow,
    owner: Option<&CrateGateDecl>,
    consumer: &CrateGateDecl,
    resolved: &ResolvedRegistry,
    findings: &mut Vec<AgreementFinding>,
) {
    let decl = &consumer.decl;
    let criterion = decl.chapter.criterion.clone();
    let gate_resolutions = resolved.records_for_gate(&row.id);

    // 1. Check trigger (for kill rows).
    if let Some(cons_trig) = &decl.trigger {
        // RC-32: a consumer that states a recorded diagnostic-only clause inside its `trigger`
        // ALWAYS fails `consumer-diagnostic-as-trigger`! Continue checking other fields
        // (`fallback`, `mode`, `decided`, etc.) so secondary divergences are never masked.
        let trig_lower = cons_trig.to_ascii_lowercase();
        let mut diagnostic_triggered = false;
        'diag: for res in &gate_resolutions {
            for clause in &res.diagnostic_clauses {
                let clause_trimmed = clause.trim();
                if !clause_trimmed.is_empty()
                    && trig_lower.contains(&clause_trimmed.to_ascii_lowercase())
                {
                    findings.push(AgreementFinding {
                        reason: REASON_CONSUMER_DIAGNOSTIC_AS_TRIGGER.to_owned(),
                        gate_id: row.id.clone(),
                        crate_name: consumer.crate_name.clone(),
                        contract_path: consumer.contract_path.clone(),
                        field: "trigger".to_owned(),
                        declared: cons_trig.clone(),
                        register: row.kill.trigger.clone().unwrap_or_default(),
                        criterion: criterion.clone(),
                        line: Some(decl.line),
                    });
                    diagnostic_triggered = true;
                    break 'diag;
                }
            }
        }

        if !diagnostic_triggered {
            let reference_trig = owner
                .and_then(|o| o.decl.trigger.as_deref())
                .or(row.kill.trigger.as_deref());
            if let Some(ref_trig) = reference_trig
                && !texts_agree(cons_trig, ref_trig)
                && !consumer_divergence_is_resolved(
                    &gate_resolutions,
                    &consumer.crate_name,
                    cons_trig,
                    false,
                )
            {
                findings.push(AgreementFinding {
                    reason: REASON_CONSUMER_DIVERGES.to_owned(),
                    gate_id: row.id.clone(),
                    crate_name: consumer.crate_name.clone(),
                    contract_path: consumer.contract_path.clone(),
                    field: "trigger".to_owned(),
                    declared: cons_trig.clone(),
                    register: ref_trig.to_owned(),
                    criterion: criterion.clone(),
                    line: Some(decl.line),
                });
            }
        }
    }

    // 2. Check fallback (for kill rows).
    if let Some(cons_fb) = &decl.fallback {
        let reference_fb = owner
            .and_then(|o| o.decl.fallback.as_deref())
            .or(row.kill.fallback.as_deref());
        if let Some(ref_fb) = reference_fb
            && !texts_agree(cons_fb, ref_fb)
            && !consumer_divergence_is_resolved(
                &gate_resolutions,
                &consumer.crate_name,
                cons_fb,
                true,
            )
        {
            findings.push(AgreementFinding {
                reason: REASON_CONSUMER_DIVERGES.to_owned(),
                gate_id: row.id.clone(),
                crate_name: consumer.crate_name.clone(),
                contract_path: consumer.contract_path.clone(),
                field: "fallback".to_owned(),
                declared: cons_fb.clone(),
                register: ref_fb.to_owned(),
                criterion: criterion.clone(),
                line: Some(decl.line),
            });
        }
    }

    // 3. Check claim / milestone_parts / decided if restated on consumer.
    if let Some(cons_claim) = decl.claim {
        let ref_claim = owner.and_then(|o| o.decl.claim).or_else(|| {
            row.claim.map(|rc| match rc {
                RegClaim::Proof => ClaimKind::Proof,
                RegClaim::KnownAnswer => ClaimKind::KnownAnswer,
                RegClaim::Parity => ClaimKind::Parity,
                RegClaim::Fidelity => ClaimKind::Fidelity,
                RegClaim::DesignComparison => ClaimKind::DesignComparison,
                RegClaim::Reality => ClaimKind::Reality,
                RegClaim::Performance => ClaimKind::Performance,
            })
        });
        if let Some(rc) = ref_claim
            && cons_claim != rc
        {
            findings.push(AgreementFinding {
                reason: REASON_CONSUMER_DIVERGES.to_owned(),
                gate_id: row.id.clone(),
                crate_name: consumer.crate_name.clone(),
                contract_path: consumer.contract_path.clone(),
                field: "claim".to_owned(),
                declared: cons_claim.as_str().to_owned(),
                register: rc.as_str().to_owned(),
                criterion: criterion.clone(),
                line: Some(decl.line),
            });
        }
    }

    if !decl.milestone_parts.is_empty() {
        let cons_ms = decl_part_milestones(decl);
        let ref_ms = owner
            .map(|o| decl_part_milestones(&o.decl))
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| row_part_milestones(row));
        if !ref_ms.is_empty() && cons_ms != ref_ms {
            findings.push(AgreementFinding {
                reason: REASON_CONSUMER_DIVERGES.to_owned(),
                gate_id: row.id.clone(),
                crate_name: consumer.crate_name.clone(),
                contract_path: consumer.contract_path.clone(),
                field: "milestone_parts".to_owned(),
                declared: cons_ms.join(", "),
                register: ref_ms.join(", "),
                criterion: criterion.clone(),
                line: Some(decl.line),
            });
        }
    }

    if let (Some(cons_dec), Some(ref_dec)) = (
        decl.decided.as_deref(),
        owner
            .and_then(|o| o.decl.decided.as_deref())
            .or(row.kill.decided.as_deref()),
    ) && cons_dec.trim() != ref_dec.trim()
    {
        findings.push(AgreementFinding {
            reason: REASON_CONSUMER_DIVERGES.to_owned(),
            gate_id: row.id.clone(),
            crate_name: consumer.crate_name.clone(),
            contract_path: consumer.contract_path.clone(),
            field: "decided".to_owned(),
            declared: cons_dec.to_owned(),
            register: ref_dec.to_owned(),
            criterion: criterion.clone(),
            line: Some(decl.line),
        });
    }

    if row.is_kill()
        && let Some(cons_mode) = decl.mode
    {
        let mode_matches = match owner.and_then(|o| o.decl.mode) {
            Some(owner_mode) => cons_mode == owner_mode,
            None => kill_modes_equal(cons_mode, row.kill.mode),
        };
        if !mode_matches {
            let ref_mode = owner
                .and_then(|o| o.decl.mode.map(DeclKillMode::as_str))
                .unwrap_or_else(|| row.kill.mode.as_str());
            findings.push(AgreementFinding {
                reason: REASON_CONSUMER_DIVERGES.to_owned(),
                gate_id: row.id.clone(),
                crate_name: consumer.crate_name.clone(),
                contract_path: consumer.contract_path.clone(),
                field: "mode".to_owned(),
                declared: cons_mode.as_str().to_owned(),
                register: ref_mode.to_owned(),
                criterion: criterion.clone(),
                line: Some(decl.line),
            });
        }
    }

    if !row.is_kill()
        && !decl.threshold_numbers.is_empty()
        && let Some(brief) = &row.threshold
    {
        let missing = missing_brief_numbers(brief, &decl.threshold_numbers);
        if !missing.is_empty() {
            findings.push(AgreementFinding {
                reason: REASON_CONSUMER_DIVERGES.to_owned(),
                gate_id: row.id.clone(),
                crate_name: consumer.crate_name.clone(),
                contract_path: consumer.contract_path.clone(),
                field: "threshold_numbers".to_owned(),
                declared: format!("[{}]", decl.threshold_numbers.join(", ")),
                register: format!("missing register brief numbers: {}", missing.join(", ")),
                criterion,
                line: Some(decl.line),
            });
        }
    }
}

/// True iff `gate_resolutions` explicitly records a resolved consumer wording difference for
/// this exact gate and consumer crate (and NOT a split gate like `KILL-FILM` vs `KILL-ADVECT`).
fn consumer_divergence_is_resolved(
    gate_resolutions: &[&ResolvedDiscrepancy],
    consumer_crate: &str,
    declared_text: &str,
    is_fallback: bool,
) -> bool {
    let decl_norm = normalize_text(declared_text);
    if decl_norm.is_empty() {
        return false;
    }
    for res in gate_resolutions {
        if res.group != ResolvedGroup::KillTwoChapters {
            continue;
        }
        // `RES-KILL-04` (KILL-FILM / KILL-ADVECT) resolved the clash by splitting into two
        // separate gates — Habitat's advected-film wording is NEVER tolerated under KILL-FILM!
        if res.gates.len() > 1 {
            continue;
        }
        if !res.consumer_crate.is_empty() && res.consumer_crate != consumer_crate {
            continue;
        }
        // Match against the recorded consumer statement (or its fallback half).
        let other_norm = normalize_text(&res.other_statement);
        if !other_norm.is_empty()
            && (other_norm.contains(&decl_norm) || decl_norm.contains(&other_norm))
        {
            return true;
        }
        if is_fallback && let Some((_, fb_part)) = res.other_statement.split_once("Fallback:") {
            let fb_norm = normalize_text(fb_part);
            if !fb_norm.is_empty() && (fb_norm.contains(&decl_norm) || decl_norm.contains(&fb_norm))
            {
                return true;
            }
        }
        if !is_fallback {
            let trig_part = res
                .other_statement
                .split_once("Fallback:")
                .map_or(res.other_statement.as_str(), |(t, _)| t);
            let trig_norm = normalize_text(trig_part);
            if !trig_norm.is_empty()
                && (trig_norm.contains(&decl_norm) || decl_norm.contains(&trig_norm))
            {
                return true;
            }
        }
    }
    false
}

/// Compute the set of gate IDs due at `exit` according to `registries/gates.toml`.
#[must_use]
pub fn register_due_set(register: &Register, exit: MilestoneId) -> BTreeSet<String> {
    let mut due = BTreeSet::new();
    for row in &register.gates {
        if row.is_kill() {
            if row.kill.decided.as_deref().and_then(MilestoneId::parse) == Some(exit) {
                due.insert(row.id.clone());
            }
            continue;
        }
        let has_part_at_exit = row
            .parts
            .iter()
            .any(|p| MilestoneId::parse(&p.milestone) == Some(exit));
        let recurring_due = row.recurring
            && first_milestone_of_row(row)
                .and_then(MilestoneId::parse)
                .is_some_and(|first| first <= exit);
        if has_part_at_exit || recurring_due {
            due.insert(row.id.clone());
        }
    }
    due
}

fn check_epics_against_register(
    register: &Register,
    epics: &BTreeMap<MilestoneId, BTreeSet<String>>,
    findings: &mut Vec<AgreementFinding>,
    additions: &mut Vec<RegisterGovernsAddition>,
) {
    for &exit in &MilestoneId::ALL {
        let due = register_due_set(register, exit);
        let epic = epics.get(&exit);

        if let Some(epic_ids) = epic {
            for id in epic_ids {
                if !due.contains(id) {
                    findings.push(AgreementFinding {
                        reason: REASON_EPIC_NOT_IN_REGISTER.to_owned(),
                        gate_id: id.clone(),
                        crate_name: format!("EPIC-{}", exit.as_str()),
                        contract_path:
                            "crates/frob-conformance/tests/fixtures/register/exit_listings.txt"
                                .to_owned(),
                        field: format!("epic.{}", exit.as_str()),
                        declared: id.clone(),
                        register: format!("not in register due set for {}", exit.as_str()),
                        criterion: None,
                        line: None,
                    });
                }
            }
        }

        for id in &due {
            let in_epic = epic.is_some_and(|s| s.contains(id));
            if !in_epic {
                additions.push(RegisterGovernsAddition {
                    exit,
                    gate_id: id.clone(),
                    note: "register governs".to_owned(),
                });
            }
        }
    }
}

/// Parse `crates/frob-conformance/tests/fixtures/register/exit_listings.txt` into
/// `M0`..`M8` epic acceptance sets.
pub fn parse_exit_listings(text: &str) -> Result<BTreeMap<MilestoneId, BTreeSet<String>>, String> {
    let mut out: BTreeMap<MilestoneId, BTreeSet<String>> = BTreeMap::new();
    let mut current: Option<MilestoneId> = None;
    for (idx, raw_line) in text.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(inner) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            let ms = MilestoneId::parse(inner.trim()).ok_or_else(|| {
                format!(
                    "exit_listings line {}: unknown milestone header `{line}`",
                    idx + 1
                )
            })?;
            current = Some(ms);
            out.entry(ms).or_default();
        } else {
            let ms = current.ok_or_else(|| {
                format!(
                    "exit_listings line {}: gate `{line}` appears before any [Mn] header",
                    idx + 1
                )
            })?;
            out.entry(ms).or_default().insert(line.to_owned());
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Expected-owner crate resolution, milestone/claim helpers, and exact numbers
// ---------------------------------------------------------------------------

/// Determine the canonical owning crate for a register row using `registries/subsystems.toml`
/// and explicit section/kill-gate ownership rules.
#[must_use]
pub fn expected_owner_crate(row: &GateRow, subsystems: &SubsystemsRegistry) -> String {
    // Explicit section-based owner overrides for kill gates whose names don't carry a subsystem code.
    let major_section = row.section.split('.').next().unwrap_or("");
    let by_section = match major_section {
        "12" => Some("frob-lemma"),
        "13" => Some("frob-lie"),
        "14" => Some("frob-design"),
        "15" => Some("frob-actuate"),
        "16" => Some("frob-dyn"),
        "17" => Some("frob-phylum"),
        "18" => Some("frob-contact"),
        "19" => Some("frob-scene"),
        "20" => Some("frob-sense"),
        "21" => Some("frob-kernels"),
        "22" => {
            if row.id.contains("SHIELD") || row.id == "KILL-ENERGY" {
                Some("frob-shield")
            } else {
                Some("frob-control")
            }
        }
        "23" => Some("frob-learn"),
        "24" => Some("frob-arena"),
        "25" => Some("frob-mission"),
        "26" => Some("frob-nemesis"),
        "27" => Some("frob-autopsy"),
        "28" => Some("frob-analyze"),
        "29" => Some("frob-chronicle"),
        "30" => Some("frob-ground"),
        "31" => {
            if row.id == "GATE-FOUNDRY-12" || row.id == "KILL-LIFECYCLE" {
                Some("frob-lifecycle")
            } else {
                Some("frob-foundry")
            }
        }
        "32" => Some("frob-verbs"),
        "33" | "36" | "38" | "39" | "40" | "41" => Some("frob-conformance"),
        "34" => Some("xtask"),
        "35" => Some("frob-core"),
        "37" => Some("frob-verbs"),
        _ => None,
    };

    if let Some(crate_name) = by_section {
        return crate_name.to_owned();
    }

    // Fallback: match gate code (`GATE-<CODE>-nn`) against `registries/subsystems.toml`.
    if let Some(rest) = row.id.strip_prefix("GATE-")
        && let Some((code, _)) = rest.split_once('-')
    {
        for sub in &subsystems.subsystems {
            if sub.gate_codes.iter().any(|c| c == code)
                && let Some(first_crate) = sub.crates.first()
            {
                return first_crate
                    .rsplit('/')
                    .next()
                    .unwrap_or(first_crate)
                    .to_owned();
            }
        }
    }

    "frob-conformance".to_owned()
}

fn first_milestone_of_row(row: &GateRow) -> Option<&str> {
    if row.is_kill() {
        return row.kill.decided.as_deref();
    }
    row.parts
        .iter()
        .map(|p| p.milestone.as_str())
        .min_by_key(|m| MilestoneId::parse(m).map_or(u8::MAX, |id| id as u8))
        .or(row.milestone.as_deref())
}

fn row_part_milestones(row: &GateRow) -> Vec<String> {
    let mut ms: Vec<String> = row.parts.iter().map(|p| p.milestone.clone()).collect();
    if ms.is_empty()
        && let Some(m) = &row.milestone
    {
        ms.push(m.clone());
    }
    ms
}

fn decl_part_milestones(decl: &GateDecl) -> Vec<String> {
    decl.milestone_parts
        .iter()
        .map(|entry| {
            entry
                .split_once(':')
                .map_or(entry.as_str(), |(m, _)| m)
                .trim()
                .to_owned()
        })
        .collect()
}

const fn claims_equal(decl: ClaimKind, reg: RegClaim) -> bool {
    matches!(
        (decl, reg),
        (ClaimKind::Proof, RegClaim::Proof)
            | (ClaimKind::KnownAnswer, RegClaim::KnownAnswer)
            | (ClaimKind::Parity, RegClaim::Parity)
            | (ClaimKind::Fidelity, RegClaim::Fidelity)
            | (ClaimKind::DesignComparison, RegClaim::DesignComparison)
            | (ClaimKind::Reality, RegClaim::Reality)
            | (ClaimKind::Performance, RegClaim::Performance)
    )
}

const fn kill_modes_equal(decl: DeclKillMode, reg: RegKillMode) -> bool {
    matches!(
        (decl, reg),
        (DeclKillMode::Exit, RegKillMode::Exit)
            | (
                DeclKillMode::PilotBeforeFunding,
                RegKillMode::PilotBeforeFunding
            )
            | (DeclKillMode::Standing, RegKillMode::Standing)
            | (DeclKillMode::Rolling, RegKillMode::Rolling)
    )
}

fn normalize_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_space = true;
    for ch in s.chars() {
        let c = match ch {
            '`' => continue,
            'ρ' => {
                out.push_str("rho");
                prev_space = false;
                continue;
            }
            'τ' => {
                out.push_str("tau");
                prev_space = false;
                continue;
            }
            '−' | '–' | '—' => '-',
            x if x.is_whitespace() => {
                if !prev_space {
                    out.push(' ');
                    prev_space = true;
                }
                continue;
            }
            x => x.to_ascii_lowercase(),
        };
        out.push(c);
        prev_space = false;
    }
    out.trim().trim_end_matches('.').to_owned()
}

fn texts_agree(a: &str, b: &str) -> bool {
    normalize_text(a) == normalize_text(b)
}

// ---------------------------------------------------------------------------
// Exact numeric extraction from register briefs (D0 rational comparison)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
struct BriefNumber {
    raw: String,
    values: Vec<Ratio>,
}

/// Return any numeric threshold extracted from `brief` whose exact rational value is missing
/// from `decl_numbers`.
#[must_use]
pub fn missing_brief_numbers(brief: &str, decl_numbers: &[String]) -> Vec<String> {
    let extracted = extract_brief_numbers(brief);
    if extracted.is_empty() {
        return Vec::new();
    }
    let parsed_decl: Vec<Ratio> = decl_numbers
        .iter()
        .filter_map(|s| parse_exact_ratio(s))
        .collect();
    let mut missing = Vec::new();
    for item in extracted {
        let matched = item
            .values
            .iter()
            .any(|v| parsed_decl.iter().any(|d| d == v));
        if !matched && !missing.contains(&item.raw) {
            missing.push(item.raw);
        }
    }
    missing
}

/// Parse a canonical exact decimal (`-?[0-9]+(.[0-9]+)?`) or exact fraction (`-?[0-9]+/[0-9]+`)
/// into a reduced [`Ratio`].
#[must_use]
pub fn parse_exact_ratio(raw: &str) -> Option<Ratio> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Some((n_str, d_str)) = s.split_once('/') {
        let n: i128 = n_str.parse().ok()?;
        let d: i128 = d_str.parse().ok()?;
        return Ratio::new(n, d).ok();
    }
    if let Some((int_str, frac_str)) = s.split_once('.') {
        let neg = int_str.starts_with('-');
        let abs_int = int_str.strip_prefix('-').unwrap_or(int_str);
        if abs_int.is_empty()
            || frac_str.is_empty()
            || !abs_int.bytes().all(|b| b.is_ascii_digit())
            || !frac_str.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        let scale = 10i128.checked_pow(u32::try_from(frac_str.len()).ok()?)?;
        let whole: i128 = abs_int.parse().ok()?;
        let frac: i128 = frac_str.parse().ok()?;
        let mag = whole.checked_mul(scale)?.checked_add(frac)?;
        let num = if neg { -mag } else { mag };
        return Ratio::new(num, scale).ok();
    }
    let n: i128 = s.parse().ok()?;
    Some(Ratio::from_int(n))
}

fn extract_brief_numbers(brief: &str) -> Vec<BriefNumber> {
    // 1. Remove backticked code/identifier spans (`f32`, `u64`, `g1-reduced-30`, etc.).
    let mut cleaned = String::with_capacity(brief.len());
    let mut in_ticks = false;
    for ch in brief.chars() {
        if ch == '`' {
            in_ticks = !in_ticks;
            cleaned.push(' ');
        } else if !in_ticks {
            cleaned.push(ch);
        }
    }

    // 2. Tokenize on whitespace and strip surrounding punctuation while preserving signs,
    //    superscripts, `%`, `/`, `,`, `.`, `^`, and `-`.
    let raw_tokens: Vec<&str> = cleaned.split_whitespace().collect();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < raw_tokens.len() {
        let tok = strip_token_punct(raw_tokens[i]);
        let prev = if i > 0 {
            strip_token_punct(raw_tokens[i - 1])
        } else {
            ""
        };
        let next = if i + 1 < raw_tokens.len() {
            strip_token_punct(raw_tokens[i + 1])
        } else {
            ""
        };

        // Skip hardware model numbers (`RTX 4090`, `M5 Ultra`), section numbers (`§35.4`),
        // and stage index spans (`stages 1 to 6`, `stages 7 and 8`).
        if prev.eq_ignore_ascii_case("rtx") {
            i += 1;
            continue;
        }
        if tok.eq_ignore_ascii_case("stage") || tok.eq_ignore_ascii_case("stages") {
            i += 1;
            while i < raw_tokens.len() {
                let st = strip_token_punct(raw_tokens[i]);
                if st.bytes().all(|b| b.is_ascii_digit())
                    || st.eq_ignore_ascii_case("to")
                    || st.eq_ignore_ascii_case("and")
                {
                    i += 1;
                } else {
                    break;
                }
            }
            continue;
        }
        if tok.starts_with('§') || tok.is_empty() {
            i += 1;
            continue;
        }

        // Skip identifiers/labels containing ASCII letters (e.g. M0, G2, D3, BET-09, 64-bit).
        let core = tok
            .strip_suffix("-step")
            .or_else(|| tok.strip_suffix("-steps"))
            .unwrap_or(tok);
        if core.ends_with("-bit") || core.ends_with("-bits") {
            i += 1;
            continue;
        }
        if core.chars().any(|c| c.is_ascii_alphabetic() || c == '_') {
            i += 1;
            continue;
        }

        // Skip standalone "1" or "2" inside `"one"`/`"two"`? Those are letters; numeric "1"
        // followed by a unit (`1 km`, `1 GB`) IS kept!
        let _ = next;
        if let Some(parsed) = parse_brief_token(core) {
            out.push(parsed);
        }
        i += 1;
    }
    out
}

fn strip_token_punct(tok: &str) -> &str {
    tok.trim_matches(|c: char| {
        matches!(
            c,
            '(' | ')' | '[' | ']' | '{' | '}' | ';' | ':' | ',' | '"' | '\'' | '“' | '”'
        ) || c == '.'
    })
}

fn decode_superscript_int(s: &str) -> Option<i32> {
    if s.is_empty() {
        return None;
    }
    let mut buf = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '⁻' | '-' | '−' => buf.push('-'),
            '⁰' => buf.push('0'),
            '¹' => buf.push('1'),
            '²' => buf.push('2'),
            '³' => buf.push('3'),
            '⁴' => buf.push('4'),
            '⁵' => buf.push('5'),
            '⁶' => buf.push('6'),
            '⁷' => buf.push('7'),
            '⁸' => buf.push('8'),
            '⁹' => buf.push('9'),
            _ => return None,
        }
    }
    buf.parse().ok()
}

fn pow_ratio(base: i128, exp: i32) -> Option<Ratio> {
    if exp >= 0 {
        let p = base.checked_pow(exp as u32)?;
        Some(Ratio::from_int(p))
    } else {
        let p = base.checked_pow(exp.unsigned_abs())?;
        Ratio::new(1, p).ok()
    }
}

fn parse_brief_token(tok: &str) -> Option<BriefNumber> {
    if tok.is_empty() || !tok.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }

    // Percentage: `25%`, `5%`, `0.5%`, `90%`.
    if let Some(num_part) = tok.strip_suffix('%') {
        let clean = num_part.replace(',', "");
        let raw_val = parse_exact_ratio(&clean)?;
        let den_100 = raw_val.denom().checked_mul(100)?;
        let den_i128 = i128::try_from(den_100).ok()?;
        let frac_val = Ratio::new(raw_val.numer(), den_i128).ok()?;
        return Some(BriefNumber {
            raw: tok.to_owned(),
            values: vec![raw_val, frac_val],
        });
    }

    // ASCII power notation: `2^32`, `10^9`, `10^-9`.
    if let Some((b_str, e_str)) = tok.split_once('^') {
        let base: i128 = b_str.parse().ok()?;
        let exp: i32 = e_str.replace('−', "-").parse().ok()?;
        let val = pow_ratio(base, exp)?;
        return Some(BriefNumber {
            raw: tok.to_owned(),
            values: vec![val],
        });
    }

    // Unicode superscript power notation: `10⁻⁹`, `10⁴`, `2³²`, `10¹⁰`.
    if let Some(sup_idx) = tok.find(|c: char| {
        matches!(
            c,
            '⁻' | '⁰' | '¹' | '²' | '³' | '⁴' | '⁵' | '⁶' | '⁷' | '⁸' | '⁹'
        )
    }) {
        let (b_str, sup_str) = tok.split_at(sup_idx);
        let base: i128 = b_str.parse().ok()?;
        let exp = decode_superscript_int(sup_str)?;
        let val = pow_ratio(base, exp)?;
        return Some(BriefNumber {
            raw: tok.to_owned(),
            values: vec![val],
        });
    }

    // Plain integer / thousands-comma integer / decimal / fraction.
    let clean = tok.replace(',', "").replace('−', "-");
    let val = parse_exact_ratio(&clean)?;
    Some(BriefNumber {
        raw: tok.to_owned(),
        values: vec![val],
    })
}

/// Convenience entry point running the full live-repo agreement check under `repo_root`.
pub fn check_repo_agreement(
    repo_root: &Path,
    options: &AgreementOptions,
) -> Result<AgreementReport, String> {
    let gates_path = repo_root.join("registries/gates.toml");
    let gates_bytes =
        fs::read(&gates_path).map_err(|e| format!("read {}: {e}", gates_path.display()))?;
    let register = crate::register::validate::parse_register_bytes(
        &gates_bytes,
        &gates_path.display().to_string(),
    )
    .map_err(|errs| format!("parse {}: {:?}", gates_path.display(), errs))?;

    let subsystems =
        SubsystemsRegistry::load(repo_root).map_err(|e| format!("load subsystems.toml: {e}"))?;
    let resolved = ResolvedRegistry::load(&repo_root.join(RESOLVED_DISCREPANCIES_PATH))?;
    let collected = collect_crate_gate_decls(repo_root)?;

    Ok(check_agreement(
        &register,
        &subsystems,
        &resolved,
        &collected,
        options,
    ))
}
