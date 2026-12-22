#![deny(unsafe_code)]

//! The Cortex rows of the gate register (`N23b-16`, §23.23, §23.25 to §23.29).
//!
//! `registries/gates.toml` holds 22 gates and 9 kill gates; `crates/frob-learn/contract.toml` holds
//! the owner declaration of each gate, with the full threshold and the Beads that measure it.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use frob_conformance::control_matrix::parse_tier_spec;
use frob_conformance::controls::{check_registry, validate as validate_controls};
use frob_conformance::counterexamples::seed_files::SeedMap;
use frob_conformance::gates_v0::GateRegistry;
use frob_conformance::identifiers::SubsystemsRegistry;
use frob_conformance::reasons::{HarnessReason, workspace_root};
use frob_conformance::register::kill::{
    DecisionReading, KillDecision, KillOutcome, KillValidationContext, apply_decisions,
    decisions_in_force, effective_fallback_text, parse_live_ids_file, verify_live_kill_ids,
};
use frob_conformance::register::print::readme_table;
use frob_conformance::register::row::{Claim, Status};
use frob_conformance::register::validate::{
    GateRow, Kind, Register, ValidationContext, Violation, load as load_register,
    parse_register_bytes, validate as validate_register,
};
use frob_conformance::register_agreement::{
    AgreementOptions, RESOLVED_DISCREPANCIES_PATH, ResolvedRegistry, check_agreement,
    collect_crate_gate_decls, missing_brief_numbers,
};
use frob_core::contract::{GateDecl, GateRole};
use frob_core::testkit::registry::{ControlKind, Controls, Counterexamples};

const GATES_REL: &str = "registries/gates.toml";

/// One gate: number, claim, milestones of its parts, tiers.
type GateSpec = (u32, Claim, &'static [&'static str], &'static [&'static str]);

const GATES: [GateSpec; 22] = [
    (1, Claim::KnownAnswer, &["M2"], &["G1:lockstep"]),
    (
        2,
        Claim::Parity,
        &["M2"],
        &["G2:host", "G2:cuda", "G2:metal"],
    ),
    (3, Claim::DesignComparison, &["M4"], &["G1:cuda"]),
    (
        4,
        Claim::KnownAnswer,
        &["M3"],
        &["G1:lockstep", "G1:referee"],
    ),
    (5, Claim::Performance, &["M2"], &["G1:cuda"]),
    (
        6,
        Claim::KnownAnswer,
        &["M2"],
        &["G1:host", "G1:lockstep", "G1:referee"],
    ),
    (7, Claim::KnownAnswer, &["M2"], &["G1:host", "G1:lockstep"]),
    (
        8,
        Claim::Parity,
        &["M2"],
        &["G2:host", "G2:lockstep", "G2:cuda"],
    ),
    (9, Claim::KnownAnswer, &["M2"], &["G1:host"]),
    (
        10,
        Claim::KnownAnswer,
        &["M3"],
        &["G1:host", "G1:lockstep", "G1:cuda", "G1:metal"],
    ),
    (11, Claim::DesignComparison, &["M4"], &["G1:cuda"]),
    (
        12,
        Claim::DesignComparison,
        &["M3", "M4"],
        &["G1:lockstep", "G1:referee"],
    ),
    (13, Claim::DesignComparison, &["M4"], &["G1:cuda"]),
    (14, Claim::DesignComparison, &["M4"], &["G1:cuda"]),
    (
        15,
        Claim::KnownAnswer,
        &["M3"],
        &["G1:lockstep", "G1:referee"],
    ),
    (16, Claim::Parity, &["M3"], &["G2:host", "G2:lockstep"]),
    (17, Claim::DesignComparison, &["M8"], &["G1:cuda"]),
    (18, Claim::KnownAnswer, &["M2"], &["G1:host", "G1:lockstep"]),
    (
        19,
        Claim::KnownAnswer,
        &["M2"],
        &["G1:referee", "G1:lockstep"],
    ),
    (20, Claim::KnownAnswer, &["M2"], &["G1:host"]),
    (21, Claim::KnownAnswer, &["M3"], &["G1:host"]),
    (
        22,
        Claim::DesignComparison,
        &["M6"],
        &["G1:cuda", "G1:referee"],
    ),
];

