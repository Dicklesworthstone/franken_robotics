#![deny(unsafe_code)]

//! Pilot register (`crates/frob-conformance/registry/pilots.toml`, schema
//! `frob.gauntlet.pilot/1`), frozen protocols, funding rule, completeness check,
//! Moonshot cap, and Markdown printout (`N38a-09`, `GATE-GAUNT-08`, §38.5).
//!
//! Determinism class D0; zero `unsafe`; library functions print nothing (rule L-7).
//! The CLI driver [`run_cli`] is invoked exclusively through the declared example
//! target `cargo run -p frob-conformance --example pilots -- ...`.

pub mod augur;
pub mod complete;
pub mod exposure;
pub mod frontier_sensors;
pub mod funding;
pub mod plan_time;
pub mod printout;
pub mod schema;
pub mod stance;
pub mod tactile_arrays;
pub mod validate;

use std::env;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use frob_core::canon::{CanonError, Canonical, Value as CanonValue, to_canonical};
use frob_core::id::hash_blob;
use frob_core::registry::toml::{self, Value as TomlValue};
use frob_core::testkit::registry as testkit_registry;

use crate::control_runner::ControlEval;
use crate::gates_v0::GateRegistry;
use crate::reasons::HarnessReason;

pub use complete::{
    CompletenessReport, MissingPilot, UngatedMultiMechanismWarning, UnregisteredSeedRow,
    check_completeness, check_completeness_with_expected,
};
pub use funding::{
    AllPackagesFunding, BeadFunding, FallbackResolution, GateGaunt08Scan, GateGaunt08Violation,
    MechanismFunding, MechanismVerdict, PILOT_FUNDING_REASONS, PackageFunding,
    PackageFundingStatus, PackageMeta, RerunStatus, StatusCounts, WorkspacePackages,
    check_moonshot_status_change, evaluate_record, fundable_all_in, fundable_bead_in,
    fundable_mechanism_in, fundable_package_in, moonshots_running_by_milestone,
    pilot_result_supports_gate, rerun_status_in, resolve_fallback, scan_gate_gaunt_08,
};
pub use plan_time::{
    ARCHIVE_SOURCE_ID, AppendResultOutcome, CITED_ARCHIVE_BYTES, CITED_ARCHIVE_COMMIT,
    CITED_ARCHIVE_SHA256, EXPECTED_RERUN_OWNERS, ExactRat, FOURTH_LIMIT_ROWS, FOURTH_LIMIT_TEXT,
    HEADER_DISCLAIMER, NINE_REVIEW_GROUPS, PLAN_CHECK_SOURCE_IDS, PLAN_TIME_ALL_IDS,
    PLAN_TIME_SUPPLEMENTARY_IDS, PLAN_TIME_TWENTY_IDS, PlanTimeFinding, PlanTimeLedgerReport,
    PlanTimeRecordStatus, RECEIPT_NOT_IN_RECORD, RECEIPT_SCRIPT_NOT_RETAINED, RECEIPT_UNAVAILABLE,
    RULE_EXPECTED_DIFFERS_FROM_SOURCE, RerunStatusQuery, ResultEvaluation, SOURCES_PATH,
    SourceAgreementMismatch, ValueMismatch, WORKING_TREE_ARCHIVE_BYTES,
    WORKING_TREE_ARCHIVE_COMMIT, WORKING_TREE_ARCHIVE_SHA256, append_plan_time_result,
    band_from_trial_ratios, canonical_rerun_owner, check_ledger_and_sources_agree,
    check_ledger_and_sources_agree_in, check_plan_time_ledger, derive_plan_time_status,
    equal_to_printed_digits, evaluate_result_against_expected, exact_values_equal,
    extract_common_limits, is_plan_check_source_id, load_common_limits, observed_matches_expected,
    parse_exact_rat, query_rerun_status_in, query_source_status_in, recompute_timing_ceiling,
    recompute_timing_ceiling_f64, record_uses_archive, render_plan_time_report,
    required_limits_for_record, result_is_cited_revision, result_is_working_tree_revision,
    status_of_source_in, value_in_band_f64,
};
pub use printout::{check_printout_matches, render_pilots_markdown};
pub use schema::{
    CONVENTION_15_RULE, CeilingSpec, CostSpec, ExpectedPilotRow, ExpectedValue, FallbackAlso,
    FallbackSpec, MOONSHOT_RUNNING_CAP, PILOTS_EXPECTED_PATH, PILOTS_EXPECTED_SCHEMA, PILOTS_PATH,
    PILOTS_PRINTOUT_PATH, PILOTS_SCHEMA, PilotLoadError, PilotRecord, PilotRegister, PilotResult,
    PilotSite, PilotStatus, PilotTier, PilotsExpected, ProtocolSpec, RECEIPTS_PILOTS_DIR,
    ResultValue, ToolSpec, is_plan_time_ledger_id, is_valid_pilot_id, load_pilots_expected,
    normalize_blake3_hex, parse_pilots_expected,
};
pub use validate::{
    LoadOptions, PILOT_LOAD_REASONS, effective_status, load_register, load_register_with_options,
    parse_and_validate, sampling_allowance_in, validate_register,
};

