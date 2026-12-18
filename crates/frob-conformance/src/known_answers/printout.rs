#![deny(unsafe_code)]

//! Deterministic D0 Markdown printout generators for the known-answer suite and its per-chapter
//! coverage table (`N38a-12`, §38.6, Appendix M.1, M.37, `ADR-GAUNT-02`).
//!
//! - Printed suite (`docs/gauntlet/known_answers.md`): grouped by chapter, columns
//!   `KA | Where stated | The case | The truth | Tolerance | Tier | Negative control`.
//!   - Every row with a non-empty `same_as` prints `≡ KA-nnn` in the `Where stated` column
//!     (both the 14 printed marks and all registry-only links).
//!   - An unnumbered late row prints its `slug` in the `KA` column.
//! - Coverage table (`docs/gauntlet/known_answers_coverage.md`): per chapter, columns
//!   `Chapter | KA rows | Numbers | No stated control | Tolerance to set`, plus totals and
//!   per-tier and `same_as` breakdowns.
//!
//! Determinism class D0: byte-identical across platforms; prints nothing (rule L-7); zero `unsafe`.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use frob_core::registry::toml::Value;
use frob_core::testkit::registry::{Row, Tolerance};

use crate::known_answers::validate::{
    KaError, RegistryReport, is_no_stated_control, is_printed_same_as,
};
use crate::known_answers::{ka_number, row_key};

/// Canonical workspace-relative path of the generated printed known-answer suite.
pub const SUITE_PRINTOUT_PATH: &str = "docs/gauntlet/known_answers.md";

/// Canonical workspace-relative path of the generated per-chapter coverage table.
pub const COVERAGE_PRINTOUT_PATH: &str = "docs/gauntlet/known_answers_coverage.md";

/// Canonical Appendix M.37 plan-time chapter table (`(inclusive_start, inclusive_end, title)`).
pub const PLAN_TIME_CHAPTERS: &[(u64, u64, &str)] = &[
    (1, 2, "Part 0. Document control"),
    (3, 8, "§1 What exists, what is missing, what this is"),
    (9, 16, "§2 The ten-fold thesis"),
    (17, 18, "§4 Bets, each with its falsifier"),
    (19, 26, "§7 North-Star scenarios"),
    (27, 32, "§8 The seven claims and the claim product"),
    (33, 36, "§9 Doctrine"),
    (37, 190, "§10 The constructions"),
    (191, 206, "§11 Conventions"),
    (
        207,
        227,
        "§12 Lemma: proofs, certificates, the offline auditor",
    ),
    (228, 260, "§13 Marrow: the algebraic core"),
    (
        261,
        292,
        "§14 Skeleton: design language, modules, archetypes, preflight",
    ),
    (293, 337, "§15 Sinew: actuators, transmissions, power"),
    (338, 364, "§16 Kinesis: dynamics on three tiers"),
    (365, 386, "§17 Phylum: families of bodies in one batch"),
    (
        387,
        425,
        "§18 Traction: collision, contact, wheels, tracks, terrain",
    ),
    (
        426,
        464,
        "§19 Habitat: scenes, living worlds, clearance, retrofits",
    ),
    (465, 524, "§20 Sensorium: sensors, clocks, observability"),
    (525, 552, "§21 Spark: GPU backends and the kernel toolchain"),
    (
        553,
        575,
        "§22 Reflex: estimation, control, gaits, skills, shields",
    ),
    (
        576,
        593,
        "§23 Cortex: the gym, learning, family policies, inheritance",
    ),
    (
        594,
        623,
        "§24 Arena: tasks, requirements, fixtures, metrics, qualification",
    ),
    (624, 658, "§25 Augur: mission queries and inverse design"),
    (
        659,
        669,
        "§26 Nemesis: adversarial worlds and rare failures",
    ),
    (670, 679, "§27 Autopsy: counterfactual debugging"),
    (
        680,
        706,
        "§28 Atelier: the studio loop, analyses, comparison, lineage, cascade, decision cores",
    ),
    (707, 720, "§29 Chronicle: telemetry, replay, evidence"),
    (721, 736, "§30 Ground: calibration against reality"),
    (737, 754, "§31 Foundry: structure, manufacture, lifecycle"),
    (755, 766, "§32 Tether: CLI, daemon, MCP, dashboard, viewer"),
    (767, 780, "§33 Suite consumption"),
    (781, 784, "§34 Workspace, crates, formats"),
    (785, 805, "§35 Numerics and determinism"),
    (806, 826, "§36 The performance program"),
    (827, 835, "§37 Safety, security, privacy"),
];

