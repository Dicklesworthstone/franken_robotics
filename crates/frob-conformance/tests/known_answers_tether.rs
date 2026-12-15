#![deny(unsafe_code)]

//! Tether known-answer registry tests (`N32-KA`, KA-755..KA-766, Appendix M.31, §32.20).
//!
//! Covers every named test of the `N32-KA` test plan, independent exact/high-precision
//! recomputations (carrying STD-TEST's `ka_<nnn>_` bound prefix), derivation value-match
//! verification, milestone due-gating, `none stated` obligation enforcement, and the
//! `#[ignore]` E2E helper for `scripts/e2e/known_answers_tether.sh`.

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::compendium::rat::{Rat, r};
use frob_conformance::known_answers::derivation::load_derivation_file;
use frob_conformance::known_answers::validate::{
    Eligibility, RegistryReport, ValidationOptions, is_no_stated_control, load_and_validate,
    scan_second_files,
};
use frob_conformance::reasons::HarnessReason;
use frob_conformance::register::milestones::MilestoneId;
use frob_core::id::hash_blob;
use frob_core::registry::refusals::RefusalRegistry;
use frob_core::testkit::registry::{Controls, KNOWN_ANSWERS_PATH, KnownAnswers, Row, Tolerance};

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

const TETHER_START: u64 = 755;
const TETHER_END: u64 = 766;

struct ExpectedTetherKa {
    id: &'static str,
    section: &'static str,
    owner: &'static str,
    fixture: &'static str,
    tier: &'static str,
    sites: &'static [&'static str],
    due: MilestoneId,
    cx_seeds: &'static [&'static str],
    required_truth_tokens: &'static [&'static str],
    required_deriv_tokens: &'static [&'static str],
}

const EXPECTED_ROWS: &[ExpectedTetherKa] = &[
    ExpectedTetherKa {
        id: "KA-755",
        section: "§32.4, §32.20",
        owner: "GATE-TETHER-03",
        fixture: "tether-exit-codes",
        tier: "G1",
        sites: &["host"],
        due: MilestoneId::M0,
        cx_seeds: &[],
        required_truth_tokens: &[
            "FROB-REF-802",
            "FROB-REF-801",
            "FROB-REF-701",
            "FROB-REF-720",
            "FROB-REF-803",
        ],
        required_deriv_tokens: &[
            "FROB-REF-802:3",
            "FROB-REF-801:3",
            "FROB-REF-701:4",
            "FROB-REF-720:5",
            "FROB-REF-803:7",
        ],
    },
    ExpectedTetherKa {
        id: "KA-756",
        section: "§32.8.2, §32.20",
        owner: "GATE-TETHER-07",
        fixture: "tether-int53-boundary",
        tier: "G1",
        sites: &["host"],
        due: MilestoneId::M1,
        cx_seeds: &["CX-348"],
        required_truth_tokens: &["FROB-REF-808", "9,007,199,254,740,992"],
        required_deriv_tokens: &["9007199254740993", "9007199254740992"],
    },
    ExpectedTetherKa {
        id: "KA-757",
        section: "§32.20",
        owner: "",
        fixture: "tether-pair-accounting",
        tier: "G1",
        sites: &["host"],
        due: MilestoneId::M3,
        cx_seeds: &[],
        required_truth_tokens: &["a_only", "b_only", "unscored", "planned"],
        required_deriv_tokens: &["partition_exact=True"],
    },
    ExpectedTetherKa {
        id: "KA-758",
        section: "§32.11.2, §32.20",
        owner: "GATE-TETHER-10",
        fixture: "tether-mg1-two-class",
        tier: "G1",
        sites: &["daemon"],
        due: MilestoneId::M3,
        cx_seeds: &["CX-351"],
        required_truth_tokens: &["189", "324,090", "857", "2,001", "621", "806"],
        required_deriv_tokens: &["857.4", "2000.6", "620.9", "0.172", "3.45%"],
    },
    ExpectedTetherKa {
        id: "KA-759",
        section: "§32.20",
        owner: "GATE-TETHER-11",
        fixture: "tether-conformal-index-19",
        tier: "G0",
        sites: &["host"],
        due: MilestoneId::M0,
        cx_seeds: &[],
        required_truth_tokens: &["19th"],
        required_deriv_tokens: &["k_19_0.05=19", "k_18_0.05=None"],
    },
    ExpectedTetherKa {
        id: "KA-760",
        section: "§32.20",
        owner: "GATE-TETHER-13",
        fixture: "tether-alpha-telescoping",
        tier: "G0",
        sites: &["host"],
        due: MilestoneId::M0,
        cx_seeds: &[],
        required_truth_tokens: &["(n + 1)"],
        required_deriv_tokens: &["a1=1/40", "a2=1/120", "sum10=1/22"],
    },
    ExpectedTetherKa {
        id: "KA-761",
        section: "§32.20",
        owner: "GATE-TETHER-09",
        fixture: "tether-slot-share",
        tier: "G1",
        sites: &["host"],
        due: MilestoneId::M0,
        cx_seeds: &[],
        required_truth_tokens: &["192", "8,192", "2.34%"],
        required_deriv_tokens: &["share=3/128", "0.0234375", "2.34%"],
    },
    ExpectedTetherKa {
        id: "KA-762",
        section: "§32.20",
        owner: "GATE-TETHER-13",
        fixture: "tether-binomial-200",
        tier: "G0",
        sites: &["host"],
        due: MilestoneId::M0,
        cx_seeds: &[],
        required_truth_tokens: &["0.0183", "0.0275", "0.0357", "0.0432", "0.0504"],
        required_deriv_tokens: &[
            "0.0183,0.0275,0.0357,0.0432,0.0504",
            "a2_2=0.0425",
            "a2_3=0.0505",
            "p0=0.01828",
        ],
    },
    ExpectedTetherKa {
        id: "KA-763",
        section: "§32.7",
        owner: "GATE-TETHER-05",
        fixture: "tether-idempotent-admission",
        tier: "G4",
        sites: &["daemon"],
        due: MilestoneId::M1,
        cx_seeds: &["CX-345"],
        required_truth_tokens: &["idempotent_replay: true", "FROB-REF-803"],
        required_deriv_tokens: &["jobs=1", "charges=1", "FROB-REF-803:7"],
    },
    ExpectedTetherKa {
        id: "KA-764",
        section: "§32.8.1",
        owner: "GATE-TETHER-06",
        fixture: "tether-pinned-pagination",
        tier: "G4",
        sites: &["daemon"],
        due: MilestoneId::M1,
        cx_seeds: &["CX-346", "CX-347"],
        required_truth_tokens: &["{3, 4}"],
        required_deriv_tokens: &["p2=[3.0,4.0]", "cx346_offset=[2.0,3.0]"],
    },
    ExpectedTetherKa {
        id: "KA-765",
        section: "§32.10",
        owner: "GATE-TETHER-08",
        fixture: "tether-chunk-partition",
        tier: "G4",
        sites: &["daemon"],
        due: MilestoneId::M1,
        cx_seeds: &["CX-349", "CX-350"],
        required_truth_tokens: &["FROB-REF-810"],
        required_deriv_tokens: &["fixed_partition=True", "FROB-REF-810"],
    },
    ExpectedTetherKa {
        id: "KA-766",
        section: "§32.10",
        owner: "GATE-TETHER-08",
        fixture: "tether-terminal-receipt",
        tier: "G1",
        sites: &["daemon"],
        due: MilestoneId::M1,
        cx_seeds: &[],
        required_truth_tokens: &["planned"],
        required_deriv_tokens: &["conservation_exact=True"],
    },
];