/// One kill gate: identifier, decision milestone, the Beads that decide or measure it.
const KILLS: [(&str, &str, &[&str]); 9] = [
    ("KILL-EQUIV", "M4", &["N23a-33", "BD-326", "N23b-22"]),
    (
        "KILL-LEARNKERN",
        "M2",
        &["N23a-16", "BD-196", "BD-218", "N23a-17"],
    ),
    ("KILL-FAMILY", "M4", &["N23a-26", "BD-321", "N23b-19"]),
    ("KILL-INHERIT", "M4", &["N23a-30", "BD-322", "N23b-20"]),
    ("KILL-DISTILL", "M4", &["N23a-21", "BD-323", "N23b-21"]),
    ("KILL-ALTALGO", "M4", &["N23b-23", "BD-324"]),
    ("KILL-GATREE", "M8", &["N23b-02", "N23bx-02"]),
    ("KILL-GYMADAPT", "M3", &["N23b-14", "N23b-13", "N23bp1-01"]),
    ("KILL-SHORTGRAD", "M6", &["N23b-37", "N23b-39"]),
];

fn gate_id(n: u32) -> String {
    format!("GATE-CORTEX-{n:02}")
}

fn live() -> Register {
    load_register(&workspace_root().join(GATES_REL)).expect("load registries/gates.toml")
}

#[track_caller]
fn row<'a>(reg: &'a Register, id: &str) -> &'a GateRow {
    reg.get(id)
        .ok_or(id)
        .expect("gate missing from registries/gates.toml")
}

/// The Cortex owner declarations, by gate, each of which must be in `frob-learn`.
fn owners(root: &Path) -> BTreeMap<String, GateDecl> {
    let mut out = BTreeMap::new();
    for d in collect_crate_gate_decls(root)
        .expect("collect gate declarations")
        .decls
    {
        if d.decl.role == GateRole::Owner && d.decl.id.starts_with("GATE-CORTEX-") {
            assert_eq!(d.crate_name, "frob-learn", "{}", d.decl.id);
            let id = d.decl.id.clone();
            assert!(out.insert(id.clone(), d.decl).is_none(), "{id}: two owners");
        }
    }
    out
}

/// Bead key to issue type and gates, from the plan's Bead index.
fn bead_index(root: &Path) -> BTreeMap<String, (String, Vec<String>)> {
    let raw = fs::read_to_string(root.join("planning/fable/beads/INDEX.tsv")).expect("read index");
    let mut lines = raw.lines();
    let columns: Vec<_> = lines.next().expect("index header").split('\t').collect();
    let column = |name| {
        columns
            .iter()
            .position(|&c| c == name)
            .expect("index column")
    };
    let (key, issue_type, gates) = (column("key"), column("type"), column("gates"));
    let mut index = BTreeMap::new();
    for line in lines.filter(|s| !s.is_empty()) {
        let fields: Vec<_> = line.split('\t').collect();
        let id = fields[key];
        let named = fields[gates]
            .split(',')
            .map(|g| g.trim().to_owned())
            .collect();
        assert!(
            index
                .insert(id.to_owned(), (fields[issue_type].to_owned(), named))
                .is_none(),
            "duplicate key {id}"
        );
    }
    index
}

/// A gate is measured by a task or a feature; an epic measures nothing.
fn carrier_error(index: &BTreeMap<String, (String, Vec<String>)>, key: &str) -> Option<String> {
    match index.get(key) {
        None => Some(format!("{key} is not in the bead index")),
        Some((kind, _)) if matches!(kind.as_str(), "task" | "feature") => None,
        Some((kind, _)) => Some(format!("{key} is {kind}")),
    }
}

// Keep the Bead's `cargo test -p frob-conformance gates_cortex` filter useful.
mod gates_cortex {
    use super::*;

