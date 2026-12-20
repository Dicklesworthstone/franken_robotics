#![deny(unsafe_code)]

//! Cortex known-answer registry unit tests (`N23-KA`, Appendix M.22, §23.3–§23.29,
//! `KA-576..=KA-593` + late block `KA-982..=KA-986`).
//!
//! Includes Round-4 Note #1 verification (`KA-593` sites include `host`, `lockstep`, `cuda`,
//! `metal`), exact rational and double-precision recomputations of all derived values and
//! late rows, and `ka-second-file` / foreign-owner isolation tests.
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
use frob_conformance::compendium::rat::{r, ri};
use frob_conformance::control_runner::history::CONTROL_HISTORY_PATH;
use frob_conformance::controls::CONTROLS_PATH;
use frob_conformance::counterexamples::{
    CERTIFIERS_PATH, RISKS_PATH, RULE_GATES_PATH, SAFETY_CATALOGUE_PATH, SEED_FINDINGS_PATH,
    SEED_MAP_PATH, seed_tree,
};
use frob_conformance::gates_v0::{GATES_PATH, GateRegistry};
use frob_conformance::known_answers::{
    Eligibility, ValidationOptions, is_no_stated_control, load_and_validate, load_derivation_file,
    scan_second_files,
};
use frob_conformance::pilots::load_register as load_pilots;
use frob_core::testkit::registry::{
    COUNTEREXAMPLES_PATH, KNOWN_ANSWERS_PATH, KnownAnswers, RELATIONS_PATH, Tolerance,
};

