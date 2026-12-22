#![deny(unsafe_code)]

//! BD-043 (GATE-GAUNT-08): the Augur plan-time pilots re-run, checked against the results
//! appended to the plan-time ledger (`registry/pilots.toml`) and their committed receipts
//! (`receipts/pilots/<blake3>.json`). No mocks: every value read here was printed by an
//! archive driver during the recorded re-run (`tools/pilots/augur_rerun.py`).
//!
//! Built with `--features gauntlet-mutations,frob-conformance/cx-283`, the sill comparison
//! carries the plant `BD-043:cx-283` (a static rejection taken as final), and
//! `cx283_static_rejection_taken_as_final_is_caught` asserts that it is caught.

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::alloc::{AllocationLedger, BlockStatus};
use frob_conformance::counterexamples::{CxValidationOptions, validate_report};
use frob_conformance::pilots::augur::{
    AUGUR_RERUN_BEAD, AUGUR_ROWS, EntryState, SILL_LICENSED_ENTRIES, SILL_RECORD, compare_sill,
    cx_283_planted, license_sill_entries, parse_sill_pairs, sill_counts, zero_cost_ceiling,
};
use frob_conformance::pilots::{
    CITED_ARCHIVE_SHA256, FOURTH_LIMIT_TEXT, PilotRecord, PilotRegister, PilotResult, RerunStatus,
    WORKING_TREE_ARCHIVE_SHA256, append_plan_time_result, band_from_trial_ratios,
    evaluate_result_against_expected, load_common_limits, load_register, parse_exact_rat,
    required_limits_for_record, rerun_status_in, value_in_band_f64,
};
use frob_conformance::reasons::HarnessReason;
use frob_core::id::hash_blob;
use frob_core::json::{Limits as JsonLimits, admit};
use frob_core::testkit::registry::Counterexamples;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("workspace root")
}

fn register() -> PilotRegister {
    load_register(&root()).expect("load pilots.toml")
}

#[track_caller]
fn record<'a>(reg: &'a PilotRegister, id: &str) -> &'a PilotRecord {
    reg.get(id).ok_or(id).expect("pilot missing from register")
}

/// BD-043's results on `id`, as (cited, working tree).
fn results(rec: &PilotRecord) -> (&PilotResult, &PilotResult) {
    let on = |digest: &str| {
        rec.results
            .iter()
            .find(|r| {
                r.bead.as_deref() == Some(AUGUR_RERUN_BEAD)
                    && r.archive_digest.as_deref() == Some(digest)
            })
            .ok_or((&rec.id, digest))
            .expect("missing BD-043 result for pilot and archive")
    };
    (on(CITED_ARCHIVE_SHA256), on(WORKING_TREE_ARCHIVE_SHA256))
}

#[track_caller]
fn observed<'a>(result: &'a PilotResult, name: &str) -> &'a str {
    result
        .values
        .iter()
        .find(|v| v.name == name)
        .map(|v| v.observed.as_str())
        .ok_or((&result.receipt, name))
        .expect("missing observation for receipt and field")
}

#[track_caller]
fn receipt_bytes(result: &PilotResult) -> Vec<u8> {
    let path = root().join(result.receipt_rel_path().expect("valid pilot receipt ID"));
    let bytes = fs::read(&path)
        .map_err(|err| (path, err))
        .expect("read archived pilot receipt");
    assert_eq!(
        format!("blake3:{}", hash_blob(&bytes).to_hex()),
        result.receipt
    );
    bytes
}

