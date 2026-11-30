//! Known-answer and adversarial tests for the independent rational LDLT checker.
//! Matrices are explicit small rational instances or independently constructed L D L^T.

use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use frob_cert::bigint::BigInt;
use frob_cert::blake3;
use frob_cert::json::{JsonValue, parse_canonical, serialize_canonical};
use frob_cert::kinds::rational_ldlt::{
    CLAIM, MAX_MATRIX_DIMENSION, PAYLOAD_SCHEMA, PRIMITIVE_EQUATIONS, recompute_pivots,
};
use frob_cert::kinds::registry::{CheckVerdict, KindStatus, Scope, dispatch, lookup};
use frob_cert::kinds::rules::RuleId;
use frob_cert::limits::{COMPILED_LIMITS, Limits};
use frob_cert::schema::{bundle_leaf_digest, validate_bundle_bytes};
use frob_cert::{AuditReport, Verdict, audit_bytes, audit_bytes_with_query};

fn s(value: &str) -> JsonValue {
    JsonValue::Str(value.to_string())
}

fn obj(entries: Vec<(&str, JsonValue)>) -> JsonValue {
    JsonValue::Obj(
        entries
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
    )
}

fn set(value: &mut JsonValue, key: &str, replacement: JsonValue) {
    let JsonValue::Obj(entries) = value else {
        panic!("expected object");
    };
    if let Some((_, slot)) = entries.iter_mut().find(|(k, _)| k == key) {
        *slot = replacement;
    } else {
        entries.push((key.to_string(), replacement));
    }
}

fn field_mut<'a>(value: &'a mut JsonValue, key: &str) -> &'a mut JsonValue {
    let JsonValue::Obj(entries) = value else {
        panic!("expected object");
    };
    &mut entries.iter_mut().find(|(k, _)| k == key).expect("field").1
}

fn payload(rows: &[&[&str]]) -> JsonValue {
    obj(vec![
        ("claim", s(CLAIM)),
        (
            "matrix",
            JsonValue::Arr(
                rows.iter()
                    .map(|row| JsonValue::Arr(row.iter().map(|value| s(value)).collect()))
                    .collect(),
            ),
        ),
    ])
}

fn pd_two() -> JsonValue {
    payload(&[&["2", "1"], &["1", "2"]])
}

fn pd_four() -> JsonValue {
    payload(&[
        &["1", "0", "0", "1"],
        &["0", "1/3", "0", "0"],
        &["0", "0", "1/3", "0"],
        &["1", "0", "0", "2"],
    ])
}

fn make_bundle(payload: JsonValue) -> JsonValue {
    let domain = obj(vec![
        ("chart", s("fixed matrix instance")),
        (
            "cell",
            obj(vec![
                ("lo", JsonValue::Arr(vec![s("0"), s("1")])),
                ("hi", JsonValue::Arr(vec![s("0"), s("1")])),
            ]),
        ),
    ]);
    let policy = obj(vec![
        ("kind", s("fixed-matrix")),
        ("randomization", s("none")),
    ]);
    let policy_digest = blake3::hash_hex(serialize_canonical(&policy).as_bytes());
    let query = obj(vec![
        ("assumptions", JsonValue::Arr(vec![])),
        ("domain", domain.clone()),
        ("model", s("matrix:synthetic")),
        ("policy_class", policy),
        ("quantifiers", JsonValue::Arr(vec![])),
        ("schema", s("frob.kernel.query/1")),
        (
            "statement",
            obj(vec![
                ("claim", payload.get("claim").expect("claim").clone()),
                ("matrix", payload.get("matrix").expect("matrix").clone()),
                ("schema", s(PAYLOAD_SCHEMA)),
            ]),
        ),
    ]);
    let query_bytes = serialize_canonical(&query);
    obj(vec![
        ("schema", s("frob.cert/1")),
        ("assumptions", JsonValue::Arr(vec![])),
        (
            "authorization",
            obj(vec![
                ("execution_authorized", JsonValue::Bool(false)),
                ("hardware_safety_signoff", JsonValue::Bool(false)),
                ("sim_to_real_certified", JsonValue::Bool(false)),
            ]),
        ),
        (
            "checker",
            obj(vec![("name", s("frob-verify")), ("build", s("0.0.1"))]),
        ),
        (
            "claim",
            obj(vec![
                ("kind", s("kernel-identity")),
                ("class", s("Certified")),
                ("horizon", s("none")),
                ("quantifiers", JsonValue::Arr(vec![])),
            ]),
        ),
        (
            "definitions",
            obj(vec![
                ("units", s("dimensionless")),
                ("frame", s("matrix basis")),
                ("clocks", JsonValue::Arr(vec![])),
                ("ports_ordered", JsonValue::Arr(vec![])),
            ]),
        ),
        ("domain", domain),
        ("expected_verdict", s("accept")),
        (
            "lineage",
            obj(vec![
                ("alpha_spend", JsonValue::Arr(vec![])),
                ("merkle_root", s("")),
            ]),
        ),
        (
            "plant",
            obj(vec![
                ("model", s("matrix:synthetic")),
                ("policy_class", s(&policy_digest)),
            ]),
        ),
        (
            "proof",
            obj(vec![
                ("kind", s("rational-ldlt")),
                ("version", JsonValue::Int(1)),
                ("payload", payload),
                (
                    "primitive_equations",
                    JsonValue::Arr(PRIMITIVE_EQUATIONS.iter().map(|value| s(value)).collect()),
                ),
            ]),
        ),
        (
            "query",
            obj(vec![
                ("blake3", s(&blake3::hash_hex(query_bytes.as_bytes()))),
                ("bytes", s(&query_bytes)),
            ]),
        ),
    ])
}

