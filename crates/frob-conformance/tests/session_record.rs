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
    CheckStatus, DriftClass, SessionVerdict, load_and_validate_file, parse_and_validate_bytes,
    to_canonical_json, validate_against_repo, verify_no_silent_retry,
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
    assert_eq!(rec.observation.cargo_check, CheckStatus::Fail);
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
    assert!(rec.observation.scratch_negative_check.dirty);
    assert_eq!(
        rec.observation.scratch_negative_check.drift_class,
        DriftClass::Drift
    );
    assert!(rec.observation.scratch_negative_check.receipt_hash_changed);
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
