//! Reader-against-schema key agreement, tightened demo shapes, and five new
//! format-row fields conformance tests (`N34x-03`).
//!
//! Run with: `cargo test -p xtask --test schema_keys`

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use frob_core::json::{Json, Limits, admit};
use xtask::assembly::{COMMANDS, EXPECTED_SUBCOMMANDS};
use xtask::check_contracts::{
    self, SCHEMA_API_KEYS, SCHEMA_BUDGETS_REQUIRED_KEYS, SCHEMA_CRATE_KEYS, SCHEMA_FEATURE_KEYS,
    SCHEMA_SAFE_MODE_KEYS, SCHEMA_TOP_KEYS,
};
use xtask::schema_keys::{
    AgreementOutcome, KeySpec, OwnerAuditMode, ReaderSpec, check_schema_keys, extract_schema_keys,
    load_known_bead_keys_opt,
};
use xtask::status_table::{
    GateRegistry, PLAN_FORMAT_IDS, demo_reader, format_reader, parse_formats_toml_strict,
    parse_gates_toml, validate_demo_cross_fields, validate_demo_yaml_with_line,
};

const VALID_B3: &str = "b3:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("crates/xtask lives two levels below repo root")
        .to_path_buf()
}

fn synthetic_gates() -> GateRegistry {
    parse_gates_toml(
        br#"
schema = "frob.gates/1"

[[gate]]
id = "GATE-DEMO-01"
kind = "convergence"
claim = "known-answer"
claim_id = "clm:GATE-DEMO-01"
section = "34.12"
threshold = "exact"
milestone = "M1"
tier = ["G0:host"]
controls = ["NC-0001"]
"#,
    )
    .expect("parse synthetic gates.toml")
}

fn synthetic_refusals() -> BTreeSet<String> {
    ["FROB-REF-103", "FROB-REF-802"]
        .into_iter()
        .map(str::to_owned)
        .collect()
}

fn known_owners_mode() -> Option<BTreeSet<String>> {
    load_known_bead_keys_opt(&repo_root()).expect("read optional .beads/issues.jsonl")
}

#[test]
fn demo_keys_agree() {
    let bytes = fs::read(repo_root().join("schemas/demo.schema.json")).expect("read demo schema");
    let bead_keys = known_owners_mode();
    let mode = match &bead_keys {
        Some(keys) => OwnerAuditMode::BeadKeys(keys),
        None => OwnerAuditMode::Skip,
    };
    let outcome = check_schema_keys(
        "demo",
        &bytes,
        ReaderSpec::Active(demo_reader::KEYS),
        "M1",
        mode,
    )
    .expect("demo.schema.json must agree with demo_reader::KEYS");
    assert_eq!(
        outcome,
        AgreementOutcome::Agreed {
            file_kind: "demo".to_owned(),
            schema_keys: 15,
            table_keys: 15,
            owners_checked: bead_keys.is_some(),
        }
    );
}

#[test]
fn format_row_keys_agree() {
    let bytes = fs::read(repo_root().join("schemas/registries/formats.schema.json"))
        .expect("read formats schema");
    let bead_keys = known_owners_mode();
    let mode = match &bead_keys {
        Some(keys) => OwnerAuditMode::BeadKeys(keys),
        None => OwnerAuditMode::Skip,
    };
    let outcome = check_schema_keys(
        "formats",
        &bytes,
        ReaderSpec::Active(format_reader::KEYS),
        "M1",
        mode,
    )
    .expect("formats.schema.json must agree with format_reader::KEYS");
    assert_eq!(
        outcome,
        AgreementOutcome::Agreed {
            file_kind: "formats".to_owned(),
            schema_keys: 15,
            table_keys: 15,
            owners_checked: bead_keys.is_some(),
        }
    );

    // Verify all five new format-row fields are owned by N34x-03.
    for new_field in [
        "format[].float_rule",
        "format[].view_kind",
        "format[].writer",
        "format[].auditor_reader",
        "format[].decision",
    ] {
        let spec = format_reader::KEYS
            .iter()
            .find(|k| k.path == new_field)
            .unwrap_or_else(|| panic!("missing `{new_field}` in format_reader::KEYS"));
        assert!(!spec.required, "`{new_field}` must be optional in schema");
        assert_eq!(spec.owner, "N34x-03");
    }
}

