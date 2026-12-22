#![deny(unsafe_code)]

//! Skeleton pre-registration unit tests (`N14b-26`, §14.15–§14.17, §38.5, §40, §42).
//!
//! Covers every named test of the `N14b-26` test plan plus the empty-kill-fallback
//! negative control, Round-4 review note 1 verification on `PILOT-SKEL-02` (`N14a-23`),
//! and D0 canonical JSON determinism.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;

use frob_conformance::exit::open::{OpenRegister, OpenStatus, load_register as load_open_register};
use frob_conformance::pilots::{PilotRegister, PilotStatus, load_register as load_pilot_register};
use frob_conformance::reasons::workspace_root;
use frob_conformance::register::kill::KillValidationContext;
use frob_conformance::register::row::Status;
use frob_conformance::register::skel::{
    LIMB_PORT_FALSIFIER, SKEL_GATE_IDS, SKEL_GATE_SPECS, SKEL_KILL_IDS, SKEL_KILL_SPECS,
    SKEL_OPEN_IDS, SKEL_PILOT_IDS, SKEL_PILOT_SPECS, SkelFindingKind, SkelOpenDefaultState,
    SkelPartCarrier, SkelPreflightDefaults, check_open_defaults, check_part_recorders,
    check_skel_preregistration, load_known_bead_keys, load_skel_declarations,
};
use frob_conformance::register::validate::{
    Register, ValidationContext, load as load_gate_register, parse_and_validate_bytes,
    validate as validate_gate_register,
};
use frob_core::contract::{ClaimKind, GateDecl};

fn load_live() -> (
    Register,
    Vec<GateDecl>,
    PilotRegister,
    OpenRegister,
    Option<BTreeSet<String>>,
) {
    let root = workspace_root();
    let gate_reg = load_gate_register(&root.join("registries/gates.toml"))
        .expect("load registries/gates.toml");
    let decls = load_skel_declarations(&root).expect("load Skeleton [[gate]] declarations");
    let pilots = load_pilot_register(&root).expect("load pilots.toml");
    let open_reg = load_open_register(&root).expect("load registries/open.toml");
    let known_beads = load_known_bead_keys(&root).expect("load .beads/issues.jsonl");
    (gate_reg, decls, pilots, open_reg, known_beads)
}

