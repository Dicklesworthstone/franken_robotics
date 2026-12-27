#![deny(unsafe_code)]

//! Known-answer registry validation, eligibility, derivation files, carried-list audit, and
//! deterministic Markdown printouts (`N38a-12`, §38.6, Appendix M, `GATE-GAUNT-02`).
//!
//! Single-reader architecture (`STD-TEST` / `N38a-12`): every read of
//! `crates/frob-conformance/registry/known_answers.toml` goes strictly through
//! `frob_core::testkit::registry::KnownAnswers`. This module adds no second TOML parser for the
//! registry.
//!
//! Determinism class D0; zero `unsafe`; library functions print nothing (rule L-7).
//! The CLI driver [`run_cli`] is invoked through `cargo run -p frob-conformance --example known_answers -- ...`.

pub mod carried;
pub mod construction_controls;
pub mod control_obligations;
pub mod conventions_to_skeleton_controls;
pub mod coverage;
pub mod decide_controls;
pub mod derivation;
pub mod illustrative;
pub mod printout;
pub mod validate;

use std::env;
use std::fmt::Write as _;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use frob_core::canon::{CanonError, Canonical, Value as CanonValue, to_canonical};
use frob_core::registry::toml::Value;
use frob_core::testkit::registry::{self as testkit_registry, KnownAnswers, Row, Safe, Tolerance};