/// Locate the active workspace root, honoring `FROB_PILOTS_ROOT`,
/// `FROB_REGISTRY_ROOT`, and `FROB_CONFORMANCE_ROOT` before falling back to
/// `frob_core::testkit::registry::root()`.
#[must_use]
pub fn workspace_root() -> PathBuf {
    for var in [
        "FROB_PILOTS_ROOT",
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

/// Rule 5b: return the frozen `protocol.sampling_episodes_per_design` for a
/// registered, non-void pilot record in the active workspace, or `None` otherwise.
#[must_use]
pub fn sampling_allowance(id: &str) -> Option<u32> {
    let root = workspace_root();
    sampling_allowance_at(&root, id)
}

/// Rule 5b: return the frozen `protocol.sampling_episodes_per_design` at `root`.
#[must_use]
pub fn sampling_allowance_at(root: &Path, id: &str) -> Option<u32> {
    let reg = load_register(root).ok()?;
    sampling_allowance_in(&reg, id, Some(root), None)
}

/// Live plan-time ledger status lookup at the active workspace (`N38a-09` / `N38a-10`).
#[must_use]
pub fn rerun_status(id: &str) -> Option<RerunStatus> {
    let root = workspace_root();
    let reg = load_register(&root).ok()?;
    rerun_status_in(&reg, id, Some(&root), None)
}

/// Live derived re-run status of a `SRC-CHK-nn` plan-check source id at the active
/// workspace (`N38a-10`). Fails closed to [`RerunStatus::NotRun`] for any uncovered id.
#[must_use]
pub fn status_of_source(source_id: &str) -> RerunStatus {
    let root = workspace_root();
    let Ok(reg) = load_register(&root) else {
        return RerunStatus::NotRun;
    };
    status_of_source_in(&reg, source_id, Some(&root), None)
}

/// Funding rule for one mechanism in one work package at the active workspace.
pub fn fundable_mechanism(
    work_package: &str,
    mechanism: &str,
) -> Result<MechanismFunding, PilotLoadError> {
    let root = workspace_root();
    fundable_mechanism_at(&root, work_package, mechanism)
}

/// Funding rule for one mechanism in one work package at `root`.
pub fn fundable_mechanism_at(
    root: &Path,
    work_package: &str,
    mechanism: &str,
) -> Result<MechanismFunding, PilotLoadError> {
    let reg = load_register(root)?;
    let gates = GateRegistry::load(root).ok();
    let ws = WorkspacePackages::load(root);
    Ok(fundable_mechanism_in(
        &reg,
        work_package,
        mechanism,
        gates.as_ref(),
        Some(root),
        None,
        &ws,
    ))
}

/// Funding rule for a work package at the active workspace.
pub fn fundable(work_package: &str) -> Result<PackageFunding, PilotLoadError> {
    let root = workspace_root();
    fundable_at(&root, work_package)
}

/// Funding rule for a work package at `root`.
pub fn fundable_at(root: &Path, work_package: &str) -> Result<PackageFunding, PilotLoadError> {
    let reg = load_register(root)?;
    let gates = GateRegistry::load(root).ok();
    let ws = WorkspacePackages::load(root);
    Ok(fundable_package_in(
        &reg,
        work_package,
        gates.as_ref(),
        Some(root),
        None,
        &ws,
    ))
}

/// Funding rule for a single bead key at the active workspace.
pub fn fundable_bead(key: &str) -> Result<BeadFunding, PilotLoadError> {
    let root = workspace_root();
    fundable_bead_at(&root, key)
}

/// Funding rule for a single bead key at `root`.
pub fn fundable_bead_at(root: &Path, key: &str) -> Result<BeadFunding, PilotLoadError> {
    let reg = load_register(root)?;
    let gates = GateRegistry::load(root).ok();
    let ws = WorkspacePackages::load(root);
    Ok(fundable_bead_in(
        &reg,
        key,
        None,
        gates.as_ref(),
        Some(root),
        None,
        &ws,
    ))
}

/// Evaluate every upper-tier and pilot-bearing work package at `root`.
pub fn fundable_all_at(root: &Path) -> Result<AllPackagesFunding, PilotLoadError> {
    let reg = load_register(root)?;
    let gates = GateRegistry::load(root).ok();
    let ws = WorkspacePackages::load(root);
    Ok(fundable_all_in(&reg, gates.as_ref(), Some(root), None, &ws))
}

/// `GATE-GAUNT-08`'s funding check at `root`: scan the named funded Frontier or Moonshot
/// work packages against the workspace pilot register. Every one needs a pilot record
/// with a falsifier, a ceiling, a fallback and a passing result. Target of `NC-0557`.
pub fn check_funding_eligibility(
    root: &Path,
    funded_upper_tier_packages: &[&str],
) -> Result<GateGaunt08Scan, PilotLoadError> {
    let reg = load_register(root)?;
    let gates = GateRegistry::load(root).ok();
    let ws = WorkspacePackages::load(root);
    Ok(scan_gate_gaunt_08(
        &reg,
        funded_upper_tier_packages,
        gates.as_ref(),
        Some(root),
        None,
        &ws,
    ))
}

/// Negative control `NC-0557` (`fixtures/gauntlet/own_gaunt08_pilots.toml`): mark the
/// fixture's work package funded (a Frontier or Moonshot package with no pilot record)
/// and run `scan` over it. The control is caught only when `scan` reports that package
/// `missing`; a scan that accepts it is a miss, and a malformed fixture or an unreadable
/// register is stale.
pub fn evaluate_funding_plant(
    control_id: &str,
    fixture_text: &str,
    scan: impl FnOnce(&[&str]) -> Result<GateGaunt08Scan, PilotLoadError>,
) -> ControlEval {
    let stale = |detail: String| ControlEval::Stale { detail };
    let fixture = match toml::parse(fixture_text.as_bytes()) {
        Ok(t) => t,
        Err(e) => return stale(format!("{control_id} fixture parse error: {e}")),
    };
    let Some(TomlValue::Table(cases)) = fixture.get("cases") else {
        return stale(format!("{control_id} fixture has no [cases] table"));
    };
    let Some(TomlValue::Table(case)) = cases.get(control_id) else {
        return stale(format!(
            "{control_id} fixture has no [cases.{control_id}] table"
        ));
    };
    let field = |key: &str| case.get(key).and_then(TomlValue::as_str).map(str::trim);
    let (Some(wp), Some(tier), Some(pilot_id)) =
        (field("work_package"), field("tier"), field("pilot_id"))
    else {
        return stale(format!(
            "{control_id} fixture case needs work_package, tier and pilot_id"
        ));
    };
    if wp.is_empty() || !matches!(tier, "Frontier" | "Moonshot") || !pilot_id.is_empty() {
        return stale(format!(
            "{control_id} fixture must plant a funded Frontier or Moonshot package with an empty \
             pilot_id, got work_package=`{wp}` tier=`{tier}` pilot_id=`{pilot_id}`"
        ));
    }
    let report = match scan(&[wp]) {
        Ok(r) => r,
        Err(e) => return stale(format!("{control_id} funding check could not run: {e}")),
    };
    let caught: Vec<String> = report
        .violations
        .iter()
        .filter(|v| v.work_package == wp && v.reason == HarnessReason::Missing)
        .map(|v| format!("{}: {}", v.reason.as_str(), v.detail))
        .collect();
    if caught.is_empty() {
        ControlEval::DidNotFail {
            detail: format!(
                "funding check accepted funded {tier} package `{wp}` with no pilot record \
                 ({} other violation(s))",
                report.violations.len()
            ),
        }
    } else {
        ControlEval::Failed {
            observed: caught.join("\n"),
        }
    }
}

/// Run the completeness check at the active workspace (`pilots::complete`).
pub fn complete() -> Result<CompletenessReport, PilotLoadError> {
    let root = workspace_root();
    complete_at(&root)
}

/// Run the completeness check at `root`.
pub fn complete_at(root: &Path) -> Result<CompletenessReport, PilotLoadError> {
    let reg = load_register(root)?;
    check_completeness(&reg, root)
}

// ============================================================================
// CLI driver for `cargo run -p frob-conformance --example pilots -- ...`
// ============================================================================

/// Execute the `examples/pilots.rs` CLI.
///
/// Exit codes follow `registry/reasons.toml` (`N38-REF`):
/// - `0`: query succeeded (funding answers, completeness pass, printout match).
/// - `3`: refusal (`moonshot-cap`, `--require-fundable` blocked, or invalid CLI usage).
/// - `101`: register load error (`reason=<load-reason>`) or completeness failure (`reason=missing`).
pub fn run_cli<W1: Write, W2: Write>(
    args: &[String],
    stdout: &mut W1,
    stderr: &mut W2,
) -> Result<(), u8> {
    let Some(sub) = args.first().map(String::as_str) else {
        let _ = writeln!(
            stderr,
            "usage: pilots <fundable|complete|check|set-status|printout|hash|append-result|rerun-status|plan-time-report> [options]"
        );
        return Err(3);
    };

    match sub {
        "fundable" => cli_fundable(&args[1..], stdout, stderr),
        "complete" => cli_complete(&args[1..], stdout, stderr),
        "check" => cli_check(&args[1..], stdout, stderr),
        "set-status" => cli_set_status(&args[1..], stdout, stderr),
        "printout" => cli_printout(&args[1..], stdout, stderr),
        "hash" => cli_hash(&args[1..], stdout, stderr),
        "append-result" => cli_append_result(&args[1..], stdout, stderr),
        "rerun-status" => cli_rerun_status(&args[1..], stdout, stderr),
        "plan-time-report" => cli_plan_time_report(&args[1..], stdout, stderr),
        "stance-json" => cli_stance_json(&args[1..], stdout, stderr),
        "stance-check" => cli_stance_check(&args[1..], stdout, stderr),
        "augur-sill" => cli_augur_sill(&args[1..], stdout, stderr),
        "-h" | "--help" | "help" => {
            let _ = writeln!(
                stdout,
                "usage:\n  pilots fundable (--all | --package <WP-nn> | --bead <key>) [--json] [--require-fundable] [--root <dir>]\n  pilots complete [--json] [--root <dir>]\n  pilots check [--prev <path>] [--json] [--root <dir>]\n  pilots set-status --id <PILOT-ID> --status <status> [--milestone <Mn>] [--write] [--json] [--root <dir>]\n  pilots printout [--write | --check] [--root <dir>]\n  pilots hash <path>\n  pilots append-result <record> --result <file.json> [--registry <path>] [--root <dir>] [--json]\n  pilots rerun-status <record|SRC-CHK-nn> [--json] [--registry <path>] [--root <dir>]\n  pilots plan-time-report [--check-complete] [--require-all-rerun] [--cross] [--json] [--registry <path>] [--root <dir>]\n  pilots augur-sill --result <file.json> [--registry <path>] [--root <dir>]"
            );
            Ok(())
        }
        other => {
            let _ = writeln!(stderr, "pilots: unknown subcommand `{other}`");
            Err(3)
        }
    }
}

fn cli_fundable<W1: Write, W2: Write>(
    args: &[String],
    stdout: &mut W1,
    stderr: &mut W2,
) -> Result<(), u8> {
    let mut all = false;
    let mut package: Option<String> = None;
    let mut bead: Option<String> = None;
    let mut as_json = false;
    let mut require_fundable = false;
    let mut root_arg: Option<PathBuf> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--all" => all = true,
            "--json" => as_json = true,
            "--require-fundable" => require_fundable = true,
            "--package" => {
                i += 1;
                package = args.get(i).cloned();
            }
            "--bead" => {
                i += 1;
                bead = args.get(i).cloned();
            }
            "--root" => {
                i += 1;
                root_arg = args.get(i).map(PathBuf::from);
            }
            other => {
                let _ = writeln!(stderr, "pilots fundable: unknown option `{other}`");
                return Err(3);
            }
        }
        i += 1;
    }

    let root = root_arg.unwrap_or_else(workspace_root);
    let reg = match load_register(&root) {
        Ok(r) => r,
        Err(e) => {
            let _ = writeln!(stderr, "{e}");
            return Err(101);
        }
    };
    let gates = GateRegistry::load(&root).ok();
    let ws = WorkspacePackages::load(&root);

    if all {
        let report = fundable_all_in(&reg, gates.as_ref(), Some(&root), None, &ws);
        if as_json {
            emit_canon(stdout, &AllPackagesJson(&report))?;
        } else {
            let _ = writeln!(
                stdout,
                "packages={} fundable={} partial={} refused={}",
                report.packages.len(),
                report.fundable_count,
                report.partial_count,
                report.refused_count
            );
            for pkg in &report.packages {
                let _ = writeln!(stdout, "{} {}", pkg.work_package, pkg.status);
            }
        }
        if require_fundable && (report.partial_count > 0 || report.refused_count > 0) {
            let first_reason = report
                .packages
                .iter()
                .flat_map(|p| p.mechanisms.iter())
                .find_map(|m| m.verdict.reason())
                .unwrap_or(HarnessReason::Missing);
            let _ = writeln!(
                stderr,
                "{}",
                first_reason.format_failure_line("one or more packages are not fundable")
            );
            return Err(3);
        }
        return Ok(());
    }

    if let Some(wp) = package {
        let pkg = fundable_package_in(&reg, &wp, gates.as_ref(), Some(&root), None, &ws);
        if as_json {
            emit_canon(stdout, &PackageFundingJson(&pkg))?;
        } else {
            let _ = writeln!(stdout, "{} {}", pkg.work_package, pkg.status);
            for m in &pkg.mechanisms {
                match &m.verdict {
                    MechanismVerdict::Fundable { provisional, .. } => {
                        let _ = writeln!(
                            stdout,
                            "  {} Fundable (provisional={provisional})",
                            m.mechanism
                        );
                    }
                    MechanismVerdict::Blocked { reason, detail, .. } => {
                        let _ = writeln!(
                            stdout,
                            "  {} Blocked reason={} {}",
                            m.mechanism,
                            reason.as_str(),
                            detail
                        );
                    }
                }
            }
        }
        if require_fundable && pkg.status != PackageFundingStatus::Fundable {
            let reason = pkg
                .mechanisms
                .iter()
                .find_map(|m| m.verdict.reason())
                .unwrap_or(HarnessReason::Missing);
            let _ = writeln!(
                stderr,
                "{}",
                reason.format_failure_line(&format!(
                    "work package `{}` is `{}`",
                    pkg.work_package, pkg.status
                ))
            );
            return Err(3);
        }
        return Ok(());
    }

    if let Some(key) = bead {
        let bf = fundable_bead_in(&reg, &key, None, gates.as_ref(), Some(&root), None, &ws);
        if as_json {
            emit_canon(stdout, &BeadFundingJson(&bf))?;
        } else if bf.fundable {
            let _ = writeln!(
                stdout,
                "{} Fundable note={}",
                bf.bead,
                bf.note.as_deref().unwrap_or("none")
            );
        } else {
            let r = bf.reason.unwrap_or(HarnessReason::Missing);
            let _ = writeln!(
                stdout,
                "{} Blocked reason={} {}",
                bf.bead,
                r.as_str(),
                bf.detail
            );
        }
        if require_fundable && !bf.fundable {
            let r = bf.reason.unwrap_or(HarnessReason::Missing);
            let _ = writeln!(stderr, "{}", r.format_failure_line(&bf.detail));
            return Err(3);
        }
        return Ok(());
    }

    let _ = writeln!(
        stderr,
        "pilots fundable: specify one of --all, --package <WP-nn>, or --bead <key>"
    );
    Err(3)
}