#[test]
fn skeleton_gate_rows_present() {
    let (gate_reg, decls, pilots, open_reg, known_beads) = load_live();
    let defaults = SkelPreflightDefaults::default();

    assert_eq!(SKEL_GATE_IDS.len(), 11);
    assert_eq!(SKEL_KILL_IDS.len(), 5);
    assert_eq!(SKEL_PILOT_IDS.len(), 6);
    assert_eq!(SKEL_OPEN_IDS.len(), 4);

    // Every one of the 11 gates and 5 kills resolves to exactly one row of registries/gates.toml
    // with zero duplicate-id violations.
    for &id in SKEL_GATE_IDS.iter().chain(SKEL_KILL_IDS.iter()) {
        let count = gate_reg.gates.iter().filter(|g| g.id == id).count();
        assert_eq!(
            count, 1,
            "`{id}` must appear exactly once in registries/gates.toml, found {count}"
        );
    }

    // All 11 gates start with every part `not-run` and assigned execution tiers; all 5 kills have
    // empty decisions.
    for &gid in SKEL_GATE_IDS {
        let row = gate_reg.get(gid).expect("Skeleton gate row present");
        assert!(
            row.parts.iter().all(|p| p.status == Status::NotRun),
            "`{gid}` must have every part `not-run` before measurement"
        );
        assert!(
            !row.tier.is_empty() && !row.tier.iter().any(|t| t == "unassigned"),
            "`{gid}` must carry an assigned execution tier, got {:?}",
            row.tier
        );
    }
    for &kid in SKEL_KILL_IDS {
        let row = gate_reg.get(kid).expect("Skeleton kill row present");
        assert!(
            row.kill.decisions.is_empty(),
            "`{kid}` decision list must be empty before measurement"
        );
    }

    // All 4 open questions exist (with OPEN-SKEL-1 closed/tombstoned and 3 open).
    let mut closed_count = 0usize;
    for &oid in SKEL_OPEN_IDS {
        let row = open_reg
            .resolve(oid)
            .unwrap_or_else(|| panic!("`{oid}` missing from registries/open.toml"));
        if row.status == OpenStatus::Closed {
            closed_count += 1;
        }
    }
    assert_eq!(closed_count, 1, "exactly OPEN-SKEL-1 must be closed");

    // All 6 pilots exist in pilots.toml with falsifier, ceiling, fallback, and kill gate;
    // unrun pilots stay `registered`, while completed pilots carry frozen protocol hash + result.
    for pspec in SKEL_PILOT_SPECS {
        let p = pilots
            .get(pspec.id)
            .unwrap_or_else(|| panic!("`{}` missing from pilots.toml", pspec.id));
        if p.results.is_empty() {
            assert_eq!(p.status, PilotStatus::Registered);
        } else {
            assert!(
                !p.protocol.blake3.trim().is_empty(),
                "`{}` has recorded result(s) and must carry frozen protocol.blake3",
                pspec.id
            );
        }
        assert!(!p.falsifier.trim().is_empty());
        assert!(!p.ceiling.statement.trim().is_empty());
        assert!(!p.ceiling.value.trim().is_empty());
        assert!(!p.ceiling.basis.trim().is_empty());
        assert!(!p.fallback.ships.trim().is_empty());
        assert_eq!(p.fallback.kill_gate, pspec.kill_gate);
    }

    // Round-4 review note 1 explicitly pinned on PILOT-SKEL-02 (N14a-23).
    let limb_port = pilots.get("PILOT-SKEL-02").expect("PILOT-SKEL-02 present");
    assert_eq!(limb_port.bead, "N14a-23");
    assert_eq!(limb_port.falsifier, LIMB_PORT_FALSIFIER);
    assert_eq!(limb_port.gated_beads, vec!["N14a-22".to_owned()]);
    assert_eq!(limb_port.ceiling.value, "none on speed");

    // Full pre-registration report passes cleanly and produces D0 byte-identical canonical JSON.
    let report = check_skel_preregistration(
        &gate_reg,
        &decls,
        &pilots,
        &open_reg,
        &defaults,
        known_beads.as_ref(),
        true,
    );
    assert!(
        report.ok,
        "live Skeleton pre-registration must pass with zero findings, got: {:?}",
        report.findings
    );
    assert_eq!(report.rows_present, 26);
    assert_eq!(report.rows_without_carrier, 0);
    let j1 = report.to_canonical_json().expect("canonical json 1");
    let j2 = report.to_canonical_json().expect("canonical json 2");
    assert_eq!(j1, j2, "D0 canonical JSON output must be byte-identical");
}

#[test]
fn thresholds_verbatim() {
    let (gate_reg, decls, _, _, _) = load_live();

    let decl_for = |id: &str| -> &str {
        decls
            .iter()
            .find(|d| d.id == id)
            .and_then(|d| d.chapter.criterion.as_deref())
            .unwrap_or_else(|| panic!("missing declaration criterion for `{id}`"))
    };

    // Every required numeric token named by `N14b-26` `thresholds_verbatim`.
    let gate_tokens: &[(&str, &[&str])] = &[
        ("GATE-SKEL-01", &["10⁻⁹", "10⁴"]),
        ("GATE-SKEL-02", &["10⁴"]),
        ("GATE-SKEL-04", &["100", "95", "10³", "40", "36"]),
        ("GATE-SKEL-05", &["10⁴"]),
        ("GATE-SKEL-06", &["10⁴"]),
        ("GATE-SKEL-07", &["15%"]),
        ("GATE-SKEL-08", &["100 of 100"]),
        ("GATE-SKEL-09", &["10⁴"]),
        ("GATE-SKEL-10", &["200", "9 of the true top 10", "0.75"]),
        (
            "GATE-SKEL-11",
            &["10³", "10⁻¹²", "10⁻⁹", "31.96314202", "320"],
        ),
    ];
    for &(gid, tokens) in gate_tokens {
        let crit = decl_for(gid);
        for &tok in tokens {
            assert!(
                crit.contains(tok),
                "`{gid}` criterion missing verbatim token `{tok}`: {crit}"
            );
        }
    }

    // Kill-gate trigger tokens: 20% (KILL-SKEL-SUBST), 90% and 0.75 (KILL-SKEL-CELL).
    let subst_trigger = gate_reg
        .get("KILL-SKEL-SUBST")
        .expect("KILL-SKEL-SUBST")
        .kill
        .trigger
        .as_deref()
        .expect("KILL-SKEL-SUBST trigger");
    assert!(
        subst_trigger.contains("20%"),
        "KILL-SKEL-SUBST trigger missing `20%`: {subst_trigger}"
    );
    let cell_trigger = gate_reg
        .get("KILL-SKEL-CELL")
        .expect("KILL-SKEL-CELL")
        .kill
        .trigger
        .as_deref()
        .expect("KILL-SKEL-CELL trigger");
    assert!(
        cell_trigger.contains("90%") && cell_trigger.contains("0.75"),
        "KILL-SKEL-CELL trigger missing `90%` / `0.75`: {cell_trigger}"
    );
}