fn scratch(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "pilots_rerun-{label}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

#[test]
fn expectations_table_is_complete() {
    let reg = register();
    assert_eq!(AUGUR_ROWS.len(), 10);
    let groups: BTreeSet<_> = AUGUR_ROWS.iter().map(|r| r.group).collect();
    assert_eq!(groups.len(), 9, "ten rows in nine groups: {groups:?}");
    for row in AUGUR_ROWS {
        assert!(!row.archive_path.is_empty() && !row.comparison.is_empty());
        assert!(!row.commands.is_empty() && row.commands.iter().all(|c| !c.is_empty()));
        let rec = record(&reg, row.record);
        assert_eq!(
            rec.rerun_owner.as_deref(),
            Some(AUGUR_RERUN_BEAD),
            "{}",
            row.record
        );
        assert!(
            !rec.expected.is_empty(),
            "{} has no expected values",
            row.record
        );
    }
}

#[test]
fn rows_map_to_ledger() {
    let records: Vec<_> = AUGUR_ROWS.iter().map(|r| r.record).collect();
    let unique: BTreeSet<_> = records.iter().copied().collect();
    assert_eq!(unique.len(), records.len(), "a record is mapped twice");
    let want: BTreeSet<_> = [
        "PILOT-PT-03",
        "PILOT-PT-04",
        "PILOT-PT-05",
        "PILOT-PT-08",
        "PILOT-PT-09",
        "PILOT-PT-10",
        "PILOT-PT-11",
        "PILOT-PT-12",
        "PILOT-PT-16",
        "PILOT-PT-S3",
    ]
    .into_iter()
    .collect();
    assert_eq!(unique, want);

    // The ledger refuses a result without commit, fingerprint or seed, and a result that
    // names no archive digest or revision is not the cited-revision run.
    let ws = root();
    let reg = register();
    let doc = String::from_utf8(receipt_bytes(results(record(&reg, "PILOT-PT-03")).0)).unwrap();
    let receipts = scratch("rows-map");
    for field in ["commit", "hardware_fingerprint", "seed"] {
        let stripped: String = doc
            .lines()
            .filter(|l| !l.trim_start().starts_with(&format!("\"{field}\":")))
            .collect::<Vec<_>>()
            .join("\n");
        assert_ne!(stripped, doc, "{field} line not found");
        let mut seed_reg = reg.clone();
        seed_reg.pilots.iter_mut().for_each(|p| p.results.clear());
        let err = append_plan_time_result(
            &mut seed_reg,
            "PILOT-PT-03",
            stripped.as_bytes(),
            &ws,
            &receipts,
        )
        .expect_err("a result without {field} must be refused");
        assert!(err.to_string().contains(field), "{field}: {err}");
    }
    let undated: String = doc
        .lines()
        .filter(|l| {
            let t = l.trim_start();
            !t.starts_with("\"archive_digest\":") && !t.starts_with("\"archive_revision\":")
        })
        .collect::<Vec<_>>()
        .join("\n");
    let mut seed_reg = reg.clone();
    seed_reg.pilots.iter_mut().for_each(|p| p.results.clear());
    let outcome = append_plan_time_result(
        &mut seed_reg,
        "PILOT-PT-03",
        undated.as_bytes(),
        &ws,
        &receipts,
    )
    .expect("append");
    assert!(!outcome.cited_revision_run);
    assert_ne!(outcome.derived_status, RerunStatus::Reproduced);
}

// The sill counts are identical on the two archives. Even a valid receipt for
// the other revision would pass a comparison of the counts alone.
#[test]
fn rerun_receipts_match_their_archives() {
    let reg = register();
    for row in AUGUR_ROWS {
        let (cited, working) = results(record(&reg, row.record));
        for result in [cited, working] {
            let bytes = receipt_bytes(result);
            let doc = admit(&bytes, &JsonLimits::default()).expect("archived pilot JSON");
            let digest = result.archive_digest.as_deref().expect("archive digest");
            let revision = result
                .archive_revision
                .as_deref()
                .expect("archive revision");
            for (key, expected) in [
                ("bead", AUGUR_RERUN_BEAD),
                ("archive_digest", digest),
                ("archive_revision", revision),
            ] {
                let actual = doc.root().value.get(key).and_then(|s| s.value.as_str());
                assert_eq!(
                    actual,
                    Some(expected),
                    "{} {} {key}",
                    row.record,
                    result.receipt
                );
            }
        }
    }
}

#[test]
fn compare_exact_counts() {
    let reg = register();
    let cases = [
        (
            "PILOT-PT-03",
            &[
                "in_class_correct",
                "in_class_total",
                "withheld_law_correct",
                "withheld_law_total",
                "direct_dwell_correct",
                "total_cases",
            ][..],
        ),
        (
            "PILOT-PT-08",
            &[
                "intervals_matched_per_arm",
                "intervals_total_per_arm",
                "bad_certificates_rejected",
                "bad_certificates_total",
            ][..],
        ),
        (
            SILL_RECORD,
            &[
                "cases_total",
                "cases_agree",
                "cases_pass_both",
                "cases_fail_both",
                "static_rejections_succeed_dynamically",
            ][..],
        ),
    ];
    for (id, names) in cases {
        let rec = record(&reg, id);
        let (cited, wt) = results(rec);
        for result in [cited, wt] {
            for name in names {
                let exp = rec.expected.iter().find(|e| e.name == *name).unwrap();
                let o: u64 = observed(result, name).parse().expect("integer count");
                let e: u64 = exp.value.parse().expect("integer expectation");
                assert_eq!(o, e, "{id} {name}");
            }
        }
    }
    let (cited, wt) = results(record(&reg, SILL_RECORD));
    for result in [cited, wt] {
        let pairs = parse_sill_pairs(&receipt_bytes(result)).expect("sill receipt pairs");
        let counts = sill_counts(&pairs);
        assert_eq!(counts.total, 156, "{}", result.receipt);
        assert_eq!(counts.admitted_fail, 0, "{}", result.receipt);
        assert!(counts.identity_holds(), "{}: {counts:?}", result.receipt);
    }
}

#[test]
fn compare_rationals() {
    let reg = register();
    let mut compared = 0;
    for id in ["PILOT-PT-05", "PILOT-PT-10"] {
        let rec = record(&reg, id);
        let (cited, wt) = results(rec);
        for exp in rec.expected.iter().filter(|e| e.value.contains('/')) {
            let want = parse_exact_rat(&exp.value).unwrap();
            assert_eq!(format!("{}/{}", want.num, want.den), exp.value, "reduced");
            for result in [cited, wt] {
                let got = observed(result, &exp.name);
                let rat = parse_exact_rat(got).unwrap_or_else(|| panic!("{got} is not a rational"));
                assert_eq!(format!("{}/{}", rat.num, rat.den), got, "{id} {}", exp.name);
                assert_eq!(
                    (rat.num, rat.den),
                    (want.num, want.den),
                    "{id} {}",
                    exp.name
                );
                compared += 1;
            }
        }
    }
    // 27/32, 459/512, 3807/4096, 3/4, 9/10, 16/5 and 3/32, 7/32, 11/32, 3/32, on two revisions.
    assert_eq!(compared, 20);
    assert_eq!(parse_exact_rat("54/64"), parse_exact_rat("27/32"));
}

#[test]
fn ceiling_formula() {
    let c = zero_cost_ceiling("610.1", "34.4", "842.8").unwrap();
    assert_eq!(
        (c.residual_us().as_str(), c.warm_4().as_str()),
        ("575.7", "1.4640")
    );
    let reg = register();
    let (cited, wt) = results(record(&reg, "PILOT-PT-09"));
    for result in [cited, wt] {
        let run = zero_cost_ceiling(
            observed(result, "specialized_full_median"),
            observed(result, "specialized_solve_only_median"),
            observed(result, "composed_full_median"),
        )
        .unwrap();
        assert_eq!(run.residual_us(), observed(result, "non_solver_residual"));
        // The ledger recomputes the ceiling from the run's own medians (three places);
        // it never copies the recorded 1.46.
        let ledger = parse_exact_rat(observed(result, "zero_cost_solver_ceiling_warm")).unwrap();
        assert_eq!(
            run.warm.format_decimal_rounded(3),
            ledger.format_decimal_rounded(3)
        );
    }
}

#[test]
fn band_from_receipt() {
    let reg = register();
    let rec = record(&reg, "PILOT-PT-08");
    let (cited, wt) = results(rec);
    let doc = receipt_bytes(cited);
    let admitted = admit(&doc, &JsonLimits::default()).unwrap();
    let timing = admitted.root().value.get("timing").unwrap();
    for (key, name) in [
        ("receipt_warm_trial_ratios", "median_time_ratio_warm"),
        ("receipt_cold_trial_ratios", "median_time_ratio_cold"),
    ] {
        let ratios: Vec<f64> = timing
            .value
            .get(key)
            .and_then(|s| s.value.as_array())
            .unwrap()
            .iter()
            .map(|s| match s.value {
                frob_core::json::Json::Num(n) => n.parse().unwrap(),
                _ => panic!("{key} holds a non-number"),
            })
            .collect();
        assert_eq!(ratios.len(), 9, "nine recorded pairs");
        let (lo, hi) = band_from_trial_ratios(&ratios).unwrap();
        let exp = rec.expected.iter().find(|e| e.name == name).unwrap();
        assert_eq!(format!("{lo:.6}"), exp.min.clone().unwrap(), "{name} min");
        assert_eq!(format!("{hi:.6}"), exp.max.clone().unwrap(), "{name} max");
        for result in [cited, wt] {
            let median: f64 = observed(result, name).parse().unwrap();
            assert!(
                value_in_band_f64(median, lo, hi),
                "{name} {median} outside [{lo}, {hi}]"
            );
        }
    }
}

#[test]
fn differs_is_reported() {
    let reg = register();
    let mut rec = record(&reg, "PILOT-PT-03").clone();
    let (cited, _) = results(&rec);
    let cited = cited.clone();
    assert!(evaluate_result_against_expected(&rec, &cited).reproduced);
    let exp = rec
        .expected
        .iter_mut()
        .find(|e| e.name == "in_class_correct")
        .unwrap();
    exp.value = "676".to_owned();
    let eval = evaluate_result_against_expected(&rec, &cited);
    assert!(!eval.reproduced, "an expected 676/675 must yield differs");
    assert!(
        eval.mismatches
            .iter()
            .any(|m| m.to_string().contains("in_class_correct")),
        "{:?}",
        eval.mismatches
    );
}

#[test]
fn fourth_limit_present() {
    let ws = root();
    let reg = register();
    let common = load_common_limits(&ws).unwrap();
    for row in AUGUR_ROWS {
        let rec = record(&reg, row.record);
        assert_eq!(
            rec.limits_extra,
            vec![FOURTH_LIMIT_TEXT.to_owned()],
            "{}",
            rec.id
        );
        let required = required_limits_for_record(rec, &common);
        let (cited, wt) = results(rec);
        for result in [cited, wt] {
            assert_eq!(result.limits, required, "{} limits", rec.id);
            assert!(result.synthetic, "{} synthetic", rec.id);
        }
    }
}

#[test]
fn rerun_statuses_are_derived() {
    let ws = root();
    let reg = register();
    for row in AUGUR_ROWS {
        let status = rerun_status_in(&reg, row.record, Some(&ws), None).unwrap();
        // PILOT-PT-09's expected medians are host timings compared to the printed digit;
        // a re-run on another host differs and the gate is not claimed for that row.
        let want = if row.record == "PILOT-PT-09" {
            RerunStatus::Differs
        } else {
            RerunStatus::Reproduced
        };
        assert_eq!(status, want, "{}", row.record);
    }
    let (cited, wt) = results(record(&reg, "PILOT-PT-09"));
    for result in [cited, wt] {
        assert_eq!(observed(result, "qe_direct_queries_answered"), "8");
        assert_eq!(observed(result, "qe_direct_queries_total"), "12");
    }
}

fn subset_allocations() -> AllocationLedger {
    let mut ledger = AllocationLedger::load(&root()).unwrap();
    for block in &mut ledger.blocks {
        if matches!(block.status, BlockStatus::Filled | BlockStatus::Closed) {
            block.status = BlockStatus::Reserved;
        }
    }
    ledger
}

fn scratch_entry(id: &str) -> String {
    format!(
        "[[cx]]\nid = \"{id}\"\nshortcut = \"A static rejection settles the question\"\n\
         case = \"Sampled statics against a planar dynamic scorer on 156 sill cases: 62 static rejections succeed dynamically\"\n\
         numeric = true\nplan_case = \"numbers\"\ncase_supplied_by = \"\"\n\
         rule = \"A static rejection is a candidate for a dynamic test\"\nrule_ids = [\"GATE-GAUNT-08\"]\n\
         defined_in = \"§38.5\"\nsame_as = \"\"\nlabel = \"FACT planning pilot PILOT-PT-16 (BD-043)\"\n\
         rerun = false\nrerun_receipt = \"\"\ncontrol_kind = \"mutation\"\n\
         plant = [{{ id = \"BD-043:{lower}\", gates = [\"GATE-GAUNT-08\"] }}]\n",
        lower = id.to_ascii_lowercase()
    )
}

fn receipt_errors(text: &str, reg: &PilotRegister) -> Vec<(String, HarnessReason)> {
    let ws = root();
    let rows = Counterexamples::parse_str(text, "scratch/counterexamples.toml").unwrap();
    let allocations = subset_allocations();
    let opts = CxValidationOptions {
        pilots: Some(reg),
        allocations: Some(&allocations),
        check_contiguity: false,
        ..CxValidationOptions::for_root(&ws)
    };
    validate_report(&rows, &opts)
        .errors
        .into_iter()
        .filter(|e| {
            matches!(
                e.reason,
                HarnessReason::RerunDisagreesWithPilot | HarnessReason::FactWithoutRerun
            )
        })
        .map(|e| (e.entry, e.reason))
        .collect()
}

#[test]
fn sill_receipt_licenses_entries() {
    let ws = root();
    let reg = register();
    let (cited, wt) = results(record(&reg, SILL_RECORD));
    let status = rerun_status_in(&reg, SILL_RECORD, Some(&ws), None).unwrap();
    assert_eq!(status, RerunStatus::Reproduced);
    let text = format!(
        "schema = \"frob.gauntlet.counterexamples/1\"\n\n{}",
        SILL_LICENSED_ENTRIES
            .iter()
            .map(|(id, _)| scratch_entry(id))
            .collect::<Vec<_>>()
            .join("\n")
    );
    // Unlicensed: `rerun = false` agrees with nothing yet, and the loader says so.
    assert_eq!(receipt_errors(&text, &reg).len(), 3);

    let (licensed, states) = license_sill_entries(&text, &cited.receipt, status).unwrap();
    assert!(
        states.iter().all(|(_, s)| *s == EntryState::Set),
        "{states:?}"
    );
    let changed = text
        .lines()
        .zip(licensed.lines())
        .filter(|(a, b)| a != b)
        .count();
    assert_eq!(changed, 6, "two lines per entry, nothing else");
    assert!(receipt_errors(&licensed, &reg).is_empty());
    let (again, _) = license_sill_entries(&licensed, &cited.receipt, status).unwrap();
    assert_eq!(again, licensed, "a second run changes no byte");

    let (left, states) = license_sill_entries(&text, &cited.receipt, RerunStatus::Differs).unwrap();
    assert_eq!(left, text);
    assert!(states.iter().all(|(_, s)| *s
        == EntryState::LeftFalse {
            status: RerunStatus::Differs
        }));

    let no_receipt = licensed.replacen(
        &format!("rerun_receipt = \"{}\"", cited.receipt),
        "rerun_receipt = \"\"",
        1,
    );
    let errors = receipt_errors(&no_receipt, &reg);
    assert_eq!(
        errors,
        vec![("CX-195".to_owned(), HarnessReason::RerunDisagreesWithPilot)],
        "rerun = true without rerun_receipt is refused"
    );

    // Live catalogue: sill entries present carry the cited-revision (`a635b91`) PILOT-PT-16
    // receipt (`cited.receipt`, BD-043 item 10), so the loader validates them cleanly,
    // re-licensing with `cited.receipt` is an idempotent no-op with every present entry `Set`,
    // and attempting to license with `wt.receipt` is refused.
    let live = fs::read_to_string(ws.join("crates/frob-conformance/registry/counterexamples.toml"))
        .unwrap();
    assert!(
        receipt_errors(&live, &reg).is_empty(),
        "live sill entries must pass PILOT-PT-16 receipt validation"
    );
    let (unchanged, states) = license_sill_entries(&live, &cited.receipt, status).unwrap();
    for (id, state) in states {
        if live.contains(&format!("id = \"{id}\"")) {
            assert_eq!(state, EntryState::Set, "{id}");
        } else {
            assert!(matches!(state, EntryState::Absent { .. }), "{id}: {state}");
        }
    }
    assert_eq!(
        unchanged, live,
        "re-licensing live sill entries with cited.receipt must change no byte"
    );
    if SILL_LICENSED_ENTRIES
        .iter()
        .any(|(id, _)| live.contains(&format!("id = \"{id}\"")))
    {
        assert!(
            license_sill_entries(&live, &wt.receipt, status).is_err(),
            "licensing live sill entries with wt.receipt must fail closed"
        );
    }
}

#[test]
fn cx283_static_rejection_taken_as_final_is_caught() {
    let reg = register();
    let rec = record(&reg, SILL_RECORD);
    let (cited, wt) = results(rec);
    for result in [cited, wt] {
        let counts = sill_counts(&parse_sill_pairs(&receipt_bytes(result)).unwrap());
        let verdict = compare_sill(&counts, &rec.expected);
        if cx_283_planted() {
            assert_eq!(
                (
                    counts.pass_both,
                    counts.fail_both,
                    counts.agree,
                    counts.rejected_succeed
                ),
                (7, 149, 156, 0)
            );
            let diff = verdict.expect_err("the plant must make the sill row differ");
            assert_eq!(diff.to_string(), "fail both: expected 87, observed 149");
        } else {
            assert_eq!(
                (
                    counts.pass_both,
                    counts.fail_both,
                    counts.agree,
                    counts.rejected_succeed
                ),
                (7, 87, 94, 62)
            );
            assert_eq!(verdict, Ok(()));
            // Two implementations agree: the Rust counts equal the ledger's observed values.
            for (name, value) in counts.named() {
                assert_eq!(observed(result, name), value.to_string(), "{name}");
            }
        }
    }
}
