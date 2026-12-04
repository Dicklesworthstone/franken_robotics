#![deny(unsafe_code)]

//! Habitat gate register consistency tests (`N19c-29`, §19.19, §40.2, §40.4, §40.6,
//! §40.8, §40.9).
//!
//! `habitat_gates_consistent` reads `registries/gates.toml` by default or the path in
//! `FROB_GATES_FILE` when set (used by `scripts/e2e/habitat_gates_status.sh` to inject
//! planted scratch registers), and prints one line per row under `--nocapture`.

use std::env;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use frob_conformance::identifiers::SubsystemsRegistry;
use frob_conformance::reasons::workspace_root;
use frob_conformance::register::habitat::{
    HABITAT_GATE_IDS, HABITAT_GATE_SPECS, HABITAT_KILL_IDS, HABITAT_KILL_SPECS,
    HabitatAuditOptions, check_habitat_gates, load_habitat_declarations,
};
use frob_conformance::register::kill::{KillDecision, KillOutcome};
use frob_conformance::register::milestones::MilestoneId;
use frob_conformance::register::row::Status;
use frob_conformance::register::validate::{Register, parse_register_bytes};
use frob_conformance::register_agreement::{
    AgreementOptions, RESOLVED_DISCREPANCIES_PATH, ResolvedRegistry, check_agreement,
    collect_crate_gate_decls,
};
use frob_core::testkit::registry::Controls;

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn load_register_from_env_or_live() -> Register {
    let path = match env::var("FROB_GATES_FILE") {
        Ok(p) if !p.trim().is_empty() => PathBuf::from(p),
        _ => workspace_root().join("registries/gates.toml"),
    };
    let bytes = fs::read(&path).expect("read FROB_GATES_FILE or registries/gates.toml");
    parse_register_bytes(&bytes, &path.display().to_string())
        .expect("parse FROB_GATES_FILE or registries/gates.toml")
}

fn load_live_register() -> Register {
    let path = workspace_root().join("registries/gates.toml");
    let bytes = fs::read(&path).expect("read registries/gates.toml");
    parse_register_bytes(&bytes, &path.display().to_string()).expect("parse registries/gates.toml")
}

fn load_live_controls() -> Controls {
    let (controls, present) = Controls::load(&workspace_root()).expect("load controls.toml");
    assert!(
        present,
        "crates/frob-conformance/registry/controls.toml must exist"
    );
    controls
}

// ---------------------------------------------------------------------------
// 1. habitat_gates_consistent (honors FROB_GATES_FILE, prints per-row table)
// ---------------------------------------------------------------------------

#[test]
#[allow(clippy::print_stdout)]
fn habitat_gates_consistent() {
    let root = workspace_root();
    let reg = load_register_from_env_or_live();
    let decls = load_habitat_declarations(&root).expect("load crates/frob-scene/contract.toml");
    let controls = load_live_controls();

    let report = check_habitat_gates(
        &reg,
        &decls,
        &controls,
        &HabitatAuditOptions {
            milestone_clock: None,
            adr_root: Some(root.clone()),
        },
    );

    // Prints one line per row when invoked with `--nocapture`.
    print!("{}", report.render_status_lines());

    assert_eq!(report.gate_count, 16);
    assert_eq!(report.kill_count, 11);
    assert!(
        report.ok(),
        "habitat_gates_consistent failed with findings: {:?}",
        report.findings
    );
    assert_eq!(report.rows.len(), 27);
}

// ---------------------------------------------------------------------------
// 2. row_set_is_sixteen_plus_eleven (+ planted duplicate-id check)
// ---------------------------------------------------------------------------

