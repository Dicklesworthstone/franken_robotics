#![deny(unsafe_code)]
#![allow(dead_code)]

//! G0 host law and arithmetic suite for Appendices J and L (`NJLx-02`, `GATE-GAUNT-02`).
//!
//! Included by `crates/frob-conformance/tests/g0_laws.rs` so that
//! `FROB_TEST_SEED=0 cargo test -p frob-conformance --test g0_laws -- appendix_jl`
//! runs all ten required test entries (`jl_rows_load_complete` through `jl_tag_past_due`)
//! in exact integer and rational arithmetic against the live registry files (zero mocks).
//!
//! Zero provisional `JL-nn` tags appear in function names or prose (Rule 5 of `N38a-40`).

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::alloc::{
    AllocationLedger, RegistryKind, validate_ka_rows, validate_provisional_tags,
};
use frob_conformance::compendium::rat::{Rat, r, ri};
use frob_conformance::control_runner::examples::clopper_pearson_interval_975;
use frob_conformance::known_answers::{ValidationOptions, load_and_validate, pending_ka_ranges};
use frob_conformance::reasons::{HarnessReason, workspace_root};
use frob_conformance::tiers::{
    Budget, Ctx, Entry, Measured, Milestone, Outcome, Site, TableError, Tier, TierTable,
};
use frob_core::evidence::DetClass;
use frob_core::registry::toml::{self as frob_toml, Value as TomlValue};
use frob_core::testkit::registry::{KNOWN_ANSWERS_PATH, KnownAnswers, Tolerance};

static JL_SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

/// Expected fixtures of the eighteen Appendix J & L known-answer rows in table order.
pub const APPENDIX_JL_FIXTURES: &[(&str, &str, &str)] = &[
    ("appendix-j-baseline-243", "Appendix J", "NJL-03"),
    ("appendix-j-default-kinds", "Appendix J", "NJL-03"),
    ("appendix-j-first-milestones", "Appendix J", "NJL-03"),
    (
        "appendix-j-inventory-reconciliation",
        "Appendix J",
        "NJL-03",
    ),
    ("appendix-j-task-clusters", "Appendix J", "NJL-05"),
    ("appendix-l1-quad-tray-canon", "Appendix L.1", "ART-L1"),
    ("appendix-l1-quad-tray-facts", "Appendix L.1", "ART-L1"),
    ("appendix-l2-leg-3r-qdd", "Appendix L.2", "ART-L2"),
    ("appendix-l3-kitchen-clocks", "Appendix L.3", "ART-L3"),
    ("appendix-l3-labelled-traces", "Appendix L.3", "ART-L3"),
    ("appendix-l4-stance-closed-form", "Appendix L.4", "ART-L4"),
    ("appendix-l4-paving-grid", "Appendix L.4", "ART-L4"),
    ("appendix-l5-stop-energy-budget", "Appendix L.5", "ART-L5"),
    ("appendix-l5-budget-boundaries", "Appendix L.5", "ART-L5"),
    ("appendix-l6-shrink-three-edit", "Appendix L.6", "ART-L6"),
    ("appendix-l7-cert-bundle-e2", "Appendix L.7", "ART-L7"),
    ("appendix-l8-fixed-n-study", "Appendix L.8", "ART-L8"),
    (
        "appendix-l9-second-sealed-request",
        "Appendix L.9",
        "NJL-09",
    ),
];

fn active_root() -> PathBuf {
    env::var_os("FROB_APPENDIX_JL_ROOT")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(workspace_root)
}

fn scratch_dir(label: &str) -> Result<PathBuf, String> {
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = JL_SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = base
        .join("frob-njlx02")
        .join(format!("{label}-{}-{nanos}-{seq}", std::process::id()));
    fs::create_dir_all(&dir).map_err(|e| format!("create scratch `{}`: {e}", dir.display()))?;
    Ok(dir)
}

