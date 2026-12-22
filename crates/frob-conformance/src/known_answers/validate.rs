#![deny(unsafe_code)]

//! Validation, eligibility computation, one-file enforcement, `same_as` auditing, and
//! plan-time count assertions for `known_answers.toml` (`N38a-12`, §38.6, Appendix M).
//!
//! Operates strictly on rows parsed by `frob_core::testkit::registry::KnownAnswers`
//! (single reader; zero duplicate parsers).
//!
//! Determinism class D0; prints nothing (rule L-7); zero `unsafe`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::Path;

use frob_core::testkit::registry::{
    ControlCell, Controls, KNOWN_ANSWERS_PATH, KnownAnswers, RegistryError, Relations, Row,
    Tolerance,
};

use crate::alloc::{AllocationLedger, validate_ka_rows};
use crate::known_answers::derivation::{DerivationFile, load_derivation_file};
use crate::known_answers::{
    PLAN_TIME_NO_CONTROL, PLAN_TIME_PRINTED_SAME_AS, PLAN_TIME_ROW_COUNT,
    PLAN_TIME_SEED_FIXTURE_PATH, PLAN_TIME_TIERS, PLAN_TIME_TO_SET, PRINTED_SAME_AS_PAIRS,
    ka_number, row_key,
};
use crate::pilots::{PilotRegister, RerunStatus, load_register, rerun_status_in};
use crate::reasons::HarnessReason;
use crate::tiers::{Site, Tier};

/// Maximum plan-time known-answer numeric identifier (`KA-835`).
pub const PLAN_TIME_MAX_ID: u64 = 835;

/// Complete partition of plan-time known-answer blocks (`KA-001`..=`KA-835`), one inclusive
/// range per chapter/sub-chapter registry bead (`§10` split into `N10-KA1` 37..=91,
/// `N10-KA2` 92..=141, `N10-KA3` 142..=190). Mirrors `PLAN_TIME_CX_CHAPTERS` so M0 chapter
/// registries (`N21-KA`, `N32-KA`, `N33-KA`, `N34-KA`, `N36-KA`) can land before M1+ chapter
/// blocks while any hole inside an entered block is still refused.
pub const PLAN_TIME_KA_BLOCKS: &[(u64, u64)] = &[
    (1, 2),
    (3, 8),
    (9, 16),
    (17, 18),
    (19, 26),
    (27, 32),
    (33, 36),
    (37, 91),
    (92, 141),
    (142, 190),
    (191, 206),
    (207, 227),
    (228, 260),
    (261, 292),
    (293, 337),
    (338, 364),
    (365, 386),
    (387, 425),
    (426, 464),
    (465, 524),
    (525, 552),
    (553, 575),
    (576, 593),
    (594, 623),
    (624, 658),
    (659, 669),
    (670, 679),
    (680, 706),
    (707, 720),
    (721, 736),
    (737, 754),
    (755, 766),
    (767, 780),
    (781, 784),
    (785, 805),
    (806, 826),
    (827, 835),
];

/// Return the plan-time chapter/bead ranges in [`PLAN_TIME_KA_BLOCKS`] that have zero entered
/// rows in `rows` so far.
#[must_use]
pub fn pending_ka_ranges(rows: &[Row]) -> Vec<(u64, u64)> {
    let present: BTreeSet<u64> = rows
        .iter()
        .filter_map(|r| (!r.id.is_empty()).then(|| ka_number(&r.id)).flatten())
        .collect();
    PLAN_TIME_KA_BLOCKS
        .iter()
        .copied()
        .filter(|&(lo, hi)| !present.range(lo..=hi).any(|_| true))
        .collect()
}

/// Validation or load error emitted by the known-answer registry module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KaError {
    pub file: String,
    pub row: Option<String>,
    pub reason: Option<HarnessReason>,
    pub message: String,
}

impl KaError {
    #[must_use]
    pub fn new(
        file: impl Into<String>,
        row: Option<String>,
        reason: Option<HarnessReason>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            file: file.into(),
            row,
            reason,
            message: message.into(),
        }
    }

    #[must_use]
    pub fn from_registry_error(err: RegistryError) -> Self {
        let reason = if err.message.contains("duplicate id") {
            Some(HarnessReason::Reused)
        } else if err.message.contains("out-of-order") {
            Some(HarnessReason::OutOfOrder)
        } else {
            None
        };
        Self {
            file: err.file,
            row: err.row,
            reason,
            message: err.message,
        }
    }
}

impl fmt::Display for KaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(reason) = self.reason {
            write!(f, "reason={} ", reason.as_str())?;
        }
        match &self.row {
            Some(r) => write!(f, "{}: row `{r}`: {}", self.file, self.message),
            None => write!(f, "{}: {}", self.file, self.message),
        }
    }
}

impl std::error::Error for KaError {}

/// Non-fatal harness flag raised on a known-answer row (e.g. `boundary-only`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KaFlag {
    pub row: String,
    pub reason: HarnessReason,
    pub message: String,
}

/// Computed eligibility state of a known-answer row (`N38a-12`, §38.6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Eligibility {
    Eligible,
    ObligationTolerance,
    ObligationControl,
    ObligationDerivation,
    ObligationRerun,
    FlaggedUnreconciled,
    Conditional(String),
}

impl Eligibility {
    /// Canonical string label used in reports and the G1 runner (`N38a-13`).
    #[must_use]
    pub fn label(&self) -> String {
        match self {
            Self::Eligible => "eligible".to_owned(),
            Self::ObligationTolerance => "obligation: tolerance".to_owned(),
            Self::ObligationControl => "obligation: control".to_owned(),
            Self::ObligationDerivation => "obligation: derivation".to_owned(),
            Self::ObligationRerun => "obligation: rerun".to_owned(),
            Self::FlaggedUnreconciled => "flagged: unreconciled".to_owned(),
            Self::Conditional(decision) => format!("conditional ({decision})"),
        }
    }

    #[must_use]
    pub const fn is_eligible(&self) -> bool {
        matches!(self, Self::Eligible)
    }

    #[must_use]
    pub const fn is_obligation(&self) -> bool {
        matches!(
            self,
            Self::ObligationTolerance
                | Self::ObligationControl
                | Self::ObligationDerivation
                | Self::ObligationRerun
        )
    }

    #[must_use]
    pub const fn is_conditional(&self) -> bool {
        matches!(self, Self::Conditional(_))
    }
}

impl fmt::Display for Eligibility {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.label())
    }
}

