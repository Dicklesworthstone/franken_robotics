//! Exact parameter-cell exclusions and independent feasible controls.
//!
//! All mutations are resealed. The generated feasible controls use only small
//! integer arithmetic, independently of the auditor's rational implementation.

use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use frob_cert::blake3;
use frob_cert::json::{JsonValue, parse_canonical, serialize_canonical};
use frob_cert::kinds::lp_farkas::{AUTHORITY, FRAME, PAYLOAD_SCHEMA, QUANTIFIERS};
use frob_cert::kinds::lp_farkas_interval::{
    DOMAIN_CHART, PRIMITIVE_EQUATIONS, PROFILE, recompute_interval,
};
use frob_cert::kinds::rules::RuleId;
use frob_cert::limits::{COMPILED_LIMITS, Limits};
use frob_cert::schema::{bundle_leaf_digest, validate_bundle_bytes};
use frob_cert::{AuditReport, Verdict, audit_bytes, audit_bytes_with_query};

fn s(value: &str) -> JsonValue {
    JsonValue::Str(value.to_owned())
}

fn strings(values: &[&str]) -> JsonValue {
    JsonValue::Arr(values.iter().map(|value| s(value)).collect())
}

fn integers(values: &[i64]) -> JsonValue {
    JsonValue::Arr(values.iter().map(|value| s(&value.to_string())).collect())
}

fn obj(entries: Vec<(&str, JsonValue)>) -> JsonValue {
    JsonValue::Obj(
        entries
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect(),
    )
}

fn field_mut<'a>(value: &'a mut JsonValue, key: &str) -> &'a mut JsonValue {
    let JsonValue::Obj(entries) = value else {
        panic!("expected object")
    };
    &mut entries
        .iter_mut()
        .find(|(name, _)| name == key)
        .expect("field")
        .1
}

fn set(value: &mut JsonValue, key: &str, replacement: JsonValue) {
    let JsonValue::Obj(entries) = value else {
        panic!("expected object")
    };
    if let Some((_, existing)) = entries.iter_mut().find(|(name, _)| name == key) {
        *existing = replacement;
    } else {
        entries.push((key.to_owned(), replacement));
    }
}

fn remove(value: &mut JsonValue, key: &str) {
    let JsonValue::Obj(entries) = value else {
        panic!("expected object")
    };
    entries.retain(|(name, _)| name != key);
}

fn payload_mut(bundle: &mut JsonValue) -> &mut JsonValue {
    field_mut(field_mut(bundle, "proof"), "payload")
}

fn domain(lo: [&str; 2], hi: [&str; 2], closed: [bool; 2]) -> JsonValue {
    obj(vec![
        ("chart", s(DOMAIN_CHART)),
        (
            "cell",
            obj(vec![
                ("lo", strings(&lo)),
                ("hi", strings(&hi)),
                (
                    "closed",
                    JsonValue::Arr(closed.into_iter().map(JsonValue::Bool).collect()),
                ),
            ]),
        ),
    ])
}

fn unit_interval() -> JsonValue {
    domain(["0", "1"], ["1", "1"], [true, true])
}

fn payload(
    rows: &[&[&str]],
    offset: &[&str],
    slope: &[&str],
    capacities: &[&str],
    floors: &[&str],
    multipliers: &[&str],
) -> JsonValue {
    obj(vec![
        ("schema", s(PAYLOAD_SCHEMA)),
        ("profile", s(PROFILE)),
        ("parameter", obj(vec![("name", s("v")), ("unit", s("1/m"))])),
        ("authority", s(AUTHORITY)),
        (
            "ports_ordered",
            JsonValue::Arr(
                (0..capacities.len())
                    .map(|i| s(&format!("port-{i}")))
                    .collect(),
            ),
        ),
        (
            "matrix",
            JsonValue::Arr(rows.iter().map(|row| strings(row)).collect()),
        ),
        (
            "rhs_affine",
            obj(vec![("offset", strings(offset)), ("slope", strings(slope))]),
        ),
        ("capacities_newton", strings(capacities)),
        ("force_floors_newton", strings(floors)),
        ("multipliers", strings(multipliers)),
    ])
}