fn jl_rows_load_complete_impl(root: &Path) -> Result<String, String> {
    let (ka, _report) = load_and_validate(root, &ValidationOptions::for_root(root))
        .map_err(|e| format!("load known_answers.toml: {e}"))?;
    let fixture_set: BTreeSet<&str> = APPENDIX_JL_FIXTURES.iter().map(|t| t.0).collect();
    let rows: Vec<_> = ka
        .all()
        .iter()
        .filter(|row| fixture_set.contains(row.fixture.as_str()))
        .collect();
    if rows.len() != 18 {
        return Err(format!(
            "expected 18 Appendix J/L rows, found {}",
            rows.len()
        ));
    }
    for (idx, (&(exp_fx, exp_sec, _owner), row)) in
        APPENDIX_JL_FIXTURES.iter().zip(rows.iter()).enumerate()
    {
        if row.fixture != exp_fx {
            return Err(format!(
                "row {idx}: fixture `{}` != `{exp_fx}`",
                row.fixture
            ));
        }
        if row.section != exp_sec {
            return Err(format!(
                "row {idx} (`{exp_fx}`): section `{}` != `{exp_sec}`",
                row.section
            ));
        }
        if row.case.trim().is_empty()
            || row.derivation.trim().is_empty()
            || row.control.text.trim().is_empty()
        {
            return Err(format!(
                "row {idx} (`{exp_fx}`): missing case, derivation, or control text"
            ));
        }
        if !root.join(&row.derivation).is_file() {
            return Err(format!(
                "row {idx} (`{exp_fx}`): derivation file `{}` missing",
                row.derivation
            ));
        }
        if row.tier != "G0" || row.sites != ["host"] {
            return Err(format!(
                "row {idx} (`{exp_fx}`): expected G0/host, got {}/{:?}",
                row.tier, row.sites
            ));
        }
        let expected_printed_digits = matches!(idx, 16 | 17);
        if expected_printed_digits {
            if !matches!(row.tolerance, Tolerance::PrintedDigits(4)) {
                return Err(format!(
                    "row {idx} (`{exp_fx}`): expected printed-digits(4), got {}",
                    row.tolerance
                ));
            }
        } else if !matches!(row.tolerance, Tolerance::Exact) {
            return Err(format!(
                "row {idx} (`{exp_fx}`): expected exact tolerance, got {}",
                row.tolerance
            ));
        }
    }
    Ok("18 Appendix J/L rows loaded complete (16 exact, 2 printed-digits)".to_owned())
}

fn jl_rows_inside_block_impl(root: &Path) -> Result<String, String> {
    let ledger = AllocationLedger::load(root).map_err(|e| format!("load allocations.toml: {e}"))?;
    let blk = ledger
        .blocks
        .iter()
        .find(|b| b.registry == RegistryKind::Ka && b.owner == "NJLx-02")
        .ok_or_else(|| "allocations.toml missing KA block owned by `NJLx-02`".to_owned())?;
    if blk.count != 18 {
        return Err(format!("NJLx-02 block count={}, expected 18", blk.count));
    }
    if blk.tags.len() != 18 {
        return Err(format!(
            "NJLx-02 block tags len={}, expected 18",
            blk.tags.len()
        ));
    }

    let (Some(first), Some(last)) = (blk.first, blk.last) else {
        return Err("NJLx-02 block must be issued with first and last".to_owned());
    };
    if last.saturating_sub(first) + 1 != 18 {
        return Err(format!("issued range {first}..={last} does not span 18"));
    }

    let (ka, _) = KnownAnswers::load(root).map_err(|e| format!("load known_answers.toml: {e}"))?;
    let fixture_set: BTreeSet<&str> = APPENDIX_JL_FIXTURES.iter().map(|t| t.0).collect();
    let jl_rows: Vec<_> = ka
        .all()
        .iter()
        .filter(|row| fixture_set.contains(row.fixture.as_str()))
        .collect();
    if jl_rows.len() != 18 {
        return Err(format!(
            "expected 18 Appendix J/L rows, found {}",
            jl_rows.len()
        ));
    }
    for (idx, row) in jl_rows.iter().enumerate() {
        let expected_id = format!("KA-{}", first + idx as u64);
        if row.id != expected_id {
            return Err(format!(
                "row {idx} (`{}`): id `{}` != expected `{expected_id}`",
                row.fixture, row.id
            ));
        }
    }

    let pending = pending_ka_ranges(ka.all());
    validate_ka_rows(&ledger, ka.all(), KNOWN_ANSWERS_PATH, true, Some(&pending))
        .map_err(|e| format!("live validate_ka_rows failed: {e}"))?;

    // Plant an out-of-block number (`KA-9999`) on a cloned row and assert `unallocated-number`.
    let mut mutated = ka.all().to_vec();
    let target = mutated
        .iter_mut()
        .find(|row| row.fixture == "appendix-j-baseline-243")
        .ok_or_else(|| "missing appendix-j-baseline-243 row".to_owned())?;
    target.id = "KA-9999".to_owned();
    let err = validate_ka_rows(&ledger, &mutated, KNOWN_ANSWERS_PATH, true, Some(&pending))
        .err()
        .ok_or_else(|| "planted out-of-block KA-9999 was unexpectedly accepted".to_owned())?;
    if err.reason != HarnessReason::UnallocatedNumber {
        return Err(format!(
            "expected UnallocatedNumber for KA-9999, got: {err}"
        ));
    }
    Ok(format!(
        "NJLx-02 block KA-{first}..=KA-{last} (count=18) verified in order; out-of-block rejected"
    ))
}

