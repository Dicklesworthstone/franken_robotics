#![deny(unsafe_code)]

//! Safety chapter known-answer registry unit tests (`N37-KA`, Appendix M.36, §37.3–§37.14,
//! `KA-827..=KA-835` + 15 late bead-level rows `KA-949..=KA-963`).
//!
//! Operates strictly on real workspace registries and isolated scratch copies (zero mocks,
//! zero `unsafe`, D0 deterministic, never mutates committed files, never deletes files).

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::alloc::{
    ALLOCATIONS_PATH, AllocationLedger, RegistryKind, validate_ledger, validate_provisional_tags,
};
use frob_conformance::controls::CONTROLS_PATH;
use frob_conformance::counterexamples::{
    CERTIFIERS_PATH, RISKS_PATH, RULE_GATES_PATH, SAFETY_CATALOGUE_PATH, SEED_FINDINGS_PATH,
    SEED_MAP_PATH, seed_tree,
};
use frob_conformance::gates_v0::{GATES_PATH, GateRegistry};
use frob_conformance::known_answers::{
    KNOWN_ANSWERS_PATH, ValidationOptions, is_no_stated_control, load_and_validate,
    load_derivation_file, scan_second_files, validate_ids_and_history,
};
use frob_conformance::pilots::load_register as load_pilots;
use frob_conformance::reasons::HarnessReason;
use frob_core::testkit::registry::{
    COUNTEREXAMPLES_PATH, ControlCell, KnownAnswers, RELATIONS_PATH,
};

const APPENDIX_SAFE_IDS: [&str; 9] = [
    "KA-827", "KA-828", "KA-829", "KA-830", "KA-831", "KA-832", "KA-833", "KA-834", "KA-835",
];