fn cli_complete<W1: Write, W2: Write>(
    args: &[String],
    stdout: &mut W1,
    stderr: &mut W2,
) -> Result<(), u8> {
    let mut as_json = false;
    let mut root_arg: Option<PathBuf> = None;
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => as_json = true,
            "--root" => {
                i += 1;
                root_arg = args.get(i).map(PathBuf::from);
            }
            other => {
                let _ = writeln!(stderr, "pilots complete: unknown option `{other}`");
                return Err(3);
            }
        }
        i += 1;
    }

    let root = root_arg.unwrap_or_else(workspace_root);
    let report = match complete_at(&root) {
        Ok(r) => r,
        Err(e) => {
            let _ = writeln!(stderr, "{e}");
            return Err(101);
        }
    };

    if as_json {
        emit_canon(stdout, &CompletenessJson(&report))?;
    } else {
        for w in &report.warnings {
            let _ = writeln!(stdout, "{w}");
        }
        for s in &report.seed_unregistered {
            let _ = writeln!(stdout, "{s}");
        }
        for m in &report.missing {
            let _ = writeln!(stdout, "{m}");
        }
    }

    if !report.is_ok() {
        let first = &report.missing[0];
        let _ = writeln!(stderr, "{first}");
        return Err(101);
    }
    Ok(())
}