const BUILTIN_CLAIMING_TESTS: &[&str] = &[
    "ka_755_exit_table_shape",
    "ka_756_double_rounding",
    "ka_757_pair_partition",
    "ka_758_closed_forms",
    "ka_759_index",
    "ka_760_telescoping_exact",
    "ka_761_share",
    "ka_762_binomial_bounds",
    "ka_762_zero_failures_closed_form",
];

fn workspace_root() -> PathBuf {
    for var in [
        "FROB_TETHER_KA_ROOT",
        "FROB_KA_ROOT",
        "FROB_CONFORMANCE_ROOT",
    ] {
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
    let n = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_nanos();
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "ka-tether-{tag}-{}-{n}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn load_live(ws: &Path) -> (KnownAnswers, RegistryReport) {
    let opts = ValidationOptions::for_root(ws);
    load_and_validate(ws, &opts).expect("load and validate known_answers.toml")
}

fn truth_text(row: &Row) -> String {
    row.truth.value.as_str().unwrap_or("").to_owned()
}

fn parse_milestone(raw: &str) -> Option<MilestoneId> {
    MilestoneId::parse(raw)
}

fn extract_python_block(md: &str) -> Option<String> {
    let marker = "```python\n";
    let start = md.find(marker)? + marker.len();
    let rest = &md[start..];
    let end = rest.find("\n```")?;
    Some(rest[..end].to_owned())
}

// ---------------------------------------------------------------------------
// Independent mathematical helpers (exact rational + high-precision bisection)
// ---------------------------------------------------------------------------

struct Mg1Cell {
    rho: Rat,
    fifo_s: Rat,
    prio_s: Rat,
    preempt_s: Rat,
    slowdown_pct: Rat,
}

fn compute_mg1_table() -> Vec<Mg1Cell> {
    // 90% jobs of 10 s, 10% jobs of 1,800 s (30 min).
    let p1 = r(9, 10);
    let p2 = r(1, 10);
    let s1 = r(10, 1);
    let s2 = r(1800, 1);
    let es = &(&p1 * &s1) + &(&p2 * &s2);
    let s1_sq = &s1 * &s1;
    let s2_sq = &s2 * &s2;
    let es2 = &(&p1 * &s1_sq) + &(&p2 * &s2_sq);
    assert_eq!(es, r(189, 1));
    assert_eq!(es2, r(324_090, 1));

    let two = r(2, 1);
    let one = r(1, 1);
    let hundred = r(100, 1);
    let rhos = [r(1, 2), r(7, 10), r(4, 5), r(9, 10)];
    let mut out = Vec::with_capacity(rhos.len());
    for rho in rhos {
        let lam = &rho / &es;
        let lam1 = &p1 * &lam;
        let rho1 = &lam1 * &s1;
        let w0 = &(&lam * &es2) / &two;
        let one_minus_rho = &one - &rho;
        let one_minus_rho1 = &one - &rho1;
        let fifo_s = &w0 / &one_minus_rho;
        let prio_s = &w0 / &one_minus_rho1;
        let preempt_s = &(&lam1 * &s1_sq) / &(&two * &one_minus_rho1);
        let slowdown_pct = &(&rho1 / &one_minus_rho1) * &hundred;
        out.push(Mg1Cell {
            rho,
            fifo_s,
            prio_s,
            preempt_s,
            slowdown_pct,
        });
    }
    out
}

fn verify_mg1_truth_cells(truth: &str) -> Result<(), String> {
    let table = compute_mg1_table();
    // Every printed integer wait in the M/G/1 truth text must agree with rounded exact values.
    let expected_printed_fifo = ["857", "2,001", "3,430", "7,716"];
    let expected_printed_prio = ["439", "621", "713", "806"];
    let expected_printed_pre = ["0.12", "0.17", "0.20", "0.22"];
    let expected_printed_slow = ["2.4%", "3.4%", "4.0%", "4.5%"];
    for (i, cell) in table.iter().enumerate() {
        let fifo = cell.fifo_s.to_f64().round() as i64;
        let prio = cell.prio_s.to_f64().round() as i64;
        let fifo_clean = expected_printed_fifo[i].replace(',', "");
        let prio_clean = expected_printed_prio[i].replace(',', "");
        if fifo.to_string() != fifo_clean {
            return Err(format!(
                "FIFO mismatch at index {i}: {fifo} != {fifo_clean}"
            ));
        }
        if prio.to_string() != prio_clean {
            return Err(format!(
                "priority mismatch at index {i}: {prio} != {prio_clean}"
            ));
        }
        if !truth.contains(expected_printed_fifo[i]) {
            return Err(format!(
                "KA-758 truth text missing expected FIFO cell `{}`",
                expected_printed_fifo[i]
            ));
        }
        if !truth.contains(expected_printed_prio[i]) {
            return Err(format!(
                "KA-758 truth text missing expected priority cell `{}`",
                expected_printed_prio[i]
            ));
        }
        if !truth.contains(expected_printed_pre[i]) {
            return Err(format!(
                "KA-758 truth text missing expected preempt-resume cell `{}`",
                expected_printed_pre[i]
            ));
        }
        if !truth.contains(expected_printed_slow[i]) {
            return Err(format!(
                "KA-758 truth text missing expected slowdown cell `{}`",
                expected_printed_slow[i]
            ));
        }
    }
    Ok(())
}

fn conformal_index(n: u64, alpha_num: u64, alpha_den: u64) -> Option<u64> {
    // k = ceil((n + 1) * (alpha_den - alpha_num) / alpha_den)
    let numer = (n + 1) * (alpha_den - alpha_num);
    let k = numer.div_ceil(alpha_den);
    (k <= n).then_some(k)
}

/// Exact binomial lower-tail sum `F(p; n, k) = sum_{j=0..=k} C(n, j) p^j (1-p)^(n-j)`
/// using exact integer binomial coefficients (`k <= 4`, `n = 200`, zero overflow in `u128`).
fn binomial_cdf(n: u32, k: u32, p: f64) -> f64 {
    let q = 1.0 - p;
    let mut sum = 0.0_f64;
    let mut comb: u128 = 1;
    for j in 0..=k {
        if j > 0 {
            comb = comb * u128::from(n - j + 1) / u128::from(j);
        }
        let term = (comb as f64) * p.powi(j as i32) * q.powi((n - j) as i32);
        sum += term;
    }
    sum
}

/// Unique root `p_U in (0, 1)` of `binomial_cdf(n, k, p) = alpha` by 100-step bisection.
fn clopper_pearson_upper(n: u32, k: u32, alpha: f64) -> f64 {
    let mut lo = 0.0_f64;
    let mut hi = 1.0_f64;
    for _ in 0..100 {
        let mid = 0.5 * (lo + hi);
        if binomial_cdf(n, k, mid) > alpha {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}

// ---------------------------------------------------------------------------
// Completeness & status evaluator (`known_answers_tether_complete`)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TetherRowVerdict {
    Pass,
    Obligation,
    NotYetDue,
}

impl TetherRowVerdict {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Obligation => "obligation",
            Self::NotYetDue => "not yet due",
        }
    }
}

