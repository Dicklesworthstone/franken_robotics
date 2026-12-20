#![deny(unsafe_code)]

//! Reflex known-answer registry unit tests (`N22-KA`, Appendix M.21, §22.3–§22.16,
//! `KA-553..=KA-575`).
//!
//! Operates strictly on real workspace registries and isolated scratch copies (zero mocks,
//! zero `unsafe`, D0 deterministic, never mutates committed files, never deletes files).

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::io::Write as _;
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
    Eligibility, ValidationOptions, format_registry_toml, is_no_stated_control, load_and_validate,
    load_derivation_file, scan_second_files, validate_ids_and_history, validate_rows,
};
use frob_conformance::pilots::load_register as load_pilots;
use frob_core::testkit::registry::{
    COUNTEREXAMPLES_PATH, Controls, KNOWN_ANSWERS_PATH, KnownAnswers, RELATIONS_PATH, Row,
    Tolerance,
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

fn check_control(row: &Row) -> Result<(), String> {
    let absent = NO_CONTROL_REFLEX_IDS.contains(&row.id.as_str());
    if is_no_stated_control(&row.control) != absent || (absent && !row.control.nc.is_empty()) {
        return Err(format!("{}: unexpected control status", row.id));
    }
    // Check the substance before seeding. Swapping two cells otherwise produces two
    // perfectly consistent links, each protecting the other row's mechanism.
    let marker = match row.id.as_str() {
        "KA-556" => "outside dual cone",
        "KA-571" => "outside box",
        _ => return Ok(()),
    };
    if !row.control.text.contains(marker) {
        return Err(format!("{}: expected control for {marker}", row.id));
    }
    Ok(())
}

#[test]
fn ka_reflex_registry_has_23_rows_553_to_575() {
    let root = active_root();
    assert!(
        scan_second_files(&root).is_ok(),
        "no second known-answer file (e.g. reflex.toml) may exist"
    );
    let opts = ValidationOptions::for_root(&root);
    let (kas, rep) = load_and_validate(&root, &opts).expect("N38a-12 loader accepts known_answers");
    let encoded = format_registry_toml(kas.all());
    let decoded = KnownAnswers::parse_str(&encoded, KNOWN_ANSWERS_PATH).expect("reload registry");

    let nums: Vec<u64> = kas
        .all()
        .iter()
        .filter_map(|r| r.id.strip_prefix("KA-").and_then(|s| s.parse::<u64>().ok()))
        .filter(|&n| (553..=575).contains(&n))
        .collect();
    assert_eq!(nums, (553..=575).collect::<Vec<_>>());

    for n in 553..=575 {
        let id = format!("KA-{n}");
        let row = kas.get(&id).expect("Reflex row");
        assert!(
            row.eq_values(decoded.get(&id).expect("round-trip row")),
            "{id}"
        );
        check_control(row).expect("chapter control");
        let rr = rep.row(&id).expect("row report");
        let to_set = TO_SET_REFLEX_IDS.contains(&id.as_str());
        assert_eq!(row.tolerance == Tolerance::ToSet, to_set, "{id}");
        assert_eq!(
            rr.has_state(&Eligibility::ObligationTolerance),
            to_set,
            "{id}"
        );
        // The source catalogue can precede the seed pass. A description alone
        // must never count as a registered control.
        assert_eq!(
            rr.has_state(&Eligibility::ObligationControl),
            row.control.nc.is_empty(),
            "{id}"
        );
        assert_eq!(
            rr.is_eligible(),
            !to_set && !row.control.nc.is_empty(),
            "{id}"
        );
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
    assert!(
        mt_err.to_string().contains("KA-560") && mt_err.to_string().contains("truth"),
        "{mt_err}"
    );

    // 3. KA-571 with its stated control removed fails chapter check.
    let mut stripped = kas.get("KA-571").expect("KA-571").clone();
    stripped.control.text = "none stated".to_owned();
    let missing = check_control(&stripped).expect_err("removed shield control");
    assert!(missing.contains("KA-571"), "{missing}");
    stripped.control = kas.get("KA-556").unwrap().control.clone();
    assert!(check_control(&stripped).is_err(), "swapped shield control");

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
    let pilots = load_pilots(&root).expect("load pilot register");
    seed_tree(&scratch, Some(&pilots)).expect("first seed_tree");
    let second = seed_tree(&scratch, Some(&pilots)).expect("second seed_tree");
    assert!(second.is_noop(), "second seeding must be a no-op");

    let (seeded_kas, _) = KnownAnswers::load(&scratch).expect("load seeded known_answers");
    let (controls, _) = Controls::load(&scratch).expect("seeded controls");
    // Use the original derivations (and pilot receipts), with the scratch links.
    let mut opts = ValidationOptions::for_root(&root);
    opts.controls = Some(&controls);
    let report = validate_rows(seeded_kas.all(), &opts).expect("validate seeded answers");
    let gates = GateRegistry::load(&scratch).expect("load gates");
    let mut linked = BTreeSet::new();
    let mut eligible = 0;
    for n in 553..=575 {
        let id = format!("KA-{n}");
        let row = seeded_kas.get(&id).expect("row");
        assert!(
            gates.is_control_target(&row.owner),
            "{id}: unknown gate `{}`",
            row.owner
        );
        check_control(row).expect("seeded chapter control");
        let rr = report.row(&id).expect("seeded row report");
        if NO_CONTROL_REFLEX_IDS.contains(&id.as_str()) {
            assert!(rr.has_state(&Eligibility::ObligationControl), "{id}");
            continue;
        }
        assert!(!row.control.nc.is_empty(), "{id}: no registered control");
        assert_eq!(
            rr.is_eligible(),
            !TO_SET_REFLEX_IDS.contains(&id.as_str()),
            "{id}: {:?}",
            rr.states
        );
        eligible += usize::from(rr.is_eligible());
        for nc in &row.control.nc {
            let ctrl = controls
                .get(nc)
                .unwrap_or_else(|| panic!("{id}: missing {nc}"));
            assert_eq!(ctrl.seed, id, "{nc}");
            assert!(
                ctrl.gate.contains(&row.owner),
                "{id}: {nc} gates {:?}",
                ctrl.gate
            );
            assert!(linked.insert(nc), "{id}: duplicate {nc}");
        }
    }
    assert_eq!(linked.len(), 19);
    assert_eq!(eligible, 17);
}

#[test]
fn ka_reflex_derived_values() {
    let root = active_root();
    let (kas, _) = KnownAnswers::load(&root).expect("load known_answers");
    let truth = |id: &str| {
        kas.get(id)
            .and_then(|row| row.truth.value.as_str())
            .unwrap_or_else(|| panic!("{id}: missing string truth"))
    };
    for n in 553..=575 {
        let id = format!("KA-{n}");
        let row = kas.get(&id).expect("Reflex row");
        let doc = fs::read_to_string(root.join(&row.derivation)).expect("read derivation");
        let printed = doc
            .lines()
            .find_map(|line| line.strip_prefix("- **Truth:** "));
        assert_eq!(printed, Some(truth(&id)), "{id}: derivation differs");
    }
    assert_eq!(truth("KA-554"), (ri(2) - ri(1)).to_string());

    // KA-556: friction dual certificate y = (1/2, -1), b = (50, 30) -> y^T b = -5
    let edge = r(1, 2) * ri(-1).abs();
    assert_eq!(edge, r(1, 2));
    assert!(r(49, 100) < edge);
    let dual = edge * ri(50) + ri(-1) * ri(30);
    assert_eq!(dual, ri(-5));
    assert!(truth("KA-556").contains(&format!("= {dual} N < 0")));

    // KA-558: exact sampling cost counts
    let ticks = [2048_u64 * 16 * 2, 2048 * 25 * 4, 30 * 450 * 3];
    assert_eq!(ticks, [65_536, 204_800, 40_500]);
    let (costs, episodes) = truth("KA-558").split_once(" (episode: ").unwrap();
    let stored: Vec<u64> = costs
        .split("; ")
        .map(|s| {
            s.split_once(" = ")
                .unwrap()
                .1
                .replace(',', "")
                .parse()
                .unwrap()
        })
        .collect();
    assert_eq!(stored, ticks);
    let per_episode: Vec<f64> = episodes
        .strip_suffix(')')
        .unwrap()
        .split(", ")
        .map(|s| s.parse().unwrap())
        .collect();
    assert_eq!(per_episode, ticks.map(|cost| (cost * 20 * 50) as f64));

    // KA-559: ceil(ln(0.05) / ln(0.99)) == 299
    let n_ep = (0.05_f64.ln() / 0.99_f64.ln()).ceil() as u64;
    assert_eq!(n_ep, 299);
    assert_eq!(truth("KA-559"), n_ep.to_string());
    let previous = r(99, 100).powu(298);
    assert!(previous > r(1, 20) && previous * r(99, 100) <= r(1, 20));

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
        (b_fix7 - 1.200_04).abs() / 1.200_04 < 1e-6,
        "b_fix7={b_fix7}"
    );
    let wheel = format!(
        "c^2={c2:.1}, b=omega*^2={w2:.6}, omega*={:.6}, pre={:.6}, d/dgamma={dw2_dg:.5}, d/dl={:.6}; 6-spoke c^2={c2_six:.2}; l=1m gamma=0.08rad: {b_fix7:.5})",
        w2.sqrt(),
        (w2 + b).sqrt(),
        -w2 / l
    );
    assert!(truth("KA-560").ends_with(&wheel), "{wheel}");

    // KA-562: e^-1 and e^+1
    assert!(((-1.0_f64).exp() - 0.367_879_4).abs() < 1e-6);
    #[expect(clippy::approx_constant, reason = "pins KA-562's printed decimal of e")]
    let printed_e = 2.718_281_8;
    assert!((1.0_f64.exp() - printed_e).abs() < 1e-6);
    assert!(truth("KA-562").contains(&format!("({:.7} at T=1)", (-1.0_f64).exp())));
    assert!(truth("KA-562").contains(&format!("= {:.7} > 1", 1.0_f64.exp())));

    // KA-563: bar exact rationals for beta = 1/3
    let beta = r(1, 3);
    let one_plus = ri(1) + beta.clone();
    let one_minus = ri(1) - beta.clone();
    let first = ri(2) / one_plus.clone();
    let approach = ri(2) * beta.clone() / one_plus.clone();
    assert_eq!(first, r(3, 2));
    assert_eq!(approach, r(1, 2));
    assert_eq!(first * approach, r(3, 4));
    let v_leave = &(ri(2) * beta.clone() * one_minus.clone()) / &(&one_plus * &one_plus);
    assert_eq!(v_leave, r(1, 4));
    assert_eq!(&v_leave * &v_leave, r(1, 16));
    assert_eq!(one_minus / ri(2), r(1, 3));
    assert!(truth("KA-563").contains("first leaves at v/4 (beta=1/3) retaining 1/16 KE"));
    assert!((2.0_f64.sqrt() / 4.0 - 0.353_553).abs() < 1e-6);

    // KA-565: 2.5 / 0.3 = 25/3 exact
    let support = r(25, 10) / r(3, 10);
    assert_eq!(support, r(25, 3));
    assert_eq!(truth("KA-565"), support.to_string(), "KA-565 stored truth");

    // KA-568: exact decimal drop-stop card (0.64 + 0.50 + 0.25 + 0.10 = 1.49; (2.00 - 0.99)/20 = 0.0505)
    assert_eq!(
        r(64, 100) + r(50, 100) + r(25, 100) + r(10, 100),
        r(149, 100)
    );
    assert_eq!((r(200, 100) - r(99, 100)) / ri(20), r(505, 10_000));
    assert_eq!((r(200, 100) - r(109, 100)) / ri(20), r(455, 10_000));
    let gravity = ri(8) * r(981, 100) * r(40, 1000) * r(8, 100);
    assert!(r(25113, 100000) < gravity && gravity <= r(25114, 100000));
    assert!(truth("KA-568").contains("gravity 0.25 J (0.25114 J outward)"));
    assert!(truth("KA-568").contains("total 1.49 J <= 2.00 J; max cutoff delay 50.5 ms (45.5 ms"));

    // KA-569: 50^2 * (5e-5) / 0.05^2 = 50 kg
    let mass = ri(2500) * r(5, 100_000) / r(25, 10_000);
    assert_eq!(mass, ri(50));
    assert_eq!(truth("KA-569"), mass.to_string());

    // KA-571: breakpoint lambda = 1/2 -> u = (1, 1/2), u_1 + u_2 = 3/2
    let u1 = ri(1);
    let u2 = r(3, 2) - u1;
    assert_eq!(u2, r(1, 2));
    assert!(truth("KA-571").ends_with(&format!("lambda = {0}, u = (1, {0})", u2.to_f64())));
}

// Reflex bindings use crate::integration_target[::module]::test. Resolve
// them against the integration source without compiling another crate.
fn test_exists(root: &Path, name: &str) -> bool {
    let parts = name.split("::").collect::<Vec<_>>();
    if parts.iter().any(|p| {
        p.is_empty()
            || !p
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    }) {
        return false;
    }
    let [krate, target, modules @ .., test] = parts.as_slice() else {
        return false;
    };
    let mut path = root.join("crates").join(krate).join("tests").join(target);
    for module in modules {
        let Ok(src) = fs::read_to_string(path.with_extension("rs")) else {
            return false;
        };
        if !src
            .lines()
            .any(|line| line.trim() == format!("mod {module};"))
        {
            return false;
        }
        path.push(module);
    }
    let needle = format!("fn {test}(");
    fs::read_to_string(path.with_extension("rs")).is_ok_and(|src| {
        let mut lines = src.lines().map(str::trim);
        while let Some(line) = lines.next() {
            if line == "#[test]" && lines.next().is_some_and(|s| s.starts_with(&needle)) {
                return true;
            }
        }
        false
    })
}

#[test]
fn ka_reflex_tests_exist_or_pending() {
    let root = active_root();
    let (kas, _) = KnownAnswers::load(&root).expect("load known_answers");
    let mut pending = Vec::new();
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
        let meta = &df.front_matter;
        let carriers = meta.carrier.as_deref().expect("carrier");
        assert!(!carriers.trim().is_empty(), "{id}: empty carrier");
        if let Some(key) = &meta.pending {
            assert!(
                !key.is_empty() && carriers.split(',').any(|c| c.trim() == key),
                "{id}: pending on unrelated {key}"
            );
            pending.push((id.clone(), key.clone()));
        } else {
            assert!(!meta.tests.is_empty(), "{id}: no test or pending bead");
        }
        for test in &meta.tests {
            assert!(test_exists(&root, test), "{id}: unresolved test {test}");
        }
    }
    writeln!(
        std::io::stderr(),
        "Reflex pending carriers: {}/23 {pending:?}",
        pending.len()
    )
    .unwrap();
}
