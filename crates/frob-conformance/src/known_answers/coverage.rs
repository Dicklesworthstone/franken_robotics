#![deny(unsafe_code)]

//! Suite coverage expectation table, meta-checks, and obligations burn-down report
//! (`N38b-49`, Appendix M.37, Appendix N.35, §38.6, §38.15 `GATE-GAUNT-02`).
//!
//! Authority:
//! - Plan-time expectation table & dated changes: `crates/frob-conformance/registry/coverage_plan_time.toml`
//! - Plan-time 835-row seed fixture: `crates/frob-conformance/tests/fixtures/ka_seed/plan_time_835.toml`
//! - Live known-answer registry: `crates/frob-conformance/registry/known_answers.toml`
//! - Burn-down report output: `target/gauntlet/obligations.json` (or `$FROB_OBLIGATIONS_OUT`)
//!
//! Determinism class D0; zero `unsafe`; library functions print nothing (rule L-7).

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fmt::{self, Write as _};
use std::fs::{self, File};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use frob_core::canon::{CanonError, Canonical, Value as CanonValue, to_canonical};
use frob_core::id::hash_blob;
use frob_core::json::{self, Limits};
use frob_core::registry::toml::{self, Fields, Value as TomlValue};
use frob_core::testkit::registry::{Controls, KNOWN_ANSWERS_PATH, KnownAnswers, Row, Tolerance};

use crate::counterexamples::chapters::{
    PLAN_TIME_CX_CHAPTERS, PLAN_TIME_CX_COUNT, PLAN_TIME_SAME_AS_COUNT, PLAN_TIME_WORD_ONLY_COUNT,
};
use crate::gates_v0::GateRegistry;
use crate::known_answers::control_obligations::row_has_valid_registered_control;
use crate::known_answers::derivation::{DerivationFile, load_derivation_file};
use crate::known_answers::validate::{
    Eligibility, RegistryReport, RowReport, TierCounts, ValidationOptions, is_boundary_only,
    is_no_stated_control, validate_rows,
};
use crate::known_answers::{
    PLAN_TIME_NO_CONTROL, PLAN_TIME_PRINTED_SAME_AS, PLAN_TIME_ROW_COUNT,
    PLAN_TIME_SEED_FIXTURE_PATH, PLAN_TIME_TIERS, PLAN_TIME_TO_SET, PRINTED_SAME_AS_PAIRS,
    ka_number, row_key, workspace_root,
};
use crate::pilots::{PilotRegister, RerunStatus, load_register, rerun_status_in};
use crate::tiers::Milestone;

/// Canonical workspace-relative path of the plan-time coverage expectation table.
pub const COVERAGE_PLAN_TIME_PATH: &str =
    "crates/frob-conformance/registry/coverage_plan_time.toml";

/// Expected schema header of `coverage_plan_time.toml`.
pub const COVERAGE_PLAN_TIME_SCHEMA: &str = "frob.gauntlet.coverage-plan-time/1";

/// Canonical workspace-relative path of the generated obligations burn-down report.
pub const OBLIGATIONS_REPORT_PATH: &str = "target/gauntlet/obligations.json";

/// Schema identifier of `target/gauntlet/obligations.json`.
pub const OBLIGATIONS_REPORT_SCHEMA: &str = "frob.gauntlet.obligations/1";

/// First adopted row number added by the verification chapter (`KA-836..=KA-849`).
pub const ADOPTED_KA_START: u64 = 836;
/// Last adopted row number added by the verification chapter (`KA-836..=KA-849`).
pub const ADOPTED_KA_END: u64 = 849;
/// First adopted catalogue entry number added by the verification chapter (`CX-385..=CX-400`).
pub const ADOPTED_CX_START: u64 = 385;
/// Last adopted catalogue entry number added by the verification chapter (`CX-385..=CX-400`).
pub const ADOPTED_CX_END: u64 = 400;

/// Owning bead for each burn-down obligation column (`N38b-49` Scope).
pub const BEAD_OBLIGATION_TOLERANCE: &str = "N38b-27";
pub const BEAD_OBLIGATION_CONTROL: &str = "N38b-28";
pub const BEAD_OBLIGATION_DERIVATION: &str = "N38b-47";
pub const BEAD_OBLIGATION_UNRECONCILED: &str = "N38b-50";

/// Closed list of all 38 design chapters (35 with plan-time rows + 3 without rows).
///
/// Every chapter in the design must either have rows in `[[chapter]]` or appear in
/// `[[chapters_without_rows]]` with a one-line reason (`N38b-49`, DESIGN).
pub const DESIGN_CHAPTERS: &[(&str, &str)] = &[
    ("Document control", "Part 0"),
    ("What exists, what is missing", "§1"),
    ("The ten-fold thesis", "§2"),
    ("Principles", "§3"),
    ("Bets", "§4"),
    ("Reader table", "§5"),
    ("Goals", "§6"),
    ("North-Star scenarios", "§7"),
    ("The seven claims", "§8"),
    ("Doctrine", "§9"),
    ("The constructions", "§10"),
    ("Conventions", "§11"),
    ("Lemma", "§12"),
    ("Marrow", "§13"),
    ("Skeleton", "§14"),
    ("Sinew", "§15"),
    ("Kinesis", "§16"),
    ("Phylum", "§17"),
    ("Traction", "§18"),
    ("Habitat", "§19"),
    ("Sensorium", "§20"),
    ("Spark", "§21"),
    ("Reflex", "§22"),
    ("Cortex", "§23"),
    ("Arena", "§24"),
    ("Augur", "§25"),
    ("Nemesis", "§26"),
    ("Autopsy", "§27"),
    ("Atelier", "§28"),
    ("Chronicle", "§29"),
    ("Ground", "§30"),
    ("Foundry", "§31"),
    ("Tether", "§32"),
    ("Suite consumption", "§33"),
    ("Workspace", "§34"),
    ("Numerics", "§35"),
    ("Performance", "§36"),
    ("Safety", "§37"),
];

/// Expected three design chapters without known-answer rows.
pub const EXPECTED_CHAPTERS_WITHOUT_ROWS: &[&str] = &["Principles", "Reader table", "Goals"];

/// Locate the workspace root for coverage checks, honoring `FROB_COVERAGE_ROOT` before
/// delegating to [`workspace_root`].
#[must_use]
pub fn coverage_workspace_root() -> PathBuf {
    if let Some(ov) = env::var_os("FROB_COVERAGE_ROOT")
        && !ov.is_empty()
    {
        return PathBuf::from(ov);
    }
    workspace_root()
}

/// Structured error returned by coverage table parsing, meta-checks, and burn-down enforcement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverageError {
    pub check: String,
    pub message: String,
}

impl CoverageError {
    #[must_use]
    pub fn new(check: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            check: check.into(),
            message: message.into(),
        }
    }
}

impl fmt::Display for CoverageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "coverage check `{}` failed: {}",
            self.check, self.message
        )
    }
}

impl std::error::Error for CoverageError {}

/// Plan-time totals section `[totals]` of `coverage_plan_time.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverageTotals {
    pub ka_rows: usize,
    pub no_stated_control: usize,
    pub tolerance_to_set: usize,
    pub cx_entries: usize,
    pub ka_shared_fixture_marks: usize,
    pub cx_shared_fixture_marks: usize,
    pub cx_words_only: usize,
    pub tiers: TierCounts,
    pub shared_fixture_rows: Vec<String>,
}

/// One chapter record `[[chapter]]` in `coverage_plan_time.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChapterExpectation {
    pub name: String,
    pub section: String,
    pub ka_rows: usize,
    pub ka_start: u64,
    pub ka_end: u64,
    pub no_stated_control: usize,
    pub tolerance_to_set: usize,
    pub cx_entries: usize,
    pub cx_start: u64,
    pub cx_end: u64,
    pub owner_bead: String,
}

/// One entry `[[chapters_without_rows]]` in `coverage_plan_time.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChapterWithoutRows {
    pub name: String,
    pub section: String,
    pub reason: String,
}

/// Kind of dated row-naming change recorded in `[[change]]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ChangeKind {
    AdoptedAddition,
    ObligationClosed,
    RowAppended,
    RowWithdrawn,
    MilestoneMoved,
}

impl ChangeKind {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "adopted-addition" => Some(Self::AdoptedAddition),
            "obligation-closed" => Some(Self::ObligationClosed),
            "row-appended" => Some(Self::RowAppended),
            "row-withdrawn" => Some(Self::RowWithdrawn),
            "milestone-moved" => Some(Self::MilestoneMoved),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AdoptedAddition => "adopted-addition",
            Self::ObligationClosed => "obligation-closed",
            Self::RowAppended => "row-appended",
            Self::RowWithdrawn => "row-withdrawn",
            Self::MilestoneMoved => "milestone-moved",
        }
    }
}

/// Coverage or burn-down column named by a `[[change]]` line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ChangeColumn {
    KaRows,
    CxEntries,
    Control,
    Tolerance,
    Derivation,
    Unreconciled,
}

impl ChangeColumn {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "ka_rows" => Some(Self::KaRows),
            "cx_entries" => Some(Self::CxEntries),
            "control" => Some(Self::Control),
            "tolerance" => Some(Self::Tolerance),
            "derivation" => Some(Self::Derivation),
            "unreconciled" => Some(Self::Unreconciled),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::KaRows => "ka_rows",
            Self::CxEntries => "cx_entries",
            Self::Control => "control",
            Self::Tolerance => "tolerance",
            Self::Derivation => "derivation",
            Self::Unreconciled => "unreconciled",
        }
    }
}

/// One dated, row-naming change entry `[[change]]` in `coverage_plan_time.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatedChange {
    pub date: String,
    pub kind: ChangeKind,
    pub chapter: String,
    pub column: ChangeColumn,
    pub rows: Vec<String>,
    pub bead: String,
    pub note: String,
}

/// Complete parsed `crates/frob-conformance/registry/coverage_plan_time.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoveragePlanTime {
    pub schema: String,
    pub totals: CoverageTotals,
    pub chapters: Vec<ChapterExpectation>,
    pub chapters_without_rows: Vec<ChapterWithoutRows>,
    pub changes: Vec<DatedChange>,
}

impl CoveragePlanTime {
    /// Load `crates/frob-conformance/registry/coverage_plan_time.toml` from `root`.
    pub fn load(root: &Path) -> Result<Self, CoverageError> {
        let path = root.join(COVERAGE_PLAN_TIME_PATH);
        let bytes = fs::read(&path).map_err(|e| {
            CoverageError::new(
                "load_coverage_plan_time",
                format!("failed reading `{}`: {e}", path.display()),
            )
        })?;
        Self::parse_bytes(&bytes, COVERAGE_PLAN_TIME_PATH)
    }

