#![deny(unsafe_code)]

//! Ten-fold harness known-answer registry tests (`N39-KA`, §39.16, §39.17, §39.20, §39.22,
//! `GATE-TENFOLD-03`, `GATE-TENFOLD-10`, `GATE-TENFOLD-13`, `KA-992..=KA-1021`).
//!
//! Run as `FROB_TEST_SEED=0 cargo test -p frob-conformance registry::tenfold_rows`.
//! Operates strictly on real workspace registries, real `frob.tenfold.ledger/1` fixture files,
//! and isolated scratch copies (zero mocks, zero `unsafe`, D0 deterministic, never mutates
//! committed files, never deletes files).

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_cert::bigint::BigInt;
use frob_cert::json::{JsonValue, parse_non_canonical};
use frob_cert::limits::COMPILED_LIMITS;
use frob_conformance::alloc::{
    ALLOCATIONS_PATH, AllocationLedger, BlockStatus, RegistryKind, validate_ledger,
    validate_provisional_tags,
};
use frob_conformance::compendium::rat::{Rat, r, ri};
use frob_conformance::gates_v0::{GATES_PATH, GateRegistry};
use frob_conformance::known_answers::{
    CoveragePlanTime, Eligibility, KNOWN_ANSWERS_PATH, PLAN_TIME_SEED_FIXTURE_PATH,
    ValidationOptions, check_changes_are_dated, check_printouts_match, diff_counts,
    is_boundary_only, is_no_stated_control, load_and_validate, load_derivation_file,
    parse_and_validate, scan_second_files, validate_same_as,
};
use frob_conformance::reasons::HarnessReason;
use frob_conformance::tenfold::ids::Phase;
use frob_conformance::tenfold::records::ledger::{LedgerRecord, parse_value};
use frob_core::id::hash_blob;
use frob_core::testkit::registry::{KnownAnswers, Row, Tolerance};

const BLOCK_FIRST: u64 = 992;
const BLOCK_COUNT: usize = 30;
const BLOCK_LAST: u64 = BLOCK_FIRST + (BLOCK_COUNT as u64) - 1;

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn tf_slug(one_based_index: usize) -> String {
    format!("{}-{one_based_index:02}", "TF")
}

fn ka_id_for_index(zero_based: usize) -> String {
    format!("KA-{}", BLOCK_FIRST + (zero_based as u64))
}

fn active_root() -> PathBuf {
    for var in ["FROB_N39_KA_ROOT", "FROB_CONFORMANCE_ROOT"] {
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
        .join("frob-n39-ka")
        .join(format!("{tag}-{}-{seq}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn extract_recorded_fixture_digests(deriv_text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut pending_fixture: Option<String> = None;
    for line in deriv_text.lines() {
        if let Some(start) = line.find("crates/frob-conformance/fixtures/tenfold/") {
            let rest = &line[start..];
            let end = rest.find(['`', ')', ' ', ',']).unwrap_or(rest.len());
            pending_fixture = Some(rest[..end].to_owned());
        }
        if let Some(pos) = line.find("fixture_blake3 = blake3:") {
            let hash_start = pos + "fixture_blake3 = ".len();
            let rest = &line[hash_start..];
            let end = rest.find(['`', ')', ' ', ',']).unwrap_or(rest.len());
            if let Some(fix) = pending_fixture.take() {
                out.push((fix, rest[..end].to_owned()));
            }
        }
    }
    out
}

fn verify_fixture_digest(
    root: &Path,
    fixture_rel: &str,
    expected_blake3: &str,
) -> Result<Vec<u8>, String> {
    let full = root.join(fixture_rel);
    let bytes = fs::read(&full).map_err(|e| format!("read {fixture_rel}: {e}"))?;
    let actual = format!("blake3:{}", hash_blob(&bytes).to_hex());
    if actual != expected_blake3 {
        return Err(format!(
            "fixture-digest-mismatch: {fixture_rel} observed {actual} != recorded {expected_blake3}"
        ));
    }
    Ok(bytes)
}

fn json_obj_field<'a>(val: &'a JsonValue, key: &str) -> Option<&'a JsonValue> {
    match val {
        JsonValue::Obj(entries) => entries.iter().find(|(k, _)| k == key).map(|(_, v)| v),
        _ => None,
    }
}

fn json_str_field<'a>(val: &'a JsonValue, key: &str) -> Option<&'a str> {
    match json_obj_field(val, key) {
        Some(JsonValue::Str(s)) => Some(s.as_str()),
        _ => None,
    }
}

fn json_bool_field(val: &JsonValue, key: &str) -> Option<bool> {
    match json_obj_field(val, key) {
        Some(JsonValue::Bool(b)) => Some(*b),
        _ => None,
    }
}

fn load_tenfold_rows(root: &Path) -> (KnownAnswers, Vec<Row>) {
    let opts = ValidationOptions::for_root(root);
    let (kas, _report) =
        load_and_validate(root, &opts).expect("N38a-12 loader accepts live known_answers");
    let mut rows = Vec::with_capacity(BLOCK_COUNT);
    for idx in 0..BLOCK_COUNT {
        let id = ka_id_for_index(idx);
        let found = kas.get(&id);
        assert!(found.is_some(), "missing ten-fold row {id}");
        rows.push(found.expect("checked ten-fold row").clone());
    }
    (kas, rows)
}

fn check_outward_upper_bound(exact: f64, printed: f64, step: f64) -> Result<(), String> {
    if printed < exact {
        return Err(format!(
            "outward-rounding-violation: printed {printed} is below exact upper bound {exact}"
        ));
    }
    if printed - exact >= step {
        return Err(format!(
            "outward-rounding-violation: printed {printed} exceeds exact {exact} by >= {step}"
        ));
    }
    Ok(())
}

fn check_tolerance_separates_control(
    truth: f64,
    control_value: f64,
    tol: &Tolerance,
) -> Result<(), String> {
    let dist = (truth - control_value).abs();
    let limit = match tol {
        Tolerance::Exact => 0.0,
        Tolerance::Abs(s) => s
            .parse::<f64>()
            .map_err(|e| format!("parse abs tolerance `{s}`: {e}"))?,
        Tolerance::Rel(s) => {
            s.parse::<f64>()
                .map_err(|e| format!("parse rel tolerance `{s}`: {e}"))?
                * truth.abs()
        }
        Tolerance::PrintedDigits(d) => {
            // Half a unit in the last printed decimal place for values in [1, 10)
            // (d = 3 significant digits -> 2 decimal places -> 0.005).
            let decimals = d.saturating_sub(1);
            0.5 * 10_f64.powi(-(decimals as i32))
        }
        Tolerance::Gate(_) | Tolerance::ToSet => {
            return Err(format!(
                "unexpected tolerance kind `{tol}` for ten-fold row"
            ));
        }
    };
    if dist <= limit {
        return Err(format!(
            "tolerance-swallows-control: |{truth} - {control_value}| = {dist} <= {limit}"
        ));
    }
    Ok(())
}

