#![deny(unsafe_code)]

//! Arena counterexample registry unit tests (`N24-CX`, Appendix N.21, §24.5, §24.8,
//! §24.10–§24.13, §24.19–§24.23, §0.7; `CX-259..=CX-269` + late block `CX-522..=CX-529`).
//!
//! Operates strictly on real workspace registries and isolated scratch copies
//! (zero mocks, zero `unsafe`, D0 deterministic, never mutates tracked files,
//! never deletes files per `AGENTS.md` Rule 6).
//!
//! Named unit tests (`N24-CX` Test Plan):
//! - `registry_has_19_arena_entries`
//! - `every_entry_has_plant_and_gate`
//! - `entries_in_n38b05_schema`
//! - `fact_entries_follow_pilots`
//! - `cx268_same_as_cx179`
//! - `case_numbers_match`
//! - `not_run_entries_have_milestones`
//! - `late_entries_in_block`
//! - `seed_idempotent_and_join_passes`

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::alloc::{ALLOCATIONS_PATH, AllocationLedger, RegistryKind, validate_cx_rows};
use frob_conformance::controls::{CONTROLS_PATH, load_and_validate};
use frob_conformance::counterexamples::{
    CERTIFIERS_PATH, CxValidationOptions, JoinOptions, RULE_GATES_PATH, SAFETY_CATALOGUE_PATH,
    SEED_FINDINGS_PATH, SEED_MAP_PATH, join_tree, seed_tree, serialize_counterexamples_file,
    validate_report as validate_cx,
};
use frob_conformance::gates_v0::{GATES_PATH, GateRegistry};
use frob_conformance::pilots::{RerunStatus, load_register as load_pilots, rerun_status_in};
use frob_conformance::reasons::HarnessReason;
use frob_core::testkit::registry::{
    COUNTEREXAMPLES_PATH, ControlKind, ControlState, Controls, Counterexample, Counterexamples,
    KNOWN_ANSWERS_PATH, PlanCase,
};

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

const PLAN_TIME_ARENA_IDS: [&str; 11] = [
    "CX-259", "CX-260", "CX-261", "CX-262", "CX-263", "CX-264", "CX-265", "CX-266", "CX-267",
    "CX-268", "CX-269",
];

const LATE_ARENA_SPECS: [(&str, &str); 8] = [
    ("CX-522", "ARENA-W1"),
    ("CX-523", "ARENA-W2"),
    ("CX-524", "ARENA-A1"),
    ("CX-525", "ARENA-A2"),
    ("CX-526", "ARENA-I1"),
    ("CX-527", "ARENA-I2"),
    ("CX-528", "ARENA-E1"),
    ("CX-529", "ARENA-E2"),
];

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("resolve workspace root")
}

