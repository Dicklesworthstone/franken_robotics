#![deny(unsafe_code)]

//! G0 host law suite for the Augur gate register (`N25d-41`, §25.27, §40.1, §40.3, §40.4, §38.13).
//!
//! Wired into `tests/g0_laws.rs` under filter prefix `registry::augur_gates` and
//! `augur_gates_report`.
//! Run with:
//! - `cargo test -p frob-conformance --test g0_laws -- registry::augur_gates`
//! - `cargo test -p frob-conformance --test g0_laws -- augur_gates_report`
//!
//! Determinism class D0; zero `unsafe`; prints nothing directly (rule L-7).

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use frob_conformance::control_matrix::parse_tier_spec;
use frob_conformance::identifiers::SubsystemsRegistry;
use frob_conformance::register::augur::{
    AUGUR_CARRIER_G1_GATES, AUGUR_GATE_IDS, AUGUR_GATE_SPECS, AUGUR_KILL_IDS, AUGUR_KILL_SPECS,
    AUGUR_LATE_POINTERS, check_augur_gates, load_augur_declarations,
};
use frob_conformance::register::milestones::MilestoneId;
use frob_conformance::register::row::{Claim, Status};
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
use frob_core::contract::{ChapterFields, GateDecl, GateRole};
use frob_core::evidence::DetClass;
use frob_core::testkit::registry::{Control, ControlKind, ControlState, Controls};