pub use carried::{
    CARRIED_V02_COUNT, CARRIED_V02_PATH, CARRIED_V02_SCHEMA, CarriedAuditReport, CarriedItem,
    CarriedV02,
};
pub use construction_controls::{
    COINCIDING_PART1_ROWS, COINCIDING_PART2_3_ROWS, CONSTRUCTION_CONTROLS_PATH,
    CONSTRUCTION_CONTROLS_SCHEMA, CONSTRUCTION_PART1_ROWS, CONSTRUCTION_PART2_3_ROWS,
    ConstructionAlternateDisposition, ConstructionAuditFinding, ConstructionAuditReason,
    ConstructionControlSpecRow, ConstructionControlsAudit, ConstructionControlsError,
    ConstructionControlsSpec, ConstructionControlsTotals, ConstructionRowOutcome,
    audit_construction_controls, ka096_contact_strata_counts, ka125_hexagon_orbit_counts,
    ka126_wreath_orbit_counts, ka140_splitting_cv, ka171_tolerance_allocation,
};
pub use control_obligations::{
    AlternateDispositionKind, AlternateDispositionRecord, BOUNDARY_REPLACEMENT_ROWS,
    BoundaryReplacementRecord, CONTROL_OBLIGATIONS_PLAN_TIME_PATH,
    CONTROL_OBLIGATIONS_PLAN_TIME_SCHEMA, ChapterControlObligations, ControlObligationsError,
    ControlObligationsPlanTime, ControlObligationsTotals,
    PLAN_TIME_CONTROL_OBLIGATION_CHAPTER_COUNTS, STANDARD_GRAVITY_M_S2,
    VerifiedBoundaryReplacement, film_h_max_mm, row_has_valid_registered_control,
    verify_boundary_replacements_in_registries, verify_plan_time_list_matches_registry,
    zero_failure_approx_floor_episodes, zero_failure_exact_episodes,
};
pub use conventions_to_skeleton_controls::{
    BALANCER_DERIVATION_PATH, CONVENTIONS_ROWS, CONVENTIONS_TO_SKELETON_CONTROLS_PATH,
    CONVENTIONS_TO_SKELETON_CONTROLS_SCHEMA, ConventionsAuditFinding, ConventionsAuditReason,
    ConventionsRowSummary, ConventionsToSkeletonAudit, ConventionsToSkeletonControlsSpec,
    ConventionsToSkeletonError, ConventionsToSkeletonSpecRow, ConventionsToSkeletonTotals,
    FIRST_CONTROL_ROWS, LEMMA_ROWS, LINKED_ROWS, MARROW_ROWS, RowClassification,
    SECOND_RECORD_ROWS, SKELETON_ROWS, SecondDisposition, audit_conventions_to_skeleton_controls,
    balancer_closed_form_on_file, eval_ka_198, eval_ka_202, eval_ka_203, eval_ka_204, eval_ka_205,
    eval_ka_224, eval_ka_226, eval_ka_240, eval_ka_241, eval_ka_246, eval_ka_250, eval_ka_255,
    eval_ka_257, eval_ka_262, eval_ka_263, eval_ka_269, eval_ka_287, eval_ka_288, eval_ka_290,
    eval_ka_292, evaluate_ka210_planted_input, ka202_periodic_firings,
    ka204_boundary_window_forces, ka226_level_series_ratio_f64,
    ka239_quarter_turn_inverse_translation, ka241_cayley_roundtrip_so3,
    ka262_mass_spiral_multiplier, ka269_balancer_pole,
};
pub use coverage::{
    COVERAGE_PLAN_TIME_PATH, COVERAGE_PLAN_TIME_SCHEMA, ChangeAudit, ChangeColumn, ChangeKind,
    ChapterExpectation, ChapterObligations, ChapterWithoutRows, CoverageError, CoveragePlanTime,
    CoverageTotals, DESIGN_CHAPTERS, DatedChange, ExitBurnDownSnapshot, MilestoneObligations,
    OBLIGATIONS_REPORT_PATH, OBLIGATIONS_REPORT_SCHEMA, ObligationColumns, ObligationEntry,
    ObligationsReport, ParsedObligationsSummary, WrittenObligationsReport,
    check_adopted_rows_add_no_obligation, check_burn_down_monotone, check_changes_are_dated,
    check_chapters_without_rows, check_column_sums, check_per_chapter_counts,
    check_ranges_contiguous, check_row_eligible_for_gate, check_shared_fixture_marks, check_totals,
    check_zero_by_m3, compute_obligations_report, compute_obligations_report_from_parts,
    compute_obligations_report_with_controls, coverage_workspace_root, has_obligations_inputs,
    load_plan_time_seed, parse_obligations_summary_json, render_obligations_markdown_table,
    validate_plan_time_seed, write_obligations_report, write_obligations_report_to_path,
};
pub use decide_controls::{
    ARENA_ROWS, ATELIER_ROWS, AUGUR_ROWS, AUTOPSY_ROWS, CORTEX_ROWS, DECIDE_CONTROLS_PATH,
    DECIDE_CONTROLS_SCHEMA, DECIDE_COUNTING_ROWS, DECIDE_FIRST_CONTROL_ROWS, DECIDE_LINKED_ROWS,
    DECIDE_M2_REGISTRY_ROWS, DECIDE_OWNERS_TABLE_ROWS, DECIDE_SECOND_RECORD_ROWS,
    DecideAuditFinding, DecideAuditReason, DecideControlSpecRow, DecideControlsAudit,
    DecideControlsError, DecideControlsSpec, DecideControlsTotals, DecideRowStatus,
    DecideRowSummary, REFLEX_ROWS, audit_decide_controls, check_counting_row_unsafe_side,
    eval_ka_559, eval_ka_561, eval_ka_567, eval_ka_569, eval_ka_589, eval_ka_602, eval_ka_603,
    eval_ka_604, eval_ka_605, eval_ka_608, eval_ka_609, eval_ka_611, eval_ka_613, eval_ka_614,
    eval_ka_617, eval_ka_621, eval_ka_636, eval_ka_645, eval_ka_649, eval_ka_652, eval_ka_653,
    eval_ka_655, eval_ka_657, eval_ka_658, eval_ka_674, eval_ka_676, eval_ka_694, eval_ka_703,
    eval_ka_706, ka559_zero_failure_episodes, ka569_reflected_rotor_mass_kg,
    ka589_family_breakeven_designs, ka602_fixture1_mass_rollup, ka603_tread_force_cap_n,
    ka604_force_slope_n_per_mps, ka605_lip_lever_mm, ka608_min_creep_offset_mm,
    ka609_sill_climb_energy_j, ka611_power_ledger, ka613_paired_power_n64,
    ka614_zero_discordance_bound, ka649_holonomy_sideways, ka653_three_pose_pivot,
    ka674_negative_shapley, ka703_dc09_queue_waits_s, ka706_audit_false_discard_bound,
};
pub use derivation::{
    ConditionalOn, DerivationFile, DerivationFrontMatter, RereadRecord, ServedRowEntry,
    derivation_body_hash, load_derivation_file, parse_derivation_bytes, split_front_matter,
};
pub use illustrative::{
    FIXTURE_BACKLASH_ACTUATOR, FIXTURE_BACKLASH_CONTACT, FIXTURE_THERMAL_ADOPTED,
    FIXTURE_THERMAL_CHAPTER, FIXTURE_THERMAL_CONSTRUCTION, FORMULA_DERIVATION_DIR,
    FORMULA_INELASTIC_CLOSURE, FORMULA_THERMAL_CRITICAL_CURRENT, FormulaGroupSummary,
    FormulaRowSummary, InelasticClosureCard, InelasticClosureResult, RowCardCheck,
    ThermalCriticalCurrentCard, ValueCheck, adopted_thermal_card, adopted_thermal_slope_w_per_k,
    check_illustrative_card_against_row, check_illustrative_same_as_and_count,
    eval_inelastic_closure, eval_thermal_critical_current, formula_derivation_path,
    formula_listing_json, formula_listings, formula_rows_have_distinct_cards,
    inelastic_closure_card_from_row, thermal_card_from_row, validate_formula_derivations,
};
pub use printout::{
    COVERAGE_PRINTOUT_PATH, PLAN_TIME_CHAPTERS, SUITE_PRINTOUT_PATH, chapter_for_row,
    check_printouts_match, render_coverage_markdown, render_suite_markdown, write_printouts,
};
pub use validate::{
    CountDiff, Eligibility, EligibilityCounts, KaError, KaFlag, PLAN_TIME_MAX_ID, RegistryReport,
    RowChange, RowReport, SameAsEntry, SameAsReport, TierCounts, ValidationOptions,
    assert_plan_time_counts, diff_counts, is_boundary_only, is_no_stated_control,
    is_printed_same_as, load_and_validate, parse_and_validate, pending_ka_ranges,
    scan_second_files, validate_ids_and_history, validate_rows, validate_same_as,
    validate_tier_sites_and_refs,
};

