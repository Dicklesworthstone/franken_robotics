#![deny(unsafe_code)]

//! Unit and negative-control tests for the `frob.sessionstep/1` first-session record validator
//! (`N41-18`, §46).

use std::env;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::reasons::{HarnessReason, workspace_root};
use frob_conformance::session_record::{
    CheckStatus, DOCKING_FIXTURE_CONSTANTS_REL, DriftClass, SessionVerdict,
    compute_docking_fixture_identity, compute_docking_program_hash, load_and_validate_file,
    parse_and_validate_bytes, to_canonical_json, validate_against_repo,
    validate_step7_constants_file, verify_no_silent_retry,
};
use frob_core::id::hash_blob;

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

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
        .join("frob-AzureCarp")
        .join(format!("session-record-{label}-{nanos}-{seq}"));
    fs::create_dir_all(&dir).expect("create scratch directory");
    dir
}

fn valid_sample_receipt() -> Vec<u8> {
    br#"{"schema":"frob.stack-receipt/1","siblings":[{"dirty":false,"fd":"FD-ASUP","own_lock":{"agrees":true,"class":"on-pin","file":null,"hash":null,"reason":null},"rev":"70a37b2cfb78ce39dc001739101e0a1a7fbee416","tree_hash":null},{"dirty":true,"fd":"FD-FSIM","own_lock":{"agrees":false,"class":"drift","file":"constellation.lock","hash":"b5fa60c9185817f42b83395fa3ee1c1a380bf4bdc3af3ec7caa8b08b915d717b","reason":"dirty"},"rev":"d02ad9c170d5932667d15359cd362d3198ac4806","tree_hash":"b2b6a51d59f4b26e2bf8b11ad6444582b1e6adc9bdee85a0c9e10eeca01ea4bc"}]}"#.to_vec()
}

fn valid_record_json(receipt_hash: &str, verdict: &str, cargo_check: &str) -> String {
    format!(
        r#"{{
  "schema": "frob.sessionstep/1",
  "step": 1,
  "commit": "9e8eb6164345afe6fa223077b98de214dfe4ba1f",
  "host": "vmi1264463",
  "date": "2026-11-29T11:05:00Z",
  "toolchain": "nightly-2026-08-31",
  "stack_lock_digest": "1111111111111111111111111111111111111111111111111111111111111111",
  "repeated_settings": {{
    "patch_crates_io": "[patch.crates-io]\nasupersync = {{ path = \"../asupersync\" }}",
    "profile_overrides": "[profile.dev.package.fsqlite]\nopt-level = 1",
    "cargo_config_env": "[env]\nFRANKENSIM_DEPGRAPH_SALT = \"franken-robotics-dev-v1\""
  }},
  "commands": [
    {{
      "name": "cargo_check_workspace",
      "cmdline": "cargo check --offline -j 1 --workspace --all-targets",
      "exit": 0,
      "wall_ms": 12450,
      "stdout_digest": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
      "stderr_digest": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
    }}
  ],
  "observation": {{
    "cargo_check": "{cargo_check}",
    "wall_seconds": 12.45,
    "packages": 233,
    "receipt_hash": "{receipt_hash}",
    "receipt_regenerates": true,
    "differing_fields": [],
    "drift_classes": {{
      "FD-ASUP": "on-pin",
      "FD-FSIM": "drift"
    }},
    "scratch_negative_check": {{
      "dirty": true,
      "drift_class": "drift",
      "sub_reason": "dirty",
      "tree_hash_changed": true,
      "receipt_hash_changed": true
    }},
    "siblings_before": [
      {{
        "fd": "FD-ASUP",
        "rev": "70a37b2cfb78ce39dc001739101e0a1a7fbee416",
        "tree_hash": null
      }}
    ],
    "siblings_after": [
      {{
        "fd": "FD-ASUP",
        "rev": "70a37b2cfb78ce39dc001739101e0a1a7fbee416",
        "tree_hash": null
      }}
    ],
    "no_local_compile": true,
    "within_default_envelope": true
  }},
  "decides": [
    "the hypothesis that an out-of-tree workspace builds with the three repeated settings (first half; step 2 completes it)",
    "the first receipt"
  ],
  "verdict": "{verdict}"
}}"#
    )
}

// ============================================================================
// 1. record_requires_commands_and_digests
// ============================================================================

