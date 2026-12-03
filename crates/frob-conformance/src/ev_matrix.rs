#![deny(unsafe_code)]

//! Expected-value matrix conformance lints, frozen-copy checks, kill-gate resolution,
//! git-base append-only history verification, and canonical summary writer (`NAB-17`, Appendix C.1).
//!
//! Determinism class D0; zero `unsafe`; zero stdout/stderr printing (rule L-7);
//! uses `frob_core::registry::ev_matrix` and `crate::register::parse_register_bytes`
//! (no second TOML parser).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use frob_core::canon::CanonWriter;
use frob_core::registry::ev_matrix::{
    self, EV_MATRIX_REL, EvDecision, EvMatrix, EvMatrixError, EvTable, EvTier, FamilyRow,
    HistoryEntry, extract_constructions, format_tenths, score,
};
pub use frob_core::registry::ev_matrix::{
    MOONSHOT_CAP, MOONSHOT_QUEUE_LEN, MOONSHOT_QUEUE_NOTES, QueueState, active_moonshot_count,
    milestone_index, next_entries, next_entries_with_gates, plan_time_order_and_state,
};

use crate::register::{self, Kind};

/// Workspace-relative path of the frozen 82-row kill-gate ledger fixture (`NAB-17` step 6).
pub const KILL_GATES_FIXTURE_REL: &str = "crates/frob-conformance/tests/fixtures/ev/kill_gates.tsv";
/// Workspace-relative directory holding `solid.tsv`, `frontier_moonshot.tsv`, `parked.tsv`, and `kill_gates.tsv`.
pub const EV_FIXTURES_DIR_REL: &str = "crates/frob-conformance/tests/fixtures/ev";
/// Workspace-relative path of the pinned plan-time Moonshot queue copy (`NAB-21` step 2).
pub const PLAN_TIME_QUEUE_REL: &str =
    "crates/frob-conformance/tests/data/moonshot_queue_plan_time.toml";
/// Forbidden duplicate Moonshot queue filename (`NAB-21` AC2, `N10a-02`).
pub const SECOND_QUEUE_FILENAME: &str = "moonshots.toml";
/// Environment variable name controlling `print_summary` output (`NAB-17` test plan).
pub const EV_SUMMARY_ENV: &str = "FROB_EV_SUMMARY";
/// Schema tag of the `print_summary` JSON object.
pub const EV_SUMMARY_SCHEMA: &str = "frob.ev-summary";

/// The conformance finding codes specified by `NAB-17` step 6 and `NAB-21`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EvFindingCode {
    ScoreMismatch,
    Unsorted,
    BelowTwoUnjustified,
    CarriedChangedSilently,
    ConstructionMissing,
    KillGateUnknown,
    RejectedWithoutReason,
    ParkedWithoutReopen,
    TierTableMismatch,
    QueueMismatch,
    QueueUnrecordedChange,
    QueueSecondCopy,
    QueueMissingFallback,
    HistoryEdited,
    HistoryWithoutEvidence,
}

impl EvFindingCode {
    pub const ALL: [Self; 15] = [
        Self::ScoreMismatch,
        Self::Unsorted,
        Self::BelowTwoUnjustified,
        Self::CarriedChangedSilently,
        Self::ConstructionMissing,
        Self::KillGateUnknown,
        Self::RejectedWithoutReason,
        Self::ParkedWithoutReopen,
        Self::TierTableMismatch,
        Self::QueueMismatch,
        Self::QueueUnrecordedChange,
        Self::QueueSecondCopy,
        Self::QueueMissingFallback,
        Self::HistoryEdited,
        Self::HistoryWithoutEvidence,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ScoreMismatch => "ev.score-mismatch",
            Self::Unsorted => "ev.unsorted",
            Self::BelowTwoUnjustified => "ev.below-two-unjustified",
            Self::CarriedChangedSilently => "ev.carried-changed-silently",
            Self::ConstructionMissing => "ev.construction-missing",
            Self::KillGateUnknown => "ev.kill-gate-unknown",
            Self::RejectedWithoutReason => "ev.rejected-without-reason",
            Self::ParkedWithoutReopen => "ev.parked-without-reopen",
            Self::TierTableMismatch => "ev.tier-table-mismatch",
            Self::QueueMismatch => "ev.queue-mismatch",
            Self::QueueUnrecordedChange => "ev.queue-unrecorded-change",
            Self::QueueSecondCopy => "ev.queue-second-copy",
            Self::QueueMissingFallback => "ev.queue-missing-fallback",
            Self::HistoryEdited => "ev.history-edited",
            Self::HistoryWithoutEvidence => "ev.history-without-evidence",
        }
    }
}