#[test]
fn contract_keys_agree() {
    let bytes =
        fs::read(repo_root().join("schemas/contract.schema.json")).expect("read contract schema");
    let bead_keys = known_owners_mode();
    let mode = match &bead_keys {
        Some(keys) => OwnerAuditMode::BeadKeys(keys),
        None => OwnerAuditMode::Skip,
    };
    let outcome = check_schema_keys(
        "contract",
        &bytes,
        ReaderSpec::Active(check_contracts::KEYS),
        "M1",
        mode,
    )
    .expect("contract.schema.json must agree with check_contracts::KEYS");
    assert_eq!(
        outcome,
        AgreementOutcome::Agreed {
            file_kind: "contract".to_owned(),
            schema_keys: check_contracts::KEYS.len(),
            table_keys: check_contracts::KEYS.len(),
            owners_checked: bead_keys.is_some(),
        }
    );

    // Cross-check the legacy per-table key arrays against check_contracts::KEYS.
    let key_set: BTreeSet<&str> = check_contracts::KEYS.iter().map(|k| k.path).collect();
    for &k in SCHEMA_TOP_KEYS {
        assert!(key_set.contains(k), "missing top key `{k}`");
    }
    for &k in SCHEMA_CRATE_KEYS {
        assert!(key_set.contains(format!("crate.{k}").as_str()));
    }
    for &k in SCHEMA_BUDGETS_REQUIRED_KEYS {
        assert!(key_set.contains(format!("budgets.{k}").as_str()));
    }
    for &k in SCHEMA_SAFE_MODE_KEYS {
        assert!(key_set.contains(format!("safe_mode.{k}").as_str()));
    }
    for &k in SCHEMA_FEATURE_KEYS {
        assert!(key_set.contains(format!("features.*.{k}").as_str()));
    }
    for &k in SCHEMA_API_KEYS {
        assert!(key_set.contains(format!("api.{k}").as_str()));
    }

    // Verify introducing-bead owners on key contract additions.
    let owner_of = |path: &str| {
        check_contracts::KEYS
            .iter()
            .find(|k| k.path == path)
            .unwrap_or_else(|| panic!("missing contract key `{path}`"))
            .owner
    };
    assert_eq!(owner_of("crate.plane"), "N34-08");
    assert_eq!(owner_of("api.float_ok"), "N34-08");
    assert_eq!(owner_of("gate"), "N34x-02");
    assert_eq!(owner_of("gate[].id"), "N34x-02");

    // Acceptance criterion: xtask subcommand count stays exactly six.
    assert_eq!(COMMANDS.len(), 6);
    assert_eq!(EXPECTED_SUBCOMMANDS.len(), 6);
}

#[test]
fn table_key_missing_from_schema_fails() {
    let bytes = fs::read(repo_root().join("schemas/demo.schema.json")).expect("read demo schema");
    let mut planted: Vec<KeySpec> = demo_reader::KEYS.to_vec();
    planted.push(KeySpec {
        path: "synthetic_extra_key",
        required: false,
        owner: "N34x-03",
    });

    let errs = check_schema_keys(
        "demo-synthetic",
        &bytes,
        ReaderSpec::Active(&planted),
        "M1",
        OwnerAuditMode::Skip,
    )
    .expect_err("reader key absent from schema must fail Clause 1");
    assert!(
        errs.iter().any(|e| e.clause == 1
            && e.path == "synthetic_extra_key"
            && e.detail.contains("N34x-03")),
        "failure must name key and owner bead: {errs:?}"
    );
}

#[test]
fn schema_key_missing_from_table_fails() {
    let raw =
        fs::read_to_string(repo_root().join("schemas/demo.schema.json")).expect("read demo schema");
    let planted = raw.replace(
        "\"not_evidence_for\": {\n      \"const\": \"numbers\"\n    }",
        "\"not_evidence_for\": {\n      \"const\": \"numbers\"\n    },\n    \"synthetic_dead_prop\": {\n      \"type\": \"string\"\n    }",
    );
    assert_ne!(planted, raw, "planted dead property replacement must match");

    let errs = check_schema_keys(
        "demo-synthetic",
        planted.as_bytes(),
        ReaderSpec::Active(demo_reader::KEYS),
        "M1",
        OwnerAuditMode::Skip,
    )
    .expect_err("dead schema property absent from reader table must fail Clause 2");
    assert!(
        errs.iter()
            .any(|e| e.clause == 2 && e.path == "synthetic_dead_prop"),
        "failure must name the dead schema property: {errs:?}"
    );
}

