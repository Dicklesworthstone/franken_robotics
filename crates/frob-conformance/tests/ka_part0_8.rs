#![deny(unsafe_code)]

//! Known-answer registry rows `KA-001` to `KA-032` (`N00-KA`, Appendix M.1–M.7, `GATE-GAUNT-02`).
//!
//! Host arithmetic using exact rationals, the real `crates/frob-conformance/registry/known_answers.toml`,
//! the fourteen `docs/derivations/*.md` files, and isolated scratch copies (no mocks).
//!
//! Forward-compatible: every assertion on the live registry targets the `KA-001`..=`KA-032` block
//! so later chapter `N<ch>-KA` rows appended to `known_answers.toml` never break these tests.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::ops::{Add, Div, Mul, Neg, Sub};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::known_answers::{
    COVERAGE_PRINTOUT_PATH, Eligibility, RegistryReport, SUITE_PRINTOUT_PATH, ValidationOptions,
    check_printouts_match, format_registry_toml, is_no_stated_control, load_and_validate,
    load_derivation_file, parse_and_validate, write_printouts,
};
use frob_conformance::reasons::HarnessReason;
use frob_core::registry::toml::Value;
use frob_core::testkit::registry::{
    KNOWN_ANSWERS_PATH, KnownAnswers, Observed, Row, Tolerance, assert_ka,
};

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

// ---------------------------------------------------------------------------
// Exact arbitrary-denominator rational (i128) for host arithmetic checks
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Rat {
    num: i128,
    den: i128,
}

impl Rat {
    fn new(num: i128, den: i128) -> Self {
        assert!(den != 0, "zero denominator");
        let (n, d) = if den < 0 { (-num, -den) } else { (num, den) };
        let g = gcd(n.unsigned_abs(), d.unsigned_abs()) as i128;
        Self {
            num: n / g,
            den: d / g,
        }
    }

    fn int(n: i128) -> Self {
        Self { num: n, den: 1 }
    }

    fn abs(self) -> Self {
        Self {
            num: self.num.abs(),
            den: self.den,
        }
    }

    /// Exact comparison `|self - printed| <= 1 / (2 * 10^decimal_places)`.
    fn matches_printed_decimal(self, printed: Self, decimal_places: u32) -> bool {
        let half_ulp = Self::new(1, 2 * 10i128.pow(decimal_places));
        (self - printed).abs() <= half_ulp
    }
}

fn gcd(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a
}

impl PartialOrd for Rat {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Rat {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (self.num * other.den).cmp(&(other.num * self.den))
    }
}

impl Add for Rat {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        Self::new(self.num * rhs.den + rhs.num * self.den, self.den * rhs.den)
    }
}

impl Sub for Rat {
    type Output = Self;
    fn sub(self, rhs: Self) -> Self {
        Self::new(self.num * rhs.den - rhs.num * self.den, self.den * rhs.den)
    }
}

impl Mul for Rat {
    type Output = Self;
    fn mul(self, rhs: Self) -> Self {
        Self::new(self.num * rhs.num, self.den * rhs.den)
    }
}

impl Div for Rat {
    type Output = Self;
    fn div(self, rhs: Self) -> Self {
        assert!(rhs.num != 0, "division by zero");
        Self::new(self.num * rhs.den, self.den * rhs.num)
    }
}

impl Neg for Rat {
    type Output = Self;
    fn neg(self) -> Self {
        Self {
            num: -self.num,
            den: self.den,
        }
    }
}

fn r(num: i128, den: i128) -> Rat {
    Rat::new(num, den)
}

// ---------------------------------------------------------------------------
// Workspace & fixture helpers
// ---------------------------------------------------------------------------

fn workspace_root() -> PathBuf {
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
        "ka-part0-8-{tag}-{}-{n}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn load_live() -> (PathBuf, KnownAnswers, RegistryReport) {
    let ws = workspace_root();
    let opts = ValidationOptions::for_root(&ws);
    let (ka, report) = load_and_validate(&ws, &opts).expect("load and validate live known_answers");
    (ws, ka, report)
}

fn part0_8_ids() -> Vec<String> {
    (1..=32).map(|n| format!("KA-{n:03}")).collect()
}

fn part0_8_rows(ka: &KnownAnswers) -> Vec<&Row> {
    part0_8_ids()
        .iter()
        .map(|id| {
            ka.get(id)
                .unwrap_or_else(|| panic!("missing required row `{id}` in known_answers.toml"))
        })
        .collect()
}

fn truth_text(row: &Row) -> &str {
    match &row.truth.value {
        Value::Str(s) => s.as_str(),
        other => panic!("row `{}` expected string truth, got {other:?}", row.id),
    }
}

fn push_csv_keys(keys: &mut Vec<(String, String)>, deriv_rel: &str, field: &str, raw: &str) {
    for tok in raw.split(',') {
        let k = tok.trim();
        if !k.is_empty() {
            keys.push((format!("{deriv_rel}:{field}"), k.to_owned()));
        }
    }
}

/// Extract all bead keys referenced in a derivation file's front matter (`carrier`, `owing`,
/// `pending`, and parenthesized `(KEY)` tags inside `tests`).
fn collect_front_matter_bead_keys(ws: &Path, deriv_rel: &str) -> Vec<(String, String)> {
    let df = load_derivation_file(ws, deriv_rel)
        .unwrap_or_else(|e| panic!("failed parsing derivation `{deriv_rel}`: {e}"))
        .unwrap_or_else(|| panic!("missing derivation file `{deriv_rel}`"));
    let fm = &df.front_matter;
    let mut keys = Vec::new();

    if let Some(ref c) = fm.carrier {
        push_csv_keys(&mut keys, deriv_rel, "carrier", c);
    }
    if let Some(ref o) = fm.owing {
        push_csv_keys(&mut keys, deriv_rel, "owing", o);
    }
    if let Some(ref p) = fm.pending {
        push_csv_keys(&mut keys, deriv_rel, "pending", p);
    }
    for entry in &fm.row_entries {
        if let Some(ref c) = entry.carrier {
            push_csv_keys(&mut keys, deriv_rel, &format!("{}.carrier", entry.id), c);
        }
        if let Some(ref o) = entry.owing {
            push_csv_keys(&mut keys, deriv_rel, &format!("{}.owing", entry.id), o);
        }
        if let Some(ref p) = entry.pending {
            push_csv_keys(&mut keys, deriv_rel, &format!("{}.pending", entry.id), p);
        }
        for t in &entry.tests {
            if let Some(start) = t.rfind('(')
                && let Some(end) = t.rfind(')')
                && end > start + 1
            {
                // A tag may name several carriers, comma-separated, like the `carrier` field.
                let tag = &t[start + 1..end];
                push_csv_keys(&mut keys, deriv_rel, &format!("{}.tests", entry.id), tag);
            }
        }
    }
    keys
}

/// Parse all bead keys from `planning/fable/beads/integration/load_state/main/idmap.json`
/// without pulling in any external JSON dependency (flat `"KEY": "frob-..."` object).
fn load_exported_bead_keys(path: &Path) -> BTreeSet<String> {
    let text = fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("read exported bead graph `{}`: {e}", path.display()));
    parse_flat_json_object_keys(&text)
}

