#![deny(unsafe_code)]

//! G0 host law and arithmetic suite for Sensorium counterexamples (`N20-CX`,
//! `CX-200..=CX-215` and `CX-571..=CX-574` [`L-a..=L-d`]).
//!
//! Wired into `tests/g0_laws.rs` as `sensorium_cx::*`.
//! Determinism class D0; prints nothing (rule L-7); zero `unsafe`.

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use frob_conformance::alloc::{ALLOCATIONS_PATH, AllocationLedger, BlockStatus, RegistryKind};
use frob_conformance::compendium::rat::{r, ri};
use frob_conformance::counterexamples::validate::{CxValidationOptions, validate_report};
use frob_conformance::tiers::{
    Budget, Ctx, Entry, Measured, Milestone, Outcome, Site, TableError, Tier, TierTable,
};
use frob_core::evidence::DetClass;
use frob_core::testkit::registry::{ControlKind, Counterexample, Counterexamples, PlanCase};

fn active_root() -> PathBuf {
    if let Ok(raw) = env::var("FROB_N20CX_ROOT")
        && !raw.trim().is_empty()
    {
        return PathBuf::from(raw);
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crate sits two levels below workspace root")
        .to_path_buf()
}

fn sensorium_ids() -> Vec<String> {
    let mut ids: Vec<String> = (200..=215).map(|n| format!("CX-{n:03}")).collect();
    ids.extend((571..=574).map(|n| format!("CX-{n:03}")));
    ids
}

fn load_sensorium_rows(root: &Path) -> Result<BTreeMap<String, Counterexample>, String> {
    let (cxs, found) =
        Counterexamples::load(root).map_err(|e| format!("load counterexamples.toml: {e}"))?;
    if !found {
        return Err("counterexamples.toml missing".to_owned());
    }
    let want: BTreeSet<String> = sensorium_ids().into_iter().collect();
    let mut out = BTreeMap::new();
    for row in cxs.all() {
        if want.contains(&row.id) {
            out.insert(row.id.clone(), row.clone());
        }
    }
    Ok(out)
}

fn load_bead_index(root: &Path) -> Result<BTreeSet<String>, String> {
    let raw = fs::read_to_string(root.join("planning/fable/beads/INDEX.tsv"))
        .map_err(|e| format!("read INDEX.tsv: {e}"))?;
    Ok(raw
        .lines()
        .skip(1)
        .filter_map(|l| l.split('\t').next())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect())
}

fn sixteen_numbered_entries_present_impl(root: &Path) -> Result<String, String> {
    let rows = load_sensorium_rows(root)?;
    for n in 200..=215_u64 {
        let id = format!("CX-{n:03}");
        if !rows.contains_key(&id) {
            return Err(format!("missing plan-time Sensorium entry {id}"));
        }
    }
    // Check word-only entries CX-202, CX-212, CX-215:
    let cx202 = &rows["CX-202"];
    if cx202.plan_case != PlanCase::Words || cx202.numeric || !cx202.case_supplied_by.is_empty() {
        return Err(
            "CX-202 must be plan_case=words, numeric=false, empty case_supplied_by".to_owned(),
        );
    }
    let cx212 = &rows["CX-212"];
    if cx212.plan_case != PlanCase::Words
        || !cx212.numeric
        || cx212.case_supplied_by != "N20b-05: weighted triangle"
    {
        return Err("CX-212 must be plan_case=words, numeric=true, case_supplied_by=N20b-05: weighted triangle".to_owned());
    }
    let cx215 = &rows["CX-215"];
    if cx215.plan_case != PlanCase::Words || !cx215.numeric || cx215.case_supplied_by != "CX-371" {
        return Err(
            "CX-215 must be plan_case=words, numeric=true, case_supplied_by=CX-371".to_owned(),
        );
    }
    Ok("CX-200..=CX-215 present (16 entries; CX-202 obligation, CX-212/215 numeric)".to_owned())
}

fn four_pending_slots_present_impl(root: &Path) -> Result<String, String> {
    let rows = load_sensorium_rows(root)?;
    let ledger =
        AllocationLedger::load(root).map_err(|e| format!("load {ALLOCATIONS_PATH}: {e}"))?;
    let blk = ledger
        .blocks
        .iter()
        .find(|b| b.registry == RegistryKind::Cx && b.owner == "N20-CX")
        .ok_or_else(|| "N20-CX block missing from allocations.toml".to_owned())?;
    if blk.count != 4
        || blk.status != BlockStatus::Filled
        || blk.first != Some(571)
        || blk.last != Some(574)
    {
        return Err(format!("N20-CX block mismatch: {blk:?}"));
    }
    for (idx, (id, slug, bead)) in [
        ("CX-571", "L-a", "N20b-28"),
        ("CX-572", "L-b", "N20b-32"),
        ("CX-573", "L-c", "N20b-40"),
        ("CX-574", "L-d", "N20b-41"),
    ]
    .iter()
    .enumerate()
    {
        if blk.tags.get(idx).map(String::as_str) != Some(*slug) {
            return Err(format!("N20-CX block tag[{idx}] != {slug}"));
        }
        let row = rows
            .get(*id)
            .ok_or_else(|| format!("missing late entry {id}"))?;
        if row.slug.as_deref() != Some(*slug) {
            return Err(format!("{id} slug != {slug}"));
        }
        if !row
            .plant
            .first()
            .is_some_and(|p| p.id.starts_with(&format!("{bead}:")))
        {
            return Err(format!("{id} plant does not start with {bead}:"));
        }
    }
    Ok("CX-571..=CX-574 present with slugs L-a..=L-d".to_owned())
}

fn each_entry_has_catching_test_and_owner_impl(root: &Path) -> Result<String, String> {
    let rows = load_sensorium_rows(root)?;
    let beads = load_bead_index(root)?;
    if rows.len() != 20 {
        return Err(format!("expected 20 Sensorium rows, got {}", rows.len()));
    }
    for (id, row) in &rows {
        if row.plant.len() != 1 {
            return Err(format!("{id} must declare exactly one plant"));
        }
        let p = &row.plant[0];
        let (owner, stem) =
            p.id.split_once(':')
                .ok_or_else(|| format!("{id} plant `{}` missing `<bead>:<name>`", p.id))?;
        if !beads.contains(owner) {
            return Err(format!("{id} owner bead `{owner}` not found in INDEX.tsv"));
        }
        if stem.trim().is_empty() {
            return Err(format!("{id} plant stem empty"));
        }
        if p.target.as_deref().unwrap_or("").trim().is_empty()
            || p.expect.as_deref().unwrap_or("").trim().is_empty()
        {
            return Err(format!("{id} plant missing target or expect"));
        }
    }
    // Round-4 Note #1: CX-200 carries GATE-GAUNT-03 alongside GATE-SENS-04.
    let cx200_gates = rows["CX-200"].plant[0]
        .gates
        .as_ref()
        .ok_or_else(|| "CX-200 plant missing gates".to_owned())?;
    if !cx200_gates.iter().any(|g| g == "GATE-SENS-04")
        || !cx200_gates.iter().any(|g| g == "GATE-GAUNT-03")
    {
        return Err(format!(
            "CX-200 must carry both GATE-SENS-04 and GATE-GAUNT-03 (Round-4 Note 1), got {cx200_gates:?}"
        ));
    }
    Ok("all 20 entries have valid planting/catching bead + plant + Round-4 Note 1".to_owned())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HistoryStatus {
    Caught,
    Missed,
    NeverRun,
}

fn classify_history_status(lines: &[&str], control_id: &str) -> HistoryStatus {
    let mut latest = HistoryStatus::NeverRun;
    for line in lines {
        if !line.contains(control_id) {
            continue;
        }
        if line.contains("\"outcome\":\"missed\"") || line.contains("\"status\":\"missed\"") {
            latest = HistoryStatus::Missed;
        } else if line.contains("\"outcome\":\"caught\"") || line.contains("\"status\":\"caught\"")
        {
            latest = HistoryStatus::Caught;
        }
    }
    latest
}

fn control_must_fail_its_test_impl() -> Result<String, String> {
    let missed_log = [r#"{"control":"NC-9901","outcome":"missed","gate":"GATE-SENS-04"}"#];
    if classify_history_status(&missed_log, "NC-9901") != HistoryStatus::Missed {
        return Err("synthetic missed history line was not rejected as Missed".to_owned());
    }
    let empty_log: [&str; 0] = [];
    if classify_history_status(&empty_log, "NC-9901") != HistoryStatus::NeverRun {
        return Err("missing history line was not reported as NeverRun".to_owned());
    }
    let caught_log = [r#"{"control":"NC-9901","outcome":"caught","gate":"GATE-SENS-04"}"#];
    if classify_history_status(&caught_log, "NC-9901") != HistoryStatus::Caught {
        return Err("caught history line was not reported as Caught".to_owned());
    }
    Ok("history classifier rejects missed and reports never-run".to_owned())
}

fn kinds_plants_labels_impl(root: &Path) -> Result<String, String> {
    let rows = load_sensorium_rows(root)?;
    let mut planted_world = 0usize;
    let mut mutation = 0usize;
    for (id, row) in &rows {
        if row.label != "DESIGN" {
            return Err(format!("{id} label `{}` != DESIGN", row.label));
        }
        let expected = if id == "CX-205" || id == "CX-206" {
            planted_world += 1;
            ControlKind::PlantedWorld
        } else {
            mutation += 1;
            ControlKind::Mutation
        };
        if row.control_kind != expected {
            return Err(format!(
                "{id} control_kind {:?} != expected {expected:?}",
                row.control_kind
            ));
        }
    }
    if planted_world != 2 || mutation != 18 {
        return Err(format!(
            "kind counts ({planted_world}, {mutation}) != (2, 18)"
        ));
    }
    Ok("2 planted-world (CX-205/206), 18 mutation, 20 DESIGN".to_owned())
}

fn cross_catalogue_identities_recorded_impl(root: &Path) -> Result<String, String> {
    let rows = load_sensorium_rows(root)?;
    if rows["CX-203"].same_as != "CX-052" {
        return Err(format!(
            "CX-203 same_as `{}` != CX-052",
            rows["CX-203"].same_as
        ));
    }
    if rows["CX-214"].same_as != "CX-049" {
        return Err(format!(
            "CX-214 same_as `{}` != CX-049",
            rows["CX-214"].same_as
        ));
    }
    Ok("CX-203 == CX-052 and CX-214 == CX-049".to_owned())
}

fn arithmetic_spot_checks_impl() -> Result<String, String> {
    if format!("{:.2}", 400.0_f64 / 13.0) != "30.77" {
        return Err("400/13 != 30.77".to_owned());
    }
    let ceil_8000_13 = 8_000_u64.div_ceil(13);
    if ceil_8000_13 != 616 {
        return Err(format!("ceil(8000/13) = {ceil_8000_13} != 616"));
    }
    if format!("{:.2}", (616.0_f64 / 600.0 - 1.0) * 100.0) != "2.67" {
        return Err("616/600 - 1 != 2.67%".to_owned());
    }
    // Exact majority enumeration for p = 3/4, q = 1/4:
    let maj3 = ri(3) * r(9, 16) * r(1, 4) + r(27, 64);
    let maj5 = ri(10) * r(27, 64) * r(1, 16) + ri(5) * r(81, 256) * r(1, 4) + r(243, 1024);
    let maj7 = ri(35) * r(81, 256) * r(1, 64)
        + ri(21) * r(243, 1024) * r(1, 16)
        + ri(7) * r(729, 4096) * r(1, 4)
        + r(2187, 16384);
    if maj3 != r(27, 32) || maj5 != r(459, 512) || maj7 != r(3807, 4096) {
        return Err(format!(
            "majority probabilities mismatch: {maj3}, {maj5}, {maj7}"
        ));
    }
    if format!("{:.4}", 20.0_f64.ln() / 4.0) != "0.7489" {
        return Err("ln(20)/4 != 0.7489".to_owned());
    }
    if r(19, 2) + r(19, 2) + ri(10) != ri(29) {
        return Err("9.5 + 9.5 + 10 != 29".to_owned());
    }
    if ri(200) * r(1, 1000) / r(20, 1000) != ri(10) {
        return Err("200 * 0.001 / 0.020 != 10".to_owned());
    }
    if r(4, 10) * r(5, 10) / r(2, 10) != ri(1) {
        return Err("0.4 * 0.5 / 0.2 != 1.0".to_owned());
    }
    if ri(100) - ri(2) * r(981, 100) != r(8038, 100) {
        return Err("100 - 2*9.81 != 80.38".to_owned());
    }
    if ri(-2) * (r(981, 100) + ri(2)) != r(-2362, 100) {
        return Err("-2*(9.81 + 2) != -23.62".to_owned());
    }
    Ok("all 11 Sensorium CX arithmetic spot checks exact".to_owned())
}

fn sensorium_cx_registry_impl(root: &Path) -> Result<String, String> {
    let (cxs, _) =
        Counterexamples::load(root).map_err(|e| format!("load counterexamples.toml: {e}"))?;
    let report = validate_report(&cxs, &CxValidationOptions::for_root(root));
    if !report.is_ok() {
        return Err(format!(
            "counterexamples validation errors: {:?}",
            report.errors
        ));
    }
    let ch = report
        .chapters
        .iter()
        .find(|c| c.bead == "N20-CX")
        .ok_or_else(|| "N20-CX chapter missing from report".to_owned())?;
    if ch.present != 16 || ch.expected != 16 || ch.pending {
        return Err(format!("N20-CX chapter summary mismatch: {ch:?}"));
    }
    // Check live control_history.ndjson if present: no Sensorium control may be `missed`.
    let hist_path = root.join("crates/frob-conformance/registry/control_history.ndjson");
    let mut caught = 0usize;
    let mut never_run = 0usize;
    if let Ok(raw) = fs::read_to_string(&hist_path) {
        let lines: Vec<&str> = raw.lines().collect();
        for id in sensorium_ids() {
            match classify_history_status(&lines, &id) {
                HistoryStatus::Caught => caught += 1,
                HistoryStatus::NeverRun => never_run += 1,
                HistoryStatus::Missed => {
                    return Err(format!(
                        "Sensorium control for {id} has latest status missed"
                    ));
                }
            }
        }
    } else {
        never_run = 20;
    }
    Ok(format!(
        "20 Sensorium CX entries valid (16 plan-time + 4 late); history caught={caught}, never_run={never_run}"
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

fn run_sixteen(_: &mut Ctx) -> Outcome {
    to_outcome(
        "sensorium_cx::sixteen_numbered_entries_present",
        sixteen_numbered_entries_present_impl(&active_root()),
    )
}
fn run_four_late(_: &mut Ctx) -> Outcome {
    to_outcome(
        "sensorium_cx::four_pending_slots_present",
        four_pending_slots_present_impl(&active_root()),
    )
}
fn run_catching_owner(_: &mut Ctx) -> Outcome {
    to_outcome(
        "sensorium_cx::each_entry_has_catching_test_and_owner",
        each_entry_has_catching_test_and_owner_impl(&active_root()),
    )
}
fn run_must_fail(_: &mut Ctx) -> Outcome {
    to_outcome(
        "sensorium_cx::control_must_fail_its_test",
        control_must_fail_its_test_impl(),
    )
}
fn run_kinds_labels(_: &mut Ctx) -> Outcome {
    to_outcome(
        "sensorium_cx::kinds_plants_labels",
        kinds_plants_labels_impl(&active_root()),
    )
}
fn run_identities(_: &mut Ctx) -> Outcome {
    to_outcome(
        "sensorium_cx::cross_catalogue_identities_recorded",
        cross_catalogue_identities_recorded_impl(&active_root()),
    )
}
fn run_arithmetic(_: &mut Ctx) -> Outcome {
    to_outcome(
        "sensorium_cx::arithmetic_spot_checks",
        arithmetic_spot_checks_impl(),
    )
}
fn run_registry(_: &mut Ctx) -> Outcome {
    to_outcome(
        "sensorium_cx::sensorium_cx_registry",
        sensorium_cx_registry_impl(&active_root()),
    )
}

/// Extend the G0 `TierTable` with the eight `sensorium_cx` registry and arithmetic entries.
pub fn extend(base: TierTable) -> Result<TierTable, TableError> {
    if base.tier() != Tier::G0Laws {
        return Ok(base);
    }
    let mut entries = base.entries().to_vec();
    type Spec = (&'static str, fn(&mut Ctx) -> Outcome);
    let specs: &[Spec] = &[
        (
            "sensorium_cx::sixteen_numbered_entries_present",
            run_sixteen,
        ),
        ("sensorium_cx::four_pending_slots_present", run_four_late),
        (
            "sensorium_cx::each_entry_has_catching_test_and_owner",
            run_catching_owner,
        ),
        ("sensorium_cx::control_must_fail_its_test", run_must_fail),
        ("sensorium_cx::kinds_plants_labels", run_kinds_labels),
        (
            "sensorium_cx::cross_catalogue_identities_recorded",
            run_identities,
        ),
        ("sensorium_cx::arithmetic_spot_checks", run_arithmetic),
        ("sensorium_cx::sensorium_cx_registry", run_registry),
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
