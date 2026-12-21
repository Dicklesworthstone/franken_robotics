#![deny(unsafe_code)]

//! Counterexample catalogue validation (`frob_conformance::counterexamples::validate`, `N38b-05`).
//!
//! Operates strictly on rows returned by `frob_core::testkit::registry::Counterexamples`
//! (STD-TEST: one parser per file; zero duplicate TOML parsers).
//!
//! Enforces all six typed validation reasons registered in `N38-REF`:
//! - `cx-count-mismatch`
//! - `same-as-invalid`
//! - `case-supplier-invalid`
//! - `fact-without-rerun`
//! - `plant-missing`
//! - `rerun-disagrees-with-pilot`
//!
//! Determinism class D0; prints nothing (rule L-7); zero `unsafe`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;

use frob_core::testkit::registry::{Counterexample, Counterexamples, PlanCase, RegistryError};

use crate::alloc::{AllocationLedger, validate_cx_rows};
use crate::counterexamples::chapters::{
    PLAN_TIME_CX_CHAPTERS, PLAN_TIME_CX_COUNT, PLAN_TIME_CX_MAX_ID, PLAN_TIME_SAME_AS_COUNT,
    PLAN_TIME_WORD_ONLY_COUNT, PLAN_TIME_WORD_ONLY_IDS, cx_number,
};
use crate::pilots::{PilotRegister, RerunStatus, load_register, rerun_status_in};
use crate::reasons::HarnessReason;

/// One typed counterexample validation error naming the entry and `N38-REF` reason.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct CxValidationError {
    pub entry: String,
    pub reason: HarnessReason,
    pub detail: String,
}

impl CxValidationError {
    #[must_use]
    pub fn new(entry: impl Into<String>, reason: HarnessReason, detail: impl Into<String>) -> Self {
        Self {
            entry: entry.into(),
            reason,
            detail: detail.into(),
        }
    }

    #[must_use]
    pub fn from_registry_error(err: RegistryError) -> Self {
        let reason = if err.message.contains("duplicate id") {
            HarnessReason::Reused
        } else {
            HarnessReason::OutOfOrder
        };
        let entry = err.row.clone().unwrap_or_else(|| err.file.clone());
        Self {
            entry,
            reason,
            detail: err.to_string(),
        }
    }
}

impl fmt::Display for CxValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "reason={} {}: {}",
            self.reason.as_str(),
            self.entry,
            self.detail
        )
    }
}

impl std::error::Error for CxValidationError {}

/// A plan-time chapter that has entered zero rows so far (`pending: N<chapter>-CX`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingChapter {
    pub chapter: String,
    pub bead: String,
    pub start: u64,
    pub end: u64,
    pub expected: usize,
}

impl fmt::Display for PendingChapter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "pending: {}", self.bead)
    }
}

/// Per-chapter count summary row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChapterCount {
    pub chapter: String,
    pub bead: String,
    pub expected: usize,
    pub present: usize,
    pub pending: bool,
}

/// Complete deterministic validation report for `registry/counterexamples.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CxValidationReport {
    pub plan_time_count: usize,
    pub plan_time_word_only_count: usize,
    pub plan_time_same_as_count: usize,
    pub appended_count: usize,
    pub appended_same_as_count: usize,
    pub pending_chapters: Vec<PendingChapter>,
    pub pending_beads: Vec<String>,
    pub chapters: Vec<ChapterCount>,
    pub obligations: Vec<String>,
    pub runnable: Vec<String>,
    pub errors: Vec<CxValidationError>,
}

impl CxValidationReport {
    #[must_use]
    pub fn is_ok(&self) -> bool {
        self.errors.is_empty()
    }

    #[must_use]
    pub fn has_reason(&self, reason: HarnessReason) -> bool {
        self.errors.iter().any(|e| e.reason == reason)
    }

    /// Format the `pending: N<ch>-CX` lines in chapter order.
    #[must_use]
    pub fn format_pending_lines(&self) -> Vec<String> {
        self.pending_beads
            .iter()
            .map(|b| format!("pending: {b}"))
            .collect()
    }
}

