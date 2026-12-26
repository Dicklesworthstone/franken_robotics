#![deny(unsafe_code)]
#![allow(clippy::print_stdout)]

//! RC2-52. Check the wiring before a recorder tries to cite a tier receipt.
//! An obligation reserves a real check for its owner. Only the runner can
//! turn a runnable plant into a caught control.

use std::collections::{BTreeMap, BTreeSet};

use frob_conformance::control_runner::is_not_yet_due;
use frob_conformance::controls::is_valid_seed_form;
use frob_conformance::counterexamples::rule_gates::RuleGates;
use frob_conformance::gates_v0::{GateRegistry, GateRow};
use frob_conformance::nongoals::detect_active_milestone;
use frob_conformance::reasons::workspace_root;
use frob_conformance::review_log::load_bead_statuses;
use frob_conformance::tiers::{Milestone, Site, Tier};
use frob_core::testkit::registry::{Control, ControlState, Controls};

#[path = "g0/lemma_gates.rs"]
mod lemma_gates;

#[test]
fn lemma_flags_require_an_accepted_proof_and_keep_the_export_sweep_open() {
    use frob_conformance::tiers::{Ctx, Outcome, RunOptions, builtins, select_entries};

    let opts = RunOptions {
        filter: Some("GATE-LEMMA-06".into()),
        milestone: Milestone::M0,
        ..RunOptions::from_env()
    };
    let table = builtins::g0_table()
        .and_then(lemma_gates::extend)
        .expect("G0 Lemma table");
    let selected = select_entries(&table, &opts).expect("bare gate filter");
    for (id, site) in [
        ("lemma_gates::certificate_flags", Site::Auditor),
        ("lemma_gates::export", Site::Host),
    ] {
        let entry = selected
            .entries
            .iter()
            .find(|e| e.id == id && e.site == site)
            .expect("registered Lemma callback");
        let mut ctx = Ctx {
            seed: 0,
            tier: Tier::G0Laws,
            site,
            milestone: Milestone::M0,
            workspace_root: workspace_root(),
            requested_count: None,
            target_count: None,
        };
        let result = (entry.run)(&mut ctx);
        if site == Site::Auditor {
            assert!(matches!(result, Outcome::Pass { .. }), "{id}: {result:?}");
        } else {
            assert!(
                matches!(&result, Outcome::Obligation { reason } if reason.contains("N12-11")),
                "{id}: {result:?}"
            );
        }
        ctx.workspace_root.push("registries/gates.toml");
        assert!(
            matches!((entry.run)(&mut ctx), Outcome::Fail { .. }),
            "{id} ignored missing input"
        );
    }
    let example = workspace_root().join("crates/frob-cert/tests/golden/stance_inclusion.frobcert");
    let bytes = std::fs::read(example).expect("out-of-scope schema example");
    assert_eq!(
        frob_conformance::control_runner::lemma::check_envelope_flags(&bytes),
        Ok(None)
    );
    let err = lemma_gates::flag_probes(&bytes)
        .expect_err("valid flags cannot rescue an unsupported proof");
    assert!(err.contains("kind.out-of-scope"), "{err}");
}

type Gaps = BTreeMap<String, Vec<String>>;

struct Exception<'a> {
    gate: &'a str,
    owner: &'a str,
    reason: &'a str,
}

