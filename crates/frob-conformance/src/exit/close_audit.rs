#![deny(unsafe_code)]

//! Close audit over tracker exports and per-bead logs (`N38b-03`, §38.11, §0.7, §29.14,
//! §45.11, `GATE-GAUNT-01`, `CX-002`).
//!
//! Reads a tracker's exported issue file (JSONL or JSON array, e.g. `.beads/issues.jsonl`)
//! and per-bead logs (`docs/delivery/logs/<bead>.ndjson`) plus harness receipts, and enforces:
//!
//! 1. **Typed close reasons (`untyped`):** closed six-type vocabulary (`pass`, `recorded`,
//!    `fallback`, `superseded`, `duplicate`, `withdrawn`) with each type's required content.
//! 2. **Own test (`foreign-test`):** for `pass` and `recorded`, the cited test exists and is
//!    bound to the bead (by header, test name, or the bead's own test plan).
//! 3. **Own output (`no-output`):** for `pass` and `recorded`, the cited receipt or
//!    `gate-record` bead-log line exists, parses, names this bead, satisfies commit ancestry
//!    when known, and carries the required verdict (`pass` for `pass`; `fail` with every
//!    listed control `caught` on the receipt for `recorded`). Non-`gate-record` log lines
//!    (`implement`, `blocked`, `unblocked`, `note`) never close a bead.
//! 4. **Other session (`self-closed`):** for `pass` and `recorded`, `recorded_by` differs
//!    from every implementing session (including sessions on `implement` bead-log lines and
//!    gate beads).
//! 5. **Shared reasons & outputs (`shared-reason`, `shared-output`):** two or more beads
//!    sharing the same normalized reason with different cited outputs (or no cited output)
//!    are flagged `shared-reason`; two or more beads citing the same output are flagged
//!    `shared-output` unless that output is a receipt naming every one of them.
//! 6. **Bursts (`burst`, warning):** strictly more than 5 closes (`>= 6`) by one session
//!    inside 60 seconds are listed as a warning for written disposition at exit review.
//!
//! If a required field in the tracker export is missing or renamed, the audit returns
//! `export-format-unreadable` naming the field and never passes silently.
//!
//! Determinism: D0 (pure over inputs, sorted outputs, permutation-invariant).
//! Prints nothing (rule L-7). Zero `unsafe`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::e2e::json::{self, JsonValue};
use crate::reasons::HarnessReason;
use crate::register::is_session_implementer;

/// Canonical schema header for `target/gauntlet/close_audit.json`.
pub const CLOSE_AUDIT_SCHEMA: &str = "frob.close-audit/1";

/// Default workspace-relative path of the tracker export file.
pub const DEFAULT_EXPORT_PATH: &str = ".beads/issues.jsonl";

/// Default workspace-relative directory containing per-bead NDJSON logs.
pub const DEFAULT_BEAD_LOGS_DIR: &str = "docs/delivery/logs";

/// Default workspace-relative path where the audit report is written.
pub const DEFAULT_REPORT_PATH: &str = "target/gauntlet/close_audit.json";

/// Attached exit-review check identifier (`N40-05` §5a).
pub const ATTACHED_CHECK_ID: &str = "close-audit";

/// Burst threshold: strictly more than `BURST_MAX_CLOSES` (i.e. `>= 6`) closes by one session
/// inside `BURST_WINDOW_MS` (60 seconds) triggers a `burst` warning (`N38b-03`).
pub const BURST_MAX_CLOSES: usize = 5;

/// Burst sliding-window length in milliseconds (60 seconds).
pub const BURST_WINDOW_MS: i64 = 60_000;

/// Closed six-type close-reason vocabulary (`N38b-03` / `N41-17` lifecycle rule 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CloseReasonKind {
    Pass,
    Recorded,
    Fallback,
    Superseded,
    Duplicate,
    Withdrawn,
}

impl CloseReasonKind {
    /// All six admitted close-reason type keywords.
    pub const ALL: &'static [Self] = &[
        Self::Pass,
        Self::Recorded,
        Self::Fallback,
        Self::Superseded,
        Self::Duplicate,
        Self::Withdrawn,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Recorded => "recorded",
            Self::Fallback => "fallback",
            Self::Superseded => "superseded",
            Self::Duplicate => "duplicate",
            Self::Withdrawn => "withdrawn",
        }
    }

    #[must_use]
    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "pass" => Some(Self::Pass),
            "recorded" => Some(Self::Recorded),
            "fallback" => Some(Self::Fallback),
            "superseded" => Some(Self::Superseded),
            "duplicate" => Some(Self::Duplicate),
            "withdrawn" => Some(Self::Withdrawn),
            _ => None,
        }
    }
}

/// Parsed typed close reason and its extracted evidence references.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedCloseReason {
    pub kind: CloseReasonKind,
    /// Extracted test command/identifier or E2E script path (for `pass` and `recorded`).
    pub cited_test: Option<String>,
    /// Extracted primary test token (test function/target name or `scripts/e2e/...sh`).
    pub cited_test_token: Option<String>,
    /// Extracted output reference (receipt hash/path or bead-log line timestamp).
    pub cited_output: Option<OutputRef>,
    /// Kill-gate identifier (`KILL-*`) cited by `recorded`, `fallback`, or `withdrawn`.
    pub kill_gate: Option<String>,
    /// Decision record identifier/path (`docs/adr/ADR-...md` or `ADR-...` or `DEC-...`).
    pub decision_ref: Option<String>,
    /// Surviving bead ID for `duplicate`.
    pub duplicate_of: Option<String>,
}

/// Reference to a test's output inside a `pass` or `recorded` close reason.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum OutputRef {
    /// Harness receipt hash (`3f9c...`, `blake3:...`, `b3:...`, `sha256:...`) or file path.
    Receipt(String),
    /// Bead-log closing line timestamp (RFC 3339).
    LogTimestamp(String),
}

impl OutputRef {
    /// Canonical deduplication key for shared-output detection (case-insensitive for hex hashes).
    #[must_use]
    pub fn canonical_key(&self) -> String {
        match self {
            Self::Receipt(r) => {
                let norm = normalize_receipt_token(r);
                format!("receipt:{norm}")
            }
            Self::LogTimestamp(ts) => format!("line:{}", ts.trim().to_ascii_lowercase()),
        }
    }

    #[must_use]
    pub fn raw_value(&self) -> &str {
        match self {
            Self::Receipt(r) | Self::LogTimestamp(r) => r,
        }
    }
}

/// One exported issue record parsed from the tracker export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportedBead {
    pub id: String,
    pub external_ref: Option<String>,
    pub title: String,
    pub status: String,
    pub close_reason: Option<String>,
    pub closed_at: Option<String>,
    pub closed_at_ms: Option<i64>,
    pub closed_by: Option<String>,
    pub assignee: Option<String>,
    pub implemented_by: Vec<String>,
    pub test_plan: String,
    pub close_commit: Option<String>,
    pub labels: Vec<String>,
    pub gate: Option<String>,
}

impl ExportedBead {
    /// All canonical keys that identify this bead (`id`, `external_ref`, and `[KEY]` from `title`).
    #[must_use]
    pub fn keys(&self) -> Vec<String> {
        let mut keys = Vec::new();
        let mut push_unique = |k: String| {
            let trimmed = k.trim();
            if !trimmed.is_empty()
                && !keys
                    .iter()
                    .any(|e: &String| e.eq_ignore_ascii_case(trimmed))
            {
                keys.push(trimmed.to_owned());
            }
        };
        push_unique(self.id.clone());
        if let Some(ext) = &self.external_ref {
            push_unique(ext.clone());
        }
        if let Some(bracket) = extract_bracket_key(&self.title) {
            push_unique(bracket);
        }
        keys
    }

    /// Preferred short key for human-readable reporting (`external_ref`, `[KEY]`, else `id`).
    #[must_use]
    pub fn display_key(&self) -> String {
        if let Some(ext) = &self.external_ref {
            let t = ext.trim();
            if !t.is_empty() {
                return t.to_owned();
            }
        }
        if let Some(bracket) = extract_bracket_key(&self.title) {
            return bracket;
        }
        self.id.clone()
    }
}

/// One parsed line of a per-bead log (`docs/delivery/logs/<bead>.ndjson`, `frob.beadlog/1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BeadLogEntry {
    /// Event kind: `"gate-record"` (default when absent), `"implement"`, `"blocked"`,
    /// `"unblocked"`, or `"note"`.
    pub event: String,
    pub bead: Option<String>,
    pub ts: Option<String>,
    pub commit: Option<String>,
    pub verdict: Option<String>,
    pub recorded_by: Option<String>,
    pub implemented_by: Vec<String>,
    pub receipt: Option<String>,
    pub gate: Option<String>,
    pub cause: Option<String>,
}

impl BeadLogEntry {
    #[must_use]
    pub fn is_gate_record(&self) -> bool {
        self.event.eq_ignore_ascii_case("gate-record")
    }

    #[must_use]
    pub fn is_implement(&self) -> bool {
        self.event.eq_ignore_ascii_case("implement")
    }
}

/// Control execution outcome inside a harness receipt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceiptControlOutcome {
    pub id: String,
    pub caught: bool,
}

/// Parsed harness receipt consulted by Check 3 (`no-output`), Check 4 (`self-closed`),
/// and Check 5 (`shared-output` multi-bead exception).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceiptRecord {
    /// Primary identifier / hash (e.g. `blake3:3f9c...` or `3f9c...` or relative path).
    pub id: String,
    /// Optional alternate path or hash aliases by which this receipt may be cited.
    pub aliases: Vec<String>,
    /// Beads explicitly named by this receipt (`bead` string and/or `beads` array).
    pub beads: Vec<String>,
    pub commit: Option<String>,
    pub verdict: Option<String>,
    pub recorded_by: Option<String>,
    pub implemented_by: Vec<String>,
    pub controls: Vec<ReceiptControlOutcome>,
}

impl ReceiptRecord {
    /// True if this receipt explicitly names bead `bead` via any of its keys.
    #[must_use]
    pub fn names_bead(&self, bead: &ExportedBead) -> bool {
        let keys = bead.keys();
        self.beads
            .iter()
            .any(|b| keys.iter().any(|k| b.trim().eq_ignore_ascii_case(k.trim())))
    }

    /// True if this receipt lists at least one control and every listed control is `caught`.
    #[must_use]
    pub fn all_controls_caught(&self) -> bool {
        !self.controls.is_empty() && self.controls.iter().all(|c| c.caught)
    }

    /// True if `token` matches this receipt's ID or any alias (exact or hex prefix >= 4 chars).
    #[must_use]
    pub fn matches_token(&self, token: &str) -> bool {
        let needle = normalize_receipt_token(token);
        if needle.is_empty() {
            return false;
        }
        let check = |cand: &str| {
            let norm = normalize_receipt_token(cand);
            if norm == needle {
                return true;
            }
            // Allow hex prefix citations like `3f9c...` matching full blake3/sha256 hex digest.
            let stripped = needle.trim_end_matches(['.', '…']);
            stripped.len() >= 4
                && stripped.bytes().all(|b| b.is_ascii_hexdigit())
                && norm.starts_with(stripped)
        };
        check(&self.id) || self.aliases.iter().any(|a| check(a))
    }
}

/// Known test catalog for Check 2 (`foreign-test`).
#[derive(Debug, Clone, Default)]
pub struct TestCatalog {
    /// Known existing test identifiers or script paths (lowercased lookup supported).
    pub known_tests: BTreeSet<String>,
    /// Explicit owner bead key per test identifier/path (e.g. from `# bead=<KEY>` header).
    pub test_owners: BTreeMap<String, String>,
    /// When true, a cited test absent from `known_tests` is flagged `foreign-test`.
    pub enforce_existence: bool,
}

impl TestCatalog {
    /// Register an existing test, optionally owned by a specific bead key.
    pub fn insert(&mut self, test_id: impl Into<String>, owner_bead: Option<impl Into<String>>) {
        let id = test_id.into();
        if let Some(owner) = owner_bead {
            self.test_owners.insert(id.clone(), owner.into());
        }
        self.known_tests.insert(id);
    }