#[derive(Debug, Clone)]
struct CompletenessReport {
    verdicts: BTreeMap<String, TetherRowVerdict>,
    failures: Vec<String>,
    due_count: usize,
    claimed_count: usize,
    passing_count: usize,
    controls_due_resolved: usize,
    controls_due_total: usize,
}

fn check_tether_ka_completeness(
    ka: &KnownAnswers,
    controls: &Controls,
    current_milestone: MilestoneId,
    claiming_tests: &[&str],
    recorded_passing: &BTreeSet<&str>,
) -> CompletenessReport {
    let mut verdicts = BTreeMap::new();
    let mut failures = Vec::new();
    let mut due_count = 0usize;
    let mut claimed_count = 0usize;
    let mut passing_count = 0usize;
    let mut controls_due_resolved = 0usize;
    let mut controls_due_total = 0usize;

    for exp in EXPECTED_ROWS {
        let Some(row) = ka.get(exp.id) else {
            failures.push(format!("{}: missing from known_answers.toml", exp.id));
            continue;
        };

        let num_part = exp.id.strip_prefix("KA-").unwrap_or("");
        let prefix = format!("ka_{num_part}_");
        let is_claimed = claiming_tests.iter().any(|t| t.starts_with(&prefix));
        if is_claimed {
            claimed_count += 1;
        }

        // A row may never be recorded passing before a `ka_<nnn>_` test claims it.
        if recorded_passing.contains(exp.id) && !is_claimed {
            failures.push(format!(
                "{}: recorded `pass` with no claiming `{prefix}*` test",
                exp.id
            ));
        }

        let row_due = parse_milestone(&row.due).unwrap_or(exp.due);
        if row_due > current_milestone {
            if recorded_passing.contains(exp.id) {
                failures.push(format!(
                    "{}: due at {:?} (ahead of {:?}) may not be recorded `pass`",
                    exp.id, row_due, current_milestone
                ));
            }
            verdicts.insert(exp.id.to_owned(), TetherRowVerdict::NotYetDue);
            continue;
        }

        due_count += 1;
        if !is_claimed {
            failures.push(format!(
                "{}: due at {:?} has no claiming `{prefix}*` test",
                exp.id, row_due
            ));
        }

        if is_no_stated_control(&row.control) {
            if recorded_passing.contains(exp.id) {
                failures.push(format!(
                    "{}: `none stated` control must report `obligation`, never `pass`",
                    exp.id
                ));
            }
            verdicts.insert(exp.id.to_owned(), TetherRowVerdict::Obligation);
            continue;
        }

        // Row is due and has a stated negative control: verify CX seeds resolve to caught controls.
        controls_due_total += 1;
        let mut all_caught = true;
        for &cx in exp.cx_seeds {
            if !row.control.text.contains(cx) {
                failures.push(format!(
                    "{}: control.text does not name expected seeding counterexample `{cx}`",
                    exp.id
                ));
                all_caught = false;
                continue;
            }
            let matching_caught = controls.all().iter().any(|c| {
                let seed_matches = c.seed == cx
                    || (!row.control.nc.is_empty() && row.control.nc.iter().any(|id| id == &c.id));
                let caught = c.last_seen.as_ref().is_some_and(|ls| ls.caught);
                seed_matches && caught
            });
            if !matching_caught {
                failures.push(format!(
                    "{}: due at {:?} has no caught registered control for seed `{cx}`",
                    exp.id, row_due
                ));
                all_caught = false;
            }
        }
        if all_caught {
            controls_due_resolved += 1;
            passing_count += 1;
            verdicts.insert(exp.id.to_owned(), TetherRowVerdict::Pass);
        } else {
            verdicts.insert(exp.id.to_owned(), TetherRowVerdict::Obligation);
        }
    }

    CompletenessReport {
        verdicts,
        failures,
        due_count,
        claimed_count,
        passing_count,
        controls_due_resolved,
        controls_due_total,
    }
}