// No M0/M1 gate is exempt from registration.
const SHORT_LIST: [Exception<'static>; 0] = [];

fn due(gate: &GateRow) -> Milestone {
    Milestone::parse(&gate.milestone).expect("validated gate milestone")
}

fn assigned(raw: &str) -> bool {
    raw.split_once(':').is_some_and(|(program, site)| {
        Tier::parse(program).is_some_and(|t| t.code() == program)
            && Site::parse(site).is_some_and(|s| s.as_str() == site)
    })
}

fn problems(gate: &GateRow, rows: &[&Control], rules: &RuleGates) -> Vec<String> {
    let mut errors = Vec::new();
    if gate.tier.is_empty() || !gate.tier.iter().all(|tier| assigned(tier)) {
        errors.push(format!("missing or invalid tier {:?}", gate.tier));
    }
    let registered: BTreeSet<_> = gate.controls.iter().map(String::as_str).collect();
    let reverse: BTreeSet<_> = rows.iter().map(|c| c.id.as_str()).collect();
    if registered.is_empty() {
        errors.push("empty controls".into());
    }
    if registered.len() != gate.controls.len() || reverse.len() != rows.len() {
        errors.push("duplicate control".into());
    }
    for id in registered.symmetric_difference(&reverse) {
        errors.push(format!("{id} missing or one-way control link"));
    }
    let mut due_control = false;
    for c in rows {
        let direct = c.seed.starts_with("GATE-") || c.seed.starts_with("INT-");
        if direct && c.seed != gate.id {
            // One mutation may serve multiple gates. It must still serve its
            // own seed, and cannot be the sole registration of another gate.
            if !c.gate.contains(&c.seed) {
                errors.push(format!("{} seeded by another gate {}", c.id, c.seed));
            }
            continue;
        }
        if !is_valid_seed_form(&c.seed, c.permanent) {
            errors.push(format!("{} invalid seed {}", c.id, c.seed));
        }
        // Admission controls use a rule as their seed. A well-formed rule
        // for another admission cannot supply this gate's due control.
        if (c.seed.starts_with("INV-") || c.seed.starts_with("PO-"))
            && !rules
                .get(&c.seed)
                .is_some_and(|r| r.gates.contains(&gate.id))
        {
            errors.push(format!(
                "{} seed {} does not cover {}",
                c.id, c.seed, gate.id
            ));
            continue;
        }
        due_control |= registered.contains(c.id.as_str()) && !is_not_yet_due(c, due(gate));
    }
    if !registered.is_empty() && !due_control {
        errors.push(format!("no own control due by {}", gate.milestone));
    }
    errors
}

fn inspect(
    gates: &GateRegistry,
    controls: &Controls,
    rules: &RuleGates,
    current: Milestone,
) -> Gaps {
    let mut gaps = Gaps::new();
    // GateRegistry excludes kill rows. Earlier registrations also stay
    // protected when a milestone exits.
    for gate in gates.all() {
        let rows = controls.for_gate(&gate.id);
        let errors = problems(gate, &rows, rules);
        if due(gate).number() > current.number() + 1 {
            if !errors.is_empty() {
                println!(
                    "later\t{}\t{}\t{}",
                    gate.milestone,
                    gate.id,
                    errors.join(", ")
                );
            }
            continue;
        }
        let states = rows
            .iter()
            .map(|c| {
                let state = if is_not_yet_due(c, due(gate)) {
                    "not-yet-due"
                } else if c.state == ControlState::Obligation {
                    "obligation"
                } else {
                    "runnable"
                };
                format!("{}={state}", c.id)
            })
            .collect::<Vec<_>>();
        println!(
            "gate\t{}\t{}\t{}\t{}",
            gate.milestone,
            gate.id,
            gate.tier.join(","),
            states.join(",")
        );
        if !errors.is_empty() {
            gaps.insert(gate.id.clone(), errors);
        }
    }
    gaps
}

fn check_short_list(
    gaps: &Gaps,
    list: &[Exception<'_>],
    statuses: &BTreeMap<String, String>,
) -> Result<(), String> {
    for item in list {
        if !gaps.contains_key(item.gate) {
            return Err(format!("{} has no gap to exempt", item.gate));
        }
        if item.reason.trim().is_empty()
            || !matches!(
                statuses.get(item.owner).map(String::as_str),
                Some("open" | "in_progress" | "blocked")
            )
        {
            return Err(format!(
                "{} needs an open owner and reason ({})",
                item.gate, item.owner
            ));
        }
    }
    Ok(())
}

fn live() -> (GateRegistry, Controls, RuleGates) {
    let root = workspace_root();
    let gates = GateRegistry::load(&root).expect("load gates.toml");
    let (controls, present) = Controls::load(&root).expect("load controls.toml");
    assert!(
        present && !controls.all().is_empty(),
        "missing control registry"
    );
    assert!(!gates.all().is_empty(), "missing gate register");
    let (rules, present) = RuleGates::load(&root).expect("load rule_gates.toml");
    assert!(present && !rules.is_empty(), "missing rule-to-gate map");
    (gates, controls, rules)
}

#[test]
fn gates_due_soon_are_recordable() {
    let (gates, controls, rules) = live();
    let root = workspace_root();
    let current = detect_active_milestone(&root).expect("read milestones.toml");
    let current = Milestone::parse(&current).expect("active milestone M0..M8");
    println!("\nrecordability\tmilestone\tgate\ttier\tcontrols");
    let mut gaps = inspect(&gates, &controls, &rules, current);
    let list: &[Exception<'_>] = &SHORT_LIST;
    if !list.is_empty() {
        let statuses = load_bead_statuses(&root).expect("read Bead statuses");
        check_short_list(&gaps, list, &statuses).expect("stale exception");
        for item in list {
            gaps.remove(item.gate);
        }
    }
    assert!(
        gaps.is_empty(),
        "registration gaps at {current} and its next milestone: {gaps:#?}"
    );
}

#[test]
fn short_list_only_names_open_beads() {
    let gaps = Gaps::from([("GATE-TEST-01".into(), vec!["empty controls".into()])]);
    let mut item = Exception {
        gate: "GATE-TEST-01",
        owner: "BD-123",
        reason: "missing endpoint mutation",
    };
    let mut states = BTreeMap::new();
    for status in [None, Some("closed"), Some("open")] {
        if let Some(s) = status {
            states.insert(item.owner.to_owned(), s.to_owned());
        }
        assert_eq!(
            check_short_list(&gaps, std::slice::from_ref(&item), &states).is_ok(),
            status == Some("open")
        );
    }
    item.reason = " ";
    assert!(check_short_list(&gaps, &[item], &states).is_err());
}

#[test]
fn short_list_entry_without_a_gap_fails() {
    let item = Exception {
        gate: "GATE-GAUNT-01",
        owner: "BD-123",
        reason: "tier not assigned",
    };
    let states = BTreeMap::from([("BD-123".into(), "open".into())]);
    let error = check_short_list(&Gaps::new(), &[item], &states).unwrap_err();
    assert_eq!(error, "GATE-GAUNT-01 has no gap to exempt");
}

#[test]
fn missing_tier_empty_controls_and_wrong_seed_name_the_gate() {
    let (gates, controls, rules) = live();
    let original = gates.get("GATE-GAUNT-01").expect("M0 gate");
    let rows = controls.for_gate(&original.id);
    assert!(problems(original, &rows, &rules).is_empty());
    let caught = |plant: &str, row: &GateRow, controls: &[&Control], why: &str| {
        let errors = problems(row, controls, &rules);
        assert!(
            errors.iter().any(|e| e.contains(why)),
            "{}: {plant}: {errors:?}",
            row.id
        );
        println!("\nplant\t{}\t{plant}\tcaught\t{why}", row.id);
    };
    let mut row = original.clone();
    row.tier.clear();
    caught("missing-tier", &row, &rows, "missing or invalid tier");
    row.tier = vec!["unassigned".into()];
    assert!(!problems(&row, &rows, &rules).is_empty());
    row = original.clone();
    row.controls.clear();
    caught("empty-controls", &row, &rows, "empty controls");
    let mut wrong = controls.get("NC-0001").expect("empty-gate plant").clone();
    wrong.seed = gates.get("GATE-GAUNT-05").expect("other gate").id.clone();
    let mut swapped = rows;
    let slot = swapped
        .iter_mut()
        .find(|r| r.id == wrong.id)
        .expect("linked control");
    *slot = &wrong;
    caught(
        "wrong-seed",
        original,
        &swapped,
        "NC-0001 seeded by another gate GATE-GAUNT-05",
    );
}

#[test]
fn an_admission_cannot_borrow_another_invariant() {
    let (gates, controls, rules) = live();
    let gate = gates.get("INT-TOOLCHAIN-01").expect("T-column admission");
    let mut plant = controls.get("NC-2790").expect("dirty sibling").clone();
    let mut rows = controls.for_gate(&gate.id);
    assert!(problems(gate, &rows, &rules).is_empty());
    plant.seed = "INV-SUITE-02".into();
    assert!(rules.get(&plant.seed).is_some());
    *rows
        .iter_mut()
        .find(|c| c.id == plant.id)
        .expect("linked plant") = &plant;
    let errors = problems(gate, &rows, &rules);
    assert!(
        errors
            .iter()
            .any(|e| e == "NC-2790 seed INV-SUITE-02 does not cover INT-TOOLCHAIN-01"),
        "{errors:?}"
    );
}
