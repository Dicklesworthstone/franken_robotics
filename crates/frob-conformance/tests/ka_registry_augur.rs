#![deny(unsafe_code)]

//! Augur known-answer registry unit tests (`N25-KA`, Appendix M.24, §25.3–§25.39,
//! `KA-624..=KA-658` + 18 late rows `KA-964..=KA-981`).
//!
//! Operates strictly on real workspace registries, derivation files, and isolated scratch copies
//! (zero mocks, zero `unsafe`, D0 deterministic, never mutates committed files, never deletes files).

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::alloc::{
    ALLOCATIONS_PATH, AllocationLedger, RegistryKind, validate_ka_rows, validate_ledger,
};
use frob_conformance::compendium::rat::{Rat, r, ri};
use frob_conformance::controls::CONTROLS_PATH;
use frob_conformance::counterexamples::{
    CERTIFIERS_PATH, RISKS_PATH, RULE_GATES_PATH, SAFETY_CATALOGUE_PATH, SEED_FINDINGS_PATH,
    SEED_MAP_PATH, seed_tree,
};
use frob_conformance::gates_v0::GATES_PATH;
use frob_conformance::known_answers::{
    Eligibility, KNOWN_ANSWERS_PATH, ValidationOptions, is_no_stated_control, load_and_validate,
    load_derivation_file, scan_second_files,
};
use frob_conformance::pilots::load_register as load_pilots;
use frob_conformance::reasons::HarnessReason;
use frob_core::testkit::registry::{COUNTEREXAMPLES_PATH, KnownAnswers, RELATIONS_PATH, Tolerance};

const NONE_STATED_AUGUR_IDS: [&str; 8] = [
    "KA-636", "KA-645", "KA-649", "KA-652", "KA-653", "KA-655", "KA-657", "KA-658",
];

const SHARED_AUGUR_PAIRS: [(&str, &str); 4] = [
    ("KA-627", "KA-101"),
    ("KA-632", "KA-154"),
    ("KA-633", "KA-113"),
    ("KA-648", "KA-127"),
];

