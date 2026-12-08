//! Independent nonlinear bounds, query mutations, and executable audit controls.

use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use frob_cert::blake3;
use frob_cert::json::{JsonValue, parse_canonical, serialize_canonical};
use frob_cert::kinds::interval_box::{
    CHART, FRAME, PAYLOAD_SCHEMA, PRIMITIVE_EQUATION, PROFILE, recompute_enclosure,
};
use frob_cert::kinds::lp_farkas::QUANTIFIERS;
use frob_cert::kinds::registry::{KindStatus, lookup};
use frob_cert::kinds::rules::RuleId;
use frob_cert::limits::{COMPILED_LIMITS, Limits};
use frob_cert::schema::bundle_leaf_digest;
use frob_cert::{AuditReport, Verdict, audit_bytes, audit_bytes_with_query};

fn s(value: &str) -> JsonValue {
    JsonValue::Str(value.to_owned())
}

fn arr(values: impl IntoIterator<Item = JsonValue>) -> JsonValue {
    JsonValue::Arr(values.into_iter().collect())
}

fn obj(entries: Vec<(&str, JsonValue)>) -> JsonValue {
    JsonValue::Obj(
        entries
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v))
            .collect(),
    )
}

fn field<'a>(value: &'a mut JsonValue, key: &str) -> &'a mut JsonValue {
    let JsonValue::Obj(entries) = value else {
        panic!("object expected")
    };
    &mut entries.iter_mut().find(|(k, _)| k == key).expect("field").1
}

fn set(value: &mut JsonValue, key: &str, replacement: JsonValue) {
    let JsonValue::Obj(entries) = value else {
        panic!("object expected")
    };
    if let Some((_, value)) = entries.iter_mut().find(|(k, _)| k == key) {
        *value = replacement;
    } else {
        entries.push((key.to_owned(), replacement));
    }
}

fn payload(value: &mut JsonValue) -> &mut JsonValue {
    field(field(value, "proof"), "payload")
}

fn pair(value: &str) -> JsonValue {
    let (num, den) = value.split_once('/').unwrap_or((value, "1"));
    arr([s(num), s(den)])
}

fn domain(bounds: &[(&str, &str)]) -> JsonValue {
    obj(vec![
        ("chart", s(CHART)),
        (
            "cell",
            obj(vec![
                ("lo", arr(bounds.iter().map(|(lo, _)| pair(lo)))),
                ("hi", arr(bounds.iter().map(|(_, hi)| pair(hi)))),
                (
                    "closed",
                    arr(bounds
                        .iter()
                        .map(|_| arr([JsonValue::Bool(true), JsonValue::Bool(true)]))),
                ),
            ]),
        ),
    ])
}

#[derive(Default)]
struct Expr(Vec<JsonValue>);

impl Expr {
    fn node(&mut self, value: JsonValue) -> usize {
        let index = self.0.len();
        self.0.push(value);
        index
    }
    fn constant(&mut self, value: &str) -> usize {
        self.node(obj(vec![("op", s("const")), ("value", s(value))]))
    }
    fn variable(&mut self, name: &str) -> usize {
        self.node(obj(vec![("op", s("var")), ("name", s(name))]))
    }
    fn unary(&mut self, op: &str, arg: usize) -> usize {
        self.node(obj(vec![
            ("op", s(op)),
            ("arg", JsonValue::Int(arg as i64)),
        ]))
    }
    fn binary(&mut self, op: &str, lhs: usize, rhs: usize) -> usize {
        self.node(obj(vec![
            ("op", s(op)),
            ("lhs", JsonValue::Int(lhs as i64)),
            ("rhs", JsonValue::Int(rhs as i64)),
        ]))
    }
    fn variadic(&mut self, op: &str, args: &[usize]) -> usize {
        self.node(obj(vec![
            ("op", s(op)),
            ("args", arr(args.iter().map(|&i| JsonValue::Int(i as i64)))),
        ]))
    }
    fn power(&mut self, arg: usize, exponent: u32) -> usize {
        self.node(obj(vec![
            ("op", s("pow")),
            ("arg", JsonValue::Int(arg as i64)),
            ("exponent", JsonValue::Int(i64::from(exponent))),
        ]))
    }
    fn finish(self, root: usize) -> JsonValue {
        obj(vec![
            ("nodes", arr(self.0)),
            ("root", JsonValue::Int(root as i64)),
        ])
    }
}