/// Per-row evaluation report returned by the validator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowReport {
    /// Canonical identifier for reports (`id` if non-empty, else `slug`).
    pub key: String,
    pub id: String,
    pub slug: String,
    pub tier: String,
    pub due: String,
    /// Primary computed eligibility state.
    pub eligibility: Eligibility,
    /// Complete set of active states (for example, a FACT row whose pilot reads `differs`
    /// carries both `ObligationRerun` and `FlaggedUnreconciled`).
    pub states: Vec<Eligibility>,
    /// True when the row has an unreconciled `printed` value or a `differs` pilot status.
    pub unreconciled: bool,
    /// Non-fatal harness flags (such as `HarnessReason::BoundaryOnly`).
    pub flags: Vec<HarnessReason>,
    /// Decision string when `eligibility` is `Eligibility::Conditional(d)`.
    pub conditional_decision: Option<String>,
    /// Body-only BLAKE3 digest of the row's derivation file when present on disk.
    pub derivation_hash: Option<String>,
}

impl RowReport {
    #[must_use]
    pub const fn is_eligible(&self) -> bool {
        self.eligibility.is_eligible()
    }

    #[must_use]
    pub const fn is_obligation(&self) -> bool {
        self.eligibility.is_obligation()
    }

    #[must_use]
    pub const fn is_conditional(&self) -> bool {
        self.eligibility.is_conditional()
    }

    #[must_use]
    pub const fn is_unreconciled(&self) -> bool {
        self.unreconciled
    }

    #[must_use]
    pub fn has_flag(&self, reason: HarnessReason) -> bool {
        self.flags.contains(&reason)
    }

    #[must_use]
    pub fn has_state(&self, state: &Eligibility) -> bool {
        self.states.iter().any(|s| s == state)
    }
}

/// Counts of rows by Gauntlet tier (`G0`–`G5`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TierCounts {
    pub g0: usize,
    pub g1: usize,
    pub g2: usize,
    pub g3: usize,
    pub g4: usize,
    pub g5: usize,
}

impl TierCounts {
    #[must_use]
    pub const fn total(&self) -> usize {
        self.g0 + self.g1 + self.g2 + self.g3 + self.g4 + self.g5
    }

    #[must_use]
    pub const fn as_pairs(&self) -> [(&'static str, usize); 6] {
        [
            ("G0", self.g0),
            ("G1", self.g1),
            ("G2", self.g2),
            ("G3", self.g3),
            ("G4", self.g4),
            ("G5", self.g5),
        ]
    }
}

/// Counts of rows by primary eligibility state.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EligibilityCounts {
    pub eligible: usize,
    pub obligation_tolerance: usize,
    pub obligation_control: usize,
    pub obligation_derivation: usize,
    pub obligation_rerun: usize,
    pub flagged_unreconciled: usize,
    pub conditional: usize,
}

impl EligibilityCounts {
    #[must_use]
    pub const fn total(&self) -> usize {
        self.eligible
            + self.obligation_tolerance
            + self.obligation_control
            + self.obligation_derivation
            + self.obligation_rerun
            + self.flagged_unreconciled
            + self.conditional
    }

    #[must_use]
    pub const fn obligations(&self) -> usize {
        self.obligation_tolerance
            + self.obligation_control
            + self.obligation_derivation
            + self.obligation_rerun
    }
}

/// One row carrying a non-empty `same_as` link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SameAsEntry {
    pub row_id: String,
    pub target_id: String,
    pub fixture: String,
    /// `true` when this pair carries a printed `≡` mark in Appendix M (the 14 plan-time pairs);
    /// `false` when it is registry-only.
    pub printed: bool,
}

impl SameAsEntry {
    #[must_use]
    pub const fn kind_label(&self) -> &'static str {
        if self.printed {
            "printed"
        } else {
            "registry-only"
        }
    }
}

/// Complete `same_as` report: row by row, split into printed and registry-only counts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SameAsReport {
    pub entries: Vec<SameAsEntry>,
    pub printed_count: usize,
    pub registry_only_count: usize,
    pub total_count: usize,
}

/// One row-level difference between two `same_as` reports or registry snapshots.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowChange {
    pub row_key: String,
    pub field: String,
    pub before: String,
    pub after: String,
}

/// Diff between two registry snapshots explaining every count change row by row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CountDiff {
    pub total_before: usize,
    pub total_after: usize,
    pub to_set_before: usize,
    pub to_set_after: usize,
    pub no_control_before: usize,
    pub no_control_after: usize,
    pub printed_same_as_before: usize,
    pub printed_same_as_after: usize,
    pub total_same_as_before: usize,
    pub total_same_as_after: usize,
    pub changes: Vec<RowChange>,
}

impl CountDiff {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }
}

/// Complete validation and accounting report for a known-answer registry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryReport {
    pub row_count: usize,
    pub to_set_count: usize,
    pub no_stated_control_count: usize,
    pub tier_counts: TierCounts,
    pub eligibility_counts: EligibilityCounts,
    pub same_as: SameAsReport,
    pub rows: Vec<RowReport>,
    pub flags: Vec<KaFlag>,
}

impl RegistryReport {
    #[must_use]
    pub fn row(&self, key: &str) -> Option<&RowReport> {
        self.rows
            .iter()
            .find(|r| r.key == key || r.id == key || (!r.slug.is_empty() && r.slug == key))
    }
}

/// Options controlling `validate_rows` and `load_and_validate`.
#[derive(Debug, Clone)]
pub struct ValidationOptions<'a> {
    /// Workspace or scratch root used for derivation lookup, pilot register lookup,
    /// and the one-file scan.
    pub root: &'a Path,
    /// Logical/relative registry path for error messages.
    pub file: &'a str,
    /// Previous commit's rows for append-only / no-renumbering verification.
    pub previous: Option<&'a [Row]>,
    /// Optional pilot register override; when `None`, loaded from `root` if present.
    pub pilots: Option<&'a PilotRegister>,
    /// Optional negative-control registry override; when `Some`, every listed `nc` is checked.
    pub controls: Option<&'a Controls>,
    /// Optional metamorphic-relation registry override; when `Some`, G3 rows are cross-checked.
    pub relations: Option<&'a Relations>,
    /// Optional allocation ledger override (`N38a-40`); when `None`, loaded from `root` if
    /// `crates/frob-conformance/registry/allocations.toml` exists.
    pub allocations: Option<&'a AllocationLedger>,
    /// Run the `ka-second-file` repository scan under `root`.
    pub check_second_files: bool,
    /// Enforce contiguity of plan-time IDs (`<= KA-835`) and amended block contiguity (`N38a-40`).
    pub check_contiguity: bool,
}