#[test]
fn record_requires_commands_and_digests() {
    let receipt = valid_sample_receipt();
    let rh = hash_blob(&receipt).to_hex();
    let ok_json = valid_record_json(&rh, "pass", "pass");
    let rec = parse_and_validate_bytes(ok_json.as_bytes()).expect("valid record must pass");
    assert_eq!(rec.step, 1);
    assert_eq!(rec.commands.len(), 1);

    // Canonical round-trip is exact (D0).
    let canon_a = to_canonical_json(&rec).expect("canonicalize record");
    let reparsed = parse_and_validate_bytes(canon_a.as_bytes()).expect("reparse canonical");
    let canon_b = to_canonical_json(&reparsed).expect("re-canonicalize");
    assert_eq!(canon_a, canon_b);

    // Empty commands array must fail with `reason=session-record-invalid`.
    let empty_cmds = ok_json.replace(
        r#""commands": [
    {
      "name": "cargo_check_workspace",
      "cmdline": "cargo check --offline -j 1 --workspace --all-targets",
      "exit": 0,
      "wall_ms": 12450,
      "stdout_digest": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
      "stderr_digest": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
    }
  ],"#,
        r#""commands": [],"#,
    );
    let err = parse_and_validate_bytes(empty_cmds.as_bytes())
        .expect_err("empty commands must be rejected");
    assert_eq!(err.reason, HarnessReason::SessionRecordInvalid);
    assert!(
        err.to_string()
            .starts_with("reason=session-record-invalid ")
    );

    // Short / non-hex stdout_digest must fail with `reason=session-record-invalid`.
    let bad_digest = ok_json.replace(
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "not-a-blake3-digest",
    );
    let err_d = parse_and_validate_bytes(bad_digest.as_bytes())
        .expect_err("malformed digest must be rejected");
    assert_eq!(err_d.reason, HarnessReason::SessionRecordInvalid);
    assert_eq!(err_d.field, "commands[0].stdout_digest");

    // Missing stderr_digest must fail.
    let no_stderr = ok_json.replace(
        ",\n      \"stderr_digest\": \"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\"",
        "",
    );
    let err_s = parse_and_validate_bytes(no_stderr.as_bytes())
        .expect_err("missing stderr_digest must be rejected");
    assert_eq!(err_s.reason, HarnessReason::SessionRecordInvalid);
}

// ============================================================================
// 2. verdict_fail_is_valid_and_kept
// ============================================================================

#[test]
fn verdict_fail_is_valid_and_kept() {
    let receipt = valid_sample_receipt();
    let rh = hash_blob(&receipt).to_hex();
    let fail_json = valid_record_json(&rh, "fail", "fail").replace("\"exit\": 0", "\"exit\": 101");
    let rec =
        parse_and_validate_bytes(fail_json.as_bytes()).expect("verdict=fail must validate cleanly");
    assert_eq!(rec.verdict, SessionVerdict::Fail);
    assert_eq!(
        rec.observation.as_step1().expect("step 1").cargo_check,
        CheckStatus::Fail
    );
    assert_eq!(rec.commands[0].exit, 101);

    let canon = to_canonical_json(&rec).expect("canonicalize failing record");
    assert!(
        canon.contains("\"verdict\":\"fail\""),
        "canonical JSON must preserve verdict=fail: {canon}"
    );
    let reparsed = parse_and_validate_bytes(canon.as_bytes()).expect("reparse failing record");
    assert_eq!(reparsed.verdict, SessionVerdict::Fail);
}

// ============================================================================
// 3. receipt_hash_recomputes
// ============================================================================

#[test]
fn receipt_hash_recomputes() {
    let dir = scratch_dir("receipt_recompute");
    let receipts_dir = dir.join("receipts");
    fs::create_dir_all(&receipts_dir).expect("mkdir receipts");

    let receipt = valid_sample_receipt();
    let rh = hash_blob(&receipt).to_hex();
    let rpath = receipts_dir.join(format!("{rh}.json"));
    fs::write(&rpath, &receipt).expect("write receipt");

    let rec = parse_and_validate_bytes(valid_record_json(&rh, "pass", "pass").as_bytes())
        .expect("parse record");
    validate_against_repo(&rec, &dir).expect("matching receipt hash must pass");

    // Negative control: flipping a single byte in receipts/<hash>.json fails hash recomputation.
    let mut tampered = receipt.clone();
    let last = tampered.len() - 2;
    tampered[last] = b' ';
    fs::write(&rpath, &tampered).expect("write tampered receipt");
    let err = validate_against_repo(&rec, &dir)
        .expect_err("tampered receipt bytes must fail BLAKE3 recomputation");
    assert_eq!(err.reason, HarnessReason::SessionRecordInvalid);
    assert_eq!(err.field, "observation.receipt_hash");
    assert!(err.message.contains("mismatch"));
}

