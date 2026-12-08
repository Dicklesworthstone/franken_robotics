//! Exact known-answer, adversarial and complete-bundle tests for lp-farkas.
//! The feasibility oracle uses bounded integers independently of auditor arithmetic.

use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use frob_cert::blake3;
use frob_cert::json::{JsonValue, parse_canonical, serialize_canonical};
use frob_cert::kinds::lp_farkas::{
    AUTHORITY, DOMAIN_CHART, FRAME, MAX_DIMENSION, PAYLOAD_SCHEMA, PRIMITIVE_EQUATIONS,
    QUANTIFIERS, recompute_separation,
};
use frob_cert::kinds::registry::{CheckVerdict, KindStatus, Scope, dispatch, lookup};
use frob_cert::kinds::rules::RuleId;
use frob_cert::limits::{COMPILED_LIMITS, Limits};
use frob_cert::schema::{bundle_leaf_digest, validate_bundle_bytes};
use frob_cert::{AuditReport, Verdict, audit_bytes, audit_bytes_with_query};

fn s(value: &str) -> JsonValue {
    JsonValue::Str(value.to_string())
}

fn strings(values: &[&str]) -> JsonValue {
    JsonValue::Arr(values.iter().map(|value| s(value)).collect())
}

fn obj(entries: Vec<(&str, JsonValue)>) -> JsonValue {
    JsonValue::Obj(
        entries
            .into_iter()
            .map(|(key, value)| (key.to_string(), value))
            .collect(),
    )
}

fn set(value: &mut JsonValue, key: &str, replacement: JsonValue) {
    let JsonValue::Obj(entries) = value else {
        panic!("object expected")
    };
    if let Some((_, slot)) = entries.iter_mut().find(|(name, _)| name == key) {
        *slot = replacement;
    } else {
        entries.push((key.to_string(), replacement));
    }
}

fn field_mut<'a>(value: &'a mut JsonValue, key: &str) -> &'a mut JsonValue {
    let JsonValue::Obj(entries) = value else {
        panic!("object expected")
    };
    &mut entries
        .iter_mut()
        .find(|(name, _)| name == key)
        .expect("field")
        .1
}

fn payload(
    rows: &[&[&str]],
    rhs: &[&str],
    capacities: &[&str],
    floors: &[&str],
    multipliers: &[&str],
) -> JsonValue {
    obj(vec![
        ("schema", s(PAYLOAD_SCHEMA)),
        ("authority", s(AUTHORITY)),
        (
            "ports_ordered",
            JsonValue::Arr(
                (0..capacities.len())
                    .map(|index| s(&format!("port-{index}")))
                    .collect(),
            ),
        ),
        (
            "matrix",
            JsonValue::Arr(rows.iter().map(|row| strings(row)).collect()),
        ),
        ("rhs_newton", strings(rhs)),
        ("capacities_newton", strings(capacities)),
        ("force_floors_newton", strings(floors)),
        ("multipliers", strings(multipliers)),
    ])
}

fn ka208() -> JsonValue {
    let mut value = payload(
        &[
            &["1", "1", "1", "1"],
            &["1", "1", "-1", "-1"],
            &["1", "-1", "1", "-1"],
        ],
        &["400", "180", "150"],
        &["160", "160", "160", "160"],
        &["0", "0", "0", "0"],
        &["0", "1/2", "1/2"],
    );
    set(
        &mut value,
        "ports_ordered",
        strings(&["++", "+-", "-+", "--"]),
    );
    value
}

fn authority_assumptions() -> JsonValue {
    JsonValue::Arr(vec![obj(vec![
        ("id", s("authority")),
        ("value", s(AUTHORITY)),
        ("survives", s("grow")),
    ])])
}

