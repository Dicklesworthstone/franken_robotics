//! Exact known answers and adversarial mission bundles for the stance checker.
//! Every bundle is sealed after mutation so rejection depends on the mathematics,
//! query binding or scope, not merely on a stale digest.

use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use frob_cert::blake3;
use frob_cert::json::{JsonValue, parse_canonical, serialize_canonical};
use frob_cert::kinds::lp_primal::{
    CONVEXITY, DOMAIN_CHART, FRAME, MAX_PORTS, PAYLOAD_SCHEMA, PRIMITIVE_EQUATIONS, QUANTIFIERS,
    recompute_stance,
};
use frob_cert::kinds::registry::{CheckVerdict, KindStatus, Scope, dispatch, lookup};
use frob_cert::kinds::rules::RuleId;
use frob_cert::limits::{COMPILED_LIMITS, Limits};
use frob_cert::schema::{bundle_leaf_digest, validate_bundle_bytes};
use frob_cert::{AuditReport, Verdict, audit_bytes, audit_bytes_with_query};

fn s(value: &str) -> JsonValue {
    JsonValue::Str(value.to_owned())
}

fn obj(entries: Vec<(&str, JsonValue)>) -> JsonValue {
    JsonValue::Obj(
        entries
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect(),
    )
}

fn strings(values: &[&str]) -> JsonValue {
    JsonValue::Arr(values.iter().map(|value| s(value)).collect())
}