fn binom_u128(n: u32, k: u32) -> u128 {
    if k > n {
        return 0;
    }
    let k = k.min(n - k);
    let mut num: u128 = 1;
    for i in 0..k {
        num = num * u128::from(n - i) / u128::from(i + 1);
    }
    num
}

fn binom_upper_tail_num(n: u32, k: u32) -> u128 {
    (k..=n).map(|j| binom_u128(n, j)).sum()
}

fn bigint_pow_u64(base: u64, exp: u32) -> BigInt {
    let mut acc = BigInt::from_u64(1);
    let mut b = BigInt::from_u64(base);
    let mut e = exp;
    while e > 0 {
        if (e & 1) == 1 {
            acc = acc.mul(&b).expect("bigint mul within limit");
        }
        e >>= 1;
        if e > 0 {
            b = b.mul(&b).expect("bigint square within limit");
        }
    }
    acc
}

fn bigint_binom(n: u32, k: u32) -> BigInt {
    if k > n {
        return BigInt::from_u64(0);
    }
    let k = k.min(n - k);
    let mut acc = BigInt::from_u64(1);
    for i in 0..k {
        acc = acc
            .mul(&BigInt::from_u64(u64::from(n - i)))
            .expect("bigint mul within limit");
        let (q, rem) = acc
            .div_rem_trunc(&BigInt::from_u64(u64::from(i + 1)))
            .expect("nonzero divisor");
        assert!(rem.is_zero(), "exact binomial division");
        acc = q;
    }
    acc
}

/// Exact test `P(Bin(m, 1/20) <= w) < 1/20`, equivalent to
/// `20 * sum_{j=0..=w} C(m, j) * 19^(m - j) < 20^m`.
fn noninferiority_exact_holds(m: u32, w: u32) -> bool {
    let mut lhs = BigInt::from_u64(0);
    for j in 0..=w {
        let term = bigint_binom(m, j)
            .mul(&bigint_pow_u64(19, m - j))
            .expect("bigint mul within limit");
        lhs = lhs.add(&term).expect("bigint add within limit");
    }
    let lhs_times_20 = lhs
        .mul(&BigInt::from_u64(20))
        .expect("bigint mul within limit");
    let rhs = bigint_pow_u64(20, m);
    lhs_times_20 < rhs
}

fn parse_fixture_b_records(bytes: &[u8]) -> Vec<(LedgerRecord, bool, LedgerRecord, bool)> {
    let val = parse_non_canonical(bytes, &COMPILED_LIMITS).expect("parse fixture_b_families.json");
    assert_eq!(json_str_field(&val, "deadline_s"), Some("14400"));
    assert_eq!(json_str_field(&val, "label"), Some("synthetic"));
    let pairs_val = json_obj_field(&val, "pairs").expect("pairs field");
    let JsonValue::Arr(items) = pairs_val else {
        assert!(
            matches!(pairs_val, JsonValue::Arr(_)),
            "pairs must be array"
        );
        return Vec::new();
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let arm_b =
            parse_value(json_obj_field(item, "arm_b").expect("arm_b")).expect("valid arm_b ledger");
        let arm_a =
            parse_value(json_obj_field(item, "arm_a").expect("arm_a")).expect("valid arm_a ledger");
        let b_cens = json_bool_field(item, "arm_b_censored").expect("arm_b_censored");
        let a_cens = json_bool_field(item, "arm_a_censored").expect("arm_a_censored");
        out.push((arm_b, b_cens, arm_a, a_cens));
    }
    out
}

mod registry {
    pub mod tenfold_rows {
        use super::super::*;