fn square_shift(shift: &str) -> JsonValue {
    let mut dag = Expr::default();
    let x = dag.variable("x");
    let x2 = dag.power(x, 2);
    let k = dag.constant(shift);
    let root = dag.variadic("sum", &[x2, k]);
    dag.finish(root)
}

fn refresh_query(bundle: &mut JsonValue) {
    let proof = bundle.get("proof").unwrap();
    let p = proof.get("payload").unwrap();
    let keys = [
        "schema",
        "profile",
        "variables",
        "split_set",
        "box",
        "comparator",
        "dag_blake3",
        "precision",
    ];
    let mut statement = obj(keys
        .into_iter()
        .map(|k| (k, p.get(k).unwrap().clone()))
        .collect());
    set(
        &mut statement,
        "dag",
        proof.get("equations_dag").unwrap().clone(),
    );
    let policy = obj(vec![
        ("kind", s("static-single-constraint")),
        ("randomization", s("none")),
    ]);
    let query = obj(vec![
        ("schema", s("frob.mission.query/1")),
        (
            "model",
            bundle.get("plant").unwrap().get("model").unwrap().clone(),
        ),
        ("assumptions", arr([])),
        ("domain", bundle.get("domain").unwrap().clone()),
        ("policy_class", policy),
        ("quantifiers", arr(QUANTIFIERS.iter().map(|q| s(q)))),
        ("statement", statement),
    ]);
    let raw = serialize_canonical(&query);
    set(
        bundle,
        "query",
        obj(vec![
            ("bytes", s(&raw)),
            ("blake3", s(&blake3::hash_hex(raw.as_bytes()))),
        ]),
    );
}

fn bundle(
    dag: JsonValue,
    names: &[&str],
    bounds: &[(&str, &str)],
    precision: u32,
    assertion: &str,
    enclosure: [&str; 2],
) -> JsonValue {
    let box_domain = domain(bounds);
    let policy = obj(vec![
        ("kind", s("static-single-constraint")),
        ("randomization", s("none")),
    ]);
    let p = obj(vec![
        ("schema", s(PAYLOAD_SCHEMA)),
        ("profile", s(PROFILE)),
        (
            "variables",
            arr(names
                .iter()
                .map(|n| obj(vec![("name", s(n)), ("unit", s("1"))]))),
        ),
        ("split_set", arr(names.iter().take(1).map(|n| s(n)))),
        ("box", box_domain.clone()),
        ("comparator", s("<=")),
        (
            "dag_blake3",
            s(&blake3::hash_hex(serialize_canonical(&dag).as_bytes())),
        ),
        ("precision", JsonValue::Int(i64::from(precision))),
        ("assertion", s(assertion)),
        (
            "enclosure",
            obj(vec![
                ("impl", s("frob-cert/dyadic-1")),
                ("precision", JsonValue::Int(i64::from(precision))),
                ("lo_grid", s(enclosure[0])),
                ("hi_grid", s(enclosure[1])),
            ]),
        ),
    ]);
    let mut out = obj(vec![
        ("schema", s("frob.cert/1")),
        ("assumptions", arr([])),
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
                (
                    "kind",
                    s(if assertion == "holds" {
                        "family-inclusion"
                    } else {
                        "family-exclusion"
                    }),
                ),
                ("class", s("Certified")),
                ("horizon", s("static")),
                ("quantifiers", arr(QUANTIFIERS.iter().map(|q| s(q)))),
            ]),
        ),
        (
            "definitions",
            obj(vec![
                ("units", s("SI")),
                ("frame", s(FRAME)),
                ("clocks", arr([])),
                ("ports_ordered", arr([])),
            ]),
        ),
        ("domain", box_domain),
        ("expected_verdict", s("accept")),
        (
            "lineage",
            obj(vec![("alpha_spend", arr([])), ("merkle_root", s(""))]),
        ),
        (
            "plant",
            obj(vec![
                ("model", s("constraint:exact-test")),
                (
                    "policy_class",
                    s(&blake3::hash_hex(serialize_canonical(&policy).as_bytes())),
                ),
            ]),
        ),
        (
            "proof",
            obj(vec![
                ("kind", s("interval-box")),
                ("version", JsonValue::Int(1)),
                ("payload", p),
                ("equations_dag", dag),
                ("primitive_equations", arr([s(PRIMITIVE_EQUATION)])),
            ]),
        ),
        (
            "review",
            obj(vec![("equations_reviewed", JsonValue::Bool(false))]),
        ),
    ]);
    refresh_query(&mut out);
    out
}