/// Options controlling [`validate`] and [`validate_report`].
#[derive(Debug, Clone)]
pub struct CxValidationOptions<'a> {
    /// Workspace or scratch root used to lazily load `registry/pilots.toml` when a FACT entry
    /// names a `PILOT-…` record and `pilots` is `None`.
    pub root: &'a Path,
    /// Optional preloaded pilot register override.
    pub pilots: Option<&'a PilotRegister>,
    /// Optional allocation ledger override (`N38a-40`); when `None`, loaded from `root` if
    /// `crates/frob-conformance/registry/allocations.toml` exists.
    pub allocations: Option<&'a AllocationLedger>,
    /// Enforce amended contiguity against `allocations.toml` (`N38a-40` Rule 3).
    pub check_contiguity: bool,
}

impl<'a> CxValidationOptions<'a> {
    #[must_use]
    pub fn for_root(root: &'a Path) -> Self {
        Self {
            root,
            pilots: None,
            allocations: None,
            check_contiguity: true,
        }
    }

    #[must_use]
    pub fn with_pilots(root: &'a Path, pilots: &'a PilotRegister) -> Self {
        Self {
            root,
            pilots: Some(pilots),
            allocations: None,
            check_contiguity: true,
        }
    }
}

/// Returns `true` when `label` marks a `FACT` entry (as opposed to `DESIGN`).
#[must_use]
pub fn is_fact_label(label: &str) -> bool {
    let t = label.trim();
    t == "FACT"
        || t.starts_with("FACT ")
        || t.starts_with("FACT(")
        || t.starts_with("FACT:")
        || t.starts_with("FACT,")
}

/// Returns `true` when a catalogue entry is currently an obligation (Step 4):
/// - `numeric == false` with empty `case_supplied_by`, or
/// - `FACT` entry with `rerun != Some(true)`.
#[must_use]
pub fn is_cx_obligation(cx: &Counterexample) -> bool {
    (!cx.numeric && cx.case_supplied_by.trim().is_empty())
        || (is_fact_label(&cx.label) && cx.rerun != Some(true))
}

/// Extract all `PILOT-<ID>` tokens referenced in `label` (preserving order, deduplicated).
#[must_use]
pub fn extract_pilot_ids(label: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw in label.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_')) {
        if let Some(rest) = raw.strip_prefix("PILOT-")
            && !rest.is_empty()
            && rest.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            && !out.iter().any(|x| x == raw)
        {
            out.push(raw.to_owned());
        }
    }
    out
}

/// Validate parsed `Counterexamples` rows and return `Ok(report)` or `Err(errors)`.
pub fn validate(
    cxs: &Counterexamples,
    opts: &CxValidationOptions<'_>,
) -> Result<CxValidationReport, Vec<CxValidationError>> {
    let report = validate_report(cxs, opts);
    if report.errors.is_empty() {
        Ok(report)
    } else {
        Err(report.errors)
    }
}