        #[test]
        fn rows_load_and_are_unique() {
            let root = active_root();
            assert!(
                scan_second_files(&root).is_ok(),
                "no second known-answer file may exist"
            );

            let (kas, rows) = load_tenfold_rows(&root);
            assert_eq!(rows.len(), BLOCK_COUNT);

            let mut seen_ids = BTreeSet::new();
            let mut seen_slugs = BTreeSet::new();
            for (idx, row) in rows.iter().enumerate() {
                assert!(
                    seen_ids.insert(row.id.clone()),
                    "duplicate KA id {}",
                    row.id
                );
                assert!(
                    seen_slugs.insert(row.slug.clone()),
                    "duplicate slug {}",
                    row.slug
                );
                assert_eq!(row.id, ka_id_for_index(idx));
                assert_eq!(row.slug, tf_slug(idx + 1));
            }

            // Every fixture file referenced by any ten-fold derivation must exist, match its
            // recorded BLAKE3 digest, and parse as valid `frob.tenfold.ledger/1` records.
            let fixture_derivs = [
                "docs/derivations/tenfold-pair-a.md",
                "docs/derivations/tenfold-families-b.md",
                "docs/derivations/tenfold-warm-c.md",
                "docs/derivations/two-estimands-25.md",
            ];
            let mut verified_fixtures = BTreeSet::new();
            for drel in fixture_derivs {
                let dtext = fs::read_to_string(root.join(drel)).expect("read derivation");
                let pairs = extract_recorded_fixture_digests(&dtext);
                assert!(
                    !pairs.is_empty(),
                    "{drel} must record at least one fixture_blake3 digest"
                );
                for (frel, expected_hash) in pairs {
                    let bytes = verify_fixture_digest(&root, &frel, &expected_hash)
                        .expect("fixture digest must match derivation record");
                    let parsed = parse_non_canonical(&bytes, &COMPILED_LIMITS)
                        .expect("fixture must be valid canonical JSON");
                    assert_eq!(
                        json_str_field(&parsed, "fixture_kind"),
                        Some("synthetic"),
                        "{frel} must carry fixture_kind = synthetic"
                    );
                    assert_eq!(
                        json_str_field(&parsed, "schema"),
                        Some("frob.tenfold.fixture/1"),
                        "{frel} must carry schema = frob.tenfold.fixture/1"
                    );
                    verified_fixtures.insert(frel);
                }
            }
            assert_eq!(
                verified_fixtures.len(),
                5,
                "expected all 5 synthetic ten-fold ledger fixtures verified"
            );

            // Recompute Fixture C warm ratios & crossover directly from fixture_c_warm.json.
            let fc_bytes =
                fs::read(root.join("crates/frob-conformance/fixtures/tenfold/fixture_c_warm.json"))
                    .expect("read fixture_c_warm.json");
            let fc_val = parse_non_canonical(&fc_bytes, &COMPILED_LIMITS)
                .expect("parse fixture_c_warm.json");
            let warm_a =
                parse_value(json_obj_field(&fc_val, "amendment_arm_a").expect("amendment_arm_a"))
                    .expect("valid warm arm A ledger");
            let warm_b =
                parse_value(json_obj_field(&fc_val, "amendment_arm_b").expect("amendment_arm_b"))
                    .expect("valid warm arm B ledger");
            let s_a: i64 = json_str_field(&fc_val, "standing_asset_s_a")
                .expect("standing_asset_s_a")
                .parse()
                .expect("s_a int");
            let s_b: i64 = json_str_field(&fc_val, "standing_asset_s_b")
                .expect("standing_asset_s_b")
                .parse()
                .expect("s_b int");
            let a_bar = i64::try_from(warm_a.clock.as_u64() / 1_000).expect("a_bar fits i64");
            let b_bar = i64::try_from(warm_b.clock.as_u64() / 1_000).expect("b_bar fits i64");
            assert_eq!((s_a, s_b, a_bar, b_bar), (14_400, 0, 470, 4_050));
            assert_eq!(r(s_b + b_bar, s_a + a_bar), r(405, 1_487));
            assert_eq!(r(s_b + 10 * b_bar, s_a + 10 * a_bar), r(405, 191));
            assert_eq!(r(s_b + 100 * b_bar, s_a + 100 * a_bar), r(2_025, 307));
            assert_eq!(r(b_bar, a_bar), r(405, 47));
            let n_star = (s_a + (b_bar - a_bar) - 1) / (b_bar - a_bar);
            assert_eq!(n_star, 5);

            // Recompute Two-Estimands (25 serial missions) directly from two_estimands_25.json.
            let te_bytes = fs::read(
                root.join("crates/frob-conformance/fixtures/tenfold/two_estimands_25.json"),
            )
            .expect("read two_estimands_25.json");
            let te_val = parse_non_canonical(&te_bytes, &COMPILED_LIMITS)
                .expect("parse two_estimands_25.json");
            let JsonValue::Arr(te_pairs) = json_obj_field(&te_val, "pairs").expect("pairs") else {
                panic!("two_estimands_25 pairs must be array");
            };
            assert_eq!(te_pairs.len(), 25);
            let (mut sum_tb, mut sum_ta, mut acc_b, mut acc_a) = (0_i64, 0_i64, 0_i64, 0_i64);
            for item in te_pairs {
                let lb = parse_value(json_obj_field(item, "arm_b").expect("arm_b")).expect("arm_b");
                let la = parse_value(json_obj_field(item, "arm_a").expect("arm_a")).expect("arm_a");
                sum_tb += i64::try_from(lb.clock.as_u64() / 1_000).expect("tb fits i64");
                sum_ta += i64::try_from(la.clock.as_u64() / 1_000).expect("ta fits i64");
                if json_bool_field(item, "arm_b_accepted").expect("arm_b_accepted") {
                    acc_b += 1;
                }
                if json_bool_field(item, "arm_a_accepted").expect("arm_a_accepted") {
                    acc_a += 1;
                }
            }
            assert_eq!((sum_tb, sum_ta, acc_b, acc_a), (1_250, 124, 25, 24));
            assert_eq!(r(sum_tb, sum_ta), r(625, 62));
            assert_eq!(r(acc_a, sum_ta) / r(acc_b, sum_tb), r(300, 31));

            // Monitor, population counts, recovery identity, and ablation bounds in exact rationals.
            let mut e7 = ri(1);
            for _ in 0..7 {
                e7 = e7 * r(3, 2);
            }
            let e8 = e7.clone() * r(3, 2);
            assert_eq!(e7, r(2_187, 128));
            assert_eq!(e8, r(6_561, 256));
            assert!(e7 < ri(20) && e8 >= ri(20));

            assert_eq!((20.0_f64.ln() / 1.1_f64.ln()).ceil() as u64, 32);
            assert_eq!((80.0_f64.ln() / 1.1_f64.ln()).ceil() as u64, 46);
            assert_eq!((100.0_f64.ln() / 1.1_f64.ln()).ceil() as u64, 49);
            assert_eq!((121.0 * 20.0_f64.ln() / 2.0).ceil() as u64, 182);
            assert!(1.0 - 11.0 * (20.0_f64.ln() / (2.0 * 182.0)).sqrt() >= 0.0);
            assert!(1.0 - 11.0 * (20.0_f64.ln() / (2.0 * 181.0)).sqrt() < 0.0);

            // Recovery identity on the log scale: r >= 4/5 iff W^5 <= B * F^4.
            let recovers = |b: Rat, w: Rat, f: Rat| w.powu(5) <= b * f.powu(4);
            assert_eq!(ri(2).powu(5), ri(32) * ri(1).powu(4)); // B/F = 2^5, B/W = 2^4: r = 4/5
            assert!(recovers(ri(1), r(1_584, 10_000), r(1, 10)));
            assert!(!recovers(ri(1), r(1_585, 10_000), r(1, 10)));
            assert!(!recovers(ri(1_000), ri(200), ri(20))); // the linear share is 40/49 here
            assert!(r(800, 980) > r(4, 5));

            // Ablation bounds: s = 7/10 -> 10/7, 10/3; 50 designs -> 70/73, 73/70, 2/3.
            assert_eq!(ri(1) / r(7, 10), r(10, 7));
            assert_eq!(ri(1) / (ri(1) - r(7, 10)), r(10, 3));
            assert_eq!(r(1_750, 1_825), r(70, 73));
            assert_eq!(r(1_825, 1_750), r(73, 70));
            assert_eq!(r(75 * 2, 225), r(2, 3));

            let _ = kas;
        }