/// Map a row to its chapter sort key and human-readable chapter heading.
#[must_use]
pub fn chapter_for_row(row: &Row) -> (u32, String) {
    if let Some(num) = ka_number(&row.id) {
        for (idx, &(start, end, title)) in PLAN_TIME_CHAPTERS.iter().enumerate() {
            if num >= start && num <= end {
                return (idx as u32, title.to_owned());
            }
        }
    }
    let sec = row.section.trim();
    if sec.starts_with("Appendix J") || sec.starts_with("Appendix L") {
        return (200, "Appendices J and L".to_owned());
    }
    if sec.starts_with("C-") {
        return (7, PLAN_TIME_CHAPTERS[7].2.to_owned());
    }
    if let Some(rest) = sec.strip_prefix('§') {
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        if let Ok(ch_num) = digits.parse::<u32>() {
            let prefix = if ch_num == 0 {
                "Part 0.".to_owned()
            } else {
                format!("§{ch_num} ")
            };
            for (idx, &(_, _, title)) in PLAN_TIME_CHAPTERS.iter().enumerate() {
                if title.starts_with(&prefix) {
                    return (idx as u32, title.to_owned());
                }
            }
            return (100 + ch_num, format!("§{ch_num}"));
        }
    }
    (
        1000,
        if sec.is_empty() {
            "Unclassified".to_owned()
        } else {
            sec.to_owned()
        },
    )
}

/// Render the deterministic printed known-answer suite Markdown (`docs/gauntlet/known_answers.md`).
#[must_use]
pub fn render_suite_markdown(rows: &[Row]) -> String {
    let mut out = String::new();
    out.push_str("# FrankenRobotics Known-Answer Suite\n\n");
    out.push_str("<!-- GENERATED BY frob-conformance::known_answers::printout (N38a-12, ADR-GAUNT-02). DO NOT EDIT BY HAND. -->\n\n");
    out.push_str("Authority: `crates/frob-conformance/registry/known_answers.toml`.\n\n");

    if rows.is_empty() {
        out.push_str("No rows registered yet (chapter `N<chapter>-KA` beads append rows to `crates/frob-conformance/registry/known_answers.toml`).\n");
        return out;
    }

    let mut groups: BTreeMap<(u32, String), Vec<&Row>> = BTreeMap::new();
    for row in rows {
        let ch = chapter_for_row(row);
        groups.entry(ch).or_default().push(row);
    }

    for ((_, chapter_title), group_rows) in groups {
        let _ = writeln!(out, "## {chapter_title}\n");
        out.push_str(
            "| KA | Where stated | The case | The truth | Tolerance | Tier | Negative control |\n",
        );
        out.push_str("|---|---|---|---|---|---|---|\n");
        for row in group_rows {
            let ka = md_cell(row_key(row));
            let where_stated = md_cell(&format_where_stated(row));
            let case = md_cell(&row.case);
            let truth = md_cell(&format_truth_cell(row));
            let tol = md_cell(&format_tolerance_cell(&row.tolerance));
            let tier = md_cell(&format_tier_cell(row));
            let ctrl = md_cell(&format_control_cell(row));
            let _ = writeln!(
                out,
                "| {ka} | {where_stated} | {case} | {truth} | {tol} | {tier} | {ctrl} |"
            );
        }
        out.push('\n');
    }

    out
}