fn seal(bundle: &mut JsonValue) -> Vec<u8> {
    set(field(bundle, "lineage"), "merkle_root", s(""));
    let digest = bundle_leaf_digest(bundle).unwrap();
    let hash: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    set(field(bundle, "lineage"), "merkle_root", s(&hash));
    serialize_canonical(bundle).into_bytes()
}

fn good() -> JsonValue {
    bundle(
        square_shift("-1"),
        &["x"],
        &[("-1/2", "1/2")],
        8,
        "holds",
        ["-256", "-192"],
    )
}

fn accepted(mut bundle: JsonValue) -> AuditReport {
    let report = audit_bytes(&seal(&mut bundle));
    assert!(
        matches!(report.verdict, Verdict::Accept),
        "{:?}",
        report.verdict
    );
    report
}

fn rejected(mut bundle: JsonValue, expected: Option<RuleId>) -> AuditReport {
    let report = audit_bytes(&seal(&mut bundle));
    match &report.verdict {
        Verdict::Reject { rule, .. } => {
            if let Some(expected) = expected {
                assert_eq!(*rule, expected.as_str());
            }
        }
        other => panic!("expected rejection, got {other:?}"),
    }
    report
}

#[test]
fn nonlinear_holds_and_fails_recompute_their_enclosures() {
    assert_eq!(
        lookup("interval-box").unwrap().status(),
        KindStatus::Enabled
    );
    for (shift, assertion, lo, hi) in [
        ("-1", "holds", "-256", "-192"),
        ("1", "fails", "256", "320"),
    ] {
        let report = accepted(bundle(
            square_shift(shift),
            &["x"],
            &[("-1/2", "1/2")],
            8,
            assertion,
            [lo, hi],
        ));
        let values = report.recomputed_values.as_ref().unwrap();
        let enclosure = values.get("enclosure").unwrap();
        assert_eq!(
            enclosure.get("lo_grid").and_then(JsonValue::as_str),
            Some(lo)
        );
        assert_eq!(
            enclosure.get("hi_grid").and_then(JsonValue::as_str),
            Some(hi)
        );
    }
}

#[test]
fn strict_failure_rejects_zero_and_open_endpoint_limits_conservatively() {
    let mut dag = Expr::default();
    let root = dag.constant("0");
    let dag = dag.finish(root);
    accepted(bundle(
        dag.clone(),
        &["x"],
        &[("0", "1")],
        8,
        "holds",
        ["0", "0"],
    ));
    rejected(
        bundle(dag, &["x"], &[("0", "1")], 8, "fails", ["0", "0"]),
        Some(RuleId::IntervalBoxCheckFailed),
    );
    let mut dag = Expr::default();
    let root = dag.variable("x");
    let mut value = bundle(
        dag.finish(root),
        &["x"],
        &[("0", "1")],
        8,
        "fails",
        ["0", "256"],
    );
    let changed = arr([arr([JsonValue::Bool(false), JsonValue::Bool(true)])]);
    set(
        field(field(&mut value, "domain"), "cell"),
        "closed",
        changed.clone(),
    );
    set(
        field(field(payload(&mut value), "box"), "cell"),
        "closed",
        changed,
    );
    refresh_query(&mut value);
    rejected(value, Some(RuleId::IntervalBoxCheckFailed));
}