        #[test]
        fn schema_fields_complete() {
            let root = active_root();
            let opts = ValidationOptions::for_root(&root);
            let (kas, report) =
                load_and_validate(&root, &opts).expect("load live known_answers.toml");
            let gates = GateRegistry::load(&root).expect("load registries/gates.toml");

            let mut owner_03 = 0usize;
            let mut owner_10 = 0usize;
            let mut owner_13 = 0usize;
            let mut owner_empty = 0usize;
            let mut due_m3 = 0usize;
            let mut fact_ids = Vec::new();

            for idx in 0..BLOCK_COUNT {
                let id = ka_id_for_index(idx);
                let row = kas.get(&id).expect("ten-fold row present");
                assert!(
                    row.section.contains("§39."),
                    "{id}: section must cite §39, got `{}`",
                    row.section
                );
                match row.owner.as_str() {
                    "GATE-TENFOLD-03" => owner_03 += 1,
                    "GATE-TENFOLD-10" => owner_10 += 1,
                    "GATE-TENFOLD-13" => owner_13 += 1,
                    "" => owner_empty += 1,
                    other => panic!(
                        "{id}: unexpected owner `{other}` (expected GATE-TENFOLD-03/-10/-13 or empty)"
                    ),
                }
                if !row.owner.is_empty() {
                    assert!(
                        gates.get(&row.owner).is_some(),
                        "{id}: owner gate `{}` absent from {GATES_PATH}",
                        row.owner
                    );
                }
                assert_eq!(row.due, "M3", "{id}: due must be M3");
                due_m3 += 1;
                assert_eq!(row.tier, "G1", "{id}: tier must be G1");
                assert_eq!(row.sites, vec!["host".to_owned()], "{id}: sites=[host]");
                assert!(row.printed.is_empty(), "{id}: printed must be empty");
                assert!(
                    !matches!(row.tolerance, Tolerance::ToSet),
                    "{id}: no to-set tolerance allowed"
                );
                assert!(
                    !is_boundary_only(&row.control),
                    "{id}: control must not trip boundary-only flag"
                );
                if row.label.starts_with("FACT") {
                    assert!(
                        row.label
                            .contains("to be re-run or re-read before a gate cites it"),
                        "{id}: FACT label must include mandatory re-run note"
                    );
                    fact_ids.push(id);
                } else {
                    assert_eq!(row.label, "DESIGN", "{id}: non-FACT row must be DESIGN");
                }
            }

            assert_eq!(owner_03, 16, "GATE-TENFOLD-03 x 16");
            assert_eq!(owner_10, 4, "GATE-TENFOLD-10 x 4");
            assert_eq!(owner_13, 2, "GATE-TENFOLD-13 x 2");
            assert_eq!(owner_empty, 8, "empty owner x 8");
            assert_eq!(due_m3, 30, "due M3 x 30");
            assert_eq!(
                fact_ids,
                vec![
                    "KA-1011".to_owned(),
                    "KA-1017".to_owned(),
                    "KA-1019".to_owned()
                ],
                "exact three FACT rows"
            );

            // Dated plan-time coverage and byte-exact printouts must reconcile cleanly.
            let plan_bytes =
                fs::read(root.join(PLAN_TIME_SEED_FIXTURE_PATH)).expect("read plan seed");
            let plan = KnownAnswers::parse_bytes(&plan_bytes, PLAN_TIME_SEED_FIXTURE_PATH)
                .expect("parse plan seed");
            let cov = CoveragePlanTime::load(&root).expect("load coverage_plan_time.toml");
            check_changes_are_dated(&cov, plan.all(), kas.all())
                .expect("coverage_plan_time.toml must reconcile KA-992..=KA-1021");
            check_printouts_match(&root, kas.all(), &report)
                .expect("docs/gauntlet printouts must match known_answers.toml byte-for-byte");
        }

        #[test]
        fn every_row_has_control() {
            let root = active_root();
            let (kas, rows) = load_tenfold_rows(&root);
            for row in &rows {
                assert!(
                    !is_no_stated_control(&row.control),
                    "{} must state a concrete negative control",
                    row.id
                );
            }

            // Planted defect: clear control.text on KA-996 (5th row) and confirm validator
            // reports `obligation: control` and increments `no_stated_control_count`.
            let raw =
                fs::read_to_string(root.join(KNOWN_ANSWERS_PATH)).expect("read known_answers.toml");
            let start = raw.find("id = \"KA-996\"").expect("KA-996 block");
            let ctrl_s = raw[start..]
                .find("control = { text = \"")
                .expect("KA-996 control")
                + start;
            let ctrl_e = raw[ctrl_s..].find("\", nc").expect("KA-996 control end") + ctrl_s;
            let mut mutated = String::with_capacity(raw.len());
            mutated.push_str(&raw[..ctrl_s]);
            mutated.push_str("control = { text = \"");
            mutated.push_str(&raw[ctrl_e..]);

            let opts = ValidationOptions::for_root(&root);
            let (_, base_rep) = load_and_validate(&root, &opts).expect("baseline valid");
            let (_, mut_rep) = parse_and_validate(mutated.as_bytes(), &opts)
                .expect("mutated registry parses with obligation");
            assert_eq!(
                mut_rep.no_stated_control_count,
                base_rep.no_stated_control_count + 1
            );
            let ka996_rep = mut_rep.row("KA-996").expect("KA-996 row report");
            assert_eq!(ka996_rep.eligibility, Eligibility::ObligationControl);
            let _ = kas;
        }

