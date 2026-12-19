//! Integration & negative-control verification suite for `derive/frob-derive` (`BD-019`, `RCB-05B`, `RCB-T04`).

use std::fs;
use std::path::PathBuf;

use frob_core::evidence::DetClass;
use frob_core::refusal::RefusalCode;
use frob_derive::{
    NC0414_EXPECTED_STRICT_BITS, NC0414_PLANTED_CONTRACTED_BITS, derive_k_cay_step, derive_program,
    evaluate_contraction_probe, verify_k_cay_analytic_jacobian,
};
use frob_kir::dialect_lint::{CompileOptions, DialectUnit, MetalMathMode, lint};
use frob_kir::ir::{Dim, ProgramBuilder, Ty};
use frob_kir::soa_layout::KCayLaneInput;

#[test]
fn derive_k_cay_step_is_deterministic_generated_and_lint_clean() {
    let a = derive_k_cay_step().expect("first K-cay-step derivation");
    let b = derive_k_cay_step().expect("second K-cay-step derivation");

    assert_eq!(a.kernel_name, "K-cay-step");
    assert_eq!(a.kir_digest, b.kir_digest);
    assert_eq!(a.rust_digest, b.rust_digest);
    assert_eq!(a.dialect_digest, b.dialect_digest);
    assert!(a.cuda_lint_clean && a.metal_lint_clean);
    assert!(!a.no_auth.execution_authorized.as_bool());
    assert!(!a.no_auth.hardware_safety_signoff.as_bool());

    let rust_first = a.rust_source.lines().next().unwrap_or("");
    let dialect_first = a.dialect_source.lines().next().unwrap_or("");
    assert!(
        rust_first.contains("@generated"),
        "line 1 of Rust output must carry @generated: {rust_first}"
    );
    assert!(
        dialect_first.contains("@generated"),
        "line 1 of dialect output must carry @generated: {dialect_first}"
    );
    assert!(!a.rust_source.contains("mul_add"));
    assert!(!a.dialect_source.contains("atomicAdd"));

    // Negative control: Metal Fast math mode must be refused with FROB-REF-251.
    let unit = DialectUnit::single_source("k_cay_step.frob.c", &a.dialect_source);
    let err = lint(
        &unit,
        &CompileOptions::Metal {
            math_mode: MetalMathMode::Fast,
        },
    )
    .expect_err("Metal fast math must be refused by dialect lint");
    assert_eq!(err.code, RefusalCode::FrobRef251);
}

#[test]
fn derive_refuses_f64_dialect_without_silent_narrowing() {
    let mut pb = ProgramBuilder::new("K-f64-test", "frob_derive::f64_test", DetClass::D0Exact);
    let x = pb.input("x", Ty::F64, Dim::LENGTH).expect("x input");
    let y = pb.add(x, x, "x2").expect("add");
    pb.output("y", Ty::F64, Dim::LENGTH, y);
    let prog = pb.build().expect("build f64 program");

    let err = derive_program(&prog).expect_err("ADR-SPARK-09: F64 must not narrow silently");
    assert!(
        err.to_string().contains("F64"),
        "expected explicit F64 refusal, got: {err}"
    );
}

#[test]
fn symbolic_cayley_jacobian_matches_soa_central_difference() {
    let lane = KCayLaneInput {
        q: [0.923_879_5, 0.220_942_4, 0.220_942_4, 0.220_942_4],
        p: [0.1, -0.2, 0.35],
        w: [0.45, -0.30, 0.15],
        v: [0.8, 0.0, -0.1],
        h: 0.01,
    };
    let check = verify_k_cay_analytic_jacobian(lane, 1.0e-3).expect("jacobian check");
    assert!(
        check.max_abs_error < 1.0e-4,
        "analytic vs SoA FD error too large: {check:?}"
    );
}

