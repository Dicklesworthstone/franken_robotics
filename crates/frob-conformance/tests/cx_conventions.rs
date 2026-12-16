#![deny(unsafe_code)]
//! N11-CX. Seed only disposable copies, including the negative join cases.
#[path = "support/cx_conventions.rs"]
pub mod conventions;

use conventions::{GATES, IDS, PLANTS, check, numbers};
use frob_conformance::{
    alloc::ALLOCATIONS_PATH,
    catalogue,
    counterexamples::{
        JoinOptions, RULE_GATES_PATH, RuleGates, SEED_FINDINGS_PATH, SEED_MAP_PATH,
        SeedFindingKind, SeedOutput, join_tree, seed_tree, serialize_counterexamples_file,
    },
    gates_v0::{GATES_PATH, GateRegistry},
    pilots::load_register,
};
use frob_core::{
    id::hash_blob,
    testkit::registry::{
        CONTROLS_PATH, COUNTEREXAMPLES_PATH, Counterexample, Counterexamples, KNOWN_ANSWERS_PATH,
        PlanCase, RELATIONS_PATH,
    },
};
use std::{
    collections::BTreeSet,
    fs,
    io::{self, Write as _},
    path::{Path, PathBuf},
};

// The e2e script reads these records from the test executable's stdout.
fn log(line: impl std::fmt::Display) {
    writeln!(io::stdout().lock(), "{line}").unwrap();
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}
fn live() -> Counterexamples {
    Counterexamples::load(&root()).unwrap().0
}

fn scratch() -> PathBuf {
    let dir = std::env::var_os("FROB_CX_SCRATCH")
        .map_or_else(|| PathBuf::from(env!("CARGO_TARGET_TMPDIR")), PathBuf::from)
        .join(format!(
            "conventions-{}-{}",
            std::process::id(),
            std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos()
        ));
    let source = root();
    for path in [
        ALLOCATIONS_PATH,
        COUNTEREXAMPLES_PATH,
        CONTROLS_PATH,
        KNOWN_ANSWERS_PATH,
        RELATIONS_PATH,
        GATES_PATH,
        RULE_GATES_PATH,
        SEED_MAP_PATH,
        SEED_FINDINGS_PATH,
        "registries/risks.toml",
        "registries/certifiers.toml",
        "registries/safety.toml",
        "crates/frob-conformance/registry/certifiers.toml",
        "crates/frob-conformance/registry/safety.toml",
    ] {
        if source.join(path).is_file() {
            fs::create_dir_all(dir.join(path).parent().unwrap()).unwrap();
            fs::copy(source.join(path), dir.join(path)).unwrap();
        }
    }
    dir
}

fn reject(name: &str, id: &str, alter: impl FnOnce(&mut Vec<Counterexample>)) {
    let dir = scratch();
    let mut rows = live().all().to_vec();
    alter(&mut rows);
    fs::write(
        dir.join(COUNTEREXAMPLES_PATH),
        serialize_counterexamples_file(&rows),
    )
    .unwrap();
    let result = Counterexamples::load(&dir)
        .map_err(|e| e.to_string())
        .and_then(|(rows, _)| numbers(&rows, &root()));
    let why = result.expect_err("corrupt chapter passed");
    assert!(
        why.contains(id) || (name == "missing-entry" && why.contains("N11-CX")),
        "{name}: {why}"
    );
    log(format_args!("CONVENTIONS_REJECT {name} {id} {why}"));
}

#[test]
fn cx_registry_conventions_complete() {
    check(&live(), &root()).unwrap();
    let bytes = fs::read(root().join(COUNTEREXAMPLES_PATH)).unwrap();
    assert_eq!(
        catalogue::print(&bytes).unwrap(),
        fs::read_to_string(root().join(catalogue::COUNTEREXAMPLES_PRINTOUT_PATH)).unwrap()
    );
    reject("missing-entry", "CX-098", |rows| {
        rows.retain(|c| c.id != "CX-098")
    });
}

#[test]
fn cx_conventions_plan_case() {
    check(&live(), &root()).unwrap();
    reject("plan-case", "CX-098", |rows| {
        rows.iter_mut()
            .find(|r| r.id == "CX-098")
            .unwrap()
            .plan_case = PlanCase::Words
    });
}

#[test]
fn cx_conventions_numbers() {
    numbers(&live(), &root()).unwrap();
    reject("wrong-mass", "CX-101", |rows| {
        let c = rows.iter_mut().find(|r| r.id == "CX-101").unwrap();
        c.case = c.case.replace("64.8 kg", "6.48 kg");
    });
}

fn seeded() -> (PathBuf, SeedOutput) {
    let dir = scratch();
    let pilots = load_register(&root()).unwrap();
    let first = seed_tree(&dir, Some(&pilots)).unwrap();
    let bytes = fs::read(dir.join(CONTROLS_PATH)).unwrap();
    let after = seed_tree(&dir, Some(&pilots)).unwrap();
    assert!(after.is_noop());
    assert_eq!(first.seed_map, after.seed_map);
    assert_eq!(bytes, fs::read(dir.join(CONTROLS_PATH)).unwrap());
    let report = join_tree(&dir, JoinOptions::default()).unwrap();
    assert!(report.is_ok(), "{:?}", report.first_failure());
    log(format_args!("CONVENTIONS_DIGEST {}", hash_blob(&bytes)));
    (dir, after)
}