    /// Build a test catalog from a workspace root by scanning `scripts/e2e/*.sh` headers
    /// and `crates/*/tests/*.rs` filenames (pure filesystem read, D0, zero subprocesses).
    #[must_use]
    pub fn from_workspace_root(root: &Path) -> Self {
        let mut cat = Self {
            enforce_existence: true,
            ..Self::default()
        };
        // 1. Scan scripts/e2e/*.sh for existence and `# bead=<KEY>` header bindings.
        let e2e_dir = root.join("scripts/e2e");
        if let Ok(entries) = fs::read_dir(&e2e_dir) {
            let mut paths: Vec<PathBuf> = entries
                .filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("sh"))
                .collect();
            paths.sort();
            for p in paths {
                if let Some(name) = p.file_name().and_then(|s| s.to_str()) {
                    let rel = format!("scripts/e2e/{name}");
                    let owner = fs::read_to_string(&p)
                        .ok()
                        .and_then(|txt| extract_e2e_header_bead(&txt));
                    cat.insert(rel, owner);
                }
            }
        }
        // 2. Scan crates/*/tests/*.rs for test target names and `fn <name>()` unit test names.
        let crates_dir = root.join("crates");
        if let Ok(crates) = fs::read_dir(&crates_dir) {
            let mut crate_paths: Vec<PathBuf> =
                crates.filter_map(Result::ok).map(|e| e.path()).collect();
            crate_paths.sort();
            for cdir in crate_paths {
                let tdir = cdir.join("tests");
                if let Ok(tests) = fs::read_dir(&tdir) {
                    let mut tpaths: Vec<PathBuf> = tests
                        .filter_map(Result::ok)
                        .map(|e| e.path())
                        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("rs"))
                        .collect();
                    tpaths.sort();
                    for tp in tpaths {
                        if let Some(stem) = tp.file_stem().and_then(|s| s.to_str()) {
                            cat.insert(stem.to_owned(), None::<String>);
                        }
                        if let Ok(src) = fs::read_to_string(&tp) {
                            for fn_name in extract_rust_test_fn_names(&src) {
                                cat.insert(fn_name, None::<String>);
                            }
                        }
                    }
                }
            }
        }
        cat
    }

    #[must_use]
    pub fn contains_test(&self, token: &str) -> bool {
        let needle = token.trim();
        if needle.is_empty() {
            return false;
        }
        if self.known_tests.contains(needle) {
            return true;
        }
        let low = needle.to_ascii_lowercase();
        self.known_tests.iter().any(|k| {
            let kl = k.to_ascii_lowercase();
            kl == low
                || kl.ends_with(&format!("::{low}"))
                || low.ends_with(&format!("::{kl}"))
                || kl.ends_with(&format!("/{low}"))
        })
    }

    #[must_use]
    pub fn owner_of(&self, token: &str) -> Option<&str> {
        let needle = token.trim();
        if let Some(owner) = self.test_owners.get(needle) {
            return Some(owner.as_str());
        }
        let low = needle.to_ascii_lowercase();
        self.test_owners
            .iter()
            .find(|(k, _)| {
                let kl = k.to_ascii_lowercase();
                kl == low || kl.ends_with(&format!("::{low}")) || low.ends_with(&format!("::{kl}"))
            })
            .map(|(_, v)| v.as_str())
    }
}

/// Options controlling one [`audit_export_str`] / [`audit_export_file`] run.
#[derive(Debug, Clone, Default)]
pub struct CloseAuditOptions<'a> {
    /// Optional workspace root for resolving relative receipt paths and bead logs.
    pub root: Option<&'a Path>,
    /// Optional explicit directory containing `<bead>.ndjson` bead logs.
    pub logs_dir: Option<&'a Path>,
    /// Optional explicit directory containing harness receipt JSON files.
    pub receipts_dir: Option<&'a Path>,
    /// Optional in-memory per-bead logs (keyed by bead ID or key) for deterministic unit tests.
    pub in_memory_logs: BTreeMap<String, Vec<BeadLogEntry>>,
    /// Optional in-memory harness receipts for deterministic unit tests.
    pub in_memory_receipts: Vec<ReceiptRecord>,
    /// Optional test catalog (existence + bead ownership). When `None` and `root` is `Some`,
    /// the audit scans `root` via [`TestCatalog::from_workspace_root`].
    pub test_catalog: Option<TestCatalog>,
    /// Optional set of ancestor commit SHAs valid for the close commit (for Check 3 commit
    /// ancestry verification). When `Some`, any cited output carrying a `commit` not in this
    /// set is rejected as `no-output`.
    pub ancestor_commits: Option<BTreeSet<String>>,
}

/// One failing finding emitted by the close audit.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct CloseAuditFinding {
    pub reason: HarnessReason,
    pub bead_id: String,
    pub detail: String,
}

/// Group of beads sharing a normalized close reason (`shared-reason`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedReasonGroup {
    pub normalized_text: String,
    pub beads: Vec<String>,
}

/// Group of beads sharing a cited output without a multi-bead receipt (`shared-output`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedOutputGroup {
    pub output: String,
    pub beads: Vec<String>,
}

/// One burst warning (`> 5` closes by one session inside 60 seconds).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BurstWarning {
    pub session: String,
    pub start_ts: String,
    pub end_ts: String,
    pub duration_ms: i64,
    pub count: usize,
    pub beads: Vec<String>,
}

/// Structured unreadable-export error (`export-format-unreadable`, exit 101).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportFormatError {
    pub field: String,
    pub line: Option<usize>,
    pub detail: String,
}

impl fmt::Display for ExportFormatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(ln) = self.line {
            write!(
                f,
                "reason={} field={} line={}: {}",
                HarnessReason::ExportFormatUnreadable.as_str(),
                self.field,
                ln,
                self.detail
            )
        } else {
            write!(
                f,
                "reason={} field={}: {}",
                HarnessReason::ExportFormatUnreadable.as_str(),
                self.field,
                self.detail
            )
        }
    }
}

impl std::error::Error for ExportFormatError {}

/// Complete deterministic close-audit report (`frob.close-audit/1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloseAuditReport {
    pub schema: String,
    pub export_path: String,
    pub beads_checked: usize,
    pub findings: Vec<CloseAuditFinding>,
    pub shared_reasons: Vec<SharedReasonGroup>,
    pub shared_outputs: Vec<SharedOutputGroup>,
    pub bursts: Vec<BurstWarning>,
}

impl CloseAuditReport {
    /// True iff there are ZERO failing findings (`burst` warnings do not fail on their own).
    #[must_use]
    pub fn is_ok(&self) -> bool {
        self.findings.is_empty()
    }

    /// Count findings of a specific failing [`HarnessReason`].
    #[must_use]
    pub fn count(&self, reason: HarnessReason) -> usize {
        if reason == HarnessReason::Burst {
            return self.bursts.len();
        }
        self.findings.iter().filter(|f| f.reason == reason).count()
    }

    /// Distinct bead IDs flagged with a specific failing [`HarnessReason`].
    #[must_use]
    pub fn beads_with(&self, reason: HarnessReason) -> BTreeSet<String> {
        self.findings
            .iter()
            .filter(|f| f.reason == reason)
            .map(|f| f.bead_id.clone())
            .collect()
    }

    /// Render canonical D0 JSON (`frob.close-audit/1`).
    #[must_use]
    pub fn to_canonical_json(&self) -> String {
        let mut counts_entries = Vec::new();
        for (k, v) in [
            ("burst", self.bursts.len()),
            (
                "export_format_unreadable",
                self.count(HarnessReason::ExportFormatUnreadable),
            ),
            ("foreign_test", self.count(HarnessReason::ForeignTest)),
            ("no_output", self.count(HarnessReason::NoOutput)),
            ("self_closed", self.count(HarnessReason::SelfClosed)),
            ("shared_output", self.count(HarnessReason::SharedOutput)),
            ("shared_reason", self.count(HarnessReason::SharedReason)),
            ("untyped", self.count(HarnessReason::Untyped)),
        ] {
            counts_entries.push((k.to_owned(), JsonValue::Number(v.to_string())));
        }

        let bursts_json: Vec<JsonValue> = self
            .bursts
            .iter()
            .map(|b| {
                JsonValue::Object(vec![
                    (
                        "beads".to_owned(),
                        JsonValue::Array(
                            b.beads
                                .iter()
                                .map(|id| JsonValue::String(id.clone()))
                                .collect(),
                        ),
                    ),
                    ("count".to_owned(), JsonValue::Number(b.count.to_string())),
                    (
                        "duration_ms".to_owned(),
                        JsonValue::Number(b.duration_ms.to_string()),
                    ),
                    ("end_ts".to_owned(), JsonValue::String(b.end_ts.clone())),
                    ("session".to_owned(), JsonValue::String(b.session.clone())),
                    ("start_ts".to_owned(), JsonValue::String(b.start_ts.clone())),
                ])
            })
            .collect();

        let findings_json: Vec<JsonValue> = self
            .findings
            .iter()
            .map(|f| {
                JsonValue::Object(vec![
                    ("bead_id".to_owned(), JsonValue::String(f.bead_id.clone())),
                    ("detail".to_owned(), JsonValue::String(f.detail.clone())),
                    (
                        "reason".to_owned(),
                        JsonValue::String(f.reason.as_str().to_owned()),
                    ),
                ])
            })
            .collect();

        let shared_outputs_json: Vec<JsonValue> = self
            .shared_outputs
            .iter()
            .map(|g| {
                JsonValue::Object(vec![
                    (
                        "beads".to_owned(),
                        JsonValue::Array(
                            g.beads
                                .iter()
                                .map(|id| JsonValue::String(id.clone()))
                                .collect(),
                        ),
                    ),
                    ("output".to_owned(), JsonValue::String(g.output.clone())),
                ])
            })
            .collect();

        let shared_reasons_json: Vec<JsonValue> = self
            .shared_reasons
            .iter()
            .map(|g| {
                JsonValue::Object(vec![
                    (
                        "beads".to_owned(),
                        JsonValue::Array(
                            g.beads
                                .iter()
                                .map(|id| JsonValue::String(id.clone()))
                                .collect(),
                        ),
                    ),
                    (
                        "normalized_text".to_owned(),
                        JsonValue::String(g.normalized_text.clone()),
                    ),
                ])
            })
            .collect();

        // Top-level keys in strict lexicographical order for D0 canonical JSON.
        let doc = JsonValue::Object(vec![
            (
                "beads_checked".to_owned(),
                JsonValue::Number(self.beads_checked.to_string()),
            ),
            ("bursts".to_owned(), JsonValue::Array(bursts_json)),
            ("counts".to_owned(), JsonValue::Object(counts_entries)),
            (
                "export_path".to_owned(),
                JsonValue::String(self.export_path.clone()),
            ),
            (
                "failing_count".to_owned(),
                JsonValue::Number(self.findings.len().to_string()),
            ),
            ("findings".to_owned(), JsonValue::Array(findings_json)),
            ("ok".to_owned(), JsonValue::Bool(self.is_ok())),
            ("schema".to_owned(), JsonValue::String(self.schema.clone())),
            (
                "shared_outputs".to_owned(),
                JsonValue::Array(shared_outputs_json),
            ),
            (
                "shared_reasons".to_owned(),
                JsonValue::Array(shared_reasons_json),
            ),
            (
                "warnings_count".to_owned(),
                JsonValue::Number(self.bursts.len().to_string()),
            ),
        ]);

        let mut out = doc.to_json_string();
        out.push('\n');
        out
    }

    /// Render a concise Markdown section for milestone-exit review attachment (`N40-05` §5a).
    #[must_use]
    pub fn render_exit_section(&self, milestone: &str, report_path: &str) -> String {
        let mut s = String::new();
        s.push_str(&format!("## Close Audit ({milestone})\n\n"));
        s.push_str(&format!("- Export: `{}`\n", self.export_path));
        s.push_str(&format!("- Report: `{report_path}`\n"));
        s.push_str(&format!("- Closed beads checked: {}\n", self.beads_checked));
        s.push_str(&format!(
            "- Verdict: `{}` (failing: {}, burst warnings: {})\n\n",
            if self.is_ok() { "clean" } else { "blocked" },
            self.findings.len(),
            self.bursts.len(),
        ));
        s.push_str("| Finding | Count |\n|---|---:|\n");
        for (label, count) in [
            ("untyped", self.count(HarnessReason::Untyped)),
            ("foreign-test", self.count(HarnessReason::ForeignTest)),
            ("no-output", self.count(HarnessReason::NoOutput)),
            ("self-closed", self.count(HarnessReason::SelfClosed)),
            ("shared-reason", self.count(HarnessReason::SharedReason)),
            ("shared-output", self.count(HarnessReason::SharedOutput)),
            ("burst (warning)", self.bursts.len()),
        ] {
            s.push_str(&format!("| `{label}` | {count} |\n"));
        }
        if !self.bursts.is_empty() {
            s.push_str("\n### Bursts requiring written disposition\n\n");
            for b in &self.bursts {
                s.push_str(&format!(
                    "- `{}`: {} closes in {} ms ({} .. {})\n",
                    b.session, b.count, b.duration_ms, b.start_ts, b.end_ts
                ));
            }
        }
        s
    }