impl fmt::Display for EvFindingCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One lint finding emitted against `registries/ev_matrix.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvFinding {
    pub code: EvFindingCode,
    pub subject: String,
    pub message: String,
}

impl fmt::Display for EvFinding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}] {}: {}", self.code, self.subject, self.message)
    }
}

/// Recorded skip categories for partial-tree staging (`NAB-17` step 6, `NAB-21` Round-4 note #1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EvSkipKind {
    /// A construction `C-16..C-40` is unnamed while one or more of the three tables is still empty.
    ConstructionTableEmpty,
    /// A frozen kill gate is not yet in `registries/gates.toml`, and its ledger group's milestone exit does not yet exist.
    KillGateLedgerPending,
    /// `[[moonshot_queue]]` is still empty so a row's non-empty `queue` list cannot yet be cross-checked.
    QueueNotLanded,
    /// The `parked` table (`NAB-20`) is still empty so `MQ-21`'s reference to `EV-P35` cannot yet be cross-checked.
    ParkedTableNotLanded,
}

impl EvSkipKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ConstructionTableEmpty => "ev.skip.construction-table-empty",
            Self::KillGateLedgerPending => "ev.skip.kill-gate-ledger-pending",
            Self::QueueNotLanded => "ev.skip.queue-not-landed",
            Self::ParkedTableNotLanded => "ev.skip.parked-table-not-landed",
        }
    }
}

/// One recorded skip explaining why a check deferred while later tables/ledgers have not landed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvSkip {
    pub kind: EvSkipKind,
    pub subject: String,
    pub detail: String,
}

impl fmt::Display for EvSkip {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "[{}] {}: {}",
            self.kind.as_str(),
            self.subject,
            self.detail
        )
    }
}

/// One row of the frozen plan-time copy (`solid.tsv`, `frontier_moonshot.tsv`, `parked.tsv`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrozenRow {
    pub table: EvTable,
    pub id: String,
    pub family: String,
    pub where_col: String,
    pub impact: u8,
    pub confidence: u8,
    pub effort: u8,
    pub score: String,
    pub decision_text: String,
}

/// One row of `tests/fixtures/ev/kill_gates.tsv`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrozenKillGate {
    pub id: String,
    pub ledger_group: String,
    pub milestone: String,
}

/// Per-table integer counts in [`EvSummary`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TableCounts {
    pub solid: usize,
    pub frontier_moonshot: usize,
    pub parked: usize,
}

impl TableCounts {
    fn increment(&mut self, table: EvTable) {
        match table {
            EvTable::Solid => self.solid += 1,
            EvTable::FrontierMoonshot => self.frontier_moonshot += 1,
            EvTable::Parked => self.parked += 1,
        }
    }
}

/// Summary object written by `print_summary` when `FROB_EV_SUMMARY` is set (`NAB-17` test plan).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvSummary {
    pub families: TableCounts,
    pub score_mismatches: usize,
    pub unsorted: usize,
    pub below_two: TableCounts,
    /// Number of constructions in `C-01..=C-40` not named in any family's `where`.
    pub constructions_missing: usize,
    /// Number of distinct kill gates named across `[[family]]` and `[[moonshot_queue]]`.
    pub kill_gates_named: usize,
    /// Number of distinct named kill gates that failed with `ev.kill-gate-unknown`.
    pub kill_gates_unresolved: usize,
    /// Number of distinct named kill gates deferred via `KillGateLedgerPending` skip.
    pub kill_gates_skipped: usize,
    /// Number of `[[moonshot_queue]]` records.
    pub queue_items: usize,
}

impl EvSummary {
    /// Encode as canonical JSON (`schema = "frob.ev-summary"`).
    pub fn to_canonical_json(&self) -> Result<String, String> {
        let mut w = CanonWriter::with_capacity(512);
        w.value()
            .map_err(|e| format!("canon writer init failed: {e}"))?
            .object(|obj| {
                obj.member("below_two", |v| {
                    v.object(|sub| {
                        sub.int53("frontier-moonshot", self.below_two.frontier_moonshot as i64)?;
                        sub.int53("parked", self.below_two.parked as i64)?;
                        sub.int53("solid", self.below_two.solid as i64)
                    })
                })?;
                obj.int53("constructions_missing", self.constructions_missing as i64)?;
                obj.member("families", |v| {
                    v.object(|sub| {
                        sub.int53("frontier-moonshot", self.families.frontier_moonshot as i64)?;
                        sub.int53("parked", self.families.parked as i64)?;
                        sub.int53("solid", self.families.solid as i64)
                    })
                })?;
                obj.int53("kill_gates_named", self.kill_gates_named as i64)?;
                obj.int53("kill_gates_skipped", self.kill_gates_skipped as i64)?;
                obj.int53("kill_gates_unresolved", self.kill_gates_unresolved as i64)?;
                obj.int53("queue_items", self.queue_items as i64)?;
                obj.str("schema", EV_SUMMARY_SCHEMA)?;
                obj.int53("score_mismatches", self.score_mismatches as i64)?;
                obj.int53("unsorted", self.unsorted as i64)
            })
            .map_err(|e| format!("canon write failed: {e}"))?;
        let bytes = w
            .finish()
            .map_err(|e| format!("canon finish failed: {e}"))?;
        Ok(bytes.as_str().to_owned())
    }
}

/// Complete output of running the EV matrix lint suite.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvLintReport {
    pub findings: Vec<EvFinding>,
    pub skips: Vec<EvSkip>,
    pub summary: EvSummary,
}

impl EvLintReport {
    #[must_use]
    pub fn is_clean(&self) -> bool {
        self.findings.is_empty()
    }

    #[must_use]
    pub fn has_finding(&self, code: EvFindingCode) -> bool {
        self.findings.iter().any(|f| f.code == code)
    }

    #[must_use]
    pub fn has_skip(&self, kind: EvSkipKind) -> bool {
        self.skips.iter().any(|s| s.kind == kind)
    }
}

/// External context supplied to [`lint_matrix`].
#[derive(Debug, Clone, Default)]
pub struct EvLintContext {
    /// Kill-gate IDs currently present in `registries/gates.toml`.
    pub known_kill_gates: BTreeSet<String>,
    /// Frozen plan-time kill gates keyed by ID (from `tests/fixtures/ev/kill_gates.tsv`).
    pub frozen_kill_gates: BTreeMap<String, FrozenKillGate>,
    /// Milestones whose exit record (`docs/delivery/exits/M<n>/EXIT.md`) exists.
    pub exited_milestones: BTreeSet<String>,
    /// Frozen plan-time table rows keyed by family ID (from `solid.tsv`, `frontier_moonshot.tsv`, `parked.tsv`).
    pub frozen_rows: BTreeMap<String, FrozenRow>,
    /// Optional base EV matrix (`HEAD` when dirty, `HEAD~1` when clean) for `ev.history-edited`.
    pub base_matrix: Option<EvMatrix>,
    /// Repo-relative paths of any forbidden `moonshots.toml` files found (`ev.queue-second-copy`).
    pub second_queue_copies: Vec<String>,
    /// Optional plan-time `(order, state)` baseline loaded from `moonshot_queue_plan_time.toml`.
    /// When empty for a given ID, falls back to [`plan_time_order_and_state`].
    pub plan_time_queue: BTreeMap<String, (u32, QueueState)>,
}

/// Result of attempting to load the base revision of `registries/ev_matrix.toml` from git.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EvGitBase {
    Present(EvMatrix),
    AbsentAtBase { base_rev: String },
    NotGitRepo,
}

/// Parse a frozen plan-time TSV table (`solid.tsv`, `frontier_moonshot.tsv`, `parked.tsv`).
///
/// Format: 8 tab-separated columns `id\tfamily\twhere\timpact\tconfidence\teffort\tscore\tdecision_text`.
/// Blank lines and `#` comment lines are ignored.
pub fn parse_frozen_table_tsv(
    src: &str,
    table: EvTable,
    path: &str,
) -> Result<Vec<FrozenRow>, String> {
    let mut rows = Vec::new();
    for (idx, raw_line) in src.lines().enumerate() {
        let line = raw_line.trim_end_matches('\r');
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() != 8 {
            return Err(format!(
                "{path}:{}: expected 8 tab-separated columns, got {}",
                idx + 1,
                cols.len()
            ));
        }
        let impact: u8 = cols[3]
            .trim()
            .parse()
            .map_err(|e| format!("{path}:{}: invalid impact `{}`: {e}", idx + 1, cols[3]))?;
        let confidence: u8 = cols[4]
            .trim()
            .parse()
            .map_err(|e| format!("{path}:{}: invalid confidence `{}`: {e}", idx + 1, cols[4]))?;
        let effort: u8 = cols[5]
            .trim()
            .parse()
            .map_err(|e| format!("{path}:{}: invalid effort `{}`: {e}", idx + 1, cols[5]))?;
        rows.push(FrozenRow {
            table,
            id: cols[0].trim().to_owned(),
            family: cols[1].trim().to_owned(),
            where_col: cols[2].trim().to_owned(),
            impact,
            confidence,
            effort,
            score: cols[6].trim().to_owned(),
            decision_text: cols[7].trim().to_owned(),
        });
    }
    Ok(rows)
}

