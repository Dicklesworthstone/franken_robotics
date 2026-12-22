#![deny(unsafe_code)]

//! Unit tests, property tests, and negative controls for `KILL-FSIM` (`N33a-10`).

use std::env;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::admission::{
    ADMISSION_SCHEMA, AdmissionCovers, AdmissionRecord, AdmissionStatus, ControlResult, HostInfo,
    MeasureNum, MeasureRelation, MeasuredEntry, RecordedBy,
};
use frob_conformance::kill::fsim::{
    BREAKAGE_MAX_ALLOWED_DAYS, BreakageDayRow, COLD_CORES_LIMIT, COLD_RSS_LIMIT_BYTES,
    COLD_WALL_LIMIT_S, ColdCheckRow, Dec3, EFFORT_LIMIT_HOURS, EVALUATION_SCHEMA, EffortClock,
    EffortEntry, EvaluationRecords, EvaluationState, KillFsimLedger, LEDGER_SCHEMA, Recommendation,
    TriggerState, TriggerValue, evaluate, format_iso_date, is_weekday, max_days_in_28d_window,
    parse_iso_date, run_cli,
};
use frob_conformance::reasons::workspace_root;
use frob_core::id::hash_blob;

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

const GIB: i64 = 1024 * 1024 * 1024;
const PIN_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const PIN_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const COMMIT_A: &str = "1111111111111111111111111111111111111111";