// ============================================================================
// 4. drift_class_closed_set
// ============================================================================

#[test]
fn drift_class_closed_set() {
    assert_eq!(DriftClass::ALL.len(), 3);
    assert_eq!(DriftClass::parse("on-pin"), Some(DriftClass::OnPin));
    assert_eq!(DriftClass::parse("stale-lock"), Some(DriftClass::StaleLock));
    assert_eq!(DriftClass::parse("drift"), Some(DriftClass::Drift));
    for bogus in ["dirty", "clean", "diverged", "unknown", ""] {
        assert_eq!(
            DriftClass::parse(bogus),
            None,
            "`{bogus}` must not parse as a DriftClass"
        );
    }

    let receipt = valid_sample_receipt();
    let rh = hash_blob(&receipt).to_hex();
    let ok_json = valid_record_json(&rh, "pass", "pass");

    // Negative control: `"dirty"` used as a drift class in `observation.drift_classes` is rejected.
    let bad_dirty = ok_json.replace("\"FD-FSIM\": \"drift\"", "\"FD-FSIM\": \"dirty\"");
    let err = parse_and_validate_bytes(bad_dirty.as_bytes())
        .expect_err("`dirty` as a drift class must be rejected");
    assert_eq!(err.reason, HarnessReason::SessionRecordInvalid);
    assert!(err.field.contains("drift_classes"));
    assert!(err.message.contains("dirty"));
}

// ============================================================================
// 5. siblings_unchanged_before_and_after
// ============================================================================

#[test]
fn siblings_unchanged_before_and_after() {
    let receipt = valid_sample_receipt();
    let rh = hash_blob(&receipt).to_hex();
    let ok_json = valid_record_json(&rh, "pass", "pass");

    // Mutating sibling rev in `siblings_after` must fail with `reason=session-sibling-changed`.
    let moved = ok_json.replacen(
        "\"siblings_after\": [\n      {\n        \"fd\": \"FD-ASUP\",\n        \"rev\": \"70a37b2cfb78ce39dc001739101e0a1a7fbee416\",",
        "\"siblings_after\": [\n      {\n        \"fd\": \"FD-ASUP\",\n        \"rev\": \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\",",
        1,
    );
    let err =
        parse_and_validate_bytes(moved.as_bytes()).expect_err("sibling rev change must be refused");
    assert_eq!(err.reason, HarnessReason::SessionSiblingChanged);
    assert!(
        err.to_string()
            .starts_with("reason=session-sibling-changed ")
    );
}

// ============================================================================
// 6. silent_retry_refused
// ============================================================================

#[test]
fn silent_retry_refused() {
    let receipt = valid_sample_receipt();
    let rh = hash_blob(&receipt).to_hex();
    let pass_rec = parse_and_validate_bytes(valid_record_json(&rh, "pass", "pass").as_bytes())
        .expect("valid pass record");

    let err = verify_no_silent_retry(&[SessionVerdict::Fail], &pass_rec)
        .expect_err("pass after fail without recorded change must fail");
    assert_eq!(err.reason, HarnessReason::SessionSilentRetry);
    assert!(err.to_string().starts_with("reason=session-silent-retry "));
}

// ============================================================================
// 7. committed_step_1_record_validates
// ============================================================================

#[test]
fn committed_step_1_record_validates() {
    let root = workspace_root();
    let record_path = root.join("docs/delivery/sessions/first/step-1/record.json");
    let rec = load_and_validate_file(&record_path, Some(&root))
        .unwrap_or_else(|e| panic!("committed step-1/record.json failed validation: {e}"));
    assert_eq!(rec.step, 1);
    assert!(rec.repeated_settings.is_some());
    let obs = rec.observation.as_step1().expect("step 1 observation");
    assert!(obs.scratch_negative_check.dirty);
    assert_eq!(obs.scratch_negative_check.drift_class, DriftClass::Drift);
    assert!(obs.scratch_negative_check.receipt_hash_changed);
}