#[test]
fn open_object_fails() {
    // 1. Root object with `additionalProperties: false` removed.
    let raw =
        fs::read_to_string(repo_root().join("schemas/demo.schema.json")).expect("read demo schema");
    let open_root = raw.replace("\"additionalProperties\": false,\n", "");
    assert_ne!(open_root, raw);
    let errs = check_schema_keys(
        "demo-synthetic-open-root",
        open_root.as_bytes(),
        ReaderSpec::Active(demo_reader::KEYS),
        "M1",
        OwnerAuditMode::Skip,
    )
    .expect_err("open root object must fail Clause 3");
    assert!(
        errs.iter().any(|e| e.clause == 3 && e.path == "<root>"),
        "expected Clause 3 failure on <root>: {errs:?}"
    );

    // 2. Nested object (`format[]`) setting `additionalProperties: true`.
    let fmt_raw = fs::read_to_string(repo_root().join("schemas/registries/formats.schema.json"))
        .expect("read formats schema");
    let open_nested = fmt_raw.replacen(
        "\"additionalProperties\": false",
        "\"additionalProperties\": true",
        2,
    );
    let errs_nested = check_schema_keys(
        "formats-synthetic-open-nested",
        open_nested.as_bytes(),
        ReaderSpec::Active(format_reader::KEYS),
        "M1",
        OwnerAuditMode::Skip,
    )
    .expect_err("open nested format[] object must fail Clause 3");
    assert!(
        errs_nested
            .iter()
            .any(|e| e.clause == 3 && e.path == "format[]"),
        "expected Clause 3 failure on format[]: {errs_nested:?}"
    );
}

#[test]
fn requiredness_mismatch_fails() {
    let bytes = fs::read(repo_root().join("schemas/demo.schema.json")).expect("read demo schema");
    let mut planted: Vec<KeySpec> = demo_reader::KEYS.to_vec();
    let tier = planted
        .iter_mut()
        .find(|k| k.path == "tier")
        .expect("tier in demo_reader::KEYS");
    tier.required = true; // schema marks `tier` optional

    let errs = check_schema_keys(
        "demo-synthetic-req",
        &bytes,
        ReaderSpec::Active(&planted),
        "M1",
        OwnerAuditMode::Skip,
    )
    .expect_err("requiredness mismatch must fail Clause 1");
    assert!(
        errs.iter().any(|e| e.clause == 1
            && e.path == "tier"
            && e.detail.contains("requiredness mismatch")
            && e.detail.contains("BD-002")),
        "expected Clause 1 requiredness mismatch naming key and owner: {errs:?}"
    );

    // Clause 4 negative control: unknown owner bead key fails when bead export is provided,
    // and is cleanly skipped when OwnerAuditMode::Skip is used.
    let mut bad_owner: Vec<KeySpec> = demo_reader::KEYS.to_vec();
    bad_owner[0].owner = "BD-99999";
    let known: BTreeSet<String> = ["BD-002".to_owned()].into_iter().collect();
    let errs_owner = check_schema_keys(
        "demo-synthetic-owner",
        &bytes,
        ReaderSpec::Active(&bad_owner),
        "M1",
        OwnerAuditMode::BeadKeys(&known),
    )
    .expect_err("unknown owner bead key must fail Clause 4");
    assert!(
        errs_owner
            .iter()
            .any(|e| e.clause == 4 && e.detail.contains("BD-99999")),
        "expected Clause 4 failure naming unknown owner: {errs_owner:?}"
    );
    let skipped = check_schema_keys(
        "demo-synthetic-owner-skip",
        &bytes,
        ReaderSpec::Active(&bad_owner),
        "M1",
        OwnerAuditMode::Skip,
    )
    .expect("OwnerAuditMode::Skip must skip Clause 4 outside tracker checkout");
    assert!(matches!(
        skipped,
        AgreementOutcome::Agreed {
            owners_checked: false,
            ..
        }
    ));
}