#[test]
fn declaration_agrees_with_record() {
    let (gate_reg, decls, pilots, open_reg, known_beads) = load_live();
    let defaults = SkelPreflightDefaults::default();

    // Positive check: all 11 declarations agree with `registries/gates.toml` on claim & milestone_parts.
    let report = check_skel_preregistration(
        &gate_reg,
        &decls,
        &pilots,
        &open_reg,
        &defaults,
        known_beads.as_ref(),
        true,
    );
    assert!(report.ok, "expected agreement, got {:?}", report.findings);

    // Negative control 1: changing a declaration's claim causes DeclarationClaimMismatch.
    let mut bad_claim = decls.clone();
    bad_claim
        .iter_mut()
        .find(|d| d.id == "GATE-SKEL-01")
        .expect("GATE-SKEL-01")
        .claim = Some(ClaimKind::KnownAnswer);
    let r_claim = check_skel_preregistration(
        &gate_reg,
        &bad_claim,
        &pilots,
        &open_reg,
        &defaults,
        known_beads.as_ref(),
        true,
    );
    assert!(
        r_claim.findings.iter().any(|f| {
            f.id == "GATE-SKEL-01" && f.kind == SkelFindingKind::DeclarationClaimMismatch
        }),
        "claim drift must be caught, got {:?}",
        r_claim.findings
    );

    // Negative control 2: dropping a milestone part causes DeclarationPartsMismatch.
    let mut bad_parts = decls;
    bad_parts
        .iter_mut()
        .find(|d| d.id == "GATE-SKEL-04")
        .expect("GATE-SKEL-04")
        .milestone_parts
        .truncate(1);
    let r_parts = check_skel_preregistration(
        &gate_reg,
        &bad_parts,
        &pilots,
        &open_reg,
        &defaults,
        known_beads.as_ref(),
        true,
    );
    assert!(
        r_parts.findings.iter().any(|f| {
            f.id == "GATE-SKEL-04" && f.kind == SkelFindingKind::DeclarationPartsMismatch
        }),
        "milestone_parts drift must be caught, got {:?}",
        r_parts.findings
    );
}

#[test]
fn pass_without_control_rejected() {
    let (mut gate_reg, decls, pilots, open_reg, known_beads) = load_live();
    let defaults = SkelPreflightDefaults::default();

    // Plant `status = "pass"` on GATE-SKEL-01 with its `controls` list emptied (the live row
    // lists NC-1907).
    let row = gate_reg.get_mut("GATE-SKEL-01").expect("GATE-SKEL-01");
    row.controls.clear();
    row.parts[0].status = Status::Pass;
    row.parts[0].measured = "FK error 1e-11 m over 10^4 configs".to_owned();

    // 1. Register validator (`N40-01`) must refuse with `pass-without-control`.
    let reg_violations = validate_gate_register(&gate_reg, &ValidationContext::default());
    assert!(
        reg_violations.iter().any(|v| {
            v.gate_id.as_deref() == Some("GATE-SKEL-01") && v.reason == "pass-without-control"
        }),
        "register validator must emit pass-without-control for GATE-SKEL-01, got {reg_violations:?}"
    );

    // 2. Build-time Skeleton check must also reject status change with empty controls.
    let skel_report = check_skel_preregistration(
        &gate_reg,
        &decls,
        &pilots,
        &open_reg,
        &defaults,
        known_beads.as_ref(),
        false,
    );
    assert!(!skel_report.ok);
    assert!(
        skel_report.findings.iter().any(|f| {
            f.id == "GATE-SKEL-01" && f.kind == SkelFindingKind::StatusWithoutControls
        }),
        "build-time check must refuse pass-without-control, got {:?}",
        skel_report.findings
    );
}