/// Render the deterministic per-chapter coverage table Markdown
/// (`docs/gauntlet/known_answers_coverage.md`).
#[must_use]
pub fn render_coverage_markdown(rows: &[Row], report: &RegistryReport) -> String {
    let mut out = String::new();
    out.push_str("# FrankenRobotics Known-Answer Coverage Table\n\n");
    out.push_str("<!-- GENERATED BY frob-conformance::known_answers::printout (N38a-12, ADR-GAUNT-02). DO NOT EDIT BY HAND. -->\n\n");
    out.push_str("Authority: `crates/frob-conformance/registry/known_answers.toml`.\n\n");

    out.push_str("| Chapter | KA rows | Numbers | No stated control | Tolerance to set |\n");
    out.push_str("|---|---:|---|---:|---:|\n");

    let mut groups: BTreeMap<(u32, String), Vec<&Row>> = BTreeMap::new();
    for row in rows {
        let ch = chapter_for_row(row);
        groups.entry(ch).or_default().push(row);
    }

    let mut total_rows = 0usize;
    let mut total_no_ctrl = 0usize;
    let mut total_to_set = 0usize;

    for ((_, chapter_title), group_rows) in &groups {
        let count = group_rows.len();
        let no_ctrl = group_rows
            .iter()
            .filter(|r| is_no_stated_control(&r.control))
            .count();
        let to_set = group_rows
            .iter()
            .filter(|r| matches!(r.tolerance, Tolerance::ToSet))
            .count();
        let range = format_number_range(group_rows);
        total_rows += count;
        total_no_ctrl += no_ctrl;
        total_to_set += to_set;
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} | {} |",
            md_cell(chapter_title),
            count,
            md_cell(&range),
            no_ctrl,
            to_set
        );
    }

    let total_range = if rows.is_empty() {
        "—".to_owned()
    } else {
        let refs: Vec<&Row> = rows.iter().collect();
        format_number_range(&refs)
    };
    let _ = writeln!(
        out,
        "| **Total** | **{}** | {} | **{}** | **{}** |\n",
        total_rows,
        md_cell(&total_range),
        total_no_ctrl,
        total_to_set
    );

    let tc = &report.tier_counts;
    let _ = writeln!(
        out,
        "By tier: G0 {} rows, G1 {}, G2 {}, G3 {}, G4 {}, G5 {} (sum {}).\n",
        tc.g0,
        tc.g1,
        tc.g2,
        tc.g3,
        tc.g4,
        tc.g5,
        tc.total()
    );

    let ec = &report.eligibility_counts;
    let _ = writeln!(
        out,
        "By eligibility: eligible {}, obligation: tolerance {}, obligation: control {}, obligation: derivation {}, obligation: rerun {}, flagged: unreconciled {}, conditional {}.\n",
        ec.eligible,
        ec.obligation_tolerance,
        ec.obligation_control,
        ec.obligation_derivation,
        ec.obligation_rerun,
        ec.flagged_unreconciled,
        ec.conditional
    );

    let _ = writeln!(
        out,
        "Shared-fixture `same_as` links: total {} (printed {}, registry-only {}).",
        report.same_as.total_count,
        report.same_as.printed_count,
        report.same_as.registry_only_count
    );

    if !report.same_as.entries.is_empty() {
        out.push_str("\n| Row | Target | Fixture | Class |\n");
        out.push_str("|---|---|---|---|\n");
        for entry in &report.same_as.entries {
            let cls = if is_printed_same_as(&entry.row_id, &entry.target_id) {
                "printed"
            } else {
                "registry-only"
            };
            let _ = writeln!(
                out,
                "| {} | {} | {} | {} |",
                md_cell(&entry.row_id),
                md_cell(&entry.target_id),
                md_cell(&entry.fixture),
                cls
            );
        }
    }

    out
}

/// Compare generated suite and coverage printouts byte-for-byte against the committed files
/// under `root`.
pub fn check_printouts_match(
    root: &Path,
    rows: &[Row],
    report: &RegistryReport,
) -> Result<(), KaError> {
    let expected_suite = render_suite_markdown(rows);
    let suite_path = root.join(SUITE_PRINTOUT_PATH);
    let actual_suite = fs::read_to_string(&suite_path).map_err(|e| {
        KaError::new(
            SUITE_PRINTOUT_PATH,
            None,
            None,
            format!("failed reading printed suite `{SUITE_PRINTOUT_PATH}`: {e}"),
        )
    })?;
    if actual_suite != expected_suite {
        let diff = first_line_diff(&actual_suite, &expected_suite);
        return Err(KaError::new(
            SUITE_PRINTOUT_PATH,
            None,
            None,
            format!(
                "printed suite `{SUITE_PRINTOUT_PATH}` does not match generated output ({diff})"
            ),
        ));
    }

    let expected_cov = render_coverage_markdown(rows, report);
    let cov_path = root.join(COVERAGE_PRINTOUT_PATH);
    let actual_cov = fs::read_to_string(&cov_path).map_err(|e| {
        KaError::new(
            COVERAGE_PRINTOUT_PATH,
            None,
            None,
            format!("failed reading coverage table `{COVERAGE_PRINTOUT_PATH}`: {e}"),
        )
    })?;
    if actual_cov != expected_cov {
        let diff = first_line_diff(&actual_cov, &expected_cov);
        return Err(KaError::new(
            COVERAGE_PRINTOUT_PATH,
            None,
            None,
            format!(
                "coverage table `{COVERAGE_PRINTOUT_PATH}` does not match generated output ({diff})"
            ),
        ));
    }

    Ok(())
}