fn cli_check<W1: Write, W2: Write>(
    args: &[String],
    stdout: &mut W1,
    stderr: &mut W2,
) -> Result<(), u8> {
    let mut as_json = false;
    let mut root_arg: Option<PathBuf> = None;
    let mut prev_arg: Option<PathBuf> = None;
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => as_json = true,
            "--root" => {
                i += 1;
                root_arg = args.get(i).map(PathBuf::from);
            }
            "--prev" => {
                i += 1;
                prev_arg = args.get(i).map(PathBuf::from);
            }
            other => {
                let _ = writeln!(stderr, "pilots check: unknown option `{other}`");
                return Err(3);
            }
        }
        i += 1;
    }

    let root = root_arg.unwrap_or_else(workspace_root);
    let prev_reg = if let Some(ref pp) = prev_arg {
        let bytes = match fs::read(pp) {
            Ok(b) => b,
            Err(e) => {
                let _ = writeln!(stderr, "pilots check: read {}: {e}", pp.display());
                return Err(101);
            }
        };
        match parse_and_validate(
            &bytes,
            &pp.to_string_lossy(),
            LoadOptions::default().with_receipt_checks(false),
        ) {
            Ok(r) => Some(r),
            Err(e) => {
                let _ = writeln!(stderr, "{e}");
                return Err(101);
            }
        }
    } else {
        None
    };

    let mut opts = LoadOptions::for_root(&root);
    if let Some(ref p) = prev_reg {
        opts = opts.with_previous(p);
    }
    let reg = match load_register_with_options(&root, opts) {
        Ok(r) => r,
        Err(e) => {
            let _ = writeln!(stderr, "{e}");
            return Err(101);
        }
    };
    let counts = StatusCounts::from_register(&reg, Some(&root), prev_reg.as_ref());
    if as_json {
        emit_canon(stdout, &StatusCountsJson(&counts))?;
    } else {
        let _ = writeln!(
            stdout,
            "ok pilots={} registered={} running={} falsifier-rejected={} falsifier-holds={} void={}",
            counts.total(),
            counts.registered,
            counts.running,
            counts.falsifier_rejected,
            counts.falsifier_holds,
            counts.void
        );
    }
    Ok(())
}

fn cli_set_status<W1: Write, W2: Write>(
    args: &[String],
    stdout: &mut W1,
    stderr: &mut W2,
) -> Result<(), u8> {
    let mut id: Option<String> = None;
    let mut status_raw: Option<String> = None;
    let mut milestone: Option<String> = None;
    let mut write_back = false;
    let mut as_json = false;
    let mut root_arg: Option<PathBuf> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--id" => {
                i += 1;
                id = args.get(i).cloned();
            }
            "--status" => {
                i += 1;
                status_raw = args.get(i).cloned();
            }
            "--milestone" => {
                i += 1;
                milestone = args.get(i).cloned();
            }
            "--write" => write_back = true,
            "--json" => as_json = true,
            "--root" => {
                i += 1;
                root_arg = args.get(i).map(PathBuf::from);
            }
            other => {
                let _ = writeln!(stderr, "pilots set-status: unknown option `{other}`");
                return Err(3);
            }
        }
        i += 1;
    }

    let Some(pilot_id) = id else {
        let _ = writeln!(stderr, "pilots set-status: missing `--id <PILOT-ID>`");
        return Err(3);
    };
    let Some(st_raw) = status_raw else {
        let _ = writeln!(stderr, "pilots set-status: missing `--status <status>`");
        return Err(3);
    };
    let Some(new_status) = PilotStatus::parse(&st_raw) else {
        let _ = writeln!(stderr, "pilots set-status: unknown status `{st_raw}`");
        return Err(3);
    };

    let root = root_arg.unwrap_or_else(workspace_root);
    let mut reg = match load_register(&root) {
        Ok(r) => r,
        Err(e) => {
            let _ = writeln!(stderr, "{e}");
            return Err(101);
        }
    };
    let ws = WorkspacePackages::load(&root);

    if let Err(e) = check_moonshot_status_change(
        &reg,
        &pilot_id,
        new_status,
        milestone.as_deref(),
        Some(&root),
        None,
        &ws,
    ) {
        let _ = writeln!(stderr, "{e}");
        return Err(3);
    }

    if let Some(rec) = reg.get_mut(&pilot_id) {
        rec.status = new_status;
    }
    if write_back {
        let out_path = root.join(PILOTS_PATH);
        if let Err(e) = fs::write(&out_path, reg.to_canonical_toml()) {
            let _ = writeln!(stderr, "pilots set-status: write failed: {e}");
            return Err(101);
        }
    }

    if as_json {
        let resp = SetStatusJson {
            id: &pilot_id,
            status: new_status.as_str(),
            written: write_back,
        };
        emit_canon(stdout, &resp)?;
    } else {
        let _ = writeln!(stdout, "ok {pilot_id} status={}", new_status.as_str());
    }
    Ok(())
}