#[test]
fn late_amendment_rejected() {
    let root = workspace_root();
    let raw = fs::read_to_string(root.join("registries/gates.toml")).expect("read gates.toml");

    // Extract KILL-SKEL-SUBST's current trigger verbatim so replay checks isolate amendment timing.
    let live_reg = load_gate_register(&root.join("registries/gates.toml")).expect("load gates");
    let old_trigger = live_reg
        .get("KILL-SKEL-SUBST")
        .expect("KILL-SKEL-SUBST")
        .kill
        .trigger
        .clone()
        .expect("trigger");
    let lowered_trigger = "A reused product differs from its recompiled value after one repair cycle, or leaf-local reuse saves less than 5% of compile time on the archetypes";

    let mut receipt_times = BTreeMap::new();
    receipt_times.insert("GATE-SKEL-06".to_owned(), "2027-02-03T12:00:00Z".to_owned());
    let ctx = ValidationContext {
        kill: KillValidationContext {
            gate_earliest_receipt_ts: receipt_times,
            ..KillValidationContext::default()
        },
        ..ValidationContext::default()
    };

    let make_amended = |amd_date: &str| -> String {
        let mut doc = raw.replacen(&old_trigger, lowered_trigger, 1);
        doc.push_str(&format!(
            "\n[[amendment]]\nid = \"AMD-SKEL-LATE\"\ngate = \"KILL-SKEL-SUBST\"\nfield = \"trigger\"\nold = \"{}\"\nnew = \"{}\"\nreason = \"lowered reuse threshold\"\ndate = \"{amd_date}\"\ncommit = \"1414141414141414141414141414141414141414\"\n",
            old_trigger.replace('\\', "\\\\").replace('"', "\\\""),
            lowered_trigger.replace('\\', "\\\\").replace('"', "\\\""),
        ));
        doc
    };

    // Planted late amendment (13:00Z after 12:00Z governing measurement) -> refused!
    let late_doc = make_amended("2027-02-03T13:00:00Z");
    let errs = parse_and_validate_bytes(late_doc.as_bytes(), "late-amendment.toml", &ctx)
        .expect_err("amendment dated after measurement must be rejected");
    assert!(
        errs.iter().any(|v| {
            v.gate_id.as_deref() == Some("KILL-SKEL-SUBST")
                && v.reason == "amended-after-measurement"
        }),
        "expected amended-after-measurement on KILL-SKEL-SUBST, got {errs:?}"
    );

    // Control: identical amendment dated strictly BEFORE measurement (11:00Z < 12:00Z) is accepted!
    let early_doc = make_amended("2027-02-03T11:00:00Z");
    parse_and_validate_bytes(early_doc.as_bytes(), "early-amendment.toml", &ctx)
        .expect("amendment dated strictly before measurement must pass");
}

#[test]
fn open_defaults_applied() {
    let (_, _, _, open_reg, known_beads) = load_live();
    let defaults = SkelPreflightDefaults::default();

    // Positive check: OPEN-SKEL-1 tombstoned, OPEN-SKEL-2 & -4 match M1 preflight contract,
    // OPEN-SKEL-3 is `due M3` with carrier `N14b-13` (`family_default_grid_recorded`).
    let findings = check_open_defaults(&open_reg, &defaults, known_beads.as_ref());
    assert!(
        findings.is_empty(),
        "live OPEN-SKEL defaults must match preflight contract, got {findings:?}"
    );
    assert_eq!(defaults.open_skel_3_state, SkelOpenDefaultState::DueM3);
    assert_eq!(defaults.open_skel_3_carrier, "N14b-13");
    assert_eq!(defaults.open_skel_3_test, "family_default_grid_recorded");

    // Negative control 1: marking OPEN-SKEL-3 applied before carrier test has run must fail!
    let mut premature = defaults.clone();
    premature.open_skel_3_state = SkelOpenDefaultState::AppliedAtM1;
    premature.open_skel_3_carrier_test_ran = false;
    let f_prem = check_open_defaults(&open_reg, &premature, known_beads.as_ref());
    assert!(
        f_prem
            .iter()
            .any(|f| { f.id == "OPEN-SKEL-3" && f.kind == SkelFindingKind::OpenPrematureApplied }),
        "marking OPEN-SKEL-3 applied before N14b-13's test has run must fail, got {f_prem:?}"
    );

    // Negative control 2: flipping OPEN-SKEL-2 `--strict-data` contract behavior must fail!
    let mut broken_strict = defaults;
    broken_strict.strict_data_refuses_cost_verdict = false;
    let f_strict = check_open_defaults(&open_reg, &broken_strict, known_beads.as_ref());
    assert!(
        f_strict
            .iter()
            .any(|f| { f.id == "OPEN-SKEL-2" && f.kind == SkelFindingKind::OpenDefaultMismatch }),
        "violating OPEN-SKEL-2 --strict-data default must fail, got {f_strict:?}"
    );
}