fn parse_flat_json_object_keys(json: &str) -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    let bytes = json.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'"' {
            let start = i + 1;
            i += 1;
            while i < bytes.len() && bytes[i] != b'"' {
                if bytes[i] == b'\\' {
                    i += 1;
                }
                i += 1;
            }
            let end = i;
            i += 1;
            // Skip whitespace after closing quote; if followed by `:`, this string is a key.
            let mut j = i;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b':' {
                keys.insert(json[start..end].to_owned());
            }
        } else {
            i += 1;
        }
    }
    keys
}

fn verify_keys_in_graph(
    refs: &[(String, String)],
    live_keys: &BTreeSet<String>,
) -> Result<(), Vec<(String, String)>> {
    let missing: Vec<(String, String)> = refs
        .iter()
        .filter(|(_, key)| !live_keys.contains(key.as_str()))
        .cloned()
        .collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(missing)
    }
}

/// Gate-support decision for a single known-answer row (`GATE-GAUNT-02`, `N38a-12`, `N00-KA`).
///
/// Only `Eligibility::Eligible` counts as supported; every obligation (`tolerance`, `control`,
/// `derivation`, `rerun`) and `flagged: unreconciled` is reported uncounted with its reason.
fn gate_gaunt_02_row_verdict(report: &RegistryReport, ka_id: &str) -> Result<(), String> {
    let rr = report
        .rows
        .iter()
        .find(|r| r.key == ka_id)
        .ok_or_else(|| format!("row `{ka_id}` absent from registry report"))?;
    if rr.is_eligible() {
        Ok(())
    } else {
        Err(rr.eligibility.label())
    }
}

// ---------------------------------------------------------------------------
// 1. registry_has_ka_001_to_032
// ---------------------------------------------------------------------------