fn scratch_dir(tag: &str) -> PathBuf {
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = base
        .join("frob-n24-cx")
        .join(format!("{tag}-{}-{seq}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn copy_registry_tree(src: &Path, dst: &Path) {
    let files = [
        "franken-stack.lock",
        "Cargo.toml",
        GATES_PATH,
        "registries/risks.toml",
        "registries/decisions.toml",
        "registries/refusals.toml",
        "registries/invariants.toml",
        CERTIFIERS_PATH,
        SAFETY_CATALOGUE_PATH,
        ALLOCATIONS_PATH,
        COUNTEREXAMPLES_PATH,
        KNOWN_ANSWERS_PATH,
        CONTROLS_PATH,
        RULE_GATES_PATH,
        SEED_MAP_PATH,
        SEED_FINDINGS_PATH,
        "crates/frob-conformance/registry/relations.toml",
        "crates/frob-conformance/registry/pilots.toml",
        "crates/frob-conformance/registry/certifiers.toml",
        "crates/frob-conformance/registry/safety.toml",
        "crates/frob-conformance/registry/constructions.toml",
        "crates/frob-conformance/registry/bets.toml",
        "crates/frob-conformance/registry/obligations.toml",
        "crates/frob-conformance/registry/carried_v02.toml",
        "crates/frob-conformance/registry/control_history.ndjson",
        "crates/frob-conformance/registry/control_reviews.toml",
    ];
    for rel in files {
        let s = src.join(rel);
        if s.is_file() {
            let d = dst.join(rel);
            if let Some(parent) = d.parent() {
                fs::create_dir_all(parent).expect("mkdir parent");
            }
            fs::copy(&s, &d).expect("copy registry file");
        }
    }
    #[cfg(unix)]
    for dir_rel in ["docs", "receipts", "fixtures"] {
        let from = src.join(dir_rel);
        let to = dst.join(dir_rel);
        if from.is_dir() && !to.exists() {
            std::os::unix::fs::symlink(&from, &to).expect("symlink support dir");
        }
    }
}

fn all_arena_ids() -> Vec<&'static str> {
    let mut ids: Vec<&'static str> = PLAN_TIME_ARENA_IDS.to_vec();
    for &(id, _) in &LATE_ARENA_SPECS {
        ids.push(id);
    }
    ids
}

fn arena_rows(cxs: &Counterexamples) -> Vec<Counterexample> {
    all_arena_ids()
        .into_iter()
        .map(|id| {
            let row = cxs.get(id);
            assert!(row.is_some(), "missing Arena counterexample `{id}`");
            row.expect("checked above").clone()
        })
        .collect()
}

#[test]
fn registry_has_19_arena_entries() {
    let root = workspace_root();
    let (cxs, found) = Counterexamples::load(&root).expect("load counterexamples.toml");
    assert!(found);
    let rows = arena_rows(&cxs);
    assert_eq!(
        rows.len(),
        19,
        "N24-CX must register 11 plan-time + 8 late rows"
    );

    let report = validate_cx(&cxs, &CxValidationOptions::for_root(&root));
    assert!(
        report.is_ok(),
        "live counterexamples.toml failed validation: {:?}",
        report.errors
    );
    let arena_ch = report
        .chapters
        .iter()
        .find(|c| c.bead == "N24-CX")
        .expect("N24-CX chapter entry present");
    assert_eq!(arena_ch.present, 11);
    assert_eq!(arena_ch.expected, 11);
    assert!(!arena_ch.pending);

    let cx269 = cxs.get("CX-269").expect("CX-269 present");
    assert_eq!(cx269.plan_case, PlanCase::Words);
    assert!(!cx269.numeric);

    assert!(cxs.get("CX-259").expect("CX-259").rule.contains("C-30"));
    assert!(cxs.get("CX-259").expect("CX-259").rule.contains("§38.7"));
    assert!(
        cxs.get("CX-262")
            .expect("CX-262")
            .rule
            .contains("GATE-ARENA-04")
    );
    assert!(
        cxs.get("CX-265")
            .expect("CX-265")
            .rule
            .contains("eval.preanalyze")
    );
    assert!(
        cxs.get("CX-267")
            .expect("CX-267")
            .rule
            .contains("GATE-QUAL-01")
    );
}

#[test]
fn every_entry_has_plant_and_gate() {
    let root = workspace_root();
    let (cxs, _) = Counterexamples::load(&root).expect("load counterexamples.toml");
    let gates = GateRegistry::load(&root).expect("load registries/gates.toml");
    let gate_ids: BTreeSet<&str> = gates.all().iter().map(|g| g.id.as_str()).collect();
    let rows = arena_rows(&cxs);

    let tmp = scratch_dir("plant-and-gate");
    copy_registry_tree(&root, &tmp);
    let seeded = seed_tree(&tmp, None).expect("seed_tree on scratch copy");
    let finding_seeds: BTreeSet<&str> = seeded
        .findings
        .findings
        .iter()
        .map(|f| f.entry.as_str())
        .collect();

    for row in &rows {
        assert!(
            matches!(
                row.control_kind,
                ControlKind::Mutation
                    | ControlKind::PlantedInput
                    | ControlKind::PlantedDesign
                    | ControlKind::PlantedWorld
                    | ControlKind::Aa
            ),
            "{}: unexpected control_kind {:?}",
            row.id,
            row.control_kind
        );
        assert!(
            !row.plant.is_empty(),
            "{}: must declare at least one plant",
            row.id
        );
        for p in &row.plant {
            assert!(
                p.id.contains(':'),
                "{}: plant `{}` must name `<planting-bead>:<name>`",
                row.id,
                p.id
            );
        }
        let has_direct_gate = row.rule_ids.iter().any(|r| gate_ids.contains(r.as_str()));
        let resolved_in_seed = seeded
            .controls
            .iter()
            .any(|c| c.seed == row.id && !c.gate.is_empty());
        let in_findings = finding_seeds.contains(row.id.as_str());
        assert!(
            has_direct_gate || resolved_in_seed || in_findings,
            "{}: must resolve to a gate or appear in seed_findings.toml",
            row.id
        );
    }
}

#[test]
fn entries_in_n38b05_schema() {
    let root = workspace_root();
    let (cxs, _) = Counterexamples::load(&root).expect("load counterexamples.toml");
    assert_eq!(arena_rows(&cxs).len(), 19);

    for bad_field in [
        "mutant = \"legacy shortcut mutant\"\n",
        "caught_by = \"legacy test name\"\n",
    ] {
        let bad_toml = format!(
            "schema = \"frob.gauntlet.counterexamples/1\"\n\n\
             [[cx]]\n\
             id = \"CX-259\"\n\
             shortcut = \"bad\"\n\
             case = \"bad case 1\"\n\
             numeric = true\n\
             plan_case = \"numbers\"\n\
             rule = \"C-30\"\n\
             rule_ids = [\"C-30\"]\n\
             defined_in = \"§24.5\"\n\
             label = \"DESIGN\"\n\
             control_kind = \"mutation\"\n\
             plant = \"N24c-02:cx-259\"\n\
             {bad_field}"
        );
        let err = Counterexamples::parse_str(&bad_toml, COUNTEREXAMPLES_PATH)
            .expect_err("unknown field must be rejected by N38b-05 schema parser");
        assert!(
            err.to_string().contains("unknown")
                || err.to_string().contains("mutant")
                || err.to_string().contains("caught_by"),
            "unexpected parse error: {err}"
        );
    }
}

#[test]
fn fact_entries_follow_pilots() {
    let root = workspace_root();
    let (cxs, _) = Counterexamples::load(&root).expect("load counterexamples.toml");
    let pilots = load_pilots(&root).expect("load pilots.toml");

    let cx263 = cxs.get("CX-263").expect("CX-263");
    let cx264 = cxs.get("CX-264").expect("CX-264");
    assert!(cx263.label.contains("PILOT-PT-16"));
    assert!(cx264.label.contains("PILOT-PT-18"));

    let st16 = rerun_status_in(&pilots, "PILOT-PT-16", Some(&root), None)
        .expect("PILOT-PT-16 in pilots.toml");
    let st18 = rerun_status_in(&pilots, "PILOT-PT-18", Some(&root), None)
        .expect("PILOT-PT-18 in pilots.toml");
    assert_eq!(st16, RerunStatus::Reproduced);
    assert_eq!(st18, RerunStatus::NotRun);
    assert_eq!(cx263.rerun, Some(true));
    assert!(!cx263.rerun_receipt.trim().is_empty());
    assert_eq!(cx264.rerun, Some(false));
    assert!(cx264.rerun_receipt.trim().is_empty());

    // 1. `rerun = true` against `registered` PILOT-PT-18 must fail with `rerun-disagrees-with-pilot`.
    let mut bad_rows = cxs.all().to_vec();
    let r264 = bad_rows
        .iter_mut()
        .find(|r| r.id == "CX-264")
        .expect("CX-264");
    r264.rerun = Some(true);
    r264.rerun_receipt =
        "blake3:0000000000000000000000000000000000000000000000000000000000000000".to_owned();
    let bad_cxs = Counterexamples::parse_str(
        &serialize_counterexamples_file(&bad_rows),
        COUNTEREXAMPLES_PATH,
    )
    .expect("parse serialized mutated cxs");
    let rep_bad = validate_cx(&bad_cxs, &CxValidationOptions::for_root(&root));
    assert!(
        rep_bad
            .errors
            .iter()
            .any(|e| e.entry == "CX-264" && e.reason == HarnessReason::RerunDisagreesWithPilot),
        "expected RerunDisagreesWithPilot for CX-264, got: {:?}",
        rep_bad.errors
    );

    // 2. `rerun = true` with empty receipt on reproduced PILOT-PT-16 must also be refused.
    let mut no_rcpt_rows = cxs.all().to_vec();
    let r263 = no_rcpt_rows
        .iter_mut()
        .find(|r| r.id == "CX-263")
        .expect("CX-263");
    r263.rerun_receipt.clear();
    let no_rcpt_cxs = Counterexamples::parse_str(
        &serialize_counterexamples_file(&no_rcpt_rows),
        COUNTEREXAMPLES_PATH,
    )
    .expect("parse serialized no-receipt cxs");
    let rep_no_rcpt = validate_cx(&no_rcpt_cxs, &CxValidationOptions::for_root(&root));
    assert!(
        rep_no_rcpt
            .errors
            .iter()
            .any(|e| e.entry == "CX-263" && e.reason == HarnessReason::RerunDisagreesWithPilot),
        "expected RerunDisagreesWithPilot for missing receipt on CX-263, got: {:?}",
        rep_no_rcpt.errors
    );
}

#[test]
fn cx268_same_as_cx179() {
    let root = workspace_root();
    let (cxs, _) = Counterexamples::load(&root).expect("load counterexamples.toml");
    let cx268 = cxs.get("CX-268").expect("CX-268 present");
    assert_eq!(cx268.same_as, "CX-179");
}

#[test]
fn case_numbers_match() {
    let root = workspace_root();
    let (cxs, _) = Counterexamples::load(&root).expect("load counterexamples.toml");

    assert!((0.95_f64 * 0.95_f64 - 0.9025_f64).abs() < 1e-12);
    assert!(cxs.get("CX-260").expect("CX-260").case.contains("0.9025"));

    assert!(((50.0_f64 * 0.25 + 50.0_f64 * 0.8) - 52.5).abs() < 1e-12);
    assert!((((40.0_f64 - 12.5) * 0.020) - 0.55).abs() < 1e-12);
    assert!(cxs.get("CX-522").expect("CX-522").case.contains("52.5"));
    assert!(cxs.get("CX-522").expect("CX-522").case.contains("0.55"));

    let w2 = (0.25_f64 + (0.25_f64 * 0.8_f64).sqrt()) / 2.0;
    assert_eq!(format!("{w2:.4}"), "0.3486");
    assert!(cxs.get("CX-523").expect("CX-523").case.contains("0.3486"));

    let p14 = 1.0_f64 - 0.95_f64.powi(14);
    assert_eq!(format!("{p14:.3}"), "0.512");
    assert!(cxs.get("CX-267").expect("CX-267").case.contains("51%"));

    let sign8 = 13.0_f64 / 256.0_f64;
    assert_eq!(format!("{sign8:.4}"), "0.0508");
    assert!(cxs.get("CX-266").expect("CX-266").case.contains("5.08%"));

    assert!((1500.0_f64 * 0.002 - 3.0).abs() < 1e-12);
    assert!((1500.0_f64 * 0.001 - 1.5).abs() < 1e-12);
    assert!(cxs.get("CX-528").expect("CX-528").case.contains("3.0 s"));
    assert!(cxs.get("CX-528").expect("CX-528").case.contains("1.5 s"));

    assert!((10.0_f64 * 0.5 - 5.0).abs() < 1e-12);
    assert!((10.0_f64 * 0.4 - 4.0).abs() < 1e-12);
    assert!(cxs.get("CX-529").expect("CX-529").case.contains("5.0 s"));
    assert!(cxs.get("CX-529").expect("CX-529").case.contains("4.0 s"));

    assert!((((0.0_f64 - 0.15) / 0.50) - (-0.3)).abs() < 1e-12);
    assert!(cxs.get("CX-525").expect("CX-525").case.contains("-0.3"));

    assert!(((0.1_f64 * 10.0 - 0.0025) - 0.9975).abs() < 1e-12);
    assert!(cxs.get("CX-526").expect("CX-526").case.contains("0.9975"));
}

#[test]
fn not_run_entries_have_milestones() {
    let root = workspace_root();
    let (cxs, _) = Counterexamples::load(&root).expect("load counterexamples.toml");
    for row in arena_rows(&cxs) {
        assert!(
            row.due
                .as_deref()
                .is_some_and(|m| m.starts_with('M') && m.len() == 2),
            "{}: missing valid due milestone (got {:?})",
            row.id,
            row.due
        );
    }
}

#[test]
fn late_entries_in_block() {
    let root = workspace_root();
    let ledger = AllocationLedger::load(&root).expect("load allocations.toml");
    let blk = ledger
        .blocks
        .iter()
        .find(|b| b.registry == RegistryKind::Cx && b.owner == "N24-CX")
        .expect("N24-CX CX block in allocations.toml");
    assert_eq!(blk.count, 8);
    let first = blk.first.expect("N24-CX block first issued");
    let last = blk.last.expect("N24-CX block last issued");
    assert_eq!(last - first + 1, 8);

    let (cxs, _) = Counterexamples::load(&root).expect("load counterexamples.toml");
    for (idx, &(exp_id, exp_slug)) in LATE_ARENA_SPECS.iter().enumerate() {
        let expected_num = first + idx as u64;
        assert_eq!(exp_id, format!("CX-{expected_num:03}"));
        let row = cxs.get(exp_id);
        assert!(row.is_some(), "missing {exp_id}");
        assert_eq!(row.expect("checked above").slug.as_deref(), Some(exp_slug));
    }

    let mut mutated = cxs.all().to_vec();
    let target = mutated
        .iter_mut()
        .find(|r| r.id == "CX-522")
        .expect("CX-522");
    target.id = "CX-9999".to_owned();
    let report = validate_cx(&cxs, &CxValidationOptions::for_root(&root));
    let pending: Vec<(u64, u64)> = report
        .pending_chapters
        .iter()
        .map(|p| (p.start, p.end))
        .collect();
    let err = validate_cx_rows(
        &ledger,
        &mutated,
        COUNTEREXAMPLES_PATH,
        true,
        Some(&pending),
    )
    .expect_err("out-of-block CX-9999 must be refused");
    assert_eq!(err.reason, HarnessReason::UnallocatedNumber);
}

#[test]
fn seed_idempotent_and_join_passes() {
    let root = workspace_root();
    let tmp = scratch_dir("seed-idempotent");
    copy_registry_tree(&root, &tmp);

    let first = seed_tree(&tmp, None).expect("first seed_tree pass");
    let controls_after_1 = fs::read(tmp.join(CONTROLS_PATH)).expect("read controls.toml after 1");
    let map_after_1 = fs::read(tmp.join(SEED_MAP_PATH)).expect("read seed_map.toml after 1");
    let findings_after_1 =
        fs::read(tmp.join(SEED_FINDINGS_PATH)).expect("read seed_findings.toml after 1");

    let second = seed_tree(&tmp, None).expect("second seed_tree pass");
    assert_eq!(
        controls_after_1,
        fs::read(tmp.join(CONTROLS_PATH)).expect("read controls.toml after 2"),
        "second seed_tree run must change zero bytes in controls.toml"
    );
    assert_eq!(
        map_after_1,
        fs::read(tmp.join(SEED_MAP_PATH)).expect("read seed_map.toml after 2"),
        "second seed_tree run must change zero bytes in seed_map.toml"
    );
    assert_eq!(
        findings_after_1,
        fs::read(tmp.join(SEED_FINDINGS_PATH)).expect("read seed_findings.toml after 2"),
        "second seed_tree run must change zero bytes in seed_findings.toml"
    );
    assert_eq!(first.controls.len(), second.controls.len());

    let gates = GateRegistry::load(&tmp).expect("load gates.toml");
    let controls_text =
        fs::read_to_string(tmp.join(CONTROLS_PATH)).expect("read seeded controls.toml");
    let controls = load_and_validate(&controls_text, CONTROLS_PATH, None, &gates, &tmp)
        .expect("seeded controls.toml must validate");
    let (loaded_controls, _) = Controls::load(&tmp).expect("Controls::load seeded controls.toml");
    assert_eq!(controls.all().len(), loaded_controls.all().len());
    for id in all_arena_ids() {
        let matched: Vec<_> = controls.all().iter().filter(|c| c.seed == id).collect();
        assert_eq!(matched.len(), 1, "expected 1 seeded control for {id}");
        if id == "CX-262" {
            assert_eq!(
                matched[0].id, "NC-0412",
                "CX-262 must receive reserved NC-0412"
            );
        }
        if id == "CX-264" || id == "CX-269" {
            assert_eq!(
                matched[0].state,
                ControlState::Obligation,
                "{id} must seed as Obligation"
            );
        }
    }

    let join = join_tree(&tmp, JoinOptions::default()).expect("join_tree must succeed");
    assert!(
        join.is_ok(),
        "join_tree reported findings: {:?}",
        join.findings
    );
}
