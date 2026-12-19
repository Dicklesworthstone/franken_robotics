//! Offline arithmetic checks against the exact bytes emitted by Lemma.
//! This target imports no producer code or shared JSON implementation.
use frob_cert::{
    Verdict, audit_bytes_with_query, blake3,
    json::{JsonValue, parse_canonical},
    limits::COMPILED_LIMITS,
    schema::bundle_leaf_digest,
};
use std::{fs, io::Write, path::Path, process::Command};

fn check(stem: &str, expected: Option<(i64, i64)>) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/specimens/poly-identity")
        .join(format!("{stem}.frobcert"));
    let bytes = fs::read(&path).unwrap();
    let doc = parse_canonical(&bytes, &COMPILED_LIMITS).unwrap();
    let leaf = blake3::to_hex(&bundle_leaf_digest(&doc).unwrap());
    let field = |name| doc.get(name).unwrap();
    assert_eq!(
        field("lineage").get("merkle_root").unwrap().as_str(),
        Some(leaf.as_str())
    );
    let raw = field("query")
        .get("bytes")
        .unwrap()
        .as_str()
        .unwrap()
        .as_bytes();
    let audited = audit_bytes_with_query(&bytes, Some(raw), COMPILED_LIMITS, false);
    if let Some((variables, terms)) = expected {
        assert_eq!(audited.verdict, Verdict::Accept, "{stem}: {audited:?}");
        let values = audited.recomputed_values.unwrap();
        for (key, value) in [
            ("variables", variables),
            ("normal_form_terms", terms),
            ("residual_terms", 0),
        ] {
            assert_eq!(
                values.get(key),
                Some(&JsonValue::Int(value)),
                "{stem}: {key}"
            );
        }
    } else {
        let Verdict::Reject {
            rule,
            path,
            message,
            refusal,
        } = audited.verdict
        else {
            panic!("{stem} did not reject on arithmetic")
        };
        assert_eq!(rule, "poly-identity.check-failed", "{stem} {message}");
        assert_eq!(refusal, Some("FROB-REF-829"), "{stem}");
        assert_eq!(path, "proof.payload");
        assert!(
            message.contains("nonzero residual coefficient"),
            "{stem} {message}"
        );
        assert!(audited.recomputed_values.is_none());
    }
    let output = Command::new(env!("CARGO_BIN_EXE_frob-verify"))
        .arg("--json")
        .arg(&path)
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(if expected.is_some() { 0 } else { 3 }),
        "{stem}: {output:?}"
    );
    let report = parse_canonical(
        output.stdout.strip_suffix(b"\n").unwrap_or(&output.stdout),
        &COMPILED_LIMITS,
    )
    .unwrap();
    let rows = report.get("reports").unwrap().as_arr().unwrap();
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    if let Some((_, terms)) = expected {
        assert_eq!(
            row.get("recomputed_values")
                .unwrap()
                .get("normal_form_terms"),
            Some(&JsonValue::Int(terms))
        );
    } else {
        assert_eq!(
            row.get("rule").and_then(JsonValue::as_str),
            Some("poly-identity.check-failed")
        );
        assert_eq!(
            row.get("refusal").and_then(JsonValue::as_str),
            Some("FROB-REF-829")
        );
    }
    writeln!(
        std::io::stdout().lock(),
        "rigid_card stem={stem} leaf={leaf} bytes={} digest={} exit={}",
        bytes.len(),
        blake3::hash_hex(&bytes),
        output.status.code().unwrap()
    )
    .unwrap();
}

#[test]
fn t04_adjoint_composition_and_dual_with_four_falsifiers() {
    check("accept-T-04", Some((28, 456)));
    for stem in [
        "reject-T-04-reversed",
        "reject-T-04-transpose",
        "reject-T-04-coefficient",
        "reject-T-04-rotation",
    ] {
        check(stem, None);
    }
}

#[test]
fn t16_coadjoint_and_mirror_with_three_falsifiers() {
    check("accept-T-16-coadjoint", Some((18, 18)));
    check("accept-T-16-parity", Some((23, 912)));
    for stem in [
        "reject-T-16-minus",
        "reject-T-16-polar",
        "reject-T-16-coefficient",
    ] {
        check(stem, None);
    }
}

#[test]
fn t05_power_pairing_and_three_falsifiers() {
    check("accept-T-05", Some((19, 60)));
    for stem in [
        "reject-T-05-twist",
        "reject-T-05-coefficient",
        "reject-T-05-rotation",
    ] {
        check(stem, None);
    }
}