fn scratch_dir(label: &str) -> PathBuf {
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = base
        .join("frob-n33a10")
        .join(format!("{label}-{}-{nanos}-{seq}", std::process::id()));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn make_admission(
    gate: &str,
    status: AdmissionStatus,
    date_ts: &str,
    crates: &[&str],
    groups: &[&str],
    measured: Vec<MeasuredEntry>,
) -> AdmissionRecord {
    AdmissionRecord {
        schema: ADMISSION_SCHEMA.to_owned(),
        gate: gate.to_owned(),
        foundation: "FD-FSIM".to_owned(),
        covers: AdmissionCovers {
            crates: crates.iter().map(|s| (*s).to_owned()).collect(),
            groups: groups.iter().map(|s| (*s).to_owned()).collect(),
            tool: None,
        },
        repo_rev: PIN_A.to_owned(),
        workspace: "core".to_owned(),
        stack_receipt: format!("sr:{}", "c".repeat(64)),
        sibling_rev: Some(PIN_A.to_owned()),
        toolchain: "nightly-2026-08-31".to_owned(),
        harness_receipt: None,
        command: vec!["cargo".to_owned(), "check".to_owned()],
        exit: if status == AdmissionStatus::Pass {
            0
        } else {
            101
        },
        output_hash: "d".repeat(64),
        output_excerpt: "ok".to_owned(),
        measured,
        controls: vec![ControlResult {
            id: "NC-001".to_owned(),
            caught: true,
        }],
        facts_reread: Vec::new(),
        status,
        host: HostInfo {
            class: "m5-ultra".to_owned(),
            fingerprint: None,
        },
        recorded: RecordedBy {
            date: date_ts.to_owned(),
            session: "TestSession".to_owned(),
            implemented_by: "OtherSession".to_owned(),
        },
    }
}

fn cold_measures(wall_s: f64, rss: i64, cores: i64, with_digest: bool) -> Vec<MeasuredEntry> {
    let mut m = vec![
        MeasuredEntry {
            name: "cold_check_s".to_owned(),
            value: Some(MeasureNum::Float(wall_s)),
            unit: "s".to_owned(),
            threshold: MeasureNum::Int(3600),
            relation: MeasureRelation::Le,
        },
        MeasuredEntry {
            name: "peak_rss_bytes".to_owned(),
            value: Some(MeasureNum::Int(rss)),
            unit: "bytes".to_owned(),
            threshold: MeasureNum::Int(16 * GIB),
            relation: MeasureRelation::Le,
        },
        MeasuredEntry {
            name: "jobs".to_owned(),
            value: Some(MeasureNum::Int(cores)),
            unit: "count".to_owned(),
            threshold: MeasureNum::Int(8),
            relation: MeasureRelation::Le,
        },
    ];
    if with_digest {
        m.push(MeasuredEntry {
            name: "g1_fd_digest".to_owned(),
            value: Some(MeasureNum::Int(1)),
            unit: "bool".to_owned(),
            threshold: MeasureNum::Int(1),
            relation: MeasureRelation::Eq,
        });
    }
    m
}

fn gate_cold_record(
    date_ts: &str,
    wall_s: f64,
    rss: i64,
    cores: i64,
    with_digest: bool,
    status: AdmissionStatus,
) -> AdmissionRecord {
    make_admission(
        "INT-FSIM-01",
        status,
        date_ts,
        &["fs-contact", "fs-ga", "fs-mbd", "fs-query", "fs-time"],
        &[],
        cold_measures(wall_s, rss, cores, with_digest),
    )
}

fn check_stack_report_json(
    sibling_class: &str,
    include_sibling_finding: bool,
) -> (String, Vec<u8>) {
    let findings = if include_sibling_finding {
        r#"[{"rule":"stack.sibling","subject":"FD-FSIM","path":"../frankensim","message":"fast-forward"}]"#
    } else {
        "[]"
    };
    let json = format!(
        r#"{{"check":"check-stack","facts":{{"schema":"frob.check-stack/1","siblings":[{{"class":"{sibling_class}","dirty":false,"fd":"FD-FSIM","reason":null,"rev":"{PIN_B}"}}]}},"findings":{findings},"schema":"frob.xtask.report/1"}}"#
    );
    let bytes = json.into_bytes();
    let hash = hash_blob(&bytes).to_hex();
    (hash, bytes)
}

fn add_classified_breakage(
    records: &mut EvaluationRecords,
    date: &str,
    kind: &str,
) -> BreakageDayRow {
    let (report_hash, report_bytes) = check_stack_report_json("fast-forward", true);
    records
        .check_stack_reports
        .insert(report_hash.clone(), report_bytes);
    records.known_commits.insert(COMMIT_A.to_owned());
    BreakageDayRow {
        date: date.to_owned(),
        pin_from: PIN_A.to_owned(),
        pin_to: PIN_B.to_owned(),
        kind: kind.to_owned(),
        located: "frankensim".to_owned(),
        classified_by: report_hash,
        evidence: COMMIT_A.to_owned(),
        cost_hours: Dec3::from_int(1),
    }
}

fn cold_row_for(hash: &str, wall: Dec3, rss: i64, cores: i64) -> ColdCheckRow {
    ColdCheckRow {
        record: hash.to_owned(),
        wall_s: wall,
        peak_rss_bytes: rss,
        cores,
        host: "m5-ultra".to_owned(),
    }
}

fn empty_ledger() -> KillFsimLedger {
    KillFsimLedger {
        schema: LEDGER_SCHEMA.to_owned(),
        effort_clock: None,
        cold_checks: Vec::new(),
        breakage_days: Vec::new(),
        ledger_hash: hash_blob(b"empty").to_hex(),
    }
}

#[test]
fn not_fired_on_quiet_ledger() {
    let mut records = EvaluationRecords::with_frankensim_foundation();
    let rec = gate_cold_record(
        "2026-11-30T10:00:00Z",
        1200.0,
        9 * GIB,
        8,
        true,
        AdmissionStatus::Pass,
    );
    let rec_hash = records.insert_admission(rec).expect("insert admission");

    let mut ledger = empty_ledger();
    ledger.effort_clock = Some(EffortClock {
        started: "2026-11-24".to_owned(),
        entries: vec![
            EffortEntry {
                date: "2026-11-24".to_owned(),
                session: "Alpha".to_owned(),
                hours: Dec3::from_int(20),
                note: "first attempt".to_owned(),
            },
            EffortEntry {
                date: "2026-11-26".to_owned(),
                session: "Beta".to_owned(),
                hours: Dec3::from_int(20),
                note: "finished digest".to_owned(),
            },
        ],
        passed_on: "2026-11-30".to_owned(),
    });
    ledger
        .cold_checks
        .push(cold_row_for(&rec_hash, Dec3::from_int(1200), 9 * GIB, 8));
    ledger
        .breakage_days
        .push(add_classified_breakage(&mut records, "2026-12-01", "build"));
    ledger.breakage_days.push(add_classified_breakage(
        &mut records,
        "2026-12-03",
        "api-change",
    ));

    let status = evaluate(&ledger, &records).expect("quiet ledger evaluates");
    assert_eq!(status.schema, EVALUATION_SCHEMA);
    assert_eq!(status.state, EvaluationState::Evaluated);
    assert!(!status.fired);
    assert_eq!(status.recommended, Recommendation::None);
    assert_eq!(status.triggers[0].state, TriggerState::NotMet);
    assert_eq!(status.triggers[1].state, TriggerState::NotMet);
    assert_eq!(status.triggers[2].state, TriggerState::NotMet);
    assert_eq!(status.measured.effort_hours, Some(Dec3::from_int(40)));
    assert_eq!(status.measured.effort_limit_hours, EFFORT_LIMIT_HOURS);
    assert_eq!(
        status.measured.cold_check_wall_s,
        Some(Dec3::from_int(1200))
    );
    assert_eq!(status.measured.cold_check_wall_limit_s, COLD_WALL_LIMIT_S);
    assert_eq!(status.measured.cold_check_peak_rss_bytes, Some(9 * GIB));
    assert_eq!(
        status.measured.cold_check_peak_rss_limit_bytes,
        COLD_RSS_LIMIT_BYTES
    );
    assert_eq!(status.measured.cold_check_cores, Some(8));
    assert_eq!(status.measured.cold_check_cores_limit, COLD_CORES_LIMIT);
    assert_eq!(status.measured.breakage_max_28d, Some(2));
    assert_eq!(
        status.measured.breakage_max_allowed_28d,
        BREAKAGE_MAX_ALLOWED_DAYS
    );
}

#[test]
fn trigger1_effort() {
    let records = EvaluationRecords::with_frankensim_foundation();

    // 80 h with passed_on empty -> fired, trigger 1.
    let mut ledger80 = empty_ledger();
    ledger80.effort_clock = Some(EffortClock {
        started: "2026-11-24".to_owned(),
        entries: vec![
            EffortEntry {
                date: "2026-11-24".to_owned(),
                session: "S1".to_owned(),
                hours: Dec3::from_int(40),
                note: "week 1".to_owned(),
            },
            EffortEntry {
                date: "2026-12-01".to_owned(),
                session: "S2".to_owned(),
                hours: Dec3::from_int(40),
                note: "week 2".to_owned(),
            },
        ],
        passed_on: String::new(),
    });
    let st80 = evaluate(&ledger80, &records).expect("80 h evaluates");
    assert_eq!(st80.state, EvaluationState::Evaluated);
    assert!(st80.fired);
    assert_eq!(st80.triggers[0].id, "effort_clock");
    assert_eq!(st80.triggers[0].state, TriggerState::Met);
    assert_eq!(
        st80.triggers[0].measured,
        Some(TriggerValue::Dec(Dec3::from_int(80)))
    );
    assert_eq!(st80.triggers[0].limit, TriggerValue::Int(80));
    assert_eq!(st80.recommended, Recommendation::FallbackA);

    // 79.5 h parsed from TOML string -> not fired.
    let raw_toml = br#"
schema = "frob.kill-fsim-ledger/1"

[effort_clock]
started = "2026-11-24"
entries = [
  { date = "2026-11-24", session = "S1", hours = 40, note = "week 1" },
  { date = "2026-12-01", session = "S2", hours = "39.5", note = "week 2" },
]
passed_on = ""
"#;
    let ledger79_5 = KillFsimLedger::parse_bytes(raw_toml, "test-79.5.toml").expect("parse 79.5");
    let st79_5 = evaluate(&ledger79_5, &records).expect("79.5 h evaluates");
    assert!(!st79_5.fired);
    assert_eq!(st79_5.triggers[0].state, TriggerState::NotMet);
    assert_eq!(
        st79_5.measured.effort_hours,
        Some(Dec3::parse_str("79.5").unwrap())
    );
    assert_eq!(st79_5.recommended, Recommendation::None);
}

#[test]
fn trigger2_wall() {
    let mut records = EvaluationRecords::with_frankensim_foundation();
    let rec = gate_cold_record(
        "2026-12-10T12:00:00Z",
        3601.0,
        8 * GIB,
        4,
        false,
        AdmissionStatus::Fail,
    );
    let h = records.insert_admission(rec).expect("insert");
    let mut ledger = empty_ledger();
    ledger
        .cold_checks
        .push(cold_row_for(&h, Dec3::from_int(3601), 8 * GIB, 4));
    let st = evaluate(&ledger, &records).expect("3601s evaluates");
    assert!(st.fired);
    assert_eq!(st.triggers[1].id, "cold_check");
    assert_eq!(st.triggers[1].state, TriggerState::Met);
    assert_eq!(st.recommended, Recommendation::FallbackA);

    // Exact boundary 3600s does not fire.
    let mut records_ok = EvaluationRecords::with_frankensim_foundation();
    let rec_ok = gate_cold_record(
        "2026-12-10T12:00:00Z",
        3600.0,
        8 * GIB,
        4,
        false,
        AdmissionStatus::Pass,
    );
    let h_ok = records_ok.insert_admission(rec_ok).expect("insert");
    let mut ledger_ok = empty_ledger();
    ledger_ok
        .cold_checks
        .push(cold_row_for(&h_ok, Dec3::from_int(3600), 8 * GIB, 4));
    let st_ok = evaluate(&ledger_ok, &records_ok).expect("3600s evaluates");
    assert!(!st_ok.fired);
    assert_eq!(st_ok.triggers[1].state, TriggerState::NotMet);
}

#[test]
fn trigger2_memory() {
    let mut records = EvaluationRecords::with_frankensim_foundation();
    let over_rss = 16 * GIB + 1;
    let rec = gate_cold_record(
        "2026-12-10T12:00:00Z",
        1000.0,
        over_rss,
        4,
        false,
        AdmissionStatus::Fail,
    );
    let h = records.insert_admission(rec).expect("insert");
    let mut ledger = empty_ledger();
    ledger
        .cold_checks
        .push(cold_row_for(&h, Dec3::from_int(1000), over_rss, 4));
    let st = evaluate(&ledger, &records).expect("memory over envelope evaluates");
    assert!(st.fired);
    assert_eq!(st.triggers[1].state, TriggerState::Met);
    assert_eq!(st.measured.cold_check_peak_rss_bytes, Some(over_rss));
    assert_eq!(st.recommended, Recommendation::FallbackA);
}

#[test]
fn trigger2_cores() {
    let mut records = EvaluationRecords::with_frankensim_foundation();
    let rec = gate_cold_record(
        "2026-12-10T12:00:00Z",
        1000.0,
        8 * GIB,
        9,
        false,
        AdmissionStatus::Fail,
    );
    let h = records.insert_admission(rec).expect("insert");
    let mut ledger = empty_ledger();
    ledger
        .cold_checks
        .push(cold_row_for(&h, Dec3::from_int(1000), 8 * GIB, 9));
    let st = evaluate(&ledger, &records).expect("cores over envelope evaluates");
    assert!(st.fired);
    assert_eq!(st.triggers[1].state, TriggerState::Met);
    assert_eq!(st.measured.cold_check_cores, Some(9));
    assert_eq!(st.recommended, Recommendation::FallbackA);
}

#[test]
fn trigger2_superseded() {
    let mut records = EvaluationRecords::with_frankensim_foundation();
    let old_rec = gate_cold_record(
        "2026-12-10T12:00:00Z",
        3700.0,
        17 * GIB,
        9,
        false,
        AdmissionStatus::Fail,
    );
    let new_rec = gate_cold_record(
        "2026-12-20T12:00:00Z",
        1200.0,
        9 * GIB,
        8,
        false,
        AdmissionStatus::Pass,
    );
    let h_old = records.insert_admission(old_rec).expect("insert old");
    let h_new = records.insert_admission(new_rec).expect("insert new");

    let mut ledger = empty_ledger();
    ledger
        .cold_checks
        .push(cold_row_for(&h_old, Dec3::from_int(3700), 17 * GIB, 9));
    ledger
        .cold_checks
        .push(cold_row_for(&h_new, Dec3::from_int(1200), 9 * GIB, 8));

    let st = evaluate(&ledger, &records).expect("superseded cold check evaluates");
    assert!(
        !st.fired,
        "newer in-envelope record must supersede older over-envelope record"
    );
    assert_eq!(st.triggers[1].state, TriggerState::NotMet);
    assert_eq!(st.measured.cold_check_wall_s, Some(Dec3::from_int(1200)));
    assert_eq!(st.measured.cold_check_peak_rss_bytes, Some(9 * GIB));
    assert_eq!(st.measured.cold_check_cores, Some(8));
}

#[test]
fn trigger3_window() {
    // 5 distinct weekdays within 28 calendar days (2026-11-02..2026-11-23 is span 21 <= 27) -> fired.
    let mut records_fire = EvaluationRecords::with_frankensim_foundation();
    let mut ledger_fire = empty_ledger();
    for d in [
        "2026-11-02",
        "2026-11-03",
        "2026-11-09",
        "2026-11-16",
        "2026-11-23",
    ] {
        ledger_fire
            .breakage_days
            .push(add_classified_breakage(&mut records_fire, d, "build"));
    }
    let st_fire = evaluate(&ledger_fire, &records_fire).expect("5 in 28d evaluates");
    assert!(st_fire.fired);
    assert_eq!(st_fire.triggers[2].id, "breakage_share");
    assert_eq!(st_fire.triggers[2].state, TriggerState::Met);
    assert_eq!(st_fire.measured.breakage_max_28d, Some(5));
    assert_eq!(st_fire.recommended, Recommendation::FallbackA);

    // 5 distinct weekdays spaced 7 days apart: span of all 5 is 28 days (> 27), so every
    // 28-calendar-day window [d, d+27] holds at most 4 days (0.20, NOT above 0.20) -> not fired.
    let mut records_spread = EvaluationRecords::with_frankensim_foundation();
    let mut ledger_spread = empty_ledger();
    for d in [
        "2026-11-02",
        "2026-11-09",
        "2026-11-16",
        "2026-11-23",
        "2026-11-30",
    ] {
        ledger_spread
            .breakage_days
            .push(add_classified_breakage(&mut records_spread, d, "build"));
    }
    let st_spread = evaluate(&ledger_spread, &records_spread).expect("spread 5 evaluates");
    assert!(!st_spread.fired);
    assert_eq!(st_spread.triggers[2].state, TriggerState::NotMet);
    assert_eq!(st_spread.measured.breakage_max_28d, Some(4));

    // Exactly 4 breakage days inside one 28-day window -> not fired.
    let mut records_four = EvaluationRecords::with_frankensim_foundation();
    let mut ledger_four = empty_ledger();
    for d in ["2026-11-02", "2026-11-03", "2026-11-04", "2026-11-05"] {
        ledger_four
            .breakage_days
            .push(add_classified_breakage(&mut records_four, d, "api-change"));
    }
    let st_four = evaluate(&ledger_four, &records_four).expect("4 in 28d evaluates");
    assert!(!st_four.fired);
    assert_eq!(st_four.triggers[2].state, TriggerState::NotMet);
    assert_eq!(st_four.measured.breakage_max_28d, Some(4));
}

#[test]
fn trigger3_same_day_counts_once() {
    let mut records = EvaluationRecords::with_frankensim_foundation();
    let mut ledger = empty_ledger();
    // Three incidents on the same date count as 1 day.
    ledger
        .breakage_days
        .push(add_classified_breakage(&mut records, "2026-11-02", "build"));
    ledger.breakage_days.push(add_classified_breakage(
        &mut records,
        "2026-11-02",
        "admission-gate",
    ));
    ledger.breakage_days.push(add_classified_breakage(
        &mut records,
        "2026-11-02",
        "api-change",
    ));
    let st_single = evaluate(&ledger, &records).expect("3 same-day entries evaluate");
    assert!(!st_single.fired);
    assert_eq!(st_single.measured.breakage_max_28d, Some(1));

    // Add 3 more distinct weekdays inside 28 days: 6 incidents across 4 distinct days -> still not fired.
    for d in ["2026-11-03", "2026-11-04", "2026-11-05"] {
        ledger
            .breakage_days
            .push(add_classified_breakage(&mut records, d, "parity-gate"));
    }
    let st_four = evaluate(&ledger, &records).expect("6 incidents on 4 days evaluate");
    assert!(
        !st_four.fired,
        "three entries on one day plus three more days is 4 distinct breakage days, not 6"
    );
    assert_eq!(st_four.measured.breakage_max_28d, Some(4));
}

#[test]
fn trigger3_weekend_refused() {
    let mut records = EvaluationRecords::with_frankensim_foundation();
    let mut ledger_sat = empty_ledger();
    // 2026-11-07 is Saturday.
    assert!(!is_weekday(parse_iso_date("2026-11-07").unwrap()));
    ledger_sat
        .breakage_days
        .push(add_classified_breakage(&mut records, "2026-11-07", "build"));
    let err_sat = evaluate(&ledger_sat, &records).expect_err("Saturday must be refused");
    assert_eq!(err_sat.kind, "weekend-breakage-day");
    assert!(err_sat.entry.contains("2026-11-07"), "err={err_sat}");
    assert!(err_sat.message.contains("Saturday"), "err={err_sat}");

    // 2026-11-08 is Sunday.
    let mut ledger_sun = empty_ledger();
    ledger_sun
        .breakage_days
        .push(add_classified_breakage(&mut records, "2026-11-08", "build"));
    let err_sun = evaluate(&ledger_sun, &records).expect_err("Sunday must be refused");
    assert_eq!(err_sun.kind, "weekend-breakage-day");
    assert!(err_sun.message.contains("Sunday"), "err={err_sun}");
}

#[test]
fn breakage_without_classification_refused() {
    let mut records = EvaluationRecords::with_frankensim_foundation();
    records.known_commits.insert(COMMIT_A.to_owned());

    let make_row = |classified_by: String| BreakageDayRow {
        date: "2026-11-02".to_owned(),
        pin_from: PIN_A.to_owned(),
        pin_to: PIN_B.to_owned(),
        kind: "build".to_owned(),
        located: "frankensim".to_owned(),
        classified_by,
        evidence: COMMIT_A.to_owned(),
        cost_hours: Dec3::from_int(1),
    };

    // 1. Empty classified_by -> refused.
    let mut l1 = empty_ledger();
    l1.breakage_days.push(make_row(String::new()));
    let e1 = evaluate(&l1, &records).expect_err("missing classified_by refused");
    assert_eq!(e1.kind, "missing-classification");

    // 2. Missing report file -> refused.
    let mut l2 = empty_ledger();
    l2.breakage_days.push(make_row("0".repeat(64)));
    let e2 = evaluate(&l2, &records).expect_err("missing report file refused");
    assert_eq!(e2.kind, "missing-classification-report");

    // 3. Report file does not hash to its name -> refused.
    let wrong_name = "1".repeat(64);
    let (_, valid_bytes) = check_stack_report_json("fast-forward", true);
    records
        .check_stack_reports
        .insert(wrong_name.clone(), valid_bytes);
    let mut l3 = empty_ledger();
    l3.breakage_days.push(make_row(wrong_name));
    let e3 = evaluate(&l3, &records).expect_err("hash mismatch refused");
    assert_eq!(e3.kind, "classification-hash-mismatch");

    // 4. Not a frob.xtask.report/1 object -> refused.
    let wrong_schema_bytes = br#"{"check":"check-stack","facts":{"schema":"frob.check-stack/1","siblings":[]},"findings":[],"schema":"frob.other/1"}"#.to_vec();
    let wrong_schema_hash = hash_blob(&wrong_schema_bytes).to_hex();
    records
        .check_stack_reports
        .insert(wrong_schema_hash.clone(), wrong_schema_bytes);
    let mut l4 = empty_ledger();
    l4.breakage_days.push(make_row(wrong_schema_hash));
    let e4 = evaluate(&l4, &records).expect_err("wrong report schema refused");
    assert_eq!(e4.kind, "invalid-classification-report");

    // 5. Wrong check name (`check != "check-stack"`) -> refused.
    let wrong_check_bytes = br#"{"check":"check-deps","facts":{"schema":"frob.check-stack/1","siblings":[]},"findings":[],"schema":"frob.xtask.report/1"}"#.to_vec();
    let wrong_check_hash = hash_blob(&wrong_check_bytes).to_hex();
    records
        .check_stack_reports
        .insert(wrong_check_hash.clone(), wrong_check_bytes);
    let mut l5 = empty_ledger();
    l5.breakage_days.push(make_row(wrong_check_hash));
    let e5 = evaluate(&l5, &records).expect_err("non-check-stack report refused");
    assert_eq!(e5.kind, "invalid-classification-report");

    // 6. Report shows located sibling `on-pin` with no `stack.sibling` finding -> refused.
    let (on_pin_hash, on_pin_bytes) = check_stack_report_json("on-pin", false);
    records
        .check_stack_reports
        .insert(on_pin_hash.clone(), on_pin_bytes);
    let mut l6 = empty_ledger();
    l6.breakage_days.push(make_row(on_pin_hash));
    let e6 = evaluate(&l6, &records).expect_err("on-pin without finding refused");
    assert_eq!(e6.kind, "unclassified-attribution");

    // 7. Report with `stack.sibling` finding classifying FD-FSIM fast-forward -> accepted.
    let (ff_hash, ff_bytes) = check_stack_report_json("on-pin", true);
    records
        .check_stack_reports
        .insert(ff_hash.clone(), ff_bytes);
    let mut l7 = empty_ledger();
    l7.breakage_days.push(make_row(ff_hash));
    let st7 = evaluate(&l7, &records).expect("stack.sibling finding accepted");
    assert_eq!(st7.measured.breakage_max_28d, Some(1));

    // 8. Report with `facts.siblings` showing fast-forward even without finding -> accepted.
    let (sib_hash, sib_bytes) = check_stack_report_json("fast-forward", false);
    records
        .check_stack_reports
        .insert(sib_hash.clone(), sib_bytes);
    let mut l8 = empty_ledger();
    l8.breakage_days.push(make_row(sib_hash));
    let st8 = evaluate(&l8, &records).expect("non-on-pin sibling fact accepted");
    assert_eq!(st8.measured.breakage_max_28d, Some(1));
}

#[test]
fn recommends_b_only_when_a_failed() {
    let mut ledger = empty_ledger();
    ledger.effort_clock = Some(EffortClock {
        started: "2026-11-24".to_owned(),
        entries: vec![EffortEntry {
            date: "2026-12-01".to_owned(),
            session: "S1".to_owned(),
            hours: Dec3::from_int(80),
            note: "hit effort limit".to_owned(),
        }],
        passed_on: String::new(),
    });

    // Passing INT-FSIM-18 -> fallback-a.
    let mut rec_pass18 = EvaluationRecords::with_frankensim_foundation();
    let pass18 = make_admission(
        "INT-FSIM-18",
        AdmissionStatus::Pass,
        "2026-12-05T10:00:00Z",
        &[],
        &[],
        Vec::new(),
    );
    rec_pass18.insert_admission(pass18).expect("insert pass18");
    let st_a = evaluate(&ledger, &rec_pass18).expect("evaluate with passing 18");
    assert!(st_a.fired);
    assert_eq!(st_a.recommended, Recommendation::FallbackA);

    // Failing INT-FSIM-18 -> fallback-b.
    let mut rec_fail18 = EvaluationRecords::with_frankensim_foundation();
    let fail18 = make_admission(
        "INT-FSIM-18",
        AdmissionStatus::Fail,
        "2026-12-06T10:00:00Z",
        &[],
        &[],
        Vec::new(),
    );
    rec_fail18.insert_admission(fail18).expect("insert fail18");
    let st_b = evaluate(&ledger, &rec_fail18).expect("evaluate with failing 18");
    assert!(st_b.fired);
    assert_eq!(st_b.recommended, Recommendation::FallbackB);

    // Every available toolchain failing at pin -> fallback-b.
    let mut rec_all_tc_fail = EvaluationRecords::with_frankensim_foundation();
    rec_all_tc_fail.available_toolchains = vec![
        "nightly-2026-08-31".to_owned(),
        "nightly-2026-09-15".to_owned(),
    ];
    rec_all_tc_fail.frankensim_pin = Some(PIN_A.to_owned());
    for tc in ["nightly-2026-08-31", "nightly-2026-09-15"] {
        let mut fail_tc = make_admission(
            "INT-FSIM-01",
            AdmissionStatus::Fail,
            "2026-12-06T10:00:00Z",
            &["fs-ga"],
            &[],
            Vec::new(),
        );
        fail_tc.toolchain = tc.to_owned();
        rec_all_tc_fail
            .insert_admission(fail_tc)
            .expect("insert fail tc");
    }
    let st_tc = evaluate(&ledger, &rec_all_tc_fail).expect("evaluate all toolchains fail");
    assert!(st_tc.fired);
    assert_eq!(st_tc.recommended, Recommendation::FallbackB);
}

#[test]
fn evaluation_not_run_when_empty() {
    let records = EvaluationRecords::with_frankensim_foundation();
    let ledger = KillFsimLedger::parse_bytes(
        b"schema = \"frob.kill-fsim-ledger/1\"\n",
        "empty-ledger.toml",
    )
    .expect("empty ledger parses");
    let st = evaluate(&ledger, &records).expect("empty ledger evaluates");
    assert_eq!(st.state, EvaluationState::NotRun);
    assert!(!st.fired);
    assert_eq!(st.recommended, Recommendation::None);
    for t in &st.triggers {
        assert_eq!(t.state, TriggerState::NoData, "trigger {}", t.id);
        assert_eq!(t.measured, None, "trigger {}", t.id);
    }

    // Effort clock alone -> evaluated, while triggers 2 and 3 remain no-data (never "0% breakage").
    let mut effort_only = empty_ledger();
    effort_only.effort_clock = Some(EffortClock {
        started: "2026-11-24".to_owned(),
        entries: vec![EffortEntry {
            date: "2026-11-24".to_owned(),
            session: "S1".to_owned(),
            hours: Dec3::from_int(5),
            note: "started".to_owned(),
        }],
        passed_on: String::new(),
    });
    let st2 = evaluate(&effort_only, &records).expect("effort-only ledger evaluates");
    assert_eq!(st2.state, EvaluationState::Evaluated);
    assert!(!st2.fired);
    assert_eq!(st2.triggers[0].state, TriggerState::NotMet);
    assert_eq!(st2.triggers[1].state, TriggerState::NoData);
    assert_eq!(st2.triggers[2].state, TriggerState::NoData);
    assert_eq!(st2.measured.breakage_max_28d, None);
}

#[test]
fn cold_check_rows_only_for_cold_records() {
    let mut records = EvaluationRecords::with_frankensim_foundation();
    // 1. Gate's own cold-check record (measures cold_check_s).
    let gate_rec = gate_cold_record(
        "2026-12-20T10:00:00Z",
        1200.0,
        9 * GIB,
        8,
        false,
        AdmissionStatus::Pass,
    );
    let h_gate = records.insert_admission(gate_rec).expect("insert gate");

    // 2. Bedrock record under INT-FSIM-01 (no cold_check_s).
    let bedrock_rec = make_admission(
        "INT-FSIM-01",
        AdmissionStatus::Pass,
        "2026-12-20T11:00:00Z",
        &["fs-ga", "fs-math", "fs-rand"],
        &[],
        Vec::new(),
    );
    let h_bedrock = records
        .insert_admission(bedrock_rec)
        .expect("insert bedrock");

    // 3. First-use record under INT-FSIM-01 (no cold_check_s).
    let first_use_rec = make_admission(
        "INT-FSIM-01",
        AdmissionStatus::Pass,
        "2026-12-20T12:00:00Z",
        &[],
        &["spectral"],
        Vec::new(),
    );
    let h_first_use = records
        .insert_admission(first_use_rec)
        .expect("insert first-use");

    // Missing the gate's cold_check row -> refused.
    let missing_ledger = empty_ledger();
    let e_miss = evaluate(&missing_ledger, &records).expect_err("missing cold row refused");
    assert_eq!(e_miss.kind, "missing-cold-check-row");

    // Row for gate's own cold-check record only -> accepted.
    let mut good = empty_ledger();
    good.cold_checks
        .push(cold_row_for(&h_gate, Dec3::from_int(1200), 9 * GIB, 8));
    evaluate(&good, &records).expect("gate cold row only accepted");

    // Row citing the bedrock record -> refused.
    let mut with_bedrock = good.clone();
    with_bedrock
        .cold_checks
        .push(cold_row_for(&h_bedrock, Dec3::from_int(50), GIB, 1));
    let e_bed = evaluate(&with_bedrock, &records).expect_err("bedrock row refused");
    assert_eq!(e_bed.kind, "non-cold-check-record");

    // Row citing the first-use record -> refused.
    let mut with_first_use = good;
    with_first_use
        .cold_checks
        .push(cold_row_for(&h_first_use, Dec3::from_int(50), GIB, 1));
    let e_first = evaluate(&with_first_use, &records).expect_err("first-use row refused");
    assert_eq!(e_first.kind, "non-cold-check-record");
}

#[test]
fn passed_on_needs_both_halves() {
    let mut records = EvaluationRecords::with_frankensim_foundation();
    // Cold-only passing record (no g1_fd_digest).
    let cold_only = gate_cold_record(
        "2026-12-20T10:00:00Z",
        1000.0,
        9 * GIB,
        4,
        false,
        AdmissionStatus::Pass,
    );
    let h_cold = records.insert_admission(cold_only).expect("insert cold");
    // Passing bedrock record under INT-FSIM-01.
    let bedrock = make_admission(
        "INT-FSIM-01",
        AdmissionStatus::Pass,
        "2026-12-20T11:00:00Z",
        &["fs-ga", "fs-math", "fs-rand"],
        &[],
        Vec::new(),
    );
    records.insert_admission(bedrock).expect("insert bedrock");

    let mut ledger = empty_ledger();
    ledger.effort_clock = Some(EffortClock {
        started: "2026-11-24".to_owned(),
        entries: vec![EffortEntry {
            date: "2026-11-24".to_owned(),
            session: "S1".to_owned(),
            hours: Dec3::from_int(4),
            note: "BD-006".to_owned(),
        }],
        passed_on: String::new(),
    });
    ledger
        .cold_checks
        .push(cold_row_for(&h_cold, Dec3::from_int(1000), 9 * GIB, 4));
    evaluate(&ledger, &records).expect("empty passed_on valid without both halves");

    // Setting passed_on without a both-halves record -> refused.
    let mut bad_passed = ledger.clone();
    bad_passed.effort_clock.as_mut().unwrap().passed_on = "2026-12-20".to_owned();
    let e_no_both = evaluate(&bad_passed, &records).expect_err("passed_on without both refused");
    assert_eq!(e_no_both.kind, "passed-on-without-both-halves");

    // Add passing record holding BOTH cold_check_s and g1_fd_digest on 2026-12-21.
    let both = gate_cold_record(
        "2026-12-21T09:00:00Z",
        950.0,
        8 * GIB,
        4,
        true,
        AdmissionStatus::Pass,
    );
    let h_both = records.insert_admission(both).expect("insert both");
    ledger
        .cold_checks
        .push(cold_row_for(&h_both, Dec3::from_int(950), 8 * GIB, 4));

    // Empty passed_on now refused.
    let e_missing = evaluate(&ledger, &records).expect_err("empty passed_on now refused");
    assert_eq!(e_missing.kind, "passed-on-missing");

    // Wrong date refused.
    let mut wrong_date = ledger.clone();
    wrong_date.effort_clock.as_mut().unwrap().passed_on = "2026-12-20".to_owned();
    let e_wrong = evaluate(&wrong_date, &records).expect_err("wrong passed_on date refused");
    assert_eq!(e_wrong.kind, "passed-on-mismatch");

    // Exact date accepted.
    let mut exact = ledger;
    exact.effort_clock.as_mut().unwrap().passed_on = "2026-12-21".to_owned();
    let st = evaluate(&exact, &records).expect("exact passed_on date accepted");
    assert_eq!(st.measured.effort_passed_on, "2026-12-21");
}

#[test]
fn example_prints_evaluation() {
    let dir = scratch_dir("example");
    let ledger_dir = dir.join("docs/delivery/kill-fsim");
    let cs_dir = ledger_dir.join("check-stack");
    let adm_dir = dir.join("receipts/admissions/INT-FSIM-01");
    fs::create_dir_all(&cs_dir).expect("mkdir check-stack");
    fs::create_dir_all(&adm_dir).expect("mkdir admissions");

    fs::write(
        dir.join("franken-stack.lock"),
        format!(
            "toolchain = \"nightly-2026-08-31\"\n\n[[foundation]]\nid = \"FD-FSIM\"\nname = \"frankensim\"\ngit_rev = \"{PIN_A}\"\n"
        ),
    )
    .expect("write lock");

    let rec = gate_cold_record(
        "2026-12-20T10:00:00Z",
        1200.0,
        9 * GIB,
        8,
        false,
        AdmissionStatus::Pass,
    );
    let rec_canon = rec.to_canonical_bytes().expect("canon admission");
    let rec_hash = hash_blob(rec_canon.as_bytes()).to_hex();
    fs::write(
        adm_dir.join(format!("{rec_hash}.json")),
        rec_canon.as_bytes(),
    )
    .expect("write admission");

    let (cs_hash, cs_bytes) = check_stack_report_json("fast-forward", true);
    fs::write(cs_dir.join(format!("{cs_hash}.json")), &cs_bytes).expect("write cs report");

    let ledger_path = ledger_dir.join("ledger.toml");
    let ledger_toml = format!(
        r#"schema = "frob.kill-fsim-ledger/1"

[effort_clock]
started = "2026-11-24"
entries = [
  {{ date = "2026-11-24", session = "S1", hours = 10, note = "init" }},
]
passed_on = ""

[[cold_check]]
record = "{rec_hash}"
wall_s = 1200
peak_rss_bytes = {rss}
cores = 8
host = "m5-ultra"

[[breakage_day]]
date = "2026-12-01"
pin_from = "{PIN_A}"
pin_to = "{PIN_B}"
kind = "build"
located = "frankensim"
classified_by = "{cs_hash}"
evidence = "{rec_hash}"
cost_hours = 2
"#,
        rss = 9 * GIB
    );
    fs::write(&ledger_path, &ledger_toml).expect("write ledger");

    let args = vec![
        "evaluate".to_owned(),
        "--ledger".to_owned(),
        ledger_path.display().to_string(),
        "--root".to_owned(),
        dir.display().to_string(),
    ];
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    run_cli(&args, &mut stdout, &mut stderr).expect("run_cli succeeds on valid ledger");
    assert!(
        stderr.is_empty(),
        "unexpected stderr: {}",
        String::from_utf8_lossy(&stderr)
    );

    let out_str = String::from_utf8(stdout).expect("utf-8 stdout");
    let lines: Vec<&str> = out_str.lines().collect();
    assert_eq!(lines.len(), 2, "expected JSON line + evaluation hash line");

    let parsed_ledger = KillFsimLedger::load(&ledger_path).expect("load ledger");
    let loaded_records =
        EvaluationRecords::load_from_repo(&dir, Some(cs_dir)).expect("load records");
    let expected_status = evaluate(&parsed_ledger, &loaded_records).expect("evaluate");
    let expected_canon = expected_status.to_canonical_bytes().expect("canon");
    let expected_hash = hash_blob(expected_canon.as_bytes()).to_hex();
    assert_eq!(lines[0], expected_canon.as_str());
    assert_eq!(lines[1], format!("evaluation: {expected_hash}"));

    // Saturday breakage day -> non-zero exit naming the entry.
    let bad_path = ledger_dir.join("bad_saturday.toml");
    let bad_toml = ledger_toml.replace("2026-12-01", "2026-11-07");
    fs::write(&bad_path, bad_toml).expect("write bad ledger");
    let bad_args = vec![
        "evaluate".to_owned(),
        "--ledger".to_owned(),
        bad_path.display().to_string(),
        "--root".to_owned(),
        dir.display().to_string(),
    ];
    let mut bad_out = Vec::new();
    let mut bad_err = Vec::new();
    let code = run_cli(&bad_args, &mut bad_out, &mut bad_err)
        .expect_err("Saturday ledger must exit non-zero");
    assert_ne!(code, 0);
    let err_str = String::from_utf8_lossy(&bad_err);
    assert!(
        err_str.contains("breakage_day[0]") && err_str.contains("2026-11-07"),
        "stderr must name the offending entry, got: {err_str}"
    );
}

#[test]
fn window_max_is_translation_invariant() {
    let patterns: &[&[&str]] = &[
        &["2026-11-02"],
        &[
            "2026-11-02",
            "2026-11-03",
            "2026-11-09",
            "2026-11-16",
            "2026-11-23",
        ],
        &[
            "2026-11-02",
            "2026-11-09",
            "2026-11-16",
            "2026-11-23",
            "2026-11-30",
        ],
        &[
            "2026-02-23",
            "2026-02-25",
            "2026-03-02",
            "2026-03-20",
            "2026-03-23",
            "2026-03-25",
        ],
        &[
            "2028-02-25",
            "2028-02-28",
            "2028-02-29",
            "2028-03-01",
            "2028-03-24",
        ],
    ];
    let shifts: &[i32] = &[-700, -364, -28, -7, 0, 7, 14, 28, 364, 700];

    for pattern in patterns {
        let base_days: Vec<i32> = pattern
            .iter()
            .map(|d| {
                let day = parse_iso_date(d).expect("valid date");
                assert!(is_weekday(day), "{d} must be a weekday");
                assert_eq!(format_iso_date(day), *d);
                day
            })
            .collect();
        let base_max = max_days_in_28d_window(&base_days);
        for &shift in shifts {
            let shifted: Vec<i32> = base_days
                .iter()
                .map(|&d| {
                    let s = d + shift;
                    assert!(
                        is_weekday(s),
                        "multiple-of-7 shift preserves weekday for {}",
                        format_iso_date(s)
                    );
                    s
                })
                .collect();
            assert_eq!(
                max_days_in_28d_window(&shifted),
                base_max,
                "shift {shift} changed max window count for pattern {pattern:?}"
            );
        }
    }
}

#[test]
fn real_ledger_validates_and_evaluates_cleanly() {
    let root = workspace_root();
    let gates_path = root.join("registries/gates.toml");
    let gates_before = fs::read(&gates_path).expect("read registries/gates.toml");

    let ledger_path = root.join("docs/delivery/kill-fsim/ledger.toml");
    let ledger = KillFsimLedger::load(&ledger_path).expect("load real ledger");
    assert_eq!(ledger.schema, LEDGER_SCHEMA);
    let clock = ledger
        .effort_clock
        .as_ref()
        .expect("real ledger has effort_clock");
    assert_eq!(clock.started, "2026-11-24");
    assert!(
        ledger
            .cold_checks
            .iter()
            .any(|r| r.record == "62f6b8c686d23917b4d6289e8b3358c897f97ca8df9492927f572ecf0a49a505"),
        "real ledger must include the INT-FSIM-01 cold-check admission record 62f6b8c6"
    );

    let records = EvaluationRecords::load_from_repo(&root, None).expect("load real records");
    let st1 = evaluate(&ledger, &records).expect("real ledger evaluates");
    let st2 = evaluate(&ledger, &records).expect("second evaluate");
    assert_eq!(st1, st2);
    assert_eq!(
        st1.to_canonical_bytes().unwrap().as_bytes(),
        st2.to_canonical_bytes().unwrap().as_bytes()
    );
    assert_eq!(st1.state, EvaluationState::Evaluated);
    assert_ne!(st1.triggers[0].state, TriggerState::NoData);
    assert_ne!(st1.triggers[1].state, TriggerState::NoData);

    // CLI wrapper produces the exact same bytes + hash and leaves registries/gates.toml untouched.
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    run_cli(
        &[
            "evaluate".to_owned(),
            "--root".to_owned(),
            root.display().to_string(),
        ],
        &mut stdout,
        &mut stderr,
    )
    .expect("run_cli on real repo succeeds");
    assert!(stderr.is_empty());
    let text = String::from_utf8(stdout).expect("utf-8");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0], st1.to_canonical_bytes().unwrap().as_str());
    assert_eq!(
        lines[1],
        format!("evaluation: {}", st1.evaluation_hash().unwrap())
    );

    let gates_after = fs::read(&gates_path).expect("re-read registries/gates.toml");
    assert_eq!(
        gates_before, gates_after,
        "KILL-FSIM evaluation must leave registries/gates.toml byte-identical"
    );
}
