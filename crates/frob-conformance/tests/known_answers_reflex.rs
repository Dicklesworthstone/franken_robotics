#![deny(unsafe_code)]

//! Reflex known-answer registry unit tests (`N22-KA`, Appendix M.21, §22.3–§22.16,
//! `KA-553..=KA-575`).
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
use frob_conformance::control_runner::history::CONTROL_HISTORY_PATH;
use frob_conformance::controls::CONTROLS_PATH;
use frob_conformance::counterexamples::{
    CERTIFIERS_PATH, RISKS_PATH, RULE_GATES_PATH, SAFETY_CATALOGUE_PATH, SEED_FINDINGS_PATH,
    SEED_MAP_PATH, seed_tree,
};
use frob_conformance::gates_v0::{GATES_PATH, GateRegistry};
use frob_conformance::known_answers::{
    Eligibility, ValidationOptions, is_no_stated_control, load_and_validate, load_derivation_file,
    scan_second_files, validate_ids_and_history,
};
use frob_conformance::pilots::load_register as load_pilots;
use frob_core::testkit::registry::{
    COUNTEREXAMPLES_PATH, KNOWN_ANSWERS_PATH, KnownAnswers, RELATIONS_PATH, Tolerance,
};

const NO_CONTROL_REFLEX_IDS: [&str; 4] = ["KA-559", "KA-561", "KA-567", "KA-569"];
const TO_SET_REFLEX_IDS: [&str; 2] = ["KA-562", "KA-563"];
const REUSED_OTHER_ROWS: [&str; 9] = [
    "KA-072", "KA-073", "KA-092", "KA-093", "KA-094", "KA-095", "KA-096", "KA-097", "KA-768",
];

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn active_root() -> PathBuf {
    for var in ["FROB_N22_KA_ROOT", "FROB_CONFORMANCE_ROOT"] {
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
        .join("frob-n22-ka")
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

#[test]
fn ka_reflex_registry_has_23_rows_553_to_575() {
    let root = active_root();
    assert!(
        scan_second_files(&root).is_ok(),
        "no second known-answer file (e.g. reflex.toml) may exist"
    );
    let opts = ValidationOptions::for_root(&root);
    let (_, rep) = load_and_validate(&root, &opts).expect("N38a-12 loader accepts known_answers");
    let (kas, exists) = KnownAnswers::load(&root).expect("load known_answers");
    assert!(exists);

    let nums: Vec<u64> = kas
        .all()
        .iter()
        .filter_map(|r| r.id.strip_prefix("KA-").and_then(|s| s.parse::<u64>().ok()))
        .filter(|&n| (553..=575).contains(&n))
        .collect();
    assert_eq!(nums, (553..=575).collect::<Vec<_>>());

    let no_ctrl: BTreeSet<&str> = NO_CONTROL_REFLEX_IDS.into_iter().collect();
    let to_set: BTreeSet<&str> = TO_SET_REFLEX_IDS.into_iter().collect();
    for n in 553..=575 {
        let id = format!("KA-{n}");
        let row = kas.get(&id).expect("Reflex row");
        let rr = rep.rows.iter().find(|r| r.id == id).expect("row report");
        if no_ctrl.contains(id.as_str()) {
            assert!(is_no_stated_control(&row.control));
            assert!(rr.states.contains(&Eligibility::ObligationControl));
        } else if to_set.contains(id.as_str()) {
            assert_eq!(row.tolerance, Tolerance::ToSet);
            assert!(rr.states.contains(&Eligibility::ObligationTolerance));
        } else {
            assert_eq!(
                rr.eligibility,
                Eligibility::Eligible,
                "{id}: expected eligible (states={:?})",
                rr.states
            );
        }
    }

    // Reused rows of other chapters resolve without duplication.
    for rid in REUSED_OTHER_ROWS {
        assert!(kas.get(rid).is_some(), "reused row {rid} must exist");
    }

    // KA-568 records outward-rounding note (0.25114 J printed 0.25 J).
    let ka568 = kas.get("KA-568").expect("KA-568");
    assert!(ka568.case.contains("0.25114"));
}

#[test]
fn ka_reflex_loader_rejects_duplicate_and_incomplete() {
    let root = active_root();
    let (kas, _) = KnownAnswers::load(&root).expect("load known_answers");

    // 1. Duplicate KA-556 fails validate_ids_and_history.
    let mut dup_rows = kas.all().to_vec();
    dup_rows.push(kas.get("KA-556").expect("KA-556").clone());
    let dup_err = validate_ids_and_history(None, &dup_rows, KNOWN_ANSWERS_PATH, false)
        .expect_err("duplicate KA-556 must fail");
    assert!(
        dup_err.to_string().contains("KA-556"),
        "error must name KA-556: {dup_err}"
    );

    // 2. KA-560 without truth fails parser.
    let raw_missing_truth = "schema = \"frob.gauntlet.known-answers/1\"\n\n\
        [[ka]]\n\
        id = \"KA-560\"\n\
        section = \"§22.9\"\n\
        owner = \"GATE-GAIT-01\"\n\
        fixture = \"reflex-ka-560\"\n\
        same_as = \"\"\n\
        case = \"rimless wheel\"\n\
        tolerance = { kind = \"rel\", value = \"1e-6\" }\n\
        tier = \"G1\"\n\
        sites = [\"referee\"]\n\
        control = { text = \"uphill\", nc = [] }\n\
        derivation = \"docs/derivations/reflex-ka-560-rimless-wheel.md\"\n\
        label = \"DESIGN\"\n\
        due = \"M4\"\n\
        printed = \"\"\n\
        slug = \"\"\n";
    let mt_err = KnownAnswers::parse_bytes(raw_missing_truth.as_bytes(), KNOWN_ANSWERS_PATH)
        .expect_err("missing truth must fail");
    assert!(mt_err.to_string().contains("KA-560") || mt_err.to_string().contains("truth"));

    // 3. KA-571 with its stated control removed fails chapter check.
    let mut stripped = kas.get("KA-571").expect("KA-571").clone();
    stripped.control.text = "none stated".to_owned();
    assert!(
        !NO_CONTROL_REFLEX_IDS.contains(&stripped.id.as_str())
            && is_no_stated_control(&stripped.control),
        "KA-571 missing stated control must be caught by chapter check"
    );

    // 4. Second file registry/known_answers/reflex.toml fails ka-second-file.
    let scratch = scratch_dir("second-file");
    stage_registry_tree(&root, &scratch);
    let bad = scratch.join("crates/frob-conformance/registry/known_answers/reflex.toml");
    fs::create_dir_all(bad.parent().expect("parent")).expect("mkdir");
    fs::write(&bad, "schema = \"frob.gauntlet.known-answers/1\"\n").expect("write reflex.toml");
    assert!(scan_second_files(&scratch).is_err());
}

#[test]
fn ka_reflex_negative_controls_registered() {
    let root = active_root();
    let scratch = scratch_dir("reflex-seed");
    stage_registry_tree(&root, &scratch);
    let pilots = load_pilots(&scratch).ok();
    let _first = seed_tree(&scratch, pilots.as_ref()).expect("first seed_tree");
    let second = seed_tree(&scratch, pilots.as_ref()).expect("second seed_tree");
    assert!(second.is_noop(), "second seeding must be a no-op");

    let (seeded_kas, _) = KnownAnswers::load(&scratch).expect("load seeded known_answers");
    let gates = GateRegistry::load(&scratch).expect("load gates");
    let no_ctrl: BTreeSet<&str> = NO_CONTROL_REFLEX_IDS.into_iter().collect();
    for n in 553..=575 {
        let id = format!("KA-{n}");
        let row = seeded_kas.get(&id).expect("row");
        assert!(
            gates.is_control_target(&row.owner),
            "{id}: unknown gate `{}`",
            row.owner
        );
        if no_ctrl.contains(id.as_str()) {
            assert!(is_no_stated_control(&row.control));
        } else {
            assert!(!is_no_stated_control(&row.control));
            assert!(
                !row.control.nc.is_empty(),
                "{id}: stated control must register into control.nc"
            );
        }
    }
}

#[test]
fn ka_reflex_derived_values() {
    let root = active_root();
    let (kas, _) = KnownAnswers::load(&root).expect("load known_answers");

    // KA-556: friction dual certificate y = (1/2, -1), b = (50, 30) -> y^T b = -5
    assert_eq!(r(1, 2) * ri(50) + ri(-1) * ri(30), ri(-5));

    // KA-558: exact sampling cost counts
    assert_eq!(2048_u64 * 16 * 2, 65_536);
    assert_eq!(2048_u64 * 25 * 4, 204_800);
    assert_eq!(30_u64 * 450 * 3, 40_500);

    // KA-559: ceil(ln(0.05) / ln(0.99)) == 299
    let n_ep = (0.05_f64.ln() / 0.99_f64.ln()).ceil() as u64;
    assert_eq!(n_ep, 299);
    assert!(0.99_f64.powi(298) > 0.05 && 0.99_f64.powi(299) <= 0.05);

    // KA-560: rimless wheel (8 spokes, l=0.5 m, gamma=4 deg, g=9.81)
    let alpha = std::f64::consts::PI / 8.0;
    let gamma = 4.0_f64.to_radians();
    let g = 9.81_f64;
    let l = 0.5_f64;
    let c2 = (2.0 * alpha).cos().powi(2);
    assert!((c2 - 0.5).abs() < 1e-12);
    let b = (4.0 * g / l) * alpha.sin() * gamma.sin();
    let w2 = c2 * b / (1.0 - c2);
    assert!((b - 2.094_996).abs() / 2.094_996 < 1e-6, "b={b}");
    assert!((w2 - 2.094_996).abs() / 2.094_996 < 1e-6, "w2={w2}");
    assert!((w2.sqrt() - 1.447_410).abs() / 1.447_410 < 1e-6);
    assert!(((w2 + b).sqrt() - 2.046_947).abs() / 2.046_947 < 1e-6);
    let dw2_dg = (c2 / (1.0 - c2)) * (4.0 * g / l) * alpha.sin() * gamma.cos();
    assert!((dw2_dg - 29.959_84).abs() / 29.959_84 < 1e-6);
    assert!((-w2 / l - (-4.189_992)).abs() / 4.189_992 < 1e-6);
    let c2_six = (2.0 * std::f64::consts::PI / 6.0).cos().powi(2);
    assert!((c2_six - 0.25).abs() < 1e-12);
    let b_fix7 = (4.0 * g / 1.0) * alpha.sin() * 0.08_f64.sin();
    assert!(
        (b_fix7 - 1.200_04).abs() / 1.200_04 < 1e-5,
        "b_fix7={b_fix7}"
    );

    // KA-562: e^-1 and e^+1
    assert!(((-1.0_f64).exp() - 0.367_879_4).abs() < 1e-6);
    #[expect(clippy::approx_constant, reason = "pins KA-562's printed decimal of e")]
    let printed_e = 2.718_281_8;
    assert!((1.0_f64.exp() - printed_e).abs() < 1e-6);

    // KA-563: bar exact rationals for beta = 1/3
    let beta = r(1, 3);
    let one_plus = ri(1) + beta.clone();
    let one_minus = ri(1) - beta.clone();
    let v_leave = &(ri(2) * beta.clone() * one_minus.clone()) / &(&one_plus * &one_plus);
    assert_eq!(v_leave, r(1, 4));
    assert_eq!(&v_leave * &v_leave, r(1, 16));
    assert_eq!(one_minus / ri(2), r(1, 3));
    assert!((2.0_f64.sqrt() / 4.0 - 0.353_553).abs() < 1e-6);

    // KA-565: 2.5 / 0.3 = 25/3 exact
    assert_eq!(r(25, 10) / r(3, 10), r(25, 3));
    assert_eq!(
        kas.get("KA-565")
            .expect("KA-565")
            .truth
            .value
            .as_str()
            .unwrap_or("")
            .trim(),
        "25/3",
        "KA-565 stored truth must remain 25/3"
    );

    // KA-568: exact decimal drop-stop card (0.64 + 0.50 + 0.25 + 0.10 = 1.49; (2.00 - 0.99)/20 = 0.0505)
    assert_eq!(
        r(64, 100) + r(50, 100) + r(25, 100) + r(10, 100),
        r(149, 100)
    );
    assert_eq!((r(200, 100) - r(99, 100)) / ri(20), r(505, 10_000));
    assert_eq!((r(200, 100) - r(109, 100)) / ri(20), r(455, 10_000));

    // KA-569: 50^2 * (5e-5) / 0.05^2 = 50 kg
    assert_eq!(ri(2500) * r(5, 100_000) / r(25, 10_000), ri(50));

    // KA-571: breakpoint lambda = 1/2 -> u = (1, 1/2), u_1 + u_2 = 3/2
    let u1 = ri(1);
    let u2 = r(1, 2);
    assert_eq!(u1 + u2, r(3, 2));
}

#[test]
fn ka_reflex_tests_exist_or_pending() {
    let root = active_root();
    let (kas, _) = KnownAnswers::load(&root).expect("load known_answers");
    for n in 553..=575 {
        let id = format!("KA-{n}");
        let row = kas.get(&id).expect("row");
        let df = load_derivation_file(&root, &row.derivation)
            .expect("parse derivation")
            .expect("derivation exists");
        assert!(
            df.front_matter.serves_row(row),
            "{id}: derivation `{}` omits {id}",
            row.derivation
        );
        assert!(
            df.front_matter
                .carrier
                .as_deref()
                .is_some_and(|c| !c.trim().is_empty()),
            "{id}: derivation must list carrying bead(s)"
        );
    }
}