#[test]
fn enclosure_and_sign_are_both_checked_instead_of_trusting_the_claim() {
    let mut narrow = good();
    set(
        field(payload(&mut narrow), "enclosure"),
        "lo_grid",
        s("-255"),
    );
    rejected(narrow, Some(RuleId::IntervalBoxCheckFailed));
    let mut wrong_sign = good();
    set(payload(&mut wrong_sign), "assertion", s("fails"));
    set(
        field(&mut wrong_sign, "claim"),
        "kind",
        s("family-exclusion"),
    );
    rejected(wrong_sign, Some(RuleId::IntervalBoxCheckFailed));
    // The true function is identically zero, but dependency loss makes this
    // interval method inconclusive. A producer cannot replace its enclosure.
    let mut dag = Expr::default();
    let x = dag.variable("x");
    let root = dag.binary("sub", x, x);
    rejected(
        bundle(
            dag.finish(root),
            &["x"],
            &[("-1", "1")],
            8,
            "holds",
            ["0", "0"],
        ),
        Some(RuleId::IntervalBoxCheckFailed),
    );
}

#[test]
fn non_dyadic_constants_round_outward_and_all_supported_operations_run() {
    let mut dag = Expr::default();
    let a = dag.constant("1/3");
    let b = dag.constant("2/3");
    let product = dag.variadic("product", &[a, b]);
    let root = dag.unary("neg", product);
    let value = bundle(
        dag.finish(root),
        &["x"],
        &[("0", "1")],
        4,
        "holds",
        ["-5", "-3"],
    );
    accepted(value);

    let mut dag = Expr::default();
    let x = dag.variable("x");
    let abs = dag.unary("abs", x);
    let four = dag.constant("4");
    let two = dag.unary("sqrt", four);
    let quotient = dag.binary("div", abs, two);
    let minimum = dag.binary("min", quotient, two);
    let maximum = dag.binary("max", minimum, quotient);
    let root = dag.binary("sub", maximum, two);
    accepted(bundle(
        dag.finish(root),
        &["x"],
        &[("-1", "1")],
        8,
        "holds",
        ["-512", "-384"],
    ));
}

#[test]
fn domain_errors_and_unavailable_functions_never_become_evidence() {
    let mut dag = Expr::default();
    let x = dag.variable("x");
    let one = dag.constant("1");
    let root = dag.binary("div", one, x);
    rejected(
        bundle(
            dag.finish(root),
            &["x"],
            &[("-1", "1")],
            8,
            "holds",
            ["-512", "0"],
        ),
        Some(RuleId::IntervalBoxCheckFailed),
    );
    let mut dag = Expr::default();
    let x = dag.variable("x");
    let root = dag.unary("sqrt", x);
    rejected(
        bundle(
            dag.finish(root),
            &["x"],
            &[("-1", "1")],
            8,
            "holds",
            ["-512", "0"],
        ),
        Some(RuleId::IntervalBoxCheckFailed),
    );
    let mut dag = Expr::default();
    let x = dag.variable("x");
    let root = dag.unary("sin", x);
    rejected(
        bundle(
            dag.finish(root),
            &["x"],
            &[("0", "1")],
            8,
            "holds",
            ["-256", "0"],
        ),
        Some(RuleId::KindOutOfScope),
    );
}