    /// Parse `coverage_plan_time.toml` bytes in the strict `frob_core::registry::toml` subset.
    pub fn parse_bytes(bytes: &[u8], file: &str) -> Result<Self, CoverageError> {
        let root = toml::parse(bytes)
            .map_err(|e| CoverageError::new("parse_coverage_plan_time", format!("{file}: {e}")))?;
        let mut top = Fields::new(root, "coverage_plan_time");
        let schema = top
            .require_str("schema")
            .map_err(|e| CoverageError::new("parse_coverage_plan_time", format!("{file}: {e}")))?;
        if schema != COVERAGE_PLAN_TIME_SCHEMA {
            return Err(top.fail(CoverageError::new(
                "parse_coverage_plan_time",
                format!(
                    "{file}: unexpected schema `{schema}` (expected `{COVERAGE_PLAN_TIME_SCHEMA}`)"
                ),
            )));
        }

        let totals_tbl = top
            .require_table("totals")
            .map_err(|e| CoverageError::new("parse_coverage_plan_time", format!("{file}: {e}")))?;
        let totals = parse_totals(totals_tbl, file).map_err(|e| top.fail(e))?;

        let raw_chapters = top
            .require_array("chapter")
            .map_err(|e| CoverageError::new("parse_coverage_plan_time", format!("{file}: {e}")))?;
        let mut chapters = Vec::with_capacity(raw_chapters.len());
        for (idx, sp) in raw_chapters.into_iter().enumerate() {
            let tbl = match sp.value {
                TomlValue::Table(t) => t,
                other => {
                    return Err(top.fail(CoverageError::new(
                        "parse_coverage_plan_time",
                        format!(
                            "{file}: chapter[{idx}] expected table, found {}",
                            other.type_name()
                        ),
                    )));
                }
            };
            let ch = parse_chapter(tbl, idx, file).map_err(|e| top.fail(e))?;
            chapters.push(ch);
        }

        let raw_without = top
            .opt_array("chapters_without_rows")
            .map_err(|e| CoverageError::new("parse_coverage_plan_time", format!("{file}: {e}")))?
            .unwrap_or_default();
        let mut chapters_without_rows = Vec::with_capacity(raw_without.len());
        for (idx, sp) in raw_without.into_iter().enumerate() {
            let tbl = match sp.value {
                TomlValue::Table(t) => t,
                other => {
                    return Err(top.fail(CoverageError::new(
                        "parse_coverage_plan_time",
                        format!(
                            "{file}: chapters_without_rows[{idx}] expected table, found {}",
                            other.type_name()
                        ),
                    )));
                }
            };
            let entry = parse_chapter_without_rows(tbl, idx, file).map_err(|e| top.fail(e))?;
            chapters_without_rows.push(entry);
        }

        let raw_changes = top
            .opt_array("change")
            .map_err(|e| CoverageError::new("parse_coverage_plan_time", format!("{file}: {e}")))?
            .unwrap_or_default();
        let mut changes = Vec::with_capacity(raw_changes.len());
        for (idx, sp) in raw_changes.into_iter().enumerate() {
            let tbl = match sp.value {
                TomlValue::Table(t) => t,
                other => {
                    return Err(top.fail(CoverageError::new(
                        "parse_coverage_plan_time",
                        format!(
                            "{file}: change[{idx}] expected table, found {}",
                            other.type_name()
                        ),
                    )));
                }
            };
            let change = parse_dated_change(tbl, idx, file).map_err(|e| top.fail(e))?;
            changes.push(change);
        }

        top.finish()
            .map_err(|e| CoverageError::new("parse_coverage_plan_time", format!("{file}: {e}")))?;

        Ok(Self {
            schema,
            totals,
            chapters,
            chapters_without_rows,
            changes,
        })
    }

    /// Find the plan-time chapter matching a numeric KA id (`1..=835`).
    #[must_use]
    pub fn chapter_for_ka_number(&self, num: u64) -> Option<&ChapterExpectation> {
        self.chapters
            .iter()
            .find(|ch| num >= ch.ka_start && num <= ch.ka_end)
    }

    /// Map any row (plan-time, adopted `KA-836..=849`, or unnumbered slugged row) to
    /// `(chapter_name, section, owner_bead)`.
    #[must_use]
    pub fn classify_row(&self, row: &Row) -> (String, String, String) {
        if let Some(num) = ka_number(&row.id) {
            if let Some(ch) = self.chapter_for_ka_number(num) {
                return (ch.name.clone(), ch.section.clone(), ch.owner_bead.clone());
            }
            if (ADOPTED_KA_START..=ADOPTED_KA_END).contains(&num) {
                return (
                    "Verification".to_owned(),
                    "§38".to_owned(),
                    "N38-KA".to_owned(),
                );
            }
        }
        let sec = row.section.trim();
        if sec.starts_with("C-") {
            if let Some(ch) = self.chapters.iter().find(|c| c.section == "§10") {
                return (ch.name.clone(), ch.section.clone(), ch.owner_bead.clone());
            }
            return (
                "The constructions".to_owned(),
                "§10".to_owned(),
                "N10-KA1".to_owned(),
            );
        }
        if let Some(rest) = sec.strip_prefix('§') {
            let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
            if !digits.is_empty() {
                let sec_tag = format!("§{digits}");
                if let Some(ch) = self.chapters.iter().find(|c| c.section == sec_tag) {
                    return (ch.name.clone(), ch.section.clone(), ch.owner_bead.clone());
                }
                if digits == "38" {
                    return (
                        "Verification".to_owned(),
                        "§38".to_owned(),
                        "N38-KA".to_owned(),
                    );
                }
            }
        }
        // Fallback: check dated changes naming this row.
        let key = row_key(row);
        if let Some(dc) = self
            .changes
            .iter()
            .find(|c| c.rows.iter().any(|r| r == key))
        {
            if let Some(ch) = self.chapters.iter().find(|c| c.name == dc.chapter) {
                return (ch.name.clone(), ch.section.clone(), dc.bead.clone());
            }
            return (dc.chapter.clone(), sec.to_owned(), dc.bead.clone());
        }
        (
            "Unclassified".to_owned(),
            sec.to_owned(),
            "N38b-49".to_owned(),
        )
    }
}

fn require_nonneg_usize(
    fields: &mut Fields,
    key: &str,
    ctx: &str,
    file: &str,
) -> Result<usize, CoverageError> {
    let raw = fields.require_int(key).map_err(|e| {
        CoverageError::new("parse_coverage_plan_time", format!("{file}: {ctx}: {e}"))
    })?;
    usize::try_from(raw).map_err(|_| {
        CoverageError::new(
            "parse_coverage_plan_time",
            format!("{file}: {ctx}.{key} must be non-negative, got {raw}"),
        )
    })
}

fn require_nonneg_u64(
    fields: &mut Fields,
    key: &str,
    ctx: &str,
    file: &str,
) -> Result<u64, CoverageError> {
    let raw = fields.require_int(key).map_err(|e| {
        CoverageError::new("parse_coverage_plan_time", format!("{file}: {ctx}: {e}"))
    })?;
    u64::try_from(raw).map_err(|_| {
        CoverageError::new(
            "parse_coverage_plan_time",
            format!("{file}: {ctx}.{key} must be non-negative, got {raw}"),
        )
    })
}

fn parse_string_array(
    raw: Vec<toml::Spanned<TomlValue>>,
    ctx: &str,
    file: &str,
) -> Result<Vec<String>, CoverageError> {
    let mut out = Vec::with_capacity(raw.len());
    for (idx, sp) in raw.into_iter().enumerate() {
        match sp.value {
            TomlValue::Str(s) => {
                if s.trim().is_empty() {
                    return Err(CoverageError::new(
                        "parse_coverage_plan_time",
                        format!("{file}: {ctx}[{idx}] must be non-empty"),
                    ));
                }
                out.push(s);
            }
            other => {
                return Err(CoverageError::new(
                    "parse_coverage_plan_time",
                    format!(
                        "{file}: {ctx}[{idx}] expected string, found {}",
                        other.type_name()
                    ),
                ));
            }
        }
    }
    Ok(out)
}

fn parse_totals(tbl: toml::Table, file: &str) -> Result<CoverageTotals, CoverageError> {
    let mut f = Fields::new(tbl, "totals");
    let ka_rows = require_nonneg_usize(&mut f, "ka_rows", "totals", file).map_err(|e| f.fail(e))?;
    let no_stated_control =
        require_nonneg_usize(&mut f, "no_stated_control", "totals", file).map_err(|e| f.fail(e))?;
    let tolerance_to_set =
        require_nonneg_usize(&mut f, "tolerance_to_set", "totals", file).map_err(|e| f.fail(e))?;
    let cx_entries =
        require_nonneg_usize(&mut f, "cx_entries", "totals", file).map_err(|e| f.fail(e))?;
    let ka_shared_fixture_marks =
        require_nonneg_usize(&mut f, "ka_shared_fixture_marks", "totals", file)
            .map_err(|e| f.fail(e))?;
    let cx_shared_fixture_marks =
        require_nonneg_usize(&mut f, "cx_shared_fixture_marks", "totals", file)
            .map_err(|e| f.fail(e))?;
    let cx_words_only =
        require_nonneg_usize(&mut f, "cx_words_only", "totals", file).map_err(|e| f.fail(e))?;

    let tiers_tbl = f
        .require_table("tiers")
        .map_err(|e| CoverageError::new("parse_coverage_plan_time", format!("{file}: {e}")))?;
    let tiers = parse_tiers(tiers_tbl, file).map_err(|e| f.fail(e))?;

    let raw_shared = f
        .require_array("shared_fixture_rows")
        .map_err(|e| CoverageError::new("parse_coverage_plan_time", format!("{file}: {e}")))?;
    let shared_fixture_rows = parse_string_array(raw_shared, "totals.shared_fixture_rows", file)
        .map_err(|e| f.fail(e))?;

    f.finish()
        .map_err(|e| CoverageError::new("parse_coverage_plan_time", format!("{file}: {e}")))?;

    Ok(CoverageTotals {
        ka_rows,
        no_stated_control,
        tolerance_to_set,
        cx_entries,
        ka_shared_fixture_marks,
        cx_shared_fixture_marks,
        cx_words_only,
        tiers,
        shared_fixture_rows,
    })
}

fn parse_tiers(tbl: toml::Table, file: &str) -> Result<TierCounts, CoverageError> {
    let mut f = Fields::new(tbl, "totals.tiers");
    let g0 = require_nonneg_usize(&mut f, "G0", "totals.tiers", file).map_err(|e| f.fail(e))?;
    let g1 = require_nonneg_usize(&mut f, "G1", "totals.tiers", file).map_err(|e| f.fail(e))?;
    let g2 = require_nonneg_usize(&mut f, "G2", "totals.tiers", file).map_err(|e| f.fail(e))?;
    let g3 = require_nonneg_usize(&mut f, "G3", "totals.tiers", file).map_err(|e| f.fail(e))?;
    let g4 = require_nonneg_usize(&mut f, "G4", "totals.tiers", file).map_err(|e| f.fail(e))?;
    let g5 = require_nonneg_usize(&mut f, "G5", "totals.tiers", file).map_err(|e| f.fail(e))?;
    f.finish()
        .map_err(|e| CoverageError::new("parse_coverage_plan_time", format!("{file}: {e}")))?;
    Ok(TierCounts {
        g0,
        g1,
        g2,
        g3,
        g4,
        g5,
    })
}

fn parse_chapter(
    tbl: toml::Table,
    idx: usize,
    file: &str,
) -> Result<ChapterExpectation, CoverageError> {
    let ctx = format!("chapter[{idx}]");
    let mut f = Fields::new(tbl, ctx.clone());
    let name = f
        .require_str("name")
        .map_err(|e| CoverageError::new("parse_coverage_plan_time", format!("{file}: {e}")))?;
    let section = f
        .require_str("section")
        .map_err(|e| CoverageError::new("parse_coverage_plan_time", format!("{file}: {e}")))?;
    let ka_rows = require_nonneg_usize(&mut f, "ka_rows", &ctx, file).map_err(|e| f.fail(e))?;
    let ka_start = require_nonneg_u64(&mut f, "ka_start", &ctx, file).map_err(|e| f.fail(e))?;
    let ka_end = require_nonneg_u64(&mut f, "ka_end", &ctx, file).map_err(|e| f.fail(e))?;
    let no_stated_control =
        require_nonneg_usize(&mut f, "no_stated_control", &ctx, file).map_err(|e| f.fail(e))?;
    let tolerance_to_set =
        require_nonneg_usize(&mut f, "tolerance_to_set", &ctx, file).map_err(|e| f.fail(e))?;
    let cx_entries =
        require_nonneg_usize(&mut f, "cx_entries", &ctx, file).map_err(|e| f.fail(e))?;
    let cx_start = require_nonneg_u64(&mut f, "cx_start", &ctx, file).map_err(|e| f.fail(e))?;
    let cx_end = require_nonneg_u64(&mut f, "cx_end", &ctx, file).map_err(|e| f.fail(e))?;
    let owner_bead = f
        .require_str("owner_bead")
        .map_err(|e| CoverageError::new("parse_coverage_plan_time", format!("{file}: {e}")))?;
    if name.trim().is_empty() || section.trim().is_empty() || owner_bead.trim().is_empty() {
        return Err(f.fail(CoverageError::new(
            "parse_coverage_plan_time",
            format!("{file}: {ctx} name, section, and owner_bead must be non-empty"),
        )));
    }
    f.finish()
        .map_err(|e| CoverageError::new("parse_coverage_plan_time", format!("{file}: {e}")))?;
    Ok(ChapterExpectation {
        name,
        section,
        ka_rows,
        ka_start,
        ka_end,
        no_stated_control,
        tolerance_to_set,
        cx_entries,
        cx_start,
        cx_end,
        owner_bead,
    })
}

