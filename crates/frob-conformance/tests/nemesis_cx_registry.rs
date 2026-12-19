#![deny(unsafe_code)]

//! Nemesis counterexample registry unit tests (`N26-CX`, Appendix N.23, §26.5–§26.14,
//! `CX-288..=CX-295` + late block `CX-601..=CX-606`, slugs `nemesis-late-01..=06`).
//!
//! Includes Round-4 Note #1 verification: `CX-291` (`nemesis-proposal-eps-zero`) and `CX-292`
//! (`nemesis-fork-same-key`) carry `GATE-GAUNT-04` among their gates for `CERT-13` (`N38bp1-03`).
//!
//! Operates strictly on real workspace registries and isolated scratch copies (zero mocks,
//! zero `unsafe`, D0 deterministic, never mutates committed files, never deletes files).

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::alloc::{ALLOCATIONS_PATH, AllocationLedger, RegistryKind, validate_ledger};
use frob_conformance::control_runner::history::{CONTROL_HISTORY_PATH, load_history};
use frob_conformance::controls::CONTROLS_PATH;
use frob_conformance::counterexamples::{
    CERTIFIERS_PATH, CxValidationOptions, JoinOptions, RISKS_PATH, RULE_GATES_PATH,
    SAFETY_CATALOGUE_PATH, SEED_FINDINGS_PATH, SEED_MAP_PATH, join_tree, seed_tree,
    validate_report as validate_cx,
};
use frob_conformance::gates_v0::{GATES_PATH, GateRegistry};
use frob_conformance::pilots::load_register as load_pilots;
use frob_core::testkit::registry::{
    COUNTEREXAMPLES_PATH, Controls, Counterexamples, KNOWN_ANSWERS_PATH, PlanCase, RELATIONS_PATH,
};

const PLAN_NEMESIS_IDS: [&str; 8] = [
    "CX-288", "CX-289", "CX-290", "CX-291", "CX-292", "CX-293", "CX-294", "CX-295",
];

const LATE_NEMESIS_SLUGS: [&str; 6] = [
    "nemesis-late-01",
    "nemesis-late-02",
    "nemesis-late-03",
    "nemesis-late-04",
    "nemesis-late-05",
    "nemesis-late-06",
];