/// Validate parsed `Counterexamples` rows and always return the complete [`CxValidationReport`].
#[must_use]
pub fn validate_report(
    cxs: &Counterexamples,
    opts: &CxValidationOptions<'_>,
) -> CxValidationReport {
    let rows = cxs.all();
    let mut errors = Vec::new();

    // Index entries by id and slug.
    let mut by_id: BTreeMap<&str, (u64, &Counterexample)> = BTreeMap::new();
    let mut by_slug: BTreeMap<&str, (u64, &Counterexample)> = BTreeMap::new();
    let mut plan_time_nums: BTreeSet<u64> = BTreeSet::new();
    let mut plan_time_count = 0usize;
    let mut plan_time_word_only_count = 0usize;
    let mut unplanned_word_only: Vec<&str> = Vec::new();
    let mut plan_time_same_as_count = 0usize;
    let mut appended_count = 0usize;
    let mut appended_same_as_count = 0usize;

    for row in rows {
        let Some(num) = cx_number(&row.id) else {
            errors.push(CxValidationError::new(
                &row.id,
                HarnessReason::OutOfOrder,
                format!(
                    "invalid counterexample id `{}` (expected CX-001 onward)",
                    row.id
                ),
            ));
            continue;
        };
        if by_id.insert(row.id.as_str(), (num, row)).is_some() {
            errors.push(CxValidationError::new(
                &row.id,
                HarnessReason::Reused,
                format!("duplicate counterexample id `{}`", row.id),
            ));
        }
        if let Some(ref slug) = row.slug {
            let trimmed = slug.trim();
            if !trimmed.is_empty()
                && let Some((_, first)) = by_slug.insert(trimmed, (num, row))
            {
                errors.push(CxValidationError::new(
                    &row.id,
                    HarnessReason::Reused,
                    format!(
                        "duplicate slug `{trimmed}` (first seen on `{}`, repeated on `{}`)",
                        first.id, row.id
                    ),
                ));
            }
        }

        if num <= PLAN_TIME_CX_MAX_ID {
            plan_time_nums.insert(num);
            plan_time_count += 1;
            if row.plan_case == PlanCase::Words {
                plan_time_word_only_count += 1;
                if !PLAN_TIME_WORD_ONLY_IDS.contains(&row.id.as_str()) {
                    unplanned_word_only.push(&row.id);
                }
            }
            if !row.same_as.trim().is_empty() {
                plan_time_same_as_count += 1;
            }
        } else {
            appended_count += 1;
            if !row.same_as.trim().is_empty() {
                appended_same_as_count += 1;
            }
        }
    }

    // Per-chapter counts (checked once a chapter has any entry; zero-entry chapters listed pending).
    let mut pending_chapters = Vec::new();
    let mut pending_beads = Vec::new();
    let mut chapters = Vec::with_capacity(PLAN_TIME_CX_CHAPTERS.len());

    for ch in PLAN_TIME_CX_CHAPTERS {
        let present = plan_time_nums.range(ch.start..=ch.end).count();
        let pending = present == 0;
        if pending {
            pending_chapters.push(PendingChapter {
                chapter: ch.name.to_owned(),
                bead: ch.bead.to_owned(),
                start: ch.start,
                end: ch.end,
                expected: ch.expected,
            });
            if !pending_beads.iter().any(|b| b == ch.bead) {
                pending_beads.push(ch.bead.to_owned());
            }
        } else if present != ch.expected {
            errors.push(CxValidationError::new(
                format!("{} ({})", ch.name, ch.bead),
                HarnessReason::CxCountMismatch,
                format!(
                    "chapter `{}` (CX-{:03}..=CX-{:03}) has {present} entries, expected {}",
                    ch.name, ch.start, ch.end, ch.expected
                ),
            ));
        }
        chapters.push(ChapterCount {
            chapter: ch.name.to_owned(),
            bead: ch.bead.to_owned(),
            expected: ch.expected,
            present,
            pending,
        });
    }

    // A wrong word-only total names the rows the plan does not mark word-only.
    let unplanned = if unplanned_word_only.is_empty() {
        String::new()
    } else {
        format!(
            "; not word-only in the plan: {}",
            unplanned_word_only.join(", ")
        )
    };

    // Plan-time totals: checked in full when no chapter is pending; upper bounds always checked
    // so e.g. marking CX-012 as `plan_case = "words"` alongside the 17 word-only entries fails.
    if pending_chapters.is_empty() {
        if plan_time_count != PLAN_TIME_CX_COUNT {
            errors.push(CxValidationError::new(
                "counterexamples.toml",
                HarnessReason::CxCountMismatch,
                format!(
                    "plan-time entry count is {plan_time_count}, expected {PLAN_TIME_CX_COUNT}"
                ),
            ));
        }
        if plan_time_word_only_count != PLAN_TIME_WORD_ONLY_COUNT {
            errors.push(CxValidationError::new(
                "counterexamples.toml",
                HarnessReason::CxCountMismatch,
                format!(
                    "plan-time word-only (`plan_case = \"words\"`) count is {plan_time_word_only_count}, expected {PLAN_TIME_WORD_ONLY_COUNT}{unplanned}"
                ),
            ));
        }
        if plan_time_same_as_count != PLAN_TIME_SAME_AS_COUNT {
            errors.push(CxValidationError::new(
                "counterexamples.toml",
                HarnessReason::CxCountMismatch,
                format!(
                    "plan-time `same_as` count over CX-001..=CX-384 is {plan_time_same_as_count}, expected {PLAN_TIME_SAME_AS_COUNT}"
                ),
            ));
        }
    } else {
        if plan_time_word_only_count > PLAN_TIME_WORD_ONLY_COUNT {
            errors.push(CxValidationError::new(
                "counterexamples.toml",
                HarnessReason::CxCountMismatch,
                format!(
                    "plan-time word-only (`plan_case = \"words\"`) count is {plan_time_word_only_count}, exceeding plan-time total {PLAN_TIME_WORD_ONLY_COUNT}{unplanned}"
                ),
            ));
        }
        if plan_time_same_as_count > PLAN_TIME_SAME_AS_COUNT {
            errors.push(CxValidationError::new(
                "counterexamples.toml",
                HarnessReason::CxCountMismatch,
                format!(
                    "plan-time `same_as` count over CX-001..=CX-384 is {plan_time_same_as_count}, exceeding plan-time total {PLAN_TIME_SAME_AS_COUNT}"
                ),
            ));
        }
    }

    // Allocation ledger validation (`N38a-40` Rules 1, 2, 3) when `allocations.toml` is provided
    // or present under `opts.root`.
    let pending_ranges: Vec<(u64, u64)> =
        pending_chapters.iter().map(|p| (p.start, p.end)).collect();
    match opts.allocations {
        Some(ledger) => {
            if let Err(err) = validate_cx_rows(
                ledger,
                rows,
                "counterexamples.toml",
                opts.check_contiguity,
                Some(&pending_ranges),
            ) {
                errors.push(CxValidationError::new(
                    err.target.unwrap_or_else(|| err.file.clone()),
                    err.reason,
                    err.message,
                ));
            }
        }
        None => match AllocationLedger::load_optional(opts.root) {
            Ok(Some(ledger)) => {
                if let Err(err) = validate_cx_rows(
                    &ledger,
                    rows,
                    "counterexamples.toml",
                    opts.check_contiguity,
                    Some(&pending_ranges),
                ) {
                    errors.push(CxValidationError::new(
                        err.target.unwrap_or_else(|| err.file.clone()),
                        err.reason,
                        err.message,
                    ));
                }
            }
            Ok(None) => {}
            Err(err) => {
                errors.push(CxValidationError::new(
                    err.target.unwrap_or_else(|| err.file.clone()),
                    err.reason,
                    err.message,
                ));
            }
        },
    }

    // Lazy pilot register handle (loaded at most once when any FACT entry names `PILOT-…`).
    let mut loaded_pilots: Option<Result<PilotRegister, String>> = None;
    let mut obligations = Vec::new();
    let mut runnable = Vec::new();

    for row in rows {
        let Some(row_num) = cx_number(&row.id) else {
            continue;
        };

        // 1. `same_as`: must name an existing strictly earlier entry (or, during partial-catalogue
        //    validation before later chapter beads land, a strictly earlier plan-time entry inside
        //    a chapter still in `pending_ranges`).
        let same_as = row.same_as.trim();
        if !same_as.is_empty() {
            match by_id.get(same_as).or_else(|| by_slug.get(same_as)).copied() {
                None => {
                    let pending_earlier_plan_time = cx_number(same_as).is_some_and(|target_num| {
                        target_num < row_num
                            && pending_ranges
                                .iter()
                                .any(|&(start, end)| target_num >= start && target_num <= end)
                    });
                    if !pending_earlier_plan_time {
                        errors.push(CxValidationError::new(
                            &row.id,
                            HarnessReason::SameAsInvalid,
                            format!("`same_as` names missing entry `{same_as}`"),
                        ));
                    }
                }
                Some((target_num, target)) => {
                    if target_num >= row_num {
                        errors.push(CxValidationError::new(
                            &row.id,
                            HarnessReason::SameAsInvalid,
                            format!(
                                "`same_as` names non-earlier entry `{}` (CX-{target_num:03} >= CX-{row_num:03})",
                                target.id
                            ),
                        ));
                    }
                }
            }
        }

        // 2. `case_supplied_by`: empty, bead/fixture reference (when numeric=true), or a later
        //    existing CX entry with `numeric = true` (with or without `same_as`).
        let sup = row.case_supplied_by.trim();
        if !sup.is_empty() {
            let is_cx_ref = sup.starts_with("CX-") || by_slug.contains_key(sup);
            if is_cx_ref {
                match by_id.get(sup).or_else(|| by_slug.get(sup)).copied() {
                    None => errors.push(CxValidationError::new(
                        &row.id,
                        HarnessReason::CaseSupplierInvalid,
                        format!("`case_supplied_by` names missing entry `{sup}`"),
                    )),
                    Some((sup_num, supplier)) => {
                        if sup_num <= row_num {
                            errors.push(CxValidationError::new(
                                &row.id,
                                HarnessReason::CaseSupplierInvalid,
                                format!(
                                    "`case_supplied_by` names non-later entry `{}` (CX-{sup_num:03} <= CX-{row_num:03})",
                                    supplier.id
                                ),
                            ));
                        } else if !supplier.numeric {
                            errors.push(CxValidationError::new(
                                &row.id,
                                HarnessReason::CaseSupplierInvalid,
                                format!(
                                    "`case_supplied_by` names `{}` which has `numeric = false`",
                                    supplier.id
                                ),
                            ));
                        }
                    }
                }
            } else if is_bead_fixture_ref(sup) {
                if !row.numeric {
                    errors.push(CxValidationError::new(
                        &row.id,
                        HarnessReason::CaseSupplierInvalid,
                        format!(
                            "`case_supplied_by` names bead/fixture `{sup}` while `numeric = false`"
                        ),
                    ));
                }
            } else {
                errors.push(CxValidationError::new(
                    &row.id,
                    HarnessReason::CaseSupplierInvalid,
                    format!(
                        "`case_supplied_by` value `{sup}` is neither an existing later CX entry nor a bead/fixture reference"
                    ),
                ));
            }
        }

        // 3. FACT `rerun` presence and pilot-register agreement.
        if is_fact_label(&row.label) {
            match row.rerun {
                None => {
                    errors.push(CxValidationError::new(
                        &row.id,
                        HarnessReason::FactWithoutRerun,
                        "FACT entry must declare `rerun` (`false` until reproduced, `true` with `rerun_receipt` thereafter)",
                    ));
                }
                Some(rerun_val) => {
                    let pilot_ids = extract_pilot_ids(&row.label);
                    if !pilot_ids.is_empty() {
                        let pilot_reg = match opts.pilots {
                            Some(p) => Ok(p),
                            None => {
                                if loaded_pilots.is_none() {
                                    loaded_pilots =
                                        Some(load_register(opts.root).map_err(|e| e.to_string()));
                                }
                                match loaded_pilots.as_ref().expect("pilot load attempted") {
                                    Ok(reg) => Ok(reg),
                                    Err(msg) => Err(msg.as_str()),
                                }
                            }
                        };
                        match pilot_reg {
                            Err(msg) => {
                                for pid in &pilot_ids {
                                    errors.push(CxValidationError::new(
                                        &row.id,
                                        HarnessReason::RerunDisagreesWithPilot,
                                        format!(
                                            "cannot verify pilot `{pid}`: failed loading pilot register: {msg}"
                                        ),
                                    ));
                                }
                            }
                            Ok(reg) => {
                                check_pilot_agreement(
                                    row,
                                    rerun_val,
                                    &pilot_ids,
                                    reg,
                                    opts.root,
                                    &mut errors,
                                );
                            }
                        }
                    } else if rerun_val && row.rerun_receipt.trim().is_empty() {
                        errors.push(CxValidationError::new(
                            &row.id,
                            HarnessReason::FactWithoutRerun,
                            "FACT entry with `rerun = true` must carry a non-empty `rerun_receipt`",
                        ));
                    }
                }
            }
        } else if row.rerun.is_some() {
            errors.push(CxValidationError::new(
                &row.id,
                HarnessReason::FactWithoutRerun,
                "`rerun` is permitted on FACT entries only",
            ));
        }

        // 4. Plant uniqueness and runnable-requires-plant check (`plant-missing`).
        let mut seen_plants = BTreeSet::new();
        for p in &row.plant {
            if p.id.trim().is_empty() {
                errors.push(CxValidationError::new(
                    &row.id,
                    HarnessReason::PlantMissing,
                    "plant entry has empty `id`",
                ));
            } else if !seen_plants.insert(p.id.as_str()) {
                errors.push(CxValidationError::new(
                    &row.id,
                    HarnessReason::Reused,
                    format!("duplicate plant id `{}` within `{}`", p.id, row.id),
                ));
            }
        }

        let is_obl = is_cx_obligation(row);
        if is_obl {
            obligations.push(row.id.clone());
        } else {
            runnable.push(row.id.clone());
            if row.plant.is_empty() {
                errors.push(CxValidationError::new(
                    &row.id,
                    HarnessReason::PlantMissing,
                    "runnable counterexample entry must name at least one `plant`",
                ));
            }
        }
    }

    errors.sort();
    errors.dedup();

    CxValidationReport {
        plan_time_count,
        plan_time_word_only_count,
        plan_time_same_as_count,
        appended_count,
        appended_same_as_count,
        pending_chapters,
        pending_beads,
        chapters,
        obligations,
        runnable,
        errors,
    }
}

