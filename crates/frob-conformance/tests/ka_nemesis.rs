#![deny(unsafe_code)]

//! Nemesis known-answer registry unit tests (`N26-KA`, Appendix M.25, §26.3–§26.14,
//! `KA-659..=KA-669`).
//!
//! Operates strictly on real workspace registries and isolated scratch copies (zero mocks,
//! zero `unsafe`, D0 deterministic, never mutates committed files, never deletes files).

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::alloc::ALLOCATIONS_PATH;
use frob_conformance::compendium::rat::{Rat, r, ri};
use frob_conformance::controls::{
    CONTROLS_PATH, ControlReason, check_planted_value_against_row,
    load_and_validate_with_known_answers as load_and_validate_controls_with_ka,
    serialize_controls_file,
};
use frob_conformance::counterexamples::{
    CERTIFIERS_PATH, RISKS_PATH, RULE_GATES_PATH, SAFETY_CATALOGUE_PATH, SEED_FINDINGS_PATH,
    SEED_MAP_PATH, SeedMap, seed_tree,
};
use frob_conformance::gates_v0::{GATES_PATH, GateRegistry};
use frob_conformance::known_answers::{
    Eligibility, KNOWN_ANSWERS_PATH, ValidationOptions, check_printouts_match,
    control_obligations::{zero_failure_approx_floor_episodes, zero_failure_exact_episodes},
    format_registry_toml, is_boundary_only, is_no_stated_control, load_and_validate,
    load_derivation_file, parse_and_validate, scan_second_files,
};
use frob_conformance::pilots::load_register as load_pilots;
use frob_conformance::reasons::HarnessReason;
use frob_core::testkit::registry::{
    COUNTEREXAMPLES_PATH, ControlKind, Controls, Counterexamples, KnownAnswers, RELATIONS_PATH,
    Row, Safe, Tolerance,
};

const NEMESIS_START: u64 = 659;
const NEMESIS_END: u64 = 669;
const NEMESIS_COUNT: usize = 11;

/// Rows whose proof-obligation derivation files are owned by `N26b-16` (referenced here by path,
/// not restated by `N26-KA`).
const N26B16_DERIVATION_ROWS: [(&str, &str); 3] = [
    (
        "KA-664",
        "docs/derivations/nemesis/po-nemesis-04-zero-failure.md",
    ),
    (
        "KA-665",
        "docs/derivations/nemesis/po-nemesis-02-weight-bound.md",
    ),
    (
        "KA-669",
        "docs/derivations/nemesis/po-nemesis-03-coverage-certificate.md",
    ),
];