    #[test]
    fn rows_present() {
        let root = workspace_root();
        let raw = fs::read_to_string(root.join(GATES_REL)).expect("read gates.toml");
        let reg = parse_register_bytes(raw.as_bytes(), GATES_REL).expect("parse gates.toml");
        let gates: BTreeSet<String> = GATES.iter().map(|g| gate_id(g.0)).collect();
        let found: BTreeSet<String> = reg
            .gates
            .iter()
            .filter(|g| g.id.starts_with("GATE-CORTEX-"))
            .map(|g| g.id.clone())
            .collect();
        assert_eq!(found, gates);
        assert_eq!(gates.len() + KILLS.len(), 31);

        let table = readme_table(raw.as_bytes()).expect("render the status table");
        let readme = fs::read_to_string(root.join("README.md")).expect("read status table");
        for id in gates.iter().map(String::as_str).chain(KILLS.map(|k| k.0)) {
            assert_eq!(reg.gates.iter().filter(|g| g.id == id).count(), 1, "{id}");
            let prefix = format!("| {id} ");
            let printed: Vec<_> = table.lines().filter(|l| l.starts_with(&prefix)).collect();
            assert_eq!(printed.len(), 1, "{id} is not printed exactly once");
            assert_eq!(
                readme
                    .lines()
                    .filter(|l| l.starts_with(&prefix))
                    .collect::<Vec<_>>(),
                printed,
                "{id} status drift"
            );
        }
        let seeds = parse_live_ids_file(include_str!("fixtures/kill_ledger/cortex.ids"))
            .expect("seed rows");
        assert_eq!(seeds.len(), KILLS.len());
        assert!(seeds.iter().all(|s| s.combined_hash.is_some()));
        assert_eq!(
            seeds.iter().map(|s| s.id.as_str()).collect::<BTreeSet<_>>(),
            KILLS.map(|k| k.0).into_iter().collect()
        );
        verify_live_kill_ids(&reg, &seeds).expect("seeded trigger and fallback texts");
        for (id, _, _) in KILLS {
            assert_eq!(row(&reg, id).kind, Some(Kind::Kill), "{id}");
        }

        // Every Cortex gate that a Bead names has a record.
        for (key, (_, named)) in bead_index(&root) {
            for g in named.iter().filter(|g| g.starts_with("GATE-CORTEX-")) {
                assert!(gates.contains(g), "{key} names {g}, which has no record");
            }
        }

        // A second record of one identifier is refused at load.
        let start = raw.find("[[gate]]\nid = \"GATE-CORTEX-09\"").expect("row");
        let end = raw[start + 8..]
            .find("\n[[gate]]\n")
            .map_or(raw.len(), |n| start + 8 + n);
        let twice = format!("{raw}\n{}\n", &raw[start..end]);
        let errs = parse_register_bytes(twice.as_bytes(), "twice.toml").expect_err("two records");
        assert!(
            errs.iter()
                .any(|v| v.reason == "duplicate-id"
                    && v.gate_id.as_deref() == Some("GATE-CORTEX-09")),
            "{errs:?}"
        );
    }

    #[test]
    fn declarations_agree_with_records() {
        let root = workspace_root();
        let reg = live();
        let collected = collect_crate_gate_decls(&root).expect("collect gate declarations");
        assert!(
            collected.parse_findings.is_empty(),
            "{:?}",
            collected.parse_findings
        );
        let findings = |c: &frob_conformance::register_agreement::CollectedDecls| -> Vec<String> {
            check_agreement(
                &reg,
                &SubsystemsRegistry::load(&root).expect("load subsystems.toml"),
                &ResolvedRegistry::load(&root.join(RESOLVED_DISCREPANCIES_PATH)).expect("resolved"),
                c,
                &AgreementOptions::default(),
            )
            .findings
            .iter()
            .filter(|f| {
                f.gate_id.starts_with("GATE-CORTEX-") || KILLS.iter().any(|k| k.0 == f.gate_id)
            })
            .map(|f| format!("{} {}", f.gate_id, f.field))
            .collect()
        };
        assert_eq!(findings(&collected), Vec::<String>::new());
        // N40-30 permits an owner to be pending before the decision is due.
        // The agreement check rejects duplicates even then. A decision that
        // has already been recorded must have its owner's declaration.
        for (id, _, _) in KILLS {
            if !row(&reg, id).kill.decisions.is_empty() {
                assert!(
                    collected
                        .decls
                        .iter()
                        .any(|d| d.decl.id == id && d.decl.is_owner()),
                    "{id} decided without an owner"
                );
            }
        }
        let declared = owners(&root);
        assert_eq!(
            declared.keys().cloned().collect::<BTreeSet<_>>(),
            GATES.iter().map(|g| gate_id(g.0)).collect()
        );
        // The general agreement check compares only the milestone names.
        // Keep the scope too, including the pilot reference on the M3 part.
        for (id, decl) in &declared {
            let parts: Vec<_> = row(&reg, id)
                .parts
                .iter()
                .map(|p| format!("{}: {}", p.milestone, p.scope.as_deref().unwrap_or("whole")))
                .collect();
            assert_eq!(decl.milestone_parts, parts, "{id}");
        }

        // A declaration that moves a milestone is a finding.
        let mut moved = collected.clone();
        for d in &mut moved.decls {
            if d.decl.id == "GATE-CORTEX-22" {
                d.decl.milestone_parts = vec!["M4: whole".to_owned()];
            }
        }
        assert_eq!(findings(&moved), ["GATE-CORTEX-22 milestone_parts"]);
    }