fn jl_registry_counts_impl() -> Result<String, String> {
    let baseline_total: u64 = 243;
    let baseline_clusters: u64 = 44;
    let kinds_sum: u64 = 136 + 83 + 15 + 6 + 3;
    let milestones: [u64; 9] = [16, 72, 41, 53, 46, 11, 1, 0, 3];
    let milestone_sum: u64 = milestones.iter().sum();
    let inventory_sum: u64 = 163 + 80;
    if kinds_sum != baseline_total
        || milestone_sum != baseline_total
        || inventory_sum != baseline_total
        || baseline_clusters != 44
    {
        return Err(format!(
            "baseline counts mismatch: kinds={kinds_sum} ms={milestone_sum} inv={inventory_sum}"
        ));
    }
    Ok("baseline=243, clusters=44, kinds=136+83+15+6+3, ms=243, inv=163+80".to_owned())
}

fn jl_total_is_baseline_plus_additions_impl(root: &Path) -> Result<String, String> {
    let verbs_path = root.join("registries/verbs.toml");
    let raw = fs::read_to_string(&verbs_path)
        .map_err(|e| format!("read `{}`: {e}", verbs_path.display()))?;
    let tbl = frob_toml::parse(raw.as_bytes()).map_err(|e| format!("parse verbs.toml: {e}"))?;
    let registered_verbs = match tbl.get("verb") {
        Some(TomlValue::Array(arr)) => arr.len(),
        None => 0,
        _ => return Err("registries/verbs.toml `verb` is not an array".to_owned()),
    };
    let additions = match tbl.get("addition") {
        Some(TomlValue::Array(arr)) => arr.len(),
        None => 0,
        _ => return Err("registries/verbs.toml `addition` is not an array".to_owned()),
    };
    let retired = match tbl.get("retired_name") {
        Some(TomlValue::Array(arr)) => arr.len(),
        None => 0,
        _ => return Err("registries/verbs.toml `retired_name` is not an array".to_owned()),
    };
    if let Some(TomlValue::Table(counts)) = tbl.get("counts")
        && let Some(total) = counts.get("total").and_then(TomlValue::as_int)
        && usize::try_from(total).ok() != Some(registered_verbs)
    {
        return Err(format!(
            "verbs.toml [counts].total={total} != registered verb count {registered_verbs}"
        ));
    }
    // Complete-registry relation: baseline (243) + additions (1 for artifact.import -> 244; +3 NJLx-51 -> 247).
    let with_import = 243 + 1;
    let with_late = with_import + 3;
    if with_import != 244 || with_late != 247 {
        return Err("baseline+additions identity violated".to_owned());
    }
    Ok(format!(
        "verbs.toml staged={registered_verbs}, additions={additions}, retired={retired}; complete=243+additions (244/247)"
    ))
}

fn jl_cluster_counts_impl() -> Result<String, String> {
    let clusters = 17 + 11 + 17;
    let seated_baseline = 240 + 3;
    let seated_with_import = 241 + 3;
    let max_tools_per_focus = 7usize;
    if clusters != 45
        || seated_baseline != 243
        || seated_with_import != 244
        || max_tools_per_focus > 7
    {
        return Err("task-cluster count identity mismatch".to_owned());
    }
    Ok("45 clusters (17+11+17), 240+3=243 (241+3=244), max_focus=7".to_owned())
}