impl<'a> ValidationOptions<'a> {
    #[must_use]
    pub fn for_root(root: &'a Path) -> Self {
        Self {
            root,
            file: KNOWN_ANSWERS_PATH,
            previous: None,
            pilots: None,
            controls: None,
            relations: None,
            allocations: None,
            check_second_files: true,
            check_contiguity: true,
        }
    }
}

/// Returns `true` when `(row_id, target_id)` is one of the 14 printed `≡` shared-fixture
/// pairs of Appendix M.
#[must_use]
pub fn is_printed_same_as(row_id: &str, target_id: &str) -> bool {
    PRINTED_SAME_AS_PAIRS
        .iter()
        .any(|&(r, t)| r == row_id && t == target_id)
}

/// Returns `true` when a row states no negative control (`control.text` empty or starting with
/// `"none stated"` case-insensitively).
#[must_use]
pub fn is_no_stated_control(ctrl: &ControlCell) -> bool {
    let trimmed = ctrl.text.trim();
    trimmed.is_empty() || trimmed.to_ascii_lowercase().starts_with("none stated")
}

/// Returns `true` when a row's `control` cell only restates a refusal at a limit or boundary
/// without naming a registered `nc`, a `removed_check`, or a mutation/removed limit
/// (`N38a-12` rule 3, `HarnessReason::BoundaryOnly`).
#[must_use]
pub fn is_boundary_only(ctrl: &ControlCell) -> bool {
    if !ctrl.nc.is_empty() {
        return false;
    }
    if ctrl
        .removed_check
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty())
    {
        return false;
    }
    let lower = ctrl.text.trim().to_ascii_lowercase();
    if lower.is_empty() || lower.starts_with("none stated") {
        return false;
    }
    let has_refusal_phrasing = [
        "is refused",
        "are refused",
        "must be refused",
        "is rejected",
        "are rejected",
        "must be rejected",
        "refuses ",
        "rejects ",
        " refused",
        " rejected",
    ]
    .iter()
    .any(|p| lower.contains(p));
    if !has_refusal_phrasing {
        return false;
    }
    let names_mutation_or_removed_limit = [
        "removed",
        "remove ",
        "disabled",
        "disable ",
        "omitted",
        "omit ",
        "mutat",
        "planted",
        "bypass",
        "without check",
        "without the check",
        "unguarded",
        "defect",
        "wrong ",
        "corrupt",
        "flipped",
        "altered",
        "perturbed",
        "broken",
        "missing ",
        "deleted",
        "dropped",
        "stripped",
    ]
    .iter()
    .any(|p| lower.contains(p));
    !names_mutation_or_removed_limit
}

/// Scan `root` for any second known-answer file (`HarnessReason::KaSecondFile`).
///
/// Rejects any file other than `crates/frob-conformance/registry/known_answers.toml` whose
/// file name matches `known_answers*.toml` or `known-answers*.toml`, or that is a `.toml`
/// file under any directory named `known_answers` or `known-answers`.
///
/// Skips dot-directories (such as `.git`, `.beads`, and RCH's `.rch-tmp`), `target/`,
/// `node_modules/`, and `std::env::temp_dir()` when it resolves to a proper subdirectory of
/// `root` (matching `hypotheses::lint::lint_tree`).
pub fn scan_second_files(root: &Path) -> Result<(), KaError> {
    let temp_dir = std::env::temp_dir();
    let canon_root = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let skip_tmp = {
        let canon_td = fs::canonicalize(&temp_dir).unwrap_or_else(|_| temp_dir.clone());
        if canon_td.starts_with(&canon_root) && canon_td != canon_root {
            Some(canon_td)
        } else {
            None
        }
    };
    let mut hits = Vec::new();
    scan_dir_recursive(root, root, skip_tmp.as_deref(), &mut hits)?;
    hits.sort();
    if let Some(first) = hits.into_iter().next() {
        return Err(KaError::new(
            &first,
            None,
            Some(HarnessReason::KaSecondFile),
            format!(
                "second known-answer file `{first}` is forbidden; append all rows to `{KNOWN_ANSWERS_PATH}`"
            ),
        ));
    }
    Ok(())
}

fn scan_dir_recursive(
    root: &Path,
    dir: &Path,
    skip_tmp: Option<&Path>,
    hits: &mut Vec<String>,
) -> Result<(), KaError> {
    let read_dir = match fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => {
            return Err(KaError::new(
                dir.display().to_string(),
                None,
                None,
                format!("failed reading directory during second-file scan: {e}"),
            ));
        }
    };
    let mut entries = Vec::new();
    for entry in read_dir {
        let entry = entry.map_err(|e| {
            KaError::new(
                dir.display().to_string(),
                None,
                None,
                format!("failed iterating directory: {e}"),
            )
        })?;
        entries.push(entry.path());
    }
    entries.sort();

    for path in entries {
        let Some(name_os) = path.file_name() else {
            continue;
        };
        let name = name_os.to_string_lossy();
        if path.is_dir() {
            if name.starts_with('.') || matches!(name.as_ref(), "target" | "node_modules") {
                continue;
            }
            if let Some(skip) = skip_tmp
                && (path == skip || fs::canonicalize(&path).map(|c| c == skip).unwrap_or(false))
            {
                continue;
            }
            scan_dir_recursive(root, &path, skip_tmp, hits)?;
        } else if path.is_file() {
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            if rel == KNOWN_ANSWERS_PATH {
                continue;
            }
            let lower_name = name.to_ascii_lowercase();
            let name_matches = lower_name.ends_with(".toml")
                && (lower_name.starts_with("known_answers")
                    || lower_name.starts_with("known-answers"));
            let dir_matches = lower_name.ends_with(".toml")
                && path
                    .strip_prefix(root)
                    .ok()
                    .and_then(Path::parent)
                    .is_some_and(|parent| {
                        parent.components().any(|c| {
                            let s = c.as_os_str().to_string_lossy().to_ascii_lowercase();
                            s == "known_answers" || s == "known-answers"
                        })
                    });
            if name_matches || dir_matches {
                hits.push(rel);
            }
        }
    }
    Ok(())
}