#[test]
fn registry_has_ka_001_to_032() {
    let (ws, ka, report) = load_live();
    let expected_ids = part0_8_ids();
    assert!(
        ka.all().len() >= 32,
        "known_answers.toml must hold at least KA-001..KA-032, got {}",
        ka.all().len()
    );

    // First 32 rows must be KA-001..KA-032 contiguously with zero gaps.
    let actual_first_32: Vec<String> = ka.all().iter().take(32).map(|r| r.id.clone()).collect();
    assert_eq!(actual_first_32, expected_ids);

    let rows = part0_8_rows(&ka);
    let mut fixtures = BTreeSet::new();
    let mut to_set_ids = Vec::new();
    let mut no_ctrl_ids = Vec::new();
    let mut g0_ids = Vec::new();
    let mut g1_ids = Vec::new();

    for row in &rows {
        assert!(!row.section.trim().is_empty(), "{} missing section", row.id);
        assert!(!row.fixture.trim().is_empty(), "{} missing fixture", row.id);
        assert!(
            row.same_as.is_empty(),
            "{} must have empty same_as (earliest row of fixture)",
            row.id
        );
        assert!(!row.case.trim().is_empty(), "{} missing case", row.id);
        assert!(
            !row.truth.kind.trim().is_empty(),
            "{} missing truth.kind",
            row.id
        );
        assert!(
            !truth_text(row).trim().is_empty(),
            "{} missing truth.value",
            row.id
        );
        assert!(
            !row.sites.is_empty(),
            "{} must have non-empty sites list",
            row.id
        );
        assert!(
            !row.control.text.trim().is_empty(),
            "{} missing control.text",
            row.id
        );
        let expected_nc: &[&str] = match row.id.as_str() {
            "KA-003" => &["NC-2799"],
            "KA-009" => &["NC-0665"],
            "KA-010" => &["NC-0666"],
            "KA-011" => &["NC-0667"],
            "KA-012" => &["NC-0668"],
            "KA-013" => &["NC-0669"],
            "KA-015" => &["NC-0670"],
            "KA-016" => &["NC-0671"],
            _ => &[],
        };
        assert_eq!(
            row.control.nc, expected_nc,
            "{} control.nc must match the controls registered by BD-033 (KA-003) and N00-33 (thesis rows), and is empty elsewhere for N38b-05/N00p1-13",
            row.id
        );
        assert!(
            row.derivation.starts_with("docs/derivations/") && row.derivation.ends_with(".md"),
            "{} unexpected derivation path `{}`",
            row.id,
            row.derivation
        );
        assert!(!row.label.trim().is_empty(), "{} missing label", row.id);
        assert!(!row.due.trim().is_empty(), "{} missing due", row.id);
        assert!(
            row.printed.is_empty(),
            "{} must have empty printed (reconciled)",
            row.id
        );
        assert!(row.slug.is_empty(), "{} must have empty slug", row.id);

        fixtures.insert(row.fixture.clone());
        if matches!(row.tolerance, Tolerance::ToSet) {
            to_set_ids.push(row.id.clone());
        }
        if is_no_stated_control(&row.control) {
            no_ctrl_ids.push(row.id.clone());
        }
        match row.tier.as_str() {
            "G0" => g0_ids.push(row.id.clone()),
            "G1" => g1_ids.push(row.id.clone()),
            other => panic!("unexpected tier `{other}` on {}", row.id),
        }

        // Every derivation file must exist on disk and explicitly serve this row.
        let rr = report
            .rows
            .iter()
            .find(|x| x.key == row.id)
            .expect("row present in report");
        assert!(
            !rr.states.contains(&Eligibility::ObligationDerivation),
            "{} missing derivation binding in {}",
            row.id,
            row.derivation
        );
        assert!(
            rr.derivation_hash.is_some(),
            "{} must have a computed body-only derivation hash",
            row.id
        );
    }

    // Exact 14 physical fixtures named by N00-KA.
    let expected_fixtures: BTreeSet<String> = [
        "solver-ceiling",
        "fixed-n-verdicts",
        "planar-drive-admission",
        "ppo-update-admission",
        "stride-convention",
        "sharp-lip-witness",
        "amdahl-step-share",
        "thesis-ceilings",
        "omitted-law-band",
        "boundary-screen-65536",
        "stance-family",
        "docking-fixture",
        "claim-product",
        "quantifier-order",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    assert_eq!(fixtures, expected_fixtures);

    // After N00-33 closes the 4 tolerances (KA-001, -003, -004, -006) and 7 thesis controls
    // (KA-009..KA-013, KA-015, KA-016), 0 `to set` rows and exactly the 7 North-Star
    // `none stated` rows owed by N00p1-13 remain in KA-001..KA-032.
    assert!(
        to_set_ids.is_empty(),
        "expected no remaining `to set` rows in KA-001..KA-032 after N00-33, got {to_set_ids:?}"
    );
    assert_eq!(
        no_ctrl_ids,
        vec![
            "KA-019", "KA-020", "KA-021", "KA-023", "KA-024", "KA-025", "KA-026",
        ]
    );

    // Exact tier partition: 7 G0 rows (KA-002, KA-027..KA-032) and 25 G1 rows.
    assert_eq!(
        g0_ids,
        vec![
            "KA-002", "KA-027", "KA-028", "KA-029", "KA-030", "KA-031", "KA-032"
        ]
    );
    assert_eq!(g1_ids.len(), 25);

    // Committed printouts must match generated output byte-for-byte (AC4).
    check_printouts_match(&ws, ka.all(), &report)
        .expect("committed known_answers printouts must regenerate byte-for-byte");

    // Negative controls on schema loading: unknown field & duplicate id both rejected.
    let raw_live = fs::read_to_string(ws.join(KNOWN_ANSWERS_PATH)).expect("read live toml");
    let with_unknown = raw_live.replacen("slug = \"\"", "slug = \"\"\nowner_bead = \"N00-KA\"", 1);
    let mut scratch_opts = ValidationOptions::for_root(&ws);
    scratch_opts.check_second_files = false;
    let err = parse_and_validate(with_unknown.as_bytes(), &scratch_opts)
        .expect_err("unknown field `owner_bead` must be rejected");
    assert!(
        err.to_string().contains("owner_bead") || err.to_string().contains("unknown"),
        "expected unknown field error, got {err}"
    );

    let with_dup = raw_live.replacen("id = \"KA-002\"", "id = \"KA-001\"", 1);
    let err_dup = parse_and_validate(with_dup.as_bytes(), &scratch_opts)
        .expect_err("duplicate KA-001 must be rejected");
    assert_eq!(err_dup.reason, Some(HarnessReason::Reused));

    // Negative control: editing one byte of the suite printout fails printout check.
    let tmp = scratch_dir("printout-tamper");
    write_printouts(&tmp, ka.all(), &report).expect("write scratch printouts");
    check_printouts_match(&tmp, ka.all(), &report).expect("clean scratch printouts match");
    let suite_path = tmp.join(SUITE_PRINTOUT_PATH);
    let suite_orig = fs::read_to_string(&suite_path).expect("read scratch suite");
    let suite_edited = suite_orig.replacen("8428/5757", "8428/5758", 1);
    assert_ne!(suite_orig, suite_edited);
    fs::write(&suite_path, suite_edited.as_bytes()).expect("write edited scratch suite");
    let err_po = check_printouts_match(&tmp, ka.all(), &report)
        .expect_err("1-byte edited printout must fail regeneration check");
    assert!(
        err_po.to_string().contains(SUITE_PRINTOUT_PATH),
        "mismatch must name `{SUITE_PRINTOUT_PATH}`: {err_po}"
    );
    assert!(
        tmp.join(COVERAGE_PRINTOUT_PATH).is_file(),
        "coverage printout written beside suite"
    );
}

// ---------------------------------------------------------------------------
// 2. thesis_rows_recompute
// ---------------------------------------------------------------------------

#[test]
fn thesis_rows_recompute() {
    let (_, ka, _) = load_live();

    // KA-001: 842.8 / 575.7 = 8428/5757 ≈ 1.4639569...
    let ka001_val = r(8428, 5757);
    assert_eq!(r(8428, 10) / r(5757, 10), ka001_val);
    assert!(ka001_val.matches_printed_decimal(r(146, 100), 2));
    assert!(ka001_val.matches_printed_decimal(r(1464, 1000), 3));
    let t001 = truth_text(ka.get("KA-001").unwrap());
    assert!(t001.contains("8428/5757") && t001.contains("1.46"));

    // KA-009: 1/0.12 = 25/3 ≈ 8.33, 1/(1/8) = 8 < 10
    let q12 = Rat::int(1) / r(12, 100);
    assert_eq!(q12, r(25, 3));
    assert!(q12.matches_printed_decimal(r(833, 100), 2));
    assert_eq!(Rat::int(1) / r(1, 8), Rat::int(8));
    let t009 = truth_text(ka.get("KA-009").unwrap());
    assert!(t009.contains("25/3") && t009.contains("8.33") && t009.contains("cap 8"));

    // KA-010: 1/(1-s) at s = 0.87, 0.85, 0.46, 0.29
    let step_cases = [
        (r(87, 100), r(100, 13), r(77, 10), "100/13", "7.7"),
        (r(85, 100), r(20, 3), r(67, 10), "20/3", "6.7"),
        (r(46, 100), r(50, 27), r(19, 10), "50/27", "1.9"),
        (r(29, 100), r(100, 71), r(14, 10), "100/71", "1.4"),
    ];
    let t010 = truth_text(ka.get("KA-010").unwrap());
    for (s, expected_rat, printed, rat_s, pr_s) in step_cases {
        let actual = Rat::int(1) / (Rat::int(1) - s);
        assert_eq!(actual, expected_rat);
        assert!(actual.matches_printed_decimal(printed, 1));
        assert!(t010.contains(rat_s), "KA-010 missing {rat_s}");
        assert!(t010.contains(pr_s), "KA-010 missing {pr_s}");
    }

    // KA-011: 360/120 = 3, 420/120 = 7/2, 1800/120 = 15
    assert_eq!(r(360, 120), Rat::int(3));
    assert_eq!(r(420, 120), r(7, 2));
    assert_eq!(r(1800, 120), Rat::int(15));
    let t011 = truth_text(ka.get("KA-011").unwrap());
    assert!(t011.contains("3.0–3.5") && t011.contains("15×") && t011.contains("1800/120"));

    // KA-012: (300+t)/t = 6, 7/2; (410+t)/t = 47/6 ≈ 7.83, 53/12 ≈ 4.42
    assert_eq!((Rat::int(300) + Rat::int(60)) / Rat::int(60), Rat::int(6));
    assert_eq!((Rat::int(300) + Rat::int(120)) / Rat::int(120), r(7, 2));
    let r47_6 = (Rat::int(410) + Rat::int(60)) / Rat::int(60);
    let r53_12 = (Rat::int(410) + Rat::int(120)) / Rat::int(120);
    assert_eq!(r47_6, r(47, 6));
    assert_eq!(r53_12, r(53, 12));
    assert!(r47_6.matches_printed_decimal(r(783, 100), 2));
    assert!(r53_12.matches_printed_decimal(r(442, 100), 2));
    let t012 = truth_text(ka.get("KA-012").unwrap());
    assert!(
        t012.contains("6×")
            && t012.contains("3.5×")
            && t012.contains("7.83×")
            && t012.contains("4.42×")
    );

    // KA-013: 410/38 = 205/19 ≈ 10.79; f <= 3/410 ≈ 0.73%; c = 41 boundary
    let c_cap = Rat::int(410);
    let c_cheap = Rat::int(38);
    let r_f0 = c_cap / c_cheap;
    assert_eq!(r_f0, r(205, 19));
    assert!(r_f0.matches_printed_decimal(r(1079, 100), 2));
    let f_max = r(3, 410);
    assert_eq!(c_cap / (c_cheap + c_cap * f_max), Rat::int(10));
    assert!((f_max * Rat::int(100)).matches_printed_decimal(r(73, 100), 2));
    assert_eq!(c_cap / Rat::int(41), Rat::int(10));
    assert!(c_cap / r(4101, 100) < Rat::int(10));
    let t013 = truth_text(ka.get("KA-013").unwrap());
    assert!(
        t013.contains("410/38")
            && t013.contains("10.79")
            && t013.contains("3/410")
            && t013.contains("0.73%")
            && t013.contains("c > 41")
    );

    // KA-014: 1 / (1 - f + f/r + h) = 4000/297 ≈ 13.47; f=0.85, r=inf -> 20/3 < 10
    let denom = Rat::int(1) - r(97, 100) + r(97, 100) / Rat::int(40) + r(2, 100);
    assert_eq!(denom, r(297, 4000));
    let gen_bound = Rat::int(1) / denom;
    assert_eq!(gen_bound, r(4000, 297));
    assert!(gen_bound.matches_printed_decimal(r(1347, 100), 2));
    assert_eq!(Rat::int(1) / (Rat::int(1) - r(85, 100)), r(20, 3));
    assert!(r(20, 3) < Rat::int(10));
    let t014 = truth_text(ka.get("KA-014").unwrap());
    assert!(t014.contains("0.07425") && t014.contains("13.47") && t014.contains("20/3"));

    // KA-015: 1 / (1 - 0.16) = 25/21 ≈ 1.19
    let prune = Rat::int(1) / (Rat::int(1) - r(16, 100));
    assert_eq!(prune, r(25, 21));
    assert!(prune.matches_printed_decimal(r(119, 100), 2));
    let t015 = truth_text(ka.get("KA-015").unwrap());
    assert!(t015.contains("25/21") && t015.contains("1.19"));

    // KA-016: 1 / (1 - rho^2) = 100/51 ≈ 1.96 (2x), 2500/819 ≈ 3.05 (3x), 400/39 ≈ 10.26 (10x)
    let tier_cases = [
        (r(7, 10), r(100, 51), r(196, 100), Rat::int(2), "1.96"),
        (r(82, 100), r(2500, 819), r(305, 100), Rat::int(3), "3.05"),
        (r(95, 100), r(400, 39), r(1026, 100), Rat::int(10), "10.26"),
    ];
    let t016 = truth_text(ka.get("KA-016").unwrap());
    for (rho, expected_rat, printed_2dp, printed_int, pr_s) in tier_cases {
        let actual = Rat::int(1) / (Rat::int(1) - rho * rho);
        assert_eq!(actual, expected_rat);
        assert!(actual.matches_printed_decimal(printed_2dp, 2));
        assert!(actual.matches_printed_decimal(printed_int, 0));
        assert!(t016.contains(pr_s), "KA-016 missing {pr_s}");
    }
}

#[test]
fn fixed_n_tie_needs_86_pairs_at_the_stated_level() {
    let (_, ka, _) = load_live();
    // Upper exact Clopper-Pearson bound with no discordant pair among n, one-sided tail given.
    let upper = |n: i32, tail: f64| 1.0 - tail.powf(1.0 / f64::from(n));
    let first_tie = |tail: f64| (1..1000).find(|&n| upper(n, tail) <= 0.05).unwrap();

    assert_eq!(first_tie(0.0125), 86, "two-sided 97.5% intervals");
    assert!((upper(64, 0.0125) - 0.0662).abs() < 5e-5);
    assert_eq!(
        first_tie(0.025),
        72,
        "two-sided 95% intervals give another number"
    );

    let row = ka.get("KA-002").unwrap();
    assert!(truth_text(row).contains("86 pairs"));
    assert!(row.case.contains("97.5%") && row.case.contains("±0.05"));
}

// ---------------------------------------------------------------------------
// 3. stance_rows_recompute
// ---------------------------------------------------------------------------

#[test]
fn stance_rows_recompute() {
    let (_, ka, _) = load_live();

    let w = Rat::int(400);
    let a = r(1, 3);
    let x_com = r(150, 1000); // 150 mm = 3/20 m
    let y_com = r(75, 1000); // 75 mm = 3/40 m
    let f_max = Rat::int(160);

    let check_equilibrium = |b: Rat, f: [Rat; 4]| {
        assert_eq!(f[0] + f[1] + f[2] + f[3], w, "vertical force sum != 400 N");
        assert_eq!(
            a * (f[0] + f[1] - f[2] - f[3]),
            w * x_com,
            "pitch moment != 400 * 0.150"
        );
        assert_eq!(
            b * (f[0] - f[1] + f[2] - f[3]),
            w * y_com,
            "roll moment != 400 * 0.075"
        );
    };

    // KA-019: b = 3/14 m -> (160, 130, 110, 0) N, zero reserve on f1 = 160 and f4 = 0.
    let b_star = r(3, 14);
    let alloc_star = [Rat::int(160), Rat::int(130), Rat::int(110), Rat::int(0)];
    check_equilibrium(b_star, alloc_star);
    assert!(
        alloc_star
            .iter()
            .all(|&fi| fi >= Rat::int(0) && fi <= f_max)
    );
    assert_eq!(alloc_star[0], f_max);
    assert_eq!(alloc_star[3], Rat::int(0));

    // Admission boundary 30 / b <= 140 <=> b >= 3/14.
    assert_eq!(Rat::int(30) / b_star, Rat::int(140));
    assert_eq!(Rat::int(30) / Rat::int(140), b_star);

    // KA-020: minimum attainable largest foot force from f1 - f4 = 90 + 15/b, f4 >= 0.
    // At b = 0.20 m = 1/5 m, min f1 = 90 + 75 = 165 N > 160 N.
    let b_excl = r(20, 100);
    let min_f1 = Rat::int(90) + Rat::int(15) / b_excl;
    assert_eq!(min_f1, Rat::int(165));
    assert!(min_f1 > f_max);
    // Dual vector check: combining (1/2) * [sum_f] + (1/(2a)) * [pitch] + (1/(2b)) * [roll]
    // isolates 2*f1 - 2*f4? Specifically:
    //   c_sum = 1/2, c_pitch = 1/(2a) = 3/2, c_roll = 1/(2b) = 5/2
    //   Wait: (1/2)(f1+f2+f3+f4) + (1/(2a))a(f1+f2-f3-f4) + (1/(2b))b(f1-f2+f3-f4)
    //       = (3/2)f1 + (1/2)f2 + (1/2)f3 - (1/2)f4.
    // Subtracting (1/2)(f1+f2+f3+f4) gives f1 - f4 directly:
    //   c_sum = 0, c_pitch = 1/(2a) = 3/2, c_roll = 1/(2b) = 5/2 -> wait:
    //   (1/2)(f1+f2-f3-f4) + (1/2)(f1-f2+f3-f4) = f1 - f4 = 90 + 15/b = 165!
    let dual_rhs = (w * x_com) / (Rat::int(2) * a) + (w * y_com) / (Rat::int(2) * b_excl);
    assert_eq!(dual_rhs, Rat::int(165));
    // Any f with 0 <= f_i <= 160 satisfies f1 - f4 <= 160 < 165 -> impossible!
    assert!(dual_rhs > f_max);

    // KA-021: b = 1/4 m -> (155, 135, 105, 5) N admitted strictly inside [0, 160].
    let b_quarter = r(1, 4);
    let alloc_q = [Rat::int(155), Rat::int(135), Rat::int(105), Rat::int(5)];
    check_equilibrium(b_quarter, alloc_q);
    assert!(alloc_q.iter().all(|&fi| fi > Rat::int(0) && fi < f_max));

    // KA-022: passive equal-spring suspension at b = 1/4 m -> (175, 115, 85, 25) N.
    // First moments of the load; the support torque with +z up is (p_y, -p_x) (KA-160).
    let p_x = w * x_com; // 60 N*m
    let p_y = w * y_com; // 30 N*m
    let base = w / Rat::int(4); // 100 N
    let dx = (p_x / (Rat::int(4) * a * a)) * a; // 45 N
    let dy = (p_y / (Rat::int(4) * b_quarter * b_quarter)) * b_quarter; // 30 N
    let springs = [
        base + dx + dy,
        base + dx - dy,
        base - dx + dy,
        base - dx - dy,
    ];
    assert_eq!(
        springs,
        [Rat::int(175), Rat::int(115), Rat::int(85), Rat::int(25)]
    );
    check_equilibrium(b_quarter, springs);
    assert!(springs[0] > f_max, "passive spring exceeds 160 N rating");

    // Cross-check registry truth strings.
    assert!(truth_text(ka.get("KA-019").unwrap()).contains("(160, 130, 110, 0)"));
    assert!(truth_text(ka.get("KA-020").unwrap()).contains("165 N"));
    assert!(truth_text(ka.get("KA-021").unwrap()).contains("(155, 135, 105, 5)"));
    assert!(truth_text(ka.get("KA-022").unwrap()).contains("(175, 115, 85, 25)"));
}

// ---------------------------------------------------------------------------
// 4. docking_rows_recompute
// ---------------------------------------------------------------------------

fn simulate_docking(g: Rat, cmds: [Rat; 3]) -> (Rat, Rat) {
    let mut x = Rat::int(0);
    let mut v = Rat::int(0);
    let half = r(1, 2);
    for u in cmds {
        x = x + v + half * g * u;
        v = v + g * u;
    }
    (x, v)
}

#[test]
fn docking_rows_recompute() {
    let (_, ka, _) = load_live();
    let u_cap = r(3, 4);

    // KA-023: packet on time, U = 3/4, u0 = 1/4.
    let cmds_g1 = [r(1, 4), r(1, 2), r(-3, 4)];
    let cmds_g2 = [r(1, 4), Rat::int(0), r(-1, 4)];
    assert_eq!(
        simulate_docking(Rat::int(1), cmds_g1),
        (Rat::int(1), Rat::int(0))
    );
    assert_eq!(
        simulate_docking(Rat::int(2), cmds_g2),
        (Rat::int(1), Rat::int(0))
    );
    assert!(cmds_g1.iter().all(|u| u.abs() <= u_cap));
    assert!(cmds_g2.iter().all(|u| u.abs() <= u_cap));

    // KA-024: tolerable sensor error eps < (U + 1/2)/4 = 5/16 at U = 3/4.
    let eps_naive = cmds_g1[0] / Rat::int(2);
    assert_eq!(eps_naive, r(1, 8));
    let eps_joint = (u_cap + r(1, 2)) / Rat::int(4);
    assert_eq!(eps_joint, r(5, 16));
    // Verify the jointly optimal probe u0 = (U + 1/2)/2 = 5/8 docks both worlds within |u| <= 3/4.
    let u0_opt = (u_cap + r(1, 2)) / Rat::int(2);
    assert_eq!(u0_opt, r(5, 8));
    let opt_g1 = [
        u0_opt,
        Rat::int(1) - Rat::int(2) * u0_opt,
        u0_opt - Rat::int(1),
    ];
    let opt_g2 = [u0_opt, r(1, 2) - Rat::int(2) * u0_opt, u0_opt - r(1, 2)];
    assert_eq!(
        simulate_docking(Rat::int(1), opt_g1),
        (Rat::int(1), Rat::int(0))
    );
    assert_eq!(
        simulate_docking(Rat::int(2), opt_g2),
        (Rat::int(1), Rat::int(0))
    );
    assert!(opt_g1.iter().all(|u| u.abs() <= u_cap));
    assert!(opt_g2.iter().all(|u| u.abs() <= u_cap));
    // Velocity reading gap is (2 - 1) * u0_opt = 5/8, so strict separation holds iff 2*eps < 5/8 <=> eps < 5/16.
    assert_eq!((Rat::int(2) - Rat::int(1)) * u0_opt / Rat::int(2), r(5, 16));

    // The bound needs U >= 1/2: gain 1 wants 1 - U <= u0 <= U, which is empty below it.
    for (cap, docks) in [
        (Rat::int(0), false),
        (r(1, 4), false),
        (r(49, 100), false),
        (r(1, 2), true),
        (r(3, 4), true),
        (Rat::int(1), true),
    ] {
        let lowest = Rat::int(1) - cap;
        assert_eq!(lowest <= cap, docks, "gain 1 docks at U = {cap:?}");
        let highest = (cap + r(1, 2)) / Rat::int(2);
        assert_eq!(
            lowest <= highest,
            docks,
            "a common probe exists at U = {cap:?}"
        );
        assert!(
            (cap + r(1, 2)) / Rat::int(4) > Rat::int(0),
            "the bare formula promises a tolerance at every U, docking or not"
        );
    }

    // KA-025: packet late -> same open-loop sequence gives x_3(g=2) = 2 * x_3(g=1) != 1 simultaneously.
    let (x1, _) = simulate_docking(Rat::int(1), cmds_g1);
    let (x2, _) = simulate_docking(Rat::int(2), cmds_g1);
    assert_eq!(x1, Rat::int(1));
    assert_eq!(x2, Rat::int(2));
    assert_ne!(x1, x2);

    // KA-026: third gain g = 33/32 aliases with g = 1 at error radius 1/64 for every u0 <= 1.
    let g_third = r(33, 32);
    let eps_alias = r(1, 64);
    let gap_at_unit_probe = (g_third - Rat::int(1)) * Rat::int(1);
    assert_eq!(gap_at_unit_probe, Rat::int(2) * eps_alias);
    // At our actuator-bounded probe u0 = 5/8 <= 1, intervals [u0 - eps, u0 + eps] and
    // [(33/32)u0 - eps, (33/32)u0 + eps] overlap strictly.
    assert!(Rat::int(1) * u0_opt + eps_alias > g_third * u0_opt - eps_alias);

    // Cross-check registry truth strings.
    assert!(truth_text(ka.get("KA-023").unwrap()).contains("1/4, 1/2, −3/4"));
    assert!(truth_text(ka.get("KA-024").unwrap()).contains("5/16"));
    assert!(truth_text(ka.get("KA-026").unwrap()).contains("1/64"));
}

// ---------------------------------------------------------------------------
// 5. uncontrolled_rows_are_not_counted
// ---------------------------------------------------------------------------

#[test]
fn uncontrolled_rows_are_not_counted() {
    let (_, _, report) = load_live();

    // After N00-33, the seven thesis rows carry registered controls NC-0665..NC-0671 and are eligible.
    for id in [
        "KA-009", "KA-010", "KA-011", "KA-012", "KA-013", "KA-015", "KA-016",
    ] {
        gate_gaunt_02_row_verdict(&report, id)
            .unwrap_or_else(|e| panic!("{id} must be eligible after N00-33: {e}"));
    }

    // Synthetic gate run citing North-Star KA-019 before N00p1-13 lands -> `obligation: control`.
    let verdict_ka019 = gate_gaunt_02_row_verdict(&report, "KA-019")
        .expect_err("KA-019 must NOT be counted as supported before N00p1-13 lands");
    assert_eq!(verdict_ka019, "obligation: control");

    // Every one of the 7 remaining `none stated` North-Star rows is uncounted with `ObligationControl`.
    for id in [
        "KA-019", "KA-020", "KA-021", "KA-023", "KA-024", "KA-025", "KA-026",
    ] {
        let rr = report.rows.iter().find(|r| r.key == id).unwrap();
        assert!(!rr.is_eligible(), "{id} must not be eligible");
        assert_eq!(rr.eligibility, Eligibility::ObligationControl);
    }

    // Negative control: citing a remaining `to set` row (KA-191) at GATE-GAUNT-02 is reported
    // `obligation: tolerance`, never supported; and KA-001/-003/-004/-006 no longer carry `ObligationTolerance`.
    for id in ["KA-001", "KA-003", "KA-004", "KA-006"] {
        let rr = report.rows.iter().find(|r| r.key == id).unwrap();
        assert!(
            !rr.states.contains(&Eligibility::ObligationTolerance),
            "{id} must no longer carry ObligationTolerance after N00-33"
        );
    }
    let verdict_to_set = gate_gaunt_02_row_verdict(&report, "KA-191")
        .expect_err("to-set row KA-191 must NOT be counted as supported");
    assert_eq!(verdict_to_set, "obligation: tolerance");
}

// ---------------------------------------------------------------------------
// 6. owed_rows_name_owing_bead
// ---------------------------------------------------------------------------

#[test]
fn owed_rows_name_owing_bead() {
    let (ws, ka, _) = load_live();
    let mut owing_by_id: BTreeMap<String, Option<String>> = BTreeMap::new();
    let mut deriv_bodies: BTreeMap<String, String> = BTreeMap::new();

    for row in part0_8_rows(&ka) {
        let df = load_derivation_file(&ws, &row.derivation)
            .unwrap_or_else(|e| panic!("parse `{}`: {e}", row.derivation))
            .unwrap_or_else(|| panic!("missing `{}`", row.derivation));
        assert!(
            df.front_matter.serves_row(row),
            "`{}` does not list `{}`",
            row.derivation,
            row.id
        );
        let entry = df
            .front_matter
            .row_entries
            .iter()
            .find(|e| e.id == row.id)
            .unwrap_or_else(|| {
                panic!(
                    "`{}` missing [[row]] entry for `{}`",
                    row.derivation, row.id
                )
            });
        assert!(
            !entry.tests.is_empty(),
            "`{}` row `{}` must list tests",
            row.derivation,
            row.id
        );
        assert!(
            entry
                .carrier
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty()),
            "`{}` row `{}` must name its carrier bead",
            row.derivation,
            row.id
        );
        owing_by_id.insert(row.id.clone(), entry.owing.clone());
        deriv_bodies
            .entry(row.derivation.clone())
            .or_insert_with(|| fs::read_to_string(ws.join(&row.derivation)).expect("read body"));
    }

    // KA-001, -003, -004, -006 and the seven thesis rows were closed by N00-33 (no longer owed).
    let closed_by_n00_33: BTreeSet<&str> = [
        "KA-001", "KA-003", "KA-004", "KA-006", "KA-009", "KA-010", "KA-011", "KA-012", "KA-013",
        "KA-015", "KA-016",
    ]
    .into_iter()
    .collect();
    for id in &closed_by_n00_33 {
        assert_eq!(
            owing_by_id.get(*id).and_then(|o| o.as_deref()),
            None,
            "{id} obligation was closed by N00-33 and must not still declare `owing`"
        );
    }

    // KA-019 to -021 and KA-023 to -026 name N00p1-13.
    let expected_n00p1_13: BTreeSet<&str> = [
        "KA-019", "KA-020", "KA-021", "KA-023", "KA-024", "KA-025", "KA-026",
    ]
    .into_iter()
    .collect();
    for id in &expected_n00p1_13 {
        assert_eq!(
            owing_by_id.get(*id).and_then(|o| o.as_deref()),
            Some("N00p1-13"),
            "{id} derivation front matter must name owing = \"N00p1-13\""
        );
    }

    // Sibling-defect rows KA-003..KA-008 name both defect report (§1.7) and pinned sibling commit.
    for (id, expected_pin) in [
        ("KA-003", "08e9195c6faea3363377b7fdfb6d6b07f5b552f3"),
        ("KA-004", "08e9195c6faea3363377b7fdfb6d6b07f5b552f3"),
        ("KA-005", "08e9195c6faea3363377b7fdfb6d6b07f5b552f3"),
        ("KA-006", "08e9195c6faea3363377b7fdfb6d6b07f5b552f3"),
        ("KA-007", "1c6450814adedf930d57985256f38b30a4def450"),
        ("KA-008", "08e9195c6faea3363377b7fdfb6d6b07f5b552f3"),
    ] {
        let row = ka.get(id).unwrap();
        let body = &deriv_bodies[&row.derivation];
        assert!(
            body.contains("§1.7") && body.contains(expected_pin),
            "{id} derivation `{}` must cite §1.7 defect report and pinned commit `{expected_pin}`",
            row.derivation
        );
    }
}

