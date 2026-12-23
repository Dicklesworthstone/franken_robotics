#![deny(unsafe_code)]

//! G0 host law suite for the Sensorium gate register (`N20b-21`, §20.21, §20.23,
//! §20.24, §20.25, §38.1, §40).
//!
//! Wired into `tests/g0_laws.rs` as `sensorium_gates::*` and `sensorium_gates_report`.
//! Run with:
//! - `cargo test -p frob-conformance --test g0_laws -- sensorium_gates`
//! - `cargo test -p frob-conformance --test g0_laws -- sensorium_gates_report`
//!
//! Determinism class D0; prints nothing directly (rule L-7); zero `unsafe`.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use frob_conformance::controls::{ControlReason, check_registry};
use frob_conformance::gates_v0::GateRegistry;
use frob_conformance::identifiers::SubsystemsRegistry;
use frob_conformance::register::milestones::MilestoneId;
use frob_conformance::register::row::Status;
use frob_conformance::register::sensorium::{
    SENSORIUM_GATE_IDS, SENSORIUM_GATE_SPECS, SENSORIUM_KILL_IDS, SENSORIUM_LATE_GATE_IDS,
    check_no_duplicate_sensorium_plants, check_sensorium_gates, check_sensorium_part_recorders,
    load_sensorium_declarations, sensorium_due_report, validate_sensorium_receipt,
};
use frob_conformance::register::validate::{
    Register, ValidationContext, parse_and_validate_bytes, parse_register_bytes,
};
use frob_conformance::register_agreement::{
    AgreementOptions, RESOLVED_DISCREPANCIES_PATH, ResolvedRegistry, check_agreement,
    collect_crate_gate_decls,
};
use frob_conformance::tiers::{
    Budget, Ctx, Entry, FilterExtension, FilterResolution, GauntletReceipt, Measured, Milestone,
    Outcome, ReceiptCounts, ReceiptEntry, ReceiptMeasured, Site, TableError, Tier, TierTable,
};
use frob_core::evidence::DetClass;
use frob_core::stack::BUILT_UNDER;
use frob_core::testkit::registry::{Control, ControlKind, ControlState, Controls};

