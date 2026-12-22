#![deny(unsafe_code)]

//! Reflex chapter gate-register unit and negative-control test suite (`N22c-49`).
//!
//! Run with:
//! `cargo test -p frob-conformance --test gates_reflex`
//!
//! Covers all 23 Reflex convergence gates (`GATE-REFLEX-01`..=`11`, `GATE-GAIT-01`..=`05`,
//! `GATE-SHIELD-01`..=`07`) and all 12 Reflex kill gates (`KILL-BASELINE`, `KILL-RESIDUAL`,
//! `KILL-MPC`, `KILL-GAIT`, `KILL-SKILL`, `KILL-ENERGY`, `KILL-SHIELD`, `KILL-TUBE`,
//! `KILL-SOILLIFT`, `KILL-MPCRECORD`, `KILL-FREEPERIOD`, `KILL-STRIDESEQ`).
//!
//! Supports `FROB_N22C49_ROOT` and `FROB_GATES_FILE` overrides so `scripts/e2e/reflex_gate_register.sh`
//! can run this exact binary against planted scratch copies without touching the live checkout.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use frob_conformance::counterexamples::seed_files::SeedMap;
use frob_conformance::identifiers::SubsystemsRegistry;
use frob_conformance::register::kill::{Amendment, AmendmentField, ScopeKind};
use frob_conformance::register::late::check_one_claim_or_blocked;
use frob_conformance::register::milestones::MilestoneId;
use frob_conformance::register::reflex::{
    REFLEX_CX_IDS, REFLEX_GATE_IDS, REFLEX_GATE_SPECS, REFLEX_KILL_IDS, REFLEX_KILL_SPECS,
    REFLEX_LATE_GATE_IDS, REFLEX_LATE_KILL_IDS, check_reflex_gates, load_reflex_declarations,
    measured_contains_target_wording,
};
use frob_conformance::register::row::{Claim, Status};
use frob_conformance::register::skel::load_known_bead_keys;
use frob_conformance::register::validate::{
    Register, ValidationContext, parse_and_validate_bytes, parse_register_bytes,
};
use frob_conformance::register_agreement::{
    AgreementOptions, RESOLVED_DISCREPANCIES_PATH, ResolvedRegistry, check_agreement,
    collect_crate_gate_decls,
};
use frob_core::contract::{GateDecl, GateRole};
use frob_core::testkit::registry::Controls;