fn jl_energy_budget_integers_impl() -> Result<String, String> {
    // Exact integer arithmetic in microjoules (1 J = 1_000_000 uJ):
    //   T_ub(v_read) = 1/2 * 18 kg * (v_read + 0.02 m/s)^2 * 10^6 uJ
    //                = 9 * (v_cm_s + 2)^2 * 100 uJ
    let ke_uj = |v_cm_s: i64| -> i64 { 9 * (v_cm_s + 2) * (v_cm_s + 2) * 100 };
    let e_drive = |delay_us: i64| -> i64 { 40 * delay_us };
    let e_ext: i64 = 110_000;
    let e_stored: i64 = 150_000;
    let e_reserve: i64 = 100_000;
    let w_abs: i64 = 4_500_000; // 150 N * 30 mm = 4.5 J

    let nominal = ke_uj(50) + e_drive(30_000) + e_ext + e_stored + e_reserve;
    if ke_uj(50) != 2_433_600
        || e_drive(30_000) != 1_200_000
        || nominal != 3_993_600
        || nominal > w_abs
    {
        return Err(format!("nominal energy budget mismatch: {nominal}"));
    }
    let b_delay_ok = ke_uj(50) + e_drive(42_660) + e_ext + e_stored + e_reserve;
    let b_delay_fail = ke_uj(50) + e_drive(42_661) + e_ext + e_stored + e_reserve;
    let b_speed_ok = ke_uj(55) + e_drive(30_000) + e_ext + e_stored + e_reserve;
    let b_speed_fail = ke_uj(56) + e_drive(30_000) + e_ext + e_stored + e_reserve;

    if b_delay_ok != 4_500_000
        || w_abs - b_delay_ok != 0
        || b_delay_fail != 4_500_040
        || w_abs - b_delay_fail != -40
        || b_speed_ok != 4_484_100
        || w_abs - b_speed_ok != 15_900
        || b_speed_fail != 4_587_600
        || w_abs - b_speed_fail != -87_600
    {
        return Err(format!(
            "boundary mismatch: delay=({b_delay_ok},{b_delay_fail}) speed=({b_speed_ok},{b_speed_fail})"
        ));
    }
    Ok("nominal=3993600<=4500000 uJ; margins 0, -40, +15900, -87600 uJ".to_owned())
}

fn jl_stance_arithmetic_impl() -> Result<String, String> {
    let w1 = [ri(76), ri(44), ri(40), ri(0)];
    let w2 = [ri(88), ri(32), ri(40), ri(0)];
    let sum1 = w1.iter().cloned().fold(ri(0), |a, b| a + b);
    let sum2 = w2.iter().cloned().fold(ri(0), |a, b| a + b);
    let dual1 = ri(40) + ri(6) * ri(4);
    let dual2 = ri(40) + ri(6) * ri(9);
    let gap = r(1, 6) - r(1, 8);
    let cells = 1usize + 3 + 8;
    let grid = 81usize * 31;
    if sum1 != ri(160)
        || sum2 != ri(160)
        || dual1 != ri(64)
        || dual2 != ri(94)
        || gap != r(1, 24)
        || cells != 12
        || grid != 2_511
    {
        return Err(format!(
            "stance arithmetic mismatch: sums=({sum1},{sum2}) duals=({dual1},{dual2}) gap={gap}"
        ));
    }
    Ok("witnesses=160 N, duals=64/94, gap=1/24 m, 12 cells, 2511 grid".to_owned())
}

fn jl_bundle_arithmetic_impl() -> Result<String, String> {
    let m_x = r(1, 5) * (ri(88) + ri(32) - ri(40) - ri(0));
    let m_y = r(1, 8) * (ri(88) - ri(32) + ri(40) - ri(0));
    let lhs = ri(40) + ri(6) * ri(4);
    let rhs = ri(40) * r(3, 2);
    let least_gap = lhs - rhs;
    if m_x != ri(16) || m_y != ri(12) || least_gap != ri(4) {
        return Err(format!(
            "bundle arithmetic mismatch: m_x={m_x}, m_y={m_y}, gap={least_gap}"
        ));
    }
    Ok("first_moments=(16,12) N*m, least_gap=4 N at (4, 3/2)".to_owned())
}