// ---------------------------------------------------------------------------
// 7. corrected_values_pinned
// ---------------------------------------------------------------------------

#[test]
fn corrected_values_pinned() {
    let (ws, ka, _) = load_live();

    // KA-001: 8428/5757 printed 1.46 (NOT withdrawn 1.43 from 1.345 / 0.94), REC-01 derivation.
    let ka001 = ka.get("KA-001").unwrap();
    assert_eq!(ka001.derivation, "docs/derivations/solver-ceiling.md");
    assert_eq!(ka001.fixture, "solver-ceiling");
    let t001 = truth_text(ka001);
    assert!(t001.contains("8428/5757") && t001.contains("1.46"));
    assert!(
        !t001.contains("1.43"),
        "withdrawn 1.43 must not appear in KA-001"
    );
    let d001 = fs::read_to_string(ws.join(&ka001.derivation)).expect("read solver-ceiling.md");
    assert!(d001.contains("REC-01") && d001.contains("N38b-50"));
    assert!(r(8428, 5757).matches_printed_decimal(r(146, 100), 2));
    assert!(!r(8428, 5757).matches_printed_decimal(r(143, 100), 2));

    // KA-010: 100/13 printed "about 7.7", Tolerance::PrintedDigits(1), REC-02 derivation.
    let ka010 = ka.get("KA-010").unwrap();
    assert_eq!(ka010.derivation, "docs/derivations/amdahl-step-share.md");
    assert_eq!(ka010.fixture, "amdahl-step-share");
    assert_eq!(ka010.tolerance, Tolerance::PrintedDigits(1));
    let t010 = truth_text(ka010);
    assert!(t010.contains("100/13") && t010.contains("about 7.7"));
    assert!(
        !t010.contains("7.8"),
        "withdrawn 7.8 must not appear in KA-010"
    );
    let d010 = fs::read_to_string(ws.join(&ka010.derivation)).expect("read amdahl-step-share.md");
    assert!(d010.contains("REC-02") && d010.contains("N38b-51"));

    // Exact printed-digits check: |7.7 - 100/13| = 1/130 <= 0.05 passes; |7.8 - 100/13| = 7/65 > 0.05 fails!
    assert!(r(100, 13).matches_printed_decimal(r(77, 10), 1));
    assert!(!r(100, 13).matches_printed_decimal(r(78, 10), 1));

    // Also exercise frob_core::testkit::registry::assert_ka directly with PrintedDigits(1).
    let numeric_ka010_toml = r#"
schema = "frob.gauntlet.known-answers/1"

[[ka]]
id = "KA-010"
section = "§2.3"
owner = ""
fixture = "amdahl-step-share"
same_as = ""
case = "Engine-speed ceiling at s = 0.87"
truth = { kind = "rational", value = "100/13" }
tolerance = { kind = "printed-digits", digits = 1 }
tier = "G1"
sites = ["host"]
control = { text = "none stated (N00-33)", nc = [] }
derivation = "docs/derivations/amdahl-step-share.md"
label = "DESIGN arithmetic"
due = "M0"
printed = ""
slug = ""
"#;
    let parsed = KnownAnswers::parse_str(numeric_ka010_toml, "synthetic-ka010").expect("parse");
    let row10 = parsed.get("KA-010").expect("synthetic KA-010 present");
    let pass_77 = assert_ka(row10, "host", Observed::Exact("7.7".to_owned()));
    assert_eq!(
        pass_77.within_tolerance,
        Some(true),
        "7.7 must pass printed-digits(1) vs 100/13"
    );
    let fail_78 = assert_ka(row10, "host", Observed::Exact("7.8".to_owned()));
    assert_eq!(
        fail_78.within_tolerance,
        Some(false),
        "7.8 must FAIL printed-digits(1) vs 100/13"
    );
}

