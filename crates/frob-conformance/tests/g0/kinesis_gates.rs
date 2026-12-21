#![deny(unsafe_code)]

//! G0 host law suite for the Kinesis gate register (`N16c-05`, §16.17, §16.19–§16.24, §40).
//!
//! Wired into `tests/g0_laws.rs` under filter prefix `registry::kinesis_gates` and
//! `kinesis_gates_report`.
//! Run with:
//! - `FROB_TEST_SEED=0 cargo test -p frob-conformance --test g0_laws -- registry::kinesis_gates`
//! - `FROB_TEST_SEED=0 cargo test -p frob-conformance --test g0_laws -- kinesis_gates_report`
//!
//! Determinism class D0; zero `unsafe`; prints nothing directly (rule L-7).

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use frob_conformance::counterexamples::seed_files::SeedMap;
use frob_conformance::identifiers::SubsystemsRegistry;
use frob_conformance::register::kinesis::{
    KINESIS_CONFIRMED_TWO_CLAIM, KINESIS_CONSUMER_KILL_IDS, KINESIS_GATE_IDS, KINESIS_GATE_SPECS,
    KINESIS_KILL_IDS, KINESIS_LATE_GATE_IDS, KINESIS_LATE_KILL_IDS, check_kinesis_gates,
    load_kinesis_declarations,
};
use frob_conformance::register::late::check_one_claim_or_blocked;
use frob_conformance::register::milestones::MilestoneId;
use frob_conformance::register::print::REGISTER_PRINTOUT_PATH;
use frob_conformance::register::row::Status;
use frob_conformance::register::skel::load_known_bead_keys;
use frob_conformance::register::validate::{
    Register, ValidationContext, parse_and_validate_bytes, parse_register_bytes,
};
use frob_conformance::register_agreement::{
    AgreementOptions, RESOLVED_DISCREPANCIES_PATH, ResolvedRegistry, check_agreement,
    collect_crate_gate_decls,
};
use frob_conformance::tiers::{
    Budget, Ctx, Entry, FilterExtension, FilterResolution, Measured, Milestone, Outcome, Site,
    TableError, Tier, TierTable,
};
use frob_core::contract::{GateDecl, GateRole};
use frob_core::evidence::DetClass;
use frob_core::testkit::registry::Controls;

