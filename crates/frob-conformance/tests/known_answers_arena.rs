#![deny(unsafe_code)]

//! Known-answer registry suite for Arena (`N24-KA`, KA-594 to KA-623 + 8 late rows
//! `KA-ARENA-W1..KA-ARENA-E2`, Appendix M.23, §24.5–§24.23, `GATE-ARENA-03..15`, `GATE-QUAL-01..03`).
//!
//! Exercises the single live `crates/frob-conformance/registry/known_answers.toml`, the 38
//! Arena derivation files under `docs/derivations/` (13 per-row files in
//! `fixture-cart-sill-dock/`, 2 in `fixture-quad-split-grip/`, 23 per-fixture `arena-*.md`),
//! `allocations.toml`, `coverage_plan_time.toml`, `docs/gauntlet/known_answers*.md`, `idmap.json`,
//! `N38b-05` seeding (`seed_tree` + `join_tree`), and `BD-025` control validation.
//!
//! Supports `FROB_N24_KA_ROOT` / `FROB_KA_ROOT` / `FROB_CONFORMANCE_ROOT` for isolated E2E runs.

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::alloc::{
    ALLOCATIONS_PATH, AllocationLedger, RegistryKind, issue_pending, validate_ka_rows,
    validate_provisional_tags,
};
use frob_conformance::compendium::rat::Rat;
use frob_conformance::controls::{self, CONTROLS_PATH};
use frob_conformance::counterexamples::{
    CERTIFIERS_PATH, JoinOptions, RISKS_PATH, RULE_GATES_PATH, SAFETY_CATALOGUE_PATH,
    SEED_FINDINGS_PATH, SEED_MAP_PATH, SeedFindings, join_tree, seed_tree,
};
use frob_conformance::gates_v0::{GATES_PATH, GateRegistry};
use frob_conformance::known_answers::{
    COVERAGE_PLAN_TIME_PATH, CoveragePlanTime, Eligibility, ValidationOptions,
    check_changes_are_dated, check_printouts_match, format_registry_toml, format_row_toml,
    is_no_stated_control, load_and_validate, load_derivation_file, load_plan_time_seed,
    parse_and_validate, pending_ka_ranges, row_key, validate_rows,
};
use frob_conformance::pilots::PILOTS_PATH;
use frob_conformance::reasons::HarnessReason;
use frob_core::testkit::registry::{
    COUNTEREXAMPLES_PATH, Controls, KNOWN_ANSWERS_PATH, KnownAnswers, RELATIONS_PATH, Row,
    Tolerance,
};

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

const IDMAP_PATH: &str = "planning/fable/beads/integration/load_state/main/idmap.json";
const ARENA_FIRST: u64 = 594;
const ARENA_LAST: u64 = 623;

const LATE_SLUGS: &[&str] = &[
    "KA-ARENA-W1",
    "KA-ARENA-W2",
    "KA-ARENA-A1",
    "KA-ARENA-A2",
    "KA-ARENA-I1",
    "KA-ARENA-I2",
    "KA-ARENA-E1",
    "KA-ARENA-E2",
];

const NONE_STATED_IDS: &[&str] = &[
    "KA-602", "KA-603", "KA-604", "KA-605", "KA-608", "KA-609", "KA-611", "KA-613", "KA-614",
    "KA-617", "KA-621",
];

const GATELESS_STATED_IDS: &[&str] = &["KA-595", "KA-598", "KA-618"];

const ARENA_CARRIERS: &[&str] = &[
    "N24a-05", "N24a-07", "N24a-08", "N24a-09", "N24a-10", "N24a-11", "N24a-12", "N24a-16",
    "N24a-18", "N24a-20", "N24a-22", "N24a-28", "N24a-30", "N24a-33", "N24a-34", "N24a-37",
    "N24a-42", "N24b-04", "N24b-06", "N24b-07", "N24b-08", "N24b-09", "N24b-10", "N24b-11",
    "N24b-12", "N24b-13", "N24b-14", "N24b-15", "N24b-16", "N24b-17", "N24b-18", "N24b-19",
    "N24b-20", "N24b-21", "N24b-22", "N24b-23", "N24b-24", "N24b-25", "N24c-08", "N24c-10",
    "N24c-17", "N24c-18", "N24c-19", "N24c-22", "N24c-27", "N24c-28", "N24c-29", "N24c-31",
    "N24c-32", "N24c-37", "N24c-38", "BD-121", "BD-122", "BD-123", "BD-124", "BD-190", "BD-195",
    "BD-202", "BD-254", "BD-259", "BD-260", "BD-261", "BD-383",
];

fn active_root() -> PathBuf {
    for var in [
        "FROB_N24_KA_ROOT",
        "FROB_KA_ROOT",
        "FROB_REGISTRY_ROOT",
        "FROB_CONFORMANCE_ROOT",
    ] {
        if let Some(ov) = env::var_os(var)
            && !ov.is_empty()
        {
            return PathBuf::from(ov);
        }
    }
    frob_conformance::known_answers::workspace_root()
}