fn parse_chapter_without_rows(
    tbl: toml::Table,
    idx: usize,
    file: &str,
) -> Result<ChapterWithoutRows, CoverageError> {
    let ctx = format!("chapters_without_rows[{idx}]");
    let mut f = Fields::new(tbl, ctx.clone());
    let name = f
        .require_str("name")
        .map_err(|e| CoverageError::new("parse_coverage_plan_time", format!("{file}: {e}")))?;
    let section = f
        .require_str("section")
        .map_err(|e| CoverageError::new("parse_coverage_plan_time", format!("{file}: {e}")))?;
    let reason = f
        .require_str("reason")
        .map_err(|e| CoverageError::new("parse_coverage_plan_time", format!("{file}: {e}")))?;
    if name.trim().is_empty() || section.trim().is_empty() || reason.trim().is_empty() {
        return Err(f.fail(CoverageError::new(
            "parse_coverage_plan_time",
            format!("{file}: {ctx} name, section, and reason must be non-empty"),
        )));
    }
    f.finish()
        .map_err(|e| CoverageError::new("parse_coverage_plan_time", format!("{file}: {e}")))?;
    Ok(ChapterWithoutRows {
        name,
        section,
        reason,
    })
}

fn parse_dated_change(
    tbl: toml::Table,
    idx: usize,
    file: &str,
) -> Result<DatedChange, CoverageError> {
    let ctx = format!("change[{idx}]");
    let mut f = Fields::new(tbl, ctx.clone());
    let date = f
        .require_str("date")
        .map_err(|e| CoverageError::new("parse_coverage_plan_time", format!("{file}: {e}")))?;
    if !is_valid_iso_date(&date) {
        return Err(f.fail(CoverageError::new(
            "parse_coverage_plan_time",
            format!("{file}: {ctx}.date `{date}` must be ISO YYYY-MM-DD"),
        )));
    }
    let kind_raw = f
        .require_str("kind")
        .map_err(|e| CoverageError::new("parse_coverage_plan_time", format!("{file}: {e}")))?;
    let Some(kind) = ChangeKind::parse(&kind_raw) else {
        return Err(f.fail(CoverageError::new(
            "parse_coverage_plan_time",
            format!("{file}: {ctx}.kind unknown value `{kind_raw}`"),
        )));
    };
    let chapter = f
        .require_str("chapter")
        .map_err(|e| CoverageError::new("parse_coverage_plan_time", format!("{file}: {e}")))?;
    let column_raw = f
        .require_str("column")
        .map_err(|e| CoverageError::new("parse_coverage_plan_time", format!("{file}: {e}")))?;
    let Some(column) = ChangeColumn::parse(&column_raw) else {
        return Err(f.fail(CoverageError::new(
            "parse_coverage_plan_time",
            format!("{file}: {ctx}.column unknown value `{column_raw}`"),
        )));
    };
    let raw_rows = f
        .require_array("rows")
        .map_err(|e| CoverageError::new("parse_coverage_plan_time", format!("{file}: {e}")))?;
    let rows = parse_string_array(raw_rows, &format!("{ctx}.rows"), file).map_err(|e| f.fail(e))?;
    if rows.is_empty() {
        return Err(f.fail(CoverageError::new(
            "parse_coverage_plan_time",
            format!("{file}: {ctx}.rows must name at least one row"),
        )));
    }
    let bead = f
        .require_str("bead")
        .map_err(|e| CoverageError::new("parse_coverage_plan_time", format!("{file}: {e}")))?;
    let note = f
        .opt_str("note")
        .map_err(|e| CoverageError::new("parse_coverage_plan_time", format!("{file}: {e}")))?
        .unwrap_or_default();
    if chapter.trim().is_empty() || bead.trim().is_empty() {
        return Err(f.fail(CoverageError::new(
            "parse_coverage_plan_time",
            format!("{file}: {ctx} chapter and bead must be non-empty"),
        )));
    }
    f.finish()
        .map_err(|e| CoverageError::new("parse_coverage_plan_time", format!("{file}: {e}")))?;
    Ok(DatedChange {
        date,
        kind,
        chapter,
        column,
        rows,
        bead,
        note,
    })
}

fn is_valid_iso_date(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return false;
    }
    let Ok(year) = s[0..4].parse::<u32>() else {
        return false;
    };
    let Ok(month) = s[5..7].parse::<u32>() else {
        return false;
    };
    let Ok(day) = s[8..10].parse::<u32>() else {
        return false;
    };
    (2020..=2100).contains(&year) && (1..=12).contains(&month) && (1..=31).contains(&day)
}

/// Load the 835-row Appendix M plan-time seed fixture from `root`.
pub fn load_plan_time_seed(root: &Path) -> Result<KnownAnswers, CoverageError> {
    let path = root.join(PLAN_TIME_SEED_FIXTURE_PATH);
    let bytes = fs::read(&path).map_err(|e| {
        CoverageError::new(
            "load_plan_time_seed",
            format!("failed reading `{}`: {e}", path.display()),
        )
    })?;
    KnownAnswers::parse_bytes(&bytes, PLAN_TIME_SEED_FIXTURE_PATH)
        .map_err(|e| CoverageError::new("load_plan_time_seed", e.to_string()))
}

// ============================================================================
// Meta-checks (`N38b-49`)
// ============================================================================

/// Observed counts for one plan-time chapter recounted from the registry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChapterObserved {
    pub name: String,
    pub section: String,
    pub ka_rows: usize,
    pub no_stated_control: usize,
    pub tolerance_to_set: usize,
    pub cx_entries: usize,
}

/// Check that the 35 chapter rows sum to 835, 325, 133, 384 and the tier counts sum to 835.
pub fn check_column_sums(exp: &CoveragePlanTime) -> Result<(), CoverageError> {
    let mut errs = Vec::new();
    if exp.chapters.len() != 35 {
        errs.push(format!(
            "expected 35 chapter rows, found {}",
            exp.chapters.len()
        ));
    }
    let sum_ka: usize = exp.chapters.iter().map(|c| c.ka_rows).sum();
    let sum_nc: usize = exp.chapters.iter().map(|c| c.no_stated_control).sum();
    let sum_ts: usize = exp.chapters.iter().map(|c| c.tolerance_to_set).sum();
    let sum_cx: usize = exp.chapters.iter().map(|c| c.cx_entries).sum();

    if sum_ka != PLAN_TIME_ROW_COUNT || exp.totals.ka_rows != PLAN_TIME_ROW_COUNT {
        errs.push(format!(
            "ka_rows sum={sum_ka}, totals.ka_rows={}, expected {PLAN_TIME_ROW_COUNT}",
            exp.totals.ka_rows
        ));
    }
    if sum_nc != PLAN_TIME_NO_CONTROL || exp.totals.no_stated_control != PLAN_TIME_NO_CONTROL {
        errs.push(format!(
            "no_stated_control sum={sum_nc}, totals.no_stated_control={}, expected {PLAN_TIME_NO_CONTROL}",
            exp.totals.no_stated_control
        ));
    }
    if sum_ts != PLAN_TIME_TO_SET || exp.totals.tolerance_to_set != PLAN_TIME_TO_SET {
        errs.push(format!(
            "tolerance_to_set sum={sum_ts}, totals.tolerance_to_set={}, expected {PLAN_TIME_TO_SET}",
            exp.totals.tolerance_to_set
        ));
    }
    if sum_cx != PLAN_TIME_CX_COUNT || exp.totals.cx_entries != PLAN_TIME_CX_COUNT {
        errs.push(format!(
            "cx_entries sum={sum_cx}, totals.cx_entries={}, expected {PLAN_TIME_CX_COUNT}",
            exp.totals.cx_entries
        ));
    }

    let t = &exp.totals.tiers;
    let observed_tiers = [
        ("G0", t.g0),
        ("G1", t.g1),
        ("G2", t.g2),
        ("G3", t.g3),
        ("G4", t.g4),
        ("G5", t.g5),
    ];
    for ((name, obs), (exp_name, exp_cnt)) in observed_tiers.iter().zip(PLAN_TIME_TIERS.iter()) {
        debug_assert_eq!(name, exp_name);
        if obs != exp_cnt {
            errs.push(format!("tier {name}: observed {obs}, expected {exp_cnt}"));
        }
    }
    if t.total() != PLAN_TIME_ROW_COUNT {
        errs.push(format!(
            "tier sum={}, expected {PLAN_TIME_ROW_COUNT}",
            t.total()
        ));
    }
    if exp.totals.ka_shared_fixture_marks != PLAN_TIME_PRINTED_SAME_AS {
        errs.push(format!(
            "ka_shared_fixture_marks={}, expected {PLAN_TIME_PRINTED_SAME_AS}",
            exp.totals.ka_shared_fixture_marks
        ));
    }
    if exp.totals.cx_shared_fixture_marks != PLAN_TIME_SAME_AS_COUNT {
        errs.push(format!(
            "cx_shared_fixture_marks={}, expected {PLAN_TIME_SAME_AS_COUNT}",
            exp.totals.cx_shared_fixture_marks
        ));
    }
    if exp.totals.cx_words_only != PLAN_TIME_WORD_ONLY_COUNT {
        errs.push(format!(
            "cx_words_only={}, expected {PLAN_TIME_WORD_ONLY_COUNT}",
            exp.totals.cx_words_only
        ));
    }

    if errs.is_empty() {
        Ok(())
    } else {
        Err(CoverageError::new("column_sums", errs.join("; ")))
    }
}