/// Canonical workspace-relative path of the single known-answer registry file.
pub use frob_core::testkit::registry::KNOWN_ANSWERS_PATH;

/// Expected schema header for `crates/frob-conformance/registry/known_answers.toml`.
pub const KNOWN_ANSWERS_SCHEMA: &str = "frob.gauntlet.known-answers/1";

/// Path of the 835-row Appendix M plan-time seed fixture used by plan-time count assertions.
pub const PLAN_TIME_SEED_FIXTURE_PATH: &str =
    "crates/frob-conformance/tests/fixtures/ka_seed/plan_time_835.toml";

/// Plan-time row count (KA-001 through KA-835, Appendix M.37).
pub const PLAN_TIME_ROW_COUNT: usize = 835;

/// Plan-time rows printed with tolerance `to set` (`OPEN-GAUNT-2`).
pub const PLAN_TIME_TO_SET: usize = 133;

/// Plan-time rows stating no negative control (`OPEN-GAUNT-3`).
pub const PLAN_TIME_NO_CONTROL: usize = 325;

/// Plan-time tier breakdown (`G0..G5`, summing to `835`).
pub const PLAN_TIME_TIERS: [(&str, usize); 6] = [
    ("G0", 135),
    ("G1", 591),
    ("G2", 16),
    ("G3", 36),
    ("G4", 19),
    ("G5", 38),
];

/// Count of Appendix M rows carrying a printed `≡` shared-fixture mark.
pub const PLAN_TIME_PRINTED_SAME_AS: usize = 14;

/// Exact 14 printed shared-fixture pairs of Appendix M (`(later_row, earlier_row)`).
pub const PRINTED_SAME_AS_PAIRS: &[(&str, &str)] = &[
    ("KA-238", "KA-044"),
    ("KA-367", "KA-127"),
    ("KA-486", "KA-113"),
    ("KA-503", "KA-104"),
    ("KA-616", "KA-413"),
    ("KA-627", "KA-101"),
    ("KA-632", "KA-154"),
    ("KA-633", "KA-113"),
    ("KA-648", "KA-127"),
    ("KA-683", "KA-113"),
    ("KA-684", "KA-154"),
    ("KA-686", "KA-610"),
    ("KA-693", "KA-612"),
    ("KA-698", "KA-127"),
];

