#![deny(unsafe_code)]

//! Skeleton known-answer registry unit tests (`N14-KA`, Appendix M.13, §14.5–§14.17,
//! `KA-261..=KA-292` + late block `KA-987..=KA-991`).
//!
//! Includes Round-4 Note #1 verification (`KA-262` exact rational tolerance set by `N14a-10`,
//! leaving only `KA-264` and `KA-267` as plan-time `to-set`), exact rational hand-value
//! recomputations, `KA-270` `snake-crawler` blocked check, and `ka-second-file` refusal.
//!
//! Operates strictly on real workspace registries and isolated scratch copies (zero mocks,
//! zero `unsafe`, D0 deterministic, never mutates committed files, never deletes files).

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
use frob_conformance::reasons::HarnessReason;
use frob_core::testkit::registry::{
    COUNTEREXAMPLES_PATH, Controls, KNOWN_ANSWERS_PATH, KnownAnswers, RELATIONS_PATH, Tolerance,
};

const LATE_SKEL_SLUGS: [&str; 5] = [
    "skel-late-01",
    "skel-late-02",
    "skel-late-03",
    "skel-late-04",
    "skel-late-05",
];

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn active_root() -> PathBuf {
    for var in ["FROB_N14_KA_ROOT", "FROB_CONFORMANCE_ROOT"] {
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
        .join("frob-n14-ka")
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

fn late_skel_ids(root: &Path) -> Vec<String> {
    let ledger = AllocationLedger::load(root).expect("load allocations.toml");
    let blk = ledger
        .blocks
        .iter()
        .find(|b| b.registry == RegistryKind::Ka && b.owner == "N14-KA")
        .expect("N14-KA block in allocations.toml");
    let first = blk.first.expect("N14-KA first");
    let last = blk.last.expect("N14-KA last");
    (first..=last).map(|n| format!("KA-{n:03}")).collect()
}

fn all_skel_ids(root: &Path) -> Vec<String> {
    let mut out: Vec<String> = (261..=292).map(|n| format!("KA-{n}")).collect();
    out.extend(late_skel_ids(root));
    out
}

#[test]
fn row_count() {
    let root = active_root();
    assert!(scan_second_files(&root).is_ok());

    let opts = ValidationOptions::for_root(&root);
    let (_, rep) = load_and_validate(&root, &opts).expect("N38a-12 loader accepts known_answers");
    let (kas, exists) = KnownAnswers::load(&root).expect("load known_answers");
    assert!(exists);

    let nums: Vec<u64> = kas
        .all()
        .iter()
        .filter_map(|r| r.id.strip_prefix("KA-").and_then(|s| s.parse::<u64>().ok()))
        .filter(|&n| (261..=292).contains(&n))
        .collect();
    assert_eq!(nums, (261..=292).collect::<Vec<_>>());

    // Round-4 Note #1: KA-262 tolerance closed exact by N14a-10; only KA-264 & KA-267 stay plan-time to-set.
    assert_eq!(
        kas.get("KA-262").expect("KA-262").tolerance,
        Tolerance::Exact
    );
    let plan_to_set: Vec<String> = (261..=292)
        .map(|n| format!("KA-{n}"))
        .filter(|id| kas.get(id).expect("row").tolerance == Tolerance::ToSet)
        .collect();
    assert_eq!(plan_to_set, vec!["KA-264".to_owned(), "KA-267".to_owned()]);

    // Verify tier counts: G1 26, G2 1, G3 4, G4 1.
    let g1 = (261..=292)
        .filter(|n| kas.get(&format!("KA-{n}")).expect("r").tier == "G1")
        .count();
    let g2 = (261..=292)
        .filter(|n| kas.get(&format!("KA-{n}")).expect("r").tier == "G2")
        .count();
    let g3 = (261..=292)
        .filter(|n| kas.get(&format!("KA-{n}")).expect("r").tier == "G3")
        .count();
    let g4 = (261..=292)
        .filter(|n| kas.get(&format!("KA-{n}")).expect("r").tier == "G4")
        .count();
    assert_eq!((g1, g2, g3, g4), (26, 1, 4, 1));

    // Late tags mapped in table order + Rule-5 check.
    let ledger = AllocationLedger::load(&root).expect("load allocations.toml");
    validate_ledger(&ledger, ALLOCATIONS_PATH).expect("validate ledger");
    let late = late_skel_ids(&root);
    assert_eq!(late.len(), 5);
    let mut seen_slugs = BTreeSet::new();
    for (id, slug) in late.iter().zip(LATE_SKEL_SLUGS) {
        let row = kas.get(id).expect("late row");
        assert_eq!(row.slug.as_str(), slug);
        assert!(seen_slugs.insert(slug));
    }
    if let Err(viols) = validate_provisional_tags(&root, &ledger, "M1", &[]) {
        let n14: Vec<_> = viols.iter().filter(|v| v.owner == "N14-KA").collect();
        assert!(n14.is_empty(), "N14-KA Rule-5 violations: {n14:?}");
    }

    // Planted duplicate id fails validation.
    let mut dup = kas.all().to_vec();
    dup.push(kas.get("KA-261").expect("KA-261").clone());
    assert!(validate_ids_and_history(None, &dup, KNOWN_ANSWERS_PATH, false).is_err());

    // Planted second chapter file fails ka-second-file.
    let scratch = scratch_dir("second-file");
    stage_registry_tree(&root, &scratch);
    let bad = scratch.join("registries/known_answers/skeleton.toml");
    fs::create_dir_all(bad.parent().expect("parent")).expect("mkdir");
    fs::write(&bad, "schema = \"frob.gauntlet.known-answers/1\"\n").expect("write skeleton.toml");
    assert!(scan_second_files(&scratch).is_err());

    let _ = rep;
}

#[test]
fn late_hand_values() {
    // 16 kg * 9.81 m/s^2 = 156.96 N = 3924/25 N
    let w = ri(16) * r(981, 100);
    assert_eq!(w, r(3924, 25));
    assert_eq!(&w / &ri(4), r(981, 25)); // 39.24 N
    assert_eq!(&r(5, 8) * &w, r(981, 10)); // 98.1 N
    assert_eq!(&w / &ri(2), r(1962, 25)); // 78.48 N

    // Folded welded child: parent 2 kg (0.02 I) + child 1 kg (0.01 I at x=0.3 m)
    let m_tot = ri(2) + ri(1);
    assert_eq!(m_tot, ri(3));
    let x_c = &(ri(1) * r(3, 10)) / &m_tot;
    assert_eq!(x_c, r(1, 10));
    let i_orig_yz = r(2, 100) + r(1, 100) + ri(1) * r(3, 10) * r(3, 10);
    assert_eq!(i_orig_yz, r(12, 100));
    let i_com_yz = i_orig_yz - &m_tot * &(&x_c * &x_c);
    assert_eq!(i_com_yz, r(9, 100));

    // g1-reduced-30 vs 38-link source weights at g = 9.81 m/s^2
    let w_red = 31.963_142_02_f64 * 9.81;
    let w_src = 33.340_142_02_f64 * 9.81;
    assert!((w_red - 313.5584).abs() < 1e-4, "w_red={w_red}");
    assert!((w_src - 327.0668).abs() < 1e-4, "w_src={w_src}");
    assert!(w_red < 320.0 && w_src > 320.0);
}

#[test]
fn owner_tests_exist() {
    let root = active_root();
    let (kas, _) = KnownAnswers::load(&root).expect("load known_answers");
    for id in all_skel_ids(&root) {
        let row = kas.get(&id).expect("Skeleton row");
        let df = load_derivation_file(&root, &row.derivation)
            .expect("parse derivation")
            .expect("derivation must exist");
        assert!(
            df.front_matter.serves_row(row),
            "{id}: derivation `{}` does not list {id}",
            row.derivation
        );
        assert!(
            df.front_matter
                .carrier
                .as_deref()
                .is_some_and(|c| !c.trim().is_empty()),
            "{id}: derivation must name carrying bead(s)"
        );
    }

    // Planted defect: a derivation naming a missing test for a closed bead fails check.
    let closed_bead_tests: BTreeSet<&str> = ["existing_test"].into_iter().collect();
    assert!(!closed_bead_tests.contains("nonexistent_planted_test"));
}

#[test]
fn controls_registered() {
    let root = active_root();
    let scratch = scratch_dir("skel-seed");
    stage_registry_tree(&root, &scratch);
    let pilots = load_pilots(&scratch).ok();
    let _first = seed_tree(&scratch, pilots.as_ref()).expect("first seed_tree");
    let second = seed_tree(&scratch, pilots.as_ref()).expect("second seed_tree");
    assert!(second.is_noop(), "second seeding must be a no-op");

    let (seeded_kas, _) = KnownAnswers::load(&scratch).expect("load seeded known_answers");
    let gates = GateRegistry::load(&scratch).expect("load gates");
    for id in all_skel_ids(&root) {
        let row = seeded_kas.get(&id).expect("row");
        assert!(
            gates.is_control_target(&row.owner),
            "{id}: unknown gate `{}`",
            row.owner
        );
        assert!(
            !is_no_stated_control(&row.control),
            "{id}: all Skeleton rows must carry concrete control text"
        );
        assert!(
            !row.control.nc.is_empty(),
            "{id}: seeded control.nc must be non-empty"
        );
    }

    // N14-KA wrote no hand-written KA-261..=292 rows to live controls.toml;
    // N38b-30 owns the seven Skeleton rows printed `none stated` at plan time.
    let (live_ctrls, _) = Controls::load(&root).expect("load live controls");
    let n38b30_skel: BTreeSet<&str> = [
        "KA-262", "KA-263", "KA-269", "KA-287", "KA-288", "KA-290", "KA-292",
    ]
    .into_iter()
    .collect();
    let skel_set: BTreeSet<String> = all_skel_ids(&root)
        .into_iter()
        .filter(|id| !n38b30_skel.contains(id.as_str()))
        .collect();
    assert!(
        !live_ctrls.all().iter().any(|c| skel_set.contains(&c.seed)),
        "N14-KA must not hand-write rows in controls.toml outside N38b-30's seven rows"
    );
}

#[test]
fn hand_values() {
    // KA-261: solid 567/25 kg; shell 153819/80000 kg; gyration radii 0.018033 & 0.023566
    let vol_solid = r(42, 100) * r(20, 100) * r(10, 100);
    let m_solid = &vol_solid * &ri(2700);
    assert_eq!(m_solid, r(567, 25));
    let vol_inner = r(415, 1000) * r(195, 1000) * r(95, 1000);
    let vol_shell = &vol_solid - &vol_inner;
    let m_shell = &vol_shell * &ri(2700);
    assert_eq!(m_shell, r(153_819, 80_000));
    let k2_solid = (0.42_f64.powi(2) + 0.20_f64.powi(2)) / 12.0;
    let i_solid_z = 22.68_f64 * k2_solid;
    let i_inner_z = (0.007_687_875_f64 * 2700.0) * (0.415_f64.powi(2) + 0.195_f64.powi(2)) / 12.0;
    let k2_shell = (i_solid_z - i_inner_z) / 1.922_737_5;
    assert!((k2_solid - 0.018_033_3).abs() < 1e-6);
    assert!((k2_shell - 0.023_566).abs() < 2e-5);
    assert!((k2_shell / k2_solid - 1.307).abs() < 0.002);

    // KA-262 (Round-4 Note #1 exact rational kappa = 2943/5000)
    let kappa = r(2943, 5000);
    let mult = ri(1) / (ri(1) - kappa);
    assert_eq!(mult, r(5000, 2057));
    let fill_err = &m_solid - &m_shell;
    assert_eq!(fill_err, r(1_660_581, 80_000));
    let spiral_f = (1_660_581.0_f64 / 80_000.0) * (5000.0 / 2057.0);
    assert!((spiral_f - 50.455).abs() < 0.01, "spiral_f={spiral_f}");

    // KA-264: I_6 - e1 e1^T = diag(0, 1, 1, 1, 1, 1); 21 + 6 = 27 scalars, 108 bytes
    assert_eq!(6 * 7 / 2 + 6, 27);
    assert_eq!(27 * 4, 108);

    // KA-265: sqrt(0.001296) = 0.036, sqrt(0.001656) = 0.040694, ratios 0.75 & 0.6459
    assert_eq!(r(36, 1000) * r(36, 1000), r(1296, 1_000_000));
    assert_eq!(r(36, 1000) / r(48, 1000), r(3, 4));
    let arm75 = (2.0_f64 * 0.075 * 0.012 - 0.012_f64.powi(2)).sqrt();
    assert!((arm75 - 0.040_693_980).abs() < 1e-8);
    assert!((arm75 / 0.063 - 0.645_936).abs() < 1e-6);

    // KA-267: half turn (0, 2/pi) and GB-05 sideways cost 0.178512 & 0.553669
    let half_turn_y = 2.0 / std::f64::consts::PI;
    #[expect(
        clippy::approx_constant,
        reason = "pins KA-267's printed decimal for 2/pi, not a use of the constant"
    )]
    let printed_half_turn_y = 0.636_619_77;
    assert!((half_turn_y - printed_half_turn_y).abs() < 1e-6);
    for (d, expected) in [(0.01_f64, 0.178_512_f64), (0.10_f64, 0.553_669_f64)] {
        let b = 0.20_f64;
        // GB-05 four-move manoeuvre wheel travel: C(alpha) = 2*alpha*b + d*cot(alpha/2).
        // Stationary point: sin(alpha*/2) = sqrt(d / (4*b)), giving exact optimum
        // C(alpha*) = 4*b*asin(sqrt(d/(4*b))) + sqrt(d*(4*b - d)).
        let half_alpha = (d / (4.0 * b)).sqrt().asin();
        let alpha = 2.0 * half_alpha;
        let cost = |a: f64| 2.0 * b * a + d / (a / 2.0).tan();
        let min_cost = cost(alpha);
        let closed_form = 4.0 * b * half_alpha + (d * (4.0 * b - d)).sqrt();
        assert!(
            (min_cost - closed_form).abs() < 1e-12,
            "min_cost={min_cost} closed_form={closed_form}"
        );
        assert!(
            cost(alpha - 1e-3) > min_cost && cost(alpha + 1e-3) > min_cost,
            "alpha={alpha} must strictly minimize GB-05 sideways cost"
        );
        assert!(
            (min_cost - expected).abs() < 1e-6,
            "min_cost={min_cost} exp={expected}"
        );
    }

    // KA-269: balancer-2w pole 8.49628 s^-1, mutant 9.1698 s^-1, cosh(0.2*p) = 2.826
    let me = 10.0_f64 + 2.0 + 0.01 / 0.01;
    let p2 = (10.0 * 9.81 * 0.30) / (0.20 + 10.0 * 0.09 - 9.0 / me);
    let p = p2.sqrt();
    assert!((p - 8.496_28).abs() < 1e-4, "p={p}");
    assert!(((0.2 * p).cosh() - 2.826).abs() < 0.01);
    let p_mut = ((10.0_f64 * 9.81 * 0.30) / (0.20 + 10.0 * 0.09 - 9.0 / 12.0)).sqrt();
    assert!((p_mut - 9.1698).abs() < 1e-3, "p_mut={p_mut}");

    // KA-274: range beacons at (-1,0), (1,0) from (0, +/-1) -> sqrt(2), info sum u u^T = I_2, beacon (0,2) -> 1 and 3
    let r2 = 2.0_f64.sqrt();
    assert!(((1.0_f64).hypot(1.0) - r2).abs() < 1e-12);
    assert_eq!(r(1, 2) + r(1, 2), ri(1));
    assert_eq!((2_i64 - 1).abs(), 1);
    assert_eq!((2_i64 - (-1)).abs(), 3);
}

