#![deny(unsafe_code)]

//! Habitat counterexample registry unit tests (`N19-CX`, Appendix N.16, §19.21, §19.22;
//! `CX-184..=CX-199` + late block `CX-578..=CX-581`, slugs `CXH-A..=CXH-D`).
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
use frob_conformance::controls::CONTROLS_PATH;
use frob_conformance::counterexamples::{
    CERTIFIERS_PATH, CxValidationOptions, JoinOptions, RULE_GATES_PATH, SAFETY_CATALOGUE_PATH,
    SEED_FINDINGS_PATH, SEED_MAP_PATH, join_tree, seed_tree, serialize_counterexamples_file,
    validate_report as validate_cx,
};
use frob_conformance::gates_v0::GATES_PATH;
use frob_conformance::pilots::{
    PilotStatus, RerunStatus, load_register as load_pilots, rerun_status_in,
};
use frob_conformance::reasons::HarnessReason;
use frob_core::registry::toml::{self as frob_toml, Value as TomlValue};
use frob_core::testkit::registry::{
    COUNTEREXAMPLES_PATH, ControlKind, ControlState, Controls, Counterexamples, KNOWN_ANSWERS_PATH,
    PlanCase,
};

const PLAN_HABITAT_IDS: [&str; 16] = [
    "CX-184", "CX-185", "CX-186", "CX-187", "CX-188", "CX-189", "CX-190", "CX-191", "CX-192",
    "CX-193", "CX-194", "CX-195", "CX-196", "CX-197", "CX-198", "CX-199",
];

const LATE_HABITAT_SLUGS: [&str; 4] = ["CXH-A", "CXH-B", "CXH-C", "CXH-D"];