/// Parse the frozen kill-gate ledger table (`tests/fixtures/ev/kill_gates.tsv`).
///
/// Format: 3 tab-separated columns `kill_gate_id\tledger_group\tmilestone`.
pub fn parse_kill_gates_tsv(
    src: &str,
    path: &str,
) -> Result<BTreeMap<String, FrozenKillGate>, String> {
    let mut map = BTreeMap::new();
    for (idx, raw_line) in src.lines().enumerate() {
        let line = raw_line.trim_end_matches('\r');
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() != 3 {
            return Err(format!(
                "{path}:{}: expected 3 tab-separated columns (id, group, milestone), got {}",
                idx + 1,
                cols.len()
            ));
        }
        let id = cols[0].trim().to_owned();
        let ledger_group = cols[1].trim().to_owned();
        let milestone = cols[2].trim().to_owned();
        if id.is_empty() || ledger_group.is_empty() || milestone.is_empty() {
            return Err(format!(
                "{path}:{}: empty column in kill_gates.tsv",
                idx + 1
            ));
        }
        if map
            .insert(
                id.clone(),
                FrozenKillGate {
                    id: id.clone(),
                    ledger_group,
                    milestone,
                },
            )
            .is_some()
        {
            return Err(format!("{path}:{}: duplicate kill gate `{id}`", idx + 1));
        }
    }
    Ok(map)
}

/// Load known kill-gate IDs from `registries/gates.toml` using the canonical register parser.
pub fn load_known_kill_gates(repo_root: &Path) -> Result<BTreeSet<String>, String> {
    let gates_path = repo_root.join("registries/gates.toml");
    let bytes = fs::read(&gates_path)
        .map_err(|e| format!("failed to read {}: {e}", gates_path.display()))?;
    let path_str = gates_path.display().to_string();
    let reg = register::parse_register_bytes(&bytes, &path_str)
        .map_err(|e| format!("failed to parse {}: {e:?}", gates_path.display()))?;
    let mut ids = BTreeSet::new();
    for row in &reg.gates {
        if row.kind == Some(Kind::Kill) {
            ids.insert(row.id.clone());
        }
    }
    Ok(ids)
}

/// Detect which milestones `M0`..`M8` currently have an exit record `docs/delivery/exits/M<n>/EXIT.md`.
#[must_use]
pub fn detect_exited_milestones(repo_root: &Path) -> BTreeSet<String> {
    let mut exited = BTreeSet::new();
    for n in 0..=8u8 {
        let m = format!("M{n}");
        if repo_root
            .join(format!("docs/delivery/exits/{m}/EXIT.md"))
            .is_file()
        {
            exited.insert(m);
        }
    }
    exited
}

/// Load the comparison base of `rel_path` from git (`N00-03` rule: `HEAD` when the working tree
/// differs from `HEAD`, otherwise `HEAD~1`).
pub fn load_base_from_git(repo_root: &Path, rel_path: &str) -> Result<EvGitBase, String> {
    let inside = Command::new("git")
        .current_dir(repo_root)
        .args(["--no-optional-locks", "rev-parse", "--is-inside-work-tree"])
        .output();
    let Ok(inside) = inside else {
        return Ok(EvGitBase::NotGitRepo);
    };
    if !inside.status.success() || String::from_utf8_lossy(&inside.stdout).trim() != "true" {
        return Ok(EvGitBase::NotGitRepo);
    }

    let status = Command::new("git")
        .current_dir(repo_root)
        .args([
            "--no-optional-locks",
            "status",
            "--porcelain",
            "--",
            rel_path,
        ])
        .output()
        .map_err(|e| format!("git status spawn failed: {e}"))?;
    if !status.status.success() {
        return Err(format!(
            "git status failed: {}",
            String::from_utf8_lossy(&status.stderr).trim()
        ));
    }
    let dirty = !String::from_utf8_lossy(&status.stdout).trim().is_empty();
    let base_rev = if dirty { "HEAD" } else { "HEAD~1" };

    let verify = Command::new("git")
        .current_dir(repo_root)
        .args([
            "--no-optional-locks",
            "rev-parse",
            "--verify",
            "--quiet",
            base_rev,
        ])
        .output()
        .map_err(|e| format!("git rev-parse {base_rev} failed: {e}"))?;
    if !verify.status.success() {
        return Ok(EvGitBase::AbsentAtBase {
            base_rev: base_rev.to_owned(),
        });
    }

    let spec = format!("{base_rev}:{rel_path}");
    let show = Command::new("git")
        .current_dir(repo_root)
        .args(["--no-optional-locks", "show", &spec])
        .output()
        .map_err(|e| format!("git show {spec} failed: {e}"))?;
    if !show.status.success() {
        return Ok(EvGitBase::AbsentAtBase {
            base_rev: base_rev.to_owned(),
        });
    }
    let text = String::from_utf8(show.stdout)
        .map_err(|e| format!("git show {spec} produced non-UTF-8: {e}"))?;
    let parsed = ev_matrix::parse_raw_str(&text, &spec)
        .map_err(|e| format!("base EV matrix `{spec}` failed to parse: {e}"))?;
    Ok(EvGitBase::Present(parsed))
}