fn make_bundle(payload: JsonValue) -> JsonValue {
    let domain = obj(vec![
        ("chart", s(DOMAIN_CHART)),
        (
            "cell",
            obj(vec![
                ("lo", strings(&["0", "1"])),
                ("hi", strings(&["0", "1"])),
                (
                    "closed",
                    JsonValue::Arr(vec![JsonValue::Bool(true), JsonValue::Bool(true)]),
                ),
            ]),
        ),
    ]);
    let policy = obj(vec![
        ("kind", s("independent-box")),
        ("authority", s(AUTHORITY)),
        ("randomization", s("none")),
    ]);
    let policy_digest = blake3::hash_hex(serialize_canonical(&policy).as_bytes());
    let statement = obj([
        "schema",
        "ports_ordered",
        "matrix",
        "rhs_newton",
        "capacities_newton",
        "force_floors_newton",
    ]
    .iter()
    .map(|key| (*key, payload.get(key).expect("statement field").clone()))
    .collect());
    let query = obj(vec![
        ("schema", s("frob.mission.query/1")),
        ("assumptions", authority_assumptions()),
        ("domain", domain.clone()),
        ("model", s("linear-system:stance-ka208")),
        ("policy_class", policy),
        ("quantifiers", strings(QUANTIFIERS)),
        ("statement", statement),
    ]);
    let query_bytes = serialize_canonical(&query);
    obj(vec![
        ("schema", s("frob.cert/1")),
        ("assumptions", authority_assumptions()),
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
                ("kind", s("family-exclusion")),
                ("class", s("Certified")),
                ("horizon", s("static")),
                ("quantifiers", strings(QUANTIFIERS)),
            ]),
        ),
        (
            "definitions",
            obj(vec![
                ("units", s("SI")),
                ("frame", s(FRAME)),
                ("clocks", JsonValue::Arr(vec![])),
                (
                    "ports_ordered",
                    payload.get("ports_ordered").unwrap().clone(),
                ),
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
                ("model", s("linear-system:stance-ka208")),
                ("policy_class", s(&policy_digest)),
            ]),
        ),
        (
            "proof",
            obj(vec![
                ("kind", s("lp-farkas")),
                ("version", JsonValue::Int(1)),
                ("primitive_equations", strings(PRIMITIVE_EQUATIONS)),
                ("payload", payload),
            ]),
        ),
        (
            "query",
            obj(vec![
                ("blake3", s(&blake3::hash_hex(query_bytes.as_bytes()))),
                ("bytes", s(&query_bytes)),
            ]),
        ),
        (
            "review",
            obj(vec![("equations_reviewed", JsonValue::Bool(false))]),
        ),
    ])
}