        #[test]
        fn tolerance_reasons_name_rules() {
            let root = active_root();
            let (_, rows) = load_tenfold_rows(&root);

            for row in &rows {
                let dtext =
                    fs::read_to_string(root.join(&row.derivation)).expect("read derivation");
                let has_rule = dtext.contains("rule 1")
                    || dtext.contains("rule 2")
                    || dtext.contains("rule 4");
                assert!(
                    has_rule,
                    "{} derivation `{}` must cite rule 1, rule 2, or rule 4 of N38b-27",
                    row.id, row.derivation
                );
                assert!(
                    !matches!(row.tolerance, Tolerance::ToSet),
                    "{} must not have to-set tolerance",
                    row.id
                );
            }

            // KA-1005 (zero-count bound): rule 2 outward rounding (10^-4).
            // 0.117346 -> 0.1174 accepted, 0.1173 rejected (and likewise at n = 12, 32, 46).
            for (n, accepted, rejected) in [
                (24_u32, 0.1174_f64, 0.1173_f64),
                (12_u32, 0.2210_f64, 0.2209_f64),
                (32_u32, 0.0894_f64, 0.0893_f64),
                (46_u32, 0.0631_f64, 0.0630_f64),
            ] {
                let exact = 1.0 - 0.05_f64.powf(1.0 / f64::from(n));
                check_outward_upper_bound(exact, accepted, 1e-4)
                    .expect("outward rounded bound must be accepted");
                assert!(
                    check_outward_upper_bound(exact, rejected, 1e-4).is_err(),
                    "inward rounded bound {rejected} at n={n} must be rejected"
                );
            }

            // Negative control: KA-1015 live tolerance (`printed-digits(3)`, +/-0.005) separates
            // constant-level ratio 1.0 from 1.2314, whereas widening tolerance to `0.3` swallows
            // the control and must be refused (`tolerance-swallows-control`).
            let ka1015 = rows
                .iter()
                .find(|r| r.id == "KA-1015")
                .expect("KA-1015 row");
            let limit_i1 = (0.05_f64 / 2.0).ln() / 0.05_f64.ln();
            check_tolerance_separates_control(limit_i1, 1.0, &ka1015.tolerance)
                .expect("live KA-1015 tolerance separates constant-level control 1.0");
            let widened = Tolerance::Abs("0.3".to_owned());
            let err = check_tolerance_separates_control(limit_i1, 1.0, &widened)
                .expect_err("widening KA-1015 tolerance to 0.3 must fail as swallowing control");
            assert!(
                err.contains("tolerance-swallows-control"),
                "unexpected error: {err}"
            );
        }

        #[test]
        fn derivations_exist() {
            let root = active_root();
            let (_, rows) = load_tenfold_rows(&root);
            for row in &rows {
                assert!(
                    row.derivation.starts_with("docs/derivations/")
                        && row.derivation.ends_with(".md"),
                    "{}: bad derivation path `{}`",
                    row.id,
                    row.derivation
                );
                let parsed = load_derivation_file(&root, &row.derivation)
                    .expect("parse derivation file")
                    .expect("derivation file must exist");
                assert!(
                    parsed.front_matter.serves_row(row),
                    "{}: derivation `{}` front matter must list this row",
                    row.id,
                    row.derivation
                );
                assert!(
                    parsed.body_hash.starts_with("blake3:") && parsed.body_hash.len() == 71,
                    "{}: derivation body hash must be blake3:<64-hex>",
                    row.id
                );
            }
        }

        #[test]
        fn fixture_a_closes() {
            let root = active_root();
            let deriv = fs::read_to_string(root.join("docs/derivations/tenfold-pair-a.md"))
                .expect("read tenfold-pair-a.md");
            let digests = extract_recorded_fixture_digests(&deriv);
            assert_eq!(digests.len(), 2, "tenfold-pair-a records B and A digests");

            let bytes_b =
                verify_fixture_digest(&root, &digests[0].0, &digests[0].1).expect("digest B");
            let bytes_a =
                verify_fixture_digest(&root, &digests[1].0, &digests[1].1).expect("digest A");

            let val_b = parse_non_canonical(&bytes_b, &COMPILED_LIMITS)
                .expect("parse fixture_a_arm_b.json");
            let val_a = parse_non_canonical(&bytes_a, &COMPILED_LIMITS)
                .expect("parse fixture_a_arm_a.json");
            let rec_b = parse_value(json_obj_field(&val_b, "ledger").expect("ledger B"))
                .expect("parse arm B ledger");
            let rec_a = parse_value(json_obj_field(&val_a, "ledger").expect("ledger A"))
                .expect("parse arm A ledger");

            // Thirteen exclusive phases sum to 9,000 s (B) and 1,500 s (A), unattributed = 0.
            let phase_sum_b_ms: u64 = Phase::PHASES
                .iter()
                .map(|p| rec_b.phases.get(p).map_or(0, |m| m.as_u64()))
                .sum();
            let phase_sum_a_ms: u64 = Phase::PHASES
                .iter()
                .map(|p| rec_a.phases.get(p).map_or(0, |m| m.as_u64()))
                .sum();
            assert_eq!(rec_b.phases[&Phase::Unattributed].as_u64(), 0);
            assert_eq!(rec_a.phases[&Phase::Unattributed].as_u64(), 0);
            assert_eq!(phase_sum_b_ms, 9_000_000);
            assert_eq!(phase_sum_a_ms, 1_500_000);
            assert_eq!(rec_b.clock.as_u64(), phase_sum_b_ms);
            assert_eq!(rec_a.clock.as_u64(), phase_sum_a_ms);

            let pair_ratio = r(
                i64::try_from(phase_sum_b_ms).expect("b ms fits i64"),
                i64::try_from(phase_sum_a_ms).expect("a ms fits i64"),
            );
            assert_eq!(pair_ratio, ri(6));

            // Negative control for KA-996: omitting `wait` and `adjudicate` yields 8,640 / 1,368
            // = 120/19 ~= 6.316, rejected by exact tolerance.
            let active_b_s = (phase_sum_b_ms
                - rec_b.phases[&Phase::Wait].as_u64()
                - rec_b.phases[&Phase::Adjudicate].as_u64())
                / 1_000;
            let active_a_s = (phase_sum_a_ms
                - rec_a.phases[&Phase::Wait].as_u64()
                - rec_a.phases[&Phase::Adjudicate].as_u64())
                / 1_000;
            assert_eq!(active_b_s, 8_640);
            assert_eq!(active_a_s, 1_368);
            let wrong_ratio = r(
                i64::try_from(active_b_s).expect("active_b fits i64"),
                i64::try_from(active_a_s).expect("active_a fits i64"),
            );
            assert_eq!(wrong_ratio, r(120, 19));
            assert_ne!(wrong_ratio, pair_ratio);

            // KA-997 (training removed), KA-998 (unremovable floor), KA-999 (check phase), KA-1021 (per-phase).
            let train_b =
                i64::try_from(rec_b.phases[&Phase::Train].as_u64() / 1_000).expect("train_b i64");
            let train_a =
                i64::try_from(rec_a.phases[&Phase::Train].as_u64() / 1_000).expect("train_a i64");
            assert_eq!(r(train_b, 9_000), r(41, 75));
            assert_eq!(r(9_000, 9_000 - train_b), r(75, 34));
            assert_eq!(r(train_a, 1_500), r(1, 10));

            let floor_a = i64::try_from(
                (rec_a.phases[&Phase::Author].as_u64()
                    + rec_a.phases[&Phase::Propose].as_u64()
                    + rec_a.phases[&Phase::Adjudicate].as_u64())
                    / 1_000,
            )
            .expect("floor_a i64");
            assert_eq!(floor_a, 1_050);
            assert_eq!(r(floor_a, 9_000), r(7, 60));
            assert_eq!(r(9_000, floor_a), r(60, 7));

            let check_b =
                i64::try_from(rec_b.phases[&Phase::Check].as_u64() / 1_000).expect("check_b i64");
            assert_eq!(r(check_b, 9_000), r(2, 75));
            assert_eq!(ri(1) / (ri(1) - r(check_b, 9_000)), r(75, 73));

            let compile_b = i64::try_from(rec_b.phases[&Phase::Compile].as_u64() / 1_000)
                .expect("compile_b i64");
            let compile_a = i64::try_from(rec_a.phases[&Phase::Compile].as_u64() / 1_000)
                .expect("compile_a i64");
            assert_eq!(r(train_b, train_a), r(164, 5));
            assert_eq!(r(compile_b, compile_a), ri(45));
            assert_eq!(rec_b.phases[&Phase::Screen].as_u64(), 0);
            assert_eq!(rec_a.phases[&Phase::Screen].as_u64(), 96_000);
            assert_eq!(rec_b.phases[&Phase::Synthesize].as_u64(), 0);
            assert_eq!(rec_a.phases[&Phase::Synthesize].as_u64(), 0);
            assert_eq!(rec_b.phases[&Phase::Certify].as_u64(), 0);
            assert_eq!(rec_a.phases[&Phase::Certify].as_u64(), 0);
        }

