//! Integration and lint suite for performance-program pre-registered hypotheses and
//! referee/CPU coverage arithmetic (`N36p1-02`, §36.9, §16.11, KA-821, CX-383).
//!
//! Run as: `cargo test -p frob-conformance --test hypotheses_perf`.
//! Never deletes files or directories (AGENTS.md rule 6).

#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;

use frob_conformance::perf::coverage::{
    CoverageRecord, DeviceRate, FINDING_COVERAGE_CLAIM_EXCEEDS_CAPACITY,
    FULL_REFEREE_COVERAGE_CLAIM_FIXTURE, check_claim, format_decimal, parse_exact_rational,
    shadow_share_cpu, share,
};
use frob_conformance::perf::hypotheses::{
    EXPECTED_ENTRY_IDS, HypothesisOutcome, INCUMBENT_TRACE_FIXTURE_PATH, IncumbentTrace,
    MeasurementRecord, PERF_HYPOTHESES_PATH, PERF_HYPOTHESES_SCHEMA, PERF_HYPOTHESES_SCHEMA_PATH,
    PerfHypothesisRegister, RULE_OUTCOME_REWRITTEN, RULE_PREDICTION_EDITED,
    RULE_RECORDED_WITH_PREDICTION, RULE_REGISTERED_AFTER_MEASUREMENT, lint_against_base,
    lint_ledger_order, lint_register,
};
use frob_core::json::{self, Limits};
use frob_core::perf::units::{
    Decimation, ExactRational, Inclusion, Rate, Rational, Settings, StepCounts, StepScope,
};

fn repo_root() -> PathBuf {
    frob_core::testkit::registry::root().expect("locate repo root")
}

#[test]
fn live_register_has_six_unmeasured_entries_and_passes_lint() {
    let root = repo_root();
    let reg = PerfHypothesisRegister::load(&root.join(PERF_HYPOTHESES_PATH))
        .expect("load live perf.toml");
    assert_eq!(reg.schema, PERF_HYPOTHESES_SCHEMA);
    assert_eq!(reg.entries.len(), 6);

    let ids: Vec<&str> = reg.entries.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, EXPECTED_ENTRY_IDS);

    for entry in &reg.entries {
        assert_eq!(
            entry.outcome,
            HypothesisOutcome::Unmeasured,
            "{} must be unmeasured at registration",
            entry.id
        );
        assert!(
            entry.measured.is_empty(),
            "{} must have empty measured field",
            entry.id
        );
        assert_eq!(entry.evidence_class, "Estimated");
        assert!(entry.registered_at.seq >= 1);
    }

    // Distinct from N00-10 ten-fold verdict register: all IDs start with H-TIME- or H-COV-.
    for entry in &reg.entries {
        assert!(
            entry.id.starts_with("H-TIME-") || entry.id.starts_with("H-COV-"),
            "perf hypothesis ID `{}` must use H-TIME- or H-COV- prefix",
            entry.id
        );
    }

    let findings = lint_register(&reg);
    assert!(
        findings.is_empty(),
        "live perf.toml must pass lint rule 1, got: {findings:?}"
    );
    let base_findings = lint_against_base(&reg, &reg);
    assert!(
        base_findings.is_empty(),
        "live perf.toml vs itself must pass lint rule 2, got: {base_findings:?}"
    );

    // Every settling bead is N21a-27 or BD-214, and all registered_at positions strictly precede
    // any future M2 measurement position (e.g., seq 100).
    let future_measurements = vec![
        MeasurementRecord {
            bead: "N21a-27".to_owned(),
            ledger_seq: 100,
            label: "M2 step profile".to_owned(),
        },
        MeasurementRecord {
            bead: "BD-214".to_owned(),
            ledger_seq: 100,
            label: "shadow referee measurement".to_owned(),
        },
    ];
    let order_findings = lint_ledger_order(&reg, &future_measurements);
    assert!(
        order_findings.is_empty(),
        "pre-registered entries must precede M2 measurements, got: {order_findings:?}"
    );

    // Canonical D0 JSON report serializes cleanly and deterministically.
    let rep1 = reg
        .report_canonical_json(&findings)
        .expect("canonical json");
    let rep2 = reg
        .report_canonical_json(&findings)
        .expect("canonical json");
    assert_eq!(rep1.as_bytes(), rep2.as_bytes());
    let admitted = json::admit(rep1.as_bytes(), &Limits::default()).expect("valid JSON");
    assert_eq!(
        admitted
            .value()
            .get("entry_count")
            .and_then(|v| v.as_int53().ok()),
        Some(6)
    );
    assert_eq!(
        admitted.value().get("ok").and_then(|v| v.as_bool()),
        Some(true)
    );
}

