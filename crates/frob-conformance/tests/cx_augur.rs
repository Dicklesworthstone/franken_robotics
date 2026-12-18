#![deny(unsafe_code)]

//! Augur counterexample registry unit tests (`N25-CX`, Appendix N.22, §25.4.7, §25.22,
//! §25.29–§25.39; `CX-270..=CX-287` + late block `CX-545..=CX-555`, slugs `augur-cx-late-01..=11`).
//!
//! Operates strictly on real workspace registries and isolated scratch copies (zero mocks,
//! zero `unsafe`, D0 deterministic, never mutates tracked files, never deletes files).

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::alloc::{
    ALLOCATIONS_PATH, AllocationLedger, RegistryKind, validate_ledger, validate_provisional_tags,
};
use frob_conformance::compendium::rat::{r, ri};
use frob_conformance::controls::CONTROLS_PATH;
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
    KNOWN_ANSWERS_PATH,
};

const PLAN_AUGUR_IDS: [&str; 18] = [
    "CX-270", "CX-271", "CX-272", "CX-273", "CX-274", "CX-275", "CX-276", "CX-277", "CX-278",
    "CX-279", "CX-280", "CX-281", "CX-282", "CX-283", "CX-284", "CX-285", "CX-286", "CX-287",
];

const LATE_AUGUR_SLUGS: [&str; 11] = [
    "augur-cx-late-01",
    "augur-cx-late-02",
    "augur-cx-late-03",
    "augur-cx-late-04",
    "augur-cx-late-05",
    "augur-cx-late-06",
    "augur-cx-late-07",
    "augur-cx-late-08",
    "augur-cx-late-09",
    "augur-cx-late-10",
    "augur-cx-late-11",
];

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn workspace_root() -> PathBuf {
    for var in ["FROB_N25_CX_ROOT", "FROB_CONFORMANCE_ROOT"] {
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
        .join("frob-n25-cx")
        .join(format!("{tag}-{}-{seq}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn stage_registry_tree(src: &Path, dst: &Path) {
    for rel in [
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
        "crates/frob-conformance/registry/constructions.toml",
        "crates/frob-conformance/registry/bets.toml",
        "crates/frob-conformance/registry/obligations.toml",
        "crates/frob-conformance/registry/carried_v02.toml",
        "crates/frob-conformance/registry/control_history.ndjson",
        "crates/frob-conformance/registry/control_reviews.toml",
    ] {
        let s = src.join(rel);
        if s.is_file() {
            let d = dst.join(rel);
            if let Some(p) = d.parent() {
                fs::create_dir_all(p).expect("mkdir parent");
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

fn late_augur_ids(root: &Path) -> Vec<String> {
    let ledger = AllocationLedger::load(root).expect("load allocations.toml");
    let blk = ledger
        .blocks
        .iter()
        .find(|b| b.registry == RegistryKind::Cx && b.owner == "N25-CX")
        .expect("N25-CX block in allocations.toml");
    let first = blk.first.expect("N25-CX first issued");
    let last = blk.last.expect("N25-CX last issued");
    assert_eq!(blk.count, 11);
    assert_eq!(last - first + 1, 11);
    (first..=last).map(|n| format!("CX-{n:03}")).collect()
}

fn all_augur_ids(root: &Path) -> Vec<String> {
    let mut ids: Vec<String> = PLAN_AUGUR_IDS.iter().map(|s| (*s).to_owned()).collect();
    ids.extend(late_augur_ids(root));
    ids
}

fn augur_rows(root: &Path, cxs: &Counterexamples) -> Vec<Counterexample> {
    all_augur_ids(root)
        .into_iter()
        .map(|id| {
            let row = cxs.get(&id);
            assert!(row.is_some(), "missing Augur entry `{id}`");
            row.expect("checked Some above").clone()
        })
        .collect()
}

#[test]
fn registry_has_18_numbered_rows() {
    let root = workspace_root();
    let (cxs, found) = Counterexamples::load(&root).expect("load counterexamples.toml");
    assert!(found);
    for id in PLAN_AUGUR_IDS {
        assert!(cxs.get(id).is_some(), "missing {id}");
    }
    let rep = validate_cx(&cxs, &CxValidationOptions::for_root(&root));
    assert!(rep.is_ok(), "validation errors: {:?}", rep.errors);
    let ch = rep
        .chapters
        .iter()
        .find(|c| c.bead == "N25-CX")
        .expect("N25-CX chapter");
    assert_eq!(ch.present, 18);
    assert_eq!(ch.expected, 18);
    assert_eq!(cxs.get("CX-270").expect("CX-270").same_as, "CX-010");
    assert_eq!(cxs.get("CX-286").expect("CX-286").same_as, "CX-052");
    assert!(
        cxs.get("CX-285").expect("CX-285").case.contains("575.7"),
        "CX-285 must state untimed residual in full"
    );
}

#[test]
fn registry_has_11_late_rows() {
    let root = workspace_root();
    let (cxs, _) = Counterexamples::load(&root).expect("load counterexamples.toml");
    let late = late_augur_ids(&root);
    assert_eq!(late.len(), 11);
    for (id, slug) in late.iter().zip(LATE_AUGUR_SLUGS) {
        let row = cxs.get(id).unwrap_or_else(|| panic!("missing {id}"));
        assert_eq!(row.slug.as_deref(), Some(slug));
    }
}

#[test]
fn ids_unique() {
    let root = workspace_root();
    let (cxs, _) = Counterexamples::load(&root).expect("load counterexamples.toml");
    let mut seen = BTreeSet::new();
    for row in cxs.all() {
        assert!(seen.insert(row.id.as_str()), "duplicate id {}", row.id);
    }
}

#[test]
fn every_row_has_control() {
    let root = workspace_root();
    let (cxs, _) = Counterexamples::load(&root).expect("load counterexamples.toml");
    for row in augur_rows(&root, &cxs) {
        assert!(!row.plant.is_empty(), "{}: missing plant", row.id);
        for p in &row.plant {
            assert!(p.id.contains(':'), "{}: invalid plant `{}`", row.id, p.id);
        }
    }
    // Negative control: empty plant fails validation.
    let mut bad = cxs.all().to_vec();
    let r270 = bad.iter_mut().find(|r| r.id == "CX-270").expect("CX-270");
    r270.plant.clear();
    let bad_cxs =
        Counterexamples::parse_str(&serialize_counterexamples_file(&bad), COUNTEREXAMPLES_PATH)
            .expect("parse serialized empty-plant cxs");
    let rep = validate_cx(&bad_cxs, &CxValidationOptions::for_root(&root));
    assert!(!rep.is_ok(), "empty plant on CX-270 must fail validation");
}

#[test]
fn controls_exist_and_are_tagged() {
    let root = workspace_root();
    let tmp = scratch_dir("seed-augur");
    stage_registry_tree(&root, &tmp);
    let pass1 = seed_tree(&tmp, None).expect("seed_tree pass 1");
    let bytes1 = fs::read(tmp.join(CONTROLS_PATH)).expect("read controls.toml 1");
    let pass2 = seed_tree(&tmp, None).expect("seed_tree pass 2");
    let bytes2 = fs::read(tmp.join(CONTROLS_PATH)).expect("read controls.toml 2");
    assert_eq!(
        bytes1, bytes2,
        "second seed_tree pass must be byte-idempotent"
    );
    assert_eq!(pass1.controls.len(), pass2.controls.len());

    let (controls, _) = Controls::load(&tmp).expect("load seeded controls.toml");
    for id in all_augur_ids(&tmp) {
        let matched: Vec<_> = controls.all().iter().filter(|c| c.seed == id).collect();
        assert_eq!(matched.len(), 1, "expected 1 seeded control for {id}");
        if matches!(
            id.as_str(),
            "CX-274" | "CX-284" | "CX-285" | "CX-287" | "CX-546"
        ) {
            assert_eq!(
                matched[0].state,
                ControlState::Obligation,
                "{id} FACT with rerun=false must seed as Obligation"
            );
        }
    }
    let join = join_tree(&tmp, JoinOptions::default()).expect("join_tree");
    assert!(join.is_ok(), "join findings: {:?}", join.findings);
}

#[test]
fn schema_is_n38b05() {
    let bad_toml = "schema = \"frob.gauntlet.counterexamples/1\"\n\n\
        [[cx]]\n\
        id = \"CX-270\"\n\
        shortcut = \"bad\"\n\
        case = \"1\"\n\
        numeric = true\n\
        plan_case = \"numbers\"\n\
        rule = \"r\"\n\
        rule_ids = [\"GATE-AUGUR-01\"]\n\
        defined_in = \"§25.4.7\"\n\
        equivalent_to = \"CX-010\"\n\
        label = \"DESIGN\"\n\
        control_kind = \"planted-design\"\n\
        plant = \"N25a-08:shortcut_01\"\n";
    let err = Counterexamples::parse_str(bad_toml, COUNTEREXAMPLES_PATH)
        .expect_err("equivalent_to must be rejected as unknown field");
    assert!(
        err.to_string().contains("equivalent_to") || err.to_string().contains("unknown"),
        "unexpected error: {err}"
    );
}

#[test]
fn pending_until_plant_built() {
    let root = workspace_root();
    let (cxs, _) = Counterexamples::load(&root).expect("load counterexamples.toml");
    // FACT entry with rerun=true and empty receipt must fail validation.
    let mut bad = cxs.all().to_vec();
    let r283 = bad.iter_mut().find(|r| r.id == "CX-283").expect("CX-283");
    r283.rerun = Some(true);
    r283.rerun_receipt.clear();
    let parsed =
        Counterexamples::parse_str(&serialize_counterexamples_file(&bad), COUNTEREXAMPLES_PATH)
            .expect("parse serialized cxs");
    let rep = validate_cx(&parsed, &CxValidationOptions::for_root(&root));
    assert!(
        rep.errors
            .iter()
            .any(|e| e.entry == "CX-283" && e.reason == HarnessReason::RerunDisagreesWithPilot),
        "expected RerunDisagreesWithPilot for empty receipt on CX-283, got: {:?}",
        rep.errors
    );
}

#[test]
fn kinds_plants_labels() {
    let root = workspace_root();
    let (cxs, _) = Counterexamples::load(&root).expect("load counterexamples.toml");
    let pilots = load_pilots(&root).expect("load pilots.toml");
    let _gates = GateRegistry::load(&root).expect("load gates.toml");

    // CX-270..CX-281 name GATE-AUGUR-01
    for id in &PLAN_AUGUR_IDS[0..12] {
        let row = cxs.get(id).expect("Augur shortcut row");
        assert!(
            row.rule_ids.iter().any(|g| g == "GATE-AUGUR-01"),
            "{id} missing GATE-AUGUR-01"
        );
    }

    // CX-283 agrees with PILOT-PT-16
    let st16 = rerun_status_in(&pilots, "PILOT-PT-16", Some(&root), None).expect("PILOT-PT-16");
    assert_eq!(st16, RerunStatus::Reproduced);
    let cx283 = cxs.get("CX-283").expect("CX-283");
    assert_eq!(cx283.control_kind, ControlKind::Mutation);
    assert!(cx283.label.starts_with("FACT "));
    assert_eq!(cx283.rerun, Some(true));
    assert!(!cx283.rerun_receipt.is_empty());

    // Late entries use `<planting bead>:cx-<nnn>` with their own issued number
    for id in late_augur_ids(&root) {
        let row = cxs.get(&id).expect("late Augur row");
        let suffix = id.to_ascii_lowercase();
        assert!(
            row.plant
                .iter()
                .any(|p| p.id.ends_with(&format!(":{suffix}"))),
            "{id}: plant {:?} must end with `:{suffix}`",
            row.plant
        );
    }
}

#[test]
fn no_state_field() {
    let bad_toml = "schema = \"frob.gauntlet.counterexamples/1\"\n\n\
        [[cx]]\n\
        id = \"CX-270\"\n\
        shortcut = \"bad\"\n\
        case = \"1\"\n\
        numeric = true\n\
        plan_case = \"numbers\"\n\
        rule = \"r\"\n\
        rule_ids = [\"GATE-AUGUR-01\"]\n\
        defined_in = \"§25.4.7\"\n\
        label = \"DESIGN\"\n\
        control_kind = \"planted-design\"\n\
        plant = \"N25a-08:shortcut_01\"\n\
        state = \"pending\"\n";
    let err = Counterexamples::parse_str(bad_toml, COUNTEREXAMPLES_PATH)
        .expect_err("`state` field must be rejected as unknown");
    assert!(
        err.to_string().contains("state") || err.to_string().contains("unknown"),
        "unexpected error: {err}"
    );
}

#[test]
fn late_block_requested() {
    let root = workspace_root();
    let ledger = AllocationLedger::load(&root).expect("load allocations.toml");
    validate_ledger(&ledger, ALLOCATIONS_PATH).expect("allocations.toml valid");
    let blk = ledger
        .blocks
        .iter()
        .find(|b| b.registry == RegistryKind::Cx && b.owner == "N25-CX")
        .expect("N25-CX block");
    assert_eq!(blk.count, 11);
    validate_provisional_tags(&root, &ledger, "M1", &[])
        .unwrap_or_else(|e| panic!("provisional tags failed: {e:?}"));
}

#[test]
fn late_slugs_prefixed_unique() {
    let root = workspace_root();
    let (cxs, _) = Counterexamples::load(&root).expect("load counterexamples.toml");
    let mut slugs = BTreeSet::new();
    for row in cxs.all() {
        if let Some(s) = row.slug.as_deref().filter(|s| !s.is_empty()) {
            assert!(
                slugs.insert(s),
                "duplicate slug `{s}` in counterexamples.toml"
            );
            assert!(
                !s.starts_with("augur-late-"),
                "CX slug `{s}` collides with N25-KA `augur-late-nn` namespace"
            );
        }
    }
    for id in late_augur_ids(&root) {
        let s = cxs.get(&id).expect("late").slug.as_deref().expect("slug");
        assert!(
            s.starts_with("augur-cx-late-"),
            "{id}: slug `{s}` missing prefix"
        );
    }
}

#[test]
fn cx270_midpoint_841_800() {
    let load = r(145, 100) * r(145, 100) / ri(2);
    assert_eq!(load, r(841, 800));
    assert!(load > ri(1));
    assert_ne!(load, r(841, 900));
}

#[test]
fn cx271_triple_infeasible() {
    assert_eq!(r(2, 3) + r(2, 3), r(4, 3));
    assert!(r(4, 3) > ri(1));
}

#[test]
fn cx276_18_19_of_20() {
    let prod = r(19, 20) * r(19, 20);
    assert_eq!(prod, r(361, 400));
    assert_ne!(prod, r(18, 20));
    assert_ne!(prod, r(19, 20));
}

#[test]
fn late01_tv_49_50() {
    assert_eq!(r(99, 100) - r(1, 100), r(49, 50));
}

#[test]
fn late03_two_terms() {
    assert_eq!(r(6, 10) + r(6, 10), r(6, 5));
    assert_eq!(r(9, 10) * r(6, 10), r(27, 50));
    let mut pow7 = ri(1);
    for _ in 0..7 {
        pow7 = pow7 * r(21, 20);
    }
    assert!(pow7 > ri(1));
}

#[test]
fn late04_8829_8000() {
    let prod = r(11772, 200) * r(15, 800);
    assert_eq!(prod, r(8829, 8000));
    assert!(prod > ri(1));
}

#[test]
fn late06_quarter_above_two_ninths() {
    assert!(r(1, 4) > r(2, 9));
}

#[test]
fn late09_55_64() {
    assert_eq!(43 + 3 + 9 + 9, 64);
    assert!(r(55, 64) < r(3807, 4096));
}

#[test]
fn late11_fixed_point_100() {
    let f_99_5 = ri(1) + r(99, 100) * r(199, 2);
    assert!(f_99_5 > r(199, 2));
    assert_eq!(ri(1) + r(99, 100) * ri(100), ri(100));
}