    #[test]
    fn claims_valid() {
        let reg = live();
        for (n, claim, _, _) in GATES {
            assert_eq!(row(&reg, &gate_id(n)).claim, Some(claim), "{}", gate_id(n));
        }
    }

    #[test]
    fn milestones() {
        let reg = live();
        for (n, _, parts, _) in GATES {
            let r = row(&reg, &gate_id(n));
            let got: Vec<&str> = r.parts.iter().map(|p| p.milestone.as_str()).collect();
            assert_eq!(got, parts, "{}", r.id);
        }
        // The M3 part of GATE-CORTEX-12 is read from the pilot register; no Bead records it.
        let r12 = row(&reg, "GATE-CORTEX-12");
        assert_eq!(r12.parts[0].pilot_scope_id(), Some("PILOT-RANK-01"));
        assert_eq!(r12.parts[0].status, Status::NotRun);
        assert_eq!(r12.parts[1].pilot_scope_id(), None);
        assert_eq!(r12.parts[1].scope.as_deref(), Some("on ours"));
        let declared = owners(&workspace_root());
        assert_eq!(declared["GATE-CORTEX-12"].chapter.measured_by, ["BD-328"]);
        // BD-301 measures adapter rows after the M2 milestone.
        assert_eq!(
            declared["GATE-CORTEX-19"].chapter.measured_by,
            ["N23b-32", "BD-301"]
        );
        let mut recorded = reg.clone();
        recorded.get_mut("GATE-CORTEX-12").expect("rank").parts[0].status = Status::Pass;
        assert!(
            validate_register(&recorded, &ValidationContext::default())
                .iter()
                .any(|v| v.gate_id.as_deref() == Some("GATE-CORTEX-12")
                    && v.reason == "pilot-scope-must-be-not-run")
        );
        for (id, decided, _) in KILLS {
            assert_eq!(row(&reg, id).kill.decided.as_deref(), Some(decided), "{id}");
        }
    }

    // A syntactically complete 'killed' part can outlive the decision that
    // authorized it. Replay from the failed parts so a missing, superseded or
    // differently scoped decision cannot justify a withdrawal.
    fn unsupported_kills(reg: &Register) -> Vec<String> {
        let mut replay = reg.clone();
        for r in &mut replay.gates {
            if r.id.starts_with("GATE-CORTEX-") {
                for part in &mut r.parts {
                    if part.status == Status::Killed {
                        part.status = Status::Fail;
                    }
                }
            }
        }
        let applied = apply_decisions(&replay);
        let mut unsupported = Vec::new();
        for r in reg
            .gates
            .iter()
            .filter(|r| r.id.starts_with("GATE-CORTEX-"))
        {
            for (part, expected) in r.parts.iter().zip(&row(&applied, &r.id).parts) {
                if part.status != Status::Killed {
                    continue;
                }
                // N40-01 permits a stored decision in detail alone. If the
                // structured fields are present, they must agree with replay.
                let detail = part.detail.as_deref().unwrap_or_default();
                let agrees = |stored: Option<&str>, wanted: Option<&str>| {
                    wanted.is_some_and(|value| {
                        stored.map_or_else(|| detail.contains(value), |s| s == value)
                    })
                };
                if expected.status != Status::Killed
                    || !agrees(part.kill_gate.as_deref(), expected.kill_gate.as_deref())
                    || !agrees(part.fallback.as_deref(), expected.fallback.as_deref())
                {
                    unsupported.push(r.id.clone());
                }
            }
        }
        unsupported
    }