fn verify_derivation_file_matches(
    ws: &Path,
    exp: &ExpectedTetherKa,
    row: &Row,
) -> Result<String, String> {
    let deriv_path = ws.join(&row.derivation);
    if !deriv_path.is_file() {
        return Err(format!(
            "{}: derivation missing at `{}`",
            exp.id, row.derivation
        ));
    }
    let df = load_derivation_file(ws, &row.derivation)
        .map_err(|e| format!("{}: parse derivation failed: {e}", exp.id))?
        .ok_or_else(|| format!("{}: derivation missing", exp.id))?;
    if !df.front_matter.serves_row(row) {
        return Err(format!(
            "{}: derivation front matter does not list `{}`",
            exp.id, exp.id
        ));
    }
    let body = fs::read_to_string(&deriv_path)
        .map_err(|e| format!("{}: read derivation failed: {e}", exp.id))?;
    let py = extract_python_block(&body)
        .ok_or_else(|| format!("{}: derivation lacks embedded ```python block", exp.id))?;

    let run_dir = scratch_dir("deriv-exec");
    let script = run_dir.join(format!("{}.py", exp.fixture));
    fs::write(&script, py.as_bytes()).map_err(|e| format!("write scratch py: {e}"))?;

    let o1 = Command::new("python3")
        .arg("-B")
        .arg(&script)
        .output()
        .map_err(|e| format!("spawn python3: {e}"))?;
    if !o1.status.success() {
        return Err(format!(
            "{}: derivation `{}` failed: {}",
            exp.id,
            row.derivation,
            String::from_utf8_lossy(&o1.stderr)
        ));
    }
    let o2 = Command::new("python3")
        .arg("-B")
        .arg(&script)
        .output()
        .map_err(|e| format!("spawn python3 pass 2: {e}"))?;
    if !o2.status.success() || o1.stdout != o2.stdout {
        return Err(format!(
            "{}: derivation `{}` is not deterministic across two runs",
            exp.id, row.derivation
        ));
    }
    let out = String::from_utf8_lossy(&o1.stdout).trim().to_owned();
    let truth = truth_text(row);
    for &tok in exp.required_truth_tokens {
        if !truth.contains(tok) {
            return Err(format!(
                "{}: registry truth missing `{tok}`: {truth}",
                exp.id
            ));
        }
    }
    for &tok in exp.required_deriv_tokens {
        if !out.contains(tok) {
            return Err(format!(
                "{}: derivation `{}` output missing expected value `{tok}` (got `{out}`)",
                exp.id, row.derivation
            ));
        }
    }
    Ok(out)
}

// ===========================================================================
// 1. twelve_rows_present & loader_reads_tether_rows
// ===========================================================================

#[test]
fn twelve_rows_present() {
    let ws = workspace_root();
    let (ka, _) = load_live(&ws);

    let tether_rows: Vec<&Row> = ka
        .all()
        .iter()
        .filter(|row| {
            row.id
                .strip_prefix("KA-")
                .and_then(|s| s.parse::<u64>().ok())
                .is_some_and(|n| (TETHER_START..=TETHER_END).contains(&n))
        })
        .collect();
    assert_eq!(
        tether_rows.len(),
        12,
        "expected exactly 12 Tether rows KA-755..=KA-766"
    );

    let expected_ids: Vec<String> = (TETHER_START..=TETHER_END)
        .map(|n| format!("KA-{n:03}"))
        .collect();
    let actual_ids: Vec<String> = tether_rows.iter().map(|r| r.id.clone()).collect();
    assert_eq!(actual_ids, expected_ids);
}

#[test]
fn loader_reads_tether_rows() {
    let ws = workspace_root();
    let (ka_direct, exists) = KnownAnswers::load(&ws).expect("STD-TEST KnownAnswers::load");
    assert!(exists, "known_answers.toml must exist");
    let (ka_valid, _) = load_live(&ws);

    for exp in EXPECTED_ROWS {
        let row = ka_direct
            .get(exp.id)
            .unwrap_or_else(|| panic!("KnownAnswers::get missing {}", exp.id));
        let valid_row = ka_valid
            .get(exp.id)
            .unwrap_or_else(|| panic!("validated KnownAnswers missing {}", exp.id));
        assert!(row.eq_values(valid_row));
        assert_eq!(row.section, exp.section, "{} section", exp.id);
        assert_eq!(row.owner, exp.owner, "{} owner", exp.id);
        assert_eq!(row.fixture, exp.fixture, "{} fixture", exp.id);
        assert!(row.same_as.is_empty(), "{} same_as empty", exp.id);
        assert_eq!(row.tier, exp.tier, "{} tier", exp.id);
        let expected_sites: Vec<String> = exp.sites.iter().map(|s| (*s).to_owned()).collect();
        assert_eq!(row.sites, expected_sites, "{} sites", exp.id);
        assert_eq!(
            row.derivation,
            format!("docs/derivations/{}.md", exp.fixture),
            "{} derivation path",
            exp.id
        );
        assert_eq!(row.label, "DESIGN", "{} label", exp.id);
        assert_eq!(
            parse_milestone(&row.due),
            Some(exp.due),
            "{} due milestone",
            exp.id
        );
        assert!(row.printed.is_empty(), "{} printed empty", exp.id);
        assert!(
            !matches!(row.tolerance, Tolerance::ToSet),
            "{} tolerance must not be to-set",
            exp.id
        );
    }

    assert_eq!(
        ka_direct.get("KA-758").expect("KA-758").tolerance,
        Tolerance::Rel("0.05".to_owned())
    );
    assert_eq!(
        ka_direct.get("KA-762").expect("KA-762").tolerance,
        Tolerance::PrintedDigits(4)
    );
}