fn check_pilot_agreement(
    row: &Counterexample,
    rerun_val: bool,
    pilot_ids: &[String],
    reg: &PilotRegister,
    root: &Path,
    errors: &mut Vec<CxValidationError>,
) {
    // A case can require multiple experiments (CX-018). A partial rerun
    // licenses nothing. Still check every identifier, even after a pending one.
    let mut disagree = |detail| {
        errors.push(CxValidationError::new(
            &row.id,
            HarnessReason::RerunDisagreesWithPilot,
            detail,
        ));
    };
    let mut reproduced = Vec::new();
    for id in pilot_ids {
        let Some(rec) = reg.get(id) else {
            disagree(format!("missing pilot record `{id}`"));
            continue;
        };
        let status = rerun_status_in(reg, id, Some(root), None).unwrap_or(RerunStatus::NotRun);
        if status == RerunStatus::Reproduced {
            reproduced.push(rec);
        } else if rerun_val || !row.rerun_receipt.trim().is_empty() {
            disagree(format!(
                "pilot `{id}` is {status}: expected rerun = false and empty rerun_receipt"
            ));
        }
    }
    if reproduced.len() != pilot_ids.len() {
        return;
    }
    // Keep the original single-hash representation. In a joint case the
    // whitespace-separated hashes correspond to the pilots in label order.
    let receipts: Vec<_> = row.rerun_receipt.split_whitespace().collect();
    if !rerun_val || receipts.len() != reproduced.len() {
        disagree(format!(
            "reproduced pilots {} require rerun = true and one receipt each",
            pilot_ids.join(", ")
        ));
        return;
    }
    for (rec, receipt) in reproduced.iter().zip(receipts) {
        if !rec.results.iter().any(|r| r.receipt.trim() == receipt) {
            disagree(format!(
                "receipt `{receipt}` does not belong to reproduced pilot `{}`",
                rec.id
            ));
        }
    }
}

fn is_bead_fixture_ref(s: &str) -> bool {
    let prefixes = ["N", "BD-", "SPEC-", "UWM-", "NEG-", "FD-", "WP-"];
    let first_tok = s
        .split(|c: char| c.is_ascii_whitespace() || c == ':' || c == ',')
        .next()
        .unwrap_or("");
    if let Some(sec) = first_tok.strip_prefix('§') {
        return !sec.is_empty()
            && sec.bytes().any(|b| b.is_ascii_digit())
            && sec.bytes().all(|b| b.is_ascii_digit() || b == b'.');
    }
    if first_tok.is_empty() || !first_tok.contains('-') {
        return false;
    }
    if let Some(rest) = first_tok.strip_prefix('N') {
        let has_digit = rest.as_bytes().first().is_some_and(u8::is_ascii_digit);
        return has_digit
            && first_tok
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-');
    }
    prefixes[1..].iter().any(|p| first_tok.starts_with(p))
        && first_tok
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
}