    #[test]
    fn decisions_and_status_agree() {
        let reg = live();
        let context = ValidationContext {
            repo_root: Some(workspace_root()),
            kill: KillValidationContext {
                check_adr_files_exist: true,
                ..Default::default()
            },
            ..Default::default()
        };
        let violations: Vec<_> = validate_register(&reg, &context)
            .into_iter()
            .filter(|v| {
                v.gate_id.as_deref().is_some_and(|id| {
                    id.starts_with("GATE-CORTEX-") || KILLS.iter().any(|k| k.0 == id)
                })
            })
            .collect();
        assert!(violations.is_empty(), "{violations:?}");
        assert_eq!(unsupported_kills(&reg), Vec::<String>::new());

        // N40-03 step 7 applies only to failing parts of the current reading.
        // A withdrawn capability must name the fallback and the deciding ADR.
        let effective = apply_decisions(&reg);
        for (id, _, _) in KILLS {
            let kill = row(&reg, id);
            for (scope, decision) in decisions_in_force(kill, &reg) {
                if decision.outcome != KillOutcome::Fired {
                    continue;
                }
                let fallback = effective_fallback_text(kill, decision);
                for read in kill.kill.reads.iter().filter(|s| s.starts_with("GATE-")) {
                    let before = row(&reg, read);
                    let after = row(&effective, read);
                    for (old, new) in before.parts.iter().zip(&after.parts) {
                        if let (Some(needed), Some(actual)) = (&scope, &old.scope)
                            && !actual.contains(needed.as_str())
                        {
                            continue;
                        }
                        if old.status == Status::Fail {
                            assert_eq!(new.status, Status::Killed, "{id} reads {read}");
                            assert_eq!(new.kill_gate.as_deref(), Some(id), "{read}");
                            assert_eq!(new.fallback.as_deref(), Some(fallback.as_str()), "{read}");
                        } else {
                            assert_eq!(old.status, new.status, "{id} reads {read}");
                        }
                        if new.status == Status::Killed {
                            assert!(
                                new.detail
                                    .as_deref()
                                    .is_some_and(|d| d.contains(&decision.adr)),
                                "{read}"
                            );
                        }
                    }
                }
            }
        }

        // Exercise propagation and supersession even before M2 has decisions.
        let mut trial = reg.clone();
        let kernel = "KILL-LEARNKERN";
        let target = "GATE-CORTEX-02";
        let untouched = "GATE-CORTEX-05";
        trial.get_mut(target).expect("backward parity").parts[0].status = Status::Fail;
        trial.get_mut(untouched).expect("timing").parts[0].status = Status::NotRun;
        let fired = KillDecision {
            outcome: KillOutcome::Fired,
            adr: "docs/adr/ADR-KILL-LEARNKERN-M2.md".to_owned(),
            date: "2026-12-21".to_owned(),
            session: "synthetic-review".to_owned(),
            receipts: vec![],
            exit: None,
            scope: None,
            reading: None,
            deferred_to: None,
            reason: None,
            fallback_form: None,
        };
        trial
            .get_mut(kernel)
            .expect("kernel decision")
            .kill
            .decisions = vec![fired.clone()];
        let applied = apply_decisions(&trial);
        let killed = &row(&applied, target).parts[0];
        assert_eq!(killed.status, Status::Killed);
        assert_eq!(killed.kill_gate.as_deref(), Some(kernel));
        assert_eq!(killed.fallback, row(&trial, kernel).kill.fallback);
        assert!(
            killed
                .detail
                .as_deref()
                .is_some_and(|d| d.contains(&fired.adr))
        );
        assert_eq!(row(&applied, untouched).parts[0].status, Status::NotRun);
        assert!(unsupported_kills(&applied).is_empty());
        let mut stored = applied.clone();
        let part = &mut stored.get_mut(target).expect("stored decision").parts[0];
        part.kill_gate = None;
        part.fallback = None;
        assert!(unsupported_kills(&stored).is_empty());
        stored.get_mut(target).expect("stored decision").parts[0].fallback =
            Some("different fallback".to_owned());
        assert_eq!(unsupported_kills(&stored), [target]);

        let mut orphaned = applied.clone();
        orphaned
            .get_mut(kernel)
            .expect("decision")
            .kill
            .decisions
            .clear();
        assert_eq!(unsupported_kills(&orphaned), [target]);
        trial
            .get_mut(kernel)
            .expect("kernel decision")
            .kill
            .decisions
            .push(KillDecision {
                outcome: KillOutcome::NotFired,
                reading: Some(DecisionReading::Reopened),
                adr: "docs/adr/ADR-KILL-LEARNKERN-M2-reopened.md".to_owned(),
                receipts: vec!["e".repeat(64)],
                ..fired
            });
        assert_eq!(
            row(&apply_decisions(&trial), target).parts[0].status,
            Status::Fail
        );
        trial.get_mut(target).expect("backward parity").parts[0] = killed.clone();
        assert_eq!(unsupported_kills(&trial), [target]);
    }