    /// Render the `N40-05` §5a attached-check JSON line (`{blocks, check, milestone, report_path, section, warnings}`).
    #[must_use]
    pub fn to_attached_exit_check_json(&self, milestone: &str, report_path: &str) -> String {
        let blocks: Vec<JsonValue> = self
            .findings
            .iter()
            .map(|f| {
                JsonValue::Object(vec![
                    ("detail".to_owned(), JsonValue::String(f.detail.clone())),
                    ("id".to_owned(), JsonValue::String(f.bead_id.clone())),
                    (
                        "reason".to_owned(),
                        JsonValue::String(f.reason.as_str().to_owned()),
                    ),
                ])
            })
            .collect();
        let warnings: Vec<JsonValue> = self
            .bursts
            .iter()
            .map(|b| {
                JsonValue::Object(vec![
                    (
                        "detail".to_owned(),
                        JsonValue::String(format!(
                            "session `{}` closed {} beads in {} ms ({} .. {})",
                            b.session, b.count, b.duration_ms, b.start_ts, b.end_ts
                        )),
                    ),
                    ("id".to_owned(), JsonValue::String(b.session.clone())),
                    ("reason".to_owned(), JsonValue::String("burst".to_owned())),
                ])
            })
            .collect();
        let section = self.render_exit_section(milestone, report_path);
        let obj = JsonValue::Object(vec![
            ("blocks".to_owned(), JsonValue::Array(blocks)),
            (
                "check".to_owned(),
                JsonValue::String(ATTACHED_CHECK_ID.to_owned()),
            ),
            (
                "milestone".to_owned(),
                JsonValue::String(milestone.to_owned()),
            ),
            (
                "report_path".to_owned(),
                JsonValue::String(report_path.to_owned()),
            ),
            ("section".to_owned(), JsonValue::String(section)),
            ("warnings".to_owned(), JsonValue::Array(warnings)),
        ]);
        let mut out = obj.to_json_string();
        out.push('\n');
        out
    }
}

/// Write a [`CloseAuditReport`] as canonical D0 JSON to `dest`, creating parent directories.
pub fn write_close_audit_report(dest: &Path, report: &CloseAuditReport) -> Result<(), String> {
    if let Some(parent) = dest.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)
            .map_err(|e| format!("create report directory `{}`: {e}", parent.display()))?;
    }
    let body = report.to_canonical_json();
    fs::write(dest, body.as_bytes())
        .map_err(|e| format!("write close audit report `{}`: {e}", dest.display()))
}

// ============================================================================
// Public entrypoints
// ============================================================================

/// Read and audit a tracker export file on disk.
pub fn audit_export_file(
    export_path: &Path,
    opts: &CloseAuditOptions<'_>,
) -> Result<CloseAuditReport, ExportFormatError> {
    let raw = fs::read_to_string(export_path).map_err(|e| ExportFormatError {
        field: "export_file".to_owned(),
        line: None,
        detail: format!("cannot read `{}`: {e}", export_path.display()),
    })?;
    audit_export_str(&raw, &export_path.display().to_string(), opts)
}

/// Parse and audit a tracker export JSONL (or JSON array) string.
///
/// Pure and permutation-invariant (D0): reordering lines in `raw` produces an identical
/// [`CloseAuditReport`] and byte-identical canonical JSON.
pub fn audit_export_str(
    raw: &str,
    export_label: &str,
    opts: &CloseAuditOptions<'_>,
) -> Result<CloseAuditReport, ExportFormatError> {
    let all_beads = parse_export_str(raw)?;
    let mut closed_beads: Vec<ExportedBead> = all_beads
        .into_iter()
        .filter(|b| b.status.eq_ignore_ascii_case("closed"))
        .collect();
    // Canonical order by bead ID for strict permutation invariance.
    closed_beads.sort_by(|a, b| a.id.cmp(&b.id));

    let catalog = opts.test_catalog.clone().unwrap_or_else(|| {
        opts.root
            .map(TestCatalog::from_workspace_root)
            .unwrap_or_default()
    });

    let all_bead_keys: BTreeMap<String, String> = build_key_owner_map(&closed_beads);
    let disk_receipts = load_disk_receipts(opts);
    let mut all_receipts = opts.in_memory_receipts.clone();
    all_receipts.extend(disk_receipts);
    all_receipts.sort_by(|a, b| a.id.cmp(&b.id));

    let mut findings: BTreeSet<CloseAuditFinding> = BTreeSet::new();
    // Normalized reason -> Vec<(bead_id, Option<canonical_output_key>)>
    let mut by_norm_reason: BTreeMap<String, Vec<(String, Option<String>)>> = BTreeMap::new();
    // Canonical output key -> Vec<(bead_index, OutputRef)>
    let mut by_output: BTreeMap<String, Vec<(usize, OutputRef)>> = BTreeMap::new();
    // Session -> Vec<(closed_at_ms, closed_at_str, bead_id)>
    let mut by_session: BTreeMap<String, Vec<(i64, String, String)>> = BTreeMap::new();

    for (idx, bead) in closed_beads.iter().enumerate() {
        let raw_reason = bead.close_reason.as_deref().unwrap_or("");
        let norm_reason = normalize_close_reason(raw_reason);
        let logs = load_bead_logs(bead, opts);

        // Harvest every implementing session for Check 4.
        let implementers = collect_implementing_sessions(bead, &logs);

        // Check 1: Typed close reason.
        let parsed = match parse_typed_close_reason(raw_reason, bead) {
            Ok(p) => Some(p),
            Err(msg) => {
                findings.insert(CloseAuditFinding {
                    reason: HarnessReason::Untyped,
                    bead_id: bead.id.clone(),
                    detail: msg,
                });
                None
            }
        };

        let mut closing_session: Option<String> = bead.closed_by.clone();
        let mut cited_output_key: Option<String> = None;

        if let Some(ref p) = parsed {
            if let Some(ref out_ref) = p.cited_output {
                let key = out_ref.canonical_key();
                cited_output_key = Some(key.clone());
                by_output
                    .entry(key)
                    .or_default()
                    .push((idx, out_ref.clone()));
            }

            if matches!(p.kind, CloseReasonKind::Pass | CloseReasonKind::Recorded) {
                // Check 2: Own test.
                if let Some(ref tok) = p.cited_test_token
                    && let Some(err_detail) = check_own_test(
                        bead,
                        p.cited_test.as_deref().unwrap_or(tok),
                        tok,
                        &catalog,
                        &all_bead_keys,
                    )
                {
                    findings.insert(CloseAuditFinding {
                        reason: HarnessReason::ForeignTest,
                        bead_id: bead.id.clone(),
                        detail: err_detail,
                    });
                }

                // Check 3: Own output (and harvest recording session & extra implementers).
                if let Some(ref out_ref) = p.cited_output {
                    let resolved = check_own_output(
                        bead,
                        p.kind,
                        out_ref,
                        &logs,
                        &all_receipts,
                        opts.ancestor_commits.as_ref(),
                    );
                    match resolved {
                        Ok(res) => {
                            if let Some(rec_by) = res.recorded_by {
                                closing_session = Some(rec_by);
                            }
                            let mut all_impls = implementers.clone();
                            all_impls.extend(res.extra_implementers);
                            // Check 4: Other session (self-closed).
                            if let Some(ref rec_by) = closing_session {
                                if is_self_closed(rec_by, &all_impls) {
                                    findings.insert(CloseAuditFinding {
                                        reason: HarnessReason::SelfClosed,
                                        bead_id: bead.id.clone(),
                                        detail: format!(
                                            "closing session `{rec_by}` is also an implementing session of `{}`",
                                            bead.id
                                        ),
                                    });
                                }
                            } else {
                                findings.insert(CloseAuditFinding {
                                    reason: HarnessReason::NoOutput,
                                    bead_id: bead.id.clone(),
                                    detail: format!(
                                        "cited output `{}` carries no `recorded_by` session",
                                        out_ref.raw_value()
                                    ),
                                });
                            }
                        }
                        Err(err) => {
                            if let Some(rec_by) = err.observed_recorded_by {
                                closing_session = Some(rec_by);
                            }
                            findings.insert(CloseAuditFinding {
                                reason: HarnessReason::NoOutput,
                                bead_id: bead.id.clone(),
                                detail: err.detail,
                            });
                            // Still flag self-close if a recording session was observed and matches an implementer.
                            if let Some(ref rec_by) = closing_session
                                && is_self_closed(rec_by, &implementers)
                            {
                                findings.insert(CloseAuditFinding {
                                    reason: HarnessReason::SelfClosed,
                                    bead_id: bead.id.clone(),
                                    detail: format!(
                                        "closing session `{rec_by}` is also an implementing session of `{}`",
                                        bead.id
                                    ),
                                });
                            }
                        }
                    }
                }
            }
        }

        // Record normalized reason for Check 5 (`shared-reason`).
        if !norm_reason.is_empty() {
            by_norm_reason
                .entry(norm_reason)
                .or_default()
                .push((bead.id.clone(), cited_output_key));
        }

        // Record closing timestamp for Check 6 (`burst`).
        if let (Some(ts_ms), Some(ts_str)) = (bead.closed_at_ms, bead.closed_at.as_ref()) {
            let sess = closing_session
                .or_else(|| bead.assignee.clone())
                .unwrap_or_else(|| "unknown".to_owned());
            by_session
                .entry(sess)
                .or_default()
                .push((ts_ms, ts_str.clone(), bead.id.clone()));
        }
    }

    // Check 5a: Shared outputs (`shared-output`), with multi-bead receipt exception.
    let mut allowed_shared_outputs: BTreeSet<String> = BTreeSet::new();
    let mut shared_outputs: Vec<SharedOutputGroup> = Vec::new();
    for (out_key, entries) in &by_output {
        if entries.len() < 2 {
            continue;
        }
        let group_beads: Vec<&ExportedBead> =
            entries.iter().map(|(idx, _)| &closed_beads[*idx]).collect();
        let is_multi_bead_receipt = match &entries[0].1 {
            OutputRef::Receipt(tok) => all_receipts
                .iter()
                .find(|r| r.matches_token(tok))
                .is_some_and(|r| group_beads.iter().all(|b| r.names_bead(b))),
            OutputRef::LogTimestamp(_) => false,
        };
        if is_multi_bead_receipt {
            allowed_shared_outputs.insert(out_key.clone());
            continue;
        }
        let mut bead_ids: Vec<String> = group_beads.iter().map(|b| b.id.clone()).collect();
        bead_ids.sort();
        bead_ids.dedup();
        let raw_out = entries[0].1.raw_value().to_owned();
        for bid in &bead_ids {
            findings.insert(CloseAuditFinding {
                reason: HarnessReason::SharedOutput,
                bead_id: bid.clone(),
                detail: format!(
                    "shared output `{raw_out}` cited by {} beads ({}) without a receipt naming all of them",
                    bead_ids.len(),
                    bead_ids.join(", ")
                ),
            });
        }
        shared_outputs.push(SharedOutputGroup {
            output: raw_out,
            beads: bead_ids,
        });
    }
    shared_outputs.sort_by(|a, b| a.output.cmp(&b.output));

    // Check 5b: Shared reasons (`shared-reason`).
    let mut shared_reasons: Vec<SharedReasonGroup> = Vec::new();
    for (norm, entries) in by_norm_reason {
        if entries.len() < 2 {
            continue;
        }
        // If every entry cites the SAME output AND that output is an allowed multi-bead receipt,
        // this is a legitimate batch close, not a shared-reason violation.
        let distinct_outputs: BTreeSet<&str> = entries
            .iter()
            .filter_map(|(_, out)| out.as_deref())
            .collect();
        let all_same_allowed_receipt = distinct_outputs.len() == 1
            && entries.iter().all(|(_, out)| out.is_some())
            && distinct_outputs
                .iter()
                .all(|k| allowed_shared_outputs.contains(*k));
        if all_same_allowed_receipt {
            continue;
        }
        // If every entry cites the EXACT same disallowed output (all non-None, 1 distinct output),
        // that is `shared-output` (already flagged above) unless there are no cited outputs or
        // >= 2 different cited outputs. However, when a single literal free-text reason or a
        // single non-existent receipt string is copy-pasted across a burst (e.g. CX-002), also
        // report `shared-reason` if distinct_outputs != 1 OR the single output does not resolve.
        let single_resolving_output = distinct_outputs.len() == 1
            && entries.iter().all(|(_, out)| out.is_some())
            && distinct_outputs.iter().all(|k| {
                if let Some(tok) = k.strip_prefix("receipt:") {
                    all_receipts.iter().any(|r| r.matches_token(tok))
                } else {
                    false
                }
            });
        if single_resolving_output {
            continue;
        }

        let mut bead_ids: Vec<String> = entries.into_iter().map(|(id, _)| id).collect();
        bead_ids.sort();
        bead_ids.dedup();
        if bead_ids.len() < 2 {
            continue;
        }
        for bid in &bead_ids {
            findings.insert(CloseAuditFinding {
                reason: HarnessReason::SharedReason,
                bead_id: bid.clone(),
                detail: format!(
                    "normalized close reason `{norm}` shared across {} beads",
                    bead_ids.len()
                ),
            });
        }
        shared_reasons.push(SharedReasonGroup {
            normalized_text: norm,
            beads: bead_ids,
        });
    }
    shared_reasons.sort_by(|a, b| a.normalized_text.cmp(&b.normalized_text));

    // Check 6: Bursts (> 5 closes by one session inside 60 seconds).
    let bursts = detect_bursts(by_session);

    Ok(CloseAuditReport {
        schema: CLOSE_AUDIT_SCHEMA.to_owned(),
        export_path: export_label.to_owned(),
        beads_checked: closed_beads.len(),
        findings: findings.into_iter().collect(),
        shared_reasons,
        shared_outputs,
        bursts,
    })
}