/// Check that every chapter's KA and CX numbers form one contiguous block and blocks do not
/// overlap, partitioning `1..=835` and `1..=384`.
pub fn check_ranges_contiguous(exp: &CoveragePlanTime) -> Result<(), CoverageError> {
    let mut errs = Vec::new();
    let mut seen_names = BTreeSet::new();
    let mut ka_blocks: Vec<(u64, u64, &str)> = Vec::with_capacity(exp.chapters.len());
    let mut cx_blocks: Vec<(u64, u64, &str)> = Vec::new();

    for ch in &exp.chapters {
        if !seen_names.insert(ch.name.as_str()) {
            errs.push(format!("duplicate chapter `{}`", ch.name));
        }
        if ch.ka_rows == 0 || ch.ka_start == 0 || ch.ka_end < ch.ka_start {
            errs.push(format!(
                "chapter `{}` has invalid KA range {}..={} with ka_rows={}",
                ch.name, ch.ka_start, ch.ka_end, ch.ka_rows
            ));
        } else {
            let span = (ch.ka_end - ch.ka_start + 1) as usize;
            if span != ch.ka_rows {
                errs.push(format!(
                    "chapter `{}` KA range {}..={} spans {span}, expected ka_rows={}",
                    ch.name, ch.ka_start, ch.ka_end, ch.ka_rows
                ));
            }
            ka_blocks.push((ch.ka_start, ch.ka_end, ch.name.as_str()));
        }

        if ch.cx_entries == 0 {
            if ch.cx_start != 0 || ch.cx_end != 0 {
                errs.push(format!(
                    "chapter `{}` has cx_entries=0 but non-zero CX range {}..={}",
                    ch.name, ch.cx_start, ch.cx_end
                ));
            }
        } else if ch.cx_start == 0 || ch.cx_end < ch.cx_start {
            errs.push(format!(
                "chapter `{}` has invalid CX range {}..={} with cx_entries={}",
                ch.name, ch.cx_start, ch.cx_end, ch.cx_entries
            ));
        } else {
            let span = (ch.cx_end - ch.cx_start + 1) as usize;
            if span != ch.cx_entries {
                errs.push(format!(
                    "chapter `{}` CX range {}..={} spans {span}, expected cx_entries={}",
                    ch.name, ch.cx_start, ch.cx_end, ch.cx_entries
                ));
            }
            cx_blocks.push((ch.cx_start, ch.cx_end, ch.name.as_str()));
        }
    }

    ka_blocks.sort_by_key(|&(start, end, _)| (start, end));
    let mut expected_next = 1u64;
    for &(start, end, name) in &ka_blocks {
        if start != expected_next {
            errs.push(format!(
                "KA range gap/overlap at chapter `{name}`: starts at {start}, expected {expected_next}"
            ));
        }
        expected_next = end + 1;
    }
    if expected_next != PLAN_TIME_ROW_COUNT as u64 + 1 {
        errs.push(format!(
            "KA ranges end at {}, expected {PLAN_TIME_ROW_COUNT}",
            expected_next.saturating_sub(1)
        ));
    }

    cx_blocks.sort_by_key(|&(start, end, _)| (start, end));
    let mut expected_cx = 1u64;
    for &(start, end, name) in &cx_blocks {
        if start != expected_cx {
            errs.push(format!(
                "CX range gap/overlap at chapter `{name}`: starts at {start}, expected {expected_cx}"
            ));
        }
        expected_cx = end + 1;
    }
    if expected_cx != PLAN_TIME_CX_COUNT as u64 + 1 {
        errs.push(format!(
            "CX ranges end at {}, expected {PLAN_TIME_CX_COUNT}",
            expected_cx.saturating_sub(1)
        ));
    }

    if errs.is_empty() {
        Ok(())
    } else {
        Err(CoverageError::new("ranges_contiguous", errs.join("; ")))
    }
}

/// Check that every chapter in [`DESIGN_CHAPTERS`] either has rows in `exp.chapters` or is
/// listed in `exp.chapters_without_rows` with a non-empty reason (and never both).
pub fn check_chapters_without_rows(exp: &CoveragePlanTime) -> Result<(), CoverageError> {
    let mut errs = Vec::new();
    let with_rows: BTreeSet<&str> = exp.chapters.iter().map(|c| c.name.as_str()).collect();
    let mut without_rows: BTreeMap<&str, &ChapterWithoutRows> = BTreeMap::new();
    for entry in &exp.chapters_without_rows {
        if without_rows.insert(entry.name.as_str(), entry).is_some() {
            errs.push(format!(
                "duplicate chapters_without_rows entry `{}`",
                entry.name
            ));
        }
        if entry.reason.trim().is_empty() {
            errs.push(format!(
                "chapter without rows `{}` has an empty reason",
                entry.name
            ));
        }
        if with_rows.contains(entry.name.as_str()) {
            errs.push(format!(
                "chapter `{}` appears in both [[chapter]] and [[chapters_without_rows]]",
                entry.name
            ));
        }
    }

    for &(name, section) in DESIGN_CHAPTERS {
        let in_with = with_rows.contains(name);
        let in_without = without_rows.contains_key(name);
        if !in_with && !in_without {
            errs.push(format!(
                "design chapter `{name}` ({section}) has neither rows nor a chapters_without_rows entry"
            ));
        }
    }

    let known_design: BTreeSet<&str> = DESIGN_CHAPTERS.iter().map(|&(n, _)| n).collect();
    for ch in &exp.chapters {
        if !known_design.contains(ch.name.as_str()) {
            errs.push(format!(
                "unknown chapter `{}` in [[chapter]] (not in DESIGN_CHAPTERS)",
                ch.name
            ));
        }
    }
    for ch in &exp.chapters_without_rows {
        if !known_design.contains(ch.name.as_str()) {
            errs.push(format!(
                "unknown chapter `{}` in [[chapters_without_rows]] (not in DESIGN_CHAPTERS)",
                ch.name
            ));
        }
    }

    for &expected_no_rows in EXPECTED_CHAPTERS_WITHOUT_ROWS {
        if !without_rows.contains_key(expected_no_rows) && !with_rows.contains(expected_no_rows) {
            errs.push(format!(
                "expected chapter without rows `{expected_no_rows}` is missing"
            ));
        }
    }

    if errs.is_empty() {
        Ok(())
    } else {
        Err(CoverageError::new("chapters_without_rows", errs.join("; ")))
    }
}

/// Meta-test 1 (`per_chapter_counts`): recount `ka_rows`, `no_stated_control`,
/// `tolerance_to_set`, and `cx_entries` per chapter from the seeded registries and compare
/// against `exp`; report every differing chapter (including any dropped chapter) with exact
/// row lists.
pub fn check_per_chapter_counts(
    exp: &CoveragePlanTime,
    plan_time_rows: &[Row],
) -> Result<Vec<ChapterObserved>, CoverageError> {
    let mut diffs = Vec::new();
    let mut observed = Vec::with_capacity(exp.chapters.len());

    // First verify no design chapter with rows in `plan_time_rows` was dropped from `exp`.
    let covered_ka: Vec<(u64, u64)> = exp
        .chapters
        .iter()
        .map(|c| (c.ka_start, c.ka_end))
        .collect();
    let mut uncovered_by_chapter: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for row in plan_time_rows {
        let Some(num) = ka_number(&row.id) else {
            diffs.push(format!(
                "non-numbered row `{}` in plan-time seed",
                row_key(row)
            ));
            continue;
        };
        let is_covered = covered_ka.iter().any(|&(lo, hi)| num >= lo && num <= hi);
        if !is_covered {
            let chapter_name = plan_time_chapter_name_for_number(num).unwrap_or("Unknown");
            uncovered_by_chapter
                .entry(chapter_name.to_owned())
                .or_default()
                .push(row.id.clone());
        }
    }
    for (missing_ch, missing_rows) in uncovered_by_chapter {
        diffs.push(format!(
            "dropped chapter `{missing_ch}` missing from expectation file ({} uncovered rows: {})",
            missing_rows.len(),
            summarize_ids(&missing_rows, 10)
        ));
    }

    // Index canonical CX chapter table by (start, end) so CX counts are verified too.
    let cx_by_range: BTreeMap<(u64, u64), usize> = PLAN_TIME_CX_CHAPTERS
        .iter()
        .map(|c| ((c.start, c.end), c.expected))
        .collect();

    for ch in &exp.chapters {
        let mut ch_rows: Vec<&Row> = plan_time_rows
            .iter()
            .filter(|r| ka_number(&r.id).is_some_and(|n| n >= ch.ka_start && n <= ch.ka_end))
            .collect();
        ch_rows.sort_by_key(|r| ka_number(&r.id).unwrap_or(0));

        let obs_rows = ch_rows.len();
        let no_ctrl_ids: Vec<String> = ch_rows
            .iter()
            .filter(|r| is_no_stated_control(&r.control))
            .map(|r| r.id.clone())
            .collect();
        let to_set_ids: Vec<String> = ch_rows
            .iter()
            .filter(|r| matches!(r.tolerance, Tolerance::ToSet))
            .map(|r| r.id.clone())
            .collect();
        let obs_nc = no_ctrl_ids.len();
        let obs_ts = to_set_ids.len();
        let obs_cx = if ch.cx_entries == 0 && ch.cx_start == 0 && ch.cx_end == 0 {
            0
        } else {
            cx_by_range
                .get(&(ch.cx_start, ch.cx_end))
                .copied()
                .unwrap_or(0)
        };

        let mut ch_diffs = Vec::new();
        if obs_rows != ch.ka_rows {
            let ids: Vec<String> = ch_rows.iter().map(|r| r.id.clone()).collect();
            ch_diffs.push(format!(
                "ka_rows observed={obs_rows} expected={} (rows={})",
                ch.ka_rows,
                summarize_ids(&ids, 8)
            ));
        }
        if obs_nc != ch.no_stated_control {
            ch_diffs.push(format!(
                "no_stated_control observed={obs_nc} expected={} (no_ctrl_rows={})",
                ch.no_stated_control,
                summarize_ids(&no_ctrl_ids, 8)
            ));
        }
        if obs_ts != ch.tolerance_to_set {
            ch_diffs.push(format!(
                "tolerance_to_set observed={obs_ts} expected={} (to_set_rows={})",
                ch.tolerance_to_set,
                summarize_ids(&to_set_ids, 8)
            ));
        }
        if obs_cx != ch.cx_entries {
            ch_diffs.push(format!(
                "cx_entries observed={obs_cx} expected={} (range={}..={})",
                ch.cx_entries, ch.cx_start, ch.cx_end
            ));
        }
        if !ch_diffs.is_empty() {
            diffs.push(format!("chapter `{}`: {}", ch.name, ch_diffs.join(", ")));
        }

        observed.push(ChapterObserved {
            name: ch.name.clone(),
            section: ch.section.clone(),
            ka_rows: obs_rows,
            no_stated_control: obs_nc,
            tolerance_to_set: obs_ts,
            cx_entries: obs_cx,
        });
    }

    if diffs.is_empty() {
        Ok(observed)
    } else {
        Err(CoverageError::new("per_chapter_counts", diffs.join("\n")))
    }
}

/// Meta-test 2 (`totals`): verify 835, 325, 133, 384, tier counts (135, 591, 16, 36, 19, 38),
/// and 14, 13, 17 against both the expectation file and the validated plan-time seed report.
pub fn check_totals(
    exp: &CoveragePlanTime,
    plan_time_report: &RegistryReport,
) -> Result<(), CoverageError> {
    let mut errs = Vec::new();
    if let Err(e) = check_column_sums(exp) {
        errs.push(e.message);
    }
    if plan_time_report.row_count != exp.totals.ka_rows {
        errs.push(format!(
            "seed row_count={} != expected {}",
            plan_time_report.row_count, exp.totals.ka_rows
        ));
    }
    if plan_time_report.no_stated_control_count != exp.totals.no_stated_control {
        errs.push(format!(
            "seed no_stated_control={} != expected {}",
            plan_time_report.no_stated_control_count, exp.totals.no_stated_control
        ));
    }
    if plan_time_report.to_set_count != exp.totals.tolerance_to_set {
        errs.push(format!(
            "seed tolerance_to_set={} != expected {}",
            plan_time_report.to_set_count, exp.totals.tolerance_to_set
        ));
    }
    if plan_time_report.tier_counts != exp.totals.tiers {
        errs.push(format!(
            "seed tier_counts={:?} != expected {:?}",
            plan_time_report.tier_counts, exp.totals.tiers
        ));
    }
    if plan_time_report.same_as.printed_count != exp.totals.ka_shared_fixture_marks {
        errs.push(format!(
            "seed ka_shared_fixture_marks={} != expected {}",
            plan_time_report.same_as.printed_count, exp.totals.ka_shared_fixture_marks
        ));
    }
    if PLAN_TIME_CX_COUNT != exp.totals.cx_entries {
        errs.push(format!(
            "PLAN_TIME_CX_COUNT={PLAN_TIME_CX_COUNT} != expected {}",
            exp.totals.cx_entries
        ));
    }
    if PLAN_TIME_SAME_AS_COUNT != exp.totals.cx_shared_fixture_marks {
        errs.push(format!(
            "PLAN_TIME_SAME_AS_COUNT={PLAN_TIME_SAME_AS_COUNT} != expected {}",
            exp.totals.cx_shared_fixture_marks
        ));
    }
    if PLAN_TIME_WORD_ONLY_COUNT != exp.totals.cx_words_only {
        errs.push(format!(
            "PLAN_TIME_WORD_ONLY_COUNT={PLAN_TIME_WORD_ONLY_COUNT} != expected {}",
            exp.totals.cx_words_only
        ));
    }
    if errs.is_empty() {
        Ok(())
    } else {
        Err(CoverageError::new("totals", errs.join("; ")))
    }
}

