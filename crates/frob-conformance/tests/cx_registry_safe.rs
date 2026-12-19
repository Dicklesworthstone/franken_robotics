#![deny(unsafe_code)]

//! Safety chapter counterexample & negative-control registry tests (`N37-CX`, Appendix N.34,
//! §37.3–§37.11, `CX-384`, `SAFE-X01..=SAFE-X10`, `GATE-SAFE-01..=GATE-SAFE-10`).
//!
//! Operates strictly on real workspace registries and isolated scratch copies (zero mocks,
//! zero `unsafe`, D0 deterministic, never mutates committed files, never deletes files).

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::alloc::ALLOCATIONS_PATH;
use frob_conformance::compendium::rat::{r, ri};
use frob_conformance::control_runner::history::CONTROL_HISTORY_PATH;
use frob_conformance::controls::{CONTROLS_PATH, check_registry, validate as validate_controls};
use frob_conformance::counterexamples::{
    CERTIFIERS_PATH, CxValidationOptions, JoinOptions, RISKS_PATH, RULE_GATES_PATH,
    SAFETY_CATALOGUE_PATH, SEED_FINDINGS_PATH, SEED_MAP_PATH, join_tree, seed_tree,
    validate_report as validate_cx,
};
use frob_conformance::gates_v0::{GATES_PATH, GateRegistry};
use frob_conformance::pilots::load_register as load_pilots;
use frob_core::registry::toml::{self, Value};
use frob_core::testkit::registry::{
    COUNTEREXAMPLES_PATH, Controls, Counterexamples, KNOWN_ANSWERS_PATH, RELATIONS_PATH,
};

const SAFE_LOCAL_IDS: [&str; 10] = [
    "SAFE-X01", "SAFE-X02", "SAFE-X03", "SAFE-X04", "SAFE-X05", "SAFE-X06", "SAFE-X07", "SAFE-X08",
    "SAFE-X09", "SAFE-X10",
];