// ============================================================================
// Export parser (strict: missing/renamed fields -> `export-format-unreadable`)
// ============================================================================

/// Parse a JSONL (or JSON array) tracker export, returning `export-format-unreadable` on any
/// syntax error or missing/renamed required field.
pub fn parse_export_str(raw: &str) -> Result<Vec<ExportedBead>, ExportFormatError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ExportFormatError {
            field: "export".to_owned(),
            line: None,
            detail: "tracker export is empty".to_owned(),
        });
    }

    let mut records: Vec<(Option<usize>, JsonValue)> = Vec::new();
    if trimmed.starts_with('[') {
        let val = json::parse_strict(trimmed).map_err(|e| ExportFormatError {
            field: "export".to_owned(),
            line: None,
            detail: format!("invalid JSON array export: {e}"),
        })?;
        let Some(arr) = val.as_array() else {
            return Err(ExportFormatError {
                field: "export".to_owned(),
                line: None,
                detail: "expected JSON array of bead objects".to_owned(),
            });
        };
        for (i, item) in arr.iter().enumerate() {
            records.push((Some(i + 1), item.clone()));
        }
    } else {
        for (idx, line) in raw.lines().enumerate() {
            let t = line.trim();
            if t.is_empty() {
                continue;
            }
            let val = json::parse_strict(t).map_err(|e| ExportFormatError {
                field: "jsonl_line".to_owned(),
                line: Some(idx + 1),
                detail: format!("invalid JSONL record: {e}"),
            })?;
            records.push((Some(idx + 1), val));
        }
    }

    if records.is_empty() {
        return Err(ExportFormatError {
            field: "export".to_owned(),
            line: None,
            detail: "tracker export contains zero records".to_owned(),
        });
    }

    let mut out = Vec::with_capacity(records.len());
    for (line_no, val) in records {
        if val.as_object().is_none() {
            return Err(ExportFormatError {
                field: "record".to_owned(),
                line: line_no,
                detail: "each tracker export entry must be a JSON object".to_owned(),
            });
        }
        let id = req_string(&val, "id", line_no)?;
        if id.trim().is_empty() {
            return Err(ExportFormatError {
                field: "id".to_owned(),
                line: line_no,
                detail: "field `id` must be non-empty".to_owned(),
            });
        }
        let status = req_string(&val, "status", line_no)?;
        let is_closed = status.eq_ignore_ascii_case("closed");

        let close_reason = if is_closed {
            Some(req_string(&val, "close_reason", line_no)?)
        } else {
            opt_string(&val, "close_reason")
        };

        let (closed_at, closed_at_ms) = if is_closed {
            let ts = req_string(&val, "closed_at", line_no)?;
            let ms = parse_rfc3339_ms(&ts).ok_or_else(|| ExportFormatError {
                field: "closed_at".to_owned(),
                line: line_no,
                detail: format!("unparseable RFC 3339 timestamp `{ts}` in `closed_at`"),
            })?;
            (Some(ts), Some(ms))
        } else {
            let ts = opt_string(&val, "closed_at");
            let ms = ts.as_deref().and_then(parse_rfc3339_ms);
            (ts, ms)
        };

        let title = opt_string(&val, "title").unwrap_or_default();
        let external_ref = opt_string(&val, "external_ref").filter(|s| !s.trim().is_empty());
        let closed_by = opt_string(&val, "closed_by")
            .or_else(|| opt_string(&val, "recorded_by"))
            .filter(|s| !s.trim().is_empty());
        let assignee = opt_string(&val, "assignee").filter(|s| !s.trim().is_empty());
        let implemented_by = extract_string_list(&val, "implemented_by");
        let close_commit = opt_string(&val, "close_commit")
            .or_else(|| opt_string(&val, "commit"))
            .filter(|s| !s.trim().is_empty());
        let labels = extract_string_list(&val, "labels");
        let gate = opt_string(&val, "gate").filter(|s| !s.trim().is_empty());

        let mut test_plan = String::new();
        for field in ["test_plan", "description", "acceptance_criteria"] {
            if let Some(s) = opt_string(&val, field) {
                if !test_plan.is_empty() {
                    test_plan.push('\n');
                }
                test_plan.push_str(&s);
            }
        }

        out.push(ExportedBead {
            id,
            external_ref,
            title,
            status,
            close_reason,
            closed_at,
            closed_at_ms,
            closed_by,
            assignee,
            implemented_by,
            test_plan,
            close_commit,
            labels,
            gate,
        });
    }
    Ok(out)
}

fn req_string(
    obj: &JsonValue,
    field: &str,
    line: Option<usize>,
) -> Result<String, ExportFormatError> {
    match obj.get(field) {
        Some(JsonValue::String(s)) => Ok(s.clone()),
        Some(_) => Err(ExportFormatError {
            field: field.to_owned(),
            line,
            detail: format!("field `{field}` must be a JSON string"),
        }),
        None => Err(ExportFormatError {
            field: field.to_owned(),
            line,
            detail: format!("required field `{field}` is missing or renamed"),
        }),
    }
}

fn opt_string(obj: &JsonValue, field: &str) -> Option<String> {
    obj.get(field)
        .and_then(JsonValue::as_str)
        .map(str::to_owned)
}

fn extract_string_list(obj: &JsonValue, field: &str) -> Vec<String> {
    let mut out = Vec::new();
    match obj.get(field) {
        Some(JsonValue::String(s)) => {
            for part in s.split(',') {
                let t = part.trim();
                if !t.is_empty() {
                    out.push(t.to_owned());
                }
            }
        }
        Some(JsonValue::Array(arr)) => {
            for item in arr {
                if let Some(s) = item.as_str() {
                    for part in s.split(',') {
                        let t = part.trim();
                        if !t.is_empty() {
                            out.push(t.to_owned());
                        }
                    }
                }
            }
        }
        _ => {}
    }
    out
}

// ============================================================================
// Check 1: Typed close reasons
// ============================================================================

/// Parse a bead's close reason against the closed six-type vocabulary (`N38b-03`).
pub fn parse_typed_close_reason(
    raw: &str,
    bead: &ExportedBead,
) -> Result<ParsedCloseReason, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("empty close reason".to_owned());
    }

    // Extract leading word (up to `:` or whitespace).
    let end_word = trimmed
        .find(|c: char| c == ':' || c.is_ascii_whitespace())
        .unwrap_or(trimmed.len());
    let first_word = &trimmed[..end_word];
    let Some(kind) = CloseReasonKind::parse(first_word) else {
        return Err(format!(
            "close reason starts with `{first_word}` instead of one of pass|recorded|fallback|superseded|duplicate|withdrawn"
        ));
    };

    let rest = trimmed[end_word..]
        .trim_start()
        .strip_prefix(':')
        .unwrap_or(&trimmed[end_word..])
        .trim();

    if rest.is_empty() {
        return Err(format!(
            "`{}` close reason is missing its required content",
            kind.as_str()
        ));
    }

    match kind {
        CloseReasonKind::Pass => parse_pass_reason(rest),
        CloseReasonKind::Recorded => parse_recorded_reason(rest),
        CloseReasonKind::Fallback => parse_fallback_reason(rest),
        CloseReasonKind::Superseded => parse_superseded_reason(rest),
        CloseReasonKind::Duplicate => parse_duplicate_reason(rest, bead),
        CloseReasonKind::Withdrawn => parse_withdrawn_reason(rest),
    }
}

fn parse_pass_reason(rest: &str) -> Result<ParsedCloseReason, String> {
    let (cited_test, cited_test_token) = extract_test_citation(rest)
        .ok_or_else(|| "`pass` close reason cites no test (`cargo test ...`, `test <id>`, or `scripts/e2e/<script>.sh`)".to_owned())?;
    let cited_output = extract_output_citation(rest)
        .ok_or_else(|| "`pass` close reason cites no output reference (receipt hash/path or bead-log line timestamp)".to_owned())?;
    Ok(ParsedCloseReason {
        kind: CloseReasonKind::Pass,
        cited_test: Some(cited_test),
        cited_test_token: Some(cited_test_token),
        cited_output: Some(cited_output),
        kill_gate: None,
        decision_ref: None,
        duplicate_of: None,
    })
}

fn parse_recorded_reason(rest: &str) -> Result<ParsedCloseReason, String> {
    let (cited_test, cited_test_token) = extract_test_citation(rest)
        .ok_or_else(|| "`recorded` close reason cites no test".to_owned())?;
    let cited_output = extract_output_citation(rest).ok_or_else(|| {
        "`recorded` close reason cites no gate-record line timestamp or receipt".to_owned()
    })?;
    let kill_gate = extract_kill_gate_id(rest).ok_or_else(|| {
        "`recorded` close reason must name the kill gate (`KILL-...`) whose trigger reads the gate"
            .to_owned()
    })?;
    Ok(ParsedCloseReason {
        kind: CloseReasonKind::Recorded,
        cited_test: Some(cited_test),
        cited_test_token: Some(cited_test_token),
        cited_output: Some(cited_output),
        kill_gate: Some(kill_gate),
        decision_ref: extract_decision_ref(rest),
        duplicate_of: None,
    })
}

fn parse_fallback_reason(rest: &str) -> Result<ParsedCloseReason, String> {
    let kill_gate = extract_kill_gate_id(rest).ok_or_else(|| {
        "`fallback` close reason must name the kill gate that fired (`KILL-...`)".to_owned()
    })?;
    let decision_ref = extract_decision_ref(rest).ok_or_else(|| {
        "`fallback` close reason must cite its decision record (`docs/adr/ADR-<gate>-<Mn>.md`)"
            .to_owned()
    })?;
    // Verify a non-empty fallback name exists apart from the kill gate ID and ADR path.
    let mut residual = rest.replace(&kill_gate, " ");
    residual = residual.replace(&decision_ref, " ");
    let meaningful_words: Vec<&str> = residual
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_')
        .filter(|w| !w.is_empty())
        .filter(|w| {
            !matches!(
                w.to_ascii_lowercase().as_str(),
                "fired" | "via" | "by" | "adr" | "see" | "per" | "on" | "at" | "in" | "for"
            )
        })
        .collect();
    if meaningful_words.is_empty() {
        return Err(
            "`fallback` close reason must name the fallback in addition to the kill gate and ADR"
                .to_owned(),
        );
    }
    Ok(ParsedCloseReason {
        kind: CloseReasonKind::Fallback,
        cited_test: None,
        cited_test_token: None,
        cited_output: None,
        kill_gate: Some(kill_gate),
        decision_ref: Some(decision_ref),
        duplicate_of: None,
    })
}

fn parse_superseded_reason(rest: &str) -> Result<ParsedCloseReason, String> {
    let decision_ref = extract_decision_ref(rest).ok_or_else(|| {
        "`superseded` close reason must cite the decision record identifier (`ADR-...` / `docs/adr/...` / `DEC-...`)".to_owned()
    })?;
    Ok(ParsedCloseReason {
        kind: CloseReasonKind::Superseded,
        cited_test: None,
        cited_test_token: None,
        cited_output: None,
        kill_gate: extract_kill_gate_id(rest),
        decision_ref: Some(decision_ref),
        duplicate_of: None,
    })
}