fn cli_printout<W1: Write, W2: Write>(
    args: &[String],
    stdout: &mut W1,
    stderr: &mut W2,
) -> Result<(), u8> {
    let mut write_file = false;
    let mut check_only = false;
    let mut root_arg: Option<PathBuf> = None;
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--write" => write_file = true,
            "--check" => check_only = true,
            "--root" => {
                i += 1;
                root_arg = args.get(i).map(PathBuf::from);
            }
            other => {
                let _ = writeln!(stderr, "pilots printout: unknown option `{other}`");
                return Err(3);
            }
        }
        i += 1;
    }
    let root = root_arg.unwrap_or_else(workspace_root);
    if check_only {
        match check_printout_matches(&root) {
            Ok(()) => {
                let _ = writeln!(stdout, "ok {PILOTS_PRINTOUT_PATH}");
                return Ok(());
            }
            Err(e) => {
                let _ = writeln!(stderr, "{e}");
                return Err(101);
            }
        }
    }
    let reg = match load_register(&root) {
        Ok(r) => r,
        Err(e) => {
            let _ = writeln!(stderr, "{e}");
            return Err(101);
        }
    };
    let rendered = render_pilots_markdown(&reg, Some(&root), None);
    if write_file {
        let path = root.join(PILOTS_PRINTOUT_PATH);
        if let Some(parent) = path.parent()
            && let Err(e) = fs::create_dir_all(parent)
        {
            let _ = writeln!(stderr, "pilots printout: mkdir failed: {e}");
            return Err(101);
        }
        if let Err(e) = fs::write(&path, rendered.as_bytes()) {
            let _ = writeln!(stderr, "pilots printout: write failed: {e}");
            return Err(101);
        }
        let _ = writeln!(stdout, "wrote {PILOTS_PRINTOUT_PATH}");
    } else {
        let _ = write!(stdout, "{rendered}");
    }
    Ok(())
}

fn cli_hash<W1: Write, W2: Write>(
    args: &[String],
    stdout: &mut W1,
    stderr: &mut W2,
) -> Result<(), u8> {
    let Some(path) = args.first() else {
        let _ = writeln!(stderr, "pilots hash: missing <path>");
        return Err(3);
    };
    let bytes = match fs::read(path) {
        Ok(b) => b,
        Err(e) => {
            let _ = writeln!(stderr, "pilots hash: read `{path}`: {e}");
            return Err(3);
        }
    };
    let _ = writeln!(stdout, "{}", hash_blob(&bytes).to_hex());
    Ok(())
}

fn load_register_from_path_or_root(
    registry_arg: Option<&Path>,
    root: &Path,
) -> Result<(PilotRegister, PathBuf, PathBuf), PilotLoadError> {
    if let Some(reg_path) = registry_arg {
        let bytes = fs::read(reg_path).map_err(|e| {
            PilotLoadError::parse(
                reg_path.to_string_lossy().as_ref(),
                None,
                format!("read failed: {e}"),
            )
        })?;
        let receipt_root = reg_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(root)
            .to_path_buf();
        let reg = parse_and_validate(
            &bytes,
            &reg_path.to_string_lossy(),
            LoadOptions::default().with_receipt_checks(false),
        )?;
        Ok((reg, reg_path.to_path_buf(), receipt_root))
    } else {
        let reg = load_register(root)?;
        Ok((reg, root.join(PILOTS_PATH), root.to_path_buf()))
    }
}

fn cli_append_result<W1: Write, W2: Write>(
    args: &[String],
    stdout: &mut W1,
    stderr: &mut W2,
) -> Result<(), u8> {
    let mut record: Option<String> = None;
    let mut result_path: Option<PathBuf> = None;
    let mut registry_arg: Option<PathBuf> = None;
    let mut root_arg: Option<PathBuf> = None;
    let mut as_json = false;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--result" => {
                i += 1;
                result_path = args.get(i).map(PathBuf::from);
            }
            "--registry" => {
                i += 1;
                registry_arg = args.get(i).map(PathBuf::from);
            }
            "--root" => {
                i += 1;
                root_arg = args.get(i).map(PathBuf::from);
            }
            "--json" => as_json = true,
            arg if !arg.starts_with('-') && record.is_none() => {
                record = Some(arg.to_owned());
            }
            other => {
                let _ = writeln!(stderr, "pilots append-result: unknown option `{other}`");
                return Err(3);
            }
        }
        i += 1;
    }

    let Some(record_id) = record else {
        let _ = writeln!(stderr, "pilots append-result: missing <record>");
        return Err(3);
    };
    let Some(res_file) = result_path else {
        let _ = writeln!(
            stderr,
            "pilots append-result: missing `--result <file.json>`"
        );
        return Err(3);
    };
    let json_bytes = match fs::read(&res_file) {
        Ok(b) => b,
        Err(e) => {
            let _ = writeln!(
                stderr,
                "pilots append-result: read `{}` failed: {e}",
                res_file.display()
            );
            return Err(101);
        }
    };

    let root = root_arg.unwrap_or_else(workspace_root);
    let (mut reg, reg_path, receipt_root) =
        match load_register_from_path_or_root(registry_arg.as_deref(), &root) {
            Ok(v) => v,
            Err(e) => {
                let _ = writeln!(stderr, "{e}");
                return Err(101);
            }
        };

    let outcome =
        match append_plan_time_result(&mut reg, &record_id, &json_bytes, &root, &receipt_root) {
            Ok(o) => o,
            Err(e) => {
                let _ = writeln!(stderr, "{e}");
                return Err(101);
            }
        };

    if let Err(e) = fs::write(&reg_path, reg.to_canonical_toml()) {
        let _ = writeln!(
            stderr,
            "pilots append-result: write `{}` failed: {e}",
            reg_path.display()
        );
        return Err(101);
    }

    if as_json {
        emit_canon(stdout, &outcome)?;
    } else if outcome.mismatches.is_empty() && outcome.missing_expected.is_empty() {
        match &outcome.note {
            Some(note) => {
                let _ = writeln!(stdout, "{} ({note})", outcome.derived_status.as_str());
            }
            None => {
                let _ = writeln!(stdout, "{}", outcome.derived_status.as_str());
            }
        }
    } else {
        let _ = writeln!(
            stdout,
            "{} ({})",
            outcome.derived_status.as_str(),
            outcome.mismatches.join("; ")
        );
    }
    Ok(())
}