#[test]
fn demo_schema_has_fifteen_keys() {
    let bytes = fs::read(repo_root().join("schemas/demo.schema.json")).expect("read demo schema");
    let extracted = extract_schema_keys("demo", &bytes).expect("extract demo schema");
    assert!(extracted.open_object_failures.is_empty());
    assert_eq!(
        extracted.keys.len(),
        15,
        "demo.schema.json must have exactly 15 properties"
    );

    let required: BTreeSet<&str> = extracted
        .keys
        .iter()
        .filter_map(|(k, &r)| r.then_some(k.as_str()))
        .collect();
    let optional: BTreeSet<&str> = extracted
        .keys
        .iter()
        .filter_map(|(k, &r)| (!r).then_some(k.as_str()))
        .collect();
    assert_eq!(
        required,
        BTreeSet::from(["demo_id", "claim_ids", "commands", "checksums"])
    );
    assert_eq!(
        optional,
        BTreeSet::from([
            "tier",
            "expect_exit",
            "expect_refusal",
            "compare",
            "expect",
            "title",
            "milestone",
            "actors",
            "lane",
            "fresh_agent",
            "not_evidence_for",
        ])
    );

    // Negative control: a 16th property fails agreement against demo_reader::KEYS.
    let raw = String::from_utf8(bytes).expect("UTF-8");
    let with_sixteenth = raw.replace(
        "\"not_evidence_for\": {\n      \"const\": \"numbers\"\n    }",
        "\"not_evidence_for\": {\n      \"const\": \"numbers\"\n    },\n    \"sixteenth_key\": {\n      \"type\": \"boolean\"\n    }",
    );
    let extracted_16 =
        extract_schema_keys("demo-16", with_sixteenth.as_bytes()).expect("parse 16-key schema");
    assert_eq!(extracted_16.keys.len(), 16);
    assert!(
        check_schema_keys(
            "demo-16",
            with_sixteenth.as_bytes(),
            ReaderSpec::Active(demo_reader::KEYS),
            "M1",
            OwnerAuditMode::Skip,
        )
        .is_err(),
        "a sixteenth key in demo.schema.json must fail"
    );
}

#[test]
fn expectation_maps_keyed_by_command() {
    let gates = synthetic_gates();
    let refusals = synthetic_refusals();

    let accepted = r#"
demo_id: "map-ok"
claim_ids:
  - "clm:GATE-DEMO-01"
commands:
  - "frob design check a --json"
  - "frob design check bad --json"
checksums: {}
expect_exit:
  "frob design check a --json": 0
  "frob design check bad --json": 3
expect_refusal:
  "frob design check bad --json": "FROB-REF-103"
compare:
  "frob design check a --json":
    - "/result/mass_kg"
expect:
  "frob design check a --json": "expected/a.json"
"#;
    let doc = validate_demo_yaml_with_line(accepted, Some(&gates))
        .expect("command-keyed expectation maps must validate");
    validate_demo_cross_fields(&doc, Some(&refusals))
        .expect("command-keyed expectation maps must pass cross-field checks");

    // Each of the four expectation keys given as a scalar must be rejected.
    let base = format!(
        r#"
demo_id: "scalar-bad"
claim_ids:
  - "clm:GATE-DEMO-01"
commands:
  - "frob design check a --json"
checksums:
  "frob design check a --json": "{VALID_B3}"
"#
    );
    for (field, scalar_line) in [
        ("expect_exit", "expect_exit: 0\n"),
        ("expect_refusal", "expect_refusal: \"FROB-REF-103\"\n"),
        ("compare", "compare: \"/result/mass_kg\"\n"),
        ("expect", "expect: \"expected/a.json\"\n"),
    ] {
        let yaml = format!("{base}{scalar_line}");
        let err = validate_demo_yaml_with_line(&yaml, Some(&gates))
            .expect_err(&format!("scalar `{field}` must be rejected"));
        assert!(
            err.message.contains(field),
            "error must name `{field}`: {err:?}"
        );
    }
}