#[test]
fn cx_conventions_gates() {
    check(&live(), &root()).unwrap();
    reject("missing-gate", "CX-100", |rows| {
        rows.iter_mut()
            .find(|r| r.id == "CX-100")
            .unwrap()
            .rule_ids
            .retain(|g| g != "GATE-MARROW-04");
    });
    // Exercise the unassigned-rule path even after the owner adds a gate.
    let dir = scratch();
    let (map, _) = RuleGates::load(&dir).unwrap();
    let mut unassigned = RuleGates::default();
    for e in map.iter() {
        if e.id != "§11.5" && e.id != "FROB-REF-168" {
            unassigned.insert(&e.id, e.gates.clone(), &e.source);
        }
    }
    fs::write(dir.join(RULE_GATES_PATH), unassigned.to_canonical_toml()).unwrap();
    let pilots = load_register(&root()).unwrap();
    let mut out = seed_tree(&dir, Some(&pilots)).unwrap();
    assert!(out.findings.has_rule_without_gate("CX-101", PLANTS[3]));
    assert!(join_tree(&dir, JoinOptions::default()).unwrap().is_ok());
    out.findings.findings.retain(|f| f.entry != "CX-101");
    fs::write(
        dir.join(SEED_FINDINGS_PATH),
        out.findings.to_canonical_toml(),
    )
    .unwrap();
    let report = join_tree(&dir, JoinOptions::default()).unwrap();
    assert!(
        report
            .findings
            .iter()
            .any(|f| f.to_string().contains("CX-101"))
    );
    log("CONVENTIONS_REJECT missing-finding CX-101");
}

#[test]
fn cx_controls_have_gates_and_targets() {
    let (dir, out) = seeded();
    let gates = GateRegistry::load(&dir).unwrap();
    let rules = RuleGates::load(&dir).unwrap().0;
    let rows = live();
    let mut bound = BTreeSet::new();
    let mut findings = 0;
    for (i, id) in IDS.iter().enumerate() {
        let row = rows.get(id).unwrap();
        let expected = rules.resolve_rule_ids(&row.rule_ids, &gates);
        if i != 3 {
            assert_eq!(expected, GATES[i], "{id}");
        }
        let nc = out.seed_map.get(id, PLANTS[i]);
        if i == 3 && expected.is_empty() {
            assert!(nc.is_none());
            assert!(out.findings.findings.iter().any(|f| f.entry == *id
                && f.plant == PLANTS[i]
                && f.reason == SeedFindingKind::RuleWithoutGate
                && f.dispositions.iter().any(|d| d == "gate-added")));
            findings += 1;
            log(format_args!(
                "CONVENTIONS_ROW {id} pending gate-added FROB-REF-168"
            ));
            continue;
        }
        let matches: Vec<_> = out.controls.iter().filter(|c| c.seed == *id).collect();
        let [c] = matches.as_slice() else {
            panic!("{id}: expected one control")
        };
        assert_eq!(Some(c.id.as_str()), nc);
        assert!(bound.insert(c.id.as_str()));
        assert_eq!(c.target, PLANTS[i]);
        assert_eq!(c.expect, row.case);
        assert_eq!(c.gate, expected);
        assert_eq!(c.kind, row.control_kind);
        assert_eq!(c.fixture, row.plant[0].fixture);
        log(format_args!(
            "CONVENTIONS_ROW {id} {} {} {:?}",
            c.id, c.target, c.gate
        ));
    }
    assert_eq!(bound.len() + findings, 8);
    let mut pending = 0;
    for key in ["KA-194", "KA-204"] {
        if !out.known_answers.iter().any(|r| r.id == key) {
            assert!(!out.controls.iter().any(|c| c.seed == key));
            pending += 1;
            log(format_args!("CONVENTIONS_KA {key} pending N11-KA"));
            continue;
        }
        let matches: Vec<_> = out.controls.iter().filter(|c| c.seed == key).collect();
        let [c] = matches.as_slice() else {
            panic!("{key} missing distinct KA control")
        };
        assert!(bound.insert(c.id.as_str()));
        assert!(!c.gate.is_empty() && !c.target.is_empty());
        assert!(out.seed_map.has_mapping_for_nc(key, &c.id));
        log(format_args!(
            "CONVENTIONS_KA {key} {} {} {:?}",
            c.id, c.target, c.gate
        ));
    }
    log(format_args!(
        "CONVENTIONS_COUNTS entries={} controls={} findings={findings} pending={pending}",
        IDS.len(),
        bound.len()
    ));
    assert_eq!(bound.len() + findings + pending, 10);
    if std::env::var("FROB_MILESTONE_EXIT").is_ok_and(|v| v == "1" || v == "true") {
        assert_eq!(
            bound.len(),
            10,
            "conventions exit requires all ten controls"
        );
    }
}