/// Locate the active workspace root, honoring `FROB_KA_ROOT`, `FROB_REGISTRY_ROOT`, and
/// `FROB_CONFORMANCE_ROOT` before falling back to `frob_core::testkit::registry::root()`.
#[must_use]
pub fn workspace_root() -> PathBuf {
    for var in [
        "FROB_KA_ROOT",
        "FROB_REGISTRY_ROOT",
        "FROB_CONFORMANCE_ROOT",
    ] {
        if let Some(ov) = env::var_os(var)
            && !ov.is_empty()
        {
            return PathBuf::from(ov);
        }
    }
    testkit_registry::root().expect("locate workspace root via franken-stack.lock")
}

/// Parse the positive integer suffix of a `KA-<digits>` identifier.
#[must_use]
pub fn ka_number(id: &str) -> Option<u64> {
    let rest = id.strip_prefix("KA-")?;
    if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let num: u64 = rest.parse().ok()?;
    (num >= 1).then_some(num)
}

/// Canonical identifier for a row in reports, bindings (`ka:<key>@<site>`), and printouts:
/// returns `row.id` when numbered, or `row.slug` for an unnumbered late row.
#[must_use]
pub fn row_key(row: &Row) -> &str {
    if !row.id.is_empty() {
        row.id.as_str()
    } else {
        row.slug.as_str()
    }
}

/// Select all rows due at `milestone` (accepting `"M1"` or `"due:M1"`).
#[must_use]
pub fn select_due<'a>(rows: &'a [Row], milestone: &str) -> Vec<&'a Row> {
    let target = milestone
        .trim()
        .strip_prefix("due:")
        .unwrap_or(milestone.trim());
    rows.iter().filter(|r| r.due.trim() == target).collect()
}

/// Select the canonical reporting keys (`id`, or `slug` for unnumbered late rows) of all rows
/// due at `milestone`.
#[must_use]
pub fn select_due_keys(rows: &[Row], milestone: &str) -> Vec<String> {
    select_due(rows, milestone)
        .into_iter()
        .map(|r| row_key(r).to_owned())
        .collect()
}

/// Format a single `[[ka]]` row in canonical D0 TOML inside the strict `frob_core::registry::toml`
/// subset. Round-trips identically through `KnownAnswers::parse_str`.
#[must_use]
pub fn format_row_toml(row: &Row) -> String {
    let mut out = String::new();
    out.push_str("[[ka]]\n");
    let _ = writeln!(out, "id = {}", toml_str(&row.id));
    let _ = writeln!(out, "section = {}", toml_str(&row.section));
    let _ = writeln!(out, "owner = {}", toml_str(&row.owner));
    let _ = writeln!(out, "fixture = {}", toml_str(&row.fixture));
    let _ = writeln!(out, "same_as = {}", toml_str(&row.same_as));
    let _ = writeln!(out, "case = {}", toml_str(&row.case));
    let _ = writeln!(
        out,
        "truth = {{ kind = {}, value = {} }}",
        toml_str(&row.truth.kind),
        format_toml_value(&row.truth.value)
    );
    let _ = writeln!(out, "tolerance = {}", format_tolerance_toml(&row.tolerance));
    let _ = writeln!(out, "tier = {}", toml_str(&row.tier));
    let sites_fmt: Vec<String> = row.sites.iter().map(|s| toml_str(s)).collect();
    let _ = writeln!(out, "sites = [{}]", sites_fmt.join(", "));
    let nc_fmt: Vec<String> = row.control.nc.iter().map(|s| toml_str(s)).collect();
    if let Some(ref rc) = row.control.removed_check {
        let _ = writeln!(
            out,
            "control = {{ text = {}, nc = [{}], removed_check = {} }}",
            toml_str(&row.control.text),
            nc_fmt.join(", "),
            toml_str(rc)
        );
    } else {
        let _ = writeln!(
            out,
            "control = {{ text = {}, nc = [{}] }}",
            toml_str(&row.control.text),
            nc_fmt.join(", ")
        );
    }
    let _ = writeln!(out, "derivation = {}", toml_str(&row.derivation));
    let _ = writeln!(out, "label = {}", toml_str(&row.label));
    let _ = writeln!(out, "due = {}", toml_str(&row.due));
    let _ = writeln!(out, "printed = {}", toml_str(&row.printed));
    let _ = writeln!(out, "slug = {}", toml_str(&row.slug));
    if let Some(safe) = row.safe {
        let s = match safe {
            Safe::Higher => "higher",
            Safe::Lower => "lower",
        };
        let _ = writeln!(out, "safe = {}", toml_str(s));
    }
    if !row.amendment.is_empty() {
        let _ = writeln!(out, "amendment = {}", toml_str(&row.amendment));
    }
    if !row.formula.is_empty() {
        let _ = writeln!(out, "formula = {}", toml_str(&row.formula));
    }
    if !row.constants.is_empty() {
        let parts: Vec<String> = row
            .constants
            .iter()
            .map(|(k, v)| format!("{} = {}", toml_key(k), toml_str(v)))
            .collect();
        let _ = writeln!(out, "constants = {{ {} }}", parts.join(", "));
    }
    out
}