#[test]
fn demo_schema_cases() {
    let gates = synthetic_gates();
    let refusals = synthetic_refusals();

    let validate_full = |yaml: &str| -> Result<(), String> {
        let doc = validate_demo_yaml_with_line(yaml, Some(&gates))
            .map_err(|e| format!("schema: {}", e.message))?;
        validate_demo_cross_fields(&doc, Some(&refusals))
            .map_err(|e| format!("demo-group: {e}"))?;
        Ok(())
    };

    // --- Five accepted demos ---
    // 1. tier: cpu
    let ok_tier_cpu = format!(
        r#"
demo_id: "synthetic-tier-cpu"
claim_ids:
  - "clm:GATE-DEMO-01"
commands:
  - "frob doctor --json"
checksums:
  "frob doctor --json": "{VALID_B3}"
tier: "cpu"
"#
    );
    validate_full(&ok_tier_cpu).expect("1. tier: cpu accepted");

    // 2. expect_exit 3 + expect_refusal FROB-REF-103
    let ok_refusal = r#"
demo_id: "synthetic-refusal"
claim_ids:
  - "clm:GATE-DEMO-01"
commands:
  - "frob design check invalid --json"
checksums: {}
expect_exit:
  "frob design check invalid --json": 3
expect_refusal:
  "frob design check invalid --json": "FROB-REF-103"
"#;
    validate_full(ok_refusal).expect("2. expect_exit 3 + FROB-REF-103 accepted");

    // 3. compare for one command
    let ok_compare = r#"
demo_id: "synthetic-compare"
claim_ids:
  - "clm:GATE-DEMO-01"
commands:
  - "frob design check quad-a --json"
checksums: {}
compare:
  "frob design check quad-a --json":
    - "/result/mass_kg"
    - "/result/com/0"
"#;
    validate_full(ok_compare).expect("3. compare accepted");

    // 4. synthetic demo using all 11 optional keys cleanly
    let ok_all_11 = format!(
        r#"
demo_id: "synthetic-all-11"
claim_ids:
  - "clm:GATE-DEMO-01"
commands:
  - "frob design check quad-a --json"
  - "frob sim run quad-a --tier batch-cpu --json"
  - "frob design check broken --json"
checksums:
  "frob design check quad-a --json": "{VALID_B3}"
tier: "cpu"
expect_exit:
  "frob design check quad-a --json": 0
  "frob sim run quad-a --tier batch-cpu --json": 2
  "frob design check broken --json": 3
expect_refusal:
  "frob design check broken --json": "FROB-REF-103"
compare:
  "frob sim run quad-a --tier batch-cpu --json":
    - "/result/verdict"
expect:
  "frob design check quad-a --json": "expected/check.json"
title: "Synthetic demo exercising all eleven optional keys"
milestone: "M1"
actors:
  - "design-agent"
  - "verifier-agent"
lane: "cpu"
fresh_agent: true
not_evidence_for: "numbers"
"#
    );
    validate_full(&ok_all_11).expect("4. synthetic all-11-optional-keys accepted");

    // 5. worked example (NS-01 / 9 optional keys) with milestone: M7
    let ok_m7 = format!(
        r#"
demo_id: "ns-24-synthetic"
claim_ids:
  - "clm:GATE-DEMO-01"
commands:
  - "frob tournament run --json"
checksums:
  "frob tournament run --json": "{VALID_B3}"
tier: "cpu"
expect_exit:
  "frob tournament run --json": 0
expect:
  "frob tournament run --json": "expected/ns24.json"
title: "North-Star 24 M7 tournament demo (synthetic)"
milestone: "M7"
actors:
  - "tournament-agent"
lane: "long"
fresh_agent: true
not_evidence_for: "numbers"
"#
    );
    validate_full(&ok_m7).expect("5. milestone: M7 demo accepted");

    // --- Seven rejected demos from criterion 1 ---
    // R1 (demo-group): expect_exit 3 without expect_refusal code
    let bad_exit3_no_code = r#"
demo_id: "bad-r1"
claim_ids: ["clm:GATE-DEMO-01"]
commands: ["frob design check x --json"]
checksums: {}
expect_exit:
  "frob design check x --json": 3
"#;
    assert!(
        validate_full(bad_exit3_no_code)
            .unwrap_err()
            .starts_with("demo-group:")
    );

    // R2 (demo-group): expect_refusal code for command whose expect_exit is not 3
    let bad_code_not_exit3 = format!(
        r#"
demo_id: "bad-r2"
claim_ids: ["clm:GATE-DEMO-01"]
commands: ["frob design check x --json"]
checksums:
  "frob design check x --json": "{VALID_B3}"
expect_exit:
  "frob design check x --json": 0
expect_refusal:
  "frob design check x --json": "FROB-REF-103"
"#
    );
    assert!(
        validate_full(&bad_code_not_exit3)
            .unwrap_err()
            .starts_with("demo-group:")
    );

    // R3 (schema): expect_exit 4
    let bad_exit4 = format!(
        r#"
demo_id: "bad-r3"
claim_ids: ["clm:GATE-DEMO-01"]
commands: ["frob design check x --json"]
checksums:
  "frob design check x --json": "{VALID_B3}"
expect_exit:
  "frob design check x --json": 4
"#
    );
    assert!(
        validate_full(&bad_exit4)
            .unwrap_err()
            .starts_with("schema:")
    );

    // R4 (demo-group): command with both checksum and compare
    let bad_both_checksum_and_compare = format!(
        r#"
demo_id: "bad-r4"
claim_ids: ["clm:GATE-DEMO-01"]
commands: ["frob design check x --json"]
checksums:
  "frob design check x --json": "{VALID_B3}"
compare:
  "frob design check x --json": ["/result/mass_kg"]
"#
    );
    assert!(
        validate_full(&bad_both_checksum_and_compare)
            .unwrap_err()
            .starts_with("demo-group:")
    );

    // R5 (schema): lane: gpu
    let bad_lane = format!(
        r#"
demo_id: "bad-r5"
claim_ids: ["clm:GATE-DEMO-01"]
commands: ["frob design check x --json"]
checksums:
  "frob design check x --json": "{VALID_B3}"
lane: "gpu"
"#
    );
    assert!(validate_full(&bad_lane).unwrap_err().starts_with("schema:"));

    // R6 (schema): not_evidence_for: claims
    let bad_not_evidence = format!(
        r#"
demo_id: "bad-r6"
claim_ids: ["clm:GATE-DEMO-01"]
commands: ["frob design check x --json"]
checksums:
  "frob design check x --json": "{VALID_B3}"
not_evidence_for: "claims"
"#
    );
    assert!(
        validate_full(&bad_not_evidence)
            .unwrap_err()
            .starts_with("schema:")
    );

    // R7 (demo-group): expectation keyed by a command line not in commands
    let bad_unlisted_cmd = format!(
        r#"
demo_id: "bad-r7"
claim_ids: ["clm:GATE-DEMO-01"]
commands: ["frob design check x --json"]
checksums:
  "frob design check x --json": "{VALID_B3}"
expect:
  "frob design check OTHER --json": "expected/other.json"
"#
    );
    assert!(
        validate_full(&bad_unlisted_cmd)
            .unwrap_err()
            .starts_with("demo-group:")
    );

    // Milestone M9 rejected (schema)
    let bad_m9 = format!(
        r#"
demo_id: "bad-m9"
claim_ids: ["clm:GATE-DEMO-01"]
commands: ["frob design check x --json"]
checksums:
  "frob design check x --json": "{VALID_B3}"
milestone: "M9"
"#
    );
    assert!(validate_full(&bad_m9).unwrap_err().starts_with("schema:"));

    // Four narrowed-shape rejected cases (schema):
    // 1. tier: gpu
    let bad_tier = ok_tier_cpu.replace("tier: \"cpu\"", "tier: \"gpu\"");
    assert!(validate_full(&bad_tier).unwrap_err().starts_with("schema:"));

    // 2. expect_exit: 5
    let bad_exit5 = bad_exit4.replace(": 4", ": 5");
    assert!(
        validate_full(&bad_exit5)
            .unwrap_err()
            .starts_with("schema:")
    );

    // 3. empty compare list
    let bad_empty_compare = r#"
demo_id: "bad-empty-compare"
claim_ids: ["clm:GATE-DEMO-01"]
commands: ["frob design check x --json"]
checksums: {}
compare:
  "frob design check x --json": []
"#;
    assert!(
        validate_full(bad_empty_compare)
            .unwrap_err()
            .starts_with("schema:")
    );

    // 4. actor "Fresh Agent" (not lower-case hyphenated)
    let bad_actor = format!(
        r#"
demo_id: "bad-actor"
claim_ids: ["clm:GATE-DEMO-01"]
commands: ["frob design check x --json"]
checksums:
  "frob design check x --json": "{VALID_B3}"
actors:
  - "Fresh Agent"
"#
    );
    assert!(
        validate_full(&bad_actor)
            .unwrap_err()
            .starts_with("schema:")
    );

    // Misspelt key `expect_refusl` reports exact line and key name.
    let bad_typo = "demo_id: \"typo\"\nclaim_ids: [\"clm:GATE-DEMO-01\"]\ncommands: [\"frob doctor --json\"]\nchecksums:\n  \"frob doctor --json\": \"b3:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\"\nexpect_refusl: {}\n";
    let err = validate_demo_yaml_with_line(bad_typo, Some(&gates))
        .expect_err("misspelt key `expect_refusl` must fail");
    assert_eq!(err.line, Some(6));
    assert!(err.message.contains("expect_refusl"), "{err:?}");
}