const SAFE_GATES: [&str; 10] = [
    "GATE-SAFE-01",
    "GATE-SAFE-02",
    "GATE-SAFE-03",
    "GATE-SAFE-04",
    "GATE-SAFE-05",
    "GATE-SAFE-06",
    "GATE-SAFE-07",
    "GATE-SAFE-08",
    "GATE-SAFE-09",
    "GATE-SAFE-10",
];

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn active_root() -> PathBuf {
    for var in ["FROB_N37_CX_ROOT", "FROB_CONFORMANCE_ROOT"] {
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
        .join("frob-n37-cx")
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

#[test]
fn cx_384_registered_against_gate_safe_03() {
    let root = active_root();
    let (cxs, exists) = Counterexamples::load(&root).expect("load counterexamples.toml");
    assert!(exists, "counterexamples.toml must exist");
    let cx = cxs.get("CX-384").expect("CX-384 must be registered");
    assert!(cx.numeric, "CX-384 must be numeric");
    assert!(
        cx.rule_ids.iter().any(|g| g == "GATE-SAFE-03"),
        "CX-384 rule_ids must include GATE-SAFE-03"
    );
    assert!(
        cx.rule_ids.iter().any(|g| g == "FROB-REF-840"),
        "CX-384 rule_ids must include FROB-REF-840"
    );
    assert_eq!(cx.plant.len(), 1, "CX-384 must declare 1 plant");
    assert_eq!(cx.plant[0].id, "N24b-18:leak-per-world-outcomes");
    assert!(
        cx.plant[0]
            .gates
            .as_ref()
            .is_some_and(|gs| gs.iter().any(|g| g == "GATE-SAFE-03")),
        "CX-384 plant must name GATE-SAFE-03"
    );

    // Catalogue validation passes cleanly.
    let pilots = load_pilots(&root).ok();
    let opts = match pilots.as_ref() {
        Some(p) => CxValidationOptions::with_pilots(&root, p),
        None => CxValidationOptions::for_root(&root),
    };
    let report = validate_cx(&cxs, &opts);
    assert!(report.is_ok(), "CX validation errors: {:?}", report.errors);

    // Exact level-schedule identity behind CX-384: sum_{i=1..n} 1/[i*(i+1)] = n/(n+1) < 1.
    let mut partial = ri(0);
    for n in 1_i64..=20 {
        partial = partial + r(1, n * (n + 1));
        assert_eq!(partial, r(n, n + 1));
        assert!(partial < ri(1));
    }

    // Seeding on scratch derives a control for CX-384 attached to GATE-SAFE-03 (idempotent).
    let scratch = scratch_dir("cx384-seed");
    stage_registry_tree(&root, &scratch);
    let pilots_s = load_pilots(&scratch).ok();
    let first = seed_tree(&scratch, pilots_s.as_ref()).expect("first seed_tree");
    let second = seed_tree(&scratch, pilots_s.as_ref()).expect("second seed_tree");
    assert!(second.is_noop(), "second seeding must be a no-op");
    let cx384_ctrls: Vec<_> = first
        .controls
        .iter()
        .filter(|c| c.seed == "CX-384")
        .collect();
    assert_eq!(cx384_ctrls.len(), 1, "CX-384 must seed exactly 1 control");
    assert!(
        cx384_ctrls[0].gate.iter().any(|g| g == "GATE-SAFE-03"),
        "CX-384 seeded control must target GATE-SAFE-03"
    );
}

#[test]
fn local_entries_have_controls() {
    let root = active_root();
    let safety_bytes =
        fs::read(root.join(SAFETY_CATALOGUE_PATH)).expect("read registry/safety.toml");
    let tbl = toml::parse(&safety_bytes).expect("parse registry/safety.toml");
    assert_eq!(
        tbl.get("schema").and_then(Value::as_str),
        Some("frob.gauntlet.safety/1")
    );
    let arr = tbl
        .get("safety")
        .and_then(Value::as_array)
        .expect("[[safety]] array");
    let mut safety_ids = BTreeSet::new();
    for item in arr {
        let row = item.value.as_table().expect("safety row table");
        let id = row
            .get("id")
            .and_then(Value::as_str)
            .expect("safety row id");
        safety_ids.insert(id.to_owned());
    }
    for sid in SAFE_LOCAL_IDS {
        assert!(
            safety_ids.contains(sid),
            "safety.toml missing local entry {sid}"
        );
    }

    let (controls, exists) = Controls::load(&root).expect("load controls.toml");
    assert!(exists, "controls.toml must exist");
    let mut by_seed: BTreeMap<&str, Vec<_>> = BTreeMap::new();
    for c in controls.all() {
        if c.seed.starts_with("SAFE-X") {
            by_seed.entry(c.seed.as_str()).or_default().push(c);
        }
    }
    for sid in SAFE_LOCAL_IDS {
        let rows = by_seed.get(sid);
        assert!(
            rows.is_some_and(|v| !v.is_empty()),
            "local safety entry {sid} has no control in controls.toml"
        );
    }

    // Round-4 Review Note #1: SAFE-X02 names N37p4-01 at M1 and feature plant-label-in-warnings.
    let x02 = by_seed.get("SAFE-X02").expect("SAFE-X02 control");
    assert!(
        x02.iter().any(|c| {
            c.target.contains("N37p4-01")
                && c.feature.as_deref() == Some("plant-label-in-warnings")
                && c.gate.iter().any(|g| g == "GATE-SAFE-02")
        }),
        "SAFE-X02 control must name N37p4-01 and plant-label-in-warnings on GATE-SAFE-02"
    );
}

#[test]
fn every_safe_gate_has_control() {
    let root = active_root();
    let (controls, _) = Controls::load(&root).expect("load controls.toml");
    let gates = GateRegistry::load(&root).expect("load gates.toml");

    for gid in SAFE_GATES {
        let row = gates
            .get(gid)
            .unwrap_or_else(|| panic!("missing gate {gid}"));
        assert!(
            !row.controls.is_empty(),
            "{gid} in registries/gates.toml has empty controls list"
        );
        let matching = controls.for_gate(gid);
        assert!(
            !matching.is_empty(),
            "{gid} has no negative control in controls.toml"
        );
        for cid in &row.controls {
            let ctrl = controls
                .get(cid)
                .unwrap_or_else(|| panic!("{gid} references missing control {cid}"));
            assert!(
                ctrl.gate.iter().any(|g| g == gid),
                "two-way link broken: {gid} lists {cid}, but {cid}.gate = {:?}",
                ctrl.gate
            );
        }
    }

    // Registry check passes with zero findings on GATE-SAFE-01..=10.
    let check = check_registry(&gates, &controls);
    let safe_set: BTreeSet<&str> = SAFE_GATES.into_iter().collect();
    let safe_findings: Vec<_> = check
        .findings
        .iter()
        .filter(|f| safe_set.contains(f.record.as_str()) || f.detail.contains("GATE-SAFE-"))
        .collect();
    assert!(
        safe_findings.is_empty(),
        "GATE-SAFE registry-check findings: {safe_findings:?}"
    );
}

#[test]
fn control_names_existing_gate() {
    let root = active_root();
    let (controls, _) = Controls::load(&root).expect("load controls.toml");
    let gates = GateRegistry::load(&root).expect("load gates.toml");

    let safe_ctrls: Vec<_> = controls
        .all()
        .iter()
        .filter(|c| {
            c.seed.starts_with("SAFE-X")
                || c.seed == "CX-384"
                || c.gate.iter().any(|g| g.starts_with("GATE-SAFE-"))
        })
        .collect();
    assert!(safe_ctrls.len() >= 11, "expected >= 11 safety controls");

    for c in &safe_ctrls {
        assert!(!c.gate.is_empty(), "{} has empty gate list", c.id);
        for g in &c.gate {
            assert!(
                gates.is_control_target(g),
                "{} names unknown gate `{g}`",
                c.id
            );
        }
    }

    let val_findings = validate_controls(&controls, None, &gates, &root);
    let safe_ids: BTreeSet<&str> = safe_ctrls.iter().map(|c| c.id.as_str()).collect();
    let bad: Vec<_> = val_findings
        .iter()
        .filter(|f| safe_ids.contains(f.record.as_str()))
        .collect();
    assert!(
        bad.is_empty(),
        "safety control validation findings: {bad:?}"
    );
}

#[test]
fn removing_cx_384_control_fails() {
    let root = active_root();
    let scratch = scratch_dir("remove-cx384");
    stage_registry_tree(&root, &scratch);

    let pilots = load_pilots(&scratch).ok();
    seed_tree(&scratch, pilots.as_ref()).expect("seed scratch tree");

    // Verify clean seeded join passes for CX-384.
    let clean_join = join_tree(&scratch, JoinOptions::default()).expect("clean join_tree");
    assert!(
        !clean_join.findings.iter().any(|f| f.record == "CX-384"),
        "clean seeded CX-384 had join findings: {:?}",
        clean_join.findings
    );

    // Now strip the CX-384 [[control]] record from scratch controls.toml and assert join fails!
    let ctrl_path = scratch.join(CONTROLS_PATH);
    let raw = fs::read_to_string(&ctrl_path).expect("read scratch controls.toml");
    let seed_pos = raw
        .find("seed = \"CX-384\"")
        .expect("seeded CX-384 control must exist");
    let blk_start = raw[..seed_pos]
        .rfind("[[control]]")
        .expect("block header before CX-384");
    let blk_end = raw[seed_pos..]
        .find("\n[[control]]")
        .map_or(raw.len(), |off| seed_pos + off + 1);
    let stripped = format!("{}{}", &raw[..blk_start], &raw[blk_end..]);
    fs::write(&ctrl_path, stripped).expect("write stripped controls.toml");

    let broken_join = join_tree(&scratch, JoinOptions::default()).expect("broken join_tree");
    assert!(
        !broken_join.is_ok(),
        "removing CX-384 control must fail join_tree"
    );
    assert!(
        broken_join
            .findings
            .iter()
            .any(|f| f.record == "CX-384" || f.detail.contains("CX-384")),
        "expected CX-384 finding after removing its control, got {:?}",
        broken_join.findings
    );
}