fn twenty_parameter_box(strong: bool) -> JsonValue {
    let names: Vec<_> = (1..=20).map(|i| format!("x{i}")).collect();
    let mut dag = Expr::default();
    let vars: Vec<_> = names.iter().map(|n| dag.variable(n)).collect();
    let root = if strong {
        let sum = dag.variadic("sum", &vars);
        let ten = dag.constant("10");
        dag.binary("sub", sum, ten)
    } else {
        let sum = dag.variadic("sum", &vars[1..]);
        let two = dag.constant("2");
        let twice = dag.variadic("product", &[sum, two]);
        let nineteen = dag.constant("19");
        let centered = dag.binary("sub", twice, nineteen);
        let mean = dag.binary("div", centered, nineteen);
        let square = dag.power(mean, 2);
        let percent = dag.constant("1/100");
        let delta = dag.variadic("product", &[percent, square]);
        let total = dag.variadic("sum", &[vars[0], delta]);
        let threshold = dag.constant("4/5");
        dag.binary("sub", total, threshold)
    };
    let mut bounds = vec![("0", "1"); 20];
    if !strong {
        bounds[0] = ("1/4", "3/4");
    }
    let names: Vec<_> = names.iter().map(String::as_str).collect();
    bundle(
        dag.finish(root),
        &names,
        &bounds,
        24,
        "holds",
        ["-16777216", "0"],
    )
}

#[test]
fn weak_variables_remain_in_the_box_without_counting_toward_the_split_cap() {
    let good = twenty_parameter_box(false);
    let report = accepted(good.clone());
    let values = report.recomputed_values.as_ref().unwrap();
    assert_eq!(
        values.get("variables").and_then(JsonValue::as_i64),
        Some(20)
    );
    assert_eq!(
        values.get("split_parameters").and_then(JsonValue::as_i64),
        Some(1)
    );
    let mut seven = good;
    set(
        payload(&mut seven),
        "split_set",
        arr((1..=7).map(|i| s(&format!("x{i}")))),
    );
    refresh_query(&mut seven);
    rejected(seven, Some(RuleId::KindOutOfScope));
    let mut strong = twenty_parameter_box(true);
    set(
        field(payload(&mut strong), "enclosure"),
        "lo_grid",
        s("-167772160"),
    );
    set(
        field(payload(&mut strong), "enclosure"),
        "hi_grid",
        s("167772160"),
    );
    rejected(strong.clone(), Some(RuleId::IntervalBoxCheckFailed));
    set(payload(&mut strong), "assertion", s("fails"));
    set(field(&mut strong, "claim"), "kind", s("family-exclusion"));
    rejected(strong, Some(RuleId::IntervalBoxCheckFailed));
}

#[test]
fn resealed_changes_to_the_statement_dag_and_box_are_bound_to_the_query() {
    let mut wrong_hash = good();
    set(payload(&mut wrong_hash), "dag_blake3", s(&"0".repeat(64)));
    refresh_query(&mut wrong_hash);
    rejected(wrong_hash, Some(RuleId::HashEquationsDigest));
    let mut wrong_dag = good();
    set(
        field(&mut wrong_dag, "proof"),
        "equations_dag",
        square_shift("1"),
    );
    rejected(wrong_dag, Some(RuleId::QueryMismatch));
    let mut wrong_box = good();
    set(payload(&mut wrong_box), "box", domain(&[("-1", "1")]));
    rejected(wrong_box, Some(RuleId::QueryMismatch));
    let mut wrong_domain = good();
    set(&mut wrong_domain, "domain", domain(&[("-1", "1")]));
    rejected(wrong_domain, Some(RuleId::QueryDomain));
}

#[test]
fn complete_offered_query_is_checked_even_when_math_is_identical() {
    let mut original = good();
    let bytes = seal(&mut original);
    let mut another = good();
    set(
        field(&mut another, "plant"),
        "model",
        s("constraint:another-model"),
    );
    refresh_query(&mut another);
    let offered = another
        .get("query")
        .unwrap()
        .get("bytes")
        .unwrap()
        .as_str()
        .unwrap();
    let report = audit_bytes_with_query(&bytes, Some(offered.as_bytes()), COMPILED_LIMITS, false);
    assert!(matches!(report.verdict, Verdict::Reject { .. }));
}