#[test]
fn row_set_is_sixteen_plus_eleven() {
    let root = workspace_root();
    let reg = load_live_register();
    let decls = load_habitat_declarations(&root).expect("load declarations");
    let controls = load_live_controls();

    assert_eq!(HABITAT_GATE_IDS.len(), 16);
    assert_eq!(HABITAT_KILL_IDS.len(), 11);

    for id in HABITAT_GATE_IDS.iter().chain(HABITAT_KILL_IDS.iter()) {
        let count = reg.gates.iter().filter(|g| g.id == *id).count();
        assert_eq!(
            count, 1,
            "Habitat identifier `{id}` must occur exactly once in registries/gates.toml"
        );
    }

    // Verify late-added rows GATE-HAB-15 (N40-10), GATE-HAB-16 (N40-10), KILL-FARFIELD (N40-29) exist.
    assert!(reg.get("GATE-HAB-15").is_some());
    assert!(reg.get("GATE-HAB-16").is_some());
    assert!(reg.get("KILL-FARFIELD").is_some());

    // Negative control: planted duplicate GATE-HAB-01 fails validator / check with duplicate-id.
    let mut dup_reg = reg.clone();
    let first = dup_reg
        .get("GATE-HAB-01")
        .expect("GATE-HAB-01 exists")
        .clone();
    dup_reg.gates.push(first);
    let rep = check_habitat_gates(&dup_reg, &decls, &controls, &HabitatAuditOptions::default());
    assert!(
        rep.findings
            .iter()
            .any(|f| f.id == "GATE-HAB-01" && f.code == "duplicate-id"),
        "planted duplicate GATE-HAB-01 must fail with duplicate-id, got {:?}",
        rep.findings
    );

    // Negative control: deleting GATE-HAB-16 fails naming GATE-HAB-16.
    let mut missing_reg = reg;
    missing_reg.gates.retain(|g| g.id != "GATE-HAB-16");
    let rep_missing = check_habitat_gates(
        &missing_reg,
        &decls,
        &controls,
        &HabitatAuditOptions::default(),
    );
    assert!(
        rep_missing
            .findings
            .iter()
            .any(|f| f.id == "GATE-HAB-16" && f.code == "missing-row"),
        "deleted GATE-HAB-16 must fail naming GATE-HAB-16, got {:?}",
        rep_missing.findings
    );
}

// ---------------------------------------------------------------------------
// 3. declarations_agree_with_records (+ N40-09 register_agreement cross-check)
// ---------------------------------------------------------------------------

#[test]
fn declarations_agree_with_records() {
    let root = workspace_root();
    let reg = load_live_register();
    let decls = load_habitat_declarations(&root).expect("load crates/frob-scene/contract.toml");
    let controls = load_live_controls();

    assert_eq!(
        decls.len(),
        16,
        "crates/frob-scene/contract.toml must declare all 16 Habitat gates"
    );

    let rep = check_habitat_gates(&reg, &decls, &controls, &HabitatAuditOptions::default());
    assert!(
        rep.ok(),
        "Habitat owner declarations must agree with register records, got {:?}",
        rep.findings
    );

    // Full N40-09 agreement lint over the live repository tree confirms all 16 Habitat
    // declarations agree with registries/gates.toml (claims, milestone parts, threshold numbers).
    let subs = SubsystemsRegistry::load(&root).expect("load subsystems.toml");
    let resolved =
        ResolvedRegistry::load(&root.join(RESOLVED_DISCREPANCIES_PATH)).expect("load resolved");
    let collected = collect_crate_gate_decls(&root).expect("collect crate gate decls");
    let ag = check_agreement(
        &reg,
        &subs,
        &resolved,
        &collected,
        &AgreementOptions::default(),
    );
    assert!(
        ag.ok(),
        "N40-09 register_agreement must pass with all 16 Habitat declarations, got {:?}",
        ag.findings
    );
}

// ---------------------------------------------------------------------------
// 4. every_gate_has_measurer_and_control
// ---------------------------------------------------------------------------