/// Validate append-only identifiers, slug uniqueness, plan-time contiguity, and no-renumbering
/// against an optional previous snapshot (`N38a-12`).
///
/// Rules enforced:
/// - Every row has a non-empty `id` or a non-empty `slug` (late unnumbered row).
/// - No duplicate `KA-<n>` identifier (`reused`).
/// - No duplicate non-empty `slug` (error names both rows).
/// - Plan-time identifiers (`<= KA-835`) are strictly contiguous without gaps (`gap`) and in
///   strictly increasing order (`out-of-order`). Unnumbered late rows (`id == ""`) are exempt
///   from identifier checks; post-plan-time rows (`> KA-835`) may contain holes between blocks
///   and land in block order (`N38a-40`).
/// - Against `previous`:
///   - Every numbered row in `previous` must still exist with the same `id` and the same `case`
///     (otherwise `removed` / `renumbered`).
///   - An unnumbered late row (`id == ""`, `slug = S`) in `previous` may either remain
///     unnumbered with `slug = S` OR gain a fresh `id` while keeping `slug = S` and the same
///     `case` — treated as an append, not a renumbering.
pub fn validate_ids_and_history(
    previous: Option<&[Row]>,
    current: &[Row],
    file: &str,
    check_contiguity: bool,
) -> Result<(), KaError> {
    validate_ids_and_history_with_pending(previous, current, file, check_contiguity, None)
}

fn validate_ids_and_history_with_pending(
    previous: Option<&[Row]>,
    current: &[Row],
    file: &str,
    check_contiguity: bool,
    pending_plan_ranges: Option<&[(u64, u64)]>,
) -> Result<(), KaError> {
    let mut seen_nums: BTreeMap<u64, String> = BTreeMap::new();
    let mut seen_slugs: BTreeMap<String, String> = BTreeMap::new();
    let mut last_plan_time: Option<u64> = None;
    let mut saw_post_plan = false;

    for (idx, row) in current.iter().enumerate() {
        let label = if !row.id.is_empty() {
            row.id.clone()
        } else if !row.slug.is_empty() {
            row.slug.clone()
        } else {
            format!("ka[{idx}]")
        };
        if row.id.is_empty() && row.slug.is_empty() {
            return Err(KaError::new(
                file,
                Some(label),
                None,
                "row has empty `id` and empty `slug`",
            ));
        }
        if !row.slug.is_empty()
            && let Some(first) = seen_slugs.insert(row.slug.clone(), label.clone())
        {
            return Err(KaError::new(
                file,
                Some(label.clone()),
                Some(HarnessReason::Reused),
                format!(
                    "duplicate slug `{}` (first seen on `{}`, repeated on `{}`)",
                    row.slug, first, label
                ),
            ));
        }
        if !row.id.is_empty() {
            let Some(num) = ka_number(&row.id) else {
                return Err(KaError::new(
                    file,
                    Some(row.id.clone()),
                    None,
                    format!("invalid KA identifier `{}`", row.id),
                ));
            };
            if let Some(prev_id) = seen_nums.insert(num, row.id.clone()) {
                return Err(KaError::new(
                    file,
                    Some(row.id.clone()),
                    Some(HarnessReason::Reused),
                    format!(
                        "duplicate KA identifier `{}` (already used as `{prev_id}`)",
                        row.id
                    ),
                ));
            }
            if num <= PLAN_TIME_MAX_ID {
                if saw_post_plan {
                    return Err(KaError::new(
                        file,
                        Some(row.id.clone()),
                        Some(HarnessReason::OutOfOrder),
                        format!("plan-time id `{}` appears after post-plan-time row", row.id),
                    ));
                }
                if let Some(prev) = last_plan_time {
                    if num <= prev {
                        return Err(KaError::new(
                            file,
                            Some(row.id.clone()),
                            Some(HarnessReason::OutOfOrder),
                            format!("out-of-order id `{}` after `KA-{prev:03}`", row.id),
                        ));
                    }
                    if check_contiguity && num != prev + 1 {
                        let first_unexcused = ((prev + 1)..num).find(|&missing| {
                            !pending_plan_ranges.is_some_and(|ranges| {
                                ranges
                                    .iter()
                                    .any(|&(lo, hi)| missing >= lo && missing <= hi)
                            })
                        });
                        if let Some(missing) = first_unexcused {
                            return Err(KaError::new(
                                file,
                                Some(row.id.clone()),
                                Some(HarnessReason::Gap),
                                format!(
                                    "identifier gap between `KA-{prev:03}` and `{}` (missing `KA-{missing:03}`)",
                                    row.id
                                ),
                            ));
                        }
                    }
                }
                last_plan_time = Some(num);
            } else {
                saw_post_plan = true;
            }
        }
    }

    if let Some(prev_rows) = previous {
        let curr_by_id: BTreeMap<&str, &Row> = current
            .iter()
            .filter(|r| !r.id.is_empty())
            .map(|r| (r.id.as_str(), r))
            .collect();
        let curr_by_slug: BTreeMap<&str, &Row> = current
            .iter()
            .filter(|r| !r.slug.is_empty())
            .map(|r| (r.slug.as_str(), r))
            .collect();

        for prev in prev_rows {
            if !prev.id.is_empty() {
                let Some(now) = curr_by_id.get(prev.id.as_str()) else {
                    return Err(KaError::new(
                        file,
                        Some(prev.id.clone()),
                        Some(HarnessReason::Removed),
                        format!(
                            "previously registered row `{}` was removed or renumbered",
                            prev.id
                        ),
                    ));
                };
                if now.case != prev.case {
                    return Err(KaError::new(
                        file,
                        Some(prev.id.clone()),
                        Some(HarnessReason::Renumbered),
                        format!(
                            "row `{}` case was modified (renumbering/repurposing is forbidden)",
                            prev.id
                        ),
                    ));
                }
                if !prev.slug.is_empty() && now.slug != prev.slug {
                    return Err(KaError::new(
                        file,
                        Some(prev.id.clone()),
                        Some(HarnessReason::Renumbered),
                        format!(
                            "row `{}` changed its lasting `slug` from `{}` to `{}`",
                            prev.id, prev.slug, now.slug
                        ),
                    ));
                }
            } else if !prev.slug.is_empty() {
                // Late unnumbered row: may remain unnumbered OR gain an `id` while keeping `slug`.
                let Some(now) = curr_by_slug.get(prev.slug.as_str()) else {
                    return Err(KaError::new(
                        file,
                        Some(prev.slug.clone()),
                        Some(HarnessReason::Removed),
                        format!(
                            "late row `{}` disappeared without keeping its `slug`",
                            prev.slug
                        ),
                    ));
                };
                if now.case != prev.case {
                    return Err(KaError::new(
                        file,
                        Some(row_key(now).to_owned()),
                        Some(HarnessReason::Renumbered),
                        format!("late row `{}` changed its `case` when updated", prev.slug),
                    ));
                }
                // If it gained an id, make sure that id did not belong to another row in `prev`.
                if !now.id.is_empty() && prev_rows.iter().any(|p| p.id == now.id) {
                    return Err(KaError::new(
                        file,
                        Some(now.id.clone()),
                        Some(HarnessReason::Reused),
                        format!(
                            "late row `{}` reused an already-assigned id `{}`",
                            prev.slug, now.id
                        ),
                    ));
                }
            }
        }
    }

    Ok(())
}