// ===========================================================================
// 2. Independent arithmetic recomputations (`ka_<nnn>_` bound prefix)
// ===========================================================================

#[test]
fn ka_755_exit_table_shape() {
    let ws = workspace_root();
    let bytes =
        fs::read(ws.join("registries/refusals.toml")).expect("read registries/refusals.toml");
    let reg = RefusalRegistry::from_bytes(&bytes).expect("parse registries/refusals.toml");

    let cases: &[(&str, &str, u8)] = &[
        ("malformed", "FROB-REF-802", 3),
        ("unknown_verb", "FROB-REF-801", 3),
        ("over_budget", "FROB-REF-701", 4),
        ("unscoped", "FROB-REF-720", 5),
        ("conflicting_key", "FROB-REF-803", 7),
    ];
    for &(label, code, expected_exit) in cases {
        assert_ne!(expected_exit, 1, "exit 1 is never emitted on purpose");
        let entry = reg
            .lookup(code, "registries/refusals.toml")
            .unwrap_or_else(|e| panic!("{label}: refusal `{code}` missing: {e}"));
        assert_eq!(
            entry.exit, expected_exit,
            "{label} ({code}) exit code mismatch"
        );
    }
}

#[test]
fn ka_756_double_rounding() {
    let max_int53: u64 = (1_u64 << 53) - 1;
    let val: u64 = (1_u64 << 53) + 1;
    assert_eq!(max_int53, 9_007_199_254_740_991);
    assert_eq!(val, 9_007_199_254_740_993);
    assert!(val > max_int53, "2^53 + 1 must be refused as int53");
    assert_eq!(val.to_string(), "9007199254740993");

    let bare_double: f64 = val as f64;
    let decoded_back: u64 = bare_double as u64;
    assert_eq!(
        decoded_back, 9_007_199_254_740_992,
        "2^53 + 1 must round-to-even to 2^53 through IEEE-754 binary64"
    );
}

#[test]
fn ka_757_pair_partition() {
    let planned: u64 = 96;
    let (a_only, b_only, both, neither, unscored) = (19_u64, 7_u64, 52_u64, 14_u64, 4_u64);
    assert_eq!(a_only + b_only + both + neither + unscored, planned);
}

#[test]
fn ka_758_closed_forms() {
    let table = compute_mg1_table();
    let exp_fifo = [857.4_f64, 2000.6, 3429.5, 7716.4];
    let exp_prio = [439.1_f64, 620.9, 713.1, 806.2];
    let exp_pre = [0.122_f64, 0.172, 0.198, 0.224];
    let exp_slow = [2.44_f64, 3.45, 3.96, 4.48];

    for (i, cell) in table.iter().enumerate() {
        let fifo = cell.fifo_s.to_f64();
        let prio = cell.prio_s.to_f64();
        let pre = cell.preempt_s.to_f64();
        let slow = cell.slowdown_pct.to_f64();
        assert!(
            (fifo - exp_fifo[i]).abs() < 0.1,
            "FIFO at rho={}: got {fifo:.3}, expected {}",
            cell.rho,
            exp_fifo[i]
        );
        assert!(
            (prio - exp_prio[i]).abs() < 0.1,
            "priority at rho={}: got {prio:.3}, expected {}",
            cell.rho,
            exp_prio[i]
        );
        assert!(
            (pre - exp_pre[i]).abs() < 0.001,
            "preempt-resume at rho={}: got {pre:.4}, expected {}",
            cell.rho,
            exp_pre[i]
        );
        assert!(
            (slow - exp_slow[i]).abs() < 0.01,
            "slowdown at rho={}: got {slow:.3}%, expected {}%",
            cell.rho,
            exp_slow[i]
        );
    }

    // Verify live registry truth text matches exact cells.
    let ws = workspace_root();
    let (ka, _) = load_live(&ws);
    let truth = truth_text(ka.get("KA-758").expect("KA-758"));
    verify_mg1_truth_cells(&truth).expect("KA-758 truth cells must match M/G/1 closed forms");

    // Negative control: planted wrong cell (621 changed to 612) must fail recomputation check.
    let planted_wrong = truth.replacen("621", "612", 1);
    assert_ne!(planted_wrong, truth);
    let err = verify_mg1_truth_cells(&planted_wrong)
        .expect_err("planted wrong cell 621 -> 612 must be rejected");
    assert!(err.contains("621"), "got: {err}");
}

#[test]
fn ka_759_index() {
    assert_eq!(conformal_index(19, 1, 20), Some(19));
    assert_eq!(conformal_index(18, 1, 20), None);
    assert_eq!(conformal_index(9, 1, 10), Some(9));
    assert_eq!(conformal_index(8, 1, 10), None);
}

#[test]
fn ka_760_telescoping_exact() {
    let alpha = r(1, 20);
    let mut sum = r(0, 1);
    for n in 1_i64..=1_000_i64 {
        let term = &alpha / &r(n * (n + 1), 1);
        sum = &sum + &term;
        let closed = &(&alpha * &r(n, 1)) / &r(n + 1, 1);
        assert_eq!(sum, closed, "telescoping mismatch at n = {n}");
        assert!(
            sum < alpha,
            "spent error budget must remain < alpha at n = {n}"
        );
    }
    assert_eq!(&alpha / &r(2, 1), r(1, 40));
    assert_eq!(&alpha / &r(6, 1), r(1, 120));
    assert_eq!(&(&alpha * &r(10, 1)) / &r(11, 1), r(1, 22));
}

#[test]
fn ka_761_share() {
    let share = r(96 * 2, 8192);
    assert_eq!(share, r(3, 128));
    let dec = share.to_f64();
    assert!((dec - 0.023_437_5).abs() < 1e-15);
    assert_eq!(format!("{:.2}%", dec * 100.0), "2.34%");
}