fn serialize_bundle(bundle: &mut JsonValue) -> Vec<u8> {
    let digest = bundle_leaf_digest(bundle).expect("leaf digest");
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

fn query_of(bundle: &JsonValue) -> JsonValue {
    let bytes = bundle
        .get("query")
        .unwrap()
        .get("bytes")
        .unwrap()
        .as_str()
        .unwrap();
    parse_canonical(bytes.as_bytes(), &COMPILED_LIMITS).unwrap()
}

fn replace_query(bundle: &mut JsonValue, query: &JsonValue) {
    let bytes = serialize_canonical(query);
    set(field_mut(bundle, "query"), "bytes", s(&bytes));
    set(
        field_mut(bundle, "query"),
        "blake3",
        s(&blake3::hash_hex(bytes.as_bytes())),
    );
}

fn assert_rejection(report: &AuditReport, expected: RuleId) {
    match &report.verdict {
        Verdict::Reject { rule, .. } => assert_eq!(*rule, expected.as_str(), "{report:?}"),
        other => panic!("expected {expected}, got {other:?}"),
    }
    assert!(report.recomputed_values.is_none(), "{report:?}");
}

#[test]
fn ka208_accepts_with_exact_independently_recomputed_support() {
    let bytes = bundle_bytes(ka208());
    validate_bundle_bytes(&bytes, None, &COMPILED_LIMITS).expect("complete envelope");
    let report = audit_bytes(&bytes);
    assert_eq!(report.verdict, Verdict::Accept, "{report:?}");
    let values = report.recomputed_values.as_ref().expect("computed values");
    assert_eq!(values.get("z"), Some(&strings(&["1", "0", "0", "-1"])));
    assert_eq!(values.get("beta"), Some(&s("160")));
    assert_eq!(values.get("y_tw"), Some(&s("165")));
    assert_eq!(values.get("gap"), Some(&s("5")));
    assert_eq!(report.canonical_bytes.as_deref(), Some(bytes.as_slice()));
    assert_eq!(audit_bytes(&bytes), report);
}

#[test]
fn equality_perturbed_and_zero_duals_reject_despite_consistent_hashes() {
    let mut equality = ka208();
    set(&mut equality, "rhs_newton", strings(&["400", "180", "140"]));
    let mut perturbed = ka208();
    set(&mut perturbed, "multipliers", strings(&["0", "1/2", "1/3"]));
    let mut zero = ka208();
    set(&mut zero, "multipliers", strings(&["0", "0", "0"]));
    for input in [equality, perturbed, zero] {
        let bytes = bundle_bytes(input);
        validate_bundle_bytes(&bytes, None, &COMPILED_LIMITS).expect("schema and hashes valid");
        assert_rejection(&audit_bytes(&bytes), RuleId::LpFarkasSeparation);
    }
}

#[test]
fn bounds_query_mismatch_precedes_the_non_strict_dual_failure() {
    let mut bundle = make_bundle(ka208());
    let body = field_mut(field_mut(&mut bundle, "proof"), "payload");
    set(
        body,
        "capacities_newton",
        strings(&["165", "165", "165", "165"]),
    );
    // With these wrong capacities the arithmetic would give beta = y_tw = 165.
    // The binding defect must be reported before that separation failure.
    assert_rejection(
        &audit_bytes(&serialize_bundle(&mut bundle)),
        RuleId::LpFarkasBoundsQuery,
    );

    let mut bundle = make_bundle(ka208());
    let body = field_mut(field_mut(&mut bundle, "proof"), "payload");
    set(body, "multipliers", strings(&["0", "0", "0"]));
    set(body, "rhs_newton", strings(&["401", "180", "150"]));
    assert_rejection(
        &audit_bytes(&serialize_bundle(&mut bundle)),
        RuleId::LpFarkasBoundsQuery,
    );
}

#[test]
fn binding_precedes_bounded_payload_number_parsing() {
    let mut bundle = make_bundle(ka208());
    let body = field_mut(field_mut(&mut bundle, "proof"), "payload");
    set(body, "multipliers", strings(&["0", "2/4", "1/2"]));
    assert_rejection(
        &audit_bytes(&serialize_bundle(&mut bundle)),
        RuleId::NumRationalForm,
    );
    set(
        field_mut(field_mut(&mut bundle, "proof"), "payload"),
        "capacities_newton",
        strings(&["165", "165", "165", "165"]),
    );
    assert_rejection(
        &audit_bytes(&serialize_bundle(&mut bundle)),
        RuleId::LpFarkasBoundsQuery,
    );
}

#[test]
fn positive_force_floors_are_used_on_negative_dual_coordinates() {
    let input = payload(&[&["1"]], &["4"], &["10"], &["5"], &["-1"]);
    let values = recompute_separation(&input, &COMPILED_LIMITS).unwrap();
    assert_eq!(values.z[0].to_slash_string(), "-1");
    assert_eq!(values.beta.to_slash_string(), "-5");
    assert_eq!(values.y_tw.to_slash_string(), "-4");
    assert_eq!(values.gap.to_slash_string(), "1");
    assert_eq!(audit_bytes(&bundle_bytes(input)).verdict, Verdict::Accept);
    let feasible = payload(&[&["1"]], &["4"], &["10"], &["0"], &["-1"]);
    assert_eq!(
        recompute_separation(&feasible, &COMPILED_LIMITS)
            .unwrap_err()
            .rule,
        RuleId::LpFarkasSeparation
    );

    let mut bundle = make_bundle(ka208());
    set(
        field_mut(field_mut(&mut bundle, "proof"), "payload"),
        "force_floors_newton",
        strings(&["0", "0", "0", "1"]),
    );
    assert_rejection(
        &audit_bytes(&serialize_bundle(&mut bundle)),
        RuleId::LpFarkasBoundsQuery,
    );
}

#[test]
fn two_row_integer_multiplier_vectors_are_not_rational_pairs() {
    let input = payload(&[&["1"], &["1"]], &["2", "2"], &["1"], &["0"], &["1", "0"]);
    let report = audit_bytes(&bundle_bytes(input));
    assert_eq!(report.verdict, Verdict::Accept, "{report:?}");
    assert_eq!(report.recomputed_values.unwrap().get("gap"), Some(&s("1")));
}

#[test]
fn exact_box_support_never_excludes_independently_constructed_feasible_systems() {
    for seed in 0_i64..64 {
        let forces = [seed % 5, (seed * 3 + 1) % 7, (seed * 5 + 2) % 11];
        let matrix = [
            [seed % 3 - 1, (seed + 1) % 5 - 2, (seed + 2) % 7 - 3],
            [(seed + 3) % 7 - 3, seed % 5 - 2, (seed + 4) % 3 - 1],
        ];
        let rhs = matrix.map(|row| row.into_iter().zip(forces).map(|(a, f)| a * f).sum::<i64>());
        let rows: Vec<Vec<String>> = matrix
            .iter()
            .map(|row| row.iter().map(ToString::to_string).collect())
            .collect();
        let rows: Vec<Vec<&str>> = rows
            .iter()
            .map(|row| row.iter().map(String::as_str).collect())
            .collect();
        let rhs: Vec<String> = rhs.iter().map(ToString::to_string).collect();
        let rhs: Vec<&str> = rhs.iter().map(String::as_str).collect();
        let floors: Vec<String> = forces.iter().map(|value| (value / 2).to_string()).collect();
        let floors: Vec<&str> = floors.iter().map(String::as_str).collect();
        for y in [[1, 0], [0, 1], [-2, 3], [4, -5], [-7, -9], [0, 0]] {
            let y: Vec<String> = y.iter().map(ToString::to_string).collect();
            let y: Vec<&str> = y.iter().map(String::as_str).collect();
            let input = payload(&[&rows[0], &rows[1]], &rhs, &["4", "6", "10"], &floors, &y);
            let error = recompute_separation(&input, &COMPILED_LIMITS)
                .expect_err("feasible box cannot separate");
            assert_eq!(
                error.rule,
                RuleId::LpFarkasSeparation,
                "seed={seed}, y={y:?}"
            );
        }
    }
}

#[test]
fn port_shape_and_box_bounds_fail_closed() {
    for input in [
        payload(&[], &[], &["1"], &["0"], &[]),
        payload(&[&["1", "0"]], &["2"], &["1"], &["0"], &["1"]),
        payload(&[&["1"]], &[], &["1"], &["0"], &["1"]),
        payload(&[&["1"]], &["2"], &["1"], &["0"], &[]),
    ] {
        assert_eq!(
            recompute_separation(&input, &COMPILED_LIMITS)
                .unwrap_err()
                .rule,
            RuleId::SchemaFieldType
        );
    }
    for (floor, capacity) in [("-1", "1"), ("0", "-1"), ("2", "1")] {
        let input = payload(&[&["1"]], &["2"], &[capacity], &[floor], &["1"]);
        assert_eq!(
            recompute_separation(&input, &COMPILED_LIMITS)
                .unwrap_err()
                .rule,
            RuleId::LpFarkasBoundsQuery
        );
    }
    let mut input = ka208();
    set(
        &mut input,
        "ports_ordered",
        strings(&["++", "+-", "-+", "++"]),
    );
    assert_eq!(
        recompute_separation(&input, &COMPILED_LIMITS)
            .unwrap_err()
            .rule,
        RuleId::SchemaFieldType
    );
    let mut input = ka208();
    set(&mut input, "claimed_gap", s("5"));
    assert_eq!(
        recompute_separation(&input, &COMPILED_LIMITS)
            .unwrap_err()
            .rule,
        RuleId::SchemaUnknownField
    );
}

#[test]
fn rational_forms_are_strict_direct_strings() {
    for malformed in ["2/4", "1/1", "-0", "01", "1/-2", "1/0", "1/2/3", "0.5"] {
        let input = payload(&[&["1"]], &["2"], &["1"], &["0"], &[malformed]);
        assert_eq!(
            recompute_separation(&input, &COMPILED_LIMITS)
                .unwrap_err()
                .rule,
            RuleId::NumRationalForm,
            "{malformed}"
        );
    }
    for malformed in [JsonValue::Int(1), strings(&["1", "1"])] {
        let mut input = payload(&[&["1"]], &["2"], &["1"], &["0"], &["1"]);
        set(&mut input, "multipliers", JsonValue::Arr(vec![malformed]));
        assert_eq!(
            recompute_separation(&input, &COMPILED_LIMITS)
                .unwrap_err()
                .rule,
            RuleId::NumRationalForm
        );
    }
}

#[test]
fn dimensions_counts_operand_bits_and_intermediate_bits_are_bounded() {
    let mut input = ka208();
    set(
        &mut input,
        "matrix",
        JsonValue::Arr(vec![strings(&["1"]); MAX_DIMENSION + 1]),
    );
    assert_eq!(
        recompute_separation(&input, &COMPILED_LIMITS)
            .unwrap_err()
            .rule,
        RuleId::LimitsExceeded
    );
    let mut input = ka208();
    set(
        &mut input,
        "ports_ordered",
        JsonValue::Arr((0..=MAX_DIMENSION).map(|i| s(&format!("p{i}"))).collect()),
    );
    assert_eq!(
        recompute_separation(&input, &COMPILED_LIMITS)
            .unwrap_err()
            .rule,
        RuleId::LimitsExceeded
    );
    let entries = Limits {
        max_numeric_entries: 25,
        ..COMPILED_LIMITS
    };
    assert_eq!(
        recompute_separation(&ka208(), &entries).unwrap_err().rule,
        RuleId::LimitsExceeded
    );
    let bits = Limits {
        max_bigint_bits: 8,
        ..COMPILED_LIMITS
    };
    assert_eq!(
        recompute_separation(&ka208(), &bits).unwrap_err().rule,
        RuleId::LimitsExceeded
    );

    // All inputs fit four bits. Their product 15*15 does not.
    let bits = Limits {
        max_bigint_bits: 4,
        ..COMPILED_LIMITS
    };
    let input = payload(&[&["15"]], &["15"], &["0"], &["0"], &["15"]);
    assert_eq!(
        recompute_separation(&input, &bits).unwrap_err().rule,
        RuleId::LimitsExceeded
    );
    // Each coefficient fits four bits; 15/8 + 1/8 needs a five-bit intermediate
    // numerator before reducing to 2, which must not conceal the oversized step.
    let input = payload(
        &[&["15/8"], &["1/8"]],
        &["0", "0"],
        &["0"],
        &["0"],
        &["1", "1"],
    );
    assert_eq!(
        recompute_separation(&input, &bits).unwrap_err().rule,
        RuleId::LimitsExceeded
    );
}

#[test]
fn large_integer_work_is_bounded_before_expensive_multiplication() {
    let big = "9".repeat(400);
    let input = payload(&[&[big.as_str()]], &["0"], &["0"], &["0"], &[big.as_str()]);
    let error = recompute_separation(&input, &COMPILED_LIMITS).unwrap_err();
    assert_eq!(error.rule, RuleId::LimitsExceeded);
    assert!(error.message.contains("work budget"), "{error}");
}

#[test]
fn every_statement_component_and_ordered_port_definition_is_bound() {
    for (key, replacement) in [
        (
            "matrix",
            JsonValue::Arr(vec![strings(&["1", "1", "1", "1"]); 3]),
        ),
        ("rhs_newton", strings(&["400", "180", "149"])),
        ("capacities_newton", strings(&["161", "160", "160", "160"])),
        ("force_floors_newton", strings(&["0", "0", "0", "1"])),
        ("ports_ordered", strings(&["++", "-+", "+-", "--"])),
    ] {
        let mut bundle = make_bundle(ka208());
        set(
            field_mut(field_mut(&mut bundle, "proof"), "payload"),
            key,
            replacement,
        );
        assert_rejection(
            &audit_bytes(&serialize_bundle(&mut bundle)),
            RuleId::LpFarkasBoundsQuery,
        );
    }
    let mut bundle = make_bundle(ka208());
    set(
        field_mut(&mut bundle, "definitions"),
        "ports_ordered",
        strings(&["++", "-+", "+-", "--"]),
    );
    assert_rejection(
        &audit_bytes(&serialize_bundle(&mut bundle)),
        RuleId::LpFarkasBoundsQuery,
    );
    for (key, replacement) in [
        ("units", s("dimensionless")),
        ("frame", s("unscaled moments")),
        ("clocks", strings(&["tick"])),
    ] {
        let mut bundle = make_bundle(ka208());
        set(field_mut(&mut bundle, "definitions"), key, replacement);
        assert_rejection(
            &audit_bytes(&serialize_bundle(&mut bundle)),
            RuleId::LpFarkasBoundsQuery,
        );
    }
}

#[test]
fn authority_scope_and_unchecked_extra_relations_cannot_be_smuggled_in() {
    let mut input = ka208();
    set(&mut input, "authority", s("passive-equal-spring"));
    assert_rejection(
        &audit_bytes(&bundle_bytes(input)),
        RuleId::LpFarkasAuthority,
    );
    for (key, replacement) in [("kind", "family-inclusion"), ("horizon", "unbounded")] {
        let mut bundle = make_bundle(ka208());
        set(field_mut(&mut bundle, "claim"), key, s(replacement));
        assert_rejection(
            &audit_bytes(&serialize_bundle(&mut bundle)),
            RuleId::KindOutOfScope,
        );
    }
    let mut bundle = make_bundle(ka208());
    set(
        field_mut(&mut bundle, "proof"),
        "primitive_equations",
        strings(&["A*f = w", "hardware is safe"]),
    );
    assert_rejection(
        &audit_bytes(&serialize_bundle(&mut bundle)),
        RuleId::SideConditionRejected,
    );
    for key in ["equations_dag", "receipt"] {
        let mut bundle = make_bundle(ka208());
        set(field_mut(&mut bundle, "proof"), key, s("unverified"));
        assert_rejection(
            &audit_bytes(&serialize_bundle(&mut bundle)),
            RuleId::SchemaUnknownField,
        );
    }
    let mut bundle = make_bundle(ka208());
    set(
        field_mut(&mut bundle, "lineage"),
        "alpha_spend",
        strings(&["1/20"]),
    );
    assert_rejection(
        &audit_bytes(&serialize_bundle(&mut bundle)),
        RuleId::KindOutOfScope,
    );
}

#[test]
fn singleton_domain_is_required_in_both_query_and_bundle() {
    for (key, replacement) in [
        ("hi", strings(&["1", "1"])),
        (
            "closed",
            JsonValue::Arr(vec![JsonValue::Bool(false), JsonValue::Bool(true)]),
        ),
    ] {
        let mut bundle = make_bundle(ka208());
        set(
            field_mut(field_mut(&mut bundle, "domain"), "cell"),
            key,
            replacement,
        );
        let mut query = query_of(&bundle);
        set(&mut query, "domain", bundle.get("domain").unwrap().clone());
        replace_query(&mut bundle, &query);
        assert_rejection(
            &audit_bytes(&serialize_bundle(&mut bundle)),
            RuleId::KindOutOfScope,
        );
    }
    for key in ["hi_closed", "open_ends", "topology"] {
        let mut bundle = make_bundle(ka208());
        set(
            field_mut(field_mut(&mut bundle, "domain"), "cell"),
            key,
            s("unverified"),
        );
        let mut query = query_of(&bundle);
        set(&mut query, "domain", bundle.get("domain").unwrap().clone());
        replace_query(&mut bundle, &query);
        assert_rejection(
            &audit_bytes(&serialize_bundle(&mut bundle)),
            RuleId::SchemaUnknownField,
        );
    }
}

#[test]
fn raw_domain_scope_is_checked_before_untrusted_rational_arithmetic() {
    for invalid in ["not-a-number".to_string(), "9".repeat(8_000)] {
        for embedded_query in [false, true] {
            let mut bundle = make_bundle(ka208());
            let bad_lower = strings(&[invalid.as_str(), "1"]);
            if embedded_query {
                let mut query = query_of(&bundle);
                set(
                    field_mut(field_mut(&mut query, "domain"), "cell"),
                    "lo",
                    bad_lower,
                );
                replace_query(&mut bundle, &query);
            } else {
                set(
                    field_mut(field_mut(&mut bundle, "domain"), "cell"),
                    "lo",
                    bad_lower,
                );
            }
            assert_rejection(
                &audit_bytes(&serialize_bundle(&mut bundle)),
                RuleId::KindOutOfScope,
            );
        }
    }
}

#[test]
fn extra_frame_definitions_cannot_be_silently_discarded() {
    for key in ["origin", "handedness", "sign_convention"] {
        let mut bundle = make_bundle(ka208());
        set(
            field_mut(&mut bundle, "definitions"),
            key,
            s("unverified conflicting definition"),
        );
        assert_rejection(
            &audit_bytes(&serialize_bundle(&mut bundle)),
            RuleId::SchemaUnknownField,
        );
    }
}

#[test]
fn generic_flags_class_and_query_still_precede_checker_arithmetic() {
    let mut bundle = make_bundle(ka208());
    set(
        field_mut(&mut bundle, "authorization"),
        "execution_authorized",
        JsonValue::Bool(true),
    );
    assert_rejection(
        &audit_bytes(&serialize_bundle(&mut bundle)),
        RuleId::FlagsTrue,
    );
    let mut bundle = make_bundle(ka208());
    set(field_mut(&mut bundle, "claim"), "class", s("Proved"));
    assert_rejection(
        &audit_bytes(&serialize_bundle(&mut bundle)),
        RuleId::ClassAboveKindCap,
    );
    let mut bundle = make_bundle(ka208());
    let mut query = query_of(&bundle);
    set(&mut query, "model", s("linear-system:other"));
    replace_query(&mut bundle, &query);
    assert_rejection(
        &audit_bytes(&serialize_bundle(&mut bundle)),
        RuleId::QueryMismatch,
    );
    let mut bundle = make_bundle(ka208());
    let mut query = query_of(&bundle);
    set(&mut query, "unproved_claim", s("all robot designs fail"));
    replace_query(&mut bundle, &query);
    assert_rejection(
        &audit_bytes(&serialize_bundle(&mut bundle)),
        RuleId::SchemaUnknownField,
    );
}

#[test]
fn offered_query_must_match_the_complete_linear_system() {
    let mut bundle = make_bundle(ka208());
    let bytes = serialize_bundle(&mut bundle);
    let mut query = query_of(&bundle);
    let identical = serialize_canonical(&query);
    assert_eq!(
        audit_bytes_with_query(&bytes, Some(identical.as_bytes()), COMPILED_LIMITS, false).verdict,
        Verdict::Accept
    );
    set(
        field_mut(&mut query, "statement"),
        "capacities_newton",
        strings(&["161", "160", "160", "160"]),
    );
    let offered = serialize_canonical(&query);
    assert_rejection(
        &audit_bytes_with_query(&bytes, Some(offered.as_bytes()), COMPILED_LIMITS, false),
        RuleId::QueryMismatch,
    );
}

#[test]
fn enabled_registry_dispatch_executes_real_exact_arithmetic() {
    assert_eq!(lookup("lp-farkas").unwrap().status(), KindStatus::Enabled);
    let checker = dispatch("lp-farkas", 1, Scope::Mission).expect("compiled checker");
    assert_eq!(checker.kind(), "lp-farkas");
    assert_eq!(checker.version(), 1);
    assert_eq!(checker.check(&ka208()), CheckVerdict::Accept);
    let mut input = ka208();
    set(&mut input, "multipliers", strings(&["0", "1/2", "1/3"]));
    assert!(matches!(
        checker.check(&input),
        CheckVerdict::Reject {
            rule: RuleId::LpFarkasSeparation,
            ..
        }
    ));
}

#[test]
fn cli_verifies_real_bundles_recomputes_support_and_preserves_bytes() {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let directory =
        std::env::temp_dir().join(format!("frob-farkas-{}-{stamp}", std::process::id()));
    fs::create_dir_all(&directory).unwrap();
    let accepted_path = directory.join("accepted.frobcert");
    let rejected_path = directory.join("rejected.frobcert");
    let serialized_path = directory.join("reserialized.frobcert");
    let accepted = bundle_bytes(ka208());
    fs::write(&accepted_path, &accepted).unwrap();
    let mut rejected = ka208();
    set(&mut rejected, "multipliers", strings(&["0", "1/2", "1/3"]));
    fs::write(&rejected_path, bundle_bytes(rejected)).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_frob-verify"))
        .env_clear()
        .current_dir(&directory)
        .args(["--json", "--reserialize"])
        .arg(&serialized_path)
        .arg(&accepted_path)
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(fs::read(serialized_path).unwrap(), accepted);
    let json = parse_canonical(
        output.stdout.strip_suffix(b"\n").unwrap_or(&output.stdout),
        &COMPILED_LIMITS,
    )
    .unwrap();
    let report = &json.get("reports").unwrap().as_arr().unwrap()[0];
    assert_eq!(
        report.get("verdict").and_then(JsonValue::as_str),
        Some("accept")
    );
    let values = report.get("recomputed_values").unwrap();
    assert_eq!(values.get("beta"), Some(&s("160")));
    assert_eq!(values.get("y_tw"), Some(&s("165")));
    assert_eq!(values.get("gap"), Some(&s("5")));
    let output = Command::new(env!("CARGO_BIN_EXE_frob-verify"))
        .env_clear()
        .current_dir(&directory)
        .arg("--json")
        .arg(rejected_path)
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(3),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