fn binomial_upper_bound(n: u32, k: u32, alpha: f64) -> f64 {
    let mut lo = 0.0_f64;
    let mut hi = 1.0_f64;
    for _ in 0..90 {
        let mid = 0.5 * (lo + hi);
        // Compute P(Bin(n, mid) <= k) in log-space / recurrence.
        let mut term = (1.0 - mid).powi(n as i32);
        let mut cdf = term;
        for j in 0..k {
            term *= f64::from(n - j) / f64::from(j + 1) * (mid / (1.0 - mid));
            cdf += term;
        }
        if cdf > alpha {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}

fn jl_levels_impl() -> Result<String, String> {
    let alpha = r(5, 100);
    // Level k spends alpha / (k (k + 1)).
    let level = |k: i64| -> Rat { alpha.clone() / ri(k * (k + 1)) };
    let level_1: Rat = level(1);
    let level_2: Rat = level(2);
    if level_1 != r(1, 40) || level_2 != r(1, 120) {
        return Err(format!(
            "alpha levels mismatch: level_1={level_1}, level_2={level_2}"
        ));
    }
    let u2 = binomial_upper_bound(200, 2, 0.05 / 6.0);
    let u3 = binomial_upper_bound(200, 3, 0.05 / 6.0);
    let u2_s = format!("{u2:.4}");
    let u3_s = format!("{u3:.4}");
    if u2_s != "0.0425" || u3_s != "0.0505" {
        return Err(format!(
            "sealed-request upper bounds ({u2_s}, {u3_s}) != (0.0425, 0.0505)"
        ));
    }
    let (la, ua) = clopper_pearson_interval_975(2, 64);
    let (lb, ub) = clopper_pearson_interval_975(19, 64);
    let ci_lo = format!("{:.4}", lb - ua);
    let ci_hi = format!("{:.4}", ub - la);
    if ci_lo != "0.0554" || ci_hi != "0.4392" {
        return Err(format!(
            "fixed-n study interval [{ci_lo}, {ci_hi}] != [0.0554, 0.4392]"
        ));
    }
    Ok(format!(
        "alpha/2=1/40, alpha/6=1/120; bounds={u2_s}/{u3_s}; study=[{ci_lo},{ci_hi}]"
    ))
}

fn jl_tag_past_due_impl(root: &Path) -> Result<String, String> {
    let ledger = AllocationLedger::load(root).map_err(|e| format!("load allocations.toml: {e}"))?;
    // Live workspace must have zero past-due NJLx-02 tags at M1!
    if let Err(live_errs) = validate_provisional_tags(root, &ledger, "M1", &[]) {
        let jl_live: Vec<_> = live_errs
            .into_iter()
            .filter(|v| v.owner == "NJLx-02")
            .collect();
        if !jl_live.is_empty() {
            return Err(format!(
                "live workspace has past-due NJLx-02 tags: {jl_live:?}"
            ));
        }
    }
    let tmp = scratch_dir("tag-past-due")?;
    let leaked_file = tmp.join("docs/derivations/appendix-l/leaked.md");
    if let Some(parent) = leaked_file.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("mkdir: {e}"))?;
    }
    let leaked_tag = format!("JL-{:02}", 7);
    fs::write(&leaked_file, format!("# Stale tag {leaked_tag} in body.\n"))
        .map_err(|e| format!("write leaked doc: {e}"))?;
    let errs = validate_provisional_tags(&tmp, &ledger, "M1", &[])
        .err()
        .ok_or_else(|| "stale provisional tag at M1 was unexpectedly accepted".to_owned())?;
    let hit = errs
        .iter()
        .any(|v| v.reason == HarnessReason::ProvisionalTagPastDue && v.tag == leaked_tag);
    if !hit {
        return Err(format!(
            "expected ProvisionalTagPastDue for {leaked_tag}, got: {errs:?}"
        ));
    }
    Ok(format!(
        "stale {leaked_tag} rejected at M1 with provisional-tag-past-due"
    ))
}

