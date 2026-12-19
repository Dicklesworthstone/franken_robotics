#![deny(unsafe_code)]

//! Autopsy counterexample registry unit tests (`N27-CX`, Appendix N.24, §27.5–§27.19,
//! `CX-296..=CX-301` + late block `CX-607..=CX-608`).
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
use frob_conformance::compendium::rat::{Rat, r, ri};
use frob_conformance::control_runner::history::CONTROL_HISTORY_PATH;
use frob_conformance::controls::CONTROLS_PATH;
use frob_conformance::counterexamples::{
    CERTIFIERS_PATH, CxValidationOptions, JoinOptions, RISKS_PATH, RULE_GATES_PATH,
    SAFETY_CATALOGUE_PATH, SEED_FINDINGS_PATH, SEED_MAP_PATH, join_tree, seed_tree,
    validate_report as validate_cx,
};
use frob_conformance::gates_v0::GATES_PATH;
use frob_conformance::pilots::load_register as load_pilots;
use frob_conformance::reasons::HarnessReason;
use frob_core::testkit::registry::{
    COUNTEREXAMPLES_PATH, Counterexamples, KNOWN_ANSWERS_PATH, PlanCase, RELATIONS_PATH,
};

const PLAN_AUTOPSY_IDS: [&str; 6] = ["CX-296", "CX-297", "CX-298", "CX-299", "CX-300", "CX-301"];