// ---------------------------------------------------------------------------
// 8. renumbering_is_a_load_error
// ---------------------------------------------------------------------------

#[test]
fn renumbering_is_a_load_error() {
    let (ws, ka, _) = load_live();
    let baseline: Vec<Row> = part0_8_rows(&ka).into_iter().cloned().collect();

    // Case A: swap KA-010 and KA-011 positions verbatim -> out-of-order load error.
    let mut swapped_order = baseline.clone();
    swapped_order.swap(9, 10); // KA-010 <-> KA-011
    let swapped_order_toml = format_registry_toml(&swapped_order);
    let mut opts = ValidationOptions::for_root(&ws);
    opts.check_second_files = false;
    let err_order = parse_and_validate(swapped_order_toml.as_bytes(), &opts)
        .expect_err("swapping KA-010 and KA-011 order must be a load error");
    assert_eq!(err_order.reason, Some(HarnessReason::OutOfOrder));

    // Case B: swap KA-010 and KA-011 contents while keeping ascending IDs -> renumbered against previous!
    let mut swapped_payload = baseline.clone();
    let case_10 = swapped_payload[9].case.clone();
    let truth_10 = swapped_payload[9].truth.clone();
    swapped_payload[9].case = swapped_payload[10].case.clone();
    swapped_payload[9].truth = swapped_payload[10].truth.clone();
    swapped_payload[10].case = case_10;
    swapped_payload[10].truth = truth_10;
    let swapped_payload_toml = format_registry_toml(&swapped_payload);
    let mut hist_opts = ValidationOptions::for_root(&ws);
    hist_opts.check_second_files = false;
    hist_opts.previous = Some(&baseline);
    let err_renum = parse_and_validate(swapped_payload_toml.as_bytes(), &hist_opts)
        .expect_err("swapping KA-010 and KA-011 definitions must fail history check as renumbered");
    assert_eq!(err_renum.reason, Some(HarnessReason::Renumbered));
}