#[test]
fn every_gate_has_measurer_and_control() {
    let root = workspace_root();
    let reg = load_live_register();
    let decls = load_habitat_declarations(&root).expect("load declarations");
    let controls = load_live_controls();

    for spec in &HABITAT_GATE_SPECS {
        assert!(
            !spec.measuring_beads.is_empty(),
            "{} must have at least one measuring bead",
            spec.id
        );
        assert!(
            !spec.script.is_empty(),
            "{} must name a script path",
            spec.id
        );
        let row = reg.get(spec.id).expect("gate exists");
        assert!(
            !row.controls.is_empty(),
            "{} must have at least one registered control",
            spec.id
        );
        for cid in &row.controls {
            assert!(
                controls.get(cid).is_some(),
                "{} control `{cid}` must resolve in controls.toml",
                spec.id
            );
        }
        assert!(
            !row.tier.is_empty() && !row.tier.iter().any(|t| t == "unassigned"),
            "{} must have concrete measurement tiers, got {:?}",
            spec.id,
            row.tier
        );
    }

    for kspec in &HABITAT_KILL_SPECS {
        assert!(
            !kspec.deciding_beads.is_empty(),
            "{} must have at least one deciding bead",
            kspec.id
        );
    }
    // KILL-FARFIELD maps both stage A (N19cp1-02) and stage B (N19c-37) in order.
    let farfield = HABITAT_KILL_SPECS
        .iter()
        .find(|k| k.id == "KILL-FARFIELD")
        .expect("KILL-FARFIELD spec");
    assert_eq!(farfield.deciding_beads, &["N19cp1-02", "N19c-37"]);

    // Verify all declarations carry measuring beads and scripts.
    assert_eq!(decls.len(), 16);

    // Negative control: swapping GATE-HAB-01's expected control/tier for a different valid
    // control or subset tier must fail closed with missing-expected-control / missing-expected-tier.
    let mut swapped_reg = reg;
    let hab01 = swapped_reg
        .gates
        .iter_mut()
        .find(|g| g.id == "GATE-HAB-01")
        .expect("GATE-HAB-01");
    hab01.controls = vec!["NC-0434".to_owned()];
    hab01.tier = vec!["G1:host".to_owned()];
    let rep_swapped = check_habitat_gates(
        &swapped_reg,
        &decls,
        &controls,
        &HabitatAuditOptions::default(),
    );
    assert!(
        rep_swapped
            .findings
            .iter()
            .any(|f| f.id == "GATE-HAB-01" && f.code == "missing-expected-control"),
        "swapped control must fail missing-expected-control, got {:?}",
        rep_swapped.findings
    );
    assert!(
        rep_swapped
            .findings
            .iter()
            .any(|f| f.id == "GATE-HAB-01" && f.code == "missing-expected-tier"),
        "dropped expected tier must fail missing-expected-tier, got {:?}",
        rep_swapped.findings
    );
}

// ---------------------------------------------------------------------------
// 5. due_row_without_record_fails (clock = M3 -> GATE-HAB-13 M2 part fails)
// ---------------------------------------------------------------------------

#[test]
fn due_row_without_record_fails() {
    let root = workspace_root();
    let reg = load_live_register();
    let decls = load_habitat_declarations(&root).expect("load declarations");
    let controls = load_live_controls();

    let rep = check_habitat_gates(
        &reg,
        &decls,
        &controls,
        &HabitatAuditOptions {
            milestone_clock: Some(MilestoneId::M3),
            adr_root: Some(root),
        },
    );
    assert!(
        rep.findings
            .iter()
            .any(|f| f.id == "GATE-HAB-13" && f.code == "past-due-without-record"),
        "at milestone clock M3, GATE-HAB-13 (M2 part still not-run) must fail, got {:?}",
        rep.findings
    );
    assert!(
        rep.findings
            .iter()
            .any(|f| f.id == "GATE-HAB-01" && f.code == "past-due-without-record"),
        "at milestone clock M3, GATE-HAB-01 (M2 part still not-run) must fail"
    );
    assert!(
        rep.findings
            .iter()
            .any(|f| f.id == "GATE-HAB-16" && f.code == "past-due-without-record"),
        "at milestone clock M3, GATE-HAB-16 (M2 part still not-run) must fail"
    );
    assert!(
        rep.findings
            .iter()
            .any(|f| f.id == "KILL-POOL" && f.code == "past-due-without-record"),
        "at milestone clock M3, KILL-POOL (decided at M2 with no decision) must fail, got {:?}",
        rep.findings
    );

    // A `killed` part naming only `kill_gate` without `fallback` (and empty `detail`) must fail.
    let mut partial_kill_reg = reg;
    let hab13 = partial_kill_reg
        .gates
        .iter_mut()
        .find(|g| g.id == "GATE-HAB-13")
        .expect("GATE-HAB-13");
    hab13.parts[0].status = Status::Killed;
    hab13.parts[0].kill_gate = Some("KILL-POOL".to_owned());
    hab13.parts[0].fallback = None;
    hab13.parts[0].detail = None;
    let rep_partial = check_habitat_gates(
        &partial_kill_reg,
        &decls,
        &controls,
        &HabitatAuditOptions::default(),
    );
    assert!(
        rep_partial
            .findings
            .iter()
            .any(|f| f.id == "GATE-HAB-13" && f.code == "killed-without-detail"),
        "killed part missing fallback must fail with killed-without-detail, got {:?}",
        rep_partial.findings
    );
}