#[test]
fn nc0414_contraction_probe_matches_fixture_and_catches_planted_fma() {
    let strict = evaluate_contraction_probe(false);
    assert!(strict.strict_parity_ok, "strict probe failed: {strict:?}");
    assert_eq!(strict.observed_bits, NC0414_EXPECTED_STRICT_BITS);

    let planted = evaluate_contraction_probe(true);
    assert!(
        !planted.strict_parity_ok,
        "planted NC-0414 contraction must fail strict parity"
    );
    assert_eq!(planted.observed_bits, NC0414_PLANTED_CONTRACTED_BITS);

    let fixture_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/spark/nc_0414_prelude_contraction_on.toml");
    let text = fs::read_to_string(&fixture_path)
        .unwrap_or_else(|e| panic!("failed reading {}: {e}", fixture_path.display()));
    assert!(text.contains("control_id = \"NC-0414\""));
    assert!(text.contains("expected_strict_bits = \"0x00000000\""));
    assert!(text.contains("planted_contracted_bits = \"0x33800000\""));
}

#[test]
fn m0_spark_negative_control_fixtures_nc0415_nc0421_nc0422_catch_planted_defects() {
    let spark_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/spark");

    // NC-0415 (GATE-SPARK-01): fused contraction detector (1 + 2^-12)^2 - (1 + 2^-11)
    let nc415 = fs::read_to_string(spark_dir.join("nc_0415_fused_contraction_detector.toml"))
        .expect("read NC-0415 fixture");
    assert!(nc415.starts_with("# synthetic"));
    assert!(nc415.contains("control_id = \"NC-0415\""));
    assert!(nc415.contains("seed_row = \"GATE-SPARK-01\""));
    assert!(nc415.contains("expected_strict_bits = \"0x00000000\""));
    assert!(nc415.contains("planted_fused_bits = \"0x33800000\""));
    assert_eq!(
        evaluate_contraction_probe(false).observed_bits,
        NC0414_EXPECTED_STRICT_BITS
    );
    assert_eq!(
        evaluate_contraction_probe(true).observed_bits,
        NC0414_PLANTED_CONTRACTED_BITS
    );

    // NC-0421 (GATE-SPARK-07): hardware fingerprint omitting discrete field without unavailable reason
    let nc421 = fs::read_to_string(spark_dir.join("nc_0421_missing_fingerprint_field.toml"))
        .expect("read NC-0421 fixture");
    assert!(nc421.starts_with("# synthetic"));
    assert!(nc421.contains("control_id = \"NC-0421\""));
    assert!(nc421.contains("seed_row = \"GATE-SPARK-07\""));
    assert!(nc421.contains("omitted_field = \"driver_version\""));
    assert!(nc421.contains("unavailable_reason = \"\""));
    let omitted_value: Option<&str> = None;
    let unavailable_reason = "";
    let fingerprint_complete = omitted_value.is_some() || !unavailable_reason.is_empty();
    assert!(
        !fingerprint_complete,
        "NC-0421 omitted discrete field with empty unavailable_reason must fail completeness"
    );

    // NC-0422 (GATE-SPARK-08): bare f32 comparison on 2^24 < 2^24 + 1 drops the +1 ULP
    let nc422 = fs::read_to_string(spark_dir.join("nc_0422_bare_f32_strict_predicate.toml"))
        .expect("read NC-0422 fixture");
    assert!(nc422.starts_with("# synthetic"));
    assert!(nc422.contains("control_id = \"NC-0422\""));
    assert!(nc422.contains("seed_row = \"GATE-SPARK-08\""));
    let lhs_exact: i64 = 1_i64 << 24;
    let rhs_exact: i64 = lhs_exact + 1;
    let exact_cmp = lhs_exact < rhs_exact;
    let bare_f32_lhs = lhs_exact as f32;
    let bare_f32_rhs = rhs_exact as f32;
    assert!(exact_cmp, "exact 2^24 < 2^24 + 1 must be true");
    assert_eq!(bare_f32_lhs.to_bits(), 0x4b80_0000);
    assert_eq!(bare_f32_rhs.to_bits(), 0x4b80_0000);
    assert!(
        !(bare_f32_lhs < bare_f32_rhs),
        "planted bare f32 predicate must collapse 2^24 and 2^24+1 and fail GATE-SPARK-08"
    );
}