#[test]
fn format_row_schema_cases() {
    let base_toml =
        fs::read_to_string(repo_root().join("registries/formats.toml")).expect("read formats.toml");

    // Enrich all 13 plan rows with float_rule & view_kind, plus writer on FMT-FROBCERT
    // and auditor_reader on FMT-FRUN.
    let mut enriched = String::new();
    let mut current_id = String::new();
    for line in base_toml.lines() {
        enriched.push_str(line);
        enriched.push('\n');
        if let Some(rest) = line.strip_prefix("id = \"")
            && let Some(id) = rest.strip_suffix('"')
        {
            current_id = id.to_owned();
        }
        if line == "encoding = \"canonical\"" {
            enriched.push_str("float_rule = \"exact-rational\"\n");
            enriched.push_str("view_kind = \"none\"\n");
            if current_id == "FMT-FROBCERT" {
                enriched.push_str("writer = \"frob-lemma\"\n");
            }
            if current_id == "FMT-FRUN" {
                enriched.push_str("auditor_reader = [\"crates/frob-cert/src/run.rs\"]\n");
            }
        }
    }

    let reg = parse_formats_toml_strict(enriched.as_bytes())
        .expect("13 enriched plan rows must validate");
    assert_eq!(reg.formats.len(), 13);
    assert_eq!(PLAN_FORMAT_IDS.len(), 13);
    let cert_row = reg
        .formats
        .iter()
        .find(|r| r.id == "FMT-FROBCERT")
        .expect("FMT-FROBCERT");
    assert_eq!(cert_row.writer.as_deref(), Some("frob-lemma"));
    let run_row = reg
        .formats
        .iter()
        .find(|r| r.id == "FMT-FRUN")
        .expect("FMT-FRUN");
    assert_eq!(
        run_row.auditor_reader,
        vec!["crates/frob-cert/src/run.rs".to_owned()]
    );

    // Synthetic 14th row WITH `decision` is accepted.
    let mut with_14th_ok = enriched.clone();
    with_14th_ok.push_str(
        r#"
[[format]]
id = "FMT-FSYNTH"
extension = ".fsynth"
schema = "frob.synth/1"
owner = "frob-synth"
producers = ["frob-synth"]
consumers = ["frob-synth", "frob-cli"]
encoding = "view"
float_rule = "shortest-roundtrip"
view_kind = "lossless"
decision = "docs/adr/ADR-WS-06-format-rows.md"
"#,
    );
    let reg14 = parse_formats_toml_strict(with_14th_ok.as_bytes())
        .expect("synthetic 14th row with decision must validate");
    assert_eq!(reg14.formats.len(), 14);

    // --- Four rejected rows from Acceptance Criterion 2 ---
    // 1. writer equal to owner
    let bad_writer_eq_owner = enriched.replace("writer = \"frob-lemma\"", "writer = \"frob-cert\"");
    let err1 = parse_formats_toml_strict(bad_writer_eq_owner.as_bytes())
        .expect_err("writer equal to owner must be rejected");
    assert!(err1.message.contains("writer"), "{err1}");

    // 2. auditor_reader on a non-run row (FMT-FBOT)
    let bad_auditor_other = enriched.replacen(
        "view_kind = \"none\"\n",
        "view_kind = \"none\"\nauditor_reader = [\"crates/frob-cert/src/fbot.rs\"]\n",
        1,
    );
    let err2 = parse_formats_toml_strict(bad_auditor_other.as_bytes())
        .expect_err("auditor_reader on non-FMT-FRUN row must be rejected");
    assert!(err2.message.contains("auditor_reader"), "{err2}");

    // 3. 14th row without `decision`
    let bad_14th_no_decision =
        with_14th_ok.replace("decision = \"docs/adr/ADR-WS-06-format-rows.md\"\n", "");
    let err3 = parse_formats_toml_strict(bad_14th_no_decision.as_bytes())
        .expect_err("14th row without decision must be rejected");
    assert!(err3.message.contains("decision"), "{err3}");

    // 4. `decision` on one of the 13 plan rows (FMT-FBOT)
    let bad_decision_on_plan = enriched.replacen(
        "view_kind = \"none\"\n",
        "view_kind = \"none\"\ndecision = \"docs/adr/ADR-WS-06-format-rows.md\"\n",
        1,
    );
    let err4 = parse_formats_toml_strict(bad_decision_on_plan.as_bytes())
        .expect_err("decision on one of the 13 plan rows must be rejected");
    assert!(err4.message.contains("decision"), "{err4}");

    // Negative control: view row with view_kind = "none" rejected.
    let bad_view_none = with_14th_ok.replace("view_kind = \"lossless\"", "view_kind = \"none\"");
    assert!(parse_formats_toml_strict(bad_view_none.as_bytes()).is_err());
}