#[test]
fn ka_762_binomial_bounds() {
    let expected_a1 = ["0.0183", "0.0275", "0.0357", "0.0432", "0.0504"];
    for (k, &exp_str) in expected_a1.iter().enumerate() {
        let bound = clopper_pearson_upper(200, k as u32, 0.025);
        assert_eq!(
            format!("{bound:.4}"),
            exp_str,
            "Clopper-Pearson upper bound at n=200, k={k}, alpha=0.025"
        );
    }

    // Second submission at alpha_2 = 0.05 / 6: 0.0425 at k = 2, 0.0505 at k = 3.
    let alpha2 = 0.05_f64 / 6.0_f64;
    let b2 = clopper_pearson_upper(200, 2, alpha2);
    let b3 = clopper_pearson_upper(200, 3, alpha2);
    assert_eq!(format!("{b2:.4}"), "0.0425");
    assert_eq!(format!("{b3:.4}"), "0.0505");

    // Disambiguation control: 0.025 / 6 yields 0.0466 and 0.0550 and must not match alpha_2.
    let wrong_alpha = 0.025_f64 / 6.0_f64;
    let w2 = clopper_pearson_upper(200, 2, wrong_alpha);
    let w3 = clopper_pearson_upper(200, 3, wrong_alpha);
    assert_eq!(format!("{w2:.4}"), "0.0466");
    assert_eq!(format!("{w3:.4}"), "0.0550");
    assert_ne!(format!("{w2:.4}"), format!("{b2:.4}"));
    assert_ne!(format!("{w3:.4}"), format!("{b3:.4}"));
}

#[test]
fn ka_762_zero_failures_closed_form() {
    let p0 = 1.0_f64 - 0.025_f64.powf(1.0_f64 / 200.0_f64);
    assert_eq!(format!("{p0:.5}"), "0.01828");
    let bisected = clopper_pearson_upper(200, 0, 0.025);
    assert!((p0 - bisected).abs() < 1e-12);
}

// ===========================================================================
// 3. Layout, control resolution, obligation, and derivation checks
// ===========================================================================

#[test]
fn no_private_layout() {
    let ws = workspace_root();
    assert!(
        !ws.join("crates/frob-conformance/registry/known_answers/tether.toml")
            .exists(),
        "forbidden chapter known-answer file tether.toml must not exist"
    );
    assert!(
        !ws.join("crates/frob-conformance/known_answers/tether")
            .exists(),
        "forbidden legacy crates/frob-conformance/known_answers/tether directory must not exist"
    );

    // Scratch copy placing rows in a chapter file is refused with KaSecondFile.
    let bad_ws = scratch_dir("second-file");
    let bad_file = bad_ws.join("crates/frob-conformance/registry/known_answers/tether.toml");
    fs::create_dir_all(bad_file.parent().expect("parent")).expect("mkdir");
    fs::write(
        &bad_file,
        "schema = \"frob.gauntlet.known-answers/1\"\n\n[[ka]]\nid = \"KA-755\"\n",
    )
    .expect("write chapter file");
    let err = scan_second_files(&bad_ws).expect_err("chapter file tether.toml must be refused");
    assert_eq!(err.reason, Some(HarnessReason::KaSecondFile));

    // Scratch copy moving a derivation under `crates/frob-conformance/known_answers/tether/` fails derivation lookup.
    let bad_deriv = scratch_dir("legacy-deriv");
    let legacy =
        bad_deriv.join("crates/frob-conformance/known_answers/tether/tether-exit-codes.md");
    fs::create_dir_all(legacy.parent().expect("parent")).expect("mkdir");
    fs::write(&legacy, "# legacy derivation\n").expect("write legacy deriv");
    let res = load_derivation_file(&bad_deriv, "docs/derivations/tether-exit-codes.md")
        .expect("check missing canonical derivation");
    assert!(
        res.is_none(),
        "derivation placed under legacy known_answers/tether/ must not resolve"
    );
}

fn synthetic_caught_cx_controls() -> Controls {
    let raw = r#"schema = "frob.gauntlet.controls/1"

[[control]]
id = "NC-0901"
seed = "CX-345"
gate = ["GATE-TETHER-05"]
kind = "mutation"
target = "frobd::admission::admit"
defect = "Two-statement idempotency race"
expect = "fails GATE-TETHER-05 with 2 charges"
feature = "cx-345"
last_seen = { caught = true, session = "session:verifier", date = "2026-12-15" }
due = "M2"
state = "runnable"

[[control]]
id = "NC-0902"
seed = "CX-346"
gate = ["GATE-TETHER-06"]
kind = "mutation"
target = "frobd::paginate::list"
defect = "Offset pagination repeats row 2"
expect = "fails GATE-TETHER-06 with duplicate row"
feature = "cx-346"
last_seen = { caught = true, session = "session:verifier", date = "2026-12-15" }
due = "M2"
state = "runnable"

[[control]]
id = "NC-0903"
seed = "CX-347"
gate = ["GATE-TETHER-06"]
kind = "mutation"
target = "frobd::paginate::cursor"
defect = "Time-only cursor skips equal timestamp"
expect = "fails GATE-TETHER-06 missing tied row"
feature = "cx-347"
last_seen = { caught = true, session = "session:verifier", date = "2026-12-15" }
due = "M2"
state = "runnable"

[[control]]
id = "NC-0904"
seed = "CX-348"
gate = ["GATE-TETHER-07"]
kind = "planted-input"
target = "frob-verbs::schema::lint"
defect = "Bare 64-bit integer field"
expect = "schema lint fails GATE-TETHER-07"
fixture = "fixtures/gauntlet/cx348.json"
last_seen = { caught = true, session = "session:verifier", date = "2026-12-15" }
due = "M1"
state = "runnable"

[[control]]
id = "NC-0905"
seed = "CX-349"
gate = ["GATE-TETHER-08"]
kind = "mutation"
target = "frobd::chunks::key"
defect = "Range-keyed chunks allow overlap"
expect = "fails GATE-TETHER-08 on overlap"
feature = "cx-349"
last_seen = { caught = true, session = "session:verifier", date = "2026-12-15" }
due = "M2"
state = "runnable"

[[control]]
id = "NC-0906"
seed = "CX-350"
gate = ["GATE-TETHER-08"]
kind = "mutation"
target = "frobd::chunks::episode"
defect = "(world, tick) key overwrites episode 0"
expect = "fails GATE-TETHER-08 on tick 0 collision"
feature = "cx-350"
last_seen = { caught = true, session = "session:verifier", date = "2026-12-15" }
due = "M2"
state = "runnable"

[[control]]
id = "NC-0907"
seed = "CX-351"
gate = ["GATE-TETHER-10"]
kind = "mutation"
target = "frobd::scheduler::queue"
defect = "Priority without preemption"
expect = "fails GATE-TETHER-10 interactive wait"
feature = "cx-351"
last_seen = { caught = true, session = "session:verifier", date = "2026-12-15" }
due = "M3"
state = "runnable"
"#;
    Controls::parse_str(raw, "synthetic-cx-controls.toml").expect("parse synthetic CX controls")
}