        #[test]
        fn fixture_b_sums() {
            let root = active_root();
            let deriv = fs::read_to_string(root.join("docs/derivations/tenfold-families-b.md"))
                .expect("read tenfold-families-b.md");
            let digests = extract_recorded_fixture_digests(&deriv);
            assert_eq!(digests.len(), 1);
            let (frel, expected_hash) = &digests[0];

            let bytes = verify_fixture_digest(&root, frel, expected_hash).expect("digest B");
            let pairs = parse_fixture_b_records(&bytes);
            assert_eq!(pairs.len(), 6);

            let mut sum_b: i64 = 0;
            let mut sum_a: i64 = 0;
            let mut per_family = Vec::with_capacity(6);
            for (rb, _, ra, _) in &pairs {
                let tb = i64::try_from(rb.clock.as_u64() / 1_000).expect("tb fits i64");
                let ta = i64::try_from(ra.clock.as_u64() / 1_000).expect("ta fits i64");
                sum_b += tb;
                sum_a += ta;
                per_family.push(r(tb, ta));
            }
            assert_eq!(sum_b, 54_000);
            assert_eq!(sum_a, 20_400);
            assert_eq!(r(sum_b, sum_a), r(45, 17));
            assert_eq!(
                per_family,
                vec![ri(6), ri(7), r(48, 7), r(54, 7), r(13, 16), ri(9)]
            );
            assert!(pairs[2].1, "family 3 arm B must be censored");
            assert!(pairs[4].3, "family 5 arm A must be censored");
            assert_eq!(r(sum_b, 14_400), r(15, 4));
            assert_eq!(per_family.iter().filter(|x| **x > ri(5)).count(), 5);

            // Planted defect: tampering family 5's arm A from 14,400 s to 1,440 s in a scratch
            // copy must be refused by the fixture digest check instead of silently computing
            // 54,000 / 7,440.
            let tmp = scratch_dir("tampered-fixture-b");
            let dst = tmp.join(frel);
            fs::create_dir_all(dst.parent().expect("parent")).expect("mkdir fixture");
            let raw_str = String::from_utf8(bytes).expect("utf8 fixture B");
            let tampered = raw_str.replacen("\"clock_s\":\"14400\"", "\"clock_s\":\"1440\"", 1);
            assert_ne!(raw_str, tampered);
            fs::write(&dst, tampered.as_bytes()).expect("write tampered fixture B");
            let err = verify_fixture_digest(&tmp, frel, expected_hash)
                .expect_err("tampered fixture B must be refused by digest check");
            assert!(
                err.contains("fixture-digest-mismatch"),
                "unexpected digest error: {err}"
            );
        }

        #[test]
        fn binomial_tails_exact() {
            // Exact integer arithmetic over 2^n for n in {5, 6, 8, 12, 16, 24, 32} at alpha = 1/20.
            for (n, k) in [
                (5_u32, 5_u32),
                (6, 6),
                (8, 7),
                (12, 10),
                (16, 12),
                (24, 17),
                (32, 22),
            ] {
                let denom = 1_u128 << n;
                let tail_k = binom_upper_tail_num(n, k);
                let tail_km1 = binom_upper_tail_num(n, k - 1);
                assert!(tail_k * 20 <= denom, "P(X >= {k} at {n}) must be <= 0.05");
                assert!(
                    tail_km1 * 20 > denom,
                    "P(X >= {} at {n}) must exceed 0.05",
                    k - 1
                );
            }

            let denom24 = 1_u128 << 24;
            let num17 = binom_upper_tail_num(24, 17);
            let num16 = binom_upper_tail_num(24, 16);
            assert_eq!(num17, 536_155);
            assert_eq!(num16, 1_271_626);
            assert_eq!(
                format!("{:.5}", (num17 as f64) / (denom24 as f64)),
                "0.03196"
            );
            assert_eq!(
                format!("{:.5}", (num16 as f64) / (denom24 as f64)),
                "0.07579"
            );
            assert_eq!(binom_upper_tail_num(32, 22), 107_594_213);
            assert_eq!(binom_upper_tail_num(32, 21), 236_618_693);

            // Holm with 4 cells: alpha/4 = 1/80 = 0.0125 -> 18 of 24 (tail 0.01133).
            let num18 = binom_upper_tail_num(24, 18);
            assert_eq!(num18, 190_051);
            assert!(num18 * 80 <= denom24 && num17 * 80 > denom24);
            assert_eq!(
                format!("{:.5}", (num18 as f64) / (denom24 as f64)),
                "0.01133"
            );

            // Guard at m = 4: 4 of 4 has tail 1/16 > 1/20.
            let num4 = binom_upper_tail_num(4, 4);
            assert_eq!(num4, 1);
            assert!(num4 * 20 > (1_u128 << 4));

            // KA-1020: Holm levels at k = 3 are 1/60, 1/40, 1/20.
            assert_eq!(r(1, 20) / ri(3), r(1, 60));
            assert_eq!(r(1, 20) / ri(2), r(1, 40));
            assert_eq!(r(1, 20) / ri(1), r(1, 20));
        }