/// Write both generated printouts to `root`.
pub fn write_printouts(root: &Path, rows: &[Row], report: &RegistryReport) -> Result<(), KaError> {
    let suite = render_suite_markdown(rows);
    let cov = render_coverage_markdown(rows, report);

    for (rel, body) in [(SUITE_PRINTOUT_PATH, suite), (COVERAGE_PRINTOUT_PATH, cov)] {
        let full = root.join(rel);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent).map_err(|e| {
                KaError::new(rel, None, None, format!("failed creating parent dir: {e}"))
            })?;
        }
        fs::write(&full, body.as_bytes())
            .map_err(|e| KaError::new(rel, None, None, format!("failed writing `{rel}`: {e}")))?;
    }
    Ok(())
}

fn format_where_stated(row: &Row) -> String {
    let mut s = row.section.trim().to_owned();
    if !row.owner.trim().is_empty() && !s.contains(row.owner.trim()) {
        if !s.is_empty() {
            s.push(' ');
        }
        let _ = write!(s, "({})", row.owner.trim());
    }
    if !row.same_as.trim().is_empty() {
        let mark = format!("≡ {}", row.same_as.trim());
        if !s.contains(&mark) {
            if !s.is_empty() {
                s.push(' ');
            }
            s.push_str(&mark);
        }
    }
    s
}

fn format_truth_cell(row: &Row) -> String {
    let base = format_value_display(&row.truth.value);
    if row.printed.trim().is_empty() {
        base
    } else {
        format!("{base} [printed: {}]", row.printed.trim())
    }
}

fn format_value_display(v: &Value) -> String {
    match v {
        Value::Str(s) => s.clone(),
        Value::Int(i) => i.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Array(items) => {
            let parts: Vec<String> = items
                .iter()
                .map(|sp| format_value_display(&sp.value))
                .collect();
            format!("[{}]", parts.join(", "))
        }
        Value::Table(tbl) => {
            let parts: Vec<String> = tbl
                .iter()
                .map(|(k, sp)| format!("{k} = {}", format_value_display(&sp.value)))
                .collect();
            format!("{{ {} }}", parts.join(", "))
        }
    }
}

fn format_tolerance_cell(tol: &Tolerance) -> String {
    match tol {
        Tolerance::Exact => "exact".to_owned(),
        Tolerance::Abs(v) => format!("abs {v}"),
        Tolerance::Rel(v) => format!("rel {v}"),
        Tolerance::PrintedDigits(n) => format!("to the printed digits ({n})"),
        Tolerance::Gate(g) => format!("gate ({g})"),
        Tolerance::ToSet => "`to set`".to_owned(),
    }
}

fn format_tier_cell(row: &Row) -> String {
    format!("{} · {}", row.tier.trim(), row.sites.join(", "))
}

fn format_control_cell(row: &Row) -> String {
    let mut s = row.control.text.trim().to_owned();
    if !row.control.nc.is_empty() {
        let ncs = row.control.nc.join(", ");
        if !s.contains(&ncs) {
            if !s.is_empty() {
                s.push(' ');
            }
            let _ = write!(s, "[{ncs}]");
        }
    }
    if let Some(ref rc) = row.control.removed_check
        && !rc.trim().is_empty()
    {
        if !s.is_empty() {
            s.push(' ');
        }
        let _ = write!(s, "(removed_check: {})", rc.trim());
    }
    s
}

fn format_number_range(rows: &[&Row]) -> String {
    let Some(first) = rows.first() else {
        return "—".to_owned();
    };
    let last = rows.last().expect("non-empty slice");
    let fk = row_key(first);
    let lk = row_key(last);
    if fk == lk {
        fk.to_owned()
    } else {
        format!("{fk} to {lk}")
    }
}

fn md_cell(s: &str) -> String {
    s.replace('\r', "").replace('\n', " ").replace('|', "\\|")
}

fn first_line_diff(actual: &str, expected: &str) -> String {
    let a_lines: Vec<&str> = actual.lines().collect();
    let e_lines: Vec<&str> = expected.lines().collect();
    for (idx, (a, e)) in a_lines.iter().zip(e_lines.iter()).enumerate() {
        if a != e {
            return format!(
                "first diff at line {}: actual={a:?} expected={e:?}",
                idx + 1
            );
        }
    }
    format!(
        "line count mismatch: actual={} expected={}",
        a_lines.len(),
        e_lines.len()
    )
}