fn cli_rerun_status<W1: Write, W2: Write>(
    args: &[String],
    stdout: &mut W1,
    stderr: &mut W2,
) -> Result<(), u8> {
    let mut id: Option<String> = None;
    let mut registry_arg: Option<PathBuf> = None;
    let mut root_arg: Option<PathBuf> = None;
    let mut as_json = false;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => as_json = true,
            "--registry" => {
                i += 1;
                registry_arg = args.get(i).map(PathBuf::from);
            }
            "--root" => {
                i += 1;
                root_arg = args.get(i).map(PathBuf::from);
            }
            arg if !arg.starts_with('-') && id.is_none() => {
                id = Some(arg.to_owned());
            }
            other => {
                let _ = writeln!(stderr, "pilots rerun-status: unknown option `{other}`");
                return Err(3);
            }
        }
        i += 1;
    }

    let Some(query_id) = id else {
        let _ = writeln!(stderr, "pilots rerun-status: missing <record|SRC-CHK-nn>");
        return Err(3);
    };

    let root = root_arg.unwrap_or_else(workspace_root);
    let (reg, _, receipt_root) =
        match load_register_from_path_or_root(registry_arg.as_deref(), &root) {
            Ok(v) => v,
            Err(e) => {
                let _ = writeln!(stderr, "{e}");
                return Err(101);
            }
        };

    let Some(query) = query_rerun_status_in(&reg, &query_id, Some(&receipt_root), None) else {
        let _ = writeln!(
            stderr,
            "{}",
            HarnessReason::PlanTimeRecordUnknown.format_failure_line(&format!(
                "`{query_id}` is neither a registered pilot record nor a SRC-CHK-nn source id"
            ))
        );
        return Err(3);
    };

    if as_json {
        emit_canon(stdout, &query)?;
    } else {
        let _ = writeln!(
            stdout,
            "{} status={} results={} cited_revision_run={}",
            query.query,
            query.status.as_str(),
            query.results,
            query.cited_revision_run
        );
    }
    Ok(())
}

fn cli_plan_time_report<W1: Write, W2: Write>(
    args: &[String],
    stdout: &mut W1,
    stderr: &mut W2,
) -> Result<(), u8> {
    let mut check_complete = false;
    let mut require_all_rerun = false;
    let mut check_cross = false;
    let mut as_json = false;
    let mut registry_arg: Option<PathBuf> = None;
    let mut root_arg: Option<PathBuf> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--check-complete" => check_complete = true,
            "--require-all-rerun" => require_all_rerun = true,
            "--cross" => check_cross = true,
            "--json" => as_json = true,
            "--registry" => {
                i += 1;
                registry_arg = args.get(i).map(PathBuf::from);
            }
            "--root" => {
                i += 1;
                root_arg = args.get(i).map(PathBuf::from);
            }
            other => {
                let _ = writeln!(stderr, "pilots plan-time-report: unknown option `{other}`");
                return Err(3);
            }
        }
        i += 1;
    }

    let root = root_arg.unwrap_or_else(workspace_root);
    let (reg, _, _) = match load_register_from_path_or_root(registry_arg.as_deref(), &root) {
        Ok(v) => v,
        Err(e) => {
            let _ = writeln!(stderr, "{e}");
            return Err(101);
        }
    };

    let mut report = match check_plan_time_ledger(&reg, &root, require_all_rerun) {
        Ok(r) => r,
        Err(e) => {
            let _ = writeln!(stderr, "{e}");
            return Err(101);
        }
    };

    if check_cross || check_complete {
        match check_ledger_and_sources_agree(&reg, &root) {
            Ok(mismatches) => {
                for mm in mismatches {
                    report.findings.push(PlanTimeFinding {
                        record_id: Some(mm.record_id.clone()),
                        reason: None,
                        rule: mm.rule.clone(),
                        detail: mm.to_string(),
                    });
                }
            }
            Err(e) => {
                let _ = writeln!(stderr, "{e}");
                return Err(101);
            }
        }
    }

    if as_json {
        emit_canon(stdout, &report)?;
    } else {
        let _ = write!(stdout, "{}", render_plan_time_report(&report));
    }

    if (check_complete || require_all_rerun || check_cross) && !report.is_ok() {
        for fnd in &report.findings {
            let _ = writeln!(stderr, "{fnd}");
        }
        return Err(101);
    }
    Ok(())
}

fn cli_stance_json<W1: Write, W2: Write>(
    args: &[String],
    stdout: &mut W1,
    stderr: &mut W2,
) -> Result<(), u8> {
    if !args.is_empty() {
        let _ = writeln!(stderr, "pilots stance-json: unexpected arguments");
        return Err(3);
    }
    let rep = stance::run_stance_pilot();
    let _ = write!(stdout, "{}", stance::render_p01_json(&rep));
    Ok(())
}

