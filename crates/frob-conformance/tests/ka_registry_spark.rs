#![deny(unsafe_code)]

//! Spark known-answer registry suite (`N21-KA`, KA-525 to KA-552, Appendix M.20, `GATE-GAUNT-02`).
//!
//! Host arithmetic using exact `i128` rationals and IEEE-754 `f32`, the live single-file
//! `crates/frob-conformance/registry/known_answers.toml`, the 26 `docs/derivations/spark-*.md`
//! derivation files, `registries/gates.toml`, `registry/pilots.toml`, `idmap.json`, and isolated
//! scratch copies for `N38b-05` seeding and negative controls (zero mocks).

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::hint::black_box;
use std::ops::{Add, Div, Mul, Neg, Sub};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::controls::CONTROLS_PATH;
use frob_conformance::counterexamples::{RULE_GATES_PATH, extract_plant_ids, seed_tree};
use frob_conformance::gates_v0::{GATES_PATH, GateRegistry};
use frob_conformance::known_answers::{
    Eligibility, RegistryReport, ValidationOptions, format_registry_toml, is_no_stated_control,
    load_and_validate, load_derivation_file, parse_and_validate, scan_second_files,
};
use frob_conformance::pilots::PILOTS_PATH;
use frob_conformance::reasons::HarnessReason;
use frob_core::id::hash_blob;
use frob_core::registry::toml::Value;
use frob_core::testkit::registry::{
    COUNTEREXAMPLES_PATH, KNOWN_ANSWERS_PATH, KnownAnswers, Row, Tolerance,
};

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

const IDMAP_PATH: &str = "planning/fable/beads/integration/load_state/main/idmap.json";
const SPARK_START: u32 = 525;
const SPARK_END: u32 = 552;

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

    fn pow(self, exp: u32) -> Self {
        Self::new(self.num.pow(exp), self.den.pow(exp))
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
// Workspace, derivation, and carrier-key helpers
// ---------------------------------------------------------------------------

fn workspace_root() -> PathBuf {
    for var in [
        "FROB_SPARK_KA_ROOT",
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
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("ka-spark-{tag}-{}-{n}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn copy_dir_all(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).expect("mkdir scratch subdir");
    for entry in fs::read_dir(src).expect("read source dir") {
        let entry = entry.expect("dir entry");
        let path = entry.path();
        let target = dst.join(entry.file_name());
        if path.is_dir() {
            copy_dir_all(&path, &target);
        } else if path.is_file() {
            fs::copy(&path, &target).expect("copy scratch support file");
        }
    }
}

fn load_live(ws: &Path) -> (KnownAnswers, RegistryReport) {
    let opts = ValidationOptions::for_root(ws);
    load_and_validate(ws, &opts).expect("load and validate live known_answers.toml")
}

fn spark_ids() -> Vec<String> {
    (SPARK_START..=SPARK_END)
        .map(|n| format!("KA-{n:03}"))
        .collect()
}

fn spark_rows(ka: &KnownAnswers) -> Vec<&Row> {
    spark_ids()
        .iter()
        .map(|id| {
            let row = ka.get(id);
            assert!(
                row.is_some(),
                "missing required Spark row `{id}` in known_answers.toml"
            );
            row.expect("checked Some above")
        })
        .collect()
}

fn truth_text(row: &Row) -> &str {
    assert!(
        matches!(row.truth.value, Value::Str(_)),
        "row `{}` expected string truth, got {:?}",
        row.id,
        row.truth.value
    );
    match &row.truth.value {
        Value::Str(s) => s.as_str(),
        _ => "",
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

fn collect_front_matter_bead_keys(ws: &Path, deriv_rel: &str) -> Vec<(String, String)> {
    let parsed = load_derivation_file(ws, deriv_rel);
    assert!(
        parsed.is_ok(),
        "failed parsing derivation `{deriv_rel}`: {:?}",
        parsed.err()
    );
    let df_opt = parsed.expect("checked Ok above");
    assert!(df_opt.is_some(), "missing derivation file `{deriv_rel}`");
    let df = df_opt.expect("checked Some above");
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
                let tag = t[start + 1..end].trim();
                if !tag.is_empty() {
                    keys.push((format!("{deriv_rel}:{}.tests", entry.id), tag.to_owned()));
                }
            }
        }
    }
    keys
}

/// Parse flat `"KEY": "frob-..."` object keys from `idmap.json` without external JSON crates.
fn load_exported_bead_keys(path: &Path) -> BTreeSet<String> {
    let text = fs::read_to_string(path).expect("read exported bead graph idmap.json");
    let mut keys = BTreeSet::new();
    let bytes = text.as_bytes();
    let mut i = 0usize;
    let mut expect_key = true;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                i += 1;
                let mut s = String::new();
                while i < bytes.len() {
                    if bytes[i] == b'\\' && i + 1 < bytes.len() {
                        s.push(bytes[i + 1] as char);
                        i += 2;
                    } else if bytes[i] == b'"' {
                        i += 1;
                        break;
                    } else {
                        s.push(bytes[i] as char);
                        i += 1;
                    }
                }
                if expect_key {
                    keys.insert(s);
                    expect_key = false;
                }
            }
            b',' => {
                expect_key = true;
                i += 1;
            }
            _ => i += 1,
        }
    }
    keys
}

/// Check that every carrier bead key referenced in `row`'s derivation resolves in `known_keys`.
fn check_row_carriers(ws: &Path, row: &Row, known_keys: &BTreeSet<String>) -> Result<(), String> {
    let keys = collect_front_matter_bead_keys(ws, &row.derivation);
    if keys.is_empty() {
        return Err(format!(
            "row `{}` derivation `{}` names no carrier bead key",
            row.id, row.derivation
        ));
    }
    let mut missing = Vec::new();
    for (loc, key) in keys {
        if !known_keys.contains(&key) {
            missing.push(format!("{loc} -> `{key}`"));
        }
    }
    if !missing.is_empty() {
        return Err(format!(
            "dangling carrier bead key(s) for `{}`: {}",
            row.id,
            missing.join(", ")
        ));
    }
    Ok(())
}