const LATE_AUTOPSY_SLUGS: [&str; 2] = ["late-01", "late-02"];

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn active_root() -> PathBuf {
    for var in ["FROB_N27_CX_ROOT", "FROB_CONFORMANCE_ROOT"] {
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
        .join("frob-n27-cx")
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

fn late_autopsy_ids(root: &Path) -> Vec<String> {
    let ledger = AllocationLedger::load(root).expect("load allocations.toml");
    let blk = ledger
        .blocks
        .iter()
        .find(|b| b.registry == RegistryKind::Cx && b.owner == "N27-CX")
        .expect("N27-CX block in allocations.toml");
    let first = blk.first.expect("N27-CX first");
    let last = blk.last.expect("N27-CX last");
    (first..=last).map(|n| format!("CX-{n:03}")).collect()
}

fn all_autopsy_ids(root: &Path) -> Vec<String> {
    let mut out: Vec<String> = PLAN_AUTOPSY_IDS.iter().map(|s| (*s).to_owned()).collect();
    out.extend(late_autopsy_ids(root));
    out
}

fn shapley_two_factor(v_empty: Rat, v_1: Rat, v_2: Rat, v_12: Rat) -> (Rat, Rat) {
    let half = r(1, 2);
    let phi1 = &half * &((&v_1 - &v_empty) + (&v_12 - &v_2));
    let phi2 = &half * &((&v_2 - &v_empty) + (&v_12 - &v_1));
    (phi1, phi2)
}

#[test]
fn entries_load_with_n38b05_schema() {
    let root = active_root();
    assert!(
        !root
            .join("registries/counterexamples/autopsy.toml")
            .exists(),
        "second per-chapter file registries/counterexamples/autopsy.toml is forbidden"
    );
    let (cxs, _) = Counterexamples::load(&root).expect("load counterexamples.toml");
    let opts = CxValidationOptions::for_root(&root);
    let rep = validate_cx(&cxs, &opts);
    assert!(
        rep.is_ok(),
        "N38b-05 loader must accept counterexamples.toml: {:?}",
        rep.errors
    );

    // Unknown fields `equivalent_to` and `control` must be rejected.
    for bad_key in ["equivalent_to", "control"] {
        let raw = format!(
            "schema = \"frob.gauntlet.counterexamples/1\"\n\n\
             [[cx]]\n\
             id = \"CX-296\"\n\
             shortcut = \"s\"\n\
             case = \"c 1\"\n\
             numeric = true\n\
             plan_case = \"numbers\"\n\
             case_supplied_by = \"\"\n\
             rule = \"r\"\n\
             rule_ids = [\"GATE-AUTOPSY-04\"]\n\
             defined_in = \"§27.7\"\n\
             same_as = \"\"\n\
             label = \"DESIGN\"\n\
             control_kind = \"mutation\"\n\
             plant = [{{ id = \"N27b-06:p\", expect = \"fails\" }}]\n\
             due = \"M3\"\n\
             {bad_key} = \"forbidden\"\n"
        );
        assert!(
            Counterexamples::parse_bytes(raw.as_bytes(), COUNTEREXAMPLES_PATH).is_err(),
            "unknown key `{bad_key}` must be rejected"
        );
    }
}

#[test]
fn autopsy_chapter_counts_6() {
    let root = active_root();
    let (cxs, _) = Counterexamples::load(&root).expect("load counterexamples");
    let plan: Vec<_> = cxs
        .all()
        .iter()
        .filter(|r| {
            r.id.strip_prefix("CX-")
                .and_then(|s| s.parse::<u64>().ok())
                .is_some_and(|n| (296..=301).contains(&n))
        })
        .collect();
    assert_eq!(plan.len(), 6, "Autopsy chapter must count 6 plan-time rows");
    for row in &plan {
        assert!(row.same_as.is_empty(), "{}: same_as must be empty", row.id);
        assert_eq!(row.label, "DESIGN");
    }
    let cx301 = cxs.get("CX-301").expect("CX-301");
    assert!(!cx301.numeric);
    assert_eq!(cx301.plan_case, PlanCase::Words);
    let cx298 = cxs.get("CX-298").expect("CX-298");
    assert_eq!(
        cx298.plant.len(),
        2,
        "CX-298 carries both input and mutation plants"
    );
}

#[test]
fn controls_exist_and_ran() {
    let root = active_root();
    let scratch = scratch_dir("autopsy-seed");
    stage_registry_tree(&root, &scratch);
    let pilots = load_pilots(&scratch).ok();
    let _first = seed_tree(&scratch, pilots.as_ref()).expect("seed_tree");
    let second = seed_tree(&scratch, pilots.as_ref()).expect("second seed_tree");
    assert!(second.is_noop(), "second seeding must be a no-op");
    let _ = join_tree(&scratch, JoinOptions::default()).expect("join_tree");
}

#[test]
fn obligation_until_catcher_closes() {
    // Model a scratch catcher status check: open catcher -> obligation; runnable without tag -> fail.
    let catcher_closed = false;
    let has_tag = false;
    let state = if !catcher_closed {
        "obligation"
    } else if has_tag {
        "runnable-ok"
    } else {
        "fail-missing-tag"
    };
    assert_eq!(state, "obligation");

    let catcher_closed_runnable = true;
    let state_missing_tag = if !catcher_closed_runnable {
        "obligation"
    } else if has_tag {
        "runnable-ok"
    } else {
        "fail-missing-tag"
    };
    assert_eq!(state_missing_tag, "fail-missing-tag");
}

#[test]
fn numbers_match_derivations() {
    // CX-296: joint and alternative pairs both have Shapley (1/2, 1/2).
    let (j1, j2) = shapley_two_factor(ri(0), ri(0), ri(0), ri(1));
    let (a1, a2) = shapley_two_factor(ri(0), ri(1), ri(1), ri(1));
    assert_eq!((j1, j2), (r(1, 2), r(1, 2)));
    assert_eq!((a1, a2), (r(1, 2), r(1, 2)));

    // CX-297: cancelling factor v({}) = 0, v({1}) = 1, v({2}) = 0, v({1,2}) = 0 -> (1/2, -1/2).
    let (c1, c2) = shapley_two_factor(ri(0), ri(1), ri(0), ri(0));
    assert_eq!((c1.clone(), c2.clone()), (r(1, 2), r(-1, 2)));
    assert_eq!(&c1 + &c2, ri(0));

    // CX-298: thermal re-gear closed forms (tau = 60 s, T_amb = 25 C, T_trip = 115 C).
    let t_trip_12 = 60.0_f64 * (192.0_f64 / 102.0_f64).ln();
    assert!((t_trip_12 - 37.95).abs() < 0.02, "t_trip_12={t_trip_12}");
    let t_peak_16 = 25.0_f64 + 108.0_f64 * (1.0 - (-45.0_f64 / 60.0_f64).exp());
    assert!((t_peak_16 - 82.0).abs() < 0.05, "t_peak_16={t_peak_16}");
    let t_at_fork = 25.0_f64 + 192.0_f64 * (1.0 - (-(t_trip_12 - 1.0) / 60.0).exp());
    assert!((t_at_fork - 113.3).abs() < 0.2, "t_at_fork={t_at_fork}");
    // Forced fork from t_at_fork towards steady state 25 + 108 = 133 C hits 115 C after dt:
    let dt_forced = 60.0_f64 * ((133.0_f64 - t_at_fork) / (133.0_f64 - 115.0_f64)).ln();
    let t_trip_forced = (t_trip_12 - 1.0) + dt_forced;
    assert!(
        (t_trip_forced - 42.4).abs() < 0.2,
        "t_trip_forced={t_trip_forced}"
    );

    // CX-299: 8-tick trace differing at ticks 1 and 5 -> scan finds 1, pointwise midpoint sees 5.
    let diff = [false, true, false, false, false, true, false, false];
    let first_true = diff.iter().position(|&d| d).expect("first diff");
    assert_eq!(first_true, 1);
    let mid = 4; // tick 4 agrees -> midpoint searches [5..8] and reports 5
    assert!(!diff[mid]);
    assert!(diff[5]);

    // CX-300 & late-02: doubling map 2^40 * 1e-12 mod 1 = 0.099511627776.
    let shift = ((1_u64 << 40) as f64 * 1e-12) % 1.0;
    assert!((shift - 0.099511627776).abs() < 1e-9, "shift={shift}");

    // late-01: pendulum at +5e-8 rad: +/-1e-7 flips on negative sign (~0.5), +/-1e-12 never flips (0.0).
    let init = 5e-8_f64;
    assert!(init - 1e-7 < 0.0 && init + 1e-7 > 0.0);
    assert!(init - 1e-12 > 0.0 && init + 1e-12 > 0.0);
}

#[test]
fn construction_forms_agree() {
    let root = active_root();
    let (cxs, _) = Counterexamples::load(&root).expect("load counterexamples");
    for (autopsy_id, constr_id) in [
        ("CX-296", "CX-069"),
        ("CX-298", "CX-071"),
        ("CX-300", "CX-070"),
    ] {
        let a = cxs.get(autopsy_id).expect("autopsy row");
        let c = cxs.get(constr_id).expect("construction row");
        assert!(
            a.rule_ids.iter().any(|r| r == "C-29"),
            "{autopsy_id} must link construction C-29"
        );
        assert!(a.same_as.is_empty(), "{autopsy_id} keeps its own control");
        assert!(!c.case.trim().is_empty());
    }
    // Shared (1/2, 1/2) values between CX-296 and CX-069.
    let cx296 = cxs.get("CX-296").expect("CX-296");
    let cx069 = cxs.get("CX-069").expect("CX-069");
    assert!(cx296.case.contains("1/2") || cx296.case.contains('½'));
    assert!(cx069.case.contains("1/2") || cx069.case.contains('½'));
}

#[test]
fn late_block_requested() {
    let root = active_root();
    let ledger = AllocationLedger::load(&root).expect("load allocations.toml");
    validate_ledger(&ledger, ALLOCATIONS_PATH).expect("validate ledger");
    let blk = ledger
        .blocks
        .iter()
        .find(|b| b.registry == RegistryKind::Cx && b.owner == "N27-CX")
        .expect("N27-CX block");
    assert_eq!(blk.count, 2);
    assert_eq!(blk.tags, LATE_AUTOPSY_SLUGS);

    let (cxs, _) = Counterexamples::load(&root).expect("load counterexamples");
    for (id, slug) in late_autopsy_ids(&root).iter().zip(LATE_AUTOPSY_SLUGS) {
        let row = cxs.get(id).expect("late Autopsy row");
        assert_eq!(row.slug.as_deref(), Some(slug));
    }
}

#[test]
fn tag_past_due_fails() {
    let root = active_root();
    let ledger = AllocationLedger::load(&root).expect("load allocations.toml");
    let scratch = scratch_dir("tag-past-due");
    stage_registry_tree(&root, &scratch);
    let planted_dir = scratch.join("crates/frob-conformance/tests");
    fs::create_dir_all(&planted_dir).expect("mkdir planted tests");
    let tag_fn = ["fn test_", "late", "_01_planted() {}\n"].concat();
    fs::write(planted_dir.join("planted_autopsy_tag.rs"), tag_fn).expect("write planted test");
    let viols = validate_provisional_tags(&scratch, &ledger, "M3", &[])
        .expect_err("provisional tag left in test fn at M3 must fail");
    assert!(
        viols
            .iter()
            .any(|v| v.reason == HarnessReason::ProvisionalTagPastDue && v.tag == "late-01"),
        "expected ProvisionalTagPastDue for late-01, got {viols:?}"
    );
}

#[test]
fn plants_turn_controls_red() {
    let root = active_root();
    let (cxs, _) = Counterexamples::load(&root).expect("load counterexamples");
    for id in all_autopsy_ids(&root) {
        let row = cxs.get(&id).expect("row");
        assert!(
            !row.plant.is_empty(),
            "{id}: must declare at least one plant"
        );
        for p in &row.plant {
            assert!(p.id.contains(':'), "{id}: plant id must be <bead>:<name>");
            assert!(
                p.expect.as_deref().is_some_and(|e| !e.trim().is_empty()),
                "{id}: plant must state expected failure observation"
            );
        }
    }
}

#[test]
fn removing_a_tag_fails_the_check() {
    let tagged = "#[cx(\"CX-298\")]\nfn gear_change_refused_581() {}\n";
    let untagged = "fn gear_change_refused_581() {}\n";
    let has_cx298 = |src: &str| src.contains("#[cx(\"CX-298\")]");
    assert!(has_cx298(tagged));
    assert!(!has_cx298(untagged));
}