/// `pilots augur-sill --result <file.json> [--registry <path>] [--root <dir>]` (BD-043):
/// derive the sill counts from a result document's 156 pairs and compare them with the
/// expected values of `PILOT-PT-16`. Prints `reproduced` or `differs (<first difference>)`
/// after the counts; exits non-zero only on a harness error. A build with the feature
/// `cx-283` carries the plant `BD-043:cx-283`.
fn cli_augur_sill<W1: Write, W2: Write>(
    args: &[String],
    stdout: &mut W1,
    stderr: &mut W2,
) -> Result<(), u8> {
    let mut result_file: Option<PathBuf> = None;
    let mut registry_arg: Option<PathBuf> = None;
    let mut root_arg: Option<PathBuf> = None;
    let mut i = 0usize;
    while i < args.len() {
        let slot = match args[i].as_str() {
            "--result" => &mut result_file,
            "--registry" => &mut registry_arg,
            "--root" => &mut root_arg,
            other => {
                let _ = writeln!(stderr, "pilots augur-sill: unknown option `{other}`");
                return Err(3);
            }
        };
        i += 1;
        *slot = args.get(i).map(PathBuf::from);
        i += 1;
    }
    let Some(result_file) = result_file else {
        let _ = writeln!(stderr, "pilots augur-sill: missing --result <file.json>");
        return Err(3);
    };
    let bytes = match fs::read(&result_file) {
        Ok(b) => b,
        Err(e) => {
            let _ = writeln!(
                stderr,
                "pilots augur-sill: read `{}` failed: {e}",
                result_file.display()
            );
            return Err(101);
        }
    };
    let pairs = match augur::parse_sill_pairs(&bytes) {
        Ok(p) => p,
        Err(e) => {
            let _ = writeln!(stderr, "pilots augur-sill: {e}");
            return Err(101);
        }
    };
    let root = root_arg.unwrap_or_else(workspace_root);
    let reg = match load_register_from_path_or_root(registry_arg.as_deref(), &root) {
        Ok((reg, _, _)) => reg,
        Err(e) => {
            let _ = writeln!(stderr, "{e}");
            return Err(101);
        }
    };
    let Some(rec) = reg.get(augur::SILL_RECORD) else {
        let _ = writeln!(
            stderr,
            "pilots augur-sill: no record `{}`",
            augur::SILL_RECORD
        );
        return Err(101);
    };
    let counts = augur::sill_counts(&pairs);
    let _ = writeln!(
        stdout,
        "cases={} pass_both={} fail_both={} agree={} static_rejections_succeed={} static_admissions_fail={} plant_cx_283={}",
        counts.total,
        counts.pass_both,
        counts.fail_both,
        counts.agree,
        counts.rejected_succeed,
        counts.admitted_fail,
        augur::cx_283_planted()
    );
    match augur::compare_sill(&counts, &rec.expected) {
        Ok(()) if counts.identity_holds() => {
            let _ = writeln!(stdout, "reproduced");
        }
        Ok(()) => {
            let _ = writeln!(stdout, "differs (the four classes do not sum to the cases)");
        }
        Err(diff) => {
            let _ = writeln!(stdout, "differs ({diff})");
        }
    }
    Ok(())
}

fn cli_stance_check<W1: Write, W2: Write>(
    args: &[String],
    stdout: &mut W1,
    stderr: &mut W2,
) -> Result<(), u8> {
    let mut plant: Option<String> = None;
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--plant" => {
                i += 1;
                plant = args.get(i).cloned();
            }
            other => {
                let _ = writeln!(stderr, "pilots stance-check: unknown option `{other}`");
                return Err(3);
            }
        }
        i += 1;
    }

    let rep = stance::run_stance_pilot();
    match plant.as_deref() {
        None => {
            if rep.exact_mismatches != 0
                || rep.designs != 2_304
                || rep.robust_feasible_designs != 114
                || rep.states != 11_520
                || rep.feasible_states_primal_verified != 2_254
                || rep.weak_false_approvals != 1_596
            {
                let _ = writeln!(
                    stderr,
                    "stance-check failed: designs={} covering={} states={} feasible={} mismatches={} weak_false={}",
                    rep.designs,
                    rep.robust_feasible_designs,
                    rep.states,
                    rep.feasible_states_primal_verified,
                    rep.exact_mismatches,
                    rep.weak_false_approvals
                );
                return Err(101);
            }
            let _ = writeln!(
                stdout,
                "ok designs={} covering={} states={} feasible={} exact_mismatches={} weak_false_approvals={} half_width={} passive_excess_n={}",
                rep.designs,
                rep.robust_feasible_designs,
                rep.states,
                rep.feasible_states_primal_verified,
                rep.exact_mismatches,
                rep.weak_false_approvals,
                rep.exact_minimum_halftrack_m,
                rep.passive_spring_excess_n
            );
            Ok(())
        }
        Some("weak-screen") => {
            // Substitute the weak screen for the exact classifier and fail with the disagreement count.
            let cex = &rep.weak_counterexample;
            let _ = writeln!(
                stderr,
                "weak-screen: classifier disagreed on {} bodies; first counterexample u={} v={} caps=[{},{},{},{}] at ({},{},{}) has conflicting t_lo={} > t_hi={}",
                rep.weak_false_approvals,
                cex.design.u,
                cex.design.v,
                cex.design.capacities[0],
                cex.design.capacities[1],
                cex.design.capacities[2],
                cex.design.capacities[3],
                cex.wrench.weight,
                cex.wrench.px,
                cex.wrench.py,
                cex.t_lo,
                cex.t_hi,
            );
            Err(101)
        }
        Some("passive-authority") => {
            let design = stance::StanceDesign::from_ints(3, 4, [160, 160, 160, 160]);
            let wrench = stance::StanceWrench::from_ints(400, 60, 30);
            match stance::verify_authority_inclusion(
                &design,
                &wrench,
                stance::AuthorityModel::IndependentCommanded,
                stance::AuthorityModel::PassiveEqualSprings,
            ) {
                Ok(_) => {
                    let _ = writeln!(
                        stdout,
                        "UNEXPECTED PASS: active certificate accepted for passive suspension"
                    );
                    Ok(())
                }
                Err(err) => {
                    let passive = stance::passive_spring_forces(&design, &wrench);
                    let _ = writeln!(
                        stderr,
                        "passive-authority: rejected ({err}); passive equal-spring forces=[{},{},{},{}] exceed 160 N by {} N",
                        passive[0], passive[1], passive[2], passive[3], rep.passive_spring_excess_n
                    );
                    Err(101)
                }
            }
        }
        Some(other) => {
            let _ = writeln!(stderr, "pilots stance-check: unknown plant `{other}`");
            Err(3)
        }
    }
}

fn emit_canon<W: Write>(stdout: &mut W, value: &impl Canonical) -> Result<(), u8> {
    let bytes = to_canonical(value).map_err(|_| 101u8)?;
    let _ = writeln!(stdout, "{}", bytes.as_str());
    Ok(())
}

// ---- Canonical JSON serializers (`frob_core::canon`) ----

struct SetStatusJson<'a> {
    id: &'a str,
    status: &'a str,
    written: bool,
}

impl Canonical for SetStatusJson<'_> {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("id", self.id)?;
            o.bool("ok", true)?;
            o.str("status", self.status)?;
            o.bool("written", self.written)?;
            Ok(())
        })
    }
}

struct StatusCountsJson<'a>(&'a StatusCounts);

impl Canonical for StatusCountsJson<'_> {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        let c = self.0;
        w.object(|o| {
            o.int53("differs", c.differs as i64)?;
            o.int53("falsifier_holds", c.falsifier_holds as i64)?;
            o.int53("falsifier_rejected", c.falsifier_rejected as i64)?;
            o.int53("inconclusive", c.inconclusive as i64)?;
            o.int53("registered", c.registered as i64)?;
            o.int53("reproduced", c.reproduced as i64)?;
            o.int53("running", c.running as i64)?;
            o.int53("total", c.total() as i64)?;
            o.int53("void", c.void as i64)?;
            o.int53("withdrawn", c.withdrawn as i64)?;
            Ok(())
        })
    }
}