/// Walk `repo_root` deterministically and return sorted repo-relative POSIX paths
/// of any file named `moonshots.toml` (`NAB-21` AC2: `ev.queue-second-copy`).
///
/// Skips `.git`, `target`, `.beads`, `.cargo`, and `node_modules`.
pub fn find_second_queue_copies(repo_root: &Path) -> Result<Vec<String>, String> {
    let mut found = Vec::new();
    walk_for_second_queue(repo_root, repo_root, &mut found)?;
    found.sort();
    Ok(found)
}

fn walk_for_second_queue(
    repo_root: &Path,
    dir: &Path,
    found: &mut Vec<String>,
) -> Result<(), String> {
    let rd = fs::read_dir(dir)
        .map_err(|e| format!("failed to read directory {}: {e}", dir.display()))?;
    let mut entries: Vec<PathBuf> = Vec::new();
    for entry in rd {
        let entry = entry.map_err(|e| format!("failed to iterate {}: {e}", dir.display()))?;
        entries.push(entry.path());
    }
    entries.sort();

    for path in entries {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let meta = fs::symlink_metadata(&path)
            .map_err(|e| format!("failed to stat {}: {e}", path.display()))?;
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            if matches!(
                name,
                ".git" | "target" | ".beads" | ".cargo" | "node_modules"
            ) || name.starts_with(".rch")
            {
                continue;
            }
            walk_for_second_queue(repo_root, &path, found)?;
        } else if meta.is_file() && name == SECOND_QUEUE_FILENAME {
            let rel = path
                .strip_prefix(repo_root)
                .unwrap_or(&path)
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            found.push(rel);
        }
    }
    Ok(())
}

/// Build an [`EvLintContext`] from a live repository tree (or scratch tree copy).
pub fn load_context_from_repo(repo_root: &Path) -> Result<EvLintContext, String> {
    let known_kill_gates = load_known_kill_gates(repo_root)?;
    let kg_path = repo_root.join(KILL_GATES_FIXTURE_REL);
    let frozen_kill_gates = if kg_path.is_file() {
        let src = fs::read_to_string(&kg_path)
            .map_err(|e| format!("failed to read {}: {e}", kg_path.display()))?;
        parse_kill_gates_tsv(&src, &kg_path.display().to_string())?
    } else {
        BTreeMap::new()
    };
    let exited_milestones = detect_exited_milestones(repo_root);

    let fixtures_dir = repo_root.join(EV_FIXTURES_DIR_REL);
    let mut frozen_rows = BTreeMap::new();
    for (file, table) in [
        ("solid.tsv", EvTable::Solid),
        ("frontier_moonshot.tsv", EvTable::FrontierMoonshot),
        ("parked.tsv", EvTable::Parked),
    ] {
        let p = fixtures_dir.join(file);
        if p.is_file() {
            let src = fs::read_to_string(&p)
                .map_err(|e| format!("failed to read {}: {e}", p.display()))?;
            for row in parse_frozen_table_tsv(&src, table, &p.display().to_string())? {
                frozen_rows.insert(row.id.clone(), row);
            }
        }
    }

    let base_matrix = match load_base_from_git(repo_root, EV_MATRIX_REL)? {
        EvGitBase::Present(m) => Some(m),
        EvGitBase::AbsentAtBase { .. } | EvGitBase::NotGitRepo => None,
    };

    let second_queue_copies = find_second_queue_copies(repo_root)?;

    let mut plan_time_queue = BTreeMap::new();
    let pt_path = repo_root.join(PLAN_TIME_QUEUE_REL);
    if pt_path.is_file() {
        let pt_mat = ev_matrix::load(&pt_path)
            .map_err(|e| format!("failed to load {}: {e}", pt_path.display()))?;
        for q in pt_mat.moonshot_queue {
            plan_time_queue.insert(q.id, (q.order, q.state));
        }
    }

    Ok(EvLintContext {
        known_kill_gates,
        frozen_kill_gates,
        exited_milestones,
        frozen_rows,
        base_matrix,
        second_queue_copies,
        plan_time_queue,
    })
}

/// Load `registries/ev_matrix.toml` (via `parse_raw_str`) and run all twelve lints against `repo_root`.
pub fn lint_repo(repo_root: &Path) -> Result<EvLintReport, String> {
    let reg_path = repo_root.join(EV_MATRIX_REL);
    let src = fs::read_to_string(&reg_path)
        .map_err(|e| format!("failed to read {}: {e}", reg_path.display()))?;
    let matrix = ev_matrix::parse_raw_str(&src, &reg_path.display().to_string())
        .map_err(|e| e.to_string())?;
    let ctx = load_context_from_repo(repo_root)?;
    Ok(lint_matrix(&matrix, &ctx))
}