#[test]
fn duplicate_sibling_and_receipt_drift_set_and_int53_overflow_rejected() {
    let receipt = valid_sample_receipt();
    let rh = hash_blob(&receipt).to_hex();
    let ok_json = valid_record_json(&rh, "pass", "pass");

    // 1. Replacing a second sibling in `siblings_after` with a duplicate of `FD-ASUP`
    // must be rejected (cannot mask a vanished sibling via equal array lengths).
    let with_two_before = ok_json.replace(
        r#""siblings_before": [
      {
        "fd": "FD-ASUP",
        "rev": "70a37b2cfb78ce39dc001739101e0a1a7fbee416",
        "tree_hash": null
      }
    ],"#,
        r#""siblings_before": [
      {
        "fd": "FD-ASUP",
        "rev": "70a37b2cfb78ce39dc001739101e0a1a7fbee416",
        "tree_hash": null
      },
      {
        "fd": "FD-FSIM",
        "rev": "d02ad9c170d5932667d15359cd362d3198ac4806",
        "tree_hash": null
      }
    ],"#,
    );
    let dup_after = with_two_before.replace(
        r#""siblings_after": [
      {
        "fd": "FD-ASUP",
        "rev": "70a37b2cfb78ce39dc001739101e0a1a7fbee416",
        "tree_hash": null
      }
    ],"#,
        r#""siblings_after": [
      {
        "fd": "FD-ASUP",
        "rev": "70a37b2cfb78ce39dc001739101e0a1a7fbee416",
        "tree_hash": null
      },
      {
        "fd": "FD-ASUP",
        "rev": "70a37b2cfb78ce39dc001739101e0a1a7fbee416",
        "tree_hash": null
      }
    ],"#,
    );
    let err_dup = parse_and_validate_bytes(dup_after.as_bytes())
        .expect_err("duplicate sibling_after rejected");
    assert_eq!(err_dup.reason, HarnessReason::SessionRecordInvalid);
    assert!(err_dup.message.contains("duplicate"));

    // 2. Omitting a receipt sibling from `observation.drift_classes` or adding a nonexistent one
    // must fail `validate_against_repo`.
    let dir = scratch_dir("drift_set_exact");
    let receipts_dir = dir.join("receipts");
    fs::create_dir_all(&receipts_dir).expect("mkdir receipts");
    fs::write(receipts_dir.join(format!("{rh}.json")), &receipt).expect("write receipt");

    let omitted_fsim = ok_json.replace(",\n      \"FD-FSIM\": \"drift\"", "");
    let rec_omitted =
        parse_and_validate_bytes(omitted_fsim.as_bytes()).expect("syntactically valid record");
    let err_omit = validate_against_repo(&rec_omitted, &dir)
        .expect_err("omitting drifted sibling from drift_classes must fail");
    assert_eq!(err_omit.reason, HarnessReason::SessionRecordInvalid);
    assert!(err_omit.field.contains("FD-FSIM"));

    let extra_fake = ok_json.replace(
        "\"FD-FSIM\": \"drift\"",
        "\"FD-FSIM\": \"drift\",\n      \"FD-FAKE\": \"on-pin\"",
    );
    let rec_extra =
        parse_and_validate_bytes(extra_fake.as_bytes()).expect("syntactically valid record");
    let err_extra = validate_against_repo(&rec_extra, &dir)
        .expect_err("extra fabricated sibling in drift_classes must fail");
    assert_eq!(err_extra.reason, HarnessReason::SessionRecordInvalid);
    assert!(err_extra.field.contains("FD-FAKE"));

    // 3. u64::MAX in `wall_ms` must NOT wrap to -1 during canonical int53 encoding.
    let mut overflow_rec = parse_and_validate_bytes(ok_json.as_bytes()).expect("valid record");
    overflow_rec.commands[0].wall_ms = u64::MAX;
    assert!(
        to_canonical_json(&overflow_rec).is_err(),
        "u64::MAX wall_ms must fail canonical int53 range check instead of wrapping to -1"
    );
}

// ============================================================================
// 8. step7_record_counts_consistent (N41-24, X41-51)
// ============================================================================