#[test]
fn hand_written_schema_exists_and_is_draft_2020_12() {
    let bytes = fs::read(repo_root().join(PERF_HYPOTHESES_SCHEMA_PATH)).expect("read schema file");
    let admitted = json::admit(&bytes, &Limits::default()).expect("schema is valid JSON");
    let root = admitted.value();
    assert_eq!(
        root.get("$schema").and_then(|v| v.as_str()),
        Some("https://json-schema.org/draft/2020-12/schema")
    );
    assert_eq!(
        root.get("properties")
            .and_then(|p| p.get("schema"))
            .and_then(|s| s.get("const"))
            .and_then(|v| v.as_str()),
        Some(PERF_HYPOTHESES_SCHEMA)
    );
}

#[test]
fn cx383_planted_fixture_full_referee_coverage_claim_rejected() {
    let bytes = fs::read(repo_root().join(FULL_REFEREE_COVERAGE_CLAIM_FIXTURE))
        .expect("read full-referee-coverage-claim.json");
    let record = CoverageRecord::from_json_bytes(&bytes).expect("parse CX-383 fixture");
    assert_eq!(record.cores, 24);
    assert_eq!(record.rho, ExactRational::from_u64(1));
    assert_eq!(record.claimed_share, ExactRational::from_u64(1));

    let finding = check_claim(&record)
        .expect("valid inputs")
        .expect_err("CX-383 fixture claiming 1.0 coverage must be rejected");
    assert_eq!(finding.rule, FINDING_COVERAGE_CLAIM_EXCEEDS_CAPACITY);
    assert_eq!(
        finding.capacity_share,
        ExactRational::new(3, 425).expect("3/425")
    );
    assert!(finding.detail.contains("1"));
    assert!(finding.detail.contains("3/425"));

    // Accepting a valid claim <= 3/425 on the same inputs proves non-trivial discrimination.
    let modest = CoverageRecord {
        claimed_share: parse_exact_rational("claimed_share", "0.007").expect("0.007"),
        ..record
    };
    let verdict = check_claim(&modest)
        .expect("valid inputs")
        .expect("0.007 <= 3/425 must pass");
    assert_eq!(
        verdict.device_world_seconds_per_s,
        ExactRational::from_u64(3_400)
    );
    assert_eq!(
        verdict.referee_world_seconds_per_s,
        ExactRational::from_u64(24)
    );
}

#[test]
fn rate_without_decimation_is_refused_by_unit_adapter() {
    let h = Rational::new(1, 500).expect("2ms");
    let d = Decimation::integer(10).expect("d=10");
    let settings = Settings::Matched {
        h,
        d,
        newton_iterations: 4,
    };
    let counts = StepCounts::from_total(100, 0, 0).expect("counts");
    let rt_rate = Rate::real_time_multiple(
        StepScope::PhysicsOnly,
        Inclusion::physics_only(),
        settings,
        counts,
        1.0,
    )
    .expect("valid real-time-multiple rate");
    assert!(rt_rate.decimation().is_none());
    let err =
        DeviceRate::from_unit_rate(&rt_rate).expect_err("rate without decimation must be refused");
    assert!(
        err.to_string().contains("decimation"),
        "error must explain missing decimation: {err}"
    );
}

#[test]
fn ka821_all_exact_figures_and_mismatched_h_refusal() {
    let h_2ms = Rational::new(1, 500).expect("2ms");
    let h_4ms = Rational::new(1, 250).expect("4ms");
    let dec = Decimation::integer(10).expect("d=10");

    let hum = DeviceRate::from_world_steps_u64(1_700_000, dec, h_2ms).expect("H");
    let quad = DeviceRate::from_world_steps_u64(2_000_000, dec, h_2ms).expect("Q");
    let cpu = DeviceRate::from_world_steps_u64(275_000, dec, h_2ms).expect("CPU");
    let cpu_wrong_h = DeviceRate::from_world_steps_u64(275_000, dec, h_4ms).expect("CPU 4ms");

    assert_eq!(
        hum.world_seconds_per_second().expect("H ws/s"),
        ExactRational::from_u64(3_400)
    );
    assert_eq!(
        cpu.world_seconds_per_second().expect("CPU ws/s"),
        ExactRational::from_u64(550)
    );

    let rho_02 = parse_exact_rational("rho", "0.2").expect("0.2");
    let rho_10 = parse_exact_rational("rho", "1.0").expect("1.0");
    assert_eq!(
        format_decimal(share(24, rho_02, hum).expect("H 0.2"), 5),
        "0.00141"
    );
    assert_eq!(
        format_decimal(share(24, rho_10, hum).expect("H 1.0"), 5),
        "0.00706"
    );
    assert_eq!(
        format_decimal(share(24, rho_02, quad).expect("Q 0.2"), 4),
        "0.0012"
    );
    assert_eq!(
        format_decimal(share(24, rho_10, quad).expect("Q 1.0"), 3),
        "0.006"
    );
    assert_eq!(
        format_decimal(shadow_share_cpu(cpu, hum).expect("CPU shadow"), 3),
        "0.162"
    );

    let err =
        shadow_share_cpu(cpu_wrong_h, hum).expect_err("mismatched step size h must be refused");
    assert!(err.to_string().contains("matching step size h"));
}