fn active_root() -> PathBuf {
    if let Ok(raw) = env::var("FROB_N25D41_ROOT")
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

fn synthetic_kill_owner_decl(id: &str) -> GateDecl {
    GateDecl {
        id: id.to_owned(),
        role: GateRole::Owner,
        is_kill: true,
        claim: None,
        milestone_parts: Vec::new(),
        threshold_numbers: Vec::new(),
        threshold_numbers_present: false,
        trigger: Some("synthetic trigger".to_owned()),
        fallback: Some("synthetic fallback".to_owned()),
        decided: Some("M6".to_owned()),
        mode: None,
        reads: Vec::new(),
        reread: Vec::new(),
        decision: Vec::new(),
        chapter: ChapterFields::default(),
        line: 1,
        column: 1,
    }
}

fn linkage_all_nine_invariants_impl(root: &Path) -> Result<String, String> {
    let (reg, raw_bytes) = load_register(root)?;
    let decls = load_augur_declarations(root)?;
    let kill_decls = collect_all_kill_decls(root)?;
    let controls = load_controls(root)?;
    let known_beads = load_known_bead_keys(root)?;

    let report = check_augur_gates(
        &reg,
        &decls,
        &kill_decls,
        controls.all(),
        known_beads.as_ref(),
        MilestoneId::M1,
    );
    if !report.ok() {
        return Err(format!("live Augur linkage failed: {:?}", report.findings));
    }

    // Part 7: at registration every part of all 24 gates is `not-run`.
    for id in AUGUR_GATE_IDS {
        let row = reg.get(id).ok_or_else(|| format!("missing {id}"))?;
        for part in &row.parts {
            if part.status != Status::NotRun {
                return Err(format!(
                    "{id} part {} expected not-run at registration, got {}",
                    part.milestone,
                    part.status.as_str()
                ));
            }
        }
    }

    // N40-09 agreement check on frob-mission declarations.
    let subsystems = SubsystemsRegistry::load(root).map_err(|e| format!("subsystems: {e}"))?;
    let resolved = ResolvedRegistry::load(&root.join(RESOLVED_DISCREPANCIES_PATH))?;
    let collected = collect_crate_gate_decls(root)?;
    let agree = check_agreement(
        &reg,
        &subsystems,
        &resolved,
        &collected,
        &AgreementOptions::default(),
    );
    let augur_violations: Vec<_> = agree
        .findings
        .iter()
        .filter(|v| v.gate_id.starts_with("GATE-AUGUR-"))
        .collect();
    if !augur_violations.is_empty() {
        return Err(format!(
            "N40-09 agreement violations on Augur declarations: {augur_violations:?}"
        ));
    }

    // Negative control 1: `pass` with empty `controls` is refused.
    let mut pass_no_ctrl = reg.clone();
    let g1 = pass_no_ctrl
        .gates
        .iter_mut()
        .find(|g| g.id == "GATE-AUGUR-01")
        .ok_or("GATE-AUGUR-01 missing")?;
    g1.controls.clear();
    g1.parts[0].status = Status::Pass;
    let r1 = check_augur_gates(
        &pass_no_ctrl,
        &decls,
        &kill_decls,
        controls.all(),
        None,
        MilestoneId::M1,
    );
    if !r1
        .findings
        .iter()
        .any(|f| f.id == "GATE-AUGUR-01" && f.code == "pass-without-control")
    {
        return Err(format!(
            "pass with empty controls was not refused: {:?}",
            r1.findings
        ));
    }

    // Negative control 2: `recorded.session == recorded.implemented_by` is refused.
    let mut self_cert = reg.clone();
    let g2 = self_cert
        .gates
        .iter_mut()
        .find(|g| g.id == "GATE-AUGUR-02")
        .ok_or("GATE-AUGUR-02 missing")?;
    g2.parts[0].status = Status::Pass;
    g2.parts[0].recorded.session = "sess-same-author".to_owned();
    g2.parts[0].recorded.implemented_by = "sess-same-author".to_owned();
    let r2 = check_augur_gates(
        &self_cert,
        &decls,
        &kill_decls,
        controls.all(),
        None,
        MilestoneId::M1,
    );
    if !r2
        .findings
        .iter()
        .any(|f| f.id == "GATE-AUGUR-02" && f.code == "self-certified")
    {
        return Err(format!(
            "self-certified recording was not refused: {:?}",
            r2.findings
        ));
    }

    // Negative control 3: duplicate identifier fails raw load and linkage check.
    let raw_str = String::from_utf8(raw_bytes).map_err(|e| format!("utf8 gates.toml: {e}"))?;
    let dup_block = r#"

[[gate]]
id = "GATE-AUGUR-01"
kind = "convergence"
claim = "known-answer"
claim_id = "GATE-AUGUR-01"
section = "25.27"
threshold = "Duplicate planted record"
milestone = "M1"
tier = ["G1:host"]
controls = []

[[gate.part]]
milestone = "M1"
status = "not-run"
measured = ""
evidence = []
recorded = { date = "", session = "", implemented_by = "" }
"#;
    let mutated = format!("{raw_str}{dup_block}");
    if parse_and_validate_bytes(
        mutated.as_bytes(),
        "scratch/gates_dup.toml",
        &ValidationContext::default(),
    )
    .is_ok()
    {
        return Err("raw validator accepted duplicate GATE-AUGUR-01".to_owned());
    }

    // Negative control 4: kill gate with empty `fallback` fails linkage check.
    let mut no_fallback = reg.clone();
    let k1 = no_fallback
        .gates
        .iter_mut()
        .find(|g| g.id == "KILL-AUGUR-TIE")
        .ok_or("KILL-AUGUR-TIE missing")?;
    k1.kill.fallback = Some(String::new());
    let r4 = check_augur_gates(
        &no_fallback,
        &decls,
        &kill_decls,
        controls.all(),
        None,
        MilestoneId::M1,
    );
    if !r4
        .findings
        .iter()
        .any(|f| f.id == "KILL-AUGUR-TIE" && f.code == "kill-missing-fallback")
    {
        return Err(format!(
            "kill gate with empty fallback was not refused: {:?}",
            r4.findings
        ));
    }

    Ok(format!(
        "24 gates + 18 kills + 15 late pointers verified; 4 negative controls caught"
    ))
}

fn claim_reconciliation_impl(root: &Path) -> Result<String, String> {
    let (reg, _) = load_register(root)?;
    let decls = load_augur_declarations(root)?;
    let g7 = reg.get("GATE-AUGUR-07").ok_or("GATE-AUGUR-07 missing")?;
    if g7.claim != Some(Claim::DesignComparison) {
        return Err(format!(
            "GATE-AUGUR-07 claim must be design-comparison, got {:?}",
            g7.claim
        ));
    }
    let d7 = decls
        .iter()
        .find(|d| d.id == "GATE-AUGUR-07" && d.role == GateRole::Owner)
        .ok_or("GATE-AUGUR-07 owner declaration missing")?;
    if d7.claim != Some(frob_core::contract::ClaimKind::DesignComparison) {
        return Err(format!(
            "GATE-AUGUR-07 declaration claim must be design-comparison, got {:?}",
            d7.claim
        ));
    }
    let notes = d7.chapter.notes.as_deref().unwrap_or("");
    if !notes.contains("Performance") || !notes.contains("design-comparison") {
        return Err(format!(
            "GATE-AUGUR-07 notes must document Performance -> design-comparison reconciliation: `{notes}`"
        ));
    }
    Ok("GATE-AUGUR-07 reconciled to design-comparison".to_owned())
}

fn milestone_reconciliation_impl(root: &Path) -> Result<String, String> {
    let (reg, _) = load_register(root)?;
    let decls = load_augur_declarations(root)?;
    let g9 = reg.get("GATE-AUGUR-09").ok_or("GATE-AUGUR-09 missing")?;
    let ms: Vec<&str> = g9.parts.iter().map(|p| p.milestone.as_str()).collect();
    if ms != vec!["M3", "M4"] {
        return Err(format!(
            "GATE-AUGUR-09 register parts must be [M3, M4], got {ms:?}"
        ));
    }
    let d9 = decls
        .iter()
        .find(|d| d.id == "GATE-AUGUR-09" && d.role == GateRole::Owner)
        .ok_or("GATE-AUGUR-09 owner declaration missing")?;
    let dms: Vec<&str> = d9
        .milestone_parts
        .iter()
        .map(|s| s.split_once(':').map_or(s.as_str(), |(h, _)| h).trim())
        .collect();
    if dms != vec!["M3", "M4"] {
        return Err(format!(
            "GATE-AUGUR-09 declaration milestones must be [M3, M4], got {dms:?}"
        ));
    }
    let notes = d9.chapter.notes.as_deref().unwrap_or("");
    if !notes.contains("PILOT-C-32") || !notes.contains("M3") || !notes.contains("M4") {
        return Err(format!(
            "GATE-AUGUR-09 notes must record M3 (pilot: PILOT-C-32) and M4 reconciliation: `{notes}`"
        ));
    }
    Ok("GATE-AUGUR-09 reconciled to M3 (pilot: PILOT-C-32) + M4".to_owned())
}

fn kill_rows_complete_impl(root: &Path) -> Result<String, String> {
    let (reg, _) = load_register(root)?;
    if AUGUR_KILL_IDS.len() != 18 || AUGUR_KILL_SPECS.len() != 18 {
        return Err("expected 18 §25.27 kill gates".to_owned());
    }
    for id in AUGUR_KILL_IDS {
        let count = reg.gates.iter().filter(|g| g.id == id).count();
        if count != 1 {
            return Err(format!("kill gate `{id}` expected 1 record, found {count}"));
        }
    }
    let late_kills: Vec<_> = AUGUR_LATE_POINTERS.iter().filter(|p| p.is_kill).collect();
    if late_kills.len() != 4 {
        return Err(format!(
            "expected 4 late kill pointers, found {}",
            late_kills.len()
        ));
    }
    for ptr in late_kills {
        let count = reg.gates.iter().filter(|g| g.id == ptr.id).count();
        if count != 1 {
            return Err(format!(
                "late kill pointer `{}` expected 1 record, found {count}",
                ptr.id
            ));
        }
    }
    Ok("18 §25.27 kill gates + 4 late kill pointers = 22 traceable".to_owned())
}

fn gate_rows_complete_impl(root: &Path) -> Result<String, String> {
    let (reg, _) = load_register(root)?;
    if AUGUR_GATE_IDS.len() != 24 || AUGUR_GATE_SPECS.len() != 24 {
        return Err("expected 24 §25.27 convergence gates".to_owned());
    }
    for id in AUGUR_GATE_IDS {
        let count = reg.gates.iter().filter(|g| g.id == id).count();
        if count != 1 {
            return Err(format!("gate `{id}` expected 1 record, found {count}"));
        }
    }
    let late_gates: Vec<_> = AUGUR_LATE_POINTERS.iter().filter(|p| !p.is_kill).collect();
    if late_gates.len() != 11 {
        return Err(format!(
            "expected 11 late gate pointers, found {}",
            late_gates.len()
        ));
    }
    for ptr in late_gates {
        let count = reg.gates.iter().filter(|g| g.id == ptr.id).count();
        if count != 1 {
            return Err(format!(
                "late gate pointer `{}` expected 1 record, found {count}",
                ptr.id
            ));
        }
    }
    Ok("24 §25.27 gates + 11 late gate pointers = 35 traceable".to_owned())
}

fn kill_declaration_not_required_before_due_impl(root: &Path) -> Result<String, String> {
    let (reg, _) = load_register(root)?;
    let decls = load_augur_declarations(root)?;
    let controls = load_controls(root)?;

    // 1. At M1, KILL-AUGUR-PHASE (decided M6) with zero owner declarations passes.
    let rep_m1 = check_augur_gates(&reg, &decls, &[], controls.all(), None, MilestoneId::M1);
    if rep_m1.findings.iter().any(|f| f.id == "KILL-AUGUR-PHASE") {
        return Err(format!(
            "KILL-AUGUR-PHASE (M6) should pass at M1 with no owner declaration: {:?}",
            rep_m1.findings
        ));
    }

    // 2. A second owner declaration for KILL-AUGUR-PHASE fails at M1 with `duplicate-kill-owner`.
    let two_decls = vec![
        synthetic_kill_owner_decl("KILL-AUGUR-PHASE"),
        synthetic_kill_owner_decl("KILL-AUGUR-PHASE"),
    ];
    let rep_dup = check_augur_gates(
        &reg,
        &decls,
        &two_decls,
        controls.all(),
        None,
        MilestoneId::M1,
    );
    if !rep_dup
        .findings
        .iter()
        .any(|f| f.id == "KILL-AUGUR-PHASE" && f.code == "duplicate-kill-owner")
    {
        return Err(format!(
            "duplicate owner declaration for KILL-AUGUR-PHASE must fail: {:?}",
            rep_dup.findings
        ));
    }

    // 3. After its M6 exit (at M7), a missing declaration fails with `missing-kill-owner-past-due`.
    let rep_m7 = check_augur_gates(&reg, &decls, &[], controls.all(), None, MilestoneId::M7);
    if !rep_m7
        .findings
        .iter()
        .any(|f| f.id == "KILL-AUGUR-PHASE" && f.code == "missing-kill-owner-past-due")
    {
        return Err(format!(
            "missing owner declaration for KILL-AUGUR-PHASE past M6 must fail: {:?}",
            rep_m7.findings
        ));
    }

    Ok("M1 absent passes, duplicate fails, past-M6 missing fails".to_owned())
}

fn controls_match_registry_impl(root: &Path) -> Result<String, String> {
    let (reg, _) = load_register(root)?;
    let decls = load_augur_declarations(root)?;
    let kill_decls = collect_all_kill_decls(root)?;
    let controls = load_controls(root)?;

    // Live tree passes bidirectional control check.
    let base = check_augur_gates(
        &reg,
        &decls,
        &kill_decls,
        controls.all(),
        None,
        MilestoneId::M1,
    );
    if !base.ok() {
        return Err(format!("live controls mismatch: {:?}", base.findings));
    }

    // Planted scratch control registered against GATE-AUGUR-17 and NOT appended to gates.toml
    // must fail part 8 (`missing-registered-control`).
    let mut extra_controls = controls.all().to_vec();
    extra_controls.push(Control {
        id: "NC-9991".to_owned(),
        seed: "KA-650".to_owned(),
        gate: vec!["GATE-AUGUR-17".to_owned()],
        kind: ControlKind::Mutation,
        target: "frob-mission::codesign::fixed_point".to_owned(),
        defect: "additive-peak rule accepted on bus fixture".to_owned(),
        expect: "GATE-AUGUR-17 fails".to_owned(),
        last_seen: None,
        feature: Some("frob-mission/nc-9991".to_owned()),
        fixture: None,
        due: Some("M4".to_owned()),
        permanent: false,
        state: ControlState::Runnable,
        removed_check: None,
        registered: None,
    });
    let unappended = check_augur_gates(
        &reg,
        &decls,
        &kill_decls,
        &extra_controls,
        None,
        MilestoneId::M1,
    );
    if !unappended
        .findings
        .iter()
        .any(|f| f.id == "GATE-AUGUR-17" && f.code == "missing-registered-control")
    {
        return Err(format!(
            "unappended control against GATE-AUGUR-17 was not caught: {:?}",
            unappended.findings
        ));
    }

    // Once appended to GATE-AUGUR-17's controls list, part 8 passes.
    let mut appended_reg = reg.clone();
    let g17 = appended_reg
        .gates
        .iter_mut()
        .find(|g| g.id == "GATE-AUGUR-17")
        .ok_or("GATE-AUGUR-17 missing")?;
    g17.controls.push("NC-9991".to_owned());
    let appended = check_augur_gates(
        &appended_reg,
        &decls,
        &kill_decls,
        &extra_controls,
        None,
        MilestoneId::M1,
    );
    if !appended.ok() {
        return Err(format!(
            "appended control on GATE-AUGUR-17 should pass, got: {:?}",
            appended.findings
        ));
    }

    Ok("bidirectional controls match verified (unappended rejected, appended accepted)".to_owned())
}

fn carrier_tiers_impl(root: &Path) -> Result<String, String> {
    let (reg, _) = load_register(root)?;
    for id in AUGUR_GATE_IDS {
        let row = reg.get(id).ok_or_else(|| format!("missing {id}"))?;
        if row.tier.is_empty() || row.tier.iter().any(|t| t == "unassigned") {
            return Err(format!("{id}: tier unassigned or empty: {:?}", row.tier));
        }
    }
    for id in AUGUR_CARRIER_G1_GATES {
        let row = reg.get(id).ok_or_else(|| format!("missing {id}"))?;
        for tok in &row.tier {
            let Some((tier, _site)) = parse_tier_spec(tok) else {
                return Err(format!("{id}: invalid tier token `{tok}`"));
            };
            if tier != Tier::G1KnownAnswers || tier.target_name() != "g1_known_answers" {
                return Err(format!(
                    "{id}: expected g1_known_answers tier, got `{tok}` ({})",
                    tier.target_name()
                ));
            }
        }
    }
    Ok("GATE-AUGUR-08, -17, -18, -21, -22 map strictly to g1_known_answers".to_owned())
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

fn run_linkage(_ctx: &mut Ctx) -> Outcome {
    to_outcome(
        "registry::augur_gates::linkage_all_nine_invariants",
        linkage_all_nine_invariants_impl(&active_root()),
    )
}
fn run_claim_reconciliation(_ctx: &mut Ctx) -> Outcome {
    to_outcome(
        "registry::augur_gates::claim_reconciliation",
        claim_reconciliation_impl(&active_root()),
    )
}
fn run_milestone_reconciliation(_ctx: &mut Ctx) -> Outcome {
    to_outcome(
        "registry::augur_gates::milestone_reconciliation",
        milestone_reconciliation_impl(&active_root()),
    )
}
fn run_kill_rows(_ctx: &mut Ctx) -> Outcome {
    to_outcome(
        "registry::augur_gates::kill_rows_complete",
        kill_rows_complete_impl(&active_root()),
    )
}
fn run_gate_rows(_ctx: &mut Ctx) -> Outcome {
    to_outcome(
        "registry::augur_gates::gate_rows_complete",
        gate_rows_complete_impl(&active_root()),
    )
}
fn run_kill_decl_timing(_ctx: &mut Ctx) -> Outcome {
    to_outcome(
        "registry::augur_gates::kill_declaration_not_required_before_due",
        kill_declaration_not_required_before_due_impl(&active_root()),
    )
}
fn run_controls_match(_ctx: &mut Ctx) -> Outcome {
    to_outcome(
        "registry::augur_gates::controls_match_registry",
        controls_match_registry_impl(&active_root()),
    )
}
fn run_carrier_tiers(_ctx: &mut Ctx) -> Outcome {
    to_outcome(
        "registry::augur_gates::carrier_tiers",
        carrier_tiers_impl(&active_root()),
    )
}

fn run_report_entry(_ctx: &mut Ctx) -> Outcome {
    let root = active_root();
    let res = (|| -> Result<String, String> {
        let (reg, _) = load_register(&root)?;
        let decls = load_augur_declarations(&root)?;
        let kill_decls = collect_all_kill_decls(&root)?;
        let controls = load_controls(&root)?;
        let known_beads = load_known_bead_keys(&root)?;
        let rep = check_augur_gates(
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
    to_outcome("augur_gates_report", res)
}

const AUGUR_GATES_FILTER: FilterExtension = FilterExtension {
    name: "augur_gates",
    prefix: "registry::augur_gates",
    resolve: |rest, args, table| {
        if !args.is_empty() {
            return Err(format!(
                "augur_gates filter does not accept extra arguments: {args:?}"
            ));
        }
        let entry_ids: Vec<String> = match rest {
            "" => table
                .entries()
                .iter()
                .filter(|e| e.id.starts_with("registry::augur_gates::"))
                .map(|e| e.id.to_owned())
                .collect(),
            suffix if suffix.starts_with("::") => {
                let target = format!("registry::augur_gates{suffix}");
                table
                    .entries()
                    .iter()
                    .filter(|e| e.id == target)
                    .map(|e| e.id.to_owned())
                    .collect()
            }
            other => {
                return Err(format!(
                    "unknown registry::augur_gates filter suffix `{other}`"
                ));
            }
        };
        if entry_ids.is_empty() {
            return Err(format!(
                "no entries matched registry::augur_gates suffix `{rest}`"
            ));
        }
        Ok(FilterResolution {
            entry_ids,
            count_override: None,
        })
    },
};

/// Extend the G0 `TierTable` with the eight `registry::augur_gates::*` checks and
/// `augur_gates_report`.
pub fn extend(base: TierTable) -> Result<TierTable, TableError> {
    if base.tier() != Tier::G0Laws {
        return Ok(base);
    }
    let mut entries = base.entries().to_vec();
    type Spec = (&'static str, fn(&mut Ctx) -> Outcome);
    let specs: &[Spec] = &[
        (
            "registry::augur_gates::linkage_all_nine_invariants",
            run_linkage,
        ),
        (
            "registry::augur_gates::claim_reconciliation",
            run_claim_reconciliation,
        ),
        (
            "registry::augur_gates::milestone_reconciliation",
            run_milestone_reconciliation,
        ),
        ("registry::augur_gates::kill_rows_complete", run_kill_rows),
        ("registry::augur_gates::gate_rows_complete", run_gate_rows),
        (
            "registry::augur_gates::kill_declaration_not_required_before_due",
            run_kill_decl_timing,
        ),
        (
            "registry::augur_gates::controls_match_registry",
            run_controls_match,
        ),
        ("registry::augur_gates::carrier_tiers", run_carrier_tiers),
        ("augur_gates_report", run_report_entry),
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
    exts.push(AUGUR_GATES_FILTER);
    TierTable::new(Tier::G0Laws, &entries)?
        .with_controls(base.controls())
        .with_extensions(&exts)
}