fn valid_step7_record_json(fixture_identity: &str, program_hash: &str) -> String {
    format!(
        r#"{{
  "schema": "frob.sessionstep/1",
  "step": 7,
  "commit": "bed4a83c9c057baeac0c04df72c4381c8ebf0998",
  "host": "vmi1264463",
  "date": "2026-12-03T04:50:00Z",
  "toolchain": "nightly-2026-08-31",
  "stack_lock_digest": "1111111111111111111111111111111111111111111111111111111111111111",
  "commands": [
    {{
      "name": "docking_exact_debug_1",
      "cmdline": "docking_exact --constants fixtures/pilots/cart_sill_dock_constants.toml",
      "exit": 0,
      "wall_ms": 15,
      "stdout_digest": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
      "stderr_digest": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
    }}
  ],
  "observation": {{
    "cells": 561,
    "admitted": 344,
    "excluded": 217,
    "boundary": 9,
    "witness_g1": ["1", "0"],
    "witness_g2": ["1", "0"],
    "equality_reading": "15/16",
    "late_packet_excluded": 561,
    "three_gain_worst_error": "1/65",
    "control_cells_changed": 9,
    "gain_support": ["1", "2"],
    "three_gain_support": ["1", "33/32", "2"],
    "fixture_rows": {{
      "total_mass_a_kg": "8.000",
      "total_mass_b_kg": "8.225",
      "tread_force_cap_a_n": "40",
      "tread_force_cap_b_n": "32",
      "lip_lever_a_mm": "36.000",
      "lip_lever_b_mm": "40.694",
      "friction_demand_a": "0.7500",
      "friction_demand_b": "0.6459"
    }},
    "fixture_identity": "{fixture_identity}",
    "program_hash": "{program_hash}",
    "run_output_digest": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    "within_default_envelope": true
  }},
  "decides": [
    "the fixtures of GATE-AUGUR-03 and GATE-ARENA-04",
    "doctrine rule D-18, that a strict decision is computed exactly",
    "the shape of the auditor"
  ],
  "verdict": "pass"
}}"#
    )
}

#[test]
fn step7_record_counts_consistent() {
    let root = workspace_root();
    let consts_path = root.join(DOCKING_FIXTURE_CONSTANTS_REL);
    let fid = compute_docking_fixture_identity(&consts_path).expect("fixture identity");
    let ph = compute_docking_program_hash(&root).expect("program hash");

    // 1. Valid record 561 = 344 + 217 with boundary=9 and control_cells_changed=9 passes.
    let ok_json = valid_step7_record_json(&fid, &ph);
    let rec = parse_and_validate_bytes(ok_json.as_bytes()).expect("valid step-7 record");
    assert_eq!(rec.step, 7);
    let obs = rec.observation.as_step7().expect("step 7 observation");
    assert_eq!(obs.cells, 561);
    assert_eq!(obs.admitted, 344);
    assert_eq!(obs.excluded, 217);
    assert_eq!(obs.boundary, 9);
    assert_eq!(obs.control_cells_changed, 9);
    validate_against_repo(&rec, &root).expect("step-7 record matches repo hashes");

    // Canonical D0 round-trip.
    let canon_a = to_canonical_json(&rec).expect("canonical step-7");
    let reparsed = parse_and_validate_bytes(canon_a.as_bytes()).expect("reparse canonical step-7");
    let canon_b = to_canonical_json(&reparsed).expect("re-canonicalize step-7");
    assert_eq!(canon_a, canon_b);

    // 2. Reject admitted + excluded != cells (561 with 345 + 217).
    let bad_sum = ok_json.replace("\"admitted\": 344,", "\"admitted\": 345,");
    let err_sum = parse_and_validate_bytes(bad_sum.as_bytes())
        .expect_err("345 + 217 != 561 must be rejected");
    assert_eq!(err_sum.reason, HarnessReason::SessionRecordInvalid);
    assert!(
        err_sum
            .to_string()
            .starts_with("reason=session-record-invalid ")
    );

    // 3. Reject control_cells_changed != boundary (8 != 9).
    let bad_ctrl = ok_json.replace(
        "\"control_cells_changed\": 9,",
        "\"control_cells_changed\": 8,",
    );
    let err_ctrl = parse_and_validate_bytes(bad_ctrl.as_bytes())
        .expect_err("control_cells_changed != boundary must be rejected");
    assert_eq!(err_ctrl.reason, HarnessReason::SessionRecordInvalid);
    assert_eq!(err_ctrl.field, "observation.control_cells_changed");

    // 4. Reject missing fixture_identity.
    let no_fid = ok_json.replace(&format!("    \"fixture_identity\": \"{fid}\",\n"), "");
    let err_fid = parse_and_validate_bytes(no_fid.as_bytes())
        .expect_err("absent fixture_identity must be rejected");
    assert_eq!(err_fid.reason, HarnessReason::SessionRecordInvalid);
    assert_eq!(err_fid.field, "observation.fixture_identity");

    // 5. Negative control X41-51: mutate wheel radius 75 mm -> 76 mm in scratch constants copy.
    //    Recomputed lever reads sqrt(1680) = 40.988 mm (not 40.694 mm) and fixture_identity
    //    mismatch fails with `reason=session-record-invalid`.
    let dir = scratch_dir("x41_51_wheel_76mm");
    let orig_consts = fs::read_to_string(&consts_path).expect("read original constants");
    let mutated_consts = orig_consts.replace(
        "design_b_wheel_radius_mm = \"75\"",
        "design_b_wheel_radius_mm = \"76\"",
    );
    assert_ne!(orig_consts, mutated_consts);
    let mutated_path = dir.join("cart_sill_dock_constants_r76.toml");
    fs::write(&mutated_path, &mutated_consts).expect("write mutated constants");

    let mutated_parsed =
        docking_exact::CartConstants::load_from_path(&mutated_path).expect("load mutated");
    let mutated_rows = docking_exact::compute_cart_rows(&mutated_parsed);
    assert_eq!(
        mutated_rows.lip_lever_b_sq_mm2,
        docking_exact::Rat::from_int(1680)
    );
    assert_eq!(mutated_rows.lip_lever_b_mm_str, "40.988");

    let err_x51 = validate_step7_constants_file(&rec, &mutated_path)
        .expect_err("X41-51 mutated fixture constants must fail identity check");
    assert_eq!(err_x51.reason, HarnessReason::SessionRecordInvalid);
    assert_eq!(err_x51.field, "observation.fixture_identity");
    assert!(
        err_x51
            .to_string()
            .starts_with("reason=session-record-invalid ")
    );
}