#[test]
fn lint_rules_reject_late_registration_edit_double_settle_and_recorded_with_prediction() {
    let raw = fs::read_to_string(repo_root().join(PERF_HYPOTHESES_PATH)).expect("read perf.toml");
    let base = PerfHypothesisRegister::parse_str(&raw).expect("parse base");

    // 1. Late registration (seq 120 vs measurement at 100 -> rejected; seq 80 -> accepted).
    let measurements = vec![MeasurementRecord {
        bead: "N21a-27".to_owned(),
        ledger_seq: 100,
        label: "M2 profile".to_owned(),
    }];
    let mut late = base.clone();
    late.entries[0].registered_at.seq = 120;
    let f_late = lint_ledger_order(&late, &measurements);
    assert!(f_late.iter().any(|f| {
        f.rule == RULE_REGISTERED_AFTER_MEASUREMENT
            && f.entry_id == "H-TIME-1"
            && f.detail.contains("120")
            && f.detail.contains("100")
    }));

    let mut early = base.clone();
    early.entries[0].registered_at.seq = 80;
    assert!(lint_ledger_order(&early, &measurements).is_empty());

    // 2. Edited prediction against merge base.
    let widened_raw = raw.replacen("low = \"0.40\"", "low = \"0.35\"", 1);
    let widened = PerfHypothesisRegister::parse_str(&widened_raw).expect("parse widened");
    let f_edit = lint_against_base(&base, &widened);
    assert!(
        f_edit
            .iter()
            .any(|f| f.rule == RULE_PREDICTION_EDITED && f.entry_id == "H-TIME-1")
    );

    // 3. Settling once is valid; rewriting an already-settled outcome is rejected.
    let mut settled = base.clone();
    settled.entries[0].outcome = HypothesisOutcome::Confirmed;
    settled.entries[0].measured = "0.49".to_owned();
    assert!(lint_register(&settled).is_empty());
    assert!(lint_against_base(&base, &settled).is_empty());

    let mut rewritten = settled.clone();
    rewritten.entries[0].outcome = HypothesisOutcome::Refuted;
    rewritten.entries[0].measured = "0.65".to_owned();
    let f_rewrite = lint_against_base(&settled, &rewritten);
    assert!(
        f_rewrite
            .iter()
            .any(|f| f.rule == RULE_OUTCOME_REWRITTEN && f.entry_id == "H-TIME-1")
    );

    // 4. `recorded` allowed only for entries with `predicted = none` (H-TIME-4, not H-TIME-1).
    let mut h4_recorded = base.clone();
    h4_recorded.entries[3].outcome = HypothesisOutcome::Recorded;
    h4_recorded.entries[3].measured = "0.29".to_owned();
    assert!(lint_register(&h4_recorded).is_empty());

    let mut h1_recorded = base;
    h1_recorded.entries[0].outcome = HypothesisOutcome::Recorded;
    h1_recorded.entries[0].measured = "0.47".to_owned();
    let f_rec = lint_register(&h1_recorded);
    assert!(
        f_rec
            .iter()
            .any(|f| f.rule == RULE_RECORDED_WITH_PREDICTION && f.entry_id == "H-TIME-1")
    );
}

#[test]
fn incumbent_trace_context_fixture_matches_plan_figures() {
    let trace = IncumbentTrace::load(&repo_root().join(INCUMBENT_TRACE_FIXTURE_PATH))
        .expect("load incumbent-trace.json");
    assert_eq!(trace.total_ns, 262);
    assert_eq!(trace.manipulation_total_ns, 513);
    assert_eq!(
        trace.manipulation_solve_share,
        ExactRational::new(11, 25).expect("0.44")
    );
    assert_eq!(
        trace.manipulation_collision_share,
        ExactRational::new(8, 25).expect("0.32")
    );
    let printed: Vec<u64> = trace.stages.iter().map(|s| s.printed_ns).collect();
    assert_eq!(printed, vec![123, 39, 52, 10, 10]);
    let rounded: Vec<&str> = trace
        .stages
        .iter()
        .map(|s| s.rounded_ns_1dp.as_str())
        .collect();
    assert_eq!(rounded, vec!["123.1", "39.3", "52.4", "10.5", "10.5"]);
    assert_eq!(
        trace.unattributed_share,
        ExactRational::new(1, 10).expect("10%")
    );
}