#[test]
fn controls_resolve() {
    let ws = workspace_root();
    let (ka, _) = load_live(&ws);
    let controls = synthetic_caught_cx_controls();
    let all_claiming = [
        "ka_755_exit_table_shape",
        "ka_756_double_rounding",
        "ka_757_pair_partition",
        "ka_758_closed_forms",
        "ka_759_index",
        "ka_760_telescoping_exact",
        "ka_761_share",
        "ka_762_binomial_bounds",
        "ka_763_idempotent_admission",
        "ka_764_pinned_pagination",
        "ka_765_chunk_partition",
        "ka_766_terminal_receipt",
    ];
    let rep = check_tether_ka_completeness(
        &ka,
        &controls,
        MilestoneId::M3,
        &all_claiming,
        &BTreeSet::new(),
    );
    assert!(
        rep.failures.is_empty(),
        "all 5 stated controls must resolve at M3: {:?}",
        rep.failures
    );
    assert_eq!(rep.controls_due_total, 5);
    assert_eq!(rep.controls_due_resolved, 5);
    for kid in ["KA-756", "KA-758", "KA-763", "KA-764", "KA-765"] {
        assert_eq!(
            rep.verdicts.get(kid),
            Some(&TetherRowVerdict::Pass),
            "{kid} must resolve to pass once its CX control is caught"
        );
    }
}

#[test]
fn removing_a_control_fails() {
    let ws = workspace_root();
    let (ka, _) = load_live(&ws);
    let full = synthetic_caught_cx_controls();
    let reduced_vec: Vec<_> = full
        .all()
        .iter()
        .filter(|c| c.seed != "CX-348")
        .cloned()
        .collect();
    let raw = frob_conformance::controls::serialize_controls_file(&reduced_vec);
    let reduced = Controls::parse_str(&raw, "reduced-controls.toml").expect("reparse reduced");

    let all_claiming = [
        "ka_755_exit_table_shape",
        "ka_756_double_rounding",
        "ka_757_pair_partition",
        "ka_758_closed_forms",
        "ka_759_index",
        "ka_760_telescoping_exact",
        "ka_761_share",
        "ka_762_binomial_bounds",
        "ka_763_idempotent_admission",
        "ka_764_pinned_pagination",
        "ka_765_chunk_partition",
        "ka_766_terminal_receipt",
    ];
    let rep = check_tether_ka_completeness(
        &ka,
        &reduced,
        MilestoneId::M3,
        &all_claiming,
        &BTreeSet::new(),
    );
    assert!(
        rep.failures
            .iter()
            .any(|m| m.contains("KA-756") && m.contains("CX-348")),
        "removing CX-348 must fail completeness naming KA-756 and CX-348: {:?}",
        rep.failures
    );

    // Negative control: renaming a due recomputation test without its `ka_<nnn>_` prefix fails.
    let renamed: Vec<&str> = BUILTIN_CLAIMING_TESTS
        .iter()
        .map(|&name| {
            if name == "ka_759_index" {
                "conformal_index_without_prefix"
            } else {
                name
            }
        })
        .collect();
    let (live_controls, _) = Controls::load(&ws).expect("load live controls");
    let rep_renamed = check_tether_ka_completeness(
        &ka,
        &live_controls,
        MilestoneId::M0,
        &renamed,
        &BTreeSet::new(),
    );
    assert!(
        rep_renamed
            .failures
            .iter()
            .any(|m| m.contains("KA-759") && m.contains("ka_759_")),
        "renaming ka_759_index without prefix must fail completeness: {:?}",
        rep_renamed.failures
    );

    // Negative control: recording a row as passing with no claiming test fails.
    let mut bad_passing = BTreeSet::new();
    bad_passing.insert("KA-763");
    let rep_unclaimed = check_tether_ka_completeness(
        &ka,
        &live_controls,
        MilestoneId::M0,
        BUILTIN_CLAIMING_TESTS,
        &bad_passing,
    );
    assert!(
        rep_unclaimed.failures.iter().any(|m| m.contains("KA-763")),
        "recording unclaimed KA-763 as pass must fail: {:?}",
        rep_unclaimed.failures
    );
}

#[test]
fn control_not_due_is_not_yet_due() {
    let ws = workspace_root();
    let (ka, _) = load_live(&ws);
    let (live_controls, _) = Controls::load(&ws).expect("load live controls");

    let rep = check_tether_ka_completeness(
        &ka,
        &live_controls,
        MilestoneId::M0,
        BUILTIN_CLAIMING_TESTS,
        &BTreeSet::new(),
    );
    assert!(
        rep.failures.is_empty(),
        "M0 completeness must pass with future rows not-yet-due: {:?}",
        rep.failures
    );
    // At M0, KA-756 (due M1) and KA-757, -758, -763..-766 report `not yet due`, never `pass` or failure.
    for future_id in [
        "KA-756", "KA-757", "KA-758", "KA-763", "KA-764", "KA-765", "KA-766",
    ] {
        assert_eq!(
            rep.verdicts.get(future_id),
            Some(&TetherRowVerdict::NotYetDue),
            "{future_id} must report `not yet due` at M0"
        );
    }
}