fn active_root() -> PathBuf {
    if let Ok(raw) = env::var("FROB_N20B21_ROOT")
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

fn twenty_two_rows_present_impl(root: &Path) -> Result<String, String> {
    let (reg, raw_bytes) = load_register(root)?;
    let decls = load_sensorium_declarations(root)?;
    let controls = load_controls(root)?;

    for id in SENSORIUM_GATE_IDS.iter().chain(SENSORIUM_KILL_IDS.iter()) {
        let count = reg.gates.iter().filter(|g| g.id == *id).count();
        if count != 1 {
            return Err(format!(
                "expected exactly 1 record for `{id}`, found {count}"
            ));
        }
    }

    let report = check_sensorium_gates(&reg, &decls, &controls);
    if !report.ok() {
        return Err(format!(
            "live Sensorium register audit failed: {:?}",
            report.findings
        ));
    }

    // Negative control: planted second record for GATE-SENS-01 fails with `duplicate-id`.
    let mut dup_reg = reg.clone();
    let first = dup_reg
        .get("GATE-SENS-01")
        .ok_or("GATE-SENS-01 missing")?
        .clone();
    dup_reg.gates.push(first);
    let dup_rep = check_sensorium_gates(&dup_reg, &decls, &controls);
    if !dup_rep
        .findings
        .iter()
        .any(|f| f.id == "GATE-SENS-01" && f.code == "duplicate-id")
    {
        return Err(format!(
            "planted duplicate GATE-SENS-01 was not rejected with duplicate-id: {:?}",
            dup_rep.findings
        ));
    }

    // Also verify raw TOML validator refuses duplicate GATE-SENS-01 block.
    let raw_str = String::from_utf8(raw_bytes).map_err(|e| format!("utf8 gates.toml: {e}"))?;
    let dup_block = r#"

[[gate]]
id = "GATE-SENS-01"
kind = "convergence"
claim = "known-answer"
claim_id = "GATE-SENS-01"
section = "20.21"
threshold = "Duplicate planted record"
milestone = "M2"
tier = ["G1:host"]
controls = ["NC-1505"]

[[gate.part]]
milestone = "M2"
status = "not-run"
measured = ""
evidence = []
recorded = { date = "", session = "", implemented_by = "" }
"#;
    let mutated = format!("{raw_str}{dup_block}");
    match parse_and_validate_bytes(
        mutated.as_bytes(),
        "scratch/gates_dup.toml",
        &ValidationContext::default(),
    ) {
        Ok(_) => return Err("raw validator accepted planted duplicate GATE-SENS-01".to_owned()),
        Err(errs) => {
            if !errs.iter().any(|e| e.to_string().contains("GATE-SENS-01")) {
                return Err(format!(
                    "raw duplicate refusal did not name GATE-SENS-01: {errs:?}"
                ));
            }
        }
    }

    Ok(
        "22 Sensorium rows present once each (18 gates + 4 kills); duplicate GATE-SENS-01 refused"
            .to_owned(),
    )
}

fn every_row_has_control_impl(root: &Path) -> Result<String, String> {
    let (reg, _) = load_register(root)?;
    let controls = load_controls(root)?;
    let gates_v0 =
        GateRegistry::load(root).map_err(|e| format!("GateRegistry::load failed: {e}"))?;

    for spec in &SENSORIUM_GATE_SPECS {
        let row = reg
            .get(spec.id)
            .ok_or_else(|| format!("missing gate {}", spec.id))?;
        if row.controls.is_empty() {
            return Err(format!("{} has no registered control", spec.id));
        }
        for cid in &row.controls {
            let ctrl = controls
                .get(cid)
                .ok_or_else(|| format!("{} control `{cid}` absent from controls.toml", spec.id))?;
            if !ctrl.gate.iter().any(|g| g == spec.id) {
                return Err(format!(
                    "control `{cid}` does not link back to `{}`",
                    spec.id
                ));
            }
        }
        if row.tier.is_empty() || row.tier.iter().any(|t| t == "unassigned") {
            return Err(format!("{} has unassigned tier {:?}", spec.id, row.tier));
        }
    }

    // Confirm BD-025 registry check emits zero findings for any Sensorium gate.
    let reg_report = check_registry(&gates_v0, &controls);
    let sens_findings: Vec<_> = reg_report
        .findings
        .iter()
        .filter(|f| f.record.starts_with("GATE-SENS-") || f.detail.contains("GATE-SENS-"))
        .collect();
    if !sens_findings.is_empty() {
        return Err(format!(
            "BD-025 check_registry reported Sensorium findings: {sens_findings:?}"
        ));
    }

    Ok(
        "all 18 GATE-SENS rows carry concrete tiers and bidirectionally linked NC controls"
            .to_owned(),
    )
}

fn removing_control_rejected_impl(root: &Path) -> Result<String, String> {
    let (reg, _) = load_register(root)?;
    let decls = load_sensorium_declarations(root)?;
    let controls = load_controls(root)?;

    // Planted copy with GATE-SENS-01 controls stripped.
    let mut stripped = reg.clone();
    let g1 = stripped
        .gates
        .iter_mut()
        .find(|g| g.id == "GATE-SENS-01")
        .ok_or("GATE-SENS-01 missing")?;
    g1.controls.clear();

    let rep = check_sensorium_gates(&stripped, &decls, &controls);
    if !rep
        .findings
        .iter()
        .any(|f| f.id == "GATE-SENS-01" && f.code == "no-control")
    {
        return Err(format!(
            "stripping controls from GATE-SENS-01 was not rejected with no-control: {:?}",
            rep.findings
        ));
    }

    // Also verify BD-025 `check_registry` rejects a GateRegistry where GATE-SENS-01 has controls = [].
    let raw = fs::read_to_string(root.join("registries/gates.toml"))
        .map_err(|e| format!("read registries/gates.toml: {e}"))?;
    let needle = "id = \"GATE-SENS-01\"\nkind = \"convergence\"\nclaim = \"known-answer\"\nclaim_id = \"GATE-SENS-01\"\nsection = \"20.21\"\nthreshold = \"Depth against analytic scenes within 1 mm plus the brick bound; the three IMU cases of §20.5 and the turntable case; lidar beam geometry and instants match the pattern definition.\"\nmilestone = \"M2\"\ntier = [\"G1:host\", \"G1:referee\", \"G1:cuda\", \"G1:metal\"]\ncontrols = [\"NC-1505\", \"NC-1506\"]";
    let replacement = "id = \"GATE-SENS-01\"\nkind = \"convergence\"\nclaim = \"known-answer\"\nclaim_id = \"GATE-SENS-01\"\nsection = \"20.21\"\nthreshold = \"Depth against analytic scenes within 1 mm plus the brick bound; the three IMU cases of §20.5 and the turntable case; lidar beam geometry and instants match the pattern definition.\"\nmilestone = \"M2\"\ntier = [\"G1:host\", \"G1:referee\", \"G1:cuda\", \"G1:metal\"]\ncontrols = []";
    if !raw.contains(needle) {
        return Err("GATE-SENS-01 block not found for negative-control strip".to_owned());
    }
    let mutated_gates =
        GateRegistry::parse_str(&raw.replacen(needle, replacement, 1), "scratch/gates.toml")
            .map_err(|e| format!("parse mutated gates.toml: {e}"))?;
    let bd025_rep = check_registry(&mutated_gates, &controls);
    let caught = bd025_rep
        .findings
        .iter()
        .any(|f| f.reason == ControlReason::OneWayLink || f.reason == ControlReason::NoControl);
    if !caught {
        return Err(format!(
            "BD-025 check_registry did not reject removed control on GATE-SENS-01: {:?}",
            bd025_rep.findings
        ));
    }

    Ok("removing control from GATE-SENS-01 rejected by Sensorium audit (no-control) and BD-025 check_registry".to_owned())
}

fn no_duplicate_plant_impl(root: &Path) -> Result<String, String> {
    let controls = load_controls(root)?;

    let live_findings = check_no_duplicate_sensorium_plants(controls.all());
    if !live_findings.is_empty() {
        return Err(format!(
            "live controls.toml has duplicate Sensorium plants: {live_findings:?}"
        ));
    }

    // Negative control required by N20b-21: a planted second record for `sched-every-13th`
    // with `seed = "GATE-SENS-04"` beside NC-1487 (CX-200) must be rejected.
    let mut dup_list = controls.all().to_vec();
    dup_list.push(Control {
        id: "NC-9999".to_owned(),
        seed: "GATE-SENS-04".to_owned(),
        gate: vec!["GATE-SENS-04".to_owned()],
        kind: ControlKind::Mutation,
        target: "BD-078:sched-every-13th".to_owned(),
        defect: "Duplicate planted record for sched-every-13th".to_owned(),
        expect: "GATE-SENS-04 fails: 616 decisions instead of 600".to_owned(),
        last_seen: None,
        feature: Some("sched-every-13th".to_owned()),
        fixture: None,
        due: Some("M1".to_owned()),
        permanent: false,
        state: ControlState::Obligation,
        removed_check: None,
        registered: None,
    });
    let dup_findings = check_no_duplicate_sensorium_plants(&dup_list);
    if !dup_findings
        .iter()
        .any(|f| f.code == "duplicate-plant" && f.detail.contains("sched-every-13th"))
    {
        return Err(format!(
            "planted duplicate sched-every-13th with seed=GATE-SENS-04 was not rejected: {dup_findings:?}"
        ));
    }

    Ok(
        "no duplicate Sensorium plants on live tree; planted duplicate sched-every-13th rejected"
            .to_owned(),
    )
}

fn milestone_splits_match_register_impl(root: &Path) -> Result<String, String> {
    let (reg, _) = load_register(root)?;
    let decls = load_sensorium_declarations(root)?;

    // Explicit split checks named by N20b-21 test plan:
    // GATE-SENS-04, -05, -12 have M1 (CPU) and M2 (every tier); -08 and -09 have M1 and M3.
    for id in ["GATE-SENS-04", "GATE-SENS-05", "GATE-SENS-12"] {
        let row = reg.get(id).ok_or_else(|| format!("missing {id}"))?;
        let parts: Vec<(&str, &str)> = row
            .parts
            .iter()
            .map(|p| (p.milestone.as_str(), p.scope.as_deref().unwrap_or("")))
            .collect();
        if parts != [("M1", "CPU"), ("M2", "every tier")] {
            return Err(format!("{id} register split mismatch: {parts:?}"));
        }
    }
    for id in ["GATE-SENS-08", "GATE-SENS-09"] {
        let row = reg.get(id).ok_or_else(|| format!("missing {id}"))?;
        let ms: Vec<&str> = row.parts.iter().map(|p| p.milestone.as_str()).collect();
        if ms != ["M1", "M3"] {
            return Err(format!("{id} register split mismatch: {ms:?}"));
        }
    }

    // Confirm discrepancy notes required by Acceptance Criterion 7 are carried on GATE-SENS-08 & -13.
    for (id, needle) in [
        ("GATE-SENS-08", "docking rows"),
        ("GATE-SENS-13", "327 of 344"),
    ] {
        let d = decls
            .iter()
            .find(|x| x.id == id)
            .ok_or_else(|| format!("declaration for {id} missing"))?;
        let notes = d.chapter.notes.as_deref().unwrap_or("");
        if !notes.contains(needle) {
            return Err(format!("{id} declaration notes missing `{needle}`"));
        }
    }

    // Cross-check all 18 declarations through N40-09 `register_agreement`.
    let subs = SubsystemsRegistry::load(root).map_err(|e| format!("load subsystems.toml: {e}"))?;
    let resolved = ResolvedRegistry::load(&root.join(RESOLVED_DISCREPANCIES_PATH))
        .map_err(|e| format!("load resolved_discrepancies.toml: {e}"))?;
    let collected = collect_crate_gate_decls(root)?;
    let ag = check_agreement(
        &reg,
        &subs,
        &resolved,
        &collected,
        &AgreementOptions::default(),
    );
    let sens_ag: Vec<_> = ag
        .findings
        .iter()
        .filter(|f| f.gate_id.starts_with("GATE-SENS-") || f.crate_name == "frob-sense")
        .collect();
    if !sens_ag.is_empty() {
        return Err(format!(
            "N40-09 register_agreement findings on Sensorium: {sens_ag:?}"
        ));
    }

    Ok("milestone splits (-04/-05/-12 M1/M2, -08/-09 M1/M3), discrepancy notes, and N40-09 agreement pass".to_owned())
}

fn late_gates_present_impl(root: &Path) -> Result<String, String> {
    let (reg, _) = load_register(root)?;
    let decls = load_sensorium_declarations(root)?;
    let controls = load_controls(root)?;

    for id in SENSORIUM_LATE_GATE_IDS
        .iter()
        .chain(["KILL-VISIBILITY"].iter())
    {
        if reg.get(id).is_none() {
            return Err(format!(
                "late Sensorium row `{id}` missing from registries/gates.toml"
            ));
        }
    }
    for id in SENSORIUM_LATE_GATE_IDS {
        if !decls.iter().any(|d| d.id == id) {
            return Err(format!(
                "late Sensorium owner declaration `{id}` missing from crates/frob-sense/contract.toml"
            ));
        }
    }

    // Negative control: removing GATE-SENS-18 must fail naming GATE-SENS-18.
    let mut missing = reg.clone();
    missing.gates.retain(|g| g.id != "GATE-SENS-18");
    let rep = check_sensorium_gates(&missing, &decls, &controls);
    if !rep
        .findings
        .iter()
        .any(|f| f.id == "GATE-SENS-18" && f.code == "missing-row")
    {
        return Err(format!(
            "removing GATE-SENS-18 was not caught: {:?}",
            rep.findings
        ));
    }

    Ok("late gates GATE-SENS-15..18 and KILL-VISIBILITY present; deletion caught".to_owned())
}

fn one_recorder_per_part_impl(root: &Path) -> Result<String, String> {
    let decls = load_sensorium_declarations(root)?;

    let live = check_sensorium_part_recorders(&decls);
    if !live.is_empty() {
        return Err(format!("live part recorder check failed: {live:?}"));
    }

    // Negative control A: two recorders on one part rejected.
    let mut two_rec = decls.clone();
    let g4 = two_rec
        .iter_mut()
        .find(|d| d.id == "GATE-SENS-04")
        .ok_or("GATE-SENS-04 decl missing")?;
    g4.chapter.notes = Some("recorded_by: M1=N20a-44+BD-078, M2=BD-189.".to_owned());
    let two_findings = check_sensorium_part_recorders(&two_rec);
    if !two_findings
        .iter()
        .any(|f| f.id == "GATE-SENS-04" && f.code == "recorder-count-invalid")
    {
        return Err(format!(
            "two recorders for GATE-SENS-04 M1 were not rejected: {two_findings:?}"
        ));
    }

    // Negative control B: zero recorders on a part rejected.
    let mut zero_rec = decls.clone();
    let g5 = zero_rec
        .iter_mut()
        .find(|d| d.id == "GATE-SENS-05")
        .ok_or("GATE-SENS-05 decl missing")?;
    g5.chapter.notes = Some("M1 CPU and M2 every tier.".to_owned());
    let zero_findings = check_sensorium_part_recorders(&zero_rec);
    if !zero_findings
        .iter()
        .any(|f| f.id == "GATE-SENS-05" && f.code == "missing-recorder")
    {
        return Err(format!(
            "missing recorder on GATE-SENS-05 was not rejected: {zero_findings:?}"
        ));
    }

    // Negative control C: recorder absent from measured_by rejected.
    let mut not_in_meas = decls;
    let g1 = not_in_meas
        .iter_mut()
        .find(|d| d.id == "GATE-SENS-01")
        .ok_or("GATE-SENS-01 decl missing")?;
    g1.chapter.measured_by.retain(|b| b != "N20b-22");
    let nim_findings = check_sensorium_part_recorders(&not_in_meas);
    if !nim_findings
        .iter()
        .any(|f| f.id == "GATE-SENS-01" && f.code == "recorder-not-in-measured-by")
    {
        return Err(format!(
            "recorder outside measured_by was not rejected: {nim_findings:?}"
        ));
    }

    Ok("all 23 milestone parts name exactly 1 recorder in measured_by; 2-recorder, 0-recorder, and outside-measured_by plants rejected".to_owned())
}

fn synthetic_receipt(commit: &str, fp: &str, measured_val: Option<&str>) -> GauntletReceipt {
    GauntletReceipt {
        schema: "frob.gauntlet.receipt/1".to_owned(),
        tier: Tier::G1KnownAnswers,
        filter: "GATE-SENS-04".to_owned(),
        commit: commit.to_owned(),
        dirty: false,
        toolchain: "rustc 1.90.0".to_owned(),
        fingerprint: fp.to_owned(),
        seed: 42,
        profile: "dev".to_owned(),
        started: "2026-12-20T00:00:00Z".to_owned(),
        wall_ms: 120,
        entries: vec![ReceiptEntry {
            id: "ka:KA-471@host".to_owned(),
            site: Site::Host,
            outcome: "pass".to_owned(),
            measured: measured_val.map(|v| ReceiptMeasured {
                class: None,
                parity: None,
                name: "decisions_in_20s".to_owned(),
                value: v.to_owned(),
                unit: "decisions".to_owned(),
                threshold: "600".to_owned(),
            }),
            first_diff: None,
            determinism: Some(DetClass::D0Exact),
            synthetic: false,
            reduced: None,
        }],
        controls: Vec::new(),
        gates: Vec::new(),
        counts: ReceiptCounts {
            known_answers: None,
            pass: 1,
            fail: 0,
            refused: 0,
            skipped: 0,
            obligations: 0,
        },
        session: "session:test-recorder".to_owned(),
        stack_receipt: format!("sr:{}", BUILT_UNDER.receipt),
        stack_dev: BUILT_UNDER.dev,
        build_identity: "dev-salt".to_owned(),
        planted: None,
    }
}

fn receipt_without_measured_values_rejected_impl(root: &Path) -> Result<String, String> {
    let (reg, _) = load_register(root)?;
    let decls = load_sensorium_declarations(root)?;
    let controls = load_controls(root)?;

    let g4 = reg.get("GATE-SENS-04").ok_or("GATE-SENS-04 missing")?;
    let target_text = g4.threshold.as_deref().unwrap_or("");

    // Positive control: complete receipt with measured value passes.
    let good = synthetic_receipt("deadbeef", "arm64-apple-darwin-m5", Some("600"));
    validate_sensorium_receipt(&good, Some(target_text))
        .map_err(|f| format!("valid receipt unexpectedly rejected: {f:?}"))?;

    // Negative control A: receipt without measured values rejected.
    let no_meas = synthetic_receipt("deadbeef", "arm64-apple-darwin-m5", None);
    match validate_sensorium_receipt(&no_meas, Some(target_text)) {
        Err(f) if f.code == "receipt-missing-measured-values" => {}
        other => {
            return Err(format!(
                "receipt without measured values was not rejected: {other:?}"
            ));
        }
    }

    // Negative control B: receipt repeating target text verbatim rejected.
    let copied = synthetic_receipt("deadbeef", "arm64-apple-darwin-m5", Some(target_text));
    match validate_sensorium_receipt(&copied, Some(target_text)) {
        Err(f) if f.code == "receipt-copied-target-text" => {}
        other => {
            return Err(format!(
                "receipt repeating target text was not rejected: {other:?}"
            ));
        }
    }

    // Negative control C: receipt missing commit or hardware fingerprint rejected.
    let no_commit = synthetic_receipt("", "arm64-apple-darwin-m5", Some("600"));
    match validate_sensorium_receipt(&no_commit, Some(target_text)) {
        Err(f) if f.code == "receipt-missing-commit" => {}
        other => return Err(format!("receipt without commit not rejected: {other:?}")),
    }
    let no_fp = synthetic_receipt("deadbeef", "", Some("600"));
    match validate_sensorium_receipt(&no_fp, Some(target_text)) {
        Err(f) if f.code == "receipt-missing-hardware-fingerprint" => {}
        other => {
            return Err(format!(
                "receipt without hardware fingerprint not rejected: {other:?}"
            ));
        }
    }

    // Negative control D: register part marked pass with verbatim threshold text rejected.
    let mut bad_reg = reg.clone();
    let part = &mut bad_reg
        .gates
        .iter_mut()
        .find(|g| g.id == "GATE-SENS-04")
        .ok_or("GATE-SENS-04 missing")?
        .parts[0];
    part.status = Status::Pass;
    part.measured = target_text.to_owned();
    let bad_rep = check_sensorium_gates(&bad_reg, &decls, &controls);
    if !bad_rep
        .findings
        .iter()
        .any(|f| f.id == "GATE-SENS-04" && f.code == "pass-copied-threshold")
    {
        return Err(format!(
            "copied-threshold PASS on GATE-SENS-04 was not rejected: {:?}",
            bad_rep.findings
        ));
    }

    Ok("receipt validation rejects missing measured values, verbatim target copy, missing commit/fingerprint, and copied-threshold PASS".to_owned())
}

fn report_lists_due_unmeasured_rows_impl(root: &Path) -> Result<String, String> {
    let (reg, _) = load_register(root)?;

    // M1 has 5 due parts: GATE-SENS-04, -05, -08, -09, -12.
    let m1 = sensorium_due_report(&reg, MilestoneId::M1);
    let m1_due_ids: Vec<&str> = m1
        .due_unmeasured()
        .iter()
        .map(|p| p.gate_id.as_str())
        .collect();
    if m1_due_ids
        != [
            "GATE-SENS-04",
            "GATE-SENS-05",
            "GATE-SENS-08",
            "GATE-SENS-09",
            "GATE-SENS-12",
        ]
    {
        return Err(format!("unexpected M1 due unmeasured list: {m1_due_ids:?}"));
    }
    if m1.exit_ready()
        || m1.measured_count != 0
        || m1.due_not_run_count != 5
        || m1.not_yet_due_count != 18
    {
        return Err(format!(
            "M1 due counts mismatch: measured={} due_not_run={} not_yet_due={}",
            m1.measured_count, m1.due_not_run_count, m1.not_yet_due_count
        ));
    }

    // M2: 5 M1 parts + 10 M2 parts = 15 due, 8 not yet due.
    let m2 = sensorium_due_report(&reg, MilestoneId::M2);
    if m2.due_not_run_count != 15 || m2.not_yet_due_count != 8 {
        return Err(format!(
            "M2 due counts mismatch: due_not_run={} not_yet_due={}",
            m2.due_not_run_count, m2.not_yet_due_count
        ));
    }

    // M3: 15 + 7 M3 parts = 22 due, 1 not yet due (GATE-SENS-17 at M4).
    let m3 = sensorium_due_report(&reg, MilestoneId::M3);
    if m3.due_not_run_count != 22 || m3.not_yet_due_count != 1 {
        return Err(format!(
            "M3 due counts mismatch: due_not_run={} not_yet_due={}",
            m3.due_not_run_count, m3.not_yet_due_count
        ));
    }

    // M4: all 23 parts due, 0 not yet due.
    let m4 = sensorium_due_report(&reg, MilestoneId::M4);
    if m4.due_not_run_count != 23 || m4.not_yet_due_count != 0 {
        return Err(format!(
            "M4 due counts mismatch: due_not_run={} not_yet_due={}",
            m4.due_not_run_count, m4.not_yet_due_count
        ));
    }

    // Positive check: once all 5 M1 parts record receipts, M1 exit_ready becomes true.
    let mut m1_done = reg;
    for gid in [
        "GATE-SENS-04",
        "GATE-SENS-05",
        "GATE-SENS-08",
        "GATE-SENS-09",
        "GATE-SENS-12",
    ] {
        let g = m1_done
            .gates
            .iter_mut()
            .find(|r| r.id == gid)
            .ok_or_else(|| format!("missing {gid}"))?;
        g.parts[0].status = Status::Pass;
        g.parts[0].measured = format!("measured ok for {gid} M1");
        g.parts[0]
            .evidence
            .push("receipt:0123456789abcdef".to_owned());
    }
    let m1_after = sensorium_due_report(&m1_done, MilestoneId::M1);
    if !m1_after.exit_ready() || m1_after.measured_count != 5 || m1_after.due_not_run_count != 0 {
        return Err(format!(
            "M1 exit_ready should be true after recording all 5 M1 parts: measured={} due_not_run={}",
            m1_after.measured_count, m1_after.due_not_run_count
        ));
    }

    Ok("due-unmeasured exit counts exact across M1(5/18), M2(15/8), M3(22/1), M4(23/0); exit_ready clears when measured".to_owned())
}

fn sensorium_gates_report_impl(root: &Path) -> Result<String, String> {
    let (reg, _) = load_register(root)?;
    let ms = match env::var("FROB_SENSORIUM_MILESTONE") {
        Ok(raw) if !raw.trim().is_empty() => MilestoneId::parse(raw.trim())
            .ok_or_else(|| format!("invalid FROB_SENSORIUM_MILESTONE `{raw}`"))?,
        _ => MilestoneId::M1,
    };
    let rep = sensorium_due_report(&reg, ms);
    if env::var("FROB_SENSORIUM_REQUIRE_EXIT_READY").as_deref() == Ok("1") && !rep.exit_ready() {
        return Err(format!(
            "{} exit blocked: {} due Sensorium parts lack receipts\n{}",
            rep.milestone,
            rep.due_not_run_count,
            rep.render_lines()
        ));
    }
    Ok(format!(
        "milestone={} measured={} due_not_run={} not_yet_due={}",
        rep.milestone, rep.measured_count, rep.due_not_run_count, rep.not_yet_due_count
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

fn run_twenty_two(_: &mut Ctx) -> Outcome {
    to_outcome(
        "sensorium_gates::twenty_two_rows_present",
        twenty_two_rows_present_impl(&active_root()),
    )
}
fn run_every_control(_: &mut Ctx) -> Outcome {
    to_outcome(
        "sensorium_gates::every_row_has_control",
        every_row_has_control_impl(&active_root()),
    )
}
fn run_remove_rejected(_: &mut Ctx) -> Outcome {
    to_outcome(
        "sensorium_gates::removing_control_rejected",
        removing_control_rejected_impl(&active_root()),
    )
}
fn run_no_dup_plant(_: &mut Ctx) -> Outcome {
    to_outcome(
        "sensorium_gates::no_duplicate_plant",
        no_duplicate_plant_impl(&active_root()),
    )
}
fn run_milestone_splits(_: &mut Ctx) -> Outcome {
    to_outcome(
        "sensorium_gates::milestone_splits_match_register",
        milestone_splits_match_register_impl(&active_root()),
    )
}
fn run_late_gates(_: &mut Ctx) -> Outcome {
    to_outcome(
        "sensorium_gates::late_gates_present",
        late_gates_present_impl(&active_root()),
    )
}
fn run_one_recorder(_: &mut Ctx) -> Outcome {
    to_outcome(
        "sensorium_gates::one_recorder_per_part",
        one_recorder_per_part_impl(&active_root()),
    )
}
fn run_receipt_rejected(_: &mut Ctx) -> Outcome {
    to_outcome(
        "sensorium_gates::receipt_without_measured_values_rejected",
        receipt_without_measured_values_rejected_impl(&active_root()),
    )
}
fn run_due_report_check(_: &mut Ctx) -> Outcome {
    to_outcome(
        "sensorium_gates::report_lists_due_unmeasured_rows",
        report_lists_due_unmeasured_rows_impl(&active_root()),
    )
}
fn run_report_entry(_: &mut Ctx) -> Outcome {
    to_outcome(
        "sensorium_gates_report",
        sensorium_gates_report_impl(&active_root()),
    )
}

/// Filter extension enabling `g0_laws -- sensorium_gates` and `g0_laws -- sensorium_gates_report`.
pub const SENSORIUM_GATES_FILTER: FilterExtension = FilterExtension {
    name: "sensorium_gates",
    prefix: "sensorium_gates",
    resolve: |rest, args, table| {
        if !args.is_empty() {
            return Err(format!(
                "sensorium_gates filter does not accept extra arguments: {args:?}"
            ));
        }
        let entry_ids: Vec<String> = match rest {
            "" => table
                .entries()
                .iter()
                .filter(|e| e.id.starts_with("sensorium_gates::"))
                .map(|e| e.id.to_owned())
                .collect(),
            "_report" => table
                .entries()
                .iter()
                .filter(|e| e.id == "sensorium_gates_report")
                .map(|e| e.id.to_owned())
                .collect(),
            suffix if suffix.starts_with("::") => {
                let target = format!("sensorium_gates{suffix}");
                table
                    .entries()
                    .iter()
                    .filter(|e| e.id == target)
                    .map(|e| e.id.to_owned())
                    .collect()
            }
            other => {
                return Err(format!("unknown sensorium_gates filter suffix `{other}`"));
            }
        };
        Ok(FilterResolution {
            entry_ids,
            count_override: None,
        })
    },
};

/// Extend the G0 `TierTable` with the nine `sensorium_gates` checks and `sensorium_gates_report`.
pub fn extend(base: TierTable) -> Result<TierTable, TableError> {
    if base.tier() != Tier::G0Laws {
        return Ok(base);
    }
    let mut entries = base.entries().to_vec();
    type Spec = (&'static str, fn(&mut Ctx) -> Outcome);
    let specs: &[Spec] = &[
        ("sensorium_gates::twenty_two_rows_present", run_twenty_two),
        ("sensorium_gates::every_row_has_control", run_every_control),
        (
            "sensorium_gates::removing_control_rejected",
            run_remove_rejected,
        ),
        ("sensorium_gates::no_duplicate_plant", run_no_dup_plant),
        (
            "sensorium_gates::milestone_splits_match_register",
            run_milestone_splits,
        ),
        ("sensorium_gates::late_gates_present", run_late_gates),
        ("sensorium_gates::one_recorder_per_part", run_one_recorder),
        (
            "sensorium_gates::receipt_without_measured_values_rejected",
            run_receipt_rejected,
        ),
        (
            "sensorium_gates::report_lists_due_unmeasured_rows",
            run_due_report_check,
        ),
        ("sensorium_gates_report", run_report_entry),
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
    exts.push(SENSORIUM_GATES_FILTER);
    TierTable::new(Tier::G0Laws, &entries)?
        .with_controls(base.controls())
        .with_extensions(&exts)
}