/// Format an entire known-answer registry file in canonical D0 TOML.
#[must_use]
pub fn format_registry_toml(rows: &[Row]) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "schema = {}", toml_str(KNOWN_ANSWERS_SCHEMA));
    for row in rows {
        out.push('\n');
        out.push_str(&format_row_toml(row));
    }
    out
}

fn format_tolerance_toml(tol: &Tolerance) -> String {
    match tol {
        Tolerance::Exact => "{ kind = \"exact\" }".to_owned(),
        Tolerance::Abs(v) => format!("{{ kind = \"abs\", value = {} }}", toml_str(v)),
        Tolerance::Rel(v) => format!("{{ kind = \"rel\", value = {} }}", toml_str(v)),
        Tolerance::PrintedDigits(n) => format!("{{ kind = \"printed-digits\", digits = {n} }}"),
        Tolerance::Gate(id) => format!("{{ kind = \"gate\", id = {} }}", toml_str(id)),
        Tolerance::ToSet => "{ kind = \"to-set\" }".to_owned(),
    }
}

fn format_toml_value(val: &Value) -> String {
    match val {
        Value::Str(s) => toml_str(s),
        Value::Int(i) => i.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Array(items) => {
            let parts: Vec<String> = items
                .iter()
                .map(|sp| format_toml_value(&sp.value))
                .collect();
            format!("[{}]", parts.join(", "))
        }
        Value::Table(tbl) => {
            let parts: Vec<String> = tbl
                .iter()
                .map(|(k, sp)| format!("{} = {}", toml_key(k), format_toml_value(&sp.value)))
                .collect();
            format!("{{ {} }}", parts.join(", "))
        }
    }
}

fn toml_key(k: &str) -> String {
    if !k.is_empty()
        && k.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        k.to_owned()
    } else {
        toml_str(k)
    }
}