/// Validate `same_as` across all rows and build the [`SameAsReport`].
///
/// Rules enforced (`N38a-12`):
/// - Target must exist in the commit.
/// - Target must be a numbered row (cannot name an unnumbered late row's `slug`).
/// - Target must have a strictly lower numeric ID than the referencing row (when the
///   referencing row is numbered; an unnumbered late row's number will exceed every issued
///   block, so it may name any existing numbered row).
/// - Both rows must share identical non-empty `fixture` identity.
pub fn validate_same_as(rows: &[Row], file: &str) -> Result<SameAsReport, KaError> {
    let by_id: BTreeMap<&str, &Row> = rows
        .iter()
        .filter(|r| !r.id.is_empty())
        .map(|r| (r.id.as_str(), r))
        .collect();
    let by_slug: BTreeMap<&str, &Row> = rows
        .iter()
        .filter(|r| !r.slug.is_empty())
        .map(|r| (r.slug.as_str(), r))
        .collect();

    let mut entries = Vec::new();
    let mut printed_count = 0usize;
    let mut registry_only_count = 0usize;

    for row in rows {
        if row.same_as.trim().is_empty() {
            continue;
        }
        let rkey = row_key(row);
        let target_ref = row.same_as.trim();
        let target = by_id
            .get(target_ref)
            .copied()
            .or_else(|| by_slug.get(target_ref).copied());

        let Some(target) = target else {
            return Err(KaError::new(
                file,
                Some(rkey.to_owned()),
                Some(HarnessReason::SameAsInvalid),
                format!("`same_as` names `{target_ref}`, which does not exist in this commit"),
            ));
        };

        if target.id.is_empty() {
            return Err(KaError::new(
                file,
                Some(rkey.to_owned()),
                Some(HarnessReason::SameAsInvalid),
                format!(
                    "`same_as` cannot name unnumbered late row `{target_ref}` (target must have a KA number)"
                ),
            ));
        }
        let Some(target_num) = ka_number(&target.id) else {
            return Err(KaError::new(
                file,
                Some(rkey.to_owned()),
                Some(HarnessReason::SameAsInvalid),
                format!("`same_as` target `{}` is not a valid KA number", target.id),
            ));
        };

        if !row.id.is_empty() {
            let Some(row_num) = ka_number(&row.id) else {
                return Err(KaError::new(
                    file,
                    Some(row.id.clone()),
                    Some(HarnessReason::SameAsInvalid),
                    format!("row `{}` is not a valid KA number", row.id),
                ));
            };
            if target_num >= row_num {
                return Err(KaError::new(
                    file,
                    Some(row.id.clone()),
                    Some(HarnessReason::SameAsInvalid),
                    format!(
                        "`same_as` target `{}` must have a strictly lower KA number than `{}`",
                        target.id, row.id
                    ),
                ));
            }
        }

        if row.fixture.trim().is_empty() || row.fixture != target.fixture {
            return Err(KaError::new(
                file,
                Some(rkey.to_owned()),
                Some(HarnessReason::SameAsInvalid),
                format!(
                    "`same_as` target `{}` has fixture `{}` which differs from row `{}` fixture `{}`",
                    target.id, target.fixture, rkey, row.fixture
                ),
            ));
        }

        let printed = is_printed_same_as(rkey, &target.id);
        if printed {
            printed_count += 1;
        } else {
            registry_only_count += 1;
        }
        entries.push(SameAsEntry {
            row_id: rkey.to_owned(),
            target_id: target.id.clone(),
            fixture: row.fixture.clone(),
            printed,
        });
    }

    let total_count = entries.len();
    Ok(SameAsReport {
        entries,
        printed_count,
        registry_only_count,
        total_count,
    })
}

/// Validate tier, sites, label, and optional cross-registry references (`controls.toml`,
/// `relations.toml`) for every row.
pub fn validate_tier_sites_and_refs(
    rows: &[Row],
    file: &str,
    controls: Option<&Controls>,
    relations: Option<&Relations>,
) -> Result<TierCounts, KaError> {
    let mut counts = TierCounts::default();

    for row in rows {
        let rkey = row_key(row);
        // N38a-12: absolute and relative error budgets belong to real
        // measurements. They cannot relax an exact count or rational proof.
        if matches!(row.tolerance, Tolerance::Abs(_) | Tolerance::Rel(_))
            && matches!(
                row.truth.kind.as_str(),
                "counts"
                    | "int"
                    | "integer"
                    | "rational"
                    | "bool"
                    | "boolean"
                    | "verdict"
                    | "digest"
            )
        {
            return Err(KaError::new(
                file,
                Some(rkey.to_owned()),
                None,
                format!("cannot widen {} truth to {}", row.truth.kind, row.tolerance),
            ));
        }
        let Some(tier) = Tier::parse(row.tier.trim()) else {
            return Err(KaError::new(
                file,
                Some(rkey.to_owned()),
                None,
                format!("unknown Gauntlet tier `{}` (expected G0..G5)", row.tier),
            ));
        };
        match tier {
            Tier::G0Laws => counts.g0 += 1,
            Tier::G1KnownAnswers => counts.g1 += 1,
            Tier::G2Parity => counts.g2 += 1,
            Tier::G3Metamorphic => counts.g3 += 1,
            Tier::G4Chaos => counts.g4 += 1,
            Tier::G5Determinism => counts.g5 += 1,
        }

        if row.sites.is_empty() {
            return Err(KaError::new(
                file,
                Some(rkey.to_owned()),
                None,
                "`sites` must name at least one execution site",
            ));
        }
        for site in &row.sites {
            if Site::parse(site.trim()).is_none() {
                return Err(KaError::new(
                    file,
                    Some(rkey.to_owned()),
                    None,
                    format!("unknown execution site `{site}`"),
                ));
            }
        }

        let lbl = row.label.trim();
        let valid_label = lbl == "DESIGN"
            || lbl == "FACT"
            || lbl.starts_with("DESIGN ")
            || lbl.starts_with("FACT ");
        if !valid_label {
            return Err(KaError::new(
                file,
                Some(rkey.to_owned()),
                None,
                format!(
                    "invalid `label` `{}` (expected `DESIGN` or `FACT`)",
                    row.label
                ),
            ));
        }

        if let Some(ctrls) = controls {
            for nc_id in &row.control.nc {
                if ctrls.get(nc_id).is_none() {
                    return Err(KaError::new(
                        file,
                        Some(rkey.to_owned()),
                        Some(HarnessReason::DanglingControl),
                        format!("control `{nc_id}` does not exist in controls registry"),
                    ));
                }
            }
        }

        if tier == Tier::G3Metamorphic
            && let Some(rels) = relations
            && !rels.all().is_empty()
            && row.owner.starts_with("MR-")
            && rels.get(&row.owner).is_none()
        {
            return Err(KaError::new(
                file,
                Some(rkey.to_owned()),
                None,
                format!(
                    "G3 row names relation `{}` absent from relations registry",
                    row.owner
                ),
            ));
        }
    }

    Ok(counts)
}