fn parse_duplicate_reason(rest: &str, bead: &ExportedBead) -> Result<ParsedCloseReason, String> {
    let dup = extract_bead_id_token(rest).ok_or_else(|| {
        "`duplicate` close reason must name the surviving bead identifier".to_owned()
    })?;
    if bead.keys().iter().any(|k| k.eq_ignore_ascii_case(&dup)) {
        return Err(format!(
            "`duplicate` close reason cites the bead's own identifier `{dup}`"
        ));
    }
    Ok(ParsedCloseReason {
        kind: CloseReasonKind::Duplicate,
        cited_test: None,
        cited_test_token: None,
        cited_output: None,
        kill_gate: None,
        decision_ref: None,
        duplicate_of: Some(dup),
    })
}

fn parse_withdrawn_reason(rest: &str) -> Result<ParsedCloseReason, String> {
    let lower = rest.to_ascii_lowercase();
    let kill_gate = extract_kill_gate_id(rest);
    let decision_ref = extract_decision_ref(rest);
    // If the withdrawal cites a kill-gate outcome ("not needed" + KILL-*), require its ADR citation.
    if lower.contains("not needed") && kill_gate.is_some() && decision_ref.is_none() {
        return Err(
            "`withdrawn: not needed` naming a kill gate must cite its decision record (`docs/adr/ADR-...md`)"
                .to_owned(),
        );
    }
    // If the withdrawal cites an unapproved envelope row ("no envelope"), require the `R<n>` row id.
    if lower.contains("no envelope") && !has_envelope_row_id(rest) {
        return Err(
            "`withdrawn: not run: no envelope` must cite the envelope row (`R<n>`)".to_owned(),
        );
    }
    Ok(ParsedCloseReason {
        kind: CloseReasonKind::Withdrawn,
        cited_test: None,
        cited_test_token: None,
        cited_output: None,
        kill_gate,
        decision_ref,
        duplicate_of: None,
    })
}

/// Extract `(full_test_citation, primary_test_token)` from a `pass` or `recorded` reason body.
fn extract_test_citation(rest: &str) -> Option<(String, String)> {
    // 1. E2E script path: `scripts/e2e/<name>.sh` (or `scripts/.../*.sh`).
    for raw_tok in rest.split_whitespace() {
        let tok = trim_citation_punct(raw_tok);
        if (tok.starts_with("scripts/e2e/") || tok.starts_with("scripts/")) && tok.ends_with(".sh")
        {
            return Some((tok.to_owned(), tok.to_owned()));
        }
    }

    // 2. `cargo test ...` invocation (up to `;` or `,`).
    let lower = rest.to_ascii_lowercase();
    if let Some(pos) = lower.find("cargo test") {
        let segment = &rest[pos..];
        let end = segment.find([';', ',']).unwrap_or(segment.len());
        let cmd = segment[..end].trim();
        let toks: Vec<&str> = cmd.split_whitespace().collect();
        // Need at least one test/target argument after `cargo test` (e.g., `-p crate test_name`,
        // `--test target`, or `test_name`).
        if toks.len() >= 3 {
            let primary = extract_cargo_test_primary_token(&toks[2..])?;
            return Some((cmd.to_owned(), primary));
        }
    }

    // 3. Explicit `test <ident>` form (e.g. `test ka_501 ok, receipt 3f9c`).
    let words: Vec<&str> = rest.split_whitespace().collect();
    for pair in words.windows(2) {
        let head = trim_citation_punct(pair[0]).to_ascii_lowercase();
        if head == "test" || head == "tests" {
            let cand = trim_citation_punct(pair[1]);
            if is_plausible_test_ident(cand) {
                return Some((format!("test {cand}"), cand.to_owned()));
            }
        }
    }

    // 4. Module-qualified Rust test path (`mod::test_name`).
    for raw_tok in rest.split_whitespace() {
        let tok = trim_citation_punct(raw_tok);
        if tok.contains("::") && !tok.starts_with("http") && is_plausible_test_ident(tok) {
            return Some((tok.to_owned(), tok.to_owned()));
        }
    }

    None
}

fn extract_cargo_test_primary_token(args: &[&str]) -> Option<String> {
    let mut i = 0usize;
    let mut test_target: Option<String> = None;
    let mut positional: Vec<String> = Vec::new();
    let mut after_double_dash = false;
    while i < args.len() {
        let a = trim_citation_punct(args[i]);
        if a == "--" {
            after_double_dash = true;
            i += 1;
            continue;
        }
        if !after_double_dash {
            match a {
                "-p" | "--package" | "--features" | "--manifest-path" | "--target" => {
                    i += 2;
                    continue;
                }
                "--test" | "--bin" | "--example" => {
                    if i + 1 < args.len() {
                        test_target = Some(trim_citation_punct(args[i + 1]).to_owned());
                    }
                    i += 2;
                    continue;
                }
                _ if a.starts_with('-') => {
                    i += 1;
                    continue;
                }
                _ => {
                    if is_plausible_test_ident(a) {
                        positional.push(a.to_owned());
                    }
                    i += 1;
                }
            }
        } else {
            if !a.starts_with('-') && is_plausible_test_ident(a) {
                positional.push(a.to_owned());
            }
            i += 1;
        }
    }
    // Prefer the specific test filter after `--` or positional test name; fall back to `--test <target>`.
    if let Some(first_pos) = positional.first() {
        if let Some(tgt) = test_target {
            // If `--test g1_known_answers -- GATE-TEST-01`, keep target if positional is a gate ID,
            // otherwise prefer the specific test function name.
            if first_pos.starts_with("GATE-") {
                return Some(tgt);
            }
        }
        return Some(first_pos.clone());
    }
    test_target
}

fn is_plausible_test_ident(s: &str) -> bool {
    if s.len() < 2 {
        return false;
    }
    let low = s.to_ascii_lowercase();
    if matches!(
        low.as_str(),
        "ok" | "pass" | "fail" | "passed" | "failed" | "receipt" | "line" | "done"
    ) {
        return false;
    }
    let first = s.as_bytes()[0];
    if !(first.is_ascii_alphabetic() || first == b'_') {
        return false;
    }
    s.bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b':' | b'/' | b'.'))
}

/// Extract an output reference (receipt hash/path or bead-log line timestamp).
fn extract_output_citation(rest: &str) -> Option<OutputRef> {
    let words: Vec<&str> = rest.split_whitespace().collect();

    // 1. Explicit `line <ts>` or `ts <ts>` or `log <ts>` or `timestamp <ts>`.
    for pair in words.windows(2) {
        let kw = trim_citation_punct(pair[0]).to_ascii_lowercase();
        if matches!(kw.as_str(), "line" | "ts" | "log" | "timestamp") {
            let val = trim_citation_punct(pair[1]);
            if parse_rfc3339_ms(val).is_some() {
                return Some(OutputRef::LogTimestamp(val.to_owned()));
            }
        }
    }

    // 2. Explicit `receipt <hash-or-path>` or `receipt=<hash-or-path>`.
    for (idx, raw) in words.iter().enumerate() {
        let tok = trim_citation_punct(raw);
        let low = tok.to_ascii_lowercase();
        if let Some(rhs) = low
            .strip_prefix("receipt=")
            .or_else(|| low.strip_prefix("receipt:"))
            && !rhs.is_empty()
        {
            let orig_rhs = &tok[tok.len() - rhs.len()..];
            return Some(OutputRef::Receipt(orig_rhs.to_owned()));
        }
        if low == "receipt" && idx + 1 < words.len() {
            let next = trim_citation_punct(words[idx + 1]);
            if is_valid_receipt_citation(next) {
                return Some(OutputRef::Receipt(next.to_owned()));
            }
        }
    }

    // 3. Prefixed digest (`blake3:<hex>`, `sha256:<hex>`, `b3:<hex>`) or receipt file path.
    for raw in &words {
        let tok = trim_citation_punct(raw);
        let low = tok.to_ascii_lowercase();
        if (low.starts_with("blake3:") || low.starts_with("sha256:") || low.starts_with("b3:"))
            && tok.len() >= 10
        {
            return Some(OutputRef::Receipt(tok.to_owned()));
        }
        if (low.starts_with("receipts/") || low.contains("/receipt"))
            && (low.ends_with(".json") || low.ends_with(".ndjson"))
        {
            return Some(OutputRef::Receipt(tok.to_owned()));
        }
    }

    // 4. Bare RFC 3339 timestamp anywhere in the reason.
    for raw in &words {
        let tok = trim_citation_punct(raw);
        if parse_rfc3339_ms(tok).is_some() {
            return Some(OutputRef::LogTimestamp(tok.to_owned()));
        }
    }

    None
}

fn is_valid_receipt_citation(tok: &str) -> bool {
    if tok.is_empty() {
        return false;
    }
    let stripped = tok.trim_end_matches(['.', '…']);
    if stripped.len() >= 4 && stripped.bytes().all(|b| b.is_ascii_hexdigit()) {
        return true;
    }
    let low = tok.to_ascii_lowercase();
    low.starts_with("blake3:")
        || low.starts_with("sha256:")
        || low.starts_with("b3:")
        || tok.contains('/')
        || tok.ends_with(".json")
}

fn extract_kill_gate_id(s: &str) -> Option<String> {
    for raw in s.split_whitespace() {
        let tok = trim_citation_punct(raw);
        if let Some(rest) = tok.strip_prefix("KILL-")
            && !rest.is_empty()
            && rest
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
        {
            return Some(tok.to_owned());
        }
    }
    None
}

fn extract_decision_ref(s: &str) -> Option<String> {
    for raw in s.split_whitespace() {
        let tok = trim_citation_punct(raw);
        if (tok.starts_with("docs/adr/ADR-") && tok.ends_with(".md"))
            || tok.starts_with("ADR-")
            || tok.starts_with("DEC-")
            || (tok.starts_with("D-")
                && tok.len() >= 3
                && tok[2..].bytes().all(|b| b.is_ascii_digit()))
        {
            return Some(tok.to_owned());
        }
    }
    None
}

fn extract_bead_id_token(s: &str) -> Option<String> {
    for raw in s.split_whitespace() {
        let tok = trim_citation_punct(raw);
        if is_bead_key_token(tok) {
            return Some(tok.to_owned());
        }
    }
    None
}

fn is_bead_key_token(tok: &str) -> bool {
    if tok.len() < 4 {
        return false;
    }
    let prefixes = [
        "frob-", "BD-", "SPEC-", "VERBS-", "FD-", "WP-", "STD-", "BEAD-", "AU-", "UBR-", "NFp",
    ];
    if prefixes.iter().any(|p| tok.starts_with(p)) {
        return tok
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    }
    // `N<digits>[a-z0-9]*-<digits|letters>` (e.g. N38b-03, N40-04, N00-08, N41-PM).
    if let Some(rest) = tok.strip_prefix('N')
        && let Some((lhs, rhs)) = rest.split_once('-')
        && !lhs.is_empty()
        && !rhs.is_empty()
        && lhs.as_bytes()[0].is_ascii_digit()
        && lhs.bytes().all(|b| b.is_ascii_alphanumeric())
        && rhs.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return true;
    }
    false
}

fn has_envelope_row_id(s: &str) -> bool {
    for raw in s.split_whitespace() {
        let tok = trim_citation_punct(raw);
        if let Some(digits) = tok.strip_prefix('R')
            && !digits.is_empty()
            && digits.bytes().all(|b| b.is_ascii_digit())
        {
            return true;
        }
    }
    false
}

fn trim_citation_punct(tok: &str) -> &str {
    tok.trim_matches(|c: char| {
        matches!(
            c,
            ',' | ';' | '(' | ')' | '[' | ']' | '"' | '\'' | '`' | '<' | '>'
        )
    })
    .trim_end_matches(':')
}

fn extract_bracket_key(title: &str) -> Option<String> {
    let t = title.trim_start();
    let rest = t.strip_prefix('[')?;
    let end = rest.find(']')?;
    let key = rest[..end].trim();
    if key.is_empty() || key.contains(char::is_whitespace) {
        None
    } else {
        Some(key.to_owned())
    }
}

// ============================================================================
// Check 2: Own test (`foreign-test`)
// ============================================================================

fn build_key_owner_map(beads: &[ExportedBead]) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for b in beads {
        for k in b.keys() {
            map.insert(k.to_ascii_lowercase(), b.id.clone());
            map.insert(k.to_ascii_lowercase().replace('-', "_"), b.id.clone());
        }
    }
    map
}