fn serialize_bundle(bundle: &mut JsonValue) -> Vec<u8> {
    let digest = bundle_leaf_digest(bundle).expect("single-bundle digest");
    set(
        field_mut(bundle, "lineage"),
        "merkle_root",
        s(&blake3::to_hex(&digest)),
    );
    serialize_canonical(bundle).into_bytes()
}

fn bundle_bytes(payload: JsonValue) -> Vec<u8> {
    serialize_bundle(&mut make_bundle(payload))
}

fn embedded_query(bundle: &JsonValue) -> JsonValue {
    parse_canonical(
        bundle
            .get("query")
            .unwrap()
            .get("bytes")
            .unwrap()
            .as_str()
            .unwrap()
            .as_bytes(),
        &COMPILED_LIMITS,
    )
    .unwrap()
}

fn replace_query(bundle: &mut JsonValue, query: &JsonValue) {
    let bytes = serialize_canonical(query);
    let query_block = field_mut(bundle, "query");
    set(query_block, "bytes", s(&bytes));
    set(
        query_block,
        "blake3",
        s(&blake3::hash_hex(bytes.as_bytes())),
    );
}

fn pivots(report: &AuditReport) -> Vec<&str> {
    report
        .recomputed_values
        .as_ref()
        .expect("accepting arithmetic report")
        .get("pivots")
        .unwrap()
        .as_arr()
        .unwrap()
        .iter()
        .map(|value| value.as_str().unwrap())
        .collect()
}

fn assert_rejection(report: &AuditReport, expected_rule: RuleId) {
    match &report.verdict {
        Verdict::Reject { rule, .. } => assert_eq!(*rule, expected_rule.as_str(), "{report:?}"),
        other => panic!("expected rejection, got {other:?}"),
    }
    assert!(report.recomputed_values.is_none());
}

#[test]
fn exact_known_answers_accept_and_recompute_pivots() {
    for (input, expected) in [
        (pd_two(), vec!["2", "3/2"]),
        (pd_four(), vec!["1", "1/3", "1/3", "1"]),
        (payload(&[&["5/7"]]), vec!["5/7"]),
    ] {
        let bytes = bundle_bytes(input);
        validate_bundle_bytes(&bytes, None, &COMPILED_LIMITS).expect("complete valid envelope");
        let report = audit_bytes(&bytes);
        assert_eq!(report.verdict, Verdict::Accept, "{report:?}");
        assert_eq!(pivots(&report), expected);
        assert_eq!(report.canonical_bytes.as_deref(), Some(bytes.as_slice()));
    }
}

#[test]
fn nonpositive_pivots_are_rejected_even_with_consistent_hashes() {
    for input in [
        payload(&[&["1", "2"], &["2", "1"]]),
        payload(&[&["1", "-1"], &["-1", "1"]]),
        payload(&[&["0"]]),
        payload(&[&["-1"]]),
        payload(&[
            &["1", "0", "0", "1"],
            &["0", "1/3", "0", "0"],
            &["0", "0", "1/3", "0"],
            &["1", "0", "0", "1"],
        ]),
    ] {
        let bytes = bundle_bytes(input);
        validate_bundle_bytes(&bytes, None, &COMPILED_LIMITS).expect("hashes and schema are valid");
        assert_rejection(&audit_bytes(&bytes), RuleId::RationalLdltCheckFailed);
    }
}