/// Parse `src` with `parse_raw_str` and run all twelve lints under `ctx`.
pub fn lint_str(src: &str, path: &str, ctx: &EvLintContext) -> Result<EvLintReport, EvMatrixError> {
    let matrix = ev_matrix::parse_raw_str(src, path)?;
    Ok(lint_matrix(&matrix, ctx))
}

/// Run all twelve `NAB-17` lint rules and compute [`EvSummary`] on a parsed [`EvMatrix`].
#[must_use]
pub fn lint_matrix(matrix: &EvMatrix, ctx: &EvLintContext) -> EvLintReport {
    let mut findings = Vec::new();
    let mut skips = Vec::new();

    let mut families_counts = TableCounts::default();
    let mut below_two_counts = TableCounts::default();
    let mut score_mismatches = 0usize;
    let mut unsorted = 0usize;
    let mut named_constructions: BTreeSet<u8> = BTreeSet::new();
    let mut named_kill_gates: BTreeSet<String> = BTreeSet::new();

    // Per-row checks.
    for row in &matrix.families {
        families_counts.increment(row.table);
        if row.is_below_two() {
            below_two_counts.increment(row.table);
        }
        named_constructions.extend(extract_constructions(&row.where_refs));
        for kg in &row.kill_gates {
            named_kill_gates.insert(kg.clone());
        }

        // 1. ev.score-mismatch (row + non-unchanged history entries)
        let expected_score = row.derived_score();
        if row.score != expected_score {
            score_mismatches += 1;
            findings.push(EvFinding {
                code: EvFindingCode::ScoreMismatch,
                subject: row.id.clone(),
                message: format!(
                    "printed score `{}` differs from derived `{expected_score}` for ({}, {}, {})",
                    row.score, row.impact, row.confidence, row.effort
                ),
            });
        }
        for (hidx, h) in row.history.iter().enumerate() {
            if !h.unchanged
                && h.impact > 0
                && h.confidence > 0
                && h.effort > 0
                && !h.score.is_empty()
                && let Ok(exp_h) = score(h.impact, h.confidence, h.effort)
                && h.score != exp_h
            {
                score_mismatches += 1;
                findings.push(EvFinding {
                    code: EvFindingCode::ScoreMismatch,
                    subject: format!("{}.history[{hidx}]", row.id),
                    message: format!(
                        "history score `{}` differs from derived `{exp_h}` for ({}, {}, {})",
                        h.score, h.impact, h.confidence, h.effort
                    ),
                });
            }

            // 12. ev.history-without-evidence
            if !h.has_valid_evidence() {
                findings.push(EvFinding {
                    code: EvFindingCode::HistoryWithoutEvidence,
                    subject: format!("{}.history[{hidx}]", row.id),
                    message: format!(
                        "history entry at exit `{}` has neither non-empty `evidence` nor `unchanged = true` with non-empty `looked_at`",
                        h.exit
                    ),
                });
            }
        }

        // 3. ev.below-two-unjustified (Rule 1)
        if matches!(row.table, EvTable::Solid | EvTable::FrontierMoonshot) && row.is_below_two() {
            let justified = row.tiers.contains(&EvTier::M) || !row.needed_by.trim().is_empty();
            if !justified {
                findings.push(EvFinding {
                    code: EvFindingCode::BelowTwoUnjustified,
                    subject: row.id.clone(),
                    message: format!(
                        "table `{}` row scores {} (< 2.0) without tier `M` or non-empty `needed_by`",
                        row.table, expected_score
                    ),
                });
            }
        }

        // 4. ev.carried-changed-silently (Rule 2 against frozen plan-time copy)
        if let Some(frozen) = ctx.frozen_rows.get(&row.id) {
            check_frozen_copy(row, frozen, &mut findings);
        }

        // 7. ev.rejected-without-reason
        if row.decision == EvDecision::Rejected
            && row.killed_idea.is_empty()
            && row.reason.trim().is_empty()
        {
            findings.push(EvFinding {
                code: EvFindingCode::RejectedWithoutReason,
                subject: row.id.clone(),
                message: "rejected row carries neither `killed_idea` nor a non-empty `reason`"
                    .to_owned(),
            });
        }

        // 8. ev.parked-without-reopen
        if matches!(row.decision, EvDecision::Parked | EvDecision::Deferred)
            && row.reopen_on.trim().is_empty()
        {
            findings.push(EvFinding {
                code: EvFindingCode::ParkedWithoutReopen,
                subject: row.id.clone(),
                message: format!(
                    "{} row has empty `reopen_on` reopening evidence",
                    row.decision
                ),
            });
        }

        // 9. ev.tier-table-mismatch (Rule 3)
        check_tier_table(row, &mut findings);
    }

    // Collect kill gates named in [[moonshot_queue]] too.
    for q in &matrix.moonshot_queue {
        if !q.kill_gate.is_empty() {
            named_kill_gates.insert(q.kill_gate.clone());
        }
    }

    // 2. ev.unsorted (descending by derived score within each table)
    for table in EvTable::ALL {
        let mut prev: Option<(&str, u16)> = None;
        for row in matrix.families_in_table(table) {
            let cur = row.derived_score_tenths();
            if let Some((prev_id, prev_t)) = prev
                && cur > prev_t
            {
                unsorted += 1;
                findings.push(EvFinding {
                    code: EvFindingCode::Unsorted,
                    subject: row.id.clone(),
                    message: format!(
                        "table `{table}` is unsorted: `{prev_id}` ({}) precedes `{}` ({})",
                        format_tenths(prev_t),
                        row.id,
                        format_tenths(cur)
                    ),
                });
            }
            prev = Some((&row.id, cur));
        }
    }

    // 5. ev.construction-missing (Rule 3: C-16..=C-40 lint; C-01..=C-40 summary count)
    let mut empty_tables: Vec<&str> = Vec::new();
    if families_counts.solid == 0 {
        empty_tables.push(EvTable::Solid.as_str());
    }
    if families_counts.frontier_moonshot == 0 {
        empty_tables.push(EvTable::FrontierMoonshot.as_str());
    }
    if families_counts.parked == 0 {
        empty_tables.push(EvTable::Parked.as_str());
    }
    for c in 16..=40u8 {
        if !named_constructions.contains(&c) {
            let cid = format!("C-{c:02}");
            if empty_tables.is_empty() {
                findings.push(EvFinding {
                    code: EvFindingCode::ConstructionMissing,
                    subject: cid.clone(),
                    message: format!("construction `{cid}` does not appear in any row's `where`"),
                });
            } else {
                skips.push(EvSkip {
                    kind: EvSkipKind::ConstructionTableEmpty,
                    subject: cid,
                    detail: format!("tables still empty: {}", empty_tables.join(", ")),
                });
            }
        }
    }
    let constructions_missing = (1..=40u8)
        .filter(|c| !named_constructions.contains(c))
        .count();

    // 6. ev.kill-gate-unknown (with frozen kill_gates.tsv skip rule)
    let mut kill_gates_unresolved = 0usize;
    let mut kill_gates_skipped = 0usize;
    for kg in &named_kill_gates {
        if ctx.known_kill_gates.contains(kg) {
            continue;
        }
        if let Some(frozen) = ctx.frozen_kill_gates.get(kg) {
            if !ctx.exited_milestones.contains(&frozen.milestone) {
                kill_gates_skipped += 1;
                skips.push(EvSkip {
                    kind: EvSkipKind::KillGateLedgerPending,
                    subject: kg.clone(),
                    detail: format!(
                        "ledger group `{}` ({}) has not yet exited",
                        frozen.ledger_group, frozen.milestone
                    ),
                });
            } else {
                kill_gates_unresolved += 1;
                findings.push(EvFinding {
                    code: EvFindingCode::KillGateUnknown,
                    subject: kg.clone(),
                    message: format!(
                        "kill gate `{kg}` is absent from registries/gates.toml after `{}` exit (ledger group `{}`)",
                        frozen.milestone, frozen.ledger_group
                    ),
                });
            }
        } else {
            kill_gates_unresolved += 1;
            findings.push(EvFinding {
                code: EvFindingCode::KillGateUnknown,
                subject: kg.clone(),
                message: format!(
                    "kill gate `{kg}` is in neither registries/gates.toml nor the frozen kill_gates.tsv list"
                ),
            });
        }
    }

    // 10. ev.queue-mismatch, ev.queue-unrecorded-change, ev.queue-second-copy, ev.queue-missing-fallback
    check_queue(matrix, families_counts, ctx, &mut findings, &mut skips);

    // 11. ev.history-edited (append-only relative to base)
    if let Some(base) = &ctx.base_matrix {
        check_history_append_only(matrix, base, &mut findings);
    }

    let summary = EvSummary {
        families: families_counts,
        score_mismatches,
        unsorted,
        below_two: below_two_counts,
        constructions_missing,
        kill_gates_named: named_kill_gates.len(),
        kill_gates_unresolved,
        kill_gates_skipped,
        queue_items: matrix.moonshot_queue.len(),
    };

    EvLintReport {
        findings,
        skips,
        summary,
    }
}