const EXPECTED_SPECS: [(&str, ControlKind, &str, bool); 20] = [
    ("CX-184", ControlKind::Mutation, "N19a-21:cx-184", false),
    ("CX-185", ControlKind::Mutation, "N19a-21:cx-185", false),
    ("CX-186", ControlKind::Mutation, "N19a-22:cx-186", false),
    ("CX-187", ControlKind::PlantedWorld, "N19a-22:cx-187", false),
    ("CX-188", ControlKind::Mutation, "N19b-01:cx-188", false),
    ("CX-189", ControlKind::Mutation, "N19b-05:cx-189", false),
    ("CX-190", ControlKind::Mutation, "N19b-03:cx-190", false),
    ("CX-191", ControlKind::Mutation, "N19b-09:cx-191", false),
    ("CX-192", ControlKind::PlantedInput, "N19b-04:cx-192", false),
    ("CX-193", ControlKind::Mutation, "N19b-26:cx-193", false),
    ("CX-194", ControlKind::Mutation, "N19b-29:cx-194", false),
    ("CX-195", ControlKind::Mutation, "N19b-40:cx-195", true),
    ("CX-196", ControlKind::Mutation, "N19c-11:cx-196", false),
    ("CX-197", ControlKind::PlantedInput, "N19c-16:cx-197", false),
    ("CX-198", ControlKind::PlantedInput, "N19c-16:cx-198", false),
    ("CX-199", ControlKind::Mutation, "BD-229:cx-199", false),
    ("CXH-A", ControlKind::Mutation, "N19c-38:cxh-a", false),
    ("CXH-B", ControlKind::Mutation, "N19c-39:cxh-b", false),
    ("CXH-C", ControlKind::PlantedInput, "N19c-33:cxh-c", false),
    ("CXH-D", ControlKind::Mutation, "N19c-34:cxh-d", false),
];

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn workspace_root() -> PathBuf {
    for var in ["FROB_N19_CX_ROOT", "FROB_CONFORMANCE_ROOT"] {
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
        .join("frob-n19-cx")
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

fn late_habitat_ids(root: &Path) -> Vec<String> {
    let ledger = AllocationLedger::load(root).expect("load allocations.toml");
    let blk = ledger
        .blocks
        .iter()
        .find(|b| b.registry == RegistryKind::Cx && b.owner == "N19-CX")
        .expect("N19-CX block in allocations.toml");
    let first = blk.first.expect("N19-CX first issued");
    let last = blk.last.expect("N19-CX last issued");
    assert_eq!(blk.count, 4);
    assert_eq!(last - first + 1, 4);
    (first..=last).map(|n| format!("CX-{n:03}")).collect()
}

fn all_habitat_ids(root: &Path) -> Vec<String> {
    let mut ids: Vec<String> = PLAN_HABITAT_IDS.iter().map(|s| (*s).to_owned()).collect();
    ids.extend(late_habitat_ids(root));
    ids
}

#[test]
fn cx_rows_complete() {
    let root = workspace_root();
    assert!(
        !root
            .join("crates/frob-conformance/registry/counterexamples")
            .exists(),
        "no private registry/counterexamples/ directory may exist"
    );

    let (cxs, found) = Counterexamples::load(&root).expect("load counterexamples.toml");
    assert!(found);

    for id in PLAN_HABITAT_IDS {
        assert!(cxs.get(id).is_some(), "missing Habitat row {id}");
    }

    // Verify key prose numbers and statements preserved verbatim from Appendix N.16.
    assert!(
        cxs.get("CX-189")
            .expect("CX-189")
            .case
            .contains("about 0.3 s"),
        "CX-189 must preserve dwell 'about 0.3 s'"
    );
    assert!(
        cxs.get("CX-194")
            .expect("CX-194")
            .rule
            .contains("after refinement"),
        "CX-194 must preserve 'after refinement'"
    );
    assert!(
        cxs.get("CX-199")
            .expect("CX-199")
            .case
            .contains("glossy tile"),
        "CX-199 must preserve the glossy-tile statement"
    );

    // Late block issued and tags present only in `slug`.
    let ledger = AllocationLedger::load(&root).expect("load allocations.toml");
    validate_ledger(&ledger, ALLOCATIONS_PATH).expect("allocations.toml valid");
    let late_ids = late_habitat_ids(&root);
    assert_eq!(late_ids.len(), 4);
    for (id, slug) in late_ids.iter().zip(LATE_HABITAT_SLUGS) {
        let row = cxs.get(id).unwrap_or_else(|| panic!("missing {id}"));
        assert_eq!(row.slug.as_deref(), Some(slug));
    }

    // Full catalogue + allocation + provisional-tag check.
    let rep = validate_cx(&cxs, &CxValidationOptions::for_root(&root));
    assert!(rep.is_ok(), "validation errors: {:?}", rep.errors);
    let ch = rep
        .chapters
        .iter()
        .find(|c| c.bead == "N19-CX")
        .expect("N19-CX chapter count");
    assert_eq!(ch.present, 16);
    assert_eq!(ch.expected, 16);
    validate_provisional_tags(&root, &ledger, "M2", &[])
        .unwrap_or_else(|e| panic!("provisional tags check failed: {e:?}"));

    // Negative control: numbering an extension entry outside N19-CX's block fails validation.
    let mut bad_rows = cxs.all().to_vec();
    let last_late = late_ids.last().expect("last late id");
    let target = bad_rows
        .iter_mut()
        .find(|r| r.id == *last_late)
        .expect("late row");
    target.id = "CX-999".to_owned();
    let bad_cxs = Counterexamples::parse_str(
        &serialize_counterexamples_file(&bad_rows),
        COUNTEREXAMPLES_PATH,
    )
    .expect("parse unallocated-number scratch cxs");
    let bad_rep = validate_cx(&bad_cxs, &CxValidationOptions::for_root(&root));
    assert!(
        bad_rep.has_reason(HarnessReason::UnallocatedNumber),
        "expected UnallocatedNumber for CX-999, got {:?}",
        bad_rep.errors
    );
}

#[test]
fn cx_entries_have_plants() {
    let root = workspace_root();
    let (cxs, _) = Counterexamples::load(&root).expect("load counterexamples.toml");

    for id in all_habitat_ids(&root) {
        let row = cxs.get(&id).expect("Habitat row");
        assert!(!row.plant.is_empty(), "{id}: missing plant");
        if matches!(id.as_str(), "CX-187" | "CX-199") {
            assert_eq!(
                row.plan_case,
                PlanCase::Words,
                "{id}: expected plan_case = words"
            );
            assert!(
                !row.numeric,
                "{id}: expected numeric = false until fixture supplied"
            );
        } else {
            assert_eq!(
                row.plan_case,
                PlanCase::Numbers,
                "{id}: expected plan_case = numbers"
            );
            assert!(row.numeric, "{id}: expected numeric = true");
        }
    }

    // Negative control: empty plant on a numeric Habitat entry fails validation.
    let mut bad = cxs.all().to_vec();
    let r184 = bad.iter_mut().find(|r| r.id == "CX-184").expect("CX-184");
    r184.plant.clear();
    let parsed =
        Counterexamples::parse_str(&serialize_counterexamples_file(&bad), COUNTEREXAMPLES_PATH)
            .expect("parse empty-plant cxs");
    let rep = validate_cx(&parsed, &CxValidationOptions::for_root(&root));
    assert!(
        rep.has_reason(HarnessReason::PlantMissing),
        "expected PlantMissing for empty plant on CX-184, got {:?}",
        rep.errors
    );
}

#[test]
fn cx_controls_seeded() {
    let root = workspace_root();
    let tmp = scratch_dir("seed-habitat");
    stage_registry_tree(&root, &tmp);

    let pass1 = seed_tree(&tmp, None).expect("seed_tree pass 1");
    let bytes1 = fs::read(tmp.join(CONTROLS_PATH)).expect("read controls.toml 1");
    let pass2 = seed_tree(&tmp, None).expect("seed_tree pass 2");
    let bytes2 = fs::read(tmp.join(CONTROLS_PATH)).expect("read controls.toml 2");
    assert_eq!(bytes1, bytes2, "second seed_tree pass must change no byte");
    assert!(pass2.is_noop());
    assert_eq!(pass1.controls.len(), pass2.controls.len());

    let (controls, _) = Controls::load(&tmp).expect("load seeded controls.toml");
    for id in all_habitat_ids(&tmp) {
        let matched: Vec<_> = controls.all().iter().filter(|c| c.seed == id).collect();
        assert_eq!(
            matched.len(),
            1,
            "expected exactly 1 seeded control for {id}"
        );
        if matches!(id.as_str(), "CX-187" | "CX-199") {
            assert_eq!(
                matched[0].state,
                ControlState::Obligation,
                "{id} must seed as Obligation until case_supplied_by records its fixture"
            );
        } else {
            assert_eq!(
                matched[0].state,
                ControlState::Runnable,
                "{id} must seed as Runnable"
            );
        }
    }

    let join = join_tree(&tmp, JoinOptions::default()).expect("join_tree");
    assert!(join.is_ok(), "join findings: {:?}", join.findings);
}

#[test]
fn cx197_arithmetic() {
    let worlds = 8_192.0_f64;
    let scene_mb = 75.0_f64;
    let total_gb = worlds * scene_mb / 1000.0; // 614.4 GB (decimal GB matching plan table)
    assert!((total_gb - 614.4).abs() < 1e-12);

    let cards_24gb = total_gb / 24.0;
    assert!((cards_24gb - 25.6).abs() < 1e-12);
    assert_eq!(cards_24gb.round() as u64, 26);

    let working_set_gib = 222.7_f64;
    let working_set_gb = working_set_gib * (1024.0_f64.powi(3)) / 1e9;
    assert!(((working_set_gb * 10.0).round() / 10.0 - 239.1).abs() < 1e-12);
    let ratio = total_gb / working_set_gb;
    assert!(((ratio * 100.0).round() / 100.0 - 2.57).abs() < 1e-12);
    assert!(ratio > 2.0);

    let per_world_max_gb = 53.0 * worlds / 1e6; // 0.434176 GB
    assert!(per_world_max_gb <= 0.435);
    assert!(((per_world_max_gb * 100.0).round() / 100.0 - 0.43).abs() < 1e-12);
}

#[test]
fn cx198_arithmetic() {
    let volume_m3 = 60.0_f64 * 40.0 * 8.0; // 19,200 m^3
    let bytes_per_voxel = 2.0_f64;
    let dense_2cm_gb = (volume_m3 / 0.02_f64.powi(3)) * bytes_per_voxel / 1e9;
    let dense_4cm_gb = (volume_m3 / 0.04_f64.powi(3)) * bytes_per_voxel / 1e9;
    assert!((dense_2cm_gb - 4.8).abs() < 1e-12);
    assert!((dense_4cm_gb - 0.6).abs() < 1e-12);
}

#[test]
fn cx578_late_sphere() {
    let sx = 2.0_f64;
    let sy = 0.5_f64;
    let sz = 1.0_f64;
    let sigma_min = sx.min(sy).min(sz);
    let sigma_max = sx.max(sy).max(sz);
    assert!((sigma_min - 0.5).abs() < 1e-12);
    assert!((sigma_max - 2.0).abs() < 1e-12);

    // World point (0, 0.6, 0): local (0, 1.2, 0), local distance 0.20, world clearance 0.10 m.
    let d_local_y = (0.6_f64 / sy) - 1.0;
    let clear_y = 0.6_f64 - sy;
    assert!((d_local_y - 0.20).abs() < 1e-12);
    assert!((clear_y - 0.10).abs() < 1e-12);
    assert!(clear_y >= sigma_min * d_local_y - 1e-12 && clear_y <= sigma_max * d_local_y + 1e-12);
    // 0.15 m probe admitted if local distance (0.20) is read as metres, yet intersects (0.15 > 0.10).
    assert!(0.15 < d_local_y && 0.15 > clear_y);

    // World point (2.2, 0, 0): local (1.1, 0, 0), local distance 0.10, world clearance 0.20 m.
    let d_local_x = (2.2_f64 / sx) - 1.0;
    let clear_x = 2.2_f64 - sx;
    assert!((d_local_x - 0.10).abs() < 1e-12);
    assert!((clear_x - 0.20).abs() < 1e-12);
    assert!(clear_x >= sigma_min * d_local_x - 1e-12 && clear_x <= sigma_max * d_local_x + 1e-12);
}

#[test]
fn cx579_late_planes() {
    // Foreground plane at 2 m in scale 1/2 -> ||A^-1 d|| = 2 -> s_L = 4.
    let s_w_fg = 2.0_f64;
    let inv_norm_fg = 2.0_f64;
    let s_l_fg = s_w_fg * inv_norm_fg;
    assert!((s_l_fg - 4.0).abs() < 1e-12);

    // Background plane at 3 m in scale 3 -> ||A^-1 d|| = 1/3 -> s_L = 1.
    let s_w_bg = 3.0_f64;
    let inv_norm_bg = 1.0_f64 / 3.0;
    let s_l_bg = s_w_bg * inv_norm_bg;
    assert!((s_l_bg - 1.0).abs() < 1e-12);

    // Local sort and 2.5 m range gate both fail.
    assert!(s_l_bg < s_l_fg);
    assert!(s_l_fg > 2.5 && s_l_bg <= 2.5);

    // World conversion s_W = s_L / ||A^-1 d|| restores exact ordering and gate.
    let rec_fg = s_l_fg / inv_norm_fg;
    let rec_bg = s_l_bg / inv_norm_bg;
    assert!((rec_fg - 2.0).abs() < 1e-12);
    assert!((rec_bg - 3.0).abs() < 1e-12);
    assert!(rec_fg < rec_bg);
    assert!(rec_fg <= 2.5 && rec_bg > 2.5);
}

#[test]
fn cx580_late_bound() {
    let a = 0.20_f64;
    let b = 0.01_f64;
    let cost = (1.0 - a) + b;
    let factor = 1.0 / cost;
    assert!((cost - 0.81).abs() < 1e-12);
    assert!(((factor * 100.0).round() / 100.0 - 1.23).abs() < 1e-12);
    assert!(a < 0.8);
}

#[test]
fn cx_kinds_plants_labels() {
    let root = workspace_root();
    let (cxs, _) = Counterexamples::load(&root).expect("load counterexamples.toml");
    let pilots = load_pilots(&root).expect("load pilots.toml");
    let late_ids = late_habitat_ids(&root);

    for (key, exp_kind, exp_plant, is_fact) in EXPECTED_SPECS {
        let row = cxs
            .get(key)
            .or_else(|| {
                late_ids
                    .iter()
                    .find_map(|id| cxs.get(id).filter(|r| r.slug.as_deref() == Some(key)))
            })
            .unwrap_or_else(|| panic!("missing Habitat entry `{key}`"));
        assert_eq!(row.control_kind, exp_kind, "{key}: control_kind mismatch");
        assert!(
            row.plant.iter().any(|p| p.id == exp_plant),
            "{key}: missing expected plant `{exp_plant}` in {:?}",
            row.plant
        );
        if is_fact {
            assert!(row.label.starts_with("FACT "), "{key}: expected FACT label");
            assert!(
                row.label.contains("PILOT-PT-16"),
                "{key}: label must name PILOT-PT-16"
            );
        } else {
            assert_eq!(row.label, "DESIGN", "{key}: expected DESIGN label");
        }
    }

    // Round-4 Note #1: CX-193 and CX-196 carry GATE-GAUNT-03 on their plants.
    for id in ["CX-193", "CX-196"] {
        let row = cxs.get(id).expect(id);
        let has_g03 = row
            .plant
            .iter()
            .any(|p| p.gates.iter().flatten().any(|g| g == "GATE-GAUNT-03"));
        assert!(
            has_g03,
            "{id}: Round-4 Note #1 requires GATE-GAUNT-03 on plant"
        );
    }

    // CX-195 agrees with PILOT-PT-16 (`reproduced`).
    let status = rerun_status_in(&pilots, "PILOT-PT-16", Some(&root), None).expect("PILOT-PT-16");
    assert_eq!(status, RerunStatus::Reproduced);
    let cx195 = cxs.get("CX-195").expect("CX-195");
    assert_eq!(cx195.rerun, Some(true));
    assert!(!cx195.rerun_receipt.trim().is_empty());

    // Negative control 1: relabelling CX-195 as DESIGN while keeping rerun=true fails either at
    // strict parse time (`rerun` permitted on FACT entries only) or at validation (`FactWithoutRerun`).
    let mut bad_design = cxs.all().to_vec();
    let r195 = bad_design
        .iter_mut()
        .find(|r| r.id == "CX-195")
        .expect("CX-195");
    r195.label = "DESIGN".to_owned();
    match Counterexamples::parse_str(
        &serialize_counterexamples_file(&bad_design),
        COUNTEREXAMPLES_PATH,
    ) {
        Err(err) => {
            assert_eq!(
                err.row.as_deref(),
                Some("CX-195"),
                "parse-time refusal for relabelled DESIGN CX-195 must name CX-195: {err}"
            );
            assert!(
                err.message.contains("FACT"),
                "parse-time refusal for relabelled DESIGN CX-195 must cite FACT-only rerun rule: {err}"
            );
        }
        Ok(parsed_design) => {
            let rep_design = validate_cx(&parsed_design, &CxValidationOptions::for_root(&root));
            assert!(
                rep_design.has_reason(HarnessReason::FactWithoutRerun),
                "relabelled DESIGN CX-195 with rerun=true must fail FactWithoutRerun, got {:?}",
                rep_design.errors
            );
        }
    }

    // Negative control 2: PILOT-PT-16 reading `differs` refuses CX-195 with `rerun = true`,
    // and accepts it only when `rerun = false` and `rerun_receipt` is empty.
    let mut differs_pilots = pilots.clone();
    let pt16 = differs_pilots
        .get_mut("PILOT-PT-16")
        .expect("PILOT-PT-16 mut");
    pt16.status = PilotStatus::Differs;
    for res in &mut pt16.results {
        res.verdict = PilotStatus::Differs;
        for val in &mut res.values {
            if val.name == "static_rejections_succeed_dynamically" {
                val.observed = "61".to_owned();
            }
        }
    }
    assert_eq!(
        rerun_status_in(&differs_pilots, "PILOT-PT-16", Some(&root), None),
        Some(RerunStatus::Differs)
    );
    let rep_differs = validate_cx(
        &cxs,
        &CxValidationOptions::with_pilots(&root, &differs_pilots),
    );
    assert!(
        rep_differs
            .errors
            .iter()
            .any(|e| e.entry == "CX-195" && e.reason == HarnessReason::RerunDisagreesWithPilot),
        "CX-195 with rerun=true against differs pilot must fail RerunDisagreesWithPilot, got {:?}",
        rep_differs.errors
    );

    let mut fixed_for_differs = cxs.all().to_vec();
    for r in &mut fixed_for_differs {
        if r.label.contains("PILOT-PT-16") {
            r.rerun = Some(false);
            r.rerun_receipt.clear();
        }
    }
    let parsed_fixed = Counterexamples::parse_str(
        &serialize_counterexamples_file(&fixed_for_differs),
        COUNTEREXAMPLES_PATH,
    )
    .expect("parse fixed cxs");
    let rep_ok = validate_cx(
        &parsed_fixed,
        &CxValidationOptions::with_pilots(&root, &differs_pilots),
    );
    assert!(
        !rep_ok.errors.iter().any(|e| e.entry == "CX-195"),
        "CX-195 with rerun=false against differs pilot must load cleanly, got {:?}",
        rep_ok.errors
    );
}

#[test]
fn cx188_189_190_arithmetic() {
    // CX-188: 16-bit quantization over +-10 m vs +-8 cm.
    let step_20m_mm = (20.0_f64 / 65_536.0) * 1000.0;
    let force_step_n = (20.0_f64 / 65_536.0) * 1.0e5;
    let step_16cm_um = (0.16_f64 / 65_536.0) * 1.0e6;
    assert!(((step_20m_mm * 1000.0).round() / 1000.0 - 0.305).abs() < 1e-12);
    assert!(((force_step_n * 10.0).round() / 10.0 - 30.5).abs() < 1e-12);
    assert!(
        (force_step_n - 3.0).abs() > 25.0,
        "3 N planted defect must disagree with 30.5 N"
    );
    assert!(((step_16cm_um * 100.0).round() / 100.0 - 2.44).abs() < 1e-12);

    // CX-189: Stefan squeeze t = 3 * pi * eta * R^4 / (4 * F * h1^2), h1 = 10 um.
    let squeeze = |eta: f64, radius: f64, load: f64| -> f64 {
        let h1 = 10.0e-6_f64;
        3.0 * std::f64::consts::PI * eta * radius.powi(4) / (4.0 * load * h1 * h1)
    };
    let t_water_20 = squeeze(1.0e-3, 20.0e-3, 100.0);
    let t_oil_20 = squeeze(60.0e-3, 20.0e-3, 100.0);
    let t_water_60 = squeeze(1.0e-3, 60.0e-3, 400.0);
    assert!(((t_water_20 * 10_000.0).round() / 10_000.0 - 0.0377).abs() < 1e-12);
    assert!(((t_oil_20 * 100.0).round() / 100.0 - 2.26).abs() < 1e-12);
    assert!(((t_water_60 * 1000.0).round() / 1000.0 - 0.763).abs() < 1e-12);
    assert!(t_water_20 < 0.3 && t_oil_20 > 0.3 && t_water_60 > 0.3);

    // CX-190: castor step climb vs rug slip.
    let r = 25.0_f64;
    let h = 10.0_f64;
    let tan_alpha = (h * (2.0 * r - h)).sqrt() / (r - h);
    assert!((tan_alpha - 4.0 / 3.0).abs() < 1e-12);
    let climb_force_n = 50.0_f64 * tan_alpha;
    let rug_slip_n = 0.5_f64 * (2.0 * 9.81);
    assert!(((climb_force_n * 10.0).round() / 10.0 - 66.7).abs() < 1e-12);
    assert!(((rug_slip_n * 10.0).round() / 10.0 - 9.8).abs() < 1e-12);
    assert!(climb_force_n > rug_slip_n);
}

#[test]
fn cx193_194_arithmetic() {
    // CX-193: right-angle corridor closed form L <= 2*sqrt(2)*a - 2*b.
    let a = 0.90_f64;
    let b = 0.60_f64;
    let max_len = 2.0 * std::f64::consts::SQRT_2 * a - 2.0 * b;
    let diag_130 = (1.30_f64.powi(2) + 0.60_f64.powi(2)).sqrt();
    assert!(((max_len * 1000.0).round() / 1000.0 - 1.346).abs() < 1e-12);
    assert!(((diag_130 * 1000.0).round() / 1000.0 - 1.432).abs() < 1e-12);
    assert!(1.30 < max_len && 1.40 > max_len && diag_130 > max_len);

    // CX-194: clearance lattice cell error e = Delta/sqrt(2) + rho*pi/n, rho = 0.40 m.
    let cell_err_mm = |delta_mm: f64, headings: f64| -> f64 {
        delta_mm / std::f64::consts::SQRT_2 + (400.0 * std::f64::consts::PI) / headings
    };
    let e_coarse = cell_err_mm(50.0, 32.0);
    let e_mid = cell_err_mm(12.5, 128.0);
    let e_fine = cell_err_mm(5.0, 512.0);
    assert!(((e_coarse * 10.0).round() / 10.0 - 74.6).abs() < 1e-12);
    assert!(((e_mid * 10.0).round() / 10.0 - 18.7).abs() < 1e-12);
    assert!(((e_fine * 10.0).round() / 10.0 - 6.0).abs() < 1e-12);
}

#[test]
fn no_plant_in_release() {
    let root = workspace_root();
    let forbidden: BTreeSet<&str> = EXPECTED_SPECS
        .iter()
        .map(|(_, _, plant, _)| plant.split_once(':').expect("plant colon").1)
        .chain(["gauntlet-mutations", "conformance"])
        .collect();

    let crates_dir = root.join("crates");
    let entries = fs::read_dir(&crates_dir).expect("read crates/");
    let mut checked = 0usize;
    for entry in entries {
        let manifest = entry.expect("dir entry").path().join("Cargo.toml");
        if !manifest.is_file() {
            continue;
        }
        let raw = fs::read_to_string(&manifest).expect("read Cargo.toml");
        checked += 1;
        // Extract only the `[features]` table so dotted keys under `[package]`/`[dependencies]`
        // (e.g., `version.workspace = true`) stay outside frob_core's strict registry TOML subset.
        let mut features_section = String::new();
        let mut in_features = false;
        for line in raw.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with('[') && !trimmed.starts_with("[[") {
                if trimmed == "[features]" {
                    in_features = true;
                    features_section.push_str(line);
                    features_section.push('\n');
                    continue;
                }
                if in_features {
                    break;
                }
            }
            if in_features {
                features_section.push_str(line);
                features_section.push('\n');
            }
        }
        if features_section.is_empty() {
            continue;
        }
        let parsed = frob_toml::parse(features_section.as_bytes())
            .unwrap_or_else(|e| panic!("parse [features] of {}: {e}", manifest.display()));
        if let Some(TomlValue::Table(features)) = parsed.get("features")
            && let Some(TomlValue::Array(defaults)) = features.get("default")
        {
            for item in defaults {
                if let Some(feat) = item.value.as_str() {
                    assert!(
                        !forbidden.contains(feat),
                        "{}: default feature `{feat}` exposes a test-only plant in release builds",
                        manifest.display()
                    );
                }
            }
        }
    }
    assert!(
        checked > 0,
        "expected at least one crate manifest under crates/"
    );
}