fn toml_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || c == '\x7f' => {
                let _ = write!(out, "\\u{:04X}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

// ============================================================================
// CLI driver for `cargo run -p frob-conformance --example known_answers -- ...`
// ============================================================================

/// Execute the `examples/known_answers.rs` CLI.
///
/// Subcommands:
/// - `validate [--root <dir>] [--file <path>] [--prev <path>] [--no-second-file-scan] [--json]`
/// - `counts [--root <dir>] [--file <path>] [--assert-plan-time] [--json]`
/// - `printout [--check | --write] [--root <dir>] [--file <path>]`
/// - `carried [--root <dir>] [--file <path>] [--json]`
pub fn run_cli<W1: Write, W2: Write>(
    args: &[String],
    stdout: &mut W1,
    stderr: &mut W2,
) -> Result<(), u8> {
    let Some(sub) = args.first().map(String::as_str) else {
        let _ = writeln!(
            stderr,
            "usage: known_answers <validate|counts|printout|carried> [options]"
        );
        return Err(3);
    };

    match sub {
        "validate" => cli_validate(&args[1..], stdout, stderr),
        "counts" => cli_counts(&args[1..], stdout, stderr),
        "printout" => cli_printout(&args[1..], stdout, stderr),
        "carried" => cli_carried(&args[1..], stdout, stderr),
        "-h" | "--help" | "help" => {
            let _ = writeln!(
                stdout,
                "usage:\n  known_answers validate [--root <dir>] [--file <path>] [--prev <path>] [--no-second-file-scan] [--json]\n  known_answers counts [--root <dir>] [--file <path>] [--assert-plan-time] [--json]\n  known_answers printout [--check | --write] [--root <dir>] [--file <path>]\n  known_answers carried [--root <dir>] [--file <path>] [--json]"
            );
            Ok(())
        }
        other => {
            let _ = writeln!(stderr, "known_answers: unknown subcommand `{other}`");
            Err(3)
        }
    }
}

fn load_rows_for_cli(
    root: &Path,
    file_arg: Option<&Path>,
) -> Result<(KnownAnswers, String), KaError> {
    if let Some(p) = file_arg {
        let bytes = fs::read(p).map_err(|e| {
            KaError::new(
                p.display().to_string(),
                None,
                None,
                format!("failed reading `{}`: {e}", p.display()),
            )
        })?;
        // Rules for one registry file name it relative to the workspace, however it was typed.
        let label = p.strip_prefix(root).unwrap_or(p).display().to_string();
        let ka = KnownAnswers::parse_bytes(&bytes, &label).map_err(KaError::from_registry_error)?;
        Ok((ka, label))
    } else {
        let (ka, _) = KnownAnswers::load(root).map_err(KaError::from_registry_error)?;
        Ok((ka, KNOWN_ANSWERS_PATH.to_owned()))
    }
}

fn cli_validate<W1: Write, W2: Write>(
    args: &[String],
    stdout: &mut W1,
    stderr: &mut W2,
) -> Result<(), u8> {
    let mut root_arg: Option<PathBuf> = None;
    let mut file_arg: Option<PathBuf> = None;
    let mut prev_arg: Option<PathBuf> = None;
    let mut scan_second = true;
    let mut as_json = false;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                root_arg = args.get(i).map(PathBuf::from);
            }
            "--file" => {
                i += 1;
                file_arg = args.get(i).map(PathBuf::from);
            }
            "--prev" => {
                i += 1;
                prev_arg = args.get(i).map(PathBuf::from);
            }
            "--no-second-file-scan" => scan_second = false,
            "--json" => as_json = true,
            other => {
                let _ = writeln!(stderr, "known_answers validate: unknown option `{other}`");
                return Err(3);
            }
        }
        i += 1;
    }

    let root = root_arg.unwrap_or_else(workspace_root);
    let prev_ka = if let Some(ref pp) = prev_arg {
        match load_rows_for_cli(&root, Some(pp.as_path())) {
            Ok((ka, _)) => Some(ka),
            Err(e) => {
                let _ = writeln!(stderr, "{e}");
                return Err(101);
            }
        }
    } else {
        None
    };

    let (ka, file_label) = match load_rows_for_cli(&root, file_arg.as_deref()) {
        Ok(pair) => pair,
        Err(e) => {
            let _ = writeln!(stderr, "{e}");
            return Err(101);
        }
    };

    let mut opts = ValidationOptions::for_root(&root);
    opts.file = &file_label;
    opts.check_second_files = scan_second;
    if let Some(ref prev) = prev_ka {
        opts.previous = Some(prev.all());
    }

    let report = match validate_rows(ka.all(), &opts) {
        Ok(r) => r,
        Err(e) => {
            let _ = writeln!(stderr, "{e}");
            return Err(101);
        }
    };

    if as_json {
        emit_canon(stdout, &ReportJson(&report))?;
    } else {
        let ec = &report.eligibility_counts;
        let tc = &report.tier_counts;
        let _ = writeln!(
            stdout,
            "ok rows={} to_set={} no_control={} eligible={} obl_tol={} obl_ctrl={} obl_deriv={} obl_rerun={} unreconciled={} conditional={} G0={} G1={} G2={} G3={} G4={} G5={} same_as_total={} same_as_printed={} same_as_registry_only={}",
            report.row_count,
            report.to_set_count,
            report.no_stated_control_count,
            ec.eligible,
            ec.obligation_tolerance,
            ec.obligation_control,
            ec.obligation_derivation,
            ec.obligation_rerun,
            ec.flagged_unreconciled,
            ec.conditional,
            tc.g0,
            tc.g1,
            tc.g2,
            tc.g3,
            tc.g4,
            tc.g5,
            report.same_as.total_count,
            report.same_as.printed_count,
            report.same_as.registry_only_count
        );
    }
    Ok(())
}