fn check_frozen_copy(row: &FamilyRow, frozen: &FrozenRow, findings: &mut Vec<EvFinding>) {
    // Latest changing history entry carrying valid non-empty evidence unlocks frozen copy.
    let has_evidence_change = row
        .history
        .iter()
        .any(|h| !h.unchanged && h.has_valid_evidence());

    // Effective factors come from the last evidence-backed changing entry that records factors.
    let last_factor_change: Option<&HistoryEntry> = row.history.iter().rev().find(|h| {
        !h.unchanged && h.has_valid_evidence() && h.impact > 0 && h.confidence > 0 && h.effort > 0
    });

    let (expected_i, expected_c, expected_e) = match last_factor_change {
        Some(h) => (h.impact, h.confidence, h.effort),
        None => (frozen.impact, frozen.confidence, frozen.effort),
    };

    if (row.impact, row.confidence, row.effort) != (expected_i, expected_c, expected_e) {
        findings.push(EvFinding {
            code: EvFindingCode::CarriedChangedSilently,
            subject: row.id.clone(),
            message: format!(
                "factors ({}, {}, {}) differ from expected ({expected_i}, {expected_c}, {expected_e}) without a matching history entry carrying evidence",
                row.impact, row.confidence, row.effort
            ),
        });
    }

    // Decision text check: exact match when no evidence-backed history change exists;
    // with history, may differ only by an appended `"fell back to …"` clause.
    if row.decision_text != frozen.decision_text {
        let allowed_fallback = has_evidence_change
            && is_allowed_fallback_extension(&frozen.decision_text, &row.decision_text);
        if !allowed_fallback {
            findings.push(EvFinding {
                code: EvFindingCode::CarriedChangedSilently,
                subject: row.id.clone(),
                message: format!(
                    "decision_text `{}` differs from frozen copy `{}` without an evidence-backed fallback suffix",
                    row.decision_text, frozen.decision_text
                ),
            });
        }
    }

    // Table placement check: must match frozen table unless an evidence-backed history `move` relocated it.
    let moved_to: Option<EvTable> = row
        .history
        .iter()
        .rev()
        .filter(|h| !h.unchanged && h.has_valid_evidence())
        .find_map(|h| h.parsed_move().ok().flatten().map(|(_from, to)| to));
    let expected_table = moved_to.unwrap_or(frozen.table);
    if row.table != expected_table {
        findings.push(EvFinding {
            code: EvFindingCode::CarriedChangedSilently,
            subject: row.id.clone(),
            message: format!(
                "row sits in table `{}` but expected `{expected_table}` from frozen copy/history moves",
                row.table
            ),
        });
    }
}

