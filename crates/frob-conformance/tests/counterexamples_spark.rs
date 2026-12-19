#![deny(unsafe_code)]

//! Spark counterexample registry unit tests (`N21-CX`, Appendix N.18, §21.5–§21.20,
//! `CX-216..=CX-233`).
//!
//! Operates strictly on real workspace registries and isolated scratch copies (zero mocks,
//! zero `unsafe`, D0 deterministic, never mutates committed files, never deletes files).

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::alloc::ALLOCATIONS_PATH;
use frob_conformance::compendium::rat::{Rat, r, ri};
use frob_conformance::control_runner::history::{
    CONTROL_HISTORY_PATH, ControlHistoryEntry, load_history, parse_history_ndjson,
};
use frob_conformance::controls::CONTROLS_PATH;
use frob_conformance::counterexamples::{
    CERTIFIERS_PATH, CxValidationOptions, JoinOptions, RISKS_PATH, RULE_GATES_PATH,
    SAFETY_CATALOGUE_PATH, SEED_FINDINGS_PATH, SEED_MAP_PATH, is_fact_label, join_tree, seed_tree,
    validate_report as validate_cx,
};
use frob_conformance::gates_v0::{GATES_PATH, parse_milestone_num};
use frob_conformance::invariants::discover_workspace_test_symbols;
use frob_conformance::pilots::load_register as load_pilots;
use frob_core::testkit::registry::{
    COUNTEREXAMPLES_PATH, ControlState, Controls, Counterexample, Counterexamples,
    KNOWN_ANSWERS_PATH, PlanCase, RELATIONS_PATH,
};

#[derive(Debug, Clone, Copy)]
struct SparkCxBinding {
    cx_id: &'static str,
    tests: &'static [&'static str],
    owner: &'static str,
    owner_milestone: &'static str,
    case_literals: &'static [&'static str],
    is_fact: bool,
}