/// Verify that the 14 printed shared-fixture marks match both `PRINTED_SAME_AS_PAIRS` and
/// `coverage_plan_time.toml`.
pub fn check_shared_fixture_marks(
    exp: &CoveragePlanTime,
    plan_time_report: &RegistryReport,
) -> Result<(), CoverageError> {
    let expected_ids: Vec<String> = PRINTED_SAME_AS_PAIRS
        .iter()
        .map(|&(row_id, _)| row_id.to_owned())
        .collect();
    let observed_ids: Vec<String> = plan_time_report
        .same_as
        .entries
        .iter()
        .filter(|e| e.printed)
        .map(|e| e.row_id.clone())
        .collect();

    if exp.totals.ka_shared_fixture_marks != 14 {
        return Err(CoverageError::new(
            "shared_fixture_marks_are_14",
            format!(
                "expected ka_shared_fixture_marks=14, found {}",
                exp.totals.ka_shared_fixture_marks
            ),
        ));
    }
    if exp.totals.shared_fixture_rows != expected_ids {
        return Err(CoverageError::new(
            "shared_fixture_marks_are_14",
            format!(
                "coverage_plan_time shared_fixture_rows {:?} != canonical {:?}",
                exp.totals.shared_fixture_rows, expected_ids
            ),
        ));
    }
    if observed_ids != expected_ids {
        return Err(CoverageError::new(
            "shared_fixture_marks_are_14",
            format!("observed printed same_as rows {observed_ids:?} != expected {expected_ids:?}"),
        ));
    }
    Ok(())
}

/// Summary of verified dated changes between `plan_time_rows` and `live_rows`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeAudit {
    pub control_closures: Vec<String>,
    pub tolerance_closures: Vec<String>,
    pub added_ka_rows: Vec<String>,
    pub adopted_cx_entries: Vec<String>,
}

/// Meta-test 4 (`changes_are_dated`): verify that EVERY change between the plan-time seed and
/// the live known-answer registry (an obligation met or a row appended/adopted) is named by a
/// dated `[[change]]` line in `exp`, and conversely that no dated closure claims a row that is
/// still open.
pub fn check_changes_are_dated(
    exp: &CoveragePlanTime,
    plan_time_rows: &[Row],
    live_rows: &[Row],
) -> Result<ChangeAudit, CoverageError> {
    let mut violations = Vec::new();
    let mut dated_ctrl_closed = BTreeSet::new();
    let mut dated_tol_closed = BTreeSet::new();
    let mut dated_added_ka = BTreeSet::new();
    let mut dated_adopted_cx = BTreeSet::new();

    for change in &exp.changes {
        if !is_valid_iso_date(&change.date) {
            violations.push(format!("invalid change date `{}`", change.date));
        }
        if change.rows.is_empty() {
            violations.push(format!(
                "dated change on {} ({}) names zero rows",
                change.date, change.bead
            ));
        }
        match (change.kind, change.column) {
            (ChangeKind::ObligationClosed, ChangeColumn::Control) => {
                for r in &change.rows {
                    if !dated_ctrl_closed.insert(r.clone()) {
                        violations.push(format!("duplicate control closure for row `{r}`"));
                    }
                }
            }
            (ChangeKind::ObligationClosed, ChangeColumn::Tolerance) => {
                for r in &change.rows {
                    if !dated_tol_closed.insert(r.clone()) {
                        violations.push(format!("duplicate tolerance closure for row `{r}`"));
                    }
                }
            }
            (ChangeKind::AdoptedAddition | ChangeKind::RowAppended, ChangeColumn::KaRows) => {
                for r in &change.rows {
                    if !dated_added_ka.insert(r.clone()) {
                        violations.push(format!("duplicate KA addition entry for row `{r}`"));
                    }
                }
            }
            (ChangeKind::AdoptedAddition | ChangeKind::RowAppended, ChangeColumn::CxEntries) => {
                for r in &change.rows {
                    if !dated_adopted_cx.insert(r.clone()) {
                        violations.push(format!("duplicate CX addition entry for `{r}`"));
                    }
                }
            }
            _ => {}
        }
    }

    let pt_map: BTreeMap<&str, &Row> = plan_time_rows.iter().map(|r| (row_key(r), r)).collect();
    let live_map: BTreeMap<&str, &Row> = live_rows.iter().map(|r| (row_key(r), r)).collect();

    // Forward check: every live count change or new row must carry a dated line naming the row.
    for (key, live) in &live_map {
        if let Some(pt) = pt_map.get(key) {
            let pt_no_ctrl = is_no_stated_control(&pt.control);
            let live_no_ctrl = is_no_stated_control(&live.control);
            if pt_no_ctrl && !live_no_ctrl && !dated_ctrl_closed.contains(*key) {
                violations.push(format!(
                    "undated control count change: row `{key}` changed from `none stated` to stated control `{}` without a dated [[change]] line",
                    live.control.text
                ));
            } else if !pt_no_ctrl && live_no_ctrl {
                violations.push(format!(
                    "control regression: row `{key}` had a stated control at plan time and became `none stated`"
                ));
            }

            let pt_to_set = matches!(pt.tolerance, Tolerance::ToSet);
            let live_to_set = matches!(live.tolerance, Tolerance::ToSet);
            if pt_to_set && !live_to_set && !dated_tol_closed.contains(*key) {
                violations.push(format!(
                    "undated tolerance count change: row `{key}` changed from `to-set` to `{}` without a dated [[change]] line",
                    live.tolerance
                ));
            } else if !pt_to_set && live_to_set {
                violations.push(format!(
                    "tolerance regression: row `{key}` had concrete tolerance at plan time and became `to-set`"
                ));
            }
        } else if !dated_added_ka.contains(*key) {
            violations.push(format!(
                "undated row addition: row `{key}` is present in known_answers.toml without a dated [[change]] line"
            ));
        }
    }

    // Reverse check: every dated closure/addition must correspond to an actual live row change.
    for row_id in &dated_ctrl_closed {
        match (pt_map.get(row_id.as_str()), live_map.get(row_id.as_str())) {
            (Some(pt), Some(live)) => {
                if !is_no_stated_control(&pt.control) {
                    violations.push(format!(
                        "dated control closure `{row_id}` was not `none stated` at plan time"
                    ));
                }
                if is_no_stated_control(&live.control) {
                    violations.push(format!(
                        "dated control closure `{row_id}` is still `none stated` in live known_answers.toml"
                    ));
                }
            }
            (None, _) => violations.push(format!(
                "dated control closure `{row_id}` does not exist in plan-time seed"
            )),
            (_, None) => violations.push(format!(
                "dated control closure `{row_id}` is not yet present in live known_answers.toml"
            )),
        }
    }

    for row_id in &dated_tol_closed {
        match (pt_map.get(row_id.as_str()), live_map.get(row_id.as_str())) {
            (Some(pt), Some(live)) => {
                if !matches!(pt.tolerance, Tolerance::ToSet) {
                    violations.push(format!(
                        "dated tolerance closure `{row_id}` was not `to-set` at plan time"
                    ));
                }
                if matches!(live.tolerance, Tolerance::ToSet) {
                    violations.push(format!(
                        "dated tolerance closure `{row_id}` is still `to-set` in live known_answers.toml"
                    ));
                }
            }
            (None, _) => violations.push(format!(
                "dated tolerance closure `{row_id}` does not exist in plan-time seed"
            )),
            (_, None) => violations.push(format!(
                "dated tolerance closure `{row_id}` is not yet present in live known_answers.toml"
            )),
        }
    }

    for row_id in &dated_added_ka {
        if !live_map.contains_key(row_id.as_str()) {
            violations.push(format!(
                "dated KA addition `{row_id}` is absent from live known_answers.toml"
            ));
        }
    }

    if !violations.is_empty() {
        return Err(CoverageError::new(
            "changes_are_dated",
            violations.join("\n"),
        ));
    }

    Ok(ChangeAudit {
        control_closures: dated_ctrl_closed.into_iter().collect(),
        tolerance_closures: dated_tol_closed.into_iter().collect(),
        added_ka_rows: dated_added_ka.into_iter().collect(),
        adopted_cx_entries: dated_adopted_cx.into_iter().collect(),
    })
}

/// Check that the fourteen verification-chapter adopted rows (`KA-836..=KA-849`) and sixteen
/// adopted catalogue entries (`CX-385..=CX-400`) are recorded as the first dated addition, and
/// that every adopted KA row carries a concrete stated control, a concrete tolerance, and a
/// serving derivation file (adding zero obligations to those columns).
pub fn check_adopted_rows_add_no_obligation(
    exp: &CoveragePlanTime,
    live_rows: &[Row],
    live_report: &RegistryReport,
) -> Result<(), CoverageError> {
    let mut errs = Vec::new();
    let live_map: BTreeMap<&str, &Row> = live_rows.iter().map(|r| (row_key(r), r)).collect();

    let dated_adopted_ka: BTreeSet<&str> = exp
        .changes
        .iter()
        .filter(|c| c.kind == ChangeKind::AdoptedAddition && c.column == ChangeColumn::KaRows)
        .flat_map(|c| c.rows.iter().map(String::as_str))
        .collect();
    let dated_adopted_cx: BTreeSet<&str> = exp
        .changes
        .iter()
        .filter(|c| c.kind == ChangeKind::AdoptedAddition && c.column == ChangeColumn::CxEntries)
        .flat_map(|c| c.rows.iter().map(String::as_str))
        .collect();

    for num in ADOPTED_KA_START..=ADOPTED_KA_END {
        let id = format!("KA-{num:03}");
        if !dated_adopted_ka.contains(id.as_str()) {
            errs.push(format!(
                "adopted row `{id}` missing from dated adopted-addition in coverage_plan_time.toml"
            ));
        }
        let Some(row) = live_map.get(id.as_str()) else {
            errs.push(format!(
                "adopted row `{id}` missing from known_answers.toml"
            ));
            continue;
        };
        if is_no_stated_control(&row.control) {
            errs.push(format!("adopted row `{id}` has no stated negative control"));
        }
        if is_boundary_only(&row.control) {
            errs.push(format!(
                "adopted row `{id}` has only a boundary-only control"
            ));
        }
        if matches!(row.tolerance, Tolerance::ToSet) {
            errs.push(format!("adopted row `{id}` has tolerance `to-set`"));
        }
        if let Some(rr) = live_report.row(&id)
            && rr.has_state(&Eligibility::ObligationDerivation)
        {
            errs.push(format!("adopted row `{id}` is missing its derivation file"));
        }
    }

    for num in ADOPTED_CX_START..=ADOPTED_CX_END {
        let id = format!("CX-{num:03}");
        if !dated_adopted_cx.contains(id.as_str()) {
            errs.push(format!(
                "adopted catalogue entry `{id}` missing from dated adopted-addition in coverage_plan_time.toml"
            ));
        }
    }

    if errs.is_empty() {
        Ok(())
    } else {
        Err(CoverageError::new(
            "adopted_rows_add_no_obligation",
            errs.join("; "),
        ))
    }
}

/// Refuse any row carrying an active obligation (including `Tolerance::ToSet`) when offered
/// toward a gate, returning `Err("not-eligible: ...")`.
pub fn check_row_eligible_for_gate(row: &Row, row_report: &RowReport) -> Result<(), String> {
    if row_report.is_eligible() && !matches!(row.tolerance, Tolerance::ToSet) {
        return Ok(());
    }
    let key = row_key(row);
    let states: Vec<String> = row_report.states.iter().map(Eligibility::label).collect();
    Err(format!(
        "not-eligible: row `{key}` carries open obligation(s): {}",
        if states.is_empty() {
            row_report.eligibility.label()
        } else {
            states.join(", ")
        }
    ))
}

// ============================================================================
// Burn-down report (`target/gauntlet/obligations.json`)
// ============================================================================

