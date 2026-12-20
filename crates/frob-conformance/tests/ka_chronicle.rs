#![deny(unsafe_code)]

//! Chronicle known-answer registry unit tests (`N29-KA`, Appendix M.28, §29.2–§29.22,
//! `KA-707..=KA-720` + late block `KA-946..=KA-948`).
//!
//! Operates strictly on real workspace registries and isolated scratch copies (zero mocks,
//! zero `unsafe`, D0 deterministic, never mutates committed files, never deletes files).

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::alloc::{
    ALLOCATIONS_PATH, AllocationLedger, RegistryKind, validate_ka_rows, validate_ledger,
};
use frob_conformance::compendium::rat::{r, ri};
use frob_conformance::controls::CONTROLS_PATH;
use frob_conformance::counterexamples::{
    CERTIFIERS_PATH, JoinOptions, RISKS_PATH, RULE_GATES_PATH, SAFETY_CATALOGUE_PATH,
    SEED_FINDINGS_PATH, SEED_MAP_PATH, join_tree, seed_tree,
};
use frob_conformance::gates_v0::GATES_PATH;
use frob_conformance::invariants::discover_workspace_test_symbols;
use frob_conformance::known_answers::{
    Eligibility, KNOWN_ANSWERS_PATH, ValidationOptions, load_and_validate, load_derivation_file,
};
use frob_conformance::pilots::load_register as load_pilots;
use frob_conformance::reasons::HarnessReason;
use frob_core::testkit::registry::{
    COUNTEREXAMPLES_PATH, Controls, KnownAnswers, RELATIONS_PATH, Tolerance,
};

const PLAN_CHRON_IDS: [&str; 14] = [
    "KA-707", "KA-708", "KA-709", "KA-710", "KA-711", "KA-712", "KA-713", "KA-714", "KA-715",
    "KA-716", "KA-717", "KA-718", "KA-719", "KA-720",
];