fn check_own_test(
    bead: &ExportedBead,
    cited_full: &str,
    cited_token: &str,
    catalog: &TestCatalog,
    all_bead_keys: &BTreeMap<String, String>,
) -> Option<String> {
    // 1. Existence check (when catalog enforces existence).
    if catalog.enforce_existence && !catalog.contains_test(cited_token) {
        return Some(format!(
            "cited test `{cited_token}` does not exist in test catalog"
        ));
    }

    // 2. Explicit owner binding in catalog (e.g. script header `# bead=<KEY>`).
    if let Some(owner) = catalog.owner_of(cited_token) {
        let belongs_to_self = bead.keys().iter().any(|k| k.eq_ignore_ascii_case(owner));
        if belongs_to_self {
            return None;
        }
        return Some(format!(
            "cited test `{cited_token}` is bound to `{owner}`, not `{}`",
            bead.id
        ));
    }

    // 3. Check whether the test token explicitly embeds ANOTHER bead's key (while not this bead's).
    let bead_keys_low: BTreeSet<String> = bead
        .keys()
        .into_iter()
        .flat_map(|k| {
            let l = k.to_ascii_lowercase();
            let u = l.replace('-', "_");
            [l, u]
        })
        .collect();

    let tok_low = cited_token.to_ascii_lowercase();
    let full_low = cited_full.to_ascii_lowercase();

    for (key_low, owner_id) in all_bead_keys {
        if owner_id == &bead.id || key_low.len() < 4 {
            continue;
        }
        if contains_token_match(&tok_low, key_low) {
            return Some(format!(
                "cited test `{cited_token}` carries another bead's key `{key_low}` (owner `{owner_id}`)"
            ));
        }
    }

    // 4. Positive binding to this bead:
    //    (a) cited test or command carries this bead's key, OR
    //    (b) this bead's own test plan names the cited test token, OR
    //    (c) this bead carries a gate that the cited command explicitly targets.
    if bead_keys_low.iter().any(|k| {
        k.len() >= 3 && (contains_token_match(&tok_low, k) || contains_token_match(&full_low, k))
    }) {
        return None;
    }

    let plan_low = bead.test_plan.to_ascii_lowercase();
    if !plan_low.is_empty() && contains_token_match(&plan_low, &tok_low) {
        return None;
    }
    if let Some(stem) = cited_token.rsplit("::").next()
        && stem.len() >= 3
        && !plan_low.is_empty()
        && contains_token_match(&plan_low, &stem.to_ascii_lowercase())
    {
        return None;
    }
    if let Some(ref gate) = bead.gate
        && contains_token_match(&full_low, &gate.to_ascii_lowercase())
    {
        return None;
    }

    Some(format!(
        "cited test `{cited_token}` is not bound to `{}` by header, name, or test plan",
        bead.id
    ))
}

fn contains_token_match(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let hb = haystack.as_bytes();
    let nb = needle.as_bytes();
    let mut start = 0usize;
    while let Some(pos) = haystack[start..].find(needle) {
        let abs = start + pos;
        let end = abs + nb.len();
        let left_ok = abs == 0 || !is_ident_char(hb[abs - 1]);
        let right_ok = end == hb.len() || !is_ident_char(hb[end]);
        if left_ok && right_ok {
            return true;
        }
        start = abs + 1;
    }
    false
}

fn is_ident_char(b: u8) -> bool {
    b.is_ascii_alphanumeric()
}

// ============================================================================
// Check 3 & 4: Own output (`no-output`) & other session (`self-closed`)
// ============================================================================

struct ResolvedOutput {
    recorded_by: Option<String>,
    extra_implementers: Vec<String>,
}

struct OutputRejection {
    detail: String,
    observed_recorded_by: Option<String>,
}

fn check_own_output(
    bead: &ExportedBead,
    kind: CloseReasonKind,
    out_ref: &OutputRef,
    logs: &[BeadLogEntry],
    receipts: &[ReceiptRecord],
    ancestor_commits: Option<&BTreeSet<String>>,
) -> Result<ResolvedOutput, OutputRejection> {
    match out_ref {
        OutputRef::LogTimestamp(ts) => {
            check_log_line_output(bead, kind, ts, logs, receipts, ancestor_commits)
        }
        OutputRef::Receipt(tok) => {
            check_receipt_output(bead, kind, tok, logs, receipts, ancestor_commits)
        }
    }
}

fn check_log_line_output(
    bead: &ExportedBead,
    kind: CloseReasonKind,
    ts: &str,
    logs: &[BeadLogEntry],
    receipts: &[ReceiptRecord],
    ancestor_commits: Option<&BTreeSet<String>>,
) -> Result<ResolvedOutput, OutputRejection> {
    let target_ms = parse_rfc3339_ms(ts);
    let matched = logs.iter().find(|entry| {
        entry.ts.as_deref().is_some_and(|ets| {
            ets.trim().eq_ignore_ascii_case(ts.trim())
                || (target_ms.is_some() && parse_rfc3339_ms(ets) == target_ms)
        })
    });
    let Some(entry) = matched else {
        return Err(OutputRejection {
            detail: format!("cited bead-log line `{ts}` not found for `{}`", bead.id),
            observed_recorded_by: None,
        });
    };

    // Only `gate-record` lines may close a bead (`implement`, `blocked`, `unblocked`, `note` cannot).
    // Do not treat a non-closing line's session (e.g. an `implement` author) as the closing session.
    if !entry.is_gate_record() {
        return Err(OutputRejection {
            detail: format!(
                "cited bead-log line `{ts}` has event `{}` (only `gate-record` lines may close a bead)",
                entry.event
            ),
            observed_recorded_by: None,
        });
    }

    // If the line names a bead explicitly, it must match this bead.
    if let Some(ref line_bead) = entry.bead
        && !bead
            .keys()
            .iter()
            .any(|k| k.eq_ignore_ascii_case(line_bead.trim()))
    {
        return Err(OutputRejection {
            detail: format!(
                "cited bead-log line `{ts}` belongs to `{line_bead}`, not `{}`",
                bead.id
            ),
            observed_recorded_by: None,
        });
    }

    // Commit ancestry check when ancestor set is supplied.
    if let (Some(anc), Some(c)) = (ancestor_commits, entry.commit.as_deref())
        && !anc.contains(c)
    {
        return Err(OutputRejection {
            detail: format!(
                "cited bead-log line `{ts}` commit `{c}` is not an ancestor of the close"
            ),
            observed_recorded_by: entry.recorded_by.clone(),
        });
    }

    let verdict = entry
        .verdict
        .as_deref()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    match kind {
        CloseReasonKind::Pass => {
            if verdict != "pass" {
                return Err(OutputRejection {
                    detail: format!(
                        "`pass` close cites gate-record line `{ts}` with verdict `{verdict}` (required `pass`)"
                    ),
                    observed_recorded_by: entry.recorded_by.clone(),
                });
            }
        }
        CloseReasonKind::Recorded => {
            if verdict != "fail" {
                return Err(OutputRejection {
                    detail: format!(
                        "`recorded` close cites gate-record line `{ts}` with verdict `{verdict}` (required `fail`)"
                    ),
                    observed_recorded_by: entry.recorded_by.clone(),
                });
            }
            let Some(ref rec_tok) = entry.receipt else {
                return Err(OutputRejection {
                    detail: format!(
                        "`recorded` close gate-record line `{ts}` cites no receipt proving all controls caught"
                    ),
                    observed_recorded_by: entry.recorded_by.clone(),
                });
            };
            let Some(rec) = receipts.iter().find(|r| r.matches_token(rec_tok)) else {
                return Err(OutputRejection {
                    detail: format!(
                        "`recorded` close gate-record line `{ts}` receipt `{rec_tok}` does not resolve"
                    ),
                    observed_recorded_by: entry.recorded_by.clone(),
                });
            };
            if !rec.all_controls_caught() {
                return Err(OutputRejection {
                    detail: format!(
                        "`recorded` close receipt `{rec_tok}` does not show every listed control `caught`"
                    ),
                    observed_recorded_by: entry.recorded_by.clone(),
                });
            }
        }
        _ => {}
    }

    Ok(ResolvedOutput {
        recorded_by: entry.recorded_by.clone(),
        extra_implementers: entry.implemented_by.clone(),
    })
}

fn check_receipt_output(
    bead: &ExportedBead,
    kind: CloseReasonKind,
    tok: &str,
    logs: &[BeadLogEntry],
    receipts: &[ReceiptRecord],
    ancestor_commits: Option<&BTreeSet<String>>,
) -> Result<ResolvedOutput, OutputRejection> {
    // Also check if a `gate-record` bead log line directly references this receipt.
    let linked_log = logs.iter().find(|entry| {
        entry.is_gate_record()
            && entry
                .receipt
                .as_deref()
                .is_some_and(|r| receipt_tokens_match(r, tok))
    });

    let receipt = receipts.iter().find(|r| r.matches_token(tok));

    // If neither receipt nor a linked `gate-record` line exists -> reject.
    let Some(rec) = receipt else {
        if let Some(entry) = linked_log {
            // For `recorded`, the receipt itself MUST exist so controls can be verified caught.
            if kind == CloseReasonKind::Recorded {
                return Err(OutputRejection {
                    detail: format!(
                        "`recorded` close receipt `{tok}` does not resolve to verify controls caught"
                    ),
                    observed_recorded_by: entry.recorded_by.clone(),
                });
            }
            let verdict = entry
                .verdict
                .as_deref()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            if verdict != "pass" {
                return Err(OutputRejection {
                    detail: format!(
                        "`pass` close linked gate-record line has verdict `{verdict}` (required `pass`)"
                    ),
                    observed_recorded_by: entry.recorded_by.clone(),
                });
            }
            return Ok(ResolvedOutput {
                recorded_by: entry.recorded_by.clone(),
                extra_implementers: entry.implemented_by.clone(),
            });
        }
        return Err(OutputRejection {
            detail: format!("cited receipt `{tok}` does not exist or parse"),
            observed_recorded_by: None,
        });
    };

    // Receipt must name this bead (directly or via a linked gate-record line in this bead's log).
    if !rec.names_bead(bead) && linked_log.is_none() {
        return Err(OutputRejection {
            detail: format!("cited receipt `{tok}` does not name bead `{}`", bead.id),
            observed_recorded_by: rec.recorded_by.clone(),
        });
    }

    // Commit ancestry check when ancestor set is supplied.
    let commit = rec
        .commit
        .as_deref()
        .or_else(|| linked_log.and_then(|l| l.commit.as_deref()));
    if let (Some(anc), Some(c)) = (ancestor_commits, commit)
        && !anc.contains(c)
    {
        return Err(OutputRejection {
            detail: format!("cited receipt `{tok}` commit `{c}` is not an ancestor of the close"),
            observed_recorded_by: rec
                .recorded_by
                .clone()
                .or_else(|| linked_log.and_then(|l| l.recorded_by.clone())),
        });
    }

    let verdict = linked_log
        .and_then(|l| l.verdict.as_deref())
        .or(rec.verdict.as_deref())
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let rec_by = linked_log
        .and_then(|l| l.recorded_by.clone())
        .or_else(|| rec.recorded_by.clone());
    let mut extra_impls = rec.implemented_by.clone();
    if let Some(l) = linked_log {
        extra_impls.extend(l.implemented_by.clone());
    }

    match kind {
        CloseReasonKind::Pass => {
            if verdict != "pass" {
                return Err(OutputRejection {
                    detail: format!(
                        "`pass` close receipt `{tok}` has verdict `{verdict}` (required `pass`)"
                    ),
                    observed_recorded_by: rec_by,
                });
            }
        }
        CloseReasonKind::Recorded => {
            let Some(l) = linked_log else {
                return Err(OutputRejection {
                    detail: format!(
                        "`recorded` close receipt `{tok}` has no `gate-record` line with verdict `fail`"
                    ),
                    observed_recorded_by: rec_by,
                });
            };
            let lv = l
                .verdict
                .as_deref()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            if lv != "fail" {
                return Err(OutputRejection {
                    detail: format!(
                        "`recorded` close gate-record line has verdict `{lv}` (required `fail`)"
                    ),
                    observed_recorded_by: rec_by,
                });
            }
            if !rec.all_controls_caught() {
                return Err(OutputRejection {
                    detail: format!(
                        "`recorded` close receipt `{tok}` does not show every listed control `caught`"
                    ),
                    observed_recorded_by: rec_by,
                });
            }
        }
        _ => {}
    }

    Ok(ResolvedOutput {
        recorded_by: rec_by,
        extra_implementers: extra_impls,
    })
}

fn collect_implementing_sessions(bead: &ExportedBead, logs: &[BeadLogEntry]) -> Vec<String> {
    let mut sessions = Vec::new();
    let mut push = |s: &str| {
        for part in s.split(',') {
            let t = part.trim();
            if !t.is_empty() && !sessions.iter().any(|e: &String| e.eq_ignore_ascii_case(t)) {
                sessions.push(t.to_owned());
            }
        }
    };
    for s in &bead.implemented_by {
        push(s);
    }
    if let Some(ref a) = bead.assignee {
        push(a);
    }
    for entry in logs {
        for s in &entry.implemented_by {
            push(s);
        }
        if entry.is_implement()
            && let Some(ref rec) = entry.recorded_by
        {
            push(rec);
        }
    }
    sessions
}