/// Counts for the four obligation columns tracked by `GATE-GAUNT-02` (`N38b-49`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ObligationColumns {
    pub tolerance: usize,
    pub control: usize,
    pub derivation: usize,
    pub unreconciled: usize,
}

impl ObligationColumns {
    #[must_use]
    pub const fn total(&self) -> usize {
        self.tolerance + self.control + self.derivation + self.unreconciled
    }

    #[must_use]
    pub const fn is_zero(&self) -> bool {
        self.tolerance == 0 && self.control == 0 && self.derivation == 0 && self.unreconciled == 0
    }

    pub fn add_assign(&mut self, other: Self) {
        self.tolerance += other.tolerance;
        self.control += other.control;
        self.derivation += other.derivation;
        self.unreconciled += other.unreconciled;
    }
}

impl Canonical for ObligationColumns {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.int53("control", self.control as i64)?;
            o.int53("derivation", self.derivation as i64)?;
            o.int53("tolerance", self.tolerance as i64)?;
            o.int53("total", self.total() as i64)?;
            o.int53("unreconciled", self.unreconciled as i64)?;
            Ok(())
        })
    }
}

/// Per-chapter row of the obligations burn-down report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChapterObligations {
    pub chapter: String,
    pub section: String,
    pub owner_bead: String,
    pub rows_total: usize,
    pub rows_live: usize,
    pub columns: ObligationColumns,
    pub due_by_m3: ObligationColumns,
}

impl Canonical for ChapterObligations {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("chapter", &self.chapter)?;
            o.member_term("columns", &self.columns)?;
            o.member_term("due_by_m3", &self.due_by_m3)?;
            o.str("owner_bead", &self.owner_bead)?;
            o.int53("rows_live", self.rows_live as i64)?;
            o.int53("rows_total", self.rows_total as i64)?;
            o.str("section", &self.section)?;
            Ok(())
        })
    }
}

/// Per-due-milestone aggregation of the obligations burn-down report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MilestoneObligations {
    pub due: String,
    pub rows_total: usize,
    pub columns: ObligationColumns,
}

impl Canonical for MilestoneObligations {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.member_term("columns", &self.columns)?;
            o.str("due", &self.due)?;
            o.int53("rows_total", self.rows_total as i64)?;
            Ok(())
        })
    }
}

/// One row-level entry in `target/gauntlet/obligations.json`, naming the bead that owns its
/// obligation(s).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObligationEntry {
    pub row: String,
    pub chapter: String,
    pub due: String,
    pub owner_bead: String,
    pub columns: Vec<String>,
    pub column_beads: BTreeMap<String, String>,
    pub live: bool,
}

impl Canonical for ObligationEntry {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("chapter", &self.chapter)?;
            o.object("column_beads", |cb| {
                for (k, v) in &self.column_beads {
                    cb.str(k, v)?;
                }
                Ok(())
            })?;
            o.array("columns", |a| {
                for col in &self.columns {
                    a.push_str(col);
                }
                Ok(())
            })?;
            o.str("due", &self.due)?;
            o.bool("live", self.live)?;
            o.str("owner_bead", &self.owner_bead)?;
            o.str("row", &self.row)?;
            Ok(())
        })
    }
}

/// Complete obligations burn-down report (`target/gauntlet/obligations.json`, D0 canonical JSON).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObligationsReport {
    pub schema: String,
    pub milestone: String,
    pub total_rows: usize,
    pub live_rows: usize,
    pub appended_rows: usize,
    pub plan_time_control: usize,
    pub plan_time_tolerance: usize,
    pub dated_control_closures: usize,
    pub dated_tolerance_closures: usize,
    /// Open obligations carried by appended rows (live rows absent from the plan-time seed). A
    /// count may rise only through appended rows (`N38b-49`), so the plan-time identity adds
    /// them. Not serialized: each appended row's open obligation is already an entry.
    pub appended_open: ObligationColumns,
    pub totals: ObligationColumns,
    pub due_by_milestone: ObligationColumns,
    pub due_by_m3: ObligationColumns,
    pub by_chapter: Vec<ChapterObligations>,
    pub by_due: Vec<MilestoneObligations>,
    pub entries: Vec<ObligationEntry>,
}

impl ObligationsReport {
    /// Verify internal consistency and exact reconciliation with `coverage_plan_time.toml`
    /// (`totals.control == 325 - dated_control_closures + appended_open.control`, and the same
    /// for `tolerance` from 133): plan-time obligations close only through dated lines, and
    /// appended rows add exactly their own open obligations.
    pub fn check_coverage_reconciliation(&self) -> Result<(), CoverageError> {
        let mut errs = Vec::new();

        let expected_control = self
            .plan_time_control
            .saturating_sub(self.dated_control_closures)
            + self.appended_open.control;
        if self.totals.control != expected_control {
            errs.push(format!(
                "control total {} != plan_time ({}) - dated_closures ({}) + appended_open ({}) = {expected_control}",
                self.totals.control,
                self.plan_time_control,
                self.dated_control_closures,
                self.appended_open.control
            ));
        }

        let expected_tolerance = self
            .plan_time_tolerance
            .saturating_sub(self.dated_tolerance_closures)
            + self.appended_open.tolerance;
        if self.totals.tolerance != expected_tolerance {
            errs.push(format!(
                "tolerance total {} != plan_time ({}) - dated_closures ({}) + appended_open ({}) = {expected_tolerance}",
                self.totals.tolerance,
                self.plan_time_tolerance,
                self.dated_tolerance_closures,
                self.appended_open.tolerance
            ));
        }

        let mut ch_sum = ObligationColumns::default();
        for ch in &self.by_chapter {
            ch_sum.add_assign(ch.columns);
        }
        if ch_sum != self.totals {
            errs.push(format!(
                "by_chapter column sum {ch_sum:?} != totals {:?}",
                self.totals
            ));
        }

        let mut due_sum = ObligationColumns::default();
        for d in &self.by_due {
            due_sum.add_assign(d.columns);
        }
        if due_sum != self.totals {
            errs.push(format!(
                "by_due column sum {due_sum:?} != totals {:?}",
                self.totals
            ));
        }

        let mut entry_cols = ObligationColumns::default();
        for e in &self.entries {
            if e.owner_bead.trim().is_empty() {
                errs.push(format!("obligation entry `{}` has empty owner_bead", e.row));
            }
            if e.columns.is_empty() {
                errs.push(format!("obligation entry `{}` has empty columns", e.row));
            }
            for col in &e.columns {
                match col.as_str() {
                    "tolerance" => entry_cols.tolerance += 1,
                    "control" => entry_cols.control += 1,
                    "derivation" => entry_cols.derivation += 1,
                    "unreconciled" => entry_cols.unreconciled += 1,
                    other => errs.push(format!(
                        "obligation entry `{}` has unknown column `{other}`",
                        e.row
                    )),
                }
            }
        }
        if entry_cols != self.totals {
            errs.push(format!(
                "entries column counts {entry_cols:?} != totals {:?}",
                self.totals
            ));
        }

        if errs.is_empty() {
            Ok(())
        } else {
            Err(CoverageError::new(
                "burn_down_reconciliation",
                errs.join("; "),
            ))
        }
    }

    /// Encode this report to canonical D0 JSON bytes with a trailing newline.
    pub fn to_canonical_json(&self) -> Result<String, CoverageError> {
        let bytes = to_canonical(self)
            .map_err(|e| CoverageError::new("encode_obligations_json", e.to_string()))?;
        let mut s = bytes.as_str().to_owned();
        s.push('\n');
        Ok(s)
    }

    /// Extract a monotonicity snapshot for comparing consecutive milestone exits.
    #[must_use]
    pub fn to_snapshot(
        &self,
        appended_rows_since_prev: usize,
        digest: Option<String>,
    ) -> ExitBurnDownSnapshot {
        ExitBurnDownSnapshot {
            milestone: self.milestone.clone(),
            columns: self.totals,
            appended_rows_since_prev,
            digest,
        }
    }
}

impl Canonical for ObligationsReport {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.int53("appended_rows", self.appended_rows as i64)?;
            o.array("by_chapter", |a| {
                for ch in &self.by_chapter {
                    a.push_term(ch)?;
                }
                Ok(())
            })?;
            o.array("by_due", |a| {
                for d in &self.by_due {
                    a.push_term(d)?;
                }
                Ok(())
            })?;
            o.int53("dated_control_closures", self.dated_control_closures as i64)?;
            o.int53(
                "dated_tolerance_closures",
                self.dated_tolerance_closures as i64,
            )?;
            o.member_term("due_by_m3", &self.due_by_m3)?;
            o.member_term("due_by_milestone", &self.due_by_milestone)?;
            o.array("entries", |a| {
                for e in &self.entries {
                    a.push_term(e)?;
                }
                Ok(())
            })?;
            o.int53("live_rows", self.live_rows as i64)?;
            o.str("milestone", &self.milestone)?;
            o.int53("plan_time_control", self.plan_time_control as i64)?;
            o.int53("plan_time_tolerance", self.plan_time_tolerance as i64)?;
            o.str("schema", &self.schema)?;
            o.int53("total_rows", self.total_rows as i64)?;
            o.member_term("totals", &self.totals)?;
            Ok(())
        })
    }
}

/// Result of writing `obligations.json` atomically to disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WrittenObligationsReport {
    pub report: ObligationsReport,
    pub path: PathBuf,
    pub blake3_hex: String,
}

/// Compute the full obligations burn-down report strictly from the registries under `root`
/// (`coverage_plan_time.toml`, `plan_time_835.toml`, `known_answers.toml`, and derivation/pilot
/// files on disk).
pub fn compute_obligations_report(
    root: &Path,
    milestone: &str,
) -> Result<ObligationsReport, CoverageError> {
    let run_ms = Milestone::parse(milestone).ok_or_else(|| {
        CoverageError::new(
            "compute_obligations_report",
            format!("invalid milestone `{milestone}`"),
        )
    })?;
    let exp = CoveragePlanTime::load(root)?;
    let pt_ka = load_plan_time_seed(root)?;
    let (live_ka, _) = KnownAnswers::load(root)
        .map_err(|e| CoverageError::new("compute_obligations_report", e.to_string()))?;

    let audit = check_changes_are_dated(&exp, pt_ka.all(), live_ka.all())?;
    compute_obligations_report_from_parts(
        root,
        run_ms,
        &exp,
        pt_ka.all(),
        live_ka.all(),
        audit.control_closures.len(),
        audit.tolerance_closures.len(),
    )
}

/// Pure in-memory computation of [`ObligationsReport`] from preloaded tables (used by both
/// live runs and synthetic unit tests such as `zero_by_m3_enforced`).
pub fn compute_obligations_report_from_parts(
    root: &Path,
    run_ms: Milestone,
    exp: &CoveragePlanTime,
    plan_time_rows: &[Row],
    live_rows: &[Row],
    dated_control_closures: usize,
    dated_tolerance_closures: usize,
) -> Result<ObligationsReport, CoverageError> {
    compute_obligations_report_impl(
        root,
        run_ms,
        exp,
        plan_time_rows,
        live_rows,
        dated_control_closures,
        dated_tolerance_closures,
        None,
    )
}

/// Compute the canonical [`ObligationsReport`] (`target/gauntlet/obligations.json` schema) while
/// enforcing the `N38b-28` registered-control closure rule on the `"control"` column: a plan-time
/// `none stated` row closes in `"control"` only when `controls` contains a valid NC record with
/// `seed = "KA-nnn"` passing the control loader's rule and naming the row's gate.
#[allow(clippy::too_many_arguments)]
pub fn compute_obligations_report_with_controls(
    root: &Path,
    run_ms: Milestone,
    exp: &CoveragePlanTime,
    plan_time_rows: &[Row],
    live_rows: &[Row],
    dated_tolerance_closures: usize,
    controls: &Controls,
    gates: &GateRegistry,
) -> Result<ObligationsReport, CoverageError> {
    let live_by_key: BTreeMap<&str, &Row> = live_rows.iter().map(|r| (row_key(r), r)).collect();
    let mut closed_controls = 0usize;
    for pt in plan_time_rows {
        if is_no_stated_control(&pt.control) {
            let eff = live_by_key.get(row_key(pt)).copied().unwrap_or(pt);
            if row_has_valid_registered_control(eff, controls, gates, root) {
                closed_controls += 1;
            }
        }
    }
    compute_obligations_report_impl(
        root,
        run_ms,
        exp,
        plan_time_rows,
        live_rows,
        closed_controls,
        dated_tolerance_closures,
        Some((controls, gates)),
    )
}

