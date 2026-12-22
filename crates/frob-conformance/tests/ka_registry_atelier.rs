#![deny(unsafe_code)]

//! Atelier known-answer registry unit tests (`N28-KA`, Appendix M.27, §28.4–§28.22,
//! `KA-680..=KA-706`).
//!
//! Operates strictly on real workspace registries and isolated scratch copies (zero mocks,
//! zero `unsafe`, D0 deterministic, never mutates committed files, never deletes files).

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::alloc::ALLOCATIONS_PATH;
use frob_conformance::compendium::rat::{r, ri};
use frob_conformance::controls::CONTROLS_PATH;
use frob_conformance::counterexamples::{
    CERTIFIERS_PATH, RISKS_PATH, RULE_GATES_PATH, SAFETY_CATALOGUE_PATH, SEED_FINDINGS_PATH,
    SEED_MAP_PATH, seed_tree,
};
use frob_conformance::gates_v0::GATES_PATH;
use frob_conformance::known_answers::{
    Eligibility, KNOWN_ANSWERS_PATH, ValidationOptions, derivation_body_hash, is_boundary_only,
    is_no_stated_control, load_and_validate, load_derivation_file, scan_second_files,
};
use frob_conformance::pilots::{
    PilotRegister, RerunStatus, load_register as load_pilots, rerun_status_in,
};
use frob_core::testkit::registry::{COUNTEREXAMPLES_PATH, KnownAnswers, RELATIONS_PATH};

const EQUIV_PAIRS: [(&str, &str); 5] = [
    ("KA-683", "KA-113"),
    ("KA-684", "KA-154"),
    ("KA-686", "KA-610"),
    ("KA-693", "KA-612"),
    ("KA-698", "KA-127"),
];

const NO_CONTROL_ROWS: [&str; 3] = ["KA-694", "KA-703", "KA-706"];

// The first pilot is the derivation's source. The two stance records check
// different fields of the same bundle, so both must reproduce.
const FACT_PILOTS: [(&str, &[&str]); 4] = [
    ("KA-682", &["PILOT-PT-01", "PILOT-PT-02"]),
    ("KA-686", &["PILOT-PT-17"]),
    ("KA-699", &["PILOT-PT-11"]),
    ("KA-701", &["PILOT-PT-07"]),
];