struct MechanismFundingJson<'a>(&'a MechanismFunding);

impl Canonical for MechanismFundingJson<'_> {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        let m = self.0;
        w.object(|o| {
            match &m.verdict {
                MechanismVerdict::Fundable {
                    provisional,
                    queued_for_referee,
                    supports_gate,
                    note,
                } => {
                    o.str("detail", "")?;
                    o.null("fallback")?;
                    o.bool("fundable", true)?;
                    o.null("kill_gate")?;
                    o.str("mechanism", &m.mechanism)?;
                    match note {
                        Some(n) => o.str("note", n)?,
                        None => o.null("note")?,
                    }
                    o.array("pilot_ids", |a| {
                        for pid in &m.pilot_ids {
                            a.push_str(pid);
                        }
                        Ok(())
                    })?;
                    o.bool("provisional", *provisional)?;
                    o.bool("queued_for_referee", *queued_for_referee)?;
                    o.null("reason")?;
                    o.bool("supports_gate", *supports_gate)?;
                }
                MechanismVerdict::Blocked {
                    reason,
                    fallback,
                    kill_gate,
                    detail,
                } => {
                    o.str("detail", detail)?;
                    match fallback {
                        Some(fb) => o.str("fallback", fb)?,
                        None => o.null("fallback")?,
                    }
                    o.bool("fundable", false)?;
                    match kill_gate {
                        Some(kg) => o.str("kill_gate", kg)?,
                        None => o.null("kill_gate")?,
                    }
                    o.str("mechanism", &m.mechanism)?;
                    o.null("note")?;
                    o.array("pilot_ids", |a| {
                        for pid in &m.pilot_ids {
                            a.push_str(pid);
                        }
                        Ok(())
                    })?;
                    o.bool("provisional", false)?;
                    o.bool("queued_for_referee", false)?;
                    o.str("reason", reason.as_str())?;
                    o.bool("supports_gate", false)?;
                }
            }
            Ok(())
        })
    }
}

struct PackageFundingJson<'a>(&'a PackageFunding);

impl Canonical for PackageFundingJson<'_> {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        let p = self.0;
        w.object(|o| {
            o.array("mechanisms", |a| {
                for m in &p.mechanisms {
                    a.push_term(&MechanismFundingJson(m))?;
                }
                Ok(())
            })?;
            o.str("status", p.status.as_str())?;
            o.str("work_package", &p.work_package)?;
            Ok(())
        })
    }
}

struct AllPackagesJson<'a>(&'a AllPackagesFunding);

impl Canonical for AllPackagesJson<'_> {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        let r = self.0;
        w.object(|o| {
            o.object("counts", |co| {
                co.int53("fundable", r.fundable_count as i64)?;
                co.int53("partial", r.partial_count as i64)?;
                co.int53("refused", r.refused_count as i64)?;
                co.int53("total", r.packages.len() as i64)?;
                Ok(())
            })?;
            o.object("moonshots_running_by_milestone", |mo| {
                for (ms, cnt) in &r.moonshots_running_by_milestone {
                    mo.int53(ms, *cnt as i64)?;
                }
                Ok(())
            })?;
            o.array("packages", |a| {
                for pkg in &r.packages {
                    a.push_term(&PackageFundingJson(pkg))?;
                }
                Ok(())
            })?;
            o.str("schema", "frob.gauntlet.pilot.funding/1")?;
            o.member_term("status_counts", &StatusCountsJson(&r.status_counts))?;
            Ok(())
        })
    }
}

struct BeadFundingJson<'a>(&'a BeadFunding);

impl Canonical for BeadFundingJson<'_> {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        let b = self.0;
        w.object(|o| {
            o.str("bead", &b.bead)?;
            o.str("detail", &b.detail)?;
            match &b.fallback {
                Some(fb) => o.str("fallback", fb)?,
                None => o.null("fallback")?,
            }
            o.bool("fundable", b.fundable)?;
            match &b.kill_gate {
                Some(kg) => o.str("kill_gate", kg)?,
                None => o.null("kill_gate")?,
            }
            o.array("mechanisms", |a| {
                for m in &b.mechanisms {
                    a.push_term(&MechanismFundingJson(m))?;
                }
                Ok(())
            })?;
            match &b.note {
                Some(n) => o.str("note", n)?,
                None => o.null("note")?,
            }
            o.bool("provisional", b.provisional)?;
            o.bool("queued_for_referee", b.queued_for_referee)?;
            match b.reason {
                Some(r) => o.str("reason", r.as_str())?,
                None => o.null("reason")?,
            }
            match &b.work_package {
                Some(wp) => o.str("work_package", wp)?,
                None => o.null("work_package")?,
            }
            Ok(())
        })
    }
}

struct CompletenessJson<'a>(&'a CompletenessReport);

impl Canonical for CompletenessJson<'_> {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        let c = self.0;
        w.object(|o| {
            o.array("missing", |a| {
                for m in &c.missing {
                    a.push_object(|mo| {
                        mo.str("mechanism", &m.mechanism)?;
                        mo.str("source", &m.source)?;
                        mo.str("tier", m.tier.as_str())?;
                        match &m.work_package {
                            Some(wp) => mo.str("work_package", wp)?,
                            None => mo.null("work_package")?,
                        }
                        Ok(())
                    })?;
                }
                Ok(())
            })?;
            o.bool("ok", c.is_ok())?;
            o.array("seed_unregistered", |a| {
                for s in &c.seed_unregistered {
                    a.push_object(|so| {
                        match &s.falsifier_threshold {
                            Some(t) => so.str("falsifier_threshold", t)?,
                            None => so.null("falsifier_threshold")?,
                        }
                        so.str("identifier", &s.identifier)?;
                        so.str("kill_gate", &s.kill_gate)?;
                        so.str("mechanism", &s.mechanism)?;
                        match &s.pilot {
                            Some(p) => so.str("pilot", p)?,
                            None => so.null("pilot")?,
                        }
                        Ok(())
                    })?;
                }
                Ok(())
            })?;
            o.array("warnings", |a| {
                for warn in &c.warnings {
                    a.push_object(|wo| {
                        wo.str("mechanism", &warn.mechanism)?;
                        wo.array("other_mechanisms", |oa| {
                            for om in &warn.other_mechanisms {
                                oa.push_str(om);
                            }
                            Ok(())
                        })?;
                        wo.str("pilot_bead", &warn.pilot_bead)?;
                        wo.str("pilot_id", &warn.pilot_id)?;
                        wo.str("work_package", &warn.work_package)?;
                        Ok(())
                    })?;
                }
                Ok(())
            })?;
            Ok(())
        })
    }
}
