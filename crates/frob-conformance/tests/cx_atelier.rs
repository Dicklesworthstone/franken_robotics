#![deny(unsafe_code)]

//! Atelier counterexample registry unit tests (`N28-CX`, Appendix N.25, §28.4–§28.26,
//! `CX-302..=CX-318` + late block `CX-599..=CX-600`, slugs `CX-28L-1`, `CX-28L-2`).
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
    ALLOCATIONS_PATH, AllocationLedger, RegistryKind, validate_cx_rows, validate_ledger,
    validate_provisional_tags,
};
use frob_conformance::compendium::rat::{Rat, r, ri};
use frob_conformance::control_runner::history::CONTROL_HISTORY_PATH;
use frob_conformance::controls::CONTROLS_PATH;
use frob_conformance::counterexamples::{
    CERTIFIERS_PATH, CxValidationOptions, JoinOptions, RISKS_PATH, RULE_GATES_PATH,
    SAFETY_CATALOGUE_PATH, SEED_FINDINGS_PATH, SEED_MAP_PATH, SeedMap, join_tree, seed_tree,
    validate_report as validate_cx,
};
use frob_conformance::gates_v0::{GATES_PATH, GateRegistry};
use frob_conformance::pilots::load_register as load_pilots;
use frob_conformance::reasons::HarnessReason;
use frob_core::testkit::registry::{
    COUNTEREXAMPLES_PATH, Control, ControlState, Counterexample, Counterexamples,
    KNOWN_ANSWERS_PATH, PlanCase, RELATIONS_PATH,
};

const PLAN_ATEL_IDS: [&str; 17] = [
    "CX-302", "CX-303", "CX-304", "CX-305", "CX-306", "CX-307", "CX-308", "CX-309", "CX-310",
    "CX-311", "CX-312", "CX-313", "CX-314", "CX-315", "CX-316", "CX-317", "CX-318",
];

const LATE_ATEL_SLUGS: [&str; 2] = ["CX-28L-1", "CX-28L-2"];

const EQUIV_PAIRS: [(&str, &str); 4] = [
    ("CX-306", "CX-076"),
    ("CX-307", "CX-052"),
    ("CX-308", "CX-262"),
    ("CX-314", "CX-282"),
];

const FACT_IDS: [&str; 3] = ["CX-302", "CX-314", "CX-318"];