#[test]
fn pending_reader_reported_then_error() {
    let bytes = fs::read(repo_root().join("schemas/demo.schema.json")).expect("read demo schema");

    // At M0, a pending reader is reported cleanly as Pending (not an error).
    let at_m0 = check_schema_keys(
        "demo",
        &bytes,
        ReaderSpec::Pending("demo"),
        "M0",
        OwnerAuditMode::Skip,
    )
    .expect("pending reader must be reported cleanly at M0");
    assert_eq!(
        at_m0,
        AgreementOutcome::Pending {
            file_kind: "demo".to_owned(),
            milestone: "M0".to_owned(),
        }
    );

    // At M1 exit (and later), a pending reader is an error.
    let at_m1 = check_schema_keys(
        "demo",
        &bytes,
        ReaderSpec::Pending("demo"),
        "M1",
        OwnerAuditMode::Skip,
    )
    .expect_err("pending reader must fail at M1 exit");
    assert!(
        at_m1
            .iter()
            .any(|e| e.detail.contains("pending: demo") && e.detail.contains("M1")),
        "{at_m1:?}"
    );
}

#[test]
fn metamorphic_reordering_changes_nothing() {
    let bytes = fs::read(repo_root().join("schemas/demo.schema.json")).expect("read demo schema");

    // Reverse reader table entries.
    let mut reversed_table: Vec<KeySpec> = demo_reader::KEYS.to_vec();
    reversed_table.reverse();

    // Reverse top-level `properties` order inside the schema JSON.
    let doc = admit(&bytes, &Limits::default()).expect("parse demo schema");
    let props = doc
        .root()
        .value
        .get("properties")
        .and_then(|n| n.value.as_object())
        .expect("demo schema properties");
    let mut reversed_props_json = String::from("{");
    for (idx, member) in props.iter().rev().enumerate() {
        if idx > 0 {
            reversed_props_json.push(',');
        }
        let slice = &bytes[member.value.span.start..member.value.span.end];
        let val_str = std::str::from_utf8(slice).expect("UTF-8");
        reversed_props_json.push_str(&format!("\"{}\":{val_str}", member.name));
    }
    reversed_props_json.push('}');
    let reordered_schema = format!(
        r#"{{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "type": "object",
  "required": ["checksums", "commands", "claim_ids", "demo_id"],
  "additionalProperties": false,
  "properties": {reversed_props_json}
}}"#
    );
    let _parsed: &Json<'_> = &admit(reordered_schema.as_bytes(), &Limits::default())
        .expect("reordered schema must be valid JSON")
        .root()
        .value;

    let original = check_schema_keys(
        "demo",
        &bytes,
        ReaderSpec::Active(demo_reader::KEYS),
        "M1",
        OwnerAuditMode::Skip,
    )
    .expect("original passes");
    let reordered = check_schema_keys(
        "demo",
        reordered_schema.as_bytes(),
        ReaderSpec::Active(&reversed_table),
        "M1",
        OwnerAuditMode::Skip,
    )
    .expect("reordered schema and table must produce identical agreement");
    assert_eq!(original, reordered);
}