fn is_self_closed(recorded_by: &str, implementers: &[String]) -> bool {
    if recorded_by.trim().is_empty() || implementers.is_empty() {
        return false;
    }
    let csv = implementers.join(",");
    is_session_implementer(recorded_by, &csv)
}

// ============================================================================
// Check 5: Close-reason normalizer
// ============================================================================

/// Normalize a close reason for duplicate/template detection (`N38b-03` check 5):
/// lower-cases text and replaces timestamps, hashes, paths, program IDs, and numbers
/// with canonical placeholders while keeping distinct non-numeric test names distinguishable.
#[must_use]
pub fn normalize_close_reason(raw: &str) -> String {
    let mut out_tokens: Vec<String> = Vec::new();
    let mut prev_was_hash_label = false;
    for raw_tok in raw.split_whitespace() {
        let lower = raw_tok.to_ascii_lowercase();
        let (lead, core, trail) = split_edge_punct(&lower);
        if core.is_empty() {
            if !lower.is_empty() {
                out_tokens.push(lower);
            }
            prev_was_hash_label = false;
            continue;
        }
        let replaced = normalize_core_token(core, prev_was_hash_label);
        let core_clean = core.trim_end_matches(':');
        prev_was_hash_label =
            matches!(core_clean, "receipt" | "hash" | "digest" | "commit" | "sha");
        out_tokens.push(format!("{lead}{replaced}{trail}"));
    }
    out_tokens.join(" ")
}

fn split_edge_punct(s: &str) -> (&str, &str, &str) {
    let is_edge = |c: char| matches!(c, ',' | ';' | '(' | ')' | '[' | ']' | '"' | '\'' | '`');
    let start = s
        .char_indices()
        .find(|(_, c)| !is_edge(*c))
        .map_or(s.len(), |(i, _)| i);
    let end = s
        .char_indices()
        .rev()
        .find(|(_, c)| !is_edge(*c))
        .map_or(start, |(i, c)| i + c.len_utf8());
    (&s[..start], &s[start..end], &s[end..])
}

fn normalize_core_token(tok: &str, after_hash_label: bool) -> String {
    // Handle trailing colon on type prefix (`pass:`, `recorded:`, etc.) cleanly.
    if let Some(stem) = tok.strip_suffix(':')
        && CloseReasonKind::parse(stem).is_some()
    {
        return tok.to_owned();
    }
    // 1. Timestamps (RFC 3339).
    if parse_rfc3339_ms(tok).is_some() {
        return "<ts>".to_owned();
    }
    // 2. Prefixed hashes (`blake3:...`, `sha256:...`, `b3:...`).
    if (tok.starts_with("blake3:") || tok.starts_with("sha256:") || tok.starts_with("b3:"))
        && tok.len() >= 10
    {
        return "<hash>".to_owned();
    }
    // 3. E2E test script path: keep script name stem (with digits collapsed to `<num>`)
    //    so two beads citing distinct E2E scripts stay distinct while `ka_501.sh` == `ka_502.sh`.
    if let Some(rest) = tok.strip_prefix("scripts/e2e/")
        && rest.ends_with(".sh")
    {
        return format!("scripts/e2e/{}", collapse_digits(rest));
    }
    // 4. Any other path (receipts, ADRs, logs, source paths).
    if tok.contains('/') {
        return "<path>".to_owned();
    }
    // 5. Program identifiers (`frob-...`, `bd-...`, `gate-...`, `kill-...`, `adr-...`, `ka-...`,
    //    `cx-...`, `nc-...`, `wp-...`, `pilot-...`, `n38b-03`, etc.).
    if is_normalized_program_id(tok) {
        return "<id>".to_owned();
    }
    // 6. Bare hex hash tokens (>= 4 hex chars with at least one digit, or any >= 4 hex token
    //    immediately after `receipt`/`hash`/`digest`/`commit`, with optional trailing `...`/`…`).
    let hex_cand = tok.trim_end_matches(['.', '…']);
    if hex_cand.len() >= 4
        && hex_cand.bytes().all(|b| b.is_ascii_hexdigit())
        && (after_hash_label || hex_cand.bytes().any(|b| b.is_ascii_digit()))
    {
        return "<hash>".to_owned();
    }
    // 7. Pure numbers (integers or decimals).
    if tok.bytes().any(|b| b.is_ascii_digit())
        && tok
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'+'))
    {
        return "<num>".to_owned();
    }
    // 8. Identifiers containing embedded digits (e.g. `ka_501`, `ka_502`, `r3`, `bd_001`).
    if tok.bytes().any(|b| b.is_ascii_digit()) {
        return collapse_digits(tok);
    }
    tok.to_owned()
}

fn is_normalized_program_id(tok: &str) -> bool {
    let prefixes = [
        "frob-", "bd-", "gate-", "kill-", "adr-", "dec-", "ka-", "cx-", "nc-", "wp-", "pilot-",
        "bet-", "spec-", "fd-", "bead-", "au-", "ubr-", "std-",
    ];
    if prefixes.iter().any(|p| tok.starts_with(p)) && tok.len() >= 4 {
        return true;
    }
    if let Some(rest) = tok.strip_prefix('n')
        && let Some((lhs, rhs)) = rest.split_once('-')
        && !lhs.is_empty()
        && !rhs.is_empty()
        && lhs.as_bytes()[0].is_ascii_digit()
        && lhs.bytes().all(|b| b.is_ascii_alphanumeric())
        && rhs.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return true;
    }
    false
}

fn collapse_digits(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_digits = false;
    for ch in s.chars() {
        if ch.is_ascii_digit() {
            if !in_digits {
                out.push_str("<num>");
                in_digits = true;
            }
        } else {
            in_digits = false;
            out.push(ch);
        }
    }
    out
}

// ============================================================================
// Check 6: Burst detection (> 5 closes by one session inside 60 seconds)
// ============================================================================

fn detect_bursts(by_session: BTreeMap<String, Vec<(i64, String, String)>>) -> Vec<BurstWarning> {
    let mut bursts = Vec::new();
    for (session, mut events) in by_session {
        events.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.2.cmp(&b.2)));
        let n = events.len();
        let mut i = 0usize;
        while i < n {
            // Expand window `[i..=j]` while `events[j].0 - events[i].0 <= BURST_WINDOW_MS`.
            let mut j = i;
            while j + 1 < n && events[j + 1].0 - events[i].0 <= BURST_WINDOW_MS {
                j += 1;
            }
            let count = j - i + 1;
            if count > BURST_MAX_CLOSES {
                let mut beads: Vec<String> = events[i..=j].iter().map(|e| e.2.clone()).collect();
                beads.sort();
                bursts.push(BurstWarning {
                    session: session.clone(),
                    start_ts: events[i].1.clone(),
                    end_ts: events[j].1.clone(),
                    duration_ms: events[j].0 - events[i].0,
                    count,
                    beads,
                });
                // Non-overlapping cluster advance so 87 closes in 12 s produce 1 burst (not 82).
                i = j + 1;
            } else {
                i += 1;
            }
        }
    }
    bursts.sort_by(|a, b| {
        a.session
            .cmp(&b.session)
            .then_with(|| a.start_ts.cmp(&b.start_ts))
    });
    bursts
}

// ============================================================================
// Bead logs & receipts loaders
// ============================================================================

fn load_bead_logs(bead: &ExportedBead, opts: &CloseAuditOptions<'_>) -> Vec<BeadLogEntry> {
    let mut entries = Vec::new();
    // 1. In-memory logs (match any bead key).
    for k in bead.keys() {
        if let Some(list) = opts.in_memory_logs.get(&k) {
            entries.extend(list.clone());
        }
    }
    // 2. Disk logs under `logs_dir` or `<root>/docs/delivery/logs`.
    let dir = opts
        .logs_dir
        .map(Path::to_path_buf)
        .or_else(|| opts.root.map(|r| r.join(DEFAULT_BEAD_LOGS_DIR)));
    if let Some(logs_dir) = dir {
        let mut seen_paths = BTreeSet::new();
        for k in bead.keys() {
            let p = logs_dir.join(format!("{k}.ndjson"));
            if seen_paths.insert(p.clone())
                && let Ok(raw) = fs::read_to_string(&p)
            {
                entries.extend(parse_bead_log_ndjson(&raw));
            }
        }
    }
    entries
}

/// Parse lines of a per-bead NDJSON log (`frob.beadlog/1` or `N38b-19` recorder lines).
#[must_use]
pub fn parse_bead_log_ndjson(raw: &str) -> Vec<BeadLogEntry> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        let Ok(val) = json::parse_strict(t) else {
            continue;
        };
        if val.as_object().is_none() {
            continue;
        }
        let event = opt_string(&val, "event")
            .or_else(|| opt_string(&val, "kind"))
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "gate-record".to_owned());
        let ts = opt_string(&val, "ts").or_else(|| opt_string(&val, "date"));
        let bead = opt_string(&val, "bead");
        let commit = opt_string(&val, "commit");
        let verdict = opt_string(&val, "verdict");
        let recorded_by = opt_string(&val, "recorded_by").or_else(|| opt_string(&val, "session"));
        let implemented_by = extract_string_list(&val, "implemented_by");
        let receipt = opt_string(&val, "receipt")
            .or_else(|| opt_string(&val, "receipt_hash"))
            .or_else(|| opt_string(&val, "state_hash"));
        let gate = opt_string(&val, "gate");
        let cause = opt_string(&val, "cause");
        out.push(BeadLogEntry {
            event,
            bead,
            ts,
            commit,
            verdict,
            recorded_by,
            implemented_by,
            receipt,
            gate,
            cause,
        });
    }
    out
}

fn load_disk_receipts(opts: &CloseAuditOptions<'_>) -> Vec<ReceiptRecord> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(d) = opts.receipts_dir {
        dirs.push(d.to_path_buf());
    }
    if let Some(root) = opts.root {
        dirs.push(root.join("receipts"));
        dirs.push(root.join("receipts/gates"));
        dirs.push(root.join("receipts/pilots"));
        dirs.push(root.join("target/gauntlet/receipts"));
    }
    let mut seen_files = BTreeSet::new();
    let mut out = Vec::new();
    for dir in dirs {
        collect_receipt_files(&dir, opts.root, &mut seen_files, &mut out);
    }
    out
}

fn collect_receipt_files(
    dir: &Path,
    root: Option<&Path>,
    seen: &mut BTreeSet<PathBuf>,
    out: &mut Vec<ReceiptRecord>,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.filter_map(Result::ok).map(|e| e.path()).collect();
    paths.sort();
    for p in paths {
        if !p.is_file() || p.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        if !seen.insert(p.clone()) {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&p) else {
            continue;
        };
        let Ok(val) = json::parse_strict(&raw) else {
            continue;
        };
        if val.as_object().is_none() {
            continue;
        }
        let mut aliases = Vec::new();
        if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
            aliases.push(stem.to_owned());
        }
        if let Some(r) = root
            && let Ok(rel) = p.strip_prefix(r)
        {
            aliases.push(rel.to_string_lossy().into_owned());
        }
        let id = opt_string(&val, "receipt_hash")
            .or_else(|| opt_string(&val, "hash"))
            .or_else(|| opt_string(&val, "blake3"))
            .or_else(|| opt_string(&val, "id"))
            .or_else(|| aliases.first().cloned())
            .unwrap_or_default();
        let mut beads = extract_string_list(&val, "beads");
        if let Some(b) = opt_string(&val, "bead")
            && !b.trim().is_empty()
            && !beads.iter().any(|e| e.eq_ignore_ascii_case(&b))
        {
            beads.push(b);
        }
        let commit = opt_string(&val, "commit");
        let verdict = opt_string(&val, "verdict");
        let recorded_by = opt_string(&val, "recorded_by").or_else(|| opt_string(&val, "session"));
        let implemented_by = extract_string_list(&val, "implemented_by");
        let controls = parse_receipt_controls(&val);
        out.push(ReceiptRecord {
            id,
            aliases,
            beads,
            commit,
            verdict,
            recorded_by,
            implemented_by,
            controls,
        });
    }
}