/// The controls of a counterexample. One that already stood under a gate keeps that gate as its seed, so the seed map tells.
fn controls_of<'a>(controls: &'a [Control], map: &SeedMap, id: &str) -> Vec<&'a Control> {
    let mapped = map.all();
    let of = |c: &&Control| mapped.iter().any(|e| e.seed == id && e.nc == c.id);
    controls.iter().filter(of).collect()
}

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn active_root() -> PathBuf {
    for var in ["FROB_N28_CX_ROOT", "FROB_CONFORMANCE_ROOT"] {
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
        .join("frob-n28-cx")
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

fn late_atel_ids(root: &Path) -> Vec<String> {
    let ledger = AllocationLedger::load(root).expect("load allocations.toml");
    let blk = ledger
        .blocks
        .iter()
        .find(|b| b.registry == RegistryKind::Cx && b.owner == "N28-CX")
        .expect("N28-CX block in allocations.toml");
    let first = blk.first.expect("N28-CX block first");
    let last = blk.last.expect("N28-CX block last");
    assert_eq!(blk.count, 2);
    assert_eq!(last - first + 1, 2);
    (first..=last).map(|n| format!("CX-{n:03}")).collect()
}

fn load_atel_rows(root: &Path) -> (Counterexamples, Vec<Counterexample>) {
    let (cxs, found) = Counterexamples::load(root).expect("load counterexamples.toml");
    assert!(found, "counterexamples.toml missing");
    let mut ids: Vec<String> = PLAN_ATEL_IDS.iter().map(|s| (*s).to_owned()).collect();
    ids.extend(late_atel_ids(root));
    let mut rows = Vec::with_capacity(ids.len());
    for id in &ids {
        let row = cxs.get(id);
        assert!(row.is_some(), "missing Atelier entry `{id}`");
        rows.push(row.expect("checked").clone());
    }
    (cxs, rows)
}

#[test]
fn seventeen_plus_two_entries() {
    let root = active_root();
    let (cxs, rows) = load_atel_rows(&root);
    assert_eq!(rows.len(), 19);
    let report = validate_cx(&cxs, &CxValidationOptions::for_root(&root));
    assert!(
        report.is_ok(),
        "counterexamples.toml invalid: {:?}",
        report.errors
    );
    let ch = report
        .chapters
        .iter()
        .find(|c| c.bead == "N28-CX")
        .expect("N28-CX chapter");
    assert_eq!(ch.present, 17);
    assert_eq!(ch.expected, 17);
    assert!(!ch.pending);

    let late = late_atel_ids(&root);
    for (id, slug) in late.iter().zip(LATE_ATEL_SLUGS) {
        let row = cxs.get(id).expect("late row");
        assert_eq!(row.slug.as_deref(), Some(slug));
    }

    // CX-312 is the sole word-only obligation row.
    for row in &rows {
        if row.id == "CX-312" {
            assert!(!row.numeric);
            assert_eq!(row.plan_case, PlanCase::Words);
        } else {
            assert!(row.numeric, "{} must be numeric=true", row.id);
            assert_eq!(row.plan_case, PlanCase::Numbers);
        }
    }
}

#[test]
fn every_entry_has_kind_plant_and_gate() {
    let root = active_root();
    let (_cxs, rows) = load_atel_rows(&root);
    let gates = GateRegistry::load(&root).expect("load gates.toml");
    let gate_ids: BTreeSet<String> = gates.all().iter().map(|g| g.id.clone()).collect();
    for row in &rows {
        assert_eq!(row.plant.len(), 1, "{} expected 1 plant", row.id);
        let p = &row.plant[0];
        assert!(
            p.id.contains(':'),
            "{} plant missing `<bead>:<name>`",
            row.id
        );
        assert!(
            p.defect.as_deref().is_some_and(|s| !s.trim().is_empty()),
            "{} missing defect",
            row.id
        );
        assert!(
            p.expect.as_deref().is_some_and(|s| !s.trim().is_empty()),
            "{} missing expect",
            row.id
        );
        let resolved: Vec<&String> = p
            .gates
            .iter()
            .flatten()
            .filter(|g| gate_ids.contains(*g))
            .collect();
        assert!(
            !resolved.is_empty(),
            "{} resolves to zero valid gates",
            row.id
        );
    }
    assert!(!gate_ids.contains("GATE-ATEL-99"));
}

#[test]
fn equivalents_have_own_controls() {
    let root = active_root();
    let (cxs, rows) = load_atel_rows(&root);
    for (later, earlier) in EQUIV_PAIRS {
        assert_eq!(cxs.get(later).expect("later").same_as, earlier);
        assert!(cxs.get(earlier).is_some(), "missing earlier {earlier}");
    }

    let scratch = scratch_dir("equiv-seed");
    stage_registry_tree(&root, &scratch);
    let pilots = load_pilots(&scratch).ok();
    let first = seed_tree(&scratch, pilots.as_ref()).expect("first seed_tree");
    let second = seed_tree(&scratch, pilots.as_ref()).expect("second seed_tree");
    assert!(!second.controls_changed && !second.seed_map_changed);

    let atel_ids: BTreeSet<&str> = rows.iter().map(|r| r.id.as_str()).collect();
    let of = |id: &str| controls_of(&first.controls, &first.seed_map, id);
    let atel_ctrls: BTreeSet<&str> = atel_ids
        .iter()
        .flat_map(|id| of(id))
        .map(|c| c.id.as_str())
        .collect();
    assert_eq!(atel_ctrls.len(), 19);

    for (later, earlier) in EQUIV_PAIRS {
        let (c_lat, c_ear) = (of(later), of(earlier));
        assert_eq!(c_lat.len(), 1, "{later} must have 1 control");
        if earlier == "CX-052" && c_ear.is_empty() {
            // CX-052 (C-19) has no gate in constructions.toml/rule_gates.toml yet, so the
            // seeder records an explicit rule-without-gate finding while CX-307 still seeds
            // its own independent control on GATE-ATEL-05.
            assert!(
                first
                    .findings
                    .findings
                    .iter()
                    .any(|f| f.entry == "CX-052" && f.rule.contains("C-19")),
                "CX-052 without a seeded control must record an open C-19 rule-without-gate finding"
            );
            assert!(
                c_lat[0].gate.iter().any(|g| g == "GATE-ATEL-05"),
                "CX-307 must still seed its own GATE-ATEL-05 control"
            );
        } else {
            assert!(!c_ear.is_empty(), "{earlier} must have >= 1 control");
            assert_ne!(
                c_lat[0].id, c_ear[0].id,
                "{later} and {earlier} must not share one control id"
            );
        }
    }

    // Verify on an isolated scratch copy that once CX-052 carries a gate, CX-307 and CX-052
    // seed two distinct controls with disjoint gates.
    let gated_scratch = scratch_dir("equiv-cx052-gated");
    stage_registry_tree(&root, &gated_scratch);
    let cx_path = gated_scratch.join(COUNTEREXAMPLES_PATH);
    let raw_cx = fs::read_to_string(&cx_path).expect("read scratch counterexamples.toml");
    let gated_cx = raw_cx.replacen(
        "plant = \"SPEC-C-19:cx-052\"",
        "plant = [{ id = \"SPEC-C-19:cx-052\", gates = [\"GATE-SENS-09\"] }]",
        1,
    );
    assert_ne!(raw_cx, gated_cx, "must attach scratch gate to CX-052");
    fs::write(&cx_path, gated_cx).expect("write scratch counterexamples.toml");
    let gated_pilots = load_pilots(&gated_scratch).ok();
    let gated_out = seed_tree(&gated_scratch, gated_pilots.as_ref()).expect("seed gated scratch");
    let c307 = gated_out
        .controls
        .iter()
        .find(|c| c.seed == "CX-307")
        .expect("CX-307 control");
    let c052 = gated_out
        .controls
        .iter()
        .find(|c| c.seed == "CX-052")
        .expect("CX-052 control");
    assert_ne!(
        c307.id, c052.id,
        "CX-307 and gated CX-052 must seed distinct control ids"
    );
    assert!(c307.gate.iter().any(|g| g == "GATE-ATEL-05"));
    assert!(c052.gate.iter().any(|g| g == "GATE-SENS-09"));

    let join = join_tree(&scratch, JoinOptions::default()).expect("join_tree");
    let atel_errs: Vec<_> = join
        .findings
        .iter()
        .filter(|f| atel_ids.contains(f.record.as_str()))
        .collect();
    assert!(atel_errs.is_empty(), "N28-CX join errors: {atel_errs:?}");
    let atel_sf: Vec<_> = first
        .findings
        .findings
        .iter()
        .filter(|f| atel_ids.contains(f.entry.as_str()))
        .collect();
    assert!(atel_sf.is_empty(), "N28-CX seed findings: {atel_sf:?}");
}

#[test]
fn block_request_of_two() {
    let root = active_root();
    let ledger = AllocationLedger::load(&root).expect("load allocations.toml");
    validate_ledger(&ledger, ALLOCATIONS_PATH).expect("validate allocations.toml");
    let blk = ledger
        .blocks
        .iter()
        .find(|b| b.registry == RegistryKind::Cx && b.owner == "N28-CX")
        .expect("N28-CX block");
    assert_eq!(blk.count, 2);
    assert_eq!(blk.tags, LATE_ATEL_SLUGS);
    let late = late_atel_ids(&root);
    let (cxs, _) = Counterexamples::load(&root).expect("load counterexamples.toml");

    // Negative control 1: clearing a numbered row inside a `filled` block fails `MissingNumber`.
    let mut mutated = cxs.all().to_vec();
    let r0 = mutated
        .iter_mut()
        .find(|r| r.id == late[0])
        .expect("first late row");
    r0.id.clear();
    let report = validate_cx(&cxs, &CxValidationOptions::for_root(&root));
    let pending: Vec<(u64, u64)> = report
        .pending_chapters
        .iter()
        .map(|p| (p.start, p.end))
        .collect();
    let err = validate_cx_rows(
        &ledger,
        &mutated,
        COUNTEREXAMPLES_PATH,
        true,
        Some(&pending),
    )
    .expect_err("hole in filled N28-CX block must fail");
    assert_eq!(err.reason, HarnessReason::MissingNumber);

    // Live workspace must have zero past-due N28-CX provisional tags at M1.
    if let Err(live_viols) = validate_provisional_tags(&root, &ledger, "M1", &[]) {
        let n28_viols: Vec<_> = live_viols
            .into_iter()
            .filter(|v| v.owner == "N28-CX" || LATE_ATEL_SLUGS.contains(&v.tag.as_str()))
            .collect();
        assert!(
            n28_viols.is_empty(),
            "live workspace must have zero past-due N28-CX tags at M1: {n28_viols:?}"
        );
    }

    // Negative control 2: unmapped provisional tag at milestone exit (M1) fails `ProvisionalTagPastDue`.
    let scratch = scratch_dir("tag-past-due");
    stage_registry_tree(&root, &scratch);
    let planted_tests = scratch.join("crates/frob-conformance/tests");
    fs::create_dir_all(&planted_tests).expect("mkdir planted tests");
    let tag_fn = ["fn test_", "cx_28l_1", "_planted() {}\n"].concat();
    fs::write(planted_tests.join("planted_atel_tag.rs"), tag_fn).expect("write planted test");
    let planted_derivs = scratch.join("docs/derivations");
    fs::create_dir_all(&planted_derivs).expect("mkdir planted derivations");
    fs::write(
        planted_derivs.join("planted_atel_tag.md"),
        format!(
            "Unmapped provisional reference to {}.\n",
            LATE_ATEL_SLUGS[0]
        ),
    )
    .expect("write planted derivation");
    let viols = validate_provisional_tags(&scratch, &ledger, "M1", &[])
        .expect_err("past-due provisional tag at M1 must fail");
    assert!(
        viols.iter().any(|v| {
            v.reason == HarnessReason::ProvisionalTagPastDue
                && v.tag == LATE_ATEL_SLUGS[0]
                && v.field.starts_with("fn ")
        }),
        "expected ProvisionalTagPastDue on planted test fn for {}, got {viols:?}",
        LATE_ATEL_SLUGS[0]
    );
    assert!(
        viols.iter().any(|v| {
            v.reason == HarnessReason::ProvisionalTagPastDue
                && v.tag == LATE_ATEL_SLUGS[0]
                && v.field == "body"
        }),
        "expected ProvisionalTagPastDue on planted derivation body for {}, got {viols:?}",
        LATE_ATEL_SLUGS[0]
    );
}

#[test]
fn energy_case_arithmetic() {
    let root = active_root();
    let (cxs, _) = Counterexamples::load(&root).expect("load counterexamples.toml");
    let cx306 = cxs.get("CX-306").expect("CX-306");
    let work = ri(8) * r(981, 100) * r(12, 1000);
    assert_eq!(work, r(94_176, 100_000));
    let budget = r(90, 100);
    let approach = r(5, 100);
    assert!(budget < work);
    assert!(budget + approach >= work);
    assert!(
        cx306.case.contains("0.94176"),
        "CX-306 case text must carry 0.94176 J (digit-change control)"
    );
    assert_ne!(work, r(94_167, 100_000));
}

#[test]
fn majority_of_seven() {
    let p = r(3, 4);
    let q = r(1, 4);
    let coeffs = [(4u32, 35i64), (5, 21), (6, 7), (7, 1)];
    let mut sum = ri(0);
    for (k, binom) in coeffs {
        let mut pk = ri(1);
        for _ in 0..k {
            pk = pk * p.clone();
        }
        let mut qk = ri(1);
        for _ in 0..(7 - k) {
            qk = qk * q.clone();
        }
        sum = sum + ri(binom) * pk * qk;
    }
    assert_eq!(sum, r(3807, 4096));
    assert_eq!(format!("{:.3}", sum.to_f64()), "0.929");
}

#[test]
fn stance_allocations() {
    let witness = [ri(155), ri(135), ri(105), ri(5)];
    let null_dir = [ri(1), ri(-1), ri(-1), ri(1)];
    let at_t = |t: Rat| -> [Rat; 4] {
        [
            witness[0].clone() + t.clone() * null_dir[0].clone(),
            witness[1].clone() + t.clone() * null_dir[1].clone(),
            witness[2].clone() + t.clone() * null_dir[2].clone(),
            witness[3].clone() + t * null_dir[3].clone(),
        ]
    };
    // Least max with all forces >= 0 occurs at t = -5 -> (150, 140, 110, 0) N.
    let minimax = at_t(ri(-5));
    assert_eq!(minimax, [ri(150), ri(140), ri(110), ri(0)]);
    // Equal passive springs f_0 + f_3 = f_1 + f_2 -> t = 20 -> (175, 115, 85, 25) N.
    let springs = at_t(ri(20));
    assert_eq!(springs, [ri(175), ri(115), ri(85), ri(25)]);
    assert_eq!(
        springs[0].clone() + springs[3].clone(),
        springs[1].clone() + springs[2].clone()
    );
    assert!(springs[0] > ri(160));
}

#[test]
fn drawbar_values() {
    let kt = r(2, 10);
    let rad = r(6, 100);
    let drawbar = |current: Rat, mu: Rat, normal: Rat| -> Rat {
        let drive = kt.clone() * current / rad.clone();
        let trac = mu * normal;
        if drive < trac { drive } else { trac }
    };
    let f1_lo = drawbar(ri(1), r(4, 10), ri(30));
    let f1_hi = drawbar(ri(1), r(8, 10), ri(30));
    assert_eq!(f1_lo, f1_hi);
    assert_eq!(f1_lo, r(10, 3));
    assert_eq!(format!("{:.2}", f1_lo.to_f64()), "3.33");

    let f2_lo = drawbar(ri(2), r(4, 10), ri(40));
    let f2_hi = drawbar(ri(2), r(8, 10), ri(40));
    assert_eq!(f2_lo, f2_hi);
    assert_eq!(f2_lo, r(20, 3));
    assert_eq!(format!("{:.2}", f2_lo.to_f64()), "6.67");

    let f3_lo = drawbar(ri(3), r(4, 10), ri(10));
    let f3_hi = drawbar(ri(3), r(8, 10), ri(10));
    assert_eq!(f3_lo, ri(4));
    assert_eq!(f3_hi, ri(8));
}

#[test]
fn bisect_sequence_midpoint_passes() {
    let outcomes = [true, false, true, true, true, false];
    let mut lo = 0usize;
    let mut hi = outcomes.len() - 1;
    while lo + 1 < hi {
        let mid = lo + (hi - lo) / 2;
        if outcomes[mid] {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    // Plain binary search lands on the last edit (index 5), missing the true first failure (index 1).
    assert_eq!(hi, 5);
    assert!(!outcomes[1]);
}

#[test]
fn cold_and_warm_shares() {
    let cold = 95.91_f64 / (95.91_f64 + 240.0_f64);
    let warm = 0.89_f64 / (0.89_f64 + 240.0_f64);
    let reacq = r(9, 10) * r(8, 10);
    assert_eq!(format!("{cold:.4}"), "0.2855");
    assert_eq!(format!("{:.1}", cold * 100.0), "28.6");
    assert_eq!(format!("{warm:.5}"), "0.00369");
    assert_eq!(format!("{:.2}", warm * 100.0), "0.37");
    assert_eq!(reacq, r(72, 100));
}

#[test]
fn threshold_curve_divides_by_zero() {
    let scores = [r(20, 100), r(20, 100), r(80, 100)];
    let delta_1 = scores[1].clone() - scores[0].clone();
    let delta_2 = scores[2].clone() - scores[1].clone();
    assert_eq!(delta_1, ri(0));
    assert_eq!(delta_2, r(60, 100));
}

#[test]
fn fact_entries_obligation_until_rerun() {
    let root = active_root();
    let (cxs, _) = Counterexamples::load(&root).expect("load counterexamples.toml");
    for id in FACT_IDS {
        let row = cxs.get(id).expect("FACT row");
        assert!(row.label.starts_with("FACT"), "{id} must be FACT");
        assert_eq!(row.rerun, Some(false), "{id} must have rerun=false");
    }
    let scratch = scratch_dir("fact-obligations");
    stage_registry_tree(&root, &scratch);
    let pilots = load_pilots(&scratch).ok();
    let seeded = seed_tree(&scratch, pilots.as_ref()).expect("seed_tree");
    for id in FACT_IDS {
        let ctrl = seeded
            .controls
            .iter()
            .find(|c| c.seed == id)
            .expect("seeded FACT control");
        assert_eq!(
            ctrl.state,
            ControlState::Obligation,
            "{id} control {} must be Obligation until rerun=true",
            ctrl.id
        );
    }
}