    #[test]
    fn controls_nonempty() {
        let root = workspace_root();
        let reg = live();
        let (controls, _) = Controls::load(&root).expect("load controls.toml");
        let mut ours: BTreeSet<String> = BTreeSet::new();
        for (n, _, _, tiers) in GATES {
            let r = row(&reg, &gate_id(n));
            assert_eq!(r.tier, tiers, "{}", r.id);
            assert!(
                r.tier.iter().all(|spec| parse_tier_spec(spec).is_some()),
                "{}",
                r.id
            );
            assert!(!r.controls.is_empty(), "{} has no control", r.id);
            let inbound: BTreeSet<_> = controls
                .all()
                .iter()
                .filter(|c| c.gate.contains(&r.id))
                .map(|c| c.id.as_str())
                .collect();
            assert_eq!(
                r.controls
                    .iter()
                    .map(String::as_str)
                    .collect::<BTreeSet<_>>(),
                inbound,
                "{} one-way links",
                r.id
            );
            assert_eq!(r.controls.len(), inbound.len(), "{} duplicate links", r.id);
            for id in &r.controls {
                let c = controls
                    .get(id)
                    .unwrap_or_else(|| panic!("{}: {id} is not registered", r.id));
                assert!(c.gate.contains(&r.id), "{id} does not name {}", r.id);
                ours.insert(id.clone());
            }
            ours.insert(r.id.clone());
        }
        let gates = GateRegistry::load(&root).expect("load gates");
        let findings: Vec<_> = validate_controls(&controls, None, &gates, &root)
            .into_iter()
            .chain(check_registry(&gates, &controls).findings)
            .filter(|f| ours.contains(&f.record))
            .collect();
        assert!(findings.is_empty(), "{findings:?}");
    }