// ---------------------------------------------------------------------------
// 9. carriers_are_live
// ---------------------------------------------------------------------------

#[test]
fn carriers_are_live() {
    let (ws, ka, _) = load_live();
    let idmap_path = ws.join("planning/fable/beads/integration/load_state/main/idmap.json");
    let live_keys = load_exported_bead_keys(&idmap_path);
    assert!(
        live_keys.len() > 3000,
        "exported bead graph must hold the full repository key set, got {}",
        live_keys.len()
    );

    let mut unique_derivs = BTreeSet::new();
    for row in part0_8_rows(&ka) {
        unique_derivs.insert(row.derivation.clone());
    }
    assert_eq!(unique_derivs.len(), 14);

    let mut all_refs = Vec::new();
    for rel in &unique_derivs {
        all_refs.extend(collect_front_matter_bead_keys(&ws, rel));
    }
    assert!(
        !all_refs.is_empty(),
        "derivation front matters must declare carrier/owing bead keys"
    );

    verify_keys_in_graph(&all_refs, &live_keys)
        .unwrap_or_else(|missing| panic!("dead bead keys in derivation front matter: {missing:?}"));

    // Negative control: a synthetic graph fixture missing a required carrier/owing key fails.
    let mut synthetic_graph = live_keys.clone();
    assert!(synthetic_graph.remove("N00-33"));
    let err_missing_real = verify_keys_in_graph(&all_refs, &synthetic_graph)
        .expect_err("removing live key N00-33 from synthetic graph must fail");
    assert!(
        err_missing_real.iter().any(|(_, k)| k == "N00-33"),
        "failure must name missing key N00-33: {err_missing_real:?}"
    );

    let mut refs_with_dead = all_refs;
    refs_with_dead.push((
        "synthetic:KA-001.carrier".to_owned(),
        "BD-999999".to_owned(),
    ));
    let err_dead = verify_keys_in_graph(&refs_with_dead, &live_keys)
        .expect_err("dead key BD-999999 must be rejected");
    assert_eq!(
        err_dead,
        vec![(
            "synthetic:KA-001.carrier".to_owned(),
            "BD-999999".to_owned()
        )]
    );
}