#[allow(clippy::too_many_arguments)]
fn compute_obligations_report_impl(
    root: &Path,
    run_ms: Milestone,
    exp: &CoveragePlanTime,
    plan_time_rows: &[Row],
    live_rows: &[Row],
    dated_control_closures: usize,
    dated_tolerance_closures: usize,
    control_verification: Option<(&Controls, &GateRegistry)>,
) -> Result<ObligationsReport, CoverageError> {
    let live_by_key: BTreeMap<&str, &Row> = live_rows.iter().map(|r| (row_key(r), r)).collect();
    let pt_keys: BTreeSet<&str> = plan_time_rows.iter().map(row_key).collect();

    // Build effective suite: all plan-time rows overlaid with live rows where entered, plus any
    // adopted or appended live rows not in the plan-time seed.
    let mut effective: Vec<(&Row, bool, bool)> =
        Vec::with_capacity(plan_time_rows.len() + live_rows.len());
    for pt in plan_time_rows {
        let key = row_key(pt);
        let pt_no_ctrl = is_no_stated_control(&pt.control);
        if let Some(live) = live_by_key.get(key) {
            effective.push((*live, true, pt_no_ctrl));
        } else {
            effective.push((pt, false, pt_no_ctrl));
        }
    }
    let mut appended_rows = 0usize;
    for live in live_rows {
        let key = row_key(live);
        if !pt_keys.contains(key) {
            effective.push((live, true, false));
            appended_rows += 1;
        }
    }

    // Prepare chapter order: all chapters from `exp` in plan order, plus dynamic extras (e.g., Verification).
    let mut chapter_order: BTreeMap<String, usize> = BTreeMap::new();
    let mut chapter_acc: Vec<ChapterObligations> = Vec::with_capacity(exp.chapters.len() + 2);
    for ch in &exp.chapters {
        let idx = chapter_acc.len();
        chapter_order.insert(ch.name.clone(), idx);
        chapter_acc.push(ChapterObligations {
            chapter: ch.name.clone(),
            section: ch.section.clone(),
            owner_bead: ch.owner_bead.clone(),
            rows_total: 0,
            rows_live: 0,
            columns: ObligationColumns::default(),
            due_by_m3: ObligationColumns::default(),
        });
    }

    let mut due_acc: BTreeMap<(u8, String), (usize, ObligationColumns)> = BTreeMap::new();
    let mut totals = ObligationColumns::default();
    let mut appended_open = ObligationColumns::default();
    let mut due_by_milestone = ObligationColumns::default();
    let mut due_by_m3 = ObligationColumns::default();
    let mut entries = Vec::new();

    let mut deriv_cache: BTreeMap<String, Option<DerivationFile>> = BTreeMap::new();
    let mut loaded_pilots: Option<PilotRegister> = None;

    for &(row, is_live, pt_no_ctrl) in &effective {
        let key = row_key(row).to_owned();
        let (ch_name, ch_sec, ch_owner) = exp.classify_row(row);
        let ch_idx = if let Some(&idx) = chapter_order.get(&ch_name) {
            idx
        } else {
            let idx = chapter_acc.len();
            chapter_order.insert(ch_name.clone(), idx);
            chapter_acc.push(ChapterObligations {
                chapter: ch_name.clone(),
                section: ch_sec.clone(),
                owner_bead: ch_owner.clone(),
                rows_total: 0,
                rows_live: 0,
                columns: ObligationColumns::default(),
                due_by_m3: ObligationColumns::default(),
            });
            idx
        };

        let row_due = Milestone::parse(row.due.trim()).unwrap_or(Milestone::M3);
        let row_due_str = row_due.as_str().to_owned();

        // Check derivation file on disk.
        let deriv_key = row.derivation.trim().to_owned();
        if !deriv_key.is_empty() && !deriv_cache.contains_key(&deriv_key) {
            let parsed = load_derivation_file(root, &deriv_key)
                .map_err(|e| CoverageError::new("compute_obligations_report", e.to_string()))?;
            deriv_cache.insert(deriv_key.clone(), parsed);
        }
        let deriv = deriv_cache.get(&deriv_key).and_then(Option::as_ref);
        let conditional = deriv
            .filter(|d| d.front_matter.serves_row(row))
            .and_then(|d| d.front_matter.conditional_on.as_ref())
            .is_some();

        let mut row_cols = ObligationColumns::default();
        let mut active_cols = Vec::new();
        let mut col_beads = BTreeMap::new();

        if !conditional {
            if matches!(row.tolerance, Tolerance::ToSet) {
                row_cols.tolerance = 1;
                active_cols.push("tolerance".to_owned());
                col_beads.insert("tolerance".to_owned(), BEAD_OBLIGATION_TOLERANCE.to_owned());
            }
            let control_open = match control_verification {
                Some((ctrls, gates)) => {
                    if pt_no_ctrl {
                        !row_has_valid_registered_control(row, ctrls, gates, root)
                    } else {
                        is_no_stated_control(&row.control)
                    }
                }
                None => is_no_stated_control(&row.control),
            };
            if control_open {
                row_cols.control = 1;
                active_cols.push("control".to_owned());
                col_beads.insert("control".to_owned(), BEAD_OBLIGATION_CONTROL.to_owned());
            }
            let deriv_ok = deriv.is_some_and(|d| d.front_matter.serves_row(row));
            if !deriv_ok {
                row_cols.derivation = 1;
                active_cols.push("derivation".to_owned());
                col_beads.insert(
                    "derivation".to_owned(),
                    BEAD_OBLIGATION_DERIVATION.to_owned(),
                );
            }
            let mut unrec = !row.printed.trim().is_empty();
            let is_fact = row.label.trim() == "FACT" || row.label.trim().starts_with("FACT ");
            if !unrec
                && is_fact
                && let Some(d) = deriv
                && let Some(ref pilot_id) = d.front_matter.pilot
            {
                if loaded_pilots.is_none() && root.join(crate::pilots::PILOTS_PATH).exists() {
                    loaded_pilots = load_register(root).ok();
                }
                if let Some(ref reg) = loaded_pilots
                    && rerun_status_in(reg, pilot_id, Some(root), None)
                        == Some(RerunStatus::Differs)
                {
                    unrec = true;
                }
            }
            if unrec {
                row_cols.unreconciled = 1;
                active_cols.push("unreconciled".to_owned());
                col_beads.insert(
                    "unreconciled".to_owned(),
                    BEAD_OBLIGATION_UNRECONCILED.to_owned(),
                );
            }
        }

        let ch_entry = &mut chapter_acc[ch_idx];
        ch_entry.rows_total += 1;
        if is_live {
            ch_entry.rows_live += 1;
        }
        ch_entry.columns.add_assign(row_cols);
        if row_due <= Milestone::M3 {
            ch_entry.due_by_m3.add_assign(row_cols);
        }

        let due_slot = due_acc
            .entry((row_due.number(), row_due_str.clone()))
            .or_insert_with(|| (0, ObligationColumns::default()));
        due_slot.0 += 1;
        due_slot.1.add_assign(row_cols);

        totals.add_assign(row_cols);
        if !pt_keys.contains(key.as_str()) {
            appended_open.add_assign(row_cols);
        }
        if row_due <= run_ms {
            due_by_milestone.add_assign(row_cols);
        }
        if row_due <= Milestone::M3 {
            due_by_m3.add_assign(row_cols);
        }

        if !active_cols.is_empty() {
            active_cols.sort();
            let owner_bead = primary_owner_bead(is_live, &ch_owner, &active_cols);
            entries.push(ObligationEntry {
                row: key,
                chapter: ch_name,
                due: row_due_str,
                owner_bead,
                columns: active_cols,
                column_beads: col_beads,
                live: is_live,
            });
        }
    }

    entries.sort_by(|a, b| a.row.cmp(&b.row));

    let by_due: Vec<MilestoneObligations> = due_acc
        .into_iter()
        .map(|((_, due), (rows_total, columns))| MilestoneObligations {
            due,
            rows_total,
            columns,
        })
        .collect();

    Ok(ObligationsReport {
        schema: OBLIGATIONS_REPORT_SCHEMA.to_owned(),
        milestone: run_ms.as_str().to_owned(),
        total_rows: effective.len(),
        live_rows: live_rows.len(),
        appended_rows,
        plan_time_control: exp.totals.no_stated_control,
        plan_time_tolerance: exp.totals.tolerance_to_set,
        dated_control_closures,
        dated_tolerance_closures,
        appended_open,
        totals,
        due_by_milestone,
        due_by_m3,
        by_chapter: chapter_acc,
        by_due,
        entries,
    })
}

fn primary_owner_bead(is_live: bool, chapter_owner: &str, active_cols: &[String]) -> String {
    if !is_live {
        return chapter_owner.to_owned();
    }
    if active_cols.iter().any(|c| c == "tolerance") {
        BEAD_OBLIGATION_TOLERANCE.to_owned()
    } else if active_cols.iter().any(|c| c == "control") {
        BEAD_OBLIGATION_CONTROL.to_owned()
    } else if active_cols.iter().any(|c| c == "derivation") {
        BEAD_OBLIGATION_DERIVATION.to_owned()
    } else if active_cols.iter().any(|c| c == "unreconciled") {
        BEAD_OBLIGATION_UNRECONCILED.to_owned()
    } else {
        chapter_owner.to_owned()
    }
}

/// Compute and atomically write the obligations burn-down report to `target/gauntlet/obligations.json`
/// (or `$FROB_OBLIGATIONS_OUT` when set in the environment).
///
/// This is the single canonical producer called by the G1 run (`tiers::runner`), the all-controls
/// run (`control_runner`), milestone exit reports (`exit::report`), and `tests/coverage_table.rs`.
pub fn write_obligations_report(
    root: &Path,
    milestone: &str,
) -> Result<WrittenObligationsReport, CoverageError> {
    let dest = env::var_os("FROB_OBLIGATIONS_OUT")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join(OBLIGATIONS_REPORT_PATH));
    write_obligations_report_to_path(root, milestone, &dest)
}

/// Compute and atomically write the obligations burn-down report to an explicit `dest` path.
pub fn write_obligations_report_to_path(
    root: &Path,
    milestone: &str,
    dest: &Path,
) -> Result<WrittenObligationsReport, CoverageError> {
    let report = compute_obligations_report(root, milestone)?;
    report.check_coverage_reconciliation()?;
    let json_text = report.to_canonical_json()?;
    let blake3_hex = hash_blob(json_text.as_bytes()).to_hex();

    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| {
            CoverageError::new(
                "write_obligations_report",
                format!("create_dir_all `{}`: {e}", parent.display()),
            )
        })?;
    }

    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_name = format!(".obligations-{}-{seq}.tmp", std::process::id());
    let tmp_path = dest
        .parent()
        .map_or_else(|| PathBuf::from(&tmp_name), |p| p.join(&tmp_name));

    let mut f = File::create(&tmp_path).map_err(|e| {
        CoverageError::new(
            "write_obligations_report",
            format!("create temp `{}`: {e}", tmp_path.display()),
        )
    })?;
    f.write_all(json_text.as_bytes())
        .and_then(|()| f.sync_all())
        .map_err(|e| {
            CoverageError::new(
                "write_obligations_report",
                format!("write/sync `{}`: {e}", tmp_path.display()),
            )
        })?;
    drop(f);
    fs::rename(&tmp_path, dest).map_err(|e| {
        CoverageError::new(
            "write_obligations_report",
            format!(
                "rename `{}` -> `{}`: {e}",
                tmp_path.display(),
                dest.display()
            ),
        )
    })?;

    Ok(WrittenObligationsReport {
        report,
        path: dest.to_path_buf(),
        blake3_hex,
    })
}