const LATE_AUGUR_SLUGS: [&str; 18] = [
    "augur-late-01",
    "augur-late-02",
    "augur-late-03",
    "augur-late-04",
    "augur-late-05",
    "augur-late-06",
    "augur-late-07",
    "augur-late-08",
    "augur-late-09",
    "augur-late-10",
    "augur-late-11",
    "augur-late-12",
    "augur-late-13",
    "augur-late-14",
    "augur-late-15",
    "augur-late-16",
    "augur-late-17",
    "augur-late-18",
];

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn active_root() -> PathBuf {
    for var in ["FROB_N25_KA_ROOT", "FROB_CONFORMANCE_ROOT"] {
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
        .join("frob-n25-ka")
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

fn late_augur_ids(root: &Path) -> Vec<String> {
    let ledger = AllocationLedger::load(root).expect("load allocations.toml");
    let blk = ledger
        .blocks
        .iter()
        .find(|b| b.registry == RegistryKind::Ka && b.owner == "N25-KA")
        .expect("N25-KA block in allocations.toml");
    let first = blk.first.expect("N25-KA first");
    let last = blk.last.expect("N25-KA last");
    assert_eq!(blk.count, 18);
    assert_eq!(last - first + 1, 18);
    (first..=last).map(|n| format!("KA-{n:03}")).collect()
}

fn all_augur_ids(root: &Path) -> Vec<String> {
    let mut ids: Vec<String> = (624..=658).map(|n| format!("KA-{n}")).collect();
    ids.extend(late_augur_ids(root));
    ids
}

fn check_row_derivation_binding(root: &Path, id: &str, deriv_path: &str) -> Result<(), String> {
    let df = load_derivation_file(root, deriv_path)
        .map_err(|e| format!("{id}: parse derivation `{deriv_path}`: {e}"))?
        .ok_or_else(|| format!("{id}: missing derivation `{deriv_path}`"))?;
    let serves = df.front_matter.rows.iter().any(|r| r == id)
        || df.front_matter.row_entries.iter().any(|rr| rr.id == id);
    if !serves {
        return Err(format!(
            "{id}: derivation `{deriv_path}` front matter does not list {id}"
        ));
    }
    let has_carrier =
        df.front_matter
            .carrier
            .as_deref()
            .is_some_and(|c| !c.trim().is_empty())
            || df.front_matter.row_entries.iter().any(|rr| {
                rr.id == id && rr.carrier.as_deref().is_some_and(|c| !c.trim().is_empty())
            });
    if !has_carrier {
        return Err(format!("{id}: derivation `{deriv_path}` missing carrier"));
    }
    Ok(())
}

#[test]
fn augur_rows_624_to_658_present() {
    let root = active_root();
    let opts = ValidationOptions::for_root(&root);
    let _rep = load_and_validate(&root, &opts).expect("N38a-12 loader validates known_answers");
    let (kas, exists) = KnownAnswers::load(&root).expect("load known_answers");
    assert!(exists);
    let nums: Vec<u64> = kas
        .all()
        .iter()
        .filter_map(|r| r.id.strip_prefix("KA-").and_then(|s| s.parse::<u64>().ok()))
        .filter(|&n| (624..=658).contains(&n))
        .collect();
    assert_eq!(nums, (624..=658).collect::<Vec<_>>());
}

#[test]
fn each_row_has_test() {
    let root = active_root();
    let (kas, _) = KnownAnswers::load(&root).expect("load known_answers");
    for id in all_augur_ids(&root) {
        let row = kas.get(&id).expect("Augur row");
        check_row_derivation_binding(&root, &id, &row.derivation)
            .unwrap_or_else(|e| panic!("binding check failed: {e}"));
    }
}

#[test]
fn stated_controls_registered() {
    let root = active_root();
    let scratch = scratch_dir("augur-seed");
    stage_registry_tree(&root, &scratch);

    let pilots = load_pilots(&scratch).ok();
    let _first = seed_tree(&scratch, pilots.as_ref()).expect("first seed_tree");
    let second = seed_tree(&scratch, pilots.as_ref()).expect("second seed_tree");
    assert!(second.is_noop(), "second seeding must be a no-op");

    let (seeded_kas, _) = KnownAnswers::load(&scratch).expect("load seeded known_answers");
    let no_ctrl: BTreeSet<&str> = NONE_STATED_AUGUR_IDS.into_iter().collect();
    for id in all_augur_ids(&root) {
        let row = seeded_kas.get(&id).expect("seeded row");
        if no_ctrl.contains(id.as_str()) {
            assert!(is_no_stated_control(&row.control));
        } else {
            assert!(!is_no_stated_control(&row.control));
            assert!(
                !row.control.nc.is_empty(),
                "{id}: stated control must seed into control.nc"
            );
        }
    }
}

#[test]
fn none_stated_rows_listed() {
    let root = active_root();
    let opts = ValidationOptions::for_root(&root);
    let (_, rep) = load_and_validate(&root, &opts).expect("load_and_validate");
    let (kas, _) = KnownAnswers::load(&root).expect("load known_answers");
    let actual: Vec<String> = (624..=658)
        .map(|n| format!("KA-{n}"))
        .filter(|id| is_no_stated_control(&kas.get(id).expect("row").control))
        .collect();
    let expected: Vec<String> = NONE_STATED_AUGUR_IDS
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    assert_eq!(actual, expected);
    for id in &actual {
        let rr = rep.rows.iter().find(|r| r.id == *id).expect("row report");
        assert!(
            !rr.eligibility.is_eligible() && rr.states.contains(&Eligibility::ObligationControl),
            "{id}: expected ObligationControl, got {:?} (states={:?})",
            rr.eligibility,
            rr.states
        );
    }
}

#[test]
fn to_set_rows_listed() {
    let root = active_root();
    let (kas, _) = KnownAnswers::load(&root).expect("load known_answers");
    let to_set: Vec<String> = (624..=658)
        .map(|n| format!("KA-{n}"))
        .filter(|id| kas.get(id).expect("row").tolerance == Tolerance::ToSet)
        .collect();
    assert_eq!(to_set, vec!["KA-649".to_owned()]);
}

#[test]
fn late_rows_by_tag_or_block() {
    let root = active_root();
    let ledger = AllocationLedger::load(&root).expect("load allocations.toml");
    validate_ledger(&ledger, ALLOCATIONS_PATH).expect("validate ledger");
    let blk = ledger
        .blocks
        .iter()
        .find(|b| b.registry == RegistryKind::Ka && b.owner == "N25-KA")
        .expect("N25-KA block");
    assert_eq!(blk.tags, LATE_AUGUR_SLUGS);

    let (kas, _) = KnownAnswers::load(&root).expect("load known_answers");
    let late = late_augur_ids(&root);
    assert_eq!(late.len(), 18);
    for (id, slug) in late.iter().zip(LATE_AUGUR_SLUGS) {
        let row = kas.get(id).expect("late row");
        assert_eq!(row.slug.as_str(), slug);
    }

    // Planted late row numbered outside the block fails UnallocatedNumber.
    let mut mutated = kas.all().to_vec();
    let mut bad = mutated[0].clone();
    bad.id = "KA-9998".to_owned();
    bad.slug = "augur-outside-block".to_owned();
    mutated.push(bad);
    let err = validate_ka_rows(&ledger, &mutated, KNOWN_ANSWERS_PATH, false, None)
        .expect_err("row numbered outside block must fail");
    assert_eq!(err.reason, HarnessReason::UnallocatedNumber);
}

#[test]
fn no_chapter_file() {
    let root = active_root();
    assert!(scan_second_files(&root).is_ok());

    let scratch = scratch_dir("second-file");
    stage_registry_tree(&root, &scratch);
    let bad = scratch.join("registries/known-answers/augur.toml");
    fs::create_dir_all(bad.parent().expect("parent")).expect("mkdir");
    fs::write(&bad, "schema = \"frob.gauntlet.known-answers/1\"\n").expect("write augur.toml");
    assert!(
        scan_second_files(&scratch).is_err(),
        "planted registries/known-answers/augur.toml must trigger ka-second-file"
    );
}

#[test]
fn shared_fixture_marks_resolve() {
    let root = active_root();
    let (kas, _) = KnownAnswers::load(&root).expect("load known_answers");
    for (later, earlier) in SHARED_AUGUR_PAIRS {
        let l = kas.get(later).expect("later row");
        let e = kas.get(earlier).expect("earlier row");
        assert_eq!(l.same_as, earlier);
        assert_eq!(l.fixture, e.fixture);
        assert_eq!(l.derivation, e.derivation);
        let df = load_derivation_file(&root, &l.derivation)
            .expect("parse shared derivation")
            .expect("shared derivation exists");
        assert!(df.front_matter.serves_row(l));
        assert!(df.front_matter.serves_row(e));
    }
}

#[test]
fn row_missing_test_fails_check() {
    let root = active_root();
    let scratch = scratch_dir("missing-binding");
    let deriv_dir = scratch.join("docs/derivations");
    fs::create_dir_all(&deriv_dir).expect("mkdir derivations");
    let bad_deriv = deriv_dir.join("augur-stance-family.md");
    fs::write(
        &bad_deriv,
        "+++\nrows = []\ncarrier = \"\"\n+++\n\n# broken\n",
    )
    .expect("write broken derivation");
    let err = check_row_derivation_binding(
        &scratch,
        "KA-624",
        "docs/derivations/augur-stance-family.md",
    )
    .expect_err("deleted binding must fail check");
    assert!(err.contains("KA-624"));
    let _ = root;
}

// ============================================================================
// Exact rational recomputation tests (all 14 derivation outlines)
// ============================================================================

#[test]
fn stance_boundary_is_3_over_14() {
    let w = ri(400);
    let px = ri(60);
    let py = ri(30);
    let u = ri(3);
    let r_val = (&w + &(&u * &px)) / ri(2);
    assert_eq!(r_val, ri(290));

    // At v = 14/3 (b = 3/14): s = 200 + 15*(14/3) = 270; t = 160 -> (160, 130, 110, 0) N.
    let v_crit = r(14, 3);
    let s_crit = (&w + &(&v_crit * &py)) / ri(2);
    assert_eq!(s_crit, ri(270));
    let t = ri(160);
    let f = [
        t.clone(),
        &r_val - &t,
        &s_crit - &t,
        &w - &r_val - s_crit + t,
    ];
    assert_eq!(f, [ri(160), ri(130), ri(110), ri(0)]);

    // At b = 1/5 (v = 5): s = 275; lower bound on t = r + s - W = 290 + 275 - 400 = 165 N > 160 N.
    let s_b5 = (&w + &(ri(5) * py)) / ri(2);
    assert_eq!(s_b5, ri(275));
    assert_eq!(&r_val + &s_b5 - w, ri(165));
}

#[test]
fn stance_grid_counts_2254_114_1596() {
    let w = 400_i64;
    let loads: [(i64, i64); 5] = [(0, 0), (60, 30), (60, -30), (-60, 30), (-60, -30)];
    let ratings: [i64; 4] = [0, 80, 160, 240];
    let mut feasible_states = 0usize;
    let mut feasible_bodies = 0usize;
    let mut weak_bodies = 0usize;

    for u in [2_i64, 3, 4] {
        for v in [2_i64, 3, 4] {
            for &c0 in &ratings {
                for &c1 in &ratings {
                    for &c2 in &ratings {
                        for &c3 in &ratings {
                            if c0 + c1 + c2 + c3 >= w {
                                weak_bodies += 1;
                            }
                            let mut all_ok = true;
                            for &(px, py) in &loads {
                                // 2*r = W + u*px, 2*s = W + v*py (multiply by 2 for exact ints)
                                let two_r = w + u * px;
                                let two_s = w + v * py;
                                // 2*t in [max(0, 2r-2c1, 2s-2c2, 2r+2s-2W), min(2c0, 2r, 2s, 2c3+2r+2s-2W)]
                                let lo = 0_i64
                                    .max(two_r - 2 * c1)
                                    .max(two_s - 2 * c2)
                                    .max(two_r + two_s - 2 * w);
                                let hi = (2 * c0)
                                    .min(two_r)
                                    .min(two_s)
                                    .min(2 * c3 + two_r + two_s - 2 * w);
                                if lo <= hi {
                                    feasible_states += 1;
                                } else {
                                    all_ok = false;
                                }
                            }
                            if all_ok {
                                feasible_bodies += 1;
                            }
                        }
                    }
                }
            }
        }
    }
    assert_eq!(feasible_states, 2_254);
    assert_eq!(feasible_bodies, 114);
    assert_eq!(weak_bodies - feasible_bodies, 1_596);
}

#[test]
fn passive_springs_175_115_85_25() {
    let passive = [100 + 45 + 30, 100 + 45 - 30, 100 - 45 + 30, 100 - 45 - 30];
    assert_eq!(passive, [175, 115, 85, 25]);
    assert_eq!(passive[0] + passive[3], passive[1] + passive[2]);
    let active = [155, 135, 105, 5];
    assert_eq!(active.iter().sum::<i64>(), 400);
    assert!(active[0] <= 160 && passive[0] > 160);
}

#[test]
fn midpoint_needs_841_over_800() {
    let pair_load = |e: Rat, w: Rat| -> Rat { w * (ri(1) + e) / ri(2) };
    assert_eq!(pair_load(ri(0), r(19, 10)), r(95, 100));
    assert_eq!(pair_load(r(9, 10), ri(1)), r(95, 100));
    let mid = pair_load(r(45, 100), r(145, 100));
    assert_eq!(mid, r(841, 800));
    assert!(mid > ri(1));
}

#[test]
fn pusher_per_build_full_shared_empty() {
    // Target y in [3/4, 5/4], d in [0, 1/4], g in [1/2, 2], u in [0, 2].
    // Per-build: u = 1/g in [1/2, 2] gives g*u = 1 => y = 1 - d in [3/4, 1] subset [3/4, 5/4].
    for g in [r(1, 2), ri(1), ri(2)] {
        let u = ri(1) / g.clone();
        assert!(u >= ri(0) && u <= ri(2));
        let y_min = &g * &u - r(1, 4);
        let y_max = &g * &u;
        assert!(y_min >= r(3, 4) && y_max <= r(5, 4));
    }
    // Shared u: at g=1/2, d=1/4 need (1/2)u - 1/4 >= 3/4 => u >= 2;
    // at g=2, d=0 need 2u <= 5/4 => u <= 5/8; since 2 > 5/8, shared command set is empty.
    let u_min = ri(2);
    let u_max = r(5, 8);
    assert!(u_min > u_max);
}

#[test]
fn majority_27_32_459_512_3807_4096() {
    let maj = |n: u32, coeffs: &[(u32, i64)]| -> Rat {
        let p = r(3, 4);
        let q = r(1, 4);
        let mut s = ri(0);
        for &(k, binom) in coeffs {
            let mut pk = ri(1);
            for _ in 0..k {
                pk = &pk * &p;
            }
            let mut qk = ri(1);
            for _ in 0..(n - k) {
                qk = &qk * &q;
            }
            s = s + ri(binom) * pk * qk;
        }
        s
    };
    assert_eq!(maj(3, &[(2, 3), (3, 1)]), r(27, 32));
    assert_eq!(maj(5, &[(3, 10), (4, 5), (5, 1)]), r(459, 512));
    assert_eq!(maj(7, &[(4, 35), (5, 21), (6, 7), (7, 1)]), r(3807, 4096));
}

#[test]
fn gap_two_rule_9_10_in_16_5_and_225_256() {
    let p = r(3, 4);
    let q = r(1, 4);
    let p2 = &p * &p;
    let q2 = &q * &q;
    let denom = &p2 + &q2;
    assert_eq!(&p2 / &denom, r(9, 10));
    assert_eq!(ri(2) / denom, r(16, 5));

    // Forced at 6 reads with fair tie-break: (9/16)*(1 + 3/8 + 9/64) + (1/2)*(3/8)^3 = 225/256
    let two_pq = &ri(2) * &(&p * &q);
    assert_eq!(two_pq, r(3, 8));
    let two_pq2 = &two_pq * &two_pq;
    let two_pq3 = &two_pq2 * &two_pq;
    let forced = p2 * (ri(1) + two_pq + two_pq2) + r(1, 2) * two_pq3;
    assert_eq!(forced, r(225, 256));
}

#[test]
fn jaw_stiffness_28_17_and_4_3() {
    // Without stroke cap: 7(c + 1/4) <= 4(c + 1) => 3c <= 9/4 => c <= 3/4 => K >= 4/3.
    let c_no_cap = (ri(4) - r(7, 4)) / ri(3);
    assert_eq!(c_no_cap, r(3, 4));
    assert_eq!(ri(1) / c_no_cap, r(4, 3));

    // With stroke cap x <= 6: 7(c + 1/4) <= 6 => c <= 17/28 => K >= 28/17.
    let c_cap = (ri(6) - r(7, 4)) / ri(7);
    assert_eq!(c_cap, r(17, 28));
    assert_eq!(ri(1) / c_cap, r(28, 17));
}

#[test]
fn docking_grid_344_217_9() {
    let mut admitted = 0usize;
    let mut excluded = 0usize;
    let mut boundary = 0usize;
    for i in 0_i64..=16 {
        for j in 0_i64..=32 {
            let lhs = 2 * j;
            let rhs = 32 + i;
            if lhs < rhs {
                admitted += 1;
            } else {
                excluded += 1;
                if lhs == rhs {
                    boundary += 1;
                }
            }
        }
    }
    assert_eq!(admitted + excluded, 561);
    assert_eq!(admitted, 344);
    assert_eq!(excluded, 217);
    assert_eq!(boundary, 9);

    // At U = 3/4, eps = 5/16, p = 5/8: both worlds can read 15/16.
    assert_eq!(r(5, 8) + r(5, 16), r(15, 16));
    assert_eq!(r(5, 4) - r(5, 16), r(15, 16));
}

#[test]
fn third_gain_error_1_over_65() {
    let c = r(64, 65);
    let err1 = (&c - &ri(1)).abs();
    let err2 = (r(33, 32) * c - ri(1)).abs();
    assert_eq!(err1, r(1, 65));
    assert_eq!(err2, r(1, 65));
}

#[test]
fn label_deadline_3_7_11_over_32() {
    let tol = r(3, 8);
    let q = r(1, 32);
    assert_eq!(&tol - &q - r(1, 4), r(3, 32));
    assert_eq!(&tol - &q - r(1, 8), r(7, 32));
    assert_eq!(&tol - &q - ri(0), r(11, 32));
}

#[test]
fn mass_placement_3_250_exceeds_1_100() {
    let mean_r2_needed = (ri(3) * r(1, 125)) / ri(2);
    let max_r2_ball = r(1, 10) * r(1, 10);
    assert_eq!(mean_r2_needed, r(3, 250));
    assert_eq!(max_r2_ball, r(1, 100));
    assert!(mean_r2_needed > max_r2_ball);
}

#[test]
fn crank_rocker_11_5_12_5() {
    let x = r(11, 5);
    let y = r(12, 5);
    let lhs1 = (&x + &ri(1)) * (&x + &ri(1)) + &y * &y;
    let lhs2 = (&x - &ri(4)) * (&x - &ri(4)) + &y * &y;
    assert_eq!(lhs1, ri(16));
    assert_eq!(lhs2, ri(9));
}

#[test]
fn boundary_screen_34590_30946_1820() {
    let h: i64 = 1_i64 << 27;
    let mut admitted = 0usize;
    let mut excluded = 0usize;
    let mut ties = 0usize;
    for i in 0_i64..65_536 {
        let u_i = h + ((i * 65_537) % (h + 1));
        let e_i = (u_i + h) / 4 + ((i % 9) - 4);
        let lhs = 4 * e_i;
        let rhs = u_i + h;
        if lhs < rhs {
            admitted += 1;
        } else {
            excluded += 1;
            if lhs == rhs {
                ties += 1;
            }
        }
    }
    assert_eq!(admitted + excluded, 65_536);
    assert_eq!(admitted, 34_590);
    assert_eq!(excluded, 30_946);
    assert_eq!(ties, 1_820);
}