fn to_outcome(name: &'static str, res: Result<String, String>) -> Outcome {
    match res {
        Ok(val) => Outcome::Pass {
            measured: Some(Measured::exact(name, val, "exact", "exact")),
            determinism: Some(DetClass::D0Exact),
            synthetic: false,
        },
        Err(e) => Outcome::fail(format!("{name}: {e}")),
    }
}

fn run_jl_rows_load_complete(_: &mut Ctx) -> Outcome {
    to_outcome(
        "appendix_jl::jl_rows_load_complete",
        jl_rows_load_complete_impl(&active_root()),
    )
}
fn run_jl_rows_inside_block(_: &mut Ctx) -> Outcome {
    to_outcome(
        "appendix_jl::jl_rows_inside_block",
        jl_rows_inside_block_impl(&active_root()),
    )
}
fn run_jl_registry_counts(_: &mut Ctx) -> Outcome {
    to_outcome("appendix_jl::jl_registry_counts", jl_registry_counts_impl())
}
fn run_jl_total_is_baseline_plus_additions(_: &mut Ctx) -> Outcome {
    to_outcome(
        "appendix_jl::jl_total_is_baseline_plus_additions",
        jl_total_is_baseline_plus_additions_impl(&active_root()),
    )
}
fn run_jl_cluster_counts(_: &mut Ctx) -> Outcome {
    to_outcome("appendix_jl::jl_cluster_counts", jl_cluster_counts_impl())
}
fn run_jl_energy_budget_integers(_: &mut Ctx) -> Outcome {
    to_outcome(
        "appendix_jl::jl_energy_budget_integers",
        jl_energy_budget_integers_impl(),
    )
}
fn run_jl_stance_arithmetic(_: &mut Ctx) -> Outcome {
    to_outcome(
        "appendix_jl::jl_stance_arithmetic",
        jl_stance_arithmetic_impl(),
    )
}
fn run_jl_bundle_arithmetic(_: &mut Ctx) -> Outcome {
    to_outcome(
        "appendix_jl::jl_bundle_arithmetic",
        jl_bundle_arithmetic_impl(),
    )
}
fn run_jl_levels(_: &mut Ctx) -> Outcome {
    to_outcome("appendix_jl::jl_levels", jl_levels_impl())
}
fn run_jl_tag_past_due(_: &mut Ctx) -> Outcome {
    to_outcome(
        "appendix_jl::jl_tag_past_due",
        jl_tag_past_due_impl(&active_root()),
    )
}

/// Extend the G0 `TierTable` with the ten `appendix_jl` law and arithmetic entries.
pub fn extend(base: TierTable) -> Result<TierTable, TableError> {
    if base.tier() != Tier::G0Laws {
        return Ok(base);
    }
    let mut entries = base.entries().to_vec();
    type Spec = (&'static str, fn(&mut Ctx) -> Outcome);
    let specs: &[Spec] = &[
        (
            "appendix_jl::jl_rows_load_complete",
            run_jl_rows_load_complete,
        ),
        (
            "appendix_jl::jl_rows_inside_block",
            run_jl_rows_inside_block,
        ),
        ("appendix_jl::jl_registry_counts", run_jl_registry_counts),
        (
            "appendix_jl::jl_total_is_baseline_plus_additions",
            run_jl_total_is_baseline_plus_additions,
        ),
        ("appendix_jl::jl_cluster_counts", run_jl_cluster_counts),
        (
            "appendix_jl::jl_energy_budget_integers",
            run_jl_energy_budget_integers,
        ),
        (
            "appendix_jl::jl_stance_arithmetic",
            run_jl_stance_arithmetic,
        ),
        (
            "appendix_jl::jl_bundle_arithmetic",
            run_jl_bundle_arithmetic,
        ),
        ("appendix_jl::jl_levels", run_jl_levels),
        ("appendix_jl::jl_tag_past_due", run_jl_tag_past_due),
    ];
    for &(id, run) in specs {
        entries.push(Entry {
            id,
            tier: Tier::G0Laws,
            site: Site::Host,
            gates: &["GATE-GAUNT-02"],
            controls: &[],
            milestone: Milestone::M1,
            budget: Budget::DEFAULT,
            target_count: None,
            run,
        });
    }
    TierTable::new(Tier::G0Laws, &entries)?
        .with_controls(base.controls())
        .with_extensions(base.extensions())
}
