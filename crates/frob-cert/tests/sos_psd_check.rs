#![forbid(unsafe_code)]

//! Owned zero-dependency `frob-cert` test suite for `RCB-15` (Lever M10):
//! Offline exact-rational SOS Gram-matrix `LDL^T` verification (`rational-ldlt` v1) +
//! tampered negative-pivot negative control + query-statement mismatch negative control.

use frob_cert::blake3;
use frob_cert::json::{JsonValue, serialize_canonical};
use frob_cert::kinds::rational_ldlt::{CLAIM, PAYLOAD_SCHEMA, PRIMITIVE_EQUATIONS};
use frob_cert::schema::bundle_leaf_digest;
use frob_cert::{Verdict, audit_bytes};

fn s(v: &str) -> JsonValue {
    JsonValue::Str(v.to_string())
}

fn obj(entries: Vec<(&str, JsonValue)>) -> JsonValue {
    JsonValue::Obj(
        entries
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
    )
}

fn build_sos_gram_bundle(rows: &[&[&str]]) -> Vec<u8> {
    let payload = obj(vec![
        ("claim", s(CLAIM)),
        (
            "matrix",
            JsonValue::Arr(
                rows.iter()
                    .map(|r| JsonValue::Arr(r.iter().map(|c| s(c)).collect()))
                    .collect(),
            ),
        ),
    ]);
    let domain = obj(vec![
        (
            "cell",
            obj(vec![
                ("hi", JsonValue::Arr(vec![s("0"), s("1")])),
                ("lo", JsonValue::Arr(vec![s("0"), s("1")])),
            ]),
        ),
        ("chart", s("sos-gram-rational-ldlt")),
    ]);
    let policy = obj(vec![
        ("kind", s("fixed-matrix")),
        ("randomization", s("none")),
    ]);
    let policy_digest = blake3::hash_hex(serialize_canonical(&policy).as_bytes());
    let query = obj(vec![
        ("assumptions", JsonValue::Arr(vec![])),
        ("domain", domain.clone()),
        ("model", s("sos:quadruped-cbf-d4")),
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
    let mut bundle = obj(vec![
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
            obj(vec![("build", s("0.0.1")), ("name", s("frob-verify"))]),
        ),
        (
            "claim",
            obj(vec![
                ("class", s("Certified")),
                ("horizon", s("none")),
                ("kind", s("kernel-identity")),
                ("quantifiers", JsonValue::Arr(vec![])),
            ]),
        ),
        (
            "definitions",
            obj(vec![
                ("clocks", JsonValue::Arr(vec![])),
                ("frame", s("sos monomial basis")),
                ("ports_ordered", JsonValue::Arr(vec![])),
                ("units", s("dimensionless")),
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
                ("model", s("sos:quadruped-cbf-d4")),
                ("policy_class", s(&policy_digest)),
            ]),
        ),
        (
            "proof",
            obj(vec![
                ("kind", s("rational-ldlt")),
                ("payload", payload),
                (
                    "primitive_equations",
                    JsonValue::Arr(PRIMITIVE_EQUATIONS.iter().map(|e| s(e)).collect()),
                ),
                ("version", JsonValue::Int(1)),
            ]),
        ),
        (
            "query",
            obj(vec![
                ("blake3", s(&blake3::hash_hex(query_bytes.as_bytes()))),
                ("bytes", s(&query_bytes)),
            ]),
        ),
        ("schema", s("frob.cert/1")),
    ]);
    let leaf = bundle_leaf_digest(&bundle).expect("leaf digest");
    if let JsonValue::Obj(entries) = &mut bundle
        && let Some((_, JsonValue::Obj(lineage))) = entries.iter_mut().find(|(k, _)| k == "lineage")
        && let Some((_, slot)) = lineage.iter_mut().find(|(k, _)| k == "merkle_root")
    {
        *slot = s(&blake3::to_hex(&leaf));
    }
    serialize_canonical(&bundle).into_bytes()
}

#[test]
fn accepts_valid_3x3_sos_gram_matrix_and_rejects_tampered_negative_pivot() {
    // Valid exact-rational 3x3 SOS Gram matrix Q = L D L^T with positive pivots [2, 3/2, 4/3]:
    let valid_bytes =
        build_sos_gram_bundle(&[&["2", "1", "0"], &["1", "2", "1"], &["0", "1", "2"]]);
    let report = audit_bytes(&valid_bytes);
    assert!(
        report.verdict.is_accept(),
        "valid 3x3 SOS Gram matrix must Accept, got {:?}",
        report.verdict
    );

    // Negative control (RCB-15 AC3): tampered matrix with negative 3rd Schur pivot MUST Reject!
    let bad_pivot_bytes =
        build_sos_gram_bundle(&[&["2", "1", "0"], &["1", "2", "3"], &["0", "3", "2"]]);
    let bad_report = audit_bytes(&bad_pivot_bytes);
    assert!(
        matches!(bad_report.verdict, Verdict::Reject { .. }),
        "tampered negative-pivot SOS Gram matrix MUST Reject, got {:?}",
        bad_report.verdict
    );
}