#[test]
fn supplied_pivots_are_annotations_never_acceptance_evidence() {
    let mut positive = pd_two();
    set(
        &mut positive,
        "pivots",
        JsonValue::Arr(vec![s("-999"), s("0")]),
    );
    let report = audit_bytes(&bundle_bytes(positive));
    assert_eq!(report.verdict, Verdict::Accept);
    assert_eq!(pivots(&report), vec!["2", "3/2"]);

    let mut negative = payload(&[&["1", "2"], &["2", "1"]]);
    set(
        &mut negative,
        "pivots",
        JsonValue::Arr(vec![s("1"), s("1")]),
    );
    assert_rejection(
        &audit_bytes(&bundle_bytes(negative)),
        RuleId::RationalLdltCheckFailed,
    );
}

#[test]
fn shape_symmetry_and_payload_fields_fail_closed() {
    for input in [
        payload(&[]),
        payload(&[&["1", "0"], &["0"]]),
        payload(&[&["2", "1"], &["0", "2"]]),
    ] {
        assert_eq!(
            recompute_pivots(&input, &COMPILED_LIMITS).unwrap_err().rule,
            RuleId::RationalLdltCheckFailed
        );
    }

    let mut input = pd_two();
    set(&mut input, "claim", s("positive semidefinite"));
    assert_eq!(
        recompute_pivots(&input, &COMPILED_LIMITS).unwrap_err().rule,
        RuleId::RationalLdltCheckFailed
    );
    let mut input = pd_two();
    set(&mut input, "unproved_relation", s("A derives from a robot"));
    assert_eq!(
        recompute_pivots(&input, &COMPILED_LIMITS).unwrap_err().rule,
        RuleId::SchemaUnknownField
    );
    let mut input = pd_two();
    set(&mut input, "pivots", JsonValue::Arr(vec![s("2")]));
    assert_eq!(
        recompute_pivots(&input, &COMPILED_LIMITS).unwrap_err().rule,
        RuleId::SchemaFieldType
    );
}

#[test]
fn rational_encoding_is_strict_and_typed() {
    for bad in ["6/28", "3/1", "-0", "1/-2", "01", "1/0", "1/2/3"] {
        let input = payload(&[&[bad]]);
        let error = recompute_pivots(&input, &COMPILED_LIMITS).unwrap_err();
        assert_eq!(error.rule, RuleId::NumRationalForm, "{bad}");
        assert_eq!(error.refusal, Some("FROB-REF-849"), "{bad}");
    }
    for bad in [JsonValue::Int(1), JsonValue::Arr(vec![s("1"), s("1")])] {
        let input = obj(vec![
            ("claim", s(CLAIM)),
            ("matrix", JsonValue::Arr(vec![JsonValue::Arr(vec![bad])])),
        ]);
        assert_eq!(
            recompute_pivots(&input, &COMPILED_LIMITS).unwrap_err().rule,
            RuleId::NumRationalForm
        );
    }
}

#[test]
fn exact_work_and_numeric_limits_are_enforced() {
    let input = obj(vec![
        ("claim", s(CLAIM)),
        (
            "matrix",
            JsonValue::Arr(vec![JsonValue::Arr(vec![]); MAX_MATRIX_DIMENSION + 1]),
        ),
    ]);
    assert_eq!(
        recompute_pivots(&input, &COMPILED_LIMITS).unwrap_err().rule,
        RuleId::LimitsExceeded
    );
    let entries_limit = Limits {
        max_numeric_entries: 3,
        ..COMPILED_LIMITS
    };
    assert_eq!(
        recompute_pivots(&pd_two(), &entries_limit)
            .unwrap_err()
            .rule,
        RuleId::LimitsExceeded
    );
    let bits_limit = Limits {
        max_bigint_bits: 2,
        ..COMPILED_LIMITS
    };
    let input = payload(&[&["3", "1"], &["1", "3"]]);
    assert_eq!(
        recompute_pivots(&input, &bits_limit).unwrap_err().rule,
        RuleId::LimitsExceeded
    );
    assert_rejection(
        &audit_bytes_with_query(&bundle_bytes(input), None, bits_limit, false),
        RuleId::LimitsExceeded,
    );
}