#[test]
fn none_stated_reports_obligation() {
    let ws = workspace_root();
    let (ka, reg_report) = load_live(&ws);
    let (live_controls, _) = Controls::load(&ws).expect("load live controls");

    let r759 = reg_report.row("KA-759").expect("KA-759 report row");
    assert!(
        r759.has_state(&Eligibility::ObligationControl),
        "KA-759 must carry obligation: control in registry validator, got {:?}",
        r759.states
    );

    let comp = check_tether_ka_completeness(
        &ka,
        &live_controls,
        MilestoneId::M0,
        BUILTIN_CLAIMING_TESTS,
        &BTreeSet::new(),
    );
    assert_eq!(
        comp.verdicts.get("KA-759"),
        Some(&TetherRowVerdict::Obligation),
        "KA-759 claimed by ka_759_index must report obligation, never pass"
    );

    // Attempting to mark KA-759 `pass` while `control` is `none stated` must fail.
    let mut bad = BTreeSet::new();
    bad.insert("KA-759");
    let rejected = check_tether_ka_completeness(
        &ka,
        &live_controls,
        MilestoneId::M0,
        BUILTIN_CLAIMING_TESTS,
        &bad,
    );
    assert!(
        rejected
            .failures
            .iter()
            .any(|m| m.contains("KA-759") && m.contains("obligation")),
        "marking KA-759 pass with none-stated control must fail: {:?}",
        rejected.failures
    );
}

#[test]
fn derivation_value_matches_registry() {
    let ws = workspace_root();
    let (ka, _) = load_live(&ws);

    for exp in EXPECTED_ROWS {
        let row = ka
            .get(exp.id)
            .unwrap_or_else(|| panic!("{} missing", exp.id));
        let out = verify_derivation_file_matches(&ws, exp, row)
            .unwrap_or_else(|e| panic!("derivation check failed: {e}"));
        assert!(
            out.contains(exp.id),
            "derivation output must name {}",
            exp.id
        );
    }

    // Negative control: editing a derivation file to a wrong digit must fail value-match.
    let bad_ws = scratch_dir("wrong-deriv-digit");
    let src_deriv = ws.join("docs/derivations/tether-binomial-200.md");
    let dst_deriv = bad_ws.join("docs/derivations/tether-binomial-200.md");
    fs::create_dir_all(dst_deriv.parent().expect("parent")).expect("mkdir");
    let mutated = fs::read_to_string(&src_deriv)
        .expect("read tether-binomial-200.md")
        .replacen("\"0.0183\"", "\"0.0193\"", 1);
    fs::write(&dst_deriv, mutated).expect("write mutated derivation");
    let exp762 = EXPECTED_ROWS
        .iter()
        .find(|e| e.id == "KA-762")
        .expect("KA-762 spec");
    let row762 = ka.get("KA-762").expect("KA-762 row");
    let err = verify_derivation_file_matches(&bad_ws, exp762, row762)
        .expect_err("wrong digit in derivation must fail verification");
    assert!(err.contains("KA-762"), "got: {err}");
}

// ===========================================================================
// 4. E2E driver helper (`scripts/e2e/known_answers_tether.sh`)
// ===========================================================================

#[test]
#[ignore = "invoked explicitly by scripts/e2e/known_answers_tether.sh on live and planted scratch roots"]
#[allow(clippy::print_stdout)]
fn tether_ka_check() {
    let ws = workspace_root();
    let (ka, _) = load_live(&ws);
    let (controls, _) = Controls::load(&ws).expect("load controls.toml");

    // Support optional planted test-list override for the `renamed-ka-test` negative control.
    let env_claims = env::var("FROB_TETHER_CLAIMING_TESTS").ok();
    let claiming_owned: Vec<String> = match env_claims {
        Some(raw) => raw
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .collect(),
        None => BUILTIN_CLAIMING_TESTS
            .iter()
            .map(|s| (*s).to_owned())
            .collect(),
    };
    let claiming_refs: Vec<&str> = claiming_owned.iter().map(String::as_str).collect();

    let env_pass = env::var("FROB_TETHER_RECORDED_PASS").unwrap_or_default();
    let pass_owned: Vec<String> = env_pass
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .collect();
    let pass_set: BTreeSet<&str> = pass_owned.iter().map(String::as_str).collect();

    let comp =
        check_tether_ka_completeness(&ka, &controls, MilestoneId::M0, &claiming_refs, &pass_set);
    assert!(
        comp.failures.is_empty(),
        "tether_ka_check completeness failed on {}: {:?}",
        ws.display(),
        comp.failures
    );

    // Check KA-758 M/G/1 cells against closed forms (catches `wrong-mg1-cell` plant).
    let ka758_truth = truth_text(ka.get("KA-758").expect("KA-758"));
    verify_mg1_truth_cells(&ka758_truth)
        .unwrap_or_else(|e| panic!("KA-758 M/G/1 recomputation failed: {e}"));

    // Verify all 12 derivations execute deterministically and match registry truth.
    let ka_bytes = fs::read(ws.join(KNOWN_ANSWERS_PATH)).expect("read known_answers.toml");
    let ka_b3 = hash_blob(&ka_bytes);

    for exp in EXPECTED_ROWS {
        let row = ka.get(exp.id).expect("row present");
        let deriv_out = verify_derivation_file_matches(&ws, exp, row)
            .unwrap_or_else(|e| panic!("derivation verification failed: {e}"));
        let d_bytes = fs::read(ws.join(&row.derivation)).expect("read derivation");
        let d_b3 = hash_blob(&d_bytes);
        let verdict = comp
            .verdicts
            .get(exp.id)
            .copied()
            .unwrap_or(TetherRowVerdict::NotYetDue);
        println!(
            "TETHER_KA_ROW\t{}\t{}\t{}\t{}\t{}\t{}",
            exp.id,
            row.tolerance,
            verdict.as_str(),
            d_b3,
            row.derivation,
            deriv_out
        );
    }

    println!(
        "TETHER_KA_SUMMARY rows=12 due={} claimed={} passing={} controls_resolved={}/{} reg_blake3={}",
        comp.due_count,
        comp.claimed_count,
        comp.passing_count,
        comp.controls_due_resolved,
        comp.controls_due_total,
        ka_b3
    );
}