        #[test]
        fn retry_cost_limit() {
            let ln_05 = 0.05_f64.ln();
            let n_single = (ln_05 / 0.99_f64.ln()).ceil() as u64;
            assert_eq!(n_single, 299);

            for (i, printed, int_fails_printed) in [
                (1_u64, 1.23_f64, false),
                (10, 2.57_f64, true),
                (100, 4.08_f64, true),
                (500, 5.15_f64, true),
            ] {
                let alpha_i = 0.05_f64 / ((i * (i + 1)) as f64);
                let limit_ratio = alpha_i.ln() / ln_05;
                assert!(
                    (limit_ratio - printed).abs() < 0.005,
                    "i={i}: limit {limit_ratio} must match printed {printed} within 0.005"
                );
                let n_i = (alpha_i.ln() / 0.99_f64.ln()).ceil() as u64;
                let int_ratio = (n_i as f64) / (n_single as f64);
                if int_fails_printed {
                    assert!(
                        (int_ratio - printed).abs() >= 0.005,
                        "i={i}: integer-size ratio {int_ratio:.4} must fail printed {printed} at 0.005"
                    );
                }
            }
        }

        #[test]
        fn battery_sizes() {
            let size =
                |alpha: f64, p_star: f64| -> u64 { (alpha.ln() / p_star.ln()).ceil() as u64 };
            let alpha_sub = |i: u64| -> f64 { 0.05_f64 / ((i * (i + 1)) as f64) };

            let eleven = [
                (size(0.05, 0.99), 299_u64),
                (size(alpha_sub(1), 0.99), 368),
                (size(alpha_sub(2), 0.99), 477),
                (size(alpha_sub(3), 0.99), 546),
                (size(alpha_sub(10), 0.99), 766),
                (size(alpha_sub(1), 0.9), 36),
                (size(alpha_sub(2), 0.9), 46),
                (size(alpha_sub(3), 0.9), 53),
                (size(alpha_sub(10), 0.9), 74),
                (size(0.05, 0.9999), 29_956),
                (size(alpha_sub(10), 0.9999), 76_959),
            ];
            assert_eq!(eleven.len(), 11);
            for (got, expected) in eleven {
                assert_eq!(got, expected);
            }
        }

        #[test]
        fn level_series_exact() {
            let expected = [r(1, 40), r(1, 120), r(1, 240), r(1, 400), r(1, 600)];
            let mut spent = ri(0);
            for (idx, exp) in expected.iter().enumerate() {
                let i = (idx + 1) as i64;
                let term = r(1, 20 * i * (i + 1));
                assert_eq!(&term, exp);
                spent = spent + term;
                assert_eq!(spent, r(i, 20 * (i + 1)));
            }
            for m in 6_i64..=50 {
                spent = spent + r(1, 20 * m * (m + 1));
                assert_eq!(spent, r(m, 20 * (m + 1)));
                assert!(spent < r(1, 20));
            }
            // Negative control: reopening campaign after 5 submissions and spending 1/40 again
            // exceeds the legal 6-submission cumulative budget (1/20)*(6/7) = 3/70.
            let reset_spent = r(5, 20 * 6) + r(1, 40);
            let legal_6 = r(6, 20 * 7);
            assert!(reset_spent > legal_6);
        }

        #[test]
        fn noninferiority_counts() {
            for (w, expected_m) in [(0_u32, 59_u32), (1, 93), (2, 124), (3, 153)] {
                assert!(
                    noninferiority_exact_holds(expected_m, w),
                    "W={w}: m={expected_m} must satisfy exact binomial non-inferiority"
                );
                assert!(
                    !noninferiority_exact_holds(expected_m - 1, w),
                    "W={w}: m={} must NOT satisfy exact binomial non-inferiority",
                    expected_m - 1
                );
            }
            let p59 = 0.95_f64.powi(59);
            let p58 = 0.95_f64.powi(58);
            assert!(p59 < 0.05 && p58 >= 0.05);
            assert_eq!(format!("{p59:.5}"), "0.04849");
            assert_eq!(format!("{p58:.5}"), "0.05105");
            let best_24 = -(1.0 - 0.05_f64.powf(1.0 / 24.0));
            assert!(best_24 < -0.05);
            check_outward_upper_bound(-best_24, 0.1174, 1e-4)
                .expect("at m=24 outward bound prints -0.1174");
        }