const DD_REFERENCE_SCRIPT: &str = "docs/derivations/nemesis/dd_reference.py";

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn active_root() -> PathBuf {
    for var in ["FROB_N26_KA_ROOT", "FROB_CONFORMANCE_ROOT"] {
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
        .join("frob-n26-ka")
        .join(format!("{tag}-{}-{seq}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn nemesis_rows(ka: &KnownAnswers) -> Vec<&Row> {
    ka.all()
        .iter()
        .filter(|row| {
            row.id
                .strip_prefix("KA-")
                .and_then(|s| s.parse::<u64>().ok())
                .is_some_and(|n| (NEMESIS_START..=NEMESIS_END).contains(&n))
        })
        .collect()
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
    let deriv_src = src.join("docs/derivations/nemesis");
    if deriv_src.is_dir() {
        let deriv_dst = dst.join("docs/derivations/nemesis");
        fs::create_dir_all(&deriv_dst).expect("create nemesis derivations dir");
        for entry in fs::read_dir(&deriv_src).expect("read nemesis derivations") {
            let p = entry.expect("dir entry").path();
            if p.is_file() {
                let name = p.file_name().expect("file name");
                fs::copy(&p, deriv_dst.join(name)).expect("copy derivation");
            }
        }
    }
    #[cfg(unix)]
    {
        let receipts_src = src.join("receipts");
        let receipts_dst = dst.join("receipts");
        if receipts_src.is_dir() && !receipts_dst.exists() {
            std::os::unix::fs::symlink(&receipts_src, &receipts_dst)
                .expect("symlink read-only receipts dir");
        }
    }
}

/// Directed-rounding positive `f64` interval `[lo, hi]` built on `f64::next_down`/`f64::next_up`
/// for certified enclosure of `(1 - p*)^n`.
#[derive(Debug, Clone, Copy)]
struct PosInterval {
    lo: f64,
    hi: f64,
}

impl PosInterval {
    fn mul(self, rhs: Self) -> Self {
        Self {
            lo: (self.lo * rhs.lo).next_down().max(0.0),
            hi: (self.hi * rhs.hi).next_up(),
        }
    }

    fn powu(mut self, mut exp: u64) -> Self {
        let mut acc = Self { lo: 1.0, hi: 1.0 };
        while exp > 0 {
            if exp & 1 == 1 {
                acc = acc.mul(self);
            }
            exp >>= 1;
            if exp > 0 {
                self = self.mul(self);
            }
        }
        acc
    }

    /// Certified enclosure of `1 - p_num / p_den` for small positive rational `p = p_num / p_den`.
    fn one_minus_rat(p_num: u64, p_den: u64) -> Self {
        let num = (p_den - p_num) as f64;
        let den = p_den as f64;
        let q = num / den;
        Self {
            lo: q.next_down().max(0.0),
            hi: q.next_up().min(1.0),
        }
    }
}

/// Standard-normal upper tail `P(Z > z) = 0.5 * erfc(z / sqrt(2))` evaluated via Laplace's
/// continued fraction for `erfc(x)` (`x = z / sqrt(2) > 0`), converging to full `f64` precision
/// for `z >= 2`.
fn std_normal_upper_tail(z: f64) -> f64 {
    assert!(z > 0.0, "upper tail helper requires z > 0");
    let x = z / std::f64::consts::SQRT_2;
    // Laplace's continued fraction:
    // erfc(x) = exp(-x^2) / (sqrt(pi) * (x + (1/2)/(x + (2/2)/(x + (3/2)/...))))
    // Backward recurrence from N = 80 downward converges to full f64 precision for x >= 1.4.
    let mut cf = 0.0_f64;
    for k in (1..=80).rev() {
        let a = 0.5 * f64::from(k);
        cf = a / (x + cf);
    }
    let erfc_x = (-(x * x)).exp() / (std::f64::consts::PI.sqrt() * (x + cf));
    0.5 * erfc_x
}

/// Pure-Rust Zeller `ddmin` matching `docs/derivations/nemesis/dd_reference.py`.
fn ddmin<T: Clone + Eq + Ord>(items: &[T], pred: impl Fn(&[T]) -> bool) -> (Vec<T>, Vec<Vec<T>>) {
    let mut cache: BTreeMap<Vec<T>, bool> = BTreeMap::new();
    let mut order: Vec<Vec<T>> = Vec::new();
    let mut test = |sub: &[T]| -> bool {
        let key = sub.to_vec();
        if let Some(&res) = cache.get(&key) {
            return res;
        }
        let res = pred(sub);
        cache.insert(key.clone(), res);
        order.push(key);
        res
    };

    let mut cur = items.to_vec();
    let mut n = 2usize;
    while cur.len() >= 2 {
        let k = cur.len();
        let q = k / n;
        let rem = k % n;
        let mut chunks: Vec<Vec<T>> = Vec::with_capacity(n);
        let mut idx = 0usize;
        for i in 0..n {
            let sz = q + usize::from(i >= n - rem);
            chunks.push(cur[idx..idx + sz].to_vec());
            idx += sz;
        }
        let mut reduced = false;
        for chunk in &chunks {
            if test(chunk) {
                cur = chunk.clone();
                n = 2;
                reduced = true;
                break;
            }
        }
        if reduced {
            continue;
        }
        if n > 2 {
            for i in 0..chunks.len() {
                let mut comp = Vec::with_capacity(k);
                for (j, ch) in chunks.iter().enumerate() {
                    if j != i {
                        comp.extend(ch.iter().cloned());
                    }
                }
                if test(&comp) {
                    cur = comp;
                    n = (n - 1).max(2);
                    reduced = true;
                    break;
                }
            }
        }
        if reduced {
            continue;
        }
        if n == cur.len() {
            break;
        }
        n = cur.len().min(2 * n);
    }
    (cur, order)
}

fn ddmin_with_pair_check<T: Clone + Eq + Ord>(
    items: &[T],
    pred: impl Fn(&[T]) -> bool,
) -> (Vec<T>, Vec<T>, Vec<Vec<T>>) {
    let (dd_res, mut order) = ddmin(items, &pred);
    let mut cache: BTreeMap<Vec<T>, bool> = order.iter().map(|k| (k.clone(), pred(k))).collect();
    let mut test = |sub: &[T]| -> bool {
        let key = sub.to_vec();
        if let Some(&res) = cache.get(&key) {
            return res;
        }
        let res = pred(sub);
        cache.insert(key.clone(), res);
        order.push(key);
        res
    };

    let mut best = dd_res.clone();
    if items.len() <= 12 {
        for item in items {
            let single = [item.clone()];
            if test(&single) && 1 < best.len() {
                best = single.to_vec();
            }
        }
        for i in 0..items.len() {
            for j in (i + 1)..items.len() {
                let pair = [items[i].clone(), items[j].clone()];
                if test(&pair) && 2 < best.len() {
                    best = pair.to_vec();
                }
            }
        }
    }
    (dd_res, best, order)
}

/// Dynamic resolution status computed by `owner_paths_exist` (never stored in `known_answers.toml`).
#[derive(Debug, Clone, PartialEq, Eq)]
enum OwnerPathStatus {
    Resolved(String),
    Planned,
}

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.filter_map(Result::ok).map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            if path
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|n| matches!(n, "target" | ".git" | "node_modules"))
            {
                continue;
            }
            collect_rs_files(&path, out);
        } else if path.extension().and_then(|s| s.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

fn scan_owner_paths(root: &Path, rows: &[&Row]) -> BTreeMap<String, OwnerPathStatus> {
    let mut rs_files = Vec::new();
    collect_rs_files(&root.join("crates"), &mut rs_files);
    let contents: Vec<(String, String)> = rs_files
        .into_iter()
        .filter_map(|p| {
            let rel = p
                .strip_prefix(root)
                .ok()?
                .to_string_lossy()
                .replace('\\', "/");
            let text = fs::read_to_string(&p).ok()?;
            Some((rel, text))
        })
        .collect();

    let mut out = BTreeMap::new();
    for row in rows {
        let num = row.id.strip_prefix("KA-").expect("KA-nnn id");
        let fn_prefix = format!("fn ka_{num}_");
        let runner_tag = format!("ka:KA-{num}");
        let mut found: Option<String> = None;
        for (rel, text) in &contents {
            if text.contains(&fn_prefix) {
                found = Some(format!("{rel}::{fn_prefix}"));
                break;
            }
            if text.contains(&runner_tag) {
                found = Some(format!("{rel}::{runner_tag}"));
                break;
            }
        }
        out.insert(
            row.id.clone(),
            found.map_or(OwnerPathStatus::Planned, OwnerPathStatus::Resolved),
        );
    }
    out
}

#[test]
fn registry_loads_eleven_rows() {
    let root = active_root();
    assert!(
        scan_second_files(&root).is_ok(),
        "no second known-answer file (e.g. nemesis.toml) may exist"
    );

    let opts = ValidationOptions::for_root(&root);
    let (ka, report) =
        load_and_validate(&root, &opts).expect("N38a-12 loader accepts known_answers.toml");
    check_printouts_match(&root, ka.all(), &report)
        .expect("committed suite and coverage printouts must match known_answers.toml");

    let gates = GateRegistry::load(&root).expect("load gates.toml");
    let rows = nemesis_rows(&ka);
    assert_eq!(
        rows.len(),
        NEMESIS_COUNT,
        "expected exactly 11 Nemesis rows KA-659..=KA-669"
    );

    let n26b16_map: BTreeMap<&str, &str> = N26B16_DERIVATION_ROWS.into_iter().collect();

    for (idx, row) in rows.iter().enumerate() {
        let expected_id = format!("KA-{}", NEMESIS_START + idx as u64);
        assert_eq!(row.id, expected_id);
        assert!(
            !row.section.trim().is_empty(),
            "{expected_id} missing section"
        );
        assert!(
            gates.get(&row.owner).is_some(),
            "{expected_id} unknown owner gate `{}`",
            row.owner
        );
        assert!(
            !row.fixture.trim().is_empty(),
            "{expected_id} missing fixture"
        );
        assert!(
            row.same_as.is_empty(),
            "{expected_id} must have empty same_as"
        );
        assert!(!row.case.trim().is_empty(), "{expected_id} missing case");
        assert!(
            row.truth
                .value
                .as_str()
                .is_some_and(|s| !s.trim().is_empty()),
            "{expected_id} missing truth value"
        );
        assert!(!row.sites.is_empty(), "{expected_id} missing sites");
        assert!(
            row.derivation.starts_with("docs/derivations/nemesis/"),
            "{expected_id} derivation `{}` must live under docs/derivations/nemesis/",
            row.derivation
        );
        assert_eq!(row.label, "DESIGN", "{expected_id} label must be DESIGN");
        assert!(
            row.printed.is_empty(),
            "{expected_id} printed must be empty"
        );
        assert!(row.slug.is_empty(), "{expected_id} slug must be empty");

        let rrep = report
            .row(&row.id)
            .unwrap_or_else(|| panic!("missing RowReport for {expected_id}"));
        if let Some(&po_path) = n26b16_map.get(row.id.as_str()) {
            assert_eq!(
                row.derivation, po_path,
                "{expected_id} proof-obligation path"
            );
            // Owned by N26b-16: if not yet landed, loader marks ObligationDerivation honestly.
            if !root.join(&row.derivation).is_file() {
                assert!(
                    rrep.has_state(&Eligibility::ObligationDerivation),
                    "{expected_id} without N26b-16 file must report ObligationDerivation"
                );
            }
        } else {
            let df = load_derivation_file(&root, &row.derivation)
                .expect("parse derivation")
                .unwrap_or_else(|| panic!("{expected_id} missing derivation `{}`", row.derivation));
            assert!(
                df.front_matter.serves_row(row),
                "{expected_id} derivation `{}` does not list {expected_id}",
                row.derivation
            );
            assert!(
                !rrep.has_state(&Eligibility::ObligationDerivation),
                "{expected_id} must not report ObligationDerivation"
            );
        }
    }

    // Verify exact tolerance kinds specified by N26-KA.
    assert_eq!(ka.get("KA-659").unwrap().tolerance, Tolerance::Exact);
    assert_eq!(ka.get("KA-660").unwrap().tolerance, Tolerance::Exact);
    assert_eq!(
        ka.get("KA-661").unwrap().tolerance,
        Tolerance::Gate("GATE-NEMESIS-01".to_owned())
    );
    assert_eq!(ka.get("KA-662").unwrap().tolerance, Tolerance::Exact);
    assert_eq!(ka.get("KA-663").unwrap().tolerance, Tolerance::Exact);
    assert_eq!(ka.get("KA-664").unwrap().tolerance, Tolerance::Exact);
    assert_eq!(
        ka.get("KA-665").unwrap().tolerance,
        Tolerance::Gate("GATE-NEMESIS-04".to_owned())
    );
    assert_eq!(
        ka.get("KA-666").unwrap().tolerance,
        Tolerance::Gate("GATE-NEMESIS-05".to_owned())
    );
    assert_eq!(
        ka.get("KA-667").unwrap().tolerance,
        Tolerance::Gate("GATE-NEMESIS-05".to_owned())
    );
    assert_eq!(
        ka.get("KA-668").unwrap().tolerance,
        Tolerance::PrintedDigits(2)
    );
    assert_eq!(ka.get("KA-669").unwrap().tolerance, Tolerance::Exact);

    // Round-4 review notes applied:
    // Note 1: KA-661 names GATE-NEMESIS-02 in its control cell.
    assert!(
        ka.get("KA-661")
            .unwrap()
            .control
            .text
            .contains("GATE-NEMESIS-02"),
        "Round-4 note 1: KA-661 control cell must name GATE-NEMESIS-02"
    );
    // Note 2: KA-664 names both N38b-57 plants and GATE-GAUNT-01, and declares safe = "higher".
    let ka664 = ka.get("KA-664").unwrap();
    assert_eq!(ka664.safe, Some(Safe::Higher));
    for token in [
        "N38b-57:zf-one-short",
        "N38b-57:zf-level-not-spent",
        "GATE-GAUNT-01",
    ] {
        assert!(
            ka664.control.text.contains(token),
            "Round-4 note 2: KA-664 control cell must name `{token}`"
        );
    }

    // Registry's own negative control: removing a row's derivation file marks it ineligible.
    let mut rows_missing_deriv = ka.all().to_vec();
    rows_missing_deriv
        .iter_mut()
        .find(|r| r.id == "KA-666")
        .expect("KA-666")
        .derivation = "docs/derivations/nemesis/nonexistent-regenerated-truth.md".to_owned();
    let (_, missing_rep) =
        parse_and_validate(format_registry_toml(&rows_missing_deriv).as_bytes(), &opts)
            .expect("parse with missing derivation");
    let rep666 = missing_rep.row("KA-666").expect("KA-666 report");
    assert!(
        rep666.has_state(&Eligibility::ObligationDerivation) && !rep666.is_eligible(),
        "row with missing derivation file must be ineligible: ObligationDerivation"
    );
}

#[test]
fn numbers_are_append_only() {
    let root = active_root();
    let opts = ValidationOptions::for_root(&root);
    let (ka, _) = KnownAnswers::load(&root).expect("load known_answers.toml");

    // 1. Duplicated KA-660 is rejected with HarnessReason::Reused.
    let mut dup_rows = ka.all().to_vec();
    dup_rows
        .iter_mut()
        .find(|r| r.id == "KA-661")
        .expect("KA-661")
        .id = "KA-660".to_owned();
    let dup_err = parse_and_validate(format_registry_toml(&dup_rows).as_bytes(), &opts)
        .expect_err("duplicate KA-660 must be refused");
    assert_eq!(
        dup_err.reason,
        Some(HarnessReason::Reused),
        "duplicate KA-660 must return Reused, got {dup_err}"
    );

    // 2. Renumbered (out-of-order) fixture is rejected.
    let mut renum_rows = ka.all().to_vec();
    let pos_660 = renum_rows
        .iter()
        .position(|r| r.id == "KA-660")
        .expect("KA-660");
    let pos_661 = renum_rows
        .iter()
        .position(|r| r.id == "KA-661")
        .expect("KA-661");
    renum_rows.swap(pos_660, pos_661);
    let renum_err = parse_and_validate(format_registry_toml(&renum_rows).as_bytes(), &opts)
        .expect_err("renumbered/swapped KA-660 and KA-661 must be refused");
    assert!(
        renum_err.message.contains("ascending")
            || renum_err.message.contains("order")
            || renum_err.reason.is_some(),
        "unexpected renumber rejection message: {renum_err}"
    );
}

#[test]
fn no_chapter_file() {
    let root = active_root();
    scan_second_files(&root).expect("clean workspace must pass scan_second_files");

    let scratch = scratch_dir("second-file");
    stage_registry_tree(&root, &scratch);
    let planted = scratch.join("crates/frob-conformance/registry/known_answers/nemesis.toml");
    fs::create_dir_all(planted.parent().expect("parent")).expect("mkdir known_answers");
    fs::write(&planted, "schema = \"frob.gauntlet.known-answers/1\"\n")
        .expect("plant nemesis.toml");

    let scan_err = scan_second_files(&scratch)
        .expect_err("planted registry/known_answers/nemesis.toml must fail scan_second_files");
    assert_eq!(
        scan_err.reason,
        Some(HarnessReason::KaSecondFile),
        "expected KaSecondFile, got {scan_err}"
    );

    let opts = ValidationOptions::for_root(&scratch);
    let load_err = load_and_validate(&scratch, &opts)
        .expect_err("load_and_validate must reject planted registry/known_answers/nemesis.toml");
    assert_eq!(
        load_err.reason,
        Some(HarnessReason::KaSecondFile),
        "expected KaSecondFile from load_and_validate, got {load_err}"
    );
}

#[test]
fn due_milestones() {
    let root = active_root();
    let (ka, _) = KnownAnswers::load(&root).expect("load known_answers.toml");
    for n in NEMESIS_START..=NEMESIS_END {
        let id = format!("KA-{n}");
        let row = ka.get(&id).unwrap_or_else(|| panic!("missing {id}"));
        let expected = if n == 668 { "M4" } else { "M3" };
        assert_eq!(row.due, expected, "{id} due milestone");
    }
}

#[test]
fn derived_values() {
    // 1. KA-661 solvable trap: P(Z > 2.3263) * P(Z > 2.7478) = 0.01 * 0.003 = 3e-5.
    let p_z1 = std_normal_upper_tail(2.3263);
    let p_z2 = std_normal_upper_tail(2.7478);
    assert!((p_z1 - 0.01).abs() < 1e-5, "p_z1={p_z1}");
    assert!((p_z2 - 0.003).abs() < 1e-5, "p_z2={p_z2}");
    let p_trap = p_z1 * p_z2;
    assert!((p_trap - 3.0e-5).abs() < 1e-8, "p_trap={p_trap}");

    // 2. KA-662 box-cone traction & penetration pump.
    let f_circle = ri(10) * r(981, 100) * r(1, 2);
    assert_eq!(f_circle, r(4905, 100)); // 49.05 N
    // Exact rational square enclosure of sqrt(2) * 49.05 = 69.37 N (rounded to 2 d.p.):
    let diag_sq = ri(2) * f_circle.powu(2);
    assert!(r(69_365, 1000).powu(2) < diag_sq);
    assert!(diag_sq < r(69_375, 1000).powu(2));
    // Penetration recovery: 1 kg, 1 mm in 2 ms -> 0.5 m/s, 0.125 J; compliant 10^5 N/m -> 0.05 J.
    let v_pump = r(1, 1000) / r(2, 1000);
    assert_eq!(v_pump, r(1, 2));
    let e_kin = r(1, 2) * ri(1) * v_pump.powu(2);
    assert_eq!(e_kin, r(1, 8)); // 0.125 J
    let e_spring = r(1, 2) * ri(100_000) * r(1, 1000).powu(2);
    assert_eq!(e_spring, r(1, 20)); // 0.05 J

    // 3. KA-663 delta-debugging reference traces & pair-check bound.
    for (n, expected_counts) in [
        (8usize, [4usize, 16, 26]),
        (16, [5, 23, 41]),
        (32, [6, 30, 56]),
    ] {
        let items: Vec<usize> = (1..=n).collect();
        let targets: [Vec<usize>; 3] = [vec![2], vec![2, n - 1], vec![1, n / 2, n]];
        for (target, exp_cnt) in targets.iter().zip(expected_counts) {
            let (res, trace) = ddmin(&items, |sub| target.iter().all(|t| sub.contains(t)));
            assert_eq!(&res, target, "n={n} target={target:?}");
            assert_eq!(trace.len(), exp_cnt, "n={n} target={target:?}");
        }
    }
    let ord_items = ['a', 'c', 'd', 'e', 'b'];
    let ord_pred = |sub: &[char]| {
        (sub.contains(&'a') && sub.contains(&'b'))
            || (sub.contains(&'c') && sub.contains(&'d') && sub.contains(&'e'))
    };
    let (dd_res, pair_res, full_trace) = ddmin_with_pair_check(&ord_items, ord_pred);
    let (_, dd_only_trace) = ddmin(&ord_items, ord_pred);
    assert_eq!(dd_res, vec!['c', 'd', 'e']);
    assert_eq!(dd_only_trace.len(), 15);
    assert_eq!(pair_res, vec!['a', 'b']);
    assert_eq!(full_trace.len(), 20);
    assert_eq!(12 + (12 * 11) / 2, 78);

    // 4. KA-664 zero-failure counts by certified interval enclosure.
    for (p_den, delta_num, delta_den, expected_n) in [
        (10_000u64, 5u64, 100u64, 29_956u64),
        (100_000, 5, 100, 299_572),
        (1_000_000, 5, 100, 2_995_731),
        (10_000, 5, 11_000, 76_959),
    ] {
        let delta = delta_num as f64 / delta_den as f64;
        let p_star = 1.0 / p_den as f64;
        assert_eq!(zero_failure_exact_episodes(delta, p_star), expected_n);
        let base = PosInterval::one_minus_rat(1, p_den);
        let at_n_minus_1 = base.powu(expected_n - 1);
        let at_n = base.powu(expected_n);
        assert!(
            at_n_minus_1.lo > delta,
            "certified (1-p)^(n-1) > delta failed for n={expected_n}: lo={} delta={delta}",
            at_n_minus_1.lo
        );
        assert!(
            at_n.hi <= delta,
            "certified (1-p)^n <= delta failed for n={expected_n}: hi={} delta={delta}",
            at_n.hi
        );
    }

    // 5. KA-665 Gaussian tails and defensive mixture weights.
    let tail_one = std_normal_upper_tail(4.0);
    let tail_two = 2.0 * tail_one;
    assert_eq!(format!("{tail_one:.3e}"), "3.167e-5");
    assert_eq!(format!("{tail_two:.3e}"), "6.334e-5");
    let eps = 0.1_f64;
    let weight = |z: f64| 1.0 / (eps + (1.0 - eps) * (4.0 * z - 8.0).exp());
    assert_eq!(format!("{:.3}", weight(0.0)), "9.970");
    assert!((weight(2.0) - 1.0).abs() < 1e-12);
    assert_eq!(format!("{:.3e}", weight(4.0)), "3.727e-4");
    for z in [-10.0, -4.0, 0.0, 2.0, 4.0, 8.0] {
        assert!(weight(z) <= 1.0 / eps + 1e-12, "weight({z}) exceeded 1/eps");
    }

    // 6. KA-666 Gambler's ruin closed form in exact rational arithmetic.
    let ruin = |a: u32, b: u32| -> Rat {
        let ratio = r(3, 2);
        (ratio.powu(a) - ri(1)) / (ratio.powu(b) - ri(1))
    };
    let p_1_20 = ruin(1, 20);
    assert_eq!(format!("{:.3e}", p_1_20.to_f64()), "1.504e-4");
    let l12 = ruin(1, 2);
    let l24 = ruin(2, 4);
    let l48 = ruin(4, 8);
    let l816 = ruin(8, 16);
    let l1620 = ruin(16, 20);
    assert_eq!(l12, r(2, 5));
    assert_eq!(format!("{:.4}", l24.to_f64()), "0.3077");
    assert_eq!(format!("{:.4}", l48.to_f64()), "0.1649");
    assert_eq!(format!("{:.5}", l816.to_f64()), "0.03755");
    assert_eq!(format!("{:.4}", l1620.to_f64()), "0.1973");
    assert_eq!(l12 * l24 * l48 * l816 * l1620, p_1_20);

    // 7. KA-667 Good-Turing exact expectations in exact rational arithmetic.
    let modes = [r(1, 2), r(1, 4), r(1, 8), r(1, 16), r(1, 32), r(1, 32)];
    let mode_sum: Rat = modes.iter().cloned().fold(ri(0), |acc, p| acc + p);
    assert_eq!(mode_sum, ri(1));
    let en1_over_n: Rat = modes
        .iter()
        .map(|p| p.clone() * (ri(1) - p.clone()).powu(19))
        .fold(ri(0), |acc, v| acc + v);
    let unseen_mass: Rat = modes
        .iter()
        .map(|p| p.clone() * (ri(1) - p.clone()).powu(20))
        .fold(ri(0), |acc, v| acc + v);
    let distinct_ctrl: Rat = modes
        .iter()
        .map(|p| ri(1) - (ri(1) - p.clone()).powu(20))
        .fold(ri(0), |acc, v| acc + v)
        / ri(20);
    assert_eq!(format!("{:.4}", en1_over_n.to_f64()), "0.0635");
    assert_eq!(format!("{:.4}", unseen_mass.to_f64()), "0.0598");
    assert_eq!(format!("{:.3}", distinct_ctrl.to_f64()), "0.230");

    // 8. KA-668 screening audit exact binomial bounds vs approximation.
    let b30 = 1.0_f64 - 0.05_f64.powf(1.0 / 30.0);
    let b59 = 1.0_f64 - 0.05_f64.powf(1.0 / 59.0);
    let approx30 = (1.0_f64 / 0.05_f64).ln() / 30.0;
    assert_eq!(format!("{b30:.4}"), "0.0950");
    assert_eq!(format!("{b59:.4}"), "0.0495");
    assert_eq!(format!("{approx30:.4}"), "0.0999");

    // 9. KA-669 coverage certificate worked instance.
    let gains = [31i64, 22, 14, 9, 6, 4];
    let covered: i64 = gains.iter().sum();
    let opt_ub = covered + 12;
    assert_eq!(covered, 86);
    assert_eq!(opt_ub, 98);
    assert_eq!(
        format!("{:.0}%", 100.0 * (covered as f64) / (opt_ub as f64)),
        "88%"
    );
    assert_eq!(format!("{:.0}%", 100.0 * (1.0 - (-1.0_f64).exp())), "63%");
}

#[test]
fn ka_664_controls_unsafe_side() {
    let root = active_root();
    let (ka, _) = KnownAnswers::load(&root).expect("load known_answers.toml");
    let ka664 = ka.get("KA-664").expect("KA-664");
    assert_eq!(
        ka664.safe,
        Some(Safe::Higher),
        "KA-664 must declare safe = \"higher\""
    );

    // Every one-short control count strictly fails the bound in certified interval arithmetic.
    for (p_den, delta_num, delta_den, exact_n, one_short) in [
        (10_000u64, 5u64, 100u64, 29_956u64, 29_955u64),
        (100_000, 5, 100, 299_572, 299_571),
        (1_000_000, 5, 100, 2_995_731, 2_995_730),
        (10_000, 5, 11_000, 76_959, 76_958),
    ] {
        assert_eq!(one_short, exact_n - 1);
        let delta = delta_num as f64 / delta_den as f64;
        let base = PosInterval::one_minus_rat(1, p_den);
        let iv_short = base.powu(one_short);
        let iv_exact = base.powu(exact_n);
        assert!(iv_short.lo > delta, "n-1={one_short} must exceed delta");
        assert!(iv_exact.hi <= delta, "n={exact_n} must satisfy <= delta");
        if one_short == 29_955 {
            let mid = 0.5 * (iv_short.lo + iv_short.hi);
            assert_eq!(format!("{mid:.7}"), "0.0500041");
        }
    }

    // Tenth-request level-not-spent control (29,956 vs 76,959) strictly fails alpha_10 = 0.05/110.
    let alpha10 = 0.05_f64 / 110.0;
    let iv_unspent = PosInterval::one_minus_rat(1, 10_000).powu(29_956);
    assert!(iv_unspent.lo > alpha10);

    // Retired safe-side control 29,957 = floor(ln(1/0.05)/1e-4) >= 29,956 must be refused
    // `cannot-fail` with both numbers printed when offered as a live control on a scalar KA-664 row.
    assert_eq!(zero_failure_approx_floor_episodes(0.05, 1e-4), 29_957);
    let scalar_ka664_toml = r#"schema = "frob.gauntlet.known-answers/1"

[[ka]]
id = "KA-664"
section = "§26.9, §26.14"
owner = "GATE-NEMESIS-04"
fixture = "nemesis-zero-failure"
same_as = ""
case = "Zero-failure rule at delta = 0.05 for p* = 1e-4"
truth = { kind = "exact", value = 29956 }
tolerance = { kind = "exact" }
tier = "G0"
sites = ["host"]
control = { text = "Mutation N38b-57:zf-one-short: reports 29955 episodes", nc = [] }
derivation = "docs/derivations/nemesis/po-nemesis-04-zero-failure.md"
label = "DESIGN"
due = "M3"
printed = ""
slug = ""
safe = "higher"
"#;
    let scalar_ka = KnownAnswers::parse_str(scalar_ka664_toml, KNOWN_ANSWERS_PATH)
        .expect("parse scalar KA-664");
    let scalar_row = scalar_ka.get("KA-664").expect("scalar KA-664 row");

    // Safe-side 29957 rejected with CannotFail naming both 29957 and 29956.
    let err = check_planted_value_against_row("NC-9664", "29957", scalar_row)
        .expect_err("safe-side control 29957 must be rejected cannot-fail");
    assert_eq!(err.reason, ControlReason::CannotFail);
    assert!(
        err.detail.contains("29957") && err.detail.contains("29956"),
        "cannot-fail diagnostic must print both numbers, got: {}",
        err.detail
    );

    // End-to-end BD-025 control loader rejects safe-side 29957 and accepts unsafe-side 29955.
    let gates = GateRegistry::load(&root).expect("load gates.toml");
    let bad_ctrl_toml = r#"schema = "frob.gauntlet.controls/1"

[[control]]
id = "NC-9664"
seed = "KA-664"
gate = ["GATE-NEMESIS-04", "GATE-GAUNT-01"]
kind = "mutation"
target = "N38b-57:zf-approx-floor"
defect = "rounds ln(1/delta)/p* down to 29957"
expect = "KA-664 fails: reports 29957 episodes"
feature = "zf-approx-floor"
due = "M3"
state = "runnable"
"#;
    let findings = load_and_validate_controls_with_ka(
        bad_ctrl_toml,
        CONTROLS_PATH,
        None,
        &gates,
        Some(&scalar_ka),
        &root,
    )
    .expect_err("loader must refuse safe-side 29957");
    assert!(
        findings.iter().any(|f| {
            f.reason == ControlReason::CannotFail
                && f.detail.contains("29957")
                && f.detail.contains("29956")
        }),
        "expected CannotFail printing 29957 and 29956, got {findings:?}"
    );

    let good_ctrl_toml = bad_ctrl_toml
        .replace("zf-approx-floor", "zf-one-short")
        .replace("29957", "29955");
    load_and_validate_controls_with_ka(
        &good_ctrl_toml,
        CONTROLS_PATH,
        None,
        &gates,
        Some(&scalar_ka),
        &root,
    )
    .expect("unsafe-side one-short 29955 must be accepted by BD-025 loader");
}

#[test]
fn controls_stated_and_seeded() {
    let root = active_root();
    let (ka, _) = KnownAnswers::load(&root).expect("load known_answers.toml");
    let rows = nemesis_rows(&ka);
    assert_eq!(rows.len(), NEMESIS_COUNT);

    for row in &rows {
        assert!(
            !row.control.text.trim().is_empty(),
            "{}: control.text must be non-empty",
            row.id
        );
        assert!(
            !is_no_stated_control(&row.control),
            "{}: control must be stated",
            row.id
        );
        assert!(
            !is_boundary_only(&row.control),
            "{}: control must not be flagged boundary-only (`{}`)",
            row.id,
            row.control.text
        );
    }

    // Seed on an isolated scratch copy and verify idempotency + CX reuse + Round-4 notes.
    let scratch = scratch_dir("nemesis-seed");
    stage_registry_tree(&root, &scratch);
    let pilots = load_pilots(&scratch).ok();
    let first = seed_tree(&scratch, pilots.as_ref()).expect("first seed_tree");
    assert!(
        !first.newly_allocated_controls.is_empty(),
        "seeding Nemesis rows on scratch should allocate controls"
    );
    let second = seed_tree(&scratch, pilots.as_ref()).expect("second seed_tree");
    assert!(second.is_noop(), "second seed_tree must be a no-op");

    let (seeded_ka, _) = KnownAnswers::load(&scratch).expect("load seeded known_answers");
    let (seeded_cx, _) = Counterexamples::load(&scratch).expect("load seeded counterexamples");
    let (seeded_ctrls, _) = Controls::load(&scratch).expect("load seeded controls");
    let (seeded_map, _) = SeedMap::load(&scratch).expect("load seeded seed_map");
    let gates = GateRegistry::load(&scratch).expect("load gates");

    let mut nemesis_nc_ids: BTreeSet<String> = BTreeSet::new();
    for n in NEMESIS_START..=NEMESIS_END {
        let id = format!("KA-{n}");
        let row = seeded_ka.get(&id).expect("seeded Nemesis KA row");
        assert!(
            !row.control.nc.is_empty(),
            "{id}: control.nc must name at least one seeded control"
        );
        for nc in &row.control.nc {
            assert!(
                seeded_ctrls.get(nc).is_some(),
                "{id}: control.nc `{nc}` missing from controls.toml"
            );
            nemesis_nc_ids.insert(nc.clone());
        }
    }

    // Shared plant reuse: KA-660 reuses CX-289's control (point-robot oracle), no duplicate.
    let cx289 = seeded_cx.get("CX-289").expect("CX-289");
    assert!(
        cx289
            .plant
            .iter()
            .any(|p| p.id == "BD-271:nemesis-oracle-point-robot"),
        "CX-289 must declare BD-271:nemesis-oracle-point-robot"
    );
    let ka660 = seeded_ka.get("KA-660").expect("KA-660");
    let cx289_nc = seeded_map
        .get("CX-289", "BD-271:nemesis-oracle-point-robot")
        .expect("CX-289 point-robot plant nc in seed_map");
    assert_eq!(
        ka660.control.nc,
        vec![cx289_nc.to_owned()],
        "KA-660 must reuse CX-289's control with no second control"
    );
    assert_eq!(
        seeded_ctrls
            .all()
            .iter()
            .filter(|c| c.feature.as_deref() == Some("nemesis-oracle-point-robot"))
            .count(),
        1,
        "point-robot plant must not produce a second control"
    );

    // Shared plant reuse: KA-666 reuses CX-292's control (fork-same-key), no duplicate.
    let cx292 = seeded_cx.get("CX-292").expect("CX-292");
    assert!(
        cx292
            .plant
            .iter()
            .any(|p| p.id == "BD-277:nemesis-fork-same-key"),
        "CX-292 must declare BD-277:nemesis-fork-same-key"
    );
    let ka666 = seeded_ka.get("KA-666").expect("KA-666");
    let cx292_nc = seeded_map
        .get("CX-292", "BD-277:nemesis-fork-same-key")
        .expect("CX-292 fork-same-key plant nc in seed_map");
    assert_eq!(
        ka666.control.nc,
        vec![cx292_nc.to_owned()],
        "KA-666 must reuse CX-292's control with no second control"
    );
    assert_eq!(
        seeded_ctrls
            .all()
            .iter()
            .filter(|c| c.feature.as_deref() == Some("nemesis-fork-same-key"))
            .count(),
        1,
        "fork-same-key plant must not produce a second control"
    );

    // Round-4 note 1: KA-661's control attaches BOTH GATE-NEMESIS-01 and GATE-NEMESIS-02.
    let ka661 = seeded_ka.get("KA-661").expect("KA-661");
    let ka661_ctrl = seeded_ctrls
        .get(&ka661.control.nc[0])
        .expect("KA-661 control");
    assert!(
        ka661_ctrl.gate.iter().any(|g| g == "GATE-NEMESIS-01")
            && ka661_ctrl.gate.iter().any(|g| g == "GATE-NEMESIS-02"),
        "KA-661 seeded control must attach GATE-NEMESIS-01 and GATE-NEMESIS-02, got {:?}",
        ka661_ctrl.gate
    );

    // Round-4 note 2: KA-664 seeds both N38b-57 mutation controls with GATE-GAUNT-01 attached.
    let ka664 = seeded_ka.get("KA-664").expect("KA-664");
    assert_eq!(
        ka664.control.nc.len(),
        2,
        "KA-664 must seed exactly two controls (zf-one-short, zf-level-not-spent)"
    );
    for (nc_id, exp_target, exp_feat) in [
        (&ka664.control.nc[0], "N38b-57:zf-one-short", "zf-one-short"),
        (
            &ka664.control.nc[1],
            "N38b-57:zf-level-not-spent",
            "zf-level-not-spent",
        ),
    ] {
        let ctrl = seeded_ctrls.get(nc_id).expect("KA-664 control");
        assert_eq!(ctrl.seed, "KA-664");
        assert_eq!(ctrl.kind, ControlKind::Mutation);
        assert_eq!(ctrl.target, exp_target);
        assert_eq!(ctrl.feature.as_deref(), Some(exp_feat));
        assert_eq!(ctrl.due.as_deref(), Some("M3"));
        assert!(
            ctrl.gate.iter().any(|g| g == "GATE-GAUNT-01")
                && ctrl.gate.iter().any(|g| g == "GATE-NEMESIS-04"),
            "KA-664 control `{nc_id}` must attach GATE-GAUNT-01 and GATE-NEMESIS-04, got {:?}",
            ctrl.gate
        );
    }

    // All seeded Nemesis controls pass BD-025 validation (sorted by numeric NC id).
    let mut nem_controls: Vec<_> = nemesis_nc_ids
        .iter()
        .map(|id| seeded_ctrls.get(id).expect("control").clone())
        .collect();
    nem_controls.sort_by_key(|c| {
        c.id.strip_prefix("NC-")
            .and_then(|d| d.parse::<u64>().ok())
            .unwrap_or(u64::MAX)
    });
    let serialized = serialize_controls_file(&nem_controls);
    load_and_validate_controls_with_ka(
        &serialized,
        CONTROLS_PATH,
        None,
        &gates,
        Some(&seeded_ka),
        &scratch,
    )
    .unwrap_or_else(|findings| {
        let rendered: Vec<String> = findings.iter().map(ToString::to_string).collect();
        panic!(
            "BD-025 rejected seeded N26-KA controls:\n{}",
            rendered.join("\n")
        );
    });
}

#[test]
fn owner_paths_exist() {
    let root = active_root();
    let (ka, _) = KnownAnswers::load(&root).expect("load known_answers.toml");
    let rows = nemesis_rows(&ka);
    assert_eq!(rows.len(), NEMESIS_COUNT);

    // 1. Fixture workspace check: resolved via `fn ka_<nnn>_…` or runner `ka:KA-<nnn>`, rest planned.
    let fx = scratch_dir("owner-paths");
    let fx_tests = fx.join("crates/frob-nemesis/tests");
    let fx_src = fx.join("crates/frob-conformance/src");
    fs::create_dir_all(&fx_tests).expect("mkdir fx tests");
    fs::create_dir_all(&fx_src).expect("mkdir fx src");
    fs::write(
        fx_tests.join("nemesis_legality.rs"),
        "#[test]\nfn ka_659_planted_illegal_edit_refused() {}\n",
    )
    .expect("write fixture test");
    fs::write(
        fx_src.join("nemesis_runner.rs"),
        "pub const ENTRY: &str = \"ka:KA-660@host\";\n",
    )
    .expect("write fixture runner");

    let fx_status = scan_owner_paths(&fx, &rows);
    assert!(matches!(
        fx_status.get("KA-659"),
        Some(OwnerPathStatus::Resolved(_))
    ));
    assert!(matches!(
        fx_status.get("KA-660"),
        Some(OwnerPathStatus::Resolved(_))
    ));
    let planned_ids: Vec<&str> = fx_status
        .iter()
        .filter_map(|(id, st)| (*st == OwnerPathStatus::Planned).then_some(id.as_str()))
        .collect();
    assert_eq!(
        planned_ids,
        vec![
            "KA-661", "KA-662", "KA-663", "KA-664", "KA-665", "KA-666", "KA-667", "KA-668",
            "KA-669"
        ]
    );

    // 2. Real workspace check: computed dynamically (never stored in known_answers.toml),
    //    reported here and not asserted all-resolved until N26b-17.
    let live_status = scan_owner_paths(&root, &rows);
    assert_eq!(live_status.len(), NEMESIS_COUNT);
    let raw_toml = fs::read_to_string(root.join(KNOWN_ANSWERS_PATH)).expect("read raw toml");
    let nem_slice_start = raw_toml.find("id = \"KA-659\"").expect("KA-659 slice");
    let nem_slice_end = raw_toml.find("id = \"KA-680\"").unwrap_or(raw_toml.len());
    let nem_slice = &raw_toml[nem_slice_start..nem_slice_end];
    assert!(
        !nem_slice.contains("owner_status") && !nem_slice.contains("resolved ="),
        "resolved/planned status must never be stored in known_answers.toml"
    );
}

#[test]
fn delta_debugging_reference_script_pinned() {
    let root = active_root();
    let script_path = root.join(DD_REFERENCE_SCRIPT);
    assert!(script_path.is_file(), "missing {}", script_path.display());

    let src = fs::read_to_string(&script_path).expect("read dd_reference.py");
    assert!(
        !src.contains("import frob") && !src.contains("crates/frob"),
        "dd_reference.py must stay completely independent of frob-nemesis"
    );

    let out = Command::new("python3")
        .arg("-B")
        .arg(&script_path)
        .output()
        .expect("run dd_reference.py");
    assert!(
        out.status.success(),
        "dd_reference.py failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8(out.stdout).expect("utf-8 stdout");
    let expected = "\
n=8: counts=[4, 16, 26]
n=16: counts=[5, 23, 41]
n=32: counts=[6, 30, 56]
order-dep-ddmin: result=cde distinct=15 trace=ac,deb,a,c,d,eb,cdeb,ceb,cd,e,b,cdb,cde,de,ce
order-dep-pair-check: result=ab distinct=20
pair-check-bound-n12: 78
";
    assert_eq!(stdout, expected, "dd_reference.py pinned output mismatch");

    let doc = fs::read_to_string(root.join("docs/derivations/nemesis/delta-debugging.md"))
        .expect("read delta-debugging.md");
    assert!(
        doc.contains(expected.trim()),
        "delta-debugging.md must pin the exact output of dd_reference.py"
    );
}