// ---------------------------------------------------------------------------
// 10. STD-TEST §2 per-row M0 bindings (KA-005, KA-007, KA-018, KA-028)
// ---------------------------------------------------------------------------

#[test]
fn ka_005_ppo_negative_advantage_clip_side() {
    let (ws, ka, _) = load_live();
    let row = ka.get("KA-005").expect("KA-005 present");
    assert_eq!(row.due, "M0");
    assert_eq!(row.derivation, "docs/derivations/ppo-update-admission.md");
    let deriv = fs::read_to_string(ws.join(&row.derivation)).expect("read KA-005 derivation");
    assert!(deriv.contains("08e9195c6faea3363377b7fdfb6d6b07f5b552f3"));

    // Exact rational PPO surrogate with negative advantage A = -1 and clip eps = 1/5:
    // min(r * A, clip(r, 1 - eps, 1 + eps) * A).
    let adv = Rat::int(-1);
    let lo = r(4, 5);
    let hi = r(6, 5);
    let clip_ratio = |rho: Rat| {
        if rho < lo {
            lo
        } else if rho > hi {
            hi
        } else {
            rho
        }
    };
    let surrogate = |rho: Rat| {
        let unclipped = rho * adv;
        let clipped = clip_ratio(rho) * adv;
        if unclipped < clipped {
            unclipped
        } else {
            clipped
        }
    };

    // At rho = 1/2 < 1 - eps = 4/5: clipped term (-4/5) is strictly smaller than unclipped (-1/2).
    assert_eq!(surrogate(r(1, 2)), r(-4, 5));
    // At rho = 1: exact -1.
    assert_eq!(surrogate(Rat::int(1)), Rat::int(-1));
    // At rho = 3/2 > 1 + eps: unclipped (-3/2) is smaller than clipped (-6/5), so penalty stays active.
    assert_eq!(surrogate(r(3, 2)), r(-3, 2));

    // Negative control: clipping on the wrong side (taking max instead of min, or bounding above at 1+eps)
    // fails to clip rho = 1/2 to -4/5.
    let wrong_side_max = {
        let unclipped = r(1, 2) * adv;
        let clipped = clip_ratio(r(1, 2)) * adv;
        if unclipped > clipped {
            unclipped
        } else {
            clipped
        }
    };
    assert_eq!(wrong_side_max, r(-1, 2));
    assert_ne!(wrong_side_max, surrogate(r(1, 2)));
}