#[test]
fn arithmetic_growth_is_checked_before_a_result_can_accept() {
    // Every input fits, but the second elimination pivot requires squaring 2^8192.
    let large = BigInt::one().shl_bits(8192).unwrap().to_decimal_string();
    let input = payload(&[&["1", &large], &[&large, "1"]]);
    assert_eq!(
        recompute_pivots(&input, &COMPILED_LIMITS).unwrap_err().rule,
        RuleId::LimitsExceeded
    );
}

#[test]
fn simultaneous_row_column_permutations_preserve_positive_definiteness() {
    let source = [
        ["1", "0", "0", "1"],
        ["0", "1/3", "0", "0"],
        ["0", "0", "1/3", "0"],
        ["1", "0", "0", "2"],
    ];
    for permutation in [[0, 1, 2, 3], [3, 2, 1, 0], [1, 3, 0, 2], [2, 0, 3, 1]] {
        let rows: Vec<Vec<&str>> = permutation
            .iter()
            .map(|&i| permutation.iter().map(|&j| source[i][j]).collect())
            .collect();
        let rows: Vec<&[&str]> = rows.iter().map(Vec::as_slice).collect();
        assert!(
            audit_bytes(&bundle_bytes(payload(&rows)))
                .verdict
                .is_accept()
        );
    }
}

#[test]
fn independently_constructed_integer_factors_recover_the_given_diagonal() {
    // This oracle builds A using ordinary bounded integers, not the auditor's rational routines.
    for seed in 0_i64..24 {
        let l = [
            [1, 0, 0],
            [seed % 5 - 2, 1, 0],
            [seed % 7 - 3, seed % 3 - 1, 1],
        ];
        let diagonal = [1 + seed % 3, 2 + seed % 5, 1 + seed % 7];
        let rows: Vec<Vec<String>> = (0..3)
            .map(|i| {
                (0..3)
                    .map(|j| {
                        (0..3)
                            .map(|k| l[i][k] * diagonal[k] * l[j][k])
                            .sum::<i64>()
                            .to_string()
                    })
                    .collect()
            })
            .collect();
        let row_refs: Vec<Vec<&str>> = rows
            .iter()
            .map(|row| row.iter().map(String::as_str).collect())
            .collect();
        let row_slices: Vec<&[&str]> = row_refs.iter().map(Vec::as_slice).collect();
        let result = recompute_pivots(&payload(&row_slices), &COMPILED_LIMITS).unwrap();
        let actual: Vec<String> = result.iter().map(|value| value.to_slash_string()).collect();
        let expected: Vec<String> = diagonal.iter().map(ToString::to_string).collect();
        assert_eq!(actual, expected, "seed {seed}");
    }
}

#[test]
fn changing_a_positive_matrix_without_changing_the_query_is_rejected() {
    let mut bundle = make_bundle(pd_two());
    let different = payload(&[&["3", "1"], &["1", "3"]]);
    set(field_mut(&mut bundle, "proof"), "payload", different);
    let bytes = serialize_bundle(&mut bundle);
    assert_rejection(&audit_bytes(&bytes), RuleId::QueryMismatch);
}

#[test]
fn offered_query_binds_the_entire_statement_not_just_generic_fields() {
    let mut bundle = make_bundle(pd_two());
    let bytes = serialize_bundle(&mut bundle);
    let query = embedded_query(&bundle);
    let identical = serialize_canonical(&query);
    assert!(
        audit_bytes_with_query(&bytes, Some(identical.as_bytes()), COMPILED_LIMITS, false)
            .verdict
            .is_accept()
    );
    let whitespace = format!(" \n{identical}\n ");
    assert!(
        audit_bytes_with_query(&bytes, Some(whitespace.as_bytes()), COMPILED_LIMITS, false)
            .verdict
            .is_accept()
    );

    let mut changed = query.clone();
    let different = payload(&[&["3", "1"], &["1", "3"]]);
    set(
        field_mut(&mut changed, "statement"),
        "matrix",
        different.get("matrix").unwrap().clone(),
    );
    let offered = serialize_canonical(&changed);
    assert_rejection(
        &audit_bytes_with_query(&bytes, Some(offered.as_bytes()), COMPILED_LIMITS, false),
        RuleId::QueryMismatch,
    );
    let mut changed = query;
    set(&mut changed, "model", s("matrix:other"));
    let offered = serialize_canonical(&changed);
    assert_rejection(
        &audit_bytes_with_query(&bytes, Some(offered.as_bytes()), COMPILED_LIMITS, false),
        RuleId::QueryMismatch,
    );
}