fn active_root() -> PathBuf {
    if let Ok(raw) = env::var("FROB_N22C49_ROOT")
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

/// Test 1 (`N22c-49` Test Plan): exactly 23 convergence gates and 12 kill gates exist in
/// `registries/gates.toml`, every convergence part is `not-run`, `KILL-SHIELD` carries
/// `scope_kind = "morphology"`, and all late Reflex rows appear in `REGISTER.md` main tables.
#[test]
fn reflex_gate_count() -> Result<(), String> {
    let root = active_root();
    let (reg, _) = load_register(&root)?;
    let decls = load_reflex_declarations(&root)?;
    let kill_decls = collect_all_kill_decls(&root)?;
    let controls = load_controls(&root)?;
    let known_beads = load_known_bead_keys(&root)?;

    let report = check_reflex_gates(
        &reg,
        &decls,
        &kill_decls,
        controls.all(),
        known_beads.as_ref(),
        MilestoneId::M1,
    );
    assert!(
        report.ok(),
        "live Reflex gate-register check failed: {:?}",
        report.findings
    );
    assert_eq!(
        report.gates_checked, 23,
        "expected 23 Reflex convergence gates"
    );
    assert_eq!(report.kills_checked, 12, "expected 12 Reflex kill gates");
    assert_eq!(REFLEX_GATE_IDS.len(), 23);
    assert_eq!(REFLEX_KILL_IDS.len(), 12);

    for gid in REFLEX_GATE_IDS {
        let row = reg.get(gid).ok_or_else(|| format!("{gid} missing"))?;
        assert!(!row.parts.is_empty(), "{gid} must have at least one part");
        for (pidx, p) in row.parts.iter().enumerate() {
            assert_eq!(
                p.status,
                Status::NotRun,
                "{gid} part[{pidx}] must be not-run at registration"
            );
        }
    }

    let kill_shield = reg
        .get("KILL-SHIELD")
        .ok_or_else(|| "KILL-SHIELD missing".to_owned())?;
    assert_eq!(
        kill_shield.kill.scope_kind,
        Some(ScopeKind::Morphology),
        "KILL-SHIELD must carry scope_kind = morphology (Round-4 note #2 / N40-03)"
    );

    let reg_md = fs::read_to_string(root.join("docs/delivery/register/REGISTER.md"))
        .map_err(|e| format!("read REGISTER.md: {e}"))?;
    for id in REFLEX_LATE_GATE_IDS
        .iter()
        .chain(REFLEX_LATE_KILL_IDS.iter())
    {
        let needle = format!("| {id} |");
        assert!(
            reg_md.contains(&needle),
            "{id} missing from REGISTER.md main tables"
        );
    }

    Ok(())
}

/// Test 2 (`N22c-49` Test Plan): every Reflex gate carries exactly one of the seven claims,
/// `GATE-REFLEX-11` carries owner-confirmed `fidelity` (not `blocked: claim reading`), and
/// `check_one_claim_or_blocked` passes.
#[test]
fn each_gate_one_claim() -> Result<(), String> {
    let root = active_root();
    let (reg, _) = load_register(&root)?;

    for spec in &REFLEX_GATE_SPECS {
        let row = reg
            .get(spec.id)
            .ok_or_else(|| format!("{} missing", spec.id))?;
        assert_eq!(
            row.claim,
            Some(spec.claim),
            "{} expected claim {}, found {:?}",
            spec.id,
            spec.claim.as_str(),
            row.claim
        );
    }

    let g11 = reg
        .get("GATE-REFLEX-11")
        .ok_or_else(|| "GATE-REFLEX-11 missing".to_owned())?;
    assert_eq!(g11.claim, Some(Claim::Fidelity));
    assert!(
        g11.parts.iter().all(|p| p.status != Status::Blocked),
        "GATE-REFLEX-11 must not be held blocked: claim reading"
    );

    let late_findings = check_one_claim_or_blocked(&reg);
    assert!(
        late_findings.is_empty(),
        "check_one_claim_or_blocked reported findings: {late_findings:?}"
    );
    Ok(())
}

/// Test 3 (`N22c-49` Test Plan): every Reflex gate has >= 1 negative control linked
/// bidirectionally in `controls.toml`, all 21 `N22-CX` plants appear in `seed_map.toml`,
/// and a planted row lacking controls is rejected.
#[test]
fn each_gate_has_negative_control() -> Result<(), String> {
    let root = active_root();
    let (reg, _) = load_register(&root)?;
    let decls = load_reflex_declarations(&root)?;
    let kill_decls = collect_all_kill_decls(&root)?;
    let controls = load_controls(&root)?;
    let (seed_map, found_sm) =
        SeedMap::load(&root).map_err(|e| format!("load seed_map.toml: {e}"))?;
    assert!(found_sm, "seed_map.toml missing");

    for gid in REFLEX_GATE_IDS {
        let row = reg.get(gid).ok_or_else(|| format!("{gid} missing"))?;
        assert!(
            !row.controls.is_empty(),
            "{gid} has empty controls in registries/gates.toml"
        );
        for cid in &row.controls {
            let ctrl = controls
                .all()
                .iter()
                .find(|c| c.id == *cid)
                .ok_or_else(|| format!("{gid} references missing control {cid}"))?;
            assert!(
                ctrl.gate.iter().any(|g| g == gid),
                "{gid} lists {cid}, but {cid}.gate omits {gid}"
            );
        }
    }

    for ctrl in controls.all() {
        for gid in &ctrl.gate {
            if REFLEX_GATE_IDS.contains(&gid.as_str()) {
                let row = reg.get(gid).ok_or_else(|| format!("{gid} missing"))?;
                assert!(
                    row.controls.iter().any(|c| c == &ctrl.id),
                    "{} targets {gid}, but {gid}.controls omits {}",
                    ctrl.id,
                    ctrl.id
                );
            }
        }
    }

    for cx_id in REFLEX_CX_IDS {
        assert!(
            seed_map.all().iter().any(|e| e.seed == cx_id),
            "{cx_id} missing from seed_map.toml"
        );
    }

    // Planted negative control: clearing controls on GATE-REFLEX-01 MUST be rejected.
    let mut planted = reg;
    let g1 = planted
        .gates
        .iter_mut()
        .find(|g| g.id == "GATE-REFLEX-01")
        .ok_or_else(|| "GATE-REFLEX-01 missing".to_owned())?;
    g1.controls.clear();
    let rep = check_reflex_gates(
        &planted,
        &decls,
        &kill_decls,
        controls.all(),
        None,
        MilestoneId::M1,
    );
    assert!(
        rep.findings
            .iter()
            .any(|f| f.id == "GATE-REFLEX-01" && f.code == "missing-controls"),
        "planted gate without control was not rejected: {:?}",
        rep.findings
    );

    Ok(())
}

/// Test 4 (`N22c-49` Test Plan): a `pass` row holding target wording (`"at least"`) or missing
/// commit/command/receipt is rejected.
#[test]
fn pass_requires_measured_values() -> Result<(), String> {
    let root = active_root();
    let (reg, _) = load_register(&root)?;
    let decls = load_reflex_declarations(&root)?;
    let kill_decls = collect_all_kill_decls(&root)?;
    let controls = load_controls(&root)?;

    assert!(measured_contains_target_wording(
        "at least 80% of corpus designs traverse 5 m"
    ));
    assert!(!measured_contains_target_wording(
        "87.5% (35/40) corpus designs traversed 5 m, paired 95% LB 81.2%"
    ));

    // Plant 1: `pass` with target wording `"at least"` in `measured`.
    let mut planted_targets = reg.clone();
    let g2 = planted_targets
        .gates
        .iter_mut()
        .find(|g| g.id == "GATE-REFLEX-02")
        .ok_or_else(|| "GATE-REFLEX-02 missing".to_owned())?;
    g2.parts[0].status = Status::Pass;
    g2.parts[0].measured = "at least 80% of corpus designs traverse 5 m".to_owned();
    g2.parts[0].commit = "deadbeef".to_owned();
    g2.parts[0].command = "scripts/e2e/reflex_corpus_baseline.sh".to_owned();
    g2.parts[0].receipt = "blake3:0123456789abcdef".to_owned();
    let rep1 = check_reflex_gates(
        &planted_targets,
        &decls,
        &kill_decls,
        controls.all(),
        None,
        MilestoneId::M1,
    );
    assert!(
        rep1.findings
            .iter()
            .any(|f| f.id == "GATE-REFLEX-02" && f.code == "pass-with-targets"),
        "planted pass row with 'at least' in measured field was not rejected: {:?}",
        rep1.findings
    );

    // Plant 2: `pass` missing commit/command/receipt/measured.
    let mut planted_empty = reg;
    let g3 = planted_empty
        .gates
        .iter_mut()
        .find(|g| g.id == "GATE-REFLEX-03")
        .ok_or_else(|| "GATE-REFLEX-03 missing".to_owned())?;
    g3.parts[0].status = Status::Pass;
    g3.parts[0].measured.clear();
    g3.parts[0].commit.clear();
    g3.parts[0].command.clear();
    g3.parts[0].receipt.clear();
    g3.parts[0].evidence.clear();
    let rep2 = check_reflex_gates(
        &planted_empty,
        &decls,
        &kill_decls,
        controls.all(),
        None,
        MilestoneId::M1,
    );
    assert!(
        rep2.findings
            .iter()
            .any(|f| f.id == "GATE-REFLEX-03" && f.code == "pass-without-measured")
            && rep2
                .findings
                .iter()
                .any(|f| f.id == "GATE-REFLEX-03" && f.code == "pass-without-receipt")
            && rep2
                .findings
                .iter()
                .any(|f| f.id == "GATE-REFLEX-03" && f.code == "pass-without-commit"),
        "planted pass row missing measurement provenance was not caught: {:?}",
        rep2.findings
    );

    Ok(())
}

/// Test 5 (`N22c-49` Test Plan): editing a gate's `criterion` after a part left `not-run`
/// without a dated threshold amendment preceding the measurement is refused; adding a dated
/// threshold amendment before the measurement date clears the finding.
#[test]
fn threshold_edit_needs_amendment() -> Result<(), String> {
    let root = active_root();
    let (mut reg, _) = load_register(&root)?;
    let mut decls = load_reflex_declarations(&root)?;
    let kill_decls = collect_all_kill_decls(&root)?;
    let controls = load_controls(&root)?;

    // Record GATE-REFLEX-03 as measured `pass` on 2026-12-20, then soften its declared criterion.
    let g3 = reg
        .gates
        .iter_mut()
        .find(|g| g.id == "GATE-REFLEX-03")
        .ok_or_else(|| "GATE-REFLEX-03 missing".to_owned())?;
    g3.parts[0].status = Status::Pass;
    g3.parts[0].measured =
        "chi2 p=0.42; flat-trot drift 1.3% (gauge); null-space dim 4; bias flag fired".to_owned();
    g3.parts[0].commit = "0123456789abcdef".to_owned();
    g3.parts[0].command = "scripts/e2e/control_estimate.sh".to_owned();
    g3.parts[0].receipt = "blake3:abcdef0123456789".to_owned();
    g3.parts[0].recorded.date = "2026-12-20".to_owned();
    g3.parts[0].recorded.session = "verifier-sess".to_owned();
    g3.parts[0].recorded.implemented_by = "author-sess".to_owned();

    let d3 = decls
        .iter_mut()
        .find(|d| d.decl.id == "GATE-REFLEX-03")
        .ok_or_else(|| "GATE-REFLEX-03 declaration missing".to_owned())?;
    d3.decl.chapter.criterion =
        Some("Softened criterion: position drift under 5% of distance on a flat trot.".to_owned());

    // Without amendment -> MUST fail with `threshold-edit-without-amendment`.
    let rep_no_amend = check_reflex_gates(
        &reg,
        &decls,
        &kill_decls,
        controls.all(),
        None,
        MilestoneId::M1,
    );
    assert!(
        rep_no_amend
            .findings
            .iter()
            .any(|f| f.id == "GATE-REFLEX-03" && f.code == "threshold-edit-without-amendment"),
        "edited criterion after measurement without amendment was not refused: {:?}",
        rep_no_amend.findings
    );

    // Amendment dated AFTER measurement -> STILL refused.
    reg.amendments.push(Amendment {
        id: "AMD-REFLEX-LATE".to_owned(),
        gate: "GATE-REFLEX-03".to_owned(),
        field: AmendmentField::Threshold,
        old: "2%".to_owned(),
        new: "5%".to_owned(),
        reason: "post-hoc edit test".to_owned(),
        date: "2026-12-22".to_owned(),
        commit: "11111111".to_owned(),
    });
    let rep_late_amend = check_reflex_gates(
        &reg,
        &decls,
        &kill_decls,
        controls.all(),
        None,
        MilestoneId::M1,
    );
    assert!(
        rep_late_amend
            .findings
            .iter()
            .any(|f| f.id == "GATE-REFLEX-03" && f.code == "threshold-edit-without-amendment"),
        "amendment dated after measurement must still be refused: {:?}",
        rep_late_amend.findings
    );

    // Amendment dated BEFORE measurement -> accepted.
    // The registry ships amendments of its own, so re-date the one pushed above.
    reg.amendments
        .last_mut()
        .expect("AMD-REFLEX-LATE was pushed above")
        .date = "2026-12-19".to_owned();
    let rep_prior_amend = check_reflex_gates(
        &reg,
        &decls,
        &kill_decls,
        controls.all(),
        None,
        MilestoneId::M1,
    );
    assert!(
        !rep_prior_amend
            .findings
            .iter()
            .any(|f| f.id == "GATE-REFLEX-03" && f.code == "threshold-edit-without-amendment"),
        "preceding dated threshold amendment should be accepted: {:?}",
        rep_prior_amend.findings
    );

    Ok(())
}

/// Test 6 (`N22c-49` Test Plan): all 12 Reflex kill gates have ledger records with trigger,
/// fallback, milestone, mode, valid `reads` (including receipt-filter `KILL-RESIDUAL`),
/// existing decision beads, and at most one owner declaration across the workspace.
#[test]
fn kill_rows_have_trigger_fallback_milestone() -> Result<(), String> {
    let root = active_root();
    let (reg, _) = load_register(&root)?;
    let known_beads = load_known_bead_keys(&root)?
        .ok_or_else(|| "could not load bead graph from .beads/issues.jsonl".to_owned())?;
    let collected = collect_crate_gate_decls(&root)?;

    for kspec in &REFLEX_KILL_SPECS {
        let row = reg
            .get(kspec.id)
            .ok_or_else(|| format!("{} missing from registries/gates.toml", kspec.id))?;
        assert!(row.is_kill(), "{} must have kind = kill", kspec.id);
        assert!(
            !row.kill.trigger.as_deref().unwrap_or("").trim().is_empty(),
            "{} missing trigger",
            kspec.id
        );
        assert!(
            !row.kill.fallback.as_deref().unwrap_or("").trim().is_empty(),
            "{} missing fallback",
            kspec.id
        );
        assert_eq!(
            row.kill.decided.as_deref(),
            Some(kspec.decided),
            "{} decided milestone mismatch",
            kspec.id
        );
        assert_eq!(row.kill.mode, kspec.mode, "{} mode mismatch", kspec.id);
        assert_eq!(
            row.kill.scope_kind, kspec.scope_kind,
            "{} scope_kind mismatch",
            kspec.id
        );
        assert!(
            known_beads.contains(kspec.decision_bead),
            "{} decision bead `{}` missing from bead graph",
            kspec.id,
            kspec.decision_bead
        );
        let owners = collected
            .decls
            .iter()
            .filter(|c| c.decl.id == kspec.id && c.decl.role == GateRole::Owner)
            .count();
        assert!(
            owners <= 1,
            "{} has {owners} owner declarations (max 1)",
            kspec.id
        );
    }

    // Verify receipt-filter `reads = ["KILL-RESIDUAL"]` is accepted on KILL-RESIDUAL.
    let mut with_filter = reg;
    let kr = with_filter
        .gates
        .iter_mut()
        .find(|g| g.id == "KILL-RESIDUAL")
        .ok_or_else(|| "KILL-RESIDUAL missing".to_owned())?;
    kr.kill.reads.push("KILL-RESIDUAL".to_owned());
    let decls = load_reflex_declarations(&root)?;
    let kill_decls = collect_all_kill_decls(&root)?;
    let controls = load_controls(&root)?;
    let rep = check_reflex_gates(
        &with_filter,
        &decls,
        &kill_decls,
        controls.all(),
        Some(&known_beads),
        MilestoneId::M1,
    );
    assert!(
        rep.ok(),
        "KILL-RESIDUAL with kill-gate receipt filter read should pass: {:?}",
        rep.findings
    );

    Ok(())
}

/// Test 7 (`N22c-49` Test Plan): every one of the 35 Reflex identifiers appears once in
/// `registries/gates.toml`, and a planted duplicate `GATE-REFLEX-01` record fails load with
/// `duplicate-id`.
#[test]
fn one_record_per_identifier() -> Result<(), String> {
    let root = active_root();
    let (reg, raw_bytes) = load_register(&root)?;

    for id in REFLEX_GATE_IDS.iter().chain(REFLEX_KILL_IDS.iter()) {
        let count = reg.gates.iter().filter(|g| g.id == *id).count();
        assert_eq!(count, 1, "{id} expected exactly 1 record, found {count}");
    }

    let mut dup_text = String::from_utf8(raw_bytes).map_err(|e| format!("gates.toml utf8: {e}"))?;
    dup_text.push_str(
        "\n[[gate]]\nid = \"GATE-REFLEX-01\"\nkind = \"convergence\"\nclaim = \"known-answer\"\nclaim_id = \"GATE-REFLEX-01\"\nsection = \"22.18\"\nthreshold = \"Planted duplicate GATE-REFLEX-01\"\nmilestone = \"M1\"\ntier = [\"G1:referee\"]\ncontrols = []\n\n[[gate.part]]\nmilestone = \"M1\"\nstatus = \"not-run\"\nmeasured = \"\"\nevidence = []\nrecorded = { date = \"\", session = \"\", implemented_by = \"\" }\n",
    );

    let ctx = ValidationContext::default();
    let errs = parse_and_validate_bytes(dup_text.as_bytes(), "planted_duplicate_reflex.toml", &ctx)
        .expect_err("planted duplicate GATE-REFLEX-01 must fail load");
    assert!(
        errs.iter().any(|v| {
            v.reason.contains("duplicate") || v.message.to_ascii_lowercase().contains("duplicate")
        }),
        "planted duplicate failed without duplicate-id reason: {errs:?}"
    );

    Ok(())
}

/// Test 8 (`N22c-49` Test Plan): all 23 Reflex owner declarations across `frob-control`,
/// `frob-gait`, and `frob-shield` agree with `registries/gates.toml` under `N40-09`, match
/// full criteria and `threshold_numbers`, resolve every `measured_by` bead, and verify
/// written measuring scripts (e.g., `scripts/e2e/control_symmetry.sh`).
#[test]
fn declarations_agree_with_records() -> Result<(), String> {
    let root = active_root();
    let (reg, _) = load_register(&root)?;
    let subsystems =
        SubsystemsRegistry::load(&root).map_err(|e| format!("load subsystems.toml: {e}"))?;
    let resolved = ResolvedRegistry::load(&root.join(RESOLVED_DISCREPANCIES_PATH))?;
    let collected = collect_crate_gate_decls(&root)?;
    let known_beads = load_known_bead_keys(&root)?
        .ok_or_else(|| "could not load bead graph from .beads/issues.jsonl".to_owned())?;

    let agreement = check_agreement(
        &reg,
        &subsystems,
        &resolved,
        &collected,
        &AgreementOptions::default(),
    );
    let reflex_findings: Vec<String> = agreement
        .findings
        .iter()
        .filter(|f| {
            matches!(
                f.crate_name.as_str(),
                "frob-control" | "frob-gait" | "frob-shield"
            ) || REFLEX_GATE_IDS.contains(&f.gate_id.as_str())
                || REFLEX_KILL_IDS.contains(&f.gate_id.as_str())
        })
        .map(|f| format!("{}:{} ({}) {}", f.gate_id, f.field, f.reason, f.declared))
        .collect();
    assert!(
        reflex_findings.is_empty(),
        "N40-09 agreement findings on Reflex declarations: {reflex_findings:?}"
    );

    for spec in &REFLEX_GATE_SPECS {
        let owners: Vec<_> = collected
            .decls
            .iter()
            .filter(|c| c.decl.id == spec.id && c.decl.role == GateRole::Owner)
            .collect();
        assert_eq!(
            owners.len(),
            1,
            "{} expected 1 workspace owner declaration, found {}",
            spec.id,
            owners.len()
        );
        assert_eq!(owners[0].crate_name, spec.owner_crate);
        let d = &owners[0].decl;
        assert_eq!(
            d.chapter.criterion.as_deref().map(str::trim),
            Some(spec.full_criterion.trim()),
            "{} criterion mismatch",
            spec.id
        );
        let cvals: Vec<&str> = d
            .chapter
            .criteria
            .iter()
            .map(|c| c.value.as_str())
            .collect();
        let tvals: Vec<&str> = d.threshold_numbers.iter().map(String::as_str).collect();
        assert_eq!(
            cvals, tvals,
            "{} criteria[] values must match threshold_numbers",
            spec.id
        );
        for &bead in spec.measured_by {
            assert!(
                known_beads.contains(bead),
                "{} measured_by bead `{bead}` absent from bead graph",
                spec.id
            );
        }
        assert!(
            spec.script.starts_with("scripts/e2e/") && spec.script.ends_with(".sh"),
            "{} script `{}` must be a canonical scripts/e2e/*.sh path",
            spec.id,
            spec.script
        );
    }

    // Written measuring scripts must exist on disk (AC4: "once written, to an existing script").
    assert!(
        root.join("scripts/e2e/control_symmetry.sh").is_file(),
        "GATE-REFLEX-07 measuring script scripts/e2e/control_symmetry.sh must exist"
    );

    // Determinism: ReflexGatesReport canonical JSON is byte-identical across repeated runs.
    let decls = load_reflex_declarations(&root)?;
    let kill_decls = collect_all_kill_decls(&root)?;
    let controls = load_controls(&root)?;
    let b1 = check_reflex_gates(
        &reg,
        &decls,
        &kill_decls,
        controls.all(),
        Some(&known_beads),
        MilestoneId::M1,
    )
    .canonical_bytes()
    .map_err(|e| format!("canonicalize 1: {e}"))?;
    let b2 = check_reflex_gates(
        &reg,
        &decls,
        &kill_decls,
        controls.all(),
        Some(&known_beads),
        MilestoneId::M1,
    )
    .canonical_bytes()
    .map_err(|e| format!("canonicalize 2: {e}"))?;
    assert_eq!(
        b1.as_bytes(),
        b2.as_bytes(),
        "ReflexGatesReport must be D0 byte-identical"
    );

    Ok(())
}