/// Load `crates/frob-conformance/registry/known_answers.toml` from `root` through the single
/// `frob_core::testkit::registry::KnownAnswers` reader and validate it under `opts`.
pub fn load_and_validate(
    root: &Path,
    opts: &ValidationOptions<'_>,
) -> Result<(KnownAnswers, RegistryReport), KaError> {
    if opts.check_second_files {
        scan_second_files(root)?;
    }
    let (ka, _) = KnownAnswers::load(root).map_err(KaError::from_registry_error)?;
    let report = validate_rows_inner(ka.all(), opts, false)?;
    Ok((ka, report))
}

/// Parse bytes from an explicit file path through `KnownAnswers::parse_bytes` and validate
/// under `opts`.
pub fn parse_and_validate(
    bytes: &[u8],
    opts: &ValidationOptions<'_>,
) -> Result<(KnownAnswers, RegistryReport), KaError> {
    if opts.check_second_files {
        scan_second_files(opts.root)?;
    }
    let ka = KnownAnswers::parse_bytes(bytes, opts.file).map_err(KaError::from_registry_error)?;
    let report = validate_rows_inner(ka.all(), opts, false)?;
    Ok((ka, report))
}

/// Validate a parsed slice of `Row`s and compute per-row eligibility, flags, tier counts,
/// and `same_as` report.
pub fn validate_rows(
    rows: &[Row],
    opts: &ValidationOptions<'_>,
) -> Result<RegistryReport, KaError> {
    validate_rows_inner(rows, opts, opts.check_second_files)
}