fn parse_receipt_controls(val: &JsonValue) -> Vec<ReceiptControlOutcome> {
    let mut out = Vec::new();
    let Some(ctrls) = val.get("controls") else {
        return out;
    };
    match ctrls {
        JsonValue::Array(arr) => {
            for item in arr {
                let id = opt_string(item, "id")
                    .or_else(|| opt_string(item, "control"))
                    .unwrap_or_default();
                let caught = item
                    .get("caught")
                    .and_then(JsonValue::as_bool)
                    .unwrap_or_else(|| {
                        opt_string(item, "outcome")
                            .or_else(|| opt_string(item, "status"))
                            .is_some_and(|s| s.eq_ignore_ascii_case("caught"))
                    });
                out.push(ReceiptControlOutcome { id, caught });
            }
        }
        JsonValue::Object(pairs) => {
            for (k, v) in pairs {
                let caught = v.as_bool().unwrap_or_else(|| {
                    v.as_str().is_some_and(|s| s.eq_ignore_ascii_case("caught"))
                });
                out.push(ReceiptControlOutcome {
                    id: k.clone(),
                    caught,
                });
            }
        }
        _ => {}
    }
    out
}

fn normalize_receipt_token(tok: &str) -> String {
    let low = tok.trim().to_ascii_lowercase();
    low.strip_prefix("blake3:")
        .or_else(|| low.strip_prefix("sha256:"))
        .or_else(|| low.strip_prefix("b3:"))
        .unwrap_or(&low)
        .to_owned()
}

fn receipt_tokens_match(a: &str, b: &str) -> bool {
    let na = normalize_receipt_token(a);
    let nb = normalize_receipt_token(b);
    if na == nb {
        return true;
    }
    let sa = na.trim_end_matches(['.', '…']);
    let sb = nb.trim_end_matches(['.', '…']);
    (sa.len() >= 4 && sa.bytes().all(|x| x.is_ascii_hexdigit()) && nb.starts_with(sa))
        || (sb.len() >= 4 && sb.bytes().all(|x| x.is_ascii_hexdigit()) && na.starts_with(sb))
}

// ============================================================================
// Workspace scanners (for TestCatalog::from_workspace_root)
// ============================================================================

fn extract_e2e_header_bead(src: &str) -> Option<String> {
    for line in src.lines().take(5) {
        if let Some(pos) = line.find("bead=") {
            let rest = &line[pos + 5..];
            let end = rest
                .find(|c: char| c.is_ascii_whitespace())
                .unwrap_or(rest.len());
            let key = rest[..end].trim();
            if !key.is_empty() {
                return Some(key.to_owned());
            }
        }
    }
    None
}

fn extract_rust_test_fn_names(src: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut saw_test_attr = false;
    for line in src.lines() {
        let t = line.trim();
        if t.starts_with("#[test") || t.contains("tokio::test") {
            saw_test_attr = true;
            continue;
        }
        if saw_test_attr {
            if t.starts_with('#') || t.is_empty() || t.starts_with("//") {
                continue;
            }
            if let Some(pos) = t.find("fn ") {
                let after = &t[pos + 3..];
                let end = after
                    .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                    .unwrap_or(after.len());
                let name = &after[..end];
                if !name.is_empty() {
                    out.push(name.to_owned());
                }
            }
            saw_test_attr = false;
        }
    }
    out
}

// ============================================================================
// Pure D0 RFC 3339 timestamp parser (UTC epoch milliseconds)
// ============================================================================

/// Parse an RFC 3339 timestamp (`YYYY-MM-DDTHH:MM:SS[.frac](Z|+HH:MM|-HH:MM)`) into UTC
/// epoch milliseconds. Pure D0 arithmetic, zero OS timezone dependence.
#[must_use]
pub fn parse_rfc3339_ms(s: &str) -> Option<i64> {
    let b = s.trim().as_bytes();
    if b.len() < 20 {
        return None;
    }
    if b[4] != b'-'
        || b[7] != b'-'
        || !matches!(b[10], b'T' | b't' | b' ')
        || b[13] != b':'
        || b[16] != b':'
    {
        return None;
    }
    let year: i64 = parse_uint_slice(&b[0..4])?;
    let month: u32 = parse_uint_slice(&b[5..7])? as u32;
    let day: u32 = parse_uint_slice(&b[8..10])? as u32;
    let hour: i64 = parse_uint_slice(&b[11..13])?;
    let min: i64 = parse_uint_slice(&b[14..16])?;
    let sec: i64 = parse_uint_slice(&b[17..19])?;

    if !(1..=12).contains(&month)
        || day == 0
        || day > days_in_month(year, month)
        || !(0..=23).contains(&hour)
        || !(0..=59).contains(&min)
        || !(0..=60).contains(&sec)
    {
        return None;
    }

    let mut idx = 19usize;
    let mut millis: i64 = 0;
    if idx < b.len() && b[idx] == b'.' {
        idx += 1;
        let frac_start = idx;
        while idx < b.len() && b[idx].is_ascii_digit() {
            idx += 1;
        }
        if idx == frac_start {
            return None;
        }
        let frac = &b[frac_start..idx];
        let d0 = i64::from(frac[0] - b'0');
        let d1 = if frac.len() >= 2 {
            i64::from(frac[1] - b'0')
        } else {
            0
        };
        let d2 = if frac.len() >= 3 {
            i64::from(frac[2] - b'0')
        } else {
            0
        };
        millis = d0 * 100 + d1 * 10 + d2;
    }

    if idx >= b.len() {
        return None;
    }
    let tz_offset_secs: i64 = match b[idx] {
        b'Z' | b'z' => {
            if idx + 1 != b.len() {
                return None;
            }
            0
        }
        b'+' | b'-' => {
            let sign: i64 = if b[idx] == b'+' { 1 } else { -1 };
            if idx + 6 != b.len() || b[idx + 3] != b':' {
                return None;
            }
            let oh: i64 = parse_uint_slice(&b[idx + 1..idx + 3])?;
            let om: i64 = parse_uint_slice(&b[idx + 4..idx + 6])?;
            if !(0..=23).contains(&oh) || !(0..=59).contains(&om) {
                return None;
            }
            sign * (oh * 3600 + om * 60)
        }
        _ => return None,
    };

    let days = days_from_civil(year, month, day);
    let secs = days
        .checked_mul(86_400)?
        .checked_add(hour * 3600 + min * 60 + sec)?
        .checked_sub(tz_offset_secs)?;
    secs.checked_mul(1000)?.checked_add(millis)
}

fn parse_uint_slice(bytes: &[u8]) -> Option<i64> {
    let mut acc: i64 = 0;
    for &b in bytes {
        if !b.is_ascii_digit() {
            return None;
        }
        acc = acc.checked_mul(10)?.checked_add(i64::from(b - b'0'))?;
    }
    Some(acc)
}

fn is_leap_year(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

/// Howard Hinnant's civil-to-days algorithm (days since 1970-01-01).
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = i64::from(month);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

// ============================================================================
// Attached exit-review CLI driver (`examples/close_audit.rs`, `scripts/exit/close-audit.sh`)
// ============================================================================

fn is_valid_milestone(s: &str) -> bool {
    matches!(
        s,
        "M0" | "M1" | "M2" | "M3" | "M4" | "M5" | "M6" | "M7" | "M8"
    )
}

fn print_cli_usage<W: Write>(out: &mut W) {
    let _ = writeln!(
        out,
        "usage: close_audit <M0..M8> [--root <dir>] [--export <path>] [--logs <dir>] [--receipts <dir>] [--out <path>] [--json] [--fail-on-findings]"
    );
}

/// Dispatch the `close_audit` example CLI (`crates/frob-conformance/examples/close_audit.rs`,
/// wrapped by `scripts/exit/close-audit.sh`, `N38b-03` / `N40-05` §5a).
///
/// Writes `target/gauntlet/close_audit.json` (or `--out`) and emits pure canonical `N40-05` §5a
/// attached-check JSON (`{blocks, check, milestone, report_path, section, warnings}`) when given
/// `--json` (or the Markdown section without `--json`), with zero libtest framing.
///
/// Exit codes:
/// - `Ok(())` (0): audit completed (blocking findings are reported in `blocks[]`, unless
///   `--fail-on-findings` is also passed).
/// - `Err(1)`: unreadable/malformed export (`export-format-unreadable`), I/O error, or findings
///   present with `--fail-on-findings`.
/// - `Err(2)`: usage or argument error.
pub fn run_cli<W1: Write, W2: Write>(
    args: &[String],
    stdout: &mut W1,
    stderr: &mut W2,
) -> Result<(), u8> {
    if args.is_empty() {
        print_cli_usage(stderr);
        return Err(2);
    }

    let mut milestone: Option<String> = None;
    let mut root: Option<PathBuf> = None;
    let mut export_path: Option<PathBuf> = None;
    let mut logs_dir: Option<PathBuf> = None;
    let mut receipts_dir: Option<PathBuf> = None;
    let mut out_path: Option<PathBuf> = None;
    let mut json_mode = false;
    let mut fail_on_findings = false;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                print_cli_usage(stdout);
                return Ok(());
            }
            "--root" => {
                i += 1;
                let Some(val) = args.get(i).filter(|s| !s.is_empty()) else {
                    let _ = writeln!(stderr, "close-audit: --root requires a non-empty path");
                    print_cli_usage(stderr);
                    return Err(2);
                };
                root = Some(PathBuf::from(val));
            }
            "--export" => {
                i += 1;
                let Some(val) = args.get(i).filter(|s| !s.is_empty()) else {
                    let _ = writeln!(stderr, "close-audit: --export requires a non-empty path");
                    print_cli_usage(stderr);
                    return Err(2);
                };
                export_path = Some(PathBuf::from(val));
            }
            "--logs" => {
                i += 1;
                let Some(val) = args.get(i).filter(|s| !s.is_empty()) else {
                    let _ = writeln!(stderr, "close-audit: --logs requires a non-empty directory");
                    print_cli_usage(stderr);
                    return Err(2);
                };
                logs_dir = Some(PathBuf::from(val));
            }
            "--receipts" => {
                i += 1;
                let Some(val) = args.get(i).filter(|s| !s.is_empty()) else {
                    let _ = writeln!(
                        stderr,
                        "close-audit: --receipts requires a non-empty directory"
                    );
                    print_cli_usage(stderr);
                    return Err(2);
                };
                receipts_dir = Some(PathBuf::from(val));
            }
            "--out" => {
                i += 1;
                let Some(val) = args.get(i).filter(|s| !s.is_empty()) else {
                    let _ = writeln!(stderr, "close-audit: --out requires a non-empty path");
                    print_cli_usage(stderr);
                    return Err(2);
                };
                out_path = Some(PathBuf::from(val));
            }
            "--json" => json_mode = true,
            "--fail-on-findings" => fail_on_findings = true,
            tok if tok.starts_with('-') => {
                let _ = writeln!(stderr, "close-audit: unknown argument '{tok}'");
                print_cli_usage(stderr);
                return Err(2);
            }
            tok => {
                if !is_valid_milestone(tok) {
                    let _ = writeln!(
                        stderr,
                        "close-audit: invalid milestone '{tok}' (expected M0..M8)"
                    );
                    print_cli_usage(stderr);
                    return Err(2);
                }
                if milestone.is_some() {
                    let _ = writeln!(stderr, "close-audit: duplicate milestone argument '{tok}'");
                    print_cli_usage(stderr);
                    return Err(2);
                }
                milestone = Some(tok.to_owned());
            }
        }
        i += 1;
    }

    let Some(milestone) = milestone else {
        let _ = writeln!(stderr, "close-audit: missing milestone (expected M0..M8)");
        print_cli_usage(stderr);
        return Err(2);
    };

    let root_dir =
        root.unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let export_file = export_path.unwrap_or_else(|| root_dir.join(DEFAULT_EXPORT_PATH));
    let report_file = out_path.unwrap_or_else(|| root_dir.join(DEFAULT_REPORT_PATH));

    let opts = CloseAuditOptions {
        root: Some(&root_dir),
        logs_dir: logs_dir.as_deref(),
        receipts_dir: receipts_dir.as_deref(),
        ..CloseAuditOptions::default()
    };

    let report = match audit_export_file(&export_file, &opts) {
        Ok(r) => r,
        Err(err) => {
            let _ = writeln!(stderr, "close-audit: {err}");
            return Err(1);
        }
    };

    if let Err(err) = write_close_audit_report(&report_file, &report) {
        let _ = writeln!(stderr, "close-audit: {err}");
        return Err(1);
    }

    let rel = report_file
        .strip_prefix(&root_dir)
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| report_file.display().to_string());

    let output = if json_mode {
        report.to_attached_exit_check_json(&milestone, &rel)
    } else {
        report.render_exit_section(&milestone, &rel)
    };
    if let Err(err) = stdout.write_all(output.as_bytes()) {
        let _ = writeln!(stderr, "close-audit: write stdout: {err}");
        return Err(1);
    }

    if fail_on_findings && !report.is_ok() {
        Err(1)
    } else {
        Ok(())
    }
}