#[test]
fn every_row_has_carrier() {
    let (_, decls, pilots, _, known_beads) = load_live();
    let beads = known_beads
        .as_ref()
        .expect(".beads/issues.jsonl must be present in workspace");

    // 1. Check exact single-recorder assignments pinned by `N14b-26`.
    let spec_of = |id: &str| {
        SKEL_GATE_SPECS
            .iter()
            .find(|s| s.id == id)
            .unwrap_or_else(|| panic!("missing spec for {id}"))
    };
    let g04 = spec_of("GATE-SKEL-04");
    assert_eq!(g04.parts.len(), 2);
    assert_eq!(g04.parts[0].milestone, "M1");
    assert_eq!(g04.parts[0].recorders, &["BD-110"]);
    assert_eq!(g04.parts[1].milestone, "M3");
    assert_eq!(g04.parts[1].recorders, &["BD-244"]);
    assert_eq!(spec_of("GATE-SKEL-01").parts[0].recorders, &["N14b-24"]);
    assert_eq!(spec_of("GATE-SKEL-11").parts[0].recorders, &["N14b-24"]);

    // 2. Every gate declaration's `measured_by` begins with its single recorder & resolves in bead graph.
    for spec in SKEL_GATE_SPECS {
        let decl = decls
            .iter()
            .find(|d| d.id == spec.id)
            .unwrap_or_else(|| panic!("missing decl for {}", spec.id));
        let f = check_part_recorders(spec.id, spec.parts, &decl.chapter.measured_by, Some(beads));
        assert!(f.is_empty(), "`{}` carrier check failed: {f:?}", spec.id);
    }

    // 3. Every kill gate's decision bead and every pilot's carrying + gated beads resolve in bead graph.
    for kspec in SKEL_KILL_SPECS {
        assert!(
            beads.contains(kspec.decision_bead),
            "kill gate `{}` decision bead `{}` missing from bead graph",
            kspec.id,
            kspec.decision_bead
        );
    }
    for pspec in SKEL_PILOT_SPECS {
        let p = pilots.get(pspec.id).expect("pilot row");
        assert!(
            beads.contains(p.bead.as_str()),
            "pilot `{}` bead `{}` missing from bead graph",
            pspec.id,
            p.bead
        );
        for gb in &p.gated_beads {
            assert!(
                beads.contains(gb.as_str()),
                "pilot `{}` gated bead `{gb}` missing from bead graph",
                pspec.id
            );
        }
    }

    // 4. Negative control: a part naming two recorders for one part must fail!
    let two_recorders = [SkelPartCarrier {
        milestone: "M1",
        scope: "stages 1 to 6",
        recorders: &["BD-110", "N14b-19"],
        supporting: &[],
    }];
    let dup_findings = check_part_recorders(
        "GATE-SKEL-04",
        &two_recorders,
        &["BD-110".to_owned(), "N14b-19".to_owned()],
        Some(beads),
    );
    assert!(
        dup_findings.iter().any(|f| {
            f.id == "GATE-SKEL-04" && f.kind == SkelFindingKind::DuplicatePartRecorder
        }),
        "two recorders on one part must be rejected, got {dup_findings:?}"
    );
}

#[test]
fn empty_kill_fallback_rejected() {
    let root = workspace_root();
    let raw = fs::read_to_string(root.join("registries/gates.toml")).expect("read gates.toml");
    let target = "fallback = \"Every substitution is global; the memo graph keeps subterm reuse by content hash only\"";
    assert!(
        raw.contains(target),
        "expected KILL-SKEL-SUBST fallback line in registries/gates.toml"
    );
    let mutated = raw.replacen(target, "fallback = \"\"", 1);
    let errs = parse_and_validate_bytes(
        mutated.as_bytes(),
        "empty-kill-fallback.toml",
        &ValidationContext::default(),
    )
    .expect_err("kill gate with empty fallback must be rejected");
    assert!(
        errs.iter().any(|v| {
            v.gate_id.as_deref() == Some("KILL-SKEL-SUBST")
                && v.reason == "kill-row-missing-field"
                && v.field.as_deref() == Some("fallback")
        }),
        "expected kill-row-missing-field on KILL-SKEL-SUBST fallback, got {errs:?}"
    );
}