    #[test]
    fn published_cortex_plants() {
        // Read the committed join before any seeding, so a trial seed cannot
        // silently fill a missing control. A single defect may serve several gates.
        let root = workspace_root();
        let reg = live();
        let (controls, _) = Controls::load(&root).expect("controls");
        let (map, _) = SeedMap::load(&root).expect("seed map");
        let (catalogue, _) = Counterexamples::load(&root).expect("counterexamples");
        let mut selected = BTreeSet::new();
        for number in (246..=258).chain(508..=512) {
            let seed = format!("CX-{number}");
            let cx = catalogue.get(&seed).expect("N23-CX row");
            assert_eq!(cx.plant.len(), if number == 509 { 4 } else { 1 }, "{seed}");
            for p in &cx.plant {
                let id = map
                    .get(&seed, &p.id)
                    .unwrap_or_else(|| panic!("{seed} missing {}", p.id));
                let control = controls.get(id).expect("mapped control");
                assert!(selected.insert(id), "{id} assigned to two plants");
                assert_eq!(control.seed, seed);
                assert_eq!(control.kind, p.kind.unwrap_or(cx.control_kind), "{id}");
                assert_eq!(control.target, p.target.as_deref().unwrap_or(&p.id), "{id}");
                assert_eq!(control.feature, p.feature, "{id}");
                for g in p.gates.as_ref().expect("explicit N23-CX targets") {
                    assert!(
                        control.gate.contains(g) && row(&reg, g).controls.iter().any(|x| x == id),
                        "{id} missing {g}"
                    );
                }
            }
        }
        assert_eq!(selected.len(), 21);
        let control_set = |n| controls.for_gate(&gate_id(n));
        let four = control_set(4);
        let fifteen = control_set(15);
        // The N23b-07 corpus has ten detectors. Only the diagonal traction
        // and penetration pump fixtures also plant the ranking of N23b-08.
        for flag in [
            "dt-sensitive",
            "tier-sensitive",
            "parameter-sensitive",
            "law-sensitive",
            "tolerance-sensitive",
            "stiffness-sensitive",
            "rate-sensitive",
            "mirror-asymmetric",
            "leak-sensitive",
            "energy-created",
        ] {
            let fixture =
                format!("crates/frob-conformance/fixtures/cortex/exploits/{flag}/fixture.toml");
            let matched: Vec<_> = four
                .iter()
                .copied()
                .filter(|c| c.fixture.as_deref() == Some(fixture.as_str()))
                .collect();
            assert_eq!(matched.len(), 1, "{flag}");
            let c = matched[0];
            assert_eq!(c.kind, ControlKind::PlantedDesign);
            assert!(c.expect.contains(flag), "{}", c.id);
            assert_eq!(
                fifteen.contains(&c),
                matches!(flag, "law-sensitive" | "energy-created"),
                "{flag}"
            );
        }
        for n in [3, 11, 13, 14, 17, 22] {
            let id = gate_id(n);
            let comparison = control_set(n);
            for (name, kind) in [
                ("potency", ControlKind::PlantedDesign),
                ("a-a", ControlKind::Aa),
            ] {
                assert_eq!(
                    comparison
                        .iter()
                        .filter(|c| c.seed == id && c.kind == kind && c.target.ends_with(name))
                        .count(),
                    1,
                    "{id} {name}"
                );
            }
        }
        for (n, plant_names) in [
            (
                2,
                &[
                    "mean-for-sum",
                    "tanh-preactivation",
                    "adam-uncorrected",
                    "worker-order",
                ][..],
            ),
            (12, &["threshold-edit", "survivors-only", "winner-third"]),
            (
                16,
                &[
                    "drop-final-obs",
                    "merge-done",
                    "sanitize-nan",
                    "adapter-step",
                ],
            ),
        ] {
            let id = gate_id(n);
            let registered = control_set(n);
            for name in plant_names {
                assert_eq!(
                    registered
                        .iter()
                        .filter(|c| c.seed == id && c.target.ends_with(*name))
                        .count(),
                    1,
                    "{id} {name}"
                );
            }
        }
    }

    #[test]
    fn carriers_resolve() {
        let root = workspace_root();
        let index = bead_index(&root);
        let owners = owners(&root);
        let mut bad = Vec::new();
        for (id, decl) in &owners {
            assert!(!decl.chapter.measured_by.is_empty(), "{id} has no carrier");
            for key in &decl.chapter.measured_by {
                let (_, named) = index.get(key).expect("carrier in the index");
                assert!(named.contains(id), "{key} does not measure {id}");
            }
            bad.extend(
                decl.chapter
                    .measured_by
                    .iter()
                    .filter_map(|k| carrier_error(&index, k)),
            );
        }
        for (_, _, carriers) in KILLS {
            bad.extend(carriers.iter().filter_map(|k| carrier_error(&index, k)));
        }
        assert_eq!(bad, Vec::<String>::new());

        // The epic of GATE-CORTEX-17 may not stand in for the Bead that measures it.
        assert_eq!(
            carrier_error(&index, "BD-439").as_deref(),
            Some("BD-439 is epic")
        );

        // A kill gate that a declaration names reads that gate.
        let reg = live();
        for (id, decl) in &owners {
            if let Some(kill) = decl.chapter.kill.as_deref() {
                assert!(row(&reg, kill).kill.reads.contains(id), "{kill} reads {id}");
            }
        }
    }

    /// Synthetic, in-memory provenance. The control case must be valid before the
    /// single change under test. No claim is recorded and no file is written.
    fn violations_of_pass(edit: impl FnOnce(&mut GateRow)) -> Vec<Violation> {
        let mut reg = live();
        let r = reg.get_mut("GATE-CORTEX-09").expect("row");
        r.claim_id = Some(format!("clm:{}", "a".repeat(64)));
        r.parts[0].commit = "b".repeat(40);
        r.parts[0].command = "synthetic stride check".to_owned();
        r.parts[0].fingerprint = "synthetic-host".to_owned();
        r.parts[0].seed = "0".to_owned();
        r.parts[0].receipt = "c".repeat(64);
        r.parts[0].evidence = vec![format!("b3:{}", "d".repeat(64))];
        r.parts[0].status = Status::Pass;
        r.parts[0].measured = "element 3 read; stale epoch refused".to_owned();
        r.parts[0].recorded.date = "2026-12-21".to_owned();
        r.parts[0].recorded.session = "session:verifier".to_owned();
        r.parts[0].recorded.implemented_by = "session:implementer".to_owned();
        edit(r);
        validate_register(&reg, &ValidationContext::default())
            .into_iter()
            .filter(|v| v.gate_id.as_deref() == Some("GATE-CORTEX-09"))
            .collect()
    }