#[test]
fn malformed_rationals_cycles_duplicate_variables_and_unsupported_metadata_reject() {
    for bad in ["2/4", "1/-2", "01", "-0", "0/2"] {
        let mut dag = Expr::default();
        let root = dag.constant(bad);
        rejected(
            bundle(
                dag.finish(root),
                &["x"],
                &[("0", "1")],
                8,
                "holds",
                ["-256", "0"],
            ),
            Some(RuleId::NumRationalForm),
        );
    }
    let cyclic = obj(vec![
        (
            "nodes",
            arr([obj(vec![("op", s("neg")), ("arg", JsonValue::Int(0))])]),
        ),
        ("root", JsonValue::Int(0)),
    ]);
    rejected(
        bundle(cyclic, &["x"], &[("0", "1")], 8, "holds", ["-256", "0"]),
        None,
    );
    rejected(
        bundle(
            square_shift("-1"),
            &["x", "x"],
            &[("0", "1"), ("0", "1")],
            8,
            "holds",
            ["-256", "0"],
        ),
        None,
    );
    for key in ["receipt", "side_conditions"] {
        let mut value = good();
        set(
            field(&mut value, "proof"),
            key,
            obj(vec![("invented", s("unverified"))]),
        );
        rejected(value, None);
    }
    let mut flags = good();
    set(
        field(&mut flags, "authorization"),
        "execution_authorized",
        JsonValue::Bool(true),
    );
    rejected(flags, Some(RuleId::FlagsTrue));
    let mut class = good();
    set(field(&mut class, "claim"), "class", s("Proved"));
    rejected(class, Some(RuleId::ClassAboveKindCap));
}

#[test]
fn caller_numeric_and_intermediate_limits_are_enforced() {
    let value = good();
    let proof = value.get("proof").unwrap();
    let p = proof.get("payload").unwrap();
    let dag = proof.get("equations_dag").unwrap();
    for limits in [
        Limits {
            max_bigint_bits: 4,
            ..COMPILED_LIMITS
        },
        Limits {
            max_numeric_entries: 2,
            ..COMPILED_LIMITS
        },
    ] {
        assert_eq!(
            recompute_enclosure(p, dag, &limits).unwrap_err().rule,
            RuleId::LimitsExceeded
        );
    }
    let mut expression = Expr::default();
    let x = expression.variable("x");
    let root = expression.power(x, 2);
    let value = bundle(
        expression.finish(root),
        &["x"],
        &[("7", "7")],
        4,
        "fails",
        ["784", "784"],
    );
    let proof = value.get("proof").unwrap();
    let limits = Limits {
        max_bigint_bits: 12,
        ..COMPILED_LIMITS
    };
    assert_eq!(
        recompute_enclosure(
            proof.get("payload").unwrap(),
            proof.get("equations_dag").unwrap(),
            &limits
        )
        .unwrap_err()
        .rule,
        RuleId::LimitsExceeded
    );
}

#[test]
fn empty_boxes_and_extra_physical_definitions_are_not_silently_admitted() {
    let mut dag = Expr::default();
    let root = dag.constant("-1");
    let mut singleton = bundle(
        dag.finish(root),
        &["x"],
        &[("0", "0")],
        8,
        "holds",
        ["-256", "-256"],
    );
    accepted(singleton.clone());
    let mut empty = domain(&[("0", "0")]);
    set(
        field(&mut empty, "cell"),
        "closed",
        arr([arr([JsonValue::Bool(false), JsonValue::Bool(true)])]),
    );
    set(&mut singleton, "domain", empty.clone());
    set(payload(&mut singleton), "box", empty);
    refresh_query(&mut singleton);
    rejected(singleton, Some(RuleId::IntervalBoxCheckFailed));
    for key in ["origin", "handedness", "sign"] {
        let mut value = good();
        set(
            field(&mut value, "definitions"),
            key,
            s("unverified override"),
        );
        rejected(value, None);
    }
    let mut value = good();
    set(
        payload(&mut value),
        "variables",
        arr([obj(vec![("name", s("x")), ("unit", s("m"))])]),
    );
    refresh_query(&mut value);
    rejected(value, Some(RuleId::FieldUnitsMismatch));
}