#[test]
fn embedded_model_schema_and_statement_fields_are_bound() {
    let mut bundle = make_bundle(pd_two());
    let mut query = embedded_query(&bundle);
    set(&mut query, "model", s("matrix:other"));
    replace_query(&mut bundle, &query);
    assert_rejection(
        &audit_bytes(&serialize_bundle(&mut bundle)),
        RuleId::QueryMismatch,
    );

    let mut bundle = make_bundle(pd_two());
    let mut query = embedded_query(&bundle);
    set(
        field_mut(&mut query, "statement"),
        "schema",
        s("frob.cert.payload.poly-identity/1"),
    );
    replace_query(&mut bundle, &query);
    assert_rejection(
        &audit_bytes(&serialize_bundle(&mut bundle)),
        RuleId::QueryMismatch,
    );

    let mut bundle = make_bundle(pd_two());
    let mut query = embedded_query(&bundle);
    set(
        &mut query,
        "unproved_proposition",
        s("all matrices are positive"),
    );
    replace_query(&mut bundle, &query);
    assert_rejection(
        &audit_bytes(&serialize_bundle(&mut bundle)),
        RuleId::SchemaUnknownField,
    );
}

#[test]
fn a_noncanonical_embedded_query_does_not_accept_via_an_offered_query() {
    let mut bundle = make_bundle(pd_two());
    let offered = serialize_canonical(&embedded_query(&bundle));
    let malformed = format!(" {offered}");
    let query_block = field_mut(&mut bundle, "query");
    set(query_block, "bytes", s(&malformed));
    set(
        query_block,
        "blake3",
        s(&blake3::hash_hex(malformed.as_bytes())),
    );
    let bytes = serialize_bundle(&mut bundle);
    assert_rejection(
        &audit_bytes_with_query(&bytes, Some(offered.as_bytes()), COMPILED_LIMITS, false),
        RuleId::QueryMismatch,
    );
}

#[test]
fn broader_claims_and_extra_primitive_equations_do_not_accept() {
    for (key, value) in [("kind", "analysis"), ("horizon", "unbounded")] {
        let mut bundle = make_bundle(pd_two());
        set(field_mut(&mut bundle, "claim"), key, s(value));
        assert_rejection(
            &audit_bytes(&serialize_bundle(&mut bundle)),
            RuleId::KindOutOfScope,
        );
    }
    let mut bundle = make_bundle(pd_two());
    let quantified = JsonValue::Arr(vec![s("forall_rationals")]);
    set(
        field_mut(&mut bundle, "claim"),
        "quantifiers",
        quantified.clone(),
    );
    let mut query = embedded_query(&bundle);
    set(&mut query, "quantifiers", quantified);
    replace_query(&mut bundle, &query);
    assert_rejection(
        &audit_bytes(&serialize_bundle(&mut bundle)),
        RuleId::KindOutOfScope,
    );

    let mut bundle = make_bundle(pd_two());
    let mut equations: Vec<JsonValue> = PRIMITIVE_EQUATIONS.iter().map(|value| s(value)).collect();
    equations.push(s("this also proves hardware safety"));
    set(
        field_mut(&mut bundle, "proof"),
        "primitive_equations",
        JsonValue::Arr(equations),
    );
    assert_rejection(
        &audit_bytes(&serialize_bundle(&mut bundle)),
        RuleId::SideConditionRejected,
    );
}

#[test]
fn unverified_alternate_equations_receipts_and_alpha_spending_are_rejected() {
    for key in ["equations_dag", "receipt"] {
        let mut bundle = make_bundle(pd_two());
        set(field_mut(&mut bundle, "proof"), key, s("unverified"));
        assert_rejection(
            &audit_bytes(&serialize_bundle(&mut bundle)),
            RuleId::SchemaUnknownField,
        );
    }
    let mut bundle = make_bundle(pd_two());
    set(
        field_mut(&mut bundle, "lineage"),
        "alpha_spend",
        JsonValue::Arr(vec![s("1/20")]),
    );
    assert_rejection(
        &audit_bytes(&serialize_bundle(&mut bundle)),
        RuleId::KindOutOfScope,
    );
}