// ============================================================================
// 9. committed_step_7_record_validates (N41-24)
// ============================================================================

#[test]
fn committed_step_7_record_validates() {
    let root = workspace_root();
    let record_path = root.join("docs/delivery/sessions/first/step-7/record.json");
    let rec = load_and_validate_file(&record_path, Some(&root))
        .unwrap_or_else(|e| panic!("committed step-7/record.json failed validation: {e}"));
    assert_eq!(rec.step, 7);
    assert_eq!(rec.verdict, SessionVerdict::Pass);
    assert!(
        rec.commands.len() >= 4,
        "step-7 must record debug x2 + release x2 runs"
    );

    let obs = rec.observation.as_step7().expect("step 7 observation");
    assert_eq!(obs.cells, 561);
    assert_eq!(obs.admitted, 344);
    assert_eq!(obs.excluded, 217);
    assert_eq!(obs.boundary, 9);
    assert_eq!(obs.witness_g1, ["1", "0"]);
    assert_eq!(obs.witness_g2, ["1", "0"]);
    assert_eq!(obs.equality_reading, "15/16");
    assert_eq!(obs.late_packet_excluded, 561);
    assert_eq!(obs.three_gain_worst_error, "1/65");
    assert_eq!(obs.control_cells_changed, 9);
    assert_eq!(obs.fixture_rows.total_mass_a_kg, "8.000");
    assert_eq!(obs.fixture_rows.total_mass_b_kg, "8.225");
    assert_eq!(obs.fixture_rows.tread_force_cap_a_n, "40");
    assert_eq!(obs.fixture_rows.tread_force_cap_b_n, "32");
    assert_eq!(obs.fixture_rows.lip_lever_a_mm, "36.000");
    assert_eq!(obs.fixture_rows.lip_lever_b_mm, "40.694");
    assert_eq!(obs.fixture_rows.friction_demand_a, "0.7500");
    assert_eq!(obs.fixture_rows.friction_demand_b, "0.6459");
    assert!(obs.within_default_envelope);
}

// ============================================================================
// Step 2 (`N41-19`): FrankenSim consumed once from outside its tree
// ============================================================================

const FD: &str = "44ffc5a7eac0a66cd51d8b6ab3d6181cc772425d82e2068f2ec7e7848a91da6a";
const ROLLOUT: &str = "9d813886041d95bfd232c67a4af1768add923b713e64c33368491b63edaf6ead";
const OTHER: &str = "3333333333333333333333333333333333333333333333333333333333333333";
const STEP2_COMMIT: &str = "9e8eb6164345afe6fa223077b98de214dfe4ba1f";

