//! Independent known answers and adversarial inputs for plain polynomial identities.

use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use frob_cert::bigint::BigInt;
use frob_cert::blake3;
use frob_cert::json::{JsonValue, parse_canonical, serialize_canonical};
use frob_cert::kinds::poly_identity::{
    MAX_DEGREE, MAX_EDGES, MAX_NODES, MAX_VARIABLES, PAYLOAD_SCHEMA, PRIMITIVE_EQUATION,
    verify_identity,
};
use frob_cert::kinds::registry::{CheckVerdict, KindStatus, Scope, dispatch, lookup};
use frob_cert::kinds::rules::RuleId;
use frob_cert::limits::{COMPILED_LIMITS, Limits};
use frob_cert::schema::bundle_leaf_digest;
use frob_cert::{AuditReport, Verdict, audit_bytes, audit_bytes_with_query};

fn s(value: &str) -> JsonValue {
    JsonValue::Str(value.to_string())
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
        panic!("expected object")
    };
    if let Some((_, slot)) = entries.iter_mut().find(|(name, _)| name == key) {
        *slot = replacement;
    } else {
        entries.push((key.to_string(), replacement));
    }
}

fn field<'a>(value: &'a mut JsonValue, key: &str) -> &'a mut JsonValue {
    let JsonValue::Obj(entries) = value else {
        panic!("expected object")
    };
    &mut entries.iter_mut().find(|(name, _)| name == key).unwrap().1
}

#[derive(Default)]
struct Expr {
    nodes: Vec<JsonValue>,
}

impl Expr {
    fn push(&mut self, value: JsonValue) -> usize {
        let index = self.nodes.len();
        self.nodes.push(value);
        index
    }

    fn constant(&mut self, value: &str) -> usize {
        self.push(obj(vec![("op", s("const")), ("value", s(value))]))
    }

    fn variable(&mut self, name: &str) -> usize {
        self.push(obj(vec![("op", s("var")), ("name", s(name))]))
    }

    fn variadic(&mut self, op: &str, args: &[usize]) -> usize {
        self.push(obj(vec![
            ("op", s(op)),
            (
                "args",
                JsonValue::Arr(
                    args.iter()
                        .map(|&value| JsonValue::Int(value as i64))
                        .collect(),
                ),
            ),
        ]))
    }

    fn sum(&mut self, args: &[usize]) -> usize {
        self.variadic("sum", args)
    }
    fn product(&mut self, args: &[usize]) -> usize {
        self.variadic("product", args)
    }

    fn neg(&mut self, arg: usize) -> usize {
        self.push(obj(vec![
            ("op", s("neg")),
            ("arg", JsonValue::Int(arg as i64)),
        ]))
    }

    fn pow(&mut self, arg: usize, exponent: u32) -> usize {
        self.push(obj(vec![
            ("op", s("pow")),
            ("arg", JsonValue::Int(arg as i64)),
            ("exponent", JsonValue::Int(i64::from(exponent))),
        ]))
    }

    fn finish(self, root: usize) -> JsonValue {
        obj(vec![
            ("nodes", JsonValue::Arr(self.nodes)),
            ("root", JsonValue::Int(root as i64)),
        ])
    }
}

fn constant(value: &str) -> JsonValue {
    let mut expression = Expr::default();
    let root = expression.constant(value);
    expression.finish(root)
}

fn payload(variables: &[&str], lhs: JsonValue, rhs: JsonValue) -> JsonValue {
    obj(vec![
        (
            "variables",
            JsonValue::Arr(variables.iter().map(|name| s(name)).collect()),
        ),
        ("lhs", lhs),
        ("rhs", rhs),
    ])
}

fn expansion(cross_coefficient: &str) -> JsonValue {
    let mut lhs = Expr::default();
    let x = lhs.variable("x");
    let y = lhs.variable("y");
    let sum = lhs.sum(&[x, y]);
    let root = lhs.pow(sum, 2);
    let lhs = lhs.finish(root);
    let mut rhs = Expr::default();
    let x = rhs.variable("x");
    let y = rhs.variable("y");
    let x2 = rhs.pow(x, 2);
    let y2 = rhs.pow(y, 2);
    let coefficient = rhs.constant(cross_coefficient);
    let cross = rhs.product(&[coefficient, x, y]);
    let root = rhs.sum(&[x2, cross, y2]);
    payload(&["x", "y"], lhs, rhs.finish(root))
}