/// Check whether a recorded gate PASS may cite `ka_id` under the current registry report.
///
/// Refuses any row whose tolerance is `to-set` (`obligation: tolerance`) or whose eligibility
/// is not `Eligible` when a gate attempts to cite it as passing.
fn check_gate_citation_allowed(
    gate_id: &str,
    ka_id: &str,
    ka: &KnownAnswers,
    report: &RegistryReport,
) -> Result<(), String> {
    let row = ka
        .get(ka_id)
        .ok_or_else(|| format!("gate `{gate_id}` cites missing KA row `{ka_id}`"))?;
    let rep = report
        .row(ka_id)
        .ok_or_else(|| format!("gate `{gate_id}` missing report row for `{ka_id}`"))?;
    if matches!(row.tolerance, Tolerance::ToSet) || rep.has_state(&Eligibility::ObligationTolerance)
    {
        return Err(format!(
            "gate `{gate_id}` cannot record PASS citing `{ka_id}`: tolerance is `to-set` (`obligation: tolerance`)"
        ));
    }
    if rep.has_state(&Eligibility::ObligationDerivation) {
        return Err(format!(
            "gate `{gate_id}` cannot record PASS citing `{ka_id}`: `obligation: derivation`"
        ));
    }
    if rep.has_state(&Eligibility::ObligationRerun) {
        return Err(format!(
            "gate `{gate_id}` cannot record PASS citing `{ka_id}`: `obligation: rerun`"
        ));
    }
    if rep.has_state(&Eligibility::ObligationControl) {
        return Err(format!(
            "gate `{gate_id}` cannot record PASS citing `{ka_id}`: `obligation: control`"
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 1. ka_registry_spark_is_complete
// ---------------------------------------------------------------------------

#[test]
fn ka_registry_spark_is_complete() {
    let ws = workspace_root();
    let (ka, _report) = load_live(&ws);

    // Exact 28-key chapter set KA-525..=KA-552.
    let chapter_ids: BTreeSet<String> = ka
        .all()
        .iter()
        .filter(|r| {
            r.id.strip_prefix("KA-")
                .and_then(|s| s.parse::<u32>().ok())
                .is_some_and(|n| (SPARK_START..=SPARK_END).contains(&n))
        })
        .map(|r| r.id.clone())
        .collect();
    let expected: BTreeSet<String> = spark_ids().into_iter().collect();
    assert_eq!(
        chapter_ids, expected,
        "Spark chapter key set must equal exactly KA-525..=KA-552 (28 keys)"
    );
    assert_eq!(chapter_ids.len(), 28);

    // No forbidden second file `registry/known_answers/spark.toml` exists.
    assert!(
        !ws.join("crates/frob-conformance/registry/known_answers/spark.toml")
            .exists(),
        "forbidden second known-answer file spark.toml must not exist"
    );
    assert!(
        !ws.join("registries/known_answers/spark.toml").exists(),
        "forbidden second known-answer file under registries/ must not exist"
    );

    // Negative control: creating a scratch `registry/known_answers/spark.toml` is refused with KaSecondFile.
    let second_ws = scratch_dir("second-file");
    let bad_path = second_ws.join("crates/frob-conformance/registry/known_answers/spark.toml");
    fs::create_dir_all(bad_path.parent().expect("parent")).expect("mkdir");
    fs::write(&bad_path, "schema = \"frob.gauntlet.known-answers/1\"\n").expect("write");
    let err_second = scan_second_files(&second_ws).expect_err("second KA file must be refused");
    assert_eq!(err_second.reason, Some(HarnessReason::KaSecondFile));

    // Every GATE-SPARK-* owner and gate-tolerance target exists in `registries/gates.toml`.
    let gates = GateRegistry::load(&ws).expect("load registries/gates.toml");
    for row in spark_rows(&ka) {
        if row.owner.starts_with("GATE-SPARK-") {
            assert!(
                gates.get(&row.owner).is_some(),
                "row `{}` names unknown gate `{}`",
                row.id,
                row.owner
            );
        }
        if let Tolerance::Gate(ref gid) = row.tolerance {
            assert!(
                gates.get(gid).is_some(),
                "row `{}` tolerance gate `{gid}` missing from registries/gates.toml",
                row.id
            );
        }
    }

    // D0 canonical TOML round-trip determinism.
    let canon_a = format_registry_toml(ka.all());
    let canon_b = format_registry_toml(ka.all());
    assert_eq!(
        hash_blob(canon_a.as_bytes()),
        hash_blob(canon_b.as_bytes()),
        "canonical TOML BLAKE3 must be D0 identical"
    );

    // Negative control (deleted row): removing KA-530 from live known_answers.toml fails validation.
    let raw_live = fs::read_to_string(ws.join(KNOWN_ANSWERS_PATH)).expect("read live toml");
    let start = raw_live
        .find("[[ka]]\nid = \"KA-530\"")
        .expect("find KA-530");
    let end = raw_live
        .find("[[ka]]\nid = \"KA-531\"")
        .expect("find KA-531");
    let without_530 = format!("{}{}", &raw_live[..start], &raw_live[end..]);
    let mut del_opts = ValidationOptions::for_root(&ws);
    del_opts.check_second_files = false;
    let err_del = parse_and_validate(without_530.as_bytes(), &del_opts)
        .expect_err("deleting KA-530 must fail registry validation");
    assert_eq!(
        err_del.reason,
        Some(HarnessReason::MissingNumber),
        "expected MissingNumber for deleted KA-530, got {err_del}"
    );
    assert!(err_del.to_string().contains("KA-530"), "{err_del}");
}

// ---------------------------------------------------------------------------
// 2. ka_registry_spark_fields_present
// ---------------------------------------------------------------------------

#[test]
fn ka_registry_spark_fields_present() {
    let ws = workspace_root();
    let (ka, report) = load_live(&ws);
    let known_beads = load_exported_bead_keys(&ws.join(IDMAP_PATH));

    let allowed_tiers: BTreeSet<&str> = ["G0", "G1", "G4", "G5"].into_iter().collect();
    let mut tier_counts: BTreeMap<&str, usize> = BTreeMap::new();
    let mut to_set_ids = Vec::new();
    let mut open_ctrl_ids = Vec::new();

    for row in spark_rows(&ka) {
        assert!(!row.section.trim().is_empty(), "{} empty section", row.id);
        assert!(!row.fixture.trim().is_empty(), "{} empty fixture", row.id);
        assert!(!row.case.trim().is_empty(), "{} empty case", row.id);
        assert!(!truth_text(row).trim().is_empty(), "{} empty truth", row.id);
        assert!(
            allowed_tiers.contains(row.tier.as_str()),
            "{} invalid Spark tier `{}` (expected G0/G1/G4/G5)",
            row.id,
            row.tier
        );
        *tier_counts.entry(row.tier.as_str()).or_insert(0) += 1;
        assert!(!row.sites.is_empty(), "{} empty sites", row.id);
        assert!(
            !row.control.text.trim().is_empty(),
            "{} control.text must never be blank",
            row.id
        );
        assert!(!row.due.trim().is_empty(), "{} empty due", row.id);
        assert!(
            !row.derivation.trim().is_empty(),
            "{} empty derivation path",
            row.id
        );

        let parsed_deriv = load_derivation_file(&ws, &row.derivation);
        assert!(
            parsed_deriv.is_ok(),
            "{} derivation parse error: {:?}",
            row.id,
            parsed_deriv.err()
        );
        let deriv_opt = parsed_deriv.expect("checked Ok");
        assert!(
            deriv_opt.is_some(),
            "{} missing derivation `{}`",
            row.id,
            row.derivation
        );
        let deriv = deriv_opt.expect("checked Some");
        assert!(
            deriv.front_matter.serves_row(row),
            "{} derivation `{}` does not list row in front matter",
            row.id,
            row.derivation
        );

        // Every carrier bead key resolves in idmap.json.
        let carrier_res = check_row_carriers(&ws, row, &known_beads);
        assert!(carrier_res.is_ok(), "{:?}", carrier_res.err());

        // No Spark row triggers a false boundary-only control flag.
        let rrep_opt = report.row(&row.id);
        assert!(rrep_opt.is_some(), "missing report entry for {}", row.id);
        let rrep = rrep_opt.expect("checked Some");
        assert!(
            !rrep.has_flag(HarnessReason::BoundaryOnly),
            "{} unexpectedly flagged boundary-only: {}",
            row.id,
            row.control.text
        );
        assert!(
            !rrep.has_state(&Eligibility::ObligationDerivation),
            "{} must not have obligation: derivation",
            row.id
        );

        if matches!(row.tolerance, Tolerance::ToSet) {
            to_set_ids.push(row.id.clone());
        }
        if is_no_stated_control(&row.control) {
            open_ctrl_ids.push(row.id.clone());
        }
    }

    // Appendix M.20 tier distribution: G0=8, G1=13, G4=3, G5=4 (sum 28).
    assert_eq!(tier_counts.get("G0").copied().unwrap_or(0), 8);
    assert_eq!(tier_counts.get("G1").copied().unwrap_or(0), 13);
    assert_eq!(tier_counts.get("G4").copied().unwrap_or(0), 3);
    assert_eq!(tier_counts.get("G5").copied().unwrap_or(0), 4);

    // Exact 3 `to-set` tolerances and 3 open controls.
    assert_eq!(to_set_ids, vec!["KA-547", "KA-548", "KA-549"]);
    assert_eq!(open_ctrl_ids, vec!["KA-548", "KA-549", "KA-550"]);

    // KA-552 records printed value 14,292 vs exact 14,291.67.
    assert_eq!(ka.get("KA-552").expect("KA-552").printed, "14,292");

    // Reconciliation notes stored in the derivation files of the rows they concern.
    let ka547_md = fs::read_to_string(ws.join("docs/derivations/spark-padding-overhead.md"))
        .expect("read KA-547 derivation");
    assert!(
        ka547_md.contains("OPEN-SPARK-3")
            && ka547_md.contains("36 bucket")
            && ka547_md.contains("48 bucket"),
        "KA-547 derivation must store Reconciliation Note 1"
    );

    let ka529_md = fs::read_to_string(ws.join("docs/derivations/spark-boundary-corpus.md"))
        .expect("read KA-529/530 derivation");
    assert!(
        ka529_md.contains("PILOT-PT-15") && ka529_md.contains("GATE-SPARK-08"),
        "KA-529/530 derivation must store Reconciliation Note 3"
    );

    let ka531_md = fs::read_to_string(ws.join("docs/derivations/spark-guarded-predicate-bound.md"))
        .expect("read KA-531 derivation");
    assert!(
        ka531_md.contains("PILOT-PT-15") && ka531_md.contains("PO-SPARK-02"),
        "KA-531 derivation must store Reconciliation Note 3"
    );

    let ka527_md = fs::read_to_string(ws.join("docs/derivations/spark-double-float-canaries.md"))
        .expect("read KA-527/528 derivation");
    assert!(
        ka527_md.contains("spark.fast-math")
            && ka527_md.contains("two_sum_folded")
            && ka527_md.contains("two_prod_folded"),
        "KA-527/528 derivation must store Reconciliation Note 8"
    );

    let ka535_md = fs::read_to_string(ws.join("docs/derivations/spark-slot-permutation-digest.md"))
        .expect("read KA-535 derivation");
    assert!(
        ka535_md.contains("GATE-SPARK-15") && ka535_md.contains("INV-NUM-01"),
        "KA-535 derivation must store Reconciliation Note 9"
    );
}

// ---------------------------------------------------------------------------
// 3. ka_registry_spark_arithmetic_rows_recompute (exact i128 rationals)
// ---------------------------------------------------------------------------

#[test]
fn ka_registry_spark_arithmetic_rows_recompute() {
    let ws = workspace_root();
    let (ka, _) = load_live(&ws);

    // KA-551 interior: ceil(10 / 0.16) = 63, ceil(3 / 0.16) = 19 -> 63*63*19 = 75,411 slots, 301,644 B.
    let nx_int = (10_i128 * 100 + 16 - 1) / 16;
    let nz_int = (3_i128 * 100 + 16 - 1) / 16;
    assert_eq!((nx_int, nz_int), (63, 19));
    let slots_int = nx_int * nx_int * nz_int;
    assert_eq!(slots_int, 75_411);
    assert_eq!(slots_int * 4, 301_644);
    assert!(truth_text(ka.get("KA-551").expect("KA-551")).contains("75,411"));

    // KA-552 Cholesky ops n^3/3 and iterative-refinement ratio 9k/n.
    let chol_18 = r(18_i128.pow(3), 3);
    assert_eq!(chol_18, Rat::int(1_944));
    let chol_35 = r(35_i128.pow(3), 3);
    assert_eq!(chol_35, r(42_875, 3));
    assert!(chol_35.matches_printed_decimal(r(1_429_167, 100), 2));
    assert!(chol_35.matches_printed_decimal(Rat::int(14_292), 0));
    let ratio_27_7 = r(9 * 7, 27);
    assert_eq!(ratio_27_7, r(7, 3));
    assert!(ratio_27_7.matches_printed_decimal(r(233, 100), 2));
    assert!(ratio_27_7.matches_printed_decimal(r(23, 10), 1));
    let ratio_35_6 = r(9 * 6, 35);
    assert_eq!(ratio_35_6, r(54, 35));
    assert!(ratio_35_6.matches_printed_decimal(r(154, 100), 2));
    assert!(ratio_35_6.matches_printed_decimal(r(15, 10), 1));
    let t552 = truth_text(ka.get("KA-552").expect("KA-552"));
    assert!(t552.contains("1,944") && t552.contains("14,291.67") && t552.contains("14,292"));

    // KA-549 specialization ceiling from step trace (262 ns total, 53 ns specializable -> 209 ns residual).
    let s_inf = r(262, 209);
    assert!(s_inf.matches_printed_decimal(r(12_536, 10_000), 4));
    assert!(s_inf.matches_printed_decimal(r(125, 100), 2));
    let s_2x = r(262, 1) / (r(209, 1) + r(53, 2));
    assert_eq!(s_2x, r(524, 471));
    assert!(s_2x.matches_printed_decimal(r(111, 100), 2));
    let s_16pct = Rat::int(1) / (Rat::int(1) - r(16, 100));
    assert_eq!(s_16pct, r(25, 21));
    assert!(s_16pct.matches_printed_decimal(r(119, 100), 2));
    let s_third = Rat::int(1) / (Rat::int(1) - r(1, 3));
    assert_eq!(s_third, r(3, 2));
    let t549 = truth_text(ka.get("KA-549").expect("KA-549"));
    assert!(t549.contains("262/209 = 1.25") && t549.contains("1.11") && t549.contains("1.19"));

    // KA-550 fleet ceiling: Mac share over 2x RTX 4090 pair and 1/(1 - g) >= 1.5 <=> g >= 1/3.
    assert_eq!(r(25, 100) / Rat::int(2), r(125, 1000));
    assert_eq!(r(60, 100) / Rat::int(2), r(30, 100));
    assert_eq!(Rat::int(1) / (Rat::int(1) - r(1, 3)), r(3, 2));
    let t550 = truth_text(ka.get("KA-550").expect("KA-550"));
    assert!(t550.contains("0.125") && t550.contains("0.30"));

    // KA-547 even mix of (18, 35): Omega_1, Omega_2, Omega_3.
    let e_l1 = (Rat::int(18) + Rat::int(35)) / Rat::int(2);
    let e_l2 = (Rat::int(18 * 18) + Rat::int(35 * 35)) / Rat::int(2);
    let e_l3 = (Rat::int(18_i128.pow(3)) + Rat::int(35_i128.pow(3))) / Rat::int(2);
    let om1 = Rat::int(35) / e_l1;
    let om2 = Rat::int(35 * 35) / e_l2;
    let om3 = Rat::int(35_i128.pow(3)) / e_l3;
    assert_eq!(om1, r(70, 53));
    assert_eq!(om2, r(2450, 1549));
    assert_eq!(om3, r(85_750, 48_707));
    assert!(om1.matches_printed_decimal(r(1321, 1000), 3));
    assert!(om2.matches_printed_decimal(r(1582, 1000), 3));
    assert!(om3.matches_printed_decimal(r(1761, 1000), 3));

    // KA-548 break-even: L / ((1 - 1/Omega) * t) for Omega = 1.3, t = 0.5 us, L = 300 & 600 us.
    let omega = r(13, 10);
    let t_step = r(1, 2);
    let savings_per_world = (Rat::int(1) - Rat::int(1) / omega) * t_step;
    assert_eq!(savings_per_world, r(3, 26));
    assert_eq!(Rat::int(300) / savings_per_world, Rat::int(2_600));
    assert_eq!(Rat::int(600) / savings_per_world, Rat::int(5_200));
    let t548 = truth_text(ka.get("KA-548").expect("KA-548"));
    assert!(t548.contains("2,600") && t548.contains("5,200"));

    // KA-531: 5 * 2^-25 < 2^-21.
    let err_bound = r(5, 1_i128 << 25);
    let defer_thresh = r(1, 1_i128 << 21);
    assert!(err_bound < defer_thresh);
    assert_eq!(defer_thresh / err_bound, r(16, 5));

    // KA-532: element stride (2, 1) -> [1, 1] = 3; byte stride (8, 4) -> [1, 1] = 12.
    assert_eq!(2 + 1, 3);
    assert_eq!(8 + 4, 12);
}

// ---------------------------------------------------------------------------
// 4. ka_registry_spark_f32_rows_recompute (host f32 + exact check)
// ---------------------------------------------------------------------------

#[test]
fn ka_registry_spark_f32_rows_recompute() {
    // KA-526: (1 + 2^-12)*(1 + 2^-12) - (1 + 2^-11) = 0 without contraction, 2^-24 with FMA.
    let a = black_box(1.0_f32 + 2.0_f32.powi(-12));
    let c = black_box(1.0_f32 + 2.0_f32.powi(-11));
    let prod = black_box(a * a);
    let uncontracted = black_box(prod - c);
    assert_eq!(
        uncontracted, 0.0_f32,
        "KA-526 without contraction must round tie to even and yield 0"
    );
    let fused = black_box(a.mul_add(a, -c));
    assert_eq!(
        fused,
        2.0_f32.powi(-24),
        "KA-526 fused form must yield exact 2^-24"
    );
    // Exact rational confirmation of the tie 1 + 2^-11 + 2^-24.
    let a_rat = Rat::int(1) + r(1, 1_i128 << 12);
    let c_rat = Rat::int(1) + r(1, 1_i128 << 11);
    assert_eq!(a_rat * a_rat - c_rat, r(1, 1_i128 << 24));

    // KA-529: 2^24 + 1 = 16,777,217 rounds to 16,777,216 in bare f32.
    let n_exact: u32 = 16_777_216;
    let n_plus_1: u32 = 16_777_217;
    assert!(n_exact < n_plus_1);
    assert_eq!(
        black_box(n_plus_1 as f32),
        black_box(n_exact as f32),
        "KA-529 bare f32 must round 16,777,217 to 16,777,216"
    );
    let bare_lt = black_box(n_exact as f32) < black_box(n_plus_1 as f32);
    assert!(!bare_lt, "KA-529 bare f32 predicate must return false");

    // KA-527: FastTwoSum(1, 2^-30) == (1, 2^-30) vs folded mutant (1, 0).
    let x = black_box(1.0_f32);
    let y = black_box(2.0_f32.powi(-30));
    let s = black_box(x + y);
    let e_sum = black_box(y - black_box(s - x));
    assert_eq!((s, e_sum), (1.0_f32, 2.0_f32.powi(-30)));
    assert_ne!(e_sum, 0.0_f32, "folded sum error term 0 must be caught");

    // KA-528: Dekker split product (splitter 4097 = 2^12 + 1) of (1 + 2^-12) with itself.
    let splitter = black_box(4097.0_f32);
    let t = black_box(splitter * a);
    let a_hi = black_box(t - black_box(t - a));
    let a_lo = black_box(a - a_hi);
    let p = black_box(a * a);
    let e_prod = black_box(
        black_box(
            black_box(black_box(a_hi * a_hi) - p) + black_box(2.0_f32 * black_box(a_hi * a_lo)),
        ) + black_box(a_lo * a_lo),
    );
    assert_eq!(
        (p, e_prod),
        (1.0_f32 + 2.0_f32.powi(-11), 2.0_f32.powi(-24))
    );
    assert_ne!(
        e_prod, 0.0_f32,
        "folded product error term 0 must be caught"
    );

    // KA-533: select(true, 1.0, +inf) == 1.0 vs arithmetic blend m*a + (1-m)*b == NaN.
    let sel_val = if black_box(true) {
        black_box(1.0_f32)
    } else {
        black_box(f32::INFINITY)
    };
    assert_eq!(sel_val, 1.0_f32);
    let m = black_box(1.0_f32);
    let blend = black_box(m * black_box(1.0_f32) + (1.0_f32 - m) * black_box(f32::INFINITY));
    assert!(blend.is_nan(), "blend mutant must produce NaN on 0 * inf");
}

// ---------------------------------------------------------------------------
// 5. ka_registry_spark_padding_recompute (exact rationals: KA-547 & KA-551)
// ---------------------------------------------------------------------------

#[test]
fn ka_registry_spark_padding_recompute() {
    // Helper: compute Omega_p = L_max^p / E[L^p] and check 1/r <= Omega_p <= r^(-p).
    let check_mix = |w18: Rat, w35: Rat, exp_printed: [(Rat, u32); 3]| {
        assert_eq!(w18 + w35, Rat::int(1));
        let l_max = Rat::int(35);
        let mean = w18 * Rat::int(18) + w35 * Rat::int(35);
        let ratio_r = mean / l_max;
        let inv_r = Rat::int(1) / ratio_r;

        for (idx, &(printed, dp)) in exp_printed.iter().enumerate() {
            let p = (idx + 1) as u32;
            let e_lp = w18 * Rat::int(18).pow(p) + w35 * Rat::int(35).pow(p);
            let omega_p = l_max.pow(p) / e_lp;
            assert!(
                omega_p >= inv_r && omega_p <= inv_r.pow(p),
                "p={p}: expected 1/r ({inv_r:?}) <= Omega_p ({omega_p:?}) <= r^-p ({:?})",
                inv_r.pow(p)
            );
            assert!(
                omega_p.matches_printed_decimal(printed, dp),
                "p={p}: Omega_p ({omega_p:?}) must match printed {printed:?} to {dp} dp"
            );
        }
    };

    // Even 50/50 mix: 1.32, 1.58, 1.76 (and 3 dp: 1.321, 1.582, 1.761).
    check_mix(
        r(1, 2),
        r(1, 2),
        [(r(132, 100), 2), (r(158, 100), 2), (r(176, 100), 2)],
    );
    // 90/10 mix: 1.78, 2.96, 4.50 (printed 1.8, 3.0, 4.5).
    check_mix(
        r(9, 10),
        r(1, 10),
        [(r(178, 100), 2), (r(296, 100), 2), (r(450, 100), 2)],
    );
    check_mix(
        r(9, 10),
        r(1, 10),
        [(r(18, 10), 1), (r(30, 10), 1), (r(45, 10), 1)],
    );

    // Worst-member bounds: (36/25)^p and (48/33)^p for p = 1, 3.
    let b36_1 = r(36, 25);
    let b36_3 = b36_1.pow(3);
    assert_eq!(b36_1, r(144, 100));
    assert!(b36_3.matches_printed_decimal(r(299, 100), 2));
    assert!(b36_3.matches_printed_decimal(r(2986, 1000), 3));

    let b48_1 = r(48, 33);
    let b48_3 = b48_1.pow(3);
    assert!(b48_1.matches_printed_decimal(r(145, 100), 2));
    assert!(b48_3.matches_printed_decimal(r(308, 100), 2));
    assert!(b48_3.matches_printed_decimal(r(31, 10), 1));

    // KA-551 warehouse counts at 4 cm (b = 0.32 m) and 2 cm (b = 0.16 m), 4-byte slots.
    let ceil_div = |num: i128, den: i128| (num + den - 1) / den;
    let wh_4cm = ceil_div(60 * 100, 32) * ceil_div(40 * 100, 32) * ceil_div(8 * 100, 32);
    assert_eq!(wh_4cm, 188 * 125 * 25);
    assert_eq!(wh_4cm, 587_500);
    assert_eq!(wh_4cm * 4, 2_350_000);

    let wh_2cm = ceil_div(60 * 100, 16) * ceil_div(40 * 100, 16) * ceil_div(8 * 100, 16);
    assert_eq!(wh_2cm, 375 * 250 * 50);
    assert_eq!(wh_2cm, 4_687_500);
    assert_eq!(wh_2cm * 4, 18_750_000);

    // Overhead strictly under 1.5%: 4 B / 512 B = 1/128 < 3/200.
    assert!(r(4, 512) < r(15, 1000));
}

// ---------------------------------------------------------------------------
// 6. ka_registry_spark_owner_cells (owner-set controls, pilots, N38b-05 seeding)
// ---------------------------------------------------------------------------

#[test]
fn ka_registry_spark_owner_cells() {
    let ws = workspace_root();
    let (ka, report) = load_live(&ws);

    // 1. Five owner-set controls hold the owner's key and text and are NOT `none stated`.
    let owner_set: &[(&str, &[&str])] = &[
        (
            "KA-541",
            &["(set: BD-179)", "(set: N21bp2-01)", "K-ledger-step"],
        ),
        (
            "KA-545",
            &["(set: N21b-16)", "still referenced by a live world"],
        ),
        ("KA-547", &["(set: N17a-04)", "E[L]", "1/r"]),
        ("KA-551", &["(set: N21c-26)", "brick side 16"]),
        ("KA-552", &["(set: N21c-25)", "chol_op_counts"]),
    ];
    for &(kid, needles) in owner_set {
        let row = ka.get(kid).expect("owner-set Spark row present");
        assert!(
            !is_no_stated_control(&row.control),
            "{kid} has owner-set control and must not read as `none stated`"
        );
        for needle in needles {
            assert!(
                row.control.text.contains(needle),
                "{kid} control.text missing `{needle}`: {}",
                row.control.text
            );
        }
    }

    // 2. KA-548..=KA-550 are `none stated` and reported `obligation: control`.
    for kid in ["KA-548", "KA-549", "KA-550"] {
        let row = ka.get(kid).expect("open-control Spark row present");
        assert!(
            is_no_stated_control(&row.control),
            "{kid} must be `none stated`"
        );
        let rrep = report.row(kid).expect("report row present");
        assert!(
            rrep.has_state(&Eligibility::ObligationControl),
            "{kid} must carry `obligation: control`, got {:?}",
            rrep.states
        );
    }

    // 3. KA-541 derivation lists both carriers (BD-179 and N21bp2-01) and their clauses.
    let ka541 = ka.get("KA-541").expect("KA-541");
    let d541 = load_derivation_file(&ws, &ka541.derivation)
        .expect("parse KA-541 derivation")
        .expect("KA-541 derivation exists");
    let c541 = d541
        .front_matter
        .row_entries
        .iter()
        .find(|e| e.id == "KA-541")
        .and_then(|e| e.carrier.as_deref())
        .unwrap_or("");
    assert!(
        c541.contains("BD-179") && c541.contains("N21bp2-01"),
        "KA-541 derivation front matter must list BD-179 and N21bp2-01, got `{c541}`"
    );
    let body541 = fs::read_to_string(ws.join(&ka541.derivation)).expect("read KA-541 body");
    assert!(
        body541.contains("BD-179")
            && body541.contains("N21bp2-01")
            && body541.contains("energy-ledger"),
        "KA-541 derivation body must document both carriers and their clauses"
    );

    // 4. FACT rows KA-529, KA-530 (PILOT-PT-15) and KA-546 (PILOT-PT-S2) name their pilots
    //    and carry `obligation: rerun` while pilots.toml reports `registered` (not reproduced).
    for &(kid, expected_pilot) in &[
        ("KA-529", "PILOT-PT-15"),
        ("KA-530", "PILOT-PT-15"),
        ("KA-546", "PILOT-PT-S2"),
    ] {
        let row = ka.get(kid).expect("FACT Spark row present");
        assert!(
            row.label.starts_with("FACT"),
            "{kid} must be labeled FACT, got `{}`",
            row.label
        );
        let df = load_derivation_file(&ws, &row.derivation)
            .expect("parse pilot derivation")
            .expect("pilot derivation exists");
        assert_eq!(
            df.front_matter.pilot.as_deref(),
            Some(expected_pilot),
            "{kid} derivation must name pilot `{expected_pilot}`"
        );
        let rrep = report.row(kid).expect("FACT report row present");
        assert!(
            rrep.has_state(&Eligibility::ObligationRerun),
            "{kid} must carry `obligation: rerun` while `{expected_pilot}` is not reproduced; states={:?}",
            rrep.states
        );
    }

    // 5. Running N38b-05 seeding (`seed_tree`) on a scratch copy assigns `NC-` IDs to every
    //    gated Spark row with a stated control and is idempotent on pass 2.
    let seed_ws = scratch_dir("seed-spark");
    for rel in [
        GATES_PATH,
        RULE_GATES_PATH,
        COUNTEREXAMPLES_PATH,
        KNOWN_ANSWERS_PATH,
        CONTROLS_PATH,
        PILOTS_PATH,
        "crates/frob-conformance/registry/allocations.toml",
        "crates/frob-conformance/registry/seed_map.toml",
        "crates/frob-conformance/registry/seed_findings.toml",
    ] {
        let src = ws.join(rel);
        if src.is_file() {
            let dst = seed_ws.join(rel);
            fs::create_dir_all(dst.parent().expect("parent")).expect("mkdir");
            fs::copy(&src, &dst).expect("copy scratch file");
        }
    }
    for dir_rel in ["docs/pilots", "receipts/pilots"] {
        let src_dir = ws.join(dir_rel);
        if src_dir.is_dir() {
            copy_dir_all(&src_dir, &seed_ws.join(dir_rel));
        }
    }
    let out1 = seed_tree(&seed_ws, None).expect("seed_tree pass 1 on scratch copy");
    let out2 = seed_tree(&seed_ws, None).expect("seed_tree pass 2 on scratch copy");
    assert!(out2.is_noop(), "second seeding pass must be a strict no-op");

    let seeded_ka: BTreeMap<&str, &Row> = out1
        .known_answers
        .iter()
        .filter(|r| !r.id.is_empty())
        .map(|r| (r.id.as_str(), r))
        .collect();
    let gated_stated = [
        "KA-525", "KA-526", "KA-529", "KA-530", "KA-534", "KA-535", "KA-536", "KA-537", "KA-538",
        "KA-539", "KA-540", "KA-541", "KA-542", "KA-543", "KA-544", "KA-545", "KA-546",
    ];
    for kid in gated_stated {
        let row = seeded_ka.get(kid).expect("seeded gated Spark row present");
        assert!(
            !row.control.nc.is_empty(),
            "after N38b-05 seeding, gated Spark row {kid} must have NC- identifier in control.nc"
        );
    }
    for kid in ["KA-548", "KA-549", "KA-550"] {
        let row = seeded_ka.get(kid).expect("seeded open Spark row present");
        assert!(
            row.control.nc.is_empty(),
            "open-control row {kid} must stay unseeded (nc = []), got {:?}",
            row.control.nc
        );
    }
}

// ---------------------------------------------------------------------------
// 7. ka_registry_spark_plant_cells (Note 7, Note 8, Note 9)
// ---------------------------------------------------------------------------

#[test]
fn ka_registry_spark_plant_cells() {
    let ws = workspace_root();
    let (ka, _) = load_live(&ws);

    let expected_plants: &[(&str, &str)] = &[
        ("KA-525", "N21c-30:spark.contraction-prelude"),
        ("KA-526", "N21c-30:spark.fused-form"),
        ("KA-527", "N21c-30:spark.folded-eft"),
        ("KA-528", "N21c-30:spark.folded-eft"),
        ("KA-529", "N21c-30:spark.bare-f32-strict"),
        ("KA-530", "N21c-30:spark.bare-f32-corpus"),
        ("KA-532", "N21c-30:spark.verbatim-strides"),
        ("KA-533", "N21a-10:blend-mutant"),
        ("KA-534", "N21c-31:spark.mixed-allowed-counterpart"),
        ("KA-535", "N21c-31:spark.digest-slot-chain"),
        ("KA-536", "N21c-31:spark.cache-corrupt"),
        ("KA-537", "N21c-31:spark.fence-disabled"),
        ("KA-538", "N21c-31:spark.specialized-reassociated"),
        ("KA-539", "N21c-31:spark.generator-constant"),
    ];

    for &(kid, expected_plant) in expected_plants {
        let row = ka.get(kid).expect("plant Spark row present");
        let plants = extract_plant_ids(&row.control.text);
        assert_eq!(
            plants,
            vec![expected_plant.to_owned()],
            "{kid} must extract exact plant `{expected_plant}`, got {plants:?} from `{}`",
            row.control.text
        );
    }

    // Note 8: KA-527 and KA-528 must carry no fast-math plant identifier.
    for kid in ["KA-527", "KA-528"] {
        let row = ka.get(kid).expect("KA-527/528");
        assert!(
            !row.control.text.contains("spark.fast-math"),
            "{kid} must not list fast-math as a plant ID"
        );
    }

    // Note 9: KA-535 owner is GATE-SPARK-15.
    assert_eq!(
        ka.get("KA-535").expect("KA-535").owner,
        "GATE-SPARK-15",
        "KA-535 owner must be GATE-SPARK-15 (Note 9)"
    );
}

// ---------------------------------------------------------------------------
// 8. ka_registry_rejects_to_set_citation (negative control)
// ---------------------------------------------------------------------------

#[test]
fn ka_registry_rejects_to_set_citation() {
    let ws = workspace_root();
    let (ka, report) = load_live(&ws);

    let ka547 = ka.get("KA-547").expect("KA-547");
    assert_eq!(ka547.tolerance, Tolerance::ToSet);
    let r547 = report.row("KA-547").expect("KA-547 report");
    assert!(r547.has_state(&Eligibility::ObligationTolerance));

    let err = check_gate_citation_allowed("GATE-SPARK-10", "KA-547", &ka, &report)
        .expect_err("citing KA-547 as PASS while tolerance is to-set must be refused");
    assert!(
        err.contains("KA-547") && err.contains("to-set") && err.contains("obligation: tolerance"),
        "unexpected to-set refusal message: {err}"
    );
}

// ---------------------------------------------------------------------------
// 9. ka_registry_rejects_dangling_carrier (negative control)
// ---------------------------------------------------------------------------

#[test]
fn ka_registry_rejects_dangling_carrier() {
    let ws = workspace_root();
    let (ka, _) = load_live(&ws);
    let known_beads = load_exported_bead_keys(&ws.join(IDMAP_PATH));
    assert!(
        !known_beads.contains("BD-999"),
        "BD-999 must not exist in idmap.json"
    );

    let bad_ws = scratch_dir("dangling-carrier");
    let ka547 = ka.get("KA-547").expect("KA-547");
    let bad_deriv = bad_ws.join(&ka547.derivation);
    fs::create_dir_all(bad_deriv.parent().expect("parent")).expect("mkdir");
    fs::write(
        &bad_deriv,
        "+++\n[[row]]\nid = \"KA-547\"\ntests = [\"bad_test (BD-999)\"]\ncarrier = \"BD-999\"\n+++\n\n# Dangling carrier test\n",
    )
    .expect("write bad derivation");

    let err = check_row_carriers(&bad_ws, ka547, &known_beads)
        .expect_err("row whose carrier is BD-999 must fail carrier check");
    assert!(
        err.contains("BD-999") && err.contains("KA-547"),
        "unexpected dangling carrier error: {err}"
    );
}

// ---------------------------------------------------------------------------
// 10. CLI helper invoked by scripts/e2e/spark_ka_registry.sh (--ignored)
// ---------------------------------------------------------------------------

#[test]
#[ignore = "CLI helper invoked by scripts/e2e/spark_ka_registry.sh"]
#[allow(clippy::print_stdout)]
fn spark_ka_check() {
    let ws = workspace_root();
    let idmap_ws = env::var_os("FROB_SPARK_IDMAP_ROOT")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| ws.clone());
    let known_beads = load_exported_bead_keys(&idmap_ws.join(IDMAP_PATH));

    let opts = ValidationOptions::for_root(&ws);
    let loaded = load_and_validate(&ws, &opts);
    assert!(
        loaded.is_ok(),
        "spark_ka_check validation failed: {:?}",
        loaded.err()
    );
    let (ka, report) = loaded.expect("checked Ok");

    let spark_list = spark_rows(&ka);
    assert_eq!(
        spark_list.len(),
        28,
        "expected 28 Spark rows KA-525..=KA-552, found {}",
        spark_list.len()
    );

    let mut by_elig: BTreeMap<String, usize> = BTreeMap::new();
    let mut open_controls = 0usize;
    let mut open_tolerances = 0usize;

    // Leading newline ensures libtest's inline `test spark_ka_check ... ` prefix under
    // `--nocapture` never merges with the first `SPARK_KA_ROW` line.
    println!();

    for row in &spark_list {
        let carrier_res = check_row_carriers(&ws, row, &known_beads);
        assert!(
            carrier_res.is_ok(),
            "spark_ka_check carrier check failed: {:?}",
            carrier_res.err()
        );
        let rrep = report.row(&row.id).expect("missing report for Spark row");
        let elig_label = rrep.eligibility.label();
        *by_elig.entry(elig_label.clone()).or_insert(0) += 1;

        let tol_state = match &row.tolerance {
            Tolerance::ToSet => {
                open_tolerances += 1;
                "to-set"
            }
            Tolerance::Exact => "exact",
            Tolerance::Gate(_) => "gate",
            Tolerance::Abs(_) => "abs",
            Tolerance::Rel(_) => "rel",
            Tolerance::PrintedDigits(_) => "printed-digits",
        };
        let ctrl_state = if is_no_stated_control(&row.control) {
            open_controls += 1;
            "open"
        } else if row.control.text.starts_with("Added by this registry:") {
            "added-by-registry"
        } else if row.control.text.starts_with("(set:") {
            "owner-set"
        } else {
            "stated"
        };
        println!(
            "SPARK_KA_ROW\t{}\t{}\t{}\t{}\t{}\t{}",
            row.id,
            row.tier,
            row.sites.join(","),
            tol_state,
            ctrl_state,
            elig_label
        );
    }

    if let Ok(cite) = env::var("FROB_SPARK_CITE_KA")
        && !cite.trim().is_empty()
    {
        let cite_res = check_gate_citation_allowed("GATE-GAUNT-02", cite.trim(), &ka, &report);
        assert!(
            cite_res.is_ok(),
            "spark_ka_check citation failed: {:?}",
            cite_res.err()
        );
    }

    let summary_elig: Vec<String> = by_elig
        .iter()
        .map(|(k, v)| format!("{}={v}", k.replace([' ', ':'], "_")))
        .collect();
    println!(
        "SPARK_KA_SUMMARY rows={} open_controls={} open_tolerances={} {}",
        spark_list.len(),
        open_controls,
        open_tolerances,
        summary_elig.join(" ")
    );
}

// ---------------------------------------------------------------------------
// 11. STD-TEST §2 per-row M0 bindings (KA-525..=KA-533, KA-540, KA-546)
// ---------------------------------------------------------------------------

#[test]
fn ka_525_cay_step_dialect_and_contraction_control() {
    let ws = workspace_root();
    let (ka, _) = load_live(&ws);
    let row = ka.get("KA-525").expect("KA-525 present");
    assert_eq!(row.due, "M0");
    assert_eq!(row.owner, "GATE-SPARK-00");
    assert_eq!(
        extract_plant_ids(&row.control.text),
        vec!["N21c-30:spark.contraction-prelude".to_owned()]
    );
    let deriv = fs::read_to_string(ws.join(&row.derivation)).expect("read KA-525 derivation");
    assert!(deriv.contains("K-cay-step") && deriv.contains("GATE-SPARK-02"));

    // Reference uncontracted scalar Cayley step numerator/denominator on tie-sensitive input vs
    // contracted FMA prelude negative control: contraction alters the tie bit.
    let w = black_box(1.0_f32 + 2.0_f32.powi(-12));
    let ref_offset = black_box(1.0_f32 + 2.0_f32.powi(-11));
    let uncontracted = black_box(black_box(w * w) - ref_offset);
    let contracted = black_box(w.mul_add(w, -ref_offset));
    assert_eq!(uncontracted, 0.0_f32);
    assert_ne!(contracted, uncontracted, "contraction prelude must diverge");
}

#[test]
fn ka_526_contraction_detector_f32_tie() {
    let ws = workspace_root();
    let (ka, _) = load_live(&ws);
    let row = ka.get("KA-526").expect("KA-526 present");
    assert_eq!(row.due, "M0");
    assert_eq!(row.owner, "GATE-SPARK-01");
    assert_eq!(
        extract_plant_ids(&row.control.text),
        vec!["N21c-30:spark.fused-form".to_owned()]
    );

    let a = black_box(1.0_f32 + 2.0_f32.powi(-12));
    let c = black_box(1.0_f32 + 2.0_f32.powi(-11));
    assert_eq!(black_box(black_box(a * a) - c), 0.0_f32);
    assert_eq!(black_box(a.mul_add(a, -c)), 2.0_f32.powi(-24));
}

#[test]
fn ka_527_double_float_fast_two_sum_canary() {
    let ws = workspace_root();
    let (ka, _) = load_live(&ws);
    let row = ka.get("KA-527").expect("KA-527 present");
    assert_eq!(row.due, "M0");
    assert_eq!(
        extract_plant_ids(&row.control.text),
        vec!["N21c-30:spark.folded-eft".to_owned()]
    );

    let x = black_box(1.0_f32);
    let y = black_box(2.0_f32.powi(-30));
    let s = black_box(x + y);
    let e = black_box(y - black_box(s - x));
    assert_eq!((s, e), (1.0_f32, 2.0_f32.powi(-30)));
    assert_ne!(e, 0.0_f32, "folded sum mutant (1, 0) must be caught");
}

#[test]
fn ka_528_double_float_dekker_split_product_canary() {
    let ws = workspace_root();
    let (ka, _) = load_live(&ws);
    let row = ka.get("KA-528").expect("KA-528 present");
    assert_eq!(row.due, "M0");
    assert_eq!(
        extract_plant_ids(&row.control.text),
        vec!["N21c-30:spark.folded-eft".to_owned()]
    );

    let a = black_box(1.0_f32 + 2.0_f32.powi(-12));
    let splitter = black_box(4097.0_f32);
    let t = black_box(splitter * a);
    let a_hi = black_box(t - black_box(t - a));
    let a_lo = black_box(a - a_hi);
    let p = black_box(a * a);
    let e = black_box(
        black_box(
            black_box(black_box(a_hi * a_hi) - p) + black_box(2.0_f32 * black_box(a_hi * a_lo)),
        ) + black_box(a_lo * a_lo),
    );
    assert_eq!((p, e), (1.0_f32 + 2.0_f32.powi(-11), 2.0_f32.powi(-24)));
    assert_ne!(e, 0.0_f32, "folded product mutant must be caught");
}

#[test]
fn ka_529_strict_predicate_2p24_f32_rounding() {
    let ws = workspace_root();
    let (ka, report) = load_live(&ws);
    let row = ka.get("KA-529").expect("KA-529 present");
    assert_eq!(row.due, "M0");
    assert_eq!(row.owner, "GATE-SPARK-08");
    assert_eq!(
        extract_plant_ids(&row.control.text),
        vec!["N21c-30:spark.bare-f32-strict".to_owned()]
    );
    assert!(
        report
            .row("KA-529")
            .expect("report")
            .has_state(&Eligibility::ObligationRerun)
    );

    let n0: u32 = 16_777_216;
    let n1: u32 = 16_777_217;
    assert!(n0 < n1);
    let f0 = black_box(n0 as f32);
    let f1 = black_box(n1 as f32);
    assert!(!f0.is_nan() && !f1.is_nan() && f0 >= f1);
}

#[test]
fn ka_530_boundary_corpus_2x65536_host() {
    let ws = workspace_root();
    let (ka, report) = load_live(&ws);
    let row = ka.get("KA-530").expect("KA-530 present");
    assert_eq!(row.due, "M0");
    assert_eq!(row.owner, "GATE-SPARK-08");
    assert_eq!(
        extract_plant_ids(&row.control.text),
        vec!["N21c-30:spark.bare-f32-corpus".to_owned()]
    );
    assert!(
        report
            .row("KA-530")
            .expect("report")
            .has_state(&Eligibility::ObligationRerun)
    );

    let h: i64 = 1_i64 << 27;
    let scale = 2.0_f32.powi(-28);
    let defer_thresh = 2.0_f32.powi(-21);
    let mut dense_false_inc = 0_usize;
    let mut dense_false_exc = 0_usize;
    let mut dense_on_device = 0_usize;
    let mut dense_guarded_err = 0_usize;
    let mut wide_on_device = 0_usize;
    let mut wide_guarded_err = 0_usize;

    for n in 0_i64..65_536 {
        let a = h + ((65_537 * n) % (h + 1));
        let offset = (n % 9) - 4;

        // Dense grid: offset in [-4, +4].
        let b_dense = (a + h) / 4 + offset;
        let exact_dense = 4 * b_dense < a + h;
        let u = black_box((a as f32) * scale);
        let r_dense =
            black_box(black_box(u + 0.5_f32) - black_box(4.0_f32 * ((b_dense as f32) * scale)));
        let bare_dense = r_dense > 0.0_f32;
        if bare_dense && !exact_dense {
            dense_false_inc += 1;
        } else if !bare_dense && exact_dense {
            dense_false_exc += 1;
        }
        let guarded_dense = if r_dense.abs() <= defer_thresh {
            exact_dense
        } else {
            dense_on_device += 1;
            bare_dense
        };
        if guarded_dense != exact_dense {
            dense_guarded_err += 1;
        }

        // Wide grid: offset scaled by 2048.
        let b_wide = (a + h) / 4 + offset * 2048;
        let exact_wide = 4 * b_wide < a + h;
        let r_wide =
            black_box(black_box(u + 0.5_f32) - black_box(4.0_f32 * ((b_wide as f32) * scale)));
        let guarded_wide = if r_wide.abs() <= defer_thresh {
            exact_wide
        } else {
            wide_on_device += 1;
            r_wide > 0.0_f32
        };
        if guarded_wide != exact_wide {
            wide_guarded_err += 1;
        }
    }

    assert_eq!(dense_false_inc, 452);
    assert_eq!(dense_false_exc, 23_438);
    assert_eq!(dense_on_device, 0);
    assert_eq!(dense_guarded_err, 0);
    assert_eq!(wide_on_device, 58_254);
    assert_eq!(wide_guarded_err, 0);
}

#[test]
fn ka_531_guard_margin_five_twentyfifths_lt_defer() {
    let ws = workspace_root();
    let (ka, _) = load_live(&ws);
    let row = ka.get("KA-531").expect("KA-531 present");
    assert_eq!(row.due, "M0");

    let err_bound = r(5, 1_i128 << 25);
    let defer_thresh = r(1, 1_i128 << 21);
    assert!(err_bound < defer_thresh);
    assert_eq!(defer_thresh / err_bound, r(16, 5));
}

#[test]
fn ka_532_stride_unit_and_signedness_view() {
    let ws = workspace_root();
    let (ka, _) = load_live(&ws);
    let row = ka.get("KA-532").expect("KA-532 present");
    assert_eq!(row.due, "M0");
    assert_eq!(
        extract_plant_ids(&row.control.text),
        vec!["N21c-30:spark.verbatim-strides".to_owned()]
    );

    let elem_strides = (8_i32 / 4, 4_i32 / 4);
    assert_eq!(elem_strides, (2, 1));
    assert_eq!(elem_strides.0 + elem_strides.1, 3);
    // Negative-stride view: origin 1, strides (2, -1) -> [1, 0, 3, 2].
    let view: Vec<i32> = (0..2)
        .flat_map(|i| (0..2).map(move |j| 1 + 2 * i - j))
        .collect();
    assert_eq!(view, vec![1, 0, 3, 2]);
    // Negative control: verbatim byte strides index 12 instead of 3.
    assert_eq!(8 + 4, 12);
}

#[test]
fn ka_533_select_preserves_arm_vs_blend_nan() {
    let ws = workspace_root();
    let (ka, _) = load_live(&ws);
    let row = ka.get("KA-533").expect("KA-533 present");
    assert_eq!(row.due, "M0");
    assert_eq!(
        extract_plant_ids(&row.control.text),
        vec!["N21a-10:blend-mutant".to_owned()]
    );

    let sel = if black_box(true) {
        black_box(1.0_f32)
    } else {
        black_box(f32::INFINITY)
    };
    assert_eq!(sel, 1.0_f32);
    let m = black_box(1.0_f32);
    let blend = black_box(m * black_box(1.0_f32) + (1.0_f32 - m) * black_box(f32::INFINITY));
    assert!(blend.is_nan(), "blend mutant must yield NaN on 0 * +inf");
}

#[test]
fn ka_540_ieee_f32_sqrt_and_recip_rounding() {
    let ws = workspace_root();
    let (ka, _) = load_live(&ws);
    let row = ka.get("KA-540").expect("KA-540 present");
    assert_eq!(row.due, "M0");
    assert_eq!(row.owner, "GATE-SPARK-01");
    let deriv = fs::read_to_string(ws.join(&row.derivation)).expect("read KA-540 derivation");
    assert!(deriv.contains("GATE-SPARK-01") && deriv.contains("sqrt"));

    // Verify correctly rounded f32 sqrt and 1/x match exact f64 rounded-to-f32 bit for bit
    // on boundary, normal, and subnormal inputs, while an unrounded approximate recip diverges.
    let samples: [f32; 10] = [
        f32::from_bits(1),
        f32::MIN_POSITIVE,
        0.5,
        1.0,
        2.0,
        3.0,
        7.0,
        1.0 + 2.0_f32.powi(-23),
        16_777_215.0,
        f32::MAX,
    ];
    for x in samples {
        let sqrt_f32 = black_box(x).sqrt();
        let sqrt_ref = (f64::from(x).sqrt()) as f32;
        assert_eq!(
            sqrt_f32.to_bits(),
            sqrt_ref.to_bits(),
            "f32 sqrt bit mismatch at {x:?}"
        );
        let recip_f32 = 1.0_f32 / black_box(x);
        let recip_ref = (1.0_f64 / f64::from(x)) as f32;
        assert_eq!(
            recip_f32.to_bits(),
            recip_ref.to_bits(),
            "f32 recip bit mismatch at {x:?}"
        );
    }

    // Negative control: 1-ulp approximate reciprocal on x = 3.0 diverges from exact IEEE-754 bits.
    let exact_third = 1.0_f32 / black_box(3.0_f32);
    let approx_third = f32::from_bits(exact_third.to_bits() ^ 1);
    assert_ne!(approx_third.to_bits(), exact_third.to_bits());
}

#[test]
fn ka_546_hardware_fingerprint_starting_fleet_values() {
    let ws = workspace_root();
    let (ka, report) = load_live(&ws);
    let row = ka.get("KA-546").expect("KA-546 present");
    assert_eq!(row.due, "M0");
    assert_eq!(row.owner, "GATE-SPARK-07");
    assert!(row.label.contains("PILOT-PT-S2"));
    assert!(
        report
            .row("KA-546")
            .expect("report")
            .has_state(&Eligibility::ObligationRerun)
    );
    let truth = truth_text(row);
    assert!(
        truth.contains("36 CPU cores") && truth.contains("80-core GPU") && truth.contains("256 GB")
    );
    let deriv = fs::read_to_string(ws.join(&row.derivation)).expect("read KA-546 derivation");
    assert!(deriv.contains("frob.fingerprint/1") && deriv.contains("RTX 4090"));
    assert!(
        row.control.text.to_ascii_lowercase().contains("absent")
            || row.control.text.to_ascii_lowercase().contains("missing")
    );
}