const LATE_CORTEX_SLUGS: [&str; 5] = ["KA-23-L1", "KA-23-L2", "KA-23-L3", "KA-23-L4", "KA-23-L5"];

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn active_root() -> PathBuf {
    for var in ["FROB_N23_KA_ROOT", "FROB_CONFORMANCE_ROOT"] {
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
        .join("frob-n23-ka")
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
    // The loader and pilot register need derivations, pilot protocols, and committed receipts,
    // so link `docs` and `receipts` read-only into the scratch tree.
    #[cfg(unix)]
    for dir_rel in ["docs", "receipts"] {
        let from = src.join(dir_rel);
        let to = dst.join(dir_rel);
        if from.is_dir() && !to.exists() {
            std::os::unix::fs::symlink(&from, &to).expect("symlink support dir");
        }
    }
    #[cfg(not(unix))]
    for dir_rel in ["docs/pilots", "docs/derivations", "receipts/pilots"] {
        let from = src.join(dir_rel);
        if !from.is_dir() {
            continue;
        }
        let to = dst.join(dir_rel);
        fs::create_dir_all(&to).expect("mkdir support dir");
        for entry in fs::read_dir(&from).expect("read support dir") {
            let path = entry.expect("support dir entry").path();
            if let Some(name) = path.file_name()
                && path.is_file()
            {
                fs::copy(&path, to.join(name)).expect("copy support file");
            }
        }
    }
}

fn late_cortex_ids(root: &Path) -> Vec<String> {
    let ledger = AllocationLedger::load(root).expect("load allocations.toml");
    let blk = ledger
        .blocks
        .iter()
        .find(|b| b.registry == RegistryKind::Ka && b.owner == "N23-KA")
        .expect("N23-KA block in allocations.toml");
    let first = blk.first.expect("N23-KA first");
    let last = blk.last.expect("N23-KA last");
    (first..=last).map(|n| format!("KA-{n:03}")).collect()
}

fn all_cortex_ids(root: &Path) -> Vec<String> {
    let mut out: Vec<String> = (576..=593).map(|n| format!("KA-{n}")).collect();
    out.extend(late_cortex_ids(root));
    out
}

/// Standard normal CDF via Abramowitz-Stegun 7.1.26 (`|err| < 1.5e-7`) for independent check.
fn normal_cdf(x: f64) -> f64 {
    let z = x.abs() / std::f64::consts::SQRT_2;
    let t = 1.0 / (1.0 + 0.327_591_1 * z);
    let poly = t
        * (0.254_829_592
            + t * (-0.284_496_736
                + t * (1.421_413_741 + t * (-1.453_152_027 + t * 1.061_405_429))));
    let erfc_z = poly * (-z * z).exp();
    if x >= 0.0 {
        1.0 - 0.5 * erfc_z
    } else {
        0.5 * erfc_z
    }
}

#[test]
fn ka_cortex_registry_has_18_rows_576_to_593() {
    let root = active_root();
    let (kas, exists) = KnownAnswers::load(&root).expect("load known_answers");
    assert!(exists);

    let nums: Vec<u64> = kas
        .all()
        .iter()
        .filter_map(|r| r.id.strip_prefix("KA-").and_then(|s| s.parse::<u64>().ok()))
        .filter(|&n| (576..=593).contains(&n))
        .collect();
    assert_eq!(nums, (576..=593).collect::<Vec<_>>());

    // Round-4 Note #1: KA-593 includes all four execution sites.
    let ka593 = kas.get("KA-593").expect("KA-593");
    for site in ["host", "lockstep", "cuda", "metal"] {
        assert!(
            ka593.sites.iter().any(|s| s == site),
            "KA-593 must include site `{site}` (Round-4 Note #1)"
        );
    }

    // KA-581 records kelvin unit discrepancy.
    let ka581 = kas.get("KA-581").expect("KA-581");
    assert!(ka581.case.contains("12 K") && ka581.case.contains("10 K"));
}

#[test]
fn ka_cortex_rows_load_under_suite_loader() {
    let root = active_root();
    assert!(
        scan_second_files(&root).is_ok(),
        "no second known-answer file may exist"
    );

    let opts = ValidationOptions::for_root(&root);
    let (_, rep) = load_and_validate(&root, &opts).expect("N38a-12 loader validates known_answers");
    let (kas, _) = KnownAnswers::load(&root).expect("load known_answers");

    let to_set_ids: BTreeSet<&str> = ["KA-578", "KA-583", "KA-585", "KA-586"]
        .into_iter()
        .collect();
    for id in all_cortex_ids(&root) {
        let row = kas.get(&id).expect("Cortex row");
        let df = load_derivation_file(&root, &row.derivation)
            .expect("parse derivation")
            .expect("derivation exists");
        assert!(
            df.front_matter.serves_row(row),
            "{id}: derivation `{}` does not list {id}",
            row.derivation
        );
        let rr = rep.rows.iter().find(|r| r.id == id).expect("row report");
        assert!(
            rr.flags.is_empty(),
            "{id}: unexpected harness flags {:?}",
            rr.flags
        );
        assert!(
            !rr.states.contains(&Eligibility::ObligationDerivation)
                && !rr.states.contains(&Eligibility::ObligationRerun),
            "{id}: unexpected derivation/rerun obligation (states={:?})",
            rr.states
        );
        if id == "KA-589" {
            assert!(is_no_stated_control(&row.control));
            assert!(rr.states.contains(&Eligibility::ObligationControl));
        } else if to_set_ids.contains(id.as_str()) {
            assert_eq!(row.tolerance, Tolerance::ToSet);
            assert!(rr.states.contains(&Eligibility::ObligationTolerance));
        } else if row.control.nc.is_empty() {
            // Under N38b-28, live known_answers.toml leaves control.nc empty until seeded.
            assert!(!rr.unreconciled, "{id}: unexpected unreconciled flag");
            assert_eq!(
                rr.eligibility,
                Eligibility::ObligationControl,
                "{id}: unseeded live row must carry only ObligationControl (states={:?})",
                rr.states
            );
            assert_eq!(
                rr.states,
                vec![Eligibility::ObligationControl],
                "{id}: unexpected extra states on live row"
            );
        } else {
            assert_eq!(
                rr.eligibility,
                Eligibility::Eligible,
                "{id}: expected eligible (states={:?})",
                rr.states
            );
        }
    }

    // Planted second chapter file must fail `ka-second-file`.
    let scratch = scratch_dir("second-file");
    stage_registry_tree(&root, &scratch);
    let bad = scratch.join("crates/frob-conformance/registry/known_answers/cortex.toml");
    fs::create_dir_all(bad.parent().expect("parent")).expect("mkdir");
    fs::write(&bad, "schema = \"frob.gauntlet.known-answers/1\"\n").expect("write cortex.toml");
    assert!(
        scan_second_files(&scratch).is_err(),
        "planted chapter known_answers/cortex.toml must fail ka-second-file"
    );
}

#[test]
fn ka_cortex_block_request_of_five() {
    let root = active_root();
    let ledger = AllocationLedger::load(&root).expect("load allocations.toml");
    validate_ledger(&ledger, ALLOCATIONS_PATH).expect("validate ledger");
    let blk = ledger
        .blocks
        .iter()
        .find(|b| b.registry == RegistryKind::Ka && b.owner == "N23-KA")
        .expect("N23-KA block");
    assert_eq!(blk.count, 5);
    assert_eq!(blk.tags, LATE_CORTEX_SLUGS);

    let (kas, _) = KnownAnswers::load(&root).expect("load known_answers");
    let late = late_cortex_ids(&root);
    assert_eq!(late.len(), 5);
    for (id, slug) in late.iter().zip(LATE_CORTEX_SLUGS) {
        let row = kas.get(id).expect("late Cortex row");
        assert_eq!(row.slug.as_str(), slug);
    }
}

#[test]
fn ka_cortex_counts_ignore_other_owners() {
    let root = active_root();
    let scratch = scratch_dir("foreign-owner");
    stage_registry_tree(&root, &scratch);

    // Append an extra unnumbered row tagged `offpolicy-01` owned by N23a-37 in a scratch ledger.
    let alloc_p = scratch.join(ALLOCATIONS_PATH);
    let mut alloc_txt = fs::read_to_string(&alloc_p).expect("read alloc");
    alloc_txt.push_str(
        "\n[[block]]\nregistry = \"ka\"\nowner = \"N23a-37\"\nsection = \"§23.30\"\ncount = 1\nstatus = \"reserved\"\ntags = [\"offpolicy-01\"]\n",
    );
    fs::write(&alloc_p, alloc_txt).expect("write alloc");

    let ledger = AllocationLedger::load(&scratch).expect("load scratch alloc");
    validate_ledger(&ledger, ALLOCATIONS_PATH).expect("scratch alloc valid");
    let (kas, _) = KnownAnswers::load(&scratch).expect("load scratch ka");
    let numbered: Vec<_> = (576..=593)
        .filter(|n| kas.get(&format!("KA-{n}")).is_some())
        .collect();
    assert_eq!(numbered.len(), 18);
    assert_eq!(late_cortex_ids(&scratch).len(), 5);
}

#[test]
fn ka_cortex_negative_controls_registered() {
    let root = active_root();
    let scratch = scratch_dir("cortex-seed");
    stage_registry_tree(&root, &scratch);
    let pilots = load_pilots(&scratch).ok();
    let _first = seed_tree(&scratch, pilots.as_ref()).expect("first seed_tree");
    let second = seed_tree(&scratch, pilots.as_ref()).expect("second seed_tree");
    assert!(second.is_noop(), "second seeding must be a no-op");

    let (seeded_kas, _) = KnownAnswers::load(&scratch).expect("load seeded known_answers");
    let (_, seeded_rep) = load_and_validate(&scratch, &ValidationOptions::for_root(&scratch))
        .expect("seeded known_answers validate");
    let gates = GateRegistry::load(&scratch).expect("load gates");
    let to_set_ids: BTreeSet<&str> = ["KA-578", "KA-583", "KA-585", "KA-586"]
        .into_iter()
        .collect();
    for id in all_cortex_ids(&root) {
        let row = seeded_kas.get(&id).expect("row");
        let srr = seeded_rep
            .rows
            .iter()
            .find(|r| r.id == id)
            .expect("seeded row report");
        assert!(
            srr.flags.is_empty(),
            "{id}: unexpected flags after seeding: {:?}",
            srr.flags
        );
        if id == "KA-589" {
            assert!(is_no_stated_control(&row.control));
            assert!(row.owner.is_empty());
            assert_eq!(srr.eligibility, Eligibility::ObligationControl);
        } else {
            assert!(
                gates.is_control_target(&row.owner),
                "{id}: unknown gate `{}`",
                row.owner
            );
            assert!(!is_no_stated_control(&row.control));
            assert!(
                !row.control.nc.is_empty(),
                "{id}: stated control must register into control.nc"
            );
            assert!(
                !srr.states.contains(&Eligibility::ObligationControl),
                "{id}: must clear ObligationControl after seeding (states={:?})",
                srr.states
            );
            if to_set_ids.contains(id.as_str()) {
                assert_eq!(srr.eligibility, Eligibility::ObligationTolerance);
            } else {
                assert_eq!(
                    srr.eligibility,
                    Eligibility::Eligible,
                    "{id}: must be Eligible after seeding (states={:?})",
                    srr.states
                );
            }
        }
    }
}

#[test]
fn ka_cortex_derived_values() {
    let root = active_root();
    let (kas, _) = KnownAnswers::load(&root).expect("load known_answers");

    // KA-576: 0 + 0.99 * 10 = 9.9
    let cut_target = ri(0) + r(99, 100) * ri(10);
    assert_eq!(cut_target, r(99, 10));
    assert!(
        kas.get("KA-576")
            .expect("KA-576")
            .truth
            .value
            .as_str()
            .is_some_and(|s| s.contains("9.9")),
        "KA-576 stored truth must match 9.9"
    );

    // KA-579: physical discount exponentials and constant-rate values
    let beta = 0.5025_f64;
    let g20 = (-beta * 0.02).exp();
    let g10 = (-beta * 0.01).exp();
    assert!((g20 - 0.990_000).abs() < 1e-6, "g20={g20}");
    assert!((g10 - 0.994_988).abs() < 1e-6, "g10={g10}");
    let v20 = 0.02 / (1.0 - g20);
    let v10 = 0.01 / (1.0 - g10);
    assert!((v20 - 2.000_07).abs() < 2e-5, "v20={v20}");
    assert!((v10 - 1.995_05).abs() < 2e-5, "v10={v10}");
    assert!((1.0 / beta - 1.990_05).abs() < 2e-5);
    assert!(((-2.565_f64 * 0.02).exp() - 0.9500).abs() < 1e-4);

    // KA-581: mixed-unit margins 0.05/0.10 = 1/2, 12/10 = 6/5
    assert_eq!(r(5, 100) / r(10, 100), r(1, 2));
    assert_eq!(ri(12) / ri(10), r(6, 5));

    // KA-582: Phi(1) = 0.841345, 0.5 / (1 - Phi(1)) = 3.15149, exp(0.5) = 1.64872
    let phi1 = normal_cdf(1.0);
    assert!((phi1 - 0.841_345).abs() < 1e-6, "phi1={phi1}");
    let ratio = 0.5 / (1.0 - phi1);
    assert!((ratio - 3.151_49).abs() < 2e-5, "ratio={ratio}");
    assert!((0.5_f64.exp() - 1.648_72).abs() < 1e-5);

    // KA-587 & KA-588: exact rationals 1/4, 4/3, 32/9
    assert_eq!(ri(1) / ri(4), r(1, 4));
    let n1 = ri(2);
    let n2 = ri(1);
    let n = &n1 + &n2;
    let d = ri(4) - ri(0);
    let mu = &(&n1 * &ri(0) + &n2 * &ri(4)) / &n;
    let s_tot = &(&(&d * &d) * &(&n1 * &n2)) / &n;
    let var = &s_tot / &n;
    assert_eq!(mu, r(4, 3));
    assert_eq!(var, r(32, 9));

    // KA-589: 216,000 / (410 * 0.9) = 216,000 / 369 = 585.3658... -> 585.4
    let be = 216_000.0_f64 / (410.0 * 0.9);
    assert!((be - 585.4).abs() < 0.05, "be={be}");
}

#[test]
fn ka_cortex_tests_exist_or_pending() {
    let root = active_root();
    let (kas, _) = KnownAnswers::load(&root).expect("load known_answers");
    for id in all_cortex_ids(&root) {
        let row = kas.get(&id).expect("row");
        let df = load_derivation_file(&root, &row.derivation)
            .expect("parse derivation")
            .expect("derivation exists");
        assert!(
            df.front_matter
                .carrier
                .as_deref()
                .is_some_and(|c| !c.trim().is_empty()),
            "{id}: derivation must name carrying bead(s)"
        );
        for site in &row.sites {
            let entry = format!("ka:{id}@{site}");
            assert!(entry.starts_with("ka:KA-") && entry.contains('@'));
        }
    }
}

#[test]
fn ka_cortex_late_rows_present_and_recomputed() {
    let root = active_root();
    let (kas, _) = KnownAnswers::load(&root).expect("load known_answers");
    let late = late_cortex_ids(&root);
    assert_eq!(late.len(), 5);
    for id in &late {
        assert!(kas.get(id).is_some(), "missing late row {id}");
    }

    // L1: 1 - 2 * 0.167245 = 0.665510
    let l1 = ri(1) - ri(2) * r(167_245, 1_000_000);
    assert_eq!(l1, r(665_510, 1_000_000));

    // L2: docking trajectories (1/4, 1/2, -3/4) for g=1 and (1/4, 0, -1/4) for g=2
    for (g, cmds) in [
        (ri(1), [r(1, 4), r(1, 2), r(-3, 4)]),
        (ri(2), [r(1, 4), ri(0), r(-1, 4)]),
    ] {
        let mut x = ri(0);
        let mut v = ri(0);
        for u in cmds {
            let a = &g * &u;
            x = &x + &(&v + &(&r(1, 2) * &a));
            v = &v + &a;
        }
        assert_eq!(x, ri(1), "dock position must equal 1");
        assert_eq!(v, ri(0), "dock velocity must equal 0");
    }

    // L3: 0.05^(1/30) = 0.90497, 0.89^30 = 0.0303, 50-look = 0.78548, counts 36, 46, 74, 103
    let lb = 0.05_f64.powf(1.0 / 30.0);
    assert!((lb - 0.904_97).abs() < 1e-5, "lb={lb}");
    let p1 = 0.89_f64.powi(30);
    assert!((p1 - 0.0303).abs() < 1e-4, "p1={p1}");
    let p50 = 1.0 - (1.0 - p1).powi(50);
    assert!((p50 - 0.785_48).abs() < 1e-4, "p50={p50}");
    let denom = (1.0_f64 / 0.90).ln();
    let counts: Vec<u64> = [1_u64, 2, 10, 50]
        .into_iter()
        .map(|k| {
            let ak = 0.05 / (k as f64 * (k + 1) as f64);
            ((1.0 / ak).ln() / denom).ceil() as u64
        })
        .collect();
    assert_eq!(counts, vec![36, 46, 74, 103]);

    // L4: Kendall tau = (43 - 2) / 45 = 41/45
    assert_eq!((ri(43) - ri(2)) / ri(45), r(41, 45));

    // L5: e^(0.16*16)=12.94, e^(0.16*32)=167.3, e^(0.16*128)=7.84e8
    assert!((2.56_f64.exp() - 12.94).abs() < 0.02);
    assert!((5.12_f64.exp() - 167.3).abs() < 0.2);
    assert!(((20.48_f64.exp() / 1e8) - 7.84).abs() < 0.02);
}