/// Compiled-in binding table for `CX-216..=CX-233` (`N21-CX`).
///
/// The single catalogue `crates/frob-conformance/registry/counterexamples.toml` stores only
/// N38b-05 schema fields; this table binds each Spark CX number to its executable test(s),
/// owner bead, owner milestone, and breaking-case literals.
const SPARK_CX_TABLE: &[SparkCxBinding] = &[
    SparkCxBinding {
        cx_id: "CX-216",
        tests: &["bare_f32_predicate_wrong_host"],
        owner: "N21c-30",
        owner_milestone: "M0",
        case_literals: &["16,777,216", "16,777,217", "65,536", "452", "23,438", "36%"],
        is_fact: true,
    },
    SparkCxBinding {
        cx_id: "CX-217",
        tests: &[
            "cost_model_small_job_stays_on_host",
            "crossover_known_answer",
            "transferless_model_mutant_detected",
        ],
        owner: "N21b-30",
        owner_milestone: "M2",
        case_literals: &["34 us", "290 us", "13 us", "1.2 ms"],
        is_fact: true,
    },
    SparkCxBinding {
        cx_id: "CX-218",
        tests: &["verbatim_stride_reads_12"],
        owner: "N21c-30",
        owner_milestone: "M0",
        case_literals: &["(8, 4)", "(2, 1)", "16-element", "12", "element 3"],
        is_fact: false,
    },
    SparkCxBinding {
        cx_id: "CX-219",
        tests: &["rule8_select_keeps_infinity", "rule8_rejects_blend_pattern"],
        owner: "N21a-10",
        owner_milestone: "M0",
        case_literals: &["NaN", "0 * inf"],
        is_fact: false,
    },
    SparkCxBinding {
        cx_id: "CX-220",
        tests: &["canary_expected_pairs_host", "folded_eft_pairs_host"],
        owner: "N21c-30",
        owner_milestone: "M0",
        case_literals: &["(1, 2^-30)", "(1, 0)", "(1 + 2^-11, 2^-24)"],
        is_fact: false,
    },
    SparkCxBinding {
        cx_id: "CX-221",
        tests: &["lint_rejects_spin_loop"],
        owner: "BD-013",
        owner_milestone: "M0",
        case_literals: &["Metal", "few hundred"],
        is_fact: true,
    },
    SparkCxBinding {
        cx_id: "CX-222",
        tests: &["omega_even_mix", "omega_90_10_mix"],
        owner: "N21b-18",
        owner_milestone: "M2",
        case_literals: &["18", "35", "1.3", "1.6", "1.8", "3.0", "4.5"],
        is_fact: false,
    },
    SparkCxBinding {
        cx_id: "CX-223",
        tests: &["kill_fleet_first_reading_table"],
        owner: "N21c-10",
        owner_milestone: "M4",
        case_literals: &["0.125", "0.30", "1.5", "1/3"],
        is_fact: false,
    },
    SparkCxBinding {
        cx_id: "CX-224",
        tests: &["share_incumbent_trace"],
        owner: "N21c-16",
        owner_milestone: "M2",
        case_literals: &["262", "53", "20%", "1.25", "1.11", "1.19", "96 s"],
        is_fact: true,
    },
    SparkCxBinding {
        cx_id: "CX-225",
        tests: &["lint_rejects_half_type"],
        owner: "N21c-25",
        owner_milestone: "M2",
        case_literals: &["2^-11", "4.9e-4", "4,801", "2.3", "27", "7"],
        is_fact: true,
    },
    SparkCxBinding {
        cx_id: "CX-226",
        tests: &["cow_indirection_not_expressible"],
        owner: "N21c-26",
        owner_milestone: "M2",
        case_literals: &["8,192", "30 kB", "0.25 GB"],
        is_fact: false,
    },
    SparkCxBinding {
        cx_id: "CX-227",
        tests: &["directory_slot_budget"],
        owner: "N21c-26",
        owner_milestone: "M2",
        case_literals: &["63 * 63 * 19", "75,411", "0.3 MB", "18.8 MB", "1.5%"],
        is_fact: false,
    },
    SparkCxBinding {
        cx_id: "CX-228",
        tests: &["histogram_merge_order_independent"],
        owner: "N21c-25",
        owner_milestone: "M2",
        case_literals: &["{0, 3, 5, 9}", "8/3", "1.5", "7"],
        is_fact: false,
    },
    SparkCxBinding {
        cx_id: "CX-229",
        tests: &["shadow_stream_rate", "host_read_outside_lease_refused"],
        owner: "N21c-26",
        owner_milestone: "M2",
        case_literals: &["540 bytes", "256", "50 Hz", "6.9 MB/s"],
        is_fact: false,
    },
    SparkCxBinding {
        cx_id: "CX-230",
        tests: &["scatter_replay_probability", "f32_sum_order_changes_bits"],
        owner: "N21c-25",
        owner_milestone: "M2",
        case_literals: &["0.999^1000", "0.37"],
        is_fact: false,
    },
    SparkCxBinding {
        cx_id: "CX-231",
        tests: &["policy_amdahl_bound", "gemm_device_path_refused_under_d2"],
        owner: "N21c-25",
        owner_milestone: "M2",
        case_literals: &["13%", "1.15"],
        is_fact: true,
    },
    SparkCxBinding {
        cx_id: "CX-232",
        tests: &["tile_bounds"],
        owner: "N21c-26",
        owner_milestone: "M2",
        case_literals: &["50 to 100 Hz", "5 to 20"],
        is_fact: false,
    },
    SparkCxBinding {
        cx_id: "CX-233",
        tests: &["sampling_control_cost"],
        owner: "N21c-26",
        owner_milestone: "M3",
        case_literals: &[
            "30 samples",
            "3 iterations",
            "0.9 s",
            "50 Hz",
            "2.0 M",
            "500",
            "4e3",
            "86 minutes",
            "1.3 s",
        ],
        is_fact: true,
    },
];