#[test]
fn ka_007_stride_byte_to_element_conversion() {
    let (ws, ka, _) = load_live();
    let row = ka.get("KA-007").expect("KA-007 present");
    assert_eq!(row.due, "M0");
    assert_eq!(row.derivation, "docs/derivations/stride-convention.md");
    let deriv = fs::read_to_string(ws.join(&row.derivation)).expect("read KA-007 derivation");
    assert!(deriv.contains("1c6450814adedf930d57985256f38b30a4def450"));
    assert!(deriv.contains("d138a752cf7fe4abd5ba4baae3f6597c2202461e"));

    // A contiguous 2x2 f32 view over a 16-element buffer (§33.11, KA-777): franken_numpy stores
    // byte strides (8, 4), frankentorch indexes in elements, here (2, 1).
    let buffer: [f32; 16] = std::array::from_fn(|i| i as f32);
    let read = |strides: [usize; 2], index: [usize; 2]| {
        buffer[strides[0] * index[0] + strides[1] * index[1]]
    };
    let byte_strides = [8_usize, 4];
    let item_bytes = std::mem::size_of::<f32>();
    assert!(byte_strides.iter().all(|s| s % item_bytes == 0));
    let elem_strides = byte_strides.map(|s| s / item_bytes);
    assert_eq!(elem_strides, [2, 1]);
    assert_eq!(read(elem_strides, [1, 1]).to_bits(), 3.0_f32.to_bits());
    assert!(truth_text(row).contains("element 3"));

    // Negative control: the byte strides copied verbatim address element 12, in bounds, with no fault.
    assert_eq!(read(byte_strides, [1, 1]).to_bits(), 12.0_f32.to_bits());
}

#[test]
fn ka_018_boundary_screen_65536_counts() {
    let (ws, ka, _) = load_live();
    let row = ka.get("KA-018").expect("KA-018 present");
    assert_eq!(row.due, "M0");
    assert_eq!(row.owner, "BET-08");
    assert_eq!(row.derivation, "docs/derivations/boundary-screen-65536.md");
    let deriv = fs::read_to_string(ws.join(&row.derivation)).expect("read KA-018 derivation");
    assert!(deriv.contains("PILOT-PT-15"));

    // Exact 65,536-case dense 2^-28 lattice from docs/derivations/boundary-screen-65536.md.
    let h: i64 = 1_i64 << 27;
    let scale = 2.0_f32.powi(-28);
    let defer_threshold = 2.0_f32.powi(-21);
    let mut ties = 0_usize;
    let mut false_admissions = 0_usize;
    let mut false_exclusions = 0_usize;
    let mut guarded_errors = 0_usize;

    for n in 0_i64..65_536 {
        let a = h + ((65_537 * n) % (h + 1));
        let b = (a + h) / 4 + (n % 9) - 4;
        let exact = 4 * b < a + h;
        if 4 * b == a + h {
            ties += 1;
            assert!(!exact, "strict predicate must reject exact ties");
        }

        let u = std::hint::black_box((a as f32) * scale);
        let eps = std::hint::black_box((b as f32) * scale);
        let s = std::hint::black_box(u + 0.5_f32);
        let res = std::hint::black_box(s - std::hint::black_box(4.0_f32 * eps));
        let bare = res > 0.0_f32;
        if bare && !exact {
            false_admissions += 1;
        } else if !bare && exact {
            false_exclusions += 1;
        }

        let guarded = if res.abs() <= defer_threshold {
            exact
        } else {
            bare
        };
        if guarded != exact {
            guarded_errors += 1;
        }
    }

    assert_eq!(ties, 1_820);
    // Negative control: unguarded f32 comparison reproduces the recorded errors.
    assert_eq!(false_admissions, 452);
    assert_eq!(false_exclusions, 23_438);
    // Guarded comparison with exact fallback achieves zero errors.
    assert_eq!(guarded_errors, 0);
}

#[test]
fn ka_028_claim_product_api_has_no_forgery_paths() {
    let (ws, ka, _) = load_live();
    let row = ka.get("KA-028").expect("KA-028 present");
    assert_eq!(row.due, "M0");
    assert_eq!(row.tier, "G0");
    assert_eq!(row.derivation, "docs/derivations/claim-product.md");

    let evidence_src = fs::read_to_string(ws.join("crates/frob-core/src/evidence.rs"))
        .expect("read crates/frob-core/src/evidence.rs");

    // Three forbidden APIs must not exist on ClaimProduct:
    // 1. No public setter mutating class.
    assert!(
        !evidence_src.contains("pub fn set_class"),
        "ClaimProduct must not expose a public class setter"
    );
    // 2. No public ClaimProduct::new accepting an arbitrary EvidenceClass.
    assert!(
        !evidence_src.contains("pub fn new(kind: ClaimKind, class: EvidenceClass"),
        "ClaimProduct must not expose a public constructor taking an explicit EvidenceClass"
    );
    // 3. No From<ClaimProduct> conversion into Proved.
    assert!(
        !evidence_src.contains("impl From<ClaimProduct> for Proved"),
        "ClaimProduct must not convert into a Proved value"
    );
    // The compile_fail doctests pinning those three absences must remain in evidence.rs.
    assert!(evidence_src.contains("compile_fail,E0599"));
    assert!(evidence_src.contains("compile_fail,E0616"));
    assert!(evidence_src.contains("p.set_class(EvidenceClass::Proved);"));
    assert!(evidence_src.contains("p.class = EvidenceClass::Proved;"));
    assert!(evidence_src.contains("ClaimProduct::new(ClaimKind::Proof, EvidenceClass::Proved)"));
}