/// Whether `root` contains all three registries required to produce the burn-down report.
#[must_use]
pub fn has_obligations_inputs(root: &Path) -> bool {
    root.join(COVERAGE_PLAN_TIME_PATH).exists()
        && root.join(PLAN_TIME_SEED_FIXTURE_PATH).exists()
        && root.join(KNOWN_ANSWERS_PATH).exists()
}

/// Render a compact D0 Markdown burn-down table suitable for inclusion in every G1 account
/// and milestone exit summary.
#[must_use]
pub fn render_obligations_markdown_table(report: &ObligationsReport) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "## Obligations Burn-Down (`{}`, milestone `{}`)\n",
        report.schema, report.milestone
    );
    out.push_str(
        "| Chapter | Rows (live/total) | Tolerance | Control | Derivation | Unreconciled | Due <= M3 |\n",
    );
    out.push_str("|---|---|---|---|---|---|---|\n");
    for ch in &report.by_chapter {
        let _ = writeln!(
            out,
            "| {} | {}/{} | {} | {} | {} | {} | {} |",
            ch.chapter,
            ch.rows_live,
            ch.rows_total,
            ch.columns.tolerance,
            ch.columns.control,
            ch.columns.derivation,
            ch.columns.unreconciled,
            ch.due_by_m3.total(),
        );
    }
    let _ = writeln!(
        out,
        "| **Total** | **{}/{}** | **{}** | **{}** | **{}** | **{}** | **{}** |",
        report.live_rows,
        report.total_rows,
        report.totals.tolerance,
        report.totals.control,
        report.totals.derivation,
        report.totals.unreconciled,
        report.due_by_m3.total(),
    );
    // Section 10 has three owners but one chapter total. Show the split
    // without adding the rows twice or treating stated controls as caught.
    out.push_str("\nOpen construction cells (control text only, independent of NC execution)\n\n");
    for (bead, first, last) in [
        ("N10-KA1", 37, 91),
        ("N10-KA2", 92, 141),
        ("N10-KA3", 142, 190),
    ] {
        let mut tolerances = 0;
        let mut controls = 0;
        for entry in &report.entries {
            if ka_number(&entry.row).is_some_and(|n| (first..=last).contains(&n)) {
                tolerances += usize::from(entry.columns.iter().any(|c| c == "tolerance"));
                controls += usize::from(entry.columns.iter().any(|c| c == "control"));
            }
        }
        let _ = writeln!(
            out,
            "- {bead} KA-{first:03}..KA-{last:03} open_tolerances={tolerances} open_controls={controls}"
        );
    }
    out
}

// ============================================================================
// Burn-down monotonicity & M3-zero enforcement (`N38b-49`)
// ============================================================================

/// One milestone-exit burn-down snapshot for monotonicity checks (`burn_down_monotone`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExitBurnDownSnapshot {
    pub milestone: String,
    pub columns: ObligationColumns,
    /// Number of newly appended rows introduced between the previous exit and this exit.
    pub appended_rows_since_prev: usize,
    pub digest: Option<String>,
}

/// Enforce monotone burn-down across consecutive milestone exits: no obligation column count
/// may rise by more than the number of appended rows since the previous exit.
pub fn check_burn_down_monotone(history: &[ExitBurnDownSnapshot]) -> Result<(), CoverageError> {
    let mut violations = Vec::new();
    for (idx, pair) in history.windows(2).enumerate() {
        let prev = &pair[0];
        let cur = &pair[1];
        let exit_num = idx + 2;
        for (col_name, prev_val, cur_val) in [
            ("tolerance", prev.columns.tolerance, cur.columns.tolerance),
            ("control", prev.columns.control, cur.columns.control),
            (
                "derivation",
                prev.columns.derivation,
                cur.columns.derivation,
            ),
            (
                "unreconciled",
                prev.columns.unreconciled,
                cur.columns.unreconciled,
            ),
        ] {
            if cur_val > prev_val {
                let rise = cur_val - prev_val;
                if rise > cur.appended_rows_since_prev {
                    violations.push(format!(
                        "exit #{exit_num} ({}): column `{col_name}` rose from {prev_val} to {cur_val} (+{rise}) with only {} appended row(s) since {}",
                        cur.milestone, cur.appended_rows_since_prev, prev.milestone
                    ));
                }
            }
        }
    }
    if violations.is_empty() {
        Ok(())
    } else {
        Err(CoverageError::new(
            "burn_down_monotone",
            violations.join("; "),
        ))
    }
}

/// Enforce `GATE-GAUNT-02` zero-by-M3 rule: at M3 and every later exit, all four obligation
/// columns MUST be zero among rows due at or before M3. Rows due at M4 or later remain allowed
/// at M3.
pub fn check_zero_by_m3(
    report: &ObligationsReport,
    run_milestone: Milestone,
) -> Result<(), CoverageError> {
    if run_milestone < Milestone::M3 {
        return Ok(());
    }
    if report.due_by_m3.is_zero() {
        return Ok(());
    }
    let overdue_rows: Vec<String> = report
        .entries
        .iter()
        .filter(|e| Milestone::parse(&e.due).is_some_and(|m| m <= Milestone::M3))
        .map(|e| format!("{}[due={}, cols={}]", e.row, e.due, e.columns.join("+")))
        .collect();
    Err(CoverageError::new(
        "zero_by_m3_enforced",
        format!(
            "GATE-GAUNT-02 failed at {}: {} obligation(s) remain open among rows due <= M3 (tolerance={}, control={}, derivation={}, unreconciled={}): {}",
            run_milestone.as_str(),
            report.due_by_m3.total(),
            report.due_by_m3.tolerance,
            report.due_by_m3.control,
            report.due_by_m3.derivation,
            report.due_by_m3.unreconciled,
            summarize_ids(&overdue_rows, 12)
        ),
    ))
}

/// Parse the summary fields of an existing `obligations.json` file (used by `N38b-47`, milestone
/// exit checks, and `ka_obligations.sh` when comparing against a previous exit).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedObligationsSummary {
    pub schema: String,
    pub milestone: String,
    pub total_rows: usize,
    pub live_rows: usize,
    pub appended_rows: usize,
    pub totals: ObligationColumns,
    pub due_by_milestone: ObligationColumns,
    pub due_by_m3: ObligationColumns,
    pub entry_count: usize,
    pub blake3_hex: String,
}

pub fn parse_obligations_summary_json(
    bytes: &[u8],
) -> Result<ParsedObligationsSummary, CoverageError> {
    let blake3_hex = hash_blob(bytes).to_hex();
    let doc = json::admit(bytes, &Limits::default())
        .map_err(|e| CoverageError::new("parse_obligations_json", e.to_string()))?;
    let root = doc.value();
    if root.as_object().is_none() {
        return Err(CoverageError::new(
            "parse_obligations_json",
            "top-level JSON must be an object",
        ));
    }
    let get_str = |k: &str| -> Result<String, CoverageError> {
        root.get(k)
            .and_then(|s| s.value.as_str())
            .map(str::to_owned)
            .ok_or_else(|| {
                CoverageError::new("parse_obligations_json", format!("missing string `{k}`"))
            })
    };
    let get_usize = |k: &str| -> Result<usize, CoverageError> {
        root.get(k)
            .and_then(|s| s.value.as_int53().ok())
            .and_then(|n| usize::try_from(n).ok())
            .ok_or_else(|| {
                CoverageError::new(
                    "parse_obligations_json",
                    format!("missing non-negative integer `{k}`"),
                )
            })
    };
    let get_cols = |k: &str| -> Result<ObligationColumns, CoverageError> {
        let sub = root
            .get(k)
            .map(|s| &s.value)
            .filter(|v| v.as_object().is_some())
            .ok_or_else(|| {
                CoverageError::new("parse_obligations_json", format!("missing object `{k}`"))
            })?;
        let col = |name: &str| -> Result<usize, CoverageError> {
            sub.get(name)
                .and_then(|s| s.value.as_int53().ok())
                .and_then(|n| usize::try_from(n).ok())
                .ok_or_else(|| {
                    CoverageError::new("parse_obligations_json", format!("missing `{k}.{name}`"))
                })
        };
        Ok(ObligationColumns {
            tolerance: col("tolerance")?,
            control: col("control")?,
            derivation: col("derivation")?,
            unreconciled: col("unreconciled")?,
        })
    };

    let schema = get_str("schema")?;
    if schema != OBLIGATIONS_REPORT_SCHEMA {
        return Err(CoverageError::new(
            "parse_obligations_json",
            format!("unexpected schema `{schema}` (expected `{OBLIGATIONS_REPORT_SCHEMA}`)"),
        ));
    }
    let entries = root
        .get("entries")
        .and_then(|s| s.value.as_array())
        .ok_or_else(|| CoverageError::new("parse_obligations_json", "missing array `entries`"))?;

    Ok(ParsedObligationsSummary {
        schema,
        milestone: get_str("milestone")?,
        total_rows: get_usize("total_rows")?,
        live_rows: get_usize("live_rows")?,
        appended_rows: get_usize("appended_rows")?,
        totals: get_cols("totals")?,
        due_by_milestone: get_cols("due_by_milestone")?,
        due_by_m3: get_cols("due_by_m3")?,
        entry_count: entries.len(),
        blake3_hex,
    })
}

/// Convenience helper for validating the plan-time seed without second-file scanning.
pub fn validate_plan_time_seed(root: &Path, rows: &[Row]) -> Result<RegistryReport, CoverageError> {
    let mut opts = ValidationOptions::for_root(root);
    opts.file = PLAN_TIME_SEED_FIXTURE_PATH;
    opts.check_second_files = false;
    validate_rows(rows, &opts)
        .map_err(|e| CoverageError::new("validate_plan_time_seed", e.to_string()))
}

fn plan_time_chapter_name_for_number(num: u64) -> Option<&'static str> {
    const CANONICAL_RANGES: &[(u64, u64, &str)] = &[
        (1, 2, "Document control"),
        (3, 8, "What exists, what is missing"),
        (9, 16, "The ten-fold thesis"),
        (17, 18, "Bets"),
        (19, 26, "North-Star scenarios"),
        (27, 32, "The seven claims"),
        (33, 36, "Doctrine"),
        (37, 190, "The constructions"),
        (191, 206, "Conventions"),
        (207, 227, "Lemma"),
        (228, 260, "Marrow"),
        (261, 292, "Skeleton"),
        (293, 337, "Sinew"),
        (338, 364, "Kinesis"),
        (365, 386, "Phylum"),
        (387, 425, "Traction"),
        (426, 464, "Habitat"),
        (465, 524, "Sensorium"),
        (525, 552, "Spark"),
        (553, 575, "Reflex"),
        (576, 593, "Cortex"),
        (594, 623, "Arena"),
        (624, 658, "Augur"),
        (659, 669, "Nemesis"),
        (670, 679, "Autopsy"),
        (680, 706, "Atelier"),
        (707, 720, "Chronicle"),
        (721, 736, "Ground"),
        (737, 754, "Foundry"),
        (755, 766, "Tether"),
        (767, 780, "Suite consumption"),
        (781, 784, "Workspace"),
        (785, 805, "Numerics"),
        (806, 826, "Performance"),
        (827, 835, "Safety"),
    ];
    CANONICAL_RANGES
        .iter()
        .find(|&&(lo, hi, _)| num >= lo && num <= hi)
        .map(|&(_, _, name)| name)
}

fn summarize_ids(ids: &[String], max_show: usize) -> String {
    if ids.len() <= max_show {
        ids.join(", ")
    } else {
        format!(
            "{}, ... (+{} more)",
            ids[..max_show].join(", "),
            ids.len() - max_show
        )
    }
}