fn scratch_dir(label: &str) -> Result<PathBuf, String> {
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = base.join("frob-n24-ka").join(format!(
        "arena-{label}-{}-{nanos}-{seq}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).map_err(|e| format!("mkdir {}: {e}", dir.display()))?;
    Ok(dir)
}

fn copy_support_tree(src: &Path, dst: &Path) -> Result<(), String> {
    for rel in [
        "franken-stack.lock",
        "Cargo.toml",
        GATES_PATH,
        RISKS_PATH,
        RULE_GATES_PATH,
        COUNTEREXAMPLES_PATH,
        KNOWN_ANSWERS_PATH,
        CONTROLS_PATH,
        RELATIONS_PATH,
        CERTIFIERS_PATH,
        SAFETY_CATALOGUE_PATH,
        ALLOCATIONS_PATH,
        COVERAGE_PLAN_TIME_PATH,
        SEED_MAP_PATH,
        SEED_FINDINGS_PATH,
        PILOTS_PATH,
        "crates/frob-conformance/registry/constructions.toml",
        "crates/frob-conformance/registry/bets.toml",
        "crates/frob-conformance/registry/obligations.toml",
        "registries/decisions.toml",
        "registries/refusals.toml",
        "registries/invariants.toml",
    ] {
        let from = src.join(rel);
        if from.is_file() {
            let to = dst.join(rel);
            if let Some(parent) = to.parent() {
                fs::create_dir_all(parent)
                    .map_err(|e| format!("mkdir {}: {e}", parent.display()))?;
            }
            fs::copy(&from, &to).map_err(|e| format!("copy {rel}: {e}"))?;
        }
    }
    #[cfg(unix)]
    for dir_rel in ["docs", "receipts"] {
        let from = src.join(dir_rel);
        let to = dst.join(dir_rel);
        if from.is_dir() && !to.exists() {
            std::os::unix::fs::symlink(&from, &to)
                .map_err(|e| format!("symlink {dir_rel}: {e}"))?;
        }
    }
    Ok(())
}

fn truth_text(row: &Row) -> Result<&str, String> {
    row.truth
        .value
        .as_str()
        .ok_or_else(|| format!("row `{}` truth is not a string", row_key(row)))
}

fn validate_arena_completeness(rows: &[Row]) -> Result<(), String> {
    let by_key: BTreeMap<&str, &Row> = rows.iter().map(|r| (row_key(r), r)).collect();
    let none_set: BTreeSet<&str> = NONE_STATED_IDS.iter().copied().collect();

    for n in ARENA_FIRST..=ARENA_LAST {
        let id = format!("KA-{n}");
        let row = by_key
            .get(id.as_str())
            .ok_or_else(|| format!("missing Arena numbered row `{id}`"))?;
        if row
            .truth
            .value
            .as_str()
            .is_some_and(|s| s.trim().is_empty())
        {
            return Err(format!("row `{id}` has empty truth"));
        }
        if none_set.contains(id.as_str()) {
            if !is_no_stated_control(&row.control) {
                return Err(format!(
                    "plan-time none-stated row `{id}` unexpectedly carries control `{}`",
                    row.control.text
                ));
            }
        } else if row.control.text.trim().is_empty() || is_no_stated_control(&row.control) {
            return Err(format!(
                "row `{id}` states a control in N24-KA but `control.text` is empty or `none stated`"
            ));
        }
    }
    for &slug in LATE_SLUGS {
        let row = rows
            .iter()
            .find(|r| r.slug == slug)
            .ok_or_else(|| format!("missing Arena late row `{slug}`"))?;
        if row.control.text.trim().is_empty() || is_no_stated_control(&row.control) {
            return Err(format!(
                "late row `{slug}` states a control in N24-KA but `control.text` is empty"
            ));
        }
    }
    Ok(())
}

fn rat(num: i64, den: i64) -> Rat {
    Rat::new(num, den)
}

fn ln_gamma(z: f64) -> f64 {
    // Lanczos approximation (g = 7, 9 coefficients), accurate to ~1e-15 for z > 0.
    const P: [f64; 9] = [
        0.999_999_999_999_809_9,
        676.520_368_121_885_1,
        -1_259.139_216_722_402_8,
        771.323_428_777_653_1,
        -176.615_029_162_140_6,
        12.507_343_278_686_905,
        -0.138_571_095_265_720_12,
        9.984_369_578_019_572e-6,
        1.505_632_735_149_311_6e-7,
    ];
    let x = z - 1.0;
    let mut a = P[0];
    for (idx, &coeff) in P.iter().enumerate().skip(1) {
        a += coeff / (x + idx as f64);
    }
    let t = x + 7.5;
    0.5 * (2.0 * std::f64::consts::PI).ln() + (x + 0.5) * t.ln() - t + a.ln()
}

fn binom_cdf_le(k: usize, n: usize, p: f64) -> f64 {
    if p <= 0.0 {
        return 1.0;
    }
    if p >= 1.0 {
        return if k >= n { 1.0 } else { 0.0 };
    }
    let log_p = p.ln();
    let log_q = (1.0 - p).ln();
    let lg_n = ln_gamma((n + 1) as f64);
    let mut sum = 0.0;
    for j in 0..=k {
        let lp = lg_n - ln_gamma((j + 1) as f64) - ln_gamma((n - j + 1) as f64)
            + (j as f64) * log_p
            + ((n - j) as f64) * log_q;
        sum += lp.exp();
    }
    sum
}

fn clopper_pearson_upper(k: usize, n: usize, tail: f64) -> f64 {
    if k >= n {
        return 1.0;
    }
    if k == 0 {
        return 1.0 - tail.powf(1.0 / (n as f64));
    }
    let mut lo = 0.0_f64;
    let mut hi = 1.0_f64;
    for _ in 0..80 {
        let mid = 0.5 * (lo + hi);
        if binom_cdf_le(k, n, mid) > tail {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    hi
}

fn clopper_pearson_lower(k: usize, n: usize, tail: f64) -> f64 {
    if k == 0 {
        return 0.0;
    }
    if k >= n {
        return tail.powf(1.0 / (n as f64));
    }
    1.0 - clopper_pearson_upper(n - k, n, tail)
}

fn enumerate_clopper_pearson(n: usize, alpha: f64, delta: f64) -> (usize, usize, usize, usize) {
    let tail = alpha / 4.0;
    let lo_tbl: Vec<f64> = (0..=n).map(|k| clopper_pearson_lower(k, n, tail)).collect();
    let hi_tbl: Vec<f64> = (0..=n).map(|k| clopper_pearson_upper(k, n, tail)).collect();
    let mut pref_b = 0usize;
    let mut b_inf = 0usize;
    let mut tie = 0usize;
    let mut inc = 0usize;
    for a in 0..=n {
        for b in 0..=(n - a) {
            let diff_lo = lo_tbl[b] - hi_tbl[a];
            let diff_hi = hi_tbl[b] - lo_tbl[a];
            if diff_lo > delta {
                pref_b += 1;
            } else if diff_hi < -delta {
                b_inf += 1;
            } else if diff_lo >= -delta && diff_hi <= delta {
                tie += 1;
            } else {
                inc += 1;
            }
        }
    }
    (pref_b, b_inf, tie, inc)
}

fn rule_power(n: usize, p_b: f64, p_a: f64, alpha: f64, delta: f64) -> (f64, f64) {
    let tail = alpha / 4.0;
    let lo_tbl: Vec<f64> = (0..=n).map(|k| clopper_pearson_lower(k, n, tail)).collect();
    let hi_tbl: Vec<f64> = (0..=n).map(|k| clopper_pearson_upper(k, n, tail)).collect();
    let p_c = 1.0 - p_a - p_b;
    let lg_n = ln_gamma((n + 1) as f64);
    let mut prob_pb = 0.0_f64;
    let mut prob_tie = 0.0_f64;
    for a in 0..=n {
        if p_a == 0.0 && a > 0 {
            continue;
        }
        for b in 0..=(n - a) {
            if p_b == 0.0 && b > 0 {
                continue;
            }
            let c = n - a - b;
            if p_c == 0.0 && c > 0 {
                continue;
            }
            let diff_lo = lo_tbl[b] - hi_tbl[a];
            let diff_hi = hi_tbl[b] - lo_tbl[a];
            let is_pb = diff_lo > delta;
            let is_tie = !is_pb && diff_hi >= -delta && diff_lo >= -delta && diff_hi <= delta;
            if !is_pb && !is_tie {
                continue;
            }
            let mut lp = lg_n
                - ln_gamma((a + 1) as f64)
                - ln_gamma((b + 1) as f64)
                - ln_gamma((c + 1) as f64);
            if a > 0 {
                lp += (a as f64) * p_a.ln();
            }
            if b > 0 {
                lp += (b as f64) * p_b.ln();
            }
            if c > 0 {
                lp += (c as f64) * p_c.ln();
            }
            let prob = lp.exp();
            if is_pb {
                prob_pb += prob;
            }
            if is_tie {
                prob_tie += prob;
            }
        }
    }
    (prob_pb, prob_tie)
}

fn mat2_mul(a: [[f64; 2]; 2], b: [[f64; 2]; 2]) -> [[f64; 2]; 2] {
    [
        [
            a[0][0] * b[0][0] + a[0][1] * b[1][0],
            a[0][0] * b[0][1] + a[0][1] * b[1][1],
        ],
        [
            a[1][0] * b[0][0] + a[1][1] * b[1][0],
            a[1][0] * b[0][1] + a[1][1] * b[1][1],
        ],
    ]
}

fn mat2_expm(m: [[f64; 2]; 2]) -> [[f64; 2]; 2] {
    let norm = (m[0][0].abs() + m[0][1].abs()).max(m[1][0].abs() + m[1][1].abs());
    let s = if norm > 0.0 {
        ((norm.log2().ceil() as i32) + 2).max(0) as u32
    } else {
        0
    };
    let scale = 2.0_f64.powi(s as i32);
    let a = [
        [m[0][0] / scale, m[0][1] / scale],
        [m[1][0] / scale, m[1][1] / scale],
    ];
    let mut res = [[1.0, 0.0], [0.0, 1.0]];
    let mut term = [[1.0, 0.0], [0.0, 1.0]];
    for k in 1..=30 {
        term = mat2_mul(term, a);
        let kf = k as f64;
        term = [
            [term[0][0] / kf, term[0][1] / kf],
            [term[1][0] / kf, term[1][1] / kf],
        ];
        res = [
            [res[0][0] + term[0][0], res[0][1] + term[0][1]],
            [res[1][0] + term[1][0], res[1][1] + term[1][1]],
        ];
    }
    for _ in 0..s {
        res = mat2_mul(res, res);
    }
    res
}

fn spectral_radius_2x2(m: [[f64; 2]; 2]) -> f64 {
    let tr = m[0][0] + m[1][1];
    let det = m[0][0] * m[1][1] - m[0][1] * m[1][0];
    let disc = tr * tr - 4.0 * det;
    if disc >= 0.0 {
        let r = disc.sqrt();
        (0.5 * (tr + r)).abs().max((0.5 * (tr - r)).abs())
    } else {
        det.sqrt()
    }
}

// ============================================================================
// 1. arena_registry_loads
// ============================================================================

#[test]
fn arena_registry_loads() {
    let root = active_root();
    let opts = ValidationOptions::for_root(&root);
    let (ka, report) =
        load_and_validate(&root, &opts).expect("load and validate known_answers.toml");

    validate_arena_completeness(ka.all()).expect("Arena completeness");

    let by_key: BTreeMap<&str, &Row> = ka.all().iter().map(|r| (row_key(r), r)).collect();
    let rep_by_key: BTreeMap<&str, _> =
        report.rows.iter().map(|rr| (rr.key.as_str(), rr)).collect();

    // Verify all 30 numbered Arena rows KA-594..=KA-623 exist contiguously with valid derivations
    // and zero BoundaryOnly flags.
    let mut arena_count = 0usize;
    for n in ARENA_FIRST..=ARENA_LAST {
        let id = format!("KA-{n}");
        let row = by_key.get(id.as_str()).expect("numbered Arena row");
        arena_count += 1;
        assert!(!row.derivation.is_empty(), "{id} missing derivation");
        let deriv = load_derivation_file(&root, &row.derivation)
            .expect("parse derivation")
            .expect("derivation file exists");
        assert!(
            deriv.front_matter.serves_row(row),
            "{id} derivation `{}` does not list row",
            row.derivation
        );
        let rr = rep_by_key.get(id.as_str()).expect("row report");
        assert!(
            rr.flags.is_empty(),
            "{id} carried unexpected flags: {:?}",
            rr.flags
        );
        assert!(
            !rr.states.contains(&Eligibility::ObligationDerivation),
            "{id} has ObligationDerivation"
        );
    }

    // Verify all 8 late Arena rows exist in table order (by slug before issuance or issued block
    // numbers after issuance, keeping labels in `slug`).
    let late_rows: Vec<&Row> = LATE_SLUGS
        .iter()
        .map(|&slug| {
            ka.all()
                .iter()
                .find(|r| r.slug == slug)
                .unwrap_or_else(|| panic!("missing late Arena row `{slug}`"))
        })
        .collect();
    assert_eq!(late_rows.len(), 8);
    arena_count += late_rows.len();
    assert_eq!(arena_count, 38, "expected 30 numbered + 8 late Arena rows");

    for row in &late_rows {
        let rk = row_key(row);
        let deriv = load_derivation_file(&root, &row.derivation)
            .expect("parse late derivation")
            .expect("late derivation file exists");
        assert!(
            deriv.front_matter.serves_row(row),
            "{rk} derivation `{}` does not list row",
            row.derivation
        );
        let rr = rep_by_key.get(rk).expect("late row report");
        assert!(
            rr.flags.is_empty(),
            "{rk} carried unexpected flags: {:?}",
            rr.flags
        );
    }

    // Round-4 Review Note #1032 Note 2: KA-617 includes `strict` (BD-202 adjudicator) alongside
    // `referee` and `lockstep`.
    let ka617 = by_key.get("KA-617").expect("KA-617");
    assert_eq!(ka617.tier, "G3");
    assert_eq!(ka617.sites, vec!["referee", "strict", "lockstep"]);

    // Verify fixture layouts per N24-KA spec.
    for n in 602..=614 {
        let id = format!("KA-{n}");
        let row = by_key.get(id.as_str()).expect("fixture-1 row");
        assert_eq!(row.fixture, "cart-sill-dock", "{id}");
        assert!(
            row.derivation
                .starts_with("docs/derivations/fixture-cart-sill-dock/"),
            "{id} derivation `{}` must reside under fixture-cart-sill-dock/",
            row.derivation
        );
    }
    for n in [616u64, 617u64] {
        let id = format!("KA-{n}");
        let row = by_key.get(id.as_str()).expect("fixture-2 row");
        assert_eq!(row.fixture, "quad-split-grip", "{id}");
        assert!(
            row.derivation
                .starts_with("docs/derivations/fixture-quad-split-grip/"),
            "{id} derivation `{}` must reside under fixture-quad-split-grip/",
            row.derivation
        );
    }

    // Verify every Arena carrier bead key exists in idmap.json when checked on the live workspace.
    let idmap_path = root.join(IDMAP_PATH);
    if idmap_path.is_file() {
        let idmap_text = fs::read_to_string(&idmap_path).expect("read idmap.json");
        for &carrier in ARENA_CARRIERS {
            let needle = format!("\"{carrier}\"");
            assert!(
                idmap_text.contains(&needle),
                "Arena carrier `{carrier}` missing from {IDMAP_PATH}"
            );
        }
    }

    // Verify coverage_plan_time dated changes and byte-exact printouts on live workspace.
    if env::var_os("FROB_N24_KA_ROOT").is_none() {
        let plan = load_plan_time_seed(&root).expect("load plan_time_835.toml");
        let cov = CoveragePlanTime::load(&root).expect("load coverage_plan_time.toml");
        check_changes_are_dated(&cov, plan.all(), ka.all())
            .expect("coverage_plan_time dated changes must match live known_answers.toml");
        check_printouts_match(&root, ka.all(), &report)
            .expect("docs/gauntlet/known_answers*.md must match generated printouts byte-for-byte");
    }
}

// ============================================================================
// 2. arena_late_rows_in_block
// ============================================================================

#[test]
fn arena_late_rows_in_block() {
    let root = active_root();
    let ledger = AllocationLedger::load(&root).expect("load allocations.toml");

    // 1. Live allocations.toml holds the N24-KA count=8 block with exact tags in table order.
    let n24_blocks: Vec<_> = ledger
        .blocks
        .iter()
        .filter(|b| b.registry == RegistryKind::Ka && b.owner == "N24-KA")
        .collect();
    assert_eq!(n24_blocks.len(), 1, "expected exactly one N24-KA KA block");
    let req = n24_blocks[0];
    assert_eq!(req.count, 8);
    assert_eq!(req.tags, LATE_SLUGS);

    // 2. Live workspace must have zero past-due provisional tags at M0 (and M1 before issuance).
    validate_provisional_tags(&root, &ledger, "M0", &[])
        .expect("live repo must have zero M0 past-due provisional tags");

    // 3. Simulate issuance on an in-memory copy of the ledger & registry: map the 8 late rows to
    //    their issued block numbers in exact table order, keeping labels in `slug`.
    let mut issued_ledger = ledger.clone();
    let issue_rep =
        issue_pending(&mut issued_ledger, ALLOCATIONS_PATH).expect("issue pending blocks");
    let block = issued_ledger
        .blocks
        .iter()
        .find(|b| b.registry == RegistryKind::Ka && b.owner == "N24-KA")
        .expect("issued N24-KA block");
    let first = block.first.expect("issued first");
    let last = block.last.expect("issued last");
    assert_eq!(last - first + 1, 8);

    let tag_entries: Vec<_> = issue_rep
        .tag_table
        .iter()
        .filter(|e| e.owner == "N24-KA")
        .collect();
    if !tag_entries.is_empty() {
        assert_eq!(tag_entries.len(), 8);
        for (i, &slug) in LATE_SLUGS.iter().enumerate() {
            assert_eq!(tag_entries[i].tag, slug);
            assert_eq!(tag_entries[i].number, first + i as u64);
        }
    }

    let (ka, _) = KnownAnswers::load(&root).expect("load known_answers.toml");
    let mut mapped_rows: Vec<Row> = ka.all().to_vec();
    for (i, &slug) in LATE_SLUGS.iter().enumerate() {
        let row = mapped_rows
            .iter_mut()
            .find(|r| r.slug == slug)
            .expect("find late row");
        row.id = format!("KA-{}", first + i as u64);
    }
    let pending = pending_ka_ranges(&mapped_rows);
    validate_ka_rows(
        &issued_ledger,
        &mapped_rows,
        KNOWN_ANSWERS_PATH,
        true,
        Some(&pending),
    )
    .expect("mapped late rows inside issued N24-KA block must validate");

    // 4. Planted negative control: numbering a late row outside the issued block fails with
    //    `unallocated-number`.
    let mut bad_rows = mapped_rows.clone();
    let bad = bad_rows
        .iter_mut()
        .find(|r| r.slug == "KA-ARENA-E2")
        .expect("find KA-ARENA-E2");
    bad.id = format!("KA-{}", last + 50);
    let err = validate_ka_rows(
        &issued_ledger,
        &bad_rows,
        KNOWN_ANSWERS_PATH,
        true,
        Some(&pending),
    )
    .expect_err("unallocated late row number must be refused");
    assert_eq!(err.reason, HarnessReason::UnallocatedNumber);
}

// ============================================================================
// 3. arena_registry_rejects_duplicates_and_gaps
// ============================================================================

#[test]
fn arena_registry_rejects_duplicates_and_gaps() {
    let root = active_root();
    let (ka, _) = KnownAnswers::load(&root).expect("load known_answers.toml");
    let opts = ValidationOptions::for_root(&root);

    // (a) Duplicate KA-600 fails.
    let mut dup_rows = ka.all().to_vec();
    let ka600 = dup_rows
        .iter()
        .find(|r| r.id == "KA-600")
        .expect("KA-600")
        .clone();
    let pos600 = dup_rows
        .iter()
        .position(|r| r.id == "KA-600")
        .expect("pos KA-600");
    dup_rows.insert(pos600 + 1, ka600);
    let dup_toml = format_registry_toml(&dup_rows);
    assert!(
        parse_and_validate(dup_toml.as_bytes(), &opts).is_err(),
        "duplicate KA-600 must be rejected"
    );

    // (b) Gap (KA-611 removed) fails contiguity.
    let gap_rows: Vec<Row> = ka
        .all()
        .iter()
        .filter(|r| r.id != "KA-611")
        .cloned()
        .collect();
    assert!(
        validate_rows(&gap_rows, &opts).is_err(),
        "removing KA-611 must fail contiguity check"
    );

    // (c) Missing truth fails.
    let mut no_truth_rows = ka.all().to_vec();
    let ka594 = no_truth_rows
        .iter_mut()
        .find(|r| r.id == "KA-594")
        .expect("KA-594");
    ka594.truth.value = frob_core::registry::toml::Value::Str(String::new());
    assert!(
        validate_arena_completeness(&no_truth_rows).is_err(),
        "empty truth must fail completeness check"
    );

    // (d) Stated-control row with empty control.text fails completeness check.
    let mut no_ctrl_rows = ka.all().to_vec();
    let ka594c = no_ctrl_rows
        .iter_mut()
        .find(|r| r.id == "KA-594")
        .expect("KA-594");
    ka594c.control.text.clear();
    assert!(
        validate_arena_completeness(&no_ctrl_rows).is_err(),
        "stated-control row with empty control.text must be refused"
    );
}

// ============================================================================
// 4. derived_values_recompute
// ============================================================================

#[test]
fn derived_values_recompute() {
    let root = active_root();
    let (ka, _) = KnownAnswers::load(&root).expect("load known_answers.toml");
    let by_key: BTreeMap<&str, &Row> = ka.all().iter().map(|r| (row_key(r), r)).collect();

    // KA-594: normalization (exact rationals)
    let clear_m = rat(2, 100) / rat(1, 10);
    let clear_mm = rat(20, 1) / rat(100, 1);
    let therm = rat(3, 1) / rat(10, 1);
    assert_eq!(clear_m, rat(1, 5));
    assert_eq!(clear_mm, clear_m);
    assert_eq!(therm, rat(3, 10));
    assert!(clear_m < therm);
    let t594 = truth_text(by_key["KA-594"]).expect("KA-594 truth");
    assert!(t594.contains("0.2") && t594.contains("0.3"));

    // KA-595: joint stage accounting
    assert_eq!(rat(19, 20) * rat(19, 20), rat(361, 400));
    let t595 = truth_text(by_key["KA-595"]).expect("KA-595 truth");
    assert!(t595.contains("18 of 20") && t595.contains("19 of 20") && t595.contains("0.9025"));

    // KA-598: energy accounting
    assert_eq!(rat(10 + 20, 1), rat(30, 1));
    assert_eq!(rat(12 + 12, 2), rat(12, 1));
    let t598 = truth_text(by_key["KA-598"]).expect("KA-598 truth");
    assert!(t598.contains("30 J") && t598.contains("12 J"));

    // KA-602: mass roll-up & spin-inertia ratio 625/256 & pitch-up 2.69 deg
    let m_chassis = rat(5, 1);
    let m_payload = rat(22, 10);
    let m_rear = rat(2, 10);
    let r_a = rat(60, 1000);
    let r_b = rat(75, 1000);
    let r_ratio = r_b.clone() / r_a.clone();
    let r_ratio_sq = r_ratio.clone() * r_ratio.clone();
    let r_ratio_4 = r_ratio_sq.clone() * r_ratio_sq.clone();
    assert_eq!(r_ratio_sq, rat(25, 16));
    assert_eq!(r_ratio_4, rat(625, 256));
    let m_front_a = rat(2, 10);
    let m_front_b = m_front_a.clone() * r_ratio_sq.clone();
    assert_eq!(m_front_b, rat(5, 16));
    let m_a = m_chassis.clone()
        + m_payload.clone()
        + rat(2, 1) * m_rear.clone()
        + rat(2, 1) * m_front_a.clone();
    let m_b = m_chassis + m_payload + rat(2, 1) * m_rear + rat(2, 1) * m_front_b.clone();
    assert_eq!(m_a, rat(8, 1));
    assert_eq!(m_b, rat(8225, 1000));
    let i_a = rat(1, 2) * m_front_a * r_a.clone() * r_a.clone();
    let i_b = rat(1, 2) * m_front_b * r_b.clone() * r_b.clone();
    assert_eq!(i_a, rat(36, 100_000));
    assert_eq!(i_b.clone() / i_a.clone(), rat(625, 256));
    let pitch_deg = (15.0_f64 / 320.0_f64).asin().to_degrees();
    assert_eq!(format!("{pitch_deg:.2}"), "2.69");
    let t602 = truth_text(by_key["KA-602"]).expect("KA-602 truth");
    assert!(
        t602.contains("8.000 kg")
            && t602.contains("8.225 kg")
            && t602.contains("625/256")
            && t602.contains("2.69")
    );

    // KA-603: tread force cap 40 N and 32 N
    let kt = rat(2, 10);
    let imax = rat(6, 1);
    assert_eq!(
        rat(2, 1) * kt.clone() * imax.clone() / r_a.clone(),
        rat(40, 1)
    );
    assert_eq!(
        rat(2, 1) * kt.clone() * imax.clone() / r_b.clone(),
        rat(32, 1)
    );

    // KA-604: force slopes 222.22, 142.22, gain 3.125
    let kw = rat(2, 1);
    let slope_a = rat(2, 1) * kt.clone() * kw.clone() / (r_a.clone() * r_a.clone());
    let slope_b = rat(2, 1) * kt.clone() * kw.clone() / (r_b.clone() * r_b.clone());
    assert_eq!(slope_a, rat(2000, 9));
    assert_eq!(slope_b, rat(1280, 9));
    assert_eq!(format!("{:.2}", 2000.0_f64 / 9.0), "222.22");
    assert_eq!(format!("{:.2}", 1280.0_f64 / 9.0), "142.22");
    assert_eq!(kw * r_ratio_sq, rat(25, 8));

    // KA-605: lip lever x(60) = 36 exactly, x(75) = 40.694
    let r_a_mm = 60_i64;
    let h_mm = 12_i64;
    let x_a_sq = 2 * r_a_mm * h_mm - h_mm * h_mm;
    assert_eq!(x_a_sq, 1296);
    assert_eq!(rat(x_a_sq, 1).exact_sqrt(), Some(rat(36, 1)));
    let r_b_mm = 75_i64;
    let x_b_sq = 2 * r_b_mm * h_mm - h_mm * h_mm;
    assert_eq!(x_b_sq, 1656);
    let x_b_mm = (x_b_sq as f64).sqrt();
    assert_eq!(format!("{x_b_mm:.3}"), "40.694");

    // KA-606: front lift-off mu & fillets & torque
    assert_eq!(rat(36, 48), rat(3, 4));
    assert_eq!(format!("{:.4}", x_b_mm / 63.0), "0.6459");
    let fil_a = ((62.0_f64).powi(2) - (50.0_f64).powi(2)).sqrt() / 50.0;
    let fil_b = ((77.0_f64).powi(2) - (65.0_f64).powi(2)).sqrt() / 65.0;
    assert_eq!(format!("{fil_a:.4}"), "0.7332");
    assert_eq!(format!("{fil_b:.4}"), "0.6351");
    let g = rat(981, 100);
    let f0 = m_a.clone() * g.clone() / rat(2, 1);
    assert_eq!(f0, rat(3924, 100));
    let l_wb = rat(32, 100);
    let x_a = rat(36, 1000);
    let denom_a = rat(1, 1) + x_a.clone() / l_wb.clone();
    assert_eq!(denom_a, rat(11125, 10_000));
    let tau_a = 39.24 * 0.036 / 1.1125;
    assert_eq!(format!("{tau_a:.3}"), "1.270");
    assert_eq!(rat(2, 1) * kt * imax, rat(24, 10));

    // KA-607: rear pull-over 24/23 = 1.043, 0.887, B pull 34.2 N > 32 N
    let h = rat(12, 1000);
    assert_eq!(l_wb.clone() - x_a - h.clone() * rat(3, 4), rat(275, 1000));
    let mu_0 = rat(3, 4) * rat(32, 55) / rat(23, 55);
    assert_eq!(mu_0, rat(24, 23));
    assert_eq!(format!("{:.3}", 24.0_f64 / 23.0), "1.043");
    let mu_04 = 0.75 * (32.0 / 55.0 - 0.04) / (23.0 / 55.0 + 0.04);
    assert_eq!(format!("{mu_04:.3}"), "0.887");
    let h_b = 0.75 * (9.81 * (0.4 * 0.32 + 7.2 * 0.16) / 0.275);
    assert_eq!(format!("{h_b:.1}"), "34.2");
    assert!(h_b > 32.0);

    // KA-608: creep-feasible set delta >= 22.99 mm (23.0 mm), share 1.13%
    let dmin = (0.75 * (32.0 / 55.0) - 0.95 * (23.0 / 55.0)) / (0.95 + 0.75);
    assert_eq!(format!("{:.2}", dmin * 1000.0), "22.99");
    assert_eq!(format!("{:.1}", dmin * 1000.0), "23.0");
    let b_hi = 0.04_f64;
    let area =
        (0.95 + 0.75) * (b_hi - dmin) - 0.75 * ((23.0 / 55.0 + b_hi) / (23.0 / 55.0 + dmin)).ln();
    let share_pct = 100.0 * area / ((0.95 - 0.35) * 0.08);
    assert_eq!(format!("{share_pct:.2}"), "1.13");

    // KA-609: lift vs kinetic energy
    let e_lift = f0 * h;
    assert_eq!(e_lift, rat(47_088, 100_000));
    assert_eq!(format!("{:.3}", 47_088.0 / 100_000.0), "0.471");
    let e_trans = rat(1, 2) * m_a * rat(3, 10) * rat(3, 10);
    let e_rot = rat(4, 1) * rat(1, 2) * i_a * rat(25, 1);
    assert_eq!(e_trans, rat(360, 1000));
    assert_eq!(e_rot, rat(18, 1000));
    assert!(e_trans + e_rot < e_lift);

    // KA-611: power ledger exact
    let i_blocked = rat(3, 1);
    let r_ohm = rat(1, 1);
    let p_blocked = i_blocked.clone() * i_blocked * r_ohm.clone();
    assert_eq!(p_blocked, rat(9, 1));
    assert_eq!(p_blocked / rat(24, 1), rat(3, 8));
    let i_regen = rat(-2, 1);
    let omega_rad = rat(50, 1);
    let k_e = rat(2, 10);
    let v_term = r_ohm.clone() * i_regen.clone() + k_e.clone() * omega_rad.clone();
    assert_eq!(v_term, rat(8, 1));
    let p_shaft = (k_e * i_regen.clone() * omega_rad).abs();
    let p_copper = i_regen.clone() * i_regen * r_ohm;
    let p_returned = v_term * rat(2, 1);
    assert_eq!(p_shaft, rat(20, 1));
    assert_eq!(p_copper, rat(4, 1));
    assert_eq!(p_returned, rat(16, 1));
    assert_eq!(p_shaft - p_copper, p_returned);

    // KA-612: Clopper-Pearson rule enumeration
    assert_eq!(
        enumerate_clopper_pearson(64, 0.05, 0.05),
        (521, 521, 0, 1103)
    );
    assert_eq!(
        enumerate_clopper_pearson(86, 0.05, 0.05),
        (1031, 1031, 1, 1765)
    );
    assert_eq!(
        enumerate_clopper_pearson(128, 0.05, 0.05),
        (2517, 2517, 4, 3347)
    );
    assert_eq!(
        enumerate_clopper_pearson(256, 0.05, 0.05),
        (11384, 11384, 39, 10346)
    );
    let pc64 = 1.0 - (0.05_f64 / 4.0).powf(1.0 / 64.0);
    assert_eq!(format!("{pc64:.4}"), "0.0662");
    assert_eq!(format!("{:.4}", 0.9_f64.powi(86) * 100.0), "0.0116");

    // KA-613: rule power table
    let (p64_1, _) = rule_power(64, 0.17, 0.0, 0.05, 0.05);
    let (p64_2, _) = rule_power(64, 0.25, 0.02, 0.05, 0.05);
    let (p64_3, _) = rule_power(64, 0.40, 0.02, 0.05, 0.05);
    assert_eq!(format!("{p64_1:.3}"), "0.117");
    assert_eq!(format!("{p64_2:.3}"), "0.406");
    assert_eq!(format!("{p64_3:.3}"), "0.962");
    let (p128_1, _) = rule_power(128, 0.17, 0.0, 0.05, 0.05);
    let (p128_2, _) = rule_power(128, 0.25, 0.02, 0.05, 0.05);
    let (_, t128) = rule_power(128, 0.02, 0.02, 0.05, 0.05);
    assert_eq!(format!("{p128_1:.3}"), "0.775");
    assert_eq!(format!("{p128_2:.3}"), "0.906");
    assert_eq!(format!("{t128:.3}"), "0.072");
    let (p256_1, _) = rule_power(256, 0.17, 0.0, 0.05, 0.05);
    let (_, t256) = rule_power(256, 0.02, 0.02, 0.05, 0.05);
    assert_eq!(format!("{p256_1:.4}"), "0.9975");
    assert_eq!(format!("{t256:.3}"), "0.427");

    // KA-614: standalone equivalence 1 - 0.05^(1/64) = 0.0457
    let eq64 = 1.0 - 0.05_f64.powf(1.0 / 64.0);
    assert_eq!(format!("{eq64:.4}"), "0.0457");

    // KA-618: peeking DP (exact rational 13/256 after 8 looks, and f64 for 16, 32, 64)
    let mut dist_rat = vec![rat(1, 1)];
    let mut stopped_rat = rat(0, 1);
    for k in 1..=8usize {
        let mut next = vec![rat(0, 1); k + 1];
        for (s, p) in dist_rat.iter().enumerate() {
            if !p.is_zero() {
                let half = p.clone() * rat(1, 2);
                next[s] = next[s].clone() + half.clone();
                next[s + 1] = next[s + 1].clone() + half;
            }
        }
        let denom = 1_u64 << k;
        let mut tail = 0_u64;
        let mut comb = 1_u64;
        for s in (0..=k).rev() {
            tail += comb;
            if tail * 20 <= denom {
                stopped_rat = stopped_rat + next[s].clone();
                next[s] = rat(0, 1);
            } else {
                break;
            }
            if s > 0 {
                comb = comb * (s as u64) / ((k - s + 1) as u64);
            }
        }
        dist_rat = next;
    }
    assert_eq!(stopped_rat, rat(13, 256));

    let mut dist_f = vec![1.0_f64];
    let mut stopped_f = 0.0_f64;
    for k in 1..=64usize {
        let mut next = vec![0.0_f64; k + 1];
        for (s, &p) in dist_f.iter().enumerate() {
            if p > 0.0 {
                next[s] += 0.5 * p;
                next[s + 1] += 0.5 * p;
            }
        }
        let mut tail_p = 0.0_f64;
        let lg_k = ln_gamma((k + 1) as f64);
        let log_half = -(k as f64) * std::f64::consts::LN_2;
        for s in (0..=k).rev() {
            let term =
                (lg_k - ln_gamma((s + 1) as f64) - ln_gamma((k - s + 1) as f64) + log_half).exp();
            tail_p += term;
            if tail_p <= 0.05 + 1e-15 {
                stopped_f += next[s];
                next[s] = 0.0;
            } else {
                break;
            }
        }
        dist_f = next;
        match k {
            8 => assert_eq!(format!("{:.2}", stopped_f * 100.0), "5.08"),
            16 => assert_eq!(format!("{:.2}", stopped_f * 100.0), "8.76"),
            32 => assert_eq!(format!("{:.1}", stopped_f * 100.0), "12.9"),
            64 => assert_eq!(format!("{:.1}", stopped_f * 100.0), "17.4"),
            _ => {}
        }
    }

    // KA-619: telescoping level series in exact rational arithmetic for m = 1..=500
    let mut partial = rat(0, 1);
    for m in 1_i64..=500_i64 {
        partial = partial + rat(1, m * (m + 1));
        assert_eq!(partial, rat(m, m + 1), "telescoping sum failed at m={m}");
    }
    assert_eq!(partial, rat(500, 501));

    // KA-620: 14 constant-5% retries -> 51%
    let p14 = 1.0 - 0.95_f64.powi(14);
    assert_eq!((p14 * 100.0).round() as i32, 51);

    // KA-621: retry cost ratios, tie reachability, 478 preferring at n=64 request 1
    for &(req_i, exp_ratio, exp_tie_n) in &[
        (1_u64, "1.23", Some(99_usize)),
        (10_u64, "2.57", Some(178_usize)),
        (100_u64, "4.08", None),
        (500_u64, "5.15", Some(328_usize)),
    ] {
        let alpha_i = 0.05_f64 / ((req_i * (req_i + 1)) as f64);
        let ratio = (1.0 / alpha_i).ln() / (20.0_f64).ln();
        assert_eq!(format!("{ratio:.2}"), exp_ratio);
        if let Some(en) = exp_tie_n {
            let n_tie = ((alpha_i / 4.0).ln() / (0.95_f64).ln()).ceil() as usize;
            assert_eq!(n_tie, en);
        }
    }
    let (r1_pref, _, _, _) = enumerate_clopper_pearson(64, 0.025, 0.05);
    assert_eq!(r1_pref, 478);

    // KA-622: 123-campaign threshold Binomial(2000, 0.05)
    let p_ge_124 = 1.0 - binom_cdf_le(123, 2000, 0.05);
    let p_ge_123 = 1.0 - binom_cdf_le(122, 2000, 0.05);
    assert_eq!(format!("{p_ge_124:.4}"), "0.0095");
    assert_eq!(format!("{p_ge_123:.4}"), "0.0123");

    // Late rows: 52.5, 0.55, 25, 0.3486 (and 0.3731 signed), 0.0975, 0.0075, 0.1099, 0.0085, 0.9975
    assert_eq!(rat(50, 1) * rat(1, 4) + rat(50, 1) * rat(4, 5), rat(105, 2)); // 52.5
    assert_eq!((rat(40, 1) - rat(25, 2)) * rat(2, 100), rat(11, 20)); // 0.55
    assert_eq!(rat(2, 1) * rat(25, 2), rat(25, 1)); // 25
    let w2_unsigned = 0.5 * (0.25 + (0.25_f64 * 0.80_f64).sqrt());
    assert_eq!(format!("{w2_unsigned:.4}"), "0.3486");
    let x0 = (1.05_f64 / 6.4_f64).sqrt();
    let w2_signed = 0.25 * 0.5 + 0.8 * x0 - 0.8 * (0.5 - x0);
    assert_eq!(format!("{w2_signed:.4}"), "0.3731");

    let f_item = rat(1, 10);
    let mu_item = rat(5, 100);
    let mu_sq = mu_item.clone() * mu_item;
    let var_unif = f_item.clone() - mu_sq.clone();
    let var_star = f_item.clone() * f_item.clone() - mu_sq.clone();
    assert_eq!(var_unif, rat(975, 10_000));
    assert_eq!(var_star, rat(75, 10_000));
    assert_eq!(var_unif.clone() / var_star, rat(13, 1));
    let w_def = rat(1, 1) / (rat(9, 10) / f_item.clone() + rat(1, 10));
    assert_eq!(w_def, rat(10, 91));
    assert_eq!(format!("{:.4}", 10.0_f64 / 91.0), "0.1099");
    let var_def = f_item.clone() * w_def - mu_sq.clone();
    assert_eq!(var_def, rat(309, 36_400));
    assert_eq!(format!("{:.4}", 309.0_f64 / 36_400.0), "0.0085");
    let var_wrong = f_item * rat(10, 1) - mu_sq;
    assert_eq!(var_wrong, rat(9975, 10_000));
    assert_eq!(format!("{:.2}", 9975.0_f64 / 975.0), "10.23");
}

// ============================================================================
// 5. wheel_loop_spectral_radius
// ============================================================================

#[test]
fn wheel_loop_spectral_radius() {
    let j = 8.789_062_5e-4 + 2.0e-4; // 0.00107890625 kg*m^2
    let b = 0.002_f64;
    let l = 0.010_f64;
    let kt = 0.2_f64;
    let kw = 2.0_f64;
    let t = 0.010_f64;

    for &(c_gain, expected) in &[(4.0_f64, "0.9207"), (5.0_f64, "1.4820")] {
        let a = [[-b / j, kt / j], [0.0, -c_gain / l]];
        let at = [[a[0][0] * t, a[0][1] * t], [a[1][0] * t, a[1][1] * t]];
        let e = mat2_expm(at);
        let a_inv = [
            [1.0 / a[0][0], -a[0][1] / (a[0][0] * a[1][1])],
            [0.0, 1.0 / a[1][1]],
        ];
        let e_minus_i = [[e[0][0] - 1.0, e[0][1]], [e[1][0], e[1][1] - 1.0]];
        let g = mat2_mul(a_inv, e_minus_i);
        let b1 = c_gain / l;
        let gb0 = g[0][1] * b1;
        let gb1 = g[1][1] * b1;
        let phi = [[e[0][0] - kw * gb0, e[0][1]], [e[1][0] - kw * gb1, e[1][1]]];
        let rho = spectral_radius_2x2(phi);
        assert_eq!(
            format!("{rho:.4}"),
            expected,
            "c={c_gain}: spectral radius {rho}"
        );
    }

    // Scalar instantaneous-current maps
    let damped = (-b * t / j).exp() - (kt * kw / b) * (1.0 - (-b * t / j).exp());
    let undamped = 1.0 - kt * kw * t / j;
    assert_eq!(format!("{damped:.4}"), "-2.6917");
    assert_eq!(format!("{undamped:.4}"), "-2.7075");

    // Negative control: 0.5 ms explicit Euler updating current before wheel speed turns c=4 unstable
    let dt = 0.0005_f64;
    for &(c_gain, expected) in &[(5.0_f64, "1.854"), (4.0_f64, "1.497")] {
        let mut cols = [(0.0_f64, 0.0_f64); 2];
        for (idx, &(w0, i0)) in [(1.0_f64, 0.0_f64), (0.0_f64, 1.0_f64)].iter().enumerate() {
            let mut w = w0;
            let mut i = i0;
            let i_ref = -kw * w0;
            for _ in 0..20 {
                let i_new = i + dt * (c_gain * (i_ref - i)) / l;
                let w_new = w + dt * (kt * i_new - b * w) / j;
                w = w_new;
                i = i_new;
            }
            cols[idx] = (w, i);
        }
        let phi_e = [[cols[0].0, cols[1].0], [cols[0].1, cols[1].1]];
        let rho_e = spectral_radius_2x2(phi_e);
        assert_eq!(format!("{rho_e:.3}"), expected);
        assert!(rho_e > 1.0, "Euler current-before-speed must be unstable");
    }
}

// ============================================================================
// 6. capacity_table_fixture2
// ============================================================================

#[test]
fn capacity_table_fixture2() {
    let cases = [
        (40.0_f64, 0.0_f64, "0.525", "2.75"),
        (70.0_f64, 0.0_f64, "0.525", "4.81"),
        (40.0_f64, 12.0_f64, "0.690", "1.76"),
        (70.0_f64, 12.0_f64, "0.619", "4.25"),
        (40.0_f64, -12.0_f64, "0.360", "1.76"),
        (70.0_f64, -12.0_f64, "0.431", "4.25"),
    ];
    for &(w_mm, z_mm, exp_c, exp_yaw) in &cases {
        let ratio = (z_mm / w_mm).clamp(-0.5, 0.5);
        let c = 0.525 + 0.55 * ratio;
        let yaw_mm_per_n = 0.275 * (w_mm / 4.0 - (z_mm * z_mm) / w_mm);
        assert_eq!(format!("{c:.3}"), exp_c, "w={w_mm} z={z_mm}");
        assert_eq!(format!("{yaw_mm_per_n:.2}"), exp_yaw, "w={w_mm} z={z_mm}");
    }
}

// ============================================================================
// 7. chapter_table_maps_to_rows
// ============================================================================

#[test]
fn chapter_table_maps_to_rows() {
    let root = active_root();
    let (ka, _) = KnownAnswers::load(&root).expect("load known_answers.toml");
    let present: BTreeSet<&str> = ka.all().iter().map(row_key).collect();

    // All 11 rows of §24.16 (chapter's own known-answer table) mapped to Arena registry rows.
    let chapter_table: &[(&str, &[&str])] = &[
        (
            "Fixture 1, analytic layer",
            &[
                "KA-602", "KA-603", "KA-604", "KA-605", "KA-606", "KA-607", "KA-608", "KA-609",
                "KA-610", "KA-611",
            ],
        ),
        ("Fixture 1, rule enumeration", &["KA-612"]),
        ("Fixture 1, energy accounting", &["KA-598"]),
        ("Fixture 2, limiting model", &["KA-616"]),
        ("Slip metric", &["KA-599"]),
        ("Normalization", &["KA-594"]),
        ("Boundary comparator", &["KA-615"]),
        ("Online and offline agreement", &["KA-596"]),
        ("Peeking", &["KA-618"]),
        ("Joint stage accounting", &["KA-595"]),
        ("Level series", &["KA-619"]),
    ];
    assert_eq!(chapter_table.len(), 11);

    for &(entry_name, mapped_ids) in chapter_table {
        assert!(!mapped_ids.is_empty(), "{entry_name} maps to zero rows");
        for &id in mapped_ids {
            assert!(
                present.contains(id),
                "§24.16 entry `{entry_name}` maps to missing row `{id}`"
            );
        }
    }
}

// ============================================================================
// 8. negative_controls_registered
// ============================================================================

#[test]
fn negative_controls_registered() {
    let src = active_root();
    let ws = scratch_dir("seeded_controls").expect("scratch dir");
    copy_support_tree(&src, &ws).expect("copy support tree");

    // Seed twice to verify D0 idempotency.
    let _ = seed_tree(&ws, None).expect("seed_tree pass 1");
    let pass2 = seed_tree(&ws, None).expect("seed_tree pass 2");
    assert!(
        pass2.is_noop(),
        "second seeding pass must be a strict no-op"
    );

    // PO-GAUNT-03 join must pass cleanly.
    let join_rep = join_tree(&ws, JoinOptions::default()).expect("join_tree");
    assert!(
        join_rep.is_ok(),
        "PO-GAUNT-03 join failed:\n{}",
        join_rep.format_summary()
    );

    let (ka, report) =
        load_and_validate(&ws, &ValidationOptions::for_root(&ws)).expect("load seeded KA");
    let (ctrls, _) = Controls::load(&ws).expect("load seeded controls");
    let gates = GateRegistry::load(&ws).expect("load gates");
    let (seed_findings, _) = SeedFindings::load(&ws).expect("load seed findings");

    let ctrl_by_id: BTreeMap<&str, _> = ctrls.all().iter().map(|c| (c.id.as_str(), c)).collect();
    let ka_by_key: BTreeMap<&str, &Row> = ka.all().iter().map(|r| (row_key(r), r)).collect();
    let rep_by_key: BTreeMap<&str, _> =
        report.rows.iter().map(|rr| (rr.key.as_str(), rr)).collect();

    let none_set: BTreeSet<&str> = NONE_STATED_IDS.iter().copied().collect();
    let gateless_set: BTreeSet<&str> = GATELESS_STATED_IDS.iter().copied().collect();

    let mut arena_nc_ids = BTreeSet::new();
    let mut gated_stated_count = 0usize;
    let mut none_stated_count = 0usize;

    for n in ARENA_FIRST..=ARENA_LAST {
        let id = format!("KA-{n}");
        let row = ka_by_key[id.as_str()];
        let rr = rep_by_key[id.as_str()];

        if none_set.contains(id.as_str()) {
            none_stated_count += 1;
            assert!(is_no_stated_control(&row.control), "{id}");
            assert!(
                rr.states.contains(&Eligibility::ObligationControl),
                "{id} without stated control must be ObligationControl, got {:?}",
                rr.states
            );
        } else if gateless_set.contains(id.as_str()) {
            assert!(
                seed_findings.has_rule_without_gate(&id, ""),
                "gate-less stated row `{id}` must record explicit rule-without-gate finding"
            );
        } else {
            gated_stated_count += 1;
            assert!(
                !row.control.nc.is_empty(),
                "gated stated-control row `{id}` must have non-empty control.nc after seeding"
            );
            for nc_id in &row.control.nc {
                let c = ctrl_by_id
                    .get(nc_id.as_str())
                    .unwrap_or_else(|| panic!("{id} control `{nc_id}` missing from controls.toml"));
                assert!(!c.gate.is_empty(), "{id} -> {nc_id} has empty gate list");
                for g in &c.gate {
                    assert!(
                        gates.get(g).is_some(),
                        "{id} -> {nc_id} names unknown gate `{g}`"
                    );
                }
                if !row.owner.is_empty() && row.owner.starts_with("GATE-") {
                    assert!(
                        c.gate.iter().any(|g| g == &row.owner),
                        "{id} -> {nc_id} gates {:?} do not include owner `{}`",
                        c.gate,
                        row.owner
                    );
                }
                arena_nc_ids.insert(nc_id.clone());
            }
        }
    }

    assert_eq!(none_stated_count, 11);
    assert_eq!(gated_stated_count, 16);
    assert!(
        ka_by_key["KA-612"]
            .control
            .nc
            .iter()
            .any(|nc| nc == "NC-0398"),
        "KA-612 must link existing NC-0398"
    );
    let ka619_nc = &ka_by_key["KA-619"].control.nc[0];
    assert!(
        ctrl_by_id[ka619_nc.as_str()]
            .gate
            .iter()
            .any(|g| g == "GATE-QUAL-01"),
        "KA-619 must attach to GATE-QUAL-01 (not GATE-WSP-03)"
    );
    let ka623_nc = &ka_by_key["KA-623"].control.nc[0];
    let ka623_gates = &ctrl_by_id[ka623_nc.as_str()].gate;
    assert!(
        ka623_gates.iter().any(|g| g == "GATE-QUAL-02")
            && ka623_gates.iter().any(|g| g == "GATE-QUAL-03"),
        "KA-623 must attach to both GATE-QUAL-02 and GATE-QUAL-03, got {ka623_gates:?}"
    );

    // BD-025 control validation: zero findings on ANY Arena-seeded control.
    let all_findings = controls::validate_with_known_answers(&ctrls, None, &gates, Some(&ka), &ws);
    let arena_findings: Vec<_> = all_findings
        .into_iter()
        .filter(|f| arena_nc_ids.contains(&f.record))
        .collect();
    assert!(
        arena_findings.is_empty(),
        "BD-025 reported findings on Arena controls: {arena_findings:?}"
    );
}

// ============================================================================
// 9. shared_fixture_ka616_ka413
// ============================================================================

#[test]
fn shared_fixture_ka616_ka413() {
    let root = active_root();
    let (ka, _) = KnownAnswers::load(&root).expect("load known_answers.toml");
    let by_key: BTreeMap<&str, &Row> = ka.all().iter().map(|r| (row_key(r), r)).collect();

    let ka616 = by_key.get("KA-616").expect("KA-616");
    assert_eq!(ka616.fixture, "quad-split-grip");
    assert_eq!(
        ka616.derivation,
        "docs/derivations/fixture-quad-split-grip/ka-616.md"
    );
    if let Some(ka413) = by_key.get("KA-413") {
        assert_eq!(ka616.same_as, "KA-413");
        assert_eq!(ka616.fixture, ka413.fixture);
    } else {
        // While N18-KA (KA-413) has not landed yet, same_as must remain empty so validate_same_as
        // holds on every commit.
        assert_eq!(ka616.same_as, "");
    }

    // Scratch test: once KA-413 exists on fixture `quad-split-grip`, linking KA-616 -> KA-413
    // passes and is recognized as one of the 14 printed shared-fixture pairs; giving KA-616 a
    // second fixture name is refused with SameAsInvalid.
    let mut rows = ka.all().to_vec();
    if !rows.iter().any(|r| r.id == "KA-413") {
        let mut synthetic_413 = (*ka616).clone();
        synthetic_413.id = "KA-413".to_owned();
        synthetic_413.section = "§18".to_owned();
        synthetic_413.same_as = String::new();
        synthetic_413.tolerance = Tolerance::Gate("GATE-ARENA-06".to_owned());
        let insert_pos = rows
            .iter()
            .position(|r| r.id == "KA-525")
            .unwrap_or(rows.len());
        rows.insert(insert_pos, synthetic_413);
    }
    let r616 = rows.iter_mut().find(|r| r.id == "KA-616").expect("KA-616");
    r616.same_as = "KA-413".to_owned();

    let mut opts = ValidationOptions::for_root(&root);
    opts.check_contiguity = false;
    opts.check_second_files = false;
    let rep = validate_rows(&rows, &opts).expect("KA-616 -> KA-413 on same fixture must pass");
    assert!(
        rep.same_as
            .entries
            .iter()
            .any(|e| e.row_id == "KA-616" && e.target_id == "KA-413" && e.printed),
        "KA-616 -> KA-413 must be reported as a printed same_as pair"
    );

    // Giving KA-616 a different fixture name must be refused with SameAsInvalid.
    let r616_bad = rows.iter_mut().find(|r| r.id == "KA-616").expect("KA-616");
    r616_bad.fixture = "quad-split-grip-diverged".to_owned();
    let err =
        validate_rows(&rows, &opts).expect_err("KA-616 with mismatched fixture must be refused");
    assert_eq!(err.reason, Some(HarnessReason::SameAsInvalid));
}

// ============================================================================
// 10. no_chapter_file
// ============================================================================

#[test]
fn no_chapter_file() {
    let src = active_root();
    let ws = scratch_dir("chapter_file").expect("scratch dir");
    copy_support_tree(&src, &ws).expect("copy support tree");

    let rogue = ws.join("crates/frob-conformance/registry/known_answers/arena.toml");
    fs::create_dir_all(rogue.parent().expect("parent")).expect("mkdir known_answers");
    let (ka, _) = KnownAnswers::load(&src).expect("load KA");
    let ka594 = ka.all().iter().find(|r| r.id == "KA-594").expect("KA-594");
    fs::write(
        &rogue,
        format!(
            "schema = \"frob.gauntlet.known-answers/1\"\n\n{}",
            format_row_toml(ka594)
        ),
    )
    .expect("write rogue arena.toml");

    let mut opts = ValidationOptions::for_root(&ws);
    opts.check_second_files = true;
    let err = load_and_validate(&ws, &opts)
        .expect_err("known_answers/arena.toml must fail with ka-second-file");
    assert_eq!(err.reason, Some(HarnessReason::KaSecondFile));
    assert!(
        err.to_string().contains("arena.toml"),
        "error should name arena.toml: {err}"
    );
}

// ============================================================================
// 11. shared_fixture_ka914 (N24-KA's shared-fixture check for slug K41-33 / KA-914;
//     named with issued number KA-914 per N38a-40 Rule 5 `provisional-tag-past-due`)
// ============================================================================

#[test]
fn shared_fixture_ka914() {
    let root = active_root();
    let opts = ValidationOptions::for_root(&root);
    let (ka, report) = load_and_validate(&root, &opts).expect("load live known_answers.toml");

    let delivery_row = ka
        .all()
        .iter()
        .find(|r| r.slug == "K41-33")
        .expect("row with slug K41-33 (KA-914) must exist");
    assert_eq!(delivery_row.id, "KA-914");
    assert_eq!(delivery_row.same_as, "KA-602");
    assert_eq!(delivery_row.fixture, "cart-sill-dock");
    assert!(
        report.same_as.entries.iter().any(|e| e.row_id == "KA-914"
            && e.target_id == "KA-602"
            && e.fixture == "cart-sill-dock"),
        "same_as report must include KA-914 -> KA-602"
    );

    // Verify a file under docs/derivations/fixture-cart-sill-dock/ lists KA-914 in its front matter.
    let f1_ka602 = load_derivation_file(&root, "docs/derivations/fixture-cart-sill-dock/ka-602.md")
        .expect("parse fixture-cart-sill-dock/ka-602.md")
        .expect("fixture-cart-sill-dock/ka-602.md exists");
    assert!(
        f1_ka602.front_matter.serves_row(delivery_row),
        "docs/derivations/fixture-cart-sill-dock/ka-602.md must list KA-914 in front matter"
    );

    // Scratch negative control: removing KA-602 while KA-914 carries same_as = "KA-602" must be
    // refused by the loader with SameAsInvalid.
    let without_602: Vec<Row> = ka
        .all()
        .iter()
        .filter(|r| r.id != "KA-602")
        .cloned()
        .collect();
    let mut no_contig_opts = ValidationOptions::for_root(&root);
    no_contig_opts.check_contiguity = false;
    no_contig_opts.check_second_files = false;
    let err = validate_rows(&without_602, &no_contig_opts)
        .expect_err("KA-914 -> missing KA-602 must fail with SameAsInvalid");
    assert_eq!(err.reason, Some(HarnessReason::SameAsInvalid));

    // Verify KA-621's derivation file accepts a downstream row sharing its fixture (N39-KA).
    let ka621 = ka.all().iter().find(|r| r.id == "KA-621").expect("KA-621");
    let live_rep = validate_rows(ka.all(), &no_contig_opts)
        .expect("live registry must validate KA-621 shared fixture");
    if live_rep
        .same_as
        .entries
        .iter()
        .any(|e| e.target_id == "KA-621" && e.fixture == "arena-retry-cost")
    {
        assert!(live_rep.same_as.entries.iter().any(|e| {
            e.target_id == "KA-621" && e.fixture == "arena-retry-cost" && e.row_id == "KA-1015"
        }));
    } else {
        let mut with_alias = ka.all().to_vec();
        let mut alias = ka621.clone();
        alias.id = String::new();
        alias.slug = "arena-retry-downstream-probe".to_owned();
        alias.same_as = "KA-621".to_owned();
        alias.section = "§39".to_owned();
        alias.due = "M3".to_owned();
        with_alias.push(alias);
        let rep_alias = validate_rows(&with_alias, &no_contig_opts)
            .expect("KA-621 must accept downstream same_as row on fixture arena-retry-cost");
        assert!(
            rep_alias
                .same_as
                .entries
                .iter()
                .any(|e| e.row_id == "arena-retry-downstream-probe"
                    && e.target_id == "KA-621"
                    && e.fixture == "arena-retry-cost")
        );
    }
}
