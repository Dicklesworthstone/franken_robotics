#![deny(unsafe_code)]

//! Foundry counterexample registry unit tests (`N31-CX`, Appendix N.28, §31.6–§31.23,
//! `CX-336..=CX-344` + late block `CX-609..=CX-614`).
//!
//! Recomputes every numeric case in exact rational/integer arithmetic and verifies the
//! 15 catalogue rows, 2 supplied word-only derivations (`cx337.md`, `cx339.md`), and
//! block allocation of 6.
//!
//! Operates strictly on real workspace registries and isolated scratch copies (zero mocks,
//! zero `unsafe`, D0 deterministic, never mutates committed files, never deletes files).

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::alloc::{
    ALLOCATIONS_PATH, AllocationLedger, RegistryKind, validate_ledger, validate_provisional_tags,
};
use frob_conformance::compendium::rat::{r, ri};
use frob_conformance::control_runner::history::CONTROL_HISTORY_PATH;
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

const PLAN_FOUNDRY_IDS: [&str; 9] = [
    "CX-336", "CX-337", "CX-338", "CX-339", "CX-340", "CX-341", "CX-342", "CX-343", "CX-344",
];

const LATE_FOUNDRY_SLUGS: [&str; 6] = ["L31-1", "L31-2", "L31-3", "L31-4", "L31-5", "L31-6"];

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn active_root() -> PathBuf {
    for var in ["FROB_N31_CX_ROOT", "FROB_CONFORMANCE_ROOT"] {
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
        .join("frob-n31-cx")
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

fn late_foundry_ids(root: &Path) -> Vec<String> {
    let ledger = AllocationLedger::load(root).expect("load allocations.toml");
    let blk = ledger
        .blocks
        .iter()
        .find(|b| b.registry == RegistryKind::Cx && b.owner == "N31-CX")
        .expect("N31-CX block in allocations.toml");
    let first = blk.first.expect("N31-CX first");
    let last = blk.last.expect("N31-CX last");
    (first..=last).map(|n| format!("CX-{n:03}")).collect()
}

fn all_foundry_ids(root: &Path) -> Vec<String> {
    let mut out: Vec<String> = PLAN_FOUNDRY_IDS.iter().map(|s| (*s).to_owned()).collect();
    out.extend(late_foundry_ids(root));
    out
}

#[test]
fn cx336_assembled_peaks() {
    let p = ri(90);
    let l = r(6, 10);
    let m_instant = &(&p * &l) / &ri(6);
    let m_assembled = &(&p * &l) / &ri(3);
    let m_opposite = &m_instant - &m_instant;
    assert_eq!(m_instant, ri(9));
    assert_eq!(m_assembled, ri(18));
    assert_eq!(m_opposite, ri(0));
}

#[test]
fn cx337_offset_payload() {
    let wb = ri(200);
    let wp = ri(50);
    let half = r(1, 2);
    let offset_ratio = r(5, 30); // 0.05 / 0.30 = 1/6
    let f_left = &(&wb * &half) + &(&wp * &(&half + &offset_ratio));
    let f_right = &(&wb + &wp) - &f_left;
    assert_eq!(f_left, r(400, 3));
    assert_eq!(f_right, r(350, 3));
    assert_eq!(&f_left / &ri(2), r(200, 3));
    assert_eq!(&f_right / &ri(2), r(175, 3));
    assert_eq!(&f_left / &f_right, r(8, 7)); // 1.142857... -> 1.143
}

#[test]
fn cx338_window_split() {
    // Whole history: (range, count) = (3,0.5), (4,1.5), (6,0.5), (8,1.0), (9,0.5)
    let whole_sum = r(1, 2) * ri(3_i64.pow(3))
        + r(3, 2) * ri(4_i64.pow(3))
        + r(1, 2) * ri(6_i64.pow(3))
        + ri(1) * ri(8_i64.pow(3))
        + r(1, 2) * ri(9_i64.pow(3));
    assert_eq!(whole_sum, ri(1094));

    // Split after 5th point: half cycles (3,4,8,6) + (4,7,8,6) -> counts 0.5 each
    let split_ranges = [3_i64, 4, 8, 6, 4, 7, 8, 6];
    let mut split_sum = ri(0);
    for rng in split_ranges {
        split_sum = &split_sum + &(r(1, 2) * ri(rng.pow(3)));
    }
    assert_eq!(split_sum, ri(977));

    // Amplitude = range * 20 MPa; N(S) = 10^6 * (100/S)^3 => 1/N(S) = (range/5)^3 * 1e-6 = range^3 / 125e6
    let d_whole = &whole_sum / &ri(125_000_000);
    let d_split = &split_sum / &ri(125_000_000);
    assert_eq!(d_whole, r(1094, 125_000_000)); // 8.752e-6
    assert_eq!(d_split, r(977, 125_000_000)); // 7.816e-6
    assert_eq!(&d_split / &d_whole, r(977, 1094)); // 0.893053... -> 0.8931
}

#[test]
fn cx339_unsigned_quarter_damage() {
    // Signed: n cycles at amplitude S -> D_s = n * S^3 / C.
    // Unsigned: 2n cycles at amplitude S/2 -> D_u = 2n * (S/2)^3 / C = (2/8) * D_s = 1/4 * D_s.
    let ratio = ri(2) * r(1, 2) * r(1, 2) * r(1, 2);
    assert_eq!(ratio, r(1, 4));
}

#[test]
fn cx340_quadratic_zero_sensitivity() {
    let q = |x: f64| x * x;
    let dq_dx_at_0 = 2.0 * 0.0;
    assert_eq!(dq_dx_at_0, 0.0);
    assert!((q(0.1) - 0.01).abs() < 1e-15);
}

#[test]
fn cx341_two_finger_bus() {
    // 2 fingers, each needs 1 tick, bus serves at most 1 finger/tick.
    let count_schedules = |deadline_ticks: usize| -> usize {
        let mut ok = 0;
        for t1 in 0..deadline_ticks {
            for t2 in 0..deadline_ticks {
                if t1 != t2 {
                    ok += 1;
                }
            }
        }
        ok
    };
    assert_eq!(count_schedules(1), 0);
    assert_eq!(count_schedules(2), 2);
}

#[test]
fn cx342_q15_products() {
    let min_q15: i32 = -32768; // 0x8000
    let prod: i64 = i64::from(min_q15) * i64::from(min_q15);
    assert_eq!(prod, 0x4000_0000);
    let shifted = (prod >> 15) as i16; // wraps to 0x8000 = -32768 = -1.0 in Q15
    assert_eq!(shifted, i16::MIN);
    assert!(i16::MIN.checked_neg().is_none());
}

#[test]
fn cx343_integrator_tick_82() {
    let step: i32 = 400;
    let at_81 = step * 81;
    let at_82 = step * 82;
    assert_eq!(at_81, 32_400);
    assert!(at_81 <= i32::from(i16::MAX));
    assert_eq!(at_82, 32_800);
    assert!(at_82 > i32::from(i16::MAX));
}

#[test]
fn cx344_rate_average() {
    // Half at T_ref (rate 1/tau_ref), half at T_ref + 20 K (rate 4/tau_ref) -> mean rate 2.5.
    // Mean temp T_ref + 10 K -> rate 2.0; ratio 2.5 / 2.0 = 5/4 = 1.25.
    let true_rate = &(ri(1) + ri(4)) / &ri(2);
    let wrong_rate = ri(2);
    assert_eq!(true_rate, r(5, 2));
    assert_eq!(&true_rate / &wrong_rate, r(5, 4));
}

#[test]
fn late_cases_numbers() {
    // 1.1^5 = 1.61051, 1.1^10 = 2.5937424601
    let mut p5 = ri(1);
    for _ in 0..5 {
        p5 = &p5 * &r(11, 10);
    }
    assert_eq!(p5, r(161_051, 100_000));
    let p10 = &p5 * &p5;
    assert_eq!(p10, r(25_937_424_601, 10_000_000_000));

    // Cantilevered tube: L=0.3 m, F=600 N => M=180 N*m; S_y/SF=138 MPa, r=0.015 m.
    let m_tip = 0.3_f64 * 600.0;
    let sigma_allow = 276e6_f64 / 2.0;
    let r_mean = 0.015_f64;
    let t_m = m_tip / (sigma_allow * std::f64::consts::PI * r_mean * r_mean);
    let t_mm = t_m * 1000.0;
    assert!((t_mm - 1.845).abs() < 0.002, "t_mm={t_mm}");
    let mass_kg = 2.0 * std::f64::consts::PI * r_mean * t_m * 0.3 * 2700.0;
    assert!((mass_kg - 0.1409).abs() < 0.001, "mass_kg={mass_kg}");
    assert!(((0.141_f64 / 0.05) - 2.82).abs() < 0.05);

    // 0.15 + 0.59 = 0.74, 0.74^4 = 0.29986576
    let g = r(15, 100) + r(59, 100);
    assert_eq!(g, r(74, 100));
    let g4 = &(&g * &g) * &(&g * &g);
    assert_eq!(g4, r(29_986_576, 100_000_000));

    // 1000^3 = 10^9
    assert_eq!(1000_u64.pow(3), 1_000_000_000_u64);
}

#[test]
fn registry_rows_complete() {
    let root = active_root();
    let (cxs, _) = Counterexamples::load(&root).expect("load counterexamples");
    let opts = CxValidationOptions::for_root(&root);
    let rep = validate_cx(&cxs, &opts);
    assert!(
        rep.is_ok(),
        "N38b-05 loader must accept counterexamples.toml: {:?}",
        rep.errors
    );
    let gates = GateRegistry::load(&root).expect("load gates.toml");

    let ids = all_foundry_ids(&root);
    assert_eq!(ids.len(), 15);
    for id in &ids {
        let row = cxs.get(id).expect("Foundry CX row");
        assert!(row.numeric, "{id}: must be numeric");
        assert!(row.same_as.is_empty(), "{id}: same_as must be empty");
        assert!(!row.plant.is_empty(), "{id}: missing plant");
        let has_gate = row
            .rule_ids
            .iter()
            .any(|r| r.starts_with("GATE-FOUNDRY-") && gates.is_control_target(r));
        assert!(has_gate, "{id}: missing valid GATE-FOUNDRY-* in rule_ids");
    }

    // Seeding on scratch creates 16 controls (CX-342 has 2 plants) and second run is a no-op.
    let scratch = scratch_dir("foundry-seed");
    stage_registry_tree(&root, &scratch);
    let pilots = load_pilots(&scratch).ok();
    let _first = seed_tree(&scratch, pilots.as_ref()).expect("seed_tree");
    let second = seed_tree(&scratch, pilots.as_ref()).expect("second seed_tree");
    assert!(second.is_noop(), "second seeding must be a no-op");
    let _ = join_tree(&scratch, JoinOptions::default()).expect("join_tree");

    let (ctrls, _) = Controls::load(&scratch).expect("load seeded controls");
    let cx342_ctrls = ctrls.all().iter().filter(|c| c.seed == "CX-342").count();
    assert_eq!(cx342_ctrls, 2, "CX-342 must seed 2 controls (mul + neg)");

    // Live controls.toml has no hand-written Foundry CX controls from this bead.
    let (live_ctrls, _) = Controls::load(&root).expect("load live controls");
    assert!(
        !live_ctrls.all().iter().any(|c| ids.contains(&c.seed)),
        "N31-CX must not hand-write rows in controls.toml"
    );
}

#[test]
fn block_request_of_six() {
    let root = active_root();
    let ledger = AllocationLedger::load(&root).expect("load allocations.toml");
    validate_ledger(&ledger, ALLOCATIONS_PATH).expect("validate ledger");
    let blk = ledger
        .blocks
        .iter()
        .find(|b| b.registry == RegistryKind::Cx && b.owner == "N31-CX")
        .expect("N31-CX block");
    assert_eq!(blk.count, 6);
    assert_eq!(blk.tags, LATE_FOUNDRY_SLUGS);

    let (cxs, _) = Counterexamples::load(&root).expect("load counterexamples");
    for (id, slug) in late_foundry_ids(&root).iter().zip(LATE_FOUNDRY_SLUGS) {
        let row = cxs.get(id).expect("late Foundry row");
        assert_eq!(row.slug.as_deref(), Some(slug));
    }

    if let Err(viols) = validate_provisional_tags(&root, &ledger, "M5", &[]) {
        let n31: Vec<_> = viols.iter().filter(|v| v.owner == "N31-CX").collect();
        assert!(n31.is_empty(), "N31-CX Rule-5 violations: {n31:?}");
    }
}

#[test]
fn word_only_supplied() {
    let root = active_root();
    let (cxs, _) = Counterexamples::load(&root).expect("load counterexamples");
    for (id, expected_path) in [
        ("CX-337", "docs/derivations/foundry/cx337.md"),
        ("CX-339", "docs/derivations/foundry/cx339.md"),
    ] {
        let row = cxs.get(id).expect("row");
        assert_eq!(row.plan_case, PlanCase::Words);
        assert!(row.numeric);
        assert!(
            row.case_supplied_by.contains(expected_path),
            "{id}: case_supplied_by `{}` missing `{expected_path}`",
            row.case_supplied_by
        );
        let p = root.join(expected_path);
        assert!(
            p.is_file(),
            "{id}: missing supplied derivation `{expected_path}`"
        );
        let txt = fs::read_to_string(&p).expect("read derivation");
        assert!(txt.contains(id) && txt.contains("DESIGN"));
    }
}