fn active_root() -> PathBuf {
    if let Ok(raw) = env::var("FROB_N16C05_ROOT")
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

fn load_register(root: &Path) -> Result<(Register, Vec<u8>), String> {
    let path = if let Ok(raw) = env::var("FROB_GATES_FILE")
        && !raw.trim().is_empty()
    {
        PathBuf::from(raw)
    } else {
        root.join("registries/gates.toml")
    };
    let bytes = fs::read(&path).map_err(|e| format!("read {}: {e}", path.display()))?;
    let reg = parse_register_bytes(&bytes, &path.display().to_string())
        .map_err(|errs| format!("parse {}: {errs:?}", path.display()))?;
    Ok((reg, bytes))
}

fn load_controls(root: &Path) -> Result<Controls, String> {
    let (controls, found) = Controls::load(root).map_err(|e| format!("load controls.toml: {e}"))?;
    if !found {
        return Err("crates/frob-conformance/registry/controls.toml missing".to_owned());
    }
    Ok(controls)
}

fn collect_all_kill_decls(root: &Path) -> Result<Vec<GateDecl>, String> {
    let collected = collect_crate_gate_decls(root)?;
    Ok(collected
        .decls
        .into_iter()
        .map(|c| c.decl)
        .filter(|d| d.is_kill)
        .collect())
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

/// Test 1: all 21 gate records and 10 kill records exist once each, carry concrete tiers
/// and valid carrier beads, and REGISTER.md lists all late Kinesis rows in the main tables.
fn kinesis_gate_rows_complete_impl(root: &Path) -> Result<String, String> {
    let (reg, _) = load_register(root)?;
    let decls = load_kinesis_declarations(root)?;
    let kill_decls = collect_all_kill_decls(root)?;
    let controls = load_controls(root)?;
    let known_beads = load_known_bead_keys(root)?;

    let report = check_kinesis_gates(
        &reg,
        &decls,
        &kill_decls,
        controls.all(),
        known_beads.as_ref(),
        MilestoneId::M1,
    );
    if !report.ok() {
        return Err(format!(
            "live Kinesis linkage failed: {:?}",
            report.findings
        ));
    }
    if report.gates_checked != 21 || report.kills_checked != 10 {
        return Err(format!(
            "expected 21 gates + 10 kills, got {} + {}",
            report.gates_checked, report.kills_checked
        ));
    }

    // Verify all 31 IDs exist in registries/gates.toml.
    for id in KINESIS_GATE_IDS.iter().chain(KINESIS_KILL_IDS.iter()) {
        if reg.get(id).is_none() {
            return Err(format!("{id} missing from registries/gates.toml"));
        }
    }

    // Verify REGISTER.md lists GATE-KIN-08..=13 and all 5 late kill gates in main tables (not annex).
    let reg_md = fs::read_to_string(root.join(REGISTER_PRINTOUT_PATH))
        .map_err(|e| format!("read {REGISTER_PRINTOUT_PATH}: {e}"))?;
    for id in KINESIS_LATE_GATE_IDS
        .iter()
        .chain(KINESIS_LATE_KILL_IDS.iter())
    {
        let needle = format!("| {id} |");
        if !reg_md.contains(&needle) {
            return Err(format!(
                "{id} missing from main table in {REGISTER_PRINTOUT_PATH}"
            ));
        }
    }
    if reg_md.contains("defined after the register was compiled") {
        return Err(format!(
            "{REGISTER_PRINTOUT_PATH} must not segregate late Kinesis rows into an annex"
        ));
    }

    Ok("21 gates + 10 kills complete; late rows in REGISTER.md main tables".to_owned())
}

/// Test 2: every Kinesis gate has >=1 control linked bidirectionally in controls.toml
/// and every seeded Kinesis CX mapping in seed_map.toml resolves cleanly.
fn kinesis_gate_controls_linked_impl(root: &Path) -> Result<String, String> {
    let (reg, _) = load_register(root)?;
    let controls = load_controls(root)?;
    let (seed_map, found_sm) =
        SeedMap::load(root).map_err(|e| format!("load seed_map.toml: {e}"))?;
    if !found_sm {
        return Err("crates/frob-conformance/registry/seed_map.toml missing".to_owned());
    }

    let mut total_links = 0usize;
    for id in KINESIS_GATE_IDS {
        let row = reg.get(id).ok_or_else(|| format!("missing {id}"))?;
        if row.controls.is_empty() {
            return Err(format!("{id} has no registered controls"));
        }
        for cid in &row.controls {
            let ctrl = controls
                .all()
                .iter()
                .find(|c| c.id == *cid)
                .ok_or_else(|| format!("{id} references missing control {cid}"))?;
            if !ctrl.gate.iter().any(|g| g == id) {
                return Err(format!(
                    "{id} lists {cid}, but {cid}.gate does not list {id}"
                ));
            }
            total_links += 1;
        }
    }

    for ctrl in controls.all() {
        for gid in &ctrl.gate {
            if KINESIS_GATE_IDS.contains(&gid.as_str()) {
                let row = reg.get(gid).ok_or_else(|| format!("missing {gid}"))?;
                if !row.controls.iter().any(|c| c == &ctrl.id) {
                    return Err(format!(
                        "{} targets {gid}, but {gid}.controls omits {}",
                        ctrl.id, ctrl.id
                    ));
                }
            }
        }
    }

    // Spot-check that the 22 newly seeded Kinesis CX rows appear in seed_map.toml.
    for cx_id in [
        "CX-145", "CX-146", "CX-147", "CX-148", "CX-149", "CX-150", "CX-151", "CX-152", "CX-383",
        "CX-530", "CX-531", "CX-532", "CX-533", "CX-536", "CX-537", "CX-538", "CX-539", "CX-540",
        "CX-541", "CX-542", "CX-543", "CX-544",
    ] {
        if !seed_map.all().iter().any(|e| e.seed == cx_id) {
            return Err(format!("{cx_id} missing from seed_map.toml"));
        }
    }

    Ok(format!(
        "all 21 Kinesis gates linked ({total_links} bidirectional links; 22 CX seed_map rows)"
    ))
}

/// Test 3: every Kinesis declaration's claim, milestone parts, and threshold numbers
/// agree with registries/gates.toml under N40-09 (`check_agreement`).
fn kinesis_gate_milestones_match_register_impl(root: &Path) -> Result<String, String> {
    let (reg, _) = load_register(root)?;
    let subsystems =
        SubsystemsRegistry::load(root).map_err(|e| format!("load subsystems.toml: {e}"))?;
    let resolved = ResolvedRegistry::load(&root.join(RESOLVED_DISCREPANCIES_PATH))?;
    let collected = collect_crate_gate_decls(root)?;
    let agreement = check_agreement(
        &reg,
        &subsystems,
        &resolved,
        &collected,
        &AgreementOptions::default(),
    );

    let kinesis_findings: Vec<String> = agreement
        .findings
        .iter()
        .filter(|f| {
            f.crate_name == "frob-dyn"
                || KINESIS_GATE_IDS.contains(&f.gate_id.as_str())
                || KINESIS_KILL_IDS.contains(&f.gate_id.as_str())
        })
        .map(|f| format!("{}:{} ({}) {}", f.gate_id, f.field, f.reason, f.declared))
        .collect();
    if !kinesis_findings.is_empty() {
        return Err(format!(
            "N40-09 register agreement findings on Kinesis / frob-dyn: {kinesis_findings:?}"
        ));
    }

    Ok("all 21 Kinesis gates and frob-dyn consumer declarations agree with register".to_owned())
}

/// Test 4: every Kinesis gate has exactly one owner declaration with complete machine-readable
/// criteria (unit + value), and no Kinesis kill gate has duplicate owner declarations.
fn kinesis_declarations_one_owner_each_impl(root: &Path) -> Result<String, String> {
    let collected = collect_crate_gate_decls(root)?;
    for spec in &KINESIS_GATE_SPECS {
        let owners: Vec<_> = collected
            .decls
            .iter()
            .filter(|c| c.decl.id == spec.id && c.decl.role == GateRole::Owner)
            .collect();
        if owners.len() != 1 {
            return Err(format!(
                "{} expected 1 owner declaration across workspace, found {}",
                spec.id,
                owners.len()
            ));
        }
        let d = &owners[0].decl;
        if owners[0].crate_name != "frob-dyn" {
            return Err(format!(
                "{} owner declaration must live in frob-dyn, found {}",
                spec.id, owners[0].crate_name
            ));
        }
        if d.chapter.criteria.is_empty() {
            return Err(format!("{} missing machine-readable criteria[]", spec.id));
        }
        let cvals: Vec<&str> = d
            .chapter
            .criteria
            .iter()
            .map(|c| c.value.as_str())
            .collect();
        let tvals: Vec<&str> = d.threshold_numbers.iter().map(String::as_str).collect();
        if cvals != tvals {
            return Err(format!(
                "{} criteria values {cvals:?} != threshold_numbers {tvals:?}",
                spec.id
            ));
        }
    }

    for kid in KINESIS_KILL_IDS {
        let owners: Vec<_> = collected
            .decls
            .iter()
            .filter(|c| c.decl.id == kid && c.decl.role == GateRole::Owner)
            .collect();
        if owners.len() > 1 {
            return Err(format!(
                "{kid} has {} workspace owner declarations (max 1)",
                owners.len()
            ));
        }
    }

    Ok("21 single-owner declarations with exact criteria; zero duplicate kill owners".to_owned())
}

/// Test 5: the four late two-claim rows (GATE-KIN-08, -10, -11, -12) carry their owner-confirmed
/// single claim, none is `blocked: claim reading`, and `check_one_claim_or_blocked` passes.
fn kinesis_two_claim_rows_confirmed_impl(root: &Path) -> Result<String, String> {
    let (reg, _) = load_register(root)?;
    let decls = load_kinesis_declarations(root)?;

    let late_findings = check_one_claim_or_blocked(&reg);
    if !late_findings.is_empty() {
        return Err(format!(
            "check_one_claim_or_blocked failed: {late_findings:?}"
        ));
    }

    for &(gid, expected_claim, expected_kill) in &KINESIS_CONFIRMED_TWO_CLAIM {
        let row = reg.get(gid).ok_or_else(|| format!("missing {gid}"))?;
        if row.claim != Some(expected_claim) {
            return Err(format!(
                "{gid} claim {:?} != confirmed {}",
                row.claim,
                expected_claim.as_str()
            ));
        }
        for (pidx, p) in row.parts.iter().enumerate() {
            if p.status == Status::Blocked {
                return Err(format!(
                    "{gid} part[{pidx}] must not remain blocked after N16c-05 confirmation"
                ));
            }
        }
        let decl = decls
            .iter()
            .find(|d| d.id == gid && d.role == GateRole::Owner)
            .ok_or_else(|| format!("{gid} missing owner declaration"))?;
        let notes = decl.chapter.notes.as_deref().unwrap_or("");
        if !notes.contains("Owner claim confirmation") || !notes.contains(expected_kill) {
            return Err(format!(
                "{gid} declaration notes must confirm governing clause naming {expected_kill}"
            ));
        }
    }

    Ok("GATE-KIN-08, -10, -11, -12 confirmed and unblocked".to_owned())
}

/// Test 6: KILL-DR and KILL-RANK carry `role = "consumer"` only in `frob-dyn/contract.toml`,
/// restate the governing owner/register row, and document both Chapter and Register readings.
fn kinesis_dr_and_rank_are_consumer_declarations_impl(root: &Path) -> Result<String, String> {
    let (reg, _) = load_register(root)?;
    let decls = load_kinesis_declarations(root)?;

    for kid in KINESIS_CONSUMER_KILL_IDS {
        let row = reg.get(kid).ok_or_else(|| format!("missing {kid}"))?;
        if decls
            .iter()
            .any(|d| d.id == kid && d.role == GateRole::Owner)
        {
            return Err(format!(
                "{kid} must never carry role=\"owner\" in frob-dyn/contract.toml"
            ));
        }
        let consumers: Vec<_> = decls
            .iter()
            .filter(|d| d.id == kid && d.role == GateRole::Consumer)
            .collect();
        if consumers.len() != 1 {
            return Err(format!(
                "{kid} expected 1 role=\"consumer\" declaration in frob-dyn, found {}",
                consumers.len()
            ));
        }
        let c = consumers[0];
        if c.trigger.as_deref() != row.kill.trigger.as_deref() {
            return Err(format!(
                "{kid} consumer trigger does not match governing register trigger"
            ));
        }
        if c.fallback.as_deref() != row.kill.fallback.as_deref() {
            return Err(format!(
                "{kid} consumer fallback does not match governing register fallback"
            ));
        }
        let notes = c.chapter.notes.as_deref().unwrap_or("");
        if !notes.contains("Governing register reading") || !notes.contains("Chapter reading") {
            return Err(format!(
                "{kid} consumer notes must document both Chapter and Governing register readings"
            ));
        }
        if kid == "KILL-DR"
            && c.trigger
                .as_deref()
                .unwrap_or("")
                .to_ascii_lowercase()
                .contains("effective sample size")
        {
            return Err("KILL-DR consumer trigger must not promote effective-sample-size diagnostic to trigger".to_owned());
        }
    }

    Ok("KILL-DR and KILL-RANK verified as consumer-only with both readings".to_owned())
}

/// Test 7 (planted negative control): setting GATE-KIN-01 to `status = "pass"` without
/// controls or without receipt/measured is rejected by both `check_kinesis_gates` and validator.
fn planted_pass_without_control_rejected_impl(root: &Path) -> Result<String, String> {
    let (reg, _) = load_register(root)?;
    let decls = load_kinesis_declarations(root)?;
    let kill_decls = collect_all_kill_decls(root)?;
    let controls = load_controls(root)?;

    let mut planted = reg;
    let g = planted
        .gates
        .iter_mut()
        .find(|g| g.id == "GATE-KIN-01")
        .ok_or_else(|| "GATE-KIN-01 missing".to_owned())?;
    g.controls.clear();
    g.parts[0].status = Status::Pass;
    g.parts[0].measured.clear();
    g.parts[0].receipt.clear();
    g.parts[0].evidence.clear();

    let rep = check_kinesis_gates(
        &planted,
        &decls,
        &kill_decls,
        controls.all(),
        None,
        MilestoneId::M1,
    );
    let has_no_ctrl = rep
        .findings
        .iter()
        .any(|f| f.id == "GATE-KIN-01" && f.code == "pass-without-control");
    let has_no_rcpt = rep
        .findings
        .iter()
        .any(|f| f.id == "GATE-KIN-01" && f.code == "pass-without-receipt");
    if !has_no_ctrl || !has_no_rcpt {
        return Err(format!(
            "planted pass-without-control/receipt not caught: {:?}",
            rep.findings
        ));
    }

    Ok("planted pass-without-control and pass-without-receipt caught".to_owned())
}

/// Test 8 (planted negative control): stripping controls from GATE-KIN-02 is caught.
fn planted_gate_without_control_rejected_impl(root: &Path) -> Result<String, String> {
    let (reg, _) = load_register(root)?;
    let decls = load_kinesis_declarations(root)?;
    let kill_decls = collect_all_kill_decls(root)?;
    let controls = load_controls(root)?;

    let mut planted = reg;
    let g = planted
        .gates
        .iter_mut()
        .find(|g| g.id == "GATE-KIN-02")
        .ok_or_else(|| "GATE-KIN-02 missing".to_owned())?;
    g.controls.clear();

    let rep = check_kinesis_gates(
        &planted,
        &decls,
        &kill_decls,
        controls.all(),
        None,
        MilestoneId::M1,
    );
    if !rep
        .findings
        .iter()
        .any(|f| f.id == "GATE-KIN-02" && f.code == "missing-controls")
    {
        return Err(format!(
            "planted gate-without-control on GATE-KIN-02 not caught: {:?}",
            rep.findings
        ));
    }

    Ok("planted gate-without-control caught".to_owned())
}

/// Test 9 (planted negative control): appending a duplicate GATE-KIN-01 record fails load with `duplicate-id`.
fn planted_duplicate_gate_rejected_impl(root: &Path) -> Result<String, String> {
    let (_, raw_bytes) = load_register(root)?;
    let mut dup_text = String::from_utf8(raw_bytes).map_err(|e| format!("gates.toml utf8: {e}"))?;
    dup_text.push_str(
        "\n[[gate]]\nid = \"GATE-KIN-01\"\nkind = \"convergence\"\nclaim = \"known-answer\"\nclaim_id = \"GATE-KIN-01\"\nsection = \"16.17\"\nthreshold = \"Planted duplicate GATE-KIN-01\"\nmilestone = \"M1\"\ntier = [\"G1:host\"]\ncontrols = []\n\n[[gate.part]]\nmilestone = \"M1\"\nstatus = \"not-run\"\nmeasured = \"\"\nevidence = []\nrecorded = { date = \"\", session = \"\", implemented_by = \"\" }\n",
    );

    let ctx = ValidationContext::default();
    match parse_and_validate_bytes(dup_text.as_bytes(), "planted_duplicate_kinesis.toml", &ctx) {
        Ok(_) => Err("planted duplicate GATE-KIN-01 unexpectedly passed validation".to_owned()),
        Err(violations) => {
            let caught = violations.iter().any(|v| {
                v.reason.contains("duplicate")
                    || v.message.to_ascii_lowercase().contains("duplicate")
            });
            if !caught {
                return Err(format!(
                    "planted duplicate failed without duplicate-id violation: {violations:?}"
                ));
            }
            Ok("planted duplicate GATE-KIN-01 rejected with duplicate-id".to_owned())
        }
    }
}

fn run_rows_complete(_ctx: &mut Ctx) -> Outcome {
    to_outcome(
        "registry::kinesis_gates::kinesis_gate_rows_complete",
        kinesis_gate_rows_complete_impl(&active_root()),
    )
}
fn run_controls_linked(_ctx: &mut Ctx) -> Outcome {
    to_outcome(
        "registry::kinesis_gates::kinesis_gate_controls_linked",
        kinesis_gate_controls_linked_impl(&active_root()),
    )
}
fn run_milestones_match(_ctx: &mut Ctx) -> Outcome {
    to_outcome(
        "registry::kinesis_gates::kinesis_gate_milestones_match_register",
        kinesis_gate_milestones_match_register_impl(&active_root()),
    )
}
fn run_one_owner_each(_ctx: &mut Ctx) -> Outcome {
    to_outcome(
        "registry::kinesis_gates::kinesis_declarations_one_owner_each",
        kinesis_declarations_one_owner_each_impl(&active_root()),
    )
}
fn run_two_claim_confirmed(_ctx: &mut Ctx) -> Outcome {
    to_outcome(
        "registry::kinesis_gates::kinesis_two_claim_rows_confirmed",
        kinesis_two_claim_rows_confirmed_impl(&active_root()),
    )
}
fn run_dr_and_rank_consumer(_ctx: &mut Ctx) -> Outcome {
    to_outcome(
        "registry::kinesis_gates::kinesis_dr_and_rank_are_consumer_declarations",
        kinesis_dr_and_rank_are_consumer_declarations_impl(&active_root()),
    )
}
fn run_planted_pass_no_ctrl(_ctx: &mut Ctx) -> Outcome {
    to_outcome(
        "registry::kinesis_gates::planted_pass_without_control_rejected",
        planted_pass_without_control_rejected_impl(&active_root()),
    )
}
fn run_planted_gate_no_ctrl(_ctx: &mut Ctx) -> Outcome {
    to_outcome(
        "registry::kinesis_gates::planted_gate_without_control_rejected",
        planted_gate_without_control_rejected_impl(&active_root()),
    )
}
fn run_planted_dup_gate(_ctx: &mut Ctx) -> Outcome {
    to_outcome(
        "registry::kinesis_gates::planted_duplicate_gate_rejected",
        planted_duplicate_gate_rejected_impl(&active_root()),
    )
}

fn run_report_entry(_ctx: &mut Ctx) -> Outcome {
    let root = active_root();
    let res = (|| -> Result<String, String> {
        let (reg, _) = load_register(&root)?;
        let decls = load_kinesis_declarations(&root)?;
        let kill_decls = collect_all_kill_decls(&root)?;
        let controls = load_controls(&root)?;
        let known_beads = load_known_bead_keys(&root)?;
        let rep = check_kinesis_gates(
            &reg,
            &decls,
            &kill_decls,
            controls.all(),
            known_beads.as_ref(),
            MilestoneId::M1,
        );
        let bytes = rep
            .canonical_bytes()
            .map_err(|e| format!("canonicalize report: {e}"))?;
        String::from_utf8(bytes.into_bytes()).map_err(|e| format!("utf8 report: {e}"))
    })();
    to_outcome("kinesis_gates_report", res)
}

const KINESIS_GATES_FILTER: FilterExtension = FilterExtension {
    name: "kinesis_gates",
    prefix: "registry::kinesis_gates",
    resolve: |rest, args, table| {
        if !args.is_empty() {
            return Err(format!(
                "kinesis_gates filter does not accept extra arguments: {args:?}"
            ));
        }
        let entry_ids: Vec<String> = match rest {
            "" => table
                .entries()
                .iter()
                .filter(|e| e.id.starts_with("registry::kinesis_gates::"))
                .map(|e| e.id.to_owned())
                .collect(),
            suffix if suffix.starts_with("::") => {
                let target = format!("registry::kinesis_gates{suffix}");
                table
                    .entries()
                    .iter()
                    .filter(|e| e.id == target)
                    .map(|e| e.id.to_owned())
                    .collect()
            }
            other => {
                return Err(format!(
                    "unknown registry::kinesis_gates filter suffix `{other}`"
                ));
            }
        };
        if entry_ids.is_empty() {
            return Err(format!(
                "no entries matched registry::kinesis_gates suffix `{rest}`"
            ));
        }
        Ok(FilterResolution {
            entry_ids,
            count_override: None,
        })
    },
};

/// Extend the G0 `TierTable` with the nine `registry::kinesis_gates::*` checks and
/// `kinesis_gates_report`.
pub fn extend(base: TierTable) -> Result<TierTable, TableError> {
    if base.tier() != Tier::G0Laws {
        return Ok(base);
    }
    let mut entries = base.entries().to_vec();
    type Spec = (&'static str, fn(&mut Ctx) -> Outcome);
    let specs: &[Spec] = &[
        (
            "registry::kinesis_gates::kinesis_gate_rows_complete",
            run_rows_complete,
        ),
        (
            "registry::kinesis_gates::kinesis_gate_controls_linked",
            run_controls_linked,
        ),
        (
            "registry::kinesis_gates::kinesis_gate_milestones_match_register",
            run_milestones_match,
        ),
        (
            "registry::kinesis_gates::kinesis_declarations_one_owner_each",
            run_one_owner_each,
        ),
        (
            "registry::kinesis_gates::kinesis_two_claim_rows_confirmed",
            run_two_claim_confirmed,
        ),
        (
            "registry::kinesis_gates::kinesis_dr_and_rank_are_consumer_declarations",
            run_dr_and_rank_consumer,
        ),
        (
            "registry::kinesis_gates::planted_pass_without_control_rejected",
            run_planted_pass_no_ctrl,
        ),
        (
            "registry::kinesis_gates::planted_gate_without_control_rejected",
            run_planted_gate_no_ctrl,
        ),
        (
            "registry::kinesis_gates::planted_duplicate_gate_rejected",
            run_planted_dup_gate,
        ),
        ("kinesis_gates_report", run_report_entry),
    ];
    for &(id, run) in specs {
        entries.push(Entry {
            id,
            tier: Tier::G0Laws,
            site: Site::Host,
            gates: &["GATE-GAUNT-01"],
            controls: &[],
            milestone: Milestone::M1,
            budget: Budget::DEFAULT,
            target_count: None,
            run,
        });
    }
    let mut exts = base.extensions().to_vec();
    exts.push(KINESIS_GATES_FILTER);
    TierTable::new(Tier::G0Laws, &entries)?
        .with_controls(base.controls())
        .with_extensions(&exts)
}