fn is_allowed_fallback_extension(base_text: &str, current_text: &str) -> bool {
    let Some(rest) = current_text.strip_prefix(base_text) else {
        return false;
    };
    let trimmed = rest.trim_start_matches([';', ',', '.', ' ', '—', '-', '(']);
    let prefix_len = "fell back to ".len();
    if trimmed.len() <= prefix_len {
        return false;
    }
    let Some((head, tail)) = trimmed.split_at_checked(prefix_len) else {
        return false;
    };
    head.eq_ignore_ascii_case("fell back to ") && !tail.trim_matches([')', ' ']).is_empty()
}

fn check_tier_table(row: &FamilyRow, findings: &mut Vec<EvFinding>) {
    match row.table {
        EvTable::Solid => {
            if row.tiers.first() != Some(&EvTier::S) {
                findings.push(EvFinding {
                    code: EvFindingCode::TierTableMismatch,
                    subject: row.id.clone(),
                    message: format!(
                        "row in table `solid` must have leading tier `S`, got `{:?}`",
                        row.tiers
                    ),
                });
            }
            if row.decision != EvDecision::Adopted {
                findings.push(EvFinding {
                    code: EvFindingCode::TierTableMismatch,
                    subject: row.id.clone(),
                    message: format!(
                        "row in table `solid` must have decision `adopted`, got `{}`",
                        row.decision
                    ),
                });
            }
        }
        EvTable::FrontierMoonshot => {
            if !matches!(row.tiers.first(), Some(EvTier::F | EvTier::M)) {
                findings.push(EvFinding {
                    code: EvFindingCode::TierTableMismatch,
                    subject: row.id.clone(),
                    message: format!(
                        "row in table `frontier-moonshot` must have leading tier `F` or `M`, got `{:?}`",
                        row.tiers
                    ),
                });
            }
            if !matches!(row.decision, EvDecision::Adopted | EvDecision::Admitted) {
                findings.push(EvFinding {
                    code: EvFindingCode::TierTableMismatch,
                    subject: row.id.clone(),
                    message: format!(
                        "row in table `frontier-moonshot` must have decision `adopted` or `admitted`, got `{}`",
                        row.decision
                    ),
                });
            }
        }
        EvTable::Parked => {
            if matches!(row.decision, EvDecision::Adopted | EvDecision::Admitted) {
                findings.push(EvFinding {
                    code: EvFindingCode::TierTableMismatch,
                    subject: row.id.clone(),
                    message: format!(
                        "row in table `parked` cannot have decision `{}`",
                        row.decision
                    ),
                });
            }
        }
    }
}

fn contains_word_queued(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let needle = b"queued";
    let mut pos = 0;
    while pos + needle.len() <= bytes.len() {
        if &bytes[pos..pos + needle.len()] == needle {
            let before_ok = pos == 0 || !bytes[pos - 1].is_ascii_alphanumeric();
            let after_ok = pos + needle.len() == bytes.len()
                || !bytes[pos + needle.len()].is_ascii_alphanumeric();
            if before_ok && after_ok {
                return true;
            }
        }
        pos += 1;
    }
    false
}