fn cli_counts<W1: Write, W2: Write>(
    args: &[String],
    stdout: &mut W1,
    stderr: &mut W2,
) -> Result<(), u8> {
    let mut root_arg: Option<PathBuf> = None;
    let mut file_arg: Option<PathBuf> = None;
    let mut assert_plan = false;
    let mut as_json = false;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                root_arg = args.get(i).map(PathBuf::from);
            }
            "--file" => {
                i += 1;
                file_arg = args.get(i).map(PathBuf::from);
            }
            "--assert-plan-time" => assert_plan = true,
            "--json" => as_json = true,
            other => {
                let _ = writeln!(stderr, "known_answers counts: unknown option `{other}`");
                return Err(3);
            }
        }
        i += 1;
    }

    let root = root_arg.unwrap_or_else(workspace_root);
    let (ka, file_label) = match load_rows_for_cli(&root, file_arg.as_deref()) {
        Ok(pair) => pair,
        Err(e) => {
            let _ = writeln!(stderr, "{e}");
            return Err(101);
        }
    };

    let mut opts = ValidationOptions::for_root(&root);
    opts.file = &file_label;
    opts.check_second_files = false;
    let report = match validate_rows(ka.all(), &opts) {
        Ok(r) => r,
        Err(e) => {
            let _ = writeln!(stderr, "{e}");
            return Err(101);
        }
    };

    if assert_plan && let Err(e) = assert_plan_time_counts(ka.all(), &report) {
        let _ = writeln!(stderr, "{e}");
        return Err(101);
    }

    if as_json {
        emit_canon(stdout, &ReportJson(&report))?;
    } else {
        let tc = &report.tier_counts;
        let _ = writeln!(
            stdout,
            "rows={} to_set={} no_control={} G0={} G1={} G2={} G3={} G4={} G5={} same_as_total={} same_as_printed={} same_as_registry_only={}",
            report.row_count,
            report.to_set_count,
            report.no_stated_control_count,
            tc.g0,
            tc.g1,
            tc.g2,
            tc.g3,
            tc.g4,
            tc.g5,
            report.same_as.total_count,
            report.same_as.printed_count,
            report.same_as.registry_only_count
        );
    }
    Ok(())
}

fn cli_printout<W1: Write, W2: Write>(
    args: &[String],
    stdout: &mut W1,
    stderr: &mut W2,
) -> Result<(), u8> {
    let mut write_files = false;
    let mut check_only = false;
    let mut root_arg: Option<PathBuf> = None;
    let mut file_arg: Option<PathBuf> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--write" => write_files = true,
            "--check" => check_only = true,
            "--root" => {
                i += 1;
                root_arg = args.get(i).map(PathBuf::from);
            }
            "--file" => {
                i += 1;
                file_arg = args.get(i).map(PathBuf::from);
            }
            other => {
                let _ = writeln!(stderr, "known_answers printout: unknown option `{other}`");
                return Err(3);
            }
        }
        i += 1;
    }

    let root = root_arg.unwrap_or_else(workspace_root);
    let (ka, file_label) = match load_rows_for_cli(&root, file_arg.as_deref()) {
        Ok(pair) => pair,
        Err(e) => {
            let _ = writeln!(stderr, "{e}");
            return Err(101);
        }
    };
    let mut opts = ValidationOptions::for_root(&root);
    opts.file = &file_label;
    opts.check_second_files = false;
    let report = match validate_rows(ka.all(), &opts) {
        Ok(r) => r,
        Err(e) => {
            let _ = writeln!(stderr, "{e}");
            return Err(101);
        }
    };

    if check_only {
        match check_printouts_match(&root, ka.all(), &report) {
            Ok(()) => {
                let _ = writeln!(stdout, "ok {SUITE_PRINTOUT_PATH} {COVERAGE_PRINTOUT_PATH}");
                return Ok(());
            }
            Err(e) => {
                let _ = writeln!(stderr, "{e}");
                return Err(101);
            }
        }
    }

    if write_files {
        if let Err(e) = write_printouts(&root, ka.all(), &report) {
            let _ = writeln!(stderr, "{e}");
            return Err(101);
        }
        let _ = writeln!(
            stdout,
            "wrote {SUITE_PRINTOUT_PATH} {COVERAGE_PRINTOUT_PATH}"
        );
    } else {
        let _ = write!(stdout, "{}", render_suite_markdown(ka.all()));
    }
    Ok(())
}