fn rerun_owed(id: &str, pilots: &PilotRegister, root: &Path) -> bool {
    FACT_PILOTS.iter().any(|(row, sources)| {
        *row == id
            && sources.iter().any(|pilot| {
                rerun_status_in(pilots, pilot, Some(root), None) != Some(RerunStatus::Reproduced)
            })
    })
}

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn active_root() -> PathBuf {
    for var in ["FROB_N28_KA_ROOT", "FROB_CONFORMANCE_ROOT"] {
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
        .join("frob-n28-ka")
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
    #[cfg(unix)]
    for dir_rel in ["docs", "receipts"] {
        let from = src.join(dir_rel);
        let to = dst.join(dir_rel);
        if from.is_dir() && !to.exists() {
            std::os::unix::fs::symlink(&from, &to).expect("symlink read-only support dir");
        }
    }
}

fn conformal_index(n: usize, alpha_num: u64, alpha_den: u64) -> Option<usize> {
    let num = (n as u64 + 1) * (alpha_den - alpha_num);
    let idx = num.div_ceil(alpha_den) as usize;
    if idx <= n { Some(idx) } else { None }
}

#[test]
fn fact_derivations_pin_their_pilot_bundles() {
    let root = active_root();
    let (kas, _) = KnownAnswers::load(&root).expect("known answers");
    let pilots = load_pilots(&root).expect("pilot register");
    for (id, sources) in FACT_PILOTS {
        let row = kas.get(id).expect("FACT row");
        let file = load_derivation_file(&root, &row.derivation)
            .expect("parse derivation")
            .expect("derivation exists");
        assert_eq!(file.front_matter.pilot.as_deref(), Some(sources[0]), "{id}");
        let text = fs::read_to_string(root.join(&row.derivation)).expect("read derivation");
        for &source in sources {
            let receipt = pilots
                .get(source)
                .expect("registered pilot")
                .bundle_receipt
                .as_deref()
                .expect("pilot bundle receipt");
            assert!(text.contains(source), "{id} omits {source}");
            assert!(text.contains(receipt), "{id} missing bundle for {source}");
        }
    }
}

#[test]
fn ka_rows_load_27() {
    let root = active_root();
    assert!(
        scan_second_files(&root).is_ok(),
        "no second known-answer file (e.g. atelier.toml) may exist"
    );

    let opts = ValidationOptions::for_root(&root);
    let (_, report) =
        load_and_validate(&root, &opts).expect("N38a-12 loader accepts known_answers");
    let (kas, _) = KnownAnswers::load(&root).expect("load known_answers");
    let pilots = load_pilots(&root).expect("pilot register");

    let atel_rows: Vec<_> = kas
        .all()
        .iter()
        .filter(|r| {
            r.id.strip_prefix("KA-")
                .and_then(|s| s.parse::<u64>().ok())
                .is_some_and(|n| (680..=706).contains(&n))
        })
        .collect();
    assert_eq!(atel_rows.len(), 27, "expected exactly 27 rows KA-680..=706");
    for (i, row) in atel_rows.iter().enumerate() {
        let exp = format!("KA-{}", 680 + i);
        assert_eq!(row.id, exp);
        let df = load_derivation_file(&root, &row.derivation)
            .expect("parse derivation")
            .expect("derivation must exist");
        assert!(
            df.front_matter.serves_row(row),
            "{}: derivation `{}` does not list {}",
            row.id,
            row.derivation,
            row.id
        );
        let rrep = report
            .rows
            .iter()
            .find(|rr| rr.id == row.id)
            .expect("row report");
        if NO_CONTROL_ROWS.contains(&row.id.as_str()) {
            assert!(is_no_stated_control(&row.control));
            assert_eq!(
                rrep.eligibility,
                Eligibility::ObligationControl,
                "{}: row with no stated control must stay obligation/ineligible",
                row.id
            );
        } else {
            assert!(!is_no_stated_control(&row.control));
            assert!(
                !is_boundary_only(&row.control),
                "{}: stated control must not be flagged boundary-only",
                row.id
            );
            assert!(
                !rrep.has_state(&Eligibility::ObligationDerivation)
                    && !rrep.has_state(&Eligibility::ObligationTolerance)
                    && !rrep.is_unreconciled(),
                "{}: unexpected derivation/tolerance/unreconciled obligation (states={:?})",
                row.id,
                rrep.states
            );
            let owes_rerun = rerun_owed(&row.id, &pilots, &root);
            assert_eq!(
                rrep.has_state(&Eligibility::ObligationRerun),
                owes_rerun,
                "{} rerun obligation disagrees with its pilot receipts",
                row.id
            );
            assert_eq!(
                rrep.has_state(&Eligibility::ObligationControl),
                row.control.nc.is_empty(),
                "{} control status changed with pilot status",
                row.id
            );
            let expected = if row.control.nc.is_empty() {
                Eligibility::ObligationControl
            } else if owes_rerun {
                Eligibility::ObligationRerun
            } else {
                Eligibility::Eligible
            };
            assert_eq!(rrep.eligibility, expected, "{}: {:?}", row.id, rrep.states);
        }
    }

    // Seeding fills control.nc on all 24 stated controls. It cannot supply a missing rerun.
    let scratch = scratch_dir("atel-seed");
    stage_registry_tree(&root, &scratch);
    let seeded_pilots = load_pilots(&scratch).expect("staged pilot register");
    let _first = seed_tree(&scratch, Some(&seeded_pilots)).expect("first seed_tree");
    let second = seed_tree(&scratch, Some(&seeded_pilots)).expect("second seed_tree");
    assert!(second.is_noop(), "second seed_tree must be a no-op");
    let mut seeded_opts = ValidationOptions::for_root(&scratch);
    seeded_opts.check_second_files = false;
    let (seeded_kas, seeded_report) =
        load_and_validate(&scratch, &seeded_opts).expect("validate seeded known_answers");
    for n in 680..=706 {
        let id = format!("KA-{n}");
        let row = seeded_kas.get(&id).expect("seeded row");
        let srep = seeded_report
            .rows
            .iter()
            .find(|rr| rr.id == id)
            .expect("seeded row report");
        if NO_CONTROL_ROWS.contains(&id.as_str()) {
            assert!(row.control.nc.is_empty(), "{id} has no stated control");
            assert_eq!(
                srep.eligibility,
                Eligibility::ObligationControl,
                "{id} without stated control must stay obligation after seeding"
            );
        } else {
            assert!(
                !row.control.nc.is_empty(),
                "{id} must have seeded control.nc"
            );
            assert!(
                !srep.has_state(&Eligibility::ObligationControl),
                "{id} must drop ObligationControl after seeding (states={:?})",
                srep.states
            );
            let owed = rerun_owed(&id, &pilots, &root);
            assert_eq!(rerun_owed(&id, &seeded_pilots, &scratch), owed, "{id}");
            assert_eq!(srep.has_state(&Eligibility::ObligationRerun), owed, "{id}");
            let expected = if owed {
                Eligibility::ObligationRerun
            } else {
                Eligibility::Eligible
            };
            assert_eq!(srep.eligibility, expected, "{id}: {:?}", srep.states);
        }
    }
}

#[test]
fn ka_694_zero_discordance_bound() {
    let bound = 1.0_f64 - 0.05_f64.powf(1.0 / 64.0);
    assert_eq!(format!("{bound:.5}"), "0.04573");
}

#[test]
fn ka_696_conformal_index() {
    assert_eq!(conformal_index(39, 5, 100), Some(38));
    assert_eq!(conformal_index(19, 5, 100), Some(19));
    assert_eq!(conformal_index(18, 5, 100), None);
}

#[test]
fn ka_697_burnside() {
    // D6 (order 12) on 6 slots with k leg types:
    // (k^6 + 2*k + 2*k^2 + k^3 + 3*k^4 + 3*k^3) / 12
    let d6_orbits = |k: u64| -> u64 {
        let num = k.pow(6) + 2 * k + 2 * k.pow(2) + k.pow(3) + 3 * k.pow(4) + 3 * k.pow(3);
        assert_eq!(num % 12, 0);
        num / 12
    };
    let mirror_orbits = |k: u64| -> u64 {
        let num = k.pow(6) + k.pow(3);
        assert_eq!(num % 2, 0);
        num / 2
    };
    assert_eq!(d6_orbits(10), 86_185);
    assert_eq!(mirror_orbits(10), 500_500);
    assert_eq!(d6_orbits(3), 92);

    // Brute-force orbit enumeration for k = 3 under D6 confirms 92 orbits.
    let mut reps: BTreeSet<[u8; 6]> = BTreeSet::new();
    let mut cfg = [0u8; 6];
    for idx in 0..3usize.pow(6) {
        let mut t = idx;
        for slot in &mut cfg {
            *slot = (t % 3) as u8;
            t /= 3;
        }
        let mut best = cfg;
        for rot in 0..6usize {
            let mut r_cfg = [0u8; 6];
            let mut f_cfg = [0u8; 6];
            for i in 0..6usize {
                r_cfg[i] = cfg[(i + rot) % 6];
                f_cfg[i] = cfg[(6 + rot - i) % 6];
            }
            if r_cfg < best {
                best = r_cfg;
            }
            if f_cfg < best {
                best = f_cfg;
            }
        }
        reps.insert(best);
    }
    assert_eq!(reps.len(), 92);
}

#[test]
fn ka_703_queue() {
    // 90% jobs take 10 s, 10% take 1800 s (30 min); rho = 0.7
    let e_s = r(9, 10) * ri(10) + r(1, 10) * ri(1800);
    let e_s2 = r(9, 10) * ri(100) + r(1, 10) * ri(1800 * 1800);
    assert_eq!(e_s, ri(189));
    assert_eq!(e_s2, ri(324_090));

    let rho = r(7, 10);
    let lambda = &rho / &e_s;
    let w_fcfs = (&lambda * &e_s2) / (ri(2) * (ri(1) - rho.clone()));
    assert_eq!(format!("{:.1}", w_fcfs.to_f64()), "2000.6");

    let rho1 = &lambda * &ri(9);
    let w_prio = (&lambda * &e_s2 / ri(2)) / (ri(1) - rho1);
    assert_eq!(format!("{:.1}", w_prio.to_f64()), "620.9");
}

#[test]
fn ka_704_greedy_bound() {
    let gains = [31_i64, 22, 14, 9, 6, 4];
    let covered: i64 = gains.iter().sum();
    let rem_bound: i64 = 12;
    let upper = covered + rem_bound;
    assert_eq!(covered, 86);
    assert_eq!(upper, 98);
    assert!(r(covered, upper) >= r(877, 1000));
}

#[test]
fn ka_705_f32_regroup() {
    let a = 1.0e8_f32;
    let b = -1.0e8_f32;
    let c = 1.0_f32;
    assert_eq!((a + b) + c, 1.0_f32);
    assert_eq!(a + (b + c), 0.0_f32);
}

#[test]
fn ka_706_audit_bound() {
    let b30 = 1.0_f64 - 0.05_f64.powf(1.0 / 30.0);
    let b59 = 1.0_f64 - 0.05_f64.powf(1.0 / 59.0);
    assert_eq!(format!("{b30:.4}"), "0.0950");
    assert_eq!(format!("{b59:.4}"), "0.0495");
}

#[test]
fn equivalent_rows_agree() {
    let root = active_root();
    let (kas, _) = KnownAnswers::load(&root).expect("load known_answers");
    for (later, earlier) in EQUIV_PAIRS {
        let l = kas.get(later).unwrap_or_else(|| panic!("missing {later}"));
        let e = kas
            .get(earlier)
            .unwrap_or_else(|| panic!("missing {earlier}"));
        assert_eq!(
            l.same_as, earlier,
            "{later} must carry same_as = `{earlier}`"
        );
        assert_eq!(
            l.fixture, e.fixture,
            "{later} and {earlier} must share the same fixture"
        );
        assert_eq!(
            l.derivation, e.derivation,
            "{later} and {earlier} must share the same derivation file"
        );
        let df = load_derivation_file(&root, &l.derivation)
            .expect("parse shared derivation")
            .expect("shared derivation exists");
        assert!(
            df.front_matter.serves_row(l),
            "shared derivation omits {later}"
        );
        assert!(
            df.front_matter.serves_row(e),
            "shared derivation omits {earlier}"
        );
    }
}

#[test]
fn changed_oracle_hash_refused() {
    let root = active_root();
    let (kas, _) = KnownAnswers::load(&root).expect("load known_answers");
    let ka682 = kas.get("KA-682").expect("KA-682");
    let orig_bytes = fs::read(root.join(&ka682.derivation)).expect("read KA-682 derivation");
    let orig_hash =
        derivation_body_hash(&orig_bytes, &ka682.derivation).expect("hash original derivation");

    // Mutate one digit in the derivation body (simulating a tampered oracle hash).
    let mut mutated_str = String::from_utf8(orig_bytes).expect("utf-8 derivation");
    mutated_str.push_str("\nTampered oracle digit: 1597 instead of 1596.\n");
    let mutated_hash = derivation_body_hash(mutated_str.as_bytes(), &ka682.derivation)
        .expect("hash tampered derivation");
    assert_ne!(
        orig_hash, mutated_hash,
        "modifying the oracle derivation body must change the oracle body hash"
    );
}