/// A passing step-2 record; `changes` replaces the value of an observation key by other JSON.
fn step2_record(verdict: &str, admission: &str, changes: &[(&str, &str)]) -> String {
    let quoted = |s: &str| format!("\"{s}\"");
    let mut keys = vec![
        ("admission_record", quoted(admission)),
        ("cold_check_seconds", "449.811".to_owned()),
        ("digest_frankensim", quoted(FD)),
        ("digest_here", quoted(FD)),
        ("digests_equal", "true".to_owned()),
        ("fail_closed_without_setting", "true".to_owned()),
        ("first_difference", "null".to_owned()),
        ("packages", "405".to_owned()),
        ("peak_memory_gib", "9.75".to_owned()),
        ("peak_process_gib", "9.5".to_owned()),
        ("perturbed_digest_differs", "true".to_owned()),
        ("rollout_digest", quoted(ROLLOUT)),
        ("rollout_digest_frankensim", quoted(ROLLOUT)),
        ("rollout_matches_frankensim", "true".to_owned()),
        ("rollout_repeat_equal", "true".to_owned()),
        ("rollout_steps", "960".to_owned()),
        ("warm_check_seconds", "5.636".to_owned()),
    ];
    for (key, value) in changes {
        let slot = keys.iter_mut().find(|(k, _)| k == key).expect(key);
        slot.1 = (*value).to_owned();
    }
    let observation: String = keys
        .iter()
        .map(|(k, v)| format!("\"{k}\": {v}, "))
        .collect();
    let sibling =
        format!("[{{\"fd\": \"FD-FSIM\", \"rev\": \"{STEP2_COMMIT}\", \"tree_hash\": null}}]");
    let digest = "1".repeat(64);
    format!(
        r#"{{"schema": "frob.sessionstep/1", "step": 2, "commit": "{STEP2_COMMIT}", "host": "vmi1264463",
  "date": "2026-12-24T04:00:00Z", "toolchain": "nightly-2026-08-31", "stack_lock_digest": "{digest}",
  "commands": [{{"name": "checks", "cmdline": "int_fsim_01.py checks", "exit": 0, "wall_ms": 1,
    "stdout_digest": "{digest}", "stderr_digest": "{digest}"}}],
  "observation": {{{observation}"siblings_before": {sibling}, "siblings_after": {sibling}}},
  "decides": ["INT-FSIM-01"], "verdict": "{verdict}"}}"#
    )
}

fn step2_refused(record: &str, field: &str) {
    let err = parse_and_validate_bytes(record.as_bytes()).expect_err(field);
    assert_eq!(err.reason, HarnessReason::SessionRecordInvalid);
    assert_eq!(err.field, format!("observation.{field}"), "{err}");
}

#[test]
fn digests_equal_requires_both_digests() {
    parse_and_validate_bytes(step2_record("pass", OTHER, &[]).as_bytes()).expect("a passing step");
    for verdict in ["pass", "fail", "recorded"] {
        for key in ["digest_here", "digest_frankensim"] {
            let one = step2_record(verdict, OTHER, &[(key, "null")]);
            step2_refused(&one, "digests_equal");
        }
        // The flag says what the digests say, in both directions.
        let quoted = format!("\"{OTHER}\"");
        let unequal = step2_record(verdict, OTHER, &[("digest_here", &quoted)]);
        step2_refused(&unequal, "digests_equal");
        let denied = step2_record(verdict, OTHER, &[("digests_equal", "false")]);
        step2_refused(&denied, "digests_equal");
        let rollout = step2_record(verdict, OTHER, &[("rollout_digest", "null")]);
        step2_refused(&rollout, "rollout_matches_frankensim");
    }
}

#[test]
fn verdict_fail_keeps_all_observations() {
    let quoted = format!("\"{OTHER}\"");
    let mut changes = vec![
        ("digest_here", quoted.as_str()),
        ("digests_equal", "false"),
        ("perturbed_digest_differs", "null"),
        ("rollout_digest", "null"),
        ("rollout_matches_frankensim", "false"),
        ("rollout_steps", "null"),
        ("admission_record", "null"),
    ];
    // Two digests that differ come with the first intermediate that does.
    step2_refused(&step2_record("fail", OTHER, &changes), "first_difference");
    changes.push(("first_difference", "\"link 7, spatial acceleration\""));
    let fail = step2_record("fail", OTHER, &changes);
    let record =
        parse_and_validate_bytes(fail.as_bytes()).expect("a failing step is a valid record");
    let obs = record.observation.as_step2().expect("step 2");
    assert_eq!(obs.digest_here.as_deref(), Some(OTHER));
    assert_eq!(obs.digest_frankensim.as_deref(), Some(FD));
    assert_eq!(obs.cold_check_seconds, Some(449.811));
    assert_eq!(obs.perturbed_digest_differs, None);
    let canonical = to_canonical_json(&record).expect("canonical");
    let again = parse_and_validate_bytes(canonical.as_bytes()).expect("reparse");
    assert_eq!(again, record);
    // A key that is left out is not the same as a value that was not taken.
    let missing = fail.replace("\"rollout_steps\": null, ", "");
    step2_refused(&missing, "rollout_steps");
}