fn stance() -> JsonValue {
    let mut value = payload(
        &[
            &["1", "1", "1", "1"],
            &["1", "1", "-1", "-1"],
            &["1", "-1", "1", "-1"],
        ],
        &["400", "180", "0"],
        &["0", "0", "30"],
        &["160"; 4],
        &["0"; 4],
        &["0", "1/2", "1/2"],
    );
    set(
        &mut value,
        "ports_ordered",
        strings(&["++", "+-", "-+", "--"]),
    );
    value
}

fn stance_domain() -> JsonValue {
    domain(["14", "3"], ["6", "1"], [false, true])
}

fn scalar(offset: &str, slope: &str) -> JsonValue {
    payload(&[&["1"]], &[offset], &[slope], &["1"], &["0"], &["1"])
}

fn make_bundle(payload: JsonValue, domain: JsonValue) -> JsonValue {
    let assumptions = JsonValue::Arr(vec![obj(vec![
        ("id", s("authority")),
        ("value", s(AUTHORITY)),
        ("survives", s("grow")),
    ])]);
    let policy = obj(vec![
        ("kind", s("independent-box")),
        ("authority", s(AUTHORITY)),
        ("randomization", s("none")),
    ]);
    let interval = payload.get("profile").is_some();
    let keys: &[&str] = if interval {
        &[
            "schema",
            "profile",
            "parameter",
            "ports_ordered",
            "matrix",
            "rhs_affine",
            "capacities_newton",
            "force_floors_newton",
        ]
    } else {
        &[
            "schema",
            "ports_ordered",
            "matrix",
            "rhs_newton",
            "capacities_newton",
            "force_floors_newton",
        ]
    };
    let statement = obj(keys
        .iter()
        .map(|key| (*key, payload.get(key).expect("statement field").clone()))
        .collect());
    let query = obj(vec![
        ("schema", s("frob.mission.query/1")),
        ("assumptions", assumptions.clone()),
        ("domain", domain.clone()),
        ("model", s("linear-system:affine-stance")),
        ("policy_class", policy.clone()),
        ("quantifiers", strings(QUANTIFIERS)),
        ("statement", statement),
    ]);
    let query_bytes = serialize_canonical(&query);
    let equations = if interval {
        PRIMITIVE_EQUATIONS
    } else {
        frob_cert::kinds::lp_farkas::PRIMITIVE_EQUATIONS
    };
    let ports = payload.get("ports_ordered").unwrap().clone();
    obj(vec![
        ("schema", s("frob.cert/1")),
        ("assumptions", assumptions),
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
                ("ports_ordered", ports),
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
                ("model", s("linear-system:affine-stance")),
                (
                    "policy_class",
                    s(&blake3::hash_hex(serialize_canonical(&policy).as_bytes())),
                ),
            ]),
        ),
        (
            "proof",
            obj(vec![
                ("kind", s("lp-farkas")),
                ("version", JsonValue::Int(1)),
                ("primitive_equations", strings(equations)),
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

fn seal(bundle: &mut JsonValue) -> Vec<u8> {
    let digest = bundle_leaf_digest(bundle).expect("single bundle");
    set(
        field_mut(bundle, "lineage"),
        "merkle_root",
        s(&blake3::to_hex(&digest)),
    );
    serialize_canonical(bundle).into_bytes()
}

fn bytes(payload: JsonValue, domain: JsonValue) -> Vec<u8> {
    seal(&mut make_bundle(payload, domain))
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

fn rejects(report: &AuditReport, expected: RuleId) {
    match &report.verdict {
        Verdict::Reject { rule, .. } => assert_eq!(*rule, expected.as_str(), "{report:?}"),
        other => panic!("expected {expected}, got {other:?}"),
    }
    assert!(report.recomputed_values.is_none(), "{report:?}");
}

fn endpoint(parameter: &str, dual: &str, gap: &str, closed: bool) -> JsonValue {
    obj(vec![
        ("parameter", s(parameter)),
        ("y_tw", s(dual)),
        ("gap", s(gap)),
        ("closed", JsonValue::Bool(closed)),
    ])
}

#[test]
fn published_stance_excludes_the_open_cell_with_exact_endpoint_evidence() {
    let input = bytes(stance(), stance_domain());
    validate_bundle_bytes(&input, None, &COMPILED_LIMITS).expect("complete interval envelope");
    let report = audit_bytes(&input);
    assert_eq!(report.verdict, Verdict::Accept, "{report:?}");
    let values = report.recomputed_values.as_ref().unwrap();
    assert_eq!(values.get("z"), Some(&strings(&["1", "0", "0", "-1"])));
    assert_eq!(values.get("beta"), Some(&s("160")));
    assert_eq!(
        values.get("endpoints"),
        Some(&JsonValue::Arr(vec![
            endpoint("14/3", "160", "0", false),
            endpoint("6", "180", "20", true),
        ]))
    );
    assert_eq!(report.canonical_bytes.as_deref(), Some(input.as_slice()));
    assert_eq!(audit_bytes(&input), report);

    // At v=14/3 the published allocation exists. Including that point changes
    // the quantified claim and must invalidate the exclusion.
    rejects(
        &audit_bytes(&bytes(
            stance(),
            domain(["14", "3"], ["6", "1"], [true, true]),
        )),
        RuleId::LpFarkasSeparation,
    );
    let strict = audit_bytes(&bytes(
        stance(),
        domain(["47", "10"], ["6", "1"], [true, true]),
    ));
    assert_eq!(strict.verdict, Verdict::Accept, "{strict:?}");
}

#[test]
fn strictness_respects_both_open_endpoints_and_never_skips_negative_neighborhoods() {
    // y*w-beta = 2-v. Equality is permitted at the excluded upper endpoint.
    let report = audit_bytes(&bytes(
        scalar("3", "-1"),
        domain(["0", "1"], ["2", "1"], [true, false]),
    ));
    assert_eq!(report.verdict, Verdict::Accept, "{report:?}");
    let values = report.recomputed_values.as_ref().unwrap();
    assert_eq!(
        values.get("endpoints"),
        Some(&JsonValue::Arr(vec![
            endpoint("0", "3", "2", true),
            endpoint("2", "1", "0", false),
        ]))
    );
    rejects(
        &audit_bytes(&bytes(
            scalar("3", "-1"),
            domain(["0", "1"], ["2", "1"], [true, true]),
        )),
        RuleId::LpFarkasSeparation,
    );

    // An affine function that vanishes at both ends is zero everywhere;
    // removing the two endpoints cannot turn equality into separation.
    rejects(
        &audit_bytes(&bytes(
            scalar("1", "0"),
            domain(["0", "1"], ["1", "1"], [false, false]),
        )),
        RuleId::LpFarkasSeparation,
    );
    // Negative endpoint limits imply negative values immediately inside the
    // open domain. It is unsound to simply ignore an open endpoint.
    rejects(
        &audit_bytes(&bytes(
            scalar("0", "2"),
            domain(["0", "1"], ["1", "1"], [false, true]),
        )),
        RuleId::LpFarkasSeparation,
    );
    rejects(
        &audit_bytes(&bytes(
            scalar("2", "-2"),
            domain(["0", "1"], ["1", "1"], [true, false]),
        )),
        RuleId::LpFarkasSeparation,
    );
}

#[test]
fn nonempty_singletons_are_checked_and_empty_or_reversed_cells_are_rejected() {
    let singleton = audit_bytes(&bytes(
        scalar("2", "0"),
        domain(["1", "1"], ["1", "1"], [true, true]),
    ));
    assert_eq!(singleton.verdict, Verdict::Accept, "{singleton:?}");
    rejects(
        &audit_bytes(&bytes(
            scalar("1", "0"),
            domain(["1", "1"], ["1", "1"], [true, true]),
        )),
        RuleId::LpFarkasSeparation,
    );
    for closed in [[false, true], [true, false], [false, false]] {
        let cell = domain(["1", "1"], ["1", "1"], closed);
        assert_eq!(
            recompute_interval(&scalar("2", "0"), &cell, &COMPILED_LIMITS)
                .unwrap_err()
                .rule,
            RuleId::KindOutOfScope
        );
        assert!(matches!(
            audit_bytes(&bytes(scalar("2", "0"), cell)).verdict,
            Verdict::Reject { .. }
        ));
    }
    let reversed = domain(["2", "1"], ["1", "1"], [true, true]);
    assert_eq!(
        recompute_interval(&scalar("2", "0"), &reversed, &COMPILED_LIMITS)
            .unwrap_err()
            .rule,
        RuleId::KindOutOfScope
    );
    assert!(matches!(
        audit_bytes(&bytes(scalar("2", "0"), reversed)).verdict,
        Verdict::Reject { .. }
    ));
}

#[test]
fn parameter_and_all_affine_inputs_are_query_bound_before_witness_arithmetic() {
    let mutations = [
        (
            "parameter",
            obj(vec![("name", s("other")), ("unit", s("1/m"))]),
        ),
        ("parameter", obj(vec![("name", s("v")), ("unit", s("1"))])),
        (
            "rhs_affine",
            obj(vec![
                ("offset", strings(&["401", "180", "0"])),
                ("slope", strings(&["0", "0", "30"])),
            ]),
        ),
        (
            "rhs_affine",
            obj(vec![
                ("offset", strings(&["400", "180", "0"])),
                ("slope", strings(&["0", "0", "31"])),
            ]),
        ),
        ("capacities_newton", strings(&["165"; 4])),
        ("force_floors_newton", strings(&["1"; 4])),
        (
            "matrix",
            JsonValue::Arr(vec![
                strings(&["2", "1", "1", "1"]),
                strings(&["1", "1", "-1", "-1"]),
                strings(&["1", "-1", "1", "-1"]),
            ]),
        ),
    ];
    for (key, replacement) in mutations {
        let mut bundle = make_bundle(stance(), stance_domain());
        set(payload_mut(&mut bundle), key, replacement);
        set(
            payload_mut(&mut bundle),
            "multipliers",
            strings(&["malformed", "0", "0"]),
        );
        rejects(
            &audit_bytes(&seal(&mut bundle)),
            RuleId::LpFarkasBoundsQuery,
        );
    }

    let mut bundle = make_bundle(stance(), stance_domain());
    let input = seal(&mut bundle);
    let offered = query_of(&bundle);
    let offered_bytes = serialize_canonical(&offered);
    assert_eq!(
        audit_bytes_with_query(
            &input,
            Some(offered_bytes.as_bytes()),
            COMPILED_LIMITS,
            false
        )
        .verdict,
        Verdict::Accept
    );
    let mut changed = offered;
    set(
        field_mut(field_mut(&mut changed, "statement"), "parameter"),
        "unit",
        s("1"),
    );
    let changed_bytes = serialize_canonical(&changed);
    rejects(
        &audit_bytes_with_query(
            &input,
            Some(changed_bytes.as_bytes()),
            COMPILED_LIMITS,
            false,
        ),
        RuleId::QueryMismatch,
    );

    let mut mismatched_domain = make_bundle(stance(), stance_domain());
    set(
        field_mut(field_mut(&mut mismatched_domain, "domain"), "cell"),
        "lo",
        strings(&["4", "1"]),
    );
    rejects(
        &audit_bytes(&seal(&mut mismatched_domain)),
        RuleId::QueryDomain,
    );
}

#[test]
fn independently_feasible_affine_force_segments_never_receive_exclusion() {
    let matrices = [
        [[1_i64, 0], [0, 1]],
        [[1, 2], [-2, 1]],
        [[-1, 1], [2, -1]],
        [[0, 0], [1, -1]],
    ];
    let forces = [([0_i64, 1], [2_i64, 3]), ([2, 0], [0, 4]), ([1, 4], [2, 1])];
    let duals = [
        [1_i64, 0],
        [0, 1],
        [-1, 0],
        [0, -1],
        [1, 1],
        [1, -1],
        [-1, 1],
        [-1, -1],
    ];
    let mut checked = 0;
    for a in matrices {
        for (f0, f1) in forces {
            let offset = [
                a[0][0] * f0[0] + a[0][1] * f0[1],
                a[1][0] * f0[0] + a[1][1] * f0[1],
            ];
            let slope = [
                a[0][0] * (f1[0] - f0[0]) + a[0][1] * (f1[1] - f0[1]),
                a[1][0] * (f1[0] - f0[0]) + a[1][1] * (f1[1] - f0[1]),
            ];
            // f(v)=(1-v)*f0+v*f1 stays in [0,2] x [0,4] by convexity.
            // Explicit quarter-grid checks verify fixture construction using
            // integers only, including the potentially singular signed matrix.
            for t in 0..=4 {
                let scaled = [(4 - t) * f0[0] + t * f1[0], (4 - t) * f0[1] + t * f1[1]];
                assert!((0..=8).contains(&scaled[0]) && (0..=16).contains(&scaled[1]));
                for row in 0..2 {
                    assert_eq!(
                        a[row][0] * scaled[0] + a[row][1] * scaled[1],
                        4 * offset[row] + t * slope[row]
                    );
                }
            }
            for y in duals {
                let mut value = payload(
                    &[&["0", "0"], &["0", "0"]],
                    &["0", "0"],
                    &["0", "0"],
                    &["2", "4"],
                    &["0", "0"],
                    &["0", "0"],
                );
                set(
                    &mut value,
                    "matrix",
                    JsonValue::Arr(a.iter().map(|row| integers(row)).collect()),
                );
                set(
                    &mut value,
                    "rhs_affine",
                    obj(vec![
                        ("offset", integers(&offset)),
                        ("slope", integers(&slope)),
                    ]),
                );
                set(&mut value, "multipliers", integers(&y));
                rejects(
                    &audit_bytes(&bytes(value, unit_interval())),
                    RuleId::LpFarkasSeparation,
                );
                checked += 1;
            }
        }
    }
    assert_eq!(checked, 96);
}

#[test]
fn negative_dual_coefficients_use_positive_force_floors_over_the_whole_cell() {
    // -2*f ranges over [-10,-4], whereas the declared rhs ranges over [-3,-2].
    let value = payload(&[&["-2"]], &["-3"], &["1"], &["5"], &["2"], &["1"]);
    let report = audit_bytes(&bytes(value, unit_interval()));
    assert_eq!(report.verdict, Verdict::Accept, "{report:?}");
    let values = report.recomputed_values.as_ref().unwrap();
    assert_eq!(values.get("beta"), Some(&s("-4")));
    assert_eq!(
        values.get("endpoints"),
        Some(&JsonValue::Arr(vec![
            endpoint("0", "-3", "1", true),
            endpoint("1", "-2", "2", true),
        ]))
    );
}

#[test]
fn profile_and_affine_shapes_fail_closed_instead_of_expanding_the_claim() {
    // A mistagged schema cannot send an oversized multiplier through the legacy
    // generic rational reader before the closed LP profile is rejected.
    for schema in [s("frob.cert.payload.lp-farkas/999"), JsonValue::Null] {
        let mut value = stance();
        set(&mut value, "schema", schema);
        set(
            &mut value,
            "multipliers",
            strings(&[&"9".repeat(8000), "0", "0"]),
        );
        rejects(
            &audit_bytes(&bytes(value, stance_domain())),
            RuleId::SchemaUnknown,
        );
    }
    for profile in [s("unknown-profile"), JsonValue::Null, JsonValue::Int(1)] {
        let mut value = stance();
        set(&mut value, "profile", profile);
        assert!(matches!(
            audit_bytes(&bytes(value, stance_domain())).verdict,
            Verdict::Reject { .. }
        ));
    }
    let mut mixed = stance();
    set(&mut mixed, "rhs_newton", strings(&["400", "180", "150"]));
    rejects(
        &audit_bytes(&bytes(mixed, stance_domain())),
        RuleId::SchemaUnknownField,
    );
    let mut nonlinear = stance();
    set(
        field_mut(&mut nonlinear, "rhs_affine"),
        "quadratic",
        strings(&["0", "0", "-30"]),
    );
    rejects(
        &audit_bytes(&bytes(nonlinear, stance_domain())),
        RuleId::SchemaUnknownField,
    );
    for parameter in [
        obj(vec![("name", s("1v")), ("unit", s("1/m"))]),
        obj(vec![("name", s("v")), ("unit", s("kg"))]),
    ] {
        let mut value = stance();
        set(&mut value, "parameter", parameter);
        assert!(matches!(
            audit_bytes(&bytes(value, stance_domain())).verdict,
            Verdict::Reject { .. }
        ));
    }
    for coefficients in [strings(&["0", "30"]), strings(&["0", "0", "60/2"])] {
        let mut value = stance();
        set(field_mut(&mut value, "rhs_affine"), "slope", coefficients);
        assert!(matches!(
            audit_bytes(&bytes(value, stance_domain())).verdict,
            Verdict::Reject { .. }
        ));
    }
    for alias in [
        s("14/3"),
        strings(&["14/3"]),
        JsonValue::Arr(vec![strings(&["14", "3"])]),
    ] {
        let mut cell = stance_domain();
        set(field_mut(&mut cell, "cell"), "lo", alias);
        assert!(matches!(
            audit_bytes(&bytes(stance(), cell)).verdict,
            Verdict::Reject { .. }
        ));
    }
    let mut annotated_domain = stance_domain();
    set(&mut annotated_domain, "parameter", s("another"));
    rejects(
        &audit_bytes(&bytes(stance(), annotated_domain)),
        RuleId::SchemaUnknownField,
    );
    let mut annotated_cell = stance_domain();
    set(
        field_mut(&mut annotated_cell, "cell"),
        "closed_lo",
        JsonValue::Bool(true),
    );
    rejects(
        &audit_bytes(&bytes(stance(), annotated_cell)),
        RuleId::SchemaUnknownField,
    );
}

#[test]
fn domain_coefficients_and_intermediates_share_the_exact_resource_budget() {
    let value = scalar("2", "1");
    let exact = Limits {
        max_numeric_entries: 8,
        ..COMPILED_LIMITS
    };
    assert!(recompute_interval(&value, &unit_interval(), &exact).is_ok());
    let too_few = Limits {
        max_numeric_entries: 7,
        ..COMPILED_LIMITS
    };
    assert_eq!(
        recompute_interval(&value, &unit_interval(), &too_few)
            .unwrap_err()
            .rule,
        RuleId::LimitsExceeded
    );

    // Both reduced rhs endpoint values fit in ten bits, but at v=2 evaluating
    // -999+1000*v must first form the oversized integer product 2000.
    let intermediate = payload(&[&["0"]], &["-999"], &["1000"], &["0"], &["0"], &["1"]);
    let cell = domain(["1", "1"], ["2", "1"], [true, true]);
    assert!(recompute_interval(&intermediate, &cell, &COMPILED_LIMITS).is_ok());
    let bits = Limits {
        max_bigint_bits: 10,
        ..COMPILED_LIMITS
    };
    assert_eq!(
        recompute_interval(&intermediate, &cell, &bits)
            .unwrap_err()
            .rule,
        RuleId::LimitsExceeded
    );

    let endpoint_bits = Limits {
        max_bigint_bits: 8,
        ..COMPILED_LIMITS
    };
    assert_eq!(
        recompute_interval(
            &value,
            &domain(["256", "1"], ["257", "1"], [true, true]),
            &endpoint_bits
        )
        .unwrap_err()
        .rule,
        RuleId::LimitsExceeded
    );
    // The full schema path must enforce the caller's endpoint-bit limit before
    // a generic domain parser can normalize away the raw pair representation.
    let over_bit_domain = bytes(
        value.clone(),
        domain(["256", "1"], ["257", "1"], [true, true]),
    );
    rejects(
        &audit_bytes_with_query(&over_bit_domain, None, endpoint_bits, false),
        RuleId::LimitsExceeded,
    );
    let mut expensive = value;
    set(
        field_mut(&mut expensive, "rhs_affine"),
        "slope",
        strings(&[&format!("1{}", "0".repeat(1000))]),
    );
    let rejection = recompute_interval(&expensive, &unit_interval(), &COMPILED_LIMITS).unwrap_err();
    assert_eq!(rejection.rule, RuleId::LimitsExceeded);
    assert!(rejection.message.contains("work budget"), "{rejection:?}");
}

#[test]
fn fixed_rhs_profile_keeps_its_existing_wire_format_and_exact_result() {
    let mut fixed = stance();
    for key in ["profile", "parameter", "rhs_affine"] {
        remove(&mut fixed, key);
    }
    set(&mut fixed, "rhs_newton", strings(&["400", "180", "150"]));
    let mut fixed_domain = domain(["0", "1"], ["0", "1"], [true, true]);
    set(
        &mut fixed_domain,
        "chart",
        s(frob_cert::kinds::lp_farkas::DOMAIN_CHART),
    );
    let report = audit_bytes(&bytes(fixed, fixed_domain));
    assert_eq!(report.verdict, Verdict::Accept, "{report:?}");
    let values = report.recomputed_values.as_ref().unwrap();
    assert_eq!(values.get("beta"), Some(&s("160")));
    assert_eq!(values.get("y_tw"), Some(&s("165")));
    assert_eq!(values.get("gap"), Some(&s("5")));
    assert!(values.get("endpoints").is_none());
}

#[test]
fn standalone_cli_checks_interval_queries_and_preserves_canonical_bytes() {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let directory = std::env::temp_dir().join(format!(
        "frob-farkas-interval-{}-{stamp}",
        std::process::id()
    ));
    fs::create_dir_all(&directory).unwrap();
    let accepted_path = directory.join("accepted.frobcert");
    let rejected_path = directory.join("closed-threshold.frobcert");
    let query_path = directory.join("query.json");
    let wrong_query_path = directory.join("wrong-query.json");
    let reserialized_path = directory.join("reserialized.frobcert");
    let mut bundle = make_bundle(stance(), stance_domain());
    let accepted = seal(&mut bundle);
    fs::write(&accepted_path, &accepted).unwrap();
    fs::write(
        &rejected_path,
        bytes(stance(), domain(["14", "3"], ["6", "1"], [true, true])),
    )
    .unwrap();
    let query = query_of(&bundle);
    fs::write(&query_path, serialize_canonical(&query)).unwrap();
    let mut wrong_query = query;
    set(
        field_mut(field_mut(&mut wrong_query, "statement"), "parameter"),
        "name",
        s("other"),
    );
    fs::write(&wrong_query_path, serialize_canonical(&wrong_query)).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_frob-verify"))
        .env_clear()
        .current_dir(&directory)
        .arg("--json")
        .arg("--query")
        .arg(&query_path)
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
    let report = parse_canonical(
        output.stdout.strip_suffix(b"\n").unwrap_or(&output.stdout),
        &COMPILED_LIMITS,
    )
    .unwrap();
    let first = &report.get("reports").unwrap().as_arr().unwrap()[0];
    assert_eq!(first.get("verdict"), Some(&s("accept")));
    assert_eq!(
        first
            .get("recomputed_values")
            .unwrap()
            .get("endpoints")
            .unwrap()
            .as_arr()
            .unwrap()
            .len(),
        2
    );

    for (path, offered) in [
        (&rejected_path, None),
        (&accepted_path, Some(&wrong_query_path)),
    ] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_frob-verify"));
        command.env_clear().current_dir(&directory).arg("--json");
        if let Some(offered) = offered {
            command.arg("--query").arg(offered);
        }
        let output = command.arg(path).output().unwrap();
        assert_eq!(
            output.status.code(),
            Some(3),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let report = parse_canonical(
            output.stdout.strip_suffix(b"\n").unwrap_or(&output.stdout),
            &COMPILED_LIMITS,
        )
        .unwrap();
        assert_eq!(
            report.get("reports").unwrap().as_arr().unwrap()[0].get("verdict"),
            Some(&s("reject"))
        );
    }
}