// ---------------------------------------------------------------------------
// 6. pass_requires_measured_values (copied threshold with no receipt fails)
// ---------------------------------------------------------------------------

#[test]
fn pass_requires_measured_values() {
    let root = workspace_root();
    let mut reg = load_live_register();
    let decls = load_habitat_declarations(&root).expect("load declarations");
    let controls = load_live_controls();

    let hab01 = reg
        .gates
        .iter_mut()
        .find(|g| g.id == "GATE-HAB-01")
        .expect("GATE-HAB-01");
    let threshold_copy = hab01.threshold.clone().expect("threshold present");
    hab01.parts[0].status = Status::Pass;
    hab01.parts[0].measured = threshold_copy;
    hab01.parts[0].receipt.clear();
    hab01.parts[0].evidence.clear();

    let rep = check_habitat_gates(&reg, &decls, &controls, &HabitatAuditOptions::default());
    assert!(
        rep.findings
            .iter()
            .any(|f| f.id == "GATE-HAB-01" && f.code == "pass-copied-threshold"),
        "PASS copying threshold verbatim must fail with pass-copied-threshold, got {:?}",
        rep.findings
    );
    assert!(
        rep.findings
            .iter()
            .any(|f| f.id == "GATE-HAB-01" && f.code == "pass-missing-receipt"),
        "PASS with no receipt must fail with pass-missing-receipt, got {:?}",
        rep.findings
    );
}

// ---------------------------------------------------------------------------
// 7. precedence_notes_hold (GATE-HAB-11 at M4, KILL-FILM != KILL-ADVECT, etc.)
// ---------------------------------------------------------------------------

#[test]
fn precedence_notes_hold() {
    let root = workspace_root();
    let reg = load_live_register();
    let decls = load_habitat_declarations(&root).expect("load declarations");

    // GATE-HAB-11's due milestone is M4 (register governs over chapter's printed M3).
    let hab11 = reg.get("GATE-HAB-11").expect("GATE-HAB-11");
    assert_eq!(hab11.milestone.as_deref(), Some("M4"));
    assert_eq!(hab11.parts.len(), 1);
    assert_eq!(hab11.parts[0].milestone, "M4");

    // KILL-FILM is Traction's (§18); KILL-ADVECT is Habitat's (§19).
    let kill_film = reg.get("KILL-FILM").expect("KILL-FILM");
    let kill_advect = reg.get("KILL-ADVECT").expect("KILL-ADVECT");
    assert!(kill_film.section.starts_with("18."));
    assert!(kill_advect.section.starts_with("19."));

    // GATE-HAB-09 "before the island work package" is read as M6.
    let hab09 = reg.get("GATE-HAB-09").expect("GATE-HAB-09");
    assert_eq!(hab09.milestone.as_deref(), Some("M6"));
    assert_eq!(hab09.parts[0].milestone, "M6");

    // GATE-HAB-15 claim reading is confirmed as `design-comparison` and NOT `blocked`.
    let hab15 = reg.get("GATE-HAB-15").expect("GATE-HAB-15");
    assert_eq!(hab15.claim.map(|c| c.as_str()), Some("design-comparison"));
    assert_ne!(hab15.parts[0].status, Status::Blocked);

    // Round-4 note #1 decision documented on GATE-HAB-08 owner declaration.
    let hab08_decl = decls
        .iter()
        .find(|d| d.id == "GATE-HAB-08")
        .expect("GATE-HAB-08 decl");
    assert!(
        hab08_decl
            .chapter
            .notes
            .as_deref()
            .is_some_and(|n| n.contains("Round-4 note 1")),
        "GATE-HAB-08 declaration must record the Round-4 note 1 decision"
    );
}