fn arr_mut(value: &mut JsonValue) -> &mut Vec<JsonValue> {
    let JsonValue::Arr(items) = value else {
        panic!("expected array")
    };
    items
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
    if let Some((_, slot)) = entries.iter_mut().find(|(name, _)| name == key) {
        *slot = replacement;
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

fn typed(quantity: &str, values: &[&str]) -> JsonValue {
    obj(vec![
        ("frame", s(FRAME)),
        ("origin", s("footprint centre")),
        ("quantity", s(quantity)),
        ("sign", s("+z up right-hand")),
        ("unit", s("N*m")),
        ("value", strings(values)),
    ])
}

fn vertex(px: i64, py: i64, forces: &[&str]) -> JsonValue {
    obj(vec![
        (
            "first_moment",
            typed("first-moment", &[&px.to_string(), &py.to_string()]),
        ),
        ("forces_newton", strings(forces)),
        (
            "torque",
            typed("torque", &[&py.to_string(), &(-px).to_string(), "0"]),
        ),
    ])
}

fn stance() -> JsonValue {
    let load_box = obj(vec![
        ("P_x", strings(&["-60", "60"])),
        ("P_y", strings(&["-30", "30"])),
    ]);
    obj(vec![
        ("schema", s(PAYLOAD_SCHEMA)),
        ("ports_ordered", strings(&["++", "+-", "-+", "--"])),
        (
            "coordinates_m",
            JsonValue::Arr(vec![
                strings(&["1/3", "3/14"]),
                strings(&["1/3", "-3/14"]),
                strings(&["-1/3", "3/14"]),
                strings(&["-1/3", "-3/14"]),
            ]),
        ),
        ("capacities_newton", strings(&["160"; 4])),
        ("force_floors_newton", strings(&["0"; 4])),
        ("weight_newton", s("400")),
        ("load_box", load_box.clone()),
        ("authority", s("independent-normal-force")),
        ("law_class", s("adjustable")),
        ("observed_before_decision", strings(&["P_x", "P_y"])),
        (
            "law",
            obj(vec![
                ("kind", s("multilinear-vertex")),
                ("arguments", strings(&["P_x", "P_y"])),
                ("box", load_box),
                ("convexity", s(CONVEXITY)),
            ]),
        ),
        (
            "vertices",
            JsonValue::Arr(vec![
                vertex(60, 30, &["160", "130", "110", "0"]),
                vertex(60, -30, &["130", "160", "0", "110"]),
                vertex(-60, 30, &["110", "0", "160", "130"]),
                vertex(-60, -30, &["0", "110", "130", "160"]),
            ]),
        ),
    ])
}

fn vertex_mut(payload: &mut JsonValue, index: usize) -> &mut JsonValue {
    &mut arr_mut(field_mut(payload, "vertices"))[index]
}

fn payload_mut(bundle: &mut JsonValue) -> &mut JsonValue {
    field_mut(field_mut(bundle, "proof"), "payload")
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
    let assumptions = JsonValue::Arr(vec![obj(vec![
        ("id", s("authority")),
        ("survives", s("grow")),
        ("value", s("independent-normal-force")),
    ])]);
    let policy = obj(vec![
        ("authority", s("independent-normal-force")),
        ("kind", s("causal")),
        ("law", s("adjustable")),
        ("randomization", s("none")),
    ]);
    let statement = obj([
        "schema",
        "ports_ordered",
        "coordinates_m",
        "capacities_newton",
        "force_floors_newton",
        "weight_newton",
        "load_box",
    ]
    .iter()
    .map(|key| (*key, payload.get(key).unwrap().clone()))
    .collect());
    let query = obj(vec![
        ("schema", s("frob.mission.query/1")),
        ("assumptions", assumptions.clone()),
        ("domain", domain.clone()),
        ("model", s("stance:synthetic-fixed")),
        ("policy_class", policy.clone()),
        ("quantifiers", strings(QUANTIFIERS)),
        ("statement", statement),
        (
            "observation_contract",
            obj(vec![
                ("clock", s("static")),
                ("observed_before_decision", strings(&["P_x", "P_y"])),
            ]),
        ),
    ]);
    let query_bytes = serialize_canonical(&query);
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
            obj(vec![("build", s("0.0.1")), ("name", s("frob-verify"))]),
        ),
        (
            "claim",
            obj(vec![
                ("kind", s("family-inclusion")),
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
                ("model", s("stance:synthetic-fixed")),
                (
                    "policy_class",
                    s(&blake3::hash_hex(serialize_canonical(&policy).as_bytes())),
                ),
            ]),
        ),
        (
            "proof",
            obj(vec![
                ("kind", s("lp-primal")),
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

fn seal(bundle: &mut JsonValue) -> Vec<u8> {
    let digest = bundle_leaf_digest(bundle).expect("single bundle");
    set(
        field_mut(bundle, "lineage"),
        "merkle_root",
        s(&blake3::to_hex(&digest)),
    );
    serialize_canonical(bundle).into_bytes()
}

fn bytes(payload: JsonValue) -> Vec<u8> {
    seal(&mut make_bundle(payload))
}

fn query(bundle: &JsonValue) -> JsonValue {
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
    let query_bytes = serialize_canonical(query);
    let policy_digest =
        blake3::hash_hex(serialize_canonical(query.get("policy_class").unwrap()).as_bytes());
    set(
        field_mut(bundle, "plant"),
        "policy_class",
        s(&policy_digest),
    );
    set(field_mut(bundle, "query"), "bytes", s(&query_bytes));
    set(
        field_mut(bundle, "query"),
        "blake3",
        s(&blake3::hash_hex(query_bytes.as_bytes())),
    );
}

fn rejects(report: &AuditReport, expected: RuleId) {
    match &report.verdict {
        Verdict::Reject { rule, .. } => assert_eq!(*rule, expected.as_str(), "{report:?}"),
        other => panic!("expected rejection, got {other:?}"),
    }
    assert!(report.recomputed_values.is_none());
}

#[test]
fn exact_stance_vertices_accept_with_recomputed_quantities() {
    let bytes = bytes(stance());
    validate_bundle_bytes(&bytes, None, &COMPILED_LIMITS).expect("valid envelope");
    let report = audit_bytes(&bytes);
    assert_eq!(report.verdict, Verdict::Accept, "{report:?}");
    let vertices = report
        .recomputed_values
        .as_ref()
        .unwrap()
        .get("vertices")
        .unwrap()
        .as_arr()
        .unwrap();
    assert_eq!(vertices.len(), 4);
    for (entry, (px, py)) in
        vertices
            .iter()
            .zip([("60", "30"), ("60", "-30"), ("-60", "30"), ("-60", "-30")])
    {
        assert_eq!(entry.get("sum_force_newton"), Some(&s("400")));
        assert_eq!(entry.get("first_moment_x_newton_meter"), Some(&s(px)));
        assert_eq!(entry.get("first_moment_y_newton_meter"), Some(&s(py)));
    }
    assert_eq!(
        vertices[0].get("support_torque_newton_meter"),
        Some(&strings(&["30", "-60", "0"]))
    );
    assert_eq!(report.canonical_bytes.as_deref(), Some(bytes.as_slice()));
}

/// The committed positive specimen is this file's own stance, byte for byte.
#[test]
fn committed_stance_specimen_is_the_built_bundle_and_is_accepted() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/specimens/lp-primal/accept-stance.frobcert"
    );
    let committed = fs::read(path).expect("committed stance specimen");
    assert!(
        committed == bytes(stance()),
        "the committed specimen differs from the built bundle"
    );
    assert_eq!(audit_bytes(&committed).verdict, Verdict::Accept);
}

#[test]
fn multilinear_law_is_feasible_between_the_vertices() {
    assert_eq!(audit_bytes(&bytes(stance())).verdict, Verdict::Accept);
    // Independent integer oracle: interpolate on a 5 by 5 grid, with denominator
    // 16. It does not call the auditor's rational arithmetic or vertex checker.
    let forces = [
        [160_i64, 130, 110, 0],
        [130, 160, 0, 110],
        [110, 0, 160, 130],
        [0, 110, 130, 160],
    ];
    for i in 0..=4 {
        for j in 0..=4 {
            let weights = [i * j, i * (4 - j), (4 - i) * j, (4 - i) * (4 - j)];
            let f: Vec<i64> = (0..4)
                .map(|port| {
                    (0..4)
                        .map(|corner| weights[corner] * forces[corner][port])
                        .sum()
                })
                .collect();
            assert_eq!(f.iter().sum::<i64>(), 400 * 16);
            assert_eq!(f[0] + f[1] - f[2] - f[3], 3 * 16 * (-60 + 30 * i));
            assert_eq!(3 * (f[0] - f[1] + f[2] - f[3]), 14 * 16 * (-30 + 15 * j));
            assert!(f.iter().all(|value| (0..=160 * 16).contains(value)));
        }
    }
}

#[test]
fn port_order_is_bound_and_swapped_coordinates_break_the_moments() {
    let mut bundle = make_bundle(stance());
    arr_mut(field_mut(payload_mut(&mut bundle), "ports_ordered")).swap(1, 2);
    rejects(&audit_bytes(&seal(&mut bundle)), RuleId::FieldPortOrder);

    let mut payload = stance();
    arr_mut(field_mut(&mut payload, "coordinates_m")).swap(1, 2);
    rejects(&audit_bytes(&bytes(payload)), RuleId::LpPrimalMomentX);

    let mut payload = stance();
    let coords = arr_mut(field_mut(&mut payload, "coordinates_m"));
    for coord in coords {
        arr_mut(coord)[1] = s("0");
    }
    rejects(&audit_bytes(&bytes(payload)), RuleId::LpPrimalMomentY);
}

#[test]
fn force_floors_and_capacities_are_query_bound_and_enforced() {
    let mut bundle = make_bundle(stance());
    let mut changed_query = query(&bundle);
    set(
        field_mut(&mut changed_query, "statement"),
        "force_floors_newton",
        strings(&["1"; 4]),
    );
    replace_query(&mut bundle, &changed_query);
    rejects(
        &audit_bytes(&seal(&mut bundle)),
        RuleId::LpPrimalBoundsQuery,
    );

    let mut payload = stance();
    set(&mut payload, "force_floors_newton", strings(&["1"; 4]));
    rejects(&audit_bytes(&bytes(payload)), RuleId::LpPrimalForceBounds);

    let mut payload = stance();
    set(&mut payload, "capacities_newton", strings(&["159"; 4]));
    rejects(&audit_bytes(&bytes(payload)), RuleId::LpPrimalForceBounds);

    let mut payload = stance();
    set(&mut payload, "force_floors_newton", strings(&["161"; 4]));
    rejects(&audit_bytes(&bytes(payload)), RuleId::LpPrimalForceBounds);

    let mut payload = stance();
    set(&mut payload, "force_floors_newton", strings(&["-1"; 4]));
    rejects(&audit_bytes(&bytes(payload)), RuleId::LpPrimalForceBounds);
}

#[test]
fn unsupported_numeric_claims_and_annotations_are_refused_before_arithmetic() {
    let huge = JsonValue::Arr(vec![s(&"9".repeat(8000)), s("7")]);
    for key in ["cost_bounds", "unresolved_mass"] {
        let bad = obj(vec![("lo", huge.clone()), ("hi", huge.clone())]);
        let mut bundle = make_bundle(stance());
        set(field_mut(&mut bundle, "claim"), key, bad.clone());
        rejects(&audit_bytes(&seal(&mut bundle)), RuleId::KindOutOfScope);

        let mut payload = stance();
        set(&mut payload, key, bad);
        rejects(&audit_bytes(&bytes(payload)), RuleId::KindOutOfScope);
    }
    for key in ["first_moment", "torque"] {
        let mut payload = stance();
        set(
            &mut payload,
            key,
            obj(vec![
                ("frame", s(FRAME)),
                ("origin", s("footprint centre")),
                (
                    "quantity",
                    s(if key == "torque" {
                        "torque"
                    } else {
                        "first-moment"
                    }),
                ),
                ("sign", s("+z up right-hand")),
                ("unit", s("N*m")),
                ("value", JsonValue::Arr(vec![huge.clone(), huge.clone()])),
            ]),
        );
        rejects(&audit_bytes(&bytes(payload)), RuleId::SchemaUnknownField);
    }
}

#[test]
fn positive_force_floors_can_be_satisfied_without_silently_relaxing_them() {
    let mut payload = stance();
    let load_box = obj(vec![
        ("P_x", strings(&["-20", "20"])),
        ("P_y", strings(&["-12", "12"])),
    ]);
    set(&mut payload, "load_box", load_box.clone());
    set(field_mut(&mut payload, "law"), "box", load_box);
    set(&mut payload, "force_floors_newton", strings(&["70"; 4]));
    set(&mut payload, "capacities_newton", strings(&["130"; 4]));
    set(
        &mut payload,
        "vertices",
        JsonValue::Arr(vec![
            vertex(20, 12, &["129", "101", "99", "71"]),
            vertex(20, -12, &["101", "129", "71", "99"]),
            vertex(-20, 12, &["99", "71", "129", "101"]),
            vertex(-20, -12, &["71", "99", "101", "129"]),
        ]),
    );
    assert_eq!(audit_bytes(&bytes(payload)).verdict, Verdict::Accept);
}

#[test]
fn passive_authority_is_never_inferred_from_active_force_witnesses() {
    let mut payload = stance();
    set(&mut payload, "authority", s("passive-equal-spring"));
    rejects(&audit_bytes(&bytes(payload)), RuleId::LpPrimalAuthority);

    let mut bundle = make_bundle(stance());
    let mut changed_query = query(&bundle);
    set(
        field_mut(&mut changed_query, "policy_class"),
        "authority",
        s("passive-equal-spring"),
    );
    set(
        payload_mut(&mut bundle),
        "authority",
        s("passive-equal-spring"),
    );
    replace_query(&mut bundle, &changed_query);
    rejects(&audit_bytes(&seal(&mut bundle)), RuleId::LpPrimalAuthority);
}

#[test]
fn first_moment_is_not_a_torque_and_metadata_is_not_ignored() {
    let mut payload = stance();
    set(
        field_mut(vertex_mut(&mut payload, 0), "torque"),
        "value",
        strings(&["60", "30", "0"]),
    );
    rejects(&audit_bytes(&bytes(payload)), RuleId::FieldType);
    for (field, wrong) in [
        ("unit", "lbf*ft"),
        ("frame", "world"),
        ("origin", "world"),
        ("sign", "-z up"),
        ("quantity", "first-moment"),
    ] {
        let mut payload = stance();
        set(
            field_mut(vertex_mut(&mut payload, 0), "torque"),
            field,
            s(wrong),
        );
        rejects(&audit_bytes(&bytes(payload)), RuleId::FieldType);
    }
}

#[test]
fn every_vertex_is_required_and_the_hull_must_be_the_declared_rectangle() {
    let mut payload = stance();
    arr_mut(field_mut(&mut payload, "vertices")).pop();
    rejects(&audit_bytes(&bytes(payload)), RuleId::LawMultilinear);

    let mut payload = stance();
    let vertices = arr_mut(field_mut(&mut payload, "vertices"));
    vertices[3] = vertices[0].clone();
    rejects(&audit_bytes(&bytes(payload)), RuleId::LawMultilinear);

    let mut payload = stance();
    set(
        field_mut(vertex_mut(&mut payload, 0), "first_moment"),
        "value",
        strings(&["59", "30"]),
    );
    rejects(&audit_bytes(&bytes(payload)), RuleId::LawMultilinear);

    let mut payload = stance();
    set(
        field_mut(field_mut(&mut payload, "law"), "box"),
        "P_x",
        strings(&["-59", "60"]),
    );
    rejects(&audit_bytes(&bytes(payload)), RuleId::LawMultilinear);

    let mut payload = stance();
    let collapsed = obj(vec![
        ("P_x", strings(&["0", "0"])),
        ("P_y", strings(&["-30", "30"])),
    ]);
    set(&mut payload, "load_box", collapsed.clone());
    set(field_mut(&mut payload, "law"), "box", collapsed);
    rejects(&audit_bytes(&bytes(payload)), RuleId::LawMultilinear);
}

#[test]
fn law_class_missing_law_and_missing_convexity_are_rejected() {
    let mut payload = stance();
    set(&mut payload, "law_class", s("affine"));
    set(field_mut(&mut payload, "law"), "kind", s("affine"));
    rejects(&audit_bytes(&bytes(payload)), RuleId::LawClassKind);

    let mut payload = stance();
    remove(&mut payload, "law");
    rejects(&audit_bytes(&bytes(payload)), RuleId::LawPresent);

    let mut payload = stance();
    remove(field_mut(&mut payload, "law"), "convexity");
    rejects(&audit_bytes(&bytes(payload)), RuleId::LawConvexityNamed);
}

#[test]
fn the_load_must_be_observed_before_the_allocation_decision() {
    let mut payload = stance();
    set(&mut payload, "observed_before_decision", strings(&["P_x"]));
    rejects(&audit_bytes(&bytes(payload)), RuleId::LawArgumentsArrive);

    let mut payload = stance();
    set(
        field_mut(&mut payload, "law"),
        "arguments",
        strings(&["P_x", "hidden"]),
    );
    rejects(&audit_bytes(&bytes(payload)), RuleId::LawArgumentsArrive);

    let mut bundle = make_bundle(stance());
    let mut changed_query = query(&bundle);
    set(
        field_mut(&mut changed_query, "observation_contract"),
        "clock",
        s("after-decision"),
    );
    replace_query(&mut bundle, &changed_query);
    rejects(&audit_bytes(&seal(&mut bundle)), RuleId::LawArgumentsArrive);
}

#[test]
fn complete_query_and_model_bindings_prevent_witness_transplantation() {
    let mut bundle = make_bundle(stance());
    set(
        payload_mut(&mut bundle),
        "capacities_newton",
        strings(&["170"; 4]),
    );
    rejects(
        &audit_bytes(&seal(&mut bundle)),
        RuleId::LpPrimalBoundsQuery,
    );

    let mut bundle = make_bundle(stance());
    set(field_mut(&mut bundle, "plant"), "model", s("another-robot"));
    rejects(&audit_bytes(&seal(&mut bundle)), RuleId::QueryMismatch);

    let mut bundle = make_bundle(stance());
    let bytes = seal(&mut bundle);
    let offered = query(&bundle);
    let offered_bytes = serialize_canonical(&offered);
    assert_eq!(
        audit_bytes_with_query(
            &bytes,
            Some(offered_bytes.as_bytes()),
            COMPILED_LIMITS,
            false
        )
        .verdict,
        Verdict::Accept
    );
    let mut changed = offered;
    set(
        field_mut(&mut changed, "statement"),
        "weight_newton",
        s("401"),
    );
    let changed_bytes = serialize_canonical(&changed);
    rejects(
        &audit_bytes_with_query(
            &bytes,
            Some(changed_bytes.as_bytes()),
            COMPILED_LIMITS,
            false,
        ),
        RuleId::QueryMismatch,
    );
}

#[test]
fn structured_quantifiers_cannot_hide_a_changed_scope() {
    let mut bundle = make_bundle(stance());
    let mut changed = query(&bundle);
    arr_mut(field_mut(&mut changed, "quantifiers"))[1] = obj(vec![
        ("q", s("forall")),
        ("var", s("world")),
        ("scope", s("unrestricted")),
    ]);
    replace_query(&mut bundle, &changed);
    rejects(&audit_bytes(&seal(&mut bundle)), RuleId::QueryPrefix);
}

#[test]
fn query_assumption_class_is_not_discarded_by_generic_set_comparison() {
    let mut bundle = make_bundle(stance());
    let mut changed = query(&bundle);
    set(
        &mut arr_mut(field_mut(&mut changed, "assumptions"))[0],
        "class",
        s("Estimated"),
    );
    replace_query(&mut bundle, &changed);
    rejects(&audit_bytes(&seal(&mut bundle)), RuleId::SchemaUnknownField);
}

#[test]
fn fixed_design_witness_does_not_prove_a_family_or_dynamic_mission() {
    let mut bundle = make_bundle(stance());
    let mut changed = query(&bundle);
    set(
        field_mut(field_mut(&mut changed, "domain"), "cell"),
        "hi",
        strings(&["1", "1"]),
    );
    set(
        &mut bundle,
        "domain",
        changed.get("domain").unwrap().clone(),
    );
    replace_query(&mut bundle, &changed);
    rejects(&audit_bytes(&seal(&mut bundle)), RuleId::KindOutOfScope);

    let mut bundle = make_bundle(stance());
    set(field_mut(&mut bundle, "claim"), "horizon", s("10 seconds"));
    rejects(&audit_bytes(&seal(&mut bundle)), RuleId::KindOutOfScope);

    let mut bundle = make_bundle(stance());
    set(
        field_mut(&mut bundle, "lineage"),
        "alpha_spend",
        strings(&["1/20"]),
    );
    rejects(&audit_bytes(&seal(&mut bundle)), RuleId::KindOutOfScope);

    let mut bundle = make_bundle(stance());
    let mut equations = strings(PRIMITIVE_EQUATIONS);
    arr_mut(&mut equations).push(s("sum f = 0"));
    set(
        field_mut(&mut bundle, "proof"),
        "primitive_equations",
        equations,
    );
    rejects(
        &audit_bytes(&seal(&mut bundle)),
        RuleId::SideConditionRejected,
    );

    let mut bundle = make_bundle(stance());
    set(
        field_mut(&mut bundle, "proof"),
        "side_conditions",
        strings(&["unverified"]),
    );
    rejects(
        &audit_bytes(&seal(&mut bundle)),
        RuleId::SideConditionRejected,
    );
}

#[test]
fn exact_balance_is_not_an_approximate_or_positive_only_test() {
    let mut payload = stance();
    arr_mut(field_mut(vertex_mut(&mut payload, 0), "forces_newton"))[0] = s("159");
    rejects(&audit_bytes(&bytes(payload)), RuleId::LpPrimalBalance);
    let mut payload = stance();
    set(&mut payload, "weight_newton", s("0"));
    rejects(&audit_bytes(&bytes(payload)), RuleId::LpPrimalBalance);
}

#[test]
fn strict_rationals_and_unknown_profile_fields_fail_closed() {
    for wrong in ["320/2", "160/-1", "160/0", "00", "-0", "1.5"] {
        let mut payload = stance();
        arr_mut(field_mut(vertex_mut(&mut payload, 0), "forces_newton"))[0] = s(wrong);
        rejects(&audit_bytes(&bytes(payload)), RuleId::NumRationalForm);
    }
    let mut payload = stance();
    set(&mut payload, "unverified_extra_constraint", s("sum f < 0"));
    rejects(&audit_bytes(&bytes(payload)), RuleId::SchemaUnknownField);
    let mut payload = stance();
    set(
        field_mut(&mut payload, "law"),
        "ignore_observations",
        JsonValue::Bool(true),
    );
    rejects(&audit_bytes(&bytes(payload)), RuleId::SchemaUnknownField);
    let mut payload = stance();
    arr_mut(field_mut(&mut payload, "ports_ordered"))[1] = s("++");
    assert_eq!(
        recompute_stance(&payload, &COMPILED_LIMITS)
            .unwrap_err()
            .rule,
        RuleId::FieldPortOrder
    );
    // The bundle also copies the ports into definitions, whose generic schema
    // rejects duplicate names before the per-kind checker is dispatched.
    rejects(&audit_bytes(&bytes(payload)), RuleId::SchemaFieldType);
}

#[test]
fn input_intermediate_and_port_budgets_bound_exact_work() {
    let input = stance();
    let exact = Limits {
        max_numeric_entries: 61,
        ..COMPILED_LIMITS
    };
    assert!(recompute_stance(&input, &exact).is_ok());
    let too_few = Limits {
        max_numeric_entries: 60,
        ..COMPILED_LIMITS
    };
    assert_eq!(
        recompute_stance(&input, &too_few).unwrap_err().rule,
        RuleId::LimitsExceeded
    );
    let too_small = Limits {
        max_bigint_bits: 8,
        ..COMPILED_LIMITS
    };
    assert_eq!(
        recompute_stance(&input, &too_small).unwrap_err().rule,
        RuleId::LimitsExceeded
    );

    let mut intermediate = stance();
    for coords in arr_mut(field_mut(&mut intermediate, "coordinates_m")) {
        arr_mut(coords)[0] = s("1000");
    }
    let small_products = Limits {
        max_bigint_bits: 10,
        ..COMPILED_LIMITS
    };
    assert_eq!(
        recompute_stance(&intermediate, &small_products)
            .unwrap_err()
            .rule,
        RuleId::LimitsExceeded
    );

    let mut many = stance();
    for i in 4..MAX_PORTS {
        arr_mut(field_mut(&mut many, "ports_ordered")).push(s(&format!("unused-{i}")));
        arr_mut(field_mut(&mut many, "coordinates_m")).push(strings(&["0", "0"]));
        arr_mut(field_mut(&mut many, "capacities_newton")).push(s("0"));
        arr_mut(field_mut(&mut many, "force_floors_newton")).push(s("0"));
        for vertex in arr_mut(field_mut(&mut many, "vertices")) {
            arr_mut(field_mut(vertex, "forces_newton")).push(s("0"));
        }
    }
    assert_eq!(audit_bytes(&bytes(many.clone())).verdict, Verdict::Accept);
    let mut expensive = many.clone();
    let large = format!("1{}", "0".repeat(200));
    for coordinates in arr_mut(field_mut(&mut expensive, "coordinates_m")) {
        *coordinates = strings(&[&large, &large]);
    }
    // Each input is below the integer-bit and entry limits. Their aggregate
    // exact-arithmetic cost must still be bounded before multiplying them.
    let rejection = recompute_stance(&expensive, &COMPILED_LIMITS).unwrap_err();
    assert_eq!(rejection.rule, RuleId::LimitsExceeded);
    assert!(rejection.message.contains("work budget"));
    arr_mut(field_mut(&mut many, "ports_ordered")).push(s("over-budget"));
    assert_eq!(
        recompute_stance(&many, &COMPILED_LIMITS).unwrap_err().rule,
        RuleId::LimitsExceeded
    );

    let mut oversized = stance();
    set(
        &mut oversized,
        "weight_newton",
        s(&format!("1{}", "0".repeat(12_000))),
    );
    assert_eq!(
        recompute_stance(&oversized, &COMPILED_LIMITS)
            .unwrap_err()
            .rule,
        RuleId::LimitsExceeded
    );
}

#[test]
fn registry_dispatch_and_authorization_checks_remain_effective() {
    assert_eq!(lookup("lp-primal").unwrap().status(), KindStatus::Enabled);
    let checker = dispatch("lp-primal", 1, Scope::Mission).expect("compiled checker");
    assert_eq!(checker.check(&stance()), CheckVerdict::Accept);
    assert!(matches!(
        dispatch("lp-primal", 1, Scope::Kernel),
        Err(CheckVerdict::Reject {
            rule: RuleId::KindOutOfScope,
            ..
        })
    ));

    let mut bundle = make_bundle(stance());
    set(
        field_mut(&mut bundle, "authorization"),
        "execution_authorized",
        JsonValue::Bool(true),
    );
    rejects(&audit_bytes(&seal(&mut bundle)), RuleId::FlagsTrue);

    let snippet = obj(vec![("kind", s("lp-primal")), ("payload", stance())]);
    rejects(
        &audit_bytes(serialize_canonical(&snippet).as_bytes()),
        RuleId::SchemaMissingField,
    );
}

#[test]
fn two_force_entries_are_a_vector_not_a_rational_pair() {
    let mut payload = stance();
    for field in [
        "ports_ordered",
        "coordinates_m",
        "capacities_newton",
        "force_floors_newton",
    ] {
        arr_mut(field_mut(&mut payload, field)).truncate(2);
    }
    for vertex in arr_mut(field_mut(&mut payload, "vertices")) {
        arr_mut(field_mut(vertex, "forces_newton")).truncate(2);
    }
    // Two ports cannot cover this full rectangular load hull. The checker must
    // reach the failed balance equation, not parse ["160", "130"] as 160/130.
    let bytes = bytes(payload);
    validate_bundle_bytes(&bytes, None, &COMPILED_LIMITS).expect("valid exact-vector encoding");
    rejects(&audit_bytes(&bytes), RuleId::LpPrimalBalance);
}

#[test]
fn standalone_cli_audits_real_stance_bundles_in_an_empty_environment() {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let directory =
        std::env::temp_dir().join(format!("frob-primal-{}-{stamp}", std::process::id()));
    fs::create_dir_all(&directory).unwrap();
    let accepted_path = directory.join("accepted.frobcert");
    let rejected_path = directory.join("rejected.frobcert");
    let reserialized_path = directory.join("reserialized.frobcert");
    let accepted = bytes(stance());
    fs::write(&accepted_path, &accepted).unwrap();
    let mut wrong = stance();
    set(
        field_mut(vertex_mut(&mut wrong, 0), "torque"),
        "value",
        strings(&["60", "30", "0"]),
    );
    fs::write(&rejected_path, bytes(wrong)).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_frob-verify"))
        .env_clear()
        .current_dir(&directory)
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
            .get("vertices")
            .unwrap()
            .as_arr()
            .unwrap()
            .len(),
        4
    );

    let output = Command::new(env!("CARGO_BIN_EXE_frob-verify"))
        .env_clear()
        .current_dir(&directory)
        .arg("--json")
        .arg(&rejected_path)
        .output()
        .unwrap();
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
    let first = &report.get("reports").unwrap().as_arr().unwrap()[0];
    assert_eq!(first.get("verdict"), Some(&s("reject")));
}