#[test]
fn class_and_authorization_rules_still_precede_arithmetic() {
    let mut bundle = make_bundle(pd_two());
    set(field_mut(&mut bundle, "claim"), "class", s("Proved"));
    assert_rejection(
        &audit_bytes(&serialize_bundle(&mut bundle)),
        RuleId::ClassAboveKindCap,
    );

    let mut bundle = make_bundle(pd_two());
    set(
        field_mut(&mut bundle, "authorization"),
        "execution_authorized",
        JsonValue::Bool(true),
    );
    assert_rejection(
        &audit_bytes(&serialize_bundle(&mut bundle)),
        RuleId::FlagsTrue,
    );
}

#[test]
fn enabled_registry_dispatch_really_executes_arithmetic() {
    assert_eq!(
        lookup("rational-ldlt").unwrap().status(),
        KindStatus::Enabled
    );
    let checker = dispatch("rational-ldlt", 1, Scope::Kernel).expect("compiled checker");
    assert_eq!(checker.kind(), "rational-ldlt");
    assert_eq!(checker.version(), 1);
    assert_eq!(checker.check(&pd_two()), CheckVerdict::Accept);
    assert!(matches!(
        checker.check(&payload(&[&["1", "2"], &["2", "1"]])),
        CheckVerdict::Reject {
            rule: RuleId::RationalLdltCheckFailed,
            ..
        }
    ));
    assert!(matches!(
        dispatch("interval-root", 1, Scope::Kernel),
        Err(CheckVerdict::Unsupported { .. })
    ));
}

#[test]
fn schema_less_snippets_cannot_bypass_binding_or_arithmetic() {
    for input in [
        obj(vec![("kind", s("rational-ldlt"))]),
        obj(vec![(
            "proof",
            obj(vec![
                ("kind", s("rational-ldlt")),
                ("payload", pd_two()),
                ("version", JsonValue::Int(1)),
            ]),
        )]),
    ] {
        assert_rejection(
            &audit_bytes(serialize_canonical(&input).as_bytes()),
            RuleId::SchemaMissingField,
        );
    }
}

#[test]
fn cli_checks_real_bundles_reports_pivots_and_preserves_exit_codes() {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let directory = std::env::temp_dir().join(format!("frob-ldlt-{}-{stamp}", std::process::id()));
    fs::create_dir_all(&directory).unwrap();
    let accepted_path = directory.join("accepted.frobcert");
    let rejected_path = directory.join("rejected.frobcert");
    let unsupported_path = directory.join("unsupported.frobcert");
    let reserialized_path = directory.join("reserialized.frobcert");
    let query_path = directory.join("different-query.json");
    let accepted = bundle_bytes(pd_two());
    fs::write(&accepted_path, &accepted).unwrap();
    fs::write(
        &rejected_path,
        bundle_bytes(payload(&[&["1", "2"], &["2", "1"]])),
    )
    .unwrap();
    let mut unsupported = make_bundle(pd_two());
    set(
        field_mut(&mut unsupported, "proof"),
        "kind",
        s("interval-root"),
    );
    fs::write(&unsupported_path, serialize_bundle(&mut unsupported)).unwrap();
    let other_query = embedded_query(&make_bundle(payload(&[&["3", "1"], &["1", "3"]])));
    fs::write(&query_path, serialize_canonical(&other_query)).unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_frob-verify"))
        .arg("--json")
        .arg("--reserialize")
        .arg(&reserialized_path)
        .arg(&accepted_path)
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(fs::read(&reserialized_path).unwrap(), accepted);
    let json = parse_canonical(
        output.stdout.strip_suffix(b"\n").unwrap_or(&output.stdout),
        &COMPILED_LIMITS,
    )
    .unwrap();
    let first = &json.get("reports").unwrap().as_arr().unwrap()[0];
    assert_eq!(
        first.get("verdict").and_then(JsonValue::as_str),
        Some("accept")
    );
    assert_eq!(
        first.get("recomputed_values").unwrap().get("pivots"),
        Some(&JsonValue::Arr(vec![s("2"), s("3/2")]))
    );

    for (path, expected_code) in [(&rejected_path, 3), (&unsupported_path, 2)] {
        let output = Command::new(env!("CARGO_BIN_EXE_frob-verify"))
            .arg("--json")
            .arg(path)
            .output()
            .unwrap();
        assert_eq!(
            output.status.code(),
            Some(expected_code),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let output = Command::new(env!("CARGO_BIN_EXE_frob-verify"))
        .arg("--json")
        .arg("--query")
        .arg(query_path)
        .arg(accepted_path)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(3));
}