fn validate_rows_inner(
    rows: &[Row],
    opts: &ValidationOptions<'_>,
    run_second_file_scan: bool,
) -> Result<RegistryReport, KaError> {
    if run_second_file_scan {
        scan_second_files(opts.root)?;
    }
    // The frozen 835-row plan-time seed fixture (`KA-001..=KA-835`) predates post-plan-time
    // allocation blocks (`KA > 835`), so do not auto-load live `allocations.toml` against it
    // unless the caller explicitly provides `opts.allocations`.
    let loaded_alloc = if opts.allocations.is_none() && opts.file != PLAN_TIME_SEED_FIXTURE_PATH {
        AllocationLedger::load_optional(opts.root)
            .map_err(|e| KaError::new(e.file, e.target, Some(e.reason), e.message))?
    } else {
        None
    };
    let active_alloc = opts.allocations.or(loaded_alloc.as_ref());
    let pending_ranges = pending_ka_ranges(rows);
    if let Some(ledger) = active_alloc {
        validate_ids_and_history(opts.previous, rows, opts.file, false)?;
        validate_ka_rows(
            ledger,
            rows,
            opts.file,
            opts.check_contiguity,
            Some(&pending_ranges),
        )
        .map_err(|e| KaError::new(e.file, e.target, Some(e.reason), e.message))?;
    } else {
        validate_ids_and_history_with_pending(
            opts.previous,
            rows,
            opts.file,
            opts.check_contiguity,
            Some(&pending_ranges),
        )?;
    }
    let same_as = validate_same_as(rows, opts.file)?;
    crate::known_answers::illustrative::formula_rows_have_distinct_cards(rows, opts.file)?;
    let tier_counts = validate_tier_sites_and_refs(rows, opts.file, opts.controls, opts.relations)?;

    // Lazily load pilot register from `opts.root` only if no override was passed AND a FACT row
    // actually names a pilot in its derivation front matter.
    let mut loaded_pilots: Option<PilotRegister> = None;
    let mut deriv_cache: BTreeMap<String, Option<DerivationFile>> = BTreeMap::new();

    let mut row_reports = Vec::with_capacity(rows.len());
    let mut all_flags = Vec::new();
    let mut eligibility_counts = EligibilityCounts::default();
    let mut to_set_count = 0usize;
    let mut no_stated_control_count = 0usize;

    for row in rows {
        let rkey = row_key(row).to_owned();
        let is_to_set = matches!(row.tolerance, Tolerance::ToSet);
        if is_to_set {
            to_set_count += 1;
        }
        let no_ctrl_text = is_no_stated_control(&row.control);
        if no_ctrl_text {
            no_stated_control_count += 1;
        }

        // Load and cache derivation file (both per-fixture and per-row layouts resolve from
        // `row.derivation` alone).
        let deriv_key = row.derivation.trim().to_owned();
        if !deriv_key.is_empty() && !deriv_cache.contains_key(&deriv_key) {
            let parsed = load_derivation_file(opts.root, &deriv_key)?;
            deriv_cache.insert(deriv_key.clone(), parsed);
        }
        let deriv = deriv_cache.get(&deriv_key).and_then(Option::as_ref);
        let derivation_hash = deriv.map(|d| d.body_hash.clone());

        // Conditional rows take precedence over every other field (`N38a-12` DESIGN),
        // provided the derivation file actually serves this row.
        if let Some(cond) = deriv
            .filter(|d| d.front_matter.serves_row(row))
            .and_then(|d| d.front_matter.conditional_on.as_ref())
        {
            let elig = Eligibility::Conditional(cond.raw.clone());
            eligibility_counts.conditional += 1;
            row_reports.push(RowReport {
                key: rkey,
                id: row.id.clone(),
                slug: row.slug.clone(),
                tier: row.tier.clone(),
                due: row.due.clone(),
                eligibility: elig.clone(),
                states: vec![elig],
                unreconciled: false,
                flags: Vec::new(),
                conditional_decision: Some(cond.raw.clone()),
                derivation_hash,
            });
            continue;
        }

        let mut states = Vec::new();
        let mut flags = Vec::new();
        let mut unreconciled = !row.printed.trim().is_empty();

        // Rule 1: derivation file present AND lists this row.
        let deriv_ok = deriv.is_some_and(|d| d.front_matter.serves_row(row));
        if !deriv_ok {
            states.push(Eligibility::ObligationDerivation);
        }

        // Rule 2: tolerance not `to-set`.
        if is_to_set {
            states.push(Eligibility::ObligationTolerance);
        }

        // Rule 3: registered negative control (boundary-only is flagged and stays obligation).
        if is_boundary_only(&row.control) {
            flags.push(HarnessReason::BoundaryOnly);
            all_flags.push(KaFlag {
                row: rkey.clone(),
                reason: HarnessReason::BoundaryOnly,
                message: format!(
                    "control text `{}` only restates a refusal at a boundary without a mutation or `nc`",
                    row.control.text
                ),
            });
            states.push(Eligibility::ObligationControl);
        } else if no_ctrl_text || row.control.nc.is_empty() {
            states.push(Eligibility::ObligationControl);
        }

        // FACT row re-run state (pilot register or reread receipt in derivation front matter).
        let is_fact = row.label.trim() == "FACT" || row.label.trim().starts_with("FACT ");
        if is_fact {
            if let Some(d) = deriv {
                if let Some(ref pilot_id) = d.front_matter.pilot {
                    let pilot_reg = if let Some(p) = opts.pilots {
                        p
                    } else {
                        if loaded_pilots.is_none() {
                            let loaded = load_register(opts.root).map_err(|e| {
                                KaError::new(
                                    &d.path,
                                    Some(rkey.clone()),
                                    None,
                                    format!("failed loading pilot register for `{pilot_id}`: {e}"),
                                )
                            })?;
                            loaded_pilots = Some(loaded);
                        }
                        loaded_pilots.as_ref().expect("pilot register loaded")
                    };
                    let Some(status) = rerun_status_in(pilot_reg, pilot_id, Some(opts.root), None)
                    else {
                        return Err(KaError::new(
                            &d.path,
                            Some(rkey.clone()),
                            Some(HarnessReason::Unregistered),
                            format!(
                                "FACT row `{rkey}` derivation `{}` names unknown pilot `{pilot_id}`",
                                d.path
                            ),
                        ));
                    };
                    match status {
                        RerunStatus::Reproduced => {}
                        RerunStatus::Differs => {
                            states.push(Eligibility::ObligationRerun);
                            unreconciled = true;
                        }
                        RerunStatus::NotRun | RerunStatus::Void => {
                            states.push(Eligibility::ObligationRerun);
                        }
                    }
                } else if let Some(ref rr) = d.front_matter.reread {
                    if rr.receipt.trim().is_empty() {
                        states.push(Eligibility::ObligationRerun);
                    }
                } else {
                    states.push(Eligibility::ObligationRerun);
                }
            } else {
                states.push(Eligibility::ObligationRerun);
            }
        }

        // Rule 5: unreconciled printed value (or pilot `differs`).
        if unreconciled {
            states.push(Eligibility::FlaggedUnreconciled);
        }

        let primary = if states.contains(&Eligibility::ObligationDerivation) {
            eligibility_counts.obligation_derivation += 1;
            Eligibility::ObligationDerivation
        } else if states.contains(&Eligibility::ObligationTolerance) {
            eligibility_counts.obligation_tolerance += 1;
            Eligibility::ObligationTolerance
        } else if states.contains(&Eligibility::ObligationControl) {
            eligibility_counts.obligation_control += 1;
            Eligibility::ObligationControl
        } else if states.contains(&Eligibility::ObligationRerun) {
            eligibility_counts.obligation_rerun += 1;
            Eligibility::ObligationRerun
        } else if unreconciled {
            eligibility_counts.flagged_unreconciled += 1;
            Eligibility::FlaggedUnreconciled
        } else {
            states.push(Eligibility::Eligible);
            eligibility_counts.eligible += 1;
            Eligibility::Eligible
        };

        row_reports.push(RowReport {
            key: rkey,
            id: row.id.clone(),
            slug: row.slug.clone(),
            tier: row.tier.clone(),
            due: row.due.clone(),
            eligibility: primary,
            states,
            unreconciled,
            flags,
            conditional_decision: None,
            derivation_hash,
        });
    }

    Ok(RegistryReport {
        row_count: rows.len(),
        to_set_count,
        no_stated_control_count,
        tier_counts,
        eligibility_counts,
        same_as,
        rows: row_reports,
        flags: all_flags,
    })
}