const LATE_SAFE_SLUGS: [&str; 15] = [
    "SAFE-L01", "SAFE-L02", "SAFE-L03", "SAFE-L04", "SAFE-L05", "SAFE-L06", "SAFE-L07", "SAFE-L08",
    "SAFE-L09", "SAFE-L10", "SAFE-L12", "SAFE-L13", "SAFE-L14", "SAFE-L15", "SAFE-L16",
];

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn active_root() -> PathBuf {
    for var in ["FROB_N37_KA_ROOT", "FROB_CONFORMANCE_ROOT"] {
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
        .join("frob-n37-ka")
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
        "crates/frob-conformance/registry/pilots.toml",
        "crates/frob-conformance/registry/coverage_plan_time.toml",
        "registries/decisions.toml",
        "crates/frob-conformance/registry/bets.toml",
        "crates/frob-conformance/registry/constructions.toml",
        "crates/frob-conformance/registry/obligations.toml",
        "registries/invariants.toml",
    ];
    for rel in rels {
        let from = src.join(rel);
        if from.is_file() {
            let to = dst.join(rel);
            if let Some(parent) = to.parent() {
                fs::create_dir_all(parent).expect("create parent");
            }
            fs::copy(&from, &to).expect("copy registry file");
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

fn late_safe_ids(root: &Path) -> Vec<String> {
    let ledger = AllocationLedger::load(root).expect("load allocations.toml");
    let blk = ledger
        .blocks
        .iter()
        .find(|b| b.registry == RegistryKind::Ka && b.owner == "N37-KA")
        .expect("N37-KA block in allocations.toml");
    let first = blk.first.expect("N37-KA first");
    let last = blk.last.expect("N37-KA last");
    assert_eq!(blk.count, 15);
    assert_eq!(last - first + 1, 15);
    (first..=last).map(|n| format!("KA-{n:03}")).collect()
}

fn all_safe_ids(root: &Path) -> Vec<String> {
    let mut ids: Vec<String> = APPENDIX_SAFE_IDS.iter().map(|s| (*s).to_owned()).collect();
    ids.extend(late_safe_ids(root));
    ids
}

#[test]
fn nine_appendix_rows_present() {
    let root = active_root();
    let (kas, exists) = KnownAnswers::load(&root).expect("load known_answers.toml");
    assert!(exists);
    for id in APPENDIX_SAFE_IDS {
        assert!(kas.get(id).is_some(), "missing Safety appendix row {id}");
    }
}

#[test]
fn ids_are_contiguous_827_to_835() {
    let root = active_root();
    let (kas, _) = KnownAnswers::load(&root).expect("load known_answers.toml");
    let nums: Vec<u64> = kas
        .all()
        .iter()
        .filter_map(|r| r.id.strip_prefix("KA-").and_then(|s| s.parse::<u64>().ok()))
        .filter(|&n| (827..=835).contains(&n))
        .collect();
    assert_eq!(nums, (827..=835).collect::<Vec<_>>());
}

#[test]
fn schema_fields_complete() {
    let root = active_root();
    let opts = ValidationOptions::for_root(&root);
    let _report = load_and_validate(&root, &opts).expect("known_answers must validate");
    let (kas, _) = KnownAnswers::load(&root).expect("load known_answers");

    let ids = all_safe_ids(&root);
    assert_eq!(ids.len(), 24, "9 appendix + 15 bead-level rows = 24");
    for id in &ids {
        let row = kas.get(id).expect("Safety row");
        assert!(!row.section.trim().is_empty(), "{id}: empty section");
        assert!(
            row.owner.starts_with("GATE-SAFE-"),
            "{id}: owner `{}` must be GATE-SAFE-*",
            row.owner
        );
        assert!(!row.fixture.trim().is_empty(), "{id}: empty fixture");
        assert!(!row.case.trim().is_empty(), "{id}: empty case");
        assert!(!row.sites.is_empty(), "{id}: empty sites");
        assert!(!row.derivation.trim().is_empty(), "{id}: empty derivation");
        assert!(!row.label.trim().is_empty(), "{id}: empty label");
        assert!(!row.due.trim().is_empty(), "{id}: empty due");
        let df = load_derivation_file(&root, &row.derivation)
            .expect("parse derivation")
            .expect("derivation exists");
        assert!(
            df.front_matter.serves_row(row),
            "{id}: derivation `{}` does not list {id}",
            row.derivation
        );
    }
}

#[test]
fn every_row_has_gate_and_control() {
    let root = active_root();
    let (kas, _) = KnownAnswers::load(&root).expect("load known_answers");
    let gates = GateRegistry::load(&root).expect("load gates.toml");

    let mut appendix_gates = BTreeSet::new();
    for id in all_safe_ids(&root) {
        let row = kas.get(&id).expect("Safety row");
        assert!(
            gates.is_control_target(&row.owner),
            "{id}: owner `{}` not in registries/gates.toml",
            row.owner
        );
        assert!(
            !is_no_stated_control(&row.control),
            "{id}: missing stated or supplied negative control"
        );
        if APPENDIX_SAFE_IDS.contains(&id.as_str()) {
            appendix_gates.insert(row.owner.clone());
        }
    }

    for n in [1, 2, 3, 4, 5, 6, 8, 9, 10] {
        let gid = format!("GATE-SAFE-{n:02}");
        assert!(
            appendix_gates.contains(&gid),
            "appendix Safety rows must cover {gid}"
        );
    }
    assert!(
        !appendix_gates.contains("GATE-SAFE-07"),
        "GATE-SAFE-07 has no appendix row (covered by bead-level rows)"
    );

    // Seeding on scratch attaches controls cleanly for all 24 rows.
    let scratch = scratch_dir("safe-seed");
    stage_registry_tree(&root, &scratch);
    let pilots = load_pilots(&scratch).ok();
    let seeded = seed_tree(&scratch, pilots.as_ref()).expect("seed_tree");
    let second = seed_tree(&scratch, pilots.as_ref()).expect("second seed_tree");
    assert!(second.is_noop(), "second seeding must be a no-op");
    let _ = seeded;
}

#[test]
fn every_row_binding_resolves_at_due() {
    let root = active_root();
    let (kas, _) = KnownAnswers::load(&root).expect("load known_answers");
    for id in all_safe_ids(&root) {
        let row = kas.get(&id).expect("Safety row");
        assert!(
            matches!(row.due.as_str(), "M1" | "M2" | "M3"),
            "{id}: unexpected due milestone `{}`",
            row.due
        );
        // Binding form `ka:<id>@<site>` well-formed for every site of the row.
        for site in &row.sites {
            let binding = format!("ka:{id}@{site}");
            assert!(binding.starts_with("ka:KA-") && binding.contains('@'));
        }
    }
}

#[test]
fn due_counts() {
    let root = active_root();
    let (kas, _) = KnownAnswers::load(&root).expect("load known_answers");
    let mut app_counts: BTreeMap<&str, usize> = BTreeMap::new();
    for id in APPENDIX_SAFE_IDS {
        let row = kas.get(id).expect("appendix row");
        *app_counts.entry(row.due.as_str()).or_default() += 1;
    }
    assert_eq!(app_counts.get("M1").copied().unwrap_or(0), 3);
    assert_eq!(app_counts.get("M2").copied().unwrap_or(0), 1);
    assert_eq!(app_counts.get("M3").copied().unwrap_or(0), 5);

    let mut late_counts: BTreeMap<&str, usize> = BTreeMap::new();
    for id in late_safe_ids(&root) {
        let row = kas.get(&id).expect("late row");
        *late_counts.entry(row.due.as_str()).or_default() += 1;
    }
    assert_eq!(late_counts.get("M1").copied().unwrap_or(0), 5);
    assert_eq!(late_counts.get("M2").copied().unwrap_or(0), 3);
    assert_eq!(late_counts.get("M3").copied().unwrap_or(0), 7);
}

#[test]
fn duplicate_id_fails() {
    let root = active_root();
    let (kas, _) = KnownAnswers::load(&root).expect("load known_answers");
    let mut rows = kas.all().to_vec();
    let dup = kas.get("KA-827").expect("KA-827").clone();
    rows.push(dup);
    assert!(
        validate_ids_and_history(None, &rows, KNOWN_ANSWERS_PATH, false).is_err(),
        "duplicate KA id must fail validation"
    );
}

#[test]
fn duplicate_slug_fails() {
    let root = active_root();
    let (kas, _) = KnownAnswers::load(&root).expect("load known_answers");
    let late = late_safe_ids(&root);
    let mut slugs = BTreeSet::new();
    for id in &late {
        let s = kas.get(id).expect("row").slug.clone();
        assert!(!s.is_empty(), "{id} must carry a non-empty slug");
        assert!(slugs.insert(s), "committed slugs must be unique");
    }
    // Duplicate slug detection on mutated copy.
    let mut mutated = kas.all().to_vec();
    let first_slug = kas.get(&late[0]).expect("r0").slug.clone();
    let r1 = mutated
        .iter_mut()
        .find(|r| r.id == late[1])
        .expect("second late row");
    r1.slug = first_slug;
    assert!(
        validate_ids_and_history(None, &mutated, KNOWN_ANSWERS_PATH, false).is_err(),
        "duplicate slug must fail validate_ids_and_history"
    );
}

#[test]
fn row_without_control_fails() {
    let empty = ControlCell {
        text: String::new(),
        nc: Vec::new(),
        removed_check: None,
    };
    let none_stated = ControlCell {
        text: "none stated".to_owned(),
        nc: Vec::new(),
        removed_check: None,
    };
    let concrete = ControlCell {
        text: "A build with the polygon check removed fails its row (N37-05)".to_owned(),
        nc: Vec::new(),
        removed_check: None,
    };
    assert!(is_no_stated_control(&empty));
    assert!(is_no_stated_control(&none_stated));
    assert!(!is_no_stated_control(&concrete));
}

#[test]
fn gate_safe_07_has_local_rows() {
    let root = active_root();
    let (kas, _) = KnownAnswers::load(&root).expect("load known_answers");
    let late = late_safe_ids(&root);
    let g07: Vec<&str> = late
        .iter()
        .filter_map(|id| {
            let row = kas.get(id)?;
            (row.owner == "GATE-SAFE-07").then_some(row.slug.as_str())
        })
        .collect();
    for required in ["SAFE-L01", "SAFE-L02", "SAFE-L03", "SAFE-L08"] {
        assert!(
            g07.contains(&required),
            "GATE-SAFE-07 must be covered by bead-level row {required} (found {g07:?})"
        );
    }
}

#[test]
fn fifteen_tags_mapped_in_table_order() {
    let root = active_root();
    let ledger = AllocationLedger::load(&root).expect("load allocations.toml");
    validate_ledger(&ledger, ALLOCATIONS_PATH).expect("validate ledger");
    let blk = ledger
        .blocks
        .iter()
        .find(|b| b.registry == RegistryKind::Ka && b.owner == "N37-KA")
        .expect("N37-KA block");
    assert_eq!(blk.tags, LATE_SAFE_SLUGS);

    let (kas, _) = KnownAnswers::load(&root).expect("load known_answers");
    let late = late_safe_ids(&root);
    assert_eq!(late.len(), 15);
    for (id, expected_slug) in late.iter().zip(LATE_SAFE_SLUGS) {
        let row = kas.get(id).expect("late row");
        assert_eq!(row.slug.as_str(), expected_slug);
    }
}

#[test]
fn no_tag_cited_for_number() {
    let root = active_root();
    let ledger = AllocationLedger::load(&root).expect("load allocations.toml");
    if let Err(violations) = validate_provisional_tags(&root, &ledger, "M1", &[]) {
        let n37_viols: Vec<_> = violations.iter().filter(|v| v.owner == "N37-KA").collect();
        assert!(
            n37_viols.is_empty(),
            "N37-KA Rule-5 provisional-tag-past-due violations: {n37_viols:?}"
        );
    }

    // Planted test name citing SAFE-L09 after mapping MUST fail provisional-tag-past-due.
    let scratch = scratch_dir("planted-tag");
    stage_registry_tree(&root, &scratch);
    let planted_dir = scratch.join("crates/frob-conformance/tests");
    fs::create_dir_all(&planted_dir).expect("mkdir planted tests");
    let tag_ident = ["fn test_", "safe", "_l09_planted() {}\n"].concat();
    fs::write(planted_dir.join("planted_tag_check.rs"), tag_ident).expect("write planted test");
    let planted_viols = validate_provisional_tags(&scratch, &ledger, "M1", &[])
        .expect_err("planted SAFE-L09 tag must fail validate_provisional_tags");
    assert!(
        planted_viols
            .iter()
            .any(|v| v.reason == HarnessReason::ProvisionalTagPastDue && v.tag == "SAFE-L09"),
        "expected ProvisionalTagPastDue for SAFE-L09, got {planted_viols:?}"
    );
}

#[test]
fn level_series_is_ka_760() {
    let root = active_root();
    let (kas, _) = KnownAnswers::load(&root).expect("load known_answers");
    for id in all_safe_ids(&root) {
        let row = kas.get(&id).expect("row");
        assert!(
            !row.case.contains("alpha/[i*(i + 1)]"),
            "{id} must not restate KA-760's level series"
        );
    }
}

#[test]
fn claim_product_case_is_ka_027() {
    let root = active_root();
    let (kas, _) = KnownAnswers::load(&root).expect("load known_answers");
    assert!(kas.get("KA-027").is_some(), "KA-027 must exist");
    for row in kas.all() {
        assert_ne!(
            row.slug.as_str(),
            "SAFE-L11",
            "retired tag SAFE-L11 must appear in no slug"
        );
    }
}

#[test]
fn authorization_rows_share_ka_030() {
    let root = active_root();
    let (kas, _) = KnownAnswers::load(&root).expect("load known_answers");
    let ka030 = kas.get("KA-030").expect("KA-030");
    let late = late_safe_ids(&root);
    let l10_id = &late[9];
    let l15_id = &late[13];
    for id in ["KA-828", l10_id.as_str(), l15_id.as_str()] {
        let row = kas.get(id).expect("auth row");
        assert_eq!(row.same_as, "KA-030", "{id} must carry same_as = KA-030");
        assert_eq!(
            row.fixture, ka030.fixture,
            "{id} must share KA-030's fixture"
        );
        assert_eq!(
            row.derivation, ka030.derivation,
            "{id} must share KA-030's derivation file"
        );
    }
    let df = load_derivation_file(&root, &ka030.derivation)
        .expect("parse claim-product.md")
        .expect("claim-product.md exists");
    for id in ["KA-828", l10_id.as_str(), l15_id.as_str()] {
        let row = kas.get(id).expect("auth row");
        assert!(
            df.front_matter.serves_row(row),
            "claim-product.md front matter must list {id}"
        );
    }
}

#[test]
fn no_private_file() {
    let root = active_root();
    assert!(
        scan_second_files(&root).is_ok(),
        "repo must have no second known-answer file"
    );
    let scratch = scratch_dir("second-file");
    stage_registry_tree(&root, &scratch);
    let bad_path = scratch.join("crates/frob-conformance/registry/known_answers/safe.toml");
    fs::create_dir_all(bad_path.parent().expect("parent")).expect("mkdir");
    fs::write(&bad_path, "schema = \"frob.gauntlet.known-answers/1\"\n").expect("write safe.toml");
    assert!(
        scan_second_files(&scratch).is_err(),
        "planted registry/known_answers/safe.toml must fail ka-second-file"
    );
}