fn quaternion_norm(flip_sign: bool) -> JsonValue {
    let names = ["p0", "p1", "p2", "p3", "q0", "q1", "q2", "q3"];
    let mut lhs = Expr::default();
    let ids: Vec<usize> = names.iter().map(|name| lhs.variable(name)).collect();
    // Hamilton product coordinates, specified independently of polynomial expansion.
    let components = [
        [(0, 4, false), (1, 5, true), (2, 6, true), (3, 7, true)],
        [(0, 5, false), (1, 4, false), (2, 7, false), (3, 6, true)],
        [(0, 6, false), (1, 7, true), (2, 4, false), (3, 5, false)],
        [(0, 7, false), (1, 6, false), (2, 5, true), (3, 4, false)],
    ];
    let mut squares = Vec::new();
    for (i, component) in components.iter().enumerate() {
        let mut terms = Vec::new();
        for (j, &(p, q, negative)) in component.iter().enumerate() {
            let product = lhs.product(&[ids[p], ids[q]]);
            let negative = negative ^ (flip_sign && i == 1 && j == 3);
            terms.push(if negative { lhs.neg(product) } else { product });
        }
        let sum = lhs.sum(&terms);
        squares.push(lhs.pow(sum, 2));
    }
    let root = lhs.sum(&squares);
    let lhs = lhs.finish(root);
    let mut rhs = Expr::default();
    let ids: Vec<usize> = names.iter().map(|name| rhs.variable(name)).collect();
    let p: Vec<usize> = ids[..4].iter().map(|&id| rhs.pow(id, 2)).collect();
    let q: Vec<usize> = ids[4..].iter().map(|&id| rhs.pow(id, 2)).collect();
    let p_norm = rhs.sum(&p);
    let q_norm = rhs.sum(&q);
    let root = rhs.product(&[p_norm, q_norm]);
    payload(&names, lhs, rhs.finish(root))
}