/// Compute a row-by-row diff explaining every count change between `before` and `after`.
#[must_use]
pub fn diff_counts(before: &[Row], after: &[Row]) -> CountDiff {
    let before_map: BTreeMap<&str, &Row> = before.iter().map(|r| (row_key(r), r)).collect();
    let after_map: BTreeMap<&str, &Row> = after.iter().map(|r| (row_key(r), r)).collect();
    let all_keys: BTreeSet<&str> = before_map
        .keys()
        .copied()
        .chain(after_map.keys().copied())
        .collect();

    let mut changes = Vec::new();
    for key in all_keys {
        match (before_map.get(key), after_map.get(key)) {
            (None, Some(r)) => changes.push(RowChange {
                row_key: key.to_owned(),
                field: "row".to_owned(),
                before: "<absent>".to_owned(),
                after: format!("added (tier={}, same_as={})", r.tier, r.same_as),
            }),
            (Some(r), None) => changes.push(RowChange {
                row_key: key.to_owned(),
                field: "row".to_owned(),
                before: format!("present (tier={}, same_as={})", r.tier, r.same_as),
                after: "<removed>".to_owned(),
            }),
            (Some(b), Some(a)) => {
                if b.tier != a.tier {
                    changes.push(RowChange {
                        row_key: key.to_owned(),
                        field: "tier".to_owned(),
                        before: b.tier.clone(),
                        after: a.tier.clone(),
                    });
                }
                let b_ts = matches!(b.tolerance, Tolerance::ToSet);
                let a_ts = matches!(a.tolerance, Tolerance::ToSet);
                if b_ts != a_ts {
                    changes.push(RowChange {
                        row_key: key.to_owned(),
                        field: "tolerance".to_owned(),
                        before: b.tolerance.to_string(),
                        after: a.tolerance.to_string(),
                    });
                }
                let b_nc = is_no_stated_control(&b.control);
                let a_nc = is_no_stated_control(&a.control);
                if b_nc != a_nc {
                    changes.push(RowChange {
                        row_key: key.to_owned(),
                        field: "control".to_owned(),
                        before: b.control.text.clone(),
                        after: a.control.text.clone(),
                    });
                }
                if b.same_as != a.same_as {
                    changes.push(RowChange {
                        row_key: key.to_owned(),
                        field: "same_as".to_owned(),
                        before: b.same_as.clone(),
                        after: a.same_as.clone(),
                    });
                }
            }
            (None, None) => {}
        }
    }

    let count_to_set = |rs: &[Row]| {
        rs.iter()
            .filter(|r| matches!(r.tolerance, Tolerance::ToSet))
            .count()
    };
    let count_no_ctrl = |rs: &[Row]| {
        rs.iter()
            .filter(|r| is_no_stated_control(&r.control))
            .count()
    };
    let count_printed_sa = |rs: &[Row]| {
        rs.iter()
            .filter(|r| !r.same_as.is_empty() && is_printed_same_as(row_key(r), &r.same_as))
            .count()
    };
    let count_total_sa = |rs: &[Row]| rs.iter().filter(|r| !r.same_as.is_empty()).count();

    CountDiff {
        total_before: before.len(),
        total_after: after.len(),
        to_set_before: count_to_set(before),
        to_set_after: count_to_set(after),
        no_control_before: count_no_ctrl(before),
        no_control_after: count_no_ctrl(after),
        printed_same_as_before: count_printed_sa(before),
        printed_same_as_after: count_printed_sa(after),
        total_same_as_before: count_total_sa(before),
        total_same_as_after: count_total_sa(after),
        changes,
    }
}

/// Assert all ten plan-time counts of Appendix M against a seeded registry report
/// (`835` rows, `133` `to-set`, `325` `none stated`, tiers `135/591/16/36/19/38`, and
/// `14` printed `≡` `same_as` pairs).
///
/// Any mismatch returns a diagnostic naming the exact count(s) and rows that differed.
pub fn assert_plan_time_counts(rows: &[Row], report: &RegistryReport) -> Result<(), KaError> {
    let mut diffs = Vec::new();
    if report.row_count != PLAN_TIME_ROW_COUNT {
        diffs.push(format!(
            "rows={} (expected {PLAN_TIME_ROW_COUNT})",
            report.row_count
        ));
    }
    if report.to_set_count != PLAN_TIME_TO_SET {
        diffs.push(format!(
            "to_set={} (expected {PLAN_TIME_TO_SET})",
            report.to_set_count
        ));
    }
    if report.no_stated_control_count != PLAN_TIME_NO_CONTROL {
        diffs.push(format!(
            "no_stated_control={} (expected {PLAN_TIME_NO_CONTROL})",
            report.no_stated_control_count
        ));
    }
    for ((tier, actual), (_, expected)) in report
        .tier_counts
        .as_pairs()
        .into_iter()
        .zip(PLAN_TIME_TIERS.iter().copied())
    {
        if actual != expected {
            diffs.push(format!("tier {tier}={actual} (expected {expected})"));
        }
    }
    if report.tier_counts.total() != report.row_count {
        diffs.push(format!(
            "tier_sum={} != row_count={}",
            report.tier_counts.total(),
            report.row_count
        ));
    }
    if report.same_as.printed_count != PLAN_TIME_PRINTED_SAME_AS {
        diffs.push(format!(
            "printed_same_as={} (expected {PLAN_TIME_PRINTED_SAME_AS})",
            report.same_as.printed_count
        ));
    }
    for &(src, dst) in PRINTED_SAME_AS_PAIRS {
        let found = rows
            .iter()
            .find(|r| r.id == src)
            .is_some_and(|r| r.same_as == dst);
        if !found {
            diffs.push(format!("missing printed same_as pair `{src} -> {dst}`"));
        }
    }
    if !diffs.is_empty() {
        return Err(KaError::new(
            KNOWN_ANSWERS_PATH,
            None,
            None,
            format!("plan-time count mismatch: {}", diffs.join("; ")),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn scratch_ws(label: &str) -> PathBuf {
        let base = std::env::var_os("BIG_SCRATCH")
            .or_else(|| std::env::var_os("TMPDIR"))
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = base
            .join("frob-AzureCarp")
            .join(format!("ka-validate-{label}-{nanos}"));
        fs::create_dir_all(dir.join("crates/frob-conformance/registry"))
            .expect("mkdir scratch registry");
        fs::write(dir.join(KNOWN_ANSWERS_PATH), "schema = \"frob.ka/1\"\n")
            .expect("write canonical known_answers.toml");
        dir
    }

    #[test]
    fn second_file_scan_skips_dot_dirs_like_rch_tmp() {
        let ws = scratch_ws("skip-rch-tmp");
        let rch_nested = ws.join(
            ".rch-tmp/frob-n00-03-identifiers-base_selection-1/crates/frob-conformance/registry",
        );
        fs::create_dir_all(&rch_nested).expect("mkdir .rch-tmp nested");
        fs::write(
            rch_nested.join("known_answers.toml"),
            "schema = \"frob.ka/1\"\n",
        )
        .expect("write .rch-tmp known_answers.toml");

        scan_second_files(&ws).expect(".rch-tmp scratch copy must not trip KaSecondFile");

        let real_second = ws.join("crates/frob-core/known_answers_extra.toml");
        fs::create_dir_all(real_second.parent().expect("parent")).expect("mkdir frob-core");
        fs::write(&real_second, "schema = \"frob.ka/1\"\n").expect("write real second file");

        let err = scan_second_files(&ws).expect_err("real second file must still be refused");
        assert_eq!(err.reason, Some(HarnessReason::KaSecondFile));
        assert!(err.file.contains("known_answers_extra.toml"));
    }
}