// ---------------------------------------------------------------------------
// 8. kill_gate_has_adr_when_decided (missing ADR fails; present ADR passes)
// ---------------------------------------------------------------------------

#[test]
fn kill_gate_has_adr_when_decided() {
    let root = workspace_root();
    let mut reg = load_live_register();
    let decls = load_habitat_declarations(&root).expect("load declarations");
    let controls = load_live_controls();

    let n = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let scratch_root =
        std::env::temp_dir().join(format!("frob-n19c29-adr-{}-{n}", std::process::id()));
    fs::create_dir_all(scratch_root.join("docs/adr")).expect("mkdir scratch docs/adr");

    let adr_rel = "docs/adr/ADR-KILL-POOL-M2.md";
    let pool = reg
        .gates
        .iter_mut()
        .find(|g| g.id == "KILL-POOL")
        .expect("KILL-POOL");
    pool.kill.decisions.push(KillDecision {
        outcome: KillOutcome::NotFired,
        adr: adr_rel.to_owned(),
        date: "2026-12-03".to_owned(),
        session: "N19c-18".to_owned(),
        receipts: Vec::new(),
        exit: Some("M2".to_owned()),
        scope: None,
        reading: None,
        deferred_to: None,
        reason: None,
        fallback_form: None,
    });

    // Without the ADR file on disk, the check must fail with kill-decision-missing-adr.
    let rep_missing = check_habitat_gates(
        &reg,
        &decls,
        &controls,
        &HabitatAuditOptions {
            milestone_clock: None,
            adr_root: Some(scratch_root.clone()),
        },
    );
    assert!(
        rep_missing
            .findings
            .iter()
            .any(|f| f.id == "KILL-POOL" && f.code == "kill-decision-missing-adr"),
        "decided kill gate with missing ADR must fail, got {:?}",
        rep_missing.findings
    );

    // Once the ADR file exists on disk, the check passes cleanly.
    fs::write(
        scratch_root.join(adr_rel),
        "# ADR-KILL-POOL-M2\n\nDecision: not-fired.\n",
    )
    .expect("write scratch ADR");
    let rep_ok = check_habitat_gates(
        &reg,
        &decls,
        &controls,
        &HabitatAuditOptions {
            milestone_clock: None,
            adr_root: Some(scratch_root.clone()),
        },
    );
    assert!(
        rep_ok.ok(),
        "decided kill gate with present ADR must pass, got {:?}",
        rep_ok.findings
    );

    // Negative control: path traversal escaping docs/adr/ (even to an existing file) must fail.
    fs::write(scratch_root.join("outside.md"), "not an ADR\n").expect("write outside file");
    let pool_trav = reg
        .gates
        .iter_mut()
        .find(|g| g.id == "KILL-POOL")
        .expect("KILL-POOL");
    pool_trav.kill.decisions[0].adr = "docs/adr/../outside.md".to_owned();
    let rep_trav = check_habitat_gates(
        &reg,
        &decls,
        &controls,
        &HabitatAuditOptions {
            milestone_clock: None,
            adr_root: Some(scratch_root),
        },
    );
    assert!(
        rep_trav
            .findings
            .iter()
            .any(|f| f.id == "KILL-POOL" && f.code == "kill-decision-missing-adr"),
        "path-traversal ADR outside docs/adr/ must fail, got {:?}",
        rep_trav.findings
    );
}