fn cli_carried<W1: Write, W2: Write>(
    args: &[String],
    stdout: &mut W1,
    stderr: &mut W2,
) -> Result<(), u8> {
    let mut root_arg: Option<PathBuf> = None;
    let mut file_arg: Option<PathBuf> = None;
    let mut as_json = false;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                root_arg = args.get(i).map(PathBuf::from);
            }
            "--file" => {
                i += 1;
                file_arg = args.get(i).map(PathBuf::from);
            }
            "--json" => as_json = true,
            other => {
                let _ = writeln!(stderr, "known_answers carried: unknown option `{other}`");
                return Err(3);
            }
        }
        i += 1;
    }

    let root = root_arg.unwrap_or_else(workspace_root);
    let carried = match CarriedV02::load(&root) {
        Ok(c) => c,
        Err(e) => {
            let _ = writeln!(stderr, "{e}");
            return Err(101);
        }
    };
    let suite_ka = if let Some(ref p) = file_arg {
        match load_rows_for_cli(&root, Some(p.as_path())) {
            Ok((ka, _)) => Some(ka),
            Err(e) => {
                let _ = writeln!(stderr, "{e}");
                return Err(101);
            }
        }
    } else {
        None
    };
    let audit = carried.audit(suite_ka.as_ref().map(KnownAnswers::all));
    if as_json {
        emit_canon(stdout, &CarriedJson(&audit))?;
    } else {
        let _ = writeln!(
            stdout,
            "carried items={} mapped={} unmapped={} missing_refs={}",
            audit.item_count,
            audit.mapped_count,
            audit.unmapped_items.len(),
            audit.missing_row_refs.len()
        );
    }
    if !audit.is_ok() {
        let _ = writeln!(
            stderr,
            "carried_v02 audit failed: unmapped={:?} missing_refs={:?}",
            audit.unmapped_items, audit.missing_row_refs
        );
        return Err(101);
    }
    Ok(())
}

fn emit_canon<W: Write>(stdout: &mut W, value: &impl Canonical) -> Result<(), u8> {
    let bytes = to_canonical(value).map_err(|_| 101u8)?;
    let _ = writeln!(stdout, "{}", bytes.as_str());
    Ok(())
}

struct ReportJson<'a>(&'a RegistryReport);

impl Canonical for ReportJson<'_> {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        let r = self.0;
        let ec = &r.eligibility_counts;
        let tc = &r.tier_counts;
        w.object(|o| {
            o.object("eligibility", |e| {
                e.int53("conditional", ec.conditional as i64)?;
                e.int53("eligible", ec.eligible as i64)?;
                e.int53("flagged_unreconciled", ec.flagged_unreconciled as i64)?;
                e.int53("obligation_control", ec.obligation_control as i64)?;
                e.int53("obligation_derivation", ec.obligation_derivation as i64)?;
                e.int53("obligation_rerun", ec.obligation_rerun as i64)?;
                e.int53("obligation_tolerance", ec.obligation_tolerance as i64)?;
                e.int53("obligations", ec.obligations() as i64)?;
                Ok(())
            })?;
            o.int53("flags", r.flags.len() as i64)?;
            o.int53("no_stated_control", r.no_stated_control_count as i64)?;
            o.int53("rows", r.row_count as i64)?;
            o.object("same_as", |s| {
                s.int53("printed", r.same_as.printed_count as i64)?;
                s.int53("registry_only", r.same_as.registry_only_count as i64)?;
                s.int53("total", r.same_as.total_count as i64)?;
                Ok(())
            })?;
            o.object("tiers", |t| {
                t.int53("G0", tc.g0 as i64)?;
                t.int53("G1", tc.g1 as i64)?;
                t.int53("G2", tc.g2 as i64)?;
                t.int53("G3", tc.g3 as i64)?;
                t.int53("G4", tc.g4 as i64)?;
                t.int53("G5", tc.g5 as i64)?;
                t.int53("sum", tc.total() as i64)?;
                Ok(())
            })?;
            o.int53("to_set", r.to_set_count as i64)?;
            Ok(())
        })
    }
}

struct CarriedJson<'a>(&'a CarriedAuditReport);

impl Canonical for CarriedJson<'_> {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        let a = self.0;
        w.object(|o| {
            o.int53("item_count", a.item_count as i64)?;
            o.int53("mapped_count", a.mapped_count as i64)?;
            o.int53("missing_row_refs", a.missing_row_refs.len() as i64)?;
            o.bool("ok", a.is_ok())?;
            o.int53("unmapped_items", a.unmapped_items.len() as i64)?;
            Ok(())
        })
    }
}