fn bundle(input: JsonValue) -> JsonValue {
    let domain = obj(vec![
        ("chart", s("formal polynomial inputs over Q")),
        (
            "cell",
            obj(vec![
                ("lo", JsonValue::Arr(vec![s("0"), s("1")])),
                ("hi", JsonValue::Arr(vec![s("0"), s("1")])),
            ]),
        ),
    ]);
    let policy = obj(vec![
        ("kind", s("polynomial-identity")),
        ("randomization", s("none")),
    ]);
    let policy_digest = blake3::hash_hex(serialize_canonical(&policy).as_bytes());
    let statement = obj(vec![
        ("schema", s(PAYLOAD_SCHEMA)),
        ("variables", input.get("variables").unwrap().clone()),
        ("lhs", input.get("lhs").unwrap().clone()),
        ("rhs", input.get("rhs").unwrap().clone()),
    ]);
    let query = obj(vec![
        ("schema", s("frob.kernel.query/1")),
        ("model", s("polynomial:synthetic")),
        ("assumptions", JsonValue::Arr(vec![])),
        ("domain", domain.clone()),
        ("policy_class", policy),
        ("quantifiers", JsonValue::Arr(vec![])),
        ("statement", statement),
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
                ("frame", s("formal variables")),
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
                ("model", s("polynomial:synthetic")),
                ("policy_class", s(&policy_digest)),
            ]),
        ),
        (
            "proof",
            obj(vec![
                ("kind", s("poly-identity")),
                ("version", JsonValue::Int(1)),
                ("payload", input),
                (
                    "primitive_equations",
                    JsonValue::Arr(vec![s(PRIMITIVE_EQUATION)]),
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

fn bytes(bundle: &mut JsonValue) -> Vec<u8> {
    let root = blake3::to_hex(&bundle_leaf_digest(bundle).unwrap());
    set(field(bundle, "lineage"), "merkle_root", s(&root));
    serialize_canonical(bundle).into_bytes()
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

fn set_query(bundle: &mut JsonValue, query: &JsonValue) {
    let encoded = serialize_canonical(query);
    set(
        field(bundle, "query"),
        "blake3",
        s(&blake3::hash_hex(encoded.as_bytes())),
    );
    set(field(bundle, "query"), "bytes", s(&encoded));
}

fn reject(report: &AuditReport, expected: RuleId) {
    match &report.verdict {
        Verdict::Reject { rule, .. } => assert_eq!(*rule, expected.as_str(), "{report:?}"),
        other => panic!("expected rejection, got {other:?}"),
    }
    assert!(report.recomputed_values.is_none());
}

#[test]
fn binomial_identity_and_changed_coefficient_have_opposite_verdicts() {
    let result = verify_identity(&expansion("2"), &COMPILED_LIMITS).unwrap();
    assert_eq!(result.normal_form_terms, 3);
    let report = audit_bytes(&bytes(&mut bundle(expansion("2"))));
    assert_eq!(report.verdict, Verdict::Accept);
    assert_eq!(
        report
            .recomputed_values
            .as_ref()
            .unwrap()
            .get("residual_terms"),
        Some(&JsonValue::Int(0))
    );
    let error = verify_identity(&expansion("1"), &COMPILED_LIMITS).unwrap_err();
    assert_eq!(error.rule, RuleId::PolyIdentityCheckFailed);
    assert!(error.message.contains("coefficient 1") && error.message.contains("[1, 1]"));
    reject(
        &audit_bytes(&bytes(&mut bundle(expansion("1")))),
        RuleId::PolyIdentityCheckFailed,
    );
}

#[test]
fn quaternion_product_norm_identity_and_sign_mutant() {
    let input = quaternion_norm(false);
    assert_eq!(
        verify_identity(&input, &COMPILED_LIMITS)
            .unwrap()
            .normal_form_terms,
        16
    );
    assert!(audit_bytes(&bytes(&mut bundle(input))).verdict.is_accept());
    reject(
        &audit_bytes(&bytes(&mut bundle(quaternion_norm(true)))),
        RuleId::PolyIdentityCheckFailed,
    );
}

#[test]
fn exact_rational_cancellation_and_zero_powers() {
    let mut lhs = Expr::default();
    let x = lhs.variable("x");
    let fraction = lhs.constant("3/7");
    let term = lhs.product(&[fraction, x]);
    let negative = lhs.neg(term);
    let zero = lhs.sum(&[term, negative]);
    let root = lhs.pow(zero, 0);
    let input = payload(&["x"], lhs.finish(root), constant("1"));
    assert_eq!(
        verify_identity(&input, &COMPILED_LIMITS)
            .unwrap()
            .normal_form_terms,
        1
    );
}

#[test]
fn consistent_variable_renaming_preserves_the_identity() {
    let input = expansion("2");
    let renamed = serialize_canonical(&input)
        .replace("\"x\"", "\"alpha\"")
        .replace("\"y\"", "\"beta\"");
    let renamed = parse_canonical(renamed.as_bytes(), &COMPILED_LIMITS).unwrap();
    assert_eq!(
        verify_identity(&renamed, &COMPILED_LIMITS)
            .unwrap()
            .normal_form_terms,
        3
    );
}

#[test]
fn malformed_and_unused_cyclic_nodes_are_rejected() {
    for bad_arg in [-1, 1, 2] {
        let mut expr = Expr::default();
        expr.constant("1");
        expr.push(obj(vec![
            ("op", s("neg")),
            ("arg", JsonValue::Int(bad_arg)),
        ]));
        let input = payload(&[], expr.finish(0), constant("1"));
        assert_eq!(
            verify_identity(&input, &COMPILED_LIMITS).unwrap_err().rule,
            RuleId::PolyIdentityCheckFailed
        );
    }
    let mut expr = Expr::default();
    expr.constant("1");
    expr.push(obj(vec![("op", s("neg")), ("arg", JsonValue::Int(2))]));
    expr.neg(1);
    assert_eq!(
        verify_identity(
            &payload(&[], expr.finish(0), constant("1")),
            &COMPILED_LIMITS
        )
        .unwrap_err()
        .rule,
        RuleId::PolyIdentityCheckFailed
    );
    for op in ["sum", "product"] {
        let mut expr = Expr::default();
        let root = expr.variadic(op, &[]);
        assert_eq!(
            verify_identity(
                &payload(&[], expr.finish(root), constant("0")),
                &COMPILED_LIMITS
            )
            .unwrap_err()
            .rule,
            RuleId::PolyIdentityCheckFailed
        );
    }
    let mut input = expansion("2");
    set(field(&mut input, "lhs"), "root", JsonValue::Int(500));
    assert_eq!(
        verify_identity(&input, &COMPILED_LIMITS).unwrap_err().rule,
        RuleId::PolyIdentityCheckFailed
    );
}

#[test]
fn unknown_variables_fields_and_nonpolynomial_operations_reject() {
    let mut input = expansion("2");
    set(
        &mut input,
        "variables",
        JsonValue::Arr(vec![s("x"), s("x")]),
    );
    assert_eq!(
        verify_identity(&input, &COMPILED_LIMITS).unwrap_err().rule,
        RuleId::PolyIdentityCheckFailed
    );
    let mut expr = Expr::default();
    let root = expr.variable("undeclared");
    assert_eq!(
        verify_identity(
            &payload(&[], expr.finish(root), constant("0")),
            &COMPILED_LIMITS
        )
        .unwrap_err()
        .rule,
        RuleId::PolyIdentityCheckFailed
    );
    for op in ["quotient", "sqrt", "sampled-values"] {
        let mut expr = Expr::default();
        let root = expr.push(obj(vec![("op", s(op))]));
        assert_eq!(
            verify_identity(
                &payload(&[], expr.finish(root), constant("0")),
                &COMPILED_LIMITS
            )
            .unwrap_err()
            .rule,
            RuleId::PolyIdentityCheckFailed
        );
    }
    let mut input = expansion("2");
    set(&mut input, "producer_normal_form", JsonValue::Arr(vec![]));
    assert_eq!(
        verify_identity(&input, &COMPILED_LIMITS).unwrap_err().rule,
        RuleId::SchemaUnknownField
    );
}

#[test]
fn relation_and_cofactor_payloads_are_explicitly_out_of_scope() {
    for key in ["relations", "cofactors"] {
        let mut input = expansion("2");
        set(&mut input, key, JsonValue::Arr(vec![]));
        assert_eq!(
            verify_identity(&input, &COMPILED_LIMITS).unwrap_err().rule,
            RuleId::KindOutOfScope
        );
        reject(
            &audit_bytes(&bytes(&mut bundle(input))),
            RuleId::KindOutOfScope,
        );
    }
}

#[test]
fn constants_have_one_strict_exact_encoding() {
    for value in ["6/28", "3/1", "-0", "1/0", "1/-3", "01"] {
        let error = verify_identity(
            &payload(&[], constant(value), constant(value)),
            &COMPILED_LIMITS,
        )
        .unwrap_err();
        assert_eq!(error.rule, RuleId::NumRationalForm);
        assert_eq!(error.refusal, Some("FROB-REF-849"));
    }
    let mut expr = Expr::default();
    let root = expr.push(obj(vec![("op", s("const")), ("value", JsonValue::Int(1))]));
    assert_eq!(
        verify_identity(
            &payload(&[], expr.finish(root), constant("1")),
            &COMPILED_LIMITS
        )
        .unwrap_err()
        .rule,
        RuleId::NumRationalForm
    );
}

#[test]
fn degree_and_exponent_limits_apply_even_to_constant_one() {
    for (base, exponent, accepts) in [
        ("x", MAX_DEGREE, true),
        ("x", MAX_DEGREE + 1, false),
        ("1", MAX_DEGREE + 1, false),
    ] {
        let mut expr = Expr::default();
        let value = if base == "x" {
            expr.variable("x")
        } else {
            expr.constant("1")
        };
        let root = expr.pow(value, exponent);
        let expr = expr.finish(root);
        let input = payload(&["x"], expr.clone(), expr);
        let result = verify_identity(&input, &COMPILED_LIMITS);
        if accepts {
            assert!(result.is_ok());
        } else {
            assert_eq!(result.unwrap_err().rule, RuleId::LimitsExceeded);
        }
    }
    let mut expr = Expr::default();
    let x = expr.variable("x");
    let a = expr.pow(x, 200);
    let b = expr.pow(x, 100);
    let root = expr.product(&[a, b]);
    assert_eq!(
        verify_identity(
            &payload(&["x"], expr.finish(root), constant("0")),
            &COMPILED_LIMITS
        )
        .unwrap_err()
        .rule,
        RuleId::LimitsExceeded
    );
}

fn many_variables_power(variables: usize, exponent: u32) -> JsonValue {
    let names: Vec<String> = (0..variables).map(|i| format!("x{i}")).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut expr = Expr::default();
    let terms: Vec<usize> = refs.iter().map(|name| expr.variable(name)).collect();
    let sum = expr.sum(&terms);
    let root = expr.pow(sum, exponent);
    payload(&refs, expr.finish(root), constant("0"))
}

#[test]
fn expansion_work_is_rejected_before_an_excessive_cartesian_product() {
    let error = verify_identity(&many_variables_power(64, 4), &COMPILED_LIMITS).unwrap_err();
    assert_eq!(error.rule, RuleId::LimitsExceeded);
    assert!(error.message.contains("work"), "{error:?}");
}

#[test]
fn normal_form_storage_limits_include_unused_nodes_and_intermediate_terms() {
    let error = verify_identity(&many_variables_power(32, 4), &COMPILED_LIMITS).unwrap_err();
    assert_eq!(error.rule, RuleId::LimitsExceeded);
    assert!(error.message.contains("term limit"), "{error:?}");
    let names: Vec<String> = (0..64).map(|i| format!("x{i}")).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut expr = Expr::default();
    let args: Vec<usize> = refs.iter().map(|name| expr.variable(name)).collect();
    let mut previous = expr.sum(&args);
    for _ in 0..1100 {
        previous = expr.neg(previous);
    }
    let error = verify_identity(
        &payload(&refs, expr.finish(0), constant("0")),
        &COMPILED_LIMITS,
    )
    .unwrap_err();
    assert_eq!(error.rule, RuleId::LimitsExceeded);
    assert!(error.message.contains("term-storage"), "{error:?}");
}

#[test]
fn input_structure_and_arithmetic_growth_are_bounded() {
    let names: Vec<String> = (0..MAX_VARIABLES + 1).map(|i| format!("x{i}")).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    assert_eq!(
        verify_identity(
            &payload(&refs, constant("0"), constant("0")),
            &COMPILED_LIMITS
        )
        .unwrap_err()
        .rule,
        RuleId::LimitsExceeded
    );
    let mut expr = Expr::default();
    for _ in 0..MAX_NODES + 1 {
        expr.constant("0");
    }
    assert_eq!(
        verify_identity(
            &payload(&[], expr.finish(0), constant("0")),
            &COMPILED_LIMITS
        )
        .unwrap_err()
        .rule,
        RuleId::LimitsExceeded
    );
    let mut expr = Expr::default();
    expr.constant("0");
    let root = expr.sum(&vec![0; MAX_EDGES + 1]);
    assert_eq!(
        verify_identity(
            &payload(&[], expr.finish(root), constant("0")),
            &COMPILED_LIMITS
        )
        .unwrap_err()
        .rule,
        RuleId::LimitsExceeded
    );
    let tiny = Limits {
        max_numeric_entries: 1,
        ..COMPILED_LIMITS
    };
    assert_eq!(
        verify_identity(&expansion("2"), &tiny).unwrap_err().rule,
        RuleId::LimitsExceeded
    );
    let mut expr = Expr::default();
    let three = expr.constant("3");
    let root = expr.pow(three, 2);
    let expression = expr.finish(root);
    let input = payload(&[], expression.clone(), expression);
    let tiny = Limits {
        max_bigint_bits: 2,
        ..COMPILED_LIMITS
    };
    assert_eq!(
        verify_identity(&input, &tiny).unwrap_err().rule,
        RuleId::LimitsExceeded
    );
    let mut expr = Expr::default();
    let huge = BigInt::one().shl_bits(8192).unwrap().to_decimal_string();
    let base = expr.constant(&huge);
    let root = expr.pow(base, 2);
    assert_eq!(
        verify_identity(
            &payload(&[], expr.finish(root), constant("0")),
            &COMPILED_LIMITS
        )
        .unwrap_err()
        .rule,
        RuleId::LimitsExceeded
    );
}

#[test]
fn complete_statement_and_offered_query_are_bound_before_acceptance() {
    let mut original = bundle(expansion("2"));
    let original_bytes = bytes(&mut original);
    let same_query = serialize_canonical(&query(&original));
    assert!(
        audit_bytes_with_query(
            &original_bytes,
            Some(same_query.as_bytes()),
            COMPILED_LIMITS,
            false
        )
        .verdict
        .is_accept()
    );
    let mut altered = original.clone();
    set(
        field(&mut altered, "proof"),
        "payload",
        payload(&[], constant("1"), constant("1")),
    );
    reject(&audit_bytes(&bytes(&mut altered)), RuleId::QueryMismatch);
    let mut offered = query(&original);
    set(field(&mut offered, "statement"), "lhs", constant("0"));
    reject(
        &audit_bytes_with_query(
            &original_bytes,
            Some(serialize_canonical(&offered).as_bytes()),
            COMPILED_LIMITS,
            false,
        ),
        RuleId::QueryMismatch,
    );
    let mut query_value = query(&original);
    set(&mut query_value, "model", s("other-polynomial"));
    set_query(&mut original, &query_value);
    reject(&audit_bytes(&bytes(&mut original)), RuleId::QueryMismatch);
}

#[test]
fn conditional_and_broader_claims_and_alternate_proofs_reject() {
    for (key, value) in [("kind", "analysis"), ("horizon", "unbounded")] {
        let mut input = bundle(expansion("2"));
        set(field(&mut input, "claim"), key, s(value));
        reject(&audit_bytes(&bytes(&mut input)), RuleId::KindOutOfScope);
    }
    let mut input = bundle(expansion("2"));
    let assumption = JsonValue::Arr(vec![obj(vec![
        ("id", s("relation")),
        ("survives", s("grow")),
        ("value", s("x = y")),
    ])]);
    set(&mut input, "assumptions", assumption.clone());
    let mut offered = query(&input);
    set(&mut offered, "assumptions", assumption);
    set_query(&mut input, &offered);
    reject(&audit_bytes(&bytes(&mut input)), RuleId::KindOutOfScope);
    for key in ["equations_dag", "receipt"] {
        let mut input = bundle(expansion("2"));
        set(field(&mut input, "proof"), key, s("unverified"));
        reject(&audit_bytes(&bytes(&mut input)), RuleId::SchemaUnknownField);
    }
    let mut input = bundle(expansion("2"));
    set(
        field(&mut input, "proof"),
        "primitive_equations",
        JsonValue::Arr(vec![s("all programs are correct")]),
    );
    reject(
        &audit_bytes(&bytes(&mut input)),
        RuleId::SideConditionRejected,
    );
}

#[test]
fn dispatch_executes_the_checker_and_schema_less_inputs_cannot_accept() {
    assert_eq!(
        lookup("poly-identity").unwrap().status(),
        KindStatus::Enabled
    );
    let checker = dispatch("poly-identity", 1, Scope::Kernel).unwrap();
    assert_eq!(checker.check(&expansion("2")), CheckVerdict::Accept);
    assert!(matches!(
        checker.check(&expansion("1")),
        CheckVerdict::Reject {
            rule: RuleId::PolyIdentityCheckFailed,
            ..
        }
    ));
    let snippet = obj(vec![(
        "proof",
        obj(vec![
            ("kind", s("poly-identity")),
            ("version", JsonValue::Int(1)),
            ("payload", expansion("2")),
        ]),
    )]);
    reject(
        &audit_bytes(serialize_canonical(&snippet).as_bytes()),
        RuleId::SchemaMissingField,
    );
}

#[test]
fn cli_replays_quaternion_identity_and_rejects_its_hash_consistent_mutant() {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let directory = std::env::temp_dir().join(format!("frob-poly-{}-{stamp}", std::process::id()));
    fs::create_dir_all(&directory).unwrap();
    for (name, flip, exit) in [
        ("quaternion.frobcert", false, 0),
        ("changed-sign.frobcert", true, 3),
    ] {
        let path = directory.join(name);
        fs::write(&path, bytes(&mut bundle(quaternion_norm(flip)))).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_frob-verify"))
            .arg("--json")
            .arg(&path)
            .output()
            .unwrap();
        assert_eq!(
            output.status.code(),
            Some(exit),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let report = parse_canonical(
            output.stdout.strip_suffix(b"\n").unwrap_or(&output.stdout),
            &COMPILED_LIMITS,
        )
        .unwrap();
        let row = &report.get("reports").unwrap().as_arr().unwrap()[0];
        if flip {
            assert_eq!(
                row.get("rule").and_then(JsonValue::as_str),
                Some("poly-identity.check-failed")
            );
        } else {
            assert_eq!(
                row.get("recomputed_values")
                    .unwrap()
                    .get("normal_form_terms"),
                Some(&JsonValue::Int(16))
            );
        }
    }
}