#[test]
fn step_2_passes_only_with_every_observation() {
    for (key, value) in [
        ("perturbed_digest_differs", "false"),
        ("cold_check_seconds", "3600.5"),
        ("warm_check_seconds", "null"),
        ("peak_memory_gib", "16.5"),
        ("peak_process_gib", "null"),
        ("packages", "null"),
        ("fail_closed_without_setting", "false"),
        ("rollout_steps", "959"),
        ("rollout_repeat_equal", "false"),
        ("admission_record", "null"),
    ] {
        step2_refused(&step2_record("pass", OTHER, &[(key, value)]), key);
        let kept = step2_record("fail", OTHER, &[(key, value)]);
        parse_and_validate_bytes(kept.as_bytes()).expect("the same step, recorded as failing");
    }
    // A rollout that is not FrankenSim's own is a finding and not a clause of INT-FSIM-01.
    let quoted = format!("\"{OTHER}\"");
    let finding = [
        ("rollout_digest", quoted.as_str()),
        ("rollout_matches_frankensim", "false"),
    ];
    parse_and_validate_bytes(step2_record("pass", OTHER, &finding).as_bytes()).expect("recorded");
}

#[test]
fn step_2_figures_are_those_of_the_cited_admission_record() {
    let root = scratch_dir("step-2");
    let fixture = "tests/fixtures/oracle/fsim/g1_fd_digest.toml";
    let receipts = root.join("receipts/admissions/INT-FSIM-01");
    fs::create_dir_all(root.join(fixture).parent().expect("parent")).expect("create");
    fs::create_dir_all(&receipts).expect("create");
    fs::copy(workspace_root().join(fixture), root.join(fixture)).expect("copy the fixture");
    let cite = |commit: &str| -> String {
        let measured = [
            ("cold_check_s", "449.811"),
            ("warm_check_s", "5.636"),
            ("peak_rss_bytes", "10468982784"),
            ("max_single_process_rss_bytes", "10200547328"),
            ("lockfile_packages_total", "405"),
        ]
        .map(|(name, value)| format!(r#"{{"name":"{name}","value":{value}}}"#))
        .join(",");
        let text = format!(
            r#"{{"gate":"INT-FSIM-01","measured":[{measured}],"repo_rev":"{commit}","schema":"frob.admission/1"}}"#
        );
        let hash = hash_blob(text.as_bytes()).to_hex();
        fs::write(receipts.join(format!("{hash}.json")), text).expect("write the admission record");
        hash
    };
    let hash = cite(STEP2_COMMIT);
    let check = |hash: &str, changes: &[(&str, &str)]| {
        let text = step2_record("pass", hash, changes);
        let record = parse_and_validate_bytes(text.as_bytes()).expect("valid on its own");
        validate_against_repo(&record, &root).map_err(|e| e.field)
    };
    assert_eq!(check(&hash, &[]), Ok(()));
    for (key, value) in [
        ("cold_check_seconds", "449.812"),
        ("warm_check_seconds", "5.637"),
        ("peak_memory_gib", "9.76"),
        ("peak_process_gib", "9.51"),
        ("packages", "404"),
    ] {
        let refused = Err(format!("observation.{key}"));
        assert_eq!(check(&hash, &[(key, value)]), refused);
    }
    // Digests that agree with each other but are not the oracle's.
    let quoted = format!("\"{OTHER}\"");
    let both = [
        ("digest_here", quoted.as_str()),
        ("digest_frankensim", quoted.as_str()),
    ];
    assert_eq!(
        check(&hash, &both),
        Err("observation.digest_frankensim".to_owned())
    );
    // An admission record of another commit, and one that is not there.
    let refused = Err("observation.admission_record".to_owned());
    assert_eq!(check(&cite(&"a".repeat(40)), &[]), refused);
    assert_eq!(check(OTHER, &[]), refused);
}