        #[test]
        fn shared_fixtures() {
            let root = active_root();
            let (kas, _) = load_tenfold_rows(&root);

            // 1. Live same_as links: KA-1006 -> KA-009, KA-1015 -> KA-621, KA-1009 -> KA-891.
            let ka1006 = kas.get("KA-1006").expect("KA-1006");
            assert_eq!(ka1006.same_as, "KA-009");
            assert_eq!(ka1006.fixture, "thesis-ceilings");
            assert_eq!(ka1006.derivation, "docs/derivations/thesis-ceilings.md");

            let ka1015 = kas.get("KA-1015").expect("KA-1015");
            assert_eq!(ka1015.same_as, "KA-621");
            assert_eq!(ka1015.fixture, "arena-retry-cost");
            assert_eq!(ka1015.derivation, "docs/derivations/arena-retry-cost.md");

            let ka621_deriv = load_derivation_file(&root, "docs/derivations/arena-retry-cost.md")
                .expect("parse arena-retry-cost.md")
                .expect("arena-retry-cost.md exists");
            assert!(
                ka621_deriv.front_matter.serves_row(ka1015),
                "KA-621 derivation front matter must list KA-1015"
            );
            assert!(
                ka621_deriv
                    .front_matter
                    .tests
                    .iter()
                    .any(|t| t.contains("ka_tenfold_registry")),
                "KA-621 derivation front matter must list KA-1015's test"
            );

            let ka1009 = kas.get("KA-1009").expect("KA-1009");
            let ka891 = kas.get("KA-891").expect("KA-891");
            assert_eq!(ka1009.fixture, "rare-tail-1pct");
            assert_eq!(ka891.fixture, "rare-tail-1pct");
            assert_eq!(ka1009.same_as, "KA-891");
            assert!(ka891.same_as.is_empty());

            // 2. Higher-number same_as rule for rare-tail-1pct tested on a scratch slice in BOTH
            //    allocation orders.
            let mut order_a = vec![ka891.clone(), ka1009.clone()];
            order_a[0].id = "KA-891".to_owned();
            order_a[0].same_as = String::new();
            order_a[1].id = "KA-1009".to_owned();
            order_a[1].same_as = "KA-891".to_owned();
            let rep_a =
                validate_same_as(&order_a, KNOWN_ANSWERS_PATH).expect("order A (891 < 1009) valid");
            assert_eq!(rep_a.total_count, 1);
            assert_eq!(rep_a.entries[0].row_id, "KA-1009");
            assert_eq!(rep_a.entries[0].target_id, "KA-891");

            let mut order_b = vec![ka1009.clone(), ka891.clone()];
            order_b[0].id = "KA-891".to_owned();
            order_b[0].same_as = String::new();
            order_b[1].id = "KA-1009".to_owned();
            order_b[1].same_as = "KA-891".to_owned();
            assert_eq!(order_b[0].slug, tf_slug(18));
            assert_eq!(order_b[1].slug, "K41-10");
            let rep_b = validate_same_as(&order_b, KNOWN_ANSWERS_PATH)
                .expect("order B (reversed block order) valid");
            assert_eq!(rep_b.total_count, 1);
            assert_eq!(rep_b.entries[0].row_id, "KA-1009");
            assert_eq!(rep_b.entries[0].target_id, "KA-891");

            // 3. Row-by-row shared-fixture count diff reports all three new same_as additions.
            let without_n39: Vec<Row> = kas
                .all()
                .iter()
                .filter(|r| {
                    let n =
                        r.id.strip_prefix("KA-")
                            .and_then(|s| s.parse::<u64>().ok())
                            .unwrap_or(0);
                    !(BLOCK_FIRST..=BLOCK_LAST).contains(&n)
                })
                .cloned()
                .collect();
            let diff = diff_counts(&without_n39, kas.all());
            assert_eq!(diff.total_same_as_after - diff.total_same_as_before, 3);
            for expected_id in ["KA-1006", "KA-1009", "KA-1015"] {
                assert!(
                    diff.changes.iter().any(|c| c.row_key == expected_id),
                    "diff_counts must report `{expected_id}` row-by-row"
                );
            }

            // 4. Negative control: pointing KA-1006's `same_as` at KA-010 (different fixture
            //    `amdahl-step-share`) must fail with `SameAsInvalid` (`same_as_requires_same_fixture`).
            let mut mismatched = kas.all().to_vec();
            let target = mismatched
                .iter_mut()
                .find(|r| r.id == "KA-1006")
                .expect("KA-1006");
            target.same_as = "KA-010".to_owned();
            let err = validate_same_as(&mismatched, KNOWN_ANSWERS_PATH)
                .expect_err("mismatched same_as fixture must be refused");
            assert_eq!(err.reason, Some(HarnessReason::SameAsInvalid));
            assert!(
                err.message.contains("differs"),
                "error must explain fixture mismatch: {err}"
            );
        }

        #[test]
        fn labels_mapped_in_table_order() {
            let root = active_root();
            let ledger = AllocationLedger::load(&root).expect("load allocations.toml");
            validate_ledger(&ledger, ALLOCATIONS_PATH).expect("allocations ledger validates");

            let blk = ledger
                .blocks
                .iter()
                .find(|b| b.registry == RegistryKind::Ka && b.owner == "N39-KA")
                .expect("N39-KA allocation block in allocations.toml");
            assert_eq!(blk.first, Some(BLOCK_FIRST));
            assert_eq!(blk.last, Some(BLOCK_LAST));
            assert_eq!(blk.count, BLOCK_COUNT as u64);
            assert_eq!(blk.status, BlockStatus::Filled);
            assert_eq!(blk.milestone.as_deref(), Some("M3"));
            let expected_tags: Vec<String> = (1..=BLOCK_COUNT).map(tf_slug).collect();
            assert_eq!(blk.tags, expected_tags);

            let (_, rows) = load_tenfold_rows(&root);
            for (idx, row) in rows.iter().enumerate() {
                assert_eq!(row.id, ka_id_for_index(idx));
                assert_eq!(row.slug, tf_slug(idx + 1));
            }

            // Live tree passes provisional-tag check at M3 for all 30 N39-KA tags (no TF-nn
            // cited anywhere in registries, derivations, or tests outside numbered slugs).
            let mut n39_ledger = ledger.clone();
            n39_ledger
                .blocks
                .retain(|b| b.registry == RegistryKind::Ka && b.owner == "N39-KA");
            let live_check = validate_provisional_tags(&root, &n39_ledger, "M3", &[]);
            assert!(
                live_check.is_ok(),
                "live tree must have zero past-due N39-KA provisional tags at M3: {live_check:?}"
            );

            // Planted defect: a test function citing the 7th provisional tag after block issuance
            // must fail with `provisional-tag-past-due` at M3.
            let tmp = scratch_dir("tag-past-due");
            let test_path = tmp.join("crates/frob-conformance/tests/planted_probe.rs");
            fs::create_dir_all(test_path.parent().expect("parent")).expect("mkdir tests");
            let planted_fn = format!("fn check_{}_07_unremovable_floor() {{}}\n", "tf");
            fs::write(&test_path, planted_fn.as_bytes()).expect("write planted test");

            let violations = validate_provisional_tags(&tmp, &n39_ledger, "M3", &[])
                .expect_err("planted provisional tag in test name must fail at M3");
            assert!(
                violations.iter().any(|v| {
                    v.tag == tf_slug(7) && v.reason == HarnessReason::ProvisionalTagPastDue
                }),
                "expected provisional-tag-past-due for 7th label, got {violations:?}"
            );
        }

        #[test]
        fn planning_cell_cost() {
            // 24 families, 3 arms, H = 4 h -> at most 288 device-hours.
            let max_cost = ri(24) * ri(3) * ri(4);
            assert_eq!(max_cost, ri(288));

            // At restricted mean times 1.5 h, 1.0 h, 0.4 h -> 24 * 2.9 = 69.6 device-hours.
            let mean_sum = r(3, 2) + ri(1) + r(2, 5);
            assert_eq!(mean_sum, r(29, 10));
            let expected_cost = ri(24) * mean_sum;
            assert_eq!(expected_cost, r(348, 5));
            assert_eq!(format!("{:.1}", 348.0_f64 / 5.0_f64), "69.6");
        }
    }
}