    fn refused(violations: &[Violation], reason: HarnessReason) -> bool {
        violations.iter().any(|v| v.harness_reason == Some(reason))
    }

    #[test]
    fn pass_refused_without_controls() {
        let reason = HarnessReason::PassWithoutControl;
        assert_eq!(violations_of_pass(|_| ()).len(), 0);
        assert!(refused(&violations_of_pass(|r| r.controls.clear()), reason));
    }

    #[test]
    fn pass_refused_self_recorded() {
        let reason = HarnessReason::SelfCertified;
        assert_eq!(violations_of_pass(|_| ()).len(), 0);
        let own = violations_of_pass(|r| {
            r.parts[0].recorded.implemented_by = "session:implementer, session:verifier".to_owned();
        });
        assert!(refused(&own, reason));
    }

    /// The numbers the chapter's table states and a recording session reads, by gate.
    const NUMBERS: [(u32, &[&str]); 20] = [
        (2, &["0.00001", "1000"]),
        (3, &["0.7"]),
        (5, &["1.25"]),
        (6, &["0", "9.9", "500", "1000"]),
        (7, &["3"]),
        (8, &["1000", "0.25", "32/9", "1.25", "1.6"]),
        (9, &["3"]),
        (10, &["10000"]),
        (11, &["0.70", "0.20", "0.95", "0.80"]),
        (12, &["10"]),
        (13, &["12", "4", "0.20", "0.95", "0.05", "10"]),
        (14, &["0.90"]),
        (15, &["0.10"]),
        (16, &["1000"]),
        (17, &["1.3"]),
        (18, &["2", "12", "29", "0.005", "0.6655", "100000", "64"]),
        (19, &["100"]),
        (
            20,
            &[
                "2000", "0.89", "50", "30", "0.785", "3", "0.05", "0.01", "36", "46", "74", "103",
            ],
        ),
        (21, &["41/45", "0", "2", "3", "1"]),
        (22, &["0.35", "0.5", "0.60"]),
    ];

    #[test]
    fn thresholds_numbers() {
        let owners = owners(&workspace_root());
        let full = |n| {
            owners[&gate_id(n)]
                .chapter
                .criterion
                .as_deref()
                .expect("full threshold")
        };
        assert!(full(18).contains("4/√N"));
        assert!(full(19).contains("100 of 100"));
        assert!(full(20).contains("78.5% ± 3"));
        for (n, expected) in NUMBERS {
            let have = &owners[&gate_id(n)].threshold_numbers;
            for x in expected {
                assert!(have.iter().any(|h| h == x), "{}: {x}", gate_id(n));
            }
        }
        // The register's brief and the full criterion hold no number the declaration omits.
        let reg = live();
        for (id, decl) in &owners {
            let brief = row(&reg, id).threshold.clone().unwrap_or_default();
            let full = decl.chapter.criterion.clone().unwrap_or_default();
            assert!(!full.is_empty(), "{id} has no criterion");
            for text in [&brief, &full] {
                assert_eq!(
                    missing_brief_numbers(text, &decl.threshold_numbers),
                    Vec::<String>::new(),
                    "{id}"
                );
            }
        }

        // Loosening GATE-CORTEX-05 from 1.25 to 1.5 is found.
        let five = &owners["GATE-CORTEX-05"];
        let loose: Vec<String> = five
            .threshold_numbers
            .iter()
            .map(|n| n.replace("1.25", "1.5"))
            .collect();
        let brief = row(&reg, "GATE-CORTEX-05")
            .threshold
            .clone()
            .unwrap_or_default();
        assert_eq!(missing_brief_numbers(&brief, &loose), ["1.25"]);
        let loose_row = brief.replace("1.25", "1.5");
        assert_eq!(
            missing_brief_numbers(&loose_row, &five.threshold_numbers),
            ["1.5"]
        );
    }
}