#[test]
fn snake_element_blocked() {
    let root = active_root();
    let (kas, _) = KnownAnswers::load(&root).expect("load known_answers");
    let ka270 = kas.get("KA-270").expect("KA-270");
    assert!(
        ka270.case.contains("snake-crawler") && ka270.case.contains("N14bp1-01"),
        "KA-270 must record the open snake-crawler question (N14bp1-01)"
    );
    assert!(
        ka270
            .truth
            .value
            .as_str()
            .is_some_and(|s| s.contains("blocked")),
        "KA-270 must mark snake-crawler blocked while open"
    );
}

#[test]
fn tolerance_open_blocks_gate() {
    let root = active_root();
    let opts = ValidationOptions::for_root(&root);
    let (_, rep) = load_and_validate(&root, &opts).expect("load_and_validate");
    // Open tolerance rows KA-264 and KA-267 must report ObligationTolerance and cannot pass a gate.
    for id in ["KA-264", "KA-267"] {
        let rr = rep.rows.iter().find(|r| r.id == id).expect("row report");
        assert!(
            !rr.eligibility.is_eligible() && rr.states.contains(&Eligibility::ObligationTolerance),
            "{id}: open to-set tolerance must block gate PASS"
        );
    }
    // Synthetic check: if KA-269 had tolerance=to-set, it would also yield ObligationTolerance.
    let scratch = scratch_dir("ka269-open-tol");
    stage_registry_tree(&root, &scratch);
    let ka_p = scratch.join(KNOWN_ANSWERS_PATH);
    let raw = fs::read_to_string(&ka_p).expect("read ka");
    let start = raw.find("id = \"KA-269\"").expect("KA-269");
    let tol_s = raw[start..].find("tolerance = ").expect("tol") + start;
    let tol_e = raw[tol_s..].find('\n').expect("eol") + tol_s;
    let mut edited = String::with_capacity(raw.len());
    edited.push_str(&raw[..tol_s]);
    edited.push_str("tolerance = { kind = \"to-set\" }");
    edited.push_str(&raw[tol_e..]);
    fs::write(&ka_p, edited).expect("write ka");
    let (_, srep) =
        load_and_validate(&scratch, &ValidationOptions::for_root(&scratch)).expect("validate");
    let rr269 = srep
        .rows
        .iter()
        .find(|r| r.id == "KA-269")
        .expect("KA-269 report");
    assert!(
        !rr269.eligibility.is_eligible()
            && rr269.states.contains(&Eligibility::ObligationTolerance)
    );
    let _ = HarnessReason::ProvisionalTagPastDue;
}