const SPARK_DEFINED_IN_ALLOWED: [&str; 10] = [
    "§21.5", "§21.6", "§21.8", "§21.10", "§21.11", "§21.12", "§21.14", "§21.17", "§21.18", "§21.20",
];

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn active_root() -> PathBuf {
    for var in ["FROB_N21_CX_ROOT", "FROB_CONFORMANCE_ROOT"] {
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
        .join("frob-n21-cx")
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

fn load_spark_rows(root: &Path) -> Vec<Counterexample> {
    let (cxs, exists) = Counterexamples::load(root).expect("load counterexamples.toml");
    assert!(exists, "counterexamples.toml must exist");
    cxs.all()
        .iter()
        .filter(|c| is_spark_cx_id(&c.id))
        .cloned()
        .collect()
}

fn is_spark_cx_id(id: &str) -> bool {
    id.strip_prefix("CX-")
        .and_then(|n| n.parse::<u64>().ok())
        .is_some_and(|n| (216..=233).contains(&n))
}

fn binding_for(id: &str) -> Option<&'static SparkCxBinding> {
    SPARK_CX_TABLE.iter().find(|b| b.cx_id == id)
}

fn check_spark_table_coverage(spark_rows: &[Counterexample]) -> Result<(), Vec<String>> {
    let mut errs = Vec::new();
    let table_ids: BTreeSet<&str> = SPARK_CX_TABLE.iter().map(|b| b.cx_id).collect();
    let mut seen = BTreeSet::new();
    for row in spark_rows {
        if !seen.insert(row.id.as_str()) {
            errs.push(format!("duplicate Spark row `{}`", row.id));
        }
        if !table_ids.contains(row.id.as_str()) {
            errs.push(format!(
                "orphan Spark counterexample row `{}` has no entry in SPARK_CX_TABLE",
                row.id
            ));
        }
    }
    for b in SPARK_CX_TABLE {
        if !seen.contains(b.cx_id) {
            errs.push(format!("missing Spark counterexample row `{}`", b.cx_id));
        }
        if b.tests.is_empty() {
            errs.push(format!(
                "table row `{}` names zero executable tests",
                b.cx_id
            ));
        }
    }
    if errs.is_empty() { Ok(()) } else { Err(errs) }
}

fn evaluate_spark_control_history(
    controls: &Controls,
    history: &[ControlHistoryEntry],
) -> Result<BTreeMap<String, String>, Vec<String>> {
    let mut latest: BTreeMap<&str, &ControlHistoryEntry> = BTreeMap::new();
    for entry in history {
        latest.insert(entry.id.as_str(), entry);
    }

    let mut statuses = BTreeMap::new();
    let mut errs = Vec::new();
    for b in SPARK_CX_TABLE {
        let matching: Vec<_> = controls
            .all()
            .iter()
            .filter(|c| c.seed == b.cx_id)
            .collect();
        if matching.len() != 1 {
            errs.push(format!(
                "{}: expected 1 seeded control, found {}",
                b.cx_id,
                matching.len()
            ));
            continue;
        }
        let ctrl = matching[0];
        if b.is_fact || b.cx_id == "CX-233" {
            if ctrl.state != ControlState::Obligation {
                errs.push(format!(
                    "{} ({}): FACT/M3 entry must be seeded as obligation, got {:?}",
                    b.cx_id, ctrl.id, ctrl.state
                ));
            }
            statuses.insert(b.cx_id.to_owned(), "obligation".to_owned());
            continue;
        }
        match latest.get(ctrl.id.as_str()) {
            Some(rec) if rec.outcome == "missed" => {
                errs.push(format!(
                    "{} ({}): latest control_history outcome is `missed` (session={}, date={})",
                    b.cx_id, ctrl.id, rec.session, rec.date
                ));
            }
            Some(rec) if rec.outcome == "caught" => {
                statuses.insert(
                    b.cx_id.to_owned(),
                    format!("caught ({}, {})", rec.session, rec.date),
                );
            }
            Some(rec) => {
                statuses.insert(b.cx_id.to_owned(), rec.outcome.clone());
            }
            None => {
                statuses.insert(
                    b.cx_id.to_owned(),
                    format!("never run ({}, {})", b.owner, b.owner_milestone),
                );
            }
        }
    }
    if errs.is_empty() {
        Ok(statuses)
    } else {
        Err(errs)
    }
}

fn omega_p_exact(l_lo: i64, l_hi: i64, p_lo: &Rat, p_hi: &Rat, power: u32) -> Rat {
    let hi_p = ri(l_hi.pow(power));
    let lo_p = ri(l_lo.pow(power));
    let expected = p_lo * &lo_p + p_hi * &hi_p;
    hi_p / expected
}

fn two_sum_f32(a: f32, b: f32) -> (f32, f32) {
    let s = a + b;
    let bp = s - a;
    let e = (a - (s - bp)) + (b - bp);
    (s, e)
}

fn split_f32(a: f32) -> (f32, f32) {
    let c = 4097.0_f32 * a;
    let hi = c - (c - a);
    let lo = a - hi;
    (hi, lo)
}

fn two_prod_split_f32(a: f32, b: f32) -> (f32, f32) {
    let p = a * b;
    let (ah, al) = split_f32(a);
    let (bh, bl) = split_f32(b);
    let err = ((ah * bh - p) + ah * bl + al * bh) + al * bl;
    (p, err)
}

fn two_centroid_closest_pair_merge(stream: &[i64]) -> [(Rat, i64); 2] {
    let mut cs: Vec<(Rat, i64)> = Vec::new();
    for &x in stream {
        cs.push((ri(x), 1));
        cs.sort_by(|a, b| a.0.cmp(&b.0));
        if cs.len() > 2 {
            let d01 = (&cs[1].0 - &cs[0].0).abs();
            let d12 = (&cs[2].0 - &cs[1].0).abs();
            let idx = if d01 <= d12 { 0 } else { 1 };
            let (m1, w1) = cs[idx].clone();
            let (m2, w2) = cs[idx + 1].clone();
            let w = w1 + w2;
            let mean = (m1 * ri(w1) + m2 * ri(w2)) / ri(w);
            cs.splice(idx..=idx + 1, [(mean, w)]);
        }
    }
    [cs[0].clone(), cs[1].clone()]
}

#[test]
fn cx_spark_rows_load() {
    let root = active_root();
    assert!(
        !root.join("registries/counterexamples.toml").exists(),
        "withdrawn private file registries/counterexamples.toml must not exist"
    );

    let rows = load_spark_rows(&root);
    assert_eq!(
        rows.len(),
        18,
        "Spark must register exactly 18 rows (CX-216..=CX-233)"
    );
    for (i, row) in rows.iter().enumerate() {
        let expected_id = format!("CX-{}", 216 + i);
        assert_eq!(row.id, expected_id, "consecutive CX-216..=CX-233 order");
        assert!(row.numeric, "{}: numeric must be true", row.id);
        assert_eq!(
            row.plan_case,
            PlanCase::Numbers,
            "{}: plan_case must be numbers",
            row.id
        );
        assert!(
            row.case_supplied_by.is_empty(),
            "{}: case_supplied_by must be empty",
            row.id
        );
        assert!(row.same_as.is_empty(), "{}: same_as must be empty", row.id);
        assert!(
            !row.plant.is_empty(),
            "{}: non-empty plant required",
            row.id
        );
        assert!(
            !row.rule_ids.is_empty(),
            "{}: non-empty rule_ids required",
            row.id
        );
        assert!(
            SPARK_DEFINED_IN_ALLOWED.contains(&row.defined_in.as_str()),
            "{}: defined_in `{}` not in Appendix N.18 allowed sections",
            row.id,
            row.defined_in
        );
        let b = binding_for(&row.id).expect("binding exists");
        assert_eq!(
            is_fact_label(&row.label),
            b.is_fact,
            "{}: FACT classification mismatch",
            row.id
        );
        if b.is_fact {
            assert_eq!(
                row.rerun,
                Some(false),
                "{}: FACT row must carry rerun = false until re-run",
                row.id
            );
        } else {
            assert_eq!(row.rerun, None, "{}: DESIGN row must not set rerun", row.id);
        }
    }

    let pilots = load_pilots(&root).ok();
    let opts = match pilots.as_ref() {
        Some(p) => CxValidationOptions::with_pilots(&root, p),
        None => CxValidationOptions::for_root(&root),
    };
    let (cxs, _) = Counterexamples::load(&root).expect("load full catalogue");
    let report = validate_cx(&cxs, &opts);
    assert!(
        report.is_ok(),
        "counterexamples.toml validation failed:\n{}",
        report
            .errors
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n")
    );
}

#[test]
fn cx_spark_literals() {
    let root = active_root();
    let rows = load_spark_rows(&root);
    let by_id: BTreeMap<&str, &Counterexample> = rows.iter().map(|c| (c.id.as_str(), c)).collect();

    for b in SPARK_CX_TABLE {
        let row = by_id
            .get(b.cx_id)
            .unwrap_or_else(|| panic!("missing {}", b.cx_id));
        for lit in b.case_literals {
            assert!(
                row.case.contains(lit),
                "{}: case text must contain literal `{lit}` (case: {})",
                b.cx_id,
                row.case
            );
        }
    }

    // CX-216: exact int vs f32 strict inequality at 2^24 and 2^24 + 1
    let a_u32 = 16_777_216_u32;
    let b_u32 = 16_777_217_u32;
    assert!(a_u32 < b_u32);
    // Neither cast is NaN, so `>=` is exactly `!(<)`.
    assert!((a_u32 as f32) >= (b_u32 as f32));
    assert_eq!(a_u32 as f32, b_u32 as f32);
    let err_frac = r(452 + 23_438, 65_536);
    assert!(err_frac > r(36, 100) && err_frac < r(37, 100));

    // CX-218: 2x2 contiguous f32 byte strides (8, 4) vs element strides (2, 1)
    let elem_idx = 2usize + 1usize;
    let verbatim_idx = 8usize + 4usize;
    assert_eq!(elem_idx, 3);
    assert_eq!(verbatim_idx, 12);
    assert!(verbatim_idx < 16);

    // CX-219: arithmetic blend m*a + (1-m)*b yields NaN when unselected arm is +inf
    let (m, a, b_inf) = (1.0_f32, 1.0_f32, f32::INFINITY);
    let blend = m * a + (1.0_f32 - m) * b_inf;
    let selected = if m != 0.0 { a } else { b_inf };
    assert!(blend.is_nan());
    assert_eq!(selected, 1.0_f32);

    // CX-220: double-float TwoSum(1, 2^-30) and Dekker split TwoProd((1 + 2^-12)^2)
    let two_m30 = 2.0_f32.powi(-30);
    let (s_hi, s_lo) = two_sum_f32(1.0_f32, two_m30);
    assert_eq!((s_hi, s_lo), (1.0_f32, two_m30));
    let x = 1.0_f32 + 2.0_f32.powi(-12);
    let (p_hi, p_lo) = two_prod_split_f32(x, x);
    assert_eq!(p_hi, 1.0_f32 + 2.0_f32.powi(-11));
    assert_eq!(p_lo, 2.0_f32.powi(-24));
    let x_rat = ri(1) + r(1, 4096);
    assert_eq!(&x_rat * &x_rat, ri(1) + r(1, 2048) + r(1, 16_777_216));

    // CX-222: Omega_p = L_max^p / E[L^p] for DOF 18 & 35, plus both bucket capacity sets
    let half = r(1, 2);
    assert_eq!(omega_p_exact(18, 35, &half, &half, 1), r(70, 53));
    assert_eq!(omega_p_exact(18, 35, &half, &half, 2), r(2450, 1549));
    assert_eq!(omega_p_exact(18, 35, &half, &half, 3), r(85_750, 48_707));

    let p90 = r(9, 10);
    let p10 = r(1, 10);
    assert_eq!(omega_p_exact(18, 35, &p90, &p10, 1), r(350, 197));
    assert_eq!(omega_p_exact(18, 35, &p90, &p10, 2), r(12_250, 4_141));
    assert_eq!(omega_p_exact(18, 35, &p90, &p10, 3), r(428_750, 95_363));

    // Both bucket sets (Considerations: 32 in catalogue vs 36 in chapter default set)
    let catalogue_caps: [i64; 6] = [12, 18, 24, 32, 48, 64];
    let chapter_caps: [i64; 6] = [12, 18, 24, 36, 48, 64];
    let worst_ratio = |caps: &[i64]| -> (Rat, Rat) {
        let mut max1 = ri(1);
        let mut max3 = ri(1);
        for pair in caps.windows(2) {
            let lo = pair[0] + 1;
            let hi = pair[1];
            let r1 = r(hi, lo);
            let r3 = r(hi.pow(3), lo.pow(3));
            if r1 > max1 {
                max1 = r1;
            }
            if r3 > max3 {
                max3 = r3;
            }
        }
        (max1, max3)
    };
    let (cat_w1, cat_w3) = worst_ratio(&catalogue_caps);
    let (chp_w1, chp_w3) = worst_ratio(&chapter_caps);
    assert_eq!(cat_w1, r(48, 33));
    assert!(cat_w3 < r(31, 10));
    assert_eq!(chp_w1, r(36, 25));
    assert!(chp_w3 < ri(3));

    // CX-223: fleet GPU share and Amdahl ceiling 1/(1-g)
    assert_eq!(r(25, 100) / ri(2), r(1, 8));
    assert_eq!(r(60, 100) / ri(2), r(3, 10));
    let amdahl = |g: Rat| ri(1) / (ri(1) - g);
    assert_eq!(amdahl(r(1, 3)), r(3, 2));
    assert_eq!(amdahl(r(204, 1000)), r(250, 199));

    // CX-224: incumbent humanoid trace 53 / 262 ns
    assert_eq!(r(262, 262 - 53), r(262, 209));
    assert_eq!(ri(262) / (ri(262) - r(53, 2)), r(524, 471));

    // CX-225: half-precision round-off 2^-11, rank-one kappa = 4801, refinement ratio 9k/n
    let u_half = r(1, 2048);
    let kappa = ri(1) + ri(48) / r(1, 100);
    assert_eq!(kappa, ri(4801));
    assert_eq!(&kappa * &u_half, r(4801, 2048));
    assert_eq!(r(9 * 7, 27), r(7, 3));

    // CX-226: 8,192 worlds * 30 kB ~= 0.25 GB
    let bytes_226: u64 = 8_192 * 30_000;
    assert_eq!(bytes_226, 245_760_000);

    // CX-227: dense brick directory sizing
    let slots_interior: i64 = 63 * 63 * 19;
    assert_eq!(slots_interior, 75_411);
    let dir_bytes_interior = slots_interior * 4;
    assert_eq!(dir_bytes_interior, 301_644);
    let scene_voxels_interior: i64 = 500 * 500 * 150;
    assert!(r(dir_bytes_interior, scene_voxels_interior) < r(15, 1000));
    let slots_warehouse: u64 = 375 * 250 * 50;
    assert_eq!(slots_warehouse * 4, 18_750_000);

    // CX-228: two-centroid sketch order dependence vs integer histogram commutativity
    let ord_a = two_centroid_closest_pair_merge(&[0, 3, 5, 9]);
    let ord_b = two_centroid_closest_pair_merge(&[0, 9, 5, 3]);
    assert_eq!(ord_a, [(r(8, 3), 3), (ri(9), 1)]);
    assert_eq!(ord_b, [(r(3, 2), 2), (ri(7), 2)]);
    assert_ne!(ord_a, ord_b);
    let mut hist_a = BTreeMap::<i64, u64>::new();
    let mut hist_b = BTreeMap::<i64, u64>::new();
    for &v in &[0, 3, 5, 9] {
        *hist_a.entry(v).or_default() += 1;
    }
    for &v in &[0, 9, 5, 3] {
        *hist_b.entry(v).or_default() += 1;
    }
    assert_eq!(hist_a, hist_b);

    // CX-229: 540 B * 256 worlds * 50 Hz = 6.912 MB/s (~6.9 MB/s)
    assert_eq!(540_u64 * 256 * 50, 6_912_000);

    // CX-230: 0.999^1000 ~= 0.37 and f32 sum order sensitivity
    let replay_p = 0.999_f64.powi(1000);
    assert!((replay_p - 0.367695).abs() < 1e-4);
    assert_eq!((16_777_216.0_f32 + 1.0_f32) + 1.0_f32, 16_777_216.0_f32);
    assert_eq!(16_777_216.0_f32 + (1.0_f32 + 1.0_f32), 16_777_218.0_f32);

    // CX-231: 1 / (1 - 0.13) = 100/87 ~= 1.15
    assert_eq!(ri(1) / (ri(1) - r(13, 100)), r(100, 87));

    // CX-232: 500..=1000 Hz physics vs 50..=100 Hz policy/sensor -> 5..=20 steps
    assert_eq!(500_u64 / 100, 5);
    assert_eq!(1000_u64 / 50, 20);

    // CX-233: 30 samples * 3 iter * (0.9 s * 500 Hz) * 50 Hz = 2,025,000 (~2.0 M) vs 500
    let sampling_steps_per_s: i64 = 30 * 3 * 450 * 50;
    assert_eq!(sampling_steps_per_s, 2_025_000);
    assert_eq!(sampling_steps_per_s / 500, 4_050);
    let battery_s = r(256 * 20 * sampling_steps_per_s, 2_000_000);
    assert_eq!(battery_s, ri(5_184));
    let policy_s = r(256 * 20 * 500, 2_000_000);
    assert_eq!(policy_s, r(32, 25));
}

#[test]
fn cx_spark_tests_exist() {
    let root = active_root();
    let rows = load_spark_rows(&root);
    check_spark_table_coverage(&rows).expect("Spark table covers all 18 rows");

    let ws_tests = discover_workspace_test_symbols(&root);
    let milestone_exit = env::var("FROB_SPARK_CX_MILESTONE_EXIT")
        .ok()
        .and_then(|s| parse_milestone_num(s.trim()));

    let mut resolved = 0usize;
    let mut pending = 0usize;
    let mut past_due = Vec::new();
    for b in SPARK_CX_TABLE {
        let found: Vec<&str> = b
            .tests
            .iter()
            .copied()
            .filter(|sym| {
                let short = sym.rsplit("::").next().unwrap_or(sym);
                ws_tests.contains(*sym) || ws_tests.contains(short)
            })
            .collect();
        if !found.is_empty() {
            resolved += 1;
        } else {
            pending += 1;
            if let (Some(exit_m), Some(owner_m)) =
                (milestone_exit, parse_milestone_num(b.owner_milestone))
                && owner_m <= exit_m
            {
                past_due.push(format!(
                    "{} (owner={}, milestone={}): missing test(s) {:?}",
                    b.cx_id, b.owner, b.owner_milestone, b.tests
                ));
            }
        }
    }

    assert!(
        ws_tests.contains("lint_rejects_spin_loop"),
        "CX-221 bound test `lint_rejects_spin_loop` must resolve in workspace"
    );
    assert!(resolved >= 1, "at least CX-221 must resolve");
    assert_eq!(resolved + pending, 18);
    assert!(
        past_due.is_empty(),
        "Spark CX rows missing tests past milestone exit:\n{}",
        past_due.join("\n")
    );
}

#[test]
fn cx_spark_claims_rejected() {
    // CX-222: claim Omega_3 <= 1.1 for DOF 18 and 35 mixed 90:10 -> rejected (actual 4.496)
    let p90 = r(9, 10);
    let p10 = r(1, 10);
    let actual_w3 = omega_p_exact(18, 35, &p90, &p10, 3);
    let claimed_w3 = r(11, 10);
    assert!(actual_w3 > claimed_w3, "CX-222 claim must be rejected");
    assert!(actual_w3 > r(44, 10) && actual_w3 < r(46, 10));

    // CX-223: claim Mac GPU speeds campaign by 1.5x at g = 0.204 -> rejected (1.256, share <= 0.30)
    let g = r(204, 1000);
    let actual_ceiling = ri(1) / (ri(1) - g);
    let claimed_speedup = r(3, 2);
    let mac_max_share = r(60, 100) / ri(2);
    assert!(
        actual_ceiling < claimed_speedup,
        "CX-223 claim must be rejected"
    );
    assert_eq!(mac_max_share, r(3, 10));

    // CX-227: claim dense directory is too large for 10x10x3 m interior at 2 cm -> rejected
    let slots = 63_i64 * 63 * 19;
    let bytes = slots * 4;
    let scene_bytes = 500_i64 * 500 * 150;
    assert_eq!(slots, 75_411);
    assert_eq!(bytes, 301_644);
    assert!(
        r(bytes, scene_bytes) < r(15, 1000),
        "CX-227 claim must be rejected"
    );

    // CX-232: claim a tile spans hundreds of steps (>= 100) -> rejected (bounded to 5..=20)
    let min_steps = 500_u64 / 100;
    let max_steps = 1000_u64 / 50;
    assert_eq!((min_steps, max_steps), (5, 20));
    assert!(
        max_steps < 100,
        "CX-232 hundreds-of-steps claim must be rejected"
    );
}

#[test]
fn cx_spark_controls_recorded() {
    let root = active_root();
    let scratch = scratch_dir("controls-recorded");
    stage_registry_tree(&root, &scratch);

    let pilots = load_pilots(&scratch).ok();
    let first = seed_tree(&scratch, pilots.as_ref()).expect("first seed_tree");
    assert!(
        first.validation.is_ok(),
        "seed validation errors: {:?}",
        first.validation.errors
    );
    let controls_after_first =
        fs::read(scratch.join(CONTROLS_PATH)).expect("read scratch controls");
    let second = seed_tree(&scratch, pilots.as_ref()).expect("second seed_tree");
    assert!(second.is_noop(), "second seeding must be a strict no-op");
    let controls_after_second =
        fs::read(scratch.join(CONTROLS_PATH)).expect("re-read scratch controls");
    assert_eq!(
        controls_after_first, controls_after_second,
        "second seeding must change zero bytes of controls.toml"
    );

    let join_rep = join_tree(&scratch, JoinOptions::default()).expect("join_tree");
    assert!(
        join_rep.is_ok(),
        "join_tree findings:\n{}",
        join_rep
            .findings
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n")
    );

    let (controls, _) = Controls::load(&scratch).expect("load seeded controls");
    let history = load_history(&scratch).expect("load control_history.ndjson");
    let statuses = evaluate_spark_control_history(&controls, &history)
        .unwrap_or_else(|errs| panic!("real control history failed:\n{}", errs.join("\n")));
    assert_eq!(statuses.len(), 18);
    for b in SPARK_CX_TABLE {
        let st = statuses.get(b.cx_id).expect("status present");
        if b.is_fact || b.cx_id == "CX-233" {
            assert_eq!(st, "obligation", "{}: must report obligation", b.cx_id);
        } else {
            assert!(
                st.starts_with("caught") || st.starts_with("never run"),
                "{}: unexpected status `{st}`",
                b.cx_id
            );
        }
    }

    // Negative control: synthetic `missed` history line for a runnable Spark control MUST fail.
    let runnable_ctrl = controls
        .all()
        .iter()
        .find(|c| c.seed == "CX-218" && c.state == ControlState::Runnable)
        .expect("CX-218 seeded runnable control");
    let synthetic_line = format!(
        "{{\"commit\":\"00000000\",\"date\":\"2026-12-18\",\"gate\":\"INT-FNP-01\",\"id\":\"{}\",\"outcome\":\"missed\",\"receipt\":\"rcpt:synthetic\",\"session\":\"synthetic\"}}\n",
        runnable_ctrl.id
    );
    let mut bad_history = history;
    bad_history
        .extend(parse_history_ndjson(&synthetic_line, "synthetic").expect("parse synthetic"));
    let err = evaluate_spark_control_history(&controls, &bad_history)
        .expect_err("synthetic missed history line must fail cx_spark_controls_recorded");
    assert!(
        err.iter()
            .any(|m| m.contains("CX-218") && m.contains("missed")),
        "expected missed finding for CX-218, got {err:?}"
    );
}

#[test]
fn cx_spark_printout() {
    let root = active_root();
    let rows = load_spark_rows(&root);
    let ws_tests = discover_workspace_test_symbols(&root);
    assert_eq!(rows.len(), 18);

    let mut lines = Vec::with_capacity(rows.len() + 2);
    lines.push("| CX | Shortcut | Breaking case | Rule | Test status |".to_owned());
    lines.push("|---|---|---|---|---|".to_owned());
    for row in &rows {
        let b = binding_for(&row.id).expect("binding");
        let resolved = b.tests.iter().any(|sym| {
            let short = sym.rsplit("::").next().unwrap_or(sym);
            ws_tests.contains(*sym) || ws_tests.contains(short)
        });
        let status = if resolved {
            "resolved".to_owned()
        } else {
            format!("pending ({})", b.owner_milestone)
        };
        lines.push(format!(
            "| {} | {} | {} | {} | {} |",
            row.id, row.shortcut, row.case, row.rule, status
        ));
    }

    // Verify generated printout reproduces the stored first four columns entry by entry.
    for (row, line) in rows.iter().zip(lines.iter().skip(2)) {
        let cols: Vec<&str> = line.trim_matches('|').split('|').map(str::trim).collect();
        assert_eq!(cols.len(), 5, "{}: expected 5 markdown columns", row.id);
        assert_eq!(cols[0], row.id);
        assert_eq!(cols[1], row.shortcut);
        assert_eq!(cols[2], row.case);
        assert_eq!(cols[3], row.rule);
        assert!(
            cols[4] == "resolved" || cols[4].starts_with("pending (M"),
            "{}: bad status `{}`",
            row.id,
            cols[4]
        );
    }
}

#[test]
fn check_fails_on_orphan_row() {
    let root = active_root();
    let mut rows = load_spark_rows(&root);
    let mut orphan = rows[0].clone();
    orphan.id = "CX-234".to_owned();
    rows.push(orphan);
    let errs = check_spark_table_coverage(&rows)
        .expect_err("synthetic 19th Spark row without table binding must fail");
    assert!(
        errs.iter()
            .any(|e| e.contains("CX-234") && e.contains("orphan")),
        "expected orphan error for CX-234, got {errs:?}"
    );
}