#[test]
fn independently_evaluated_counterexamples_never_receive_false_certificates() {
    // Integer evaluation at x=0 and x=1 supplies actual counterexamples, without
    // using the checker's rational/interval arithmetic to choose the assertion.
    let mut cases = 0;
    for a in -4_i64..=4 {
        for b in -4_i64..=4 {
            let at_zero = b;
            let at_one = a + b + 1;
            for assertion in ["holds", "fails"] {
                if !(if assertion == "holds" {
                    at_zero > 0 || at_one > 0
                } else {
                    at_zero <= 0 || at_one <= 0
                }) {
                    continue;
                }
                let mut dag = Expr::default();
                let x = dag.variable("x");
                let square = dag.power(x, 2);
                let a = dag.constant(&a.to_string());
                let linear = dag.variadic("product", &[a, x]);
                let b = dag.constant(&b.to_string());
                let root = dag.variadic("sum", &[square, linear, b]);
                rejected(
                    bundle(
                        dag.finish(root),
                        &["x"],
                        &[("0", "1")],
                        8,
                        assertion,
                        ["-10000", "10000"],
                    ),
                    Some(RuleId::IntervalBoxCheckFailed),
                );
                cases += 1;
            }
        }
    }
    assert!(cases >= 90);
}

#[test]
fn standalone_auditor_accepts_real_files_and_reserializes_identical_bytes() {
    let suffix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir =
        std::env::temp_dir().join(format!("frob-interval-box-{}-{suffix}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let mut document = good();
    let bytes = seal(&mut document);
    let query = document
        .get("query")
        .unwrap()
        .get("bytes")
        .unwrap()
        .as_str()
        .unwrap();
    let input = dir.join("valid.frobcert");
    let query_path = dir.join("query.json");
    let roundtrip = dir.join("roundtrip.frobcert");
    fs::write(&input, &bytes).unwrap();
    fs::write(&query_path, query).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_frob-verify"))
        .env_clear()
        .arg("--json")
        .arg("--query")
        .arg(&query_path)
        .arg("--reserialize")
        .arg(&roundtrip)
        .arg(&input)
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report = parse_canonical(
        output
            .stdout
            .strip_suffix(b"\n")
            .expect("JSON report newline"),
        &COMPILED_LIMITS,
    )
    .unwrap();
    let first = &report.get("reports").unwrap().as_arr().unwrap()[0];
    assert_eq!(
        first.get("verdict").and_then(JsonValue::as_str),
        Some("accept")
    );
    assert_eq!(fs::read(roundtrip).unwrap(), bytes);
    set(
        field(payload(&mut document), "enclosure"),
        "hi_grid",
        s("-200"),
    );
    fs::write(&input, seal(&mut document)).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_frob-verify"))
        .env_clear()
        .arg("--json")
        .arg(&input)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(3));
    let report = parse_canonical(
        output
            .stdout
            .strip_suffix(b"\n")
            .expect("JSON report newline"),
        &COMPILED_LIMITS,
    )
    .unwrap();
    let first = &report.get("reports").unwrap().as_arr().unwrap()[0];
    assert_eq!(
        first.get("rule").and_then(JsonValue::as_str),
        Some("interval-box.check-failed")
    );
    assert_eq!(
        first.get("refusal").and_then(JsonValue::as_str),
        Some("FROB-REF-829")
    );
}