const LATE_CHRON_SLUGS: [&str; 3] = [
    "chron14-rest-block",
    "chron14-slide-block",
    "chron14-plastic-drop",
];

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn active_root() -> PathBuf {
    for var in ["FROB_N29_KA_ROOT", "FROB_CONFORMANCE_ROOT"] {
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
        .join("frob-n29-ka")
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

fn late_chron_ids(root: &Path) -> Vec<String> {
    let ledger = AllocationLedger::load(root).expect("load allocations.toml");
    let blk = ledger
        .blocks
        .iter()
        .find(|b| b.registry == RegistryKind::Ka && b.owner == "N29-KA")
        .expect("N29-KA block in allocations.toml");
    let first = blk.first.expect("N29-KA first");
    let last = blk.last.expect("N29-KA last");
    assert_eq!(blk.count, 3);
    assert_eq!(last - first + 1, 3);
    (first..=last).map(|n| format!("KA-{n:03}")).collect()
}

fn all_chron_ids(root: &Path) -> Vec<String> {
    let mut ids: Vec<String> = PLAN_CHRON_IDS.iter().map(|s| (*s).to_owned()).collect();
    ids.extend(late_chron_ids(root));
    ids
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RunnerResultRecord {
    row_id: String,
    verdict: String,
    controls_caught: Vec<String>,
}

fn admit_runner_result(rec: &RunnerResultRecord) -> Result<(), String> {
    if rec.verdict == "pass" && rec.controls_caught.is_empty() {
        return Err(format!(
            "no-control-no-pass refusal: `{}` reported `pass` with empty `controls_caught`",
            rec.row_id
        ));
    }
    Ok(())
}

#[test]
fn registry_has_fourteen_rows() {
    let root = active_root();
    let (kas, exists) = KnownAnswers::load(&root).expect("load known_answers.toml");
    assert!(exists, "known_answers.toml must exist");

    let plan_rows: Vec<_> = kas
        .all()
        .iter()
        .filter(|r| {
            r.id.strip_prefix("KA-")
                .and_then(|s| s.parse::<u64>().ok())
                .is_some_and(|n| (707..=720).contains(&n))
        })
        .collect();
    assert_eq!(plan_rows.len(), 14, "expected exactly 14 rows KA-707..=720");
    for (idx, row) in plan_rows.iter().enumerate() {
        assert_eq!(row.id, format!("KA-{}", 707 + idx));
    }

    let late_ids = late_chron_ids(&root);
    for (id, slug) in late_ids.iter().zip(LATE_CHRON_SLUGS) {
        let row = kas
            .get(id)
            .unwrap_or_else(|| panic!("missing late Chronicle row {id}"));
        assert_eq!(row.slug.as_str(), slug);
    }
}

#[test]
fn rows_validate_with_suite_loader() {
    let root = active_root();
    let opts = ValidationOptions::for_root(&root);
    let (_, report) =
        load_and_validate(&root, &opts).expect("N38a-12 loader must accept known_answers");

    let ids = all_chron_ids(&root);
    let (kas, _) = KnownAnswers::load(&root).expect("load known_answers");
    let mut deriv_files = BTreeSet::new();

    for id in &ids {
        let row = kas.get(id).expect("Chronicle row");
        assert!(!row.label.trim().is_empty(), "{id}: missing label");
        assert!(!row.due.trim().is_empty(), "{id}: missing due");
        assert!(!row.sites.is_empty(), "{id}: missing sites");
        assert!(
            !row.derivation.trim().is_empty(),
            "{id}: missing derivation"
        );
        deriv_files.insert(row.derivation.clone());

        let df = load_derivation_file(&root, &row.derivation)
            .expect("parse derivation")
            .expect("derivation file must exist");
        assert!(
            df.front_matter.serves_row(row),
            "{id}: derivation `{}` front matter does not list {id}",
            row.derivation
        );

        let rrep = report
            .rows
            .iter()
            .find(|rr| rr.id == *id)
            .expect("row report");
        assert!(
            rrep.flags.is_empty(),
            "{id}: unexpected harness flags {:?}",
            rrep.flags
        );
        assert!(
            !rrep.states.contains(&Eligibility::ObligationDerivation)
                && !rrep.states.contains(&Eligibility::ObligationRerun),
            "{id}: unexpected derivation/rerun obligation (states={:?})",
            rrep.states
        );
        if id == "KA-710" {
            assert_eq!(row.tolerance, Tolerance::ToSet);
            assert_eq!(
                rrep.eligibility,
                Eligibility::ObligationTolerance,
                "KA-710 stays ineligible while tolerance = to-set"
            );
        } else if id == "KA-715" {
            assert_eq!(row.printed, "to set");
            assert!(rrep.unreconciled);
            if row.control.nc.is_empty() {
                // Under N38b-28, unseeded live rows carry ObligationControl until seeded.
                assert_eq!(
                    rrep.eligibility,
                    Eligibility::ObligationControl,
                    "KA-715 unseeded must carry only ObligationControl + FlaggedUnreconciled (states={:?})",
                    rrep.states
                );
                assert!(rrep.states.contains(&Eligibility::FlaggedUnreconciled));
            } else {
                assert_eq!(
                    rrep.eligibility,
                    Eligibility::FlaggedUnreconciled,
                    "KA-715 seeded keeps printed=to-set flag (states={:?})",
                    rrep.states
                );
            }
        } else if row.control.nc.is_empty() {
            // Under N38b-28, live known_answers.toml leaves control.nc empty until seeded.
            assert_eq!(
                rrep.eligibility,
                Eligibility::ObligationControl,
                "{id}: unseeded live row must carry only ObligationControl (states={:?})",
                rrep.states
            );
            assert_eq!(
                rrep.states,
                vec![Eligibility::ObligationControl],
                "{id}: unexpected extra states on live row"
            );
        } else {
            assert_eq!(
                rrep.eligibility,
                Eligibility::Eligible,
                "{id} must be eligible (got {:?}, states={:?})",
                rrep.eligibility,
                rrep.states
            );
        }
    }

    assert_eq!(
        deriv_files.len(),
        15,
        "N29-KA must supply 15 derivation files (14 plan + 1 shared for KA-946..=948)"
    );
    let ka715 = kas.get("KA-715").expect("KA-715");
    assert_eq!(ka715.printed, "to set");
    assert_eq!(ka715.tolerance, Tolerance::Exact);
}

#[test]
fn pending_tags_have_block_request() {
    let root = active_root();
    let ledger = AllocationLedger::load(&root).expect("load allocations.toml");
    validate_ledger(&ledger, ALLOCATIONS_PATH).expect("validate allocations.toml");
    let blk = ledger
        .blocks
        .iter()
        .find(|b| b.registry == RegistryKind::Ka && b.owner == "N29-KA")
        .expect("N29-KA block");
    assert_eq!(blk.count, 3);
    assert_eq!(blk.tags, LATE_CHRON_SLUGS);

    // Planted defect: a late tag with no issued block request fails validate_ka_rows.
    let (kas, _) = KnownAnswers::load(&root).expect("load known_answers");
    let mut mutated = kas.all().to_vec();
    let mut bad = mutated[0].clone();
    bad.id = "KA-9999".to_owned();
    bad.slug = "unrequested-chronicle-tag".to_owned();
    mutated.push(bad);
    let err = validate_ka_rows(&ledger, &mutated, KNOWN_ANSWERS_PATH, false, None)
        .expect_err("unallocated KA number without block request must fail");
    assert_eq!(err.reason, HarnessReason::UnallocatedNumber);
}

#[test]
fn k1_k3_arithmetic() {
    // Common parameters: m = 1 kg, g = 8 m/s^2, duration 4 s, rates 32 Hz and 64 Hz.
    let half = r(1, 2);
    let m = ri(1);
    let g = ri(8);
    let dur = ri(4);

    // K1 (KA-946): 1/2 * m * (g/32)^2 * 32 = 1 J/s; at 64 Hz = 0.5 J/s; over 4 s -> 4 K and 2 K.
    let p_32 = half.clone() * m.clone() * r(8, 32) * r(8, 32) * ri(32);
    let p_64 = half.clone() * m.clone() * r(8, 64) * r(8, 64) * ri(64);
    assert_eq!(p_32, ri(1));
    assert_eq!(p_64, r(1, 2));
    assert_eq!(&p_32 * &dur, ri(4));
    assert_eq!(&p_64 * &dur, ri(2));

    // K2 (KA-947): mu * m * g * v = 0.5 * 1 * 8 * 1 = 4 W (16 J over 4 s).
    let p_slide = r(1, 2) * m.clone() * g.clone() * ri(1);
    assert_eq!(p_slide, ri(4));
    assert_eq!(&p_slide * &dur, ri(16));

    // K3 (KA-948): 1/2 * m * (1 - e^2) * v_n^2 = 1/2 * 1 * 1 * 2^2 = 2 J.
    let e_impact = half * m * ri(1) * ri(2) * ri(2);
    assert_eq!(e_impact, ri(2));
}

#[test]
fn every_row_has_control() {
    let root = active_root();
    let scratch = scratch_dir("chron-controls");
    stage_registry_tree(&root, &scratch);

    let pilots = load_pilots(&scratch).ok();
    let first = seed_tree(&scratch, pilots.as_ref()).expect("first seed_tree");
    let second = seed_tree(&scratch, pilots.as_ref()).expect("second seed_tree");
    assert!(second.is_noop(), "second seed_tree must be a no-op");

    let (seeded_kas, _) = KnownAnswers::load(&scratch).expect("load seeded known_answers");
    let (seeded_ctrls, _) = Controls::load(&scratch).expect("load seeded controls");
    let ids = all_chron_ids(&root);

    let ws_tests = discover_workspace_test_symbols(&root);
    let mut uncited = Vec::new();
    for id in &ids {
        let row = seeded_kas.get(id).expect("Chronicle row");
        assert!(
            !row.control.text.trim().is_empty(),
            "{id}: missing control text"
        );
        assert!(
            !row.control.nc.is_empty(),
            "{id}: control.nc empty after seeding (text={})",
            row.control.text
        );
        for ncid in &row.control.nc {
            assert!(
                seeded_ctrls.get(ncid).is_some(),
                "{id}: control.nc `{ncid}` missing from controls.toml"
            );
        }
        let cited = ws_tests
            .iter()
            .any(|t| t.contains(&id.to_ascii_lowercase().replace('-', "")));
        if !cited {
            uncited.push((id.clone(), row.due.clone()));
        }
    }

    let join = join_tree(&scratch, JoinOptions::default()).expect("join_tree");
    let id_set: BTreeSet<&str> = ids.iter().map(String::as_str).collect();
    let chron_findings: Vec<_> = join
        .findings
        .iter()
        .filter(|f| id_set.contains(f.record.as_str()))
        .collect();
    assert!(
        chron_findings.is_empty(),
        "Chronicle KA join findings: {chron_findings:?}"
    );
    assert!(
        first.controls.iter().any(|c| c.seed == "KA-718"),
        "KA-718 DESIGN negative control must seed into controls.toml"
    );

    // KA-715 keeps owner empty and reuses CX-322's exact seeded control via plant id.
    let cx322_nc = first
        .seed_map
        .get("CX-322", "BD-090:mutant-chron-impulse-mean")
        .expect("CX-322 plant mapped in seed_map");
    assert_eq!(
        seeded_kas.get("KA-715").expect("KA-715").control.nc,
        vec![cx322_nc.to_owned()],
        "KA-715 must reuse CX-322's seeded NC control"
    );

    // Once seeded, every Chronicle row except KA-710 (tolerance = to-set) and KA-715
    // (printed = to-set) clears ObligationControl and becomes strictly Eligible.
    let (_, seeded_rep) = load_and_validate(&scratch, &ValidationOptions::for_root(&scratch))
        .expect("seeded known_answers validate");
    for id in &ids {
        let srr = seeded_rep
            .rows
            .iter()
            .find(|rr| rr.id == *id)
            .expect("seeded row report");
        assert!(
            srr.flags.is_empty(),
            "{id}: unexpected flags after seeding: {:?}",
            srr.flags
        );
        assert!(
            !srr.states.contains(&Eligibility::ObligationControl),
            "{id}: must clear ObligationControl after seeding (states={:?})",
            srr.states
        );
        if id == "KA-710" {
            assert_eq!(srr.eligibility, Eligibility::ObligationTolerance);
        } else if id == "KA-715" {
            assert_eq!(srr.eligibility, Eligibility::FlaggedUnreconciled);
        } else {
            assert_eq!(
                srr.eligibility,
                Eligibility::Eligible,
                "{id}: must be Eligible after seeding (states={:?})",
                srr.states
            );
        }
    }
    let _ = uncited;
}

#[test]
fn ka708_arithmetic() {
    let a_cond = r(10, 1);
    let a_total_per_comp = r(10 + 20, 1);
    let b_cond = r(12 + 12, 2);
    let b_total_per_comp = r(12 + 12, 2);
    assert_eq!(a_cond, ri(10));
    assert_eq!(a_total_per_comp, ri(30));
    assert_eq!(b_cond, ri(12));
    assert_eq!(b_total_per_comp, ri(12));
    assert!(
        a_cond < b_cond,
        "conditional mean wrongly ranks A ahead of B"
    );
    assert!(
        b_total_per_comp < a_total_per_comp,
        "true energy per completed task ranks B ahead of A"
    );
}

#[test]
fn ka710_arithmetic() {
    let norm = (1.0_f64.powi(2) + 1.0_f64.powi(2)).sqrt();
    let expected = 2.0_f64.sqrt();
    assert!((norm - expected).abs() < 1e-15);
    #[expect(
        clippy::approx_constant,
        reason = "pins KA-710's printed decimal of sqrt(2)"
    )]
    let printed_sqrt2 = 1.41421356_f64;
    assert!((printed_sqrt2 - expected).abs() < 1e-8);
}

#[test]
fn ka714_compactor() {
    let compact = |stream: [i64; 3]| -> ([(i64, u64); 2], i64) {
        // Capacity-two compactor: keep first two, compact their pair into minimum with weight 2, keep third.
        let mut pair = [stream[0], stream[1]];
        pair.sort();
        let compacted = [(pair[0], 2u64), (stream[2], 1u64)];
        let mut sorted = compacted;
        sorted.sort_by_key(|&(v, _)| v);
        // Weighted median of 3 total weight is element at cumulative weight >= 2.
        let median = if sorted[0].1 >= 2 {
            sorted[0].0
        } else {
            sorted[1].0
        };
        (sorted, median)
    };

    let (_, med_asc) = compact([1, 2, 3]);
    let (_, med_desc) = compact([3, 2, 1]);
    assert_eq!(med_asc, 1);
    assert_eq!(med_desc, 2);
    assert_ne!(med_asc, med_desc);

    let mut bins_asc = BTreeMap::<i64, u64>::new();
    let mut bins_desc = BTreeMap::<i64, u64>::new();
    for x in [1, 2, 3] {
        *bins_asc.entry(x).or_default() += 1;
    }
    for x in [3, 2, 1] {
        *bins_desc.entry(x).or_default() += 1;
    }
    assert_eq!(bins_asc, bins_desc);
    assert_eq!(
        bins_asc.values().copied().collect::<Vec<_>>(),
        vec![1, 1, 1]
    );
}

#[test]
fn ka707_hand_value() {
    let delta_u = ri(1) * r(981, 100) * ri(1) * (ri(1) - r(1, 2));
    assert_eq!(delta_u, r(4905, 1000));
}

#[test]
fn pass_without_control_refused() {
    let bad = RunnerResultRecord {
        row_id: "KA-707".to_owned(),
        verdict: "pass".to_owned(),
        controls_caught: Vec::new(),
    };
    let err = admit_runner_result(&bad)
        .expect_err("verdict=pass with empty controls_caught must be refused");
    assert!(err.contains("no-control-no-pass") && err.contains("KA-707"));

    let good = RunnerResultRecord {
        row_id: "KA-707".to_owned(),
        verdict: "pass".to_owned(),
        controls_caught: vec!["NC-0001".to_owned()],
    };
    admit_runner_result(&good).expect("pass with caught control admitted");
}