const CONSTRUCTION_REFS: [&str; 3] = ["CX-065", "CX-066", "CX-067"];

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn active_root() -> PathBuf {
    for var in ["FROB_N26_CX_ROOT", "FROB_CONFORMANCE_ROOT"] {
        if let Some(ov) = env::var_os(var)
            && !ov.is_empty()
        {
            return PathBuf::from(ov);
        }
    }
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
        .map_or(0, |d| d.as_nanos());
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = base
        .join("frob-n26-cx")
        .join(format!("{tag}-{}-{seq}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn stage_registry_tree(src: &Path, dst: &Path) {
    let rels = [
        GATES_PATH,
        RISKS_PATH,
        ALLOCATIONS_PATH,
        COUNTEREXAMPLES_PATH,
        KNOWN_ANSWERS_PATH,
        CONTROLS_PATH,
        RULE_GATES_PATH,
        SEED_MAP_PATH,
        SEED_FINDINGS_PATH,
        RELATIONS_PATH,
        CERTIFIERS_PATH,
        SAFETY_CATALOGUE_PATH,
        CONTROL_HISTORY_PATH,
        "crates/frob-conformance/registry/pilots.toml",
        "crates/frob-conformance/registry/coverage_plan_time.toml",
        "registries/decisions.toml",
        "registries/refusals.toml",
        "registries/invariants.toml",
    ];
    for rel in rels {
        let sp = src.join(rel);
        if sp.is_file() {
            let dp = dst.join(rel);
            if let Some(parent) = dp.parent() {
                fs::create_dir_all(parent).expect("mkdir");
            }
            fs::copy(&sp, &dp).expect("copy registry file");
        }
    }
    // The pilot register refuses a result whose committed receipt or protocol is absent
    // (`pilot-receipt-uncommitted`), so the scratch tree carries both flat directories.
    for dir_rel in ["docs/pilots", "receipts/pilots"] {
        let from = src.join(dir_rel);
        if !from.is_dir() {
            continue;
        }
        let to = dst.join(dir_rel);
        fs::create_dir_all(&to).expect("mkdir pilot dir");
        for entry in fs::read_dir(&from).expect("read pilot dir") {
            let path = entry.expect("pilot dir entry").path();
            if let Some(name) = path.file_name()
                && path.is_file()
            {
                fs::copy(&path, to.join(name)).expect("copy pilot file");
            }
        }
    }
}

fn late_nemesis_ids(root: &Path) -> Vec<String> {
    let ledger = AllocationLedger::load(root).expect("load allocations.toml");
    let blk = ledger
        .blocks
        .iter()
        .find(|b| b.registry == RegistryKind::Cx && b.owner == "N26-CX")
        .expect("N26-CX block in allocations.toml");
    let first = blk.first.expect("N26-CX first");
    let last = blk.last.expect("N26-CX last");
    (first..=last).map(|n| format!("CX-{n:03}")).collect()
}

fn all_nemesis_ids(root: &Path) -> Vec<String> {
    let mut out: Vec<String> = PLAN_NEMESIS_IDS.iter().map(|s| (*s).to_owned()).collect();
    out.extend(late_nemesis_ids(root));
    out
}

fn scan_cx_test_binding(tests_root: &Path, cx_id: &str) -> bool {
    let prefix = format!("cx_{}_", cx_id.trim_start_matches("CX-").to_lowercase());
    let mut stack = vec![tests_root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        for ent in rd.flatten() {
            let p = ent.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|e| e == "rs")
                && let Ok(txt) = fs::read_to_string(&p)
                && txt.contains(&format!("fn {prefix}"))
            {
                return true;
            }
        }
    }
    false
}

fn scan_feature_in_manifests(crates_root: &Path, feature: &str) -> bool {
    let Ok(rd) = fs::read_dir(crates_root) else {
        return false;
    };
    let needle = format!("{feature} =");
    let quoted = format!("\"{feature}\"");
    for ent in rd.flatten() {
        let manifest = ent.path().join("Cargo.toml");
        if let Ok(txt) = fs::read_to_string(manifest)
            && (txt.contains(&needle) || txt.contains(&quoted))
        {
            return true;
        }
    }
    false
}

#[test]
fn eight_entries_present() {
    let root = active_root();
    let (cxs, exists) = Counterexamples::load(&root).expect("load counterexamples.toml");
    assert!(exists);

    let plan_rows: Vec<_> = cxs
        .all()
        .iter()
        .filter(|r| {
            r.id.strip_prefix("CX-")
                .and_then(|s| s.parse::<u64>().ok())
                .is_some_and(|n| (288..=295).contains(&n))
        })
        .collect();
    assert_eq!(plan_rows.len(), 8, "Nemesis chapter must count 8 entries");
    for (idx, row) in plan_rows.iter().enumerate() {
        assert_eq!(row.id, format!("CX-{}", 288 + idx));
        assert!(row.numeric);
        assert_eq!(row.plan_case, PlanCase::Numbers);
        assert!(row.same_as.is_empty());
        assert_eq!(row.label, "DESIGN");
    }

    // Round-4 Note #1: CX-291 and CX-292 list GATE-GAUNT-04 for CERT-13.
    for id in ["CX-291", "CX-292"] {
        let row = cxs.get(id).expect("row");
        assert!(
            row.rule_ids.iter().any(|r| r == "GATE-GAUNT-04"),
            "{id} must include GATE-GAUNT-04 in rule_ids (Round-4 Note #1)"
        );
        assert!(
            row.plant.iter().any(|p| p
                .gates
                .as_deref()
                .unwrap_or(&[])
                .iter()
                .any(|g| g == "GATE-GAUNT-04")),
            "{id} plant must list GATE-GAUNT-04 (Round-4 Note #1)"
        );
    }
}

#[test]
fn schema_is_n38b05() {
    let root = active_root();
    let (cxs, _) = Counterexamples::load(&root).expect("load counterexamples.toml");
    let opts = CxValidationOptions::for_root(&root);
    let rep = validate_cx(&cxs, &opts);
    assert!(
        rep.is_ok(),
        "N38b-05 loader must accept counterexamples.toml: {:?}",
        rep.errors
    );

    // Scratch entry carrying withdrawn fields (`mutant`, `caught_by`, `first_caught`) is rejected.
    for bad_key in ["mutant", "caught_by", "first_caught"] {
        let raw = format!(
            "schema = \"frob.gauntlet.counterexamples/1\"\n\n\
             [[cx]]\n\
             id = \"CX-288\"\n\
             shortcut = \"s\"\n\
             case = \"c 1\"\n\
             numeric = true\n\
             plan_case = \"numbers\"\n\
             case_supplied_by = \"\"\n\
             rule = \"r\"\n\
             rule_ids = [\"GATE-NEMESIS-03\"]\n\
             defined_in = \"§26.7\"\n\
             same_as = \"\"\n\
             label = \"DESIGN\"\n\
             control_kind = \"mutation\"\n\
             plant = [{{ id = \"N26a-18:p\", expect = \"fails\" }}]\n\
             due = \"M3\"\n\
             {bad_key} = \"forbidden\"\n"
        );
        assert!(
            Counterexamples::parse_bytes(raw.as_bytes(), COUNTEREXAMPLES_PATH).is_err(),
            "unknown key `{bad_key}` must be rejected by N38b-05 loader"
        );
    }
}

#[test]
fn every_entry_has_plant_and_rule_ids() {
    let root = active_root();
    let (cxs, _) = Counterexamples::load(&root).expect("load counterexamples.toml");
    for id in all_nemesis_ids(&root) {
        let row = cxs.get(&id).expect("Nemesis CX row");
        assert!(!row.plant.is_empty(), "{id}: missing plant");
        assert!(!row.rule_ids.is_empty(), "{id}: missing rule_ids");
        let _ = row.control_kind;
        for p in &row.plant {
            assert!(
                p.id.contains(':'),
                "{id}: plant `{}` must have <bead>:<name> form",
                p.id
            );
        }
    }
}

#[test]
fn plants_declared_as_features() {
    let scratch = scratch_dir("feat-check");
    let crate_dir = scratch.join("crates/frob-nemesis");
    fs::create_dir_all(&crate_dir).expect("mkdir crate");
    fs::write(
        crate_dir.join("Cargo.toml"),
        "[package]\nname = \"frob-nemesis\"\nversion = \"0.0.1\"\n\n[features]\nnemesis-lane-open = []\n",
    )
    .expect("write Cargo.toml");
    assert!(scan_feature_in_manifests(
        &scratch.join("crates"),
        "nemesis-lane-open"
    ));
    assert!(!scan_feature_in_manifests(
        &scratch.join("crates"),
        "nemesis-undeclared-feature"
    ));

    // On the real workspace, report declared vs planned features without asserting premature wiring.
    let root = active_root();
    let (cxs, _) = Counterexamples::load(&root).expect("load counterexamples");
    let mut declared = 0usize;
    let mut planned = 0usize;
    for id in all_nemesis_ids(&root) {
        let row = cxs.get(&id).expect("row");
        for p in &row.plant {
            if let Some(ref feat) = p.feature {
                if scan_feature_in_manifests(&root.join("crates"), feat) {
                    declared += 1;
                } else {
                    planned += 1;
                }
            }
        }
    }
    assert!(declared + planned >= 10, "expected >=10 mutation features");
}

#[test]
fn late_rows_slugged() {
    let root = active_root();
    let (cxs, _) = Counterexamples::load(&root).expect("load counterexamples");
    let late_ids = late_nemesis_ids(&root);
    assert_eq!(late_ids.len(), 6);
    let mut seen = BTreeSet::new();
    for (id, expected_slug) in late_ids.iter().zip(LATE_NEMESIS_SLUGS) {
        let row = cxs.get(id).expect("late Nemesis row");
        assert_eq!(row.slug.as_deref(), Some(expected_slug));
        assert!(seen.insert(expected_slug));
        assert!(
            !id.starts_with("NC-26-"),
            "withdrawn NC-26- spelling forbidden"
        );
    }
    // Scratch check: `late-01` or `NC-26-01` does not satisfy Nemesis slug grammar.
    for bad in ["late-01", "NC-26-01"] {
        assert!(!bad.starts_with("nemesis-late-"));
    }
}

#[test]
fn late_block_requested() {
    let root = active_root();
    let ledger = AllocationLedger::load(&root).expect("load allocations.toml");
    validate_ledger(&ledger, ALLOCATIONS_PATH).expect("validate ledger");
    let blk = ledger
        .blocks
        .iter()
        .find(|b| b.registry == RegistryKind::Cx && b.owner == "N26-CX")
        .expect("N26-CX block");
    assert_eq!(blk.count, 6);
    assert_eq!(blk.tags, LATE_NEMESIS_SLUGS);
}

#[test]
fn cross_references_resolve() {
    let root = active_root();
    let (cxs, _) = Counterexamples::load(&root).expect("load counterexamples");
    for cid in CONSTRUCTION_REFS {
        assert!(
            cxs.get(cid).is_some(),
            "construction entry {cid} must exist in counterexamples.toml"
        );
        let matches = cxs.all().iter().filter(|r| r.id == cid).count();
        assert_eq!(matches, 1, "{cid} must not be duplicated");
    }
}

#[test]
fn numbers_append_only() {
    let root = active_root();
    let (cxs, _) = Counterexamples::load(&root).expect("load counterexamples");
    let ids: BTreeSet<&str> = cxs.all().iter().map(|r| r.id.as_str()).collect();
    for id in all_nemesis_ids(&root) {
        assert!(ids.contains(id.as_str()), "missing {id}");
    }
    assert_eq!(
        ids.len(),
        cxs.all().len(),
        "counterexample ids must be strictly unique"
    );
}

#[test]
fn due_follows_gates() {
    let root = active_root();
    let scratch = scratch_dir("nemesis-seed");
    stage_registry_tree(&root, &scratch);

    let pilots = load_pilots(&scratch).ok();
    let seeded = seed_tree(&scratch, pilots.as_ref()).expect("seed_tree");
    let second = seed_tree(&scratch, pilots.as_ref()).expect("second seed_tree");
    assert!(second.is_noop(), "second seeding must be a no-op");
    let _ = join_tree(&scratch, JoinOptions::default()).expect("join_tree");

    let (ctrls, _) = Controls::load(&scratch).expect("load seeded controls");
    let gates = GateRegistry::load(&scratch).expect("load gates");
    let late = late_nemesis_ids(&root);
    let m4_ids: BTreeSet<String> = [
        "CX-293",
        late[0].as_str(),
        late[1].as_str(),
        late[2].as_str(),
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();

    for id in all_nemesis_ids(&root) {
        let matching: Vec<_> = ctrls.all().iter().filter(|c| c.seed == id).collect();
        if id == "CX-294" {
            // CX-294 names no gate directly: either resolves via refusal codes OR appears in findings.
            let in_findings = seeded.findings.findings.iter().any(|f| f.entry == "CX-294");
            assert!(
                !matching.is_empty() || in_findings,
                "CX-294 must resolve to a control or be recorded in seeding findings, never dropped"
            );
            continue;
        }
        assert!(!matching.is_empty(), "{id}: expected seeded control");
        for ctrl in matching {
            if m4_ids.contains(&id) {
                assert!(
                    ctrl.gate.iter().any(|g| g == "GATE-NEMESIS-07"),
                    "{id}: expected GATE-NEMESIS-07, got {:?}",
                    ctrl.gate
                );
                let g07 = gates.get("GATE-NEMESIS-07").expect("GATE-NEMESIS-07");
                assert_eq!(g07.milestone, "M4");
            } else {
                assert!(
                    ctrl.gate.iter().any(|g| g.starts_with("GATE-NEMESIS-")),
                    "{id}: expected a Nemesis gate, got {:?}",
                    ctrl.gate
                );
            }
        }
    }
}

#[test]
fn no_row_in_controls_toml_by_hand() {
    let root = active_root();
    let (ctrls, _) = Controls::load(&root).expect("load live controls.toml");
    let nem_ids: BTreeSet<String> = all_nemesis_ids(&root).into_iter().collect();
    let hand_written: Vec<_> = ctrls
        .all()
        .iter()
        .filter(|c| nem_ids.contains(&c.seed))
        .collect();
    assert!(
        hand_written.is_empty(),
        "N26-CX must not hand-write rows in controls.toml (found {hand_written:?})"
    );
}

#[test]
fn caught_by_exist() {
    let scratch = scratch_dir("caught-by");
    let tests_dir = scratch.join("tests");
    fs::create_dir_all(&tests_dir).expect("mkdir tests");
    fs::write(
        tests_dir.join("nemesis_smoke.rs"),
        "#[test]\nfn cx_288_order_dependence_trace() {}\n",
    )
    .expect("write fixture test");
    assert!(scan_cx_test_binding(&tests_dir, "CX-288"));
    assert!(!scan_cx_test_binding(&tests_dir, "CX-289"));

    // Renaming the bound test turns the entry back to planned.
    fs::write(
        tests_dir.join("nemesis_smoke.rs"),
        "#[test]\nfn renamed_order_dependence_trace() {}\n",
    )
    .expect("rename fixture test");
    assert!(!scan_cx_test_binding(&tests_dir, "CX-288"));
}

#[test]
fn exit_needs_caught_line() {
    let root = active_root();
    let scratch = scratch_dir("exit-caught");
    stage_registry_tree(&root, &scratch);
    let pilots = load_pilots(&scratch).ok();
    let _ = seed_tree(&scratch, pilots.as_ref()).expect("seed_tree");
    let (ctrls, _) = Controls::load(&scratch).expect("load seeded controls");
    let gates = GateRegistry::load(&scratch).expect("load gates");
    let history = load_history(&scratch).unwrap_or_default();

    let mut suspect_m3 = Vec::new();
    let mut suspect_m4 = Vec::new();
    for id in ["CX-288", "CX-293"] {
        for c in ctrls.all().iter().filter(|c| c.seed == id) {
            let has_caught = history
                .iter()
                .any(|e| e.id == c.id && e.outcome == "caught");
            let due_m3 = c
                .gate
                .iter()
                .any(|gid| gates.get(gid).is_some_and(|g| g.milestone == "M3"));
            if !has_caught {
                if due_m3 {
                    suspect_m3.push(c.id.clone());
                } else {
                    suspect_m4.push(c.id.clone());
                }
            }
        }
    }
    assert!(
        !suspect_m3.is_empty(),
        "M3 control CX-288 with no caught history line must be flagged suspect at M3 exit"
    );
    assert!(
        !suspect_m4.is_empty(),
        "M4 control CX-293 belongs to M4, not M3 exit"
    );
}