fn check_queue(
    matrix: &EvMatrix,
    families_counts: TableCounts,
    ctx: &EvLintContext,
    findings: &mut Vec<EvFinding>,
    skips: &mut Vec<EvSkip>,
) {
    // Second-copy check (`NAB-21` AC2): no file named `moonshots.toml` may exist anywhere in the repo.
    for rel_path in &ctx.second_queue_copies {
        findings.push(EvFinding {
            code: EvFindingCode::QueueSecondCopy,
            subject: rel_path.clone(),
            message: format!(
                "forbidden second copy of Moonshot queue at `{rel_path}`; the queue lives solely in `{EV_MATRIX_REL}`"
            ),
        });
    }

    // Rule part 1: an admitted row or a row whose decision_text says "queued" must have non-empty `queue`,
    // even before [[moonshot_queue]] lands.
    for row in &matrix.families {
        let expects_queue =
            row.decision == EvDecision::Admitted || contains_word_queued(&row.decision_text);
        if expects_queue && row.queue.is_empty() {
            findings.push(EvFinding {
                code: EvFindingCode::QueueMismatch,
                subject: row.id.clone(),
                message: "row is `admitted` or decision_text says \"queued\" but `queue` is empty"
                    .to_owned(),
            });
        }
    }

    // If no [[moonshot_queue]] records have landed yet, record skips for rows that list queue IDs.
    if matrix.moonshot_queue.is_empty() {
        for row in &matrix.families {
            if !row.queue.is_empty() {
                skips.push(EvSkip {
                    kind: EvSkipKind::QueueNotLanded,
                    subject: row.id.clone(),
                    detail: format!(
                        "[[moonshot_queue]] has no records yet; deferred lookup of {}",
                        row.queue.join(", ")
                    ),
                });
            }
        }
        return;
    }

    // Per-queue-item checks (`NAB-21` AC1, AC3, AC5).
    let mut seen_orders: BTreeSet<u32> = BTreeSet::new();
    for q in &matrix.moonshot_queue {
        if !seen_orders.insert(q.order) {
            findings.push(EvFinding {
                code: EvFindingCode::QueueMismatch,
                subject: q.id.clone(),
                message: format!("duplicate moonshot_queue `order` value {}", q.order),
            });
        }
        if q.kill_gate.is_empty() && q.fallback.trim().is_empty() {
            findings.push(EvFinding {
                code: EvFindingCode::QueueMissingFallback,
                subject: q.id.clone(),
                message: "queue item carries neither `kill_gate` nor a non-empty `fallback`"
                    .to_owned(),
            });
        }
        let baseline = ctx
            .plan_time_queue
            .get(&q.id)
            .copied()
            .or_else(|| plan_time_order_and_state(&q.id));
        if let Some((pt_order, pt_state)) = baseline
            && (q.order != pt_order || q.state != pt_state)
            && q.adr.trim().is_empty()
        {
            findings.push(EvFinding {
                code: EvFindingCode::QueueUnrecordedChange,
                subject: q.id.clone(),
                message: format!(
                    "queue item `{}` changed from plan-time (order={pt_order}, state={pt_state}) to (order={}, state={}) with empty `adr`",
                    q.id, q.order, q.state
                ),
            });
        }
    }
    if matrix.moonshot_queue.len() == MOONSHOT_QUEUE_LEN {
        for expected in 1..=(MOONSHOT_QUEUE_LEN as u32) {
            if !seen_orders.contains(&expected) {
                findings.push(EvFinding {
                    code: EvFindingCode::QueueMismatch,
                    subject: format!("order:{expected}"),
                    message: format!(
                        "moonshot_queue `order` values must cover 1..={MOONSHOT_QUEUE_LEN} without gaps (missing {expected})"
                    ),
                });
            }
        }
    }

    // Bidirectional cross-check once [[moonshot_queue]] has at least one record.
    let queue_by_id: BTreeMap<&str, &ev_matrix::MoonshotQueueItem> = matrix
        .moonshot_queue
        .iter()
        .map(|q| (q.id.as_str(), q))
        .collect();
    let family_by_id: BTreeMap<&str, &FamilyRow> = matrix
        .families
        .iter()
        .map(|row| (row.id.as_str(), row))
        .collect();

    for row in &matrix.families {
        for mq_id in &row.queue {
            match queue_by_id.get(mq_id.as_str()) {
                None => findings.push(EvFinding {
                    code: EvFindingCode::QueueMismatch,
                    subject: row.id.clone(),
                    message: format!(
                        "row lists queue item `{mq_id}` which does not exist in [[moonshot_queue]]"
                    ),
                }),
                Some(q) if !q.family.iter().any(|f| f == &row.id) => findings.push(EvFinding {
                    code: EvFindingCode::QueueMismatch,
                    subject: row.id.clone(),
                    message: format!(
                        "row lists queue item `{mq_id}`, whose `family` ({:?}) does not name `{}`",
                        q.family, row.id
                    ),
                }),
                Some(_) => {}
            }
        }
    }

    for q in &matrix.moonshot_queue {
        // Queue items with `family = []` have no family row and are explicitly valid.
        for fam_id in &q.family {
            match family_by_id.get(fam_id.as_str()) {
                None if families_counts.parked == 0 && fam_id.starts_with("EV-P") => {
                    // Round-4 note #1: defer MQ-21 -> EV-P35 ONLY while the parked table (NAB-20)
                    // has zero rows; once any parked row lands, missing EV-P35 fires QueueMismatch.
                    skips.push(EvSkip {
                        kind: EvSkipKind::ParkedTableNotLanded,
                        subject: q.id.clone(),
                        detail: format!(
                            "parked table (NAB-20) has no rows yet; deferred lookup of {fam_id}"
                        ),
                    });
                }
                None => findings.push(EvFinding {
                    code: EvFindingCode::QueueMismatch,
                    subject: q.id.clone(),
                    message: format!(
                        "queue item `{}` names family `{fam_id}` which does not exist",
                        q.id
                    ),
                }),
                Some(row) if !row.queue.iter().any(|m| m == &q.id) => findings.push(EvFinding {
                    code: EvFindingCode::QueueMismatch,
                    subject: q.id.clone(),
                    message: format!(
                        "queue item `{}` names family `{fam_id}`, whose `queue` ({:?}) does not list `{}`",
                        q.id, row.queue, q.id
                    ),
                }),
                Some(_) => {}
            }
        }
    }
}

fn check_history_append_only(current: &EvMatrix, base: &EvMatrix, findings: &mut Vec<EvFinding>) {
    let cur_by_id: BTreeMap<&str, &FamilyRow> = current
        .families
        .iter()
        .map(|row| (row.id.as_str(), row))
        .collect();

    for base_row in &base.families {
        if base_row.history.is_empty() {
            continue;
        }
        let Some(cur_row) = cur_by_id.get(base_row.id.as_str()) else {
            findings.push(EvFinding {
                code: EvFindingCode::HistoryEdited,
                subject: base_row.id.clone(),
                message: format!(
                    "row `{}` had {} history entries in base and was removed",
                    base_row.id,
                    base_row.history.len()
                ),
            });
            continue;
        };
        if cur_row.history.len() < base_row.history.len() {
            findings.push(EvFinding {
                code: EvFindingCode::HistoryEdited,
                subject: base_row.id.clone(),
                message: format!(
                    "row `{}` history shrunk from {} to {} entries relative to base",
                    base_row.id,
                    base_row.history.len(),
                    cur_row.history.len()
                ),
            });
            continue;
        }
        for (idx, base_entry) in base_row.history.iter().enumerate() {
            if &cur_row.history[idx] != base_entry {
                findings.push(EvFinding {
                    code: EvFindingCode::HistoryEdited,
                    subject: format!("{}.history[{idx}]", base_row.id),
                    message: format!(
                        "history entry #{idx} (exit `{}`) was edited relative to base",
                        base_entry.exit
                    ),
                });
            }
        }
    }
}

/// Write `summary` as canonical JSON to `FROB_EV_SUMMARY` when that env var is set and non-empty.
///
/// Returns `Ok(Some(path))` when written, or `Ok(None)` when `FROB_EV_SUMMARY` is unset or empty.
pub fn write_summary_if_env_set(summary: &EvSummary) -> Result<Option<PathBuf>, String> {
    let Some(raw) = std::env::var_os(EV_SUMMARY_ENV) else {
        return Ok(None);
    };
    if raw.is_empty() {
        return Ok(None);
    }
    let path = PathBuf::from(raw);
    write_summary_to_path(summary, &path)?;
    Ok(Some(path))
}

/// Write `summary` as canonical JSON (trailing LF) to `path`.
pub fn write_summary_to_path(summary: &EvSummary, path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create {}: {e}", parent.display()))?;
    }
    let mut json = summary.to_canonical_json()?;
    json.push('\n');
    fs::write(path, json.as_bytes()).map_err(|e| format!("failed to write {}: {e}", path.display()))
}
